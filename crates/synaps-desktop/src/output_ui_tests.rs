//! Retained output O1b-3a (`retained-output.md` §6, §8, §9, T9): a landed
//! call's cut well offers Open retained output beside what it leaves out;
//! its tab is the call's retained output by its key, never a path, saying
//! only what's known; a small final's (its row holds all of it) is copied
//! on the click; a well that holds all of it, or a running call's, offers
//! none.

use gpui_kit::{AnyWindowHandle, Entity, ListOffset, Modifiers, MouseButton, TestAppContext, VisualTestContext, px};
use serde_json::{Value, json};
use synaps_client::Event;
use synaps_client::history::{Hashed, hashed_here};
use synaps_client::protocol::{DaemonFrame, DaemonLife, LlmEvent, SessionEvent, StreamEvent, decode_frame};
use synaps_client::retained::receipts::Form;

use super::answer_tests::attachment;
use super::filedocs_ui_tests::press;
use super::images_ui_tests::open;
use super::{open_at, settle};
use crate::app::AppView;
use crate::demo::IMAGES;
use crate::tabs::{FileMode, FileTab, Target};
use crate::wirefiles::{Content, Kind, OUTPUT_NOT_KEPT, OutputKey};

/// A history: a prompt, then each `bash` call `id` and its result `out`.
fn history(calls: &[(&str, &str)]) -> Vec<Value> {
    let mut h = vec![json!({"role": "user", "_synaps_at": "2026-12-12T14:00:00Z", "content": "go"})];
    for (id, out) in calls {
        h.push(json!({"role": "assistant", "_synaps_at": "2026-12-12T14:01:00Z",
            "content": [{"type": "tool_use", "id": id, "name": "bash", "input": {"command": format!("./run {id}")}}]}));
        h.push(json!({"role": "user", "content": [{"type": "tool_result", "tool_use_id": id, "content": out}]}));
    }
    h.push(json!({"role": "assistant", "content": "done"}));
    h
}

/// `messages` attached as the window's session's conversation, with the
/// reader's proof of them (its first fold retains what it can), every
/// call's well open.
fn attach(cx: &mut TestAppContext, w: AnyWindowHandle, view: &Entity<AppView>, messages: &[Value]) -> String {
    let (seq, sid) = attachment(cx, view);
    let v = json!({"type": "attached", "client": 2,
        "meta": {"id": sid, "name": "runs", "title": "Runs", "model": "anthropic/claude-opus-4-1", "cwd": "/w",
            "lifecycle": "live", "busy": false, "awaiting_input": 0},
        "conversation": {"header": {"id": "conv-1", "title": "Runs"}, "messages_len": messages.len(), "api_messages": messages, "cost": 0.5},
        "streaming": false, "pending_prompts": [], "client_input": "shared", "input_owner": 2});
    let Ok(DaemonFrame::Attached(mut a)) = decode_frame(&v.to_string()) else { panic!("an attach") };
    let mut life = DaemonLife::default();
    life.pid = 7;
    a.daemon = life;
    a.hashed = Some(Hashed::of(messages));
    let event = Event::Attached { attach_seq: seq, attached: a, mode: synaps_client::AttachMode::Mirror, reconnect: true };
    view.update(cx, |v, cx| v.apply_batch(vec![event], cx));
    cx.run_until_parked();
    view.update(cx, |v, cx| v.fold_all_runs(true, cx));
    settle(cx, w, 8);
    sid
}

/// Call `tool`'s row's id.
fn call_row(cx: &mut TestAppContext, view: &Entity<AppView>, tool: &str) -> u64 {
    view.read_with(cx, |v, _| {
        let items = v.model.lives[v.panes.cur.live].shown().items();
        items.iter().find(|i| i.tool.as_ref().is_some_and(|t| t.tool_id == tool)).map(|i| i.id).expect("the call")
    })
}

fn drawn(cx: &mut TestAppContext, w: AnyWindowHandle, sel: String) -> bool {
    VisualTestContext::from_window(w, cx).debug_bounds(String::leak(sel)).is_some()
}

/// `sel` clicked, the transcript at its top (a tall window shows it all).
fn click(cx: &mut TestAppContext, w: AnyWindowHandle, view: &Entity<AppView>, sel: String) {
    view.update(cx, |v, cx| {
        v.panes.cur.list.scroll_to(ListOffset { item_ix: 0, offset_in_item: px(0.) });
        cx.notify();
    });
    settle(cx, w, 8);
    press(cx, w, &sel, MouseButton::Left, Modifiers::default());
    settle(cx, w, 8);
}

/// Back to the session's tab (a file tab opened over it).
fn back(cx: &mut TestAppContext, w: AnyWindowHandle, view: &Entity<AppView>) {
    view.update(cx, |v, cx| {
        let session = v.model.tabs.iter().position(|t| t.file.is_none()).expect("the session's tab");
        v.focus_tab(session);
        cx.notify();
    });
    settle(cx, w, 8);
}

/// The tab on screen: its target and title, what it says, and its
/// version's kind and text. It has no external open (no file's).
fn on_screen(cx: &mut TestAppContext, view: &Entity<AppView>) -> (Target, String, String, Kind, String) {
    view.update(cx, |v, _| {
        let t = v.model.tabs.visible().cloned().expect("a tab");
        let f = t.file.clone().expect("a file tab");
        let words = v.file_words(t.id, &f);
        assert!(words.open.is_none(), "no external open");
        let says = words.says;
        let look = v.model.open_files.look(t.id, &f, true);
        let version = look.version.expect("its version");
        let Content::Kept(id) = version.content else { panic!("{:?}: not kept", version.content) };
        (f.target.clone(), f.raw.to_string(), says, version.kind, v.model.open_files.wire.store.get(id).expect("held").concat())
    })
}

/// A cut well offers Open retained output; one that holds all of it
/// doesn't. Its tab is the call's retained output, titled by its label:
/// the model's copy, its bytes retained and its extent unknown (§6). A
/// small final's is copied on its click, as its row holds it (T9).
/// Nothing of the history is hashed on the UI thread for either. A call
/// kept nothing of: its tab says so.
#[gpui_kit::test]
fn a_landed_cut_well_opens_its_retained_output(cx: &mut TestAppContext) {
    let out = "a line of its output\n".repeat(400);
    let small = "a short line\n".repeat(20);
    let (w, view, _e) = open(cx, IMAGES, 2400.);
    let sid = attach(cx, w, &view, &history(&[("toolu_big", &out), ("toolu_small", &small), ("toolu_tiny", "ok\n")]));
    let [big, sm, tiny] = ["toolu_big", "toolu_small", "toolu_tiny"].map(|t| call_row(cx, &view, t));
    // Their cards opened (a call that succeeded opens folded), at once:
    // the test's motion clock stands still, and a body still revealing is
    // clipped to nothing (drawn, but never hit).
    super::motion_level(cx, &view, crate::motion::Level::Off);
    view.update(cx, |v, cx| {
        for id in [big, sm, tiny] {
            v.toggle(id);
        }
        cx.notify();
    });
    settle(cx, w, 8);
    assert!(drawn(cx, w, format!("well-more {big}")), "its well is cut");
    assert!(drawn(cx, w, format!("retained-open {big}")), "a cut well offers it");
    assert!(drawn(cx, w, format!("retained-open {sm}")), "a small final's cut well too");
    assert!(!drawn(cx, w, format!("retained-open {tiny}")), "a well that holds all of it: none");

    let hashed = hashed_here();
    click(cx, w, &view, format!("retained-open {big}"));
    let (target, raw, says, kind, text) = on_screen(cx, &view);
    assert_eq!(target, Target::Output(OutputKey { call: "toolu_big".into() }));
    assert_eq!(raw, "./run toolu_big (bash output)", "its label, never a path");
    assert!(says.starts_with("the model's copy · 8,400 bytes retained · original extent unknown"), "{says}");
    assert_eq!((kind, text), (Kind::Output, out));

    let form = |cx: &mut TestAppContext| {
        view.read_with(cx, |v, _| {
            let l = v.model.open_files.lineage(&sid).expect("its index");
            v.model.open_files.wire.output(&l, "toolu_small").map(|o| o.form)
        })
    };
    assert_eq!(form(cx), None, "a small final: never retained by itself");
    back(cx, w, &view);
    click(cx, w, &view, format!("retained-open {sm}"));
    assert_eq!(form(cx), Some(Form::Row), "copied on the click");
    let (target, _, says, kind, text) = on_screen(cx, &view);
    assert_eq!(target, Target::Output(OutputKey { call: "toolu_small".into() }));
    assert!(says.starts_with("the call's whole result, as its row holds it · 260 B"), "{says}");
    assert_eq!((kind, text), (Kind::Output, small));
    assert_eq!(hashed_here(), hashed, "no history hashed on the UI thread: a click reads its entry and its receipt");

    // A call this desk kept nothing of: its tab says so, and nothing more.
    let words = view.update(cx, |v, _| {
        let lineage = v.model.open_files.lineage(&sid).expect("its index");
        let target = Target::Output(OutputKey { call: "toolu_gone".into() });
        let f = FileTab {
            lineage,
            target,
            raw: "gone (bash output)".into(),
            mode: FileMode::Source,
            own: false,
            anchor: None,
            col: None,
            sel: None,
        };
        v.model.tabs.open_file(f.clone(), "gone (bash output)");
        let t = v.model.tabs.visible().map(|t| t.id).expect("its tab");
        let w = v.file_words(t, &f);
        (w.says, w.lines, w.body.is_none(), w.open.is_none())
    });
    assert_eq!(words, (String::new(), vec![OUTPUT_NOT_KEPT.to_string()], true, true));
}

/// A running call's well, cut as its output streams in, offers none; its
/// row says it once the call has landed.
#[gpui_kit::test]
fn a_running_call_offers_no_retained_output(cx: &mut TestAppContext) {
    let (w, view, _events) = open_at(cx, (1200., 1400.), crate::theme::Panels::default().text_size);
    let apply = |cx: &mut TestAppContext, e: LlmEvent| {
        view.update(cx, |v, cx| {
            v.model.transcript.apply(&SessionEvent::Stream { event: StreamEvent::Llm(e) });
            v.sync_list();
            v.list.scroll_to_end();
            cx.notify();
        });
        cx.run_until_parked();
    };
    view.update(cx, |v, _| {
        v.client = None;
        v.model.transcript.set_busy(true);
    });
    apply(cx, LlmEvent::ResponseStart);
    apply(cx, LlmEvent::ToolUseStart { tool_name: "bash".into(), tool_id: "s-a".into() });
    apply(cx, LlmEvent::ToolUse { tool_name: "bash".into(), tool_id: "s-a".into(), input: json!({"command": "seq"}) });
    let out = "a line of its output\n".repeat(400);
    apply(cx, LlmEvent::ToolResultDelta { tool_id: "s-a".into(), delta: out.clone() });
    settle(cx, w, 8);
    let a = call_row(cx, &view, "s-a");
    let retained = |cx: &mut TestAppContext| {
        view.read_with(cx, |v, _| v.panes.cur.rows.iter().find(|r| r.id_is(a)).expect("its row").retained.clone())
    };
    assert!(drawn(cx, w, format!("well-more {a}")), "its well is cut");
    assert!(!drawn(cx, w, format!("retained-open {a}")), "running: none");
    assert_eq!(retained(cx), None);
    apply(cx, LlmEvent::ToolResult { tool_id: "s-a".into(), result: out });
    settle(cx, w, 8);
    let landed = retained(cx).expect("landed and cut");
    assert_eq!((&*landed.0, &*landed.1, landed.2), ("s-a", "seq (bash output)", false));
}
