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
//! Esc.
//!
//! And the two §6 keys a prompt takes (Shady #238: "no exemption from
//! G2"): a segment that starts at the user's selection of the pane whose
//! prompt waits (G2 freezes it), the keys on the card's Allow all box or
//! in its secret field with the answer typed. The agent steps go to the
//! pane beside it. Space on the box, or Enter in the field, then reaches
//! the same handler as with no step: the box checked, the answer sent,
//! the keys where they were.

use std::io::BufRead as _;
use std::time::Duration;

use gpui_kit::{AnyWindowHandle, AppContext as _, Entity, Focusable as _, TestAppContext, VisualTestContext};
use serde_json::{Value, json};

use super::nav_tests::{C, a_and_b_and_more};
use super::ui_tests::{P0, P1, a_and_b_with, agent, poll, world};
use super::*;
use crate::split_motion_tests::{A, B, Conn, attached, frame};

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
    /// The step, on `pane`.
    fn verb(self, pane: PaneId) -> Verb {
        match self {
            Step::Split => Verb::PaneSplit { pane, side: Some(crate::split::Side::Down) },
            Step::Scroll => Verb::ScrollTo { pane, to: To::Top },
            Step::Open => Verb::SessionOpen { session: C.into(), pane },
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

/// The kinds of frame the user's chat sent the daemon since last asked: a
/// command by its name (`cmd:answer`).
fn sent(a: &mut Conn) -> Vec<String> {
    let _ = a.r.get_ref().set_read_timeout(Some(Duration::from_millis(150)));
    let mut out = Vec::new();
    let mut line = String::new();
    while matches!(a.r.read_line(&mut line), Ok(k) if k > 0) {
        if let Ok(v) = serde_json::from_str::<Value>(&line) {
            let kind = v.get("type").and_then(Value::as_str).unwrap_or("?");
            match v["cmd"]["cmd"].as_str() {
                Some(cmd) if kind == "cmd" => out.push(format!("cmd:{cmd}")),
                _ => out.push(kind.to_string()),
            }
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
        agent(cx, w, &view, &s.verb(P1)).unwrap_or_else(|e| panic!("{s:?}: {e:?}"));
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

// ---- the prompt's keys: Space on Allow all, a secret field's Enter ----

/// The prompt waiting in the pane the user selects, and the key it takes.
#[derive(Clone, Copy, Debug)]
enum Card {
    /// A tool call's confirm, Allow all offered (this client owns the
    /// input); the keys on its box; Space.
    AllowAll,
    /// A secret prompt; its field has the keys and the answer typed;
    /// Enter.
    Secret,
}

impl Card {
    /// B's `Attached`, its prompt #7 waiting: the confirm with its scope
    /// (what Allow all would latch), or the secret.
    fn attached(self) -> Value {
        let mut b = attached(B, Some(7));
        match self {
            Card::AllowAll => b["pending_prompts"][0]["confirm_scope"] = json!({"extensions": ["guard"], "tool": "edit"}),
            Card::Secret => {
                b["pending_prompts"][0] = json!({"id": 7, "kind": "secret", "title": "Password", "prompt": "The vault's password"});
            }
        }
        b
    }

    fn key(self) -> &'static str {
        match self {
            Card::AllowAll => "space",
            Card::Secret => "enter",
        }
    }

    /// Where the user's selection left the keys.
    fn keys(self) -> &'static str {
        match self {
            Card::AllowAll => "allow_all",
            Card::Secret => "secret",
        }
    }
}

/// Where a key at the card went, and what it did there.
#[derive(Debug, PartialEq)]
struct AtCard {
    keys: &'static str,
    /// The card's Allow all box: checked or not; `None`, no card.
    checked: Option<bool>,
    /// The secret field's text.
    typed: String,
    /// The frames B's chat sent the daemon since last asked.
    sent: Vec<String>,
    focused: PaneId,
    palette: bool,
}

fn at_card(cx: &mut TestAppContext, w: AnyWindowHandle, view: &Entity<AppView>, b: &mut Conn) -> AtCard {
    let sent = sent(b);
    cx.update_window(w, |_, window, cx| {
        view.update(cx, |v, cx| {
            let p = &v.panes.cur;
            let keys = if p.allow_all_focus.is_focused(window) {
                "allow_all"
            } else if p.secret_input.read(cx).focus_handle(cx).is_focused(window) {
                "secret"
            } else if p.composer.read(cx).focus_handle(cx).is_focused(window) {
                "composer"
            } else if v.focus.is_focused(window) {
                "root"
            } else if window.focused(cx).is_some() {
                "elsewhere"
            } else {
                "none"
            };
            AtCard {
                keys,
                checked: p.card.as_ref().map(|c| c.allow_all),
                typed: p.secret_input.read(cx).value().to_string(),
                sent,
                focused: v.panes.focused,
                palette: v.palette.is_some(),
            }
        })
    })
    .expect("the window")
}

/// One segment at a card: A in P0, B in P1 with `card`'s prompt waiting.
/// The user selects P1 (its pane key) and puts the keys on the card: Tab
/// to the Allow all box, or into the secret field, typing the answer.
/// Then the agent's `step` (or none) on P0, beside it, and `after` it
/// the card's key.
fn card_segment(cx: &mut TestAppContext, card: Card, step: Option<Step>, after: Duration) -> AtCard {
    let name = format!("f2-card-{card:?}-{step:?}-{}", after.as_millis());
    let ((w, view, _client, _a, mut b, _events), _attaches) = a_and_b_with(cx, &name, card.attached(), (1600., 900.));
    poll(cx, &view, &[(A, 4, 0), (B, 1, 0), (C, 2, 0)]);
    view.update(cx, |v, cx| v.focus_pane(P1, crate::pane::KeysTo::Pane, cx));
    frame(cx, w);
    cx.update_window(w, |_, window, cx| {
        window.activate_window();
        view.update(cx, |v, cx| match card {
            Card::AllowAll => window.focus(&v.focus, cx),
            Card::Secret => v.panes.cur.secret_input.update(cx, |s, cx| s.focus(window, cx)),
        })
    })
    .expect("the window");
    frame(cx, w);
    // The card's keys armed (`ARM`, on the wall clock).
    std::thread::sleep(crate::app::ARM + Duration::from_millis(60));
    match card {
        Card::AllowAll => VisualTestContext::from_window(w, cx).simulate_keystrokes("tab"),
        Card::Secret => VisualTestContext::from_window(w, cx).simulate_input("hunter2"),
    }
    frame(cx, w);
    let start = at_card(cx, w, &view, &mut b);
    assert_eq!((start.keys, start.focused, start.checked), (card.keys(), P1, Some(false)), "{name}: the user's selection");
    assert!(world(cx, w, &view).frozen.contains(&P1), "{name}: the prompt's pane is frozen (G2)");
    if let Some(s) = step {
        // The pointer is elsewhere (G5's lease would refuse the turn).
        view.update(cx, |v, _| v.lane.pointer = None);
        agent(cx, w, &view, &s.verb(P0)).unwrap_or_else(|e| panic!("{name}: {e:?}"));
    }
    if !after.is_zero() {
        cx.executor().advance_clock(after);
        frame(cx, w);
    }
    VisualTestContext::from_window(w, cx).simulate_keystrokes(card.key());
    frame(cx, w);
    let out = at_card(cx, w, &view, &mut b);
    assert_eq!(out.focused, P1, "{name}: the user's pane keeps the focus");
    out
}

/// `card`'s key, after each step at each delay, reaches what it reaches
/// with no agent step: which, with none, is the box checked or the
/// answer sent.
fn card_same_with_and_without(cx: &mut TestAppContext, card: Card) {
    for after in AFTER {
        let alone = card_segment(cx, card, None, after);
        match card {
            Card::AllowAll => {
                assert_eq!((alone.checked, alone.sent.len()), (Some(true), 0), "{card:?}: Space checks it, and sends nothing")
            }
            Card::Secret => assert_eq!(
                (alone.typed.as_str(), alone.sent.as_slice()),
                ("", ["cmd:answer".to_string()].as_slice()),
                "{card:?}: Enter answers"
            ),
        }
        for step in [Step::Split, Step::Scroll, Step::Open] {
            assert_eq!(card_segment(cx, card, Some(step), after), alone, "{card:?} {}ms after {step:?}", after.as_millis());
        }
    }
}

#[gpui_kit::test]
fn space_on_allow_all_after_an_agent_step_reaches_what_it_would_have(cx: &mut TestAppContext) {
    card_same_with_and_without(cx, Card::AllowAll);
}

#[gpui_kit::test]
fn a_secret_fields_enter_after_an_agent_step_reaches_what_it_would_have(cx: &mut TestAppContext) {
    card_same_with_and_without(cx, Card::Secret);
}
