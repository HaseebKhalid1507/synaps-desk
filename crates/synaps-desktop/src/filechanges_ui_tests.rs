//! A file tab's Changes and its live refresh ([`crate::filechanges`],
//! DESIGN §7.6, §8, §12 P1c): every call on its path as the desk saw it,
//! the bodies of those on screen made off the UI thread; a change under
//! way said, content moved only after its result; its last change marked
//! (from the edit for a projection, by the bounded diff otherwise) until
//! the next or Mark seen, its wash once (static when motion is reduced),
//! the view never scrolled by itself; no marks and an honest line when the
//! earlier version isn't kept; late jobs land on nothing; within the caps
//! across nine panes, all of it let go when the tabs close.

use gpui_kit::{
    AnyWindowHandle, AppContext as _, Entity, Modifiers, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, TestAppContext,
    VisualTestContext,
};
use serde_json::json;

use super::images_ui_tests::{bounds, open};
use super::{motion_level, settle};
use crate::app::AppView;
use crate::changes::{HEADING, SHELL_EFFECT};
use crate::demo::{CWD, SID};
use crate::tabs::{FileMode, Kind};

type Window = (AnyWindowHandle, Entity<AppView>, async_channel::Receiver<synaps_client::Event>);

fn demo(cx: &mut TestAppContext) -> Window {
    open(cx, SID, 2400.)
}

fn press(cx: &mut TestAppContext, w: AnyWindowHandle, sel: &str) {
    let position = bounds(cx, w, sel.into()).unwrap_or_else(|| panic!("{sel} drawn")).center();
    let mut vcx = VisualTestContext::from_window(w, cx);
    let (button, modifiers) = (MouseButton::Left, Modifiers::default());
    vcx.simulate_event(MouseMoveEvent { position, pressed_button: None, modifiers });
    vcx.simulate_event(MouseDownEvent { button, position, modifiers, click_count: 1, first_mouse: false });
    vcx.simulate_event(MouseUpEvent { button, position, modifiers, click_count: 1 });
    vcx.run_until_parked();
    settle(cx, w, 8);
}

/// A live event of the demo session's (at `at`).
fn heard(cx: &mut TestAppContext, view: &Entity<AppView>, e: serde_json::Value, at: &str) {
    view.update(cx, |v, cx| {
        let ev = synaps_client::protocol::decode_event(&json!({"ev": "stream", "event": e})).unwrap();
        v.model.open_files.event(SID, &ev, at, None);
        cx.notify();
    });
}

/// The session's call `id` of `tool` with `input` (live), and its result
/// `result` unless `None`.
fn call(cx: &mut TestAppContext, view: &Entity<AppView>, id: &str, tool: &str, input: serde_json::Value, result: Option<&str>) {
    heard(cx, view, json!({"kind": "llm", "llm": "response_start"}), "2026-12-12T14:30:00Z");
    heard(cx, view, json!({"kind": "llm", "llm": "tool_use", "tool_name": tool, "tool_id": id, "input": input}), "2026-12-12T14:30:00Z");
    if let Some(r) = result {
        heard(cx, view, json!({"kind": "llm", "llm": "tool_result", "tool_id": id, "result": r}), "2026-12-12T14:31:00Z");
    }
}

fn path(f: &str) -> String {
    format!("{CWD}/{f}")
}

/// Drawn, and every job run, until nothing is queued or running.
fn done(cx: &mut TestAppContext, w: AnyWindowHandle, view: &Entity<AppView>) {
    for _ in 0..60 {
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
    panic!("jobs still under way");
}

/// `raw` opened in the file tab (Source), drawn: its tab's id.
fn opened(cx: &mut TestAppContext, w: AnyWindowHandle, view: &Entity<AppView>, raw: &str) -> u64 {
    let tab = view.update(cx, |v, cx| {
        assert!(v.open_file(SID, raw, false, None, cx));
        cx.notify();
        v.model.tabs.visible().unwrap().id
    });
    done(cx, w, view);
    tab
}

/// What the file tab on screen says: its caption, its honest lines.
fn words(cx: &mut TestAppContext, view: &Entity<AppView>) -> (String, Vec<String>) {
    view.update(cx, |v, _| {
        let t = v.model.tabs.visible().cloned().expect("a tab");
        let w = v.file_words(t.id, t.file.as_ref().expect("a file tab"));
        (w.says, w.lines)
    })
}

/// The file tab on screen's mode.
fn mode(cx: &mut TestAppContext, view: &Entity<AppView>) -> Option<FileMode> {
    view.read_with(cx, |v, _| v.model.tabs.visible().and_then(|t| t.file.as_ref()).map(|f| f.mode))
}

/// Its Changes' rows as text (what's made; nothing asked for).
fn rows(cx: &mut TestAppContext, view: &Entity<AppView>) -> Vec<String> {
    view.update(cx, |v, _| v.changes_text())
}

/// The wheel turned at `at`, `dy` down.
fn wheel(cx: &mut TestAppContext, w: AnyWindowHandle, at: gpui_kit::Point<gpui_kit::Pixels>, dy: f32) {
    let ev = gpui_kit::ScrollEvent {
        position: at,
        delta: gpui_kit::ScrollDelta::Pixels(gpui_kit::point(gpui_kit::px(0.), gpui_kit::px(-dy))),
        modifiers: Modifiers::default(),
        touch_phase: gpui_kit::TouchPhase::Moved,
        source: gpui_kit::ScrollSource::Pointer,
    };
    let mut vcx = VisualTestContext::from_window(w, cx);
    vcx.simulate_event(ev);
    vcx.run_until_parked();
    settle(cx, w, 8);
}

/// One frame drawn, no task run (a job started stays under way).
fn draw_once(cx: &mut TestAppContext, w: AnyWindowHandle) {
    cx.update_window(w, |_, window, cx| window.simulate_next_frame(cx)).expect("the window");
}

/// Its last change's marks: the new rows of each change (first, end).
fn marks(cx: &mut TestAppContext, view: &Entity<AppView>, tab: u64) -> Option<Vec<(u32, u32)>> {
    view.read_with(cx, |v, _| {
        v.file_views.changes.marks(tab).and_then(|m| m.diff.clone()).map(|d| d.hunks.iter().map(|h| (h.new.start, h.new.end)).collect())
    })
}

fn made(cx: &mut TestAppContext, view: &Entity<AppView>) -> u64 {
    view.read_with(cx, |v, _| v.file_views.changes.made)
}

fn lines(n: usize, f: impl Fn(usize) -> String) -> String {
    (0..n).map(|i| format!("{}\n", f(i))).collect()
}

/// §7.6: Changes lists every call on the path in the order the desk saw
/// it, under its heading; an edit's body is what it replaced and what with,
/// made off the UI thread; a read says what it showed and has no body.
#[gpui_kit::test]
fn changes_list_each_call_on_the_path_and_its_body(cx: &mut TestAppContext) {
    let (w, view, _e) = demo(cx);
    let raw = path("crates/relay/src/token_store.rs");
    opened(cx, w, &view, &raw);
    press(cx, w, "file-mode Changes");
    done(cx, w, &view);
    assert_eq!(mode(cx, &view), Some(FileMode::Changes));
    let (says, notes) = words(cx, &view);
    assert_eq!((says.as_str(), notes), ("2 calls", vec![HEADING.to_string()]));
    assert!(bounds(cx, w, "file-note 0".into()).is_some(), "the heading drawn");
    let rows = rows(cx, &view);
    let at = |r: &str| r.split(" · ").skip(1).collect::<Vec<_>>().join(" · ");
    assert_eq!(at(&rows[0]), "read · reported successful · lines 41–50 of 214", "{rows:?}");
    assert_eq!(at(&rows[1]), "edit · reported successful", "{rows:?}");
    // The edit's strings, as a diff of one against the other.
    let body = &rows[2..];
    assert!(body.contains(&"+         let _turn = self.rotation.lock().await;".to_string()), "{rows:?}");
    assert!(body.contains(&"          let mut inner = self.inner.lock().await;".to_string()), "its context: {rows:?}");
    assert!(made(cx, &view) >= 1, "made by a job");
    assert!(bounds(cx, w, "changes-entry 1".into()).is_some() && bounds(cx, w, "changes-line 1 1".into()).is_some());
    // Then nothing runs.
    let n = made(cx, &view);
    for _ in 0..4 {
        cx.run_until_parked();
        settle(cx, w, 8);
    }
    assert_eq!(made(cx, &view), n);
}

/// §7.6: bodies are made for the entries on screen only (as they were
/// when asked: what's past the first screen isn't); scrolled down, the
/// ones there.
#[gpui_kit::test]
fn only_the_bodies_on_screen_are_made(cx: &mut TestAppContext) {
    let (w, view, _e) = demo(cx);
    let raw = path("crates/relay/src/many.rs");
    call(cx, &view, "m0", "write", json!({"path": raw, "content": lines(200, |i| format!("line {i}"))}), Some("ok"));
    for i in 0..80 {
        let input = json!({"path": raw, "old_string": format!("line {i}\n"), "new_string": format!("line {i} changed\nand more\n")});
        call(cx, &view, &format!("e{i}"), "edit", input, Some("ok"));
    }
    opened(cx, w, &view, &raw);
    press(cx, w, "file-mode Changes");
    done(cx, w, &view);
    let (bodies, text) = view.update(cx, |v, _| (v.model.open_files.views.extras(), v.changes_text()));
    assert!(bodies > 0 && bodies < 81, "{bodies} of 81 made");
    assert!(text.len() > 81, "{} rows", text.len());
    assert_eq!(text.last(), Some(&format!("· {}", crate::filechanges::BODY_WAIT)), "the last entry's: never on screen");
    // Its last entry wheeled to: its body made too.
    let list = view.read_with(cx, |v, _| v.model.tabs.visible().unwrap().id);
    let at = bounds(cx, w, format!("file-changes {list}")).expect("its list").center();
    for _ in 0..40 {
        wheel(cx, w, at, 2000.);
    }
    done(cx, w, &view);
    let last = rows(cx, &view).iter().rev().take(4).any(|r| r == "+ and more");
    assert!(last, "the last edit's body made");
}

/// §5: a FILES row of a file with no content (a shell's) opens its
/// Changes: the command, and that its effect isn't on the wire.
#[gpui_kit::test]
fn a_files_row_with_no_content_opens_its_changes(cx: &mut TestAppContext) {
    let (w, view, _e) = demo(cx);
    press(cx, w, "files-row crates/relay/src/lib.rs");
    done(cx, w, &view);
    assert_eq!(mode(cx, &view), Some(FileMode::Changes));
    let rows = rows(cx, &view);
    assert!(rows[0].ends_with("bash: sed -i · reported successful"), "{rows:?}");
    assert_eq!(
        rows[1..],
        ["  rm crates/relay/src/retry.rs && sed -i '/^mod retry;$/d' crates/relay/src/lib.rs".to_string(), format!("· {SHELL_EFFECT}")]
    );
    // One with content opens its Source.
    let back = view.update(cx, |v, _| v.model.tabs.iter().position(|t| t.kind == Kind::Session).unwrap());
    view.update(cx, |v, cx| {
        v.focus_tab(back);
        cx.notify();
    });
    settle(cx, w, 8);
    press(cx, w, "files-row crates/relay/tests/refresh_race.rs");
    assert_eq!(mode(cx, &view), Some(FileMode::Source));
}

/// §8: a change heard is said in the caption, the content as it was; its
/// result moves it (an edit on the write shown: its projection), its lines
/// marked from the edit (no diff job), a chip to them; Mark seen clears
/// them.
#[gpui_kit::test]
fn a_live_edit_moves_the_tab_after_its_result_and_marks_its_lines(cx: &mut TestAppContext) {
    let (w, view, _e) = demo(cx);
    let raw = path("crates/relay/src/live.rs");
    call(cx, &view, "w1", "write", json!({"path": raw, "content": lines(40, |i| format!("line {i}"))}), Some("ok"));
    let tab = opened(cx, w, &view, &raw);
    let input = json!({"path": raw, "old_string": "line 20\n", "new_string": "line 20\nnew a\nnew b\n"});
    call(cx, &view, "e1", "edit", input, None);
    settle(cx, w, 8);
    let (says, _) = words(cx, &view);
    assert!(says.ends_with(crate::fileview::CHANGING), "{says}");
    assert!(says.starts_with("write payload"), "the content as it was: {says}");
    assert_eq!(marks(cx, &view, tab), None);
    heard(cx, &view, json!({"kind": "llm", "llm": "tool_result", "tool_id": "e1", "result": "ok"}), "2026-12-12T14:32:00Z");
    done(cx, w, &view);
    let (says, _) = words(cx, &view);
    assert!(says.starts_with("reconstructed from tool inputs") && !says.contains(crate::fileview::CHANGING), "{says}");
    assert_eq!(marks(cx, &view, tab), Some(vec![(21, 23)]));
    assert_eq!(made(cx, &view), 0, "known from the edit: no diff ran");
    for n in [22, 23] {
        assert!(bounds(cx, w, format!("file-mark {n}")).is_some(), "line {n} marked");
    }
    assert!(bounds(cx, w, "file-mark 21".into()).is_none() && bounds(cx, w, "file-mark 24".into()).is_none());
    assert!(bounds(cx, w, "file-next-change".into()).is_some());
    press(cx, w, "file-mark-seen");
    assert_eq!(marks(cx, &view, tab), None);
    assert!(bounds(cx, w, "file-mark 22".into()).is_none() && bounds(cx, w, "file-next-change".into()).is_none());
    // Seen, it stays seen.
    settle(cx, w, 8);
    assert!(bounds(cx, w, "file-mark 22".into()).is_none());
}

/// §8: a new write is compared with the version shown off the UI thread
/// (the bounded diff), its changes marked; the view holds its top line
/// where lines above it moved it; the chip steps to the change.
#[gpui_kit::test]
fn a_new_write_is_diffed_off_the_ui_thread_and_the_view_holds_its_line(cx: &mut TestAppContext) {
    let (w, view, _e) = demo(cx);
    let raw = path("crates/relay/src/held.rs");
    let v1 = lines(300, |i| format!("l{i}"));
    call(cx, &view, "w1", "write", json!({"path": raw, "content": v1}), Some("ok"));
    let tab = opened(cx, w, &view, &raw);
    view.update(cx, |v, cx| {
        v.file_views.scroll[&tab].scroll_to_item_strict(100, gpui_kit::ScrollStrategy::Top);
        cx.notify();
    });
    settle(cx, w, 8);
    assert!(bounds(cx, w, "file-line 101".into()).is_some());
    let v2 = format!("{}{}", lines(10, |i| format!("new {i}")), v1.replace("l250\n", "changed\n"));
    call(cx, &view, "w2", "write", json!({"path": raw, "content": v2}), Some("ok"));
    done(cx, w, &view);
    assert_eq!(made(cx, &view), 1, "one diff, a job");
    assert_eq!(marks(cx, &view, tab), Some(vec![(0, 10), (260, 261)]));
    let top = |cx: &mut TestAppContext| view.read_with(cx, |v, _| v.file_views.changes.top(tab));
    assert_eq!(top(cx), Some(110), "its top line (l100) where it moved");
    assert!(bounds(cx, w, "file-line 111".into()).is_some());
    // The next change below: as near the top as the list goes (its end).
    let row_h = f32::from(bounds(cx, w, "file-line 111".into()).unwrap().size.height);
    let end = view.read_with(cx, |v, _| f32::from(v.file_views.scroll[&tab].0.borrow().base_handle.max_offset().y));
    let end = (end / row_h + 1e-3) as usize;
    press(cx, w, "file-next-change");
    assert_eq!(top(cx), Some(end.min(260)), "stepped down to the change at 260 (the list's end {end})");
    assert!(bounds(cx, w, "file-mark 261".into()).is_some());
    // At the end: the first again.
    press(cx, w, "file-next-change");
    assert_eq!(top(cx), Some(0), "past the last: the first");
    // Two steps between frames: two changes on (260, then 0 again).
    view.update(cx, |v, cx| {
        v.step_mark(tab);
        v.step_mark(tab);
        cx.notify();
    });
    settle(cx, w, 8);
    assert_eq!(top(cx), Some(0), "260, then 0 again");
}

/// §8: the earlier version not kept (refused by the ledger) or only part
/// of the file: no marks, and the line says why.
#[gpui_kit::test]
fn a_change_with_no_earlier_text_says_why_it_has_no_marks(cx: &mut TestAppContext) {
    let (w, view, _e) = demo(cx);
    let raw = path("crates/relay/src/gone.rs");
    call(cx, &view, "w1", "write", json!({"path": raw, "content": lines(20, |i| format!("a{i}"))}), Some("ok"));
    let tab = opened(cx, w, &view, &raw);
    // No work room: the edit's projection is refused (not kept).
    view.update(cx, |v, _| v.model.open_files.wire.work = crate::work::Work::with_cap(0));
    call(cx, &view, "e1", "edit", json!({"path": raw, "old_string": "a3\n", "new_string": "b3\n"}), Some("ok"));
    settle(cx, w, 8);
    let (_, notes) = words(cx, &view);
    assert!(notes.iter().any(|n| n.starts_with("not kept")), "{notes:?}");
    call(cx, &view, "w2", "write", json!({"path": raw, "content": lines(20, |i| format!("c{i}"))}), Some("ok"));
    done(cx, w, &view);
    let (_, notes) = words(cx, &view);
    let at = crate::fileview::clock("2026-12-12T14:31:00Z").unwrap();
    assert!(notes.contains(&format!("changed at {at} (no highlight: the earlier version isn't kept)")), "{notes:?}");
    assert_eq!(marks(cx, &view, tab), None);
    // Its new version over the payload cap: only its start kept.
    view.update(cx, |v, _| v.model.open_files.wire.store.set_payload_max(64));
    call(cx, &view, "w3", "write", json!({"path": raw, "content": lines(20, |i| format!("d{i}"))}), Some("ok"));
    done(cx, w, &view);
    let (_, notes) = words(cx, &view);
    assert!(notes.contains(&format!("changed at {at} (no highlight: only part of a version is here)")), "{notes:?}");
}

/// §8, P1 acceptance 7: the wash eases out once over `WASH`, then the
/// marks stay with nothing running; with motion reduced the marks are
/// static from the first frame.
#[gpui_kit::test]
fn the_wash_runs_once_and_is_static_when_motion_is_reduced(cx: &mut TestAppContext) {
    let (w, view, _e) = demo(cx);
    let raw = path("crates/relay/src/wash.rs");
    call(cx, &view, "w1", "write", json!({"path": raw, "content": lines(10, |i| format!("a{i}"))}), Some("ok"));
    let tab = opened(cx, w, &view, &raw);
    view.update(cx, |v, _| v.fx.pin_clock());
    call(cx, &view, "e0", "edit", json!({"path": raw, "old_string": "a7\n", "new_string": "b7\n"}), Some("ok"));
    done(cx, w, &view);
    let wash = |cx: &mut TestAppContext| {
        view.update(cx, |v, _| {
            let x = v.file_views.changes.marks(tab).and_then(|m| m.of).expect("marked");
            v.wash(tab, x)
        })
    };
    // Begun when its marks were first drawn.
    view.update(cx, |v, _| {
        let t = v.fx.now() + crate::filechanges::WASH;
        v.fx.set_clock(t);
    });
    assert_eq!(wash(cx), 0., "eased out since it was drawn");
    // The next change: a wash of its own.
    call(cx, &view, "e1", "edit", json!({"path": raw, "old_string": "a2\n", "new_string": "b2\n"}), Some("ok"));
    done(cx, w, &view);
    assert!(wash(cx) > 0.9, "lit as it lands");
    view.update(cx, |v, _| {
        let t = v.fx.now() + crate::filechanges::WASH;
        v.fx.set_clock(t);
    });
    assert_eq!(wash(cx), 0., "eased out");
    settle(cx, w, 8);
    assert!(bounds(cx, w, "file-mark 3".into()).is_some(), "the marks stay");
    let started = view.read_with(cx, |v, _| v.file_views.started);
    for _ in 0..4 {
        cx.run_until_parked();
        settle(cx, w, 8);
    }
    assert_eq!(view.read_with(cx, |v, _| v.file_views.started), started, "nothing runs at rest");
    // Reduced: static from the first frame.
    motion_level(cx, &view, crate::motion::Level::Reduced);
    call(cx, &view, "e2", "edit", json!({"path": raw, "old_string": "a5\n", "new_string": "b5\n"}), Some("ok"));
    done(cx, w, &view);
    assert_eq!(marks(cx, &view, tab), Some(vec![(5, 6)]), "the last change only");
    assert_eq!(wash(cx), 0.);
    assert!(bounds(cx, w, "file-mark 6".into()).is_some() && bounds(cx, w, "file-mark 3".into()).is_none());
}

/// P1 acceptance 4: a diff still to land when the lineage is replaced
/// lands on nothing: no marks, no view state, the replaced line.
#[gpui_kit::test]
fn a_late_diff_lands_on_nothing(cx: &mut TestAppContext) {
    let (w, view, _e) = demo(cx);
    let raw = path("crates/relay/src/late.rs");
    call(cx, &view, "w1", "write", json!({"path": raw, "content": lines(200, |i| format!("a{i}"))}), Some("ok"));
    let tab = opened(cx, w, &view, &raw);
    call(cx, &view, "w2", "write", json!({"path": raw, "content": lines(200, |i| format!("b{i}"))}), Some("ok"));
    // Drawn once: its diff asked for and started, not yet landed.
    draw_once(cx, w);
    let running = view.read_with(cx, |v, _| matches!(v.file_views.running, Some((crate::viewcache::FileJob::Make(_), _))));
    assert!(running, "its diff under way");
    view.update(cx, |v, cx| {
        let mut replace = synaps_client::HistoryUpdate::Replace { messages: vec![json!({"role": "user", "content": "summary"})] };
        v.model.open_files.history(SID, &mut replace, None);
        cx.notify();
    });
    done(cx, w, &view);
    assert_eq!(marks(cx, &view, tab), None);
    assert_eq!(view.read_with(cx, |v, _| (v.model.open_files.views.extras(), v.model.open_files.wire.work.held())), (0, 0));
    let (_, notes) = words(cx, &view);
    assert!(!notes.iter().any(|n| n.contains("no highlight")), "{notes:?}");
}

/// P1 acceptance 2, on screen: two edits in one step with no evidence of
/// their order: stale, no projection, no marks (the first's projection,
/// shown while the second ran, withdrawn: not a change of the file).
#[gpui_kit::test]
fn same_step_edits_without_evidence_are_stale_on_screen(cx: &mut TestAppContext) {
    let (w, view, _e) = demo(cx);
    let raw = path("crates/relay/src/step.rs");
    call(cx, &view, "w1", "write", json!({"path": raw, "content": "a\nb\n"}), Some("ok"));
    let tab = opened(cx, w, &view, &raw);
    heard(cx, &view, json!({"kind": "llm", "llm": "response_start"}), "2026-12-12T14:33:00Z");
    for (id, old, new) in [("x", "a", "A"), ("y", "b", "B")] {
        heard(
            cx,
            &view,
            json!({"kind": "llm", "llm": "tool_use", "tool_name": "edit", "tool_id": id, "input": {"path": raw, "old_string": old, "new_string": new}}),
            "2026-12-12T14:33:00Z",
        );
    }
    heard(cx, &view, json!({"kind": "llm", "llm": "tool_result", "tool_id": "x", "result": "ok"}), "2026-12-12T14:34:00Z");
    done(cx, w, &view);
    heard(cx, &view, json!({"kind": "llm", "llm": "tool_result", "tool_id": "y", "result": "ok"}), "2026-12-12T14:34:00Z");
    done(cx, w, &view);
    let (says, notes) = words(cx, &view);
    assert!(says.starts_with("write payload"), "{says}");
    assert!(notes.iter().any(|n| n.ends_with("2 changes in one step; the order they ran in isn't known")), "{notes:?}");
    assert_eq!(marks(cx, &view, tab), None);
    // Changes says so of each.
    press(cx, w, "file-mode Changes");
    done(cx, w, &view);
    let heads: Vec<String> = rows(cx, &view).into_iter().filter(|r| r.contains(" · edit · ")).collect();
    assert_eq!(heads.len(), 2, "{heads:?}");
    assert!(heads.iter().all(|h| h.ends_with(" · 2 changes in one step; the order they ran in isn't known")), "{heads:?}");
}

/// Shady #178 round 3 (P3 test debt, the caption P1c adds to): a read's
/// exact captions. A complete read's provenance counts its lines, so its
/// facts don't again; a ranged read's says which, then how many (as P1b
/// pinned it).
#[gpui_kit::test]
fn a_reads_caption_counts_its_lines_once(cx: &mut TestAppContext) {
    let (w, view, _e) = demo(cx);
    let at = crate::fileview::clock("2026-12-12T14:31:00Z").unwrap();
    let cases = [
        ("whole.rs", json!({}), "1\tfn a() {}\n2\tfn b() {}\n", format!("read snapshot · 2 lines · {at}")),
        (
            "ranged.rs",
            json!({"offset": 40, "limit": 2}),
            "41\tfn a() {}\n42\tfn b() {}\n\n... (3 more lines)",
            format!("lines 41–42 of 45 · read snapshot · {at} · 2 lines"),
        ),
    ];
    for (k, (name, range, result, caption)) in cases.into_iter().enumerate() {
        let raw = path(&format!("crates/relay/src/{name}"));
        let mut input = json!({"path": raw});
        input.as_object_mut().unwrap().extend(range.as_object().unwrap().clone());
        // A read's text is its history copy's (a live result is a preview).
        let id = format!("r{k}");
        view.update(cx, |v, cx| {
            let messages = vec![
                json!({"role": "assistant", "content": [{"type": "tool_use", "id": id, "name": "read", "input": input}], "_synaps_at": "2026-12-12T14:30:00Z"}),
                json!({"role": "user", "content": [{"type": "tool_result", "tool_use_id": id, "content": result}], "_synaps_at": "2026-12-12T14:31:00Z"}),
            ];
            let of = &mut v.model.open_files;
            let base_len = of.wire.folded(&of.lineage(SID).expect("its lineage")).expect("folded") as usize;
            of.history(SID, &mut synaps_client::HistoryUpdate::Append { base_len, messages }, None);
            cx.notify();
        });
        opened(cx, w, &view, &raw);
        assert_eq!(words(cx, &view).0, caption);
    }
}

/// §12's benchmark set (P1c): 50 rapid writes to a file shown in Source,
/// each drawn while the jobs for the one before pend (none runs between
/// them). Only the last change's diff is made; the others' go before they
/// start or stop; then nothing runs. Peak and after, measured.
#[gpui_kit::test]
fn fifty_rapid_writes_mark_only_the_last_change(cx: &mut TestAppContext) {
    let (w, view, _e) = demo(cx);
    let raw = path("crates/relay/src/churn.rs");
    // Version n: line n its own.
    let version = |n: usize| lines(3000, |i| if i == n { format!("fn v{n}() {{}}") } else { format!("fn f{i}() {{}}") });
    call(cx, &view, "c0", "write", json!({"path": raw, "content": version(0)}), Some("ok"));
    let tab = opened(cx, w, &view, &raw);
    let made0 = made(cx, &view);
    for n in 1..=50 {
        call(cx, &view, &format!("c{n}"), "write", json!({"path": raw, "content": version(n)}), Some("ok"));
        draw_once(cx, w);
    }
    done(cx, w, &view);
    let made = made(cx, &view) - made0;
    // Only the last wanted work starts (Shady #180: the measured level).
    assert!(made <= 2, "{made}");
    // The last change: version 49's line and version 50's, no other.
    assert_eq!(marks(cx, &view, tab), Some(vec![(49, 51)]));
    let (extras, held, work, work_peak, views_peak) = view.read_with(cx, |v, _| {
        let of = &v.model.open_files;
        (of.views.extras(), of.views.held(), of.wire.work.held(), of.wire.work.peak(), of.views.peak())
    });
    assert_eq!((extras, work), (1, 0), "its last change's diff only; no work held");
    assert!(work_peak <= crate::work::FILE_WORK_BYTES && views_peak <= crate::viewcache::FILE_VIEW_STATE_BYTES);
    // Then nothing runs.
    let started = view.read_with(cx, |v, _| v.file_views.started);
    for _ in 0..4 {
        cx.run_until_parked();
        settle(cx, w, 8);
    }
    assert_eq!(view.read_with(cx, |v, _| v.file_views.started), started);
    eprintln!("RAPID-50 writes: {made} diff jobs started, view state {held} B held (peak {views_peak} B), work peak {work_peak} B");
}

/// P1 acceptance 5 with Changes: nine panes, each a file's Changes (one
/// file's in three, so shared), its bodies within the view state's cap
/// and the work budget's; every file tab closed, nothing of them held.
#[gpui_kit::test]
fn nine_panes_of_changes_stay_within_their_caps_and_let_go_when_closed(cx: &mut TestAppContext) {
    use super::fileview_ui_tests::{open_in, panes, roomy};
    let (w, view, _e) = roomy(cx);
    let files: Vec<String> = (0..7).map(|k| path(&format!("crates/relay/src/nine{k}.rs"))).collect();
    for (k, raw) in files.iter().enumerate() {
        call(
            cx,
            &view,
            &format!("n{k}w"),
            "write",
            json!({"path": raw, "content": lines(400, |i| format!("line {i} of {k}"))}),
            Some("ok"),
        );
        for e in 0..30 {
            let input = json!({"path": raw, "old_string": format!("line {} of {k}\n", e * 10), "new_string": format!("line {} of {k}, edited\n", e * 10)});
            call(cx, &view, &format!("n{k}e{e}"), "edit", input, Some("ok"));
        }
    }
    let ids = panes(cx, w, &view, 9);
    let tabs: Vec<u64> = ids
        .iter()
        .enumerate()
        .map(|(i, p)| {
            let tab = open_in(cx, &view, *p, &files[i.saturating_sub(2)], 1);
            view.update(cx, |v, cx| {
                v.file_mode(tab, FileMode::Changes);
                cx.notify();
            });
            tab
        })
        .collect();
    done(cx, w, &view);
    for t in &tabs {
        assert!(bounds(cx, w, format!("file-changes {t}")).is_some(), "tab {t}'s Changes drawn");
    }
    let (extras, held, peak, work_peak, used) = view.read_with(cx, |v, _| {
        let of = &v.model.open_files;
        (of.views.extras(), of.views.held(), of.views.peak(), of.wire.work.peak(), of.wire.store.used())
    });
    assert!(extras > 0 && extras <= 7 * 31, "{extras}");
    assert!(peak <= crate::viewcache::FILE_VIEW_STATE_BYTES && work_peak <= crate::work::FILE_WORK_BYTES, "{peak} {work_peak}");
    assert!(used <= crate::wirefiles::FILE_SOURCE_BYTES);
    eprintln!("NINE-PANES Changes: {extras} bodies, view state {held} B held (peak {peak} B), work peak {work_peak} B, sources {used} B");
    view.update(cx, |v, cx| {
        let file = |v: &AppView| v.model.tabs.iter().position(|t| t.kind == Kind::File);
        for p in v.panes.ids() {
            v.focus_pane(p, crate::pane::KeysTo::Pane, cx);
            while let Some(ix) = file(v) {
                v.close_tab(ix);
            }
        }
        cx.notify();
    });
    done(cx, w, &view);
    let after = view.read_with(cx, |v, _| {
        let of = &v.model.open_files;
        (of.views.extras(), of.views.held(), of.wire.work.held(), of.holds())
    });
    assert_eq!(after, (0, 0, 0, 0), "closed: nothing of them held");
}

/// §7.6: a write's body is its lines' count, then its diff from the
/// version it followed (none before the first); a multi_edit's, its ops
/// naming the path.
#[gpui_kit::test]
fn a_writes_and_a_multi_edits_bodies_are_theirs(cx: &mut TestAppContext) {
    let (w, view, _e) = demo(cx);
    let raw = path("crates/relay/src/bodies.rs");
    call(cx, &view, "w1", "write", json!({"path": raw, "content": "a0\na1\na2\n"}), Some("ok"));
    call(cx, &view, "w2", "write", json!({"path": raw, "content": "a0\nB\na2\n"}), Some("ok"));
    let edits = json!([{"path": raw, "op": "replace", "anchor": "B", "text": "C"}]);
    call(cx, &view, "m1", "multi_edit", json!({"edits": edits}), Some("ok"));
    opened(cx, w, &view, &raw);
    press(cx, w, "file-mode Changes");
    done(cx, w, &view);
    let rows = rows(cx, &view);
    assert_eq!(rows.len(), 12, "{rows:?}");
    assert!(rows[0].contains(" · write · ") && rows[2].contains(" · write · ") && rows[8].contains(" · multi_edit · "), "{rows:?}");
    assert_eq!(rows[1..2], ["· wrote 3 lines"]);
    assert_eq!(rows[3..8], ["· wrote 3 lines", "  a0", "− a1", "+ B", "  a2"]);
    assert_eq!(rows[9..], ["· replace", "− B", "+ C"]);
}

/// §8: two edits since the tab last drew: its last change is from what it
/// showed, both edits, by the diff (not the last edit's lines alone).
#[gpui_kit::test]
fn edits_since_the_tab_last_drew_are_marked_by_the_diff(cx: &mut TestAppContext) {
    let (w, view, _e) = demo(cx);
    let raw = path("crates/relay/src/twice.rs");
    call(cx, &view, "w1", "write", json!({"path": raw, "content": lines(20, |i| format!("a{i}"))}), Some("ok"));
    let tab = opened(cx, w, &view, &raw);
    let show = |cx: &mut TestAppContext, f: &dyn Fn(&crate::tabs::Tab) -> bool| {
        view.update(cx, |v, cx| {
            let ix = v.model.tabs.iter().position(f).expect("the tab");
            v.focus_tab(ix);
            cx.notify();
        });
        settle(cx, w, 8);
    };
    show(cx, &|t| t.kind == Kind::Session);
    call(cx, &view, "e1", "edit", json!({"path": raw, "old_string": "a3\n", "new_string": "b3\n"}), Some("ok"));
    call(cx, &view, "e2", "edit", json!({"path": raw, "old_string": "a10\n", "new_string": "b10\n"}), Some("ok"));
    show(cx, &|t| t.id == tab);
    done(cx, w, &view);
    assert_eq!(marks(cx, &view, tab), Some(vec![(3, 4), (10, 11)]), "both, from what it showed");
    assert_eq!(made(cx, &view), 1, "by the diff");
}

/// §9: a body with no room in the view state says so in its place.
#[gpui_kit::test]
fn a_body_with_no_room_says_so(cx: &mut TestAppContext) {
    let (w, view, _e) = demo(cx);
    let raw = path("crates/relay/src/tight.rs");
    call(cx, &view, "w1", "write", json!({"path": raw, "content": lines(5, |i| format!("a{i}"))}), Some("ok"));
    call(cx, &view, "e1", "edit", json!({"path": raw, "old_string": "a3\n", "new_string": "b3\n"}), Some("ok"));
    let tab = opened(cx, w, &view, &raw);
    view.update(cx, |v, cx| {
        v.model.open_files.views = crate::viewcache::ViewCache::with_cap(1000);
        v.file_mode(tab, FileMode::Changes);
        cx.notify();
    });
    done(cx, w, &view);
    let rows = rows(cx, &view);
    let no_room = format!("· {}", crate::filechanges::BODY_NO_ROOM);
    assert_eq!(rows.len(), 4, "{rows:?}");
    assert_eq!([&rows[1], &rows[3]], [&no_room, &no_room]);
    assert_eq!(made(cx, &view), 0);
}

/// §9: a tab given another file lets the last one's bodies go.
#[gpui_kit::test]
fn a_tab_given_another_file_lets_its_bodies_go(cx: &mut TestAppContext) {
    let (w, view, _e) = demo(cx);
    press(cx, w, "files-row crates/relay/src/token_store.rs");
    press(cx, w, "file-mode Changes");
    done(cx, w, &view);
    let (tab, n) = view.read_with(cx, |v, _| (v.model.tabs.visible().unwrap().id, v.model.open_files.views.extras()));
    assert!(n >= 1, "its edit's body");
    view.update(cx, |v, cx| assert!(v.open_listed(SID, "crates/relay/src/lib.rs", false, cx)));
    done(cx, w, &view);
    let (now, n) = view.read_with(cx, |v, _| (v.model.tabs.visible().unwrap().id, v.model.open_files.views.extras()));
    assert_eq!((now, mode(cx, &view)), (tab, Some(FileMode::Changes)), "the same tab, a shell's file");
    assert_eq!(n, 1, "only its command's body");
}

/// A body whose text is let go of while its job waits: never started, its
/// reservations given back; the tab says its calls are gone.
#[gpui_kit::test]
fn a_waiting_body_whose_text_went_is_never_made(cx: &mut TestAppContext) {
    let (w, view, _e) = demo(cx);
    let raw = path("crates/relay/src/waits.rs");
    call(cx, &view, "w1", "write", json!({"path": raw, "content": lines(10, |i| format!("a{i}"))}), Some("ok"));
    for i in 0..2 {
        let input = json!({"path": raw, "old_string": format!("a{i}\n"), "new_string": format!("b{i}\n")});
        call(cx, &view, &format!("e{i}"), "edit", input, Some("ok"));
    }
    let tab = opened(cx, w, &view, &raw);
    view.update(cx, |v, cx| {
        v.file_mode(tab, FileMode::Changes);
        cx.notify();
    });
    draw_once(cx, w);
    let (running, queued) = view.read_with(cx, |v, _| {
        (matches!(v.file_views.running, Some((crate::viewcache::FileJob::Make(_), _))), v.model.open_files.wire.work.queued())
    });
    assert!(running && queued >= 1, "one under way, {queued} waiting");
    view.update(cx, |v, cx| {
        let mut replace = synaps_client::HistoryUpdate::Replace { messages: vec![json!({"role": "user", "content": "summary"})] };
        v.model.open_files.history(SID, &mut replace, None);
        cx.notify();
    });
    done(cx, w, &view);
    assert_eq!(made(cx, &view), 1, "only the one under way");
    let held = view
        .read_with(cx, |v, _| (v.model.open_files.views.extras(), v.model.open_files.views.held(), v.model.open_files.wire.work.held()));
    assert_eq!(held, (0, 0, 0));
    let (_, notes) = words(cx, &view);
    assert_eq!(notes, [HEADING, crate::wirefiles::NOT_ON_WIRE]);
}

// ── Shady round 1 (#180) ─────────────────────────────────────────────

/// The history's copy of the session's call `id` of `tool` (its input
/// `input`), appended, with its result.
fn historied(cx: &mut TestAppContext, view: &Entity<AppView>, id: &str, tool: &str, input: serde_json::Value) {
    view.update(cx, |v, cx| {
        let messages = vec![
            json!({"role": "assistant", "content": [{"type": "tool_use", "id": id, "name": tool, "input": input}], "_synaps_at": "2026-12-12T14:32:00Z"}),
            json!({"role": "user", "content": [{"type": "tool_result", "tool_use_id": id, "content": "ok"}], "_synaps_at": "2026-12-12T14:32:00Z"}),
        ];
        let of = &mut v.model.open_files;
        let base_len = of.wire.folded(&of.lineage(SID).expect("its lineage")).expect("folded") as usize;
        of.history(SID, &mut synaps_client::HistoryUpdate::Append { base_len, messages }, None);
        cx.notify();
    });
}

/// Shady R180-04 on screen: history correcting the write a tab shows
/// marks the text it draws, its diff asked for again, whether the first
/// had landed or not; after Mark seen, the correction itself is marked.
#[gpui_kit::test]
fn a_corrected_write_is_marked_by_the_text_it_draws(cx: &mut TestAppContext) {
    let (w, view, _e) = demo(cx);
    let raw = path("crates/relay/src/hooked.rs");
    let v = |n: &[usize]| lines(200, |i| if n.contains(&i) { format!("x{i}") } else { format!("l{i}") });
    call(cx, &view, "w1", "write", json!({"path": raw, "content": v(&[])}), Some("ok"));
    // Its history copy (the same): the corrections below are in order after it.
    historied(cx, &view, "w1", "write", json!({"path": raw, "content": v(&[])}));
    let tab = opened(cx, w, &view, &raw);
    // Its diff under way when history corrects it.
    call(cx, &view, "w2", "write", json!({"path": raw, "content": v(&[10])}), Some("ok"));
    draw_once(cx, w);
    historied(cx, &view, "w2", "write", json!({"path": raw, "content": v(&[50])}));
    done(cx, w, &view);
    assert_eq!(marks(cx, &view, tab), Some(vec![(50, 51)]), "the text drawn's");
    // Its diff landed, then corrected.
    call(cx, &view, "w3", "write", json!({"path": raw, "content": v(&[50, 100])}), Some("ok"));
    done(cx, w, &view);
    assert_eq!(marks(cx, &view, tab), Some(vec![(100, 101)]));
    historied(cx, &view, "w3", "write", json!({"path": raw, "content": v(&[50, 150])}));
    done(cx, w, &view);
    assert_eq!(marks(cx, &view, tab), Some(vec![(150, 151)]));
    // Seen, then corrected: the correction's own lines.
    call(cx, &view, "w4", "write", json!({"path": raw, "content": v(&[50, 150, 180])}), Some("ok"));
    done(cx, w, &view);
    press(cx, w, "file-mark-seen");
    assert_eq!(marks(cx, &view, tab), None);
    historied(cx, &view, "w4", "write", json!({"path": raw, "content": v(&[50, 150, 190])}));
    done(cx, w, &view);
    assert_eq!(marks(cx, &view, tab), Some(vec![(180, 181), (190, 191)]));
}

/// Shady's `hold_top` waiver: a tab's top saved in Source, then two
/// changes while it shows Raw (its version moved on twice): back in
/// Source, its top isn't mapped through the last change, from a text it
/// never drew there.
#[gpui_kit::test]
fn a_top_saved_before_raw_isnt_mapped_through_a_change_it_never_drew(cx: &mut TestAppContext) {
    let (w, view, _e) = demo(cx);
    let raw = path("crates/relay/src/modes.rs");
    let a = lines(300, |i| format!("l{i}"));
    call(cx, &view, "w1", "write", json!({"path": raw, "content": a}), Some("ok"));
    let tab = opened(cx, w, &view, &raw);
    view.update(cx, |v, cx| {
        v.file_views.scroll[&tab].scroll_to_item_strict(100, gpui_kit::ScrollStrategy::Top);
        cx.notify();
    });
    settle(cx, w, 8);
    let top = |cx: &mut TestAppContext| view.read_with(cx, |v, _| v.file_views.changes.top(tab));
    assert_eq!(top(cx), Some(100));
    press(cx, w, "file-mode Raw");
    // Ten lines above, then ten more.
    let b = format!("{}{a}", lines(10, |i| format!("b{i}")));
    call(cx, &view, "w2", "write", json!({"path": raw, "content": b}), Some("ok"));
    done(cx, w, &view);
    let c = format!("{}{b}", lines(10, |i| format!("c{i}")));
    call(cx, &view, "w3", "write", json!({"path": raw, "content": c}), Some("ok"));
    done(cx, w, &view);
    press(cx, w, "file-mode Source");
    done(cx, w, &view);
    assert_eq!(top(cx), Some(100), "where it was: not mapped through b → c (110)");
}

// ── Shady round 2 (#180) ─────────────────────────────────────────────

/// Shady R180-04b: history correcting the write beneath an edit a tab
/// drew: its marks are from the text it drew (the edit's line and the
/// correction's), not the edit's region on the corrected write.
#[gpui_kit::test]
fn a_write_corrected_beneath_a_drawn_edit_is_marked_from_the_text_drawn(cx: &mut TestAppContext) {
    let (w, view, _e) = demo(cx);
    let raw = path("crates/relay/src/beneath.rs");
    let v = |a: &str| lines(200, |i| [(10, a), (100, "x")].iter().find(|l| l.0 == i).map_or(format!("l{i}"), |l| l.1.to_string()));
    call(cx, &view, "w1", "write", json!({"path": raw, "content": v("a")}), Some("ok"));
    let tab = opened(cx, w, &view, &raw);
    let e1 = json!({"path": raw, "old_string": "x\n", "new_string": "y\n"});
    call(cx, &view, "e1", "edit", e1.clone(), Some("ok"));
    done(cx, w, &view);
    assert_eq!((marks(cx, &view, tab), made(cx, &view)), (Some(vec![(100, 101)]), 0), "from the edit: no diff");
    historied(cx, &view, "w1", "write", json!({"path": raw, "content": v("b")}));
    historied(cx, &view, "e1", "edit", e1);
    done(cx, w, &view);
    assert_eq!(marks(cx, &view, tab), Some(vec![(10, 11), (100, 101)]), "a → b and x → y, from what it drew");
}

/// Shady R180-04b: history correcting an earlier edit beneath the one a
/// tab's change is to: its marks are from the text it drew, not the
/// later edit's region on the corrected one.
#[gpui_kit::test]
fn an_edit_corrected_beneath_a_later_one_is_marked_from_the_text_drawn(cx: &mut TestAppContext) {
    let (w, view, _e) = demo(cx);
    let raw = path("crates/relay/src/under.rs");
    let a = lines(200, |i| [(100, "x"), (150, "p")].iter().find(|l| l.0 == i).map_or(format!("l{i}"), |l| l.1.to_string()));
    call(cx, &view, "w1", "write", json!({"path": raw, "content": a}), Some("ok"));
    historied(cx, &view, "w1", "write", json!({"path": raw, "content": a}));
    let tab = opened(cx, w, &view, &raw);
    call(cx, &view, "e1", "edit", json!({"path": raw, "old_string": "x\n", "new_string": "y\n"}), Some("ok"));
    done(cx, w, &view);
    let e2 = json!({"path": raw, "old_string": "p\n", "new_string": "q\n"});
    call(cx, &view, "e2", "edit", e2.clone(), Some("ok"));
    done(cx, w, &view);
    assert_eq!((marks(cx, &view, tab), made(cx, &view)), (Some(vec![(150, 151)]), 0), "from the edit: no diff");
    historied(cx, &view, "e1", "edit", json!({"path": raw, "old_string": "x\n", "new_string": "z\n"}));
    historied(cx, &view, "e2", "edit", e2);
    done(cx, w, &view);
    assert_eq!(marks(cx, &view, tab), Some(vec![(100, 101), (150, 151)]), "y → z and p → q, from what it drew");
}
