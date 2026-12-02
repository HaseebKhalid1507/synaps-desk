//! The test binary, to run again as a second process (a lock's holder, a
//! desk killed mid-write).
//!
//! #138: on Linux, `current_exe()` reads `/proc/self/exe` back as a path.
//! Once the file at that path is replaced (another tree's `cargo test`
//! relinking the binary in the shared target dir) or removed, that path is
//! `… (deleted)`, and spawning it fails with `NotFound`.

use std::path::PathBuf;

/// The running test binary, as a path a child can be spawned from. On
/// Linux `/proc/self/exe`, which the kernel resolves at the exec to the
/// running inode, whatever is at the binary's path by then. Elsewhere
/// `current_exe()`: Windows doesn't let a running binary's file be
/// replaced, and on macOS the path is filled again by the relink.
pub(crate) fn this_binary() -> PathBuf {
    #[cfg(target_os = "linux")]
    {
        let running = PathBuf::from("/proc/self/exe");
        if running.exists() {
            return running;
        }
    }
    std::env::current_exe().expect("this test binary")
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use std::io::ErrorKind;
    use std::path::{Path, PathBuf};
    use std::process::{Command, Output};
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::time::Duration;

    use super::this_binary;

    const STEP: &str = "SYNAPS_TEST_EXE_STEP";
    const CHILD: &str = "test_exe::tests::a_child_of_the_replaced_binary";
    const PARENT: &str = "test_exe::tests::a_parent_whose_file_is_already_gone";
    const SPAWNED: &str = "test_exe: spawned after its file went";

    /// The test binary under a path of its own, in a directory of its own,
    /// both removed when dropped.
    struct Staged {
        dir: PathBuf,
        exe: PathBuf,
    }

    impl Drop for Staged {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.dir);
        }
    }

    /// A copy of the running test binary, read through `/proc/self/exe`:
    /// the running inode, not the path it was started from (which may name
    /// another file by now, or none). A hard link can't be made from the
    /// proc link, and the inode may have no other name to link from.
    fn stage() -> Staged {
        static N: AtomicUsize = AtomicUsize::new(0);
        let n = N.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!("synaps-test-exe-{}-{n}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir(&dir).expect("a directory of its own");
        let exe = dir.join("test-binary");
        let staged = Staged { dir, exe };
        std::fs::copy("/proc/self/exe", &staged.exe).expect("the running binary copied");
        staged
    }

    /// `exe` run as the ignored test `test`, `STEP` naming its own path.
    /// Another test's child, forked while the copy was still open for
    /// writing, holds it until that child's exec: `ETXTBSY` for a moment.
    fn run(exe: &Path, test: &str) -> Output {
        for _ in 0..100 {
            let out = Command::new(exe).args(["--exact", test, "--ignored", "--nocapture", "--test-threads=1"]).env(STEP, exe).output();
            match out {
                Err(e) if e.kind() == ErrorKind::ExecutableFileBusy => std::thread::sleep(Duration::from_millis(20)),
                out => return out.expect("spawned"),
            }
        }
        panic!("{exe:?} still busy after 2 s");
    }

    /// The regression: a staged child loses its own path, then spawns
    /// [`this_binary`]. What the child said.
    fn a_child_loses_its_file() -> String {
        let child = stage();
        let out = run(&child.exe, CHILD);
        String::from_utf8_lossy(&out.stdout).into_owned()
    }

    /// A child (`STEP` names the path it runs from): it removes that path,
    /// as a relink does, then spawns [`this_binary`] once more (the
    /// grandchild, `STEP=grandchild`), which says it ran.
    #[test]
    #[ignore = "a child of a_test_binary_whose_file_is_replaced_still_spawns_itself"]
    fn a_child_of_the_replaced_binary() {
        match std::env::var(STEP).as_deref() {
            Ok("grandchild") => println!("test_exe: the grandchild ran"),
            Ok(own) => {
                std::fs::remove_file(own).expect("its own path removed");
                let out = Command::new(this_binary())
                    .args(["--exact", CHILD, "--ignored", "--nocapture", "--test-threads=1"])
                    .env(STEP, "grandchild")
                    .output();
                match out {
                    Ok(o) if String::from_utf8_lossy(&o.stdout).contains("test_exe: the grandchild ran") => {
                        println!("{SPAWNED}")
                    }
                    other => println!("test_exe: not spawned: {other:?}"),
                }
            }
            Err(_) => {}
        }
    }

    /// A parent (`STEP` names the path it runs from) whose file is gone
    /// before the regression starts, as when another tree relinked the
    /// binary before this test ran: it removes that path, says where it
    /// now thinks it runs from, then runs the regression and passes on
    /// what the child said.
    #[test]
    #[ignore = "a parent of the_regression_runs_with_its_parents_file_already_gone"]
    fn a_parent_whose_file_is_already_gone() {
        if let Ok(own) = std::env::var(STEP) {
            std::fs::remove_file(own).expect("its own path removed");
            println!("test_exe: the parent runs from {:?}", std::env::current_exe());
            print!("{}", a_child_loses_its_file());
        }
    }

    /// #138: the binary's file replaced while it runs (here a staged copy,
    /// run as a child and removed by that child; a relink unlinks the
    /// running inode's path the same way), it still spawns itself.
    #[test]
    fn a_test_binary_whose_file_is_replaced_still_spawns_itself() {
        let said = a_child_loses_its_file();
        assert!(said.contains(SPAWNED), "{said}");
    }

    /// Shady #143 P2: the same, with the test binary's own file already
    /// gone before the regression starts (the parent here runs staged and
    /// removes its path first). The regression still stages its child and
    /// the child still spawns itself.
    #[test]
    fn the_regression_runs_with_its_parents_file_already_gone() {
        let parent = stage();
        let out = run(&parent.exe, PARENT);
        let said = String::from_utf8_lossy(&out.stdout);
        let err = String::from_utf8_lossy(&out.stderr);
        assert!(said.contains("(deleted)"), "the parent's file wasn't gone: {said}\n{err}");
        assert!(said.contains(SPAWNED), "{said}\n{err}");
    }
}
