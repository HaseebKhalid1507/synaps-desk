//! app-control family 2's oracle (DESIGN v4.1 §6 "Effects and input,
//! segmented differential": the oracle): every form of every mutating
//! verb an agent has is admitted and refused at least once through
//! `AppView::agent`, and that coverage is asserted against the Spec
//! table, `session.open`'s two forms each on its own (`--pane` and
//! `--split`: [`Verb::SessionOpen`], [`Verb::SessionSplit`]; Shady #238
//! R1, d2-remaining 3e and 3f). Each admitted
//! step is checked as the oracle says:
//! - the plan within the Spec, and the observed strips and layout within
//!   the plan (`AppView::agent`'s own test-build oracle);
//! - the observed hit-region bounds within the plan: the first frame
//!   after finds nothing moved that the plan didn't list
//!   (`reaim::Aims::unplanned`, §4.4 "checked by observation");
//! - every daemon command within the plan: one new attach at the daemon
//!   exactly when the plan has ATTACH, and a detach on one of the
//!   daemon's open attachments exactly when it has DETACH; none
//!   otherwise.
//! - the user's destination `D` (the focused pane, its tab, the element
//!   with the keys, its list's scroll anchor), the unread set and seen
//!   baselines, and the fold: identical after the step and after its
//!   landing (§6, "after every agent step and agent-origin landing").
//!
//! Each refused step changes nothing: no attach, no detach, the same `rev`.

use std::io::BufRead as _;
use std::sync::mpsc;
use std::time::Duration;

use gpui_kit::{AnyWindowHandle, AppContext as _, Entity, TestAppContext};

use super::nav_tests::{C, D as D_CHAT, a_and_b_and_more, tab_of};
use super::policy::{FOCUSED_PANE, Refusal};
use super::ui_tests::{P0, P1, agent};
use super::*;
use crate::commands::{Effects, SPECS};
use crate::split_motion_tests::{B, Conn, attached, frame};
use crate::test_waits;

/// A verb's form: its Spec's id, and whether it is that Spec's split
/// (`session.open --split`, the Spec's `split` arg). Every variant is
/// named here: one added can't go uncounted.
pub(super) fn form(v: &Verb) -> Form {
    match v {
        Verb::SessionSplit { .. } => (v.id(), true),
        Verb::SessionOpen { .. }
        | Verb::TabShow { .. }
        | Verb::TabClose { .. }
        | Verb::ViewOpen { .. }
        | Verb::PaneSplit { .. }
        | Verb::PaneClose { .. }
        | Verb::PanelSet { .. }
        | Verb::ScrollTo { .. }
        | Verb::Misbehave { .. } => (v.id(), false),
    }
}

/// A Spec's id, and whether its `split` arg is given.
pub(super) type Form = (&'static str, bool);

/// The forms the Spec table gives an agent: each Spec with an agent
/// variant that changes the window, and, for one with a `split` arg,
/// its split too. Nine: the eight verbs and `session.open --split`.
pub(super) fn forms() -> Vec<Form> {
    let mut all = Vec::new();
    for s in SPECS.iter().filter(|s| s.agent.as_ref().is_some_and(|a| a.effects != Effects::READ)) {
        all.push((s.id, false));
        if s.args.iter().any(|a| a.name == "split") {
            all.push((s.id, true));
        }
    }
    assert_eq!(all.len(), 9, "the D2 verbs' forms: {all:?}");
    assert_eq!(all.iter().filter(|f| f.1).collect::<Vec<_>>(), [&("session.open", true)], "the one split form: {all:?}");
    all
}

/// What the test saw of each form: admitted, refused.
#[derive(Debug, Default)]
pub(super) struct Coverage(pub(super) Vec<(Form, bool)>);

impl Coverage {
    /// `verb` admitted (`true`) or refused.
    pub(super) fn saw(&mut self, verb: &Verb, admitted: bool) {
        self.0.push((form(verb), admitted));
    }

    /// How many times `form` was admitted (`true`) or refused.
    pub(super) fn count(&self, form: Form, admitted: bool) -> usize {
        self.0.iter().filter(|&&s| s == (form, admitted)).count()
    }

    /// Every form the Spec table gives an agent, both ways.
    fn assert_whole(&self) {
        for f in forms() {
            for admitted in [true, false] {
                let name = if f.1 { format!("{} --split", f.0) } else { f.0.to_string() };
                assert!(self.count(f, admitted) > 0, "{name} never {}: {self:?}", if admitted { "admitted" } else { "refused" });
            }
        }
    }
}

/// The oracle's world for one step: the window, the daemon's attaches,
/// the events, and what was covered.
struct Step<'a> {
    cx: &'a mut TestAppContext,
    w: AnyWindowHandle,
    view: &'a Entity<AppView>,
    attaches: &'a mpsc::Receiver<Conn>,
    events: &'a async_channel::Receiver<synaps_client::Event>,
    seen: Coverage,
    /// The daemon's ends of its attachments (A's, B's, the steps'), kept
    /// open.
    conns: Vec<Conn>,
}

/// What the user's turn holds: their destination `D` (I4: the focused
/// element and pane, that pane's current tab, tab list, Find bar and
/// scroll anchor), the read book, the fold.
#[derive(Debug, PartialEq)]
pub(super) struct D {
    focused: PaneId,
    tab: Option<u64>,
    tabs: Vec<u64>,
    find: bool,
    keys: Option<gpui_kit::FocusHandle>,
    pub(super) anchor: Anchor,
    book: crate::readbook::Book,
    folded: bool,
}

/// A pane's scroll anchor (I4): following the tail, or its top item. An
/// allowed resize may reflow pixel offsets, never this. Following is the
/// list's own state, not where its end is drawn: a list that fits its
/// pane is at its top and its end at once, and a resize may say either.
#[derive(Debug, PartialEq)]
pub(super) enum Anchor {
    Tail,
    Top(usize),
}

pub(super) fn d(cx: &mut TestAppContext, w: AnyWindowHandle, view: &Entity<AppView>) -> D {
    cx.update_window(w, |_, window, cx| {
        view.update(cx, |v, cx| D {
            focused: v.panes.focused,
            tab: v.model.tabs.current().map(|t| t.id),
            tabs: v.model.tabs.iter().map(|t| t.id).collect(),
            find: v.panes.cur.search.open,
            keys: window.focused(cx),
            anchor: if v.panes.cur.list.is_following_tail() {
                Anchor::Tail
            } else {
                Anchor::Top(v.panes.cur.list.logical_scroll_top().item_ix)
            },
            book: v.model.read.snapshot(),
            folded: crate::layout::effective(&v.layout_in(v.fx.scale())).folded,
        })
    })
    .expect("the window")
}

/// How many of the daemon's open attachments `conns` were left since
/// last asked (a `Detach` frame each), within `wait`.
fn detaches(conns: &mut [Conn], wait: Duration) -> usize {
    let mut n = 0;
    for c in conns.iter_mut() {
        let _ = c.r.get_ref().set_read_timeout(Some(wait));
        let mut line = String::new();
        while matches!(c.r.read_line(&mut line), Ok(k) if k > 0) {
            if line.to_ascii_lowercase().contains("\"detach\"") {
                n += 1;
            }
            line.clear();
        }
    }
    n
}

impl Step<'_> {
    /// `verb` admitted: its plan's attach and only it at the daemon (a
    /// chat it attaches lands as `answer`), and nothing moved unplanned.
    fn admits(&mut self, verb: Verb, answer: Option<&str>) -> Receipt {
        let before = d(self.cx, self.w, self.view);
        let r = agent(self.cx, self.w, self.view, &verb).unwrap_or_else(|e| panic!("{verb:?} refused: {e:?}"));
        assert_eq!(r.cmd, form(&verb).0, "{verb:?}: its receipt's command");
        self.seen.saw(&verb, true);
        assert_eq!(d(self.cx, self.w, self.view), before, "{verb:?}: the user's D, read book and fold, after the step");
        if r.effects.has(Effects::ATTACH) {
            let mut c = self.attaches.recv_timeout(Duration::from_secs(5)).unwrap_or_else(|_| panic!("{verb:?}: its attach"));
            if let Some(chat) = answer {
                c.send(attached(chat, None));
                let (view, chat) = (self.view.clone(), chat.to_string());
                test_waits::feed(self.cx, self.w, &view, self.events, "the landing", move |v| {
                    v.panes.iter().any(|p| v.model.lives[p.live].is_active(&chat))
                });
                assert_eq!(d(self.cx, self.w, self.view), before, "{verb:?}: the user's D, read book and fold, after its landing");
            }
            self.conns.push(c);
        }
        frame(self.cx, self.w);
        assert!(self.attaches.recv_timeout(Duration::from_millis(200)).is_err(), "{verb:?}: an attach the plan didn't have");
        let left = detaches(&mut self.conns, Duration::from_millis(200));
        assert_eq!(left, usize::from(r.effects.has(Effects::DETACH)), "{verb:?}: the daemon's detaches, as the plan's");
        let unplanned = self.view.read_with(self.cx, |v, _| v.aims.unplanned.clone());
        assert_eq!(unplanned, vec![], "{verb:?}: moved what the plan didn't list");
        // The next step's own: the pointer gone, every flight landed.
        self.view.update(self.cx, |v, _| v.lane.pointer = None);
        frame(self.cx, self.w);
        r
    }

    /// `verb` refused as `why`, and nothing changed: the layout (`rev`),
    /// the user's D, read book and fold (after the call, and after the
    /// next frame drawn: Shady #258 R2), and nothing at the daemon.
    fn refuses(&mut self, verb: Verb, why: Refusal) {
        let rev = self.view.read_with(self.cx, |v, _| v.rev());
        let before = d(self.cx, self.w, self.view);
        let e = agent(self.cx, self.w, self.view, &verb).expect_err("refused");
        assert_eq!(e, why, "{verb:?}");
        self.seen.saw(&verb, false);
        assert_eq!(self.view.read_with(self.cx, |v, _| v.rev()), rev, "{verb:?}: refused, and nothing changed");
        assert_eq!(d(self.cx, self.w, self.view), before, "{verb:?}: refused, and the user's D, read book and fold, as they were");
        frame(self.cx, self.w);
        assert_eq!(d(self.cx, self.w, self.view), before, "{verb:?}: refused, and the user's D, read book and fold, after its frame");
        assert!(self.attaches.recv_timeout(Duration::from_millis(100)).is_err(), "{verb:?}: refused, and no attach");
        assert_eq!(detaches(&mut self.conns, Duration::from_millis(100)), 0, "{verb:?}: refused, and no detach");
    }
}

#[gpui_kit::test]
fn every_verb_is_admitted_and_refused_and_each_admitted_step_is_within_its_plan(cx: &mut TestAppContext) {
    let ((w, view, _client, a, b, events), attaches) = a_and_b_and_more(cx, "f2-oracle");
    let mut s = Step { cx, w, view: &view, attaches: &attaches, events: &events, seen: Coverage::default(), conns: vec![a, b] };
    assert_eq!(detaches(&mut s.conns, Duration::from_millis(100)), 0, "the harness's own");
    // pane.split: admitted beside the user; refused while split panes are off.
    let p2 = s.admits(Verb::PaneSplit { pane: P1, side: Some(crate::split::Side::Down) }, None).pane.expect("its new pane");
    s.view.update(s.cx, |v, _| v.app_settings.split = false);
    s.refuses(Verb::PaneSplit { pane: P1, side: None }, SPLIT_OFF);
    s.view.update(s.cx, |v, _| v.app_settings.split = true);
    // pane.close: the agent's pane, yes; the user's focused one, no.
    s.refuses(Verb::PaneClose { pane: P0 }, FOCUSED_PANE);
    s.admits(Verb::PaneClose { pane: p2 }, None);
    // panel.set: a side, yes; neither side named, no.
    let rail = s.view.read_with(s.cx, |v, _| v.panels.rail_collapsed);
    s.admits(Verb::PanelSet { rail: Some(rail), right: None }, None);
    s.refuses(Verb::PanelSet { rail: None, right: None }, NO_SIDE);
    // scroll.to: P1, yes; the focused pane, no.
    s.admits(Verb::ScrollTo { pane: P1, to: To::Top }, None);
    s.refuses(Verb::ScrollTo { pane: P0, to: To::Bottom }, FOCUSED_PANE);
    // session.open: a live chat into P1 (its attach, its landing); one
    // not in the daemon's list, no.
    s.admits(Verb::SessionOpen { session: C.into(), pane: P1 }, Some(C));
    s.refuses(Verb::SessionOpen { session: "20261121-020000-eeee".into(), pane: P1 }, NOT_LIVE);
    // session.open --split: split panes off, no (`pane.split`'s own
    // gate); a chat not live, no (`session.open`'s); D, live and on no
    // store, in a new pane below P1, yes (the split, D's attach, its
    // landing). Refused first: D open, its split would be answered as
    // open already (§3.3), no gate asked. The new pane closed again: the
    // steps after see two panes.
    s.view.update(s.cx, |v, _| v.app_settings.split = false);
    s.refuses(Verb::SessionSplit { session: D_CHAT.into(), pane: P1, side: None }, SPLIT_OFF);
    s.view.update(s.cx, |v, _| v.app_settings.split = true);
    let side = Some(crate::split::Side::Right);
    s.refuses(Verb::SessionSplit { session: "20261121-020000-eeee".into(), pane: P1, side }, NOT_LIVE);
    let split = Verb::SessionSplit { session: D_CHAT.into(), pane: P1, side: Some(crate::split::Side::Down) };
    let p3 = s.admits(split, Some(D_CHAT)).pane.expect("its new pane");
    s.admits(Verb::PaneClose { pane: p3 }, None);
    // tab.show: B's tab back in P1 (B's attach, its landing); P0's, no.
    let (b_tab, a_tab) = (tab_of(s.cx, s.view, P1, B), tab_of(s.cx, s.view, P0, crate::split_motion_tests::A));
    s.admits(Verb::TabShow { pane: P1, tab: b_tab }, Some(B));
    s.refuses(Verb::TabShow { pane: P0, tab: a_tab }, FOCUSED_PANE);
    // tab.close: C's tab in P1, not shown; one that isn't there, no.
    let c_tab = tab_of(s.cx, s.view, P1, C);
    s.admits(Verb::TabClose { pane: P1, tab: c_tab }, None);
    s.refuses(Verb::TabClose { pane: P1, tab: c_tab }, NO_TAB);
    // view.open: Usage in P1; Settings, open nowhere, in the focused pane,
    // no (Usage there would be answered as open already, in P1).
    s.admits(Verb::ViewOpen { kind: crate::tabs::Kind::Usage, pane: P1 }, None);
    s.refuses(Verb::ViewOpen { kind: crate::tabs::Kind::Settings, pane: P0 }, FOCUSED_PANE);
    s.seen.assert_whole();
}
