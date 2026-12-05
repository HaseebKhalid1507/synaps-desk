//! Usage as a ledger (`telemetry-native/mock/NOTES.md`, port spec step 3):
//! Live now first, then its bands in a statement's order, folded by the
//! pane's width until one is folded or opened by hand, which wins at every
//! width and is saved; FOLD ALL / OPEN ALL in the header; a 760 px pane
//! under 2,700 px.

use gpui_kit::{
    AnyWindowHandle, AppContext as _, Bounds, Entity, KeyDownEvent, KeyUpEvent, Modifiers, MouseButton, MouseDownEvent, MouseMoveEvent,
    MouseUpEvent, Pixels, PlatformInput, Point, ScrollDelta, ScrollEvent, ScrollSource, TestAppContext, TouchPhase, VisualTestContext,
    point, px, size,
};

use super::keys_tests::{keystroke, press};
use super::settings_continuity_tests::{Page, click, mouse, saved, window};
use super::{motion_level, open_at, settle};
use crate::app::AppView;
use crate::motion::Level;
use crate::tabs::Kind;
use crate::usage::{Band, Folds, SpendBy};
use crate::usage_view::{DRAWN, Stop};

/// The demo window with Usage open (the fixtures' board), its pane `pane`
/// px wide.
pub(super) fn usage(cx: &mut TestAppContext, name: &str, pane: f32) -> Page {
    usage_at(cx, name, pane, Level::Reduced)
}

/// [`usage`], its motion at `level` from before Usage opens.
/// The test window's height: Live now (B2a, first on the page) arrives
/// about 500 px tall at 1,640 px, so what the B1 tests click on arrival
/// (Spend and under it) still is on the first screen.
pub(super) const TALL: f32 = 1500.;

/// The screen a 760 px pane is checked against (port spec step 3).
pub(super) const SCREEN: f32 = 900.;

pub(super) fn usage_at(cx: &mut TestAppContext, name: &str, pane: f32, level: Level) -> Page {
    let pg = window(cx, name, (1440., TALL));
    motion_level(cx, &pg.view, level);
    settle(cx, pg.w, 8);
    // The synthetic daemon answers Accounts (the kit's client reaches none).
    pg.view.update(cx, |v, _| v.client = None);
    pg.view.update(cx, |v, cx| v.open_view(Kind::Usage, cx));
    settle(cx, pg.w, 8);
    assert!(pg.view.read_with(cx, |v, _| v.usage.board.is_some()), "the fixtures' board");
    pane_at(cx, &pg, pane);
    pg
}

/// The window resized until Usage's pane is `pane` px wide.
pub(super) fn pane_at(cx: &mut TestAppContext, pg: &Page, pane: f32) {
    pane_of(cx, pg.w, &pg.view, pane);
}

fn pane_of(cx: &mut TestAppContext, w: AnyWindowHandle, view: &Entity<AppView>, pane: f32) {
    let mut win = pane + 400.;
    let mut got = 0.;
    for _ in 0..6 {
        VisualTestContext::from_window(w, cx).simulate_resize(size(px(win), px(TALL)));
        settle(cx, w, 8);
        got = view.read_with(cx, |v, _| v.view_width[crate::views::pane_slot(Kind::Usage)]);
        if (got - pane).abs() < 0.5 {
            return;
        }
        win += pane - got;
    }
    panic!("Usage's pane at {pane} px: {got}");
}

pub(super) fn seen(cx: &mut TestAppContext, w: AnyWindowHandle, sel: &str) -> Option<Bounds<Pixels>> {
    let key: &'static str = Box::leak(sel.to_owned().into_boxed_str());
    VisualTestContext::from_window(w, cx).debug_bounds(key)
}

/// How `b` is drawn: `open`, `folded`, or not at all.
pub(super) fn state(cx: &mut TestAppContext, w: AnyWindowHandle, b: Band) -> Option<&'static str> {
    ["open", "folded"].into_iter().find(|s| seen(cx, w, &format!("usage-band {} {s}", b.key())).is_some())
}

/// The bands folded, as drawn.
pub(super) fn folded(cx: &mut TestAppContext, w: AnyWindowHandle) -> Vec<&'static str> {
    DRAWN.into_iter().filter(|b| state(cx, w, *b) == Some("folded")).map(Band::key).collect()
}

/// The page's height: the header and the column it scrolls.
pub(super) fn height(cx: &mut TestAppContext, w: AnyWindowHandle) -> f32 {
    let head = seen(cx, w, "usage-header").expect("the header");
    let column = seen(cx, w, "usage-column").expect("the column");
    f32::from(head.size.height + column.size.height)
}

/// Every band drawn, one under the other in the page's order (Live now,
/// then a statement's: the balance, the accounts, the history); at
/// 1,640 px only Data arrives folded, at 760 px Accounts and every history
/// band but Spend; Budget's place never folds.
#[gpui_kit::test]
fn bands_arrive_in_order_folded_by_width(cx: &mut TestAppContext) {
    let pg = usage(cx, "ledger-order", 1640.);
    let w = pg.w;
    let mut last = f32::MIN;
    for b in DRAWN {
        let at = ["open", "folded"].iter().find_map(|s| seen(cx, w, &format!("usage-band {} {s}", b.key()))).expect("each band drawn");
        assert!(f32::from(at.origin.y) > last, "{b:?} under the one before");
        last = f32::from(at.origin.y);
    }
    assert_eq!(folded(cx, w), ["data"], "1640 px: only Data");
    assert!(seen(cx, w, "usage-fold budget").is_none(), "Budget's title is no button");
    pane_at(cx, &pg, 760.);
    assert_eq!(folded(cx, w), ["accounts", "tokens", "cache", "latency", "when", "who", "sessions", "data"], "760 px");
    assert_eq!((state(cx, w, Band::Budget), state(cx, w, Band::Spend)), (Some("open"), Some("open")));
    // A folded band keeps its number.
    let (total, hit) = pg.view.read_with(cx, |v, _| {
        let f = &v.usage.board.as_ref().unwrap().folded;
        (f.spend.last().unwrap().value.clone(), f.cache[0].value.clone())
    });
    assert!(seen(cx, w, &format!("usage-line cache hit rate={hit}")).is_some(), "Cache folded to its hit rate");
    pane_at(cx, &pg, 1640.);
    click(cx, w, "usage-fold spend");
    assert!(seen(cx, w, &format!("usage-line spend total={total}")).is_some(), "Spend folded to its total");
}

/// Haseeb: Live now heads the page, over Budget and Accounts, at every
/// width; its rule the frame's (the first band's), at the column's top.
#[gpui_kit::test]
fn live_now_renders_first(cx: &mut TestAppContext) {
    let pg = usage(cx, "ledger-live-first", 1640.);
    let w = pg.w;
    for pane in [1640., 760., 480.] {
        pane_at(cx, &pg, pane);
        let mut tops: Vec<(f32, Band)> = Vec::new();
        for b in DRAWN {
            let s = state(cx, w, b).unwrap_or_else(|| panic!("{pane} px: {b:?} drawn"));
            tops.push((f32::from(seen(cx, w, &format!("usage-band {} {s}", b.key())).unwrap().origin.y), b));
        }
        tops.sort_by(|a, b| a.0.total_cmp(&b.0));
        let order: Vec<Band> = tops.iter().map(|t| t.1).collect();
        assert_eq!(order[..3], [Band::Live, Band::Budget, Band::Accounts], "{pane} px: {order:?}");
        let column = seen(cx, w, "usage-column").unwrap();
        assert!((tops[0].0 - f32::from(column.origin.y)).abs() < 0.5, "{pane} px: Live at the column's top");
    }
}

/// Port spec step 3's check: a 760 px pane arrives under 2,700 px with
/// Live's place on the first screen; every band open, it is the whole page
/// again.
#[gpui_kit::test]
fn a_760_pane_arrives_under_2700_px(cx: &mut TestAppContext) {
    let pg = usage(cx, "ledger-height", 760.);
    let w = pg.w;
    let arrives = height(cx, w);
    // Live (B2a): first, at the top of the first screen.
    let head = seen(cx, w, "usage-header").unwrap();
    let live = seen(cx, w, "usage-band live open").expect("Live open");
    let begins = f32::from(live.origin.y - head.origin.y);
    assert!(begins < SCREEN, "Live begins at {begins} of a {SCREEN} px screen");
    click(cx, w, "usage-fold-all F O L D   A L L");
    let shut = height(cx, w);
    click(cx, w, "usage-fold-all O P E N   A L L");
    assert!(folded(cx, w).is_empty());
    let open = height(cx, w);
    println!("LEDGER-HEIGHT 760 px: arrives {arrives:.0}, Live's place at {begins:.0}, all open {open:.0}, all folded {shut:.0}");
    assert!(arrives < 2_700., "760 px arrives {arrives} px tall");
    assert!(shut < arrives && arrives < open, "{shut} < {arrives} < {open}");
}

/// A title clicked folds its band, or opens it; the choice wins at every
/// width, the others still follow theirs; it is saved, and read back.
#[gpui_kit::test]
fn a_choice_by_hand_wins_and_is_kept(cx: &mut TestAppContext) {
    let pg = usage(cx, "ledger-hand", 1640.);
    let w = pg.w;
    click(cx, w, "usage-fold spend");
    assert_eq!(state(cx, w, Band::Spend), Some("folded"));
    assert!(seen(cx, w, "usage-fold spend").is_some(), "its title stays, to open it again");
    pane_at(cx, &pg, 760.);
    assert_eq!(state(cx, w, Band::Spend), Some("folded"), "under 900 px still folded (its default there is open)");
    click(cx, w, "usage-fold cache");
    assert_eq!(state(cx, w, Band::Cache), Some("open"), "opened by hand under 900 px");
    assert_eq!(state(cx, w, Band::Tokens), Some("folded"), "untouched: the width's default");
    pane_at(cx, &pg, 1640.);
    assert_eq!((state(cx, w, Band::Spend), state(cx, w, Band::Cache)), (Some("folded"), Some("open")));
    assert_eq!((state(cx, w, Band::Tokens), state(cx, w, Band::Data)), (Some("open"), Some("folded")), "the others at 1640's");
    saved(cx, &pg);
    let file: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&pg.home.0).unwrap()).unwrap();
    assert_eq!(file["usage_folds"], serde_json::json!({"spend": true, "cache": false}), "only the choices by hand");
    let back = crate::theme::load_panels(&pg.home.0).usage_folds;
    assert_eq!(back, Folds::default().with(Band::Spend, true).with(Band::Cache, false), "read back as a relaunch reads it");
}

/// FOLD ALL folds every band that folds and goes back to the top; the
/// button then reads OPEN ALL, which opens them all at any width.
#[gpui_kit::test]
fn fold_all_then_open_all(cx: &mut TestAppContext) {
    let pg = usage(cx, "ledger-all", 1640.);
    let w = pg.w;
    pg.view.update(cx, |v, cx| {
        v.usage.scroll.set_offset(gpui_kit::point(px(0.), px(-600.)));
        v.views_changed(cx);
    });
    settle(cx, w, 8);
    click(cx, w, "usage-fold-all F O L D   A L L");
    assert_eq!(folded(cx, w), DRAWN.into_iter().filter(|b| b.folds()).map(Band::key).collect::<Vec<_>>());
    assert_eq!(state(cx, w, Band::Budget), Some("open"), "Budget's place never folds");
    assert_eq!(pg.view.read_with(cx, |v, _| f32::from(v.usage.scroll.offset().y)), 0., "back at the top");
    assert!(seen(cx, w, "usage-fold-all O P E N   A L L").is_some(), "the button says what it does next");
    assert!(seen(cx, w, "usage-accounts-folded").is_some(), "Accounts folded to its lines");
    click(cx, w, "usage-fold-all O P E N   A L L");
    assert!(folded(cx, w).is_empty(), "all open");
    pane_at(cx, &pg, 760.);
    assert!(folded(cx, w).is_empty(), "under 900 px too: each is a choice by hand now");
    assert!(seen(cx, w, "usage-fold-all F O L D   A L L").is_some());
    // Down the open page, FOLD ALL goes back to the top, though the folded
    // page still scrolls (no clamp brings it there).
    pg.view.update(cx, |v, cx| {
        v.usage.scroll.set_offset(gpui_kit::point(px(0.), px(-1200.)));
        v.views_changed(cx);
    });
    settle(cx, w, 8);
    click(cx, w, "usage-fold-all F O L D   A L L");
    let (at, room) = pg.view.read_with(cx, |v, _| (f32::from(v.usage.scroll.offset().y), f32::from(v.usage.scroll.max_offset().y)));
    assert!(room > 0., "760 px folded still scrolls: {room}");
    assert_eq!(at, 0., "back at the top");
}

/// Accounts folded is a line a login, as the table has them (with the
/// strip over them, when a reset is known), and the API keys.
#[gpui_kit::test]
fn accounts_fold_to_a_line_a_login(cx: &mut TestAppContext) {
    let pg = usage(cx, "ledger-accounts", 760.);
    let w = pg.w;
    assert_eq!(state(cx, w, Band::Accounts), Some("folded"));
    let lines = pg
        .view
        .read_with(cx, |v, _| v.accounts.table.as_ref().map(|t| t.logins.iter().map(|l| l.tail.text.clone()).collect::<Vec<_>>()))
        .expect("the table");
    assert!(!lines.is_empty());
    for (i, l) in lines.iter().enumerate() {
        assert!(seen(cx, w, &format!("usage-account-line {i} {l}")).is_some(), "login {i}: {l}");
    }
    assert!(seen(cx, w, "usage-accounts").is_none(), "folded: the table is not built");
    click(cx, w, "usage-fold accounts");
    assert!(seen(cx, w, "usage-accounts").is_some() && seen(cx, w, "usage-accounts-folded").is_none());
}

/// Two windows, one settings file, each with the folds it began with: a
/// fold chosen in one is never erased by the other's save, and a relaunch
/// reads both.
#[gpui_kit::test]
fn another_windows_fold_is_kept(cx: &mut TestAppContext) {
    let pg = usage(cx, "ledger-two", 1640.);
    let (w2, view2, _events2) = open_at(cx, (1440., TALL), crate::theme::Panels::default().text_size);
    cx.update_window(w2, |_, window, _| window.activate_window()).expect("the second window");
    motion_level(cx, &view2, crate::motion::Level::Reduced);
    view2.update(cx, |v, cx| {
        v.client = None;
        v.open_view(Kind::Usage, cx);
    });
    settle(cx, w2, 8);
    pane_of(cx, w2, &view2, 1640.);
    click(cx, pg.w, "usage-fold spend");
    saved(cx, &pg);
    click(cx, w2, "usage-fold accounts");
    assert_eq!(state(cx, w2, Band::Accounts), Some("folded"), "folded in the second window");
    saved(cx, &pg);
    let file: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&pg.home.0).unwrap()).unwrap();
    assert_eq!(file["usage_folds"], serde_json::json!({"spend": true, "accounts": true}), "each window's choice");
    let back = crate::theme::load_panels(&pg.home.0).usage_folds;
    assert_eq!(back, Folds::default().with(Band::Spend, true).with(Band::Accounts, true));
}

/// FOLD ALL is a choice of every band, saved as one, even of a band this
/// window had folded already and another window opened since.
#[gpui_kit::test]
fn fold_all_saves_every_band(cx: &mut TestAppContext) {
    let pg = usage(cx, "ledger-fold-all-saved", 1640.);
    let w = pg.w;
    click(cx, w, "usage-fold spend");
    saved(cx, &pg);
    // Another window opens Spend.
    let other = crate::theme::Panels { usage_folds: Folds::default().with(Band::Spend, false), ..Default::default() };
    crate::theme::save_panels(&pg.home.0, other, crate::theme::PanelKeys::changed(Default::default(), other)).unwrap();
    click(cx, w, "usage-fold-all F O L D   A L L");
    saved(cx, &pg);
    let back = crate::theme::load_panels(&pg.home.0).usage_folds;
    assert_eq!(back, Folds::default().all(true), "every band folded, Spend too");
}

/// A refresh that fails keeps the last table and says so beside it; folded
/// too, by the width (760 px) or by hand (1640 px), the line says it, then
/// the logins as last read.
#[gpui_kit::test]
fn a_failed_refresh_is_said_folded(cx: &mut TestAppContext) {
    let pg = usage(cx, "ledger-accounts-failed", 760.);
    let w = pg.w;
    assert_eq!(state(cx, w, Band::Accounts), Some("folded"));
    assert!(seen(cx, w, "usage-accounts-failed").is_none(), "a good read: nothing to say");
    pg.view.update(cx, |v, cx| v.apply_batch(vec![synaps_client::Event::AuthStateFailed(synaps_client::AuthStateError::Dropped)], cx));
    settle(cx, w, 8);
    let (table, error) = pg.view.read_with(cx, |v, _| (v.accounts.table.is_some(), v.accounts.error.clone()));
    assert!(table && error.is_some(), "the last table kept, the failure known: {error:?}");
    assert!(seen(cx, w, "usage-accounts-failed").is_some(), "folded by the width: said");
    let lines = pg
        .view
        .read_with(cx, |v, _| v.accounts.table.as_ref().map(|t| t.logins.iter().map(|l| l.tail.text.clone()).collect::<Vec<_>>()))
        .expect("the table");
    for (i, l) in lines.iter().enumerate() {
        assert!(seen(cx, w, &format!("usage-account-line {i} {l}")).is_some(), "then the logins as last read: {i}");
    }
    pane_at(cx, &pg, 1640.);
    assert_eq!(state(cx, w, Band::Accounts), Some("open"));
    click(cx, w, "usage-fold accounts");
    assert_eq!(state(cx, w, Band::Accounts), Some("folded"));
    assert!(seen(cx, w, "usage-accounts-failed").is_some(), "folded by hand: said");
    pg.view.update(cx, |v, cx| v.apply_batch(vec![synaps_client::Event::AuthStateFailed(synaps_client::AuthStateError::NotConnected)], cx));
    settle(cx, w, 8);
    assert!(seen(cx, w, "usage-accounts-failed").is_some(), "not sent: said");
}

/// Folded, what the store did not say is a dash, never a claim: a source
/// whose size or read point is unknown is not "behind none", and a range
/// whose request count is unknown is not "No requests".
#[gpui_kit::test]
fn folded_unknowns_are_dashes(cx: &mut TestAppContext) {
    let pg = usage(cx, "ledger-unknowns", 1640.);
    let w = pg.w;
    let path = format!("{}/fixtures/usage/all.json", env!("CARGO_MANIFEST_DIR"));
    let v: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    let mut raw = crate::usage::Raw::from_fixture(&v).unwrap();
    for s in raw.health.ingest.sources.iter_mut() {
        (s.size, s.offset) = (None, None);
    }
    raw.summary.all.requests = None;
    for s in [&mut raw.spend_host, &mut raw.spend_model, &mut raw.spend_role] {
        s.series.clear();
    }
    let board = crate::usage::Board::build(&raw, None, crate::usage::Range::D7, 1_794_654_869_189);
    pg.view.update(cx, |v, cx| {
        v.usage.board = Some(std::sync::Arc::new(board));
        v.views_changed(cx);
    });
    settle(cx, w, 8);
    click(cx, w, "usage-fold-all F O L D   A L L");
    assert!(seen(cx, w, "usage-line data behind=—").is_some(), "unknown lag: a dash");
    assert!(seen(cx, w, "usage-line data behind=none").is_none());
    assert!(seen(cx, w, &format!("usage-line spend {}=", crate::usage::EMPTY)).is_none(), "an unknown count is no claim of none");
    assert!(seen(cx, w, "usage-line spend total=—").is_some(), "no spend read: a dash");
}

/// A 2 px `focus` underline painted at `sel` this frame (its bottom
/// border, as a quad's widths or as its strip: [`crate::beat::scene::edges`]).
pub(super) fn underlined(cx: &mut TestAppContext, w: AnyWindowHandle, sel: &str) -> bool {
    let at = seen(cx, w, sel).unwrap_or_else(|| panic!("{sel}: not drawn"));
    let focus = cx.update(|cx| crate::theme::palette(cx).focus);
    cx.update_window(w, |_, window, _| {
        let s = window.scale_factor();
        window.painted_quads().iter().any(|q| {
            let (x, y) = (q.bounds.origin.x.as_f32() / s, q.bounds.origin.y.as_f32() / s);
            q.border_color == focus
                && crate::beat::scene::edges(q)[2] / s >= 2.
                && (x - f32::from(at.origin.x)).abs() < 1.
                && (y - f32::from(at.origin.y)).abs() < 1.
        })
    })
    .unwrap()
}

/// The folds are buttons for the keyboard too: a title or FOLD ALL, once
/// focused (a click focuses it, as Tab does), folds or opens on Enter or
/// Space; Tab goes on to the next title and Shift+Tab back, the one
/// focused underlined; at 760 px, where most arrive folded.
#[gpui_kit::test]
fn folds_answer_the_keyboard(cx: &mut TestAppContext) {
    let pg = usage(cx, "ledger-keys", 760.);
    let w = pg.w;
    assert_eq!((state(cx, w, Band::Spend), state(cx, w, Band::Tokens)), (Some("open"), Some("folded")));
    click(cx, w, "usage-fold spend");
    assert_eq!(state(cx, w, Band::Spend), Some("folded"), "the mouse");
    assert!(!underlined(cx, w, "usage-fold spend"), "a click shows no focus ring");
    press(cx, w, "enter");
    assert_eq!(state(cx, w, Band::Spend), Some("open"), "Enter on the title focused");
    assert!(underlined(cx, w, "usage-fold spend"), "the keyboard's focus shown");
    press(cx, w, "space");
    assert_eq!(state(cx, w, Band::Spend), Some("folded"), "Space");
    press(cx, w, "tab");
    assert!(underlined(cx, w, "usage-fold tokens") && !underlined(cx, w, "usage-fold spend"), "Tab: the next title");
    press(cx, w, "enter");
    assert_eq!(state(cx, w, Band::Tokens), Some("open"));
    press(cx, w, "shift-tab");
    press(cx, w, "space");
    assert_eq!(state(cx, w, Band::Spend), Some("open"), "Shift+Tab: back to Spend");
    click(cx, w, "usage-fold-all F O L D   A L L");
    assert_eq!(folded(cx, w).len(), DRAWN.into_iter().filter(|b| b.folds()).count(), "all folded");
    press(cx, w, "enter");
    assert!(folded(cx, w).is_empty(), "Enter on OPEN ALL: all open");
    press(cx, w, "space");
    assert!(!folded(cx, w).is_empty(), "Space: all folded again");
}

/// The scroll's viewport (window px) and its offset.
pub(super) fn viewport(cx: &mut TestAppContext, pg: &Page) -> (Bounds<Pixels>, f32) {
    pg.view.read_with(cx, |v, _| (v.usage.scroll.bounds(), f32::from(v.usage.scroll.offset().y)))
}

pub(super) fn inside(b: Bounds<Pixels>, view: Bounds<Pixels>) -> bool {
    f32::from(b.top()) >= f32::from(view.top()) - 0.5 && f32::from(b.bottom()) <= f32::from(view.bottom()) + 0.5
}

/// The stops in Usage's scroll as drawn, in the page's order: each title
/// of a band that folds, Spend's switch while Spend is open, each Sessions
/// row while Sessions is.
pub(super) fn stops(cx: &mut TestAppContext, w: AnyWindowHandle) -> Vec<Stop> {
    let mut out = Vec::new();
    for b in DRAWN.into_iter().filter(|b| b.folds()) {
        out.push(Stop::Title(b));
        let open = state(cx, w, b) == Some("open");
        if b == Band::Spend && open {
            out.extend(SpendBy::ALL.map(Stop::By));
        }
        if b == Band::Sessions && open {
            for i in 0..crate::usage::SESSION_ROWS {
                if seen(cx, w, &Stop::Row(i).sel()).is_none() {
                    break;
                }
                out.push(Stop::Row(i));
            }
        }
    }
    out
}

/// The stop in the scroll that has the focus.
pub(super) fn focused_stop(cx: &mut TestAppContext, pg: &Page) -> Option<Stop> {
    let view = pg.view.clone();
    cx.update_window(pg.w, |_, window, cx| view.read(cx).usage_stops.focused(window)).unwrap()
}

/// The keyboard's focus shown on `s`: a title's 2 px underline, any other
/// stop's 1 px ring.
pub(super) fn marked(cx: &mut TestAppContext, w: AnyWindowHandle, s: Stop) -> bool {
    match s {
        Stop::Title(_) => underlined(cx, w, &s.sel()),
        _ => ringed(cx, w, &s.sel()),
    }
}

/// A 1 px ring in the ring's colour painted this frame, inside `sel`'s own
/// box (its edges on the box's edges).
pub(super) fn ringed(cx: &mut TestAppContext, w: AnyWindowHandle, sel: &str) -> bool {
    let p = cx.update(|cx| crate::theme::palette(cx));
    let rings = [crate::usage_view::ring_color(&p, p.canvas), crate::usage_view::ring_color(&p, p.raised)];
    rings_on(cx, w, sel).iter().any(|(c, e)| rings.contains(c) && e.iter().all(|x| (x - 1.).abs() < 0.01))
}

/// The borders painted on `sel`'s own box this frame (quads with its
/// bounds), by colour: each side's width in px. One quad with the widths,
/// or since gpui-pre 0.3.15 (zed #66811) a plain border's strips, a quad
/// a side ([`crate::beat::scene::edges`]).
pub(super) fn rings_on(cx: &mut TestAppContext, w: AnyWindowHandle, sel: &str) -> Vec<(gpui_kit::Hsla, [f32; 4])> {
    let at = seen(cx, w, sel).unwrap_or_else(|| panic!("{sel}: not drawn"));
    cx.update_window(w, |_, window, _| {
        let s = window.scale_factor();
        let near = |a: f32, b: Pixels| (a / s - f32::from(b)).abs() < 0.5;
        let mut out: Vec<(gpui_kit::Hsla, [f32; 4])> = Vec::new();
        for q in window.painted_quads().iter().filter(|q| {
            near(q.bounds.origin.x.as_f32(), at.origin.x)
                && near(q.bounds.origin.y.as_f32(), at.origin.y)
                && near(q.bounds.size.width.as_f32(), at.size.width)
                && near(q.bounds.size.height.as_f32(), at.size.height)
        }) {
            let e = crate::beat::scene::edges(q).map(|x| x / s);
            if e.iter().all(|x| *x == 0.) {
                continue;
            }
            match out.iter_mut().find(|(c, _)| *c == q.border_color) {
                Some((_, have)) => (0..4).for_each(|i| have[i] = have[i].max(e[i])),
                None => out.push((q.border_color, e)),
            }
        }
        out
    })
    .unwrap()
}

/// The next stop from the one focused (`back`: the one before), in the
/// page's order as drawn.
pub(super) fn neighbour(cx: &mut TestAppContext, pg: &Page, back: bool) -> Stop {
    let order = stops(cx, pg.w);
    let cur = focused_stop(cx, pg).expect("a stop in the scroll focused");
    let i = order.iter().position(|s| *s == cur).unwrap_or_else(|| panic!("{cur:?} not drawn: {order:?}"));
    if back { order[i - 1] } else { order[i + 1] }
}

/// Tab (`back`: Shift+Tab) to `next`: it is focused and lands in the
/// scroll's view, its mark painted; in view already it moves nothing, out
/// of it it scrolls only as far as it must (to the edge it came in at).
/// Whether it scrolled.
pub(super) fn step(cx: &mut TestAppContext, pg: &Page, next: Stop, back: bool) -> bool {
    let w = pg.w;
    let sel = next.sel();
    let (view, y0) = viewport(cx, pg);
    let before = seen(cx, w, &sel).unwrap_or_else(|| panic!("{sel}: not drawn"));
    press(cx, w, if back { "shift-tab" } else { "tab" });
    assert_eq!(focused_stop(cx, pg), Some(next), "the next stop focused");
    let (_, y1) = viewport(cx, pg);
    let after = seen(cx, w, &sel).unwrap();
    assert!(marked(cx, w, next), "{sel}: focused, its mark painted");
    assert!(inside(after, view), "{sel} in view: {after:?} in {view:?} (offset {y0} then {y1})");
    if inside(before, view) {
        assert_eq!(y1, y0, "{sel} in view already: no jump");
        false
    } else {
        let edge = if before.bottom() > view.bottom() { after.bottom() - view.bottom() } else { after.top() - view.top() };
        assert!(f32::from(edge).abs() < 1., "{sel}: only as far as it must ({edge:?} past the edge)");
        true
    }
}

/// Tab (`back`: Shift+Tab) on to each of `titles` in turn, through every
/// stop between (Spend's switch, the Sessions rows): each one [`step`]
/// checks. How many scrolled.
fn walk(cx: &mut TestAppContext, pg: &Page, titles: &[Band], back: bool) -> usize {
    let mut moved = 0;
    for b in titles {
        loop {
            let next = neighbour(cx, pg, back);
            moved += usize::from(step(cx, pg, next, back));
            if next == Stop::Title(*b) {
                break;
            }
        }
    }
    moved
}

/// Keyboard focus reaches a title off the screen: the page scrolls it into
/// view, as little as it can, going forward and back, at 760 px folded by
/// the width and again every band open (the lower titles far down).
#[gpui_kit::test]
fn tab_brings_a_title_into_view(cx: &mut TestAppContext) {
    tab_reveals(cx, Level::Reduced);
}

#[gpui_kit::test]
fn tab_brings_a_title_into_view_off(cx: &mut TestAppContext) {
    tab_reveals(cx, Level::Off);
}

#[gpui_kit::test]
fn tab_brings_a_title_into_view_full(cx: &mut TestAppContext) {
    tab_reveals(cx, Level::Full);
}

fn tab_reveals(cx: &mut TestAppContext, level: Level) {
    let pg = usage_at(cx, &format!("ledger-reveal-{level:?}"), 760., level);
    let w = pg.w;
    let titles: Vec<Band> = DRAWN.into_iter().filter(|b| b.folds()).collect();
    let data = seen(cx, w, "usage-fold data").unwrap();
    assert!(!inside(data, viewport(cx, &pg).0), "760 px: Data's title arrives off the screen");
    // Focus on Accounts' title (two clicks: folded again, as it arrived).
    click(cx, w, "usage-fold accounts");
    click(cx, w, "usage-fold accounts");
    assert_eq!(viewport(cx, &pg).1, 0.);
    assert!(walk(cx, &pg, &titles[1..], false) > 0, "forward: a title below the view scrolled up to");
    // Back up from Data at the page's top: Sessions below the view, then
    // each in view.
    pg.view.update(cx, |v, cx| {
        v.usage.scroll.set_offset(gpui_kit::point(px(0.), px(0.)));
        v.views_changed(cx);
    });
    settle(cx, w, 8);
    let back: Vec<Band> = titles[..titles.len() - 1].iter().rev().copied().collect();
    assert!(walk(cx, &pg, &back, true) > 0, "back: Sessions below the view scrolled to");
    // Every band open: from the top forward to Data, each lower title
    // under the view, then back to Accounts.
    click(cx, w, "usage-fold-all F O L D   A L L");
    click(cx, w, "usage-fold-all O P E N   A L L");
    assert!(folded(cx, w).is_empty());
    click(cx, w, "usage-fold accounts");
    click(cx, w, "usage-fold accounts");
    assert!(walk(cx, &pg, &titles[1..], false) >= titles.len() - 3, "open, the lower titles each scrolled to");
    assert!(walk(cx, &pg, &back, true) > 0, "and back: the titles above the view scrolled to");
}

/// A click focuses a title too, but scrolls nothing: a title half under
/// the view's bottom stays where it is, opened. A key on it then (the
/// focus never moved, so nothing revealed it) shows it whole, its
/// underline too, scrolled only as far as it must; whole in view, the next
/// key keeps it where it is.
fn click_then_keys(cx: &mut TestAppContext, level: Level) {
    let pg = usage_at(cx, &format!("ledger-click-still-{level:?}"), 760., level);
    let w = pg.w;
    let (view, _) = viewport(cx, &pg);
    let data = seen(cx, w, "usage-fold data").unwrap();
    // Data's title 6 px under the view's bottom edge; its centre in view.
    let y = -f32::from(data.bottom() - view.bottom() - px(6.));
    pg.view.update(cx, |v, cx| {
        v.usage.scroll.set_offset(gpui_kit::point(px(0.), px(y)));
        v.views_changed(cx);
    });
    settle(cx, w, 8);
    assert_eq!(viewport(cx, &pg).1, y);
    click(cx, w, "usage-fold data");
    assert_eq!(state(cx, w, Band::Data), Some("open"), "the click landed");
    assert_eq!(viewport(cx, &pg).1, y, "and scrolled nothing");
    let data = seen(cx, w, "usage-fold data").unwrap();
    assert!(data.bottom() > viewport(cx, &pg).0.bottom(), "Data's title still partly under the view: {data:?}");
    press(cx, w, "enter");
    assert_eq!(state(cx, w, Band::Data), Some("folded"), "Enter folded Data");
    whole(cx, &pg, "usage-fold data", "clicked then Enter");
    let data = seen(cx, w, "usage-fold data").unwrap();
    assert!(f32::from(data.bottom() - viewport(cx, &pg).0.bottom()).abs() < 0.5, "only as far as it must: at the bottom edge, {data:?}");
    press(cx, w, "space");
    assert_eq!(state(cx, w, Band::Data), Some("open"), "Space opened Data");
    kept(cx, &pg, "usage-fold data", data.top(), "whole in view, Space opened", false);
}

#[gpui_kit::test]
fn a_click_scrolls_nothing(cx: &mut TestAppContext) {
    click_then_keys(cx, Level::Reduced);
}

#[gpui_kit::test]
fn a_click_scrolls_nothing_off(cx: &mut TestAppContext) {
    click_then_keys(cx, Level::Off);
}

#[gpui_kit::test]
fn a_click_scrolls_nothing_full(cx: &mut TestAppContext) {
    click_then_keys(cx, Level::Full);
}

/// `sel` focused (its underline painted) and whole in the scroll's view,
/// which begins under the header that stays put.
fn whole(cx: &mut TestAppContext, pg: &Page, sel: &str, what: &str) {
    let w = pg.w;
    let (view, _) = viewport(cx, pg);
    let head = seen(cx, w, "usage-header").expect("the header");
    let b = seen(cx, w, sel).unwrap_or_else(|| panic!("{sel}: not drawn"));
    let (t, v, h) = (f32::from(b.top()), f32::from(view.top()), f32::from(head.bottom()));
    assert!(t >= v - 0.5 && v >= h - 0.5, "{what}: {sel}'s top at {t}, the view's at {v}, the header's bottom at {h}");
    assert!(f32::from(b.bottom()) <= f32::from(view.bottom()) + 0.5, "{what}: {sel} whole in view: {b:?} in {view:?}");
    assert!(underlined(cx, w, sel), "{what}: {sel} still focused, its underline painted");
}

/// `sel` focused (its underline painted) and whole in the scroll's view,
/// which begins under the header that stays put; its top at `top`, where
/// it was before the key, or (`end`) lower, the page scrolled to its end:
/// a fold that shortens the page near its end, the page can only give way.
fn kept(cx: &mut TestAppContext, pg: &Page, sel: &str, top: Pixels, what: &str, end: bool) {
    whole(cx, pg, sel, what);
    let b = seen(cx, pg.w, sel).unwrap();
    let moved = f32::from(b.top() - top);
    if end && moved.abs() >= 0.5 {
        let (y, max) = pg.view.read_with(cx, |v, _| (f32::from(v.usage.scroll.offset().y), f32::from(v.usage.scroll.max_offset().y)));
        assert!(moved > 0. && (y + max).abs() < 0.5, "{what}: {sel} moved {moved} px, the page at {y} of {max}: only its end moves it");
    } else {
        assert!(moved.abs() < 0.5, "{what}: {sel} kept where it was on screen: {:?} then {:?}", top, b.top());
    }
}

/// The focused title at the view's top edge after Shift+Tab steps back
/// from Data, through every stop between (the first title scrolled to
/// from above).
fn back_to_the_top_edge(cx: &mut TestAppContext, pg: &Page) -> Band {
    for _ in 0..Stop::N {
        let next = neighbour(cx, pg, true);
        step(cx, pg, next, true);
        if let Stop::Title(b) = next
            && f32::from(seen(cx, pg.w, &next.sel()).unwrap().top() - viewport(cx, pg).0.top()).abs() < 0.5
        {
            return b;
        }
    }
    panic!("no title came in at the view's top edge");
}

/// A fold opened or folded from the keyboard keeps its focused title where
/// it was on screen (open and folded bands are padded differently): at the
/// view's bottom edge, Data reached by Tab, Enter opens it and Space folds
/// it; at the top edge, every band open, a lower title reached by
/// Shift+Tab (near the page's end, which can only give way) and Tokens
/// with the whole page under it, Enter folds and Space opens. FOLD ALL and
/// OPEN ALL are tab stops of their own (a key or a click puts the focus on
/// them first): from the keyboard too they go back to the top, the button
/// focused.
fn keyboard_fold_keeps(cx: &mut TestAppContext, level: Level) {
    let pg = usage_at(cx, &format!("ledger-keep-{level:?}"), 760., level);
    let w = pg.w;
    let titles: Vec<Band> = DRAWN.into_iter().filter(|b| b.folds()).collect();
    click(cx, w, "usage-fold accounts");
    click(cx, w, "usage-fold accounts");
    walk(cx, &pg, &titles[1..], false);
    let data = seen(cx, w, "usage-fold data").unwrap();
    assert!(f32::from(data.bottom() - viewport(cx, &pg).0.bottom()).abs() < 0.5, "Data's title at the view's bottom edge");
    assert_eq!(state(cx, w, Band::Data), Some("folded"));
    press(cx, w, "enter");
    assert_eq!(state(cx, w, Band::Data), Some("open"), "Enter opened Data");
    kept(cx, &pg, "usage-fold data", data.top(), "bottom edge, Enter opened", false);
    press(cx, w, "space");
    assert_eq!(state(cx, w, Band::Data), Some("folded"), "Space folded Data");
    kept(cx, &pg, "usage-fold data", data.top(), "bottom edge, Space folded", false);
    // Every band open; down to Data, then back up until a title comes in
    // at the top edge.
    click(cx, w, "usage-fold-all F O L D   A L L");
    click(cx, w, "usage-fold-all O P E N   A L L");
    click(cx, w, "usage-fold accounts");
    click(cx, w, "usage-fold accounts");
    walk(cx, &pg, &titles[1..], false);
    let back: Vec<Band> = titles[..titles.len() - 1].iter().rev().copied().collect();
    let b = back_to_the_top_edge(cx, &pg);
    let sel = format!("usage-fold {}", b.key());
    let top = seen(cx, w, &sel).unwrap().top();
    press(cx, w, "enter");
    assert_eq!(state(cx, w, b), Some("folded"), "Enter folded {b:?}");
    kept(cx, &pg, &sel, top, "top edge near the end, Enter folded", true);
    let top = seen(cx, w, &sel).unwrap().top();
    press(cx, w, "space");
    assert_eq!(state(cx, w, b), Some("open"), "Space opened {b:?}");
    kept(cx, &pg, &sel, top, "near the end, Space opened", false);
    // Back to Tokens, then Tokens at the top edge: the whole page under it.
    let to = back.iter().position(|x| *x == b).unwrap() + 1;
    let tokens = back.iter().position(|x| *x == Band::Tokens).unwrap();
    walk(cx, &pg, &back[to..=tokens], true);
    let (view, y) = viewport(cx, &pg);
    let at = seen(cx, w, "usage-fold tokens").unwrap();
    pg.view.update(cx, |v, cx| {
        v.usage.scroll.set_offset(gpui_kit::point(px(0.), px(y) - (at.top() - view.top())));
        v.views_changed(cx);
    });
    settle(cx, w, 8);
    let top = seen(cx, w, "usage-fold tokens").unwrap().top();
    assert!(f32::from(top - view.top()).abs() < 0.5, "Tokens' title at the view's top edge");
    press(cx, w, "enter");
    assert_eq!(state(cx, w, Band::Tokens), Some("folded"), "Enter folded Tokens");
    kept(cx, &pg, "usage-fold tokens", top, "top edge, Enter folded", false);
    press(cx, w, "space");
    assert_eq!(state(cx, w, Band::Tokens), Some("open"), "Space opened Tokens");
    kept(cx, &pg, "usage-fold tokens", top, "top edge, Space opened", false);
    // FOLD ALL from the keyboard: Shift+Tab from Accounts' title, past
    // Budget's limit button and REFRESH, to it.
    pg.view.update(cx, |v, cx| {
        v.usage.scroll.set_offset(gpui_kit::point(px(0.), px(0.)));
        v.views_changed(cx);
    });
    settle(cx, w, 8);
    click(cx, w, "usage-fold accounts");
    click(cx, w, "usage-fold accounts");
    press(cx, w, "shift-tab");
    assert_eq!(focused_stop(cx, &pg), Some(Stop::Limit), "the limit's button");
    press(cx, w, "shift-tab");
    press(cx, w, "shift-tab");
    assert!(underlined(cx, w, "usage-fold-all F O L D   A L L"), "FOLD ALL focused");
    pg.view.update(cx, |v, cx| {
        v.usage.scroll.set_offset(gpui_kit::point(px(0.), px(-900.)));
        v.views_changed(cx);
    });
    settle(cx, w, 8);
    press(cx, w, "enter");
    assert_eq!(folded(cx, w).len(), titles.len(), "Enter on FOLD ALL: all folded");
    assert_eq!(viewport(cx, &pg).1, 0., "back at the top");
    assert!(underlined(cx, w, "usage-fold-all O P E N   A L L"), "the button still focused");
    press(cx, w, "space");
    assert!(folded(cx, w).is_empty(), "Space on OPEN ALL: all open");
    assert_eq!(viewport(cx, &pg).1, 0., "at the top");
}

#[gpui_kit::test]
fn a_keyboard_fold_keeps_its_title_in_place(cx: &mut TestAppContext) {
    keyboard_fold_keeps(cx, Level::Reduced);
}

#[gpui_kit::test]
fn a_keyboard_fold_keeps_its_title_in_place_off(cx: &mut TestAppContext) {
    keyboard_fold_keeps(cx, Level::Off);
}

#[gpui_kit::test]
fn a_keyboard_fold_keeps_its_title_in_place_full(cx: &mut TestAppContext) {
    keyboard_fold_keeps(cx, Level::Full);
}

/// Every band open at 760 px, then a title well down the page, with room
/// to scroll it out of view above and below: its band.
fn open_page_and_a_middle_title(cx: &mut TestAppContext, pg: &Page) -> Band {
    let w = pg.w;
    click(cx, w, "usage-fold-all F O L D   A L L");
    click(cx, w, "usage-fold-all O P E N   A L L");
    assert!(folded(cx, w).is_empty());
    let (view, _) = viewport(cx, pg);
    let max = pg.view.read_with(cx, |v, _| f32::from(v.usage.scroll.max_offset().y));
    let h = f32::from(view.size.height);
    DRAWN
        .into_iter()
        .filter(|b| b.folds())
        .find(|b| {
            let t = page_top(cx, pg, *b);
            t > h + 400. && t + 400. < max
        })
        .expect("a title with the page around it")
}

/// `b`'s title's top on the page (from the column's top, unscrolled).
fn page_top(cx: &mut TestAppContext, pg: &Page, b: Band) -> f32 {
    let (view, y) = viewport(cx, pg);
    let at = seen(cx, pg.w, &format!("usage-fold {}", b.key())).expect("the title");
    f32::from(at.top() - view.top()) - y
}

/// The page scrolled to `y`, drawn.
fn scroll_to(cx: &mut TestAppContext, pg: &Page, y: f32) {
    pg.view.update(cx, |v, cx| {
        v.usage.scroll.set_offset(point(px(0.), px(y)));
        v.views_changed(cx);
    });
    settle(cx, pg.w, 8);
    assert!((viewport(cx, pg).1 - y).abs() < 0.5, "scrolled to {y}");
}

/// `b`'s title focused by the mouse (clicked twice: as it was).
fn focus_by_mouse(cx: &mut TestAppContext, pg: &Page, b: Band) {
    let sel = format!("usage-fold {}", b.key());
    let was = state(cx, pg.w, b);
    click(cx, pg.w, &sel);
    click(cx, pg.w, &sel);
    assert_eq!(state(cx, pg.w, b), was);
    assert!(focused(cx, pg, b), "{sel} focused");
}

fn focused(cx: &mut TestAppContext, pg: &Page, b: Band) -> bool {
    let view = pg.view.clone();
    cx.update_window(pg.w, |_, window, cx| view.read(cx).usage_stops.focus(b).is_focused(window)).unwrap()
}

/// A focused title scrolled out of view (by the wheel, the scrollbar, a
/// resize: the focus stays, and nothing reveals it), then a key on it:
/// shown whole, its underline too, at the edge it was beyond; far above
/// the view, Enter folds it; far below, Space opens it.
fn scrolled_away(cx: &mut TestAppContext, level: Level) {
    let pg = usage_at(cx, &format!("ledger-away-{level:?}"), 760., level);
    let w = pg.w;
    let b = open_page_and_a_middle_title(cx, &pg);
    let sel = format!("usage-fold {}", b.key());
    let t = page_top(cx, &pg, b);
    scroll_to(cx, &pg, -(t - 200.));
    focus_by_mouse(cx, &pg, b);
    let (view, _) = viewport(cx, &pg);
    let h = f32::from(view.size.height);
    // Far above the view.
    scroll_to(cx, &pg, -(t + 300.));
    assert!(seen(cx, w, &sel).unwrap().bottom() < view.top(), "{sel} above the view");
    press(cx, w, "enter");
    assert_eq!(state(cx, w, b), Some("folded"), "Enter folded {b:?}");
    whole(cx, &pg, &sel, "scrolled above, Enter");
    assert!(f32::from(seen(cx, w, &sel).unwrap().top() - view.top()).abs() < 0.5, "{sel} at the top edge");
    // Far below it.
    let t = page_top(cx, &pg, b);
    scroll_to(cx, &pg, -(t - h - 300.));
    assert!(seen(cx, w, &sel).unwrap().top() > view.bottom(), "{sel} below the view");
    press(cx, w, "space");
    assert_eq!(state(cx, w, b), Some("open"), "Space opened {b:?}");
    whole(cx, &pg, &sel, "scrolled below, Space");
    assert!(f32::from(seen(cx, w, &sel).unwrap().bottom() - view.bottom()).abs() < 0.5, "{sel} at the bottom edge");
}

#[gpui_kit::test]
fn a_key_shows_a_focused_title_scrolled_away(cx: &mut TestAppContext) {
    scrolled_away(cx, Level::Reduced);
}

#[gpui_kit::test]
fn a_key_shows_a_focused_title_scrolled_away_off(cx: &mut TestAppContext) {
    scrolled_away(cx, Level::Off);
}

#[gpui_kit::test]
fn a_key_shows_a_focused_title_scrolled_away_full(cx: &mut TestAppContext) {
    scrolled_away(cx, Level::Full);
}

/// `k` pressed (down and up) as the first of `then`, every one dispatched
/// before anything draws (a slow frame's input), then drawn.
fn key_then(cx: &mut TestAppContext, w: AnyWindowHandle, k: &str, then: Vec<PlatformInput>) {
    let keystroke = keystroke(cx, k);
    let mut events = vec![
        PlatformInput::KeyDown(KeyDownEvent { keystroke: keystroke.clone(), is_held: false, prefer_character_input: false }),
        PlatformInput::KeyUp(KeyUpEvent { keystroke }),
    ];
    events.extend(then);
    cx.update_window(w, |_, window, cx| {
        for ev in events {
            window.dispatch_event(ev, cx);
        }
    })
    .expect("the window");
    cx.run_until_parked();
    settle(cx, w, 8);
    crate::app::next_press();
}

/// A mouse click at `at`, as events.
fn click_at(at: Point<Pixels>) -> Vec<PlatformInput> {
    let m = Modifiers::default();
    vec![
        PlatformInput::MouseMove(MouseMoveEvent { position: at, pressed_button: None, modifiers: m }),
        PlatformInput::MouseDown(MouseDownEvent {
            button: MouseButton::Left,
            position: at,
            modifiers: m,
            click_count: 1,
            first_mouse: false,
        }),
        PlatformInput::MouseUp(MouseUpEvent { button: MouseButton::Left, position: at, modifiers: m, click_count: 1 }),
    ]
}

/// A fold toggled from the keyboard keeps its title until the frame that
/// draws it; input that lands before that frame is newer, and wins. The
/// page every band open at 760 px, a title well down it 40 px under the
/// view's top, focused by the mouse (the key then shows the focus).
fn before_a_newer_input(cx: &mut TestAppContext, name: &str, level: Level) -> (Page, Band, String) {
    let pg = usage_at(cx, &format!("ledger-{name}-{level:?}"), 760., level);
    let b = open_page_and_a_middle_title(cx, &pg);
    let t = page_top(cx, &pg, b);
    scroll_to(cx, &pg, -(t - 40.));
    focus_by_mouse(cx, &pg, b);
    let sel = format!("usage-fold {}", b.key());
    (pg, b, sel)
}

/// A keep is spent by the frame that draws it: the page scrolled back to
/// where the key found it stays there, frame after frame, the title still
/// focused.
fn a_keep_is_spent(cx: &mut TestAppContext, level: Level) {
    let (pg, b, sel) = before_a_newer_input(cx, "spent", level);
    let w = pg.w;
    let (_, y) = viewport(cx, &pg);
    let top = seen(cx, w, &sel).unwrap().top();
    press(cx, w, "enter");
    assert_eq!(state(cx, w, b), Some("folded"), "Enter folded {b:?}");
    kept(cx, &pg, &sel, top, "Enter folded", false);
    assert!((viewport(cx, &pg).1 - y).abs() >= 0.5, "the keep took up the title's shift: {y} then {}", viewport(cx, &pg).1);
    scroll_to(cx, &pg, y);
    pg.view.update(cx, |v, cx| v.views_changed(cx));
    settle(cx, w, 8);
    assert_eq!(viewport(cx, &pg).1, y, "drawn again: still where it was put");
    assert!(focused(cx, &pg, b), "{sel} still focused");
}

/// The wheel, turned before the key's frame: it scrolls by its own amount.
fn the_wheel_wins(cx: &mut TestAppContext, level: Level) {
    let (pg, b, _) = before_a_newer_input(cx, "wheel", level);
    let w = pg.w;
    let (view, y) = viewport(cx, &pg);
    mouse(cx, w, view.center(), false);
    settle(cx, w, 8);
    let wheel = ScrollEvent {
        position: view.center(),
        delta: ScrollDelta::Pixels(point(px(0.), px(-120.))),
        modifiers: Modifiers::default(),
        touch_phase: TouchPhase::Moved,
        source: ScrollSource::Pointer,
    };
    key_then(cx, w, "enter", vec![PlatformInput::Scroll(wheel)]);
    assert_eq!(state(cx, w, b), Some("folded"), "Enter folded {b:?}");
    assert!((viewport(cx, &pg).1 - (y - 120.)).abs() < 0.5, "the wheel's 120 px, not the keep: {y} then {}", viewport(cx, &pg).1);
}

/// FOLD ALL, clicked before the key's frame: every band folded, the page
/// at its top, the focus on the button.
fn fold_all_wins(cx: &mut TestAppContext, level: Level) {
    let (pg, b, sel) = before_a_newer_input(cx, "fold-all", level);
    let w = pg.w;
    let fold_all = seen(cx, w, "usage-fold-all F O L D   A L L").expect("FOLD ALL").center();
    key_then(cx, w, "enter", click_at(fold_all));
    let titles = DRAWN.into_iter().filter(|b| b.folds()).count();
    assert_eq!(folded(cx, w).len(), titles, "Enter folded {b:?}, then FOLD ALL every band");
    assert_eq!(viewport(cx, &pg).1, 0., "FOLD ALL's top, not the keep");
    assert!(!focused(cx, &pg, b), "the focus on FOLD ALL, not {sel}");
    press(cx, w, "enter");
    assert!(folded(cx, w).is_empty(), "Enter on OPEN ALL (it has the focus): all open");
    assert!(underlined(cx, w, "usage-fold-all F O L D   A L L"), "the button focused");
}

/// [`before_a_newer_input`], then the title clicked where it is partly
/// under the view (a click scrolls nothing; folded, still clipped): the
/// page, its band, its title, where it is and the offset.
fn clipped_by_a_click(cx: &mut TestAppContext, name: &str, level: Level) -> (Page, Band, String, Bounds<Pixels>, f32) {
    let (pg, b, sel) = before_a_newer_input(cx, name, level);
    let w = pg.w;
    let t = page_top(cx, &pg, b);
    let (view, _) = viewport(cx, &pg);
    let h = seen(cx, w, &sel).unwrap().size.height;
    scroll_to(cx, &pg, -(t + f32::from(h) - f32::from(view.size.height) - 6.));
    click(cx, w, &sel);
    assert_eq!(state(cx, w, b), Some("folded"), "the click folded {b:?}");
    let (view, y) = viewport(cx, &pg);
    let at = seen(cx, w, &sel).unwrap();
    assert!(at.bottom() > view.bottom() && at.center().y < view.bottom(), "{sel} partly under the view: {at:?} in {view:?}");
    (pg, b, sel, at, y)
}

/// A click on the title, partly under the view, before the key's frame: it
/// scrolls nothing, as a click does.
fn the_click_wins(cx: &mut TestAppContext, level: Level) {
    let (pg, b, _, at, y) = clipped_by_a_click(cx, "click", level);
    let w = pg.w;
    key_then(cx, w, "enter", click_at(at.center()));
    assert_eq!(state(cx, w, b), Some("folded"), "Enter opened {b:?}, the click folded it");
    assert_eq!(viewport(cx, &pg).1, y, "the click scrolled nothing, the keep neither");
}

/// A click on REFRESH before the key's frame: the focus goes to it, and the
/// keep with it (the title no longer the key's); nothing scrolls.
fn a_click_elsewhere_wins(cx: &mut TestAppContext, level: Level) {
    let (pg, b, sel, _, y) = clipped_by_a_click(cx, "elsewhere", level);
    let w = pg.w;
    let refresh = seen(cx, w, "usage-refresh R E F R E S H").expect("REFRESH").center();
    key_then(cx, w, "enter", click_at(refresh));
    assert_eq!(state(cx, w, b), Some("open"), "Enter opened {b:?}");
    assert!(!focused(cx, &pg, b), "the focus on REFRESH, not {sel}");
    assert_eq!(viewport(cx, &pg).1, y, "the click scrolled nothing, the keep neither");
}

#[gpui_kit::test]
fn a_wheel_after_a_key_wins(cx: &mut TestAppContext) {
    the_wheel_wins(cx, Level::Reduced);
}

#[gpui_kit::test]
fn a_wheel_after_a_key_wins_off(cx: &mut TestAppContext) {
    the_wheel_wins(cx, Level::Off);
}

#[gpui_kit::test]
fn a_wheel_after_a_key_wins_full(cx: &mut TestAppContext) {
    the_wheel_wins(cx, Level::Full);
}

#[gpui_kit::test]
fn fold_all_after_a_key_wins(cx: &mut TestAppContext) {
    fold_all_wins(cx, Level::Reduced);
}

#[gpui_kit::test]
fn fold_all_after_a_key_wins_off(cx: &mut TestAppContext) {
    fold_all_wins(cx, Level::Off);
}

#[gpui_kit::test]
fn fold_all_after_a_key_wins_full(cx: &mut TestAppContext) {
    fold_all_wins(cx, Level::Full);
}

#[gpui_kit::test]
fn a_click_after_a_key_wins(cx: &mut TestAppContext) {
    the_click_wins(cx, Level::Reduced);
}

#[gpui_kit::test]
fn a_click_after_a_key_wins_off(cx: &mut TestAppContext) {
    the_click_wins(cx, Level::Off);
}

#[gpui_kit::test]
fn a_click_after_a_key_wins_full(cx: &mut TestAppContext) {
    the_click_wins(cx, Level::Full);
}

#[gpui_kit::test]
fn a_click_elsewhere_after_a_key_wins(cx: &mut TestAppContext) {
    a_click_elsewhere_wins(cx, Level::Reduced);
}

#[gpui_kit::test]
fn a_click_elsewhere_after_a_key_wins_off(cx: &mut TestAppContext) {
    a_click_elsewhere_wins(cx, Level::Off);
}

#[gpui_kit::test]
fn a_click_elsewhere_after_a_key_wins_full(cx: &mut TestAppContext) {
    a_click_elsewhere_wins(cx, Level::Full);
}

#[gpui_kit::test]
fn a_keep_is_spent_by_its_frame(cx: &mut TestAppContext) {
    a_keep_is_spent(cx, Level::Reduced);
}

#[gpui_kit::test]
fn a_keep_is_spent_by_its_frame_off(cx: &mut TestAppContext) {
    a_keep_is_spent(cx, Level::Off);
}

#[gpui_kit::test]
fn a_keep_is_spent_by_its_frame_full(cx: &mut TestAppContext) {
    a_keep_is_spent(cx, Level::Full);
}
