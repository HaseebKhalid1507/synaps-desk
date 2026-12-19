//! App control's reads of the window (D2a-2): `rev` and the layout
//! signature it is over (§2.2), the wire's names for panes and tabs
//! (§2.1), and `state` (§3.4) built as an export (§4.6).
//!
//! - **`rev`** is the view's ([`AppView::rev`]): the signature computed on
//!   demand, in the turn that needs it (an admission, right after a
//!   commit, every read), one more whenever it differs from the last one
//!   computed. Nothing is tracked on the user's actions: their changes are
//!   found the same way. (D2b's verbs read the same `rev`.)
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

use std::cell::Cell;
use std::hash::{Hash, Hasher};

use cards_spec::control::frame::Failure;
use cards_spec::control::{Code, Fault, GrantId, LABEL_MAX, PATH_MAX, PaneId as Pid, STATE_MAX, TabId as Tid};
use gpui_kit::*;
use serde::Serialize;
use serde_json::{Map, Value};

use crate::app::{AppView, Side};
use crate::pane::{Pane, PaneId};
use crate::rail::State;

/// The chat list's page (`state --sessions`).
pub(crate) const SESSIONS_PAGE: usize = 100;

/// A window's `rev` (§2.2): one more each time the layout signature
/// computed differs from the last one computed. The first computed is 0.
/// A `Cell`: reads compute it through a shared borrow.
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

/// The wire's names (§2.1), never reused within the process.
#[derive(Debug, Default)]
pub(crate) struct Names {
    /// A pane's incarnation (its id and its composer) and its number.
    panes: Vec<(PaneId, EntityId, u64)>,
    /// A tab: its pane's number, its id, its number.
    tabs: Vec<(u64, u64, u64)>,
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
        let mut tabs = Vec::new();
        for p in v.panes.iter() {
            let n = self.pane(p).map_or(0, Pid::get);
            tabs.extend(tabs_of(v, p).iter().map(|t| (n, t.id)));
        }
        self.tabs.retain(|(n, id, _)| tabs.contains(&(*n, *id)));
        for (n, id) in tabs {
            if self.tab_of(n, id).is_none() {
                self.next_tab += 1;
                self.tabs.push((n, id, self.next_tab));
            }
        }
    }

    fn pane_of(&self, id: PaneId, e: EntityId) -> Option<u64> {
        self.panes.iter().find(|(i, x, _)| (*i, *x) == (id, e)).map(|(_, _, n)| *n)
    }

    fn tab_of(&self, pane: u64, tab: u64) -> Option<u64> {
        self.tabs.iter().find(|(m, i, _)| (*m, *i) == (pane, tab)).map(|(_, _, n)| *n)
    }

    /// Pane `p`'s name, if settled.
    pub(crate) fn pane(&self, p: &Pane) -> Option<Pid> {
        self.pane_of(p.id, p.composer.entity_id()).and_then(Pid::new)
    }

    /// Tab `tab` of the pane named `pane`.
    pub(crate) fn tab(&self, pane: Pid, tab: u64) -> Option<Tid> {
        self.tab_of(pane.get(), tab).and_then(Tid::new)
    }

    /// Tests: how many panes and tabs are named.
    #[cfg(test)]
    pub(crate) fn named(&self) -> (usize, usize) {
        (self.panes.len(), self.tabs.len())
    }
}

/// Pane `p`'s tabs: the model's for the pane acted on, its parked ones
/// otherwise.
pub(crate) fn tabs_of<'a>(v: &'a AppView, p: &'a Pane) -> &'a crate::tabs::Tabs {
    if p.id == v.panes.cur.id { &v.model.tabs } else { &p.parked.tabs }
}

impl AppView {
    /// The window's `rev` (§2.2), computed now.
    pub(crate) fn rev(&self) -> u64 {
        self.ctl_rev.at(self.signature())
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
            let tabs = tabs_of(self, p);
            (p.id, tabs.current().map(|t| t.id), p.search.open).hash(&mut h);
            tabs.iter().for_each(|t| (t.id, t.kind as u8).hash(&mut h));
        }
        self.panes.focused.hash(&mut h);
        // The sides and the fold don't depend on the scale.
        let l = crate::layout::effective(&self.layout_in(1.));
        (matches!(l.rail, Side::Open(_)), matches!(l.right, Side::Open(_)), l.right_drawn, l.folded).hash(&mut h);
        h.finish()
    }

    /// Session `id` is NEEDS YOU or ASKED.
    fn control_asks(&self, id: &str) -> bool {
        self.model.sessions.iter().find(|s| s.id == id).is_some_and(|s| matches!(self.model.fact(s), State::NeedsYou | State::Asked))
    }

    /// Pane `p` is frozen: any of its tabs needs you, or its store has a
    /// prompt waiting.
    fn control_frozen(&self, p: &Pane) -> bool {
        !self.model.lives[p.live].transcript.pending_prompts().is_empty()
            || tabs_of(self, p).iter().filter_map(|t| t.session.as_deref()).any(|s| self.control_asks(s))
    }

    /// The kind of element that has the keys, never its content.
    fn focus_kind(&self, window: &Window, cx: &App) -> &'static str {
        if self.palette.is_some() {
            return "palette";
        }
        let p = &self.panes.cur;
        if p.search.input.as_ref().is_some_and(|i| i.read(cx).focus_handle(cx).is_focused(window)) {
            return "find";
        }
        if p.composer.read(cx).focus_handle(cx).is_focused(window) {
            return "composer";
        }
        match self.model.tabs.visible().map(|t| t.kind) {
            Some(crate::tabs::Kind::Settings | crate::tabs::Kind::Usage) => "view",
            _ if self.card_up() => "card",
            _ => "list",
        }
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
            out.sessions = Some(Sessions::page(&self.model.sessions, from));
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
            let tabs = tabs_of(self, p);
            let current = tabs.current().map(|t| t.id);
            let drafts = if p.id == self.panes.cur.id { &self.drafts } else { &p.parked.drafts };
            let composer = !p.composer.read(cx).value().is_empty() || !p.secret_input.read(cx).value().is_empty();
            let list: Vec<TabOut> = tabs
                .iter()
                .filter_map(|t| {
                    let id = names.tab(n, t.id)?;
                    let chat = t.session.as_deref().and_then(Text::chat);
                    let is_current = current == Some(t.id);
                    Some(TabOut {
                        id,
                        kind: kind(t.kind),
                        chat,
                        label: Text::label(&t.label),
                        worker: t.worker.as_ref().map(|w| Text::label(&w.name)),
                        path: t.file.as_ref().and_then(|f| f.path()).map(|k| Text::path(k.as_str())),
                        current: is_current,
                        needs_you: t.session.as_deref().is_some_and(|s| self.control_asks(s)),
                        has_unsent: t.session.as_deref().is_some_and(|s| drafts.holds_text(s) || self.block_drafts.holds(s))
                            || (is_current && composer),
                    })
                })
                .collect();
            panes.push(PaneOut {
                id: n,
                focused: p.id == self.panes.focused,
                frozen: self.control_frozen(p),
                find: p.search.open.then_some(FindOut { query: None, by: "user" }),
                scroll: ScrollOut { top: p.list.logical_scroll_top().item_ix },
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
                rail: side(l.rail),
                right: if l.right_drawn { side(l.right) } else { "none" },
                folded: l.folded,
                attention: Attention { rail: self.model.sessions.iter().any(|s| self.control_asks(&s.id)), right: right_attention },
                theme: Text::word(&choice.theme),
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
fn tree(n: &crate::split::Node, v: &AppView, names: &Names) -> Value {
    match n {
        crate::split::Node::Leaf(id) => serde_json::json!({ "pane": v.panes.get(*id).and_then(|p| names.pane(p)) }),
        crate::split::Node::Split { axis, kids, ratios } => serde_json::json!({
            "split": if matches!(axis, crate::split::Axis::Row) { "row" } else { "column" },
            "shares": ratios.iter().map(|r| (r * 100.).round() as u32).collect::<Vec<_>>(),
            "kids": kids.iter().map(|k| tree(k, v, names)).collect::<Vec<_>>(),
        }),
    }
}

/// A string in an export (§4.6): only these make one, each from a
/// declared source, and each capped.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(transparent)]
pub(crate) struct Text(String);

impl Text {
    fn capped(s: &str, max: usize) -> Text {
        let mut end = s.len().min(max);
        while !s.is_char_boundary(end) {
            end -= 1;
        }
        Text(s[..end].to_string())
    }

    /// A chat's id (daemon data).
    fn chat(s: &str) -> Option<Text> {
        cards_spec::control::target::Chat::parse(s).map(|_| Text(s.to_string()))
    }

    /// A tab's or a chat's label, name, title or worker (daemon data).
    fn label(s: &str) -> Text {
        Text::capped(s, LABEL_MAX)
    }

    /// A daemon-host path (`DaemonPath`: the daemon's, as the wire carried it).
    fn path(s: &str) -> Text {
        Text::capped(s, PATH_MAX)
    }

    /// A theme's name: the app's own word.
    fn word(s: &str) -> Text {
        Text::capped(s, 64)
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
    rail: &'static str,
    right: &'static str,
    folded: bool,
    attention: Attention,
    theme: Text,
    text_size: u8,
    focused: Option<Pid>,
    focus: &'static str,
    split: Value,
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

#[derive(Serialize)]
struct ScrollOut {
    /// The list's row at the top.
    top: usize,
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
    cursor: Option<String>,
}

impl Sessions {
    fn page(all: &[synaps_client::SessionMeta], from: usize) -> Sessions {
        let chats = all
            .iter()
            .skip(from)
            .take(SESSIONS_PAGE)
            .enumerate()
            .filter_map(|(i, s)| {
                Some(ChatOut {
                    at: from + i,
                    chat: Text::chat(&s.id)?,
                    name: s.name.as_deref().map(Text::label),
                    title: s.title.as_deref().map(Text::label),
                    cwd: s.cwd.as_deref().map(Text::path),
                    busy: s.busy,
                })
            })
            .collect();
        let next = from + SESSIONS_PAGE;
        Sessions { chats, cursor: (next < all.len()).then(|| format!("c{next}")) }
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
const ROOM: usize = STATE_MAX - 4 * 1024;

impl Export {
    fn size(&self) -> usize {
        serde_json::to_vec(self).map_or(usize::MAX, |v| v.len())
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
            s.cursor = Some(format!("c{}", s.chats[keep].at));
            s.chats.truncate(keep);
            cut.chats = Some(keep);
        }
        let mut per = self.panes.iter().map(|p| p.tabs.len()).max().unwrap_or(0);
        while self.over() && per > 1 {
            per /= 2;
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
    use cards_spec::control::{LABEL_MAX, PATH_MAX, PaneId as Pid, TabId as Tid};
    use serde_json::Value;

    use super::{Attention, Export, PaneOut, ROOM, Rev, SESSIONS_PAGE, ScrollOut, Sessions, TabOut, Text, Truncated, WindowOut, kind};

    fn tab(n: u64, current: bool, path: usize) -> TabOut {
        TabOut {
            id: Tid::new(n).unwrap(),
            kind: "file",
            chat: None,
            label: Text::label(&"l".repeat(LABEL_MAX)),
            worker: None,
            path: Some(Text(("p").repeat(path))),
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
                rail: "open",
                right: "none",
                folded: false,
                attention: Attention { rail: false, right: false },
                theme: Text::word("nord"),
                text_size: 16,
                focused: None,
                focus: "composer",
                split: Value::Null,
            },
            panes: (1..=panes)
                .map(|p| PaneOut {
                    id: Pid::new(p).unwrap(),
                    focused: false,
                    frozen: false,
                    find: None,
                    scroll: ScrollOut { top: 0 },
                    tabs: (1..=tabs).map(|t| tab(p * 1000 + t, t == tabs, path)).collect(),
                })
                .collect(),
            sessions: (chats > 0).then(|| Sessions::page(&self::chats(chats), 0)),
            truncated: None,
        }
    }

    fn counts(e: &Export) -> Vec<usize> {
        e.panes.iter().map(|p| p.tabs.len()).collect()
    }

    /// One pane whose export is `extra` bytes past its room (0: exactly at it).
    fn exact(extra: usize) -> Export {
        let mut e = export(1, 1, 0, 0);
        while ROOM - e.size() > 2 * PATH_MAX {
            let next = e.panes[0].tabs.len() as u64 + 2;
            e.panes[0].tabs.insert(0, tab(next, false, PATH_MAX));
        }
        let fill = ROOM - e.size() + extra;
        e.panes[0].tabs[0].path = Some(Text("p".repeat(PATH_MAX + fill)));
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
        assert_eq!(e.sessions.as_ref().unwrap().cursor.as_deref(), Some(format!("c{kept}").as_str()));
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
        let s = Sessions::page(&chats(SESSIONS_PAGE), 0);
        assert_eq!((s.chats.len(), s.cursor), (SESSIONS_PAGE, None));
        let s = Sessions::page(&chats(SESSIONS_PAGE + 1), 0);
        assert_eq!((s.chats.len(), s.cursor.as_deref()), (SESSIONS_PAGE, Some("c100")));
        let s = Sessions::page(&chats(150), 100);
        assert_eq!((at(&s), s.cursor), ((100..150).collect::<Vec<_>>(), None));
        let s = Sessions::page(&chats(250), 100);
        assert_eq!((s.chats.len(), s.cursor.as_deref()), (SESSIONS_PAGE, Some("c200")));
        let mut odd = chats(3);
        odd[1].id = "not a chat".into();
        assert_eq!(at(&Sessions::page(&odd, 0)), [0, 2]);
    }

    /// An export's strings: capped on a character's boundary; a chat is the
    /// wire's or nothing; a tab's kind is the wire's word.
    #[test]
    fn texts_are_capped_and_named() {
        assert_eq!(Text::capped("ééé", 5).0, "éé");
        assert_eq!(Text::capped("ééé", 4).0, "éé");
        assert_eq!(Text::capped("ééé", 3).0, "é");
        assert_eq!(Text::capped("abc", 9).0, "abc");
        assert_eq!(Text::label(&"x".repeat(LABEL_MAX + 5)).0.len(), LABEL_MAX);
        assert_eq!(Text::chat("20261101-000000-0001"), Some(Text("20261101-000000-0001".into())));
        assert_eq!(Text::chat("a b"), None);
        use crate::tabs::Kind;
        let words: Vec<&str> =
            [Kind::Session, Kind::Settings, Kind::Usage, Kind::Worker, Kind::Image, Kind::File].into_iter().map(kind).collect();
        assert_eq!(words, ["chat", "settings", "usage", "worker", "image", "file"]);
    }

    /// `rev`: the first computed is 0; one more each time it differs from
    /// the last computed; the same again, the same.
    #[test]
    fn rev_counts_changes_of_the_signature() {
        let r = Rev::default();
        assert_eq!([r.at(5), r.at(5), r.at(6), r.at(6), r.at(5), r.at(7)], [0, 0, 1, 1, 2, 3]);
    }
}
