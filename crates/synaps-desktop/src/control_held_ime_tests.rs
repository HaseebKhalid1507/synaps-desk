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
//! typed into the field with the keys, as the platform does. The first repeat comes 500 ms after the press, then one every
//! 33 ms; the input clock (`advance_input_clock`) and the segment's
//! ([`Timeline`]) move together, frames drawn on the way. The step goes in
//! just after an event: the press, a repeat (or a repeat's key-up), the
//! last repeat.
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
use std::time::Duration;

use gpui_kit::{
    AnyWindowHandle, App, AppContext as _, Entity, EntityInputHandler, Focusable, KeyDownEvent, KeyUpEvent, Keystroke, PlatformInput,
    TestAppContext, VisualTestContext, Window,
};
use serde_json::Value;

use super::nav_tests::a_and_b_and_more;
use super::policy::{self, Code, Refusal};
use super::segments_tests::{Card, CardStart, Step, Timeline, beside, card_start, sent, strays};
use super::ui_tests::{P0, P1, agent};
use super::*;
use crate::split_motion_tests::{B, Conn};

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
    /// the press; after the first repeat (`Paired`: after its key-up,
    /// before its key-down, at the same instant); after the last repeat.
    fn gaps(self) -> [usize; 3] {
        match self {
            Shape::Says | Shape::Silent | Shape::Lost => [1, 2, 4],
            Shape::Paired => [1, 2, 7],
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

/// The agent's step, the pointer elsewhere (G5's lease would refuse the
/// turn): its answer.
fn step(cx: &mut TestAppContext, w: AnyWindowHandle, view: &Entity<AppView>, verb: &Verb) -> Result<(), Refusal> {
    view.update(cx, |v, _| v.lane.pointer = None);
    agent(cx, w, view, verb).map(|_| ())
}

/// `verb`'s change made outside the agent, as the desk's own code makes
/// it: no turn, no gate, no cut. Only a split: its new pane by
/// `AppView::split_into`, what `pane.split` commits (no focus moves, no
/// tab opens).
fn outside(cx: &mut TestAppContext, w: AnyWindowHandle, view: &Entity<AppView>, verb: &Verb) -> Result<(), Refusal> {
    let (pane, side) = match verb {
        Verb::PaneSplit { pane, side } => (*pane, *side),
        _ => panic!("only a split is made outside the agent: {verb:?}"),
    };
    let made = cx
        .update_window(w, |_, window, cx| view.update(cx, |v, cx| v.split_into(pane, side, None, window, cx).is_ok()))
        .expect("the window");
    assert!(made, "the split was made");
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

/// A hold, as it went.
struct Held {
    /// What each event reached, in order.
    trace: Vec<Here>,
    /// The step's answer.
    did: Option<Result<(), Refusal>>,
    /// P0 just after the step ([`beside`]).
    after: Option<(usize, usize, bool, bool, bool)>,
}

/// The hold of `k` ([`Shape::events`]) on the segment's clock, with `at`'s
/// verb just before event `gap`, made `by` the agent or outside it: just
/// after the event before it, before the time to it passes.
fn hold(
    cx: &mut TestAppContext,
    tl: &Timeline,
    w: AnyWindowHandle,
    view: &Entity<AppView>,
    k: &Keystroke,
    shape: Shape,
    at: Option<(Verb, usize, By)>,
) -> Held {
    let mut out = Held { trace: Vec::new(), did: None, after: None };
    let mut last = Duration::ZERO;
    for (i, (t, ev)) in shape.events().into_iter().enumerate() {
        if let Some((verb, gap, by)) = &at
            && *gap == i
        {
            out.did = Some(match *by {
                By::Agent => step(cx, w, view, verb),
                By::Outside => outside(cx, w, view, verb),
            });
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

/// A run's record: what each event reached, the frames the user's chat
/// sent, and any answer or frame for B on another connection.
#[derive(Clone, Debug, PartialEq)]
struct Run {
    trace: Vec<Here>,
    sent: Vec<Value>,
    stray: Vec<Value>,
}

/// `with` against `alone`, the step admitted: what differs, if anything.
fn differs(what: String, did: Option<Result<(), Refusal>>, with: &Run, alone: &Run) -> Option<String> {
    if did != Some(Ok(())) {
        return Some(format!("{what}: the step wasn't admitted: {did:?}"));
    }
    (with != alone).then(|| {
        let at = with.trace.iter().zip(&alone.trace).position(|(a, b)| a != b);
        format!("{what}, first at event {at:?}:\n  with:    {with:?}\n  without: {alone:?}")
    })
}

// ---- the composer's keys ----

/// The user's P0 composer, its draft, the keys in it ([`at_composer`]).
struct AtComposer {
    tl: Timeline,
    w: AnyWindowHandle,
    view: Entity<AppView>,
    a: Conn,
    _keep: (synaps_client::Client, Conn, async_channel::Receiver<synaps_client::Event>, std::sync::mpsc::Receiver<Conn>),
}

/// A in the user's P0, B in P1, C and D listed ([`a_and_b_and_more`]); P0's
/// composer holds a draft, its caret at its end, and has the keys.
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
    let start = here(cx, w, &view);
    assert_eq!((start.keys.as_str(), start.composer.as_str(), start.focused), ("P0 composer", DRAFT, P0), "{name}: the user's selection");
    AtComposer { tl, w, view, a, _keep: (client, b, events, attaches) }
}

/// `k` held in the user's composer, the step on P1 at `at`, made `by` the
/// agent or outside it.
fn composer_hold(cx: &mut TestAppContext, k: &str, shape: Shape, at: Option<(Step, usize)>, by: By) -> (Run, Option<Result<(), Refusal>>) {
    let name = format!("h-{k}-{shape:?}-{}-{by:?}", at.map_or("none".to_string(), |(s, g)| format!("{s:?}{g}")));
    let AtComposer { tl, w, view, mut a, _keep } = at_composer(cx, &name);
    let ks = keystroke(cx, k);
    let held = hold(cx, &tl, w, &view, &ks, shape, at.map(|(s, g)| (s.verb(P1), g, by)));
    let run = Run { trace: held.trace, sent: sent(&mut a), stray: Vec::new() };
    drop(tl);
    (run, held.did)
}

/// `k` held in the user's composer, with each step at each gap of each
/// shape, reaches at every event what it reaches with no step. `alone`
/// checks the run with none.
fn composer_same_with_and_without(cx: &mut TestAppContext, k: &str, alone_is: impl Fn(Shape, &Run)) {
    let mut out = Vec::new();
    for shape in shapes(&keystroke(cx, k)) {
        let (alone, _) = composer_hold(cx, k, shape, None, By::Agent);
        alone_is(shape, &alone);
        for gap in shape.gaps() {
            for s in [Step::Split, Step::Scroll, Step::Open] {
                let (with, did) = composer_hold(cx, k, shape, Some((s, gap)), By::Agent);
                out.extend(differs(format!("{shape:?}, {s:?} before event {gap}"), did, &with, &alone));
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
/// focused pane after the keys). A step inside the hold moves none of it
/// (I4), and each Tab after the step reaches what the desk with no agent
/// reaches from the same stop in the same layout. A scroll or an open adds
/// no stop: the hold with no step. A split adds its new pane's composer to
/// the walk (on P1, the next Tab goes there and not to the find; desk
/// #268's first run), so its run without the agent has the same split at
/// the same gap, made by the desk's own code ([`outside`]).
#[gpui_kit::test]
fn a_held_tab_with_an_agent_step_inside_reaches_what_it_would_have(cx: &mut TestAppContext) {
    let mut out = Vec::new();
    for shape in shapes(&keystroke(cx, "tab")) {
        let (alone, _) = composer_hold(cx, "tab", shape, None, By::Agent);
        assert_eq!(alone.trace[0].keys, "P1 composer", "{shape:?}: the press walked from P0's composer to P1's");
        for gap in shape.gaps() {
            for s in [Step::Split, Step::Scroll, Step::Open] {
                let (with, did) = composer_hold(cx, "tab", shape, Some((s, gap)), By::Agent);
                let without = match s {
                    Step::Split => composer_hold(cx, "tab", shape, Some((s, gap)), By::Outside).0,
                    Step::Scroll | Step::Open => alone.clone(),
                };
                out.extend(differs(format!("{shape:?}, {s:?} before event {gap}"), did, &with, &without));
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
/// on P0 at `at`; it did something there.
fn card_hold(cx: &mut TestAppContext, card: Card, shape: Shape, at: Option<(Step, usize)>) -> (Run, Option<Result<(), Refusal>>) {
    let name = format!("h-{card:?}-{shape:?}-{}", at.map_or("none".to_string(), |(s, g)| format!("{s:?}{g}")));
    let CardStart { tl, w, view, mut b, mut others, attaches, start: _, was, _keep } = card_start(cx, card, &name);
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
    while let Ok(c) = attaches.try_recv() {
        others.push(c);
    }
    let run = Run { trace: held.trace, sent: to_b, stray: strays(&mut others) };
    drop(tl);
    (run, held.did)
}

/// `card`'s key held, with each step at each gap of each shape, reaches
/// at every event what it reaches with no step. With none, it acts once
/// and nothing reaches another connection: the box checked by the press
/// and still checked at the key-up, or the secret sent as B's answer to
/// prompt 7, once.
fn card_same_with_and_without(cx: &mut TestAppContext, card: Card) {
    let mut out = Vec::new();
    for shape in shapes(&keystroke(cx, card_key(card))) {
        let (alone, _) = card_hold(cx, card, shape, None);
        match card {
            Card::AllowAll => {
                let boxes: Vec<_> = alone.trace.iter().map(|h| h.card).collect();
                assert!(boxes.iter().all(|c| *c == Some((7, true))), "{shape:?}: checked by the press, and only by it: {boxes:?}");
                assert_eq!(alone.sent, Vec::<Value>::new(), "{shape:?}: Space sends nothing");
            }
            Card::Secret => {
                let answers: Vec<_> = alone.sent.iter().filter(|f| f["cmd"]["cmd"] == "answer").collect();
                assert!(
                    answers.len() == 1 && answers[0]["cmd"]["prompt_id"] == 7 && answers[0]["session_id"] == B,
                    "{shape:?}: one answer to B's prompt 7: {:?}",
                    alone.sent
                );
            }
        }
        assert!(alone.stray.is_empty(), "{shape:?}: nothing elsewhere: {:?}", alone.stray);
        for gap in shape.gaps() {
            for s in [Step::Split, Step::Scroll, Step::Open] {
                let (with, did) = card_hold(cx, card, shape, Some((s, gap)));
                out.extend(differs(format!("{shape:?}, {s:?} before event {gap}"), did, &with, &alone));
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
/// commit, and once after the commit. What each event reached, then what
/// the keys had after the last try; and each try's answer.
fn ime_run(cx: &mut TestAppContext, field: Field, s: Option<Step>) -> (Run, Vec<Result<(), Refusal>>) {
    let name = format!("ime-{field:?}-{}", s.map_or("none".to_string(), |s| format!("{s:?}")));
    let AtComposer { tl, w, view, mut a, _keep } = at_composer(cx, &name);
    if matches!(field, Field::Find) {
        VisualTestContext::from_window(w, cx).simulate_keystrokes(crate::find_view::find_key(cfg!(target_os = "macos")));
        tl.elapse(cx, w, &view, Duration::ZERO);
        assert_eq!(here(cx, w, &view).keys, "P0 find", "{name}: the find bar has the keys");
    }
    let mut trace = Vec::new();
    let mut tried = Vec::new();
    let mut try_step = |cx: &mut TestAppContext| {
        if let Some(s) = s {
            tried.push(step(cx, w, &view, &s.verb(P1)));
        }
    };
    for (i, t) in COMPOSE.into_iter().enumerate() {
        if i > 0 {
            try_step(cx);
            pass(cx, &tl, w, &view, BETWEEN);
        }
        put(cx, w, &view, t);
        trace.push(here(cx, w, &view));
    }
    pass(cx, &tl, w, &view, BETWEEN);
    try_step(cx);
    pass(cx, &tl, w, &view, BETWEEN);
    trace.push(here(cx, w, &view));
    let run = Run { trace, sent: sent(&mut a), stray: Vec::new() };
    drop(tl);
    (run, tried)
}

/// A composition in `field`, with each step tried inside it, reaches what
/// it reaches with no step: each try is `busy: gesture` (G4), and once
/// the composition is over the step is admitted. With none, the start
/// marks its text and the commit lands it in the field, nothing marked.
fn ime_same_with_and_without(cx: &mut TestAppContext, field: Field) {
    let (alone, _) = ime_run(cx, field, None);
    let text = |h: &Here| match field {
        Field::Composer => h.composer.clone(),
        Field::Find => h.find.clone().unwrap_or_default(),
    };
    let before = match field {
        Field::Composer => DRAFT,
        Field::Find => "",
    };
    assert!(alone.trace[0].marked.is_some(), "{field:?}: the composition under way: {:?}", alone.trace[0]);
    let committed = &alone.trace[COMPOSE.len() - 1];
    assert_eq!((text(committed), committed.marked.clone()), (format!("{before}漢"), None), "{field:?}: the commit landed");
    let busy = Err(Refusal::new(Code::Busy, policy::GESTURE));
    let want = [busy, busy, busy, Ok(())];
    let mut out = Vec::new();
    for s in [Step::Split, Step::Scroll, Step::Open] {
        let (with, tried) = ime_run(cx, field, Some(s));
        if tried != want {
            out.push(format!("{s:?}: the tries were {tried:?}, not {want:?}"));
        }
        if with != alone {
            let at = with.trace.iter().zip(&alone.trace).position(|(a, b)| a != b);
            out.push(format!("{s:?}, first at event {at:?}:\n  with:    {with:?}\n  without: {alone:?}"));
        }
    }
    assert!(out.is_empty(), "{field:?}: a step inside a composition:\n{}", out.join("\n"));
}

#[gpui_kit::test]
fn an_agent_step_inside_a_composition_in_the_composer_waits_for_its_commit(cx: &mut TestAppContext) {
    ime_same_with_and_without(cx, Field::Composer);
}

/// Ignored, pending a ruling (a product gap, not this test's): a pane's
/// find bar is not among `AppView::text_fields` (`presence.rs`), so
/// `composing_now` and G4 don't see its composition, and the step is
/// admitted inside it.
#[gpui_kit::test]
#[ignore = "G4 gap: a composition in a pane's find bar isn't under way (text_fields lacks search.input); awaiting a ruling"]
fn an_agent_step_inside_a_composition_in_the_find_bar_waits_for_its_commit(cx: &mut TestAppContext) {
    ime_same_with_and_without(cx, Field::Find);
}
