//! Mutation testing only (never merged): the mutant `SYNAPS_MUTANT` names, if any.
use std::sync::OnceLock;

pub(crate) fn active() -> Option<u32> {
    static ON: OnceLock<Option<u32>> = OnceLock::new();
    *ON.get_or_init(|| std::env::var("SYNAPS_MUTANT").ok().and_then(|s| s.parse().ok()))
}

#[allow(dead_code)]
pub(crate) fn on(k: u32) -> bool {
    active() == Some(k)
}
