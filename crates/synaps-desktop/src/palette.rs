//! The palette (polish.md P16): one overlay, two modes. Ctrl+P opens GO TO
//! (open sessions, the attached session's workers, history, Settings and
//! Usage); Ctrl+K opens COMMANDS (the app's actions, each with its key,
//! and the engine's slash commands). The other key, or Tab, flips the mode;
//! Esc closes it and gives the focus back. Change theme… and Change
//! accent… open their lists in place, each row shown across the window as
//! the selection moves (PLAN §1.10's pickers with live preview): Enter
//! keeps it, a cancel puts back what it opened on. Opened by key, so it is
//! there at once; the selection quad and the list height spring on `snap`. No GPUI
//! in the logic ([`Palette`], [`score`]); [`AppView::render_palette`] draws
//! it on the overlay box.

use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use synaps_client::CommandReply;

use crate::app::{AppView, display, mono};
use crate::commands as cmd;
use crate::fonts::TextPx as _;
use crate::fonts::{self, label, size};
use crate::named::RowAction;
use crate::rail::State;
use crate::subagents::Liveness;
use crate::theme::Palette as Colors;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Mode {
    GoTo,
    Commands,
}

/// A group head.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Group {
    /// The open agent cards (D3, [`crate::presence`]): first.
    Waiting,
    Sessions,
    Workers,
    /// Before HISTORY: never under the shown rows' cap ([`SHOWN_MAX`]).
    Views,
    /// Every path key of the sessions folded here, newest sighting first
    /// (file-viewer DESIGN §5): its first [`FILES_IDLE`] when nothing is
    /// typed, so HISTORY still shows; all of them to a query.
    Files,
    History,
    Commands,
    /// Change theme…'s list (PLAN §1.10's pickers): Follow the Synaps
    /// config, then the 20.
    Themes,
    /// Change accent…'s: the theme's own, the 6 presets, Exact colour….
    Accents,
    /// Agent control…'s (app control §4.2): Off and Any for this window.
    Control,
}

impl Group {
    fn head(self) -> &'static str {
        match self {
            Group::Themes => label::THEME,
            Group::Accents => label::ACCENT,
            Group::Control => label::AGENT_CONTROL,
            Group::Waiting => label::WAITING,
            Group::Sessions => label::SESSIONS,
            Group::Workers => label::WORKERS,
            Group::History => label::HISTORY,
            Group::Views => label::VIEWS,
            Group::Files => label::FILES,
            Group::Commands => label::COMMANDS,
        }
    }
}

/// An app action's palette row: its act, title, key, meta and, when it
/// can't run, why.
type AppEntry = (AppAct, &'static str, Option<SharedString>, SharedString, Option<&'static str>);

/// What the app does when picked.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum AppAct {
    NewSession,
    ToggleRail,
    ToggleRight,
    Settings,
    Usage,
    ThemeNext,
    ThemePrev,
    /// Change theme… and Change accent…: their lists in place, each
    /// previewed across the window as the selection moves.
    ChangeTheme,
    ChangeAccent,
    Motion,
    FoldAll,
    UnfoldAll,
    JumpWaiting,
    /// Ctrl+Shift+J: the oldest waiting agent card (D3).
    JumpCard,
    Favourite,
    Halt,
    Detach,
    /// The composer foot's pickers ([`crate::choice`]).
    ChangeModel,
    ChangeThinking,
    /// Split panes (split.md §2: the palette's pane actions).
    SplitRight,
    SplitDown,
    FocusPane(usize),
    FocusNextPane,
    FocusPrevPane,
    MoveTabNext,
    MoveTabPrev,
    Equalise,
    ClosePane,
    JoinPanes,
    /// `x`, `u` or `p` on the block walked when the palette opened (D7's
    /// keys, [`AppView::wish_at`]).
    BlockWish(crate::walk::Wish),
    /// App control (§4.2): Off and Any for this window, in place
    /// ([`AppView::control_door`]); STOP.
    AgentControl,
    AgentStop,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Act {
    /// A session row (attach, or resume from history), as the rail's.
    Row(RowAction),
    /// A worker of the attached session (its tray id): its view.
    Worker(u64),
    App(AppAct),
    /// An engine slash command ([`ENGINE`]).
    Engine(&'static str),
    /// An open agent card: the binding its row shows (session, call, card
    /// id; D3), the one a pick goes to.
    Card(crate::presence::Key),
    /// A row of Change theme…'s or Change accent…'s list.
    Choose(Choose),
    /// A path key of a session's index: its file tab (§5).
    File {
        session: std::sync::Arc<str>,
        key: crate::wirefiles::PathKey,
    },
    /// Agent control…'s rows: Any (`true`) or Off for this window.
    Control(bool),
}

/// What a row of Change theme…'s or Change accent…'s list chooses.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Choose {
    /// Follow the Synaps config (no theme picked).
    Follow,
    Theme(&'static str),
    /// The theme bound now, picked and none of the 20 (a `themes/` file):
    /// its own row, kept as it is (Shady #151 R1 11a-03).
    Kept,
    /// An accent; `None`: the theme's own.
    Accent(Option<u32>),
    /// Exact colour…: Settings › Accent, its hex field focused.
    Exact,
}

/// Which list a preview is of.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Previewing {
    Theme,
    Accent,
}

/// Ctrl K's theme or accent picker, open: the raw binding it opened on
/// (the theme shown and whether it followed the Synaps config, the accent
/// override), which a cancel puts back (PLAN §1.10: never the resolved
/// value; a theme that followed the config follows it again), and the tab
/// it opened over.
#[derive(Clone, Debug)]
pub(crate) struct Preview {
    pub what: Previewing,
    pub theme: String,
    pub raw: crate::palettes::Raw,
    pub follows: bool,
    pub accent: Option<u32>,
    pub tab: Option<u64>,
    /// The row that is the binding (`current`): Enter on it keeps it and
    /// writes nothing (Shady #151 R1 11a-03).
    pub on: Choose,
    /// A row of Change theme…'s previewed since it opened: what the
    /// pickers' reading lands is previewed again (Shady #151 R3-02).
    pub shown: bool,
}

/// A row's lead glyph: a session's state, a worker's, or none.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Lead {
    None,
    Session(State),
    Worker(Liveness),
    /// A theme's three colours (its canvas, `prompt_fg`, `claude_label`).
    Chips([u32; 3]),
    /// An accent's colour.
    Swatch(u32),
    /// A file's: what the newest call that carried its content carried.
    File(crate::wirefiles::Carried),
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Entry {
    pub group: Group,
    pub act: Act,
    pub title: SharedString,
    /// `~/folder · age · cost`, matched after the title.
    pub meta: SharedString,
    /// The key hint (or `owner` on an engine command).
    pub key: Option<SharedString>,
    pub lead: Lead,
    /// Its lead's clock (spinners v2 §1): its session's or its worker's,
    /// as the rail row and the chip have it.
    pub clock: u64,
    /// Its order when nothing is typed (state rank, recency), and the tie
    /// break when something is.
    pub rank: u32,
    /// It cannot act now: why (picked, the note says so).
    pub off: Option<SharedString>,
    /// Its title is a machine name (a named session's handle, a session's
    /// id): mono, as the rail and the tab draw it (C2).
    pub mono: bool,
}

impl Entry {
    pub fn new(group: Group, act: Act, title: impl Into<SharedString>) -> Self {
        Entry {
            group,
            act,
            title: title.into(),
            meta: SharedString::default(),
            key: None,
            lead: Lead::None,
            clock: 0,
            rank: 0,
            off: None,
            mono: false,
        }
    }
}

/// The slash commands the daemon runs (`EngineCommand`): a static list, the
/// daemon has no listing (polish.md §7). Each is owner-only, as every
/// engine command; `true`: it needs an argument (picked bare, the palette
/// waits for it).
pub(crate) const ENGINE: [(&str, bool, &str); 7] = [
    ("compact", false, "summarise the conversation so far"),
    ("model", true, "switch model (this session): provider/model"),
    ("context", false, "what the context holds"),
    ("trace", false, "the request trace"),
    ("budget", false, "the session's budget"),
    ("workers", false, "the session's workers"),
    ("confirms", false, "allow-all approvals: status, reset"),
];

/// `/name arg` as typed (the composer's text, the palette's query): an
/// engine command and its argument, if `name` is one of [`ENGINE`].
pub(crate) fn engine_of(text: &str) -> Option<(&'static str, &str)> {
    let t = text.trim();
    let t = t.strip_prefix('/').unwrap_or(t);
    let (name, arg) = t.split_once(char::is_whitespace).map_or((t, ""), |(n, a)| (n, a.trim()));
    ENGINE.iter().find(|e| e.0 == name).map(|e| (e.0, arg))
}

/// The whole of `text` as one valid invocation of an engine command: its
/// name and the argument to send. Anything else is not a command: the
/// composer sends it as a message, as it always has (`/model is this the
/// wrong one?`, `/workers are stuck`, `/usr/bin`).
pub(crate) fn invocation(text: &str) -> Option<(&'static str, String)> {
    let rest = text.trim().strip_prefix('/')?;
    let (name, arg) = rest.split_once(char::is_whitespace).map_or((rest, ""), |(n, a)| (n, a.trim()));
    let name = ENGINE.iter().find(|e| e.0 == name)?.0;
    valid(name, arg)
}

/// Not one valid invocation but a command's own words: `/model` bare or
/// with one word (`/model sonnet`: not an id it takes), or a subcommand
/// of the command's that its grammar does not take
/// (`/workers cancel scout`, `/budget time 30`, `/context auto 1`). A
/// command mistyped, never prose: the composer shows its [`usage`] and
/// keeps the text (`/workers are stuck` is prose: a message).
pub(crate) fn near_miss(text: &str) -> Option<&'static str> {
    let rest = text.trim().strip_prefix('/')?;
    let (name, arg) = rest.split_once(char::is_whitespace).map_or((rest, ""), |(n, a)| (n, a.trim()));
    let name = ENGINE.iter().find(|e| e.0 == name)?.0;
    let words: &[&str] = match name {
        "context" => &["status", "off", "auto"],
        "trace" => &["status", "next"],
        "budget" => &["status", "time"],
        "workers" => &["status", "cancel", "reconcile"],
        "confirms" => &["status", "reset"],
        _ => &[],
    };
    let miss = match arg.split_whitespace().next() {
        _ if name == "model" => arg.split_whitespace().nth(1).is_none(),
        None => false,
        Some(w) => words.contains(&w.to_ascii_lowercase().as_str()),
    };
    (miss && valid(name, arg).is_none()).then_some(name)
}

/// What a command says while a turn runs (the TUI's rule, for the
/// composer and the palette alike): it is not run. (HALT is in the foot.)
pub(crate) fn mid_turn(name: &str) -> String {
    format!("/{name}: not while a turn runs")
}

/// What a command says where this window may not drive the session
/// (`why`: [`crate::model::Model::input_gate`]'s), short enough for the
/// composer's foot at 1280 (its tooltip has it whole too).
pub(crate) fn not_here(name: &str, why: &str) -> String {
    match why {
        "read-only here: another client owns this session's input" => format!("/{name}: another client has the input"),
        "read-only: this window observes the session" => format!("/{name}: this window observes"),
        // Reconnecting, switching, not attached: the reason's head.
        why => format!("/{name} not run · {}", why.split(':').next().unwrap_or(why)),
    }
}

/// `arg` as `name`'s grammar (the daemon's, agent-engine
/// `engine/commands.rs`, the same on v0.11.1 and v0.12) has it: the
/// argument to send (its words one space apart; `/compact`'s instructions
/// as typed), or `None`. `/model` takes one model id; the rest their
/// subcommands; `/compact` any instructions.
pub(crate) fn valid(name: &str, arg: &str) -> Option<(&'static str, String)> {
    let name = ENGINE.iter().find(|e| e.0 == name)?.0;
    let w: Vec<&str> = arg.split_whitespace().collect();
    let worker = |h: &str| h == "all" || h.strip_prefix("sa_").is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()));
    let count = |n: &str| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit());
    let duration = |d: &str| d.strip_suffix(['s', 'm', 'h']).is_some_and(count);
    let ok = match (name, w.as_slice()) {
        ("compact", _) => return Some((name, arg.trim().to_string())),
        ("model", [id]) => model_id(id),
        ("context", [] | ["status" | "off" | "auto"]) | ("trace", [] | ["status" | "next"] | ["next", "content"]) => true,
        ("context", ["auto", a, b]) => count(a) && count(b),
        ("budget", [] | ["status"] | ["time", "off"]) => true,
        ("budget", ["time", d]) => duration(d),
        ("workers", [] | ["status"]) | ("confirms", [] | ["status" | "reset"]) => true,
        ("workers", ["cancel" | "reconcile", h]) => worker(h),
        _ => false,
    };
    ok.then(|| (name, w.join(" ")))
}

/// A model id as `/model` takes it: one token of letters, digits and
/// `-._/:@`, with a digit, `-` or `/` in it (`openai/gpt-5.1`,
/// `claude-opus-4-6`, `o3`), not a word of prose.
fn model_id(id: &str) -> bool {
    id.starts_with(|c: char| c.is_ascii_alphanumeric())
        && id.chars().all(|c| c.is_ascii_alphanumeric() || "-._/:@".contains(c))
        && id.chars().any(|c| c.is_ascii_digit() || c == '-' || c == '/')
}

/// What a command takes, said when the palette's argument is not that.
pub(crate) fn usage(name: &str) -> &'static str {
    match name {
        "model" => "usage: /model <provider/model-id>",
        "context" => "usage: /context [status | off | auto | auto <pressure> <rollover>]",
        "trace" => "usage: /trace [status | next | next content]",
        "budget" => "usage: /budget [status | time <30m, 4h …> | time off]",
        "workers" => "usage: /workers [status | cancel <sa_N|all> | reconcile <sa_N|all>]",
        "confirms" => "usage: /confirms [status | reset]",
        _ => "usage: /compact [instructions]",
    }
}

/// What the composer's note line says of a slash command's answer: a line,
/// or how many lines its row at the transcript's end holds
/// ([`synaps_client::Transcript::output`]).
pub(crate) fn reply_note(name: &str, reply: &CommandReply) -> String {
    let first = |t: &str| t.lines().map(str::trim).find(|l| !l.is_empty()).unwrap_or("").to_string();
    match reply {
        // `/compact` answers nothing: whether it started, the log says.
        CommandReply::Done(t) if first(t).is_empty() && name == "compact" => "/compact: asked · see the transcript".into(),
        CommandReply::Done(t) if first(t).is_empty() => format!("/{name}: done"),
        // More than a line: the transcript's row has it, just above (a
        // first line is often a header: never the note's last word).
        CommandReply::Done(t) => match t.trim().lines().count() {
            1 => format!("/{name}: {}", first(t)),
            n => format!("/{name}: {n} lines, in the transcript"),
        },
        CommandReply::NotRun(why) => format!("/{name} not run: {}", first(why)),
        CommandReply::Unknown(why) => format!("/{name}: unknown — {}", first(why)),
        _ => format!("/{name}: answered"),
    }
}

/// Rows shown at most (the rest are a query away): history can list
/// thousands, and every shown row is drawn each frame.
pub(crate) const SHOWN_MAX: usize = 120;

/// FILES' rows shown when nothing is typed: the newest sightings (the
/// rest are a query away, as HISTORY's past the cap).
pub(crate) const FILES_IDLE: u32 = 8;

/// A FILES row's glyph: what its newest content was (§5): whole, in part,
/// none kept.
pub(crate) fn carried_glyph(c: crate::wirefiles::Carried) -> &'static str {
    match c {
        crate::wirefiles::Carried::Complete => "●",
        crate::wirefiles::Carried::Partial => "◐",
        crate::wirefiles::Carried::Nothing => "○",
    }
}

/// How well `q` (lowercase, non-empty) matches `text`: a prefix best, then
/// a word's start, then anywhere, then its letters in order (tighter,
/// earlier runs score higher). `None`: no match.
#[cfg(test)]
pub(crate) fn score(q: &str, text: &str) -> Option<u32> {
    hit(q, text).map(|h| h.0)
}

/// [`score`], and the characters of `text` it ranked on (indices of its
/// chars, ascending): what the row lights up.
pub(crate) fn hit(q: &str, text: &str) -> Option<(u32, Vec<usize>)> {
    // One lowercase char per char of `text`: the indices are its own.
    let t: Vec<char> = text.chars().map(|c| c.to_lowercase().next().unwrap_or(c)).collect();
    let q: Vec<char> = q.chars().collect();
    let n = q.len();
    let len_pen = (t.len() as u32 / 8).min(100);
    let pen = |at: usize| (at as u32).min(200);
    let word = |i: usize| i == 0 || !t[i - 1].is_alphanumeric();
    let run = |i: usize| (i..i + n).collect::<Vec<_>>();
    let found = || (0..(t.len() + 1).saturating_sub(n)).filter(|&i| t[i..i + n] == q[..]);
    if n == 0 {
        return None;
    }
    if t.starts_with(&q) {
        return Some((4000 - len_pen, run(0)));
    }
    if let Some(at) = found().find(|&i| word(i)) {
        return Some((3000 - pen(at) - len_pen, run(at)));
    }
    if let Some(at) = found().next() {
        return Some((2000 - pen(at) - len_pen, run(at)));
    }
    // Subsequence: each letter after the last, greedily; a letter at a
    // word's start or right after the last one scores.
    let mut s: i32 = 1000;
    let mut at = Vec::with_capacity(n);
    let mut from = 0;
    for &qc in &q {
        let i = from + t[from..].iter().position(|&c| c == qc)?;
        s += match at.last() {
            Some(&l) if i == l + 1 => 8,
            _ if word(i) => 6,
            _ => -(i as i32 - at.last().map_or(0, |&l| l as i32)).min(20),
        };
        at.push(i);
        from = i + 1;
    }
    Some((s.clamp(1, 1999) as u32, at))
}

/// `text` with the chars at `at` (char indices) in `color`, the rest as
/// they are (no fill: VS Code's quick open).
pub(crate) fn marked(text: &SharedString, at: &[usize], color: Hsla) -> StyledText {
    let mut ranges: Vec<std::ops::Range<usize>> = Vec::new();
    for (k, (b, c)) in text.char_indices().enumerate() {
        if at.binary_search(&k).is_ok() {
            match ranges.last_mut() {
                Some(r) if r.end == b => r.end = b + c.len_utf8(),
                _ => ranges.push(b..b + c.len_utf8()),
            }
        }
    }
    let style = HighlightStyle { color: Some(color), ..Default::default() };
    StyledText::new(text.clone()).with_highlights(ranges.into_iter().map(|r| (r, style)))
}

/// One line of the list: a group head, or a shown row.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Line {
    Head(Group),
    Row(usize),
}

pub(crate) const ROW_H: f32 = 32.;
pub(crate) const HEAD_H: f32 = 28.;

#[derive(Clone, Debug)]
pub(crate) struct Palette {
    pub mode: Mode,
    /// What is typed, lowercased and trimmed.
    pub query: String,
    /// What is typed, trimmed (an engine command's argument keeps its case).
    pub raw: String,
    /// Each mode's rows (rebuilt when the lists change).
    pub goto: Vec<Entry>,
    pub commands: Vec<Entry>,
    /// The mode's rows the query keeps, best first (indices).
    pub shown: Vec<usize>,
    /// The shown rows' matched chars (indices): in the title, or in the
    /// meta when the row matched there ([`hit`]).
    pub marks: Vec<(Vec<usize>, Vec<usize>)>,
    /// Index into `shown`.
    pub sel: usize,
    /// The query held an engine command and its argument (`model x`).
    pub arg: Option<(&'static str, String)>,
    /// The selection was moved by a key since the rows were filtered: a
    /// rebuild keeps it on its row; else it stays on the first.
    pub moved: bool,
    /// Change theme…'s or Change accent…'s rows, in place of the mode's
    /// while its list is open.
    pub sub: Option<Vec<Entry>>,
}

impl Palette {
    pub fn new(mode: Mode, goto: Vec<Entry>, commands: Vec<Entry>) -> Self {
        let mut p = Palette {
            mode,
            query: String::new(),
            raw: String::new(),
            goto,
            commands,
            shown: Vec::new(),
            marks: Vec::new(),
            sel: 0,
            arg: None,
            moved: false,
            sub: None,
        };
        p.filter();
        p
    }

    pub fn entries(&self) -> &[Entry] {
        if let Some(sub) = &self.sub {
            return sub;
        }
        match self.mode {
            Mode::GoTo => &self.goto,
            Mode::Commands => &self.commands,
        }
    }

    /// A list in place of the mode's (Change theme…'s): nothing typed, the
    /// row that acts as `on` selected.
    pub fn open_sub(&mut self, rows: Vec<Entry>, on: &Act) {
        self.sub = Some(rows);
        (self.query, self.raw) = (String::new(), String::new());
        self.filter();
        if let Some(k) = self.shown.iter().position(|&i| self.entries()[i].act == *on) {
            self.sel = k;
        }
    }

    /// The open list's rows anew (Change theme…'s, as a reading lands):
    /// matched, ranked and marked again against what is typed; the
    /// selection stays on its row (its action) while that still matches,
    /// moved or not, else it is on the first match, as typing leaves it.
    pub fn set_sub(&mut self, rows: Vec<Entry>) {
        if self.sub.as_ref() == Some(&rows) {
            return;
        }
        let (was, moved) = (self.selected().map(|e| e.act.clone()), self.moved);
        self.sub = Some(rows);
        self.filter();
        if let Some(k) = was.and_then(|a| self.shown.iter().position(|&i| self.entries()[i].act == a)) {
            (self.sel, self.moved) = (k, moved);
        }
    }

    /// The mode's rows again, nothing typed.
    pub fn close_sub(&mut self) {
        self.sub = None;
        (self.query, self.raw) = (String::new(), String::new());
        self.filter();
    }

    /// Tab, or the other mode's key: the other mode, its first row (none
    /// while a list is open in place of the mode's).
    pub fn flip(&mut self) {
        if self.sub.is_some() {
            return;
        }
        self.set_mode(if self.mode == Mode::GoTo { Mode::Commands } else { Mode::GoTo });
    }

    pub fn set_mode(&mut self, mode: Mode) {
        if self.mode != mode && self.sub.is_none() {
            self.mode = mode;
            self.filter();
        }
    }

    pub fn set_query(&mut self, typed: &str) {
        let raw = typed.trim();
        if raw != self.raw {
            self.raw = raw.to_string();
            self.query = raw.to_lowercase();
            self.filter();
        }
    }

    /// New rows (the lists changed): the selection stays on its row.
    pub fn set_entries(&mut self, goto: Vec<Entry>, commands: Vec<Entry>) {
        if goto == self.goto && commands == self.commands {
            return;
        }
        // A list open in place of the mode's: its rows are its own.
        if self.sub.is_some() {
            (self.goto, self.commands) = (goto, commands);
            return;
        }
        let was = self.selected().map(|e| e.act.clone()).filter(|_| self.moved);
        (self.goto, self.commands) = (goto, commands);
        self.filter();
        if let Some(i) = was.and_then(|a| self.shown.iter().position(|&i| self.entries()[i].act == a)) {
            self.sel = i;
            self.moved = true;
        }
    }

    /// The rows the query keeps: nothing typed, every row in group order by
    /// rank; else the matches, groups by their best match, rows by score
    /// (title first, then meta), ties by rank.
    fn filter(&mut self) {
        let q = self.query.as_str();
        // Commands: `model provider/x` is /model with that argument.
        self.arg = None;
        if self.mode == Mode::Commands
            && self.sub.is_none()
            && let Some((name, arg)) = engine_of(&self.raw).filter(|(_, a)| !a.is_empty())
        {
            self.arg = Some((name, arg.to_string()));
        }
        let entries = self.entries();
        type Hit = (usize, u32, (Vec<usize>, Vec<usize>));
        let mut hits: Vec<Hit> = entries
            .iter()
            .enumerate()
            .filter_map(|(i, e)| {
                if q.is_empty() {
                    return (e.group != Group::Files || e.rank < FILES_IDLE).then(|| (i, 0, Default::default()));
                }
                if let Some((name, _)) = self.arg
                    && e.act == Act::Engine(name)
                {
                    return Some((i, 5000, Default::default()));
                }
                let title = hit(q, &e.title).map(|(s, at)| (i, s, (at, Vec::new())));
                let meta = || hit(q, &e.meta).filter(|h| h.0 >= 2000).map(|(s, at)| (i, s - 1500, (Vec::new(), at)));
                title.or_else(meta)
            })
            .collect();
        let best = |g: Group| hits.iter().filter(|h| entries[h.0].group == g).map(|h| h.1).max().unwrap_or(0);
        let mut groups: Vec<Group> = entries.iter().map(|e| e.group).collect();
        groups.sort();
        groups.dedup();
        if !q.is_empty() {
            groups.sort_by_key(|&g| std::cmp::Reverse(best(g)));
        }
        let place = |g: Group| groups.iter().position(|&x| x == g).unwrap_or(usize::MAX);
        hits.sort_by(|a, b| {
            let (ea, eb) = (&entries[a.0], &entries[b.0]);
            place(ea.group).cmp(&place(eb.group)).then(b.1.cmp(&a.1)).then(ea.rank.cmp(&eb.rank)).then(a.0.cmp(&b.0))
        });
        hits.truncate(SHOWN_MAX);
        (self.shown, self.marks) = hits.into_iter().map(|h| (h.0, h.2)).unzip();
        self.sel = 0;
        self.moved = false;
    }

    pub fn selected(&self) -> Option<&Entry> {
        self.shown.get(self.sel).map(|&i| &self.entries()[i])
    }

    /// ↓ / ↑, wrapping; PageDown / PageUp by `page` rows, stopping at the
    /// ends.
    pub fn step(&mut self, by: isize, wrap: bool) {
        let n = self.shown.len() as isize;
        if n == 0 {
            return;
        }
        let to = self.sel as isize + by;
        self.sel = if wrap { to.rem_euclid(n) } else { to.clamp(0, n - 1) } as usize;
        self.moved = true;
    }

    /// The list's lines: a head before each group's first row.
    pub fn lines(&self) -> Vec<Line> {
        let entries = self.entries();
        let mut out = Vec::with_capacity(self.shown.len() + 5);
        let mut last = None;
        for (k, &i) in self.shown.iter().enumerate() {
            let g = entries[i].group;
            if last != Some(g) {
                out.push(Line::Head(g));
                last = Some(g);
            }
            out.push(Line::Row(k));
        }
        out
    }
}

/// Where a line starts, and the list's whole height.
pub(crate) fn line_y(lines: &[Line]) -> (Vec<f32>, f32) {
    let mut y = 0.;
    let ys = lines
        .iter()
        .map(|l| {
            let at = y;
            y += if matches!(l, Line::Head(_)) { HEAD_H } else { ROW_H };
            at
        })
        .collect();
    (ys, y)
}

/// The query field's placeholder.
pub(crate) const PLACEHOLDER: &str = "go to a session, worker or view · Tab: commands";
const PLACEHOLDER_THEME: &str = "a theme · Enter keeps it · Esc puts it back";
const PLACEHOLDER_ACCENT: &str = "an accent · Enter keeps it · Esc puts it back";
const PLACEHOLDER_COMMANDS: &str = "run a command, or /compact, /model provider/name · Tab: go to";

/// The palette's keys while it is open, on the root ahead of its query
/// field's own bindings (capture phase): ↑/↓ and PageUp/PageDown move the
/// selection, Enter picks, Tab flips the mode, Esc closes it (an IME
/// composition's Esc is the composition's). The app's keys under it do
/// nothing (the tabs, the panels, the text size, F2, Ctrl+D, the workers'
/// keys): only Ctrl+P / Ctrl+K and Ctrl+J (the card, which closes it) act.
/// Closed, they go on to whatever has the focus.
pub(crate) fn capture_keys(d: Stateful<Div>, cx: &Context<AppView>) -> Stateful<Div> {
    use gpui_kit::base::input::{Enter, Escape, IndentInline, MoveDown, MovePageDown, MovePageUp, MoveUp, OutdentInline};
    fn on<A: Action>(
        d: Stateful<Div>,
        cx: &Context<AppView>,
        f: impl Fn(&mut AppView, &A, &mut Window, &mut Context<AppView>) + 'static,
    ) -> Stateful<Div> {
        d.capture_action(cx.listener(move |this: &mut AppView, a: &A, window, cx| {
            if this.palette.is_some() {
                cx.stop_propagation();
                f(this, a, window, cx);
            }
        }))
    }
    let d = on(d, cx, |this, _: &MoveUp, _, cx| this.palette_step(-1, true, cx));
    let d = on(d, cx, |this, _: &MoveDown, _, cx| this.palette_step(1, true, cx));
    let d = on(d, cx, |this, _: &MovePageUp, _, cx| this.palette_step(-PAGE, false, cx));
    let d = on(d, cx, |this, _: &MovePageDown, _, cx| this.palette_step(PAGE, false, cx));
    let d = on(d, cx, |this, _: &IndentInline, window, cx| this.palette_flip(window, cx));
    let d = on(d, cx, |this, _: &OutdentInline, window, cx| this.palette_flip(window, cx));
    let d = d.capture_action(cx.listener(|this: &mut AppView, _: &Escape, window, cx| {
        if this.palette.is_none()
            || this.palette_input.update(cx, |s, cx| gpui_kit::EntityInputHandler::marked_text_range(s, window, cx)).is_some()
        {
            return;
        }
        cx.stop_propagation();
        this.close_palette(window, cx);
    }));
    macro_rules! inert {
        ($d:expr, $($a:ident),* $(,)?) => {
            $d$(.capture_action(cx.listener(|this: &mut AppView, _: &crate::app::$a, _, cx| {
                if this.palette.is_some() {
                    cx.stop_propagation();
                }
            })))*
        };
    }
    let d = inert!(
        d,
        ToggleRail,
        ToggleRight,
        TextBigger,
        TextSmaller,
        TextReset,
        NewTab,
        CloseTab,
        ReopenTab,
        NextTab,
        PrevTab,
        Tab1,
        Tab2,
        Tab3,
        Tab4,
        Tab5,
        Tab6,
        Tab7,
        Tab8,
        LastTab,
        OpenSettings,
        OpenUsage,
        WorkerUp,
        WorkerDown,
        WorkerTab,
        RenameSession,
        ToggleFavourite,
    );
    on(d, cx, |this, a: &Enter, window, cx| {
        // Its repeats go nowhere once it has closed (a held Enter on a
        // session would send the composer's draft): as a menu's pick.
        this.menu_picked = true;
        // Ctrl/Cmd+Enter: a file in a tab of its own (§5).
        this.palette_pick_as(a.secondary, window, cx);
    })
}

/// An app action's row: what it does, its title, key, meta and why it
/// cannot act now.
type AppRow = (AppAct, &'static str, Option<SharedString>, SharedString, Option<&'static str>);

/// PageUp / PageDown's step.
const PAGE: isize = 8;

/// A theme's three colours, as Settings' grid shows them: its canvas,
/// its "you" (`prompt_fg`) and the agent's label.
pub(crate) fn chips(raw: &crate::palettes::Raw) -> [u32; 3] {
    [raw.message_bg, raw.prompt_fg, raw.claude_label]
}

/// Change theme…'s rows: Follow the Synaps config (the theme it shows,
/// `config`), then the 20, each with its three colours, what choosing it
/// paints (`named`, as [`crate::app::AppView::read_theme_choices`] last
/// read them); `on`, the current choice, says so.
fn theme_rows(
    config: &str,
    raw: &crate::palettes::Raw,
    on: Choose,
    kept: Option<(&str, &crate::palettes::Raw)>,
    named: &[crate::palettes::Raw; crate::palettes::THEMES.len()],
) -> Vec<Entry> {
    let mut e = Entry::new(Group::Themes, Act::Choose(Choose::Follow), "Follow the Synaps config");
    e.meta = format!("now {config}").into();
    e.lead = Lead::Chips(chips(raw));
    let mut rows = vec![e];
    for (i, ((name, _), raw)) in crate::palettes::THEMES.iter().zip(named).enumerate() {
        let mut e = Entry::new(Group::Themes, Act::Choose(Choose::Theme(name)), *name);
        e.mono = true;
        e.lead = Lead::Chips(chips(raw));
        e.rank = 1 + i as u32;
        rows.push(e);
    }
    // The theme bound now, none of the 20: its own row after them, as an
    // exact accent's after the presets.
    if let Some((name, raw)) = kept {
        let mut e = Entry::new(Group::Themes, Act::Choose(Choose::Kept), SharedString::from(name.to_string()));
        (e.mono, e.lead, e.rank) = (true, Lead::Chips(chips(raw)), 1 + crate::palettes::THEMES.len() as u32);
        rows.push(e);
    }
    current(rows, on)
}

/// Change accent…'s rows: the theme's own (`own`), the 6 presets, the
/// accent set now if it is none of them, and Exact colour….
fn accent_rows(own: u32, now: Option<u32>) -> Vec<Entry> {
    let hex = |c: u32| SharedString::from(crate::theme::to_hex(c));
    let mut e = Entry::new(Group::Accents, Act::Choose(Choose::Accent(None)), "The theme's own");
    (e.meta, e.lead) = (hex(own), Lead::Swatch(own));
    let mut rows = vec![e];
    for &(name, c) in crate::theme::PRESETS {
        let mut e = Entry::new(Group::Accents, Act::Choose(Choose::Accent(Some(c))), name);
        (e.meta, e.lead) = (hex(c), Lead::Swatch(c));
        rows.push(e);
    }
    if let Some(c) = now.filter(|c| !crate::theme::PRESETS.iter().any(|p| p.1 == *c)) {
        let mut e = Entry::new(Group::Accents, Act::Choose(Choose::Accent(Some(c))), hex(c));
        (e.mono, e.lead) = (true, Lead::Swatch(c));
        rows.push(e);
    }
    let mut e = Entry::new(Group::Accents, Act::Choose(Choose::Exact), "Exact colour…");
    e.meta = "a hex code, in Settings › Accent".into();
    rows.push(e);
    for (i, e) in rows.iter_mut().enumerate() {
        e.rank = i as u32;
    }
    current(rows, Choose::Accent(now))
}

/// `rows`, the one that chooses `on` saying it is the current choice.
fn current(mut rows: Vec<Entry>, on: Choose) -> Vec<Entry> {
    if let Some(e) = rows.iter_mut().find(|e| e.act == Act::Choose(on)) {
        e.meta = if e.meta.is_empty() { "current".into() } else { format!("{} · current", e.meta).into() };
    }
    rows
}

impl AppView {
    /// Ctrl+P (`GoTo`) or Ctrl+K (`Commands`): the palette opens in that
    /// mode, at once, its query empty and focused; open, it switches to it
    /// (out of Change theme…'s list, which puts back what it previewed). A
    /// menu closes first.
    pub(crate) fn open_palette(&mut self, mode: Mode, window: &mut Window, cx: &mut Context<Self>) {
        if self.palette.as_ref().is_some_and(|p| p.sub.is_some()) {
            self.leave_choice(window, cx);
        }
        if let Some(p) = self.palette.as_mut() {
            if p.mode != mode {
                p.set_mode(mode);
                self.palette_placeholder(window, cx);
                self.palette_scroll.set_offset(Point::default());
            }
            cx.notify();
            return;
        }
        self.close_menu();
        self.gear_menu = false;
        self.palette_back = window.focused(cx).filter(|f| *f != self.palette_input.focus_handle(cx));
        // The block walked now: the walk ends as the keys go to the
        // palette, its commands act on it as painted.
        self.palette_walked = self.walked().map(|(at, painted)| (self.panes.cur.id, at, painted));
        let (goto, commands) = self.palette_entries(cx);
        self.palette_gen = self.palette_sig(cx);
        self.palette = Some(Palette::new(mode, goto, commands));
        self.palette_sel.set(None);
        self.palette_scroll.set_offset(Point::default());
        self.palette_input.update(cx, |s, cx| {
            s.set_value("", window, cx);
            s.focus(window, cx);
        });
        self.palette_placeholder(window, cx);
        log::debug!(target: "synaps_desktop::palette", "open {mode:?}");
        cx.notify();
    }

    fn palette_placeholder(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let text = match (self.palette.as_ref().map(|p| p.mode), self.preview.as_ref().map(|p| p.what)) {
            (_, Some(Previewing::Theme)) => PLACEHOLDER_THEME,
            (_, Some(Previewing::Accent)) => PLACEHOLDER_ACCENT,
            (Some(Mode::Commands), None) => PLACEHOLDER_COMMANDS,
            _ => PLACEHOLDER,
        };
        self.palette_input.update(cx, |s, cx| s.set_placeholder(text, window, cx));
    }

    /// Esc, a click outside, or a pick: it closes, and the focus goes back
    /// where it was (the composer, usually). Change theme…'s or Change
    /// accent…'s list closed so (not by a pick in it, which took the
    /// binding first) cancels: what it opened on is put back.
    pub(crate) fn close_palette(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(pv) = self.preview.take() {
            self.put_back(pv, cx);
        }
        if self.palette.take().is_none() {
            return;
        }
        self.palette_walked = None;
        match self.palette_back.take() {
            Some(h) => window.focus(&h, cx),
            None => window.focus(&self.focus, cx),
        }
        cx.notify();
    }

    fn palette_flip(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(p) = self.palette.as_mut() {
            p.flip();
        }
        self.palette_placeholder(window, cx);
        self.palette_scroll.set_offset(Point::default());
        cx.notify();
    }

    fn palette_step(&mut self, by: isize, wrap: bool, cx: &mut Context<Self>) {
        let Some(p) = self.palette.as_mut() else { return };
        p.step(by, wrap);
        self.preview_selected(cx);
        self.palette_scroll_sel();
        cx.notify();
    }

    /// The selected row brought into view.
    fn palette_scroll_sel(&self) {
        let Some(p) = self.palette.as_ref() else { return };
        // The quad is the list's first child: a line's is one on.
        let lines = p.lines();
        if let Some(k) = lines.iter().position(|l| *l == Line::Row(p.sel)) {
            // A group's first row (any group's) brings its head into view
            // with it.
            let head = k > 0 && matches!(lines[k - 1], Line::Head(_));
            self.palette_scroll.scroll_to_item(if head { k } else { k + 1 });
        }
    }

    /// What the rows are built from: rebuilt (selection kept) when it changes.
    fn palette_sig(&self, cx: &App) -> u64 {
        use std::hash::{Hash, Hasher};
        let mut h = std::collections::hash_map::DefaultHasher::new();
        let (m, l) = (&self.model, &self.model.lives[self.panes.cur.live]);
        (m.rail_gen, l.input_gate().is_ok(), l.transcript.pending_prompts().len(), self.halt_shown(), l.transcript.busy()).hash(&mut h);
        (m.tabs.len(), m.tabs.active(), l.active.as_ref().map(|a| &a.session_id), m.presence.rev()).hash(&mut h);
        // FILES: the wire's generation, not its rows (never walked here).
        m.open_files.wire_gen.hash(&mut h);
        for r in &self.tray.rows {
            (r.id, r.live as u8, &r.step, r.watchable).hash(&mut h);
        }
        (crate::motion::Level::current(cx) as u8, &cx.global::<crate::theme::Scheme>().choice.theme).hash(&mut h);
        h.finish()
    }

    /// The open palette follows the lists (a session's state, a worker
    /// ending), each frame they changed. The tab under Change theme…'s
    /// list gone (closed, or another one shown), it cancels.
    pub(crate) fn refresh_palette(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.palette.is_none() {
            return;
        }
        if self.preview.as_ref().is_some_and(|pv| pv.tab != self.model.tabs.visible().map(|t| t.id)) {
            self.close_palette(window, cx);
            return;
        }
        let sig = self.palette_sig(cx);
        if sig == self.palette_gen {
            return;
        }
        self.palette_gen = sig;
        let (goto, commands) = self.palette_entries(cx);
        if let Some(p) = self.palette.as_mut() {
            p.set_entries(goto, commands);
        }
    }

    /// Both modes' rows.
    pub(crate) fn palette_entries(&self, cx: &App) -> (Vec<Entry>, Vec<Entry>) {
        let mac = cfg!(target_os = "macos");
        let m = &self.model;
        let now = crate::chrome::now_secs();
        // WAITING: the open agent cards, wait cards first (D3).
        let mut goto = self.waiting_entries(now);
        // SESSIONS: what the daemon holds, by state (needs you first), each
        // open tab's key as its trail.
        for (i, s) in m.sessions.iter().enumerate().filter(|(_, s)| s.lifecycle != "ending") {
            let st = m.state(s);
            let (title, machine) = match (s.name.as_deref().filter(|n| !n.is_empty()), s.title.as_deref().filter(|t| !t.is_empty())) {
                (Some(n), _) => (n.to_string(), true),
                (None, Some(t)) => (t.to_string(), false),
                (None, None) if s.messages == 0 => ("New session".into(), false),
                (None, None) => (s.id.clone(), true),
            };
            let since = s.state_since.as_deref().or(Some(s.created_at.as_str()).filter(|c| !c.is_empty()));
            let mut meta: Vec<String> = Vec::new();
            meta.extend(s.cwd.as_deref().filter(|c| !c.is_empty()).map(crate::named::home_short));
            meta.extend(since.map(|t| crate::named::relative(t, now)).filter(|a| !a.is_empty()));
            if s.cost_usd >= 0.005 {
                meta.push(format!("${:.2}", s.cost_usd));
            }
            // Ctrl+N is the Nth tab of all (Settings and Usage too).
            let tab = m.tabs.iter().position(|t| t.kind == crate::tabs::Kind::Session && t.session.as_deref() == Some(&s.id));
            let mut e = Entry::new(Group::Sessions, Act::Row(RowAction::Attach(s.id.clone())), title);
            e.mono = machine;
            e.meta = meta.join(" · ").into();
            e.lead = Lead::Session(st);
            e.clock = crate::rail::key_of(&s.id);
            e.rank = state_rank(st) * 10_000 + i as u32;
            // tab.show's label for its place (Ctrl+1–8).
            e.key = tab.and_then(|t| crate::commands::TAB_NTH.get(t)).and_then(crate::commands::Row::label_here);
            goto.push(e);
        }
        // WORKERS: the attached session's, as its chips.
        for (i, r) in self.tray.rows.iter().enumerate() {
            let mut e = Entry::new(Group::Workers, Act::Worker(r.id), r.name.clone());
            e.meta = if r.step.is_empty() { crate::glyph::worker(r.live).2.into() } else { r.step.clone() };
            e.lead = Lead::Worker(r.live);
            e.clock = crate::glyph::worker_key(&r.handle);
            e.rank = i as u32;
            e.off = (!r.watchable).then(|| r.tip.clone());
            goto.push(e);
        }
        // HISTORY: the saved sessions the rail lists, newest first.
        for (i, (_, v, _)) in crate::rail::history(m).into_iter().enumerate() {
            let name = v.name.as_deref().filter(|n| !n.is_empty());
            let title = name.or(v.title.as_deref().filter(|t| !t.is_empty())).unwrap_or(&v.id).to_string();
            let mut meta: Vec<String> = Vec::new();
            meta.extend(v.cwd.as_deref().filter(|c| !c.is_empty()).map(crate::named::home_short));
            meta.extend(
                v.updated_at.as_deref().or(v.created_at.as_deref()).map(|t| crate::named::relative(t, now)).filter(|a| !a.is_empty()),
            );
            let req = crate::named::ResumeRequest {
                label: name.unwrap_or(&title).to_string(),
                target: v.id.clone(),
                cwd: v.cwd.clone().filter(|c| !c.is_empty()),
                by_name: false,
            };
            let machine = name.is_some() || v.title.as_deref().is_none_or(str::is_empty);
            let mut e = Entry::new(Group::History, Act::Row(RowAction::Resume(req)), title);
            e.mono = machine;
            e.meta = meta.join(" · ").into();
            e.lead = Lead::Session(m.saved_state(v));
            e.clock = crate::rail::key_of(&v.id);
            e.rank = i as u32;
            goto.push(e);
        }
        let k = |linux: &'static str, macos: &'static str| -> Option<SharedString> { Some(if mac { macos } else { linux }.into()) };
        for (act, row) in [(AppAct::Settings, &crate::commands::SETTINGS), (AppAct::Usage, &crate::commands::USAGE)] {
            let mut e = Entry::new(Group::Views, Act::App(act), row.title);
            e.key = row.label_here();
            goto.push(e);
        }
        goto.extend(self.files_entries(now));
        // COMMANDS: the app's actions, then the engine's.
        let l = &m.lives[self.panes.cur.live];
        let attached = l.active.is_some();
        let on_session = m.tabs.current().is_some_and(|t| t.kind == crate::tabs::Kind::Session && t.session.is_some());
        let level = crate::motion::Level::current(cx);
        let theme = cx.global::<crate::theme::Scheme>().choice.theme.clone();
        let apps: [AppRow; 19] = [
            (AppAct::NewSession, "New session", k("Ctrl+T", "⌘T"), "in a new tab".into(), None),
            (AppAct::ToggleRail, cmd::TOGGLE_RAIL.title, cmd::TOGGLE_RAIL.label_here(), "".into(), None),
            (AppAct::ToggleRight, cmd::TOGGLE_RIGHT.title, cmd::TOGGLE_RIGHT.label_here(), "".into(), None),
            (AppAct::Settings, cmd::SETTINGS.title, cmd::SETTINGS.label_here(), "".into(), None),
            (AppAct::Usage, cmd::USAGE.title, cmd::USAGE.label_here(), "".into(), None),
            (AppAct::ThemeNext, "Next theme", None, format!("now {theme}").into(), None),
            (AppAct::ThemePrev, "Previous theme", None, format!("now {theme}").into(), None),
            (AppAct::ChangeTheme, "Change theme…", None, "previews as you move".into(), self.theme_pin()),
            (AppAct::ChangeAccent, "Change accent…", None, "previews as you move".into(), self.accent_pin()),
            (AppAct::Motion, "Motion level", None, format!("now {}, next {}", level.key(), next_level(level).key()).into(), None),
            (AppAct::FoldAll, "Fold all runs", None, "".into(), (!attached).then_some("no session on screen")),
            (AppAct::UnfoldAll, "Unfold all runs", None, "".into(), (!attached).then_some("no session on screen")),
            (
                AppAct::JumpWaiting,
                "Jump to what is waiting",
                k("Ctrl+J", "⌃J"),
                "the authorize card".into(),
                (l.transcript.pending_prompts().is_empty() && self.waiting_pane().is_none() && self.jump_elsewhere().is_none())
                    .then_some("nothing is waiting on you"),
            ),
            (
                AppAct::JumpCard,
                "Jump to the oldest waiting card",
                k("Ctrl+Shift+J", "⌃⇧J"),
                "an agent card, in any open session".into(),
                m.presence.next().is_none().then_some("no agent card is waiting"),
            ),
            (
                AppAct::Favourite,
                "Favourite this session",
                k("Ctrl+D", "⌘D"),
                "".into(),
                (!on_session).then_some("no session tab on screen"),
            ),
            (
                AppAct::Halt,
                "HALT the running turn",
                k("Esc Esc", "Esc Esc"),
                "".into(),
                (!self.halt_shown()).then_some("no turn here to halt"),
            ),
            (
                AppAct::Detach,
                cmd::CLOSE_TAB.title,
                cmd::CLOSE_TAB.label_here(),
                "the session keeps running".into(),
                (!on_session).then_some("no session tab on screen"),
            ),
            (AppAct::ChangeModel, "Change model…", None, "this session only".into(), (!attached).then_some("no session on screen")),
            (AppAct::ChangeThinking, "Change thinking…", None, "this session only".into(), (!attached).then_some("no session on screen")),
        ];
        let mut apps = Vec::from(apps);
        apps.extend(self.control_entries(mac));
        apps.extend(self.block_entries());
        apps.extend(self.pane_entries(mac));
        let mut commands = Vec::new();
        for (i, (act, title, key, meta, off)) in apps.into_iter().enumerate() {
            let mut e = Entry::new(Group::Commands, Act::App(act), title);
            e.key = key;
            e.meta = meta;
            e.rank = i as u32;
            e.off = off.map(SharedString::from);
            commands.push(e);
        }
        let (gate, busy) = (l.input_gate().err(), l.transcript.busy());
        for (i, (name, _, about)) in ENGINE.iter().enumerate() {
            let mut e = Entry::new(Group::Commands, Act::Engine(name), format!("/{name}"));
            // While a turn runs, why not instead of what (as the composer:
            // not run).
            e.meta = if busy && gate.is_none() { "not while a turn runs".into() } else { (*about).into() };
            // Marked only where it says something: observing.
            e.key = gate.is_some().then(|| "owner".into());
            e.rank = 100 + i as u32;
            e.off = match gate {
                Some(why) => Some(not_here(name, why).into()),
                None => busy.then(|| mid_turn(name).into()),
            };
            commands.push(e);
        }
        (goto, commands)
    }

    /// Enter on (or a click at) the selected row (tests: the keys and the
    /// rows pick through [`AppView::palette_pick_as`]).
    #[cfg(test)]
    pub(crate) fn palette_pick(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.palette_pick_as(false, window, cx);
    }

    /// [`AppView::palette_pick`]; a file's row (`own`: Ctrl/Cmd+Enter, a
    /// Ctrl/Cmd or middle click) in a tab of its own (§5).
    pub(crate) fn palette_pick_as(&mut self, own: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(p) = self.palette.as_ref() else { return };
        let Some(e) = p.selected().cloned() else { return };
        // Agent control…: Off and Any, in place, under what Any allows.
        if let (Act::App(AppAct::AgentControl), None) = (&e.act, &e.off) {
            self.control_door(window, cx);
            return;
        }
        // Change theme… and Change accent…: their lists, in place.
        if let (Act::App(a @ (AppAct::ChangeTheme | AppAct::ChangeAccent)), None) = (&e.act, &e.off) {
            let what = if *a == AppAct::ChangeTheme { Previewing::Theme } else { Previewing::Accent };
            self.palette_choose(what, window, cx);
            return;
        }
        // A pick in one commits (not Exact colour…, which puts it back):
        // the binding is no longer to be put back as it closes. The row
        // that is the binding writes nothing (Shady #151 R1 11a-03): a
        // theme's (Follow, one of the 20, the kept one) keeps what it and
        // its preview show, whatever was on screen as it opened (R3-03), and
        // reads nothing: Follow's config is not read again, as a cancel
        // does (R4-02). An accent's is put back as it closes, the same.
        let current = self.preview.as_ref().map(|pv| Act::Choose(pv.on));
        let same = current.as_ref() == Some(&e.act);
        let shown = match &e.act {
            Act::Choose(c @ (Choose::Follow | Choose::Theme(_) | Choose::Kept)) if same => self.choice_shown(*c),
            _ => None,
        };
        if let Act::Choose(c) = e.act
            && c != Choose::Exact
            && (!same || shown.is_some())
        {
            self.preview = None;
        }
        // An engine command that needs its argument: the field asks for it.
        if let Act::Engine(name) = e.act
            && e.off.is_none()
            && ENGINE.iter().any(|x| x.0 == name && x.1)
            && !p.arg.as_ref().is_some_and(|a| a.0 == name)
        {
            let text = format!("/{name} ");
            self.palette_input.update(cx, |s, cx| s.set_value(text.clone(), window, cx));
            if let Some(p) = self.palette.as_mut() {
                p.set_query(&text);
            }
            cx.notify();
            return;
        }
        // Its argument, as the command takes it: else the palette stays, the
        // note says what it takes.
        let arg = match e.act {
            Act::Engine(name) if e.off.is_none() => {
                let arg = p.arg.clone().filter(|a| a.0 == name).map(|a| a.1).unwrap_or_default();
                match valid(name, &arg) {
                    Some((_, arg)) => arg,
                    None => {
                        self.panes.cur.watch_note = Some(usage(name).into());
                        cx.notify();
                        return;
                    }
                }
            }
            _ => String::new(),
        };
        let walked = self.palette_walked.take();
        self.close_palette(window, cx);
        if let Some(why) = e.off {
            self.panes.cur.watch_note = Some(why);
            cx.notify();
            return;
        }
        log::debug!(target: "synaps_desktop::palette", "pick {:?}", e.act);
        match e.act {
            Act::Row(action) => {
                for fx in self.model.open_row(&action) {
                    self.effect(fx);
                }
            }
            Act::Worker(id) => {
                if let Some(r) = self.tray.rows.iter().find(|r| r.id == id) {
                    let who = crate::wtabs::Who::new(r.id, r.name.clone(), r.call.clone());
                    self.watch_worker(&who, cx);
                }
            }
            Act::App(AppAct::BlockWish(wish)) => {
                if let Some((pane, at, painted)) = walked {
                    self.in_pane(pane, |this| this.wish_at(at, painted, wish, window, cx));
                }
            }
            Act::App(a) => self.app_act(a, window, cx),
            Act::Card(key) => {
                self.go_to_card(key, window, cx);
            }
            Act::Engine(name) => {
                self.run_command(name, arg);
            }
            Act::Choose(_) if same => {
                if let Some((name, raw)) = shown {
                    crate::app::paint_theme(name, raw, cx);
                    self.views_changed(cx);
                }
            }
            Act::Choose(c) => self.choose(c, window, cx),
            Act::Control(any) => self.control_pick(any, window, cx),
            Act::File { session, key } => {
                if !self.open_key(&session, &key, own, None, cx) {
                    self.panes.cur.watch_note = Some(crate::wirefiles::EVICTED.into());
                }
            }
        }
        cx.notify();
    }

    /// FILES' rows (§5): every path key of the sessions folded here,
    /// newest sighting first, made only when the wire changed
    /// ([`crate::openfiles::OpenFiles::goto_files`]).
    fn files_entries(&self, now: i64) -> Vec<Entry> {
        let rows = self.model.open_files.goto_files();
        let mut out = Vec::with_capacity(rows.len());
        for (i, s) in rows.iter().enumerate() {
            let path = s.key.as_str().strip_prefix('?').unwrap_or(s.key.as_str());
            let (folder, name) = match path.rfind(['/', '\\']) {
                Some(k) if k + 1 < path.len() => path.split_at(k + 1),
                _ => ("", path),
            };
            let act = Act::File { session: s.lineage.session.clone(), key: s.key.clone() };
            let mut e = Entry::new(Group::Files, act, crate::fileview::shown(name));
            let mut meta: Vec<String> = Vec::new();
            meta.extend((!folder.is_empty()).then(|| crate::fileview::shown(&crate::named::home_short(folder))));
            meta.extend(s.at.as_deref().map(|t| crate::named::relative(t, now)).filter(|a| !a.is_empty()));
            e.meta = meta.join(" · ").into();
            e.mono = true;
            e.lead = Lead::File(s.carried);
            e.rank = i as u32;
            out.push(e);
        }
        out
    }

    /// Change theme…'s (or Change accent…'s) list in place of the commands:
    /// nothing typed, the current choice selected, the binding kept to put
    /// back (PLAN §1.10). A preview starts as the selection moves.
    fn palette_choose(&mut self, what: Previewing, window: &mut Window, cx: &mut Context<Self>) {
        let c = &cx.global::<crate::theme::Scheme>().choice;
        let mut pv = Preview {
            what,
            theme: c.theme.clone(),
            raw: c.raw,
            follows: self.theme_follows_config,
            accent: c.accent,
            tab: self.model.tabs.visible().map(|t| t.id),
            on: Choose::Follow,
            shown: false,
        };
        let (rows, on) = match what {
            Previewing::Theme => {
                // Each row's colours, what choosing it paints: read now, off
                // the UI thread; what was read last until it lands, in place
                // ([`AppView::theme_choices_shown`], Shady #151 R3-02).
                self.read_theme_choices(cx);
                let (name, raw) = self.follow_read();
                // The binding, never collapsed into Follow: a picked theme
                // none of the 20 is its own row (Shady #151 R1 11a-03).
                let on = match pv.follows {
                    true => Choose::Follow,
                    false => crate::palettes::THEMES.iter().find(|t| t.0 == pv.theme).map_or(Choose::Kept, |t| Choose::Theme(t.0)),
                };
                let kept = (on == Choose::Kept).then_some((pv.theme.as_str(), &pv.raw));
                (theme_rows(&name, &raw, on, kept, &self.named_raw), on)
            }
            Previewing::Accent => (accent_rows(pv.raw.prompt_fg, pv.accent), Choose::Accent(pv.accent)),
        };
        pv.on = on;
        self.preview = Some(pv);
        if let Some(p) = self.palette.as_mut() {
            p.open_sub(rows, &Act::Choose(on));
        }
        self.palette_input.update(cx, |s, cx| s.set_value("", window, cx));
        self.palette_placeholder(window, cx);
        self.palette_scroll.set_offset(Point::default());
        self.palette_scroll_sel();
        cx.notify();
    }

    /// Out of Change theme…'s list, the palette still open: what it
    /// previewed put back, the commands again.
    fn leave_choice(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(pv) = self.preview.take() {
            self.put_back(pv, cx);
        }
        if let Some(p) = self.palette.as_mut() {
            p.close_sub();
        }
        self.palette_input.update(cx, |s, cx| s.set_value("", window, cx));
        self.palette_placeholder(window, cx);
    }

    /// What choosing a row of Change theme…'s paints, as its colours say:
    /// what the pickers' reading read last (a theme's, Follow's), or the
    /// binding kept. No file is read for it (Shady #151 R3-02, R3-03).
    fn choice_shown(&self, c: Choose) -> Option<(String, crate::palettes::Raw)> {
        match c {
            Choose::Follow => Some(self.follow_read()),
            Choose::Theme(name) => crate::palettes::THEMES.iter().position(|t| t.0 == name).map(|i| (name.to_string(), self.named_raw[i])),
            Choose::Kept => self.preview.as_ref().map(|pv| (pv.theme.clone(), pv.raw)),
            Choose::Accent(_) | Choose::Exact => None,
        }
    }

    /// The selected row of Change theme…'s (or Change accent…'s) list,
    /// shown across the window: painted, not chosen or saved. A theme's
    /// row paints what its colours say ([`Self::choice_shown`]).
    pub(crate) fn preview_selected(&mut self, cx: &mut Context<Self>) {
        let Some(pv) = self.preview.as_ref() else { return };
        let accent = pv.accent;
        let Some(Act::Choose(c)) = self.palette.as_ref().and_then(|p| p.selected()).map(|e| e.act.clone()) else { return };
        match c {
            Choose::Kept | Choose::Follow | Choose::Theme(_) => {
                if let Some((name, raw)) = self.choice_shown(c) {
                    crate::app::paint_theme(name, raw, cx);
                }
                if let Some(pv) = self.preview.as_mut() {
                    pv.shown = true;
                }
            }
            Choose::Accent(a) => crate::theme::update(cx, |c| c.accent = a),
            Choose::Exact => crate::theme::update(cx, |c| c.accent = accent),
        }
    }

    /// The pickers' reading landed: Change theme…'s rows, open, show what
    /// it read, matched again against what is typed (Shady #151 R4-03:
    /// Follow's words are its theme's), the selection on its row while it
    /// still matches, else on the first match, as typing leaves it
    /// ([`Palette::set_sub`]); a preview running paints the row selected as
    /// read now, so what Enter keeps is still what it shows (R3-02).
    pub(crate) fn theme_choices_shown(&mut self, cx: &mut Context<Self>) {
        let Some(pv) = self.preview.as_ref().filter(|pv| pv.what == Previewing::Theme) else { return };
        let kept = (pv.on == Choose::Kept).then_some((pv.theme.as_str(), &pv.raw));
        let (name, raw) = self.follow_read();
        let rows = theme_rows(&name, &raw, pv.on, kept, &self.named_raw);
        let shown = pv.shown;
        if let Some(p) = self.palette.as_mut().filter(|p| p.sub.is_some()) {
            p.set_sub(rows);
        }
        if shown {
            self.preview_selected(cx);
        }
        self.palette_scroll_sel();
        cx.notify();
    }

    /// A preview cancelled: the binding it opened on, painted again, never
    /// saved. A theme that followed the Synaps config follows it again:
    /// Follow's entry as last read, painted now, and a reading asked for
    /// (off the UI thread, Shady #151 R4-01), which lands on the window
    /// while it still follows ([`AppView::theme_choices_read`]).
    fn put_back(&mut self, pv: Preview, cx: &mut Context<Self>) {
        match pv.what {
            Previewing::Theme if pv.follows => {
                let (name, raw) = self.follow_read();
                crate::app::paint_theme(name, raw, cx);
                self.read_theme_choices(cx);
            }
            Previewing::Theme => crate::app::paint_theme(pv.theme, pv.raw, cx),
            Previewing::Accent => crate::theme::update(cx, |c| c.accent = pv.accent),
        }
        self.views_changed(cx);
    }

    /// A row of Change theme…'s or Change accent…'s list picked: committed
    /// through Settings' writer (saved once, its time stamped), or Exact
    /// colour…: Settings › Accent, its hex field focused. A theme's row
    /// paints what its colours say, what its preview painted
    /// ([`Self::choice_shown`]: no file read, Shady #151 R3-02, R3-03).
    fn choose(&mut self, c: Choose, window: &mut Window, cx: &mut Context<Self>) {
        match c {
            Choose::Follow | Choose::Theme(_) => {
                if let Some((name, raw)) = self.choice_shown(c) {
                    let saved = match c {
                        Choose::Theme(t) => Some(t),
                        _ => None,
                    };
                    self.show_theme(name, raw, saved, cx);
                }
            }
            // The binding as it is: nothing to write.
            Choose::Kept => {}
            Choose::Accent(a) => self.set_accent(a, cx),
            Choose::Exact => self.settings_accent_field(window, cx),
        }
    }

    /// Slash command `name` with `arg`, on the composer's path and the
    /// palette's: the engine runs it (`EngineCommand`, owner-only); where
    /// this window may not drive the session, the note says so politely
    /// and nothing is sent; while a turn runs, as the TUI, it is not run
    /// (both doors: one rule). Its answer comes back as the composer's note.
    pub(crate) fn run_command(&mut self, name: &'static str, arg: String) -> bool {
        if let Err(why) = self.model.lives[self.panes.cur.live].input_gate() {
            self.panes.cur.watch_note = Some(not_here(name, why).into());
            self.model.view_dirty = true;
            return false;
        }
        if self.model.lives[self.panes.cur.live].transcript.busy() {
            self.panes.cur.watch_note = Some(mid_turn(name).into());
            self.model.view_dirty = true;
            return false;
        }
        let Some(c) = &self.client else {
            self.panes.cur.watch_note = Some(format!("offline: /{name} not run").into());
            return false;
        };
        // `input_gate` passed: attached, and the one asked for last.
        let Some(seq) = self.model.lives[self.panes.cur.live].attachment() else { return false };
        if c.on(seq).engine_command(name, arg).is_err() {
            self.model.lives[self.panes.cur.live].last_error = Some("the connection thread has stopped".into());
            return false;
        }
        log::debug!(target: "synaps_desktop::send", "/{name}");
        self.panes.cur.watch_note = Some(format!("/{name}: sent, waiting for the daemon").into());
        self.panes.cur.quiet_note = self.panes.cur.watch_note.clone();
        self.model.view_dirty = true;
        true
    }

    pub(crate) fn app_act(&mut self, a: AppAct, window: &mut Window, cx: &mut Context<Self>) {
        match a {
            AppAct::NewSession => self.tab_act(crate::app::TabKey::New, cx),
            AppAct::ToggleRail => self.toggle_panel(true, cx),
            AppAct::ToggleRight => self.toggle_panel(false, cx),
            AppAct::Settings => self.open_view(crate::tabs::Kind::Settings, cx),
            AppAct::Usage => self.open_view(crate::tabs::Kind::Usage, cx),
            AppAct::ThemeNext | AppAct::ThemePrev => {
                let themes = crate::palettes::THEMES;
                let now = cx.global::<crate::theme::Scheme>().choice.theme.clone();
                let at = themes.iter().position(|t| t.0 == now).unwrap_or(0);
                let n = themes.len();
                let to = if a == AppAct::ThemeNext { (at + 1) % n } else { (at + n - 1) % n };
                self.set_theme(themes[to].0, cx);
            }
            // In place, from the palette ([`AppView::palette_choose`]).
            AppAct::ChangeTheme | AppAct::ChangeAccent => {}
            AppAct::Motion => {
                let next = next_level(crate::motion::Level::current(cx));
                self.settings_pick(crate::settings_view::Pick::Motion, next.key(), cx);
            }
            AppAct::FoldAll => self.fold_all_runs(false, cx),
            AppAct::UnfoldAll => self.fold_all_runs(true, cx),
            AppAct::JumpWaiting => self.jump_to_card(window, cx),
            AppAct::JumpCard => {
                self.jump_waiting(window, cx);
            }
            // A pick, not the raw chord: no typing guard (the composer
            // has the focus back by now when the palette was opened there).
            AppAct::Favourite => {
                if let Some(id) = self.model.tabs.current().filter(|t| t.kind == crate::tabs::Kind::Session).and_then(|t| t.session.clone())
                {
                    self.toggle_fav_session(&id);
                }
            }
            AppAct::Halt => self.halt(),
            AppAct::Detach => self.tab_act(crate::app::TabKey::Close, cx),
            AppAct::ChangeModel => self.open_choice(crate::choice::Kind::Model, None, window, cx),
            AppAct::ChangeThinking => self.open_choice(crate::choice::Kind::Thinking, None, window, cx),
            AppAct::SplitRight => self.split_pane(None, window, cx),
            AppAct::SplitDown => self.split_pane(Some(crate::split::Side::Down), window, cx),
            AppAct::FocusPane(n) => self.focus_nth(n, cx),
            AppAct::FocusNextPane => self.focus_step(false, cx),
            AppAct::FocusPrevPane => self.focus_step(true, cx),
            AppAct::MoveTabNext => self.move_tab_pane(false, window, cx),
            AppAct::MoveTabPrev => self.move_tab_pane(true, window, cx),
            AppAct::Equalise => {
                let mut to = self.panes.tree.clone();
                let (w, h) = self.centre.get();
                to.equalise_all(crate::split::Rect { x: 0., y: 0., w, h });
                self.fly_layout(to, cx);
            }
            AppAct::ClosePane => self.close_pane_tabs(),
            AppAct::JoinPanes => self.join_panes(cx),
            // The palette's pick acts on its walked block ([`AppView::palette_pick`]).
            AppAct::BlockWish(_) => {}
            // In place, from the palette ([`AppView::control_door`]).
            AppAct::AgentControl => {}
            AppAct::AgentStop => self.control_stop(cx),
        }
    }

    /// App control's rows (§4.2, §4.5): Agent control… (Off and Any, in
    /// place) and STOP, while this window has Any.
    fn control_entries(&self, mac: bool) -> Vec<AppEntry> {
        let host = self.control_host();
        let on = self.control_on();
        let meta: SharedString = if on {
            format!("any caller on {host} · this window").into()
        } else {
            format!("off · let any caller on {host} drive this window").into()
        };
        let k = Some(SharedString::from(crate::control_ui::stop_label(mac)));
        vec![
            (AppAct::AgentControl, "Agent control…", None, meta, if on { None } else { self.control_off_why() }),
            (AppAct::AgentStop, "STOP agent control", k, "this window, now".into(), (!on).then_some("agent control is off")),
        ]
    }

    /// The walk's keys on the block walked when the palette opened (D7):
    /// `x`, `u`, `p`, as its keys act (on a tombstone, `x` and `u` only).
    fn block_entries(&self) -> Vec<AppEntry> {
        use crate::walk::Wish;
        let walked = self.palette_walked.filter(|(pane, ..)| self.panes.iter().any(|p| p.id == *pane));
        // What the walked block takes, as its keys and hover offer it (the
        // pane acted on is the one walked while the palette is open).
        let found = walked.filter(|(pane, ..)| *pane == self.panes.cur.id).and_then(|(_, at, painted)| self.target_at(at, painted));
        let off = |wish: Wish| -> Option<&'static str> {
            match (walked, &found) {
                (None, _) => Some("walk to a block first · Ctrl+G"),
                (Some((.., painted)), _) if painted.tomb.is_some() && wish == Wish::Pin => Some("a tombstone: x or u"),
                (_, Some((_, f)))
                    if !self.block_desires().offers(wish, &f.s.block, matches!(f.place, cards_spec::board::Place::Rail(_))) =>
                {
                    Some("not on this block")
                }
                _ => None,
            }
        };
        let k = |key: &'static str| -> Option<SharedString> { Some(key.into()) };
        vec![
            (
                AppAct::BlockWish(Wish::Dismiss),
                "Dismiss the walked block",
                k("x"),
                "tells the agent with your next message".into(),
                off(Wish::Dismiss),
            ),
            (
                AppAct::BlockWish(Wish::Show),
                "Show the walked block again",
                k("u"),
                "tells the agent with your next message".into(),
                off(Wish::Show),
            ),
            (
                AppAct::BlockWish(Wish::Pin),
                "Pin the walked block",
                k("p"),
                "into the rail or the transcript, or back".into(),
                off(Wish::Pin),
            ),
        ]
    }

    /// Why Equalise would do nothing with more than one pane (Shady #44
    /// n16): folded, the panes are not side by side; or they are even.
    fn equalise_refusal(&self) -> Option<&'static str> {
        if self.panes.folded {
            return Some("no room at this window size");
        }
        let (w, h) = self.centre.get();
        let area = crate::split::Rect { x: 0., y: 0., w, h };
        let mut to = self.panes.tree.clone();
        to.equalise_all(area);
        let even = to
            .rects(area)
            .iter()
            .zip(self.panes.tree.rects(area))
            .all(|((_, a), (_, b))| (a.w - b.w).abs() < 0.5 && (a.h - b.h).abs() < 0.5);
        even.then_some("already even")
    }

    /// The palette's pane actions (split.md §2, A19), with split panes on:
    /// each with its key and, when it can't run, why.
    fn pane_entries(&self, mac: bool) -> Vec<AppEntry> {
        if !self.split_on() {
            return Vec::new();
        }
        let k = |linux: &'static str, macos: &'static str| -> Option<SharedString> { Some(if mac { macos } else { linux }.into()) };
        let one = (!self.panes.split()).then_some("one pane");
        let n = self.panes.len();
        let order = self.reading_order();
        let at = order.iter().position(|id| *id == self.panes.focused).unwrap_or(0);
        // Any tab moves (a worker's, Settings, Usage), but one still being
        // created.
        let movable = self.model.tabs.visible().is_some_and(|t| !t.pending());
        let mv = |back: bool| -> Option<&'static str> {
            if !movable {
                Some("no tab to move")
            } else if back && at == 0 {
                Some("the first pane")
            } else if !back && at + 1 >= n && (self.model.tabs.len() < 2 || self.split_refusal(None).is_some()) {
                Some(self.split_refusal(None).unwrap_or("one tab in the last pane"))
            } else {
                None
            }
        };
        let mut v = vec![
            (AppAct::SplitRight, cmd::SPLIT_RIGHT.title, cmd::SPLIT_RIGHT.label_here(), "".into(), self.split_refusal(None)),
            (
                AppAct::SplitDown,
                cmd::SPLIT_DOWN.title,
                cmd::SPLIT_DOWN.label_here(),
                "".into(),
                self.split_refusal(Some(crate::split::Side::Down)),
            ),
        ];
        for i in 0..crate::pane::PANES_MAX {
            const TITLES: [&str; crate::pane::PANES_MAX] = [
                "Focus pane 1",
                "Focus pane 2",
                "Focus pane 3",
                "Focus pane 4",
                "Focus pane 5",
                "Focus pane 6",
                "Focus pane 7",
                "Focus pane 8",
                "Focus pane 9",
            ];
            const KEYS: [(&str, &str); crate::pane::PANES_MAX] = [
                ("Alt+1", "⌃1"),
                ("Alt+2", "⌃2"),
                ("Alt+3", "⌃3"),
                ("Alt+4", "⌃4"),
                ("Alt+5", "⌃5"),
                ("Alt+6", "⌃6"),
                ("Alt+7", "⌃7"),
                ("Alt+8", "⌃8"),
                ("Alt+9", "⌃9"),
            ];
            let off = one.or((i >= n).then_some("no such pane")).or((order.get(i) == Some(&self.panes.focused)).then_some("focused"));
            v.push((AppAct::FocusPane(i), TITLES[i], k(KEYS[i].0, KEYS[i].1), "".into(), off));
        }
        v.extend([
            (AppAct::FocusNextPane, "Focus next pane", k("F6", "F6"), "".into(), one),
            (AppAct::FocusPrevPane, "Focus previous pane", k("Shift+F6", "⇧F6"), "".into(), one),
            (AppAct::MoveTabNext, "Move tab to the next pane", k("Ctrl+Alt+→", "⌘⌥→"), "".into(), mv(false)),
            (AppAct::MoveTabPrev, "Move tab to the previous pane", k("Ctrl+Alt+←", "⌘⌥←"), "".into(), mv(true)),
            (AppAct::Equalise, "Equalise pane sizes", None, "".into(), one.or_else(|| self.equalise_refusal())),
            (
                AppAct::ClosePane,
                cmd::CLOSE_PANE.title,
                cmd::CLOSE_PANE.label_here(),
                "closes its tabs; Ctrl+Shift+T reopens them".into(),
                one,
            ),
            (AppAct::JoinPanes, "Join all panes", None, "every tab into this pane".into(), one),
        ]);
        v
    }
}

/// Motion's levels in turn: Full, Reduced, Off.
fn next_level(l: crate::motion::Level) -> crate::motion::Level {
    use crate::motion::Level;
    match l {
        Level::Full => Level::Reduced,
        Level::Reduced => Level::Off,
        Level::Off => Level::Full,
    }
}

/// GO TO's session order: needs you, running, asked, workers, unread,
/// opening, then at rest.
fn state_rank(st: State) -> u32 {
    match st {
        State::NeedsYou => 0,
        State::Running => 1,
        State::Asked => 2,
        State::Workers => 3,
        State::Unread => 4,
        State::Opening => 5,
        State::Idle => 6,
        State::Locked => 7,
        State::Parked => 8,
        State::Saved => 9,
    }
}

/// The palette's spring keys (fluid.md §2.1's chrome space).
const PAL_SEL: u64 = 0x7AE8 << 48;
const PAL_H: u64 = 0x7AE9 << 48;
/// The list's tallest (then it scrolls).
const LIST_MAX: f32 = 416.;
/// A machine name's title: mono a step under the sans title's 14 (the
/// query's size).
const MONO_TITLE: f32 = 13.;
/// The box's widest.
pub(crate) const WIDTH: f32 = 640.;
/// Its top under the tab strip's bottom, and its least room above the
/// composer's frame (a canvas sliver between two frames reads as a double
/// rule).
pub(crate) const UNDER_STRIP: f32 = 10.;
pub(crate) const ABOVE_COMPOSER: f32 = 16.;
/// Its top without a tab strip laid out yet (P16's figure).
const TOP: f32 = 72.;
/// The box's height but the list's: its head (12 + 28 + 8), the query
/// (32 + 8), the rule, the foot and the frame.
const CHROME_H: f32 = 48. + 40. + 1. + 8. + 2.;

impl AppView {
    /// The palette on the overlay box over the centre pane (`left`,
    /// `pane` wide), hung [`UNDER_STRIP`] under the tab strip as laid out
    /// (never over a tab's name), ending [`ABOVE_COMPOSER`] or more above
    /// `bottom` (the composer's frame): no scrim (the frame is the house's
    /// elevation), no enter (opened by key).
    pub(crate) fn render_palette(
        &self,
        left: f32,
        pane: f32,
        bottom: f32,
        p: &Colors,
        cx: &Context<Self>,
    ) -> Option<impl IntoElement + use<>> {
        let pal = self.palette.as_ref()?;
        let fx = &self.fx;
        let w = WIDTH.min(pane - 48.).max(280.);
        let x = left + ((pane - w) / 2.).max(0.);
        let lines = pal.lines();
        let (ys, content) = line_y(&lines);
        let strip = self.panes.cur.strip_at.get();
        let top = if strip.y > px(0.) { f32::from(strip.y) + crate::tabstrip::TAB_H + UNDER_STRIP } else { TOP };
        let bottom = if bottom > top { bottom } else { self.height };
        let max = LIST_MAX.min((bottom - ABOVE_COMPOSER - top - CHROME_H).max(ROW_H * 3.));
        #[cfg(test)]
        self.palette_box.set((top, top + CHROME_H + max, x, w));
        // A miss (or nothing yet) is a row: its "Nothing matches" shows.
        let target = if lines.is_empty() { ROW_H } else { content.min(max) };
        let snap = crate::motion::SNAP_RESPONSE;
        let (h, _) = fx.spring(PAL_H, None, target, snap);
        let h = fx.snap(h);
        // The selected row's line, and the quad on its way there.
        let sel_line = lines.iter().position(|l| *l == Line::Row(pal.sel));
        let sel_y = sel_line.map(|k| ys[k]);
        let quad = sel_y.map(|y| {
            if self.palette_sel.get() != Some(pal.sel)
                && self.palette_sel.get().is_some()
                && let Some(at) = fx.spring_at(PAL_SEL)
            {
                fx.spring_jump(PAL_SEL, at, y, snap);
            }
            fx.snap(fx.spring_held(PAL_SEL, y, snap).0)
        });
        self.palette_sel.set(sel_y.map(|_| pal.sel));
        #[cfg(test)]
        self.palette_drawn.set((h, target, quad.unwrap_or(0.), sel_y.unwrap_or(0.)));
        let entries = pal.entries();
        let mut counts: Vec<(Group, usize)> = Vec::new();
        for &i in &pal.shown {
            let g = entries[i].group;
            match counts.iter_mut().find(|c| c.0 == g) {
                Some(c) => c.1 += 1,
                None => counts.push((g, 1)),
            }
        }
        let mut list = div().id("palette-list").relative().overflow_y_scroll().track_scroll(&self.palette_scroll).h(px(h)).w_full();
        // The quad first: under the rows it slides behind.
        if let Some(y) = quad {
            list = list.child(
                div()
                    .absolute()
                    .left_0()
                    .right_0()
                    .top(px(y))
                    .h(px(ROW_H))
                    .bg(p.card_hi)
                    .child(div().absolute().left_0().top_0().bottom_0().w(px(2.)).bg(p.you_bar)),
            );
        }
        for line in &lines {
            list = list.child(match *line {
                Line::Head(g) => {
                    h_flex()
                        .h(px(HEAD_H))
                        .px(px(16.))
                        .pt(px(6.))
                        .items_center()
                        .gap(px(10.))
                        .child(display(g.head(), size::D_S, p.dim_k))
                        // How many it holds: more than the box shows says so.
                        .child(mono(counts.iter().find(|c| c.0 == g).map_or(0, |c| c.1).to_string(), size::META, p.dim_k))
                        .into_any_element()
                }
                Line::Row(k) => {
                    let e = &entries[pal.shown[k]];
                    let none = (Vec::new(), Vec::new());
                    let marks = pal.marks.get(k).unwrap_or(&none);
                    let bg = if k == pal.sel { p.card_hi } else { p.card };
                    let lead = match e.lead {
                        Lead::Session(st) => {
                            crate::glyph::session_live(st, crate::glyph::Ground::Card, bg, p, fx, e.clock).into_any_element()
                        }
                        Lead::Worker(l) => {
                            let (g, _, _, f) = crate::glyph::worker(l);
                            let (_, mark) = crate::glyph::ink(f, crate::glyph::Ground::Card, p);
                            div()
                                .flex()
                                .flex_none()
                                .size(px(10.))
                                .child(crate::glyph::spinning(fx, g, mark, bg, e.clock))
                                .into_any_element()
                        }
                        Lead::None => div().flex_none().size(px(10.)).into_any_element(),
                        Lead::Chips(c) => h_flex()
                            .flex_none()
                            .gap(px(2.))
                            .children(c.map(|c| div().size(px(10.)).bg(rgb(c)).border_1().border_color(p.hair)))
                            .into_any_element(),
                        Lead::Swatch(c) => div().flex_none().size(px(10.)).bg(rgb(c)).into_any_element(),
                        Lead::File(c) => div()
                            .flex_none()
                            .w(px(10.))
                            .flex()
                            .justify_center()
                            .child(mono(carried_glyph(c), size::META, p.dim_k))
                            .into_any_element(),
                    };
                    let title = if e.off.is_some() { p.dim_k } else { p.prose_k };
                    // Matched letters: the accent as card text; on a row that
                    // cannot act, plain text (never the accent over "off").
                    let lit = if e.off.is_some() { p.prose_k } else { p.you_k };
                    h_flex()
                        .id(("palette-row", k))
                        .h(px(ROW_H))
                        .px(px(16.))
                        .gap(px(10.))
                        .items_center()
                        .whitespace_nowrap()
                        .cursor_pointer()
                        .child(lead)
                        .child(
                            h_flex()
                                .flex_1()
                                .min_w_0()
                                .gap(px(10.))
                                .overflow_hidden()
                                .child(
                                    div()
                                        .flex_none()
                                        .max_w(px(w * 0.6))
                                        .overflow_hidden()
                                        .text_ellipsis()
                                        .when(e.mono, |d| d.font_family(fonts::MONO).text_px(MONO_TITLE))
                                        .when(!e.mono, |d| d.text_px(size::UI))
                                        .text_color(title)
                                        .child(marked(&e.title, &marks.0, lit)),
                                )
                                .when(!e.meta.is_empty(), |d| {
                                    d.child(
                                        div()
                                            .font_family(fonts::MONO)
                                            .text_px(size::META)
                                            .text_color(p.dim_k)
                                            .min_w_0()
                                            .overflow_hidden()
                                            .text_ellipsis()
                                            .child(marked(&e.meta, &marks.1, lit)),
                                    )
                                }),
                        )
                        .when_some(e.key.clone(), |d, k| d.child(mono(k, size::META, p.dim_k).flex_none()))
                        .debug_selector(move || format!("palette-row {k}"))
                        .on_click(cx.listener(move |this, ev: &ClickEvent, window, cx| {
                            cx.stop_propagation();
                            if let Some(pal) = this.palette.as_mut() {
                                pal.sel = k;
                            }
                            // A file's: Ctrl/Cmd in a tab of its own (§5).
                            let own = crate::tabstrip::click_place(ev, cx) == crate::tabs::Place::New;
                            this.palette_pick_as(own, window, cx);
                        }))
                        .on_aux_click(cx.listener(move |this, ev: &ClickEvent, window, cx| {
                            if !ev.is_middle_click() {
                                return;
                            }
                            cx.stop_propagation();
                            if let Some(pal) = this.palette.as_mut() {
                                pal.sel = k;
                            }
                            this.palette_pick_as(true, window, cx);
                        }))
                        .into_any_element()
                }
            });
        }
        if lines.is_empty() {
            let why = if pal.query.is_empty() { "Nothing here yet" } else { "Nothing matches" };
            list = list.child(h_flex().h(px(ROW_H)).px(px(16.)).items_center().debug_selector(|| "palette-empty".into()).child(mono(
                why,
                size::META,
                p.dim_k,
            )));
        }
        let seg = |mode: Mode, text: &'static str| {
            let on = pal.mode == mode;
            div()
                .id(text)
                .relative()
                .h_full()
                .px(px(12.))
                .flex()
                .items_center()
                .cursor_pointer()
                .when(on, |d| d.bg(p.card_hi).child(div().absolute().top_0().left_0().right_0().h(px(2.)).bg(p.you_bar)))
                .child(display(text, size::D_S, if on { p.ink } else { p.dim_k }))
                // As its key: the placeholder and the scroll follow.
                .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                    cx.stop_propagation();
                    this.open_palette(mode, window, cx);
                }))
        };
        let head = h_flex()
            .px(px(16.))
            .pt(px(12.))
            .pb(px(8.))
            .gap(px(12.))
            .items_center()
            .child(
                h_flex()
                    .h(px(28.))
                    .border_1()
                    .border_color(p.frame)
                    .child(seg(Mode::GoTo, label::GO_TO))
                    .child(div().w(px(1.)).h_full().bg(p.frame))
                    .child(seg(Mode::Commands, label::COMMANDS)),
            )
            .child(div().flex_1())
            .child(mono(if pal.sub.is_some() { "Esc: as it was" } else { "Tab" }, size::META, p.dim_k));
        let input = h_flex()
            .mx(px(16.))
            .mb(px(8.))
            .h(px(32.))
            .px(px(10.))
            .gap(px(10.))
            .items_center()
            // The TUI's prompt line: the chevron, one `focus_k` underline.
            .border_b_1()
            .border_color(p.focus_k)
            .child(crate::glyph::draw(crate::glyph::Glyph::Fold, p.you))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .font_family(fonts::MONO)
                    .text_px(13.)
                    .text_color(p.ink)
                    .child(gpui_kit::component::input::Input::new(&self.palette_input).appearance(false)),
            );
        let body = crate::overlay::frame(v_flex(), p)
            .id("palette")
            .w(px(w))
            .font_family(fonts::SANS)
            .occlude()
            .on_mouse_down_out(cx.listener(|this, _: &MouseDownEvent, window, cx| this.close_palette(window, cx)))
            .child(head)
            .child(input)
            .when_some(self.render_control_disclosure(p), |d, el| d.child(el))
            .child(div().h(px(1.)).bg(p.frame))
            .child(list)
            .child(div().h(px(8.)))
            // The house scrollbar, at rest too: the list goes on below.
            .child(
                crate::scrollbar::Bar::new(self.palette_scroll.clone(), &self.bars.palette)
                    .ground(crate::scrollbar::Ground::Card)
                    .always()
                    .instant(),
            );
        Some(deferred(anchored().position(point(px(x), px(top))).child(body)).with_priority(crate::beat::z::PALETTE))
    }
}

#[cfg(test)]
mod tests {
    use super::{Act, AppAct, Entry, Group, Line, Mode, Palette, engine_of, hit, invocation, near_miss, reply_note, score};
    use synaps_client::CommandReply::{Done, NotRun, Unknown};

    fn e(group: Group, title: &str, rank: u32) -> Entry {
        let mut e = Entry::new(group, Act::App(AppAct::Halt), title.to_string());
        e.rank = rank;
        e
    }

    /// Each group's head is its own word (Agent control's, app control's).
    #[test]
    fn each_group_heads_its_rows() {
        use crate::fonts::label;
        assert_eq!(Group::Control.head(), label::AGENT_CONTROL);
        assert_eq!(Group::Themes.head(), label::THEME);
        assert_eq!(Group::Commands.head(), label::COMMANDS);
    }

    /// polish.md P16: a prefix ranks first, then a word's start, then
    /// anywhere, then the letters in order; ties by rank (recency).
    #[test]
    fn palette_ranks_prefix_first() {
        let s = |q, t| score(q, t);
        assert!(s("rel", "relay-refresh") > s("rel", "fix relay"), "prefix over word start");
        assert!(s("rel", "fix relay") > s("rel", "unrelated"), "word start over anywhere");
        assert!(s("rel", "unrelated") > s("rel", "r-e-l"), "anywhere over subsequence");
        assert!(s("rr", "relay-refresh").is_some() && s("zz", "relay-refresh").is_none());
        assert!(s("rrf", "relay-refresh") > s("rrf", "rather rough of"), "tight runs score higher");
        let goto = vec![
            e(Group::Sessions, "unrelated", 0),
            e(Group::Sessions, "fix relay", 1),
            e(Group::Sessions, "relay-refresh", 2),
            e(Group::Sessions, "relay", 3),
            e(Group::History, "r-e-l", 0),
        ];
        let mut p = Palette::new(Mode::GoTo, goto, Vec::new());
        assert_eq!(p.shown, vec![0, 1, 2, 3, 4], "nothing typed: group order, by rank");
        p.set_query("REL ");
        let titles: Vec<&str> = p.shown.iter().map(|&i| p.goto[i].title.as_ref()).collect();
        assert_eq!(titles, ["relay", "relay-refresh", "fix relay", "unrelated", "r-e-l"]);
        assert_eq!(p.selected().map(|e| e.title.as_ref()), Some("relay"), "the best is selected");
        // A group whose best match is better goes first.
        let goto = vec![e(Group::Sessions, "unrelated", 0), e(Group::History, "relay", 0)];
        let mut p = Palette::new(Mode::GoTo, goto, Vec::new());
        p.set_query("rel");
        assert_eq!(p.lines(), vec![Line::Head(Group::History), Line::Row(0), Line::Head(Group::Sessions), Line::Row(1)]);
    }

    /// Tab flips the mode, its first row selected; the query stays.
    #[test]
    fn palette_tab_flips_mode_logic() {
        let mut p =
            Palette::new(Mode::GoTo, vec![e(Group::Sessions, "a", 0), e(Group::Sessions, "b", 1)], vec![e(Group::Commands, "c", 0)]);
        p.step(1, true);
        assert_eq!(p.sel, 1);
        p.flip();
        assert_eq!((p.mode, p.sel, p.shown.len()), (Mode::Commands, 0, 1));
        p.flip();
        assert_eq!((p.mode, p.sel), (Mode::GoTo, 0));
        p.step(-1, true);
        assert_eq!(p.sel, 1, "↑ wraps");
        p.step(5, false);
        assert_eq!(p.sel, 1, "a page stops at the end");
    }

    /// The lists change under the open palette (a session's state): the
    /// selection stays on the first row until a key moves it; then it
    /// stays on its row wherever that goes.
    #[test]
    fn a_rebuild_keeps_a_moved_selection() {
        let row = |i: usize, t: &str| {
            let mut e = Entry::new(Group::Sessions, Act::Row(crate::named::RowAction::Attach(t.to_string())), t.to_string());
            e.rank = i as u32;
            e
        };
        let rows = |order: &[&str]| order.iter().enumerate().map(|(i, t)| row(i, t)).collect::<Vec<_>>();
        let title = |p: &Palette| p.selected().map(|e| e.title.to_string());
        let mut p = Palette::new(Mode::GoTo, rows(&["a", "b"]), Vec::new());
        p.set_entries(rows(&["c", "a", "b"]), Vec::new());
        assert_eq!(title(&p).as_deref(), Some("c"), "not moved: the first");
        p.step(1, true);
        p.set_entries(rows(&["b", "c", "a"]), Vec::new());
        assert_eq!(title(&p).as_deref(), Some("a"), "moved: its row");
    }

    /// `/model x` (or `model x`) is the engine command with its argument,
    /// listed first in COMMANDS; anything else is not one.
    #[test]
    fn engine_commands_parse_with_their_argument() {
        assert_eq!(engine_of("/compact"), Some(("compact", "")));
        assert_eq!(engine_of("  model   anthropic/x "), Some(("model", "anthropic/x")));
        assert_eq!(engine_of("/compactx"), None);
        assert_eq!(engine_of("hello /compact"), None);
        let cmds = vec![e(Group::Commands, "Halt", 0), Entry::new(Group::Commands, Act::Engine("model"), "/model")];
        let mut p = Palette::new(Mode::Commands, Vec::new(), cmds);
        p.set_query("model anthropic/x");
        assert_eq!(p.selected().map(|e| e.act.clone()), Some(Act::Engine("model")));
        assert_eq!(p.arg, Some(("model", "anthropic/x".to_string())));
        assert_eq!(reply_note("context", &Done("\n  ctx 12%".into())), "/context: ctx 12%");
        assert_eq!(reply_note("compact", &NotRun("refused: observing".into())), "/compact not run: refused: observing");
    }

    /// Shady #20 H1/M2/M4: what the note says of each answer. `/compact`'s
    /// `none` is asked (its outcome is the log's), never "not run"; a
    /// longer answer is its first line and how many more are in the
    /// transcript; no answer is unknown, not "not run".
    #[test]
    fn reply_notes_say_what_happened() {
        assert_eq!(reply_note("compact", &Done(String::new())), "/compact: asked · see the transcript");
        assert_eq!(reply_note("confirms", &Done(String::new())), "/confirms: done");
        let workers = "Workers (2):\n  sa_1  scout  running  0m\n  sa_2  wren  completed  3m";
        assert_eq!(reply_note("workers", &Done(workers.into())), "/workers: 3 lines, in the transcript");
        assert_eq!(
            reply_note("model", &NotRun("not switched: the model is still claude-opus-4-6".into())),
            "/model not run: not switched: the model is still claude-opus-4-6"
        );
        assert_eq!(
            reply_note("compact", &Unknown("the link dropped before the daemon answered".into())),
            "/compact: unknown — the link dropped before the daemon answered"
        );
    }

    /// Shady #20 N3: a command's own words its grammar does not take are a
    /// command mistyped (its usage, nothing sent); prose is not.
    #[test]
    fn a_command_mistyped_is_not_prose() {
        for (t, name) in [
            ("/model", "model"),
            ("/model sonnet", "model"),
            ("/workers cancel scout", "workers"),
            ("/workers status now", "workers"),
            ("/budget time 30", "budget"),
            ("/budget Time forever", "budget"),
            ("/context auto 1", "context"),
            ("/trace next please", "trace"),
            ("/confirms reset all", "confirms"),
        ] {
            assert_eq!(near_miss(t), Some(name), "{t}");
        }
        for t in [
            "/model is this the wrong one?",
            "/workers are stuck",
            "/budget is too low",
            "/context please",
            "/trace everything",
            "/confirms yes",
            "/usr/bin",
            "/compact",
            "/workers",
            "/model o3",
            "hello /model",
        ] {
            assert_eq!(near_miss(t), None, "{t}");
        }
    }

    /// Shady #20 H2: the composer's text is a command only when the whole
    /// of it is one valid invocation (the daemon's grammar); prose that
    /// starts with a command word is a message, as it always was.
    #[test]
    fn only_a_whole_valid_invocation_is_a_command() {
        let yes = |t: &str, name: &str, arg: &str| assert_eq!(invocation(t), Some((name_of(name), arg.to_string())), "{t}");
        fn name_of(n: &str) -> &'static str {
            super::ENGINE.iter().find(|e| e.0 == n).expect("listed").0
        }
        for t in [
            "/model is this the wrong one?",
            "/model sonnet",
            "/model",
            "/workers are stuck",
            "/workers cancel scout",
            "/usr/bin",
            "/etc/hosts is broken",
            "/compactx",
            "hello /compact",
            "/context please",
            "/context auto 1",
            "/trace everything",
            "/budget time forever",
            "/budget time 30",
            "/confirms yes",
        ] {
            assert_eq!(invocation(t), None, "{t}: a message");
        }
        yes("/compact", "compact", "");
        yes("  /compact please keep the auth bits ", "compact", "please keep the auth bits");
        yes("/model openai/gpt-5.1", "model", "openai/gpt-5.1");
        yes("/model claude-opus-4-6", "model", "claude-opus-4-6");
        yes("/model o3", "model", "o3");
        yes("/workers", "workers", "");
        yes("/workers   cancel  sa_3", "workers", "cancel sa_3");
        yes("/workers reconcile all", "workers", "reconcile all");
        yes("/context auto 120000 160000", "context", "auto 120000 160000");
        yes("/context off", "context", "off");
        yes("/trace next content", "trace", "next content");
        yes("/budget time 30m", "budget", "time 30m");
        yes("/budget time off", "budget", "time off");
        yes("/confirms reset", "confirms", "reset");
    }

    /// Design gate #20 (4): `hit` returns the chars it ranked on, in the
    /// text's own char indices (multibyte too), for every tier.
    #[test]
    fn hits_are_the_chars_ranked_on() {
        assert_eq!(hit("led", "ledger-drift"), Some((4000 - 1, vec![0, 1, 2])));
        assert_eq!(hit("drift", "ledger-drift").map(|h| h.1), Some(vec![7, 8, 9, 10, 11]), "a word's start");
        assert_eq!(hit("dge", "ledger-drift").map(|h| h.1), Some(vec![2, 3, 4]), "anywhere");
        assert_eq!(hit("ldr", "ledger-drift").map(|h| h.1), Some(vec![0, 2, 5]), "in order");
        assert_eq!(hit("éa", "café au lait").map(|h| h.1), Some(vec![3, 5]), "chars, not bytes");
        assert_eq!(hit("x", "ledger"), None);
        assert_eq!(hit("f", "now full, next reduced").map(|h| h.1), Some(vec![4]));
        for (q, t) in [("led", "ledger-drift"), ("ldr", "ledger-drift"), ("dge", "ledger-drift")] {
            assert_eq!(score(q, t), hit(q, t).map(|h| h.0));
        }
    }
}
