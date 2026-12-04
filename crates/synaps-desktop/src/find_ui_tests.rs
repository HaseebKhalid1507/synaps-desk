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

use super::answer_tests::{has, heard, land, llm, open};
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
        for e in &corpus {
            crate::find::search_entry(&m, e, &mut out, usize::MAX);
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
