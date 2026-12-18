//! File tabs in the window ([`crate::fileview`], DESIGN §5, §6, §7.1): a
//! file tool row's target opens its file in the file tab, a middle or
//! Ctrl/Cmd click in a tab of its own, and the rest of the row still
//! folds (D6); FILES' rows open theirs; a file tab splits, drags to
//! another pane and survives tab switches, its lines drawn with their true
//! numbers and gaps, highlighted off the UI thread once and then nothing
//! at rest; whole lines are selected from the gutter and copied; Raw shows
//! the text as it came.
//!
//! The demo's [`SID`] session: a range read of `token_store.rs` (lines
//! 41–50 of 213), an edit of it, an edit of `session.rs` (never read) and
//! a write of `tests/refresh_race.rs` (14 lines).

use gpui_kit::{
    AnyWindowHandle, AppContext as _, Entity, Modifiers, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels, Point,
    ScrollDelta, ScrollEvent, TestAppContext, VisualTestContext, point, px,
};
use serde_json::json;

use super::answer_tests::{land, play};
use super::images_ui_tests::{bounds, open, split};
use super::{open_at, settle};
use crate::app::AppView;
use crate::demo::{CWD, SID};
use crate::tabs::{FileMode, Kind};

type Window = (AnyWindowHandle, Entity<AppView>, async_channel::Receiver<synaps_client::Event>);

const READ: &str = "toolu_d1";
const EDIT: &str = "toolu_d3";
const WRITE: &str = "toolu_d4";

fn path(f: &str) -> String {
    format!("{CWD}/{f}")
}

fn at(cx: &mut TestAppContext, w: AnyWindowHandle, sel: &str) -> Point<Pixels> {
    bounds(cx, w, sel.into()).unwrap_or_else(|| panic!("{sel} drawn")).center()
}

fn press(cx: &mut TestAppContext, w: AnyWindowHandle, sel: &str, button: MouseButton, modifiers: Modifiers) {
    let position = at(cx, w, sel);
    let mut vcx = VisualTestContext::from_window(w, cx);
    vcx.simulate_event(MouseMoveEvent { position, pressed_button: None, modifiers });
    vcx.simulate_event(MouseDownEvent { button, position, modifiers, click_count: 1, first_mouse: false });
    vcx.simulate_event(MouseUpEvent { button, position, modifiers, click_count: 1 });
    vcx.run_until_parked();
    settle(cx, w, 8);
}

/// The row of call `call`.
fn row(cx: &mut TestAppContext, view: &Entity<AppView>, call: &str) -> u64 {
    view.read_with(cx, |v, _| {
        v.model.lives[v.panes.cur.live]
            .transcript
            .items()
            .iter()
            .find(|i| i.tool.as_ref().is_some_and(|t| t.tool_id == call))
            .map(|i| i.id)
            .expect("the call")
    })
}

/// Every pane's file tabs: the path as spelled, and whether it's a tab of
/// its own; the focused pane's first.
fn files(cx: &mut TestAppContext, view: &Entity<AppView>) -> Vec<(String, bool)> {
    view.read_with(cx, |v, _| {
        let cur = v.panes.cur.id;
        let mut out: Vec<(String, bool)> =
            v.model.tabs.iter().filter_map(|t| t.file.as_ref()).map(|f| (f.raw.to_string(), f.own)).collect();
        for p in v.panes.iter().filter(|p| p.id != cur) {
            out.extend(p.parked.tabs.iter().filter_map(|t| t.file.as_ref()).map(|f| (f.raw.to_string(), f.own)));
        }
        out
    })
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

/// The file tab on screen: its id, and its file's path.
fn shown(cx: &mut TestAppContext, view: &Entity<AppView>) -> Option<(u64, String)> {
    view.read_with(cx, |v, _| v.model.tabs.visible().and_then(|t| Some((t.id, t.file.as_ref()?.raw.to_string()))))
}

/// Until no highlighting job is queued or running.
fn highlighted(cx: &mut TestAppContext, w: AnyWindowHandle, view: &Entity<AppView>) {
    for _ in 0..40 {
        cx.run_until_parked();
        settle(cx, w, 8);
        let busy = view.read_with(cx, |v, _| {
            let work = &v.model.open_files.wire.work;
            work.queued() + usize::from(work.running().is_some())
        });
        if busy == 0 {
            return;
        }
    }
    panic!("highlighting still under way");
}

fn demo(cx: &mut TestAppContext) -> Window {
    open(cx, SID, 2400.)
}

/// D6: the target opens its file and the row doesn't fold; the rest of
/// the row folds as it did.
#[gpui_kit::test]
fn a_click_on_a_rows_path_opens_the_file_tab_and_the_row_still_folds(cx: &mut TestAppContext) {
    let (w, view, _e) = demo(cx);
    let id = row(cx, &view, WRITE);
    let chose = |cx: &mut TestAppContext| view.read_with(cx, |v, _| v.panes.cur.toggled.chose(id));
    let before = chose(cx);
    press(cx, w, &format!("tool-target {id}"), MouseButton::Left, Modifiers::default());
    assert_eq!(files(cx, &view), [(path("crates/relay/tests/refresh_race.rs"), false)]);
    assert_eq!(view.read_with(cx, |v, _| v.model.tabs.view()), Some(Kind::File), "on screen");
    assert_eq!(view.read_with(cx, |v, _| v.model.tabs.visible().map(|t| t.label.clone())).as_deref(), Some("refresh_race.rs"));
    let (tab, _) = shown(cx, &view).unwrap();
    assert!(bounds(cx, w, format!("file-tab {tab}")).is_some());
    for sel in ["file-caption", "file-name", "file-says", "file-line 1", "file-line 14", "file-mode Source", "file-mode Raw"] {
        assert!(bounds(cx, w, sel.into()).is_some(), "{sel} drawn");
    }
    assert!(bounds(cx, w, "file-line 15".into()).is_none(), "14 lines");
    // Its caption: what it is, never "on disk".
    let says = view.update(cx, |v, _| {
        let f = v.model.tabs.visible().and_then(|t| t.file.clone()).unwrap();
        let look = v.model.open_files.look(tab, &f, true);
        crate::wirefiles::caption(look.version.as_ref().unwrap(), &|_| Some("14:00".into()))
    });
    assert_eq!(says, "write payload · reported successful · 14:00");
    back(cx, w, &view);
    assert_eq!(chose(cx), before, "the link's click never folds its row");
    press(cx, w, &format!("tool-status {id}"), MouseButton::Left, Modifiers::default());
    assert_ne!(chose(cx), before, "the rest of the row still folds");
    assert_eq!(files(cx, &view).len(), 1, "and opens nothing");
}

/// A left click reuses the file tab; a middle click and a Ctrl/Cmd click
/// open tabs of their own; the same file is focused, never opened twice.
#[gpui_kit::test]
fn middle_and_ctrl_clicks_open_tabs_of_their_own(cx: &mut TestAppContext) {
    let (w, view, _e) = demo(cx);
    let (read, edit, write) = (row(cx, &view, READ), row(cx, &view, EDIT), row(cx, &view, WRITE));
    press(cx, w, &format!("tool-target {write}"), MouseButton::Left, Modifiers::default());
    back(cx, w, &view);
    press(cx, w, &format!("tool-target {edit}"), MouseButton::Left, Modifiers::default());
    assert_eq!(files(cx, &view), [(path("crates/relay/src/session.rs"), false)], "the same tab, another file");
    back(cx, w, &view);
    press(cx, w, &format!("tool-target {write}"), MouseButton::Middle, Modifiers::default());
    back(cx, w, &view);
    let ctrl = cx.update(|cx| Modifiers::secondary_key(cx));
    press(cx, w, &format!("tool-target {read}"), MouseButton::Left, ctrl);
    assert_eq!(
        files(cx, &view),
        [
            (path("crates/relay/src/session.rs"), false),
            (path("crates/relay/tests/refresh_race.rs"), true),
            (path("crates/relay/src/token_store.rs"), true)
        ]
    );
    assert_eq!(shown(cx, &view).map(|s| s.1), Some(path("crates/relay/src/token_store.rs")));
    back(cx, w, &view);
    press(cx, w, &format!("tool-target {write}"), MouseButton::Middle, Modifiers::default());
    assert_eq!(files(cx, &view).len(), 3, "its own tab, focused");
    assert_eq!(shown(cx, &view).map(|s| s.1), Some(path("crates/relay/tests/refresh_race.rs")));
    // Never saved, never reopened: closed, they're gone.
    view.update(cx, |v, cx| {
        loop {
            let Some(ix) = v.model.tabs.iter().position(|t| t.kind == Kind::File) else { break };
            v.close_tab(ix);
        }
        cx.notify();
    });
    cx.run_until_parked();
    settle(cx, w, 8);
    assert!(files(cx, &view).is_empty());
    assert!(view.read_with(cx, |v, _| v.model.tabs.saved().sessions.contains(&SID.to_string())));
    assert_eq!(view.read_with(cx, |v, _| v.model.open_files.holds()), 0, "nothing held for a closed tab");
}

/// A read's lines are drawn with their numbers in the file, its gaps as
/// rows; Raw shows the result as it came; the gutter selects whole lines
/// and Ctrl/Cmd+C copies them.
#[gpui_kit::test]
fn a_reads_lines_have_their_numbers_and_gaps_and_copy_whole(cx: &mut TestAppContext) {
    let (w, view, _e) = demo(cx);
    let read = row(cx, &view, READ);
    // It opens at its first line (`offset` 40: line 41), once.
    let target = view.read_with(cx, |v, _| v.panes.cur.rows.iter().find(|r| r.id == read).and_then(|r| r.file.clone()));
    assert_eq!(target, Some((path("crates/relay/src/token_store.rs").into(), Some(41))));
    let write = row(cx, &view, WRITE);
    let target = view.read_with(cx, |v, _| v.panes.cur.rows.iter().find(|r| r.id == write).and_then(|r| r.file.clone()));
    assert_eq!(target, Some((path("crates/relay/tests/refresh_race.rs").into(), None)), "a write: from the top");
    press(cx, w, &format!("tool-target {read}"), MouseButton::Left, Modifiers::default());
    let anchor = view.read_with(cx, |v, _| v.model.tabs.visible().and_then(|t| t.file.as_ref()?.anchor));
    assert_eq!(anchor, None, "its line found: the anchor spent");
    for sel in ["file-gap 1", "file-line 41", "file-line 50", "file-gap 51"] {
        assert!(bounds(cx, w, sel.into()).is_some(), "{sel} drawn");
    }
    assert!(bounds(cx, w, "file-line 40".into()).is_none() && bounds(cx, w, "file-line 1".into()).is_none());
    // Its honest lines: the edit after it made it an older snapshot, and
    // what it didn't read is said.
    assert!(bounds(cx, w, "file-note 0".into()).is_some() && bounds(cx, w, "file-note 1".into()).is_some());
    press(cx, w, "file-gutter 42", MouseButton::Left, Modifiers::default());
    press(cx, w, "file-gutter 44", MouseButton::Left, Modifiers { shift: true, ..Default::default() });
    let (tab, _) = shown(cx, &view).unwrap();
    let sel = view.read_with(cx, |v, _| v.model.tabs.iter().find(|t| t.id == tab).and_then(|t| t.file.as_ref()?.sel));
    assert_eq!(sel, Some((42, 44)));
    // The window's surface has the keys (as once the composer left the tree).
    cx.update_window(w, |_, window, cx| view.update(cx, |v, cx| window.focus(&v.focus, cx))).expect("the window");
    cx.run_until_parked();
    // C alone copies nothing.
    VisualTestContext::from_window(w, cx).simulate_keystrokes("c");
    assert_eq!(cx.read_from_clipboard().and_then(|c| c.text()), None, "C alone");
    VisualTestContext::from_window(w, cx).simulate_keystrokes(if cfg!(target_os = "macos") { "cmd-c" } else { "ctrl-c" });
    let copied = cx.read_from_clipboard().and_then(|c| c.text());
    assert_eq!(copied.as_deref(), Some("    inner: Mutex<Inner>,\n    rotation: Mutex<()>,\n}"));
    // Raw: the result as the wire carried it, numbers and trailer too.
    press(cx, w, "file-mode Raw", MouseButton::Left, Modifiers::default());
    let mode = view.read_with(cx, |v, _| v.model.tabs.iter().find(|t| t.id == tab).and_then(|t| Some(t.file.as_ref()?.mode)));
    assert_eq!(mode, Some(FileMode::Raw));
    assert!(bounds(cx, w, "file-gap 1".into()).is_none(), "no gaps: the text as it came");
    assert!(bounds(cx, w, "file-line 1".into()).is_some() && bounds(cx, w, "file-line 12".into()).is_some());
    press(cx, w, "file-mode Source", MouseButton::Left, Modifiers::default());
    assert!(bounds(cx, w, "file-line 41".into()).is_some());
}

/// A file never read or written whole has no version: its tab says so,
/// and claims nothing.
#[gpui_kit::test]
fn a_file_only_edited_says_what_the_wire_has(cx: &mut TestAppContext) {
    let (w, view, _e) = demo(cx);
    let edit = row(cx, &view, EDIT);
    press(cx, w, &format!("tool-target {edit}"), MouseButton::Left, Modifiers::default());
    assert!(bounds(cx, w, "file-note 0".into()).is_some(), "its line");
    assert!(bounds(cx, w, "file-line 1".into()).is_none(), "no lines");
    assert!(bounds(cx, w, "file-mode Raw".into()).is_none(), "nothing raw to show");
    let (tab, _) = shown(cx, &view).unwrap();
    let look = view.update(cx, |v, _| {
        let f = v.model.tabs.visible().and_then(|t| t.file.clone()).unwrap();
        v.model.open_files.look(tab, &f, true)
    });
    assert_eq!((look.version, look.attempt), (None, None));
}

/// The right rail's FILES rows open their files: a click the file tab, a
/// middle click a tab of its own.
#[gpui_kit::test]
fn the_files_rows_open_their_files(cx: &mut TestAppContext) {
    let (w, view, _e) = demo(cx);
    press(cx, w, "files-row crates/relay/tests/refresh_race.rs", MouseButton::Left, Modifiers::default());
    assert_eq!(files(cx, &view), [("crates/relay/tests/refresh_race.rs".to_string(), false)]);
    assert!(bounds(cx, w, "file-line 14".into()).is_some(), "the same file as the row's: its key is the path's");
    back(cx, w, &view);
    press(cx, w, "files-row crates/relay/src/lib.rs", MouseButton::Middle, Modifiers::default());
    assert_eq!(files(cx, &view).len(), 2);
    assert_eq!(shown(cx, &view).map(|s| s.1).as_deref(), Some("crates/relay/src/lib.rs"));
    assert!(bounds(cx, w, "file-note 0".into()).is_some(), "a shell's file: what the wire has said");
}

/// Highlighting is prepared once, off the UI thread, its text borrowed
/// and its scratch reserved while it runs; then nothing is held or runs.
/// Tab switches keep it; a second pane on the same version shares it.
#[gpui_kit::test]
fn a_file_tab_is_highlighted_once_then_nothing_runs(cx: &mut TestAppContext) {
    let (w, view, _e) = demo(cx);
    let write = row(cx, &view, WRITE);
    press(cx, w, &format!("tool-target {write}"), MouseButton::Left, Modifiers::default());
    highlighted(cx, w, &view);
    let (tab, _) = shown(cx, &view).unwrap();
    let state = |cx: &mut TestAppContext| {
        view.read_with(cx, |v, _| {
            let of = &v.model.open_files;
            let ready = of.views.keys().iter().filter(|k| matches!(of.views.hl(**k), Some(crate::viewcache::Hl::Ready(_)))).count();
            let toned = of.views.keys().iter().filter(|k| of.views.window(**k, tab).is_some()).count();
            (v.file_views.started, ready + toned, of.wire.work.held(), of.views.len())
        })
    };
    // Its preparation, then its rows' tones: two jobs off the UI thread.
    assert_eq!(state(cx), (2, 2, 0, 1), "two jobs, ready and toned, nothing held after");
    // Tab switches: nothing again.
    back(cx, w, &view);
    view.update(cx, |v, cx| {
        let ix = v.model.tabs.iter().position(|t| t.id == tab).unwrap();
        v.focus_tab(ix);
        cx.notify();
    });
    cx.run_until_parked();
    settle(cx, w, 8);
    highlighted(cx, w, &view);
    assert_eq!(state(cx), (2, 2, 0, 1), "the same view and tones, no other job");
    // Its source held while it's open; frames after (the demo's clocks
    // tick) start nothing.
    assert_eq!(view.read_with(cx, |v, _| v.model.open_files.holds()), 1);
    settle(cx, w, 8);
    assert_eq!(state(cx), (2, 2, 0, 1), "frames start no job");
}

/// A file tab splits off to a new pane (the tab menu's Move to new pane),
/// is dragged into another pane by its tab, and each pane keeps its own
/// mode while sharing the version's view.
#[gpui_kit::test]
fn a_file_tab_splits_and_drags_between_panes(cx: &mut TestAppContext) {
    let (w, view, _e) = demo(cx);
    view.update(cx, |v, _| v.app_settings.split = true);
    let write = row(cx, &view, WRITE);
    press(cx, w, &format!("tool-target {write}"), MouseButton::Left, Modifiers::default());
    let _ = cx.update_window(w, |_, window, cx| view.update(cx, |v, cx| v.move_tab_to_new_pane(window, cx)));
    cx.run_until_parked();
    play(cx, w, &view);
    assert_eq!(view.read_with(cx, |v, _| v.panes.len()), 2, "split off");
    let (tab, p) = shown(cx, &view).expect("shown in the new pane");
    assert_eq!(p, path("crates/relay/tests/refresh_race.rs"));
    let body = bounds(cx, w, format!("file-tab {tab}")).expect("drawn");
    assert!(f32::from(body.size.width) > 300., "its pane's width: {body:?}");
    assert!(bounds(cx, w, "file-line 14".into()).is_some());
    assert_eq!(view.read_with(cx, |v, _| v.model.tabs.iter().filter(|t| t.kind == Kind::File).count()), 1, "moved, not copied");
    // Another file in the first pane, dragged by its tab into this one.
    view.update(cx, |v, cx| v.focus_nth(0, cx));
    cx.run_until_parked();
    settle(cx, w, 8);
    let read = row(cx, &view, READ);
    press(cx, w, &format!("tool-target {read}"), MouseButton::Left, Modifiers::default());
    let (moving, _) = shown(cx, &view).unwrap();
    // Its tab in place (a new tab grows into the strip).
    play(cx, w, &view);
    let from = at(cx, w, &format!("tab {moving}"));
    let to = at(cx, w, &format!("file-tab {tab}"));
    drag(cx, w, from, to);
    let mut all = files(cx, &view);
    all.sort();
    assert_eq!(
        all,
        [(path("crates/relay/src/token_store.rs"), true), (path("crates/relay/tests/refresh_race.rs"), false)],
        "dragged in beside the left click's tab: a tab of its own there; nothing lost"
    );
    assert_eq!(shown(cx, &view).map(|s| s.1), Some(path("crates/relay/src/token_store.rs")), "shown where it was dropped");
    assert!(bounds(cx, w, "file-line 41".into()).is_some());
}

/// A drag by real mouse input from `from` (pressed there, past GPUI's
/// threshold) to `to`, let go there, frames drawn between.
fn drag(cx: &mut TestAppContext, w: AnyWindowHandle, from: Point<Pixels>, to: Point<Pixels>) {
    let none = Modifiers::default();
    let step = |cx: &mut TestAppContext, position: Point<Pixels>, pressed: bool| {
        let mut vcx = VisualTestContext::from_window(w, cx);
        vcx.simulate_event(MouseMoveEvent { position, pressed_button: pressed.then_some(MouseButton::Left), modifiers: none });
        vcx.run_until_parked();
        settle(cx, w, 2);
    };
    step(cx, from, false);
    VisualTestContext::from_window(w, cx).simulate_event(MouseDownEvent {
        button: MouseButton::Left,
        position: from,
        modifiers: none,
        click_count: 1,
        first_mouse: false,
    });
    step(cx, point(from.x + px(8.), from.y + px(6.)), true);
    step(cx, point((from.x + to.x) / 2., (from.y + to.y) / 2.), true);
    step(cx, to, true);
    VisualTestContext::from_window(w, cx).simulate_event(MouseUpEvent {
        button: MouseButton::Left,
        position: to,
        modifiers: none,
        click_count: 1,
    });
    cx.run_until_parked();
    settle(cx, w, 8);
}

/// Split from the split helper (the session in both): a file opened in
/// each pane shows its own mode, one version's view shared.
#[gpui_kit::test]
fn panes_on_one_version_share_its_view_with_their_own_modes(cx: &mut TestAppContext) {
    let (w, view, _e) = demo(cx);
    split(cx, w, &view, 0.5);
    let write = row(cx, &view, WRITE);
    press(cx, w, &format!("tool-target {write}"), MouseButton::Left, Modifiers::default());
    press(cx, w, "file-mode Raw", MouseButton::Left, Modifiers::default());
    view.update(cx, |v, cx| v.focus_nth(0, cx));
    cx.run_until_parked();
    settle(cx, w, 8);
    let write = row(cx, &view, WRITE);
    press(cx, w, &format!("tool-target {write}"), MouseButton::Left, Modifiers::default());
    highlighted(cx, w, &view);
    let modes = view.read_with(cx, |v, _| {
        let cur = v.panes.cur.id;
        let mut m: Vec<FileMode> = v.model.tabs.iter().filter_map(|t| Some(t.file.as_ref()?.mode)).collect();
        for p in v.panes.iter().filter(|p| p.id != cur) {
            m.extend(p.parked.tabs.iter().filter_map(|t| Some(t.file.as_ref()?.mode)));
        }
        m
    });
    assert_eq!(modes, [FileMode::Source, FileMode::Raw], "each pane its own mode");
    let (views, holds) = view.read_with(cx, |v, _| (v.model.open_files.views.len(), v.model.open_files.holds()));
    assert_eq!((views, holds), (2, 2), "Source and Raw, one each, whatever the panes");
}

/// A long file's tones: the rows on screen (as many as the list's own
/// height holds) and [`crate::filetext::HL_MARGIN`] around them, toned by
/// a job off the UI thread; scrolled past them, drawn at once (plain where
/// the window has no tones) and one job more moves the window; at rest,
/// nothing.
#[gpui_kit::test]
fn a_long_files_tones_follow_the_rows_on_screen(cx: &mut TestAppContext) {
    let (w, view, _e) = demo(cx);
    let big: String = (0..3000).map(|i| format!("fn f{i}() -> u32 {{ {i} }}\n")).collect();
    let raw = path("crates/relay/src/big.rs");
    view.update(cx, |v, cx| {
        let ev = |e: serde_json::Value| synaps_client::protocol::decode_event(&json!({"ev": "stream", "event": e})).unwrap();
        let of = &mut v.model.open_files;
        let call =
            json!({"kind": "llm", "llm": "tool_use", "tool_name": "write", "tool_id": "big1", "input": {"path": raw, "content": big}});
        of.event(SID, &ev(call), "2026-12-12T14:30:00Z", None);
        of.event(SID, &ev(json!({"kind": "llm", "llm": "tool_result", "tool_id": "big1", "result": "ok"})), "2026-12-12T14:30:01Z", None);
        assert!(v.open_file(SID, &raw, false, None, cx));
        cx.notify();
    });
    cx.run_until_parked();
    settle(cx, w, 8);
    highlighted(cx, w, &view);
    let (tab, _) = shown(cx, &view).unwrap();
    let state = |cx: &mut TestAppContext| {
        view.read_with(cx, |v, _| {
            let of = &v.model.open_files;
            let k = of.views.keys().into_iter().find(|k| !k.raw).unwrap();
            (v.file_views.started, of.views.window(k, tab).map(|(r, _)| r))
        })
    };
    let row_h = f32::from(bounds(cx, w, "file-line 1".into()).unwrap().size.height);
    let list = bounds(cx, w, format!("file-rows {tab}")).unwrap();
    let on_screen = (f32::from(list.size.height) / row_h).ceil() as usize + 1;
    let margin = crate::filetext::HL_MARGIN;
    assert_eq!(state(cx), (2, Some(0..on_screen + margin)), "its preparation, then the tones of the rows on screen and below");
    // Far down: drawn at once, then one job more.
    let mut vcx = VisualTestContext::from_window(w, cx);
    let wheel =
        ScrollEvent { position: list.center(), delta: ScrollDelta::Pixels(point(px(0.), px(-row_h * 2000.))), ..Default::default() };
    vcx.simulate_event(wheel);
    cx.run_until_parked();
    settle(cx, w, 8);
    assert!(bounds(cx, w, "file-line 2001".into()).is_some(), "drawn at once");
    highlighted(cx, w, &view);
    let (started, window) = state(cx);
    let window = window.unwrap();
    assert_eq!(started, 3, "one job more");
    assert!(window.contains(&2000) && window.contains(&(2000 + on_screen - 2)) && window.start == 2000 - margin, "{window:?}");
    // At rest: nothing more.
    settle(cx, w, 8);
    assert_eq!(state(cx).0, 3);
}

/// The session writes `text` to `name` (tool id `id`): its path.
fn wrote(cx: &mut TestAppContext, view: &Entity<AppView>, name: &str, id: &str, text: &str) -> String {
    let raw = path(name);
    view.update(cx, |v, cx| {
        let ev = |e: serde_json::Value| synaps_client::protocol::decode_event(&json!({"ev": "stream", "event": e})).unwrap();
        let of = &mut v.model.open_files;
        let call = json!({"kind": "llm", "llm": "tool_use", "tool_name": "write", "tool_id": id, "input": {"path": raw, "content": text}});
        of.event(SID, &ev(call), "2026-12-12T14:30:00Z", None);
        of.event(SID, &ev(json!({"kind": "llm", "llm": "tool_result", "tool_id": id, "result": "ok"})), "2026-12-12T14:30:01Z", None);
        cx.notify();
    });
    raw
}

/// A window wide and tall enough for nine panes, the session open.
pub(super) fn roomy(cx: &mut TestAppContext) -> Window {
    let (w, view, events) = open_at(cx, (2400., 2400.), crate::theme::Panels::default().text_size);
    view.update(cx, |v, cx| {
        v.client = None;
        v.app_settings.split = true;
        let open = crate::app::Open::Attach { session_id: SID.into(), fallback: None, open: false };
        v.open_tab(open, crate::tabs::Place::Current);
        cx.notify();
    });
    cx.run_until_parked();
    settle(cx, w, 8);
    (w, view, events)
}

/// Split into `n` panes (at most nine: three across, each split down
/// twice), the session in each: their ids, in the order made.
pub(super) fn panes(cx: &mut TestAppContext, w: AnyWindowHandle, view: &Entity<AppView>, n: usize) -> Vec<crate::pane::PaneId> {
    use crate::split::Side::{Down, Right};
    let session = view.read_with(cx, |v, _| v.model.tabs.current().map(|t| (SID.to_string(), t.label.to_string())));
    let split = |cx: &mut TestAppContext, at: crate::pane::PaneId, side| {
        let new = cx.update_window(w, |_, window, cx| view.update(cx, |v, cx| v.split_at(at, Some(side), session.clone(), window, cx)));
        cx.run_until_parked();
        play(cx, w, view);
        new.unwrap().expect("room to split")
    };
    let a = view.read_with(cx, |v, _| v.panes.focused);
    let mut ids = vec![a];
    for (at, side) in [(0, Right), (1, Right), (0, Down), (0, Down), (1, Down), (1, Down), (2, Down), (2, Down)] {
        if ids.len() == n {
            break;
        }
        let at = ids[at];
        ids.push(split(cx, at, side));
    }
    ids
}

/// In pane `pane`: `raw`'s file opened at line `line` (its tab's id).
pub(super) fn open_in(cx: &mut TestAppContext, view: &Entity<AppView>, pane: crate::pane::PaneId, raw: &str, line: u64) -> u64 {
    view.update(cx, |v, cx| {
        v.focus_pane(pane, crate::pane::KeysTo::Pane, cx);
        assert!(v.open_file(SID, raw, false, Some(line), cx));
        cx.notify();
        v.model.tabs.visible().unwrap().id
    })
}

/// Jobs started, and every tab's window of its view (by tab id).
fn windows(cx: &mut TestAppContext, view: &Entity<AppView>, tabs: &[u64]) -> (u64, Vec<Option<std::ops::Range<usize>>>) {
    view.read_with(cx, |v, _| {
        let of = &v.model.open_files;
        let k = of.views.keys().into_iter().find(|k| !k.raw);
        (v.file_views.started, tabs.iter().map(|t| k.and_then(|k| of.views.window(k, *t)).map(|(r, _)| r)).collect())
    })
}

/// R178-02: two panes far apart in one version (Source in both) each keep
/// the tones of their own rows, and then nothing runs: no window chasing
/// the other pane's rows.
#[gpui_kit::test]
fn distant_panes_on_one_version_keep_their_own_tones_and_settle(cx: &mut TestAppContext) {
    let (w, view, _e) = roomy(cx);
    let big: String = (0..3000).map(|i| format!("fn f{i}() -> u32 {{ {i} }}\n")).collect();
    let raw = wrote(cx, &view, "crates/relay/src/big.rs", "big1", &big);
    let ids = panes(cx, w, &view, 2);
    let tabs = [open_in(cx, &view, ids[0], &raw, 1), open_in(cx, &view, ids[1], &raw, 2001)];
    cx.run_until_parked();
    highlighted(cx, w, &view);
    assert!(bounds(cx, w, "file-line 1".into()).is_some() && bounds(cx, w, "file-line 2001".into()).is_some());
    let (started, win) = windows(cx, &view, &tabs);
    assert!(win[0].as_ref().is_some_and(|r| r.start == 0 && r.contains(&20)), "{win:?}");
    assert!(win[1].as_ref().is_some_and(|r| r.contains(&2000) && r.contains(&2020)), "{win:?}");
    // At rest: frames (the demo's clocks tick) start nothing, keep both.
    for _ in 0..4 {
        cx.run_until_parked();
        settle(cx, w, 8);
    }
    assert_eq!(windows(cx, &view, &tabs), (started, win), "settled: no job more, both windows kept");
    assert_eq!(started, 3, "one preparation, a window for each pane");
    assert_eq!(view.read_with(cx, |v, _| v.model.open_files.wire.work.held()), 0);
}

/// §7.1's gate in real panes: nine panes on one version, each scrolled to
/// rows of its own, drawn; one view held (within its cap), a window of
/// tones for each, and then nothing runs. Then nine panes of an 8 MiB
/// newline-dense file (past highlighting): its one view, within the cap,
/// each pane drawing its own rows, no job.
#[gpui_kit::test]
fn nine_real_panes_of_one_version_hold_one_view_and_settle(cx: &mut TestAppContext) {
    let (w, view, _e) = roomy(cx);
    let big: String = (0..3000).map(|i| format!("fn f{i}() -> u32 {{ {i} }}\n")).collect();
    let raw = wrote(cx, &view, "crates/relay/src/big.rs", "big1", &big);
    let ids = panes(cx, w, &view, 9);
    assert_eq!(view.read_with(cx, |v, _| v.panes.len()), 9);
    let lines: Vec<u64> = (0..9).map(|i| 1 + 330 * i).collect();
    let tabs: Vec<u64> = ids.iter().zip(&lines).map(|(p, l)| open_in(cx, &view, *p, &raw, *l)).collect();
    cx.run_until_parked();
    highlighted(cx, w, &view);
    for l in &lines {
        assert!(bounds(cx, w, format!("file-line {l}")).is_some(), "line {l} drawn in its pane");
    }
    let (started, win) = windows(cx, &view, &tabs);
    for (l, r) in lines.iter().zip(&win) {
        assert!(r.as_ref().is_some_and(|r| r.contains(&(*l as usize - 1))), "pane at {l}: {r:?}");
    }
    assert_eq!(started, 10, "one preparation, a window for each pane");
    let (views, held) = view.read_with(cx, |v, _| (v.model.open_files.views.len(), v.model.open_files.views.held()));
    assert_eq!(views, 1, "one view for nine panes");
    assert!(held <= crate::viewcache::FILE_VIEW_STATE_BYTES);
    for _ in 0..4 {
        cx.run_until_parked();
        settle(cx, w, 8);
    }
    assert_eq!(windows(cx, &view, &tabs), (started, win), "settled");
    eprintln!("NINE-PANES highlighted: one view, {held} B held, {started} jobs");
    // An 8 MiB newline-dense file (within the payload cap): past
    // highlighting, so plain; one view for all nine.
    let dense = "x\n".repeat((crate::wirefiles::FILE_PAYLOAD_MAX - 4096) / 2);
    let raw = wrote(cx, &view, "crates/relay/src/dense.txt", "dense1", &dense);
    let lines: Vec<u64> = (0..9).map(|i| 1 + 400_000 * i).collect();
    for (p, l) in ids.iter().zip(&lines) {
        open_in(cx, &view, *p, &raw, *l);
    }
    cx.run_until_parked();
    settle(cx, w, 8);
    for l in &lines {
        assert!(bounds(cx, w, format!("file-line {l}")).is_some(), "line {l} drawn in its pane");
    }
    let (views, held, started2) = view.read_with(cx, |v, _| {
        let of = &v.model.open_files;
        let dense = of.views.keys().into_iter().filter(|k| of.views.held_layout(*k).is_some_and(|l| l.lines() > 1_000_000)).count();
        (dense, of.views.held(), v.file_views.started)
    });
    assert_eq!((views, started2), (1, started), "one view of it, no job (plain)");
    assert!(held <= crate::viewcache::FILE_VIEW_STATE_BYTES, "{held}");
    eprintln!("NINE-PANES 8 MiB newline-dense: one view, {held} B held in all");
    // A single 8 MiB line, in the nine: each pane draws it up to
    // `LINE_DRAW_MAX` (and how much more); one view, within the cap, no job.
    let line = "y".repeat(crate::wirefiles::FILE_PAYLOAD_MAX - 4096);
    let raw = wrote(cx, &view, "crates/relay/src/one.txt", "one1", &line);
    for p in &ids {
        open_in(cx, &view, *p, &raw, 1);
    }
    cx.run_until_parked();
    settle(cx, w, 8);
    let drawn = bounds(cx, w, "file-text 1".into()).expect("its line drawn");
    let (views, held, started3) = view.read_with(cx, |v, _| {
        let of = &v.model.open_files;
        let one = of.views.keys().into_iter().filter(|k| of.views.held_layout(*k).is_some_and(|l| l.lines() == 1)).count();
        (one, of.views.held(), v.file_views.started)
    });
    assert_eq!((views, started3), (1, started), "one view of it, no job");
    assert!(held <= crate::viewcache::FILE_VIEW_STATE_BYTES, "{held}");
    let max = cx.update(|cx| crate::theme::metrics(cx).mono) * (crate::filetext::LINE_DRAW_MAX as f32 + 12.);
    assert!(f32::from(drawn.size.width) <= max, "drawn up to its cap: {:?}", drawn.size.width);
    eprintln!("NINE-PANES 8 MiB single line: one view, {held} B held in all");
}

/// R178-06: a path is the wire's: its tab's title and its caption drop
/// its bidi marks and controls (one line), its key and Copy path keep it
/// as it came.
#[gpui_kit::test]
fn a_hostile_paths_title_and_caption_are_one_safe_line(cx: &mut TestAppContext) {
    let (w, view, _e) = demo(cx);
    let name = "crates/relay/src/report\u{202E}txt.exe\nfake\u{7}.rs";
    let raw = wrote(cx, &view, name, "evil1", "x\n");
    view.update(cx, |v, cx| assert!(v.open_file(SID, &raw, false, None, cx)));
    cx.run_until_parked();
    settle(cx, w, 8);
    let (label, shown_label, kept) = view.read_with(cx, |v, _| {
        let t = v.model.tabs.visible().unwrap();
        (t.label.clone(), v.tab_label(t).0.to_string(), t.file.as_ref().unwrap().raw.to_string())
    });
    assert_eq!(label, "reporttxt.exe fake.rs");
    assert_eq!(shown_label, label);
    assert_eq!(kept, raw, "what it is: as it came");
    assert!(bounds(cx, w, "file-caption".into()).is_some());
    assert_eq!(crate::fileview::shown("/w/a\u{202E}b/"), "/w/ab/");
}

/// R178-07 (Shady's repro): a line of 200 x's has more bytes than one of
/// 100 tabs and `END`, but the tabs' is drawn four times as wide: the view
/// scrolls across all of it (its row holds its text, to the end).
#[gpui_kit::test]
fn a_view_scrolls_across_its_widest_row_as_drawn(cx: &mut TestAppContext) {
    let (w, view, _e) = demo(cx);
    let text = format!("{}\n{}END\n", "x".repeat(200), "\t".repeat(100));
    let raw = wrote(cx, &view, "crates/relay/src/tabs.txt", "tabs1", &text);
    view.update(cx, |v, cx| assert!(v.open_file(SID, &raw, false, None, cx)));
    cx.run_until_parked();
    settle(cx, w, 8);
    // How far its rows scroll across: to each line's end, not short of it.
    let (tab, _) = shown(cx, &view).unwrap();
    let list = bounds(cx, w, format!("file-rows {tab}")).unwrap();
    let across = view.read_with(cx, |v, _| v.file_scroll_max(tab)).unwrap().x;
    for n in [1, 2] {
        let text = bounds(cx, w, format!("file-text {n}")).unwrap();
        assert!(
            text.right() <= list.right() + across + px(0.5),
            "line {n}: its text ends at {:?}, the rows scroll to {:?}",
            text.right(),
            list.right() + across
        );
    }
    let (one, two) = (bounds(cx, w, "file-text 1".into()).unwrap(), bounds(cx, w, "file-text 2".into()).unwrap());
    assert!(two.size.width > one.size.width * 1.9, "the tabs' line is the wide one: {one:?} {two:?}");
}

/// R178-08: two reads of one long file at different lines (then a write
/// of all of it, the version shown): a click on the first's path opens
/// the file tab at its line; back in the session, a click on the second's
/// takes the same tab to its line.
#[gpui_kit::test]
fn a_second_reads_path_takes_the_tab_to_its_lines(cx: &mut TestAppContext) {
    let (w, view, _e) = demo(cx);
    let raw = path("crates/relay/src/long.rs");
    let all: String = (1..=3000).map(|i| format!("let v{i} = {i};\n")).collect();
    let read = |id: &str, from: u64| {
        let body: String = (from..from + 10).map(|i| format!("{i}\tlet v{i} = {i};\n")).collect();
        [
            json!({"role": "assistant", "content": [{"type": "tool_use", "id": id, "name": "read", "input": {"path": raw, "offset": from - 1, "limit": 10}}]}),
            json!({"role": "user", "content": [{"type": "tool_result", "tool_use_id": id, "content": format!("{body}\n... (2980 more lines)")}]}),
        ]
    };
    let mut messages: Vec<serde_json::Value> = read("toolu_r1", 101).into_iter().chain(read("toolu_r2", 2001)).collect();
    messages.push(json!({"role": "assistant", "content": [{"type": "tool_use", "id": "toolu_w9", "name": "write", "input": {"path": raw, "content": all}}]}));
    messages.push(json!({"role": "user", "content": [{"type": "tool_result", "tool_use_id": "toolu_w9", "content": "ok"}]}));
    land(cx, w, &view, messages);
    // The new rows in place (they grow in).
    play(cx, w, &view);
    let first = row(cx, &view, "toolu_r1");
    press(cx, w, &format!("tool-target {first}"), MouseButton::Left, Modifiers::default());
    cx.run_until_parked();
    settle(cx, w, 8);
    let (tab, _) = shown(cx, &view).unwrap();
    assert!(
        bounds(cx, w, "file-line 101".into()).is_some() && bounds(cx, w, "file-line 2001".into()).is_none(),
        "at the first read's lines"
    );
    back(cx, w, &view);
    let second = row(cx, &view, "toolu_r2");
    press(cx, w, &format!("tool-target {second}"), MouseButton::Left, Modifiers::default());
    cx.run_until_parked();
    settle(cx, w, 8);
    assert_eq!(shown(cx, &view).map(|s| s.0), Some(tab), "the same tab");
    assert!(bounds(cx, w, "file-line 2001".into()).is_some(), "at the second read's lines");
}

/// R178-05 (§5): a tool row's path, dragged to a pane's edge, opens its
/// file in a new pane there; so do a FILES row (a write's) and a shell's
/// `$` row; dropped on a pane's centre, a tab of its own there. A click
/// on the path still opens it, the row still folds (D6).
#[gpui_kit::test]
fn a_rows_path_and_files_rows_drag_into_panes(cx: &mut TestAppContext) {
    // Wide enough for the FILES panel beside three panes.
    let (w, view, _e) = roomy(cx);
    // The focused pane's right edge, or its bottom.
    let edge = |cx: &mut TestAppContext, view: &Entity<AppView>, down: bool| {
        let id = view.read_with(cx, |v, _| v.panes.focused.index());
        let b = bounds(cx, w, format!("pane {id}")).or_else(|| bounds(cx, w, "pane-centre".into())).expect("the pane drawn");
        if down { point(b.center().x, b.bottom() - px(10.)) } else { point(b.right() - px(10.), b.center().y) }
    };
    let session_pane = |cx: &mut TestAppContext| {
        view.update(cx, |v, cx| v.focus_nth(0, cx));
        cx.run_until_parked();
        settle(cx, w, 8);
    };
    // A write's path to the right edge: a second pane, its file there.
    let write = row(cx, &view, WRITE);
    let (from, to) = (at(cx, w, &format!("tool-target {write}")), edge(cx, &view, false));
    drag(cx, w, from, to);
    play(cx, w, &view);
    assert_eq!(view.read_with(cx, |v, _| v.panes.len()), 2, "split off");
    assert_eq!(shown(cx, &view).map(|s| s.1), Some(path("crates/relay/tests/refresh_race.rs")), "its file, in the new pane");
    assert!(bounds(cx, w, "file-line 14".into()).is_some());
    // In the session's pane, a FILES row (the edit's file) to its bottom
    // edge: a third.
    session_pane(cx);
    let (from, to) = (at(cx, w, "files-row crates/relay/src/session.rs"), edge(cx, &view, true));
    drag(cx, w, from, to);
    play(cx, w, &view);
    assert_eq!(view.read_with(cx, |v, _| v.panes.len()), 3);
    assert_eq!(shown(cx, &view).map(|s| s.1).as_deref(), Some("crates/relay/src/session.rs"), "as FILES spells it");
    // A shell's row onto the session's pane's centre: a tab of its own
    // there.
    session_pane(cx);
    let centre = view.read_with(cx, |v, _| v.panes.focused.index());
    let to = bounds(cx, w, format!("pane {centre}")).unwrap().center();
    let from = at(cx, w, "files-row crates/relay/src/lib.rs");
    drag(cx, w, from, to);
    play(cx, w, &view);
    assert_eq!(view.read_with(cx, |v, _| v.panes.len()), 3, "the centre: no new pane");
    let own =
        view.read_with(cx, |v, _| v.model.tabs.visible().and_then(|t| Some((t.file.as_ref()?.raw.to_string(), t.file.as_ref()?.own))));
    assert_eq!(own, Some(("crates/relay/src/lib.rs".to_string(), true)), "a tab of its own");
    // Its drag on it, a click on the path still opens its file.
    back(cx, w, &view);
    press(cx, w, &format!("tool-target {write}"), MouseButton::Left, Modifiers::default());
    assert_eq!(shown(cx, &view).map(|s| s.1), Some(path("crates/relay/tests/refresh_race.rs")));
}

/// §9.1's one-shot trim, for files too (G178-01): a file tab's burst of
/// jobs ending, and its view let go when it closes, each trim the heap
/// once the window is quiet; nothing after, no recurring poll.
#[gpui_kit::test]
fn a_file_tabs_jobs_and_its_closing_trim_once_each(cx: &mut TestAppContext) {
    let (w, view, _e) = demo(cx);
    let count = std::sync::Arc::new(std::sync::atomic::AtomicU64::new(0));
    let c = count.clone();
    view.update(cx, |v, _| {
        v.fx.pin_clock();
        v.images.borrow_mut().trim.op = std::sync::Arc::new(move || {
            c.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        });
    });
    let trims = |_: &mut TestAppContext| count.load(std::sync::atomic::Ordering::SeqCst);
    let later = |cx: &mut TestAppContext, ms: u64| {
        let d = std::time::Duration::from_millis(ms);
        view.read_with(cx, |v, _| v.fx.set_clock(v.fx.tick() + d));
        cx.executor().advance_clock(d);
        cx.run_until_parked();
    };
    let idle = crate::images::TRIM_IDLE.as_millis() as u64;
    // Whatever the demo's own decodes ask, over.
    later(cx, 5 * idle);
    let before = trims(cx);
    let write = row(cx, &view, WRITE);
    press(cx, w, &format!("tool-target {write}"), MouseButton::Left, Modifiers::default());
    highlighted(cx, w, &view);
    assert_eq!(trims(cx), before, "not before the wait");
    later(cx, idle);
    assert_eq!(trims(cx), before + 1, "its jobs' burst over: trimmed once");
    later(cx, 5 * idle);
    assert_eq!(trims(cx), before + 1, "nothing since: never again");
    // Closed: its view let go, one trim more.
    view.update(cx, |v, cx| {
        let ix = v.model.tabs.iter().position(|t| t.kind == Kind::File).unwrap();
        v.model.tabs.close(ix);
        cx.notify();
    });
    cx.run_until_parked();
    settle(cx, w, 8);
    assert_eq!(view.read_with(cx, |v, _| v.model.open_files.views.len()), 0, "let go");
    later(cx, idle);
    assert_eq!(trims(cx), before + 2, "its view gone: trimmed once");
    later(cx, 5 * idle);
    assert_eq!(trims(cx), before + 2);
}

/// §7.1's hostile set (G178-01): 50 changes to the open file, each drawn,
/// while its jobs pend (none runs between them). Only the latest version's
/// view is held and prepared; what was queued for the others goes before
/// it starts, what ran lands on nothing; then nothing runs.
#[gpui_kit::test]
fn fifty_rapid_changes_while_jobs_pend_install_only_the_latest(cx: &mut TestAppContext) {
    let (w, view, _e) = demo(cx);
    let version = |n: usize| -> String { (0..3000).map(|i| format!("fn v{n}_{i}() -> u32 {{ {i} }}\n")).collect() };
    let raw = wrote(cx, &view, "crates/relay/src/churn.rs", "churn0", &version(0));
    // Opened and drawn: its preparation queued, started, not yet run.
    view.update(cx, |v, cx| {
        assert!(v.open_file(SID, &raw, false, None, cx));
        cx.notify();
    });
    let started0 = view.read_with(cx, |v, _| v.file_views.started);
    assert!(started0 >= 1, "its preparation started");
    for n in 1..=50 {
        let (raw2, id) = (raw.clone(), format!("churn{n}"));
        view.update(cx, |v, cx| {
            let ev = |e: serde_json::Value| synaps_client::protocol::decode_event(&json!({"ev": "stream", "event": e})).unwrap();
            let of = &mut v.model.open_files;
            let call = json!({"kind": "llm", "llm": "tool_use", "tool_name": "write", "tool_id": id, "input": {"path": raw2, "content": version(n)}});
            of.event(SID, &ev(call), "2026-12-12T14:31:00Z", None);
            of.event(SID, &ev(json!({"kind": "llm", "llm": "tool_result", "tool_id": id, "result": "ok"})), "2026-12-12T14:31:01Z", None);
            cx.notify();
        });
    }
    cx.run_until_parked();
    highlighted(cx, w, &view);
    let (views, started, held_work, latest) = view.update(cx, |v, _| {
        let tab = v.model.tabs.visible().cloned().expect("the file tab");
        let look = v.model.open_files.look(tab.id, tab.file.as_ref().unwrap(), true);
        let latest = match look.version.map(|x| x.content) {
            Some(crate::wirefiles::Content::Kept(id)) => Some(id),
            _ => None,
        };
        let of = &v.model.open_files;
        (of.views.keys(), v.file_views.started, of.wire.work.held(), latest)
    });
    assert_eq!(views.len(), 1, "one view held: {views:?}");
    assert_eq!(Some(views[0].source), latest, "the latest version's");
    let ready = view.read_with(cx, |v, _| matches!(v.model.open_files.views.hl(views[0]), Some(crate::viewcache::Hl::Ready(_))));
    assert!(ready, "it is highlighted");
    assert!(started - started0 <= 3, "the queued jobs of versions gone went before they started: {} more", started - started0);
    assert_eq!(held_work, 0);
    for _ in 0..4 {
        cx.run_until_parked();
        settle(cx, w, 8);
    }
    assert_eq!(view.read_with(cx, |v, _| v.file_views.started), started, "then nothing runs");
}

/// What a tab says, exactly ([`AppView::file_words`]).
fn words(cx: &mut TestAppContext, view: &Entity<AppView>) -> (String, Vec<String>) {
    view.update(cx, |v, _| {
        let t = v.model.tabs.visible().cloned().expect("a tab");
        let w = v.file_words(t.id, t.file.as_ref().expect("a file tab"));
        (w.says, w.lines)
    })
}

/// R178-01: a file whose highlighting there's no room for is drawn plain
/// and says so (the work budget refused its job); a file with room says
/// nothing of it.
#[gpui_kit::test]
fn highlighting_with_no_room_is_plain_and_says_so(cx: &mut TestAppContext) {
    let (w, view, _e) = demo(cx);
    let write = row(cx, &view, WRITE);
    press(cx, w, &format!("tool-target {write}"), MouseButton::Left, Modifiers::default());
    highlighted(cx, w, &view);
    assert!(!words(cx, &view).1.iter().any(|l| l == crate::fileview::NO_ROOM));
    back(cx, w, &view);
    // No room for any job now: the next file's preparation is refused.
    let before = view.read_with(cx, |v, _| v.file_views.started);
    view.update(cx, |v, _| v.model.open_files.wire.work = crate::work::Work::with_cap(1 << 10));
    let raw = wrote(cx, &view, "crates/relay/src/tight.rs", "tight1", "fn a() {}\n");
    view.update(cx, |v, cx| assert!(v.open_file(SID, &raw, false, None, cx)));
    cx.run_until_parked();
    settle(cx, w, 8);
    let (says, lines) = words(cx, &view);
    assert!(says.starts_with("write payload · reported successful · ") && says.ends_with(" · 1 line"), "{says}");
    assert_eq!(lines, [crate::fileview::NO_ROOM]);
    assert_eq!(view.read_with(cx, |v, _| v.file_views.started), before, "no job ran for it");
}

/// G178-02: what a tab says, exactly, as its lineage goes (§3.6): a
/// read's caption and honest lines; Raw has no line about a read's lines;
/// its history replaced by a summary (the same conversation): its calls
/// gone, not on the wire; its session gone from the list: let go of.
#[gpui_kit::test]
fn a_tabs_words_are_its_versions_exactly(cx: &mut TestAppContext) {
    let (w, view, _e) = demo(cx);
    let read = row(cx, &view, READ);
    press(cx, w, &format!("tool-target {read}"), MouseButton::Left, Modifiers::default());
    cx.run_until_parked();
    settle(cx, w, 8);
    let (says, lines) = words(cx, &view);
    assert!(says.starts_with("lines 41–50 of 214 · read snapshot · ") && says.ends_with(" · 10 lines"), "{says}");
    // Between them, when it was read: the local time, HH:MM.
    let when = says.strip_prefix("lines 41–50 of 214 · read snapshot · ").and_then(|r| r.strip_suffix(" · 10 lines"));
    assert!(
        when.is_some_and(|t| t.len() == 5 && t.char_indices().all(|(i, c)| if i == 2 { c == ':' } else { c.is_ascii_digit() })),
        "{says}"
    );
    assert_eq!(lines.last().map(String::as_str), Some(crate::wirefiles::LINES_NOT_BYTES), "{lines:?}");
    // Raw: what the wire carried, so no line about a read's lines.
    view.update(cx, |v, _| {
        let t = v.model.tabs.visible().map(|t| t.id).unwrap();
        v.file_mode(t, FileMode::Raw);
    });
    let (raw_says, raw) = words(cx, &view);
    assert!(!raw.iter().any(|l| l == crate::wirefiles::LINES_NOT_BYTES), "{raw:?}");
    assert!(!raw_says.ends_with(" lines"), "Raw counts no lines: {raw_says}");
    // Its history replaced by a summary: its read gone with its calls.
    view.update(cx, |v, _| {
        let mut replace = synaps_client::HistoryUpdate::Replace { messages: vec![json!({"role": "user", "content": "summary"})] };
        v.model.open_files.history(SID, &mut replace, None);
    });
    let (_, replaced) = words(cx, &view);
    assert_eq!(replaced, [crate::wirefiles::NOT_ON_WIRE]);
    // Its session gone from the list: let go of, said so; nothing to draw.
    view.update(cx, |v, _| v.model.open_files.listed(&std::collections::HashSet::new(), &std::collections::HashSet::new()));
    let (says, closed) = words(cx, &view);
    assert_eq!((says.as_str(), closed), ("", vec![crate::wirefiles::EVICTED.to_string()]));
}

/// G178-02: Raw, a binary file and one over `HL_MAX` start no highlighting
/// work and are plain by what they are (no line says "no room").
#[gpui_kit::test]
fn raw_binary_and_over_the_cap_start_no_highlighting(cx: &mut TestAppContext) {
    let (w, view, _e) = demo(cx);
    let started = |cx: &mut TestAppContext| view.read_with(cx, |v, _| v.file_views.started);
    let big = "fn a() {}\n".repeat(crate::filetext::HL_MAX / 10 + 1);
    let files = [
        ("crates/relay/src/bin.rs", "bin1", "fn a() {}\n\0\n".to_string(), FileMode::Source),
        ("crates/relay/src/big.rs", "big1", big, FileMode::Source),
        ("crates/relay/src/raw.rs", "raw1", "fn a() {}\n".to_string(), FileMode::Raw),
    ];
    for (name, id, text, mode) in files {
        let raw = wrote(cx, &view, name, id, &text);
        view.update(cx, |v, cx| {
            assert!(v.open_file(SID, &raw, false, None, cx));
            let t = v.model.tabs.visible().map(|t| t.id).unwrap();
            v.file_mode(t, mode);
            cx.notify();
        });
        cx.run_until_parked();
        settle(cx, w, 8);
        assert_eq!(started(cx), 0, "{name}: no job");
        let key = view.update(cx, |v, _| {
            let t = v.model.tabs.visible().cloned().unwrap();
            v.file_words(t.id, t.file.as_ref().unwrap()).body.map(|b| b.0)
        });
        let key = key.expect("drawn");
        let (plain, short) = view.read_with(cx, |v, _| {
            let views = &v.model.open_files.views;
            (matches!(views.hl(key), Some(crate::viewcache::Hl::Plain)), views.no_room(key))
        });
        assert!(plain && !short, "{name}: plain by what it is");
        assert!(!words(cx, &view).1.iter().any(|l| l == crate::fileview::NO_ROOM));
    }
}

/// G178-02: a file tab's mode and selection change in its own pane, the
/// focused one or another; the other pane's tab stays as it was.
#[gpui_kit::test]
fn a_file_tabs_mode_and_lines_change_in_its_own_pane(cx: &mut TestAppContext) {
    let (w, view, _e) = roomy(cx);
    let big: String = (0..300).map(|i| format!("fn f{i}() -> u32 {{ {i} }}\n")).collect();
    let raw = wrote(cx, &view, "crates/relay/src/big.rs", "big1", &big);
    let ids = panes(cx, w, &view, 2);
    let tabs = [open_in(cx, &view, ids[0], &raw, 1), open_in(cx, &view, ids[1], &raw, 200)];
    cx.run_until_parked();
    settle(cx, w, 8);
    // Each tab, wherever it is: its mode and selection.
    let of = |cx: &mut TestAppContext, tab: u64| {
        view.read_with(cx, |v, _| {
            let cur = v.model.tabs.iter().find(|t| t.id == tab).cloned();
            let t = cur.or_else(|| v.panes.iter().find_map(|p| p.parked.tabs.iter().find(|t| t.id == tab).cloned())).expect("the tab");
            let f = t.file.expect("a file tab");
            (f.mode, f.sel)
        })
    };
    assert_eq!(view.read_with(cx, |v, _| v.panes.focused), ids[1]);
    // The other pane's (parked) tab, then the focused one's.
    view.update(cx, |v, cx| {
        v.file_mode(tabs[0], FileMode::Raw);
        v.select_line(tabs[1], 200, false);
        v.select_line(tabs[0], 3, false);
        cx.notify();
    });
    assert_eq!(of(cx, tabs[0]), (FileMode::Raw, Some((3, 3))));
    assert_eq!(of(cx, tabs[1]), (FileMode::Source, Some((200, 200))));
    view.update(cx, |v, _| v.select_line(tabs[1], 205, true));
    assert_eq!(of(cx, tabs[1]).1, Some((200, 205)), "extended in its own pane");
    assert_eq!(of(cx, tabs[0]).1, Some((3, 3)));
}

/// R178-10 in the window: Shady's raw-string file opened: its preparation
/// declines it, drawn plain and saying why; no job after (no retry); closed,
/// nothing of it held.
#[gpui_kit::test]
fn a_file_too_complex_to_highlight_is_plain_and_says_so(cx: &mut TestAppContext) {
    let (w, view, _e) = demo(cx);
    let text = format!("let s = r#\"{}{}", "x".repeat(600 * 1024), "\n".repeat(65_536));
    let raw = wrote(cx, &view, "crates/relay/src/big.rs", "big1", &text);
    view.update(cx, |v, cx| assert!(v.open_file(SID, &raw, false, None, cx)));
    highlighted(cx, w, &view);
    let state = |cx: &mut TestAppContext| {
        view.update(cx, |v, _| {
            let t = v.model.tabs.visible().cloned().unwrap();
            let words = v.file_words(t.id, t.file.as_ref().unwrap());
            let key = words.body.as_ref().map(|b| b.0).unwrap();
            let c = &v.model.open_files.views;
            let plain = matches!(c.hl(key), Some(crate::viewcache::Hl::Plain));
            (words.lines.iter().any(|l| l == crate::fileview::TOO_COMPLEX), plain, c.no_room(key), v.file_views.started)
        })
    };
    let (says, plain, no_room, started) = state(cx);
    assert_eq!((says, plain, no_room), (true, true, false), "plain, saying why");
    for _ in 0..4 {
        cx.run_until_parked();
        settle(cx, w, 8);
    }
    assert_eq!(state(cx).3, started, "no retry");
    view.update(cx, |v, cx| {
        let ix = v.model.tabs.iter().position(|t| t.kind == Kind::File).unwrap();
        v.model.tabs.close(ix);
        cx.notify();
    });
    cx.run_until_parked();
    settle(cx, w, 8);
    assert_eq!(view.read_with(cx, |v, _| (v.model.open_files.views.len(), v.model.open_files.wire.work.held())), (0, 0));
}

/// R178-05: a FILES row dropped on a tab in another pane's strip: its
/// file in a tab of its own in that pane, no new pane.
#[gpui_kit::test]
fn a_files_row_dropped_on_a_tab_opens_its_file_in_that_pane(cx: &mut TestAppContext) {
    let (w, view, _e) = roomy(cx);
    // A write's path to the right edge: a second pane, its file there.
    let write = row(cx, &view, WRITE);
    let id = view.read_with(cx, |v, _| v.panes.focused.index());
    let b = bounds(cx, w, format!("pane {id}")).or_else(|| bounds(cx, w, "pane-centre".into())).expect("the pane drawn");
    let from = at(cx, w, &format!("tool-target {write}"));
    drag(cx, w, from, point(b.right() - px(10.), b.center().y));
    play(cx, w, &view);
    assert_eq!(view.read_with(cx, |v, _| v.panes.len()), 2, "split off");
    let (tab, _) = shown(cx, &view).expect("its file");
    let there = view.read_with(cx, |v, _| v.panes.focused.index());
    // From the session's pane, a FILES row onto that tab.
    view.update(cx, |v, cx| v.focus_nth(0, cx));
    cx.run_until_parked();
    settle(cx, w, 8);
    assert_ne!(view.read_with(cx, |v, _| v.panes.focused.index()), there);
    let from = at(cx, w, "files-row crates/relay/src/lib.rs");
    let to = bounds(cx, w, format!("tab {tab}")).expect("the tab drawn").center();
    drag(cx, w, from, to);
    play(cx, w, &view);
    assert_eq!(view.read_with(cx, |v, _| v.panes.len()), 2, "no new pane");
    assert_eq!(view.read_with(cx, |v, _| v.panes.focused.index()), there, "in the tab's pane");
    let own =
        view.read_with(cx, |v, _| v.model.tabs.visible().and_then(|t| Some((t.file.as_ref()?.raw.to_string(), t.file.as_ref()?.own))));
    assert_eq!(own, Some(("crates/relay/src/lib.rs".to_string(), true)), "a tab of its own");
}

/// A read whose result isn't a read's (a hook changed it): Source has no
/// text to show (it says why), Raw shows the result as it came.
#[gpui_kit::test]
fn an_unrecognized_reads_result_is_shown_in_raw_only(cx: &mut TestAppContext) {
    let (w, view, _e) = demo(cx);
    let raw = path("crates/relay/src/hooked.rs");
    land(
        cx,
        w,
        &view,
        vec![
            json!({"role": "assistant", "content": [{"type": "tool_use", "id": "toolu_h1", "name": "read", "input": {"path": raw, "offset": 0, "limit": 10}}]}),
            json!({"role": "user", "content": [{"type": "tool_result", "tool_use_id": "toolu_h1", "content": "[hook] this file is not shown"}]}),
        ],
    );
    play(cx, w, &view);
    view.update(cx, |v, cx| assert!(v.open_file(SID, &raw, false, None, cx)));
    cx.run_until_parked();
    settle(cx, w, 8);
    let body = |cx: &mut TestAppContext| {
        view.update(cx, |v, _| {
            let t = v.model.tabs.visible().cloned().expect("a tab");
            let words = v.file_words(t.id, t.file.as_ref().expect("a file tab"));
            (words.body.map(|(_, text, _)| text.to_string()), words.raw_ok)
        })
    };
    assert_eq!(body(cx), (None, true), "Source: nothing to show; Raw has");
    press(cx, w, "file-mode Raw", MouseButton::Left, Modifiers::default());
    assert_eq!(body(cx), (Some("[hook] this file is not shown".to_string()), true), "Raw: the result as it came");
}

/// The FILES rows' counts, as P1a's rail drew them (now in rows that open
/// their files): a write its lines written (`~N`); added lines (`+N`,
/// `~+N` approximate) if any, or if it was never written; removed (`−N`)
/// if any. The demo's three, a file written then added to, and a file
/// only cut.
#[gpui_kit::test]
fn a_files_rows_counts_are_its_changes(cx: &mut TestAppContext) {
    let (w, view, _e) = demo(cx);
    let (both, cut) = (path("crates/relay/src/both.rs"), path("crates/relay/src/cut.rs"));
    let call = |id: &str, name: &str, input: serde_json::Value| {
        [
            json!({"role": "assistant", "content": [{"type": "tool_use", "id": id, "name": name, "input": input}]}),
            json!({"role": "user", "content": [{"type": "tool_result", "tool_use_id": id, "content": "ok"}]}),
        ]
    };
    let messages = [
        call("toolu_c1", "write", json!({"path": both, "content": "a\nb\n"})),
        call("toolu_c2", "edit", json!({"path": both, "old_string": "a", "new_string": "a\nx\ny"})),
        call("toolu_c3", "edit", json!({"path": cut, "old_string": "p\nq\nr", "new_string": "r"})),
    ];
    land(cx, w, &view, messages.into_iter().flatten().collect());
    play(cx, w, &view);
    let rows = view.read_with(cx, |v, _| {
        let l = &v.model.lives[v.panes.cur.live].stats.files;
        l.files().iter().map(|f| (f.path.to_string(), f.written, f.added, f.removed, f.approx)).collect::<Vec<_>>()
    });
    let mut shown = Vec::new();
    for (path, written, added, removed, approx) in &rows {
        let t = if *approx { "~" } else { "" };
        let mut all = vec![format!("~{written}"), format!("{t}+{added}"), format!("−{removed}"), "~0".into(), "+0".into(), "−0".into()];
        all.dedup_by(|a, b| a == b);
        all.sort();
        all.dedup();
        let mut on: Vec<String> = all.into_iter().filter(|c| bounds(cx, w, format!("files-count {path} {c}")).is_some()).collect();
        on.sort();
        shown.push((path.rsplit('/').next().unwrap_or(path).to_string(), on));
    }
    shown.sort();
    let want = [
        ("both.rs", vec!["+2", "~2"]),
        ("cut.rs", vec!["+0", "−2"]),
        ("refresh_race.rs", vec!["~14"]),
        ("session.rs", vec!["+1", "−6"]),
        ("token_store.rs", vec!["+4"]),
    ];
    let want: Vec<(String, Vec<String>)> =
        want.into_iter().map(|(n, c)| (n.to_string(), c.into_iter().map(String::from).collect())).collect();
    assert_eq!(shown, want);
}
