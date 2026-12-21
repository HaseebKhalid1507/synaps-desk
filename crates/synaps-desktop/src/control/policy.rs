//! app-control's admission (DESIGN v4.1 §4.4, "Effect admission"): the
//! gates every part of an agent's plan must pass, in the UI turn that
//! commits it. Pure: a [`World`] (the gates' inputs, read live in that
//! turn by [`crate::app::AppView::world`]) and a [`Plan`] (what the verb's
//! commit changes, with the effective layout before and after it) in; a
//! [`Refusal`] or nothing out. Nothing here reads or changes the view.
//!
//! - **G1, the focused pane is the user's:** no SHOW, ADD, REMOVE or
//!   SCROLL of it, and no side closes while it holds the focus holder. A
//!   LAYOUT change that moves or resizes the focused pane is allowed
//!   subject to G2 and I4, except that any plan changing that pane's
//!   width or height is refused while the keyboard focus holder is in its
//!   message-list subtree; movement without a size change remains subject
//!   to the other gates (DESIGN §4.4 G1, as amended for I4's option B: a
//!   row's view the resize leaves undrawn takes the keys with it;
//!   [`World::in_rows`], [`Delta::resized`]).
//! - **G2, freeze:** no part of a plan shows, adds to, removes from or
//!   scrolls a frozen pane (one whose tab needs you), or changes its
//!   rectangle; no side that holds attention closes.
//! - **G3, unsent text:** nothing removed holds unsent text.
//! - **G4, something under way:** a gesture, an IME's composition, a
//!   menu, the palette, a naming row, a layout or panel flight; the
//!   user's own attach, resume or open by name on its way in a pane the
//!   plan shows into; a restore not settled. The lane waits it out
//!   (`--wait`) and answers `busy`.
//! - **G5, the lease:** the pointer over a region the plan changes.
//! - **G6, live only:** a SHOW reveals only a chat live in the latest
//!   list, or attached in another pane (the navigation path's plans,
//!   [`crate::app::AppView::plan`]: `unsupported: not_live`, or
//!   `reveals_not_live` for a tab's close).
//! - **G7, the fold:** a plan that folds or unfolds the split, or changes
//!   which panes are drawn.
//!
//! LAYOUT(Δ) is derived, never declared ([`delta`]): a side that closes
//! (asked, or yielding to the split), every pane whose rectangle in the
//! window changes and, of those, each whose size changes, and the fold,
//! each judged on its own.

use crate::app::Side;
use crate::commands::Effects;
use crate::layout::Layout;
use crate::pane::PaneId;
use crate::split::Rect;

/// A refusal's kind, as the lane's codes spell it (§1.4).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Code {
    /// Out of scope: a retry won't change it.
    NotAllowed,
    /// A state that may clear: the lane waits up to `--wait`.
    Busy,
    /// A cap: nine panes, the attachments.
    Full,
    NotFound,
    /// Off, or not in this phase (`split_off`): a wait won't change it.
    Unsupported,
    /// The wire's `bad_params`.
    BadParams,
    /// The desk broke its own rule (the tripwire): audited, never retried.
    Internal,
}

impl Code {
    /// As the wire spells it.
    pub(crate) const fn wire(self) -> &'static str {
        match self {
            Code::NotAllowed => "not_allowed",
            Code::Busy => "busy",
            Code::Full => "full",
            Code::NotFound => "not_found",
            Code::Unsupported => "unsupported",
            Code::BadParams => "bad_params",
            Code::Internal => "internal",
        }
    }
}

/// A refusal's detail (§1.4's `why`), typed: the lane's adapter maps
/// each one to the wire's (D2a-2: `SplitOff` to cards' `Why::SplitOff`
/// under `unsupported`), so none goes out as a stray string.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Why {
    /// G1.
    FocusedPane,
    /// G2.
    NeedsYou,
    /// G3.
    UnsentText,
    /// G4: a press, a drag, a grab, an IME composition, a menu, the
    /// palette, a naming row, a flight.
    Gesture,
    /// G4: no press known, but a button whose state isn't known (6b-3):
    /// the wire's `gesture` (a button held, as far as anyone can tell);
    /// the window's own note says which it is.
    InputUnknown,
    /// G4: where the keys are isn't known, their holder not drawn in the
    /// frame last drawn ([`Holder::Unknown`]): the wire's `gesture` (the
    /// user's input in flight, as far as anyone can tell).
    KeysUnknown,
    /// G4: the user's own attach on its way in a pane the plan shows
    /// into.
    Attaching,
    /// G4: a restore not settled.
    Restoring,
    /// G5: the pointer's lease.
    Pointer,
    /// G7.
    Fold,
    /// A split under a pane's minimum; a side that can't open alone.
    NoRoom,
    /// `full`: nine panes.
    Panes,
    /// `full`: the seqs an agent may hold released.
    Attachments,
    /// `not_found`: the pane.
    Pane,
    /// `not_found`: the transcript item.
    Item,
    /// `not_found`: the tab.
    Tab,
    /// `unsupported` (G6): the chat isn't live in the latest list, nor
    /// attached in another pane.
    NotLive,
    /// `unsupported` (G6): a tab's close would reveal such a chat.
    RevealsNotLive,
    /// `unsupported`: split panes are off in this window.
    SplitOff,
    /// `bad_params`: `panel.set` named neither side.
    RailOrRight,
    /// `internal`: the tripwire went off.
    Tripwire,
}

impl Why {
    /// As the wire spells it.
    pub(crate) const fn wire(self) -> &'static str {
        match self {
            Why::FocusedPane => "focused_pane",
            Why::NeedsYou => "needs_you",
            Why::UnsentText => "unsent_text",
            Why::Gesture | Why::InputUnknown | Why::KeysUnknown => "gesture",
            Why::Attaching => "attaching",
            Why::Restoring => "restoring",
            Why::Pointer => "pointer",
            Why::Fold => "fold",
            Why::NoRoom => "no_room",
            Why::Panes => "panes",
            Why::Attachments => "attachments",
            Why::Pane => "pane",
            Why::Item => "item",
            Why::Tab => "tab",
            Why::NotLive => "not_live",
            Why::RevealsNotLive => "reveals_not_live",
            Why::SplitOff => "split_off",
            Why::RailOrRight => "rail_or_right",
            Why::Tripwire => "tripwire",
        }
    }
}

/// Why a call isn't admitted: its code and its detail (`busy: needs_you`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Refusal {
    pub code: Code,
    pub why: Why,
}

impl Refusal {
    pub(crate) const fn new(code: Code, why: Why) -> Refusal {
        Refusal { code, why }
    }
}

/// G1.
pub(crate) const FOCUSED_PANE: Refusal = Refusal::new(Code::NotAllowed, Why::FocusedPane);
/// G2.
pub(crate) const NEEDS_YOU: Refusal = Refusal::new(Code::Busy, Why::NeedsYou);
/// G3.
pub(crate) const UNSENT_TEXT: Refusal = Refusal::new(Code::Busy, Why::UnsentText);
/// G5: the wire's `busy: pointer`.
pub(crate) const LEASE: Refusal = Refusal::new(Code::Busy, Why::Pointer);
/// G7.
pub(crate) const FOLD: Refusal = Refusal::new(Code::Busy, Why::Fold);

/// What G4 waits for (§4.4).
pub(crate) const GESTURE: Why = Why::Gesture;
pub(crate) const UNKNOWN: Why = Why::InputUnknown;
pub(crate) const RESTORING: Why = Why::Restoring;
/// G4 for the buttons not known alone: the wire's `busy: gesture`.
pub(crate) const UNKNOWN_INPUT: Refusal = Refusal::new(Code::Busy, Why::InputUnknown);
/// G4 for the keys' holder not known ([`Holder::Unknown`]): the wire's
/// `busy: gesture`.
pub(crate) const KEYS_UNKNOWN: Refusal = Refusal::new(Code::Busy, Why::KeysUnknown);
/// G4's one plan-specific case: a SHOW into a pane where the user's own
/// attach, resume or open by name is on its way, unless the show keeps it.
pub(crate) const ATTACHING: Refusal = Refusal::new(Code::Busy, Why::Attaching);

/// The rail, then the right panel: a side's index.
pub(crate) const RAIL: usize = 0;
pub(crate) const RIGHT: usize = 1;

/// Where the window's focus holder is, in the frame last drawn, by the
/// panes' owners (G1: Shady's ruling on #268, "G1 ruling" (b)).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Holder {
    /// In no pane: the window's root, a side, an overlay, or nothing has
    /// the keys.
    None,
    /// Drawn in this pane: its composer, find, tab strip, rows, a card's
    /// field, whatever took them.
    Pane(PaneId),
    /// Not known: no owner made yet, or the holder isn't drawn in the
    /// frame last drawn (a field given the keys before its first frame).
    Unknown,
}

/// The gates' inputs: the window as it is in the admission's turn.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct World {
    /// The pane the model has selected (`panes.focused`): where the keys
    /// were at the last frame's focus event (G1).
    pub focused: PaneId,
    /// Where the keys are now, read from the window's focus holder in the
    /// admission's turn, never from the model (G1): the model follows them
    /// only in a frame's focus phase, an active window's.
    pub keys: Holder,
    /// Panes with a tab that needs you (G2).
    pub frozen: Vec<PaneId>,
    /// Each side holds attention: a NEEDS YOU or ASKED row on the rail,
    /// the right panel's NOW naming a prompt or a card (G2).
    pub attention: [bool; 2],
    /// Each side holds the focus holder (G1).
    pub focus_in: [bool; 2],
    /// The focus holder is in the message list of the pane that has the
    /// keys ([`World::keys`]): anything drawn in its rows, a text view's
    /// selection or a field (G1's rows rule, I4). The list is drawn in its
    /// pane, so the two are read together, by the same frame. Read only
    /// with [`Holder::Pane`]: with no pane there are no rows, and an
    /// unknown holder's call is held ([`KEYS_UNKNOWN`]), so it's false
    /// for both.
    pub in_rows: bool,
    /// Panes holding unsent text of any kind (G3).
    pub unsent: Vec<PaneId>,
    /// What's under way, if anything (G4).
    pub under_way: Option<Why>,
    /// Panes where the user's own attach, resume or open by name is on
    /// its way (G4's `attaching`: a plan may not show into one unless it
    /// keeps that attach, [`Plan::keeps`]).
    pub attaching: Vec<PaneId>,
    /// Where the pointer holds the lease, in the window (G5).
    pub lease: Option<(f32, f32)>,
    /// G5 wherever the plan changes anything: the pointer's place isn't
    /// known, and it may have moved less than LEASE ago (6b-3: X11's
    /// answer said the buttons, not where the pointer was).
    pub lease_all: bool,
    /// The window's width and height, and the top bar's: where the sides
    /// are drawn.
    pub window: (f32, f32, f32),
}

/// What a plan's commit changes (§3.2): the panes each effect touches, and
/// the effective layout before and after it. Its regions follow.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Plan {
    pub effects: Effects,
    /// Panes whose shown tab or view changes.
    pub show: Vec<PaneId>,
    /// Panes whose strip gains a tab it doesn't show.
    pub add: Vec<PaneId>,
    /// Panes whose tabs close (a pane that closes: all of them).
    pub remove: Vec<PaneId>,
    /// Panes whose list moves.
    pub scroll: Vec<PaneId>,
    /// Panes the plan shows into whose store already has the chat it
    /// shows (attached, or on its way): nothing more is asked of the
    /// store, so an attach on its way there is kept, and G4's
    /// `attaching` doesn't hold them (the agent's show joins it).
    pub keeps: Vec<PaneId>,
    pub before: Layout,
    pub after: Layout,
}

impl Plan {
    /// A plan of `effects` over a layout it doesn't change.
    pub(crate) fn over(effects: Effects, layout: Layout) -> Plan {
        Plan { effects, show: vec![], add: vec![], remove: vec![], scroll: vec![], keeps: vec![], after: layout.clone(), before: layout }
    }

    /// Every pane a SHOW, ADD, REMOVE or SCROLL names.
    fn touched(&self) -> impl Iterator<Item = &PaneId> + Clone {
        self.show.iter().chain(&self.add).chain(&self.remove).chain(&self.scroll)
    }
}

/// LAYOUT(Δ) (§4.4): what the effective layout's change is, part by part.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Delta {
    /// Each side was open and is a strip after (asked, or yielding).
    pub closes: [bool; 2],
    /// Each side is drawn otherwise after: opened, closed, another width.
    pub changes: [bool; 2],
    /// Panes in both layouts whose rectangle in the window changes.
    pub moved: Vec<PaneId>,
    /// Of those, the panes whose width or height changes (one only moved
    /// keeps both): G1's rows rule. `moved` still has them (G2, the
    /// regions).
    pub resized: Vec<PaneId>,
    /// The fold, or a pane's drawn flag, changes.
    pub fold: bool,
}

/// A side as drawn: the rail's, or the right panel's where it's drawn.
pub(crate) fn shown(l: &Layout, side: usize) -> Option<Side> {
    match side {
        RAIL => Some(l.rail),
        _ => l.right_drawn.then_some(l.right),
    }
}

/// LAYOUT(Δ) from `before` to `after`.
pub(crate) fn delta(before: &Layout, after: &Layout) -> Delta {
    let mut d = Delta { fold: before.folded != after.folded, ..Delta::default() };
    for side in [RAIL, RIGHT] {
        let (was, now) = (shown(before, side), shown(after, side));
        d.closes[side] = matches!(was, Some(Side::Open(_))) && !matches!(now, Some(Side::Open(_)));
        d.changes[side] = was != now;
    }
    for p in &before.panes {
        if let Some(q) = after.panes.iter().find(|q| q.id == p.id) {
            if q.rect != p.rect {
                d.moved.push(p.id);
            }
            if (q.rect.w, q.rect.h) != (p.rect.w, p.rect.h) {
                d.resized.push(p.id);
            }
            d.fold |= q.drawn != p.drawn;
        }
    }
    d
}

/// Where a side is drawn in `l` (none: not drawn).
pub(crate) fn side_rect(l: &Layout, side: usize, (width, height, top): (f32, f32, f32)) -> Option<Rect> {
    let s = shown(l, side)?;
    let (x, w) = match side {
        RAIL => (crate::chrome::MARK, s.width()),
        _ => (width - s.width(), s.width()),
    };
    Some(Rect { x, y: top, w, h: height - top })
}

fn contains(r: &Rect, (x, y): (f32, f32)) -> bool {
    x >= r.x && x < r.x + r.w && y >= r.y && y < r.y + r.h
}

/// The regions `p` changes (§3.2: each pane, the rail, the right panel):
/// the panes it touches or moves, and whether it changes each side. A
/// detach or an attach changes the rail's rows.
pub(crate) fn changed(p: &Plan, d: &Delta) -> (Vec<PaneId>, [bool; 2]) {
    let mut panes: Vec<PaneId> = p.touched().copied().chain(d.moved.iter().copied()).collect();
    panes.dedup();
    let rows = p.effects.has(Effects::ATTACH) || p.effects.has(Effects::DETACH);
    (panes, [d.changes[RAIL] || rows, d.changes[RIGHT]])
}

/// The regions `p` changes ([`changed`]), before and after: their
/// rectangles in the window.
pub(crate) fn regions(w: &World, p: &Plan, d: &Delta) -> Vec<Rect> {
    let (panes, sides) = changed(p, d);
    let mut out = Vec::new();
    for l in [&p.before, &p.after] {
        out.extend(l.panes.iter().filter(|q| panes.contains(&q.id)).map(|q| q.rect));
        for side in [RAIL, RIGHT] {
            if sides[side] {
                out.extend(side_rect(l, side, w.window));
            }
        }
    }
    out
}

/// The gates (§4.4), in order: a refusal no retry changes first (G1),
/// then what may clear (G7, G2, G3, G4, G5).
pub(crate) fn admit(w: &World, p: &Plan) -> Result<(), Refusal> {
    let d = delta(&p.before, &p.after);
    // G1: what the plan names, the selected pane or the one with the keys
    // (both, while the model hasn't followed them); a side it closes
    // holding the keys; the pane with the keys resized, its rows holding
    // them, whatever the plan names.
    let keys = match w.keys {
        Holder::Pane(id) => Some(id),
        Holder::None | Holder::Unknown => None,
    };
    if p.touched().any(|id| *id == w.focused || Some(*id) == keys)
        || (0..2).any(|s| d.closes[s] && w.focus_in[s])
        || keys.is_some_and(|id| w.in_rows && d.resized.contains(&id))
    {
        return Err(FOCUSED_PANE);
    }
    // G7.
    if d.fold {
        return Err(FOLD);
    }
    // G2: what the plan names, every pane it moves, every side it closes.
    if p.touched().chain(&d.moved).any(|id| w.frozen.contains(id)) || (0..2).any(|s| d.closes[s] && w.attention[s]) {
        return Err(NEEDS_YOU);
    }
    // G3.
    if p.remove.iter().any(|id| w.unsent.contains(id)) {
        return Err(UNSENT_TEXT);
    }
    // G4: what's under way in the window, then the user's attach on its
    // way in a pane the plan shows into.
    if let Some(why) = w.under_way {
        return Err(Refusal::new(Code::Busy, why));
    }
    // Where the keys are not known: no pane the plan names or resizes is
    // admitted on it (a frame draws the holder; the call is retried).
    if w.keys == Holder::Unknown && (p.touched().next().is_some() || !d.resized.is_empty()) {
        return Err(KEYS_UNKNOWN);
    }
    if p.show.iter().any(|id| w.attaching.contains(id) && !p.keeps.contains(id)) {
        return Err(ATTACHING);
    }
    // G5.
    if w.lease.is_some() || w.lease_all {
        let regions = regions(w, p, &d);
        if (w.lease_all && !regions.is_empty()) || w.lease.is_some_and(|at| regions.iter().any(|r| contains(r, at))) {
            return Err(LEASE);
        }
    }
    Ok(())
}

#[cfg(test)]
#[path = "policy_tests.rs"]
mod tests;
