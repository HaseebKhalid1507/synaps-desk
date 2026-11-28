//! Settings PR 6's tests on its parent, `f801d07` (Shady #118 B5): every
//! test of `settings_rows_ui_tests.rs` whose assertions are about what a
//! user sees, a file, a key or a meter, run against main's page. Each
//! test's body is byte-identical to the PR head's (`pr6-parent-check.py`
//! compares them); only the helpers they call are written again here,
//! over main's page, each marked ADAPTER. The code's own scaffolding
//! (PR 6's meters, counting only) is marked SCAFFOLD where it is.
//!
//! Not here: the tests whose assertions are about PR 6's own structures,
//! with no counterpart on main (the inventory and its caps, the find's
//! results, GPUI's list and its scrollbar, the view state's bytes): see the
//! PR body's "Tests first" list.

use gpui_kit::{
    AnyWindowHandle, AppContext as _, Bounds, Entity, Modifiers, Pixels, PlatformInput, ScrollDelta, ScrollEvent, ScrollSource,
    TestAppContext, TouchPhase, VisualTestContext, point, px,
};
use serde_json::{Value, json};

use super::answer_tests::heard;
use super::settings_continuity_tests::{NARROW, Page, changed, daemon_page, find, input, mouse, page, saved};
use super::{motion_level, settle};
use crate::app::AppView;
use crate::motion::Level;

// ── ADAPTERS: main's page read as the PR's helpers read the list ───────

/// ADAPTER: PR 6's sections, as main's groups (`group {ix}`) order them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Section {
    Connection,
    App,
    Session,
    Config,
    More,
    Providers,
    Plugins,
}

impl Section {
    const ALL: [Section; 7] =
        [Section::Connection, Section::App, Section::Session, Section::Config, Section::More, Section::Providers, Section::Plugins];

    fn ix(self) -> usize {
        self as usize
    }
}

/// ADAPTER: painted in the last frame.
fn painted(cx: &mut TestAppContext, w: AnyWindowHandle, sel: &str) -> Option<Bounds<Pixels>> {
    VisualTestContext::from_window(w, cx).debug_bounds(String::leak(sel.to_string()))
}

fn app_of(cx: &mut TestAppContext, w: AnyWindowHandle) -> Entity<AppView> {
    cx.update_window(w, |root, _, cx| {
        let root = root.downcast::<gpui_kit::base::Root>().unwrap_or_else(|_| panic!("a Base root"));
        let shell = root.read(cx).view().clone().downcast::<crate::beat::Shell>().unwrap_or_else(|_| panic!("the app's shell"));
        shell.read(cx).app()
    })
    .expect("the window")
}

/// ADAPTER: what of main's scrolling page a user sees (its scroll's view;
/// main has no sticky band).
fn in_view(cx: &mut TestAppContext, w: AnyWindowHandle) -> Option<Bounds<Pixels>> {
    let vp = app_of(cx, w).read_with(cx, |v, _| v.settings.scroll.bounds());
    (vp.size.height > px(0.)).then_some(vp)
}

const NOT_THE_LIST: [&str; 10] = ["settings-", "picker", "fav", "star", "pin-mark", "rail-", "right-", "strip-", "top-bar", "attention"];

/// ADAPTER: the PR's `seen`, over main's page: painted, and for what the
/// page's column draws, the part of it in the column's view.
fn seen(cx: &mut TestAppContext, w: AnyWindowHandle, sel: &str) -> Option<Bounds<Pixels>> {
    let b = painted(cx, w, sel)?;
    if NOT_THE_LIST.iter().any(|p| sel.starts_with(p)) {
        return Some(b);
    }
    let Some(view) = in_view(cx, w) else { return Some(b) };
    let part = b.intersect(&view);
    (part.size.height > px(0.) && part.size.width > px(0.)).then_some(part)
}

/// ADAPTER: the PR's `drawn` (seen at the window's size).
fn drawn(cx: &mut TestAppContext, w: AnyWindowHandle, sel: &str) -> bool {
    seen(cx, w, sel).is_some()
}

/// ADAPTER: the PR's `click`: the middle of what is seen.
fn click(cx: &mut TestAppContext, w: AnyWindowHandle, sel: &str) {
    let at = seen(cx, w, sel).unwrap_or_else(|| panic!("{sel}: not on screen")).center();
    button(cx, w, at, true);
    button(cx, w, at, false);
    settle(cx, w, 8);
}

fn button(cx: &mut TestAppContext, w: AnyWindowHandle, at: gpui_kit::Point<Pixels>, down: bool) {
    mouse(cx, w, at, down);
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
}

fn scroll_y(cx: &mut TestAppContext, w: AnyWindowHandle) -> f32 {
    -f32::from(app_of(cx, w).read_with(cx, |v, _| v.settings.scroll.offset().y))
}

fn wheel_by(cx: &mut TestAppContext, w: AnyWindowHandle, at: gpui_kit::Point<Pixels>, dy: f32) {
    wheel(cx, w, at, dy);
}

/// ADAPTER: the PR's `wheel_to`, over main's page (the same walk).
pub(super) fn wheel_to(cx: &mut TestAppContext, w: AnyWindowHandle, sel: &str) {
    let Some(view) = in_view(cx, w) else { panic!("{sel}: no Settings page") };
    let at = view.center();
    let mut from_top = false;
    for _ in 0..200 {
        let view = in_view(cx, w).expect("the page");
        if let Some(b) = painted(cx, w, sel) {
            let dy = f32::from(b.top() - view.top()) - 24.;
            if seen(cx, w, sel).is_some() && dy.abs() < 48. {
                return;
            }
            if dy.abs() >= 1. {
                let was = scroll_y(cx, w);
                wheel_by(cx, w, at, dy);
                if (scroll_y(cx, w) - was).abs() >= 1. {
                    continue;
                }
            }
            if seen(cx, w, sel).is_some() {
                return;
            }
        }
        let was = scroll_y(cx, w);
        wheel_by(cx, w, at, f32::from(view.size.height) * 0.75);
        if (scroll_y(cx, w) - was).abs() < 1. {
            assert!(!from_top, "{sel}: the wheel never reached it");
            from_top = true;
            wheel_by(cx, w, at, -1_000_000.);
        }
    }
    panic!("{sel}: the wheel never reached it");
}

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

/// ADAPTER: how far main's page is scrolled (px).
fn scrolled(cx: &mut TestAppContext, pg: &Page) -> f32 {
    scroll_y(cx, pg.w)
}

/// ADAPTER: main's page's view, in the window.
fn viewport(cx: &mut TestAppContext, pg: &Page) -> Bounds<Pixels> {
    in_view(cx, pg.w).expect("Settings' page")
}

/// ADAPTER: section `s`'s head at the top, by main's index entry.
fn jump(cx: &mut TestAppContext, pg: &Page, s: Section) {
    click(cx, pg.w, &format!("settings-index {}", s.ix()));
}

/// ADAPTER: the crumb drawn: main has none to draw, so none is painted.
fn crumb(cx: &mut TestAppContext, pg: &Page) -> Option<(String, Bounds<Pixels>)> {
    let _ = (cx, pg);
    None
}

/// ADAPTER: what the PR's view answers, read from main's state.
trait Parent {
    fn settings_query(&self) -> String;
    fn settings_open_row_key(&self) -> Option<&'static str>;
    fn settings_top_head(&self) -> Option<Section>;
}

impl Parent for AppView {
    fn settings_query(&self) -> String {
        self.settings.search.borrow().query().text().to_string()
    }
    fn settings_open_row_key(&self) -> Option<&'static str> {
        self.settings.open_help
    }
    /// Main's column: child 0 is the title, then a group a child.
    fn settings_top_head(&self) -> Option<Section> {
        self.settings.scroll.top_item().checked_sub(1).and_then(|ix| Section::ALL.get(ix).copied())
    }
}

/// ADAPTER: the PR's reference setters, over main's `Reference`.
trait ParentUi {
    fn set_reference(&mut self, r: Option<crate::settings::Reference>);
    fn reference_value(&self, key: &str) -> Option<String>;
}

impl ParentUi for crate::settings_view::SettingsUi {
    fn set_reference(&mut self, r: Option<crate::settings::Reference>) {
        self.reference = r;
    }
    fn reference_value(&self, key: &str) -> Option<String> {
        self.reference.as_ref().and_then(|r| r.values.as_ref().ok()).and_then(|m| m.get(key).cloned())
    }
}

/// ADAPTER: as a launch with split panes on, the file saying nothing (on):
/// main's settings hold `split` alone.
fn launched_split(cx: &mut TestAppContext, pg: &Page) {
    changed(cx, pg, |v| v.app_settings.split = true);
    find(cx, pg.w, "split");
    assert!(drawn(cx, pg.w, "row app-split"), "the split panes row");
}

// ── copied from the PR head's settings_rows_ui_tests.rs, byte for byte ──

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

/// The meters: window paints, the app's frames, the beat layer's paints,
/// Settings pane renders and list item builds.
fn meters(cx: &mut TestAppContext, view: &Entity<AppView>) -> [u64; 5] {
    view.read_with(cx, |v, _| {
        let fx = &v.fx;
        [fx.window_paints.get(), fx.frames(), fx.layer_paints.get(), fx.pane_renders.get(), fx.item_builds.get()]
    })
}

fn delta(a: [u64; 5], b: [u64; 5]) -> [u64; 5] {
    std::array::from_fn(|i| b[i] - a[i])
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
fn idle_for(cx: &mut TestAppContext, view: &Entity<AppView>, ms: u64) {
    let step = std::time::Duration::from_millis(100);
    for _ in 0..ms / 100 {
        view.read_with(cx, |v, _| v.fx.set_clock(v.fx.clock() + step));
        cx.executor().advance_clock(step);
        cx.run_until_parked();
    }
}

/// Settings open, its find focused, at `level`: past the caret's rest and
/// every glow, then 70 s across the 60 s dash poll (identical replies).
/// Nothing draws: no window paint, no pane render. A control in the same
/// span: one `notify` on a timer, one window paint.
fn settings_idle(cx: &mut TestAppContext, level: Level) {
    // No running turn anywhere: every demo session at rest, before
    // Settings opens.
    let pg = super::settings_continuity_tests::window(cx, &format!("idle-{level:?}"), NARROW);
    pg.view.update(cx, |v, cx| {
        for s in &mut v.model.sessions {
            (s.busy, s.awaiting_input, s.subagents_running) = (false, 0, 0);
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
    let m0 = meters(cx, &pg.view);
    let sites: Vec<String> = pg.view.read_with(cx, |v, _| v.fx.sites().iter().map(|s| format!("{s:?}")).collect());
    assert!(sites.is_empty(), "{level:?}: nothing on screen beats: {sites:?}");
    idle_for(cx, &pg.view, 70_000);
    let d = delta(m0, meters(cx, &pg.view));
    assert_eq!((d[0], d[3]), (0, 0), "{level:?}: 70 s at rest drew {} window paints, {} pane renders", d[0], d[3]);
    // The control: a timer's notify, inside such a span, is seen.
    pg.view.update(cx, |_, cx| {
        let timer = cx.background_executor().timer(std::time::Duration::from_millis(300));
        cx.spawn(async move |this, cx| {
            timer.await;
            let _ = this.update(cx, |_, cx| cx.notify());
        })
        .detach();
    });
    let m1 = meters(cx, &pg.view);
    idle_for(cx, &pg.view, 1_000);
    assert_eq!(delta(m1, meters(cx, &pg.view))[0], 1, "{level:?}: the control's notify, one window paint");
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
        assert!(!pg.view.read_with(cx, |v, _| v.fx.pending().0), "{level:?}: no frame asked for");
        seen.push((c, scrolled(cx, &pg)));
    }
    assert!(seen.windows(2).all(|w| w[0] == w[1]), "the same at every level: {seen:?}");
}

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
