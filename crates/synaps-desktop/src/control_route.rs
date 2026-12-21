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
//!   pane the window's names give it, `t7` the tab, or `not_found`. A pane
//!   verb with no `--pane` acts on the focused pane, as the user's key
//!   would: `pane.split` splits it, and the others are refused
//!   `not_allowed: focused_pane`. A tab given relatively (`--nth N`,
//!   `--next`, `--prev`, `--last`, or `--tab next`…) is the pane's tab that
//!   many from its visible one, wrapping as Ctrl+Tab does; the receipt
//!   names the tab it was.
//! - **A commit** is [`Ran::Committed`]: its `rev` the view's, right after
//!   the commit ([`AppView::agent`]'s); its target the pane (and tab) acted
//!   on, as named before it; what it made or used, named in the same turn:
//!   a split's new pane, `session.open`'s pane and tab, `view.open`'s.
//!   `already_open` when the chat or view was open already and nothing
//!   changed; `session.open`'s `attach` is `pending` until its attach lands
//!   (`landed`, `failed: <why>`). The table keeps the receipt, its attach
//!   told when it lands ([`AppView::control_landed`]), so a replay answers
//!   it as it is now.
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
//! `view.open`) are D2b-2's [`Verb`]s; `session.open --split` is one
//! [`Verb::SessionSplit`], planned and committed whole.
//!
//! [`Ran::Committed`]: synaps_client::control::Ran::Committed
#![cfg_attr(not(unix), allow(dead_code, reason = "no control lane on Windows before D6: nothing there takes a turn"))]

use cards_spec::control::frame::{DeskCall, Failure};
use cards_spec::control::target::{Chat, TabSel};
use cards_spec::control::{Code as Wire, Fault, PaneId as Pid, TabId as Tid, Why as WireWhy};
use gpui_kit::{App, Context, Window};
use serde_json::{Map, Value};
use synaps_client::control::table::{Attach, Failed, Ids, Receipt};

use crate::app::AppView;
use crate::commands::{SPECS, Spec};
use crate::control::policy::{Code, Refusal, UNKNOWN_INPUT, Why};
use crate::control::{Landing, MOVED, To, Verb};
use crate::pane::{Pane, PaneId};
use crate::split::Side;
use crate::tabs::Kind;

/// `pane.split --side`'s words.
pub(crate) const SIDES: [(&str, Side); 2] = [("right", Side::Right), ("down", Side::Down)];
/// `panel.set --rail` and `--right`'s words (`true`: open).
pub(crate) const OPEN: [(&str, bool); 2] = [("open", true), ("closed", false)];
/// `view.open`'s words.
pub(crate) const VIEWS: [(&str, Kind); 2] = [("settings", Kind::Settings), ("usage", Kind::Usage)];
/// `tab.show --nth`'s most, as its Spec takes it (Ctrl+1–8).
pub(crate) const NTH_MAX: u32 = 8;

/// A verb call as its Spec reads it, its wire names not yet resolved.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Asked {
    SessionOpen { chat: String, pane: Option<Pid>, split: Option<Side> },
    TabShow { pane: Option<Pid>, tab: TabSel },
    TabClose { tab: Tid },
    ViewOpen { view: Kind, pane: Option<Pid> },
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
        if let Some(t) = target.tab {
            if !takes("tab") {
                return Err(bad(format!("{id} takes no --tab")));
            }
            let t = Value::String(t.to_string());
            if got.get("tab").is_some_and(|v| *v != t) {
                return Err(bad("tab: given twice, as two tabs"));
            }
            got.insert("tab".into(), t);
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

    /// Flag `name`: absent is false; `true` (the CLI's `--next`) or `false`,
    /// typed or as text.
    fn flag(&self, name: &str) -> Result<bool, Failure> {
        match self.got.get(name) {
            None => Ok(false),
            Some(Value::Bool(b)) => Ok(*b),
            Some(Value::String(s)) if s == "true" => Ok(true),
            Some(Value::String(s)) if s == "false" => Ok(false),
            Some(_) => Err(bad(format!("{name}: a flag, true or false"))),
        }
    }

    /// `--nth`, from 1 to [`NTH_MAX`], typed or as the CLI's text.
    fn nth(&self) -> Result<Option<u32>, Failure> {
        let n = match self.got.get("nth") {
            None => return Ok(None),
            Some(Value::Number(n)) => n.as_u64(),
            Some(Value::String(s)) if !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit()) => s.parse().ok(),
            Some(_) => None,
        };
        match n.and_then(|n| u32::try_from(n).ok()) {
            Some(n @ 1..=NTH_MAX) => Ok(Some(n)),
            _ => Err(bad(format!("nth: a whole number from 1 to {NTH_MAX}"))),
        }
    }

    /// `tab.show`'s tab: one of `<tab>` (or `--tab`), `--nth`, `--next`,
    /// `--prev` and `--last`.
    fn tab_sel(&self) -> Result<TabSel, Failure> {
        let mut given = Vec::new();
        if let Some(s) = self.text("tab")? {
            given.push(TabSel::parse(s).ok_or_else(|| bad(format!("tab: {s:?} isn't a tab (t<n>, next, prev, last or nth:<n>)")))?);
        }
        if let Some(n) = self.nth()? {
            given.push(TabSel::Nth(n));
        }
        for (name, sel) in [("next", TabSel::Next), ("prev", TabSel::Prev), ("last", TabSel::Last)] {
            if self.flag(name)? {
                given.push(sel);
            }
        }
        match given[..] {
            [one] => Ok(one),
            [] => Err(bad("tab.show takes <tab>, --nth, --next, --prev or --last")),
            _ => Err(bad("tab.show takes one of <tab>, --nth, --next, --prev and --last")),
        }
    }

    /// `tab.close`'s tab, by its name: `t<n>`.
    fn tab_id(&self) -> Result<Tid, Failure> {
        let s = self.text("tab")?.ok_or_else(|| bad("tab.close takes <tab>"))?;
        Tid::parse(s).ok_or_else(|| bad(format!("tab: {s:?} isn't a tab's name (t<n>: state names them)")))
    }

    /// `session.open`'s chat: a session's id or a chat's name.
    fn chat(&self) -> Result<String, Failure> {
        let s = self.text("chat")?.ok_or_else(|| bad("session.open takes <chat>"))?;
        Chat::parse(s).map(|c| c.as_str().to_string()).ok_or_else(|| bad(format!("chat: {s:?} isn't a chat's id or name")))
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
        "session.open" => Asked::SessionOpen { chat: a.chat()?, pane: a.pane()?, split: a.pick("split", &SIDES)? },
        "tab.show" => Asked::TabShow { pane: a.pane()?, tab: a.tab_sel()? },
        "tab.close" => Asked::TabClose { tab: a.tab_id()? },
        "view.open" => Asked::ViewOpen { view: a.pick("view", &VIEWS)?.ok_or_else(|| bad("view.open takes <view>"))?, pane: a.pane()? },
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
/// A waiting call's verdict, nothing run ([`AppView::control_verdict`]).
pub(crate) type Verdict = Result<(), (Fault, bool)>;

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
        Why::InputUnknown => (
            Some(WireWhy::Gesture),
            "whether the user holds a pointer button isn't known yet (control started since they last moved it): wait for the pointer"
                .into(),
        ),
        Why::KeysUnknown => {
            (Some(WireWhy::Gesture), "where the user's keys are isn't drawn yet (they just moved): wait for the next frame".into())
        }
        Why::Attaching => (Some(WireWhy::Attaching), format!("the user's own attach is on its way in {at}: wait for it to land")),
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
        let aimed = self.control_aim(call)?;
        let r = self.agent(aimed.verb.clone(), window, cx).map_err(|r| refused(r, aimed.pane))?;
        self.control_names();
        let v: &AppView = self;
        let name = |p: PaneId| v.panes.get(p).and_then(|p| v.ctl_names.pane(p));
        let tab_name = |p: PaneId, t: Option<u64>| name(p).zip(t).and_then(|(n, t)| v.ctl_names.tab(n, t));
        let mut kept = Receipt { rev: r.rev, target: Ids::new(aimed.pane, aimed.tab), already_open: r.already_open, ..Receipt::default() };
        match &aimed.verb {
            Verb::PaneSplit { .. } => kept.ids = Ids::new(r.pane.and_then(name), None),
            Verb::SessionOpen { session, pane } | Verb::SessionSplit { session, pane, .. } => {
                // Open already: its pane. A split: the new one.
                let at = r.pane.unwrap_or(*pane);
                kept.ids = Ids::new(name(at), tab_name(at, r.tab));
                if !r.already_open {
                    kept.attach = v.attach_of(at, r.tab, session);
                }
            }
            Verb::TabShow { .. } => kept.ids = kept.target,
            Verb::ViewOpen { kind, pane } => {
                let at = r.pane.unwrap_or(*pane);
                let tab = v.panes.get(at).and_then(|p| v.tabs_of(p).iter().find(|t| t.kind == *kind).map(|t| t.id));
                kept.ids = Ids::new(name(at), tab_name(at, tab));
            }
            _ => {}
        }
        Ok(kept)
    }

    /// `call` read, its `--if-rev` compared and its names resolved now:
    /// the verb it asks for and what it acts on.
    fn control_aim(&self, call: &DeskCall) -> Result<Aimed, Failure> {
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
        self.control_verb(asked)
    }

    /// What waiting `call` would get if it ran now, nothing run (§4.4):
    /// aimed, planned and judged by the gates as [`AppView::control_run`]
    /// is before it commits; `Ok` if it would commit, else its fault and
    /// whether G4 holds it for the buttons not known alone (6b-3: the
    /// chip's note). The pump runs the waiting calls again when one's
    /// verdict changes (Shady #244 R2): whatever its plan or a gate reads
    /// changed, not a list of those.
    pub(crate) fn control_verdict(&self, call: &DeskCall, window: &mut Window, cx: &mut App) -> Verdict {
        let aimed = self.control_aim(call).map_err(|f| (f.fault, false))?;
        self.judged(&aimed.verb, window, cx).map_err(|r| (refused(r, aimed.pane).fault, r == UNKNOWN_INPUT))
    }

    /// `session.open`'s attach into pane `pane`'s tab `tab`, as its receipt
    /// says it now (§3.5): the one this turn sent, pending; none sent and
    /// the pane's store has the chat, landed; the store's own on its way,
    /// pending (told as the store takes its answer:
    /// [`AppView::agent_landing`]).
    fn attach_of(&self, pane: PaneId, tab: Option<u64>, session: &str) -> Attach {
        if let Some((seq, ..)) = self.lane.sent.iter().rev().find(|(_, p, t)| (*p, *t) == (pane, tab)) {
            return Attach::Pending(*seq);
        }
        let Some(p) = self.panes.get(pane) else { return Attach::None };
        let l = &self.model.lives[p.live];
        match l.wanted {
            _ if l.is_active(session) => Attach::Landed,
            Some(seq) if l.is_wanted(session) => Attach::Pending(seq),
            _ => Attach::None,
        }
    }

    /// Attach `seq` landed as `how`: the lane's receipts waiting on it say
    /// so from now on (§3.5), first answer or replay. `how` is asked only
    /// if someone listens: with no lane and no turn holding its state
    /// (never enabled, or its state gone), nothing is computed (§1.7).
    pub(crate) fn control_landed(&mut self, seq: u64, how: impl FnOnce(&Self) -> Landing) {
        if self.ctl.is_none() && self.ctl_landed.is_none() {
            return;
        }
        let attach = match how(&*self) {
            Landing::Landed => Attach::Landed,
            Landing::Superseded => Attach::Failed(Failed::Superseded),
            Landing::Failed(why) if why == MOVED => Attach::Failed(Failed::Moved),
            Landing::Failed(_) => Attach::Failed(Failed::Detached),
        };
        // The window's clock, the desk's turns' (a landing's audit time).
        let now = self.gate_now();
        match (self.ctl.as_mut(), self.ctl_landed.as_mut()) {
            // A reply held for it is due: the pump answers it. Its audit
            // line, if it makes one, goes to the file now (`Ctl::landed`).
            (Some(c), _) => c.landed(now, seq, attach),
            // A lane turn holds the state: it hands this on.
            (None, Some(held)) => held.push((seq, attach)),
            (None, None) => {}
        }
    }

    /// `asked`'s names resolved now: the verb, and the pane and tab it acts
    /// on as the wire names them (none: the window's sides).
    fn control_verb(&self, asked: Asked) -> Result<Aimed, Failure> {
        let pane = |named: Option<Pid>| self.control_pane(named);
        let aimed = |verb: Verb, pane: Option<Pid>| Aimed { verb, pane, tab: None };
        Ok(match asked {
            Asked::SessionOpen { chat, pane: p, split } => {
                let (at, n) = pane(p)?;
                // A chat's name, as `state --sessions` lists it: its id.
                let session = self
                    .model
                    .sessions
                    .iter()
                    .find(|s| s.id == chat || s.name.as_deref() == Some(chat.as_str()))
                    .map_or(chat, |s| s.id.clone());
                match split {
                    Some(side) => aimed(Verb::SessionSplit { session, pane: at.id, side: Some(side) }, Some(n)),
                    None => aimed(Verb::SessionOpen { session, pane: at.id }, Some(n)),
                }
            }
            Asked::TabShow { pane: p, tab } => {
                let (at, n, id) = match tab {
                    TabSel::Id(t) => {
                        // Given with its pane too: that pane's, or none.
                        let given = p.map(|_| self.control_pane(p)).transpose()?;
                        match (self.ctl_names.tab_named(self, t), given) {
                            (Some((at, id)), None) => (at, self.ctl_names.pane(at).ok_or_else(no_name)?, id),
                            (Some((at, id)), Some((g, n))) if at.id == g.id => (at, n, id),
                            (_, given) => return Err(refused(crate::control::NO_TAB, given.map(|g| g.1))),
                        }
                    }
                    rel => {
                        let (at, n) = pane(p)?;
                        let id = relative(self.tabs_of(at), rel).ok_or_else(|| refused(crate::control::NO_TAB, Some(n)))?;
                        (at, n, id)
                    }
                };
                Aimed { verb: Verb::TabShow { pane: at.id, tab: id }, pane: Some(n), tab: self.ctl_names.tab(n, id) }
            }
            Asked::TabClose { tab } => {
                let (at, id) = self.ctl_names.tab_named(self, tab).ok_or_else(|| refused(crate::control::NO_TAB, None))?;
                let n = self.ctl_names.pane(at).ok_or_else(no_name)?;
                Aimed { verb: Verb::TabClose { pane: at.id, tab: id }, pane: Some(n), tab: Some(tab) }
            }
            Asked::ViewOpen { view, pane: p } => {
                let (at, n) = pane(p)?;
                aimed(Verb::ViewOpen { kind: view, pane: at.id }, Some(n))
            }
            Asked::PaneSplit { pane: p, side } => {
                let (at, n) = pane(p)?;
                aimed(Verb::PaneSplit { pane: at.id, side }, Some(n))
            }
            Asked::PaneClose { pane: p } => {
                let (at, n) = pane(Some(p))?;
                aimed(Verb::PaneClose { pane: at.id }, Some(n))
            }
            Asked::PanelSet { rail, right } => aimed(Verb::PanelSet { rail, right }, None),
            Asked::ScrollTo { pane: p, to } => {
                let (at, n) = pane(p)?;
                aimed(Verb::ScrollTo { pane: at.id, to }, Some(n))
            }
        })
    }
}

impl AppView {
    /// The pane `named` names (none: the focused pane) and its name: open
    /// now, or `not_found`.
    fn control_pane(&self, named: Option<Pid>) -> Result<(&Pane, Pid), Failure> {
        let p = match named {
            Some(n) => self.ctl_names.pane_named(self, n).ok_or_else(|| refused(crate::control::NOT_FOUND, Some(n)))?,
            None => self.panes.get(self.panes.focused).ok_or_else(|| refused(crate::control::NOT_FOUND, None))?,
        };
        Ok((p, self.ctl_names.pane(p).ok_or_else(no_name)?))
    }
}

/// A call's verb, resolved, and what it acts on as the wire names it.
struct Aimed {
    verb: Verb,
    pane: Option<Pid>,
    tab: Option<Tid>,
}

fn no_name() -> Failure {
    Failure::new(Fault::plain(Wire::Internal), "a pane with no name")
}

/// The tab `rel` names among `tabs`, from the visible one (none visible:
/// from before the first), wrapping as Ctrl+Tab does: its id.
fn relative(tabs: &crate::tabs::Tabs, rel: TabSel) -> Option<u64> {
    let n = tabs.len();
    if n == 0 {
        return None;
    }
    let ix = match (rel, tabs.active()) {
        (TabSel::Next, Some(a)) => (a + 1) % n,
        (TabSel::Next, None) => 0,
        (TabSel::Prev, Some(a)) => (a + n - 1) % n,
        (TabSel::Prev, None) | (TabSel::Last, _) => n - 1,
        (TabSel::Nth(k), _) => usize::try_from(k).ok()?.checked_sub(1)?,
        (TabSel::Id(_), _) => return None,
    };
    tabs.iter().nth(ix).map(|t| t.id)
}

#[cfg(test)]
#[path = "control_route_tests.rs"]
mod tests;
