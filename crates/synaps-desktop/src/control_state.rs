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
use text::{Listed, TabRef};

/// The provenance probe (§4.6 "Tests"): CI's compile-fail step builds it,
/// and the compiler must refuse each of its lines. Never in a build.
#[cfg(feature = "provenance-probe")]
#[path = "control_state/probe.rs"]
mod probe;

/// The chat list's page (`state --sessions`).
pub(crate) const SESSIONS_PAGE: usize = 100;

#[cfg(test)]
thread_local! {
    /// Tests: the tabs `state` built, and the JSON bytes its room's checks
    /// sized, on this thread.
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

    /// `state` (§3.4), built now, in this turn.
    pub(crate) fn control_state(
        &self,
        names: &Names,
        grant: Option<GrantId>,
        args: &Map<String, Value>,
        window: &Window,
        cx: &App,
    ) -> Result<Value, Failure> {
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
        let mut out = self.control_export(names, grant, window, cx);
        if sessions {
            out.sessions = Some(Sessions::page(&Listed::all(self), from));
        }
        out.fit();
        Ok(serde_json::to_value(&out).expect("serializes"))
    }

    fn control_export(&self, names: &Names, grant: Option<GrantId>, window: &Window, cx: &App) -> Export {
        let l = crate::layout::effective(&self.layout_in(1.));
        let side = |s: Side| if matches!(s, Side::Open(_)) { "open" } else { "strip" };
        let choice = &cx.global::<crate::theme::Scheme>().choice;
        let right_attention = matches!(self.rail_now(), crate::agent_rail::Now::Prompt(_) | crate::agent_rail::Now::Card);
        let focused = self.panes.get(self.panes.focused).and_then(|p| names.pane(p));
        let mut panes = Vec::new();
        for p in self.panes.tree.leaves().iter().filter_map(|id| self.panes.get(*id)) {
            let Some(n) = names.pane(p) else { continue };
            let tabs = self.tabs_of(p);
            let current = tabs.current().map(|t| t.id);
            let drafts = if p.id == self.panes.cur.id { &self.drafts } else { &p.parked.drafts };
            let composer = !p.composer.read(cx).value().is_empty() || !p.secret_input.read(cx).value().is_empty();
            let list: Vec<TabOut> = TabRef::strip(self, p.id)
                .into_iter()
                .filter_map(|t| {
                    let id = names.tab(n, t.id)?;
                    let is_current = current == Some(t.id);
                    #[cfg(test)]
                    BUILT.with(|b| b.set(b.get() + 1));
                    Some(TabOut {
                        id,
                        kind: kind(t.kind),
                        chat: Text::tab_chat(t),
                        label: Text::tab_label(t),
                        worker: Text::tab_worker(t),
                        path: Text::tab_path(t),
                        current: is_current,
                        needs_you: t.session.as_deref().is_some_and(|s| self.asks(s)),
                        has_unsent: t.session.as_deref().is_some_and(|s| drafts.holds_text(s) || self.block_drafts.holds(s))
                            || (is_current && composer),
                    })
                })
                .collect();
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
                tabs: list,
            });
        }
        Export {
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
        }
    }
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

impl Export {
    fn size(&self) -> usize {
        let n = serde_json::to_vec(self).map_or(usize::MAX, |v| v.len());
        #[cfg(test)]
        SIZED.with(|b| b.set(b.get().saturating_add(n)));
        n
    }

    fn over(&self) -> bool {
        self.size() > ROOM
    }

    /// Within [`ROOM`]: the chat page is cut from its end first, halved
    /// until it fits, its cursor then naming the first chat cut; then each
    /// pane's tabs past a shared count, the current one always kept, the
    /// count halved until it fits. What was cut is stated.
    fn fit(&mut self) {
        if !self.over() {
            return;
        }
        let mut cut = Truncated::default();
        while self.over() {
            let Some(s) = self.sessions.as_mut().filter(|s| !s.chats.is_empty()) else { break };
            let keep = s.chats.len() / 2;
            s.cursor = Some(Cursor(s.chats[keep].at));
            s.chats.truncate(keep);
            cut.chats = Some(keep);
        }
        // The count halved from the most any pane has down to 1: a bounded
        // run, stopped once it fits.
        let most = self.panes.iter().map(|p| p.tabs.len()).max().unwrap_or(0);
        for per in std::iter::successors(Some(most), |p| (*p > 1).then_some(p / 2)).skip(1) {
            if !self.over() {
                break;
            }
            for p in &mut self.panes {
                p.keep(per);
            }
            cut.tabs_per_pane = Some(per);
        }
        self.truncated = Some(cut);
    }
}

#[cfg(test)]
mod tests {
    use cards_spec::control::{LABEL_MAX, PATH_MAX, PaneId as Pid, STATE_MAX, TabId as Tid};

    use super::{
        Attention, Cursor, Export, Listed, PaneOut, ROOM, SESSIONS_PAGE, ScrollOut, Sessions, SplitOut, TabOut, Text, Truncated, WindowOut,
        kind,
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
