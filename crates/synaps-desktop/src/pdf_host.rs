//! The PDF helper's parent (file-viewer `p3-pdf-spike.md`, revision 3,
//! §4–§5): it spawns the desk's own binary with `--pdf-helper`, accepts its
//! Hello only by the fail-closed matrix (§4.6), and runs one request at a
//! time under one deadline per operation, the pipes non-blocking and the
//! wait interruptible (§4.5). A failure is reported at once; the process
//! goes to the app-wide [`Reaper`], which keeps its slot and charges until
//! its exit is observed. Linux only (P3a); off unless built with `pdf`.

use std::collections::{HashMap, VecDeque};
use std::ffi::OsString;
use std::io;
use std::os::fd::{AsRawFd, RawFd};
use std::os::unix::process::CommandExt;
use std::path::PathBuf;
use std::process::{Child, ChildStderr, ChildStdin, ChildStdout, Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, OnceLock, mpsc};
use std::time::{Duration, Instant};

use synaps_client::transcript::docs;

use crate::pdf_fonts::{self, Fonts};
use crate::pdf_proto::{self as proto, Code, Decoder, Expect, FontEntry, HelloReply, RenderReq, Reply, Violation};
use crate::pdf_sandbox;
use crate::wirefiles::Lend;
use crate::work::{FILE_WORK_BYTES, Reserve};

const MIB: u64 = 1 << 20;
/// What the parent keeps of the helper's stderr (never shown, never logged
/// verbatim: it could echo document text).
pub(crate) const STDERR_KEEP: usize = 4096;
/// Reads of a pipe per turn (R199-01): the deadline and a cancel are
/// looked at between turns, however fast the helper writes.
const DRAIN_READS: usize = 16;

/// The helper's settings (§2), provisional until the native runs (G1).
#[derive(Clone, Debug)]
pub(crate) struct Config {
    pub program: PathBuf,
    pub args: Vec<OsString>,
    /// Tests only; the helper is spawned with an empty environment.
    pub env: Vec<(OsString, OsString)>,
    /// `PDF_HELPER_BYTES`: the allocator's cap.
    pub helper_bytes: u64,
    /// `RLIMIT_AS` after Hello is VmSize + `helper_bytes` + this.
    pub as_headroom: u64,
    /// `RLIMIT_AS` from exec to Hello.
    pub as_backstop: u64,
    pub cpu_limit_s: u64,
    /// Quit and replace between requests past this much CPU.
    pub cpu_recycle: Duration,
    pub hello_time: Duration,
    pub open_time: Duration,
    pub page_time: Duration,
    pub close_time: Duration,
    /// One deadline for writing Quit and observing the exit.
    pub quit_time: Duration,
    pub strand_after: Duration,
    /// Helper failures a window may have in `respawn_window` before it pauses.
    pub respawns: usize,
    pub respawn_window: Duration,
    /// What Hello asks the helper to install, and which caps it must report.
    pub ask: u16,
    pub mandatory: u32,
    /// The CJK faces passed at each spawn (§6.2).
    pub faces: Faces,
}

/// Which CJK faces a helper is passed (§6.1, §6.2).
#[derive(Clone, Debug)]
pub(crate) enum Faces {
    /// None: every collection is reported missing (tests).
    #[cfg_attr(not(test), allow(dead_code))]
    None,
    /// This process's, chosen once ([`pdf_fonts::system`]).
    System,
    /// These (tests).
    #[cfg_attr(not(test), allow(dead_code))]
    Given(Arc<Fonts>),
}

impl Faces {
    fn get(&self) -> Option<Arc<Fonts>> {
        match self {
            Faces::None => None,
            Faces::System => Some(pdf_fonts::system()),
            Faces::Given(f) => Some(f.clone()),
        }
    }
}

impl Config {
    /// P3a on Linux: the desk's own binary, the rlimits, `PDEATHSIG`,
    /// no-new-privs, seccomp policy v1 and `NPROC` 0 all mandatory.
    pub(crate) fn linux() -> Self {
        Config {
            program: PathBuf::from("/proc/self/exe"),
            args: vec!["--pdf-helper".into()],
            env: Vec::new(),
            helper_bytes: 384 * MIB,
            as_headroom: 64 * MIB,
            as_backstop: 1024 * MIB,
            cpu_limit_s: 300,
            cpu_recycle: Duration::from_secs(240),
            hello_time: Duration::from_secs(1),
            open_time: Duration::from_secs(2),
            page_time: Duration::from_secs(5),
            close_time: Duration::from_secs(1),
            quit_time: Duration::from_millis(250),
            strand_after: Duration::from_secs(2),
            respawns: 3,
            respawn_window: Duration::from_secs(60),
            ask: proto::ASK_SECCOMP | proto::ASK_NPROC,
            mandatory: proto::CAP_NO_NEW_PRIVS | proto::CAP_SECCOMP | proto::CAP_NPROC,
            faces: Faces::System,
        }
    }

    /// The helper charge: the most a live helper may hold of its own.
    fn charge_bytes(&self) -> u64 {
        self.helper_bytes + self.as_headroom
    }
}

// ---- failures --------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Phase {
    Hello,
    Write,
    Read,
    Quit,
}

/// Why a helper was ended. Every one of these kills it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Failure {
    Spawn(String),
    Deadline(Phase),
    /// EOF or a broken pipe: it exited or closed its end.
    Gone(Phase),
    Violation(String),
    /// Hello failed the acceptance matrix, or a control didn't verify.
    Rejected(String),
    Cancelled,
    /// A wire PDF's base64 didn't stream as exactly its checked length
    /// (`p3b-source.md` §5): a desk bug, since its check read it whole.
    /// The helper holds half an Open, so it's ended.
    Mismatch,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum PdfError {
    /// The helper's answer for this document or page.
    Doc(Code),
    /// A page size failed validation (§4.2): the document is refused.
    PageSize(u32),
    TooLarge,
    /// The helper failed; `allocator`: its allocator refused first (§3.2).
    Helper {
        failure: Failure,
        allocator: bool,
    },
    /// Mandatory setup failed: no Open follows until an explicit retry.
    Disabled(String),
    /// `PDF_RESPAWNS` failures within a minute: paused until a retry.
    Paused,
    /// The previous helper's exit hasn't been observed yet (§4.5).
    Stranded,
    /// The app-wide helper or raster budget is spent.
    NoBudget,
    /// The window's work budget has no room for an Open's stream buffer
    /// (§5): refused before anything is written.
    NoWork,
    /// Its view no longer wants it (closed, hidden or superseded,
    /// `p3b-source.md` §6): answered unrun.
    Closed,
}

impl From<Violation> for Failure {
    fn from(v: Violation) -> Self {
        Failure::Violation(v.0)
    }
}

// ---- budgets: charges that follow the process --------------------------------------------

pub(crate) use crate::budget::{Budget, Charge};

/// App-wide: four helpers' worth, and 256 MiB of rasters in flight for
/// renders that bring no charge of their own (the survival run's). A
/// window's are paid from its viewers' budget ([`crate::images::VIEWER_BYTES`],
/// R228-01): its service's own is none ([`crate::pdf_window::own_service`]).
pub(crate) fn budgets() -> (Arc<Budget>, Arc<Budget>) {
    static B: OnceLock<(Arc<Budget>, Arc<Budget>)> = OnceLock::new();
    B.get_or_init(|| (Budget::new(4 * Config::linux().charge_bytes()), Budget::new(256 * MIB))).clone()
}

// ---- the slot and the reaper (§4.5) -------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SlotPhase {
    Free,
    Live,
    /// Killed; its exit not yet observed.
    Dying,
    /// Dying for longer than `strand_after`: still charged, never replaced.
    Stranded,
}

/// A window's one helper place.
#[derive(Clone, Debug)]
pub(crate) struct Slot(Arc<Mutex<SlotPhase>>);

impl Slot {
    pub(crate) fn new() -> Self {
        Slot(Arc::new(Mutex::new(SlotPhase::Free)))
    }

    pub(crate) fn phase(&self) -> SlotPhase {
        *self.0.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn set(&self, p: SlotPhase) {
        *self.0.lock().unwrap_or_else(|e| e.into_inner()) = p;
    }
}

/// What a look at a process's exit found.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Look {
    Running,
    /// Exited and still unreaped: its number, and its group's, are still
    /// this parent's.
    Exited,
    /// Reaped already (ECHILD): its number may be anyone's now.
    Gone,
}

/// A process whose exit the reaper waits for. Seeing the exit and reaping
/// it are separate, so the group is killed while the leader still pins its
/// number (R199-03).
pub(crate) trait Exit: Send {
    /// Non-blocking, and never reaps.
    fn look(&mut self) -> Look;
    fn kill_group(&self);
    /// Reaps it: its exit, described.
    fn reap(&mut self) -> String;
}

struct ChildExit {
    child: Child,
    pgid: i32,
}

impl Exit for ChildExit {
    fn look(&mut self) -> Look {
        look(self.child.id())
    }

    fn kill_group(&self) {
        kill_group(self.pgid);
    }

    fn reap(&mut self) -> String {
        match self.child.try_wait() {
            Ok(Some(s)) => describe(s),
            Ok(None) => "unknown".into(),
            Err(e) => format!("gone ({e})"),
        }
    }
}

fn describe(s: std::process::ExitStatus) -> String {
    use std::os::unix::process::ExitStatusExt;
    match (s.code(), s.signal()) {
        (Some(c), _) => format!("exit {c}"),
        (_, Some(sig)) => format!("signal {sig}"),
        _ => "unknown".into(),
    }
}

fn kill_group(pgid: i32) {
    if pgid > 0 {
        // SAFETY: a signal to a process group this parent created.
        unsafe { libc::kill(-pgid, libc::SIGKILL) };
    }
}

struct Dying {
    id: u64,
    exit: Box<dyn Exit>,
    slot: Slot,
    charges: Vec<Charge>,
    since: Instant,
    next: Instant,
    backoff: Duration,
}

#[derive(Default)]
struct ReaperState {
    dying: Vec<Dying>,
    running: bool,
    /// The last exits seen, for attribution (`--pdf-survival`).
    exits: VecDeque<(u64, String)>,
}

/// Owns every killed helper until its exit is observed: one thread, not a
/// window's, polling 20 ms backing off to 1 s, for as long as the desk runs.
pub(crate) struct Reaper {
    state: Mutex<ReaperState>,
    bell: Condvar,
    strand_after: Duration,
    /// Tests: while set, the exits adopted are withheld from the reaper.
    #[cfg(test)]
    pub(crate) hold: Arc<AtomicBool>,
}

const REAP_FIRST: Duration = Duration::from_millis(20);
const REAP_MOST: Duration = Duration::from_secs(1);

impl Reaper {
    pub(crate) fn new(strand_after: Duration) -> Arc<Self> {
        Arc::new(Reaper {
            state: Mutex::new(ReaperState::default()),
            bell: Condvar::new(),
            strand_after,
            #[cfg(test)]
            hold: Arc::new(AtomicBool::new(false)),
        })
    }

    pub(crate) fn global() -> Arc<Self> {
        static R: OnceLock<Arc<Reaper>> = OnceLock::new();
        R.get_or_init(|| Reaper::new(Config::linux().strand_after)).clone()
    }

    /// Takes `exit` with its slot and charges; the slot is Dying from now.
    pub(crate) fn adopt(self: &Arc<Self>, id: u64, exit: Box<dyn Exit>, slot: Slot, charges: Vec<Charge>) {
        #[cfg(test)]
        let exit = tests::held(exit, &self.hold);
        slot.set(SlotPhase::Dying);
        let now = Instant::now();
        let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
        st.dying.push(Dying { id, exit, slot, charges, since: now, next: now, backoff: REAP_FIRST });
        if !st.running {
            st.running = true;
            let me = self.clone();
            std::thread::Builder::new().name("pdf-reaper".into()).spawn(move || me.run()).expect("the reaper's thread");
        }
        self.bell.notify_all();
    }

    /// The exit seen for helper `id`, if it has been.
    pub(crate) fn exit_of(&self, id: u64) -> Option<String> {
        let st = self.state.lock().unwrap_or_else(|e| e.into_inner());
        st.exits.iter().find(|e| e.0 == id).map(|e| e.1.clone())
    }

    #[cfg(test)]
    pub(crate) fn pending(&self) -> usize {
        self.state.lock().unwrap_or_else(|e| e.into_inner()).dying.len()
    }

    fn run(&self) {
        let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
        loop {
            let now = Instant::now();
            let mut i = 0;
            while i < st.dying.len() {
                let d = &mut st.dying[i];
                if d.next > now {
                    i += 1;
                    continue;
                }
                let seen = d.exit.look();
                if seen != Look::Running {
                    let how = if seen == Look::Exited {
                        // Forked leftovers die with the group, once more,
                        // while the unreaped leader still pins its number.
                        d.exit.kill_group();
                        d.exit.reap()
                    } else {
                        // Reaped elsewhere: its number is no longer ours to
                        // signal.
                        "gone".into()
                    };
                    let Dying { id, slot, charges, .. } = st.dying.swap_remove(i);
                    // The charges go back before the slot reads Free:
                    // whoever sees it free sees the budget released.
                    drop(charges);
                    slot.set(SlotPhase::Free);
                    st.exits.push_back((id, how));
                    if st.exits.len() > 64 {
                        st.exits.pop_front();
                    }
                    continue;
                }
                if now.duration_since(d.since) >= self.strand_after {
                    d.slot.set(SlotPhase::Stranded);
                }
                d.next = now + d.backoff;
                d.backoff = (d.backoff * 2).min(REAP_MOST);
                i += 1;
            }
            st = match st.dying.iter().map(|d| d.next).min() {
                None => self.bell.wait(st).unwrap_or_else(|e| e.into_inner()),
                Some(t) => self.bell.wait_timeout(st, t.saturating_duration_since(Instant::now())).unwrap_or_else(|e| e.into_inner()).0,
            };
        }
    }
}

// ---- the interruptible wait ---------------------------------------------------------------

/// A pipe in every poll: a cancel, a window close or a desk quit ends the
/// wait at once.
#[derive(Debug)]
pub(crate) struct Wake {
    r: RawFd,
    w: RawFd,
    cancel: AtomicBool,
    closing: AtomicBool,
    /// The queue's boundary (R199-02): work sent in an earlier epoch fails
    /// with the failure that ended it, unrun.
    boundary: Mutex<(u64, Option<PdfError>)>,
}

impl Wake {
    pub(crate) fn new() -> io::Result<Arc<Self>> {
        let mut fds = [0; 2];
        // SAFETY: a two-int array for pipe2.
        if unsafe { libc::pipe2(fds.as_mut_ptr(), libc::O_CLOEXEC | libc::O_NONBLOCK) } != 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(Arc::new(Wake {
            r: fds[0],
            w: fds[1],
            cancel: AtomicBool::new(false),
            closing: AtomicBool::new(false),
            boundary: Mutex::new((0, None)),
        }))
    }

    /// Ends the operation in flight (and its helper).
    pub(crate) fn cancel(&self) {
        self.cancel.store(true, Ordering::SeqCst);
        // SAFETY: one byte from a static buffer to our own pipe.
        unsafe { libc::write(self.w, b"!".as_ptr().cast(), 1) };
    }

    /// The window is going: every operation from now on is cancelled.
    pub(crate) fn close(&self) {
        self.closing.store(true, Ordering::SeqCst);
        self.cancel();
    }

    /// The epoch work sent now belongs to.
    pub(crate) fn epoch(&self) -> u64 {
        self.boundary.lock().unwrap_or_else(|e| e.into_inner()).0
    }

    /// A failure: everything sent before now fails with `why`.
    pub(crate) fn fail_queued(&self, why: PdfError) {
        let mut b = self.boundary.lock().unwrap_or_else(|e| e.into_inner());
        b.0 += 1;
        b.1 = Some(why);
    }

    /// The failure work sent in `epoch` fails with, if a boundary came since.
    pub(crate) fn stale(&self, epoch: u64) -> Option<PdfError> {
        let b = self.boundary.lock().unwrap_or_else(|e| e.into_inner());
        if epoch < b.0 { b.1.clone() } else { None }
    }

    /// Forgets a cancel aimed at no operation.
    pub(crate) fn clear(&self) {
        self.cancel.store(false, Ordering::SeqCst);
        self.drain();
    }

    /// At most [`DRAIN_READS`] reads: bounded work, whatever is written.
    fn drain(&self) {
        let mut b = [0u8; 64];
        for _ in 0..DRAIN_READS {
            // SAFETY: reads into a stack buffer from our own non-blocking pipe.
            if unsafe { libc::read(self.r, b.as_mut_ptr().cast(), b.len()) } <= 0 {
                return;
            }
        }
    }

    pub(crate) fn closing(&self) -> bool {
        self.closing.load(Ordering::SeqCst)
    }

    fn cancelled(&self) -> bool {
        self.cancel.load(Ordering::SeqCst) || self.closing()
    }
}

impl Drop for Wake {
    fn drop(&mut self) {
        // SAFETY: closing the two ends this owns.
        unsafe {
            libc::close(self.r);
            libc::close(self.w);
        }
    }
}

// ---- /proc: what the parent verifies itself ----------------------------------------------

#[derive(Debug, Default, PartialEq)]
pub(crate) struct ProcStatus {
    pub vm_size_kb: u64,
    pub vm_peak_kb: u64,
    pub vm_hwm_kb: u64,
    pub no_new_privs: u64,
    pub seccomp: u64,
    pub seccomp_filters: u64,
    pub threads: u64,
}

pub(crate) fn parse_status(s: &str) -> ProcStatus {
    let mut p = ProcStatus::default();
    for line in s.lines() {
        let Some((k, v)) = line.split_once(':') else { continue };
        let Some(n) = v.split_whitespace().next().and_then(|n| n.parse().ok()) else { continue };
        match k {
            "VmSize" => p.vm_size_kb = n,
            "VmPeak" => p.vm_peak_kb = n,
            "VmHWM" => p.vm_hwm_kb = n,
            "NoNewPrivs" => p.no_new_privs = n,
            "Seccomp" => p.seccomp = n,
            "Seccomp_filters" => p.seccomp_filters = n,
            "Threads" => p.threads = n,
            _ => {}
        }
    }
    p
}

/// A soft limit from `/proc/<pid>/limits`: `None` for unlimited or absent.
pub(crate) fn limit(s: &str, name: &str) -> Option<u64> {
    let line = s.lines().find(|l| l.starts_with(name) && l[name.len()..].starts_with("  "))?;
    line[name.len()..].split_whitespace().next()?.parse().ok()
}

pub(crate) fn proc_status(pid: u32) -> io::Result<ProcStatus> {
    Ok(parse_status(&std::fs::read_to_string(format!("/proc/{pid}/status"))?))
}

/// User + system CPU from `/proc/<pid>/stat`.
pub(crate) fn cpu_time(pid: u32) -> Option<Duration> {
    let s = std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    // Fields after the command's closing parenthesis start at field 3.
    let rest = &s[s.rfind(')')? + 1..];
    let f: Vec<&str> = rest.split_whitespace().collect();
    let ticks: u64 = f.get(11)?.parse::<u64>().ok()? + f.get(12)?.parse::<u64>().ok()?;
    // SAFETY: sysconf with a constant.
    let hz = unsafe { libc::sysconf(libc::_SC_CLK_TCK) }.max(1) as u64;
    Some(Duration::from_millis(ticks * 1000 / hz))
}

/// What Hello must say (§4.6), for this helper.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Accept {
    pub mandatory: u32,
    pub fonts: usize,
    /// The hash of policy v1 built for this helper's pid.
    pub filter: u64,
}

/// The acceptance matrix: `Err` names the first row that failed.
pub(crate) fn accept_hello(h: &HelloReply, a: &Accept) -> Result<(), String> {
    if h.version != proto::VERSION {
        return Err(format!("version {}", h.version));
    }
    if h.engine != proto::ENGINE_HAYRO {
        return Err(format!("engine {}", h.engine));
    }
    if h.compat != proto::COMPAT {
        return Err("compat".into());
    }
    if h.caps & !proto::CAPS_KNOWN != 0 {
        return Err(format!("unknown caps {:#x}", h.caps & !proto::CAPS_KNOWN));
    }
    if h.caps & a.mandatory != a.mandatory {
        return Err(format!("missing caps {:#x}", a.mandatory & !h.caps));
    }
    let landlock = h.caps & proto::CAP_LANDLOCK_FS != 0;
    if landlock != (h.landlock_abi != 0) {
        return Err(format!("Landlock ABI {} with caps {:#x}", h.landlock_abi, h.caps));
    }
    let want_filter = if h.caps & proto::CAP_SECCOMP != 0 { a.filter } else { 0 };
    if h.filter != want_filter || (h.caps & proto::CAP_SECCOMP != 0 && want_filter == 0) {
        return Err("seccomp filter".into());
    }
    let want_fonts = supplied(a.fonts);
    if h.fonts != want_fonts {
        return Err(format!("fonts {:#x}, supplied {}", h.fonts, a.fonts));
    }
    if h.reserved != [0; 3] {
        return Err("reserved bytes".into());
    }
    Ok(())
}

/// Hello's fonts bits for `n` entries supplied: bit k for each entry k.
fn supplied(n: usize) -> u8 {
    ((1u16 << n) - 1) as u8
}

/// The faces a refused Hello says didn't map (bit k: entry k), when that's
/// all that's wrong with it (§4.6): no bit set past those supplied, and
/// every other row holds. Those are dropped for the next spawn; a Hello
/// wrong in any other way drops none.
pub(crate) fn unmapped(h: &HelloReply, a: &Accept) -> u8 {
    let all = supplied(a.fonts);
    let rest = accept_hello(&HelloReply { fonts: all, ..*h }, a).is_ok();
    if rest && h.fonts & !all == 0 { all & !h.fonts } else { 0 }
}

/// The `/proc` row of the matrix: the rlimits as set, no-new-privs and
/// seccomp as claimed, and the fd inventory (the three pipes only).
pub(crate) fn verify_proc(pid: u32, cfg: &Config) -> Result<(), String> {
    let st = proc_status(pid).map_err(|e| format!("status: {e}"))?;
    if cfg.mandatory & proto::CAP_NO_NEW_PRIVS != 0 && st.no_new_privs != 1 {
        return Err("NoNewPrivs".into());
    }
    // A filter count is corroboration only: inherited filters add to it.
    if cfg.mandatory & proto::CAP_SECCOMP != 0 && (st.seccomp != 2 || st.seccomp_filters < 1) {
        return Err(format!("Seccomp {} with {} filters", st.seccomp, st.seccomp_filters));
    }
    let lim = std::fs::read_to_string(format!("/proc/{pid}/limits")).map_err(|e| format!("limits: {e}"))?;
    let mut want = vec![
        ("Max cpu time", cfg.cpu_limit_s),
        ("Max file size", 0),
        ("Max core file size", 0),
        ("Max open files", NOFILE),
        ("Max address space", cfg.as_backstop),
    ];
    if cfg.mandatory & proto::CAP_NPROC != 0 {
        want.push(("Max processes", 0));
    }
    for (name, v) in want {
        if limit(&lim, name) != Some(v) {
            return Err(format!("{name}: {:?}, not {v}", limit(&lim, name)));
        }
    }
    let mut fds: Vec<u32> = std::fs::read_dir(format!("/proc/{pid}/fd"))
        .map_err(|e| format!("fd: {e}"))?
        .filter_map(|e| e.ok()?.file_name().to_str()?.parse().ok())
        .collect();
    fds.sort_unstable();
    if fds != [0, 1, 2] {
        return Err(format!("fds {fds:?}"));
    }
    Ok(())
}

const NOFILE: u64 = 16;

/// Whether `pid`, a child of this process, has exited; it stays unreaped
/// (`WNOWAIT`): the reaper owns that.
pub(crate) fn exited(pid: u32) -> bool {
    look(pid) == Look::Exited
}

/// `pid`'s exit, seen without reaping it. ECHILD only is Gone; any other
/// error is looked at again later.
fn look(pid: u32) -> Look {
    // SAFETY: an all-zero siginfo_t is valid; waitid writes it.
    let mut info: libc::siginfo_t = unsafe { std::mem::zeroed() };
    // SAFETY: waitid on our own child, without reaping it.
    let r = unsafe { libc::waitid(libc::P_PID, pid, &mut info, libc::WEXITED | libc::WNOHANG | libc::WNOWAIT) };
    if r != 0 {
        return if io::Error::last_os_error().raw_os_error() == Some(libc::ECHILD) { Look::Gone } else { Look::Running };
    }
    // SAFETY: si_pid is set when waitid found a child that changed state.
    if unsafe { info.si_pid() } != 0 { Look::Exited } else { Look::Running }
}

/// How long a helper that failed verification gets to show it was exiting.
const EXIT_LOOK: Duration = Duration::from_millis(250);

/// Whether `pid` has exited, or does within `limit`.
pub(crate) fn exited_within(pid: u32, limit: Duration) -> bool {
    let until = Instant::now() + limit;
    loop {
        if exited(pid) {
            return true;
        }
        if Instant::now() >= until {
            return false;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
}

// ---- one helper process -------------------------------------------------------------------

/// A live, accepted helper.
pub(crate) struct Helper {
    id: u64,
    /// Looked at, killed and reaped through [`Exit`]: the same order as
    /// the reaper's (R199-03).
    exit: Box<dyn Exit>,
    stdin: ChildStdin,
    stdout: ChildStdout,
    stderr: Option<ChildStderr>,
    pid: u32,
    req: u32,
    /// Documents open in it, least recently used first; only the parent
    /// closes them.
    open: Vec<(u32, u32)>,
    stderr_kept: Vec<u8>,
    stderr_total: u64,
    charge: Charge,
    as_limit: u64,
}

fn set_nonblocking(fd: RawFd) -> io::Result<()> {
    // SAFETY: fcntl on a descriptor this process owns.
    unsafe {
        let fl = libc::fcntl(fd, libc::F_GETFL);
        if fl < 0 || libc::fcntl(fd, libc::F_SETFL, fl | libc::O_NONBLOCK) < 0 {
            return Err(io::Error::last_os_error());
        }
    }
    Ok(())
}

/// The helper, spawned: the three pipes, and `fonts` (descriptors the
/// parent holds, [`proto::FONTS_MAX`] at most) inherited for its Hello.
fn spawn_child(cfg: &Config, fonts: &[RawFd]) -> io::Result<Child> {
    let mut c = Command::new(&cfg.program);
    c.args(&cfg.args)
        .env_clear()
        .envs(cfg.env.iter().map(|(k, v)| (k, v)))
        .current_dir("/")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .process_group(0);
    let limits = [
        (libc::RLIMIT_AS, cfg.as_backstop),
        (libc::RLIMIT_CPU, cfg.cpu_limit_s),
        (libc::RLIMIT_FSIZE, 0),
        (libc::RLIMIT_CORE, 0),
        (libc::RLIMIT_NOFILE, NOFILE),
    ];
    // Copied before the fork: the child only reads it.
    let keep = fonts.to_vec();
    // SAFETY: getpid before the fork.
    let parent = unsafe { libc::getpid() };
    // SAFETY: after fork in a threaded parent: only async-signal-safe calls
    // (setrlimit, prctl, getppid, fcntl), on values computed before the fork, and
    // no allocation (`last_os_error` doesn't allocate).
    unsafe {
        c.pre_exec(move || {
            for (res, v) in limits {
                let r = libc::rlimit { rlim_cur: v, rlim_max: v };
                if libc::setrlimit(res, &r) != 0 {
                    return Err(io::Error::last_os_error());
                }
            }
            if libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGKILL, 0, 0, 0) != 0 {
                return Err(io::Error::last_os_error());
            }
            // The parent may have died before the prctl: then nothing would.
            if libc::getppid() != parent {
                return Err(io::Error::from_raw_os_error(libc::ESRCH));
            }
            // Nothing but the three pipes crosses the exec: a descriptor
            // some library left inheritable (a jobserver's, a display's)
            // closes there. Marked, not closed: std's own exec-error pipe
            // must stay open until the exec.
            if libc::syscall(libc::SYS_close_range, 3u32, u32::MAX, libc::CLOSE_RANGE_CLOEXEC) != 0 {
                for fd in 3..4096 {
                    libc::fcntl(fd, libc::F_SETFD, libc::FD_CLOEXEC);
                }
            }
            // And the faces, at the numbers Hello names (§6.2): the helper
            // maps and closes them before its lockdown.
            for &fd in &keep {
                if libc::fcntl(fd, libc::F_SETFD, 0) != 0 {
                    return Err(io::Error::last_os_error());
                }
            }
            Ok(())
        });
    }
    c.spawn()
}

impl Helper {
    /// Spawn, Hello, the acceptance matrix, `/proc`, then `RLIMIT_AS` to
    /// VmSize + bytes + headroom, read back. Any failure kills it. The
    /// faces are found first (the process's first spawn chooses them),
    /// outside Hello's deadline. Those `dropped` aren't passed; those its
    /// Hello says didn't map are added (§4.6).
    fn start(
        cfg: &Config,
        id: u64,
        wake: &Wake,
        reaper: &Arc<Reaper>,
        slot: &Slot,
        charge: Charge,
        dropped: &mut Vec<FontEntry>,
    ) -> Result<Helper, Failure> {
        let faces = cfg.faces.get();
        let (fds, fonts) = faces.as_deref().map(|f| f.for_spawn(dropped)).unwrap_or_default();
        let born = Instant::now();
        let mut child = spawn_child(cfg, &fds).map_err(|e| Failure::Spawn(e.to_string()))?;
        let pid = child.id();
        let (stdin, stdout, stderr) = (child.stdin.take(), child.stdout.take(), child.stderr.take());
        let (Some(stdin), Some(stdout), Some(stderr)) = (stdin, stdout, stderr) else {
            kill_group(pid as i32);
            reaper.adopt(id, Box::new(ChildExit { child, pgid: pid as i32 }), slot.clone(), vec![charge]);
            return Err(Failure::Spawn("pipes".into()));
        };
        let mut h = Helper {
            id,
            exit: Box::new(ChildExit { child, pgid: pid as i32 }),
            stdin,
            stdout,
            stderr: Some(stderr),
            pid,
            req: 0,
            open: Vec::new(),
            stderr_kept: Vec::new(),
            stderr_total: 0,
            charge,
            as_limit: cfg.as_backstop,
        };
        slot.set(SlotPhase::Live);
        match h.hello(cfg, &fonts, wake, born + cfg.hello_time, dropped) {
            Ok(()) => Ok(h),
            Err(f) => {
                h.kill(reaper, slot, Vec::new());
                Err(f)
            }
        }
    }

    fn hello(
        &mut self,
        cfg: &Config,
        fonts: &[FontEntry],
        wake: &Wake,
        deadline: Instant,
        dropped: &mut Vec<FontEntry>,
    ) -> Result<(), Failure> {
        for fd in [self.stdin.as_raw_fd(), self.stdout.as_raw_fd()].into_iter().chain(self.stderr.as_ref().map(|e| e.as_raw_fd())) {
            set_nonblocking(fd).map_err(|e| Failure::Spawn(e.to_string()))?;
        }
        let frame = proto::hello_req(cfg.ask, cfg.helper_bytes, fonts);
        let reply = self.exchange(&[&frame], Expect::Hello, deadline, wake).map_err(|f| match f {
            Failure::Deadline(_) => Failure::Deadline(Phase::Hello),
            Failure::Gone(_) => Failure::Gone(Phase::Hello),
            f => f,
        })?;
        let Reply::Hello(h) = reply else { return Err(Failure::Violation("not a Hello".into())) };
        let accept = Accept { mandatory: cfg.mandatory, fonts: fonts.len(), filter: pdf_sandbox::program_hash(self.pid) };
        if let Err(why) = accept_hello(&h, &accept) {
            // Refused; a face it didn't map, when that's all that's wrong
            // with it, is dropped for the spawn after (§4.6).
            let bits = unmapped(&h, &accept);
            dropped.extend(fonts.iter().enumerate().filter(|(k, _)| (bits >> k) & 1 != 0).map(|(_, e)| *e));
            return Err(Failure::Rejected(why));
        }
        // A helper that exits after its Hello takes its /proc with it: that
        // is a helper gone, not a control that didn't verify.
        // An exiting process's /proc is root's from the moment its memory
        // goes, before it is a zombie: the exit gets a short, bounded look.
        let pid = self.pid;
        let look = deadline.saturating_duration_since(Instant::now()).min(EXIT_LOOK);
        let unverified = |e: String| if exited_within(pid, look) { Failure::Gone(Phase::Hello) } else { Failure::Rejected(e) };
        verify_proc(self.pid, cfg).map_err(unverified)?;
        let st = proc_status(self.pid).map_err(|e| unverified(format!("status: {e}")))?;
        let limit = st.vm_size_kb * 1024 + cfg.helper_bytes + cfg.as_headroom;
        let r = libc::rlimit { rlim_cur: limit, rlim_max: limit };
        // SAFETY: lowering a limit of our own child.
        if unsafe { libc::prlimit(self.pid as i32, libc::RLIMIT_AS, &r, std::ptr::null_mut()) } != 0 {
            return Err(unverified(format!("prlimit: {}", io::Error::last_os_error())));
        }
        let lim = std::fs::read_to_string(format!("/proc/{}/limits", self.pid)).map_err(|e| unverified(e.to_string()))?;
        if limit_of(&lim) != Some(limit) {
            return Err(Failure::Rejected("address space limit not read back".into()));
        }
        self.as_limit = limit;
        Ok(())
    }

    #[cfg(test)]
    pub(crate) fn pid(&self) -> u32 {
        self.pid
    }

    #[cfg(test)]
    pub(crate) fn id(&self) -> u64 {
        self.id
    }

    /// Tests: its stdin, to reach a fake outside the protocol.
    #[cfg(test)]
    pub(crate) fn stdin_fd(&self) -> RawFd {
        self.stdin.as_raw_fd()
    }

    fn next_req(&mut self) -> u32 {
        self.req = self.req.wrapping_add(1);
        self.req
    }

    /// One operation: write every part, then read one reply, all before
    /// `deadline`, interruptible by `wake`. Reads exactly what the reply's
    /// stages accept: nothing past it.
    fn exchange(&mut self, out: &[&[u8]], expect: Expect, deadline: Instant, wake: &Wake) -> Result<Reply, Failure> {
        self.send(&mut Parts::new(out), expect, deadline, wake)
    }

    /// One request, its parts written as `out` makes them (an Open's
    /// stream pulls its next chunk only once the one before is written),
    /// and its reply, all under the one deadline.
    fn send(&mut self, out: &mut dyn Outgoing, expect: Expect, deadline: Instant, wake: &Wake) -> Result<Reply, Failure> {
        // Nothing may be waiting before a request: that would be unsolicited.
        self.check_quiet()?;
        let mut dec = Decoder::new(expect);
        // Looked at every turn, every write and read, and before a reply is
        // accepted (R199-01).
        let stop = |writing: bool| {
            if wake.cancelled() {
                return Some(Failure::Cancelled);
            }
            (Instant::now() >= deadline).then_some(Failure::Deadline(if writing { Phase::Write } else { Phase::Read }))
        };
        loop {
            let writing = !out.part().is_empty();
            let now = Instant::now();
            if now >= deadline {
                return Err(Failure::Deadline(if writing { Phase::Write } else { Phase::Read }));
            }
            let ms = (deadline - now).as_micros().div_ceil(1000).min(i32::MAX as u128) as i32;
            let err_fd = self.stderr.as_ref().map_or(-1, |e| e.as_raw_fd());
            let mut fds = [
                pollfd(wake.r, libc::POLLIN),
                pollfd(err_fd, libc::POLLIN),
                pollfd(self.stdout.as_raw_fd(), libc::POLLIN),
                pollfd(if writing { self.stdin.as_raw_fd() } else { -1 }, libc::POLLOUT),
            ];
            // SAFETY: four valid pollfds.
            if unsafe { libc::poll(fds.as_mut_ptr(), fds.len() as libc::nfds_t, ms) } < 0 {
                let e = io::Error::last_os_error();
                if e.kind() == io::ErrorKind::Interrupted {
                    continue;
                }
                return Err(Failure::Spawn(format!("poll: {e}")));
            }
            // Checked every turn: the flag is set before the byte is written.
            if wake.cancelled() {
                return Err(Failure::Cancelled);
            }
            if fds[0].revents != 0 {
                wake.drain();
            }
            if fds[1].revents != 0 {
                self.drain_stderr();
            }
            if writing && fds[3].revents != 0 {
                loop {
                    let part = out.part();
                    if part.is_empty() {
                        break;
                    }
                    // Before each write, and so after each pull.
                    if let Some(f) = stop(true) {
                        return Err(f);
                    }
                    // SAFETY: writing an initialised slice to our pipe.
                    let n = unsafe { libc::write(self.stdin.as_raw_fd(), part.as_ptr().cast(), part.len()) };
                    if n < 0 {
                        let e = io::Error::last_os_error();
                        match e.kind() {
                            io::ErrorKind::WouldBlock => break,
                            io::ErrorKind::Interrupted => continue,
                            _ => return Err(Failure::Gone(Phase::Write)),
                        }
                    }
                    // A short write keeps its place in the part.
                    out.wrote(n as usize)?;
                }
            }
            if fds[2].revents != 0 {
                loop {
                    if let Some(f) = stop(!out.part().is_empty()) {
                        return Err(f);
                    }
                    let buf = dec.want();
                    // SAFETY: reading into the decoder's buffer, its length.
                    let n = unsafe { libc::read(self.stdout.as_raw_fd(), buf.as_mut_ptr().cast(), buf.len()) };
                    if n == 0 {
                        return Err(Failure::Gone(Phase::Read));
                    }
                    if n < 0 {
                        let e = io::Error::last_os_error();
                        match e.kind() {
                            io::ErrorKind::WouldBlock => break,
                            io::ErrorKind::Interrupted => continue,
                            _ => return Err(Failure::Gone(Phase::Read)),
                        }
                    }
                    if let Some(reply) = dec.filled(n as usize)? {
                        if !out.part().is_empty() {
                            return Err(Failure::Violation("a reply before the request was written".into()));
                        }
                        if let Some(f) = stop(false) {
                            return Err(f);
                        }
                        self.check_quiet()?;
                        return Ok(reply);
                    }
                }
            }
        }
    }

    /// stdout must have nothing waiting: a trailing or unsolicited frame is
    /// a violation, EOF means the helper has gone.
    fn check_quiet(&mut self) -> Result<(), Failure> {
        let mut fds = [pollfd(self.stdout.as_raw_fd(), libc::POLLIN)];
        // SAFETY: one valid pollfd, no wait.
        if unsafe { libc::poll(fds.as_mut_ptr(), 1, 0) } > 0 && fds[0].revents != 0 {
            let mut b = [0u8; 1];
            // SAFETY: one byte into a stack buffer.
            let n = unsafe { libc::read(self.stdout.as_raw_fd(), b.as_mut_ptr().cast(), 1) };
            return Err(if n == 0 { Failure::Gone(Phase::Read) } else { Failure::Violation("unsolicited bytes".into()) });
        }
        Ok(())
    }

    /// Keeps the first [`STDERR_KEEP`] bytes, counts the rest, never blocks,
    /// and reads at most [`DRAIN_READS`] times: what is left waits for the
    /// next turn, after the deadline and a cancel are looked at.
    fn drain_stderr(&mut self) {
        let Some(e) = &self.stderr else { return };
        let fd = e.as_raw_fd();
        let mut b = [0u8; 8192];
        for _ in 0..DRAIN_READS {
            // SAFETY: reading into a stack buffer.
            let n = unsafe { libc::read(fd, b.as_mut_ptr().cast(), b.len()) };
            if n == 0 {
                self.stderr = None;
                return;
            }
            if n < 0 {
                return;
            }
            let n = n as usize;
            self.stderr_total += n as u64;
            let room = STDERR_KEEP.saturating_sub(self.stderr_kept.len());
            self.stderr_kept.extend_from_slice(&b[..n.min(room)]);
        }
    }

    fn allocator_refused(&self) -> bool {
        self.stderr_kept.windows(proto::ALLOC_MARKER.len()).any(|w| w == proto::ALLOC_MARKER)
    }

    #[cfg(test)]
    pub(crate) fn stderr_seen(&self) -> (usize, u64) {
        (self.stderr_kept.len(), self.stderr_total)
    }

    /// The Failed path: SIGKILL to the group now, then the reaper owns it,
    /// its slot and its charges. Nothing here waits for the process.
    fn kill(mut self, reaper: &Arc<Reaper>, slot: &Slot, mut charges: Vec<Charge>) -> bool {
        // A leader reaped elsewhere (ECHILD) no longer owns its number.
        if self.exit.look() != Look::Gone {
            self.exit.kill_group();
        }
        self.drain_stderr();
        let refused = self.allocator_refused();
        charges.push(self.charge);
        drop((self.stdin, self.stdout, self.stderr));
        reaper.adopt(self.id, self.exit, slot.clone(), charges);
        refused
    }

    /// Quit: one deadline for writing `Q` and observing the exit. Past it,
    /// or on a cancel, the Failed path. `Ok(())`: exited and released here.
    fn quit(mut self, cfg: &Config, wake: &Wake, reaper: &Arc<Reaper>, slot: &Slot) -> Result<(), PdfError> {
        let deadline = Instant::now() + cfg.quit_time;
        let q = proto::quit_req();
        // Exited before `Q`: it didn't quit, whatever the write says (a
        // fork on another thread may hold its pipe's read end till that
        // fork's exec, and the write lands there).
        let dead = self.exit.look() == Look::Exited;
        // SAFETY: five bytes to our pipe (it has room: one request in flight).
        let wrote = !dead && unsafe { libc::write(self.stdin.as_raw_fd(), q.as_ptr().cast(), q.len()) } == q.len() as isize;
        loop {
            match self.exit.look() {
                // Reaped elsewhere (ECHILD): its number may be anyone's
                // now. Never signalled; nothing left for the reaper.
                Look::Gone => {
                    drop(self.charge);
                    slot.set(SlotPhase::Free);
                    return Ok(());
                }
                // The group first, while the unreaped leader pins its
                // number (R199-03); then reap.
                Look::Exited if wrote => {
                    self.exit.kill_group();
                    let _ = self.exit.reap();
                    drop(self.charge);
                    slot.set(SlotPhase::Free);
                    return Ok(());
                }
                _ => {}
            }
            let failure = if wake.cancelled() {
                Failure::Cancelled
            } else if Instant::now() >= deadline {
                Failure::Deadline(Phase::Quit)
            } else {
                let mut fds = [pollfd(wake.r, libc::POLLIN)];
                // SAFETY: one valid pollfd; a short wait, the exit polled after.
                unsafe { libc::poll(fds.as_mut_ptr(), 1, 2) };
                continue;
            };
            let allocator = self.kill(reaper, slot, Vec::new());
            return Err(PdfError::Helper { failure, allocator });
        }
    }
}

fn limit_of(lim: &str) -> Option<u64> {
    limit(lim, "Max address space")
}

fn pollfd(fd: RawFd, events: i16) -> libc::pollfd {
    libc::pollfd { fd, events, revents: 0 }
}

// ---- what a request writes -----------------------------------------------------------------

/// What a request writes, a part at a time, each made only once the one
/// before it is written.
trait Outgoing {
    /// What's left to write of the part being written; empty: all of it.
    fn part(&self) -> &[u8];
    /// `n` more bytes of it written; at its end, the next part is made.
    fn wrote(&mut self, n: usize) -> Result<(), Failure>;
}

/// Parts already in memory, written in order.
struct Parts<'a> {
    parts: &'a [&'a [u8]],
    seg: usize,
    off: usize,
}

impl<'a> Parts<'a> {
    fn new(parts: &'a [&'a [u8]]) -> Self {
        let mut p = Parts { parts, seg: 0, off: 0 };
        p.skip();
        p
    }

    fn skip(&mut self) {
        while self.seg < self.parts.len() && self.off == self.parts[self.seg].len() {
            self.seg += 1;
            self.off = 0;
        }
    }
}

impl Outgoing for Parts<'_> {
    fn part(&self) -> &[u8] {
        self.parts.get(self.seg).map_or(&[][..], |p| &p[self.off..])
    }

    fn wrote(&mut self, n: usize) -> Result<(), Failure> {
        self.off += n;
        self.skip();
        Ok(())
    }
}

/// Where an [`OpenStream`] is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum At {
    Request,
    Head,
    Body,
    End,
}

/// A wire PDF's Open (`p3b-source.md` §5): `O{len}`, then `chunks(len)`
/// frames, chunk *k* decoded from the base64 into the one buffer only once
/// chunk *k − 1* is written. Exactly `len` bytes: a short pull, a decode
/// error, or bytes past the last frame is [`Failure::Mismatch`]. The
/// parent holds the shared base64 and one decoded chunk, never more.
struct OpenStream<'a> {
    request: Vec<u8>,
    head: [u8; proto::HEADER],
    buf: Vec<u8>,
    dec: docs::Decoder<'a>,
    len: u32,
    /// The chunk the buffer holds.
    k: usize,
    at: At,
    off: usize,
    filled: usize,
}

impl<'a> OpenStream<'a> {
    /// Its buffer, at most one chunk, allocated here: its guard is taken
    /// before ([`Supervisor::ensure_open`]).
    fn new(request: Vec<u8>, src: &'a str, len: u32) -> Result<Self, Failure> {
        let dec = docs::Decoder::new(src).map_err(|_| Failure::Mismatch)?;
        let buf = vec![0; (len as usize).min(proto::CHUNK)];
        Ok(OpenStream { request, head: [0; proto::HEADER], buf, dec, len, k: 0, at: At::Request, off: 0, filled: 0 })
    }

    /// Chunk `k` pulled into the buffer, its header made; past the last,
    /// the source must be at its end.
    fn pull(&mut self) -> Result<(), Failure> {
        if self.k == proto::chunks(self.len) {
            self.at = At::End;
            return if self.dec.done() { Ok(()) } else { Err(Failure::Mismatch) };
        }
        let want = proto::chunk_len(self.len, self.k);
        let got = self.dec.pull(&mut self.buf[..want]).map_err(|_| Failure::Mismatch)?;
        if got != want {
            return Err(Failure::Mismatch);
        }
        (self.head, self.filled, self.at) = (proto::header(proto::K_CHUNK, want), want, At::Head);
        Ok(())
    }
}

impl Outgoing for OpenStream<'_> {
    fn part(&self) -> &[u8] {
        match self.at {
            At::Request => &self.request[self.off..],
            At::Head => &self.head[self.off..],
            At::Body => &self.buf[self.off..self.filled],
            At::End => &[],
        }
    }

    fn wrote(&mut self, n: usize) -> Result<(), Failure> {
        self.off += n;
        if !self.part().is_empty() {
            return Ok(());
        }
        self.off = 0;
        match self.at {
            At::Request => self.pull(),
            At::Head => {
                self.at = At::Body;
                Ok(())
            }
            At::Body => {
                self.k += 1;
                self.pull()
            }
            At::End => Ok(()),
        }
    }
}

// ---- the supervisor: one window's helper ---------------------------------------------------

/// A document, as its source the parent holds (P3b reads local files from
/// their validated handle one chunk at a time, later).
#[derive(Debug)]
pub(crate) struct DocBytes {
    pub doc: u32,
    pub gen_: u32,
    pub bytes: DocSource,
}

/// What a document is read from (`p3b-source.md` §5): its bytes whole
/// (`--pdf-survival`, the tests), or a wire PDF's base64 lent from its
/// window's ledger with its checked decoded length, decoded only as it's
/// streamed, one chunk at a time. Each job owns its own; a `Wire` one's
/// lend pins its source till the job drops.
#[derive(Debug)]
pub(crate) enum DocSource {
    Bytes(Arc<[u8]>),
    Wire { src: Lend, len: u32 },
}

impl DocSource {
    /// Its decoded length.
    fn len(&self) -> usize {
        match self {
            DocSource::Bytes(b) => b.len(),
            DocSource::Wire { len, .. } => *len as usize,
        }
    }
}

impl From<Arc<[u8]>> for DocSource {
    fn from(b: Arc<[u8]>) -> Self {
        DocSource::Bytes(b)
    }
}

impl From<Vec<u8>> for DocSource {
    fn from(b: Vec<u8>) -> Self {
        DocSource::Bytes(b.into())
    }
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct DocInfo {
    pub flags: u32,
    pub sizes: Vec<(f32, f32)>,
}

#[derive(Debug)]
pub(crate) struct Raster {
    pub w: u16,
    pub h: u16,
    pub flags: u32,
    pub rgba: Vec<u8>,
    pub charge: Charge,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
struct FailKey {
    doc: u32,
    gen_: u32,
    /// The page and the raster box's bucket; none for Open.
    page: Option<(u32, u32)>,
}

/// The box's bucket: its long side's power of two.
fn bucket(w: u16, h: u16) -> u32 {
    (w.max(h) as u32).next_power_of_two()
}

pub(crate) struct Supervisor {
    cfg: Config,
    wake: Arc<Wake>,
    reaper: Arc<Reaper>,
    slot: Slot,
    helpers: Arc<Budget>,
    rasters: Arc<Budget>,
    helper: Option<Helper>,
    docs: HashMap<(u32, u32), DocInfo>,
    failed: HashMap<FailKey, PdfError>,
    failures: VecDeque<Instant>,
    disabled: Option<String>,
    /// Faces a Hello said didn't map (§4.6): left out of every spawn
    /// after, a retry's too.
    dropped: Vec<FontEntry>,
    spawns: u64,
    /// Renders sent to a helper (tests: what ran, not answered unrun).
    rendered: u64,
    recycles: u64,
    /// The last helper ended, for attribution.
    last_ended: Option<u64>,
    /// The last spawn's start, if it started: spawn to Hello accepted
    /// (G7, `p3-pdf-spike.md` §8).
    start: Option<Duration>,
    /// Where an Open's stream buffer is reserved (§5): its window's work
    /// budget, or one of its own.
    work: Reserve,
    /// Source control posted by its window (§6).
    mail: Arc<Mutex<Mail>>,
}

impl Supervisor {
    pub(crate) fn new(cfg: Config, wake: Arc<Wake>, reaper: Arc<Reaper>, helpers: Arc<Budget>, rasters: Arc<Budget>) -> Self {
        Supervisor {
            cfg,
            wake,
            reaper,
            slot: Slot::new(),
            helpers,
            rasters,
            helper: None,
            docs: HashMap::new(),
            failed: HashMap::new(),
            failures: VecDeque::new(),
            disabled: None,
            dropped: Vec::new(),
            spawns: 0,
            rendered: 0,
            recycles: 0,
            last_ended: None,
            start: None,
            work: Reserve::own(FILE_WORK_BYTES),
            mail: Arc::default(),
        }
    }

    #[cfg(test)]
    pub(crate) fn slot(&self) -> SlotPhase {
        self.slot.phase()
    }

    #[cfg(test)]
    pub(crate) fn helper(&self) -> Option<&Helper> {
        self.helper.as_ref()
    }

    /// Its window's work budget, for its Opens' stream buffers.
    pub(crate) fn set_work(&mut self, work: Reserve) {
        self.work = work;
    }

    /// Tests: the documents it holds a `DocInfo` for, in order: the
    /// helper-open set's (§6).
    #[cfg(test)]
    pub(crate) fn doc_infos(&self) -> Vec<(u32, u32)> {
        let mut k: Vec<_> = self.docs.keys().copied().collect();
        k.sort_unstable();
        k
    }

    /// An explicit retry: forgets this document's failures, the pause and a
    /// failed setup; not the faces dropped, so a Hello refused for a face
    /// that didn't map is tried again without it (§4.6).
    pub(crate) fn retry(&mut self, doc: u32, gen_: u32) {
        self.failed.retain(|k, _| (k.doc, k.gen_) != (doc, gen_));
        self.failures.clear();
        self.disabled = None;
    }

    /// The document's page count and sizes, opening it in the helper.
    pub(crate) fn open(&mut self, d: &DocBytes) -> Result<DocInfo, PdfError> {
        let key = FailKey { doc: d.doc, gen_: d.gen_, page: None };
        if let Some(e) = self.failed.get(&key) {
            return Err(e.clone());
        }
        let r = self.ensure_open(d);
        if let Err(e) = &r {
            self.remember(key, e);
        }
        self.after_op();
        r
    }

    /// One page into a raster at most `box_w × box_h`, its bytes reserved
    /// from the service's raster budget (tests: a window's bring their own).
    #[cfg(test)]
    pub(crate) fn render(&mut self, d: &DocBytes, page: u32, scale: f32, box_w: u16, box_h: u16) -> Result<Raster, PdfError> {
        self.render_charged(d, page, scale, box_w, box_h, None)
    }

    /// [`Self::render`], its bytes paid by `charge` if given (a window's
    /// viewers' budget, reserved as its view sent it: R228-01), else
    /// reserved from the service's.
    fn render_charged(
        &mut self,
        d: &DocBytes,
        page: u32,
        scale: f32,
        box_w: u16,
        box_h: u16,
        charge: Option<Charge>,
    ) -> Result<Raster, PdfError> {
        let open_key = FailKey { doc: d.doc, gen_: d.gen_, page: None };
        let key = FailKey { doc: d.doc, gen_: d.gen_, page: Some((page, bucket(box_w, box_h))) };
        if let Some(e) = self.failed.get(&open_key).or_else(|| self.failed.get(&key)) {
            return Err(e.clone());
        }
        let r = match self.ensure_open(d) {
            Err(e) => {
                self.remember(open_key, &e);
                Err(e)
            }
            Ok(_) => {
                self.rendered += 1;
                let r = self.render_open(d, page, scale, box_w, box_h, charge);
                if let Err(e) = &r {
                    self.remember(key, e);
                }
                r
            }
        };
        self.after_op();
        r
    }

    /// Closes it in the helper, if it is open there.
    pub(crate) fn close(&mut self, doc: u32, gen_: u32) {
        self.docs.remove(&(doc, gen_));
        let _ = self.close_in_helper(doc, gen_);
    }

    /// Idle retirement, CPU recycling and `Job::Retire`: Quit under one
    /// deadline. An overrun is a helper failure.
    /// Takes the mailbox's whole map, detached, and applies it (§6):
    /// close, retry, or for a source gone its Close and its failure
    /// records dropped. `control`: a [`Job::Control`] dequeued, the only
    /// take that clears the poke.
    pub(crate) fn take_mail(&mut self, control: bool) {
        let batch = {
            let mut m = self.mail.lock().expect("the mailbox");
            m.poked &= !control;
            let batch = std::mem::take(&mut m.map);
            #[cfg(test)]
            {
                m.in_channel -= usize::from(control);
                m.batch_peak = m.batch_peak.max(batch.len());
                m.took(&batch);
            }
            batch
        };
        #[cfg(test)]
        self.pause_in_take(!batch.is_empty());
        for ((doc, gen_), r) in batch {
            if r.close || r.gone {
                self.close(doc, gen_);
            }
            if r.gone {
                self.failed.retain(|k, _| (k.doc, k.gen_) != (doc, gen_));
            } else if r.retry {
                self.retry(doc, gen_);
            }
        }
        #[cfg(test)]
        {
            self.mail.lock().expect("the mailbox").detached = 0;
        }
    }

    /// Tests: a batch taken, held detached until the test says go.
    #[cfg(test)]
    fn pause_in_take(&self, taken: bool) {
        let pause = if taken { self.mail.lock().expect("the mailbox").pause.take() } else { None };
        if let Some((there, go)) = pause {
            let _ = there.send(());
            let _ = go.recv();
        }
    }

    /// Runs one dequeued job; `stale`: the failure it fails with, unrun.
    fn run(&mut self, job: Job, stale: Option<PdfError>) {
        match job {
            Job::Open(d, reply) => {
                let r = match stale {
                    Some(e) => Err(e),
                    None => self.open(&d),
                };
                let _ = reply.send(r);
            }
            Job::Render { doc, page, scale, box_w, box_h, reply, charge } => {
                let r = match stale {
                    Some(e) => Err(e),
                    None => self.render_charged(&doc, page, scale, box_w, box_h, charge),
                };
                let _ = reply.send(r);
            }
            // Its view moved on or closed: dropped unrun, its reply sender
            // with it, which its answer reads as `Closed` (§5 "Terminal
            // answers").
            Job::For { want, seq, .. } if !crate::pdf_jobs::wanted(&want, seq) => {}
            Job::For { job, .. } => self.run(*job, stale),
            Job::Retire => self.retire(),
            Job::Status(reply) => {
                let _ = reply.send(self.status());
            }
            Job::Control => {}
            #[cfg(test)]
            Job::Hold { held, go } => {
                let _ = held.send(());
                let _ = go.recv();
            }
        }
    }

    pub(crate) fn retire(&mut self) {
        if let Some(h) = self.helper.take() {
            self.docs.clear();
            self.last_ended = Some(h.id);
            if let Err(e) = h.quit(&self.cfg, &self.wake, &self.reaper, &self.slot) {
                self.note_failure(e);
            }
        }
    }

    /// The window is going: the Failed path, now, with nothing counted.
    pub(crate) fn shutdown(&mut self) {
        if let Some(h) = self.helper.take() {
            self.docs.clear();
            self.last_ended = Some(h.id);
            h.kill(&self.reaper, &self.slot, Vec::new());
        }
    }

    fn remember(&mut self, key: FailKey, e: &PdfError) {
        let keep = match e {
            PdfError::Doc(_) | PdfError::PageSize(_) | PdfError::TooLarge => true,
            PdfError::Helper { failure, .. } => *failure != Failure::Cancelled,
            _ => false,
        };
        if keep {
            self.failed.insert(key, e.clone());
        }
    }

    /// A helper failed, now: wherever it happened (spawn, Hello and its
    /// rejection, Open, Render, Close, Quit), the one place it is counted
    /// for the respawn cap and the queue's boundary is set (R199-02). A
    /// cancel isn't one: it set its own boundary when it was asked for. A
    /// remembered failure or the disabled latch returned again isn't one
    /// either: it is an answer. [`Self::ensure_helper`]
    /// drops the counts past the window before it reads them (every
    /// failure ends a helper, so a spawn comes between any two).
    fn note_failure(&mut self, e: PdfError) -> PdfError {
        if !matches!(e, PdfError::Helper { failure: Failure::Cancelled, .. }) {
            self.failures.push_back(Instant::now());
            self.wake.fail_queued(e.clone());
        }
        e
    }

    /// The helper failed: everyone is told now, the process goes to the reaper.
    fn fail(&mut self, failure: Failure, charges: Vec<Charge>) -> PdfError {
        let Some(h) = self.helper.take() else { return PdfError::Helper { failure, allocator: false } };
        self.docs.clear();
        self.last_ended = Some(h.id);
        let allocator = h.kill(&self.reaper, &self.slot, charges);
        self.note_failure(PdfError::Helper { failure, allocator })
    }

    /// Between requests: CPU recycling (§2).
    fn after_op(&mut self) {
        let Some(h) = &self.helper else { return };
        if cpu_time(h.pid).is_some_and(|t| t >= self.cfg.cpu_recycle) {
            self.recycles += 1;
            self.retire();
        }
    }

    /// A live helper, spawning one if the slot is free.
    fn ensure_helper(&mut self) -> Result<(), PdfError> {
        if self.helper.is_some() {
            return Ok(());
        }
        if let Some(why) = &self.disabled {
            return Err(PdfError::Disabled(why.clone()));
        }
        let now = Instant::now();
        while self.failures.front().is_some_and(|&t| now.duration_since(t) > self.cfg.respawn_window) {
            self.failures.pop_front();
        }
        if self.failures.len() >= self.cfg.respawns {
            return Err(PdfError::Paused);
        }
        // Never spawn around a helper whose exit hasn't been seen: wait,
        // interruptibly, until the reaper frees the slot or strands it.
        let give_up = now + self.cfg.strand_after + Duration::from_secs(1);
        loop {
            match self.slot.phase() {
                SlotPhase::Free => break,
                SlotPhase::Stranded => return Err(PdfError::Stranded),
                SlotPhase::Live | SlotPhase::Dying if Instant::now() >= give_up => return Err(PdfError::Stranded),
                SlotPhase::Live | SlotPhase::Dying => {
                    if self.wake.cancelled() {
                        return Err(PdfError::Helper { failure: Failure::Cancelled, allocator: false });
                    }
                    let mut fds = [pollfd(self.wake.r, libc::POLLIN)];
                    // SAFETY: one valid pollfd, a short wait.
                    unsafe { libc::poll(fds.as_mut_ptr(), 1, 10) };
                }
            }
        }
        let charge = self.helpers.take(self.cfg.charge_bytes()).ok_or(PdfError::NoBudget)?;
        // Unique across windows: the reaper's exits are app-wide (N199-01).
        static NEXT: AtomicU64 = AtomicU64::new(0);
        self.spawns += 1;
        let id = (u64::from(std::process::id()) << 32) | ((NEXT.fetch_add(1, Ordering::Relaxed) + 1) & 0xffff_ffff);
        // Timed whole (G7): the faces' choice on the process's first spawn,
        // the spawn, Hello and its acceptance, `/proc` and `RLIMIT_AS`.
        self.start = None;
        let t = Instant::now();
        match Helper::start(&self.cfg, id, &self.wake, &self.reaper, &self.slot, charge, &mut self.dropped) {
            Ok(h) => {
                self.start = Some(t.elapsed());
                self.start = None; // RED
                self.helper = Some(h);
                Ok(())
            }
            Err(f) => {
                self.last_ended = Some(id);
                // A rejected Hello (§4.6) fails like any other spawn, with
                // its reason; the latch it sets is an answer from then on.
                let e = match f {
                    Failure::Rejected(why) => {
                        self.disabled = Some(why.clone());
                        PdfError::Disabled(why)
                    }
                    f => PdfError::Helper { failure: f, allocator: false },
                };
                Err(self.note_failure(e))
            }
        }
    }

    fn ensure_open(&mut self, d: &DocBytes) -> Result<DocInfo, PdfError> {
        let len = d.bytes.len();
        if len == 0 {
            return Err(PdfError::Doc(Code::Invalid));
        }
        if len > proto::DOC_MAX as usize {
            return Err(PdfError::TooLarge);
        }
        // Open in the helper already: no Open, so no stream buffer
        // (Shady #214, R214-01).
        if let Some(h) = self.helper.as_mut()
            && let Some(info) = self.docs.get(&(d.doc, d.gen_))
            && let Some(i) = h.open.iter().position(|&o| o == (d.doc, d.gen_))
        {
            let o = h.open.remove(i);
            h.open.push(o);
            return Ok(info.clone());
        }
        // A wire PDF's stream buffer, reserved before anything else (§5):
        // refused, nothing is spawned or written.
        let guard = match &d.bytes {
            DocSource::Bytes(_) => None,
            DocSource::Wire { .. } => Some(self.work.guard(len.min(proto::CHUNK)).ok_or(PdfError::NoWork)?),
        };
        self.ensure_helper()?;
        let h = self.helper.as_mut().expect("a helper");
        // Another generation of this id is replaced by the helper itself.
        h.open.retain(|o| o.0 != d.doc);
        self.docs.retain(|k, _| k.0 != d.doc);
        if h.open.len() >= proto::DOCS_OPEN {
            let (doc, gen_) = h.open[0];
            self.close_in_helper(doc, gen_)?;
        }
        let h = self.helper.as_mut().expect("a helper");
        let req = h.next_req();
        let open = proto::open_req(req, d.doc, d.gen_, len as u32);
        let expect = Expect::Open { req, doc: d.doc, gen_: d.gen_ };
        let deadline = Instant::now() + self.cfg.open_time;
        let r = match &d.bytes {
            DocSource::Bytes(bytes) => {
                let len = len as u32;
                let heads: Vec<[u8; proto::HEADER]> =
                    (0..proto::chunks(len)).map(|k| proto::header(proto::K_CHUNK, proto::chunk_len(len, k))).collect();
                let mut out: Vec<&[u8]> = Vec::with_capacity(1 + 2 * heads.len());
                out.push(&open);
                for (k, head) in heads.iter().enumerate() {
                    out.push(head);
                    out.push(&bytes[k * proto::CHUNK..k * proto::CHUNK + proto::chunk_len(len, k)]);
                }
                h.exchange(&out, expect, deadline, &self.wake)
            }
            // The one buffer, allocated only now, dropped with its stream
            // before its guard.
            DocSource::Wire { src, len } => match OpenStream::new(open, src.text(), *len) {
                Ok(mut stream) => h.send(&mut stream, expect, deadline, &self.wake),
                Err(f) => Err(f),
            },
        };
        drop(guard);
        match r {
            Ok(Reply::Doc { flags, sizes, refused }) => {
                h.open.push((d.doc, d.gen_));
                if let Some(p) = refused {
                    // The helper reported faithfully: refuse the document, keep it.
                    self.close_in_helper(d.doc, d.gen_)?;
                    return Err(PdfError::PageSize(p));
                }
                let info = DocInfo { flags, sizes };
                self.docs.insert((d.doc, d.gen_), info.clone());
                Ok(info)
            }
            Ok(Reply::Error(code)) => Err(PdfError::Doc(code)),
            Ok(_) => Err(self.fail(Failure::Violation("not an Open reply".into()), Vec::new())),
            Err(f) => Err(self.fail(f, Vec::new())),
        }
    }

    fn close_in_helper(&mut self, doc: u32, gen_: u32) -> Result<(), PdfError> {
        let Some(h) = self.helper.as_mut() else { return Ok(()) };
        if !h.open.contains(&(doc, gen_)) {
            return Ok(());
        }
        h.open.retain(|&o| o != (doc, gen_));
        self.docs.remove(&(doc, gen_));
        let req = h.next_req();
        let deadline = Instant::now() + self.cfg.close_time;
        match h.exchange(&[&proto::close_req(req, doc, gen_)], Expect::Close { req }, deadline, &self.wake) {
            Ok(Reply::Closed) => Ok(()),
            Ok(_) => Err(self.fail(Failure::Violation("not a Closed reply".into()), Vec::new())),
            Err(f) => Err(self.fail(f, Vec::new())),
        }
    }

    fn render_open(
        &mut self,
        d: &DocBytes,
        page: u32,
        scale: f32,
        box_w: u16,
        box_h: u16,
        charge: Option<Charge>,
    ) -> Result<Raster, PdfError> {
        let pages = self.docs.get(&(d.doc, d.gen_)).map_or(0, |i| i.sizes.len());
        if page as usize >= pages {
            return Err(PdfError::Doc(Code::NoSuchPage));
        }
        let rq = RenderReq { req: 0, doc: d.doc, gen_: d.gen_, page, scale, box_w, box_h };
        if !proto::render_args_ok(&rq) {
            return Err(PdfError::Doc(Code::BadRequest));
        }
        // Reserved before the request is sent; the payload is read into it.
        let need = 4 * box_w as u64 * box_h as u64;
        let mut charge = match charge {
            Some(c) if c.bytes() >= need => c,
            Some(_) => return Err(PdfError::NoBudget),
            None => self.rasters.take(need).ok_or(PdfError::NoBudget)?,
        };
        let h = self.helper.as_mut().expect("a helper");
        let rq = RenderReq { req: h.next_req(), ..rq };
        let deadline = Instant::now() + self.cfg.page_time;
        match h.exchange(&[&proto::render_req(&rq)], Expect::Render(rq), deadline, &self.wake) {
            Ok(Reply::Pixels { w, h, flags, rgba }) => {
                charge.shrink(rgba.len() as u64);
                Ok(Raster { w, h, flags, rgba, charge })
            }
            Ok(Reply::Error(code)) => Err(PdfError::Doc(code)),
            Ok(_) => Err(self.fail(Failure::Violation("not a Render reply".into()), vec![charge])),
            Err(f) => Err(self.fail(f, vec![charge])),
        }
    }
}

// ---- the window's thread --------------------------------------------------------------------

pub(crate) enum Job {
    Open(DocBytes, mpsc::Sender<Result<DocInfo, PdfError>>),
    Render {
        doc: DocBytes,
        page: u32,
        scale: f32,
        box_w: u16,
        box_h: u16,
        reply: mpsc::Sender<Result<Raster, PdfError>>,
        /// Its bytes, reserved by its sender (a window's viewers' budget);
        /// none: the service's.
        charge: Option<Charge>,
    },
    /// Quit the helper now, as idle retirement does. (Close and Retry are
    /// the mailbox's, §6: [`Reach`].)
    Retire,
    Status(mpsc::Sender<Status>),
    /// A view's job (§6): run only while its view still wants `seq`, else
    /// answered [`PdfError::Closed`], unrun.
    For {
        want: Arc<AtomicU64>,
        seq: u64,
        /// Its slot in its window's table, given back with it (§5).
        _slot: crate::pdf_jobs::Slot,
        job: Box<Job>,
    },
    /// The mailbox has entries (§6): at most one is ever in the channel.
    Control,
    /// Tests: the supervisor says it's held here, then waits until told
    /// (or the sender drops).
    #[cfg(test)]
    Hold {
        held: mpsc::Sender<()>,
        go: mpsc::Receiver<()>,
    },
}

/// What's posted for a source token (§6): `gone` absorbs the others.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Retire {
    pub close: bool,
    pub retry: bool,
    pub gone: bool,
}

impl Retire {
    pub(crate) fn merge(&mut self, r: Retire) {
        self.gone |= r.gone;
        self.close = !self.gone && (self.close || r.close);
        self.retry = !self.gone && (self.retry || r.retry);
    }
}

/// Source control's mailbox (§6), shared by a window and its supervisor:
/// one entry a token, merged; `poked` while a [`Job::Control`] is in the
/// channel.
#[derive(Debug, Default)]
pub(crate) struct Mail {
    pub(crate) map: HashMap<(u32, u32), Retire>,
    poked: bool,
    /// Tests: `Control`s in the channel, and the largest batch taken.
    #[cfg(test)]
    in_channel: usize,
    #[cfg(test)]
    batch_peak: usize,
    /// Tests: the batch the supervisor holds detached, the most the map
    /// held at a post, and the most it and the batch held together.
    #[cfg(test)]
    detached: usize,
    #[cfg(test)]
    map_peak: usize,
    #[cfg(test)]
    both_peak: usize,
    /// Tests: tokens whose Gone was taken, and entries taken for one of
    /// them after it.
    #[cfg(test)]
    retired: std::collections::HashSet<(u32, u32)>,
    #[cfg(test)]
    resurrected: usize,
    /// Tests: `Reach`es made, a token.
    #[cfg(test)]
    reaches: HashMap<(u32, u32), usize>,
    /// Tests: the next non-empty batch is held, taken, until told.
    #[cfg(test)]
    pause: Option<(mpsc::Sender<()>, mpsc::Receiver<()>)>,
}

#[cfg(test)]
impl Mail {
    /// A batch taken: held detached, and any entry in it for a token
    /// whose Gone was taken before counted.
    fn took(&mut self, batch: &HashMap<(u32, u32), Retire>) {
        self.detached = batch.len();
        let after = batch.keys().filter(|k| self.retired.contains(*k)).count();
        self.resurrected += after;
        self.retired.extend(batch.iter().filter(|(_, r)| r.gone).map(|(k, _)| *k));
    }

    /// A post: the map's most, and its and the batch's most together.
    fn posted(&mut self) {
        self.map_peak = self.map_peak.max(self.map.len());
        self.both_peak = self.both_peak.max(self.map.len() + self.detached);
    }

    /// A `Reach` made for `key`.
    fn reached(&mut self, key: (u32, u32)) {
        *self.reaches.entry(key).or_default() += 1;
    }
}

/// A window's end of the mailbox: it posts and pokes. Its [`Service`]
/// holds the one `Arc`; each [`Reach`] a `Weak`, so the sender goes with
/// the window.
struct Post {
    tx: mpsc::Sender<(u64, Job)>,
    wake: Arc<Wake>,
    mail: Arc<Mutex<Mail>>,
}

impl Post {
    /// Merges `r` into `key`'s entry, and pokes the supervisor if no poke
    /// is pending. Never waits for queue space or helper I/O, never drops
    /// an entry.
    fn post(&self, key: (u32, u32), r: Retire) {
        let mut m = self.mail.lock().expect("the mailbox");
        m.map.entry(key).or_default().merge(r);
        #[cfg(test)]
        m.posted();
        if !m.poked {
            m.poked = true;
            #[cfg(test)]
            {
                m.in_channel += 1;
            }
            let _ = self.tx.send((self.wake.epoch(), Job::Control));
        }
    }
}

/// A source token a job reached (§6): what may post its control. Made
/// with its first sent job ([`Service::reach`]); Close and Retry are its;
/// Gone consumes it, so nothing is posted for a token after its Gone (no
/// resurrection). Not `Clone`. Its window's ledger keeps it on its source
/// ([`crate::wirefiles::SourceStore::reach`]), one a live source.
#[derive(Debug)]
pub(crate) struct Reach {
    key: (u32, u32),
    post: std::sync::Weak<Post>,
    /// A job reached the Service since the last Close.
    sent: bool,
}

impl Reach {
    /// A job of it sent.
    pub(crate) fn sent(&mut self) {
        self.sent = true;
    }

    fn post(&self, r: Retire) {
        if let Some(p) = self.post.upgrade() {
            p.post(self.key, r);
        }
    }

    /// Its last view closed: Close, if a job reached the Service since the
    /// last one.
    pub(crate) fn close(&mut self) {
        if std::mem::take(&mut self.sent) {
            self.post(Retire { close: true, ..Retire::default() });
        }
    }

    /// The user's explicit retry, on a live source.
    pub(crate) fn retry(&self) {
        self.post(Retire { retry: true, ..Retire::default() });
    }

    /// Its source died: its last control, posted by the ledger as it lets
    /// the source go.
    pub(crate) fn gone(self) {
        self.post(Retire { gone: true, ..Retire::default() });
    }
}

/// What a window's supervisor can say about itself (diagnostics, and
/// `--pdf-survival`'s attribution).
#[derive(Debug)]
pub(crate) struct Status {
    pub spawns: u64,
    pub recycles: u64,
    /// Renders run (sent to a helper), not answered unrun.
    #[cfg_attr(not(test), allow(dead_code))]
    pub rendered: u64,
    pub slot: SlotPhase,
    /// The live helper: its pid, `/proc` status and address-space limit.
    pub helper: Option<(u32, ProcStatus, u64)>,
    /// The last helper ended, and its exit if the reaper has seen it.
    pub last_ended: Option<(u64, Option<String>)>,
    /// The last spawn's start, spawn to Hello accepted; `None` before any,
    /// or when the last spawn failed.
    pub start: Option<Duration>,
    /// Its `DocInfo`s (the helper-open set) and failure records.
    #[cfg_attr(not(test), allow(dead_code))]
    pub docs: usize,
    #[cfg_attr(not(test), allow(dead_code))]
    pub failed: usize,
}

impl Supervisor {
    pub(crate) fn status(&self) -> Status {
        Status {
            spawns: self.spawns,
            recycles: self.recycles,
            rendered: self.rendered,
            slot: self.slot.phase(),
            helper: self.helper.as_ref().map(|h| (h.pid, proc_status(h.pid).unwrap_or_default(), h.as_limit)),
            last_ended: self.last_ended.map(|id| (id, self.reaper.exit_of(id))),
            start: self.start,
            docs: self.docs.len(),
            failed: self.failed.len(),
        }
    }
}

/// One window's supervisor on a thread of its own, which lives as long as
/// the window (the helper's `PDEATHSIG` follows the thread that spawned
/// it). The UI never waits on it: replies come back on channels.
pub(crate) struct Service {
    post: Option<Arc<Post>>,
    wake: Arc<Wake>,
    /// Woken once each job it dequeued has ended (a view's answered, or
    /// dropped unrun): one wake pending at most.
    answered: async_channel::Receiver<()>,
}

impl Service {
    pub(crate) fn start(cfg: Config, idle: Duration, reaper: Arc<Reaper>, helpers: Arc<Budget>, rasters: Arc<Budget>) -> io::Result<Self> {
        Self::start_with(cfg, idle, reaper, helpers, rasters, Reserve::own(FILE_WORK_BYTES))
    }

    /// Its window's: an Open's stream buffer reserved from `work`, that
    /// window's work budget (§5).
    pub(crate) fn start_with(
        cfg: Config,
        idle: Duration,
        reaper: Arc<Reaper>,
        helpers: Arc<Budget>,
        rasters: Arc<Budget>,
        work: Reserve,
    ) -> io::Result<Self> {
        let wake = Wake::new()?;
        let (tx, rx) = mpsc::channel::<(u64, Job)>();
        let mail = Arc::new(Mutex::new(Mail::default()));
        let (done, answered) = async_channel::bounded(1);
        let w = wake.clone();
        let m = mail.clone();
        std::thread::Builder::new().name("pdf-supervisor".into()).spawn(move || {
            let mut sup = Supervisor::new(cfg, w, reaper, helpers, rasters);
            sup.set_work(work);
            sup.mail = m;
            loop {
                match rx.recv_timeout(idle) {
                    Ok(_) if sup.wake.closing() => {
                        sup.shutdown();
                        return;
                    }
                    Ok((epoch, job)) => {
                        // A cancel aimed at no operation is dropped.
                        sup.wake.clear();
                        // Source control first (§6): a Close posted before
                        // this job was sent is applied before it runs, and
                        // one that fails sets the boundary it's checked by.
                        sup.take_mail(matches!(job, Job::Control));
                        // Work sent before a failure fails with it, unrun:
                        // no wait for the reaper, no replacement helper.
                        // The boundary is set where a helper fails
                        // (`note_failure`), never from a reply: a
                        // remembered failure is an answer, not a new one.
                        let stale = sup.wake.stale(epoch);
                        sup.run(job, stale);
                        // A view's reply sent or its sender dropped, then
                        // the window woken to take what was answered (a
                        // pending wake is enough).
                        let _ = done.try_send(());
                    }
                    // Idle: retire the helper, even with a PDF on screen.
                    Err(mpsc::RecvTimeoutError::Timeout) => {
                        sup.take_mail(false);
                        sup.retire();
                    }
                    Err(mpsc::RecvTimeoutError::Disconnected) => {
                        sup.shutdown();
                        return;
                    }
                }
            }
        })?;
        Ok(Service { post: Some(Arc::new(Post { tx, wake: wake.clone(), mail })), wake, answered })
    }

    pub(crate) fn send(&self, job: Job) {
        if let Some(p) = &self.post {
            let _ = p.tx.send((self.wake.epoch(), job));
        }
    }

    /// Token `key`'s [`Reach`], made with its first sent job (§6). Its
    /// window's one caller is its ledger, which makes one a live source.
    pub(crate) fn reach(&self, key: (u32, u32)) -> Reach {
        #[cfg(test)]
        if let Some(p) = &self.post {
            p.mail.lock().expect("the mailbox").reached(key);
        }
        Reach { key, post: self.post.as_ref().map_or_else(std::sync::Weak::new, Arc::downgrade), sent: false }
    }

    /// What wakes its window when a view's job has ended.
    pub(crate) fn answered(&self) -> async_channel::Receiver<()> {
        self.answered.clone()
    }

    /// Tests: what's posted for `key` and not yet taken.
    #[cfg(test)]
    pub(crate) fn posted(&self, key: (u32, u32)) -> Option<Retire> {
        self.post.as_ref().and_then(|p| p.mail.lock().expect("the mailbox").map.get(&key).copied())
    }

    /// Tests: `Reach`es made for `key`.
    #[cfg(test)]
    pub(crate) fn reaches(&self, key: (u32, u32)) -> usize {
        self.mail(|m| m.reaches.get(&key).copied().unwrap_or(0))
    }

    /// Tests: the map's most entries at a post, its and the detached
    /// batch's most together, and entries taken for a token after its
    /// Gone was.
    #[cfg(test)]
    pub(crate) fn map_peak(&self) -> usize {
        self.mail(|m| m.map_peak)
    }

    #[cfg(test)]
    pub(crate) fn both_peak(&self) -> usize {
        self.mail(|m| m.both_peak)
    }

    #[cfg(test)]
    pub(crate) fn resurrected(&self) -> usize {
        self.mail(|m| m.resurrected)
    }

    /// Tests: the supervisor's next non-empty batch is held, taken, until
    /// the returned sender says go; the receiver says it's there.
    #[cfg(test)]
    pub(crate) fn pause_next_take(&self) -> (mpsc::Receiver<()>, mpsc::Sender<()>) {
        let (there, at) = mpsc::channel();
        let (go, wait) = mpsc::channel();
        if let Some(p) = &self.post {
            p.mail.lock().expect("the mailbox").pause = Some((there, wait));
        }
        (at, go)
    }

    /// Tests: the mailbox's entries now, `Control`s in the channel, and
    /// the largest batch the supervisor took.
    #[cfg(test)]
    pub(crate) fn mail_len(&self) -> usize {
        self.mail(|m| m.map.len())
    }

    #[cfg(test)]
    pub(crate) fn pokes(&self) -> usize {
        self.mail(|m| m.in_channel)
    }

    #[cfg(test)]
    pub(crate) fn batch_peak(&self) -> usize {
        self.mail(|m| m.batch_peak)
    }

    #[cfg(test)]
    fn mail(&self, f: impl FnOnce(&Mail) -> usize) -> usize {
        self.post.as_ref().map_or(0, |p| f(&p.mail.lock().expect("the mailbox")))
    }

    /// Ends the operation in flight, through the Failed path. Its caller
    /// is the viewer (P3b); here, the tests.
    #[cfg_attr(not(test), allow(dead_code))]
    pub(crate) fn cancel(&self) {
        self.wake.fail_queued(PdfError::Helper { failure: Failure::Cancelled, allocator: false });
        self.wake.cancel();
    }
}

impl Drop for Service {
    /// Window close: the thread ends its operation and its helper, and
    /// exits; nothing here waits for it.
    fn drop(&mut self) {
        self.post = None;
        self.wake.close();
    }
}

#[cfg(test)]
#[path = "pdf_host_tests.rs"]
mod tests;
