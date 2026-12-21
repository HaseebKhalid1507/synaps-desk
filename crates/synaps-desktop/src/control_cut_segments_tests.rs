//! app-control family 2, 3d: segments cut from each human destination
//! selection a trace makes (DESIGN v4.1 §6, "Segments"; Shady #238 R1:
//! the segments started "at one composer" and tested "three isolated step
//! kinds", "not replayed segments cut from each human destination
//! selection"). The trace is cut at each selection of the user's: a
//! focus change, a tab click, a view or Find the user opens, the keys
//! put on a card. Each segment runs again from its own start state, with
//! and without its agent steps; a fresh key, 0 ms, 1 ms, 801 ms and 10 s
//! after each of its agent steps, reaches the same handler and target in
//! both runs. Later history need not match: a run ends at its key.
//!
//! **The traces.** A trace is a script of acts ([`Act`]): the user's
//! real input (pointer moves, clicks, drags, the wheel, typing, keys),
//! the agent's calls, and time passing on the segment's clock
//! ([`Timeline`]: the scheduler's, the card's arm and the motion clock
//! pinned to it). It is recorded once, as it is made, and each run plays
//! it again, act for act, in a window of its own: the same acts reach the
//! same window, and each run checks that they did (every agent call
//! answered as it was, the user's destination at each cut as it was).
//! - **The tours** ([`record_tour`]): the user's selections are the
//!   point, each made by real input, §6's kinds each once. The user
//!   clicks P0's composer and types a draft; opens Settings by its key;
//!   clicks A's tab back; opens Find by its key; clicks the card's Allow
//!   all box in P1 (B's confirm waiting there, G2 freezing P1); clicks a
//!   pane neither theirs nor frozen. The secret tour clicks into B's
//!   secret field and types the secret. Between two selections, the
//!   agent's steps: verbs of all nine forms drawn at random
//!   ([`super::trace_tests::verb`]), one after the other until one is
//!   admitted (at most [`TRIES`]); P2, an empty pane below P0, gives them
//!   a pane neither the user's nor frozen.
//! - **A seeded trace** ([`record_seed`]): #238's dice, roll for roll
//!   (`trace_tests`' events and verbs from the same seed), cut wherever
//!   its own clicks, drags and keys happen to move the destination.
//!
//! **The cut.** After each of the user's acts, the destination is read
//! ([`Dest`]: what has the keys, named by pane and field; the focused
//! pane; the tab it shows; its Find bar; the palette). Where it moved, a
//! segment starts. An agent's step never moves it (I4): the recording
//! asserts it after each step and after its landing.
//!
//! **The runs.** For each agent step `j` of a segment and each delay:
//! with, every act to `j`; without, every act before the segment's start,
//! then the segment's own acts to `j` but the agent's. Each attach asked
//! for is answered at each agent step's place, in both runs alike, and
//! never at `j` itself (the key comes with `j`'s attach on its way). Then
//! the delay ([`When`]: now, before the next frame; or 1 ms, 801 ms,
//! 10 s, a frame every 16 ms), and the key. Compared: what the key found
//! ([`Took`]), what it reached, and every input frame on every connection
//! after it (the attachments' own frames and the upkeep aside). G5's
//! lease reads the wall clock, so the agent's calls come with the pointer
//! elsewhere (as `segments_tests`' do): a replay never rests on how fast
//! the machine played it.
//!
//! What the key finds must be the same in both runs too, with one
//! exception, history: where the segment's own pointer acts (a move, a
//! click, a drag, the wheel) come after one of its admitted agent steps
//! and before the key, they fall on the layout that step left (a press
//! in a region it changed is refused until re-aimed, I7, or lands on
//! another target), so the two runs may part there; that key has no
//! common start, and it is said, not compared. The tours have none: their
//! agent steps follow the selection, and the next selection's pointer
//! comes after them all.
//!
//! **Tab** walks the window's tab stops, and an agent's step may add or
//! take away stops (a pane, a view, the rail): Shady's #268 ruling, "allowing
//! the user's later Tab to visit a newly added composer is correct". Where
//! Tab's stop differs, the two runs' drawn walks are read ([`walk`]) and
//! the difference must be the layout's alone ([`tab_normal`]): Tab's stop
//! is a live stop of its own walk in each; the stops both walks have keep
//! their order; the user's pane's stops are the same; every stop one walk
//! has and the other doesn't is in a pane the agent's steps made, took away
//! or changed, or on a side they toggled; and the next stop both walks
//! have, from Tab's, is the same. Each such case is said.
//!
//! The keys: Esc, Esc Esc, Ctrl/Cmd+Enter, Tab and Enter (a composer's,
//! the find bar's, a secret field's, wherever the keys are) in every
//! segment; Space where the keys are on the Allow all box.

use std::collections::HashMap;
use std::io::BufRead as _;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc;
use std::time::{Duration, Instant};

use gpui_kit::{
    AnyWindowHandle, AppContext as _, Bounds, Entity, FocusHandle, Focusable as _, Modifiers, MouseButton, Pixels, Point, ScrollDelta,
    ScrollEvent, TestAppContext, VisualTestContext, point, px,
};
use serde_json::Value;

use super::held_ime_tests::{Here, here, life, upkeep};
use super::nav_tests::{C, D, a_and_b_and_more};
use super::policy::{Holder, Refusal};
use super::segments_tests::{Card, SECRET, Timeline};
use super::trace_tests::{Asked, Dice, Forms, asked, verb};
use super::ui_tests::{P0, P1, a_and_b_with, agent, poll, world};
use super::*;
use crate::split_motion_tests::{A, Conn, attached, frame};
use crate::tabs::Kind;
use crate::test_waits;

/// A trace's act.
#[derive(Clone, Debug)]
enum Act {
    /// The pointer moves there.
    Move(Point<Pixels>),
    /// A click there.
    Click(Point<Pixels>),
    /// A drag: down at the first, a move held, up at the second.
    Drag(Point<Pixels>, Point<Pixels>),
    /// The wheel there, so many lines.
    Wheel(Point<Pixels>, f32),
    /// Text typed where the keys are.
    Type(&'static str),
    /// Keys pressed (`simulate_keystrokes`), each a new press.
    Keys(&'static str),
    /// The agent's call.
    Agent(Verb),
    /// Time on the segment's clock, timer by timer, a frame at its end.
    Pass(Duration),
}

/// When the key comes after the agent's step: `Now`, on the step's own
/// instant, before the next frame; `Drawn(d)`, `d` later, a frame drawn
/// every 16 ms on the way and at its end ([`Timeline::elapse`]).
#[derive(Clone, Copy, Debug)]
enum When {
    Now,
    Drawn(Duration),
}

/// §6's four delays: 0 ms (now), 1 ms, 801 ms and 10 s.
const WHEN: [When; 4] =
    [When::Now, When::Drawn(Duration::from_millis(1)), When::Drawn(Duration::from_millis(801)), When::Drawn(Duration::from_secs(10))];

/// The fresh key.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Key {
    Esc,
    EscEsc,
    CtrlEnter,
    Tab,
    Enter,
    /// Where the keys are on the Allow all box.
    Space,
}

impl Key {
    fn keys(self) -> &'static str {
        match self {
            Key::Esc => "escape",
            Key::EscEsc => "escape escape",
            Key::CtrlEnter if cfg!(target_os = "macos") => "cmd-enter",
            Key::CtrlEnter => "ctrl-enter",
            Key::Tab => "tab",
            Key::Enter => "enter",
            Key::Space => "space",
        }
    }

    /// Whether the key is pressed in a segment starting at `d`.
    fn applies(self, d: &Dest) -> bool {
        self != Key::Space || d.keys.ends_with("allow_all")
    }
}

/// The trace.
#[derive(Clone, Copy, Debug)]
enum Trace {
    /// A tour of the user's selections, the card in P1 `Card` ([`record_tour`]).
    Tour(Card),
    /// Seed `.0`'s first `.1` steps ([`record_seed`]).
    Seed(u64, usize),
}

impl Trace {
    fn tag(self) -> &'static str {
        match self {
            Trace::Tour(Card::AllowAll) => "allow",
            Trace::Tour(Card::Secret) => "secret",
            Trace::Seed(..) => "seed",
        }
    }
}

/// The tours' dice: `trace_tests`' seed 1.
const TOUR_SEED: u64 = 0x9e37_79b9_7f4a_7c15;
/// The agent's calls between two selections of a tour: until one is
/// admitted, at most this many.
const TRIES: usize = 6;
/// The seeded trace: seed 1's first steps.
const SEED_STEPS: usize = 30;
/// The draft the tour's user types in P0's composer.
const DRAFT: &str = "a draft";
/// Before a click, the pointer rests over its place this long: a region
/// an agent's step changed is re-aimed, and the press acts (I7).
const AIM: Duration = Duration::from_millis(700);
/// The other connections read before the key (what came before it, left)
/// and after it: until none came for this long.
const BEFORE: Duration = Duration::from_millis(30);
const AFTER: Duration = Duration::from_millis(150);
/// A walk's stops, at most.
const WALK_MAX: usize = 64;

/// A tab's kind and session.
type Shown = (Kind, Option<String>);

/// The user's destination: what has the keys ([`holder`]), the focused
/// pane, the tab it shows, its Find bar open, the palette open.
#[derive(Clone, Debug, PartialEq)]
struct Dest {
    keys: String,
    focused: PaneId,
    shown: Option<Shown>,
    find: bool,
    palette: bool,
}

/// A pane, for Tab's walk: its fields' text (composer, find bar while
/// open, secret field), its strip and the tab it shows.
#[derive(Clone, Debug, PartialEq)]
struct PaneAt {
    ix: usize,
    fields: (String, Option<String>, String),
    strip: Vec<Shown>,
    shown: Option<Shown>,
}

/// What a key found, or left: what has the keys and the focused pane's
/// fields ([`Here`]), the holder named ([`holder`]), the focused pane's
/// strip and the tab it shows. For Tab's walk: every pane, and the sides
/// (the rail closed, the right panel closed).
#[derive(Clone, Debug)]
struct Took {
    here: Here,
    keys: String,
    strip: Vec<Shown>,
    shown: Option<Shown>,
    panes: Vec<PaneAt>,
    sides: (bool, bool),
}

impl Took {
    /// The same handler and target: everything but the other panes and
    /// the sides, which an agent's step may change.
    fn same(&self, o: &Took) -> bool {
        (&self.here, &self.keys, &self.strip, &self.shown) == (&o.here, &o.keys, &o.strip, &o.shown)
    }

    fn dest(&self) -> Dest {
        Dest {
            keys: self.keys.clone(),
            focused: self.here.focused,
            shown: self.shown.clone(),
            find: self.here.find.is_some(),
            palette: self.here.palette,
        }
    }

    fn pane(&self, ix: usize) -> Option<&PaneAt> {
        self.panes.iter().find(|p| p.ix == ix)
    }
}

/// What has the keys, named: [`Here`]'s field or stop (`P1 composer`, `P0
/// find`, `P1 allow_all`, `rail find`, `root`, `none`); anything else by
/// its owner, as G1 reads it (`P2 rows`, `P2 other`, `rail`, `right`,
/// `elsewhere`, `unknown`).
fn holder(cx: &mut TestAppContext, w: AnyWindowHandle, view: &Entity<AppView>) -> (Here, String) {
    let h = here(cx, w, view);
    if h.keys != "elsewhere" {
        let k = h.keys.clone();
        return (h, k);
    }
    let at = world(cx, w, view);
    let k = match at.keys {
        Holder::Pane(p) => format!("P{} {}", p.index(), if at.in_rows { "rows" } else { "other" }),
        Holder::None if at.focus_in[0] => "rail".to_string(),
        Holder::None if at.focus_in[1] => "right".to_string(),
        Holder::None => "elsewhere".to_string(),
        Holder::Unknown => "unknown".to_string(),
    };
    (h, k)
}

fn took(cx: &mut TestAppContext, w: AnyWindowHandle, view: &Entity<AppView>) -> Took {
    let (here, keys) = holder(cx, w, view);
    view.read_with(cx, |v, cx| {
        let tab = |t: &crate::tabs::Tab| (t.kind, t.session.clone());
        let mut panes: Vec<PaneAt> = v
            .panes
            .iter()
            .map(|p| {
                let tabs = v.tabs_of(p);
                PaneAt {
                    ix: p.id.index(),
                    fields: (
                        p.composer.read(cx).value().to_string(),
                        p.search.input.as_ref().filter(|_| p.search.open).map(|f| f.read(cx).value().to_string()),
                        p.secret_input.read(cx).value().to_string(),
                    ),
                    strip: tabs.iter().map(tab).collect(),
                    shown: tabs.visible().map(tab),
                }
            })
            .collect();
        panes.sort_by_key(|p| p.ix);
        Took {
            here,
            keys,
            strip: v.model.tabs.iter().map(tab).collect(),
            shown: v.model.tabs.visible().map(tab),
            panes,
            sides: (v.panels.rail_collapsed, v.panels.right_collapsed),
        }
    })
}

fn dest(cx: &mut TestAppContext, w: AnyWindowHandle, view: &Entity<AppView>) -> Dest {
    took(cx, w, view).dest()
}

/// A daemon end and the line it has read so far.
struct Peer {
    c: Conn,
    part: String,
}

/// One run: a window of its own, its clock, the daemon's ends of its
/// connections, the daemon's later attaches, the client's events.
struct Run {
    tl: Timeline,
    w: AnyWindowHandle,
    view: Entity<AppView>,
    peers: Vec<Peer>,
    attaches: mpsc::Receiver<Conn>,
    events: async_channel::Receiver<synaps_client::Event>,
    /// The new chats answered so far ([`Run::land`]).
    creates: u32,
    client: synaps_client::Client,
}

/// Each run's socket its own.
static RUNS: AtomicUsize = AtomicUsize::new(0);

/// A run's window as `trace` starts: the tours' (A in P0; B in P1, its
/// card's prompt waiting; P2 empty below P0, the agent's split; C and D
/// listed), or the seeded trace's (`trace_tests`': A in P0, B in P1, C
/// and D listed; P0's composer has the keys). The window active, the
/// lane watching, the pointer seen outside the window.
fn open(cx: &mut TestAppContext, trace: Trace, key: &str) -> Run {
    let name = format!("3d-{}-{key}-{}", trace.tag(), RUNS.fetch_add(1, Ordering::Relaxed));
    let mut tl = Timeline::new();
    let ((w, view, client, a, b, events), attaches) = match trace {
        Trace::Tour(card) => {
            let h = a_and_b_with(cx, &name, card.attached(), (1600., 900.));
            poll(cx, &h.0.1, &[(A, 4, 0), (crate::split_motion_tests::B, 1, 0), (C, 2, 0), (D, 3, 0)]);
            h
        }
        Trace::Seed(..) => a_and_b_and_more(cx, &name),
    };
    tl.start(cx, &view);
    cx.update_window(w, |_, window, _| window.activate_window()).expect("the window");
    match trace {
        Trace::Tour(_) => {
            let p2 = agent(cx, w, &view, &Verb::PaneSplit { pane: P0, side: Some(crate::split::Side::Down) });
            assert_eq!(p2.map(|r| r.pane), Ok(Some(PaneId::nth(2))), "{name}: P2, the agent's, below P0");
        }
        Trace::Seed(..) => {
            cx.update_window(w, |_, window, cx| {
                view.update(cx, |v, cx| {
                    let h = v.panes.cur.composer.read(cx).focus_handle(cx);
                    window.focus(&h, cx);
                })
            })
            .expect("the window");
        }
    }
    frame(cx, w);
    assert!(view.read_with(cx, |v, _| v.lane.watching), "{name}: the lane watching");
    let peers = [a, b].into_iter().map(|c| Peer { c, part: String::new() }).collect();
    Run { tl, w, view, peers, attaches, events, creates: 0, client }
}

impl Run {
    /// The user's act, and its frames (a time's passing: one).
    fn user(&mut self, cx: &mut TestAppContext, a: &Act) {
        if let Act::Pass(d) = *a {
            self.tl.walk(cx, &self.view, d);
        } else {
            let mut vcx = VisualTestContext::from_window(self.w, cx);
            match *a {
                Act::Move(p) => vcx.simulate_mouse_move(p, None, Modifiers::none()),
                Act::Click(p) => vcx.simulate_click(p, Modifiers::none()),
                Act::Drag(from, to) => {
                    vcx.simulate_mouse_down(from, MouseButton::Left, Modifiers::none());
                    vcx.simulate_mouse_move(to, Some(MouseButton::Left), Modifiers::none());
                    vcx.simulate_mouse_up(to, MouseButton::Left, Modifiers::none());
                }
                Act::Wheel(at, by) => {
                    vcx.simulate_event(ScrollEvent { position: at, delta: ScrollDelta::Lines(point(0., by)), ..Default::default() });
                }
                Act::Type(s) => {
                    crate::app::next_press();
                    vcx.simulate_input(s);
                }
                Act::Keys(k) => {
                    crate::app::next_press();
                    vcx.simulate_keystrokes(k);
                }
                Act::Agent(_) | Act::Pass(_) => unreachable!("not the user's"),
            }
            // What the act's own frame asked for (a focus on the next
            // frame), drawn too.
            frame(cx, self.w);
        }
        frame(cx, self.w);
    }

    /// The agent's call, the pointer elsewhere (G5's lease reads the wall
    /// clock: [`Act`]'s replays never rest on it).
    fn agent(&mut self, cx: &mut TestAppContext, verb: &Verb) -> Result<(), Refusal> {
        self.view.update(cx, |v, _| v.lane.pointer = None);
        agent(cx, self.w, &self.view, verb).map(|_| ())
    }

    /// At an agent step's place, after it (`made`) or with it left out:
    /// each attach asked for answered and landed ([`Run::land`]), and a
    /// frame where anything happened.
    fn settle(&mut self, cx: &mut TestAppContext, made: bool) {
        let waiting = !self.view.read_with(cx, |v, _| asked(v)).is_empty();
        if waiting {
            self.land(cx);
        }
        if waiting || made {
            frame(cx, self.w);
        }
    }

    /// Every attach at the daemon now, each answered as the chat its frame
    /// asked for and waited on to its own end (`trace_tests`' `land_all`):
    /// a create as the run's next new chat, by its order (the runs with
    /// and without the agent's steps number their attaches apart).
    fn land(&mut self, cx: &mut TestAppContext) {
        loop {
            let waiting: Vec<Asked> = self.view.read_with(cx, |v, _| asked(v));
            if waiting.is_empty() {
                return;
            }
            let mut c = self
                .attaches
                .recv_timeout(Duration::from_secs(5))
                .unwrap_or_else(|_| panic!("asked for, never at the daemon: {waiting:?}"));
            let chat = c.asked["session_id"].as_str().map(str::to_string);
            let a = waiting.into_iter().find(|a| a.chat == chat).unwrap_or_else(|| panic!("an attach of {chat:?} that no store waits on"));
            let given = chat.unwrap_or_else(|| {
                self.creates += 1;
                format!("20261121-030000-{:04x}", self.creates)
            });
            c.send(attached(&given, None));
            self.peers.push(Peer { c, part: String::new() });
            let end = a.clone();
            test_waits::feed(cx, self.w, &self.view, &self.events, "the attach's own landing", move |v| match end.agent {
                Some(_) => v.lane.landing_of(end.seq).is_some(),
                None => v
                    .model
                    .lives
                    .get(end.store)
                    .is_none_or(|l| l.wanted != Some(end.seq) || l.active.as_ref().is_some_and(|x| x.attach_seq == end.seq)),
            });
            if a.agent.is_some() {
                assert_eq!(self.view.read_with(cx, |v, _| v.lane.landing_of(a.seq)), Some(Landing::Landed), "{a:?}: landed");
            }
        }
    }

    /// Every input frame on every connection (and each the daemon took
    /// since) until none came for `quiet`: each whole, as the client wrote
    /// it, the upkeep and the attachments' own frames left out. Sorted:
    /// two runs' connections differ (the agent's attaches).
    fn input(&mut self, quiet: Duration) -> Vec<String> {
        let mut out = Vec::new();
        let mut last = Instant::now();
        loop {
            while let Ok(c) = self.attaches.try_recv() {
                self.peers.push(Peer { c, part: String::new() });
            }
            for p in &mut self.peers {
                let _ = p.c.r.get_ref().set_read_timeout(Some(Duration::from_millis(1)));
                while matches!(p.c.r.read_line(&mut p.part), Ok(k) if k > 0) && p.part.ends_with('\n') {
                    let f: Value = serde_json::from_str(&p.part).unwrap_or_else(|e| panic!("a frame that isn't JSON ({e}): {:?}", p.part));
                    p.part.clear();
                    last = Instant::now();
                    if !upkeep(&f) && life(&f).is_none() {
                        out.push(f.to_string());
                    }
                }
            }
            if last.elapsed() >= quiet {
                out.sort();
                return out;
            }
        }
    }

    /// The window gone, and all of the run with it.
    fn close(self, cx: &mut TestAppContext) {
        let Run { tl, w, view, peers, attaches, events, client, .. } = self;
        cx.update_window(w, |_, window, _| window.remove_window()).expect("the window");
        drop((view, peers, attaches, events, client));
        cx.update(|_| {});
        cx.run_until_parked();
        drop(tl);
    }
}

/// A segment's start: the act it starts at (0: the trace's), the user's
/// destination there, and the act that moved it there.
#[derive(Clone, Debug)]
struct Cut {
    at: usize,
    dest: Dest,
    by: String,
}

/// A trace, recorded: its acts, its cuts, and each agent call's answer.
struct Script {
    acts: Vec<Act>,
    cuts: Vec<Cut>,
    answers: HashMap<usize, Result<(), Refusal>>,
}

/// A segment of a script: its cut, and its agent steps.
struct Seg<'a> {
    cut: &'a Cut,
    agents: Vec<usize>,
}

impl Script {
    fn segments(&self) -> Vec<Seg<'_>> {
        self.cuts
            .iter()
            .enumerate()
            .map(|(i, cut)| {
                let end = self.cuts.get(i + 1).map_or(self.acts.len(), |c| c.at);
                Seg { cut, agents: (cut.at..end).filter(|&k| matches!(self.acts[k], Act::Agent(_))).collect() }
            })
            .collect()
    }
}

/// A trace as it is made: its run, its script, the destination now.
struct Rec {
    run: Run,
    script: Script,
    last: Dest,
}

impl Rec {
    fn open(cx: &mut TestAppContext, trace: Trace, key: Key) -> Self {
        let run = open(cx, trace, &format!("rec-{key:?}"));
        let last = dest(cx, run.w, &run.view);
        let start = Cut { at: 0, dest: last.clone(), by: "the trace's start".into() };
        Rec { run, script: Script { acts: Vec::new(), cuts: vec![start], answers: HashMap::new() }, last }
    }

    /// The user's act; a cut after it if it moved the destination.
    fn user(&mut self, cx: &mut TestAppContext, a: Act) -> bool {
        self.run.user(cx, &a);
        let by = format!("act {}, {a:?}", self.script.acts.len());
        self.script.acts.push(a);
        let now = dest(cx, self.run.w, &self.run.view);
        let moved = now != self.last;
        if moved {
            self.script.cuts.push(Cut { at: self.script.acts.len(), dest: now.clone(), by });
            self.last = now;
        }
        moved
    }

    /// A user's act that selects nothing.
    fn plain(&mut self, cx: &mut TestAppContext, a: Act) {
        let what = format!("{a:?}");
        assert!(!self.user(cx, a), "{what} moved the user's destination: {:?}", self.last);
    }

    /// The user's selection by `a` (a click's place rested over first:
    /// [`AIM`]); where it took the keys.
    fn select(&mut self, cx: &mut TestAppContext, a: Act) -> Dest {
        if let Act::Click(at) = a {
            self.plain(cx, Act::Move(at));
            self.plain(cx, Act::Pass(AIM));
        }
        let what = format!("{a:?}");
        assert!(self.user(cx, a), "the user's selection, {what}, moved nothing: {:?}", self.last);
        self.last.clone()
    }

    /// The agent's call: its answer, the user's destination unmoved by it
    /// and by its landing (I4).
    fn agent(&mut self, cx: &mut TestAppContext, verb: Verb) -> Result<(), Refusal> {
        let k = self.script.acts.len();
        let got = self.run.agent(cx, &verb);
        assert_eq!(dest(cx, self.run.w, &self.run.view), self.last, "act {k}, {verb:?} ({got:?}): the user's destination (I4)");
        self.script.answers.insert(k, got);
        self.script.acts.push(Act::Agent(verb));
        self.run.settle(cx, true);
        assert_eq!(dest(cx, self.run.w, &self.run.view), self.last, "act {k}: after its landing and frame (I4)");
        got
    }

    /// The agent's steps between two selections: verbs of all nine forms
    /// at random, until one is admitted ([`TRIES`] at most); then time.
    fn burst(&mut self, cx: &mut TestAppContext, d: &mut Dice) {
        for _ in 0..TRIES {
            let v = self.run.view.read_with(cx, |v, _| verb(d, v, Forms::Nine));
            if self.agent(cx, v).is_ok() {
                break;
            }
        }
        self.plain(cx, Act::Pass(Duration::from_millis(d.below(1200))));
    }

    /// Where `sel` is drawn.
    fn bounds(&self, cx: &mut TestAppContext, sel: String) -> Option<Bounds<Pixels>> {
        VisualTestContext::from_window(self.run.w, cx).debug_bounds(sel.leak())
    }

    fn done(self, cx: &mut TestAppContext) -> Script {
        self.run.close(cx);
        self.script
    }
}

/// A tour ([`Trace::Tour`]): the user's selections, by real input, the
/// agent's steps between them.
fn record_tour(cx: &mut TestAppContext, card: Card, key: Key) -> Script {
    let mut r = Rec::open(cx, Trace::Tour(card), key);
    let mut d = Dice(TOUR_SEED);
    let mac = cfg!(target_os = "macos");
    // P0's composer, clicked; a draft typed.
    let at = r.bounds(cx, "composer-frame 0".into()).expect("P0's composer drawn").center();
    let to = r.select(cx, Act::Click(at));
    assert_eq!((to.keys.as_str(), to.focused), ("P0 composer", P0), "the click on P0's composer: {to:?}");
    r.plain(cx, Act::Type(DRAFT));
    r.burst(cx, &mut d);
    if matches!(card, Card::AllowAll) {
        // Settings, by its key.
        let to = r.select(cx, Act::Keys(crate::views::view_keys(mac, cfg!(target_os = "linux")).0));
        assert_eq!((to.focused, to.shown.as_ref().map(|s| s.0)), (P0, Some(Kind::Settings)), "Settings opened in P0: {to:?}");
        r.burst(cx, &mut d);
        // A's tab, clicked.
        let id = r.run.view.read_with(cx, |v, _| v.model.tabs.iter().find(|t| t.session.as_deref() == Some(A)).map(|t| t.id));
        let at = r.bounds(cx, format!("tab {}", id.expect("A's tab"))).expect("A's tab drawn").center();
        let to = r.select(cx, Act::Click(at));
        assert_eq!((to.focused, to.shown.clone()), (P0, Some((Kind::Session, Some(A.into())))), "A's tab clicked: {to:?}");
        r.burst(cx, &mut d);
        // Find, by its key.
        let to = r.select(cx, Act::Keys(crate::find_view::find_key(mac)));
        assert_eq!((to.keys.as_str(), to.find), ("P0 find", true), "Find opened in P0: {to:?}");
        r.burst(cx, &mut d);
    }
    // The card in P1: its Allow all box clicked, or its secret field and
    // the secret typed; then its keys armed.
    match card {
        Card::AllowAll => {
            let at = r.bounds(cx, "card-allow-all".into()).expect("the Allow all box drawn").center();
            let to = r.select(cx, Act::Click(at));
            assert_eq!((to.keys.as_str(), to.focused), ("P1 allow_all", P1), "the click on the box: {to:?}");
        }
        Card::Secret => {
            let at = r.bounds(cx, "card-secret".into()).expect("the secret field drawn").center();
            let to = r.select(cx, Act::Click(at));
            assert_eq!((to.keys.as_str(), to.focused), ("P1 secret", P1), "the click on the secret field: {to:?}");
            r.plain(cx, Act::Type(SECRET));
        }
    }
    r.plain(cx, Act::Pass(crate::app::ARM + Duration::from_millis(60)));
    r.burst(cx, &mut d);
    if matches!(card, Card::AllowAll) {
        // Another pane, clicked: the first neither the user's nor frozen.
        let at = world(cx, r.run.w, &r.run.view);
        let ids: Vec<PaneId> = r.run.view.read_with(cx, |v, _| v.panes.iter().map(|p| p.id).collect());
        let other = ids.into_iter().filter(|p| *p != at.focused && !at.frozen.contains(p)).min_by_key(|p| p.index());
        if let Some(p) = other {
            let ix = p.index();
            let b = r.bounds(cx, format!("composer-frame {ix}")).or_else(|| r.bounds(cx, format!("pane {ix}")));
            let to = r.select(cx, Act::Click(b.expect("the pane drawn").center()));
            assert_eq!(to.focused, p, "the click on P{ix}: {to:?}");
            r.burst(cx, &mut d);
        }
    }
    r.done(cx)
}

/// Seed `seed`'s first `steps` ([`Trace::Seed`]): `trace_tests`' dice,
/// roll for roll.
fn record_seed(cx: &mut TestAppContext, seed: u64, steps: usize, key: Key) -> Script {
    let mut r = Rec::open(cx, Trace::Seed(seed, steps), key);
    let mut d = Dice(seed);
    for _ in 0..steps {
        let roll = d.below(7);
        let mut anywhere = || point(px(d.below(1600) as f32), px(d.below(900) as f32));
        match roll {
            0 => {
                r.user(cx, Act::Move(anywhere()));
            }
            1 => {
                r.user(cx, Act::Type("x"));
            }
            2 => {
                r.user(cx, Act::Click(anywhere()));
            }
            3 => {
                let (from, to) = (anywhere(), anywhere());
                r.user(cx, Act::Drag(from, to));
            }
            4 => {
                let (at, by) = (anywhere(), if d.below(2) == 0 { 3. } else { -3. });
                r.user(cx, Act::Wheel(at, by));
            }
            _ => {
                let v = r.run.view.read_with(cx, |v, _| verb(&mut d, v, Forms::Nine));
                let _ = r.agent(cx, v);
            }
        }
        r.user(cx, Act::Pass(Duration::from_millis(d.below(1200))));
    }
    r.done(cx)
}

fn record(cx: &mut TestAppContext, trace: Trace, key: Key) -> Script {
    match trace {
        Trace::Tour(card) => record_tour(cx, card, key),
        Trace::Seed(seed, steps) => record_seed(cx, seed, steps, key),
    }
}

/// One run's key: what it found, what it left, the input frames after it,
/// Tab's walk ([`walk`]), and whether an attach was still on its way at
/// the key.
#[derive(Clone, Debug)]
struct Keyed {
    pre: Took,
    out: Took,
    sent: Vec<String>,
    walk: Option<(Vec<String>, Option<usize>)>,
    pending: bool,
}

/// Where a run goes: to act `j`, the agent's acts from act `skip` on left
/// out (none: none), and `when` after it the key.
#[derive(Clone, Copy, Debug)]
struct To {
    j: usize,
    skip: Option<usize>,
    when: When,
}

/// One run of `script` ([`To`]), and its key.
fn keyed(cx: &mut TestAppContext, trace: Trace, key: Key, script: &Script, to: To) -> Keyed {
    let mut run = open(cx, trace, &format!("{key:?}"));
    for (k, act) in script.acts.iter().enumerate().take(to.j + 1) {
        if let Some(c) = script.cuts.iter().find(|c| c.at == k) {
            assert_eq!(dest(cx, run.w, &run.view), c.dest, "{to:?}: the replay at the cut before act {k} ({})", c.by);
        }
        match act {
            Act::Agent(verb) => {
                let made = to.skip.is_none_or(|s| k < s);
                if made {
                    let got = run.agent(cx, verb);
                    assert_eq!(Some(&got), script.answers.get(&k), "{to:?}: the replay's act {k}, {verb:?}");
                }
                if k < to.j {
                    run.settle(cx, made);
                }
            }
            a => run.user(cx, a),
        }
    }
    if let When::Drawn(d) = to.when {
        run.tl.elapse(cx, run.w, &run.view, d);
    }
    let pending = !run.view.read_with(cx, |v, _| asked(v)).is_empty();
    let _ = run.input(BEFORE);
    let pre = took(cx, run.w, &run.view);
    crate::app::next_press();
    VisualTestContext::from_window(run.w, cx).simulate_keystrokes(key.keys());
    frame(cx, run.w);
    frame(cx, run.w);
    let out = took(cx, run.w, &run.view);
    let sent = run.input(AFTER);
    let walk = (key == Key::Tab).then(|| {
        let at = cx.update_window(run.w, |_, window, cx| window.focused(cx)).expect("the window");
        walk(cx, run.w, &run.view, at)
    });
    run.close(cx);
    Keyed { pre, out, sent, walk, pending }
}

/// The window's tab walk as the frame last drawn has it: from no focus,
/// each stop `focus_next` reaches, named ([`holder`]), until it comes
/// round; and where `at` is in it. After the key (later history need not
/// match): it leaves the keys where it ends.
fn walk(cx: &mut TestAppContext, w: AnyWindowHandle, view: &Entity<AppView>, at: Option<FocusHandle>) -> (Vec<String>, Option<usize>) {
    cx.update_window(w, |_, window, cx| window.blur(cx)).expect("the window");
    let (mut names, mut stops): (Vec<String>, Vec<FocusHandle>) = (Vec::new(), Vec::new());
    for _ in 0..WALK_MAX {
        let next = cx
            .update_window(w, |_, window, cx| {
                window.focus_next(cx);
                window.focused(cx)
            })
            .expect("the window");
        match next {
            Some(h) if !stops.contains(&h) => {
                names.push(holder(cx, w, view).1);
                stops.push(h);
            }
            _ => break,
        }
    }
    let at = at.and_then(|a| stops.iter().position(|h| *h == a));
    (names, at)
}

/// `a` and `b` the same cycle.
fn cyclic(a: &[String], b: &[String]) -> bool {
    a.len() == b.len() && (a.is_empty() || (0..a.len()).any(|r| a.iter().cycle().skip(r).take(a.len()).eq(b.iter())))
}

/// Tab's stops differ with and without the agent's steps: the difference
/// the layout's alone, or what isn't ([`walk`]; the module's doc). `user`:
/// the user's pane at the segment's start.
fn tab_normal(with: &Keyed, alone: &Keyed, user: PaneId) -> Result<String, String> {
    let ((wa, ia), (wb, ib)) = (with.walk.as_ref().expect("Tab's walk"), alone.walk.as_ref().expect("Tab's walk"));
    let mine = |t: &Took| t.pane(user.index()).map(|p| p.fields.clone());
    if with.sent != alone.sent || mine(&with.out) != mine(&alone.out) {
        return Err("Tab sent or typed something else".into());
    }
    let live = |n: &str| !matches!(n, "elsewhere" | "unknown" | "none" | "root");
    let (Some(ia), Some(ib)) = (*ia, *ib) else { return Err(format!("Tab's stop isn't in its walk: {ia:?} in {wa:?}, {ib:?} in {wb:?}")) };
    if !live(wa[ia].as_str()) || !live(wb[ib].as_str()) {
        return Err(format!("Tab's stop isn't a live stop: {} and {}", wa[ia], wb[ib]));
    }
    let common: Vec<&String> = wa.iter().filter(|n| wb.contains(n)).collect();
    let keep = |w: &[String]| w.iter().filter(|n| common.contains(n)).cloned().collect::<Vec<_>>();
    if !cyclic(&keep(wa.as_slice()), &keep(wb.as_slice())) {
        return Err(format!("the stops both walks have, in another order: {wa:?} and {wb:?}"));
    }
    let of = |w: &[String]| w.iter().filter(|n| n.starts_with(&format!("P{} ", user.index()))).cloned().collect::<Vec<_>>();
    if of(wa.as_slice()) != of(wb.as_slice()) {
        return Err(format!("the user's pane's stops differ: {wa:?} and {wb:?}"));
    }
    // A stop one walk has and the other doesn't: in a pane the agent's
    // steps made, took away or changed, or on a side they toggled.
    let changed = |n: &str| {
        let side =
            (with.out.sides.0 != alone.out.sides.0 && n.starts_with("rail")) || (with.out.sides.1 != alone.out.sides.1 && n == "right");
        let pane = n.strip_prefix('P').and_then(|r| r.split_once(' ')).and_then(|(i, _)| i.parse::<usize>().ok()).is_some_and(|i| {
            let (x, y) = (with.out.pane(i), alone.out.pane(i));
            x.zip(y).is_none_or(|(x, y)| (&x.strip, &x.shown) != (&y.strip, &y.shown))
        });
        side || pane
    };
    if let Some(n) = wa.iter().chain(wb.iter()).find(|n| !common.contains(n) && !changed(n.as_str())) {
        return Err(format!("{n:?}, in one walk alone, where the agent's steps changed nothing: {wa:?} and {wb:?}"));
    }
    let next = |w: &[String], i: usize| (0..w.len()).map(|k| &w[(i + k) % w.len()]).find(|n| common.contains(n)).cloned();
    match (next(wa.as_slice(), ia), next(wb.as_slice(), ib)) {
        (Some(x), Some(y)) if x == y => Ok(format!("Tab to {} and {}, the walk's next stop both have {x}", wa[ia], wb[ib])),
        (x, y) => Err(format!("Tab's next stop both walks have: {x:?} and {y:?}, from {} in {wa:?} and {} in {wb:?}", wa[ia], wb[ib])),
    }
}

/// `key`, after each agent step of each of `trace`'s segments at each
/// delay, reaches what it reaches without the segment's agent steps. Every
/// run is made; what differs is listed, each by its segment, its step and
/// its delay. A run without the agent's steps that another already made
/// (the same acts, none of its attaches on its way) is that one.
fn segments(cx: &mut TestAppContext, trace: Trace, key: Key) {
    let script = record(cx, trace, key);
    let cuts: Vec<String> = script.cuts.iter().map(|c| format!("act {}: {:?} ({})", c.at, c.dest, c.by)).collect();
    let (mut out, mut normal, mut history) = (Vec::new(), Vec::new(), Vec::new());
    let (mut steps, mut admitted, mut runs, mut compared) = (0, 0, 0, 0);
    let mut alone: Vec<(Vec<usize>, usize, Keyed)> = Vec::new();
    for seg in script.segments() {
        if !key.applies(&seg.cut.dest) {
            continue;
        }
        // The segment's first admitted step: the pointer's acts after it
        // fall where its layout put things (`pointer`, below).
        let first = seg.agents.iter().copied().find(|k| script.answers.get(k).is_some_and(Result::is_ok));
        for &j in &seg.agents {
            steps += 1;
            let pointer = first.filter(|&i| i < j).and_then(|i| {
                (i + 1..j).find(|&k| matches!(script.acts[k], Act::Move(_) | Act::Click(_) | Act::Drag(..) | Act::Wheel(..)))
            });
            admitted += usize::from(script.answers.get(&j).is_some_and(Result::is_ok));
            let made: Vec<usize> = (0..=j).filter(|&k| k < seg.cut.at || !matches!(script.acts[k], Act::Agent(_))).collect();
            for (ti, &when) in WHEN.iter().enumerate() {
                let what =
                    format!("{key:?} {when:?} after act {j}, {:?} (the segment from act {}, {})", script.acts[j], seg.cut.at, seg.cut.by);
                let with = keyed(cx, trace, key, &script, To { j, skip: None, when });
                runs += 1;
                let without = match alone.iter().find(|(m, t, k)| *m == made && *t == ti && !k.pending) {
                    Some((_, _, k)) => k.clone(),
                    None => {
                        runs += 1;
                        let k = keyed(cx, trace, key, &script, To { j, skip: Some(seg.cut.at), when });
                        alone.push((made.clone(), ti, k.clone()));
                        k
                    }
                };
                if !with.pre.same(&without.pre) {
                    match pointer {
                        // The user's own pointer, on the layout the agent's
                        // step left (a press there refused until re-aimed,
                        // I7, or another target): history, which need not
                        // match; the key has no common start to compare.
                        Some(k) => history.push(format!("{what}: from act {k}, {:?}", script.acts[k])),
                        None => out.push(format!("{what}, before the key:\n  with:    {:?}\n  without: {:?}", with.pre, without.pre)),
                    }
                    continue;
                }
                compared += 1;
                if with.out.same(&without.out) && with.sent == without.sent {
                    continue;
                } else if key == Key::Tab {
                    match tab_normal(&with, &without, seg.cut.dest.focused) {
                        Ok(n) => normal.push(format!("{what}: {n}")),
                        Err(e) => out.push(format!(
                            "{what}: {e}\n  with:    {:?} {:?}\n  without: {:?} {:?}",
                            with.out, with.sent, without.out, without.sent
                        )),
                    }
                } else {
                    out.push(format!(
                        "{what}:\n  with:    {:?} {:?}\n  without: {:?} {:?}",
                        with.out, with.sent, without.out, without.sent
                    ));
                }
            }
        }
    }
    eprintln!(
        "{trace:?}, {key:?}: {} segments, cut at:\n  {}\n{steps} agent steps keyed ({admitted} admitted), {runs} runs, {compared} keys \
         compared; Tab's walk normalized {}:\n  {}\nthe pointer's history went its own way before the key {}:\n  {}",
        script.cuts.len(),
        cuts.join("\n  "),
        normal.len(),
        normal.join("\n  "),
        history.len(),
        history.join("\n  ")
    );
    assert!(
        steps > 0 && admitted > 0 && compared > 0,
        "{trace:?}, {key:?}: keyed {steps} agent steps, {admitted} admitted, {compared} compared"
    );
    assert!(out.is_empty(), "{trace:?}: {key:?} went elsewhere with the agent's steps than without:\n{}", out.join("\n"));
}

// ---- the Allow all tour ----

#[gpui_kit::test]
fn the_allow_all_tours_esc_after_each_agent_step_reaches_what_it_would_have(cx: &mut TestAppContext) {
    segments(cx, Trace::Tour(Card::AllowAll), Key::Esc);
}

#[gpui_kit::test]
fn the_allow_all_tours_esc_esc_after_each_agent_step_reaches_what_it_would_have(cx: &mut TestAppContext) {
    segments(cx, Trace::Tour(Card::AllowAll), Key::EscEsc);
}

#[gpui_kit::test]
fn the_allow_all_tours_ctrl_enter_after_each_agent_step_reaches_what_it_would_have(cx: &mut TestAppContext) {
    segments(cx, Trace::Tour(Card::AllowAll), Key::CtrlEnter);
}

#[gpui_kit::test]
fn the_allow_all_tours_tab_after_each_agent_step_reaches_what_it_would_have(cx: &mut TestAppContext) {
    segments(cx, Trace::Tour(Card::AllowAll), Key::Tab);
}

#[gpui_kit::test]
fn the_allow_all_tours_enter_after_each_agent_step_reaches_what_it_would_have(cx: &mut TestAppContext) {
    segments(cx, Trace::Tour(Card::AllowAll), Key::Enter);
}

#[gpui_kit::test]
fn the_allow_all_tours_space_on_the_box_after_each_agent_step_reaches_what_it_would_have(cx: &mut TestAppContext) {
    segments(cx, Trace::Tour(Card::AllowAll), Key::Space);
}

// ---- the secret tour ----

#[gpui_kit::test]
fn the_secret_tours_esc_after_each_agent_step_reaches_what_it_would_have(cx: &mut TestAppContext) {
    segments(cx, Trace::Tour(Card::Secret), Key::Esc);
}

#[gpui_kit::test]
fn the_secret_tours_esc_esc_after_each_agent_step_reaches_what_it_would_have(cx: &mut TestAppContext) {
    segments(cx, Trace::Tour(Card::Secret), Key::EscEsc);
}

#[gpui_kit::test]
fn the_secret_tours_ctrl_enter_after_each_agent_step_reaches_what_it_would_have(cx: &mut TestAppContext) {
    segments(cx, Trace::Tour(Card::Secret), Key::CtrlEnter);
}

#[gpui_kit::test]
fn the_secret_tours_tab_after_each_agent_step_reaches_what_it_would_have(cx: &mut TestAppContext) {
    segments(cx, Trace::Tour(Card::Secret), Key::Tab);
}

#[gpui_kit::test]
fn the_secret_tours_enter_after_each_agent_step_reaches_what_it_would_have(cx: &mut TestAppContext) {
    segments(cx, Trace::Tour(Card::Secret), Key::Enter);
}

// ---- seed 1's trace, cut where its own events select ----

#[gpui_kit::test]
fn seed_1s_esc_after_each_agent_step_reaches_what_it_would_have(cx: &mut TestAppContext) {
    segments(cx, Trace::Seed(TOUR_SEED, SEED_STEPS), Key::Esc);
}

#[gpui_kit::test]
fn seed_1s_esc_esc_after_each_agent_step_reaches_what_it_would_have(cx: &mut TestAppContext) {
    segments(cx, Trace::Seed(TOUR_SEED, SEED_STEPS), Key::EscEsc);
}

#[gpui_kit::test]
fn seed_1s_ctrl_enter_after_each_agent_step_reaches_what_it_would_have(cx: &mut TestAppContext) {
    segments(cx, Trace::Seed(TOUR_SEED, SEED_STEPS), Key::CtrlEnter);
}

#[gpui_kit::test]
fn seed_1s_tab_after_each_agent_step_reaches_what_it_would_have(cx: &mut TestAppContext) {
    segments(cx, Trace::Seed(TOUR_SEED, SEED_STEPS), Key::Tab);
}

#[gpui_kit::test]
fn seed_1s_enter_after_each_agent_step_reaches_what_it_would_have(cx: &mut TestAppContext) {
    segments(cx, Trace::Seed(TOUR_SEED, SEED_STEPS), Key::Enter);
}
