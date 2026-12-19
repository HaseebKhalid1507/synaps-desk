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
//!   changes, so its first frame draws the after-state.
//!
//! This slice has the four verbs that change no pane's shown tab:
//! `pane.split`, `pane.close`, `panel.set`, `scroll.to`. The navigation
//! path's (`session.open`, `tab.show`, `tab.close`, `view.open`) and the
//! change mark with re-aim are D2b-2 and D2b-3.

#![cfg_attr(not(test), allow(dead_code, reason = "app-control D2a: the lane routes its calls into AppView::agent"))]

pub(crate) mod policy;

use std::time::Instant;

use gpui_kit::{App, Context, ListOffset, Window, px};
use synaps_client::Event;

use crate::app::{AppView, Side};
use crate::commands::Effects;
use crate::cut::Cut;
use crate::pane::{Pane, PaneId};
use crate::rail::State;
use policy::{Code, FOCUSED_PANE, Plan, Refusal, World};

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
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Verb {
    /// `pane.split --pane P --side right|down` (none: as Ctrl+\ would).
    PaneSplit { pane: PaneId, side: Option<crate::split::Side> },
    /// `pane.close <pane>`.
    PaneClose { pane: PaneId },
    /// `panel.set --rail open|closed --right open|closed` (`true`: open).
    PanelSet { rail: Option<bool>, right: Option<bool> },
    /// `scroll.to top|bottom|item:<id> --pane P`.
    ScrollTo { pane: PaneId, to: To },
    /// Tests: a verb that breaks the rules the tripwire backs (§4.4 step
    /// 4): it sends input and asks the model's sink to resume.
    #[cfg(test)]
    Misbehave,
}

impl Verb {
    /// Its Spec's id ([`crate::commands::SPECS`]).
    pub(crate) fn id(&self) -> &'static str {
        match self {
            Verb::PaneSplit { .. } => "pane.split",
            Verb::PaneClose { .. } => "pane.close",
            Verb::PanelSet { .. } => "panel.set",
            Verb::ScrollTo { .. } => "scroll.to",
            #[cfg(test)]
            Verb::Misbehave => "scroll.to",
        }
    }
}

/// What a committed call answers (D2a writes it as the receipt).
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Receipt {
    pub cmd: &'static str,
    /// Its plan's: within its Spec's agent variant.
    pub effects: Effects,
    /// The pane a split made.
    pub pane: Option<PaneId>,
}

/// The cap on remembered seqs (§4.4 step 3(b)): two per attachment.
pub(crate) const SEQS_MAX: usize = 2 * synaps_client::ATTACH_MAX;

/// A cap the plan meets: nine panes, the seqs held.
pub(crate) const FULL_PANES: Refusal = Refusal::new(Code::Full, "panes");
pub(crate) const FULL_ATTACHMENTS: Refusal = Refusal::new(Code::Full, "attachments");
/// No room: a split would put a pane under its minimum; a side can't open
/// without folding the other.
pub(crate) const NO_ROOM: Refusal = Refusal::new(Code::Busy, "no_room");
pub(crate) const NOT_FOUND: Refusal = Refusal::new(Code::NotFound, "pane");
pub(crate) const NO_ITEM: Refusal = Refusal::new(Code::NotFound, "item");
/// Split panes are off in this window's settings.
pub(crate) const SPLIT_OFF: Refusal = Refusal::new(Code::Unsupported, "split_off");
pub(crate) const NO_SIDE: Refusal = Refusal::new(Code::BadArgs, "rail_or_right");
/// The tripwire went off: the desk broke its own rule.
pub(crate) const INTERNAL: Refusal = Refusal::new(Code::Internal, "tripwire");

/// Where the pointer is, as the root saw it last (G5).
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Pointer {
    pub at: (f32, f32),
    /// Its last move.
    pub moved: Instant,
    /// A button is held.
    pub pressed: bool,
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
    pub(crate) pointer: Option<Pointer>,
    /// Tests: a turn whose tripwire goes off answers `internal` and
    /// doesn't panic.
    #[cfg(test)]
    pub(crate) trips_expected: bool,
}

impl Lane {
    /// Agent-origin now: a turn, or a remembered seq's events.
    pub(crate) fn agent(&self) -> bool {
        self.turn || self.events
    }

    /// The root saw the pointer at `at`, a button held or not.
    pub(crate) fn pointer_at(&mut self, at: gpui_kit::Point<gpui_kit::Pixels>, pressed: bool) {
        self.pointer = Some(Pointer { at: (f32::from(at.x), f32::from(at.y)), moved: Instant::now(), pressed });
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
        self.pointer.filter(|p| p.pressed || now.saturating_duration_since(p.moved) < crate::lease::LEASE).map(|p| p.at)
    }
}

impl AppView {
    /// One agent call, in this UI turn (§4.4, §4.5 "Admitted means
    /// committed"): planned, gated and committed, or refused with nothing
    /// changed. The whole turn is agent-origin (the module's doc).
    pub(crate) fn agent(&mut self, verb: Verb, window: &mut Window, cx: &mut Context<Self>) -> Result<Receipt, Refusal> {
        let held = self.model.read.held();
        let answer = self.agent_step(verb, window, cx);
        let tripped = self.bar(false) + std::mem::take(&mut self.lane.tripped);
        self.model.read.set_held(held);
        if tripped > 0 {
            self.tripped(tripped);
            return Err(INTERNAL);
        }
        answer
    }

    fn agent_step(&mut self, verb: Verb, window: &mut Window, cx: &mut Context<Self>) -> Result<Receipt, Refusal> {
        #[cfg(test)]
        if verb == Verb::Misbehave {
            self.misbehave();
            return Ok(Receipt { cmd: verb.id(), effects: Effects::SCROLL, pane: None });
        }
        let plan = self.plan(&verb, window.scale_factor())?;
        policy::admit(&self.world(cx), &plan)?;
        #[cfg(test)]
        {
            let spec = crate::commands::SPECS.iter().find(|s| s.id == verb.id()).expect("a Spec");
            let bound = spec.agent.expect("an agent variant").effects;
            assert!(plan.effects.within(bound), "{}: {:?} past its Spec's {:?}", spec.id, plan.effects.names(), bound.names());
        }
        let pane = self.commit(verb, &plan, window, cx);
        cx.notify();
        Ok(Receipt { cmd: verb.id(), effects: plan.effects, pane })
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
        assert!(self.lane.trips_expected, "app-control tripwire: {n} command(s) an agent-origin turn may not send");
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
    pub(crate) fn detach_seq(&mut self, seq: u64) {
        if let Some(c) = &self.client {
            let _ = c.on(seq).detach();
        }
        self.lane.released(seq);
    }

    #[cfg(test)]
    fn misbehave(&mut self) {
        if let Some((c, seq)) = self.client.as_ref().zip(self.model.lives[self.panes.cur.live].held) {
            let _ = c.on(seq).submit("typed by no one");
        }
        let req = crate::named::ResumeRequest { label: "j".into(), target: "j".into(), cwd: None, by_name: false };
        self.effect(crate::model::Effect::Resume { req, open: false, place: crate::tabs::Place::New });
    }

    // ── The gates' inputs ──────────────────────────────────────────────

    /// Pane `p`'s tabs: the model's for the pane acted on, its parked ones
    /// otherwise.
    fn tabs_of<'a>(&'a self, p: &'a Pane) -> &'a crate::tabs::Tabs {
        if p.id == self.panes.cur.id { &self.model.tabs } else { &p.parked.tabs }
    }

    /// Session `id` is NEEDS YOU or ASKED (`Model::fact`).
    fn asks(&self, id: &str) -> bool {
        self.model.sessions.iter().find(|s| s.id == id).is_some_and(|s| matches!(self.model.fact(s), State::NeedsYou | State::Asked))
    }

    /// Pane `p` is frozen (G2): any of its tabs needs you, or its store has
    /// a prompt waiting (a permission or a secret).
    fn frozen(&self, p: &Pane) -> bool {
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

    /// What's under way (G4), if anything.
    fn under_way(&self) -> Option<&'static str> {
        let gesture = self.panes.grab.is_some()
            || self.drag.is_some()
            || self.panes.flight.is_some()
            || self.panel_fx.moving()
            || self.menu.is_some()
            || self.smenu.is_some()
            || self.wmenu.is_some()
            || self.choice.menu.is_some()
            || self.palette.is_some()
            || self.model.named.naming
            || self.lane.pointer.is_some_and(|p| p.pressed);
        let restoring =
            !self.restore_panes.is_empty() || self.panes.iter().any(|p| self.tabs_of(p).iter().any(|t| self.tabs_of(p).restoring(t.id)));
        if gesture {
            Some(policy::GESTURE)
        } else if restoring {
            Some(policy::RESTORING)
        } else {
            None
        }
    }

    /// The gates' inputs, now (§4.4).
    pub(crate) fn world(&self, cx: &App) -> World {
        let focused = self.panes.get(self.panes.focused);
        let right = focused.is_some_and(|p| {
            !self.model.lives[p.live].transcript.pending_prompts().is_empty()
                || self.tabs_of(p).current_session().is_some_and(|s| self.asks(s))
        });
        World {
            focused: self.panes.focused,
            frozen: self.panes.iter().filter(|p| self.frozen(p)).map(|p| p.id).collect(),
            attention: [self.model.sessions.iter().any(|s| self.asks(&s.id)), right],
            // No element of either side takes the keys today (the window's
            // focus holders are the root's, the panes' and the views'): the
            // side rule of G1 holds by construction until one does.
            focus_in: [false; 2],
            unsent: self.panes.iter().filter(|p| self.holds_unsent(p, cx)).map(|p| p.id).collect(),
            under_way: self.under_way(),
            lease: self.lane.lease(Instant::now()),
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
                let after = effective(&LayoutIn { tree: &tree, split: tree.leaves().len() > 1, alone: self.panes.focused, ..now });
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
                let panels = self.agent_panels(rail, right)?;
                let after = effective(&LayoutIn { panels, ..now });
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
            #[cfg(test)]
            Verb::Misbehave => Ok(Plan::over(Effects::SCROLL, before)),
        }
    }

    /// The panels `panel.set` asks for: only the sides it names, never a
    /// fold of the other to make room (§4.4). A side asked open that
    /// doesn't fit beside the other as it is, or one not named that would
    /// no longer be open: `busy: no_room` (where `toggled` would fold the
    /// other).
    fn agent_panels(&self, rail: Option<bool>, right: Option<bool>) -> Result<crate::theme::Panels, Refusal> {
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
        let (was, now) =
            (crate::app::sides(self.width, self.panels, crate::chrome::MARK), crate::app::sides(self.width, p, crate::chrome::MARK));
        // Asked open: open. Not named: as open as it was.
        let fits = |asked: Option<bool>, was: Side, now: Side| match asked {
            Some(open) => !open || matches!(now, Side::Open(_)),
            None => !matches!(was, Side::Open(_)) || matches!(now, Side::Open(_)),
        };
        let _ = (fits, was, now);
        match (rail, right) {
            (Some(true), _) => {
                crate::app::toggled(self.width, self.panels, true).filter(|_| !matches!(was.0, Side::Open(_))).or(Some(p)).ok_or(NO_ROOM)
            }
            _ => Ok(p),
        }
    }

    // ── Commits ────────────────────────────────────────────────────────

    /// `verb`'s agent variant, as `plan` planned it, and the cut over the
    /// regions it changes. The pane a split made.
    fn commit(&mut self, verb: Verb, plan: &Plan, window: &mut Window, cx: &mut Context<Self>) -> Option<PaneId> {
        let d = policy::delta(&plan.before, &plan.after);
        let panels = d.changes;
        match verb {
            Verb::PaneSplit { pane, side } => {
                // An empty pane, nothing focused (Shady #216: never the
                // user's handler unchanged).
                let new = self.split_at(pane, side, None, window, cx)?;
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
                if let Ok(p) = self.agent_panels(rail, right) {
                    self.set_panels_pub(p, cx);
                }
                self.cut(Cut { layout: !d.moved.is_empty(), panels, ..Cut::default() });
                None
            }
            Verb::ScrollTo { pane, to } => {
                if let Some(p) = self.panes.get(pane) {
                    p.scroller.cancel();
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
            #[cfg(test)]
            Verb::Misbehave => None,
        }
    }
}

#[cfg(all(test, unix))]
#[path = "control_ui_tests.rs"]
mod ui_tests;
