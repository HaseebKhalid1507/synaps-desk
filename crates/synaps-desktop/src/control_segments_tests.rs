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
//! pane beside it, each one doing something there (a pane more, its list
//! from its end to its top, a chat shown whose attach is still on its
//! way). Space on the box, or Enter in the field, then reaches the same
//! handler as with no step: the same card's box checked, or the same
//! answer to the same prompt on the same connection, the keys where they
//! were, and no answer on any other connection.
//!
//! A card's segment runs on one clock ([`Timeline`]): the scheduler's,
//! with the card's arm and the motion clock pinned to it. Its delays are
//! that clock's, exact, timers firing at their deadlines on the way.
//! The composer's segments keep the scheduler's clock alone: their keys
//! read no arm.

use std::io::BufRead as _;
use std::time::{Duration, Instant};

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
pub(super) enum Step {
    Split,
    Scroll,
    Open,
}

impl Step {
    /// The step, on `pane`.
    pub(super) fn verb(self, pane: PaneId) -> Verb {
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
    sent: Vec<Value>,
    focused: PaneId,
    palette: bool,
    find: bool,
}

/// The frames the daemon's end of `c` read since last asked, each whole,
/// as the client wrote it: a command keeps its session, its name, the
/// prompt it answers and the answer. A line that isn't JSON, or one cut
/// short, fails the test.
pub(super) fn sent(c: &mut Conn) -> Vec<Value> {
    let _ = c.r.get_ref().set_read_timeout(Some(Duration::from_millis(150)));
    let mut out = Vec::new();
    let mut line = String::new();
    while matches!(c.r.read_line(&mut line), Ok(k) if k > 0) {
        out.push(serde_json::from_str(&line).unwrap_or_else(|e| panic!("a frame that isn't JSON ({e}): {line:?}")));
        line.clear();
    }
    assert!(line.is_empty(), "a frame cut short: {line:?}");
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
pub(super) enum Card {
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
    pub(super) fn attached(self) -> Value {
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

    fn secret(self) -> bool {
        matches!(self, Card::Secret)
    }

    /// The prompt's title, as [`Card::attached`] has it.
    fn title(self) -> &'static str {
        match self {
            Card::AllowAll => "Confirm tool call",
            Card::Secret => "Password",
        }
    }

    /// The secret field's text the user left.
    fn typed(self) -> &'static str {
        match self {
            Card::AllowAll => "",
            Card::Secret => SECRET,
        }
    }
}

/// When the card's key comes after the agent's step, on the segment's
/// clock, in this order: `Now`, on the step's own instant, before the
/// next frame (no clock moved, no frame's callbacks run; what the step's
/// turn dirtied gpui's test flush has drawn); `Drawn(d)`, `d` later, a
/// frame drawn every [`FRAME`] on the way and at its end, each timer due
/// fired at its deadline.
#[derive(Clone, Copy, Debug)]
enum When {
    Now,
    Drawn(Duration),
}

impl When {
    fn after(self) -> Duration {
        match self {
            When::Now => Duration::ZERO,
            When::Drawn(d) => d,
        }
    }
}

/// §6's four delays, 0 ms both before and after the next frame.
const WHEN: [When; 5] = [
    When::Now,
    When::Drawn(Duration::ZERO),
    When::Drawn(Duration::from_millis(1)),
    When::Drawn(Duration::from_millis(801)),
    When::Drawn(Duration::from_secs(10)),
];

/// A frame's time on the segment's clock.
const FRAME: Duration = Duration::from_millis(16);

/// The secret the user types.
pub(super) const SECRET: &str = "hunter2";

/// A card segment's one clock: the scheduler's, with the card's arm
/// (`pin_arm_clock`) and the motion clock (`Motion::pin_clock`) pinned to
/// it, each at `origin` plus the scheduler's time since the window was
/// built. `origin` is a minute ahead of the wall clock: the arm is pinned
/// there before the window is built (its card is shown at `origin`), and
/// the motion clock only ever moves forward to it. Dropped (a failed
/// assertion too), the arm reads the time again.
pub(super) struct Timeline {
    origin: Instant,
    /// The scheduler's instant at `origin` ([`Timeline::start`]).
    at: Option<Instant>,
}

impl Timeline {
    pub(super) fn new() -> Self {
        let origin = Instant::now() + Duration::from_secs(60);
        crate::app::pin_arm_clock(Some(origin));
        Timeline { origin, at: None }
    }

    /// The window built: its motion clock to `origin`, pinned, and the
    /// scheduler's time on the clock from here.
    pub(super) fn start(&mut self, cx: &mut TestAppContext, view: &Entity<AppView>) {
        let origin = self.origin;
        view.read_with(cx, |v, _| {
            v.fx.pin_clock();
            assert!(v.fx.clock() <= origin, "the window built within a minute");
            v.fx.set_clock(origin);
        });
        self.at = Some(cx.executor().now());
    }

    /// The time on the clock since `origin`.
    pub(super) fn now(&self, cx: &mut TestAppContext) -> Duration {
        cx.executor().now() - self.at.expect("started")
    }

    /// The arm and the motion clock to the scheduler's time.
    fn sync(&self, cx: &mut TestAppContext, view: &Entity<AppView>) {
        let t = self.origin + self.now(cx);
        crate::app::pin_arm_clock(Some(t));
        view.read_with(cx, |v, _| v.fx.set_clock(t));
    }

    /// `d` on: a frame drawn every [`FRAME`] and at the end ([`When`]).
    pub(super) fn elapse(&self, cx: &mut TestAppContext, w: AnyWindowHandle, view: &Entity<AppView>, d: Duration) {
        let end = self.now(cx) + d;
        loop {
            let left = end - self.now(cx);
            self.walk(cx, view, left.min(FRAME));
            frame(cx, w);
            if self.now(cx) >= end {
                return;
            }
        }
    }

    /// `d` on, timer by timer: the scheduler walked to each timer due on
    /// the way, and the arm and the motion clock set to its instant before
    /// what fires there runs (`test_kit::clocks_to`'s order, #130).
    pub(super) fn walk(&self, cx: &mut TestAppContext, view: &Entity<AppView>, d: Duration) {
        let end = self.now(cx) + d;
        let _end = cx.executor().timer(d);
        loop {
            cx.run_until_parked();
            if self.now(cx) >= end {
                return;
            }
            assert!(cx.dispatcher.advance_clock_to_next_timer(), "the walk's end is a timer");
            self.sync(cx, view);
        }
    }
}

impl Drop for Timeline {
    fn drop(&mut self) {
        crate::app::pin_arm_clock(None);
    }
}

/// The card the user's pane shows, by what it is rather than by a run's
/// own ids: its session, its prompt, a secret or not, its title, and
/// whether its Allow all box is checked.
#[derive(Clone, Debug, PartialEq)]
struct Shown {
    session: Option<String>,
    prompt: u64,
    secret: bool,
    title: String,
    allow_all: bool,
}

/// Where a key at the card went, and what it did there.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct AtCard {
    keys: &'static str,
    card: Option<Shown>,
    /// The secret field's text.
    typed: String,
    /// The frames B's connection carried since last asked, whole.
    sent: Vec<Value>,
    /// Any answer, or any frame for B, on another connection (A's, and
    /// any attach the step made): none, ever. Read at the segment's end.
    stray: Vec<Value>,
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
            let session = v.model.lives[p.live].active.as_ref().map(|a| a.session_id.clone());
            AtCard {
                keys,
                card: p.card.as_ref().map(|c| Shown {
                    session: session.clone(),
                    prompt: c.key.1,
                    secret: c.secret,
                    title: c.pr.title.clone(),
                    allow_all: c.allow_all,
                }),
                typed: p.secret_input.read(cx).value().to_string(),
                sent,
                stray: Vec::new(),
                focused: v.panes.focused,
                palette: v.palette.is_some(),
            }
        })
    })
    .expect("the window")
}

/// The frames on `others` that answer a prompt or name B.
pub(super) fn strays(others: &mut [Conn]) -> Vec<Value> {
    others.iter_mut().flat_map(sent).filter(|f| f["cmd"]["cmd"] == "answer" || f["session_id"] == B).collect()
}

/// `n` replies into A as the daemon streams them, each its own turn (each
/// a few paragraphs that wrap: `control_anchor_tests`' own): P0's list
/// longer than its view, so a `scroll.to top` there moves it.
fn replies(
    cx: &mut TestAppContext,
    w: AnyWindowHandle,
    view: &Entity<AppView>,
    a: &mut Conn,
    events: &async_channel::Receiver<synaps_client::Event>,
    n: usize,
) {
    let items = |v: &AppView| v.panes.get(P0).map_or(0, |p| v.model.lives[p.live].transcript.items().len());
    let n0 = view.read_with(cx, |v, _| items(v));
    let mut seq = 1;
    for k in 0..n {
        let mut send = |event: Value| {
            a.send(json!({"type": "event", "session_id": A, "seq": seq, "ts": "t", "event": event}));
            seq += 1;
        };
        send(json!({"ev": "turn_started", "turn_baseline": 0, "trigger": "user"}));
        let text = (0..3)
            .map(|p| {
                format!("Reply {k}, part {p}: the relay's token cache sits two lines down from the lock, read under its guard. ").repeat(3)
            })
            .collect::<Vec<_>>()
            .join("\n\n");
        send(json!({"ev": "stream", "event": {"kind": "llm", "llm": "text", "text": text}}));
        send(json!({"ev": "idle"}));
    }
    crate::test_waits::feed(cx, w, view, events, "A's replies", |v| {
        items(v) >= n0 + n && v.panes.get(P0).is_some_and(|p| !v.model.lives[p.live].transcript.busy())
    });
}

/// P0 as a step finds it, or leaves it: its panes' count, its list's top
/// row and whether it follows its end, and whether a tab there shows C
/// with C attached.
pub(super) fn beside(cx: &mut TestAppContext, view: &Entity<AppView>) -> (usize, usize, bool, bool, bool) {
    view.read_with(cx, |v, _| {
        let p = v.panes.get(P0).expect("P0");
        let c = v.tabs_of(p).iter().any(|t| t.session.as_deref() == Some(C));
        (v.panes.len(), p.list.logical_scroll_top().item_ix, p.list.is_following_tail(), c, v.model.lives[p.live].is_active(C))
    })
}

/// A card segment: where the key was just before it, and where it went.
struct Seg {
    /// The user's selection, as the step found it.
    start: AtCard,
    /// Just before the key.
    pre: AtCard,
    /// After it.
    out: AtCard,
}

/// A segment's start at a card ([`card_segment`]): the window, its clock,
/// B's connection and the others (A's, then any attach a step makes), the
/// daemon's later attaches, the user's selection and P0 as a step finds
/// them ([`beside`]), and what the window was built with.
pub(super) struct CardStart {
    pub(super) tl: Timeline,
    pub(super) w: AnyWindowHandle,
    pub(super) view: Entity<AppView>,
    pub(super) b: Conn,
    pub(super) others: Vec<Conn>,
    pub(super) attaches: std::sync::mpsc::Receiver<Conn>,
    pub(super) start: AtCard,
    pub(super) was: (usize, usize, bool, bool, bool),
    pub(super) _keep: (synaps_client::Client, async_channel::Receiver<synaps_client::Event>),
}

/// A card segment's start: A in P0, its list longer than its view; B in
/// P1 with `card`'s prompt waiting. The user selects P1 (its pane key)
/// and puts the keys on the card: Tab to the Allow all box, or into the
/// secret field, typing the answer, once the card's keys are armed.
pub(super) fn card_start(cx: &mut TestAppContext, card: Card, name: &str) -> CardStart {
    let mut tl = Timeline::new();
    let ((w, view, client, a, mut b, events), attaches) = a_and_b_with(cx, name, card.attached(), (1600., 900.));
    poll(cx, &view, &[(A, 4, 0), (B, 1, 0), (C, 2, 0)]);
    tl.start(cx, &view);
    let mut others = vec![a];
    replies(cx, w, &view, &mut others[0], &events, 8);
    tl.elapse(cx, w, &view, Duration::from_secs(1));
    view.update(cx, |v, cx| v.focus_pane(P1, crate::pane::KeysTo::Pane, cx));
    tl.elapse(cx, w, &view, Duration::ZERO);
    cx.update_window(w, |_, window, cx| {
        window.activate_window();
        view.update(cx, |v, cx| match card {
            Card::AllowAll => window.focus(&v.focus, cx),
            Card::Secret => v.panes.cur.secret_input.update(cx, |s, cx| s.focus(window, cx)),
        })
    })
    .expect("the window");
    // The card's keys armed, on the clock.
    tl.elapse(cx, w, &view, crate::app::ARM + Duration::from_millis(60));
    match card {
        Card::AllowAll => VisualTestContext::from_window(w, cx).simulate_keystrokes("tab"),
        Card::Secret => VisualTestContext::from_window(w, cx).simulate_input(SECRET),
    }
    tl.elapse(cx, w, &view, Duration::ZERO);
    let mut start = at_card(cx, w, &view, &mut b);
    start.sent.clear();
    let shown = Shown { session: Some(B.into()), prompt: 7, secret: card.secret(), title: card.title().into(), allow_all: false };
    assert_eq!(
        (start.keys, start.focused, start.card.clone(), start.typed.as_str()),
        (card.keys(), P1, Some(shown), card.typed()),
        "{name}: the user's selection"
    );
    let armed = view.read_with(cx, |v, _| v.panes.cur.card.as_ref().map(|c| c.arm.keys_armed(crate::app::arm_now())));
    assert_eq!(armed, Some(true), "{name}: the card's keys armed");
    assert!(world(cx, w, &view).frozen.contains(&P1), "{name}: the prompt's pane is frozen (G2)");
    // P0 as the step finds it: two panes, its list not at its top, no
    // tab of C.
    let was = beside(cx, &view);
    let (panes, top, _, has_c, c_attached) = was;
    assert!((panes, has_c, c_attached) == (2, false, false) && top > 0, "{name}: P0 before the step: {was:?}");
    CardStart { tl, w, view, b, others, attaches, start, was, _keep: (client, events) }
}

/// One segment at a card ([`card_start`]); then the agent's `step` (or
/// none) on P0, beside it, and `when` after it the card's key: a new press
/// (`simulate_keystrokes`: never held).
fn card_segment(cx: &mut TestAppContext, card: Card, step: Option<Step>, when: When) -> Seg {
    let at_ms = match when {
        When::Now => "now".to_string(),
        When::Drawn(d) => d.as_millis().to_string(),
    };
    let name = format!("f2-card-{card:?}-{}-{at_ms}", step.map_or("none".to_string(), |s| format!("{s:?}")));
    let CardStart { tl, w, view, mut b, mut others, attaches, start, was, _keep } = card_start(cx, card, &name);
    let at = tl.now(cx);
    if let Some(s) = step {
        // The pointer is elsewhere (G5's lease would refuse the turn).
        view.update(cx, |v, _| v.lane.pointer = None);
        agent(cx, w, &view, &s.verb(P0)).unwrap_or_else(|e| panic!("{name}: {e:?}"));
        // It did something there.
        let now = beside(cx, &view);
        let did = match s {
            Step::Split => now.0 == 3,
            Step::Scroll => now.1 == 0,
            Step::Open => now.3 && !now.4,
        };
        assert!(did, "{name}: the step did nothing beside the card: {was:?}, then {now:?}");
    }
    if let When::Drawn(d) = when {
        tl.elapse(cx, w, &view, d);
    }
    assert_eq!(tl.now(cx) - at, when.after(), "{name}: the key's time after the step");
    assert_eq!(crate::app::arm_now(), tl.origin + tl.now(cx), "{name}: the arm on the clock");
    let pre = at_card(cx, w, &view, &mut b);
    VisualTestContext::from_window(w, cx).simulate_keystrokes(card.key());
    frame(cx, w);
    let mut out = at_card(cx, w, &view, &mut b);
    while let Ok(c) = attaches.try_recv() {
        others.push(c);
    }
    out.stray = strays(&mut others);
    drop(tl);
    Seg { start, pre, out }
}

/// `card`'s key, after each step at each delay, reaches what it reaches
/// with no agent step: which, with none, is the box checked or the
/// answer sent. Every segment runs; what differs is listed, each by its
/// delay and its step.
fn card_same_with_and_without(cx: &mut TestAppContext, card: Card) {
    let mut differs = Vec::new();
    for when in WHEN {
        let alone = card_segment(cx, card, None, when);
        assert_eq!(alone.pre, alone.start, "{card:?} {when:?}: nothing moved the user's selection");
        let out = &alone.out;
        match card {
            Card::AllowAll => {
                let checked = out.card.as_ref().map(|c| (c.prompt, c.allow_all));
                assert_eq!(
                    (checked, out.keys, out.sent.len()),
                    (Some((7, true)), "allow_all", 0),
                    "{when:?}: Space checks its box, sends nothing"
                )
            }
            Card::Secret => {
                let answered: Vec<_> = out
                    .sent
                    .iter()
                    .map(|f| (&f["type"], &f["session_id"], &f["cmd"]["cmd"], &f["cmd"]["prompt_id"], &f["cmd"]["value"]))
                    .collect();
                assert_eq!(
                    (out.typed.as_str(), answered),
                    ("", vec![(&json!("cmd"), &json!(B), &json!("answer"), &json!(7), &json!(SECRET))]),
                    "{when:?}: Enter answers B's prompt 7 with the secret, once"
                )
            }
        }
        assert!(out.stray.is_empty(), "{when:?}: no answer elsewhere: {:?}", out.stray);
        for step in [Step::Split, Step::Scroll, Step::Open] {
            let with = card_segment(cx, card, Some(step), when);
            if with.pre != with.start {
                differs.push(format!("{when:?} after {step:?}, before the key:\n  {:?}\n  was {:?}", with.pre, with.start));
            } else if with.out != alone.out {
                differs.push(format!("{when:?} after {step:?}:\n  with:    {:?}\n  without: {:?}", with.out, alone.out));
            }
        }
    }
    assert!(differs.is_empty(), "{card:?}: the key went elsewhere with the step than without:\n{}", differs.join("\n"));
}

#[gpui_kit::test]
fn space_on_allow_all_after_an_agent_step_reaches_what_it_would_have(cx: &mut TestAppContext) {
    card_same_with_and_without(cx, Card::AllowAll);
}

#[gpui_kit::test]
fn a_secret_fields_enter_after_an_agent_step_reaches_what_it_would_have(cx: &mut TestAppContext) {
    card_same_with_and_without(cx, Card::Secret);
}
