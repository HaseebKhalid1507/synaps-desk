//! D3's tests (synaps-cards `docs/design.md` §6.1, §7's F10 and F12, §9.3):
//! the presence model and its counters, live against last seen, F12's
//! provenance at the event boundary, the notifications' lifetimes and
//! clicks, NEEDS YOU and ASKED, and in the window the tab dot,
//! Ctrl+Shift+J (and an IME's composition), the palette's WAITING, and no
//! idle frames. F11 (a session only in the rail) stays the known gap
//! (§8 #1): nothing here reads a session the window doesn't hold.
//!
//! The window's helpers are `test_kit`'s (`ui_tests`' own), copied: that
//! kit is protected and its children are the files it lists.

use std::cell::Cell;
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use gpui_kit::component::{Theme, ThemeMode};
use gpui_kit::{
    AnyWindowHandle, Bounds, Entity, EntityInputHandler, Focusable, Modifiers, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent,
    Pixels, Point, SystemNotificationResponse, TestAppContext, VisualTestContext, WindowBounds, WindowOptions, px, size,
};
use serde_json::{Value, json};
use synaps_client::protocol::{SessionMeta, decode_event};
use synaps_client::{Event, HistoryUpdate, Transcript};

use super::*;
// `super`'s `gpui_kit::*` brings the kit's `test` too: the std one here.
use crate::app::AppView;
use crate::demo::{ASK_FORM, ASK_OPEN, ASKS};
use crate::model::{ConnState, Model};
use crate::rail::State as Rail;
use core::prelude::v1::test;

// ── the model ─────────────────────────────────────────────────────────

fn cid(tool: &str) -> CardId {
    CardId::parse(&format!("c{:0>6}", tool)).expect("a card id")
}

fn card(session: &str, tool: &str, wait: bool, at: Option<i64>, live: bool) -> Open {
    Open { session: session.into(), tool_id: tool.into(), card: cid(tool), wait, question: format!("{tool}?"), at, live }
}

fn ids(cards: impl IntoIterator<Item = impl std::ops::Deref<Target = Open>>) -> Vec<String> {
    cards.into_iter().map(|c| c.tool_id.clone()).collect()
}

/// The presence counters: per session, wait and asked apart, live only;
/// as last seen apart again. The window's cards oldest first (a row
/// without a time after those with one); a tie (the same millisecond)
/// broken by session and call, never by which pane or tab a card was read
/// from (Shady #83 P3-1). Ctrl+Shift+J's and WAITING's order: live wait
/// cards, live open ones, then those as last seen. A change bumps the
/// revision, the same cards don't.
#[test]
fn presence_counts_and_orders_oldest_first() {
    let mut p = Presence::default();
    assert_eq!(p.next(), None);
    assert_eq!(p.of("a"), Count::default());
    let cards = vec![
        card("b", "t4", false, None, true),
        card("a", "t2", true, Some(300), true),
        card("b", "t3", true, Some(200), true),
        card("a", "t1", false, Some(100), true),
        card("c", "t5", true, Some(50), false),
    ];
    assert!(p.set(cards.clone()));
    let g = p.rev();
    assert_eq!(ids(p.cards()), ["t5", "t1", "t3", "t2", "t4"], "oldest first, no time last");
    assert_eq!(p.of("a"), Count { wait: 1, asked: 1 });
    assert_eq!(p.of("b"), Count { wait: 1, asked: 1 });
    assert_eq!(p.of("c"), Count::default(), "as last seen: not NEEDS YOU");
    assert_eq!(p.last_seen("c"), Count { wait: 1, asked: 0 });
    assert_eq!(p.last_seen("a"), Count::default());
    assert_eq!(p.next().map(|c| c.tool_id.as_str()), Some("t3"), "the oldest live wait card, though older ones are open or last seen");
    assert_eq!(ids(p.listed()), ["t3", "t2", "t1", "t4", "t5"], "live wait, live open, then as last seen");
    assert!(p.holds(&cards[4].key()) && !p.holds(&Key { card: cid("zz"), ..cards[4].key() }), "the exact binding");
    assert!(!p.set(cards.iter().rev().cloned().collect()), "the same cards, in any order: no change");
    assert_eq!(p.rev(), g);
    assert!(p.set(vec![card("a", "t1", false, Some(100), true)]));
    assert_eq!(p.next().map(|c| c.tool_id.as_str()), Some("t1"), "no wait card: the oldest open one");
    assert_eq!(p.of("b"), Count::default());
    assert!(p.rev() > g);
    // Ties: the same millisecond in two sessions, read live or as last
    // seen, from any pane, in any order: one order.
    let tie = |a_live: bool, flip: bool| {
        let mut v = vec![
            card("s2", "x1", true, Some(7_000), a_live),
            card("s1", "x2", true, Some(7_000), !a_live),
            card("s1", "x0", true, None, true),
        ];
        if flip {
            v.reverse();
        }
        let mut p = Presence::default();
        p.set(v);
        ids(p.cards())
    };
    for (live, flip) in [(true, false), (true, true), (false, false), (false, true)] {
        assert_eq!(tie(live, flip), ["x2", "x1", "x0"], "tied: by session, then call; no time last");
    }
    assert!(p.set(Vec::new()));
    assert_eq!(p.next(), None);
}

/// A row's time is kept to the millisecond (a tie within a second is no
/// tie).
#[test]
fn row_times_keep_their_milliseconds() {
    assert_eq!(at_ms("2026-11-24T10:15:00Z"), Some(1_795_515_300_000));
    assert_eq!(at_ms("2026-11-24T10:15:00.25Z"), Some(1_795_515_300_250));
    assert_eq!(at_ms("2026-11-24T10:15:00.123456+00:00"), Some(1_795_515_300_123));
    assert_eq!(at_ms("not a time"), None);
}

/// The demo's attach of `id`, folded as a client would.
fn transcript(id: &str) -> Transcript {
    let mut t = Transcript::new();
    for ev in crate::demo::attach(id, 1) {
        if let Event::Attached { attached, .. } = ev {
            t.load_attached(&attached).expect("the demo's history loads");
        }
    }
    t
}

/// A session's open cards are its fold's, as its rows draw it: bound, not
/// answered, not closed or replaced; each with its binding, question, mode
/// and row time. The ones this desk answered (on their way or in) are not.
#[test]
fn open_cards_are_the_folds_less_what_this_desk_answered() {
    let t = transcript(ASKS);
    let open = open_cards(ASKS, &t, true, |_| false);
    let got: Vec<(&str, &str, bool, &str)> =
        open.iter().map(|c| (c.tool_id.as_str(), c.card.as_str(), c.wait, c.question.as_str())).collect();
    assert_eq!(
        got,
        [
            ("toolu_a7", "c5h8k2v", false, "Which suites should pass before the cut-over?"),
            ("toolu_a8", "c0p6r4n", true, "Run the migration on staging now?")
        ],
        "of seven cards: answered, changed, skipped, closed and replaced are not open"
    );
    assert!(open.iter().all(|c| c.at.is_some() && c.live && c.session == ASKS));
    assert!(open[0].at < open[1].at, "its row's time");
    let less = open_cards(ASKS, &t, true, |c| c.tool_id == "toolu_a8");
    assert_eq!(ids(&less), ["toolu_a7"], "answered here: not waiting");
    assert_eq!(open_cards(ASK_OPEN, &transcript(ASK_OPEN), false, |_| false).len(), 1);
    assert!(open_cards(crate::demo::SID, &transcript(crate::demo::SID), true, |_| false).is_empty(), "no cards, none open");
}

/// F12's provenance (Shady #83 P2-1, P2-2), at the event boundary: what an
/// attach or a replaced history brings is the baseline (never told); a
/// wait card that comes after, live or appended, is an arrival, once per
/// binding; seen stays seen while its session is held, whatever the card
/// does meanwhile (gone from the fold and back); a session no longer held
/// is forgotten (its next attach is its baseline again). Open (ASKED)
/// cards never arrive.
#[test]
fn a_wait_card_arrives_once_after_its_attach() {
    let (open, asks) = (transcript(ASK_OPEN), transcript(ASKS));
    let a8 = Key { session: "s".into(), tool_id: "toolu_a8".into(), card: CardId::parse("c0p6r4n").unwrap() };
    let mut a = Arrivals::default();
    a.look(Look::Baseline, "s", &open);
    assert!(a.take().is_empty(), "the attach's: there before; ASK_OPEN's card is open, not waited on");
    a.look(Look::Live, "s", &asks);
    assert_eq!(a.take(), vec![a8.clone()], "a wait card come live; its open card never");
    a.look(Look::Live, "s", &asks);
    assert!(a.take().is_empty(), "once");
    // Dropped (a history without it), then back: the same binding.
    a.look(Look::Live, "s", &open);
    a.look(Look::Live, "s", &asks);
    a.look(Look::Baseline, "s", &asks);
    assert!(a.take().is_empty(), "seen stays seen");
    // Its session no longer held: forgotten; its next attach is the baseline.
    a.keep(|s| s != "s");
    assert_eq!(a.seen(), 0);
    a.look(Look::Baseline, "s", &asks);
    assert!(a.take().is_empty(), "an attach brings it: there before");
    // Another session's baseline, then a live arrival there.
    a.look(Look::Baseline, "t", &open);
    a.look(Look::Live, "t", &asks);
    assert_eq!(a.take().len(), 1);
    // What each event says.
    let ev = |v: Value| Event::session(4, "s", 0, decode_event(&v).unwrap(), Arc::new(v));
    let hist = |update| Event::History { attach_seq: 4, session_id: "s".into(), seq: 0, update, hashed: None };
    assert_eq!(Look::of(&ev(json!({"ev": "idle"}))), Some((Look::Live, 4)));
    assert_eq!(Look::of(&hist(HistoryUpdate::Append { base_len: 2, messages: vec![] })), Some((Look::Live, 4)));
    assert_eq!(Look::of(&hist(HistoryUpdate::Replace { messages: vec![] })), Some((Look::Baseline, 4)), "a resync, /resume, compaction");
    let attached = crate::demo::attach(ASK_OPEN, 4).remove(0);
    assert_eq!(Look::of(&attached), Some((Look::Baseline, 4)));
    assert_eq!(Look::of(&Event::Sessions(Vec::new())), None);
}

#[test]
fn notify_cards_off_is_false_or_off() {
    assert!(!quiet(None));
    assert!(!quiet(Some(&json!(true))));
    assert!(!quiet(Some(&json!("on"))));
    assert!(quiet(Some(&json!(false))));
    assert!(quiet(Some(&json!("off"))));
}

/// The rail (§6.1): an attached session's wait card is NEEDS YOU, an open
/// one ASKED once its turn is over (RUNNING while it runs: the agent works
/// on), a prompt still NEEDS YOU; ASKED has its word, the accent's mark,
/// and ranks after RUNNING. A card as last seen (a background tab's) is
/// neither, and the top bar doesn't count it (Shady #83 P2-3). A session
/// the window holds nothing of has no badge from cards (F11, §8 #1).
#[test]
fn a_waiting_card_is_needs_you_and_an_open_one_asked() {
    let mut m = Model::new(ConnState::Connecting);
    let metas: Vec<SessionMeta> = serde_json::from_value(json!([
        {"id": "w", "lifecycle": "live"},
        {"id": "o", "lifecycle": "live"},
        {"id": "r", "lifecycle": "live", "busy": true},
        {"id": "p", "lifecycle": "live", "awaiting_input": 1},
        {"id": "n", "lifecycle": "live"},
        {"id": "l", "lifecycle": "live"},
    ]))
    .unwrap();
    m.apply(Event::Sessions(metas));
    let st = |m: &Model, id: &str| m.state(m.sessions.iter().find(|s| s.id == id).unwrap());
    assert_eq!(st(&m, "w"), Rail::Idle);
    m.presence.set(vec![
        card("w", "t1", true, Some(1), true),
        card("o", "t2", false, Some(2), true),
        card("r", "t3", false, Some(3), true),
        card("p", "t4", false, Some(4), true),
        card("l", "t5", true, Some(5), false),
        card("l", "t6", false, Some(6), false),
    ]);
    assert_eq!(
        ["w", "o", "r", "p", "n", "l"].map(|id| st(&m, id)),
        [Rail::NeedsYou, Rail::Asked, Rail::Running, Rail::NeedsYou, Rail::Idle, Rail::Idle]
    );
    assert_eq!(Rail::Asked.word(), Some(crate::fonts::label::ASKED));
    assert_eq!(crate::glyph::session(Rail::Asked), (Some(crate::glyph::Glyph::Needs), crate::glyph::Family::Ask));
    let mut attention: Vec<&str> = m.attention().map(|s| s.id.as_str()).collect();
    attention.sort_unstable();
    assert_eq!(attention, ["p", "w"], "the top bar's NEEDS YOU: the live wait card's session, never one as last seen");
    let r = crate::rail::readout_live(&m, m.sessions.iter().find(|s| s.id == "w").unwrap(), 0);
    assert!(r.lines[0].2.starts_with("1 card waits on you"), "{:?}", r.lines[0]);
    let r = crate::rail::readout_live(&m, m.sessions.iter().find(|s| s.id == "o").unwrap(), 0);
    assert_eq!((r.lines[0].1.as_str(), r.lines[0].2.as_str()), ("asked", "1 card open"));
}

/// The dots NEEDS YOU and ASKED draw stay apart (OKLab ΔE ≥ `DOT_APART`)
/// in every stock theme with every stock accent; an accent that is (near)
/// the theme's warning colour (a custom one can be; phosphor's own is)
/// draws ASKED's in the chrome's ink, prose or dim text instead.
#[test]
fn needs_you_and_asked_dots_stay_apart() {
    let (mut min, mut fallback, mut n) = (f64::MAX, 0, 0);
    for (name, raw) in crate::palettes::THEMES {
        let accents = std::iter::once(None).chain(crate::theme::PRESETS.iter().map(|p| Some(p.1)));
        for accent in accents.chain(std::iter::once(Some(raw.warning_color))) {
            let (r, _) = crate::theme::resolve(&raw, accent);
            let p = Palette::of(&r);
            let (wait, asked) = dot_colors(&p);
            let d = apart(wait, asked);
            assert!(d >= DOT_APART, "{name} {accent:06x?}: the dots ΔE {d:.3}");
            assert_eq!(wait, p.warn_mark_ch);
            if accent == Some(raw.warning_color) {
                assert_ne!(asked, p.focus_ch, "{name}: the accent is its warning colour: ASKED's dot falls back");
            }
            if asked != p.focus_ch && accent != Some(raw.warning_color) {
                eprintln!("dots: {name} {accent:06x?}: the accent ΔE {:.3} off NEEDS YOU's: ASKED's falls back", apart(wait, p.focus_ch));
            }
            fallback += usize::from(asked != p.focus_ch);
            min = min.min(d);
            n += 1;
        }
    }
    eprintln!("dots: {n} theme × accent cases, least ΔE {min:.3}, {fallback} fall back");
}

// ── the window ────────────────────────────────────────────────────────

type Win = (AnyWindowHandle, Entity<AppView>);

/// The `--offline` demo's window (as `test_kit::open_at`), its synthetic
/// daemon answering: attaches and card answers alike. What would have
/// gone to a daemon is the view's record (`AppView::card_sends`).
fn open(cx: &mut TestAppContext) -> Win {
    let (w, h) = (1440., 900.);
    let (window, view) = cx.update(|cx| {
        gpui_kit::init(cx);
        Theme::change(ThemeMode::Dark, None, cx);
        crate::fonts::register(cx);
        cx.set_app_identity("synaps-desktop", "Synaps");
        let (theme, raw, _, _) = crate::theme::resolve_theme(None, None, None, None, None);
        let text = crate::theme::Panels::default().text_size;
        crate::theme::apply(crate::theme::Choice { theme, raw, accent: None, text }, cx);
        crate::app::bind_keys(cx);
        let bounds = Bounds { origin: Default::default(), size: size(px(w), px(h)) };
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
    let _ = cx.update_window(window, |_, w, _| w.activate_window());
    wait(cx, window, &view, 1000);
    (window, view)
}

/// One more window of the same app (`open`'s, without setting the app up
/// again).
fn another(cx: &mut TestAppContext) -> Win {
    let (window, view) = cx.update(|cx| {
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
    let _ = cx.update_window(window, |_, w, _| w.activate_window());
    wait(cx, window, &view, 1000);
    (window, view)
}

fn wait(cx: &mut TestAppContext, w: AnyWindowHandle, view: &Entity<AppView>, ms: u64) {
    let d = Duration::from_millis(ms);
    view.read_with(cx, |v, _| v.fx.set_clock(v.fx.tick() + d));
    cx.executor().advance_clock(d);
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

/// What came plays out (rows arrive and grow): two seconds of frames.
fn play(cx: &mut TestAppContext, w: AnyWindowHandle, view: &Entity<AppView>) {
    for _ in 0..40 {
        wait(cx, w, view, 50);
    }
}

/// Session `id` opened in a new tab (the demo answers its attach).
fn open_tab(cx: &mut TestAppContext, w: AnyWindowHandle, view: &Entity<AppView>, id: &str) {
    view.update(cx, |v, cx| {
        v.open_tab(crate::app::Open::Attach { session_id: id.into(), fallback: None, open: false }, crate::tabs::Place::New);
        cx.notify();
    });
    cx.run_until_parked();
    play(cx, w, view);
}

fn show_tab(cx: &mut TestAppContext, w: AnyWindowHandle, view: &Entity<AppView>, ix: usize) {
    view.update(cx, |v, cx| {
        v.focus_tab(ix);
        cx.notify();
    });
    cx.run_until_parked();
    play(cx, w, view);
}

/// A key pressed and let go, then the input clock on past the repeat
/// window ([`crate::app::next_press`], as `ui_tests::tap`: the app reads a
/// press of the same key within 30 ms of its release as a repeat).
fn key(cx: &mut TestAppContext, w: AnyWindowHandle, k: &str) {
    let keystroke = gpui_kit::Keystroke::parse_with_os(k, cx.update(|cx| cx.platform_info().os)).expect("a keystroke");
    let down = gpui_kit::PlatformInput::KeyDown(gpui_kit::KeyDownEvent {
        keystroke: keystroke.clone(),
        is_held: false,
        prefer_character_input: false,
    });
    cx.update_window(w, |_, win, cx| {
        win.dispatch_event(down, cx);
    })
    .expect("the window");
    cx.run_until_parked();
    cx.update_window(w, |_, win, cx| {
        win.dispatch_event(gpui_kit::PlatformInput::KeyUp(gpui_kit::KeyUpEvent { keystroke }), cx);
    })
    .expect("the window");
    cx.run_until_parked();
    settle(cx, w, 8);
    crate::app::next_press();
}

fn has(cx: &mut TestAppContext, w: AnyWindowHandle, sel: String) -> bool {
    VisualTestContext::from_window(w, cx).debug_bounds(String::leak(sel)).is_some()
}

fn center(cx: &mut TestAppContext, w: AnyWindowHandle, sel: String) -> Point<Pixels> {
    VisualTestContext::from_window(w, cx).debug_bounds(String::leak(sel.clone())).unwrap_or_else(|| panic!("{sel} drawn")).center()
}

fn click(cx: &mut TestAppContext, w: AnyWindowHandle, sel: String) {
    let position = center(cx, w, sel);
    let mut vcx = VisualTestContext::from_window(w, cx);
    vcx.simulate_event(MouseMoveEvent { position, pressed_button: None, modifiers: Modifiers::default() });
    vcx.simulate_event(MouseDownEvent {
        button: MouseButton::Left,
        position,
        modifiers: Modifiers::default(),
        click_count: 1,
        first_mouse: false,
    });
    vcx.simulate_event(MouseUpEvent { button: MouseButton::Left, position, modifiers: Modifiers::default(), click_count: 1 });
    vcx.run_until_parked();
    settle(cx, w, 8);
}

/// The session on screen.
fn shown(cx: &mut TestAppContext, view: &Entity<AppView>) -> Option<String> {
    view.read_with(cx, |v, _| v.model.lives[v.panes.cur.live].active.as_ref().map(|a| a.session_id.clone()))
}

fn tab_of(cx: &mut TestAppContext, view: &Entity<AppView>, s: &str) -> u64 {
    view.read_with(cx, |v, _| v.model.tabs.iter().find(|t| t.session.as_deref() == Some(s)).map(|t| t.id).expect("its tab"))
}

/// Card `tool`'s row: its id, and whether it is in the list's view.
fn row(cx: &mut TestAppContext, view: &Entity<AppView>, tool: &str) -> Option<(u64, bool)> {
    view.read_with(cx, |v, _| {
        let items = v.model.lives[v.panes.cur.live].transcript.items();
        let (ix, d) = v.panes.cur.disp.iter().enumerate().find(|(_, d)| {
            d.kind == crate::turns::Kind::Ask && items.get(d.item).and_then(|i| i.tool.as_ref()).is_some_and(|t| t.tool_id == tool)
        })?;
        let view_b = v.panes.cur.list.viewport_bounds();
        let seen = v.panes.cur.list.bounds_for_item(ix).is_some_and(|b| b.top() < view_b.bottom() && b.bottom() > view_b.top());
        Some((d.id, seen))
    })
}

/// The card's controls armed (`crate::app::ARM` past their first paint).
fn arm(cx: &mut TestAppContext, view: &Entity<AppView>, row: u64) {
    let at = view.read_with(cx, |v, _| v.panes.cur.ask_shown.borrow().iter().filter(|((r, _), _)| *r == row).map(|(_, t)| *t).max());
    crate::app::pin_arm_clock(Some(at.expect("its controls were drawn") + crate::app::ARM));
}

fn sends(cx: &mut TestAppContext, view: &Entity<AppView>) -> Vec<crate::deliver::Outgoing> {
    view.read_with(cx, |v, _| v.card_sends.clone())
}

/// Session events on the attachment on screen, as the client hands them over.
fn heard(cx: &mut TestAppContext, w: AnyWindowHandle, view: &Entity<AppView>, events: Vec<Value>) {
    let (seq, sid) = view.read_with(cx, |v, _| {
        let l = &v.model.lives[v.panes.cur.live];
        (l.attachment().expect("attached"), l.active.as_ref().unwrap().session_id.clone())
    });
    view.update(cx, |v, cx| {
        let batch = events
            .into_iter()
            .map(|e| {
                let ev = decode_event(&e).unwrap_or_else(|err| panic!("{err}: {e}"));
                synaps_client::Event::session(seq, sid.clone(), 0, ev, Arc::new(e))
            })
            .collect();
        v.apply_batch(batch, cx);
    });
    cx.run_until_parked();
    settle(cx, w, 8);
}

/// `events` decoded as the client hands them over, on attachment `seq`.
fn session_events(seq: u64, sid: &str, events: Vec<Value>) -> Vec<Event> {
    events
        .into_iter()
        .map(|e| {
            let ev = decode_event(&e).unwrap_or_else(|err| panic!("{err}: {e}"));
            Event::session(seq, sid.to_string(), 0, ev, Arc::new(e))
        })
        .collect()
}

/// The history's messages of card `card` asked by call `tool`: the call
/// and its result.
fn card_messages(tool: &str, card: &str, input: &Value) -> (Vec<Value>, String) {
    let (doc, wait) = match cards_spec::parse_input(input).unwrap() {
        cards_spec::Input::Create { doc, wait } => (doc, wait),
        cards_spec::Input::Close(_) => unreachable!(),
    };
    let result = format!(
        "{}\nIts answer will come as a user message starting \"[card {card}]\".",
        cards_spec::Envelope::showing(cards_spec::CardId::parse(card).unwrap(), &doc, wait)
    );
    let messages = vec![
        json!({"role": "user", "content": "go"}),
        json!({"role": "assistant", "content": [{"type": "tool_use", "id": tool, "name": "cards_ui", "input": input}]}),
        json!({"role": "user", "content": [{"type": "tool_result", "tool_use_id": tool, "content": result}]}),
    ];
    (messages, result)
}

/// A turn on attachment `seq` that asks `input` as card `card` (call
/// `tool`) and ends, as the daemon streams it, then its history appended
/// after the first `base_len` messages.
fn card_turn(seq: u64, sid: &str, base_len: usize, tool: &str, card: &str, input: &Value) -> Vec<Event> {
    let (messages, result) = card_messages(tool, card, input);
    let llm = |v: Value| json!({"ev": "stream", "event": v});
    let mut out = session_events(
        seq,
        sid,
        vec![
            json!({"ev": "turn_started", "turn_baseline": 40, "trigger": "user", "user_text": "go"}),
            llm(json!({"kind": "llm", "llm": "response_start"})),
            llm(json!({"kind": "llm", "llm": "tool_use_start", "tool_name": "cards_ui", "tool_id": tool})),
            llm(json!({"kind": "llm", "llm": "tool_use", "tool_name": "cards_ui", "tool_id": tool, "input": input})),
            llm(json!({"kind": "llm", "llm": "tool_result", "tool_id": tool, "result": result})),
            llm(json!({"kind": "session", "session": "done"})),
            json!({"ev": "idle"}),
        ],
    );
    out.push(Event::History {
        attach_seq: seq,
        session_id: sid.to_string(),
        seq: 0,
        update: HistoryUpdate::Append { base_len, messages },
        hashed: None,
    });
    out
}

/// The attachment on screen: its seq and session.
fn here(cx: &mut TestAppContext, view: &Entity<AppView>) -> (u64, String) {
    view.read_with(cx, |v, _| {
        let l = &v.model.lives[v.panes.cur.live];
        (l.attachment().expect("attached"), l.active.as_ref().unwrap().session_id.clone())
    })
}

fn batch(cx: &mut TestAppContext, w: AnyWindowHandle, view: &Entity<AppView>, events: Vec<Event>) {
    view.update(cx, |v, cx| v.apply_batch(events, cx));
    cx.run_until_parked();
    play(cx, w, view);
}

/// The agent asks `input` live as card `card` (call `tool`) on the
/// attachment on screen, and its turn ends; the round's history lands.
fn ask_live(cx: &mut TestAppContext, w: AnyWindowHandle, view: &Entity<AppView>, tool: &str, card: &str, input: Value) {
    let (seq, sid) = here(cx, view);
    let base_len = view.read_with(cx, |v, _| v.model.lives[v.panes.cur.live].transcript.history_len());
    batch(cx, w, view, card_turn(seq, &sid, base_len, tool, card, &input));
}

/// What the OS was shown, and what was taken down.
fn told(cx: &mut TestAppContext) -> (Vec<gpui_kit::SystemNotification>, Vec<String>) {
    (cx.shown_system_notifications(), cx.dismissed_system_notifications().iter().map(|t| t.to_string()).collect())
}

fn away(cx: &mut TestAppContext, w: AnyWindowHandle, view: &Entity<AppView>) {
    VisualTestContext::from_window(w, cx).deactivate_window();
    settle(cx, w, 8);
    assert!(!view.read_with(cx, |v, _| v.window_active), "the window away");
}

fn landed(cx: &mut TestAppContext, view: &Entity<AppView>) -> Option<(String, String)> {
    view.read_with(cx, |v, _| v.lookout.landed.as_ref().map(|k| (k.session.clone(), k.tool_id.clone())))
}

fn click_note(cx: &mut TestAppContext, w: AnyWindowHandle, view: &Entity<AppView>, tag: &str) {
    cx.simulate_system_notification_response(SystemNotificationResponse { tag: tag.to_string().into(), action_id: None });
    cx.run_until_parked();
    play(cx, w, view);
}

const SHIP: &str = "Run the migration on staging now?";

fn wait_card(q: &str) -> Value {
    json!({"question": q, "wait": true, "options": ["Yes", "No"]})
}

/// The window's first tab on screen, `ASKS` (a wait card and an open one)
/// in a background tab, as last seen.
fn asks_behind(cx: &mut TestAppContext) -> Win {
    let (w, view) = open(cx);
    open_tab(cx, w, &view, ASKS);
    assert_eq!(shown(cx, &view).as_deref(), Some(ASKS));
    show_tab(cx, w, &view, 0);
    assert_ne!(shown(cx, &view).as_deref(), Some(ASKS), "back on the first tab");
    (w, view)
}

/// F10 by mouse, 2 clicks (§7): `ASKS` waits in a background tab, whose
/// dot says so as last seen (hollow: its tab cache, unverified); the rail
/// and the tab don't say NEEDS YOU of it. A click on the dot shows the
/// session, whose attach confirms the card, and lands on it, in view; then
/// its dot is filled (live). One click on an armed option answers it:
/// exactly one `Submit` of its message, on its attachment.
#[gpui_kit::test]
fn f10_the_tab_dot_then_an_option(cx: &mut TestAppContext) {
    let (w, view) = asks_behind(cx);
    view.update(cx, |v, _| v.client = None);
    let tab = tab_of(cx, &view, ASKS);
    let (live, seen) = view.read_with(cx, |v, _| (v.model.presence.of(ASKS), v.model.presence.last_seen(ASKS)));
    assert_eq!((live, seen), (Count::default(), Count { wait: 1, asked: 1 }), "as last seen: never NEEDS YOU");
    assert!(has(cx, w, format!("tab {tab} last-seen")) && !has(cx, w, format!("tab {tab} dot")), "its tab's dot, hollow");
    let others: Vec<u64> = view.read_with(cx, |v, _| v.model.tabs.iter().map(|t| t.id).filter(|t| *t != tab).collect());
    for t in others {
        assert!(!has(cx, w, format!("tab {t} dot")) && !has(cx, w, format!("tab {t} last-seen")), "no card, no dot");
    }
    // Click 1: the dot.
    click(cx, w, format!("tab {tab} last-seen"));
    play(cx, w, &view);
    assert_eq!(shown(cx, &view).as_deref(), Some(ASKS), "its session on screen");
    assert_eq!(landed(cx, &view), Some((ASKS.to_string(), "toolu_a8".to_string())), "on its wait card (the D2b seam)");
    assert_eq!(view.read_with(cx, |v, _| v.model.presence.of(ASKS)), Count { wait: 1, asked: 1 }, "live now");
    assert!(has(cx, w, format!("tab {tab} dot")), "its dot filled");
    let (id, seen) = row(cx, &view, "toolu_a8").expect("its row");
    assert!(seen, "the card in view");
    // Click 2: an option, once armed.
    arm(cx, &view, id);
    click(cx, w, format!("ask-option {id} 1"));
    let s = sends(cx, &view);
    assert_eq!(s.len(), 1, "one answer");
    assert!(s[0].text.starts_with("[card c0p6r4n] ") && s[0].text.contains(SHIP), "{:?}", s[0].text);
    assert!(!s[0].busy, "a Submit: the session idle");
    let seq = view.read_with(cx, |v, _| v.model.lives[v.panes.cur.live].attachment());
    assert_eq!(Some(s[0].seq), seq, "on its attachment");
    crate::app::pin_arm_clock(None);
}

/// F10 by keys (§7: Ctrl+Shift+J, then a key): from another session,
/// Ctrl+Shift+J shows the session of the first waiting card (a wait card
/// before an older open one) and lands on it, in view; keyboard entry is
/// D2b's (the seam records the card). Pressed again (a new press:
/// [`crate::app::next_press`]), it stays. With no card open anywhere it
/// does nothing.
#[gpui_kit::test]
fn f10_ctrl_shift_j_lands_on_the_oldest_waiting_card(cx: &mut TestAppContext) {
    let (w, view) = open(cx);
    key(cx, w, "ctrl-shift-j");
    assert_eq!(landed(cx, &view), None, "nothing waits: nothing");
    open_tab(cx, w, &view, ASK_OPEN);
    open_tab(cx, w, &view, ASKS);
    show_tab(cx, w, &view, 0);
    let first = shown(cx, &view);
    // ASK_OPEN's open card is not waited on: ASKS's wait card goes first.
    key(cx, w, "ctrl-shift-j");
    play(cx, w, &view);
    assert_eq!(shown(cx, &view).as_deref(), Some(ASKS));
    assert_eq!(landed(cx, &view), Some((ASKS.into(), "toolu_a8".into())));
    assert!(row(cx, &view, "toolu_a8").is_some_and(|r| r.1), "in view");
    key(cx, w, "ctrl-shift-j");
    play(cx, w, &view);
    assert_eq!(shown(cx, &view).as_deref(), Some(ASKS), "again: the same card");
    assert_ne!(first.as_deref(), Some(ASKS));
}

/// F12: a wait card that comes while the window is away notifies once:
/// its session's name, its question, a tag of its own, through a task of
/// its own (Shady #83 P3-2). Its click brings the window up and lands on
/// the card (scrolled away meanwhile), and one option click answers it.
/// The answer on its way takes the notification down with the card
/// (P2-6); not sent, the card waits again, and is never told again
/// (P2-1). A card an attach brings, an open card, and any card with
/// `notify.cards` off notify nothing.
#[gpui_kit::test]
fn f12_a_wait_card_that_comes_while_away_notifies_once(cx: &mut TestAppContext) {
    let (w, view) = open(cx);
    view.update(cx, |v, _| v.client = None);
    open_tab(cx, w, &view, ASK_OPEN);
    away(cx, w, &view);
    // An attach's wait card (ASK_FORM's) was there before: nothing.
    open_tab(cx, w, &view, ASK_FORM);
    assert!(cx.shown_system_notifications().is_empty(), "an attach's card: no notification");
    show_tab(cx, w, &view, 1);
    assert_eq!(shown(cx, &view).as_deref(), Some(ASK_OPEN));
    assert!(cx.shown_system_notifications().is_empty(), "nor a switch's attach");
    // An open card comes: nothing.
    let note = json!({"question": "Keep the old log format too?", "options": ["Yes", "No"]});
    ask_live(cx, w, &view, "toolu_n1", "c3n9w2a", note);
    assert!(cx.shown_system_notifications().is_empty(), "ASKED: no notification");
    // A wait card comes: one, posted from its own task.
    let cut = json!({"question": "Cut the old log format over tonight?", "wait": true, "options": ["Tonight", "Tomorrow"]});
    let (seq, sid) = here(cx, &view);
    let base_len = view.read_with(cx, |v, _| v.model.lives[v.panes.cur.live].transcript.history_len());
    view.update(cx, |v, cx| v.apply_batch(card_turn(seq, &sid, base_len, "toolu_n2", "c3n9w2b", &cut), cx));
    assert!(cx.shown_system_notifications().is_empty(), "the batch only queues it");
    cx.run_until_parked();
    play(cx, w, &view);
    let (shown_n, _) = told(cx);
    assert_eq!(shown_n.len(), 1, "one notification: {shown_n:?}");
    assert_eq!(shown_n[0].title.as_ref(), "Needs you · Relay log levels");
    assert_eq!(shown_n[0].body.as_ref(), "Cut the old log format over tonight?");
    assert!(shown_n[0].tag.len() <= 64);
    let tag = shown_n[0].tag.to_string();
    wait(cx, w, &view, 500);
    heard(cx, w, &view, vec![json!({"ev": "idle"})]);
    assert_eq!(cx.shown_system_notifications().len(), 1, "once");
    // The list scrolled away from it (the synthetic daemon never had this
    // card: a switch's re-attach would fold it away), then its click.
    view.update(cx, |v, cx| {
        v.panes.cur.list.scroll_to(gpui_kit::ListOffset { item_ix: 0, offset_in_item: px(0.) });
        cx.notify();
    });
    settle(cx, w, 8);
    assert!(row(cx, &view, "toolu_n2").is_some_and(|r| !r.1), "out of view");
    click_note(cx, w, &view, &tag);
    assert!(view.read_with(cx, |v, _| v.window_active), "the window up");
    assert_eq!(shown(cx, &view).as_deref(), Some(ASK_OPEN), "its session");
    assert_eq!(landed(cx, &view), Some((ASK_OPEN.into(), "toolu_n2".into())));
    let (id, seen) = row(cx, &view, "toolu_n2").expect("its row");
    assert!(seen, "in view");
    arm(cx, &view, id);
    // The synthetic daemon takes the answer and never echoes it: on its way.
    view.update(cx, |v, _| v.synthetic_tx = Some(async_channel::unbounded().0));
    click(cx, w, format!("ask-option {id} 1"));
    let s = sends(cx, &view);
    assert_eq!(s.len(), 1, "one answer");
    assert!(s[0].text.starts_with("[card c3n9w2b] "), "{:?}", s[0].text);
    crate::app::pin_arm_clock(None);
    // On its way: the card no longer waits, its notification is taken down.
    play(cx, w, &view);
    assert!(view.read_with(cx, |v, _| v.model.presence.get(ASK_OPEN, "toolu_n2").is_none()), "sending: not waiting");
    assert!(told(cx).1.contains(&tag), "taken down with its card");
    assert_eq!(view.read_with(cx, |v, _| v.lookout.notes.len()), 0);
    // Not sent (refused): it waits again, and the OS is not told again.
    away(cx, w, &view);
    view.update(cx, |v, cx| {
        v.model.memos.on(ASK_OPEN, cards_spec::memo::Event::Refused { reason: "not attached" }, Instant::now());
        cx.notify();
    });
    play(cx, w, &view);
    assert!(view.read_with(cx, |v, _| v.model.presence.get(ASK_OPEN, "toolu_n2").is_some_and(|c| c.live && c.wait)), "not sent: it waits");
    heard(cx, w, &view, vec![json!({"ev": "idle"})]);
    assert_eq!(cx.shown_system_notifications().len(), 1, "the same binding: never told twice");
    // Off: nothing.
    view.update(cx, |v, _| v.app_settings.quiet = true);
    ask_live(cx, w, &view, "toolu_n3", "c3n9w2c", wait_card("And the archive?"));
    assert_eq!(cx.shown_system_notifications().len(), 1, "notify.cards off: none");
}

/// Shady #83 P2-1: a history that drops a told card (a rewind) and then
/// brings the same binding back appended: not new, not told again.
#[gpui_kit::test]
fn a_card_dropped_and_brought_back_is_not_new(cx: &mut TestAppContext) {
    let (w, view) = open(cx);
    view.update(cx, |v, _| v.client = None);
    open_tab(cx, w, &view, ASK_OPEN);
    away(cx, w, &view);
    let base: Vec<Value> = match crate::demo::attach(ASK_OPEN, 1).remove(0) {
        Event::Attached { attached, .. } => attached.conversation.api_messages,
        _ => unreachable!(),
    };
    let input = wait_card("Roll the relay back?");
    ask_live(cx, w, &view, "toolu_r1", "c7r1aaa", input.clone());
    let (shown_n, _) = told(cx);
    assert_eq!(shown_n.len(), 1);
    let (seq, sid) = here(cx, &view);
    let hist = |update| Event::History { attach_seq: seq, session_id: sid.clone(), seq: 0, update, hashed: None };
    batch(cx, w, &view, vec![hist(HistoryUpdate::Replace { messages: base.clone() })]);
    assert!(view.read_with(cx, |v, _| v.model.presence.get(ASK_OPEN, "toolu_r1").is_none()), "dropped");
    assert!(told(cx).1.contains(&shown_n[0].tag.to_string()), "its notification taken down");
    let (messages, _) = card_messages("toolu_r1", "c7r1aaa", &input);
    batch(cx, w, &view, vec![hist(HistoryUpdate::Append { base_len: base.len(), messages })]);
    assert!(view.read_with(cx, |v, _| v.model.presence.get(ASK_OPEN, "toolu_r1").is_some()), "back");
    assert_eq!(cx.shown_system_notifications().len(), 1, "the same binding: not new");
}

/// Shady #83 P2-2, missed: the attach and a wait card that comes live
/// after it, drained in one pump batch: the card came after the attach,
/// and is told.
#[gpui_kit::test]
fn a_card_in_its_attachs_own_batch_is_told(cx: &mut TestAppContext) {
    let (w, view) = open(cx);
    view.update(cx, |v, _| {
        v.client = None;
        v.attach_source = Some(Box::new(|sid: &str, seq: u64| {
            let mut evs = crate::demo::attach(sid, seq);
            if sid == ASK_OPEN {
                let base_len = match &evs[0] {
                    Event::Attached { attached, .. } => attached.conversation.api_messages.len(),
                    _ => unreachable!(),
                };
                evs.extend(card_turn(seq, sid, base_len, "toolu_b1", "c7b1aaa", &wait_card("Bump the relay's log level?")));
            }
            evs
        }));
    });
    away(cx, w, &view);
    open_tab(cx, w, &view, ASK_OPEN);
    let (shown_n, _) = told(cx);
    assert_eq!(shown_n.len(), 1, "{shown_n:?}");
    assert_eq!(shown_n[0].body.as_ref(), "Bump the relay's log level?");
}

/// Shady #83 P2-2, spurious: a reconnect's snapshot brings a wait card
/// asked while the link was down: there before, never told. One that
/// comes live after it is.
#[gpui_kit::test]
fn a_reconnects_snapshot_is_not_news(cx: &mut TestAppContext) {
    let (w, view) = open(cx);
    view.update(cx, |v, _| v.client = None);
    open_tab(cx, w, &view, ASK_OPEN);
    away(cx, w, &view);
    let (seq, sid) = here(cx, &view);
    let mut evs = crate::demo::attach(ASK_OPEN, seq);
    if let Event::Attached { attached, reconnect, .. } = &mut evs[0] {
        let (messages, _) = card_messages("toolu_d1", "c7d1aaa", &wait_card("Asked while you were away?"));
        attached.conversation.api_messages.extend(messages);
        attached.conversation.messages_len = attached.conversation.api_messages.len();
        *reconnect = true;
    }
    let mut all = vec![Event::Reattaching { attach_seq: seq, session_id: sid.clone(), reason: "reload".into() }];
    all.extend(evs);
    batch(cx, w, &view, all);
    assert!(view.read_with(cx, |v, _| v.model.presence.get(ASK_OPEN, "toolu_d1").is_some_and(|c| c.live)), "it waits");
    assert!(cx.shown_system_notifications().is_empty(), "the reconnect's snapshot: there before");
    ask_live(cx, w, &view, "toolu_d2", "c7d2aaa", wait_card("And now?"));
    assert_eq!(cx.shown_system_notifications().len(), 1, "a live one after it");
}

/// Shady #83 P2-3: a background tab's card is as last seen: hollow dot,
/// never NEEDS YOU, the top bar's count, or a notification. Meanwhile
/// `change` happens to the session elsewhere; a click on its dot opens
/// the tab, whose attach says the card no longer waits: nothing lands,
/// and the last-seen dot goes.
fn last_seen_then(cx: &mut TestAppContext, change: fn(&mut Vec<Value>), still_open: bool) {
    let (w, view) = open(cx);
    let changed = Rc::new(Cell::new(false));
    let flag = changed.clone();
    view.update(cx, |v, _| {
        v.client = None;
        v.attach_source = Some(Box::new(move |sid: &str, seq: u64| {
            let mut evs = crate::demo::attach(sid, seq);
            if sid == ASKS
                && flag.get()
                && let Some(Event::Attached { attached, .. }) = evs.first_mut()
            {
                change(&mut attached.conversation.api_messages);
                attached.conversation.messages_len = attached.conversation.api_messages.len();
            }
            evs
        }));
    });
    open_tab(cx, w, &view, ASKS);
    let tab = tab_of(cx, &view, ASKS);
    assert_eq!(view.read_with(cx, |v, _| v.model.presence.of(ASKS)), Count { wait: 1, asked: 1 }, "live");
    assert!(has(cx, w, format!("tab {tab} dot")));
    away(cx, w, &view);
    show_tab(cx, w, &view, 0);
    let meta: SessionMeta = serde_json::from_value(json!({"id": ASKS, "lifecycle": "live"})).unwrap();
    view.read_with(cx, |v, _| {
        assert_eq!(v.model.presence.of(ASKS), Count::default(), "as last seen: not counted");
        assert_eq!(v.model.presence.last_seen(ASKS), Count { wait: 1, asked: 1 });
        assert!(!matches!(v.model.fact(&meta), Rail::NeedsYou | Rail::Asked), "not NEEDS YOU, not ASKED");
        assert!(v.model.attention().all(|s| s.id != ASKS), "not in the top bar's count");
    });
    assert!(has(cx, w, format!("tab {tab} last-seen")) && !has(cx, w, format!("tab {tab} dot")), "hollow");
    assert!(cx.shown_system_notifications().is_empty(), "never notified");
    // Elsewhere, meanwhile; then its dot.
    changed.set(true);
    click(cx, w, format!("tab {tab} last-seen"));
    play(cx, w, &view);
    assert_eq!(shown(cx, &view).as_deref(), Some(ASKS), "its tab, attached again");
    view.read_with(cx, |v, _| {
        assert!(v.model.presence.get(ASKS, "toolu_a8").is_none(), "the attach says it no longer waits");
        assert!(v.lookout.land.is_none() && v.lookout.landed.is_none(), "nothing landed");
        assert_eq!(v.model.presence.of(ASKS), Count { wait: 0, asked: usize::from(still_open) });
    });
    assert!(!has(cx, w, format!("tab {tab} last-seen")), "the last-seen dot gone");
    assert_eq!(has(cx, w, format!("tab {tab} dot")), still_open, "ASKED's dot only for the open card left");
    assert!(cx.shown_system_notifications().is_empty());
}

/// The ship card's input, from `ASKS`'s history.
fn ship_input(messages: &[Value]) -> Value {
    messages
        .iter()
        .flat_map(|m| m["content"].as_array().into_iter().flatten())
        .find(|b| b["id"] == "toolu_a8")
        .map(|b| b["input"].clone())
        .expect("the ship card")
}

#[gpui_kit::test]
fn a_last_seen_card_answered_elsewhere_lands_nowhere(cx: &mut TestAppContext) {
    last_seen_then(
        cx,
        |m| {
            let input = ship_input(m);
            let cards_spec::Input::Create { doc, .. } = cards_spec::parse_input(&input).unwrap() else { unreachable!() };
            let reply = cards_spec::Reply::Answer(cards_spec::parse_answer(&doc, &json!({"choice": "Run it now"})).unwrap());
            let id = CardId::parse("c0p6r4n").unwrap();
            m.push(json!({"role": "user", "content": cards_spec::message::build(&id, &doc, &reply)}));
        },
        true,
    );
}

#[gpui_kit::test]
fn a_last_seen_card_closed_elsewhere_lands_nowhere(cx: &mut TestAppContext) {
    last_seen_then(
        cx,
        |m| {
            m.push(json!({"role": "assistant", "content": [
                {"type": "tool_use", "id": "toolu_x9", "name": "cards_ui", "input": {"close": "c0p6r4n"}}]}));
            m.push(json!({"role": "user", "content": [
                {"type": "tool_result", "tool_use_id": "toolu_x9", "content": "Card c0p6r4n closed (cards/1)."}]}));
        },
        true,
    );
}

#[gpui_kit::test]
fn a_last_seen_card_compacted_away_lands_nowhere(cx: &mut TestAppContext) {
    last_seen_then(cx, |m| *m = vec![json!({"role": "user", "content": "Summary: tokens moved to Postgres; staging next."})], false);
}

#[gpui_kit::test]
fn a_last_seen_card_gone_with_new_lands_nowhere(cx: &mut TestAppContext) {
    last_seen_then(cx, Vec::clear, false);
}

/// Shady #83 P2-4: a notification's click is checked before anything
/// moves. Its card answered (its history says so): the notification was
/// taken down as the card resolved, and its click does nothing. Its tab
/// closed: taken down, and its click never opens the tab again. A tag the
/// window still holds for a card that no longer waits: taken down, and
/// nothing moves.
#[gpui_kit::test]
fn a_stale_notification_click_does_nothing(cx: &mut TestAppContext) {
    let (w, view) = open(cx);
    view.update(cx, |v, _| v.client = None);
    open_tab(cx, w, &view, ASK_OPEN);
    away(cx, w, &view);
    let input = wait_card("Ship the relay?");
    ask_live(cx, w, &view, "toolu_s1", "c7s1aaa", input.clone());
    let tag1 = told(cx).0[0].tag.to_string();
    // Answered (elsewhere: its history appended).
    let (seq, sid) = here(cx, &view);
    let base_len = view.read_with(cx, |v, _| v.model.lives[v.panes.cur.live].transcript.history_len());
    let cards_spec::Input::Create { doc, .. } = cards_spec::parse_input(&input).unwrap() else { unreachable!() };
    let reply = cards_spec::Reply::Answer(cards_spec::parse_answer(&doc, &json!({"choice": "Yes"})).unwrap());
    let answer = json!({"role": "user", "content": cards_spec::message::build(&CardId::parse("c7s1aaa").unwrap(), &doc, &reply)});
    let update = HistoryUpdate::Append { base_len, messages: vec![answer] };
    batch(cx, w, &view, vec![Event::History { attach_seq: seq, session_id: sid, seq: 0, update, hashed: None }]);
    assert!(told(cx).1.contains(&tag1), "answered: taken down");
    show_tab(cx, w, &view, 0);
    let before = (shown(cx, &view), view.read_with(cx, |v, _| v.model.tabs.len()));
    click_note(cx, w, &view, &tag1);
    assert_eq!((shown(cx, &view), view.read_with(cx, |v, _| v.model.tabs.len())), before, "a stale click: nothing moves");
    assert!(view.read_with(cx, |v, _| v.lookout.land.is_none() && !v.window_active), "no landing, the window left where it was");
    // Its tab closed.
    show_tab(cx, w, &view, 1);
    ask_live(cx, w, &view, "toolu_s2", "c7s2aaa", wait_card("And the gateway?"));
    let tag2 = told(cx).0.last().unwrap().tag.to_string();
    assert_ne!(tag2, tag1);
    show_tab(cx, w, &view, 0);
    assert!(view.read_with(cx, |v, _| v.lookout.notes.card(&tag2).is_some()), "its card as last seen: still up");
    let ix = view.read_with(cx, |v, _| v.model.tabs.find(ASK_OPEN)).expect("its tab");
    view.update(cx, |v, cx| {
        v.close_tab(ix);
        cx.notify();
    });
    play(cx, w, &view);
    assert!(told(cx).1.contains(&tag2), "its tab closed: taken down");
    click_note(cx, w, &view, &tag2);
    view.read_with(cx, |v, _| {
        assert_eq!(v.model.tabs.find(ASK_OPEN), None, "never opened again");
        assert!(v.lookout.land.is_none());
    });
    assert_ne!(shown(cx, &view).as_deref(), Some(ASK_OPEN), "never attached again");
    // A tag still held for a card that no longer waits (a click racing its
    // resolution): checked first, taken down, nothing moves.
    let gone = Key { session: ASK_OPEN.into(), tool_id: "toolu_s2".into(), card: CardId::parse("c7s2aaa").unwrap() };
    let note = crate::notify::note(&gone, "Relay log levels", "And the gateway?");
    let tag3 = note.tag.clone();
    view.update(cx, |v, cx| v.lookout.notes.post(gone, note, cx));
    cx.run_until_parked();
    click_note(cx, w, &view, &tag3);
    view.read_with(cx, |v, _| {
        assert!(v.lookout.notes.card(&tag3).is_none(), "taken down");
        assert_eq!(v.model.tabs.find(ASK_OPEN), None);
        assert!(v.lookout.land.is_none());
    });
}

/// Shady #83 P2-8: Ctrl+Shift+J while a field composes (an IME's marked
/// text) is the IME's: nothing moves, the composition stays. Over a
/// session whose authorize prompt waits, in the palette's field: the
/// prompt untouched too. Then in the composer of a session without one.
/// Committed, it jumps to the card (never the prompt: its keys are
/// Ctrl+J's).
#[gpui_kit::test]
fn ctrl_shift_j_leaves_a_composition_to_the_ime(cx: &mut TestAppContext) {
    let (w, view) = asks_behind(cx);
    let prompts = |cx: &mut TestAppContext| view.read_with(cx, |v, _| v.model.lives[v.panes.cur.live].transcript.pending_prompts().len());
    let first = shown(cx, &view);
    assert_eq!(prompts(cx), 1, "the first session's authorize prompt waits");
    let mark = |cx: &mut TestAppContext, f: &dyn Fn(&mut Window, &mut App)| {
        cx.update_window(w, |_, window, cx| f(window, cx)).expect("the window");
        settle(cx, w, 8);
    };
    let composing =
        |cx: &mut TestAppContext| cx.update_window(w, |_, window, cx| view.update(cx, |v, cx| v.composing_now(window, cx))).unwrap();
    // The palette's field, over the prompt.
    let p = view.read_with(cx, |v, _| v.palette_input.clone());
    mark(cx, &|window, cx| {
        view.update(cx, |v, cx| v.open_palette(crate::palette::Mode::GoTo, window, cx));
        window.focus(&p.focus_handle(cx), cx);
        p.update(cx, |s, cx| EntityInputHandler::replace_and_mark_text_in_range(s, None, "じ", None, window, cx));
    });
    assert!(composing(cx), "the palette's field composes");
    key(cx, w, "ctrl-shift-j");
    play(cx, w, &view);
    assert_eq!(shown(cx, &view), first, "composing: nothing moves");
    assert!(view.read_with(cx, |v, _| v.palette.is_some() && v.lookout.land.is_none()), "the palette stays, nothing lands");
    assert!(
        cx.update_window(w, |_, window, cx| p.update(cx, |s, cx| s.marked_text_range(window, cx))).unwrap().is_some(),
        "the composition stays"
    );
    assert_eq!(prompts(cx), 1, "the prompt untouched");
    mark(cx, &|window, cx| {
        p.update(cx, |s, cx| EntityInputHandler::unmark_text(s, window, cx));
        view.update(cx, |v, cx| v.close_palette(window, cx));
    });
    // The composer, on a session without a prompt (an idle one; the
    // window drives it, so its composer takes text).
    open_tab(cx, w, &view, crate::demo::IDLE_CPU);
    let c = view.read_with(cx, |v, _| v.panes.cur.composer.clone());
    view.update(cx, |v, cx| {
        v.owner_here = true;
        v.focus_composer(cx);
    });
    settle(cx, w, 8);
    mark(cx, &|window, cx| {
        c.update(cx, |s, cx| EntityInputHandler::replace_and_mark_text_in_range(s, None, "か", None, window, cx));
    });
    assert!(composing(cx), "the composer composes");
    key(cx, w, "ctrl-shift-j");
    play(cx, w, &view);
    assert_eq!(shown(cx, &view).as_deref(), Some(crate::demo::IDLE_CPU), "composing: nothing moves");
    assert!(view.read_with(cx, |v, _| v.lookout.land.is_none()));
    assert!(
        cx.update_window(w, |_, window, cx| c.update(cx, |s, cx| s.marked_text_range(window, cx))).unwrap().is_some(),
        "the composition stays"
    );
    mark(cx, &|window, cx| c.update(cx, |s, cx| EntityInputHandler::unmark_text(s, window, cx)));
    assert!(!composing(cx));
    key(cx, w, "ctrl-shift-j");
    play(cx, w, &view);
    assert_eq!(shown(cx, &view).as_deref(), Some(ASKS), "committed: the card");
    assert_eq!(landed(cx, &view), Some((ASKS.into(), "toolu_a8".into())));
}

/// Shady #83's guard in the pane's find bar too, one of the window's text
/// fields (`AppView::text_fields`): Ctrl+Shift+J while it composes moves
/// nothing, lands nothing, and the composition stays. Committed, it jumps
/// to the card.
#[gpui_kit::test]
fn ctrl_shift_j_leaves_a_find_bar_composition_to_the_ime(cx: &mut TestAppContext) {
    let (w, view) = asks_behind(cx);
    open_tab(cx, w, &view, crate::demo::IDLE_CPU);
    key(cx, w, crate::find_view::find_key(cfg!(target_os = "macos")));
    let f = view.read_with(cx, |v, _| v.panes.cur.search.input.clone()).expect("the find bar's field");
    let marked =
        |cx: &mut TestAppContext| cx.update_window(w, |_, window, cx| f.update(cx, |s, cx| s.marked_text_range(window, cx))).unwrap();
    cx.update_window(w, |_, window, cx| {
        assert!(f.read(cx).focus_handle(cx).is_focused(window), "the find bar has the keys");
        f.update(cx, |s, cx| EntityInputHandler::replace_and_mark_text_in_range(s, None, "か", None, window, cx));
    })
    .expect("the window");
    settle(cx, w, 8);
    assert!(marked(cx).is_some(), "the find bar composes");
    key(cx, w, "ctrl-shift-j");
    play(cx, w, &view);
    assert_eq!(shown(cx, &view).as_deref(), Some(crate::demo::IDLE_CPU), "composing: nothing moves");
    assert!(view.read_with(cx, |v, _| v.lookout.land.is_none()), "nothing lands");
    assert!(marked(cx).is_some(), "the composition stays");
    cx.update_window(w, |_, window, cx| f.update(cx, |s, cx| EntityInputHandler::unmark_text(s, window, cx))).expect("the window");
    settle(cx, w, 8);
    key(cx, w, "ctrl-shift-j");
    play(cx, w, &view);
    assert_eq!(shown(cx, &view).as_deref(), Some(ASKS), "committed: the card");
    assert_eq!(landed(cx, &view), Some((ASKS.into(), "toolu_a8".into())));
}

/// Where everything is: the focused pane, then each pane's session, tab
/// and scroll (following the tail, or its top: a list that follows moves
/// with what comes); a landing on its way, and the last one.
fn places(cx: &mut TestAppContext, view: &Entity<AppView>) -> String {
    view.read_with(cx, |v, _| {
        let mut out = format!("focused {:?};", v.panes.focused);
        for p in v.panes.iter() {
            let tabs = if p.id == v.panes.cur.id { &v.model.tabs } else { &p.parked.tabs };
            let session = v.model.lives[p.live].active.as_ref().map(|a| a.session_id.clone());
            let top = p.list.logical_scroll_top();
            let scroll =
                if p.list.is_following_tail() { "the tail".to_string() } else { format!("top {} {:?}", top.item_ix, top.offset_in_item) };
            out += &format!(" pane {:?}: {session:?} tab {:?} {scroll};", p.id, tabs.current().map(|t| t.id));
        }
        out + &format!(" land {:?} landed {:?}", v.lookout.land.as_ref().map(|l| l.key.clone()), v.lookout.landed)
    })
}

/// A left click at `at`, dispatched now (no frame after it).
fn press_at(window: &mut Window, cx: &mut App, at: Point<Pixels>) {
    window.dispatch_event(
        gpui_kit::PlatformInput::MouseMove(MouseMoveEvent { position: at, pressed_button: None, modifiers: Modifiers::default() }),
        cx,
    );
    let (button, click_count, modifiers) = (MouseButton::Left, 1, Modifiers::default());
    window.dispatch_event(
        gpui_kit::PlatformInput::MouseDown(MouseDownEvent { button, position: at, modifiers, click_count, first_mouse: false }),
        cx,
    );
    window.dispatch_event(gpui_kit::PlatformInput::MouseUp(MouseUpEvent { button, position: at, modifiers, click_count }), cx);
}

/// Key `k` down, dispatched now (no frame after it).
fn chord_now(window: &mut Window, cx: &mut App, k: &str) {
    let keystroke = gpui_kit::Keystroke::parse_with_os(k, cx.platform_info().os).expect("a keystroke");
    let down = gpui_kit::KeyDownEvent { keystroke, is_held: false, prefer_character_input: false };
    window.dispatch_event(gpui_kit::PlatformInput::KeyDown(down), cx);
}

/// Shady #83 R2-4: the composition guard is one policy over every text
/// field of the window ([`AppView::text_fields`]), D2a's card fields
/// too. In a split pane, a form's line field, its long field, and another
/// card's note, each composing in turn: Ctrl+Shift+J moves nothing (pane,
/// session, tab, scroll, landing), the composition stays, nothing is sent.
#[gpui_kit::test]
fn ctrl_shift_j_leaves_a_card_fields_composition_to_the_ime(cx: &mut TestAppContext) {
    let (w, view) = open(cx);
    view.update(cx, |v, _| {
        v.client = None;
        v.app_settings.split = true;
    });
    // ASKS in the first pane (its wait card older than any here); the
    // form's session in a second, focused.
    open_tab(cx, w, &view, ASKS);
    cx.update_window(w, |_, window, cx| view.update(cx, |v, cx| v.split_pane(None, window, cx))).expect("the window");
    play(cx, w, &view);
    open_tab(cx, w, &view, ASK_FORM);
    view.read_with(cx, |v, _| {
        assert_eq!(v.panes.iter().count(), 2, "split");
        assert!(v.model.presence.of(ASKS).wait > 0 && v.model.presence.of(ASK_FORM).wait > 0, "both live");
    });
    assert_eq!(shown(cx, &view).as_deref(), Some(ASK_FORM));
    let (f1, seen) = row(cx, &view, "toolu_f1").expect("the form's row");
    assert!(seen);
    arm(cx, &view, f1);
    let composing =
        |cx: &mut TestAppContext| cx.update_window(w, |_, window, cx| view.update(cx, |v, cx| v.composing_now(window, cx))).unwrap();
    let marked =
        |cx: &mut TestAppContext, f: &dyn Fn(&mut Window, &mut App) -> bool| cx.update_window(w, |_, window, cx| f(window, cx)).unwrap();
    let draft = |cx: &mut TestAppContext, tool: &str| {
        let key = (ASK_FORM.to_string(), tool.to_string());
        view.read_with(cx, move |v, _| {
            let d = &v.card_drafts[&key];
            (d.note.clone(), d.lines.values().cloned().collect::<Vec<_>>(), d.longs.values().cloned().collect::<Vec<_>>())
        })
    };
    // The line field, then the long one.
    click(cx, w, format!("ask-field {f1} batch"));
    let line = draft(cx, "toolu_f1").1.pop().expect("its line field");
    click(cx, w, format!("ask-field {f1} notes"));
    let long = draft(cx, "toolu_f1").2.pop().expect("its long field");
    // Another card's note (an option that asks for one).
    let input = json!({"question": "Ship it?", "wait": true, "options": ["Yes", {"label": "Not yet", "note": "What's missing?"}]});
    ask_live(cx, w, &view, "toolu_n1", "c7n1aaa", input);
    let (n1, seen) = row(cx, &view, "toolu_n1").expect("its row");
    assert!(seen);
    arm(cx, &view, n1);
    click(cx, w, format!("ask-option {n1} 2"));
    let note = draft(cx, "toolu_n1").0.expect("its note");
    type Kind<'a> =
        (&'a str, &'a dyn Fn(&mut Window, &mut App), &'a dyn Fn(&mut Window, &mut App) -> bool, &'a dyn Fn(&mut Window, &mut App));
    let compose_line = |window: &mut Window, cx: &mut App| {
        window.focus(&line.focus_handle(cx), cx);
        line.update(cx, |s, cx| EntityInputHandler::replace_and_mark_text_in_range(s, None, "か", None, window, cx));
    };
    let line_marked = |window: &mut Window, cx: &mut App| line.update(cx, |s, cx| s.marked_text_range(window, cx)).is_some();
    let commit_line = |window: &mut Window, cx: &mut App| line.update(cx, |s, cx| EntityInputHandler::unmark_text(s, window, cx));
    let compose_long = |window: &mut Window, cx: &mut App| {
        window.focus(&long.focus_handle(cx), cx);
        long.update(cx, |s, cx| EntityInputHandler::replace_and_mark_text_in_range(s, None, "き", None, window, cx));
    };
    let long_marked = |window: &mut Window, cx: &mut App| long.update(cx, |s, cx| s.marked_text_range(window, cx)).is_some();
    let commit_long = |window: &mut Window, cx: &mut App| long.update(cx, |s, cx| EntityInputHandler::unmark_text(s, window, cx));
    let compose_note = |window: &mut Window, cx: &mut App| {
        window.focus(&note.focus_handle(cx), cx);
        note.update(cx, |s, cx| EntityInputHandler::replace_and_mark_text_in_range(s, None, "く", None, window, cx));
    };
    let note_marked = |window: &mut Window, cx: &mut App| note.update(cx, |s, cx| s.marked_text_range(window, cx)).is_some();
    let commit_note = |window: &mut Window, cx: &mut App| note.update(cx, |s, cx| EntityInputHandler::unmark_text(s, window, cx));
    let kinds: [Kind; 3] = [
        ("line", &compose_line, &line_marked, &commit_line),
        ("long", &compose_long, &long_marked, &commit_long),
        ("note", &compose_note, &note_marked, &commit_note),
    ];
    for (name, compose, is_marked, commit) in kinds {
        cx.update_window(w, |_, window, cx| compose(window, cx)).unwrap();
        settle(cx, w, 8);
        assert!(composing(cx), "the {name} field composes");
        let before = places(cx, &view);
        key(cx, w, "ctrl-shift-j");
        play(cx, w, &view);
        assert_eq!(places(cx, &view), before, "the {name} field composing: nothing moves");
        assert!(marked(cx, is_marked), "the {name} field's composition stays");
        assert!(sends(cx, &view).is_empty(), "nothing sent");
        cx.update_window(w, |_, window, cx| commit(window, cx)).unwrap();
        settle(cx, w, 8);
        assert!(!composing(cx));
    }
    // Committed: the jump is the keys'.
    let before = places(cx, &view);
    key(cx, w, "ctrl-shift-j");
    play(cx, w, &view);
    assert_ne!(places(cx, &view), before, "committed: it jumps");
    crate::app::pin_arm_clock(None);
}

/// Shady #83 R2-5: a jump checks its card where it lives, now, before
/// anything moves; never the presence (derived after a batch, or as a
/// frame begins). A real press answers the only waiting card and, in the
/// same turn (no frame, no batch between), the jump (`by_dot`: the tab's
/// dot, else Ctrl+Shift+J's [`AppView::jump_waiting`], then the key):
/// nothing moves, nothing lands.
fn press_then_jump(cx: &mut TestAppContext, by_dot: bool) {
    let (w, view) = open(cx);
    view.update(cx, |v, _| v.client = None);
    let tab = view.read_with(cx, |v, _| v.model.tabs.current().map(|t| t.id).expect("a tab"));
    ask_live(cx, w, &view, "toolu_p1", "c7p1aaa", wait_card(SHIP));
    assert_eq!(view.read_with(cx, |v, _| v.model.presence.cards().len()), 1, "one card waits, its own");
    let (id, seen) = row(cx, &view, "toolu_p1").expect("its row");
    assert!(seen);
    arm(cx, &view, id);
    let (option, dot) = (center(cx, w, format!("ask-option {id} 1")), center(cx, w, format!("tab {tab} dot")));
    let before = places(cx, &view);
    cx.update_window(w, |_, window, cx| {
        press_at(window, cx, option);
        if by_dot {
            press_at(window, cx, dot);
        } else {
            // The jump itself (a key's dispatch draws a window that waits
            // for a frame first: GPUI's), then the key.
            assert!(!view.update(cx, |v, cx| v.jump_waiting(window, cx)), "no card waits now");
            chord_now(window, cx, "ctrl-shift-j");
        }
        let v = view.read(cx);
        assert_eq!(v.card_sends.len(), 1, "the press sent its answer");
        assert!(v.lookout.land.is_none(), "checked now: no landing asked");
    })
    .unwrap();
    play(cx, w, &view);
    assert_eq!(places(cx, &view), before, "nothing moves");
    crate::app::pin_arm_clock(None);
}

#[gpui_kit::test]
fn ctrl_shift_j_after_a_press_with_no_frame_between_moves_nothing(cx: &mut TestAppContext) {
    press_then_jump(cx, false);
}

#[gpui_kit::test]
fn a_tab_dot_after_a_press_with_no_frame_between_moves_nothing(cx: &mut TestAppContext) {
    press_then_jump(cx, true);
}

/// Shady #83 R3 (R2-5's rest): a WAITING row and a tab dot go to the
/// binding they showed (session, call, card id), never to whatever card
/// the call holds when the click lands. Painted; then the call bound
/// again to another card (a replaced history: the presence, derived
/// after the batch, holds the replacement) and, in the same turn (no
/// frame between), the row picked or the dot clicked: nothing moves,
/// the replacement isn't landed on.
fn rebound_then_jump(cx: &mut TestAppContext, by_dot: bool) {
    let (w, view) = open(cx);
    view.update(cx, |v, _| v.client = None);
    let tab = view.read_with(cx, |v, _| v.model.tabs.current().map(|t| t.id).expect("a tab"));
    let (seq, sid) = here(cx, &view);
    let base: Vec<Value> = match crate::demo::attach(&sid, 1).remove(0) {
        Event::Attached { attached, .. } => attached.conversation.api_messages,
        _ => unreachable!(),
    };
    let bound = |card: &str, q: &str| {
        let mut messages = base.clone();
        messages.extend(card_messages("toolu_r1", card, &wait_card(q)).0);
        vec![Event::History { attach_seq: seq, session_id: sid.clone(), seq: 0, update: HistoryUpdate::Replace { messages }, hashed: None }]
    };
    let key = |card: &str| Key { session: sid.clone(), tool_id: "toolu_r1".into(), card: CardId::parse(card).unwrap() };
    let waiting = |v: &AppView| v.model.presence.listed().map(Open::key).collect::<Vec<_>>();
    batch(cx, w, &view, bound("c7r1aaa", SHIP));
    assert_eq!(view.read_with(cx, |v, _| waiting(v)), [key("c7r1aaa")], "one card waits");
    let dot = center(cx, w, format!("tab {tab} dot"));
    if !by_dot {
        cx.update_window(w, |_, window, cx| view.update(cx, |v, cx| v.open_palette(crate::palette::Mode::GoTo, window, cx))).unwrap();
        settle(cx, w, 8);
        let first = view.read_with(cx, |v, _| v.palette.as_ref().and_then(|p| p.selected().map(|e| e.act.clone())));
        assert_eq!(first, Some(crate::palette::Act::Card(key("c7r1aaa"))), "WAITING's row shows its binding");
    }
    let before = places(cx, &view);
    cx.update_window(w, |_, window, cx| {
        view.update(cx, |v, cx| v.apply_batch(bound("c7r1bbb", "Rebuilt from the replica?"), cx));
        assert_eq!(waiting(view.read(cx)), [key("c7r1bbb")], "the call bound again: the replacement waits");
        if by_dot {
            press_at(window, cx, dot);
        } else {
            view.update(cx, |v, cx| v.palette_pick(window, cx));
        }
        assert!(view.read(cx).lookout.land.is_none(), "the binding shown no longer waits: no landing asked");
    })
    .unwrap();
    play(cx, w, &view);
    assert_eq!(places(cx, &view), before, "nothing moves");
    assert_eq!(landed(cx, &view), None, "the replacement never landed on");
    assert_eq!(view.read_with(cx, |v, _| waiting(v)), [key("c7r1bbb")], "the replacement still waits");
}

#[gpui_kit::test]
fn a_waiting_row_goes_to_the_binding_it_showed(cx: &mut TestAppContext) {
    rebound_then_jump(cx, false);
}

#[gpui_kit::test]
fn a_tab_dot_goes_to_the_binding_it_showed(cx: &mut TestAppContext) {
    rebound_then_jump(cx, true);
}

/// Shady #83 R2-5, the held target: the tab of the session on screen
/// closed and, in the same turn, the palette's WAITING row for its card
/// picked (the palette's rows are the presence's, from before), then
/// Ctrl+Shift+J: its tab never comes back, nothing lands.
#[gpui_kit::test]
fn a_jump_to_a_tab_just_closed_moves_nothing(cx: &mut TestAppContext) {
    let (w, view) = open(cx);
    view.update(cx, |v, _| v.client = None);
    open_tab(cx, w, &view, ASKS);
    cx.update_window(w, |_, window, cx| view.update(cx, |v, cx| v.open_palette(crate::palette::Mode::GoTo, window, cx))).unwrap();
    settle(cx, w, 8);
    let first = view.read_with(cx, |v, _| v.palette.as_ref().and_then(|p| p.selected().map(|e| e.act.clone())));
    assert!(
        matches!(&first, Some(crate::palette::Act::Card(k)) if k.session == ASKS && k.tool_id == "toolu_a8"),
        "WAITING's first row: {first:?}"
    );
    let ix = view.read_with(cx, |v, _| v.model.tabs.find(ASKS)).expect("its tab");
    cx.update_window(w, |_, window, cx| {
        view.update(cx, |v, cx| {
            v.close_tab(ix);
            v.palette_pick(window, cx);
        });
        chord_now(window, cx, "ctrl-shift-j");
        assert!(view.read(cx).lookout.land.is_none(), "checked now, no landing asked");
    })
    .unwrap();
    play(cx, w, &view);
    view.read_with(cx, |v, _| {
        assert_eq!(v.model.tabs.find(ASKS), None, "never opened again");
        assert!(v.lookout.land.is_none() && v.lookout.landed.is_none(), "nothing landed");
    });
    assert_ne!(shown(cx, &view).as_deref(), Some(ASKS), "never attached again");
}

/// Shady #83 R2-7: the presence is derived again when a row's time alone
/// changes. A replaced history that only fills a wait card's missing time
/// (the fold the same) reorders WAITING and Ctrl+Shift+J's next.
#[gpui_kit::test]
fn a_time_alone_reorders_the_waiting_cards(cx: &mut TestAppContext) {
    let (w, view) = open(cx);
    view.update(cx, |v, _| v.client = None);
    open_tab(cx, w, &view, ASK_OPEN);
    let base: Vec<Value> = match crate::demo::attach(ASK_OPEN, 1).remove(0) {
        Event::Attached { attached, .. } => attached.conversation.api_messages,
        _ => unreachable!(),
    };
    let (untimed, _) = card_messages("toolu_t1", "c7t1aaa", &wait_card("Untimed?"));
    let (mut timed, _) = card_messages("toolu_t2", "c7t2aaa", &wait_card("Timed?"));
    for m in &mut timed {
        m["_synaps_at"] = json!("2026-11-24T10:40:00Z");
    }
    let history = |first: Option<&str>| {
        let mut h = base.clone();
        let mut u = untimed.clone();
        if let Some(at) = first {
            for m in &mut u {
                m["_synaps_at"] = json!(at);
            }
        }
        h.extend(u);
        h.extend(timed.clone());
        h
    };
    let (seq, sid) = here(cx, &view);
    let replace = |messages| {
        vec![Event::History { attach_seq: seq, session_id: sid.clone(), seq: 0, update: HistoryUpdate::Replace { messages }, hashed: None }]
    };
    let waits = |cx: &mut TestAppContext| {
        view.read_with(cx, |v, _| v.model.presence.listed().filter(|c| c.wait).map(|c| c.tool_id.clone()).collect::<Vec<_>>())
    };
    batch(cx, w, &view, replace(history(None)));
    assert_eq!(waits(cx), ["toolu_t2", "toolu_t1"], "no time: last");
    let (fold, rev) = view.read_with(cx, |v, _| {
        let t = &v.model.lives[v.panes.cur.live].transcript;
        (t.cards().cards().to_vec(), t.cards_rev())
    });
    batch(cx, w, &view, replace(history(Some("2026-11-24T10:20:00Z"))));
    view.read_with(cx, |v, _| {
        let t = &v.model.lives[v.panes.cur.live].transcript;
        assert_eq!(t.cards().cards(), fold.as_slice(), "the same cards");
        assert_ne!(t.cards_rev(), rev, "its time moved the revision");
    });
    assert_eq!(waits(cx), ["toolu_t1", "toolu_t2"], "its time filled: first");
}

/// Ctrl+P: WAITING first, each open card a row (live wait cards, live open
/// ones, then those as last seen: its question, its session, NEEDS YOU,
/// ASKED or "last seen"); picking one lands on it.
#[gpui_kit::test]
fn the_palette_lists_waiting_cards_first(cx: &mut TestAppContext) {
    let (w, view) = asks_behind(cx);
    open_tab(cx, w, &view, ASK_OPEN);
    let goto = view.update(cx, |v, cx| v.palette_entries(cx).0);
    let waiting: Vec<(&str, &str, &str)> = goto
        .iter()
        .take_while(|e| e.group == crate::palette::Group::Waiting)
        .map(|e| {
            let tool = match &e.act {
                crate::palette::Act::Card(k) => k.tool_id.as_str(),
                _ => "",
            };
            (e.title.as_ref(), tool, e.meta.as_ref())
        })
        .collect();
    // ASK_OPEN on screen (live, ASKED); ASKS behind, as last seen.
    assert_eq!(
        waiting.iter().map(|w| (w.0, w.1)).collect::<Vec<_>>(),
        [
            ("Which level should the backfill log at?", "toolu_o1"),
            (SHIP, "toolu_a8"),
            ("Which suites should pass before the cut-over?", "toolu_a7")
        ]
    );
    assert!(waiting[0].2.contains("asked") && !waiting[0].2.contains("last seen"), "{}", waiting[0].2);
    assert!(waiting[1].2.contains("last seen · waited on you"), "{}", waiting[1].2);
    assert!(waiting[2].2.contains("last seen · asked"), "{}", waiting[2].2);
    assert!(goto.iter().skip(3).all(|e| e.group != crate::palette::Group::Waiting), "one group, first");
    let pick = goto[1].act.clone();
    cx.update_window(w, |_, win, cx| {
        view.update(cx, |v, cx| {
            if let crate::palette::Act::Card(k) = pick {
                v.go_to_card(k, win, cx);
            }
        })
    })
    .unwrap();
    play(cx, w, &view);
    assert_eq!(shown(cx, &view).as_deref(), Some(ASKS));
    assert!(row(cx, &view, "toolu_a8").is_some_and(|r| r.1));
}

/// §6.1's motion: dots and badges are still. With cards waiting in a
/// background tab and on screen, at Full, Reduced and Off, the window
/// settles and asks for no frame. And frames that move nothing never
/// derive the presence again (Shady #83 P3-2): no row is read.
#[gpui_kit::test]
fn dots_and_badges_draw_no_idle_frames(cx: &mut TestAppContext) {
    let (w, view) = asks_behind(cx);
    open_tab(cx, w, &view, ASK_FORM);
    for level in [crate::motion::Level::Full, crate::motion::Level::Reduced, crate::motion::Level::Off] {
        cx.update(|cx| {
            cx.set_global(crate::motion::Setting { level: Some(level), lock: None });
            crate::motion::Level::apply(cx);
        });
        view.update(cx, |_, cx| cx.notify());
        cx.run_until_parked();
        wait(cx, w, &view, 2000);
        let tab = tab_of(cx, &view, ASKS);
        assert!(has(cx, w, format!("tab {tab} last-seen")), "{level:?}: the dot");
        assert!(!view.read_with(cx, |v, _| v.fx.pending().0), "{level:?}: no frame pending");
        assert_eq!(settle(cx, w, 8), 0, "{level:?}: 0 idle frames");
    }
    let n = view.read_with(cx, |v, _| v.lookout.derivations);
    for _ in 0..5 {
        view.update(cx, |_, cx| cx.notify());
        settle(cx, w, 8);
        heard(cx, w, &view, vec![json!({"ev": "idle"})]);
    }
    assert_eq!(view.read_with(cx, |v, _| v.lookout.derivations), n, "nothing moved: nothing derived");
    show_tab(cx, w, &view, 0);
    assert!(view.read_with(cx, |v, _| v.lookout.derivations) > n, "a tab shown: derived again");
}

/// The landing waits for its session and its row, never jumps the view
/// later: one whose card is gone, or past its wait, is dropped. A jump to
/// a card the window doesn't hold goes nowhere.
#[gpui_kit::test]
fn a_landing_that_cannot_happen_is_dropped(cx: &mut TestAppContext) {
    let (w, view) = open(cx);
    let sid = shown(cx, &view).expect("attached");
    let gone = Key { session: sid.clone(), tool_id: "toolu_none".into(), card: CardId::parse("c000000").unwrap() };
    let went = cx.update_window(w, |_, win, cx| view.update(cx, |v, cx| v.go_to_card(gone.clone(), win, cx))).unwrap();
    assert!(!went, "no such open card: nowhere");
    view.update(cx, |v, cx| {
        v.lookout.land = Some(Land { key: gone.clone(), at: Instant::now() });
        cx.notify();
    });
    play(cx, w, &view);
    assert!(view.read_with(cx, |v, _| v.lookout.land.is_none()), "no such card in a settled history: dropped");
    view.update(cx, |v, _| {
        v.lookout.land = Some(Land { key: Key { session: "elsewhere".into(), ..gone }, at: Instant::now() - LAND_WAIT * 2 })
    });
    view.update(cx, |_, cx| cx.notify());
    settle(cx, w, 8);
    assert!(view.read_with(cx, |v, _| v.lookout.land.is_none()), "past its wait: dropped");
}

/// Shady #83 R2-3: a window closed with its cards unanswered, while
/// another keeps the app up, takes its notifications with it. Each one it
/// posted is dismissed; one still queued as it closed is never shown;
/// nothing stays registered with the platform, and its click route goes;
/// window after window.
#[gpui_kit::test]
fn a_window_closed_takes_its_notifications_with_it(cx: &mut TestAppContext) {
    let (_keep_w, _keep) = open(cx);
    for round in 0..3 {
        let (w, view) = another(cx);
        view.update(cx, |v, _| v.client = None);
        open_tab(cx, w, &view, ASK_OPEN);
        away(cx, w, &view);
        let mut tags = Vec::new();
        for c in ["a", "b"] {
            let (tool, card) = (format!("toolu_w{round}{c}"), format!("c7w{round}{c}aa"));
            ask_live(cx, w, &view, &tool, &card, wait_card("Close the window on it?"));
            tags.push(crate::notify::tag_of(&Key { session: ASK_OPEN.into(), tool_id: tool, card: CardId::parse(&card).unwrap() }));
        }
        let delivered: Vec<String> = cx.delivered_system_notifications().iter().map(|n| n.tag.to_string()).collect();
        assert!(tags.iter().all(|t| delivered.contains(t)), "both up: {delivered:?}");
        // One more posted as the window closes: queued, not yet handed over.
        let k =
            Key { session: ASK_OPEN.into(), tool_id: format!("toolu_w{round}c"), card: CardId::parse(&format!("c7w{round}caa")).unwrap() };
        let n = crate::notify::note(&k, "Relay log levels", "Queued as it closed?");
        let queued = n.tag.clone();
        view.update(cx, |v, cx| v.lookout.notes.post(k, n, cx));
        cx.update_window(w, |_, window, _| window.remove_window()).expect("the window");
        drop(view);
        // The window's view released, as its close's own update ends.
        cx.update(|_| {});
        cx.run_until_parked();
        let (shown_n, dismissed) = told(cx);
        assert!(tags.iter().all(|t| dismissed.contains(t)), "round {round}: each dismissed: {dismissed:?}");
        assert!(shown_n.iter().all(|n| n.tag.as_ref() != queued), "the queued one never shown");
        assert!(cx.delivered_system_notifications().is_empty(), "round {round}: nothing left registered");
        assert_eq!(cx.update(|cx| cx.global::<Clickers>().0.len()), 1, "only the window still open hears clicks");
    }
}

/// Shady #83 R2-5, the click: checked against what the window holds as it
/// comes, not the presence a frame refreshes. A real press on the card's
/// option (its answer on its way), then its notification's click, with
/// no frame between (both in one update; GPUI's callback and Linux's
/// channel both call `notification_clicked`): the notification is taken
/// down and nothing moves: no window raised, no landing, the same
/// session, tabs and scroll. Then a card whose tab closes, and its click,
/// again with no frame between: the same.
#[gpui_kit::test]
fn a_click_is_checked_as_it_comes_not_at_the_last_frame(cx: &mut TestAppContext) {
    let (w, view) = open(cx);
    view.update(cx, |v, _| v.client = None);
    open_tab(cx, w, &view, ASK_OPEN);
    away(cx, w, &view);
    ask_live(cx, w, &view, "toolu_p1", "c7p1aaa", wait_card("Press it, then click it?"));
    let tag = told(cx).0.last().expect("told").tag.to_string();
    let (id, _) = row(cx, &view, "toolu_p1").expect("its row");
    arm(cx, &view, id);
    // The synthetic daemon takes the answer and never echoes it: on its way.
    view.update(cx, |v, _| v.synthetic_tx = Some(async_channel::unbounded().0));
    let at = center(cx, w, format!("ask-option {id} 1"));
    let state = |v: &AppView| {
        let top = v.panes.cur.list.logical_scroll_top();
        (v.model.lives[v.panes.cur.live].active.as_ref().map(|a| a.session_id.clone()), v.model.tabs.len(), v.model.tabs.active(), top)
    };
    let before = view.read_with(cx, |v, _| state(v));
    cx.update_window(w, |_, window, cx| {
        let mouse = |window: &mut Window, cx: &mut App, e: gpui_kit::PlatformInput| {
            window.dispatch_event(e, cx);
        };
        mouse(window, cx, MouseMoveEvent { position: at, pressed_button: None, modifiers: Modifiers::default() }.to_platform_input());
        let down =
            MouseDownEvent { button: MouseButton::Left, position: at, modifiers: Modifiers::default(), click_count: 1, first_mouse: false };
        mouse(window, cx, down.to_platform_input());
        mouse(
            window,
            cx,
            MouseUpEvent { button: MouseButton::Left, position: at, modifiers: Modifiers::default(), click_count: 1 }.to_platform_input(),
        );
        view.update(cx, |v, cx| {
            assert!(v.model.presence.get(ASK_OPEN, "toolu_p1").is_some(), "no frame yet: the presence still lists it");
            let pressed = state(v);
            assert!(v.notification_clicked(&tag, window, cx), "this window's");
            assert_eq!(state(v), pressed, "the click moved nothing: session, tabs, scroll");
            assert!(v.lookout.land.is_none(), "no landing");
            assert!(v.lookout.notes.card(&tag).is_none(), "taken down");
        });
    })
    .expect("the window");
    let after = view.read_with(cx, |v, _| state(v));
    assert_eq!((after.0, after.1, after.2), (before.0, before.1, before.2), "the same session and tabs");
    cx.run_until_parked();
    assert!(!view.read_with(cx, |v, _| v.window_active), "the window not raised");
    assert_eq!(sends(cx, &view).len(), 1, "the press's answer, once");
    assert!(told(cx).1.contains(&tag), "dismissed");
    crate::app::pin_arm_clock(None);
    // Its tab closed, then its click, no frame between.
    show_tab(cx, w, &view, 1);
    away(cx, w, &view);
    ask_live(cx, w, &view, "toolu_p2", "c7p2aaa", wait_card("Close its tab, then click it?"));
    let tag2 = told(cx).0.last().expect("told").tag.to_string();
    assert_ne!(tag2, tag);
    show_tab(cx, w, &view, 0);
    let first = shown(cx, &view);
    assert_ne!(first.as_deref(), Some(ASK_OPEN));
    cx.update_window(w, |_, window, cx| {
        view.update(cx, |v, cx| {
            let ix = v.model.tabs.find(ASK_OPEN).expect("its tab");
            v.close_tab(ix);
            assert!(v.model.presence.get(ASK_OPEN, "toolu_p2").is_some(), "no frame yet: the presence still lists it");
            assert!(v.notification_clicked(&tag2, window, cx));
            assert!(v.lookout.land.is_none(), "no landing");
            assert_eq!(v.model.tabs.find(ASK_OPEN), None, "never opened again");
        });
    })
    .expect("the window");
    cx.run_until_parked();
    assert!(!view.read_with(cx, |v, _| v.window_active), "the window not raised");
    assert_eq!(shown(cx, &view), first, "nothing attached");
    assert!(told(cx).1.contains(&tag2), "dismissed");
}

/// A transcript whose fold is wait cards `cards` (call `toolu_<n>`, card
/// `c<n>` in six digits), open, and nothing else.
fn folded(cards: &[usize]) -> Transcript {
    let messages: Vec<Value> =
        cards.iter().flat_map(|n| card_messages(&format!("toolu_{n}"), &format!("c{n:06}"), &wait_card(&format!("Card {n}?"))).0).collect();
    let mut t = Transcript::new();
    t.apply_history(&messages);
    t
}

fn bound(n: usize) -> Key {
    Key { session: "s".into(), tool_id: format!("toolu_{n}"), card: CardId::parse(&format!("c{n:06}")).unwrap() }
}

/// Shady #83 R2-6: the ledger's bound never forgets a card still waiting.
/// Card 0 waits while more than `SEEN_MAX` others come and go: it is
/// never told again, and what is remembered stays bounded.
#[test]
fn the_ledgers_bound_keeps_a_waiting_card() {
    let mut a = Arrivals::default();
    a.look(Look::Baseline, "s", &folded(&[]));
    a.look(Look::Live, "s", &folded(&[0]));
    assert_eq!(a.take(), [bound(0)]);
    for n in 1..=SEEN_MAX + 8 {
        a.look(Look::Live, "s", &folded(&[0, n]));
        assert_eq!(a.take(), [bound(n)], "only the new card");
        a.look(Look::Live, "s", &folded(&[0]));
        assert!(a.take().is_empty(), "card 0 still waits: not news (after {n} others)");
    }
    assert!(a.seen() <= 1 + SEEN_MAX, "bounded: {}", a.seen());
}

/// Shady #83 R2-6, under a bound of 4: more cards open at once than the
/// bound are all kept, none told again; those no longer open are bounded.
/// The one exception, as documented: a card that left its fold and stayed
/// out while more than the bound of others left theirs, back again.
#[test]
fn the_ledgers_bound_keeps_every_open_card() {
    let mut a = Arrivals::with_cap(4);
    a.look(Look::Baseline, "s", &folded(&[]));
    let many: Vec<usize> = (100..110).collect();
    a.look(Look::Live, "s", &folded(&many));
    assert_eq!(a.take().len(), 10);
    let more: Vec<usize> = many.iter().copied().chain([200]).collect();
    a.look(Look::Live, "s", &folded(&more));
    assert_eq!(a.take(), [bound(200)], "eleven open, past the bound: none news again");
    for n in 1..=6 {
        a.look(Look::Live, "s", &folded(&[n]));
        assert_eq!(a.take(), [bound(n)]);
        assert!(a.seen() <= 1 + 4, "the open one and four that left: {}", a.seen());
    }
    a.look(Look::Live, "s", &folded(&[6, 1]));
    assert_eq!(a.take(), [bound(1)], "card 1 left and was forgotten: the documented exception");
    a.look(Look::Live, "s", &folded(&[6, 1, 5]));
    assert!(a.take().is_empty(), "card 5 left, but only just: remembered");
}
