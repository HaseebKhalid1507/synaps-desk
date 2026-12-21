//! app-control family 2: held keys and an IME's composition with an agent
//! step inside them (DESIGN v4.1 §6 family 2, "User events": key down and
//! up, held repeats, IME start and commit; Shady #238 R1: an agent step
//! "between key-down/repeat/up or composition start/commit"). The
//! segments' differential ([`super::segments_tests`]) with the user's key
//! held rather than pressed: each hold is run with no step, then again with
//! the agent's step at a gap inside it. What every event of the hold
//! reached (what has the keys; the text of the user's composer, find bar
//! and secret field; the marked text and the selection (its caret) where
//! the keys are; the card's prompt and its Allow all
//! box; the focused pane; the palette), and the frames sent, are those of
//! the run with no step (G2, no exemption).
//!
//! A held key comes as its platform sends it ([`Shape`]): on Linux,
//! repeats that say they are (Wayland), repeats that don't (X11, its
//! automatic key-ups dropped), and repeats each after a key-up at the same
//! instant (X11, an automatic key-up in a batch of its own); on macOS,
//! repeats that say they are (AppKit's), and for a key with no text of its
//! own, repeats that lost the bit and their text (GPUI's backend sending
//! them back from `doCommandBySelector:`). A key-down nothing takes is
//! typed into the field with the keys, as the platform does. The first
//! repeat comes 500 ms after the press, then one every 33 ms; the input
//! clock (`advance_input_clock`) and the segment's ([`Timeline`]) move
//! together, frames drawn on the way. The step goes in just after an
//! event: the press, the first repeat, the last repeat (and, X11's
//! paired, between the first repeat's key-up and key-down).
//!
//! Each step is watched at its boundary too, before the clock moves or
//! another event comes ([`Mark`]): the handle with the keys, the focused
//! pane, every pane's composer, find bar and secret field, and the marked
//! text and selection where the keys are, just before the step and just
//! after it, the same. So is what reaches the other connections: every
//! frame on B's and on any connection the daemon took during the run but
//! the upkeep that carries no user input and the attachments' own frames
//! ([`Elsewhere`]); those are accounted on their own: `session.open`'s
//! attach in mirror mode and the detach of what its pane showed, and no
//! other.
//!
//! The keys: in the user's composer (P0, a draft, the caret at its end), a
//! letter, Backspace, Esc, Enter, Ctrl/Cmd+Enter and Tab, with the steps
//! on P1; at the card whose prompt waits in P1 (G2 freezes it), Space on
//! Allow all and Enter in the secret field, with the steps on P0.
//!
//! An IME's composition is under way (G4, `busy: gesture`): its start, two
//! updates and its commit, in the composer and in the pane's find bar,
//! the step tried after each event but the commit. Each try is refused and
//! changes nothing, the commit lands where it would have, and once the
//! composition is over the step is admitted. The IME's calls go to the
//! field with the keys, as the platform's input handler does.

use std::ops::Range;
use std::sync::mpsc;
use std::time::Duration;

use gpui_kit::{
    AnyWindowHandle, App, AppContext as _, Entity, EntityInputHandler, Focusable, KeyDownEvent, KeyUpEvent, Keystroke, PlatformInput,
    TestAppContext, VisualTestContext, Window,
};
use serde_json::Value;

use super::nav_tests::{C, a_and_b_and_more};
use super::policy::{self, Code, Refusal};
use super::segments_tests::{Card, CardStart, Step, Timeline, beside, card_start, sent};
use super::ui_tests::{P0, P1, agent};
use super::*;
use crate::split_motion_tests::{A, B, Conn, pointer_seen};

/// How a held key's repeats reach the window.
#[derive(Clone, Copy, Debug)]
enum Shape {
    /// Key-downs that say they are repeats (`is_held`): AppKit's,
    /// Wayland's.
    Says,
    /// Key-downs that don't, with no key-up between: X11's, GPUI dropping
    /// the server's key-up that came with each in one batch.
    Silent,
    /// Each after a key-up at the same instant: X11's, that key-up in a
    /// batch of its own.
    Paired,
    /// Key-downs that lost the bit and their text, with no key-up between:
    /// macOS's for a key with no text of its own (Esc, Enter, Tab,
    /// Backspace), sent back from the input context's
    /// `doCommandBySelector:` (`keys_tests::lost`, Shady #86 R2-2).
    Lost,
}

/// The shapes `k`'s platform sends it in.
fn shapes(k: &Keystroke) -> Vec<Shape> {
    let m = &k.modifiers;
    let bare = !(m.control || m.alt || m.shift || m.platform || m.function);
    let command = bare && matches!(k.key.as_str(), "escape" | "enter" | "tab" | "backspace");
    if !cfg!(target_os = "macos") {
        vec![Shape::Says, Shape::Silent, Shape::Paired]
    } else if command {
        vec![Shape::Says, Shape::Lost]
    } else {
        vec![Shape::Says]
    }
}

/// One of a held key's events.
#[derive(Clone, Copy, Debug)]
enum Ev {
    /// A key-down; `true`: one that says it is a repeat.
    Down(bool),
    /// A repeat's key-down that lost the bit and its text ([`Shape::Lost`]).
    Lost,
    Up,
}

/// The first repeat's delay after the press.
const DELAY: Duration = Duration::from_millis(500);
/// The repeats' interval.
const RATE: Duration = Duration::from_millis(33);

impl Shape {
    /// The hold: the press, three repeats and the key-up, each with its
    /// time after the press.
    fn events(self) -> Vec<(Duration, Ev)> {
        let at = |n: u32| DELAY + RATE * n;
        let mut out = vec![(Duration::ZERO, Ev::Down(false))];
        for n in 0..3 {
            match self {
                Shape::Says => out.push((at(n), Ev::Down(true))),
                Shape::Silent => out.push((at(n), Ev::Down(false))),
                Shape::Paired => out.extend([(at(n), Ev::Up), (at(n), Ev::Down(false))]),
                Shape::Lost => out.push((at(n), Ev::Lost)),
            }
        }
        out.push((at(3), Ev::Up));
        out
    }

    /// The gaps a step goes in, each by the event it comes before: after
    /// the press, after the first repeat, after the last repeat. `Paired`
    /// has one more: between the first repeat's key-up and its key-down,
    /// at the same instant (gap 2; its key-down is event 2, so after the
    /// first repeat is gap 3).
    fn gaps(self) -> &'static [usize] {
        match self {
            Shape::Says | Shape::Silent | Shape::Lost => &[1, 2, 4],
            Shape::Paired => &[1, 2, 3, 7],
        }
    }
}

/// The draft in the user's composer.
const DRAFT: &str = "a draft";

/// What an event reached: what has the keys, by its pane and field (`P1
/// composer`), the rail's find, the root or elsewhere; the text of the user's
/// pane's composer, find bar (while open) and secret field; the marked
/// text and the selection (its caret: UTF-16, its head at its start or
/// not) where the keys are; the user's pane's card (its prompt and its
/// Allow all box); the focused pane; the palette.
#[derive(Clone, Debug, PartialEq)]
struct Here {
    keys: String,
    composer: String,
    find: Option<String>,
    secret: String,
    marked: Option<Range<usize>>,
    selected: Option<(Range<usize>, bool)>,
    card: Option<(u64, bool)>,
    focused: PaneId,
    palette: bool,
}

/// The text where the keys are: what is marked, and the selection.
type AtKeys = (Option<Range<usize>>, Option<(Range<usize>, bool)>);

/// `e`'s marked text (`None`: none marked) and selection, if it has the
/// keys.
fn keys_in<T: EntityInputHandler + Focusable>(e: &Entity<T>, window: &mut Window, cx: &mut App) -> Option<AtKeys> {
    e.read(cx).focus_handle(cx).is_focused(window).then(|| {
        e.update(cx, |s, cx| {
            let sel = s.selected_text_range(false, window, cx).map(|x| (x.range, x.reversed));
            (s.marked_text_range(window, cx), sel)
        })
    })
}

fn here(cx: &mut TestAppContext, w: AnyWindowHandle, view: &Entity<AppView>) -> Here {
    cx.update_window(w, |_, window, cx| {
        let (fields, composer, find, secret, root, rail, card, focused, palette) = {
            let v = view.read(cx);
            let p = &v.panes.cur;
            let fields: Vec<_> = v
                .panes
                .iter()
                .map(|p| {
                    (
                        p.id.index(),
                        p.composer.clone(),
                        p.search.input.clone().filter(|_| p.search.open),
                        p.secret_input.clone(),
                        p.allow_all_focus.clone(),
                    )
                })
                .collect();
            (
                fields,
                p.composer.clone(),
                p.search.input.clone().filter(|_| p.search.open),
                p.secret_input.clone(),
                v.focus.clone(),
                v.find_input.clone(),
                p.card.as_ref().map(|c| (c.key.1, c.allow_all)),
                v.panes.focused,
                v.palette.is_some(),
            )
        };
        let mut at = None;
        for (i, c, f, s, allow_all) in fields {
            at = at
                .or_else(|| keys_in(&c, window, cx).map(|m| (format!("P{i} composer"), m)))
                .or_else(|| f.and_then(|f| keys_in(&f, window, cx)).map(|m| (format!("P{i} find"), m)))
                .or_else(|| keys_in(&s, window, cx).map(|m| (format!("P{i} secret"), m)))
                .or_else(|| allow_all.is_focused(window).then(|| (format!("P{i} allow_all"), (None, None))));
        }
        let (keys, (marked, selected)) =
            at.or_else(|| keys_in(&rail, window, cx).map(|m| ("rail find".to_string(), m))).unwrap_or_else(|| {
                let k = if root.is_focused(window) {
                    "root"
                } else if window.focused(cx).is_some() {
                    "elsewhere"
                } else {
                    "none"
                };
                (k.to_string(), (None, None))
            });
        Here {
            keys,
            composer: composer.read(cx).value().to_string(),
            find: find.map(|f| f.read(cx).value().to_string()),
            secret: secret.read(cx).value().to_string(),
            marked,
            selected,
            card,
            focused,
            palette,
        }
    })
    .expect("the window")
}

/// What an IME, or a key's text that nothing took, gives the window.
#[derive(Clone, Copy, Debug)]
enum Text<'a> {
    /// Marked: a composition's start or update.
    Mark(&'a str),
    /// Committed.
    Commit(&'a str),
}

/// `t` to `e`, if it has the keys.
fn give<T: EntityInputHandler + Focusable>(e: &Entity<T>, t: Text<'_>, window: &mut Window, cx: &mut App) -> bool {
    if !e.read(cx).focus_handle(cx).is_focused(window) {
        return false;
    }
    e.update(cx, |s, cx| match t {
        Text::Mark(m) => s.replace_and_mark_text_in_range(None, m, None, window, cx),
        Text::Commit(c) => s.replace_text_in_range(None, c, window, cx),
    });
    true
}

/// `t` to the field with the keys, in whichever pane: the platform's input
/// handler is the one the focused field registered. With the keys in no
/// field, it goes nowhere.
fn put(cx: &mut TestAppContext, w: AnyWindowHandle, view: &Entity<AppView>, t: Text<'_>) {
    cx.update_window(w, |_, window, cx| {
        let fields: Vec<_> =
            view.read(cx).panes.iter().map(|p| (p.composer.clone(), p.search.input.clone(), p.secret_input.clone())).collect();
        for (composer, find, secret) in fields {
            if give(&composer, t, window, cx) || find.is_some_and(|f| give(&f, t, window, cx)) || give(&secret, t, window, cx) {
                return;
            }
        }
    })
    .expect("the window");
    cx.run_until_parked();
}

fn keystroke(cx: &mut TestAppContext, k: &str) -> Keystroke {
    Keystroke::parse_with_os(k, cx.update(|cx| cx.platform_info().os)).expect("a keystroke").with_simulated_ime()
}

/// `ev` of `k`, as the platform sends it: a key-down that nothing took
/// types its text into the field with the keys (`Window::dispatch_keystroke`'s
/// way, with the repeat's bit).
fn key(cx: &mut TestAppContext, w: AnyWindowHandle, view: &Entity<AppView>, k: &Keystroke, ev: Ev) {
    let input = match ev {
        Ev::Down(held) => PlatformInput::KeyDown(KeyDownEvent { keystroke: k.clone(), is_held: held, prefer_character_input: false }),
        Ev::Lost => PlatformInput::KeyDown(KeyDownEvent {
            keystroke: Keystroke { key_char: None, ..k.clone() },
            is_held: false,
            prefer_character_input: false,
        }),
        Ev::Up => PlatformInput::KeyUp(KeyUpEvent { keystroke: k.clone() }),
    };
    let untaken = cx.update_window(w, |_, window, cx| window.dispatch_event(input, cx).propagate).expect("the window");
    cx.run_until_parked();
    if let (Ev::Down(_), true, Some(text)) = (ev, untaken, k.key_char.as_deref()) {
        put(cx, w, view, Text::Commit(text));
    }
}

/// `d` on the input clock and the segment's, frames drawn on the way
/// ([`Timeline::elapse`]); nothing for none.
fn pass(cx: &mut TestAppContext, tl: &Timeline, w: AnyWindowHandle, view: &Entity<AppView>, d: Duration) {
    if !d.is_zero() {
        crate::app::advance_input_clock(d);
        tl.elapse(cx, w, view, d);
    }
}

/// The lane watching, as an agent's first call starts it ([`pointer_seen`]:
/// the watch, a frame drawing it, the pointer once outside the window).
/// Before an intervention's first mark, in every run with one, by the
/// agent or outside it: no frame is drawn between its marks, and both
/// runs draw the same frames.
fn watched(cx: &mut TestAppContext, w: AnyWindowHandle, view: &Entity<AppView>) {
    if !view.read_with(cx, |v, _| v.lane.watching) {
        pointer_seen(cx, w, view);
    }
}

/// The agent's step, the pointer elsewhere (G5's lease would refuse the
/// turn): its answer.
fn step(cx: &mut TestAppContext, w: AnyWindowHandle, view: &Entity<AppView>, verb: &Verb) -> Result<(), Refusal> {
    view.update(cx, |v, _| v.lane.pointer = None);
    agent(cx, w, view, verb).map(|_| ())
}

/// `verb`'s change made outside the agent, drawn as the agent's is: no
/// turn, no gate. Only a split: its new pane by `AppView::split_into`,
/// what `pane.split` commits (no focus moves, no tab opens), then what
/// the agent's commit adds around it and `split_into` leaves to its
/// callers. Motion: `split_into` starts the layout's flight; the agent's
/// commit cuts it (D1's cut, [`crate::cut`]: the flight and the new
/// pane's tabs land in the next frame drawn), and so does this. The
/// invalidation: `split_into` notifies nothing (`split_at`'s focus moves
/// do); the agent's turn notifies at its end, and so does this. Without
/// both, no frame was drawn after the split (no view dirty) and the new
/// pane's composer was never a tab stop (desk #268's round 3: the next
/// Tab went to the rail's find), or the next key found the new pane in
/// flight. The cut is the motion layer's, not the agent's gates.
fn outside(cx: &mut TestAppContext, w: AnyWindowHandle, view: &Entity<AppView>, verb: &Verb) -> Result<(), Refusal> {
    let (pane, side) = match verb {
        Verb::PaneSplit { pane, side } => (*pane, *side),
        _ => panic!("only a split is made outside the agent: {verb:?}"),
    };
    let made = cx
        .update_window(w, |_, window, cx| {
            view.update(cx, |v, cx| {
                let new = v.split_into(pane, side, None, window, cx).ok()?;
                v.cut(crate::cut::Cut { layout: true, tabs: vec![new], ..Default::default() });
                cx.notify();
                Some(new)
            })
        })
        .expect("the window");
    assert!(made.is_some(), "the split was made");
    cx.run_until_parked();
    Ok(())
}

/// Who makes the change at a gap: the agent's step, or the desk's own
/// code ([`outside`]).
#[derive(Clone, Copy, Debug, PartialEq)]
enum By {
    Agent,
    Outside,
}

/// The user's state at an intervention's boundary: what an event reaches
/// ([`Here`]), the handle with the keys, and every pane's composer, find
/// bar (while open) and secret field, by pane.
#[derive(Clone, Debug, PartialEq)]
struct Mark {
    here: Here,
    handle: Option<String>,
    fields: Vec<(usize, String, Option<String>, String)>,
}

fn mark(cx: &mut TestAppContext, w: AnyWindowHandle, view: &Entity<AppView>) -> Mark {
    let here = here(cx, w, view);
    cx.update_window(w, |_, window, cx| {
        let v = view.read(cx);
        let mut fields: Vec<_> = v
            .panes
            .iter()
            .map(|p| {
                (
                    p.id.index(),
                    p.composer.read(cx).value().to_string(),
                    p.search.input.as_ref().filter(|_| p.search.open).map(|f| f.read(cx).value().to_string()),
                    p.secret_input.read(cx).value().to_string(),
                )
            })
            .collect();
        fields.sort_by_key(|f| f.0);
        Mark { here, handle: window.focused(cx).map(|h| format!("{h:?}")), fields }
    })
    .expect("the window")
}

/// What an intervention moved, from its marks: of the panes before it
/// (a split's new pane is new). `None`: nothing.
fn moved(pre: &Mark, post: &Mark) -> Option<String> {
    let kept: Vec<_> = post.fields.iter().filter(|f| pre.fields.iter().any(|g| g.0 == f.0)).cloned().collect();
    (pre.here != post.here || pre.handle != post.handle || pre.fields != kept)
        .then(|| format!("\n    before: {pre:?}\n    after:  {post:?}"))
}

/// `intervene` at a boundary, marked on each side: its answer, and what it
/// moved (`when` names the boundary).
fn at_boundary(
    cx: &mut TestAppContext,
    w: AnyWindowHandle,
    view: &Entity<AppView>,
    when: String,
    intervene: impl FnOnce(&mut TestAppContext) -> Result<(), Refusal>,
) -> (Result<(), Refusal>, Option<String>) {
    watched(cx, w, view);
    let pre = mark(cx, w, view);
    let did = intervene(cx);
    let post = mark(cx, w, view);
    (did, moved(&pre, &post).map(|m| format!("{when}, it moved the user's state:{m}")))
}

/// A frame that carries no user input: the connection's own (a ping, a
/// list) or a read (`query`). Every other frame on another connection is
/// the run's ([`Elsewhere`]).
fn upkeep(f: &Value) -> bool {
    matches!(f["type"].as_str(), Some("ping" | "sessions")) || (f["type"] == "cmd" && f["cmd"]["cmd"] == "query")
}

/// A frame of an attachment's life, by what it does: an attach of a
/// session that exists (its session and mode), a detach (its session), a
/// connection's goodbye. `None`: not one.
fn life(f: &Value) -> Option<String> {
    match (f["type"].as_str(), f["cmd"]["cmd"].as_str()) {
        (Some("attach"), _) if f["attach"] == "existing" => Some(format!("attach {} {}", f["session_id"].as_str()?, f["mode"].as_str()?)),
        (Some("cmd"), Some("detach")) => Some(format!("detach {}", f["session_id"].as_str()?)),
        (Some("bye"), _) => Some("bye".to_string()),
        _ => None,
    }
}

/// What reached a run's other connections: B's (A's, for the card's runs),
/// and each the daemon took during the run.
#[derive(Debug, Default)]
struct Elsewhere {
    /// The attachments' frames ([`life`]): each connection's attach, each
    /// detach and goodbye, sorted.
    lives: Vec<String>,
    /// Every other frame on them but [`upkeep`], in order by connection.
    frames: Vec<Value>,
}

/// The other connections, read as a run goes.
struct Others {
    conns: Vec<Conn>,
    attaches: mpsc::Receiver<Conn>,
}

impl Others {
    /// `conns` and the daemon's later attaches, at a run's start: what
    /// came before it is read and left.
    fn new(mut conns: Vec<Conn>, attaches: mpsc::Receiver<Conn>) -> Self {
        while let Ok(c) = attaches.try_recv() {
            conns.push(c);
        }
        for c in &mut conns {
            let _ = sent(c);
        }
        Others { conns, attaches }
    }

    /// What reached them since: `wait` attaches waited for (an admitted
    /// open's comes on its own thread), then any other.
    fn read(&mut self, wait: usize) -> Elsewhere {
        let mut new = Vec::new();
        for _ in 0..wait {
            new.extend(self.attaches.recv_timeout(Duration::from_secs(5)));
        }
        new.extend(self.attaches.try_iter());
        let mut out = Elsewhere::default();
        for c in new {
            out.lives.push(life(&c.asked).unwrap_or_else(|| c.asked.to_string()));
            self.conns.push(c);
        }
        for f in self.conns.iter_mut().flat_map(sent).filter(|f| !upkeep(f)) {
            match life(&f) {
                Some(l) => out.lives.push(l),
                None => out.frames.push(f),
            }
        }
        out.lives.sort();
        out
    }
}

/// The attachments `s`'s step changes once admitted, on a pane showing
/// `was` ([`life`], sorted): `session.open`'s alone. C attached in mirror
/// mode on a connection of its own (I1: `attach_agent`), and `was`
/// detached, its connection closed: the pane's store is C's now, `was`'s
/// tab kept. No other step attaches or detaches.
fn lives_of(s: Step, was: &str) -> Vec<String> {
    match s {
        Step::Open => {
            let mut v = vec![format!("attach {C} mirror"), format!("detach {was}"), "bye".to_string()];
            v.sort();
            v
        }
        Step::Split | Step::Scroll => Vec::new(),
    }
}

/// A hold, as it went.
struct Held {
    /// What each event reached, in order.
    trace: Vec<Here>,
    /// The intervention's answer, if one was made.
    did: Vec<Result<(), Refusal>>,
    /// What it moved at its boundary.
    moved: Vec<String>,
    /// P0 just after it ([`beside`]).
    after: Option<(usize, usize, bool, bool, bool)>,
}

/// The hold of `k` ([`Shape::events`]) on the segment's clock, with `at`'s
/// verb just before event `gap`, made `by` the agent or outside it: just
/// after the event before it, before the time to it passes, marked on
/// each side ([`at_boundary`]).
fn hold(
    cx: &mut TestAppContext,
    tl: &Timeline,
    w: AnyWindowHandle,
    view: &Entity<AppView>,
    k: &Keystroke,
    shape: Shape,
    at: Option<(Verb, usize, By)>,
) -> Held {
    let mut out = Held { trace: Vec::new(), did: Vec::new(), moved: Vec::new(), after: None };
    let mut last = Duration::ZERO;
    for (i, (t, ev)) in shape.events().into_iter().enumerate() {
        if let Some((verb, gap, by)) = &at
            && *gap == i
        {
            let (did, moved) = at_boundary(cx, w, view, format!("before event {i}"), |cx| match *by {
                By::Agent => step(cx, w, view, verb),
                By::Outside => outside(cx, w, view, verb),
            });
            out.did.push(did);
            out.moved.extend(moved);
            out.after = Some(beside(cx, view));
        }
        pass(cx, tl, w, view, t - last);
        last = t;
        key(cx, w, view, k, ev);
        out.trace.push(here(cx, w, view));
    }
    pass(cx, tl, w, view, RATE);
    out
}

/// A run's record, compared with the run without the intervention: what
/// each event reached, the frames the user's chat sent (B's, at the card),
/// and every frame on the other connections but their upkeep.
#[derive(Clone, Debug, PartialEq)]
struct Run {
    trace: Vec<Here>,
    sent: Vec<Value>,
    elsewhere: Vec<Value>,
}

/// A run and its interventions: their answers, what they moved at their
/// boundaries, and the attachments' frames elsewhere ([`life`]).
struct Ran {
    run: Run,
    did: Vec<Result<(), Refusal>>,
    moved: Vec<String>,
    lives: Vec<String>,
}

impl Ran {
    /// Read at a run's end: `sent` from the user's chat, the others, and
    /// an attach waited for if `s` is an admitted open.
    fn new(
        trace: Vec<Here>,
        sent: Vec<Value>,
        others: &mut Others,
        s: Option<Step>,
        did: Vec<Result<(), Refusal>>,
        moved: Vec<String>,
    ) -> Self {
        let open = matches!(s, Some(Step::Open)) && did.last() == Some(&Ok(()));
        let e = others.read(usize::from(open));
        Ran { run: Run { trace, sent, elsewhere: e.frames }, did, moved, lives: e.lives }
    }

    /// A run with no intervention: nothing on another connection.
    fn alone_is_quiet(&self, what: impl std::fmt::Display) {
        assert!(
            self.did.is_empty() && self.run.elsewhere.is_empty() && self.lives.is_empty(),
            "{what}: with no step, nothing reaches another connection: {:?}, {:?}",
            self.run.elsewhere,
            self.lives
        );
    }
}

/// `with` against `alone`: its answers `did`, nothing moved at a boundary,
/// its attachments' frames `lives`, and the same run. What differs, if
/// anything.
fn differs(what: &str, with: &Ran, did: &[Result<(), Refusal>], lives: &[String], alone: &Run) -> Vec<String> {
    let mut out = Vec::new();
    if with.did != did {
        out.push(format!("{what}: answered {:?}, not {did:?}", with.did));
    }
    out.extend(with.moved.iter().map(|m| format!("{what}: {m}")));
    if with.lives != lives {
        out.push(format!("{what}: attachments {:?}, not {lives:?}", with.lives));
    }
    if with.run != *alone {
        let at = with.run.trace.iter().zip(&alone.trace).position(|(a, b)| a != b);
        out.push(format!("{what}, first at event {at:?}:\n  with:    {:?}\n  without: {alone:?}", with.run));
    }
    out
}

// ---- the composer's keys ----

/// The user's P0 composer, its draft, the keys in it ([`at_composer`]).
struct AtComposer {
    tl: Timeline,
    w: AnyWindowHandle,
    view: Entity<AppView>,
    a: Conn,
    others: Others,
    _keep: (synaps_client::Client, async_channel::Receiver<synaps_client::Event>),
}

/// A in the user's P0, B in P1, C and D listed ([`a_and_b_and_more`]); P0's
/// composer holds a draft, its caret at its end, and has the keys. The
/// other connections: B's, and the daemon's later attaches.
fn at_composer(cx: &mut TestAppContext, name: &str) -> AtComposer {
    let mut tl = Timeline::new();
    let ((w, view, client, mut a, b, events), attaches) = a_and_b_and_more(cx, name);
    tl.start(cx, &view);
    cx.update_window(w, |_, window, cx| {
        view.update(cx, |v, cx| {
            v.panes.cur.composer.update(cx, |x, cx| {
                x.set_value(DRAFT, window, cx);
                x.set_selected_range(DRAFT.len()..DRAFT.len(), cx);
            });
            let h = v.panes.cur.composer.read(cx).focus_handle(cx);
            window.focus(&h, cx);
        })
    })
    .expect("the window");
    tl.elapse(cx, w, &view, Duration::ZERO);
    let _ = sent(&mut a);
    let others = Others::new(vec![b], attaches);
    let start = here(cx, w, &view);
    assert_eq!((start.keys.as_str(), start.composer.as_str(), start.focused), ("P0 composer", DRAFT, P0), "{name}: the user's selection");
    AtComposer { tl, w, view, a, others, _keep: (client, events) }
}

/// `k` held in the user's composer, the step on P1 at `at`, made `by` the
/// agent or outside it.
fn composer_hold(cx: &mut TestAppContext, k: &str, shape: Shape, at: Option<(Step, usize)>, by: By) -> Ran {
    let name = format!("h-{k}-{shape:?}-{}-{by:?}", at.map_or("none".to_string(), |(s, g)| format!("{s:?}{g}")));
    let AtComposer { tl, w, view, mut a, mut others, _keep } = at_composer(cx, &name);
    let ks = keystroke(cx, k);
    let held = hold(cx, &tl, w, &view, &ks, shape, at.map(|(s, g)| (s.verb(P1), g, by)));
    let sent = sent(&mut a);
    let ran = Ran::new(held.trace, sent, &mut others, at.map(|(s, _)| s).filter(|_| by == By::Agent), held.did, held.moved);
    drop(tl);
    ran
}

/// `k` held in the user's composer, with each step at each gap of each
/// shape, reaches at every event what it reaches with no step, moves
/// nothing at its boundary, and sends nothing elsewhere but its own
/// attach. `alone` checks the run with none.
fn composer_same_with_and_without(cx: &mut TestAppContext, k: &str, alone_is: impl Fn(Shape, &Run)) {
    let mut out = Vec::new();
    for shape in shapes(&keystroke(cx, k)) {
        let alone = composer_hold(cx, k, shape, None, By::Agent);
        alone_is(shape, &alone.run);
        alone.alone_is_quiet(format!("{shape:?}"));
        for &gap in shape.gaps() {
            for s in [Step::Split, Step::Scroll, Step::Open] {
                let with = composer_hold(cx, k, shape, Some((s, gap)), By::Agent);
                out.extend(differs(&format!("{shape:?}, {s:?} before event {gap}"), &with, &[Ok(())], &lives_of(s, B), &alone.run));
            }
        }
    }
    assert!(out.is_empty(), "{k:?} held: a step inside the hold changed what it reached:\n{}", out.join("\n"));
}

/// The composer's text after the hold, with no step.
fn typed(r: &Run) -> Option<&str> {
    r.trace.last().map(|h| h.composer.as_str())
}

#[gpui_kit::test]
fn a_held_letter_with_an_agent_step_inside_reaches_what_it_would_have(cx: &mut TestAppContext) {
    composer_same_with_and_without(cx, "a", |shape, r| {
        assert_eq!(typed(r), Some("a draftaaaa"), "{shape:?}: the press and its three repeats typed");
    });
}

#[gpui_kit::test]
fn a_held_backspace_with_an_agent_step_inside_reaches_what_it_would_have(cx: &mut TestAppContext) {
    composer_same_with_and_without(cx, "backspace", |shape, r| {
        assert_eq!(typed(r), Some("a d"), "{shape:?}: the press and its three repeats deleted");
    });
}

#[gpui_kit::test]
fn a_held_esc_with_an_agent_step_inside_reaches_what_it_would_have(cx: &mut TestAppContext) {
    composer_same_with_and_without(cx, "escape", |_, _| {});
}

#[gpui_kit::test]
fn a_held_composer_enter_with_an_agent_step_inside_reaches_what_it_would_have(cx: &mut TestAppContext) {
    composer_same_with_and_without(cx, "enter", |_, _| {});
}

#[gpui_kit::test]
fn a_held_ctrl_enter_with_an_agent_step_inside_reaches_what_it_would_have(cx: &mut TestAppContext) {
    composer_same_with_and_without(cx, if cfg!(target_os = "macos") { "cmd-enter" } else { "ctrl-enter" }, |_, _| {});
}

/// A held Tab walks the window's tab stops, one each key-down: from P0's
/// composer to P1's, the rail's find, P0's again (this window isn't
/// active, as for every composer key here: no focus event moves the
/// focused pane after the keys). A step inside the hold moves nothing at
/// its boundary (I4), and each Tab after it reaches what the desk with no
/// agent reaches from the same stop in the same drawn layout. A scroll or
/// an open adds no stop: the hold with no step. A split adds its new
/// pane's composer to the walk (on P1, the next Tab goes there and not to
/// the find), so its run without the agent has the same split at the same
/// gap, drawn as the agent's is ([`outside`]); that run, too, moves
/// nothing at its boundary, so a focus moved by `split_into` itself (both
/// runs') is caught there, not agreed on.
///
/// A scroll or an open of P1 while the keys are in P1's composer (the
/// event before it put them there) is G1's: the pane with the keys, read
/// from the window's focus holder, though the model still has P0 (this
/// window's focus events never move it; Shady's G1 ruling on desk #268).
/// Refused, it changes nothing: the hold as it goes with no step, no
/// attachment. A split of P1 names only its new pane, and the composer's
/// keys don't make P1's resize G1's (I4's rows rule reads rows): admitted
/// at every gap, as every other gap's step is (`g1_keys_tests` keeps the
/// mismatch's own cases).
#[gpui_kit::test]
fn a_held_tab_with_an_agent_step_inside_reaches_what_it_would_have(cx: &mut TestAppContext) {
    let mut out = Vec::new();
    for shape in shapes(&keystroke(cx, "tab")) {
        let alone = composer_hold(cx, "tab", shape, None, By::Agent);
        assert_eq!(alone.run.trace[0].keys, "P1 composer", "{shape:?}: the press walked from P0's composer to P1's");
        alone.alone_is_quiet(format!("{shape:?}"));
        for &gap in shape.gaps() {
            for s in [Step::Split, Step::Scroll, Step::Open] {
                let what = format!("{shape:?}, {s:?} before event {gap}");
                let with = composer_hold(cx, "tab", shape, Some((s, gap)), By::Agent);
                if !matches!(s, Step::Split) && gap > 0 && alone.run.trace[gap - 1].keys == "P1 composer" {
                    out.extend(differs(&format!("{what}, the keys in P1"), &with, &[Err(FOCUSED_PANE)], &[], &alone.run));
                    continue;
                }
                let without = match s {
                    Step::Split => {
                        let made = composer_hold(cx, "tab", shape, Some((s, gap)), By::Outside);
                        out.extend(differs(&format!("{what}, made outside"), &made, &[Ok(())], &[], &made.run));
                        made.run
                    }
                    Step::Scroll | Step::Open => alone.run.clone(),
                };
                out.extend(differs(&what, &with, &[Ok(())], &lives_of(s, B), &without));
            }
        }
    }
    assert!(out.is_empty(), "\"tab\" held: a step inside the hold changed what it reached:\n{}", out.join("\n"));
}

// ---- the card's keys ----

/// The key `card` takes: Space on its Allow all box, Enter in its secret
/// field.
fn card_key(card: Card) -> &'static str {
    match card {
        Card::AllowAll => "space",
        Card::Secret => "enter",
    }
}

/// `card`'s key held at the card in P1 ([`card_start`]), the agent's step
/// on P0 at `at`; it did something there. The other connections: A's,
/// and the daemon's later attaches.
fn card_hold(cx: &mut TestAppContext, card: Card, shape: Shape, at: Option<(Step, usize)>) -> Ran {
    let name = format!("h-{card:?}-{shape:?}-{}", at.map_or("none".to_string(), |(s, g)| format!("{s:?}{g}")));
    let CardStart { tl, w, view, mut b, others, attaches, start: _, was, _keep } = card_start(cx, card, &name);
    let mut others = Others::new(others, attaches);
    let ks = keystroke(cx, card_key(card));
    let held = hold(cx, &tl, w, &view, &ks, shape, at.map(|(s, g)| (s.verb(P0), g, By::Agent)));
    if let (Some((s, _)), Some(now)) = (at, held.after) {
        let did = match s {
            Step::Split => now.0 == 3,
            Step::Scroll => now.1 == 0,
            Step::Open => now.3 && !now.4,
        };
        assert!(did, "{name}: the step did nothing beside the card: {was:?}, then {now:?}");
    }
    let to_b = sent(&mut b);
    let ran = Ran::new(held.trace, to_b, &mut others, at.map(|(s, _)| s), held.did, held.moved);
    drop(tl);
    ran
}

/// `card`'s key held, with each step at each gap of each shape, reaches
/// at every event what it reaches with no step. With none, it acts once
/// and nothing reaches another connection: the box checked by the press
/// and still checked at the key-up, or the secret sent as B's answer to
/// prompt 7, once.
fn card_same_with_and_without(cx: &mut TestAppContext, card: Card) {
    let mut out = Vec::new();
    for shape in shapes(&keystroke(cx, card_key(card))) {
        let alone = card_hold(cx, card, shape, None);
        match card {
            Card::AllowAll => {
                let boxes: Vec<_> = alone.run.trace.iter().map(|h| h.card).collect();
                assert!(boxes.iter().all(|c| *c == Some((7, true))), "{shape:?}: checked by the press, and only by it: {boxes:?}");
                assert_eq!(alone.run.sent, Vec::<Value>::new(), "{shape:?}: Space sends nothing");
            }
            Card::Secret => {
                let answers: Vec<_> = alone.run.sent.iter().filter(|f| f["cmd"]["cmd"] == "answer").collect();
                assert!(
                    answers.len() == 1 && answers[0]["cmd"]["prompt_id"] == 7 && answers[0]["session_id"] == B,
                    "{shape:?}: one answer to B's prompt 7: {:?}",
                    alone.run.sent
                );
            }
        }
        alone.alone_is_quiet(format!("{shape:?}"));
        for &gap in shape.gaps() {
            for s in [Step::Split, Step::Scroll, Step::Open] {
                let with = card_hold(cx, card, shape, Some((s, gap)));
                out.extend(differs(&format!("{shape:?}, {s:?} before event {gap}"), &with, &[Ok(())], &lives_of(s, A), &alone.run));
            }
        }
    }
    assert!(out.is_empty(), "{card:?}'s key held: a step inside the hold changed what it reached:\n{}", out.join("\n"));
}

/// Ignored for a bug on main, not an agent's: with no step, the box the
/// press checks is unchecked by the key-up after the repeats (red run
/// 50771846131: `[true, true, true, true, false]`). Run it with
/// `--ignored`.
#[gpui_kit::test]
#[ignore = "main bug: held Space on Allow all toggles again on key-up; see d2-remaining §3"]
fn a_held_space_on_allow_all_with_an_agent_step_inside_reaches_what_it_would_have(cx: &mut TestAppContext) {
    card_same_with_and_without(cx, Card::AllowAll);
}

#[gpui_kit::test]
fn a_held_secret_fields_enter_with_an_agent_step_inside_reaches_what_it_would_have(cx: &mut TestAppContext) {
    card_same_with_and_without(cx, Card::Secret);
}

// ---- an IME's composition ----

/// The field the user composes in: P0's composer, or P0's find bar.
#[derive(Clone, Copy, Debug)]
enum Field {
    Composer,
    Find,
}

/// The composition: its start, two updates, its commit.
const COMPOSE: [Text<'static>; 4] = [Text::Mark("k"), Text::Mark("か"), Text::Mark("かん"), Text::Commit("漢")];

/// The time between two of its events.
const BETWEEN: Duration = Duration::from_millis(120);

/// A composition in `field` ([`at_composer`], the find bar opened by its
/// key), the agent's `step` on P1 tried after each of its events but the
/// commit, and once after the commit, each try marked on each side before
/// the clock moves or the next event comes ([`at_boundary`]). What each
/// event reached, then what the keys had after the last try.
fn ime_run(cx: &mut TestAppContext, field: Field, s: Option<Step>) -> Ran {
    let name = format!("ime-{field:?}-{}", s.map_or("none".to_string(), |s| format!("{s:?}")));
    let AtComposer { tl, w, view, mut a, mut others, _keep } = at_composer(cx, &name);
    if matches!(field, Field::Find) {
        VisualTestContext::from_window(w, cx).simulate_keystrokes(crate::find_view::find_key(cfg!(target_os = "macos")));
        tl.elapse(cx, w, &view, Duration::ZERO);
        assert_eq!(here(cx, w, &view).keys, "P0 find", "{name}: the find bar has the keys");
    }
    let (mut trace, mut did, mut moved) = (Vec::new(), Vec::new(), Vec::new());
    let mut attempt = |cx: &mut TestAppContext, when: String| {
        if let Some(s) = s {
            let (d, m) = at_boundary(cx, w, &view, when, |cx| step(cx, w, &view, &s.verb(P1)));
            did.push(d);
            moved.extend(m);
        }
    };
    for (i, t) in COMPOSE.into_iter().enumerate() {
        if i > 0 {
            attempt(cx, format!("the try after event {}", i - 1));
            pass(cx, &tl, w, &view, BETWEEN);
        }
        put(cx, w, &view, t);
        trace.push(here(cx, w, &view));
    }
    pass(cx, &tl, w, &view, BETWEEN);
    attempt(cx, "the try after the commit".to_string());
    pass(cx, &tl, w, &view, BETWEEN);
    trace.push(here(cx, w, &view));
    let sent = sent(&mut a);
    let ran = Ran::new(trace, sent, &mut others, s, did, moved);
    drop(tl);
    ran
}

/// A composition in `field`, with each step tried inside it, reaches what
/// it reaches with no step: each try inside it is `busy: gesture` (G4)
/// and moves nothing, and once the composition is over the step is
/// admitted and moves nothing either. With none, the start marks its text
/// and the commit lands it in the field, nothing marked.
fn ime_same_with_and_without(cx: &mut TestAppContext, field: Field) {
    let alone = ime_run(cx, field, None);
    let text = |h: &Here| match field {
        Field::Composer => h.composer.clone(),
        Field::Find => h.find.clone().unwrap_or_default(),
    };
    let before = match field {
        Field::Composer => DRAFT,
        Field::Find => "",
    };
    assert!(alone.run.trace[0].marked.is_some(), "{field:?}: the composition under way: {:?}", alone.run.trace[0]);
    let committed = &alone.run.trace[COMPOSE.len() - 1];
    assert_eq!((text(committed), committed.marked.clone()), (format!("{before}漢"), None), "{field:?}: the commit landed");
    alone.alone_is_quiet(format!("{field:?}"));
    let busy = Err(Refusal::new(Code::Busy, policy::GESTURE));
    let want = [busy, busy, busy, Ok(())];
    let mut out = Vec::new();
    for s in [Step::Split, Step::Scroll, Step::Open] {
        let with = ime_run(cx, field, Some(s));
        out.extend(differs(&format!("{s:?}"), &with, &want, &lives_of(s, B), &alone.run));
    }
    assert!(out.is_empty(), "{field:?}: a step inside a composition:\n{}", out.join("\n"));
}

#[gpui_kit::test]
fn an_agent_step_inside_a_composition_in_the_composer_waits_for_its_commit(cx: &mut TestAppContext) {
    ime_same_with_and_without(cx, Field::Composer);
}

/// Ignored for a product gap, not this test's: a pane's find bar is not
/// among `AppView::text_fields` (`presence.rs`), so `composing_now` and G4
/// don't see its composition, and the step is admitted inside it. Desk
/// #269 makes the find bar one of the window's text fields and unignores
/// this.
#[gpui_kit::test]
#[ignore = "G4 gap: a composition in a pane's find bar isn't under way (text_fields lacks search.input); fixed and unignored by desk #269"]
fn an_agent_step_inside_a_composition_in_the_find_bar_waits_for_its_commit(cx: &mut TestAppContext) {
    ime_same_with_and_without(cx, Field::Find);
}
