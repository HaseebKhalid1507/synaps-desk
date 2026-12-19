//! Documents in the window (P2b, DESIGN §5, §3.4, §7.8): a chip for every
//! document under its message or its call, as images sit; a click opens
//! one in the file tab, Ctrl/Cmd or a middle click in a tab of its own; a
//! text document shows its text, `attachment · sent 14:00`; a PDF gets
//! the info card, never a text view.

use gpui_kit::{
    AnyWindowHandle, Entity, Modifiers, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, TestAppContext, VisualTestContext,
};
use serde_json::{Value, json};

use super::answer_tests::attachment;
use super::images_ui_tests::{bounds, open};
use super::settle;
use crate::app::AppView;
use crate::demo::IMAGES;
use crate::tabs::{Kind, Target};

fn b64(bytes: &[u8]) -> String {
    const A: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::new();
    for c in bytes.chunks(3) {
        let v = (u32::from(c[0]) << 16) | (u32::from(*c.get(1).unwrap_or(&0)) << 8) | u32::from(*c.get(2).unwrap_or(&0));
        for k in 0..4 {
            out.push(if k <= c.len() { A[((v >> (18 - 6 * k)) & 63) as usize] as char } else { '=' });
        }
    }
    out
}

/// A user message with a text document and a PDF (sent 14:00), and a
/// call whose result carries a text document.
fn history() -> Vec<Value> {
    let pdf = b64(b"%PDF-1.7\n%\xe2\xe3\xcf\xd3\n1 0 obj\n<< >>\nendobj\n");
    vec![
        json!({"role": "user", "_synaps_at": "2026-12-12T14:00:00Z", "content": [
            {"type": "text", "text": "read these"},
            {"type": "document", "title": "notes.txt", "source": {"type": "text", "media_type": "text/plain", "data": "one\ntwo\nthree\n"}},
            {"type": "document", "title": "spec.pdf", "source": {"type": "base64", "media_type": "application/pdf", "data": pdf}},
        ]}),
        json!({"role": "assistant", "_synaps_at": "2026-12-12T14:01:00Z", "content": [
            {"type": "tool_use", "id": "toolu_doc", "name": "fetch_report", "input": {}},
        ]}),
        json!({"role": "user", "_synaps_at": "2026-12-12T14:01:00Z", "content": [
            {"type": "tool_result", "tool_use_id": "toolu_doc", "content": [
                {"type": "text", "text": "fetched"},
                {"type": "document", "title": "report.txt", "source": {"type": "text", "media_type": "text/plain", "data": "all good\n"}},
            ]},
        ]}),
    ]
}

type Window = (AnyWindowHandle, Entity<AppView>, async_channel::Receiver<synaps_client::Event>);

/// The images demo with [`history`] in place of its own.
fn docs(cx: &mut TestAppContext) -> Window {
    let (w, view, e) = open(cx, IMAGES, 2400.);
    let (seq, sid) = attachment(cx, &view);
    view.update(cx, |v, cx| {
        let update = synaps_client::HistoryUpdate::Replace { messages: history() };
        v.apply_batch(vec![synaps_client::Event::History { attach_seq: seq, session_id: sid, seq: 0, update, hashed: None }], cx);
    });
    cx.run_until_parked();
    settle(cx, w, 8);
    (w, view, e)
}

/// The rows with chips: each row's id and its chips' names.
fn chip_rows(cx: &mut TestAppContext, view: &Entity<AppView>) -> Vec<(u64, Vec<String>)> {
    view.read_with(cx, |v, _| {
        v.model.lives[v.panes.cur.live]
            .transcript
            .items()
            .iter()
            .filter_map(|i| Some((i.id, i.docs.as_deref()?.iter().map(|c| c.name().to_string()).collect())))
            .collect()
    })
}

/// The session's tab on screen again.
fn back(cx: &mut TestAppContext, w: AnyWindowHandle, view: &Entity<AppView>) {
    view.update(cx, |v, cx| {
        let ix = v.model.tabs.iter().position(|t| t.kind == Kind::Session && t.session.as_deref() == Some(IMAGES)).unwrap();
        v.focus_tab(ix);
        cx.notify();
    });
    cx.run_until_parked();
    settle(cx, w, 8);
}

pub(super) fn press(cx: &mut TestAppContext, w: AnyWindowHandle, sel: &str, button: MouseButton, modifiers: Modifiers) {
    let position = bounds(cx, w, sel.into()).unwrap_or_else(|| panic!("{sel} drawn")).center();
    let mut vcx = VisualTestContext::from_window(w, cx);
    vcx.simulate_event(MouseMoveEvent { position, pressed_button: None, modifiers });
    vcx.simulate_event(MouseDownEvent { button, position, modifiers, click_count: 1, first_mouse: false });
    vcx.simulate_event(MouseUpEvent { button, position, modifiers, click_count: 1 });
    vcx.run_until_parked();
    settle(cx, w, 8);
}

/// Every file tab: its name, whether it's a document's, and whether it's
/// a tab of its own.
fn tabs(cx: &mut TestAppContext, view: &Entity<AppView>) -> Vec<(String, bool, bool)> {
    view.read_with(cx, |v, _| {
        v.model
            .tabs
            .iter()
            .filter_map(|t| t.file.as_ref())
            .map(|f| (f.raw.to_string(), matches!(f.target, Target::Doc(_)), f.own))
            .collect()
    })
}

/// The tab on screen's caption words.
fn says(cx: &mut TestAppContext, view: &Entity<AppView>) -> String {
    view.update(cx, |v, _| {
        let t = v.model.tabs.visible().cloned().expect("a tab");
        let f = t.file.expect("a file tab");
        v.file_words(t.id, &f).says
    })
}

#[gpui_kit::test]
fn a_chip_for_every_document_under_its_message_and_its_call(cx: &mut TestAppContext) {
    let (w, view, _e) = docs(cx);
    let rows = chip_rows(cx, &view);
    assert_eq!(rows.iter().map(|(_, n)| n.clone()).collect::<Vec<_>>(), [vec!["notes.txt", "spec.pdf"], vec!["report.txt"]]);
    for (id, names) in &rows {
        for n in 0..names.len() {
            assert!(bounds(cx, w, format!("doc-chip {id} {n}")).is_some(), "row {id}'s chip {n} drawn");
        }
    }
}

#[gpui_kit::test]
fn a_chip_opens_its_document_and_ctrl_or_middle_a_tab_of_its_own(cx: &mut TestAppContext) {
    let (w, view, _e) = docs(cx);
    let user = chip_rows(cx, &view)[0].0;
    let tool = chip_rows(cx, &view)[1].0;
    // A click: the reusable file tab, its text.
    press(cx, w, &format!("doc-chip {user} 0"), MouseButton::Left, Modifiers::none());
    assert_eq!(tabs(cx, &view), [("notes.txt".to_string(), true, false)]);
    assert!(says(cx, &view).starts_with("attachment · sent "), "{}", says(cx, &view));
    assert!(bounds(cx, w, "file-line 1".into()).is_some(), "its text's first line");
    assert!(bounds(cx, w, "doc-card".into()).is_none());
    // Its text is the file: the opener's Open outside (#185).
    assert!(bounds(cx, w, "file-open Open outside".into()).is_some(), "a text document opens outside");
    // A click on another: the same tab, now that one.
    back(cx, w, &view);
    press(cx, w, &format!("doc-chip {tool} 0"), MouseButton::Left, Modifiers::none());
    assert_eq!(tabs(cx, &view), [("report.txt".to_string(), true, false)]);
    // Ctrl/Cmd: a tab of its own.
    back(cx, w, &view);
    let ctrl = cx.update(|cx| Modifiers::secondary_key(cx));
    press(cx, w, &format!("doc-chip {user} 0"), MouseButton::Left, ctrl);
    assert_eq!(tabs(cx, &view), [("report.txt".to_string(), true, false), ("notes.txt".to_string(), true, true)]);
    // Middle: a tab of its own, as well.
    back(cx, w, &view);
    press(cx, w, &format!("doc-chip {user} 1"), MouseButton::Middle, Modifiers::none());
    let t = tabs(cx, &view);
    assert_eq!(t.len(), 3);
    assert_eq!(t[2], ("spec.pdf".to_string(), true, true));
}

#[gpui_kit::test]
fn a_pdf_gets_the_info_card_never_a_text_view(cx: &mut TestAppContext) {
    let (w, view, _e) = docs(cx);
    let user = chip_rows(cx, &view)[0].0;
    press(cx, w, &format!("doc-chip {user} 1"), MouseButton::Left, Modifiers::none());
    assert_eq!(tabs(cx, &view), [("spec.pdf".to_string(), true, false)]);
    assert!(bounds(cx, w, "doc-card".into()).is_some(), "its info card");
    assert!(bounds(cx, w, "file-open Open outside".into()).is_none(), "a PDF's bytes aren't kept: no open yet");
    assert!(bounds(cx, w, "doc-card why".into()).is_some());
    assert!(bounds(cx, w, "file-line 1".into()).is_none(), "no text view");
    let tab = view.read_with(cx, |v, _| v.model.tabs.visible().map(|t| t.id).unwrap());
    assert!(bounds(cx, w, format!("file-rows {tab}")).is_none(), "no rows");
    // Its words: its kind from its bytes, why no preview.
    let (look, words) = view.update(cx, |v, _| {
        let t = v.model.tabs.visible().cloned().unwrap();
        let f = t.file.unwrap();
        let look = v.model.open_files.look(t.id, &f, true);
        let words = v.file_words(t.id, &f);
        (look, words)
    });
    assert_eq!(look.version, None, "no version: nothing for a text view");
    assert!(words.body.is_none(), "no text to draw");
    let d = look.doc.expect("the document");
    assert_eq!(d.chip.kind, synaps_client::transcript::docs::DocKind::Pdf);
    // Copy name: its name, never a path.
    press(cx, w, "doc-copy-name", MouseButton::Left, Modifiers::none());
    assert_eq!(cx.read_from_clipboard().and_then(|c| c.text()).as_deref(), Some("spec.pdf"));
}

/// P3b-1b (`p3b-source.md` §4, §5): a wire PDF folded with its history is
/// held and checked off the UI thread with no other action; a lend let go
/// of after its row went wakes the window, whose sweep lets it go and
/// whose document says so, with no other action either.
#[gpui_kit::test]
fn a_pdf_is_checked_off_the_ui_thread_and_its_last_release_swept(cx: &mut TestAppContext) {
    use crate::wirefiles::PdfState;
    let (_w, view, _e) = docs(cx);
    let h = history();
    let key = synaps_client::transcript::docs::chips(h[0]["content"].as_array().unwrap(), 0)[1].key;
    let state = |cx: &mut TestAppContext| {
        view.read_with(cx, |v, _| {
            let of = &v.model.open_files;
            of.wire.doc(&of.lineage(IMAGES).expect("folded"), &key).and_then(|d| d.pdf)
        })
    };
    let Some(PdfState::Valid(id)) = state(cx) else { panic!("checked: {:?}", state(cx)) };
    let lend = view.update(cx, |v, _| {
        let store = &mut v.model.open_files.wire.store;
        let lend = store.lend_pdf(id).expect("held");
        store.drop_row(id);
        lend
    });
    cx.run_until_parked();
    assert!(view.read_with(cx, |v, _| v.model.open_files.wire.store.contains(id)), "lent: kept");
    drop(lend);
    cx.run_until_parked();
    assert!(!view.read_with(cx, |v, _| v.model.open_files.wire.store.contains(id)), "swept on its release");
    assert_eq!(state(cx), Some(PdfState::Evicted));
}

/// P3b-1b slice 2b (`p3b-source.md` §7): the history replaced, not
/// proven (no hashes), a PDF's copy is checked off the UI thread against
/// what it holds, with no other action; the same bytes keep its source,
/// and the copy's charge goes back.
#[gpui_kit::test]
fn a_replaced_pdfs_copy_is_checked_off_the_ui_thread(cx: &mut TestAppContext) {
    use crate::wirefiles::PdfState;
    let (_w, view, _e) = docs(cx);
    let h = history();
    let key = synaps_client::transcript::docs::chips(h[0]["content"].as_array().unwrap(), 0)[1].key;
    let state = |cx: &mut TestAppContext| {
        view.read_with(cx, |v, _| {
            let of = &v.model.open_files;
            of.wire.doc(&of.lineage(IMAGES).expect("folded"), &key).and_then(|d| d.pdf)
        })
    };
    let Some(PdfState::Valid(id)) = state(cx) else { panic!("checked: {:?}", state(cx)) };
    let (seq, sid) = attachment(cx, &view);
    let during = view.update(cx, |v, cx| {
        let update = synaps_client::HistoryUpdate::Replace { messages: history() };
        v.apply_batch(vec![synaps_client::Event::History { attach_seq: seq, session_id: sid, seq: 0, update, hashed: None }], cx);
        let of = &v.model.open_files;
        of.wire.doc(&of.lineage(IMAGES).expect("folded"), &key).and_then(|d| d.pdf)
    });
    assert!(matches!(during, Some(PdfState::Checking { old: Some(o), .. }) if o == id), "being checked: {during:?}");
    cx.run_until_parked();
    assert_eq!(state(cx), Some(PdfState::Valid(id)), "the same bytes: its source kept");
    assert_eq!(view.read_with(cx, |v, _| v.model.open_files.wire.work.held()), 0, "the copy's charge back");
}

/// P3b-1c (`p3b-source.md` §5, §6): a valid PDF's tab, drawn, opens its
/// document through the window's own service with no other action, its
/// answer taken on the service's wake; its tab closed, its source's Close
/// is posted; its row gone while lent, its release sweeps it, posts its
/// Gone, and the window draws again (Shady #209: a PDF state's change
/// redraws).
#[cfg(all(feature = "pdf", target_os = "linux"))]
#[gpui_kit::test]
fn a_pdf_tab_opens_its_document_and_its_close_and_gone_follow(cx: &mut TestAppContext) {
    use std::cell::{Cell, RefCell};
    use std::rc::Rc;
    use std::sync::mpsc;
    use std::time::{Duration, Instant};

    use crate::pdf_host::{Budget, Job, Reaper, Retire, Service};
    use crate::wirefiles::{FILE_PAYLOAD_MAX, FILE_SOURCE_BYTES, SourceStore};
    let (w, view, _e) = open(cx, IMAGES, 2400.);
    // Its supervisor answers from a thread of its own.
    cx.executor().allow_parking();
    // Its service, held in a job from its start until the test says go.
    let gate: Rc<RefCell<Option<mpsc::Sender<()>>>> = Rc::default();
    let g = gate.clone();
    view.update(cx, |v, _| {
        // Orphans aren't kept: a source whose row and tabs go, goes.
        v.model.open_files.wire.store = SourceStore::with_caps(FILE_SOURCE_BYTES, 0, FILE_PAYLOAD_MAX);
        v.file_views.releases = false;
        v.file_views.pdfs = crate::pdf_window::Pdfs::with_start(move |work| {
            let cfg = crate::pdf_test_roles::config("fake:ok");
            let budget = || Budget::new(1 << 40);
            let svc = Service::start_with(cfg, Duration::from_secs(60), Reaper::new(Duration::from_secs(2)), budget(), budget(), work)?;
            let (go, wait) = mpsc::channel();
            let (held, there) = mpsc::channel();
            svc.send(Job::Hold { held, go: wait });
            there.recv_timeout(Duration::from_secs(10)).expect("held");
            *g.borrow_mut() = Some(go);
            Ok(svc)
        });
    });
    let (seq, sid) = attachment(cx, &view);
    view.update(cx, |v, cx| {
        let update = synaps_client::HistoryUpdate::Replace { messages: history() };
        v.apply_batch(vec![synaps_client::Event::History { attach_seq: seq, session_id: sid, seq: 0, update, hashed: None }], cx);
    });
    cx.run_until_parked();
    settle(cx, w, 8);
    // The window's notifications, counted.
    let told = Rc::new(Cell::new(0));
    let t2 = told.clone();
    cx.update(|cx| cx.observe(&view, move |_, _| t2.set(t2.get() + 1)).detach());
    // The chip pressed, and one frame: the tab drawn asks at once.
    let user = chip_rows(cx, &view)[0].0;
    let position = bounds(cx, w, format!("doc-chip {user} 1")).expect("its chip").center();
    {
        let mut vcx = VisualTestContext::from_window(w, cx);
        let modifiers = Modifiers::none();
        vcx.simulate_event(MouseMoveEvent { position, pressed_button: None, modifiers });
        vcx.simulate_event(MouseDownEvent { button: MouseButton::Left, position, modifiers, click_count: 1, first_mouse: false });
        vcx.simulate_event(MouseUpEvent { button: MouseButton::Left, position, modifiers, click_count: 1 });
    }
    cx.run_until_parked();
    settle(cx, w, 1);
    let tab = view.read_with(cx, |v, _| v.model.tabs.visible().map(|t| t.id).unwrap());
    assert!(view.read_with(cx, |v, _| v.file_views.pdfs.view(tab).is_some()), "its viewer, from the frame that drew it");
    assert_eq!(view.read_with(cx, |v, _| v.file_views.pdfs.outstanding()), 1, "its Open sent");
    cx.run_until_parked();
    assert!(view.read_with(cx, |v, _| v.file_views.pdfs.doc(tab).is_none()), "held: not yet answered");
    // Answered: taken on the service's wake, and the window told.
    let before = told.get();
    gate.borrow_mut().take().expect("started").send(()).unwrap();
    let until = Instant::now() + Duration::from_secs(30);
    while view.read_with(cx, |v, _| v.file_views.pdfs.doc(tab).is_none()) {
        assert!(Instant::now() < until, "never answered");
        std::thread::sleep(Duration::from_millis(5));
        cx.run_until_parked();
    }
    assert!(told.get() > before, "its answer drew the window again");
    settle(cx, w, 8);
    let sizes = view.read_with(cx, |v, _| v.file_views.pdfs.doc(tab).unwrap().as_ref().map(|d| d.sizes.clone()).ok());
    assert_eq!(sizes, Some(vec![(612.0, 792.0)]));
    let (id, t) = view.read_with(cx, |v, _| {
        let of = &v.model.open_files;
        let id = of.pdf_source(tab).expect("its source held");
        (id, (of.wire.store.token(id).expect("a token").0, 1))
    });
    let hold = |cx: &mut TestAppContext| {
        let (go, wait) = mpsc::channel();
        let (held, there) = mpsc::channel();
        view.read_with(cx, |v, _| v.file_views.pdfs.service().unwrap().send(Job::Hold { held, go: wait }));
        there.recv_timeout(Duration::from_secs(10)).expect("held");
        go
    };
    let posted = |cx: &mut TestAppContext| view.read_with(cx, |v, _| v.file_views.pdfs.service().unwrap().posted(t));
    assert_eq!(view.read_with(cx, |v, _| v.file_views.pdfs.service().unwrap().reaches(t)), 1);
    // Its tab closed: its Close.
    let go = hold(cx);
    view.update(cx, |v, cx| {
        let ix = v.model.tabs.iter().position(|x| x.id == tab).expect("its tab");
        v.close_tab(ix);
        cx.notify();
    });
    settle(cx, w, 8);
    assert_eq!(posted(cx), Some(Retire { close: true, ..Retire::default() }));
    go.send(()).unwrap();
    // Its row gone while lent: kept, and nothing said.
    let lend = view.update(cx, |v, _| {
        let store = &mut v.model.open_files.wire.store;
        let lend = store.lend_pdf(id).expect("held");
        store.drop_row(id);
        lend
    });
    cx.run_until_parked();
    assert!(view.read_with(cx, |v, _| v.model.open_files.wire.store.contains(id)), "lent: kept");
    let before = told.get();
    cx.run_until_parked();
    assert_eq!(told.get(), before, "quiet");
    // Released: swept, its Gone, and the window told.
    let go = hold(cx);
    drop(lend);
    cx.run_until_parked();
    assert!(!view.read_with(cx, |v, _| v.model.open_files.wire.store.contains(id)), "swept on its release");
    assert_eq!(posted(cx), Some(Retire { gone: true, ..Retire::default() }));
    assert!(told.get() > before, "its death drew the window again");
    go.send(()).unwrap();
}

/// R222-01, through the window's own listener: a valid PDF's tab, drawn
/// while the window's table is full of jobs whose views closed, waits;
/// when those jobs end (unrun, no answer kept), the service's wake draws
/// the window again, which sends its Open, with no other input and no
/// frame of the test's.
#[cfg(all(feature = "pdf", target_os = "linux"))]
#[gpui_kit::test]
fn a_pdf_tab_waiting_on_a_full_table_is_drawn_again_when_closed_work_ends(cx: &mut TestAppContext) {
    use std::cell::{Cell, RefCell};
    use std::rc::Rc;
    use std::sync::mpsc;
    use std::time::{Duration, Instant};

    use crate::pdf_host::{Budget, Job, Reaper, Service};
    use crate::pdf_jobs::PDF_JOBS_MAX;
    use crate::wirefiles::PdfState;
    let (w, view, _e) = open(cx, IMAGES, 2400.);
    cx.executor().allow_parking();
    // Its service, held from its start until the test says go.
    let gate: Rc<RefCell<Option<mpsc::Sender<()>>>> = Rc::default();
    let g = gate.clone();
    view.update(cx, |v, _| {
        v.file_views.pdfs = crate::pdf_window::Pdfs::with_start(move |work| {
            let cfg = crate::pdf_test_roles::config("fake:ok");
            let budget = || Budget::new(1 << 40);
            let svc = Service::start_with(cfg, Duration::from_secs(60), Reaper::new(Duration::from_secs(2)), budget(), budget(), work)?;
            let (go, wait) = mpsc::channel();
            let (held, there) = mpsc::channel();
            svc.send(Job::Hold { held, go: wait });
            there.recv_timeout(Duration::from_secs(10)).expect("held");
            *g.borrow_mut() = Some(go);
            Ok(svc)
        });
    });
    let (seq, sid) = attachment(cx, &view);
    view.update(cx, |v, cx| {
        let update = synaps_client::HistoryUpdate::Replace { messages: history() };
        v.apply_batch(vec![synaps_client::Event::History { attach_seq: seq, session_id: sid, seq: 0, update, hashed: None }], cx);
    });
    cx.run_until_parked();
    settle(cx, w, 8);
    let h = history();
    let key = synaps_client::transcript::docs::chips(h[0]["content"].as_array().unwrap(), 0)[1].key;
    let id = view.read_with(cx, |v, _| {
        let of = &v.model.open_files;
        match of.wire.doc(&of.lineage(IMAGES).expect("folded"), &key).and_then(|d| d.pdf) {
            Some(PdfState::Valid(id)) => id,
            other => panic!("checked: {other:?}"),
        }
    });
    // The table filled by views of tabs the window doesn't have: its next
    // frame closes them, their jobs still held, every slot theirs.
    view.update(cx, |v, cx| {
        let of = &mut v.model.open_files;
        for t in 0..PDF_JOBS_MAX as u64 {
            v.file_views.pdfs.show((1 << 40) | t, id, &mut of.wire.store, &of.wire.work);
        }
        cx.notify();
    });
    cx.run_until_parked();
    let pdfs = |cx: &mut TestAppContext| view.read_with(cx, |v, _| (v.file_views.pdfs.outstanding(), v.file_views.pdfs.views()));
    assert_eq!(pdfs(cx), (PDF_JOBS_MAX, 0), "closed, their jobs still held");
    // The chip pressed: its tab drawn, its view waits for room.
    let user = chip_rows(cx, &view)[0].0;
    let position = bounds(cx, w, format!("doc-chip {user} 1")).expect("its chip").center();
    {
        let mut vcx = VisualTestContext::from_window(w, cx);
        let modifiers = Modifiers::none();
        vcx.simulate_event(MouseMoveEvent { position, pressed_button: None, modifiers });
        vcx.simulate_event(MouseDownEvent { button: MouseButton::Left, position, modifiers, click_count: 1, first_mouse: false });
        vcx.simulate_event(MouseUpEvent { button: MouseButton::Left, position, modifiers, click_count: 1 });
    }
    cx.run_until_parked();
    settle(cx, w, 1);
    let tab = view.read_with(cx, |v, _| v.model.tabs.visible().map(|t| t.id).unwrap());
    assert!(view.read_with(cx, |v, _| v.file_views.pdfs.view(tab).is_some()), "its viewer, from the frame that drew it");
    assert_eq!(pdfs(cx), (PDF_JOBS_MAX, 1), "the table full: its Open waits");
    cx.run_until_parked();
    assert!(view.read_with(cx, |v, _| v.file_views.pdfs.doc(tab).is_none()));
    let told = Rc::new(Cell::new(0));
    let t2 = told.clone();
    cx.update(|cx| cx.observe(&view, move |_, _| t2.set(t2.get() + 1)).detach());
    // Let go: the closed jobs end unrun. Nothing else happens: no input,
    // no frame but those the window's own wakes ask for.
    gate.borrow_mut().take().expect("started").send(()).unwrap();
    let until = Instant::now() + Duration::from_secs(20);
    while view.read_with(cx, |v, _| v.file_views.pdfs.doc(tab).is_none()) {
        assert!(Instant::now() < until, "never answered: {:?} (outstanding, views); the slots came back unseen", pdfs(cx));
        std::thread::sleep(Duration::from_millis(5));
        cx.run_until_parked();
    }
    assert!(told.get() > 0, "drawn again by its wake");
    let sizes = view.read_with(cx, |v, _| v.file_views.pdfs.doc(tab).unwrap().as_ref().map(|d| d.sizes.clone()).ok());
    assert_eq!(sizes, Some(vec![(612.0, 792.0)]));
}

/// The card's and a chip's words, from what each document is.
#[test]
fn a_cards_and_a_chips_words() {
    use crate::fileview::{NO_DOC_PREVIEW, NO_PDF_PREVIEW, card_facts, chip_words, unread_line};
    use crate::wirefiles::{Doc, Held};
    use synaps_client::transcript::docs::{DOC_ENCODED_MAX, DocChip, DocKey, DocKind, Unread};
    let chip = |kind: DocKind, media: &str, len: usize, unread: Option<Unread>| DocChip {
        key: DocKey { message: 0, block: 0, hash: 0 },
        title: "a.pdf".into(),
        media: media.into(),
        kind,
        len,
        unread,
        call: None,
        checked: true,
    };
    let doc = |c: DocChip| Doc { chip: c, text: Held::None, at: None, job: None, sum: None, seen: true, pdf: None };
    assert_eq!(
        card_facts(&doc(chip(DocKind::Pdf, "application/pdf", 3 << 20, None))),
        ("PDF (its bytes start %PDF-)".to_string(), "3 MiB".to_string(), NO_PDF_PREVIEW)
    );
    assert_eq!(card_facts(&doc(chip(DocKind::Other, "", 10, None))), ("document".to_string(), "10 B".to_string(), NO_DOC_PREVIEW));
    assert_eq!(
        card_facts(&doc(chip(DocKind::Other, "application/zip", 0, Some(Unread::BadBase64)))),
        ("document (application/zip)".to_string(), unread_line(Unread::BadBase64), NO_DOC_PREVIEW)
    );
    assert_eq!(card_facts(&doc(chip(DocKind::Text, "text/plain", 2048, None))).0, "text");
    assert_eq!(unread_line(Unread::BadBase64), "not read: its data isn't valid base64");
    assert_eq!(unread_line(Unread::NoData), "not read: the history holds no data for it");
    assert_eq!(unread_line(Unread::OverMax(DOC_ENCODED_MAX + 4)), "not read: 20.0 MiB of base64, over 20 MiB");
    assert_eq!(chip_words(&chip(DocKind::Pdf, "", 1536, None), false), "a.pdf · 1 KiB · PDF");
    assert_eq!(chip_words(&chip(DocKind::Other, "", 0, Some(Unread::NoData)), false), "a.pdf · size unknown · document");
    // Being read (R187-01): its name, and `…` till its job lands.
    assert_eq!(chip_words(&chip(DocKind::Text, "text/plain", 9, None), true), "a.pdf · …");
    let reading = Doc { job: Some(1), ..doc(chip(DocKind::Text, "text/plain", 9, None)) };
    assert_eq!(card_facts(&reading), ("text".to_string(), "…".to_string(), crate::fileview::DOC_READING));
    assert_eq!(crate::wirefiles::doc_version(&reading), None, "no text view till it's read");
}

#[gpui_kit::test]
fn a_documents_tab_names_it_and_says_when_its_gone(cx: &mut TestAppContext) {
    let (w, view, _e) = docs(cx);
    let user = chip_rows(cx, &view)[0].0;
    let drawn = view.read_with(cx, |v, _| v.model.rail_gen);
    press(cx, w, &format!("doc-chip {user} 0"), MouseButton::Left, Modifiers::none());
    assert!(view.read_with(cx, |v, _| v.model.rail_gen) > drawn, "the rail drawn again");
    // A name, never a path; no Changes (no calls on a document).
    assert!(bounds(cx, w, "doc-copy-name".into()).is_some());
    assert!(bounds(cx, w, "file-copy-path".into()).is_none());
    assert!(bounds(cx, w, "file-mode Changes".into()).is_none());
    assert!(bounds(cx, w, "file-mode Source".into()).is_some());
    let text_caption = bounds(cx, w, "file-caption".into()).expect("its caption");
    // A PDF's card: its caption as tall as a text's.
    back(cx, w, &view);
    press(cx, w, &format!("doc-chip {user} 1"), MouseButton::Left, Modifiers::none());
    let card_caption = bounds(cx, w, "file-caption".into()).expect("the card's caption");
    assert_eq!(card_caption.size.height, text_caption.size.height);
    // Its history replaced in the same conversation, the document gone:
    // no longer kept, never "not on the wire".
    back(cx, w, &view);
    press(cx, w, &format!("doc-chip {user} 0"), MouseButton::Left, Modifiers::none());
    let (seq, sid) = attachment(cx, &view);
    view.update(cx, |v, cx| {
        let update = synaps_client::HistoryUpdate::Replace { messages: vec![json!({"role": "user", "content": "read these"})] };
        v.apply_batch(vec![synaps_client::Event::History { attach_seq: seq, session_id: sid, seq: 1, update, hashed: None }], cx);
    });
    cx.run_until_parked();
    settle(cx, w, 8);
    let lines = view.update(cx, |v, _| {
        let t = v.model.tabs.visible().cloned().unwrap();
        let f = t.file.unwrap();
        v.file_words(t.id, &f).lines
    });
    assert_eq!(lines, [crate::wirefiles::EVICTED.to_string()]);
}

/// `n` documents in one user message (after `prefix` assistant messages):
/// tiny PDFs, `d{i}.pdf`.
fn many(prefix: usize, n: usize) -> Vec<Value> {
    let pdf = b64(b"%PDF-1.7\n%%EOF\n");
    let mut h: Vec<Value> =
        (0..prefix).map(|_| json!({"role": "assistant", "_synaps_at": "2026-12-12T13:59:00Z", "content": "hi"})).collect();
    let content: Vec<Value> = (0..n)
        .map(|i| json!({"type": "document", "title": format!("d{i}.pdf"), "source": {"type": "base64", "media_type": "application/pdf", "data": pdf}}))
        .collect();
    h.push(json!({"role": "user", "_synaps_at": "2026-12-12T14:00:00Z", "content": content}));
    h
}

/// R187-03: every chip's id is its own, at the most a lineage holds
/// (`DOCS_MAX` in a row) and across rows: never two alike.
#[test]
fn every_chips_id_is_its_own() {
    use crate::wirefiles::DOCS_MAX;
    let mut seen = std::collections::HashSet::new();
    for item in 0..4u64 {
        for n in 0..DOCS_MAX {
            assert!(seen.insert(crate::fileview::chip_ids(item, n)), "row {item}'s chip {n}");
        }
    }
}

/// R187-03: across 255/256 in an odd row (its chips' ids once packed their
/// index in 8 bits beside the row's), real clicks: a click, Ctrl/Cmd and a
/// middle click each open their own document (each drawn on screen: the
/// row's first chips are above it).
#[gpui_kit::test]
fn every_chip_of_a_row_is_its_own_past_256(cx: &mut TestAppContext) {
    let n = 300;
    let (w, view, _e) = open(cx, IMAGES, 2400.);
    let (seq, sid) = attachment(cx, &view);
    let mut user = 0;
    for prefix in 0..2 {
        view.update(cx, |v, cx| {
            let update = synaps_client::HistoryUpdate::Replace { messages: many(prefix, n) };
            v.apply_batch(
                vec![synaps_client::Event::History { attach_seq: seq, session_id: sid.clone(), seq: 0, update, hashed: None }],
                cx,
            );
        });
        cx.run_until_parked();
        settle(cx, w, 8);
        user = chip_rows(cx, &view)[0].0;
        if user % 2 == 1 {
            break;
        }
    }
    assert_eq!((user % 2, chip_rows(cx, &view)[0].1.len()), (1, n), "an odd row");
    for c in [n - 1, 256, 255] {
        press(cx, w, &format!("doc-chip {user} {c}"), MouseButton::Left, Modifiers::none());
        assert_eq!(tabs(cx, &view), [(format!("d{c}.pdf"), true, false)], "chip {c}");
        back(cx, w, &view);
    }
    let ctrl = cx.update(|cx| Modifiers::secondary_key(cx));
    press(cx, w, &format!("doc-chip {user} 256"), MouseButton::Left, ctrl);
    back(cx, w, &view);
    press(cx, w, &format!("doc-chip {user} 254"), MouseButton::Middle, Modifiers::none());
    let t = tabs(cx, &view);
    assert_eq!(&t[1..], [("d256.pdf".to_string(), true, true), ("d254.pdf".to_string(), true, true)]);
}

/// R187-01: a history of maximum-size base64 text documents, applied as
/// the window applies it: the UI thread decodes no more than their chips'
/// first bytes, their chips say `…`, and their jobs (on threads of their
/// own) read each once; then their text shows.
#[gpui_kit::test]
fn the_ui_thread_decodes_no_document(cx: &mut TestAppContext) {
    use synaps_client::transcript::docs::decoded_here;
    let (w, view, _e) = open(cx, IMAGES, 2400.);
    let (seq, sid) = attachment(cx, &view);
    let texts: Vec<String> = (0..4).map(|i| format!("{i}\n").repeat(4 << 20)).collect();
    let content: Vec<Value> = texts
        .iter()
        .enumerate()
        .map(|(i, t)| json!({"type": "document", "title": format!("t{i}.txt"), "source": {"type": "base64", "media_type": "text/plain", "data": b64(t.as_bytes())}}))
        .collect();
    let messages = vec![json!({"role": "user", "_synaps_at": "2026-12-12T14:00:00Z", "content": content})];
    cx.executor().allow_parking();
    crate::app::jobs_on_threads(true);
    let before = decoded_here();
    let t0 = std::time::Instant::now();
    view.update(cx, |v, cx| {
        let update = synaps_client::HistoryUpdate::Replace { messages };
        v.apply_batch(vec![synaps_client::Event::History { attach_seq: seq, session_id: sid, seq: 0, update, hashed: None }], cx);
    });
    println!("MEASURE apply_batch of 4 x 8 MiB base64 text documents: {:?}", t0.elapsed());
    // Each consumer's chip (the transcript's, the index's): its first 12
    // characters; the one read is its job's.
    let heads = 2 * 4 * 9;
    assert!(decoded_here() - before <= heads, "their chips' first bytes: {}", decoded_here() - before);
    let user = chip_rows(cx, &view)[0].0;
    let words = |cx: &mut TestAppContext, n: usize| {
        view.update(cx, |v, _| {
            let d = v.model.lives[v.panes.cur.live].transcript.items().iter().find(|i| i.id == user).and_then(|i| i.docs.clone()).unwrap();
            let of = &v.model.open_files;
            let l = of.lineage(&v.files_session().unwrap()).unwrap();
            of.wire.doc(&l, &d[n].key).map(|d| crate::fileview::chip_words(&d.chip, d.reading()))
        })
    };
    assert_eq!(words(cx, 3).as_deref(), Some("t3.txt · …"), "the last still waits its turn");
    settle(cx, w, 2);
    // Each job on a thread of its own (debug: a few seconds for 8 MiB).
    let mut landed = false;
    for _ in 0..6000 {
        cx.run_until_parked();
        if view.read_with(cx, |v, _| v.model.open_files.wire.work.queued() == 0 && !v.files_busy()) {
            landed = true;
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    crate::app::jobs_on_threads(false);
    assert!(landed, "every job landed");
    assert!(decoded_here() - before <= heads, "still none on the UI thread: {}", decoded_here() - before);
    settle(cx, w, 8);
    for n in 0..4 {
        assert_eq!(words(cx, n), Some(format!("t{n}.txt · 8 MiB · text")));
        assert!(bounds(cx, w, format!("doc-chip {user} {n}")).is_some());
    }
    // Its text, kept whole.
    let kept = view.read_with(cx, |v, _| {
        let of = &v.model.open_files;
        let l = of.lineage(&v.files_session().unwrap()).unwrap();
        let d = v.model.lives[v.panes.cur.live].transcript.items().iter().find(|i| i.id == user).and_then(|i| i.docs.clone()).unwrap();
        let doc = of.wire.doc(&l, &d[2].key).unwrap();
        let held = doc.text.id().unwrap();
        of.wire.store.get(held).map(|p| p.iter().map(|t| t.len()).sum::<usize>())
    });
    assert_eq!(kept, Some(8 << 20));
}
