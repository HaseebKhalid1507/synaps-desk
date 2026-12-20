//! app-control family 2: segments (DESIGN v4.1 §6, "Effects and input,
//! segmented differential"). A segment starts at a human destination
//! selection (here: the user's P0, its composer holding a draft) and is
//! run twice, with its agent step and without it. A fresh key, 0 ms,
//! 1 ms, 801 ms and 10 s after the step, reaches the same handler and
//! target in both runs: what has the keys after it, the composer's text,
//! the frames the user's chat sent to the daemon, the focused pane, and
//! whether a palette or a Find bar opened.
//!
//! The agent steps are one of each kind the harness admits: a layout
//! verb on a pane beside the user's (`pane.split`), a scroll there
//! (`scroll.to`), and a show by the navigation path with its attach in
//! flight (`session.open`). The keys are those of §6 that the user's
//! composer pane takes: Esc, Ctrl/Cmd+Enter, Tab, composer Enter, and Esc
//! Esc. (Space on Allow all and a secret field's Enter need a prompt in
//! the user's pane: `control_ui_tests`' G2 cases keep a prompt's pane
//! out of every agent step.)

use std::io::BufRead as _;
use std::time::Duration;

use gpui_kit::{AnyWindowHandle, AppContext as _, Entity, Focusable as _, TestAppContext, VisualTestContext};
use serde_json::Value;

use super::nav_tests::{C, a_and_b_and_more};
use super::ui_tests::{P0, P1, agent};
use super::*;
use crate::split_motion_tests::{Conn, frame};

/// The delays after the agent's step, as §6 lists them.
const AFTER: [Duration; 4] = [Duration::ZERO, Duration::from_millis(1), Duration::from_millis(801), Duration::from_secs(10)];

/// The agent's step in a segment.
#[derive(Clone, Copy, Debug)]
enum Step {
    Split,
    Scroll,
    Open,
}

impl Step {
    fn verb(self) -> Verb {
        match self {
            Step::Split => Verb::PaneSplit { pane: P1, side: Some(crate::split::Side::Down) },
            Step::Scroll => Verb::ScrollTo { pane: P1, to: To::Top },
            Step::Open => Verb::SessionOpen { session: C.into(), pane: P1 },
        }
    }
}

/// Where a key went, and what it did there.
#[derive(Debug, PartialEq)]
struct Reached {
    keys: &'static str,
    composer: String,
    sent: Vec<String>,
    focused: PaneId,
    palette: bool,
    find: bool,
}

/// The kinds of frame the user's chat sent the daemon since last asked.
fn sent(a: &mut Conn) -> Vec<String> {
    let _ = a.r.get_ref().set_read_timeout(Some(Duration::from_millis(150)));
    let mut out = Vec::new();
    let mut line = String::new();
    while matches!(a.r.read_line(&mut line), Ok(k) if k > 0) {
        if let Ok(v) = serde_json::from_str::<Value>(&line) {
            out.push(v.get("type").and_then(Value::as_str).unwrap_or("?").to_string());
        }
        line.clear();
    }
    out
}

fn reached(cx: &mut TestAppContext, w: AnyWindowHandle, view: &Entity<AppView>, a: &mut Conn) -> Reached {
    let sent = sent(a);
    cx.update_window(w, |_, window, cx| {
        view.update(cx, |v, cx| {
            let p = &v.panes.cur;
            let keys = if p.composer.read(cx).focus_handle(cx).is_focused(window) {
                "composer"
            } else if p.search.input.as_ref().is_some_and(|i| i.read(cx).focus_handle(cx).is_focused(window)) {
                "find"
            } else if v.focus.is_focused(window) {
                "root"
            } else if window.focused(cx).is_some() {
                "elsewhere"
            } else {
                "none"
            };
            Reached {
                keys,
                composer: p.composer.read(cx).value().to_string(),
                sent,
                focused: v.panes.focused,
                palette: v.palette.is_some(),
                find: p.search.open,
            }
        })
    })
    .expect("the window")
}

/// One segment: the user's P0 composer holds a draft and has the keys;
/// the agent's `step` (or none), `after` it the key `k`.
fn segment(cx: &mut TestAppContext, step: Option<Step>, after: Duration, k: &str) -> Reached {
    let name = format!("f2-seg-{}-{step:?}-{}", k.replace(' ', "_"), after.as_millis());
    let ((w, view, _client, mut a, _b, _events), _attaches) = a_and_b_and_more(cx, &name);
    cx.update_window(w, |_, window, cx| {
        view.update(cx, |v, cx| {
            v.panes.cur.composer.update(cx, |x, cx| x.set_value("a draft", window, cx));
            let h = v.panes.cur.composer.read(cx).focus_handle(cx);
            window.focus(&h, cx);
        })
    })
    .expect("the window");
    frame(cx, w);
    let _ = sent(&mut a);
    if let Some(s) = step {
        // The pointer is elsewhere (G5's lease would refuse the turn).
        view.update(cx, |v, _| v.lane.pointer = None);
        agent(cx, w, &view, &s.verb()).unwrap_or_else(|e| panic!("{s:?}: {e:?}"));
    }
    if !after.is_zero() {
        cx.executor().advance_clock(after);
        frame(cx, w);
    }
    VisualTestContext::from_window(w, cx).simulate_keystrokes(k);
    frame(cx, w);
    let out = reached(cx, w, &view, &mut a);
    assert_eq!(out.focused, P0, "{name}: the user's pane keeps the focus");
    out
}

/// `k`, after each step at each delay, reaches what it reaches with no
/// agent step.
fn same_with_and_without(cx: &mut TestAppContext, k: &str) {
    for after in AFTER {
        let alone = segment(cx, None, after, k);
        for step in [Step::Split, Step::Scroll, Step::Open] {
            assert_eq!(segment(cx, Some(step), after, k), alone, "{k:?} {}ms after {step:?}", after.as_millis());
        }
    }
}

#[gpui_kit::test]
fn esc_after_an_agent_step_reaches_what_it_would_have(cx: &mut TestAppContext) {
    same_with_and_without(cx, "escape");
}

#[gpui_kit::test]
fn esc_esc_after_an_agent_step_reaches_what_it_would_have(cx: &mut TestAppContext) {
    same_with_and_without(cx, "escape escape");
}

#[gpui_kit::test]
fn ctrl_enter_after_an_agent_step_reaches_what_it_would_have(cx: &mut TestAppContext) {
    same_with_and_without(cx, if cfg!(target_os = "macos") { "cmd-enter" } else { "ctrl-enter" });
}

#[gpui_kit::test]
fn tab_after_an_agent_step_reaches_what_it_would_have(cx: &mut TestAppContext) {
    same_with_and_without(cx, "tab");
}

#[gpui_kit::test]
fn composer_enter_after_an_agent_step_reaches_what_it_would_have(cx: &mut TestAppContext) {
    same_with_and_without(cx, "enter");
}
