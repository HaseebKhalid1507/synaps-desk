//! A row drawn as plain text, bounded (Shady #191's follow-up,
//! [`crate::plain`]): an 8 MiB prompt draws its head and a line saying
//! what's left out, whatever draws it as plain text (its Markdown refused,
//! the plain rows mode); find reads all of it, and its current match past
//! the head is that line's; Open in viewer shows all of it in the file tab,
//! the same tab however often it's drawn or opened and whatever history
//! does after, a correction another; the tab's Ctrl+A and Ctrl+C copy all
//! of it, byte for byte. Shady #192: one enormous line's rest is drawn in
//! the tab in parts, opened where the row stopped or at find's match (in
//! view, across too); a worker's view's rows open theirs, never the
//! session's; a text the desk let go of says so.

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
use crate::filetext::{LINE_DRAW_MAX, Layout, Row};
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

/// One line of `n` bytes of distinct words (`w0000042 `).
fn one_line(n: usize) -> String {
    let mut out = String::with_capacity(n + 16);
    let mut i = 0u64;
    while out.len() < n {
        use std::fmt::Write as _;
        let _ = write!(out, "w{i:07} ");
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

/// Find's bar opened, `q` its query.
fn find(cx: &mut TestAppContext, w: AnyWindowHandle, view: &Entity<AppView>, q: &str) {
    super::keys_tests::press(cx, w, crate::find_view::find_key(cfg!(target_os = "macos")));
    cx.update_window(w, |_, window, cx| {
        let i = view.read(cx).panes.cur.search.input.clone().expect("the bar's field");
        i.update(cx, |i, cx| i.select_all(window, cx));
    })
    .expect("the window");
    VisualTestContext::from_window(w, cx).simulate_input(q);
    cx.run_until_parked();
    settle(cx, w, 8);
}

/// The tab on screen's text and layout, as it draws them.
fn drawn(cx: &mut TestAppContext, view: &Entity<AppView>) -> (std::sync::Arc<str>, std::sync::Arc<Layout>) {
    view.update(cx, |v, _| {
        let t = v.model.tabs.visible().cloned().expect("a tab");
        let (_, text, layout) = v.file_words(t.id, &t.file.expect("a file tab")).body.expect("drawn");
        (text, layout)
    })
}

/// Line `n`'s part `p` (`chars` long, ASCII) is drawn in the tab's rows,
/// in view down; and its char `c` a third of the way across (the view
/// scrolled to put it there).
fn in_view(cx: &mut TestAppContext, w: AnyWindowHandle, view: &Entity<AppView>, (n, p): (u64, usize), chars: usize, c: usize) {
    let at = if p == 0 { n.to_string() } else { format!("{n}.{p}") };
    let text = bounds(cx, w, format!("file-text {at}")).unwrap_or_else(|| panic!("line {at} drawn"));
    let tab = view.read_with(cx, |v, _| v.model.tabs.visible().map(|t| t.id)).expect("a tab");
    let rows = bounds(cx, w, format!("file-rows {tab}")).expect("its rows");
    // (A row's top rounded to the half pixel.)
    assert!(text.top() >= rows.top() - px(1.) && text.bottom() <= rows.bottom(), "line {at}: {text:?} in {rows:?} down");
    let advance = f32::from(text.size.width) / chars as f32;
    let x = text.left() + px(advance * c as f32);
    let third = rows.left() + rows.size.width / 3.;
    assert!((x - third).abs() <= px(1.), "line {at}'s char {c} at {x:?}: a third of the way across {rows:?}");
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
    find(cx, w, &view, "needle");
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

/// The tab on screen's Ctrl/Cmd+A, then Ctrl/Cmd+C: what's selected, and
/// what's copied.
fn select_all_copy(cx: &mut TestAppContext, w: AnyWindowHandle, view: &Entity<AppView>) -> (Option<(u64, u64)>, String) {
    cx.update_window(w, |_, window, cx| view.update(cx, |v, cx| window.focus(&v.focus, cx))).expect("the window");
    cx.run_until_parked();
    let mac = cfg!(target_os = "macos");
    VisualTestContext::from_window(w, cx).simulate_keystrokes(if mac { "cmd-a" } else { "ctrl-a" });
    let sel = view.read_with(cx, |v, _| v.model.tabs.visible().and_then(|t| t.file.as_ref()?.sel));
    VisualTestContext::from_window(w, cx).simulate_keystrokes(if mac { "cmd-c" } else { "ctrl-c" });
    (sel, cx.read_from_clipboard().and_then(|c| c.text()).expect("copied"))
}

/// The tab's Ctrl/Cmd+A selects every line; Ctrl/Cmd+C copies all of it,
/// byte for byte (Shady #192 R192-03): LF lines, CRLF lines with blank
/// lines at the end, a last line unended.
#[gpui_kit::test]
fn the_tabs_select_all_and_copy_take_all_of_it(cx: &mut TestAppContext) {
    // (Each over the Markdown's cap: drawn as plain text.)
    let crlf = format!("{}\r\n\r\n", big(2 << 20).replace('\n', "\r\n"));
    let unended = format!("{}the last line, unended", big(2 << 20));
    for (k, text) in [big(2 << 20), crlf, unended].into_iter().enumerate() {
        let (w, view, _e) = window(cx, history(&text), tall());
        let id = row(cx, &view, ItemKind::User);
        let whole = view.read_with(cx, |v, _| v.panes.cur.rows.iter().find(|r| r.id_is(id)).map(|r| r.text.to_string())).expect("its row");
        assert_eq!(whole.matches("\r\n").count(), text.matches("\r\n").count(), "text {k}: its CRs kept");
        let shown = head(cx, &view, id).expect("cut").lines().count() as u64;
        open_row(cx, w, &view, id);
        // At its first line left out (after a CRLF too), at the top.
        assert!(
            bounds(cx, w, format!("file-line {}", shown + 1)).is_some() && bounds(cx, w, format!("file-line {shown}")).is_none(),
            "text {k}"
        );
        if k == 0 {
            // Not with Alt or Shift too.
            cx.update_window(w, |_, window, cx| view.update(cx, |v, cx| window.focus(&v.focus, cx))).expect("the window");
            cx.run_until_parked();
            let mac = cfg!(target_os = "macos");
            let sel = |cx: &mut TestAppContext| view.read_with(cx, |v, _| v.model.tabs.visible().and_then(|t| t.file.as_ref()?.sel));
            for keys in [["cmd-alt-a", "ctrl-alt-a"], ["cmd-shift-a", "ctrl-shift-a"]] {
                VisualTestContext::from_window(w, cx).simulate_keystrokes(keys[usize::from(!mac)]);
                assert_eq!(sel(cx), None, "{keys:?}");
            }
        }
        let (sel, copied) = select_all_copy(cx, w, &view);
        assert_eq!(sel, Some((1, whole.split('\n').count() as u64 - u64::from(whole.ends_with('\n')))), "text {k}: every line");
        assert!(copied == whole, "text {k}: {} bytes copied of {}", copied.len(), whole.len());
    }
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

/// Shady #192 R192-01: a row of one enormous line opens its rest in the
/// tab, drawn in parts of at most [`LINE_DRAW_MAX`] chars, a row each, all
/// of it: at the part holding the first byte the row left out (past its
/// head and past the line's first part), in view down and across. Select
/// all and copy: all of it.
#[gpui_kit::test]
fn a_long_lines_rest_is_drawn_in_parts_from_where_its_row_stopped(cx: &mut TestAppContext) {
    let text = one_line(2 << 20);
    // (Its head, one line, wraps: tall enough to show its last line.)
    let (w, view, _e) = window(cx, history(&text), tall());
    let id = row(cx, &view, ItemKind::User);
    let h = head(cx, &view, id).expect("cut").len();
    assert!(h > LINE_DRAW_MAX && h <= HEAD_BYTES, "{h}: cut in its line");
    open_row(cx, w, &view, id);
    settle(cx, w, 8);
    let tabs = files(cx, &view);
    assert_eq!((tabs.len(), tabs[0].anchor, tabs[0].col, tabs[0].sel), (1, None, None, None), "its anchor spent; nothing selected");
    let (shown, layout) = drawn(cx, &view);
    assert!(*shown == *text, "all of it");
    let parts: Vec<&str> = (0..layout.rows())
        .map(|ix| match layout.row(&shown, ix) {
            Some(Row::Line { n: 1, text }) if ix == 0 => text,
            Some(Row::More { n: 1, part, text }) if part == ix => text,
            r => panic!("row {ix}: {r:?}"),
        })
        .collect();
    assert_eq!(parts.len(), text.len().div_ceil(LINE_DRAW_MAX), "ASCII: a part each {LINE_DRAW_MAX} chars");
    assert!(parts.concat() == text && parts.iter().all(|p| p.len() <= LINE_DRAW_MAX), "all of it, in parts");
    // The first byte left out: its part, and that byte in it, in view.
    let p = h / LINE_DRAW_MAX;
    in_view(cx, w, &view, (1, p), LINE_DRAW_MAX, h % LINE_DRAW_MAX);
    let (sel, copied) = select_all_copy(cx, w, &view);
    assert_eq!(sel, Some((1, 1)));
    assert!(copied == text, "{} bytes copied of {}", copied.len(), text.len());
}

/// Shady #192 R192-01: find's current match far into one enormous line
/// (past the row's head, past the tab's first part): Open in viewer opens
/// at its line, selected, the part holding it at the top and the view
/// across at it: the match is in view.
#[gpui_kit::test]
fn find_opens_a_long_lines_part_holding_its_match_in_view(cx: &mut TestAppContext) {
    // Word 140,166: 1,494 bytes into its part (scrolled across to).
    let text = one_line(2 << 20).replacen("w0140166 ", "needle66 ", 1);
    let at = text.find("needle").expect("its match");
    assert_eq!(at % LINE_DRAW_MAX, 1494);
    let (w, view, _e) = window(cx, history(&text), 1200.);
    let id = row(cx, &view, ItemKind::User);
    from_top(cx, w, &view);
    find(cx, w, &view, "needle");
    let cur = view.read_with(cx, |v, _| (v.panes.cur.search.hits.total, v.panes.cur.search.cur.map(|m| (m.id, m.start as usize))));
    assert_eq!(cur, (1, Some((id, at))), "found, past the head");
    click(cx, w, &format!("plain-open {id}"));
    settle(cx, w, 8);
    let tabs = files(cx, &view);
    assert_eq!((tabs.len(), tabs[0].sel), (1, Some((1, 1))), "its line selected");
    let p = at / LINE_DRAW_MAX;
    assert!(p > 1);
    in_view(cx, w, &view, (1, p), LINE_DRAW_MAX, at % LINE_DRAW_MAX);
    // Its row's text there is the match's; placed right the first time
    // (its part shaped: R192-06).
    let (shown, layout) = drawn(cx, &view);
    assert!(matches!(layout.row(&shown, p), Some(Row::More { n: 1, part, text }) if part == p && text.contains("needle66")));
    // Where its part's own layout drew it: on that part's row (its text's
    // top), placed right the first time.
    let tab = view.read_with(cx, |v, _| v.model.tabs.visible().map(|t| t.id)).expect("a tab");
    let (seen, _, tries) = view.read_with(cx, |v, _| v.revealed(tab)).expect("drawn");
    let on = bounds(cx, w, format!("file-text 1.{p}")).expect("its part");
    assert!((seen.y - on.top()).abs() < px(1.) && seen.x > on.left(), "{seen:?} on {on:?}");
    assert_eq!(tries, 0, "never put right");
    // Scrolled away, opened at it again: back at it (placed again, never
    // taken as seen where it was).
    view.update(cx, |v, cx| {
        v.file_views.scroll[&tab].0.borrow().base_handle.set_offset(gpui_kit::point(px(0.), px(0.)));
        cx.notify();
    });
    settle(cx, w, 8);
    assert!(bounds(cx, w, format!("file-text 1.{p}")).is_none(), "scrolled away");
    view.update(cx, |v, cx| assert!(v.open_text(id, false, cx)));
    settle(cx, w, 8);
    in_view(cx, w, &view, (1, p), LINE_DRAW_MAX, at % LINE_DRAW_MAX);
}

/// Worker `sa_2` (`sleeper`) watched in the pane, its page of `events`
/// landed: its view's generation.
fn watched(cx: &mut TestAppContext, w: AnyWindowHandle, view: &Entity<AppView>, events: Value) -> u64 {
    view.update(cx, |v, cx| {
        let live = v.panes.cur.live;
        let now = std::time::Instant::now();
        let watch = &mut v.model.lives[live].watch;
        watch.open(&crate::watch::Candidate::of(2, "sleeper"), None, now);
        let _ = watch.take_poll(now);
        cx.notify();
    });
    settle(cx, w, 8);
    let (seq, sid) = attachment(cx, view);
    let page = json!({"handle_id": "sa_2", "subagent_id": 2, "agent_name": "sleeper", "status": "running", "steerable": true,
        "next_seq": 3, "more": false, "events": events});
    view.update(cx, |v, cx| {
        let reply = synaps_client::WatchReply::Page(Box::new(serde_json::from_value(page).expect("a page")));
        v.apply_batch(vec![Event::SubagentWatch { attach_seq: seq, session_id: sid, handle_id: "sa_2".into(), since: 0, reply }], cx);
    });
    cx.run_until_parked();
    settle(cx, w, 8);
    view.read_with(cx, |v, _| {
        let watch = &v.model.lives[v.panes.cur.live].watch;
        assert_eq!(watch.focus(), Some("sa_2"), "watched");
        watch.generation_of("sa_2").expect("its view")
    })
}

/// Shady #192 R192-02: a worker's view's long reply draws Open in viewer
/// too, and opens the worker's text, keyed by its view (never the
/// session's row of that id, whose text stays its own); find's match past
/// its head opens at its line. In the worker's own tab: the same view, the
/// same text.
#[gpui_kit::test]
fn a_workers_long_rows_open_in_the_viewer_as_its_own(cx: &mut TestAppContext) {
    let mine = big(2 << 20);
    let (w, view, _e) = window(cx, history(&mine), tall());
    // A running worker's last reply streams: it grows into view as it
    // comes (motion). Static here: all of it laid out at once.
    super::motion_level(cx, &view, crate::motion::Level::Off);
    view.update(cx, |v, cx| {
        v.plain_rows = true;
        cx.notify();
    });
    settle(cx, w, 8);
    let session_row = row(cx, &view, ItemKind::User);
    view.update(cx, |v, cx| assert!(v.open_text(session_row, true, cx)));
    let session_key = key(&files(cx, &view)[0]);
    assert_eq!(session_key.worker, None);
    let to_session = |cx: &mut TestAppContext| {
        view.update(cx, |v, cx| {
            let ix = v.model.tabs.iter().position(|t| t.kind == crate::tabs::Kind::Session).expect("the session's tab");
            v.focus_tab(ix);
            cx.notify();
        });
        settle(cx, w, 8);
    };
    to_session(cx);
    // The worker's reply: long, `needle` far past its head.
    let theirs = big(1 << 20).replacen("00030000 lorem", "00030000 needle", 1);
    let generation = watched(cx, w, &view, json!([{"kind": "text", "text": theirs}]));
    let id = row(cx, &view, ItemKind::Assistant);
    assert!(head(cx, &view, id).is_some(), "its head");
    from_top(cx, w, &view);
    let open = bounds(cx, w, format!("plain-open {id}")).expect("Open in viewer drawn");
    let vb = view.read_with(cx, |v, _| v.panes.cur.list.viewport_bounds());
    assert!(open.top() >= vb.top() && open.bottom() <= vb.bottom(), "{open:?} in view {vb:?}");
    click(cx, w, &format!("plain-open {id}"));
    let tabs = files(cx, &view);
    assert_eq!(tabs.len(), 2, "the session's, and the reusable tab");
    let k = tabs.iter().map(key).find(|k| k.worker.is_some()).expect("the worker's");
    assert_eq!((k.worker, k.row, k.len), (Some(generation), id, theirs.len()));
    assert_ne!(k, session_key);
    assert!(shown_text(cx, &view).1 == theirs, "the worker's text");
    // The session's tab's text: its own still.
    let session_tab =
        view.read_with(cx, |v, _| v.model.tabs.iter().find(|t| t.file.as_ref().is_some_and(|f| f.own)).map(|t| t.id)).expect("its tab");
    view.update(cx, |v, cx| {
        let ix = v.model.tabs.iter().position(|t| t.id == session_tab).expect("its tab");
        v.focus_tab(ix);
        cx.notify();
    });
    settle(cx, w, 8);
    assert!(shown_text(cx, &view).1 == mine, "the session's text");
    // Find in the worker's view: its match past the head.
    to_session(cx);
    from_top(cx, w, &view);
    find(cx, w, &view, "needle");
    let cur = view.read_with(cx, |v, _| v.panes.cur.search.cur.map(|m| (m.id, m.start as usize)));
    assert_eq!(cur, Some((id, theirs.find("needle").expect("it"))), "the worker's row's match");
    click(cx, w, &format!("plain-open {id}"));
    let reusable = |cx: &mut TestAppContext| files(cx, &view).into_iter().find(|t| !t.own).expect("the reusable tab");
    assert_eq!((key(&reusable(cx)), reusable(cx).sel), (k, Some((30_001, 30_001))), "its line selected");
    // Its number (five digits) fits its gutter, snugly: its padding and
    // a digit's room to spare at most.
    let (number, gutter) =
        (bounds(cx, w, "file-number 30001".into()).expect("its number"), bounds(cx, w, "file-gutter 30001".into()).expect("its gutter"));
    assert!(number.left() >= gutter.left() && number.right() <= gutter.right() - px(12.), "{number:?} in {gutter:?}");
    assert!(gutter.size.width - number.size.width <= px(12. + 24.) + number.size.width / 5., "{number:?} snug in {gutter:?}");
    // The worker in its own tab: the same view, the same text.
    to_session(cx);
    view.update(cx, |v, cx| v.open_worker_tab(&crate::wtabs::Who::new(2, "sleeper", None), cx));
    settle(cx, w, 8);
    let in_tab = view.read_with(cx, |v, _| {
        let watch = &v.model.lives[v.panes.cur.live].watch;
        (v.model.tabs.visible().map(|t| t.kind), watch.in_tab(), watch.generation_of("sa_2"))
    });
    assert_eq!(in_tab, (Some(crate::tabs::Kind::Worker), true, Some(generation)));
    open_row(cx, w, &view, id);
    assert_eq!(key(&reusable(cx)), k, "the same text, the same tab");
}

/// Shady #192 R192-04: a message's text the index let go of (past
/// [`crate::wirefiles::TEXTS_MAX`] kept after it) says the desk no longer
/// keeps it, never that it isn't on the wire.
#[gpui_kit::test]
fn a_text_let_go_of_says_it_is_no_longer_kept(cx: &mut TestAppContext) {
    let text = big(64 << 10);
    let (w, view, _e) = window(cx, history(&text), tall());
    let id = row(cx, &view, ItemKind::User);
    view.update(cx, |v, cx| assert!(v.open_text(id, false, cx)));
    settle(cx, w, 8);
    let words = |cx: &mut TestAppContext| {
        view.update(cx, |v, _| {
            let t = v.model.tabs.visible().cloned().expect("a tab");
            v.file_words(t.id, &t.file.expect("a file tab")).lines
        })
    };
    assert!(!words(cx).iter().any(|l| l == crate::wirefiles::EVICTED), "{:?}", words(cx));
    view.update(cx, |v, _| {
        let lineage = v.model.tabs.visible().and_then(|t| t.file.as_ref()).map(|f| f.lineage.clone()).expect("its lineage");
        for i in 0..crate::wirefiles::TEXTS_MAX as u64 {
            let t: std::sync::Arc<str> = format!("another text {i}").into();
            assert!(v.model.open_files.wire.keep_text(&lineage, TextKey::of(None, 1000 + i, &t), t, None));
        }
    });
    settle(cx, w, 8);
    let lines = words(cx);
    assert!(lines.iter().any(|l| l == crate::wirefiles::EVICTED), "{lines:?}");
    assert!(!lines.iter().any(|l| l == crate::wirefiles::NOT_ON_WIRE), "{lines:?}");
}

/// A message's text drawn in parts is never highlighted (its rows aren't
/// lines): a Python script's, under the highlighting cap. Its long line
/// second: the first byte left out is counted from that line's start.
#[gpui_kit::test]
fn a_parted_text_is_never_highlighted(cx: &mut TestAppContext) {
    let shebang = "#!/usr/bin/env python3\n";
    let text = format!("{shebang}{}\n", one_line(64 << 10));
    let (w, view, _e) = window(cx, history(&text), tall());
    let id = row(cx, &view, ItemKind::User);
    let h = head(cx, &view, id).expect("cut").len();
    view.update(cx, |v, cx| assert!(v.open_text(id, false, cx)));
    settle(cx, w, 8);
    // The first byte left out: line 2's byte `h - 23`, its part at the top
    // and it a third of the way across.
    let col = h - shebang.len();
    in_view(cx, w, &view, (2, col / LINE_DRAW_MAX), LINE_DRAW_MAX, col % LINE_DRAW_MAX);
    let (parted, plain) = view.update(cx, |v, _| {
        let t = v.model.tabs.visible().cloned().expect("a tab");
        let (key, _, layout) = v.file_words(t.id, &t.file.expect("a file tab")).body.expect("drawn");
        (layout.parted(), matches!(v.model.open_files.views.hl(key), Some(crate::viewcache::Hl::Plain)))
    });
    assert!(parted && plain, "parted {parted}, plain {plain}");
    // At its top: the long line's number on its first row, not its parts'
    // (the last drawn's bounds are kept).
    view.update(cx, |v, cx| {
        let tab = v.model.tabs.visible().map(|t| t.id).expect("a tab");
        let s = v.file_views.scroll.get(&tab).expect("its scroll").0.borrow();
        s.base_handle.set_offset(gpui_kit::point(px(0.), px(0.)));
        cx.notify();
    });
    settle(cx, w, 8);
    let number = bounds(cx, w, "file-number 2".into()).expect("its number");
    let (first, part) = (bounds(cx, w, "file-text 2".into()).expect("line 2"), bounds(cx, w, "file-text 2.1".into()).expect("its part 1"));
    assert!((number.top() - first.top()).abs() < px(1.) && part.top() > first.top(), "{number:?} on {first:?}");
    let lang = crate::filetext::language("your message", &text, &Layout::whole(&text)).map(|l| l.name.as_str());
    assert_eq!(lang, Some("Python"), "a file of it would be");
}

/// Shady #192 R192-06: a byte's first placement across is checked where
/// its row drew it, and put right (here put wrong on purpose: at its
/// line's start, the match 11,000 px on); its anchor is let go of only
/// once it's in view.
#[gpui_kit::test]
fn a_match_placed_wrong_is_put_right_once_its_row_is_drawn(cx: &mut TestAppContext) {
    let text = one_line(2 << 20).replacen("w0140166 ", "needle66 ", 1);
    let at = text.find("needle").expect("its match");
    let (w, view, _e) = window(cx, history(&text), 1200.);
    let id = row(cx, &view, ItemKind::User);
    from_top(cx, w, &view);
    find(cx, w, &view, "needle");
    view.update(cx, |v, _| v.file_views.misplace = Some(0.));
    click(cx, w, &format!("plain-open {id}"));
    settle(cx, w, 8);
    let tabs = files(cx, &view);
    assert_eq!((tabs[0].anchor, tabs[0].col, tabs[0].sel), (None, None, Some((1, 1))), "its anchor let go of, in view");
    in_view(cx, w, &view, (1, at / LINE_DRAW_MAX), LINE_DRAW_MAX, at % LINE_DRAW_MAX);
    let tab = view.read_with(cx, |v, _| v.model.tabs.visible().map(|t| t.id)).expect("a tab");
    let tries = view.read_with(cx, |v, _| v.revealed(tab).map(|r| r.2));
    assert_eq!(tries, Some(1), "put right once drawn, then seen in view");
}

/// Shady #192 R192-06: a match in a text's last part, its row as low as
/// the list goes (scrolled to the top as far as it can: at its bottom), is
/// in view as placed, never put right.
#[gpui_kit::test]
fn a_match_in_a_texts_last_row_is_in_view_as_placed(cx: &mut TestAppContext) {
    let text = format!("{}needle", one_line(300_000));
    let at = text.find("needle").expect("its match");
    let (w, view, _e) = window(cx, history(&text), 1200.);
    let id = row(cx, &view, ItemKind::User);
    from_top(cx, w, &view);
    find(cx, w, &view, "needle");
    view.update(cx, |v, cx| assert!(v.open_text(id, false, cx)));
    settle(cx, w, 8);
    let p = at / LINE_DRAW_MAX;
    let (shown, layout) = drawn(cx, &view);
    assert_eq!(layout.rows(), p + 1, "its last part");
    let tab = view.read_with(cx, |v, _| v.model.tabs.visible().map(|t| t.id)).expect("a tab");
    let rows = bounds(cx, w, format!("file-rows {tab}")).expect("its rows");
    let last = bounds(cx, w, format!("file-text 1.{p}")).expect("its part");
    assert!((last.bottom() - rows.bottom()).abs() < px(20.), "{last:?} at the bottom of {rows:?}");
    let (seen, b, tries) = view.read_with(cx, |v, _| v.revealed(tab)).expect("drawn");
    assert!(b.contains(&seen) && tries == 0, "{seen:?} in {b:?}, put right {tries} times");
    let tabs = files(cx, &view);
    assert_eq!((tabs[0].anchor, tabs[0].col), (None, None));
    assert!(layout.row(&shown, p).is_some_and(|r| matches!(r, Row::More { text, .. } if text.ends_with("needle"))));
}

/// A short line, then an enormous one with `needle` 1,494 bytes into its
/// part 630: the window, its row, and where the match is in its line. The
/// list measures its width from the short line (put so on purpose, as a
/// fallback font can draw a part wider than the row its columns choose).
fn past_the_measured_row(cx: &mut TestAppContext) -> (AnyWindowHandle, Entity<AppView>, u64, usize) {
    let long = one_line(2 << 20).replacen("w0140166 ", "needle66 ", 1);
    let at = long.find("needle").expect("its match");
    let (w, view, _e) = window(cx, history(&format!("a short line\n{long}")), 1200.);
    let id = row(cx, &view, ItemKind::User);
    from_top(cx, w, &view);
    find(cx, w, &view, "needle");
    view.update(cx, |v, _| v.file_views.ruler = Some((0, 0)));
    (w, view, id, at)
}

/// What file tab `tab`'s list scrolls across ends where line 2's part
/// `p` does (the widest row).
fn extent_holds(cx: &mut TestAppContext, w: AnyWindowHandle, view: &Entity<AppView>, tab: u64, p: usize) {
    let rows = bounds(cx, w, format!("file-rows {tab}")).expect("its rows");
    let part = bounds(cx, w, format!("file-text 2.{p}")).expect("its part");
    let (max, off) = view.read_with(cx, |v, _| {
        let s = v.file_views.scroll[&tab].0.borrow();
        (s.base_handle.max_offset().x, s.base_handle.offset().x)
    });
    let end = rows.left() + off + max + rows.size.width;
    assert!((part.right() - end).abs() <= px(1.), "its part {part:?}: the list's extent ends at {end:?}");
}

/// Shady #192 round 3: a match in a part wider than the row the list
/// measures its width from is placed right the first time: its part's
/// shaped width held in the list's extent, never clamped short of it; and
/// held after its anchor is let go of (the match stays in view).
#[gpui_kit::test]
fn a_part_wider_than_the_measured_row_is_held_in_the_extent(cx: &mut TestAppContext) {
    let (w, view, id, at) = past_the_measured_row(cx);
    view.update(cx, |v, cx| assert!(v.open_text(id, false, cx)));
    settle(cx, w, 8);
    let p = at / LINE_DRAW_MAX;
    assert_eq!((p, at % LINE_DRAW_MAX), (630, 1494));
    in_view(cx, w, &view, (2, p), LINE_DRAW_MAX, at % LINE_DRAW_MAX);
    let tab = view.read_with(cx, |v, _| v.model.tabs.visible().map(|t| t.id)).expect("a tab");
    let tries = view.read_with(cx, |v, _| v.revealed(tab).map(|r| r.2));
    assert_eq!(tries, Some(0), "placed right the first time");
    let tabs = files(cx, &view);
    assert_eq!((tabs[0].anchor, tabs[0].col), (None, None), "its anchor let go of, in view");
    // The list scrolls across all of its part, and still does: the match
    // where it was put.
    extent_holds(cx, w, &view, tab, p);
    settle(cx, w, 8);
    in_view(cx, w, &view, (2, p), LINE_DRAW_MAX, at % LINE_DRAW_MAX);
}

/// Shady #192 round 3: a match drawn out of view past the list's extent
/// (its first placement put wrong on purpose, at its line's start, its
/// part's width left out of the extent): its row as drawn is held in the
/// extent and the match put right, in view the next frame: that frame
/// widened the extent, never counted as a try (drawn outside, it's let go
/// of only with nothing left to hold).
#[gpui_kit::test]
fn a_match_drawn_past_the_extent_widens_it_and_is_put_right(cx: &mut TestAppContext) {
    let (w, view, id, at) = past_the_measured_row(cx);
    view.update(cx, |v, _| (v.file_views.misplace, v.file_views.unheld) = (Some(0.), true));
    view.update(cx, |v, cx| assert!(v.open_text(id, false, cx)));
    settle(cx, w, 8);
    let p = at / LINE_DRAW_MAX;
    in_view(cx, w, &view, (2, p), LINE_DRAW_MAX, at % LINE_DRAW_MAX);
    let tab = view.read_with(cx, |v, _| v.model.tabs.visible().map(|t| t.id)).expect("a tab");
    let tries = view.read_with(cx, |v, _| v.revealed(tab).map(|r| r.2));
    assert_eq!(tries, Some(0), "put right once drawn, widening the extent: not a try");
    let tabs = files(cx, &view);
    assert_eq!((tabs[0].anchor, tabs[0].col), (None, None), "its anchor let go of, in view");
    extent_holds(cx, w, &view, tab, p);
    settle(cx, w, 8);
    in_view(cx, w, &view, (2, p), LINE_DRAW_MAX, at % LINE_DRAW_MAX);
}

/// Shady #192 R192-08: a part wider than the row the list measures its
/// width from (put so on purpose, as a fallback font can draw one), never
/// brought into view by an anchor (the tab opened at a short line): scrolled
/// down to by hand, its row as drawn is held in the list's extent, and
/// scrolled across as far as the list goes, its end is seen.
#[gpui_kit::test]
fn a_wide_part_scrolled_to_by_hand_is_held_in_the_extent(cx: &mut TestAppContext) {
    // 600 short lines, then one of 64 KiB: the head its first 512 lines.
    let text = format!("{}{}", big(600 * 27), one_line(64 << 10));
    let (w, view, _e) = window(cx, history(&text), 1200.);
    let id = row(cx, &view, ItemKind::User);
    view.update(cx, |v, _| v.file_views.ruler = Some((0, 0)));
    view.update(cx, |v, cx| assert!(v.open_text(id, false, cx)));
    settle(cx, w, 8);
    assert!(bounds(cx, w, "file-line 513".into()).is_some(), "opened at the first line left out");
    let tab = view.read_with(cx, |v, _| v.model.tabs.visible().map(|t| t.id)).expect("a tab");
    let ix = drawn(cx, &view).1.row_of_line(601).expect("the long line's row");
    // Down to its third part, by hand.
    view.update(cx, |v, cx| {
        v.file_views.scroll[&tab].scroll_to_item_strict(ix + 2, gpui_kit::ScrollStrategy::Top);
        cx.notify();
    });
    settle(cx, w, 8);
    // Across as far as the list goes, by hand.
    view.update(cx, |v, cx| {
        let s = v.file_views.scroll[&tab].0.borrow();
        let max = s.base_handle.max_offset();
        s.base_handle.set_offset(gpui_kit::point(-max.x, s.base_handle.offset().y));
        cx.notify();
    });
    settle(cx, w, 8);
    let rows = bounds(cx, w, format!("file-rows {tab}")).expect("its rows");
    let part = bounds(cx, w, "file-text 601.2".into()).expect("its part");
    assert!(part.right() >= rows.left() && part.right() <= rows.right() + px(1.), "{part:?}: its end seen in {rows:?}");
}

/// How wide what file tab `tab`'s list scrolls across is.
fn extent(cx: &mut TestAppContext, w: AnyWindowHandle, view: &Entity<AppView>, tab: u64) -> gpui_kit::Pixels {
    let rows = bounds(cx, w, format!("file-rows {tab}")).expect("its rows");
    view.read_with(cx, |v, _| v.file_views.scroll[&tab].0.borrow().base_handle.max_offset().x) + rows.size.width
}

/// Across as far as file tab `tab`'s list goes now, by hand (its width as
/// last laid out), drawn once.
fn across(cx: &mut TestAppContext, view: &Entity<AppView>, tab: u64) {
    view.update(cx, |v, cx| {
        let s = v.file_views.scroll[&tab].0.borrow();
        let max = s.base_handle.max_offset();
        s.base_handle.set_offset(gpui_kit::point(-max.x, s.base_handle.offset().y));
        cx.notify();
    });
}

/// R192-08 frame by frame: scrolled to by hand, the long line's full parts
/// and then its last, narrower, both drawn wider than the list: the widest
/// is held the frame after they're drawn (across as far as the list goes
/// then, a full part's end is seen); held, no row asks for a frame again.
#[gpui_kit::test]
fn a_wide_part_is_held_the_frame_after_its_drawn_then_no_frame_is_asked(cx: &mut TestAppContext) {
    let text = format!("{}{}", big(600 * 27), one_line(64 << 10));
    let (w, view, _e) = window(cx, history(&text), 1200.);
    let id = row(cx, &view, ItemKind::User);
    view.update(cx, |v, _| v.file_views.ruler = Some((0, 0)));
    view.update(cx, |v, cx| assert!(v.open_text(id, false, cx)));
    settle(cx, w, 8);
    let tab = view.read_with(cx, |v, _| v.model.tabs.visible().map(|t| t.id)).expect("a tab");
    let ix = drawn(cx, &view).1.row_of_line(601).expect("the long line's row");
    // Drawn (the update's frame), then the frame after.
    view.update(cx, |v, cx| {
        v.file_views.scroll[&tab].scroll_to_item_strict(ix + 2, gpui_kit::ScrollStrategy::Top);
        cx.notify();
    });
    cx.update_window(w, |_, window, cx| window.simulate_next_frame(cx)).expect("the window");
    let last = bounds(cx, w, format!("file-text 601.{}", (64 << 10) / LINE_DRAW_MAX)).expect("its last part");
    let part = bounds(cx, w, "file-text 601.2".into()).expect("a full part");
    assert!(last.size.width < part.size.width - px(100.), "{last:?}: narrower than {part:?}");
    across(cx, &view, tab);
    let (rows, part) =
        (bounds(cx, w, format!("file-rows {tab}")).expect("its rows"), bounds(cx, w, "file-text 601.2".into()).expect("its part"));
    assert!(part.right() >= rows.left() && part.right() <= rows.right() + px(1.), "{part:?}: its end seen in {rows:?}");
    let frames = settle(cx, w, 8);
    let asked = view.read_with(cx, |v, _| v.file_views.asked(tab));
    assert_eq!(asked, None, "held: no row says it's drawn wider again ({frames} frames)");
}

/// R192-08 at the edge: a part only two columns wider than the measured
/// row, scrolled to by hand: held (its end seen as far across as the list
/// goes), and then no row asks for a frame again.
#[gpui_kit::test]
fn a_part_just_wider_than_the_measured_row_is_held_too(cx: &mut TestAppContext) {
    let text = format!("{}{}", big(600 * 27), one_line(64 << 10));
    let (w, view, _e) = window(cx, history(&text), 1200.);
    let id = row(cx, &view, ItemKind::User);
    view.update(cx, |v, _| v.file_views.ruler = Some((LINE_DRAW_MAX - 2, 0)));
    view.update(cx, |v, cx| assert!(v.open_text(id, false, cx)));
    settle(cx, w, 8);
    let tab = view.read_with(cx, |v, _| v.model.tabs.visible().map(|t| t.id)).expect("a tab");
    let short = extent(cx, w, &view, tab);
    let ix = drawn(cx, &view).1.row_of_line(601).expect("the long line's row");
    view.update(cx, |v, cx| {
        v.file_views.scroll[&tab].scroll_to_item_strict(ix + 2, gpui_kit::ScrollStrategy::Top);
        cx.notify();
    });
    settle(cx, w, 8);
    across(cx, &view, tab);
    settle(cx, w, 8);
    let rows = bounds(cx, w, format!("file-rows {tab}")).expect("its rows");
    let part = bounds(cx, w, "file-text 601.2".into()).expect("its part");
    assert!(part.right() >= rows.left() && part.right() <= rows.right() + px(1.), "{part:?}: its end seen in {rows:?}");
    // Two columns short before (as laid out from the ruler), no more.
    let col = part.size.width / LINE_DRAW_MAX as f32;
    let grew = extent(cx, w, &view, tab) - short;
    assert!(grew > px(1.) && grew < col * 4., "the extent grew {grew:?} (a column {col:?})");
    let frames = settle(cx, w, 8);
    let asked = view.read_with(cx, |v, _| v.file_views.asked(tab));
    assert_eq!(asked, None, "held: no row says it's drawn wider again ({frames} frames)");
}

/// Shady #192 R192-06 with this platform's real text system and its
/// fallback fonts (`--features stills` links the real platform; CI's real
/// text job installs Noto CJK and Noto Color Emoji): find's match late in
/// a part of a line of ideographs, kana and emoji opens in view, where the
/// part as drawn put it (its own layout's, not a sum of advances).
#[cfg(feature = "stills")]
#[test]
fn real_text_a_late_match_in_a_line_of_cjk_and_emoji_opens_in_view() {
    with_real_text("real_text_cjk", late_match_in_cjk);
}

/// Shady #192 round 3 with the real text system: the row a list measures
/// its width from is chosen by columns (two a wide char), and a fallback
/// font can draw a wide char wider than two of the mono face's columns
/// (DejaVu Sans's 😴, 1.6 em; two columns are 1.2): a part of 😴 and
/// ideographs, fewer columns than a part of ideographs alone, is drawn
/// wider than it. A match at that part's end, past where the measured row
/// ends, opens in view: its part held in the list's extent.
#[cfg(feature = "stills")]
#[test]
fn real_text_a_match_in_an_emoji_part_wider_than_the_measured_row_opens_in_view() {
    with_real_text("real_text_wide", past_the_measured_row_in_emoji);
}

/// `test` with this platform's real text system.
#[cfg(feature = "stills")]
fn with_real_text(name: &'static str, test: fn(&mut TestAppContext)) {
    gpui_kit::run_test(
        1,
        &[],
        0,
        &mut |dispatcher, _| {
            let text = gpui_kit::platform::current_platform(true).text_system();
            let mut cx = TestAppContext::build_with_text_system(dispatcher.clone(), Some(name), text);
            test(&mut cx);
            cx.run_until_parked();
            cx.update(|cx| {
                cx.background_executor().forbid_parking();
                cx.quit();
            });
            cx.run_until_parked();
        },
        None,
    );
}

#[cfg(feature = "stills")]
fn late_match_in_cjk(cx: &mut TestAppContext) {
    // Seven ideographs and kana and an emoji, again and again (no cluster
    // spans a part's end: parts of 2,000 chars): `needle` 1,500 chars into
    // part 6, past the head (32 KiB: 3 bytes a char and more).
    let unit = "漢字かな交じり😀";
    let before: String = unit.chars().cycle().take(6 * LINE_DRAW_MAX + 1500).collect();
    let text = format!("{before}needle{}", unit.repeat(400));
    let (w, view, _e) = window(cx, history(&text), 1200.);
    // The fallback is real: an ideograph is wider than the mono face's `m`,
    // an emoji too.
    let (han, smile, m) = cx
        .update_window(w, |_, window, _| {
            let width = |s: &str| {
                let run = gpui_kit::TextRun {
                    len: s.len(),
                    font: gpui_kit::font(crate::fonts::MONO),
                    color: gpui_kit::Hsla::default(),
                    background_color: None,
                    underline: None,
                    strikethrough: None,
                };
                f32::from(window.text_system().shape_line(s.to_string().into(), px(14.), &[run], None).width)
            };
            (width("漢"), width("😀"), width("m"))
        })
        .expect("the window");
    assert!(han > 1.3 * m && smile > 1.3 * m, "no CJK or emoji fallback ({han}, {smile} vs {m}): install Noto CJK and Noto Color Emoji");
    let id = row(cx, &view, ItemKind::User);
    let at = text.find("needle").expect("its match");
    assert!(at > head(cx, &view, id).expect("cut").len(), "past the head");
    from_top(cx, w, &view);
    find(cx, w, &view, "needle");
    // Opened at find's match (its row's Open in viewer, clicked elsewhere:
    // here the head, wrapped as real text wraps, is taller than the window).
    view.update(cx, |v, cx| assert!(v.open_text(id, false, cx)));
    settle(cx, w, 12);
    let (shown, layout) = drawn(cx, &view);
    assert!(
        matches!(layout.row(&shown, 6), Some(Row::More { n: 1, part: 6, text }) if text.chars().count() == LINE_DRAW_MAX && text.contains("needle"))
    );
    let tab = view.read_with(cx, |v, _| v.model.tabs.visible().map(|t| t.id)).expect("a tab");
    let (p, b, tries) = view.read_with(cx, |v, _| v.revealed(tab)).expect("its part drawn");
    assert!(tries <= 1, "seen in view, put right at most once: {tries}");
    let row = bounds(cx, w, "file-text 1.6".into()).expect("its part on screen");
    assert!(p.x >= row.left() && (p.y - row.top()).abs() < px(1.), "the match at {p:?} on its part {row:?}");
    // In view: the match and its six letters.
    assert!(b.left() <= p.x && p.x + px(6. * m) <= b.right(), "the match at {p:?}: out of view {b:?}");
}

#[cfg(feature = "stills")]
fn past_the_measured_row_in_emoji(cx: &mut TestAppContext) {
    // 600 short lines (past the head's 512), then line 601: a part of
    // ideographs and kana (4,000 columns: the row the list measures), then
    // one of 😴 and ideographs (3,994 columns) ending in `needle`.
    let lines: String = (1..=600).map(|i| format!("line {i}\n")).collect();
    let han: String = "漢字かな交じり文".chars().cycle().take(LINE_DRAW_MAX).collect();
    let wide = format!("{}needle", "😴漢".repeat(997));
    assert_eq!(wide.chars().count(), LINE_DRAW_MAX);
    let text = format!("{lines}{han}{wide}");
    let (w, view, _e) = window(cx, history(&text), 1200.);
    let id = row(cx, &view, ItemKind::User);
    let at = text.find("needle").expect("its match");
    assert!(at > head(cx, &view, id).expect("cut").len(), "past the head");
    from_top(cx, w, &view);
    find(cx, w, &view, "needle");
    view.update(cx, |v, cx| assert!(v.open_text(id, false, cx)));
    settle(cx, w, 12);
    let (shown, layout) = drawn(cx, &view);
    let (cols, ix) = layout.widest();
    assert!(matches!(layout.row(&shown, ix), Some(Row::Line { n: 601, text }) if text == han), "measured: row {ix}, {cols} columns");
    assert!(matches!(layout.row(&shown, ix + 1), Some(Row::More { n: 601, part: 1, text }) if text == wide));
    // As the rows shape them (their face and size): the match is drawn past
    // where the measured row ends (its text, its ruler of `0`s).
    let size = cx.update(|cx| crate::theme::metrics(cx).mono);
    let (measured, needle) = cx
        .update_window(w, |_, window, _| {
            let shaped = |s: &str| {
                let run = gpui_kit::TextRun {
                    len: s.len(),
                    font: gpui_kit::font(crate::fonts::MONO),
                    color: gpui_kit::Hsla::default(),
                    background_color: None,
                    underline: None,
                    strikethrough: None,
                };
                window.text_system().shape_line(s.to_string().into(), px(size), &[run], None)
            };
            let measured = shaped(&han).width.max(shaped(&"0".repeat(cols)).width);
            (f32::from(measured), f32::from(shaped(&wide).x_for_index(wide.len() - "needle".len())))
        })
        .expect("the window");
    assert!(
        needle > measured + 100.,
        "the match {needle} px into its part, the measured row {measured} px: install DejaVu Sans and Noto CJK"
    );
    let tab = view.read_with(cx, |v, _| v.model.tabs.visible().map(|t| t.id)).expect("a tab");
    let (p, b, tries) = view.read_with(cx, |v, _| v.revealed(tab)).expect("its part drawn");
    let part = bounds(cx, w, "file-text 601.1".into()).expect("its part");
    assert!(p.x >= part.left() && (p.y - part.top()).abs() < px(1.), "the match at {p:?} on its part {part:?}");
    assert!(
        b.left() <= p.x && p.x < b.right(),
        "the match at {p:?}: out of view {b:?} (measured row {measured} px, the match {needle} px in)"
    );
    assert_eq!(tries, 0, "placed right the first time: its part held in the extent");
    let tabs = files(cx, &view);
    assert_eq!((tabs[0].anchor, tabs[0].col), (None, None), "its anchor let go of, in view");
}
