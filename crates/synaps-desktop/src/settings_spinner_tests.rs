//! Settings' Spinner row (spinners PR B): the spinner style chosen as the
//! accent is, under This app, with the overhaul's rows (a value button
//! past four choices, its row's options; the find; the saved file and its
//! receipt; a run's pin read-only).

use gpui_kit::{AnyWindowHandle, Entity, TestAppContext};

use super::settings_continuity_tests::{NARROW, Page, click, drawn, find, page, painted, saved};
use super::{open_at, settle};
use crate::spinner::{SpinnerStyle, set_pinned, set_style, style};

/// The saved file's spinner, as the next launch reads it (`main.rs`).
fn relaunch(pg: &Page) -> SpinnerStyle {
    let saved = crate::theme::load_str(&pg.home.0, crate::spinner::SETTING);
    SpinnerStyle::resolve(None, saved.as_deref()).0
}

/// Every session in `view` busy: its rail row runs.
fn running(cx: &mut TestAppContext, w: AnyWindowHandle, view: &Entity<crate::app::AppView>) {
    view.update(cx, |v, cx| {
        for s in v.model.sessions.iter_mut() {
            (s.busy, s.subagents_running) = (true, 0);
        }
        v.model.rail_gen += 1;
        cx.notify();
    });
    settle(cx, w, 8);
}

/// A running rail row's glyph in `w`, in the style `s` (Reduced: its still,
/// drawn in the app's frame and selected by its style's name).
fn runs_in(cx: &mut TestAppContext, w: AnyWindowHandle, s: SpinnerStyle) -> bool {
    let key = s.family().key(crate::spinner::Pat::Run, None);
    painted(cx, w, &format!("spin-{}-Run-{key}", s.key())).is_some()
}

/// Lock until chosen; the row's value button opens its five choices, each
/// its family at rest; a pick applies at once to every window (its rail's
/// running glyphs drawn in it, this window's and another's, nothing
/// notified but the pick), closes the row, saves `"spinner"` and its
/// receipt, and the next launch reads it. Red: the pick skips
/// `refresh_windows` (the other window keeps Lock), or `save_app`.
#[gpui_kit::test]
fn a_spinner_pick_applies_to_every_window_and_saves(cx: &mut TestAppContext) {
    set_style(SpinnerStyle::Lock);
    // The page's wall clock at 13:58, its receipt's time.
    use chrono::TimeZone as _;
    let t1358 = chrono::Local.with_ymd_and_hms(2026, 11, 28, 13, 58, 0).single().expect("a local time").timestamp_millis();
    crate::settings_saved::set_clock(Some(t1358));
    let pg = page(cx, "spinner-pick", NARROW);
    let w = pg.w;
    running(cx, w, &pg.view);
    let (w2, view2, _events2) = open_at(cx, (1000., 700.), crate::theme::Panels::default().text_size);
    running(cx, w2, &view2);
    assert!(runs_in(cx, w, SpinnerStyle::Lock) && runs_in(cx, w2, SpinnerStyle::Lock), "Lock, the default, in both windows");
    find(cx, w, "spinner");
    assert!(drawn(cx, w, "row app-spinner"), "found by its name");
    assert!(drawn(cx, w, "choice spinner = lock"), "its value");
    click(cx, w, "dropdown spinner");
    for s in SpinnerStyle::ALL {
        assert!(drawn(cx, w, &format!("option spinner {}", s.key())), "{s:?}: a choice");
        assert!(drawn(cx, w, &format!("spin-{}-preview", s.key())), "{s:?}: drawn at rest beside its name");
    }
    click(cx, w, "option spinner trace");
    assert_eq!(style(), SpinnerStyle::Trace, "applied");
    assert!(drawn(cx, w, "choice spinner = trace") && !drawn(cx, w, "option spinner trace"), "shown; the row closed");
    settle(cx, w2, 8);
    assert!(runs_in(cx, w, SpinnerStyle::Trace), "this window's rail, in Trace");
    assert!(runs_in(cx, w2, SpinnerStyle::Trace) && !runs_in(cx, w2, SpinnerStyle::Lock), "the other window's too, at once");
    saved(cx, &pg);
    assert_eq!(relaunch(&pg), SpinnerStyle::Trace, "read back");
    assert!(drawn(cx, w, "saved-at spinner = saved 13:58"), "its receipt: when it was saved");
    // And back: each pick its own.
    click(cx, w, "dropdown spinner");
    click(cx, w, "option spinner signal");
    saved(cx, &pg);
    assert_eq!((style(), relaunch(&pg)), (SpinnerStyle::Signal, SpinnerStyle::Signal));
    crate::settings_saved::set_clock(None);
    set_style(SpinnerStyle::Lock);
}

/// The find reaches the row by what each family is called and is: its
/// help names all five.
#[gpui_kit::test]
fn the_find_reaches_the_spinner_row_by_a_familys_name(cx: &mut TestAppContext) {
    set_style(SpinnerStyle::Lock);
    let pg = page(cx, "spinner-find", NARROW);
    for q in ["phosphor", "signal", "comet", "reticle"] {
        find(cx, pg.w, q);
        assert!(drawn(cx, pg.w, "row app-spinner"), "{q}");
    }
}

/// A style the run set (`$SYNAPS_DESK_SPINNER`): its row read-only, with
/// what pinned it, no button, and a pick (were one made) neither applied
/// nor saved. Red: `pinned()` is false.
#[gpui_kit::test]
fn a_spinner_pinned_by_the_run_is_read_only(cx: &mut TestAppContext) {
    set_style(SpinnerStyle::Shift);
    set_pinned(true);
    let pg = page(cx, "spinner-pin", NARROW);
    let w = pg.w;
    find(cx, w, "spinner");
    assert!(drawn(cx, w, "locked spinner = shift · set by $SYNAPS_DESK_SPINNER for this run"), "its value, and what set it");
    assert!(!drawn(cx, w, "dropdown spinner"), "no button");
    pg.view.update(cx, |v, cx| v.settings_pick(crate::settings_view::Pick::Spinner, "signal", cx));
    saved(cx, &pg);
    assert_eq!(style(), SpinnerStyle::Shift, "not applied");
    assert_eq!(crate::theme::load_str(&pg.home.0, crate::spinner::SETTING), None, "nothing saved");
    set_pinned(false);
    set_style(SpinnerStyle::Lock);
}

/// The open row's five families are stills: at Full, opening them adds
/// no site to the beat layer, and two seconds with them on screen draw no
/// app frame (0 repaints of their own; the demo's own running glyph is the
/// layer's, as before).
#[gpui_kit::test]
fn the_spinner_choices_ask_for_no_frames(cx: &mut TestAppContext) {
    set_style(SpinnerStyle::Lock);
    let pg = page(cx, "spinner-still", NARROW);
    let (w, view) = (pg.w, &pg.view);
    super::motion_level(cx, view, crate::motion::Level::Full);
    // Scrolled to, not found: no field focused (a caret's blink is a timer).
    super::settings_continuity_tests::wheel_to(cx, w, "dropdown spinner");
    let quiet = |cx: &mut TestAppContext| {
        // What Full moves on the page (a scroll, the row's open) lands first.
        super::wait(cx, w, view, 2000);
        let f0 = view.read_with(cx, |v, _| v.fx.frames());
        super::wait(cx, w, view, 2000);
        (view.read_with(cx, |v, _| v.fx.frames()) - f0, view.read_with(cx, |v, _| v.fx.sites().len()))
    };
    let (frames, sites) = quiet(cx);
    assert_eq!(frames, 0, "closed: no app frame");
    click(cx, w, "dropdown spinner");
    assert!(drawn(cx, w, "spin-signal-preview"), "open");
    assert_eq!(quiet(cx), (0, sites), "open: no app frame, no site of its own");
}
