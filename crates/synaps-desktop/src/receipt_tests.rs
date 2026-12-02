//! #25: an authorize receipt says what the daemon applied, not what this
//! window sent. An Allow from here can be crossed (another client's Deny, a
//! HALT, the prompt's timeout). A daemon with SynapsCLI #437 says what it
//! applied (`PromptResolved.outcome`) and the receipt takes its word; an
//! older one does not say, and the call does ([`crate::authorize::applied`]),
//! as an inference from the engine's own result forms, never from what a
//! tool printed, and what it showed once it is not taken back. Both paths
//! are here.
//! The window is `ui_tests`' (`--offline`'s demo, a client whose daemon is
//! nowhere), its helpers as there (that file is protected).

use gpui_kit::component::{Theme, ThemeMode};
use gpui_kit::{
    AnyWindowHandle, AppContext as _, Bounds, Entity, TestAppContext, VisualTestContext, WindowBounds, WindowOptions, px, size,
};
use synaps_client::protocol::SessionEvent;

use crate::app::AppView;
use crate::motion::Level;

/// `ui_tests`' window at 1440×900: the demo session attached here, its
/// prompt up, a client whose daemon is nowhere.
fn open(cx: &mut TestAppContext) -> (AnyWindowHandle, Entity<AppView>, async_channel::Receiver<synaps_client::Event>) {
    let (window, view) = cx.update(|cx| {
        gpui_kit::init(cx);
        Theme::change(ThemeMode::Dark, None, cx);
        crate::fonts::register(cx);
        let (theme, raw, _, _) = crate::theme::resolve_theme(None, None, None, None, None);
        crate::theme::apply(crate::theme::Choice { theme, raw, accent: None, text: crate::theme::Panels::default().text_size }, cx);
        crate::app::bind_keys(cx);
        let bounds = Bounds { origin: Default::default(), size: size(px(1440.), px(900.)) };
        let options = WindowOptions { window_bounds: Some(WindowBounds::Windowed(bounds)), ..Default::default() };
        crate::beat::open_window(options, cx, true, |window, cx| {
            cx.new(|cx| {
                let v = AppView::new(None, Some(crate::demo::events()), window, cx);
                v.fx.pin_clock();
                v
            })
        })
        .expect("a test window")
    });
    cx.run_until_parked();
    let nowhere = std::env::temp_dir().join(format!("synaps-desktop-receipt-test-{}", std::process::id())).join("no-daemon.sock");
    let options = synaps_client::ClientOptions::new(synaps_client::Endpoint::Socket(nowhere), synaps_client::Identity::desktop());
    let (client, events) = synaps_client::Client::spawn(options).expect("a client thread");
    view.update(cx, |v, cx| {
        v.client = Some(client);
        cx.notify();
    });
    cx.run_until_parked();
    wait(cx, window, &view, 1000);
    (window, view, events)
}

fn wait(cx: &mut TestAppContext, w: AnyWindowHandle, view: &Entity<AppView>, ms: u64) {
    let d = std::time::Duration::from_millis(ms);
    let at = view.read_with(cx, |v, _| v.fx.tick() + d);
    crate::test_waits::clocks_to(cx, view, at);
    settle(cx, w, 8);
}

fn settle(cx: &mut TestAppContext, w: AnyWindowHandle, max: usize) -> usize {
    for n in 0..max {
        let ran = cx.update_window(w, |_, window, cx| window.simulate_next_frame(cx)).expect("the window");
        cx.run_until_parked();
        if ran == 0 {
            return n;
        }
    }
    max
}

/// The motion level (`ui_tests`' `set_motion`, renamed as `test_kit`'s:
/// `one_stream_fade_policy` reads that name as a text motion policy).
fn motion_level(cx: &mut TestAppContext, view: &Entity<AppView>, level: Level) {
    cx.update(|cx| {
        cx.set_global(crate::motion::Setting { level: Some(level), lock: None });
        crate::motion::Level::apply(cx);
    });
    view.update(cx, |_, cx| cx.notify());
    cx.run_until_parked();
}

fn stream(cx: &mut TestAppContext, view: &Entity<AppView>, ev: serde_json::Value) {
    view.update(cx, |v, cx| {
        v.model.transcript.apply(&synaps_client::protocol::decode_event(&ev).expect("an event"));
        cx.notify();
    });
    cx.run_until_parked();
}

/// Allow from here at `level`, the daemon resolves the prompt, the call
/// says nothing for 120 ms (the receipt lands, its glow's window), then
/// `end` happens to the call (its tool id): every receipt drawn from the
/// answer on (row, word, lit) and the receipt's row, and the window (to
/// read what is drawn).
fn allow_then(
    cx: &mut TestAppContext,
    level: Level,
    end: impl FnOnce(&mut TestAppContext, &Entity<AppView>, &str),
) -> (Vec<(u64, &'static str, bool)>, u64, AnyWindowHandle) {
    allow_resolved_then(cx, level, None, end)
}

/// [`allow_then`], the prompt resolved with `outcome` (SynapsCLI #437's
/// wire name; `None`: a daemon before it). With one, the event goes the
/// way a daemon's does, through [`crate::model::Model::apply`] as an
/// [`synaps_client::Event::session`] (its metadata decoded from its raw
/// form, as the client does).
fn allow_resolved_then(
    cx: &mut TestAppContext,
    level: Level,
    outcome: Option<&str>,
    end: impl FnOnce(&mut TestAppContext, &Entity<AppView>, &str),
) -> (Vec<(u64, &'static str, bool)>, u64, AnyWindowHandle) {
    let (w, view, _events) = open(cx);
    motion_level(cx, &view, level);
    settle(cx, w, 8);
    let key = view.read_with(cx, |v, _| v.current_card().expect("the demo's card").key);
    // The card's arm ([`crate::app::Arm`], real time).
    std::thread::sleep(crate::app::ARM + std::time::Duration::from_millis(60));
    crate::authorize::RECEIPT_LIT.with(|l| l.borrow_mut().clear());
    assert!(view.update(cx, |v, _| v.answer(key, Some(crate::model::CONFIRM_YES.into()))), "sent");
    view.update(cx, |v, cx| {
        match outcome {
            None => v.model.transcript.apply(&SessionEvent::PromptResolved { prompt_id: key.1 }),
            Some(o) => {
                let a = v.model.active.clone().expect("the demo session attached");
                let raw = serde_json::json!({"ev": "prompt_resolved", "prompt_id": key.1, "outcome": o});
                let event = synaps_client::protocol::decode_event(&raw).expect("an event");
                let _ = v.model.apply(synaps_client::Event::session(a.attach_seq, a.session_id, 0, event, std::sync::Arc::new(raw)));
                assert!(v.model.transcript.resolved_outcome(key.1).is_some(), "the model read the outcome: {o}");
            }
        }
        cx.notify();
    });
    cx.run_until_parked();
    for _ in 0..8 {
        wait(cx, w, &view, 15);
    }
    let (row, call) = view.read_with(cx, |v, _| {
        let r = v.receipts.values().flatten().last().expect("a receipt");
        assert_eq!(r.answer, crate::authorize::Answer::Allowed, "this window sent a yes");
        let items = v.model.transcript.items();
        let t = items[crate::authorize::call_ix(items, &r.call).expect("its call")].tool.clone().expect("a call");
        assert!(t.result.is_empty() && !t.status.is_some_and(|s| s.is_terminal()), "silent so far: {t:?}");
        (r.row, r.call.to_string())
    });
    end(cx, &view, &call);
    for _ in 0..4 {
        wait(cx, w, &view, 250);
    }
    let seen = crate::authorize::RECEIPT_LIT.with(|l| l.take()).into_iter().filter(|s| s.0 == row).collect();
    (seen, row, w)
}

fn result(cx: &mut TestAppContext, view: &Entity<AppView>, call: &str, text: &str) {
    stream(cx, view, serde_json::json!({"ev": "stream", "event": {"kind": "llm", "llm": "tool_result", "tool_id": call, "result": text}}));
}

fn drawn(cx: &mut TestAppContext, w: AnyWindowHandle, sel: String) -> bool {
    VisualTestContext::from_window(w, cx).debug_bounds(String::leak(sel)).is_some()
}

/// The prompt resolved, this window's Allow crossed: the daemon applied
/// another client's Deny (or the prompt timed out): the call ends
/// `Tool call confirmation denied`. The receipt says `denied`, in no frame
/// lit, at Full and Off; and while the call said nothing yet, it was not
/// lit either (on `cf28780`: `allowed`, lit from the landing on).
#[gpui_kit::test]
fn an_allow_crossed_by_a_deny_reads_denied_and_never_lights(cx: &mut TestAppContext) {
    for level in [Level::Full, Level::Off] {
        let (seen, row, w) = allow_then(cx, level, |cx, view, call| {
            result(cx, view, call, "Tool call blocked by extension: Tool call confirmation denied: guard wants to check this command");
        });
        assert!(!seen.is_empty(), "{level:?}: the receipt was drawn");
        assert!(seen.iter().all(|s| !s.2), "{level:?}: never lit: {seen:?}");
        assert_eq!(seen.last().map(|s| s.1), Some("denied"), "{level:?}: {seen:?}");
        assert!(drawn(cx, w, format!("receipt-word {row} denied")), "{level:?}: the row says denied");
        assert!(!drawn(cx, w, format!("receipt-word {row} allowed")), "{level:?}: never allowed");
        cx.update_window(w, |_, w, _| w.remove_window()).expect("the window");
        cx.run_until_parked();
    }
}

/// A HALT crossed this window's Allow: the call is cancelled with nothing
/// run (the engine's bare `Canceled by user`), or the turn ends before the
/// call reports. `cancelled`, never lit (on `cf28780`: `allowed`, lit).
#[gpui_kit::test]
fn an_allow_crossed_by_a_halt_reads_cancelled_and_never_lights(cx: &mut TestAppContext) {
    for (level, how) in [(Level::Full, "result"), (Level::Full, "turn end"), (Level::Off, "result")] {
        let (seen, row, w) = allow_then(cx, level, |cx, view, call| {
            if how == "result" {
                result(cx, view, call, "Canceled by user");
            } else {
                view.update(cx, |v, cx| {
                    v.model.transcript.apply(&SessionEvent::Idle);
                    cx.notify();
                });
                cx.run_until_parked();
            }
        });
        assert!(seen.iter().all(|s| !s.2), "{level:?} {how}: never lit: {seen:?}");
        assert_eq!(seen.last().map(|s| s.1), Some("cancelled"), "{level:?} {how}: {seen:?}");
        assert!(drawn(cx, w, format!("receipt-word {row} cancelled")), "{level:?} {how}");
        assert!(!drawn(cx, w, format!("receipt-word {row} allowed")), "{level:?} {how}: never allowed");
        cx.update_window(w, |_, w, _| w.remove_window()).expect("the window");
        cx.run_until_parked();
    }
}

/// Applied: the call's output streams (past its gate), and the receipt
/// lights then, at Full. At Off it says `allowed`, unlit (nothing lights
/// at Off). (A cancel after it ran stays `allowed`: `authorize`'s
/// `a_receipt_says_what_and_when`.)
#[gpui_kit::test]
fn an_applied_allow_lights_when_its_call_runs_and_stays_allowed(cx: &mut TestAppContext) {
    for level in [Level::Full, Level::Off] {
        let (seen, row, w) = allow_then(cx, level, |cx, view, call| {
            let delta = serde_json::json!({"ev": "stream", "event": {"kind": "llm", "llm": "tool_result_delta", "tool_id": call, "delta": "removed 3 files\n"}});
            stream(cx, view, delta);
        });
        let unlit_before = seen.iter().take_while(|s| !s.2).count();
        assert!(unlit_before > 0, "{level:?}: unlit while the call said nothing: {seen:?}");
        assert_eq!(seen.iter().any(|s| s.2), level == Level::Full, "{level:?}: lit once it ran (Full only): {seen:?}");
        assert!(seen.iter().all(|s| s.1 == "allowed"), "{level:?}: {seen:?}");
        assert!(drawn(cx, w, format!("receipt-word {row} allowed")), "{level:?}");
        cx.update_window(w, |_, w, _| w.remove_window()).expect("the window");
        cx.run_until_parked();
    }
}

fn delta(cx: &mut TestAppContext, view: &Entity<AppView>, call: &str, text: &str) {
    stream(
        cx,
        view,
        serde_json::json!({"ev": "stream", "event": {"kind": "llm", "llm": "tool_result_delta", "tool_id": call, "delta": text}}),
    );
}

/// Shady C64-1: the call streamed (past its gate), then a HALT's live
/// result, the bare `Canceled by user`, replaced its output; or the turn
/// ended with no result (a settle). The Allow applied and it stays
/// `allowed` (lit at Full once it streamed), never `cancelled`. On
/// `cc4430d` the bare cancel turned it `cancelled`.
#[gpui_kit::test]
fn an_allow_whose_call_streamed_is_not_taken_back(cx: &mut TestAppContext) {
    for (level, how) in [(Level::Full, "bare cancel"), (Level::Full, "settle"), (Level::Off, "bare cancel")] {
        let (seen, row, w) = allow_then(cx, level, |cx, view, call| {
            delta(cx, view, call, "removed 3 files\n");
            if how == "bare cancel" {
                result(cx, view, call, "Canceled by user");
            } else {
                view.update(cx, |v, cx| {
                    v.model.transcript.apply(&SessionEvent::Idle);
                    cx.notify();
                });
                cx.run_until_parked();
            }
        });
        assert!(seen.iter().all(|s| s.1 == "allowed"), "{level:?} {how}: {seen:?}");
        assert_eq!(seen.iter().any(|s| s.2), level == Level::Full, "{level:?} {how}: lit once it streamed (Full only): {seen:?}");
        assert!(drawn(cx, w, format!("receipt-word {row} allowed")), "{level:?} {how}");
        assert!(!drawn(cx, w, format!("receipt-word {row} cancelled")), "{level:?} {how}");
        cx.update_window(w, |_, w, _| w.remove_window()).expect("the window");
        cx.run_until_parked();
    }
}

// ── SynapsCLI #437: the daemon says what it applied ─────────────────────

/// The daemon applied another client's Deny over this window's Allow: the
/// receipt says `denied` from its landing, while the call has said nothing
/// (without the outcome it could say only `allowed`, unlit, until the call
/// ended), and never lights, at Full and Off.
#[gpui_kit::test]
fn a_reported_deny_reads_denied_from_the_landing(cx: &mut TestAppContext) {
    for level in [Level::Full, Level::Off] {
        let (seen, row, w) = allow_resolved_then(cx, level, Some("denied"), |_, _, _| {});
        assert!(!seen.is_empty(), "{level:?}: the receipt was drawn");
        assert!(seen.iter().all(|s| s.1 == "denied" && !s.2), "{level:?}: denied in every frame, unlit: {seen:?}");
        assert!(drawn(cx, w, format!("receipt-word {row} denied")), "{level:?}");
        cx.update_window(w, |_, w, _| w.remove_window()).expect("the window");
        cx.run_until_parked();
    }
}

/// The daemon applied this window's Allow: lit as it lands at Full (no
/// wait for the call to say something), and still `allowed` when a HALT
/// stops the call after it ran silently, though the engine's bare
/// `Canceled by user` alone would read as a cancel at the gate. At Off,
/// `allowed`, never lit.
#[gpui_kit::test]
fn a_reported_allow_lights_as_it_lands_and_outlives_a_halt(cx: &mut TestAppContext) {
    for level in [Level::Full, Level::Off] {
        let (seen, row, w) = allow_resolved_then(cx, level, Some("allowed"), |cx, view, call| {
            result(cx, view, call, "Canceled by user");
        });
        assert!(seen.iter().all(|s| s.1 == "allowed"), "{level:?}: {seen:?}");
        if level == Level::Full {
            assert!(seen.first().is_some_and(|s| s.2), "Full: lit from the landing: {seen:?}");
        } else {
            assert!(seen.iter().all(|s| !s.2), "Off: never lit: {seen:?}");
        }
        assert!(drawn(cx, w, format!("receipt-word {row} allowed")), "{level:?}");
        assert!(!drawn(cx, w, format!("receipt-word {row} cancelled")), "{level:?}");
        cx.update_window(w, |_, w, _| w.remove_window()).expect("the window");
        cx.run_until_parked();
    }
}

/// The daemon resolved the prompt as cancelled (a HALT reached it first),
/// and the gate's `None` reads as a denial in the call's result: the
/// receipt says `cancelled`, not `denied`, never lit, at Full and Off.
#[gpui_kit::test]
fn a_reported_cancel_reads_cancelled_though_the_call_reads_denied(cx: &mut TestAppContext) {
    for level in [Level::Full, Level::Off] {
        let (seen, row, w) = allow_resolved_then(cx, level, Some("cancelled"), |cx, view, call| {
            result(cx, view, call, "Tool call blocked by extension: Tool call confirmation denied: guard wants to check this command");
        });
        assert!(seen.iter().all(|s| s.1 == "cancelled" && !s.2), "{level:?}: {seen:?}");
        assert!(drawn(cx, w, format!("receipt-word {row} cancelled")), "{level:?}");
        assert!(!drawn(cx, w, format!("receipt-word {row} denied")), "{level:?}");
        cx.update_window(w, |_, w, _| w.remove_window()).expect("the window");
        cx.run_until_parked();
    }
}

/// The demo's prompt resolved at `level`, the call silent: `send` from
/// this window first (`None`: nothing sent here, the turn running: another
/// client answered), the resolution with `outcome` as a daemon's event
/// comes (SynapsCLI #437's wire name; `None`: a daemon before it), then
/// `between` before any frame, frames, then `end` happens to the call.
/// Every receipt drawn after the resolution (row, word, lit), its row, and
/// the window.
fn resolve_then(
    cx: &mut TestAppContext,
    level: Level,
    send: Option<&str>,
    outcome: Option<&str>,
    between: impl FnOnce(&mut AppView),
    end: impl FnOnce(&mut TestAppContext, &Entity<AppView>, &str),
) -> (Vec<(u64, &'static str, bool)>, u64, AnyWindowHandle) {
    let (w, view, _events) = open(cx);
    motion_level(cx, &view, level);
    settle(cx, w, 8);
    let key = view.read_with(cx, |v, _| v.current_card().expect("the demo's card").key);
    std::thread::sleep(crate::app::ARM + std::time::Duration::from_millis(60));
    crate::authorize::RECEIPT_LIT.with(|l| l.borrow_mut().clear());
    view.update(cx, |v, _| v.model.transcript.set_busy(true));
    if let Some(s) = send {
        assert!(view.update(cx, |v, _| v.answer(key, Some(s.into()))), "sent");
    }
    view.update(cx, |v, cx| {
        let a = v.model.active.clone().expect("the demo session attached");
        let mut raw = serde_json::json!({"ev": "prompt_resolved", "prompt_id": key.1});
        if let Some(o) = outcome {
            raw["outcome"] = o.into();
        }
        let event = synaps_client::protocol::decode_event(&raw).expect("an event");
        let _ = v.model.apply(synaps_client::Event::session(a.attach_seq, a.session_id, 0, event, std::sync::Arc::new(raw)));
        between(v);
        cx.notify();
    });
    cx.run_until_parked();
    for _ in 0..8 {
        wait(cx, w, &view, 15);
    }
    let (row, call) = view.read_with(cx, |v, _| {
        let r = v.receipts.values().flatten().last().expect("a receipt");
        (r.row, r.call.to_string())
    });
    end(cx, &view, &call);
    for _ in 0..4 {
        wait(cx, w, &view, 250);
    }
    let seen = crate::authorize::RECEIPT_LIT.with(|l| l.take()).into_iter().filter(|s| s.0 == row).collect();
    (seen, row, w)
}

/// Shady #70 C70-1: another client's Allow, known (`outcome: allowed`),
/// then a HALT: the call's bare `Canceled by user` doesn't turn the
/// receipt into a cancel; it says what it knows, `resolved` (on `d02aed4`:
/// `cancelled`, the call's reading over the daemon's word).
#[gpui_kit::test]
fn another_clients_known_allow_outlives_a_halt(cx: &mut TestAppContext) {
    for level in [Level::Full, Level::Off] {
        let halt = |cx: &mut TestAppContext, view: &Entity<AppView>, call: &str| result(cx, view, call, "Canceled by user");
        let (seen, row, w) = resolve_then(cx, level, None, Some("allowed"), |_| {}, halt);
        assert!(!seen.is_empty(), "{level:?}: drawn");
        assert!(seen.iter().all(|s| s.1 == "resolved" && !s.2), "{level:?}: {seen:?}");
        assert!(!drawn(cx, w, format!("receipt-word {row} cancelled")), "{level:?}");
        cx.update_window(w, |_, w, _| w.remove_window()).expect("the window");
        cx.run_until_parked();
    }
}

/// Shady #70 C70-1: a HALT from here since the card was shown seeds a
/// cancel for a prompt this window didn't answer; the daemon's `allowed`
/// (another client's Allow came first) beats that seed: `resolved` (on
/// `d02aed4`: `cancelled`).
#[gpui_kit::test]
fn a_known_outcome_beats_a_halted_seed(cx: &mut TestAppContext) {
    let (seen, row, w) = resolve_then(
        cx,
        Level::Full,
        None,
        Some("allowed"),
        |v| {
            let sid = v.model.active.as_ref().expect("attached").session_id.clone();
            v.halted = Some((sid, std::time::Instant::now() + std::time::Duration::from_secs(60)));
        },
        |_, _, _| {},
    );
    assert!(seen.iter().all(|s| s.1 == "resolved"), "{seen:?}");
    assert!(!drawn(cx, w, format!("receipt-word {row} cancelled")));
}

/// Shady #70 C70-2: an Allow all from here and the daemon's `allowed`: the
/// outcome can't say whose Allow applied (another client's ordinary Allow
/// may have come first, and then this one changed nothing), so the receipt
/// says `allowed`, never `allowed all` (on `d02aed4`: `allowed all`).
#[gpui_kit::test]
fn allowed_doesnt_say_allow_all(cx: &mut TestAppContext) {
    let (seen, row, w) =
        resolve_then(cx, Level::Full, Some(synaps_client::protocol::CONFIRM_ANSWER_ALLOW_ALL), Some("allowed"), |_| {}, |_, _, _| {});
    assert!(seen.iter().all(|s| s.1 == "allowed"), "{seen:?}");
    assert!(!drawn(cx, w, format!("receipt-word {row} allowed all")));
}

/// Shady #70 C70-3: the card's prompt resolves (`allowed`), then 17 more
/// prompts are raised and resolved before the window draws a frame (it
/// was minimised): the card's outcome is still there when it becomes a
/// receipt, so a HALT's bare cancel after a silent run stays `allowed`
/// (on `d02aed4` a 16-deep cache had dropped it: `cancelled`).
#[gpui_kit::test]
fn a_cards_outcome_outlives_resolutions_before_a_frame(cx: &mut TestAppContext) {
    let (seen, row, w) = resolve_then(
        cx,
        Level::Full,
        Some(crate::model::CONFIRM_YES),
        Some("allowed"),
        |v| {
            let a = v.model.active.clone().expect("attached");
            for k in 0..17u64 {
                let id = 100 + k;
                let request = serde_json::json!({"id": id, "kind": "confirm", "title": "t", "prompt": "p"});
                let request = serde_json::from_value(request).expect("a prompt");
                v.model.transcript.apply(&SessionEvent::Prompt { request });
                let raw = serde_json::json!({"ev": "prompt_resolved", "prompt_id": id, "outcome": "denied"});
                let event = synaps_client::protocol::decode_event(&raw).expect("an event");
                let ev = synaps_client::Event::session(a.attach_seq, a.session_id.clone(), 0, event, std::sync::Arc::new(raw));
                let _ = v.model.apply(ev);
            }
        },
        |cx, view, call| result(cx, view, call, "Canceled by user"),
    );
    assert!(seen.iter().all(|s| s.1 == "allowed"), "{seen:?}");
    assert!(seen.first().is_some_and(|s| s.2), "lit as it lands: {seen:?}");
    assert!(!drawn(cx, w, format!("receipt-word {row} cancelled")));
}
