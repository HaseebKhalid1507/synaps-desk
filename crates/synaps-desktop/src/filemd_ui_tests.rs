//! Markdown file tabs in the window ([`crate::filemd`], DESIGN §7.3, §12
//! P1d): a complete Markdown file opens Rendered and switches to Source
//! and back; a partial read, an excerpt or a file its plan refuses shows
//! its Source and says why; its plan is made off the UI thread and its
//! view's parse on the kit's executor, never in a frame; the mode chosen
//! is the next Markdown file's (D10); a view with no room shows the
//! Source and says so; a late job lands on nothing; at rest nothing runs;
//! a view holds no more than its estimate. A file tab's external open
//! (§7.8, P2d): offered for the file's bytes only, a private copy handed
//! to the system, HTML's warning beside its action, a refusal's line.

use gpui_kit::{AnyWindowHandle, AppContext as _, Entity, Modifiers, TestAppContext, VisualTestContext};
use serde_json::json;

use super::answer_tests::{has, land, play};
use super::images_ui_tests::{bounds, open};
use super::settle;
use crate::app::AppView;
use crate::demo::{CWD, SID};
use crate::filemd::{self, NotRendered};
use crate::tabs::FileMode;

pub(super) type Window = (AnyWindowHandle, Entity<AppView>, async_channel::Receiver<synaps_client::Event>);

pub(super) fn demo(cx: &mut TestAppContext) -> Window {
    open(cx, SID, 2400.)
}

/// The session's call `id` of `tool` on `name` (under the demo's folder)
/// with `input` beside its path, and its result: the path.
pub(super) fn call(
    cx: &mut TestAppContext,
    view: &Entity<AppView>,
    tool: &str,
    name: &str,
    id: &str,
    input: serde_json::Value,
    result: &str,
) -> String {
    let raw = format!("{CWD}/{name}");
    let mut input = input;
    input["path"] = json!(raw);
    view.update(cx, |v, cx| {
        let ev = |e: serde_json::Value| synaps_client::protocol::decode_event(&json!({"ev": "stream", "event": e})).unwrap();
        let of = &mut v.model.open_files;
        let call = json!({"kind": "llm", "llm": "tool_use", "tool_name": tool, "tool_id": id, "input": input});
        of.event(SID, &ev(call), "2026-12-12T14:30:00Z", None);
        of.event(SID, &ev(json!({"kind": "llm", "llm": "tool_result", "tool_id": id, "result": result})), "2026-12-12T14:30:01Z", None);
        cx.notify();
    });
    raw
}

/// The session's history gains a read of `name` (`input` beside its path)
/// and its result `content`: the path.
pub(super) fn read(
    cx: &mut TestAppContext,
    w: AnyWindowHandle,
    view: &Entity<AppView>,
    name: &str,
    id: &str,
    input: serde_json::Value,
    content: &str,
) -> String {
    let raw = format!("{CWD}/{name}");
    let mut input = input;
    input["path"] = json!(raw);
    land(
        cx,
        w,
        view,
        vec![
            json!({"role": "assistant", "content": [{"type": "tool_use", "id": id, "name": "read", "input": input}]}),
            json!({"role": "user", "content": [{"type": "tool_result", "tool_use_id": id, "content": content}]}),
        ],
    );
    play(cx, w, view);
    raw
}

/// The session writes `text` to `name`: its path.
pub(super) fn wrote(cx: &mut TestAppContext, view: &Entity<AppView>, name: &str, id: &str, text: &str) -> String {
    call(cx, view, "write", name, id, json!({"content": text}), "ok")
}

/// `raw` opened (a left click's tab, or `own`), drawn: its tab's id.
pub(super) fn show(cx: &mut TestAppContext, w: AnyWindowHandle, view: &Entity<AppView>, raw: &str, own: bool) -> u64 {
    let tab = view.update(cx, |v, cx| {
        assert!(v.open_file(SID, raw, own, None, cx), "the session's files are here");
        v.model.tabs.visible().map(|t| t.id).expect("the file tab")
    });
    settle(cx, w, 8);
    tab
}

/// Until no file tab's job (a plan, a parse, highlighting) is queued or
/// running.
pub(super) fn done(cx: &mut TestAppContext, w: AnyWindowHandle, view: &Entity<AppView>) {
    for _ in 0..40 {
        cx.run_until_parked();
        settle(cx, w, 8);
        let busy = view.read_with(cx, |v, _| {
            let work = &v.model.open_files.wire.work;
            work.queued() + usize::from(v.files_busy())
        });
        if busy == 0 {
            return;
        }
    }
    panic!("file jobs still under way");
}

/// What the tab on screen says: its mode drawn, its caption, its lines.
pub(super) fn words(cx: &mut TestAppContext, view: &Entity<AppView>) -> (FileMode, String, Vec<String>) {
    view.update(cx, |v, _| {
        let t = v.model.tabs.visible().cloned().expect("a tab");
        let w = v.file_words(t.id, t.file.as_ref().expect("a file tab"));
        (w.shows, w.says, w.lines)
    })
}

/// Tab `tab`'s rendered view: its source and what it renders.
pub(super) fn rendered(cx: &mut TestAppContext, view: &Entity<AppView>, tab: u64) -> Option<(String, String)> {
    view.read_with(cx, |v, cx| {
        let t = v.md_view(tab)?;
        let r = t.read(cx).rendered_text();
        Some((r.source().to_string(), r.as_str().to_string()))
    })
}

pub(super) fn click(cx: &mut TestAppContext, w: AnyWindowHandle, sel: &str) {
    let at = bounds(cx, w, sel.into()).unwrap_or_else(|| panic!("{sel} drawn")).center();
    let mut vcx = VisualTestContext::from_window(w, cx);
    vcx.simulate_click(at, Modifiers::default());
    cx.run_until_parked();
    settle(cx, w, 8);
}

pub(super) fn mode(cx: &mut TestAppContext, view: &Entity<AppView>, tab: u64) -> FileMode {
    view.read_with(cx, |v, _| v.model.tabs.iter().find(|t| t.id == tab).and_then(|t| t.file.as_ref()).map(|f| f.mode)).expect("its tab")
}

pub(super) const GUIDE: &str = "# Guide\n\nSome **bold** text and a [link](https://example.com).\n\n- one\n- two\n";

/// A complete Markdown file opens Rendered: its view, drawn, renders it
/// (no `#`, no `**`), and no Source rows are drawn. Source shows its
/// lines and lets the view go; Rendered makes it again.
#[gpui_kit::test]
fn a_complete_markdown_file_opens_rendered_and_switches_to_source(cx: &mut TestAppContext) {
    let (w, view, _e) = demo(cx);
    let raw = wrote(cx, &view, "docs/guide.md", "g1", GUIDE);
    let tab = show(cx, w, &view, &raw, false);
    assert_eq!(mode(cx, &view, tab), FileMode::Rendered, "a Markdown file opens Rendered");
    done(cx, w, &view);
    let (source, text) = rendered(cx, &view, tab).expect("its view");
    assert_eq!(source, GUIDE);
    assert!(text.contains("Guide") && text.contains("bold") && !text.contains("# ") && !text.contains("**"), "{text:?}");
    assert!(has(cx, w, format!("file-md {tab}")), "its view drawn");
    assert!(!has(cx, w, "file-line 1".into()), "no Source rows");
    assert!(has(cx, w, "file-mode on Rendered".into()) && !has(cx, w, "file-mode on Source".into()), "the caption says Rendered");
    let (shows, says, lines) = words(cx, &view);
    assert_eq!(shows, FileMode::Rendered);
    assert!(says.starts_with("write payload · reported successful") && !says.contains(" lines"), "{says}");
    assert!(lines.is_empty(), "{lines:?}");
    assert_eq!(view.read_with(cx, |v, _| v.file_views.md.started), 1, "one job");
    click(cx, w, "file-mode Source");
    assert_eq!(mode(cx, &view, tab), FileMode::Source);
    assert!(has(cx, w, "file-text 1".into()) && !has(cx, w, format!("file-md {tab}")), "its lines");
    assert!(has(cx, w, "file-mode on Source".into()) && !has(cx, w, "file-mode on Rendered".into()), "the caption says Source");
    assert!(rendered(cx, &view, tab).is_none(), "its view let go");
    assert!(words(cx, &view).1.ends_with(" · 6 lines"));
    click(cx, w, "file-mode Rendered");
    done(cx, w, &view);
    assert_eq!(rendered(cx, &view, tab).map(|r| r.0), Some(GUIDE.to_string()), "made again");
    assert_eq!(view.read_with(cx, |v, _| v.file_views.md.started), 2, "its second job");
    assert!(has(cx, w, format!("file-md {tab}")));
    // Not Markdown: no Rendered.
    let rs = wrote(cx, &view, "src/a.rs", "r1", "fn a() {}\n");
    show(cx, w, &view, &rs, false);
    assert!(!has(cx, w, "file-mode Rendered".into()) && has(cx, w, "file-mode Source".into()));
}

/// A partial read of a Markdown file shows its Source and says why (its
/// spans are never joined into a whole document); no job runs for it. A
/// complete read renders its lines, their numbers not in it.
#[gpui_kit::test]
fn a_partial_read_shows_its_source_and_a_complete_one_renders(cx: &mut TestAppContext) {
    let (w, view, _e) = demo(cx);
    let part =
        read(cx, w, &view, "docs/part.md", "toolu_p1", json!({"offset": 2, "limit": 2}), "3\t# Three\n4\tfour\n\n... (6 more lines)");
    let tab = show(cx, w, &view, &part, false);
    done(cx, w, &view);
    let (shows, _, lines) = words(cx, &view);
    assert_eq!((mode(cx, &view, tab), shows), (FileMode::Rendered, FileMode::Source), "chosen Rendered, shown as Source");
    assert!(lines.contains(&NotRendered::Partial.words()), "{lines:?}");
    assert!(has(cx, w, "file-mode on Source".into()) && !has(cx, w, "file-mode on Rendered".into()), "the caption says what it draws");
    assert!(has(cx, w, "file-text 3".into()) && rendered(cx, &view, tab).is_none());
    assert_eq!(view.read_with(cx, |v, _| v.file_views.md.started), 0, "no job for it");
    let whole = read(cx, w, &view, "docs/whole.md", "toolu_p2", json!({}), "1\t# Title\n2\t\n3\tbody *x*\n");
    let tab = show(cx, w, &view, &whole, false);
    done(cx, w, &view);
    assert_eq!(rendered(cx, &view, tab).map(|r| r.0).as_deref(), Some("# Title\n\nbody *x*\n"), "its lines, as a document");
    assert_eq!(words(cx, &view).0, FileMode::Rendered);
}

/// A Markdown file its plan refuses (over a cap) shows its Source and
/// says so, and isn't planned again.
#[gpui_kit::test]
fn a_file_its_plan_refuses_shows_its_source_and_says_why(cx: &mut TestAppContext) {
    let (w, view, _e) = demo(cx);
    let raw = wrote(cx, &view, "docs/deep.md", "d1", &format!("{} x\n", ">".repeat(300)));
    let tab = show(cx, w, &view, &raw, false);
    done(cx, w, &view);
    let (shows, _, lines) = words(cx, &view);
    assert_eq!(shows, FileMode::Source);
    assert!(lines.iter().any(|l| l == "too complex to render safely; showing the source"), "{lines:?}");
    assert!(has(cx, w, "file-text 1".into()) && rendered(cx, &view, tab).is_none());
    let started = view.read_with(cx, |v, _| v.file_views.md.started);
    settle(cx, w, 8);
    assert_eq!(view.read_with(cx, |v, _| v.file_views.md.started), started, "planned once");
}

/// Never parsed on the UI thread: its plan is a job off it, and its view
/// (even a short file's, which the kit would parse in the frame if handed
/// it whole) has parsed nothing in the frame that hands it its source.
#[gpui_kit::test]
fn a_files_markdown_is_parsed_off_the_ui_thread(cx: &mut TestAppContext) {
    let (w, view, _e) = demo(cx);
    let text = "# Short\n\nA *short* file.\n";
    let raw = wrote(cx, &view, "docs/short.md", "s1", text);
    crate::wakes::start();
    let tab = show(cx, w, &view, &raw, false);
    done(cx, w, &view);
    let notes = crate::wakes::take();
    assert!(notes.iter().any(|n| n.starts_with(&format!("markdown file plan {tab} off the frame"))), "{notes:?}");
    let handed = format!("markdown file view {tab} handed {} bytes, parsed 0 in the frame", text.len());
    assert!(notes.contains(&handed), "{notes:?}");
    assert_eq!(rendered(cx, &view, tab).map(|r| r.0), Some(text.to_string()), "parsed on the executor");
}

/// D10: the mode chosen for a Markdown file is the next one's; other
/// files open as Source whatever was chosen.
#[gpui_kit::test]
fn the_mode_chosen_for_a_markdown_file_is_the_next_ones(cx: &mut TestAppContext) {
    let (w, view, _e) = demo(cx);
    let a = wrote(cx, &view, "docs/a.md", "a1", "# A\n");
    let b = wrote(cx, &view, "docs/b.md", "b1", "# B\n");
    let c = wrote(cx, &view, "docs/c.md", "c1", "# C\n");
    let rs = wrote(cx, &view, "src/x.rs", "x1", "fn x() {}\n");
    let ta = show(cx, w, &view, &a, false);
    assert_eq!(mode(cx, &view, ta), FileMode::Rendered);
    click(cx, w, "file-mode Source");
    let tb = show(cx, w, &view, &b, true);
    assert_eq!(mode(cx, &view, tb), FileMode::Source, "Source, as chosen");
    click(cx, w, "file-mode Rendered");
    let tc = show(cx, w, &view, &c, true);
    assert_eq!(mode(cx, &view, tc), FileMode::Rendered, "Rendered, as chosen");
    let tx = show(cx, w, &view, &rs, true);
    assert_eq!(mode(cx, &view, tx), FileMode::Source);
    // Raw, or another file's mode, is not a Markdown file's choice.
    click(cx, w, "file-mode Source");
    let d = wrote(cx, &view, "docs/d.md", "d1", "# D\n");
    let td = show(cx, w, &view, &d, true);
    assert_eq!(mode(cx, &view, td), FileMode::Rendered, "a .rs file's Source is not chosen for Markdown");
    click(cx, w, "file-mode Raw");
    assert_eq!(mode(cx, &view, td), FileMode::Raw);
    let e = wrote(cx, &view, "docs/e.md", "e1", "# E\n");
    let te = show(cx, w, &view, &e, true);
    assert_eq!(mode(cx, &view, te), FileMode::Rendered, "Raw is not chosen for Markdown");
    done(cx, w, &view);
}

/// No room for its view (the view-state budget) or for its job (the work
/// budget): its Source, saying so; nothing held for it. A view whose text
/// alone is over the view state is never planned; one whose plan finds no
/// room is refused when it lands.
#[gpui_kit::test]
fn no_room_for_its_view_or_its_job_shows_the_source_and_says_so(cx: &mut TestAppContext) {
    let cases = [
        // The view state under its text alone: no plan made.
        ("over", filemd::view_bytes(GUIDE.len(), 0) - 1, 64 << 20, false),
        // Its text alone, exactly: planned, its tree refused on landing.
        ("at", filemd::view_bytes(GUIDE.len(), 0), 64 << 20, true),
        // Room for its text, not for its tree: planned, refused on landing.
        ("short", filemd::view_bytes(GUIDE.len(), 0) + (4 << 10), 64 << 20, true),
    ];
    for (case, views, work, planned) in cases {
        let (w, view, _e) = demo(cx);
        view.update(cx, |v, _| {
            v.model.open_files.views = crate::viewcache::ViewCache::with_cap(views);
            v.model.open_files.wire.work = crate::work::Work::with_cap(work);
        });
        let raw = wrote(cx, &view, "docs/tight.md", "t1", GUIDE);
        crate::wakes::start();
        let tab = show(cx, w, &view, &raw, false);
        done(cx, w, &view);
        let notes = crate::wakes::take();
        let made = notes.iter().any(|n| n.starts_with(&format!("markdown file plan {tab} made in")));
        assert_eq!(made, planned, "{case}: {notes:?}");
        let (shows, _, lines) = words(cx, &view);
        assert_eq!(shows, FileMode::Source, "{case}");
        assert!(lines.contains(&NotRendered::NoRoom.words()), "{case}: {lines:?}");
        assert!(rendered(cx, &view, tab).is_none() && has(cx, w, "file-text 1".into()), "{case}");
        assert_eq!(view.read_with(cx, |v, _| v.model.open_files.wire.work.held()), 0, "{case}");
    }
    // No room for one version is not the next one's: with room, the file
    // written again renders.
    let (w, view, _e) = demo(cx);
    view.update(cx, |v, _| v.model.open_files.views = crate::viewcache::ViewCache::with_cap(filemd::view_bytes(GUIDE.len(), 0)));
    let raw = wrote(cx, &view, "docs/tight.md", "t1", GUIDE);
    let tab = show(cx, w, &view, &raw, false);
    done(cx, w, &view);
    assert_eq!(view.read_with(cx, |v, _| v.md_state(tab)), Some("no room"));
    view.update(cx, |v, _| v.model.open_files.views = crate::viewcache::ViewCache::default());
    wrote(cx, &view, "docs/tight.md", "t3", "# Tight, again\n");
    settle(cx, w, 8);
    done(cx, w, &view);
    assert_eq!(rendered(cx, &view, tab).map(|r| r.0).as_deref(), Some("# Tight, again\n"), "its next version rendered");
    // The work budget's turn: none for its job.
    let (w2, view2, _e2) = demo(cx);
    view2.update(cx, |v, _| v.model.open_files.wire.work = crate::work::Work::with_cap(1 << 10));
    let raw = wrote(cx, &view2, "docs/tight.md", "t2", GUIDE);
    show(cx, w2, &view2, &raw, false);
    done(cx, w2, &view2);
    assert!(words(cx, &view2).2.contains(&NotRendered::NoRoom.words()));
    assert_eq!(view2.read_with(cx, |v, _| v.file_views.md.started), 0, "never started");
}

/// The session writes the file again: the tab shows its new version, its
/// view made again with the new text (the old one let go).
#[gpui_kit::test]
fn a_new_version_is_rendered_in_its_place(cx: &mut TestAppContext) {
    let (w, view, _e) = demo(cx);
    let raw = wrote(cx, &view, "docs/again.md", "v1", GUIDE);
    let tab = show(cx, w, &view, &raw, false);
    done(cx, w, &view);
    let old = view.read_with(cx, |v, _| v.md_view(tab).map(|t| t.entity_id())).expect("its view");
    let next = "# Guide, again\n\nNew *words*.\n";
    wrote(cx, &view, "docs/again.md", "v2", next);
    settle(cx, w, 8);
    done(cx, w, &view);
    assert_eq!(rendered(cx, &view, tab).map(|r| r.0).as_deref(), Some(next), "its new version");
    assert_ne!(view.read_with(cx, |v, _| v.md_view(tab).map(|t| t.entity_id())), Some(old), "made again");
    assert_eq!(words(cx, &view).0, FileMode::Rendered);
    assert_eq!(view.read_with(cx, |v, _| v.model.open_files.wire.work.held()), 0);
    // Two more, the first's job under way when the second lands: the last
    // one's text, the first's job landing on nothing.
    let (b, c) = ("# B\n\nb\n", "# C\n\nc *c*\n");
    wrote(cx, &view, "docs/again.md", "v3", b);
    let _ = cx.update_window(w, |_, window, cx| window.simulate_next_frame(cx));
    assert!(view.read_with(cx, |v, _| v.file_views.md.busy()), "b's job under way");
    wrote(cx, &view, "docs/again.md", "v4", c);
    settle(cx, w, 8);
    done(cx, w, &view);
    assert_eq!(rendered(cx, &view, tab).map(|r| r.0).as_deref(), Some(c), "the last version's");
    assert_eq!(view.read_with(cx, |v, _| (v.model.open_files.wire.work.held(), v.files_busy())), (0, false));
}

/// A tab switched to Source, or closed, while its plan is made: the plan
/// lands on nothing (no view made), its scratch and its text given back.
#[gpui_kit::test]
fn a_late_plan_lands_on_nothing(cx: &mut TestAppContext) {
    let (w, view, _e) = demo(cx);
    let raw = wrote(cx, &view, "docs/late.md", "l1", GUIDE);
    let tab = view.update(cx, |v, cx| {
        assert!(v.open_file(SID, &raw, false, None, cx));
        v.model.tabs.visible().map(|t| t.id).expect("the tab")
    });
    // Its frame started the job; then Source, before it lands.
    assert_eq!(view.read_with(cx, |v, _| v.md_state(tab)), Some("planning"), "its assessment under way");
    crate::wakes::start();
    view.update(cx, |v, cx| {
        v.file_mode(tab, FileMode::Source);
        cx.notify();
    });
    done(cx, w, &view);
    assert!(rendered(cx, &view, tab).is_none(), "no view made");
    let notes = crate::wakes::take();
    assert!(!notes.iter().any(|n| n.starts_with(&format!("markdown file plan {tab} made"))), "its assessment landed on nothing: {notes:?}");
    let (work, busy) = view.read_with(cx, |v, _| (v.model.open_files.wire.work.held(), v.files_busy()));
    assert_eq!((work, busy), (0, false));
    // Closed while its plan is made: the same.
    view.update(cx, |v, cx| {
        v.file_mode(tab, FileMode::Rendered);
        cx.notify();
    });
    assert!(view.read_with(cx, |v, _| v.file_views.md.busy()));
    view.update(cx, |v, cx| {
        let ix = v.model.tabs.iter().position(|t| t.id == tab).expect("its tab");
        v.model.tabs.close(ix);
        cx.notify();
    });
    done(cx, w, &view);
    let (work, busy) = view.read_with(cx, |v, _| (v.model.open_files.wire.work.held(), v.files_busy()));
    assert_eq!((work, busy), (0, false));
    assert!(rendered(cx, &view, tab).is_none());
}

/// A frame, the window's jobs not run (no parking).
pub(super) fn frame(cx: &mut TestAppContext, w: AnyWindowHandle, view: &Entity<AppView>) {
    view.update(cx, |_, cx| cx.notify());
    let _ = cx.update_window(w, |_, window, cx| window.simulate_next_frame(cx));
}

/// Tab `raw` opened (a test draws a window as its update ends), its jobs
/// run one task at a time, until its view is in `state`.
pub(super) fn until(cx: &mut TestAppContext, view: &Entity<AppView>, raw: &str, state: &str) -> u64 {
    let tab = view.update(cx, |v, cx| {
        assert!(v.open_file(SID, raw, false, None, cx));
        v.model.tabs.visible().map(|t| t.id).expect("the tab")
    });
    for _ in 0..400 {
        if view.read_with(cx, |v, _| v.md_state(tab)) == Some(state) {
            return tab;
        }
        if !cx.executor().tick() {
            break;
        }
    }
    panic!("{raw} never {state}: {:?}", view.read_with(cx, |v, _| v.md_state(tab)));
}

/// A view's parse holds the job's turn until it lands: the frames after
/// the one that hands it its source find it parsing, the turn and its
/// scratch held; then ready, both given back. A source the allowlist
/// empties (an unpaired `<details>`) is ready at once.
#[gpui_kit::test]
fn a_views_parse_holds_its_turn_until_it_lands(cx: &mut TestAppContext) {
    let (w, view, _e) = demo(cx);
    let raw = wrote(cx, &view, "docs/turn.md", "u1", GUIDE);
    let tab = until(cx, &view, &raw, "parsing");
    for _ in 0..2 {
        frame(cx, w, &view);
        let (state, busy, held) = view.read_with(cx, |v, _| (v.md_state(tab), v.files_busy(), v.model.open_files.wire.work.held()));
        assert_eq!((state, busy), (Some("parsing"), true), "its turn held while it parses");
        assert!(held > 0, "its scratch held");
    }
    done(cx, w, &view);
    let (state, busy, held) = view.read_with(cx, |v, _| (v.md_state(tab), v.files_busy(), v.model.open_files.wire.work.held()));
    assert_eq!((state, busy, held), (Some("ready"), false, 0));
    assert_eq!(rendered(cx, &view, tab).map(|r| r.0).as_deref(), Some(GUIDE));
    // Nothing to parse: ready as it is made.
    let raw = wrote(cx, &view, "docs/fold.md", "u2", "<details>");
    let tab = show(cx, w, &view, &raw, true);
    done(cx, w, &view);
    assert_eq!(view.read_with(cx, |v, _| (v.md_state(tab), v.files_busy())), (Some("ready"), false));
    assert_eq!(rendered(cx, &view, tab).map(|r| r.0).as_deref(), Some(""), "the allowlist's rewrite, empty");
}

/// Its plan lands for a tab no longer on screen (its view would be made in
/// the frame that draws it): the plan let go, the turn given back (the
/// next job runs); shown again, it's planned again and rendered.
#[gpui_kit::test]
fn a_planned_view_off_screen_gives_its_turn_back(cx: &mut TestAppContext) {
    let (w, view, _e) = demo(cx);
    let raw = wrote(cx, &view, "docs/away.md", "a1", GUIDE);
    let rs = wrote(cx, &view, "src/away.rs", "a2", "fn away() {}\n");
    let tab = until(cx, &view, &raw, "planning");
    // Frames meanwhile wait for it (no job again).
    for _ in 0..2 {
        frame(cx, w, &view);
        assert_eq!(view.read_with(cx, |v, _| (v.md_state(tab), v.file_views.md.started)), (Some("planning"), 1));
    }
    // Off screen before its plan lands.
    let other = view.update(cx, |v, cx| {
        assert!(v.open_file(SID, &rs, true, None, cx));
        v.model.tabs.visible().map(|t| t.id).expect("its tab")
    });
    assert_ne!(other, tab);
    done(cx, w, &view);
    let (state, busy, held) = view.read_with(cx, |v, _| (v.md_state(tab), v.files_busy(), v.model.open_files.wire.work.held()));
    assert_eq!((state, busy, held), (None, false, 0), "let go, its turn given back");
    let views = view.read_with(cx, |v, _| (v.model.open_files.views.pinned(), v.model.open_files.views.balanced()));
    assert_eq!(views, (0, true), "its view state's charge given back");
    view.update(cx, |v, cx| {
        let ix = v.model.tabs.iter().position(|t| t.id == tab).expect("its tab");
        v.model.tabs.focus(ix);
        cx.notify();
    });
    done(cx, w, &view);
    assert_eq!(rendered(cx, &view, tab).map(|r| r.0).as_deref(), Some(GUIDE), "made again");
}

/// Rendered, then nothing: frames come (the demo's own motion asks for
/// them), and no job runs again, its view the same.
#[gpui_kit::test]
fn a_rendered_file_is_still_at_rest(cx: &mut TestAppContext) {
    let (w, view, _e) = demo(cx);
    let raw = wrote(cx, &view, "docs/rest.md", "r1", GUIDE);
    let tab = show(cx, w, &view, &raw, false);
    done(cx, w, &view);
    let started = view.read_with(cx, |v, _| (v.file_views.md.started, v.file_views.started));
    let made = view.read_with(cx, |v, _| v.md_view(tab).map(|t| t.entity_id())).expect("its view");
    settle(cx, w, 8);
    view.update(cx, |_, cx| cx.notify());
    cx.run_until_parked();
    settle(cx, w, 8);
    assert_eq!(view.read_with(cx, |v, _| (v.file_views.md.started, v.file_views.started)), started, "nothing runs again");
    assert_eq!(view.read_with(cx, |v, _| v.md_view(tab).map(|t| t.entity_id())), Some(made), "its view the same");
    assert_eq!(view.read_with(cx, |v, _| v.model.open_files.wire.work.held()), 0);
}

/// A rendered view's state is never above its estimate
/// ([`filemd::view_bytes`], charged to the view state): measured on the
/// heap, made as a tab's is (empty, then handed its source) and parsed
/// (the kit's executor runs on this thread in a test), for each shape of
/// file and size. Its layout's shaped lines are the window's.
#[gpui_kit::test]
fn a_rendered_views_state_is_never_above_its_estimate(cx: &mut TestAppContext) {
    crate::heap::mine();
    let (_w, view, _e) = demo(cx);
    let (mut worst, mut over, mut views) = (0f64, Vec::new(), 0);
    for len in [1, 4 << 10, 16 << 10, 64 << 10, 256 << 10] {
        for (name, text) in crate::filemd::tests::shapes(len) {
            // At the largest, the shapes of few nodes (what each byte holds).
            if len > 64 << 10 && !matches!(name, "fence" | "line" | "letters" | "long words" | "lines" | "prose") {
                continue;
            }
            let filemd::Assessed::Plan { job, .. } = (filemd::Assess { text: text.clone().into(), lines: None, safe: false }).run() else {
                continue;
            };
            let filemd::Made::Render { source, nodes } = job.run() else { continue };
            let before = crate::heap::here();
            let v = view.update(cx, |_, cx| {
                let v = cx.new(|cx| gpui_kit::base::TextViewState::markdown("", cx));
                v.update(cx, |s, cx| s.push_str(&source, cx));
                v
            });
            cx.run_until_parked();
            assert_eq!(v.read_with(cx, |s, _| s.rendered_text().source().len()), source.len(), "{name}: parsed");
            let held = (crate::heap::here() - before).max(0) as usize;
            let est = filemd::view_bytes(source.len(), nodes);
            views += 1;
            eprintln!("VIEW {name} {} B, {nodes} nodes: held {held} B, estimated {est} B", source.len());
            worst = worst.max(held as f64 / est as f64);
            over.extend(
                (held > est).then(|| format!("{name} at {len}: {held} B held, {est} B estimated ({} B, {nodes} nodes)", source.len())),
            );
            drop(v);
            view.update(cx, |_, cx| cx.notify());
            cx.run_until_parked();
        }
    }
    eprintln!("VIEW worst {:.0}% of its estimate", worst * 100.);
    assert!(over.is_empty(), "{over:#?}");
    assert!(views >= 20, "measured on {views} views");
    assert!(worst > 0.5, "an estimate twice what is held: {worst}");
}

// ── Shady round 1 (R179-01, R179-02, the two mutants) ───────────────────

/// The session writes `text` to `name` and nothing draws (a display frame
/// comes later): its path.
fn heard(cx: &mut TestAppContext, view: &Entity<AppView>, name: &str, id: &str, text: &str) -> String {
    let raw = format!("{CWD}/{name}");
    view.update(cx, |v, _| {
        let ev = |e: serde_json::Value| synaps_client::protocol::decode_event(&json!({"ev": "stream", "event": e})).unwrap();
        let of = &mut v.model.open_files;
        let call = json!({"kind": "llm", "llm": "tool_use", "tool_name": "write", "tool_id": id, "input": {"path": raw, "content": text}});
        of.event(SID, &ev(call), "2026-12-12T14:30:00Z", None);
        of.event(SID, &ev(json!({"kind": "llm", "llm": "tool_result", "tool_id": id, "result": "ok"})), "2026-12-12T14:30:01Z", None);
    });
    raw
}

/// R179-01: a view let go while the kit may be parsing it (switched to
/// Source) keeps the job's turn and its scratch, and the view that owns
/// the parse, until that parse lands: no other job starts meanwhile, in
/// any number of frames. Then both are given back, the view goes, and the
/// next job (its Source's highlighting) runs.
#[gpui_kit::test]
fn a_parse_let_go_holds_its_turn_until_it_lands(cx: &mut TestAppContext) {
    let (w, view, _e) = demo(cx);
    let raw = wrote(cx, &view, "docs/drain.md", "d1", GUIDE);
    let tab = until(cx, &view, &raw, "parsing");
    let owner = view.read_with(cx, |v, _| v.md_view(tab)).expect("its view").downgrade();
    let (held, started, state) =
        view.read_with(cx, |v, _| (v.model.open_files.wire.work.held(), v.file_views.started, v.model.open_files.views.held()));
    assert!(held > 0);
    crate::wakes::start();
    view.update(cx, |v, cx| {
        v.file_mode(tab, FileMode::Source);
        cx.notify();
    });
    for _ in 0..3 {
        // The view saying it changed before its parse lands is not its
        // parse landing.
        owner.upgrade().expect("kept").update(cx, |_, cx| cx.notify());
        frame(cx, w, &view);
        let (busy, now, s) = view.read_with(cx, |v, _| (v.files_busy(), v.model.open_files.wire.work.held(), v.file_views.started));
        assert!(busy && now >= held, "its turn and its scratch held while its parse may run: {busy} {now} of {held}");
        assert_eq!(s, started, "no other job started meanwhile");
        assert!(owner.upgrade().is_some(), "the view that owns its parse kept");
        assert!(view.read_with(cx, |v, _| v.model.open_files.views.held()) >= state, "and its view's state charged");
    }
    done(cx, w, &view);
    let notes = crate::wakes::take();
    let len = GUIDE.len();
    assert!(notes.iter().any(|n| n == &format!("markdown file view {tab} let go, its parse of {len} bytes landed")), "{notes:?}");
    let (busy, now, s) = view.read_with(cx, |v, _| (v.files_busy(), v.model.open_files.wire.work.held(), v.file_views.started));
    assert_eq!((busy, now), (false, 0), "given back once it landed");
    assert!(s > started, "then its Source's highlighting ran");
    assert!(owner.upgrade().is_none(), "the view gone");
    // Closed while it parses: the same.
    view.update(cx, |v, cx| {
        v.file_mode(tab, FileMode::Rendered);
        cx.notify();
    });
    for _ in 0..400 {
        if view.read_with(cx, |v, _| v.md_state(tab)) == Some("parsing") || !cx.executor().tick() {
            break;
        }
    }
    assert_eq!(view.read_with(cx, |v, _| v.md_state(tab)), Some("parsing"));
    view.update(cx, |v, cx| {
        let ix = v.model.tabs.iter().position(|t| t.id == tab).expect("its tab");
        v.model.tabs.close(ix);
        cx.notify();
    });
    frame(cx, w, &view);
    assert!(view.read_with(cx, |v, _| v.files_busy() && v.model.open_files.wire.work.held() > 0), "closed: held until it lands");
    done(cx, w, &view);
    assert_eq!(view.read_with(cx, |v, _| (v.files_busy(), v.model.open_files.wire.work.held())), (false, 0));
}

/// R179-02: a new version heard while the last one's view parses, and one
/// frame drawn: the new one is rendered with no frame asked for again (its
/// parse landing gives the turn back and draws), the queue drained.
#[gpui_kit::test]
fn a_new_version_while_one_parses_renders_with_no_frame_asked(cx: &mut TestAppContext) {
    let (_w, view, _e) = demo(cx);
    let raw = wrote(cx, &view, "docs/next.md", "n1", GUIDE);
    let tab = until(cx, &view, &raw, "parsing");
    let next = "# Next\n\nThe *new* one.\n";
    // Its update ends with the window drawn once.
    wrote(cx, &view, "docs/next.md", "n2", next);
    cx.run_until_parked();
    assert_eq!(rendered(cx, &view, tab).map(|r| r.0).as_deref(), Some(next), "{:?}", view.read_with(cx, |v, _| v.md_state(tab)));
    let (busy, held, queued) =
        view.read_with(cx, |v, _| (v.files_busy(), v.model.open_files.wire.work.held(), v.model.open_files.wire.work.queued()));
    assert_eq!((busy, held, queued), (false, 0, 0));
}

/// R179-02 and `md_body`'s Planned guard: a version heard after the last
/// one's plan was made and before it lands, no frame between (a display
/// frame comes after both): the frame its landing draws makes no view of
/// the old plan for the new version, gives the turn back and renders the
/// new one, with no frame asked for again.
#[gpui_kit::test]
fn a_new_version_before_its_planned_view_is_made_is_rendered(cx: &mut TestAppContext) {
    let (_w, view, _e) = demo(cx);
    let raw = wrote(cx, &view, "docs/plan.md", "p1", GUIDE);
    let tab = until(cx, &view, &raw, "planning");
    let next = "# Planned\n\nAgain, *anew*.\n";
    heard(cx, &view, "docs/plan.md", "p2", next);
    crate::wakes::start();
    cx.run_until_parked();
    let notes = crate::wakes::take();
    assert!(
        !notes.iter().any(|n| n.starts_with(&format!("markdown file view {tab} handed {} bytes", GUIDE.len()))),
        "no view of the old plan: {notes:?}"
    );
    assert_eq!(rendered(cx, &view, tab).map(|r| r.0).as_deref(), Some(next), "{:?}", view.read_with(cx, |v, _| v.md_state(tab)));
    let (busy, held) = view.read_with(cx, |v, _| (v.files_busy(), v.model.open_files.wire.work.held()));
    assert_eq!((busy, held), (false, 0));
    let views = view.read_with(cx, |v, _| (v.model.open_files.views.pinned(), v.model.open_files.views.balanced()));
    assert_eq!(views, (0, true), "the old plan's charge given back, the new one's on its entry");
}

/// `md_frame`: a view evicted off screen (its source kept, its tab open)
/// is let go, not said to have no room: shown again, it's made again.
#[gpui_kit::test]
fn an_evicted_view_off_screen_is_made_again_when_shown(cx: &mut TestAppContext) {
    let (w, view, _e) = demo(cx);
    let raw = wrote(cx, &view, "docs/evict.md", "e1", GUIDE);
    let rs = wrote(cx, &view, "src/evict.rs", "e2", "fn evict() {}\n");
    let tab = show(cx, w, &view, &raw, false);
    done(cx, w, &view);
    assert_eq!(view.read_with(cx, |v, _| v.md_state(tab)), Some("ready"));
    show(cx, w, &view, &rs, true);
    done(cx, w, &view);
    // Its view evicted (as room is made, least recently used first).
    view.update(cx, |v, cx| {
        v.model.open_files.views.retain(|_| false);
        cx.notify();
    });
    frame(cx, w, &view);
    assert_eq!(view.read_with(cx, |v, _| v.md_state(tab)), None, "let go, not no room");
    view.update(cx, |v, cx| {
        let ix = v.model.tabs.iter().position(|t| t.id == tab).expect("its tab");
        v.model.tabs.focus(ix);
        cx.notify();
    });
    done(cx, w, &view);
    assert_eq!(words(cx, &view).0, FileMode::Rendered);
    assert_eq!(rendered(cx, &view, tab).map(|r| r.0).as_deref(), Some(GUIDE), "made again");
}

/// R179-R2-01: a view parsing keeps its view state's charge, apart from
/// its entry, whatever happens to that entry before its tab's state is let
/// go: its tab closed, the last on its source (the entry goes) or one of
/// two (its tab's charge goes with it), or the entry evicted for another
/// view. Held until the parse lands (the view and its job's turn too); the
/// ledger has it, so no other view is admitted to its room; then released,
/// once.
/// R195-01: the window closed, the app alive, while a file's view parses
/// for its tab or let go (`filemd`'s Draining). Releasing the view is no
/// acknowledgement (the kit parses in one poll that it can't stop), so the
/// view and its job's reservation outlive the window, read through the
/// budget's own handle, until its parse lands: one task at a time, never
/// given back before an observer of the test's own sees it land; then both
/// go.
#[gpui_kit::test]
fn a_parse_outlives_its_window_until_it_lands(cx: &mut TestAppContext) {
    use std::cell::Cell;
    use std::rc::Rc;
    for drain in [false, true] {
        let case = if drain { "let go" } else { "parsing" };
        let (w, view, _e) = demo(cx);
        let raw = wrote(cx, &view, "docs/gone.md", "g1", GUIDE);
        let tab = until(cx, &view, &raw, "parsing");
        let owner = view.read_with(cx, |v, _| v.md_view(tab)).expect("its view");
        if drain {
            view.update(cx, |v, cx| {
                v.file_mode(tab, FileMode::Source);
                cx.notify();
            });
            frame(cx, w, &view);
            assert_eq!(view.read_with(cx, |v, _| v.md_phase(tab)), Some("drain"), "{case}");
        }
        let parsed = Rc::new(Cell::new(owner.read_with(cx, |s, _| s.rendered_text().source().len())));
        assert_eq!(parsed.get(), 0, "{case}: its parse not landed");
        let seen = parsed.clone();
        cx.update(|cx| cx.observe(&owner, move |o, cx| seen.set(seen.get().max(o.read(cx).rendered_text().source().len()))).detach());
        // The test holds no strong handle on it from here.
        let weak = owner.downgrade();
        drop(owner);
        let owner = weak;
        let budget = view.read_with(cx, |v, _| v.model.open_files.wire.work.witness());
        let held = budget.held();
        assert!(held > 0, "{case}");
        let app = view.downgrade();
        drop(view);
        cx.update_window(w, |_, window, _| window.remove_window()).expect("the window");
        cx.update(|_| {});
        assert!(app.upgrade().is_none(), "{case}: the window's view released");
        assert_eq!(parsed.get(), 0, "{case}: its parse not landed yet");
        assert_eq!(budget.held(), held, "{case}: its reservation outlives the window");
        assert!(owner.upgrade().is_some(), "{case}: so does the view that owns its parse");
        // The view saying it changed before its parse lands is not its
        // parse landing.
        owner.upgrade().expect("kept").update(cx, |_, cx| cx.notify());
        cx.update(|_| {});
        assert_eq!(budget.held(), held, "{case}: kept past a change that isn't its parse landing");
        let mut ticks = 0;
        while cx.executor().tick() {
            ticks += 1;
            assert!(budget.held() == held || parsed.get() == GUIDE.len(), "{case}: given back before its parse landed ({ticks} tasks)");
        }
        cx.run_until_parked();
        assert_eq!(parsed.get(), GUIDE.len(), "{case}: its parse landed");
        assert_eq!(budget.held(), 0, "{case}: then its reservation given back");
        assert!(owner.upgrade().is_none(), "{case}: and the view gone");
    }
}

/// R195-02: a Markdown tab waiting for its turn while a Source pane's
/// highlighting keeps coming (its file written again as each job runs),
/// whichever pane is drawn first: it starts within one highlighting job,
/// not after the writes stop; the highlighting goes on after it.
#[gpui_kit::test]
fn a_waiting_markdown_tab_starts_while_highlighting_keeps_coming(cx: &mut TestAppContext) {
    use super::fileview_ui_tests::{open_in, panes, roomy};
    const WRITES: usize = 8;
    let body = |n: usize| format!("fn live_{n}() {{ let x = {n}; }}\n").repeat(200);
    for first in [0, 1] {
        let (w, view, _e) = roomy(cx);
        let rs = wrote(cx, &view, "src/live.rs", "r0", &body(0));
        let md = wrote(cx, &view, "docs/still.md", "m0", GUIDE);
        let ids = panes(cx, w, &view, 2);
        open_in(cx, &view, ids[first], &rs, 1);
        for _ in 0..400 {
            if view.read_with(cx, |v, _| v.file_views.running.is_some()) {
                break;
            }
            if !cx.executor().tick() {
                frame(cx, w, &view);
            }
        }
        assert!(view.read_with(cx, |v, _| v.file_views.running.is_some()), "{first}: its highlighting runs");
        let m = open_in(cx, &view, ids[1 - first], &md, 1);
        frame(cx, w, &view);
        assert_eq!(view.read_with(cx, |v, _| v.md_phase(m)), None, "{first}: it waits");
        let from = view.read_with(cx, |v, _| v.file_views.started);
        let (mut writes, mut written_at, mut ahead) = (0, None, None);
        for _ in 0..8000 {
            let (s, hl, phase, state) =
                view.read_with(cx, |v, _| (v.file_views.started, v.file_views.running.is_some(), v.md_phase(m), v.md_state(m)));
            if ahead.is_none() && phase.is_some() {
                ahead = Some(s - from);
            }
            // Each highlighting job in hand: its file written again.
            if hl && written_at != Some(s) && writes < WRITES {
                writes += 1;
                written_at = Some(s);
                wrote(cx, &view, "src/live.rs", &format!("r{writes}"), &body(writes));
                continue;
            }
            if writes == WRITES && state == Some("ready") {
                break;
            }
            if !cx.executor().tick() {
                frame(cx, w, &view);
            }
        }
        let ahead = ahead.expect("it started");
        assert!(ahead <= 1, "{first}: {ahead} highlighting jobs started ahead of it");
        assert_eq!(writes, WRITES, "{first}: the highlighting went on");
        done(cx, w, &view);
        let (state, held) = view.read_with(cx, |v, _| (v.md_state(m), v.model.open_files.wire.work.held()));
        assert_eq!((state, held), (Some("ready"), 0), "{first}");
    }
}

#[gpui_kit::test]
fn a_parsing_views_charge_outlives_closing_the_last_tab_on_its_source(cx: &mut TestAppContext) {
    charge_outlives(cx, "the last tab");
}

#[gpui_kit::test]
fn a_parsing_views_charge_outlives_closing_one_of_two_tabs(cx: &mut TestAppContext) {
    charge_outlives(cx, "one of two");
}

#[gpui_kit::test]
fn a_parsing_views_charge_outlives_eviction_for_another_view(cx: &mut TestAppContext) {
    charge_outlives(cx, "evicted");
}

fn charge_outlives(cx: &mut TestAppContext, case: &str) {
    let (w, view, _e) = demo(cx);
    let raw = wrote(cx, &view, "docs/pin.md", "p1", GUIDE);
    let rs = wrote(cx, &view, "src/pin.rs", "p2", &"fn pin() { let x = 1; }\n".repeat(2000));
    if case == "one of two" {
        show(cx, w, &view, &raw, true);
        done(cx, w, &view);
    }
    let tab = until(cx, &view, &raw, "parsing");
    let key = view.read_with(cx, |v, _| v.md_key(tab)).expect("its key");
    let owner = view.read_with(cx, |v, _| v.md_view(tab)).expect("its view").downgrade();
    let charge = view.read_with(cx, |v, _| {
        let views = &v.model.open_files.views;
        views.pinned() + views.rendered_bytes(key, tab).unwrap_or(0)
    });
    assert!(charge >= filemd::view_bytes(GUIDE.len(), 0), "{case}: charged {charge} B");
    let base = view.read_with(cx, |v, _| v.model.open_files.views.held() - charge);
    match case {
        "evicted" => {
            // Room for little more than what's held: another view's
            // layout makes room from what's off screen.
            view.update(cx, |v, _| {
                let views = &mut v.model.open_files.views;
                let cap = views.held() + (1 << 10);
                views.set_cap(cap);
            });
            view.update(cx, |v, cx| {
                assert!(v.open_file(SID, &rs, true, None, cx));
            });
        }
        _ => view.update(cx, |v, cx| {
            let ix = v.model.tabs.iter().position(|t| t.id == tab).expect("its tab");
            v.model.tabs.close(ix);
            cx.notify();
        }),
    }
    for _ in 0..3 {
        frame(cx, w, &view);
        let (pinned, held, cap, balanced, busy) = view.read_with(cx, |v, _| {
            let views = &v.model.open_files.views;
            (views.pinned(), views.held(), views.cap(), views.balanced(), v.files_busy())
        });
        assert_eq!(pinned, charge, "{case}: its charge held while it parses");
        assert!(held <= cap && balanced && busy, "{case}: {held} B held of {cap}, balanced {balanced}, busy {busy}");
        assert!(owner.upgrade().is_some(), "{case}: its view kept");
    }
    done(cx, w, &view);
    let (pinned, balanced, work) = view.read_with(cx, |v, _| {
        let views = &v.model.open_files.views;
        (views.pinned(), views.balanced(), v.model.open_files.wire.work.held())
    });
    assert_eq!((pinned, balanced, work), (0, true, 0), "{case}: released once it landed");
    assert!(owner.upgrade().is_none(), "{case}: its view gone");
    if case != "evicted" {
        assert!(view.read_with(cx, |v, _| v.model.open_files.views.held()) <= base, "{case}: its charge given back");
    }
}

// ── Rebase onto #180 (Changes, marks, Make jobs): the seams ─────────────

/// Tab `tab`'s last change's marks: each change's new rows (first, end).
fn marks(cx: &mut TestAppContext, view: &Entity<AppView>, tab: u64) -> Option<Vec<(u32, u32)>> {
    view.read_with(cx, |v, _| {
        v.file_views.changes.marks(tab).and_then(|m| m.diff.clone()).map(|d| d.hunks.iter().map(|h| (h.new.start, h.new.end)).collect())
    })
}

/// Changes' jobs started (bodies, diffs).
fn made(cx: &mut TestAppContext, view: &Entity<AppView>) -> u64 {
    view.read_with(cx, |v, _| v.file_views.changes.made)
}

fn numbered(n: usize, f: impl Fn(usize) -> String) -> String {
    (0..n).map(|i| format!("{}\n", f(i))).collect()
}

/// D10 with Changes beside it: a Markdown file's Changes is not how the
/// next one opens; the last Rendered or Source chosen is.
#[gpui_kit::test]
fn changes_on_a_markdown_file_is_not_the_next_ones_mode(cx: &mut TestAppContext) {
    let (w, view, _e) = demo(cx);
    let a = wrote(cx, &view, "docs/a.md", "a1", "# A\n");
    let b = wrote(cx, &view, "docs/b.md", "b1", "# B\n");
    let c = wrote(cx, &view, "docs/c.md", "c1", "# C\n");
    let ta = show(cx, w, &view, &a, false);
    assert_eq!(mode(cx, &view, ta), FileMode::Rendered);
    click(cx, w, "file-mode Changes");
    assert_eq!(mode(cx, &view, ta), FileMode::Changes);
    let tb = show(cx, w, &view, &b, true);
    assert_eq!(mode(cx, &view, tb), FileMode::Rendered, "Changes is not Markdown's choice");
    click(cx, w, "file-mode Source");
    click(cx, w, "file-mode Changes");
    let tc = show(cx, w, &view, &c, true);
    assert_eq!(mode(cx, &view, tc), FileMode::Source, "the last Rendered or Source chosen");
    done(cx, w, &view);
}

/// A Markdown file asked Rendered and showing its Source (its plan
/// refused it) is Source as drawn: a new version's change is marked on its
/// rows, and its top line is held where the change moved it (§8), as a
/// Source tab's.
#[gpui_kit::test]
fn a_markdown_file_shown_as_its_source_is_marked_and_holds_its_line(cx: &mut TestAppContext) {
    let (w, view, _e) = demo(cx);
    let deep = format!("{} x\n", ">".repeat(300));
    let v1 = format!("{deep}{}", numbered(300, |i| format!("l{i}")));
    let raw = wrote(cx, &view, "docs/fallback.md", "f1", &v1);
    let tab = show(cx, w, &view, &raw, false);
    done(cx, w, &view);
    assert_eq!(mode(cx, &view, tab), FileMode::Rendered, "asked Rendered");
    assert_eq!(words(cx, &view).0, FileMode::Source, "drawn as its Source");
    view.update(cx, |v, cx| {
        v.file_views.scroll[&tab].scroll_to_item_strict(100, gpui_kit::ScrollStrategy::Top);
        cx.notify();
    });
    settle(cx, w, 8);
    let top = |cx: &mut TestAppContext| view.read_with(cx, |v, _| v.file_views.changes.top(tab));
    assert_eq!(top(cx), Some(100));
    // Ten lines in under its first: a diff, its marks, the line held.
    let v2 = format!("{deep}{}{}", numbered(10, |i| format!("new {i}")), numbered(300, |i| format!("l{i}")));
    wrote(cx, &view, "docs/fallback.md", "f2", &v2);
    done(cx, w, &view);
    assert_eq!(words(cx, &view).0, FileMode::Source);
    assert_eq!(marks(cx, &view, tab), Some(vec![(1, 11)]), "marked on the Source it draws");
    assert!(has(cx, w, "file-next-change".into()), "its chip");
    assert_eq!(top(cx), Some(110), "its top line (l100) where it moved");
}

/// A Markdown file drawn Rendered is never marked as a Source: a new
/// version is rendered, with no marks, no chip and no diff for them.
#[gpui_kit::test]
fn a_rendered_markdown_file_has_no_source_marks(cx: &mut TestAppContext) {
    let (w, view, _e) = demo(cx);
    let raw = wrote(cx, &view, "docs/drawn.md", "r1", GUIDE);
    let tab = show(cx, w, &view, &raw, false);
    done(cx, w, &view);
    let next = format!("# Intro\n\n{GUIDE}- three\n");
    wrote(cx, &view, "docs/drawn.md", "r2", &next);
    done(cx, w, &view);
    assert_eq!(words(cx, &view).0, FileMode::Rendered);
    assert_eq!(rendered(cx, &view, tab).map(|r| r.0), Some(next));
    assert_eq!(marks(cx, &view, tab), None);
    assert!(!has(cx, w, "file-next-change".into()) && !has(cx, w, "file-mark 1".into()));
    assert_eq!(made(cx, &view), 0, "no diff for marks it doesn't draw");
}

/// A parse let go for Changes (Rendered → Changes) drains as for Source:
/// its turn held until it lands, so the Changes bodies asked for meanwhile
/// wait in the queue (no Make job starts); then they're made.
#[gpui_kit::test]
fn changes_asked_while_a_parse_drains_wait_for_it_to_land(cx: &mut TestAppContext) {
    let (w, view, _e) = demo(cx);
    wrote(cx, &view, "docs/queue.md", "q1", "# Queue\n");
    let raw = wrote(cx, &view, "docs/queue.md", "q2", GUIDE);
    let tab = until(cx, &view, &raw, "parsing");
    let made0 = made(cx, &view);
    crate::wakes::start();
    view.update(cx, |v, cx| {
        v.file_mode(tab, FileMode::Changes);
        cx.notify();
    });
    for _ in 0..3 {
        frame(cx, w, &view);
        let (busy, queued) = view.read_with(cx, |v, _| (v.files_busy(), v.model.open_files.wire.work.queued()));
        assert!(busy && queued > 0, "its turn held, the bodies queued: {busy} {queued}");
        assert_eq!(made(cx, &view), made0, "no Make job while it drains");
    }
    done(cx, w, &view);
    let notes = crate::wakes::take();
    let len = GUIDE.len();
    assert!(notes.iter().any(|n| n == &format!("markdown file view {tab} let go, its parse of {len} bytes landed")), "{notes:?}");
    assert!(made(cx, &view) > made0, "then the bodies made");
    let held = view.read_with(cx, |v, _| (v.files_busy(), v.model.open_files.wire.work.held(), v.model.open_files.views.balanced()));
    assert_eq!(held, (false, 0, true));
}

/// One scheduler for every file job: a `.rs` tab's highlighting, a
/// Changes tab's bodies (Make) and a Markdown tab's plan and parse, all
/// asked for in one frame across three panes, run one at a time, and all
/// of them finish with nothing held.
#[gpui_kit::test]
fn highlighting_changes_and_markdown_in_three_panes_take_turns(cx: &mut TestAppContext) {
    use super::fileview_ui_tests::{open_in, panes, roomy};
    let (w, view, _e) = roomy(cx);
    let rs = wrote(cx, &view, "src/turns.rs", "t1", &"fn turns() { let x = 1; }\n".repeat(200));
    let ch = wrote(cx, &view, "src/walk.rs", "t2", &numbered(40, |i| format!("line {i}")));
    wrote(cx, &view, "src/walk.rs", "t3", &numbered(41, |i| format!("line {i}")));
    let md = wrote(cx, &view, "docs/turns.md", "t4", GUIDE);
    let ids = panes(cx, w, &view, 3);
    let (started, made0) = view.read_with(cx, |v, _| (v.file_views.started, v.file_views.changes.made));
    let md_started = view.read_with(cx, |v, _| v.file_views.md.started);
    let a = open_in(cx, &view, ids[0], &rs, 1);
    let b = open_in(cx, &view, ids[1], &ch, 1);
    view.update(cx, |v, cx| {
        v.file_mode(b, FileMode::Changes);
        cx.notify();
    });
    let c = open_in(cx, &view, ids[2], &md, 1);
    let mut seen = (false, false);
    for _ in 0..4000 {
        let (hl, md_busy, rest) = view.read_with(cx, |v, _| {
            let work = &v.model.open_files.wire.work;
            (v.file_views.running.is_some(), v.file_views.md.busy(), work.queued() == 0 && !v.files_busy())
        });
        assert!(!(hl && md_busy), "two file jobs at once");
        seen = (seen.0 || hl, seen.1 || md_busy);
        if !cx.executor().tick() {
            if rest && view.read_with(cx, |v, _| v.md_state(c)) == Some("ready") {
                break;
            }
            frame(cx, w, &view);
        }
    }
    assert!(seen.0 && seen.1, "both kinds ran: {seen:?}");
    let (hl_started, made1, md_started1, state, work, balanced) = view.read_with(cx, |v, _| {
        let of = &v.model.open_files;
        (v.file_views.started, v.file_views.changes.made, v.file_views.md.started, v.md_state(c), of.wire.work.held(), of.views.balanced())
    });
    assert!(hl_started > started, "the .rs highlighted");
    assert!(made1 > made0, "the Changes bodies made");
    assert!(md_started1 > md_started && state == Some("ready"), "the Markdown rendered");
    assert_eq!((work, balanced), (0, true), "nothing held, the ledger balanced");
    assert!(has(cx, w, format!("file-changes {b}")) && has(cx, w, format!("file-tab {a}")));
}

/// One ladder across panes: a Changes tab's bodies asked for with no room
/// left take it from the rendered view on screen in the other pane
/// (Rendered → Source), which says so in its Source and isn't planned
/// again; the ledger (views, extras, pins) balanced at every frame.
#[gpui_kit::test]
fn changes_bodies_with_no_room_take_it_from_a_rendered_view_on_screen(cx: &mut TestAppContext) {
    use super::fileview_ui_tests::{open_in, panes, roomy};
    let (w, view, _e) = roomy(cx);
    let md = wrote(cx, &view, "docs/squeeze.md", "s1", GUIDE);
    let rs = wrote(cx, &view, "src/squeeze.rs", "s2", &numbered(40, |i| format!("line {i}")));
    wrote(cx, &view, "src/squeeze.rs", "s3", &numbered(41, |i| format!("line {i}")));
    let ids = panes(cx, w, &view, 2);
    let tab = open_in(cx, &view, ids[0], &md, 1);
    done(cx, w, &view);
    let key = view.read_with(cx, |v, _| v.md_key(tab)).expect("its key");
    assert!(view.read_with(cx, |v, _| v.md_state(tab) == Some("ready") && v.model.open_files.views.rendered(key, tab)));
    // No room left: the Changes tab opened straight into Changes.
    view.update(cx, |v, _| {
        let views = &mut v.model.open_files.views;
        let held = views.held();
        views.set_cap(held);
    });
    let b = view.update(cx, |v, cx| {
        v.focus_pane(ids[1], crate::pane::KeysTo::Pane, cx);
        assert!(v.open_file(SID, &rs, false, Some(1), cx));
        let b = v.model.tabs.visible().map(|t| t.id).expect("its tab");
        v.file_mode(b, FileMode::Changes);
        cx.notify();
        b
    });
    done(cx, w, &view);
    let (state, kept) = view.read_with(cx, |v, _| (v.md_state(tab), v.model.open_files.views.rendered(key, tab)));
    assert_eq!((state, kept), (Some("no room"), false), "Rendered → Source for the room");
    assert!(has(cx, w, format!("file-changes {b}")));
    let started = view.read_with(cx, |v, _| v.file_views.md.started);
    for _ in 0..10 {
        frame(cx, w, &view);
        cx.run_until_parked();
        let (s, held, cap, balanced) = view.read_with(cx, |v, _| {
            let views = &v.model.open_files.views;
            (v.file_views.md.started, views.held(), views.cap(), views.balanced())
        });
        assert_eq!(s, started, "not planned again");
        assert!(held <= cap && balanced, "{held} B held of {cap}, balanced {balanced}");
    }
    // Its pane says why, in its Source.
    view.update(cx, |v, cx| v.focus_pane(ids[0], crate::pane::KeysTo::Pane, cx));
    settle(cx, w, 8);
    let (shows, _, lines) = words(cx, &view);
    assert_eq!(shows, FileMode::Source);
    assert!(lines.contains(&NotRendered::NoRoom.words()), "{lines:?}");
}

/// §9.1's one-shot trim through the one scheduler: a Changes tab's body
/// (a Make job), the burst's last job, trims the heap once the window is
/// quiet, as highlighting's last job does; nothing after.
#[gpui_kit::test]
fn a_changes_bodys_job_ending_trims_once(cx: &mut TestAppContext) {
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
    let raw = wrote(cx, &view, "src/trim.rs", "t1", &numbered(40, |i| format!("line {i}")));
    view.update(cx, |v, cx| {
        assert!(v.open_file(SID, &raw, false, None, cx));
        let tab = v.model.tabs.visible().map(|t| t.id).expect("its tab");
        v.file_mode(tab, FileMode::Changes);
        cx.notify();
    });
    done(cx, w, &view);
    later(cx, 5 * idle);
    let (before, made0) = (trims(cx), made(cx, &view));
    // Written again: the new entry's body made, the burst's last job.
    wrote(cx, &view, "src/trim.rs", "t2", &numbered(41, |i| format!("line {i}")));
    done(cx, w, &view);
    assert!(made(cx, &view) > made0, "its body made");
    assert_eq!(trims(cx), before, "not before the wait");
    later(cx, idle);
    assert_eq!(trims(cx), before + 1, "its burst over: trimmed once");
    later(cx, 5 * idle);
    assert_eq!(trims(cx), before + 1, "nothing since: never again");
}

// ── Shady round 4 (R179-R4-01) ──────────────────────────────────────────

/// R179-R4-01: a complete Markdown file of 512 KiB of `{` (and one of
/// mixed markers), under every other cap, with the window's own budgets:
/// its assessment refuses it (what its parse would hold, by its pieces, is
/// over what a parse may), so no plan is reserved, started or parsed. Its
/// Source says why; it is assessed once, not again each frame; no more
/// than the assessment's work is ever held, and all of it is given back.
#[gpui_kit::test]
fn a_file_of_markers_is_refused_before_its_plan_and_says_why(cx: &mut TestAppContext) {
    for (name, unit) in [("braces", "{"), ("markers", "hHwW{")] {
        let (w, view, _e) = demo(cx);
        let text = unit.repeat((512 << 10) / unit.len());
        let raw = wrote(cx, &view, &format!("docs/{name}.md"), "m1", &text);
        crate::wakes::start();
        let tab = show(cx, w, &view, &raw, false);
        done(cx, w, &view);
        let notes = crate::wakes::take();
        assert!(notes.iter().any(|n| n.starts_with(&format!("markdown file plan {tab} off the frame"))), "{name}: assessed: {notes:?}");
        let planned = notes.iter().filter(|n| n.starts_with(&format!("markdown file plan {tab} made in"))).count();
        assert_eq!(planned, 0, "{name}: no plan made: {notes:?}");
        let (shows, _, lines) = words(cx, &view);
        assert_eq!(shows, FileMode::Source, "{name}");
        assert!(lines.iter().any(|l| l == "too large to render here; showing the source"), "{name}: {lines:?}");
        assert!(rendered(cx, &view, tab).is_none() && has(cx, w, "file-text 1".into()), "{name}");
        let books = |cx: &mut TestAppContext| {
            view.read_with(cx, |v, _| {
                let (work, views) = (&v.model.open_files.wire.work, &v.model.open_files.views);
                (work.held(), work.peak(), v.file_views.md.started, views.pinned(), views.balanced())
            })
        };
        let (held, peak, started, pinned, balanced) = books(cx);
        assert_eq!((held, started, pinned, balanced), (0, 1, 0, true), "{name}: all given back, assessed once");
        assert!(peak <= filemd::assess_scratch(text.len()), "{name}: {peak} B held at once");
        for _ in 0..6 {
            frame(cx, w, &view);
            cx.run_until_parked();
        }
        assert_eq!(books(cx), (0, peak, 1, 0, true), "{name}: not assessed again, frame after frame");
    }
}

/// Shady's round 5 on #179 (R179-R5-01), in a window with its own
/// budgets: a file the allowlist all but empties (448 KiB of `<u></u>`,
/// then a paragraph). Its job is handed the rewrite its assessment made,
/// not the file, and its plan's work is reserved for that as well as for
/// its parse; the view is handed the same rewrite, and renders; all the
/// work is given back.
#[gpui_kit::test]
fn a_rewrites_plan_is_handed_it_and_reserves_it(cx: &mut TestAppContext) {
    let (w, view, _e) = demo(cx);
    let text = format!("{}\n\nA paragraph, **bold**.\n", "<u></u>".repeat(65_536));
    let once = crate::render_policy::plan(&text, false).source(&text).to_string();
    assert_eq!(once, "\n\nA paragraph, **bold**.\n");
    let raw = wrote(cx, &view, "docs/tags.md", "m1", &text);
    crate::wakes::start();
    let tab = show(cx, w, &view, &raw, false);
    done(cx, w, &view);
    let notes = crate::wakes::take();
    let reserved: Vec<_> = notes.iter().filter(|n| n.starts_with(&format!("markdown file plan {tab} reserved"))).collect();
    let [note] = reserved.as_slice() else { panic!("one plan reserved: {notes:?}") };
    let parse = note.split("its parse ").nth(1).and_then(|r| r.split(' ').next()?.parse::<usize>().ok()).expect("its parse");
    assert_eq!(**note, format!("markdown file plan {tab} reserved {} B: its parse {parse} B, handed {} B", parse + once.len(), once.len()));
    assert_eq!(words(cx, &view).0, FileMode::Rendered);
    assert_eq!(rendered(cx, &view, tab).map(|(source, _)| source), Some(once));
    view.read_with(cx, |v, _| {
        let (work, views) = (&v.model.open_files.wire.work, &v.model.open_files.views);
        assert_eq!((work.held(), v.file_views.md.started, views.pinned(), views.balanced()), (0, 1, 0, true), "all given back");
    });
}

/// The folder for this test's copies, made fresh.
fn copies(name: &str) -> std::path::PathBuf {
    let d = std::env::temp_dir().join(format!("synaps-desktop-open-ui-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    d
}

/// A complete write opens outside as a private copy of its bytes, typed by
/// its content (the desk's suffix), handed to the system once. HTML's
/// asks first: its whole warning, then its open or Cancel.
#[gpui_kit::test]
fn a_written_file_opens_outside_as_a_copy_of_its_bytes(cx: &mut TestAppContext) {
    let (w, view, _e) = demo(cx);
    let root = copies("written");
    view.update(cx, |v, _| v.file_views.opener.root = Some(root.clone()));
    let md = wrote(cx, &view, "docs/guide.md", "g1", GUIDE);
    show(cx, w, &view, &md, false);
    done(cx, w, &view);
    assert!(has(cx, w, "file-open Open outside".into()) && !has(cx, w, "file-open-warning".into()));
    click(cx, w, "file-open Open outside");
    assert!(!has(cx, w, "file-open-confirm".into()), "no question for a document");
    let html = wrote(cx, &view, "docs/page.html", "h1", "<p>hi</p>\n");
    show(cx, w, &view, &html, true);
    done(cx, w, &view);
    assert!(has(cx, w, "file-open Open in browser…".into()) && !has(cx, w, "file-open-warning".into()));
    let launches = |cx: &mut TestAppContext| view.read_with(cx, |v, _| v.file_views.opener.launched.len());
    // Asked, then not: nothing opened.
    click(cx, w, "file-open Open in browser…");
    assert!(has(cx, w, "file-open-warning".into()) && has(cx, w, "file-open-go".into()), "its warning first");
    click(cx, w, "file-open-cancel");
    assert!(!has(cx, w, "file-open-confirm".into()) && launches(cx) == 1, "cancelled");
    click(cx, w, "file-open Open in browser…");
    click(cx, w, "file-open-go");
    assert!(!has(cx, w, "file-open-confirm".into()), "answered");
    let launched = view.read_with(cx, |v, _| v.file_views.opener.launched.clone());
    let [a, b] = launched.as_slice() else { panic!("two opens: {launched:?}") };
    assert_eq!(std::fs::read_to_string(a).unwrap(), GUIDE);
    assert_eq!(std::fs::read_to_string(b).unwrap(), "<p>hi</p>\n");
    for (p, suffix) in [(a, "md"), (b, "html")] {
        let name = p.file_name().unwrap().to_string_lossy().into_owned();
        assert!(crate::opener::ours(&name) && name.ends_with(&format!(".{suffix}")), "{name}");
        assert!(p.starts_with(&root), "{}", p.display());
    }
    assert_eq!(a.parent(), b.parent(), "one folder for the instance");
    assert!(words(cx, &view).2.iter().all(|l| !l.starts_with("not opened outside")));
    let _ = std::fs::remove_dir_all(&root);
}

/// Not offered where the bytes aren't the file (a read's lines) or the
/// file can run (`.sh`); offered and refused, saying why, for content
/// that's no eligible type, and with no folder for copies. Nothing is
/// handed to the system.
#[gpui_kit::test]
fn an_open_outside_is_offered_for_the_file_only_and_says_why_not(cx: &mut TestAppContext) {
    let (w, view, _e) = demo(cx);
    let root = copies("refused");
    let part = read(cx, w, &view, "docs/notes.md", "toolu_o1", json!({}), "1\t# Notes\n2\tbody\n");
    show(cx, w, &view, &part, false);
    done(cx, w, &view);
    assert!(!has(cx, w, "file-open Open outside".into()), "a read's lines are not the file");
    let sh = wrote(cx, &view, "tools/run.sh", "s1", "echo hi\n");
    show(cx, w, &view, &sh, true);
    done(cx, w, &view);
    assert!(!has(cx, w, "file-open Open outside".into()), "a script is never opened outside");
    // No folder for copies (none given): refused, saying so.
    let txt = wrote(cx, &view, "docs/a.txt", "t1", "plain\n");
    show(cx, w, &view, &txt, true);
    done(cx, w, &view);
    click(cx, w, "file-open Open outside");
    assert!(words(cx, &view).2.contains(&"not opened outside: no folder for copies".to_string()), "{:?}", words(cx, &view).2);
    // Binary content, whatever its name.
    view.update(cx, |v, _| v.file_views.opener.root = Some(root.clone()));
    let bin = wrote(cx, &view, "docs/b.txt", "b1", "a\u{0}b");
    show(cx, w, &view, &bin, true);
    done(cx, w, &view);
    click(cx, w, "file-open Open outside");
    assert!(words(cx, &view).2.contains(&crate::opener::Refused::Binary.words()), "{:?}", words(cx, &view).2);
    assert!(view.read_with(cx, |v, _| v.file_views.opener.launched.is_empty()), "nothing handed to the system");
    let _ = std::fs::remove_dir_all(&root);
}

/// The demo's window `width` px wide at text step `text`, showing its
/// session.
fn demo_at(cx: &mut TestAppContext, width: f32, text: u8) -> Window {
    let (w, view, events) = super::open_at(cx, (width, 1200.), text);
    view.update(cx, |v, cx| {
        v.client = None;
        let open = crate::app::Open::Attach { session_id: SID.into(), fallback: None, open: false };
        v.open_tab(open, crate::tabs::Place::Current);
        cx.notify();
    });
    cx.run_until_parked();
    settle(cx, w, 8);
    (w, view, events)
}

/// In a window `width` px wide at text step `text`, an HTML file's caption
/// keeps its name, what it is, its open and Copy path inside the pane
/// (what doesn't fit on one line wraps under it); its warning, asked for,
/// is inside it too, whole (wrapping), with its open, which opens.
fn the_open_fits(cx: &mut TestAppContext, width: f32, text: u8) {
    let (w, view, _e) = demo_at(cx, width, text);
    let root = copies(&format!("narrow-{width}-{text}"));
    view.update(cx, |v, _| v.file_views.opener.root = Some(root.clone()));
    let html = wrote(cx, &view, "docs/page.html", "h1", "<p>hi</p>\n");
    let tab = show(cx, w, &view, &html, true);
    done(cx, w, &view);
    let pane = bounds(cx, w, format!("file-tab {tab}")).expect("the file tab");
    let inside = |cx: &mut TestAppContext, sel: &str| {
        let b = bounds(cx, w, sel.into()).unwrap_or_else(|| panic!("{sel} drawn"));
        let within = b.left() >= pane.left() && b.right() <= pane.right() && b.top() >= pane.top() && b.bottom() <= pane.bottom();
        assert!(within && b.size.width > gpui_kit::px(0.), "{sel}, {width} px at text {text}: {b:?} in {pane:?}");
    };
    for sel in ["file-name", "file-says", "file-open Open in browser…", "file-copy-path"] {
        inside(cx, sel);
    }
    click(cx, w, "file-open Open in browser…");
    for sel in ["file-open-warning", "file-open-go", "file-open-cancel"] {
        inside(cx, sel);
    }
    click(cx, w, "file-open-go");
    let launched = view.read_with(cx, |v, _| v.file_views.opener.launched.clone());
    assert_eq!(launched.len(), 1, "opened, at {width} px");
    let _ = std::fs::remove_dir_all(&root);
}

#[gpui_kit::test]
fn the_open_fits_480_px(cx: &mut TestAppContext) {
    the_open_fits(cx, 480., crate::theme::Panels::default().text_size);
}

#[gpui_kit::test]
fn the_open_fits_480_px_at_the_largest_text(cx: &mut TestAppContext) {
    the_open_fits(cx, 480., *crate::theme::TEXT_STEPS.last().unwrap());
}

#[gpui_kit::test]
fn the_open_fits_720_px(cx: &mut TestAppContext) {
    the_open_fits(cx, 720., crate::theme::Panels::default().text_size);
}

#[gpui_kit::test]
fn the_open_fits_720_px_at_the_largest_text(cx: &mut TestAppContext) {
    the_open_fits(cx, 720., *crate::theme::TEXT_STEPS.last().unwrap());
}

/// An open asked for is its document's: the reused tab (a left click's)
/// showing another file drops it, so does a newer version of its own, and
/// going back doesn't bring it back. Nothing is opened.
#[gpui_kit::test]
fn an_open_asked_for_stays_with_its_document(cx: &mut TestAppContext) {
    let (w, view, _e) = demo(cx);
    let root = copies("asked");
    view.update(cx, |v, _| v.file_views.opener.root = Some(root.clone()));
    let page = wrote(cx, &view, "docs/page.html", "h1", "<p>one</p>\n");
    let other = wrote(cx, &view, "docs/other.html", "h2", "<p>two</p>\n");
    let tab = show(cx, w, &view, &page, false);
    done(cx, w, &view);
    click(cx, w, "file-open Open in browser…");
    assert!(has(cx, w, "file-open-confirm".into()), "asked");
    assert_eq!(show(cx, w, &view, &other, false), tab, "the left click's tab, reused");
    done(cx, w, &view);
    assert!(!has(cx, w, "file-open-confirm".into()), "not carried to another file");
    show(cx, w, &view, &page, false);
    done(cx, w, &view);
    assert!(!has(cx, w, "file-open-confirm".into()), "dropped, not kept for its return");
    click(cx, w, "file-open Open in browser…");
    assert!(has(cx, w, "file-open-confirm".into()), "asked again");
    wrote(cx, &view, "docs/page.html", "h3", "<p>three</p>\n");
    done(cx, w, &view);
    assert!(!has(cx, w, "file-open-confirm".into()), "a newer version: dropped");
    assert!(view.read_with(cx, |v, _| v.file_views.opener.launched.is_empty()), "nothing opened");
    let _ = std::fs::remove_dir_all(&root);
}

/// History's copy of the write `id` of `raw` (its bytes `text`): the
/// same, or a correction of it. Drawn again if `notify` (else the frame
/// before stays on screen, as between a change and the next frame).
fn historied(cx: &mut TestAppContext, view: &Entity<AppView>, id: &str, raw: &str, text: &str, notify: bool) {
    view.update(cx, |v, cx| {
        let input = json!({"path": raw, "content": text});
        let messages = vec![
            json!({"role": "assistant", "content": [{"type": "tool_use", "id": id, "name": "write", "input": input}], "_synaps_at": "2026-12-12T14:32:00Z"}),
            json!({"role": "user", "content": [{"type": "tool_result", "tool_use_id": id, "content": "ok"}], "_synaps_at": "2026-12-12T14:32:00Z"}),
        ];
        let of = &mut v.model.open_files;
        let base_len = of.wire.folded(&of.lineage(SID).expect("its lineage")).expect("folded") as usize;
        of.history(SID, &mut synaps_client::HistoryUpdate::Append { base_len, messages }, None);
        if notify {
            cx.notify();
        }
    });
}

/// Shady #188: consent is for the bytes shown. History correcting the
/// write a tab shows (the same call, other bytes) drops the open asked
/// for: a click on its Open from the frame before opens nothing, and the
/// next frame no longer asks. Asked again, it opens the corrected bytes.
#[gpui_kit::test]
fn a_correction_of_the_bytes_drops_the_open_asked_for(cx: &mut TestAppContext) {
    let (w, view, _e) = demo(cx);
    let root = copies("corrected");
    view.update(cx, |v, _| v.file_views.opener.root = Some(root.clone()));
    let page = wrote(cx, &view, "docs/page.html", "h1", "<p>one</p>\n");
    show(cx, w, &view, &page, false);
    done(cx, w, &view);
    click(cx, w, "file-open Open in browser…");
    assert!(has(cx, w, "file-open-confirm".into()), "asked");
    // Corrected; its Open clicked on the frame before, still on screen.
    let go = bounds(cx, w, "file-open-go".into()).expect("its Open").center();
    historied(cx, &view, "h1", &page, "<p>corrected</p>\n", false);
    VisualTestContext::from_window(w, cx).simulate_click(go, Modifiers::default());
    cx.run_until_parked();
    let launched = |cx: &mut TestAppContext| view.read_with(cx, |v, _| v.file_views.opener.launched.clone());
    assert!(launched(cx).is_empty(), "not the bytes consented to");
    view.update(cx, |_, cx| cx.notify());
    done(cx, w, &view);
    assert!(!has(cx, w, "file-open-confirm".into()), "no longer asks");
    click(cx, w, "file-open Open in browser…");
    click(cx, w, "file-open-go");
    let opened = launched(cx);
    assert_eq!(opened.len(), 1);
    assert_eq!(std::fs::read_to_string(&opened[0]).unwrap(), "<p>corrected</p>\n");
    let _ = std::fs::remove_dir_all(&root);
}
