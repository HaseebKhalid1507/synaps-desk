//! App control's reads of the window (D2a-2): the wire's names for panes
//! and tabs (§2.1), and `state` (§3.4) built as an export (§4.6).
//!
//! - **`rev`** is D2b-1's ([`AppView::rev`], `crate::control`): the
//!   layout signature computed on demand. `state` and every read's answer
//!   carry it.
//! - **Names.** A `PaneId` is the lowest free one, so it is reused (F2):
//!   the wire's `p1`, `p2`, … name a pane's incarnation, its composer's
//!   entity, and are never reused. A tab's `t1`, `t2`, … name a tab id in
//!   its pane's incarnation. Both are settled as a turn begins, from the
//!   window as it is then, never on a user action.
//! - **`state`** is built in one turn, never cached, and is an export:
//!   every string in it is a [`Text`], which only daemon data (chat names,
//!   titles, cwd, labels, a file tab's daemon path) and the desk's host
//!   label can make. Drafts, secret inputs, Find's query and the
//!   settings path have no way in. At most 64 KiB, truncation stated.
#![cfg_attr(not(unix), allow(dead_code, reason = "no control lane on Windows before D6: nothing there takes a turn"))]

use std::collections::HashMap;

use cards_spec::control::frame::Failure;
use cards_spec::control::{Code, Fault, GrantId, PaneId as Pid, STATE_MAX, TabId as Tid};
use gpui_kit::component::input::InputState;
use gpui_kit::*;
use serde::Serialize;
use serde_json::{Map, Value};

use crate::app::{AppView, Side};
use crate::pane::{Pane, PaneId};

#[path = "control_state/text.rs"]
mod text;
pub(crate) use text::Text;
use text::{Listed, Strip};

/// The provenance probe (§4.6 "Tests"): CI's compile-fail step builds it,
/// and the compiler must refuse each of its lines. Never in a build.
#[cfg(feature = "provenance-probe")]
#[path = "control_state/probe.rs"]
mod probe;

/// The chat list's page (`state --sessions`).
pub(crate) const SESSIONS_PAGE: usize = 100;

#[cfg(test)]
thread_local! {
    /// Tests: the tabs `state` read of the window's strips (each one's
    /// name looked up), the tabs it built, and the JSON bytes its room's
    /// checks sized, on this thread.
    pub(crate) static WALKED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    /// Tests: the exports made JSON on this thread.
    pub(crate) static MADE: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    pub(crate) static BUILT: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    pub(crate) static SIZED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// The wire's names (§2.1), never reused within the process.
///
/// Settled as every turn that takes a call begins and again after a verb
/// commits, over every tab of the window (app-control D2's 8a: §5.3's
/// budget on 9 panes × 500 tabs). Unchanged since the last settle, the
/// window's tabs cost one pass over them, nothing hashed; changed, one
/// lookup each. A tab's name is one lookup (`state` names every tab).
#[derive(Debug, Default)]
pub(crate) struct Names {
    /// A pane's incarnation (its id and its composer) and its number.
    panes: Vec<(PaneId, EntityId, u64)>,
    /// A tab's number by its pane's number and its id, with the last
    /// settle that found it.
    tabs: HashMap<(u64, u64), (u64, u64)>,
    /// The window's tabs as the last settle found them, in its order:
    /// each one's pane number and id.
    seen: Vec<(u64, u64)>,
    /// Settles that found the tabs changed.
    epoch: u64,
    next_pane: u64,
    next_tab: u64,
}

impl Names {
    /// Settled against the window as it is now: a pane or tab gone loses
    /// its name for good; a new one gets the next.
    pub(crate) fn settle(&mut self, v: &AppView) {
        let now: Vec<(PaneId, EntityId)> = v.panes.iter().map(|p| (p.id, p.composer.entity_id())).collect();
        self.panes.retain(|(id, e, _)| now.contains(&(*id, *e)));
        for (id, e) in now {
            if self.pane_of(id, e).is_none() {
                self.next_pane += 1;
                self.panes.push((id, e, self.next_pane));
            }
        }
        // The tabs as the last settle found them: nothing more to do.
        let mut at = 0;
        let mut same = true;
        for p in v.panes.iter() {
            let n = self.pane(p).map_or(0, Pid::get);
            for t in v.tabs_of(p).iter() {
                same = same && self.seen.get(at) == Some(&(n, t.id));
                at += 1;
            }
        }
        if same && at == self.seen.len() {
            return;
        }
        self.seen.clear();
        for p in v.panes.iter() {
            let n = self.pane(p).map_or(0, Pid::get);
            self.seen.extend(v.tabs_of(p).iter().map(|t| (n, t.id)));
        }
        // Each one found (a new one named, in the window's order), then
        // those not found go.
        self.epoch += 1;
        let epoch = self.epoch;
        for &k in &self.seen {
            match self.tabs.get_mut(&k) {
                Some(found) => found.1 = epoch,
                None => {
                    self.next_tab += 1;
                    self.tabs.insert(k, (self.next_tab, epoch));
                }
            }
        }
        self.tabs.retain(|_, found| found.1 == epoch);
    }

    fn pane_of(&self, id: PaneId, e: EntityId) -> Option<u64> {
        self.panes.iter().find(|(i, x, _)| (*i, *x) == (id, e)).map(|(_, _, n)| *n)
    }

    fn tab_of(&self, pane: u64, tab: u64) -> Option<u64> {
        self.tabs.get(&(pane, tab)).map(|found| found.0)
    }

    /// Pane `p`'s name, if settled.
    pub(crate) fn pane(&self, p: &Pane) -> Option<Pid> {
        self.pane_of(p.id, p.composer.entity_id()).and_then(Pid::new)
    }

    /// The pane named `p`, if it's open in `v`.
    pub(crate) fn pane_named<'a>(&self, v: &'a AppView, p: Pid) -> Option<&'a Pane> {
        let (id, e, _) = *self.panes.iter().find(|(_, _, n)| *n == p.get())?;
        v.panes.iter().find(|x| (x.id, x.composer.entity_id()) == (id, e))
    }

    /// Tab `tab` of the pane named `pane`.
    pub(crate) fn tab(&self, pane: Pid, tab: u64) -> Option<Tid> {
        self.tab_of(pane.get(), tab).and_then(Tid::new)
    }

    /// The tab named `t` and the pane that has it, if both are open in `v`
    /// as named.
    pub(crate) fn tab_named<'a>(&self, v: &'a AppView, t: Tid) -> Option<(&'a Pane, u64)> {
        let (n, id) = *self.tabs.iter().find(|(_, found)| found.0 == t.get())?.0;
        let p = v.panes.iter().find(|p| self.pane(p).is_some_and(|q| q.get() == n))?;
        v.tabs_of(p).iter().any(|x| x.id == id).then_some((p, id))
    }

    /// Tests: how many panes and tabs are named.
    #[cfg(test)]
    pub(crate) fn named(&self) -> (usize, usize) {
        (self.panes.len(), self.tabs.len())
    }

    /// Tests: how many settles found the tabs changed.
    #[cfg(test)]
    pub(crate) fn rebuilds(&self) -> u64 {
        self.epoch
    }
}

impl AppView {
    /// The kind of element that has the keys (§3.4), by what has the
    /// focus, never its content, never inferred from what a pane shows
    /// (D2 checklist 12, Shady #245 B3.4, #244 R3 part B). Each kind is
    /// the holders it names, by whom they belong to:
    /// - `none`: nothing in the window has it;
    /// - `palette`: the palette's field;
    /// - in any pane: `composer`, its composer; `find`, its Find field;
    ///   `card`, its card's keys (its secret field, its Allow all box, an
    ///   entered card's keys, a draft's keys and open field); `list`, its
    ///   walk (the keys on its transcript's blocks);
    /// - `card`: a card's own field (its form's text and long fields, its
    ///   note), whichever pane shows it;
    /// - `find`: the rail's find;
    /// - `view`: a view's own keys (Settings' find and value, Usage's limit
    ///   and its stops, the op log's);
    /// - `other`: the naming row's field;
    /// - the window's root, whose keys serve what it shows: `other` while
    ///   a menu has them; `view` if the focused pane shows a view (the root
    ///   is its surface); `card` if its card is up (the root has a card's
    ///   keys); `list` otherwise (they scroll its transcript);
    /// - any other holder: `other`, whatever a pane shows (a holder this
    ///   list doesn't name isn't a view's for being drawn over one).
    fn focus_kind(&self, window: &Window, cx: &App) -> &'static str {
        let Some(f) = window.focused(cx) else { return "none" };
        let is = |i: &Entity<InputState>| i.read(cx).focus_handle(cx) == f;
        if is(&self.palette_input) {
            return "palette";
        }
        for p in self.panes.iter() {
            if p.composer.read(cx).focus_handle(cx) == f {
                return "composer";
            }
            if p.search.input.as_ref().is_some_and(is) {
                return "find";
            }
            // Its card's keys, each where it holds them.
            let (line, long) = p.edit.inputs();
            let card = [
                Some(p.secret_input.read(cx).focus_handle(cx)),
                Some(p.allow_all_focus.clone()),
                p.ask.focus.clone(),
                p.edit.focus.clone(),
                line.map(|i| i.read(cx).focus_handle(cx)),
                long.map(|l| l.read(cx).focus_handle(cx)),
            ];
            if card.contains(&Some(f.clone())) {
                return "card";
            }
            if p.walk.focus.as_ref() == Some(&f) {
                return "list";
            }
        }
        // A card's own fields: its draft's, whichever pane shows it.
        if self.card_drafts.values().any(|d| d.holds(&f, cx)) {
            return "card";
        }
        if is(&self.find_input) {
            return "find";
        }
        // A view's own keys: its fields, Usage's stops, the op log's.
        let views = [
            Some(self.settings_find.read(cx).focus_handle(cx)),
            Some(self.settings_input.read(cx).focus_handle(cx)),
            Some(self.limit_input.read(cx).focus_handle(cx)),
            self.oplog.as_ref().map(|o| o.focus.clone()),
        ];
        if views.contains(&Some(f.clone())) || self.usage_stops.holds(&f) {
            return "view";
        }
        if is(&self.name_input) {
            return "other";
        }
        if f == self.focus {
            let menu = self.gear_menu || self.menu.is_some() || self.smenu.is_some() || self.wmenu.is_some() || self.choice.menu.is_some();
            return if menu {
                "other"
            } else if self.model.tabs.view().is_some() {
                "view"
            } else if self.card_up() {
                "card"
            } else {
                "list"
            };
        }
        "other"
    }

    /// Tests: `state` read and made JSON at once, on this thread.
    #[cfg(test)]
    pub(crate) fn control_state(
        &self,
        names: &Names,
        grant: Option<GrantId>,
        args: &Map<String, Value>,
        window: &Window,
        cx: &App,
    ) -> Result<Value, Failure> {
        self.control_state_read(names, grant, args, window, cx).map(StateRead::value)
    }

    /// `state` (§3.4), read now, in this turn: its args checked, the window's
    /// export built to its room's cap, every string from its source as the
    /// window holds it now ([`StateRead`]). Fitted to its room and made JSON
    /// after, anywhere: the lane's thread does it as it takes the reply
    /// (§5.3), off the window's.
    pub(crate) fn control_state_read(
        &self,
        names: &Names,
        grant: Option<GrantId>,
        args: &Map<String, Value>,
        window: &Window,
        cx: &App,
    ) -> Result<StateRead, Failure> {
        let bad = |m: &str| Failure::new(Fault::plain(Code::BadParams), m.to_string());
        if let Some(k) = args.keys().find(|k| !matches!(k.as_str(), "sessions" | "cursor")) {
            return Err(bad(&format!("{k}: state takes --sessions and --cursor")));
        }
        let sessions = match args.get("sessions") {
            None | Some(Value::Bool(false)) => false,
            Some(Value::Bool(true)) => true,
            Some(_) => return Err(bad("sessions: a flag")),
        };
        let from = match args.get("cursor") {
            None => 0,
            Some(Value::String(c)) if sessions => {
                c.strip_prefix('c').and_then(|n| n.parse::<usize>().ok()).ok_or_else(|| bad("cursor: one state --sessions gave"))?
            }
            Some(_) => return Err(bad("cursor: one state --sessions gave")),
        };
        let (mut out, strips) = self.control_export(names, grant, window, cx);
        let shapes: Vec<Shape> = strips.iter().map(|s| Shape { len: s.tabs.len(), current: s.tabs.current() }).collect();
        let cap = out.tabs(&shapes, |k, i, current| self.tab_out(names, &strips[k], i, current));
        if sessions {
            out.sessions = Some(Sessions::page(&Listed::all(self), from));
        }
        Ok(StateRead { out, cap })
    }

    /// Tests: `state` as it was before D2's 8a's cap (main at 0100c905):
    /// every tab of every strip read, named and built, then
    /// [`Export::fit_as_was`]. The oracle.
    #[cfg(test)]
    pub(crate) fn control_state_as_was(&self, names: &Names, grant: Option<GrantId>, window: &Window, cx: &App) -> Value {
        let (mut out, strips) = self.control_export(names, grant, window, cx);
        for (p, s) in out.panes.iter_mut().zip(&strips) {
            let current = s.tabs.current();
            p.tabs = (0..s.tabs.len()).filter_map(|i| self.tab_out(names, s, i, current == Some(i))).collect();
        }
        out.fit_as_was();
        serde_json::to_value(&out).expect("serializes")
    }

    /// The export without its tabs, and each of its panes' strips, read
    /// by place only when a tab is built ([`AppView::tab_out`]).
    fn control_export<'a>(&'a self, names: &Names, grant: Option<GrantId>, window: &Window, cx: &App) -> (Export, Vec<PaneStrip<'a>>) {
        let l = crate::layout::effective(&self.layout_in(1.));
        let side = |s: Side| if matches!(s, Side::Open(_)) { "open" } else { "strip" };
        let choice = &cx.global::<crate::theme::Scheme>().choice;
        let right_attention = matches!(self.rail_now(), crate::agent_rail::Now::Prompt(_) | crate::agent_rail::Now::Card);
        let focused = self.panes.get(self.panes.focused).and_then(|p| names.pane(p));
        let mut panes = Vec::new();
        let mut strips = Vec::new();
        for p in self.panes.tree.leaves().iter().filter_map(|id| self.panes.get(*id)) {
            let Some(n) = names.pane(p) else { continue };
            // Names are settled over every tab as the turn begins and after
            // a verb commits (§2.1): each tab `state` reads has one.
            debug_assert!(self.tabs_of(p).iter().all(|t| names.tab(n, t.id).is_some()), "state reads names settled against the window");
            let drafts = if p.id == self.panes.cur.id { &self.drafts } else { &p.parked.drafts };
            let composer = !p.composer.read(cx).value().is_empty() || !p.secret_input.read(cx).value().is_empty();
            strips.push(PaneStrip { n, tabs: Strip::of(self, p), drafts, composer });
            panes.push(PaneOut {
                id: n,
                focused: p.id == self.panes.focused,
                frozen: self.frozen(p),
                find: p.search.open.then_some(FindOut { query: None, by: "user" }),
                scroll: ScrollOut {
                    top: p.list.logical_scroll_top().item_ix,
                    at_bottom: at_bottom(p),
                    following: p.list.is_following_tail(),
                },
                tabs: Vec::new(),
            });
        }
        let out = Export {
            window: WindowOut {
                id: "w1",
                rev: self.rev(),
                grant,
                size: (self.width.round() as u32, self.height.round() as u32),
                active: window.is_window_active(),
                minimized: minimized(),
                frames_visible: self.visible,
                rail: side(l.rail),
                right: if l.right_drawn { side(l.right) } else { "none" },
                folded: l.folded,
                attention: Attention { rail: self.model.sessions.iter().any(|s| self.asks(&s.id)), right: right_attention },
                theme: Text::theme(cx),
                text_size: choice.text,
                focused,
                focus: self.focus_kind(window, cx),
                split: tree(&self.panes.tree, self, names),
            },
            panes,
            sessions: None,
            truncated: None,
        };
        (out, strips)
    }

    /// Strip `s`'s tab at place `i`, built: read, and named, only now.
    /// None past its end, or (never, names settled) unnamed.
    fn tab_out(&self, names: &Names, s: &PaneStrip<'_>, i: usize, current: bool) -> Option<TabOut> {
        let t = s.tabs.tab(i)?;
        #[cfg(test)]
        WALKED.with(|b| b.set(b.get() + 1));
        let id = names.tab(s.n, t.id)?;
        #[cfg(test)]
        BUILT.with(|b| b.set(b.get() + 1));
        Some(TabOut {
            id,
            kind: kind(t.kind),
            chat: Text::tab_chat(t),
            label: Text::tab_label(t),
            worker: Text::tab_worker(t),
            path: Text::tab_path(t),
            current,
            needs_you: t.session.as_deref().is_some_and(|s| self.asks(s)),
            has_unsent: t.session.as_deref().is_some_and(|k| s.drafts.holds_text(k) || self.block_drafts.holds(k))
                || (current && s.composer),
        })
    }
}

/// An open pane's strip as `state` reads it: the pane's name, its tabs,
/// and what building one needs of the pane: its drafts, and whether its
/// composer holds text.
struct PaneStrip<'a> {
    n: Pid,
    tabs: Strip<'a>,
    drafts: &'a crate::tabs::Drafts,
    composer: bool,
}

/// `state` read in its turn ([`AppView::control_state_read`]): its export
/// built to its room's cap, and the chat page with it, all of it owned.
/// What is left needs nothing of the window, and is made anywhere.
pub(crate) struct StateRead {
    out: Export,
    cap: Cap,
}

// The read goes to the lane's thread: it is Send, and owns all it holds
// (nothing of the window's or the model's is borrowed: 'static).
const _: fn() = || {
    fn owned<T: Send + 'static>() {}
    owned::<StateRead>();
};

impl StateRead {
    /// The heap it holds, bytes, as the lane's allowance for the answers
    /// it makes counts it (`Lane::reply_later`): the read itself, each
    /// vector's room and each string's. Counted, never serialized: a walk
    /// of the tabs and chats it built, in its turn.
    pub(crate) fn weight(&self) -> usize {
        size_of::<StateRead>() + self.out.heap()
    }

    /// Fitted to its room ([`Export::fit_to`]) and made JSON: `state`'s
    /// result, byte for byte what it was made in its turn.
    pub(crate) fn value(mut self) -> Value {
        self.out.fit_to(self.cap);
        #[cfg(test)]
        MADE.with(|m| m.set(m.get() + 1));
        serde_json::to_value(&self.out).expect("serializes")
    }
}

/// A pane's strip, as [`Export::tabs`] reads it: how many tabs, and
/// where its current one is.
#[derive(Clone, Copy, Debug)]
struct Shape {
    len: usize,
    current: Option<usize>,
}

/// The window's minimized state as the platform knows it natively (§3.4
/// as amended for D2's 5a: `true`, `false`, or `null` where the platform
/// can't tell). At GPUI-pre 0.3.15 none the lane runs on can, so it is
/// `null`:
/// - **X11:** GPUI reads `_NET_WM_STATE_HIDDEN` but keeps it to itself
///   (the X11 window's `hidden`, read only by `is_maximized`).
/// - **Wayland:** xdg-shell tells a client nothing of minimizing; its
///   `suspended` state (GPUI's `Hidden`) is a covered window's too.
/// - **macOS:** `NSWindow.isMiniaturized` is native state, but GPUI doesn't
///   expose it. Reading it through the window's raw handle when GPUI says
///   the visibility changed, never in every `state` turn, is the next step
///   (`d2-remaining.md`'s 5a-2).
/// - **Windows:** no lane before D6.
///
/// Never frame visibility turned round: a covered window or a sleeping
/// display isn't shown either. Never a minimize the app asked for: the
/// window manager may refuse it, and minimizes and restores of its own.
fn minimized() -> Option<bool> {
    None
}

/// A tab's kind as the wire says it.
fn kind(k: crate::tabs::Kind) -> &'static str {
    use crate::tabs::Kind;
    match k {
        Kind::Session => "chat",
        Kind::Settings => "settings",
        Kind::Usage => "usage",
        Kind::Worker => "worker",
        Kind::Image => "image",
        Kind::File => "file",
    }
}

/// The split tree, named.
fn tree(n: &crate::split::Node, v: &AppView, names: &Names) -> SplitOut {
    match n {
        crate::split::Node::Leaf(id) => SplitOut::Leaf { pane: v.panes.get(*id).and_then(|p| names.pane(p)) },
        crate::split::Node::Split { axis, kids, ratios } => SplitOut::Split {
            split: if matches!(axis, crate::split::Axis::Row) { "row" } else { "column" },
            shares: ratios.iter().map(|r| (r * 100.).round() as u32).collect(),
            kids: kids.iter().map(|k| tree(k, v, names)).collect(),
        },
    }
}

/// The split tree as `state` says it: a pane's name, or a split's
/// direction, shares (%) and kids.
#[derive(Serialize)]
#[serde(untagged)]
enum SplitOut {
    Leaf { pane: Option<Pid> },
    Split { split: &'static str, shares: Vec<u32>, kids: Vec<SplitOut> },
}

/// A cut chat page's cursor, `c<n>`: the desk's own count.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Cursor(usize);

impl Serialize for Cursor {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.collect_str(&format_args!("c{}", self.0))
    }
}

#[derive(Serialize)]
struct Export {
    window: WindowOut,
    panes: Vec<PaneOut>,
    #[serde(skip_serializing_if = "Option::is_none")]
    sessions: Option<Sessions>,
    /// What was cut to keep the reply within 64 KiB.
    #[serde(skip_serializing_if = "Option::is_none")]
    truncated: Option<Truncated>,
}

#[derive(Serialize)]
struct WindowOut {
    id: &'static str,
    rev: u64,
    grant: Option<GrantId>,
    size: (u32, u32),
    active: bool,
    /// Minimized, as the platform says natively; `null` where it can't
    /// ([`minimized`]). Never `!frames_visible`.
    minimized: Option<bool>,
    /// Frames drawn for the window are shown ([`AppView::visible`], GPUI's
    /// visibility): false when it is minimized, and also when it is wholly
    /// covered where the platform sees that, on another desktop, or on a
    /// display that sleeps.
    frames_visible: bool,
    rail: &'static str,
    right: &'static str,
    folded: bool,
    attention: Attention,
    theme: Text,
    text_size: u8,
    focused: Option<Pid>,
    focus: &'static str,
    split: SplitOut,
}

#[derive(Serialize)]
struct Attention {
    rail: bool,
    right: bool,
}

#[derive(Serialize)]
struct PaneOut {
    id: Pid,
    focused: bool,
    frozen: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    find: Option<FindOut>,
    scroll: ScrollOut,
    tabs: Vec<TabOut>,
}

impl PaneOut {
    /// Its first `per` tabs, and the current one wherever it is.
    fn keep(&mut self, per: usize) {
        let mut i = 0;
        self.tabs.retain(|t| {
            i += 1;
            i <= per || t.current
        });
    }
}

/// Find, open: the user's query never goes (`by: "user"`).
#[derive(Serialize)]
struct FindOut {
    query: Option<Text>,
    by: &'static str,
}

/// A pane's scroll (§3.4): its anchor as I4 has it (following its tail,
/// or its top row), and whether its end is in view. Its chat's list, also
/// under a view the pane shows.
#[derive(Serialize)]
struct ScrollOut {
    /// The list's row at the top (I4's `Top(n)`, when not following).
    top: usize,
    /// Its end in view ([`at_bottom`]).
    at_bottom: bool,
    /// It follows its tail: rows that come scroll it (I4's `Tail`).
    following: bool,
}

/// Pane `p`'s list at its end, as its last layout drew it (§3.4 "at
/// bottom"): no rows, or its last row measured with its bottom at most
/// [`crate::app::END_SLOP`] under the view's end (the box's bottom less
/// the list's bottom padding: where the end rests, followed; the same rule
/// as the desk's own). Not following (I4): a list that fits its pane is at
/// its top and its bottom at once, and a view an agent's layout change grew
/// past the end, the user's anchor kept ([`crate::app::keep_anchor`]: a
/// room under the end), shows the end and follows nothing. A last row not
/// measured since it came (or since a re-wrap) isn't drawn: not at the
/// bottom.
fn at_bottom(p: &Pane) -> bool {
    let l = &p.list;
    let Some(last) = l.item_count().checked_sub(1) else { return true };
    let pad = p.metrics_last.get().map_or(0., |m| crate::app::list_pad_b(&m));
    let end = f32::from(l.viewport_bounds().bottom()) - pad;
    l.bounds_for_item(last).is_some_and(|b| f32::from(b.bottom()) <= end + crate::app::END_SLOP)
}

/// The fewest bytes a [`TabOut`] serializes to, by construction from its
/// fields as `serde_json` writes them (compact: no space anywhere): the
/// object's braces; each field it always has, at its shortest value (an
/// id is a `TabId`, 1 or more, said `t<n>`; a kind the shortest word
/// [`kind`] gives; a label a [`Text`], a JSON string, `""` at its
/// shortest; each flag `true`, shorter than `false`); and none of those it
/// leaves out when absent. Never measured: a lower bound for every tab,
/// whatever its strings (escaping only adds bytes), so `state` can leave
/// unbuilt the tabs its room could never hold ([`Export::tabs`]).
/// `no_tab_serializes_under_tab_min` fails if a tab ever does.
pub(crate) const TAB_MIN: usize = "{}".len()
    + r#""id":"t1""#.len()
    + r#","kind":"""#.len()
    + KIND_MIN
    + r#","label":"""#.len()
    + r#","current":true"#.len()
    + r#","needs_you":true"#.len()
    + r#","has_unsent":true"#.len();

/// The shortest word [`kind`] gives (`chat`, `file`).
const KIND_MIN: usize = 4;

#[derive(Serialize)]
struct TabOut {
    id: Tid,
    kind: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    chat: Option<Text>,
    label: Text,
    #[serde(skip_serializing_if = "Option::is_none")]
    worker: Option<Text>,
    #[serde(skip_serializing_if = "Option::is_none")]
    path: Option<Text>,
    current: bool,
    needs_you: bool,
    has_unsent: bool,
}

#[derive(Serialize)]
struct Sessions {
    chats: Vec<ChatOut>,
    #[serde(skip_serializing_if = "Option::is_none")]
    cursor: Option<Cursor>,
}

impl Sessions {
    fn page(all: &[Listed<'_>], from: usize) -> Sessions {
        let chats = all
            .iter()
            .skip(from)
            .take(SESSIONS_PAGE)
            .enumerate()
            .filter_map(|(i, &s)| {
                Some(ChatOut {
                    at: from + i,
                    chat: Text::listed_chat(s)?,
                    name: Text::listed_name(s),
                    title: Text::listed_title(s),
                    cwd: Text::listed_cwd(s),
                    busy: s.busy,
                })
            })
            .collect();
        let next = from + SESSIONS_PAGE;
        Sessions { chats, cursor: (next < all.len()).then_some(Cursor(next)) }
    }
}

#[derive(Serialize)]
struct ChatOut {
    /// Its place in the daemon's list: a cut page's cursor.
    #[serde(skip)]
    at: usize,
    chat: Text,
    #[serde(skip_serializing_if = "Option::is_none")]
    name: Option<Text>,
    #[serde(skip_serializing_if = "Option::is_none")]
    title: Option<Text>,
    #[serde(skip_serializing_if = "Option::is_none")]
    cwd: Option<Text>,
    busy: bool,
}

/// What was cut to keep `state` within its room.
#[derive(Debug, Default, PartialEq, Serialize)]
struct Truncated {
    /// Each pane's tabs past this many, its current one kept.
    #[serde(skip_serializing_if = "Option::is_none")]
    tabs_per_pane: Option<usize>,
    /// The chat page's, past this many: its cursor names the first cut.
    #[serde(skip_serializing_if = "Option::is_none")]
    chats: Option<usize>,
}

/// `state`'s room: [`STATE_MAX`] less the reply's frame around it.
pub(crate) const ROOM: usize = STATE_MAX - 4 * 1024;

/// What [`Export::fit_to`] must know of the tabs [`Export::tabs`] didn't
/// build: the most tabs any pane has, built or not, and the count a pane
/// was built to (with its current tab), the most when nothing was left
/// unbuilt.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Cap {
    most: usize,
    at: usize,
}

/// A pane's tab count halved from `most` down to 1: `fit`'s run.
fn halvings(most: usize) -> impl Iterator<Item = usize> {
    std::iter::successors(Some(most), |p| (*p > 1).then_some(p / 2))
}

/// Bytes, counted and dropped: [`Export::size`] without the JSON.
struct Count(usize);

impl std::io::Write for Count {
    fn write(&mut self, b: &[u8]) -> std::io::Result<usize> {
        self.0 += b.len();
        Ok(b.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// The heap an optional string holds.
fn heap(t: Option<&Text>) -> usize {
    t.map_or(0, Text::heap)
}

impl SplitOut {
    fn heap(&self) -> usize {
        match self {
            SplitOut::Leaf { .. } => 0,
            SplitOut::Split { shares, kids, .. } => {
                shares.capacity() * size_of::<u32>()
                    + kids.capacity() * size_of::<SplitOut>()
                    + kids.iter().map(SplitOut::heap).sum::<usize>()
            }
        }
    }
}

impl Export {
    /// The heap it holds, bytes ([`StateRead::weight`]).
    fn heap(&self) -> usize {
        let tab = |t: &TabOut| heap(t.chat.as_ref()) + t.label.heap() + heap(t.worker.as_ref()) + heap(t.path.as_ref());
        let pane = |p: &PaneOut| {
            p.tabs.capacity() * size_of::<TabOut>()
                + p.tabs.iter().map(tab).sum::<usize>()
                + p.find.as_ref().map_or(0, |f| heap(f.query.as_ref()))
        };
        let chat = |c: &ChatOut| c.chat.heap() + heap(c.name.as_ref()) + heap(c.title.as_ref()) + heap(c.cwd.as_ref());
        let sessions =
            self.sessions.as_ref().map_or(0, |s| s.chats.capacity() * size_of::<ChatOut>() + s.chats.iter().map(chat).sum::<usize>());
        self.window.theme.heap()
            + self.window.split.heap()
            + self.panes.capacity() * size_of::<PaneOut>()
            + self.panes.iter().map(pane).sum::<usize>()
            + sessions
    }

    fn size(&self) -> usize {
        let mut c = Count(0);
        let n = serde_json::to_writer(&mut c, self).map_or(usize::MAX, |()| c.0);
        #[cfg(test)]
        SIZED.with(|b| b.set(b.get().saturating_add(n)));
        n
    }

    fn over(&self) -> bool {
        self.size() > ROOM
    }

    /// Each pane's tabs, into panes that have none yet: `shapes[k]` is
    /// `self.panes[k]`'s strip, its tab at place `i` built by
    /// `build(k, i, current)` only if the room could keep it (app-control
    /// D2's 8a: §5.3's budget on 9 panes × 500 tabs), and read only then.
    ///
    /// [`fit_to`](Self::fit_to) keeps each pane's first `per` tabs and its
    /// current one, `per` halved from the most any pane has ([`halvings`])
    /// while the export is over its room. A count whose tabs, each at
    /// [`TAB_MIN`] bytes, would take the export without them past [`ROOM`]
    /// is over whatever the tabs are: the cut goes past it. So each pane is
    /// built to the largest count whose bound fits (and its current tab),
    /// and `fit_to` makes every larger count's cut unsized: the same cuts,
    /// the same tabs kept, the same bytes as every tab built.
    fn tabs(&mut self, shapes: &[Shape], mut build: impl FnMut(usize, usize, bool) -> Option<TabOut>) -> Cap {
        debug_assert_eq!(shapes.len(), self.panes.len(), "a strip for each pane");
        let bare = self.size();
        let most = shapes.iter().map(|s| s.len).max().unwrap_or(0);
        // The tabs `keep(per)` leaves: each pane's first `per`, and its
        // current one past them.
        let kept = |per: usize| shapes.iter().map(|s| s.len.min(per) + usize::from(s.current.is_some_and(|c| c >= per))).sum::<usize>();
        let at = halvings(most).find(|&per| bare.saturating_add(kept(per).saturating_mul(TAB_MIN)) <= ROOM).unwrap_or(most.min(1));
        for (k, (p, s)) in self.panes.iter_mut().zip(shapes).enumerate() {
            let past = s.current.filter(|&c| c >= at);
            p.tabs = (0..s.len.min(at)).chain(past).filter_map(|i| build(k, i, s.current == Some(i))).collect();
        }
        Cap { most, at }
    }

    /// Tests: `fit` as it was before D2's 8a's cap (main at 0100c905),
    /// every tab built and every size serialized whole: the oracle.
    #[cfg(test)]
    fn fit_as_was(&mut self) {
        let over = |e: &Export| serde_json::to_vec(e).unwrap().len() > ROOM;
        if !over(&*self) {
            return;
        }
        let mut cut = Truncated::default();
        while over(&*self) {
            let Some(s) = self.sessions.as_mut().filter(|s| !s.chats.is_empty()) else { break };
            let keep = s.chats.len() / 2;
            s.cursor = Some(Cursor(s.chats[keep].at));
            s.chats.truncate(keep);
            cut.chats = Some(keep);
        }
        let most = self.panes.iter().map(|p| p.tabs.len()).max().unwrap_or(0);
        for per in std::iter::successors(Some(most), |p| (*p > 1).then_some(p / 2)).skip(1) {
            if !over(&*self) {
                break;
            }
            for p in &mut self.panes {
                p.keep(per);
            }
            cut.tabs_per_pane = Some(per);
        }
        self.truncated = Some(cut);
    }

    /// Tests: [`fit_to`](Self::fit_to) with every tab built.
    #[cfg(test)]
    fn fit(&mut self) {
        let most = self.panes.iter().map(|p| p.tabs.len()).max().unwrap_or(0);
        self.fit_to(Cap { most, at: most });
    }

    /// Within [`ROOM`]: the chat page is cut from its end first, halved
    /// until it fits, its cursor then naming the first chat cut; then each
    /// pane's tabs past a shared count, the current one always kept, the
    /// count halved until it fits. What was cut is stated.
    ///
    /// The tabs built to `cap` ([`Export::tabs`]): with more than `cap.at`
    /// tabs a pane (and its current one) the export is over its room
    /// whatever its tabs are, so it is never sized, and cut all the same.
    fn fit_to(&mut self, cap: Cap) {
        let known = |per: usize| per > cap.at;
        if !known(cap.most) && !self.over() {
            return;
        }
        let mut cut = Truncated::default();
        while known(cap.most) || self.over() {
            let Some(s) = self.sessions.as_mut().filter(|s| !s.chats.is_empty()) else { break };
            let keep = s.chats.len() / 2;
            s.cursor = Some(Cursor(s.chats[keep].at));
            s.chats.truncate(keep);
            cut.chats = Some(keep);
        }
        // The count halved from the most any pane has down to 1: a bounded
        // run, stopped once it fits.
        let mut was = cap.most;
        for per in halvings(cap.most).skip(1) {
            if !known(was) && !self.over() {
                break;
            }
            for p in &mut self.panes {
                p.keep(per);
            }
            cut.tabs_per_pane = Some(per);
            was = per;
        }
        self.truncated = Some(cut);
    }
}

#[cfg(test)]
mod tests {
    use cards_spec::control::{LABEL_MAX, PATH_MAX, PaneId as Pid, STATE_MAX, TabId as Tid};

    use super::{
        Attention, Cap, Cursor, Export, KIND_MIN, Listed, PaneOut, ROOM, SESSIONS_PAGE, ScrollOut, Sessions, Shape, SplitOut, TAB_MIN,
        TabOut, Text, Truncated, WindowOut, halvings, kind,
    };

    fn tab(n: u64, current: bool, path: usize) -> TabOut {
        TabOut {
            id: Tid::new(n).unwrap(),
            kind: "file",
            chat: None,
            label: Text::unchecked("l".repeat(LABEL_MAX)),
            worker: None,
            path: Some(Text::unchecked("p".repeat(path))),
            current,
            needs_you: false,
            has_unsent: false,
        }
    }

    fn chats(n: usize) -> Vec<synaps_client::SessionMeta> {
        (0..n)
            .map(|i| synaps_client::SessionMeta {
                id: format!("20261101-000000-{i:04x}"),
                title: Some("t".repeat(LABEL_MAX)),
                ..Default::default()
            })
            .collect()
    }

    /// `panes` panes of `tabs` tabs each, the current one last, each with a
    /// `path`-byte path; a page of `chats` chats.
    fn export(panes: u64, tabs: u64, path: usize, chats: usize) -> Export {
        Export {
            window: WindowOut {
                id: "w1",
                rev: 0,
                grant: None,
                size: (1440, 900),
                active: true,
                minimized: None,
                frames_visible: true,
                rail: "open",
                right: "none",
                folded: false,
                attention: Attention { rail: false, right: false },
                theme: Text::unchecked("nord".into()),
                text_size: 16,
                focused: None,
                focus: "composer",
                split: SplitOut::Leaf { pane: None },
            },
            panes: (1..=panes)
                .map(|p| PaneOut {
                    id: Pid::new(p).unwrap(),
                    focused: false,
                    frozen: false,
                    find: None,
                    scroll: ScrollOut { top: 0, at_bottom: true, following: true },
                    tabs: (1..=tabs).map(|t| tab(p * 1000 + t, t == tabs, path)).collect(),
                })
                .collect(),
            sessions: (chats > 0).then(|| page(&self::chats(chats), 0)),
            truncated: None,
        }
    }

    /// [`Sessions::page`] of a list of the test's own.
    fn page(all: &[synaps_client::SessionMeta], from: usize) -> Sessions {
        Sessions::page(&all.iter().map(Listed::unchecked).collect::<Vec<_>>(), from)
    }

    fn counts(e: &Export) -> Vec<usize> {
        e.panes.iter().map(|p| p.tabs.len()).collect()
    }

    /// One pane whose export is `extra` bytes past its room (0: exactly at it).
    fn exact(extra: usize) -> Export {
        let mut e = export(1, 1, 0, 0);
        // At most a tab per PATH_MAX of the room (each adds more), so a
        // wrong size ends it too.
        for _ in 0..STATE_MAX / PATH_MAX {
            if e.size() + 2 * PATH_MAX >= ROOM {
                break;
            }
            let next = e.panes[0].tabs.len() as u64 + 2;
            e.panes[0].tabs.insert(0, tab(next, false, PATH_MAX));
        }
        let fill = ROOM - e.size() + extra;
        e.panes[0].tabs[0].path = Some(Text::unchecked("p".repeat(PATH_MAX + fill)));
        e
    }

    /// Within its room nothing is cut, and nothing is said to be.
    #[test]
    fn a_state_within_its_room_is_whole() {
        let mut e = export(2, 3, 10, 5);
        e.fit();
        assert_eq!((counts(&e), e.truncated.as_ref(), e.sessions.as_ref().map(|s| s.chats.len())), (vec![3, 3], None, Some(5)));
    }

    /// Exactly at its room, whole; a byte past, cut and said so.
    #[test]
    fn the_room_is_exact() {
        let (mut at, mut past) = (exact(0), exact(1));
        assert_eq!((at.size(), past.size()), (ROOM, ROOM + 1));
        let n = counts(&at);
        at.fit();
        past.fit();
        assert_eq!((counts(&at), at.truncated.as_ref()), (n, None), "at its room: whole");
        assert!(past.truncated.as_ref().is_some_and(|t| t.tabs_per_pane.is_some()) && !past.over(), "a byte past it: cut");
    }

    /// The chat page goes first, halved from its end only as far as it
    /// must; the cursor then names the first chat cut, and no tab is cut.
    /// Shady #254 R3-1: a large `state` read, weighed as the lane's
    /// allowance counts it ([`StateRead::weight`]): every tab its room's
    /// cap lets it build ([`ROOM`] / [`TAB_MIN`] of them, or each pane's
    /// first and current past that), on [`PANES_MAX`](crate::pane::PANES_MAX)
    /// panes, the label, worker and path at their caps; a whole
    /// `--sessions` page, each chat's name, title and cwd at their caps; a
    /// split. An accounting fixture, not the largest read (Shady #254 R4):
    /// its chat ids are the 20-byte example where 128 are allowed, its
    /// theme is 4 bytes of 64, and its split is one of two panes. No
    /// maximum is claimed or needed: each read is weighed and admitted or
    /// refused by what it holds. Its weight is that heap, every vector's
    /// room and every string's, and two of this one fit the allowance.
    #[cfg(unix)]
    #[test]
    fn a_large_state_read_weighs_what_it_holds_and_two_of_it_fit_the_allowance() {
        use super::{ChatOut, StateRead};
        use crate::pane::PANES_MAX;
        const CHAT: usize = "20261101-000000-0000".len();
        let tabs = (ROOM / TAB_MIN).max(2 * PANES_MAX);
        let per = tabs.div_ceil(PANES_MAX);
        let mut e = export(PANES_MAX as u64, per as u64, PATH_MAX, 0);
        for t in e.panes.iter_mut().flat_map(|p| &mut p.tabs) {
            t.chat = Some(Text::unchecked("c".repeat(CHAT)));
            t.worker = Some(Text::unchecked("w".repeat(LABEL_MAX)));
        }
        e.panes[0].find = Some(super::FindOut { query: Some(Text::unchecked("q".repeat(9))), by: "user" });
        let all: Vec<synaps_client::SessionMeta> = (0..SESSIONS_PAGE + 3)
            .map(|i| synaps_client::SessionMeta {
                id: format!("20261101-000000-{i:04x}"),
                name: Some("n".repeat(LABEL_MAX)),
                title: Some("t".repeat(LABEL_MAX)),
                cwd: Some("/".repeat(PATH_MAX)),
                ..Default::default()
            })
            .collect();
        e.sessions = Some(page(&all, 0));
        // The page's room, as it was collected (filtered: grown, not sized).
        let room = e.sessions.as_ref().map_or(0, |s| s.chats.capacity());
        assert!(room >= SESSIONS_PAGE);
        e.window.split = SplitOut::Split {
            split: "row",
            shares: vec![50, 50],
            kids: vec![SplitOut::Leaf { pane: None }, SplitOut::Leaf { pane: None }],
        };
        let n = PANES_MAX * per;
        let held = size_of::<StateRead>()
            + "nord".len()
            + 2 * size_of::<u32>()
            + 2 * size_of::<SplitOut>()
            + PANES_MAX * size_of::<PaneOut>()
            + n * (size_of::<TabOut>() + CHAT + 2 * LABEL_MAX + PATH_MAX)
            + 9
            + room * size_of::<ChatOut>()
            + SESSIONS_PAGE * (CHAT + 2 * LABEL_MAX + PATH_MAX);
        let read = StateRead { out: e, cap: Cap { most: per, at: per } };
        assert_eq!(read.weight(), held, "the heap it holds");
        assert!(2 * held <= synaps_client::control::lane::LATER_BYTES, "{held} bytes: two of this fixture at once");
    }

    /// Shady #254 R4: the weight is each string's and vector's room, not
    /// its length (spare room counted), and every split's, at every depth.
    #[cfg(unix)]
    #[test]
    fn the_weight_is_every_strings_and_vectors_room_at_every_depth() {
        use super::{FindOut, StateRead};
        /// `len` bytes, with room for `room`.
        fn roomy(len: usize, room: usize) -> Text {
            let mut s = String::with_capacity(room);
            s.push_str(&"x".repeat(len));
            assert_eq!(s.capacity(), room);
            Text::unchecked(s)
        }
        /// `items`, with room for `room`.
        fn roomy_vec<T>(room: usize, items: impl IntoIterator<Item = T>) -> Vec<T> {
            let mut v = Vec::with_capacity(room);
            v.extend(items);
            assert_eq!(v.capacity(), room);
            v
        }
        /// Two panes of a tab each, changed by `f`, weighed.
        fn weigh(f: impl FnOnce(&mut Export)) -> usize {
            let mut e = export(2, 1, 0, 0);
            f(&mut e);
            StateRead { out: e, cap: Cap { most: 9, at: 9 } }.weight()
        }
        // A string's spare room: the theme's, a label's, a chat's, a query's.
        assert_eq!(weigh(|e| e.window.theme = roomy(4, 64)) - weigh(|e| e.window.theme = roomy(4, 4)), 60, "the theme's room");
        assert_eq!(
            weigh(|e| e.panes[1].tabs[0].label = roomy(3, 120)) - weigh(|e| e.panes[1].tabs[0].label = roomy(3, 3)),
            117,
            "a label's"
        );
        assert_eq!(weigh(|e| e.panes[1].tabs[0].chat = Some(roomy(20, 128))) - weigh(|e| e.panes[1].tabs[0].chat = None), 128, "a chat's");
        let find = |q| move |e: &mut Export| e.panes[1].find = Some(FindOut { query: q, by: "agent" });
        assert_eq!(weigh(find(Some(roomy(1, 33)))) - weigh(find(None)), 33, "a query's");
        // A vector's spare room: the panes', a pane's tabs'.
        let panes = |room| move |e: &mut Export| e.panes = roomy_vec(room, std::mem::take(&mut e.panes));
        assert_eq!(weigh(panes(5)) - weigh(panes(2)), 3 * size_of::<PaneOut>(), "the panes' room");
        let tabs = |room| move |e: &mut Export| e.panes[0].tabs = roomy_vec(room, std::mem::take(&mut e.panes[0].tabs));
        assert_eq!(weigh(tabs(6)) - weigh(tabs(1)), 5 * size_of::<TabOut>(), "a pane's tabs' room");
        // Splits, nested: a row of a pane and a column of two, each with
        // spare room for its shares and its kids.
        let leaf = || SplitOut::Leaf { pane: None };
        let column = SplitOut::Split { split: "column", shares: roomy_vec(3, [50, 50]), kids: roomy_vec(2, [leaf(), leaf()]) };
        let row = SplitOut::Split { split: "row", shares: roomy_vec(4, [50, 50]), kids: roomy_vec(3, [leaf(), column]) };
        let split = (4 + 3) * size_of::<u32>() + (3 + 2) * size_of::<SplitOut>();
        assert_eq!(weigh(|e| e.window.split = row) - weigh(|e| e.window.split = leaf()), split, "every split's, at every depth");
    }

    #[test]
    fn chats_are_cut_first_and_the_cursor_names_the_first_cut() {
        let mut e = export(4, 10, PATH_MAX, 100);
        let whole = counts(&e);
        assert!(e.over());
        e.fit();
        let kept = e.sessions.as_ref().unwrap().chats.len();
        assert!([50, 25, 12, 6, 3, 1, 0].contains(&kept), "{kept}");
        assert!(!e.over() && counts(&e) == whole, "{:?}", counts(&e));
        assert_eq!(e.truncated, Some(Truncated { tabs_per_pane: None, chats: Some(kept) }));
        assert_eq!(e.sessions.as_ref().unwrap().cursor, Some(Cursor(kept)));
        // Only as far as it must: twice as many is over.
        let mut twice = export(4, 10, PATH_MAX, 100);
        twice.sessions.as_mut().unwrap().chats.truncate(kept * 2);
        assert!(twice.over(), "{kept} chats: cut further than it had to");
    }

    /// Then each pane's tabs, to a shared count halved only as far as it
    /// must, each keeping its current tab (here its last).
    #[test]
    fn tabs_are_cut_to_a_shared_count_keeping_the_current() {
        let mut e = export(6, 40, PATH_MAX, 3);
        e.fit();
        let per = e.truncated.as_ref().and_then(|t| t.tabs_per_pane).expect("tabs cut");
        assert!([20, 10, 5, 2, 1].contains(&per), "{per}");
        assert_eq!(counts(&e), vec![per + 1; 6]);
        assert!(e.panes.iter().all(|p| p.tabs.last().is_some_and(|t| t.current) && p.tabs.iter().filter(|t| t.current).count() == 1));
        assert!(
            e.panes.iter().all(|p| p
                .tabs
                .iter()
                .take(per)
                .enumerate()
                .all(|(i, t)| t.id == Tid::new(p.id.get() * 1000 + i as u64 + 1).unwrap()))
        );
        assert!(!e.over());
        assert_eq!(e.truncated.as_ref().unwrap().chats, Some(0), "the chats went first");
        let mut twice = export(6, 40, PATH_MAX, 3);
        twice.sessions.as_mut().unwrap().chats.clear();
        for p in &mut twice.panes {
            p.keep(per * 2);
        }
        assert!(twice.over(), "{per} a pane: cut further than it had to");
    }

    /// At one tab a pane (and its current one) it stops, over or not.
    #[test]
    fn at_one_tab_a_pane_it_stops() {
        let mut e = export(60, 4, PATH_MAX, 0);
        e.fit();
        assert_eq!(e.truncated, Some(Truncated { tabs_per_pane: Some(1), chats: None }));
        assert_eq!(counts(&e), vec![2; 60]);
        assert!(e.over());
    }

    /// A page is 100 chats from its cursor; the next page's cursor only
    /// when there are more. A chat the wire can't name is skipped, and the
    /// others keep their places.
    #[test]
    fn the_chat_list_pages() {
        let at = |s: &Sessions| s.chats.iter().map(|c| c.at).collect::<Vec<_>>();
        let s = page(&chats(SESSIONS_PAGE), 0);
        assert_eq!((s.chats.len(), s.cursor), (SESSIONS_PAGE, None));
        let s = page(&chats(SESSIONS_PAGE + 1), 0);
        assert_eq!((s.chats.len(), s.cursor), (SESSIONS_PAGE, Some(Cursor(100))));
        assert_eq!(serde_json::to_value(s.cursor).unwrap(), "c100", "said as `c<n>`");
        let s = page(&chats(150), 100);
        assert_eq!((at(&s), s.cursor), ((100..150).collect::<Vec<_>>(), None));
        let s = page(&chats(250), 100);
        assert_eq!((s.chats.len(), s.cursor), (SESSIONS_PAGE, Some(Cursor(200))));
        let mut odd = chats(3);
        odd[1].id = "not a chat".into();
        assert_eq!(at(&page(&odd, 0)), [0, 2]);
    }

    /// §4.6, provenance is a type: every type `state` serializes holds a
    /// string only as a [`Text`] (`text.rs`, the one way to make one) or
    /// as the app's own `&'static str` word: no `String`, no
    /// `serde_json::Value` (it holds any string), no borrowed `&str`.
    /// CI's provenance probe proves the compiler keeps `Text`'s side.
    #[test]
    fn no_export_type_holds_a_raw_string() {
        // As checked out: Windows' has CRLF line ends.
        let src = include_str!("control_state.rs").replace('\r', "");
        let src = &src[..src.find("#[cfg(test)]\nmod tests").expect("the tests' module")];
        let (mut checked, mut bad) = (Vec::new(), Vec::new());
        let mut at = 0;
        while let Some(i) = src[at..].find("#[derive(") {
            let item = &src[at + i..];
            at += i + 1;
            if !item[..item.find(")]").expect("a derive's end")].contains("Serialize") {
                continue;
            }
            // A tuple or unit struct ends at its `;`, any other at its
            // body's closing brace.
            let (semi, open) = (item.find(';').unwrap_or(usize::MAX), item.find('{').expect("an item"));
            let end = if semi < open {
                semi
            } else {
                let mut depth = 0;
                open + item[open..]
                    .char_indices()
                    .find(|&(_, c)| {
                        depth += i32::from(c == '{') - i32::from(c == '}');
                        depth == 0
                    })
                    .expect("its body's end")
                    .0
            };
            let text = &item[..=end];
            let head = text.lines().map(str::trim).find(|l| l.contains("struct ") || l.contains("enum ")).unwrap_or_default();
            for line in text.lines().map(str::trim).filter(|l| !l.starts_with("//") && !l.starts_with("#[")) {
                let bare = line.replace("&'static str", "");
                if bare.contains("String") || bare.contains("Value") || bare.contains("&str") {
                    bad.push(format!("{head} has {line}"));
                }
            }
            checked.push(head.to_string());
        }
        assert_eq!(bad, Vec::<String>::new(), "a raw string in an export type");
        assert_eq!(checked.len(), 11, "every export type: {checked:#?}");
    }

    /// Every shape a [`TabOut`] takes: each kind, each flag, each field
    /// it leaves out when absent both absent and present at its shortest,
    /// the smallest id and the largest. None serializes under [`TAB_MIN`],
    /// and the shortest is exactly it: the bound is the serializer's own,
    /// and the shortest strings only lengthen from there.
    #[test]
    fn no_tab_serializes_under_tab_min() {
        use crate::tabs::Kind;
        let kinds = [Kind::Session, Kind::Settings, Kind::Usage, Kind::Worker, Kind::Image, Kind::File].map(kind);
        assert!(kinds.iter().all(|k| k.len() >= KIND_MIN) && kinds.iter().any(|k| k.len() == KIND_MIN), "{kinds:?}");
        let mut shortest = usize::MAX;
        for k in kinds {
            for bits in 0..64u32 {
                for id in [1, 9, 10, u64::MAX] {
                    let on = |b: u32| ((bits >> b) & 1) == 1;
                    let some = |b: u32| on(b).then(|| Text::unchecked(String::new()));
                    let t = TabOut {
                        id: Tid::new(id).unwrap(),
                        kind: k,
                        chat: some(0),
                        label: Text::unchecked(String::new()),
                        worker: some(1),
                        path: some(2),
                        current: on(3),
                        needs_you: on(4),
                        has_unsent: on(5),
                    };
                    let n = serde_json::to_vec(&t).unwrap().len();
                    assert!(n >= TAB_MIN, "{n} bytes, under {TAB_MIN}: {}", serde_json::to_string(&t).unwrap());
                    shortest = shortest.min(n);
                }
            }
        }
        assert_eq!(shortest, TAB_MIN, "the bound is the shortest a tab serializes to");
    }

    /// A fixture's tab: all its [`TabOut`] says.
    #[derive(Clone, Debug)]
    struct Spec {
        n: u64,
        kind: &'static str,
        chat: Option<String>,
        label: String,
        worker: Option<String>,
        path: Option<String>,
        current: bool,
        needs_you: bool,
        has_unsent: bool,
    }

    fn built(s: &Spec) -> TabOut {
        TabOut {
            id: Tid::new(s.n).unwrap(),
            kind: s.kind,
            chat: s.chat.clone().map(Text::unchecked),
            label: Text::unchecked(s.label.clone()),
            worker: s.worker.clone().map(Text::unchecked),
            path: s.path.clone().map(Text::unchecked),
            current: s.current,
            needs_you: s.needs_you,
            has_unsent: s.has_unsent,
        }
    }

    /// A tab at exactly [`TAB_MIN`] bytes.
    fn least() -> Spec {
        Spec {
            n: 1,
            kind: "chat",
            chat: None,
            label: String::new(),
            worker: None,
            path: None,
            current: false,
            needs_you: true,
            has_unsent: true,
        }
    }

    /// A window of `rows.len()` panes and no tabs, its theme `theme` bytes.
    fn bare(rows: &[Vec<Spec>], theme: usize) -> Export {
        let mut e = export(rows.len() as u64, 0, 0, 0);
        e.window.theme = Text::unchecked("n".repeat(theme));
        e
    }

    /// The tabs `keep(per)` leaves of `rows`: each pane's first `per`, and
    /// its current ones past them.
    fn kept(rows: &[Vec<Spec>], per: usize) -> usize {
        rows.iter().map(|r| r.iter().enumerate().filter(|(i, t)| *i < per || t.current).count()).sum()
    }

    /// One fixture through `state`'s export as it was (every tab built,
    /// then [`Export::fit_as_was`]) and as it is ([`Export::tabs`], then
    /// [`Export::fit_to`]), with a page of `chats` chats: the same bytes,
    /// the cap the largest halving whose tabs at [`TAB_MIN`] fit, only its
    /// tabs built, and none of them under the bound. The cap, and what the
    /// export says it cut.
    fn same(rows: &[Vec<Spec>], chats: usize, theme: usize) -> (Cap, Option<usize>) {
        let mut was = bare(rows, theme);
        for (p, r) in was.panes.iter_mut().zip(rows) {
            p.tabs = r.iter().map(built).collect();
            for t in &p.tabs {
                let n = serde_json::to_vec(t).unwrap().len();
                assert!(n >= TAB_MIN, "a tab of {n} bytes, under {TAB_MIN}");
            }
        }
        was.sessions = (chats > 0).then(|| page(&self::chats(chats), 0));
        was.fit_as_was();

        let mut now = bare(rows, theme);
        let room = ROOM.saturating_sub(serde_json::to_vec(&now).unwrap().len());
        let mut n = 0;
        let shapes: Vec<Shape> = rows.iter().map(|r| Shape { len: r.len(), current: r.iter().position(|t| t.current) }).collect();
        let cap = now.tabs(&shapes, |k, i, current| {
            n += 1;
            let t = &rows[k][i];
            assert_eq!(current, t.current, "pane {k}'s tab {i}: built as its current or not");
            Some(built(t))
        });
        now.sessions = (chats > 0).then(|| page(&self::chats(chats), 0));
        now.fit_to(cap);

        let (a, b) = (serde_json::to_vec(&was).unwrap(), serde_json::to_vec(&now).unwrap());
        let said =
            |e: &Export| (counts(e), serde_json::to_string(&e.truncated).unwrap(), e.sessions.as_ref().map(|s| (s.chats.len(), s.cursor)));
        assert!(a == b, "{} bytes as it was, {} as it is ({cap:?}): {:?} against {:?}", a.len(), b.len(), said(&was), said(&now));
        // The cap: the largest count whose bound fits, or the last.
        let most = rows.iter().map(Vec::len).max().unwrap_or(0);
        let fits = |per: usize| kept(rows, per) * TAB_MIN <= room;
        let levels: Vec<usize> = halvings(most).collect();
        let at = levels.iter().position(|&l| l == cap.at).expect("the cap is one of fit's counts");
        assert_eq!(cap.most, most);
        assert!(levels[..at].iter().all(|&l| !fits(l)), "{cap:?}: a larger count fits ({levels:?})");
        assert!(fits(cap.at) || at + 1 == levels.len(), "{cap:?}: over, and not the last count ({levels:?})");
        assert_eq!(n, kept(rows, cap.at), "{cap:?}: built past the cap");
        (cap, now.truncated.as_ref().and_then(|t| t.tabs_per_pane))
    }

    /// A small generator, the same every run.
    struct Rng(u64);

    impl Rng {
        fn below(&mut self, n: usize) -> usize {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            (self.0 % n.max(1) as u64) as usize
        }

        /// Up to `most` characters, ASCII, accented, CJK, an emoji, and
        /// those JSON escapes: a quote, a backslash, a control.
        fn text(&mut self, most: usize) -> String {
            const POOL: [char; 9] = ['a', 'Z', ' ', 'é', '漢', '🦀', '"', '\\', '\u{1}'];
            (0..self.below(most + 1)).map(|_| POOL[self.below(POOL.len())]).collect()
        }

        /// A pane of `n` tabs, small (short ASCII labels) or `fat` (long,
        /// unicode, escaped strings, paths), its current one somewhere or
        /// nowhere.
        fn pane(&mut self, n: usize, fat: bool) -> Vec<Spec> {
            const KINDS: [&str; 6] = ["chat", "settings", "usage", "worker", "image", "file"];
            let mut r: Vec<Spec> = (0..n)
                .map(|i| Spec {
                    n: i as u64 + 1,
                    kind: KINDS[self.below(6)],
                    chat: (self.below(2) == 0).then(|| format!("20261101-000000-{:04x}", i % 0xffff)),
                    label: if fat { self.text(LABEL_MAX) } else { "t".repeat(self.below(12)) },
                    worker: (fat && self.below(3) == 0).then(|| self.text(LABEL_MAX)),
                    path: (fat && self.below(2) == 0).then(|| self.text(PATH_MAX)),
                    current: false,
                    needs_you: self.below(2) == 0,
                    has_unsent: self.below(2) == 0,
                })
                .collect();
            let cur = match self.below(5) {
                0 => None,
                1 => Some(0),
                2 => n.checked_sub(1),
                3 => Some(n / 2),
                _ => Some(self.below(n)),
            };
            if let Some(t) = cur.and_then(|i| r.get_mut(i)) {
                t.current = true;
            }
            r
        }
    }

    /// D2's 8a: `state` built to its cap says what it said with every tab
    /// built, byte for byte ([`same`]), on panes of counts at and around
    /// each halving's boundary (0, 1, 2^k - 1, 2^k, 2^k + 1), one to nine
    /// panes, small tabs and fat ones (long, unicode, escaped labels and
    /// paths), the current tab anywhere or nowhere, a chat page or none;
    /// and the room hit exactly, a byte under and a byte over, at every
    /// count `fit` tries. The export states no total of the tabs: its
    /// cut's marks (`truncated`'s tabs a pane and chats, the page's
    /// cursor) are in the bytes compared.
    #[test]
    fn state_built_to_its_cap_says_what_every_tab_built_said() {
        let mut rng = Rng(0x8a_5eed);
        let around: Vec<usize> = std::iter::once(0).chain((0..=12).flat_map(|k| [(1usize << k) - 1, 1 << k, (1 << k) + 1])).collect();
        let (mut capped, mut kept_at, mut runs) = (0, 0, 0);
        let mut tally = |cap: Cap, per: Option<usize>| {
            runs += 1;
            capped += usize::from(cap.at < cap.most);
            kept_at += usize::from(cap.at < cap.most && per == Some(cap.at));
        };
        // One pane at each boundary.
        for &n in &around {
            let rows = vec![rng.pane(n, false)];
            let chats = [0, 3, 100][rng.below(3)];
            let (cap, per) = same(&rows, chats, 4);
            tally(cap, per);
        }
        // One to nine panes, counts from the boundaries to 1025, and 0 and 1.
        for _ in 0..24 {
            let rows: Vec<Vec<Spec>> = (0..1 + rng.below(9))
                .map(|_| {
                    let n = around[rng.below(33)];
                    rng.pane(n, false)
                })
                .collect();
            let (cap, per) = same(&rows, [0, 3, 100][rng.below(3)], 4);
            tally(cap, per);
        }
        // Fat tabs.
        for _ in 0..10 {
            let rows: Vec<Vec<Spec>> = (0..1 + rng.below(3))
                .map(|_| {
                    let n = rng.below(300);
                    rng.pane(n, true)
                })
                .collect();
            let (cap, per) = same(&rows, [0, 3][rng.below(2)], 4);
            tally(cap, per);
        }
        // The room hit exactly, a byte under, a byte over, at each count
        // fit tries: the first tab of the first pane with any (kept at
        // every count), its path there from the start, padded to it.
        for mut base in [
            vec![rng.pane(1000, false)],
            (0..3).map(|i| rng.pane([0, 1, 700][i], false)).collect(),
            (0..9).map(|_| rng.pane(200, false)).collect(),
        ] {
            base.iter_mut().find_map(|r| r.first_mut()).expect("a tab").path.get_or_insert_with(String::new);
            let most = base.iter().map(Vec::len).max().unwrap_or(0);
            for per in halvings(most) {
                let mut e = bare(&base, 4);
                for (p, r) in e.panes.iter_mut().zip(&base) {
                    p.tabs = r.iter().map(built).collect();
                    p.keep(per);
                }
                let size = serde_json::to_vec(&e).unwrap().len();
                for d in [-1isize, 0, 1] {
                    let Some(pad) = (ROOM as isize + d).checked_sub(size as isize).filter(|p| *p >= 0) else { continue };
                    let mut rows = base.clone();
                    let first = rows.iter_mut().find_map(|r| r.first_mut()).and_then(|t| t.path.as_mut()).expect("its path");
                    first.push_str(&"x".repeat(pad as usize));
                    let (cap, cut) = same(&rows, 0, 4);
                    tally(cap, cut);
                    let at = if d > 0 { per / 2 } else { per };
                    assert!(per == 1 || cut == (at < most).then_some(at), "{per} a pane at {d} past the room: cut to {cut:?}");
                }
            }
        }
        assert!(capped >= 20 && kept_at >= 3, "of {runs} runs, {capped} built to a cap, {kept_at} kept at it: the cap untried");
    }

    /// The cap, on tabs of exactly [`TAB_MIN`] bytes and a window whose
    /// room is exactly `n` of them: `n` a pane fits by the bound (the
    /// room hit), `n` and a current past them doesn't; a pane with none
    /// and one with one; nothing that fits but the last count; everything.
    #[test]
    fn the_cap_is_the_largest_count_whose_bound_fits() {
        let pane = |n: usize, cur: Option<usize>| -> Vec<Spec> { (0..n).map(|i| Spec { current: cur == Some(i), ..least() }).collect() };
        // The theme that leaves the room a whole number of tabs.
        let theme = |panes: usize| {
            let rows = vec![Vec::new(); panes];
            (4..4 + TAB_MIN).find(|&t| (ROOM - serde_json::to_vec(&bare(&rows, t)).unwrap().len()).is_multiple_of(TAB_MIN)).unwrap()
        };
        let room = |panes: usize, t: usize| (ROOM - serde_json::to_vec(&bare(&vec![Vec::new(); panes], t)).unwrap().len()) / TAB_MIN;
        let (t1, t2) = (theme(1), theme(2));
        let (n, m) = (room(1, t1), room(2, t2));
        let at = |rows: Vec<Vec<Spec>>, t: usize| same(&rows, 0, t).0;
        assert_eq!(at(vec![pane(n, Some(n - 1))], t1), Cap { most: n, at: n }, "the room hit: nothing left unbuilt");
        assert_eq!(at(vec![pane(2 * n + 1, Some(0))], t1), Cap { most: 2 * n + 1, at: n });
        assert_eq!(at(vec![pane(2 * n, Some(n))], t1), Cap { most: 2 * n, at: n / 2 }, "its current past them: one over");
        assert_eq!(at(vec![pane(2 * n, Some(n - 1))], t1), Cap { most: 2 * n, at: n }, "its current among them");
        assert_eq!(at(vec![pane(2 * m, None), pane(0, None)], t2), Cap { most: 2 * m, at: m }, "a pane with none");
        assert_eq!(at(vec![pane(2 * m, None), pane(1, Some(0))], t2), Cap { most: 2 * m, at: m / 2 }, "one more in a pane with one");
        assert_eq!(at(vec![pane(40, Some(39))], t1), Cap { most: 40, at: 40 }, "everything fits by the bound");
        assert_eq!(at(vec![pane(40, None)], ROOM), Cap { most: 40, at: 1 }, "nothing fits: the last count");
        assert_eq!(at(vec![pane(0, None)], ROOM), Cap { most: 0, at: 0 });
    }

    /// A tab's kind is the wire's word (an export's strings: `text`'s
    /// tests).
    #[test]
    fn a_tabs_kind_is_the_wires_word() {
        use crate::tabs::Kind;
        let words: Vec<&str> =
            [Kind::Session, Kind::Settings, Kind::Usage, Kind::Worker, Kind::Image, Kind::File].into_iter().map(kind).collect();
        assert_eq!(words, ["chat", "settings", "usage", "worker", "image", "file"]);
    }
}
