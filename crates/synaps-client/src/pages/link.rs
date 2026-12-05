//! One connection to the pages socket (Unix): connect by a deadline, check
//! the server is this user before a byte is sent, ask `info` and check it,
//! then lines out and lines in, in order. The connect is the desk's
//! `telemetry.rs` client's (`connect_by`), as §7.2 says; the peer check is
//! the connection's own credentials on every Unix (`same_user`), where
//! that client reads the socket file's owner off Linux.

use std::collections::BTreeMap;
use std::io::{self, Read as _, Write as _};
use std::os::unix::net::UnixStream;
use std::path::Path;
use std::time::{Duration, Instant};

use serde_json::{Value, json};

use super::info::{Daemon, Info};
use super::reader::{Answer, LaneError};

/// `info`'s line at most, before `info` says the lane's limit.
const INFO_MAX: usize = 1 << 20;

/// Why a socket wasn't used, and whether nothing was there at all (no
/// socket file, or no listener on it).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Unused {
    pub why: String,
    pub nothing_there: bool,
}

/// One connection, its `info` checked.
pub struct Link {
    stream: UnixStream,
    /// Bytes read past the last reply line.
    got: Vec<u8>,
    /// A reply line's most: `info.limits.max_response_bytes`.
    max: usize,
    at: String,
    /// Each request in flight's method, by id: they go with the link.
    methods: BTreeMap<u64, &'static str>,
    pub info: Info,
}

impl Link {
    /// Connect to `path` by `by`, check the server runs as `uid` (this
    /// user's, outside tests), ask `info`, and hold it to `daemon`.
    pub fn open(path: &Path, daemon: &Daemon, uid: u32, by: Instant) -> Result<Link, Unused> {
        let at = path.display().to_string();
        let unused = |why: String, nothing_there: bool| Unused { why: format!("{at}: {why}"), nothing_there };
        let stream = connect_by(path, by)
            .map_err(|e| unused(said_io(&e), matches!(e.kind(), io::ErrorKind::NotFound | io::ErrorKind::ConnectionRefused)))?;
        same_user(&stream, uid).map_err(|e| unused(e, false))?;
        let placeholder = Info {
            store: String::new(),
            boot: String::new(),
            version: String::new(),
            pid: 0,
            profile: None,
            host: None,
            limits: super::info::Limits { max_response_bytes: INFO_MAX, changes_kept: 0, pages_max: 0, gone_page_max: 0, wait_max_ms: 0 },
            raw: Value::Null,
        };
        let mut link = Link { stream, got: Vec::new(), max: INFO_MAX, at: at.clone(), methods: BTreeMap::new(), info: placeholder };
        link.send_by(0, "info", &json!({}), by).map_err(|e| unused(said_io(&e), false))?;
        let v = match link.recv(by) {
            Ok(Some((0, _, Ok(v)))) => v,
            Ok(Some((_, _, Err(e)))) => return Err(unused(format!("info: {} ({})", e.code, e.message), false)),
            Ok(Some((id, _, _))) => return Err(unused(format!("a reply to request {id}, and info was asked"), false)),
            Ok(None) => return Err(unused("info wasn't answered in time".into(), false)),
            Err(e) => return Err(Unused { why: e, nothing_there: false }),
        };
        link.info = Info::check(&v, daemon).map_err(|e| unused(e, false))?;
        link.max = link.info.limits.max_response_bytes;
        Ok(link)
    }

    /// Send one request line, its method kept until its reply.
    pub fn send(&mut self, id: u64, method: &'static str, params: &Value) -> io::Result<()> {
        self.send_by(id, method, params, Instant::now() + Duration::from_secs(10))?;
        self.methods.insert(id, method);
        Ok(())
    }

    /// The method request `id` asked, once: its reply has come.
    pub fn answered(&mut self, id: u64) -> Option<&'static str> {
        self.methods.remove(&id)
    }

    /// Requests sent and not answered.
    pub fn in_flight(&self) -> usize {
        self.methods.len()
    }

    /// The connection's descriptor (the tests': fd 0 is the link's own).
    #[cfg(test)]
    pub(crate) fn fd(&self) -> std::os::fd::RawFd {
        use std::os::fd::AsRawFd as _;
        self.stream.as_raw_fd()
    }

    fn send_by(&mut self, id: u64, method: &str, params: &Value, by: Instant) -> io::Result<()> {
        let mut line = json!({ "id": id, "method": method, "params": params }).to_string();
        line.push('\n');
        let left = by.checked_duration_since(Instant::now()).filter(|d| !d.is_zero()).ok_or(io::ErrorKind::TimedOut)?;
        self.stream.set_write_timeout(Some(left))?;
        self.stream.write_all(line.as_bytes())
    }

    /// The next reply line by `by`: its id, its length (its newline in it)
    /// and what it said. `Ok(None)`: none by then. `Err`: the connection is
    /// over (closed, a line that isn't a reply, a line over the limit), in
    /// one line.
    pub fn recv(&mut self, by: Instant) -> Result<Option<(u64, usize, Answer)>, String> {
        let mut from = 0;
        loop {
            if let Some(i) = self.got[from..].iter().position(|&b| b == b'\n') {
                let end = from + i;
                let line: Vec<u8> = self.got.drain(..=end).collect();
                if line.len() - 1 > self.max {
                    return Err(format!("{}: a reply line over {} bytes", self.at, self.max));
                }
                return reply_of(&line).map(Some).map_err(|e| format!("{}: {e}", self.at));
            }
            from = self.got.len();
            if self.got.len() > self.max {
                return Err(format!("{}: a reply line over {} bytes", self.at, self.max));
            }
            let Some(left) = by.checked_duration_since(Instant::now()).filter(|d| !d.is_zero()) else {
                return Ok(None);
            };
            self.stream.set_read_timeout(Some(left)).map_err(|e| format!("{}: {}", self.at, said_io(&e)))?;
            let mut buf = vec![0u8; 64 << 10];
            match self.stream.read(&mut buf) {
                Ok(0) => return Err(format!("{}: closed", self.at)),
                Ok(n) => self.got.extend_from_slice(&buf[..n]),
                Err(e) if matches!(e.kind(), io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut) => return Ok(None),
                Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
                Err(e) => return Err(format!("{}: {}", self.at, said_io(&e))),
            }
        }
    }
}

/// A reply line: `{id, result}` or `{id, error}`, exactly one.
fn reply_of(line: &[u8]) -> Result<(u64, usize, Answer), String> {
    let v: Value = serde_json::from_slice(line).map_err(|e| format!("a reply line that isn't JSON ({e})"))?;
    let id = v.get("id").and_then(Value::as_u64).ok_or("a reply without its request's id")?;
    let answer = match (v.get("result"), v.get("error")) {
        (Some(r), None) => Ok(r.clone()),
        (None, Some(e)) => Err(LaneError::of(e)),
        _ => return Err("a reply without exactly one of result and error".into()),
    };
    Ok((id, line.len(), answer))
}

/// This process's user.
pub fn uid() -> u32 {
    // SAFETY: geteuid has no preconditions and cannot fail.
    unsafe { libc::geteuid() }
}

/// An I/O error in one line (a deadline met: `timed out`; a connection
/// closed before `info`: `closed`).
fn said_io(e: &io::Error) -> String {
    match e.kind() {
        io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut => "not in time".into(),
        _ => e.to_string(),
    }
}

/// The server is this user, asked of the connection before a byte is
/// sent, as the daemon client checks `daemon.sock`'s: never of the socket's
/// path, which names whatever is there now, not who is on this connection
/// (Shady, round 2, P2-2).
pub(super) fn same_user(s: &UnixStream, me: u32) -> Result<(), String> {
    let server = peer_uid(s).map_err(|e| format!("whose socket it is is unknown ({e})"))?;
    if server != me {
        return Err(format!("served by uid {server}, not this user (uid {me}); refused"));
    }
    Ok(())
}

/// The connected peer's uid: `SO_PEERCRED`.
#[cfg(any(target_os = "linux", target_os = "android"))]
fn peer_uid(s: &UnixStream) -> io::Result<u32> {
    use std::os::fd::AsRawFd as _;
    let mut cred = libc::ucred { pid: 0, uid: 0, gid: 0 };
    let mut len = std::mem::size_of::<libc::ucred>() as libc::socklen_t;
    // SAFETY: a connected socket's fd, and `cred` and `len` sized for
    // SO_PEERCRED's `ucred`.
    let r = unsafe { libc::getsockopt(s.as_raw_fd(), libc::SOL_SOCKET, libc::SO_PEERCRED, (&raw mut cred).cast(), &mut len) };
    if r == 0 { Ok(cred.uid) } else { Err(io::Error::last_os_error()) }
}

/// The connected peer's uid: `getpeereid`, as cards' own lane reads its
/// clients' (`cards-ext` `page/sys.rs`).
#[cfg(any(target_vendor = "apple", target_os = "freebsd", target_os = "openbsd", target_os = "netbsd", target_os = "dragonfly"))]
fn peer_uid(s: &UnixStream) -> io::Result<u32> {
    use std::os::fd::AsRawFd as _;
    let (mut uid, mut gid): (libc::uid_t, libc::gid_t) = (0, 0);
    // SAFETY: a connected socket's fd, and two out-values of their types.
    let r = unsafe { libc::getpeereid(s.as_raw_fd(), &mut uid, &mut gid) };
    if r == 0 { Ok(uid) } else { Err(io::Error::last_os_error()) }
}

/// No way to ask the connection: refused, never the path's owner instead.
#[cfg(not(any(
    target_os = "linux",
    target_os = "android",
    target_vendor = "apple",
    target_os = "freebsd",
    target_os = "openbsd",
    target_os = "netbsd",
    target_os = "dragonfly"
)))]
fn peer_uid(_s: &UnixStream) -> io::Result<u32> {
    Err(io::Error::new(io::ErrorKind::Unsupported, "no way to ask a connection's peer here"))
}

/// A connection to the socket at `path`, made by `by` and never past it
/// ([`connect_to`]). Blocking once made (each read and write has its own
/// timeout).
fn connect_by(path: &Path, by: Instant) -> io::Result<UnixStream> {
    use std::io::{Error, ErrorKind};
    use std::os::unix::ffi::OsStrExt as _;
    by.checked_duration_since(Instant::now()).filter(|d| !d.is_zero()).ok_or_else(|| Error::from(ErrorKind::TimedOut))?;
    let bytes = path.as_os_str().as_bytes();
    // SAFETY: plain data; all-zero is a valid sockaddr_un.
    let mut addr: libc::sockaddr_un = unsafe { std::mem::zeroed() };
    if bytes.is_empty() || bytes.len() >= addr.sun_path.len() || bytes.contains(&0) {
        return Err(Error::new(ErrorKind::InvalidInput, "not a socket path (empty, too long, or a NUL in it)"));
    }
    addr.sun_family = libc::AF_UNIX as libc::sa_family_t;
    for (d, s) in addr.sun_path.iter_mut().zip(bytes) {
        *d = *s as libc::c_char;
    }
    let len = (std::mem::offset_of!(libc::sockaddr_un, sun_path) + bytes.len() + 1) as libc::socklen_t;
    let s = UnixStream::from(connect_to(libc::AF_UNIX, &addr, len, by)?);
    s.set_nonblocking(false)?;
    Ok(s)
}

/// A stream socket of `domain` connected to `addr` (its first `len`
/// bytes) by `by`, and never past it: a nonblocking connect, tried again
/// while the listener's backlog is full (`EAGAIN`, Linux's for a Unix
/// socket), and waited on while it is under way (`EINPROGRESS`: a Unix
/// socket's connect doesn't say it on Linux, and TCP's does, which is the
/// tests' way in). Nonblocking and close-on-exec as handed back.
pub(super) fn connect_to<A>(domain: libc::c_int, addr: &A, len: libc::socklen_t, by: Instant) -> io::Result<std::os::fd::OwnedFd> {
    use std::io::{Error, ErrorKind};
    use std::os::fd::{AsRawFd as _, FromRawFd as _, OwnedFd};
    assert!(len as usize <= std::mem::size_of::<A>(), "an address of {len} bytes in {}", std::mem::size_of::<A>());
    let left = || by.checked_duration_since(Instant::now()).filter(|d| !d.is_zero()).ok_or_else(|| Error::from(ErrorKind::TimedOut));
    // SAFETY: socket(2) with plain arguments.
    let fd = unsafe { libc::socket(domain, libc::SOCK_STREAM, 0) };
    if fd < 0 {
        return Err(Error::last_os_error());
    }
    // SAFETY: a new descriptor no one else owns; closed with this.
    let fd = unsafe { OwnedFd::from_raw_fd(fd) };
    let raw = fd.as_raw_fd();
    // SAFETY: fcntl(2) on a descriptor this owns.
    let set = unsafe {
        libc::fcntl(raw, libc::F_SETFD, libc::FD_CLOEXEC) == 0 && {
            let flags = libc::fcntl(raw, libc::F_GETFL);
            flags >= 0 && libc::fcntl(raw, libc::F_SETFL, flags | libc::O_NONBLOCK) == 0
        }
    };
    if !set {
        return Err(Error::last_os_error());
    }
    loop {
        // SAFETY: `addr` is an address of at least `len` bytes (asserted).
        if unsafe { libc::connect(raw, (addr as *const A).cast(), len) } == 0 {
            break;
        }
        let e = Error::last_os_error();
        match e.raw_os_error() {
            Some(libc::EAGAIN) => std::thread::sleep(left()?.min(Duration::from_millis(10))),
            Some(libc::EINPROGRESS | libc::EINTR | libc::EALREADY) => {
                writable_by(raw, by)?;
                let mut err: libc::c_int = 0;
                let mut n = std::mem::size_of::<libc::c_int>() as libc::socklen_t;
                // SAFETY: SO_ERROR into a c_int of `n` bytes.
                let r = unsafe { libc::getsockopt(raw, libc::SOL_SOCKET, libc::SO_ERROR, (&raw mut err).cast(), &mut n) };
                if r != 0 {
                    return Err(Error::last_os_error());
                }
                if err != 0 {
                    return Err(Error::from_raw_os_error(err));
                }
                break;
            }
            _ => return Err(e),
        }
    }
    Ok(fd)
}

/// `fd` writable (its connect done), by `by`.
pub(super) fn writable_by(fd: std::os::fd::RawFd, by: Instant) -> io::Result<()> {
    loop {
        let left = by.checked_duration_since(Instant::now()).filter(|d| !d.is_zero()).ok_or(io::ErrorKind::TimedOut)?;
        let mut p = libc::pollfd { fd, events: libc::POLLOUT, revents: 0 };
        let ms = left.as_millis().clamp(1, i32::MAX as u128) as libc::c_int;
        // SAFETY: one pollfd, as told.
        match unsafe { libc::poll(&mut p, 1, ms) } {
            n if n > 0 => return Ok(()),
            0 => {}
            _ => {
                let e = io::Error::last_os_error();
                if e.kind() != io::ErrorKind::Interrupted {
                    return Err(e);
                }
            }
        }
    }
}
