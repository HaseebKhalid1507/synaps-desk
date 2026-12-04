//! Usage's motion on the beat layer (Ledger animated, `usage-animated/NOTES.md`,
//! PR Anim A): the page drawn once at rest, what moves painted over it by
//! the layer alone, on the layer's own frames. The arrival sweep (#1), the
//! charts' regrow on another range or host (#3), a band opened printed and
//! one folded lit (#11), what a read changed lit (#9) and the refresh comet
//! (#19); each as NOTES says at Full, Reduced and Off; nothing asked at rest.

use std::time::Duration;

use gpui_kit::{AnyWindowHandle, AppContext as _, Hsla, TestAppContext};

use super::settings_continuity_tests::{Page, click, mouse};
use super::usage_ui_tests::{seen, usage_at};
use super::{clocks_to, motion_level, settle};
use crate::motion::{Level, SWEEP_LEVELS, ease, mix};
use crate::usage::Band;
use crate::usage_fx::{FigKey, FxPaint};

const FRAME: Duration = Duration::from_micros(6944);

/// Usage open at `level`, `pane` px wide, its clock pinned, at rest (what
/// its opening played is over), no sessions (no Live glyph beats), the
/// layer's paints logged. The rail is built again without them here, as
/// the app's own changes to the sessions build it (a new generation), not
/// at the next minute's turn mid-test, its rows flipping
/// ([`a_new_minute_through_the_range_is_one_pane_draw`]).
fn page(cx: &mut TestAppContext, name: &str, pane: f32, level: Level) -> Page {
    let pg = usage_at(cx, name, pane, level);
    pg.view.update(cx, |v, cx| {
        v.fx.pin_clock();
        v.model.sessions.clear();
        v.model.rail_gen += 1;
        v.model.view_dirty = true;
        v.views_changed(cx);
    });
    settle(cx, pg.w, 8);
    frames(cx, &pg, 2500);
    pg.view.update(cx, |v, _| *v.fx.usage.log.borrow_mut() = Some(Vec::new()));
    pg
}

/// `ms` of 144 Hz frames: both clocks on a frame at a time, and each frame
/// what was asked for drawn (the app not notified).
fn frames(cx: &mut TestAppContext, pg: &Page, ms: u64) {
    let n = (Duration::from_millis(ms).as_nanos() / FRAME.as_nanos()).max(1);
    for _ in 0..n {
        let at = pg.view.read_with(cx, |v, _| v.fx.clock()) + FRAME;
        clocks_to(cx, &pg.view, at);
        cx.update_window(pg.w, |_, window, cx| window.simulate_next_frame(cx)).expect("the window");
        cx.run_until_parked();
    }
}

/// Usage's pane draws, the app's frames and the layer's paints so far.
fn counts(cx: &mut TestAppContext, pg: &Page) -> (u64, u64, u64) {
    pg.view.read_with(cx, |v, _| (v.usage.pane_draws.get(), v.fx.frames(), v.fx.layer_paints.get()))
}

/// What a count of pane draws says when it is off (Shady #153 R2 P3-02):
/// the deltas since `was` (pane draws, app frames, layer paints, pane
/// draws uncached), the panes' changes still due, and what told the pane
/// or the app to draw, in order ([`crate::wakes`], taken since `was`).
fn why(cx: &mut TestAppContext, pg: &Page, was: (u64, u64, u64, u64)) -> String {
    let (d, a, l) = counts(cx, pg);
    let (u, due, now) = pg.view.read_with(cx, |v, _| (v.fx.pane_uncached.get(), v.fx.panes_still_due(), v.fx.clock()));
    let due: Vec<_> = due.iter().map(|t| t.map(|t| format!("{:+.1} ms", ms_from(now, t)))).collect();
    let notes = crate::wakes::take();
    format!(
        "pane draws +{}, app frames +{}, layer paints +{}, drawn uncached +{}; still due {due:?}\nwhat told it, in order:\n  {}",
        d - was.0,
        a - was.1,
        l - was.2,
        u - was.3,
        notes.join("\n  ")
    )
}

/// `t` against `now`, in ms (after: positive).
fn ms_from(now: std::time::Instant, t: std::time::Instant) -> f32 {
    if t >= now { (t - now).as_secs_f32() * 1e3 } else { -(now - t).as_secs_f32() * 1e3 }
}

/// [`counts`] and the pane's uncached draws, the notes so far let go: what
/// [`why`] counts from.
fn mark(cx: &mut TestAppContext, pg: &Page) -> (u64, u64, u64, u64) {
    crate::wakes::start();
    let (d, a, l) = counts(cx, pg);
    (d, a, l, pg.view.read_with(cx, |v, _| v.fx.pane_uncached.get()))
}

/// What the layer painted since the log was last taken (only paints that
/// painted something of Usage's).
fn taken(cx: &mut TestAppContext, pg: &Page) -> Vec<FxPaint> {
    pg.view.update(cx, |v, _| v.fx.usage.log.borrow_mut().as_mut().map(std::mem::take).unwrap_or_default())
}

/// The frames Usage's motion asked for: at the display's rate, and timers.
fn asked(cx: &mut TestAppContext, pg: &Page) -> (u64, u64) {
    pg.view.read_with(cx, |v, _| (v.fx.usage.asked_frames.get(), v.fx.usage.asked_ticks.get()))
}

fn ms(pg: &Page, cx: &mut TestAppContext, p: &FxPaint, t0: std::time::Instant) -> f32 {
    let _ = (pg, cx);
    p.at.expect("stamped").saturating_duration_since(t0).as_secs_f32() * 1e3
}

fn clock(cx: &mut TestAppContext, pg: &Page) -> std::time::Instant {
    pg.view.read_with(cx, |v, _| v.fx.clock())
}

fn palette(cx: &mut TestAppContext) -> crate::theme::Palette {
    cx.update(|cx| crate::theme::palette(cx))
}

/// `c` lies on the way from `a` to `b` (an opacity of `b` painted on `a`).
fn between(c: Hsla, a: Hsla, b: Hsla) -> bool {
    (0..=200).any(|i| close(c, mix(a, b, i as f32 / 200.)))
}

fn close(a: Hsla, b: Hsla) -> bool {
    let (x, y) = (gpui_kit::Rgba::from(a), gpui_kit::Rgba::from(b));
    (x.r - y.r).abs() < 0.006 && (x.g - y.g).abs() < 0.006 && (x.b - y.b).abs() < 0.006
}

/// The board taken away (the store being read) and drawn so, then the
/// window at rest: what lands next is an arrival.
fn unload(cx: &mut TestAppContext, pg: &Page) -> std::sync::Arc<crate::usage::Board> {
    let b = pg.view.update(cx, |v, cx| {
        let b = v.usage.board.take();
        v.views_changed(cx);
        b
    });
    settle(cx, pg.w, 8);
    frames(cx, pg, 300);
    taken(cx, pg);
    b.expect("a board")
}

fn land(cx: &mut TestAppContext, pg: &Page, b: std::sync::Arc<crate::usage::Board>) {
    pg.view.update(cx, |v, cx| v.set_usage_board(b, cx));
    cx.run_until_parked();
}

/// The bands the sweep crossed, in the order it reached them.
fn swept(log: &[FxPaint]) -> Vec<Band> {
    let mut out = Vec::new();
    for p in log {
        for (b, _) in &p.curtains {
            if !out.contains(b) {
                out.push(*b);
            }
        }
    }
    out
}

/// A band's curtain's left edge in each paint it is in: (ms since `t0`, x).
fn curtain(pg: &Page, cx: &mut TestAppContext, log: &[FxPaint], b: Band, t0: std::time::Instant) -> Vec<(f32, f32)> {
    log.iter().filter_map(|p| p.curtains.iter().find(|c| c.0 == b).map(|c| (ms(pg, cx, p, t0), c.1))).collect()
}

/// The arrival at Full (#1): the page drawn once, whole, and swept on the
/// layer band after band, each 64 ms behind the one above, its curtain
/// drawn back from the left over 440 ms (WRITE) behind a lit head of four
/// 16 px bands (1, .66, .4, .2 of the accent on the canvas) that goes out
/// over 240 ms; only the bands on screen. The charts in a band grow as its
/// front reaches them. One pane draw for all of it; then nothing asked.
#[gpui_kit::test]
fn the_arrival_is_one_pane_draw_and_a_sweep(cx: &mut TestAppContext) {
    let pg = page(cx, "fx-arrival", 1640., Level::Full);
    let board = unload(cx, &pg);
    let (d0, _, l0) = counts(cx, &pg);
    let t0 = clock(cx, &pg);
    land(cx, &pg, board);
    frames(cx, &pg, 2000);
    let (d1, _, l1) = counts(cx, &pg);
    assert_eq!(d1 - d0, 1, "the arrival is the one pane draw that drew the board");
    assert!(l1 - l0 > 100, "the sweep is the layer's frames: {}", l1 - l0);
    let log = taken(cx, &pg);
    let order = swept(&log);
    assert_eq!(order.first(), Some(&Band::Budget), "from the top: {order:?}");
    assert!(order.len() >= 3, "every band on screen: {order:?}");
    assert!(!order.contains(&Band::Data), "a band below the screen is not swept: {order:?}");
    // The first band: covered whole until 50 ms in, then drawn back over
    // 440 ms on WRITE, gone by 490.
    let w = seen(cx, pg.w, "usage-band budget open").map(|b| f32::from(b.size.width)).unwrap();
    let c0 = curtain(&pg, cx, &log, Band::Budget, t0);
    assert!(c0.first().is_some_and(|(t, x)| *t < 10. && *x == 0.), "covered from the first frame: {:?}", c0.first());
    for (t, x) in &c0 {
        let want = w * ease::WRITE.sample(((t - 50.) / 440.).clamp(0., 1.));
        assert!((x - want).abs() <= 2., "budget's curtain at {t:.1} ms: {x} (want {want:.1})");
    }
    assert!(c0.last().is_some_and(|(t, _)| *t <= 491.), "budget's curtain gone by 490 ms: {:?}", c0.last());
    // Each band after: the one above's, 64 ms later.
    for pair in order.windows(2).take(3) {
        let (a, b) = (curtain(&pg, cx, &log, pair[0], t0), curtain(&pg, cx, &log, pair[1], t0));
        let half = |c: &[(f32, f32)]| c.iter().find(|(_, x)| *x >= w / 2.).map(|(t, _)| *t).unwrap();
        let lag = half(&b) - half(&a);
        assert!((lag - 64.).abs() <= 8., "{:?} reaches half 64 ms after {:?}: {lag:.1}", pair[1], pair[0]);
    }
    // The head: four bands of the accent on the canvas, the brightest the
    // front's; gone 240 ms after its band's sweep.
    let p = palette(cx);
    let heads: Vec<_> = log.iter().flat_map(|f| f.heads.iter().filter(|h| h.0 == Band::Budget).map(move |h| (f, h))).collect();
    assert!(!heads.is_empty(), "a lit head");
    for (f, (_, _, c)) in &heads {
        assert!(between(*c, p.canvas, p.focus), "the head is the accent on the canvas: {c:?}");
        assert!(ms(&pg, cx, f, t0) <= 50. + 440. + 241., "the head goes out by 240 ms after: {}", ms(&pg, cx, f, t0));
    }
    // Past its band's sweep the head fades: its front dimmer each frame.
    let front = |f: &FxPaint| f.heads.iter().filter(|h| h.0 == Band::Budget).max_by(|a, b| a.1.total_cmp(&b.1)).map(|h| h.2);
    let out: Vec<_> = heads.iter().filter(|(f, _)| ms(&pg, cx, f, t0) > 50. + 440. + 1.).filter_map(|(f, _)| front(f)).collect();
    assert!(out.len() >= 3, "the head goes out over frames: {}", out.len());
    let k = |c: Hsla| (c.l - p.canvas.l).abs() + (c.h - p.canvas.h).abs() + (c.s - p.canvas.s).abs();
    assert!(out.windows(2).all(|w| k(w[1]) <= k(w[0]) + 1e-4), "dimmer each frame: {out:?}");
    assert!(out.last().is_some_and(|c| k(*c) < k(mix(p.canvas, p.focus, SWEEP_LEVELS[0])) * 0.5), "near gone at its end: {out:?}");
    // The curtain's lip: at its front, the frame on the canvas.
    let lips: Vec<_> = log.iter().flat_map(|f| f.lips.iter().filter(|l| l.0 == Band::Budget)).collect();
    assert!(!lips.is_empty(), "a lip at the curtain's front");
    assert!(lips.iter().all(|l| close(l.2, mix(p.canvas, p.frame, 0.55))), "the lip: the frame on the canvas");
    for f in &log {
        if let (Some(l), Some(c)) = (f.lips.iter().find(|l| l.0 == Band::Budget), f.curtains.iter().find(|c| c.0 == Band::Budget)) {
            assert_eq!(l.1, c.1, "the lip on the curtain's edge");
        }
    }
    let lit = log.iter().find(|f| f.heads.iter().filter(|h| h.0 == Band::Budget).count() == 4).expect("all four bands at once");
    let mut levels: Vec<_> = lit.heads.iter().filter(|h| h.0 == Band::Budget).map(|h| (h.1, h.2)).collect();
    levels.sort_by(|a, b| b.0.total_cmp(&a.0));
    for (i, (_, c)) in levels.iter().enumerate() {
        assert!(close(*c, mix(p.canvas, p.focus, SWEEP_LEVELS[i])), "band {i} of the head at {}: {c:?}", SWEEP_LEVELS[i]);
    }
    // Spend's chart grew behind its front: some of it short mid-sweep,
    // whole once its band's sweep is past.
    let spend: Vec<_> =
        log.iter().filter_map(|f| f.charts.iter().find(|c| c.0 == Band::Spend).map(|c| (ms(&pg, cx, f, t0), c.1))).collect();
    assert!(spend.iter().any(|(_, g)| *g == 0.), "spend's columns from nothing: {spend:?}");
    assert!(spend.windows(2).all(|w| w[1].1 >= w[0].1 - 1e-4), "growing, never back: {spend:?}");
    // At rest: nothing painted, nothing asked.
    let a0 = asked(cx, &pg);
    frames(cx, &pg, 1000);
    assert!(taken(cx, &pg).is_empty(), "nothing painted at rest");
    assert_eq!(asked(cx, &pg), a0, "nothing asked at rest");
}

/// Reduced and Off (#1): no sweep, the page there whole at once; the one
/// pane draw, nothing painted on the layer, nothing asked.
#[gpui_kit::test]
fn the_arrival_reduced_and_off_is_the_page_whole(cx: &mut TestAppContext) {
    for level in [Level::Reduced, Level::Off] {
        let pg = page(cx, &format!("fx-arrival-{level:?}"), 1640., level);
        let board = unload(cx, &pg);
        let (d0, ..) = counts(cx, &pg);
        let a0 = asked(cx, &pg);
        land(cx, &pg, board);
        frames(cx, &pg, 1200);
        assert_eq!(counts(cx, &pg).0 - d0, 1, "{level:?}: one pane draw");
        assert!(taken(cx, &pg).is_empty(), "{level:?}: nothing on the layer");
        assert_eq!(asked(cx, &pg), a0, "{level:?}: nothing asked");
    }
}

/// Another range (#3, the reveal's replacement): the charts on screen
/// draw again from the left on the layer (340 ms across, 40 ms in, each
/// column chasing its height, τ 85 ms); the words do not move (no curtain).
/// One pane draw, the one that drew the new range; then nothing asked.
/// Reduced and Off: the bars at their height at once, nothing painted.
#[gpui_kit::test]
fn another_range_regrows_the_charts_on_the_layer(cx: &mut TestAppContext) {
    for level in [Level::Full, Level::Reduced, Level::Off] {
        let pg = page(cx, &format!("fx-range-{level:?}"), 1640., level);
        let was = mark(cx, &pg);
        let t0 = clock(cx, &pg);
        // Asked of the view as its chip asks (a click's own hover and press
        // draw the pane too, on main as here: not the range's).
        pg.view.update(cx, |v, cx| v.usage_range(crate::usage::Range::D7, cx));
        cx.run_until_parked();
        frames(cx, &pg, 1400);
        // Once on Windows CI (run 47397253212) this was 2, a minute's turn
        // on the wall clock ([`a_new_minute_through_the_range_is_one_pane_draw`]):
        // said with what told the pane to draw, never let go to "at most
        // 2" (Shady #153 R2 P3-02).
        let draws = counts(cx, &pg).0 - was.0;
        let record = why(cx, &pg, was);
        assert_eq!(draws, 1, "{level:?}: the new range is one pane draw\n{record}");
        // The record says it: the range's own word to both panes, then
        // its one draw.
        assert_eq!(record.matches("USAGE PANE DRAWS").count(), 1, "{level:?}: {record}");
        let told = record.find("views_changed (both panes told) at ").expect("the range told the panes");
        assert!(told < record.find("USAGE PANE DRAWS").unwrap(), "{level:?}: told, then drawn: {record}");
        let log = taken(cx, &pg);
        assert!(log.iter().all(|f| f.curtains.is_empty()), "{level:?}: no curtain: the words stay");
        let spend: Vec<_> =
            log.iter().filter_map(|f| f.charts.iter().find(|c| c.0 == Band::Spend).map(|c| (ms(&pg, cx, f, t0), c.1))).collect();
        if level != Level::Full {
            assert!(spend.is_empty(), "{level:?}: at their height at once");
            continue;
        }
        assert!(spend.first().is_some_and(|(_, g)| *g == 0.), "from nothing: {:?}", spend.first());
        assert!(spend.windows(2).all(|w| w[1].1 >= w[0].1 - 1e-4), "growing, never back");
        let last = spend.last().map(|s| s.0).unwrap();
        assert!((600. ..=900.).contains(&last), "40 ms in, 340 across, then each column's chase: done by {last:.0} ms");
        // Only the charts on screen: a growing chart's band below the
        // screen paints nothing.
        let below: Vec<Band> = [Band::Spend, Band::Tokens, Band::Cache, Band::Latency]
            .into_iter()
            .filter(|b| {
                seen(cx, pg.w, &format!("usage-band {} open", b.key())).is_some_and(|r| f32::from(r.origin.y) > super::usage_ui_tests::TALL)
            })
            .collect();
        assert!(!below.is_empty(), "a chart's band below the screen");
        assert!(log.iter().all(|f| f.charts.iter().all(|c| !below.contains(&c.0))), "below the screen: not painted ({below:?})");
        let a0 = asked(cx, &pg);
        frames(cx, &pg, 800);
        assert!(taken(cx, &pg).is_empty(), "nothing painted at rest");
        assert_eq!(asked(cx, &pg), a0, "nothing asked at rest");
    }
}

/// A new minute on the wall clock through the range's frame (the rail
/// writes its ages again, `RailCache::refresh`): still the one pane draw,
/// and the app asks no frame of its own (Shady #153 R2 P3-02). The range
/// test drew the pane twice on Windows CI (run 47397253212), and 9 times
/// in 160 in a 4-at-once loop here, each run within two seconds of a
/// minute's turn: [`page`] cleared the sessions without a new rail
/// generation, so the rail kept their rows until the new minute built it
/// again; that splice flipped the rows at Full (the app's own frames for
/// 260 ms), and the app's frame after the range's drew the pane again to
/// record it ([`an_app_frame_after_the_layers_draws_the_pane_then_records_it`]).
#[gpui_kit::test]
fn a_new_minute_through_the_range_is_one_pane_draw(cx: &mut TestAppContext) {
    let pg = page(cx, "fx-minute", 1640., Level::Full);
    let minute = pg.view.read_with(cx, |v, _| v.rail.minute());
    let was = mark(cx, &pg);
    crate::chrome::WALL_AHEAD.with(|w| w.set(60));
    pg.view.update(cx, |v, cx| v.usage_range(crate::usage::Range::D7, cx));
    cx.run_until_parked();
    frames(cx, &pg, 1400);
    let (d, a, _) = counts(cx, &pg);
    let record = why(cx, &pg, was);
    crate::chrome::WALL_AHEAD.with(|w| w.set(0));
    assert!(pg.view.read_with(cx, |v, _| v.rail.minute()) > minute, "the rail wrote its ages in the new minute");
    assert_eq!(d - was.0, 1, "one pane draw\n{record}");
    assert_eq!(a - was.1, 1, "one app frame, the range's\n{record}");
    assert!(!record.contains("the app asked its next frame"), "{record}");
}

/// The app's frames after the layer's (what the range test's second draw
/// was): the first draws Usage's pane uncached (the layer's frames replayed
/// the app's view: `Motion::pane_cache_holds`), the next draws it once
/// more to record it, and from there it is replayed. One draw more, not
/// one a frame.
#[gpui_kit::test]
fn an_app_frame_after_the_layers_draws_the_pane_then_records_it(cx: &mut TestAppContext) {
    let pg = page(cx, "fx-record", 1640., Level::Full);
    pg.view.update(cx, |v, cx| v.usage_range(crate::usage::Range::D7, cx));
    cx.run_until_parked();
    frames(cx, &pg, 1400);
    let mut seen = Vec::new();
    for _ in 0..3 {
        let was = mark(cx, &pg);
        pg.view.update(cx, |_, cx| cx.notify());
        frames(cx, &pg, 1);
        let (d, a, _) = counts(cx, &pg);
        let u = pg.view.read_with(cx, |v, _| v.fx.pane_uncached.get());
        seen.push((d - was.0, u - was.3, a - was.1));
    }
    assert_eq!(seen, [(1, 1, 1), (1, 0, 1), (0, 0, 1)], "(pane draws, uncached, app frames) per app frame");
}

/// A band opened (#11, printed): its height snaps (its pane draw, at
/// once), then its body is printed from under its title (44 px down at
/// 1,640) to where the next band begins: a canvas cover drawn down on
/// WRITE over 150 + 0.42 ms a pixel of it (190 to 360 ms), a lip of the
/// frame on the canvas at its top; its charts draw from the left 60 ms in.
/// The print draws no pane: Full's draws are Off's (the fold's, and its
/// save's a moment later, as on main). Reduced and Off: open at once,
/// nothing painted. Everything folded first, so Tokens opens on screen; a
/// band opened off screen (Data, under every band open) prints nothing
/// and asks no frame.
#[gpui_kit::test]
fn an_opened_band_is_printed_from_the_top(cx: &mut TestAppContext) {
    let mut draws = Vec::new();
    for level in [Level::Full, Level::Reduced, Level::Off] {
        let pg = page(cx, &format!("fx-print-{level:?}"), 1640., level);
        pg.view.update(cx, |v, cx| v.usage_fold_all(false, cx));
        cx.run_until_parked();
        frames(cx, &pg, 1200);
        taken(cx, &pg);
        let (d0, ..) = counts(cx, &pg);
        let t0 = clock(cx, &pg);
        fold(cx, &pg, Band::Tokens);
        assert_eq!(counts(cx, &pg).0 - d0, 1, "{level:?}: the height snaps, at once");
        frames(cx, &pg, 900);
        draws.push(counts(cx, &pg).0 - d0);
        let log = taken(cx, &pg);
        let prints: Vec<_> =
            log.iter().filter_map(|f| f.prints.iter().find(|x| x.0 == Band::Tokens).map(|x| (ms(&pg, cx, f, t0), x.1, x.2))).collect();
        if level != Level::Full {
            assert!(prints.is_empty() && log.iter().all(|f| f.charts.is_empty()), "{level:?}: at once");
            continue;
        }
        let h = seen(cx, pg.w, "usage-band tokens open").map(|b| f32::from(b.size.height)).unwrap();
        let dur = (150. + (h - 44.) * 0.42).clamp(190., 360.);
        let p = palette(cx);
        assert!(prints.first().is_some_and(|(t, y, _)| *t < 10. && (*y - 44.).abs() < 1.), "from under the title: {:?}", prints.first());
        for (t, y, lip) in &prints {
            let want = 44. + (h - 44.) * ease::WRITE.sample((t / dur).clamp(0., 1.));
            assert!((y - want).abs() <= 2., "the cover's top at {t:.1} ms: {y} (want {want:.1})");
            assert!(close(*lip, mix(p.canvas, p.frame, 0.9)), "the lip: the frame on the canvas");
        }
        assert!(prints.last().is_some_and(|(t, ..)| *t <= dur + 8.), "printed by {dur:.0} ms: {:?}", prints.last());
        // Its chart: nothing grown before 60 ms in, then from the left.
        let charts: Vec<_> =
            log.iter().filter_map(|f| f.charts.iter().find(|c| c.0 == Band::Tokens).map(|c| (ms(&pg, cx, f, t0), c.2))).collect();
        assert!(charts.iter().any(|(t, _)| *t < 50.), "its chart covered from the first frame: {charts:?}");
        assert!(charts.iter().filter(|(t, _)| *t < 60. - 1.).all(|(_, g)| *g == 0.), "nothing grown before 60 ms: {charts:?}");
        assert!(charts.iter().any(|(t, g)| *t < 200. && *g > 0.), "growing from the left: {charts:?}");
        let a0 = asked(cx, &pg);
        frames(cx, &pg, 800);
        assert!(taken(cx, &pg).is_empty() && asked(cx, &pg) == a0, "at rest after");
        // Every band open (FOLD ALL, OPEN ALL), Data (the last) folded,
        // then opened off screen.
        pg.view.update(cx, |v, cx| v.usage_fold_all(false, cx));
        pg.view.update(cx, |v, cx| v.usage_fold_all(false, cx));
        cx.run_until_parked();
        fold(cx, &pg, Band::Data);
        frames(cx, &pg, 1200);
        assert!(!pg.view.read_with(cx, |v, _| v.panels.usage_folds.shut(Band::Spend, false)), "every band open");
        let top = seen(cx, pg.w, "usage-band data folded").map(|b| f32::from(b.origin.y)).unwrap();
        assert!(top > super::usage_ui_tests::TALL, "Data off screen: {top}");
        taken(cx, &pg);
        let a0 = asked(cx, &pg);
        fold(cx, &pg, Band::Data);
        frames(cx, &pg, 900);
        assert!(taken(cx, &pg).iter().all(|f| f.prints.is_empty()), "off screen: nothing printed");
        assert_eq!(asked(cx, &pg), a0, "off screen: no frame asked");
    }
    assert!(draws.windows(2).all(|w| w[0] == w[1]), "the print draws no pane: Full, Reduced, Off {draws:?}");
}

/// `b`'s title pressed: folded or opened (as its click asks; a click's own
/// hover and press draw the pane too, on main as here).
fn fold(cx: &mut TestAppContext, pg: &Page, b: Band) {
    pg.view.update(cx, |v, cx| v.usage_fold(b, false, false, cx));
    cx.run_until_parked();
}

/// The lights of `b`'s figures in a log: key, text, and each paint's k.
fn lights(log: &[FxPaint], b: Band) -> Vec<(FigKey, String, f32, Hsla, Hsla)> {
    log.iter().flat_map(|f| f.lights.iter().filter(|l| l.0.band == b).map(|l| (l.0, l.1.to_string(), l.2, l.3, l.4))).collect()
}

/// A band folded (#11): its line takes the body's place lit (20 ms in),
/// in ink over a faint wash that decays (τ 170 ms at Full, 45 at Reduced),
/// gone under 3 %; Off: nothing. Only the folded line's figures.
#[gpui_kit::test]
fn a_folded_band_lights_its_line(cx: &mut TestAppContext) {
    for (level, tau, gone) in [(Level::Full, 170., 620.), (Level::Reduced, 45., 180.), (Level::Off, 0., 0.)] {
        let pg = page(cx, &format!("fx-foldline-{level:?}"), 1640., level);
        let t0 = clock(cx, &pg);
        click(cx, pg.w, "usage-fold spend");
        frames(cx, &pg, 900);
        let log = taken(cx, &pg);
        let lit = lights(&log, Band::Spend);
        if level == Level::Off {
            assert!(log.is_empty(), "Off: nothing painted");
            continue;
        }
        assert!(!lit.is_empty(), "{level:?}: the line lit");
        assert!(lit.iter().all(|l| l.0.shut), "{level:?}: only the folded line's");
        let total = pg.view.read_with(cx, |v, _| v.usage.board.as_ref().unwrap().folded.spend.last().unwrap().value.clone());
        assert!(lit.iter().any(|l| l.1 == total), "{level:?}: its total among them");
        let p = palette(cx);
        for (f, l) in log.iter().flat_map(|f| f.lights.iter().map(move |l| (f, l))) {
            let t = ms(&pg, cx, f, t0);
            assert!(t >= 20. - 7., "{level:?}: 20 ms in: {t}");
            assert!(t <= gone, "{level:?}: gone by {gone} ms: {t}");
            // On the decay tick: k is what it was at the tick, never more
            // than its time says, nor a tick less.
            let k_now = (-((t - 20.).max(0.)) / tau).exp();
            assert!(l.2 >= k_now - 1e-3 && l.2 <= (-((t - 20. - 34.).max(0.)) / tau).exp() + 1e-3, "{level:?}: k {} at {t:.1}", l.2);
            assert!(l.2 >= 0.03, "{level:?}: gone under 3 %");
            assert!(between(l.3, p.canvas, p.ink), "{level:?}: the wash is ink on the canvas");
        }
    }
}

/// A read that changed what the page shows (#9): what changed is lit at
/// once, in ink over a faint wash, decaying (τ 170 ms Full, 45 Reduced) on
/// the decay tick, a read rippling down the page at most 260 ms (Full);
/// what did not change, nothing. The one pane draw is the read's. Off:
/// nothing. The pointer moving a readout lights nothing.
#[gpui_kit::test]
fn a_read_lights_what_changed(cx: &mut TestAppContext) {
    for (level, gone) in [(Level::Full, 900.), (Level::Reduced, 200.), (Level::Off, 0.)] {
        let pg = page(cx, &format!("fx-read-{level:?}"), 1640., level);
        let mut b = pg.view.read_with(cx, |v, _| (**v.usage.board.as_ref().unwrap()).clone());
        let was = b.now[0].value.clone();
        b.now[0].value = "$987.65".into();
        let (d0, ..) = counts(cx, &pg);
        let (f0, _) = asked(cx, &pg);
        let t0 = clock(cx, &pg);
        land(cx, &pg, std::sync::Arc::new(b));
        frames(cx, &pg, 1000);
        assert_eq!(counts(cx, &pg).0 - d0, 1, "{level:?}: the read's one pane draw");
        let log = taken(cx, &pg);
        let lit: Vec<_> = log.iter().flat_map(|f| f.lights.iter().map(move |l| (f, l))).collect();
        if level == Level::Off {
            assert!(lit.is_empty(), "Off: nothing lit");
            continue;
        }
        assert!(!lit.is_empty(), "{level:?}: what changed lit (it was {was})");
        assert!(
            lit.iter().all(|(_, l)| l.1 == "$987.65"),
            "{level:?}: only what changed: {:?}",
            lit.iter().map(|l| &l.1.1).collect::<Vec<_>>()
        );
        let first = lit.iter().map(|(f, _)| ms(&pg, cx, f, t0)).fold(f32::MAX, f32::min);
        let last = lit.iter().map(|(f, _)| ms(&pg, cx, f, t0)).fold(0., f32::max);
        assert!(first <= if level == Level::Full { 267. } else { 7. }, "{level:?}: lit by its place down the page: {first}");
        if level == Level::Full {
            // Spend's figure is under Budget, Accounts and Live: hundreds
            // of px down, so the ripple reaches it well after the read.
            let top = seen(cx, pg.w, "usage-band spend open").map(|b| f32::from(b.origin.y)).unwrap();
            assert!(top > 300. && first >= 30., "Full: the ripple reaches it {first} ms in ({top} px down)");
        }
        assert!(last - first <= gone, "{level:?}: gone by {gone} ms: {first}..{last}");
        assert_eq!(asked(cx, &pg).0, f0, "{level:?}: a light alone asks no display frame, only the decay tick");
        // The pointer over Spend's plot: its readout shows a day, nothing lit.
        let plot = seen(cx, pg.w, "usage-plot spend").unwrap();
        mouse(cx, pg.w, plot.center(), false);
        frames(cx, &pg, 300);
        let lit: Vec<_> = taken(cx, &pg).into_iter().flat_map(|f| f.lights).map(|l| (l.0, l.1, l.2)).collect();
        assert!(lit.is_empty(), "{level:?}: the pointer lights nothing: {:?}", &lit[..lit.len().min(6)]);
        // A figure lost (a figure become a dash): lit in the warning's colour.
        let mut b = pg.view.read_with(cx, |v, _| (**v.usage.board.as_ref().unwrap()).clone());
        b.now[0].value = crate::usage::NONE.into();
        mouse(cx, pg.w, gpui_kit::point(gpui_kit::px(4.), gpui_kit::px(4.)), false);
        frames(cx, &pg, 1000);
        taken(cx, &pg);
        land(cx, &pg, std::sync::Arc::new(b));
        frames(cx, &pg, 600);
        let p = palette(cx);
        let lost: Vec<_> = taken(cx, &pg).into_iter().flat_map(|f| f.lights).filter(|l| l.1 == crate::usage::NONE).collect();
        assert!(!lost.is_empty(), "{level:?}: a figure lost is lit");
        for l in &lost {
            assert!(between(l.3, p.canvas, p.warn), "{level:?}: its wash the warning on the canvas: {:?}", l.3);
        }
        assert!(close(lost[0].3, mix(p.canvas, p.warn, 0.24 * lost[0].2)), "{level:?}: the warning's wash at 0.24 · k");
    }
}

/// A lit figure's text is laid out once; each frame only its colour
/// changes (no layout per frame).
#[gpui_kit::test]
fn a_lit_figure_is_laid_out_once(cx: &mut TestAppContext) {
    let pg = page(cx, "fx-layout", 1640., Level::Full);
    let n0 = pg.view.read_with(cx, |v, _| v.fx.usage.layouts.get());
    click(cx, pg.w, "usage-fold spend");
    frames(cx, &pg, 700);
    let log = taken(cx, &pg);
    let lit = lights(&log, Band::Spend);
    let figures: std::collections::HashSet<_> = lit.iter().map(|l| l.0).collect();
    let n = pg.view.read_with(cx, |v, _| v.fx.usage.layouts.get()) - n0;
    assert!(log.len() > 5 && !figures.is_empty(), "painted over frames: {} paints, {} figures", log.len(), figures.len());
    assert_eq!(n as usize, figures.len(), "one layout a figure, over {} paints", log.len());
    let colors: std::collections::HashSet<_> = lit.iter().map(|l| format!("{:?}", l.4)).collect();
    assert!(colors.len() > 1 || lit.iter().all(|l| close(l.4, palette(cx).ink)), "its colour changes, or it is ink throughout");
}

/// While the store is read at Full (#19): a comet runs the header's rule,
/// four 20 px bands of the accent on the canvas, a lap every 620 ms; the
/// header says READING. It finishes its lap when the read lands, then
/// nothing. Its frames are the layer's alone: no pane draw, no app frame
/// (the engine draws the layer, not the window's view). Reduced and Off:
/// READING, no comet.
#[gpui_kit::test]
fn the_comet_runs_the_header_while_reading(cx: &mut TestAppContext) {
    for level in [Level::Full, Level::Reduced, Level::Off] {
        let pg = page(cx, &format!("fx-comet-{level:?}"), 1640., level);
        pg.view.update(cx, |v, cx| {
            v.usage.loading = true;
            v.views_changed(cx);
        });
        cx.run_until_parked();
        assert!(seen(cx, pg.w, "usage-refresh R E A D I N G").is_some(), "{level:?}: READING");
        frames(cx, &pg, 50);
        let (d0, a0, l0) = counts(cx, &pg);
        let t0 = clock(cx, &pg);
        frames(cx, &pg, 1000);
        let (d1, a1, l1) = counts(cx, &pg);
        assert_eq!((d1 - d0, a1 - a0), (0, 0), "{level:?}: no pane draw, no app frame while reading");
        let log = taken(cx, &pg);
        if level != Level::Full {
            assert!(log.iter().all(|f| f.comet.is_empty()), "{level:?}: no comet");
            continue;
        }
        assert!(l1 - l0 >= 130, "the layer's frames at the display's rate: {}", l1 - l0);
        let p = palette(cx);
        let w = seen(cx, pg.w, "usage-board").map(|c| f32::from(c.size.width)).unwrap();
        let xs: Vec<_> = log
            .iter()
            .filter_map(|f| {
                f.comet
                    .iter()
                    .map(|c| c.0 + c.1)
                    .fold(None, |m: Option<f32>, r| Some(m.map_or(r, |m| m.max(r))))
                    .map(|x| (ms(&pg, cx, f, t0), x))
            })
            .collect();
        assert!(xs.len() > 100, "a comet each frame: {}", xs.len());
        for f in &log {
            assert!(f.comet.len() <= 4, "four bands at most");
            for (_, bw, c) in &f.comet {
                assert!(*bw <= 20.01, "a band 20 px");
                assert!(between(*c, p.canvas, p.focus), "the accent on the canvas: {c:?}");
            }
        }
        // A lap every 620 ms across the column and 80 px past it.
        let wraps = xs.windows(2).filter(|w| w[1].1 < w[0].1 - 100.).count();
        assert!(wraps == 1 || wraps == 2, "about 1.6 laps in a second: {wraps}");
        // Its lead runs (w + 80) px per 620 ms: frame to frame, on the
        // column.
        let speed = (w + 80.) / 620.;
        let on: Vec<_> = xs.iter().filter(|(_, x)| *x > 0. && *x < w - 1.).copied().collect();
        let mut checked = 0;
        for p2 in on.windows(2) {
            let ((t1, x1), (t2, x2)) = (p2[0], p2[1]);
            if t2 - t1 > 1. && t2 - t1 < 10. && x2 > x1 {
                let v = (x2 - x1) / (t2 - t1);
                assert!((v - speed).abs() < 0.03, "a lap a 620 ms: {v} px/ms (want {speed}); {:?}", &on[..on.len().min(8)]);
                checked += 1;
            }
        }
        assert!(checked > 50, "the lead checked: {checked}");
        // The read lands: the lap under way finishes (at the next whole
        // lap from when the read began), then nothing.
        // Where this lap ends: from its last lead on the column.
        let landed = clock(cx, &pg).duration_since(t0).as_secs_f32() * 1e3;
        let (te, xe) = *on.last().expect("a lead");
        let mut end = te + (w + 80. - xe) / speed;
        while end < landed {
            end += 620.;
        }
        assert!(end - landed > 40., "the test lands mid-lap: {landed} .. {end}");
        pg.view.update(cx, |v, cx| {
            v.usage.loading = false;
            v.views_changed(cx);
        });
        cx.run_until_parked();
        frames(cx, &pg, 700);
        let after = taken(cx, &pg);
        let last = after.iter().filter(|f| !f.comet.is_empty()).map(|f| ms(&pg, cx, f, t0)).fold(f32::MIN, f32::max);
        assert!(last + 10. >= end, "the comet runs to its lap's end ({end:.0} ms): its last at {last:.0}");
        let a0 = asked(cx, &pg);
        frames(cx, &pg, 600);
        assert!(taken(cx, &pg).iter().all(|f| f.comet.is_empty()), "then no comet");
        assert_eq!(asked(cx, &pg), a0, "nothing asked after");
    }
}

/// At rest Usage's motion asks for nothing: five seconds, Usage open, its
/// arrival over: no layer frame asked, no timer, nothing painted.
#[gpui_kit::test]
fn usage_at_rest_asks_no_frame(cx: &mut TestAppContext) {
    for level in [Level::Full, Level::Reduced, Level::Off] {
        let pg = page(cx, &format!("fx-rest-{level:?}"), 1640., level);
        let a0 = asked(cx, &pg);
        let (d0, ..) = counts(cx, &pg);
        frames(cx, &pg, 5000);
        assert_eq!(asked(cx, &pg), a0, "{level:?}: nothing asked");
        assert!(taken(cx, &pg).is_empty(), "{level:?}: nothing painted");
        assert_eq!(counts(cx, &pg).0, d0, "{level:?}: no pane draw");
        assert!(pg.view.read_with(cx, |v, _| v.fx.usage_due().is_none()), "{level:?}: no timer of Usage's");
    }
}

/// Every colour the layer paints for Usage is the theme's (its Palette's
/// roles, or one on the canvas): nord, paper, night-city, and night-city
/// with a custom accent.
#[gpui_kit::test]
fn the_layer_paints_the_themes_colours(cx: &mut TestAppContext) {
    let mut plain = None;
    for (theme, accent) in [("nord", None), ("paper", None), ("night-city", None), ("night-city", Some(0x7c_ff_4f))] {
        let pg = page(cx, &format!("fx-theme-{theme}-{accent:?}"), 1640., Level::Reduced);
        themed(cx, pg.w, theme, accent);
        motion_level(cx, &pg.view, Level::Full);
        frames(cx, &pg, 600);
        taken(cx, &pg);
        let p = palette(cx);
        let board = unload(cx, &pg);
        land(cx, &pg, board);
        frames(cx, &pg, 1400);
        click(cx, pg.w, "usage-fold spend");
        frames(cx, &pg, 700);
        let log = taken(cx, &pg);
        assert!(log.iter().any(|f| !f.heads.is_empty()) && log.iter().any(|f| !f.lights.is_empty()), "{theme}: swept and lit");
        for f in &log {
            for c in &f.covers {
                assert!(close(*c, p.canvas) || between(*c, p.canvas, p.ink) || between(*c, p.canvas, p.warn), "{theme}: a cover {c:?}");
            }
            for c in f.heads.iter().map(|h| h.2).chain(f.comet.iter().map(|x| x.2)) {
                assert!(between(c, p.canvas, p.focus), "{theme}: the accent {c:?}");
            }
            for (_, _, c) in &f.lips {
                assert!(between(*c, p.canvas, p.frame), "{theme}: a lip {c:?}");
            }
            for l in &f.lights {
                assert!(between(l.3, p.canvas, p.ink) || between(l.3, p.canvas, p.warn), "{theme}: a wash {:?}", l.3);
            }
        }
        // The custom accent is the one painted, not the theme's own.
        match accent {
            None if theme == "night-city" => plain = Some(p.focus),
            Some(_) => assert!(plain.is_some_and(|f| !close(f, p.focus)), "{theme}: the custom accent differs from the theme's"),
            None => {}
        }
    }
}

/// A window a test opens after another (one `App`) takes the launch's
/// theme at once, as the app's start does: no cross-fade from the theme
/// the last one left. Each test window's motion clock is its own and
/// stopped, so a fade begun on one need never move on another; with Usage
/// open, each frame of it notified the pane and the test kit's flush drew
/// it again in the same update, never parking (#153: this file's theme
/// test hung the gates).
#[gpui_kit::test]
fn a_test_window_opens_in_its_theme_at_once(cx: &mut TestAppContext) {
    let pg = page(cx, "fx-launch-theme", 1640., Level::Full);
    let nc = crate::theme::builtin("night-city").expect("a built-in").1;
    let fading = cx.update(|cx| {
        let text = cx.global::<crate::theme::Scheme>().choice.text;
        // Dark to dark at Full: the picker's change cross-fades (no frame
        // drawn here, the fade not yet begun on any clock)...
        crate::theme::apply(crate::theme::Choice { theme: "night-city".into(), raw: nc, accent: None, text }, cx);
        assert!(cx.global::<crate::theme::Scheme>().fading().is_some(), "night-city over nord: a cross-fade");
        // ...and the next test window's launch theme (nord) ends it.
        super::launch_theme(cx, text);
        let fading = cx.global::<crate::theme::Scheme>().fading();
        // Whatever it left, ended before this update's flush draws (else
        // that flush is the hang this test is for, not its failure).
        cx.global::<crate::theme::Scheme>().fade(std::time::Instant::now(), 1.);
        fading
    });
    assert_eq!(fading, None, "a test window opens in its theme at once");
    settle(cx, pg.w, 8);
}

/// The page in `theme` with `accent`, as its picker applies one.
fn themed(cx: &mut TestAppContext, w: AnyWindowHandle, theme: &str, accent: Option<u32>) {
    let raw = crate::theme::builtin(theme).expect("a built-in").1;
    cx.update(|cx| {
        let text = cx.global::<crate::theme::Scheme>().choice.text;
        crate::theme::apply(crate::theme::Choice { theme: theme.into(), raw, accent, text }, cx);
    });
    settle(cx, w, 8);
}

/// FOLD ALL and OPEN ALL are folds by hand like a title's (#11): FOLD ALL
/// lights each folded line, OPEN ALL prints each band opened on screen.
#[gpui_kit::test]
fn fold_all_lights_and_open_all_prints(cx: &mut TestAppContext) {
    let pg = page(cx, "fx-fold-all", 1640., Level::Full);
    pg.view.update(cx, |v, cx| v.usage_fold_all(false, cx));
    cx.run_until_parked();
    frames(cx, &pg, 900);
    let log = taken(cx, &pg);
    for b in [Band::Spend, Band::Tokens] {
        let lit = lights(&log, b);
        assert!(!lit.is_empty() && lit.iter().all(|l| l.0.shut), "FOLD ALL: {b:?}'s line lit");
    }
    assert!(log.iter().all(|f| f.prints.is_empty()), "FOLD ALL prints nothing");
    pg.view.update(cx, |v, cx| v.usage_fold_all(false, cx));
    cx.run_until_parked();
    frames(cx, &pg, 900);
    let log = taken(cx, &pg);
    for b in [Band::Spend, Band::Accounts] {
        assert!(log.iter().any(|f| f.prints.iter().any(|x| x.0 == b)), "OPEN ALL: {b:?} printed");
    }
    assert!(log.iter().all(|f| f.prints.iter().all(|x| x.0 != Band::Data)), "OPEN ALL: a band off screen not printed");
}

/// Usage behind another tab: what it was running paints nothing and asks
/// nothing (the comet of a read under way, at Full).
#[gpui_kit::test]
fn usage_behind_another_tab_asks_nothing(cx: &mut TestAppContext) {
    let pg = page(cx, "fx-hidden", 1640., Level::Full);
    pg.view.update(cx, |v, cx| {
        v.usage.loading = true;
        v.views_changed(cx);
    });
    cx.run_until_parked();
    frames(cx, &pg, 200);
    assert!(taken(cx, &pg).iter().any(|f| !f.comet.is_empty()), "the comet runs");
    pg.view.update(cx, |v, cx| v.open_view(crate::tabs::Kind::Settings, cx));
    cx.run_until_parked();
    frames(cx, &pg, 100);
    taken(cx, &pg);
    let a0 = asked(cx, &pg);
    frames(cx, &pg, 1000);
    assert!(taken(cx, &pg).is_empty(), "behind Settings: nothing painted");
    assert_eq!(asked(cx, &pg), a0, "behind Settings: nothing asked");
}

/// A read under way behind another tab, the level down to Reduced or Off
/// and back to Full there, the read landing there too, then Usage again
/// (Shady #153 R2 P3-01): no lap of the old comet, painted or asked for.
/// Usage's pane never drew while it was hidden, so only the level's change
/// cut the comet (`UsageFx::level_changed`); its render at Full again
/// would have let the old one finish its lap.
#[gpui_kit::test]
fn a_read_landed_behind_another_tab_leaves_no_comet(cx: &mut TestAppContext) {
    for down in [Level::Reduced, Level::Off] {
        let pg = page(cx, &format!("fx-hidden-level-{down:?}"), 1640., Level::Full);
        pg.view.update(cx, |v, cx| {
            v.usage.loading = true;
            v.views_changed(cx);
        });
        cx.run_until_parked();
        frames(cx, &pg, 200);
        assert!(taken(cx, &pg).iter().any(|f| !f.comet.is_empty()), "{down:?}: the comet runs");
        pg.view.update(cx, |v, cx| v.open_view(crate::tabs::Kind::Settings, cx));
        cx.run_until_parked();
        frames(cx, &pg, 100);
        let (d0, ..) = counts(cx, &pg);
        motion_level(cx, &pg.view, down);
        frames(cx, &pg, 150);
        // The read lands behind Settings: its board kept, and fresh (back
        // on Usage, nothing is read again).
        pg.view.update(cx, |v, cx| {
            v.usage.loading = false;
            v.usage.fetched = Some(std::time::Instant::now());
            v.views_changed(cx);
        });
        cx.run_until_parked();
        frames(cx, &pg, 150);
        motion_level(cx, &pg.view, Level::Full);
        // Back mid-lap (a lap is 620 ms; the comet began 830 ms before).
        frames(cx, &pg, 230);
        assert_eq!(counts(cx, &pg).0, d0, "{down:?}: Usage's pane not drawn behind Settings");
        taken(cx, &pg);
        let (f0, _) = asked(cx, &pg);
        pg.view.update(cx, |v, cx| v.open_view(crate::tabs::Kind::Usage, cx));
        cx.run_until_parked();
        frames(cx, &pg, 700);
        assert!(counts(cx, &pg).0 > d0, "{down:?}: Usage drawn again");
        let log = taken(cx, &pg);
        assert!(log.iter().all(|f| f.comet.is_empty()), "{down:?}: no lap of the old comet");
        assert_eq!(asked(cx, &pg).0, f0, "{down:?}: no frame asked for one");
    }
}

/// The stagger stops at the ninth band (#1): with every band folded ten
/// or more are on screen, and the tenth on start with the ninth.
#[gpui_kit::test]
fn the_tenth_band_on_sweeps_with_the_ninth(cx: &mut TestAppContext) {
    let pg = page(cx, "fx-stagger-cap", 1640., Level::Full);
    pg.view.update(cx, |v, cx| v.usage_fold_all(false, cx));
    cx.run_until_parked();
    frames(cx, &pg, 900);
    let board = unload(cx, &pg);
    let t0 = clock(cx, &pg);
    land(cx, &pg, board);
    frames(cx, &pg, 2000);
    let log = taken(cx, &pg);
    let order = swept(&log);
    assert!(order.len() >= 10, "ten bands on screen: {order:?}");
    // When each band's curtain first moves off its left edge.
    let starts: Vec<f32> = order
        .iter()
        .map(|b| curtain(&pg, cx, &log, *b, t0).into_iter().find(|(_, x)| *x > 0.).map(|(t, _)| t).expect("drawn back"))
        .collect();
    for k in 1..8 {
        let lag = starts[k] - starts[k - 1];
        assert!((lag - 64.).abs() <= 8., "band {k} 64 ms after the one above: {lag:.1} ({starts:?})");
    }
    for k in 9..order.len() {
        assert!((starts[k] - starts[8]).abs() <= 1., "band {k} starts with the ninth: {starts:?}");
    }
}

/// A light steps on the decay tick (33 ms), not each frame: with the
/// comet driving frames at the display's rate, a folded line's light holds
/// its k from one tick to the next.
#[gpui_kit::test]
fn a_light_steps_on_the_decay_tick(cx: &mut TestAppContext) {
    let pg = page(cx, "fx-light-tick", 1640., Level::Full);
    pg.view.update(cx, |v, cx| {
        v.usage.loading = true;
        v.views_changed(cx);
    });
    cx.run_until_parked();
    frames(cx, &pg, 100);
    taken(cx, &pg);
    fold(cx, &pg, Band::Spend);
    frames(cx, &pg, 400);
    let log = taken(cx, &pg);
    let key = lights(&log, Band::Spend).first().map(|l| l.0).expect("the line lit");
    let ks: Vec<f32> = log.iter().filter_map(|f| f.lights.iter().find(|l| l.0 == key).map(|l| l.2)).collect();
    let mut steps = ks.clone();
    steps.dedup();
    assert!(ks.len() >= 40, "painted each frame (the comet's): {}", ks.len());
    assert!(steps.len() <= 400 / 33 + 2, "{} paints, {} values of k: on the tick only", ks.len(), steps.len());
}

/// Off while effects run is a cut (NOTES: "every change is a cut"; #153
/// R2, Shady P2-01): the arrival's sweep let go mid-band and a folded
/// line's light with it, nothing painted or asked while Off, and back at
/// Full well inside their time neither resumes: the page static, nothing
/// asked.
#[gpui_kit::test]
fn off_mid_effect_cuts_it(cx: &mut TestAppContext) {
    let pg = page(cx, "fx-off-mid", 1640., Level::Full);
    let board = unload(cx, &pg);
    land(cx, &pg, board);
    frames(cx, &pg, 120);
    fold(cx, &pg, Band::Spend);
    frames(cx, &pg, 30);
    let log = taken(cx, &pg);
    assert!(log.iter().any(|f| !f.curtains.is_empty()), "the sweep under way");
    assert!(!lights(&log, Band::Spend).is_empty(), "the folded line lit");
    motion_level(cx, &pg.view, Level::Off);
    frames(cx, &pg, 50);
    taken(cx, &pg);
    let a0 = asked(cx, &pg);
    frames(cx, &pg, 20);
    assert!(taken(cx, &pg).is_empty(), "Off: nothing painted");
    assert_eq!(asked(cx, &pg), a0, "Off: nothing asked");
    // Back at Full 220 ms in: the sweep had more than half a second to run.
    motion_level(cx, &pg.view, Level::Full);
    frames(cx, &pg, 100);
    assert!(taken(cx, &pg).is_empty(), "back at Full: nothing resumed");
    assert_eq!(asked(cx, &pg), a0, "back at Full: nothing asked");
}

/// The board the page shows, to change and land.
fn board(cx: &mut TestAppContext, pg: &Page) -> crate::usage::Board {
    pg.view.read_with(cx, |v, _| (**v.usage.board.as_ref().unwrap()).clone())
}

/// What one layer paint painted that moves (not a light).
fn moving(f: &FxPaint) -> bool {
    !(f.curtains.is_empty() && f.heads.is_empty() && f.charts.is_empty() && f.prints.is_empty() && f.comet.is_empty())
}

/// Full to Reduced while the motion runs (#153 R2, Shady P2-01): what
/// Reduced forbids ends at once (the sweep, the regrow, a print, the
/// comet): nothing of it painted after, no display-rate frame asked.
#[gpui_kit::test]
fn reduced_mid_effect_ends_the_motion(cx: &mut TestAppContext) {
    for case in ["arrival", "regrow", "print", "comet"] {
        let pg = page(cx, &format!("fx-reduced-mid-{case}"), 1640., Level::Full);
        match case {
            "arrival" => {
                let board = unload(cx, &pg);
                land(cx, &pg, board);
            }
            "regrow" => pg.view.update(cx, |v, cx| v.usage_range(crate::usage::Range::D7, cx)),
            "print" => {
                pg.view.update(cx, |v, cx| v.usage_fold_all(false, cx));
                cx.run_until_parked();
                frames(cx, &pg, 1200);
                taken(cx, &pg);
                fold(cx, &pg, Band::Tokens);
            }
            _ => pg.view.update(cx, |v, cx| {
                v.usage.loading = true;
                v.views_changed(cx);
            }),
        }
        cx.run_until_parked();
        frames(cx, &pg, 100);
        assert!(taken(cx, &pg).iter().any(moving), "{case}: under way");
        let (f0, _) = asked(cx, &pg);
        motion_level(cx, &pg.view, Level::Reduced);
        frames(cx, &pg, 400);
        assert!(!taken(cx, &pg).iter().any(moving), "{case}: Reduced: ended at once");
        assert_eq!(asked(cx, &pg).0, f0, "{case}: Reduced: no display-rate frame asked");
    }
}

/// A read lit at Full, then Reduced before its light is out (#153 R2,
/// Shady P2-01): the light keeps to Reduced, lit at once (no ripple still
/// to come down the page) and on Reduced's τ, out within 200 ms; Full's
/// reaches Spend 30 ms and more after the read and holds 600.
#[gpui_kit::test]
fn reduced_mid_light_goes_on_reduced_time(cx: &mut TestAppContext) {
    let pg = page(cx, "fx-reduced-light", 1640., Level::Full);
    let mut b = board(cx, &pg);
    b.now[0].value = "$987.65".into();
    land(cx, &pg, std::sync::Arc::new(b));
    motion_level(cx, &pg.view, Level::Reduced);
    let t0 = clock(cx, &pg);
    frames(cx, &pg, 1000);
    let lit: Vec<f32> = taken(cx, &pg).iter().filter(|f| !f.lights.is_empty()).map(|f| ms(&pg, cx, f, t0)).collect();
    assert!(!lit.is_empty(), "still lit at Reduced");
    assert!(lit[0] <= 7., "at once, no ripple: {lit:?}");
    assert!(lit.iter().all(|t| *t <= 200.), "on Reduced's τ, out by 200 ms: {lit:?}");
}

/// A fold and a change of level in the one frame (#153 R2, Shady P2-01):
/// the folded line's light, queued for the pane's draw, keeps to the new
/// level. Off lights nothing, then or back at Full; Reduced lights it on
/// Reduced's τ.
#[gpui_kit::test]
fn a_fold_queued_keeps_to_the_new_level(cx: &mut TestAppContext) {
    for level in [Level::Off, Level::Reduced] {
        let pg = page(cx, &format!("fx-fold-level-{level:?}"), 1640., Level::Full);
        let t0 = clock(cx, &pg);
        pg.view.update(cx, |v, cx| {
            v.usage_fold(Band::Spend, false, false, cx);
            cx.set_global(crate::motion::Setting { level: Some(level), lock: None });
            Level::apply(cx);
        });
        cx.run_until_parked();
        frames(cx, &pg, 100);
        if level == Level::Off {
            motion_level(cx, &pg.view, Level::Full);
        }
        frames(cx, &pg, 800);
        let log = taken(cx, &pg);
        let lit: Vec<f32> = log.iter().filter(|f| f.lights.iter().any(|l| l.0.band == Band::Spend)).map(|f| ms(&pg, cx, f, t0)).collect();
        if level == Level::Off {
            assert!(lit.is_empty(), "Off: nothing lit, then or back at Full: {lit:?}");
            continue;
        }
        assert!(!lit.is_empty(), "{level:?}: the line lit");
        assert!(lit.iter().all(|t| *t <= 20. + 200.), "{level:?}: on its τ, out by 220 ms: {lit:?}");
    }
}

/// A figure out of sight changes (#153 R2, Shady P2-02): its light paints
/// nothing and asks for nothing, no tick and no frame, whether it is below
/// the screen when the read lands or scrolled off while lit.
#[gpui_kit::test]
fn a_light_out_of_sight_asks_nothing(cx: &mut TestAppContext) {
    use super::usage_ui_tests::viewport;
    let pg = page(cx, "fx-light-unseen", 1640., Level::Full);
    let (view, _) = viewport(cx, &pg);
    let rows = seen(cx, pg.w, "usage-band sessions open").expect("Sessions open");
    assert!(rows.top() > view.bottom(), "Sessions below the screen: {rows:?} under {view:?}");
    // A session's requests, alone, changed by a read.
    let mut b = board(cx, &pg);
    let r = b.sessions.first_mut().expect("a session");
    r.requests = Some(r.requests.unwrap_or(0) + 1);
    let a0 = asked(cx, &pg);
    land(cx, &pg, std::sync::Arc::new(b));
    frames(cx, &pg, 1000);
    assert!(taken(cx, &pg).iter().all(|f| f.lights.is_empty()), "below the screen: nothing lit");
    assert_eq!(asked(cx, &pg), a0, "below the screen: nothing asked");
    // Spend's figure lit in view, then the page scrolled to its end.
    let mut b = board(cx, &pg);
    b.now[0].value = "$987.65".into();
    land(cx, &pg, std::sync::Arc::new(b));
    frames(cx, &pg, 300);
    assert!(taken(cx, &pg).iter().any(|f| !f.lights.is_empty()), "lit in view");
    pg.view.update(cx, |v, cx| {
        let end = v.usage.scroll.max_offset().y;
        v.usage.scroll.set_offset(gpui_kit::point(gpui_kit::px(0.), -end));
        v.views_changed(cx);
    });
    settle(cx, pg.w, 8);
    let (view, _) = viewport(cx, &pg);
    let spend = seen(cx, pg.w, "usage-band spend open").expect("Spend open");
    assert!(spend.bottom() < view.top(), "Spend scrolled off: {spend:?} over {view:?}");
    taken(cx, &pg);
    let a0 = asked(cx, &pg);
    frames(cx, &pg, 600);
    assert!(taken(cx, &pg).iter().all(|f| f.lights.is_empty()), "scrolled off: nothing lit");
    assert_eq!(asked(cx, &pg), a0, "scrolled off: nothing asked");
}
