//! app-control's verbs, the desk's side (DESIGN v4.1 §3.3, §4.4; D2b-1):
//! an agent's call as one UI turn that plans, gates and commits, or
//! changes nothing. D2a's lane routes its calls here ([`AppView::agent`]);
//! the tests call it directly, with no lane.
//!
//! - **The turn** ([`AppView::agent`]) is agent-origin from start to end:
//!   the read book is held (R4-1: no `saw_active` or "opened: read" runs,
//!   whatever path the reused code takes), the client is barred (the
//!   tripwire: no create, resume or input leaves; [`synaps_client::Client::bar`])
//!   and, in test builds, any focus call panics (I4). A seq the turn
//!   releases is remembered ([`Lane::seqs`]): its events, its `Detached`
//!   included, are handled the same way ([`AppView::agent_events`]).
//! - **A plan** ([`AppView::plan`]) is what the commit will change, with
//!   the effective layout before and after it ([`crate::layout::effective`]),
//!   from which the gates derive LAYOUT(Δ) ([`policy`]). Its effects are
//!   within its Spec's agent variant (the oracle, in tests).
//! - **The commit** ([`AppView::commit`]) runs the agent's own variant of
//!   each verb, never the user's handler unchanged: a split that focuses
//!   nothing and opens no tab, a close through `in_pane` of a pane that
//!   isn't focused, a panel that never folds the other, a scroll with no
//!   glide. Each arms a cut ([`crate::cut`]) over the regions its plan
//!   changes, so its first frame draws the after-state. In test builds
//!   the oracle checks it: the layout after it is the plan's, and the
//!   panes it adds and removes are the plan's.
//! - **`rev`** (§2.2) is the view's ([`AppView::rev`]): a layout
//!   signature computed on demand, before admission, right after a
//!   commit and for `state`, one more whenever it differs from the last
//!   one computed. The user's changes are found the same way: nothing is
//!   tracked on them.
//!
//! D2b-1 has the four verbs that change no pane's shown tab:
//! `pane.split`, `pane.close`, `panel.set`, `scroll.to`. D2b-2 adds the
//! navigation path's (`session.open`, `tab.show`, `tab.close`,
//! `view.open`) and the change mark; re-aim is D2b-3.

#![cfg_attr(not(test), allow(dead_code, reason = "app-control D2a: the lane routes its calls into AppView::agent"))]

pub(crate) mod policy;

use std::cell::Cell;
use std::hash::{Hash, Hasher};
use std::time::Instant;

// The desk built with its lane compiled out (`lane-less`, tests only):
// the build `control_alloc_tests` measures the never-enabled desk against
// (DESIGN v4.1 §1.7, D2's 6b). What it leaves out, each at its site:
// every event by the user's path alone (`AppView::apply_event`), the
// landings' recovery, the agent's navigation path, the frame's cuts,
// marks and re-aim, the pointer's watch, the chip, the tripwire on
// effects, a detach's remembering, the human's selection's bookkeeping
// (I4), a key's clearing re-aim's note and G1's owners (made and drawn:
// `AppView::lane_watch`, `AppView::lane_owned`). The summary's observer is made
// with the lane's state, when Any first goes on (`AppView::control_any`):
// neither build has it never enabled. What stays is the door the user
// sees with the lane Off (the palette's rows, the Settings row and STOP's
// key), and reads of the lane's state as a desk starts with it (flags and
// empty lists).
#[cfg(all(feature = "lane-less", not(debug_assertions)))]
compile_error!("lane-less is the never-enabled test's debug build only");

use gpui_kit::{App, Context, FutureExt as _, ListOffset, Window, px};
use synaps_client::Event;

use crate::app::{AppView, Side};
use crate::buttons::{Buttons, Known, Platform, Probed, Saw, Scope};
use crate::commands::Effects;
use crate::cut::Cut;
use crate::mark::Region;
use crate::pane::{Pane, PaneId};
use crate::rail::State;
use policy::{Code, FOCUSED_PANE, Holder, Plan, Refusal, Why, World};

/// Where `scroll.to` goes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum To {
    Top,
    /// The end, following the tail.
    Bottom,
    /// The row that shows this transcript item (a folded run's summary,
    /// if it's folded away).
    Item(u64),
}

/// One agent call, its target resolved (D2a resolves `p3`, `--next` and
/// the defaults in the same turn, §2.3, §2.5).
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Verb {
    /// `session.open <chat> --pane P`: a new tab in P, by the navigation
    /// path.
    SessionOpen { session: String, pane: PaneId },
    /// `session.open <chat> --split right|down [--pane P]`: P split (none:
    /// as Ctrl+\ would), and the chat a new tab in the new pane, by the
    /// navigation path; one plan, one commit (§3.3: `pane.split`'s effects
    /// too).
    SessionSplit { session: String, pane: PaneId, side: Option<crate::split::Side> },
    /// `tab.show <tab> --pane P` (D2a resolves `--nth`, `--next`, `--prev`
    /// and `--last` to the tab).
    TabShow { pane: PaneId, tab: u64 },
    /// `tab.close <tab>`, in the pane that has it.
    TabClose { pane: PaneId, tab: u64 },
    /// `view.open settings|usage --pane P`.
    ViewOpen { kind: crate::tabs::Kind, pane: PaneId },
    /// `pane.split --pane P --side right|down` (none: as Ctrl+\ would).
    PaneSplit { pane: PaneId, side: Option<crate::split::Side> },
    /// `pane.close <pane>`.
    PaneClose { pane: PaneId },
    /// `panel.set --rail open|closed --right open|closed` (`true`: open).
    PanelSet { rail: Option<bool>, right: Option<bool> },
    /// `scroll.to top|bottom|item:<id> --pane P`.
    ScrollTo { pane: PaneId, to: To },
    /// Tests: a verb that breaks the rules the tripwire backs (§4.4 step
    /// 4): it sends input, asks the model's sink to resume, or both.
    #[cfg(test)]
    Misbehave { input: bool, resume: bool },
}

impl Verb {
    /// Its Spec's id ([`crate::commands::SPECS`]).
    pub(crate) fn id(&self) -> &'static str {
        match self {
            Verb::SessionOpen { .. } | Verb::SessionSplit { .. } => "session.open",
            Verb::TabShow { .. } => "tab.show",
            Verb::TabClose { .. } => "tab.close",
            Verb::ViewOpen { .. } => "view.open",
            Verb::PaneSplit { .. } => "pane.split",
            Verb::PaneClose { .. } => "pane.close",
            Verb::PanelSet { .. } => "panel.set",
            Verb::ScrollTo { .. } => "scroll.to",
            #[cfg(test)]
            Verb::Misbehave { .. } => "scroll.to",
        }
    }
}

/// What a committed call answers (D2a writes it as the receipt).
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Receipt {
    pub cmd: &'static str,
    /// Its plan's: within its Spec's agent variant.
    pub effects: Effects,
    /// The pane a split made; the pane that has the view `view.open`
    /// asked for.
    pub pane: Option<PaneId>,
    /// The tab `session.open` opened, or the chat's tab that was open
    /// already.
    pub tab: Option<u64>,
    /// `session.open` and `view.open`: it was open already, and nothing
    /// changed.
    pub already_open: bool,
    /// The window's `rev` right after the commit (§2.2).
    pub rev: u64,
}

/// The cap on remembered seqs (§4.4 step 3(b)): two per attachment.
pub(crate) const SEQS_MAX: usize = 2 * synaps_client::ATTACH_MAX;

/// Tests: a pane's strip for the oracle: its id, its tabs' ids, the one it
/// shows.
#[cfg(test)]
type Strip = (PaneId, Vec<u64>, Option<u64>);

/// The landings remembered for D2a's receipt (§5.5): the latest, at most
/// one per remembered seq.
pub(crate) const LANDED_MAX: usize = SEQS_MAX;

/// A cap the plan meets: nine panes, the seqs held.
pub(crate) const FULL_PANES: Refusal = Refusal::new(Code::Full, Why::Panes);
pub(crate) const FULL_ATTACHMENTS: Refusal = Refusal::new(Code::Full, Why::Attachments);
/// No room: a split would put a pane under its minimum; a side can't open
/// without folding the other.
pub(crate) const NO_ROOM: Refusal = Refusal::new(Code::Busy, Why::NoRoom);
pub(crate) const NOT_FOUND: Refusal = Refusal::new(Code::NotFound, Why::Pane);
pub(crate) const NO_ITEM: Refusal = Refusal::new(Code::NotFound, Why::Item);
pub(crate) const NO_TAB: Refusal = Refusal::new(Code::NotFound, Why::Tab);
/// G6: a SHOW of a chat that isn't live in the latest list, nor attached
/// in another pane; a tab's close whose reveal would show one.
pub(crate) const NOT_LIVE: Refusal = Refusal::new(Code::Unsupported, Why::NotLive);
pub(crate) const REVEALS_NOT_LIVE: Refusal = Refusal::new(Code::Unsupported, Why::RevealsNotLive);
/// Split panes are off in this window's settings: its own variant, the
/// wire's `unsupported: split_off` (Shady #217; cards' `Why::SplitOff`),
/// not a `busy` that a wait clears.
pub(crate) const SPLIT_OFF: Refusal = Refusal::new(Code::Unsupported, Why::SplitOff);
pub(crate) const NO_SIDE: Refusal = Refusal::new(Code::BadParams, Why::RailOrRight);
/// The tripwire went off: the desk broke its own rule.
pub(crate) const INTERNAL: Refusal = Refusal::new(Code::Internal, Why::Tripwire);

/// An agent-origin attach's landing (§5.5).
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Landing {
    /// It filled the tab it was for.
    Landed,
    /// Its record no longer held (the pane gone, another tab current, the
    /// store wanting another seq): ignored, its attachment released.
    Superseded,
    /// `failed: <why>`: the attachment ended before it landed (the
    /// daemon's reason), or the daemon handed back another chat
    /// ([`MOVED`]). The tab stays; nothing resumes.
    Failed(String),
}

/// A failed landing's why when the daemon handed back another chat (a new
/// id) than the tab's (§5.5): `failed: moved`.
pub(crate) const MOVED: &str = "moved";

/// Where the pointer is, as the root saw it last (G5).
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Pointer {
    pub at: (f32, f32),
    /// Its last move, press or release.
    pub moved: Instant,
}

/// Where the watch is in asking X11 for the buttons (6b-3).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Ready {
    /// Nothing to ask: not watching, the buttons known, or the platform
    /// has nothing to ask.
    #[default]
    Settled,
    /// Asked at the next frame that draws the watch.
    Due,
    /// That frame drew it: asked as its update ends
    /// ([`AppView::lane_ready`]), when its listeners are the window's.
    Drawn,
    /// The probe is out, asked when the watch had seen `epoch` events;
    /// or its answer waits for GPUI's queue ([`AppView::lane_answer`]).
    Asked { epoch: u64 },
    /// The last probe came to nothing: asked again once the pointer has
    /// been still [`crate::buttons::PROBE_QUIET`] and a call is held on
    /// it ([`Lane::reask_at`]).
    Idle,
}

/// Tests: what the probe's order barrier does ([`AppView::lane_ready`]):
/// GPUI's queue of events read and dispatched, as a test plays it.
#[cfg(test)]
#[derive(Clone)]
pub(crate) struct Barrier(pub std::rc::Rc<dyn Fn(&mut App) -> bool>);

#[cfg(test)]
impl std::fmt::Debug for Barrier {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Barrier")
    }
}

/// The lane's watch on the pointer's buttons (6b-3): its platform, its
/// generation and events, and X11's probe.
#[derive(Debug, Default)]
pub(crate) struct Watch {
    /// Read as the watch starts (`cx.compositor_name()`).
    pub(crate) platform: Platform,
    /// One more at each start and end of the watch: an answer asked
    /// under another is nobody's.
    pub(crate) generation: u64,
    /// The events the watch saw, counted: a probe's answer is stale if
    /// one came after it was asked.
    pub(crate) epoch: u64,
    /// The last of them, or the last answer: the pointer still since.
    pub(crate) quiet: Option<Instant>,
    pub(crate) ready: Ready,
    /// Probes asked in this watch ([`crate::buttons::PROBE_TRIES`]).
    pub(crate) tries: u32,
    /// Answers dropped: an event came after the ask, the order couldn't
    /// be made, or another watch asked it.
    pub(crate) late: u64,
    /// Whose buttons the events say ([`Scope`]): set as the watch starts
    /// (X11's not yet counted, every other platform's one), then by X11's
    /// answers alone, never an event.
    pub(crate) scope: Scope,
    /// When X11's answer said the buttons: G5 holds every region a plan
    /// changes for LEASE from then (where the pointer is, or when it
    /// last moved, isn't asked).
    pub(crate) seeded: Option<Instant>,
    /// The probe's answer, on its way.
    pub(crate) probe: Option<gpui_kit::Task<()>>,
    /// The asked probe's deadline: its ask and
    /// [`crate::buttons::PROBE_WITHIN`], on the executor's clock (the
    /// test's in tests). Nothing it says is taken past it, however it
    /// came ([`AppView::lane_answer`]).
    pub(crate) by: Option<Instant>,
    /// Tests: the platform the watch reads, in place of GPUI's.
    #[cfg(test)]
    pub(crate) platform_is: Option<Platform>,
    /// Tests: each probe asked, its answer the test's to give.
    #[cfg(test)]
    pub(crate) asked: Vec<async_channel::Sender<Probed>>,
    /// Tests: the order barrier, in place of GPUI's X11 round trip.
    #[cfg(test)]
    pub(crate) barrier: Option<Barrier>,
}

/// A window's agent-origin state (§4.4 step 3).
#[derive(Debug, Default)]
pub(crate) struct Lane {
    /// An agent-origin UI turn is running.
    pub(crate) turn: bool,
    /// The events of a seq in [`Lane::seqs`] are being handled.
    pub(crate) events: bool,
    /// Attachment seqs an agent-origin turn released: their events are
    /// handled under the read hold and the tripwire, until their
    /// `Detached`. At most [`SEQS_MAX`] (a plan that would release one past
    /// it is `full: attachments`).
    pub(crate) seqs: Vec<u64>,
    /// What the tripwire dropped in the turn or the events under way.
    pub(crate) tripped: u64,
    /// The navigation path is committing (§4.4 R3-2): the reconcile it
    /// reuses attaches by [`AppView::attach_agent`], never `attach_tab`'s
    /// gate, fallback or open by name.
    pub(crate) navigating: bool,
    /// Each agent-origin attach: its seq, and the pane and tab it is for.
    pub(crate) sent: Vec<(u64, PaneId, Option<u64>)>,
    /// What became of each agent-origin attach that landed (§5.5), for
    /// D2a's receipt.
    pub(crate) landed: Vec<(u64, Landing)>,
    /// Panes a superseded landing left showing a store that waits on
    /// nothing (Shady #225 B1): the batch brings their tab in by the
    /// user's path once its events are handled ([`AppView::recover_tab`]).
    pub(crate) recover: Vec<PaneId>,
    pub(crate) pointer: Option<Pointer>,
    /// The buttons, held and not known (6b-3, [`crate::buttons`]).
    pub(crate) buttons: Known,
    /// What reads them: the platform, its events, X11's probe.
    pub(crate) watch: Watch,
    /// The window watches the pointer for G4's press, G5 and re-aim
    /// (`pointer_watch`): from Any's first switch on, or an agent's first
    /// turn (the tests' way in), on for the rest of the run
    /// ([`AppView::lane_watch`]). Never before: a desk that never enables
    /// tracks nothing on user actions and builds nothing for it a frame
    /// (§1.7).
    pub(crate) watching: bool,
    /// G1's owners ([`Owners`]): made in the call that starts the watch
    /// ([`AppView::lane_watch`]), and so `blind` with it, kept for the rest
    /// of the run, drawn from the frame that first draws the watch. Never
    /// before (§1.7: a desk that never enables makes none and draws none a
    /// frame), and never in the build without the lane (`lane-less`). No
    /// gate reads one that no frame has drawn: while [`Lane::blind`] G4
    /// holds every admission, and nothing clears it but what a frame drawn
    /// with the watch says (the watch's events, heard by that frame's
    /// listeners, and X11's probe, asked from that frame), which drew the
    /// owners too (both by the window's render). STOP, Off and Any again
    /// keep them, as they keep the watch, and so does the watch's end
    /// (`lane_unwatch`: made once a run): nothing is focused, nothing moves
    /// the keys.
    pub(crate) owners: Option<Owners>,
    /// The window's `rev` (§2.2).
    pub(crate) rev: Rev,
    /// Tests: a turn whose tripwire goes off answers `internal` and
    /// doesn't panic; what went off, counted.
    #[cfg(test)]
    pub(crate) trips_expected: bool,
    #[cfg(test)]
    pub(crate) trips_seen: u64,
    /// Tests: a focus call in an agent-origin turn or event is counted,
    /// not a panic (I4's own tests).
    #[cfg(test)]
    pub(crate) i4_expected: bool,
    #[cfg(test)]
    pub(crate) i4_seen: u64,
    /// Tests: agent steps G1's rows rule refused that the gates without it
    /// would have admitted (the traces say how many: where the rule turned
    /// a trace's path).
    #[cfg(test)]
    pub(crate) rows_turned: u64,
}

/// app-control's focus owners: handles that each own a subtree as drawn
/// ([`crate::views::owned`]), so a gate reads from GPUI's dispatch tree
/// whether the keys are anywhere in it, whatever took them
/// ([`AppView::world`]). Never focused themselves, never tab stops.
#[derive(Debug)]
pub(crate) struct Owners {
    /// The two sides', rail then right panel (`AppView::render_side`).
    pub(crate) sides: [gpui_kit::FocusHandle; 2],
    /// Each pane's message list, by its id (`AppView::pane_main`): the
    /// list as drawn, its rows and whatever they draw, never its pane's
    /// composer, tab strip, find bar or scrollbar. A pane's id is its for
    /// its life; one handed out again draws only once the one before has
    /// gone (a closing pane's flight holds every admission meanwhile, G4).
    pub(crate) lists: [gpui_kit::FocusHandle; crate::pane::PANES_MAX],
    /// Each open pane's whole, by its id (`AppView::lay_panes`'s leaf, or
    /// the one pane): its tab strip, rows, find, cards, composer, whatever
    /// takes the keys in it (G1: the pane the keys are in, Shady's ruling
    /// on #268). Never a closing pane's: its id is no open pane's.
    pub(crate) panes: [gpui_kit::FocusHandle; crate::pane::PANES_MAX],
}

impl Owners {
    pub(crate) fn new(cx: &App) -> Owners {
        Owners {
            sides: [cx.focus_handle(), cx.focus_handle()],
            lists: std::array::from_fn(|_| cx.focus_handle()),
            panes: std::array::from_fn(|_| cx.focus_handle()),
        }
    }
}

/// A window's `rev` (§2.2): one more each time the layout signature
/// computed differs from the last one computed. The first computed is 0.
/// A `Cell`: `state` computes it through a shared borrow.
#[derive(Debug, Default)]
pub(crate) struct Rev {
    rev: Cell<u64>,
    last: Cell<Option<u64>>,
}

impl Rev {
    /// The `rev` for signature `sig`, computed now.
    pub(crate) fn at(&self, sig: u64) -> u64 {
        if self.last.replace(Some(sig)).is_some_and(|last| last != sig) {
            self.rev.set(self.rev.get() + 1);
        }
        self.rev.get()
    }
}

impl Lane {
    /// Agent-origin now: a turn, or a remembered seq's events.
    pub(crate) fn agent(&self) -> bool {
        self.turn || self.events
    }

    /// Some button isn't known (Shady #253 B1, 6b-3), or the events can't
    /// say whose buttons they saw (Shady #256 B3: X11's master pointers
    /// not yet counted, or more than one). Nothing watched before the
    /// watch, GPUI keeps the pointer's position but never its buttons, and
    /// the watch is only in the frames drawn after it starts: whether a
    /// button is held is unknown, and unknown is held. G4 answers `busy:
    /// gesture` until what the platform's events and X11's probe say covers
    /// all five, and the events are one pointer's ([`crate::buttons`]);
    /// nothing else (no call, frame or clock) clears it.
    pub(crate) fn blind(&self) -> bool {
        self.buttons.blind() || self.watch.scope != Scope::One
    }

    /// The watch saw `ev`, at `at`: the buttons as its platform reads it,
    /// and (but for a leave) where the pointer is and when it moved. The
    /// one way the buttons change but for X11's probe: nothing else.
    pub(crate) fn saw(&mut self, at: gpui_kit::Point<gpui_kit::Pixels>, ev: Saw) {
        let now = Instant::now();
        self.buttons = self.buttons.saw(self.watch.platform, ev);
        self.watch.epoch += 1;
        self.watch.quiet = Some(now);
        if !matches!(ev, Saw::Exit(_)) {
            self.pointer = Some(Pointer { at: (f32::from(at.x), f32::from(at.y)), moved: now });
        }
    }

    /// When X11's probe may be asked again, if it may (6b-3): the last
    /// came to nothing, a button is still not known, the watch has asked
    /// fewer than [`crate::buttons::PROBE_TRIES`], from the pointer's last
    /// event or answer [`crate::buttons::PROBE_QUIET`] on.
    pub(crate) fn reask_at(&self) -> Option<Instant> {
        let w = &self.watch;
        let may = self.watching && w.platform == Platform::X11 && w.ready == Ready::Idle && w.tries < crate::buttons::PROBE_TRIES;
        (may && self.blind()).then(|| w.quiet.map_or_else(Instant::now, |q| q + crate::buttons::PROBE_QUIET))
    }

    /// The probe is out, or may yet be asked (6b-3): what X11's note says
    /// (elsewhere nothing is asked: readiness settles it).
    pub(crate) fn may_ask(&self) -> bool {
        let w = &self.watch;
        match w.ready {
            Ready::Due | Ready::Drawn | Ready::Asked { .. } => true,
            Ready::Idle => w.tries < crate::buttons::PROBE_TRIES,
            Ready::Settled => false,
        }
    }

    /// G5 everywhere: X11's answer said the buttons less than LEASE ago.
    pub(crate) fn lease_all(&self, now: Instant) -> bool {
        self.watch.seeded.is_some_and(|t| now.saturating_duration_since(t) < crate::lease::LEASE)
    }

    /// How long G5's lease lasts from `now`: the first of its ends.
    pub(crate) fn lease_left(&self, now: Instant) -> Option<std::time::Duration> {
        let left = |t: Instant| crate::lease::LEASE.checked_sub(now.saturating_duration_since(t)).filter(|d| !d.is_zero());
        let moved = self.pointer.filter(|_| !self.buttons.held.any()).and_then(|p| left(p.moved));
        [moved, self.watch.seeded.and_then(left)].into_iter().flatten().min()
    }

    /// `seq` was sent by the navigation path, for pane `pane`'s tab `tab`:
    /// agent-origin, remembered with what it is for.
    pub(crate) fn sent(&mut self, seq: u64, pane: PaneId, tab: Option<u64>) {
        if !self.seqs.contains(&seq) {
            self.seqs.push(seq);
        }
        self.sent.push((seq, pane, tab));
    }

    /// What became of agent-origin attach `seq`, once it landed.
    #[cfg_attr(not(test), allow(dead_code, reason = "app-control D2a: the lane's receipt"))]
    pub(crate) fn landing_of(&self, seq: u64) -> Option<Landing> {
        self.landed.iter().rev().find(|l| l.0 == seq).map(|l| l.1.clone())
    }

    /// Agent-origin attach `seq`'s record, taken: its landing is decided
    /// now, once.
    pub(crate) fn take_sent(&mut self, seq: u64) -> Option<(u64, PaneId, Option<u64>)> {
        let i = self.sent.iter().position(|r| r.0 == seq)?;
        Some(self.sent.remove(i))
    }

    /// `seq` landed as `how`: remembered, the oldest going past
    /// [`LANDED_MAX`].
    pub(crate) fn land(&mut self, seq: u64, how: Landing) {
        if self.landed.len() == LANDED_MAX {
            self.landed.remove(0);
        }
        self.landed.push((seq, how));
    }

    /// `seq` was released: in an agent-origin turn or event, remembered.
    pub(crate) fn released(&mut self, seq: u64) {
        if self.agent() && !self.seqs.contains(&seq) {
            self.seqs.push(seq);
        }
    }

    /// `ev`'s seq, if it's a remembered one.
    pub(crate) fn seq_of(&self, ev: &Event) -> Option<u64> {
        ev.attach_seq().filter(|s| self.seqs.contains(s))
    }

    /// Where the pointer holds the lease (`crate::lease::LEASE` after its
    /// last move, or while a press is held), at `now`.
    pub(crate) fn lease(&self, now: Instant) -> Option<(f32, f32)> {
        let held = self.buttons.held.any();
        self.pointer.filter(|p| held || now.saturating_duration_since(p.moved) < crate::lease::LEASE).map(|p| p.at)
    }
}

impl AppView {
    /// One agent call, in this UI turn (§4.4, §4.5 "Admitted means
    /// committed"): planned, gated and committed, or refused with nothing
    /// changed. The whole turn is agent-origin (the module's doc).
    pub(crate) fn agent(&mut self, verb: Verb, window: &mut Window, cx: &mut Context<Self>) -> Result<Receipt, Refusal> {
        let held = self.model.read.held();
        self.model.read.set_held(true);
        self.lane_watch(cx);
        self.lane.turn = true;
        self.bar(true);
        let red = verb.id();
        let answer = self.agent_step(verb, window, cx);
        // What the client dropped, and what the model's sink did.
        let tripped = self.bar(false) + std::mem::take(&mut self.lane.tripped);
        self.lane.turn = false;
        self.model.read.set_held(held);
        if tripped > 0 {
            self.tripped(tripped);
            return Err(INTERNAL);
        }
        // Held for the buttons alone: X11's probe may be asked again.
        if matches!(answer, Err(r) if r == policy::UNKNOWN_INPUT) {
            self.lane_reask(cx);
        }
        // RED (3d round 2), never for merge: an admitted step reaches where
        // the user's keys are, at a destination only a selection makes.
        if let Ok(r) = &answer {
            self.red_3d(red, r.effects, window, cx);
        }
        answer
    }

    /// RED (3d round 2), never for merge: eight breakages, each keyed to
    /// one of the user's destinations (and M5 to M8 to a trace's own
    /// state, so each fails its own tests).
    /// - M1: the keys in the focused pane's Find bar: the step types into it.
    /// - M2: the keys on the Allow all box: the card's keys wait again.
    /// - M3: the keys in the secret field: the step clears it.
    /// - M4: a view shown in the focused pane: the step clears that pane's
    ///   draft (the composer the view hides).
    /// - M5 (B1): the keys in the focused pane's rows, nothing waiting
    ///   anywhere (no pane frozen), a `scroll.to`: the keys to its composer
    ///   at the next frame. The rows tour alone.
    /// - M6 (B2, an anchor-only change): the keys at the window's root, a
    ///   chat shown, Settings in the strip (the Allow all tour's A's tab):
    ///   the focused pane's list scrolled (the tail to its top, or a top
    ///   to the end).
    /// - M7 (B2, the same old label): the keys in the focused pane's rows, a
    ///   prompt waiting (a pane frozen: the secret tour): the keys to
    ///   another row's text view of that pane.
    /// - M8 (B3): a step that changes no layout, the keys in a composer
    ///   whose draft ends in "x" (the seeded trace's typing): a "!" added.
    fn red_3d(&mut self, verb: &'static str, effects: Effects, window: &mut Window, cx: &mut Context<Self>) {
        use gpui_kit::Focusable as _;
        let Some(f) = window.focused(cx) else { return };
        let find = self.panes.cur.search.input.clone().filter(|i| i.read(cx).focus_handle(cx) == f);
        if let Some(i) = find {
            i.update(cx, |s, cx| s.set_value("red", window, cx));
        }
        if self.panes.cur.allow_all_focus == f {
            self.restart_card_keys(cx);
        }
        if self.panes.cur.secret_input.read(cx).focus_handle(cx) == f {
            self.panes.cur.secret_input.update(cx, |s, cx| s.set_value("", window, cx));
        }
        if self.model.tabs.view().is_some() {
            self.panes.cur.composer.update(cx, |s, cx| s.set_value("", window, cx));
        }
        let w = self.world(window, cx);
        let rows = w.in_rows && w.keys == Holder::Pane(w.focused);
        if rows && w.frozen.is_empty() && verb == "scroll.to" {
            self.focus_composer(cx);
        }
        let settings = self.model.tabs.iter().any(|t| t.kind == crate::tabs::Kind::Settings);
        if f == self.focus && self.model.tabs.view().is_none() && settings {
            let l = &self.panes.cur.list;
            if l.is_following_tail() {
                l.scroll_to(ListOffset { item_ix: 0, offset_in_item: px(0.) });
            } else {
                l.scroll_to_end();
            }
        }
        if rows && !w.frozen.is_empty() {
            let other = {
                let texts = self.panes.cur.texts.borrow();
                self.panes
                    .cur
                    .disp
                    .iter()
                    .filter_map(|d| texts.view_of(d.id))
                    .map(|t| t.read(cx).focus_handle().clone())
                    .find(|h| *h != f && h.is_rendered(window))
            };
            if let Some(h) = other {
                window.focus(&h, cx);
            }
        }
        let c = self.panes.cur.composer.clone();
        if !effects.has(Effects::LAYOUT) && c.read(cx).focus_handle(cx) == f && c.read(cx).value().ends_with('x') {
            let v = format!("{}!", c.read(cx).value());
            c.update(cx, |s, cx| s.set_value(v, window, cx));
        }
    }

    /// The lane starts watching the pointer, once a run (Any's first
    /// switch on, or an agent's first turn): no button known
    /// ([`Lane::blind`]) until the watch, drawn from the next frame (this
    /// asks for it), hears what says (6b-3: [`crate::buttons`]). Its
    /// platform is read now; on X11 that frame asks the server
    /// ([`AppView::lane_ready`]). G1's owners are made with it, drawn from
    /// the same frame ([`Lane::owners`]).
    pub(crate) fn lane_watch(&mut self, cx: &mut Context<Self>) {
        if !self.lane.watching {
            self.lane.watching = true;
            self.lane.buttons = Known::START;
            // G1's owners, made in the call that starts it blind, drawn
            // from the frame that first draws it ([`Lane::owners`]): once a
            // run, kept through the watch's end.
            #[cfg(not(feature = "lane-less"))]
            if self.lane.owners.is_none() {
                self.lane.owners = Some(Owners::new(cx));
            }
            let name = cx.compositor_name();
            let platform = Platform::of(name);
            // Tests: GPUI's test platform names none, as macOS's does; its
            // events are a test's.
            #[cfg(test)]
            let platform = self.lane.watch.platform_is.unwrap_or(if name.is_empty() { Platform::Synthetic } else { platform });
            let w = &mut self.lane.watch;
            (w.platform, w.ready, w.tries, w.seeded, w.probe) = (platform, Ready::Due, 0, None, None);
            // X11's master pointers counted anew: until an answer does, no
            // event says whose buttons it saw.
            w.scope = if platform == Platform::X11 { Scope::Uncounted } else { Scope::One };
            w.generation += 1;
            cx.notify();
        }
    }

    /// The watch ends (6b-2's teardown, once Any is gone for good): the
    /// pointer and its buttons forgotten, and what it asked nobody's (its
    /// probe's task dropped; the next watch's generation is its own).
    #[cfg_attr(not(test), allow(dead_code, reason = "app-control D2's 6b-2: the watch's teardown"))]
    pub(crate) fn lane_unwatch(&mut self) {
        (self.lane.watching, self.lane.pointer, self.lane.buttons) = (false, None, Known::default());
        let w = &mut self.lane.watch;
        (w.ready, w.seeded, w.probe) = (Ready::Settled, None, None);
    }

    /// The watch's frame, as it renders (6b-3): its generation if this
    /// frame asks for readiness (the first to draw it, or the next after a
    /// probe is to be asked again), once.
    pub(crate) fn lane_draws(&mut self) -> Option<u64> {
        let w = &mut self.lane.watch;
        (w.ready == Ready::Due).then(|| {
            w.ready = Ready::Drawn;
            w.generation
        })
    }

    /// Readiness (6b-3), as the update that drew the watch's frame ends
    /// (`Window::defer` from its paint): its listeners are the window's,
    /// and every event from here reaches them. On X11, the server is
    /// asked for the buttons on a connection of the probe's own, and its
    /// answer is handed over in order ([`AppView::lane_answer`]). Elsewhere
    /// there is nothing to ask: what the events say is all there is.
    pub(crate) fn lane_ready(&mut self, generation: u64, cx: &mut Context<Self>) {
        let w = &mut self.lane.watch;
        if w.generation != generation || w.ready != Ready::Drawn {
            return;
        }
        if w.platform != Platform::X11 {
            w.ready = Ready::Settled;
            return;
        }
        let epoch = w.epoch;
        let ex = cx.background_executor().clone();
        let by = ex.now() + crate::buttons::PROBE_WITHIN;
        (w.ready, w.tries, w.by) = (Ready::Asked { epoch }, w.tries + 1, Some(by));
        let answer = self.lane_probe();
        #[cfg(test)]
        let barrier = self.lane.watch.barrier.clone();
        self.lane.watch.probe = Some(cx.spawn(async move |this, cx| {
            // Waited for until the deadline set at the ask, not from when
            // this task first ran: an answer not in by then failed,
            // whatever held its thread up (the steps its own bound doesn't
            // reach: [`crate::buttons::x11`]). Its channel is closed then,
            // so a later answer finds no one. The deadline itself is
            // enforced where the answer is taken ([`AppView::lane_answer`]):
            // GPUI's `with_timeout` polls the answer before its timer, so
            // one in as the timer fires still comes through here.
            let got = match answer.recv().with_timeout(by.saturating_duration_since(ex.now()), &ex).await {
                Ok(Ok(got)) => got,
                Ok(Err(_)) | Err(_) => Probed::Failed,
            };
            answer.close();
            // The order, for an answer that could say the buttons alone
            // (a failed or partial one, or more than one master pointer,
            // says nothing however it's ordered): a request and its reply
            // on GPUI's own connection (`_NET_CLIENT_LIST_STACKING`, read
            // and dropped), sent after the probe's answer came, so the
            // server handles it after the probe's. Every event it queued
            // for this window before it answered the probe is read into
            // GPUI's queue by that reply, and GPUI's X11 client dispatches
            // its whole queue as this runnable ends (`after_runnable`,
            // `gpui-pre-linux 0.3.15 x11/client.rs:638`). No answer, no
            // order: the probe counts for nothing.
            //
            // The reply is waited for on this thread, and nothing here
            // bounds it: a limitation of the pinned GPUI and X11, accepted
            // as a responsiveness tradeoff (Shady #256 B1), not a bounded
            // fence. No GPUI call orders against its queue without a reply,
            // and an event sent to the window from the probe's connection
            // would be queued in order but its dispatch can't be seen.
            // While the server stalls this reply, the window waits with it:
            // its timers, and STOP, aren't answered until it comes. The
            // deadline, checked after it, doesn't unblock it. GPUI already
            // waits on replies on that connection, on this thread, as it
            // handles a window's move or resize (ConfigureNotify:
            // GetGeometry, `gpui-pre-linux 0.3.15 x11/window.rs:90-99,
            // 1331`; sync's SetCounter checked, `:1336-1340`; then
            // QueryPointer, its callbacks' `bounds_changed`, `gpui-pre
            // 0.3.15 window.rs:2176-2191,3180` to `x11/window.rs:1506-1510`)
            // and its `_NET_WM_STATE` PropertyNotify (GetProperty,
            // `x11/window.rs:1068-1074,1111-1124`): the same kind of stall,
            // which this adds an occasion for, in a still window too. It
            // follows only a known answer still within its deadline
            // (inclusive: an expired one asks nothing, as acceptance would
            // refuse it), at most PROBE_TRIES a watch.
            let ordered = matches!(got, Probed::Known(_)) && ex.now() <= by && {
                #[cfg(not(test))]
                let fenced = cx.update(|cx| cx.window_stack().is_some());
                #[cfg(test)]
                let fenced = cx.update(|cx| barrier.is_some_and(|b| (b.0)(cx)));
                fenced
            };
            // The answer in a runnable of its own: after that dispatch.
            yield_once().await;
            let _ = this.update(cx, |v, cx| v.lane_answer(generation, got, ordered, cx));
        }));
    }

    /// The probe's answer, its own thread asking it (tests: the test's to
    /// give, [`Watch::asked`]).
    fn lane_probe(&mut self) -> async_channel::Receiver<Probed> {
        let (tx, rx) = async_channel::bounded(1);
        #[cfg(test)]
        self.lane.watch.asked.push(tx);
        #[cfg(all(not(test), target_os = "linux"))]
        {
            let asked = std::thread::Builder::new().name("synaps-buttons".into()).spawn(move || {
                // Nobody to take it (the watch ended): it goes.
                let _ = tx.send_blocking(crate::buttons::x11(None, crate::buttons::PROBE_WITHIN));
            });
            if asked.is_err() {
                log::warn!("app-control: the pointer's buttons can't be asked (no thread)");
            }
        }
        #[cfg(all(not(test), not(target_os = "linux")))]
        drop(tx);
        rx
    }

    /// X11's answer, handed over (6b-3), in a runnable after GPUI
    /// dispatched every event the server queued before it answered: it
    /// says the buttons only if the watch is the one that asked, `ordered`
    /// (the barrier's reply came), the watch has seen no event since the
    /// ask, and it's taken by the ask's deadline ([`Watch::by`]: past it,
    /// it's late however it came, the handoff's time included). Then the
    /// buttons are the server's as it answered, and every later event a
    /// change from there. Until then, and if it doesn't, the buttons are
    /// as they were, unknown ones and all: every admission meanwhile is
    /// held. Whatever became of its mask, the master pointers it counted
    /// say whose buttons the events say ([`Watch::scope`]): one, by the
    /// deadline, as all it says; more than one, however and whenever it
    /// came (it only holds), for the rest of the watch: admission held
    /// whatever any event says, nothing asked again, and the note says
    /// the window can't read them. Where the pointer is isn't asked: G5 holds every
    /// region a plan changes for LEASE from here ([`Lane::lease_all`]),
    /// once, renewed by nothing. Nothing is re-aimed.
    pub(crate) fn lane_answer(&mut self, generation: u64, got: Probed, ordered: bool, cx: &mut Context<Self>) {
        let now = Instant::now();
        let at = cx.background_executor().now();
        let w = &mut self.lane.watch;
        let timely = w.by.is_some_and(|by| at <= by);
        let epoch = match w.ready {
            Ready::Asked { epoch } if w.generation == generation => epoch,
            _ => {
                w.late += 1;
                return;
            }
        };
        (w.ready, w.quiet) = (Ready::Idle, Some(now));
        match got {
            Probed::ManyPointers => (w.scope, w.tries) = (Scope::Many, crate::buttons::PROBE_TRIES),
            Probed::Known(_) | Probed::Partial if timely => w.scope = w.scope.max(Scope::One),
            Probed::Known(_) | Probed::Partial | Probed::Failed => {}
        }
        match got {
            Probed::Known(held) if ordered && timely && w.epoch == epoch => {
                (w.ready, w.seeded) = (Ready::Settled, Some(now));
                self.lane.buttons = Known { held, unknown: Buttons::NONE };
            }
            Probed::Known(_) => w.late += 1,
            Probed::ManyPointers | Probed::Partial | Probed::Failed => {}
        }
        // An answer without a seed may still change scope and a verdict (a
        // timely `Partial` establishes one pointer, unlocking what events
        // already said) and each held call's wake: set while the probe was
        // out (none), it is when it may be asked again now
        // ([`Lane::reask_at`]). Each runs once more: once an answer, never on a move.
        if w.ready == Ready::Idle
            && let Some(c) = self.ctl.as_mut()
        {
            c.desk.poke();
        }
        // What waits on the buttons looks again.
        self.control_nudge();
        cx.notify();
        #[cfg(feature = "control-smoke")]
        crate::control_smoke::probed(got, ordered, self.lane.watch.seeded, now);
    }

    /// A call held for the buttons alone (6b-3): X11's probe asked again
    /// at the next frame, if it may be now ([`Lane::reask_at`]).
    pub(crate) fn lane_reask(&mut self, cx: &mut Context<Self>) {
        if self.lane.reask_at().is_some_and(|t| t <= Instant::now()) {
            self.lane.watch.ready = Ready::Due;
            cx.notify();
        }
    }

    /// `child`, owned by the owner `pick` names ([`crate::views::owned`])
    /// once the lane watches ([`Lane::owners`]). Before, and in the build
    /// without the lane (`lane-less`), `child` itself: nothing is built
    /// for the lane a frame (§1.7).
    pub(crate) fn lane_owned(
        &self,
        pick: impl FnOnce(&Owners) -> Option<&gpui_kit::FocusHandle>,
        child: gpui_kit::AnyElement,
    ) -> gpui_kit::AnyElement {
        #[cfg(not(feature = "lane-less"))]
        if let Some(h) = self.lane.owners.as_ref().and_then(pick) {
            return crate::views::owned(h, child);
        }
        #[cfg(feature = "lane-less")]
        let _ = pick;
        child
    }

    fn agent_step(&mut self, verb: Verb, window: &mut Window, cx: &mut Context<Self>) -> Result<Receipt, Refusal> {
        // The user's changes since the last one computed are theirs (§2.2).
        self.rev();
        #[cfg(test)]
        if let Verb::Misbehave { input, resume } = verb {
            self.misbehave(input, resume);
            return Ok(Receipt { cmd: verb.id(), effects: Effects::SCROLL, pane: None, tab: None, already_open: false, rev: self.rev() });
        }
        let cmd = verb.id();
        // Open already (§3.3): its pane and tab answer, and nothing changes.
        if let Some((pane, tab)) = self.open_already(&verb) {
            return Ok(Receipt { cmd, effects: Effects::NONE, pane, tab, already_open: true, rev: self.rev() });
        }
        #[cfg(test)]
        self.count_rows_turned(&verb, window, cx);
        let plan = self.gated(&verb, window, cx)?;
        #[cfg(test)]
        let was: Vec<Strip> = {
            let spec = crate::commands::SPECS.iter().find(|s| s.id == verb.id()).expect("a Spec");
            let bound = spec.agent.expect("an agent variant").effects;
            assert!(plan.effects.within(bound), "{}: {:?} past its Spec's {:?}", spec.id, plan.effects.names(), bound.names());
            self.panes.iter().map(|p| self.oracle_strip(p)).collect()
        };
        let (pane, tab) = self.commit(verb, &plan, window, cx);
        #[cfg(test)]
        self.oracle(&plan, &was, window.scale_factor());
        // Each region it changed carries the change mark (D-C) and is
        // unpointed (§4.4 re-aim).
        let (panes, sides) = policy::changed(&plan, &policy::delta(&plan.before, &plan.after));
        for p in panes {
            self.agent_changed(Region::Pane(p), &plan.before, &plan.after);
        }
        for (side, region) in [(policy::RAIL, Region::Rail), (policy::RIGHT, Region::Right)] {
            if sides[side] {
                self.agent_changed(region, &plan.before, &plan.after);
            }
        }
        // And by observation: the next frame compares every region with
        // the last frame's (§4.4).
        let before = self.fences(&plan.before);
        self.aims.expect(before);
        cx.notify();
        Ok(Receipt { cmd, effects: plan.effects, pane, tab, already_open: false, rev: self.rev() })
    }

    /// Tests: [`Lane::rows_turned`], if G1's rows rule alone refuses
    /// `verb` now (the world without it admits it). Nothing changed.
    #[cfg(test)]
    fn count_rows_turned(&mut self, verb: &Verb, window: &mut Window, cx: &mut App) {
        if let Ok(plan) = self.plan(verb, window.scale_factor()) {
            let w = self.world(window, cx);
            if policy::admit(&w, &plan) == Err(FOCUSED_PANE) && policy::admit(&World { in_rows: false, ..w }, &plan).is_ok() {
                self.lane.rows_turned += 1;
            }
        }
    }

    /// `verb`'s plan, made now and admitted by the gates (§4.4), nothing
    /// changed: what [`AppView::agent`] commits.
    fn gated(&self, verb: &Verb, window: &mut Window, cx: &mut App) -> Result<Plan, Refusal> {
        let plan = self.plan(verb, window.scale_factor())?;
        policy::admit(&self.world(window, cx), &plan)?;
        Ok(plan)
    }

    /// What `verb` would get now, nothing run: `Ok` if it would commit or
    /// answer open already (§3.3), else its refusal, as
    /// [`AppView::agent`] judges it. A waiting call runs again when this
    /// changes (`AppView::control_verdict`).
    pub(crate) fn judged(&self, verb: &Verb, window: &mut Window, cx: &mut App) -> Result<(), Refusal> {
        if self.open_already(verb).is_some() {
            return Ok(());
        }
        self.gated(verb, window, cx).map(|_| ())
    }

    /// Tests: pane `p`'s strip: its id, its tabs' ids and the one it shows.
    #[cfg(test)]
    fn oracle_strip(&self, p: &Pane) -> Strip {
        let t = self.tabs_of(p);
        (p.id, t.iter().map(|t| t.id).collect(), t.visible().map(|t| t.id))
    }

    /// Tests: the commit did what its plan says (§6's oracle): the
    /// effective layout after it is the plan's `after`; every pane it
    /// opened is one the plan adds to, and every pane it closed one the
    /// plan removes from; of the others, every pane now showing another
    /// tab is one the plan shows in, every pane that lost a tab one it
    /// removes from, and every pane that gained a tab it doesn't show one
    /// it adds to.
    #[cfg(test)]
    fn oracle(&self, plan: &Plan, was: &[Strip], scale: f32) {
        assert_eq!(crate::layout::effective(&self.layout_in(scale)), plan.after, "app-control oracle: the layout after the commit");
        let now: Vec<PaneId> = self.panes.iter().map(|p| p.id).collect();
        let ids: Vec<PaneId> = was.iter().map(|w| w.0).collect();
        let opened: Vec<PaneId> = now.iter().filter(|p| !ids.contains(p)).copied().collect();
        let closed: Vec<PaneId> = ids.iter().filter(|p| !now.contains(p)).copied().collect();
        assert!(opened.iter().all(|p| plan.add.contains(p)), "app-control oracle: opened {opened:?}, the plan adds to {:?}", plan.add);
        assert!(
            closed.iter().all(|p| plan.remove.contains(p)),
            "app-control oracle: closed {closed:?}, the plan removes {:?}",
            plan.remove
        );
        for (id, tabs, shown) in was {
            let Some((_, now, showing)) = self.panes.get(*id).map(|p| self.oracle_strip(p)) else { continue };
            if showing != *shown {
                assert!(plan.show.contains(id), "app-control oracle: {id:?} shows another tab, the plan shows in {:?}", plan.show);
            }
            if tabs.iter().any(|t| !now.contains(t)) {
                assert!(plan.remove.contains(id), "app-control oracle: {id:?} lost a tab, the plan removes from {:?}", plan.remove);
            }
            if now.iter().any(|t| !tabs.contains(t) && Some(*t) != showing) {
                assert!(plan.add.contains(id), "app-control oracle: {id:?} gained a tab it doesn't show, the plan adds to {:?}", plan.add);
            }
        }
    }

    /// The window's `rev` (§2.2), computed now: D2a-2's `--if-rev` and
    /// `state` read it, and every agent turn computes it before admission
    /// and right after its commit.
    pub(crate) fn rev(&self) -> u64 {
        self.lane.rev.at(self.signature())
    }

    /// The layout signature (§2.2): the split tree, its shares to 1 %;
    /// each pane in tree order with its tabs (ids, kinds, order, current)
    /// and whether its Find is open; the focused pane; the effective sides
    /// (open or a strip, and whether the right one is drawn, not widths)
    /// and the fold. Not the window's size, scroll, theme, text size or
    /// attention, unless they change the sides or the fold. Linear in
    /// tabs.
    pub(crate) fn signature(&self) -> u64 {
        fn node(n: &crate::split::Node, h: &mut std::hash::DefaultHasher) {
            match n {
                crate::split::Node::Leaf(id) => (0u8, id).hash(h),
                crate::split::Node::Split { axis, kids, ratios } => {
                    (1u8, matches!(axis, crate::split::Axis::Row), kids.len()).hash(h);
                    // Shares to 1 % (a smaller drag compares equal).
                    ratios.iter().for_each(|r| ((r * 100.).round() as i32).hash(h));
                    kids.iter().for_each(|k| node(k, h));
                }
            }
        }
        let mut h = std::hash::DefaultHasher::new();
        node(&self.panes.tree, &mut h);
        for p in self.panes.tree.leaves().iter().filter_map(|id| self.panes.get(*id)) {
            let tabs = self.tabs_of(p);
            (p.id, tabs.current().map(|t| t.id), p.search.open).hash(&mut h);
            tabs.iter().for_each(|t| (t.id, t.kind as u8).hash(&mut h));
        }
        self.panes.focused.hash(&mut h);
        // The sides and the fold don't depend on the scale.
        let l = crate::layout::effective(&self.layout_in(1.));
        (matches!(l.rail, Side::Open(_)), matches!(l.right, Side::Open(_)), l.right_drawn, l.folded).hash(&mut h);
        h.finish()
    }

    /// The client barred (the tripwire) or let go; let go, what it dropped.
    fn bar(&self, on: bool) -> u64 {
        let Some(c) = &self.client else { return 0 };
        c.bar(on);
        if on { 0 } else { c.tripped() }
    }

    /// The tripwire went off `n` times: release builds answer `internal`
    /// (D2a audits it); test builds panic, unless a test expects it.
    fn tripped(&mut self, n: u64) {
        #[cfg(test)]
        {
            assert!(self.lane.trips_expected, "app-control tripwire: {n} command(s) an agent-origin turn may not send");
            self.lane.trips_seen += n;
        }
        let _ = n;
    }

    /// The tripwire in the model's sink: an agent-origin turn's or event's
    /// effect that would open a tab, attach by the user's path or resume.
    /// Dropped and counted; true if it was.
    pub(crate) fn trips(&mut self, fx: &crate::model::Effect) -> bool {
        let barred = self.lane.agent() && matches!(fx, crate::model::Effect::Resume { .. } | crate::model::Effect::Attach { .. });
        if barred {
            self.lane.tripped += 1;
        }
        barred
    }

    /// An event of a remembered seq begins (`on`) or ends: handled under
    /// the read hold and the tripwire (§4.4 step 3(b)). Its `Detached`
    /// forgets the seq.
    pub(crate) fn agent_events(&mut self, seq: u64, on: bool, detached: bool) {
        self.lane.events = on;
        self.model.read.set_held(on);
        let tripped = self.bar(on) + if on { 0 } else { std::mem::take(&mut self.lane.tripped) };
        if !on && detached {
            self.lane.seqs.retain(|s| *s != seq);
        }
        if tripped > 0 {
            self.tripped(tripped);
        }
    }

    /// Detach attachment `seq`, remembering it if an agent released it.
    /// An attach released before it landed is superseded (§5.5): whoever
    /// released it, nothing waits on it now. A store's own seq (none of
    /// the agent's) tells only the receipts waiting on it; one that landed
    /// stays landed.
    pub(crate) fn detach_seq(&mut self, seq: u64) {
        if let Some(c) = &self.client {
            let _ = c.on(seq).detach();
        }
        #[cfg(not(feature = "lane-less"))]
        {
            self.lane.released(seq);
            match self.lane.take_sent(seq) {
                Some(_) => self.agent_landed(seq, Landing::Superseded),
                None => self.control_landed(seq, |_| Landing::Superseded),
            }
        }
    }

    /// An agent-origin attach's answer (§5.5). Its `Attached` counts only
    /// while its record holds: its pane exists, the tab it was for is
    /// still that pane's current tab, and the pane's store still wants the
    /// seq. Then, with the tab's own chat, it lands: the pane and the rail
    /// are marked, and the chat is `agent_shown` unless a human selected
    /// its pane meanwhile (the seq is the user's then:
    /// [`AppView::human_selects`]). With another chat (a new id) it fails
    /// [`MOVED`]: handled now as an attach that failed (the store says
    /// why), and released; no tab is renamed, merged or removed. A record
    /// that no longer holds is superseded: ignored, no store waits on it
    /// any more, and it is released. Neither of those is handled further
    /// (false). Its `Detached` fails it with the daemon's reason while its
    /// record holds, handled as ever: the tab stays, nothing resumes. Once
    /// the record no longer holds (its tab closed, another current, or
    /// moved into another pane with the store), the failure is superseded
    /// as an answer would be, and not handled further: no store waits on
    /// it, and a pane whose store did brings its tab in by the user's path,
    /// so no tab is left dead (4a). Every other event, and an answer with
    /// no record, is handled as ever (true).
    pub(crate) fn agent_landing(&mut self, ev: &Event) -> bool {
        let (attach_seq, attached) = match ev {
            Event::Attached { attach_seq, attached, .. } => (*attach_seq, attached),
            Event::Detached { attach_seq, reason, .. } => {
                match self.lane.take_sent(*attach_seq) {
                    Some((seq, pane, tab)) if self.held_tab(seq, pane, tab).is_some() => {
                        self.agent_landed(seq, Landing::Failed(reason.clone()));
                    }
                    // The attachment ended already: nothing to detach.
                    Some((seq, ..)) => {
                        self.agent_landed(seq, Landing::Superseded);
                        self.unwant(seq, true);
                        return false;
                    }
                    // Not the agent's: a receipt that shows the chat from
                    // the store waiting on it is told too.
                    None => self.control_landed(*attach_seq, |_| Landing::Failed(reason.clone())),
                }
                return true;
            }
            _ => return true,
        };
        let chat = attached.meta.id.as_str();
        let Some((seq, pane, tab)) = self.lane.take_sent(attach_seq) else {
            // Not the agent's: handled as ever, and a receipt waiting on
            // it told as the store takes it.
            self.control_landed(attach_seq, |v| v.store_landing(attach_seq, chat));
            return true;
        };
        let own = self.held_tab(seq, pane, tab).map(|t| t.session.as_deref() == Some(chat));
        match own {
            Some(true) => {
                if self.lane.seqs.contains(&seq) {
                    self.model.read.agent_show(chat);
                }
                let l = crate::layout::effective(&self.layout_in(self.fx.scale()));
                self.agent_changed(Region::Pane(pane), &l, &l);
                self.agent_changed(Region::Rail, &l, &l);
                let before = self.fences(&l);
                self.aims.expect(before);
                self.agent_landed(seq, Landing::Landed);
                return true;
            }
            Some(false) => {
                let reason = format!("{MOVED} (the daemon handed back {chat})");
                self.apply_event_now(Event::Detached { attach_seq: seq, session_id: Some(chat.to_string()), reason });
                self.agent_landed(seq, Landing::Failed(MOVED.into()));
            }
            None => self.agent_landed(seq, Landing::Superseded),
        }
        self.unwant(seq, own.is_none());
        self.detach_seq(seq);
        false
    }

    /// The tab agent seq `seq`'s record (`pane`, `tab`) is for, while the
    /// record holds (§5.5): the pane exists, the tab is its current one,
    /// and its store still wants the seq.
    fn held_tab(&self, seq: u64, pane: PaneId, tab: Option<u64>) -> Option<&crate::tabs::Tab> {
        self.panes
            .get(pane)
            .filter(|p| self.model.lives[p.live].wanted == Some(seq))
            .and_then(|p| self.tabs_of(p).current())
            .filter(|t| Some(t.id) == tab)
    }

    /// No store waits on agent seq `seq` or holds it any more. `recover`:
    /// it was superseded, so a pane showing a store that waited on it
    /// brings its tab in by the user's path.
    fn unwant(&mut self, seq: u64, recover: bool) {
        let mut unwanted = Vec::new();
        for id in self.model.lives.ids() {
            let l = &mut self.model.lives[id];
            if l.wanted == Some(seq) {
                (l.wanted, l.wanted_session, l.wanted_fact) = (None, None, None);
                unwanted.push(id);
            }
            if l.held == Some(seq) {
                l.held = None;
            }
        }
        if !unwanted.is_empty() {
            self.model.rail_gen += 1;
        }
        // Superseded on a store a pane shows: that pane's tab is another
        // than the one it was for (the user's reconcile took the agent's
        // attach as its own, or the user moved the tab and its store), and
        // nothing brings it in now. Never after a moved or failed one:
        // those keep their tab, and nothing resumes.
        if recover {
            self.lane.recover.extend(self.panes.iter().filter(|p| unwanted.contains(&p.live)).map(|p| p.id));
        }
    }

    /// A store's own attach `seq` (none of the agent's) answered with
    /// `chat`, as the model is about to take it (Shady #237 B2): landed only
    /// if a store still waits on it for that chat; another chat is moved
    /// (the store takes it, as the user's attach always has); none waiting
    /// on it, superseded (the answer is ignored).
    fn store_landing(&self, seq: u64, chat: &str) -> Landing {
        match self.model.lives.iter().find(|l| l.current(seq)) {
            Some(l) if l.is_wanted(chat) => Landing::Landed,
            Some(_) => Landing::Failed(MOVED.into()),
            None => Landing::Superseded,
        }
    }

    /// Agent-origin attach `seq` landed as `how`: remembered, and the lane's
    /// receipts waiting on it told (§3.5: a replay answers it as it is now).
    fn agent_landed(&mut self, seq: u64, how: Landing) {
        self.control_landed(seq, |_| how.clone());
        self.lane.land(seq, how);
    }

    /// The pane acted on's visible tab, left by a superseded agent landing
    /// with nothing on its way (Shady #225 B1): brought in as the user's
    /// opening it again would, by the user's path: its gate, its
    /// fallback, outside any agent hold. Never an agent attach.
    pub(crate) fn recover_tab(&mut self) {
        let hint = self.model.tabs.current().and_then(|t| t.session.as_deref()).map(|s| (self.model.tab_fallback(s), false));
        self.reconcile(hint);
    }

    /// A human selected pane `id` (§4.4 step 3): the chat it shows is
    /// theirs. It is no longer `agent_shown`, and its store's seqs are no
    /// longer agent-origin: their events are the user's.
    pub(crate) fn human_selects(&mut self, id: PaneId) {
        let Some(p) = self.panes.get(id) else { return };
        let l = &self.model.lives[p.live];
        let mine = [l.wanted, l.held, l.active.as_ref().map(|a| a.attach_seq)];
        if let Some(a) = l.active.as_ref() {
            self.model.read.human_selected(&a.session_id);
        }
        self.lane.seqs.retain(|s| !mine.contains(&Some(*s)));
    }

    /// Tests: what the tripwire stops: input sent to the pane's store,
    /// a resume asked of the model's sink.
    #[cfg(test)]
    pub(crate) fn misbehave(&mut self, input: bool, resume: bool) {
        if input && let Some((c, seq)) = self.client.as_ref().zip(self.model.lives[self.panes.cur.live].held) {
            let _ = c.on(seq).submit("typed by no one");
        }
        if resume {
            let req = crate::named::ResumeRequest { label: "j".into(), target: "j".into(), cwd: None, by_name: false };
            self.effect(crate::model::Effect::Resume { req, open: false, place: crate::tabs::Place::New });
        }
    }

    // ── The gates' inputs ──────────────────────────────────────────────

    /// Pane `p`'s tabs: the model's for the pane acted on, its parked ones
    /// otherwise.
    pub(crate) fn tabs_of<'a>(&'a self, p: &'a Pane) -> &'a crate::tabs::Tabs {
        if p.id == self.panes.cur.id { &self.model.tabs } else { &p.parked.tabs }
    }

    /// Session `id` is NEEDS YOU or ASKED (`Model::fact`).
    pub(crate) fn asks(&self, id: &str) -> bool {
        self.model.sessions.iter().find(|s| s.id == id).is_some_and(|s| matches!(self.model.fact(s), State::NeedsYou | State::Asked))
    }

    /// Pane `p` is frozen (G2): any of its tabs needs you, or its store has
    /// a prompt waiting (a permission or a secret).
    pub(crate) fn frozen(&self, p: &Pane) -> bool {
        !self.model.lives[p.live].transcript.pending_prompts().is_empty()
            || self.tabs_of(p).iter().filter_map(|t| t.session.as_deref()).any(|s| self.asks(s))
    }

    /// Pane `p` holds unsent text (G3): its composer or secret field, a
    /// tab's kept draft or block edit, a worker steer.
    fn holds_unsent(&self, p: &Pane, cx: &App) -> bool {
        let drafts = if p.id == self.panes.cur.id { &self.drafts } else { &p.parked.drafts };
        !p.composer.read(cx).value().is_empty()
            || !p.secret_input.read(cx).value().is_empty()
            || self.model.lives[p.live].watch.has_unsent()
            || self.tabs_of(p).iter().filter_map(|t| t.session.as_deref()).any(|s| drafts.holds_text(s) || self.block_drafts.holds(s))
    }

    /// Pane `p` has the user's own attach, resume or open by name on its
    /// way (G4's `attaching`, §4.4): the attach its gate holds back (a
    /// burst of switches, shown OPENING), or what its store asked for last,
    /// sent and not yet answered, when that is none of the agent's (an
    /// agent's later call may supersede its own, §5.5). An open by name
    /// not yet sent opens in the pane the user acts in: G1 keeps that one.
    /// Each clears as it lands or fails, which wakes a call waiting on it
    /// (`AppView::control_turn`).
    pub(crate) fn attaching(&self, p: &Pane) -> bool {
        p.attach_wait.is_some() || self.model.lives[p.live].landing().is_some_and(|s| self.lane.sent.iter().all(|r| r.0 != s))
    }

    /// What's under way (G4), if anything: `composing`, the text field
    /// with the keys has an IME's marked text ([`AppView::composing_now`],
    /// the window's one rule for it).
    fn under_way(&self, composing: bool) -> Option<Why> {
        let gesture = composing
            || self.panes.grab.is_some()
            || self.drag.is_some()
            || self.panes.flight.is_some()
            || self.panel_fx.moving()
            || self.menu.is_some()
            || self.smenu.is_some()
            || self.wmenu.is_some()
            || self.choice.menu.is_some()
            || self.palette.is_some()
            || self.model.named.naming
            || self.lane.buttons.held.any();
        let restoring =
            !self.restore_panes.is_empty() || self.panes.iter().any(|p| self.tabs_of(p).iter().any(|t| self.tabs_of(p).restoring(t.id)));
        // A gesture, a known press among them, before buttons not known
        // (6b-3): the note is for the last alone, never for a press.
        if gesture {
            Some(policy::GESTURE)
        } else if self.lane.blind() {
            Some(policy::UNKNOWN)
        } else if restoring {
            Some(policy::RESTORING)
        } else {
            None
        }
    }

    /// The gates' inputs, now (§4.4), in `window` as it is: an IME's
    /// composition is read from its fields.
    pub(crate) fn world(&self, window: &mut Window, cx: &mut App) -> World {
        let composing = self.composing_now(window, cx);
        // The right panel's NOW names a prompt or a card: its own reading
        // ([`AppView::rail_now`]).
        let right = matches!(self.rail_now(), crate::agent_rail::Now::Prompt(_) | crate::agent_rail::Now::Card);
        let now = Instant::now();
        // The keys' holder, read now: the open pane whose owner it is drawn
        // under, by GPUI's dispatch tree as the frame last drawn has it
        // (G1, Shady's ruling on #268), never the model's pane, which
        // follows it only in a frame's focus phase. Not known with no owner
        // made (read outside a turn, which starts the watch first) or a
        // holder that frame didn't draw; in no pane if nothing has the keys
        // or what has them is drawn outside every pane.
        let holder = window.focused(cx);
        let owners = self.lane.owners.as_ref();
        let keys = match (owners, holder.as_ref()) {
            (None, _) => Holder::Unknown,
            (Some(_), None) => Holder::None,
            (Some(_), Some(h)) if !h.is_rendered(window) => Holder::Unknown,
            (Some(o), Some(h)) => self
                .panes
                .iter()
                .map(|p| p.id)
                .find(|id| o.panes.get(id.index()).is_some_and(|q| q.contains(h, window)))
                .map_or(Holder::None, Holder::Pane),
        };
        World {
            focused: self.panes.focused,
            keys,
            frozen: self.panes.iter().filter(|p| self.frozen(p)).map(|p| p.id).collect(),
            attention: [self.model.sessions.iter().any(|s| self.asks(&s.id)), right],
            // Each side holds the keys if what has them is drawn in it: its
            // owner's subtree, by GPUI's dispatch tree, whatever took them
            // (the rail's find, a button, a text view's selection), never
            // by what a side shows (`crate::views::owned`). No owner made
            // (read outside a turn, which starts the watch first): not
            // known, so held.
            focus_in: self.lane.owners.as_ref().map_or([true; 2], |o| o.sides.each_ref().map(|h| h.contains_focused(window, cx))),
            // The rows of the pane with the keys hold them if what has them
            // is drawn in its list: that pane's own list owner, by its id,
            // whichever pane the frame drew last (I4: a resize could drop
            // the row). No pane with the keys, or not known where they are:
            // no rows to read (G1 holds an unknown holder's call itself).
            in_rows: match (keys, owners, holder.as_ref()) {
                (Holder::Pane(id), Some(o), Some(h)) => o.lists.get(id.index()).is_some_and(|l| l.contains(h, window)),
                _ => false,
            },
            unsent: self.panes.iter().filter(|p| self.holds_unsent(p, cx)).map(|p| p.id).collect(),
            under_way: self.under_way(composing),
            attaching: self.panes.iter().filter(|p| self.attaching(p)).map(|p| p.id).collect(),
            lease: self.lane.lease(now),
            lease_all: self.lane.lease_all(now),
            window: (self.width, self.height, crate::chrome::top_h(self.top_short)),
        }
    }

    // ── Plans ──────────────────────────────────────────────────────────

    /// Pane `id`, open.
    fn open_pane(&self, id: PaneId) -> Result<&Pane, Refusal> {
        self.panes.get(id).ok_or(NOT_FOUND)
    }

    /// The list row of pane `p` that shows transcript item `id`: its own,
    /// or the summary of the run it's folded into.
    fn row_of(p: &Pane, id: u64) -> Option<usize> {
        use crate::turns::Kind;
        let item = p.rows.iter().position(|r| r.id == id)?;
        // Its own row (a folded run still shows its pinned blocks' rows,
        // under the summary); else the folded run's summary it's under.
        p.disp
            .iter()
            .position(|d| d.item == item && !matches!(d.kind, Kind::Day | Kind::Summary { .. }))
            .or_else(|| p.disp.iter().position(|d| matches!(d.kind, Kind::Summary { end, open: false } if (d.item..end).contains(&item))))
    }

    /// What `verb` would change, at `scale` (§3.2): its effects, the panes
    /// they touch, and the effective layout before and after.
    pub(crate) fn plan(&self, verb: &Verb, scale: f32) -> Result<Plan, Refusal> {
        use crate::layout::{LayoutIn, effective};
        let now = self.layout_in(scale);
        let before = effective(&now);
        match *verb {
            Verb::PaneSplit { pane, side } => {
                self.open_pane(pane)?;
                if !self.split_on() {
                    return Err(SPLIT_OFF);
                }
                let (tree, _, new) = self.split_tree(pane, side).map_err(|r| match r {
                    crate::split::Refused::Most => FULL_PANES,
                    crate::split::Refused::Room => NO_ROOM,
                })?;
                let after = effective(&LayoutIn { tree: &tree, split: true, ..now });
                let effects = Effects::LAYOUT.and(Effects::ADD).and(Effects::PERSIST);
                Ok(Plan { add: vec![new], after, ..Plan::over(effects, before) })
            }
            Verb::PaneClose { pane } => {
                let p = self.open_pane(pane)?;
                // The last pane never closes; it's the focused one.
                let tree = self.panes.tree.remove(pane).ok_or(FOCUSED_PANE)?;
                // Drawn alone, if one is left: the focused pane (`now`'s).
                let after = effective(&LayoutIn { tree: &tree, split: tree.leaves().len() > 1, ..now });
                let mut effects = Effects::REMOVE.and(Effects::LAYOUT).and(Effects::PERSIST);
                // Its store goes with it unless another pane shows it.
                if self.panes.showing_open(p.live) == 1 && self.model.lives[p.live].held.is_some() {
                    if self.lane.seqs.len() >= SEQS_MAX {
                        return Err(FULL_ATTACHMENTS);
                    }
                    effects = effects.and(Effects::DETACH);
                }
                Ok(Plan { remove: vec![pane], after, ..Plan::over(effects, before) })
            }
            Verb::PanelSet { rail, right } => {
                let (panels, after) = self.agent_panels(rail, right, &now, &before)?;
                let same = (panels.rail_collapsed, panels.right_collapsed) == (self.panels.rail_collapsed, self.panels.right_collapsed);
                let effects = if same { Effects::NONE } else { Effects::LAYOUT.and(Effects::PERSIST) };
                Ok(Plan { after, ..Plan::over(effects, before) })
            }
            Verb::ScrollTo { pane, to } => {
                let p = self.open_pane(pane)?;
                if let To::Item(id) = to
                    && Self::row_of(p, id).is_none()
                {
                    return Err(NO_ITEM);
                }
                Ok(Plan { scroll: vec![pane], ..Plan::over(Effects::SCROLL, before) })
            }
            Verb::SessionOpen { ref session, pane } => {
                let p = self.open_pane(pane)?;
                let effects = self.show_effects(p, Some(session))?;
                Ok(Plan { show: vec![pane], keeps: self.keeps(p, Some(session)), ..Plan::over(effects, before) })
            }
            Verb::SessionSplit { ref session, pane, side } => {
                let split = self.plan(&Verb::PaneSplit { pane, side }, scale)?;
                let new = *split.add.first().ok_or(INTERNAL)?;
                let p = self.open_pane(pane)?;
                // The new pane is on P's store if that has the chat
                // (`split_into`), else on one of its own, which shows it
                // from another pane's store or attaches it (G6: live only).
                let store = &self.model.lives[p.live];
                let mut effects = split.effects.and(Effects::SHOW);
                if !(store.is_active(session) || store.is_wanted(session)) && self.model.lives.of_session(session, p.live).is_none() {
                    if !self.live(session) {
                        return Err(NOT_LIVE);
                    }
                    if self.lane.seqs.len() >= SEQS_MAX {
                        return Err(FULL_ATTACHMENTS);
                    }
                    effects = effects.and(Effects::ATTACH);
                }
                Ok(Plan { show: vec![new], effects, ..split })
            }
            Verb::TabShow { pane, tab } => {
                let p = self.open_pane(pane)?;
                let t = self.tabs_of(p).iter().find(|t| t.id == tab).ok_or(NO_TAB)?;
                let effects = self.show_effects(p, t.session.as_deref())?;
                Ok(Plan { show: vec![pane], keeps: self.keeps(p, t.session.as_deref()), ..Plan::over(effects, before) })
            }
            Verb::TabClose { pane, tab } => {
                let p = self.open_pane(pane)?;
                let tabs = self.tabs_of(p);
                let ix = tabs.iter().position(|t| t.id == tab).ok_or(NO_TAB)?;
                if tabs.len() == 1 {
                    // The last tab: `pane.close`'s plan.
                    return self.plan(&Verb::PaneClose { pane }, scale);
                }
                let shown = tabs.active() == Some(ix);
                if !shown {
                    return Ok(Plan { remove: vec![pane], ..Plan::over(Effects::REMOVE.and(Effects::PERSIST), before) });
                }
                // What `Tabs::close` reveals: the right neighbour, else the left.
                let reveal = tabs.iter().nth(ix + 1).or_else(|| ix.checked_sub(1).and_then(|l| tabs.iter().nth(l)));
                let fx = self
                    .show_effects(p, reveal.and_then(|t| t.session.as_deref()))
                    .map_err(|r| if r == NOT_LIVE { REVEALS_NOT_LIVE } else { r })?;
                let keeps = self.keeps(p, reveal.and_then(|t| t.session.as_deref()));
                Ok(Plan { remove: vec![pane], show: vec![pane], keeps, ..Plan::over(Effects::REMOVE.and(fx), before) })
            }
            Verb::ViewOpen { pane, .. } => {
                self.open_pane(pane)?;
                Ok(Plan { show: vec![pane], ..Plan::over(Effects::SHOW, before) })
            }
            #[cfg(test)]
            Verb::Misbehave { .. } => Ok(Plan::over(Effects::SCROLL, before)),
        }
    }

    /// The panels `panel.set` asks for, and the effective layout they make
    /// from `now` (`before`'s inputs): only the sides it names, never a fold
    /// of the other to make room (§4.4). Judged on the effective layouts,
    /// as drawn (Shady #217 B2): a side asked open that isn't open after
    /// it (it doesn't fit beside the other, or the split makes it yield),
    /// or one not named, open before, that isn't after: `busy: no_room`
    /// (where `toggled` would fold the other). Nothing is saved then.
    fn agent_panels(
        &self,
        rail: Option<bool>,
        right: Option<bool>,
        now: &crate::layout::LayoutIn,
        before: &crate::layout::Layout,
    ) -> Result<(crate::theme::Panels, crate::layout::Layout), Refusal> {
        if rail.is_none() && right.is_none() {
            return Err(NO_SIDE);
        }
        let mut p = self.panels;
        if let Some(open) = rail {
            p.rail_collapsed = !open;
        }
        if let Some(open) = right {
            p.right_collapsed = !open;
        }
        let after = crate::layout::effective(&crate::layout::LayoutIn { panels: p, ..*now });
        let open = |l: &crate::layout::Layout, side: usize| matches!(policy::shown(l, side), Some(Side::Open(_)));
        // Asked open: open after. Not named: open after if it was before.
        let kept = |asked: Option<bool>, side: usize| match asked {
            Some(asked) => !asked || open(&after, side),
            None => !open(before, side) || open(&after, side),
        };
        if kept(rail, policy::RAIL) && kept(right, policy::RIGHT) { Ok((p, after)) } else { Err(NO_ROOM) }
    }

    // ── Commits ────────────────────────────────────────────────────────

    /// `verb`'s agent variant, as `plan` planned it, and the cut over the
    /// regions it changes. The pane a split made; the tab `session.open`
    /// opened.
    fn commit(&mut self, verb: Verb, plan: &Plan, window: &mut Window, cx: &mut Context<Self>) -> (Option<PaneId>, Option<u64>) {
        let d = policy::delta(&plan.before, &plan.after);
        self.keep_anchors(&plan.before, &plan.after);
        let panels = d.changes;
        let pane = match verb {
            Verb::PaneSplit { pane, side } => {
                // An empty pane, nothing focused (Shady #216: never the
                // user's handler unchanged).
                let Ok(new) = self.split_into(pane, side, None, window, cx) else { return (None, None) };
                // Its tabs and column too: an empty pane's are drawn as
                // they'll be (Shady #216).
                self.cut(Cut { layout: true, panels, tabs: vec![new], ..Cut::default() });
                Some(new)
            }
            Verb::PaneClose { pane } => {
                self.in_pane(pane, |v| v.close_pane());
                self.cut(Cut { layout: true, panels, ..Cut::default() });
                None
            }
            Verb::PanelSet { rail, right } => {
                let planned = self.agent_panels(rail, right, &self.layout_in(window.scale_factor()), &plan.before).map(|(p, _)| p);
                if let Ok(p) = planned {
                    self.set_panels_pub(p, cx);
                }
                self.cut(Cut { layout: !d.moved.is_empty(), panels, ..Cut::default() });
                None
            }
            Verb::ScrollTo { pane, to } => {
                if let Some(p) = self.panes.get(pane) {
                    p.scroller.cancel();
                    // Its scroll is the anchor now: none kept.
                    p.kept.set(None);
                    match to {
                        To::Bottom => p.list.scroll_to_end(),
                        To::Top => p.list.scroll_to(ListOffset { item_ix: 0, offset_in_item: px(0.) }),
                        To::Item(id) => {
                            if let Some(ix) = Self::row_of(p, id) {
                                p.list.scroll_to(ListOffset { item_ix: ix, offset_in_item: px(0.) });
                            }
                        }
                    }
                }
                self.cut(Cut { scroll: vec![pane], ..Cut::default() });
                None
            }
            Verb::SessionOpen { session, pane } => {
                let tab = self.open_agent_tab(pane, &session);
                self.cut(Cut { tabs: vec![pane], ..Cut::default() });
                return (None, tab);
            }
            Verb::SessionSplit { session, pane, side } => {
                // An empty pane, nothing focused, as `pane.split`'s; on
                // P's store if that has the chat.
                let Ok(new) = self.split_into(pane, side, Some(session.as_str()), window, cx) else { return (None, None) };
                let tab = self.open_agent_tab(new, &session);
                self.cut(Cut { layout: true, panels, tabs: vec![new], ..Cut::default() });
                return (Some(new), tab);
            }
            Verb::TabShow { pane, tab } => {
                self.in_pane(pane, |v| {
                    let ix = v.model.tabs.iter().position(|t| t.id == tab);
                    if let Some(ix) = ix {
                        v.model.tabs.focus(ix);
                        v.agent_tabs_changed();
                    }
                });
                self.cut(Cut { tabs: vec![pane], ..Cut::default() });
                None
            }
            Verb::TabClose { pane, tab } => {
                let last = self.panes.get(pane).is_some_and(|p| self.tabs_of(p).len() == 1);
                self.in_pane(pane, |v| {
                    let ix = v.model.tabs.iter().position(|t| t.id == tab);
                    if let Some(ix) = ix {
                        v.model.tabs.close(ix);
                        v.agent_tabs_changed();
                    }
                });
                self.cut(Cut { layout: last, panels, tabs: if last { vec![] } else { vec![pane] }, ..Cut::default() });
                None
            }
            Verb::ViewOpen { kind, pane } => {
                self.in_pane(pane, |v| {
                    if v.model.tabs.open_view(kind) {
                        v.agent_tabs_changed();
                    }
                });
                self.cut(Cut { tabs: vec![pane], ..Cut::default() });
                None
            }
            #[cfg(test)]
            Verb::Misbehave { .. } => None,
        };
        (pane, None)
    }

    /// The panes an agent's layout change (`before` to `after`) grows (I4):
    /// each one scrolled back keeps its anchor through it, where GPUI would
    /// fill a view grown past the list's end from the rows above and follow
    /// its tail ([`crate::app::keep_anchor`]). Until a layout measures the
    /// rows at its size, its room is the pane's height, as much of it as the
    /// list's box holds ([`crate::app::Roomed`]): no view in it reaches
    /// farther past the end. A list following its tail follows on; a pane
    /// that only shrinks or moves can't bring its end into view.
    fn keep_anchors(&self, before: &crate::layout::Layout, after: &crate::layout::Layout) {
        for p in &after.panes {
            let Some(was) = before.panes.iter().find(|q| q.id == p.id) else { continue };
            let Some(pane) = self.panes.get(p.id) else { continue };
            if (p.rect.w > was.rect.w || p.rect.h > was.rect.h) && !pane.list.is_following_tail() {
                // Another width re-wraps its rows: the top row is held at
                // the same part of it (GPUI keeps the px into it, which a
                // row half as tall no longer has).
                if p.rect.w != was.rect.w {
                    pane.list.remeasure();
                }
                let top = pane.list.logical_scroll_top();
                pane.kept.set(Some(crate::app::Kept { list: pane.list_gen, top, room: p.rect.h.ceil(), theirs: false }));
            }
        }
    }

    // ── The navigation path (§4.4 R3-2) ────────────────────────────────

    /// Chat `session`, a new tab in pane `pane` (`Place::New`), by the
    /// navigation path: that tab.
    fn open_agent_tab(&mut self, pane: PaneId, session: &str) -> Option<u64> {
        let label = self.model.sessions.iter().find(|s| s.id == session).map_or_else(|| session.to_string(), |s| s.label());
        self.in_pane(pane, |v| {
            v.model.tabs.open(session, &label, crate::tabs::Place::New);
            v.agent_tabs_changed();
            v.model.tabs.current().map(|t| t.id)
        })
        .flatten()
    }

    /// The pane acted on's tabs changed by an agent verb: the rail is built
    /// again (its rows mark the chats in a tab, `tabs.holds`), and the
    /// pane comes to its visible tab by the navigation path.
    fn agent_tabs_changed(&mut self) {
        self.model.rail_gen += 1;
        self.reconcile_agent();
    }

    /// The pane acted on brought to its visible tab as `reconcile` does
    /// (the session shown goes to the cache, the visible one's comes in),
    /// its attach by [`AppView::attach_agent`]: never `reconcile(None)`'s
    /// gate, fallback or open by name (F24).
    pub(crate) fn reconcile_agent(&mut self) {
        let was = std::mem::replace(&mut self.lane.navigating, true);
        self.reconcile(None);
        self.lane.navigating = was;
    }

    /// G6: chat `s` is live in the latest list.
    fn live(&self, s: &str) -> bool {
        self.model.sessions.iter().any(|m| m.id == s && m.lifecycle == "live")
    }

    /// What a SHOW of `target` (a session tab's chat; `None`: a view, an
    /// empty tab) in pane `p` brings with it (§3.2): nothing more if `p`'s
    /// store has it; else its attach, unless another pane's store has it
    /// (shown from there). The chat `p` leaves is released when no other
    /// pane shows its store. G6 refuses a chat that is neither live nor on
    /// a store.
    fn show_effects(&self, p: &Pane, target: Option<&str>) -> Result<Effects, Refusal> {
        let fx = Effects::SHOW.and(Effects::PERSIST);
        if !self.keeps(p, target).is_empty() {
            return Ok(fx);
        }
        let store = &self.model.lives[p.live];
        let mut fx = fx;
        if let Some(s) = target
            && self.model.lives.of_session(s, p.live).is_none()
        {
            if !self.live(s) {
                return Err(NOT_LIVE);
            }
            fx = fx.and(Effects::ATTACH);
        }
        // What a release detaches is what the store holds (`Live::release`,
        // `detach_held`): an attach it waits on is held too.
        if self.panes.showing_open(p.live) == 1 && store.held.is_some() {
            fx = fx.and(Effects::DETACH);
        }
        if (fx.has(Effects::ATTACH) || fx.has(Effects::DETACH)) && self.lane.seqs.len() >= SEQS_MAX {
            return Err(FULL_ATTACHMENTS);
        }
        Ok(fx)
    }

    /// Pane `p`, if its store has `target` (a session tab's chat; `None`: a
    /// view, an empty tab), attached or on its way: a SHOW of it there asks
    /// nothing more of the store, and keeps an attach on its way (G4's
    /// `attaching` doesn't hold it, [`Plan::keeps`]).
    fn keeps(&self, p: &Pane, target: Option<&str>) -> Vec<PaneId> {
        target.filter(|&s| self.has(p).contains(&Some(s))).map(|_| p.id).into_iter().collect()
    }

    /// The chats pane `p`'s store has: the one attached, and the one it
    /// asked for last (attached or on its way, sent or held back by its
    /// gate: [`crate::model::Model::showing`]).
    fn has(&self, p: &Pane) -> [Option<&str>; 2] {
        let store = &self.model.lives[p.live];
        [store.active.as_ref().map(|a| a.session_id.as_str()), store.wanted_session.as_deref()]
    }

    /// `session.open` of a chat with a session tab in any pane, `view.open`
    /// of a view open in any pane: that pane and tab (§3.3).
    fn open_already(&self, verb: &Verb) -> Option<(Option<PaneId>, Option<u64>)> {
        let find = |f: &dyn Fn(&crate::tabs::Tab) -> bool| {
            self.panes.iter().find_map(|p| self.tabs_of(p).iter().find(|t| f(t)).map(|t| (Some(p.id), Some(t.id))))
        };
        match verb {
            Verb::SessionOpen { session, .. } | Verb::SessionSplit { session, .. } => {
                find(&|t| t.kind == crate::tabs::Kind::Session && t.session.as_deref() == Some(session.as_str()))
            }
            Verb::ViewOpen { kind, .. } => find(&|t| t.kind == *kind),
            _ => None,
        }
    }
}

/// One turn given back to the executor: what follows runs in a runnable
/// of its own.
async fn yield_once() {
    let mut once = false;
    std::future::poll_fn(|cx| {
        if std::mem::replace(&mut once, true) {
            std::task::Poll::Ready(())
        } else {
            cx.waker().wake_by_ref();
            std::task::Poll::Pending
        }
    })
    .await
}

#[cfg(all(test, unix))]
#[path = "control_ui_tests.rs"]
mod ui_tests;

#[cfg(all(test, unix))]
#[path = "control_nav_tests.rs"]
mod nav_tests;

#[cfg(all(test, unix))]
#[path = "control_reaim_tests.rs"]
mod reaim_tests;

#[cfg(all(test, unix))]
#[path = "control_oracle_tests.rs"]
mod oracle_tests;

#[cfg(all(test, unix))]
#[path = "control_r41_tests.rs"]
mod r41_tests;

#[cfg(all(test, unix))]
#[path = "control_pointer_tests.rs"]
mod pointer_tests;

#[cfg(all(test, unix))]
#[path = "control_segments_tests.rs"]
mod segments_tests;

#[cfg(all(test, unix))]
#[path = "control_held_ime_tests.rs"]
mod held_ime_tests;

#[cfg(all(test, unix))]
#[path = "control_cut_segments_tests.rs"]
mod cut_segments_tests;

#[cfg(all(test, unix))]
#[path = "control_trace_tests.rs"]
mod trace_tests;

#[cfg(all(test, unix))]
#[path = "control_side_focus_tests.rs"]
mod side_focus_tests;

#[cfg(all(test, unix))]
#[path = "control_g1_keys_tests.rs"]
mod g1_keys_tests;

#[cfg(all(test, unix))]
#[path = "control_route_nav_tests.rs"]
mod route_nav_tests;

#[cfg(all(test, unix))]
#[path = "control_trace3_nav_ui_tests.rs"]
mod trace3_nav_tests;

#[cfg(test)]
#[path = "control_attaching_tests.rs"]
mod attaching_tests;

#[cfg(all(test, unix))]
#[path = "control_anchor_tests.rs"]
mod anchor_tests;
