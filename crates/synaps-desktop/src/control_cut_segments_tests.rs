//! app-control family 2, 3d: segments cut from each human destination
//! selection a trace makes (DESIGN v4.1 §6, "Segments"; Shady #238 R1:
//! the segments started "at one composer" and tested "three isolated step
//! kinds", "not replayed segments cut from each human destination
//! selection"; Shady #277 R1, B1 to B3). The trace is cut at each
//! selection of the user's: a focus change (a field, a row of a
//! transcript, another pane), a tab click, a view or Find the user opens,
//! the keys put on a card. Each segment runs again from its own start
//! state, with and without its agent steps; a fresh key, 0 ms, 1 ms,
//! 801 ms and 10 s after each of its agent steps, reaches the same handler
//! and target in both runs. Later history need not match: a run ends at
//! its key.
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
//!   pane neither theirs nor frozen (always: no such pane fails the
//!   tour). The secret tour first clicks a row of P0's (the agent's
//!   Settings in P2 then, P0's size kept: G1's rows rule lets it
//!   through), then P0's composer, then B's secret field, and types the
//!   secret. Between two selections, the agent's steps: verbs of all nine
//!   forms drawn at random ([`super::trace_tests::verb`]), one after the
//!   other until one is admitted (at most [`TRIES`]); P2, an empty pane
//!   below P0, gives them a pane neither the user's nor frozen.
//! - **The rows tour** ([`record_rows`]): the user's keys in a
//!   transcript's rows, nothing waiting anywhere. The user clicks a row
//!   of P0's, P1's composer, a row of P1's, another row of P1's: each
//!   row's click is on its text, and its text view has the keys (that
//!   row's own handle, in the rows of the focused pane as G1 reads them:
//!   asserted). The agent's steps there are fixed and asserted: what G1's
//!   rows rule lets through (another pane's scroll, split or new chat, the
//!   user's pane's size kept) and what it refuses (a split of the user's
//!   pane, a close that would grow it).
//! - **A seeded trace** ([`record_seed`]): #238's dice, roll for roll
//!   (`trace_tests`' events and verbs from the same seed), cut wherever
//!   its own clicks, drags and keys happen to move the destination.
//!
//! **I4** ([`Held`], [`Hold`]): through each of the recording's agent
//! steps the user's turn is held, within the run: the family's oracle's
//! `D` (`oracle_tests`: the focused element by its own handle, the
//! focused pane, its current tab and its tab list by id, its Find bar,
//! its list's scroll anchor; the read book, the fold), what has the keys,
//! named, and the user's fields there ([`Here`]). It is read before the
//! call, after it, after its frame, after each of its attaches' landings
//! one by one, and after the frame after them; whatever moved is said by
//! its act and where, and the test fails. The user's own attaches still
//! on their way (an earlier click's) land before each agent step's place,
//! in every run alike: a landing in a step's hold is the step's.
//!
//! **The cut.** After each of the user's acts, the destination is read
//! ([`Dest`]: what has the keys, named by pane and field, a row by its
//! transcript item; the focused pane; the tab it shows; its Find bar; the
//! palette). Where it moved, a segment starts.
//!
//! **The runs.** For each agent step `j` of a segment and each delay:
//! with, every act to `j`; without, every act before the segment's start,
//! then the segment's own acts to `j` but the agent's. Each attach asked
//! for is answered at each agent step's place, in both runs alike, and
//! never at `j` itself (the key comes with `j`'s attach on its way). Then
//! the delay ([`When`]: now, before the next frame; or 1 ms, 801 ms,
//! 10 s, a frame every 16 ms), and the key. Compared: what the key found
//! ([`Took`]: what has the keys, by name and field, the user's fields,
//! the user's pane's tabs by kind and chat and by id, and its scroll
//! anchor), what it reached, and every input frame on every connection
//! after it (the attachments' own frames and the upkeep aside). G5's
//! lease reads the wall clock, so the agent's calls come with the pointer
//! elsewhere (as `segments_tests`' do): a replay never rests on how fast
//! the machine played it.
//!
//! **Coverage** ([`Tally`]), said for each segment and asserted: each of a
//! tour's selections has an agent step admitted after it, and each
//! segment with agent steps has its key compared whole at each of the
//! four delays. Space, the Allow all box's key, is pressed only there;
//! elsewhere it is said not pressed, and why.
//!
//! What the key finds must be the same in both runs, with one exception
//! ([`scrolled`]): the user's pane's scroll anchor alone, where it is
//! shown that one of the user's pointer acts that can scroll (a wheel,
//! whose glide is drawn on the time after it; a drag; a click) parted the
//! two runs, after one of the segment's admitted steps, with the user's
//! pane drawn elsewhere in the two as it came (the layout that step left,
//! under the same pointer): the anchors the same before that act, and
//! after every act of the user's before it, and not after it. The key is
//! still compared, all but that anchor, and each such case is said.
//! Nothing else is excused, whatever pointer acts came before the key: a
//! field, a holder, a tab (Shady #277 B3).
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
//! the find bar's, a secret field's, a row's, wherever the keys are) in
//! every segment; Space where the keys are on the Allow all box.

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
use super::policy::{FOCUSED_PANE, Holder, Refusal};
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
    /// The rows tour ([`record_rows`]).
    Rows,
    /// Seed `.0`'s first `.1` steps ([`record_seed`]).
    Seed(u64, usize),
}

impl Trace {
    fn tag(self) -> &'static str {
        match self {
            Trace::Tour(Card::AllowAll) => "allow",
            Trace::Tour(Card::Secret) => "secret",
            Trace::Rows => "rows",
            Trace::Seed(..) => "seed",
        }
    }
}

/// The tours' dice: `trace_tests`' seed 1.
const TOUR_SEED: u64 = 0x9e37_79b9_7f4a_7c15;
/// The agent's calls between two selections of a tour: until one is
/// admitted, at most this many.
const TRIES: usize = 12;
/// The seeded trace: seed 1's first steps.
const SEED_STEPS: usize = 30;
/// The draft the tour's user types in P0's composer.
const DRAFT: &str = "a draft";
/// Before a click, the pointer rests over its place this long: a region
/// an agent's step changed is re-aimed, and the press acts (I7).
const AIM: Duration = Duration::from_millis(700);
/// Before a row is picked to click, time for what moves to come to rest
/// (a flight, a scroll's spring): the row is where it will be clicked.
const REST: Duration = Duration::from_millis(1500);
/// The other connections read before the key (what came before it, left)
/// and after it: until none came for this long.
const BEFORE: Duration = Duration::from_millis(30);
const AFTER: Duration = Duration::from_millis(150);
/// A walk's stops, at most.
const WALK_MAX: usize = 64;

/// A tab's kind and session.
type Shown = (Kind, Option<String>);

/// The user's pane's scroll anchor (I4; `oracle_tests`' `Anchor`):
/// following the tail, or its top item.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Anchor {
    Tail,
    Top(usize),
}

/// The focused pane's anchor.
fn anchor(v: &AppView) -> Anchor {
    let l = &v.panes.cur.list;
    if l.is_following_tail() { Anchor::Tail } else { Anchor::Top(l.logical_scroll_top().item_ix) }
}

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
/// strip and the tab it shows, its tabs by id and its current one's (a
/// fresh window numbers a pane's tabs alike, and no agent's step touches
/// the user's pane: G1), its scroll anchor. For Tab's walk: every pane,
/// and the sides (the rail closed, the right panel closed).
#[derive(Clone, Debug)]
struct Took {
    here: Here,
    keys: String,
    strip: Vec<Shown>,
    shown: Option<Shown>,
    ids: (Option<u64>, Vec<u64>),
    anchor: Anchor,
    panes: Vec<PaneAt>,
    sides: (bool, bool),
}

impl Took {
    /// Where the handler and target differ (the other panes and the
    /// sides aside, which an agent's step may change): none, the same.
    fn parted(&self, o: &Took) -> Vec<&'static str> {
        let mut v = Vec::new();
        if self.here != o.here {
            v.push("the keys and the user's fields");
        }
        if self.keys != o.keys {
            v.push("the holder");
        }
        if (&self.strip, &self.shown) != (&o.strip, &o.shown) {
            v.push("the strip");
        }
        if self.ids != o.ids {
            v.push("the tab ids");
        }
        if self.anchor != o.anchor {
            v.push("anchor");
        }
        v
    }

    fn same(&self, o: &Took) -> bool {
        self.parted(o).is_empty()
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
/// its owner, as G1 reads it: a row of a pane's by its transcript item
/// (`P0 row 12`), whose text view has them; else `P2 rows`, `P2 other`,
/// `rail`, `right`, `elsewhere`, `unknown`.
fn holder(cx: &mut TestAppContext, w: AnyWindowHandle, view: &Entity<AppView>) -> (Here, String) {
    let h = here(cx, w, view);
    if h.keys != "elsewhere" {
        let k = h.keys.clone();
        return (h, k);
    }
    let at = world(cx, w, view);
    let k = match at.keys {
        Holder::Pane(p) if at.in_rows => match row_of(cx, w, view, p) {
            Some(id) => format!("P{} row {id}", p.index()),
            None => format!("P{} rows", p.index()),
        },
        Holder::Pane(p) => format!("P{} other", p.index()),
        Holder::None if at.focus_in[0] => "rail".to_string(),
        Holder::None if at.focus_in[1] => "right".to_string(),
        Holder::None => "elsewhere".to_string(),
        Holder::Unknown => "unknown".to_string(),
    };
    (h, k)
}

/// The row of pane `p`'s whose text view has the keys: its transcript
/// item's id.
fn row_of(cx: &mut TestAppContext, w: AnyWindowHandle, view: &Entity<AppView>, p: PaneId) -> Option<u64> {
    cx.update_window(w, |_, window, cx| {
        let f = window.focused(cx)?;
        let v = view.read(cx);
        let pane = v.panes.get(p)?;
        let texts = pane.texts.borrow();
        pane.disp.iter().map(|d| d.id).find(|&id| texts.view_of(id).is_some_and(|t| *t.read(cx).focus_handle() == f))
    })
    .expect("the window")
}

/// A text row of pane `p`'s drawn clear in its list, as
/// `control_side_focus_tests`' `click_a_row` finds one (the middle of its
/// text's drawn part, clear of the list's top and foot and of what the
/// list draws over its rows: the blocks-above pill, the find bar): the
/// latest that isn't row `not`. Its item's id, and where.
fn row_at(cx: &mut TestAppContext, w: AnyWindowHandle, view: &Entity<AppView>, p: PaneId, not: Option<u64>) -> (u64, Point<Pixels>) {
    /// How far from the list's top and foot the click stays.
    const CLEAR: f32 = 48.;
    let mut vcx = VisualTestContext::from_window(w, cx);
    let list = vcx.debug_bounds(format!("pane-list {}", p.index()).leak()).expect("the pane's list, drawn");
    let over: Vec<Bounds<Pixels>> = [format!("blocks-above {}", p.index()), format!("find-bar {}", p.index())]
        .into_iter()
        .filter_map(|s| vcx.debug_bounds(s.leak()))
        .collect();
    view.read_with(cx, |v, cx| {
        let pane = v.panes.get(p).expect("the pane");
        let texts = pane.texts.borrow();
        pane.disp.iter().enumerate().rev().filter(|(_, d)| Some(d.id) != not).find_map(|(ix, d)| {
            let row = pane.list.bounds_for_item(ix)?;
            let text = texts.view_of(d.id)?.read(cx).bounds();
            let top = text.top().max(row.top()).max(list.top() + px(CLEAR));
            let bottom = text.bottom().min(row.bottom()).min(list.bottom() - px(CLEAR));
            let at = point(text.center().x, (top + bottom) / 2.);
            (bottom - top > px(8.) && list.contains(&at) && !over.iter().any(|b| b.contains(&at))).then_some((d.id, at))
        })
    })
    .unwrap_or_else(|| panic!("a text row of P{}'s drawn clear in its list, not row {not:?}", p.index()))
}

/// The user's click on row `id` of pane `p`'s: that row's text view has
/// the keys (its own handle), P's rows hold them as G1 reads them, and P
/// is the focused pane (B1).
fn assert_row(cx: &mut TestAppContext, w: AnyWindowHandle, view: &Entity<AppView>, p: PaneId, id: u64) {
    let (own, now) = cx
        .update_window(w, |_, window, cx| {
            let v = view.read(cx);
            let own = v.panes.get(p).and_then(|q| q.texts.borrow().view_of(id)).map(|t| t.read(cx).focus_handle().clone());
            (own, window.focused(cx))
        })
        .expect("the window");
    assert!(own.is_some() && now == own, "row {id} of P{}'s: its text view has the keys ({now:?}; its own: {own:?})", p.index());
    let at = world(cx, w, view);
    assert_eq!(
        (at.keys, at.in_rows, at.focused),
        (Holder::Pane(p), true, p),
        "row {id}: P{}'s rows hold the keys, P{} focused",
        p.index(),
        p.index()
    );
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
            ids: (v.model.tabs.current().map(|t| t.id), v.model.tabs.iter().map(|t| t.id).collect()),
            anchor: anchor(v),
            panes,
            sides: (v.panels.rail_collapsed, v.panels.right_collapsed),
        }
    })
}

fn dest(cx: &mut TestAppContext, w: AnyWindowHandle, view: &Entity<AppView>) -> Dest {
    took(cx, w, view).dest()
}

/// The user's turn as I4 holds it through an agent's step, within one run
/// (DESIGN §6: "after every agent step and agent-origin landing"): the
/// family's oracle's `D` (the focused element by its own handle, the
/// focused pane, its current tab and tab list by id, its Find bar, its
/// list's scroll anchor; the read book, the fold), what has the keys,
/// named ([`holder`]), and the user's fields there ([`Here`]: the
/// composer's, the find bar's and the secret field's text, the marked
/// text and the selection, the card).
#[derive(Debug, PartialEq)]
struct Held {
    d: super::oracle_tests::D,
    keys: String,
    here: Here,
}

fn held(cx: &mut TestAppContext, w: AnyWindowHandle, view: &Entity<AppView>) -> Held {
    let (here, keys) = holder(cx, w, view);
    Held { d: super::oracle_tests::d(cx, w, view), keys, here }
}

/// An agent's step held (I4): the user's turn as it was at the call, what
/// moved it and where (each said once), its attaches' landings checked.
struct Hold {
    was: Held,
    what: String,
    broke: Vec<String>,
    landings: usize,
}

impl Hold {
    fn new(cx: &mut TestAppContext, run: &Run, what: String) -> Self {
        Hold { was: held(cx, run.w, &run.view), what, broke: Vec::new(), landings: 0 }
    }

    /// The user's turn as it was, `at` this point of the step.
    fn check(&mut self, cx: &mut TestAppContext, w: AnyWindowHandle, view: &Entity<AppView>, at: &str) {
        let now = held(cx, w, view);
        if now != self.was {
            self.broke.push(format!("{}, {at}:\n    was: {:?}\n    now: {now:?}", self.what, self.was));
            self.was = now;
        }
    }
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
/// listed), the rows tour's (`trace_tests`': A in P0, B in P1, C and D
/// listed; nothing waiting), or the seeded trace's (the same; P0's
/// composer has the keys). The window active, the lane watching, the
/// pointer seen outside the window.
fn open(cx: &mut TestAppContext, trace: Trace, key: &str) -> Run {
    let name = format!("3d-{}-{key}-{}", trace.tag(), RUNS.fetch_add(1, Ordering::Relaxed));
    let mut tl = Timeline::new();
    let ((w, view, client, a, b, events), attaches) = match trace {
        Trace::Tour(card) => {
            let h = a_and_b_with(cx, &name, card.attached(), (1600., 900.));
            poll(cx, &h.0.1, &[(A, 4, 0), (crate::split_motion_tests::B, 1, 0), (C, 2, 0), (D, 3, 0)]);
            h
        }
        Trace::Rows | Trace::Seed(..) => a_and_b_and_more(cx, &name),
    };
    tl.start(cx, &view);
    cx.update_window(w, |_, window, _| window.activate_window()).expect("the window");
    match trace {
        Trace::Tour(_) => {
            let p2 = agent(cx, w, &view, &Verb::PaneSplit { pane: P0, side: Some(crate::split::Side::Down) });
            assert_eq!(p2.map(|r| r.pane), Ok(Some(PaneId::nth(2))), "{name}: P2, the agent's, below P0");
        }
        Trace::Rows => {}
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

    /// At an agent step's place, before it, in every run alike: the user's
    /// own attaches still on their way (an earlier act's), answered and
    /// landed ([`Run::land`]), and a frame if any did. A landing in an
    /// agent step's [`Hold`] is the step's.
    fn ready(&mut self, cx: &mut TestAppContext) {
        if !self.view.read_with(cx, |v, _| asked(v)).is_empty() {
            self.land(cx, None);
            frame(cx, self.w);
        }
    }

    /// At an agent step's place, after it (`made`) or with it left out:
    /// its frame; each attach asked for answered and landed ([`Run::land`]),
    /// and a frame after them. `hold`: the user's turn checked after each
    /// (the recording's).
    fn settle(&mut self, cx: &mut TestAppContext, made: bool, mut hold: Option<&mut Hold>) {
        let waiting = !self.view.read_with(cx, |v, _| asked(v)).is_empty();
        if made {
            frame(cx, self.w);
            if let Some(h) = hold.as_deref_mut() {
                h.check(cx, self.w, &self.view, "after its frame");
            }
        }
        if waiting {
            self.land(cx, hold.as_deref_mut());
            frame(cx, self.w);
            if let Some(h) = hold {
                h.check(cx, self.w, &self.view, "after its landings and the frame after them");
            }
        }
    }

    /// Every attach at the daemon now, each answered as the chat its frame
    /// asked for and waited on to its own end (`trace_tests`' `land_all`):
    /// a create as the run's next new chat, by its order (the runs with
    /// and without the agent's steps number their attaches apart). `hold`:
    /// the user's turn checked after each landing, one by one.
    fn land(&mut self, cx: &mut TestAppContext, mut hold: Option<&mut Hold>) {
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
            if let Some(h) = hold.as_deref_mut() {
                h.landings += 1;
                let whose = if a.agent.is_some() { "the agent's" } else { "the user's" };
                h.check(cx, self.w, &self.view, &format!("after the landing of {given}, {whose} attach (seq {})", a.seq));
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
/// destination there, the act that moved it there, and the selection's
/// name, a tour's (each must have an agent step admitted after it; none:
/// the trace's start, or where a seeded trace's acts happened to move the
/// destination).
#[derive(Clone, Debug)]
struct Cut {
    at: usize,
    dest: Dest,
    by: String,
    tag: Option<&'static str>,
}

/// A trace, recorded: its acts, its cuts, each agent call's answer; what
/// moved the user's turn through an agent's step (I4, [`Hold`]), the
/// steps held, and their attaches' landings checked.
struct Script {
    acts: Vec<Act>,
    cuts: Vec<Cut>,
    answers: HashMap<usize, Result<(), Refusal>>,
    broke: Vec<String>,
    held: usize,
    landings: usize,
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
        let start = Cut { at: 0, dest: last.clone(), by: "the trace's start".into(), tag: None };
        let script = Script { acts: Vec::new(), cuts: vec![start], answers: HashMap::new(), broke: Vec::new(), held: 0, landings: 0 };
        Rec { run, script, last }
    }

    /// The user's act; a cut after it if it moved the destination.
    fn user(&mut self, cx: &mut TestAppContext, a: Act) -> bool {
        self.run.user(cx, &a);
        let by = format!("act {}, {a:?}", self.script.acts.len());
        self.script.acts.push(a);
        let now = dest(cx, self.run.w, &self.run.view);
        let moved = now != self.last;
        if moved {
            self.script.cuts.push(Cut { at: self.script.acts.len(), dest: now.clone(), by, tag: None });
            self.last = now;
        }
        moved
    }

    /// A user's act that selects nothing.
    fn plain(&mut self, cx: &mut TestAppContext, a: Act) {
        let what = format!("{a:?}");
        assert!(!self.user(cx, a), "{what} moved the user's destination: {:?}", self.last);
    }

    /// The user's selection `tag` by `a` (a click's place rested over
    /// first: [`AIM`]); where it took the keys.
    fn select(&mut self, cx: &mut TestAppContext, a: Act, tag: &'static str) -> Dest {
        if let Act::Click(at) = a {
            self.plain(cx, Act::Move(at));
            self.plain(cx, Act::Pass(AIM));
        }
        let what = format!("{a:?}");
        assert!(self.user(cx, a), "the user's selection, {tag} by {what}, moved nothing: {:?}", self.last);
        self.script.cuts.last_mut().expect("its cut").tag = Some(tag);
        self.last.clone()
    }

    /// The user's click on a text row of pane `p`'s, once nothing moves
    /// ([`REST`]): the latest drawn clear but the one with the keys
    /// ([`row_at`]). Its text view has them ([`assert_row`]).
    fn row(&mut self, cx: &mut TestAppContext, p: PaneId, tag: &'static str) {
        self.plain(cx, Act::Pass(REST));
        let not = self.last.keys.strip_prefix(&format!("P{} row ", p.index())).and_then(|id| id.parse::<u64>().ok());
        let (id, at) = row_at(cx, self.run.w, &self.run.view, p, not);
        let to = self.select(cx, Act::Click(at), tag);
        assert_eq!((to.keys.clone(), to.focused), (format!("P{} row {id}", p.index()), p), "{tag}: the click on row {id}: {to:?}");
        assert_row(cx, self.run.w, &self.run.view, p, id);
    }

    /// The agent's call: its answer, the user's turn held through it, its
    /// frame and its landings ([`Hold`], I4). The user's own attaches on
    /// their way land first ([`Run::ready`]).
    fn agent(&mut self, cx: &mut TestAppContext, verb: Verb) -> Result<(), Refusal> {
        let k = self.script.acts.len();
        self.run.ready(cx);
        let mut hold = Hold::new(cx, &self.run, format!("act {k}, {verb:?}"));
        let got = self.run.agent(cx, &verb);
        hold.what = format!("act {k}, {verb:?}, {}", if got.is_ok() { "admitted" } else { "refused" });
        hold.check(cx, self.run.w, &self.run.view, "after the call");
        self.script.answers.insert(k, got);
        self.script.acts.push(Act::Agent(verb));
        self.run.settle(cx, true, Some(&mut hold));
        self.script.held += 1;
        self.script.landings += hold.landings;
        self.script.broke.append(&mut hold.broke);
        // Where a broken hold left the keys (none: where they were): the
        // next act's start.
        self.last = dest(cx, self.run.w, &self.run.view);
        got
    }

    /// The agent's `verb`, admitted: G1's rows rule lets it through.
    fn admitted(&mut self, cx: &mut TestAppContext, verb: Verb) {
        let what = format!("{verb:?}");
        let got = self.agent(cx, verb);
        assert!(got.is_ok(), "{what}: admitted ({got:?})");
    }

    /// The agent's `verb`, refused `why`.
    fn refused(&mut self, cx: &mut TestAppContext, verb: Verb, why: Refusal) {
        let what = format!("{verb:?}");
        let got = self.agent(cx, verb);
        assert_eq!(got, Err(why), "{what}: refused");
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
    if matches!(card, Card::Secret) {
        // A row of P0's, B's secret prompt waiting in P1 (G2 freezing it):
        // the agent's Settings in P2, P0's size kept.
        r.row(cx, P0, "a row of P0's");
        r.admitted(cx, Verb::ViewOpen { kind: Kind::Settings, pane: PaneId::nth(2) });
    }
    // P0's composer, clicked; a draft typed.
    let at = r.bounds(cx, "composer-frame 0".into()).expect("P0's composer drawn").center();
    let to = r.select(cx, Act::Click(at), "P0's composer");
    assert_eq!((to.keys.as_str(), to.focused), ("P0 composer", P0), "the click on P0's composer: {to:?}");
    r.plain(cx, Act::Type(DRAFT));
    r.burst(cx, &mut d);
    if matches!(card, Card::AllowAll) {
        // Settings, by its key.
        let to = r.select(cx, Act::Keys(crate::views::view_keys(mac, cfg!(target_os = "linux")).0), "Settings");
        assert_eq!((to.focused, to.shown.as_ref().map(|s| s.0)), (P0, Some(Kind::Settings)), "Settings opened in P0: {to:?}");
        r.burst(cx, &mut d);
        // A's tab, clicked.
        let id = r.run.view.read_with(cx, |v, _| v.model.tabs.iter().find(|t| t.session.as_deref() == Some(A)).map(|t| t.id));
        let at = r.bounds(cx, format!("tab {}", id.expect("A's tab"))).expect("A's tab drawn").center();
        let to = r.select(cx, Act::Click(at), "A's tab");
        assert_eq!((to.focused, to.shown.clone()), (P0, Some((Kind::Session, Some(A.into())))), "A's tab clicked: {to:?}");
        r.burst(cx, &mut d);
        // Find, by its key.
        let to = r.select(cx, Act::Keys(crate::find_view::find_key(mac)), "Find");
        assert_eq!((to.keys.as_str(), to.find), ("P0 find", true), "Find opened in P0: {to:?}");
        r.burst(cx, &mut d);
    }
    // The card in P1: its Allow all box clicked, or its secret field and
    // the secret typed; then its keys armed.
    match card {
        Card::AllowAll => {
            let at = r.bounds(cx, "card-allow-all".into()).expect("the Allow all box drawn").center();
            let to = r.select(cx, Act::Click(at), "the Allow all box");
            assert_eq!((to.keys.as_str(), to.focused), ("P1 allow_all", P1), "the click on the box: {to:?}");
        }
        Card::Secret => {
            let at = r.bounds(cx, "card-secret".into()).expect("the secret field drawn").center();
            let to = r.select(cx, Act::Click(at), "the secret field");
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
        let other = ids
            .into_iter()
            .filter(|p| *p != at.focused && !at.frozen.contains(p))
            .min_by_key(|p| p.index())
            .unwrap_or_else(|| panic!("a pane neither the user's nor frozen: {at:?}"));
        let ix = other.index();
        let b = r.bounds(cx, format!("composer-frame {ix}")).or_else(|| r.bounds(cx, format!("pane {ix}")));
        let to = r.select(cx, Act::Click(b.expect("the pane drawn").center()), "another pane");
        assert_eq!(to.focused, other, "the click on P{ix}: {to:?}");
        r.burst(cx, &mut d);
    }
    r.done(cx)
}

/// The rows tour ([`Trace::Rows`]): the user's keys in a transcript's
/// rows, by their clicks on rows' text (A's in P0, B's in P1, nothing
/// waiting), and in P1's composer between; at each, the agent's steps,
/// fixed: what G1's rows rule lets through, the user's pane's size kept,
/// and what it refuses.
fn record_rows(cx: &mut TestAppContext, key: Key) -> Script {
    use crate::split::Side::{Down, Right};
    let mut r = Rec::open(cx, Trace::Rows, key);
    // A row of P0's: P1 scrolled to its top, yes; a split of P0, no.
    r.row(cx, P0, "a row of P0's");
    r.admitted(cx, Verb::ScrollTo { pane: P1, to: super::To::Top });
    r.refused(cx, Verb::PaneSplit { pane: P0, side: Some(Right) }, FOCUSED_PANE);
    // Another pane, P1, its composer clicked: P0 scrolled to its top.
    r.plain(cx, Act::Pass(REST));
    let at = r.bounds(cx, "composer-frame 1".into()).expect("P1's composer drawn").center();
    let to = r.select(cx, Act::Click(at), "another pane");
    assert_eq!((to.keys.as_str(), to.focused), ("P1 composer", P1), "the click on P1's composer: {to:?}");
    r.admitted(cx, Verb::ScrollTo { pane: P0, to: super::To::Top });
    // A row of P1's: P0's close, which would grow P1, no; P0 split down,
    // P1's size kept, yes.
    r.row(cx, P1, "a row of P1's");
    r.refused(cx, Verb::PaneClose { pane: P0 }, FOCUSED_PANE);
    r.admitted(cx, Verb::PaneSplit { pane: P0, side: Some(Down) });
    // Another row of P1's: C opened in P0's new pane, and its landing.
    r.row(cx, P1, "another row of P1's");
    let made = r.run.view.read_with(cx, |v, _| v.panes.iter().map(|p| p.id).find(|p| ![P0, P1].contains(p)));
    r.admitted(cx, Verb::SessionOpen { session: C.into(), pane: made.expect("P0's split: its new pane") });
    r.plain(cx, Act::Pass(REST));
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
        Trace::Rows => record_rows(cx, key),
        Trace::Seed(seed, steps) => record_seed(cx, seed, steps, key),
    }
}

/// One of the user's acts in a run ([`keyed`]): the user's pane's scroll
/// anchor before and after it, and where that pane's list was drawn
/// before it.
#[derive(Clone, Debug)]
struct Mark {
    anchor: (Anchor, Anchor),
    list: Option<Bounds<Pixels>>,
}

/// The user's pane's anchor, and where its list is drawn.
fn mark(cx: &mut TestAppContext, run: &Run) -> (Anchor, Option<Bounds<Pixels>>) {
    let (a, ix) = run.view.read_with(cx, |v, _| (anchor(v), v.panes.focused.index()));
    let list = VisualTestContext::from_window(run.w, cx).debug_bounds(format!("pane-list {ix}").leak());
    (a, list)
}

/// One run's key: what it found, what it left, the input frames after it,
/// Tab's walk ([`walk`]), whether an attach was still on its way at the
/// key, and each of the user's acts' [`Mark`].
#[derive(Clone, Debug)]
struct Keyed {
    pre: Took,
    out: Took,
    sent: Vec<String>,
    walk: Option<(Vec<String>, Option<usize>)>,
    pending: bool,
    marks: Vec<(usize, Mark)>,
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
    let mut marks = Vec::new();
    for (k, act) in script.acts.iter().enumerate().take(to.j + 1) {
        if let Some(c) = script.cuts.iter().find(|c| c.at == k) {
            assert_eq!(dest(cx, run.w, &run.view), c.dest, "{to:?}: the replay at the cut before act {k} ({})", c.by);
        }
        match act {
            Act::Agent(verb) => {
                run.ready(cx);
                let made = to.skip.is_none_or(|s| k < s);
                if made {
                    let got = run.agent(cx, verb);
                    assert_eq!(Some(&got), script.answers.get(&k), "{to:?}: the replay's act {k}, {verb:?}");
                }
                if k < to.j {
                    run.settle(cx, made, None);
                }
            }
            a => {
                let (was, list) = mark(cx, &run);
                run.user(cx, a);
                let (now, _) = mark(cx, &run);
                marks.push((k, Mark { anchor: (was, now), list }));
            }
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
    Keyed { pre, out, sent, walk, pending, marks }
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

/// Before the key, the two runs part in the user's pane's scroll anchor
/// alone (the module's doc): `Ok(act)`, the pointer act of the user's that
/// parted them, or why it isn't shown. Shown, act by act ([`Mark`]): the
/// anchors the same in both runs after every act of the user's before it
/// and before it, and not after it (a wheel's glide is drawn on the time
/// after it: there, the time right after a wheel is the wheel's); it is a
/// wheel, a drag or a click; one of the segment's agent steps was
/// admitted before it (`admitted`: the first); and the user's pane's list
/// was drawn elsewhere in the two runs as it came (the layout that step
/// left, under the same pointer).
fn scrolled(with: &Keyed, alone: &Keyed, acts: &[Act], admitted: Option<usize>) -> Result<usize, String> {
    let parted = with.pre.parted(&alone.pre);
    if parted != ["anchor"] {
        return Err(format!("they part in {parted:?}, not the user's pane's anchor alone"));
    }
    let Some(((k, a), (_, b))) = with.marks.iter().zip(&alone.marks).find(|((_, a), (_, b))| a.anchor != b.anchor) else {
        return Err("no act of the user's parted the anchors: what came after the last one did".into());
    };
    if a.anchor.0 != b.anchor.0 {
        return Err(format!("the anchors parted before act {k}, {:?}: not at an act of the user's", acts[*k]));
    }
    let at = match acts[*k] {
        Act::Wheel(..) | Act::Drag(..) | Act::Click(_) => *k,
        Act::Pass(_) if *k > 0 && matches!(acts[*k - 1], Act::Wheel(..)) => *k - 1,
        ref x => return Err(format!("the anchors parted at act {k}, {x:?}, which scrolls nothing")),
    };
    if admitted.is_none_or(|i| i > at) {
        return Err(format!("the anchors parted at act {at}, {:?}, before any of the segment's agent steps was admitted", acts[at]));
    }
    let list = |m: &[(usize, Mark)]| m.iter().find(|(i, _)| *i == at).map(|(_, x)| x.list);
    if list(with.marks.as_slice()) == list(alone.marks.as_slice()) {
        return Err(format!("the anchors parted at act {at}, {:?}, the user's pane drawn the same in both", acts[at]));
    }
    Ok(at)
}

/// The user's pointer acts after the segment's first admitted step
/// (`first`) and before act `j`, named.
fn since(acts: &[Act], first: Option<usize>, j: usize) -> String {
    let named: Vec<String> = first.map_or_else(Vec::new, |i| {
        (i + 1..j)
            .filter(|&k| matches!(acts[k], Act::Move(_) | Act::Click(_) | Act::Drag(..) | Act::Wheel(..)))
            .map(|k| format!("{k} {:?}", acts[k]))
            .collect()
    });
    if named.is_empty() { "none".into() } else { named.join(", ") }
}

/// A segment's counts ([`segments`]): its agent steps and those admitted;
/// the keys compared at each of [`WHEN`]'s delays, whole, and all but the
/// user's pane's anchor ([`scrolled`]); whether the key isn't pressed
/// there (Space, away from the Allow all box).
#[derive(Default)]
struct Tally {
    steps: usize,
    admitted: usize,
    whole: [usize; 4],
    scrolled: [usize; 4],
    skipped: bool,
}

/// `key`, after each agent step of each of `trace`'s segments at each
/// delay, reaches what it reaches without the segment's agent steps. Every
/// run is made; what differs is listed, each by its segment, its step and
/// its delay. A run without the agent's steps that another already made
/// (the same acts, none of its attaches on its way) is that one. The
/// recording's holds (I4) and each segment's coverage are asserted too.
fn segments(cx: &mut TestAppContext, trace: Trace, key: Key) {
    let script = record(cx, trace, key);
    let segs = script.segments();
    let (mut out, mut normal, mut excused) = (Vec::new(), Vec::new(), Vec::new());
    let mut runs = 0;
    let mut alone: Vec<(Vec<usize>, usize, Keyed)> = Vec::new();
    let mut tallies: Vec<Tally> = Vec::new();
    for seg in &segs {
        let mut t = Tally {
            steps: seg.agents.len(),
            admitted: seg.agents.iter().filter(|&&k| script.answers.get(&k).is_some_and(Result::is_ok)).count(),
            skipped: !key.applies(&seg.cut.dest),
            ..Tally::default()
        };
        if t.skipped {
            tallies.push(t);
            continue;
        }
        // The segment's first admitted step: the pointer's acts after it
        // fall where its layout put things ([`scrolled`]).
        let first = seg.agents.iter().copied().find(|k| script.answers.get(k).is_some_and(Result::is_ok));
        for &j in &seg.agents {
            let made: Vec<usize> = (0..=j).filter(|&k| k < seg.cut.at || !matches!(script.acts[k], Act::Agent(_))).collect();
            for (ti, &when) in WHEN.iter().enumerate() {
                let what =
                    format!("{key:?} {when:?} after act {j}, {:?} (the segment from act {}, {})", script.acts[j], seg.cut.at, seg.cut.by);
                let with = keyed(cx, trace, key, &script, To { j, skip: None, when });
                runs += 1;
                let without = match alone.iter().find(|(m, i, k)| *m == made && *i == ti && !k.pending) {
                    Some((_, _, k)) => k.clone(),
                    None => {
                        runs += 1;
                        let k = keyed(cx, trace, key, &script, To { j, skip: Some(seg.cut.at), when });
                        alone.push((made.clone(), ti, k.clone()));
                        k
                    }
                };
                // Before the key: the same, or the anchor alone, shown parted
                // by the user's own scroll on the layout a step left.
                let scroll = !with.pre.same(&without.pre);
                if scroll {
                    match scrolled(&with, &without, &script.acts, first) {
                        Ok(at) => excused.push(format!(
                            "{what}: {:?} and {:?}, parted at act {at}, {:?}",
                            with.pre.anchor, without.pre.anchor, script.acts[at]
                        )),
                        Err(why) => {
                            out.push(format!(
                                "{what}, before the key: {why} (the user's pointer since the segment's first admitted step: {})\n  with:    \
                                 {:?}\n  without: {:?}",
                                since(&script.acts, first, j),
                                with.pre,
                                without.pre
                            ));
                            continue;
                        }
                    }
                }
                let parted = with.out.parted(&without.out);
                let same = if scroll { parted.iter().all(|p| *p == "anchor") } else { parted.is_empty() };
                if scroll {
                    t.scrolled[ti] += 1;
                } else {
                    t.whole[ti] += 1;
                }
                if same && with.sent == without.sent {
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
                        "{what}: {parted:?}\n  with:    {:?} {:?}\n  without: {:?} {:?}",
                        with.out, with.sent, without.out, without.sent
                    ));
                }
            }
        }
        tallies.push(t);
    }
    // Each segment's counts, said; and what each must have.
    let mut said = Vec::new();
    let mut short = Vec::new();
    for (s, t) in segs.iter().zip(&tallies) {
        let name = s.cut.tag.unwrap_or("where the trace's acts moved it");
        let counts = if t.skipped {
            format!("{key:?} not pressed: Space is the Allow all box's key alone")
        } else {
            format!("compared at 0 ms, 1 ms, 801 ms, 10 s: whole {:?}, all but the anchor {:?}", t.whole, t.scrolled)
        };
        said.push(format!("act {} ({name}, {}): {} agent steps, {} admitted; {counts}", s.cut.at, s.cut.by, t.steps, t.admitted));
        if s.cut.tag.is_some() && t.admitted == 0 {
            short.push(format!("act {} ({name}): no agent step admitted after it", s.cut.at));
        }
        if !t.skipped && t.steps > 0 {
            for (ti, when) in WHEN.iter().enumerate() {
                if t.whole[ti] == 0 {
                    short.push(format!("act {} ({name}): {key:?} never compared whole {when:?} after a step", s.cut.at));
                }
            }
        }
    }
    if !tallies.iter().any(|t| !t.skipped && t.steps > 0) {
        short.push(format!("{key:?} pressed after no agent step"));
    }
    eprintln!(
        "{trace:?}, {key:?}: {} segments:\n  {}\n{} agent steps held (I4), their attaches' {} landings each checked; {runs} runs; \
         Tab's walk normalized {}:\n  {}\nthe user's pane's anchor alone excused {}:\n  {}",
        segs.len(),
        said.join("\n  "),
        script.held,
        script.landings,
        normal.len(),
        normal.join("\n  "),
        excused.len(),
        excused.join("\n  ")
    );
    let mut failed = Vec::new();
    if !script.broke.is_empty() {
        failed.push(format!(
            "I4: the user's turn moved through {} of the agent's steps or their landings:\n  {}",
            script.broke.len(),
            script.broke.join("\n  ")
        ));
    }
    if !short.is_empty() {
        failed.push(format!("coverage short:\n  {}", short.join("\n  ")));
    }
    if !out.is_empty() {
        failed.push(format!("{key:?} went elsewhere with the agent's steps than without:\n{}", out.join("\n")));
    }
    assert!(failed.is_empty(), "{trace:?}, {key:?}:\n{}", failed.join("\n\n"));
}

/// Shady #277 B3: the user's pointer after an admitted step excuses
/// nothing but the user's pane's anchor, and that only where it is shown
/// parted by the pointer's own scroll on the layout the step left
/// ([`scrolled`]). Not a draft the agent's step corrupted, a pointer move
/// after it or not; not an anchor parted at a move, by time after a move,
/// before any admitted step, before an act of the user's (at an agent's
/// step), or under a wheel on the same layout in both.
#[test]
fn only_a_scroll_on_the_layout_a_step_left_excuses_and_only_the_anchor() {
    let acts = [
        // 0: the agent's, admitted.
        Act::Agent(Verb::ScrollTo { pane: P1, to: super::To::Top }),
        Act::Move(point(px(10.), px(10.))),
        Act::Pass(Duration::from_millis(100)),
        Act::Wheel(point(px(10.), px(10.)), 3.),
        Act::Pass(Duration::from_millis(100)),
        // 5: the key's.
        Act::Agent(Verb::ScrollTo { pane: P1, to: super::To::Bottom }),
    ];
    let wide = Bounds::new(point(px(0.), px(0.)), gpui_kit::size(px(800.), px(600.)));
    let narrow = Bounds::new(point(px(0.), px(0.)), gpui_kit::size(px(400.), px(600.)));
    let without = keyed_at(took_at("x", Anchor::Tail), marks_at(usize::MAX, Anchor::Tail, wide));
    let at = |composer: &str, parts: usize, list: Bounds<Pixels>| {
        keyed_at(took_at(composer, Anchor::Top(3)), marks_at(parts, Anchor::Top(3), list))
    };
    // Shown: the wheel parted them, the pane drawn narrower by the step;
    // or the wheel's glide, on the time after it.
    assert_eq!(scrolled(&at("x", 3, narrow), &without, &acts, Some(0)), Ok(3), "the wheel, on the layout the step left");
    assert_eq!(scrolled(&at("x", 4, narrow), &without, &acts, Some(0)), Ok(3), "the wheel's glide, on the time after it");
    // Not shown.
    let corrupted = keyed_at(took_at("x!", Anchor::Tail), marks_at(usize::MAX, Anchor::Tail, narrow));
    for (with, admitted, what) in [
        (corrupted, Some(0), "a draft the step corrupted, a pointer move after it"),
        (at("x!", 3, narrow), Some(0), "a corrupted draft, the wheel's anchor beside it"),
        (at("x", 1, narrow), Some(0), "parted at a move"),
        (at("x", 2, narrow), Some(0), "parted by time after a move"),
        (at("x", 3, narrow), Some(4), "parted before any admitted step"),
        (at("x", 3, narrow), None, "no step admitted"),
        (at("x", 0, narrow), Some(0), "parted before an act of the user's: at the agent's"),
        (at("x", 3, wide), Some(0), "a wheel on the same layout in both"),
    ] {
        let got = scrolled(&with, &without, &acts, admitted);
        assert!(got.is_err(), "{what}: not excused ({got:?})");
    }
}

/// A run that found P0's composer holding `composer`, its anchor `anchor`.
fn took_at(composer: &str, anchor: Anchor) -> Took {
    let here = Here {
        keys: "P0 composer".into(),
        composer: composer.into(),
        find: None,
        secret: String::new(),
        marked: None,
        selected: None,
        card: None,
        focused: P0,
        palette: false,
    };
    Took {
        here,
        keys: "P0 composer".into(),
        strip: Vec::new(),
        shown: None,
        ids: (Some(1), vec![1]),
        anchor,
        panes: Vec::new(),
        sides: (false, false),
    }
}

/// The marks of that test's acts 1 to 4: the anchor the tail until act
/// `parts`, `to` from it on, the list drawn `list` throughout.
fn marks_at(parts: usize, to: Anchor, list: Bounds<Pixels>) -> Vec<(usize, Mark)> {
    (1..=4)
        .map(|k| {
            let before = if k > parts { to } else { Anchor::Tail };
            let after = if k >= parts { to } else { Anchor::Tail };
            (k, Mark { anchor: (before, after), list: Some(list) })
        })
        .collect()
}

fn keyed_at(pre: Took, marks: Vec<(usize, Mark)>) -> Keyed {
    Keyed { out: pre.clone(), pre, sent: Vec::new(), walk: None, pending: false, marks }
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

// ---- the rows tour ----

#[gpui_kit::test]
fn the_rows_tours_esc_after_each_agent_step_reaches_what_it_would_have(cx: &mut TestAppContext) {
    segments(cx, Trace::Rows, Key::Esc);
}

#[gpui_kit::test]
fn the_rows_tours_esc_esc_after_each_agent_step_reaches_what_it_would_have(cx: &mut TestAppContext) {
    segments(cx, Trace::Rows, Key::EscEsc);
}

#[gpui_kit::test]
fn the_rows_tours_ctrl_enter_after_each_agent_step_reaches_what_it_would_have(cx: &mut TestAppContext) {
    segments(cx, Trace::Rows, Key::CtrlEnter);
}

#[gpui_kit::test]
fn the_rows_tours_tab_after_each_agent_step_reaches_what_it_would_have(cx: &mut TestAppContext) {
    segments(cx, Trace::Rows, Key::Tab);
}

#[gpui_kit::test]
fn the_rows_tours_enter_after_each_agent_step_reaches_what_it_would_have(cx: &mut TestAppContext) {
    segments(cx, Trace::Rows, Key::Enter);
}
