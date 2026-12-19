//! Usage's ACCOUNTS block in the window: asked for as Usage comes on
//! screen and every minute while it stays, never while it is hidden (a
//! session's tab in front, a closed tab, the window hidden); a reply draws
//! the Usage pane and builds no transcript row; an older daemon's answer
//! is said.

use std::time::Duration;

use gpui_kit::{AnyWindowHandle, Bounds, Entity, Pixels, TestAppContext, VisualTestContext, px, size};
use synaps_client::{AuthStateError, Event};

use super::usage_ui_tests::seen;
use super::*;
use crate::accounts_fixtures::{self as fx, Broker, Canned, EST, Set};
use crate::app::AppView;
use crate::tabs::Kind;

/// The demo window, its synthetic transport answering (the kit's client
/// reaches no daemon).
///
/// At Off: these tests wait minutes of the test clock with a session's tab
/// in front, and the demo's working session moves on the beat (a wake
/// about every 50 ms) under Full and Reduced, each one replayed as the
/// clock is advanced: 25 minutes was 20 s to 50 s of real time on CI
/// (a slow test, not a hang). A test about motion sets its own level.
fn window(cx: &mut TestAppContext) -> (AnyWindowHandle, Entity<AppView>) {
    let (w, view, _events) = open_at(cx, (1440., 900.), crate::theme::Panels::default().text_size);
    view.update(cx, |v, _| v.client = None);
    motion_level(cx, &view, crate::motion::Level::Off);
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
    let rows = view.read_with(cx, |v, _| v.accounts.table.as_ref().map(|t| t.logins.len()));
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
            out.extend(t.source.iter().map(|c| c.text.clone()));
            for l in &t.logins {
                out.extend(l.meta.iter().map(|c| c.text.clone()));
                out.extend(l.lines.iter().flat_map(|x| [x.text.clone(), x.more.clone()]));
                out.push(l.tail.text.clone());
                out.extend(l.why.iter().cloned());
                out.extend(l.wins.iter().flat_map(|w| [w.figure.clone(), w.resets.text(), w.words.what.clone()]));
            }
            out.extend(t.picks.iter().flat_map(|p| [p.model.clone(), p.what.text.clone(), p.age.clone()]));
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
        let rows = view.read_with(cx, |v, _| v.accounts.table.as_ref().map(|t| t.logins.len()));
        assert_eq!((rows, error(cx)), (Some(3), None), "the next ask gets the table");
        assert!(VisualTestContext::from_window(w, cx).debug_bounds("usage-accounts").is_some());
        drawn.extend(view.read_with(cx, |v, _| shown(v)));
        for s in seen.iter().chain(&drawn) {
            assert!(!s.contains("SENTINEL"), "the daemon's words got through: {s}");
        }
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

/// The mock's logins (`set`) landed as the daemon and the broker say them
/// at 11:37 (EST), Usage open on them; the minute's ask stopped, so what
/// lands next is the test's.
fn landed(cx: &mut TestAppContext, w: AnyWindowHandle, view: &Entity<AppView>, set: Set, broker: Broker) {
    landed_at(cx, w, view, set, broker, 0);
}

/// As [`landed`], `step` ms after 11:37.
fn landed_at(cx: &mut TestAppContext, w: AnyWindowHandle, view: &Entity<AppView>, set: Set, broker: Broker, step: u64) {
    // The sessions at rest first, and drawn so: Live now heads the page, and
    // a Live band that shrank on a later draw would move the band under the
    // pointer. A new rail generation with them, as a real change has: else
    // the rail keeps their rows till the wall clock's next minute builds it
    // again, and at Full that splice flips the rows (the app's frames for
    // 260 ms) whenever the minute turns, in a frame the test meant to be at
    // rest (`usage_fx_tests`' `page`, Shady #153 R2 P3-02).
    view.update(cx, |v, cx| {
        v.model.sessions.clear();
        v.model.rail_gen += 1;
        v.model.view_dirty = true;
        v.views_changed(cx);
    });
    settle(cx, w, 8);
    view.update(cx, |v, cx| {
        v.accounts_poll = None;
        v.accounts.zone = EST;
        v.accounts.source = Some(std::sync::Arc::new(Canned { set, broker, reads: 0 }));
        v.accounts.read_at = None;
        v.accounts.asking = true;
        v.apply_batch(vec![Event::AuthState { report: Box::new(fx::report_at(set, step)), rejected: 0 }], cx);
    });
    settle(cx, w, 8);
    let read = view.read_with(cx, |v, _| v.accounts.table.as_ref().map(|t| t.logins.len()));
    assert_eq!(read, Some(if set == Set::Every { 8 } else { 3 }), "the fixture's logins");
    assert!(view.read_with(cx, |v, _| v.accounts.provenance.is_some()), "and the broker's read landed");
    // The page scrolled to the band (Live now and Budget are over it).
    let band = ["open", "folded"].into_iter().find_map(|s| seen(cx, w, &format!("usage-band accounts {s}"))).expect("Accounts drawn");
    let head = seen(cx, w, "usage-header").expect("the header");
    view.update(cx, |v, cx| {
        let y = v.usage.scroll.offset().y - (band.origin.y - (head.origin.y + head.size.height));
        v.usage.scroll.set_offset(gpui_kit::point(px(0.), y.min(px(0.))));
        v.views_changed(cx);
    });
    settle(cx, w, 8);
    let band = ["open", "folded"].into_iter().find_map(|s| seen(cx, w, &format!("usage-band accounts {s}"))).unwrap();
    assert!(band.origin.y + px(0.5) >= head.origin.y + head.size.height, "the band's top on screen: {band:?} under {head:?}");
}

/// What Usage's layer painted of Usage's since this was last asked (from
/// now on, logged).
fn painted(cx: &mut TestAppContext, view: &Entity<AppView>) -> usize {
    view.update(cx, |v, _| v.fx.usage.log.borrow_mut().replace(Vec::new()).map_or(0, |l| l.len()))
}

/// The figures Usage's layer lit since this was last asked (from now on,
/// logged).
fn lights(cx: &mut TestAppContext, view: &Entity<AppView>) -> usize {
    view.update(cx, |v, _| {
        let mut log = v.fx.usage.log.borrow_mut();
        let n = log.as_ref().map_or(0, |l| l.iter().map(|f| f.lights.len()).sum());
        *log = Some(Vec::new());
        n
    })
}

/// The band at a split's pane (320 px), a narrow centre (480), 760, 1100
/// and 1640 px, opened: every login (in full or as a line), every reset
/// on the strip and its label, inside the pane.
#[gpui_kit::test]
fn the_band_reads_inside_the_pane_at_every_width(cx: &mut TestAppContext) {
    let (w, view) = window(cx);
    motion_level(cx, &view, crate::motion::Level::Off);
    open_usage(cx, w, &view);
    landed(cx, w, &view, Set::Every, Broker::Up);
    let t = view.read_with(cx, |v, _| v.accounts.table.clone()).unwrap();
    for pane in [320., 480., 760., 1100., 1640.] {
        let (got, win) = pane_at(cx, w, &view, pane);
        assert!((got - pane).abs() < 0.5, "Usage's pane at {pane} px: {got}");
        let (left, right) = (win - pane, win);
        let inside = |cx: &mut TestAppContext, sel: &str| {
            let b = bounds_of(cx, w, sel);
            let (x, width) = (f32::from(b.origin.x), f32::from(b.size.width));
            assert!(x >= left - 0.5 && x + width <= right + 0.5, "{pane} px: {sel} is outside the pane ({left}..{right}): {b:?}");
        };
        let (full, _) = view.read_with(cx, |v, _| crate::accounts_model::split(&t.logins, &v.accounts.open, v.accounts.all));
        for (i, l) in t.logins.iter().enumerate() {
            match full.iter().position(|&f| f == i) {
                Some(_) => inside(cx, &format!("acct-login {i} {}", l.who())),
                None => inside(cx, &format!("usage-account-line {i} {}", l.tail.text)),
            }
        }
        for (r, row) in t.strip.iter().enumerate() {
            for (k, m) in row.marks.iter().enumerate() {
                inside(cx, &format!("acct-mark {r} {k} {}", m.text));
                if seen(cx, w, &format!("acct-mark-label {r} {k}")).is_some() {
                    inside(cx, &format!("acct-mark-label {r} {k}"));
                }
            }
        }
    }
}

/// The wall clock `secs` ahead ([`crate::chrome::WALL_AHEAD`]: the rail's
/// ages, a new minute on demand) until dropped, as it was then.
struct WallAhead(i64);

impl WallAhead {
    fn by(secs: i64) -> WallAhead {
        WallAhead(crate::chrome::WALL_AHEAD.with(|w| w.replace(w.get() + secs)))
    }
}

impl Drop for WallAhead {
    fn drop(&mut self) {
        crate::chrome::WALL_AHEAD.with(|w| w.set(self.0));
    }
}

/// Countdowns ask for no frames: at rest Usage asks none, and the
/// minute's report is one draw of the pane (the strip's labels placed
/// again once, for the new table); nothing between. The wall clock's
/// minute turns as the page settles (the rail writes its ages again, in
/// the setup's last frames): it leaves nothing for the rest to draw.
#[gpui_kit::test]
fn a_minute_is_one_pane_draw_and_rest_asks_nothing(cx: &mut TestAppContext) {
    for level in [crate::motion::Level::Full, crate::motion::Level::Reduced, crate::motion::Level::Off] {
        let (w, view) = window(cx);
        motion_level(cx, &view, level);
        open_usage(cx, w, &view);
        pane_at(cx, w, &view, 1640.);
        landed(cx, w, &view, Set::Every, Broker::Up);
        // Where CI met it by chance (runs 50453914808 and 50465332835):
        // the minute turning in the frames of the setup's last step.
        let _minute = WallAhead::by(60);
        wait(cx, w, &view, 3_000);
        let meters = |cx: &mut TestAppContext| {
            view.read_with(cx, |v, _| {
                (v.usage.pane_draws.get(), v.fx.usage.asked_frames.get(), v.accounts.settles.get(), v.fx.layer_paints.get())
            })
        };
        lights(cx, &view);
        let (d0, f0, s0, _) = meters(cx);
        for _ in 0..59 {
            wait(cx, w, &view, 1_000);
        }
        let (d, f, st, _) = meters(cx);
        assert_eq!((d, f, st), (d0, f0, s0), "{level:?}: a minute at rest: no draw, no frame, no new labels");
        assert_eq!(
            painted(cx, &view),
            0,
            "{level:?}: nothing of Usage's on the layer (it may paint as the window draws the rail's minute)"
        );
        let first = |cx: &mut TestAppContext| view.read_with(cx, |v, _| v.accounts.table.as_ref().unwrap().strip[0].first.clone());
        assert_eq!(first(cx), "first in 1h 12m");
        view.update(cx, |v, cx| {
            v.accounts.asking = true;
            v.apply_batch(vec![Event::AuthState { report: Box::new(fx::report_at(Set::Every, 60_000)), rejected: 0 }], cx);
        });
        settle(cx, w, 8);
        let (d1, f1, s1, _) = meters(cx);
        assert_eq!(first(cx), "first in 1h 11m", "{level:?}: the minute's report moved the countdowns");
        assert_eq!(d1 - d0, 1, "{level:?}: the minute is one pane draw");
        assert_eq!(f1, f0, "{level:?}: no frame asked at the display's rate");
        assert_eq!(s1 - s0, 1, "{level:?}: the labels placed once, for the new table");
        assert_eq!(lights(cx, &view), 0, "{level:?}: nothing changed a figure: nothing lit");
        for _ in 0..5 {
            wait(cx, w, &view, 1_000);
        }
        let (d, f, st, _) = meters(cx);
        assert_eq!((d, f, st, painted(cx, &view)), (d1, f1, s1, 0), "{level:?}: and at rest again");
    }
}

/// Pointing at a reset lights its login (a bar at its left edge), at a
/// login its resets: one draw of the pane, nothing on the layer; away,
/// unlit. A reset of a login folded to a line opens it when clicked.
#[gpui_kit::test]
fn pointing_at_a_reset_lights_its_login(cx: &mut TestAppContext) {
    use super::settings_continuity_tests::mouse;
    let (w, view) = window(cx);
    // Off: the scrollbar shows at once as the pointer comes (under Full it
    // fades in, the pane's frames, not the light's).
    motion_level(cx, &view, crate::motion::Level::Off);
    open_usage(cx, w, &view);
    pane_at(cx, w, &view, 1640.);
    landed(cx, w, &view, Set::Every, Broker::Up);
    wait(cx, w, &view, 3_000);
    let t = view.read_with(cx, |v, _| v.accounts.table.clone()).unwrap();
    let meters = |cx: &mut TestAppContext| view.read_with(cx, |v, _| (v.usage.pane_draws.get(), v.fx.usage.asked_frames.get()));
    let settles = |cx: &mut TestAppContext| view.read_with(cx, |v, _| v.accounts.settles.get());
    assert!(seen(cx, w, "acct-lit").is_none(), "nothing lit");
    lights(cx, &view);
    // inference2's 5h reset, on the strip.
    let k = t.strip[0].marks.iter().position(|m| m.text == "inference2").unwrap();
    let mark = bounds_of(cx, w, &format!("acct-mark 0 {k} inference2"));
    let (d0, f0) = meters(cx);
    let s0 = settles(cx);
    mouse(cx, w, mark.center(), false);
    settle(cx, w, 8);
    let i = t.logins.iter().position(|l| l.who() == "anthropic inference2").unwrap();
    assert_eq!(view.read_with(cx, |v, _| v.accounts.lit.clone()), Some(t.logins[i].key.clone()));
    let bar = bounds_of(cx, w, "acct-lit");
    let block = bounds_of(cx, w, &format!("acct-login {i} anthropic inference2"));
    assert!(
        bar.origin.y >= block.origin.y - px(0.5) && bar.origin.x < block.origin.x,
        "the bar at its login's left edge: {bar:?} {block:?}"
    );
    let (d1, f1) = meters(cx);
    assert_eq!((d1 - d0, f1), (1, f0), "one pane draw, no frame asked");
    assert_eq!(settles(cx), s0, "the labels not placed again: the same table, the same width");
    assert_eq!(lights(cx, &view), 0, "nothing lit on the layer");
    // Away from it, out of the pane: unlit, one draw.
    mouse(cx, w, gpui_kit::point(px(4.), px(4.)), false);
    settle(cx, w, 8);
    assert!(view.read_with(cx, |v, _| v.accounts.lit.is_none()) && seen(cx, w, "acct-lit").is_none());
    assert_eq!(meters(cx).0 - d1, 1);
    // A login in full: its resets lit.
    let b = bounds_of(cx, w, &format!("acct-login {i} anthropic inference2"));
    mouse(cx, w, b.center(), false);
    settle(cx, w, 8);
    assert_eq!(view.read_with(cx, |v, _| v.accounts.lit.clone()), Some(t.logins[i].key.clone()));
    // Straight from one login to the next under it: the one come to is told
    // first (drawn later), then the one left; it stays lit.
    let up = t.logins.iter().position(|l| l.who() == "anthropic work").unwrap();
    assert!(up < i, "work over inference2");
    let work = bounds_of(cx, w, &format!("acct-login {up} anthropic work"));
    mouse(cx, w, work.center(), false);
    settle(cx, w, 8);
    assert_eq!(view.read_with(cx, |v, _| v.accounts.lit.clone()), Some(t.logins[up].key.clone()));
    mouse(cx, w, b.center(), false);
    settle(cx, w, 8);
    assert_eq!(view.read_with(cx, |v, _| v.accounts.lit.clone()), Some(t.logins[i].key.clone()), "leaving work unlit nothing");
    assert_eq!(settles(cx), s0, "nor placed the labels again");
    // anthropic default is a line (eight logins, it has nothing to say):
    // its reset on the strip opens it.
    let j = t.logins.iter().position(|l| l.who() == "anthropic default").unwrap();
    assert!(seen(cx, w, &format!("acct-login {j} anthropic default")).is_none(), "a line");
    let k = t.strip[0].marks.iter().position(|m| m.text == "anthropic default").unwrap();
    super::settings_continuity_tests::click(cx, w, &format!("acct-mark 0 {k} anthropic default"));
    assert!(seen(cx, w, &format!("acct-login {j} anthropic default")).is_some(), "opened from its reset");
    // Its name folds it again.
    super::settings_continuity_tests::click(cx, w, "acct-who anthropic default");
    assert!(seen(cx, w, &format!("acct-login {j} anthropic default")).is_none(), "folded by its name");
}

/// Every state as the mock draws it: the figures of a login known, `—`
/// for one not; the header's count; OPEN ALL over four logins; the broker
/// down, every login a line, no strip, and the header says so.
#[gpui_kit::test]
fn every_state_is_said(cx: &mut TestAppContext) {
    let (w, view) = window(cx);
    motion_level(cx, &view, crate::motion::Level::Off);
    open_usage(cx, w, &view);
    pane_at(cx, w, &view, 1640.);
    landed(cx, w, &view, Set::Every, Broker::Up);
    for sel in [
        "acct-fig anthropic inference2 7d=7",
        "acct-fig openai-codex default 5h=0",
        "acct-fig anthropic work 7d fable=0",
        "acct-tally COOLING DOWN",
        "acct-tally ON COURSE TO RUN OUT",
        "acct-tally NOT READ",
        "acct-tally PACE NOT KNOWN",
        "acct-open-all O P E N   A L L",
        "acct-strip RESETS · NEXT 5 H",
        "acct-strip RESETS · NEXT 7 D",
        "acct-legend",
        "acct-key 3",
        "acct-count 8   L O G I N S   ·   4   K E Y S",
        "acct-credits openai-codex default=credits 51,380 · banked resets 2",
    ] {
        assert!(seen(cx, w, sel).is_some(), "{sel}");
    }
    let t = view.read_with(cx, |v, _| v.accounts.table.clone()).unwrap();
    for (i, l) in t.logins.iter().enumerate().skip(3) {
        assert!(seen(cx, w, &format!("usage-account-line {i} {}", l.tail.text)).is_some(), "{}: a line", l.who());
    }
    super::settings_continuity_tests::click(cx, w, "acct-open-all O P E N   A L L");
    assert!(seen(cx, w, "acct-fig anthropic default 5h=59").is_some(), "OPEN ALL: the quiet in full");
    assert!(seen(cx, w, "acct-fig openai-codex team 5h=—").is_some(), "a percent not read: a dash");
    assert!(seen(cx, w, "acct-open-all F O L D   T H E   Q U I E T").is_some());
    // The broker down.
    landed(cx, w, &view, Set::Every, Broker::Down);
    assert!(seen(cx, w, "acct-tally BROKER NOT ANSWERING").is_some());
    assert!(seen(cx, w, "acct-strip").is_none(), "no strip");
    assert!(seen(cx, w, "acct-count 8   L O G I N S   ·   —   K E Y S").is_some(), "keys not read: a dash, never 0");
    let t = view.read_with(cx, |v, _| v.accounts.table.clone()).unwrap();
    for (i, l) in t.logins.iter().enumerate() {
        assert!(l.tail.text.starts_with("— offline") || l.tail.text.starts_with("cooling"), "{}", l.tail.text);
        assert!(seen(cx, w, &format!("usage-account-line {i} {}", l.tail.text)).is_some());
    }
}

/// Haseeb: when each window resets is in its own row, for every window
/// of every login, healthy or used up, with nothing pointed at or opened:
/// the active login (the latest pick's), healthy and far from its limit,
/// says `resets in 2d 13h · Mon 00:59` whether drawn in full (three
/// logins) or folded to its line (eight; and the band folded under 900
/// px). A window the broker gave no reset says `reset not given`.
#[gpui_kit::test]
fn a_healthy_active_login_shows_when_it_resets(cx: &mut TestAppContext) {
    let (w, view) = window(cx);
    motion_level(cx, &view, crate::motion::Level::Off);
    open_usage(cx, w, &view);
    for (set, pane) in [(Set::Avante, 1640.), (Set::Every, 1640.), (Set::Every, 760.), (Set::Every, 480.)] {
        let (_, right) = pane_at(cx, w, &view, pane);
        landed(cx, w, &view, set, Broker::Up);
        let report = fx::report(set);
        let active = report.selections.iter().filter(|s| s.chosen.is_some()).max_by_key(|s| s.at_ms).expect("a pick");
        let t = view.read_with(cx, |v, _| v.accounts.table.clone()).unwrap();
        let l = t.logins.iter().find(|l| l.key.provider == active.provider && active.chosen.as_ref() == Some(&l.key.label)).unwrap();
        assert_eq!((l.who().as_str(), l.state), ("anthropic default", crate::accounts_model::State::Ok), "{set:?}: healthy");
        assert!(l.wins.iter().all(|x| !x.at_limit && x.left.is_some_and(|left| left > 50.)), "{set:?}: far from its limit");
        assert!(
            view.read_with(cx, |v, _| v.accounts.lit.is_none() && v.accounts.open.is_empty() && !v.accounts.all),
            "nothing pointed at or opened"
        );
        let in_full = seen(cx, w, &format!("acct-login 0 {}", l.who())).is_some() || t.logins.len() <= 4;
        for x in &l.wins {
            let text = x.resets.text();
            assert!(text.starts_with("resets in "), "{set:?} {}: {text}", x.label);
            let b = bounds_of(cx, w, &format!("acct-reset {} {}={text}", l.who(), x.label));
            assert!(f32::from(b.size.width) > 150. && f32::from(b.size.height) >= 15., "{pane} px: drawn whole: {b:?}");
            assert!(f32::from(b.origin.x + b.size.width) <= right + 0.5, "{pane} px: inside the pane: {b:?}");
        }
        if set == Set::Avante {
            assert!(in_full, "three logins: in full");
            assert!(seen(cx, w, "acct-reset anthropic default 7d=resets in 2d 13h · Mon 00:59").is_some());
        } else {
            assert!(seen(cx, w, &format!("usage-account-line 4 {}", l.tail.text)).is_some(), "{pane} px: folded to its line");
            assert!(seen(cx, w, "acct-reset anthropic default 5h=resets in 2h 14m · Fri 13:51").is_some());
            assert!(seen(cx, w, "acct-reset openai-codex team 7d=reset not given").is_some(), "{pane} px: none given, said");
        }
        // Every window of every login, in its row.
        for o in &t.logins {
            for x in &o.wins {
                let sel = format!("acct-reset {} {}={}", o.who(), x.label, x.resets.text());
                assert!(seen(cx, w, &sel).is_some(), "{set:?} at {pane} px: {sel}");
            }
        }
    }
}

/// A line's words (a stale login's long why) wrap in their own width: at
/// 1100 and 1640 px, open or folded, never back over its windows.
#[gpui_kit::test]
fn a_lines_words_never_cover_its_windows(cx: &mut TestAppContext) {
    let (w, view) = window(cx);
    motion_level(cx, &view, crate::motion::Level::Off);
    open_usage(cx, w, &view);
    for (pane, shut) in [(1640., false), (1640., true), (1100., false), (1100., true)] {
        let (_, right) = pane_at(cx, w, &view, pane);
        view.update(cx, |v, cx| {
            v.panels.usage_folds = v.panels.usage_folds.with(crate::usage::Band::Accounts, shut);
            v.views_changed(cx);
        });
        landed(cx, w, &view, Set::Every, Broker::Up);
        assert_eq!(seen(cx, w, "usage-accounts-folded").is_some(), shut, "{pane} px: folded {shut}");
        let t = view.read_with(cx, |v, _| v.accounts.table.clone()).unwrap();
        let stale = t.logins.iter().find(|l| l.who() == "anthropic night").expect("the stale login");
        assert!(stale.tail.text.len() > 60 && !stale.wins.is_empty(), "a long why beside windows");
        let mut lines = 0;
        for l in t.logins.iter().filter(|l| !l.wins.is_empty()) {
            let Some(tail) = seen(cx, w, &format!("acct-tail {}", l.who())) else { continue };
            lines += 1;
            let x = f32::from(tail.origin.x);
            assert!(x + f32::from(tail.size.width) <= right + 0.5, "{pane} px: {}'s words inside the pane: {tail:?}", l.who());
            for win in &l.wins {
                let r = bounds_of(cx, w, &format!("acct-reset {} {}={}", l.who(), win.label, win.resets.text()));
                assert!(
                    x >= f32::from(r.origin.x + r.size.width),
                    "{pane} px, folded {shut}: {}'s words {tail:?} over its {} reset {r:?}",
                    l.who(),
                    win.label
                );
            }
        }
        assert!(lines >= 3 && seen(cx, w, "acct-tail anthropic night").is_some(), "{pane} px: the lines, the stale one with them");
    }
}

/// Under 900 px the band arrives folded: its strip over a line a login.
#[gpui_kit::test]
fn under_900_the_band_arrives_folded_with_its_strip(cx: &mut TestAppContext) {
    let (w, view) = window(cx);
    motion_level(cx, &view, crate::motion::Level::Off);
    view.update(cx, |v, cx| v.open_view(Kind::Usage, cx));
    settle(cx, w, 8);
    pane_at(cx, w, &view, 760.);
    landed(cx, w, &view, Set::Every, Broker::Up);
    assert!(seen(cx, w, "usage-band accounts folded").is_some());
    assert!(seen(cx, w, "usage-accounts-folded").is_some() && seen(cx, w, "acct-strip").is_some());
    assert!(seen(cx, w, "acct-keys-line").is_some());
    let t = view.read_with(cx, |v, _| v.accounts.table.clone()).unwrap();
    for (i, l) in t.logins.iter().enumerate() {
        assert!(seen(cx, w, &format!("usage-account-line {i} {}", l.tail.text)).is_some(), "{}", l.who());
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
    assert_eq!(t.columns, ["7d", "7d fable"]);
    let mut lefts: Vec<(String, Vec<&str>)> =
        t.logins.iter().map(|l| (l.who(), l.wins.iter().map(|w| w.figure.as_str()).collect())).collect();
    lefts.sort();
    assert_eq!(
        lefts,
        [
            ("anthropic default".to_string(), vec!["100", "100"]),
            ("anthropic work".to_string(), vec!["75", "90"]),
            ("openai-codex default".to_string(), vec!["0"])
        ]
    );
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

/// The faces the band's words are set in.
#[derive(Clone, Copy, Debug)]
enum Face {
    /// Hybrid Mono 400 12 px: the band's words.
    Mono,
    /// Hybrid Display 600 at a size: labels and figures.
    Display(f32),
}

/// The words `text` where `sel` drew them: their box, asserted as wide as
/// the words shaped in `face` (the words themselves, not a box around
/// them); `wraps`: they may wrap, so as wide as the line they take.
fn words_at(cx: &mut TestAppContext, w: AnyWindowHandle, sel: &str, text: &str, face: Face, wraps: bool) -> Bounds<Pixels> {
    let b = bounds_of(cx, w, sel);
    let shaped = cx
        .update_window(w, |_, window, _| {
            let (family, size, weight) = match face {
                Face::Mono => (crate::fonts::MONO, 12., gpui_kit::FontWeight::NORMAL),
                Face::Display(size) => (crate::fonts::DISPLAY, size, gpui_kit::FontWeight::SEMIBOLD),
            };
            let run = gpui_kit::TextRun {
                len: text.len(),
                font: gpui_kit::Font { weight, ..gpui_kit::font(family) },
                color: gpui_kit::Hsla::default(),
                background_color: None,
                underline: None,
                strikethrough: None,
            };
            f32::from(window.text_system().shape_line(text.to_string().into(), px(size), &[run], None).width)
        })
        .expect("the window");
    let width = f32::from(b.size.width);
    if wraps && f32::from(b.size.height) > 17. {
        assert!(width < shaped + 1., "{sel}: wrapped in its width {b:?} ({shaped} px on one line)");
    } else {
        assert!((width - shaped).abs() < 1., "{sel}: its box {b:?} is the words ({shaped} px)");
    }
    b
}

fn within(inner: &Bounds<Pixels>, outer: &Bounds<Pixels>) -> bool {
    inner.left() >= outer.left() - px(0.5)
        && inner.right() <= outer.right() + px(0.5)
        && inner.top() >= outer.top() - px(0.5)
        && inner.bottom() <= outer.bottom() + px(0.5)
}

/// Every word of a window drawn in full stays in its column, and no
/// column runs into the next or past the pane, at a split's pane (320
/// px), a narrow centre (480), 760, 1100 and 1640 px with every login
/// opened (four windows across at 1100: Shady #163 finding 3), at 11:37,
/// at 12:50 (a reset due, not read since), with a reset under a minute
/// away, and with one dated a week out (`resets in 6d 23h · Dec 14
/// 00:59`): the words' own boxes, measured.
#[gpui_kit::test]
fn a_windows_words_stay_in_its_column(cx: &mut TestAppContext) {
    use crate::accounts_model::{DAY, HOUR, MIN};
    let (w, view) = window(cx);
    open_usage(cx, w, &view);
    let (mut soon, mut dated, mut due) = (0, 0, 0);
    for pane in [320., 480., 760., 1100., 1640.] {
        let (_, right) = pane_at(cx, w, &view, pane);
        let pane_box = Bounds { origin: gpui_kit::point(px(right - pane), px(-1e6)), size: size(px(pane), px(2e6)) };
        for step in [0, 73 * MIN, 2 * HOUR + 13 * MIN + 30_000, 2 * DAY + 13 * HOUR + 30 * MIN] {
            landed_at(cx, w, &view, Set::Every, Broker::Up, step);
            view.update(cx, |v, cx| {
                v.accounts.all = true;
                v.accounts.open.clear();
                v.accounts_drawn(cx);
            });
            settle(cx, w, 8);
            let t = view.read_with(cx, |v, _| v.accounts.table.clone()).unwrap();
            let mut drawn = 0;
            for (i, l) in t.logins.iter().enumerate() {
                if seen(cx, w, &format!("acct-login {i} {}", l.who())).is_none() {
                    assert!(!l.drawable, "{pane} px +{step}: OPEN ALL opens {}", l.who());
                    continue;
                }
                drawn += 1;
                let cols: Vec<Bounds<Pixels>> =
                    l.wins.iter().map(|x| bounds_of(cx, w, &format!("acct-win {} {}", l.who(), x.label))).collect();
                for (a, x) in cols.iter().zip(&l.wins) {
                    assert!(within(a, &pane_box), "{pane} px +{step}: {} {} inside the pane: {a:?}", l.who(), x.label);
                    for b in cols.iter().filter(|b| *b != a) {
                        assert!(!a.intersects(b), "{pane} px +{step}: {} {} {a:?} runs into {b:?}", l.who(), x.label);
                    }
                }
                for (col, x) in cols.iter().zip(&l.wins) {
                    let mut pieces = vec![
                        (crate::usage::tracked(&x.label), Face::Display(12.), false),
                        (x.figure.clone(), Face::Display(22.), false),
                        (x.why.clone().unwrap_or_else(|| "left".into()), Face::Mono, false),
                    ];
                    let (lead, rest) = x.resets.pieces();
                    soon += usize::from(lead == "resets in under 1m");
                    dated += usize::from(rest.as_ref().is_some_and(|r| r.starts_with("· Dec")));
                    due += usize::from(x.resets == crate::accounts_model::Resets::Due);
                    pieces.push((lead, Face::Mono, false));
                    pieces.extend(rest.map(|r| (r, Face::Mono, false)));
                    if !x.words.key.is_empty() {
                        pieces.push((crate::usage::tracked(x.words.key), Face::Display(12.), false));
                    }
                    if !x.words.what.is_empty() {
                        pieces.push((x.words.what.clone(), Face::Mono, true));
                    }
                    let mut boxes: Vec<(String, Bounds<Pixels>)> = Vec::new();
                    for (text, face, wraps) in pieces {
                        let sel = format!("acct-text {} {}={text}", l.who(), x.label);
                        let b = words_at(cx, w, &sel, &text, face, wraps);
                        assert!(within(&b, col), "{pane} px +{step}: “{text}” {b:?} outside its column {col:?}");
                        for (o, ob) in &boxes {
                            assert!(!b.intersects(ob), "{pane} px +{step}: “{text}” {b:?} over “{o}” {ob:?}");
                        }
                        boxes.push((text, b));
                    }
                }
            }
            assert!(drawn >= 5, "{pane} px +{step}: every login with windows in full");
        }
    }
    assert!(soon >= 5 && dated >= 5 && due >= 5, "under a minute ({soon}), a week out ({dated}) and due ({due}), at every width");
}

/// A dash in a folded line says why, as in full (Shady #163 finding 2):
/// folded as the quiet are over four logins, folded by hand, and with the
/// band folded under 900 px; its box between its figure and its reset. A
/// stale login's windows say it once, in their reset.
#[gpui_kit::test]
fn a_folded_dash_says_why(cx: &mut TestAppContext) {
    let (w, view) = window(cx);
    open_usage(cx, w, &view);
    let check = |cx: &mut TestAppContext, how: &str| {
        let why = words_at(cx, w, "acct-why openai-codex team 5h=not given", "not given", Face::Mono, false);
        let reset = words_at(cx, w, "acct-text openai-codex team 5h=resets in 1h 31m", "resets in 1h 31m", Face::Mono, false);
        assert!(
            why.right() <= reset.left() || why.bottom() <= reset.top(),
            "{how}: the why {why:?} before its reset {reset:?}, not over it"
        );
        assert!(seen(cx, w, "acct-why anthropic night 5h=stale").is_none(), "{how}: stale, said by its reset");
        assert!(seen(cx, w, "acct-reset anthropic night 5h=reset unknown · stale").is_some(), "{how}");
    };
    pane_at(cx, w, &view, 1640.);
    landed(cx, w, &view, Set::Every, Broker::Up);
    assert!(seen(cx, w, "acct-login 3 openai-codex team").is_none(), "the quiet folded");
    check(cx, "folded as quiet");
    super::settings_continuity_tests::click(cx, w, "acct-who openai-codex team");
    assert!(seen(cx, w, "acct-login 3 openai-codex team").is_some(), "opened by hand");
    assert!(seen(cx, w, "acct-why openai-codex team 5h=not given").is_none(), "in full: in its head");
    words_at(cx, w, "acct-text openai-codex team 5h=not given", "not given", Face::Mono, false);
    super::settings_continuity_tests::click(cx, w, "acct-who openai-codex team");
    check(cx, "folded by hand");
    pane_at(cx, w, &view, 760.);
    view.update(cx, |v, cx| {
        v.panels.usage_folds = v.panels.usage_folds.with(crate::usage::Band::Accounts, true);
        v.views_changed(cx);
    });
    landed(cx, w, &view, Set::Every, Broker::Up);
    assert!(seen(cx, w, "usage-accounts-folded").is_some());
    check(cx, "the band folded");
}

/// The clock's labels clear NOW's and each other, whole on the clock, at
/// a split's pane, a narrow centre and 760 px, at 11:37, 11:57, 12:20 (13:00
/// would cross NOW 12:20 at 480 px: Shady #163 finding 4) and 12:27: the
/// words' own boxes, measured.
#[gpui_kit::test]
fn the_clocks_labels_clear_now_at_every_width(cx: &mut TestAppContext) {
    use crate::accounts_model::MIN;
    let (w, view) = window(cx);
    open_usage(cx, w, &view);
    for pane in [320., 480., 760.] {
        pane_at(cx, w, &view, pane);
        for step in [0, 20 * MIN, 43 * MIN, 50 * MIN] {
            landed_at(cx, w, &view, Set::Every, Broker::Up, step);
            let t = view.read_with(cx, |v, _| v.accounts.table.clone()).unwrap();
            assert_eq!(t.strip.len(), 2, "{pane} px +{step}");
            for (r, row) in t.strip.iter().enumerate() {
                let axis = bounds_of(cx, w, &format!("acct-axis {r}"));
                let now = words_at(cx, w, &format!("acct-now {r}"), &format!("N O W  {}", row.now), Face::Display(12.), false);
                let mut taken = vec![("NOW".to_string(), now)];
                for tk in &row.ticks {
                    let sel = format!("acct-tick {r} {}", tk.label);
                    if seen(cx, w, &sel).is_none() {
                        continue;
                    }
                    let b = words_at(cx, w, &sel, &tk.label, Face::Mono, false);
                    assert!(
                        b.left() >= axis.left() - px(0.5) && b.right() <= axis.right() + px(0.5),
                        "{pane} px +{step}: {} {b:?} on {axis:?}",
                        tk.label
                    );
                    for (o, ob) in &taken {
                        assert!(!b.intersects(ob), "{pane} px +{step}: {} {b:?} over {o} {ob:?}", tk.label);
                    }
                    taken.push((tk.label.clone(), b));
                }
                assert!(taken.len() >= 3, "{pane} px +{step}: row {r} keeps labels: {taken:?}");
            }
        }
    }
}

/// The last picks' words never meet their age or their model, at a
/// split's pane, a narrow centre, 760, 1100 (the picks beside the keys)
/// and 1640 px: `none: all_cooling_down (default cooling_down)` wraps in
/// its own width (the 480 px still of round 2 showed it over `1h 04m
/// ago`), and at 320 px, where beside the model and age is 63 px and
/// `anthropic` is 72, whose pick it was goes under them. The words' own
/// boxes, measured.
#[gpui_kit::test]
fn a_picks_words_never_run_over_its_age(cx: &mut TestAppContext) {
    let (w, view) = window(cx);
    open_usage(cx, w, &view);
    for pane in [320., 480., 760., 1100., 1640.] {
        let (_, right) = pane_at(cx, w, &view, pane);
        landed(cx, w, &view, Set::Every, Broker::Up);
        let t = view.read_with(cx, |v, _| v.accounts.table.clone()).unwrap();
        assert!(t.picks.iter().any(|k| k.what.tone != crate::accounts::Tone::Plain), "a pick that failed, long");
        for (i, k) in t.picks.iter().enumerate() {
            let row = bounds_of(cx, w, &format!("acct-pick {i}"));
            let model = bounds_of(cx, w, &format!("acct-pick-model {i}"));
            let age = words_at(cx, w, &format!("acct-pick-age {i}"), &k.age, Face::Mono, false);
            let mut words = vec![(k.what.text.clone(), words_at(cx, w, &format!("acct-pick-what {i}"), &k.what.text, Face::Mono, true))];
            if k.what.tone == crate::accounts::Tone::Plain {
                // Its own box: a word that cannot shrink is its words.
                words.push((k.provider.clone(), bounds_of(cx, w, &format!("acct-pick-provider {i}"))));
            }
            for (text, b) in &words {
                assert!(!b.intersects(&age), "{pane} px: pick {i}'s “{text}” {b:?} meets its age {age:?}");
                assert!(!b.intersects(&model), "{pane} px: pick {i}'s “{text}” {b:?} meets its model {model:?}");
                assert!(within(b, &row) && b.right() <= px(right) + px(0.5), "{pane} px: pick {i}'s “{text}” {b:?} outside {row:?}");
            }
            assert!(!model.intersects(&age), "{pane} px: pick {i}'s model {model:?} meets its age {age:?}");
            assert!(age.right() <= px(right) + px(0.5), "{pane} px: pick {i}'s age {age:?} inside the pane");
        }
    }
}

/// The header's counts stay in the band's margin: at 1100 px it is 168 px
/// wide and `1 ON COURSE TO RUN OUT` (197 px with its square) or `BROKER
/// NOT ANSWERING` wraps between its words, never past the margin into the
/// strip; at 1640 and under 900 px they fit as they are. Each word's own
/// box, measured.
#[gpui_kit::test]
fn the_headers_counts_stay_in_the_margin(cx: &mut TestAppContext) {
    let (w, view) = window(cx);
    open_usage(cx, w, &view);
    for (pane, broker) in [(1100., Broker::Up), (1100., Broker::Down), (1640., Broker::Up), (480., Broker::Up)] {
        let (_, right) = pane_at(cx, w, &view, pane);
        landed(cx, w, &view, Set::Every, broker);
        let t = view.read_with(cx, |v, _| v.accounts.table.clone()).unwrap();
        let body = bounds_of(cx, w, "usage-accounts");
        let mut lines = 0;
        for x in &t.tally {
            let text = match x.n {
                Some(n) => format!("{n}   {}", crate::usage::tracked(x.text)),
                None => crate::usage::tracked(x.text),
            };
            let mut tops = Vec::new();
            for (k, word) in text.split("   ").enumerate() {
                let b = words_at(cx, w, &format!("acct-tally-word {} {k}", x.text), word, Face::Display(12.), false);
                if pane >= 900. {
                    assert!(b.right() <= body.left(), "{pane} px: “{word}” of {} {b:?} past the margin into {body:?}", x.text);
                }
                assert!(b.right() <= px(right) + px(0.5), "{pane} px: “{word}” {b:?} inside the pane");
                tops.push(b.top());
            }
            tops.dedup();
            lines += tops.len();
        }
        if pane == 1100. {
            assert!(lines > t.tally.len(), "1100 px: a count wraps between its words ({lines} lines for {})", t.tally.len());
        }
    }
}

/// A track lights what is left: its spent bricks from the left in `line`,
/// what is left after them lit (`s1` in plain ink), the brick at the point
/// split; the quads painted, counted.
#[gpui_kit::test]
fn a_track_lights_what_is_left(cx: &mut TestAppContext) {
    use crate::beat::scene;
    let (w, view) = window(cx);
    open_usage(cx, w, &view);
    pane_at(cx, w, &view, 1640.);
    landed(cx, w, &view, Set::Every, Broker::Up);
    let t = view.read_with(cx, |v, _| v.accounts.table.clone()).unwrap();
    let (full, _) = view.read_with(cx, |v, _| crate::accounts_model::split(&t.logins, &v.accounts.open, v.accounts.all));
    let mut found = None;
    for &i in &full {
        for win in &t.logins[i].wins {
            if found.is_none() && win.tone == crate::accounts::Tone::Plain && win.used.is_some_and(|u| u > 10. && u < 90.) {
                found = Some((t.logins[i].who(), win.label.clone(), win.used.unwrap()));
            }
        }
    }
    let (who, label, used) = found.expect("a plain window in use, in full");
    let col = bounds_of(cx, w, &format!("acct-win {who} {label}"));
    let col = scene::rect([f32::from(col.origin.x), f32::from(col.origin.y), f32::from(col.size.width), f32::from(col.size.height)]);
    let tall: Vec<scene::Painted> = scene::quads(cx, w)
        .into_iter()
        .filter(|q| q.solid.is_some() && scene::within(q.bounds, col, 0.5) && (q.bounds[3] - q.bounds[1] - 16.).abs() < 0.01)
        .collect();
    let top = tall.iter().map(|q| q.bounds[1]).fold(f32::MAX, f32::min);
    let mut track: Vec<scene::Painted> = tall.into_iter().filter(|q| (q.bounds[1] - top).abs() < 0.01).collect();
    track.sort_by(|a, b| a.bounds[0].total_cmp(&b.bounds[0]).then(a.rank.cmp(&b.rank)));
    let p = cx.update(|cx| crate::theme::palette(cx));
    let u = used / 100.;
    let spent = (0..20).filter(|&i| f64::from(i + 1) / 20. <= u + 1e-9).count();
    let left = (0..20).filter(|&i| f64::from(i) / 20. >= u - 1e-9).count();
    let split = 20 - spent - left;
    let of = |c| track.iter().filter(|q| q.solid == Some(c)).count();
    assert_eq!(
        (of(p.line), of(p.s1)),
        (spent + split, left + split),
        "{who} {label}, {used}% used: {spent} spent, {left} lit, {split} split"
    );
    assert_eq!(track.first().and_then(|q| q.solid), Some(p.line), "{who} {label}: spent from the left");
    assert_eq!(track.last().and_then(|q| q.solid), Some(p.s1), "{who} {label}: what is left lit at the right");
}

/// A read of the broker that changed a figure lights it on Usage's layer,
/// as a read of the store does (Full, Reduced), and the comet runs the
/// header while the broker is read (Full); at Off nothing is lit, and
/// nothing of it comes back with Full.
#[gpui_kit::test]
fn a_broker_read_lights_what_changed(cx: &mut TestAppContext) {
    use crate::motion::Level;
    for level in [Level::Full, Level::Reduced, Level::Off] {
        let (w, view) = window(cx);
        motion_level(cx, &view, level);
        open_usage(cx, w, &view);
        pane_at(cx, w, &view, 1640.);
        landed(cx, w, &view, Set::Every, Broker::Up);
        wait(cx, w, &view, 3_000);
        lights(cx, &view);
        let figures = |cx: &mut TestAppContext| {
            view.read_with(cx, |v, _| {
                let t = v.accounts.table.clone().unwrap();
                t.logins.iter().flat_map(|l| l.wins.iter().map(|w| w.figure.clone())).collect::<Vec<_>>()
            })
        };
        let was = figures(cx);
        // The next read finds more used (the mock's PLAY › a read lands).
        view.update(cx, |v, cx| {
            v.accounts.source = Some(std::sync::Arc::new(Canned { set: Set::Every, broker: Broker::Up, reads: 1 }));
            v.accounts.read_at = None;
            v.accounts.asking = true;
            v.apply_batch(vec![Event::AuthState { report: Box::new(fx::report_at(Set::Every, 0)), rejected: 0 }], cx);
        });
        settle(cx, w, 8);
        assert_ne!(figures(cx), was, "{level:?}: the read changed figures");
        if level == Level::Off {
            motion_level(cx, &view, Level::Full);
        }
        for _ in 0..90 {
            fluid_frame(cx, w, &view);
        }
        let log = view.update(cx, |v, _| v.fx.usage.log.borrow_mut().replace(Vec::new()).unwrap_or_default());
        let lit = log.iter().flat_map(|f| f.lights.iter()).filter(|l| l.0.band == crate::usage::Band::Accounts).count();
        let comet = log.iter().any(|f| !f.comet.is_empty());
        match level {
            Level::Full => assert!(lit > 0 && comet, "Full: lit {lit}, comet {comet}"),
            Level::Reduced => assert!(lit > 0 && !comet, "Reduced: lit {lit}, comet {comet}"),
            Level::Off => assert_eq!((lit, comet), (0, false), "Off, then Full: nothing lit, no comet"),
        }
    }
}
