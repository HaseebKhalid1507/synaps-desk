//! Usage's Live now band (Ledger, `telemetry-native/mock/NOTES.md` port
//! spec §2 `live`, build step 7): the first band, over Budget and
//! Accounts (Haseeb), never folded; each session the daemon this window is attached
//! to holds that is not at rest, from what desk already holds (the session
//! list and its worker rows, the right panel's cache answers, the agent
//! rail's NOW, `telemetry.session` for the tape); the other hosts a line
//! each. Under 900 px a session is its header, its cache line and a line
//! counting its workers.

use gpui_kit::{TestAppContext, VisualTestContext};

use super::settings_continuity_tests::{Page, click};
use super::usage_ui_tests::{SCREEN, height, pane_at, seen, state, usage, usage_at};
use crate::motion::Level;
use crate::rail::State;
use crate::usage::Band;

/// The demo's sessions not at rest, in the list's order: its live id and
/// state.
fn live(cx: &mut TestAppContext, pg: &Page) -> Vec<(String, State)> {
    pg.view.read_with(cx, |v, _| {
        v.model
            .sessions
            .iter()
            .map(|s| (s.id.clone(), v.model.fact(s)))
            .filter(|(_, st)| matches!(st, State::NeedsYou | State::Running | State::Asked | State::Workers))
            .collect()
    })
}

/// The text a selector `pre=` names, drawn: what follows the `=`.
fn said(cx: &mut TestAppContext, pg: &Page, pre: &str) -> Option<String> {
    pg.view.read_with(cx, |v, _| v.live_said().into_iter().find_map(|s| s.strip_prefix(pre).map(str::to_string)))
}

/// Live is the first band, over Budget, Accounts and Spend, at every
/// width; its title is no button, FOLD ALL leaves it open, and a fold
/// saved for it is not read.
#[gpui_kit::test]
fn live_is_the_first_band_and_never_folds(cx: &mut TestAppContext) {
    let pg = usage(cx, "live-first", 1640.);
    let w = pg.w;
    for pane in [1640., 760.] {
        pane_at(cx, &pg, pane);
        let top = |cx: &mut TestAppContext, b: Band| {
            ["open", "folded"].into_iter().find_map(|s| seen(cx, w, &format!("usage-band {} {s}", b.key()))).map(|r| f32::from(r.origin.y))
        };
        let (budget, accounts, live, spend) = (top(cx, Band::Budget), top(cx, Band::Accounts), top(cx, Band::Live), top(cx, Band::Spend));
        let live = live.unwrap_or_else(|| panic!("{pane} px: Live drawn"));
        assert!(live < budget.unwrap() && budget.unwrap() < accounts.unwrap() && accounts.unwrap() < spend.unwrap(), "{pane} px: first");
        assert_eq!(state(cx, w, Band::Live), Some("open"), "{pane} px");
        assert!(seen(cx, w, "usage-fold live").is_none(), "{pane} px: its title is no button");
        assert!(seen(cx, w, "usage-live-title L I V E   N O W").is_some(), "{pane} px: its title");
    }
    click(cx, w, "usage-fold-all F O L D   A L L");
    assert_eq!(state(cx, w, Band::Live), Some("open"), "FOLD ALL leaves it open");
    let folds = crate::usage::Folds::from_json(Some(&serde_json::json!({"live": true})));
    pg.view.update(cx, |v, cx| {
        let mut p = v.panels;
        p.usage_folds = folds;
        v.set_panels_pub(p, cx);
        v.views_changed(cx);
    });
    super::settle(cx, w, 8);
    assert_eq!(state(cx, w, Band::Live), Some("open"), "a fold saved for it is not read");
}

/// At 1,640 px each session not at rest is drawn, in the list's order,
/// two across: its title and word, its model, age, spend and context
/// fill, what it is doing, its tape and its cache line, then its workers
/// (agent, doing, age, spend); the attached daemon's host over them and
/// each other host on a line under them. A session at rest is not drawn.
#[gpui_kit::test]
fn live_draws_each_session_not_at_rest(cx: &mut TestAppContext) {
    let pg = usage(cx, "live-wide", 1640.);
    let w = pg.w;
    let live = live(cx, &pg);
    assert_eq!(
        live.iter().map(|(id, st)| (id.as_str(), *st)).collect::<Vec<_>>(),
        [
            (crate::demo::FLAKY, State::Running),
            (crate::demo::SID, State::NeedsYou),
            ("20261113-035512-77c2", State::NeedsYou),
            ("20261112-224410-9f00", State::Workers),
        ],
        "the demo's"
    );
    let mut last = (f32::MIN, f32::MIN);
    let mut lefts = Vec::new();
    for (i, (id, st)) in live.iter().enumerate() {
        let at = seen(cx, w, &format!("usage-live-session {id}")).unwrap_or_else(|| panic!("{id}: drawn"));
        let (x, y) = (f32::from(at.origin.x), f32::from(at.origin.y));
        if i % 2 == 1 {
            assert!(x > last.0 && (y - last.1).abs() < 0.5, "{id}: beside the one before");
        } else {
            assert!(y > last.1, "{id}: under the one before");
        }
        last = (x, y);
        lefts.push(x);
        let word = st.word().unwrap();
        assert!(said(cx, &pg, &format!("word {id}=")).is_some_and(|s| s.starts_with(word)), "{id}: {word}");
        let l2 = said(cx, &pg, &format!("l2 {id}=")).unwrap_or_else(|| panic!("{id}: line 2"));
        let (model, cost) = pg.view.read_with(cx, |v, _| {
            let s = v.model.sessions.iter().find(|s| s.id == *id).unwrap();
            (crate::named::short_model(&s.model), v.model.cost(s))
        });
        assert!(l2.starts_with(&format!("{model} · ")) && l2.contains(&crate::usage::money(cost)), "{id}: {l2}");
        assert!(said(cx, &pg, &format!("doing {id}=")).is_some_and(|d| !d.is_empty()), "{id}: what it is doing");
        assert!(seen(cx, w, &format!("usage-live-tape {id}")).is_some(), "{id}: its tape");
        assert!(said(cx, &pg, &format!("cache {id}=")).is_some(), "{id}: its cache line");
    }
    assert!(seen(cx, w, "usage-live-session 20261113-151233-8f70").is_none(), "settled: at rest, not drawn");
    assert!(seen(cx, w, "usage-live-session 20261101-030919-c3d4").is_none(), "idle, not drawn");
    // The attached session: what it is doing is the agent rail's NOW, its
    // fill its store's; another: the list's words, a dash for the fill.
    let now = pg.view.read_with(cx, |v, _| v.now_for(v.panes.cur.live).text());
    assert_eq!(said(cx, &pg, &format!("doing {}=", crate::demo::SID)), Some(now));
    assert_eq!(said(cx, &pg, &format!("doing {}=", crate::demo::FLAKY)).as_deref(), Some("a turn is running"));
    assert!(said(cx, &pg, &format!("l2 {}=", crate::demo::FLAKY)).unwrap().ends_with("— full"));
    assert_eq!(said(cx, &pg, &format!("cache {}=", crate::demo::FLAKY)), Some(format!("— {}", crate::usage_live::NOT_HERE)));
    // Its workers: the list's rows, their spend the store's.
    let drift = "20261112-224410-9f00";
    let workers =
        pg.view.read_with(cx, |v, _| v.live_said().into_iter().filter(|s| s.starts_with(&format!("worker {drift} "))).collect::<Vec<_>>());
    assert_eq!(workers.len(), 3, "{workers:?}");
    assert!(workers[0].starts_with(&format!("worker {drift} sa_11 sentry=")), "{workers:?}");
    assert!(workers.iter().any(|w| w.ends_with("|$1.84")), "a worker's spend, from the store: {workers:?}");
    assert!(workers.iter().any(|w| w.ends_with("|—")), "one the store has no spend for yet: {workers:?}");
    assert!(seen(cx, w, &format!("usage-live-workers {drift}")).is_none(), "wide: the rows, not the count");
    // The hosts: the attached one over the sessions, each other one a line
    // under them, its state the source line's.
    let host = seen(cx, w, "usage-live-host avante attached").expect("the attached host");
    let first = seen(cx, w, &format!("usage-live-session {}", live[0].0)).unwrap();
    assert!(host.origin.y < first.origin.y);
    for h in ["bella", "jade"] {
        let other = said(cx, &pg, &format!("other {h}=")).unwrap_or_else(|| panic!("{h}: a line"));
        assert!(!other.is_empty(), "{h}");
        let at = seen(cx, w, &format!("usage-live-other {h}")).unwrap();
        assert!(f32::from(at.origin.y) > last.1, "{h}: under the sessions");
    }
    assert!(said(cx, &pg, "other avante=").is_none(), "the attached host is not another");
    // The workers running: the drift session's two, and what the attached
    // one's store has heard of its own.
    let running: usize = pg
        .view
        .read_with(cx, |v, _| v.model.sessions.iter().filter(|s| live.iter().any(|l| l.0 == s.id)).map(|s| v.model.workers(s)).sum());
    assert!(running >= 2, "{running}");
    assert_eq!(said(cx, &pg, "caption="), Some(crate::usage::tracked(&format!("4 sessions · {running} workers"))));
    assert!(lefts[0] < lefts[1], "two across");
}

/// Under 900 px a session is its header (title, word, line 2), its cache
/// line and one line counting its workers, one across: no doing, no tape,
/// no worker rows.
#[gpui_kit::test]
fn under_900_a_session_is_its_header_cache_and_a_worker_count(cx: &mut TestAppContext) {
    let pg = usage(cx, "live-narrow", 760.);
    let w = pg.w;
    let live = live(cx, &pg);
    let mut x = None;
    for (id, _) in &live {
        let at = seen(cx, w, &format!("usage-live-session {id}")).unwrap_or_else(|| panic!("{id}: drawn"));
        assert!(x.is_none_or(|x| x == at.origin.x), "{id}: one across");
        x = Some(at.origin.x);
        assert!(said(cx, &pg, &format!("l2 {id}=")).is_some() && said(cx, &pg, &format!("cache {id}=")).is_some(), "{id}");
        assert!(said(cx, &pg, &format!("doing {id}=")).is_none(), "{id}: no doing");
        assert!(seen(cx, w, &format!("usage-live-tape {id}")).is_none(), "{id}: no tape");
    }
    let drift = "20261112-224410-9f00";
    assert_eq!(said(cx, &pg, &format!("workers {drift}=")).as_deref(), Some("3 workers: 2 running · 1 failed"));
    assert!(pg.view.read_with(cx, |v, _| v.live_said().iter().all(|s| !s.starts_with("worker "))), "no worker rows");
    assert!(seen(cx, w, &format!("usage-live-workers {}", crate::demo::FLAKY)).is_none(), "no workers, no line");
}

/// The cache line is the right panel's answer, from the attached
/// session's store (its `cache_expiry` and keep-warm, never asked again
/// here): what is left, the ticks lit for it, the keep-warm's next ping;
/// a daemon that can't say, said; a session not attached, a dash and why.
#[gpui_kit::test]
fn the_cache_line_is_the_right_panels(cx: &mut TestAppContext) {
    let pg = usage(cx, "live-cache", 1640.);
    let sid = crate::demo::SID;
    let asks = pg.view.read_with(cx, |v, _| v.panel_asks.len());
    pg.view.update(cx, |v, cx| {
        let now = crate::warm::Moment::now();
        (v.model.cache_expiry, v.model.expiry_query) = (true, true);
        let stats = &mut v.model.lives[v.panes.cur.live].stats;
        let kw = serde_json::json!({"keepwarm": {"mode": "auto", "period": {"next_ping_in_secs": 240}}});
        stats.warm = Some(crate::warm::Warm::from_status(&kw, now, None, &Default::default()));
        let e = serde_json::json!({"state": "warm", "warm_for_secs": 268, "proof_ttl_secs": 300});
        stats.expiry = Some(crate::warm::Expiry::new(synaps_client::decode_query_reply(&e), now));
        cx.notify();
    });
    super::settle(cx, pg.w, 8);
    assert_eq!(said(cx, &pg, &format!("cache {sid}=")).as_deref(), Some("about 4m left of 5m|keep-warm in 4m"));
    assert_eq!(said(cx, &pg, &format!("ticks {sid}=")).as_deref(), Some("27"));
    assert_eq!(pg.view.read_with(cx, |v, _| v.panel_asks.len()), asks, "the band asks the daemon nothing");
    // What the pane reads of them is the same at the next draw: an age's
    // read moves with each one, and is not in it (else the pane draws
    // every frame).
    let key = |cx: &mut TestAppContext| pg.view.read_with(cx, |v, _| v.view_inputs(crate::tabs::Kind::Usage));
    let k = key(cx);
    std::thread::sleep(std::time::Duration::from_millis(5));
    pg.view.update(cx, |_, cx| cx.notify());
    super::settle(cx, pg.w, 8);
    assert_eq!(key(cx), k, "nothing new: the same key");
    // A new answer alone (the query still answered): the pane reads it.
    pg.view.update(cx, |v, cx| {
        let e = serde_json::json!({"state": "cold", "reason": "expired", "proof_ttl_secs": 300});
        v.model.lives[v.panes.cur.live].stats.expiry =
            Some(crate::warm::Expiry::new(synaps_client::decode_query_reply(&e), crate::warm::Moment::now()));
        cx.notify();
    });
    super::settle(cx, pg.w, 8);
    assert_eq!(said(cx, &pg, &format!("cache {sid}=")).as_deref(), Some("expired|keep-warm in 4m"), "a new answer, drawn");
    pg.view.update(cx, |v, cx| {
        v.model.expiry_query = false;
        cx.notify();
    });
    super::settle(cx, pg.w, 8);
    assert_eq!(said(cx, &pg, &format!("cache {sid}=")), Some(format!("— {}", crate::usage_live::NO_CACHE)));
    assert_eq!(said(cx, &pg, "cache 20261113-035512-77c2="), Some(format!("— {}", crate::usage_live::NOT_HERE)));
}

/// Each session's glyph is the rail row's, at 16 px, on the session's own
/// clock (its rail key: the same on every surface), and each worker's at
/// 10 px on its handle's: at Full, a running one is the shared grid's
/// (the beat layer's site, or its next tick), never a timer of its own;
/// at Off, still. The band asks one draw a time for its ages and
/// countdowns: at Full each second while one counts in seconds, at Off at
/// the minute.
#[gpui_kit::test]
fn the_glyphs_ride_the_shared_clock(cx: &mut TestAppContext) {
    for level in [Level::Full, Level::Off] {
        let pg = usage_at(cx, &format!("live-clock-{level:?}"), 1640., level);
        let w = pg.w;
        let built = |cx: &mut TestAppContext| {
            crate::glyph::BUILT.with(|b| *b.borrow_mut() = Some(Vec::new()));
            pg.view.update(cx, |v, cx| v.views_changed(cx));
            super::settle(cx, w, 8);
            crate::glyph::BUILT.with(|b| b.borrow_mut().take()).unwrap_or_default()
        };
        let asks = built(cx);
        let running = [crate::demo::FLAKY, "20261112-224410-9f00"];
        for id in running {
            let key = crate::rail::key_of(id);
            let a: Vec<_> = asks.iter().filter(|(k, _)| *k == key).map(|(_, a)| *a).collect();
            let want: &[&str] = if level == Level::Full { &["site", "tick"] } else { &["none"] };
            assert!(!a.is_empty() && a.iter().all(|x| want.contains(x)), "{level:?} {id}: {a:?}");
            assert!(seen(cx, w, &format!("usage-live-glyph {id}")).is_some(), "{level:?} {id}: drawn");
        }
        let worker = crate::glyph::worker_key("sa_11");
        let a: Vec<_> = asks.iter().filter(|(k, _)| *k == worker).map(|(_, a)| *a).collect();
        assert!(!a.is_empty(), "{level:?}: a running worker's glyph");
        assert!(a.iter().all(|x| if level == Level::Full { *x == "site" || *x == "tick" } else { *x == "none" }), "{level:?}: {a:?}");
        let due = pg.view.read_with(cx, |v, _| v.usage_tick.as_ref().map(|t| t.0.saturating_duration_since(std::time::Instant::now())));
        let due = due.expect("one draw asked for");
        // FLAKY began 30 minutes ago: `30m 05s` at Full, `30m` calm.
        let l2 = said(cx, &pg, &format!("l2 {}=", crate::demo::FLAKY)).unwrap();
        let age = l2.split(" · ").nth(1).unwrap().to_string();
        if level == Level::Full {
            assert!(due <= std::time::Duration::from_secs(1), "{level:?}: each second ({due:?})");
            assert!(age.starts_with("30m ") && age.ends_with('s'), "{level:?}: {age}");
        } else {
            assert!(due <= std::time::Duration::from_secs(60), "{level:?}: at the minute ({due:?})");
            assert_eq!(age, "30m", "{level:?}: to the minute");
        }
    }
}

/// Each session's tape is its `telemetry.session` timeline, asked of the
/// store by its journal id when Usage shows it (never for a session at
/// rest), each request a tick; asked again when its turn ends, or when it
/// has sent more since and its tape is [`crate::usage_live_view::TAPE_EVERY`]
/// old.
#[gpui_kit::test]
fn each_tape_is_asked_of_the_store(cx: &mut TestAppContext) {
    let pg = usage(cx, "live-tape", 1640.);
    let journals = pg.view.read_with(cx, |v, _| {
        let mut j: Vec<String> = v.usage.tapes.keys().cloned().collect();
        j.sort();
        j
    });
    let mut want: Vec<String> = live(cx, &pg)
        .into_iter()
        .map(|(id, _)| {
            pg.view.read_with(cx, |v, _| {
                v.model
                    .sessions
                    .iter()
                    .find(|s| s.id == id)
                    .map(|s| if s.journal_id.is_empty() { s.id.clone() } else { s.journal_id.clone() })
                    .unwrap()
            })
        })
        .collect();
    want.sort();
    assert_eq!(journals, want, "each live session's, by its journal");
    let marks = said(cx, &pg, &format!("tape {}=", crate::demo::FLAKY)).expect("its tape");
    assert!(marks.parse::<usize>().is_ok_and(|n| n > 0 && n <= crate::usage::TAPE_ROWS), "{marks}");
    let journal = |id: &str| id.to_string();
    let asked = || pg.view.read_with(cx, |v, _| v.usage.tapes_asked);
    let n = asked();
    // It sends more (the list's next poll says so): not asked again yet.
    let more = |cx: &mut TestAppContext, busy: bool| {
        pg.view.update(cx, |v, cx| {
            if let Some(s) = v.model.sessions.iter_mut().find(|s| s.id == crate::demo::FLAKY) {
                s.busy = busy;
                s.messages += 2;
            }
            v.model.view_dirty = true;
            cx.notify();
        });
        super::settle(cx, pg.w, 8);
    };
    more(cx, true);
    // The band's next draw (its timer) comes: its tape is fresh, not yet.
    pg.view.update(cx, |v, cx| v.usage_live_due(cx));
    super::settle(cx, pg.w, 8);
    assert_eq!(pg.view.read_with(cx, |v, _| v.usage.tapes_asked), n, "more, its tape fresh: not yet");
    // Its tape old enough, at the band's next draw (its timer, armed
    // within a minute): asked again.
    let due = pg.view.read_with(cx, |v, _| v.usage_tick.as_ref().map(|t| t.0.saturating_duration_since(std::time::Instant::now())));
    assert!(due.is_some_and(|d| d <= std::time::Duration::from_secs(60)), "{due:?}");
    pg.view.update(cx, |v, cx| {
        let h = v.usage.tapes.get_mut(&journal(crate::demo::FLAKY)).expect("held");
        h.at -= crate::usage_live_view::TAPE_EVERY;
        v.usage_live_due(cx);
    });
    super::settle(cx, pg.w, 8);
    assert_eq!(pg.view.read_with(cx, |v, _| v.usage.tapes_asked), n + 1, "more, its tape old: again");
    // A turn ends (busy no more, still waiting on workers here): at once.
    pg.view.update(cx, |v, _| {
        if let Some(s) = v.model.sessions.iter_mut().find(|s| s.id == crate::demo::FLAKY) {
            s.workers = serde_json::from_value(serde_json::json!({"running": 1})).unwrap();
        }
    });
    more(cx, false);
    assert_eq!(live(cx, &pg).iter().find(|l| l.0 == crate::demo::FLAKY).map(|l| l.1), Some(State::Workers));
    assert_eq!(pg.view.read_with(cx, |v, _| v.usage.tapes_asked), n + 2, "its turn ended: at once");
}

/// The 760 px pane with Live drawn (port spec step 3's check, again):
/// it arrives under 2,700 px, Live on the first screen, where Spend was.
#[gpui_kit::test]
fn a_760_pane_with_live_arrives_under_2700_px(cx: &mut TestAppContext) {
    let pg = usage(cx, "live-height", 760.);
    let w = pg.w;
    let arrives = height(cx, w);
    let head = seen(cx, w, "usage-header").unwrap();
    let live = seen(cx, w, "usage-band live open").expect("Live open");
    let begins = f32::from(live.origin.y - head.origin.y);
    let tall = f32::from(live.size.height);
    println!("LIVE-HEIGHT 760 px: arrives {arrives:.0}, Live begins at {begins:.0}, {tall:.0} tall");
    assert!(begins < SCREEN, "Live begins at {begins} of a {SCREEN} px screen");
    assert!(arrives < 2_700., "760 px arrives {arrives} px tall");
    let _ = VisualTestContext::from_window(w, cx);
}

/// The band's one timer follows the motion level: every session 30m 30s
/// old (no worker's age drawn, at 760 px; no countdown, the cache query
/// not answered), at Full its next draw is in a second, at Off at the
/// minute, 30 s on.
#[gpui_kit::test]
fn the_band_draws_at_the_minute_calm(cx: &mut TestAppContext) {
    for level in [Level::Full, Level::Off] {
        let pg = usage_at(cx, &format!("live-minute-{level:?}"), 760., level);
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs() as i64;
        pg.view.update(cx, |v, cx| {
            for s in v.model.sessions.iter_mut() {
                s.created_at = crate::demo::rfc3339(now - 1830);
            }
            v.model.cache_expiry = false;
            v.usage_tick = None;
            v.usage_live_due(cx);
        });
        let due = pg.view.read_with(cx, |v, _| v.usage_tick.as_ref().map(|t| t.0.saturating_duration_since(std::time::Instant::now())));
        let due = due.expect("one draw asked for");
        if level == Level::Full {
            assert!(due <= std::time::Duration::from_millis(1100), "{level:?}: {due:?}");
        } else {
            assert!(due >= std::time::Duration::from_secs(25) && due <= std::time::Duration::from_secs(31), "{level:?}: {due:?}");
        }
    }
}

/// A Live tick draws Live alone (B2a round 2, the bench's finding: each
/// second at Full drew the whole page, 9 to 13 ms). Every session began
/// ten minutes ago, so at Full its age counts each second. The motion
/// clock runs with the executor's (else the page's reveal and the tab
/// strip's springs run on in wall time through it), the page at rest
/// first: five seconds of the band's ticks draw Live each second and no
/// other band.
#[gpui_kit::test]
fn a_live_tick_draws_no_other_band(cx: &mut TestAppContext) {
    let pg = usage_at(cx, "live-tick-alone", 1640., Level::Full);
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs() as i64;
    pg.view.update(cx, |v, cx| {
        v.fx.pin_clock();
        for s in v.model.sessions.iter_mut() {
            s.created_at = crate::demo::rfc3339(now - 600);
        }
        v.views_changed(cx);
    });
    let step = |cx: &mut TestAppContext, ms: u64, frames: usize| {
        let d = std::time::Duration::from_millis(ms);
        pg.view.update(cx, |v, _| v.fx.set_clock(v.fx.clock() + d));
        cx.executor().advance_clock(d);
        super::settle(cx, pg.w, frames);
    };
    // At rest: the reveal and the springs done.
    for _ in 0..30 {
        step(cx, 100, 8);
    }
    let draws = |cx: &mut TestAppContext| pg.view.read_with(cx, |v, _| (v.usage.band_draws.get(), v.usage.live_draws.get()));
    let (bands, live) = draws(cx);
    assert!(bands > 0 && live > 0, "the page drawn");
    for _ in 0..5 {
        step(cx, 1010, 4);
    }
    let (bands2, live2) = draws(cx);
    assert!(live2 - live >= 4, "Live drew each second: {}", live2 - live);
    assert_eq!(bands2 - bands, 0, "no other band drawn in 5 s of Live's ticks");
}

/// When Live's first age on the monotonic clock next turns a second: a
/// running worker of the attached session, its count (the daemon's 41 s at
/// the attach) carried on this machine's clock.
fn tick_turns(cx: &mut TestAppContext, pg: &Page) -> std::time::Instant {
    let at = pg.view.read_with(cx, |v, _| {
        let now = std::time::Instant::now();
        let workers = v.live_now().sessions.into_iter().flat_map(|s| s.workers);
        workers
            .filter_map(|w| match w.age {
                crate::usage_live::Age::Tick(t) => Some(t.whole(now).1),
                _ => None,
            })
            .min()
    });
    at.expect("an attached session's running worker")
}

/// Minimised, Usage its pane's tab, Live wakes for nothing and asks the
/// store nothing (Shady #150 R2-01): at Full, every session ten minutes
/// old (its age counts each second), and calm; every tape due (a miss on
/// its backoff, the rest past two minutes). Two and a half minutes on: no
/// timer, no wake, no draw of Live, no tape asked; a round landing late
/// and a board landing arm nothing. Shown again: what is due asked at
/// once, the timer armed once, though the age it draws next turns a
/// second between two of Live's asks.
#[gpui_kit::test]
fn a_minimised_window_wakes_live_for_nothing(cx: &mut TestAppContext) {
    for level in [Level::Full, Level::Reduced] {
        let pg = usage_at(cx, &format!("live-minimised-{level:?}"), 1640., level);
        let j = crate::demo::FLAKY.to_string();
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs() as i64;
        pg.view.update(cx, |v, cx| {
            v.fx.pin_clock();
            for s in v.model.sessions.iter_mut() {
                s.created_at = crate::demo::rfc3339(now - 600);
            }
            v.views_changed(cx);
        });
        let step = |cx: &mut TestAppContext, d: std::time::Duration| {
            pg.view.update(cx, |v, _| v.fx.set_clock(v.fx.clock() + d));
            cx.executor().advance_clock(d);
            super::settle(cx, pg.w, 2);
        };
        // At rest: the reveal and the springs done.
        for _ in 0..30 {
            step(cx, std::time::Duration::from_millis(100));
        }
        let tick = |cx: &mut TestAppContext| pg.view.read_with(cx, |v, _| v.usage_tick.is_some());
        let at = |cx: &mut TestAppContext| {
            pg.view.read_with(cx, |v, _| (v.usage.tapes_asked, v.usage.live_draws.get(), v.usage.tick_arms, v.usage.tick_wakes))
        };
        assert!(tick(cx), "{level:?}: shown, Live's next draw armed");
        pg.view.update(cx, |v, cx| v.visibility_changed(false, cx));
        assert!(!tick(cx), "{level:?}: minimised, no timer");
        let missed = || Err::<std::sync::Arc<crate::usage::Tape>, String>("not in the store yet".into());
        pg.view.update(cx, |v, _| {
            for h in v.usage.tapes.values_mut() {
                h.at = std::time::Instant::now() - std::time::Duration::from_secs(150);
            }
            let h = v.usage.tapes.get_mut(&j).expect("held");
            (h.got, h.misses) = (Some(missed()), 1);
        });
        super::settle(cx, pg.w, 8);
        let (asked, drawn, arms, wakes) = at(cx);
        let mut draws = Vec::new();
        for k in 0..13 {
            step(cx, std::time::Duration::from_millis(if k < 10 { 1010 } else { 47_000 }));
            draws.push(at(cx).1 - drawn);
        }
        assert_eq!(
            at(cx),
            (asked, drawn, arms, wakes),
            "{level:?}: minimised 2.5 min: no tape asked, no draw, no arm, no wake (Live's draws by step {draws:?})"
        );
        // A round landing late, a board landing: kept, nothing armed or asked.
        pg.view.update(cx, |v, cx| {
            let ask = v.tape_ask();
            v.land_tapes(ask, vec![(j.clone(), missed())], cx);
        });
        assert_eq!(pg.view.read_with(cx, |v, _| v.usage.tapes[&j].misses), 2, "{level:?}: the late miss kept");
        pg.view.update(cx, |v, cx| {
            v.usage.tapes_caught_up = true;
            v.usage_live_due(cx);
        });
        super::settle(cx, pg.w, 2);
        assert!(!tick(cx), "{level:?}: a late round, a board: no timer");
        let (a2, _, arms2, wakes2) = at(cx);
        assert_eq!((a2, arms2, wakes2), (asked, arms, wakes), "{level:?}: a late round, a board: nothing asked or armed");
        // Shown again: what is due asked, once; the timer armed, once,
        // though the age Live draws next turns a second before it is asked
        // again (a frame asks: what Usage reads changed). At Reduced that
        // is the attached session's running worker's, to the minute on the
        // monotonic clock: shown just before its second turns, asked again
        // just after (main 68d2e1f's CI, run 47497176804: armed twice).
        let turn = tick_turns(cx, &pg);
        let soon = turn.saturating_duration_since(std::time::Instant::now()) < std::time::Duration::from_millis(200);
        let turn = if soon { turn + std::time::Duration::from_secs(1) } else { turn };
        let until = |t: std::time::Instant| std::thread::sleep(t.saturating_duration_since(std::time::Instant::now()));
        until(turn - std::time::Duration::from_millis(150));
        crate::wakes::start();
        // Live's clocks held through the step: its asks in it are of one
        // moment, whatever the runner's clocks do meanwhile.
        crate::warm::freeze();
        pg.view.update(cx, |v, cx| v.visibility_changed(true, cx));
        until(turn + std::time::Duration::from_millis(5));
        pg.view.update(cx, |v, cx| v.usage_live_due(cx));
        super::settle(cx, pg.w, 8);
        crate::warm::thaw();
        let asks: Vec<String> = crate::wakes::take().into_iter().filter(|n| n.starts_with("Live asked")).collect();
        let (a3, _, arms3, _) = at(cx);
        assert_eq!(a3, asked + 1, "{level:?}: shown again, the tapes due asked at once");
        assert_eq!(arms3, arms + 1, "{level:?}: shown again, armed once\n{}", asks.join("\n"));
        assert!(tick(cx), "{level:?}: shown again, Live's next draw armed");
        assert!(!pg.view.read_with(cx, |v, _| v.usage.tapes_caught_up), "{level:?}: the board's ask serviced");
    }
}

/// Usage behind another tab, a round of tapes landing late (Usage's hold
/// kept: it is open on screen) is kept and arms no timer; Usage its
/// pane's tab again, Live's next draw is armed once (Shady #150 R2-01).
#[gpui_kit::test]
fn a_late_tape_behind_another_tab_arms_nothing(cx: &mut TestAppContext) {
    use crate::tabs::Kind;
    let pg = usage(cx, "live-behind", 1640.);
    let j = crate::demo::FLAKY.to_string();
    let tick = |cx: &mut TestAppContext| pg.view.read_with(cx, |v, _| v.usage_tick.is_some());
    let arms = |cx: &mut TestAppContext| pg.view.read_with(cx, |v, _| v.usage.tick_arms);
    let ask = pg.view.update(cx, |v, _| {
        v.usage.tapes_out = true;
        v.tape_ask()
    });
    pg.view.update(cx, |v, cx| v.open_view(Kind::Settings, cx));
    super::settle(cx, pg.w, 8);
    assert!(pg.view.read_with(cx, |v, _| !v.visible_on_screen(Kind::Usage) && v.usage_ticket().is_some()), "behind Settings, held");
    assert!(!tick(cx), "behind Settings: no timer");
    let n = arms(cx);
    pg.view.update(cx, |v, cx| v.land_tapes(ask, vec![(j.clone(), Err("not in the store yet".into()))], cx));
    super::settle(cx, pg.w, 8);
    assert_eq!(pg.view.read_with(cx, |v, _| v.usage.tapes[&j].misses), 1, "the late miss kept");
    assert!(!tick(cx), "a late round behind another tab: no timer");
    assert_eq!(arms(cx), n, "a late round behind another tab: nothing armed");
    // Live's clocks held through the step, as the minimised window's are:
    // shown again, its next change is FLAKY's miss on its backoff, but a
    // runner that takes 5 s to get here asks that again, and the next is an
    // age (whole seconds after each ask: a second sooner once it turns).
    crate::warm::freeze();
    pg.view.update(cx, |v, cx| v.open_view(Kind::Usage, cx));
    super::settle(cx, pg.w, 8);
    crate::warm::thaw();
    assert!(tick(cx), "shown again: Live's next draw armed");
    assert_eq!(arms(cx), n + 1, "shown again: armed once");
}

/// A tape the store didn't have, or had nothing of, is asked again on its
/// own backoff, though the session sent nothing more; one held a while is
/// asked again however still the session; REFRESH asks every tape again
/// (Shady #150 R1 P2-1). A good tape is kept while it is asked again.
#[gpui_kit::test]
fn a_missed_tape_is_asked_again_on_its_backoff(cx: &mut TestAppContext) {
    let pg = usage(cx, "live-retry", 1640.);
    let j = crate::demo::FLAKY.to_string();
    let asked = |cx: &mut TestAppContext| pg.view.read_with(cx, |v, _| v.usage.tapes_asked);
    let set = |cx: &mut TestAppContext, got: Option<Result<std::sync::Arc<crate::usage::Tape>, String>>, ago: u64| {
        pg.view.update(cx, |v, cx| {
            let h = v.usage.tapes.get_mut(&j).expect("held");
            if let Some(g) = got {
                h.got = Some(g);
            }
            h.at = std::time::Instant::now() - std::time::Duration::from_secs(ago);
            v.usage_live_due(cx);
        });
        super::settle(cx, pg.w, 8);
    };
    let ok =
        |cx: &mut TestAppContext| pg.view.read_with(cx, |v, _| matches!(v.usage.tapes[&j].got, Some(Ok(ref t)) if !t.marks.is_empty()));
    assert!(ok(cx), "its tape");
    // Not in the store yet: not again at once, again after its backoff.
    let n = asked(cx);
    set(cx, Some(Err("not in the store yet".into())), 1);
    assert_eq!(asked(cx), n, "a miss: not again at once");
    set(cx, None, 6);
    assert_eq!(asked(cx), n + 1, "a miss: again after its backoff");
    assert!(ok(cx), "the store has it now");
    // A tape with nothing in it is the store behind: the same.
    set(cx, Some(Ok(std::sync::Arc::new(crate::usage::Tape::default()))), 6);
    assert_eq!(asked(cx), n + 2, "an empty tape: again");
    // A good tape held two minutes, the session still: again.
    set(cx, None, 1);
    assert_eq!(asked(cx), n + 2, "a good tape, fresh: not again");
    set(cx, None, 121);
    assert_eq!(asked(cx), n + 3, "a good tape, two minutes old: again");
    // REFRESH: every tape again.
    let before = asked(cx);
    click(cx, pg.w, "usage-refresh R E F R E S H");
    super::settle(cx, pg.w, 8);
    assert_eq!(asked(cx), before + 1, "REFRESH asks the tapes again");
}

/// A miss's backoff doubles with the misses in a row, to a minute; one
/// had clears them; a board landing (the store's ingest on since) asks a
/// miss again at once (Shady #150 R1 P2-1).
#[gpui_kit::test]
fn a_miss_backs_off_and_a_board_asks_it_again(cx: &mut TestAppContext) {
    let pg = usage(cx, "live-backoff", 1640.);
    let j = crate::demo::FLAKY.to_string();
    let asked = |cx: &mut TestAppContext| pg.view.read_with(cx, |v, _| v.usage.tapes_asked);
    let misses = |cx: &mut TestAppContext| pg.view.read_with(cx, |v, _| v.usage.tapes[&j].misses);
    let missed = || Err::<std::sync::Arc<crate::usage::Tape>, String>("not in the store yet".into());
    // Three misses land, one after another.
    for k in 1..=3 {
        pg.view.update(cx, |v, cx| {
            let ask = v.tape_ask();
            v.land_tapes(ask, vec![(j.clone(), missed())], cx);
        });
        assert_eq!(misses(cx), k, "a miss counted");
    }
    let ago = |cx: &mut TestAppContext, secs: u64, n: Option<u32>| {
        pg.view.update(cx, |v, cx| {
            let h = v.usage.tapes.get_mut(&j).expect("held");
            if let Some(n) = n {
                (h.got, h.misses) = (Some(missed()), n);
            }
            h.at = std::time::Instant::now() - std::time::Duration::from_secs(secs);
            v.usage_live_due(cx);
        });
        super::settle(cx, pg.w, 8);
    };
    // Three in a row: 20 s.
    let n = asked(cx);
    ago(cx, 19, None);
    assert_eq!(asked(cx), n, "three misses: not at 19 s");
    ago(cx, 21, None);
    assert_eq!(asked(cx), n + 1, "three misses: at 20 s");
    assert_eq!(misses(cx), 0, "one had: none in a row");
    // Nine in a row: a minute at most.
    ago(cx, 59, Some(9));
    assert_eq!(asked(cx), n + 1, "nine misses: not at 59 s");
    ago(cx, 61, None);
    assert_eq!(asked(cx), n + 2, "nine misses: at a minute");
    // A board landed: a miss asked again at once.
    ago(cx, 0, Some(1));
    assert_eq!(asked(cx), n + 2, "a fresh miss: not yet");
    pg.view.update(cx, |v, cx| {
        v.usage.tapes_caught_up = true;
        v.usage_live_due(cx);
    });
    assert_eq!(asked(cx), n + 3, "a board landed: at once");
    // A round out, a miss due meanwhile: the band's timer waits for the
    // round to land (its landing arms it), never a tick a fifth of a
    // second on, again and again. At 760 px (no worker's age drawn), every
    // session 30m 30s old: else its next draw is at the minute.
    pane_at(cx, &pg, 760.);
    let secs = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs() as i64;
    pg.view.update(cx, |v, cx| {
        for s in v.model.sessions.iter_mut() {
            s.created_at = crate::demo::rfc3339(secs - 1830);
        }
        v.usage.tapes_out = true;
        let h = v.usage.tapes.get_mut(&j).expect("held");
        (h.got, h.misses) = (Some(missed()), 1);
        h.at = std::time::Instant::now() - std::time::Duration::from_secs(30);
        v.usage_tick = None;
        v.usage_live_due(cx);
    });
    let due = pg.view.read_with(cx, |v, _| v.usage_tick.as_ref().map(|t| t.0.saturating_duration_since(std::time::Instant::now())));
    assert!(due.is_none_or(|d| d > std::time::Duration::from_secs(5)), "a round out: no tick for its tapes ({due:?})");
}

/// A tape is its store's and its hold's (Shady #150 R1 P2-2): a round
/// asked before the store or the daemon changed, before another round, or
/// before Usage let go, lands nowhere;
/// and the attached host is named only by the tapes of the sessions shown,
/// never one left from a session gone.
#[gpui_kit::test]
fn a_tape_from_before_lands_nowhere(cx: &mut TestAppContext) {
    let pg = usage(cx, "live-owned", 1640.);
    let w = pg.w;
    let j = crate::demo::FLAKY.to_string();
    assert!(seen(cx, w, "usage-live-host avante attached").is_some(), "its tapes' host");
    let base = pg.view.read_with(cx, |v, _| (**v.usage.tapes[&j].got.as_ref().unwrap().as_ref().unwrap()).clone());
    let jade = std::sync::Arc::new(crate::usage::Tape { host: Some("jade".into()), ..base });
    let host = |cx: &mut TestAppContext, pg: &Page| {
        pg.view.read_with(cx, |v, _| v.usage.tapes.get(&j).and_then(|h| h.got.as_ref()?.as_ref().ok()?.host.clone()))
    };
    // Asked of the store before: it changed (another socket, another dash).
    let asked = pg.view.read_with(cx, |v, _| v.usage.tapes_asked);
    pg.view.update(cx, |v, cx| {
        let ask = v.tape_ask();
        v.usage_store_moved();
        v.land_tapes(ask, vec![(j.clone(), Ok(jade.clone()))], cx);
        v.usage_live_due(cx);
    });
    super::settle(cx, w, 8);
    assert_ne!(host(cx, &pg).as_deref(), Some("jade"), "another store's tape: not landed");
    assert_eq!(pg.view.read_with(cx, |v, _| v.usage.tapes_asked), asked + 1, "the new store's: every tape asked of it");
    assert!(seen(cx, w, "usage-live-host jade attached").is_none(), "nor its host");
    // Asked of the daemon before: another since (#135's fence: the store
    // and the daemon).
    let pg = usage(cx, "live-owned-daemon", 1640.);
    pg.view.update(cx, |v, cx| {
        let ask = v.tape_ask();
        v.model.daemon_gen += 1;
        v.land_tapes(ask, vec![(j.clone(), Ok(jade.clone()))], cx);
    });
    super::settle(cx, pg.w, 8);
    assert_eq!(host(cx, &pg).as_deref(), Some("avante"), "another daemon's: not landed");
    // A round made since: the one before lands nowhere, the one out stays
    // out.
    let pg = usage(cx, "live-owned-round", 1640.);
    pg.view.update(cx, |v, cx| {
        let old = v.tape_ask();
        let _new = v.tape_ask();
        v.usage.tapes_out = true;
        v.land_tapes(old, vec![(j.clone(), Ok(jade.clone()))], cx);
        assert!(v.usage.tapes_out, "the round out: still out");
    });
    super::settle(cx, pg.w, 8);
    assert_eq!(host(cx, &pg).as_deref(), Some("avante"), "a round before another: not landed");
    // Asked under a hold Usage let go of since.
    let pg = usage(cx, "live-owned-hold", 1640.);
    pg.view.update(cx, |v, cx| {
        let ask = v.tape_ask();
        let t = v.usage_ticket().expect("Usage held");
        v.dash.hold_at(crate::tabs::Kind::Usage, t.wrapping_add(1));
        v.land_tapes(ask, vec![(j.clone(), Ok(jade.clone()))], cx);
    });
    super::settle(cx, pg.w, 8);
    assert_eq!(host(cx, &pg).as_deref(), Some("avante"), "a hold let go of: not landed");
    // A tape left from a session no longer shown, the newest asked: never
    // the attached host.
    let pg = usage(cx, "live-owned-gone", 1640.);
    pg.view.update(cx, |v, cx| {
        let mut h = v.usage.tapes[&j].clone();
        h.got = Some(Ok(jade.clone()));
        h.at = std::time::Instant::now();
        v.usage.tapes.insert("20261101-000000-gone".into(), h);
        v.views_changed(cx);
    });
    super::settle(cx, pg.w, 8);
    assert!(seen(cx, pg.w, "usage-live-host avante attached").is_some(), "the sessions shown name it");
    assert!(seen(cx, pg.w, "usage-live-host jade attached").is_none(), "a session gone's tape never does");
}

/// The other hosts are the store's, whatever the local tapes (Shady #150
/// R1 P2-5): every local tape missed, the attached host unknown, every
/// host's line is still drawn, none called attached.
#[gpui_kit::test]
fn the_other_hosts_stand_without_a_tape(cx: &mut TestAppContext) {
    let pg = usage(cx, "live-hosts", 1640.);
    pg.view.update(cx, |v, cx| {
        let now = std::time::Instant::now();
        for h in v.usage.tapes.values_mut() {
            h.got = Some(Err("not in the store yet".into()));
            h.at = now;
        }
        v.views_changed(cx);
    });
    super::settle(cx, pg.w, 8);
    assert_eq!(pg.view.read_with(cx, |v, _| v.live_host()), None, "no tape: the host unknown");
    for h in ["avante", "bella", "jade"] {
        assert!(said(cx, &pg, &format!("other {h}=")).is_some(), "{h}: its line");
        assert!(seen(cx, pg.w, &format!("usage-live-other {h}")).is_some(), "{h}: drawn");
    }
    assert!(seen(cx, pg.w, "usage-live-host avante attached").is_none(), "none called attached");
}

/// A session's cache line stays in its block at every width (Shady #150
/// R1 P2-6): the legal minimum pane, the widths around the 900 px
/// breakpoint (two across from 900), and wide; a session not attached
/// (its reason in full), the attached one warm with its keep-warm, then
/// with a reason as long as a daemon's error (it wraps).
#[gpui_kit::test]
fn the_cache_line_stays_in_its_block(cx: &mut TestAppContext) {
    for pane in [320., 440., 899., 900., 1000.] {
        let pg = usage(cx, &format!("live-cache-fit-{pane}"), pane);
        pg.view.update(cx, |v, cx| {
            let now = crate::warm::Moment::now();
            (v.model.cache_expiry, v.model.expiry_query) = (true, true);
            let stats = &mut v.model.lives[v.panes.cur.live].stats;
            let kw = serde_json::json!({"keepwarm": {"mode": "auto", "period": {"next_ping_in_secs": 240}}});
            stats.warm = Some(crate::warm::Warm::from_status(&kw, now, None, &Default::default()));
            let e = serde_json::json!({"state": "warm", "warm_for_secs": 2340, "proof_ttl_secs": 3600, "requested_ttl_secs": 3600});
            stats.expiry = Some(crate::warm::Expiry::new(synaps_client::decode_query_reply(&e), now));
            v.views_changed(cx);
        });
        super::settle(cx, pg.w, 8);
        let mut checked = 0;
        for (id, _) in live(cx, &pg) {
            let block = seen(cx, pg.w, &format!("usage-live-session {id}")).unwrap_or_else(|| panic!("{pane}: {id} drawn"));
            for sel in [format!("usage-live-cache-text {id}"), format!("usage-live-keep {id}")] {
                let Some(t) = seen(cx, pg.w, &sel) else { continue };
                checked += 1;
                assert!(
                    t.origin.x >= block.origin.x - gpui_kit::px(0.5) && t.right() <= block.right() + gpui_kit::px(0.5),
                    "{pane} px: {sel} ({:?}..{:?}) out of its block ({:?}..{:?})",
                    t.origin.x,
                    t.right(),
                    block.origin.x,
                    block.right()
                );
            }
        }
        assert!(checked >= 4, "{pane}: the lines checked ({checked})");
        // A reason as long as a daemon's error: its words wrap in the block
        // (more than one line), never past its edge.
        pg.view.update(cx, |v, cx| {
            let e = serde_json::json!({"error": "the session's journal could not be read back to find its last request, try again"});
            v.model.lives[v.panes.cur.live].stats.expiry =
                Some(crate::warm::Expiry::new(synaps_client::decode_query_reply(&e), crate::warm::Moment::now()));
            v.views_changed(cx);
        });
        super::settle(cx, pg.w, 8);
        let id =
            pg.view.read_with(cx, |v, _| v.live_now().sessions.iter().find(|s| s.attached).map(|s| s.id.clone())).expect("one attached");
        let block = seen(cx, pg.w, &format!("usage-live-session {id}")).expect("drawn");
        let t = seen(cx, pg.w, &format!("usage-live-cache-text {id}")).expect("its words");
        assert!(t.size.height > gpui_kit::px(30.), "{pane} px: a long reason wraps ({:?} tall)", t.size.height);
        assert!(
            t.origin.x >= block.origin.x - gpui_kit::px(0.5) && t.right() <= block.right() + gpui_kit::px(0.5),
            "{pane} px: in its block"
        );
    }
}

/// A daemon that sends no worker rows: a session's count line at every
/// width (Shady #150 R1 P3-2), never a list of none.
#[gpui_kit::test]
fn no_rows_a_count_at_every_width(cx: &mut TestAppContext) {
    for pane in [899., 900., 1640.] {
        let pg = usage(cx, &format!("live-count-{pane}"), pane);
        pg.view.update(cx, |v, cx| {
            if let Some(s) = v.model.sessions.iter_mut().find(|s| s.id == crate::demo::FLAKY) {
                s.workers = serde_json::from_value(serde_json::json!({"running": 2})).unwrap();
            }
            v.model.view_dirty = true;
            v.views_changed(cx);
        });
        super::settle(cx, pg.w, 8);
        assert_eq!(said(cx, &pg, &format!("workers {}=", crate::demo::FLAKY)).as_deref(), Some("2 workers running"), "{pane}");
        assert!(seen(cx, pg.w, &format!("usage-live-workers {}", crate::demo::FLAKY)).is_some(), "{pane}: drawn");
    }
}
