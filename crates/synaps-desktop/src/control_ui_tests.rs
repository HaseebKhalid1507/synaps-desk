//! app-control D2b-1's verbs through the view (`AppView::agent`, no lane)
//! against a client on a real socket: `split_motion_tests`' harness.
//! Each verb admitted and refused; what the agent's variant does that the
//! user's doesn't (no focus, no tab, no fold of the other side, no glide,
//! a cut); the gates' live inputs; R4-1's trace; the tripwire.

use std::time::{Duration, Instant};

use gpui_kit::{AnyWindowHandle, AppContext as _, Entity, TestAppContext};
use serde_json::{Value, json};
use synaps_client::protocol::SessionMeta;
use synaps_client::{Client, Event};

use super::policy::{self, Code, Refusal};
use super::*;
use crate::split_motion_tests::{A, B, Conn, after, attached, frame, level, moves, on_a_listing, open_wide, pointer_seen, rest};
use crate::test_waits;

pub(super) const P0: PaneId = PaneId::FIRST;
pub(super) const P1: PaneId = PaneId::nth(1);

/// One agent call, in its own turn. The run's first, after the user's
/// part: the pointer seen once ([`pointer_seen`]; [`first`] is without).
pub(super) fn agent(cx: &mut TestAppContext, w: AnyWindowHandle, view: &Entity<AppView>, verb: &Verb) -> Result<Receipt, Refusal> {
    if !view.read_with(cx, |v, _| v.lane.watching) {
        pointer_seen(cx, w, view);
    }
    cx.update_window(w, |_, window, cx| view.update(cx, |v, cx| v.agent(verb.clone(), window, cx))).expect("the window")
}

/// The gates' inputs, read now in the window.
pub(super) fn world(cx: &mut TestAppContext, w: AnyWindowHandle, view: &Entity<AppView>) -> policy::World {
    cx.update_window(w, |_, window, cx| view.update(cx, |v, cx| v.world(window, cx))).expect("the window")
}

/// `f` in the window, outside the view's update (a field's own).
fn in_window<R>(cx: &mut TestAppContext, w: AnyWindowHandle, f: impl FnOnce(&mut gpui_kit::Window, &mut gpui_kit::App) -> R) -> R {
    cx.update_window(w, |_, window, cx| f(window, cx)).expect("the window")
}

/// `f` on the view, in the window, outside any agent turn (the user's).
pub(super) fn user<R>(
    cx: &mut TestAppContext,
    w: AnyWindowHandle,
    view: &Entity<AppView>,
    f: impl FnOnce(&mut AppView, &mut gpui_kit::Window, &mut gpui_kit::Context<AppView>) -> R,
) -> R {
    cx.update_window(w, |_, window, cx| view.update(cx, |v, cx| f(v, window, cx))).expect("the window")
}

/// The daemon's list, as a poll brings it: `(id, messages, awaiting)`,
/// none busy.
pub(super) fn poll(cx: &mut TestAppContext, view: &Entity<AppView>, sessions: &[(&str, usize, u32)]) {
    let busy: Vec<(&str, usize, u32, bool)> = sessions.iter().map(|&(id, m, a)| (id, m, a, false)).collect();
    poll_busy(cx, view, &busy);
}

/// [`poll`], each `(id, messages, awaiting, busy)`.
pub(super) fn poll_busy(cx: &mut TestAppContext, view: &Entity<AppView>, sessions: &[(&str, usize, u32, bool)]) {
    let list: Vec<SessionMeta> = sessions
        .iter()
        .map(|(id, messages, awaiting, busy)| {
            serde_json::from_value(json!({"id": id, "lifecycle": "live", "busy": busy, "messages": messages, "awaiting_input": awaiting}))
                .expect("a session")
        })
        .collect();
    view.update(cx, |v, cx| v.apply_batch(vec![Event::Sessions(list)], cx));
}

/// A in the focused pane P0; the agent's empty P1 beside it, where the
/// user then showed B (`prompt`: a confirm waiting in it). B's baseline is
/// a poll's from before it was shown: 1 message. The fake daemon never
/// answers `sessions` (each attach asks), so the test's polls are the only
/// lists, whenever they would land.
pub(super) fn a_and_b(cx: &mut TestAppContext, name: &str, prompt: Option<u64>) -> Harness {
    a_and_b_at(cx, name, attached(B, prompt), (1600., 900.))
}

/// [`a_and_b`] in a window `size`, B attached as `b_attached` says.
fn a_and_b_at(cx: &mut TestAppContext, name: &str, b_attached: Value, size: (f32, f32)) -> Harness {
    a_and_b_with(cx, name, b_attached, size).0
}

/// [`a_and_b_at`], and the daemon's later attaches.
pub(super) fn a_and_b_with(
    cx: &mut TestAppContext,
    name: &str,
    b_attached: Value,
    size: (f32, f32),
) -> (Harness, std::sync::mpsc::Receiver<Conn>) {
    let (w, view, client, a, attaches, events) = on_a_listing(cx, name, size, false);
    poll(cx, &view, &[(A, 4, 0), (B, 1, 0)]);
    assert_eq!(agent(cx, w, &view, &Verb::PaneSplit { pane: P0, side: Some(crate::split::Side::Right) }).map(|r| r.pane), Ok(Some(P1)));
    frame(cx, w);
    view.update(cx, |v, cx| {
        v.in_pane(P1, |v| {
            v.model.tabs.open(B, "b", crate::tabs::Place::Current);
            v.reconcile(None);
        });
        cx.notify();
    });
    let mut b = test_waits::recv(&attaches).expect("B's attach at the daemon");
    b.send(b_attached);
    test_waits::feed(cx, w, &view, &events, "B attached in P1", |v| v.panes.get(P1).is_some_and(|p| v.model.lives[p.live].is_active(B)));
    frame(cx, w);
    view.read_with(cx, |v, _| {
        assert_eq!((v.panes.focused, v.panes.cur.id), (P0, P0), "P0 is the user's");
        assert_eq!(v.model.read.seen_of(B), Some((1, false)), "B's baseline, the poll's");
    });
    ((w, view, client, a, b, events), attaches)
}

/// The window, its view, the client, A's and B's daemon ends, the events.
pub(super) type Harness = (AnyWindowHandle, Entity<AppView>, Client, Conn, Conn, async_channel::Receiver<Event>);

/// The agent's split: an empty pane, the focus where it was, no attach,
/// and the layout drawn landed in its first frame at Full. The user's
/// Ctrl+\ (its contrast) focuses its new pane.
#[gpui_kit::test]
fn the_agents_split_is_an_empty_pane_and_the_focus_stays(cx: &mut TestAppContext) {
    let (w, view, _client, _a, attaches, _events) = on_a_listing(cx, "d2b-split", (1600., 900.), false);
    level(cx, crate::motion::Level::Full);
    let r = agent(cx, w, &view, &Verb::PaneSplit { pane: P0, side: Some(crate::split::Side::Right) }).expect("admitted");
    assert_eq!((r.cmd, r.effects, r.pane), ("pane.split", Effects::LAYOUT.and(Effects::ADD).and(Effects::PERSIST), Some(P1)));
    view.read_with(cx, |v, _| {
        assert_eq!((v.panes.focused, v.panes.cur.id, v.panes.len()), (P0, P0, 2), "the focus stays");
        let p = v.panes.get(P1).expect("the new pane");
        assert_eq!(p.parked.tabs.iter().count(), 0, "empty");
        assert!(v.model.lives[p.live].active.is_none(), "nothing attached to it");
        assert_eq!(v.model.tabs.current_session(), Some(A), "P0 still shows A");
    });
    frame(cx, w);
    view.read_with(cx, |v, _| assert!(v.panes.flight.is_none(), "landed in its first frame"));
    assert!(attaches.recv_timeout(Duration::from_millis(200)).is_err(), "no attach for an empty pane");
    // The user's, for contrast: the new pane takes the focus.
    cx.update_window(w, |_, window, cx| view.update(cx, |v, cx| v.split_pane(Some(crate::split::Side::Right), window, cx))).unwrap();
    view.read_with(cx, |v, _| assert_ne!(v.panes.focused, P0, "the user's split focuses its pane"));
}

/// `split_into`, under both the user's split and the agent's: the new pane
/// on `at`'s store only for a session that store has (A: one attachment,
/// two lists); for one it hasn't (B, on no store) and for none, a fresh
/// store of its own, with nothing on it.
#[gpui_kit::test]
fn split_into_shares_a_store_only_for_its_session(cx: &mut TestAppContext) {
    let (w, view, client, _a, _attaches, _events) = on_a_listing(cx, "d2b-split-into", (1920., 1080.), false);
    use crate::split::Side::{Down, Right};
    let into = |cx: &mut TestAppContext, side, session: Option<&str>| {
        let new = cx.update_window(w, |_, window, cx| view.update(cx, |v, cx| v.split_into(P0, Some(side), session, window, cx)));
        frame(cx, w);
        new.unwrap().expect("room to split")
    };
    let live = |cx: &mut TestAppContext, p| view.read_with(cx, |v, _| v.panes.get(p).map(|p| p.live).expect("the pane"));
    let a = live(cx, P0);
    let shared = into(cx, Right, Some(A));
    assert_eq!(live(cx, shared), a, "A is on P0's store: the same one");
    for (session, what) in [(Some(B), "B, on no store"), (None, "no session")] {
        let new = into(cx, Down, session);
        let l = live(cx, new);
        assert_ne!(l, a, "{what}: a store of its own");
        view.read_with(cx, |v, _| {
            let s = &v.model.lives[l];
            assert!(s.active.is_none() && !s.is_wanted(B) && !s.is_wanted(A), "{what}: nothing on it");
        });
    }
    view.update(cx, |v, _| v.client = None);
    let _ = client.shutdown();
}

/// `split_into` on a store whose attach is still on its way (B asked for,
/// not yet attached: wanted, not active): the new pane shares it, one
/// attachment for both, as for one attached. Neither alone decides it.
#[gpui_kit::test]
fn split_into_shares_a_store_whose_attach_is_on_its_way(cx: &mut TestAppContext) {
    let (w, view, client, _a, attaches, _events) = on_a_listing(cx, "d2b-split-into-wanted", (1920., 1080.), false);
    view.update(cx, |v, cx| {
        v.open_tab(crate::app::Open::Attach { session_id: B.into(), fallback: None, open: false }, crate::tabs::Place::Current);
        cx.notify();
    });
    let _b = test_waits::next_attach(cx, w, &attaches, "B's attach at the daemon");
    let p0 = view.read_with(cx, |v, _| {
        let l = v.panes.get(P0).expect("P0").live;
        assert!(v.model.lives[l].is_wanted(B) && !v.model.lives[l].is_active(B), "B on its way, not attached");
        l
    });
    let new = cx
        .update_window(w, |_, window, cx| view.update(cx, |v, cx| v.split_into(P0, Some(crate::split::Side::Right), Some(B), window, cx)));
    frame(cx, w);
    let new = new.unwrap().expect("room to split");
    assert_eq!(view.read_with(cx, |v, _| v.panes.get(new).map(|p| p.live)), Some(p0), "B's store, shared");
    view.update(cx, |v, _| v.client = None);
    let _ = client.shutdown();
}

/// R4-1's trace (DESIGN §6, family 2): B, shown by the user in P1, which
/// isn't focused, is ahead of its baseline. The agent closes P1: B's
/// baseline and UNREAD stay through the step and B's `Detached`; the
/// next poll marks it unread. And the pane is gone, its store detached,
/// the focus where it was. The focused pane can't be closed.
#[gpui_kit::test]
fn the_agents_close_leaves_the_read_state_and_the_next_poll_marks_it(cx: &mut TestAppContext) {
    let (w, view, _client, _a, _b, _events) = a_and_b(cx, "d2b-close", None);
    let n = view.read_with(cx, |v, _| v.model.lives[v.panes.get(P1).unwrap().live].transcript.history_len());
    assert!(n > 1, "B is ahead of its baseline: {n}");
    assert_eq!(agent(cx, w, &view, &Verb::PaneClose { pane: P0 }), Err(policy::FOCUSED_PANE), "never the focused pane");
    let seq = view.read_with(cx, |v, _| v.model.lives[v.panes.get(P1).unwrap().live].held).expect("B's attachment");
    let r = agent(cx, w, &view, &Verb::PaneClose { pane: P1 }).expect("admitted");
    assert!(r.effects.has(Effects::REMOVE.and(Effects::LAYOUT).and(Effects::DETACH)), "{:?}", r.effects.names());
    frame(cx, w);
    view.read_with(cx, |v, _| {
        assert_eq!((v.panes.focused, v.panes.len()), (P0, 1), "P1 closed, the focus stays");
        assert_eq!(v.model.read.seen_of(B), Some((1, false)), "the step left B's baseline");
        assert!(!v.model.read.is_unread(B));
        assert_eq!(v.lane.seqs, [seq], "its seq remembered");
        assert!(!v.lane.agent() && !v.model.read.held(), "the turn is over");
    });
    view.update(cx, |v, cx| {
        v.apply_batch(vec![Event::Detached { attach_seq: seq, session_id: Some(B.into()), reason: "detached".into() }], cx)
    });
    view.read_with(cx, |v, _| {
        assert_eq!(v.model.read.seen_of(B), Some((1, false)), "and its Detached");
        assert!(v.lane.seqs.is_empty() && !v.model.read.held(), "which ends it");
    });
    poll(cx, &view, &[(A, 4, 0), (B, n, 0)]);
    view.read_with(cx, |v, _| assert!(v.model.read.is_unread(B), "the next poll marks B unread"));
    assert_eq!(agent(cx, w, &view, &Verb::PaneClose { pane: P1 }), Err(NOT_FOUND), "a pane gone");
}

/// The contrast: the user's own close of the same pane takes B's baseline
/// as it leaves (`saw_active`), so the next poll finds nothing new; and a
/// Detached of a seq no agent released is the user's too.
#[gpui_kit::test]
fn the_users_close_still_takes_the_baseline(cx: &mut TestAppContext) {
    let (w, view, _client, _a, _b, _events) = a_and_b(cx, "d2b-user-close", None);
    view.update(cx, |v, cx| {
        v.in_pane(P1, |v| v.close_pane());
        cx.notify();
    });
    frame(cx, w);
    let seen = view.read_with(cx, |v, _| v.model.read.seen_of(B)).expect("a baseline");
    assert!(seen.0 > 1, "the user's close took it: {seen:?}");
    view.read_with(cx, |v, _| assert!(v.lane.seqs.is_empty(), "no seq of the user's is remembered: {:?}", v.lane.seqs));
    poll_busy(cx, &view, &[(A, 4, 0, false), (B, seen.0, 0, seen.1)]);
    view.read_with(cx, |v, _| assert!(!v.model.read.is_unread(B), "nothing new"));
}

/// The read hold of a remembered seq's events (§4.4 step 3(b)): B's
/// `Detached`, while its store still wants it, leaves the baseline if an
/// agent released that seq, and takes it otherwise.
#[gpui_kit::test]
fn a_remembered_seqs_detached_leaves_the_baseline(cx: &mut TestAppContext) {
    for agents in [true, false] {
        let (_w, view, _client, _a, _b, _events) = a_and_b(cx, if agents { "d2b-held-detached" } else { "d2b-user-detached" }, None);
        let seq = view.update(cx, |v, _| {
            let seq = v.model.lives[v.panes.get(P1).unwrap().live].wanted.expect("B's seq");
            if agents {
                v.lane.seqs.push(seq);
            }
            seq
        });
        view.update(cx, |v, cx| {
            v.apply_batch(vec![Event::Detached { attach_seq: seq, session_id: Some(B.into()), reason: "gone".into() }], cx)
        });
        view.read_with(cx, |v, _| {
            let seen = v.model.read.seen_of(B).expect("a baseline");
            assert_eq!(seen == (1, false), agents, "agent's: left; user's: taken ({seen:?})");
            assert!(v.lane.seqs.is_empty() && !v.lane.agent() && !v.model.read.held());
        });
    }
}

/// `panel.set`: the side named, as a cut (drawn landed in its first frame,
/// nothing moving after it, where the user's own toggle flies), its key
/// alone; a side that can't open beside the other is `busy: no_room` where
/// the user's toggle would fold the other; neither side named is
/// `bad_params`; a side as it is changes nothing.
#[gpui_kit::test]
fn the_agents_panel_set_never_folds_the_other_side(cx: &mut TestAppContext) {
    let (w, view, _client, _a, _attaches, _events) = on_a_listing(cx, "d2b-panels", (1920., 1080.), false);
    open_wide(cx, w, &view);
    pointer_seen(cx, w, &view);
    let s = after(cx, w, &view, 2, |v, _, cx| v.toggle_panel(true, cx));
    assert!(s[0].panels[0].1, "the user's fold flies: {s:?}");
    rest(cx, w, &view);
    for (open, what) in [(true, "opened"), (false, "folded")] {
        let mut got = None;
        let s = after(cx, w, &view, 3, |v, w, cx| got = Some(v.agent(Verb::PanelSet { rail: Some(open), right: None }, w, cx)));
        assert_eq!(got.expect("called").map(|r| r.effects), Ok(Effects::LAYOUT.and(Effects::PERSIST)), "{what}");
        assert!(!s[0].panels[0].1 && !moves(&s[0]) && s[1..].iter().all(|x| *x == s[0]), "the agent's rail, {what}: drawn landed: {s:?}");
        view.read_with(cx, |v, _| assert!(v.panels.rail_collapsed != open && !v.panels.right_collapsed, "the rail alone"));
    }
    let r = agent(cx, w, &view, &Verb::PanelSet { rail: Some(false), right: Some(true) }).expect("as it is");
    assert_eq!(r.effects, Effects::NONE, "nothing changes");
    assert_eq!(agent(cx, w, &view, &Verb::PanelSet { rail: None, right: None }), Err(NO_SIDE));
    // A width where the two don't fit side by side, the right panel open.
    let p = view.read_with(cx, |v, _| crate::theme::Panels { rail_collapsed: false, right_collapsed: false, ..v.panels });
    let width = (500..1600)
        .map(|w| w as f32)
        .find(|w| {
            let (l, r) = crate::app::sides(*w, p, crate::chrome::MARK);
            let (l1, _) = crate::app::sides(*w, crate::theme::Panels { right_collapsed: true, ..p }, crate::chrome::MARK);
            let (_, r1) = crate::app::sides(*w, crate::theme::Panels { rail_collapsed: true, ..p }, crate::chrome::MARK);
            let open = |s: Side| matches!(s, Side::Open(_));
            open(l1) && open(r1) && !(open(l) && open(r))
        })
        .expect("a width that fits one side");
    view.update(cx, |v, _| v.width = width);
    let panels = view.read_with(cx, |v, _| v.panels);
    let user = crate::app::toggled(width, panels, true).expect("the user's toggle opens it");
    assert!(user.right_collapsed, "by folding the right panel");
    assert_eq!(agent(cx, w, &view, &Verb::PanelSet { rail: Some(true), right: None }), Err(NO_ROOM), "the agent's: no_room");
    view.read_with(cx, |v, _| assert_eq!(v.panels, panels, "nothing changed"));
}

/// B attached with a transcript that outgrows a short pane: three
/// exchanges, a finished run of four tool calls (folded: `FOLD_AT`), its
/// answer, three more.
fn b_long() -> Value {
    let mut m: Vec<Value> = Vec::new();
    let talk = |m: &mut Vec<Value>, n: usize| {
        for i in 0..n {
            m.push(json!({"role": "user", "content": format!("Question {i}: what does the next part of the build do?")}));
            m.push(json!({"role": "assistant", "content": [{"type": "text", "text": format!("Answer {i}: it compiles the crate, then runs its tests one slice at a time.")}]}));
        }
    };
    talk(&mut m, 3);
    m.push(json!({"role": "user", "content": "Run the four checks."}));
    for t in 0..4 {
        let id = format!("toolu_run{t}");
        m.push(json!({"role": "assistant", "content": [{"type": "tool_use", "id": id, "name": "bash", "input": {"command": format!("check {t}")}}]}));
        m.push(json!({"role": "user", "content": [{"type": "tool_result", "tool_use_id": id, "content": "ok"}]}));
    }
    m.push(json!({"role": "assistant", "content": [{"type": "text", "text": "All four checks passed."}]}));
    talk(&mut m, 3);
    json!({"type": "attached", "client": 2, "input_owner": 2, "client_input": "shared",
        "meta": {"id": B, "model": "m", "lifecycle": "live"},
        "conversation": {"api_messages": m, "messages_len": m.len()}, "pending_prompts": []})
}

/// `scroll.to` on a pane that isn't focused, with no glide: top, bottom,
/// an item's own row and a folded-away item's run summary (nothing
/// unfolds); an item not there is `not_found`; the focused pane's is the
/// user's. A row lands at the pane's top as far as its list scrolls: GPUI
/// lifts a top the rows under it can't fill the pane from, so a row past
/// the furthest top lands that top (B's transcript outgrows the short
/// window, so a row comes to the top that the end doesn't show there).
#[gpui_kit::test]
fn the_agents_scroll_moves_an_unfocused_pane_only(cx: &mut TestAppContext) {
    let (w, view, _client, _a, _b, _events) = a_and_b_at(cx, "d2b-scroll", b_long(), (1600., 400.));
    assert_eq!(agent(cx, w, &view, &Verb::ScrollTo { pane: P0, to: To::Top }), Err(policy::FOCUSED_PANE));
    assert_eq!(agent(cx, w, &view, &Verb::ScrollTo { pane: P1, to: To::Item(u64::MAX >> 2) }), Err(NO_ITEM));
    let top = |cx: &mut TestAppContext| {
        frame(cx, w);
        view.read_with(cx, |v, _| v.panes.get(P1).unwrap().list.logical_scroll_top().item_ix)
    };
    let r = agent(cx, w, &view, &Verb::ScrollTo { pane: P1, to: To::Bottom }).expect("admitted");
    assert_eq!(r.effects, Effects::SCROLL);
    let furthest = top(cx);
    agent(cx, w, &view, &Verb::ScrollTo { pane: P1, to: To::Top }).expect("admitted");
    assert_eq!(top(cx), 0, "at the top");
    view.read_with(cx, |v, _| assert!(!v.panes.get(P1).unwrap().scroller.active(), "no glide"));
    // Rows of their own: none shows the same item (a prompt's row follows
    // its item's; a summary covers a run). The first that can come to the
    // top, and the last.
    use crate::turns::Kind;
    let (own, folded) = view.read_with(cx, |v, _| {
        let p = v.panes.get(P1).unwrap();
        let mine = |d: &crate::turns::Disp| !matches!(d.kind, Kind::Day | Kind::Summary { .. });
        let own: Vec<(u64, usize)> = p
            .disp
            .iter()
            .enumerate()
            .filter(|(_, d)| mine(d) && p.disp.iter().filter(|x| x.item == d.item && x.kind != Kind::Day).count() == 1)
            .map(|(row, d)| (p.rows[d.item].id, row))
            .collect();
        // An item folded away, with no row of its own: its run's summary.
        let has_row = |k: usize| p.disp.iter().any(|x| x.item == k && mine(x));
        let folded = p.disp.iter().enumerate().find_map(|(row, d)| match d.kind {
            Kind::Summary { end, open: false } => (d.item..end).find(|&k| !has_row(k)).map(|k| (p.rows[k].id, row)),
            _ => None,
        });
        (own, folded.expect("an item folded away"))
    });
    let first = *own.iter().find(|(_, row)| (1..furthest).contains(row)).expect("a row of its own above the furthest top");
    for ((id, row), what) in
        [(first, "its row, at the top"), (*own.last().unwrap(), "its row, as far as the list scrolls"), (folded, "its run's summary")]
    {
        agent(cx, w, &view, &Verb::ScrollTo { pane: P1, to: To::Item(id) }).expect("admitted");
        assert_eq!(top(cx), row.min(furthest), "{what}");
        agent(cx, w, &view, &Verb::ScrollTo { pane: P1, to: To::Top }).expect("admitted");
    }
    view.read_with(cx, |v, _| {
        let p = v.panes.get(P1).unwrap();
        assert!(p.disp.iter().all(|d| !matches!(d.kind, Kind::Summary { open: true, .. })), "nothing unfolded");
    });
}

/// Each verb's regions, derived from what it changes (Shady #216): what
/// it arms for the next frame, read in its own step. A scroll, its pane's
/// list alone; `panel.set`, its side and, as the panes move, the layout; a
/// split, the layout and the new pane's tab strip and column; a close, the
/// layout. Nothing else.
#[gpui_kit::test]
fn each_verb_arms_the_regions_it_changes(cx: &mut TestAppContext) {
    use crate::cut::Cut;
    let (w, view, _client, _a, _b, _events) = a_and_b(cx, "d2b-regions", None);
    view.update(cx, |v, cx| {
        (v.panels.rail_collapsed, v.panels.right_collapsed) = (false, false);
        cx.notify();
    });
    frame(cx, w);
    let mut armed = |verb: Verb| {
        let got = cx
            .update_window(w, |_, window, cx| view.update(cx, |v, cx| (v.agent(verb, window, cx), v.cuts.armed().clone())))
            .expect("the window");
        frame(cx, w);
        got
    };
    let (r, cut) = armed(Verb::ScrollTo { pane: P1, to: To::Top });
    assert_eq!((r.map(|r| r.effects), cut), (Ok(Effects::SCROLL), Cut { scroll: vec![P1], ..Cut::default() }), "a scroll");
    let (r, cut) = armed(Verb::PanelSet { rail: Some(false), right: None });
    assert_eq!(r.map(|r| r.effects), Ok(Effects::LAYOUT.and(Effects::PERSIST)));
    assert!(cut.panels[0] && cut.layout && cut.tabs.is_empty() && cut.scroll.is_empty(), "a panel: its side, the layout: {cut:?}");
    let (r, cut) = armed(Verb::PaneSplit { pane: P1, side: Some(crate::split::Side::Down) });
    let new = r.expect("admitted").pane.expect("the new pane");
    assert!(cut.layout && cut.tabs == vec![new] && cut.scroll.is_empty(), "a split: the layout, the new pane's tabs: {cut:?}");
    let (r, cut) = armed(Verb::PaneClose { pane: new });
    assert!(r.is_ok() && cut.layout && cut.tabs.is_empty() && cut.scroll.is_empty(), "a close: the layout: {cut:?}");
}

/// G2's live inputs (`AppView::world`): B's prompt freezes P1 (no
/// scroll, no close, nothing that moves it) and holds the rail.
#[gpui_kit::test]
fn a_prompt_freezes_its_pane_and_holds_the_rail(cx: &mut TestAppContext) {
    let (w, view, _client, _a, _b, _events) = a_and_b(cx, "d2b-frozen", Some(7));
    let world = world(cx, w, &view);
    assert_eq!((world.frozen, world.attention), (vec![P1], [true, false]));
    for verb in [
        Verb::ScrollTo { pane: P1, to: To::Top },
        Verb::PaneClose { pane: P1 },
        Verb::PaneSplit { pane: P1, side: Some(crate::split::Side::Down) },
        Verb::PanelSet { rail: Some(false), right: None },
    ] {
        assert_eq!(agent(cx, w, &view, &verb), Err(policy::NEEDS_YOU), "{verb:?}");
    }
}

/// The other gates' live inputs: a listed chat that needs you holds the
/// rail; a kept draft is unsent text; a naming row is under way; the
/// pointer over a changed region holds the lease, and lets it go
/// [`crate::lease::LEASE`] after it last moved; a press held is a gesture.
#[gpui_kit::test]
fn the_gates_read_the_window_as_it_is(cx: &mut TestAppContext) {
    let (w, view, _client, _a, _b, _events) = a_and_b(cx, "d2b-gates", None);
    let calm = |cx: &mut TestAppContext| world(cx, w, &view);
    let world = calm(cx);
    assert!(world.frozen.is_empty() && world.attention == [false; 2] && world.unsent.is_empty() && world.under_way.is_none(), "{world:?}");
    const C: &str = "20261121-020000-cccc";
    poll(cx, &view, &[(A, 4, 0), (B, 1, 0), (C, 0, 1)]);
    assert!(calm(cx).attention[policy::RAIL], "C needs you");
    assert_eq!(agent(cx, w, &view, &Verb::PanelSet { rail: Some(false), right: None }), Err(policy::NEEDS_YOU));
    poll(cx, &view, &[(A, 4, 0), (B, 1, 0), (C, 0, 0)]);
    assert!(!calm(cx).attention[policy::RAIL], "answered");
    // G3: a draft kept for B's tab in P1.
    view.update(cx, |v, _| {
        let p = v.panes.get_mut(P1).unwrap();
        p.parked.drafts.put(B, crate::tabs::Draft { text: "half a thought".into(), cursor: 4, note: None });
    });
    assert_eq!(calm(cx).unsent, [P1]);
    assert_eq!(agent(cx, w, &view, &Verb::PaneClose { pane: P1 }), Err(policy::UNSENT_TEXT));
    view.update(cx, |v, _| {
        v.panes.get_mut(P1).unwrap().parked.drafts.take(B);
    });
    // G4: the naming row.
    view.update(cx, |v, _| v.model.named.naming = true);
    assert_eq!(agent(cx, w, &view, &Verb::ScrollTo { pane: P1, to: To::Top }), Err(Refusal::new(Code::Busy, policy::GESTURE)));
    view.update(cx, |v, _| v.model.named.naming = false);
    // G5: over P1, just moved; then long parked; a press held anywhere.
    let r1 = view.read_with(cx, |v, _| v.effective_now(1.).panes.iter().find(|p| p.id == P1).unwrap().rect);
    let at = (r1.x + 20., r1.y + 20.);
    view.update(cx, |v, _| v.lane.pointer = Some(Pointer { at, moved: Instant::now(), pressed: false }));
    assert_eq!(agent(cx, w, &view, &Verb::ScrollTo { pane: P1, to: To::Top }), Err(policy::LEASE));
    let parked = Instant::now().checked_sub(crate::lease::LEASE + Duration::from_millis(1)).unwrap();
    view.update(cx, |v, _| v.lane.pointer = Some(Pointer { at, moved: parked, pressed: false }));
    assert!(agent(cx, w, &view, &Verb::ScrollTo { pane: P1, to: To::Top }).is_ok(), "parked: no lease");
    view.update(cx, |v, _| v.lane.pointer = Some(Pointer { at: (1., 1.), moved: parked, pressed: true }));
    assert_eq!(agent(cx, w, &view, &Verb::ScrollTo { pane: P1, to: To::Top }), Err(Refusal::new(Code::Busy, policy::GESTURE)), "a press");
    view.update(cx, |v, _| v.lane.pointer = None);
    assert!(agent(cx, w, &view, &Verb::PaneClose { pane: P1 }).is_ok(), "nothing in the way");
}

/// The tripwire (§4.4 step 4): an agent-origin turn that sends input or
/// asks the model's sink to resume sends nothing, opens nothing, and
/// answers `internal`; the client is let go after it.
#[gpui_kit::test]
fn the_tripwire_drops_input_and_a_resume_and_answers_internal(cx: &mut TestAppContext) {
    let (w, view, client, mut a, _attaches, _events) = on_a_listing(cx, "d2b-trip", (1600., 900.), false);
    let tabs = view.read_with(cx, |v, _| v.model.tabs.iter().count());
    view.update(cx, |v, _| v.lane.trips_expected = true);
    assert_eq!(agent(cx, w, &view, &Verb::Misbehave { input: true, resume: true }), Err(INTERNAL));
    view.read_with(cx, |v, _| {
        assert_eq!(v.model.tabs.iter().count(), tabs, "no tab opened");
        assert_eq!(v.lane.tripped, 0, "counted, and taken");
    });
    assert_eq!(client.tripped(), 0, "the client's count taken");
    // Nothing reached the daemon: what it reads up to a message sent once
    // the turn is over (the bar is off), which goes.
    let seq = view.read_with(cx, |v, _| v.model.lives[v.panes.cur.live].held).expect("A's seq");
    client.on(seq).submit("sent after the turn").expect("sent");
    a.w.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
    let mut read = String::new();
    while !read.contains("sent after the turn") {
        let mut line = String::new();
        assert!(std::io::BufRead::read_line(&mut a.r, &mut line).unwrap() > 0, "the daemon's end closed: {read}");
        read.push_str(&line);
    }
    assert!(!read.contains("typed by no one"), "{read}");
}

/// G4 (Shady #217 B1): an IME's composition in the field with the keys is
/// under way, in any of the window's fields (`AppView::composing_now`): the
/// focused pane's composer, the find field. An otherwise admissible call
/// on the other pane is `busy: gesture` and changes nothing; the
/// composition ended, the same call is admitted.
#[gpui_kit::test]
fn an_ime_composition_is_under_way(cx: &mut TestAppContext) {
    use gpui_kit::{EntityInputHandler as _, Focusable as _};
    let (w, view, _client, _a, _b, _events) = a_and_b(cx, "d2b-ime", None);
    let scroll = Verb::ScrollTo { pane: P1, to: To::Top };
    let (composer, find) = view.read_with(cx, |v, _| (v.panes.cur.composer.clone(), v.find_input.clone()));
    assert!(agent(cx, w, &view, &scroll).is_ok(), "calm: admitted");
    frame(cx, w);
    // The composer, the keys in it.
    in_window(cx, w, |window, cx| {
        let focus = composer.read(cx).focus_handle(cx);
        window.focus(&focus, cx);
        composer.update(cx, |s, cx| s.replace_and_mark_text_in_range(None, "ni", None, window, cx));
    });
    assert_eq!(world(cx, w, &view).under_way, Some(policy::GESTURE), "composing in the composer");
    assert_eq!(agent(cx, w, &view, &scroll), Err(Refusal::new(Code::Busy, policy::GESTURE)), "the composer's");
    view.read_with(cx, |v, _| assert_eq!(*v.cuts.armed(), crate::cut::Cut::default(), "nothing committed"));
    in_window(cx, w, |window, cx| composer.update(cx, |s, cx| s.unmark_text(window, cx)));
    assert!(agent(cx, w, &view, &scroll).is_ok(), "the composition over: admitted");
    frame(cx, w);
    // The find field, the keys in it.
    in_window(cx, w, |window, cx| {
        let focus = find.read(cx).focus_handle(cx);
        window.focus(&focus, cx);
        find.update(cx, |s, cx| s.replace_and_mark_text_in_range(None, "ka", None, window, cx));
    });
    assert_eq!(agent(cx, w, &view, &scroll), Err(Refusal::new(Code::Busy, policy::GESTURE)), "the find field's");
    in_window(cx, w, |window, cx| find.update(cx, |s, cx| s.unmark_text(window, cx)));
    assert!(agent(cx, w, &view, &scroll).is_ok(), "over: admitted");
}

/// `panel.set` (Shady #217 B2) keeps its promise on the layout as drawn,
/// the split's yields included, not on the panels before the split
/// takes its room: opening the rail where the split would then yield the
/// open right panel, and opening the right panel where the split yields
/// it straight back, are `busy: no_room`, and nothing is saved.
#[gpui_kit::test]
fn the_agents_panel_set_is_judged_on_the_effective_layout(cx: &mut TestAppContext) {
    use crate::theme::Panels;
    let (w, view, _client, _a, _b, _events) = a_and_b(cx, "d2b-panel-yield", None);
    fn open(s: Side) -> bool {
        matches!(s, Side::Open(_))
    }
    // Widths where each case happens, from the one calculation render
    // draws with: before, as asked, and as `sides` alone would have it.
    let (rail_shut, both_shut) = view.read_with(cx, |v, _| {
        (
            Panels { rail_collapsed: true, right_collapsed: false, ..v.panels },
            Panels { rail_collapsed: true, right_collapsed: true, ..v.panels },
        )
    });
    // Before, as asked, and `sides` alone, as asked.
    type Case = dyn Fn(&crate::layout::Layout, &crate::layout::Layout, (Side, Side)) -> bool;
    let find = |before: Panels, asked: Panels, case: &Case| {
        view.read_with(cx, |v, _| {
            let lay = |width: f32, panels: Panels| crate::layout::effective(&crate::layout::LayoutIn { width, panels, ..v.layout_in(1.) });
            (800..2600).map(|x| x as f32).find(|&x| case(&lay(x, before), &lay(x, asked), crate::app::sides(x, asked, crate::chrome::MARK)))
        })
    };
    // The rail asked open: `sides` opens both, the split yields the right.
    let both = Panels { rail_collapsed: false, ..rail_shut };
    let x1 = find(rail_shut, both, &|b, a, s| open(b.right) && open(s.0) && open(s.1) && open(a.rail) && !open(a.right))
        .expect("a width where the rail fits but the split then yields the right panel");
    // The right asked open: `sides` opens it, the split yields it.
    let right = Panels { right_collapsed: false, ..both_shut };
    let x2 =
        find(both_shut, right, &|_, a, s| open(s.1) && !open(a.right)).expect("a width where the split yields the right panel at once");
    for (x, panels, verb, what) in [
        (x1, rail_shut, Verb::PanelSet { rail: Some(true), right: None }, "the rail, yielding the right panel"),
        (x2, both_shut, Verb::PanelSet { rail: None, right: Some(true) }, "the right panel, yielded at once"),
    ] {
        view.update(cx, |v, _| (v.width, v.panels) = (x, panels));
        assert_eq!(agent(cx, w, &view, &verb), Err(NO_ROOM), "{what} at {x}");
        view.read_with(cx, |v, _| assert_eq!(v.panels, panels, "{what}: nothing saved"));
    }
    // Where the split leaves both open: admitted, both open as drawn.
    view.update(cx, |v, _| (v.width, v.panels) = (2600., rail_shut));
    assert!(agent(cx, w, &view, &Verb::PanelSet { rail: Some(true), right: None }).is_ok(), "room for both");
    view.read_with(cx, |v, _| {
        let l = v.effective_now(1.);
        assert!(open(l.rail) && open(l.right), "both open: {l:?}");
    });
}

/// A split that yields a side (one holding neither attention nor the
/// focus holder: allowed, §4.4) cuts that side with the layout; the close
/// that brings it back, too. An empty pane's close detaches nothing.
#[gpui_kit::test]
fn a_split_that_yields_a_side_cuts_it(cx: &mut TestAppContext) {
    let (w, view, _client, _a, _attaches, _events) = on_a_listing(cx, "d2b-yield", (1400., 900.), false);
    view.update(cx, |v, cx| {
        (v.panels.rail_collapsed, v.panels.right_collapsed) = (false, false);
        cx.notify();
    });
    frame(cx, w);
    pointer_seen(cx, w, &view);
    let split = Verb::PaneSplit { pane: P0, side: Some(crate::split::Side::Right) };
    let d = view.read_with(cx, |v, _| {
        let p = v.plan(&split, 1.).expect("planned");
        policy::delta(&p.before, &p.after)
    });
    assert_eq!(d.closes, [false, true], "the right panel yields to the split: {d:?}");
    let mut armed = |verb: Verb| {
        let got = user(cx, w, &view, |v, window, cx| (v.agent(verb, window, cx), v.cuts.armed().clone()));
        frame(cx, w);
        got
    };
    let (r, cut) = armed(split);
    let new = r.expect("admitted").pane.expect("the new pane");
    assert_eq!((cut.layout, cut.panels), (true, [false, true]), "the layout and the right panel: {cut:?}");
    let (r, cut) = armed(Verb::PaneClose { pane: new });
    assert_eq!(r.map(|r| r.effects), Ok(Effects::REMOVE.and(Effects::LAYOUT).and(Effects::PERSIST)), "no detach: it held nothing");
    assert_eq!((cut.layout, cut.panels), (true, [false, true]), "the right panel back: {cut:?}");
}

/// G4, each source on its own (Shady #217 B3): a divider grabbed, a
/// panel's edge dragged, a layout flight, a panel moving, each menu, the
/// palette; then a restore not settled, the window's or a pane's tabs'.
/// Each alone refuses an otherwise admissible call, and gone, admits it.
#[gpui_kit::test]
fn g4_reads_each_source_on_its_own(cx: &mut TestAppContext) {
    use crate::menu::{At, Item, Menu};
    let (w, view, _client, _a, _b, _events) = a_and_b(cx, "d2b-g4", None);
    let scroll = Verb::ScrollTo { pane: P1, to: To::Top };
    let at = At::Point(gpui_kit::point(gpui_kit::px(200.), gpui_kit::px(200.)));
    type Set = Box<dyn Fn(&mut AppView, &mut gpui_kit::Window, &mut gpui_kit::Context<AppView>)>;
    type Off = Box<dyn Fn(&mut AppView)>;
    fn on(f: impl Fn(&mut AppView, &mut gpui_kit::Window, &mut gpui_kit::Context<AppView>) + 'static) -> Set {
        Box::new(f)
    }
    fn off(f: impl Fn(&mut AppView) + 'static) -> Off {
        Box::new(f)
    }
    let sources: Vec<(&str, policy::Why, Set, Off)> = vec![
        (
            "a divider grabbed",
            policy::GESTURE,
            on(|v, _, _| {
                let d = v.panes.tree.dividers(crate::split::Rect { x: 0., y: 0., w: 1000., h: 800. }).remove(0);
                v.panes.grab = Some(crate::split::Grab { divider: d, off: 0., moved: false });
            }),
            off(|v| v.panes.grab = None),
        ),
        ("a panel's edge dragged", policy::GESTURE, on(|v, _, _| v.grab_edge(true, 100.)), off(|v| v.drag = None)),
        (
            "a layout flight",
            policy::GESTURE,
            on(|v, _, _| {
                let t = v.panes.tree.clone();
                v.panes.flight = Some(crate::split::Flight::new(t.clone(), t, vec![], vec![]));
            }),
            off(|v| v.panes.flight = None),
        ),
        ("a panel moving", policy::GESTURE, on(|v, _, _| v.panel_fx.sides[1].moving = true), off(|v| v.panel_fx.sides[1].moving = false)),
        (
            "a worker's menu",
            policy::GESTURE,
            on(move |v, _, _| {
                let target = crate::wtabs::Target { session: A.into(), who: crate::wtabs::Who::new(2, "w", None), tab: None };
                v.menu = Some((Menu::new(vec![Item::new(crate::wtabs::Act::Open, "Open")], at, false), target));
            }),
            off(|v| v.menu = None),
        ),
        (
            "a session's menu",
            policy::GESTURE,
            on(move |v, _, _| {
                let target = crate::app::SessionTarget { session: A.into(), tab: None, row: None };
                v.smenu = Some((Menu::new(vec![Item::new(crate::app::SessionAct::Rename, "Rename")], at, false), target));
            }),
            off(|v| v.smenu = None),
        ),
        (
            "the workers menu",
            policy::GESTURE,
            on(move |v, _, _| v.wmenu = Some(Menu::new(vec![Item::new(1u64, "w")], at, false))),
            off(|v| v.wmenu = None),
        ),
        (
            "a picker",
            policy::GESTURE,
            on(move |v, _, _| {
                let t = crate::choice::Target {
                    kind: crate::choice::Kind::Model,
                    pane: P0,
                    attach_seq: 1,
                    values: Vec::new(),
                    current: "m".into(),
                    loading: false,
                    note: None,
                    notice: None,
                    pending: None,
                    refused: None,
                    off: None,
                    more: 0,
                    all: Vec::new(),
                    providers: Vec::new(),
                    names: Vec::new(),
                    shown: None,
                };
                v.choice.menu = Some((Menu::new(vec![Item::new(0usize, "m")], at, false), t));
            }),
            off(|v| v.choice.menu = None),
        ),
        (
            "the palette",
            policy::GESTURE,
            on(|v, window, cx| v.open_palette(crate::palette::Mode::GoTo, window, cx)),
            off(|v| v.palette = None),
        ),
        (
            "the window's restore",
            policy::RESTORING,
            on(|v, _, _| v.restore_panes.push((P1, crate::tabs::Saved::default()))),
            off(|v| v.restore_panes.clear()),
        ),
    ];
    for (what, why, set, unset) in sources {
        user(cx, w, &view, |v, window, cx| set(v, window, cx));
        assert_eq!(world(cx, w, &view).under_way, Some(why), "{what} alone");
        assert_eq!(agent(cx, w, &view, &scroll), Err(Refusal::new(Code::Busy, why)), "{what} alone");
        view.update(cx, |v, _| unset(v));
        assert!(agent(cx, w, &view, &scroll).is_ok(), "{what} gone: admitted");
    }
    // A pane's tabs restored, their session not listed yet.
    let saved = crate::tabs::Saved { sessions: vec!["20261121-030000-dddd".into()], ..Default::default() };
    let kept = view.update(cx, |v, _| std::mem::replace(&mut v.panes.get_mut(P1).unwrap().parked.tabs, crate::tabs::Tabs::restore(&saved)));
    assert_eq!(agent(cx, w, &view, &scroll), Err(Refusal::new(Code::Busy, policy::RESTORING)), "a pane's tabs restoring");
    view.update(cx, |v, _| v.panes.get_mut(P1).unwrap().parked.tabs = kept);
    assert!(agent(cx, w, &view, &scroll).is_ok(), "settled: admitted");
}

/// G2 and G3, each input on its own (Shady #217 B3). Frozen: a store's
/// prompt, its chat not listed; a tab's chat that needs you by the list,
/// no prompt in any store. The right panel holds attention while its NOW
/// names a prompt: the focused pane's. Unsent: the composer's text, the
/// secret field's, a refused steer's.
#[gpui_kit::test]
fn g2_and_g3_read_each_input_on_its_own(cx: &mut TestAppContext) {
    // A prompt alone: B's, B not listed.
    let (w, view, _client, _a, _b, _events) = a_and_b(cx, "d2b-g2-prompt", Some(7));
    view.update(cx, |v, _| v.model.sessions.retain(|s| s.id != B));
    let got = world(cx, w, &view);
    assert_eq!((got.frozen, got.attention), (vec![P1], [false, false]), "the prompt freezes P1; no row, not the focused pane's NOW");
    assert_eq!(agent(cx, w, &view, &Verb::ScrollTo { pane: P1, to: To::Top }), Err(policy::NEEDS_YOU));
    // The right panel's NOW names it once P1 is the focused pane: the
    // right panel may not close.
    user(cx, w, &view, |v, _, cx| v.focus_pane(P1, crate::pane::KeysTo::Pane, cx));
    assert_eq!(world(cx, w, &view).attention, [false, true], "NOW names B's prompt");
    view.read_with(cx, |v, _| assert!(matches!(v.rail_now(), crate::agent_rail::Now::Prompt(_)), "{:?}", v.rail_now()));
    // A chat that needs you by the list alone: C, a tab of P1's not shown.
    const C: &str = "20261121-020000-cccc";
    let (w, view, _client, _a, _b, _events) = a_and_b(cx, "d2b-g2-listed", None);
    view.update(cx, |v, _| {
        let t = &mut v.panes.get_mut(P1).unwrap().parked.tabs;
        t.open(C, "c", crate::tabs::Place::New);
        t.open(B, "b", crate::tabs::Place::Current);
    });
    poll(cx, &view, &[(A, 4, 0), (B, 1, 0), (C, 0, 1)]);
    view.read_with(cx, |v, _| {
        let p = v.panes.get(P1).unwrap();
        assert!(v.model.lives[p.live].transcript.pending_prompts().is_empty(), "no prompt in P1's store");
        assert_eq!(p.parked.tabs.current_session(), Some(B), "B shown");
    });
    assert_eq!(world(cx, w, &view).frozen, [P1], "C's tab freezes P1");
    poll(cx, &view, &[(A, 4, 0), (B, 1, 0), (C, 0, 0)]);
    assert!(world(cx, w, &view).frozen.is_empty(), "answered");
    // Unsent text, each kind alone.
    let close = Verb::PaneClose { pane: P1 };
    let (composer, secret) = view.read_with(cx, |v, _| {
        let p = v.panes.get(P1).unwrap();
        (p.composer.clone(), p.secret_input.clone())
    });
    in_window(cx, w, |window, cx| composer.update(cx, |s, cx| s.set_value("half a thought", window, cx)));
    assert_eq!((world(cx, w, &view).unsent, agent(cx, w, &view, &close)), (vec![P1], Err(policy::UNSENT_TEXT)), "the composer's");
    in_window(cx, w, |window, cx| composer.update(cx, |s, cx| s.set_value("", window, cx)));
    in_window(cx, w, |window, cx| secret.update(cx, |s, cx| s.set_value("hunter2", window, cx)));
    assert_eq!((world(cx, w, &view).unsent, agent(cx, w, &view, &close)), (vec![P1], Err(policy::UNSENT_TEXT)), "the secret field's");
    in_window(cx, w, |window, cx| secret.update(cx, |s, cx| s.set_value("", window, cx)));
    view.update(cx, |v, _| {
        let live = v.panes.get(P1).unwrap().live;
        let watch = &mut v.model.lives[live].watch;
        watch.steer_sent("sa_1", "and the relay too");
        assert!(watch.steer_refused("sa_1: gone"), "refused");
    });
    assert_eq!((world(cx, w, &view).unsent, agent(cx, w, &view, &close)), (vec![P1], Err(policy::UNSENT_TEXT)), "a refused steer's");
    view.update(cx, |v, _| {
        let live = v.panes.get(P1).unwrap().live;
        let _ = v.model.lives[live].watch.take_unsent();
    });
    assert!(world(cx, w, &view).unsent.is_empty(), "nothing unsent");
}

/// The tripwire's count (§4.4 step 4): what the client drops and what the
/// model's sink drops add up, each alone enough, in a turn and in a
/// remembered seq's events; a seq is forgotten at the end of its
/// `Detached` and no other event. Outside them nothing is dropped: the
/// user's own effects run. The cap on remembered seqs is two per
/// attachment.
#[gpui_kit::test]
fn the_tripwire_counts_each_drop_and_lets_the_user_through(cx: &mut TestAppContext) {
    let (w, view, _client, _a, _b, _events) = a_and_b(cx, "d2b-trip-count", None);
    view.update(cx, |v, _| v.lane.trips_expected = true);
    for (input, resume, n) in [(true, false, 1), (false, true, 1), (true, true, 2)] {
        let before = view.read_with(cx, |v, _| v.lane.trips_seen);
        assert_eq!(agent(cx, w, &view, &Verb::Misbehave { input, resume }), Err(INTERNAL), "input {input}, resume {resume}");
        view.read_with(cx, |v, _| assert_eq!(v.lane.trips_seen - before, n, "input {input}, resume {resume}"));
    }
    // A remembered seq's events.
    let seq = view.read_with(cx, |v, _| v.model.lives[v.panes.cur.live].held).expect("A's seq");
    view.update(cx, |v, _| {
        v.lane.seqs.push(seq);
        let before = v.lane.trips_seen;
        v.agent_events(seq, true, false);
        assert!(v.lane.agent() && v.model.read.held(), "its event, agent-origin");
        v.misbehave(true, true);
        v.agent_events(seq, false, false);
        assert_eq!(v.lane.trips_seen - before, 2, "both drops");
        assert!(!v.lane.agent() && !v.model.read.held(), "over");
        assert_eq!(v.lane.seqs, [seq], "an ordinary event keeps it");
        v.agent_events(seq, true, true);
        assert_eq!(v.lane.seqs, [seq], "its Detached, under way: kept");
        v.agent_events(seq, false, true);
        assert!(v.lane.seqs.is_empty(), "its Detached, done: forgotten");
        // The sink's tripwire, outside: nothing.
        let req = crate::named::ResumeRequest { label: "j".into(), target: "j".into(), cwd: None, by_name: false };
        let resume = crate::model::Effect::Resume { req, open: false, place: crate::tabs::Place::New };
        assert!(!v.trips(&resume), "the user's resume goes");
        v.lane.turn = true;
        assert!(!v.trips(&crate::model::Effect::ListSessions), "a list, in a turn, goes");
        assert!(v.trips(&resume) && v.lane.tripped == 1, "a resume, in a turn, is dropped and counted");
        v.lane.turn = false;
        v.lane.tripped = 0;
    });
    // The user's effect runs: input refused, on its way back to P0's
    // composer.
    view.update(cx, |v, _| v.effect(crate::model::Effect::Restore(P0, "back to you".into())));
    view.read_with(cx, |v, _| assert_eq!(v.panes.cur.restore.as_deref(), Some("back to you"), "the user's effect ran"));
    // The cap: one seq short of it, a close that releases one is admitted.
    let b = view.read_with(cx, |v, _| v.model.lives[v.panes.get(P1).unwrap().live].held).expect("B's seq");
    view.update(cx, |v, _| v.lane.seqs = (0..SEQS_MAX as u64).map(|s| s + 1000).collect());
    assert_eq!(SEQS_MAX, 10, "two per attachment");
    assert_eq!(agent(cx, w, &view, &Verb::PaneClose { pane: P1 }), Err(FULL_ATTACHMENTS), "at the cap");
    view.update(cx, |v, _| {
        v.lane.seqs.pop();
    });
    assert!(agent(cx, w, &view, &Verb::PaneClose { pane: P1 }).is_ok(), "one short of it");
    view.read_with(cx, |v, _| assert_eq!((v.lane.seqs.len(), v.lane.seqs.last()), (SEQS_MAX, Some(&b)), "B's remembered"));
}

/// I4 in an agent-origin turn: each focus call is caught (here counted;
/// any other test panics), even one that moves nothing.
#[gpui_kit::test]
fn i4_catches_each_focus_call(cx: &mut TestAppContext) {
    let (w, view, _client, _a, _attaches, _events) = on_a_listing(cx, "d2b-i4", (1600., 900.), false);
    user(cx, w, &view, |v, _, cx| {
        (v.lane.i4_expected, v.lane.turn) = (true, true);
        v.ask_keys(crate::pane::KeysTo::Pane);
        assert_eq!(v.lane.i4_seen, 1, "ask_keys");
        v.focus_pane(P0, crate::pane::KeysTo::Pane, cx);
        assert_eq!(v.lane.i4_seen, 2, "focus_pane, of the pane focused already");
        v.lane.turn = false;
        v.ask_keys(crate::pane::KeysTo::Pane);
        assert_eq!(v.lane.i4_seen, 2, "the user's: nothing");
    });
}

/// G5's input: once the lane watches (Any on, or an agent's turn), the
/// root sees the pointer move, press and release; never before (§1.7:
/// nothing tracked on user actions). The lease lasts
/// [`crate::lease::LEASE`] after a move, to the instant.
#[gpui_kit::test]
fn the_root_tracks_the_pointer_for_the_lease(cx: &mut TestAppContext) {
    use gpui_kit::{Modifiers, MouseButton, VisualTestContext, point, px};
    let (w, view, _client, _a, _attaches, _events) = on_a_listing(cx, "d2b-pointer", (1600., 900.), false);
    frame(cx, w);
    let at = point(px(700.), px(450.));
    VisualTestContext::from_window(w, cx).simulate_mouse_move(at, None, Modifiers::none());
    assert_eq!(view.read_with(cx, |v, _| v.lane.pointer), None, "never enabled: not watched");
    // An agent's turn (refused: P0 is the user's, G1 before G4) and the
    // lane watches, blind until the watch sees the pointer.
    assert_eq!(first(cx, w, &view, &Verb::PaneClose { pane: P0 }), Err(policy::FOCUSED_PANE));
    assert_eq!(view.read_with(cx, |v, _| (v.lane.watching, v.lane.blind)), (true, true), "watching, blind");
    frame(cx, w);
    let mut vcx = VisualTestContext::from_window(w, cx);
    vcx.simulate_mouse_move(at, None, Modifiers::none());
    let p = view.read_with(&vcx, |v, _| v.lane.pointer).expect("seen");
    assert_eq!((p.at, p.pressed), ((700., 450.), false), "moved");
    assert!(!view.read_with(&vcx, |v, _| v.lane.blind), "seen: no longer blind");
    vcx.simulate_mouse_down(at, MouseButton::Left, Modifiers::none());
    assert!(view.read_with(&vcx, |v, _| v.lane.pointer.is_some_and(|p| p.pressed)), "pressed");
    vcx.simulate_mouse_up(at, MouseButton::Left, Modifiers::none());
    assert!(view.read_with(&vcx, |v, _| v.lane.pointer.is_some_and(|p| !p.pressed)), "released");
    let moved = Instant::now();
    let lane = Lane { pointer: Some(Pointer { at: (1., 2.), moved, pressed: false }), ..Lane::default() };
    assert_eq!(lane.lease(moved + crate::lease::LEASE - Duration::from_nanos(1)), Some((1., 2.)), "just inside");
    assert_eq!(lane.lease(moved + crate::lease::LEASE), None, "at LEASE: gone");
    let held = Lane { pointer: Some(Pointer { at: (1., 2.), moved, pressed: true }), ..Lane::default() };
    assert_eq!(held.lease(moved + crate::lease::LEASE * 10), Some((1., 2.)), "a press holds it");
}

/// The first agent call of a run straight to the view (the direct entry),
/// the pointer as it was before the lane watched: answered and nothing
/// more (`AppView::agent`, not [`agent`]'s first move).
fn first(cx: &mut TestAppContext, w: AnyWindowHandle, view: &Entity<AppView>, verb: &Verb) -> Result<Option<PaneId>, Refusal> {
    user(cx, w, view, |v, window, cx| v.agent(verb.clone(), window, cx).map(|r| r.pane))
}

/// P0's drawn rect's point 20 px in from its corner.
fn in_p0(cx: &mut TestAppContext, view: &Entity<AppView>) -> gpui_kit::Point<gpui_kit::Pixels> {
    let r = view.read_with(cx, |v, _| v.effective_now(1.).panes.iter().find(|p| p.id == P0).unwrap().rect);
    gpui_kit::point(gpui_kit::px(r.x + 20.), gpui_kit::px(r.y + 20.))
}

/// B1 (Shady #253), at the boundary: a press held as the lane starts
/// watching, the pointer never moving. GPUI keeps the pointer's position
/// but not its buttons, and the watch is only in the frames drawn after
/// the lane starts: until the watch sees a move, a press or a release,
/// whether a button is held is unknown, and unknown is held. Every
/// admission is `busy: gesture` (G4), before a frame and after, however
/// many calls; the release ends it, its lease is G5's as any release's
/// (LEASE from it, over P0, which the split resizes); then the split runs.
/// The calls renew nothing: the pointer is as the release left it. And
/// none of it re-aims: a press in the new pane before any move there is
/// refused.
#[gpui_kit::test]
fn a_press_held_as_the_lane_starts_watching_holds_every_call_until_its_release(cx: &mut TestAppContext) {
    use gpui_kit::{Modifiers, MouseButton, VisualTestContext};
    let (w, view, _client, _a, _attaches, _events) = on_a_listing(cx, "b1-held", (1600., 900.), false);
    frame(cx, w);
    let at = in_p0(cx, &view);
    VisualTestContext::from_window(w, cx).simulate_mouse_down(at, MouseButton::Left, Modifiers::none());
    assert_eq!(view.read_with(cx, |v, _| (v.lane.watching, v.lane.pointer)), (false, None), "Off: nothing watched");
    let split = Verb::PaneSplit { pane: P0, side: Some(crate::split::Side::Right) };
    let gesture = Err(Refusal::new(Code::Busy, policy::GESTURE));
    assert_eq!(first(cx, w, &view, &split), gesture, "the first call, in the turn the watch starts in: before any frame");
    assert!(view.read_with(cx, |v, _| v.lane.watching), "watching from that call on");
    for n in 0..3 {
        frame(cx, w);
        assert_eq!(first(cx, w, &view, &split), gesture, "the watch drawn, the press held still: call {n}");
    }
    assert_eq!(view.read_with(cx, |v, _| v.panes.len()), 1, "nothing refused changed anything");
    VisualTestContext::from_window(w, cx).simulate_mouse_up(at, MouseButton::Left, Modifiers::none());
    let seen = view.read_with(cx, |v, _| v.lane.pointer).expect("the release, seen");
    assert_eq!((seen.at, seen.pressed), ((f32::from(at.x), f32::from(at.y)), false), "released where it was held");
    assert_eq!(first(cx, w, &view, &split), Err(policy::LEASE), "the release's lease, over P0");
    let parked = seen.moved.checked_sub(crate::lease::LEASE).unwrap();
    view.update(cx, |v, _| v.lane.pointer.as_mut().unwrap().moved = parked);
    assert_eq!(first(cx, w, &view, &split), Ok(Some(P1)), "known released, the lease out: admitted");
    assert!(first(cx, w, &view, &Verb::PaneSplit { pane: P0, side: Some(crate::split::Side::Down) }).is_ok(), "and the next");
    let p = view.read_with(cx, |v, _| v.lane.pointer).expect("the pointer");
    assert_eq!((p.at, p.moved, p.pressed), (seen.at, parked, false), "no call renewed a lease or a press");
    assert_eq!(world(cx, w, &view).under_way, None, "nothing under way");
    // Re-aim: P1 is the agent's, drawn, and no move has been in it.
    frame(cx, w);
    let r1 = view.read_with(cx, |v, _| v.effective_now(1.).panes.iter().find(|p| p.id == P1).unwrap().rect);
    let in_p1 = gpui_kit::point(gpui_kit::px(r1.x + 20.), gpui_kit::px(r1.y + 20.));
    VisualTestContext::from_window(w, cx).simulate_mouse_down(in_p1, MouseButton::Left, Modifiers::none());
    assert!(view.read_with(cx, |v, _| v.aims.note.is_some()), "a press in P1 before a move there: refused");
    VisualTestContext::from_window(w, cx).simulate_mouse_up(in_p1, MouseButton::Left, Modifiers::none());
}

/// B1 (Shady #253), at the boundary: the pointer moved over P0 just
/// before the lane watched, then still. The first call is held without a
/// second move (G4: the button unknown), and so is every call after the
/// watch is drawn, until the watch's first move: from it, G5's lease over
/// P0 holds the split, and its expiry lets it run (a still pointer, known
/// released, freezes nothing).
#[gpui_kit::test]
fn a_move_just_before_the_lane_watches_holds_the_first_call_without_another(cx: &mut TestAppContext) {
    use gpui_kit::{Modifiers, VisualTestContext};
    let (w, view, _client, _a, _attaches, _events) = on_a_listing(cx, "b1-moved", (1600., 900.), false);
    frame(cx, w);
    let at = in_p0(cx, &view);
    VisualTestContext::from_window(w, cx).simulate_mouse_move(at, None, Modifiers::none());
    assert_eq!(view.read_with(cx, |v, _| v.lane.pointer), None, "Off: not watched");
    let split = Verb::PaneSplit { pane: P0, side: Some(crate::split::Side::Right) };
    let gesture = Err(Refusal::new(Code::Busy, policy::GESTURE));
    assert_eq!(first(cx, w, &view, &split), gesture, "the first call, no second move");
    frame(cx, w);
    assert_eq!(first(cx, w, &view, &split), gesture, "the watch drawn, the pointer still");
    VisualTestContext::from_window(w, cx).simulate_mouse_move(at, None, Modifiers::none());
    let seen = view.read_with(cx, |v, _| v.lane.pointer).expect("the move, seen");
    assert!(!seen.pressed, "no button");
    assert_eq!(first(cx, w, &view, &split), Err(policy::LEASE), "the move's lease, over P0");
    view.update(cx, |v, _| v.lane.pointer.as_mut().unwrap().moved = seen.moved.checked_sub(crate::lease::LEASE).unwrap());
    assert_eq!(first(cx, w, &view, &split), Ok(Some(P1)), "still since: admitted");
}

/// `rev` (§2.2, §6 "Temporal"): the view's, computed on demand. The user's
/// structural changes bump it: a divider moved 1 % or more, a tab shown,
/// a panel toggled, the focus moved, a resize that changes a yield. What
/// isn't structure doesn't: a divider under 1 %, a resize with the same
/// yields, a prompt arriving, a scroll. An agent's commit is one more than
/// the rev before it; a refusal changes nothing.
#[gpui_kit::test]
fn rev_follows_the_layouts_structure(cx: &mut TestAppContext) {
    const C: &str = "20261121-020000-cccc";
    let (w, view, _client, _a, _b, _events) = a_and_b(cx, "d2b-rev", None);
    let rev = |cx: &mut TestAppContext| view.read_with(cx, |v, _| v.rev());
    // Wide: either panel opens beside the split.
    view.update(cx, |v, _| v.width = 2600.);
    let last = std::cell::Cell::new(rev(cx));
    let check = |cx: &mut TestAppContext, what: &str, bumps: bool| {
        let now = rev(cx);
        assert_eq!(now, last.get() + u64::from(bumps), "{what}");
        assert_eq!(rev(cx), now, "{what}: computed again, the same");
        last.set(now);
    };
    let step = |cx: &mut TestAppContext,
                what: &str,
                bumps: bool,
                f: &dyn Fn(&mut AppView, &mut gpui_kit::Window, &mut gpui_kit::Context<AppView>)| {
        user(cx, w, &view, |v, window, cx| f(v, window, cx));
        check(cx, what, bumps);
    };
    let share = |v: &mut AppView, s: f32| {
        if let crate::split::Node::Split { ratios, .. } = &mut v.panes.tree {
            *ratios = vec![s, 1. - s];
        }
    };
    step(cx, "nothing", false, &|_, _, _| {});
    step(cx, "a divider under 1 %", false, &|v, _, _| share(v, 0.504));
    step(cx, "a divider by 1 %", true, &|v, _, _| share(v, 0.514));
    poll(cx, &view, &[(A, 4, 1), (B, 1, 0)]);
    check(cx, "a prompt arriving, listed", false);
    step(cx, "a tab added and shown", true, &|v, _, _| v.panes.get_mut(P1).unwrap().parked.tabs.open(C, "c", crate::tabs::Place::New));
    step(cx, "a tab clicked", true, &|v, _, _| v.panes.get_mut(P1).unwrap().parked.tabs.open(B, "b", crate::tabs::Place::Current));
    step(cx, "the focus moved", true, &|v, _, cx| v.focus_pane(P1, crate::pane::KeysTo::Pane, cx));
    step(cx, "and back", true, &|v, _, cx| v.focus_pane(P0, crate::pane::KeysTo::Pane, cx));
    let open = view.read_with(cx, |v, _| v.panels.rail_collapsed);
    step(cx, "a panel toggled", true, &|v, _, _| v.panels.rail_collapsed = !open);
    // Widths: the same yields, then another.
    let yields = |v: &AppView, x: f32| {
        let l = crate::layout::effective(&crate::layout::LayoutIn { width: x, ..v.layout_in(1.) });
        (matches!(l.rail, Side::Open(_)), matches!(l.right, Side::Open(_)), l.folded)
    };
    let (x0, same, other) = view.read_with(cx, |v, _| {
        let x0 = v.width;
        let same = (1..200).map(|d| x0 - d as f32).find(|x| yields(v, *x) == yields(v, x0)).expect("a width with the same yields");
        let other = (1..2000).map(|d| x0 - d as f32).find(|x| yields(v, *x) != yields(v, x0)).expect("a width with another yield");
        (x0, same, other)
    });
    step(cx, "a resize, the same yields", false, &|v, _, _| v.width = same);
    step(cx, "a resize that changes a yield", true, &|v, _, _| v.width = other);
    step(cx, "back", true, &|v, _, _| v.width = x0);
    // The agent's: a scroll changes no structure; a split does, once.
    let last = last.get();
    let r = agent(cx, w, &view, &Verb::ScrollTo { pane: P1, to: To::Top }).expect("a scroll");
    assert_eq!((r.rev, rev(cx)), (last, last), "a scroll");
    assert_eq!(agent(cx, w, &view, &Verb::PaneClose { pane: P0 }), Err(policy::FOCUSED_PANE));
    assert_eq!(rev(cx), last, "a refusal");
    let r = agent(cx, w, &view, &Verb::PaneSplit { pane: P1, side: Some(crate::split::Side::Down) }).expect("a split");
    assert_eq!((r.rev, rev(cx)), (last + 1, last + 1), "a split: one more");
    // The user's change before an agent's call is its own step.
    view.update(cx, |v, _| share(v, 0.6));
    let r = agent(cx, w, &view, &Verb::PaneClose { pane: r.pane.unwrap() }).expect("a close");
    assert_eq!(r.rev, last + 3, "the user's divider, then the agent's close");
}

/// `rev`'s cost (§2.2): linear in tabs, at most 100 µs for 9 panes × 500
/// tabs in a release build. Here, in the unoptimised test build, the
/// fastest of 20 is under 20 ms: linear, nothing quadratic.
#[gpui_kit::test]
fn revs_signature_on_nine_panes_of_500_tabs(cx: &mut TestAppContext) {
    let (w, view, _client, _a, _attaches, _events) = on_a_listing(cx, "d2b-rev-cost", (2400., 1400.), false);
    let sides = [crate::split::Side::Right, crate::split::Side::Down];
    user(cx, w, &view, |v, window, cx| {
        let mut n = 0;
        while v.panes.len() < 9 {
            let ids: Vec<PaneId> = v.panes.iter().map(|p| p.id).collect();
            let made = ids.iter().any(|id| v.split_into(*id, Some(sides[n % 2]), None, window, cx).is_ok());
            assert!(made, "a ninth pane: {}", v.panes.len());
            n += 1;
        }
        for p in v.panes.iter().map(|p| p.id).collect::<Vec<_>>() {
            v.in_pane(p, |v| {
                for i in 0..500 {
                    v.model.tabs.open(&format!("20261121-{:06}-{:04x}", p.index(), i), "t", crate::tabs::Place::New);
                }
            });
        }
    });
    let best = view.read_with(cx, |v, _| {
        assert_eq!(v.panes.iter().map(|p| v.tabs_of(p).iter().count()).sum::<usize>(), 9 * 500 + 1, "9 × 500 tabs, and A's");
        (0..20)
            .map(|_| {
                let t = Instant::now();
                std::hint::black_box(v.signature());
                t.elapsed()
            })
            .min()
            .unwrap()
    });
    assert!(best < Duration::from_millis(20), "{best:?}");
}
