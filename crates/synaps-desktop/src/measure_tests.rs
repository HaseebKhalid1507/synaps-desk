//! The measuring harness ([`crate::measure`], `--features measure`): its
//! own tests, and main's timing baseline.
//!
//! The tests: a draw's renders told view by view and path by path (a
//! replay, the app's frame, a view pane drawn fresh uncached in the app's
//! layout or cached in its deferred draw, Live now notified), another
//! window's draws left out, and a join that fails, saying why, on every
//! note or draw it can't account for. GPUI's trace of draws is the
//! process's: run them one at a time (`--test-threads=1`), as CI does.
//!
//! The baseline (`base_test_text`, `base_real_text`; ignored: a release
//! binary under a timing policy runs it): Usage at rest and its comet
//! (frames where only the beat layer draws), a long dense transcript and
//! the same session short (the control), in blocks of 50 steps alternating
//! between windows, the first block of each a warm-up. Each draw is kept
//! (`FRAME|` rows: every part of it, its renders); each population's rows
//! (`BASE|`) and its slowest draws (`SLOW|`) are from those.

use std::time::Duration;

use gpui_kit::{AnyWindowHandle, AppContext as _, DrawPhases, Entity, FrameTiming, TestAppContext, WindowId};
use serde_json::{Value, json};

use super::answer_tests::{attachment, land, open, play};
use super::usage_ui_tests::usage_at;
use super::{clocks_to, motion_level, settle};
use crate::app::AppView;
use crate::measure::{self, Counts, Drawn, Entry, Joined, Note, What};
use crate::motion::Level;
use crate::tabs::Kind;

const FRAME: Duration = Duration::from_micros(6944);

/// GPUI's record of each window draw (its profiler's trace), the draws
/// since the last look. The trace is the process's, and window ids are
/// each app's: a test drawing at the same time adds draws under the same
/// id, which the histogram check in [`block`] catches. These tests run
/// one at a time (CI's `--test-threads=1`; a timing run, one a process).
struct Draws(gpui_kit::FrameTimingCollector);

impl Draws {
    fn new() -> Self {
        gpui_kit::set_trace_enabled(true);
        Draws(gpui_kit::FrameTimingCollector::new())
    }

    /// Window `w`'s draws since the last look.
    fn take(&mut self, w: AnyWindowHandle) -> Vec<FrameTiming> {
        self.0
            .collect_unseen()
            .into_iter()
            .filter_map(|e| match e {
                gpui_kit::FrameEvent::Draw(t) if t.window_id == w.window_id() => Some(t),
                _ => None,
            })
            .collect()
    }
}

/// How many draws window `w`'s histogram has counted.
fn draw_count(cx: &mut TestAppContext, w: AnyWindowHandle) -> u64 {
    cx.update_window(w, |_, window, _| window.frame_duration_snapshot().draw_duration_histogram.len()).expect("the window")
}

/// `steps` run, window `w`'s draws in them joined to their notes
/// ([`measure::join`]; it fails the test, saying why, on anything it can't
/// account for), GPUI's trace holding every draw its histogram counted.
fn block(cx: &mut TestAppContext, dr: &mut Draws, w: AnyWindowHandle, steps: impl FnOnce(&mut TestAppContext)) -> Joined {
    let n0 = draw_count(cx, w);
    dr.take(w);
    measure::record();
    steps(cx);
    let notes = measure::take();
    let end = measure::counts(w.window_id());
    let draws = dr.take(w);
    assert_eq!(
        draws.len() as u64,
        draw_count(cx, w) - n0,
        "GPUI's trace holds every draw its histogram counted (the trace is the process's: a test drawing at the same time breaks this, so run these tests one at a time, --test-threads=1)"
    );
    measure::join(w.window_id(), draws, &notes, end).unwrap_or_else(|e| panic!("window {:?}: {e}", w.window_id()))
}

struct Win {
    w: AnyWindowHandle,
    view: Entity<AppView>,
    _events: Option<async_channel::Receiver<synaps_client::Event>>,
    _page: Option<super::settings_continuity_tests::Page>,
}

fn shell(cx: &mut TestAppContext, w: AnyWindowHandle) -> Entity<crate::beat::Shell> {
    cx.update_window(w, |root, _, cx| {
        let root = root.downcast::<gpui_kit::base::Root>().unwrap_or_else(|_| panic!("a Base root"));
        root.read(cx).view().clone().downcast::<crate::beat::Shell>().unwrap_or_else(|_| panic!("the app's shell"))
    })
    .expect("the window")
}

/// A frame where only the beat layer is notified: the app's view replays.
fn beat_only(cx: &mut TestAppContext, w: AnyWindowHandle) {
    let beat = shell(cx, w).read_with(cx, |s, _| s.beat());
    beat.update(cx, |_, cx| cx.notify());
    cx.run_until_parked();
}

/// A frame of the app's view (it is notified).
fn app_frame(cx: &mut TestAppContext, view: &Entity<AppView>) {
    view.update(cx, |_, cx| cx.notify());
    cx.run_until_parked();
}

/// A frame where Usage's view pane is notified.
fn pane_frame(cx: &mut TestAppContext, view: &Entity<AppView>) {
    let pane = view.read_with(cx, |v, _| v.pane(Kind::Usage).clone());
    pane.update(cx, |_, cx| cx.notify());
    cx.run_until_parked();
}

/// A frame where Usage's Live now is notified.
fn live_frame(cx: &mut TestAppContext, view: &Entity<AppView>) {
    let live = view.read_with(cx, |v, _| v.usage_live.clone()).expect("Live now (Usage on screen)");
    live.update(cx, |_, cx| cx.notify());
    cx.run_until_parked();
}

/// One 144 Hz frame: both clocks on a frame, what was asked drawn.
fn frame(cx: &mut TestAppContext, w: &Win) {
    let at = w.view.read_with(cx, |v, _| v.fx.clock()) + FRAME;
    clocks_to(cx, &w.view, at);
    cx.update_window(w.w, |_, window, cx| window.simulate_next_frame(cx)).expect("the window");
    cx.run_until_parked();
}

/// Usage in a 1440-wide window at rest (its opening played out: `rest`
/// 144 Hz frames), Full, its clock the test's, no sessions (no Live glyph
/// beats).
fn usage(cx: &mut TestAppContext, name: &str, rest: usize) -> Win {
    let pg = usage_at(cx, name, 1040., Level::Full);
    pg.view.update(cx, |v, cx| {
        v.fx.pin_clock();
        v.model.sessions.clear();
        v.model.rail_gen += 1;
        v.model.view_dirty = true;
        v.views_changed(cx);
    });
    settle(cx, pg.w, 8);
    let w = Win { w: pg.w, view: pg.view.clone(), _events: None, _page: Some(pg) };
    for _ in 0..rest {
        frame(cx, &w);
    }
    w
}

// ── the harness's own tests ───────────────────────────────────────────

/// Each draw's renders, as tags.
fn tags(j: &Joined) -> Vec<String> {
    j.draws.iter().map(|d| d.did.tag()).collect()
}

/// Where in its draw `what` rendered: `Some(None)` before mark A (the
/// root's layout and prepaint), `Some(Some((band, paint)))` in a band.
fn rendered_at(d: &Drawn, what: What) -> Option<Option<(usize, bool)>> {
    d.renders.iter().find(|r| r.0 == what).map(|r| d.band_of(r.1))
}

/// A beat-only frame replays the app's view: nothing of it renders (Live
/// now, the root's, may: its tick), and the join finds each draw's
/// beginning, the app's element and the four marks in order.
#[gpui_kit::test]
fn a_beat_renders_nothing_of_the_app(cx: &mut TestAppContext) {
    let u = usage(cx, "m-beat", 8);
    let mut dr = Draws::new();
    let j = block(cx, &mut dr, u.w, |cx| {
        for _ in 0..3 {
            beat_only(cx, u.w);
        }
    });
    assert_eq!(app_and_pane(&j), vec![[false; 3]; 3], "{:?}", tags(&j));
    gpui_kit::set_trace_enabled(false);
}

/// Each draw's renders of the app's view and its view pane (and whether
/// the pane was drawn uncached).
fn app_and_pane(j: &Joined) -> Vec<[bool; 3]> {
    j.draws.iter().map(|d| [d.did.did(What::App), d.did.did(What::Pane), d.did.did(What::Uncached)]).collect()
}

/// The view pane drawn fresh, by either path, is told from its replay
/// (Shady #159 S3-P2-3). After a replay of the app's view, the app's frame
/// draws the pane uncached: it renders in the app's layout, before mark A,
/// where a comparison of marks A and B misses it. The app's next frame
/// draws it cached, and it renders again, in its deferred draw (A..B): an
/// uncached draw leaves no record to reuse. The next replays it. Notified,
/// the pane renders in its deferred draw again, the app with it (its
/// ancestor). Every render is counted in the draw it happened in.
#[gpui_kit::test]
fn a_fresh_pane_is_told_from_its_replay_in_either_path(cx: &mut TestAppContext) {
    let u = usage(cx, "m-pane", 8);
    let mut dr = Draws::new();
    let j = block(cx, &mut dr, u.w, |cx| {
        beat_only(cx, u.w);
        for _ in 0..3 {
            app_frame(cx, &u.view);
        }
        pane_frame(cx, &u.view);
    });
    let (no, yes) = (false, true);
    assert_eq!(
        app_and_pane(&j),
        [[no, no, no], [yes, yes, yes], [yes, yes, no], [yes, no, no], [yes, yes, no]],
        "a replay; the app's frame, its pane uncached; the next, the pane cached and drawn; the next, replayed; the pane notified: {:?}",
        tags(&j)
    );
    let uncached = &j.draws[1];
    assert_eq!(rendered_at(uncached, What::Pane), Some(None), "the uncached pane renders in the app's layout");
    let at = uncached.renders.iter().find(|r| r.0 == What::Pane).expect("its render").1;
    assert!(at < uncached.marks[0].0, "before mark A's prepaint");
    for i in [2, 4] {
        assert_eq!(
            rendered_at(&j.draws[i], What::Pane),
            Some(Some((0, false))),
            "draw {i}: the cached pane renders in its deferred draw: A..B"
        );
    }
    gpui_kit::set_trace_enabled(false);
}

/// Live now notified renders alone, in its deferred draw: B..C.
#[gpui_kit::test]
fn live_now_notified_renders_in_its_band(cx: &mut TestAppContext) {
    let u = usage(cx, "m-live", 8);
    let mut dr = Draws::new();
    let j = block(cx, &mut dr, u.w, |cx| live_frame(cx, &u.view));
    let d = &j.draws;
    assert_eq!(d.len(), 1);
    assert_eq!([What::App, What::Pane, What::Live].map(|w| d[0].did.of(w)), [0, 0, 1], "{:?}", tags(&j));
    assert_eq!(rendered_at(&j.draws[0], What::Live), Some(Some((1, false))), "Live now renders in B..C");
    gpui_kit::set_trace_enabled(false);
}

/// Another window's draws, drawn inside the measured window's block, are
/// not the measured window's: its notes are left out (and counted), its
/// renders are not this window's. Unfiltered, the measured beats would
/// carry the other window's app frames. (The measured window's own Live
/// now may render on a beat: its tick.)
#[gpui_kit::test]
fn another_windows_draws_are_left_out(cx: &mut TestAppContext) {
    let u = usage(cx, "m-a", 8);
    let v = usage(cx, "m-b", 8);
    let mut dr = Draws::new();
    let v0 = measure::counts(v.w.window_id());
    let j = block(cx, &mut dr, u.w, |cx| {
        for _ in 0..5 {
            beat_only(cx, u.w);
            app_frame(cx, &v.view);
        }
    });
    assert_eq!(j.draws.len(), 5, "the measured window's beats: {:?}", tags(&j));
    assert!(j.draws.iter().all(|d| !d.did.did(What::App) && !d.did.did(What::Pane)), "none of them the app's: {:?}", tags(&j));
    assert!(measure::counts(v.w.window_id()).of(What::App) >= v0.of(What::App) + 5, "the other window's app frames happened");
    // Each of its draws: its beginning, four marks twice, its app's
    // element and the app's render.
    assert!(j.others >= 5 * 11, "the other window's notes, left out: {}", j.others);
    gpui_kit::set_trace_enabled(false);
}

fn timing(w: WindowId, start: std::time::Instant, us: u64) -> FrameTiming {
    FrameTiming {
        window_id: w,
        dirty_at: None,
        invalidations: 1,
        draw_start: start,
        draw_end: start + Duration::from_micros(us),
        refresh_interval: None,
        signal_at: None,
        phases: DrawPhases::default(),
    }
}

/// The notes of a whole draw at `t0` + `us` µs: its beginning (`counts`),
/// the app's element, the marks in order, and `renders`.
fn whole(w: WindowId, t0: std::time::Instant, us: u64, counts: &[u64], renders: &[What]) -> Vec<Entry> {
    let at = |k: u64| t0 + Duration::from_micros(us + k);
    let mut out = vec![Entry { window: w, at: at(0), note: Note::Began(counts_of(counts)) }];
    out.extend(renders.iter().map(|&r| Entry { window: w, at: at(1), note: Note::Rendered(r) }));
    for k in 0..8u8 {
        out.push(Entry { window: w, at: at(2 + u64::from(k)), note: Note::Mark { n: k % 4, paint: k >= 4 } });
    }
    out.push(Entry { window: w, at: at(9), note: Note::App { prepaint: 1, paint: 1 } });
    out
}

fn counts_of(c: &[u64]) -> Counts {
    Counts::from_slice(c)
}

/// The join accounts for every note and every draw, or fails saying what
/// it couldn't: a note in no draw, a draw without its beginning or with
/// two, marks out of order, renders its notes don't match, a count gone
/// back, another window's draw.
#[test]
fn the_join_fails_loudly() {
    let (w, x) = (WindowId::from(1u64), WindowId::from(2u64));
    let t0 = std::time::Instant::now();
    let draws = || vec![timing(w, t0, 20), timing(w, t0 + Duration::from_micros(100), 20)];
    let good = || {
        let mut n = whole(w, t0, 0, &[0], &[What::App]);
        n.extend(whole(w, t0, 100, &[1], &[]));
        n.extend(whole(x, t0, 50, &[0], &[What::App]));
        n
    };
    let j = measure::join(w, draws(), &good(), counts_of(&[1])).expect("a whole block");
    assert_eq!((j.draws.len(), j.others), (2, 11), "both draws, the other window's 11 notes left out");
    assert_eq!(
        j.draws.iter().map(|d| (d.did.of(What::App), d.did.of(What::Pane))).collect::<Vec<_>>(),
        [(1, 0), (0, 0)],
        "the app rendered in the first"
    );
    let fails = |notes: Vec<Entry>, timings: Vec<FrameTiming>, end: &[u64], says: &str| {
        let e = measure::join(w, timings, &notes, counts_of(end)).expect_err(says);
        assert!(e.contains(says), "{e:?} says {says:?}");
    };
    // A note of the window between its draws.
    let mut n = good();
    n.push(Entry { window: w, at: t0 + Duration::from_micros(60), note: Note::Rendered(What::Pane) });
    fails(n, draws(), &[1, 0, 0, 0], "in no draw");
    // A draw's beginning gone, or two.
    let mut n = good();
    n.remove(n.iter().position(|e| matches!(e.note, Note::Began(_)) && e.at > t0 + Duration::from_micros(90)).expect("the second's"));
    fails(n, draws(), &[1, 0, 0, 0], "0 beginnings");
    let mut n = good();
    n.push(Entry { window: w, at: t0 + Duration::from_micros(15), note: Note::Began(Counts::default()) });
    fails(n, draws(), &[1, 0, 0, 0], "2 beginnings");
    // A mark lost.
    let mut n = good();
    n.remove(n.iter().position(|e| matches!(e.note, Note::Mark { n: 2, paint: true })).expect("a mark"));
    fails(n, draws(), &[1, 0, 0, 0], "not A..D");
    // The app's element twice.
    let mut n = good();
    n.push(Entry { window: w, at: t0 + Duration::from_micros(12), note: Note::App { prepaint: 1, paint: 1 } });
    fails(n, draws(), &[1, 0, 0, 0], "2 app elements");
    // A render counted and not noted (the block's end counts one more).
    fails(good(), draws(), &[1, 1, 0, 0], "Pane rendered 1 times by its count, 0 by its notes");
    // A count gone back.
    fails(good(), draws(), &[0, 0, 0, 0], "went back");
    // Another window's draw among this one's.
    fails(good(), vec![timing(w, t0, 20), timing(x, t0 + Duration::from_micros(100), 20)], &[1, 0, 0, 0], "given as window");
}

// ── main's baseline (ignored: timing runs) ────────────────────────────

/// A dense transcript: `n` messages, a user's line and the agent's
/// paragraphs, a list and code in some.
fn dense(n: usize) -> Vec<Value> {
    (0..n)
        .map(|k| {
            if k % 2 == 0 {
                json!({"role": "user", "content": format!("message {k}: look at the gateway's retry path and tell me why the second attempt reuses the stale token")})
            } else {
                let mut t = format!(
                    "Reply {k}. The retry path reads the token once, before the first attempt, and keeps it in the closure. When the first attempt fails with 401 the refresh runs, but the closure still holds the old value, so the second attempt sends it again.\n\n- the refresh writes the new token to the store\n- the closure never reads the store again\n- the third attempt is never made: the budget is two\n\nThe fix is to read the token inside the attempt, not before it."
                );
                if k % 4 == 1 {
                    t.push_str("\n\n```rust\nlet token = store.token().await?;\nlet resp = client.get(url).bearer_auth(&token).send().await?;\n```");
                }
                json!({"role": "assistant", "content": [{"type": "text", "text": t}]})
            }
        })
        .collect()
}

/// The demo's idle session in a 1440 × 900 window, `extra` messages landed
/// after its own, played out, at `level`.
fn session(cx: &mut TestAppContext, extra: usize, level: Level) -> Win {
    let (w, view, events) = open(cx, crate::demo::IDLE_CPU);
    motion_level(cx, &view, level);
    if extra > 0 {
        land(cx, w, &view, dense(extra));
    }
    play(cx, w, &view);
    settle(cx, w, 8);
    Win { w, view, _events: Some(events), _page: None }
}

/// Blocks of 50 steps on each window in turn, the first block of each its
/// warm-up: each window's draws ([`block`]), each measured one checked by
/// `expect` (what its population is: a draw that isn't fails the run,
/// naming it).
fn drive(
    cx: &mut TestAppContext,
    dr: &mut Draws,
    wins: &[&Win],
    blocks: usize,
    expect: &dyn Fn(usize, &Drawn) -> bool,
    step: &mut dyn FnMut(&mut TestAppContext, &Win, usize, usize),
) -> Vec<Vec<Drawn>> {
    let mut pops: Vec<Vec<Drawn>> = wins.iter().map(|_| Vec::new()).collect();
    let mut k = 0;
    for b in 0..blocks {
        for (wi, w) in wins.iter().enumerate() {
            let j = block(cx, dr, w.w, |cx| {
                for _ in 0..50 {
                    step(cx, w, wi, k);
                    k += 1;
                }
            });
            assert!(!j.draws.is_empty(), "block {b} of window {wi} drew nothing");
            if b > 0 {
                if let Some((i, d)) = j.draws.iter().enumerate().find(|(_, d)| !expect(wi, d)) {
                    panic!("block {b} of window {wi}: draw {i} is not its population's: {}", d.did.tag());
                }
                pops[wi].extend(j.draws);
            }
        }
    }
    pops
}

fn ns(d: Duration) -> u64 {
    d.as_nanos() as u64
}

fn ms(ns: u64) -> f64 {
    ns as f64 / 1e6
}

/// `BASE|text|drive|window|measure|n|p50|p99|max` (ms; nearest rank).
fn row(text: &str, drive: &str, win: &str, what: &str, mut ns: Vec<u64>) {
    if ns.is_empty() {
        println!("BASE|{text}|{drive}|{win}|{what}|0|-|-|-");
        return;
    }
    ns.sort_unstable();
    let at = |q: f64| ns[((ns.len() - 1) as f64 * q).round() as usize];
    println!("BASE|{text}|{drive}|{win}|{what}|{}|{:.4}|{:.4}|{:.4}", ns.len(), ms(at(0.5)), ms(at(0.99)), ms(*ns.last().unwrap()));
}

fn phases(t: &FrameTiming) -> [u64; 3] {
    [ns(t.phases.request_layout), ns(t.phases.prepaint), ns(t.phases.paint)]
}

/// A population's rows. Each draw (`FRAME|text|drive|window|i|draw|
/// root layout|prepaint|paint|unattributed|app prepaint|app paint|A..B
/// prepaint|paint|B..C prepaint|paint|C..D prepaint|paint|renders`, ns),
/// then the measures: the replay (draws where neither the app's view, its
/// view pane nor Live now rendered: the app's element and the bands A..B
/// and B..C), each part of it, the beat layer's band, the app's element
/// where it rendered, the draws and their phases (`ph_rest`: the draw's
/// time outside the three phases, unattributed), and the slowest draws.
fn rows(text: &str, drive: &str, names: &[&str], pops: Vec<Vec<Drawn>>) {
    for (name, f) in names.iter().zip(pops) {
        for (i, d) in f.iter().enumerate() {
            let p = phases(&d.timing);
            let (a, b, c) = (d.band(0), d.band(1), d.band(2));
            println!(
                "FRAME|{text}|{drive}|{name}|{i}|{}|{}|{}|{}|{}|{}|{}|{}|{}|{}|{}|{}|{}|{}",
                d.draw_ns(),
                p[0],
                p[1],
                p[2],
                d.draw_ns().saturating_sub(p.iter().sum()),
                d.app.0,
                d.app.1,
                a.0,
                a.1,
                b.0,
                b.1,
                c.0,
                c.1,
                d.did.tag()
            );
        }
        let did = |d: &Drawn, w: What| d.did.did(w);
        println!(
            "BASE|{text}|{drive}|{name}|rendered|{}|app {}|pane {} (uncached {})|live {}",
            f.len(),
            f.iter().filter(|d| did(d, What::App)).count(),
            f.iter().filter(|d| did(d, What::Pane)).count(),
            f.iter().filter(|d| did(d, What::Uncached)).count(),
            f.iter().filter(|d| did(d, What::Live)).count()
        );
        let sum = |p: (u64, u64)| p.0 + p.1;
        let replay: Vec<&Drawn> = f.iter().filter(|d| !did(d, What::App) && !did(d, What::Pane) && !did(d, What::Live)).collect();
        row(text, drive, name, "replay", replay.iter().map(|d| sum(d.app) + sum(d.band(0)) + sum(d.band(1))).collect());
        row(text, drive, name, "replay_app", replay.iter().map(|d| sum(d.app)).collect());
        row(text, drive, name, "replay_pane", replay.iter().map(|d| sum(d.band(0))).collect());
        row(text, drive, name, "replay_live", replay.iter().map(|d| sum(d.band(1))).collect());
        row(text, drive, name, "draw_replay", replay.iter().map(|d| d.draw_ns()).collect());
        row(text, drive, name, "app_fresh", f.iter().filter(|d| did(d, What::App)).map(|d| sum(d.app)).collect());
        row(text, drive, name, "beat_band", f.iter().map(|d| sum(d.band(2))).collect());
        row(text, drive, name, "draw", f.iter().map(Drawn::draw_ns).collect());
        for (i, what) in ["ph_layout", "ph_prepaint", "ph_paint"].iter().enumerate() {
            row(text, drive, name, what, f.iter().map(|d| phases(&d.timing)[i]).collect());
        }
        row(text, drive, name, "ph_rest", f.iter().map(|d| d.draw_ns().saturating_sub(phases(&d.timing).iter().sum())).collect());
        let mut slow: Vec<&Drawn> = f.iter().collect();
        slow.sort_by_key(|d| std::cmp::Reverse(d.draw_ns()));
        for (rank, d) in slow.iter().take(12).enumerate() {
            let p = phases(&d.timing);
            println!(
                "SLOW|{text}|{drive}|{name}|{rank}|{:.4}|{:.4}|{:.4}|{:.4}|{:.4}|{}",
                ms(d.draw_ns()),
                ms(p[0]),
                ms(p[1]),
                ms(p[2]),
                ms(d.draw_ns().saturating_sub(p.iter().sum())),
                d.did.tag()
            );
        }
    }
}

/// The word a session streams.
fn word(k: usize) -> Value {
    json!({"ev": "stream", "event": {"kind": "llm", "llm": "text", "text": format!("word{k} ")}})
}

/// Neither the app's view nor its view pane rendered (Live now, the
/// root's, may: its tick; such a draw is not in `replay`'s rows).
fn app_replays(d: &Drawn) -> bool {
    !d.did.did(What::App) && !d.did.did(What::Pane)
}

fn baseline(cx: &mut TestAppContext, text: &str) {
    let b_first = std::env::var("MEASURE_FIRST").as_deref() == Ok("B");
    // The motion level is the app's, one for every window: Full (Usage's
    // comet runs at Full only), the sessions made first.
    let long = session(cx, 300, Level::Full);
    let short = session(cx, 0, Level::Full);
    let u = usage(cx, &format!("base-{text}-usage"), 360);
    let all = [&u, &long, &short];
    let mut order = [0, 1, 2];
    if b_first {
        order.reverse();
    }
    let wins: Vec<&Win> = order.iter().map(|&i| all[i]).collect();
    let names: Vec<&str> = order.iter().map(|&i| ["usage", "transcript", "short"][i]).collect();
    let mut dr = Draws::new();
    // Usage's comet (it reads the store): the layer alone draws, 144 Hz;
    // the sessions' beat-only frames beside it. Every draw replays the
    // app's view.
    u.view.update(cx, |v, cx| {
        v.usage.loading = true;
        v.views_changed(cx);
    });
    cx.run_until_parked();
    let pops = drive(cx, &mut dr, &wins, 12, &|_, d| app_replays(d), &mut |cx, w, wi, _| {
        if order[wi] == 0 { frame(cx, w) } else { beat_only(cx, w.w) }
    });
    rows(text, "anim", &names, pops);
    u.view.update(cx, |v, cx| {
        v.usage.loading = false;
        v.views_changed(cx);
    });
    cx.run_until_parked();
    for _ in 0..360 {
        frame(cx, &u);
    }
    let pops = drive(cx, &mut dr, &wins, 12, &|_, d| app_replays(d), &mut |cx, w, _, _| beat_only(cx, w.w));
    rows(text, "beat", &names, pops);
    // The app's frames: the app renders in each; its view pane (Usage) is
    // drawn cached, the window's last draw being the app's.
    let pops = drive(cx, &mut dr, &wins, 12, &|_, d| d.did.did(What::App), &mut |cx, w, _, _| app_frame(cx, &w.view));
    rows(text, "app", &names, pops);
    // A word in the session's own pane: the app renders.
    for w in [&long, &short] {
        super::answer_tests::heard(cx, w.w, &w.view, vec![json!({"ev": "stream", "event": {"kind": "llm", "llm": "response_start"}})]);
    }
    let sess = [&long, &short];
    let mut order2 = [0, 1];
    if b_first {
        order2.reverse();
    }
    let wins2: Vec<&Win> = order2.iter().map(|&i| sess[i]).collect();
    let names2: Vec<&str> = order2.iter().map(|&i| ["transcript", "short"][i]).collect();
    let pops = drive(cx, &mut dr, &wins2, 12, &|_, d| d.did.did(What::App), &mut |cx, w, _, k| {
        let (seq, sid) = attachment(cx, &w.view);
        let e = word(k);
        let ev = synaps_client::protocol::decode_event(&e).expect("a word");
        let batch = vec![synaps_client::Event::session(seq, sid, 0, ev, std::sync::Arc::new(e))];
        w.view.update(cx, |v, cx| v.apply_batch(batch, cx));
        settle(cx, w.w, 4);
    });
    rows(text, "stream", &names2, pops);
    gpui_kit::set_trace_enabled(false);
}

/// Main's baseline with the test platform's text system.
#[gpui_kit::test]
#[ignore]
fn base_test_text(cx: &mut TestAppContext) {
    baseline(cx, "test-text");
}

/// Main's baseline with the real Linux text system (`--features
/// measure,stills`: it links the real platform).
#[cfg(feature = "stills")]
#[test]
#[ignore]
fn base_real_text() {
    gpui_kit::run_test(
        1,
        &[],
        0,
        &mut |dispatcher, _| {
            let text = gpui_kit::platform::current_platform(true).text_system();
            let mut cx = TestAppContext::build_with_text_system(dispatcher.clone(), Some("base_real_text"), text);
            baseline(&mut cx, "real-text");
            cx.run_until_parked();
            cx.update(|cx| {
                cx.background_executor().forbid_parking();
                cx.quit();
            });
            cx.run_until_parked();
        },
        None,
    );
}
