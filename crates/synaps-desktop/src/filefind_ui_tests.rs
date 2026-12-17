//! Go To's FILES and the transcript's links to files (file-viewer DESIGN
//! §5, §7.2; P2a): every path key of the attached sessions in Go To,
//! newest sighting first, each with what its newest content carried; a
//! row opens its file by Enter or a click, in a tab of its own by
//! Ctrl/Cmd+Enter, a Ctrl/Cmd click or a middle click; the list is made
//! only when the wire changed. A code span or a Markdown link whose path
//! is a key of the pane's session's index (`:line` taking the tab there)
//! opens it the same ways; nothing else is a link, and a path that
//! becomes a key becomes one.
//!
//! The demo's [`SID`] session: a range read and an edit of
//! `token_store.rs`, an edit of `session.rs`, a write of
//! `tests/refresh_race.rs`, then a shell command touching `retry.rs` and
//! `lib.rs`.

use gpui_kit::{AnyWindowHandle, AppContext as _, Entity, Modifiers, MouseButton, Point, TestAppContext, VisualTestContext, point, px};
use serde_json::json;

use super::answer_tests::{land, play};
use super::images_ui_tests::{bounds, open};
use super::keys_tests::press as key;
use super::settle;
use crate::app::AppView;
use crate::demo::{CWD, SID};
use crate::palette::{Group, Lead, Mode};
use crate::tabs::Kind;
use crate::wirefiles::Carried;

type Window = (AnyWindowHandle, Entity<AppView>, async_channel::Receiver<synaps_client::Event>);

fn demo(cx: &mut TestAppContext) -> Window {
    open(cx, SID, 2400.)
}

fn path(f: &str) -> String {
    format!("{CWD}/{f}")
}

/// Every pane's file tabs: the path as shown, whether it's a tab of its
/// own, and its line.
fn files(cx: &mut TestAppContext, view: &Entity<AppView>) -> Vec<(String, bool, Option<u64>)> {
    view.read_with(cx, |v, _| v.model.tabs.iter().filter_map(|t| t.file.as_ref()).map(|f| (f.raw.to_string(), f.own, f.anchor)).collect())
}

/// The session's tab on screen again.
fn back(cx: &mut TestAppContext, w: AnyWindowHandle, view: &Entity<AppView>) {
    view.update(cx, |v, cx| {
        let ix = v.model.tabs.iter().position(|t| t.kind == Kind::Session && t.session.as_deref() == Some(SID)).unwrap();
        v.focus_tab(ix);
        cx.notify();
    });
    cx.run_until_parked();
    settle(cx, w, 8);
}

/// Go To, open, `q` typed.
fn goto(cx: &mut TestAppContext, w: AnyWindowHandle, view: &Entity<AppView>, q: &str) {
    cx.update_window(w, |_, window, cx| {
        view.update(cx, |v, cx| {
            v.open_palette(Mode::GoTo, window, cx);
            v.palette_input.update(cx, |s, cx| s.set_value(q.to_string(), window, cx));
            if let Some(p) = v.palette.as_mut() {
                p.set_query(q);
            }
            cx.notify();
        })
    })
    .expect("the window");
    cx.run_until_parked();
    settle(cx, w, 8);
}

/// Go To's FILES rows (all of them, not just those shown): each title
/// and lead.
fn rows(cx: &mut TestAppContext, view: &Entity<AppView>) -> Vec<(String, Lead)> {
    view.read_with(cx, |v, _| {
        let p = v.palette.as_ref().expect("open");
        p.goto.iter().filter(|e| e.group == Group::Files).map(|e| (e.title.to_string(), e.lead)).collect()
    })
}

/// The shown row titled `name` (a FILES row), selected: its place.
fn select(cx: &mut TestAppContext, view: &Entity<AppView>, name: &str) -> usize {
    view.update(cx, |v, cx| {
        let p = v.palette.as_mut().expect("open");
        let k = (0..p.shown.len())
            .find(|&k| {
                let e = &p.entries()[p.shown[k]];
                e.group == Group::Files && e.title.as_ref() == name
            })
            .unwrap_or_else(|| panic!("{name} shown"));
        p.sel = k;
        cx.notify();
        k
    })
}

fn click(cx: &mut TestAppContext, w: AnyWindowHandle, at: Point<gpui_kit::Pixels>, button: MouseButton, modifiers: Modifiers) {
    let mut vcx = VisualTestContext::from_window(w, cx);
    vcx.simulate_mouse_move(at, None, modifiers);
    vcx.simulate_mouse_down(at, button, modifiers);
    vcx.simulate_mouse_up(at, button, modifiers);
    cx.run_until_parked();
    settle(cx, w, 8);
}

/// Shown FILES row `name` clicked with `button` and `modifiers`.
fn click_row(cx: &mut TestAppContext, w: AnyWindowHandle, view: &Entity<AppView>, name: &str, button: MouseButton, modifiers: Modifiers) {
    let k = select(cx, view, name);
    settle(cx, w, 8);
    let at = bounds(cx, w, format!("palette-row {k}")).unwrap_or_else(|| panic!("row {k} drawn")).center();
    click(cx, w, at, button, modifiers);
}

/// Every path key, newest sighting first, one row a path, each with what
/// its newest content carried; nothing typed, only the newest few, so
/// HISTORY still shows.
#[gpui_kit::test]
fn go_to_lists_every_path_key_newest_first_with_what_it_carried(cx: &mut TestAppContext) {
    let (w, view, _e) = demo(cx);
    goto(cx, w, &view, "");
    let rows = rows(cx, &view);
    let mut names: Vec<&str> = rows.iter().map(|r| r.0.as_str()).collect();
    let place = |n: &str| names.iter().position(|x| *x == n).unwrap_or_else(|| panic!("{n} listed: {names:?}"));
    // The write after the edit of session.rs, after the edits of
    // token_store.rs; the shell command's touches last of all.
    assert!(place("refresh_race.rs") < place("session.rs") && place("session.rs") < place("token_store.rs"), "{names:?}");
    assert!(place("lib.rs") < place("refresh_race.rs") && place("retry.rs") < place("refresh_race.rs"), "{names:?}");
    let lead = |n: &str| rows.iter().find(|r| r.0 == n).map(|r| r.1).unwrap();
    assert_eq!(lead("refresh_race.rs"), Lead::File(Carried::Complete), "a write payload");
    assert_eq!(lead("token_store.rs"), Lead::File(Carried::Partial), "lines 41–50 of a read; its edit carries none");
    assert_eq!(lead("session.rs"), Lead::File(Carried::Nothing), "only edited");
    assert_eq!(lead("lib.rs"), Lead::File(Carried::Nothing), "a shell touch");
    names.sort_unstable();
    names.dedup();
    assert_eq!(names.len(), rows.len(), "one row a path");
    let (meta, shown) = view.read_with(cx, |v, _| {
        let p = v.palette.as_ref().unwrap();
        let meta = p.goto.iter().find(|e| e.title.as_ref() == "refresh_race.rs").map(|e| e.meta.to_string()).unwrap();
        (meta, p.shown.iter().filter(|&&i| p.goto[i].group == Group::Files).count())
    });
    assert!(meta.contains("relay-gateway/crates/relay/tests/"), "its folder: {meta}");
    assert!(shown <= crate::palette::FILES_IDLE as usize && shown > 0, "{shown} shown with nothing typed");
    // Typed: all of them a query away.
    goto(cx, w, &view, ".rs");
    let n = view.read_with(cx, |v, _| {
        let p = v.palette.as_ref().unwrap();
        p.shown.iter().filter(|&&i| p.goto[i].group == Group::Files).count()
    });
    assert_eq!(n, rows.len());
}

/// Enter and a click open the file tab; Ctrl/Cmd+Enter, a Ctrl/Cmd click
/// and a middle click, a tab of its own.
#[gpui_kit::test]
fn a_files_row_opens_by_enter_or_a_click_and_its_own_tab_by_ctrl_or_middle(cx: &mut TestAppContext) {
    let (w, view, _e) = demo(cx);
    goto(cx, w, &view, "refresh_race");
    select(cx, &view, "refresh_race.rs");
    key(cx, w, "enter");
    assert!(view.read_with(cx, |v, _| v.palette.is_none()), "picked, it closes");
    assert_eq!(files(cx, &view), [(path("crates/relay/tests/refresh_race.rs"), false, None)]);
    assert_eq!(view.read_with(cx, |v, _| v.model.tabs.view()), Some(Kind::File), "on screen");
    back(cx, w, &view);
    goto(cx, w, &view, "token_store");
    select(cx, &view, "token_store.rs");
    key(cx, w, "secondary-enter");
    back(cx, w, &view);
    goto(cx, w, &view, "session.rs");
    click_row(cx, w, &view, "session.rs", MouseButton::Left, Modifiers::default());
    back(cx, w, &view);
    goto(cx, w, &view, "lib.rs");
    click_row(cx, w, &view, "lib.rs", MouseButton::Middle, Modifiers::default());
    back(cx, w, &view);
    goto(cx, w, &view, "retry.rs");
    let ctrl = cx.update(|cx| Modifiers::secondary_key(cx));
    click_row(cx, w, &view, "retry.rs", MouseButton::Left, ctrl);
    assert_eq!(
        files(cx, &view),
        [
            (path("crates/relay/src/session.rs"), false, None),
            (path("crates/relay/src/token_store.rs"), true, None),
            (path("crates/relay/src/lib.rs"), true, None),
            (path("crates/relay/src/retry.rs"), true, None),
        ],
        "the click reused the file tab; the rest have their own"
    );
}

/// The list is made when Go To opens and again only when the wire
/// changed: never in a frame that changed nothing, never while closed.
#[gpui_kit::test]
fn go_tos_files_are_made_only_when_the_wire_changes(cx: &mut TestAppContext) {
    let (w, view, _e) = demo(cx);
    let made = |cx: &mut TestAppContext| view.read_with(cx, |v, _| v.model.open_files.goto_made.get());
    let before = made(cx);
    goto(cx, w, &view, "");
    let opened = made(cx);
    assert_eq!(opened, before + 1, "made as it opens");
    for _ in 0..20 {
        cx.update_window(w, |_, window, _| window.refresh()).expect("the window");
        settle(cx, w, 8);
    }
    assert_eq!(made(cx), opened, "frames that changed nothing make nothing");
    let wrote = |name: &str, id: &str| {
        vec![
            json!({"role": "assistant", "content": [{"type": "tool_use", "id": id, "name": "write", "input": {"path": path(name), "content": "fn main() {}\n"}}]}),
            json!({"role": "user", "content": [{"type": "tool_result", "tool_use_id": id, "content": format!("Wrote {name}")}]}),
        ]
    };
    land(cx, w, &view, wrote("crates/relay/src/fresh.rs", "toolu_p2a1"));
    assert_eq!(made(cx), opened + 1, "the wire changed: made again, once");
    assert_eq!(rows(cx, &view).first().map(|r| r.0.clone()).as_deref(), Some("fresh.rs"), "the newest first");
    let open_now = made(cx);
    cx.update_window(w, |_, window, cx| view.update(cx, |v, cx| v.close_palette(window, cx))).expect("the window");
    land(cx, w, &view, wrote("crates/relay/src/later.rs", "toolu_p2a2"));
    play(cx, w, &view);
    assert_eq!(made(cx), open_now, "closed: never made");
}

// ── transcript links ─────────────────────────────────────────────────

/// A reply of `text` lands, its turn ends (the demo's session is mid-turn:
/// its last reply would be the one being written), and it plays out: its
/// item id.
fn reply(cx: &mut TestAppContext, w: AnyWindowHandle, view: &Entity<AppView>, text: &str) -> u64 {
    land(cx, w, view, vec![json!({"role": "assistant", "content": [{"type": "text", "text": text}]})]);
    idle(cx, view);
    play(cx, w, view);
    view.read_with(cx, |v, _| v.model.lives[v.panes.cur.live].shown().items().last().expect("an item").id)
}

/// The session's turn ends.
fn idle(cx: &mut TestAppContext, view: &Entity<AppView>) {
    view.update(cx, |v, cx| {
        let live = v.panes.cur.live;
        v.model.lives[live].transcript.set_busy(false);
        cx.notify();
    });
}

/// The reply being written (the last, mid-turn) is not read for links: it
/// is linked once its turn ends.
#[gpui_kit::test]
fn the_reply_being_written_is_linked_once_its_turn_ends(cx: &mut TestAppContext) {
    let (w, view, _e) = demo(cx);
    view.update(cx, |v, _| {
        let live = v.panes.cur.live;
        v.model.lives[live].transcript.set_busy(true);
    });
    land(cx, w, &view, vec![json!({"role": "assistant", "content": [{"type": "text", "text": "see `crates/relay/src/session.rs`"}]})]);
    play(cx, w, &view);
    let id = view.read_with(cx, |v, _| v.model.lives[v.panes.cur.live].shown().items().last().expect("an item").id);
    assert_eq!(drawn(cx, &view, id).0, "see `crates/relay/src/session.rs`", "not read while it is written");
    idle(cx, &view);
    play(cx, w, &view);
    assert_eq!(drawn(cx, &view, id).0, "see [`crates/relay/src/session.rs`](synaps-file:crates/relay/src/session.rs)");
}

/// Item `id`'s view: the source it parsed, and the text it draws.
fn drawn(cx: &mut TestAppContext, view: &Entity<AppView>, id: u64) -> (String, String) {
    view.read_with(cx, |v, cx| {
        let t = v.panes.cur.texts.borrow().view_of(id).expect("its view");
        let r = t.read(cx).rendered_text();
        (r.source().to_string(), r.as_str().to_string())
    })
}

/// A point on item `id`'s first line, `x` px in.
fn first_line(cx: &mut TestAppContext, view: &Entity<AppView>, id: u64, x: f32) -> Point<gpui_kit::Pixels> {
    let (b, line) = view
        .read_with(cx, |v, cx| v.panes.cur.texts.borrow().view_of(id).map(|t| (t.read(cx).bounds(), crate::theme::metrics(cx).body_line)))
        .expect("its view");
    point(b.left() + px(x), b.top() + px(line / 2.))
}

/// A code span whose path is a key is a link; its `:line` takes the tab
/// there; one that isn't a key, a fenced one or a word is not. A left
/// click opens the file tab, a middle or Ctrl/Cmd click a tab of its own,
/// a right click nothing.
#[gpui_kit::test]
fn a_code_span_that_is_a_key_is_a_link_that_opens_its_file(cx: &mut TestAppContext) {
    let (w, view, _e) = demo(cx);
    let text = "`crates/relay/tests/refresh_race.rs:3` and `crates/relay/src/nowhere.rs` and `x`\n\n\
                ```\n`crates/relay/src/session.rs`\n```";
    let id = reply(cx, w, &view, text);
    let (source, shown) = drawn(cx, &view, id);
    assert!(
        source.starts_with("[`crates/relay/tests/refresh_race.rs:3`](synaps-file:crates/relay/tests/refresh_race.rs%3A3) and"),
        "{source}"
    );
    assert_eq!(source.matches("synaps-file:").count(), 1, "one link: {source}");
    assert!(shown.starts_with("crates/relay/tests/refresh_race.rs:3 and crates/relay/src/nowhere.rs and x"), "no syntax drawn: {shown}");
    let at = first_line(cx, &view, id, 20.);
    click(cx, w, at, MouseButton::Right, Modifiers::default());
    assert!(files(cx, &view).is_empty(), "a right click opens nothing");
    click(cx, w, at, MouseButton::Left, Modifiers::default());
    assert_eq!(
        files(cx, &view).iter().map(|f| (f.0.clone(), f.1)).collect::<Vec<_>>(),
        [(path("crates/relay/tests/refresh_race.rs"), false)]
    );
    assert_eq!(view.read_with(cx, |v, _| v.link_refused.clone()), None);
    back(cx, w, &view);
    let middle = reply(cx, w, &view, "`crates/relay/src/token_store.rs` next");
    let at = first_line(cx, &view, middle, 20.);
    click(cx, w, at, MouseButton::Middle, Modifiers::default());
    back(cx, w, &view);
    let ctrl_id = reply(cx, w, &view, "`crates/relay/src/session.rs` too");
    let ctrl = cx.update(|cx| Modifiers::secondary_key(cx));
    let at = first_line(cx, &view, ctrl_id, 20.);
    click(cx, w, at, MouseButton::Left, ctrl);
    assert_eq!(
        files(cx, &view).iter().map(|f| (f.0.clone(), f.1)).collect::<Vec<_>>(),
        [
            (path("crates/relay/tests/refresh_race.rs"), false),
            (path("crates/relay/src/token_store.rs"), true),
            (path("crates/relay/src/session.rs"), true)
        ]
    );
    // Its `:line`: the tab opens at it (taken once it is drawn there).
    let anchor = view.update(cx, |v, cx| {
        assert!(v.open_spelled(SID, "crates/relay/tests/refresh_race.rs:3", false, cx));
        v.model.tabs.visible().and_then(|t| t.file.as_ref()).map(|f| f.anchor)
    });
    assert_eq!(anchor, Some(Some(3)));
    // Not a key, nothing opens (nothing probed): the line says so.
    assert!(!view.update(cx, |v, cx| v.open_spelled(SID, "crates/relay/src/nowhere.rs:3", false, cx)));
}

/// A code span becomes a link once its path is a key (the wire carried a
/// call of it), and not before.
#[gpui_kit::test]
fn a_path_that_becomes_a_key_becomes_a_link(cx: &mut TestAppContext) {
    let (w, view, _e) = demo(cx);
    let id = reply(cx, w, &view, "soon `crates/relay/src/fresh.rs`");
    assert!(!drawn(cx, &view, id).0.contains("synaps-file:"), "not a key yet");
    let scans = view.read_with(cx, |v, _| v.panes.cur.links.borrow().scans.get());
    for _ in 0..10 {
        cx.update_window(w, |_, window, _| window.refresh()).expect("the window");
        settle(cx, w, 8);
    }
    assert_eq!(view.read_with(cx, |v, _| v.panes.cur.links.borrow().scans.get()), scans, "at rest, no row looked at again");
    land(
        cx,
        w,
        &view,
        vec![
            json!({"role": "assistant", "content": [{"type": "tool_use", "id": "toolu_p2a3", "name": "write", "input": {"path": path("crates/relay/src/fresh.rs"), "content": "fn f() {}\n"}}]}),
            json!({"role": "user", "content": [{"type": "tool_result", "tool_use_id": "toolu_p2a3", "content": "Wrote crates/relay/src/fresh.rs"}]}),
        ],
    );
    play(cx, w, &view);
    assert!(
        drawn(cx, &view, id).0.contains("[`crates/relay/src/fresh.rs`](synaps-file:crates/relay/src/fresh.rs)"),
        "{:?}",
        drawn(cx, &view, id)
    );
}

/// Item `id`'s view's text, all of it selected: what a copy takes.
fn copied(cx: &mut TestAppContext, view: &Entity<AppView>, id: u64) -> String {
    view.update(cx, |v, cx| {
        let t = v.panes.cur.texts.borrow().view_of(id).expect("its view");
        t.update(cx, |t, cx| t.select_all(cx));
        t.read(cx).selected_text()
    })
}

/// R183-03 (Shady's review of #183): a reply whose lines end in lone CRs.
/// Its fenced block's code is drawn and copied as written, never made a
/// link; a key before the block is one, the block as it was.
#[gpui_kit::test]
fn a_code_block_of_lone_crs_is_drawn_and_copied_as_written(cx: &mut TestAppContext) {
    let (w, view, _e) = demo(cx);
    let text = "intro\r~~~\r`crates/relay/src/session.rs`\r~~~";
    let id = reply(cx, w, &view, text);
    let (source, shown) = drawn(cx, &view, id);
    assert_eq!(source, text, "handed as written");
    assert!(shown.contains("`crates/relay/src/session.rs`") && !shown.contains("synaps-file"), "{shown:?}");
    let copy = copied(cx, &view, id);
    assert!(copy.contains("`crates/relay/src/session.rs`") && !copy.contains("synaps-file") && !copy.contains("]("), "{copy:?}");
    for (text, linked) in [
        (
            "`crates/relay/src/session.rs`\r~~~\r`crates/relay/src/session.rs`\r~~~",
            "[`crates/relay/src/session.rs`](synaps-file:crates/relay/src/session.rs)\r~~~\r`crates/relay/src/session.rs`\r~~~",
        ),
        (
            "`crates/relay/src/session.rs`\r\n~~~\n`crates/relay/src/session.rs`\r~~~",
            "[`crates/relay/src/session.rs`](synaps-file:crates/relay/src/session.rs)\r\n~~~\n`crates/relay/src/session.rs`\r~~~",
        ),
    ] {
        let id = reply(cx, w, &view, text);
        assert_eq!(drawn(cx, &view, id).0, linked);
        let copy = copied(cx, &view, id);
        assert_eq!(copy.matches("`crates/relay/src/session.rs`").count(), 1, "the block's code as written: {copy:?}");
    }
}

/// R183-01: a long reply's links are read off the frame, with a turn; it
/// is drawn without them until they land, then with them.
#[gpui_kit::test]
fn a_long_replys_links_are_read_off_the_frame(cx: &mut TestAppContext) {
    let (w, view, _e) = demo(cx);
    crate::wakes::start();
    let text = format!("`crates/relay/src/session.rs` {}", "word ".repeat(1_200));
    let id = reply(cx, w, &view, &text);
    let notes = crate::wakes::take();
    assert!(notes.iter().filter(|n| **n == format!("links of {id} off the frame")).count() >= 2, "read, then linked: {notes:?}");
    let (source, _) = drawn(cx, &view, id);
    assert!(source.starts_with("[`crates/relay/src/session.rs`](synaps-file:crates/relay/src/session.rs) word"), "{}", &source[..80]);
    assert_eq!(view.read_with(cx, |v, _| v.md_turns.taken()), 0, "its turns given back");
}

/// A Markdown link to a key's path opens it; to any other path, it is not
/// opened, and says so.
#[gpui_kit::test]
fn a_markdown_link_to_a_key_opens_it_and_any_other_path_says_not_opened(cx: &mut TestAppContext) {
    let (w, view, _e) = demo(cx);
    let id = reply(cx, w, &view, &format!("[{}](crates/relay/tests/refresh_race.rs)", "the test ".repeat(4)));
    let at = first_line(cx, &view, id, 20.);
    click(cx, w, at, MouseButton::Left, Modifiers::default());
    assert_eq!(files(cx, &view), [(path("crates/relay/tests/refresh_race.rs"), false, None)]);
    back(cx, w, &view);
    let id = reply(cx, w, &view, &format!("[{}](crates/relay/src/nowhere.rs)", "elsewhere ".repeat(4)));
    let at = first_line(cx, &view, id, 20.);
    click(cx, w, at, MouseButton::Left, Modifiers::default());
    assert_eq!(files(cx, &view).len(), 1, "nothing more opened");
    assert_eq!(view.read_with(cx, |v, _| v.link_refused.clone()).as_deref(), Some("crates/relay/src/nowhere.rs"));
}

/// Whether a row's Render again is drawn.
fn has_render_again(cx: &mut TestAppContext, w: AnyWindowHandle) -> bool {
    VisualTestContext::from_window(w, cx).debug_bounds("md-render-again").is_some()
}

/// R183-R2-01: in safe mode no row's links are read, short or long: no
/// parse of theirs, no job; Render again reads them.
#[gpui_kit::test]
fn safe_mode_reads_no_links_until_render_again(cx: &mut TestAppContext) {
    let (w, view, _e) = demo(cx);
    crate::render_policy::safe::set(true);
    view.update(cx, |v, cx| {
        *v.panes.cur.links.borrow_mut() = Default::default();
        v.panes.cur.texts.borrow_mut().clear();
        cx.notify();
    });
    crate::wakes::start();
    let before = crate::filelinks::PARSES.with(|p| p.get());
    let short = reply(cx, w, &view, "see `crates/relay/src/session.rs`");
    let long = reply(cx, w, &view, &format!("`crates/relay/src/session.rs` {}", "word ".repeat(1_200)));
    settle(cx, w, 8);
    let notes = crate::wakes::take();
    assert_eq!(crate::filelinks::PARSES.with(|p| p.get()) - before, 0, "no parse of theirs");
    assert!(!notes.iter().any(|n| n.starts_with("links ")), "no job: {notes:?}");
    assert_eq!(view.read_with(cx, |v, _| v.panes.cur.links.borrow().rows()), 0, "none read");
    // Render again (its rows' line's; the first may be off the screen).
    assert!(has_render_again(cx, w), "its line drawn");
    view.update(cx, |v, cx| v.render_again(cx));
    cx.run_until_parked();
    assert!(!crate::render_policy::safe::on());
    play(cx, w, &view);
    settle(cx, w, 40);
    assert!(drawn(cx, &view, short).0.starts_with("see [`crates/relay/src/session.rs`](synaps-file:"), "linked again");
    assert!(drawn(cx, &view, long).0.starts_with("[`crates/relay/src/session.rs`](synaps-file:"), "linked again, off the frame");
}

/// A cold burst of rows, each with a link: no frame reads more of their
/// links than its caps, the rest wait for frames asked for, and every row
/// is linked.
#[gpui_kit::test]
fn a_burst_of_rows_is_linked_a_few_a_frame(cx: &mut TestAppContext) {
    use crate::filelinks::{FRAME_BYTES_MAX, FRAME_PARSES_MAX};
    let (w, view, _e) = demo(cx);
    let n = 24;
    let said =
        (0..n).map(|i| json!({"role": "assistant", "content": [{"type": "text", "text": format!("`crates/relay/src/session.rs` {i}")}]}));
    land(cx, w, &view, said.collect());
    idle(cx, &view);
    play(cx, w, &view);
    let ids: Vec<u64> =
        view.read_with(cx, |v, _| v.model.lives[v.panes.cur.live].shown().items().iter().rev().take(n).map(|i| i.id).collect());
    let linked = |cx: &mut TestAppContext| ids.iter().filter(|id| drawn(cx, &view, **id).0.contains("synaps-file:")).count();
    assert_eq!(linked(cx), n);
    // Cold: every row read again; frames drawn only as they are asked for.
    crate::wakes::start();
    view.update(cx, |v, cx| {
        *v.panes.cur.links.borrow_mut() = Default::default();
        v.links_frame.worst.set((0, 0));
        cx.notify();
    });
    settle(cx, w, 200);
    let worst = view.read_with(cx, |v, _| v.links_frame.worst.get());
    eprintln!("BURST {n} rows: worst frame {worst:?}");
    assert!(worst.0 == FRAME_PARSES_MAX && worst.1 <= FRAME_BYTES_MAX, "{worst:?}");
    assert!(crate::wakes::take().iter().any(|m| m == "links wait a frame"), "a frame asked for");
    assert_eq!(linked(cx), n, "all linked");
}
