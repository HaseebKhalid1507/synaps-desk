//! Harness: synaps-desktop's GPUI-free open-files modules as a crate of
//! their own. `tabs.rs` here is a shim: the real one's `FileMode` and
//! `FileTab`, copied out (`sync.sh`), nothing else.
#![cfg_attr(not(test), allow(dead_code))]
mod filetext;
mod openfiles;
mod shell;
mod tabs;
mod viewcache;
mod wirefiles;
mod work;
#[cfg(test)]
#[path = "../../crates/synaps-client/tests/heap/mod.rs"]
mod heap;
