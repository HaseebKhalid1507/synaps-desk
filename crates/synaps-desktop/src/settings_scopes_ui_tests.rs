//! Settings PR 7's own (settings-overhaul PLAN v3.2 §4, "PR 7. Scopes, the
//! tree and the breakpoints"), through the UI: the scope bar's counts and
//! its springing underline (§1.3, §1.11, §3.5), a scope narrowing and
//! typing widening (§1.7), the three breakpoints, the compact head and the
//! narrow crumb menu (§1.2), the tree and its jump (§1.4, §1.9), groups in
//! their best row's order while searching (§1.7), and the budget gates'
//! churn with the scope switches and the crumb menu added (§4, "Budget
//! gates", "From PR 7").

use std::time::Duration;

use gpui_kit::component::input::{Paste, SelectAll};
use gpui_kit::{
    Action, AnyWindowHandle, AppContext as _, Bounds, ClipboardItem, Modifiers, Pixels, PlatformInput, ScrollDelta, ScrollEvent,
    ScrollSource, TestAppContext, TouchPhase, point, px,
};

use super::keys_tests::press;
use super::settings_continuity_tests::{
    NARROW, Page, changed, click, drawn, find, input, mouse, open_settings, page, painted, type_over, wheel_to, window,
};
use super::{motion_level, settle};
use crate::motion::Level;

/// The plan's two windows (§1.2).
const WIDE: (f32, f32) = (1920., 1080.);
const SMALL: (f32, f32) = (1280., 800.);
/// The sticky band's height, and a category head's.
const BAND: f32 = 36.;

// ── reads ─────────────────────────────────────────────────────────────

/// Where `sel` is drawn, or a panic naming it.
fn at(cx: &mut TestAppContext, w: AnyWindowHandle, sel: &str) -> Bounds<Pixels> {
    painted(cx, w, sel).unwrap_or_else(|| panic!("{sel}: drawn"))
}

/// The Settings pane's width, as its draw laid it out (`P`, §1.2), and
/// its left edge in the window: a view is drawn without the right panel,
/// so the pane runs to the window's right edge.
fn pane(cx: &mut TestAppContext, pg: &Page) -> (f32, f32) {
    let p = pg.view.read_with(cx, |v, _| v.view_width[crate::views::pane_slot(crate::tabs::Kind::Settings)]);
    let w = cx.update_window(pg.w, |_, window, _| f32::from(window.viewport_size().width)).expect("the window");
    (p, w - p)
}

/// The list's view, in the window.
pub(super) fn viewport(cx: &mut TestAppContext, pg: &Page) -> Bounds<Pixels> {
    pg.view.read_with(cx, |v, _| v.settings.view.borrow().as_ref().map(|s| s.list.viewport_bounds())).expect("Settings' list")
}

/// The rows the list holds, by name (`app-theme`, `config-bash_timeout`,
/// `reference-process_scopes`, `fact-0`), in its order, drawn or not; and
/// the sections whose heads it holds, in its order.
fn listed(cx: &mut TestAppContext, pg: &Page) -> (Vec<String>, Vec<usize>) {
    pg.view.read_with(cx, |v, _| v.settings_listed())
}

/// The scope chosen: the tab whose underline rests under it.
fn chosen(cx: &mut TestAppContext, w: AnyWindowHandle) -> Vec<&'static str> {
    ["All", "App", "Session", "Daemon"].into_iter().filter(|t| drawn(cx, w, &format!("settings-scope-bar {t}"))).collect()
}

/// A row's scope, by its name: `app`, `session`, `daemon`, `info`.
fn scope_of(row: &str) -> &'static str {
    match row.split('-').next() {
        Some("app") => "app",
        Some("session") => "session",
        Some("config" | "reference") => "daemon",
        _ => "info",
    }
}

/// How far the list is scrolled (px).
pub(super) fn scrolled(cx: &mut TestAppContext, pg: &Page) -> f32 {
    -pg.view.read_with(cx, |v, _| v.settings_scroll_y())
}

/// One frame drawn, `ms` on the motion clock alone first: a spring moves
/// that far and holds.
pub(super) fn hold_at(cx: &mut TestAppContext, pg: &Page, ms: u64) {
    pg.view.read_with(cx, |v, _| v.fx.set_clock(v.fx.clock() + Duration::from_millis(ms)));
    cx.run_until_parked();
    cx.update_window(pg.w, |_, window, cx| window.simulate_next_frame(cx)).expect("the window");
    cx.run_until_parked();
}

/// Frames 16 ms apart on the motion clock until nothing asks for one.
fn rest(cx: &mut TestAppContext, pg: &Page) {
    for _ in 0..200 {
        hold_at(cx, pg, 16);
        if !pg.view.read_with(cx, |v, _| v.fx.pending().0) {
            settle(cx, pg.w, 4);
            return;
        }
    }
    panic!("it never came to rest");
}

/// The list `dy` px further down: one wheel event at `at`, drawn.
pub(super) fn wheel(cx: &mut TestAppContext, w: AnyWindowHandle, at: gpui_kit::Point<Pixels>, dy: f32) {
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

/// `sel` wheeled into view inside `list` (a menu that scrolls), from its
/// top down.
fn reach_in(cx: &mut TestAppContext, w: AnyWindowHandle, list: &str, sel: &str) {
    for _ in 0..40 {
        let (l, s) = (at(cx, w, list), at(cx, w, sel));
        if s.top() >= l.top() && s.bottom() <= l.bottom() {
            return;
        }
        wheel(cx, w, l.center(), 56.);
    }
    panic!("{sel}: never in view in {list}");
}

/// A select-all paste of `text` into the field focused.
fn paste(cx: &mut TestAppContext, w: AnyWindowHandle, text: &str) {
    let act = |cx: &mut TestAppContext, a: Box<dyn Action>| {
        cx.update_window(w, |_, window, cx| window.dispatch_action(a, cx)).expect("the window");
        cx.run_until_parked();
    };
    cx.write_to_clipboard(ClipboardItem::new_string(text.to_string()));
    act(cx, Box::new(SelectAll));
    act(cx, Box::new(Paste));
    settle(cx, w, 4);
}

// ── the scope bar (§1.3, §1.7) ────────────────────────────────────────

/// The scope bar counts each scope's rows: `All 116 · App 16 · Session 11
/// · Daemon 89` (the plan's 14 app rows are before #121's Spinner row and
/// the top bar's Clock row). Each scope's count is the rows the list holds
/// when it is chosen. Searching, each is its match count: the rows found
/// in it.
#[gpui_kit::test]
fn counts_are_16_11_89(cx: &mut TestAppContext) {
    let pg = page(cx, "counts", NARROW);
    let w = pg.w;
    let counts = [("All", 116), ("App", 16), ("Session", 11), ("Daemon", 89)];
    for (tab, n) in counts {
        assert!(drawn(cx, w, &format!("settings-scope-count {tab} = {n}")), "the scope bar: {tab} {n}");
    }
    // The list holds what each count says (More unfolded: every daemon row).
    changed(cx, &pg, |v| v.settings.more_open = true);
    for (tab, n) in counts {
        click(cx, w, &format!("settings-scope {tab}"));
        let (rows, _) = listed(cx, &pg);
        let rows: Vec<&String> = rows.iter().filter(|r| scope_of(r) != "info").collect();
        assert_eq!(rows.len(), n, "{tab}: the rows listed");
        let scope = tab.to_lowercase();
        assert!(tab == "All" || rows.iter().all(|r| scope_of(r) == scope), "{tab}: its own rows alone");
    }
    // Searching: each count is what it found.
    find(cx, w, "bash");
    let (rows, _) = listed(cx, &pg);
    let found = |s: &str| rows.iter().filter(|r| scope_of(r) == s).count();
    let (app, session, daemon) = (found("app"), found("session"), found("daemon"));
    assert!(session >= 2 && daemon >= 4, "bash: its session and daemon rows found: {rows:?}");
    for (tab, n) in [("All", app + session + daemon), ("App", app), ("Session", session), ("Daemon", daemon)] {
        assert!(drawn(cx, w, &format!("settings-scope-count {tab} = {n}")), "bash: {tab} counts {n}, what it found");
    }
}

/// A scope clicked narrows the list to its rows, a query's too; editing
/// the query widens it to All again (Index's rule, §1.7).
#[gpui_kit::test]
fn scope_narrows_and_typing_widens(cx: &mut TestAppContext) {
    let pg = page(cx, "narrows", NARROW);
    let w = pg.w;
    assert_eq!(chosen(cx, w), ["All"], "All, to start");
    click(cx, w, "settings-scope App");
    assert_eq!(chosen(cx, w), ["App"], "App chosen");
    let (rows, groups) = listed(cx, &pg);
    assert!(rows.len() == 16 && rows.iter().all(|r| scope_of(r) == "app"), "App's 16 rows alone: {rows:?}");
    assert_eq!(groups, vec![1], "This app alone");
    // Typing widens.
    find(cx, w, "bash");
    assert_eq!(chosen(cx, w), ["All"], "typing: All again");
    let (rows, _) = listed(cx, &pg);
    assert!(rows.iter().any(|r| scope_of(r) == "session") && rows.iter().any(|r| scope_of(r) == "daemon"), "every scope's: {rows:?}");
    // A scope clicked with the query up narrows it.
    click(cx, w, "settings-scope Session");
    assert_eq!(chosen(cx, w), ["Session"], "Session chosen");
    let (rows, groups) = listed(cx, &pg);
    let mut rows = rows;
    rows.sort();
    assert_eq!(rows, ["session-bash_max_timeout", "session-bash_timeout"], "the query's Session rows alone");
    assert_eq!(groups, vec![2], "This session alone");
    assert_eq!(pg.view.read_with(cx, |v, _| v.settings_query()), "bash", "the query kept");
    // Editing the query widens again.
    click(cx, w, "settings-find");
    type_over(cx, w, "bash_timeout");
    assert_eq!(chosen(cx, w), ["All"], "edited: All again");
    let (rows, _) = listed(cx, &pg);
    assert!(rows.contains(&"config-bash_timeout".to_string()), "the daemon's row back: {rows:?}");
}

// ── the breakpoints (§1.2) ────────────────────────────────────────────

/// A read-only daemon row in view: its control and its meta (the short
/// reason in the effect's slot).
fn reference_row(cx: &mut TestAppContext, pg: &Page) -> (Bounds<Pixels>, Bounds<Pixels>) {
    find(cx, pg.w, "process_scopes");
    (at(cx, pg.w, "reference process_scopes = —"), at(cx, pg.w, "meta process_scopes = TUI only"))
}

/// 1920 × 1080: `P` 1608, wide. The tree 240 wide at the block's left,
/// a 32 px gap, the list at most 1120 (gutter 72 + body 1048), the block
/// centred in the pane (margins of 108); the head's title above the
/// search; a row's meta in its column right of the control.
#[gpui_kit::test]
fn settings_layout_1920(cx: &mut TestAppContext) {
    let pg = page(cx, "layout-1920", WIDE);
    let w = pg.w;
    let (p, left) = pane(cx, &pg);
    assert_eq!(p, 1608., "P: the window less the auto rail");
    wheel_to(cx, w, "row app-theme");
    let row = at(cx, w, "row app-theme");
    assert_eq!(f32::from(row.size.width), 1120., "the list: 1120 px");
    let tree = at(cx, w, "settings-tree");
    assert_eq!((f32::from(tree.left()) - left, f32::from(tree.size.width)), (108., 240.), "the tree: at the block's left, 240 wide");
    assert_eq!(f32::from(row.left() - tree.right()), 32., "a 32 px gap");
    let (l, r) = (f32::from(tree.left()) - left, left + p - f32::from(row.right()));
    assert!((l - r).abs() <= 1., "the block centred: {l} | {r}");
    let help = at(cx, w, "help theme");
    assert_eq!(f32::from(help.left() - row.left()), 72., "the gutter: 72");
    let (title, field) = (at(cx, w, "settings-title"), at(cx, w, "settings-find"));
    assert!(title.bottom() <= field.top(), "the head: the title row above the search");
    assert!(at(cx, w, "settings-scopes").top() >= field.bottom(), "the scope bar under the search");
    let (control, meta) = reference_row(cx, &pg);
    assert!(meta.left() >= control.right() && meta.top() < control.bottom(), "the meta beside the control: {meta:?} {control:?}");
    assert!(f32::from(meta.size.width) <= 140. && meta.right() <= row.right(), "in its 140 px column, in the row");
}

/// 1280 × 800: `P` 968, medium. The tree 200 wide at 24, a 24 px gap,
/// the list the rest; the head compact (title and search on one row, the
/// pane under 760 tall); a row's meta under its control.
#[gpui_kit::test]
fn settings_layout_1280x800(cx: &mut TestAppContext) {
    let pg = page(cx, "layout-1280", SMALL);
    let w = pg.w;
    let (p, left) = pane(cx, &pg);
    assert_eq!(p, 968., "P: the window less the auto rail");
    wheel_to(cx, w, "row app-theme");
    let row = at(cx, w, "row app-theme");
    assert_eq!((f32::from(row.left()) - left, f32::from(row.size.width)), (248., 696.), "the list: after the tree, the rest");
    let tree = at(cx, w, "settings-tree");
    assert_eq!((f32::from(tree.left()) - left, f32::from(tree.size.width)), (24., 200.), "the tree: 200 wide at 24");
    let help = at(cx, w, "help theme");
    assert_eq!(f32::from(help.left() - row.left()), 64., "the gutter: 64");
    let (title, field) = (at(cx, w, "settings-title"), at(cx, w, "settings-find"));
    assert!(title.top() < field.bottom() && field.top() < title.bottom() && title.right() <= field.left(), "compact: one row");
    assert!(at(cx, w, "settings-scopes").top() >= field.bottom(), "the scope bar under it");
    let (control, meta) = reference_row(cx, &pg);
    assert!(meta.top() >= control.bottom(), "the meta under the control: {meta:?} {control:?}");
    assert!((meta.right() - control.right()).abs() <= px(1.), "in the control's column");
}

/// The layout's flight landed: 7 ms at a time on both clocks.
fn land(cx: &mut TestAppContext, pg: &Page) {
    for _ in 0..400 {
        super::wait(cx, pg.w, &pg.view, 7);
        if pg.view.read_with(cx, |v, _| v.panes.flight.is_none()) {
            return;
        }
    }
    panic!("the layout's flight never landed");
}

/// Two split panes at 1280 × 800: Settings' pane is narrow. No tree; its
/// crumb menu at the scope bar's right end says where the list is, opens
/// on the tree's entries, and one picked jumps there and closes it. The
/// gutter is 56, and under 640 px a control has a line of its own.
#[gpui_kit::test]
fn narrow_pane_folds_the_tree_into_a_crumb(cx: &mut TestAppContext) {
    let pg = window(cx, "narrow-split", SMALL);
    let w = pg.w;
    changed(cx, &pg, |v| v.app_settings.split = true);
    press(cx, w, "ctrl-\\");
    land(cx, &pg);
    assert_eq!(pg.view.read_with(cx, |v, _| v.reading_order().len()), 2, "two panes");
    open_settings(cx, &pg);
    let (p, _) = pane(cx, &pg);
    assert!(p < 640., "a narrow pane: {p}");
    assert!(!drawn(cx, w, "settings-tree"), "no tree");
    let (menu, bar) = (at(cx, w, "settings-crumb-menu"), at(cx, w, "settings-scopes"));
    assert!(
        (menu.right() - bar.right()).abs() <= px(1.) && menu.top() < bar.bottom() && bar.top() < menu.bottom(),
        "at the bar's right end: {menu:?} {bar:?}"
    );
    assert!(drawn(cx, w, "settings-crumb-menu-words = Connection"), "where the list is");
    click(cx, w, "settings-crumb-menu");
    assert!(drawn(cx, w, "settings-crumb-list"), "open");
    for e in ["This app › Look", "This session › Limits", "Daemon config › Context & cache", "Connection › Providers"] {
        assert!(drawn(cx, w, &format!("settings-tree {e}")), "{e}: an entry");
    }
    let pick = "settings-tree Daemon config › Context & cache";
    reach_in(cx, w, "settings-crumb-list", pick);
    click(cx, w, pick);
    assert!(!drawn(cx, w, "settings-crumb-list"), "picked: closed");
    let (vp, row) = (viewport(cx, &pg), at(cx, w, "row config-cache_ttl"));
    assert!((row.top() - vp.top() - px(BAND)).abs() < px(1.), "jumped: its first row under the band ({row:?}, {vp:?})");
    assert!(drawn(cx, w, "settings-crumb-menu-words = Daemon › Context & cache"), "the menu says so");
    // Opened again, its button closes it, picking nothing.
    click(cx, w, "settings-crumb-menu");
    assert!(drawn(cx, w, "settings-crumb-list"), "open again");
    click(cx, w, "settings-crumb-menu");
    assert!(!drawn(cx, w, "settings-crumb-list"), "its button again: closed");
    // The row's form: gutter 56; the control on its own line.
    find(cx, w, "motion");
    let (row, help, control) = (at(cx, w, "row app-motion"), at(cx, w, "help motion"), at(cx, w, "choice motion = reduced"));
    assert_eq!(f32::from(help.left() - row.left()), 56., "the gutter: 56");
    assert!(control.top() >= help.bottom(), "under 640 px: the control on a line of its own");
}

// ── the tree (§1.4, §1.9) ─────────────────────────────────────────────

/// A tree entry jumps the list to its category: the category's head at
/// the list's top, its first row just under the band, the tree's bar on
/// the entry. At Reduced, at once; at Full, a glide that lands the same
/// and then asks for nothing. A category only More daemon config holds
/// unfolds it.
#[gpui_kit::test]
fn tree_jump_lands_under_the_band(cx: &mut TestAppContext) {
    let pg = page(cx, "tree-jump", WIDE);
    let w = pg.w;
    let entry = "settings-tree Daemon config › Context & cache";
    assert!(drawn(cx, w, entry), "its entry");
    click(cx, w, entry);
    let vp = viewport(cx, &pg);
    let head = at(cx, w, "cat Context & cache");
    assert!((head.top() - vp.top()).abs() < px(1.) && (f32::from(head.size.height) - BAND).abs() < 1., "its head at the top: {head:?}");
    let row = at(cx, w, "row config-cache_ttl");
    assert!((row.top() - vp.top() - px(BAND)).abs() < px(1.), "its first row under the band: {row:?}");
    assert!(drawn(cx, w, "settings-tree-bar Daemon config › Context & cache"), "the bar on its entry");
    // Scrolled a pixel: the band is its crumb, the row just under it.
    wheel(cx, w, vp.center(), 1.);
    assert_eq!(pg.view.read_with(cx, |v, _| v.settings_crumb_words()).as_deref(), Some("Daemon config › Context & cache"));
    // Full: it glides, then lands the same.
    motion_level(cx, &pg.view, Level::Full);
    settle(cx, w, 4);
    let from = scrolled(cx, &pg);
    click(cx, w, "settings-tree This app › Cards");
    assert!((scrolled(cx, &pg) - from).abs() < 1., "the motion clock still: not moved yet");
    hold_at(cx, &pg, 60);
    let mid = scrolled(cx, &pg);
    assert!(mid < from - 1., "gliding up: {from} → {mid}");
    assert!(drawn(cx, w, "settings-tree-bar"), "the tree's bar on its way, sprung");
    rest(cx, &pg);
    let row = at(cx, w, "row app-notify");
    assert!((row.top() - vp.top() - px(BAND)).abs() < px(1.), "landed: its first row under the band: {row:?}");
    assert!(drawn(cx, w, "settings-tree-bar This app › Cards") && !drawn(cx, w, "settings-tree-bar"), "the bar at rest on Cards");
    assert!(!pg.view.read_with(cx, |v, _| v.fx.pending().0), "at rest: no frame asked for");
    // A category in More daemon config alone: More unfolds for it.
    motion_level(cx, &pg.view, Level::Reduced);
    settle(cx, w, 4);
    click(cx, w, "settings-tree Daemon config › Turn budgets");
    assert!(pg.view.read_with(cx, |v, _| v.settings.more_open), "More unfolded");
    wheel(cx, w, vp.center(), 1.);
    assert_eq!(
        pg.view.read_with(cx, |v, _| v.settings_crumb_words()).as_deref(),
        Some("More daemon config › Turn budgets"),
        "its head at the top"
    );
}

// ── the scope underline (§1.11, §3.5) ─────────────────────────────────

fn underline(cx: &mut TestAppContext, level: Level) {
    let pg = page(cx, &format!("underline-{level:?}"), NARROW);
    let w = pg.w;
    motion_level(cx, &pg.view, level);
    settle(cx, w, 4);
    let (all, app) = (at(cx, w, "settings-scope All"), at(cx, w, "settings-scope App"));
    let rests = |cx: &mut TestAppContext, tab: &str, b: Bounds<Pixels>| {
        let bar = at(cx, w, &format!("settings-scope-bar {tab}"));
        assert!(
            (bar.left() - b.left()).abs() < px(0.5) && (bar.size.width - b.size.width).abs() < px(0.5) && bar.size.height == px(2.),
            "{level:?}: the 2 px bar under {tab}: {bar:?} for {b:?}"
        );
        assert!(!drawn(cx, w, "settings-scope-bar"), "{level:?}: none on its way");
    };
    rests(cx, "All", all);
    // The pointer over the bar first, every hover it left gone out: what
    // asks for a frame after the click is the bar's.
    mouse(cx, w, all.center(), false);
    rest(cx, &pg);
    click(cx, w, "settings-scope App");
    if level == Level::Full {
        let moving = at(cx, w, "settings-scope-bar");
        assert!((moving.left() - all.left()).abs() < px(0.5), "{level:?}: the motion clock still, where it was");
        hold_at(cx, &pg, 50);
        let moving = at(cx, w, "settings-scope-bar");
        assert!(moving.left() > all.left() + px(1.) && moving.left() < app.left() - px(1.), "{level:?}: springing: {moving:?}");
        rest(cx, &pg);
    }
    rests(cx, "App", app);
    assert!(!pg.view.read_with(cx, |v, _| v.fx.pending().0), "{level:?}: at rest, no frame asked for");
}

/// The scope tabs' underline springs to a newly chosen tab at Full (the
/// segmented recipe, `SNAP_RESPONSE`), then rests under it, asking for
/// nothing; at Reduced and Off it is there at once.
#[gpui_kit::test]
fn scope_underline_springs_then_rests(cx: &mut TestAppContext) {
    underline(cx, Level::Full);
    underline(cx, Level::Reduced);
    underline(cx, Level::Off);
}

// ── searching (§1.7) ──────────────────────────────────────────────────

/// While searching, groups go by their best row: a section by its best,
/// and a category in it by its own. No query: the page's order again.
#[gpui_kit::test]
fn groups_follow_their_best_row(cx: &mut TestAppContext) {
    let pg = page(cx, "best-row", NARROW);
    let w = pg.w;
    // "Dash URL" starts its label (This app); "synaps-dash" has it as a
    // word in its label (Connection, first on the page).
    find(cx, w, "dash");
    let (_, groups) = listed(cx, &pg);
    let (app, connection) = (groups.iter().position(|&s| s == 1), groups.iter().position(|&s| s == 0));
    assert!(app.is_some() && connection.is_some() && app < connection, "This app before Connection: {groups:?}");
    // "Daemon idle timeout" has `idle` in its label (Daemon); `events.auto_turn`
    // in its help (Agent, before Daemon on the page).
    find(cx, w, "idle");
    let (rows, _) = listed(cx, &pg);
    let (idle, auto) =
        (rows.iter().position(|r| r == "config-daemon.idle_exit_secs"), rows.iter().position(|r| r == "config-events.auto_turn"));
    assert!(idle.is_some() && auto.is_some() && idle < auto, "Daemon's category before Agent's: {rows:?}");
    find(cx, w, "");
    assert_eq!(listed(cx, &pg).1, (0..7).collect::<Vec<_>>(), "no query: the page's order");
}

// ── the budget gates' churn (§4, "From PR 6", "From PR 7", "From PR 8") ─

/// PR 6's churn, PR 7's and PR 8's: Settings opened and closed 20 times in
/// a narrow pane, each time with queries (a 4 KB paste among them, refused
/// whole), the list scrolled through its groups, a row opened and closed,
/// each scope chosen, the crumb menu opened, picked from and closed, and
/// the filters: the Changed chip on and off, the summary's link,
/// `@changed`, `@waiting`, and `@changed` with words.
/// Every reserved capacity after a round is what it was once the round's
/// first queries had reserved the find's (the containers reserve on first
/// use), and what it was after the first round.
#[gpui_kit::test]
fn settings_churn_holds_no_growth(cx: &mut TestAppContext) {
    let pg = window(cx, "churn", (1000., 900.));
    let w = pg.w;
    let caps = |cx: &mut TestAppContext| pg.view.read_with(cx, |v, _| v.settings.view.borrow().as_ref().map(|s| s.capacities()));
    let mut first = None;
    for round in 0..20 {
        open_settings(cx, &pg);
        assert!(pane(cx, &pg).0 < 880., "round {round}: a narrow pane");
        // Queries, a typo and a 4 KB paste among them.
        for q in ["bash", "thinkng", "keep warm", ""] {
            find(cx, w, q);
        }
        click(cx, w, "settings-find");
        paste(cx, w, &"x".repeat(4096));
        assert_eq!(pg.view.read_with(cx, |v, _| v.settings_query()), "", "round {round}: the 4 KB paste refused whole");
        let reserved = caps(cx).expect("the view, open");
        // Through the groups, a page at a time, and back.
        let vp = viewport(cx, &pg);
        for _ in 0..12 {
            wheel(cx, w, vp.center(), f32::from(vp.size.height));
        }
        wheel(cx, w, vp.center(), -1_000_000.);
        // A row opened and closed.
        find(cx, w, "remember");
        let help = format!("help {}", crate::recall::SETTING);
        click(cx, w, &help);
        click(cx, w, &help);
        find(cx, w, "");
        // Each scope, then All.
        for tab in ["App", "Session", "Daemon", "All"] {
            assert!(drawn(cx, w, &format!("settings-scope {tab}")), "round {round}: the {tab} tab");
            click(cx, w, &format!("settings-scope {tab}"));
        }
        // The crumb menu: open, a pick; open, closed by its button.
        assert!(drawn(cx, w, "settings-crumb-menu"), "round {round}: the narrow pane's crumb menu");
        click(cx, w, "settings-crumb-menu");
        click(cx, w, "settings-tree This session › Limits");
        click(cx, w, "settings-crumb-menu");
        click(cx, w, "settings-crumb-menu");
        // The filters: the chip on and off, the summary's link, and each
        // filter word, alone and with words.
        assert!(drawn(cx, w, "settings-changed-chip"), "round {round}: the Changed chip");
        click(cx, w, "settings-changed-chip");
        assert_eq!(pg.view.read_with(cx, |v, _| v.settings_query()), "@changed", "round {round}: the chip's filter");
        click(cx, w, "settings-changed-chip");
        assert_eq!(pg.view.read_with(cx, |v, _| v.settings_query()), "", "round {round}: and off");
        assert!(drawn(cx, w, "settings-changed-link = 0 changed"), "round {round}: the summary's link");
        click(cx, w, "settings-changed-link = 0 changed");
        for q in ["@waiting", "@changed bash", "@waiting @changed keep warm", "@changed", ""] {
            find(cx, w, q);
        }
        let c = caps(cx).expect("the view, open");
        assert_eq!(c, reserved, "round {round}: every reserved capacity as its queries left it");
        match &first {
            None => first = Some(c),
            Some(f) => assert_eq!(&c, f, "round {round}: every reserved capacity as after the first"),
        }
        pg.view.update(cx, |v, cx| {
            let ix = v.model.tabs.iter().position(|t| t.kind == crate::tabs::Kind::Settings).expect("the Settings tab");
            v.close_tab(ix);
            cx.notify();
        });
        settle(cx, w, 8);
        assert_eq!(pg.view.read_with(cx, |v, _| v.settings.retained_view()), 0, "round {round}: closed, nothing held");
    }
}

// ── Round 2 (Shady #122): the legal minimum, a short last category, the
// crumb menu's dismissal, the closed row's one line ──────────────────────

/// Where the Settings pane is drawn.
pub(super) fn pane_box(cx: &mut TestAppContext, w: AnyWindowHandle) -> Bounds<Pixels> {
    at(cx, w, "settings-pane")
}

/// `b` inside `outer` (to half a pixel), and not empty.
pub(super) fn inside(b: Bounds<Pixels>, outer: Bounds<Pixels>) -> bool {
    let e = px(0.5);
    b.size.width > px(0.)
        && b.size.height > px(0.)
        && b.left() >= outer.left() - e
        && b.right() <= outer.right() + e
        && b.top() >= outer.top() - e
        && b.bottom() <= outer.bottom() + e
}

/// `a` and `b` share no area (to half a pixel).
fn apart(a: Bounds<Pixels>, b: Bounds<Pixels>) -> bool {
    let e = px(0.5);
    a.right() <= b.left() + e || b.right() <= a.left() + e || a.bottom() <= b.top() + e || b.bottom() <= a.top() + e
}

/// Two split panes in a `size` window, Settings in the left one: its
/// neighbour, a session, is right of it (what overflows Settings would
/// overflow into it).
pub(super) fn split_page(cx: &mut TestAppContext, name: &str, size: (f32, f32)) -> Page {
    let pg = window(cx, name, size);
    let w = pg.w;
    changed(cx, &pg, |v| v.app_settings.split = true);
    press(cx, w, "ctrl-\\");
    land(cx, &pg);
    assert_eq!(pg.view.read_with(cx, |v, _| v.reading_order().len()), 2, "two panes");
    press(cx, w, "alt-1");
    settle(cx, w, 8);
    open_settings(cx, &pg);
    let (b, centre) = (pane_box(cx, w), pg.view.read_with(cx, |v, _| v.reading_order()[0]));
    assert_eq!(pg.view.read_with(cx, |v, _| v.panes.focused), centre, "Settings in the left pane");
    assert!(f32::from(b.left()) < size.0 / 2., "the left pane: {b:?}");
    pg
}

/// The split's Settings pane (the left) `target` px wide: the root split's
/// shares set so, the layout landed.
pub(super) fn split_to(cx: &mut TestAppContext, pg: &Page, target: f32) {
    for _ in 0..6 {
        let p = f32::from(pane_box(cx, pg.w).size.width);
        if (p - target).abs() < 0.5 {
            assert_eq!(pane(cx, pg).0, p, "P: the pane drawn");
            return;
        }
        changed(cx, pg, |v| {
            let fit = |n: &mut crate::split::Node| {
                if let crate::split::Node::Split { ratios, .. } = n {
                    let total: f32 = ratios.iter().sum();
                    ratios[0] *= target / p;
                    ratios[1] = total - ratios[0];
                }
            };
            fit(&mut v.panes.tree);
            fit(&mut v.panes.drawn);
        });
        land(cx, pg);
    }
    panic!("the pane never {target} px: {:?}", pane_box(cx, pg.w));
}

/// The window resized to `size`, drawn.
pub(super) fn resize(cx: &mut TestAppContext, pg: &Page, size: (f32, f32)) {
    gpui_kit::VisualTestContext::from_window(pg.w, cx).simulate_resize(gpui_kit::size(px(size.0), px(size.1)));
    settle(cx, pg.w, 8);
    land(cx, pg);
}

/// What a user clicks in the head and the tree or crumb: each inside the
/// pane, none over another. Searching, the result count is in its field.
fn head_fits(cx: &mut TestAppContext, pg: &Page, what: &str) {
    let w = pg.w;
    let pb = pane_box(cx, w);
    let mut boxes: Vec<(String, Bounds<Pixels>)> =
        ["All", "App", "Session", "Daemon"].iter().map(|t| format!("settings-scope {t}")).map(|s| (s.clone(), at(cx, w, &s))).collect();
    boxes.push(("settings-find".into(), at(cx, w, "settings-find")));
    let tree = drawn(cx, w, "settings-tree");
    let nav = if tree { "settings-tree" } else { "settings-crumb-menu" };
    boxes.push((nav.into(), at(cx, w, nav)));
    for (s, b) in &boxes {
        assert!(inside(*b, pb), "{what}: {s} inside the pane: {b:?} in {pb:?}");
    }
    for (i, (s, a)) in boxes.iter().enumerate() {
        for (t, b) in &boxes[i + 1..] {
            assert!(apart(*a, *b), "{what}: {s} and {t} apart: {a:?} {b:?}");
        }
    }
    let q = pg.view.read_with(cx, |v, _| v.settings_query());
    if !q.is_empty() {
        let n = listed(cx, pg).0.len();
        let said = if n == 1 { "1 result".to_string() } else { format!("{n} results") };
        let (count, field) = (at(cx, w, &format!("settings-results = {said}")), at(cx, w, "settings-find"));
        assert!(inside(count, field), "{what}: the result count in its field: {count:?} {field:?}");
        assert!(f32::from(field.size.width - count.size.width) >= 120., "{what}: room to type beside the count: {field:?} {count:?}");
    }
    if !tree {
        let menu = at(cx, w, "settings-crumb-menu");
        assert!(f32::from(menu.size.width) >= 80., "{what}: the crumb menu's button usable: {menu:?}");
    }
}

/// A real split dragged through the plan's breakpoints, from the legal
/// minimum (`PANE_MIN_W`, 320) up: at each, empty and searching, every
/// scope, the find, the tree or the crumb menu inside the pane and none
/// over another; the form each width is (no tree under 880, the tree 200
/// then 240 from 1180, the control on its own line under 640); and a row's
/// control inside its row and the pane. At 320, tall and short (the
/// compact head's threshold, 760): the same.
#[gpui_kit::test]
fn settings_fits_its_pane_through_the_breakpoints(cx: &mut TestAppContext) {
    // Wide enough for an 1180 px Settings pane beside a session's.
    let tall = (2560., 1080.);
    let pg = split_page(cx, "fit-split", tall);
    let w = pg.w;
    assert_eq!(crate::split::PANE_MIN_W, 320., "the legal minimum");
    for target in [320., 639., 640., 879., 880., 1179., 1180.] {
        split_to(cx, &pg, target);
        for q in ["", "bash"] {
            find(cx, w, q);
            head_fits(cx, &pg, &format!("{target}, “{q}”"));
        }
        let tree = painted(cx, w, "settings-tree");
        assert_eq!(tree.is_some(), target >= 880., "{target}: the tree from 880");
        if let Some(t) = tree {
            assert_eq!(f32::from(t.size.width), if target >= 1180. { 240. } else { 200. }, "{target}: the tree's width");
        }
        find(cx, w, "motion");
        let (row, help, control) = (at(cx, w, "row app-motion"), at(cx, w, "help motion"), at(cx, w, "choice motion = reduced"));
        assert_eq!(control.top() >= help.bottom(), target < 640., "{target}: the control on its own line under 640");
        assert!(inside(control, row) && inside(row, pane_box(cx, w)), "{target}: the control in its row, in the pane: {control:?} {row:?}");
    }
    // The compact head's threshold at 320: a pane 760 tall, then 759.
    split_to(cx, &pg, 320.);
    for h in [760., 759.] {
        resize(cx, &pg, (tall.0, h + crate::chrome::TOP));
        split_to(cx, &pg, 320.);
        assert_eq!(pg.view.read_with(cx, |v, _| v.view_height[0]), h, "the pane {h} tall");
        for q in ["", "bash"] {
            find(cx, w, q);
            head_fits(cx, &pg, &format!("320 × {h}, “{q}”"));
        }
        let (field, scopes) = (at(cx, w, "settings-find"), at(cx, w, "settings-scopes"));
        assert!(field.bottom() <= scopes.top(), "320 × {h}: the find over the scope bar");
    }
}

/// At the legal minimum, 320 px: each scope clicked is chosen; the crumb
/// menu opens inside the pane and its pick jumps; a choice, a text field
/// and an open row's wrapping options stay in their row and the pane; a
/// help hit past the one line stays in view. A click in the neighbour
/// beside it is the neighbour's: Settings sees none of it. At the shortest
/// legal pane (a 420 px window), the menu fits the pane and scrolls to its
/// last entry.
#[gpui_kit::test]
fn the_legal_minimum_keeps_every_control_usable(cx: &mut TestAppContext) {
    let pg = split_page(cx, "min-320", WIDE);
    let w = pg.w;
    record_helps(cx, &pg);
    split_to(cx, &pg, 320.);
    let pb = pane_box(cx, w);
    // The block keeps its margins, 24 px a side.
    let bar = at(cx, w, "settings-scopes");
    assert!(bar.left() - pb.left() >= px(23.5) && pb.right() - bar.right() >= px(23.5), "the block's margins: {bar:?} in {pb:?}");
    for tab in ["App", "Session", "Daemon", "All"] {
        let b = at(cx, w, &format!("settings-scope {tab}"));
        assert!(inside(b, pb), "{tab} inside: {b:?}");
        click(cx, w, &format!("settings-scope {tab}"));
        assert_eq!(chosen(cx, w), [tab], "{tab} chosen");
    }
    let menu = at(cx, w, "settings-crumb-menu");
    assert!(inside(menu, pb), "the crumb menu's button inside: {menu:?}");
    click(cx, w, "settings-crumb-menu");
    let list = at(cx, w, "settings-crumb-list");
    assert!(inside(list, pb), "the menu inside the pane: {list:?} in {pb:?}");
    let pick = "settings-tree This session › Limits";
    reach_in(cx, w, "settings-crumb-list", pick);
    assert!(inside(at(cx, w, pick), list), "its entry inside it");
    click(cx, w, pick);
    assert!(!drawn(cx, w, "settings-crumb-list"), "picked: closed");
    assert!(drawn(cx, w, "settings-crumb-menu-words = Session › Limits"), "jumped there");
    // Controls in their rows: a choice, a text field (open, editing), an
    // open row's wrapping options.
    find(cx, w, "motion");
    let row = at(cx, w, "row app-motion");
    for o in ["full", "reduced", "off"] {
        let b = at(cx, w, &format!("choice motion {o}"));
        assert!(inside(b, row) && inside(b, pb), "motion's {o} in its row: {b:?} {row:?}");
    }
    find(cx, w, "dash url");
    click(cx, w, "field-dash-url");
    assert!(pg.view.read_with(cx, |v, _| v.settings.editing.is_some()), "the dash URL being edited");
    let (row, field) = (at(cx, w, "row app-dash"), at(cx, w, "field-dash-url"));
    assert!(inside(field, row) && inside(field, pb), "the field in its row: {field:?} {row:?}");
    press(cx, w, "escape");
    find(cx, w, "text size");
    click(cx, w, "dropdown text-size");
    let row = at(cx, w, "row app-text");
    let steps: Vec<String> = crate::theme::TEXT_STEPS.iter().map(|s| format!("option text-size {s}")).collect();
    for s in &steps {
        let b = at(cx, w, s);
        assert!(inside(b, row) && inside(b, pb), "{s} in its row: {b:?} {row:?}");
    }
    click(cx, w, "help text_size");
    // A help hit past what one line shows: in view.
    find(cx, w, "highlighted");
    hit_in_view(cx, &pg, crate::recall::SETTING, "highlighted");
    // The neighbour's: a click just right of the pane, level with the
    // scope bar and with a row.
    find(cx, w, "");
    click(cx, w, "settings-scope App");
    let (bar, centre) = (at(cx, w, "settings-scopes"), pg.view.read_with(cx, |v, _| v.panes.focused));
    for y in [bar.center().y, pb.center().y] {
        let at = point(pb.right() + px(24.), y);
        mouse(cx, w, at, false);
        input(
            cx,
            w,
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
            w,
            PlatformInput::MouseUp(gpui_kit::MouseUpEvent {
                button: gpui_kit::MouseButton::Left,
                position: at,
                modifiers: Modifiers::default(),
                click_count: 1,
            }),
        );
        settle(cx, w, 8);
    }
    assert_ne!(pg.view.read_with(cx, |v, _| v.panes.focused), centre, "the neighbour focused");
    assert_eq!(chosen(cx, w), ["App"], "Settings' scope untouched");
    assert!(
        pg.view.read_with(cx, |v, _| !v.settings.view.borrow().as_ref().is_some_and(|s| s.menu) && v.settings_opened().is_none()),
        "no menu, no row opened"
    );
    // The shortest legal pane: the menu in it, scrolling to its end.
    press(cx, w, "alt-1");
    resize(cx, &pg, (1920., 420.));
    split_to(cx, &pg, 320.);
    let pb = pane_box(cx, w);
    click(cx, w, "settings-scope All");
    click(cx, w, "settings-crumb-menu");
    let list = at(cx, w, "settings-crumb-list");
    assert!(inside(list, pb), "short: the menu inside the pane: {list:?} in {pb:?}");
    let last = "settings-tree Connection › Plugins";
    reach_in(cx, w, "settings-crumb-list", last);
    assert!(inside(at(cx, w, last), list), "short: its last entry reached, inside it");
}

/// A short last category's head lands where the band goes, its first row
/// under it: App › Advanced (one row), Session › Cache (one row), and a
/// query's last category. At Full a glide that lands and then asks for
/// nothing; at Reduced and Off at once. Cold (the list as it opened), and
/// after the whole list was measured. The tree's bar on its entry. At the
/// end, the wheel down moves nothing past it; from the top again the
/// wheel's end is the list's own (its last row on the view's bottom, the
/// bar's thumb at its end).
#[gpui_kit::test]
fn a_jump_lands_a_short_last_category(cx: &mut TestAppContext) {
    for level in [Level::Full, Level::Reduced, Level::Off] {
        for warm in [false, true] {
            tail_jumps(cx, level, warm);
        }
    }
}

fn tail_jumps(cx: &mut TestAppContext, level: Level, warm: bool) {
    let what = format!("{level:?}{}", if warm { ", measured" } else { ", cold" });
    let pg = page(cx, &format!("tail-{level:?}-{warm}"), WIDE);
    let w = pg.w;
    motion_level(cx, &pg.view, level);
    settle(cx, w, 4);
    let vp = viewport(cx, &pg);
    if warm {
        for _ in 0..80 {
            let was = scrolled(cx, &pg);
            wheel(cx, w, vp.center(), f32::from(vp.size.height));
            if (scrolled(cx, &pg) - was).abs() < 1. {
                break;
            }
        }
        wheel(cx, w, vp.center(), -1_000_000.);
    }
    // A query whose last category holds one row: keep warm's (This
    // session › Cache's one, or More's Context & cache; which is last
    // goes by the groups' best rows, §1.7).
    find(cx, w, "keep warm");
    let (rows, _) = listed(cx, &pg);
    let q_case = match rows.last().map(String::as_str) {
        Some("session-keepwarm") => ("All", "keep warm", "This session › Cache", "cat Cache", "row session-keepwarm"),
        _ => ("All", "keep warm", "Daemon config › Context & cache", "cat Context & cache", "row reference-cache_keepwarm"),
    };
    find(cx, w, "");
    let cases = [
        ("App", "", "This app › Advanced", "cat Advanced", "row app-pickers"),
        ("Session", "", "This session › Cache", "cat Cache", "row session-keepwarm"),
        q_case,
    ];
    for (scope, q, entry, head, first) in cases {
        let what = format!("{what}, {scope} “{q}” › {entry}");
        if !q.is_empty() {
            find(cx, w, q);
        }
        click(cx, w, &format!("settings-scope {scope}"));
        let (rows, _) = listed(cx, &pg);
        assert_eq!(rows.last().map(|r| format!("row {r}")).as_deref(), Some(first), "{what}: the list's last row is the category's one");
        assert!(drawn(cx, w, &format!("settings-tree {entry}")), "{what}: its entry");
        let from = scrolled(cx, &pg);
        click(cx, w, &format!("settings-tree {entry}"));
        let landed = |cx: &mut TestAppContext, how: &str| {
            let (h, r) = (at(cx, w, head), at(cx, w, first));
            assert!(
                (h.top() - vp.top()).abs() < px(1.) && (f32::from(h.size.height) - BAND).abs() < 1.,
                "{what}, {how}: its head at the top: {h:?} in {vp:?}"
            );
            assert!((r.top() - vp.top() - px(BAND)).abs() < px(1.), "{what}, {how}: its row under the band: {r:?}");
            assert!(
                drawn(cx, w, &format!("settings-tree-bar {entry}")) && !drawn(cx, w, "settings-tree-bar"),
                "{what}, {how}: the bar at rest on it"
            );
        };
        if level == Level::Full {
            assert!((scrolled(cx, &pg) - from).abs() < 1., "{what}: the motion clock still, not moved yet");
            hold_at(cx, &pg, 60);
            let mid = scrolled(cx, &pg);
            assert!(mid > from + 1., "{what}: gliding down: {from} → {mid}");
        } else {
            landed(cx, "at once");
        }
        rest(cx, &pg);
        landed(cx, "landed");
        assert!(!pg.view.read_with(cx, |v, _| v.fx.pending().0), "{what}: at rest, no frame asked for");
        // It holds still, frame after frame.
        let was = scrolled(cx, &pg);
        for _ in 0..3 {
            hold_at(cx, &pg, 16);
        }
        assert!((scrolled(cx, &pg) - was).abs() < 0.5, "{what}: it holds still: {was} → {}", scrolled(cx, &pg));
        landed(cx, "frames on");
        // The wheel down: nothing past it.
        wheel(cx, w, vp.center(), 200.);
        landed(cx, "the wheel down");
        // From the top, the wheel's end is the list's own.
        wheel(cx, w, vp.center(), -1_000_000.);
        wheel(cx, w, vp.center(), 1_000_000.);
        let r = at(cx, w, first);
        let (y, max) = pg.view.read_with(cx, |v, _| {
            let b = v.settings.view.borrow();
            let l = &b.as_ref().expect("the list").list;
            (-f32::from(l.scroll_px_offset_for_scrollbar().y), f32::from(l.max_offset_for_scrollbar().y))
        });
        assert!((y - max).abs() < 1., "{what}: the bar's thumb at its end: {y} of {max}");
        // A list shorter than its view doesn't scroll: its last row above
        // the bottom. Else its last row on the bottom.
        let end = if max < 1. { r.bottom() <= vp.bottom() + px(1.) } else { (r.bottom() - vp.bottom()).abs() < px(1.) };
        assert!(end, "{what}: the wheel's end, the list's own ({max} px to scroll): its last row {r:?} in {vp:?}");
        wheel(cx, w, vp.center(), -1_000_000.);
        if !q.is_empty() {
            find(cx, w, "");
        }
    }
}

// ── a landing held through resize and reflow (Shady #122 R2-P2-1) ─────

/// A tail jump's landing, as each frame must show it: `entry`'s head at
/// the list's top, `first` (its one row) under the band, the tree's bar
/// on its entry (no tree: the crumb menu says it).
struct Landing<'a> {
    what: String,
    entry: &'a str,
    head: &'a str,
    first: &'a str,
    key: &'a str,
    crumb: &'a str,
}

/// [`Landing`] as this frame drew it. `rest`: the tree's bar at rest on
/// its entry, not on its way; and the room what the head at the top
/// needs, exactly (the view's bottom less where its row ends, a quarter
/// pixel spare; none when the row fills it): the bar's thumb at its end.
fn on_landing(cx: &mut TestAppContext, pg: &Page, l: &Landing, how: &str, rest: bool) {
    let w = pg.w;
    let vp = viewport(cx, pg);
    let (h, r) = (at(cx, w, l.head), at(cx, w, l.first));
    let what = &l.what;
    assert!((h.top() - vp.top()).abs() < px(1.), "{what}, {how}: its head at the top: {h:?} in {vp:?}");
    assert!((r.top() - vp.top() - px(BAND)).abs() < px(1.), "{what}, {how}: its row under the band: {r:?} in {vp:?}");
    let entry = l.entry;
    if drawn(cx, w, "settings-tree") {
        let (on, moving) = (drawn(cx, w, &format!("settings-tree-bar {entry}")), drawn(cx, w, "settings-tree-bar"));
        let ok = if rest { on && !moving } else { on || moving };
        assert!(ok, "{what}, {how}: the tree's bar on {entry} (on it {on}, on its way {moving})");
    } else {
        let words = format!("settings-crumb-menu-words = {}", l.crumb);
        assert!(drawn(cx, w, &words), "{what}, {how}: no tree, the crumb says {}", l.crumb);
    }
    if rest {
        let (held, need) = (room(cx, pg).0, f32::from(vp.bottom() - r.bottom()));
        let exact = if need > 0. { (held - need - 0.25).abs() < 0.5 } else { held < 0.5 };
        assert!(exact, "{what}, {how}: the room what the head at the top needs: {held} for {need}");
        let (y, max) = bar_at(cx, pg);
        assert!(need <= 0. || (y - max).abs() < 1., "{what}, {how}: the bar's thumb at its end: {y} of {max}");
    }
}

/// `change` made, then frame by frame (7 ms on both clocks) until the
/// window asks for none and the panes' layout landed: the landing on
/// every frame drawn, and at rest after.
fn through(cx: &mut TestAppContext, pg: &Page, l: &Landing, how: &str, change: impl FnOnce(&mut TestAppContext)) {
    change(cx);
    cx.run_until_parked();
    on_landing(cx, pg, l, &format!("{how}, its first frame"), false);
    for k in 1..400 {
        let d = Duration::from_millis(7);
        pg.view.read_with(cx, |v, _| v.fx.set_clock(v.fx.tick() + d));
        cx.executor().advance_clock(d);
        let ran = cx.update_window(pg.w, |_, window, cx| window.simulate_next_frame(cx)).expect("the window");
        cx.run_until_parked();
        on_landing(cx, pg, l, &format!("{how}, frame {k}"), false);
        if ran == 0 && pg.view.read_with(cx, |v, _| v.panes.flight.is_none() && !v.fx.pending().0) {
            on_landing(cx, pg, l, &format!("{how}, at rest"), true);
            return;
        }
    }
    panic!("{}, {how}: it never came to rest", l.what);
}

/// The split's Settings pane `target` px wide ([`split_to`]), each step
/// [`through`].
fn split_through(cx: &mut TestAppContext, pg: &Page, l: &Landing, how: &str, target: f32) {
    for _ in 0..12 {
        let p = f32::from(pane_box(cx, pg.w).size.width);
        if (p - target).abs() < 0.5 {
            return;
        }
        through(cx, pg, l, &format!("{how} ({p} → {target} px)"), |cx| split_step(cx, pg, p, target));
    }
    panic!("{}, {how}: the pane never {target} px: {:?}", l.what, pane_box(cx, pg.w));
}

/// The split's shares set for its Settings pane, `p` px wide now, to be
/// `target` ([`split_to`]); no frame drawn.
fn split_step(cx: &mut TestAppContext, pg: &Page, p: f32, target: f32) {
    pg.view.update(cx, |v, cx| {
        let fit = |n: &mut crate::split::Node| {
            if let crate::split::Node::Split { ratios, .. } = n {
                let total: f32 = ratios.iter().sum();
                ratios[0] *= target / p;
                ratios[1] = total - ratios[0];
            }
        };
        fit(&mut v.panes.tree);
        fit(&mut v.panes.drawn);
        v.views_changed(cx);
    })
}

/// The left button down and up at `sel`'s middle, no frame drawn after.
fn press_on(cx: &mut TestAppContext, w: AnyWindowHandle, sel: &str) {
    let at = at(cx, w, sel).center();
    mouse(cx, w, at, false);
    let ev = gpui_kit::MouseDownEvent {
        button: gpui_kit::MouseButton::Left,
        position: at,
        modifiers: Modifiers::default(),
        click_count: 1,
        first_mouse: false,
    };
    input(cx, w, PlatformInput::MouseDown(ev));
    let ev = gpui_kit::MouseUpEvent { button: gpui_kit::MouseButton::Left, position: at, modifiers: Modifiers::default(), click_count: 1 };
    input(cx, w, PlatformInput::MouseUp(ev));
}

/// The room after the list's end (px), and where it is drawn (`None`:
/// not laid out).
fn room(cx: &mut TestAppContext, pg: &Page) -> (f32, Option<Bounds<Pixels>>) {
    pg.view.read_with(cx, |v, _| {
        let b = v.settings.view.borrow();
        let s = b.as_ref().expect("the list");
        (s.room.get(), s.list.bounds_for_item(s.results.items.len()))
    })
}

/// The bar's offset and its end (px).
fn bar_at(cx: &mut TestAppContext, pg: &Page) -> (f32, f32) {
    pg.view.read_with(cx, |v, _| {
        let b = v.settings.view.borrow();
        let l = &b.as_ref().expect("the list").list;
        (-f32::from(l.scroll_px_offset_for_scrollbar().y), f32::from(l.max_offset_for_scrollbar().y))
    })
}

/// The list's own end: its last row on the view's bottom (a list shorter
/// than its view: above it), the bar's thumb at its end, the room none,
/// nothing asked for.
fn at_own_end(cx: &mut TestAppContext, pg: &Page, l: &Landing, how: &str) {
    let what = &l.what;
    let (vp, r) = (viewport(cx, pg), at(cx, pg.w, l.first));
    let (y, max) = bar_at(cx, pg);
    assert!((y - max).abs() < 1., "{what}, {how}: the bar's thumb at its end: {y} of {max}");
    let end = if max < 1. { r.bottom() <= vp.bottom() + px(1.) } else { (r.bottom() - vp.bottom()).abs() < px(1.) };
    assert!(end, "{what}, {how}: the list's own end ({max} px to scroll): its last row {r:?} in {vp:?}");
    assert!(room(cx, pg).0 < 0.5, "{what}, {how}: no room after it: {:?}", room(cx, pg));
    assert!(!pg.view.read_with(cx, |v, _| v.fx.pending().0), "{what}, {how}: nothing asked for");
}

/// The bar's thumb taken at its middle and let go `dy` px lower (the
/// pointer over the list first, so the bar shows).
#[cfg(unix)]
fn drag_bar(cx: &mut TestAppContext, pg: &Page, dy: f32) {
    let w = pg.w;
    let mid = viewport(cx, pg).center();
    mouse(cx, w, mid, false);
    pg.view.update(cx, |v, cx| v.settings_redraw(cx));
    settle(cx, w, 8);
    let [x, y, tw, th] = pg.view.read_with(cx, |v, _| v.bars.settings.thumbs().last().and_then(|t| t.2)).expect("a thumb painted");
    let from = point(px(x + tw / 2.), px(y + th / 2.));
    mouse(cx, w, from, false);
    let ev = gpui_kit::MouseDownEvent {
        button: gpui_kit::MouseButton::Left,
        position: from,
        modifiers: Modifiers::default(),
        click_count: 1,
        first_mouse: false,
    };
    input(cx, w, PlatformInput::MouseDown(ev));
    settle(cx, w, 8);
    for k in 1..=4 {
        mouse(cx, w, point(from.x, from.y + px(dy * k as f32 / 4.)), true);
        settle(cx, w, 8);
    }
    let to = point(from.x, from.y + px(dy));
    let ev = gpui_kit::MouseUpEvent { button: gpui_kit::MouseButton::Left, position: to, modifiers: Modifiers::default(), click_count: 1 };
    input(cx, w, PlatformInput::MouseUp(ev));
    settle(cx, w, 8);
}

/// A tail jump's landing held through what changes the list's layout
/// and isn't the user moving it (Shady #122 R2-P2-1): the pane a few px
/// narrower, across the tree's breakpoints (1180, 880) and the control's
/// own line (640) and back, the window taller and shorter (under the
/// compact head's 760), its last row opened and closed. On every frame
/// of each, its head at the top, its row under the band, the tree's bar
/// (or the crumb) on it; at rest, the wheel down moves nothing past it.
/// Then moved off it, by the wheel or by the bar's thumb: the room only
/// shrinks, none once off the view, and the list's own end is back. At
/// Full, Reduced and Off; cold and measured; App › Advanced and Session ›
/// Cache.
#[gpui_kit::test]
fn a_landing_holds_through_resize_and_reflow(cx: &mut TestAppContext) {
    for level in [Level::Full, Level::Reduced, Level::Off] {
        for warm in [false, true] {
            for case in [
                ("App", "This app › Advanced", "cat Advanced", "row app-pickers", crate::model_list::SETTING, "App › Advanced"),
                ("Session", "This session › Cache", "cat Cache", "row session-keepwarm", "keepwarm", "Session › Cache"),
            ] {
                landing_holds(cx, level, warm, case);
            }
        }
    }
}

fn landing_holds(
    cx: &mut TestAppContext,
    level: Level,
    warm: bool,
    (scope, entry, head, first, key, crumb): (&str, &str, &str, &str, &str, &str),
) {
    let what = format!("{level:?}{}, {scope} › {entry}", if warm { ", measured" } else { ", cold" });
    // Wide enough for a 1250 px Settings pane beside a session's.
    let size = (2560., 1080.);
    let pg = split_page(cx, &format!("hold-{level:?}-{warm}-{scope}"), size);
    let w = pg.w;
    for _ in 0..12 {
        let p = f32::from(pane_box(cx, w).size.width);
        if (p - 1250.).abs() < 0.5 {
            break;
        }
        split_step(cx, &pg, p, 1250.);
        land(cx, &pg);
    }
    motion_level(cx, &pg.view, level);
    settle(cx, w, 4);
    // A jump to a category that what follows fills, past the view and
    // its overdraw: no room held, the bar's extent the list's own.
    click(cx, w, "settings-tree This app › Look");
    rest(cx, &pg);
    assert!(room(cx, &pg).0 < 0.5, "{what}: All › This app › Look landed: no room: {:?}", room(cx, &pg));
    click(cx, w, &format!("settings-scope {scope}"));
    let vp = viewport(cx, &pg);
    if warm {
        for _ in 0..80 {
            let was = scrolled(cx, &pg);
            wheel(cx, w, vp.center(), f32::from(vp.size.height));
            if (scrolled(cx, &pg) - was).abs() < 1. {
                break;
            }
        }
        wheel(cx, w, vp.center(), -1_000_000.);
    }
    let l = Landing { what, entry, head, first, key, crumb };
    click(cx, w, &format!("settings-tree {entry}"));
    rest(cx, &pg);
    on_landing(cx, &pg, &l, "landed", true);
    // The pane's width, its height, a row's: none of them the user's
    // move.
    let form = |cx: &mut TestAppContext, tree: Option<f32>, own_line: bool, how: &str| {
        let t = painted(cx, w, "settings-tree").map(|b| f32::from(b.size.width));
        assert_eq!(t, tree, "{}, {how}: the tree's width", l.what);
        // A closed row is one line beside its control, 64–65 px; under 640
        // its control has a line of its own under it.
        let r = at(cx, w, l.first);
        assert_eq!(f32::from(r.size.height) > 66., own_line, "{}, {how}: the control on its own line: {r:?}", l.what);
    };
    form(cx, Some(240.), false, "landed");
    split_through(cx, &pg, &l, "a few px narrower", 1240.);
    form(cx, Some(240.), false, "a few px narrower");
    split_through(cx, &pg, &l, "the tree narrower, under 1180", 1100.);
    form(cx, Some(200.), false, "under 1180");
    split_through(cx, &pg, &l, "no tree, under 880", 800.);
    form(cx, None, false, "under 880");
    split_through(cx, &pg, &l, "the control on its own line, under 640", 600.);
    form(cx, None, true, "under 640");
    split_through(cx, &pg, &l, "back over 640", 700.);
    form(cx, None, false, "back over 640");
    split_through(cx, &pg, &l, "the tree again", 1250.);
    form(cx, Some(240.), false, "the tree again");
    for (how, size) in [
        ("taller", (size.0, 1300.)),
        ("shorter, the compact head", (size.0, 700.)),
        ("back", size),
        ("the window narrower", (size.0 - 16., size.1)),
    ] {
        let was = viewport(cx, &pg).size.height;
        through(cx, &pg, &l, how, |cx| {
            gpui_kit::VisualTestContext::from_window(w, cx).simulate_resize(gpui_kit::size(px(size.0), px(size.1)));
        });
        let (now, h) = (viewport(cx, &pg).size.height, pg.view.read_with(cx, |v, _| v.view_height[0]));
        assert!(now != was || how.contains("narrower"), "{}, {how}: the list's view {was:?} → {now:?}", l.what);
        assert_eq!(h < 760., size.1 < 1000., "{}, {how}: the pane {h} tall: the compact head under 760", l.what);
    }
    let help = format!("help {}", l.key);
    through(cx, &pg, &l, "its row opened", |cx| press_on(cx, w, &help));
    assert!(pg.view.read_with(cx, |v, _| v.settings_opened().is_some()), "{}: opened", l.what);
    through(cx, &pg, &l, "its row closed", |cx| press_on(cx, w, &help));
    assert!(pg.view.read_with(cx, |v, _| v.settings_opened().is_none()), "{}: closed", l.what);
    // Landed, the room exactly what it needs: the wheel down, nothing.
    let vp = viewport(cx, &pg);
    wheel(cx, w, vp.center(), 200.);
    on_landing(cx, &pg, &l, "the wheel down", true);
    // Moved off by the wheel: the room only shrinks, to what of it shows;
    // none off the view; the list's own end back.
    let (held, _) = room(cx, &pg);
    wheel(cx, w, vp.center(), -120.);
    rest(cx, &pg);
    let (left, b) = room(cx, &pg);
    let shown = b.map_or(0., |b| f32::from(vp.bottom() - b.top()).max(0.));
    assert!(
        left <= held + 0.01 && left <= shown + 0.5,
        "{}, the wheel up: the room shrinks to what shows: {held} → {left} ({shown} shown)",
        l.what
    );
    wheel(cx, w, vp.center(), -1_000_000.);
    rest(cx, &pg);
    assert!(room(cx, &pg).0 < 0.5, "{}, off the view: no room: {:?}", l.what, room(cx, &pg));
    wheel(cx, w, vp.center(), 1_000_000.);
    rest(cx, &pg);
    at_own_end(cx, &pg, &l, "the wheel's end");
    // Landed again; moved off by the bar's thumb: the same.
    #[cfg(unix)]
    {
        wheel(cx, w, vp.center(), -1_000_000.);
        click(cx, w, &format!("settings-tree {entry}"));
        rest(cx, &pg);
        on_landing(cx, &pg, &l, "landed again", true);
        let (held, was) = (room(cx, &pg).0, scrolled(cx, &pg));
        drag_bar(cx, &pg, -40.);
        rest(cx, &pg);
        let (left, b) = room(cx, &pg);
        let shown = b.map_or(0., |b| f32::from(vp.bottom() - b.top()).max(0.));
        assert!(scrolled(cx, &pg) < was - 1., "{}, the thumb up: moved up: {was} → {}", l.what, scrolled(cx, &pg));
        assert!(
            left <= held + 0.01 && left <= shown + 0.5,
            "{}, the thumb up: the room shrinks to what shows: {held} → {left} ({shown} shown)",
            l.what
        );
        drag_bar(cx, &pg, -10_000.);
        rest(cx, &pg);
        assert!(room(cx, &pg).0 < 0.5, "{}, the thumb at the top: no room: {:?}", l.what, room(cx, &pg));
        drag_bar(cx, &pg, 10_000.);
        rest(cx, &pg);
        at_own_end(cx, &pg, &l, "the thumb's end");
    }
}

// ── a jump stopped before it lands (Shady #122 R3-P2-1) ───────────────

/// What stops a gliding jump: Shift+click at the foot of the bar's track
/// (straight to its end), the bar's thumb dragged past the track's end,
/// the wheel down, the wheel up. (No key scrolls Settings' list.)
#[derive(Clone, Copy, Debug, PartialEq)]
enum Cut {
    BarEnd,
    ThumbEnd,
    WheelDown,
    WheelUp,
}

impl Cut {
    /// It asks for the list's end.
    fn to_end(self) -> bool {
        matches!(self, Cut::BarEnd | Cut::ThumbEnd)
    }
}

/// When a jump is stopped: before it draws (the wheel down in the frame of
/// its click), after its first step (none of its room on the view), or
/// once some of its room is on the view.
#[derive(Clone, Copy, Debug, PartialEq)]
enum When {
    AtOnce,
    Early,
    Late,
}

/// Where `sel` is drawn, when the list's view shows any of it.
fn seen_at(cx: &mut TestAppContext, pg: &Page, sel: &str) -> Option<Bounds<Pixels>> {
    let vp = viewport(cx, pg);
    let b = painted(cx, pg.w, sel)?;
    (b.bottom() > vp.top() + px(0.5) && b.top() < vp.bottom() - px(0.5)).then_some(b)
}

/// The rows any part of which the list's view shows, by selector, and
/// where each is drawn.
fn rows_seen(cx: &mut TestAppContext, pg: &Page) -> Vec<(String, Bounds<Pixels>)> {
    let (rows, _) = listed(cx, pg);
    rows.into_iter()
        .filter_map(|r| {
            let sel = format!("row {r}");
            seen_at(cx, pg, &sel).map(|b| (sel, b))
        })
        .collect()
}

/// The jump as the list last laid out: gliding, its landing held, the
/// room held (not "ready").
pub(super) fn jump_state(cx: &mut TestAppContext, pg: &Page) -> (bool, bool, bool) {
    pg.view.read_with(cx, |v, _| v.settings.view.borrow().as_ref().expect("the list").jump_state())
}

/// What of the room the list's view shows (px): the view under the list's
/// last row, as much as the room is; none when that row isn't laid out.
/// Held, the room is never measured: its own bounds are never there.
fn room_shown(cx: &mut TestAppContext, pg: &Page) -> f32 {
    pg.view.read_with(cx, |v, _| {
        let b = v.settings.view.borrow();
        let s = b.as_ref().expect("the list");
        let (vp, n) = (s.list.viewport_bounds(), s.results.items.len());
        let shown = s.list.bounds_for_item(n - 1).map_or(0., |last| f32::from(vp.bottom() - last.bottom()).max(0.));
        shown.min(s.room.get())
    })
}

/// One frame drawn, neither clock moved: how many views drew.
fn frame(cx: &mut TestAppContext, pg: &Page) -> usize {
    let ran = cx.update_window(pg.w, |_, window, cx| window.simulate_next_frame(cx)).expect("the window");
    cx.run_until_parked();
    ran
}

/// The left button down at `at`, Shift held or not; no frame drawn.
fn down_at(cx: &mut TestAppContext, w: AnyWindowHandle, at: gpui_kit::Point<Pixels>, shift: bool) {
    let ev = gpui_kit::MouseDownEvent {
        button: gpui_kit::MouseButton::Left,
        position: at,
        modifiers: Modifiers { shift, ..Modifiers::default() },
        click_count: 1,
        first_mouse: false,
    };
    input(cx, w, PlatformInput::MouseDown(ev));
}

/// A Full jump to a tail category (App › Advanced, from App's top) stopped
/// before it lands (Shady #122 R3-P2-1), by each [`Cut`], at each [`When`]
/// (at once: the wheel down alone). The jump ends
/// in the frame that draws the stop: no glide, no landing, the room not
/// held, and no more room than the frame before showed (none, if none):
/// the view's height a jump starts it at is never the list's. On every
/// frame then (the stop's, the button let go, on to rest): rows on the
/// view, the room never more, the rows still (nothing pulls the list on
/// toward the jump's head). Asked for its end, the list is at it, its
/// last row over the room: where it was when room showed, else the list's
/// own end; let go, the bar's thumb at its end. The wheel moves the rows
/// its way, never back. At rest nothing asks for a frame; from the top
/// the wheel's end is the list's own. With the tree and without it (its
/// crumb's menu); cold and measured.
#[gpui_kit::test]
fn a_stopped_jump_leaves_rows_on_the_view(cx: &mut TestAppContext) {
    for tree in [true, false] {
        let pg = if tree { page(cx, "cut-tree", WIDE) } else { split_page(cx, "cut-crumb", SMALL) };
        motion_level(cx, &pg.view, Level::Full);
        settle(cx, pg.w, 4);
        assert_eq!(drawn(cx, pg.w, "settings-tree"), tree, "the tree drawn");
        for warm in [false, true] {
            for cut in [Cut::BarEnd, Cut::ThumbEnd, Cut::WheelDown, Cut::WheelUp] {
                if cut == Cut::ThumbEnd && !cfg!(unix) {
                    continue;
                }
                for when in [When::AtOnce, When::Early, When::Late] {
                    // At once, the wheel down alone: the bar isn't over the
                    // pane yet, and at the list's top the wheel up moves
                    // nothing (nothing stops).
                    if when == When::AtOnce && cut != Cut::WheelDown {
                        continue;
                    }
                    stopped_jump(cx, &pg, tree, warm, cut, when);
                }
            }
        }
    }
}

fn stopped_jump(cx: &mut TestAppContext, pg: &Page, tree: bool, warm: bool, cut: Cut, when: When) {
    let w = pg.w;
    let what = format!("{}, {}, {cut:?}, {when:?}", if tree { "the tree" } else { "the crumb" }, if warm { "measured" } else { "cold" });
    let late = when == When::Late;
    // App's list anew (a scope's list starts unmeasured), from its top.
    click(cx, w, "settings-scope All");
    click(cx, w, "settings-scope App");
    rest(cx, pg);
    let vp = viewport(cx, pg);
    if warm {
        for _ in 0..80 {
            let was = scrolled(cx, pg);
            wheel(cx, w, vp.center(), f32::from(vp.size.height));
            if (scrolled(cx, pg) - was).abs() < 1. {
                break;
            }
        }
        wheel(cx, w, vp.center(), -1_000_000.);
        rest(cx, pg);
    }
    assert!(scrolled(cx, pg) < 0.5 && room(cx, pg).0 < 0.5, "{what}: at the top, no room: {} {:?}", scrolled(cx, pg), room(cx, pg));
    let l = Landing {
        what,
        entry: "This app › Advanced",
        head: "cat Advanced",
        first: "row app-pickers",
        key: crate::model_list::SETTING,
        crumb: "App › Advanced",
    };
    let what = l.what.as_str();
    let entry = format!("settings-tree {}", l.entry);
    if !tree {
        click(cx, w, "settings-crumb-menu");
        reach_in(cx, w, "settings-crumb-list", &entry);
    }
    let (foot, far) = (point(vp.right() - px(6.), vp.bottom() - px(4.)), point(vp.right() - px(6.), vp.bottom() + px(10_000.)));
    let dy = if cut == Cut::WheelUp { -120. } else { 120. };
    let scroll = PlatformInput::Scroll(ScrollEvent {
        position: vp.center(),
        delta: ScrollDelta::Pixels(point(px(0.), px(-dy))),
        modifiers: Modifiers::default(),
        touch_phase: TouchPhase::Moved,
        source: ScrollSource::Pointer,
    });
    let (shown, before, last) = if when == When::AtOnce {
        // What the frame before the click showed; then the click and the
        // wheel in one go: the frame that draws the jump draws its stop.
        let was = (room_shown(cx, pg), rows_seen(cx, pg), painted(cx, w, l.first));
        let on = at(cx, w, &entry).center();
        mouse(cx, w, on, false);
        let press = gpui_kit::MouseDownEvent {
            button: gpui_kit::MouseButton::Left,
            position: on,
            modifiers: Modifiers::default(),
            click_count: 1,
            first_mouse: false,
        };
        let lift =
            gpui_kit::MouseUpEvent { button: gpui_kit::MouseButton::Left, position: on, modifiers: Modifiers::default(), click_count: 1 };
        let over = gpui_kit::MouseMoveEvent { position: vp.center(), pressed_button: None, modifiers: Modifiers::default() };
        cx.update_window(w, |_, window, cx| {
            for ev in [PlatformInput::MouseDown(press), PlatformInput::MouseUp(lift), PlatformInput::MouseMove(over), scroll] {
                window.dispatch_event(ev, cx);
            }
        })
        .expect("the window");
        cx.run_until_parked();
        was
    } else {
        click(cx, w, &entry);
        // On its way: one step (early), or until some of its room shows (late).
        for _ in 0..100 {
            hold_at(cx, pg, 16);
            if scrolled(cx, pg) > 1. && (!late || room_shown(cx, pg) > 24.) {
                break;
            }
        }
        // Where the stop is made, the pointer there first.
        mouse(cx, w, vp.center(), false);
        match cut {
            Cut::BarEnd => mouse(cx, w, foot, false),
            Cut::ThumbEnd => {
                #[cfg(unix)]
                {
                    pg.view.update(cx, |v, cx| v.settings_redraw(cx));
                    frame(cx, pg);
                    let [x, y, tw, th] =
                        pg.view.read_with(cx, |v, _| v.bars.settings.thumbs().last().and_then(|t| t.2)).expect("a thumb painted");
                    let mid = point(px(x + tw / 2.), px(y + th / 2.));
                    mouse(cx, w, mid, false);
                    down_at(cx, w, mid, false);
                }
            }
            Cut::WheelDown | Cut::WheelUp => {}
        }
        frame(cx, pg);
        let was = (room_shown(cx, pg), rows_seen(cx, pg), painted(cx, w, l.first));
        assert_eq!(jump_state(cx, pg), (true, true, true), "{what}: on its way, its landing and room held");
        match cut {
            Cut::BarEnd => down_at(cx, w, foot, true),
            Cut::ThumbEnd => mouse(cx, w, far, true),
            Cut::WheelDown | Cut::WheelUp => input(cx, w, scroll),
        }
        was
    };
    assert!(if late { shown > 24. } else { shown < 0.5 }, "{what}: the room on the view before the stop: {shown}");
    // The frame that draws the stop (the event's own, if it drew one).
    if jump_state(cx, pg).0 {
        frame(cx, pg);
    }
    let mut held = stopped(cx, pg, &l, cut, shown, "the stop's frame");
    let mut seen = rows_seen(cx, pg);
    if cut.to_end() {
        let r = at(cx, w, l.first);
        assert!(
            late || held < 0.5,
            "{what}, the stop's frame: none of the room showed: the list's own end: room {held}, its last row {r:?} in {vp:?}"
        );
        if let Some(r0) = last.filter(|_| late) {
            assert!((r.bottom() - r0.bottom()).abs() < px(1.), "{what}, the stop's frame: where it was: its last row {r0:?} → {r:?}");
        }
    } else {
        let moved: Vec<f32> =
            before.iter().filter_map(|(s, b)| seen.iter().find(|(t, _)| t == s).map(|(_, c)| f32::from(c.top() - b.top()))).collect();
        let ok = |m: &f32| if dy > 0. { (-dy - 1. ..=1.).contains(m) } else { (-1. ..=-dy + 1.).contains(m) };
        assert!(
            !moved.is_empty() && moved.iter().all(ok),
            "{what}, the stop's frame: the rows moved the wheel's way, at most {dy}: {moved:?}"
        );
    }
    if cut.to_end() {
        input(
            cx,
            w,
            PlatformInput::MouseUp(gpui_kit::MouseUpEvent {
                button: gpui_kit::MouseButton::Left,
                position: if cut == Cut::ThumbEnd { far } else { foot },
                modifiers: Modifiers::default(),
                click_count: 1,
            }),
        );
        frame(cx, pg);
        let now = stopped(cx, pg, &l, cut, shown, "let go");
        assert!(now <= held + 0.01, "{what}, let go: the room never more: {held} → {now}");
        let (y, max) = bar_at(cx, pg);
        assert!((y - max).abs() < 1., "{what}, let go: the bar's thumb at its end: {y} of {max}");
        held = now;
        still(what, "let go", &seen, &rows_seen(cx, pg));
        seen = rows_seen(cx, pg);
    }
    for k in 1..400 {
        let d = Duration::from_millis(7);
        pg.view.read_with(cx, |v, _| v.fx.set_clock(v.fx.tick() + d));
        cx.executor().advance_clock(d);
        let ran = frame(cx, pg);
        let how = format!("frame {k}");
        let now = stopped(cx, pg, &l, cut, shown, &how);
        assert!(now <= held + 0.01, "{what}, {how}: the room never more: {held} → {now}");
        still(what, &how, &seen, &rows_seen(cx, pg));
        (held, seen) = (now, rows_seen(cx, pg));
        if ran == 0 && pg.view.read_with(cx, |v, _| v.panes.flight.is_none() && !v.fx.pending().0) {
            if cut.to_end() {
                let (y, max) = bar_at(cx, pg);
                assert!((y - max).abs() < 1., "{what}, at rest: the bar's thumb at its end: {y} of {max}");
            }
            // From the top, the wheel's end is the list's own. Twice: the
            // wheel stops where the list's heights say its end is, and they
            // guess the rows it hasn't laid out (gpui-pre 0.3.12
            // `list.rs:884–888`): a cold list's end, rows guessed short, is
            // a few px on, the last rows laid out at last.
            wheel(cx, w, vp.center(), -1_000_000.);
            rest(cx, pg);
            assert!(room(cx, pg).0 < 0.5, "{what}, the wheel to the top: no room: {:?}", room(cx, pg));
            for _ in 0..2 {
                wheel(cx, w, vp.center(), 1_000_000.);
                rest(cx, pg);
            }
            at_own_end(cx, pg, &l, "from the top, the wheel's end");
            return;
        }
    }
    panic!("{what}: stopped, it never came to rest");
}

/// A stopped jump's list, as this frame drew it ([`stopped_jump`]): rows
/// on the view; no more room than `shown`, what the frame before the stop
/// showed; the jump ended (no glide, no landing, the room not held); asked
/// for its end, at it, its last row over the room. The room (px).
fn stopped(cx: &mut TestAppContext, pg: &Page, l: &Landing, cut: Cut, shown: f32, how: &str) -> f32 {
    let (what, vp) = (&l.what, viewport(cx, pg));
    let held = room(cx, pg).0;
    assert!(
        !rows_seen(cx, pg).is_empty(),
        "{what}, {how}: rows on the view: none (the room {:?}, its last row {:?}, the view {vp:?})",
        room(cx, pg),
        painted(cx, pg.w, l.first)
    );
    assert!(held <= shown + 0.5, "{what}, {how}: no more room than showed before the stop: {held} for {shown}");
    assert_eq!(jump_state(cx, pg), (false, false, false), "{what}, {how}: the jump ended: no glide, no landing, the room not held");
    if cut.to_end() {
        let r = at(cx, pg.w, l.first);
        assert!(
            (r.bottom() - (vp.bottom() - px(held))).abs() < px(1.),
            "{what}, {how}: at the list's end, its last row over the room: {r:?}, the room {held}, in {vp:?}"
        );
    }
    held
}

/// Items changed above a landing (Shady #122 R3's follow-up): More daemon
/// config unfolded, then folded, above Connection › Plugins, as a daemon's
/// inventory changes. Landed (Reduced, Full): the same landing, its item
/// moved with the items: still held, its head where it was, to a pixel,
/// in the frame of the change and every one after; at rest the room what
/// its head at the top needs. On its way (Full): a stop, as
/// [`stopped_jump`]'s: no glide, no landing, the room no more than the
/// frame before showed (none) and not held. On every frame to rest:
/// something of the list on the view, the rows still, the room never
/// more; at rest nothing asks for a frame, and from the top the wheel's
/// end is the list's own. And at once (Full): a jump from a landing whose
/// room shows (made at Reduced, so no glide frame has read the room yet),
/// the items changed in its click's frame: a stop before the jump draws,
/// the room what the view showed of it as the jump started, nothing on
/// the view moved.
#[gpui_kit::test]
fn items_changed_above_a_landing(cx: &mut TestAppContext) {
    for (level, gliding) in [(Level::Reduced, false), (Level::Full, false), (Level::Full, true)] {
        let what = format!("{level:?}{}", if gliding { ", on its way" } else { ", landed" });
        let pg = page(cx, &format!("above-{level:?}-{gliding}"), WIDE);
        let w = pg.w;
        motion_level(cx, &pg.view, level);
        settle(cx, w, 4);
        click(cx, w, "settings-scope All");
        rest(cx, &pg);
        // Plugins' head (its line under the item's 32 px pad), and what the
        // view shows: the rows, and that head.
        let head = format!("group {}", crate::settings_rows::Section::Plugins.ix());
        let marks = |cx: &mut TestAppContext| {
            let mut m = rows_seen(cx, &pg);
            m.extend(seen_at(cx, &pg, &head).map(|b| (head.clone(), b)));
            m
        };
        for unfold in [true, false] {
            let how = if unfold { "More unfolded above it" } else { "More folded above it" };
            let mid = viewport(cx, &pg).center();
            wheel(cx, w, mid, -1_000_000.);
            rest(cx, &pg);
            click(cx, w, "settings-tree Connection › Plugins");
            let shown = if gliding {
                for _ in 0..100 {
                    hold_at(cx, &pg, 16);
                    if scrolled(cx, &pg) > 1. {
                        break;
                    }
                }
                assert_eq!(jump_state(cx, &pg), (true, true, true), "{what}, {how}: on its way");
                room_shown(cx, &pg)
            } else {
                rest(cx, &pg);
                let (h, vp) = (at(cx, w, &head), viewport(cx, &pg));
                assert!((h.top() - vp.top() - px(32.)).abs() < px(1.), "{what}, {how}: landed, its head at the top: {h:?} in {vp:?}");
                let (r, _) = room(cx, &pg);
                assert!(r > 24., "{what}, {how}: Plugins at the top asks for room: {r}");
                r
            };
            let (seen, rows) = (marks(cx), listed(cx, &pg).0.len());
            pg.view.update(cx, |v, cx| {
                v.settings.more_open = unfold;
                v.views_changed(cx);
            });
            cx.run_until_parked();
            frame(cx, &pg);
            let now = listed(cx, &pg).0.len();
            assert!(if unfold { now > rows } else { now < rows }, "{what}, {how}: its rows listed: {rows} → {now}");
            let mut held = room(cx, &pg).0;
            let now = marks(cx);
            assert!(!now.is_empty(), "{what}, {how}: rows on the view: none ({:?})", room(cx, &pg));
            assert!(held <= shown + 0.5, "{what}, {how}: no more room than {shown}: {held}");
            let state = if gliding { (false, false, false) } else { (false, true, true) };
            assert_eq!(jump_state(cx, &pg), state, "{what}, {how}: stopped on its way; landed, still held");
            if !gliding {
                assert!(now.iter().any(|(s, _)| *s == head), "{what}, {how}: its head on the view");
                still(&what, how, &seen, &now);
            }
            let mut seen = now;
            let mut rested = false;
            for f in 1..400 {
                let d = Duration::from_millis(7);
                pg.view.read_with(cx, |v, _| v.fx.set_clock(v.fx.tick() + d));
                cx.executor().advance_clock(d);
                let ran = frame(cx, &pg);
                let at = format!("{how}, frame {f}");
                let (now, room_now) = (marks(cx), room(cx, &pg).0);
                assert!(!now.is_empty(), "{what}, {at}: rows on the view");
                assert!(room_now <= held + 0.01, "{what}, {at}: the room never more: {held} → {room_now}");
                assert_eq!(jump_state(cx, &pg), state, "{what}, {at}: stopped on its way; landed, still held");
                still(&what, &at, &seen, &now);
                (held, seen) = (room_now, now);
                if ran == 0 && pg.view.read_with(cx, |v, _| v.panes.flight.is_none() && !v.fx.pending().0) {
                    rested = true;
                    break;
                }
            }
            assert!(rested, "{what}, {how}: it never came to rest");
            if !gliding {
                let (vp, h) = (viewport(cx, &pg), at(cx, w, &head));
                assert!((h.top() - vp.top() - px(32.)).abs() < px(1.), "{what}, {how}, at rest: its head at the top: {h:?} in {vp:?}");
                let last = pg.view.read_with(cx, |v, _| {
                    let b = v.settings.view.borrow();
                    let s = b.as_ref().expect("the list");
                    s.list.bounds_for_item(s.results.items.len() - 1)
                });
                let need = last.map(|b| f32::from(vp.bottom() - b.bottom())).expect("its last item laid out");
                let ok = if need > 0. { (held - need - 0.25).abs() < 0.5 } else { held < 0.5 };
                assert!(ok, "{what}, {how}, at rest: the room what its head at the top needs: {held} for {need}");
            }
            // From the top, the wheel's end is the list's own: the room
            // none, its top (the list's end) on the view's foot, the bar's
            // thumb at its end ([`stopped_jump`]: twice).
            let vp = viewport(cx, &pg);
            wheel(cx, w, vp.center(), -1_000_000.);
            rest(cx, &pg);
            assert!(room(cx, &pg).0 < 0.5, "{what}, {how}, the wheel to the top: no room: {:?}", room(cx, &pg));
            for _ in 0..2 {
                wheel(cx, w, vp.center(), 1_000_000.);
                rest(cx, &pg);
            }
            let (r, (y, max)) = (room(cx, &pg), bar_at(cx, &pg));
            assert!(
                r.0 < 0.5 && r.1.is_some_and(|b| (b.top() - vp.bottom()).abs() < px(1.)) && (y - max).abs() < 1.,
                "{what}, {how}, the wheel's end: the list's own: the room {r:?} in {vp:?}, the bar {y} of {max}"
            );
            assert!(!pg.view.read_with(cx, |v, _| v.fx.pending().0), "{what}, {how}, the wheel's end: nothing asked for");
        }
    }
    // At once: landed at Reduced, its room on the view; at Full, a jump to
    // Look and More unfolded, in one go (no frame between).
    let what = "Full, at once, from a landing made at Reduced, More unfolded in the click's frame";
    let pg = page(cx, "above-at-once", WIDE);
    let w = pg.w;
    motion_level(cx, &pg.view, Level::Reduced);
    settle(cx, w, 4);
    click(cx, w, "settings-scope All");
    rest(cx, &pg);
    click(cx, w, "settings-tree Connection › Plugins");
    rest(cx, &pg);
    motion_level(cx, &pg.view, Level::Full);
    settle(cx, w, 4);
    let head = format!("group {}", crate::settings_rows::Section::Plugins.ix());
    let marks = |cx: &mut TestAppContext| {
        let mut m = rows_seen(cx, &pg);
        m.extend(seen_at(cx, &pg, &head).map(|b| (head.clone(), b)));
        m
    };
    let shown = room_shown(cx, &pg);
    assert!(shown > 24., "{what}: its room on the view: {shown} ({:?})", room(cx, &pg));
    let on = at(cx, w, "settings-tree This app › Look").center();
    mouse(cx, w, on, false);
    let (seen, rows) = (marks(cx), listed(cx, &pg).0.len());
    let press = gpui_kit::MouseDownEvent {
        button: gpui_kit::MouseButton::Left,
        position: on,
        modifiers: Modifiers::default(),
        click_count: 1,
        first_mouse: false,
    };
    let lift =
        gpui_kit::MouseUpEvent { button: gpui_kit::MouseButton::Left, position: on, modifiers: Modifiers::default(), click_count: 1 };
    cx.update_window(w, |_, window, cx| {
        window.dispatch_event(PlatformInput::MouseDown(press), cx);
        window.dispatch_event(PlatformInput::MouseUp(lift), cx);
        pg.view.update(cx, |v, cx| {
            v.settings.more_open = true;
            v.views_changed(cx);
        });
    })
    .expect("the window");
    cx.run_until_parked();
    if jump_state(cx, &pg).0 {
        frame(cx, &pg);
    }
    assert!(listed(cx, &pg).0.len() > rows, "{what}: More's rows listed");
    assert_eq!(jump_state(cx, &pg), (false, false, false), "{what}: stopped before it drew");
    let mut held = room(cx, &pg).0;
    assert!((held - shown).abs() < 0.5, "{what}: the room what showed of it: {held} for {shown}");
    let mut seen = {
        let now = marks(cx);
        assert!(now.iter().any(|(s, _)| *s == head), "{what}: Plugins' head on the view");
        still(what, "the stop's frame", &seen, &now);
        now
    };
    let mut rested = false;
    for f in 1..400 {
        let d = Duration::from_millis(7);
        pg.view.read_with(cx, |v, _| v.fx.set_clock(v.fx.tick() + d));
        cx.executor().advance_clock(d);
        let ran = frame(cx, &pg);
        let at = format!("frame {f}");
        let (now, room_now) = (marks(cx), room(cx, &pg).0);
        assert!(room_now <= held + 0.01, "{what}, {at}: the room never more: {held} → {room_now}");
        assert_eq!(jump_state(cx, &pg), (false, false, false), "{what}, {at}: no jump");
        still(what, &at, &seen, &now);
        (held, seen) = (room_now, now);
        if ran == 0 && pg.view.read_with(cx, |v, _| v.panes.flight.is_none() && !v.fx.pending().0) {
            rested = true;
            break;
        }
    }
    assert!(rested, "{what}: it never came to rest");
    assert!((held - shown).abs() < 0.5, "{what}, at rest: the room what showed of it: {held} for {shown}");
}

/// What `seen` drew (the frame before) drawn where it was (`now`), to a
/// pixel.
fn still(what: &str, how: &str, seen: &[(String, Bounds<Pixels>)], now: &[(String, Bounds<Pixels>)]) {
    let moved: Vec<(&str, f32)> = seen
        .iter()
        .filter_map(|(s, b)| now.iter().find(|(t, _)| t == s).map(|(_, c)| (s.as_str(), f32::from(c.top() - b.top()))))
        .filter(|(_, m)| m.abs() >= 1.)
        .collect();
    assert!(moved.is_empty(), "{what}, {how}: the rows still: {moved:?}");
}

/// The crumb menu's button, then what closes the menu: a click on the
/// page's blank, in the neighbouring pane (which takes it and its focus),
/// on its button (closed, not opened again by the same click) and Escape.
/// With a field being edited the first Escape closes the menu alone, the
/// draft kept; the next one the field. A click in the menu's blank is the
/// menu's: what is under it takes none. After the pane's cached draw is
/// replayed (the app drew, the pane didn't), a click outside still closes
/// it.
#[gpui_kit::test]
fn the_crumb_menu_dismisses(cx: &mut TestAppContext) {
    let pg = window(cx, "menu-dismiss", SMALL);
    let w = pg.w;
    changed(cx, &pg, |v| v.app_settings.split = true);
    press(cx, w, "ctrl-\\");
    land(cx, &pg);
    open_settings(cx, &pg);
    let menu_open = |cx: &mut TestAppContext| pg.view.read_with(cx, |v, _| v.settings.view.borrow().as_ref().is_some_and(|s| s.menu));
    let open = |cx: &mut TestAppContext| {
        click(cx, w, "settings-crumb-menu");
        assert!(menu_open(cx) && drawn(cx, w, "settings-crumb-list"), "open");
    };
    let shut = |cx: &mut TestAppContext, how: &str| {
        settle(cx, w, 8);
        assert!(!menu_open(cx) && !drawn(cx, w, "settings-crumb-list"), "{how}: closed");
    };
    let pb = pane_box(cx, w);
    let settings_pane = pg.view.read_with(cx, |v, _| v.panes.focused);
    // The page's blank: the title row's right end, outside the menu.
    open(cx);
    let (title, list) = (at(cx, w, "settings-title"), at(cx, w, "settings-crumb-list"));
    let blank = point(pb.right() - px(30.), title.center().y);
    assert!(!list.contains(&blank) && blank.x > title.right(), "a blank point: {blank:?}");
    click_at(cx, w, blank);
    shut(cx, "a click on the page's blank");
    // The neighbour: it takes the click, and the focus.
    open(cx);
    click_at(cx, w, point(pb.left() - px(120.), pb.center().y));
    shut(cx, "a click in the neighbour");
    assert_ne!(pg.view.read_with(cx, |v, _| v.panes.focused), settings_pane, "the neighbour focused");
    press(cx, w, "alt-2");
    settle(cx, w, 8);
    // Its button: closed, and it stays closed.
    open(cx);
    click(cx, w, "settings-crumb-menu");
    shut(cx, "its button");
    hold_at(cx, &pg, 16);
    shut(cx, "its button, a frame on");
    // Escape.
    open(cx);
    press(cx, w, "escape");
    shut(cx, "Escape");
    // A field being edited: the first Escape is the menu's alone.
    find(cx, w, "dash url");
    click(cx, w, "field-dash-url");
    type_over(cx, w, "http://draft.example");
    assert!(pg.view.read_with(cx, |v, _| v.settings.editing.is_some()), "editing");
    open(cx);
    assert!(pg.view.read_with(cx, |v, _| v.settings.editing.is_some()), "editing, the menu open");
    press(cx, w, "escape");
    shut(cx, "Escape over a field");
    let draft = pg.view.read_with(cx, |v, cx| v.field_input(crate::settings_editor::Field::Value).read(cx).value().to_string());
    assert!(pg.view.read_with(cx, |v, _| v.settings.editing.is_some()) && draft == "http://draft.example", "the draft kept: {draft}");
    press(cx, w, "escape");
    assert!(pg.view.read_with(cx, |v, _| v.settings.editing.is_none()), "the next Escape: the field's");
    // The menu's own blank: under it, nothing is clicked.
    find(cx, w, "");
    open(cx);
    let list = at(cx, w, "settings-crumb-list");
    let inner = point(list.left() + px(4.), list.top() + px(2.));
    click_at(cx, w, inner);
    assert!(menu_open(cx), "a click in the menu: it stays open");
    assert!(pg.view.read_with(cx, |v, _| v.settings_opened().is_none() && v.settings.editing.is_none()), "nothing under it clicked");
    // A replay of the pane's cached draw, then a click outside.
    let renders = pg.view.read_with(cx, |v, _| v.fx.pane_renders.get());
    pg.view.update(cx, |_, cx| cx.notify());
    settle(cx, w, 8);
    assert_eq!(pg.view.read_with(cx, |v, _| v.fx.pane_renders.get()), renders, "the app drew; the pane replayed");
    click_at(cx, w, blank);
    shut(cx, "after a replay, a click on the page's blank");
}

/// An IME's preedit of `text` in Settings' field `f` (the value field or
/// the find), through the input handler the platform calls.
fn ime_mark(cx: &mut TestAppContext, pg: &Page, f: crate::settings_editor::Field, text: &str) {
    let i = pg.view.read_with(cx, |v, _| v.field_input(f).clone());
    cx.update_window(pg.w, |_, window, cx| {
        i.update(cx, |s, cx| gpui_kit::EntityInputHandler::replace_and_mark_text_in_range(s, None, text, None, window, cx))
    })
    .expect("the window");
    settle(cx, pg.w, 4);
}

/// The IME's composition in field `f` committed as `text`.
fn ime_commit(cx: &mut TestAppContext, pg: &Page, f: crate::settings_editor::Field, text: &str) {
    let i = pg.view.read_with(cx, |v, _| v.field_input(f).clone());
    cx.update_window(pg.w, |_, window, cx| {
        i.update(cx, |s, cx| gpui_kit::EntityInputHandler::replace_text_in_range(s, None, text, window, cx))
    })
    .expect("the window");
    settle(cx, pg.w, 4);
}

/// Field `f` is composing (marked text).
fn composing(cx: &mut TestAppContext, pg: &Page, f: crate::settings_editor::Field) -> bool {
    let i = pg.view.read_with(cx, |v, _| v.field_input(f).clone());
    cx.update_window(pg.w, |_, window, cx| i.update(cx, |s, cx| gpui_kit::EntityInputHandler::marked_text_range(s, window, cx)))
        .expect("the window")
        .is_some()
}

/// Field `f`'s text.
fn field_text(cx: &mut TestAppContext, pg: &Page, f: crate::settings_editor::Field) -> String {
    pg.view.read_with(cx, |v, cx| v.field_input(f).read(cx).value().to_string())
}

/// A new press of Esc as a key that prefers character input (a platform
/// with an IME up): no binding runs for it (gpui-pre 0.3.12
/// `window.rs:6437`), its key listeners do.
fn esc_as_text(cx: &mut TestAppContext, w: AnyWindowHandle) {
    let keystroke = gpui_kit::Keystroke::parse("escape").expect("a keystroke");
    let down = gpui_kit::KeyDownEvent { keystroke: keystroke.clone(), is_held: false, prefer_character_input: true };
    input(cx, w, PlatformInput::KeyDown(down));
    input(cx, w, PlatformInput::KeyUp(gpui_kit::KeyUpEvent { keystroke }));
    settle(cx, w, 8);
    crate::app::next_press();
}

/// An Esc that comes in while a field composes (an IME's marked text) is
/// the IME's (Shady #122 R2-P2-2). The value field being edited, or the
/// find with a row open, and the crumb menu open over it or not: it closes
/// nothing, cancels nothing, applies nothing, through the kit's `Escape`
/// (which ends the composition) and as a key that prefers character input
/// (no binding runs: the composition is still the IME's). The composition
/// over, a fresh Esc closes the menu alone, the next the field (its draft
/// not saved) or the row.
#[gpui_kit::test]
fn escape_mid_composition_is_the_imes(cx: &mut TestAppContext) {
    use crate::settings_editor::Field;
    let pg = window(cx, "menu-ime", SMALL);
    let w = pg.w;
    changed(cx, &pg, |v| v.app_settings.split = true);
    press(cx, w, "ctrl-\\");
    land(cx, &pg);
    open_settings(cx, &pg);
    let menu_open = |cx: &mut TestAppContext| pg.view.read_with(cx, |v, _| v.settings.view.borrow().as_ref().is_some_and(|s| s.menu));
    let editing = |cx: &mut TestAppContext| pg.view.read_with(cx, |v, _| v.settings.editing.is_some());
    let row_open = |cx: &mut TestAppContext| pg.view.read_with(cx, |v, _| v.settings_opened().is_some());
    let open_menu = |cx: &mut TestAppContext, what: &str| {
        click(cx, w, "settings-crumb-menu");
        assert!(menu_open(cx) && drawn(cx, w, "settings-crumb-list"), "{what}: the menu open");
    };
    for (as_text, menu) in [(false, true), (true, true), (false, false), (true, false)] {
        let how = format!(
            "{}, {}",
            if as_text { "an Esc preferring character input" } else { "an Esc through the kit's binding" },
            if menu { "the menu open" } else { "no menu" }
        );
        let esc = |cx: &mut TestAppContext| if as_text { esc_as_text(cx, w) } else { press(cx, w, "escape") };
        // The value field, being edited, composing.
        let what = format!("the value field, {how}");
        find(cx, w, "dash url");
        click(cx, w, "field-dash-url");
        type_over(cx, w, "http://draft.example");
        ime_mark(cx, &pg, Field::Value, "か");
        if menu {
            open_menu(cx, &what);
        }
        assert!(editing(cx) && composing(cx, &pg, Field::Value), "{what}: the field still composing");
        esc(cx);
        assert_eq!(menu_open(cx), menu, "{what}: the IME's Esc: the menu as it was");
        assert!(editing(cx), "{what}: the IME's Esc: the field still edited");
        assert_eq!(field_text(cx, &pg, Field::Value), "http://draft.exampleか", "{what}: the draft as the IME left it");
        // As text, no binding ran: the composition is the IME's still.
        assert_eq!(composing(cx, &pg, Field::Value), as_text, "{what}: composing after it");
        if as_text {
            ime_commit(cx, &pg, Field::Value, "か");
        }
        if menu {
            press(cx, w, "escape");
            assert!(!menu_open(cx) && editing(cx), "{what}: the composition over, the next Esc: the menu alone");
            assert_eq!(field_text(cx, &pg, Field::Value), "http://draft.exampleか", "{what}: the draft kept");
        }
        press(cx, w, "escape");
        assert!(!editing(cx), "{what}: the next: the field's");
        super::settings_continuity_tests::saved(cx, &pg);
        assert_eq!(crate::theme::load_str(&pg.home.0, "dash_url"), None, "{what}: nothing saved");
        // The find, a row open, composing.
        let what = format!("the find, {how}");
        find(cx, w, "dash");
        click(cx, w, "help dash_url");
        assert!(row_open(cx), "{what}: the row open");
        click(cx, w, "settings-find");
        ime_mark(cx, &pg, Field::Find, " ur");
        assert!(drawn(cx, w, "row app-dash"), "{what}: the row found still");
        if menu {
            open_menu(cx, &what);
        }
        assert!(composing(cx, &pg, Field::Find), "{what}: the find still composing");
        esc(cx);
        assert_eq!(menu_open(cx), menu, "{what}: the IME's Esc: the menu as it was");
        assert!(row_open(cx), "{what}: the IME's Esc: the row still open");
        assert_eq!(field_text(cx, &pg, Field::Find), "dash ur", "{what}: the query as the IME left it");
        assert_eq!(composing(cx, &pg, Field::Find), as_text, "{what}: composing after it");
        if as_text {
            // Committed, the query is edited: the menu closes, as an edit
            // of the query closes it; opened again.
            ime_commit(cx, &pg, Field::Find, " ur");
            assert!(!menu_open(cx) && row_open(cx), "{what}: committed, the query edited: no menu");
            if menu {
                open_menu(cx, &what);
            }
        }
        if menu {
            press(cx, w, "escape");
            assert!(!menu_open(cx) && row_open(cx), "{what}: the composition over, the next Esc: the menu alone");
        }
        press(cx, w, "escape");
        assert!(!row_open(cx), "{what}: the next: the row's");
        assert_eq!(field_text(cx, &pg, Field::Find), "dash ur", "{what}: the query kept");
        find(cx, w, "");
    }
}

/// The find's query edited by a paste, with no key since: All and every
/// scope's rows found (the paste's text, `bash`, is the query).
fn a_paste_widens(cx: &mut TestAppContext, pg: &Page, what: &str) {
    paste(cx, pg.w, "bash");
    assert_eq!(pg.view.read_with(cx, |v, _| v.settings_query()), "bash", "{what}: the paste is the query");
    assert_eq!(chosen(cx, pg.w), ["All"], "{what}: the paste, an edit of the query: All again");
    let (rows, _) = listed(cx, pg);
    assert!(
        rows.iter().any(|r| scope_of(r) == "session") && rows.iter().any(|r| scope_of(r) == "daemon"),
        "{what}: every scope's rows found: {rows:?}"
    );
}

/// An IME's Esc in the value field (through the kit's binding: the
/// composition committed), then, with no key since, a click in the find
/// and a paste there (what its context menu's Paste does): the paste is an
/// edit of the query and widens the list to All. What the IME's Esc keeps
/// is the find's own commit, for that Esc alone (Shady #164 P2-1).
#[gpui_kit::test]
fn an_ime_esc_in_the_value_field_leaves_a_later_paste_an_edit(cx: &mut TestAppContext) {
    use crate::settings_editor::Field;
    let pg = page(cx, "esc-value-paste", NARROW);
    let w = pg.w;
    find(cx, w, "dash url");
    click(cx, w, "settings-scope App");
    assert_eq!(chosen(cx, w), ["App"], "App chosen");
    click(cx, w, "field-dash-url");
    type_over(cx, w, "http://draft.example");
    ime_mark(cx, &pg, Field::Value, "か");
    assert!(composing(cx, &pg, Field::Value), "the value field composing");
    press(cx, w, "escape");
    assert!(!composing(cx, &pg, Field::Value), "the kit's Escape ended the composition");
    assert_eq!(field_text(cx, &pg, Field::Value), "http://draft.exampleか", "committed as the IME left it");
    assert!(pg.view.read_with(cx, |v, _| v.settings.editing.is_some()), "the IME's Esc: the field still edited");
    assert_eq!(chosen(cx, w), ["App"], "the IME's Esc: the scope as it was");
    click(cx, w, "settings-find");
    a_paste_widens(cx, &pg, "after an IME's Esc in the value field");
}

/// A composition in the find that leaves its text as it was (the query
/// marked over itself), ended by an IME's Esc through the kit's binding:
/// no change is reported. A paste after it, with no key since, is an edit
/// of the query: All again (Shady #164 P2-1).
#[gpui_kit::test]
fn a_composition_that_changes_nothing_leaves_a_later_paste_an_edit(cx: &mut TestAppContext) {
    use crate::settings_editor::Field;
    let pg = page(cx, "esc-noop-paste", NARROW);
    let w = pg.w;
    find(cx, w, "dash");
    click(cx, w, "settings-scope App");
    assert_eq!(chosen(cx, w), ["App"], "App chosen");
    click(cx, w, "settings-find");
    cx.update_window(w, |_, window, cx| window.dispatch_action(Box::new(SelectAll), cx)).expect("the window");
    ime_mark(cx, &pg, Field::Find, "dash");
    assert!(composing(cx, &pg, Field::Find), "the find composing");
    assert_eq!(field_text(cx, &pg, Field::Find), "dash", "the query marked over itself");
    press(cx, w, "escape");
    assert!(!composing(cx, &pg, Field::Find), "the kit's Escape ended the composition");
    assert_eq!(field_text(cx, &pg, Field::Find), "dash", "the query as it was");
    assert_eq!(chosen(cx, w), ["App"], "the IME's Esc: the scope as it was");
    a_paste_widens(cx, &pg, "after a composition that changed nothing");
}

/// A help hit that runs on past its sentence's end (the find reads over a
/// full stop and a space: `fromit` finds the Model picker source's “…
/// come from. It can name a command …”): the closed row's line holds all
/// of it, lit, in a wide pane and at the legal minimum, 320 px (Shady #122
/// R2-P3-1). Opened, the whole help, the hit lit whole.
#[gpui_kit::test]
fn a_hit_across_a_sentence_shows_on_the_line(cx: &mut TestAppContext) {
    let key = crate::model_list::SETTING;
    for narrow in [false, true] {
        let pg = if narrow {
            let pg = split_page(cx, "fromit-320", (2560., 1080.));
            split_to(cx, &pg, 320.);
            pg
        } else {
            page(cx, "fromit-wide", WIDE)
        };
        let (w, what) = (pg.w, if narrow { "320 px" } else { "wide" });
        record_helps(cx, &pg);
        find(cx, w, "fromit");
        wheel_to(cx, w, "row app-pickers");
        let (said, shown, _) = help_drawn(cx, &pg, key);
        assert!(said.contains("from. It"), "{what}: the line's text holds the hit: “{said}”");
        hit_in_view(cx, &pg, key, "from. It");
        click(cx, w, &format!("help {key}"));
        let (_, text, runs) = help_drawn(cx, &pg, key);
        assert!(text.starts_with("Where the model picker") && text.ends_with("settings.json."), "{what}: opened, the whole help: {text}");
        assert!(
            runs.iter().any(|r| &text[r.clone()] == "from. It"),
            "{what}: opened, the hit lit whole: {runs:?} in “{text}” (closed: “{shown}”)"
        );
    }
}

/// [`crate::settings_view::closed_help_runs`]: a hit across a sentence's
/// end is on the line and lit whole, from the first sentence and from a
/// later one, ASCII and not (é, Ê are two bytes), the line as long as a
/// wide pane's and down to a few words.
#[test]
fn an_excerpt_holds_a_hit_across_sentences() {
    use crate::settings_find::{HELP, Hit};
    let cases = [
        (crate::settings_rows::APP_ROWS.iter().find(|r| r.1 == crate::model_list::SETTING).expect("the row").2, "from. It"),
        ("One line. Two ends here. Three starts there. Four.", "here. Three"),
        ("Le thé du café. Être là, c'est tout. Fin.", "café. Être"),
        ("Un. Deux est déjà là. Ève vient après. Fin.", "là. Ève"),
    ];
    for (help, word) in cases {
        let start = help.find(word).expect("the hit");
        let hit = Hit { row: 0, field: HELP, start: start as u16, end: (start + word.len()) as u16 };
        for fit in [120, 60, 30, 16] {
            let (text, runs) = crate::settings_view::closed_help_runs(help, &[hit], fit);
            assert!(runs.iter().any(|r| &text[r.clone()] == word), "fit {fit}: “{word}” lit in “{text}”: {runs:?}");
            let at = text.find(word).expect("on the line");
            assert!(text[..at + word.len()].chars().count() < fit, "fit {fit}: “{word}” in the first {fit} characters of “{text}”");
        }
    }
}

/// A click at `at`, drawn.
fn click_at(cx: &mut TestAppContext, w: AnyWindowHandle, at: gpui_kit::Point<Pixels>) {
    mouse(cx, w, at, false);
    let ev = gpui_kit::MouseDownEvent {
        button: gpui_kit::MouseButton::Left,
        position: at,
        modifiers: Modifiers::default(),
        click_count: 1,
        first_mouse: false,
    };
    input(cx, w, PlatformInput::MouseDown(ev));
    let ev = gpui_kit::MouseUpEvent { button: gpui_kit::MouseButton::Left, position: at, modifiers: Modifiers::default(), click_count: 1 };
    input(cx, w, PlatformInput::MouseUp(ev));
    settle(cx, w, 8);
}

/// Each row's help kept as it is drawn from here ([`help_drawn`]).
fn record_helps(cx: &mut TestAppContext, pg: &Page) {
    changed(cx, pg, |v| _ = v.settings.view().helps.replace(Some(Default::default())));
}

/// Row `key`'s help as it was last drawn: the text it was handed (its
/// selector's), what its line shows of that, and that's hit runs.
fn help_drawn(cx: &mut TestAppContext, pg: &Page, key: &str) -> (String, String, Vec<std::ops::Range<usize>>) {
    pg.view
        .read_with(cx, |v, _| v.settings.view.borrow().as_ref().and_then(|s| s.helps.borrow().as_ref()?.get(key).cloned()))
        .unwrap_or_else(|| panic!("{key}'s help drawn"))
}

/// Row `key`'s help hit on `word` drawn on its one line, in view: lit
/// whole in what the line shows, and that, shaped as the window shapes it,
/// no wider than the line (so nothing of it is cut there).
fn hit_in_view(cx: &mut TestAppContext, pg: &Page, key: &str, word: &str) {
    let w = pg.w;
    let (said, shown, runs) = help_drawn(cx, pg, key);
    let line = at(cx, w, &format!("help-text {key} = {said}"));
    assert!(f32::from(line.size.height) <= 20.5, "{key}: one line: {line:?}");
    assert!(runs.iter().any(|r| shown[r.clone()].eq_ignore_ascii_case(word)), "{key}: {word} lit in “{shown}”: {runs:?}");
    let width = cx
        .update_window(w, |_, window, _| {
            let run = gpui_kit::TextRun {
                len: shown.len(),
                font: gpui_kit::font(crate::fonts::SANS),
                color: gpui_kit::black(),
                background_color: None,
                underline: None,
                strikethrough: None,
            };
            f32::from(window.text_system().shape_line(shown.clone().into(), px(13.), &[run], None).width)
        })
        .expect("the window");
    assert!(width <= f32::from(line.size.width) + 0.5, "{key}: “{word}” in view: “{shown}” is {width} px of the line's {line:?}");
}

/// A closed row is its label line and one line of help, at wide and
/// medium widths, short help or long, with a meta or none: 64 px (65 under
/// a row's rule), the plan's 56 set in the type it names (§1.6.1: sans 14
/// on 22, sans 13 on 20, 10 px pads). Its help's line is as wide in every
/// row, and the list guesses that height for a row it hasn't drawn. A
/// list from This app › Look shows its rows at that density. Opened, a row
/// shows its whole help, wrapping, and closes back to its one line.
#[gpui_kit::test]
fn closed_rows_hold_one_line(cx: &mut TestAppContext) {
    for (size, at_least) in [(WIDE, 10), (SMALL, 7)] {
        let pg = page(cx, &format!("one-line-{}", size.0), size);
        let w = pg.w;
        record_helps(cx, &pg);
        let what = format!("{} × {}", size.0, size.1);
        let (mut heights, mut lines) = (Vec::new(), Vec::new());
        for (r, key, long) in [
            ("row app-theme", "theme", false),
            ("row app-recall", crate::recall::SETTING, true),
            ("row app-motion", "motion", false),
            ("row app-spinner", crate::spinner::SETTING, true),
            ("row app-dash", "dash_url", true),
        ] {
            wheel_to(cx, w, r);
            let h = f32::from(at(cx, w, r).size.height);
            assert!(h <= 65.5, "{what}: {r} closed, one line of help ({}): {h} px", if long { "long" } else { "short" });
            heights.push(h);
            lines.push(f32::from(at(cx, w, &format!("help {key}")).size.width));
        }
        let (lo, hi) = heights.iter().fold((f32::MAX, 0f32), |(l, h), &x| (l.min(x), h.max(x)));
        assert!(hi - lo <= 1., "{what}: short help or long, one height (its rule aside): {heights:?}");
        // The help's line as wide in each: the control's column is its
        // width, whatever is in it.
        assert!(lines.iter().all(|&l| (l - lines[0]).abs() < 0.5), "{what}: one line width: {lines:?}");
        // Rows with a meta, beside their control (wide) or under it: a
        // read-only daemon row's reason, a daemon row's (its values not
        // known yet) under its 28 px control. The same height.
        let (control, meta) = reference_row(cx, &pg);
        let h = f32::from(at(cx, w, "row reference-process_scopes").size.height);
        assert!((h - hi).abs() <= 1., "{what}: a row with its reason, one height: {h} ({control:?}, {meta:?})");
        find(cx, w, "cache_ttl");
        let meta = at(cx, w, "meta cache_ttl = values unknown");
        let h = f32::from(at(cx, w, "row config-cache_ttl").size.height);
        assert!((h - hi).abs() <= 1., "{what}: a daemon row, its meta, one height: {h} ({meta:?})");
        find(cx, w, "");
        // A row not drawn yet: the list guesses a closed one's height.
        let guess = pg.view.read_with(cx, |v, _| v.settings.view.borrow().as_ref().map(|s| s.row_guess())).expect("the view");
        assert!((guess - hi).abs() <= 1., "{what}: the guess for an undrawn row, a closed one's: {guess} for {heights:?}");
        // The density: rows wholly in view under This app › Look's head.
        click(cx, w, "settings-tree This app › Look");
        let vp = viewport(cx, &pg);
        let (rows, _) = listed(cx, &pg);
        let whole = rows
            .iter()
            .filter(|r| {
                painted(cx, w, &format!("row {r}"))
                    .is_some_and(|b| b.top() >= vp.top() + px(BAND) - px(1.) && b.bottom() <= vp.bottom() + px(1.))
            })
            .count();
        assert!(whole >= at_least, "{what}: at least {at_least} closed rows in view: {whole}");
        // Opened: all of it, wrapping; closed: one line again.
        let key = crate::recall::SETTING;
        wheel_to(cx, w, "row app-recall");
        let closed = at(cx, w, "row app-recall");
        click(cx, w, &format!("help {key}"));
        let (text, shown, _) = help_drawn(cx, &pg, key);
        assert!(text.len() > 300 && !text.starts_with('…') && shown == text, "{what}: opened, its whole help: {shown}");
        let opened = at(cx, w, "row app-recall");
        assert!(opened.size.height > closed.size.height + px(20.), "{what}: opened, it wraps: {opened:?}");
        assert!(drawn(cx, w, &format!("help-text {key} = {text}")), "{what}: drawn as handed");
        click(cx, w, &format!("help {key}"));
        assert!((at(cx, w, "row app-recall").size.height - closed.size.height).abs() < px(0.5), "{what}: closed again: one line");
    }
    // A daemon row's effect word under its 28 px control (a medium pane):
    // the same two lines.
    let (pg, dash) = super::settings_continuity_tests::daemon_page(cx, "one-line-tagged", serde_json::json!({"cache_ttl": "1h"}));
    changed(cx, &pg, |v| {
        v.model.daemon.as_mut().expect("connected").version = "0.13.0".into();
        v.dash.config = Some(dash.snapshot());
    });
    find(cx, pg.w, "cache_ttl");
    let tag = at(cx, pg.w, "tag cache_ttl = new sessions");
    let (row, pb) = (at(cx, pg.w, "row config-cache_ttl"), pane_box(cx, pg.w));
    assert!(f32::from(pb.size.width) < 1180. && tag.top() > row.top() + px(28.), "medium: the word under the control: {tag:?} {pb:?}");
    assert!(f32::from(row.size.height) <= 65.5, "a daemon row, its effect word under its control: {row:?}");
}

/// A help hit late in a long sentence (past what the line shows): the
/// closed row's one line starts near it, `…` before, a word of what leads
/// to it kept, the hit lit and in view; opened, the whole help.
#[gpui_kit::test]
fn a_late_help_hit_shows_on_the_line(cx: &mut TestAppContext) {
    let pg = page(cx, "late-hit", NARROW);
    let w = pg.w;
    record_helps(cx, &pg);
    let key = crate::recall::SETTING;
    find(cx, w, "highlighted");
    wheel_to(cx, w, "row app-recall");
    let (_, shown, _) = help_drawn(cx, &pg, key);
    assert!(shown.starts_with("… ") && shown.contains("last choice highlighted"), "the line from near the hit: “{shown}”");
    hit_in_view(cx, &pg, key, "highlighted");
    assert!(f32::from(at(cx, w, "row app-recall").size.height) <= 65.5, "closed: one line");
    click(cx, w, &format!("help {key}"));
    let (_, text, runs) = help_drawn(cx, &pg, key);
    assert!(text.starts_with("When an agent asks") && text.len() > 300, "opened: the whole help: {text}");
    assert!(runs.iter().filter(|r| text[(*r).clone()].eq_ignore_ascii_case("highlighted")).count() >= 2, "opened: each hit lit: {runs:?}");
}

// ── an inventory's update around a landing (Shady #122 R4-P3-1) ───────

/// The dash's providers and plugins, as its answer carries them.
fn providers_json(names: &[&str]) -> serde_json::Value {
    names.iter().map(|n| serde_json::json!({"name": n, "kind": "api", "source": "config"})).collect()
}

fn plugins_json(names: &[&str]) -> serde_json::Value {
    names
        .iter()
        .map(|n| serde_json::json!({"name": n, "scope": "user", "description": format!("{n}, a plugin"), "enabled": true}))
        .collect()
}

/// The daemon's inventory changed (a provider added or removed, a plugin
/// kept): the dash answers it, and the snapshot shown is the new one, as
/// a read of it would make it. No frame drawn.
fn inventory_to(cx: &mut TestAppContext, pg: &Page, dash: &super::settings_continuity_tests::Dash, providers: &[&str], plugins: &[&str]) {
    let (p, g) = (providers_json(providers), plugins_json(plugins));
    dash.answer("providers", p.clone());
    dash.answer("plugins", g.clone());
    pg.view.update(cx, |v, cx| {
        let c = v.dash.config.as_mut().expect("a snapshot");
        c.providers = serde_json::from_value(p).expect("providers");
        c.plugins = serde_json::from_value(g).expect("plugins");
        v.views_changed(cx);
    });
    cx.run_until_parked();
}

/// A local daemon's Settings at `size`, its dash serving `providers` and
/// `plugins`, at `level`.
fn inventory_page(
    cx: &mut TestAppContext,
    name: &str,
    level: Level,
    providers: &[&str],
    plugins: &[&str],
) -> (Page, super::settings_continuity_tests::Dash) {
    let pg = page(cx, name, WIDE);
    let dash = super::settings_continuity_tests::Dash::new(serde_json::json!({"cache_ttl": null}));
    dash.answer("providers", providers_json(providers));
    dash.answer("plugins", plugins_json(plugins));
    super::settings_continuity_tests::local(cx, &pg, &dash);
    motion_level(cx, &pg.view, level);
    settle(cx, pg.w, 4);
    click(cx, pg.w, "settings-scope All");
    rest(cx, &pg);
    (pg, dash)
}

/// What a frame shows: each mark's selector and where it is drawn.
type Marks = Vec<(String, Bounds<Pixels>)>;

/// Frame by frame (7 ms on both clocks) to rest: on each, rows on the
/// view, the room never more, the jump's state `state`, the rows still.
/// The room at rest.
fn to_rest(cx: &mut TestAppContext, pg: &Page, what: &str, state: (bool, bool, bool), marks: &dyn Fn(&mut TestAppContext) -> Marks) -> f32 {
    let (mut held, mut seen) = (room(cx, pg).0, marks(cx));
    for f in 1..400 {
        let d = Duration::from_millis(7);
        pg.view.read_with(cx, |v, _| v.fx.set_clock(v.fx.tick() + d));
        cx.executor().advance_clock(d);
        let ran = frame(cx, pg);
        let at = format!("frame {f}");
        let (now, room_now) = (marks(cx), room(cx, pg).0);
        assert!(!now.is_empty(), "{what}, {at}: rows on the view");
        assert!(room_now <= held + 0.01, "{what}, {at}: the room never more: {held} → {room_now}");
        assert_eq!(jump_state(cx, pg), state, "{what}, {at}: the jump's state");
        still(what, &at, &seen, &now);
        (held, seen) = (room_now, now);
        if ran == 0 && pg.view.read_with(cx, |v, _| v.panes.flight.is_none() && !v.fx.pending().0) {
            return held;
        }
    }
    panic!("{what}: it never came to rest");
}

/// From the top, the wheel's end is the list's own (twice down): no room,
/// the room's top on the view's foot, the bar's thumb at its end, nothing
/// asked for.
fn wheel_end_is_the_lists(cx: &mut TestAppContext, pg: &Page, what: &str) {
    let w = pg.w;
    let vp = viewport(cx, pg);
    wheel(cx, w, vp.center(), -1_000_000.);
    rest(cx, pg);
    assert!(room(cx, pg).0 < 0.5, "{what}, the wheel to the top: no room: {:?}", room(cx, pg));
    for _ in 0..2 {
        wheel(cx, w, vp.center(), 1_000_000.);
        rest(cx, pg);
    }
    let (r, (y, max)) = (room(cx, pg), bar_at(cx, pg));
    assert!(
        r.0 < 0.5 && r.1.is_some_and(|b| (b.top() - vp.bottom()).abs() < px(1.)) && (y - max).abs() < 1.,
        "{what}, the wheel's end: the list's own: the room {r:?} in {vp:?}, the bar {y} of {max}"
    );
    assert_eq!(jump_state(cx, pg), (false, false, false), "{what}, the wheel's end: no landing held again");
    assert!(!pg.view.read_with(cx, |v, _| v.fx.pending().0), "{what}, the wheel's end: nothing asked for");
}

/// Providers added and removed above a Plugins landing (Shady #122
/// R4-P3-1): a provider's row is an inventory place, so the rows after it
/// (the plugins') are other items, and one splice of what changed holds
/// Plugins' head, which is still there. The landing re-found by its head:
/// landed (Reduced, Full), the same landing still held, its head where it
/// was to a pixel in the frame of the change and every one after, the
/// room at rest what its head at the top needs; then the window taller
/// and back (still landed), and left by the wheel and (Unix) by the bar's
/// thumb: the room only shrinks, none off the view, the list's own end
/// back, the landing never held again, nothing asked for. On its way
/// (Full), the update stops it, as items changed under a glide do.
#[gpui_kit::test]
fn providers_change_above_a_plugins_landing(cx: &mut TestAppContext) {
    let head = format!("group {}", crate::settings_rows::Section::Plugins.ix());
    for level in [Level::Reduced, Level::Full] {
        for (how, from, to) in
            [("a provider added", &["alpha"][..], &["alpha", "beta"][..]), ("a provider removed", &["alpha", "beta"][..], &["alpha"][..])]
        {
            let what = format!("{level:?}, landed, {how}");
            let (pg, dash) = inventory_page(cx, &format!("prov-{level:?}-{}", from.len()), level, from, &["gamma"]);
            let w = pg.w;
            let marks = |cx: &mut TestAppContext| {
                let mut m = rows_seen(cx, &pg);
                m.extend(seen_at(cx, &pg, &head).map(|b| (head.clone(), b)));
                m
            };
            assert!(listed(cx, &pg).0.iter().any(|r| r.starts_with("fact-")), "{what}: the providers' and plugins' rows");
            click(cx, w, "settings-tree Connection › Plugins");
            rest(cx, &pg);
            let (h, vp) = (at(cx, w, &head), viewport(cx, &pg));
            assert!((h.top() - vp.top() - px(32.)).abs() < px(1.), "{what}: landed, its head at the top: {h:?} in {vp:?}");
            assert_eq!(jump_state(cx, &pg), (false, true, true), "{what}: landed, held");
            let seen = marks(cx);
            inventory_to(cx, &pg, &dash, to, &["gamma"]);
            frame(cx, &pg);
            let now = marks(cx);
            assert!(now.iter().any(|(s, _)| *s == head), "{what}, the change's frame: its head on the view");
            assert_eq!(jump_state(cx, &pg), (false, true, true), "{what}, the change's frame: still landed, held");
            still(&what, "the change's frame", &seen, &now);
            let held = to_rest(cx, &pg, &what, (false, true, true), &marks);
            let (h, vp) = (at(cx, w, &head), viewport(cx, &pg));
            assert!((h.top() - vp.top() - px(32.)).abs() < px(1.), "{what}, at rest: its head at the top: {h:?} in {vp:?}");
            let last = pg.view.read_with(cx, |v, _| {
                let b = v.settings.view.borrow();
                let s = b.as_ref().expect("the list");
                s.list.bounds_for_item(s.results.items.len() - 1)
            });
            let need = last.map(|b| f32::from(vp.bottom() - b.bottom())).expect("its last item laid out");
            let ok = if need > 0. { (held - need - 0.25).abs() < 0.5 } else { held < 0.5 };
            assert!(ok, "{what}, at rest: the room what its head at the top needs: {held} for {need}");
            // The window taller, then back: still landed, its head at the top.
            for (resized, size) in [("taller", (WIDE.0, WIDE.1 + 200.)), ("back", WIDE)] {
                gpui_kit::VisualTestContext::from_window(w, cx).simulate_resize(gpui_kit::size(px(size.0), px(size.1)));
                rest(cx, &pg);
                let (h, vp) = (at(cx, w, &head), viewport(cx, &pg));
                let at_top = (h.top() - vp.top() - px(32.)).abs() < px(1.);
                assert!(at_top, "{what}, the window {resized}: its head at the top: {h:?} in {vp:?}");
                assert_eq!(jump_state(cx, &pg), (false, true, true), "{what}, the window {resized}: still landed");
            }
            // Left by the wheel: the room shrinks to what shows, none off the
            // view; the list's own end back.
            let vp = viewport(cx, &pg);
            let held = room(cx, &pg).0;
            wheel(cx, w, vp.center(), -120.);
            rest(cx, &pg);
            let (left, b) = room(cx, &pg);
            let shown = b.map_or(0., |b| f32::from(vp.bottom() - b.top()).max(0.));
            assert!(left <= held + 0.01 && left <= shown + 0.5, "{what}, the wheel up: the room shrinks: {held} → {left} ({shown} shown)");
            assert_eq!(jump_state(cx, &pg), (false, false, false), "{what}, the wheel up: left, the room let go");
            wheel_end_is_the_lists(cx, &pg, &what);
            // Landed again, left by the bar's thumb.
            #[cfg(unix)]
            {
                wheel(cx, w, vp.center(), -1_000_000.);
                click(cx, w, "settings-tree Connection › Plugins");
                rest(cx, &pg);
                assert_eq!(jump_state(cx, &pg), (false, true, true), "{what}: landed again");
                drag_bar(cx, &pg, -40.);
                rest(cx, &pg);
                assert_eq!(jump_state(cx, &pg), (false, false, false), "{what}, the thumb up: left, the room let go");
                drag_bar(cx, &pg, -10_000.);
                rest(cx, &pg);
                assert!(room(cx, &pg).0 < 0.5, "{what}, the thumb at the top: no room: {:?}", room(cx, &pg));
                wheel_end_is_the_lists(cx, &pg, &format!("{what}, after the thumb"));
            }
        }
    }
    // On its way (Full): the update stops it, the rows where they were.
    let what = "Full, on its way, a provider added";
    let (pg, dash) = inventory_page(cx, "prov-gliding", Level::Full, &["alpha"], &["gamma"]);
    let w = pg.w;
    let marks = |cx: &mut TestAppContext| {
        let mut m = rows_seen(cx, &pg);
        m.extend(seen_at(cx, &pg, &head).map(|b| (head.clone(), b)));
        m
    };
    click(cx, w, "settings-tree Connection › Plugins");
    for _ in 0..100 {
        hold_at(cx, &pg, 16);
        if scrolled(cx, &pg) > 1. {
            break;
        }
    }
    assert_eq!(jump_state(cx, &pg), (true, true, true), "{what}: on its way");
    let (shown, seen) = (room_shown(cx, &pg), marks(cx));
    inventory_to(cx, &pg, &dash, &["alpha", "beta"], &["gamma"]);
    frame(cx, &pg);
    let now = marks(cx);
    assert!(!now.is_empty(), "{what}: rows on the view");
    assert_eq!(jump_state(cx, &pg), (false, false, false), "{what}: stopped, not on to a stale place");
    assert!(room(cx, &pg).0 <= shown + 0.5, "{what}: no more room than showed: {:?} for {shown}", room(cx, &pg));
    still(what, "the stop's frame", &seen, &now);
    to_rest(cx, &pg, what, (false, false, false), &marks);
    wheel_end_is_the_lists(cx, &pg, what);
}

/// A landing whose own head goes (Shady #122 R4-P3-1's untested branch):
/// searching `alpha`, landed on Connection › Providers, its one provider
/// then removed, so the search finds nothing there and the head is gone.
/// The landing ends with it, the room let go: on every frame to rest
/// something on the view, the room never more, no landing held; then from
/// the top the wheel's end is the list's own. At Reduced and Full.
#[gpui_kit::test]
fn a_landing_whose_head_goes_ends(cx: &mut TestAppContext) {
    for level in [Level::Reduced, Level::Full] {
        let what = format!("{level:?}, its head removed");
        let (pg, dash) = inventory_page(cx, &format!("gone-{level:?}"), level, &["alpha-one"], &["gamma"]);
        let w = pg.w;
        find(cx, w, "alpha");
        rest(cx, &pg);
        let head = format!("group {}", crate::settings_rows::Section::Providers.ix());
        click(cx, w, "settings-tree Connection › Providers");
        rest(cx, &pg);
        let (h, vp) = (at(cx, w, &head), viewport(cx, &pg));
        assert!((h.top() - vp.top() - px(32.)).abs() < px(1.), "{what}: landed, its head at the top: {h:?} in {vp:?}");
        assert_eq!(jump_state(cx, &pg), (false, true, true), "{what}: landed, held");
        inventory_to(cx, &pg, &dash, &[], &["gamma"]);
        frame(cx, &pg);
        assert!(painted(cx, w, &head).is_none(), "{what}: its head gone");
        assert_eq!(jump_state(cx, &pg), (false, false, false), "{what}: the landing ended, its room let go");
        let mut held = room(cx, &pg).0;
        for f in 1..400 {
            let d = Duration::from_millis(7);
            pg.view.read_with(cx, |v, _| v.fx.set_clock(v.fx.tick() + d));
            cx.executor().advance_clock(d);
            let ran = frame(cx, &pg);
            let now = room(cx, &pg).0;
            assert!(now <= held + 0.01, "{what}, frame {f}: the room never more: {held} → {now}");
            assert_eq!(jump_state(cx, &pg), (false, false, false), "{what}, frame {f}: no landing held");
            held = now;
            if ran == 0 && pg.view.read_with(cx, |v, _| v.panes.flight.is_none() && !v.fx.pending().0) {
                break;
            }
        }
        find(cx, w, "");
        rest(cx, &pg);
        wheel_end_is_the_lists(cx, &pg, &what);
    }
}
