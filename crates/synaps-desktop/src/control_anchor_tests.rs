//! app-control I4 through an agent's layout change (Shady #238 round 2):
//! the user's scroll anchor (following the tail, or its top row) is
//! theirs. GPUI sets a scrolled-back list following its tail again at any
//! layout that finds its end in view, and an agent's close can grow the
//! user's pane past its end: the desk keeps the anchor the user left, the
//! rows that arrive after it don't move it, and the user's own scroll to
//! the end follows again.

use std::cell::Cell;
use std::rc::Rc;
use std::time::Duration;

use gpui_kit::{
    AnyWindowHandle, AppContext as _, Entity, Focusable as _, Modifiers, ScrollDelta, ScrollEvent, TestAppContext, VisualTestContext, point,
};
use gpui_kit::{
    FollowMode, IntoElement as _, List, ListAlignment, ListOffset, ListState, ParentElement as _, Styled as _, canvas, div, list, px,
};
use serde_json::json;

use super::oracle_tests::d;
use super::side_focus_tests::{click_a_row, keys, refused_keeping, sizes};
use super::ui_tests::{P0, P1, agent, world};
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
    desk_in(cx, name, motion, turns, side, 1600.)
}

/// [`desk`] in a window `width` px wide (900 tall).
fn desk_in(cx: &mut TestAppContext, name: &str, motion: crate::motion::Level, turns: usize, side: Side, width: f32) -> Desk {
    level(cx, motion);
    let (w, view, client, a, attaches, events) = on_a_listing(cx, name, (width, 900.), false);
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

/// P0's list's box height, as its last layout laid it out (px).
fn box_h(cx: &mut TestAppContext, desk: &Desk) -> f32 {
    desk.view.read_with(cx, |v, _| f32::from(v.panes.get(P0).expect("P0").list.viewport_bounds().size.height))
}

/// The layouts the desk undid so far ([`crate::app::KEPT_REFILLED`]).
fn refilled() -> u64 {
    crate::app::KEPT_REFILLED.with(std::cell::Cell::get)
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
fn close_keeps_the_anchor(cx: &mut TestAppContext, name: &str, motion: crate::motion::Level, side: Side) {
    let mut desk = desk(cx, name, motion, 12, side);
    scroll_back(cx, &desk, 6);
    let (following, top, _) = anchor(cx, &desk);
    assert!(!following && top > 0, "scrolled back, at row {top}");
    let before = d(cx, desk.w, &desk.view);
    let refills = refilled();
    crate::app::KEPT_HELD.with(|h| h.set(0.));
    agent(cx, desk.w, &desk.view, &Verb::PaneClose { pane: P1 }).expect("admitted");
    assert_eq!(d(cx, desk.w, &desk.view), before, "the user's D, after the step");
    // Its first frame (the update drew it): the list's box is the pane's,
    // as at rest, never its padding's (a room taller than the box would
    // push it past the pane, over the composer). The room it held, armed
    // as tall as the pane, is as much as the box holds less KEPT_ROWS: it
    // leaves the rows a part of the box (GPUI paints no row in one all
    // padding, and the keys of a focused element in one go to the window:
    // seed 1's step 62). Read as the frame held it ([`crate::app::KEPT_HELD`]):
    // `keep_anchor` measures the room again after the frame.
    let first = box_h(cx, &desk);
    let (held, pad) = (crate::app::KEPT_HELD.with(Cell::get), cx.update(|cx| crate::app::list_pad_b(&crate::theme::metrics(cx))));
    assert_eq!(
        held,
        first - pad - crate::app::KEPT_ROWS,
        "the room the close's first frame held: its box {first} less its padding {pad} and KEPT_ROWS"
    );
    frame(cx, desk.w);
    assert_eq!(d(cx, desk.w, &desk.view), before, "after its frame");
    rest(cx, &desk);
    assert_eq!(d(cx, desk.w, &desk.view), before, "at rest");
    assert_eq!(first, box_h(cx, &desk), "the list's box in the close's first frame, as at rest");
    assert_eq!(anchor(cx, &desk), (false, top, true), "its top row, not following, the end in view (GPUI would follow it)");
    assert_eq!(refilled(), refills, "no frame drew the view filled from above");
    // Rows that arrive, one reply at a time until the end is below the
    // view: none moves it or is followed.
    for k in 0.. {
        replies(cx, &mut desk, 1);
        let (following, now, end) = anchor(cx, &desk);
        assert_eq!((following, now), (false, top), "reply {k} after the close doesn't move it");
        if !end {
            break;
        }
        assert!(k < 8, "8 replies and the end still in view");
    }
    // The user's own wheel to the end: it follows again, and the next rows.
    scroll_to_end(cx, &desk, 60);
    replies(cx, &mut desk, 2);
    let (following, _, end) = anchor(cx, &desk);
    assert!(following && end, "following, the new rows in view");
}

#[gpui_kit::test]
fn an_agents_close_that_grows_the_users_pane_past_its_end_keeps_its_anchor(cx: &mut TestAppContext) {
    close_keeps_the_anchor(cx, "i4-close-off", crate::motion::Level::Off, Side::Down);
}

/// [`an_agents_close_that_grows_the_users_pane_past_its_end_keeps_its_anchor`]
/// beside: the close of the P1 to its right widens P0, its rows re-wrap
/// shorter and its end comes into view (seed 1's step 62, as a case).
#[gpui_kit::test]
fn an_agents_close_beside_that_rewraps_the_users_pane_past_its_end_keeps_its_anchor(cx: &mut TestAppContext) {
    close_keeps_the_anchor(cx, "i4-close-beside", crate::motion::Level::Off, Side::Right);
}

/// #238's case (seed 1's step 62) under G1's rows rule (I4, option B),
/// with the keys where the rule lets the resize through: the user's keys
/// in P0's composer, P0 scrolled back, and the agent's close of the P1
/// beside it widens P0 past its end. Admitted: P1 closed, the keys still in
/// the composer, the user's D and P0's anchor kept (its top row, not
/// following, the end in view).
#[gpui_kit::test]
fn with_the_composers_keys_an_agents_close_that_grows_the_users_pane_is_admitted_and_keeps_its_anchor(cx: &mut TestAppContext) {
    let desk = desk(cx, "i4-b-close-composer", crate::motion::Level::Off, 12, Side::Right);
    let composer = desk.view.read_with(cx, |v, cx| v.panes.get(P0).expect("P0").composer.read(cx).focus_handle(cx));
    cx.update_window(desk.w, |_, window, cx| window.focus(&composer, cx)).expect("the window");
    frame(cx, desk.w);
    scroll_back(cx, &desk, 6);
    let (following, top, _) = anchor(cx, &desk);
    assert!(!following && top > 0, "scrolled back, at row {top}");
    assert_eq!(keys(cx, desk.w), Some(composer.clone()), "the composer has the keys");
    assert!(!world(cx, desk.w, &desk.view).in_rows, "not P0's rows");
    let close = Verb::PaneClose { pane: P1 };
    let (was, after) = sizes(cx, &desk.view, &close, P0);
    assert!(after.0 > was.0 && after.1 == was.1, "P0 wider: {was:?} to {after:?}");
    let before = d(cx, desk.w, &desk.view);
    agent(cx, desk.w, &desk.view, &close).expect("admitted: the keys in the composer");
    assert_eq!(d(cx, desk.w, &desk.view), before, "the user's D, after the step");
    rest(cx, &desk);
    assert_eq!(d(cx, desk.w, &desk.view), before, "at rest");
    assert_eq!(anchor(cx, &desk), (false, top, true), "its top row, not following, the end in view (GPUI would follow it)");
    assert_eq!(keys(cx, desk.w), Some(composer), "the keys still in the composer");
    assert_eq!(desk.view.read_with(cx, |v, _| v.panes.iter().count()), 1, "P1 closed");
}

/// The mirror: the user's keys in a row of P0's (their click on it), P0
/// scrolled back. The agent's close of the P1 beside it would widen P0:
/// refused `not_allowed: focused_pane`, and nothing moves (the keys, the
/// user's D and the layout after the call and its frame; P0's anchor and
/// list box at rest; P1).
#[gpui_kit::test]
fn with_a_rows_keys_an_agents_close_that_would_grow_the_users_pane_is_refused_and_nothing_moves(cx: &mut TestAppContext) {
    let desk = desk(cx, "i4-b-close-row", crate::motion::Level::Off, 12, Side::Right);
    scroll_back(cx, &desk, 6);
    let (_, held) = click_a_row(cx, desk.w, &desk.view, P0);
    let at = anchor(cx, &desk);
    assert!(!at.0 && at.1 > 0, "scrolled back, the row's click kept it: {at:?}");
    assert!(world(cx, desk.w, &desk.view).in_rows, "P0's rows have the keys");
    let (h, close) = (box_h(cx, &desk), Verb::PaneClose { pane: P1 });
    let (was, after) = sizes(cx, &desk.view, &close, P0);
    assert!(after.0 > was.0 && after.1 == was.1, "P0 would be wider: {was:?} to {after:?}");
    refused_keeping(cx, desk.w, &desk.view, &close, &held);
    rest(cx, &desk);
    assert_eq!(keys(cx, desk.w), Some(held), "the keys still in P0's row, at rest");
    assert_eq!((anchor(cx, &desk), box_h(cx, &desk)), (at, h), "P0's anchor and list box, at rest");
    assert_eq!(desk.view.read_with(cx, |v, _| v.panes.iter().count()), 2, "P1 kept");
}

/// [`an_agents_close_that_grows_the_users_pane_past_its_end_keeps_its_anchor`]
/// at Full: the wheel is the desk's scroller's, and glides.
#[gpui_kit::test]
fn at_full_an_agents_close_that_grows_the_users_pane_past_its_end_keeps_its_anchor(cx: &mut TestAppContext) {
    close_keeps_the_anchor(cx, "i4-close-full", crate::motion::Level::Full, Side::Down);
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

/// `state`'s scroll of the focused pane, or of the other one (§3.4: at
/// bottom, following, top item): `following` is the list's own (I4's
/// `Tail`), `top` its top row (`Top(n)`).
fn scroll(cx: &mut TestAppContext, desk: &Desk, focused: bool) -> (Option<bool>, Option<bool>, Option<u64>) {
    let st = cx
        .update_window(desk.w, |_, window, cx| {
            desk.view.update(cx, |v, cx| {
                let mut names = crate::control_state::Names::default();
                names.settle(v);
                v.control_state(&names, None, &serde_json::Map::new(), window, cx).expect("state")
            })
        })
        .expect("the window");
    let p = st["panes"].as_array().expect("panes").iter().find(|p| p["focused"] == focused).cloned().expect("the pane");
    (p["scroll"]["following"].as_bool(), p["scroll"]["at_bottom"].as_bool(), p["scroll"]["top"].as_u64())
}

/// D2 checklist 12 (Shady #245 B3.4): `state` says each pane's scroll as
/// the user has it, at the bottom and following apart. P0 at its end
/// follows it; an empty P1 is at its bottom and its top. Ten px up from
/// the end (less than the list's bottom padding), or scrolled back,
/// neither. After the agent's close grew P0 past its end, the desk keeps
/// the user's anchor: the end is in view and the list doesn't follow it,
/// at the bottom and not following, at the user's row. Rows that come
/// after take the end out of view: neither again. The user's wheel to the
/// end: both.
#[gpui_kit::test]
fn state_says_the_users_scroll_at_the_bottom_and_following_apart(cx: &mut TestAppContext) {
    let mut desk = desk(cx, "d2-12-scroll", crate::motion::Level::Off, 12, Side::Down);
    let (_, top, _) = anchor(cx, &desk);
    assert!(top > 0, "P0 runs past its view");
    assert_eq!(scroll(cx, &desk, true), (Some(true), Some(true), Some(top as u64)), "P0 at its end, following");
    let (_, empty_end, empty_top) = scroll(cx, &desk, false);
    assert_eq!((empty_end, empty_top), (Some(true), Some(0)), "the empty P1, at its bottom and its top");
    // Ten px up from the end: not at the bottom (the list's bottom padding
    // is no part of where its end rests), and not following.
    desk.view.update(cx, |v, _| v.panes.get(P0).expect("P0").list.scroll_by(px(-10.)));
    frame(cx, desk.w);
    let (following, top, _) = anchor(cx, &desk);
    assert!(!following, "ten px up: scrolled back");
    assert_eq!(scroll(cx, &desk, true), (Some(false), Some(false), Some(top as u64)), "ten px up: neither");
    scroll_to_end(cx, &desk, 60);
    scroll_back(cx, &desk, 6);
    let (following, top, end) = anchor(cx, &desk);
    assert!(!following && !end, "scrolled back, the end out of view");
    assert_eq!(scroll(cx, &desk, true), (Some(false), Some(false), Some(top as u64)), "scrolled back: neither");
    agent(cx, desk.w, &desk.view, &Verb::PaneClose { pane: P1 }).expect("admitted");
    rest(cx, &desk);
    assert_eq!(anchor(cx, &desk), (false, top, true), "kept: its top row, not following, the end in view");
    assert!(kept(cx, &desk).is_some(), "the desk keeps the user's anchor");
    assert_eq!(scroll(cx, &desk, true), (Some(false), Some(true), Some(top as u64)), "kept: at the bottom, not following");
    for k in 0.. {
        replies(cx, &mut desk, 1);
        if !anchor(cx, &desk).2 {
            break;
        }
        assert!(k < 8, "8 replies and the end still in view");
    }
    assert_eq!(scroll(cx, &desk, true), (Some(false), Some(false), Some(top as u64)), "rows came: the end out of view, still theirs");
    scroll_to_end(cx, &desk, 60);
    let (following, at_bottom, _) = scroll(cx, &desk, true);
    assert_eq!((following, at_bottom), (Some(true), Some(true)), "the user's wheel to the end: both");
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

/// P0's kept anchor ([`crate::app::Kept`]).
fn kept(cx: &mut TestAppContext, desk: &Desk) -> Option<crate::app::Kept> {
    desk.view.read_with(cx, |v, _| v.panes.get(P0).expect("P0").kept.get())
}

/// P0's list's scroll offset (px from its top).
fn offset(cx: &mut TestAppContext, desk: &Desk) -> f32 {
    desk.view.read_with(cx, |v, _| -f32::from(v.panes.get(P0).expect("P0").list.scroll_px_offset_for_scrollbar().y))
}

/// [`desk`] with P0 scrolled back past its end and the agent's close of
/// P1 grown it past it again: kept, its top row and the room under its
/// end measured.
fn closed(cx: &mut TestAppContext, name: &str, side: Side) -> (Desk, usize) {
    let desk = desk(cx, name, crate::motion::Level::Off, 12, side);
    scroll_back(cx, &desk, 6);
    let top = anchor(cx, &desk).1;
    agent(cx, desk.w, &desk.view, &Verb::PaneClose { pane: P1 }).expect("admitted");
    rest(cx, &desk);
    let k = kept(cx, &desk).expect("kept");
    assert!(k.room > 0. && !k.theirs, "a room under the end: {k:?}");
    assert_eq!(anchor(cx, &desk), (false, top, true));
    (desk, top)
}

/// The room is exact: the view stops [`crate::app::KEPT_SHORT`] px short
/// of it, so the user's one notch down lands at the true end, following.
#[gpui_kit::test]
fn one_notch_down_after_an_agents_close_follows_the_tail(cx: &mut TestAppContext) {
    let (desk, _) = closed(cx, "i4-one-notch", Side::Down);
    wheel(cx, &desk, -1.);
    let (following, _, end) = anchor(cx, &desk);
    assert!(following && end, "one notch: at the end, following");
    assert_eq!(kept(cx, &desk), None, "nothing kept");
}

/// The user's scroll up takes the view back into the rows: they move by
/// the notch and the room shrinks by as much (it never grows); the top
/// row is theirs, and nothing follows.
#[gpui_kit::test]
fn the_users_notch_up_after_an_agents_close_shrinks_the_room_with_it(cx: &mut TestAppContext) {
    let (desk, _) = closed(cx, "i4-notch-up", Side::Down);
    let (room, at) = (kept(cx, &desk).expect("kept").room, offset(cx, &desk));
    wheel(cx, &desk, 1.);
    let k = kept(cx, &desk).expect("still kept: the end in view");
    let by = at - offset(cx, &desk);
    assert!(by > 0., "the rows moved down by the notch: {by}");
    assert!(k.theirs && (k.room - (room - by)).abs() <= 1., "the room shrank by the notch: {room} → {} by {by}", k.room);
    assert!(!anchor(cx, &desk).0, "not following");
}

/// A layout that fills the view anyway (here: its room taken away) is
/// undone after it: paused, at the user's top row as the last layout left
/// it (the close beside re-wrapped it: the same part of the row, not the
/// px into it the close found), and the room measured again, so the next
/// frames draw it as it was.
#[gpui_kit::test]
fn a_layout_that_fills_a_kept_view_is_undone(cx: &mut TestAppContext) {
    let (desk, top) = closed(cx, "i4-refill", Side::Right);
    let k = kept(cx, &desk).expect("kept");
    let at = desk.view.read_with(cx, |v, _| v.panes.get(P0).expect("P0").list.logical_scroll_top());
    // (The update draws the frame it asks for as it ends.)
    let refills = refilled();
    desk.view.update(cx, |v, cx| {
        v.panes.get(P0).expect("P0").kept.set(Some(crate::app::Kept { room: 0., ..k }));
        cx.notify();
    });
    frame(cx, desk.w);
    assert_eq!(refilled(), refills + 1, "the filled layout undone");
    assert!(!anchor(cx, &desk).0, "paused");
    assert_eq!(desk.view.read_with(cx, |v, _| v.panes.get(P0).expect("P0").list.logical_scroll_top()), at, "at the user's row");
    rest(cx, &desk);
    assert_eq!(refilled(), refills + 1, "and none after: the room measured again");
    assert_eq!(anchor(cx, &desk), (false, top, true));
    assert_eq!(kept(cx, &desk).map(|k| k.room), Some(k.room), "the room it had");
}

/// The user's send takes the list to its end and follows (Haseeb's rule:
/// `return_to_end`), kept or not.
#[gpui_kit::test]
fn a_send_after_an_agents_close_follows_the_tail(cx: &mut TestAppContext) {
    let (desk, _) = closed(cx, "i4-send", Side::Down);
    assert!(desk.view.update(cx, |v, cx| v.enter("on with it".into(), cx)), "sent");
    rest(cx, &desk);
    let (following, _, end) = anchor(cx, &desk);
    assert!(following && end, "at the end, following");
    assert_eq!(kept(cx, &desk), None, "nothing kept");
}

/// An agent's `scroll.to` of a pane (not the user's: G1) is its anchor
/// now, kept or not: to the bottom, it follows.
#[gpui_kit::test]
fn an_agents_scroll_to_of_a_kept_pane_is_its_anchor(cx: &mut TestAppContext) {
    let (desk, _) = closed(cx, "i4-scroll-to", Side::Down);
    agent(cx, desk.w, &desk.view, &Verb::PaneSplit { pane: P0, side: Some(Side::Down) }).expect("admitted");
    rest(cx, &desk);
    cx.update_window(desk.w, |_, _, cx| desk.view.update(cx, |v, cx| v.focus_pane(P1, crate::pane::KeysTo::Pane, cx))).expect("the window");
    rest(cx, &desk);
    let k = kept(cx, &desk).unwrap_or(crate::app::Kept {
        list: desk.view.read_with(cx, |v, _| v.panes.get(P0).expect("P0").list_gen),
        top: desk.view.read_with(cx, |v, _| v.panes.get(P0).expect("P0").list.logical_scroll_top()),
        room: 0.,
        theirs: false,
    });
    desk.view.update(cx, |v, _| v.panes.get(P0).expect("P0").kept.set(Some(k)));
    agent(cx, desk.w, &desk.view, &Verb::ScrollTo { pane: P0, to: To::Bottom }).expect("admitted: P0 isn't the user's");
    rest(cx, &desk);
    let (following, _, end) = anchor(cx, &desk);
    assert!(following && end, "at the end, following");
    assert_eq!(kept(cx, &desk), None, "nothing kept");
}

/// P0's list's last row's bottom, less its view's (px: below the view if
/// positive).
fn end_below(cx: &mut TestAppContext, desk: &Desk) -> f32 {
    desk.view.read_with(cx, |v, _| {
        let l = &v.panes.get(P0).expect("P0").list;
        let last = l.bounds_for_item(l.item_count() - 1).expect("the last row laid out");
        f32::from(last.bottom() - l.viewport_bounds().bottom())
    })
}

/// Three panes: P0 (the user's, scrolled back) on the left, P1 over P2 on
/// the right. The agent's close of P2 grows P1 alone, and only a pane the
/// change grows keeps an anchor: P1 (an empty pane, following its tail)
/// would; P0 keeps none. Each pane is measured against its own rect
/// before (P1 was half as tall as P0, P2 too). P0's end is 1.5 px short of
/// its padding's in view (GPUI follows within 1), where `keep_anchor`
/// reads a room to hold: a room armed there would outlive its first frame.
#[gpui_kit::test]
fn of_three_panes_only_the_one_an_agents_close_grows_keeps_an_anchor(cx: &mut TestAppContext) {
    let desk = desk(cx, "i4-three", crate::motion::Level::Off, 12, Side::Right);
    let p2 = agent(cx, desk.w, &desk.view, &Verb::PaneSplit { pane: P1, side: Some(Side::Down) }).expect("admitted").pane.expect("P2");
    rest(cx, &desk);
    scroll_back(cx, &desk, 6);
    let pad = cx.update(|cx| crate::app::list_pad_b(&crate::theme::metrics(cx)));
    let by = end_below(cx, &desk) - (1.5 - pad);
    desk.view.update(cx, |v, cx| {
        v.panes.get(P0).expect("P0").list.scroll_by(px(by));
        cx.notify();
    });
    rest(cx, &desk);
    let short = end_below(cx, &desk) + pad;
    assert!((short - 1.5).abs() < 0.25, "P0's end with its padding {short} px below the view");
    let (following, top, _) = anchor(cx, &desk);
    assert!(!following && top > 0, "P0 scrolled back, at row {top}");
    let rect = |cx: &mut TestAppContext, id| desk.view.read_with(cx, |v, _| v.panes.get(id).map(|p| p.rect.get()));
    let (p0, p1) = (rect(cx, P0).expect("P0"), rect(cx, P1).expect("P1"));
    let before = (d(cx, desk.w, &desk.view), offset(cx, &desk));
    agent(cx, desk.w, &desk.view, &Verb::PaneClose { pane: p2 }).expect("admitted");
    let kept_of = |cx: &mut TestAppContext, id| desk.view.read_with(cx, |v, _| v.panes.get(id).expect("a pane").kept.get());
    assert_eq!(kept_of(cx, P0), None, "P0, not grown, keeps no anchor (its first frame drawn)");
    assert_eq!(kept_of(cx, P1), None, "P1, grown, follows its tail");
    rest(cx, &desk);
    assert_eq!((rect(cx, P0), rect(cx, p2)), (Some(p0), None), "P0 as it was, P2 gone");
    let grown = rect(cx, P1).expect("P1");
    assert!(grown.h > p1.h + 100. && (grown.w - p1.w).abs() < 0.5, "P1 grew: {p1:?} → {grown:?}");
    assert_eq!((d(cx, desk.w, &desk.view), offset(cx, &desk)), before, "P0 as the user left it");
    assert_eq!(kept_of(cx, P0), None, "and keeps none at rest");
}

/// P0's top row (its index, the px into it, its height) put half way into
/// the row above the one the user's scroll left at the top: away from the
/// end, so it stays below the view, and far from either edge of the row.
fn mid_row(cx: &mut TestAppContext, desk: &Desk) -> (usize, f32, f32) {
    let ix = anchor(cx, desk).1.checked_sub(1).expect("scrolled back past the first row");
    let to = |cx: &mut TestAppContext, off: f32| {
        desk.view.update(cx, |v, cx| {
            v.panes.get(P0).expect("P0").list.scroll_to(ListOffset { item_ix: ix, offset_in_item: px(off) });
            cx.notify();
        });
        rest(cx, desk);
    };
    to(cx, 0.);
    let h = row_h(cx, desk, ix);
    to(cx, (h / 2.).round());
    let top = desk.view.read_with(cx, |v, _| v.panes.get(P0).expect("P0").list.logical_scroll_top());
    assert_eq!(top.item_ix, ix, "the row above at the top");
    (ix, f32::from(top.offset_in_item), h)
}

/// P0's row `ix`'s height, as its list last laid it out.
fn row_h(cx: &mut TestAppContext, desk: &Desk, ix: usize) -> f32 {
    desk.view.read_with(cx, |v, _| f32::from(v.panes.get(P0).expect("P0").list.bounds_for_item(ix).expect("laid out").size.height))
}

/// The agent's close of the P1 beside P0 widens it: its rows re-wrap
/// shorter, and the user's top row is held at the same part of itself
/// (`ListState::remeasure`, in proportion). GPUI alone keeps the px into
/// it, which the shorter row puts further down it. Here P0 lands wide
/// enough to hang its labels (and no longer tight), and the pane measures
/// its rows again itself as the hang lands (`pane_main`), whatever the
/// agent's change does: the rail's close below is the case only the
/// agent's change re-measures.
#[gpui_kit::test]
fn an_agents_close_beside_keeps_the_users_top_row_in_proportion(cx: &mut TestAppContext) {
    let desk = desk(cx, "i4-rewrap-top", crate::motion::Level::Off, 12, Side::Right);
    scroll_back(cx, &desk, 6);
    let (ix, at, h) = mid_row(cx, &desk);
    let before = d(cx, desk.w, &desk.view);
    agent(cx, desk.w, &desk.view, &Verb::PaneClose { pane: P1 }).expect("admitted");
    rest(cx, &desk);
    assert_eq!(d(cx, desk.w, &desk.view), before, "the user's D");
    let top = desk.view.read_with(cx, |v, _| v.panes.get(P0).expect("P0").list.logical_scroll_top());
    let shorter = row_h(cx, &desk, ix);
    assert_eq!(top.item_ix, ix, "its top row");
    assert!(shorter < h - 4., "the row re-wrapped shorter: {h} → {shorter}");
    let want = at * shorter / h;
    assert!(
        (f32::from(top.offset_in_item) - want).abs() <= 1.,
        "{at} px into a row {h} tall: {:?} into it at {shorter}, not {want}",
        top.offset_in_item
    );
}

/// P0's form as its last frame laid it out: its column (px), whether its
/// labels hang, whether it is tight.
fn form(cx: &mut TestAppContext, desk: &Desk) -> (f32, bool, bool) {
    desk.view.read_with(cx, |v, _| {
        let l = v.panes.get(P0).expect("P0").layout;
        (l.column, l.hang, l.tight)
    })
}

/// [`an_agents_close_beside_keeps_the_users_top_row_in_proportion`] in one
/// form: the agent's close of the rail widens P0 (beside P1, in a window
/// 1800 px wide, both panels open) and its column, its rows re-wrap
/// shorter, and its labels neither start nor stop hanging, nor does it
/// turn tight. The pane measures nothing again of its own at that (a hang
/// that lands, a tight that flips: `pane_main`): only the agent's change
/// holds the user's top row in proportion (Shady #242: strict run
/// 50583456539's survivor, `keep_anchors`' width test turned over).
#[gpui_kit::test]
fn an_agents_rail_close_rewraps_the_users_pane_and_keeps_its_top_row_in_proportion(cx: &mut TestAppContext) {
    let desk = desk_in(cx, "i4-rewrap-rail", crate::motion::Level::Off, 12, Side::Right, 1800.);
    let (column, hang, tight) = form(cx, &desk);
    assert!(!hang && !tight, "P0 beside P1 and both panels: neither hanging nor tight, at {column}");
    scroll_back(cx, &desk, 6);
    let (ix, at, h) = mid_row(cx, &desk);
    let before = d(cx, desk.w, &desk.view);
    agent(cx, desk.w, &desk.view, &Verb::PanelSet { rail: Some(false), right: None }).expect("admitted");
    rest(cx, &desk);
    assert_eq!(d(cx, desk.w, &desk.view), before, "the user's D");
    let (wider, still_hang, still_tight) = form(cx, &desk);
    assert!(wider > column && (still_hang, still_tight) == (hang, tight), "one form, a wider column: {column} → {wider}");
    let top = desk.view.read_with(cx, |v, _| v.panes.get(P0).expect("P0").list.logical_scroll_top());
    let shorter = row_h(cx, &desk, ix);
    assert_eq!(top.item_ix, ix, "its top row");
    assert!(shorter < h - 4., "the row re-wrapped shorter: {h} → {shorter}");
    let want = at * shorter / h;
    assert!(
        (f32::from(top.offset_in_item) - want).abs() <= 1.,
        "{at} px into a row {h} tall: {:?} into it at {shorter}, not {want}",
        top.offset_in_item
    );
}

// ── `keep_anchor` and `Roomed` on a bare list ─────────────────────────

/// A bare list's rows: whole px, so its end lands where a test puts it,
/// to the bit (Shady #242: a float boundary is reachable).
const ROW: f32 = 20.;

/// A bare list of `n` rows ([`ROW`] tall) that follows its tail as the
/// desk's do, scrolled back by the user to `down` px from its top.
fn bare(n: usize, down: f32) -> ListState {
    let state = ListState::new(n, ListAlignment::Top, px(0.));
    state.set_follow_mode(FollowMode::Tail);
    let ix = (down / ROW).floor();
    state.scroll_to(ListOffset { item_ix: ix as usize, offset_in_item: px(down - ix * ROW) });
    state
}

/// Prepaints and paints of a bare list's rows.
type Drawn = Rc<Cell<(usize, usize)>>;

/// `state`'s list in a box `h` px tall and 200 wide, padded `(top,
/// bottom)`; each row counts its prepaints and paints in `drawn`.
fn bare_list(state: &ListState, h: f32, (t, b): (f32, f32), drawn: &Drawn) -> List {
    let drawn = drawn.clone();
    list(state.clone(), move |_, _, _| {
        let (p, q) = (drawn.clone(), drawn.clone());
        let row = canvas(move |_, _, _| p.set((p.get().0 + 1, p.get().1)), move |_, (), _, _| q.set((q.get().0, q.get().1 + 1)));
        div().h(px(ROW)).child(row.size_full()).into_any_element()
    })
    .w(px(200.))
    .h(px(h))
    .pt(px(t))
    .pb(px(b))
}

/// A window's one view, drawing what it was last given: a real frame. A
/// list's paint reads the view it is drawn in (`Window::current_view`,
/// gpui-pre 0.3.15 window.rs:5958), and `VisualTestContext::draw` draws
/// in none.
struct Host(Box<dyn Fn() -> gpui_kit::AnyElement>);

impl gpui_kit::Render for Host {
    fn render(&mut self, _: &mut gpui_kit::Window, _: &mut gpui_kit::Context<Self>) -> impl gpui_kit::IntoElement {
        div().size_full().child((self.0)())
    }
}

/// A window of its own for a bare list, its box at the top left.
fn host(cx: &mut TestAppContext) -> (Entity<Host>, &mut VisualTestContext) {
    cx.add_window_view(|_, _| Host(Box::new(|| div().into_any_element())))
}

/// One frame of `make` in `host`'s window (the test platform draws a
/// window its view's notify dirtied as the update ends).
fn draw(vcx: &mut VisualTestContext, host: &Entity<Host>, make: impl Fn() -> gpui_kit::AnyElement + 'static) {
    host.update(vcx, |h, cx| {
        h.0 = Box::new(make);
        cx.notify();
    });
    vcx.run_until_parked();
}

/// `state`'s bare list in a [`crate::app::Roomed`], as [`draw`] takes it:
/// with the room `kept` keeps for list 1, padded `(top, bottom)`.
fn roomed(
    state: &ListState,
    h: f32,
    (t, b): (f32, f32),
    kept: &Rc<Cell<Option<crate::app::Kept>>>,
    drawn: &Drawn,
) -> impl Fn() -> gpui_kit::AnyElement + 'static {
    let (state, kept, drawn) = (state.clone(), kept.clone(), drawn.clone());
    move || {
        crate::app::Roomed { list: bare_list(&state, h, (t, b), &drawn), kept: kept.clone(), of: 1, pads: t + b, pad_b: b }
            .into_any_element()
    }
}

/// `state`'s bare list, as [`draw`] takes it.
fn plain(state: &ListState, h: f32, pads: (f32, f32), drawn: &Drawn) -> impl Fn() -> gpui_kit::AnyElement + 'static {
    let (state, drawn) = (state.clone(), drawn.clone());
    move || bare_list(&state, h, pads, &drawn).into_any_element()
}

/// A kept anchor (list 1, the user's top row) with `room`.
fn kept_at(state: &ListState, room: f32) -> crate::app::Kept {
    crate::app::Kept { list: 1, top: state.logical_scroll_top(), room, theirs: false }
}

/// [`crate::app::keep_anchor`] at a real layout (no row pending): with the
/// list's end nearer below the view than [`crate::app::KEPT_SHORT`], it
/// keeps a room as far as it is short of it; at KEPT_SHORT or more, the
/// anchor goes (GPUI's state is the user's). Exactly at it, it goes.
#[gpui_kit::test]
fn a_kept_anchor_goes_with_its_end_kept_short_below_the_view(cx: &mut TestAppContext) {
    let (h, vcx) = host(cx);
    let drawn = Drawn::default();
    // Ten rows in a 100-px box: `down` px from its top, the end is
    // 100 − `down` below the view.
    for (down, want) in [(98.5, Some(1.)), (98., None), (97., None)] {
        let state = bare(10, down);
        draw(vcx, &h, plain(&state, 100., (0., 0.), &drawn));
        let below = f32::from(state.bounds_for_item(9).expect("the last row laid out").bottom() - state.viewport_bounds().bottom());
        assert_eq!(below, 100. - down, "the end below the view, as put");
        assert!(!state.is_following_tail(), "scrolled back");
        let kept = Cell::new(Some(kept_at(&state, 10.)));
        crate::app::keep_anchor(&state, &kept, 1, false, 0.);
        assert_eq!(kept.get().map(|k| k.room), want, "the end {below} px below the view");
    }
}

/// A provisional layout (a row's parse pending: what it measured may move
/// yet) keeps the anchor whatever it finds, and never less room than it
/// had.
#[gpui_kit::test]
fn a_provisional_layout_keeps_the_anchor_and_its_room(cx: &mut TestAppContext) {
    let (h, vcx) = host(cx);
    let drawn = Drawn::default();
    for down in [98.5, 98., 40.] {
        let state = bare(10, down);
        draw(vcx, &h, plain(&state, 100., (0., 0.), &drawn));
        let kept = Cell::new(Some(kept_at(&state, 10.)));
        crate::app::keep_anchor(&state, &kept, 1, true, 0.);
        assert_eq!(kept.get().map(|k| k.room), Some(10.), "{down} px down, a row pending");
    }
}

/// A layout that fills a kept view from above anyway (its room short of
/// how far the view reaches past the end) is undone: at the user's top
/// row again, paused, and a room as tall as the view for the next frame
/// to measure ([`crate::app::Roomed`] holds as much of it as the box does).
#[gpui_kit::test]
fn a_fill_past_a_short_room_is_undone(cx: &mut TestAppContext) {
    let (h, vcx) = host(cx);
    let drawn = Drawn::default();
    // 80 px of rows below the view's top: the 100-px view reaches 20 past
    // the end, and the room is 10.
    let state = bare(10, 120.);
    let top = state.logical_scroll_top();
    let kept = Rc::new(Cell::new(Some(kept_at(&state, 10.))));
    draw(vcx, &h, roomed(&state, 100., (0., 0.), &kept, &drawn));
    assert_ne!(state.logical_scroll_top(), top, "GPUI filled the view from the rows above");
    let n = refilled();
    crate::app::keep_anchor(&state, &kept, 1, false, 0.);
    assert_eq!(refilled(), n + 1, "the filled layout undone");
    assert_eq!((state.logical_scroll_top(), state.is_following_tail()), (top, false), "at the user's row, paused");
    assert_eq!(kept.get().map(|k| k.room), Some(100.), "a room as tall as the view");
}

/// A tiny pane: its list's box all padding (fit.rs: the transcript's list
/// gives way first, to an authorization card's well), its rows none drawn,
/// when the agent's change grows it. The room, armed as tall as the pane,
/// goes in as much as the box holds less [`crate::app::KEPT_ROWS`]: the
/// box is the pane's, its rows are drawn (GPUI draws none in a box all
/// padding, and the keys of a focused element in one go to the window),
/// the room it held is the one `keep_anchor` reads after it, and the
/// user's top row holds, not following (GPUI's layout reads the tiny
/// frame's padding, without the room, and would follow).
#[gpui_kit::test]
fn a_tiny_panes_room_takes_its_box_less_kept_rows_and_draws_its_rows(cx: &mut TestAppContext) {
    let (h, vcx) = host(cx);
    let drawn = Drawn::default();
    // 22 px of rows below the view's top.
    let state = bare(10, 178.);
    let top = state.logical_scroll_top();
    draw(vcx, &h, plain(&state, 10., (4., 6.), &drawn));
    assert_eq!(drawn.get(), (0, 0), "a box all padding draws no row");
    assert!(!state.is_following_tail(), "scrolled back");
    // The agent's change grows it: a 100-px box in a 130-px pane.
    let kept = Rc::new(Cell::new(Some(kept_at(&state, 130.))));
    let refills = refilled();
    draw(vcx, &h, roomed(&state, 100., (4., 6.), &kept, &drawn));
    assert_eq!(f32::from(state.viewport_bounds().size.height), 100., "the box, the pane's");
    assert_eq!(
        kept.get().map(|k| k.room),
        Some(100. - 10. - crate::app::KEPT_ROWS),
        "the room held: the box less its padding and KEPT_ROWS"
    );
    let (prepainted, painted) = drawn.get();
    assert!(prepainted > 0 && painted > 0, "its rows drawn: {:?}", drawn.get());
    crate::app::keep_anchor(&state, &kept, 1, false, 6.);
    assert_eq!((state.logical_scroll_top(), state.is_following_tail()), (top, false), "the user's top row, not following");
    draw(vcx, &h, roomed(&state, 100., (4., 6.), &kept, &drawn));
    crate::app::keep_anchor(&state, &kept, 1, false, 6.);
    assert_eq!((state.logical_scroll_top(), state.is_following_tail()), (top, false), "and in the next frame");
    assert_eq!(refilled(), refills, "no frame filled from above");
}
