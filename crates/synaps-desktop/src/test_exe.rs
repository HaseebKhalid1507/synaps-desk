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
    use std::process::Command;

    use super::this_binary;

    const STEP: &str = "SYNAPS_TEST_EXE_STEP";
    const CHILD: &str = "test_exe::tests::a_child_of_the_replaced_binary";

    fn run(exe: &std::path::Path, step: &str) -> std::process::Output {
        Command::new(exe)
            .args(["--exact", CHILD, "--ignored", "--nocapture", "--test-threads=1"])
            .env(STEP, step)
            .output()
            .expect("spawned")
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
                        println!("test_exe: spawned after its file went")
                    }
                    other => println!("test_exe: not spawned: {other:?}"),
                }
            }
            Err(_) => {}
        }
    }

    /// #138: the binary's file replaced while it runs (here a hard link to
    /// it, run as a child and removed by that child; a relink unlinks the
    /// running inode's path the same way), it still spawns itself.
    #[test]
    fn a_test_binary_whose_file_is_replaced_still_spawns_itself() {
        let exe = std::env::current_exe().expect("this test binary");
        let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
        let link = exe.with_file_name(format!("test-exe-{}-{nanos}", std::process::id()));
        std::fs::hard_link(&exe, &link).expect("a hard link beside the binary");
        let out = run(&link, link.to_str().expect("a utf-8 path"));
        let _ = std::fs::remove_file(&link);
        let said = String::from_utf8_lossy(&out.stdout);
        assert!(said.contains("test_exe: spawned after its file went"), "{said}");
    }
}
