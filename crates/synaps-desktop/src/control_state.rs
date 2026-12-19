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
            if !self.panes.iter().any(|(i, x, _)| (*i, *x) == (id, e)) {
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
            if !self.tabs.iter().any(|(m, i, _)| (*m, *i) == (n, id)) {
                self.next_tab += 1;
                self.tabs.push((n, id, self.next_tab));
            }
        }
    }

    /// Pane `p`'s name, if settled.
    pub(crate) fn pane(&self, p: &Pane) -> Option<Pid> {
        let e = p.composer.entity_id();
        self.panes.iter().find(|(id, x, _)| (*id, *x) == (p.id, e)).and_then(|(_, _, n)| Pid::new(*n))
    }

    /// Tab `tab` of the pane named `pane`.
    pub(crate) fn tab(&self, pane: Pid, tab: u64) -> Option<Tid> {
        self.tabs.iter().find(|(n, id, _)| (*n, *id) == (pane.get(), tab)).and_then(|(_, _, n)| Tid::new(*n))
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
                tabs_total: list.len(),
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
    #[serde(skip)]
    tabs_total: usize,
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
            .filter_map(|s| {
                Some(ChatOut {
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
    chat: Text,
    #[serde(skip_serializing_if = "Option::is_none")]
    name: Option<Text>,
    #[serde(skip_serializing_if = "Option::is_none")]
    title: Option<Text>,
    #[serde(skip_serializing_if = "Option::is_none")]
    cwd: Option<Text>,
    busy: bool,
}

#[derive(Serialize)]
struct Truncated {
    /// Tabs shown of each pane's, at most this many.
    tabs_per_pane: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    chats: Option<usize>,
}

impl Export {
    fn size(&self) -> usize {
        serde_json::to_vec(self).map_or(usize::MAX, |v| v.len())
    }

    /// Within [`STATE_MAX`] (less room for the reply's frame): chats are
    /// dropped from the page's end, then each pane's tabs past the
    /// current one are cut to a shared count, halved until it fits.
    fn fit(&mut self) {
        const ROOM: usize = STATE_MAX - 4 * 1024;
        if self.size() <= ROOM {
            return;
        }
        let mut chats = None;
        if let Some(s) = self.sessions.as_mut() {
            while !s.chats.is_empty() {
                s.chats.truncate(s.chats.len() / 2);
                chats = Some(s.chats.len());
                if serde_json::to_vec(&*s).map_or(0, |v| v.len()) < ROOM / 4 {
                    break;
                }
            }
        }
        let mut per = self.panes.iter().map(|p| p.tabs_total).max().unwrap_or(0);
        self.truncated = Some(Truncated { tabs_per_pane: per, chats });
        while self.size() > ROOM && per > 1 {
            per /= 2;
            for p in &mut self.panes {
                if p.tabs.len() > per {
                    // The current tab always stays.
                    let current = p.tabs.iter().position(|t| t.current);
                    let keep: Vec<TabOut> = std::mem::take(&mut p.tabs)
                        .into_iter()
                        .enumerate()
                        .filter(|(i, _)| *i < per || Some(*i) == current)
                        .map(|(_, t)| t)
                        .collect();
                    p.tabs = keep;
                }
            }
            self.truncated = Some(Truncated { tabs_per_pane: per, chats });
        }
    }
}
