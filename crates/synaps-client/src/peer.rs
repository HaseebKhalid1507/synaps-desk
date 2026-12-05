//! Who is on the far end of a Unix socket connection, asked of the
//! connection itself: `SO_PEERCRED` on Linux and Android, `getpeereid` on
//! macOS and the BSDs. Never of the socket's path, which names whatever is
//! there now, not who is on this connection (Shady, R2b round 2, P2-2). Any
//! other Unix has no way to ask, and is refused.
//!
//! The pages lane ([`crate::pages`]) and the desk's synaps-telemetry client
//! check their server with [`same_user`] before a byte is sent, as the
//! daemon client ([`crate::ipc`]) checks `daemon.sock`'s with tokio's
//! `peer_cred`.

use std::io;
use std::os::unix::net::UnixStream;

/// This process's user.
pub fn uid() -> u32 {
    // SAFETY: geteuid has no preconditions and cannot fail.
    unsafe { libc::geteuid() }
}

/// The server on `s` is `me` (this user's [`uid`], outside tests), asked of
/// the connection. `Err`: why not, in one line.
pub fn same_user(s: &UnixStream, me: u32) -> Result<(), String> {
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

#[cfg(test)]
mod tests {
    use std::os::fd::{FromRawFd as _, OwnedFd};
    use std::os::unix::fs::MetadataExt as _;
    use std::os::unix::net::{UnixListener, UnixStream};
    use std::path::PathBuf;

    use super::*;

    /// A fresh directory of this test's, gone after.
    struct Tmp(PathBuf);

    impl Tmp {
        fn new(name: &str) -> Tmp {
            let d = std::env::temp_dir().join(format!("sc-peer-{}-{name}", std::process::id()));
            let _ = std::fs::remove_dir_all(&d);
            std::fs::create_dir_all(&d).unwrap();
            Tmp(d)
        }
    }

    impl Drop for Tmp {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    /// A socket never connected: its peer is no user's.
    fn unconnected() -> UnixStream {
        // SAFETY: no preconditions; the fd, checked, is owned from here.
        let fd = unsafe { libc::socket(libc::AF_UNIX, libc::SOCK_STREAM, 0) };
        assert!(fd >= 0, "{}", io::Error::last_os_error());
        // SAFETY: a new socket's fd, open and owned by nothing else.
        UnixStream::from(unsafe { OwnedFd::from_raw_fd(fd) })
    }

    /// A connection's server is this user's, and a `me` it isn't is
    /// refused, both uids said.
    #[test]
    fn a_server_that_isnt_me_is_refused() {
        let t = Tmp::new("me");
        let p = t.0.join("s.sock");
        let _l = UnixListener::bind(&p).unwrap();
        let s = UnixStream::connect(&p).unwrap();
        assert_eq!(peer_uid(&s).unwrap(), uid());
        assert_eq!(same_user(&s, uid()), Ok(()));
        let e = same_user(&s, uid() + 1).unwrap_err();
        assert_eq!(e, format!("served by uid {}, not this user (uid {}); refused", uid(), uid() + 1));
    }

    /// Whose server it is, is the connection's, never the path's.
    /// Connected, the path removed: the connection's own server is this
    /// user still. A file put at the path: another uid expected is refused
    /// still. This user's own live socket at the path, the connection's
    /// peer not this user (a socket never connected: `SO_PEERCRED` says uid
    /// -1, `getpeereid` has none to say), and a descriptor that isn't a
    /// socket (no peer to ask): refused.
    #[test]
    fn the_peer_is_the_connections_never_the_paths() {
        let t = Tmp::new("paths");
        let p = t.0.join("s.sock");
        let l = UnixListener::bind(&p).unwrap();
        let s = UnixStream::connect(&p).unwrap();
        std::fs::remove_file(&p).unwrap();
        assert_eq!(same_user(&s, uid()), Ok(()), "the path gone, the connection's own server was refused");
        std::fs::write(&p, b"a file by the socket's name").unwrap();
        let e = same_user(&s, uid() + 1).unwrap_err();
        assert!(e.contains("not this user"), "{e}");
        drop((s, l));
        std::fs::remove_file(&p).unwrap();
        let _l = UnixListener::bind(&p).unwrap();
        assert_eq!(std::fs::metadata(&p).unwrap().uid(), uid(), "the path is this user's");
        let e = same_user(&unconnected(), uid()).unwrap_err();
        if cfg!(any(target_os = "linux", target_os = "android")) {
            assert_eq!(e, format!("served by uid {}, not this user (uid {}); refused", u32::MAX, uid()));
        } else {
            assert!(e.starts_with("whose socket it is is unknown ("), "{e}");
        }
        let (r, _w) = io::pipe().unwrap();
        let not_a_socket = UnixStream::from(OwnedFd::from(r));
        let e = same_user(&not_a_socket, uid()).unwrap_err();
        assert!(e.starts_with("whose socket it is is unknown ("), "{e}");
    }
}
