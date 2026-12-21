//! The command registry (app-control DESIGN v4.1 §3.1, D1): one table, in
//! the desk, of what can be done to the window. Each [`Spec`] is one
//! command as the lane and the CLI name it (`pane.split`): its args, the
//! upper bound of its effects (§3.2), the agent's version if it has one
//! (§3.3), and the [`Row`]s a user runs it by: a palette row, keys, or
//! both, each an instance of the Spec with its args (Split right is
//! `pane.split --side right`).
//!
//! D1 seeds it with D2's eight verbs and three reads. Their palette rows
//! take their titles and key labels from here, and their keys are bound
//! from here ([`crate::app::panel_keys`], [`crate::views::view_keys`],
//! [`crate::app::tab_keys`], [`crate::app::pane_keys`] read these rows),
//! so for these commands the palette, the keys and the listing can't
//! drift apart. D3 moves every other `AppAct` and key in, and deletes
//! `AppAct`. The registry is static data: nothing here runs, is hashed or
//! is tracked on a user action.

// The lane's `commands` read and its plans (D2) are what read most of it.
#![cfg_attr(not(test), allow(dead_code, reason = "app-control D2: the lane's `commands` read and its plans read the rest"))]

use serde_json::{Value, json};

use crate::palette::AppAct;

/// The OS a chord is spelled for: Windows as Linux, but for what its
/// layouts type with Ctrl+Alt (AltGr).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Os {
    Linux,
    Windows,
    Mac,
}

impl Os {
    pub(crate) const ALL: [Os; 3] = [Os::Linux, Os::Windows, Os::Mac];

    /// This build's.
    pub(crate) const fn here() -> Os {
        if cfg!(target_os = "macos") {
            Os::Mac
        } else if cfg!(target_os = "windows") {
            Os::Windows
        } else {
            Os::Linux
        }
    }

    /// Its name in the listing.
    pub(crate) const fn key(self) -> &'static str {
        match self {
            Os::Linux => "linux",
            Os::Windows => "windows",
            Os::Mac => "macos",
        }
    }
}

/// What a command may do: an upper bound, each a flag (§3.2). A plan's
/// effects are within its Spec's.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Effects(u16);

impl Effects {
    /// Nothing: a call that changes nothing (`panel.set` of a side as it is).
    pub(crate) const NONE: Effects = Effects(0);
    /// Returns data.
    pub(crate) const READ: Effects = Effects(1);
    /// What a pane shows changes, or a view covers it.
    pub(crate) const SHOW: Effects = Effects(1 << 1);
    /// A tab joins a pane's strip without being shown.
    pub(crate) const ADD: Effects = Effects(1 << 2);
    /// Tabs close.
    pub(crate) const REMOVE: Effects = Effects(1 << 3);
    /// The effective layout changes (sides, pane rectangles, the fold).
    pub(crate) const LAYOUT: Effects = Effects(1 << 4);
    /// A pane's list moves.
    pub(crate) const SCROLL: Effects = Effects(1 << 5);
    /// `attach_agent`: Mirror, no fallback, no read marking.
    pub(crate) const ATTACH: Effects = Effects(1 << 6);
    /// An attachment is released: no pane shows its store any more.
    pub(crate) const DETACH: Effects = Effects(1 << 7);
    /// A save follows.
    pub(crate) const PERSIST: Effects = Effects(1 << 8);
    /// The user's only (§4.3): refused before the args are parsed.
    pub(crate) const USER_ONLY: Effects = Effects(1 << 9);

    /// Each flag and its name, in the listing's order.
    const NAMES: [(Effects, &'static str); 10] = [
        (Effects::READ, "READ"),
        (Effects::SHOW, "SHOW"),
        (Effects::ADD, "ADD"),
        (Effects::REMOVE, "REMOVE"),
        (Effects::LAYOUT, "LAYOUT"),
        (Effects::SCROLL, "SCROLL"),
        (Effects::ATTACH, "DAEMON(attach)"),
        (Effects::DETACH, "DAEMON(detach)"),
        (Effects::PERSIST, "PERSIST"),
        (Effects::USER_ONLY, "USER_ONLY"),
    ];

    /// These and `other`'s.
    pub(crate) const fn and(self, other: Effects) -> Effects {
        Effects(self.0 | other.0)
    }

    /// Every flag of `other` is one of these.
    pub(crate) const fn has(self, other: Effects) -> bool {
        self.0 & other.0 == other.0
    }

    /// No flag outside `bound`.
    pub(crate) const fn within(self, bound: Effects) -> bool {
        self.0 & !bound.0 == 0
    }

    /// Their names, in [`Effects::NAMES`]' order.
    pub(crate) fn names(self) -> Vec<&'static str> {
        Self::NAMES.iter().filter(|(e, _)| self.has(*e)).map(|(_, n)| *n).collect()
    }
}

/// What an argument takes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Kind {
    /// An id of this kind (`chat`, `tab`, `pane`): `state` gives them.
    Id(&'static str),
    /// One of these words. `item:<id>` is the prefix form `item:` and an id.
    OneOf(&'static [&'static str]),
    /// A whole number in this range, both ends in.
    Int(u32, u32),
    /// Present or not.
    Flag,
    /// Text, at most this many bytes.
    Text(u32),
}

impl Kind {
    /// As the listing writes it.
    fn spelled(self) -> String {
        match self {
            Kind::Id(of) => format!("id:{of}"),
            Kind::OneOf(words) => format!("enum:{}", words.join("|")),
            Kind::Int(lo, hi) => format!("int:{lo}..={hi}"),
            Kind::Flag => "flag".into(),
            Kind::Text(max) => format!("text:{max}"),
        }
    }
}

/// One argument of a command: `<chat>` (positional) or `--pane P`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Arg {
    pub name: &'static str,
    pub kind: Kind,
    pub required: bool,
    pub positional: bool,
}

const fn arg(name: &'static str, kind: Kind) -> Arg {
    Arg { name, kind, required: false, positional: false }
}

const fn positional(name: &'static str, kind: Kind) -> Arg {
    Arg { name, kind, required: true, positional: true }
}

/// A positional argument with another form, so not required: `tab.show
/// <tab> | --nth/--next/--prev/--last` (DESIGN §3.3; Shady #212 P3).
const fn positional_or(name: &'static str, kind: Kind) -> Arg {
    Arg { name, kind, required: false, positional: true }
}

/// A row's chords, per OS, as GPUI spells them (`ctrl-\`), and the key
/// context they're bound in. The first is the one its label shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Keys {
    pub linux: &'static [&'static str],
    pub windows: &'static [&'static str],
    pub mac: &'static [&'static str],
    pub context: Option<&'static str>,
}

impl Keys {
    const NONE: Keys = Keys { linux: &[], windows: &[], mac: &[], context: None };

    /// The same chords on Linux and Windows, these on macOS, no context.
    const fn pc_mac(pc: &'static [&'static str], mac: &'static [&'static str]) -> Keys {
        Keys { linux: pc, windows: pc, mac, context: None }
    }

    /// On `os`.
    pub(crate) const fn on(&self, os: Os) -> &'static [&'static str] {
        match os {
            Os::Linux => self.linux,
            Os::Windows => self.windows,
            Os::Mac => self.mac,
        }
    }
}

/// How a user runs a command: a palette row, keys, or both. An instance of
/// its [`Spec`], with the args it stands for (in the user's form: the
/// panel rows toggle).
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Row {
    /// The palette row's title (also the key's name in the listing).
    pub title: &'static str,
    pub args: &'static [(&'static str, &'static str)],
    pub keys: Keys,
    /// The GPUI action (in `synaps_desktop`) its keys are bound to.
    pub action: Option<&'static str>,
    /// Its palette row's act, if it has one.
    pub app: Option<AppAct>,
}

impl Row {
    /// Its key's label on this OS, as the palette shows it: its first chord.
    pub(crate) fn label_here(&self) -> Option<gpui_kit::SharedString> {
        self.keys.on(Os::here()).first().map(|c| label(c, Os::here() == Os::Mac).into())
    }
}

/// The agent's version of a command (§3.3): a separate handler, its
/// effects within its Spec's.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct AgentVariant {
    pub effects: Effects,
    /// What it does differently from the user's, in one line.
    pub how: &'static str,
}

/// One command (§3.1).
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Spec {
    /// `noun.verb`: the CLI's `noun verb`, the wire's `cmd`.
    pub id: &'static str,
    pub title: &'static str,
    /// One line of help.
    pub summary: &'static str,
    pub args: &'static [Arg],
    /// The upper bound (§3.2) for the user's version and the agent's.
    pub effects: Effects,
    /// The lane's version, if any. None: the user's only.
    pub agent: Option<AgentVariant>,
    /// How a user runs it. None for a read, or where its user rows are
    /// dynamic (a session row, the wheel).
    pub rows: &'static [Row],
}

impl Spec {
    /// It has palette rows.
    pub(crate) fn palette(&self) -> bool {
        self.rows.iter().any(|r| r.app.is_some())
    }
}

use Effects as E;

const PANE: Arg = arg("pane", Kind::Id("pane"));
const SIDES: Kind = Kind::OneOf(&["right", "down"]);
const OPEN_CLOSED: Kind = Kind::OneOf(&["open", "closed"]);

/// Split right: Ctrl+\ (down if the pane is narrow).
pub(crate) const SPLIT_RIGHT: Row = Row {
    title: "Split right",
    args: &[("side", "right")],
    keys: Keys { context: Some(crate::app::PANES_CTX), ..Keys::pc_mac(&["ctrl-\\"], &["cmd-\\"]) },
    action: Some("SplitRight"),
    app: Some(AppAct::SplitRight),
};

/// Split down: Ctrl+Shift+\, spelled both ways (AppKit may report the
/// shifted key as `|`).
pub(crate) const SPLIT_DOWN: Row = Row {
    title: "Split down",
    args: &[("side", "down")],
    keys: Keys { context: Some(crate::app::PANES_CTX), ..Keys::pc_mac(&["ctrl-shift-\\", "ctrl-|"], &["cmd-shift-\\", "cmd-|"]) },
    action: Some("SplitDown"),
    app: Some(AppAct::SplitDown),
};

/// Close pane: the palette's (no key).
pub(crate) const CLOSE_PANE: Row =
    Row { title: "Close pane", args: &[("pane", "focused")], keys: Keys::NONE, action: None, app: Some(AppAct::ClosePane) };

/// The rail's fold key.
pub(crate) const TOGGLE_RAIL: Row = Row {
    title: "Toggle sessions rail",
    args: &[("rail", "toggle")],
    keys: Keys::pc_mac(&["ctrl-b"], &["cmd-b"]),
    action: Some("ToggleRail"),
    app: Some(AppAct::ToggleRail),
};

/// The right panel's fold key.
pub(crate) const TOGGLE_RIGHT: Row = Row {
    title: "Toggle right panel",
    args: &[("right", "toggle")],
    keys: Keys::pc_mac(&["ctrl-alt-b"], &["cmd-alt-b"]),
    action: Some("ToggleRight"),
    app: Some(AppAct::ToggleRight),
};

/// Settings: Ctrl+, (Cmd on macOS).
pub(crate) const SETTINGS: Row = Row {
    title: "Settings",
    args: &[("view", "settings")],
    keys: Keys::pc_mac(&["ctrl-,"], &["cmd-,"]),
    action: Some("OpenSettings"),
    app: Some(AppAct::Settings),
};

/// Usage: Ctrl+Shift+U (Cmd on macOS), and Ctrl+Alt+U on Linux, where
/// IBus takes Ctrl+Shift+U for Unicode entry while a text field has the
/// focus. Never on Windows, where Ctrl+Alt is AltGr.
pub(crate) const USAGE: Row = Row {
    title: "Usage",
    args: &[("view", "usage")],
    keys: Keys { linux: &["ctrl-shift-u", "ctrl-alt-u"], windows: &["ctrl-shift-u"], mac: &["cmd-shift-u"], context: None },
    action: Some("OpenUsage"),
    app: Some(AppAct::Usage),
};

/// Ctrl+W, the palette's Detach: the visible tab closes, its session keeps
/// running.
pub(crate) const CLOSE_TAB: Row = Row {
    title: "Detach (close tab)",
    args: &[("tab", "visible")],
    keys: Keys::pc_mac(&["ctrl-w"], &["cmd-w"]),
    action: Some("CloseTab"),
    app: Some(AppAct::Detach),
};

/// The next tab: Ctrl+Tab and Ctrl+PageDown; on macOS Ctrl+Tab (Cmd+Tab is
/// the app switcher), Cmd+Shift+] (spelled both ways: AppKit may report the
/// shifted key as `}`) and Cmd+PageDown.
pub(crate) const NEXT_TAB: Row = Row {
    title: "Next tab",
    args: &[("next", "")],
    keys: Keys::pc_mac(&["ctrl-tab", "ctrl-pagedown"], &["ctrl-tab", "cmd-shift-]", "cmd-}", "cmd-pagedown"]),
    action: Some("NextTab"),
    app: None,
};

/// The previous tab, as [`NEXT_TAB`] the other way.
pub(crate) const PREV_TAB: Row = Row {
    title: "Previous tab",
    args: &[("prev", "")],
    keys: Keys::pc_mac(&["ctrl-shift-tab", "ctrl-pageup"], &["ctrl-shift-tab", "cmd-shift-[", "cmd-{", "cmd-pageup"]),
    action: Some("PrevTab"),
    app: None,
};

/// Tab `n` of [`TAB_NTH`]: its title, `--nth`, chords and action.
macro_rules! nth {
    ($title:literal, $n:literal, $pc:literal, $mac:literal, $action:literal) => {
        Row { title: $title, args: &[("nth", $n)], keys: Keys::pc_mac(&[$pc], &[$mac]), action: Some($action), app: None }
    };
}

/// Tabs 1–8: Ctrl+1–8 (Cmd on macOS).
pub(crate) const TAB_NTH: [Row; 8] = [
    nth!("Tab 1", "1", "ctrl-1", "cmd-1", "Tab1"),
    nth!("Tab 2", "2", "ctrl-2", "cmd-2", "Tab2"),
    nth!("Tab 3", "3", "ctrl-3", "cmd-3", "Tab3"),
    nth!("Tab 4", "4", "ctrl-4", "cmd-4", "Tab4"),
    nth!("Tab 5", "5", "ctrl-5", "cmd-5", "Tab5"),
    nth!("Tab 6", "6", "ctrl-6", "cmd-6", "Tab6"),
    nth!("Tab 7", "7", "ctrl-7", "cmd-7", "Tab7"),
    nth!("Tab 8", "8", "ctrl-8", "cmd-8", "Tab8"),
];

/// The last tab: Ctrl+9 (Cmd on macOS).
pub(crate) const LAST_TAB: Row =
    Row { title: "Last tab", args: &[("last", "")], keys: Keys::pc_mac(&["ctrl-9"], &["cmd-9"]), action: Some("LastTab"), app: None };

/// tab.show's rows: next, previous, 1–8, last.
const TAB_SHOW_ROWS: [Row; 11] =
    [NEXT_TAB, PREV_TAB, TAB_NTH[0], TAB_NTH[1], TAB_NTH[2], TAB_NTH[3], TAB_NTH[4], TAB_NTH[5], TAB_NTH[6], TAB_NTH[7], LAST_TAB];

/// D2's eight verbs and three reads, as §3.3 and §3.4 give them.
pub(crate) static SPECS: [Spec; 11] = [
    Spec {
        id: "session.open",
        title: "Open a chat",
        summary: "Open a live chat in a pane that isn't focused, as a new tab, or in a new split",
        args: &[positional("chat", Kind::Id("chat")), PANE, arg("split", SIDES)],
        effects: E::SHOW.and(E::ADD).and(E::LAYOUT).and(E::ATTACH).and(E::DETACH).and(E::PERSIST),
        agent: Some(AgentVariant {
            effects: E::SHOW.and(E::ADD).and(E::LAYOUT).and(E::ATTACH).and(E::DETACH).and(E::PERSIST),
            how: "a new tab in a pane that isn't focused, through the navigation path; live chats only; already open: its tab, nothing changes",
        }),
        rows: &[],
    },
    Spec {
        id: "tab.show",
        title: "Show a tab",
        summary: "Show a tab in its pane",
        args: &[
            positional_or("tab", Kind::Id("tab")),
            arg("nth", Kind::Int(1, 8)),
            arg("next", Kind::Flag),
            arg("prev", Kind::Flag),
            arg("last", Kind::Flag),
            PANE,
        ],
        effects: E::SHOW.and(E::ATTACH).and(E::DETACH).and(E::PERSIST),
        agent: Some(AgentVariant {
            effects: E::SHOW.and(E::ATTACH).and(E::DETACH).and(E::PERSIST),
            how: "tabs.focus on a pane that isn't focused, then the navigation path; never reconcile(None)",
        }),
        rows: &TAB_SHOW_ROWS,
    },
    Spec {
        id: "tab.close",
        title: "Close a tab",
        summary: "Close a tab; its chat keeps running. A pane's last tab closes the pane",
        args: &[positional("tab", Kind::Id("tab"))],
        effects: E::REMOVE.and(E::SHOW).and(E::LAYOUT).and(E::ATTACH).and(E::DETACH).and(E::PERSIST),
        agent: Some(AgentVariant {
            effects: E::REMOVE.and(E::SHOW).and(E::LAYOUT).and(E::ATTACH).and(E::DETACH).and(E::PERSIST),
            how: "tabs.close, then the navigation path; refused whole if the reveal would show a chat that isn't live; detach only",
        }),
        rows: &[CLOSE_TAB],
    },
    Spec {
        id: "pane.split",
        title: "Split a pane",
        summary: "Split a pane right or down; the new pane is empty",
        args: &[PANE, arg("side", SIDES)],
        effects: E::LAYOUT.and(E::ADD).and(E::PERSIST),
        agent: Some(AgentVariant {
            effects: E::LAYOUT.and(E::ADD).and(E::PERSIST),
            how: "split_at without focus_pane, the session tab or focus_composer, as a cut; focus stays where it is",
        }),
        rows: &[SPLIT_RIGHT, SPLIT_DOWN],
    },
    Spec {
        id: "pane.close",
        title: "Close a pane",
        summary: "Close a pane and its tabs; their chats keep running",
        args: &[positional("pane", Kind::Id("pane"))],
        effects: E::REMOVE.and(E::LAYOUT).and(E::DETACH).and(E::PERSIST),
        agent: Some(AgentVariant {
            effects: E::REMOVE.and(E::LAYOUT).and(E::DETACH).and(E::PERSIST),
            how: "close_pane through in_pane, as a cut, under the read hold; never the focused pane",
        }),
        rows: &[CLOSE_PANE],
    },
    Spec {
        id: "panel.set",
        title: "Open or close a side panel",
        summary: "Open or close the sessions rail or the right panel",
        args: &[arg("rail", OPEN_CLOSED), arg("right", OPEN_CLOSED)],
        effects: E::LAYOUT.and(E::PERSIST),
        agent: Some(AgentVariant {
            effects: E::LAYOUT.and(E::PERSIST),
            how: "toggled without its fold of the other side, as a cut; a side that can't open alone is busy: no_room",
        }),
        rows: &[TOGGLE_RAIL, TOGGLE_RIGHT],
    },
    Spec {
        id: "view.open",
        title: "Open Settings or Usage",
        summary: "Open Settings or Usage in a pane",
        args: &[positional("view", Kind::OneOf(&["settings", "usage"])), PANE],
        effects: E::SHOW.and(E::DETACH),
        agent: Some(AgentVariant {
            effects: E::SHOW.and(E::DETACH),
            how: "open_view into a pane that isn't focused, without its focus of another pane; open elsewhere: that pane, nothing changes",
        }),
        rows: &[SETTINGS, USAGE],
    },
    Spec {
        id: "scroll.to",
        title: "Scroll a pane",
        summary: "Scroll a pane's list to its top, its bottom or an item",
        args: &[positional("to", Kind::OneOf(&["top", "bottom", "item:<id>"])), PANE],
        effects: E::SCROLL,
        agent: Some(AgentVariant {
            effects: E::SCROLL,
            how: "the pane's ListState, on a pane that isn't focused, with no glide; bottom follows the tail",
        }),
        rows: &[],
    },
    Spec {
        id: "state",
        title: "The window's state",
        summary: "Each window: its sides, fold, split tree and focused pane; each pane: its tabs, frozen, focused, Find and scroll",
        args: &[arg("sessions", Kind::Flag), arg("cursor", Kind::Text(256))],
        effects: E::READ,
        agent: Some(AgentVariant { effects: E::READ, how: "built in one UI turn when asked; strings capped, 64 KiB at most" }),
        rows: &[],
    },
    Spec {
        id: "commands",
        title: "The commands",
        summary: "This table, with what's unavailable now for the target",
        args: &[arg("all", Kind::Flag)],
        effects: E::READ,
        agent: Some(AgentVariant { effects: E::READ, how: "the registry, with off evaluated for the target; --all adds the user's only" }),
        rows: &[],
    },
    Spec {
        id: "log",
        title: "The control log",
        summary: "The lane's audit log, newest last",
        args: &[arg("last", Kind::Int(1, 200)), arg("request-id", Kind::Text(128))],
        effects: E::READ,
        agent: Some(AgentVariant { effects: E::READ, how: "the window's audit entries; by request id, that call's" }),
        rows: &[],
    },
];

/// `chord` (as GPUI spells it) as the palette shows it: `Ctrl+Shift+\` on
/// Linux and Windows, `⌘⇧\` on macOS, modifiers in the chord's order.
pub(crate) fn label(chord: &str, mac: bool) -> String {
    // The key follows the last `-`; `ctrl--` is Ctrl and the minus key.
    let (mods, key) = match chord.strip_suffix("--") {
        Some(mods) => (mods, "-"),
        None => chord.rsplit_once('-').unwrap_or(("", chord)),
    };
    let mut out = String::new();
    for m in mods.split('-').filter(|m| !m.is_empty()) {
        out.push_str(match m {
            "ctrl" if mac => "⌃",
            "ctrl" => "Ctrl+",
            "alt" if mac => "⌥",
            "alt" => "Alt+",
            "shift" if mac => "⇧",
            "shift" => "Shift+",
            "cmd" => "⌘",
            other => other,
        });
    }
    match key {
        "tab" => out.push_str("Tab"),
        "pageup" => out.push_str("PageUp"),
        "pagedown" => out.push_str("PageDown"),
        k => out.push_str(&k.to_uppercase()),
    }
    out
}

/// The registry as the CLI's cached listing gives it, and the lane's
/// `commands` read with each Spec's `off` for the target window
/// (`crate::control_lane::commands`; `fixtures/commands.json` is its
/// golden copy): each Spec with its args, effects, agent version and rows,
/// each row's chords and labels on each OS.
pub(crate) fn listing() -> Value {
    Value::Array(SPECS.iter().map(spec_json).collect())
}

fn spec_json(s: &Spec) -> Value {
    let args: Vec<Value> = s
        .args
        .iter()
        .map(|a| json!({"name": a.name, "kind": a.kind.spelled(), "required": a.required, "positional": a.positional}))
        .collect();
    let agent = s.agent.map_or(Value::Null, |a| json!({"effects": a.effects.names(), "how": a.how}));
    json!({
        "id": s.id,
        "title": s.title,
        "summary": s.summary,
        "args": args,
        "effects": s.effects.names(),
        "agent": agent,
        "palette": s.palette(),
        "rows": s.rows.iter().map(row_json).collect::<Vec<_>>(),
    })
}

fn row_json(r: &Row) -> Value {
    let mut keys = serde_json::Map::new();
    for os in Os::ALL {
        let chords: Vec<Value> = r.keys.on(os).iter().map(|c| json!({"chord": c, "label": label(c, os == Os::Mac)})).collect();
        keys.insert(os.key().into(), Value::Array(chords));
    }
    let args: serde_json::Map<String, Value> = r.args.iter().map(|(k, v)| ((*k).to_string(), Value::from(*v))).collect();
    json!({
        "title": r.title,
        "args": args,
        "palette": r.app.is_some(),
        "keys": keys,
        "context": r.keys.context,
    })
}

impl crate::app::AppView {
    /// Why Spec `id` can't run in this window now, for the user and an
    /// agent alike (§3.1, `off`; the palette's reasons): a split with split
    /// panes off in its settings or all nine panes open, a close with one
    /// pane. None: nothing in the window stops it. Never authorization (§4:
    /// the gates, the focused pane) and never a call's args (a pane with no
    /// room, a tab not there): the call says those.
    pub(crate) fn command_off(&self, id: &str) -> Option<&'static str> {
        match id {
            "pane.split" if !self.split_on() => Some("split panes are off"),
            "pane.split" => self.panes.free_id().is_none().then_some(crate::split::Refused::Most.note()),
            "pane.close" => (self.panes.len() < 2).then_some("one pane"),
            _ => None,
        }
    }
}

#[cfg(test)]
#[path = "commands_tests.rs"]
mod tests;
