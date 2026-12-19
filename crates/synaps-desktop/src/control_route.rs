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
//! **Off in production** ([`AppView::verbs_live`]): until D2b-3's
//! presented-generation re-aim and change marks land, every verb is refused
//! `unsupported: phase` after reservation, as D2a-2 refused them, before
//! anything here reads it (Shady #229 B1). Tests turn it on.
//!
//! The navigation path's verbs (`session.open`, `tab.show`, `tab.close`,
//! `view.open`) are D2b-2's: until their [`Verb`]s land, each is refused
//! `unsupported: phase` even when verbs are live.
//!
//! [`Ran::Committed`]: synaps_client::control::Ran::Committed
#![cfg_attr(not(unix), allow(dead_code, reason = "no control lane on Windows before D6: nothing there takes a turn"))]

use cards_spec::control::frame::{DeskCall, Failure};
use cards_spec::control::target::TabSel;
use cards_spec::control::{Code as Wire, Fault, PaneId as Pid, TabId as Tid, Why as WireWhy};
use gpui_kit::{Context, Window};
use serde_json::{Map, Value};
use synaps_client::control::table::{Ids, Receipt};

use crate::app::AppView;
use crate::commands::{SPECS, Spec};
use crate::control::policy::{Code, Refusal, Why};
use crate::control::{To, Verb};
use crate::pane::PaneId;
use crate::split::Side;

/// `pane.split --side`'s words.
pub(crate) const SIDES: [(&str, Side); 2] = [("right", Side::Right), ("down", Side::Down)];
/// `panel.set --rail` and `--right`'s words (`true`: open).
pub(crate) const OPEN: [(&str, bool); 2] = [("open", true), ("closed", false)];
/// `view.open`'s words.
pub(crate) const VIEWS: [(&str, crate::tabs::Kind); 2] = [("settings", crate::tabs::Kind::Settings), ("usage", crate::tabs::Kind::Usage)];
/// `tab.show --nth`'s most, as its Spec takes it (Ctrl+1–8).
pub(crate) const NTH_MAX: u32 = 8;

/// Red: no tab is found relatively yet.
pub(crate) fn relative(_tabs: &crate::tabs::Tabs, _rel: TabSel) -> Option<u64> {
    None
}

/// A verb call as its Spec reads it, its wire names not yet resolved.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Asked {
    SessionOpen { chat: String, pane: Option<Pid>, split: Option<Side> },
    TabShow { pane: Option<Pid>, tab: TabSel },
    TabClose { tab: Tid },
    ViewOpen { view: crate::tabs::Kind, pane: Option<Pid> },
    PaneSplit { pane: Option<Pid>, side: Option<Side> },
    PaneClose { pane: Pid },
    PanelSet { rail: Option<bool>, right: Option<bool> },
    ScrollTo { pane: Option<Pid>, to: To },
}

fn bad(message: impl Into<String>) -> Failure {
    Failure::new(Fault::plain(Wire::BadParams), message)
}

/// A call's args, as its Spec names them.
struct Args {
    got: Map<String, Value>,
}

impl Args {
    /// `call`'s args against `spec`: every key one of its args; the CLI's
    /// words (`_`) its positionals, in order; `--pane` its `pane`; none
    /// given twice; every required one given.
    fn read(spec: &Spec, call: &DeskCall) -> Result<Args, Failure> {
        let id = spec.id;
        let takes = |name: &str| spec.args.iter().any(|a| a.name == name);
        let mut got = Map::new();
        for (k, v) in call.args.iter().filter(|(k, _)| *k != "_") {
            if !takes(k) {
                return Err(bad(format!("{k}: not an arg of {id} (synaps-desk help {id})")));
            }
            got.insert(k.clone(), v.clone());
        }
        if let Some(words) = call.args.get("_") {
            let Value::Array(words) = words else { return Err(bad("_: the positional words, a list")) };
            let mut slots = spec.args.iter().filter(|a| a.positional);
            for w in words {
                let Some(a) = slots.next() else { return Err(bad(format!("{id}: too many positional words"))) };
                if got.insert(a.name.into(), w.clone()).is_some() {
                    return Err(bad(format!("{}: given twice", a.name)));
                }
            }
        }
        let target = call.target.clone().unwrap_or_default();
        if let Some(p) = target.pane {
            if !takes("pane") {
                return Err(bad(format!("{id} takes no --pane")));
            }
            let p = Value::String(p.to_string());
            if got.get("pane").is_some_and(|v| *v != p) {
                return Err(bad("pane: given twice, as two panes"));
            }
            got.insert("pane".into(), p);
        }
        if target.tab.is_some() && !takes("tab") {
            return Err(bad(format!("{id} takes no --tab")));
        }
        if let Some(a) = spec.args.iter().find(|a| a.required && !got.contains_key(a.name)) {
            return Err(bad(format!("{id} takes <{}>", a.name)));
        }
        Ok(Args { got })
    }

    /// Arg `name`'s word, if given.
    fn text(&self, name: &str) -> Result<Option<&str>, Failure> {
        match self.got.get(name) {
            None => Ok(None),
            Some(Value::String(s)) => Ok(Some(s)),
            Some(_) => Err(bad(format!("{name}: a word"))),
        }
    }

    /// The pane, if given: `p<n>`.
    fn pane(&self) -> Result<Option<Pid>, Failure> {
        let Some(s) = self.text("pane")? else { return Ok(None) };
        Pid::parse(s).map(Some).ok_or_else(|| bad(format!("pane: {s:?} isn't a pane (p<n>: state names them)")))
    }

    /// Arg `name`, one of `words`' words: what it stands for.
    fn pick<T: Copy>(&self, name: &str, words: &[(&str, T)]) -> Result<Option<T>, Failure> {
        let Some(s) = self.text(name)? else { return Ok(None) };
        match words.iter().find(|(w, _)| *w == s) {
            Some((_, t)) => Ok(Some(*t)),
            None => Err(bad(format!("{name}: {}", words.iter().map(|(w, _)| *w).collect::<Vec<_>>().join(" or ")))),
        }
    }

    /// `scroll.to`'s `<to>`: `top`, `bottom` or `item:<id>`.
    fn to(&self) -> Result<To, Failure> {
        let wrong = || bad("to: top, bottom or item:<id>");
        match self.text("to")?.ok_or_else(wrong)? {
            "top" => Ok(To::Top),
            "bottom" => Ok(To::Bottom),
            s => {
                let id = s.strip_prefix("item:").filter(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()));
                id.and_then(|n| n.parse().ok()).map(To::Item).ok_or_else(wrong)
            }
        }
    }
}

/// `call` as its Spec reads it: `bad_params` if it can't be; `unsupported:
/// phase` for a verb this desk doesn't route yet.
pub(crate) fn asked(call: &DeskCall) -> Result<Asked, Failure> {
    let cmd = call.cmd.as_str();
    let Some(spec) = SPECS.iter().find(|s| s.id == cmd) else {
        return Err(Failure::new(Fault::plain(Wire::Internal), format!("{cmd} isn't in the registry")));
    };
    let a = Args::read(spec, call)?;
    Ok(match cmd {
        "pane.split" => Asked::PaneSplit { pane: a.pane()?, side: a.pick("side", &SIDES)? },
        "pane.close" => Asked::PaneClose { pane: a.pane()?.ok_or_else(|| bad("pane.close takes <pane>"))? },
        "panel.set" => Asked::PanelSet { rail: a.pick("rail", &OPEN)?, right: a.pick("right", &OPEN)? },
        "scroll.to" => Asked::ScrollTo { pane: a.pane()?, to: a.to()? },
        _ => return Err(phase(call)),
    })
}

/// `call`'s verb isn't run in this phase of the desk: the answer every
/// verb got before D2a-3 (`Reads::run`'s default).
fn phase(call: &DeskCall) -> Failure {
    Failure::new(Fault::with(Wire::Unsupported, WireWhy::Phase), format!("{} comes in a later phase of the desk", call.cmd.as_str()))
}

/// A refusal of the desk's, as the wire says it (§3.5): `pane` names the
/// pane the call acted on (none: the window).
pub(crate) fn refused(r: Refusal, pane: Option<Pid>) -> Failure {
    let code = match r.code {
        Code::NotAllowed => Wire::NotAllowed,
        Code::Busy => Wire::Busy,
        Code::Full => Wire::Full,
        Code::NotFound => Wire::NotFound,
        Code::Unsupported => Wire::Unsupported,
        Code::BadParams => Wire::BadParams,
        Code::Internal => Wire::Internal,
    };
    let at = pane.map_or_else(|| "the pane".to_string(), |p| p.to_string());
    let (why, message) = match r.why {
        Why::FocusedPane => {
            (Some(WireWhy::FocusedPane), format!("{at} is the focused pane, the user's: name another with --pane, or split one off"))
        }
        Why::NeedsYou => (Some(WireWhy::NeedsYou), "what it changes needs the user (a prompt or a question): wait for them".into()),
        Why::UnsentText => (Some(WireWhy::UnsentText), format!("{at} holds text the user hasn't sent")),
        Why::Gesture => {
            (Some(WireWhy::Gesture), "the user is in the middle of something (a press, a drag, a menu, the palette, a flight)".into())
        }
        Why::Restoring => (Some(WireWhy::Restoring), "the window is still restoring its tabs".into()),
        Why::Pointer => (Some(WireWhy::Pointer), "the user's pointer is over what it would change".into()),
        Why::Fold => (Some(WireWhy::Fold), "it would fold or unfold the split, or change which panes are drawn".into()),
        Why::NoRoom => {
            (Some(WireWhy::NoRoom), "no room: a pane would go under its minimum, or a side can't open without folding the other".into())
        }
        Why::Panes => (None, "nine panes is the most a window has".into()),
        Why::Attachments => (Some(WireWhy::Attachments), "agents hold as many chats released as they may: wait for them to land".into()),
        Why::Pane => (None, format!("{at} isn't open in this window: read state")),
        Why::Item => (None, format!("that item isn't in {at}'s transcript")),
        Why::Tab => (None, format!("that tab isn't in {at}: read state")),
        Why::NotLive => {
            (Some(WireWhy::NotLive), "that chat isn't live in the daemon's list, nor open in another pane: list sessions".into())
        }
        Why::RevealsNotLive => (Some(WireWhy::RevealsNotLive), "closing that tab would show a chat that isn't live".into()),
        Why::SplitOff => (Some(WireWhy::SplitOff), "split panes are off in this window's settings: ask the user".into()),
        Why::RailOrRight => (None, "panel.set takes --rail, --right or both".into()),
        Why::Tripwire => (None, "the desk stopped a command an agent may not send; nothing of it was sent (audited)".into()),
    };
    Failure::new(Fault::new(code, why).unwrap_or_else(|| Fault::plain(Wire::Internal)), message)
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
        if !self.verbs_live {
            return Err(phase(call));
        }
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
        Ok(Receipt { rev: r.rev, target: Ids::new(target, None), ids: Ids::new(made, None), ..Receipt::default() })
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
            // Refused `unsupported: phase` as they're read (D2a-4 routes them).
            Asked::SessionOpen { .. } | Asked::TabShow { .. } | Asked::TabClose { .. } | Asked::ViewOpen { .. } => {
                return Err(Failure::new(Fault::plain(Wire::Internal), "not routed yet"));
            }
        })
    }
}

#[cfg(test)]
#[path = "control_route_tests.rs"]
mod tests;
