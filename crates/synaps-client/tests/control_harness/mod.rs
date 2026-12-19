//! The pinned relay's harness for D2's trace families (app-control DESIGN
//! §6), shared by their test binaries (`control_family1`, …): the relay
//! (`cards-ext`, built from the commit the desk's `cards-spec` pin names)
//! and its CLI, every attempt a separate `synaps-desk` process. The desk
//! is this crate's own: a `Desk` and its `Lane` dialing the relay's
//! socket, the UI thread played one turn at a time, with the app's handler
//! standing in as `Win`: it counts what runs, commits and refuses as
//! each case tells it.
//!
//! The two binaries are named by `DESK_PINNED_CARDS_BIN` (the folder that
//! holds both). Without it a family is reported skipped, by name and
//! reason, and never counted as passed; run by its name without it, it
//! fails. CI's `control traces` job builds them from the pin and runs them.
//!
//! The daemon and the host are played as E1 plays them (`pages_e1.rs`): a
//! home of its own, the registration record and the pinned daemon's
//! `welcome` (its `boot_id` the desk's daemon lifetime), and `cards-ext` as
//! this process's child with `control` on. A relay reload is that child
//! ended and started again.

pub(crate) mod runner;

#[cfg(unix)]
pub(crate) mod relay;
