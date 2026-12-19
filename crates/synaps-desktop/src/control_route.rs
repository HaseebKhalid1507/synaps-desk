//! App control's verbs on the lane (D2a-3, DESIGN v4.1 §2.3, §2.5, §3.3,
//! §3.5, §3.6): each `desk.call` the replay table lets run, read against
//! its Spec, its wire names resolved in the same UI turn, and run by
//! [`AppView::agent`]; what that answers, as the wire says it.
//!
//! - **Args** ([`asked`]) are the Spec's (§3.1): its positionals from the
//!   CLI's words (`_`) or by name (`--args`), the pane from `--pane` (the
//!   target) or by name, each once and of its kind. Anything else is
//!   `bad_params`, refused after reservation like every refusal, so a
//!   retry of the same id is judged afresh.
//! - **`--if-rev`** (§2.2) is compared with the window's `rev`, computed in
//!   the turn before admission: `stale`, with the `rev` it is at.
//! - **Names** are resolved in the admission's turn (§2.3): `p3` is the
//!   pane the window's names give it, or `not_found`. A pane verb with no
//!   `--pane` acts on the focused pane, as the user's key would: `pane.split`
//!   splits it, and `scroll.to` is refused `not_allowed: focused_pane`.
//! - **A commit** is [`Ran::Committed`]: its `rev` the view's, right after
//!   the commit ([`AppView::agent`]'s); its target the pane acted on, as
//!   named before it; a split's new pane, named in the same turn. The table
//!   keeps it whole, so a replay answers the same.
//! - **A refusal** keeps the desk's code. Its reason goes on the wire where
//!   that code takes one (`unsupported: split_off`, `busy: no_room`, …);
//!   the desk's own detail (`pane`, `item`, `panes`, `rail_or_right`,
//!   `tripwire`) goes in the message.
//!
//! The navigation path's verbs (`session.open`, `tab.show`, `tab.close`,
//! `view.open`) are D2b-2's: until their [`Verb`]s land, each is refused
//! `unsupported: phase` after reservation, as D2a-2 refused every verb.
//!
//! [`Ran::Committed`]: synaps_client::control::Ran::Committed
#![cfg_attr(not(unix), allow(dead_code, reason = "no control lane on Windows before D6: nothing there takes a turn"))]

use cards_spec::control::frame::{DeskCall, Failure};
use cards_spec::control::{Code as Wire, Fault, PaneId as Pid, Why as WireWhy};
use gpui_kit::{Context, Window};
use synaps_client::control::table::{Ids, Receipt};

use crate::app::AppView;
use crate::control::policy::Refusal;
use crate::control::{To, Verb};
use crate::pane::PaneId;
use crate::split::Side;

/// `pane.split --side`'s words.
pub(crate) const SIDES: [(&str, Side); 2] = [("right", Side::Right), ("down", Side::Down)];
/// `panel.set --rail` and `--right`'s words (`true`: open).
pub(crate) const OPEN: [(&str, bool); 2] = [("open", true), ("closed", false)];

/// A verb call as its Spec reads it, its wire names not yet resolved.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Asked {
    PaneSplit { pane: Option<Pid>, side: Option<Side> },
    PaneClose { pane: Pid },
    PanelSet { rail: Option<bool>, right: Option<bool> },
    ScrollTo { pane: Option<Pid>, to: To },
}

/// `call` as its Spec reads it: `bad_params` if it can't be; `unsupported:
/// phase` for a verb this desk doesn't route yet.
pub(crate) fn asked(call: &DeskCall) -> Result<Asked, Failure> {
    Err(Failure::new(Fault::with(Wire::Unsupported, WireWhy::Phase), format!("{} comes in a later phase of the desk", call.cmd.as_str())))
}

/// A refusal of the desk's, as the wire says it (§3.5): `pane` names the
/// pane the call acted on (none: the window).
pub(crate) fn refused(_: Refusal, _: Option<Pid>) -> Failure {
    Failure::new(Fault::with(Wire::Unsupported, WireWhy::Phase), "D2a-3")
}

impl AppView {
    /// The window's names, settled against it as it is now (§2.1).
    pub(crate) fn control_names(&mut self) {
        let mut names = std::mem::take(&mut self.ctl_names);
        names.settle(self);
        self.ctl_names = names;
    }

    /// `call`, run in this UI turn (§4.4): read, its `--if-rev` compared,
    /// its names resolved, and handed to [`AppView::agent`]. What it
    /// committed, as the table keeps it, or why not.
    pub(crate) fn control_run(&mut self, call: &DeskCall, window: &mut Window, cx: &mut Context<Self>) -> Result<Receipt, Failure> {
        let asked = asked(call)?;
        if let Some(want) = call.if_rev {
            let rev = self.rev();
            if rev != want {
                let mut f = Failure::new(Fault::plain(Wire::Stale), format!("{} is at rev {rev}", call.window));
                f.extra.insert("rev".into(), rev.into());
                return Err(f);
            }
        }
        let (verb, target) = self.control_verb(asked)?;
        let r = self.agent(verb, window, cx).map_err(|r| refused(r, target))?;
        self.control_names();
        let made = r.pane.and_then(|p| self.panes.get(p)).and_then(|p| self.ctl_names.pane(p));
        Ok(Receipt { rev: r.rev, target: Ids::new(target, None), ids: Ids::new(made, None) })
    }

    /// `asked`'s names resolved now: the verb, and the pane it acts on as
    /// the wire names it (none: the window's sides).
    fn control_verb(&self, asked: Asked) -> Result<(Verb, Option<Pid>), Failure> {
        // Named: open now, or `not_found`. Not named: the focused pane.
        let pane = |named: Option<Pid>| -> Result<(PaneId, Pid), Failure> {
            let p = match named {
                Some(n) => self.ctl_names.pane_named(self, n).ok_or_else(|| refused(crate::control::NOT_FOUND, Some(n)))?,
                None => self.panes.get(self.panes.focused).ok_or_else(|| refused(crate::control::NOT_FOUND, None))?,
            };
            let n = self.ctl_names.pane(p).ok_or_else(|| Failure::new(Fault::plain(Wire::Internal), "a pane with no name"))?;
            Ok((p.id, n))
        };
        Ok(match asked {
            Asked::PaneSplit { pane: p, side } => {
                let (id, n) = pane(p)?;
                (Verb::PaneSplit { pane: id, side }, Some(n))
            }
            Asked::PaneClose { pane: p } => {
                let (id, n) = pane(Some(p))?;
                (Verb::PaneClose { pane: id }, Some(n))
            }
            Asked::PanelSet { rail, right } => (Verb::PanelSet { rail, right }, None),
            Asked::ScrollTo { pane: p, to } => {
                let (id, n) = pane(p)?;
                (Verb::ScrollTo { pane: id, to }, Some(n))
            }
        })
    }
}

#[cfg(test)]
#[path = "control_route_tests.rs"]
mod tests;
