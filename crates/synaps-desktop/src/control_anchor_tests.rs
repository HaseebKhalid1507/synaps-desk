//! app-control I4 through an agent's layout change (Shady #238 round 2):
//! the user's scroll anchor (following the tail, or its top row) is
//! theirs. GPUI sets a scrolled-back list following its tail again at any
//! layout that finds its end in view, and an agent's close can grow the
//! user's pane past its end: the desk keeps the anchor the user left, the
//! rows that arrive after it don't move it, and the user's own scroll to
//! the end follows again.

use std::time::Duration;

use gpui_kit::{AnyWindowHandle, Entity, Modifiers, ScrollDelta, ScrollEvent, TestAppContext, VisualTestContext, point};
use serde_json::json;

use super::oracle_tests::d;
use super::ui_tests::{P0, P1, agent};
use super::*;
use crate::split::Side;
use crate::split_motion_tests::{A, Conn, frame, level, on_a_listing};
use crate::test_waits;

/// The window, its view, A's daemon end and the next event seq on it, the
/// events (the client and the daemon's later attaches, kept open).
struct Desk {
    w: AnyWindowHandle,
    view: Entity<AppView>,
    a: Conn,
    seq: u64,
    events: async_channel::Receiver<synaps_client::Event>,
    _keep: (synaps_client::Client, std::sync::mpsc::Receiver<Conn>),
}

/// A in the focused P0 at `motion`, `turns` replies long (each a few
/// paragraphs that wrap), and the agent's split of P0 to `side`: an empty
/// P1 there, P0 following its end.
fn desk(cx: &mut TestAppContext, name: &str, motion: crate::motion::Level, turns: usize, side: Side) -> Desk {
    level(cx, motion);
    let (w, view, client, a, attaches, events) = on_a_listing(cx, name, (1600., 900.), false);
    let mut desk = Desk { w, view, a, seq: 1, events, _keep: (client, attaches) };
    replies(cx, &mut desk, turns);
    assert_eq!(agent(cx, w, &desk.view, &Verb::PaneSplit { pane: P0, side: Some(side) }).map(|r| r.pane), Ok(Some(P1)));
    rest(cx, &desk);
    let (following, focused) = desk.view.read_with(cx, |v, _| (v.panes.cur.list.is_following_tail(), v.panes.focused));
    assert_eq!((following, focused), (true, P0), "P0 is the user's, at its end");
    desk
}

/// `n` replies into A as the daemon streams them, each its own turn.
fn replies(cx: &mut TestAppContext, desk: &mut Desk, n: usize) {
    let items = |v: &AppView| v.panes.get(P0).map_or(0, |p| v.model.lives[p.live].transcript.items().len());
    let n0 = desk.view.read_with(cx, |v, _| items(v));
    for k in 0..n {
        let mut send = |event: serde_json::Value| {
            desk.a.send(json!({"type": "event", "session_id": A, "seq": desk.seq, "ts": "t", "event": event}));
            desk.seq += 1;
        };
        send(json!({"ev": "turn_started", "turn_baseline": 0, "trigger": "user"}));
        let text = (0..3)
            .map(|p| {
                format!("Reply {k}, part {p}: the relay's token cache sits two lines down from the lock, read under its guard. ").repeat(3)
            })
            .collect::<Vec<_>>()
            .join("\n\n");
        send(json!({"ev": "stream", "event": {"kind": "llm", "llm": "text", "text": text}}));
        send(json!({"ev": "idle"}));
    }
    test_waits::feed(cx, desk.w, &desk.view, &desk.events, "the replies", |v| {
        items(v) >= n0 + n && v.panes.get(P0).is_some_and(|p| !v.model.lives[p.live].transcript.busy())
    });
    rest(cx, desk);
}

/// Frames to rest: the motion clock on by a frame each (a glide lands).
fn rest(cx: &mut TestAppContext, desk: &Desk) {
    for _ in 0..60 {
        desk.view.update(cx, |v, cx| {
            v.fx.set_clock(v.fx.clock() + Duration::from_millis(16));
            cx.notify();
        });
        frame(cx, desk.w);
    }
}

/// The user's wheel over P0's list, `lines` notches (up: positive), and
/// its motion to rest; then the pointer goes to the window's top corner,
/// off every pane (where it rests, it holds the lease an agent's change
/// of what's under it is refused for: `Busy`, `pointer`).
fn wheel(cx: &mut TestAppContext, desk: &Desk, lines: f32) {
    let at = desk.view.read_with(cx, |v, _| v.panes.get(P0).expect("P0").list.viewport_bounds().center());
    let mut vcx = VisualTestContext::from_window(desk.w, cx);
    vcx.simulate_mouse_move(at, None, Modifiers::none());
    vcx.simulate_event(ScrollEvent { position: at, delta: ScrollDelta::Lines(point(0., lines)), ..Default::default() });
    vcx.simulate_mouse_move(point(gpui_kit::px(2.), gpui_kit::px(2.)), None, Modifiers::none());
    rest(cx, desk);
}

/// P0's list as the user has it: following, its top row, and whether its
/// last row's bottom is in view.
fn anchor(cx: &mut TestAppContext, desk: &Desk) -> (bool, usize, bool) {
    desk.view.read_with(cx, |v, _| {
        let l = &v.panes.get(P0).expect("P0").list;
        let n = l.item_count();
        let end = n > 0 && l.bounds_for_item(n - 1).is_some_and(|b| b.bottom() <= l.viewport_bounds().bottom() + gpui_kit::px(1.));
        (l.is_following_tail(), l.logical_scroll_top().item_ix, end)
    })
}

/// The user scrolls back until P0's end is below the view, by at most
/// `max` notches: the notches it took.
fn scroll_back(cx: &mut TestAppContext, desk: &Desk, max: usize) -> usize {
    for k in 1..=max {
        wheel(cx, desk, 1.);
        if !anchor(cx, desk).2 {
            return k;
        }
    }
    panic!("P0's end still in view after {max} notches up: {:?}", anchor(cx, desk));
}

/// The user's wheel down until P0 follows its tail again (at most `max`
/// notches).
fn scroll_to_end(cx: &mut TestAppContext, desk: &Desk, max: usize) {
    for _ in 0..max {
        if anchor(cx, desk).0 {
            return;
        }
        wheel(cx, desk, -1.);
    }
    assert!(anchor(cx, desk).0, "the user's wheel to the end follows again: {:?}", anchor(cx, desk));
}

/// I4, one close: the user scrolled P0 back a notch past its end, and the
/// agent's close of the P1 below grows P0 past it. The user's `D` is
/// unchanged, its anchor at its top row and not following (GPUI's layout
/// would follow the tail it now finds in view). Rows that arrive after
/// don't move it; the user's own wheel to the end follows again, and the
/// next rows are followed.
fn close_keeps_the_anchor(cx: &mut TestAppContext, name: &str, motion: crate::motion::Level) {
    let mut desk = desk(cx, name, motion, 12, Side::Down);
    scroll_back(cx, &desk, 6);
    let (following, top, _) = anchor(cx, &desk);
    assert!(!following && top > 0, "scrolled back, at row {top}");
    let before = d(cx, desk.w, &desk.view);
    agent(cx, desk.w, &desk.view, &Verb::PaneClose { pane: P1 }).expect("admitted");
    assert_eq!(d(cx, desk.w, &desk.view), before, "the user's D, after the step");
    frame(cx, desk.w);
    assert_eq!(d(cx, desk.w, &desk.view), before, "after its frame");
    rest(cx, &desk);
    assert_eq!(d(cx, desk.w, &desk.view), before, "at rest");
    assert_eq!(anchor(cx, &desk), (false, top, true), "its top row, not following, the end in view (GPUI would follow it)");
    // Rows that arrive: below, unfollowed; the top row holds.
    replies(cx, &mut desk, 2);
    let (following, now, end) = anchor(cx, &desk);
    assert_eq!((following, now), (false, top), "the rows that came after don't move it");
    assert!(!end, "they are below the view");
    // The user's own wheel to the end: it follows again, and the next rows.
    scroll_to_end(cx, &desk, 60);
    replies(cx, &mut desk, 2);
    let (following, _, end) = anchor(cx, &desk);
    assert!(following && end, "following, the new rows in view");
}

#[gpui_kit::test]
fn an_agents_close_that_grows_the_users_pane_past_its_end_keeps_its_anchor(cx: &mut TestAppContext) {
    close_keeps_the_anchor(cx, "i4-close-off", crate::motion::Level::Off);
}

/// [`an_agents_close_that_grows_the_users_pane_past_its_end_keeps_its_anchor`]
/// at Full: the wheel is the desk's scroller's, and glides.
#[gpui_kit::test]
fn at_full_an_agents_close_that_grows_the_users_pane_past_its_end_keeps_its_anchor(cx: &mut TestAppContext) {
    close_keeps_the_anchor(cx, "i4-close-full", crate::motion::Level::Full);
}

/// A list that follows its tail as the agent's layout changes follows on:
/// the close grows it at its end, the split shrinks it, and the rows after
/// each are in view.
#[gpui_kit::test]
fn a_following_list_follows_on_through_an_agents_close_and_split(cx: &mut TestAppContext) {
    let mut desk = desk(cx, "i4-follows", crate::motion::Level::Off, 12, Side::Down);
    agent(cx, desk.w, &desk.view, &Verb::PaneClose { pane: P1 }).expect("admitted");
    rest(cx, &desk);
    replies(cx, &mut desk, 1);
    assert_eq!((anchor(cx, &desk).0, anchor(cx, &desk).2), (true, true), "following after the close, the rows in view");
    agent(cx, desk.w, &desk.view, &Verb::PaneSplit { pane: P0, side: Some(Side::Down) }).expect("admitted");
    rest(cx, &desk);
    replies(cx, &mut desk, 1);
    assert_eq!((anchor(cx, &desk).0, anchor(cx, &desk).2), (true, true), "following after the split, the rows in view");
}

/// The user's own scroll after the agent's close ends what the desk kept:
/// a notch up and back down to the end follows again at once, as a list
/// the agent never touched does.
#[gpui_kit::test]
fn the_users_scroll_after_an_agents_close_is_theirs_again(cx: &mut TestAppContext) {
    let desk = desk(cx, "i4-users-again", crate::motion::Level::Off, 12, Side::Down);
    scroll_back(cx, &desk, 6);
    agent(cx, desk.w, &desk.view, &Verb::PaneClose { pane: P1 }).expect("admitted");
    rest(cx, &desk);
    assert!(!anchor(cx, &desk).0, "kept: not following");
    wheel(cx, &desk, 1.);
    assert!(!anchor(cx, &desk).0, "a notch up: scrolled back");
    scroll_to_end(cx, &desk, 60);
}
