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

/// Idle with the strip up (a status and a note, the pointer away or
/// resting on it, the walk's ring on it, after a patch, an unpin and a
/// re-pin): once its finite effects end the window asks for no frame, at
/// every motion level (its glyph's beat is the beat layer's, not a frame).
#[gpui_kit::test]
fn the_strip_at_rest_asks_for_no_frame(cx: &mut TestAppContext) {
    let (w, view) = blocks_at(cx, 1280.);
    let at_rest = |cx: &mut TestAppContext, view: &Entity<AppView>, what: &str| {
        wait(cx, w, view, crate::motion::GLOW.as_millis() as u64 + 200);
        wait(cx, w, view, 600);
        assert!(!view.read_with(cx, |v, _| v.fx.pending().0), "{what}: a display frame asked for");
    };
    for (k, level) in [Level::Full, Level::Reduced, Level::Off].into_iter().enumerate() {
        motion_level(cx, &view, level);
        round(cx, w, &view, &[(&*format!("toolu_i{k}"), goal(), true)]);
        assert!(strip(cx, w, "goal").is_some());
        at_rest(cx, &view, &format!("{level:?}: a status on top"));
        let over = drawn(cx, w, format!("top-strip-head {}", row("goal"))).center();
        mouse(cx, w, over, "move");
        at_rest(cx, &view, &format!("{level:?}: hovered"));
        mouse(cx, w, gpui_kit::point(px(4.), px(990.)), "move");
        round(cx, w, &view, &[(&*format!("toolu_p{k}"), json!([{"op":"patch","id":"goal","set":{"text":"patched"}}]), true)]);
        at_rest(cx, &view, &format!("{level:?}: patched"));
        super::keys_tests::at_rest(cx, w, &view);
        enter(cx, w, &view);
        walk_up(cx, w, &view, At::Block(row("goal")));
        at_rest(cx, &view, &format!("{level:?}: walked"));
        press(cx, w, "p");
        landed(cx, w, &view);
        at_rest(cx, &view, &format!("{level:?}: unpinned"));
        press(cx, w, "p");
        landed(cx, w, &view);
        at_rest(cx, &view, &format!("{level:?}: pinned back"));
        press(cx, w, "escape");
        round(cx, w, &view, &[(&*format!("toolu_x{k}"), json!([{"op":"remove","id":"goal"}]), true)]);
        at_rest(cx, &view, &format!("{level:?}: gone"));
    }
}
