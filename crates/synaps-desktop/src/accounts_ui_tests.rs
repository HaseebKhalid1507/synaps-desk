//! Usage's ACCOUNTS block in the window: asked for as Usage comes on
//! screen and every minute while it stays, never while it is hidden (a
//! session's tab in front, a closed tab, the window hidden); a reply draws
//! the Usage pane and builds no transcript row; an older daemon's answer
//! is said.

use std::time::Duration;

use gpui_kit::{AnyWindowHandle, Bounds, Entity, Pixels, TestAppContext, VisualTestContext, px, size};
use synaps_client::protocol::{DaemonFrame, decode_frame};
use synaps_client::{AuthStateError, Event};

use super::*;
use crate::accounts_view::{COLUMNS, KEY_COLUMNS, LINE, PICK_COLUMNS, key_texts, pick_texts, row_texts, table_text};
use crate::app::AppView;
use crate::tabs::Kind;

const FULL: &str = include_str!("../../synaps-client/tests/fixtures/auth_state_full.json");

/// The demo window, its synthetic transport answering (the kit's client
/// reaches no daemon).
fn window(cx: &mut TestAppContext) -> (AnyWindowHandle, Entity<AppView>) {
    let (w, view, _events) = open_at(cx, (1440., 900.), crate::theme::Panels::default().text_size);
    view.update(cx, |v, _| v.client = None);
    (w, view)
}

fn asks(cx: &mut TestAppContext, view: &Entity<AppView>) -> usize {
    view.read_with(cx, |v, _| v.accounts.asks)
}

fn polling(cx: &mut TestAppContext, view: &Entity<AppView>) -> bool {
    view.read_with(cx, |v, _| v.accounts_poll.is_some())
}

/// Usage opened, its Accounts band opened by hand (under 900 px it
/// arrives folded).
fn open_usage(cx: &mut TestAppContext, w: AnyWindowHandle, view: &Entity<AppView>) {
    view.update(cx, |v, cx| {
        v.panels.usage_folds = v.panels.usage_folds.with(crate::usage::Band::Accounts, false);
        v.open_view(Kind::Usage, cx)
    });
    settle(cx, w, 8);
}

/// Usage's tab index.
fn usage_tab(cx: &mut TestAppContext, view: &Entity<AppView>) -> usize {
    view.read_with(cx, |v, _| v.model.tabs.iter().position(|t| t.kind == Kind::Usage)).expect("Usage's tab")
}

fn front(cx: &mut TestAppContext, w: AnyWindowHandle, view: &Entity<AppView>, ix: usize) {
    view.update(cx, |v, cx| {
        v.focus_tab(ix);
        cx.notify();
    });
    settle(cx, w, 8);
}

/// Asked as Usage opens (the synthetic daemon answers at once), then once
/// a minute while it stays in front; behind a session's tab nothing is
/// asked and no timer runs, however long; in front again, asked at once.
#[gpui_kit::test]
fn usage_asks_as_it_opens_and_each_minute_it_stays(cx: &mut TestAppContext) {
    let (w, view) = window(cx);
    wait(cx, w, &view, 180_000);
    assert_eq!((asks(cx, &view), polling(cx, &view)), (0, false), "Usage never opened: never asked, no timer");
    open_usage(cx, w, &view);
    assert_eq!((asks(cx, &view), polling(cx, &view)), (1, true), "asked as it opens; the minute's timer armed");
    let rows = view.read_with(cx, |v, _| v.accounts.table.as_ref().map(|t| t.rows.len()));
    assert_eq!(rows, Some(3), "the synthetic daemon's three accounts");
    assert!(!view.read_with(cx, |v, _| v.accounts.asking), "answered");
    wait(cx, w, &view, 59_000);
    assert_eq!(asks(cx, &view), 1, "not before the minute");
    wait(cx, w, &view, 1_000);
    assert_eq!(asks(cx, &view), 2, "the minute");
    wait(cx, w, &view, 60_000);
    assert_eq!(asks(cx, &view), 3);
    front(cx, w, &view, 0);
    assert_eq!(view.read_with(cx, |v, _| v.model.tabs.view()), None, "a session's tab in front");
    assert!(!polling(cx, &view), "hidden: the timer goes");
    for _ in 0..5 {
        wait(cx, w, &view, 60_000);
    }
    assert_eq!(asks(cx, &view), 3, "five hidden minutes: nothing asked");
    let ix = usage_tab(cx, &view);
    front(cx, w, &view, ix);
    assert_eq!((asks(cx, &view), polling(cx, &view)), (4, true), "in front again: asked at once");
    view.update(cx, |v, cx| {
        v.close_tab(ix);
        cx.notify();
    });
    settle(cx, w, 8);
    assert!(!polling(cx, &view), "closed: the timer goes");
    wait(cx, w, &view, 120_000);
    assert_eq!(asks(cx, &view), 4);
}

/// The window hidden (minimized, wholly covered): Usage in front asks
/// nothing and runs no timer; shown again, it asks at once.
#[gpui_kit::test]
fn a_hidden_window_asks_nothing(cx: &mut TestAppContext) {
    let (w, view) = window(cx);
    open_usage(cx, w, &view);
    assert_eq!(asks(cx, &view), 1);
    view.update(cx, |v, cx| v.visibility_changed(false, cx));
    assert!(!polling(cx, &view), "hidden: no timer");
    for _ in 0..3 {
        wait(cx, w, &view, 60_000);
    }
    assert_eq!(asks(cx, &view), 1, "nothing while the window is hidden");
    view.update(cx, |v, cx| v.visibility_changed(true, cx));
    settle(cx, w, 8);
    assert_eq!((asks(cx, &view), polling(cx, &view)), (2, true), "shown again: asked at once, the timer back");
}

/// A report draws the Usage pane: one app frame (GPUI draws a notified
/// view's ancestors, the app among them, as for every Usage load), the
/// rail's cache and the transcript's rows reused, and nothing more after.
#[gpui_kit::test]
fn a_report_draws_the_usage_pane_and_builds_no_row(cx: &mut TestAppContext) {
    let (w, view) = window(cx);
    motion_level(cx, &view, crate::motion::Level::Off);
    open_usage(cx, w, &view);
    assert!(view.read_with(cx, |v, _| v.accounts.table.is_some()));
    let rows = || crate::app::ROWS_BUILT.with(|n| n.get());
    let meters = |cx: &mut TestAppContext| view.read_with(cx, |v, _| (v.fx.frames(), v.accounts.draws.get(), rows(), v.model.rail_gen));
    let mut checked = false;
    for _ in 0..3 {
        assert_eq!(settle(cx, w, 8), 0, "at rest");
        // The rail's ages draw the app when the wall clock's minute turns:
        // measured inside one minute only.
        let minute = crate::chrome::now_secs() / 60;
        let (f0, p0, r0, g0) = meters(cx);
        view.update(cx, |v, cx| {
            v.apply_batch(vec![crate::demo::auth_state()], cx);
            assert!(!v.model.view_dirty, "the batch asks the app for nothing");
        });
        settle(cx, w, 8);
        if crate::chrome::now_secs() / 60 != minute {
            continue;
        }
        let (f1, p1, r1, g1) = meters(cx);
        assert_eq!(f1 - f0, 1, "one frame: the pane's, through its ancestors");
        assert_eq!(p1 - p0, 1, "the Usage pane drew it, once");
        assert_eq!(r1 - r0, 0, "no transcript row built");
        assert_eq!(g1, g0, "the rail is not rebuilt");
        checked = true;
        break;
    }
    assert!(checked, "measured inside one minute");
}

/// A new connection (a reconnect, a reload, another daemon): asked at
/// once while Usage is shown (an ask in flight died with the old one);
/// hidden, not.
#[gpui_kit::test]
fn a_new_connection_asks_again_while_shown(cx: &mut TestAppContext) {
    let (w, view) = window(cx);
    let connected =
        || Event::Status(synaps_client::Status::Connected { daemon_version: "0.12.0".into(), profile: None, pid: 7, features: vec![] });
    // A new connection: a source's read of a report from before it is
    // dropped as it lands (the generation moves on), shown or hidden.
    let connect = |cx: &mut TestAppContext| {
        view.update(cx, |v, cx| {
            let g = v.accounts.generation;
            v.apply_batch(vec![connected()], cx);
            assert_eq!(v.accounts.generation, g + 1, "a new connection, a new generation");
        })
    };
    open_usage(cx, w, &view);
    assert_eq!(asks(cx, &view), 1);
    connect(cx);
    settle(cx, w, 8);
    assert_eq!(asks(cx, &view), 2, "connected again: asked at once");
    front(cx, w, &view, 0);
    connect(cx);
    settle(cx, w, 8);
    assert_eq!(asks(cx, &view), 2, "hidden: not asked");
}

/// A daemon that predates `AuthState`: no table, and the block says why;
/// asked again a minute later (it may have been updated).
#[gpui_kit::test]
fn an_older_daemon_is_said(cx: &mut TestAppContext) {
    let (w, view) = window(cx);
    open_usage(cx, w, &view);
    view.update(cx, |v, cx| {
        v.accounts.asking = true;
        v.apply_batch(vec![Event::AuthStateFailed(AuthStateError::DaemonPredates { daemon_version: "0.11.2".into() })], cx);
    });
    settle(cx, w, 8);
    let (table, error) = view.read_with(cx, |v, _| (v.accounts.table.is_some(), v.accounts.error.clone()));
    assert!(!table, "no accounts to show");
    assert!(error.is_some_and(|e| e.contains("This daemon (0.11.2) predates account state")));
    assert!(VisualTestContext::from_window(w, cx).debug_bounds("usage-accounts").is_some(), "the block is drawn, with its error");
    let n = asks(cx, &view);
    wait(cx, w, &view, 60_000);
    assert_eq!(asks(cx, &view), n + 1);
}

/// The kit's real client (no daemon): the ask goes out on it and comes
/// back `NotConnected`, said in the block, and the next minute asks again.
#[gpui_kit::test]
fn with_no_daemon_the_block_says_so(cx: &mut TestAppContext) {
    let (w, view, events) = open_at(cx, (1440., 900.), crate::theme::Panels::default().text_size);
    open_usage(cx, w, &view);
    assert_eq!(asks(cx, &view), 1);
    assert!(view.read_with(cx, |v, _| v.accounts.asking), "asked on the client");
    let until = std::time::Instant::now() + Duration::from_secs(10);
    let failed = loop {
        match events.try_recv() {
            Ok(ev @ Event::AuthStateFailed(_)) => break ev,
            Ok(_) => {}
            Err(_) if std::time::Instant::now() < until => std::thread::sleep(Duration::from_millis(10)),
            Err(_) => panic!("no AuthStateFailed from the client"),
        }
    };
    view.update(cx, |v, cx| v.apply_batch(vec![failed], cx));
    settle(cx, w, 8);
    let (asking, error) = view.read_with(cx, |v, _| (v.accounts.asking, v.accounts.error.clone()));
    assert!(!asking);
    assert_eq!(error.as_deref(), Some("Accounts: not connected to the daemon."));
    wait(cx, w, &view, 60_000);
    assert_eq!(asks(cx, &view), 2);
}

/// Through a real client on a unix socket (as `split_tests`).
#[cfg(unix)]
mod socket {
    use std::io::{BufRead, BufReader, Write};
    use std::os::unix::net::UnixListener;
    use std::path::PathBuf;

    use serde_json::{Value, json};
    use synaps_client::{Client, ClientOptions, Endpoint, Identity};

    use super::*;

    const AVANTE: &str = include_str!("../../synaps-client/tests/fixtures/auth_state_avante.json");

    /// What a daemon may put in an error or a report that no screen may show:
    /// a home directory (named so that it names `catalog_page`, Shady #136
    /// Round 2), a credential store's path, an account, a token.
    const LEAK: &str = "/home/SENTINEL_catalog_page/.synaps-cli/auth.json alice@SENTINEL.example sk-ant-SENTINEL_TOKEN";

    /// A daemon on a socket (std threads) with pages: `Welcome` to every
    /// connection, an empty list for `sessions`, `auth_state` answered with
    /// `replies` in turn (the last again after), and a `catalog_page` held
    /// until the next `auth_state` is answered, then answered empty.
    fn daemon(name: &str, replies: Vec<Value>) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("synaps-desktop-accounts-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("d.sock");
        let listener = UnixListener::bind(&path).unwrap();
        let asked = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
        std::thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                let (replies, asked) = (replies.clone(), asked.clone());
                std::thread::spawn(move || {
                    let mut w = stream.try_clone().unwrap();
                    let mut r = BufReader::new(stream);
                    let mut line = String::new();
                    if !r.read_line(&mut line).is_ok_and(|n| n > 0) {
                        return;
                    }
                    let welcome = json!({"type": "welcome", "protocol_version": 3, "daemon_version": "0.0.0-fake", "pid": 1, "profile": null,
                        "sessions": [], "progressive_tool_disclosure": false, "generation": 1, "features": ["owned_sessions", "session_page"]});
                    let mut held: Vec<Value> = Vec::new();
                    let _ = writeln!(w, "{welcome}");
                    line.clear();
                    while r.read_line(&mut line).is_ok_and(|n| n > 0) {
                        let f: Value = serde_json::from_str(&line).unwrap_or_default();
                        line.clear();
                        match f["type"].as_str() {
                            Some("sessions") => {
                                let _ = writeln!(w, "{}", json!({"type": "session_list", "sessions": []}));
                            }
                            Some("auth_state") => {
                                let n = asked.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                                let _ = writeln!(w, "{}", replies[n.min(replies.len() - 1)]);
                                for req in held.drain(..) {
                                    let _ = writeln!(w, "{}", json!({"type": "catalog_page", "req": req, "sessions": [], "next": null}));
                                }
                            }
                            Some("catalog_page") => held.push(f["req"].clone()),
                            _ => {}
                        }
                    }
                });
            }
        });
        path
    }

    /// The client's events into the view as its pump hands them, each kept as
    /// it would be read (`Debug`, and an error's words), frames drawn, until
    /// `done`.
    fn take(
        cx: &mut TestAppContext,
        w: AnyWindowHandle,
        view: &Entity<AppView>,
        events: &async_channel::Receiver<Event>,
        seen: &mut Vec<String>,
        what: &str,
        done: impl Fn(&AppView) -> bool,
    ) {
        let stop = crate::test_waits::Backstop::start();
        loop {
            let mut got = Vec::new();
            while let Ok(ev) = events.try_recv() {
                seen.push(format!("{ev:?}"));
                match &ev {
                    Event::Error { error, .. } => seen.push(error.to_string()),
                    Event::AuthStateFailed(e) => seen.push(e.to_string()),
                    _ => {}
                }
                got.push(ev);
            }
            if !got.is_empty() {
                view.update(cx, |v, cx| v.apply_batch(got, cx));
            }
            settle(cx, w, 8);
            if view.read_with(cx, |v, _| done(v)) {
                return;
            }
            stop.check(what, || format!("{} events seen", seen.len()));
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    /// Every string the block and the app's error states show, from the view.
    fn shown(v: &AppView) -> Vec<String> {
        let mut out: Vec<String> = v.accounts.error.iter().cloned().collect();
        if let Some(t) = &v.accounts.table {
            out.extend(t.notes.iter().cloned());
            out.extend(t.left_note.iter().cloned());
            for r in &t.rows {
                out.extend(row_texts(r));
                out.extend(r.left.iter().map(|c| c.text.clone()));
            }
            out.extend(t.picks.iter().flat_map(pick_texts));
        }
        out.extend(v.model.lives.iter().filter_map(|l| l.last_error.clone()));
        out.extend(v.usage.error.iter().cloned());
        out.extend(v.model.named.saved_note.iter().cloned());
        out
    }

    /// Shady #136 P2-A, through a real client on a socket: the daemon refuses
    /// with its credential store's path in its words, then sends a report
    /// with that in a field of the wrong type. Neither reaches an event, the
    /// block, a session's error or the rail's saved-sessions note: the block
    /// says what happened in fixed words (the field by its name), the
    /// general decode error the same. Round 2: the path names
    /// `catalog_page` and the rail's history page is waiting as the refusal
    /// comes; the refusal answers the ask, and the page lands. An older
    /// daemon's answer is still said, and the next ask gets the table.
    #[gpui_kit::test]
    fn no_daemon_words_reach_the_block_or_a_session(cx: &mut TestAppContext) {
        let (w, view) = window(cx);
        let mut bad: Value = serde_json::from_str(AVANTE.trim()).unwrap();
        bad["report"]["generated_at_ms"] = json!(LEAK);
        let refusal = format!("auth state: credential error: Failed to parse {LEAK}: expected value at line 1 column 1");
        let path = daemon(
            "leak",
            vec![
                json!({"type": "error", "session_id": null, "message": refusal}),
                bad,
                json!({"type": "error", "session_id": null,
                    "message": "malformed frame: unknown variant `auth_state`, expected one of `hello`, `ping`, `sessions`, `attach`"}),
                serde_json::from_str(AVANTE.trim()).unwrap(),
            ],
        );
        let (client, events) = Client::spawn(ClientOptions::new(Endpoint::Socket(path), Identity::desktop())).expect("a client thread");
        let stop = crate::test_waits::Backstop::start();
        let connected = loop {
            match events.try_recv() {
                Ok(ev @ Event::Status(synaps_client::Status::Connected { .. })) => break ev,
                Ok(_) => {}
                Err(_) => {
                    stop.check("connected", String::new);
                    std::thread::sleep(Duration::from_millis(5));
                }
            }
        };
        // Connected, the rail asks for its history's first page: the daemon
        // holds it.
        view.update(cx, |v, cx| {
            v.client = Some(client);
            v.apply_batch(vec![connected], cx);
        });
        settle(cx, w, 8);
        let page = |cx: &mut TestAppContext| view.read_with(cx, |v, _| v.model.named.page_req());
        assert!(matches!(page(cx), Some(Some(_))), "a history page waiting: {:?}", page(cx));
        let mut seen = Vec::new();
        let error = |cx: &mut TestAppContext| view.read_with(cx, |v, _| v.accounts.error.clone());
        open_usage(cx, w, &view);
        assert_eq!(asks(cx, &view), 1);
        take(cx, w, &view, &events, &mut seen, "the refusal and the page", |v| !v.accounts.asking && v.model.named.page_req().is_none());
        assert_eq!(error(cx).as_deref(), Some("Accounts: daemon refused: auth store unreadable."));
        let note = view.read_with(cx, |v, _| (v.model.named.saved_note.clone(), v.model.named.saved_failed));
        assert_eq!(note, (None, false), "the page landed, not failed on the refusal");
        wait(cx, w, &view, 60_000);
        assert_eq!(asks(cx, &view), 2);
        take(cx, w, &view, &events, &mut seen, "the report that does not decode", |v| !v.accounts.asking);
        assert_eq!(error(cx).as_deref(), Some("Accounts: reply not understood (field: report.generated_at_ms)."));
        let general = "could not decode auth_state: reply not understood (field: report.generated_at_ms)";
        assert!(seen.iter().any(|s| s == general), "the general decode error came, in the same words: {seen:#?}");
        let mut drawn = view.read_with(cx, |v, _| shown(v));
        wait(cx, w, &view, 60_000);
        take(cx, w, &view, &events, &mut seen, "the older daemon's answer", |v| !v.accounts.asking);
        assert!(error(cx).is_some_and(|e| e.contains("This daemon (0.0.0-fake) predates account state")), "{:?}", error(cx));
        drawn.extend(view.read_with(cx, |v, _| shown(v)));
        wait(cx, w, &view, 60_000);
        take(cx, w, &view, &events, &mut seen, "the report", |v| !v.accounts.asking);
        let rows = view.read_with(cx, |v, _| v.accounts.table.as_ref().map(|t| t.rows.len()));
        assert_eq!((rows, error(cx)), (Some(3), None), "the next ask gets the table");
        assert!(VisualTestContext::from_window(w, cx).debug_bounds("usage-accounts").is_some());
        drawn.extend(view.read_with(cx, |v, _| shown(v)));
        for s in seen.iter().chain(&drawn) {
            assert!(!s.contains("SENTINEL"), "the daemon's words got through: {s}");
        }
    }
}

/// The full failure fixture as a reply.
fn full() -> Event {
    match decode_frame(FULL.trim()).unwrap() {
        DaemonFrame::AuthState { report, rejected } => Event::AuthState { report, rejected },
        other => panic!("{other:?}"),
    }
}

/// The window resized until Usage's pane is `pane` px wide: (that width,
/// the window's).
fn pane_at(cx: &mut TestAppContext, w: AnyWindowHandle, view: &Entity<AppView>, pane: f32) -> (f32, f32) {
    let mut win = pane + 400.;
    let mut got = 0.;
    for _ in 0..5 {
        VisualTestContext::from_window(w, cx).simulate_resize(size(px(win), px(900.)));
        settle(cx, w, 8);
        got = view.read_with(cx, |v, _| v.view_width[crate::views::pane_slot(Kind::Usage)]);
        if (got - pane).abs() < 0.5 {
            break;
        }
        win += pane - got;
    }
    (got, win)
}

/// Where `sel` was drawn (GPUI keys its debug bounds by `&'static str`:
/// the test's few hundred names are leaked).
fn bounds_of(cx: &mut TestAppContext, w: AnyWindowHandle, sel: &str) -> Bounds<Pixels> {
    let key: &'static str = Box::leak(sel.to_owned().into_boxed_str());
    VisualTestContext::from_window(w, cx).debug_bounds(key).unwrap_or_else(|| panic!("{sel} is not drawn"))
}

/// The lines `text` wraps to in a mono 13 cell `width` px wide, shaped as
/// GPUI's text element shapes it (`shape_text` at that wrap width).
fn lines(cx: &mut TestAppContext, w: AnyWindowHandle, text: &str, width: f32) -> usize {
    cx.update_window(w, |_, window, _| {
        let run = gpui_kit::TextRun {
            len: text.len(),
            font: gpui_kit::font(crate::fonts::MONO),
            color: gpui_kit::black(),
            background_color: None,
            underline: None,
            strikethrough: None,
        };
        let shaped = window.text_system().shape_text(text.to_string().into(), px(13.), &[run], Some(px(width)), None).expect("shaped");
        shaped.iter().map(|l| l.wrap_boundaries().len() + 1).sum()
    })
    .expect("the window")
}

/// Shady #136 P2-B: the full failure fixture (a held refresh with its
/// HTTP status, a failed read with its Retry-After, a model's cooldown, a
/// pick whose token was not vended) in a split's pane (320 px), a narrow
/// centre (480), 760 and 1640 px. Every cell is inside the pane, at least
/// 64 px wide, and as tall as its whole text wraps to: nothing is cut. A
/// table from 760 px; under it each account and pick is a stack of lines.
#[gpui_kit::test]
fn every_account_cell_reads_whole_at_every_width(cx: &mut TestAppContext) {
    let (w, view) = window(cx);
    motion_level(cx, &view, crate::motion::Level::Off);
    open_usage(cx, w, &view);
    view.update(cx, |v, cx| {
        v.accounts.asking = true;
        v.apply_batch(vec![full()], cx);
    });
    settle(cx, w, 8);
    let t = view.read_with(cx, |v, _| v.accounts.table.clone()).expect("the full fixture's table");
    let mut cells: Vec<(String, String)> = Vec::new();
    for (i, r) in t.rows.iter().enumerate() {
        cells.extend(COLUMNS.iter().zip(row_texts(r)).map(|(c, s)| (format!("acct {i} {c}"), s)));
        cells.extend(r.left.iter().enumerate().map(|(j, c)| (format!("acct {i} left {j}"), c.text.clone())));
    }
    for (i, k) in t.picks.iter().enumerate() {
        cells.extend(PICK_COLUMNS.iter().zip(pick_texts(k)).map(|(c, s)| (format!("pick {i} {c}"), s)));
    }
    for long in [
        "refresh held: refresh_rejected 400",
        "usage_rate_limited 429, retry 120s · 12s ago (last ok 6m ago)",
        "1h00m left (anthropic_quota_exhausted); claude-fable-5 2h00m left",
        "default, token not vended: refresh_transient 503, retry 30s",
        "none: usage_read_failed (claude5 usage_rate_limited)",
    ] {
        assert!(cells.iter().any(|(_, s)| s == long), "{long} is a cell");
    }
    for pane in [320., 480., 760., 1640.] {
        let (got, win) = pane_at(cx, w, &view, pane);
        assert!((got - pane).abs() < 0.5, "Usage's pane at {pane} px: {got}");
        let (left, right) = (win - pane, win);
        for (sel, s) in &cells {
            let b = bounds_of(cx, w, sel);
            let (x, width, height) = (f32::from(b.origin.x), f32::from(b.size.width), f32::from(b.size.height));
            assert!(x >= left - 0.5 && x + width <= right + 0.5, "{pane} px: {sel} is outside the pane ({left}..{right}): {b:?}");
            assert!(width >= 64., "{pane} px: {sel} is {width} px wide");
            let n = lines(cx, w, s, width);
            assert!(height + 0.5 >= n as f32 * LINE, "{pane} px: {sel} “{s}” wraps to {n} lines in {width} px, drawn {height} px tall");
        }
        // Each account and pick below the one before: a row is as tall as
        // its tallest cell.
        let span = |cx: &mut TestAppContext, pre: String| {
            let mut ys = Vec::new();
            for (sel, _) in cells.iter().filter(|(sel, _)| sel.starts_with(&pre)) {
                let b = bounds_of(cx, w, sel);
                ys.push((f32::from(b.origin.y), f32::from(b.origin.y + b.size.height)));
            }
            (ys.iter().map(|y| y.0).fold(f32::MAX, f32::min), ys.iter().map(|y| y.1).fold(0., f32::max))
        };
        for (kind, n) in [("acct", t.rows.len()), ("pick", t.picks.len())] {
            for i in 1..n {
                let (above, below) = (span(cx, format!("{kind} {} ", i - 1)), span(cx, format!("{kind} {i} ")));
                assert!(
                    below.0 + 0.5 >= above.1,
                    "{pane} px: {kind} {i} starts at {} over {kind} {} ending at {}",
                    below.0,
                    i - 1,
                    above.1
                );
            }
        }
        let block = f32::from(bounds_of(cx, w, "usage-accounts").size.width);
        assert_eq!(table_text(block, t.windows.len().max(1)).is_some(), pane >= 760., "{pane} px: a table from 760 px, lines under it");
    }
}

/// A fake broker as avante's, its snapshots observed a minute ago, and
/// the accounts' source on it; `answer` may stand in for a request.
fn broker_on(
    cx: &mut TestAppContext,
    view: &Entity<AppView>,
    name: &str,
    answer: impl Fn(&synaps_client::broker::fake::Request) -> Option<synaps_client::broker::fake::Reply> + Send + Sync + 'static,
) -> synaps_client::broker::fake::FakeBroker {
    use synaps_client::broker::fake;
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_millis() as u64;
    let mut snaps = fake::snapshots();
    for s in snaps.as_object_mut().unwrap().values_mut() {
        s["observed_at"] = serde_json::json!(now - 60_000);
    }
    let avante = fake::avante(crate::broker_source::tests::TOKEN, snaps);
    let fake = fake::FakeBroker::start(move |r| answer(r).unwrap_or_else(|| avante(r)));
    let d = std::env::temp_dir().join(format!("synaps-desktop-broker-ui-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    let mut source = crate::broker_source::tests::source(&fake.url(), &d);
    // The deadlines desk reads with: these tests are about when it reads,
    // not a broker that hangs (`broker_source_tests` has those, at 800 ms),
    // and a loaded runner can take longer than that over loopback.
    source.limits = synaps_client::broker::Limits::default();
    view.update(cx, |v, _| v.accounts.source = Some(std::sync::Arc::new(source)));
    fake
}

/// The auth broker, read directly: as Usage opens (the list, then each
/// account's snapshot), and on the report each five minutes while it
/// stays; behind a session's tab nothing is asked of it, however long; in
/// front again, read at once. What it read is in the block, and no token
/// or identity is.
#[gpui_kit::test]
fn the_broker_is_read_as_usage_opens_and_every_five_minutes_never_hidden(cx: &mut TestAppContext) {
    let (w, view) = window(cx);
    let fake = broker_on(cx, &view, "cadence", |_| None);
    wait(cx, w, &view, 600_000);
    assert!(fake.requests().is_empty(), "Usage never opened: the broker never asked");
    open_usage(cx, w, &view);
    assert_eq!(fake.requests().len(), 4, "as it opens: the list and three snapshots");
    let t = view.read_with(cx, |v, _| v.accounts.table.clone()).unwrap();
    assert_eq!(t.windows, ["7d", "7d fable"]);
    let lefts: Vec<Vec<&str>> = t.rows.iter().map(|r| r.left.iter().map(|c| c.text.as_str()).collect()).collect();
    assert_eq!(lefts, [vec!["100 %", "100 %"], vec!["75 %", "90 %"], vec!["0 %", ""]]);
    assert_eq!(t.keys.len(), 5, "four API keys and the local endpoint");
    let all = format!("{t:?}");
    for s in [crate::broker_source::tests::TOKEN].iter().chain(crate::broker_source::tests::IDENTITY.iter()) {
        assert!(!all.contains(s), "{s} in the block");
    }
    for m in 1..=4 {
        wait(cx, w, &view, 60_000);
        assert_eq!((asks(cx, &view), fake.requests().len()), (1 + m, 4), "minute {m}: the report asked, the broker not");
    }
    wait(cx, w, &view, 60_000);
    assert_eq!((asks(cx, &view), view.read_with(cx, |v, _| v.accounts.reads)), (6, 2), "five minutes: read again");
    let why = view.read_with(cx, |v, _| v.accounts.provenance.as_ref().map(|p| (p.from.clone(), p.failed.clone())));
    assert_eq!(fake.requests().len(), 8, "five minutes: the list and three snapshots ({why:?})");
    front(cx, w, &view, 0);
    for _ in 0..10 {
        wait(cx, w, &view, 60_000);
    }
    assert_eq!(fake.requests().len(), 8, "ten hidden minutes: nothing asked of the broker");
    let ix = usage_tab(cx, &view);
    front(cx, w, &view, ix);
    assert_eq!(fake.requests().len(), 12, "in front again: read at once");
    assert!(view.read_with(cx, |v, _| !v.accounts.reading), "landed");
}

/// The window hidden while a read is under way: what is left of it is not
/// asked, and nothing of it lands; shown again, read at once.
#[gpui_kit::test]
fn a_window_hidden_mid_read_asks_the_broker_no_more(cx: &mut TestAppContext) {
    let (w, view) = window(cx);
    let hide = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let live = view.read_with(cx, |v, _| v.accounts.live.clone());
    let flag = hide.clone();
    // The first snapshot hides the page (as the window would, mid-read).
    let fake = broker_on(cx, &view, "midread", move |r| {
        if r.target.starts_with("/usage/snapshot") && !flag.swap(true, std::sync::atomic::Ordering::Relaxed) {
            live.store(false, std::sync::atomic::Ordering::Relaxed);
        }
        None
    });
    open_usage(cx, w, &view);
    assert_eq!(fake.requests().len(), 2, "the list and one snapshot, then nothing");
    assert!(view.read_with(cx, |v, _| v.accounts.provenance.is_none()), "nothing of it landed");
    view.update(cx, |v, cx| v.visibility_changed(false, cx));
    settle(cx, w, 8);
    view.update(cx, |v, cx| v.visibility_changed(true, cx));
    settle(cx, w, 8);
    assert_eq!(fake.requests().len(), 6, "shown again: read whole, at once");
}

/// Shady #139 P3: the window hidden during the read's last request (the
/// last snapshot; the provider list, failing): nothing of it lands (a
/// read lands only to draw the pane); shown again, read whole, at once.
fn hidden_during_the_last_request(cx: &mut TestAppContext, list_fails: bool) {
    let (w, view) = window(cx);
    let live = view.read_with(cx, |v, _| v.accounts.live.clone());
    let once = std::sync::atomic::AtomicBool::new(false);
    let fake = broker_on(cx, &view, &format!("lastreq-{list_fails}"), move |r| {
        let last = r.target == "/usage/snapshot?provider=openai-codex&account=default";
        let list = r.target == "/capabilities";
        if (last || (list_fails && list)) && !once.swap(true, std::sync::atomic::Ordering::Relaxed) {
            live.store(false, std::sync::atomic::Ordering::Relaxed);
            if list_fails {
                return Some(synaps_client::broker::fake::Reply::error(500, "boom"));
            }
        }
        None
    });
    open_usage(cx, w, &view);
    let n = if list_fails { 1 } else { 4 };
    assert_eq!(fake.requests().len(), n, "all it asked before the page went");
    let (provenance, readings) = view.read_with(cx, |v, _| (v.accounts.provenance.clone(), v.accounts.readings.len()));
    assert!(provenance.is_none() && readings == 0, "nothing landed: {provenance:?}");
    view.update(cx, |v, cx| v.visibility_changed(false, cx));
    settle(cx, w, 8);
    view.update(cx, |v, cx| v.visibility_changed(true, cx));
    settle(cx, w, 8);
    assert_eq!(fake.requests().len(), n + 4, "shown again: read whole, at once");
    assert!(view.read_with(cx, |v, _| v.accounts.provenance.as_ref().is_some_and(|p| p.failed.is_none())), "and it landed");
}

#[gpui_kit::test]
fn a_window_hidden_during_the_last_snapshot_lands_nothing(cx: &mut TestAppContext) {
    hidden_during_the_last_request(cx, false);
}

#[gpui_kit::test]
fn a_window_hidden_as_the_provider_list_fails_lands_nothing(cx: &mut TestAppContext) {
    hidden_during_the_last_request(cx, true);
}

/// A read lands in the Usage pane alone: no transcript row is built and
/// the rail is not rebuilt.
#[gpui_kit::test]
fn a_read_draws_the_usage_pane_and_builds_no_row(cx: &mut TestAppContext) {
    let (w, view) = window(cx);
    motion_level(cx, &view, crate::motion::Level::Off);
    open_usage(cx, w, &view);
    let rows = || crate::app::ROWS_BUILT.with(|n| n.get());
    let meters = |cx: &mut TestAppContext| view.read_with(cx, |v, _| (rows(), v.model.rail_gen, v.accounts.draws.get()));
    let mut checked = false;
    for n in 0..3 {
        // A source plugged in now: the next report is read.
        let _fake = broker_on(cx, &view, &format!("draws-{n}"), |_| None);
        view.update(cx, |v, _| v.accounts.read_at = None);
        assert_eq!(settle(cx, w, 8), 0, "at rest");
        let minute = crate::chrome::now_secs() / 60;
        let (r0, g0, d0) = meters(cx);
        view.update(cx, |v, cx| v.apply_batch(vec![crate::demo::auth_state()], cx));
        settle(cx, w, 8);
        if crate::chrome::now_secs() / 60 != minute {
            continue;
        }
        assert!(view.read_with(cx, |v, _| v.accounts.provenance.is_some()), "read");
        let (r1, g1, d1) = meters(cx);
        assert_eq!(r1, r0, "no transcript row built");
        assert_eq!(g1, g0, "the rail is not rebuilt");
        assert!(d1 > d0, "the block drew");
        checked = true;
        break;
    }
    assert!(checked, "measured inside one minute");
}

/// The broker's columns, a failure's words, and the providers with no
/// quota read whole at a split's pane (320 px), a narrow centre (480),
/// 760 and 1640 px: inside the pane, at least 64 px wide, as tall as their
/// text wraps to.
#[gpui_kit::test]
fn broker_cells_read_whole_at_every_width(cx: &mut TestAppContext) {
    use synaps_client::broker::fake::Reply;
    let (w, view) = window(cx);
    motion_level(cx, &view, crate::motion::Level::Off);
    let _fake = broker_on(cx, &view, "widths", |r| {
        r.target.contains("account=work").then(|| Reply::error(502, "usage: usage request failed: HTTP 500"))
    });
    open_usage(cx, w, &view);
    let t = view.read_with(cx, |v, _| v.accounts.table.clone()).unwrap();
    let mut cells: Vec<(String, String)> = Vec::new();
    for (i, r) in t.rows.iter().enumerate() {
        cells.extend(COLUMNS.iter().zip(row_texts(r)).map(|(c, s)| (format!("acct {i} {c}"), s)));
        cells.extend(r.left.iter().enumerate().map(|(j, c)| (format!("acct {i} left {j}"), c.text.clone())));
    }
    for (i, k) in t.keys.iter().enumerate() {
        cells.extend(KEY_COLUMNS.iter().zip(key_texts(k)).map(|(c, s)| (format!("key {i} {c}"), s)));
    }
    assert!(cells.iter().any(|(_, s)| s == "— provider failed"), "{cells:?}");
    assert!(cells.iter().any(|(_, s)| s == "connected, no quota data"));
    for pane in [320., 480., 760., 1640.] {
        let (got, win) = pane_at(cx, w, &view, pane);
        assert!((got - pane).abs() < 0.5, "Usage's pane at {pane} px: {got}");
        let (left, right) = (win - pane, win);
        for (sel, s) in cells.iter().filter(|(_, s)| !s.is_empty()) {
            let b = bounds_of(cx, w, sel);
            let (x, width, height) = (f32::from(b.origin.x), f32::from(b.size.width), f32::from(b.size.height));
            assert!(x >= left - 0.5 && x + width <= right + 0.5, "{pane} px: {sel} is outside the pane ({left}..{right}): {b:?}");
            assert!(width >= 64., "{pane} px: {sel} is {width} px wide");
            let n = lines(cx, w, s, width);
            assert!(height + 0.5 >= n as f32 * LINE, "{pane} px: {sel} “{s}” wraps to {n} lines in {width} px, drawn {height} px tall");
        }
    }
}
