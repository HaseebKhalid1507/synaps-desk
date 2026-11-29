//! D9 in the window (synaps-cards `docs/blocks.md` v1.3 §6.4, §8.2's D9
//! row; B7's `blocks/2`): the top strip drawn in the sticky layer over the
//! list, two fixed lines, reflowing nothing; the cap of 1, a second put
//! on top drawn at its call, marked; `p` unpinning it to its anchor's row
//! and pinning it back (the hover's `unpin`, the walk's key); `×`
//! dismissing it to its tombstone there, its click showing it again; the
//! inline labels pinned under it; and the layer's cover over it.
//!
//! The helpers are `ui_tests`' own, from [`super`] (`test_kit`), and D5's,
//! D6b's and D7's window helpers.

use gpui_kit::{AnyWindowHandle, AppContext as _, Entity, ListOffset, TestAppContext, px};
use serde_json::{Value, json};
use synaps_client::blocks::Ref;

use super::answer_tests::has;
use super::blocks_ui_tests::{board, bounds, click, drawn, mouse, open_session, round};
use super::handback_ui_tests::{agent, lands, last, sends};
use super::keys_tests::press;
use super::rail_wishes_ui_tests::written;
use super::walk_tests::{call, enter, landed, restart, settled_with};
use super::{fluid_frame, motion_level, open_at, row_tops, settle, wait};
use crate::app::AppView;
use crate::motion::Level;
use crate::top_strip::strip_h;
use crate::turns::Kind;
use crate::walk::{At, Painted};

type W = (AnyWindowHandle, Entity<AppView>);

fn row(name: &str) -> u64 {
    crate::blocks::row_id(&Ref::parse(name).expect("an id"))
}

/// The blocks demo session in a window `w` px wide, its board drawn.
fn blocks_at(cx: &mut TestAppContext, w: f32) -> W {
    let (win, view, _events) = open_at(cx, (w, 1000.), crate::theme::Panels::default().text_size);
    open_session(cx, win, &view, crate::demo::BLOCKS, crate::tabs::Place::Current);
    (win, view)
}

/// The agent's mission, a status put on top.
fn goal() -> Value {
    json!([{"op":"put","id":"goal","kind":"status","title":"Mission","at":"top","body":{
        "text":"Ship a reversible token rollover","detail":"v1 sessions stay valid inside the cutoff","progress":{"n":2,"of":5},"state":"working"}}])
}

fn strip(cx: &mut TestAppContext, w: AnyWindowHandle, name: &str) -> Option<gpui_kit::Bounds<gpui_kit::Pixels>> {
    bounds(cx, w, format!("top-strip {}", row(name)))
}

/// Block `name`'s transcript row, if one draws it: its display index and
/// the row id of the item it hangs at.
fn in_list(cx: &mut TestAppContext, view: &Entity<AppView>, name: &str) -> Option<(usize, u64)> {
    let id = row(name);
    view.read_with(cx, |v, _| {
        let items = v.model.lives[v.panes.cur.live].shown().items();
        v.panes
            .cur
            .disp
            .iter()
            .enumerate()
            .find_map(|(ix, d)| (d.id == id && matches!(d.kind, Kind::Block { .. })).then(|| (ix, items.get(d.item).map_or(0, |it| it.id))))
    })
}

/// The drawn board's top block's anchor row.
fn top_row(cx: &mut TestAppContext, view: &Entity<AppView>) -> Option<u64> {
    view.read_with(cx, |v, _| v.model.lives[v.panes.cur.live].transcript.drawn().and_then(|d| d.top_row))
}

/// Display row `ix` brought to the list's top, the tail not followed.
fn scroll_to(cx: &mut TestAppContext, w: AnyWindowHandle, view: &Entity<AppView>, ix: usize) {
    view.update(cx, |v, cx| {
        v.panes.cur.list.pause_following_tail();
        v.panes.cur.list.scroll_to(ListOffset { item_ix: ix, offset_in_item: px(0.) });
        cx.notify();
    });
    cx.run_until_parked();
    settle(cx, w, 8);
}

/// Every row the list laid out: its id, its top and its height.
fn laid(cx: &mut TestAppContext, view: &Entity<AppView>) -> Vec<(u64, f32, f32)> {
    view.read_with(cx, |v, _| {
        let p = &v.panes.cur;
        p.disp
            .iter()
            .enumerate()
            .filter_map(|(ix, d)| p.list.bounds_for_item(ix).map(|b| (d.id, f32::from(b.top()), f32::from(b.size.height))))
            .collect()
    })
}

/// The strip's hover action `act`, clicked: the pointer over it first, so
/// it draws.
fn act(cx: &mut TestAppContext, w: AnyWindowHandle, name: &str, act: &str) {
    let over = drawn(cx, w, format!("top-strip-head {}", row(name))).center();
    mouse(cx, w, over, "move");
    let at = drawn(cx, w, format!("hover-act {} {act}", row(name))).center();
    click(cx, w, at);
}

/// The pointer off the list, the writes it asked for landed, the board
/// drawn again.
fn away(cx: &mut TestAppContext, w: AnyWindowHandle, view: &Entity<AppView>) {
    mouse(cx, w, gpui_kit::point(px(4.), px(990.)), "move");
    wait(cx, w, view, 1000);
    written(cx, view);
    super::blocks_ui_tests::board(cx, w, view);
    written(cx, view);
    settle(cx, w, 8);
}

/// §6.4: the block on top draws as the strip, a layer over the list: at
/// the list's top, across the column, two lines and its rule high whatever
/// it holds. No row draws it, and every row the list had laid out is
/// where it was: it reflows nothing.
#[gpui_kit::test]
fn the_strip_draws_over_the_list_and_reflows_nothing(cx: &mut TestAppContext) {
    let (w, view) = blocks_at(cx, 1280.);
    // Read from a row past the first (the first's head room: below).
    scroll_to(cx, w, &view, 3);
    let before = laid(cx, &view);
    assert!(before.len() > 4, "rows laid out: {before:?}");
    assert!(strip(cx, w, "goal").is_none());
    round(cx, w, &view, &[("toolu_top1", goal(), true)]);
    let s = strip(cx, w, "goal");
    assert!(s.is_some(), "the strip drawn");
    let s = s.unwrap();
    let pane = view.read_with(cx, |v, _| v.panes.cur.id.index());
    let list = drawn(cx, w, format!("pane-list {pane}"));
    let (h, column, left) =
        view.read_with(cx, |v, cx| (strip_h(&crate::theme::metrics(cx)), v.panes.cur.layout.column, v.panes.cur.layout.left));
    assert_eq!(s.top(), list.top(), "at the list's top");
    assert_eq!(f32::from(s.size.height), h + 1., "two lines and its rule");
    assert_eq!((f32::from(s.left() - list.left()), f32::from(s.size.width)), (left, column), "across the column");
    assert!(has(cx, w, format!("top-strip-title {}", row("goal"))) && has(cx, w, format!("top-strip-spine {}", row("goal"))));
    assert!(in_list(cx, &view, "goal").is_none(), "no row draws it");
    let after = laid(cx, &view);
    for r in &before {
        assert!(after.contains(r), "row {r:?} moved: {after:?}");
    }
    // A patch draws in it, in place: still two lines high.
    round(
        cx,
        w,
        &view,
        &[(
            "toolu_top2",
            json!([{"op":"patch","id":"goal","set":{"text":"Rolled to 40% of sessions, no errors since","progress":{"n":4,"of":5}}}]),
            true,
        )],
    );
    let s2 = strip(cx, w, "goal").expect("still the strip");
    assert_eq!(s2, s, "fixed: the same box");
}

/// The transcript's start reads clear of the strip: at the list's top the
/// first row starts under it (its head room: the strip's height and its
/// rule), so nothing of it is hidden there and its label is in its place,
/// not pinned. Unpinned, the room goes with the strip.
#[gpui_kit::test]
fn the_transcripts_start_reads_clear_of_the_strip(cx: &mut TestAppContext) {
    let (w, view) = blocks_at(cx, 1280.);
    round(cx, w, &view, &[("toolu_top1", goal(), true)]);
    scroll_to(cx, w, &view, 0);
    // Its head room's slide (at the very top) ended.
    wait(cx, w, &view, 300);
    let s = strip(cx, w, "goal");
    assert!(s.is_some(), "the strip drawn");
    let s = s.unwrap();
    let first = first_message(cx, &view);
    let label = drawn(cx, w, format!("label {first}"));
    assert!(label.top() >= s.bottom(), "the first label at {:?}, under the strip to {:?}", label.top(), s.bottom());
    assert!(bounds(cx, w, format!("sticky {first}")).is_none(), "in its place, not pinned");
    let pane = view.read_with(cx, |v, _| v.panes.cur.id.index());
    let list = drawn(cx, w, format!("pane-list {pane}"));
    let room = label.top() - list.top();
    act(cx, w, "goal", "unpin");
    away(cx, w, &view);
    scroll_to(cx, w, &view, 0);
    wait(cx, w, &view, 300);
    let label = drawn(cx, w, format!("label {first}"));
    assert_eq!(room - (label.top() - list.top()), s.size.height, "unpinned: the room gone, {room:?}");
}

/// The cap of 1: a second put on top draws at its call, marked `op
/// skipped`, and the strip keeps the first.
#[gpui_kit::test]
fn the_strip_holds_one_and_a_second_draws_at_its_call(cx: &mut TestAppContext) {
    let (w, view) = blocks_at(cx, 1280.);
    round(cx, w, &view, &[("toolu_top1", goal(), true)]);
    let second = json!([{"op":"put","id":"second","kind":"note","title":"Also","at":"top","body":{"text":"Me too"}}]);
    round(cx, w, &view, &[("toolu_top2", second, true)]);
    assert!(strip(cx, w, "goal").is_some(), "the first keeps it");
    assert!(strip(cx, w, "second").is_none());
    let (ix, _) = in_list(cx, &view, "second").expect("the second at its call");
    scroll_to(cx, w, &view, ix);
    assert!(has(cx, w, format!("block-skipped-says {} op skipped", row("second"))), "marked");
    assert_eq!(view.read_with(cx, |v, _| v.walk_order().iter().filter(|a| **a == At::Block(row("goal"))).count()), 1);
}

/// `p` unpins it, locally: the hover's `unpin` draws it as a transcript
/// block at its anchor's row, the strip gone; the walk's `p` on it there
/// pins it back on top. Neither is a move: the board keeps it on top.
#[gpui_kit::test]
fn p_unpins_the_strip_to_its_anchor_and_back(cx: &mut TestAppContext) {
    let (w, view) = blocks_at(cx, 1280.);
    round(cx, w, &view, &[("toolu_top1", goal(), true)]);
    assert!(strip(cx, w, "goal").is_some());
    let anchor = top_row(cx, &view).expect("its anchor's row");
    act(cx, w, "goal", "unpin");
    away(cx, w, &view);
    assert!(strip(cx, w, "goal").is_none(), "unpinned: no strip");
    let (ix, at) = in_list(cx, &view, "goal").expect("drawn in the transcript");
    assert_eq!(at, anchor, "at its anchor's row");
    assert_eq!(top_row(cx, &view), Some(anchor), "still on top on the board");
    scroll_to(cx, w, &view, ix);
    assert!(has(cx, w, format!("block {}", row("goal"))), "a block, drawn whole");
    // The walk's `p` on it: back on top.
    press(cx, w, "ctrl-g");
    wait(cx, w, &view, 300);
    for _ in 0..40 {
        if view.read_with(cx, |v, _| v.panes.cur.walk.walk.as_ref().is_some_and(|k| k.at == At::Block(row("goal")))) {
            break;
        }
        press(cx, w, "k");
        wait(cx, w, &view, 100);
    }
    wait(cx, w, &view, 300);
    press(cx, w, "p");
    away(cx, w, &view);
    assert!(strip(cx, w, "goal").is_some(), "pinned back");
    assert!(in_list(cx, &view, "goal").is_none());
}

/// It dismisses like any block: `×` takes the strip away and draws its
/// tombstone at its anchor's row; the tombstone's click (`u`) shows it,
/// back on top. And the walk reaches the strip first, where `e` says it is
/// edited in the transcript.
#[gpui_kit::test]
fn x_dismisses_the_strip_to_its_tombstone_and_u_shows_it(cx: &mut TestAppContext) {
    let (w, view) = blocks_at(cx, 1280.);
    round(cx, w, &view, &[("toolu_top1", goal(), true)]);
    let order = view.read_with(cx, |v, _| v.walk_order());
    assert_eq!(order.first(), Some(&At::Block(row("goal"))), "the walk's first: {order:?}");
    act(cx, w, "goal", "×");
    away(cx, w, &view);
    assert!(strip(cx, w, "goal").is_none(), "dismissed: no strip");
    let (ix, at) = in_list(cx, &view, "goal").expect("its tombstone in the transcript");
    assert_eq!(Some(at), top_row(cx, &view), "at its anchor's row");
    scroll_to(cx, w, &view, ix);
    let tomb = format!("block-tomb {} ◇ goal · dismissed · u show", row("goal"));
    let t = drawn(cx, w, tomb).center();
    click(cx, w, t);
    away(cx, w, &view);
    assert!(strip(cx, w, "goal").is_some(), "shown: back on top");
    assert!(in_list(cx, &view, "goal").is_none());
}

/// Narrow, the labels pin inline (F8), on their band: under the strip,
/// never under it; and the walk's reveal clears both.
#[gpui_kit::test]
fn the_inline_labels_pin_under_the_strip(cx: &mut TestAppContext) {
    let (w, view) = blocks_at(cx, 360.);
    round(cx, w, &view, &[("toolu_top1", goal(), true)]);
    let s = strip(cx, w, "goal");
    assert!(s.is_some(), "the strip drawn");
    let s = s.unwrap();
    // Somewhere in the history, a label pinned.
    let n = view.read_with(cx, |v, _| v.panes.cur.disp.len());
    let mut seen = 0;
    for ix in (2..n.saturating_sub(2)).step_by(3) {
        scroll_to(cx, w, &view, ix);
        view.update(cx, |v, cx| {
            v.panes.cur.list.scroll_by(px(40.));
            cx.notify();
        });
        settle(cx, w, 8);
        let ids: Vec<u64> =
            view.read_with(cx, |v, _| v.panes.cur.disp.iter().filter(|d| d.who != crate::turns::Who::None).map(|d| d.id).collect());
        for id in ids {
            if let Some(band) = bounds(cx, w, format!("sticky {id}")) {
                seen += 1;
                assert!(band.top() >= s.bottom(), "label {id} at {:?}, the strip to {:?}", band.top(), s.bottom());
            }
        }
    }
    assert!(seen > 0, "a label pinned");
    let inset = view.read_with(cx, |v, cx| v.sticky_inset(cx));
    let m = view.read_with(cx, |_, cx| crate::theme::metrics(cx));
    assert!(inset >= strip_h(&m) + 1. + m.body_line, "the walk's reveal clears both: {inset}");
}

// ── Shady #119 round 1 ───────────────────────────────────────────────

/// The first message's row id (the transcript's first row with a label).
fn first_message(cx: &mut TestAppContext, view: &Entity<AppView>) -> u64 {
    view.read_with(cx, |v, _| v.panes.cur.disp.iter().find(|d| d.who != crate::turns::Who::None).map(|d| d.id).expect("a message"))
}

/// Row `id`'s list index and its bounds, if laid out.
fn laid_row(cx: &mut TestAppContext, view: &Entity<AppView>, id: u64) -> Option<(usize, gpui_kit::Bounds<gpui_kit::Pixels>)> {
    view.read_with(cx, |v, _| {
        let ix = v.panes.cur.disp.iter().position(|d| d.id == id)?;
        Some((ix, v.panes.cur.list.bounds_for_item(ix)?))
    })
}

/// The list's view, top and bottom (window px).
fn list_view(cx: &mut TestAppContext, view: &Entity<AppView>) -> (f32, f32) {
    view.read_with(cx, |v, _| v.list_view())
}

/// The list placed at `ix`, `off` px into it, the tail not followed.
fn scroll_at(cx: &mut TestAppContext, w: AnyWindowHandle, view: &Entity<AppView>, ix: usize, off: f32) {
    view.update(cx, |v, cx| {
        v.panes.cur.list.pause_following_tail();
        v.panes.cur.list.scroll_to(ListOffset { item_ix: ix, offset_in_item: px(off) });
        cx.notify();
    });
    cx.run_until_parked();
    settle(cx, w, 8);
}

/// The strip's second line says `text` (a note's text, a status's).
fn strip_says(cx: &mut TestAppContext, w: AnyWindowHandle, name: &str, text: &str) -> bool {
    has(cx, w, format!("top-strip-text {} {text}", row(name)))
}

/// The walk's ring, as last painted.
fn painted(cx: &mut TestAppContext, view: &Entity<AppView>) -> Option<Painted> {
    view.read_with(cx, |v, _| v.panes.cur.walk.walk.as_ref().and_then(|w| w.painted.get()))
}

fn walk_at(cx: &mut TestAppContext, view: &Entity<AppView>) -> Option<At> {
    super::walk_tests::at(cx, view)
}

/// `k` until the walk is on `to` (the strip is first in its order).
fn walk_up(cx: &mut TestAppContext, w: AnyWindowHandle, view: &Entity<AppView>, to: At) {
    for _ in 0..24 {
        if walk_at(cx, view) == Some(to) {
            break;
        }
        press(cx, w, "k");
    }
    assert_eq!(walk_at(cx, view), Some(to), "walked to it");
}

/// The walk's past revision `rev` of row `row` ready (its re-fold done).
fn past_ready(cx: &mut TestAppContext, w: AnyWindowHandle, view: &Entity<AppView>, row: u64, rev: u32) {
    for _ in 0..20 {
        if view.read_with(cx, |v, _| v.walk_past(row).and_then(|p| p.ready().map(|s| s.block.rev)) == Some(rev)) {
            return;
        }
        wait(cx, w, view, 300);
    }
    panic!("r{rev} never ready");
}

/// Call `tool`'s transcript row.
fn call_row(cx: &mut TestAppContext, view: &Entity<AppView>, tool: &str) -> u64 {
    view.read_with(cx, |v, _| {
        v.model.lives[v.panes.cur.live].transcript.items().iter().find(|i| i.tool.as_ref().is_some_and(|t| t.tool_id == tool)).map(|i| i.id)
    })
    .unwrap_or_else(|| panic!("{tool}'s row"))
}

/// How many display rows draw block `name`.
fn rows_of(cx: &mut TestAppContext, view: &Entity<AppView>, name: &str) -> usize {
    let id = row(name);
    view.read_with(cx, |v, _| v.panes.cur.disp.iter().filter(|d| d.id == id && matches!(d.kind, Kind::Block { .. })).count())
}

/// The rail's sections of block `name` as laid out: their states.
fn sections_of(cx: &mut TestAppContext, view: &Entity<AppView>, name: &str) -> Vec<crate::agent_rail::State> {
    let id = Ref::parse(name).unwrap();
    view.read_with(cx, |v, _| v.rail_layout().map(|(_, l)| l.sections().filter(|s| s.s.block.id == id).map(|s| s.state.clone()).collect()))
        .unwrap_or_default()
}

/// A top note at r1, `deploy to staging`, then r2, `do not deploy`.
fn two_revisions() -> Vec<Value> {
    let mut h: Vec<Value> =
        call("toolu_g1", json!([{"op":"put","id":"goal","kind":"note","title":"Mission","at":"top","body":{"text":"deploy to staging"}}]))
            .into();
    h.extend(call("toolu_g2", json!([{"op":"patch","id":"goal","set":{"text":"do not deploy"}}])));
    h
}

/// P1: D7's revision walk on the strip draws the revision it is on, in
/// the strip: its text and its label in place of `rN`, never the live
/// text under a past label; `]` the latest again; and `R` restores what
/// the strip showed.
#[gpui_kit::test]
fn the_strip_draws_the_revision_the_walk_is_on_and_r_restores_that(cx: &mut TestAppContext) {
    let (w, view) = settled_with(cx, two_revisions());
    let g = row("goal");
    assert!(strip_says(cx, w, "goal", "do not deploy"), "r2 on top");
    enter(cx, w, &view);
    walk_up(cx, w, &view, At::Block(g));
    press(cx, w, "[");
    past_ready(cx, w, &view, g, 1);
    let label = view.read_with(cx, |v, _| v.walk_past(g).map(|p| p.head())).expect("r1 in view");
    assert!(label.starts_with("r1 of 2"), "{label}");
    assert!(strip_says(cx, w, "goal", "deploy to staging"), "the strip draws r1");
    assert!(!strip_says(cx, w, "goal", "do not deploy"), "never r2's text under r1's label");
    assert!(has(cx, w, format!("top-strip-rev {g} {label}")), "r1's label in place of rN");
    press(cx, w, "]");
    wait(cx, w, &view, 300);
    assert!(strip_says(cx, w, "goal", "do not deploy"), "the latest again");
    press(cx, w, "[");
    past_ready(cx, w, &view, g, 1);
    assert!(strip_says(cx, w, "goal", "deploy to staging"));
    press(cx, w, "shift-r");
    board(cx, w, &view);
    wait(cx, w, &view, 300);
    assert_eq!(sends(cx, &view).len(), 1, "once");
    let out = last(cx, &view);
    assert!(out.text.contains("back to r1") && out.text.contains("deploy to staging"), "what it showed: {}", out.text);
    assert!(strip_says(cx, w, "goal", "do not deploy"), "the walk back on the latest");
}

/// P1: a block the agent moves on top while the walk is on one of its
/// past revisions draws that revision in the strip, not its latest.
#[gpui_kit::test]
fn a_block_moved_on_top_keeps_the_revision_the_walk_is_on(cx: &mut TestAppContext) {
    let mut h: Vec<Value> =
        call("toolu_n1", json!([{"op":"put","id":"n","kind":"note","title":"Root cause","body":{"text":"It is the retry loop"}}])).into();
    h.extend(call("toolu_n2", json!([{"op":"patch","id":"n","set":{"text":"It is the cache"}}])));
    let (w, view) = settled_with(cx, h);
    let n = row("n");
    enter(cx, w, &view);
    walk_up(cx, w, &view, At::Block(n));
    press(cx, w, "[");
    past_ready(cx, w, &view, n, 1);
    lands(cx, w, &view, agent("toolu_n3", json!([{"op":"move","id":"n","at":"top"}])));
    assert!(strip(cx, w, "n").is_some(), "on top now");
    assert!(view.read_with(cx, |v, _| v.walk_past(n).is_some()), "the walk still on r1");
    assert!(strip_says(cx, w, "n", "It is the retry loop"), "the strip draws r1, the revision in view");
    assert!(!strip_says(cx, w, "n", "It is the cache"));
}

/// P2: the walk's keys hand the walk between the strip and its anchor,
/// motion off, nothing else asking for frames: `k` from the first
/// transcript block reaches the strip and paints its ring there (a fresh
/// `p` works); `p` takes it to its anchor's row far off, brought into
/// view with a fresh token, `p` back; `x` to its tombstone far off,
/// revealed and painted, so `u` shows it, back on top.
#[gpui_kit::test]
fn the_walk_follows_the_strip_to_its_anchor_and_back_by_its_keys(cx: &mut TestAppContext) {
    let (w, view) = blocks_at(cx, 1280.);
    motion_level(cx, &view, Level::Off);
    round(cx, w, &view, &[("toolu_top1", goal(), true)]);
    let g = row("goal");
    let anchor = top_row(cx, &view).expect("its anchor's row");
    let in_view = |cx: &mut TestAppContext, view: &Entity<AppView>| {
        let (top, bottom) = list_view(cx, view);
        in_list(cx, view, "goal")
            .and_then(|(ix, _)| view.read_with(cx, |v, _| v.panes.cur.list.bounds_for_item(ix)))
            .is_some_and(|b| f32::from(b.top()) >= top && f32::from(b.bottom()) <= bottom)
    };
    // The list at its top: the anchor far below.
    scroll_to(cx, w, &view, 0);
    press(cx, w, "ctrl-g");
    settle(cx, w, 8);
    walk_up(cx, w, &view, At::Block(g));
    settle(cx, w, 8);
    assert!(has(cx, w, format!("walk-ring {g}")), "its ring on the strip");
    let tag = painted(cx, &view).expect("painted on the strip").tag;
    press(cx, w, "p");
    landed(cx, w, &view);
    assert!(strip(cx, w, "goal").is_none(), "unpinned");
    assert_eq!(in_list(cx, &view, "goal").map(|x| x.1), Some(anchor), "at its anchor's row");
    assert!(in_view(cx, &view), "brought into view");
    assert_eq!(painted(cx, &view), Some(Painted { tag, tomb: None }), "a fresh paint there");
    press(cx, w, "p");
    landed(cx, w, &view);
    assert!(strip(cx, w, "goal").is_some(), "back on top");
    assert_eq!(painted(cx, &view), Some(Painted { tag, tomb: None }));
    scroll_to(cx, w, &view, 0);
    press(cx, w, "x");
    landed(cx, w, &view);
    assert!(strip(cx, w, "goal").is_none(), "dismissed");
    assert!(in_view(cx, &view), "its tombstone brought into view");
    assert!(painted(cx, &view).is_some_and(|p| p.tomb.is_some()), "painted as its tombstone: {:?}", painted(cx, &view));
    press(cx, w, "u");
    landed(cx, w, &view);
    assert!(strip(cx, w, "goal").is_some(), "shown: back on top");
    assert_eq!(walk_at(cx, &view), Some(At::Block(g)), "the walk with it");
    assert!(cx.update_window(w, |_, window, cx| view.read(cx).panes.cur.walk.holds(window)).unwrap(), "the keys still the walk's");
}

/// The history of [`an_agent_move_keeps_an_unpinned_block_where_the_user_put_it`].
fn unpinned_history() -> Vec<Value> {
    let mut h: Vec<Value> =
        call("toolu_a", json!([{"op":"put","id":"goal","kind":"note","title":"Mission","at":"top","body":{"text":"ship it"}}])).into();
    h.extend(call("toolu_o", json!([{"op":"put","id":"other","kind":"note","body":{"text":"other"}}])));
    h
}

/// P2: unpinned (`p`) at its anchor A, the block stays there when the
/// agent moves it on top again, at B, and after a restart; the next `p`
/// takes the agent's placement: the strip, anchored at B.
#[gpui_kit::test]
fn an_agent_move_keeps_an_unpinned_block_where_the_user_put_it(cx: &mut TestAppContext) {
    let (w, view) = settled_with(cx, unpinned_history());
    let g = row("goal");
    let a = call_row(cx, &view, "toolu_a");
    assert_eq!(top_row(cx, &view), Some(a));
    act(cx, w, "goal", "unpin");
    away(cx, w, &view);
    assert_eq!(in_list(cx, &view, "goal").map(|x| x.1), Some(a), "unpinned at A");
    lands(cx, w, &view, agent("toolu_b", json!([{"op":"move","id":"goal","at":"top"}])));
    let b = call_row(cx, &view, "toolu_b");
    assert_eq!(top_row(cx, &view), Some(b), "the agent's anchor now B");
    assert!(strip(cx, w, "goal").is_none(), "still unpinned");
    assert_eq!(in_list(cx, &view, "goal").map(|x| x.1), Some(a), "still at A");
    assert_eq!(rows_of(cx, &view, "goal"), 1, "drawn once");
    restart(cx, w, &view);
    board(cx, w, &view);
    assert_eq!(in_list(cx, &view, "goal").map(|x| x.1), Some(a), "a restart keeps A");
    enter(cx, w, &view);
    walk_up(cx, w, &view, At::Block(g));
    // Its ring's fade begun: a frame of the motion clock.
    wait(cx, w, &view, 200);
    assert!(painted(cx, &view).is_some(), "its ring painted at A");
    press(cx, w, "p");
    landed(cx, w, &view);
    assert!(strip(cx, w, "goal").is_some(), "p again: the agent's placement, on top");
    assert_eq!(top_row(cx, &view), Some(b));
    assert!(in_list(cx, &view, "goal").is_none());
}

/// P2: a block made at C, moved on top at D and unpinned there stays at D
/// when the agent moves it to the rail (not at C, where the rail's rows
/// put it) and then into the transcript at E: drawn once, at D.
#[gpui_kit::test]
fn an_unpinned_block_stays_at_its_anchor_across_the_agents_placements(cx: &mut TestAppContext) {
    let mut h: Vec<Value> = call("toolu_c", json!([{"op":"put","id":"far","kind":"note","title":"Far","body":{"text":"far"}}])).into();
    h.extend(call("toolu_o", json!([{"op":"put","id":"other","kind":"note","body":{"text":"other"}}])));
    h.extend(call("toolu_d", json!([{"op":"move","id":"far","at":"top"}])));
    let (w, view) = settled_with(cx, h);
    let (c, d) = (call_row(cx, &view, "toolu_c"), call_row(cx, &view, "toolu_d"));
    assert_eq!(top_row(cx, &view), Some(d));
    act(cx, w, "far", "unpin");
    away(cx, w, &view);
    assert_eq!(in_list(cx, &view, "far").map(|x| x.1), Some(d), "unpinned at D");
    lands(cx, w, &view, agent("toolu_r", json!([{"op":"move","id":"far","slot":"upper"}])));
    assert_eq!(in_list(cx, &view, "far").map(|x| x.1), Some(d), "the agent's rail: still at D, not C");
    assert_ne!(c, d);
    assert!(sections_of(cx, &view, "far").is_empty(), "not in the rail");
    lands(cx, w, &view, agent("toolu_e", json!([{"op":"move","id":"far","target":"transcript"}])));
    assert_eq!(in_list(cx, &view, "far").map(|x| x.1), Some(d), "the agent's transcript at E: still at D");
    assert_eq!(rows_of(cx, &view, "far"), 1, "drawn once");
}

/// P2: a block the user pinned to the rail keeps its section, whole, when
/// the agent moves it on top: no strip, one section, and at its anchor a
/// stub that says where it is; `m` and a restart keep it; the op log's
/// line walks to the section; `p` on it takes the agent's placement: the
/// strip.
#[gpui_kit::test]
fn a_rail_pin_keeps_its_section_when_the_agent_moves_it_on_top(cx: &mut TestAppContext) {
    let (w, view) = settled_with(
        cx,
        call("toolu_n", json!([{"op":"put","id":"n","kind":"note","title":"Root cause","body":{"text":"It is the retry loop"}}])).into(),
    );
    let n = row("n");
    enter(cx, w, &view);
    walk_up(cx, w, &view, At::Block(n));
    press(cx, w, "p");
    landed(cx, w, &view);
    assert_eq!(sections_of(cx, &view, "n").len(), 1, "pinned to the rail");
    press(cx, w, "escape");
    lands(cx, w, &view, agent("toolu_t", json!([{"op":"move","id":"n","at":"top"}])));
    let t = call_row(cx, &view, "toolu_t");
    assert_eq!(top_row(cx, &view), Some(t));
    assert!(strip(cx, w, "n").is_none(), "the user's pin outranks the agent's top");
    assert_eq!(sections_of(cx, &view, "n"), [crate::agent_rail::State::Open], "one section, whole");
    assert_eq!(in_list(cx, &view, "n").map(|x| x.1), Some(t), "its stub at the agent's anchor");
    let stub = format!("block-stub {n} ◇ n · {} · {}", crate::rail_wishes::IN_THE_RAIL, crate::rail_wishes::AGENT_MOVED);
    let (ix, _) = in_list(cx, &view, "n").unwrap();
    scroll_to(cx, w, &view, ix);
    assert!(has(cx, w, stub.clone()), "a stub that says where it is");
    restart(cx, w, &view);
    board(cx, w, &view);
    assert_eq!(sections_of(cx, &view, "n"), [crate::agent_rail::State::Open], "a restart keeps it");
    assert!(strip(cx, w, "n").is_none());
    // The op log's line: the section.
    let k = oplog_line(cx, &view, "n");
    press(cx, w, "ctrl-o");
    oplog_click(cx, w, &view, k);
    assert_eq!(walk_at(cx, &view), Some(At::Rail(n)), "the log walks to its section");
    settle(cx, w, 8);
    press(cx, w, "p");
    landed(cx, w, &view);
    assert!(strip(cx, w, "n").is_some(), "p: the agent's placement, on top");
    assert!(sections_of(cx, &view, "n").is_empty());
}

/// Block `name`'s newest op log line: its index.
fn oplog_line(cx: &mut TestAppContext, view: &Entity<AppView>, name: &str) -> usize {
    view.read_with(cx, |v, _| v.oplog_lines().iter().position(|l| l.id == name)).unwrap_or_else(|| panic!("{name}'s line"))
}

/// Op log line `k` clicked (the log open).
fn oplog_click(cx: &mut TestAppContext, w: AnyWindowHandle, view: &Entity<AppView>, k: usize) {
    let text = view.read_with(cx, |v, _| crate::oplog::text(&v.oplog_lines()[k]));
    let at = drawn(cx, w, format!("oplog-line {k} {text}")).center();
    click(cx, w, at);
    wait(cx, w, view, 300);
}

/// P2: the op log's lines of the block on top are live, and walk to it
/// where it draws: the strip, its anchor's row unpinned, its tombstone
/// dismissed; removed, they are not live.
#[gpui_kit::test]
fn the_op_log_walks_to_the_top_block_where_it_draws(cx: &mut TestAppContext) {
    let (w, view) = blocks_at(cx, 1280.);
    round(cx, w, &view, &[("toolu_top1", goal(), true)]);
    let g = row("goal");
    let live = |cx: &mut TestAppContext, view: &Entity<AppView>| {
        let k = oplog_line(cx, view, "goal");
        view.read_with(cx, |v, _| v.oplog_lines()[k].jump.is_some())
    };
    assert!(live(cx, &view), "the strip's block is live");
    let k = oplog_line(cx, &view, "goal");
    press(cx, w, "ctrl-o");
    oplog_click(cx, w, &view, k);
    assert_eq!(walk_at(cx, &view), Some(At::Block(g)), "to the strip");
    settle(cx, w, 8);
    assert!(has(cx, w, format!("walk-ring {g}")), "its ring on the strip");
    press(cx, w, "p");
    landed(cx, w, &view);
    press(cx, w, "escape");
    assert!(strip(cx, w, "goal").is_none());
    assert!(live(cx, &view), "unpinned: live");
    scroll_to(cx, w, &view, 0);
    press(cx, w, "ctrl-o");
    oplog_click(cx, w, &view, k);
    assert_eq!(walk_at(cx, &view), Some(At::Block(g)), "to its anchor's row");
    assert!(in_list(cx, &view, "goal").is_some_and(|(ix, _)| view.read_with(cx, |v, _| v.panes.cur.list.bounds_for_item(ix)).is_some()));
    press(cx, w, "p");
    landed(cx, w, &view);
    press(cx, w, "x");
    landed(cx, w, &view);
    press(cx, w, "escape");
    assert!(live(cx, &view), "dismissed: live, its tombstone");
    scroll_to(cx, w, &view, 0);
    press(cx, w, "ctrl-o");
    oplog_click(cx, w, &view, k);
    assert_eq!(walk_at(cx, &view), Some(At::Block(g)), "to its tombstone");
    press(cx, w, "escape");
    round(cx, w, &view, &[("toolu_top9", json!([{"op":"remove","id":"goal"}]), true)]);
    assert!(!live(cx, &view), "removed: not live");
}

/// The head room is the list's, not a row's: with the view scrolled, into
/// the first row or past it, the strip coming and going moves no row on
/// screen, and the first row keeps its height.
#[gpui_kit::test]
fn the_strip_comes_and_goes_without_moving_a_row_while_scrolled(cx: &mut TestAppContext) {
    let (w, view) = blocks_at(cx, 1280.);
    let first = first_message(cx, &view);
    let mut n = 0;
    for (k, off) in [(0usize, 12.), (0, 40.), (4, 0.), (4, 30.)] {
        let ix = view.read_with(cx, |v, _| v.panes.cur.disp.iter().position(|d| d.id == first)).unwrap() + k;
        scroll_at(cx, w, &view, ix, off);
        let before = row_tops(cx, &view);
        let h0 = laid_row(cx, &view, first).map(|(_, b)| b.size.height);
        assert!(before.len() > 4, "rows on screen: {before:?}");
        n += 1;
        round(cx, w, &view, &[(&*format!("toolu_in{n}"), goal(), true)]);
        assert!(strip(cx, w, "goal").is_some(), "the strip drawn");
        let after = row_tops(cx, &view);
        for (id, y) in &before {
            assert_eq!(after.get(id), Some(y), "row {id:?} at ({k}, {off}): the strip came");
        }
        assert_eq!(laid_row(cx, &view, first).map(|(_, b)| b.size.height), h0, "the first row's own height");
        round(cx, w, &view, &[(&*format!("toolu_out{n}"), json!([{"op":"remove","id":"goal"}]), true)]);
        assert!(strip(cx, w, "goal").is_none());
        let gone = row_tops(cx, &view);
        for (id, y) in &before {
            assert_eq!(gone.get(id), Some(y), "row {id:?} at ({k}, {off}): the strip went");
        }
    }
}

/// The first message's label below the list's top, as drawn.
fn first_at(cx: &mut TestAppContext, w: AnyWindowHandle, view: &Entity<AppView>, first: u64) -> f32 {
    let (top, _) = list_view(cx, view);
    f32::from(drawn(cx, w, format!("label {first}")).top()) - top
}

/// At the very top the transcript slides clear of the strip as it comes,
/// on the app's easing over ~150 ms, never one frame's jump, monotonic,
/// ending its height and rule below; and back as it goes. Then the window
/// asks for no frame. Reduced and Off: at once.
#[gpui_kit::test]
fn at_the_very_top_the_transcript_slides_clear_of_the_strip(cx: &mut TestAppContext) {
    let (w, view) = blocks_at(cx, 1280.);
    motion_level(cx, &view, Level::Full);
    let first = first_message(cx, &view);
    scroll_at(cx, w, &view, 0, 0.);
    let y0 = first_at(cx, w, &view, first);
    let inset = view.read_with(cx, |_, cx| strip_h(&crate::theme::metrics(cx)) + 1.);
    let slide = |cx: &mut TestAppContext, view: &Entity<AppView>| {
        let mut ys = Vec::new();
        for _ in 0..80 {
            fluid_frame(cx, w, view);
            ys.push(first_at(cx, w, view, first) - y0);
            if !view.read_with(cx, |v, _| v.fx.pending().0) {
                break;
            }
        }
        ys
    };
    round(cx, w, &view, &[("toolu_s1", goal(), true)]);
    assert!(strip(cx, w, "goal").is_some());
    let ys = slide(cx, &view);
    assert!(ys.len() >= 8 && ys.len() <= 40, "over ~150 ms of 144 Hz frames: {ys:?}");
    assert!(ys[0] < inset, "never one frame's jump: {ys:?}");
    assert!(ys.windows(2).all(|p| p[0] <= p[1]), "monotonic: {ys:?}");
    assert_eq!(*ys.last().unwrap(), inset, "its height and rule below: {ys:?}");
    assert!(!view.read_with(cx, |v, _| v.fx.pending().0), "settled: no frame asked for");
    round(cx, w, &view, &[("toolu_s2", json!([{"op":"remove","id":"goal"}]), true)]);
    let ys = slide(cx, &view);
    assert!(ys.len() >= 8 && ys[0] > 0., "back over frames: {ys:?}");
    assert!(ys.windows(2).all(|p| p[0] >= p[1]), "monotonic: {ys:?}");
    assert_eq!(*ys.last().unwrap(), 0., "{ys:?}");
    for (k, level) in [Level::Reduced, Level::Off].into_iter().enumerate() {
        motion_level(cx, &view, level);
        round(cx, w, &view, &[(&*format!("toolu_r{k}"), goal(), true)]);
        assert_eq!(first_at(cx, w, &view, first) - y0, inset, "{level:?}: at once");
        round(cx, w, &view, &[(&*format!("toolu_q{k}"), json!([{"op":"remove","id":"goal"}]), true)]);
        assert_eq!(first_at(cx, w, &view, first) - y0, 0., "{level:?}: at once");
    }
}

// ── Shady #119 round 2 ───────────────────────────────────────────────

/// Block `name`'s row on screen, whole, in the list's view.
fn in_view(cx: &mut TestAppContext, view: &Entity<AppView>, name: &str) -> bool {
    let (top, bottom) = list_view(cx, view);
    in_list(cx, view, name)
        .and_then(|(ix, _)| view.read_with(cx, |v, _| v.panes.cur.list.bounds_for_item(ix)))
        .is_some_and(|b| f32::from(b.top()) >= top && f32::from(b.bottom()) <= bottom)
}

/// The walk's keys are the walk's.
fn holds(cx: &mut TestAppContext, w: AnyWindowHandle, view: &Entity<AppView>) -> bool {
    cx.update_window(w, |_, window, cx| view.read(cx).panes.cur.walk.holds(window)).expect("the window")
}

/// Block `name`'s rail sections' slots, as laid out.
fn slots_of(cx: &mut TestAppContext, view: &Entity<AppView>, name: &str) -> Vec<cards_spec::block::Slot> {
    let id = Ref::parse(name).unwrap();
    view.read_with(cx, |v, _| v.rail_layout().map(|(_, l)| l.sections().filter(|s| s.s.block.id == id).map(|s| s.slot).collect()))
        .unwrap_or_default()
}

/// The op log's newest line of block `name`, clicked (the log opened).
fn log_to(cx: &mut TestAppContext, w: AnyWindowHandle, view: &Entity<AppView>, name: &str) {
    let k = oplog_line(cx, view, name);
    press(cx, w, "ctrl-o");
    oplog_click(cx, w, view, k);
}

/// R2.1: `p` on a section the user pinned to the rail, of the block the
/// agent has since put on top, releases it to the strip, and the walk goes
/// with it: on the strip, its ring painted there, the keys the walk's,
/// motion off and nothing else asking for frames. A fresh `p` then takes
/// it to its anchor's row, in view; `x` and `u` act on it too.
fn a_rail_release_hands_the_walk_to_the_strip(cx: &mut TestAppContext, end: bool) {
    use cards_spec::block::Slot;
    let (w, view) = settled_with(
        cx,
        call("toolu_n", json!([{"op":"put","id":"n","kind":"note","title":"Root cause","body":{"text":"It is the retry loop"}}])).into(),
    );
    motion_level(cx, &view, Level::Off);
    let n = row("n");
    enter(cx, w, &view);
    walk_up(cx, w, &view, At::Block(n));
    press(cx, w, "p");
    landed(cx, w, &view);
    assert_eq!(slots_of(cx, &view, "n"), [Slot::Upper], "pinned to the rail");
    press(cx, w, "escape");
    if end {
        log_to(cx, w, &view, "n");
        assert_eq!(walk_at(cx, &view), Some(At::Rail(n)));
        settle(cx, w, 8);
        press(cx, w, "m");
        landed(cx, w, &view);
        assert_eq!(slots_of(cx, &view, "n"), [Slot::End], "m: to the end slot");
        press(cx, w, "escape");
    }
    lands(cx, w, &view, agent("toolu_t", json!([{"op":"move","id":"n","at":"top"}])));
    assert!(strip(cx, w, "n").is_none(), "the user's pin outranks the agent's top");
    log_to(cx, w, &view, "n");
    assert_eq!(walk_at(cx, &view), Some(At::Rail(n)), "on its section");
    settle(cx, w, 8);
    let tag = painted(cx, &view).expect("its ring painted on its section").tag;
    press(cx, w, "p");
    landed(cx, w, &view);
    assert!(strip(cx, w, "n").is_some(), "released: the agent's placement, on top");
    assert!(sections_of(cx, &view, "n").is_empty(), "out of the rail");
    assert_eq!(walk_at(cx, &view), Some(At::Block(n)), "the walk handed to the strip");
    assert!(has(cx, w, format!("walk-ring {n}")), "its ring drawn on the strip");
    assert_eq!(painted(cx, &view), Some(Painted { tag, tomb: None }), "and painted there");
    assert!(holds(cx, w, &view), "the keys still the walk's");
    press(cx, w, "p");
    landed(cx, w, &view);
    assert!(strip(cx, w, "n").is_none(), "a fresh p: unpinned");
    assert!(in_view(cx, &view, "n"), "its anchor's row brought into view");
    assert_eq!(painted(cx, &view), Some(Painted { tag, tomb: None }), "painted there");
    press(cx, w, "p");
    landed(cx, w, &view);
    assert!(strip(cx, w, "n").is_some(), "back on top");
    press(cx, w, "x");
    landed(cx, w, &view);
    assert!(strip(cx, w, "n").is_none(), "dismissed");
    assert!(in_view(cx, &view, "n"), "its tombstone brought into view");
    assert!(painted(cx, &view).is_some_and(|p| p.tomb.is_some()), "painted as its tombstone");
    press(cx, w, "u");
    landed(cx, w, &view);
    assert!(strip(cx, w, "n").is_some(), "u: back on top");
    assert_eq!(walk_at(cx, &view), Some(At::Block(n)), "the walk with it");
    assert!(holds(cx, w, &view));
}

#[gpui_kit::test]
fn releasing_an_upper_rail_pin_hands_the_walk_to_the_strip(cx: &mut TestAppContext) {
    a_rail_release_hands_the_walk_to_the_strip(cx, false);
}

#[gpui_kit::test]
fn releasing_an_end_rail_pin_hands_the_walk_to_the_strip(cx: &mut TestAppContext) {
    a_rail_release_hands_the_walk_to_the_strip(cx, true);
}

/// Block `n` put as `first` in the transcript, replaced by a note, the
/// note then moved on top.
fn replaced_on_top(first: Value) -> Vec<Value> {
    let mut h: Vec<Value> = call("toolu_p", json!([first])).into();
    h.extend(call("toolu_r", json!([{"op":"replace","id":"n","kind":"note","title":"Root cause","body":{"text":"It is the cache"}}])));
    h.extend(call("toolu_t", json!([{"op":"move","id":"n","at":"top"}])));
    h
}

/// `[` on the strip of [`replaced_on_top`]'s note: its earlier
/// incarnation's revision, `loading r1…` until the scratch has it (never
/// the live note), then drawn as its kind, its label and its one-line
/// summary, with `open`. The label.
fn back_to_the_earlier(cx: &mut TestAppContext, w: AnyWindowHandle, view: &Entity<AppView>, kind: &str, summary: &str) -> String {
    let n = row("n");
    assert!(strip_says(cx, w, "n", "It is the cache"), "the note on top");
    enter(cx, w, view);
    walk_up(cx, w, view, At::Block(n));
    wait(cx, w, view, 200);
    // `[`, the frame drawn as the key's update flushes: the scratch hasn't
    // folded it yet.
    let ks = super::keys_tests::keystroke(cx, "[");
    cx.update_window(w, |_, window, cx| window.dispatch_keystroke(ks, cx)).expect("the window");
    assert!(has(cx, w, format!("top-strip-past-wait {n} loading r1…")), "loading");
    assert!(!strip_says(cx, w, "n", "It is the cache"), "nothing of the live note while loading");
    super::keys_tests::up(cx, w, "[");
    crate::app::next_press();
    past_ready(cx, w, view, n, 1);
    let label = view.read_with(cx, |v, _| v.walk_past(n).map(|p| p.head())).expect("the earlier revision in view");
    assert!(label.starts_with("— replaced — r1"), "{label}");
    assert!(has(cx, w, format!("top-strip-rev {n} {kind} · {label}")), "its kind and its label");
    assert!(has(cx, w, format!("top-strip-summary {n} {summary}")), "its one-line summary");
    assert!(!strip_says(cx, w, "n", "It is the cache"), "never the live note");
    assert!(has(cx, w, format!("top-strip-open {n}")), "open offered");
    label
}

/// R2.2: an earlier plan of the note on top draws in the strip as its
/// kind and summary; `o` opens it in full at its anchor's row (the walk
/// with it, in view); `R` restores nothing of another incarnation; `]`
/// and Esc bring the note back on top, the walk on it.
#[gpui_kit::test]
fn an_earlier_plan_draws_on_the_strip_as_its_kind_and_summary_and_opens_in_place(cx: &mut TestAppContext) {
    let plan = json!({"op":"put","id":"n","kind":"plan","title":"Steps","body":{"steps":[
        {"id":"a","label":"Find it","state":"done"},{"id":"b","label":"Fix it","state":"doing"},{"id":"c","label":"Ship it","state":"todo"}]}});
    let (w, view) = settled_with(cx, replaced_on_top(plan));
    let n = row("n");
    let label = back_to_the_earlier(cx, w, &view, "plan", "1/3 done");
    press(cx, w, "o");
    landed(cx, w, &view);
    assert!(strip(cx, w, "n").is_none(), "open: off the strip");
    assert!(in_view(cx, &view, "n"), "at its anchor's row, in view");
    assert!(has(cx, w, format!("block-steps {n}")), "the plan in full");
    assert!(has(cx, w, format!("block-rev {n} {label}")), "its revision's label");
    assert_eq!(walk_at(cx, &view), Some(At::Block(n)));
    assert!(has(cx, w, format!("walk-ring {n}")) && painted(cx, &view).is_some(), "its ring there");
    press(cx, w, "shift-r");
    wait(cx, w, &view, 300);
    assert!(sends(cx, &view).is_empty(), "R: another incarnation, nothing sent");
    press(cx, w, "]");
    landed(cx, w, &view);
    assert!(view.read_with(cx, |v, _| v.walk_past(n).is_none()), "]: the latest");
    assert!(strip_says(cx, w, "n", "It is the cache"), "the note back on top");
    assert_eq!(walk_at(cx, &view), Some(At::Block(n)));
    assert!(has(cx, w, format!("walk-ring {n}")) && painted(cx, &view).is_some(), "the walk with it, painted");
    press(cx, w, "[");
    past_ready(cx, w, &view, n, 1);
    press(cx, w, "o");
    landed(cx, w, &view);
    assert!(strip(cx, w, "n").is_none() && has(cx, w, format!("block-steps {n}")), "open again");
    press(cx, w, "escape");
    landed(cx, w, &view);
    assert!(strip_says(cx, w, "n", "It is the cache"), "esc: the note back on top");
    assert!(has(cx, w, format!("walk-ring {n}")) && holds(cx, w, &view), "the walk on it");
}

/// R2.2, another kind: an earlier file draws as its kind and its path;
/// its `open` clicked draws it whole at its row.
#[gpui_kit::test]
fn an_earlier_file_draws_on_the_strip_as_its_kind_and_path(cx: &mut TestAppContext) {
    let file = json!({"op":"put","id":"n","kind":"file","title":"The lock","body":{"path":"crates/relay/src/lock.rs","line":42,"state":"editing"}});
    let (w, view) = settled_with(cx, replaced_on_top(file));
    let n = row("n");
    let label = back_to_the_earlier(cx, w, &view, "file", "crates/relay/src/lock.rs:42");
    // Its `open`, clicked.
    let at = drawn(cx, w, format!("top-strip-open {n}")).center();
    click(cx, w, at);
    landed(cx, w, &view);
    assert!(strip(cx, w, "n").is_none() && in_view(cx, &view, "n"), "open at its row");
    assert!(has(cx, w, format!("block-rev {n} {label}")), "its revision there");
    press(cx, w, "escape");
    landed(cx, w, &view);
    assert!(strip_says(cx, w, "n", "It is the cache"), "esc: the note back on top");
}

/// The transcript's rows on screen (not the head room's): by identity,
/// their tops below the list's top and their heights.
fn on_screen(cx: &mut TestAppContext, view: &Entity<AppView>) -> Vec<((u64, bool), f32, f32)> {
    view.read_with(cx, |v, _| {
        let p = &v.panes.cur;
        let vb = p.list.viewport_bounds();
        p.disp
            .iter()
            .enumerate()
            .filter(|(_, d)| d.kind != Kind::Head)
            .filter_map(|(ix, d)| {
                let b = p.list.bounds_for_item(ix)?;
                (b.bottom() > vb.top() && b.top() < vb.bottom())
                    .then(|| ((d.id, matches!(d.kind, Kind::Summary { .. })), f32::from(b.top() - vb.top()), f32::from(b.size.height)))
            })
            .collect()
    })
}

/// How far the rows on screen `now` moved from `then`: one move, all of
/// them (rigid), no row's height changed.
fn moved_by(then: &[((u64, bool), f32, f32)], now: &[((u64, bool), f32, f32)], what: &str) -> f32 {
    let mut by: Option<f32> = None;
    for (id, y, h) in now {
        if let Some((_, y0, h0)) = then.iter().find(|r| r.0 == *id) {
            assert!((h - h0).abs() < 0.01, "{what}: row {id:?}'s height, {h0} then {h}");
            let d = y - y0;
            if let Some(b) = by {
                assert!((d - b).abs() < 0.01, "{what}: rows moved apart, {b} and {d}");
            }
            by = Some(d);
        }
    }
    by.unwrap_or_else(|| panic!("{what}: no row on screen then and now"))
}

/// The view's top, px into the list.
fn view_top(cx: &mut TestAppContext, view: &Entity<AppView>) -> f32 {
    view.read_with(cx, |v, _| -f32::from(v.panes.cur.list.scroll_px_offset_for_scrollbar().y))
}

/// The rows' moves from `then`, frame by frame, as the strip's change
/// plays out (the one drawn already first; 144 Hz frames, while asked).
fn moves(cx: &mut TestAppContext, w: AnyWindowHandle, view: &Entity<AppView>, then: &[((u64, bool), f32, f32)], what: &str) -> Vec<f32> {
    let mut ds = vec![moved_by(then, &on_screen(cx, view), what)];
    for _ in 0..80 {
        if !view.read_with(cx, |v, _| v.fx.pending().0) {
            break;
        }
        fluid_frame(cx, w, view);
        ds.push(moved_by(then, &on_screen(cx, view), what));
    }
    ds
}

/// Why the rows' moves `ds` aren't a slide from `from` toward `to` so far,
/// if they aren't (R2.3's ruling; Shady #119 R3.3): `from` is their move
/// before the change, so its first frame is a step too. Each step goes
/// toward `to` and never past it, and none is over half of what was left
/// before it or a device pixel (`dpx`), whichever is more.
fn slide_fault(from: f32, ds: &[f32], to: f32, dpx: f32) -> Option<String> {
    let mut at = from;
    for (k, &d) in ds.iter().enumerate() {
        let (left, step) = (to - at, d - at);
        if step * left < -1e-3 {
            return Some(format!("frame {k}: {at} to {d}, away from {to}"));
        }
        if (d - to) * (from - to) < -1e-3 {
            return Some(format!("frame {k}: {d}, past {to}"));
        }
        if step.abs() > (left.abs() / 2.).max(dpx) + 1e-3 {
            return Some(format!("frame {k}: a jump of {} px with {} px left", step.abs(), left.abs()));
        }
        at = d;
    }
    None
}

/// [`slide_fault`], or the slide ended short of `to`.
fn not_slid(from: f32, ds: &[f32], to: f32, dpx: f32) -> Option<String> {
    let end = ds.last().copied().unwrap_or(from);
    slide_fault(from, ds, to, dpx).or_else(|| ((end - to).abs() > 0.01).then(|| format!("ends at {end}, not {to}")))
}

/// R3.3: the ruler itself. It takes the app's own easing at 144 Hz, at
/// 1x, 2x and 3x, and a last step under a device pixel; it refuses Shady's
/// two trajectories (a 10 px snap with 10 px left; almost all of it before
/// the first frame), a last step over the device pixel, a step back and
/// one past the end.
#[test]
fn the_slide_ruler_takes_an_ease_and_refuses_a_snap() {
    use gpui_kit::base::motion::Easing;
    let eased = |d: f32| -> Vec<f32> {
        let ease: Easing = crate::motion::ease::OUT;
        (1..=22).map(|k| -d * ease.sample((k as f32 / 144. / 0.150).min(1.))).collect()
    };
    for dpx in [1., 0.5, 1. / 3.] {
        for d in [41., 51.75, 52.5, 0.75, 0.5] {
            assert_eq!(not_slid(0., &eased(d), -d, dpx), None, "the app's ease, {d} px at {dpx}");
        }
        assert_eq!(not_slid(0., &[-0.25], -0.25, dpx), None, "under a device pixel: at once");
    }
    let snap = [-5., -10., -15., -20., -25., -30., -31., -41.];
    assert!(not_slid(0., &snap, -41., 0.5).is_some_and(|w| w.starts_with("frame 7")), "a 10 px snap with 10 left");
    let late: Vec<f32> = (0..22).map(|k| -40.9 - 0.1 * k as f32 / 21.).collect();
    assert!(not_slid(0., &late, -41., 0.5).is_some_and(|w| w.starts_with("frame 0")), "almost all of it before the first frame");
    let mut tail = eased(41.);
    let k = tail.iter().position(|d| *d < -40.).expect("its tail");
    tail.truncate(k);
    tail.push(-41.);
    assert!(not_slid(0., &tail, -41., 0.5).is_some(), "a last step over a device pixel: {tail:?}");
    assert!(not_slid(0., &[-0.9], -0.9, 0.5).is_some(), "at once, over a device pixel");
    assert_eq!(not_slid(0., &[-0.9], -0.9, 1.), None, "at once, under one at 1x");
    assert!(not_slid(0., &[-10., -8., -41.], -41., 0.5).is_some_and(|w| w.contains("away")), "a step back");
    let mut over = eased(41.);
    over.insert(over.len() - 1, -41.3);
    assert!(not_slid(0., &over, -41., 0.5).is_some_and(|w| w.contains("past")), "past the end, under a device pixel: {over:?}");
    assert!(not_slid(0., &[-10., -20.], -41., 0.5).is_some_and(|w| w.starts_with("ends")), "short of the end");
    assert_eq!(slide_fault(0., &[-10., -20.], -41., 0.5), None, "so far, a slide");
}

/// The window's scale, set; one device pixel, in px.
fn scale_at(cx: &mut TestAppContext, w: AnyWindowHandle, scale: f32) -> f32 {
    gpui_kit::VisualTestContext::from_window(w, cx).simulate_scale_factor_change(scale);
    cx.run_until_parked();
    settle(cx, w, 8);
    1. / cx.update_window(w, |_, window, _| window.scale_factor()).expect("the window")
}

/// The strip put on top at the very top, its slide ended, and the view's
/// top then `off` px into the list.
fn on_top_then_at(cx: &mut TestAppContext, w: AnyWindowHandle, view: &Entity<AppView>, tool: &str, inset: f32, off: f32) {
    scroll_at(cx, w, view, 0, 0.);
    round(cx, w, view, &[(tool, goal(), true)]);
    wait(cx, w, view, 400);
    let head = view.read_with(cx, |v, _| (crate::turns::head_rows(&v.panes.cur.disp), v.panes.cur.inset.h));
    assert_eq!(head, (1, inset), "its head room, whole");
    if off < inset {
        scroll_at(cx, w, view, 0, off);
    } else {
        scroll_at(cx, w, view, 1, off - inset);
    }
    assert!((view_top(cx, view) - off).abs() < 0.01, "the view's top {off} px in: {}", view_top(cx, view));
}

/// R2.3, the head-room ruling extended: the strip going while the view's
/// top is anywhere inside its head room counts as the very top: the rows
/// slide up to the list's top over ~150 ms at Full (never one frame's
/// jump: [`not_slid`], from the frame before; rigid, no height changing),
/// at once in Reduced and Off. A remainder of a device pixel or less has
/// no slide to draw. At its bottom edge or below it, no row on screen
/// moves, at any level: frame by frame. At 2x, every level; at 1x and 3x
/// (R3.3: a device pixel isn't half a px there), Full.
#[gpui_kit::test]
fn the_strip_going_inside_its_head_room_slides_and_below_it_moves_nothing(cx: &mut TestAppContext) {
    let (w, view) = blocks_at(cx, 1280.);
    let inset = view.read_with(cx, |_, cx| strip_h(&crate::theme::metrics(cx)) + 1.);
    let mut n = 0;
    let runs = [(2., Level::Full), (2., Level::Reduced), (2., Level::Off), (1., Level::Full), (3., Level::Full)];
    for (scale, level) in runs {
        let dpx = scale_at(cx, w, scale);
        motion_level(cx, &view, level);
        for off in [12., inset - 1., inset - 0.25, inset - 1.5 * dpx, inset, inset + 12.] {
            n += 1;
            let what = format!("{scale}x, {level:?}, {off} px in");
            on_top_then_at(cx, w, &view, &format!("toolu_h{n}"), inset, off);
            let before = on_screen(cx, &view);
            assert!(before.len() > 4, "{what}: rows on screen");
            round(cx, w, &view, &[(&*format!("toolu_g{n}"), json!([{"op":"remove","id":"goal"}]), true)]);
            assert!(strip(cx, w, "goal").is_none(), "{what}: gone");
            let ds = moves(cx, w, &view, &before, &what);
            if off < inset {
                let to = -(inset - off);
                assert!((ds.last().unwrap() - to).abs() < 0.01, "{what}: up to the list's top: {ds:?}");
                assert!(view_top(cx, &view).abs() < 0.01, "{what}: the view at the very top");
                if level == Level::Full {
                    if let Some(why) = not_slid(0., &ds, to, dpx) {
                        panic!("{what}: not a slide: {why}: {ds:?}");
                    }
                    if -to > dpx {
                        assert!(ds.len() >= 8 && ds.len() <= 40, "{what}: over ~150 ms of frames: {ds:?}");
                    }
                } else {
                    assert!(ds.iter().all(|d| (d - to).abs() < 0.01), "{what}: at once: {ds:?}");
                }
            } else {
                assert!(ds.iter().all(|d| d.abs() < 0.01), "{what}: no row moved: {ds:?}");
            }
            assert_eq!(view.read_with(cx, |v, _| crate::turns::head_rows(&v.panes.cur.disp)), 0, "{what}: its head room gone");
        }
    }
}

/// R2.3: the strip back mid-slide (Full, from 12 px inside its head room)
/// takes the rows back down from where they are, never a jump, to its
/// head room whole at the very top; and the user scrolling away mid-slide
/// leaves the rest of it out of view: no row on screen moves after.
#[gpui_kit::test]
fn a_slide_reverses_from_where_it_is_and_a_scroll_away_leaves_it(cx: &mut TestAppContext) {
    let (w, view) = blocks_at(cx, 1280.);
    motion_level(cx, &view, Level::Full);
    let inset = view.read_with(cx, |_, cx| strip_h(&crate::theme::metrics(cx)) + 1.);
    on_top_then_at(cx, w, &view, "toolu_v1", inset, 12.);
    let before = on_screen(cx, &view);
    round(cx, w, &view, &[("toolu_v2", json!([{"op":"remove","id":"goal"}]), true)]);
    let dpx = 1. / cx.update_window(w, |_, window, _| window.scale_factor()).expect("the window");
    let mut going = vec![moved_by(&before, &on_screen(cx, &view), "going")];
    for _ in 0..5 {
        fluid_frame(cx, w, &view);
        going.push(moved_by(&before, &on_screen(cx, &view), "going"));
    }
    let mid = *going.last().unwrap();
    assert!(mid < 0. && mid > -(inset - 12.), "mid-slide: {mid}");
    if let Some(why) = slide_fault(0., &going, -(inset - 12.), dpx) {
        panic!("going: not a slide: {why}: {going:?}");
    }
    round(cx, w, &view, &[("toolu_v3", goal(), true)]);
    let ds = moves(cx, w, &view, &before, "back");
    // Its head room whole at the very top: the rows 12 px under where
    // they were, from where the slide was.
    if let Some(why) = not_slid(mid, &ds, 12., dpx) {
        panic!("back, from {mid}: not a slide: {why}: {ds:?}");
    }
    assert!(ds.len() >= 8, "back: over ~150 ms of frames: {ds:?}");
    // At the very top, the strip going, the user scrolls away mid-slide.
    round(cx, w, &view, &[("toolu_v4", json!([{"op":"remove","id":"goal"}]), true)]);
    wait(cx, w, &view, 400);
    scroll_at(cx, w, &view, 0, 0.);
    round(cx, w, &view, &[("toolu_v5", goal(), true)]);
    for _ in 0..4 {
        fluid_frame(cx, w, &view);
    }
    view.update(cx, |v, cx| {
        v.panes.cur.list.scroll_by(px(300.));
        cx.notify();
    });
    settle(cx, w, 2);
    let away = on_screen(cx, &view);
    assert!(view_top(cx, &view) > inset + 100., "scrolled away: {}", view_top(cx, &view));
    let ds = moves(cx, w, &view, &away, "scrolled away");
    assert!(ds.iter().all(|d| d.abs() < 0.01), "no row on screen moved: {ds:?}");
}

/// R2.4: at rest with the strip up, no app frame. Once its finite effects
/// end (the motion's pending bit off, as before), a second of idle 144 Hz
/// frames (eight of the glyph's beats) draws no app frame and queues none
/// ([`super::cards_d_tests::idle_frame`], which sees a timer's draw:
/// `an_idle_frame_sees_a_timer_s_draw`); the beat layer's paints are its
/// own, counted apart. The beats it painted.
fn no_app_frame(cx: &mut TestAppContext, w: AnyWindowHandle, view: &Entity<AppView>, what: &str) -> u64 {
    wait(cx, w, view, crate::motion::GLOW.as_millis() as u64 + 200);
    wait(cx, w, view, 600);
    assert!(!view.read_with(cx, |v, _| v.fx.pending().0), "{what}: a display frame asked for");
    let (f0, l0) = view.read_with(cx, |v, _| (v.fx.frames(), v.fx.layer_paints.get()));
    for i in 0..144 {
        assert_eq!(super::cards_d_tests::idle_frame(cx, w, view), (0, 0), "{what}, idle frame {i}: app frames drawn, frames queued");
    }
    let (f1, l1) = view.read_with(cx, |v, _| (v.fx.frames(), v.fx.layer_paints.get()));
    assert_eq!(f1 - f0, 0, "{what}: app frames in a second at rest");
    l1 - l0
}

/// The keys off the composer (its caret blinks a frame every 500 ms), to
/// the app's own focus.
fn composer_off(cx: &mut TestAppContext, w: AnyWindowHandle, view: &Entity<AppView>) {
    cx.update_window(w, |_, window, cx| view.update(cx, |v, cx| window.focus(&v.focus, cx))).expect("the window");
    cx.run_until_parked();
}

/// R2.4: a working status and a note on top, at Full, Reduced and Off:
/// put, hovered and then the pointer away, patched, walked to (its ring
/// settled), unpinned and pinned back, dismissed and shown, and gone. At
/// rest in each, no app frame; the working glyph beats on the layer.
#[gpui_kit::test]
fn the_strip_at_rest_draws_no_app_frame(cx: &mut TestAppContext) {
    let (w, view) = settled_with(cx, Vec::new());
    let note = json!([{"op":"put","id":"goal","kind":"note","title":"Mission","at":"top","body":{"text":"ship it"}}]);
    let mut n = 0;
    for level in [Level::Full, Level::Reduced, Level::Off] {
        for (kind, put) in [("status", goal()), ("note", note.clone())] {
            let what = |s: &str| format!("{level:?}, a {kind} on top: {s}");
            let mut tool = || {
                n += 1;
                format!("toolu_i{n}")
            };
            motion_level(cx, &view, level);
            lands(cx, w, &view, agent(&tool(), put));
            assert!(strip(cx, w, "goal").is_some());
            composer_off(cx, w, &view);
            let beats = no_app_frame(cx, w, &view, &what("put"));
            if level == Level::Full && kind == "status" {
                assert!(beats > 0, "{}: its glyph beats on the layer", what("put"));
            }
            let over = drawn(cx, w, format!("top-strip-head {}", row("goal"))).center();
            mouse(cx, w, over, "move");
            no_app_frame(cx, w, &view, &what("hovered"));
            mouse(cx, w, gpui_kit::point(px(4.), px(990.)), "move");
            no_app_frame(cx, w, &view, &what("the pointer away"));
            lands(cx, w, &view, agent(&tool(), json!([{"op":"patch","id":"goal","set":{"text":"patched"}}])));
            composer_off(cx, w, &view);
            no_app_frame(cx, w, &view, &what("patched"));
            super::keys_tests::at_rest(cx, w, &view);
            enter(cx, w, &view);
            walk_up(cx, w, &view, At::Block(row("goal")));
            no_app_frame(cx, w, &view, &what("walked to"));
            for (key, s) in [("p", "unpinned"), ("p", "pinned back"), ("x", "dismissed"), ("u", "shown")] {
                press(cx, w, key);
                landed(cx, w, &view);
                no_app_frame(cx, w, &view, &what(s));
            }
            assert!(holds(cx, w, &view), "{}", what("the walk on it"));
            press(cx, w, "escape");
            lands(cx, w, &view, agent(&tool(), json!([{"op":"remove","id":"goal"}])));
            assert!(strip(cx, w, "goal").is_none());
            composer_off(cx, w, &view);
            no_app_frame(cx, w, &view, &what("gone"));
        }
    }
}

// ── Shady #119 round 3 ───────────────────────────────────────────────

/// A three-step plan `n`, one done.
fn three_steps() -> Value {
    json!({"op":"put","id":"n","kind":"plan","title":"Steps","body":{"steps":[
        {"id":"a","label":"Find it","state":"done"},{"id":"b","label":"Fix it","state":"doing"},{"id":"c","label":"Ship it","state":"todo"}]}})
}

fn waiting(cx: &mut TestAppContext, view: &Entity<AppView>) -> bool {
    view.read_with(cx, |v, _| v.model.lives[v.panes.cur.live].board.waiting.is_some())
}

/// The lease's note, and on which row.
fn lease_note(cx: &mut TestAppContext, view: &Entity<AppView>) -> Option<(u64, &'static str)> {
    view.read_with(cx, |v, _| v.panes.cur.lease.note)
}

/// Block `n`'s earlier plan open at its anchor's row, whole.
fn open_whole(cx: &mut TestAppContext, w: AnyWindowHandle) -> bool {
    let n = row("n");
    strip(cx, w, "n").is_none() && has(cx, w, format!("block-steps {n}"))
}

/// Whether block `row` folds on this desk, as its own fold (the agent's
/// or the user's, §3.5), wherever it draws: on top, or a transcript row.
fn live_folded(cx: &mut TestAppContext, view: &Entity<AppView>, row: u64) -> bool {
    view.read_with(cx, |v, _| {
        let top = v.model.lives[v.panes.cur.live].transcript.drawn().and_then(|d| d.top.clone());
        let s = top.filter(|s| crate::blocks::row_id(&s.block.id) == row).or_else(|| v.block_shown(row).map(|(_, s)| s));
        v.panes.cur.block_folds.folded(row, &s.expect("the block drawn"))
    })
}

/// Shady #119 R3.1: `o` acts on the painted target, checked as D7's keys
/// are (§6.2) before the lease releases: the note on top replaced again,
/// waiting under the pointer over its earlier plan open at its row,
/// refuses it: the view as it was, and why; the key releases the board.
/// The new incarnation's ring painted, a fresh `o` acts. Motion off.
#[gpui_kit::test]
fn o_checks_its_painted_target_before_the_lease_releases(cx: &mut TestAppContext) {
    let (w, view) = settled_with(cx, replaced_on_top(three_steps()));
    motion_level(cx, &view, Level::Off);
    let n = row("n");
    back_to_the_earlier(cx, w, &view, "plan", "1/3 done");
    press(cx, w, "o");
    landed(cx, w, &view);
    assert!(open_whole(cx, w), "o: open at its row");
    let tag = painted(cx, &view).expect("its ring painted there").tag;
    // The pointer over it holds the lease; the agent replaces the note.
    let over = drawn(cx, w, format!("block-head {n}")).center();
    mouse(cx, w, over, "move");
    super::answer_tests::land(
        cx,
        w,
        &view,
        agent("toolu_r2", json!([{"op":"replace","id":"n","kind":"note","title":"Root cause","body":{"text":"It is the lock"}}])),
    );
    super::blocks_ui_tests::board(cx, w, &view);
    assert!(waiting(cx, &view), "the replacement waits under the pointer");
    press(cx, w, "o");
    assert!(open_whole(cx, w), "o: the view as it was");
    assert_eq!(lease_note(cx, &view), Some((n, crate::lease::CHANGED)), "and why");
    assert!(!waiting(cx, &view), "the key released the board");
    // Painted again, the new incarnation's ring: `o` acts.
    away(cx, w, &view);
    assert!(painted(cx, &view).is_some_and(|p| p.tag != tag), "painted again, as the replacement: {:?}", painted(cx, &view));
    press(cx, w, "o");
    landed(cx, w, &view);
    assert!(has(cx, w, format!("top-strip-open {n}")), "a fresh o: back on top, the earlier plan in view");
    press(cx, w, "escape");
    landed(cx, w, &view);
    assert!(strip_says(cx, w, "n", "It is the lock"), "esc: the replacement on top");
}

/// R3.1: `o` on the target just reached does nothing: the walk moved to
/// the anchor's row by the `o` before, its ring fading in there afresh
/// (motion Full, the clock still), not painted yet. Nothing is typed and
/// the walk keeps the keys; painted, a fresh `o` acts.
#[gpui_kit::test]
fn o_on_its_target_just_reached_waits_for_its_ring(cx: &mut TestAppContext) {
    let (w, view) = settled_with(cx, replaced_on_top(three_steps()));
    motion_level(cx, &view, Level::Full);
    let n = row("n");
    back_to_the_earlier(cx, w, &view, "plan", "1/3 done");
    press(cx, w, "o");
    assert!(open_whole(cx, w), "o: open at its row");
    assert_eq!(walk_at(cx, &view), Some(At::Block(n)));
    assert!(has(cx, w, format!("walk-ring {n}")), "its ring drawn there");
    assert_eq!(painted(cx, &view), None, "not painted there yet: fading in afresh");
    press(cx, w, "o");
    assert!(open_whole(cx, w), "nothing acted on a target not painted");
    assert_eq!(super::keys_tests::composer_text(cx, &view), "", "nothing typed");
    assert!(holds(cx, w, &view), "the keys still the walk's");
    wait(cx, w, &view, 300);
    assert!(painted(cx, &view).is_some(), "painted");
    press(cx, w, "o");
    landed(cx, w, &view);
    assert!(has(cx, w, format!("top-strip-open {n}")), "a fresh o: back on top");
}

/// [`replaced_on_top`], the plan collapsed by the agent first (B7 keeps
/// the fold across the replace and the move).
fn collapsed_on_top() -> Vec<Value> {
    let mut h: Vec<Value> = call("toolu_p", json!([three_steps()])).into();
    h.extend(call("toolu_c", json!([{"op":"collapse","id":"n"}])));
    h.extend(call("toolu_r", json!([{"op":"replace","id":"n","kind":"note","title":"Root cause","body":{"text":"It is the cache"}}])));
    h.extend(call("toolu_t", json!([{"op":"move","id":"n","at":"top"}])));
    h
}

/// `open` on the strip: `o`, or its click.
fn open_by(cx: &mut TestAppContext, w: AnyWindowHandle, view: &Entity<AppView>, click_it: bool) {
    if click_it {
        let at = drawn(cx, w, format!("top-strip-open {}", row("n"))).center();
        click(cx, w, at);
    } else {
        press(cx, w, "o");
    }
    landed(cx, w, view);
}

/// Shady #119 R3.2: `open` draws the earlier plan whole the first time,
/// though the agent folded the block (`collapse`); `R` sends nothing.
/// Its fold is the view's own: `z` folds the view, and the block's fold
/// stays the agent's. Closed (`o`), the block's fold is as it was; opened
/// again (the other way), whole again; Esc closes it. Unpinned, the note
/// draws at its row folded, as the agent left it.
fn open_draws_it_whole_over_the_agents_fold(cx: &mut TestAppContext, click_first: bool) {
    let (w, view) = settled_with(cx, collapsed_on_top());
    motion_level(cx, &view, Level::Off);
    let n = row("n");
    assert!(live_folded(cx, &view, n), "the agent's fold, kept on top");
    back_to_the_earlier(cx, w, &view, "plan", "1/3 done");
    open_by(cx, w, &view, click_first);
    assert!(open_whole(cx, w), "open: the plan whole, the first time");
    press(cx, w, "shift-r");
    wait(cx, w, &view, 300);
    assert!(sends(cx, &view).is_empty(), "R: another incarnation, nothing sent");
    press(cx, w, "z");
    landed(cx, w, &view);
    assert!(in_view(cx, &view, "n") && !has(cx, w, format!("block-steps {n}")), "z: the view folded");
    assert!(live_folded(cx, &view, n), "the block's fold still the agent's");
    press(cx, w, "o");
    landed(cx, w, &view);
    assert!(has(cx, w, format!("top-strip-open {n}")), "o: closed, back on top");
    assert!(live_folded(cx, &view, n), "closed: the block's fold as it was");
    open_by(cx, w, &view, !click_first);
    assert!(open_whole(cx, w), "opened again: whole again");
    press(cx, w, "escape");
    landed(cx, w, &view);
    assert!(strip_says(cx, w, "n", "It is the cache"), "esc: the note back on top");
    assert!(live_folded(cx, &view, n), "the agent's fold as it was");
    press(cx, w, "p");
    landed(cx, w, &view);
    assert!(strip(cx, w, "n").is_none() && in_view(cx, &view, "n"), "unpinned: at its row");
    assert!(!has(cx, w, format!("block-note {n}")), "folded there, as the agent left it");
}

#[gpui_kit::test]
fn o_opens_it_whole_over_the_agents_fold(cx: &mut TestAppContext) {
    open_draws_it_whole_over_the_agents_fold(cx, false);
}

#[gpui_kit::test]
fn a_click_opens_it_whole_over_the_agents_fold(cx: &mut TestAppContext) {
    open_draws_it_whole_over_the_agents_fold(cx, true);
}

/// R3.2: the user's own fold of the block (`z` on the plan) is kept as
/// the agent replaces it with a note and moves it on top; `open` draws
/// the earlier plan whole over it, and closed, the fold is as it was:
/// unpinned, the note draws at its row folded.
#[gpui_kit::test]
fn open_draws_it_whole_over_the_users_fold_and_keeps_it(cx: &mut TestAppContext) {
    let (w, view) = settled_with(cx, call("toolu_p", json!([three_steps()])).into());
    motion_level(cx, &view, Level::Off);
    let n = row("n");
    enter(cx, w, &view);
    walk_up(cx, w, &view, At::Block(n));
    wait(cx, w, &view, 200);
    press(cx, w, "z");
    landed(cx, w, &view);
    assert!(live_folded(cx, &view, n) && !has(cx, w, format!("block-steps {n}")), "z: the user's fold");
    press(cx, w, "escape");
    lands(
        cx,
        w,
        &view,
        agent("toolu_r", json!([{"op":"replace","id":"n","kind":"note","title":"Root cause","body":{"text":"It is the cache"}}])),
    );
    lands(cx, w, &view, agent("toolu_t", json!([{"op":"move","id":"n","at":"top"}])));
    assert!(strip(cx, w, "n").is_some(), "on top");
    assert!(live_folded(cx, &view, n), "the user's fold, kept on top");
    back_to_the_earlier(cx, w, &view, "plan", "1/3 done");
    press(cx, w, "o");
    landed(cx, w, &view);
    assert!(open_whole(cx, w), "o: the plan whole over the user's fold");
    press(cx, w, "o");
    landed(cx, w, &view);
    assert!(live_folded(cx, &view, n), "closed: the user's fold as it was");
    press(cx, w, "escape");
    press(cx, w, "p");
    landed(cx, w, &view);
    assert!(strip(cx, w, "n").is_none() && in_view(cx, &view, "n"), "unpinned: at its row");
    assert!(!has(cx, w, format!("block-note {n}")), "folded there, as the user left it");
}
