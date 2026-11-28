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

use gpui_kit::{AnyWindowHandle, Entity, ListOffset, TestAppContext, px};
use serde_json::{Value, json};
use synaps_client::blocks::Ref;

use super::answer_tests::has;
use super::blocks_ui_tests::{bounds, click, drawn, mouse, open_session, round};
use super::keys_tests::press;
use super::rail_wishes_ui_tests::written;
use super::{open_at, settle, wait};
use crate::app::AppView;
use crate::top_strip::strip_h;
use crate::turns::Kind;
use crate::walk::At;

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
    let s = strip(cx, w, "goal");
    assert!(s.is_some(), "the strip drawn");
    let s = s.unwrap();
    let first = view.read_with(cx, |v, _| v.panes.cur.disp[0].id);
    let label = drawn(cx, w, format!("label {first}"));
    assert!(label.top() >= s.bottom(), "the first label at {:?}, under the strip to {:?}", label.top(), s.bottom());
    assert!(bounds(cx, w, format!("sticky {first}")).is_none(), "in its place, not pinned");
    let pane = view.read_with(cx, |v, _| v.panes.cur.id.index());
    let list = drawn(cx, w, format!("pane-list {pane}"));
    let room = label.top() - list.top();
    act(cx, w, "goal", "unpin");
    away(cx, w, &view);
    scroll_to(cx, w, &view, 0);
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
