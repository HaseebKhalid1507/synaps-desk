//! A row drawn as plain text, bounded (Shady #191's follow-up,
//! [`crate::plain`]): an 8 MiB prompt draws its head and a line saying
//! what's left out, whatever draws it as plain text (its Markdown refused,
//! the plain rows mode); find reads all of it, and its current match past
//! the head is that line's; Open in viewer shows all of it in the file tab,
//! the same tab however often it's drawn or opened and whatever history
//! does after, a correction another; the tab's Ctrl+A and Ctrl+C copy all
//! of it.

use gpui_kit::{AnyWindowHandle, AppContext as _, Entity, ListOffset, Modifiers, MouseButton, TestAppContext, VisualTestContext, px};
use serde_json::{Value, json};
use synaps_client::transcript::ItemKind;
use synaps_client::{Event, HistoryUpdate};

use super::answer_tests::attachment;
use super::filedocs_ui_tests::press;
use super::images_ui_tests::{bounds, open};
use super::settle;
use crate::app::AppView;
use crate::demo::IMAGES;
use crate::openfiles::Now;
use crate::plain::{HEAD_BYTES, HEAD_LINES};
use crate::tabs::{FileTab, Target};
use crate::wirefiles::{Content, Kind as VersionKind, TextKey};

type Window = (AnyWindowHandle, Entity<AppView>, async_channel::Receiver<Event>);

/// `n` bytes of distinct lines (`00000042 lorem ipsum dolor`): no line's
/// layout is another's.
fn big(n: usize) -> String {
    let mut out = String::with_capacity(n + 32);
    let mut i = 0u64;
    while out.len() < n {
        use std::fmt::Write as _;
        let _ = writeln!(out, "{i:08} lorem ipsum dolor");
        i += 1;
    }
    out
}

/// A window tall enough to show a head whole.
fn tall() -> f32 {
    (HEAD_LINES + 200) as f32 * 32.
}

/// A prompt of `text` and its reply.
fn history(text: &str) -> Vec<Value> {
    vec![
        json!({"role": "user", "_synaps_at": "2026-12-12T14:00:00Z", "content": text}),
        json!({"role": "assistant", "_synaps_at": "2026-12-12T14:01:00Z", "content": "ok"}),
    ]
}

/// A prompt of `text`, and a reply thinking it and saying it.
fn said_thrice(text: &str) -> Vec<Value> {
    vec![
        json!({"role": "user", "_synaps_at": "2026-12-12T14:00:00Z", "content": text}),
        json!({"role": "assistant", "_synaps_at": "2026-12-12T14:01:00Z", "content": [
            {"type": "thinking", "thinking": text, "signature": "s"},
            {"type": "text", "text": text},
        ]}),
    ]
}

/// `messages` as the history of the images demo's session, `h` tall.
fn window(cx: &mut TestAppContext, messages: Vec<Value>, h: f32) -> Window {
    let (w, view, e) = open(cx, IMAGES, h);
    replace(cx, w, &view, messages);
    (w, view, e)
}

fn replace(cx: &mut TestAppContext, w: AnyWindowHandle, view: &Entity<AppView>, messages: Vec<Value>) {
    let (seq, sid) = attachment(cx, view);
    view.update(cx, |v, cx| {
        let update = HistoryUpdate::Replace { messages };
        v.apply_batch(vec![Event::History { attach_seq: seq, session_id: sid, seq: 0, update, hashed: None }], cx);
    });
    cx.run_until_parked();
    settle(cx, w, 8);
}

/// The first row of `kind`'s id.
fn row(cx: &mut TestAppContext, view: &Entity<AppView>, kind: ItemKind) -> u64 {
    view.read_with(cx, |v, _| {
        v.model.lives[v.panes.cur.live].shown().items().iter().find(|i| i.kind == kind).map(|i| i.id).expect("the row")
    })
}

/// Row `id`'s head as cached (`None`: drawn whole).
fn head(cx: &mut TestAppContext, view: &Entity<AppView>, id: u64) -> Option<String> {
    view.read_with(cx, |v, _| v.panes.cur.rows.iter().find(|r| r.id_is(id)).and_then(|r| Some(r.head.as_ref()?.0.to_string())))
}

/// The file tabs.
fn files(cx: &mut TestAppContext, view: &Entity<AppView>) -> Vec<FileTab> {
    view.read_with(cx, |v, _| v.model.tabs.iter().filter_map(|t| t.file.clone()).collect())
}

/// A text tab's key.
fn key(f: &FileTab) -> TextKey {
    match f.target {
        Target::Text(k) => k,
        _ => panic!("{f:?}: not a message's text"),
    }
}

/// What the tab on screen shows: its version's kind and its text, whole.
fn shown_text(cx: &mut TestAppContext, view: &Entity<AppView>) -> (VersionKind, String) {
    view.update(cx, |v, _| {
        let t = v.model.tabs.visible().cloned().expect("a tab");
        let f = t.file.expect("a file tab");
        let look = v.model.open_files.look(t.id, &f, true);
        assert_eq!(look.now, Now::Current);
        let version = look.version.expect("its version");
        let Content::Kept(id) = version.content else { panic!("{:?}: not kept", version.content) };
        (version.kind, v.model.open_files.wire.store.get(id).expect("held").concat())
    })
}

fn click(cx: &mut TestAppContext, w: AnyWindowHandle, sel: &str) {
    press(cx, w, sel, MouseButton::Left, Modifiers::default());
}

/// The transcript at its top.
fn from_top(cx: &mut TestAppContext, w: AnyWindowHandle, view: &Entity<AppView>) {
    view.update(cx, |v, cx| {
        v.panes.cur.list.scroll_to(ListOffset { item_ix: 0, offset_in_item: px(0.) });
        cx.notify();
    });
    settle(cx, w, 8);
}

/// Row `id`'s Open in viewer clicked (the transcript at its top: a tall
/// window shows it).
fn open_row(cx: &mut TestAppContext, w: AnyWindowHandle, view: &Entity<AppView>, id: u64) {
    from_top(cx, w, view);
    click(cx, w, &format!("plain-open {id}"));
}

/// An 8 MiB prompt drawn as plain text (its Markdown refused): its head,
/// at most the caps, then the line saying what's left out, with Open in
/// viewer; the row as tall as its head, not its text. Its text is whole.
#[gpui_kit::test]
fn a_long_row_draws_its_head_and_what_is_left_out(cx: &mut TestAppContext) {
    let text = big(8 << 20);
    let (w, view, _e) = window(cx, history(&text), 2400.);
    let id = row(cx, &view, ItemKind::User);
    let h = head(cx, &view, id).expect("cut");
    assert!(h.len() <= HEAD_BYTES && h.lines().count() <= HEAD_LINES, "{} bytes, {} lines", h.len(), h.lines().count());
    assert!(text.starts_with(&h) && text.as_bytes()[h.len()] == b'\n', "its first lines, whole");
    let whole = view.read_with(cx, |v, _| v.panes.cur.rows.iter().find(|r| r.id_is(id)).map(|r| r.text.len()));
    assert_eq!(whole, Some(text.len()), "the row's text is all of it");
    assert!(bounds(cx, w, format!("md-as-text {id}")).is_some(), "its Markdown refused");
    for sel in [format!("plain-more {id}"), format!("plain-open {id}")] {
        assert!(bounds(cx, w, sel.clone()).is_some(), "{sel} drawn");
    }
    let tall = bounds(cx, w, format!("user-block {id}")).expect("the row").size.height;
    let line = view.read_with(cx, |_, cx| crate::theme::metrics(cx).body_line);
    assert!(f32::from(tall) < (HEAD_LINES + 8) as f32 * line, "{tall:?}: as tall as its head");
    // A short row: whole, no line.
    let (w, view, _e) = window(cx, history("short\ntext"), 2400.);
    let id = row(cx, &view, ItemKind::User);
    assert_eq!(head(cx, &view, id), None);
    assert!(bounds(cx, w, format!("plain-more {id}")).is_none());
}

/// The plain rows mode's reply, and thinking: the same head.
#[gpui_kit::test]
fn a_reply_in_plain_rows_and_thinking_are_bounded_too(cx: &mut TestAppContext) {
    let text = big(2 << 20);
    let (w, view, _e) = window(cx, said_thrice(&text), 2400.);
    view.update(cx, |v, cx| {
        v.plain_rows = true;
        cx.notify();
    });
    settle(cx, w, 8);
    let reply = row(cx, &view, ItemKind::Assistant);
    let think = row(cx, &view, ItemKind::Thinking);
    for id in [reply, think] {
        let h = head(cx, &view, id).expect("cut");
        assert!(h.len() <= HEAD_BYTES && text.starts_with(&h), "row {id}");
    }
    assert!(bounds(cx, w, format!("plain-more {reply}")).is_some(), "the reply's line drawn");
    // Each opens all of it, named for what it is (in the reusable tab).
    for (id, raw) in [(think, "thinking"), (reply, "reply")] {
        view.update(cx, |v, cx| assert!(v.open_text(id, false, cx)));
        assert_eq!(files(cx, &view).iter().map(|t| (key(t).row, t.raw.to_string())).collect::<Vec<_>>(), [(id, raw.to_string())]);
    }
}

/// Open in viewer: a file tab of the message's text, all of it, at the
/// first line the row left out; `message text`. Opened again, drawn
/// again, history appended to or replaced by the same messages: the same
/// tab. A correction of the row's text: another text, in the same
/// reusable tab.
#[gpui_kit::test]
fn open_in_viewer_shows_all_of_it_in_the_same_tab_however_often(cx: &mut TestAppContext) {
    let text = big(8 << 20);
    let (w, view, _e) = window(cx, history(&text), tall());
    let id = row(cx, &view, ItemKind::User);
    let shown = head(cx, &view, id).expect("cut").lines().count() as u64;
    let drawn = view.read_with(cx, |v, _| v.model.rail_gen);
    view.update(cx, |v, cx| assert!(v.open_text(id, false, cx), "opened"));
    assert!(view.read_with(cx, |v, _| v.model.rail_gen) > drawn, "the rail drawn again");
    let tabs = files(cx, &view);
    assert_eq!(tabs.len(), 1);
    let (k, first) = (key(&tabs[0]), tabs[0].clone());
    assert_eq!((k.row, k.len, tabs[0].raw.as_ref(), tabs[0].own), (id, text.len(), "your message", false));
    assert_eq!(tabs[0].sel, None, "nothing selected");
    settle(cx, w, 8);
    assert_eq!(shown_text(cx, &view), (VersionKind::Message, text.clone()), "all of it");
    let says = view.update(cx, |v, _| {
        let t = v.model.tabs.visible().cloned().expect("a tab");
        v.file_words(t.id, &t.file.expect("a file tab")).says
    });
    assert!(says.starts_with("message text"), "{says}");
    // At the first line left out, at the top (its anchor spent).
    assert!(bounds(cx, w, format!("file-line {}", shown + 1)).is_some() && bounds(cx, w, format!("file-line {shown}")).is_none());
    // Back to the session, the row's line clicked: the same tab.
    let session = view.read_with(cx, |v, _| v.model.tabs.iter().position(|t| t.file.is_none()).expect("the session's tab"));
    let back = |cx: &mut TestAppContext| {
        view.update(cx, |v, cx| {
            v.focus_tab(session);
            cx.notify();
        });
        settle(cx, w, 8);
    };
    back(cx);
    open_row(cx, w, &view, id);
    assert_eq!(files(cx, &view).iter().map(key).collect::<Vec<_>>(), [k], "opened again: the same tab");
    // History grew, then came again whole, the same: the same row, the
    // same text, the same tab.
    back(cx);
    let (seq, sid) = attachment(cx, &view);
    view.update(cx, |v, cx| {
        let update = HistoryUpdate::Append { base_len: 2, messages: vec![json!({"role": "user", "content": "more"})] };
        v.apply_batch(vec![Event::History { attach_seq: seq, session_id: sid, seq: 0, update, hashed: None }], cx);
    });
    settle(cx, w, 8);
    let mut again = history(&text);
    again.push(json!({"role": "user", "content": "more"}));
    replace(cx, w, &view, again);
    assert_eq!(row(cx, &view, ItemKind::User), id, "the same row");
    open_row(cx, w, &view, id);
    let tabs = files(cx, &view);
    assert_eq!(tabs.iter().map(key).collect::<Vec<_>>(), [k], "after history: the same tab");
    assert!(tabs[0].same(&first), "its lineage too");
    assert_eq!(shown_text(cx, &view).1, text);
    // A correction: another text, in the reusable tab; the first is kept
    // no longer by a tab, the new one whole.
    back(cx);
    let fixed = text.replacen("00000600 lorem", "00000600 LOREM", 1);
    replace(cx, w, &view, history(&fixed));
    let id2 = row(cx, &view, ItemKind::User);
    open_row(cx, w, &view, id2);
    let tabs = files(cx, &view);
    assert_eq!(tabs.len(), 1, "the reusable tab");
    assert_ne!(key(&tabs[0]), k, "another text, another key");
    assert_eq!(shown_text(cx, &view).1, fixed);
}

/// Find reads all of the row: a match far past the head counts. The
/// current match in the head is the head's (find shows it there, the
/// row's last line far off); the next, past the head, is the last line's
/// (find scrolls to it); Open in viewer opens at its line, selected.
#[gpui_kit::test]
fn find_reads_all_of_it_and_a_match_past_the_head_opens_at_its_line(cx: &mut TestAppContext) {
    // `needle` on line 4 (in the head), ending line 512 (the head's last,
    // its end the head's), and on line 100,001 (far past it).
    let text = big(8 << 20)
        .replacen("00000003 lorem", "00000003 needle", 1)
        .replacen("00000511 lorem ipsum dolor\n", "00000511 lorem ipsum needle\n", 1)
        .replacen("00100000 lorem", "00100000 needle", 1);
    let (w, view, _e) = window(cx, said_thrice(&text), 2400.);
    let id = row(cx, &view, ItemKind::User);
    from_top(cx, w, &view);
    super::keys_tests::press(cx, w, crate::find_view::find_key(cfg!(target_os = "macos")));
    cx.update_window(w, |_, window, cx| {
        let i = view.read(cx).panes.cur.search.input.clone().expect("the bar's field");
        i.update(cx, |i, cx| i.select_all(window, cx));
    })
    .expect("the window");
    VisualTestContext::from_window(w, cx).simulate_input("needle");
    cx.run_until_parked();
    settle(cx, w, 8);
    let found = |cx: &mut TestAppContext| {
        view.read_with(cx, |v, _| (v.panes.cur.search.hits.total, v.panes.cur.search.cur.map(|m| (m.id, m.start as usize))))
    };
    let shown = |cx: &mut TestAppContext| {
        let more = bounds(cx, w, format!("plain-more {id}")).expect("the row's last line");
        let vb = view.read_with(cx, |v, _| v.panes.cur.list.viewport_bounds());
        more.top() >= vb.top() && more.bottom() <= vb.bottom()
    };
    let at = |n: &str| text.find(n).expect("the line");
    assert_eq!(found(cx), (9, Some((id, at("needle")))), "thrice in each of the prompt, the thinking and the reply");
    assert!(!shown(cx), "the head's match: shown there, not on the last line");
    // Open in viewer now: at the first line left out, as without find.
    let lines = head(cx, &view, id).expect("cut").lines().count() as u64;
    // What's selected; the first line left out at the top.
    let opened = |cx: &mut TestAppContext| {
        view.update(cx, |v, cx| assert!(v.open_text(id, false, cx)));
        settle(cx, w, 8);
        let top = bounds(cx, w, format!("file-line {}", lines + 1)).is_some() && bounds(cx, w, format!("file-line {lines}")).is_none();
        (files(cx, &view).iter().map(|t| t.sel).collect::<Vec<_>>(), top)
    };
    assert_eq!(opened(cx), (vec![None], true));
    // Back; the next match.
    let next = |cx: &mut TestAppContext| {
        view.update(cx, |v, cx| {
            let session = v.model.tabs.iter().position(|t| t.file.is_none()).expect("the session's tab");
            v.focus_tab(session);
            cx.notify();
        });
        settle(cx, w, 8);
        cx.update_window(w, |_, window, cx| view.update(cx, |v, cx| v.find_step(false, window, cx))).expect("the window");
        cx.run_until_parked();
        settle(cx, w, 8);
    };
    // One ending where the head does: the head's, not past it.
    next(cx);
    assert_eq!(found(cx).1, Some((id, at("00000511 lorem ipsum needle") + 21)));
    assert_eq!(opened(cx), (vec![None], true), "the head's match: not the tab's");
    // The next: past the head.
    next(cx);
    assert_eq!(found(cx).1, Some((id, at("00100000 needle") + 9)));
    assert!(shown(cx), "find showed the row's last line, where the match is");
    click(cx, w, &format!("plain-open {id}"));
    let tabs = files(cx, &view);
    assert_eq!(tabs.len(), 1, "the same tab");
    assert_eq!(tabs[0].sel, Some((100_001, 100_001)), "its line selected");
    assert!(bounds(cx, w, "file-line 100001".into()).is_some(), "and shown");
}

/// The tab's Ctrl/Cmd+A selects every line; Ctrl/Cmd+C copies all of it.
#[gpui_kit::test]
fn the_tabs_select_all_and_copy_take_all_of_it(cx: &mut TestAppContext) {
    let text = big(2 << 20);
    let (w, view, _e) = window(cx, history(&text), tall());
    let id = row(cx, &view, ItemKind::User);
    open_row(cx, w, &view, id);
    cx.update_window(w, |_, window, cx| view.update(cx, |v, cx| window.focus(&v.focus, cx))).expect("the window");
    cx.run_until_parked();
    let mac = cfg!(target_os = "macos");
    let sel = |cx: &mut TestAppContext| view.read_with(cx, |v, _| v.model.tabs.visible().and_then(|t| t.file.as_ref()?.sel));
    // Not with Alt or Shift too.
    for keys in [["cmd-alt-a", "ctrl-alt-a"], ["cmd-shift-a", "ctrl-shift-a"]] {
        VisualTestContext::from_window(w, cx).simulate_keystrokes(keys[usize::from(!mac)]);
        assert_eq!(sel(cx), None, "{keys:?}");
    }
    cx.update_window(w, |_, window, cx| view.update(cx, |v, cx| window.focus(&v.focus, cx))).expect("the window");
    cx.run_until_parked();
    VisualTestContext::from_window(w, cx).simulate_keystrokes(if mac { "cmd-a" } else { "ctrl-a" });
    assert_eq!(sel(cx), Some((1, text.lines().count() as u64)));
    VisualTestContext::from_window(w, cx).simulate_keystrokes(if mac { "cmd-c" } else { "ctrl-c" });
    let copied = cx.read_from_clipboard().and_then(|c| c.text()).expect("copied");
    assert_eq!(copied.len() + 1, text.len());
    assert!(copied + "\n" == text, "all of it, its lines");
}

/// A tab left keeps its rows' heads, counted ([`crate::app::TabCache::bytes`]):
/// its text twice (the item's, the row's) and its head, at least; a few
/// times its text (the history's journal and the rest), at most.
#[gpui_kit::test]
fn a_tab_left_counts_its_rows_heads(cx: &mut TestAppContext) {
    let text = big(2 << 20);
    let (w, view, _e) = window(cx, history(&text), tall());
    let id = row(cx, &view, ItemKind::User);
    let head = head(cx, &view, id).expect("cut").len();
    // The row's head counted, as such.
    let row = |cx: &mut TestAppContext| view.read_with(cx, |v, _| v.panes.cur.rows.iter().find(|r| r.id == id).map(|r| r.bytes()));
    let with = row(cx).expect("the row");
    let kept = view.update(cx, |v, _| v.panes.cur.rows.iter_mut().find(|r| r.id == id).expect("the row").head.take());
    assert_eq!(with - row(cx).expect("the row"), head);
    view.update(cx, |v, _| v.panes.cur.rows.iter_mut().find(|r| r.id == id).expect("the row").head = kept);
    let client = view.update(cx, |v, cx| {
        let c = v.client.take();
        v.open_tab(crate::app::Open::Attach { session_id: crate::demo::SID.into(), fallback: None, open: false }, crate::tabs::Place::New);
        cx.notify();
        c
    });
    cx.run_until_parked();
    settle(cx, w, 8);
    view.update(cx, |v, _| v.client = client);
    let (has, bytes) = view.read_with(cx, |v, _| (v.tab_cache.contains(&IMAGES.to_string()), v.tab_cache.bytes()));
    assert!(has, "the tab left, cached");
    assert!(bytes >= 2 * text.len() + head, "{bytes} for {} and its head {head}", text.len());
    assert!(bytes < 8 * text.len(), "{bytes} for {}", text.len());
}

/// A row's bytes ([`crate::app::RowCache::bytes`]) are its parts, summed:
/// its strings (its head too), its card's, each image's slot and name. On
/// the images demo: calls with cards and results, images with names.
#[gpui_kit::test]
fn a_rows_bytes_are_its_parts(cx: &mut TestAppContext) {
    let (_w, view, _e) = open(cx, IMAGES, 1200.);
    let (sums, cards, images) = view.read_with(cx, |v, _| {
        let (mut cards, mut images) = (0, 0);
        let sums: Vec<(usize, usize)> = v
            .panes
            .cur
            .rows
            .iter()
            .map(|r| {
                let card = r.card.bytes();
                let slots: usize = r.images.as_deref().map_or(0, |v| v.iter().map(|s| std::mem::size_of_val(s) + s.name.len()).sum());
                cards += usize::from(card > 2 && r.result.len() > 2);
                images += usize::from(r.images.as_deref().is_some_and(|v| v.iter().any(|s| s.name.len() > 2)));
                let parts = std::mem::size_of::<crate::app::RowCache>()
                    + r.text.len()
                    + r.head.as_ref().map_or(0, |h| h.0.len())
                    + r.arg.len()
                    + r.result.len()
                    + card
                    + slots;
                (r.bytes(), parts)
            })
            .collect();
        (sums, cards, images)
    });
    assert!(cards > 0 && images > 0, "{cards} rows with a card and a result, {images} with named images");
    for (k, (bytes, parts)) in sums.iter().enumerate() {
        assert_eq!(bytes, parts, "row {k}");
    }
}
