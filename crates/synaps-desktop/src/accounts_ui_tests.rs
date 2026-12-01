//! Usage's ACCOUNTS block in the window: asked for as Usage comes on
//! screen and every minute while it stays, never while it is hidden (a
//! session's tab in front, a closed tab, the window hidden); a reply draws
//! the Usage pane and builds no transcript row; an older daemon's answer
//! is said.

use std::time::Duration;

use gpui_kit::{AnyWindowHandle, Entity, TestAppContext, VisualTestContext};
use synaps_client::{AuthStateError, Event};

use super::*;
use crate::app::AppView;
use crate::tabs::Kind;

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

fn open_usage(cx: &mut TestAppContext, w: AnyWindowHandle, view: &Entity<AppView>) {
    view.update(cx, |v, cx| v.open_view(Kind::Usage, cx));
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
    let connected = || {
        Event::Status(synaps_client::Status::Connected { daemon_version: "0.12.0".into(), profile: None, pid: 7, features: vec![] })
    };
    open_usage(cx, w, &view);
    assert_eq!(asks(cx, &view), 1);
    view.update(cx, |v, cx| v.apply_batch(vec![connected()], cx));
    settle(cx, w, 8);
    assert_eq!(asks(cx, &view), 2, "connected again: asked at once");
    front(cx, w, &view, 0);
    view.update(cx, |v, cx| v.apply_batch(vec![connected()], cx));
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
