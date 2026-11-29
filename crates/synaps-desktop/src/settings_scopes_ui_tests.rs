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
fn viewport(cx: &mut TestAppContext, pg: &Page) -> Bounds<Pixels> {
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
fn scrolled(cx: &mut TestAppContext, pg: &Page) -> f32 {
    -pg.view.read_with(cx, |v, _| v.settings_scroll_y())
}

/// One frame drawn, `ms` on the motion clock alone first: a spring moves
/// that far and holds.
fn hold_at(cx: &mut TestAppContext, pg: &Page, ms: u64) {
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

/// The scope bar counts each scope's rows: `All 115 · App 15 · Session 11
/// · Daemon 89` (the plan's 14 app rows are before #121's Spinner row).
/// Each scope's count is the rows the list holds when it is chosen.
/// Searching, each is its match count: the rows found in it.
#[gpui_kit::test]
fn counts_are_15_11_89(cx: &mut TestAppContext) {
    let pg = page(cx, "counts", NARROW);
    let w = pg.w;
    let counts = [("All", 115), ("App", 15), ("Session", 11), ("Daemon", 89)];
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
    assert!(rows.len() == 15 && rows.iter().all(|r| scope_of(r) == "app"), "App's 15 rows alone: {rows:?}");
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

// ── the budget gates' churn (§4, "From PR 6", "From PR 7") ────────────

/// PR 6's churn, and PR 7's: Settings opened and closed 20 times in a
/// narrow pane, each time with queries (a 4 KB paste among them, refused
/// whole), the list scrolled through its groups, a row opened and closed,
/// each scope chosen, and the crumb menu opened, picked from and closed.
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
