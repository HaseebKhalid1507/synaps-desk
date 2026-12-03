//! Ledger PR B1 (`telemetry-native/mock/NOTES.md`, port spec steps 4 and 6,
//! and what PR A left): the chips, Spend's switch and the Sessions rows
//! answer the keyboard, their focus a 1 px ring that moves nothing.

use gpui_kit::{AppContext as _, Bounds, Pixels, TestAppContext};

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

/// A point `frac` across `chart`'s plot (scrolled into view) and the day
/// under it on the page's one day axis.
fn point_on(
    cx: &mut TestAppContext,
    pg: &super::settings_continuity_tests::Page,
    chart: &str,
    frac: f32,
) -> (gpui_kit::Point<Pixels>, String) {
    let sel = format!("usage-plot {chart}");
    in_view(cx, pg, &sel);
    let at = seen(cx, pg.w, &sel).unwrap_or_else(|| panic!("{chart}: not drawn"));
    let p = gpui_kit::point(at.left() + at.size.width * frac, at.top() + gpui_kit::px(20.));
    let day = pg.view.read_with(cx, |v, _| {
        let days = &v.usage.board.as_ref().unwrap().spend[0].days;
        days[((frac * days.len() as f32) as usize).min(days.len() - 1)].clone()
    });
    (p, day)
}

fn click_on(cx: &mut TestAppContext, w: gpui_kit::AnyWindowHandle, p: gpui_kit::Point<Pixels>) {
    gpui_kit::VisualTestContext::from_window(w, cx).simulate_click(p, gpui_kit::Modifiers::default());
    super::settle(cx, w, 8);
}

fn lock(cx: &mut TestAppContext, pg: &super::settings_continuity_tests::Page) -> Option<String> {
    pg.view.read_with(cx, |v, _| v.usage.lock.clone())
}

/// Where `chart`'s brackets are painted in `color` this frame: their
/// leftmost x (none painted: `None`).
fn brackets(cx: &mut TestAppContext, w: gpui_kit::AnyWindowHandle, chart: &str, color: gpui_kit::Hsla) -> Option<f32> {
    let at = seen(cx, w, &format!("usage-plot {chart}"))?;
    cx.update_window(w, |_, window, _| {
        let s = window.scale_factor();
        window
            .painted_quads()
            .iter()
            .filter(|q| q.background == color.into())
            .map(|q| {
                (
                    q.bounds.origin.x.as_f32() / s,
                    q.bounds.origin.y.as_f32() / s,
                    q.bounds.size.width.as_f32() / s,
                    q.bounds.size.height.as_f32() / s,
                )
            })
            .filter(|(_, _, qw, qh)| {
                ((*qw - 6.).abs() < 0.1 && (*qh - 2.).abs() < 0.1) || ((*qw - 2.).abs() < 0.1 && (*qh - 6.).abs() < 0.1)
            })
            .filter(|(x, y, _, _)| {
                *x >= f32::from(at.left()) - 12.
                    && *x <= f32::from(at.right()) + 12.
                    && *y >= f32::from(at.top()) - 12.
                    && *y <= f32::from(at.bottom()) + 12.
            })
            .map(|q| q.0)
            .reduce(f32::min)
    })
    .unwrap()
}

fn focus_color(cx: &mut TestAppContext) -> gpui_kit::Hsla {
    cx.update(|cx| crate::theme::palette(cx).focus)
}

fn frame_color(cx: &mut TestAppContext) -> gpui_kit::Hsla {
    cx.update(|cx| crate::theme::palette(cx).frame)
}

/// A click on a day locks it across the charts (port spec §3): `focus`
/// brackets land on it in Spend, Tokens and Cache at one x (one day axis,
/// the same gutters), and in both latency charts; each readout says that
/// day. A click on it again releases it; so does Escape.
#[gpui_kit::test]
fn a_day_locks_across_the_charts(cx: &mut TestAppContext) {
    let pg = usage(cx, "b1-lock", 1640.);
    let w = pg.w;
    click(cx, w, "usage-fold-all F O L D   A L L");
    click(cx, w, "usage-fold-all O P E N   A L L");
    let (p, day) = point_on(cx, &pg, "spend", 0.9);
    click_on(cx, w, p);
    assert_eq!(lock(cx, &pg), Some(day.clone()), "the day under the click locked");
    let focus = focus_color(cx);
    // Spend, Tokens and Cache: one plot width (each beside its aside), one
    // day axis: the same x, one line down the page.
    let x = brackets(cx, w, "spend", focus).expect("Spend's brackets");
    for chart in ["prompt", "hit"] {
        in_view(cx, &pg, &format!("usage-plot {chart}"));
        assert_eq!(brackets(cx, w, chart, focus), Some(x), "{chart}: the same day, one line down the page");
    }
    in_view(cx, &pg, "usage-plot ttft");
    assert!(brackets(cx, w, "ttft", focus).is_some() && brackets(cx, w, "total", focus).is_some(), "both latency charts");
    // Each readout says the day.
    let (read, hit) = pg.view.read_with(cx, |v, _| {
        let b = v.usage.board.as_ref().unwrap();
        let i = b.prompt.days.iter().position(|d| *d == day).unwrap();
        (b.prompt.series[0].values[i], b.hit.series[0].values[i])
    });
    let read = read.map(|v| crate::usage::tokens(v as u64)).unwrap_or_else(|| crate::usage::NONE.into());
    assert!(seen(cx, w, &format!("usage-ro prompt cache read={read}")).is_some(), "Tokens: the day's cache read");
    let hit = hit.map(|v| format!("{v:.1} %")).unwrap_or_else(|| crate::usage::NONE.into());
    assert!(seen(cx, w, &format!("usage-ro hit hit rate={hit}")).is_some(), "Cache: the day's hit rate");
    // Again: released.
    let (p, _) = point_on(cx, &pg, "spend", 0.9);
    click_on(cx, w, p);
    assert_eq!(lock(cx, &pg), None, "clicked again: released");
    super::settings_continuity_tests::mouse(cx, w, gpui_kit::point(gpui_kit::px(5.), gpui_kit::px(5.)), false);
    super::settle(cx, w, 8);
    assert_eq!(brackets(cx, w, "spend", focus), None, "no brackets");
    click_on(cx, w, p);
    assert_eq!(lock(cx, &pg), Some(day));
    press(cx, w, "escape");
    assert_eq!(lock(cx, &pg), None, "Escape releases it");
}

/// The pointer's day shows on every chart (light wash, `frame` brackets)
/// and every readout follows it; leaving the plot clears it, back to the
/// lock if there is one.
#[gpui_kit::test]
fn the_pointer_shows_a_day_everywhere(cx: &mut TestAppContext) {
    let pg = usage(cx, "b1-hover", 1640.);
    let w = pg.w;
    let frame = frame_color(cx);
    let (p, day) = point_on(cx, &pg, "spend", 0.5);
    let (read, total) = pg.view.read_with(cx, |v, _| {
        let b = v.usage.board.as_ref().unwrap();
        let i = b.prompt.days.iter().position(|d| *d == day).unwrap();
        (b.prompt.series[0].values[i], b.prompt.series[0].label.clone())
    });
    let read = read.map(|v| crate::usage::tokens(v as u64)).unwrap_or_else(|| crate::usage::NONE.into());
    super::settings_continuity_tests::mouse(cx, w, p, false);
    super::settle(cx, w, 8);
    assert_eq!(pg.view.read_with(cx, |v, _| v.usage_pointed().map(str::to_string)), Some(day.clone()));
    assert!(brackets(cx, w, "spend", frame).is_some(), "grey brackets under the pointer");
    assert!(seen(cx, w, &format!("usage-ro prompt cache read={read}")).is_some(), "Tokens follows the pointer's day");
    super::settings_continuity_tests::mouse(cx, w, gpui_kit::point(gpui_kit::px(5.), gpui_kit::px(5.)), false);
    super::settle(cx, w, 8);
    assert_eq!(pg.view.read_with(cx, |v, _| v.usage_pointed().map(str::to_string)), None, "left: cleared");
    assert!(seen(cx, w, &format!("usage-ro prompt cache read={total}")).is_some(), "Tokens back to the range");
    // Locked elsewhere, the pointer's day wins while it is there; then the lock again.
    let (q, locked) = point_on(cx, &pg, "spend", 0.2);
    click_on(cx, w, q);
    assert_eq!(lock(cx, &pg), Some(locked.clone()));
    let focus = focus_color(cx);
    let (p, _) = point_on(cx, &pg, "spend", 0.5);
    super::settings_continuity_tests::mouse(cx, w, p, false);
    super::settle(cx, w, 8);
    assert!(brackets(cx, w, "spend", frame).is_some() && brackets(cx, w, "spend", focus).is_none(), "the pointer's day shown");
    super::settings_continuity_tests::mouse(cx, w, gpui_kit::point(gpui_kit::px(5.), gpui_kit::px(5.)), false);
    super::settle(cx, w, 8);
    assert!(brackets(cx, w, "spend", focus).is_some(), "left: the lock again");
}

/// Folded, Spend, Tokens, Cache and Latency follow the locked day (its
/// date where the range was); When, Who, Sessions and Data keep the range.
/// Released, each says the range again. At 760 px, where they arrive
/// folded.
#[gpui_kit::test]
fn folded_lines_follow_the_day(cx: &mut TestAppContext) {
    let pg = usage(cx, "b1-fold-day", 760.);
    let w = pg.w;
    assert_eq!(state(cx, w, Band::Tokens), Some("folded"));
    let (p, day) = point_on(cx, &pg, "spend", 0.9);
    click_on(cx, w, p);
    assert_eq!(lock(cx, &pg), Some(day.clone()));
    let label = crate::usage::tracked(&crate::usage::day_label(&day));
    let lines = pg.view.read_with(cx, |v, _| {
        let b = v.usage.board.as_ref().unwrap();
        [Band::Tokens, Band::Cache, Band::Latency].map(|band| b.folded_on(band, &day).unwrap())
    });
    for (band, pairs) in [Band::Tokens, Band::Cache, Band::Latency].into_iter().zip(lines) {
        assert!(seen(cx, w, &format!("usage-line {} @{label}", band.key())).is_some(), "{band:?}: the day's date");
        for x in pairs {
            assert!(seen(cx, w, &format!("usage-line {} {}={}", band.key(), x.key, x.value)).is_some(), "{band:?}: {}={}", x.key, x.value);
        }
    }
    let range = crate::usage::tracked(Range::D30.label());
    for band in [Band::When, Band::Who, Band::Sessions] {
        assert!(seen(cx, w, &format!("usage-line {} @{range}", band.key())).is_some(), "{band:?} keeps the range");
    }
    // Spend folded by hand follows it too.
    in_view(cx, &pg, "usage-fold spend");
    click(cx, w, "usage-fold spend");
    assert!(seen(cx, w, &format!("usage-line spend @{label}")).is_some(), "Spend folded: the day");
    press(cx, w, "escape");
    assert_eq!(lock(cx, &pg), None);
    for band in [Band::Spend, Band::Tokens, Band::Cache, Band::Latency] {
        assert!(seen(cx, w, &format!("usage-line {} @{range}", band.key())).is_some(), "{band:?}: the range again");
    }
}

/// A lock outlives a board that has its day (a refresh) and goes with a
/// board that has not (another range or host).
#[gpui_kit::test]
fn a_lock_goes_with_its_day(cx: &mut TestAppContext) {
    let pg = usage(cx, "b1-lock-board", 1640.);
    let w = pg.w;
    let (p, day) = point_on(cx, &pg, "spend", 0.9);
    click_on(cx, w, p);
    let same = crate::usage::Board::build(&with_nulls(), None, Range::D30, 1_794_654_869_189);
    pg.view.update(cx, |v, cx| v.set_usage_board(std::sync::Arc::new(same), cx));
    super::settle(cx, w, 8);
    assert_eq!(lock(cx, &pg), Some(day.clone()), "its day still there: kept");
    let mut raw = with_nulls();
    for s in raw.spend_host.series.iter_mut().chain(raw.spend_model.series.iter_mut()).chain(raw.spend_role.series.iter_mut()) {
        s.points.retain(|(d, _)| d.as_str() < day.as_str());
    }
    raw.cache.daily.retain(|d| d.day < day);
    raw.latency.daily.retain(|d| d.day < day);
    let gone = crate::usage::Board::build(&raw, None, Range::D30, 1_794_654_869_189);
    pg.view.update(cx, |v, cx| v.set_usage_board(std::sync::Arc::new(gone), cx));
    super::settle(cx, w, 8);
    assert_eq!(lock(cx, &pg), None, "its day gone: released");
}

fn set_limit(cx: &mut TestAppContext, pg: &super::settings_continuity_tests::Page, limit: Option<u32>) {
    pg.view.update(cx, |v, cx| {
        let mut p = v.panels;
        p.usage_limit = limit;
        v.set_panels_pub(p, cx);
        v.views_changed(cx);
    });
    super::settle(cx, pg.w, 8);
}

/// Budget's band (port spec step 6): the month's name, what it has spent
/// against the limit, its state, the pace plot, and the aside's facts (the
/// burn, today so far, the allowance, the projection); with no limit, what
/// it has spent and the projection, and a way to set one.
#[gpui_kit::test]
fn budget_draws_the_month_against_its_limit(cx: &mut TestAppContext) {
    let pg = usage(cx, "b1-budget", 1640.);
    let w = pg.w;
    let m = pg.view.read_with(cx, |v, _| v.usage.board.as_ref().unwrap().month.clone());
    let money = crate::usage::money;
    let (spent, projected) = (m.spent.unwrap(), m.projected.unwrap());
    assert_eq!(state(cx, w, Band::Budget), Some("open"));
    assert!(seen(cx, w, "usage-budget-title N O V E M B E R   B U D G E T").is_some());
    assert!(seen(cx, w, &format!("usage-budget spent={}", money(spent))).is_some(), "the month to date");
    assert!(seen(cx, w, "usage-budget-state no limit set").is_some(), "no limit yet");
    assert!(seen(cx, w, "usage-budget-edit S E T   A   L I M I T").is_some());
    assert!(seen(cx, w, &format!("usage-fact on course for={}", money(projected))).is_some());
    assert!(seen(cx, w, &format!("usage-fact today so far={}", money(m.bricks.last().unwrap().v.unwrap()))).is_some());
    assert!(seen(cx, w, "usage-plot budget").is_some(), "the pace plot");
    let lim = ((spent + projected) / 2.).round() as u32;
    set_limit(cx, &pg, Some(lim));
    let p = m.pace(Some(lim as f64)).unwrap();
    assert!(seen(cx, w, "usage-budget-state on course to go over").is_some());
    assert!(seen(cx, w, &format!("usage-budget limit={}", money(lim as f64))).is_some());
    assert!(seen(cx, w, &format!("usage-fact allowance={}/day", money(p.allowance.unwrap()))).is_some());
    assert!(seen(cx, w, &format!("usage-fact projected={}", money(projected))).is_some());
    let note = format!("{} over · limit hit {}", crate::usage::dollars(projected - lim as f64), p.limit_day.clone().unwrap());
    assert!(seen(cx, w, &format!("usage-fact-note projected={note}")).is_some(), "{note}");
    assert!(seen(cx, w, "usage-budget-edit E D I T   L I M I T").is_some());
    set_limit(cx, &pg, Some((spent / 2.) as u32));
    assert!(seen(cx, w, "usage-budget-state over the limit").is_some());
    set_limit(cx, &pg, Some((projected * 2.) as u32));
    assert!(seen(cx, w, "usage-budget-state under pace").is_some());
    let spare = crate::usage::dollars((projected * 2.).floor() - projected);
    assert!(seen(cx, w, &format!("usage-fact-note on course for={spare} to spare")).is_some(), "{spare}");
}

/// The limit is edited in place on Budget's band: SET A LIMIT opens a
/// field; Enter keeps the dollars typed (`$7,500`), saved to settings.json
/// as `usage_limit` and read back as a relaunch reads it; a figure that is
/// not one is refused and said, the field kept; Escape leaves it as it
/// was; emptied and kept, the limit is unset.
#[gpui_kit::test]
fn the_limit_is_edited_in_place_and_saved(cx: &mut TestAppContext) {
    let pg = usage(cx, "b1-limit", 1640.);
    let w = pg.w;
    let limit = |cx: &mut TestAppContext| pg.view.read_with(cx, |v, _| v.panels.usage_limit);
    click(cx, w, "usage-budget-edit S E T   A   L I M I T");
    assert!(seen(cx, w, "usage-limit-field").is_some(), "the field, in place");
    super::settings_continuity_tests::type_over(cx, w, "$7,500");
    press(cx, w, "enter");
    assert_eq!(limit(cx), Some(7500));
    assert!(seen(cx, w, "usage-limit-field").is_none(), "kept: the field goes");
    super::settings_continuity_tests::saved(cx, &pg);
    let file: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&pg.home.0).unwrap()).unwrap();
    assert_eq!(file["usage_limit"], serde_json::json!(7500));
    assert_eq!(crate::theme::load_panels(&pg.home.0).usage_limit, Some(7500), "read back as a relaunch reads it");
    click(cx, w, "usage-budget-edit E D I T   L I M I T");
    for typed in ["lots", "7,5k", "1.234,56", "7,,500"] {
        super::settings_continuity_tests::type_over(cx, w, typed);
        press(cx, w, "enter");
        assert!(
            seen(cx, w, "usage-limit-field").is_some() && seen(cx, w, "usage-limit-refused").is_some(),
            "{typed}: refused, said, kept open"
        );
        assert_eq!(limit(cx), Some(7500), "{typed}: never another amount");
    }
    super::settings_continuity_tests::saved(cx, &pg);
    assert_eq!(crate::theme::load_panels(&pg.home.0).usage_limit, Some(7500), "nothing else saved");
    press(cx, w, "escape");
    assert!(seen(cx, w, "usage-limit-field").is_none(), "Escape: left");
    assert_eq!(limit(cx), Some(7500), "as it was");
    click(cx, w, "usage-budget-edit E D I T   L I M I T");
    super::settings_continuity_tests::type_over(cx, w, "");
    press(cx, w, "enter");
    assert_eq!(limit(cx), None, "emptied: unset");
    super::settings_continuity_tests::saved(cx, &pg);
    assert_eq!(crate::theme::load_panels(&pg.home.0).usage_limit, None);
}

/// Spend's aside (port spec §2 `spend`): the now figures two across, each
/// over its 14-day strip: spend today, the burn, requests, cache hit, first
/// token, total time, from the summary's `now`. With it, Spend's plot is as
/// wide as Tokens' and Cache's: a locked day is one line down the page.
#[gpui_kit::test]
fn spend_has_the_now_figures(cx: &mut TestAppContext) {
    let pg = usage(cx, "b1-now", 1640.);
    let w = pg.w;
    let now = pg.view.read_with(cx, |v, _| v.usage.board.as_ref().unwrap().now.clone());
    assert_eq!(now.len(), 6, "six figures");
    for f in &now {
        assert!(seen(cx, w, &format!("usage-now {}={}", f.label, f.value)).is_some(), "{}", f.label);
    }
    assert!(seen(cx, w, &format!("usage-now spend today={}", crate::usage::money(2707.9559))).is_some(), "the fixture's spend today");
    assert!(seen(cx, w, "usage-now cache hit=85.0 %").is_some());
    let (spend, prompt, hit) =
        (seen(cx, w, "usage-plot spend").unwrap(), seen(cx, w, "usage-plot prompt").unwrap(), seen(cx, w, "usage-plot hit").unwrap());
    assert_eq!((spend.left(), spend.right()), (prompt.left(), prompt.right()), "Spend's plot as wide as Tokens'");
    assert_eq!((prompt.left(), prompt.right()), (hit.left(), hit.right()));
}

/// The limit's button is a stop, before Accounts' title: Enter opens the
/// field holding the limit (Enter again keeps it as it was), and typing
/// goes to it; Enter keeps the figure and gives the button the focus back,
/// its ring shown; Escape leaves the field the same way, the limit as it
/// was.
#[gpui_kit::test]
fn the_limit_answers_the_keyboard(cx: &mut TestAppContext) {
    let pg = usage(cx, "b1-limit-keys", 1640.);
    let w = pg.w;
    let limit = |cx: &mut TestAppContext| pg.view.read_with(cx, |v, _| v.panels.usage_limit);
    set_limit(cx, &pg, Some(7000));
    click_in_view(cx, &pg, "usage-fold accounts");
    step(cx, &pg, Stop::Limit, true);
    press(cx, w, "enter");
    assert!(seen(cx, w, "usage-limit-field").is_some(), "Enter: the field");
    press(cx, w, "enter");
    assert_eq!(limit(cx), Some(7000), "it held the limit: kept as it was");
    assert!(seen(cx, w, "usage-limit-field").is_none());
    assert_eq!(focused_stop(cx, &pg), Some(Stop::Limit), "the button has the focus back");
    assert!(marked(cx, w, Stop::Limit), "its ring shown");
    press(cx, w, "enter");
    super::settings_continuity_tests::type_over(cx, w, "8k");
    press(cx, w, "enter");
    assert_eq!(limit(cx), Some(8000), "typed into: the field had the keyboard");
    assert_eq!(focused_stop(cx, &pg), Some(Stop::Limit));
    press(cx, w, "enter");
    super::settings_continuity_tests::type_over(cx, w, "9000");
    press(cx, w, "escape");
    assert!(seen(cx, w, "usage-limit-field").is_none(), "Escape: left");
    assert_eq!(limit(cx), Some(8000), "as it was");
    assert_eq!(focused_stop(cx, &pg), Some(Stop::Limit));
    assert!(marked(cx, w, Stop::Limit));
}

/// The distinct tops of `sels` (each drawn), in order.
fn rows_of(cx: &mut TestAppContext, w: gpui_kit::AnyWindowHandle, sels: &[String]) -> Vec<f32> {
    let mut tops: Vec<f32> = sels.iter().map(|s| f32::from(seen(cx, w, s).unwrap_or_else(|| panic!("{s}: not drawn")).top())).collect();
    tops.sort_by(f32::total_cmp);
    tops.dedup_by(|a, b| (*a - *b).abs() < 1.);
    tops
}

/// Spend's now figures and Budget's facts sit in rows, as many across as
/// fit: two across in the aside (the figures in three rows, the facts in
/// two), and under 900 px, where the aside is under the instrument, as
/// many as fit 128 px (the figures in two rows, the facts in one); so an
/// aside is no taller than its rows. Under 900 px Budget's state and limit
/// button sit on its title's row.
#[gpui_kit::test]
fn the_asides_sit_in_rows(cx: &mut TestAppContext) {
    for (pane, figures, facts) in [(1640., 3, 2), (1180., 3, 2), (760., 2, 1)] {
        let pg = usage(cx, &format!("b1-rows-{pane}"), pane);
        let w = pg.w;
        set_limit(cx, &pg, Some(7000));
        let b = pg.view.read_with(cx, |v, _| v.usage.board.clone().unwrap());
        let now: Vec<String> = b.now.iter().map(|f| format!("usage-now {}={}", f.label, f.value)).collect();
        assert_eq!(rows_of(cx, w, &now).len(), figures, "{pane}: the now figures' rows");
        let p = b.month.pace(Some(7000.)).unwrap();
        let money = crate::usage::money;
        let last = if b.month.projected.unwrap() > 7000. { "projected" } else { "on course for" };
        let said = [
            format!("usage-fact burn, last hour={}", b.now[1].value),
            format!("usage-fact today so far={}", money(b.month.bricks.last().unwrap().v.unwrap())),
            format!("usage-fact allowance={}/day", money(p.allowance.unwrap())),
            format!("usage-fact {last}={}", money(b.month.projected.unwrap())),
        ];
        assert_eq!(rows_of(cx, w, &said).len(), facts, "{pane}: the facts' rows");
        if pane < 900. {
            let title = seen(cx, w, "usage-budget-title N O V E M B E R   B U D G E T").unwrap();
            let state = match p.state {
                crate::usage::PaceState::Under => "under pace",
                crate::usage::PaceState::Heading => "on course to go over",
                crate::usage::PaceState::Over => "over the limit",
                crate::usage::PaceState::Unknown => "pace not known",
            };
            for sel in [format!("usage-budget-state {state}"), "usage-limit".into()] {
                let at = seen(cx, w, &sel).unwrap_or_else(|| panic!("{sel}"));
                assert!(at.top() < title.bottom() && title.top() < at.bottom(), "{sel} on the title's row: {at:?} by {title:?}");
            }
        }
    }
}

/// The colour of the 1 px ring painted on `sel`'s own box, if one is.
fn ring_on(cx: &mut TestAppContext, w: gpui_kit::AnyWindowHandle, sel: &str) -> Option<gpui_kit::Hsla> {
    let at = seen(cx, w, sel).unwrap_or_else(|| panic!("{sel}: not drawn"));
    cx.update_window(w, |_, window, _| {
        let s = window.scale_factor();
        let near = |a: f32, b: Pixels| (a / s - f32::from(b)).abs() < 0.5;
        window
            .painted_quads()
            .iter()
            .find(|q| {
                let e = &q.border_widths;
                [e.top, e.right, e.bottom, e.left].iter().all(|x| (x.as_f32() / s - 1.).abs() < 0.01)
                    && near(q.bounds.origin.x.as_f32(), at.origin.x)
                    && near(q.bounds.origin.y.as_f32(), at.origin.y)
                    && near(q.bounds.size.width.as_f32(), at.size.width)
                    && near(q.bounds.size.height.as_f32(), at.size.height)
            })
            .map(|q| q.border_color)
    })
    .unwrap()
}

/// The keyboard's ring stands off what it is on (B1-07): the accent at
/// 60 % over its surface where that reaches the marks' 3:1, else the least
/// mix toward the accent that does, or where the accent itself does not,
/// the least on from it toward the ink; over the canvas (a chip, the
/// switch, a row) and over the limit button's `raised`, in every built-in
/// theme and with custom accents, dark and light. The button's as painted.
#[gpui_kit::test]
fn the_ring_stands_off_its_surface(cx: &mut TestAppContext) {
    use gpui_kit::{Hsla, Rgba};
    let pg = usage(cx, "r2-ring", 1640.);
    let w = pg.w;
    click_in_view(cx, &pg, "usage-fold accounts");
    step(cx, &pg, Stop::Limit, true);
    let hex = |c: Hsla| {
        let c = Rgba::from(c);
        let b = |x: f32| (x * 255.).round() as u32;
        (b(c.r) << 16) | (b(c.g) << 8) | b(c.b)
    };
    let mut cases: Vec<(&str, Option<u32>)> = crate::palettes::THEMES.iter().map(|(n, _)| (*n, None)).collect();
    cases.extend([("nord", Some(0x35c2a0)), ("paper", Some(0xff88aa)), ("night-city", Some(0xffe066))]);
    let mut stepped = Vec::new();
    for (name, accent) in cases {
        cx.update(|cx| {
            let raw = crate::theme::builtin(name).expect("built in").1;
            crate::theme::update(cx, |c| {
                c.theme = name.into();
                c.raw = raw;
                c.accent = accent;
            });
        });
        pg.view.update(cx, |v, cx| v.views_changed(cx));
        super::settle(cx, w, 8);
        let p = cx.update(|cx| crate::theme::palette(cx));
        for (on, what) in [(p.canvas, "canvas"), (p.raised, "raised")] {
            let ring = crate::usage_view::ring_color(&p, on);
            let c = crate::theme::contrast(hex(ring), hex(on));
            assert!(c >= crate::theme::MARK - 1e-6, "{name} {accent:?} over the {what}: {c:.2}");
            // On the line from `a` to `b`: how far along (by the channel
            // that moves most), every channel on it.
            let along = |a: Hsla, b: Hsla| {
                let (a, b, r) = (Rgba::from(a), Rgba::from(b), Rgba::from(ring));
                let ch = [(a.r, b.r, r.r), (a.g, b.g, r.g), (a.b, b.b, r.b)];
                let (a0, b0, r0) = ch.iter().copied().max_by(|x, y| (x.1 - x.0).abs().total_cmp(&(y.1 - y.0).abs())).unwrap();
                let t = (r0 - a0) / (b0 - a0);
                for (x, y, z) in ch {
                    assert!((x + t * (y - x) - z).abs() < 0.01, "{name} {accent:?} over the {what}: the ring off the line, t {t}");
                }
                t
            };
            let at = |a: Hsla, b: Hsla, t: f32| crate::theme::contrast(hex(crate::theme::mix_hsla(a, b, t)), hex(on));
            let mark = crate::theme::MARK;
            if at(on, p.focus, 0.6) >= mark {
                assert!((along(on, p.focus) - 0.6).abs() < 0.01, "{name} {accent:?} over the {what}: 60 % passes, kept");
            } else if at(on, p.focus, 1.) >= mark {
                let t = along(on, p.focus);
                assert!(t > 0.6 && at(on, p.focus, t - 0.015) < mark, "{name} {accent:?} over the {what}: the least that passes: {t}");
                stepped.push((name, accent, what, "toward the accent"));
            } else {
                // The accent itself short of it: on from the accent toward the ink.
                let t = along(p.focus, p.ink);
                assert!(
                    t > 0. && at(p.focus, p.ink, t - 0.015) < mark,
                    "{name} {accent:?} over the {what}: the least past the accent: {t}"
                );
                stepped.push((name, accent, what, "past the accent"));
            }
        }
        let painted = ring_on(cx, w, "usage-limit").unwrap_or_else(|| panic!("{name} {accent:?}: no ring"));
        assert_eq!(painted, crate::usage_view::ring_color(&p, p.raised), "{name} {accent:?}: the button's ring over its own fill");
    }
    println!("RING-STEPPED {stepped:?}");
    assert!(stepped.iter().any(|x| x.0 == "paper"), "paper needs more than 60 %: {stepped:?}");
}

fn fixture_raw() -> crate::usage::Raw {
    let path = format!("{}/fixtures/usage/all.json", env!("CARGO_MANIFEST_DIR"));
    crate::usage::Raw::from_fixture(&serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap()).unwrap()
}

const NOW: i64 = 1_794_654_869_189;

fn set_board(cx: &mut TestAppContext, pg: &super::settings_continuity_tests::Page, b: crate::usage::Board) {
    pg.view.update(cx, |v, cx| {
        v.usage.board = Some(std::sync::Arc::new(b));
        v.views_changed(cx);
    });
    super::settle(cx, pg.w, 8);
}

/// Budget with nothing known of the month (B1-01): a dash for the month,
/// today and the projection, no allowance, its state "pace not known";
/// never $0 and under pace. On the 1st, a month known but no full day to
/// go on (B1-05): no projection, and why.
#[gpui_kit::test]
fn an_unknown_month_reads_as_dashes(cx: &mut TestAppContext) {
    let pg = usage(cx, "r2-unknown-month", 1640.);
    let w = pg.w;
    let mut raw = fixture_raw();
    for s in raw.month.series.iter_mut() {
        for p in s.points.iter_mut().filter(|p| p.0.starts_with("2026-11")) {
            p.1 = None;
        }
    }
    set_board(cx, &pg, crate::usage::Board::build(&raw, None, Range::D30, NOW));
    set_limit(cx, &pg, Some(1000));
    for sel in [
        "usage-budget spent=—",
        "usage-budget-state pace not known",
        "usage-fact today so far=—",
        "usage-fact allowance=—",
        "usage-fact-note allowance=spend not known",
        "usage-fact on course for=—",
        "usage-fact-note on course for=spend not known",
    ] {
        assert!(seen(cx, w, sel).is_some(), "{sel}");
    }
    assert!(seen(cx, w, "usage-budget-state under pace").is_none() && seen(cx, w, "usage-budget spent=$0.00").is_none(), "never $0, under");
    let first = crate::usage::month_from(NOW) + 12 * 3_600_000;
    set_board(cx, &pg, crate::usage::Board::build(&fixture_raw(), None, Range::D30, first));
    for sel in ["usage-budget-state pace not known", "usage-fact on course for=—", "usage-fact-note on course for=no full day yet"] {
        assert!(seen(cx, w, sel).is_some(), "the 1st: {sel}");
    }
}

/// Budget's note says the full days the projection goes on, as many as
/// there are, or why there is none (Shady R2 P3); past the limit the
/// allowance makes no promise.
#[gpui_kit::test]
fn budget_says_what_its_figures_go_on(cx: &mut TestAppContext) {
    let pg = usage(cx, "r3-budget-words", 1640.);
    let w = pg.w;
    let note = |end: &str| {
        format!(
            "usage-note budget=For all hosts, at list price (compaction calls are not in the api-log). A brick is a day, split by host; {end}"
        )
    };
    assert!(seen(cx, w, &note("the projection runs at the last 7 days' pace.")).is_some(), "the 14th: seven full days");
    let day = |d: i64| crate::usage::month_from(NOW) + (d - 1) * 86_400_000 + 17 * 3_600_000;
    set_board(cx, &pg, crate::usage::Board::build(&fixture_raw(), None, Range::D30, day(4)));
    assert!(seen(cx, w, &note("the projection runs at the last 3 days' pace.")).is_some(), "the 4th: three");
    assert!(seen(cx, w, &note("the projection carries the last seven full days on.")).is_none());
    set_board(cx, &pg, crate::usage::Board::build(&fixture_raw(), None, Range::D30, day(1)));
    assert!(seen(cx, w, &note("no full day yet, so no projection.")).is_some(), "the 1st: none");
    // Past the limit: $0 a day, and no promise of ending under it.
    set_board(cx, &pg, crate::usage::Board::build(&fixture_raw(), None, Range::D30, NOW));
    set_limit(cx, &pg, Some(500));
    assert!(seen(cx, w, "usage-budget-state over the limit").is_some());
    assert!(seen(cx, w, "usage-fact allowance=$0.00/day").is_some());
    assert!(seen(cx, w, "usage-fact-note allowance=limit passed").is_some(), "past it");
    assert!(seen(cx, w, "usage-fact-note allowance=to end under the limit").is_none(), "no promise");
    set_limit(cx, &pg, Some(7000));
    assert!(seen(cx, w, "usage-fact-note allowance=to end under the limit").is_some(), "under it, the promise holds");
}

/// Budget's burn is every host's whatever the host chosen (B1-02), as its
/// month is; Spend's is the host's. ALL, then bella, then jade (whose own
/// burn is not known), each the demo's load.
#[gpui_kit::test]
fn budgets_burn_is_every_hosts(cx: &mut TestAppContext) {
    let pg = usage(cx, "r2-burn", 1640.);
    let w = pg.w;
    with_chips(cx, &pg);
    let burn = |v: Option<f64>| v.map_or_else(|| "—".to_string(), |v| format!("{}/h", crate::usage::money(v)));
    let all = burn(fixture_raw().summary.now.burn_rate_per_hour);
    let budget = format!("usage-fact burn, last hour={all}");
    assert!(seen(cx, w, &budget).is_some(), "ALL: {budget}");
    for host in ["bella", "jade"] {
        click(cx, w, &format!("usage-host {}", crate::usage::tracked(host)));
        super::settle(cx, w, 8);
        assert_eq!(pg.view.read_with(cx, |v, _| v.usage.host.clone()).as_deref(), Some(host));
        let path = format!("{}/fixtures/usage/{host}.json", env!("CARGO_MANIFEST_DIR"));
        let own: crate::usage::Raw =
            crate::usage::Raw::from_fixture(&serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap()).unwrap();
        let own = burn(own.summary.now.burn_rate_per_hour);
        assert_ne!(own, all, "{host}: the fixtures tell them apart");
        assert!(seen(cx, w, &format!("usage-now burn={own}")).is_some(), "{host}: Spend's the host's, {own}");
        assert!(seen(cx, w, &budget).is_some(), "{host}: Budget's still every host's, {all}");
    }
}

/// Open, folded and on a day, Cache's hit rate says what is known
/// (B1-04): with no day's counts all known the range's is a dash, open and
/// folded; a day's own rate is that day's.
#[gpui_kit::test]
fn an_unknown_hit_rate_reads_as_a_dash(cx: &mut TestAppContext) {
    let pg = usage(cx, "r2-hit", 1640.);
    let w = pg.w;
    let mut raw = fixture_raw();
    for d in raw.cache.daily.iter_mut() {
        d.read = None;
    }
    let b = crate::usage::Board::build(&raw, None, Range::D30, NOW);
    let last = b.hit.series[0].values.last().copied().flatten().map_or_else(|| "—".to_string(), crate::usage::pct);
    set_board(cx, &pg, b);
    assert!(seen(cx, w, "usage-ro hit hit rate=—").is_some(), "open: the range's a dash");
    assert!(seen(cx, w, &format!("usage-ro hit hit rate={}", crate::usage::pct(0.))).is_none(), "never 0 %");
    point_at_last_day(cx, &pg, "hit");
    assert!(seen(cx, w, &format!("usage-ro hit hit rate={last}")).is_some(), "the day's own: {last}");
    in_view(cx, &pg, "usage-fold cache");
    click(cx, w, "usage-fold cache");
    assert!(seen(cx, w, "usage-line cache hit rate=—").is_some(), "folded: a dash");
}

/// A limit kept by hand is written even where this window had it already
/// (B1-06): another window saved another since; here the same figure is
/// kept, and later an empty field kept unsets it, each what a relaunch
/// reads.
#[gpui_kit::test]
fn a_limit_kept_by_hand_is_written(cx: &mut TestAppContext) {
    use super::settings_continuity_tests::{saved, type_over};
    let pg = usage(cx, "r2-limit-windows", 1640.);
    let w = pg.w;
    let other = |l: Option<u32>| {
        let p = crate::theme::Panels { usage_limit: l, ..Default::default() };
        crate::theme::save_panels(&pg.home.0, p, crate::theme::PanelKeys::changed(Default::default(), p)).unwrap();
    };
    let read = || crate::theme::load_panels(&pg.home.0).usage_limit;
    set_limit(cx, &pg, Some(7000));
    saved(cx, &pg);
    assert_eq!(read(), Some(7000));
    other(Some(9000));
    assert_eq!(read(), Some(9000), "another window's since");
    click(cx, w, "usage-budget-edit E D I T   L I M I T");
    type_over(cx, w, "7000");
    press(cx, w, "enter");
    saved(cx, &pg);
    assert_eq!(read(), Some(7000), "the same figure kept here: written");
    set_limit(cx, &pg, None);
    saved(cx, &pg);
    assert_eq!(read(), None);
    other(Some(9000));
    click(cx, w, "usage-budget-edit S E T   A   L I M I T");
    type_over(cx, w, "");
    press(cx, w, "enter");
    saved(cx, &pg);
    assert_eq!(read(), None, "an empty field kept here: unset");
}

/// Where Spend's allowance rule is painted: its top, in `warn` at 0.75,
/// 1 px tall inside the plot.
fn allowance_rule(cx: &mut TestAppContext, w: gpui_kit::AnyWindowHandle) -> Option<f32> {
    let at = seen(cx, w, "usage-plot spend")?;
    let color = cx.update(|cx| crate::chart::fade(crate::theme::palette(cx).warn_mark, 0.75));
    cx.update_window(w, |_, window, _| {
        let s = window.scale_factor();
        window
            .painted_quads()
            .iter()
            .filter(|q| q.background == color.into() && (q.bounds.size.height.as_f32() / s - 1.).abs() < 0.1)
            .map(|q| (q.bounds.origin.x.as_f32() / s, q.bounds.origin.y.as_f32() / s, q.bounds.size.width.as_f32() / s))
            .find(|(x, y, qw)| {
                *x >= f32::from(at.left()) - 1.
                    && x + qw <= f32::from(at.right()) + 1.
                    && *qw > f32::from(at.size.width) / 2.
                    && *y >= f32::from(at.top())
                    && *y <= f32::from(at.bottom())
            })
            .map(|q| q.1)
    })
    .unwrap()
}

/// Spend rules the allowance a day across (port spec §2 `spend`, B1-08):
/// every host, 7 or 30 days, a limit set; its key above the plot, the rule
/// in it. Not for one host, not over 90 days or all time, not without a
/// limit.
#[gpui_kit::test]
fn spend_rules_the_allowance(cx: &mut TestAppContext) {
    let pg = usage(cx, "r2-allowance", 1640.);
    let w = pg.w;
    with_chips(cx, &pg);
    let m = pg.view.read_with(cx, |v, _| v.usage.board.as_ref().unwrap().month.clone());
    let lim = (m.projected.unwrap() * 2.).round() as u32;
    let a = m.pace(Some(f64::from(lim))).unwrap().allowance.unwrap();
    let key = format!("usage-spend-allowance ALLOWANCE {} A DAY", crate::usage::money(a));
    let shown = |cx: &mut TestAppContext| (seen(cx, w, &key).is_some(), allowance_rule(cx, w).is_some());
    assert_eq!(shown(cx), (false, false), "no limit, no rule");
    set_limit(cx, &pg, Some(lim));
    assert_eq!(shown(cx), (true, true), "{key}");
    click(cx, w, "usage-host B E L L A");
    super::settle(cx, w, 8);
    assert_eq!(shown(cx), (false, false), "one host: none");
    click(cx, w, "usage-host A L L");
    super::settle(cx, w, 8);
    assert_eq!(shown(cx), (true, true), "every host again");
    for (r, want) in [(Range::D90, false), (Range::All, false), (Range::D7, true)] {
        click(cx, w, &format!("usage-range {}", r.label()));
        super::settle(cx, w, 8);
        assert_eq!(shown(cx), (want, want), "{r:?}");
    }
    // An allowance over every bar: the scale reaches it, the rule still in
    // the plot.
    let max = pg.view.read_with(cx, |v, _| v.usage.board.as_ref().unwrap().spend[0].max);
    let lim = (m.spent.unwrap() + max * 2. * m.left()).round() as u32;
    let a = m.pace(Some(f64::from(lim))).unwrap().allowance.unwrap();
    assert!(a > max, "{a} over {max}");
    set_limit(cx, &pg, Some(lim));
    assert!(seen(cx, w, &format!("usage-spend-allowance ALLOWANCE {} A DAY", crate::usage::money(a))).is_some());
    let (plot, y) = (seen(cx, w, "usage-plot spend").unwrap(), allowance_rule(cx, w).expect("the rule, over every bar"));
    assert!(y > f32::from(plot.top()) && y < f32::from(plot.top()) + f32::from(plot.size.height) / 4., "near the top: {y} in {plot:?}");
}
