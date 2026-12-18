//! Retained output O1b-3a (`retained-output.md` §6, §8, §9, T9): a landed
//! call's cut well offers Open retained output beside what it leaves out;
//! its tab is the call's retained output by its key, never a path, saying
//! only what's known; a small final's (its row holds all of it) is copied
//! on the click; a well that holds all of it, or a running call's, offers
//! none.
//!
//! Shady #205: its lines are found off the UI thread, under the work
//! budget, landing only on the version still asked for (R205-01); it is
//! no file, with no Changes and no change between its forms (R205-02); a
//! small final's click copies its row's result only once it's admitted
//! (R205-03).
//!
//! O1b-3b (§6, §8, T3, T8): its caption says how its call ended and, Live,
//! what its source can't show (a tooltip); its info card, asked for from
//! its caption, says what's known of it.

use gpui_kit::{AnyWindowHandle, Entity, ListOffset, Modifiers, MouseButton, TestAppContext, VisualTestContext, px};
use serde_json::{Value, json};
use synaps_client::history::{Hashed, hashed_here};
use synaps_client::protocol::{DaemonFrame, DaemonLife, LlmEvent, SessionEvent, StreamEvent, decode_frame};
use synaps_client::retained::OUTPUT_BYTES;
use synaps_client::retained::receipts::Form;
use synaps_client::{Event, HistoryUpdate};

use super::answer_tests::attachment;
use super::filedocs_ui_tests::press;
use super::images_ui_tests::open;
use super::{open_at, settle};
use crate::app::AppView;
use crate::demo::IMAGES;
use crate::fileview::{INDEX_NO_ROOM, INDEXING};
use crate::tabs::{FileMode, FileTab, Target};
use crate::viewcache::ViewKey;
use crate::wirefiles::{
    CANCELLED_OUTPUT, Content, Kind, LIVE_GAP, LIVE_UNAVAILABLE, Lineage, OUTCOME_UNRECOGNIZED, OUTPUT_NOT_KEPT, OUTPUT_REFUSED,
    OutputCard, OutputKey, SourceId,
};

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

/// Call `call`'s output tab in `lineage` (its title as a row's).
fn output_tab(lineage: Lineage, call: &str) -> FileTab {
    let target = Target::Output(OutputKey { call: call.into() });
    FileTab {
        lineage,
        target,
        raw: format!("{call} (bash output)").into(),
        mode: FileMode::Source,
        own: false,
        anchor: None,
        col: None,
        sel: None,
    }
}

/// Call `call`'s live final, `result`, as the window gets it.
fn live_final(call: &str, result: &str) -> SessionEvent {
    SessionEvent::Stream { event: StreamEvent::Llm(LlmEvent::ToolResult { tool_id: call.into(), result: result.into() }) }
}

/// Session `sid`'s lineage.
fn lineage_of(cx: &mut TestAppContext, view: &Entity<AppView>, sid: &str) -> Lineage {
    view.read_with(cx, |v, _| v.model.open_files.lineage(sid).expect("its index"))
}

/// Call `call`'s retained output's version (its source).
fn source_of(v: &AppView, lineage: &Lineage, call: &str) -> SourceId {
    v.model.open_files.wire.output(lineage, call).expect("kept").source
}

/// The tab on screen: its id and what it says (its caption, its lines,
/// and its body's view and lines, if it has one).
#[allow(clippy::type_complexity)]
fn tab_words(cx: &mut TestAppContext, view: &Entity<AppView>) -> (u64, String, Vec<String>, Option<(ViewKey, u64)>) {
    view.update(cx, |v, _| {
        let t = v.model.tabs.visible().cloned().expect("a tab");
        let f = t.file.clone().expect("a file tab");
        let w = v.file_words(t.id, &f);
        (t.id, w.says, w.lines, w.body.map(|(k, _, l)| (k, l.lines())))
    })
}

/// Jobs on threads of their own run till none is left.
fn land(cx: &mut TestAppContext, view: &Entity<AppView>) {
    for _ in 0..6000 {
        cx.run_until_parked();
        if view.read_with(cx, |v, _| v.model.open_files.wire.work.queued() == 0 && !v.files_busy()) {
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    panic!("its job never landed");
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
    let gens = |cx: &mut TestAppContext| view.read_with(cx, |v, _| (v.model.open_files.wire_gen, v.model.rail_gen));
    let before = gens(cx);
    click(cx, w, &view, format!("retained-open {big}"));
    assert!(gens(cx).1 > before.1, "a tab opened: the rail drawn again");
    let own = view.read_with(cx, |v, _| v.model.tabs.visible().and_then(|t| t.file.as_ref().map(|f| f.own)));
    assert_eq!(own, Some(false), "a plain click: the file tab, not one of its own");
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
    let before = gens(cx);
    click(cx, w, &view, format!("retained-open {sm}"));
    assert_eq!(form(cx), Some(Form::Row), "copied on the click");
    assert!(gens(cx).0 > before.0, "a capture: the wire changed, its versions found again");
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
    // Its card opened: its well offers it with a session attached, and
    // never without one (nothing to open it in).
    super::motion_level(cx, &view, crate::motion::Level::Off);
    view.update(cx, |v, cx| {
        v.toggle(a);
        cx.notify();
    });
    settle(cx, w, 8);
    assert!(drawn(cx, w, format!("well-more {a}")), "its well open, cut");
    let attached = view.read_with(cx, |v, _| v.model.lives[v.panes.cur.live].active.is_some());
    assert_eq!(drawn(cx, w, format!("retained-open {a}")), attached);
    view.update(cx, |v, cx| {
        let live = v.panes.cur.live;
        v.model.lives[live].active = None;
        cx.notify();
    });
    settle(cx, w, 8);
    assert!(drawn(cx, w, format!("well-more {a}")));
    assert!(!drawn(cx, w, format!("retained-open {a}")), "no session: none");
    // Its strings counted in its row's bytes.
    let (with, without) = view.update(cx, |v, _| {
        let r = v.panes.cur.rows.iter_mut().find(|r| r.id_is(a)).expect("its row");
        let with = r.bytes();
        let kept = r.retained.take();
        let without = r.bytes();
        r.retained = kept;
        (with, without)
    });
    assert_eq!(with, without + "s-a".len() + "seq (bash output)".len());
}

/// A replaced conversation's output tab: an orphan, as any file tab's
/// (§12): the version it showed, kept by its tab, the replaced line, and
/// the plain caption (its entry was the old lineage's).
#[gpui_kit::test]
fn a_replaced_conversations_output_tab_keeps_what_it_showed(cx: &mut TestAppContext) {
    let out = "a line of its output\n".repeat(400);
    let (w, view, _e) = open(cx, IMAGES, 2400.);
    let sid = attach(cx, w, &view, &history(&[("toolu_big", &out)]));
    let big = call_row(cx, &view, "toolu_big");
    super::motion_level(cx, &view, crate::motion::Level::Off);
    view.update(cx, |v, cx| {
        v.toggle(big);
        cx.notify();
    });
    settle(cx, w, 8);
    click(cx, w, &view, format!("retained-open {big}"));
    let words = |cx: &mut TestAppContext| {
        view.update(cx, |v, _| {
            let t = v.model.tabs.visible().cloned().expect("a tab");
            let f = t.file.clone().expect("a file tab");
            let w = v.file_words(t.id, &f);
            let kind = v.model.open_files.look(t.id, &f, true).version.map(|v| v.kind);
            (w.says, w.lines, kind)
        })
    };
    let (says, _, kind) = words(cx);
    assert!(says.starts_with("the model's copy"), "{says}");
    assert_eq!(kind, Some(Kind::Output));
    // Compacted: another conversation, another lineage.
    view.update(cx, |v, _| {
        let of = &mut v.model.open_files;
        let digest = serde_json::from_value(json!({"header": {"id": "conv-2"}})).expect("a digest");
        of.event(&sid, &SessionEvent::Conversation { digest }, "2026-12-12T15:00:00Z", None);
        of.history(&sid, &mut HistoryUpdate::Replace { messages: vec![json!({"role": "user", "content": "summary"})] }, None);
    });
    let (says, lines, kind) = words(cx);
    assert!(says.starts_with("retained output"), "{says}");
    assert_eq!(kind, Some(Kind::Output), "what it showed, kept by its tab");
    assert!(lines.first().is_some_and(|l| l.starts_with(crate::fileview::REPLACED)), "{lines:?}");
}

/// Shady #205 R205-01: a sizeable retained output's lines (long ones in
/// parts) are found off the UI thread, its job on a thread of its own: no
/// parted layout is built on the UI thread, cold or in Raw. Under work
/// pressure its job is refused and its tab says so, never indexed here
/// instead, nor asked again while it's shown; shown again once there's
/// room, it's asked for again and shown. Every reservation given back.
#[gpui_kit::test]
fn a_cold_outputs_lines_are_found_off_the_ui_thread(cx: &mut TestAppContext) {
    let out: String = (0..6000usize)
        .map(|i| if i.is_multiple_of(50) { format!("{}\n", "w".repeat(4500)) } else { format!("line {i} of its output\n") })
        .collect();
    let (w, view, _e) = open(cx, IMAGES, 2400.);
    attach(cx, w, &view, &history(&[("toolu_big", &out)]));
    let big = call_row(cx, &view, "toolu_big");
    super::motion_level(cx, &view, crate::motion::Level::Off);
    view.update(cx, |v, cx| {
        v.toggle(big);
        cx.notify();
    });
    settle(cx, w, 8);
    cx.executor().allow_parking();
    crate::app::jobs_on_threads(true);
    let built = crate::filetext::parted_here();
    click(cx, w, &view, format!("retained-open {big}"));
    land(cx, &view);
    settle(cx, w, 8);
    let (id, says, lines, body) = tab_words(cx, &view);
    assert_eq!(crate::filetext::parted_here(), built, "its index built on its job's thread, never the UI's");
    assert!(says.starts_with("the model's copy") && says.ends_with("· 6,000 lines"), "{says}");
    assert_eq!((lines, body.map(|b| b.1)), (Vec::<String>::new(), Some(6000)));

    // Its Raw view under work pressure, one byte short of its job's
    // scratch (its layout's estimate again): refused and said, not
    // indexed here; shown on, not asked again.
    let pressure = view.update(cx, |v, _| {
        let work = &mut v.model.open_files.wire.work;
        let room = crate::filetext::Layout::estimate_parted(out.len()) - 1;
        let held = work.held();
        work.guard(crate::work::FILE_WORK_BYTES - held - room).expect("the rest of the budget")
    });
    let refused = view.read_with(cx, |v, _| v.model.open_files.wire.work.refused);
    view.update(cx, |v, cx| {
        v.file_mode(id, FileMode::Raw);
        cx.notify();
    });
    settle(cx, w, 8);
    let (_, _, lines, body) = tab_words(cx, &view);
    assert_eq!((lines, body), (vec![INDEX_NO_ROOM.to_string()], None));
    settle(cx, w, 8);
    assert_eq!(view.read_with(cx, |v, _| v.model.open_files.wire.work.refused), refused + 1, "asked once while it's shown");
    assert_eq!(crate::filetext::parted_here(), built, "never indexed here instead");

    // Room again, and shown again: asked for, found, shown.
    back(cx, w, &view);
    drop(pressure);
    view.update(cx, |v, cx| {
        let ix = v.model.tabs.iter().position(|t| t.id == id).expect("its tab");
        v.focus_tab(ix);
        cx.notify();
    });
    settle(cx, w, 8);
    land(cx, &view);
    settle(cx, w, 8);
    crate::app::jobs_on_threads(false);
    let (_, _, lines, body) = tab_words(cx, &view);
    assert_eq!(lines, Vec::<String>::new());
    assert_eq!(body.map(|(k, n)| (k.raw, n)), Some((true, 6000)));
    assert_eq!(crate::filetext::parted_here(), built, "none on the UI thread");
    let (views, held, work) = view.read_with(cx, |v, _| {
        let of = &v.model.open_files;
        (of.views.keys().iter().map(|k| of.views.bytes_of(*k).unwrap_or(0)).sum::<usize>(), of.views.held(), of.wire.work.held())
    });
    assert_eq!((held, work), (views, 0), "every reservation given back");
}

/// R205-01, T7: an output tab's index lands only on the very version a tab
/// still asks for. Cold, it says it's being indexed, and nothing's built
/// where it's asked for. Its call's Live final lands while its History's
/// job runs: a newer version, asked for in turn; the History's job lands
/// on nothing, the Live's is shown. Its tab closed while its job runs:
/// that one lands on nothing. Every reservation and borrow given back.
#[gpui_kit::test]
fn an_outputs_index_lands_only_on_the_version_still_asked_for(cx: &mut TestAppContext) {
    let out = "a line of its output\n".repeat(400);
    let live = format!("{out}and its live tail\n");
    let (w, view, _e) = open(cx, IMAGES, 2400.);
    let sid = attach(cx, w, &view, &history(&[("toolu_big", &out)]));
    let lineage = lineage_of(cx, &view, &sid);
    let tab = output_tab(lineage.clone(), "toolu_big");
    let (id, history, now) = view.update(cx, |v, cx| {
        v.model.tabs.open_file(tab.clone(), "toolu_big (bash output)");
        let id = v.model.tabs.visible().map(|t| t.id).expect("its tab");
        let words = v.file_words(id, &tab);
        assert!(words.body.is_none(), "cold: not built where it's asked for");
        assert_eq!(words.lines, vec![INDEXING.to_string()]);
        assert!(!words.says.contains(" lines"), "{}", words.says);
        // Its job runs, the History's version borrowed.
        let started = v.file_views.started;
        v.file_pump(cx);
        assert!(v.files_busy());
        assert_eq!(v.file_views.started, started + 1);
        let history = source_of(v, &lineage, "toolu_big");
        assert_eq!(v.model.open_files.wire.store.borrowed(history), Some(1));
        // Meanwhile its Live final: a newer version, asked for in turn.
        v.model.open_files.event(&sid, &live_final("toolu_big", &live), "2026-12-12T14:02:00Z", Some(1000));
        let now = source_of(v, &lineage, "toolu_big");
        assert_ne!(now, history, "a new version, never the old token");
        assert_eq!(v.file_words(id, &tab).lines, vec![INDEXING.to_string()]);
        // The frame: the History no tab holds is let go of (its borrow
        // keeps its text till its job lands), its reservation with it.
        v.files_frame(cx);
        let views = &v.model.open_files.views;
        assert!(!views.building(ViewKey { source: history, raw: false }), "no longer asked for");
        assert!(views.building(ViewKey { source: now, raw: false }));
        (id, history, now)
    });
    settle(cx, w, 8);
    let (_, says, lines, body) = tab_words(cx, &view);
    let key = ViewKey { source: now, raw: false };
    assert!(says.starts_with("final result as the daemon reported it"), "{says}");
    assert_eq!((lines, body), (Vec::<String>::new(), Some((key, 401))), "the Live's, shown");
    let held = |cx: &mut TestAppContext, v: SourceId| {
        view.read_with(cx, |v2, _| {
            let of = &v2.model.open_files;
            (of.views.keys(), of.views.held(), of.wire.work.held(), of.wire.store.borrowed(v).unwrap_or(0), v2.files_busy())
        })
    };
    let bytes = view.read_with(cx, |v, _| v.model.open_files.views.bytes_of(key).expect("held"));
    assert_eq!(held(cx, history), (vec![key], bytes, 0, 0, false), "the History's landed on nothing");

    // Closed while its Raw view's job runs: it lands on nothing.
    view.update(cx, |v, cx| {
        v.file_mode(id, FileMode::Raw);
        let raw = FileTab { mode: FileMode::Raw, ..tab.clone() };
        assert_eq!(v.file_words(id, &raw).lines, vec![INDEXING.to_string()]);
        v.file_pump(cx);
        assert!(v.files_busy());
        let ix = v.model.tabs.iter().position(|t| t.id == id).expect("its tab");
        v.close_tab(ix);
        v.files_frame(cx);
        assert!(!v.model.open_files.views.building(ViewKey { source: now, raw: true }), "its tab closed: not asked for");
    });
    settle(cx, w, 8);
    assert_eq!(held(cx, now), (vec![], 0, 0, 0, false), "nothing of it held");
}

/// R205-01 moved a file view's refusal beside the index's lines: a file's
/// version kept with no room for its view still says so, and nothing's
/// built (an output's says its own, above).
#[gpui_kit::test]
fn a_files_view_with_no_room_says_so(cx: &mut TestAppContext) {
    let content = "a line of the file\n".repeat(400);
    let mut h = history(&[]);
    let call = json!({"role": "assistant", "_synaps_at": "2026-12-12T14:01:00Z",
        "content": [{"type": "tool_use", "id": "toolu_w", "name": "write", "input": {"path": "/w/notes.txt", "content": content}}]});
    h.insert(1, call);
    h.insert(2, json!({"role": "user", "content": [{"type": "tool_result", "tool_use_id": "toolu_w", "content": "ok"}]}));
    let (w, view, _e) = open(cx, IMAGES, 2400.);
    let sid = attach(cx, w, &view, &h);
    let got = view.update(cx, |v, _| {
        v.model.open_files.views = crate::viewcache::ViewCache::with_cap(64);
        let (f, label) = v.file_tab_for(&sid, "/w/notes.txt", false, None).expect("its tab");
        v.model.tabs.open_file(f.clone(), &label);
        let id = v.model.tabs.visible().map(|t| t.id).expect("its tab");
        let words = v.file_words(id, &f);
        let kept = v.model.open_files.look(id, &f, true).version.is_some_and(|v| matches!(v.content, Content::Kept(_)));
        (kept, words.lines, words.body.is_none(), v.model.open_files.views.refused)
    });
    assert_eq!(got, (true, vec![crate::fileview::VIEW_REFUSED.to_string()], true, 1));
}

/// Shady #205 R205-02: an output tab is no file. It offers no Changes,
/// and asked for them it stays as it is (a missing output's tab keeps its
/// receipt's words). Its History, then its call's Live final: the tab
/// shows the Live and its caption, never a change of a file (no banner,
/// no diff asked for, no marks), whether or not something else still
/// holds the History.
#[gpui_kit::test]
fn an_output_tab_has_no_file_changes(cx: &mut TestAppContext) {
    let out = "a line of its output\n".repeat(400);
    let live = format!("{out}and its live tail\n");
    let (w, view, _e) = open(cx, IMAGES, 2400.);
    let sid = attach(cx, w, &view, &history(&[("toolu_a", &out), ("toolu_b", &out)]));
    let lineage = lineage_of(cx, &view, &sid);
    let rows = ["toolu_a", "toolu_b"].map(|t| call_row(cx, &view, t));
    super::motion_level(cx, &view, crate::motion::Level::Off);
    view.update(cx, |v, cx| {
        for id in rows {
            v.toggle(id);
        }
        cx.notify();
    });
    settle(cx, w, 8);
    for (seq, (row, call, holder)) in [(rows[0], "toolu_a", false), (rows[1], "toolu_b", true)].into_iter().enumerate() {
        click(cx, w, &view, format!("retained-open {row}"));
        assert!(drawn(cx, w, "file-mode Source".into()));
        assert!(!drawn(cx, w, "file-mode Changes".into()), "{call}: no Changes");
        let (id, says, ..) = tab_words(cx, &view);
        assert!(says.starts_with("the model's copy"), "{says}");
        let mode = view.update(cx, |v, cx| {
            v.file_mode(id, FileMode::Changes);
            cx.notify();
            v.model.tabs.visible().and_then(|t| t.file.as_ref().map(|f| f.mode))
        });
        assert_eq!(mode, Some(FileMode::Source), "{call}: Changes refused");
        // Its Live final, the History held by another (a job) or not.
        let held = view.update(cx, |v, cx| {
            let history = source_of(v, &lineage, call);
            let held = holder.then(|| v.model.open_files.wire.store.borrow(history).map(|_| history)).flatten();
            v.model.open_files.event(&sid, &live_final(call, &live), "2026-12-12T14:02:00Z", Some(1000 + seq as u64));
            cx.notify();
            held
        });
        settle(cx, w, 8);
        let (id, says, lines, body) = tab_words(cx, &view);
        assert!(says.starts_with("final result as the daemon reported it"), "{call}: {says}");
        assert_eq!((lines, body.map(|b| b.1)), (Vec::<String>::new(), Some(401)), "{call}: no change of a file");
        let (change, extras, jobs, marks) = view.update(cx, |v, _| {
            let t = v.model.tabs.visible().cloned().expect("a tab");
            let f = t.file.clone().expect("a file tab");
            let words = v.file_words(id, &f);
            let busy = usize::from(v.files_busy());
            let of = &mut v.model.open_files;
            let change = of.look(id, &f, true).change.is_some();
            (change, of.views.extras(), of.wire.work.queued() + busy, words.marks.is_some())
        });
        assert_eq!((change, extras, jobs, marks), (false, 0, 0, false), "{call}: no change, no diff, no marks");
        if let Some(h) = held {
            view.update(cx, |v, _| v.model.open_files.wire.store.give_back(h));
        }
        back(cx, w, &view);
    }
    // A call kept nothing of: Changes refused, its receipt's words kept.
    let words = view.update(cx, |v, _| {
        let f = output_tab(lineage.clone(), "toolu_gone");
        v.model.tabs.open_file(f, "toolu_gone (bash output)");
        let id = v.model.tabs.visible().map(|t| t.id).expect("its tab");
        v.file_mode(id, FileMode::Changes);
        let f = v.model.tabs.visible().and_then(|t| t.file.clone()).expect("a file tab");
        let w = v.file_words(id, &f);
        (f.mode, w.says, w.lines, w.walk.is_none())
    });
    assert_eq!(words, (FileMode::Source, String::new(), vec![OUTPUT_NOT_KEPT.to_string()], true));
}

/// Shady #205 R205-03: a small final's click copies its row's result
/// only once it's admitted, and only once: counted at the click, the
/// heap of the thread it runs on. Refused (the outputs' budget pinned
/// full), it copies nothing and its tab says so; another click once
/// there's room copies it, once; clicked again (it's retained), nothing.
#[gpui_kit::test]
fn a_small_finals_click_copies_only_what_is_admitted(cx: &mut TestAppContext) {
    crate::heap::mine();
    // Its row holds all of it (4 KiB at most), its well is cut.
    let small = "a short line\n".repeat(300);
    let len = small.len() as isize;
    let (w, view, _e) = open(cx, IMAGES, 2400.);
    let sid = attach(cx, w, &view, &history(&[("toolu_small", &small)]));
    let lineage = lineage_of(cx, &view, &sid);
    let sm = call_row(cx, &view, "toolu_small");
    super::motion_level(cx, &view, crate::motion::Level::Off);
    view.update(cx, |v, cx| {
        v.toggle(sm);
        cx.notify();
    });
    settle(cx, w, 8);
    // The outputs' budget pinned full (a tab holds all of it).
    let pin = view.update(cx, |v, _| {
        let store = &mut v.model.open_files.wire.store;
        let pin = store.hold_output("".into(), OUTPUT_BYTES, &lineage);
        assert!(store.open(pin, false));
        pin
    });
    click(cx, w, &view, format!("retained-open {sm}"));
    let form = |cx: &mut TestAppContext| view.read_with(cx, |v, _| v.model.open_files.wire.output(&lineage, "toolu_small").map(|o| o.form));
    assert_eq!(form(cx), None);
    assert_eq!(tab_words(cx, &view).2, vec![OUTPUT_REFUSED.to_string()]);
    // The click's handler, its tab on screen: what it copies.
    let copy = |cx: &mut TestAppContext| view.update(cx, |v, cx| crate::heap::rise(|| v.open_output(sm, false, cx)));
    let (opened, refused) = copy(cx);
    assert!(opened);
    assert_eq!(form(cx), None, "refused again");
    view.update(cx, |v, _| v.model.open_files.wire.store.close(pin, false));
    let (opened, first) = copy(cx);
    assert!(opened);
    assert_eq!(form(cx), Some(Form::Row), "room again: another click copies it");
    let (opened, again) = copy(cx);
    assert!(opened);
    println!("MEASURE a small final's click ({len} bytes): refused {refused}, admitted {first}, again {again}");
    assert!(refused < len / 2, "refused: no copy ({refused})");
    assert!(first >= len && first < 2 * len, "admitted: one copy ({first})");
    assert!(again < len / 2, "retained: no copy ({again})");
    assert_eq!(form(cx), Some(Form::Row));
}

/// O1b-3b (§6, §8, T8): a retained output's caption offers its info card,
/// opened and closed there, a plain line each: its source, what became of
/// its live result, how its call ended, its extent and the bytes received
/// and kept, from its entry and its receipt (nothing hashed, nothing
/// indexed on the UI thread for it). A call open when the daemon dropped
/// events says so once its History comes. A Live final cancelled with its
/// output: its caption says so, and its source says what it can't show in
/// a tooltip, on the caption and on the card.
#[gpui_kit::test]
fn an_outputs_info_card_says_what_is_known(cx: &mut TestAppContext) {
    let out = "a line of its output\n".repeat(400);
    let (w, view, _e) = open(cx, IMAGES, 2400.);
    let sid = attach(cx, w, &view, &history(&[("toolu_a", &out)]));
    let lineage = lineage_of(cx, &view, &sid);
    let row = call_row(cx, &view, "toolu_a");
    super::motion_level(cx, &view, crate::motion::Level::Off);
    view.update(cx, |v, cx| {
        v.toggle(row);
        cx.notify();
    });
    settle(cx, w, 8);
    click(cx, w, &view, format!("retained-open {row}"));
    assert!(drawn(cx, w, "file-info".into()), "its caption offers its card");
    assert!(!drawn(cx, w, "output-card".into()) && !drawn(cx, w, "file-info on".into()), "closed until asked for");
    let card = |cx: &mut TestAppContext| -> OutputCard {
        view.update(cx, |v, _| {
            let t = v.model.tabs.visible().cloned().expect("a tab");
            let f = t.file.clone().expect("a file tab");
            v.file_words(t.id, &f).card.expect("its card")
        })
    };
    let (hashed, parted) = (hashed_here(), crate::filetext::parted_here());
    press(cx, w, "file-info", MouseButton::Left, Modifiers::default());
    assert!(drawn(cx, w, "file-info on".into()), "on, as a mode is");
    for key in ["Source", "Outcome", "Extent", "Received", "Kept"] {
        assert!(drawn(cx, w, format!("output-card {key}")), "{key}");
    }
    // Never heard live (an attach's): nothing said of its live result.
    let c = card(cx);
    let bytes = crate::wirefiles::grouped(out.len() as u64);
    let want = [
        ("Source", "the model's copy".to_string()),
        ("Outcome", OUTCOME_UNRECOGNIZED.to_string()),
        ("Extent", format!("{bytes} bytes retained · original extent unknown")),
        ("Received", format!("{bytes} bytes")),
        ("Kept", format!("all {bytes} bytes")),
    ];
    assert_eq!((c.facts.as_slice(), c.tip), (&want[..], None), "the model's copy: no tooltip");
    assert_eq!((hashed_here(), crate::filetext::parted_here()), (hashed, parted), "nothing hashed or indexed here for it");
    press(cx, w, "file-info", MouseButton::Left, Modifiers::default());
    assert!(!drawn(cx, w, "output-card".into()) && !drawn(cx, w, "file-info on".into()), "closed again");
    back(cx, w, &view);

    // A call open when the daemon dropped events (its live final never
    // came, T8), and one heard start after: only the first says so.
    let (attach_seq, _) = attachment(cx, &view);
    let heard = |cx: &mut TestAppContext, seq: u64, ev: SessionEvent| {
        view.update(cx, |v, cx| {
            v.apply_batch(vec![Event::session(attach_seq, sid.clone(), seq, ev, std::sync::Arc::new(Value::Null))], cx)
        });
        cx.run_until_parked();
    };
    let start = |id: &str| SessionEvent::Stream { event: StreamEvent::Llm(LlmEvent::ToolStarted { tool_id: id.into() }) };
    heard(cx, 2000, start("toolu_g"));
    heard(cx, 2001, SessionEvent::SystemNotice { text: "event stream lagged; 12 dropped".into() });
    heard(cx, 2002, start("toolu_n"));
    let appended: Vec<Value> = history(&[("toolu_g", &out), ("toolu_n", &out)]).into_iter().skip(1).collect();
    view.update(cx, |v, _| {
        let base_len = v.model.open_files.wire.folded(&lineage).expect("folded") as usize;
        v.model.open_files.history(&sid, &mut HistoryUpdate::Append { base_len, messages: appended }, None);
    });
    let live_words = |cx: &mut TestAppContext, call: &str| {
        view.update(cx, |v, cx| {
            v.model.tabs.open_file(output_tab(lineage.clone(), call), &format!("{call} (bash output)"));
            cx.notify();
        });
        settle(cx, w, 8);
        card(cx).facts.into_iter().find(|(k, _)| *k == "Live result").map(|(_, f)| f)
    };
    assert_eq!(live_words(cx, "toolu_g"), Some(format!("{LIVE_UNAVAILABLE} · {LIVE_GAP}")), "open at the gap");
    assert_eq!(live_words(cx, "toolu_n"), Some(LIVE_UNAVAILABLE.into()), "heard start after it");
    assert_eq!(view.read_with(cx, |v, _| v.model.open_files.wire.heard.len()), 0, "each let go when its History came");

    // A Live final, cancelled with its output: its caption, its tooltip.
    let partial =
        format!("{}\n\n[Canceled by user before the tool finished; the output above is partial.]", "a partial line\n".repeat(400));
    view.update(cx, |v, cx| {
        v.model.open_files.event(&sid, &live_final("toolu_c", &partial), "2026-12-12T14:02:00Z", Some(3000));
        v.model.tabs.open_file(output_tab(lineage.clone(), "toolu_c"), "toolu_c (bash output)");
        cx.notify();
    });
    settle(cx, w, 8);
    let (_, says, ..) = tab_words(cx, &view);
    assert!(says.starts_with(&format!("final result as the daemon reported it · {CANCELLED_OUTPUT} · ")), "{says}");
    let c = card(cx);
    assert_eq!(c.tip, Some(crate::wirefiles::LIVE_TIP));
    assert_eq!(c.facts.iter().find(|(k, _)| *k == "Outcome").map(|(_, f)| f.as_str()), Some(CANCELLED_OUTPUT));
    assert!(c.facts.iter().all(|(k, _)| *k != "Live result"), "Live: nothing to say of it");
    let hover = |cx: &mut TestAppContext, sel: &str, tip: &str| {
        let at = VisualTestContext::from_window(w, cx).debug_bounds(String::leak(sel.to_string())).expect("drawn").center();
        super::blocks_ui_tests::mouse(cx, w, at, "move");
        super::wait(cx, w, &view, 800);
        super::blocks_ui_tests::mouse(cx, w, at, "move");
        assert!(drawn(cx, w, tip.into()), "{sel}: its tooltip");
    };
    hover(cx, "file-says", "file-says-tip");
    press(cx, w, "file-info", MouseButton::Left, Modifiers::default());
    hover(cx, "output-card Source", "output-card-tip");
}
