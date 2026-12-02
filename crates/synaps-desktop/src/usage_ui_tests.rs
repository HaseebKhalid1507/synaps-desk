//! Usage as a ledger (`telemetry-native/mock/NOTES.md`, port spec step 3):
//! its bands in a statement's order, folded by the pane's width until one
//! is folded or opened by hand, which wins at every width and is saved;
//! FOLD ALL / OPEN ALL in the header; a 760 px pane under 2,700 px.

use gpui_kit::{AnyWindowHandle, Bounds, Pixels, TestAppContext, VisualTestContext, px, size};

use super::settings_continuity_tests::{Page, click, saved, window};
use super::settle;
use crate::tabs::Kind;
use crate::usage::{Band, Folds};
use crate::usage_view::DRAWN;

/// The demo window with Usage open (the fixtures' board), its pane `pane`
/// px wide.
fn usage(cx: &mut TestAppContext, name: &str, pane: f32) -> Page {
    let pg = window(cx, name, (1440., 900.));
    // The synthetic daemon answers Accounts (the kit's client reaches none).
    pg.view.update(cx, |v, _| v.client = None);
    pg.view.update(cx, |v, cx| v.open_view(Kind::Usage, cx));
    settle(cx, pg.w, 8);
    assert!(pg.view.read_with(cx, |v, _| v.usage.board.is_some()), "the fixtures' board");
    pane_at(cx, &pg, pane);
    pg
}

/// The window resized until Usage's pane is `pane` px wide.
fn pane_at(cx: &mut TestAppContext, pg: &Page, pane: f32) {
    let mut win = pane + 400.;
    let mut got = 0.;
    for _ in 0..6 {
        VisualTestContext::from_window(pg.w, cx).simulate_resize(size(px(win), px(900.)));
        settle(cx, pg.w, 8);
        got = pg.view.read_with(cx, |v, _| v.view_width[crate::views::pane_slot(Kind::Usage)]);
        if (got - pane).abs() < 0.5 {
            return;
        }
        win += pane - got;
    }
    panic!("Usage's pane at {pane} px: {got}");
}

fn seen(cx: &mut TestAppContext, w: AnyWindowHandle, sel: &str) -> Option<Bounds<Pixels>> {
    let key: &'static str = Box::leak(sel.to_owned().into_boxed_str());
    VisualTestContext::from_window(w, cx).debug_bounds(key)
}

/// How `b` is drawn: `open`, `folded`, or not at all.
fn state(cx: &mut TestAppContext, w: AnyWindowHandle, b: Band) -> Option<&'static str> {
    ["open", "folded"].into_iter().find(|s| seen(cx, w, &format!("usage-band {} {s}", b.key())).is_some())
}

/// The bands folded, as drawn.
fn folded(cx: &mut TestAppContext, w: AnyWindowHandle) -> Vec<&'static str> {
    DRAWN.into_iter().filter(|b| state(cx, w, *b) == Some("folded")).map(Band::key).collect()
}

/// The page's height: the header and the column it scrolls.
fn height(cx: &mut TestAppContext, w: AnyWindowHandle) -> f32 {
    let head = seen(cx, w, "usage-header").expect("the header");
    let column = seen(cx, w, "usage-column").expect("the column");
    f32::from(head.size.height + column.size.height)
}

/// Every band drawn, one under the other in a statement's order; at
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

/// Port spec step 3's check: a 760 px pane arrives under 2,700 px with
/// Live's place on the first screen; every band open, it is the whole page
/// again.
#[gpui_kit::test]
fn a_760_pane_arrives_under_2700_px(cx: &mut TestAppContext) {
    let pg = usage(cx, "ledger-height", 760.);
    let w = pg.w;
    let arrives = height(cx, w);
    // Live's place (not drawn until PR B): under Budget and Accounts, where
    // Spend begins; on the first screen.
    let head = seen(cx, w, "usage-header").unwrap();
    let live = seen(cx, w, "usage-band spend open").expect("Spend open");
    let begins = f32::from(live.origin.y - head.origin.y);
    let screen = pg.view.read_with(cx, |v, _| v.height);
    assert!(begins < screen, "Live's place begins at {begins} of a {screen} px window");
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

/// Accounts folded is a line a login, as the table has them, and the
/// API keys.
#[gpui_kit::test]
fn accounts_fold_to_a_line_a_login(cx: &mut TestAppContext) {
    let pg = usage(cx, "ledger-accounts", 760.);
    let w = pg.w;
    assert_eq!(state(cx, w, Band::Accounts), Some("folded"));
    let lines = pg.view.read_with(cx, |v, _| v.accounts.table.as_ref().map(|t| crate::accounts_view::folded(t))).expect("the table");
    assert!(!lines.is_empty());
    for (i, l) in lines.iter().enumerate() {
        assert!(seen(cx, w, &format!("usage-account-line {i} {}", l.what)).is_some(), "login {i}: {}", l.what);
    }
    assert!(seen(cx, w, "usage-accounts").is_none(), "folded: the table is not built");
    click(cx, w, "usage-fold accounts");
    assert!(seen(cx, w, "usage-accounts").is_some() && seen(cx, w, "usage-accounts-folded").is_none());
}
