//! Processes the families start, none outliving its step: [`Proc`] for
//! one child, [`supervise`] for a family's whole tree (Shady #233 B2).

#![allow(dead_code, reason = "each family's binary uses its own share of the harness")]

use std::io::{BufRead as _, BufReader, Read as _, Write as _};
use std::os::unix::process::CommandExt as _;
use std::process::{Child, Command, ExitStatus, Stdio};
use std::sync::mpsc::{Receiver, channel};
use std::time::{Duration, Instant};

/// A family's whole run, at most: past it, its tree is killed and reaped.
pub(crate) const FAMILY_S: u64 = 600;

/// A child process, killed and reaped however it's left (its end
/// waited for, a deadline passed, a panic): none outlives its step.
/// Its stdout is drained on a thread of its own as it comes.
pub(crate) struct Proc {
    pub(crate) name: String,
    child: Child,
    out: Option<Receiver<Vec<u8>>>,
}

impl Proc {
    /// `cmd`, its stdout piped and drained.
    pub(crate) fn spawn(name: impl Into<String>, cmd: &mut Command) -> Proc {
        let name = name.into();
        let mut child = cmd.stdout(Stdio::piped()).spawn().unwrap_or_else(|e| panic!("{name}: didn't start: {e}"));
        let mut stdout = child.stdout.take().expect("piped");
        let (tx, rx) = channel();
        std::thread::spawn(move || {
            let mut all = Vec::new();
            let _ = stdout.read_to_end(&mut all);
            let _ = tx.send(all);
        });
        Proc { name, child, out: Some(rx) }
    }

    pub(crate) fn id(&self) -> u32 {
        self.child.id()
    }

    /// Its end, if it came by `by`: its status and all it wrote. Else
    /// it is killed and reaped, and `None`.
    pub(crate) fn end_by(&mut self, by: Instant, mut meanwhile: impl FnMut()) -> Option<(ExitStatus, Vec<u8>)> {
        loop {
            if let Some(status) = self.child.try_wait().unwrap() {
                let left = by.saturating_duration_since(Instant::now()).max(Duration::from_secs(1));
                let out = self.out.take().expect("read once").recv_timeout(left).unwrap_or_default();
                return Some((status, out));
            }
            if Instant::now() >= by {
                self.kill();
                return None;
            }
            meanwhile();
        }
    }

    /// Its end by `within`, or a named failure (it killed and reaped).
    pub(crate) fn end_within(&mut self, within: Duration, meanwhile: impl FnMut()) -> (ExitStatus, Vec<u8>) {
        let by = Instant::now() + within;
        match self.end_by(by, meanwhile) {
            Some(e) => e,
            None => panic!("{}: no end within {within:?} (killed and reaped)", self.name),
        }
    }

    pub(crate) fn kill(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

impl Drop for Proc {
    fn drop(&mut self) {
        self.kill();
    }
}

/// What a [`supervise`]d tree came to.
pub(crate) struct Supervised {
    /// Its root's end, if it came within its deadline.
    pub(crate) status: Option<ExitStatus>,
    /// The processes left in its group after its root's end, killed
    /// and reaped here.
    pub(crate) swept: usize,
    /// Its group is empty: no process of the tree is left.
    pub(crate) empty: bool,
}

/// `cmd` as the root of a process tree in a group of its own, with
/// `within` to end. However it ends, the whole group is killed and
/// every process in it reaped (on Linux this process is the tree's
/// subreaper: what its root left is reparented here, not to init), so
/// no relay or CLI it started outlives it, nor any pipe they held.
/// `started` gets the root's handles first (its pipes, if asked).
pub(crate) fn supervise(cmd: &mut Command, within: Duration, started: impl FnOnce(&mut Child)) -> Supervised {
    #[cfg(target_os = "linux")]
    {
        let (on, unused): (libc::c_ulong, libc::c_ulong) = (1, 0);
        // SAFETY: a process attribute, no memory involved.
        unsafe {
            libc::prctl(libc::PR_SET_CHILD_SUBREAPER, on, unused, unused, unused);
        }
    }
    let mut root = cmd.process_group(0).spawn().unwrap_or_else(|e| panic!("the family's tree: didn't start: {e}"));
    let group = root.id() as libc::pid_t;
    started(&mut root);
    let (tx, ended) = channel();
    std::thread::spawn(move || {
        let _ = tx.send(root.wait());
    });
    let status = ended.recv_timeout(within).ok();
    // SAFETY: a signal to the tree's group, which only it is in.
    unsafe {
        libc::kill(-group, libc::SIGKILL);
    }
    let status = match status {
        Some(s) => Some(s.expect("the root's status")),
        None => {
            // Past its deadline: its root, killed, is reaped before the
            // rest, so the group's sweep can't take its status.
            let _ = ended.recv_timeout(Duration::from_secs(10)).expect("the killed root reaped");
            None
        }
    };
    // What's left of the group, reaped as it dies (bounded: SIGKILL
    // can't be refused, and a process's own children reach this one
    // before its status does).
    let (tx, reaped) = channel();
    std::thread::spawn(move || {
        let mut n = 0;
        loop {
            let mut st = 0;
            // SAFETY: waits for a child in the group; `st` is ours.
            let r = unsafe { libc::waitpid(-group, &mut st, 0) };
            if r > 0 {
                n += 1;
                continue;
            }
            if std::io::Error::last_os_error().raw_os_error() == Some(libc::EINTR) {
                continue;
            }
            let _ = tx.send(n);
            return;
        }
    });
    let swept = reaped.recv_timeout(Duration::from_secs(10)).expect("the tree's group reaped within 10 s");
    // Without a subreaper (macOS), what was reparented is init's to
    // reap: its group is empty once it has.
    let by = Instant::now() + Duration::from_secs(10);
    let empty = loop {
        if group_gone(group) {
            break true;
        }
        if Instant::now() >= by {
            break false;
        }
        std::thread::yield_now();
    };
    Supervised { status, swept, empty }
}

/// No process in group `group`.
pub(crate) fn group_gone(group: libc::pid_t) -> bool {
    // SAFETY: signal 0 only checks that a process exists.
    let r = unsafe { libc::kill(-group, 0) };
    r == -1 && std::io::Error::last_os_error().raw_os_error() == Some(libc::ESRCH)
}

/// No process `pid` (it was reaped).
pub(crate) fn gone(pid: u32) -> bool {
    // SAFETY: signal 0 only checks that the process exists.
    let r = unsafe { libc::kill(pid as libc::pid_t, 0) };
    r == -1 && std::io::Error::last_os_error().raw_os_error() == Some(libc::ESRCH)
}

/// What `f` panicked with, if it did, the panic printed nowhere.
pub(crate) fn panics(f: impl FnOnce()) -> Option<String> {
    let hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(|_| {}));
    let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(f));
    std::panic::set_hook(hook);
    let e = r.err()?;
    Some(e.downcast_ref::<String>().cloned().or_else(|| e.downcast_ref::<&str>().map(|s| s.to_string())).unwrap_or_default())
}

/// `<family binary> hang`: a family stuck past its deadline, for
/// `supervisor_reaps_the_tree`. A stand-in relay and a stand-in CLI
/// (with a child of its own, which says its id on stderr) start as the
/// family starts them, holding this process's stderr; their ids go to
/// stdout; then it waits for nothing, for ever.
pub(crate) fn hang() {
    let relay = Proc::spawn("a stand-in relay", Command::new("sleep").arg("300").stdin(Stdio::null()));
    let cli = Proc::spawn(
        "a stand-in synaps-desk",
        Command::new("sh").args(["-c", "sleep 300 & echo \"grandchild $!\" >&2; wait"]).stdin(Stdio::null()),
    );
    println!("tree {} {} {}", std::process::id(), relay.id(), cli.id());
    std::io::stdout().flush().unwrap();
    let _held = (relay, cli);
    loop {
        std::thread::park();
    }
}

/// The family's supervisor (Shady #233 B2, round 2): a tree stuck past
/// its deadline, a stand-in relay and CLI under its root and a process
/// under the CLI, is gone when [`supervise`] returns: each process
/// reaped, its group empty, nobody left holding its pipes.
pub(crate) fn supervisor_reaps_the_tree() {
    let me = std::env::current_exe().unwrap();
    let (said, ids) = channel();
    let (closed, eof) = channel();
    let deadline = Duration::from_secs(3);
    let t = Instant::now();
    let mut cmd = Command::new(me);
    cmd.arg("hang").stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped());
    let s = supervise(&mut cmd, deadline, |root| {
        let out = root.stdout.take().unwrap();
        let mut err = root.stderr.take().unwrap();
        std::thread::spawn(move || {
            let mut line = String::new();
            let _ = BufReader::new(out).read_line(&mut line);
            let _ = said.send(line);
        });
        std::thread::spawn(move || {
            let mut all = Vec::new();
            let _ = err.read_to_end(&mut all);
            let _ = closed.send(all);
        });
    });
    assert!(s.status.is_none(), "a stuck tree ends by its deadline: {:?}", s.status);
    assert!(t.elapsed() < deadline + Duration::from_secs(5), "at its deadline: {:?}", t.elapsed());
    let line = ids.recv_timeout(Duration::from_secs(2)).expect("its line");
    let ids: Vec<u32> = line.split_whitespace().skip(1).filter_map(|x| x.parse().ok()).collect();
    assert_eq!(ids.len(), 3, "the root, the relay and the CLI started: {line:?}");
    for (pid, who) in ids.iter().zip(["the root", "the stand-in relay", "the stand-in CLI"]) {
        assert!(gone(*pid), "{who} ({pid}) reaped");
    }
    assert!(s.empty, "its group is empty: the CLI's own child too");
    #[cfg(target_os = "linux")]
    assert_eq!(s.swept, 3, "the relay, the CLI and the CLI's child, reaped here as the tree's subreaper");
    let err = eof.recv_timeout(Duration::from_secs(2)).expect("its stderr at its end: no process left holding the pipe");
    let err = String::from_utf8_lossy(&err);
    let deep = err.lines().find_map(|l| l.strip_prefix("grandchild ")).and_then(|x| x.trim().parse::<u32>().ok());
    let deep = deep.unwrap_or_else(|| panic!("the CLI's child started: {err:?}"));
    assert!(gone(deep), "the CLI's child ({deep}) reaped");
}
