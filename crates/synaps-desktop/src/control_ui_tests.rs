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
use crate::split_motion_tests::{A, B, Conn, after, attached, frame, level, moves, on_a_listing, open_wide, rest};
use crate::test_waits;

const P0: PaneId = PaneId::FIRST;
const P1: PaneId = PaneId::nth(1);

/// One agent call, in its own turn.
fn agent(cx: &mut TestAppContext, w: AnyWindowHandle, view: &Entity<AppView>, verb: Verb) -> Result<Receipt, Refusal> {
    cx.update_window(w, |_, window, cx| view.update(cx, |v, cx| v.agent(verb, window, cx))).expect("the window")
}

/// The daemon's list, as a poll brings it: `(id, messages, awaiting)`,
/// none busy.
fn poll(cx: &mut TestAppContext, view: &Entity<AppView>, sessions: &[(&str, usize, u32)]) {
    let busy: Vec<(&str, usize, u32, bool)> = sessions.iter().map(|&(id, m, a)| (id, m, a, false)).collect();
    poll_busy(cx, view, &busy);
}

/// [`poll`], each `(id, messages, awaiting, busy)`.
fn poll_busy(cx: &mut TestAppContext, view: &Entity<AppView>, sessions: &[(&str, usize, u32, bool)]) {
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
fn a_and_b(cx: &mut TestAppContext, name: &str, prompt: Option<u64>) -> Harness {
    a_and_b_at(cx, name, attached(B, prompt), (1600., 900.))
}

/// [`a_and_b`] in a window `size`, B attached as `b_attached` says.
fn a_and_b_at(cx: &mut TestAppContext, name: &str, b_attached: Value, size: (f32, f32)) -> Harness {
    let (w, view, client, a, attaches, events) = on_a_listing(cx, name, size, false);
    poll(cx, &view, &[(A, 4, 0), (B, 1, 0)]);
    assert_eq!(agent(cx, w, &view, Verb::PaneSplit { pane: P0, side: Some(crate::split::Side::Right) }).map(|r| r.pane), Ok(Some(P1)));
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
    (w, view, client, a, b, events)
}

/// The window, its view, the client, A's and B's daemon ends, the events.
type Harness = (AnyWindowHandle, Entity<AppView>, Client, Conn, Conn, async_channel::Receiver<Event>);

/// The agent's split: an empty pane, the focus where it was, no attach,
/// and the layout drawn landed in its first frame at Full. The user's
/// Ctrl+\ (its contrast) focuses its new pane.
#[gpui_kit::test]
fn the_agents_split_is_an_empty_pane_and_the_focus_stays(cx: &mut TestAppContext) {
    let (w, view, _client, _a, attaches, _events) = on_a_listing(cx, "d2b-split", (1600., 900.), false);
    level(cx, crate::motion::Level::Full);
    let r = agent(cx, w, &view, Verb::PaneSplit { pane: P0, side: Some(crate::split::Side::Right) }).expect("admitted");
    assert_eq!(r, Receipt { cmd: "pane.split", effects: Effects::LAYOUT.and(Effects::ADD).and(Effects::PERSIST), pane: Some(P1) });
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
    assert_eq!(agent(cx, w, &view, Verb::PaneClose { pane: P0 }), Err(policy::FOCUSED_PANE), "never the focused pane");
    let seq = view.read_with(cx, |v, _| v.model.lives[v.panes.get(P1).unwrap().live].held).expect("B's attachment");
    let r = agent(cx, w, &view, Verb::PaneClose { pane: P1 }).expect("admitted");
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
    assert_eq!(agent(cx, w, &view, Verb::PaneClose { pane: P1 }), Err(NOT_FOUND), "a pane gone");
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
/// `bad_args`; a side as it is changes nothing.
#[gpui_kit::test]
fn the_agents_panel_set_never_folds_the_other_side(cx: &mut TestAppContext) {
    let (w, view, _client, _a, _attaches, _events) = on_a_listing(cx, "d2b-panels", (1920., 1080.), false);
    open_wide(cx, w, &view);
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
    let r = agent(cx, w, &view, Verb::PanelSet { rail: Some(false), right: Some(true) }).expect("as it is");
    assert_eq!(r.effects, Effects::NONE, "nothing changes");
    assert_eq!(agent(cx, w, &view, Verb::PanelSet { rail: None, right: None }), Err(NO_SIDE));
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
    assert_eq!(agent(cx, w, &view, Verb::PanelSet { rail: Some(true), right: None }), Err(NO_ROOM), "the agent's: no_room");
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
    assert_eq!(agent(cx, w, &view, Verb::ScrollTo { pane: P0, to: To::Top }), Err(policy::FOCUSED_PANE));
    assert_eq!(agent(cx, w, &view, Verb::ScrollTo { pane: P1, to: To::Item(u64::MAX >> 2) }), Err(NO_ITEM));
    let top = |cx: &mut TestAppContext| {
        frame(cx, w);
        view.read_with(cx, |v, _| v.panes.get(P1).unwrap().list.logical_scroll_top().item_ix)
    };
    let r = agent(cx, w, &view, Verb::ScrollTo { pane: P1, to: To::Bottom }).expect("admitted");
    assert_eq!(r.effects, Effects::SCROLL);
    let furthest = top(cx);
    agent(cx, w, &view, Verb::ScrollTo { pane: P1, to: To::Top }).expect("admitted");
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
        agent(cx, w, &view, Verb::ScrollTo { pane: P1, to: To::Item(id) }).expect("admitted");
        assert_eq!(top(cx), row.min(furthest), "{what}");
        agent(cx, w, &view, Verb::ScrollTo { pane: P1, to: To::Top }).expect("admitted");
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
    view.read_with(cx, |v, cx| {
        let world = v.world(cx);
        assert_eq!((world.frozen, world.attention), (vec![P1], [true, false]));
    });
    for verb in [
        Verb::ScrollTo { pane: P1, to: To::Top },
        Verb::PaneClose { pane: P1 },
        Verb::PaneSplit { pane: P1, side: Some(crate::split::Side::Down) },
        Verb::PanelSet { rail: Some(false), right: None },
    ] {
        assert_eq!(agent(cx, w, &view, verb), Err(policy::NEEDS_YOU), "{verb:?}");
    }
}

/// The other gates' live inputs: a listed chat that needs you holds the
/// rail; a kept draft is unsent text; a naming row is under way; the
/// pointer over a changed region holds the lease, and lets it go
/// [`crate::lease::LEASE`] after it last moved; a press held is a gesture.
#[gpui_kit::test]
fn the_gates_read_the_window_as_it_is(cx: &mut TestAppContext) {
    let (w, view, _client, _a, _b, _events) = a_and_b(cx, "d2b-gates", None);
    let calm = |cx: &mut TestAppContext| view.read_with(cx, |v, cx| v.world(cx));
    let world = calm(cx);
    assert!(world.frozen.is_empty() && world.attention == [false; 2] && world.unsent.is_empty() && world.under_way.is_none(), "{world:?}");
    const C: &str = "20261121-020000-cccc";
    poll(cx, &view, &[(A, 4, 0), (B, 1, 0), (C, 0, 1)]);
    assert!(calm(cx).attention[policy::RAIL], "C needs you");
    assert_eq!(agent(cx, w, &view, Verb::PanelSet { rail: Some(false), right: None }), Err(policy::NEEDS_YOU));
    poll(cx, &view, &[(A, 4, 0), (B, 1, 0), (C, 0, 0)]);
    assert!(!calm(cx).attention[policy::RAIL], "answered");
    // G3: a draft kept for B's tab in P1.
    view.update(cx, |v, _| {
        let p = v.panes.get_mut(P1).unwrap();
        p.parked.drafts.put(B, crate::tabs::Draft { text: "half a thought".into(), cursor: 4, note: None });
    });
    assert_eq!(calm(cx).unsent, [P1]);
    assert_eq!(agent(cx, w, &view, Verb::PaneClose { pane: P1 }), Err(policy::UNSENT_TEXT));
    view.update(cx, |v, _| {
        v.panes.get_mut(P1).unwrap().parked.drafts.take(B);
    });
    // G4: the naming row.
    view.update(cx, |v, _| v.model.named.naming = true);
    assert_eq!(agent(cx, w, &view, Verb::ScrollTo { pane: P1, to: To::Top }), Err(Refusal::new(Code::Busy, policy::GESTURE)));
    view.update(cx, |v, _| v.model.named.naming = false);
    // G5: over P1, just moved; then long parked; a press held anywhere.
    let r1 = view.read_with(cx, |v, _| v.effective_now(1.).panes.iter().find(|p| p.id == P1).unwrap().rect);
    let at = (r1.x + 20., r1.y + 20.);
    view.update(cx, |v, _| v.lane.pointer = Some(Pointer { at, moved: Instant::now(), pressed: false }));
    assert_eq!(agent(cx, w, &view, Verb::ScrollTo { pane: P1, to: To::Top }), Err(policy::LEASE));
    let parked = Instant::now().checked_sub(crate::lease::LEASE + Duration::from_millis(1)).unwrap();
    view.update(cx, |v, _| v.lane.pointer = Some(Pointer { at, moved: parked, pressed: false }));
    assert!(agent(cx, w, &view, Verb::ScrollTo { pane: P1, to: To::Top }).is_ok(), "parked: no lease");
    view.update(cx, |v, _| v.lane.pointer = Some(Pointer { at: (1., 1.), moved: parked, pressed: true }));
    assert_eq!(agent(cx, w, &view, Verb::ScrollTo { pane: P1, to: To::Top }), Err(Refusal::new(Code::Busy, policy::GESTURE)), "a press");
    view.update(cx, |v, _| v.lane.pointer = None);
    assert!(agent(cx, w, &view, Verb::PaneClose { pane: P1 }).is_ok(), "nothing in the way");
}

/// The tripwire (§4.4 step 4): an agent-origin turn that sends input or
/// asks the model's sink to resume sends nothing, opens nothing, and
/// answers `internal`; the client is let go after it.
#[gpui_kit::test]
fn the_tripwire_drops_input_and_a_resume_and_answers_internal(cx: &mut TestAppContext) {
    let (w, view, client, mut a, _attaches, _events) = on_a_listing(cx, "d2b-trip", (1600., 900.), false);
    let tabs = view.read_with(cx, |v, _| v.model.tabs.iter().count());
    view.update(cx, |v, _| v.lane.trips_expected = true);
    assert_eq!(agent(cx, w, &view, Verb::Misbehave), Err(INTERNAL));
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
