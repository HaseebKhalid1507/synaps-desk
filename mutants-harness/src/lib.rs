//! Harness: synaps-desktop's GPUI-free open-files modules (P1c: with diff and changes) as a crate of
//! their own. `tabs.rs` here is a shim: the real one's `FileMode` and
//! `FileTab`, copied out (`sync.sh`), nothing else.
#![cfg_attr(not(test), allow(dead_code))]
mod changes;
mod diff;
mod filetext;
mod openfiles;
mod shell;
mod tabs;
mod viewcache;
mod wirefiles;
mod work;
/// The test binary, to run again as a second process (the desktop's
/// `test_exe`, as far as these tests use it).
#[cfg(test)]
mod test_exe {
    pub(crate) fn this_binary() -> std::path::PathBuf {
        std::env::current_exe().expect("this test binary")
    }
}
#[cfg(test)]
#[path = "../../crates/synaps-client/tests/heap/mod.rs"]
mod heap;
