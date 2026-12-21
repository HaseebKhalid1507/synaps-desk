//! Find in a pane (Ctrl+F, Cmd+F on macOS; [`crate::find_view`]), in the
//! window: the bar opens over the transcript (no row moves) with the keys,
//! in the composer too, and Esc gives them back; Enter / F3 step round the
//! matches, Shift back; the toggles by key; a bad regex said in the bar;
//! the text selected in the transcript is the query; a match in a folded
//! run or a closed call opens it while current and folds it again after,
//! unless the user opened it; each pane's find through its tab switches;
//! streamed text searched again only where it grew, the view where the
//! reader left it; a huge transcript searched off the UI thread in bounded
//! parts, a new key cancelling the search in flight; and the bar at rest
//! asks for no frame.

use gpui_kit::{AnyWindowHandle, AppContext as _, Entity, ListOffset, TestAppContext, VisualTestContext, px};
use serde_json::{Value, json};

use super::answer_tests::{has, heard, land, llm, open, play};
use super::keys_tests::{at_rest, keys_at, press};
use super::{settle, wait};
use crate::app::AppView;
use crate::turns::Kind;

const MAC: bool = cfg!(target_os = "macos");

fn find_key() -> &'static str {
    crate::find_view::find_key(MAC)
}

/// The bar's count as it reads.
fn count(cx: &mut TestAppContext, view: &Entity<AppView>) -> String {
    view.read_with(cx, |v, _| v.panes.cur.search.status().to_string())
}

/// The matches counted.
fn total(cx: &mut TestAppContext, view: &Entity<AppView>) -> usize {
    view.read_with(cx, |v, _| v.panes.cur.search.hits.total)
}

fn bar(cx: &mut TestAppContext, w: AnyWindowHandle) -> bool {
    has(cx, w, "find-bar 0".into())
}

/// The bar's field has the keys.
fn field_keys(cx: &mut TestAppContext, w: AnyWindowHandle, view: &Entity<AppView>) -> bool {
    cx.update_window(w, |_, window, cx| view.read(cx).panes.cur.search.holds(window, cx)).expect("the window")
}

/// The query, as typed: what was there selected, then `text`.
fn query(cx: &mut TestAppContext, w: AnyWindowHandle, view: &Entity<AppView>, text: &str) {
    cx.update_window(w, |_, window, cx| {
        let i = view.read(cx).panes.cur.search.input.clone().expect("the bar's field");
        i.update(cx, |i, cx| i.select_all(window, cx));
    })
    .expect("the window");
    VisualTestContext::from_window(w, cx).simulate_input(text);
    cx.run_until_parked();
    settle(cx, w, 8);
}

fn query_text(cx: &mut TestAppContext, view: &Entity<AppView>) -> String {
    view.read_with(cx, |v, cx| v.panes.cur.search.input.as_ref().map(|i| i.read(cx).value().to_string()).unwrap_or_default())
}

/// The idle session (three finished turns whose runs fold), its composer
/// with the keys.
fn idle(cx: &mut TestAppContext) -> (AnyWindowHandle, Entity<AppView>) {
    let (w, view, _events) = open(cx, crate::demo::IDLE_CPU);
    at_rest(cx, w, &view);
    (w, view)
}

/// The reader at the top: a new query's first match is the first one.
fn from_top(cx: &mut TestAppContext, w: AnyWindowHandle, view: &Entity<AppView>) {
    view.update(cx, |v, cx| {
        v.panes.cur.list.scroll_to(ListOffset { item_ix: 0, offset_in_item: px(0.) });
        cx.notify();
    });
    settle(cx, w, 8);
}

/// The count says `n` matches, one of them current.
fn of(cx: &mut TestAppContext, view: &Entity<AppView>, n: usize) -> String {
    let c = count(cx, view);
    assert!(c.ends_with(&format!(" of {n}")) && !c.starts_with('?'), "{c}: not one of {n}");
    c
}

/// The rows' places on screen: display index and top.
fn rows(cx: &mut TestAppContext, view: &Entity<AppView>) -> Vec<(usize, f32)> {
    view.read_with(cx, |v, _| {
        let l = &v.panes.cur.list;
        (0..v.panes.cur.disp.len()).filter_map(|ix| l.bounds_for_item(ix).map(|b| (ix, f32::from(b.top())))).collect()
    })
}

fn top(cx: &mut TestAppContext, view: &Entity<AppView>) -> ListOffset {
    view.read_with(cx, |v, _| v.panes.cur.list.logical_scroll_top())
}

/// The item id the current match is in.
fn current(cx: &mut TestAppContext, view: &Entity<AppView>) -> Option<u64> {
    view.read_with(cx, |v, _| v.panes.cur.search.cur.map(|m| m.id))
}

/// Call `tool_id`'s item id.
fn call(cx: &mut TestAppContext, view: &Entity<AppView>, tool_id: &str) -> u64 {
    view.read_with(cx, |v, _| {
        let items = v.model.lives[v.panes.cur.live].shown().items();
        items.iter().find(|i| i.tool.as_ref().is_some_and(|t| t.tool_id == tool_id)).map(|i| i.id).expect("the call")
    })
}

/// Item `id`'s body is open, and drawn (its run unfolded).
fn opened(cx: &mut TestAppContext, view: &Entity<AppView>, id: u64) -> (bool, bool) {
    view.read_with(cx, |v, _| {
        let items = v.model.lives[v.panes.cur.live].shown().items();
        let ix = items.iter().position(|i| i.id == id).expect("the item");
        let open = v.is_open(&items[ix], &v.panes.cur.rows[ix]);
        let drawn = v.panes.cur.disp.iter().any(|d| d.id == id && !matches!(d.kind, Kind::Summary { .. } | Kind::Day));
        (open, drawn)
    })
}

/// Item `id`'s row is on screen, under the bar's line and over the
/// composer.
fn on_screen(cx: &mut TestAppContext, view: &Entity<AppView>, id: u64) -> bool {
    view.read_with(cx, |v, _| {
        let Some(ix) = v.panes.cur.disp.iter().position(|d| d.id == id && !matches!(d.kind, Kind::Summary { .. } | Kind::Day)) else {
            return false;
        };
        let vb = v.panes.cur.list.viewport_bounds();
        v.panes.cur.list.bounds_for_item(ix).is_some_and(|b| b.bottom() > vb.top() && b.top() < vb.bottom())
    })
}

/// Ctrl+F (Cmd+F on macOS) from the composer: the bar, at the pane's top
/// right over the transcript: no row moves. Its field has the keys; a
/// query counts its matches; Esc closes it and the composer has the keys
/// again, its draft as it was. Ctrl+F again: the query, kept, selected.
#[gpui_kit::test]
fn the_find_key_opens_the_bar_over_the_transcript_and_esc_gives_the_keys_back(cx: &mut TestAppContext) {
    let (w, view) = idle(cx);
    VisualTestContext::from_window(w, cx).simulate_input("draft");
    cx.run_until_parked();
    let before = rows(cx, &view);
    assert!(!bar(cx, w));
    press(cx, w, find_key());
    assert!(bar(cx, w), "the bar is drawn");
    assert!(field_keys(cx, w, &view), "its field has the keys");
    assert_eq!(rows(cx, &view), before, "no row moved");
    query(cx, w, &view, "cpu_ticks");
    let n = of(cx, &view, 3);
    // Esc: closed, the keys back where they were, the draft untouched.
    press(cx, w, "escape");
    assert!(!bar(cx, w), "closed");
    assert_eq!(keys_at(cx, w, &view), (true, false), "the composer has the keys again");
    assert_eq!(super::keys_tests::composer_text(cx, &view), "draft", "Ctrl+F typed nothing, Esc took nothing");
    // Again: the query kept, all of it selected (a key replaces it).
    press(cx, w, find_key());
    assert!(bar(cx, w) && field_keys(cx, w, &view));
    assert_eq!(count(cx, &view), n, "searched again as it opens, the same match current");
    VisualTestContext::from_window(w, cx).simulate_input("E0425");
    cx.run_until_parked();
    settle(cx, w, 8);
    assert_eq!(query_text(cx, &view), "E0425", "the query was selected");
    assert_eq!(count(cx, &view), "1 of 1");
    // Ctrl+F with the bar open: the query selected again, still open.
    press(cx, w, find_key());
    VisualTestContext::from_window(w, cx).simulate_input("cpu");
    cx.run_until_parked();
    settle(cx, w, 8);
    assert_eq!(query_text(cx, &view), "cpu");
}

/// The Esc that ends an IME composition in the bar is the composition's,
/// as the composer's is (`ui_tests::an_esc_ending_a_composition_is_not_halts`):
/// the kit's `Escape` commits what was marked, and the bar stays open
/// with the keys. The next Esc closes it, the keys back in the composer.
#[gpui_kit::test]
fn an_esc_ending_a_composition_in_the_bar_leaves_it_open(cx: &mut TestAppContext) {
    use gpui_kit::EntityInputHandler as _;
    let (w, view) = idle(cx);
    press(cx, w, find_key());
    assert!(bar(cx, w) && field_keys(cx, w, &view), "the bar, its field with the keys");
    let f = view.read_with(cx, |v, _| v.panes.cur.search.input.clone()).expect("the bar's field");
    let marked = |cx: &mut TestAppContext| {
        cx.update_window(w, |_, window, cx| f.update(cx, |s, cx| s.marked_text_range(window, cx))).expect("the window")
    };
    cx.update_window(w, |_, window, cx| f.update(cx, |s, cx| s.replace_and_mark_text_in_range(None, "か", None, window, cx)))
        .expect("the window");
    settle(cx, w, 8);
    assert!(marked(cx).is_some(), "a composition under way");
    press(cx, w, "escape");
    assert!(marked(cx).is_none(), "the kit's Escape ended it");
    assert_eq!(query_text(cx, &view), "か", "what was marked, committed");
    assert!(bar(cx, w) && field_keys(cx, w, &view), "the composition's Esc: the bar stays open, with the keys");
    press(cx, w, "escape");
    assert!(!bar(cx, w), "the next Esc closes it");
    assert_eq!(keys_at(cx, w, &view), (true, false), "the composer has the keys again");
}

/// Where the keys are: a pane's composer or find field (`P1 find`), the
/// rail's find, else `elsewhere`.
fn stop(cx: &mut TestAppContext, w: AnyWindowHandle, view: &Entity<AppView>) -> String {
    use gpui_kit::Focusable as _;
    cx.update_window(w, |_, window, cx| {
        let v = view.read(cx);
        for p in v.panes.iter() {
            if p.composer.read(cx).focus_handle(cx).is_focused(window) {
                return format!("P{} composer", p.id.index());
            }
            if p.search.input.as_ref().is_some_and(|i| i.read(cx).focus_handle(cx).is_focused(window)) {
                return format!("P{} find", p.id.index());
            }
        }
        if v.find_input.read(cx).focus_handle(cx).is_focused(window) { "rail find".into() } else { "elsewhere".into() }
    })
    .expect("the window")
}

fn find_at(id: crate::pane::PaneId) -> String {
    format!("P{} find", id.index())
}

fn composer_at(id: crate::pane::PaneId) -> String {
    format!("P{} composer", id.index())
}

/// Pane `id`'s find field.
fn field_of(cx: &mut TestAppContext, view: &Entity<AppView>, id: crate::pane::PaneId) -> Entity<gpui_kit::component::input::InputState> {
    view.read_with(cx, |v, _| v.panes.get(id).and_then(|p| p.search.input.clone())).expect("the pane's find field")
}

/// Pane `id`'s find bar: open (its state), and drawn.
fn bar_of(cx: &mut TestAppContext, w: AnyWindowHandle, view: &Entity<AppView>, id: crate::pane::PaneId) -> (bool, bool) {
    let open = view.read_with(cx, |v, _| v.panes.get(id).is_some_and(|p| p.search.open));
    (open, has(cx, w, format!("find-bar {}", id.index())))
}

/// Pane `id`'s find query and marked text.
fn field_state(
    cx: &mut TestAppContext,
    w: AnyWindowHandle,
    view: &Entity<AppView>,
    id: crate::pane::PaneId,
) -> (String, Option<std::ops::Range<usize>>) {
    use gpui_kit::EntityInputHandler as _;
    let f = field_of(cx, view, id);
    cx.update_window(w, |_, window, cx| (f.read(cx).value().to_string(), f.update(cx, |s, cx| s.marked_text_range(window, cx))))
        .expect("the window")
}

/// IME text `t` marked where field `f`'s caret is: a composition under
/// way.
fn compose<T: gpui_kit::EntityInputHandler + 'static>(cx: &mut TestAppContext, w: AnyWindowHandle, f: &Entity<T>, t: &str) {
    cx.update_window(w, |_, window, cx| f.update(cx, |s, cx| s.replace_and_mark_text_in_range(None, t, None, window, cx)))
        .expect("the window");
    settle(cx, w, 8);
}

/// Everything of pane `id` an Esc elsewhere must leave as it is: its
/// composer's text, its bar and query, its session, its HALT; and the
/// window's selected pane, halts and card.
fn untouched(cx: &mut TestAppContext, view: &Entity<AppView>, id: crate::pane::PaneId) -> String {
    view.read_with(cx, |v, cx| {
        let p = v.panes.get(id).expect("the pane");
        format!(
            "composer {:?}, bar {}, query {:?}, live {:?}, armed {}; selected {:?}/{:?}, halts {}, card {}",
            p.composer.read(cx).value().to_string(),
            p.search.open,
            p.search.input.as_ref().map(|i| i.read(cx).value().to_string()),
            p.live,
            p.halt_armed.is_some(),
            v.panes.focused,
            v.panes.cur.id,
            v.halts,
            v.card_up(),
        )
    })
}

/// Two panes side by side, A and its split B, each showing the session
/// with its find bar open (A's query `cpu`, B's `ticks`). A is selected,
/// its composer with the keys; the window active or not (`active`).
fn two_bars(cx: &mut TestAppContext, active: bool) -> (AnyWindowHandle, Entity<AppView>, crate::pane::PaneId, crate::pane::PaneId) {
    use crate::split::Side;
    let (w, view) = idle(cx);
    VisualTestContext::from_window(w, cx).simulate_resize(gpui_kit::size(px(1920.), px(1080.)));
    view.update(cx, |v, cx| {
        v.app_settings.split = true;
        cx.notify();
    });
    settle(cx, w, 8);
    let a = view.read_with(cx, |v, _| v.panes.focused);
    press(cx, w, find_key());
    query(cx, w, &view, "cpu");
    let session = view.read_with(cx, |v, _| v.model.tabs.current().and_then(|t| Some((t.session.clone()?, t.label.clone()))));
    let b = cx
        .update_window(w, |_, window, cx| view.update(cx, |v, cx| v.split_at(a, Some(Side::Right), session, window, cx)))
        .expect("the window")
        .expect("it split");
    wait(cx, w, &view, 1000);
    assert_eq!(view.read_with(cx, |v, _| v.panes.focused), b, "the split selected");
    press(cx, w, find_key());
    query(cx, w, &view, "ticks");
    view.update(cx, |v, cx| v.focus_pane(a, crate::pane::KeysTo::Pane, cx));
    settle(cx, w, 8);
    cx.update_window(w, |_, window, cx| view.update(cx, |v, cx| v.panes.cur.composer.update(cx, |s, cx| s.focus(window, cx))))
        .expect("the window");
    settle(cx, w, 8);
    if !active {
        VisualTestContext::from_window(w, cx).deactivate_window();
        settle(cx, w, 8);
    }
    assert_eq!(view.read_with(cx, |v, _| (v.panes.focused, v.panes.cur.id)), (a, a), "A selected");
    assert_eq!(stop(cx, w, &view), composer_at(a), "A's composer with the keys");
    assert_eq!((bar_of(cx, w, &view, a), bar_of(cx, w, &view, b)), ((true, true), (true, true)), "both bars open");
    (w, view, a, b)
}

/// The keys walked by Tab (Shift+Tab: `back`) to `want`, the real keyboard
/// route. Not through `avoid` (in an active window, a composer's focus
/// selects its pane): the stops met, if it's not reached first.
fn tab_to(
    cx: &mut TestAppContext,
    w: AnyWindowHandle,
    view: &Entity<AppView>,
    want: &str,
    avoid: &str,
    back: bool,
) -> Result<(), Vec<String>> {
    let mut met = vec![stop(cx, w, view)];
    for _ in 0..8 {
        press(cx, w, if back { "shift-tab" } else { "tab" });
        let s = stop(cx, w, view);
        met.push(s.clone());
        if s == want {
            return Ok(());
        }
        if s == avoid {
            break;
        }
    }
    Err(met)
}

/// The keys in B's find field from A's composer by Tab or Shift+Tab, as a
/// user's would be (in an active window, through no B composer: that
/// selects B). A stays selected: the find field's keys select no pane.
fn keys_to_bs_find(cx: &mut TestAppContext, w: AnyWindowHandle, view: &Entity<AppView>, a: crate::pane::PaneId, b: crate::pane::PaneId) {
    let fwd = tab_to(cx, w, view, &find_at(b), &composer_at(b), false);
    if let Err(fwd) = fwd {
        view.update(cx, |v, cx| v.focus_pane(a, crate::pane::KeysTo::Pane, cx));
        settle(cx, w, 8);
        cx.update_window(w, |_, window, cx| view.update(cx, |v, cx| v.panes.cur.composer.update(cx, |s, cx| s.focus(window, cx))))
            .expect("the window");
        settle(cx, w, 8);
        let back = tab_to(cx, w, view, &find_at(b), &composer_at(b), true);
        assert!(back.is_ok(), "B's find field by Tab ({fwd:?}) or Shift+Tab ({back:?})");
    }
}

/// Shady #269 B1: two panes, A selected and B's find field composing, the
/// keys there by Tab (the field's keys select no pane). The Esc that ends
/// the composition is B's composition's: B's bar stays open with the keys
/// and its query, the marked text committed, and nothing of A's moves.
/// The next Esc closes B's bar, the keys back in B's composer (which, in
/// an active window, selects B: an ordinary close).
///
/// One window per test: the test kit binds the keys as each window opens
/// (production binds them once), and a second window in one test would
/// have every key's action twice.
fn a_composition_in_an_unselected_panes_bar(cx: &mut TestAppContext, active: bool) {
    let (w, view, a, b) = two_bars(cx, active);
    keys_to_bs_find(cx, w, &view, a, b);
    let f = field_of(cx, &view, b);
    compose(cx, w, &f, "か");
    let was = untouched(cx, &view, a);
    let (q, marked) = field_state(cx, w, &view, b);
    assert_eq!(view.read_with(cx, |v, _| (v.panes.focused, v.panes.cur.id)), (a, a), "A selected");
    assert_eq!(stop(cx, w, &view), find_at(b), "B's find field with the keys");
    assert!(marked.is_some() && q.contains('か'), "B's field composing: {q:?} {marked:?}");
    press(cx, w, "escape");
    assert_eq!(field_state(cx, w, &view, b), (q.clone(), None), "the kit's Escape committed it");
    assert_eq!(bar_of(cx, w, &view, b), (true, true), "the composition's Esc: B's bar stays open");
    assert_eq!(stop(cx, w, &view), find_at(b), "with the keys");
    assert_eq!(untouched(cx, &view, a), was, "nothing of A's moved");
    press(cx, w, "escape");
    assert_eq!(bar_of(cx, w, &view, b), (false, false), "the next Esc closes B's bar");
    assert_eq!(stop(cx, w, &view), composer_at(b), "the keys back where they were as it opened");
}

/// [`a_composition_in_an_unselected_panes_bar`], this window inactive: no
/// focus event selects a pane.
#[gpui_kit::test]
fn an_esc_ending_a_composition_in_an_unselected_panes_bar_leaves_it_open(cx: &mut TestAppContext) {
    a_composition_in_an_unselected_panes_bar(cx, false);
}

/// The same, this window active: the keys reach B's find field through
/// no B composer.
#[gpui_kit::test]
fn an_esc_ending_a_composition_in_an_unselected_panes_bar_leaves_it_open_in_an_active_window(cx: &mut TestAppContext) {
    a_composition_in_an_unselected_panes_bar(cx, true);
}

/// Shady #269 B1's other half: no Esc's composition is a later Esc's
/// (inactive window, A selected). A's bar composing, the keys there: its
/// Esc keeps A's bar open; B's next Esc, in its field, composing nothing,
/// closes B's bar.
#[gpui_kit::test]
fn a_composition_ended_in_a_panes_bar_leaves_nothing_for_anothers_esc(cx: &mut TestAppContext) {
    let (w, view, a, b) = two_bars(cx, false);
    tab_to(cx, w, &view, &find_at(a), "", false).unwrap_or_else(|m| panic!("A's find field by Tab: {m:?}"));
    let fa = field_of(cx, &view, a);
    compose(cx, w, &fa, "か");
    press(cx, w, "escape");
    assert_eq!(field_state(cx, w, &view, a).1, None, "A's composition ended");
    assert_eq!(bar_of(cx, w, &view, a), (true, true), "A's bar stays open");
    tab_to(cx, w, &view, &find_at(b), "", false).unwrap_or_else(|m| panic!("B's find field by Tab: {m:?}"));
    let was = untouched(cx, &view, a);
    press(cx, w, "escape");
    assert_eq!(bar_of(cx, w, &view, b), (false, false), "A's composition left nothing: B's plain Esc closes B's bar");
    assert_eq!(untouched(cx, &view, a), was, "nothing of A's moved");
}

/// The other way: B's bar composing (A selected), then A's plain Esc
/// closes A's bar.
#[gpui_kit::test]
fn a_composition_ended_in_an_unselected_panes_bar_leaves_nothing_for_anothers_esc(cx: &mut TestAppContext) {
    let (w, view, a, b) = two_bars(cx, false);
    keys_to_bs_find(cx, w, &view, a, b);
    let fb = field_of(cx, &view, b);
    compose(cx, w, &fb, "か");
    press(cx, w, "escape");
    assert_eq!(field_state(cx, w, &view, b).1, None, "B's composition ended");
    assert_eq!(bar_of(cx, w, &view, b), (true, true), "B's bar stays open");
    tab_to(cx, w, &view, &find_at(a), "", false).unwrap_or_else(|m| panic!("A's find field by Tab: {m:?}"));
    press(cx, w, "escape");
    assert_eq!(bar_of(cx, w, &view, a), (false, false), "B's composition left nothing: A's plain Esc closes A's bar");
    assert_eq!(bar_of(cx, w, &view, b), (true, true), "and B's bar is as it was");
}

/// B's composer composing, the keys there by Tab (this window's focus
/// events don't select B): its Esc, whose flag no HALT reads (A's
/// composer doesn't have the keys), leaves B's bar nothing: B's next Esc,
/// in its field, closes it.
#[gpui_kit::test]
fn a_composition_ended_in_an_unselected_panes_composer_leaves_nothing_for_its_bars_esc(cx: &mut TestAppContext) {
    let (w, view, a, b) = two_bars(cx, false);
    tab_to(cx, w, &view, &composer_at(b), "", false).unwrap_or_else(|m| panic!("B's composer by Tab: {m:?}"));
    assert_eq!(view.read_with(cx, |v, _| v.panes.focused), a, "A still selected");
    let c = view.read_with(cx, |v, _| v.panes.get(b).map(|p| p.composer.clone())).expect("B's composer");
    compose(cx, w, &c, "か");
    press(cx, w, "escape");
    let marked = cx
        .update_window(w, |_, window, cx| c.update(cx, |s, cx| gpui_kit::EntityInputHandler::marked_text_range(s, window, cx)))
        .expect("the window");
    assert_eq!(marked, None, "B's composer's composition ended");
    tab_to(cx, w, &view, &find_at(b), "", false).unwrap_or_else(|m| panic!("B's find field by Tab: {m:?}"));
    press(cx, w, "escape");
    assert_eq!(bar_of(cx, w, &view, b), (false, false), "B's composer's composition left nothing: B's plain Esc closes B's bar");
}

/// Enter and F3 go to the next match, Shift+Enter and Shift+F3 to the
/// previous one, round the ends; the arrows too.
#[gpui_kit::test]
fn enter_and_f3_step_round_the_matches_shift_steps_back(cx: &mut TestAppContext) {
    let (w, view) = idle(cx);
    from_top(cx, w, &view);
    press(cx, w, find_key());
    query(cx, w, &view, "cpu_ticks");
    assert_eq!(count(cx, &view), "1 of 3");
    let first = current(cx, &view);
    press(cx, w, "enter");
    assert_eq!(count(cx, &view), "2 of 3");
    assert_ne!(current(cx, &view), first);
    press(cx, w, "enter");
    assert_eq!(count(cx, &view), "3 of 3");
    press(cx, w, "enter");
    assert_eq!((count(cx, &view), current(cx, &view)), ("1 of 3".into(), first), "round the end");
    press(cx, w, "shift-enter");
    assert_eq!(count(cx, &view), "3 of 3", "round the start");
    press(cx, w, "f3");
    assert_eq!(count(cx, &view), "1 of 3");
    press(cx, w, "shift-f3");
    assert_eq!(count(cx, &view), "3 of 3");
    // The bar's arrows.
    super::answer_tests::click(cx, w, &view, "find-next".into());
    assert_eq!(count(cx, &view), "1 of 3");
    super::answer_tests::click(cx, w, &view, "find-prev".into());
    assert_eq!(count(cx, &view), "3 of 3");
    assert!(field_keys(cx, w, &view), "the keys stay in the bar");
}

/// Alt+C, Alt+W and Alt+R (Cmd+Alt on macOS) flip case, whole word and
/// regex, each searching again; an invalid regex is said in the bar, and
/// nothing is lit.
#[gpui_kit::test]
fn the_toggles_flip_by_key_and_a_bad_regex_is_said_quietly(cx: &mut TestAppContext) {
    let (w, view) = idle(cx);
    press(cx, w, find_key());
    let keys = crate::find_view::bar_keys(MAC);
    let key = |t: crate::find::Toggle| keys.iter().find(|(_, k)| *k == crate::find_view::BarKey::Flip(t)).map(|(k, _)| *k).unwrap();
    let opts = |cx: &mut TestAppContext| view.read_with(cx, |v, _| v.panes.cur.search.opts);
    query(cx, w, &view, "CPU");
    let any_case = count(cx, &view);
    assert!(any_case.ends_with("of 4") || any_case.contains(" of "), "{any_case}");
    press(cx, w, key(crate::find::Toggle::Case));
    assert!(opts(cx).case);
    assert_ne!(count(cx, &view), any_case, "case: the upper-case CPU only");
    press(cx, w, key(crate::find::Toggle::Case));
    press(cx, w, key(crate::find::Toggle::Word));
    query(cx, w, &view, "cpu_tick");
    assert!((opts(cx).word, count(cx, &view)) == (true, "No results".into()), "a word's part is no word");
    press(cx, w, key(crate::find::Toggle::Word));
    of(cx, &view, 3);
    press(cx, w, key(crate::find::Toggle::Regex));
    assert!(opts(cx).regex);
    query(cx, w, &view, "frames/15s=(");
    assert_eq!(count(cx, &view), "Invalid regex");
    assert!(view.read_with(cx, |v, _| v.panes.cur.search.hits.total == 0 && v.panes.cur.search.cur.is_none()));
    assert!(bar(cx, w) && field_keys(cx, w, &view), "the bar stays, the keys in it");
    query(cx, w, &view, r"frames/15s=\d+");
    of(cx, &view, 3);
    // The toggles by click.
    super::answer_tests::click(cx, w, &view, "find-regex on".into());
    assert!(!opts(cx).regex);
    assert_eq!(count(cx, &view), "No results");
}

/// A match in a call's output, its run folded and the call closed: the run
/// unfolds and the call opens while it is the current match; the next
/// match elsewhere folds both again.
#[gpui_kit::test]
fn a_match_in_a_folded_run_and_a_closed_call_opens_them_then_folds_them_again(cx: &mut TestAppContext) {
    let (w, view) = idle(cx);
    let id = call(cx, &view, "toolu_i1");
    assert_eq!(opened(cx, &view, id), (false, false), "the run folded, the call closed");
    press(cx, w, find_key());
    query(cx, w, &view, "cpu_ticks=46");
    assert_eq!(count(cx, &view), "1 of 1");
    assert_eq!(current(cx, &view), Some(id));
    assert_eq!(opened(cx, &view, id), (true, true), "unfolded and opened for the match");
    // The unfold's rows grow in on their spring: once it lands, the call is
    // in the view.
    wait(cx, w, &view, 1000);
    assert!(on_screen(cx, &view, id), "shown");
    // Another query, its match in the user's last message: folded again.
    query(cx, w, &view, "Bench it once more");
    assert_eq!(count(cx, &view), "1 of 1");
    assert_eq!(opened(cx, &view, id), (false, false), "folded again once the match moved on");
    // Back to it, then Esc: folded as it closes.
    query(cx, w, &view, "cpu_ticks=46");
    assert_eq!(opened(cx, &view, id), (true, true));
    press(cx, w, "escape");
    assert_eq!(opened(cx, &view, id), (false, false), "Esc folds what find opened");
}

/// A match far above the end while the list follows its tail (no fold to
/// open, nothing else pausing the follow): shown, the list no longer
/// following (else it snaps back to the end at its next layout).
#[gpui_kit::test]
fn a_match_above_the_followed_tail_is_shown(cx: &mut TestAppContext) {
    let (w, view) = idle(cx);
    let first = view.read_with(cx, |v, _| v.model.lives[v.panes.cur.live].shown().items()[0].id);
    assert!(view.read_with(cx, |v, _| v.panes.cur.list.is_following_tail()), "at the end, following");
    assert!(!on_screen(cx, &view, first), "the first message is above the view");
    press(cx, w, find_key());
    query(cx, w, &view, "hybrid build idles");
    assert_eq!(count(cx, &view), "1 of 1");
    assert_eq!(current(cx, &view), Some(first));
    wait(cx, w, &view, 1000);
    assert!(on_screen(cx, &view, first), "shown");
    assert!(!view.read_with(cx, |v, _| v.panes.cur.list.is_following_tail()), "the follow paused");
}

/// A call the user opened stays open when find moves on; one find opened
/// that the user then toggled is the user's from then on.
#[gpui_kit::test]
fn what_the_user_opened_stays_open(cx: &mut TestAppContext) {
    let (w, view) = idle(cx);
    let (i1, i8) = (call(cx, &view, "toolu_i1"), call(cx, &view, "toolu_i8"));
    from_top(cx, w, &view);
    press(cx, w, find_key());
    query(cx, w, &view, "cpu_ticks");
    assert_eq!(current(cx, &view), Some(i1));
    assert_eq!(opened(cx, &view, i1), (true, true));
    // The user folds it and opens it again: theirs now.
    view.update(cx, |v, cx| {
        v.toggle(i1);
        v.toggle(i1);
        cx.notify();
    });
    settle(cx, w, 8);
    assert!(opened(cx, &view, i1).0, "open, by the user");
    press(cx, w, "enter");
    assert_eq!(current(cx, &view), Some(i8));
    assert!(opened(cx, &view, i1).0, "the user's open call stays open");
    assert_eq!(opened(cx, &view, i8), (true, true));
}

/// The text selected in the transcript is the query as the bar opens (its
/// first line).
#[gpui_kit::test]
fn the_text_selected_in_the_transcript_is_the_query(cx: &mut TestAppContext) {
    let (w, view) = idle(cx);
    let picked = view.update(cx, |v, cx| {
        let texts = v.panes.cur.texts.borrow();
        let (view, _) = texts.views().next().expect("a markdown row on screen");
        let view = view.clone();
        drop(texts);
        view.update(cx, |t, cx| t.select_all(cx));
        let text = view.read(cx).selected_text();
        text.lines().find(|l| !l.trim().is_empty()).expect("text").trim().to_string()
    });
    press(cx, w, find_key());
    assert_eq!(query_text(cx, &view), picked);
    let n = count(cx, &view);
    assert!(n.starts_with("1 of "), "{n}");
}

/// The find key on Settings: no bar (its own find box filters it).
#[gpui_kit::test]
fn the_find_key_on_settings_opens_no_bar(cx: &mut TestAppContext) {
    let (w, view) = idle(cx);
    press(cx, w, crate::views::view_keys(MAC, cfg!(target_os = "linux")).0);
    assert_eq!(view.read_with(cx, |v, _| v.model.tabs.view()), Some(crate::tabs::Kind::Settings));
    press(cx, w, find_key());
    assert!(!bar(cx, w));
    assert!(!view.read_with(cx, |v, _| v.panes.cur.search.open));
}

/// The pane's find stays through its tab switches: another session's tab
/// shows the same query over its own transcript; back, the first one's
/// count again.
#[gpui_kit::test]
fn the_panes_find_stays_through_its_tab_switches(cx: &mut TestAppContext) {
    let (w, view) = idle(cx);
    press(cx, w, find_key());
    query(cx, w, &view, "cargo");
    let here = total(cx, &view);
    assert!(here > 0);
    view.update(cx, |v, cx| {
        let open = crate::app::Open::Attach { session_id: crate::demo::SID.into(), fallback: None, open: false };
        v.open_tab(open, crate::tabs::Place::Current);
        cx.notify();
    });
    cx.run_until_parked();
    settle(cx, w, 8);
    assert!(bar(cx, w), "still open");
    assert_eq!(query_text(cx, &view), "cargo");
    let there = total(cx, &view);
    assert_ne!(there, here, "searched over the other transcript");
    view.update(cx, |v, cx| {
        let open = crate::app::Open::Attach { session_id: crate::demo::IDLE_CPU.into(), fallback: None, open: false };
        v.open_tab(open, crate::tabs::Place::Current);
        cx.notify();
    });
    cx.run_until_parked();
    settle(cx, w, 8);
    assert_eq!(total(cx, &view), here);
}

/// A turn streams text with the bar open on a query: its matches are
/// counted, the item searched again from its last line only, at most
/// every `STREAM_WAIT`, and the view stays where the reader left it.
#[gpui_kit::test]
fn streamed_text_is_searched_where_it_grew_and_the_view_stays(cx: &mut TestAppContext) {
    let (w, view) = idle(cx);
    // The reader at the top.
    from_top(cx, w, &view);
    press(cx, w, find_key());
    query(cx, w, &view, "zebrafish");
    assert_eq!(count(cx, &view), "No results");
    let at = top(cx, &view);
    heard(
        cx,
        w,
        &view,
        vec![
            json!({"ev": "turn_started", "turn_baseline": 40, "trigger": "user", "user_text": "go"}),
            llm(json!({"kind": "llm", "llm": "response_start"})),
        ],
    );
    let read = |cx: &mut TestAppContext| view.read_with(cx, |v, _| v.panes.cur.search.read.load(std::sync::atomic::Ordering::Relaxed));
    let r0 = read(cx);
    let jobs = |cx: &mut TestAppContext| view.read_with(cx, |v, _| v.panes.cur.search.jobs);
    let j0 = jobs(cx);
    let line = "a line of text about nothing in particular, long enough to count\n";
    for k in 0..40 {
        let text = if k % 10 == 9 { "and a zebrafish\n".to_string() } else { line.to_string() };
        heard(cx, w, &view, vec![llm(json!({"kind": "llm", "llm": "text", "text": text}))]);
        wait(cx, w, &view, 40);
    }
    wait(cx, w, &view, 400);
    assert_eq!(count(cx, &view), "? of 4", "the streamed matches counted, none made current");
    assert_eq!(top(cx, &view), at, "the view stayed");
    let streamed = 36 * line.len() + 4 * "and a zebrafish\n".len();
    let read = read(cx) - r0;
    assert!(read < streamed * 3, "searched again where it grew: {read} bytes for {streamed} streamed");
    // 1.6 s of deltas, 40 ms apart: a search at most every 150 ms.
    let n = jobs(cx) - j0;
    assert!((1..=13).contains(&n), "{n} searches for 40 deltas");
    // The user goes to it: now it shows.
    press(cx, w, "enter");
    assert_eq!(count(cx, &view), "1 of 4");
}

/// A change marking the whole transcript (as a refold does) with nothing
/// in it changed: its entries are taken again and none is searched again
/// (the same strings keep their matches); the count stays.
#[gpui_kit::test]
fn a_change_that_touched_nothing_searches_nothing_again(cx: &mut TestAppContext) {
    let (w, view) = idle(cx);
    press(cx, w, find_key());
    query(cx, w, &view, "cpu");
    let total = view.read_with(cx, |v, _| v.panes.cur.search.hits.total);
    assert!(total > 0);
    let n = of(cx, &view, total);
    let at = |cx: &mut TestAppContext| {
        view.read_with(cx, |v, _| (v.panes.cur.search.read.load(std::sync::atomic::Ordering::Relaxed), v.panes.cur.search.jobs))
    };
    let before = at(cx);
    view.update(cx, |v, cx| {
        v.panes.cur.search.dirty_from(0);
        cx.notify();
    });
    wait(cx, w, &view, 400);
    assert!(view.read_with(cx, |v, _| v.panes.cur.search.dirty.is_none()), "taken again");
    assert_eq!(at(cx), before, "nothing read, no search");
    assert_eq!(count(cx, &view), n);
}

/// The history after what the view holds: `n` messages, a user's and the
/// assistant's reply in turn, one in fifty holding the needle.
fn huge(n: usize) -> Vec<Value> {
    (0..n)
        .map(|k| {
            let body = format!("message {k}: the quick brown fox jumps over the lazy dog{}", if k % 50 == 7 { " needle" } else { "" });
            if k % 2 == 0 {
                json!({"role": "user", "content": body})
            } else {
                json!({"role": "assistant", "content": [{"type": "text", "text": body}]})
            }
        })
        .collect()
}

/// 5k messages: searched off the UI thread in parts, every match counted;
/// a key typed while a search runs cancels it (it reads nothing more); a
/// query that matches everywhere stops at the bound, said `10000+`.
#[gpui_kit::test]
fn a_huge_transcript_is_searched_in_bounded_parts_and_a_new_key_cancels(cx: &mut TestAppContext) {
    let (w, view) = idle(cx);
    land(cx, w, &view, huge(5000));
    press(cx, w, find_key());
    query(cx, w, &view, "needle");
    assert_eq!(total(cx, &view), 100);
    assert!(count(cx, &view).ends_with(" of 100"), "{}", count(cx, &view));
    // Typed with no time between (no part has run): the first search is
    // cancelled by the second key, and only the second reads the corpus.
    let read = |cx: &mut TestAppContext| view.read_with(cx, |v, _| v.panes.cur.search.read.load(std::sync::atomic::Ordering::Relaxed));
    let bytes = view.read_with(cx, |v, _| v.panes.cur.search.corpus.iter().map(|e| e.bytes()).sum::<usize>());
    assert!(bytes > 250_000, "more than one part: {bytes} bytes");
    let r0 = read(cx);
    let typed = |cx: &mut TestAppContext, text: &str| {
        cx.update_window(w, |_, window, cx| {
            view.update(cx, |v, cx| {
                let i = v.panes.cur.search.input.clone().expect("the field");
                i.update(cx, |i, cx| i.set_value(text.to_string(), window, cx));
                v.find_requery(cx);
                (v.panes.cur.search.searching(), v.panes.cur.search.job_cancel())
            })
        })
        .expect("the window")
    };
    let (running, first) = typed(cx, "quick");
    assert!(running, "searching");
    let (_, second) = typed(cx, "quick brown");
    let (first, second) = (first.expect("a search"), second.expect("a search"));
    assert!(first.load(std::sync::atomic::Ordering::Relaxed), "the first search is cancelled");
    assert!(!second.load(std::sync::atomic::Ordering::Relaxed));
    cx.run_until_parked();
    settle(cx, w, 8);
    assert_eq!(total(cx, &view), 5000);
    let read = read(cx) - r0;
    assert!(read <= bytes, "one search read the corpus once: {read} of {bytes}");
    query(cx, w, &view, "e");
    assert!(count(cx, &view).ends_with("of 10000+"), "{}", count(cx, &view));
}

/// The bar open at rest, a query lit: once the caret rests, no frame.
#[gpui_kit::test]
fn the_bar_at_rest_asks_for_no_frame(cx: &mut TestAppContext) {
    let (w, view) = idle(cx);
    press(cx, w, find_key());
    query(cx, w, &view, "cpu_ticks");
    // Past the caret's blink.
    for _ in 0..30 {
        wait(cx, w, &view, 500);
    }
    let f0 = view.read_with(cx, |v, _| v.fx.frames());
    for _ in 0..20 {
        wait(cx, w, &view, 500);
    }
    assert_eq!(view.read_with(cx, |v, _| v.fx.frames()) - f0, 0, "no frame at rest");
    of(cx, &view, 3);
}

/// Find against the 144 Hz budget (6.94 ms a frame) on 5,000 messages at
/// 1920 × 1080, timed on the UI thread in the test kit (its text system is
/// the test platform's, not the platform's shaping: what is measured is
/// what find adds to a frame). A query typed a key at a time: each key's
/// handling on the UI thread (its requery), its search (the test executor
/// runs the background on this thread: the search's own time, all its
/// parts), then its frame. Then the list scrolled 40 px a frame for 300
/// frames from the end, find closed, then open on a word on every row
/// (every match on screen lit). On a quiet machine:
/// `cargo test --release -p synaps-desktop -- --ignored find_bench --nocapture`.
#[gpui_kit::test]
#[ignore = "a bench: run by hand, in release"]
fn find_bench(cx: &mut TestAppContext) {
    use std::time::{Duration, Instant};
    let (w, view) = idle(cx);
    VisualTestContext::from_window(w, cx).simulate_resize(gpui_kit::size(px(1920.), px(1080.)));
    land(cx, w, &view, huge(5000));
    settle(cx, w, 8);
    let ms = |d: Duration| d.as_secs_f64() * 1e3;
    let line = |what: &str, v: &mut Vec<Duration>| {
        v.sort();
        let n = v.len();
        let over = v.iter().filter(|d| ms(**d) > 1000. / 144.).count();
        println!(
            "find_bench {what}: {n}: p50 {:.3} ms, p95 {:.3} ms, max {:.3} ms; over 6.94 ms: {over}",
            ms(v[n / 2]),
            ms(v[n * 95 / 100]),
            ms(v[n - 1])
        );
    };
    let frame = |cx: &mut TestAppContext| {
        let t = Instant::now();
        cx.update_window(w, |_, window, cx| window.simulate_next_frame(cx)).expect("the window");
        let d = t.elapsed();
        cx.run_until_parked();
        d
    };
    let scroll = |cx: &mut TestAppContext| -> Vec<Duration> {
        view.update(cx, |v, cx| {
            v.panes.cur.list.scroll_to_end();
            cx.notify();
        });
        settle(cx, w, 8);
        (0..300)
            .map(|_| {
                view.update(cx, |v, cx| {
                    v.panes.cur.list.scroll_by(px(-40.));
                    cx.notify();
                });
                frame(cx)
            })
            .collect()
    };
    line("scroll, find closed, frames", &mut scroll(cx));
    press(cx, w, find_key());
    settle(cx, w, 8);
    let typed = "quick brown fox";
    let input = view.read_with(cx, |v, _| v.panes.cur.search.input.clone()).expect("the bar's field");
    // Paired, key to frame: real keys into the same field, the same
    // transcript, focus and frames; (a) the field's change searching nothing
    // (no find), (b) find's requery (its search held, as it runs off the UI
    // thread), then its landings and the frame after. Four rounds of the
    // phrase (60 keys) each, the field emptied between.
    let empty = |cx: &mut TestAppContext| {
        view.update(cx, |v, _| v.panes.cur.search.mute = true);
        cx.update_window(w, |_, window, cx| input.update(cx, |i, cx| i.set_value("", window, cx))).expect("the window");
        view.update(cx, |v, cx| v.find_requery(cx));
        cx.run_until_parked();
        settle(cx, w, 8);
    };
    fn key(cx: &mut TestAppContext, w: AnyWindowHandle, c: char) {
        let k = if c == ' ' { "space".to_string() } else { c.to_string() };
        let ks = gpui_kit::Keystroke::parse_with_os(&k, cx.update(|cx| cx.platform_info().os)).expect("a key");
        cx.dispatch_keystroke(w, ks);
    }
    let (mut bare, mut with, mut land_frames) = (Vec::new(), Vec::new(), Vec::new());
    for _ in 0..4 {
        empty(cx);
        for c in typed.chars() {
            let t = Instant::now();
            key(cx, w, c);
            cx.update_window(w, |_, window, cx| window.simulate_next_frame(cx)).expect("the window");
            bare.push(t.elapsed());
            cx.run_until_parked();
        }
    }
    for _ in 0..4 {
        empty(cx);
        view.update(cx, |v, _| v.panes.cur.search.mute = false);
        for c in typed.chars() {
            let tx = gate(cx, &view);
            let t = Instant::now();
            key(cx, w, c);
            cx.update_window(w, |_, window, cx| window.simulate_next_frame(cx)).expect("the window");
            with.push(t.elapsed());
            drop(tx);
            cx.run_until_parked();
            land_frames.push(frame(cx));
        }
        view.update(cx, |v, _| v.panes.cur.search.gate = None);
    }
    println!("find_bench paired typed {typed:?}: {}", count(cx, &view));
    line("paired: a real key to its frame, no find (the field alone)", &mut bare);
    line("paired: a real key to its frame, find (its search held: off the UI thread)", &mut with);
    line("paired: find's landings' frame after each key", &mut land_frames);
    empty(cx);
    view.update(cx, |v, _| v.panes.cur.search.mute = false);
    let (mut keys, mut requeries, mut searches, mut landings, mut alone, mut frames) =
        (Vec::new(), Vec::new(), Vec::new(), Vec::new(), Vec::new(), Vec::new());
    for k in 1..=typed.len() {
        // The key on the UI thread: the field's text and its requery, as
        // the field's change runs it (`set_value` emits no change; the
        // search is spawned, not run: the test executor runs it when parked).
        let t = Instant::now();
        let own = cx
            .update_window(w, |_, window, cx| {
                input.update(cx, |i, cx| i.set_value(typed[..k].to_string(), window, cx));
                view.update(cx, |v, cx| {
                    let t = Instant::now();
                    v.find_requery(cx);
                    t.elapsed()
                })
            })
            .expect("the window");
        keys.push(t.elapsed());
        requeries.push(own);
        // Its search and its parts' landings (the landings on the UI thread
        // in the app, timed where they run).
        let landed = |cx: &mut TestAppContext| view.read_with(cx, |v, _| v.panes.cur.search.landed);
        let (t, l0) = (Instant::now(), landed(cx));
        cx.run_until_parked();
        searches.push(t.elapsed());
        landings.push(landed(cx) - l0);
        // The search alone, as the background runs it: every entry.
        let (m, corpus) = view.read_with(cx, |v, _| (v.panes.cur.search.query.matcher().cloned(), v.panes.cur.search.corpus.clone()));
        let m = m.expect("a query");
        let t = Instant::now();
        let mut out = Vec::new();
        let no = std::sync::atomic::AtomicBool::new(false);
        let budget = crate::find::Budget::new(&no);
        for e in &corpus {
            crate::find::search_entry(&m, e, &mut out, usize::MAX, &budget);
        }
        alone.push(t.elapsed());
        frames.push(frame(cx));
        settle(cx, w, 8);
    }
    println!("find_bench typed {typed:?}: {}", count(cx, &view));
    line("typing, a key on the UI thread (the field's text, its requery, the effects after)", &mut keys);
    line("typing, a key's requery alone (UI thread)", &mut requeries);
    line("typing, a key's search and its landings (test executor: one thread)", &mut searches);
    line("typing, a key's landings alone (UI thread)", &mut landings);
    line("typing, the search alone over 5,000 messages (the background's work)", &mut alone);
    line("typing, a key's frame", &mut frames);
    query(cx, w, &view, "quick");
    println!("find_bench lit {:?}: {}", "quick", count(cx, &view));
    line("scroll, every row lit, frames", &mut scroll(cx));
}

// Round 2 (Shady #157 R1): lifetimes, stale matches, the query's cost, the
// bound's coverage, markdown reveals, the bar's place.

/// The pane's searches from now on wait on a gate: each part one message,
/// every part once the sender goes.
fn gate(cx: &mut TestAppContext, view: &Entity<AppView>) -> async_channel::Sender<()> {
    let (tx, rx) = async_channel::unbounded();
    view.update(cx, |v, _| v.panes.cur.search.gate = Some(rx));
    tx
}

/// `text` set as the query and searched for, the key's own work only: no
/// part of the search has run, no frame drawn.
fn typed(cx: &mut TestAppContext, w: AnyWindowHandle, view: &Entity<AppView>, text: &str) {
    cx.update_window(w, |_, window, cx| {
        view.update(cx, |v, cx| {
            let i = v.panes.cur.search.input.clone().expect("the field");
            i.update(cx, |i, cx| i.set_value(text.to_string(), window, cx));
            v.find_requery(cx);
        })
    })
    .expect("the window");
}

/// A search still running when its list goes (another session shown,
/// before any frame): retired there and then. Its parts, let through
/// after, touch nothing in the list shown now: no match made current
/// there, nothing opened, no scroll.
#[gpui_kit::test]
fn a_list_left_retires_its_search(cx: &mut TestAppContext) {
    let (w, view) = idle(cx);
    press(cx, w, find_key());
    let tx = gate(cx, &view);
    typed(cx, w, &view, "cpu_ticks");
    let cancel = view.read_with(cx, |v, _| v.panes.cur.search.job_cancel()).expect("its parts held");
    // The next list's search held too, till the end.
    let _next = gate(cx, &view);
    let (client, retired) = view.update(cx, |v, _| {
        let c = v.client.take();
        let open = crate::app::Open::Attach { session_id: crate::demo::SID.into(), fallback: None, open: false };
        v.open_tab(open, crate::tabs::Place::Current);
        (c, cancel.load(std::sync::atomic::Ordering::Relaxed))
    });
    assert!(retired, "retired with its list, there and then (before any frame)");
    cx.run_until_parked();
    view.update(cx, |v, _| v.client = client);
    let state = |cx: &mut TestAppContext| {
        view.read_with(cx, |v, _| {
            (
                v.panes.cur.list.logical_scroll_top(),
                v.panes.cur.list.is_following_tail(),
                v.panes.cur.search.forced,
                v.panes.cur.open_runs.len(),
            )
        })
    };
    let before = state(cx);
    drop(tx);
    cx.run_until_parked();
    assert_eq!(current(cx, &view), None, "no match of the old list made current in this one");
    assert_eq!(state(cx), before, "nothing opened, no scroll");
}

/// The fence alone (every path retires its search first, so this is the
/// second line): a search kept running past its list, as a path that forgot
/// to retire it would leave it, lands nothing in the list shown now. Its
/// end would have dropped that list's own search.
#[gpui_kit::test]
fn a_search_kept_past_its_list_lands_nothing_there(cx: &mut TestAppContext) {
    let (w, view) = idle(cx);
    press(cx, w, find_key());
    let old = gate(cx, &view);
    typed(cx, w, &view, "cpu_ticks");
    let kept = view.update(cx, |v, _| v.panes.cur.search.take_job()).expect("its search in flight");
    let next = gate(cx, &view);
    let client = view.update(cx, |v, _| {
        let c = v.client.take();
        let open = crate::app::Open::Attach { session_id: crate::demo::SID.into(), fallback: None, open: false };
        v.open_tab(open, crate::tabs::Place::Current);
        c
    });
    cx.run_until_parked();
    view.update(cx, |v, _| v.client = client);
    assert!(view.read_with(cx, |v, _| v.panes.cur.search.searching()), "this list's own search, held");
    drop(old);
    cx.run_until_parked();
    assert!(view.read_with(cx, |v, _| v.panes.cur.search.searching()), "the kept search's end ended nothing here");
    assert_eq!(current(cx, &view), None, "no match of the old list made current in this one");
    drop(next);
    cx.run_until_parked();
    assert!(!view.read_with(cx, |v, _| v.panes.cur.search.searching()), "this list's search done");
    drop(kept);
}

/// Nine panes (every id in use) at 1920 × 1080, a 3 × 3 grid, each
/// showing the session.
pub(super) fn nine(cx: &mut TestAppContext, w: AnyWindowHandle, view: &Entity<AppView>) {
    use crate::split::Side;
    VisualTestContext::from_window(w, cx).simulate_resize(gpui_kit::size(px(1920.), px(1080.)));
    view.update(cx, |v, cx| {
        v.app_settings.split = true;
        cx.notify();
    });
    settle(cx, w, 8);
    let session = view.read_with(cx, |v, _| v.model.tabs.current().and_then(|t| Some((t.session.clone()?, t.label.clone()))));
    let split = |cx: &mut TestAppContext, at: crate::pane::PaneId, side: Side| -> crate::pane::PaneId {
        let new = cx
            .update_window(w, |_, window, cx| view.update(cx, |v, cx| v.split_at(at, Some(side), session.clone(), window, cx)))
            .expect("the window")
            .expect("it split");
        wait(cx, w, view, 1000);
        new
    };
    let a = view.read_with(cx, |v, _| v.panes.focused);
    let b = split(cx, a, Side::Right);
    let c = split(cx, b, Side::Right);
    for top in [a, b, c] {
        let mid = split(cx, top, Side::Down);
        split(cx, mid, Side::Down);
    }
    assert_eq!(view.read_with(cx, |v, _| v.panes.len()), crate::pane::PANES_MAX, "every id in use");
}

/// A pane closes while its search runs, and a split takes its id before
/// the closed one is gone (every other id in use). The closed pane's parts
/// never land in the new pane: its own search runs on, and lands.
#[gpui_kit::test]
fn a_closed_panes_search_never_lands_in_the_pane_given_its_id(cx: &mut TestAppContext) {
    let (w, view) = idle(cx);
    nine(cx, w, &view);
    let last = view.read_with(cx, |v, _| v.panes.focused);
    press(cx, w, find_key());
    let old = gate(cx, &view);
    typed(cx, w, &view, "cpu_ticks");
    let cancel = view.read_with(cx, |v, _| v.panes.cur.search.job_cancel()).expect("its parts held");
    let fence = view.read_with(cx, |v, _| v.panes.cur.search.fence());
    let (tx, rx) = async_channel::unbounded::<()>();
    let (reused, retired) = cx
        .update_window(w, |_, window, cx| {
            view.update(cx, |v, cx| {
                v.in_pane(last, |v| v.close_pane());
                let retired = cancel.load(std::sync::atomic::Ordering::Relaxed);
                v.split_pane(None, window, cx);
                let id = v.panes.focused;
                v.in_pane(id, |v| {
                    v.panes.cur.search.gate = Some(rx);
                    v.find_open(window, cx);
                    let i = v.panes.cur.search.input.clone().expect("the field");
                    i.update(cx, |i, cx| i.set_value("cpu_ticks", window, cx));
                    v.find_requery(cx);
                });
                (id, retired)
            })
        })
        .expect("the window");
    assert_eq!(reused, last, "the new pane has the closed one's id");
    assert!(retired, "the closed pane's search retired as it closed");
    let (token, job_gen, list_gen) = fence;
    let owned = view.read_with(cx, |v, _| v.panes.get(last).is_some_and(|p| p.search.owns(token, job_gen, list_gen)));
    assert!(!owned, "the new pane's find is not the closed one's: none of its callbacks acts there");
    let held = |cx: &mut TestAppContext| view.read_with(cx, |v, _| v.panes.get(last).is_some_and(|p| p.search.searching()));
    assert!(held(cx), "the new pane's search held");
    // The closed pane's parts go first, the new pane's still held.
    drop(old);
    cx.run_until_parked();
    assert!(held(cx), "the new pane's search runs on");
    drop(tx);
    cx.run_until_parked();
    assert!(!held(cx), "and lands");
}

/// A streaming reply ending in `foo`, whole word: one match. `bar` streams
/// on: it is `foobar` now, and until it is searched again nothing shows the
/// old match (no count, no light).
#[gpui_kit::test]
fn a_changed_entry_shows_no_match_it_no_longer_has(cx: &mut TestAppContext) {
    let (w, view) = idle(cx);
    let id = stream(cx, w, &view, "the word foo");
    press(cx, w, find_key());
    view.update(cx, |v, cx| v.find_flip(crate::find::Toggle::Word, cx));
    query(cx, w, &view, "foo");
    assert_eq!(total(cx, &view), 1);
    heard(cx, w, &view, vec![llm(json!({"kind": "llm", "llm": "text", "text": "bar"}))]);
    assert_eq!(total(cx, &view), 0, "the old match not counted");
    assert_eq!(lit(cx, &view, id), vec![], "nor lit");
    wait(cx, w, &view, 400);
    assert_eq!(count(cx, &view), "No results");
}

/// The same, the search's part for `foo` held until `bar` has streamed: it
/// is of the old text, and lands on nothing.
#[gpui_kit::test]
fn a_part_for_an_entry_that_changed_since_lands_on_nothing(cx: &mut TestAppContext) {
    let (w, view) = idle(cx);
    let id = stream(cx, w, &view, "the word foo");
    press(cx, w, find_key());
    view.update(cx, |v, cx| v.find_flip(crate::find::Toggle::Word, cx));
    let tx = gate(cx, &view);
    typed(cx, w, &view, "foo");
    heard(cx, w, &view, vec![llm(json!({"kind": "llm", "llm": "text", "text": "bar"}))]);
    drop(tx);
    cx.run_until_parked();
    assert_eq!(total(cx, &view), 0, "the part for the old text counts nothing");
    assert_eq!(lit(cx, &view, id), vec![], "lights nothing");
    assert_eq!(current(cx, &view), None, "and makes nothing current");
}

/// What item `id`'s body has lit.
fn lit(cx: &mut TestAppContext, view: &Entity<AppView>, id: u64) -> Vec<(std::ops::Range<usize>, bool)> {
    view.read_with(cx, |v, _| v.panes.cur.search.marks_id(id).map(|m| m.of(crate::find::Slot::Body)).unwrap_or_default())
}

/// A turn streaming `text`: its reply's item id.
fn stream(cx: &mut TestAppContext, w: AnyWindowHandle, view: &Entity<AppView>, text: &str) -> u64 {
    heard(
        cx,
        w,
        view,
        vec![
            json!({"ev": "turn_started", "turn_baseline": 40, "trigger": "user", "user_text": "go"}),
            llm(json!({"kind": "llm", "llm": "response_start"})),
            llm(json!({"kind": "llm", "llm": "text", "text": text})),
        ],
    );
    view.read_with(cx, |v, _| v.model.lives[v.panes.cur.live].shown().items().last().map(|i| i.id).expect("the reply"))
}

/// A query past the bound is refused before it is read as a pattern (no
/// search); a regex compiles off the UI thread (not as its key is
/// handled); one nested past the parser's limit is said quietly.
#[gpui_kit::test]
fn an_overlong_query_is_refused_and_a_regex_compiles_off_the_ui_thread(cx: &mut TestAppContext) {
    let (w, view) = idle(cx);
    press(cx, w, find_key());
    let jobs = |cx: &mut TestAppContext| view.read_with(cx, |v, _| v.panes.cur.search.jobs);
    let j0 = jobs(cx);
    typed(cx, w, &view, &"cpu ".repeat(1100));
    cx.run_until_parked();
    assert_eq!(count(cx, &view), "Query too long");
    assert_eq!(jobs(cx), j0, "no search");
    view.update(cx, |v, cx| v.find_flip(crate::find::Toggle::Regex, cx));
    typed(cx, w, &view, "cpu_t[a-z]+");
    let now = view.read_with(cx, |v, _| matches!(v.panes.cur.search.query, crate::find::Query::Ok(_) | crate::find::Query::Bad(_)));
    assert!(!now, "not compiled as the key is handled");
    cx.run_until_parked();
    settle(cx, w, 8);
    of(cx, &view, 3);
    typed(cx, w, &view, &format!("{}a{}", "(".repeat(300), ")".repeat(300)));
    cx.run_until_parked();
    assert_eq!(count(cx, &view), "Invalid regex");
}

/// A search cancelled inside one long entry stops there, not once the
/// entry is done: the regex crate's quadratic case (every match a word
/// character touches, so whole word rejects it and the search goes on one
/// character later), 400,000 characters on one line.
#[test]
fn a_search_cancelled_inside_a_long_entry_stops_there() {
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
    use std::time::Duration;
    let text: gpui_kit::SharedString = "A".repeat(400_000).into();
    let e = std::sync::Arc::new(crate::find::Entry { id: 1, fields: vec![(crate::find::Slot::Body, text)], skip: None });
    let opts = crate::find::Opts { case: false, word: true, regex: true };
    let crate::find::Query::Ok(m) = crate::find::compile("(?-i:.*[^A-Z]|[A-Z])", opts) else { panic!("compiles") };
    let cancel = std::sync::Arc::new(AtomicBool::new(false));
    let (tx, rx) = std::sync::mpsc::channel();
    let stop = cancel.clone();
    std::thread::spawn(move || {
        let work: Vec<crate::find_view::Work> = vec![(0, e, None)];
        let (mut at, mut room, read) = (0, crate::find::MAX_HITS, AtomicUsize::new(0));
        let budget = crate::find::Budget::new(&stop);
        let b = crate::find_view::chunk(&m, &work, &mut at, &mut room, &budget, &read);
        let _ = tx.send(b.done);
    });
    std::thread::sleep(Duration::from_millis(50));
    cancel.store(true, Ordering::Relaxed);
    assert!(rx.recv_timeout(Duration::from_secs(3)).is_ok(), "still searching 3 s after the cancel");
}

/// 10,001 matches in one message, one more in the next: the search stops at
/// the bound, the next unsearched. The first loses its matches: the second
/// is searched now there is room, as a whole search finds it.
#[gpui_kit::test]
fn matches_freed_under_the_bound_are_found_where_the_search_stopped(cx: &mut TestAppContext) {
    let (w, view) = idle(cx);
    land(
        cx,
        w,
        &view,
        vec![
            json!({"role": "user", "content": "qq ".repeat(10_001)}),
            json!({"role": "assistant", "content": [{"type": "text", "text": "one more qq at the end"}]}),
        ],
    );
    from_top(cx, w, &view);
    press(cx, w, find_key());
    query(cx, w, &view, "qq");
    assert!(count(cx, &view).ends_with("of 10000+"), "{}", count(cx, &view));
    let ix = view.read_with(cx, |v, _| {
        v.model.lives[v.panes.cur.live].shown().items().iter().position(|i| i.text.starts_with("qq qq")).expect("the message")
    });
    view.update(cx, |v, cx| {
        v.panes.cur.rows[ix].text = "nothing to see".into();
        v.panes.cur.search.dirty_from(ix);
        cx.notify();
    });
    wait(cx, w, &view, 400);
    assert_eq!(total(cx, &view), 1, "the next message's match, searched now: {}", count(cx, &view));
    assert!(!view.read_with(cx, |v, _| v.panes.cur.search.hits.capped), "under the bound");
    query(cx, w, &view, "qq");
    assert_eq!(total(cx, &view), 1, "as a whole search finds");
    // And back over the bound: as a whole search finds.
    let capped = |cx: &mut TestAppContext| view.read_with(cx, |v, _| (v.panes.cur.search.hits.total, v.panes.cur.search.hits.capped));
    view.update(cx, |v, cx| {
        v.panes.cur.rows[ix].text = "qq ".repeat(10_001).into();
        v.panes.cur.search.dirty_from(ix);
        cx.notify();
    });
    wait(cx, w, &view, 400);
    let grown = capped(cx);
    assert_eq!(grown, (crate::find::MAX_HITS, true), "over the bound again");
    query(cx, w, &view, "qq");
    assert_eq!(capped(cx), grown, "as a whole search finds");
}

/// A reply of `n` paragraphs, one line each, `marker` in paragraph `at`.
fn tall(n: usize, at: usize) -> String {
    (0..n)
        .map(|k| if k == at { "paragraph with the zebra marker".to_string() } else { format!("paragraph {k} of the tall answer") })
        .collect::<Vec<_>>()
        .join("\n\n")
}

/// A reply of `n` one-line paragraphs, `zebra marker` in paragraph `at`,
/// landed (its row arrived, at its height): its item id and display row.
fn tall_reply(cx: &mut TestAppContext, w: AnyWindowHandle, view: &Entity<AppView>, n: usize, at: usize) -> (u64, usize) {
    land(cx, w, view, vec![json!({"role": "assistant", "content": [{"type": "text", "text": tall(n, at)}]})]);
    play(cx, w, view);
    view.read_with(cx, |v, _| {
        let id = v.model.lives[v.panes.cur.live].shown().items().last().expect("an item").id;
        let ix = v.panes.cur.disp.iter().position(|d| d.id == id && !matches!(d.kind, Kind::Summary { .. } | Kind::Day)).expect("its row");
        (id, ix)
    })
}

/// The list at `offset` into row `ix`, not following the tail.
fn scroll_into(cx: &mut TestAppContext, w: AnyWindowHandle, view: &Entity<AppView>, ix: usize, offset: f32) {
    view.update(cx, |v, cx| {
        v.panes.cur.list.pause_following_tail();
        v.panes.cur.list.scroll_to(ListOffset { item_ix: ix, offset_in_item: px(offset) });
        cx.notify();
    });
    settle(cx, w, 8);
}

/// Row `ix`'s height as drawn.
fn row_h(cx: &mut TestAppContext, view: &Entity<AppView>, ix: usize) -> f32 {
    view.read_with(cx, |v, _| v.panes.cur.list.bounds_for_item(ix).map(|b| f32::from(b.size.height))).expect("drawn")
}

/// Where paragraph `k` of `n` of row `ix` is drawn (its middle, window y),
/// read off the row's bounds under its gap (its paragraphs are alike).
fn paragraph_y(cx: &mut TestAppContext, view: &Entity<AppView>, ix: usize, k: usize, n: usize) -> Option<f32> {
    view.read_with(cx, |v, cx| {
        let b = v.panes.cur.list.bounds_for_item(ix)?;
        let gap = crate::turns::gap_of(v.panes.cur.disp[ix].gap, &crate::theme::metrics(cx));
        Some(f32::from(b.top()) + gap + (f32::from(b.size.height) - gap) * (k as f32 + 0.5) / n as f32)
    })
}

fn viewport(cx: &mut TestAppContext, view: &Entity<AppView>) -> (f32, f32) {
    view.read_with(cx, |v, _| {
        let vb = v.panes.cur.list.viewport_bounds();
        (f32::from(vb.top()), f32::from(vb.bottom()))
    })
}

/// A tall markdown reply whose top is on screen, its match far down: find
/// shows it, then Esc. Its view is left asking to show the match (as a
/// reveal find handed over and gave up would be: the kit carries one out
/// over the frames after, and has no cancel). Nothing scrolls: a view's own
/// reveal never reaches the list.
#[gpui_kit::test]
fn a_markdown_reveal_never_outlives_its_match(cx: &mut TestAppContext) {
    let (w, view) = idle(cx);
    let (id, ix) = tall_reply(cx, w, &view, 60, 55);
    press(cx, w, find_key());
    query(cx, w, &view, "zebra marker");
    assert!(current(cx, &view).is_some(), "the match current");
    cx.update_window(w, |_, window, cx| view.update(cx, |v, cx| v.find_close(window, cx))).expect("the window");
    settle(cx, w, 8);
    scroll_into(cx, w, &view, ix, 0.);
    let at = top(cx, &view);
    assert_eq!(at.item_ix, ix, "the reply's top on screen");
    let md = view.read_with(cx, |v, _| v.panes.cur.texts.borrow().view_of(id)).expect("its view");
    let asked = md.update(cx, |v, cx| {
        let rendered = v.rendered_text();
        let start = rendered.source().find("zebra marker").expect("the match");
        let r = rendered.range_for_source(start..start + 12).expect("its range");
        v.reveal_range(r, cx).is_ok()
    });
    assert!(asked, "the view asks");
    settle(cx, w, 8);
    wait(cx, w, &view, 1200);
    assert_eq!(top(cx, &view), at, "no scroll");
}

/// A match in the middle of a reply too long to parse at once (over 4 KiB)
/// whose row is off screen, its view gone: its row comes into view and its
/// parse lands after; the match's line is shown then.
#[gpui_kit::test]
fn a_markdown_match_is_shown_once_its_parse_lands(cx: &mut TestAppContext) {
    let (w, view) = idle(cx);
    let (id, ix) = tall_reply(cx, w, &view, 240, 120);
    scroll_into(cx, w, &view, 0, 0.);
    // Its view gone, as a row far off screen's goes.
    view.update(cx, |v, _| v.panes.cur.texts.borrow_mut().clear());
    assert!(view.read_with(cx, |v, _| v.panes.cur.texts.borrow().view_of(id).is_none()), "no view");
    assert!(!on_screen(cx, &view, id), "off screen");
    press(cx, w, find_key());
    typed(cx, w, &view, "zebra marker");
    cx.run_until_parked();
    // Its row in view, its parse pending; then it lands.
    cx.update_window(w, |_, window, cx| window.simulate_next_frame(cx)).expect("the window");
    cx.run_until_parked();
    settle(cx, w, 8);
    wait(cx, w, &view, 300);
    let (lo, hi) = viewport(cx, &view);
    let y = paragraph_y(cx, &view, ix, 120, 240).expect("the row on screen");
    assert!(lo <= y && y <= hi, "the match's line shown: {y} in {lo}..{hi}");
}

/// The same, frame by frame, the parse held (the test kit runs it only
/// when parked): once the row is drawn, its parse pending, find asks for no
/// frame; the view's notify, when the parse lands, draws the one that shows
/// the match.
#[gpui_kit::test]
fn a_markdown_match_waits_for_its_parse_asking_no_frame(cx: &mut TestAppContext) {
    let (w, view) = idle(cx);
    let (id, ix) = tall_reply(cx, w, &view, 240, 120);
    scroll_into(cx, w, &view, 0, 0.);
    view.update(cx, |v, _| v.panes.cur.texts.borrow_mut().clear());
    press(cx, w, find_key());
    typed(cx, w, &view, "zebra marker");
    cx.run_until_parked();
    // A long row: its plan made off the frame first, its source drawn
    // meanwhile; landed, its view is made as it is drawn.
    cx.update_window(w, |_, window, cx| window.simulate_next_frame(cx)).expect("the window");
    let pending = Some(crate::render_policy::Plan::Text(crate::render_policy::Why::Pending));
    assert_eq!(view.read_with(cx, |v, _| v.panes.cur.texts.borrow().plan_of(id).cloned()), pending, "its plan off the frame");
    cx.run_until_parked();
    let mut asked = 0;
    for _ in 0..8 {
        if cx.update_window(w, |_, window, cx| window.simulate_next_frame(cx)).expect("the window") == 0 {
            break;
        }
        asked += 1;
    }
    assert!(view.read_with(cx, |v, _| v.panes.cur.texts.borrow().view_of(id).is_some()), "its row drawn, its view made");
    assert!(asked < 8, "no frame asked while the parse is pending: {asked} in a row");
    cx.run_until_parked();
    settle(cx, w, 8);
    wait(cx, w, &view, 300);
    let (lo, hi) = viewport(cx, &view);
    let y = paragraph_y(cx, &view, ix, 120, 240).expect("the row on screen");
    assert!(lo <= y && y <= hi, "the match's line shown: {y} in {lo}..{hi}");
}

/// A match in a markdown reply above the view: shown below the bar, never
/// under it.
#[gpui_kit::test]
fn a_revealed_markdown_match_clears_the_bar(cx: &mut TestAppContext) {
    let (w, view) = idle(cx);
    let (_, ix) = tall_reply(cx, w, &view, 60, 20);
    scroll_into(cx, w, &view, ix, 0.);
    // Paragraph 45 at the view's top: the match above it.
    let h = row_h(cx, &view, ix);
    scroll_into(cx, w, &view, ix, h * 45. / 60.);
    press(cx, w, find_key());
    query(cx, w, &view, "zebra marker");
    wait(cx, w, &view, 300);
    let bar = VisualTestContext::from_window(w, cx).debug_bounds("find-bar 0").expect("the bar");
    let (_, hi) = viewport(cx, &view);
    let y = paragraph_y(cx, &view, ix, 20, 60).expect("the row on screen");
    assert!(y > f32::from(bar.bottom()) && y < hi, "shown below the bar: {y}, the bar to {:?}", bar.bottom());
}

/// The same in a pane wide enough for the labels to hang in the gutter: no
/// sticky label at the view's top keeps the line down, the bar's own
/// clearance does.
#[gpui_kit::test]
fn a_revealed_match_clears_the_bar_with_the_labels_hung(cx: &mut TestAppContext) {
    let (w, view) = idle(cx);
    VisualTestContext::from_window(w, cx).simulate_resize(gpui_kit::size(px(1920.), px(1080.)));
    settle(cx, w, 8);
    assert!(view.read_with(cx, |v, _| v.panes.cur.layout.hang), "the labels hung");
    let (_, ix) = tall_reply(cx, w, &view, 60, 20);
    scroll_into(cx, w, &view, ix, 0.);
    let h = row_h(cx, &view, ix);
    scroll_into(cx, w, &view, ix, h * 45. / 60.);
    press(cx, w, find_key());
    query(cx, w, &view, "zebra marker");
    wait(cx, w, &view, 300);
    let bar = VisualTestContext::from_window(w, cx).debug_bounds("find-bar 0").expect("the bar");
    let (_, hi) = viewport(cx, &view);
    let y = paragraph_y(cx, &view, ix, 20, 60).expect("the row on screen");
    assert!(y > f32::from(bar.bottom()) && y < hi, "shown below the bar: {y}, the bar to {:?}", bar.bottom());
}

/// A part let through after its entry changed, with no frame between the
/// change and the landing (the landing takes what changed first): the old
/// match is never made current, and nothing scrolls to it.
#[gpui_kit::test]
fn a_landing_takes_what_changed_before_it_reads(cx: &mut TestAppContext) {
    let (w, view) = idle(cx);
    let mut msgs = vec![json!({"role": "user", "content": "an old zebra note"})];
    msgs.extend((0..40).map(|k| json!({"role": "assistant", "content": [{"type": "text", "text": format!("filler {k}")}]})));
    land(cx, w, &view, msgs);
    settle(cx, w, 8);
    let ix = view.read_with(cx, |v, _| {
        v.model.lives[v.panes.cur.live].shown().items().iter().position(|i| i.text.contains("old zebra")).expect("the message")
    });
    press(cx, w, find_key());
    let tx = gate(cx, &view);
    typed(cx, w, &view, "zebra");
    // The query compiled and landed (a frame drawn); the part held.
    cx.run_until_parked();
    let at = top(cx, &view);
    assert!(at.item_ix > ix, "the message above the view");
    // No notify: no frame (the test kit draws a window only when dirty).
    view.update(cx, |v, _| {
        v.panes.cur.rows[ix].text = "an old horse note".into();
        v.panes.cur.search.dirty_from(ix);
    });
    drop(tx);
    cx.run_until_parked();
    settle(cx, w, 8);
    assert_eq!(current(cx, &view), None, "the old match never current");
    assert_eq!(top(cx, &view), at, "nothing scrolled to it");
}

/// The bar leaves the rows' times uncovered: in a pane too narrow for
/// the labels to hang (each time at its row's right end), it ends left of
/// the column's times.
#[gpui_kit::test]
fn the_bar_leaves_the_rows_times_uncovered(cx: &mut TestAppContext) {
    let (w, view) = idle(cx);
    VisualTestContext::from_window(w, cx).simulate_resize(gpui_kit::size(px(900.), px(800.)));
    settle(cx, w, 8);
    assert!(!view.read_with(cx, |v, _| v.panes.cur.layout.hang), "the times at the rows' right ends");
    press(cx, w, find_key());
    let bar = VisualTestContext::from_window(w, cx).debug_bounds("find-bar 0").expect("the bar");
    let (right, time) = view.read_with(cx, |v, cx| {
        let vb = v.panes.cur.list.viewport_bounds();
        let m = crate::theme::metrics(cx);
        (f32::from(vb.right()) - v.panes.cur.layout.right, crate::turns::text_w(5, m.meta * 0.6))
    });
    assert!(f32::from(bar.right()) <= right - time, "the bar ends at {:?}, the time starts at {}", bar.right(), right - time);
}

/// Item `id`'s place among the transcript's items (its row cache's).
fn item_of(cx: &mut TestAppContext, view: &Entity<AppView>, id: u64) -> usize {
    view.read_with(cx, |v, _| v.model.lives[v.panes.cur.live].shown().items().iter().position(|i| i.id == id).expect("the item"))
}

/// Item `id`'s row (its display index).
fn row_of(cx: &mut TestAppContext, view: &Entity<AppView>, id: u64) -> usize {
    view.read_with(cx, |v, _| {
        v.panes.cur.disp.iter().position(|d| d.id == id && !matches!(d.kind, Kind::Summary { .. } | Kind::Day)).expect("its row")
    })
}

/// `events` heard, and nothing run after: the frame their notify draws is
/// the only one, and what it spawns (a markdown view's parse of an append)
/// is still to run.
fn heard_held(cx: &mut TestAppContext, view: &Entity<AppView>, events: Vec<Value>) {
    let (seq, sid) = super::answer_tests::attachment(cx, view);
    view.update(cx, |v, cx| {
        let batch = events
            .into_iter()
            .map(|e| {
                let ev = synaps_client::protocol::decode_event(&e).expect("an event");
                synaps_client::Event::session(seq, sid.clone(), 0, ev, std::sync::Arc::new(e))
            })
            .collect();
        v.apply_batch(batch, cx);
    });
}

/// Tasks run one at a time until `done` (at most `max`): what a later one
/// would do (a markdown view's parse) is left to run.
fn tick_until(cx: &mut TestAppContext, max: usize, mut done: impl FnMut(&mut TestAppContext) -> bool) -> bool {
    for _ in 0..max {
        if done(cx) {
            return true;
        }
        if !cx.executor().tick() {
            break;
        }
    }
    done(cx)
}

/// R2-P2-01: a markdown reveal queued for the next frame (the view's parse
/// has the match), and before that frame the reply streams on: whole word
/// `foo` is `foobar` now, the match gone, the append's parse held. The
/// frame hands the view nothing: nothing scrolls, the tail is not let go;
/// and the search, once it lands, finds nothing there.
#[gpui_kit::test]
fn a_queued_markdown_reveal_dies_with_its_match(cx: &mut TestAppContext) {
    let (w, view) = idle(cx);
    let id = stream(cx, w, &view, &format!("{}\n\nthe last word is foo", tall(60, usize::MAX)));
    play(cx, w, &view);
    let ix = row_of(cx, &view, id);
    scroll_into(cx, w, &view, ix, 0.);
    press(cx, w, find_key());
    view.update(cx, |v, cx| v.find_flip(crate::find::Toggle::Word, cx));
    typed(cx, w, &view, "foo");
    let queued = |cx: &mut TestAppContext| view.read_with(cx, |v, _| v.panes.cur.search.md_queued());
    assert!(tick_until(cx, 400, queued), "the search landed, its match current, the view's reveal queued for the next frame");
    let at = top(cx, &view);
    let tail = view.read_with(cx, |v, _| v.panes.cur.list.is_following_tail());
    heard_held(cx, &view, vec![llm(json!({"kind": "llm", "llm": "text", "text": "bar"}))]);
    assert!(
        view.read_with(cx, |v, _| v.model.lives[v.panes.cur.live].shown().items().iter().any(|i| i.id == id && i.text.ends_with("foobar"))),
        "the reply grew"
    );
    // The frames after: no view left holding a reveal (it would ask for
    // frame after frame, its line's scroll caught and dropped).
    let mut asked = 0;
    for _ in 0..8 {
        if cx.update_window(w, |_, window, cx| window.simulate_next_frame(cx)).expect("the window") == 0 {
            break;
        }
        asked += 1;
    }
    assert!(asked < 8, "no view holds a reveal asking for frames: {asked} in a row");
    assert_eq!(top(cx, &view), at, "nothing scrolled for the match that went");
    assert_eq!(view.read_with(cx, |v, _| v.panes.cur.list.is_following_tail()), tail, "the tail as it was");
    assert!(!queued(cx), "no reveal left queued");
    cx.run_until_parked();
    settle(cx, w, 8);
    wait(cx, w, &view, 400);
    assert_eq!(total(cx, &view), 0, "foobar is no whole-word foo: {}", count(cx, &view));
    assert_eq!(lit(cx, &view, id), vec![], "nothing lit");
    assert_eq!(top(cx, &view), at, "and still nothing scrolled");
}

/// R2-P2-01, a row drawn as plain text: Enter goes to its match (to be
/// shown, the row's top above the view), and before the next frame the
/// row's text changes, the match gone. The frame's reveal scrolls to
/// nothing: the row stays where the reader had it.
#[gpui_kit::test]
fn a_reveal_of_a_match_gone_with_its_text_scrolls_nothing(cx: &mut TestAppContext) {
    let (w, view) = idle(cx);
    view.update(cx, |v, _| v.plain_rows = true);
    let (id, ix) = tall_reply(cx, w, &view, 60, 30);
    press(cx, w, find_key());
    query(cx, w, &view, "zebra marker");
    of(cx, &view, 1);
    let h = row_h(cx, &view, ix);
    scroll_into(cx, w, &view, ix, h * 0.45);
    let at = top(cx, &view);
    let item = item_of(cx, &view, id);
    cx.update_window(w, |_, window, cx| {
        view.update(cx, |v, cx| {
            v.find_step(false, window, cx);
            assert!(v.panes.cur.search.reveal.is_some(), "the match to be shown");
            v.panes.cur.rows[item].text = v.panes.cur.rows[item].text.replace("zebra marker", "zebre marker").into();
            v.panes.cur.search.dirty_from(item);
            cx.notify();
        })
    })
    .expect("the window");
    settle(cx, w, 8);
    assert_eq!(top(cx, &view), at, "nothing scrolled for the match that went");
    wait(cx, w, &view, 400);
    assert_eq!(count(cx, &view), "No results");
    assert_eq!(top(cx, &view), at, "and still nothing scrolled");
}

/// Shady R2 on R15: a reply already drawn (its parse landed) grows, off
/// screen, by a paragraph with the match. Enter goes to it: its row is
/// brought into view and measured by its old parse, the append's parse
/// still to land. Find waits for the parse quietly: no reveal handed to
/// the view, no frame asked; once the parse lands, the match is shown.
#[gpui_kit::test]
fn a_match_appended_to_a_parsed_reply_waits_for_its_parse_asking_no_frame(cx: &mut TestAppContext) {
    let (w, view) = idle(cx);
    land(
        cx,
        w,
        &view,
        (0..40).map(|k| json!({"role": "assistant", "content": [{"type": "text", "text": format!("filler {k}")}]})).collect(),
    );
    let id = stream(cx, w, &view, &tall(30, usize::MAX));
    play(cx, w, &view);
    assert!(view.read_with(cx, |v, _| v.panes.cur.texts.borrow().view_of(id).is_some()), "the reply drawn, its view made");
    scroll_into(cx, w, &view, 0, 0.);
    press(cx, w, find_key());
    query(cx, w, &view, "zebra marker");
    assert_eq!(count(cx, &view), "No results");
    heard(cx, w, &view, vec![llm(json!({"kind": "llm", "llm": "text", "text": "\n\nparagraph with the zebra marker"}))]);
    wait(cx, w, &view, 400);
    assert_eq!(total(cx, &view), 1, "the appended match found");
    let parsed = |cx: &mut TestAppContext| {
        view.read_with(cx, |v, cx| {
            v.panes.cur.texts.borrow().view_of(id).map(|t| t.read(cx).rendered_text().source().contains("zebra marker"))
        })
    };
    assert_eq!(parsed(cx), Some(false), "its view kept, its parse not of the append (its row off screen)");
    cx.update_window(w, |_, window, cx| view.update(cx, |v, cx| v.find_step(false, window, cx))).expect("the window");
    let ix = row_of(cx, &view, id);
    assert!(view.read_with(cx, |v, _| v.panes.cur.list.bounds_for_item(ix).is_some()), "its row brought in and measured");
    assert_eq!(parsed(cx), Some(false), "the append's parse to land");
    let mut asked = 0;
    for _ in 0..8 {
        assert!(!view.read_with(cx, |v, _| v.panes.cur.search.md_queued()), "no reveal handed to a parse without the match");
        if cx.update_window(w, |_, window, cx| window.simulate_next_frame(cx)).expect("the window") == 0 {
            break;
        }
        asked += 1;
    }
    assert!(asked < 8, "no frame asked while the parse is pending: {asked} in a row");
    cx.run_until_parked();
    settle(cx, w, 8);
    wait(cx, w, &view, 300);
    assert_eq!(parsed(cx), Some(true), "the parse landed");
    let (lo, hi) = viewport(cx, &view);
    let y = paragraph_y(cx, &view, ix, 30, 31).expect("the row on screen");
    assert!(lo <= y && y <= hi, "the match's line shown: {y} in {lo}..{hi}");
}

/// Whether the count says the bound.
fn capped(cx: &mut TestAppContext, view: &Entity<AppView>) -> bool {
    view.read_with(cx, |v, _| v.panes.cur.search.hits.capped)
}

/// `messages` landed and searched for `qq` from the top: the bound reached.
fn capped_at(cx: &mut TestAppContext, w: AnyWindowHandle, view: &Entity<AppView>, messages: Vec<Value>) {
    land(cx, w, view, messages);
    from_top(cx, w, view);
    press(cx, w, find_key());
    query(cx, w, view, "qq");
    assert!(count(cx, view).ends_with("of 10000+"), "{}", count(cx, view));
}

/// What a search typed anew finds: the count and whether it says the bound.
fn anew(cx: &mut TestAppContext, w: AnyWindowHandle, view: &Entity<AppView>) -> (usize, bool) {
    query(cx, w, view, "qq");
    (total(cx, view), capped(cx, view))
}

/// The id of the item whose text starts with `start`.
fn id_of(cx: &mut TestAppContext, view: &Entity<AppView>, start: &str) -> u64 {
    view.read_with(cx, |v, _| v.model.lives[v.panes.cur.live].shown().items().iter().find(|i| i.text.starts_with(start)).map(|i| i.id))
        .expect("the item")
}

/// Item `id`'s matches as counted.
fn found(cx: &mut TestAppContext, view: &Entity<AppView>, id: u64) -> usize {
    view.read_with(cx, |v, _| v.panes.cur.search.place(id).map_or(0, |e| v.panes.cur.search.hits.per[e].hits().len()))
}

/// Item `id`'s text, as its row has it, set to `text` (the entry changed).
fn retext(cx: &mut TestAppContext, view: &Entity<AppView>, id: u64, text: &str) {
    let ix = item_of(cx, view, id);
    view.update(cx, |v, cx| {
        v.panes.cur.rows[ix].text = text.to_string().into();
        v.panes.cur.search.dirty_from(ix);
        cx.notify();
    });
}

/// R2-P2-02: the bound reached inside an entry (B, two matches, the bound
/// filled by its first). A's matches go (its text changes); B, unchanged,
/// is searched again whole: its two, the count exact, as a search typed
/// anew finds.
#[gpui_kit::test]
fn the_entry_the_bound_stopped_in_is_searched_whole_when_room_comes(cx: &mut TestAppContext) {
    let (w, view) = idle(cx);
    capped_at(
        cx,
        w,
        &view,
        vec![
            json!({"role": "user", "content": "qq ".repeat(9_999)}),
            json!({"role": "assistant", "content": [{"type": "text", "text": "qq and qq"}]}),
        ],
    );
    let (a, b) = (id_of(cx, &view, "qq qq"), id_of(cx, &view, "qq and qq"));
    assert_eq!(found(cx, &view, b), 1, "B stopped in at its first");
    let tx = gate(cx, &view);
    retext(cx, &view, a, "nothing to see");
    wait(cx, w, &view, 400);
    // A searched again; B's search held: the count still says the bound.
    tx.try_send(()).expect("the gate");
    cx.run_until_parked();
    assert!(view.read_with(cx, |v, _| v.panes.cur.search.searching()), "B being searched");
    assert!(capped(cx, &view) && count(cx, &view).ends_with('+'), "a bound until B is searched: {}", count(cx, &view));
    assert_eq!(found(cx, &view, b), 1, "B's match found so far shown meanwhile");
    drop(tx);
    cx.run_until_parked();
    settle(cx, w, 8);
    assert_eq!(found(cx, &view, b), 2, "B searched whole: {}", count(cx, &view));
    assert_eq!((total(cx, &view), capped(cx, &view)), (2, false), "the count exact: {}", count(cx, &view));
    assert_eq!(anew(cx, w, &view), (2, false), "as a search typed anew finds");
}

/// The same with A gone (the history replaced without it): nothing changed
/// is left to search, and B is searched whole all the same; the count is
/// never left saying a bound it is under.
#[gpui_kit::test]
fn an_entry_gone_frees_the_bound_for_the_entry_it_stopped_in(cx: &mut TestAppContext) {
    let (w, view) = idle(cx);
    let (seq, sid) = super::answer_tests::attachment(cx, &view);
    let mut history = match crate::demo::attach(crate::demo::IDLE_CPU, seq).pop() {
        Some(synaps_client::Event::Attached { attached, .. }) => attached.conversation.api_messages.clone(),
        other => panic!("{other:?}"),
    };
    let b = json!({"role": "assistant", "content": [{"type": "text", "text": "qq and qq"}]});
    capped_at(cx, w, &view, vec![json!({"role": "user", "content": "qq ".repeat(9_999)}), b.clone()]);
    let (a, bid) = (id_of(cx, &view, "qq qq"), id_of(cx, &view, "qq and qq"));
    assert_eq!(found(cx, &view, bid), 1, "B stopped in at its first");
    history.push(b);
    let update = synaps_client::HistoryUpdate::Replace { messages: history };
    view.update(cx, |v, cx| {
        v.apply_batch(vec![synaps_client::Event::History { attach_seq: seq, session_id: sid, seq: 0, update, hashed: None }], cx)
    });
    cx.run_until_parked();
    settle(cx, w, 8);
    let items = view.read_with(cx, |v, _| v.model.lives[v.panes.cur.live].shown().items().iter().map(|i| i.id).collect::<Vec<_>>());
    assert!(!items.contains(&a) && items.contains(&bid), "A gone, B the same item");
    wait(cx, w, &view, 400);
    assert_eq!(found(cx, &view, bid), 2, "B searched whole: {}", count(cx, &view));
    assert_eq!((total(cx, &view), capped(cx, &view)), (2, false), "the count exact: {}", count(cx, &view));
    assert_eq!(anew(cx, w, &view), (2, false), "as a search typed anew finds");
}

/// The bound reached part way through a field of an entry of several (a
/// call: its title, its input, its output): once there is room, all of it
/// is searched, as a search typed anew finds.
#[gpui_kit::test]
fn a_call_the_bound_stopped_in_part_way_is_searched_whole(cx: &mut TestAppContext) {
    let (w, view) = idle(cx);
    capped_at(
        cx,
        w,
        &view,
        vec![
            json!({"role": "user", "content": "qq ".repeat(9_998)}),
            json!({"role": "assistant", "content": [{"type": "tool_use", "id": "toolu_q1", "name": "bash", "input": {"command": "echo qq qq qq"}}]}),
            json!({"role": "user", "content": [{"type": "tool_result", "tool_use_id": "toolu_q1", "content": "qq out, qq"}]}),
        ],
    );
    let (a, c) = (id_of(cx, &view, "qq qq"), call(cx, &view, "toolu_q1"));
    let fields = view.read_with(cx, |v, _| v.panes.cur.search.place(c).map(|e| v.panes.cur.search.corpus[e].fields.len()));
    assert!(fields.is_some_and(|n| n > 1), "the call has fields: {fields:?}");
    assert_eq!(found(cx, &view, c), 2, "the call stopped in at its second");
    retext(cx, &view, a, "nothing to see");
    wait(cx, w, &view, 400);
    let whole = found(cx, &view, c);
    assert!(whole > 2, "the call searched whole: {whole}");
    assert_eq!((total(cx, &view), capped(cx, &view)), (whole, false), "the count exact: {}", count(cx, &view));
    assert_eq!(anew(cx, w, &view), (whole, false), "as a search typed anew finds");
}

/// An entry the bound stopped in part way is no baseline: its text grown
/// (an append), it is searched again whole, not from its last line on with
/// the matches it was stopped at taken for all before it.
#[gpui_kit::test]
fn a_part_way_entry_is_searched_whole_when_it_grows(cx: &mut TestAppContext) {
    let (w, view) = idle(cx);
    capped_at(
        cx,
        w,
        &view,
        vec![
            json!({"role": "user", "content": "qq ".repeat(9_999)}),
            json!({"role": "assistant", "content": [{"type": "text", "text": "qq first\n\nqq second\n\nthe end"}]}),
        ],
    );
    let (a, b) = (id_of(cx, &view, "qq qq"), id_of(cx, &view, "qq first"));
    assert_eq!(found(cx, &view, b), 1, "B stopped in at its first");
    retext(cx, &view, a, "nothing to see");
    retext(cx, &view, b, "qq first\n\nqq second\n\nthe end, and more");
    wait(cx, w, &view, 400);
    assert_eq!(found(cx, &view, b), 2, "B searched whole: {}", count(cx, &view));
    assert_eq!((total(cx, &view), capped(cx, &view)), (2, false), "the count exact: {}", count(cx, &view));
    assert_eq!(anew(cx, w, &view), (2, false), "as a search typed anew finds");
}

/// The entry a search's time ran out in is no baseline either: it grows
/// (an append), and is searched again whole, not from its last line on
/// with what it had when the time ran out taken for all before it.
#[gpui_kit::test]
fn the_entry_the_time_ran_out_in_is_searched_whole_when_it_grows(cx: &mut TestAppContext) {
    let (w, view) = idle(cx);
    // B, and rows enough under it for it to be the view's top.
    let mut msgs = vec![json!({"role": "assistant", "content": [{"type": "text", "text": "qq first\n\nqq second\n\nthe end"}]})];
    msgs.extend((0..30).map(|k| json!({"role": "assistant", "content": [{"type": "text", "text": format!("filler {k}")}]})));
    land(cx, w, &view, msgs);
    let b = id_of(cx, &view, "qq first");
    // The search from B on, its time out at its first try (each search
    // the keys start).
    let row = row_of(cx, &view, b);
    scroll_into(cx, w, &view, row, 0.);
    assert_eq!(top(cx, &view).item_ix, row, "B the view's top: the search starts there");
    press(cx, w, find_key());
    view.update(cx, |v, _| v.panes.cur.search.spend = Some(std::time::Duration::ZERO));
    query(cx, w, &view, "qq");
    assert!(view.read_with(cx, |v, _| v.panes.cur.search.hits.spent), "the time ran out");
    assert_eq!(found(cx, &view, b), 0, "in B, before its first match");
    view.update(cx, |v, _| v.panes.cur.search.spend = None);
    retext(cx, &view, b, "qq first\n\nqq second\n\nthe end, and more");
    wait(cx, w, &view, 400);
    assert_eq!(found(cx, &view, b), 2, "B searched whole: {}", count(cx, &view));
}

/// A search whose time ran out before it found anything says so in the
/// bar (`No results · stopped early`); one that ends having found nothing
/// says plain `No results`.
#[gpui_kit::test]
fn a_search_out_of_time_with_nothing_found_says_it_stopped_early(cx: &mut TestAppContext) {
    let (w, view) = idle(cx);
    land(cx, w, &view, vec![json!({"role": "assistant", "content": [{"type": "text", "text": "qq is here"}]})]);
    press(cx, w, find_key());
    view.update(cx, |v, _| v.panes.cur.search.spend = Some(std::time::Duration::ZERO));
    query(cx, w, &view, "qq");
    assert!(view.read_with(cx, |v, _| v.panes.cur.search.hits.spent), "the time ran out");
    assert_eq!(count(cx, &view), "No results · stopped early");
    view.update(cx, |v, _| v.panes.cur.search.spend = None);
    query(cx, w, &view, "zebrafish");
    assert!(!view.read_with(cx, |v, _| v.panes.cur.search.hits.spent), "searched to its end");
    assert_eq!(count(cx, &view), "No results");
}

// Round 4 (Shady #157 R3): what the bound's searches say of what they
// covered; the frame's check of a reveal a landing left nothing to show.

/// Whether item `id`'s matches are a part: the search stopped in it.
fn partial(cx: &mut TestAppContext, view: &Entity<AppView>, id: u64) -> bool {
    view.read_with(cx, |v, _| {
        let s = &v.panes.cur.search;
        s.place(id).is_some_and(|e| matches!(s.hits.per[e], crate::find::Found::Partial(_)))
    })
}

/// Item `id`'s matches, by the slot of its row each is in.
fn slots(cx: &mut TestAppContext, view: &Entity<AppView>, id: u64) -> Vec<crate::find::Slot> {
    view.read_with(cx, |v, _| {
        let s = &v.panes.cur.search;
        let e = s.place(id).expect("its entry");
        s.hits.per[e].hits().iter().map(|h| s.corpus[e].fields[h.field as usize].0).collect()
    })
}

fn jobs(cx: &mut TestAppContext, view: &Entity<AppView>) -> usize {
    view.read_with(cx, |v, _| v.panes.cur.search.jobs)
}

/// R3-P2-01: the bound reached in a call whose input holds its title (the
/// input's copy of the title's match counted for nothing). The copy takes
/// no room: the call's matches taken are its title's and its output's
/// first, the bound filled, and the search ends: nothing searched again
/// and again. Its parts let through one at a time (and never all: a
/// search going round for ever waits at the gate, and the test fails).
#[gpui_kit::test]
fn a_title_the_input_holds_takes_no_room_and_the_search_ends(cx: &mut TestAppContext) {
    let (w, view) = idle(cx);
    land(
        cx,
        w,
        &view,
        vec![
            json!({"role": "user", "content": "qq ".repeat(9_998)}),
            json!({"role": "assistant", "content": [{"type": "tool_use", "id": "toolu_d1", "name": "bash", "input": {"command": "echo qq"}}]}),
            json!({"role": "user", "content": [{"type": "tool_result", "tool_use_id": "toolu_d1", "content": "qq out qq"}]}),
        ],
    );
    let c = call(cx, &view, "toolu_d1");
    from_top(cx, w, &view);
    press(cx, w, find_key());
    let tx: &'static async_channel::Sender<()> = Box::leak(Box::new(gate(cx, &view)));
    let j0 = jobs(cx, &view);
    query(cx, w, &view, "qq");
    let searching = |cx: &mut TestAppContext| view.read_with(cx, |v, _| v.panes.cur.search.searching());
    let mut parts = 0;
    while searching(cx) && parts < 8 {
        tx.try_send(()).expect("the gate");
        cx.run_until_parked();
        parts += 1;
    }
    let n = jobs(cx, &view) - j0;
    assert!(!searching(cx), "the search ended: {parts} parts let through, {n} searches, {}", count(cx, &view));
    settle(cx, w, 8);
    assert_eq!(
        slots(cx, &view, c),
        vec![crate::find::Slot::Title, crate::find::Slot::Out],
        "the call's title, then its output (its input's copy passed over)"
    );
    assert!(partial(cx, &view, c), "the bound filled in the call");
    assert_eq!((total(cx, &view), capped(cx, &view)), (10_000, true), "{}", count(cx, &view));
    assert!(count(cx, &view).ends_with("of 10000+"), "{}", count(cx, &view));
    for _ in 0..3 {
        tx.try_send(()).expect("the gate");
        cx.run_until_parked();
    }
    assert_eq!(jobs(cx, &view) - j0, n, "nothing searched again");
    assert!(!searching(cx));
}

/// R3-P2-02: a call searched whole (its output's nine matches). Then, in
/// one change, the message above it gains matches to all but five of the
/// bound, and the call's title changes (its output the same string, kept
/// with its matches, not read again). The bound cuts the output's: the
/// call is a part, the count a bound. The message's matches go: the call
/// is searched whole, its nine, as a search typed anew finds.
#[gpui_kit::test]
fn a_kept_field_the_bound_cuts_leaves_its_entry_a_part(cx: &mut TestAppContext) {
    let (w, view) = idle(cx);
    land(
        cx,
        w,
        &view,
        vec![
            json!({"role": "user", "content": "nothing yet"}),
            json!({"role": "assistant", "content": [{"type": "tool_use", "id": "toolu_k1", "name": "bash", "input": {"command": "echo done"}}]}),
            json!({"role": "user", "content": [{"type": "tool_result", "tool_use_id": "toolu_k1", "content": "qqqqqqqqqqqqqqqqqq"}]}),
        ],
    );
    let (a, c) = (id_of(cx, &view, "nothing yet"), call(cx, &view, "toolu_k1"));
    let (ia, ic) = (item_of(cx, &view, a), item_of(cx, &view, c));
    // A title the input doesn't hold: changed, it leaves the input as it
    // was, and nothing of it passed over.
    view.update(cx, |v, _| v.panes.cur.rows[ic].card.target = "title one".into());
    from_top(cx, w, &view);
    press(cx, w, find_key());
    query(cx, w, &view, "qq");
    let last = view.read_with(cx, |v, _| v.panes.cur.search.place(c).map(|e| v.panes.cur.search.corpus[e].fields.len() - 1));
    let in_last = |cx: &mut TestAppContext| {
        view.read_with(cx, |v, _| {
            let s = &v.panes.cur.search;
            s.place(c).is_some_and(|e| s.hits.per[e].hits().iter().all(|h| Some(h.field as usize) == last))
        })
    };
    assert!(found(cx, &view, c) == 9 && in_last(cx), "the call's nine, all in its last field: {}", count(cx, &view));
    view.update(cx, |v, cx| {
        v.panes.cur.rows[ia].text = "qq ".repeat(9_995).into();
        v.panes.cur.rows[ic].card.target = "title two".into();
        v.panes.cur.search.dirty_from(ia.min(ic));
        cx.notify();
    });
    wait(cx, w, &view, 400);
    assert_eq!(found(cx, &view, c), 5, "the bound cut the output's: {}", count(cx, &view));
    assert!(partial(cx, &view, c) && capped(cx, &view), "the call a part, the count a bound: {}", count(cx, &view));
    assert!(count(cx, &view).ends_with("10000+"), "{}", count(cx, &view));
    retext(cx, &view, a, "nothing to see");
    wait(cx, w, &view, 400);
    assert_eq!(found(cx, &view, c), 9, "the call searched whole: {}", count(cx, &view));
    assert_eq!((total(cx, &view), capped(cx, &view)), (9, false), "the count exact: {}", count(cx, &view));
    assert_eq!(anew(cx, w, &view), (9, false), "as a search typed anew finds");
}

/// R3-P3-01, the path the frame's check (S5) alone guards. A plain row's
/// current match is one it still has after a change (an append), its
/// reveal to be carried out at the next frame (the row above the view:
/// the list brought to it). Before that frame a search's part lands, the
/// bound cutting the row's matches before the current one: the match is
/// gone, its reveal not. The frame drops it: nothing scrolls, the tail
/// as it was; the match stays the place Enter goes on from. (The frames
/// in between held: a test's change draws its frame there and then, the
/// app's at the display's next refresh.)
#[gpui_kit::test]
fn a_reveal_whose_match_a_landing_cut_scrolls_nothing(cx: &mut TestAppContext) {
    let (w, view) = idle(cx);
    view.update(cx, |v, _| v.plain_rows = true);
    let mut msgs = vec![
        json!({"role": "user", "content": "nothing yet"}),
        json!({"role": "assistant", "content": [{"type": "text", "text": "qq one\n\nqq two\n\nthe end"}]}),
    ];
    msgs.extend((0..40).map(|k| json!({"role": "assistant", "content": [{"type": "text", "text": format!("filler {k}")}]})));
    land(cx, w, &view, msgs);
    play(cx, w, &view);
    let (a, b) = (id_of(cx, &view, "nothing yet"), id_of(cx, &view, "qq one"));
    from_top(cx, w, &view);
    press(cx, w, find_key());
    query(cx, w, &view, "qq");
    assert_eq!(of(cx, &view, 2), "1 of 2");
    let end = view.read_with(cx, |v, _| v.panes.cur.disp.len() - 1);
    scroll_into(cx, w, &view, end, 0.);
    let rb = row_of(cx, &view, b);
    assert!(top(cx, &view).item_ix > rb, "B above the view");
    // One change: A gains all but one of the bound's matches; B grows (an
    // append: its two kept meanwhile). Its search held at the gate.
    let tx = gate(cx, &view);
    let (ia, ib) = (item_of(cx, &view, a), item_of(cx, &view, b));
    view.update(cx, |v, cx| {
        v.panes.cur.rows[ia].text = "qq ".repeat(9_999).into();
        v.panes.cur.rows[ib].text = "qq one\n\nqq two\n\nthe end, and more".into();
        v.panes.cur.search.dirty_from(ia.min(ib));
        cx.notify();
    });
    wait(cx, w, &view, 400);
    assert!(view.read_with(cx, |v, _| v.panes.cur.search.searching()), "its search held");
    // Enter: B's second, a match it still has. Its row above the view: the
    // list brought to it, the line to be shown at the next frame.
    view.update(cx, |v, _| v.panes.cur.search.held = true);
    cx.update_window(w, |_, window, cx| view.update(cx, |v, cx| v.find_step(false, window, cx))).expect("the window");
    cx.run_until_parked();
    let state = |cx: &mut TestAppContext| {
        view.read_with(cx, |v, _| {
            let s = &v.panes.cur.search;
            (s.cur, s.current().is_some(), s.reveal.is_some())
        })
    };
    let (cur, live, pending) = state(cx);
    assert_eq!(cur.map(|m| m.id), Some(b), "B's second current");
    assert!(live && pending, "a match still, its reveal still to be carried out: live {live}, pending {pending}");
    let (at, tail) = (top(cx, &view), view.read_with(cx, |v, _| v.panes.cur.list.is_following_tail()));
    // The part lands: A's 9,999, room in B for its first.
    tx.try_send(()).expect("the gate");
    cx.run_until_parked();
    assert_eq!((found(cx, &view, b), partial(cx, &view, b)), (1, true), "the bound cut B's at its first: {}", count(cx, &view));
    let (kept, live, pending) = state(cx);
    assert!(!live && pending, "the match gone, its reveal not: live {live}, pending {pending}");
    // The frame.
    view.update(cx, |v, cx| {
        v.panes.cur.search.held = false;
        cx.notify();
    });
    let (_, _, pending) = state(cx);
    assert!(!pending, "the frame dropped the reveal");
    assert_eq!(kept, cur, "the match kept, the place Enter goes on from");
    assert_eq!(top(cx, &view), at, "nothing scrolled for the match that went");
    settle(cx, w, 8);
    assert_eq!(top(cx, &view), at, "nor the frames after");
    assert_eq!(view.read_with(cx, |v, _| v.panes.cur.list.is_following_tail()), tail, "the tail as it was");
    cx.update_window(w, |_, window, cx| view.update(cx, |v, cx| v.find_step(false, window, cx))).expect("the window");
    assert_eq!(current(cx, &view), Some(a), "Enter goes on: round to A's first");
}

// ── Files P0: the render policy's rows (file-viewer DESIGN §7.2) ──────

/// The quads painted inside row `id`'s markdown view in `wash`.
fn washed(cx: &mut TestAppContext, w: AnyWindowHandle, view: &Entity<AppView>, id: u64, wash: gpui_kit::Hsla) -> usize {
    let b = view.read_with(cx, |v, cx| v.panes.cur.texts.borrow().view_of(id).map(|t| t.read(cx).bounds())).expect("its view");
    let (top, bottom) = (f32::from(b.top()), f32::from(b.bottom()));
    crate::beat::scene::quads(cx, w).into_iter().filter(|q| q.solid == Some(wash) && q.bounds[1] >= top && q.bounds[3] <= bottom).count()
}

/// A match in a markdown reply is lit in its view, through its plan (the
/// allowlist rewrote its text): a wash behind its text, the current
/// match's. Find closed, the wash goes.
#[gpui_kit::test]
fn a_markdown_match_is_lit_in_its_view(cx: &mut TestAppContext) {
    let (w, view) = idle(cx);
    land(
        cx,
        w,
        &view,
        vec![json!({"role": "assistant", "content": [{"type": "text", "text": "a <b>bold</b> reply with the zebra marker"}]})],
    );
    play(cx, w, &view);
    let id = id_of(cx, &view, "a <b>bold</b> reply");
    let wash = view.read_with(cx, |_, cx| {
        let p = crate::theme::palette(cx);
        gpui_kit::Hsla { a: 0.55, ..p.acc }
    });
    assert_eq!(washed(cx, w, &view, id, wash), 0, "nothing lit");
    press(cx, w, find_key());
    query(cx, w, &view, "zebra marker");
    assert_eq!(current(cx, &view), Some(id));
    assert_eq!(washed(cx, w, &view, id, wash), 1, "the match lit");
    cx.update_window(w, |_, window, cx| view.update(cx, |v, cx| v.find_close(window, cx))).expect("the window");
    settle(cx, w, 8);
    assert_eq!(washed(cx, w, &view, id, wash), 0, "find closed: unlit");
}

/// A markdown row the list scrolled past after find's step brought it in
/// (above the view again, not laid out) has its view's parse of the match:
/// it is brought in again at once, not waited on.
#[gpui_kit::test]
fn a_parsed_markdown_row_scrolled_past_is_brought_in_at_once(cx: &mut TestAppContext) {
    let (w, view) = idle(cx);
    let mut msgs = vec![json!({"role": "user", "content": "an old zebra note"})];
    msgs.extend((0..40).map(|k| json!({"role": "assistant", "content": [{"type": "text", "text": format!("filler {k}")}]})));
    land(cx, w, &view, msgs);
    settle(cx, w, 8);
    let id = id_of(cx, &view, "an old zebra");
    press(cx, w, find_key());
    view.update(cx, |v, _| v.panes.cur.search.held = true);
    query(cx, w, &view, "zebra");
    assert_eq!(current(cx, &view), Some(id));
    assert!(on_screen(cx, &view, id), "brought in by the step");
    let parsed = view.read_with(cx, |v, cx| {
        v.panes.cur.texts.borrow().view_of(id).is_some_and(|t| t.read(cx).rendered_text().source().contains("zebra"))
    });
    assert!(parsed, "its view's parse has the match");
    let last = view.read_with(cx, |v, _| v.panes.cur.disp.len() - 1);
    scroll_into(cx, w, &view, last, 0.);
    let ix = row_of(cx, &view, id);
    assert!(view.read_with(cx, |v, _| v.panes.cur.list.bounds_for_item(ix).is_none()), "above the view, not laid out");
    view.update(cx, |v, cx| {
        v.panes.cur.search.held = false;
        cx.notify();
    });
    settle(cx, w, 8);
    assert!(on_screen(cx, &view, id), "brought in at once");
}

/// The same row, its text grown with a second match whose parse is still
/// to land: stepped to that match, the row above the view, find waits
/// for the parse (it has the first match, not this one): nothing
/// scrolls. Once it lands, the row is brought in.
#[gpui_kit::test]
fn a_row_scrolled_past_waits_for_the_parse_of_its_match(cx: &mut TestAppContext) {
    let (w, view) = idle(cx);
    land(
        cx,
        w,
        &view,
        (0..40).map(|k| json!({"role": "assistant", "content": [{"type": "text", "text": format!("filler {k}")}]})).collect(),
    );
    let id = stream(cx, w, &view, &tall(30, 0));
    play(cx, w, &view);
    press(cx, w, find_key());
    query(cx, w, &view, "zebra marker");
    assert_eq!(count(cx, &view), "1 of 1");
    // The second match streamed in, searched; the row off screen (the list
    // at its top), so its view still has the old parse.
    scroll_into(cx, w, &view, 0, 0.);
    heard(cx, w, &view, vec![llm(json!({"kind": "llm", "llm": "text", "text": "\n\nparagraph with the zebra marker"}))]);
    wait(cx, w, &view, 400);
    assert_eq!(total(cx, &view), 2, "the appended match found");
    let parsed = |cx: &mut TestAppContext| {
        view.read_with(cx, |v, cx| {
            v.panes.cur.texts.borrow().view_of(id).map(|t| t.read(cx).rendered_text().source().matches("zebra").count())
        })
    };
    assert_eq!(parsed(cx), Some(1), "its parse has the first match only");
    // Stepped to the second, its reveal held: the step brings the row in
    // and the frame draws it (its append's parse started, not run); then
    // the list goes back to its top, the row far below it, not measured.
    view.update(cx, |v, _| v.panes.cur.search.held = true);
    cx.update_window(w, |_, window, cx| view.update(cx, |v, cx| v.find_step(false, window, cx))).expect("the window");
    cx.update_window(w, |_, window, cx| window.simulate_next_frame(cx)).expect("the window");
    assert_eq!(parsed(cx), Some(1), "the append's parse to land");
    let ix = row_of(cx, &view, id);
    view.update(cx, |v, cx| {
        v.panes.cur.list.scroll_to(ListOffset { item_ix: 0, offset_in_item: px(0.) });
        v.panes.cur.list.remeasure_items(ix..ix + 1);
        v.panes.cur.search.held = false;
        cx.notify();
    });
    cx.update_window(w, |_, window, cx| window.simulate_next_frame(cx)).expect("the window");
    assert!(view.read_with(cx, |v, _| v.panes.cur.list.bounds_for_item(ix).is_none()), "not measured");
    let at = top(cx, &view);
    for _ in 0..4 {
        cx.update_window(w, |_, window, cx| window.simulate_next_frame(cx)).expect("the window");
        assert_eq!(top(cx, &view), at, "nothing scrolls while its parse is pending");
    }
    cx.run_until_parked();
    settle(cx, w, 8);
    wait(cx, w, &view, 300);
    assert_eq!(parsed(cx), Some(2), "the parse landed");
    assert!(on_screen(cx, &view, id), "brought in");
}

/// A long row drawn as text below the view, its match far down: find
/// shows the match's line. Ignored: it fails (Files P0, for Shady). A
/// text row not drawn has no line to read, and find shows its first line
/// and is done, the match still below. Main's plain rows (`plain_rows`)
/// do the same: [`a_match_deep_in_a_plain_row_below_is_shown`].
#[gpui_kit::test]
#[ignore = "fails: find shows a text row's first line, not its match (P0 review)"]
fn a_match_in_a_reply_drawn_as_text_is_shown(cx: &mut TestAppContext) {
    let (w, view) = idle(cx);
    let mut text = vec![format!("{} deep", ">".repeat(200))];
    text.push(tall(60, 50));
    land(cx, w, &view, vec![json!({"role": "assistant", "content": [{"type": "text", "text": text.join("\n\n")}]})]);
    play(cx, w, &view);
    let id = id_of(cx, &view, ">>>>");
    assert!(view.read_with(cx, |v, _| matches!(v.panes.cur.texts.borrow().plan_of(id), Some(crate::render_policy::Plan::Text(_)))));
    deep_match_shown(cx, w, &view, id);
}

/// The same on main's own path: a reply drawn as plain text by the
/// setting. Ignored: it fails as the above does.
#[gpui_kit::test]
#[ignore = "fails: find shows a text row's first line, not its match (P0 review)"]
fn a_match_deep_in_a_plain_row_below_is_shown(cx: &mut TestAppContext) {
    let (w, view) = idle(cx);
    view.update(cx, |v, cx| {
        v.plain_rows = true;
        cx.notify();
    });
    let (id, _) = tall_reply(cx, w, &view, 60, 50);
    deep_match_shown(cx, w, &view, id);
}

/// Row `id` below the view (the list at its top): find's match in it,
/// far down, is shown.
fn deep_match_shown(cx: &mut TestAppContext, w: AnyWindowHandle, view: &Entity<AppView>, id: u64) {
    from_top(cx, w, view);
    assert!(!on_screen(cx, view, id), "below the view");
    press(cx, w, find_key());
    query(cx, w, view, "zebra marker");
    assert_eq!(current(cx, view), Some(id));
    wait(cx, w, view, 300);
    let (lo, hi) = viewport(cx, view);
    let y = view.read_with(cx, |v, _| v.panes.cur.search.spot.get()).map(|(t, b)| (t + b) / 2.);
    let y = y.expect("its line drawn");
    assert!(lo <= y && y <= hi, "the match's line shown: {y} in {lo}..{hi}");
}
