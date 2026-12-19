//! App control's platform smoke (D2b-3's activation gate): with the
//! `control-smoke` feature, a debug build only, `SYNAPS_DESK_CONTROL_SMOKE=any`
//! switches Any on for the app's first window as soon as it can have it
//! (its daemon's `welcome` in), with that window's verbs live, so CI can
//! drive the real binary, its unmodified platform pump and the real relay
//! (`scripts/control-smoke.py`) with no hand at the palette. Without the
//! feature none of this is built: no build the app ships, release or
//! packaged, can preset Any (CI checks the release binary for the
//! variable's name). Until D2b-3 flips `verbs_live`'s default, this is
//! the one non-test path that turns a window's verbs on.

#[cfg(not(debug_assertions))]
compile_error!("control-smoke is for the smoke job's debug build only: no release build may preset Any");
