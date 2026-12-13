//! Settings PR 6's own (settings-overhaul PLAN v3.2 §4, "PR 6. Rows in a
//! virtual list, at parity"), through the UI: split panes' row (§2.1), the
//! sticky crumb (§3.5), a reference value past its cut, the tracked-caps
//! lint, and the budget gates' PR 6 part (§4, "Budget gates", "From PR 6"):
//! the window-paint meter first, then idleness, the rows a frame builds, a
//! stream behind Settings, and what the view state holds.

use gpui_kit::{
    AnyWindowHandle, AppContext as _, Bounds, Entity, Modifiers, Pixels, PlatformInput, ScrollDelta, ScrollEvent, ScrollSource,
    TestAppContext, TouchPhase, point, px,
};
use serde_json::{Value, json};

use super::answer_tests::heard;
use super::settings_continuity_tests::{NARROW, Page, changed, click, daemon_page, drawn, find, input, mouse, page, painted, saved};
use super::{motion_level, settle};
use crate::app::AppView;
use crate::motion::Level;
use crate::settings_rows::{RowState, Section};

// ── split panes (§2.1) ────────────────────────────────────────────────

/// As a launch with split panes on (the tests' views start off), the file
/// saying nothing (on).
fn launched_split(cx: &mut TestAppContext, pg: &Page) {
    changed(cx, pg, |v| {
        v.app_settings.split = true;
        v.app_settings.split_chosen = true;
        v.app_settings.split_file = true;
    });
    find(cx, pg.w, "split");
    assert!(drawn(cx, pg.w, "row app-split"), "the split panes row");
}

/// `panes.split` in the settings file, as written.
fn split_in_file(pg: &Page) -> Option<Value> {
    crate::theme::load_value(&pg.home.0, "panes.split")
}

/// What the next launch reads.
fn next_launch(pg: &Page) -> bool {
    crate::settings_view::AppSettings::load(Some(&pg.home.0)).split
}

/// What the split panes row says: its value, its evidence (`true`: waits,
/// in warn), and its save on the way (`Some(value)`: `saving`).
fn split_row(cx: &mut TestAppContext, pg: &Page) -> (&'static str, bool, Option<&'static str>) {
    let w = pg.w;
    let value = if drawn(cx, w, "choice panes.split = on") {
        "on"
    } else if drawn(cx, w, "choice panes.split = off") {
        "off"
    } else {
        "?"
    };
    let waits = drawn(cx, w, "effect panes.split = waits for next launch") && drawn(cx, w, "warn panes.split");
    let force = drawn(cx, w, "effect panes.split = next launch · in force") && !drawn(cx, w, "warn panes.split");
    assert!(waits != force, "one evidence line");
    let pending = ["on", "off"].into_iter().find(|v| drawn(cx, w, &format!("pending panes.split = {v} · saving")));
    (value, waits, pending)
}

/// The settings lock made impossible to take (a directory where it goes):
/// a save fails at once. `false`: taken away again.
fn lock_refused(pg: &Page, on: bool) {
    let lock = pg.home.0.with_extension("json.lock");
    if on {
        // A save before left its lock file (the lock is a flock on it).
        let _ = std::fs::remove_file(&lock);
        std::fs::create_dir_all(&lock).expect("a directory where the lock goes");
    } else {
        std::fs::remove_dir(&lock).expect("the lock free again");
    }
}

/// The row's `not saved` line.
fn split_not_saved(cx: &mut TestAppContext, pg: &Page) -> bool {
    pg.view.read_with(cx, |v, _| v.settings.app_note.as_ref().map(|n| n.why.to_string())).is_some_and(|why| {
        why.starts_with("not saved: ") && drawn(cx, pg.w, &format!("not-saved panes.split = {why}")) && drawn(cx, pg.w, "retry panes.split")
    })
}

/// Split panes off: the file says `"panes.split": false`, a JSON boolean
/// through the app's writer; this run keeps its panes, and a relaunch has
/// none. Red on the parent: there's no row.
#[gpui_kit::test]
fn split_off_writes_json_false_and_a_relaunch_has_no_split(cx: &mut TestAppContext) {
    let pg = page(cx, "split-off", NARROW);
    launched_split(cx, &pg);
    click(cx, pg.w, "choice panes.split off");
    saved(cx, &pg);
    assert_eq!(split_in_file(&pg), Some(json!(false)), "a JSON false");
    assert!(pg.view.read_with(cx, |v, _| v.app_settings.split), "this run keeps its panes");
    let next = crate::settings_view::AppSettings::load(Some(&pg.home.0));
    assert!(!next.split && !next.split_file, "a relaunch: no split");
}

/// Off while this run has them: saving, still in force; saved, the row
/// says it waits for the next launch, in warn.
#[gpui_kit::test]
fn split_panes_waits_for_next_launch(cx: &mut TestAppContext) {
    let pg = page(cx, "split-waits", NARROW);
    launched_split(cx, &pg);
    assert_eq!(split_row(cx, &pg), ("on", false, None), "as launched");
    click(cx, pg.w, "choice panes.split off");
    assert_eq!(split_row(cx, &pg), ("off", false, Some("off")), "chosen, not saved yet: the file's still on");
    saved(cx, &pg);
    assert_eq!(split_row(cx, &pg), ("off", true, None), "saved: it waits");
}

/// Off, saved, then on again before any relaunch: until that saves, it
/// still waits; saved, back to what this run has, so nothing waits.
#[gpui_kit::test]
fn split_saved_back_to_its_launch_value_does_not_wait(cx: &mut TestAppContext) {
    let pg = page(cx, "split-back", NARROW);
    launched_split(cx, &pg);
    click(cx, pg.w, "choice panes.split off");
    saved(cx, &pg);
    assert_eq!(split_row(cx, &pg), ("off", true, None), "saved off: it waits");
    click(cx, pg.w, "choice panes.split on");
    assert_eq!(split_row(cx, &pg), ("on", true, Some("on")), "on, not saved yet: the file's off, it waits");
    saved(cx, &pg);
    assert_eq!(split_in_file(&pg), Some(json!(true)), "saved back");
    assert_eq!(split_row(cx, &pg), ("on", false, None), "in force again");
}

/// Off whose save fails: the file, the next launch and the evidence stay
/// on; the row shows the choice and why it isn't saved. Retried with the
/// lock free: off in the file, and it waits.
#[gpui_kit::test]
fn split_off_that_fails_claims_nothing(cx: &mut TestAppContext) {
    let pg = page(cx, "split-fail-off", NARROW);
    launched_split(cx, &pg);
    lock_refused(&pg, true);
    click(cx, pg.w, "choice panes.split off");
    assert_eq!(split_row(cx, &pg), ("off", false, Some("off")), "before the save");
    saved(cx, &pg);
    assert!(split_not_saved(cx, &pg), "failed: said under the row");
    assert_eq!(split_row(cx, &pg), ("off", false, None), "failed: off chosen, the file's on: in force");
    assert_eq!((split_in_file(&pg), next_launch(&pg)), (None, true), "failed: the file says nothing, a relaunch splits");
    lock_refused(&pg, false);
    click(cx, pg.w, "retry panes.split");
    cx.run_until_parked();
    settle(cx, pg.w, 8);
    assert_eq!((split_in_file(&pg), next_launch(&pg)), (Some(json!(false)), false), "retried: off in the file");
    assert!(!split_not_saved(cx, &pg), "retried: no note");
    assert_eq!(split_row(cx, &pg), ("off", true, None), "retried: it waits");
}

/// Off saved, then on whose save fails: the file and the next launch stay
/// off, so it still waits (never `in force`); retried, on in the file.
#[gpui_kit::test]
fn split_back_on_that_fails_still_waits(cx: &mut TestAppContext) {
    let pg = page(cx, "split-fail-on", NARROW);
    launched_split(cx, &pg);
    click(cx, pg.w, "choice panes.split off");
    saved(cx, &pg);
    lock_refused(&pg, true);
    click(cx, pg.w, "choice panes.split on");
    saved(cx, &pg);
    assert!(split_not_saved(cx, &pg), "failed: said");
    assert_eq!(split_row(cx, &pg), ("on", true, None), "failed: on chosen, the file's off: it waits");
    assert_eq!((split_in_file(&pg), next_launch(&pg)), (Some(json!(false)), false), "failed: off in the file");
    lock_refused(&pg, false);
    click(cx, pg.w, "retry panes.split");
    cx.run_until_parked();
    settle(cx, pg.w, 8);
    assert_eq!((split_in_file(&pg), next_launch(&pg)), (Some(json!(true)), true), "retried: on");
    assert_eq!(split_row(cx, &pg), ("on", false, None), "retried: in force");
}

/// An older save (off) lands while a newer choice (on) waits: the row's
/// evidence is the file's (off: it waits) and the choice shows on, saving;
/// the newer save lands: in force.
#[gpui_kit::test]
fn split_an_older_save_lands_under_a_newer_choice(cx: &mut TestAppContext) {
    let pg = page(cx, "split-older", NARROW);
    launched_split(cx, &pg);
    let held = crate::settings_saved::gate::hold();
    click(cx, pg.w, "choice panes.split off");
    saved(cx, &pg);
    assert!(pg.view.read_with(cx, |v, _| v.settings.app_writing.is_some()), "off, out and held");
    click(cx, pg.w, "choice panes.split on");
    assert_eq!(split_row(cx, &pg), ("on", false, Some("on")), "nothing landed: in force, on saving");
    let _ = held.try_send(());
    cx.run_until_parked();
    settle(cx, pg.w, 8);
    assert_eq!(split_in_file(&pg), Some(json!(false)), "the older save landed");
    assert_eq!(split_row(cx, &pg), ("on", true, Some("on")), "off in the file: it waits; on still saving");
    saved(cx, &pg);
    assert_eq!((split_in_file(&pg), next_launch(&pg)), (Some(json!(true)), true), "the newer landed");
    assert_eq!(split_row(cx, &pg), ("on", false, None), "in force");
}

// ── the sticky crumb (§3.5) ───────────────────────────────────────────

/// The list `dy` px further down: one wheel event at `at`, drawn.
fn wheel(cx: &mut TestAppContext, w: AnyWindowHandle, at: gpui_kit::Point<Pixels>, dy: f32) {
    mouse(cx, w, at, false);
    let ev = ScrollEvent {
        position: at,
        delta: ScrollDelta::Pixels(point(px(0.), px(-dy))),
        modifiers: Modifiers::default(),
        touch_phase: TouchPhase::Moved,
        source: ScrollSource::Pointer,
    };
    input(cx, w, PlatformInput::Scroll(ev));
    settle(cx, w, 8);
}

/// How far the list is scrolled (px).
fn scrolled(cx: &mut TestAppContext, pg: &Page) -> f32 {
    -pg.view.read_with(cx, |v, _| v.settings_scroll_y())
}

/// The list's view, in the window.
fn viewport(cx: &mut TestAppContext, pg: &Page) -> Bounds<Pixels> {
    pg.view.read_with(cx, |v, _| v.settings.view.borrow().as_ref().map(|s| s.list.viewport_bounds())).expect("Settings' list")
}

/// Section `s`'s head at the list's top (the index's jump).
fn jump(cx: &mut TestAppContext, pg: &Page, s: Section) {
    pg.view.update(cx, |v, cx| v.settings_jump(s, cx));
    settle(cx, pg.w, 8);
}

/// The crumb drawn: its words and where it is.
fn crumb(cx: &mut TestAppContext, pg: &Page) -> Option<(String, Bounds<Pixels>)> {
    let words = pg.view.read_with(cx, |v, _| v.settings_crumb_words())?;
    painted(cx, pg.w, &format!("settings-crumb {words}")).map(|b| (words, b))
}

/// The crumb is the list's top category: its section, then its category,
/// from what is at the list's top as it scrolls; at the top, none.
#[gpui_kit::test]
fn sticky_crumb_is_the_top_category(cx: &mut TestAppContext) {
    let pg = page(cx, "crumb-top", NARROW);
    assert_eq!(crumb(cx, &pg), None, "at the top: the first head is in place, no crumb");
    jump(cx, &pg, Section::Config);
    let mid = viewport(cx, &pg).center();
    wheel(cx, pg.w, mid, 120.);
    let (words, b) = crumb(cx, &pg).expect("a crumb");
    assert_eq!(words, "Daemon config › Model", "the section and the category at the top");
    assert_eq!(b.top(), viewport(cx, &pg).top(), "pinned at the list's top");
    // Past the first category, into the next one's rows.
    for _ in 0..40 {
        wheel(cx, pg.w, mid, 60.);
        if crumb(cx, &pg).is_some_and(|(w, _)| w != words) {
            break;
        }
    }
    let (next, _) = crumb(cx, &pg).expect("a crumb");
    assert!(next.starts_with("Daemon config › ") && next != words, "the next category: {next}");
    jump(cx, &pg, Section::Session);
    wheel(cx, pg.w, mid, 1.);
    assert_eq!(crumb(cx, &pg).map(|(w, _)| w).as_deref(), Some("This session"), "a section with no categories: its name");
}

/// The wheel over the crumb scrolls the list under it.
#[gpui_kit::test]
fn sticky_crumb_takes_no_wheel(cx: &mut TestAppContext) {
    let pg = page(cx, "crumb-wheel", NARROW);
    jump(cx, &pg, Section::App);
    let mid = viewport(cx, &pg).center();
    wheel(cx, pg.w, mid, 40.);
    let (_, band) = crumb(cx, &pg).expect("a crumb");
    let at = scrolled(cx, &pg);
    wheel(cx, pg.w, band.center(), 100.);
    assert!((scrolled(cx, &pg) - at - 100.).abs() < 0.5, "the list scrolled 100 px: {} → {}", at, scrolled(cx, &pg));
}

/// What scrolls under the crumb is hidden: a click there lands on the
/// band, not on the control under it (here Motion's `reduced`). Its hover
/// is stopped by the same rule (`block_mouse_except_scroll`); the test
/// platform can't read a hover (it only styles), so the click is asserted.
#[gpui_kit::test]
fn nothing_under_the_band_takes_a_click_or_hover(cx: &mut TestAppContext) {
    let pg = page(cx, "crumb-click", NARROW);
    motion_level(cx, &pg.view, Level::Off);
    // A list long enough to scroll This app's rows under the band.
    changed(cx, &pg, |v| v.settings.more_open = true);
    jump(cx, &pg, Section::App);
    let mid = viewport(cx, &pg).center();
    wheel(cx, pg.w, mid, 8.);
    let sel = "choice motion reduced";
    let control = painted(cx, pg.w, sel).expect("Motion's segment, in view");
    let (_, band) = crumb(cx, &pg).expect("a crumb");
    // The segment's middle brought under the band's.
    wheel(cx, pg.w, mid, f32::from(control.center().y - band.center().y));
    let control = painted(cx, pg.w, sel).expect("still laid out, under the band");
    let (_, band) = crumb(cx, &pg).expect("the crumb");
    assert!(band.contains(&control.center()), "under the band: {control:?} in {band:?}");
    let level = |cx: &mut TestAppContext| cx.update(|cx| cx.global::<crate::motion::Setting>().level);
    let before = level(cx);
    let at = control.center();
    mouse(cx, pg.w, at, false);
    input(
        cx,
        pg.w,
        PlatformInput::MouseDown(gpui_kit::MouseDownEvent {
            button: gpui_kit::MouseButton::Left,
            position: at,
            modifiers: Modifiers::default(),
            click_count: 1,
            first_mouse: false,
        }),
    );
    input(
        cx,
        pg.w,
        PlatformInput::MouseUp(gpui_kit::MouseUpEvent {
            button: gpui_kit::MouseButton::Left,
            position: at,
            modifiers: Modifiers::default(),
            click_count: 1,
        }),
    );
    settle(cx, pg.w, 8);
    assert_eq!(level(cx), before, "the click under the band picked nothing");
    // Brought below the band by the wheel, the same segment takes it.
    super::settings_continuity_tests::wheel_to(cx, pg.w, sel);
    click(cx, pg.w, sel);
    assert_eq!(level(cx), Some(Level::Reduced), "below the band, it picks");
}

/// The crumb is placement, not motion: at Full, Reduced and Off, the same
/// crumb at the same place for the same scroll, and it asks for no frame.
#[gpui_kit::test]
fn sticky_placement_is_the_same_at_every_level_and_asks_no_frame(cx: &mut TestAppContext) {
    let pg = page(cx, "crumb-levels", NARROW);
    let mut seen = Vec::new();
    for level in [Level::Off, Level::Reduced, Level::Full] {
        motion_level(cx, &pg.view, level);
        settle(cx, pg.w, 8);
        jump(cx, &pg, Section::Config);
        let mid = viewport(cx, &pg).center();
        wheel(cx, pg.w, mid, 150.);
        let c = crumb(cx, &pg).expect("a crumb");
        // PR 7: at Full the tree's in-view bar springs to the new category
        // (PLAN §1.11). It lands; the crumb never moved.
        for _ in 0..100 {
            if !pg.view.read_with(cx, |v, _| v.fx.pending().0) {
                break;
            }
            super::wait(cx, pg.w, &pg.view, 16);
        }
        assert_eq!(crumb(cx, &pg), Some(c.clone()), "{level:?}: the crumb where it was");
        assert!(!pg.view.read_with(cx, |v, _| v.fx.pending().0), "{level:?}: no frame asked for");
        seen.push((c, scrolled(cx, &pg)));
    }
    assert!(seen.windows(2).all(|w| w[0] == w[1]), "the same at every level: {seen:?}");
}

// ── values and words ──────────────────────────────────────────────────

/// A local config value past 256 B: its start and its whole length, never
/// all of it (the reference keeps 256 B a value).
#[gpui_kit::test]
fn a_reference_value_past_256_bytes_shows_its_start_and_length(cx: &mut TestAppContext) {
    let pg = page(cx, "reference-cut", NARROW);
    let long = "s".repeat(300);
    let values = std::collections::HashMap::from([("process_scopes".to_string(), long.clone())]);
    changed(cx, &pg, |v| v.settings.set_reference(Some(crate::settings_rows::Reference::of("~/.synaps-cli/config", Ok(&values)))));
    find(cx, pg.w, "process_scopes");
    let tail = " … 300 bytes";
    let start = &long[..crate::settings_rows::SHOWN_MAX - tail.len()];
    assert!(drawn(cx, pg.w, &format!("reference process_scopes = {start}{tail}")), "its start and its length, within 256 B");
    let held = pg.view.read_with(cx, |v, _| v.settings.reference_value("process_scopes")).expect("read");
    assert!(held.len() <= crate::settings_rows::REFERENCE_MAX, "held: {} B", held.len());
}

/// No tracked caps in Settings (`M O D E L`): a source lint, as
/// `one_stream_fade_policy` lints, over the page and its controls.
#[test]
fn settings_has_no_tracked_caps() {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    for f in ["settings_view.rs", "settings_controls.rs"] {
        let src = std::fs::read_to_string(dir.join(f)).expect("a source file");
        let b = src.as_bytes();
        let caps = (0..b.len().saturating_sub(3))
            .find(|&i| b[i].is_ascii_uppercase() && b[i + 1] == b' ' && b[i + 2].is_ascii_uppercase() && b[i + 3] == b' ');
        assert!(caps.is_none(), "{f}: tracked caps at {:?}", caps.map(|i| &src[i.saturating_sub(20)..(i + 20).min(src.len())]));
    }
}

// ── the budget gates (§4, "From PR 6") ────────────────────────────────

/// The meters: window paints (the top bar clock's own draws aside), the
/// app's frames, the beat layer's paints, Settings pane renders and list
/// item builds; and the clock's own draws: its tick's, the clock alone
/// rendered (BRIEF-clock: the one draw at rest, once a second).
pub(super) fn meters(cx: &mut TestAppContext, view: &Entity<AppView>) -> [u64; 6] {
    view.read_with(cx, |v, _| {
        let fx = &v.fx;
        let clock = fx.clock_alone.get();
        [fx.window_paints.get() - clock, fx.frames(), fx.layer_paints.get(), fx.pane_renders.get(), fx.item_builds.get(), clock]
    })
}

pub(super) fn delta(a: [u64; 6], b: [u64; 6]) -> [u64; 6] {
    std::array::from_fn(|i| b[i] - a[i])
}

/// The beat layer alone told to draw (a running glyph's beat), the app
/// cached: the window paints once, the app draws nothing, the layer once.
#[gpui_kit::test]
fn window_paints_see_a_beat_only_frame(cx: &mut TestAppContext) {
    let pg = super::settings_continuity_tests::window(cx, "meter-beat", NARROW);
    settle(cx, pg.w, 8);
    let m0 = meters(cx, &pg.view);
    let beat = shell(cx, pg.w).read_with(cx, |s, _| s.beat());
    beat.update(cx, |_, cx| cx.notify());
    cx.run_until_parked();
    let d = delta(m0, meters(cx, &pg.view));
    assert_eq!(&d[..3], &[1, 0, 1], "a beat-only frame: window paints, app frames, layer paints");
}

/// A window draw that reuses the app's cached frame (its root told, the
/// app not): the window paints once, the app draws nothing.
#[gpui_kit::test]
fn window_paints_see_a_cached_app_frame(cx: &mut TestAppContext) {
    let pg = super::settings_continuity_tests::window(cx, "meter-cached", NARROW);
    settle(cx, pg.w, 8);
    let m0 = meters(cx, &pg.view);
    shell(cx, pg.w).update(cx, |_, cx| cx.notify());
    cx.run_until_parked();
    let d = delta(m0, meters(cx, &pg.view));
    assert_eq!(&d[..2], &[1, 0], "a cached app frame: window paints, app frames");
}

fn shell(cx: &mut TestAppContext, w: AnyWindowHandle) -> Entity<crate::beat::Shell> {
    cx.update_window(w, |root, _, cx| {
        let root = root.downcast::<gpui_kit::base::Root>().unwrap_or_else(|_| panic!("a Base root"));
        root.read(cx).view().clone().downcast::<crate::beat::Shell>().unwrap_or_else(|_| panic!("the app's shell"))
    })
    .expect("the window")
}

/// `ms` on the test's clocks (the executor's and the motion clock), 100 ms
/// at a time, with no frame drawn but those the app asks for.
pub(super) fn idle_for(cx: &mut TestAppContext, view: &Entity<AppView>, ms: u64) {
    let step = std::time::Duration::from_millis(100);
    for _ in 0..ms / 100 {
        view.read_with(cx, |v, _| v.fx.set_clock(v.fx.clock() + step));
        cx.executor().advance_clock(step);
        cx.run_until_parked();
    }
}

/// The top bar's clock's wakes so far, and its renders.
fn clock_ticks(cx: &mut TestAppContext, w: AnyWindowHandle) -> (u64, u64) {
    let clock = shell(cx, w).read_with(cx, |s, _| s.clock());
    clock.read_with(cx, |c, _| (c.ticks, c.renders))
}

/// Settings open, its find focused, at `level`: past the caret's rest and
/// every glow, then 70 s across the 60 s dash poll (identical replies).
/// Nothing draws but the top bar's clock (the one timer at rest, by
/// design: BRIEF-clock): one wake a second, 70, each a window draw that
/// renders the clock alone, no app frame, no pane render, no other paint.
/// A control in the same span: one `notify` on a timer, one window paint.
fn settings_idle(cx: &mut TestAppContext, level: Level) {
    // No running turn anywhere: every demo session at rest, before
    // Settings opens.
    let pg = super::settings_continuity_tests::window(cx, &format!("idle-{level:?}"), NARROW);
    pg.view.update(cx, |v, cx| {
        for s in &mut v.model.sessions {
            (s.busy, s.awaiting_input, s.subagents_running, s.workers) = (false, 0, 0, Default::default());
            s.workers = Default::default();
        }
        let live = v.panes.cur.live;
        v.model.lives[live].transcript.set_busy(false);
        v.model.rail_gen += 1;
        cx.notify();
    });
    settle(cx, pg.w, 8);
    super::settings_continuity_tests::open_settings(cx, &pg);
    let dash = super::settings_continuity_tests::Dash::new(json!({"bash_timeout": "120"}));
    super::settings_continuity_tests::local(cx, &pg, &dash);
    motion_level(cx, &pg.view, level);
    click(cx, pg.w, "settings-find");
    pg.view.update(cx, |v, cx| v.start_dash_poll(cx));
    super::wait(cx, pg.w, &pg.view, 12_000);
    let (m0, k0) = (meters(cx, &pg.view), clock_ticks(cx, pg.w));
    let sites: Vec<String> = pg.view.read_with(cx, |v, _| v.fx.sites().iter().map(|s| format!("{s:?}")).collect());
    assert!(sites.is_empty(), "{level:?}: nothing on screen beats: {sites:?}");
    idle_for(cx, &pg.view, 70_000);
    let (d, k) = (delta(m0, meters(cx, &pg.view)), clock_ticks(cx, pg.w));
    let (ticks, renders) = (k.0 - k0.0, k.1 - k0.1);
    assert_eq!(ticks, 70, "{level:?}: the clock's wakes in 70 s: one a second");
    assert_eq!(
        (d[0], d[1], d[3], d[5], renders),
        (0, 0, 0, ticks, ticks),
        "{level:?}: 70 s at rest drew {} window paints, {} app frames, {} pane renders, {} clock draws ({ticks} clock wakes, {renders} clock renders)",
        d[0],
        d[1],
        d[3],
        d[5]
    );
    // The control: a timer's notify, inside such a span, is seen.
    pg.view.update(cx, |_, cx| {
        let timer = cx.background_executor().timer(std::time::Duration::from_millis(300));
        cx.spawn(async move |this, cx| {
            timer.await;
            let _ = this.update(cx, |_, cx| cx.notify());
        })
        .detach();
    });
    let (m1, k1) = (meters(cx, &pg.view), clock_ticks(cx, pg.w));
    idle_for(cx, &pg.view, 1_000);
    let (ticks, d) = (clock_ticks(cx, pg.w).0 - k1.0, delta(m1, meters(cx, &pg.view)));
    assert_eq!((ticks, d[5]), (1, 1), "{level:?}: the clock's one wake and draw in the second");
    assert_eq!(d[0], 1, "{level:?}: the control's notify, one window paint");
}

#[gpui_kit::test]
fn settings_idle_full(cx: &mut TestAppContext) {
    settings_idle(cx, Level::Full);
}

#[gpui_kit::test]
fn settings_idle_reduced(cx: &mut TestAppContext) {
    settings_idle(cx, Level::Reduced);
}

#[gpui_kit::test]
fn settings_idle_off(cx: &mut TestAppContext) {
    settings_idle(cx, Level::Off);
}

/// The items a frame may lay out: those in view and within the list's
/// overdraw past it.
fn in_reach(cx: &mut TestAppContext, pg: &Page) -> u64 {
    pg.view.read_with(cx, |v, _| v.settings_items_in_reach())
}

/// One frame of the pane, drawn (its own notify, drawn as the update
/// ends): the items it built.
fn one_frame(cx: &mut TestAppContext, pg: &Page) -> u64 {
    let m0 = meters(cx, &pg.view);
    pg.view.update(cx, |v, cx| v.settings_redraw(cx));
    cx.run_until_parked();
    let d = delta(m0, meters(cx, &pg.view));
    assert_eq!(d[3], 1, "one pane render: {d:?}");
    d[4]
}

/// A frame builds only the rows in reach (in view and the overdraw), on
/// open, after a page's scroll and after a jump to the end; never the page.
#[gpui_kit::test]
fn settings_builds_only_visible_rows(cx: &mut TestAppContext) {
    let pg = page(cx, "visible", NARROW);
    pg.view.update(cx, |v, cx| {
        v.settings.more_open = true;
        v.views_changed(cx);
    });
    settle(cx, pg.w, 8);
    let total = pg.view.read_with(cx, |v, _| v.settings.view.borrow().as_ref().map_or(0, |s| s.list.item_count())) as u64;
    let check = |cx: &mut TestAppContext, what: &str| {
        let built = one_frame(cx, &pg);
        let reach = in_reach(cx, &pg);
        assert!(built > 0 && built <= reach, "{what}: {built} built, {reach} in reach");
        assert!(built * 3 < total, "{what}: {built} of {total} items built");
    };
    check(cx, "open");
    let mid = viewport(cx, &pg).center();
    let page_h = f32::from(viewport(cx, &pg).size.height);
    wheel(cx, pg.w, mid, page_h);
    check(cx, "a page down");
    jump(cx, &pg, Section::Plugins);
    check(cx, "the end");
}

/// 200 stream events to the session behind Settings, at `level`: the
/// window paints for the rail (the stream is seen), and the pane renders
/// and builds nothing (PLAN §3.6). The control: the dash's value changed
/// and read again, the pane draws it.
fn pane_ignores_a_stream(cx: &mut TestAppContext, level: Level) {
    let (pg, dash) = daemon_page(cx, &format!("stream-{level:?}"), json!({"bash_timeout": "120"}));
    motion_level(cx, &pg.view, level);
    settle(cx, pg.w, 8);
    heard(cx, pg.w, &pg.view, vec![json!({"ev": "stream", "event": {"kind": "llm", "llm": "response_start"}})]);
    settle(cx, pg.w, 8);
    let m0 = meters(cx, &pg.view);
    for k in 0..200 {
        heard(cx, pg.w, &pg.view, vec![json!({"ev": "stream", "event": {"kind": "llm", "llm": "text", "text": format!("word{k} ")}})]);
        settle(cx, pg.w, 2);
    }
    let d = delta(m0, meters(cx, &pg.view));
    assert!(d[0] > 0 && d[1] > 0, "{level:?}: the stream drew the app ({} window paints, {} app frames)", d[0], d[1]);
    assert_eq!(
        (d[3], d[4]),
        (0, 0),
        "{level:?}: 200 stream events: {} Settings pane renders, {} items built ({} window paints, {} app frames)",
        d[3],
        d[4],
        d[0],
        d[1]
    );
    // The control: a change Settings shows still draws it (the dash's
    // config read again, as its reply lands).
    dash.set("bash_timeout", json!("300"));
    let m1 = meters(cx, &pg.view);
    changed(cx, &pg, |v| v.dash.config = Some(dash.snapshot()));
    let d = delta(m1, meters(cx, &pg.view));
    assert!(d[3] > 0 && d[4] > 0, "{level:?}: the dash's change drew the pane: {d:?}");
    find(cx, pg.w, "bash_timeout");
    assert!(painted(cx, pg.w, "field-bash_timeout = 300").is_some(), "{level:?}: and shows it");
}

#[gpui_kit::test]
fn settings_pane_ignores_a_stream(cx: &mut TestAppContext) {
    pane_ignores_a_stream(cx, Level::Full);
}

#[gpui_kit::test]
fn settings_pane_ignores_a_stream_reduced(cx: &mut TestAppContext) {
    pane_ignores_a_stream(cx, Level::Reduced);
}

#[gpui_kit::test]
fn settings_pane_ignores_a_stream_off(cx: &mut TestAppContext) {
    pane_ignores_a_stream(cx, Level::Off);
}

/// The pane is drawn apart from the app's frame (`views.rs`' `Apart`), in
/// its place in the app's dispatch tree: its find takes focus and keys,
/// and the app's keys still act from there (Usage's key opens Usage).
#[gpui_kit::test]
fn keys_reach_the_app_from_the_pane(cx: &mut TestAppContext) {
    let pg = page(cx, "pane-keys", NARROW);
    find(cx, pg.w, "bash");
    assert_eq!(pg.view.read_with(cx, |v, _| v.settings_query()), "bash", "typed into the find");
    let focused = cx.update_window(pg.w, |_, window, cx| {
        gpui_kit::Focusable::focus_handle(pg.view.read(cx).settings_find.read(cx), cx).is_focused(window)
    });
    assert_eq!(focused.ok(), Some(true), "the find has focus");
    let (_, usage, _) = crate::views::view_keys(cfg!(target_os = "macos"), cfg!(target_os = "linux"));
    super::keys_tests::press(cx, pg.w, usage);
    assert_eq!(pg.view.read_with(cx, |v, _| v.model.tabs.view()), Some(crate::tabs::Kind::Usage), "the app's key, from the pane");
}

// ── the list's length, cold (Shady #118 A2) ──────────────────────────
//
// Unix only: they read the bar's thumb log, which is unix-only
// (`scrollbar.rs`' `thumbs`, as the split suites read it).

/// The list's length as its bar reads it (px: its scroll's end plus its
/// viewport), and its item count.
#[cfg(unix)]
fn length(cx: &mut TestAppContext, pg: &Page) -> (f32, usize) {
    pg.view.read_with(cx, |v, _| {
        let view = v.settings.view.borrow();
        let l = &view.as_ref().expect("Settings' list").list;
        (f32::from(l.max_offset_for_scrollbar().y + l.viewport_bounds().size.height), l.item_count())
    })
}

/// The list's top item.
fn top(cx: &mut TestAppContext, pg: &Page) -> usize {
    pg.view.read_with(cx, |v, _| v.settings.view.borrow().as_ref().map(|s| s.list.logical_scroll_top().item_ix)).expect("Settings' list")
}

/// The last item drawn whole in the viewport.
fn last_in_view(cx: &mut TestAppContext, pg: &Page) -> bool {
    pg.view.read_with(cx, |v, _| {
        let view = v.settings.view.borrow();
        let l = &view.as_ref().expect("Settings' list").list;
        let (vp, n) = (l.viewport_bounds(), l.item_count());
        l.bounds_for_item(n - 1).is_some_and(|b| b.bottom() <= vp.bottom() + px(1.) && b.top() >= vp.top() - px(1.))
    })
}

/// The bar's thumb, as a frame of the pane painted it, the pointer over
/// the pane (the bar shows): [x, y, w, h].
#[cfg(unix)]
fn thumb(cx: &mut TestAppContext, pg: &Page) -> [f32; 4] {
    let mid = viewport(cx, pg).center();
    mouse(cx, pg.w, mid, false);
    pg.view.update(cx, |v, cx| v.settings_redraw(cx));
    settle(cx, pg.w, 8);
    pg.view.read_with(cx, |v, _| v.bars.settings.thumbs().last().and_then(|t| t.2)).expect("a thumb painted")
}

/// Settings' thumb held and dragged, Motion Off: the bar takes each move
/// in the capture phase (`scrollbar.rs`: no element's handler meets it)
/// and no glide follows it to draw; the window hears each as it is
/// dispatched, ahead of the bar (Shady #162 R3-P3-03).
#[gpui_kit::test]
#[cfg(unix)]
fn a_thumb_drag_is_heard_before_the_bar_takes_it(cx: &mut TestAppContext) {
    let pg = page(cx, "thumb-heard", NARROW);
    changed(cx, &pg, |v| v.settings.more_open = true);
    motion_level(cx, &pg.view, Level::Off);
    settle(cx, pg.w, 8);
    pg.view.update(cx, |v, _| v.fx.pin_clock());
    let [x, y0, w, h] = thumb(cx, &pg);
    let from = point(px(x + w / 2.), px(y0 + h / 2.));
    button(cx, pg.w, from, true);
    let top0 = top(cx, &pg);
    for k in 1..=4 {
        let t = pg.view.read_with(cx, |v, _| {
            v.fx.set_clock(v.fx.clock() + std::time::Duration::from_secs(1));
            v.fx.clock()
        });
        let at = point(from.x, px(y0 + h / 2. + 30. * k as f32));
        cx.update(|cx| cx.set_global(crate::motion::Met(None)));
        let view = pg.view.clone();
        cx.update_window(pg.w, |_, window, cx| {
            let ev = gpui_kit::MouseMoveEvent {
                position: at,
                pressed_button: Some(gpui_kit::MouseButton::Left),
                modifiers: Modifiers::default(),
            };
            window.dispatch_event(PlatformInput::MouseMove(ev), cx);
            assert_eq!(view.read(cx).fx.busy_at(), Some(t), "move {k}: heard as it is dispatched");
            assert_eq!(cx.try_global::<crate::motion::Met>().copied(), Some(crate::motion::Met(None)), "move {k}: the bar took it");
        })
        .expect("the window");
        cx.run_until_parked();
    }
    button(cx, pg.w, point(from.x, px(y0 + h / 2. + 120.)), false);
    assert!(top(cx, &pg) > top0, "the thumb dragged the list");
}

/// The left button down or up at `at`.
#[cfg(unix)]
fn button(cx: &mut TestAppContext, w: AnyWindowHandle, at: gpui_kit::Point<Pixels>, down: bool) {
    let ev = if down {
        PlatformInput::MouseDown(gpui_kit::MouseDownEvent {
            button: gpui_kit::MouseButton::Left,
            position: at,
            modifiers: Modifiers::default(),
            click_count: 1,
            first_mouse: false,
        })
    } else {
        PlatformInput::MouseUp(gpui_kit::MouseUpEvent {
            button: gpui_kit::MouseButton::Left,
            position: at,
            modifiers: Modifiers::default(),
            click_count: 1,
        })
    };
    input(cx, w, ev);
    settle(cx, w, 8);
}

/// The thumb taken at its middle and let go with its middle at `y` (px in
/// the window), by the pointer.
/// The thumb dragged to `y`, in four moves: the most items one of its
/// frames built, and the most that frame's list held in reach.
#[cfg(unix)]
fn drag_thumb(cx: &mut TestAppContext, pg: &Page, y: f32) -> (u64, u64) {
    let [x, y0, w, h] = thumb(cx, pg);
    let from = point(px(x + w / 2.), px(y0 + h / 2.));
    button(cx, pg.w, from, true);
    let mut most = (0, 0);
    for k in 1..=4 {
        let at = point(from.x, px(y0 + h / 2. + (y - y0 - h / 2.) * k as f32 / 4.));
        let m0 = meters(cx, &pg.view);
        mouse(cx, pg.w, at, true);
        most = (most.0.max(built(cx, pg, m0)), most.1.max(in_reach(cx, pg)));
    }
    button(cx, pg.w, point(from.x, px(y)), false);
    most
}

/// Items built since `m0`.
#[cfg(unix)]
fn built(cx: &mut TestAppContext, pg: &Page, m0: [u64; 6]) -> u64 {
    delta(m0, meters(cx, &pg.view))[4]
}

/// The whole list walked by the wheel, a page at a time, to its end: its
/// length, every item measured, and each item kind's mean height.
#[cfg(unix)]
fn walked(cx: &mut TestAppContext, pg: &Page) -> (f32, String) {
    let vp = viewport(cx, pg);
    let page_h = f32::from(vp.size.height);
    let mut seen = std::collections::BTreeMap::<usize, (String, f32)>::new();
    for _ in 0..200 {
        pg.view.read_with(cx, |v, _| {
            let view = v.settings.view.borrow();
            let s = view.as_ref().expect("Settings' list");
            for (ix, e) in s.results.items.iter().enumerate() {
                if let Some(b) = s.list.bounds_for_item(ix) {
                    let kind = format!("{:?}", e.item).split('(').next().unwrap_or_default().to_string();
                    seen.insert(ix, (kind, f32::from(b.size.height)));
                }
            }
        });
        if last_in_view(cx, pg) {
            break;
        }
        wheel(cx, pg.w, vp.center(), page_h);
    }
    let mut kinds = std::collections::BTreeMap::<String, (f32, u32)>::new();
    for (k, h) in seen.values() {
        let e = kinds.entry(k.clone()).or_default();
        (e.0, e.1) = (e.0 + h, e.1 + 1);
    }
    let means = kinds.iter().map(|(k, (s, n))| format!("{k} {:.1} ×{n}", s / *n as f32)).collect::<Vec<_>>().join(", ");
    (length(cx, pg).0, means)
}

/// On a cold page, before it has drawn its rows: its length is the whole
/// list's (within its guesses), not the part drawn; one page-long wheel
/// moves it a page; a click on the bar's track pages; the thumb dragged
/// to the middle reaches the middle's rows and to the end the last. Again
/// after a find and its clearing, a row opened and a resize. Every step
/// builds only what is in reach, never the list.
#[gpui_kit::test]
#[cfg(unix)]
fn the_bar_knows_the_whole_list_cold(cx: &mut TestAppContext) {
    let pg = page(cx, "cold-bar", NARROW);
    changed(cx, &pg, |v| v.settings.more_open = true);
    let (cold, n) = length(cx, &pg);
    let vp = viewport(cx, &pg);
    let page_h = f32::from(vp.size.height);
    assert!(n > 100, "the whole inventory: {n} items");
    assert!(cold > page_h * 10., "cold: {cold} px for {n} items, a {page_h} px page");
    // One page-long wheel: a page.
    let m0 = meters(cx, &pg.view);
    wheel(cx, pg.w, vp.center(), page_h);
    assert!((scrolled(cx, &pg) - page_h).abs() < 0.5, "one page's wheel: {} of {page_h}", scrolled(cx, &pg));
    assert!(built(cx, &pg, m0) * 3 < n as u64, "a page: {} of {n} built", built(cx, &pg, m0));
    // A click on the track under the thumb: a page more.
    let [x, y, w, h] = thumb(cx, &pg);
    let below = point(px(x + w / 2.), px((y + h + 40.).min(f32::from(vp.bottom()) - 2.)));
    let was = scrolled(cx, &pg);
    button(cx, pg.w, below, true);
    button(cx, pg.w, below, false);
    assert!((scrolled(cx, &pg) - was - page_h).abs() < 0.5, "a track click: a page ({was} to {})", scrolled(cx, &pg));
    // The thumb to the middle: the middle's items; to the end: the last.
    // Each of a drag's frames builds what is in reach, never the list (an
    // item at most twice: a walk back from the end measures it, then the
    // frame lays it out, gpui-pre 0.3.12 `list.rs:1136`).
    let (most, reach) = drag_thumb(cx, &pg, f32::from(vp.center().y));
    let mid = top(cx, &pg);
    assert!(mid * 4 > n && mid * 4 < n * 3, "the thumb at the middle: item {mid} of {n} at the top");
    assert!(most <= reach * 2 && most * 3 < n as u64, "a drag's frame: at most {most} of {n} built ({reach} in reach)");
    let (most, reach) = drag_thumb(cx, &pg, f32::from(vp.bottom()) + 40.);
    assert!(last_in_view(cx, &pg), "the thumb at the end: the last item");
    assert!(most <= reach * 2 && most * 3 < n as u64, "a drag's frame: at most {most} of {n} built ({reach} in reach)");
    // Every item measured: the cold length was the list's, within its
    // guesses.
    wheel(cx, pg.w, vp.center(), -cold);
    let (whole, means) = walked(cx, &pg);
    assert!(cold > whole * 0.85 && cold < whole * 1.3, "cold {cold} px, measured {whole} px ({means})");
    // A find and its clearing: a new list, cold again, still whole.
    find(cx, pg.w, "a");
    let (found, k) = length(cx, &pg);
    assert!(k > 30 && found > page_h * 2., "found: {k} items, {found} px");
    let (most, reach) = drag_thumb(cx, &pg, f32::from(vp.bottom()) + 40.);
    assert!(last_in_view(cx, &pg), "found, the thumb at the end: the last item");
    assert!(most <= reach * 2 && most * 3 < k as u64, "found, a drag's frame: at most {most} of {k} built ({reach} in reach)");
    find(cx, pg.w, "");
    let (cleared, _) = length(cx, &pg);
    assert!(cleared > whole * 0.85, "cleared: {cleared} px of {whole}");
    // A row opened (its help, whole): the length still the list's.
    click(cx, pg.w, "help theme");
    let (open, _) = length(cx, &pg);
    assert!(open > whole * 0.85, "a row open: {open} px of {whole}");
    let (most, reach) = drag_thumb(cx, &pg, f32::from(vp.bottom()) + 40.);
    assert!(last_in_view(cx, &pg), "a row open, the thumb at the end: the last item");
    assert!(most <= reach * 2 && most * 3 < n as u64, "a row open, a drag's frame: at most {most} of {n} built ({reach} in reach)");
    // Resized: every measure dropped (GPUI's, at a new width), every item
    // guessed again.
    gpui_kit::VisualTestContext::from_window(pg.w, cx).simulate_resize(gpui_kit::size(px(1920.), px(1080.)));
    settle(cx, pg.w, 8);
    let (wide, _) = length(cx, &pg);
    let vp = viewport(cx, &pg);
    assert!(wide > f32::from(vp.size.height) * 8., "resized: {wide} px");
    let (most, reach) = drag_thumb(cx, &pg, f32::from(vp.center().y));
    let mid = top(cx, &pg);
    assert!(mid * 4 > n && mid * 4 < n * 3, "resized, the thumb at the middle: item {mid} of {n} at the top");
    assert!(most <= reach * 2 && most * 3 < n as u64, "resized, a drag's frame: at most {most} of {n} built ({reach} in reach)");
}

// ── what a cap cuts (Shady #118 B2, B3) ──────────────────────────────

/// `n` providers, each named `p{i}`, and `m` plugins, `g{i}`; the last of
/// each named `last`: the snapshot's (a dash reply).
fn listed(cx: &mut TestAppContext, pg: &Page, n: usize, m: usize, last: &str) {
    let name = |p: char, i: usize, of: usize| if i + 1 == of { format!("{last}{p}") } else { format!("{p}{i:03}") };
    changed(cx, pg, |v| {
        let mut snap = v.dash.config.clone().expect("the daemon's config");
        snap.providers = (0..n)
            .map(|i| crate::dash::Provider { name: name('p', i, n), kind: "openai".into(), source: "config.toml".into(), note: None })
            .collect();
        snap.plugins = (0..m)
            .map(|i| crate::dash::Plugin { name: name('g', i, m), scope: "user".into(), enabled: true, ..Default::default() })
            .collect();
        v.dash.config = Some(snap);
    });
}

/// The rows the list holds for Providers and Plugins, and their overflow
/// lines.
fn held(cx: &mut TestAppContext, pg: &Page) -> ([u16; 2], [bool; 2]) {
    pg.view.read_with(cx, |v, _| {
        let b = v.settings.view.borrow();
        let s = b.as_ref().expect("the view");
        let over = |sec: Section| s.results.items.iter().any(|e| e.item == crate::settings_rows::Item::Over(sec));
        (
            [s.results.counts[Section::Providers.ix()], s.results.counts[Section::Plugins.ix()]],
            [over(Section::Providers), over(Section::Plugins)],
        )
    })
}

/// At a cap less one and at it: every entry a row, no overflow line; one
/// past it, the cap's rows and `and 1 more`, reached by the wheel at the
/// window's size; grown and shrunk, the line follows; a find only an entry
/// past the cap would match says it isn't searched.
#[gpui_kit::test]
fn providers_and_plugins_past_their_caps_say_how_many(cx: &mut TestAppContext) {
    use crate::settings_rows::{MAX_PLUGINS as G, MAX_PROVIDERS as P};
    let (pg, _dash) = daemon_page(cx, "over", json!({}));
    let p16 = |n: usize| n as u16;
    for (n, m) in [(P - 1, G - 1), (P, G)] {
        listed(cx, &pg, n, m, "last");
        assert_eq!(held(cx, &pg), ([p16(n), p16(m)], [false, false]), "{n} providers, {m} plugins: each a row, nothing over");
    }
    listed(cx, &pg, P + 1, G + 1, "omitted");
    assert_eq!(held(cx, &pg), ([p16(P), p16(G)], [true, true]), "one past each: the caps' rows, and the rest said");
    let providers = format!("over 5 = and 1 more provider, past the list's {P}: not listed, not searched");
    let plugins = format!("over 6 = and 1 more plugin, past the list's {G}: not listed, not searched");
    super::settings_continuity_tests::wheel_to(cx, pg.w, &providers);
    assert!(drawn(cx, pg.w, &providers), "seen at the window's size");
    super::settings_continuity_tests::wheel_to(cx, pg.w, &plugins);
    assert!(drawn(cx, pg.w, &plugins), "seen at the window's size");
    listed(cx, &pg, P + 3, G + 2, "omitted");
    assert_eq!(held(cx, &pg), ([p16(P), p16(G)], [true, true]), "grown");
    let lines = pg.view.read_with(cx, |v, _| v.settings.view.borrow().as_ref().map(|s| s.inv.over)).expect("the view");
    assert_eq!(lines, [3, 2], "how many past each cap");
    listed(cx, &pg, P - 1, G, "last");
    assert_eq!(held(cx, &pg), ([p16(P - 1), p16(G)], [false, false]), "shrunk: nothing over");
    // The one past the cap is the only match: no row, and the line says
    // the find didn't look there.
    listed(cx, &pg, P + 1, G + 1, "omitted");
    find(cx, pg.w, "omittedp");
    assert_eq!(held(cx, &pg), ([0, 0], [true, true]), "found nothing listed; both lines");
    assert!(drawn(cx, pg.w, &providers), "under the find");
    assert!(!drawn(cx, pg.w, "settings-nothing omittedp"), "not `nothing matches`: it wasn't searched");
}

/// Past a preview's cap, each kind of value, a sentinel after its 256th
/// byte (and a name past its 64th): its row, reached at the window's
/// size and opened, shows it whole; closed, only the preview; opened,
/// the inventory holds no more.
#[gpui_kit::test]
fn a_cut_value_opens_whole(cx: &mut TestAppContext) {
    let (pg, _dash) = daemon_page(cx, "whole", json!({"compaction_model": format!("{}SENTINEL-CONFIG", bytes('c', 300))}));
    let version = format!("1.{}SENTINEL-VERSION", bytes('v', 300));
    let favs = format!("/{}/SENTINEL-FAVS", bytes('f', 300));
    let name = format!("{}SENTINEL-NAME", bytes('n', 70));
    let source = format!("{}SENTINEL-SOURCE", bytes('s', 300));
    changed(cx, &pg, |v| {
        v.model.daemon = Some(crate::model::Daemon { version: version.clone(), profile: None, pid: 7 });
        let mut snap = v.dash.config.clone().expect("the config");
        snap.providers = vec![crate::dash::Provider { name: name.clone(), kind: "openai".into(), source: source.clone(), note: None }];
        snap.writable = false;
        v.dash.config = Some(snap);
        v.app_settings.pickers = crate::model_list::Source {
            favorites: crate::model_list::Where::File(favs.clone().into()),
            logins: crate::model_list::Where::Command("SENTINEL-LOGINS".into()),
            warning: None,
        };
    });
    let inv = |cx: &mut TestAppContext| {
        pg.view.read_with(cx, |v, _| v.settings.view.borrow().as_ref().map(|s| s.inv.retained())).expect("the view")
    };
    let held_before = inv(cx);
    let provider = format!("openai · from {source}");
    let pickers = format!("favorites file {favs} · logins command SENTINEL-LOGINS");
    let config = format!("{}SENTINEL-CONFIG", bytes('c', 300));
    // (find, the row, what opens it, its whole value, its whole name)
    let cases: [(&str, &str, &str, &str, Option<&str>); 4] = [
        ("version", "fact-2", "row fact-2", &version, None),
        ("openai", "fact-9", "row fact-9", &provider, Some(&name)),
        ("pickers", "app-pickers", "help pickers.source", &pickers, None),
        ("compaction_model", "config-compaction_model", "help compaction_model", &config, None),
    ];
    for (q, id, opener, whole, whole_name) in cases {
        find(cx, pg.w, q);
        super::settings_continuity_tests::wheel_to(cx, pg.w, &format!("row {id}"));
        assert!(!drawn(cx, pg.w, &format!("whole {id} = {whole}")), "{id}: closed, the preview only");
        let shown = pg.view.read_with(cx, |v, _| {
            let b = v.settings.view.borrow();
            let s = b.as_ref().expect("the view");
            s.inv.rows.iter().find(|r| crate::settings_view::row_name(r) == id).map(|r| r.shown.len())
        });
        assert!(shown.is_some_and(|n| n <= 256), "{id}: its preview ≤ 256 B: {shown:?}");
        click(cx, pg.w, opener);
        assert!(drawn(cx, pg.w, &format!("whole {id} = {whole}")), "{id}: open, whole");
        if let Some(n) = whole_name {
            assert!(drawn(cx, pg.w, &format!("whole-name {id} = {n}")), "{id}: its name whole");
        }
        click(cx, pg.w, opener);
        assert!(!drawn(cx, pg.w, &format!("whole {id} = {whole}")), "{id}: closed again");
    }
    let held_after = inv(cx);
    assert_eq!(held_after, held_before, "opened and closed: the inventory holds no whole value");
}

/// `sel` brought into view by the wheel, and wholly in the list's view:
/// where it is.
fn whole_in_view(cx: &mut TestAppContext, pg: &Page, sel: &str) -> Bounds<Pixels> {
    super::settings_continuity_tests::wheel_to(cx, pg.w, sel);
    let (b, vp) = (painted(cx, pg.w, sel).expect("painted"), viewport(cx, pg));
    assert!(
        b.left() >= vp.left() && b.right() <= vp.right() && b.top() >= vp.top() && b.bottom() <= vp.bottom(),
        "{sel}: {b:?}, all in {vp:?}"
    );
    b
}

/// Shady #118 R2-B2a: under both byte caps, so nothing is cut by its bytes,
/// but wider than its closed control: Model picker source's value (a
/// read-only app row: its locked control cuts it at its width) and a
/// provider's name (its label cut at 180 px). Opened by a click, the row
/// shows each whole, wrapping in the row, all of it in view; closed, it
/// doesn't.
#[gpui_kit::test]
fn an_open_row_shows_what_its_control_cuts(cx: &mut TestAppContext) {
    let (pg, _dash) = daemon_page(cx, "whole-wide", json!({}));
    let favs = format!("/{}SENTINEL-FAVS", "wide/".repeat(30));
    let name = format!("{}SENTINEL", "W".repeat(50));
    changed(cx, &pg, |v| {
        let mut snap = v.dash.config.clone().expect("the config");
        snap.providers = vec![crate::dash::Provider { name: name.clone(), kind: "openai".into(), source: "env".into(), note: None }];
        v.dash.config = Some(snap);
        v.app_settings.pickers = crate::model_list::Source {
            favorites: crate::model_list::Where::File(favs.clone().into()),
            logins: crate::model_list::Where::Command("SENTINEL-LOGINS".into()),
            warning: None,
        };
    });
    let pickers = format!("favorites file {favs} · logins command SENTINEL-LOGINS");
    assert!(pickers.len() < 256 && name.len() < 64, "under the caps: {} B, {} B", pickers.len(), name.len());
    // (find, the row, what opens it, the whole line, kept whole in the row)
    let cases: [(&str, &str, &str, String); 2] = [
        ("pickers", "app-pickers", "help pickers.source", format!("whole app-pickers = {pickers}")),
        ("openai", "fact-9", "row fact-9", format!("whole-name fact-9 = {name}")),
    ];
    for (q, id, opener, whole) in cases {
        find(cx, pg.w, q);
        super::settings_continuity_tests::wheel_to(cx, pg.w, &format!("row {id}"));
        let kept = pg.view.read_with(cx, |v, _| {
            let b = v.settings.view.borrow();
            let s = b.as_ref().expect("the view");
            s.inv
                .rows
                .iter()
                .find(|r| crate::settings_view::row_name(r) == id)
                .map(|r| (r.shown.to_string(), r.name.as_deref().map(str::to_string)))
        });
        let kept = kept.expect("the row");
        assert!(kept.0 == pickers || kept.1.as_deref() == Some(name.as_str()), "{id}: held whole, not cut by its bytes: {kept:?}");
        assert!(!drawn(cx, pg.w, &whole), "{id}: closed, no whole line");
        click(cx, pg.w, opener);
        let b = whole_in_view(cx, &pg, &whole);
        if id == "app-pickers" {
            assert!(f32::from(b.size.height) >= 30., "{id}: it wraps: {b:?}");
        } else {
            assert!(f32::from(b.size.width) > 180., "{id}: wider than its label: {b:?}");
        }
        super::settings_continuity_tests::wheel_to(cx, pg.w, &format!("row {id}"));
        click(cx, pg.w, opener);
        assert!(!drawn(cx, pg.w, &whole), "{id}: closed again");
    }
}

/// Shady #118 R2-B2b: the config gate closed for a reason past 512 B with a
/// tail of its own. A locked daemon row, opened, says the whole reason (the
/// gate's sentence as `config_gate()` says it, then where to change it),
/// all of it in view; the inventory holds its capped preview only.
#[gpui_kit::test]
fn an_open_locked_row_says_the_whole_gate(cx: &mut TestAppContext) {
    let (pg, _dash) = daemon_page(cx, "gate-whole", json!({"bash_timeout": "120"}));
    let why = format!("{}SENTINEL-GATE-TAIL", "its socket answers from another profile, ".repeat(16));
    changed(cx, &pg, |v| v.dash.local = Some(Err(why.clone())));
    let gate = pg.view.read_with(cx, |v, _| v.config_gate()).expect_err("the gate closed");
    assert!(gate.len() > 600 && gate.ends_with("SENTINEL-GATE-TAIL"), "the gate's sentence: {} B", gate.len());
    find(cx, pg.w, "bash_timeout");
    super::settings_continuity_tests::wheel_to(cx, pg.w, "row config-bash_timeout");
    click(cx, pg.w, "help bash_timeout");
    let reason = format!("reason bash_timeout = {gate}: change it there with /settings, or forward its dash");
    whole_in_view(cx, &pg, &reason);
    let kept = pg.view.read_with(cx, |v, _| v.settings.view.borrow().as_ref().and_then(|s| s.inv.gate.as_ref().map(|g| g.len())));
    assert!(
        kept.is_some_and(|n| n <= crate::settings_rows::GATE_MAX),
        "the inventory's gate ≤ {} B: {kept:?}",
        crate::settings_rows::GATE_MAX
    );
}

/// Where a row is off screen at the window's size, nothing sees it, and
/// looking moves nothing; the wheel reaches it and then it takes clicks:
/// its help opens, its choices show. The index's jump puts its head at
/// the top.
#[gpui_kit::test]
fn the_wheel_reaches_what_the_window_does_not_show(cx: &mut TestAppContext) {
    let (pg, _dash) = daemon_page(cx, "reach", json!({"thinking": "high", "bash_timeout": "120"}));
    let w = pg.w;
    let still =
        |cx: &mut TestAppContext| (scrolled(cx, &pg), cx.update_window(w, |_, window, _| window.viewport_size()).expect("the window"));
    let at = still(cx);
    assert!(!drawn(cx, w, "row config-bash_timeout") && !drawn(cx, w, "dropdown thinking"), "off screen: not seen");
    assert_eq!(still(cx), at, "looking scrolled or resized nothing");
    super::settings_continuity_tests::wheel_to(cx, w, "help bash_timeout");
    assert!(scrolled(cx, &pg) > at.0, "the wheel moved the list");
    click(cx, w, "help bash_timeout");
    assert_eq!(pg.view.read_with(cx, |v, _| v.settings_open_row_key()), Some("bash_timeout"), "its help, open");
    super::settings_continuity_tests::wheel_to(cx, w, "dropdown thinking");
    click(cx, w, "dropdown thinking");
    assert!(drawn(cx, w, "option thinking max"), "its choices, seen");
    let pg = page(cx, "reach-index", (1920., 1080.));
    assert!(!drawn(cx, pg.w, "group 3"), "DAEMON CONFIG's head off screen");
    click(cx, pg.w, "settings-index 3");
    // The head's item the list's top, its words under the item's 32 px
    // gap, seen.
    assert_eq!(pg.view.read_with(cx, |v, _| v.settings_top_head()), Some(Section::Config), "its head, the list's top item");
    let head = painted(cx, pg.w, "group 3").expect("its head");
    let top = viewport(cx, &pg).top();
    assert!((head.top() - top - px(32.)).abs() < px(2.), "its words under the gap: {head:?}, the list's top {top:?}");
    assert!(drawn(cx, pg.w, "group 3"), "and seen");
}

// ── what the view state holds (§3.6) ──────────────────────────────────

/// `n` bytes of `c`.
fn bytes(c: char, n: usize) -> String {
    std::iter::repeat_n(c, n).collect()
}

/// The maximal fixture: a 1.9 MiB dash snapshot, 64 providers and 128
/// plugins named in 200 B, every value 4 KB, a 2 KB daemon label, a send
/// or a refusal on every writable row (256 B each), a local config of all
/// 89 keys at 4 KB under a 4,096 B path; the snapshot's path, the
/// daemon's version and profile and the gate's reason 300,000 B each (in
/// the section lines and the gate's sentence); the list walked through
/// every row by the wheel, so every glow is set; then a find that every
/// row matches, so its hits are held.
fn maximal(cx: &mut TestAppContext) -> Page {
    let mut values = serde_json::Map::new();
    for d in crate::settings::ALL.iter() {
        values.insert(d.key.into(), json!(bytes('v', 4096)));
    }
    let (pg, _dash) = daemon_page(cx, "maximal", Value::Object(values));
    // The snapshot's bulk: the plugins' descriptions (help read where it
    // is, never copied into a row).
    let about = bytes('d', 1_900 * 1024 / 128);
    let providers: Vec<crate::dash::Provider> = (0..64)
        .map(|i| crate::dash::Provider {
            name: format!("{i:03}{}", bytes('n', 197)),
            kind: "openai".into(),
            source: "config.toml".into(),
            note: None,
        })
        .collect();
    let plugins: Vec<crate::dash::Plugin> = (0..128)
        .map(|i| crate::dash::Plugin {
            name: format!("{i:03}{}", bytes('n', 197)),
            scope: "user".into(),
            enabled: true,
            description: about.clone(),
            ..Default::default()
        })
        .collect();
    let local: std::collections::HashMap<String, String> =
        crate::settings::ALL.iter().map(|d| (d.key.to_string(), bytes('r', 4096))).collect();
    let path = bytes('/', 4096);
    let huge = |c: char| bytes(c, 300_000);
    changed(cx, &pg, |v| {
        let mut snap = v.dash.config.clone().expect("the daemon's config");
        snap.providers = providers;
        snap.plugins = plugins;
        snap.path = huge('p');
        v.dash.config = Some(snap);
        // The connection's words and the gate's reason, past any line.
        let profile = Some(huge('q'));
        v.model.daemon = Some(crate::model::Daemon { version: huge('9'), profile: profile.clone(), pid: 7 });
        v.dash.serves = Some(Ok(crate::dash::Info { pid: 7, profile }));
        v.dash.local = Some(Err(huge('e')));
        v.app_settings.daemon_label = Some(bytes('l', 2048));
        v.settings.set_reference(Some(crate::settings_rows::Reference::of(&path, Ok(&local))));
        v.settings.more_open = true;
        let keys: Vec<&'static str> = crate::settings::CONFIG_GROUPS.iter().flat_map(|(_, k)| k.iter().copied()).collect();
        for (i, k) in keys.iter().enumerate() {
            let w = if i % 2 == 0 {
                crate::settings_view::Write::sending(&bytes('s', 256))
            } else {
                crate::settings_view::Write::refused(&bytes('x', 256))
            };
            v.settings.write(k, w);
        }
        for k in crate::settings_saved::AppKey::ALL {
            v.settings.write(k.key(), crate::settings_view::Write::refused(&bytes('a', 256)));
        }
    });
    assert!(pg.view.read_with(cx, |v, _| v.config_gate().is_err() && v.shown_config().is_some()), "the gate closed, the config shown");
    // Every row in view once, by the wheel: its glow set.
    let (vp, n) = (viewport(cx, &pg), pg.view.read_with(cx, |v, _| v.settings.view.borrow().as_ref().map_or(0, |s| s.list.item_count())));
    for _ in 0..n {
        if last_in_view(cx, &pg) {
            break;
        }
        wheel(cx, pg.w, vp.center(), f32::from(vp.size.height));
    }
    assert!(last_in_view(cx, &pg), "walked to the end");
    // A find every row matches: its hits held.
    find(cx, pg.w, "e");
    pg
}

/// The view state at its ceiling (§3.6): `retained_view()` within
/// 257,592 B, each element within its figure, and the writes' term as
/// counted.
#[gpui_kit::test]
fn settings_view_state_holds_its_ceiling(cx: &mut TestAppContext) {
    let pg = maximal(cx);
    assert!(size_of::<RowState>() <= 264 && size_of::<Option<crate::settings_view::Write>>() == 24, "the slots");
    pg.view.read_with(cx, |v, _| {
        let b = v.settings.view.borrow();
        let s = b.as_ref().expect("the view");
        let rows: Vec<&RowState> = s.inv.rows.iter().collect();
        let over: Vec<_> = rows.iter().filter(|r| r.shown.len() > 256).map(|r| (r.key, r.shown.len())).collect();
        assert!(over.is_empty(), "every shown ≤ 256 B: {over:?}");
        // The section lines and the gate's sentence, from 300,000 B each.
        let lines: Vec<usize> = s.inv.lines.iter().map(|l| l.len()).collect();
        assert!(lines.iter().all(|&l| l <= crate::settings_rows::LINE_MAX), "every line ≤ 512 B: {lines:?}");
        assert!(lines.iter().filter(|&&l| l > crate::settings_rows::LINE_MAX - 8).count() >= 2, "the long ones cut: {lines:?}");
        let gate = s.inv.gate.as_ref().map(|g| g.len());
        assert!(gate.is_some_and(|g| g <= crate::settings_rows::GATE_MAX && g > 200), "the gate's sentence ≤ 256 B: {gate:?}");
        let hits: usize = (0..rows.len() as u16).map(|r| s.search.hits_of(r).len()).sum();
        assert!(hits > 300 && s.search.query().text() == "e", "the find's hits held: {hits}");
        assert!(rows.iter().all(|r| r.name.as_ref().is_none_or(|n| n.len() <= 64)), "every name ≤ 64 B");
        // The rows whose value glows (a dropdown's button or a field, as
        // today's page) were each seen: their glow is set. A glow is inline
        // in its row, so it moves no figure.
        let glows = |r: &&&RowState| r.section == Section::App || r.section == Section::Config;
        let (seen, all) = (rows.iter().filter(glows).filter(|r| r.glow.seen).count(), rows.iter().filter(glows).count());
        eprintln!("GLOWS {seen} of the {all} app and config rows");
        assert!(seen > 0, "glows set");
        let reference = s.reference.as_ref().expect("the reference");
        assert!(
            crate::settings::ALL.iter().all(|d| reference.get(d.key).is_some_and(|(v, _)| v.len() <= 256)),
            "every reference value ≤ 256 B"
        );
        let writes = s.writes.retained();
        assert_eq!(writes, 38 * 24 + 38 * 256, "the writes: 38 slots (the clock's the 38th) and their 256 B payloads");
        assert_eq!(writes, 10_640);
        let held = s.retained();
        eprintln!(
            "RETAINED-VIEW {held} B (writes {writes}, rows {}, items {}; RowState {} B, Inventory {} B, SettingsView {} B)",
            rows.len(),
            s.results.items.len(),
            size_of::<RowState>(),
            size_of::<crate::settings_rows::Inventory>(),
            size_of::<crate::settings_view::SettingsView>()
        );
        assert!(held <= 257_592, "retained_view() = {held} B");
    });
    assert!(pg.view.read_with(cx, |v, _| v.settings.retained_view()) <= 257_592);
}

/// The same fixture under the counting allocator: dropping the view frees
/// no more than `retained_view()`'s heap part and a list's own (a 369-item
/// `ListState` dropped alone first): a payload no helper visits fails it.
#[gpui_kit::test]
fn retained_view_misses_no_heap_owner(cx: &mut TestAppContext) {
    crate::heap::mine();
    let pg = maximal(cx);
    let list = {
        let at = crate::heap::here();
        let l = gpui_kit::ListState::new(crate::settings_rows::MAX_ITEMS, gpui_kit::ListAlignment::Top, px(120.));
        let made = crate::heap::here() - at;
        drop(l);
        made
    };
    let heap = pg.view.read_with(cx, |v, _| v.settings.view.borrow().as_ref().map(|s| s.retained() - size_of_val(s))).expect("the view");
    let at = crate::heap::here();
    pg.view.update(cx, |v, _| v.settings.drop_view());
    let freed = at - crate::heap::here();
    eprintln!("VIEW-FREED {freed} B; retained heap part {heap} B; a list of {} items {list} B", crate::settings_rows::MAX_ITEMS);
    assert!(freed > 0, "the view freed what it held");
    assert!(freed as usize <= heap + list as usize, "freed {freed} B > {heap} + {list}: an owner retained_view() misses");
}

/// The tab closed: its view state goes (0 B), and an app value typed but
/// not yet saved is still written.
#[gpui_kit::test]
fn settings_tab_close_drops_view_state_and_keeps_unsaved_work(cx: &mut TestAppContext) {
    let pg = page(cx, "tab-close", NARROW);
    find(cx, pg.w, "daemon_label");
    super::settings_continuity_tests::edit(cx, pg.w, "field-daemon-label", "jade");
    assert!(pg.view.read_with(cx, |v, _| v.settings.retained_view()) > 0, "open: its view state");
    pg.view.update(cx, |v, cx| {
        let ix = v.model.tabs.iter().position(|t| t.kind == crate::tabs::Kind::Settings).expect("the Settings tab");
        v.close_tab(ix);
        cx.notify();
    });
    settle(cx, pg.w, 8);
    assert!(!pg.view.read_with(cx, |v, _| v.open_in_a_pane(crate::tabs::Kind::Settings)), "closed");
    assert_eq!(pg.view.read_with(cx, |v, _| v.settings.retained_view()), 0, "its view state gone");
    saved(cx, &pg);
    assert_eq!(crate::theme::load_str(&pg.home.0, "daemon_label").as_deref(), Some("jade"), "the unsaved value, written");
}
