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

use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use gpui_kit::{AnyWindowHandle, App, AppContext as _, Entity};

use crate::app::AppView;
use crate::buttons::Probed;

/// The variable, and the one value it takes.
pub(crate) const ENV: &str = "SYNAPS_DESK_CONTROL_SMOKE";
const ANY: &str = "any";

/// How long the window may wait for its daemon before the smoke gives up.
const WITHIN: Duration = Duration::from_secs(60);

/// At launch: if [`ENV`] says `any`, Any on for `window` once it can have
/// it, its verbs live. Said on stderr, for the smoke's log.
pub(crate) fn preset(window: AnyWindowHandle, view: &Entity<AppView>, cx: &mut App) {
    match std::env::var(ENV).ok().as_deref() {
        None => return,
        Some(ANY) => {}
        Some(other) => {
            eprintln!("control-smoke: {ENV}={other}: only `{ANY}` is known; nothing preset");
            return;
        }
    }
    let view = view.downgrade();
    cx.spawn(async move |cx| {
        let by = Instant::now() + WITHIN;
        loop {
            let done = cx.update_window(window, |_, window, cx| {
                view.update(cx, |v, cx| {
                    if v.control_off_why().is_some() {
                        return None;
                    }
                    v.verbs_live = true;
                    Some(v.control_any(window, cx))
                })
            });
            match done {
                Ok(Ok(Some(Ok(g)))) => {
                    eprintln!("control-smoke: Any on, grant {g}");
                    return;
                }
                Ok(Ok(Some(Err(why)))) => {
                    eprintln!("control-smoke: Any refused: {why}");
                    return;
                }
                Ok(Ok(None)) if Instant::now() < by => {}
                Ok(Ok(None)) => {
                    eprintln!("control-smoke: no Any within {WITHIN:?}: the window never had its daemon");
                    return;
                }
                _ => return,
            }
            cx.background_executor().timer(Duration::from_millis(100)).await;
        }
    })
    .detach();
}

/// X11's probe, its answer handed over at `now` (6b-3), said on stderr
/// for the smoke's log: what the server said, and whether it seeded the
/// buttons (the watch's seed is `now`'s). If it did, when the seed's lease
/// ends (G5 everywhere, LEASE from the seed), on the wall clock the smoke
/// reads too.
pub(crate) fn probed(got: Probed, ordered: bool, seeded: Option<Instant>, now: Instant) {
    match seeded.filter(|t| *t == now) {
        Some(at) => {
            let ends = (SystemTime::now() - at.elapsed() + crate::lease::LEASE).duration_since(UNIX_EPOCH).map_or(0, |d| d.as_millis());
            eprintln!("control-smoke: X11's probe: {got:?}, ordered, seeded; the seed's lease ends at unix ms {ends}");
        }
        None => eprintln!("control-smoke: X11's probe: {got:?}, ordered {ordered}, not seeded"),
    }
}
