//! Ledger PR B1 (`telemetry-native/mock/NOTES.md`, port spec steps 4 and 6,
//! and what PR A left): the chips, Spend's switch and the Sessions rows
//! answer the keyboard, their focus a 1 px ring that moves nothing.

use gpui_kit::{Bounds, Pixels, TestAppContext};

use super::keys_tests::press;
use super::settings_continuity_tests::click;
use super::usage_ui_tests::{focused_stop, height, marked, ringed, seen, state, step, stops, underlined, usage, viewport};
use crate::usage::{Band, Range, SpendBy};
use crate::usage_view::Stop;

fn range(cx: &mut TestAppContext, pg: &super::settings_continuity_tests::Page) -> Range {
    pg.view.read_with(cx, |v, _| v.usage.range)
}

/// `sel` scrolled to 40 px under the view's top, then clicked.
fn click_in_view(cx: &mut TestAppContext, pg: &super::settings_continuity_tests::Page, sel: &str) {
    let (view, y) = viewport(cx, pg);
    let at = seen(cx, pg.w, sel).unwrap_or_else(|| panic!("{sel}: not drawn"));
    pg.view.update(cx, |v, cx| {
        v.usage.scroll.set_offset(gpui_kit::point(gpui_kit::px(0.), gpui_kit::px(y + 40.) - (at.top() - view.top())));
        v.views_changed(cx);
    });
    super::settle(cx, pg.w, 8);
    click(cx, pg.w, sel);
}

/// The chips are buttons for the keyboard: Tab and Shift+Tab go from one
/// to the next, Enter or Space picks the one focused. The focus is a 1 px
/// ring (a click shows none); the selection keeps its 2 px underline.
#[gpui_kit::test]
fn chips_answer_the_keyboard(cx: &mut TestAppContext) {
    let pg = usage(cx, "b1-chips", 1640.);
    let w = pg.w;
    click(cx, w, "usage-range 30D");
    assert_eq!(range(cx, &pg), Range::D30, "a click on the chip picked already");
    assert!(!ringed(cx, w, "usage-range 30D"), "a click shows no ring");
    press(cx, w, "tab");
    assert!(ringed(cx, w, "usage-range 90D") && !ringed(cx, w, "usage-range 30D"), "Tab: the next chip, ringed");
    assert!(underlined(cx, w, "usage-range 30D") && !underlined(cx, w, "usage-range 90D"), "the selection keeps its underline");
    press(cx, w, "enter");
    assert_eq!(range(cx, &pg), Range::D90, "Enter picks it");
    assert!(underlined(cx, w, "usage-range 90D") && ringed(cx, w, "usage-range 90D"), "picked, and still focused");
    press(cx, w, "shift-tab");
    press(cx, w, "shift-tab");
    assert!(ringed(cx, w, "usage-range 7D"), "Shift+Tab back");
    press(cx, w, "space");
    assert_eq!(range(cx, &pg), Range::D7, "Space picks it");
    // The hosts: ALL, then each host chip; the last host chip, then the
    // ranges. (The demo's chips, as a live load sets them.)
    let chips = with_chips(cx, &pg);
    assert!(chips.len() >= 2, "the fixtures' hosts: {chips:?}");
    let host = |h: &str| format!("usage-host {}", crate::usage::tracked(h));
    click(cx, w, "usage-host A L L");
    press(cx, w, "tab");
    assert!(ringed(cx, w, &host(&chips[0])), "Tab: the first host");
    press(cx, w, "enter");
    assert_eq!(pg.view.read_with(cx, |v, _| v.usage.host.clone()), Some(chips[0].clone()), "Enter picks the host");
    assert!(ringed(cx, w, &host(&chips[0])), "focused still, once its board lands");
    for h in &chips[1..] {
        press(cx, w, "tab");
        assert!(ringed(cx, w, &host(h)), "Tab: {h}");
    }
    press(cx, w, "tab");
    assert!(ringed(cx, w, "usage-range 7D"), "past the last host, the first range");
    press(cx, w, "shift-tab");
    press(cx, w, "space");
    assert_eq!(pg.view.read_with(cx, |v, _| v.usage.host.clone()), chips.last().cloned(), "Space picks the last host");
}

/// Spend's switch is three buttons for the keyboard, after Spend's title:
/// Enter or Space stacks by the one focused; its pressed bar moves, the
/// ring stays on the focus. In the margin (1,640 px) and as a row (760).
#[gpui_kit::test]
fn the_spend_switch_answers_the_keyboard(cx: &mut TestAppContext) {
    for pane in [1640., 760.] {
        let pg = usage(cx, &format!("b1-switch-{pane}"), pane);
        let w = pg.w;
        let by = |cx: &mut TestAppContext| pg.view.read_with(cx, |v, _| v.usage.by);
        assert_eq!(state(cx, w, Band::Spend), Some("open"), "{pane}: Spend open");
        click(cx, w, "usage-fold spend");
        click(cx, w, "usage-fold spend");
        press(cx, w, "tab");
        assert_eq!(focused_stop(cx, &pg), Some(Stop::By(SpendBy::Host)), "{pane}: after the title, the switch");
        assert!(ringed(cx, w, "spend-by H O S T"), "{pane}: ringed");
        press(cx, w, "tab");
        press(cx, w, "enter");
        assert_eq!(by(cx), SpendBy::Model, "{pane}: Enter stacks by model");
        assert!(ringed(cx, w, "spend-by M O D E L") && !ringed(cx, w, "spend-by H O S T"), "{pane}: the ring on the focus");
        press(cx, w, "tab");
        press(cx, w, "space");
        assert_eq!(by(cx), SpendBy::Role, "{pane}: Space stacks by main and workers");
        for _ in 0..3 {
            press(cx, w, "shift-tab");
        }
        assert_eq!(focused_stop(cx, &pg), Some(Stop::Title(Band::Spend)), "{pane}: back to the title");
        assert!(underlined(cx, w, "usage-fold spend"));
    }
}

/// The Sessions rows are stops after Sessions' title: each takes the ring;
/// Enter on one live on this daemon opens it in a tab, as a click does; on
/// one that is not, nothing.
#[gpui_kit::test]
fn sessions_rows_answer_the_keyboard(cx: &mut TestAppContext) {
    let pg = usage(cx, "b1-rows", 1640.);
    let w = pg.w;
    assert_eq!(state(cx, w, Band::Sessions), Some("open"));
    let id = pg.view.read_with(cx, |v, _| v.usage.board.as_ref().unwrap().sessions[1].id.clone());
    pg.view.update(cx, |v, cx| {
        v.model.sessions.push(synaps_client::SessionMeta { id: id.clone(), ..Default::default() });
        v.views_changed(cx);
    });
    super::settle(cx, w, 8);
    click_in_view(cx, &pg, "usage-fold sessions");
    click_in_view(cx, &pg, "usage-fold sessions");
    let tabs = |cx: &mut TestAppContext| pg.view.read_with(cx, |v, _| v.model.tabs.len());
    let n = tabs(cx);
    step(cx, &pg, Stop::Row(0), false);
    press(cx, w, "enter");
    assert_eq!(tabs(cx), n, "a row not live here: Enter opens nothing");
    step(cx, &pg, Stop::Row(1), false);
    assert!(marked(cx, w, Stop::Row(1)) && !marked(cx, w, Stop::Row(0)));
    press(cx, w, "enter");
    assert!(pg.view.read_with(cx, |v, _| v.model.tabs.find(&id).is_some()), "Enter on a live row: its tab");
}

/// Where everything is on the page: the header's chips as drawn, and each
/// stop in the scroll from the column's top (unscrolled).
fn layout(cx: &mut TestAppContext, pg: &super::settings_continuity_tests::Page, sels: &[String]) -> Vec<Bounds<Pixels>> {
    let (view, y) = viewport(cx, pg);
    sels.iter()
        .map(|s| {
            let b = seen(cx, pg.w, s).unwrap_or_else(|| panic!("{s}: not drawn"));
            if s.starts_with("usage-host") || s.starts_with("usage-range") {
                b
            } else {
                Bounds { origin: gpui_kit::point(b.origin.x, b.origin.y - view.top() - gpui_kit::px(y)), size: b.size }
            }
        })
        .collect()
}

/// The board's hosts as the host chips, as a live load sets them (the
/// demo's loads do not).
fn with_chips(cx: &mut TestAppContext, pg: &super::settings_continuity_tests::Page) -> Vec<String> {
    pg.view.update(cx, |v, cx| {
        v.usage.chips = v.usage.board.as_ref().unwrap().hosts.clone();
        v.views_changed(cx);
    });
    super::settle(cx, pg.w, 8);
    pg.view.read_with(cx, |v, _| v.usage.chips.clone())
}

fn chip_sels(cx: &mut TestAppContext, pg: &super::settings_continuity_tests::Page) -> Vec<String> {
    let chips = with_chips(cx, pg);
    std::iter::once("usage-host A L L".to_string())
        .chain(chips.iter().map(|h| format!("usage-host {}", crate::usage::tracked(h))))
        .chain(Range::ALL.map(|r| format!("usage-range {}", r.label())))
        .collect()
}

/// The keyboard's ring moves nothing: with each chip, switch button and
/// row focused in turn from the keyboard, every one of them is where it
/// was with none focused, the same size, and the page as tall; at 760 px
/// (Sessions opened by hand) and 1,640.
#[gpui_kit::test]
fn the_focus_ring_moves_nothing(cx: &mut TestAppContext) {
    for pane in [760., 1640.] {
        let pg = usage(cx, &format!("b1-still-{pane}"), pane);
        let w = pg.w;
        if state(cx, w, Band::Sessions) == Some("folded") {
            click(cx, w, "usage-fold sessions");
        }
        let chips = chip_sels(cx, &pg);
        let inner: Vec<String> = stops(cx, w).into_iter().filter(|s| !matches!(s, Stop::Title(_))).map(Stop::sel).collect();
        let sels: Vec<String> = chips.iter().chain(&inner).cloned().collect();
        let (was, tall) = (layout(cx, &pg, &sels), height(cx, w));
        // The chips from the keyboard: ALL clicked (no ring), then Tab
        // to each, and back to ALL.
        click(cx, w, "usage-host A L L");
        assert!(!ringed(cx, w, &chips[0]), "{pane}: a click shows no ring");
        let forth = chips[1..].iter().map(|c| (c, "tab"));
        let back = chips[..chips.len() - 1].iter().rev().map(|c| (c, "shift-tab"));
        for (c, key) in forth.chain(back) {
            press(cx, w, key);
            assert!(ringed(cx, w, c), "{pane}: {c} ringed");
            assert_eq!(layout(cx, &pg, &sels), was, "{pane}: {c} focused, nothing moved");
            assert_eq!(height(cx, w), tall, "{pane}: as tall");
        }
        // The switch and the rows, from Spend's title on.
        click(cx, w, "usage-fold spend");
        click(cx, w, "usage-fold spend");
        let mut n = 0;
        while n < inner.len() {
            let next = super::usage_ui_tests::neighbour(cx, &pg, false);
            step(cx, &pg, next, false);
            if !matches!(next, Stop::Title(_)) {
                n += 1;
                assert_eq!(layout(cx, &pg, &sels), was, "{pane}: {next:?} focused, nothing moved");
                assert_eq!(height(cx, w), tall, "{pane}: as tall");
            }
        }
    }
}

/// The fixture with explicit nulls: avante's last day of spend, every day
/// of jade's, and the last cache day's read.
fn with_nulls() -> crate::usage::Raw {
    let path = format!("{}/fixtures/usage/all.json", env!("CARGO_MANIFEST_DIR"));
    let mut v: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    for s in v["spend_host"]["series"].as_array_mut().unwrap() {
        let key = s["key"].as_str().unwrap().to_string();
        let points = s["points"].as_array_mut().unwrap();
        match key.as_str() {
            "avante" => points.last_mut().unwrap()[1] = serde_json::Value::Null,
            "jade" => points.iter_mut().for_each(|p| p[1] = serde_json::Value::Null),
            _ => {}
        }
    }
    v["cache"]["daily"].as_array_mut().unwrap().last_mut().unwrap()["read"] = serde_json::Value::Null;
    crate::usage::Raw::from_fixture(&v).unwrap()
}

/// `sel` scrolled to 40 px under the view's top.
fn in_view(cx: &mut TestAppContext, pg: &super::settings_continuity_tests::Page, sel: &str) {
    let (view, y) = viewport(cx, pg);
    let at = seen(cx, pg.w, sel).unwrap_or_else(|| panic!("{sel}: not drawn"));
    pg.view.update(cx, |v, cx| {
        v.usage.scroll.set_offset(gpui_kit::point(gpui_kit::px(0.), gpui_kit::px(y + 40.) - (at.top() - view.top())));
        v.views_changed(cx);
    });
    super::settle(cx, pg.w, 8);
}

/// The pointer over `chart`'s last day (scrolled into view).
fn point_at_last_day(cx: &mut TestAppContext, pg: &super::settings_continuity_tests::Page, chart: &str) {
    let sel = format!("usage-plot {chart}");
    in_view(cx, pg, &sel);
    let at = seen(cx, pg.w, &sel).unwrap_or_else(|| panic!("{chart}: not drawn"));
    let p = gpui_kit::point(at.right() - gpui_kit::px(2.), at.top() + gpui_kit::px(20.));
    super::settings_continuity_tests::mouse(cx, pg.w, p, false);
    super::settle(cx, pg.w, 8);
}

/// From a raw answer to what is drawn, an explicit null is unknown, never
/// zero: avante's null day reads a dash on Spend's readout (not $0.00),
/// jade, null every day, reads a dash folded and open; the null cache read
/// is a dash on Tokens' readout. What is known still adds up.
#[gpui_kit::test]
fn null_points_read_as_dashes(cx: &mut TestAppContext) {
    let pg = usage(cx, "b1-nulls", 1640.);
    let w = pg.w;
    let board = crate::usage::Board::build(&with_nulls(), None, Range::D30, 1_794_654_869_189);
    let avante: f64 = board.spend[0].series.iter().find(|l| l.key == "avante").unwrap().values.iter().flatten().sum();
    pg.view.update(cx, |v, cx| {
        v.usage.board = Some(std::sync::Arc::new(board));
        v.views_changed(cx);
    });
    super::settle(cx, w, 8);
    assert!(seen(cx, w, "usage-ro spend jade=—").is_some(), "jade's range: nothing known");
    assert!(seen(cx, w, &format!("usage-ro spend avante={}", crate::usage::money(avante))).is_some(), "avante: what is known");
    point_at_last_day(cx, &pg, "spend");
    assert!(seen(cx, w, "usage-ro spend avante=—").is_some(), "avante's null day: a dash");
    assert!(seen(cx, w, "usage-ro spend avante=$0.00").is_none(), "never $0.00");
    assert!(seen(cx, w, "usage-ro spend jade=—").is_some());
    point_at_last_day(cx, &pg, "prompt");
    assert!(seen(cx, w, "usage-ro prompt cache read=—").is_some(), "the null read: a dash");
    assert!(seen(cx, w, "usage-ro prompt cache read=0").is_none());
    in_view(cx, &pg, "usage-fold spend");
    click(cx, w, "usage-fold spend");
    assert!(seen(cx, w, "usage-line spend jade=—").is_some(), "folded: jade a dash");
    assert!(seen(cx, w, "usage-line spend jade=$0.00").is_none());
}
