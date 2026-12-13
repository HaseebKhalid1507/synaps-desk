//! Settings' rows, as plain data (settings-overhaul PLAN v3.2 §1.1, §1.4,
//! §1.5, §1.7, §3.3, §3.5, §3.6; PRs 6 and 7).
//!
//! [`Inventory::build`] reads what each row shows from the app's state
//! ([`Sources`]) into [`RowState`]s, once each time a value changes (a dash
//! reply, a session's view, an app write), never because the page draws.
//! [`Results::of_in`] walks them through the find, in the chosen scope's
//! order ([`ScopeTab`]), into the list's items: today's seven groups as
//! sections ([`Section`]), each under its categories (the daemon's TUI
//! ones, [`Cat`]; this app's and this session's own, [`Sub`]), each found
//! row once; searching, the groups by their best row. It counts what each
//! scope and each category found, for the scope bar and the [`Tree`]. The
//! page builds only the items the list shows. [`place_head`] places the
//! sticky crumb over the list (sticky.rs's `place`, for heads).
//!
//! Every container is reserved once to its cap (§3.6 Part 1), and
//! [`Inventory::retained`] and [`Results::retained`] count what each holds.

use std::mem::size_of;
use std::sync::Arc;

use gpui_kit::SharedString;

use crate::settings::{self, Cat};
use crate::settings_effect::{Effect, Evidence};
use crate::settings_find::{Fields, Found, Rank, Search};

/// The rows' cap: 16 app, 11 session, 89 daemon, 9 facts, 64 providers
/// and 128 plugins ([`crate::settings_find::MAX_ROWS`]).
pub(crate) const MAX_ROWS: usize = crate::settings_find::MAX_ROWS;
pub(crate) const MAX_PROVIDERS: usize = 64;
pub(crate) const MAX_PLUGINS: usize = 128;
/// A provider's or a plugin's name is cut past this (then `…`).
pub(crate) const NAME_MAX: usize = 64;
/// A row's `shown` is cut past this (then `…`): the open row reads the
/// whole value from its source.
pub(crate) const SHOWN_MAX: usize = 256;
/// A section's line, at most this (then `…`; Shady #118 A3): a path or a
/// reason in it is any length (a dash's snapshot path, a daemon's error).
/// The text whole stays with its owner (the dash's snapshot, the error).
pub(crate) const LINE_MAX: usize = 512;
/// The closed gate's sentence, shared by every daemon row it locks: at
/// most this (then `…`).
pub(crate) const GATE_MAX: usize = 256;
/// The list's items: every row, 41 heads, the providers' and plugins'
/// overflow lines, and Often changed's 12 slots and head (PR 11):
/// reserved once, never more.
pub(crate) const MAX_ITEMS: usize = 372;
const FACTS: usize = 9;

/// Today's seven groups, in their order: the list's sections.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[repr(u8)]
pub(crate) enum Section {
    Connection,
    App,
    Session,
    Config,
    More,
    Providers,
    Plugins,
}

impl Section {
    pub(crate) const ALL: [Section; 7] =
        [Section::Connection, Section::App, Section::Session, Section::Config, Section::More, Section::Providers, Section::Plugins];

    pub(crate) fn ix(self) -> usize {
        self as usize
    }

    /// Its head, sentence case.
    pub(crate) fn label(self) -> &'static str {
        match self {
            Section::Connection => "Connection",
            Section::App => "This app",
            Section::Session => "This session",
            Section::Config => "Daemon config",
            Section::More => "More daemon config",
            Section::Providers => "Providers",
            Section::Plugins => "Plugins",
        }
    }
}

/// This app's and this session's own categories (PLAN §1.4), each a head
/// in the list and an entry in the tree. The daemon's are its TUI's
/// ([`Cat`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[repr(u8)]
pub(crate) enum Sub {
    Look,
    Cards,
    Layout,
    Remote,
    Usage,
    Advanced,
    Model,
    Limits,
    Prompt,
    Cache,
}

impl Sub {
    pub(crate) const APP: [Sub; 6] = [Sub::Look, Sub::Cards, Sub::Layout, Sub::Remote, Sub::Usage, Sub::Advanced];
    pub(crate) const SESSION: [Sub; 4] = [Sub::Model, Sub::Limits, Sub::Prompt, Sub::Cache];

    pub(crate) fn label(self) -> &'static str {
        match self {
            Sub::Look => "Look",
            Sub::Cards => "Cards",
            Sub::Layout => "Layout",
            Sub::Remote => "Remote daemon",
            Sub::Usage => "Usage",
            Sub::Advanced => "Advanced",
            Sub::Model => "Model",
            Sub::Limits => "Limits",
            Sub::Prompt => "Prompt",
            Sub::Cache => "Cache",
        }
    }

    /// An app row's, by its key.
    fn of_app(k: crate::settings_saved::AppKey) -> Sub {
        use crate::settings_saved::AppKey as K;
        match k {
            K::Theme | K::Accent | K::TextSize | K::Motion | K::Spinner | K::Clock => Sub::Look,
            K::Notify | K::Remember => Sub::Cards,
            K::Rail | K::Right | K::Split => Sub::Layout,
            K::DaemonLabel | K::DashUrl => Sub::Remote,
            K::UsageRange | K::UsageHost => Sub::Usage,
            K::PickersSource => Sub::Advanced,
        }
    }

    /// A session row's, by its place ([`RowId`]'s): model and thinking,
    /// the seven limits, the prompt, keep-warm.
    fn of_session(ix: u8) -> Sub {
        match ix {
            0 | 1 => Sub::Model,
            2..=8 => Sub::Limits,
            9 => Sub::Prompt,
            _ => Sub::Cache,
        }
    }
}

/// The daemon's categories' places in [`CATS`] (a count's slot).
fn cat_ix(c: Cat) -> usize {
    CATS.iter().position(|&x| x == c).unwrap_or(0)
}

/// The scope bar's choice (PLAN §1.3, §1.7): every scope, or one. A scope
/// lists its own section (Daemon: its config, then the connection it is
/// reached by, §1.4); its count is its settings' (a fact is no setting).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[repr(u8)]
pub(crate) enum ScopeTab {
    #[default]
    All,
    App,
    Session,
    Daemon,
}

impl ScopeTab {
    pub(crate) const ALL: [ScopeTab; 4] = [ScopeTab::All, ScopeTab::App, ScopeTab::Session, ScopeTab::Daemon];

    pub(crate) fn label(self) -> &'static str {
        match self {
            ScopeTab::All => "All",
            ScopeTab::App => "App",
            ScopeTab::Session => "Session",
            ScopeTab::Daemon => "Daemon",
        }
    }

    /// The sections it lists, in its order: All, the page's.
    pub(crate) fn sections(self) -> &'static [Section] {
        match self {
            ScopeTab::All => &Section::ALL,
            ScopeTab::App => &[Section::App],
            ScopeTab::Session => &[Section::Session],
            ScopeTab::Daemon => &[Section::Config, Section::More, Section::Connection, Section::Providers, Section::Plugins],
        }
    }

    /// Row `r` is one of its settings (counted).
    pub(crate) fn counts(self, r: &RowState) -> bool {
        match self {
            ScopeTab::All => r.id.scope != Scope::Info,
            ScopeTab::App => r.id.scope == Scope::App,
            ScopeTab::Session => r.id.scope == Scope::Session,
            ScopeTab::Daemon => r.id.scope == Scope::Daemon,
        }
    }
}

/// Where a row writes: the gutter's word.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[repr(u8)]
pub(crate) enum Scope {
    App,
    Session,
    Daemon,
    /// A fact: nothing writes it.
    Info,
}

impl Scope {
    pub(crate) fn word(self) -> &'static str {
        match self {
            Scope::App => "app",
            Scope::Session => "session",
            Scope::Daemon => "daemon",
            Scope::Info => "info",
        }
    }
}

/// A row: its scope and its place in the scope's table. `session:thinking`
/// and `daemon:thinking` are two rows, never sharing a draft, a write or a
/// save time.
/// - App: [`crate::settings_saved::AppKey`]'s place in `AppKey::ALL`.
/// - Session: [`settings::SESSION_KEYS`]' place, then the system prompt
///   (9) and keep-warm (10).
/// - Daemon: the key's place in [`settings::ALL`].
/// - Info: the 9 facts, then the providers (from 9), then the plugins
///   (from 73).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) struct RowId {
    pub scope: Scope,
    pub ix: u8,
}

const _: () = assert!(size_of::<RowId>() == 2);

impl RowId {
    pub(crate) const fn new(scope: Scope, ix: u8) -> RowId {
        RowId { scope, ix }
    }

    /// The daemon row of `key`.
    #[cfg(test)]
    pub(crate) fn daemon(key: &str) -> Option<RowId> {
        settings::ALL.iter().position(|d| d.key == key).map(|i| RowId::new(Scope::Daemon, i as u8))
    }

    pub(crate) fn app(k: crate::settings_saved::AppKey) -> RowId {
        RowId::new(Scope::App, k as u8)
    }
}

/// Where the cursor or the open row is: a row in a section (Often changed,
/// PR 11, shows some rows twice).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Slot {
    pub row: RowId,
    pub section: Section,
}

/// Why a row is read-only: its short reason in the closed row, its full
/// one in the open row (PLAN §1.6.5).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Lock {
    /// The config gate is closed: [`Inventory::gate`] says why.
    Gate,
    /// synaps-dash doesn't write the key; /settings in the TUI does.
    TuiOnly,
    /// The terminal UI's own.
    TerminalOnly,
    /// Derived from the model's capabilities.
    Derived,
    /// Pinned for this run, by this flag or variable.
    Pinned(&'static str),
    /// The daemon's values are unknown (the dash is down, not found or
    /// another daemon's).
    Unknown,
    /// A session's value, read-only here (until PR 10).
    Session,
    /// No session on screen.
    NoSession,
    /// Edited in settings.json only (it can name a command).
    FileOnly,
}

impl Lock {
    /// Its short reason.
    pub(crate) fn short(self) -> &'static str {
        match self {
            Lock::Gate => "remote",
            Lock::TuiOnly => "TUI only",
            Lock::TerminalOnly => "terminal only",
            Lock::Derived => "derived",
            Lock::Pinned(by) => by,
            Lock::Unknown => "values unknown",
            Lock::Session => "this session",
            Lock::NoSession => "no session",
            Lock::FileOnly => "settings.json",
        }
    }

    /// Its full reason, for `key` (the gate's sentence: `gate`).
    pub(crate) fn full(self, key: &str, gate: Option<&str>) -> String {
        match self {
            Lock::Gate => format!("{}: change it there with /settings, or forward its dash", gate.unwrap_or("the config gate is closed")),
            Lock::TuiOnly => format!("synaps-dash doesn't write {key}: change it with /settings in the TUI"),
            Lock::TerminalOnly => "the terminal UI's own: this app's look is This app's".into(),
            Lock::Derived => "derived from the model's capabilities: read-only everywhere".into(),
            Lock::Pinned(by) => format!("{by}: pinned for this run; the saved choice applies at the next launch"),
            Lock::Unknown => "the daemon's values are unknown here".into(),
            Lock::Session => "this session's own value: read-only here; the composer changes its model and thinking".into(),
            Lock::NoSession => "no session on screen".into(),
            Lock::FileOnly => "it can name a command: edit settings.json".into(),
        }
    }
}

/// What the file says of a row's key (PLAN §2.3, the raw binding): set
/// explicitly (changed, whatever its value), unset (its default), or not
/// known here (a remote daemon's, a dash that's down). Unknown is not unset.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Bound {
    #[default]
    Unset,
    Set,
    Unknown,
}

/// A value's afterglow (motion.md §6.8), as `saved_glow` keeps it: the
/// value's hash, whether it was being sent, when its glow begins, and the
/// app write it waits for (its generation + 1; 0: none; [`Glow::PANELS`]:
/// the panels' write, which starts it as it lands).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Glow {
    pub hash: u64,
    pub since: Option<std::time::Instant>,
    pub wait: u64,
    pub sending: bool,
    /// Seen at all (the first sight never glows).
    pub seen: bool,
}

const _: () = assert!(size_of::<Glow>() == 40);

impl Glow {
    /// Waiting for the panels' write (text size, a fold), not an app batch.
    pub(crate) const PANELS: u64 = u64::MAX;
}

/// A row as the list shows it. Its strings are `&'static` but for a
/// provider's or a plugin's name and the shown value.
#[derive(Clone, Debug)]
pub(crate) struct RowState {
    pub id: RowId,
    pub section: Section,
    /// Its TUI category (the daemon's rows).
    pub cat: Option<Cat>,
    /// Its own category (this app's and this session's rows).
    pub sub: Option<Sub>,
    pub effect: Option<Effect>,
    pub lock: Option<Lock>,
    pub label: &'static str,
    /// A provider's or a plugin's name, in place of `label` (≤ 64 B).
    pub name: Option<Arc<str>>,
    /// Its name was cut inside a word ([`crate::settings_find::Fields::label_cut`]).
    pub name_cut: bool,
    pub key: &'static str,
    pub help: &'static str,
    /// What its control shows (≤ 256 B, then `…`).
    pub shown: SharedString,
    pub evidence: Evidence,
    pub glow: Glow,
    /// Its key's binding (App and Daemon rows; Session and Info: unset).
    pub bound: Bound,
}

const _: () = assert!(size_of::<RowState>() <= 264);

impl RowState {
    fn new(id: RowId, section: Section, label: &'static str, key: &'static str, help: &'static str) -> Self {
        RowState {
            id,
            section,
            cat: None,
            sub: None,
            effect: None,
            lock: None,
            label,
            name: None,
            name_cut: false,
            key,
            help,
            shown: SharedString::default(),
            evidence: Evidence::Unobserved,
            glow: Glow::default(),
            bound: Bound::Unset,
        }
    }

    /// Set explicitly: changed (PLAN §2.3). Session rows never claim it.
    pub(crate) fn changed(&self) -> bool {
        self.bound == Bound::Set && matches!(self.id.scope, Scope::App | Scope::Daemon)
    }

    /// An observed wait (PLAN §2.1): only Split panes and idle exit have one.
    pub(crate) fn waits(&self) -> bool {
        matches!(self.evidence, Evidence::Waits { .. })
    }

    pub(crate) fn label(&self) -> &str {
        self.name.as_deref().unwrap_or(self.label)
    }

    /// It can be written now.
    #[cfg(test)]
    pub(crate) fn writable(&self) -> bool {
        self.lock.is_none() && self.id.scope != Scope::Info
    }

    /// Its slot in its own section.
    pub(crate) fn slot(&self) -> Slot {
        Slot { row: self.id, section: self.section }
    }

    /// Bytes its payloads hold: an owned `shown` and an owned name, each
    /// with its 16 B header (PLAN §3.6).
    /// A fixed word is counted too: an overcount, never a miss.
    #[cfg(test)]
    fn heap(&self) -> usize {
        let shown = if self.shown.is_empty() { 0 } else { self.shown.len() + 16 };
        shown + self.name.as_ref().map_or(0, |n| n.len() + 16)
    }
}

/// `s` cut back to a character at most `max` bytes long, then `…`.
pub(crate) fn capped(s: &str, max: usize) -> SharedString {
    match cut_at(s, max) {
        (_, false) => SharedString::from(s.to_string()),
        (kept, true) => SharedString::from(format!("{kept}…")),
    }
}

/// What [`capped`] keeps of `s` before its `…`, and whether it cut.
fn cut_at(s: &str, max: usize) -> (&str, bool) {
    if s.len() <= max {
        return (s, false);
    }
    let mut end = max - "…".len();
    while !s.is_char_boundary(end) {
        end -= 1;
    }
    (&s[..end], true)
}

/// A name cut at [`NAME_MAX`], and whether the cut fell inside a word.
fn name_of(s: &str) -> (Arc<str>, bool) {
    let shown = capped(s, NAME_MAX);
    let kept = shown.len() - if s.len() > NAME_MAX { "…".len() } else { 0 };
    (Arc::from(shown.as_ref()), s[kept..].chars().next().is_some_and(crate::settings_find::is_word))
}

/// What a session row shows ([`Sources::session`]).
#[derive(Clone, Debug, Default)]
pub(crate) struct SessionSource {
    /// Its 9 values, in [`settings::SESSION_KEYS`]' order.
    pub values: [String; 9],
    /// The prompt's length, when it has one of its own.
    pub prompt: Option<usize>,
    pub keepwarm: String,
}

/// A local daemon's config, for the read-only rows: its file and, per
/// key, the value up to 256 B and its whole length (PLAN §3.6 Part 1).
#[derive(Clone, Debug)]
pub(crate) struct Reference {
    /// The file (`~`-shortened), at most 4,096 B.
    pub path: Box<str>,
    pub values: Result<Vec<RefValue>, Box<str>>,
}

/// A local config value: its key, its value cut at [`REFERENCE_MAX`], and
/// its whole length.
pub(crate) type RefValue = (&'static str, Box<str>, u32);

/// A reference value's cap.
pub(crate) const REFERENCE_MAX: usize = 256;
const PATH_MAX: usize = 4096;
const ERROR_MAX: usize = 256;

impl Reference {
    /// From the config's text: each known key's value, its start kept.
    pub(crate) fn of(path: &str, values: Result<&std::collections::HashMap<String, String>, &str>) -> Reference {
        let path = capped(path, PATH_MAX).as_ref().into();
        let values = match values {
            Err(e) => Err(capped(e, ERROR_MAX).as_ref().into()),
            Ok(m) => {
                let mut v = Vec::with_capacity(settings::ALL.len());
                for d in &settings::ALL {
                    if let Some(x) = m.get(d.key) {
                        v.push((d.key, Box::from(capped(x, REFERENCE_MAX).as_ref()), x.len() as u32));
                    }
                }
                Ok(v)
            }
        };
        Reference { path, values }
    }

    /// Key `key`'s value as read, and its whole length.
    pub(crate) fn get(&self, key: &str) -> Option<(&str, u32)> {
        self.values.as_ref().ok()?.iter().find(|(k, ..)| *k == key).map(|(_, v, n)| (v.as_ref(), *n))
    }

    /// Bytes held: the vector's capacity and each value, the path and the
    /// error.
    #[cfg(test)]
    pub(crate) fn retained(&self) -> usize {
        let Reference { path, values } = self;
        size_of::<Self>()
            + path.len()
            + match values {
                Ok(v) => v.capacity() * size_of::<(&'static str, Box<str>, u32)>() + v.iter().map(|(_, x, _)| x.len()).sum::<usize>(),
                Err(e) => e.len(),
            }
    }
}

const _: () = assert!(size_of::<(&'static str, Box<str>, u32)>() == 40);

/// What the rows read of the app. The connection's facts and the session's
/// values come made; the rest is read here.
pub(crate) struct Sources<'a> {
    pub facts: [(&'static str, String); FACTS],
    /// The app's rows' values, in `AppKey::ALL`'s order, and their locks.
    pub app: [(String, Option<Lock>); crate::settings_saved::APP_KEYS],
    /// The session on screen, if any.
    pub session: Option<&'a SessionSource>,
    pub config: Option<&'a crate::dash::ConfigSnapshot>,
    /// The config gate (`Err`: why not).
    pub gate: Result<(), &'a str>,
    pub version: &'a str,
    pub reference: Option<&'a Reference>,
    /// A daemon key's value on its way ([`crate::settings_view::Write`]).
    pub sending: &'a dyn Fn(&str) -> Option<&'a str>,
    /// Each section's line (under its head).
    pub lines: [String; 7],
}

/// The rows, as the list shows them: built when a value changes.
pub(crate) struct Inventory {
    pub rows: Vec<RowState>,
    /// The closed gate's sentence, shared by every daemon row it locks.
    pub gate: Option<Arc<str>>,
    pub lines: [SharedString; 7],
    /// The snapshot's providers and plugins past their caps, not rows.
    pub over: [u16; 2],
    /// What is changed, what can't be read, what waits (PLAN §1.3, §1.4).
    pub changes: Changes,
}

impl Default for Inventory {
    fn default() -> Self {
        Inventory { rows: Vec::with_capacity(MAX_ROWS), gate: None, lines: Default::default(), over: [0, 0], changes: Changes::default() }
    }
}

/// The rows changed (set explicitly, PLAN §2.3), those whose binding can't
/// be read here, and those with an observed wait; and where the changed
/// ones are, as bits: each section ([`Section::ix`]), each TUI category
/// ([`CATS`]' order, Daemon config's and More's together) and each
/// [`Sub`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Changes {
    pub changed: u16,
    pub unread: u16,
    pub waiting: u16,
    pub sections: u8,
    pub cats: u8,
    pub subs: u16,
}

impl Changes {
    fn of(rows: &[RowState]) -> Changes {
        let mut c = Changes::default();
        for r in rows {
            if r.waits() {
                c.waiting += 1;
            }
            if r.bound == Bound::Unknown && r.id.scope == Scope::Daemon {
                c.unread += 1;
            }
            if !r.changed() {
                continue;
            }
            c.changed += 1;
            c.sections |= 1 << r.section.ix();
            if let Some(k) = r.cat {
                c.cats |= 1 << cat_ix(k);
            }
            if let Some(x) = r.sub {
                c.subs |= 1 << x as u16;
            }
        }
        c
    }

    /// Section `s` has changed rows.
    pub(crate) fn in_section(&self, s: Section) -> bool {
        self.sections & 1 << s.ix() != 0
    }

    /// The tree's entry `n` holds changed rows (Daemon config's group:
    /// Config's and More's).
    pub(crate) fn in_node(&self, n: Node) -> bool {
        match n {
            Node::Section(Section::Config) => self.in_section(Section::Config) || self.in_section(Section::More),
            Node::Section(s) => self.in_section(s),
            Node::Cat(k) => self.cats & 1 << cat_ix(k) != 0,
            Node::Sub(x) => self.subs & 1 << x as u16 != 0,
        }
    }

    /// Scope tab `t` lists changed rows.
    pub(crate) fn in_scope(&self, t: ScopeTab) -> bool {
        t.sections().iter().any(|&s| self.in_section(s))
    }
}

/// A provider's row's value: its kind, where it's from, its note.
pub(crate) fn provider_detail(v: &crate::dash::Provider) -> String {
    let mut s = format!("{} · from {}", v.kind, v.source);
    if let Some(n) = &v.note {
        s.push_str(&format!(" · {n}"));
    }
    s
}

/// A plugin's row's value: on or off, its version, its scope.
pub(crate) fn plugin_detail(v: &crate::dash::Plugin) -> String {
    format!(
        "{}{} · {}",
        if v.enabled { "enabled" } else { "disabled" },
        v.version.as_deref().map(|x| format!(" · v{x}")).unwrap_or_default(),
        v.scope
    )
}

/// The app's rows: their labels, keys and help, in `AppKey::ALL`'s order.
pub(crate) const APP_ROWS: [(&str, &str, &str); crate::settings_saved::APP_KEYS] = [
    ("Theme", "theme", "One of the Synaps TUI's themes. Following the Synaps config shows the theme its `theme =` names."),
    ("Accent", "accent", "Replaces the theme's “you” and focus colours; never a state."),
    ("Text size", "text_size", "The centre pane's text, in px (Ctrl+= and Ctrl+- step it)."),
    ("Motion", "motion", "Full, reduced (no movement, short fades) or off (nothing animates). Follows the system until you choose."),
    (
        "Spinner",
        crate::spinner::SETTING,
        "How every running, queued and waiting indicator draws: lock (a reticle), phosphor (an LED matrix) or trace (light round a square track).",
    ),
    (
        "Clock",
        crate::clock::SETTING,
        "The time at the top bar's right end, this machine's local time, 24-hour: HH:MM:SS, HH:MM, or off (no clock, no timer).",
    ),
    (
        "Card notifications",
        crate::settings_view::NOTIFY,
        "An OS notification when an agent waits on a card while the window, or its session, is not in front.",
    ),
    (
        "Remember card choices",
        crate::recall::SETTING,
        "When an agent asks the same card question again in the same folder, the card starts with your last choice highlighted, marked “last time”. The highlight is only a starting point: nothing is ticked or sent for you, and Enter sends what's ticked (on a one-choice card, the option highlighted). Only which option you picked is kept, on this machine, never a note or a field's text.",
    ),
    ("Sessions rail", "rail_collapsed", "Shown or folded to its strip (Ctrl+B); its dragged width."),
    ("Right panel", "right_collapsed", "Shown or folded to its strip (Ctrl+Alt+B); its dragged width."),
    (
        "Split panes",
        "panes.split",
        "Up to four sessions side by side (Ctrl+\\ splits the focused one). Off, the window is one pane, as before them.",
    ),
    ("Daemon label", "daemon_label", "Names a remote daemon in headers, since its Welcome carries no host name."),
    (
        "Dash URL",
        "dash_url",
        "A remote daemon's synaps-dash, through a forwarded port on 127.0.0.1 (other hosts are refused). Empty: a local daemon's own URL file, --dash, or $SYNAPS_DASH_URL. A token pasted with it is kept for this run only, never saved. Never writes config.",
    ),
    ("Usage opens on", "usage_range", "The range Usage shows when it opens."),
    ("Usage host", "usage_host", "The host Usage shows when it opens: all, or one of those it has read."),
    (
        "Model picker source",
        crate::model_list::SETTING,
        "Where the model picker's favourites and logins come from. It can name a command, so it is edited in settings.json.",
    ),
];

/// The session's rows beyond its 9 keys.
pub(crate) const SYSTEM_PROMPT_HELP: &str =
    "This session's system prompt (/prompt in the TUI). Applying and reloading from disk wait for the client's Set.";
pub(crate) const KEEPWARM_HELP: &str = "This session's keep-warm, as its status says: off, auto, or stop after <N>h. Change it with /keepwarm in the TUI. — until the daemon answers: SynapsCLI 0.13.0 and later are asked. The pin is another setting.";

/// The daemon's categories in the TUI's order, its terminal rows last.
pub(crate) const CATS: [Cat; 8] =
    [Cat::Model, Cat::Agent, Cat::Context, Cat::Budgets, Cat::Tools, Cat::Startup, Cat::Daemon, Cat::Appearance];

/// A daemon key synaps-dash writes (one of [`settings::CONFIG_GROUPS`]').
pub(crate) fn writable_key(key: &str) -> bool {
    settings::is_config(key)
}

/// A session prompt's label, as today's page words it: `custom` for any
/// prompt the session holds, `default` for none. (F2's `set · 1.2k chars`
/// waits: the continuity suite's case 25 reads these two words.)
pub(crate) fn prompt_label(len: Option<usize>) -> &'static str {
    if len.is_some() { "custom" } else { "default" }
}

impl Inventory {
    /// Every row, from `src`, in the page's order; each row's afterglow
    /// kept from `self` (the same row), the rows' vector reused.
    pub(crate) fn build(&mut self, src: &Sources) {
        let mut glows = [Glow::default(); MAX_ROWS];
        let mut kept = [RowId::new(Scope::Info, u8::MAX); MAX_ROWS];
        for (i, r) in self.rows.iter().enumerate().take(MAX_ROWS) {
            (glows[i], kept[i]) = (r.glow, r.id);
        }
        let old = self.rows.len().min(MAX_ROWS);
        self.rows.clear();
        let rows = &mut self.rows;
        // The connection's facts.
        for (i, (label, value)) in src.facts.iter().enumerate() {
            let mut r = RowState::new(RowId::new(Scope::Info, i as u8), Section::Connection, label, "", "");
            r.shown = capped(value, SHOWN_MAX);
            rows.push(r);
        }
        // This app's rows.
        for (i, ((label, key, help), (value, lock))) in APP_ROWS.iter().zip(&src.app).enumerate() {
            let mut r = RowState::new(RowId::new(Scope::App, i as u8), Section::App, label, key, help);
            r.sub = crate::settings_saved::AppKey::ALL.get(i).copied().map(Sub::of_app);
            r.shown = capped(value, SHOWN_MAX);
            r.lock = *lock;
            r.effect = None;
            rows.push(r);
        }
        // This session's.
        for (i, key) in settings::SESSION_KEYS.iter().enumerate() {
            let d = settings::def(key).expect("a session key is a row");
            let mut r = RowState::new(RowId::new(Scope::Session, i as u8), Section::Session, d.label, d.key, d.help);
            r.sub = Some(Sub::of_session(i as u8));
            r.shown = match src.session {
                Some(s) => capped(&s.values[i], SHOWN_MAX),
                None => crate::usage::NONE.into(),
            };
            r.lock = Some(if src.session.is_some() { Lock::Session } else { Lock::NoSession });
            rows.push(r);
        }
        let mut prompt =
            RowState::new(RowId::new(Scope::Session, 9), Section::Session, "System prompt", "system_prompt", SYSTEM_PROMPT_HELP);
        prompt.sub = Some(Sub::Prompt);
        prompt.shown = prompt_label(src.session.and_then(|s| s.prompt)).into();
        prompt.lock = Some(if src.session.is_some() { Lock::Session } else { Lock::NoSession });
        rows.push(prompt);
        let mut warm = RowState::new(RowId::new(Scope::Session, 10), Section::Session, "Cache keep-warm", "keepwarm", KEEPWARM_HELP);
        warm.sub = Some(Sub::Cache);
        warm.shown = src.session.map_or_else(|| crate::usage::NONE.into(), |s| capped(&s.keepwarm, SHOWN_MAX));
        warm.lock = Some(if src.session.is_some() { Lock::Session } else { Lock::NoSession });
        rows.push(warm);
        // The daemon's: the 22 synaps-dash writes, then the other 67, each
        // under its TUI category.
        self.gate = src.gate.err().map(|g| Arc::from(capped(g, GATE_MAX).as_ref()));
        let seen = crate::settings_effect::Observed { idle_exit_running: src.config.and_then(|c| c.idle_exit_running) };
        for (cat, keys) in settings::CONFIG_GROUPS {
            for key in keys {
                let (ix, d) = settings::ALL.iter().enumerate().find(|(_, d)| d.key == *key).expect("a config key is a row");
                let mut r = RowState::new(RowId::new(Scope::Daemon, ix as u8), Section::Config, d.label, d.key, d.help);
                r.cat = Some(cat);
                let snap = src.config.filter(|c| c.exposes(key));
                let raw = snap.and_then(|c| c.value(key));
                r.shown = match (snap, (src.sending)(key)) {
                    (Some(_), Some(v)) => capped(v, SHOWN_MAX),
                    (Some(_), None) => capped(&settings::shown(key, raw), SHOWN_MAX),
                    (None, _) => reference_shown(src.reference, key),
                };
                r.lock = match (snap, src.gate) {
                    (None, _) => Some(Lock::Unknown),
                    (Some(_), Err(_)) => Some(Lock::Gate),
                    (Some(_), Ok(())) => None,
                };
                if snap.is_some() {
                    r.effect = crate::settings_effect::effect_of(key, src.version);
                    r.evidence = crate::settings_effect::evidence(key, raw, &seen);
                }
                // The dash's value, else the file as read here, else unknown.
                r.bound = match snap {
                    Some(_) => bound_of(raw.is_some()),
                    None => reference_bound(src.reference, key),
                };
                rows.push(r);
            }
        }
        for cat in CATS {
            for (ix, d) in settings::ALL.iter().enumerate().filter(|(_, d)| d.cat == cat && !writable_key(d.key)) {
                let mut r = RowState::new(RowId::new(Scope::Daemon, ix as u8), Section::More, d.label, d.key, d.help);
                r.cat = Some(cat);
                r.lock = Some(if settings::TERMINAL_ONLY.contains(&d.key) || d.key == "theme" {
                    Lock::TerminalOnly
                } else if d.key == settings::DERIVED {
                    Lock::Derived
                } else {
                    Lock::TuiOnly
                });
                r.shown = reference_shown(src.reference, d.key);
                r.bound = reference_bound(src.reference, d.key);
                rows.push(r);
            }
        }
        // The snapshot's providers and plugins.
        if let Some(c) = src.config {
            for (i, v) in c.providers.iter().take(MAX_PROVIDERS).enumerate() {
                let mut r = RowState::new(RowId::new(Scope::Info, (FACTS + i) as u8), Section::Providers, "", "", "");
                let (name, cut) = name_of(&v.name);
                (r.name, r.name_cut) = (Some(name), cut);
                r.shown = capped(&provider_detail(v), SHOWN_MAX);
                rows.push(r);
            }
            for (i, v) in c.plugins.iter().take(MAX_PLUGINS).enumerate() {
                let mut r = RowState::new(RowId::new(Scope::Info, (FACTS + MAX_PROVIDERS + i) as u8), Section::Plugins, "", "", "");
                let (name, cut) = name_of(&v.name);
                (r.name, r.name_cut) = (Some(name), cut);
                r.shown = capped(&plugin_detail(v), SHOWN_MAX);
                rows.push(r);
            }
        }
        // Past the caps: how many the list doesn't hold (Shady #118 B3).
        self.over = src.config.map_or([0, 0], |c| {
            let past = |n: usize, cap: usize| u16::try_from(n.saturating_sub(cap)).unwrap_or(u16::MAX);
            [past(c.providers.len(), MAX_PROVIDERS), past(c.plugins.len(), MAX_PLUGINS)]
        });
        for (i, l) in src.lines.iter().enumerate() {
            let (kept, cut) = cut_at(l, LINE_MAX);
            let same = if cut { self.lines[i].strip_suffix('…') == Some(kept) } else { self.lines[i].as_ref() == l.as_str() };
            if !same {
                self.lines[i] = capped(l, LINE_MAX);
            }
        }
        // The same row keeps its afterglow.
        for (i, r) in self.rows.iter_mut().enumerate().take(old) {
            if kept[i] == r.id {
                r.glow = glows[i];
            }
        }
        self.changes = Changes::of(&self.rows);
        debug_assert!(self.rows.len() <= MAX_ROWS);
    }

    /// The app rows' bindings, the keys the settings file sets (PLAN §2.3),
    /// and Split panes' evidence (the file's next launch against this
    /// one's; none while a variable pins it): after [`Inventory::build`].
    pub(crate) fn bind(&mut self, bound: crate::settings_saved::AppKeySet, split: Evidence) {
        use crate::settings_saved::AppKey;
        for r in self.rows.iter_mut().filter(|r| r.id.scope == Scope::App) {
            let Some(&k) = AppKey::ALL.get(usize::from(r.id.ix)) else { continue };
            r.bound = bound_of(bound.has(k));
            if k == AppKey::Split && r.lock.is_none() {
                r.evidence = split;
            }
        }
        self.changes = Changes::of(&self.rows);
    }

    /// Section `s`'s entries past its cap (Providers, Plugins).
    pub(crate) fn over_in(&self, s: Section) -> u16 {
        match s {
            Section::Providers => self.over[0],
            Section::Plugins => self.over[1],
            _ => 0,
        }
    }

    /// Row `id`, if it is in the list.
    pub(crate) fn row(&self, id: RowId) -> Option<&RowState> {
        self.rows.iter().find(|r| r.id == id)
    }

    pub(crate) fn row_mut(&mut self, id: RowId) -> Option<&mut RowState> {
        self.rows.iter_mut().find(|r| r.id == id)
    }

    /// Every row's afterglow forgotten: what changes while Settings is
    /// hidden is history when it shows again. Nothing freed or grown.
    pub(crate) fn forget_glows(&mut self) {
        for r in &mut self.rows {
            r.glow = Glow::default();
        }
    }

    /// Bytes held (PLAN §3.6: `size_of`, each buffer's capacity, each
    /// owned string once, with its header).
    #[cfg(test)]
    pub(crate) fn retained(&self) -> usize {
        let Inventory { rows, gate, lines, over: _, changes: _ } = self;
        size_of::<Self>()
            + rows.capacity() * size_of::<RowState>()
            + rows.iter().map(RowState::heap).sum::<usize>()
            + gate.as_ref().map_or(0, |g| g.len() + 16)
            + lines.iter().map(|l| l.len() + 16).sum::<usize>()
    }
}

fn bound_of(set: bool) -> Bound {
    if set { Bound::Set } else { Bound::Unset }
}

/// A daemon key's binding as a local config read here says it: unknown
/// when it wasn't read (a remote daemon, a file that can't be read).
fn reference_bound(r: Option<&Reference>, key: &str) -> Bound {
    match r.map(|r| &r.values) {
        Some(Ok(_)) => bound_of(r.and_then(|r| r.get(key)).is_some()),
        _ => Bound::Unknown,
    }
}

/// What the list shows: a section's head, a category's head, a row (its
/// place in the inventory), a section's empty note, or that nothing
/// matches.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Item {
    Head(Section),
    Cat(Section, Cat),
    /// This app's or this session's own category.
    Sub(Section, Sub),
    Row(u16),
    Empty(Section),
    /// Providers or Plugins past their cap: how many, not listed and not
    /// searched (Shady #118 B3).
    Over(Section),
    Nothing,
}

/// An item and its row's rank (0 for the rest).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Entry {
    pub item: Item,
    pub rank: Rank,
    /// The row's place in the find's walk (its hits').
    pub found: u16,
}

const _: () = assert!(size_of::<Entry>() <= 32);

/// A read-only daemon row's value: the local config's (`default` unset;
/// past 256 B, its start and its length, the two within 256 B), `—` for a
/// remote daemon or a config that could not be read.
fn reference_shown(r: Option<&Reference>, key: &str) -> SharedString {
    match r.map(|r| (&r.values, r.get(key))) {
        Some((Ok(_), Some((v, n)))) if n as usize > v.len() => {
            let tail = format!(" … {} bytes", crate::usage::thousands(u64::from(n)));
            let v = v.trim_end_matches('…');
            let mut end = v.len().min(SHOWN_MAX - tail.len());
            while !v.is_char_boundary(end) {
                end -= 1;
            }
            SharedString::from(format!("{}{tail}", &v[..end]))
        }
        Some((Ok(_), v)) => SharedString::from(settings::shown(key, v.map(|(v, _)| v))),
        _ => crate::usage::NONE.into(),
    }
}

/// A group of rows under one head: a section's own (no categories), a
/// TUI category's, or one of this app's or this session's.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Part {
    Whole,
    Cat(Cat),
    Sub(Sub),
}

impl Part {
    fn holds(self, r: &RowState) -> bool {
        match self {
            Part::Whole => true,
            Part::Cat(c) => r.cat == Some(c),
            Part::Sub(s) => r.sub == Some(s),
        }
    }

    fn head(self, s: Section) -> Option<Item> {
        match self {
            Part::Whole => None,
            Part::Cat(c) => Some(Item::Cat(s, c)),
            Part::Sub(x) => Some(Item::Sub(s, x)),
        }
    }
}

/// The best rank found, so far, of each thing a search orders by: each
/// section, each TUI category in each of the two daemon sections, each
/// [`Sub`]. `Rank::MAX`: nothing found.
struct Best {
    sections: [Rank; 7],
    cats: [[Rank; 8]; 2],
    subs: [Rank; 10],
}

impl Best {
    fn part(&self, s: Section, p: Part) -> Rank {
        match p {
            Part::Whole => self.sections[s.ix()],
            Part::Cat(c) => self.cats[usize::from(s == Section::More)][cat_ix(c)],
            Part::Sub(x) => self.subs[x as usize],
        }
    }
}

/// The list's items, for the inventory and the query: each section with
/// found rows (every section, with no query) under its head, its rows
/// under their categories, each group's rows by rank; and what each scope
/// and each category found.
pub(crate) struct Results {
    pub items: Vec<Entry>,
    /// Rows found, per section, listed or not (a scope or More's fold
    /// leaves some out).
    pub counts: [u16; 7],
    /// Settings found per scope tab ([`ScopeTab::ALL`]'s order), whichever
    /// is chosen: the scope bar's counts.
    pub scopes: [u16; 4],
    /// Rows found per TUI category ([`CATS`]' order), Daemon config's and
    /// More's together, and per [`Sub`]: the tree's counts.
    pub cats: [u16; 8],
    pub subs: [u16; 10],
}

impl Default for Results {
    fn default() -> Self {
        Results { items: Vec::with_capacity(MAX_ITEMS), counts: [0; 7], scopes: [0; 4], cats: [0; 8], subs: [0; 10] }
    }
}

impl Results {
    /// [`Results::of_in`] for every scope.
    #[cfg(test)]
    pub(crate) fn of<'h>(&mut self, inv: &Inventory, search: &mut Search, more_open: bool, help: impl Fn(&RowState) -> Option<&'h str>) {
        self.of_in(inv, search, more_open, ScopeTab::All, help)
    }

    /// The inventory walked through `search` (again when its end says so),
    /// into the list's items for `scope`, in place. `help(i)`: row `i`'s
    /// help when it isn't its own (a plugin's description, read where it
    /// is). More's rows are folded under its head unless `more_open` or a
    /// query is on, as today's page folds them. Searching, the sections go
    /// by their best row, and so do the categories in each (a tie keeps the
    /// page's order).
    pub(crate) fn of_in<'h>(
        &mut self,
        inv: &Inventory,
        search: &mut Search,
        more_open: bool,
        scope: ScopeTab,
        help: impl Fn(&RowState) -> Option<&'h str>,
    ) {
        let mut found: [Option<Found>; MAX_ROWS] = [None; MAX_ROWS];
        let mut walk = |search: &mut Search| {
            search.begin();
            for (i, r) in inv.rows.iter().enumerate() {
                found[i] = take(search, r, help(r));
            }
            search.end()
        };
        if walk(search) {
            walk(search);
        }
        // The filters (PLAN §1.7, PR 8), and the words: and.
        let f = search.query().filter();
        for (r, found) in inv.rows.iter().zip(found.iter_mut()) {
            if (f.changed && !r.changed()) || (f.waiting && !r.waits()) {
                *found = None;
            }
        }
        let on = !search.query().is_blank();
        self.items.clear();
        (self.counts, self.scopes, self.cats, self.subs) = ([0; 7], [0; 4], [0; 8], [0; 10]);
        let mut best = Best { sections: [Rank::MAX; 7], cats: [[Rank::MAX; 8]; 2], subs: [Rank::MAX; 10] };
        for (r, f) in inv.rows.iter().zip(&found).filter_map(|(r, f)| f.map(|f| (r, f))) {
            let s = r.section.ix();
            self.counts[s] += 1;
            best.sections[s] = best.sections[s].min(f.rank);
            for (n, t) in self.scopes.iter_mut().zip(ScopeTab::ALL) {
                *n += u16::from(t.counts(r));
            }
            if let Some(c) = r.cat {
                self.cats[cat_ix(c)] += 1;
                let b = &mut best.cats[usize::from(r.section == Section::More)][cat_ix(c)];
                *b = (*b).min(f.rank);
            }
            if let Some(x) = r.sub {
                self.subs[x as usize] += 1;
                best.subs[x as usize] = best.subs[x as usize].min(f.rank);
            }
        }
        let mut order = [Section::Connection; 7];
        let n = scope.sections().len();
        order[..n].copy_from_slice(scope.sections());
        if on {
            order[..n].sort_by_key(|s| best.sections[s.ix()]);
        }
        for &s in &order[..n] {
            let start = self.items.len();
            self.items.push(Entry { item: Item::Head(s), rank: 0, found: 0 });
            if s == Section::More && !on && !more_open {
                continue;
            }
            let mut parts = [Part::Whole; 10];
            let k = match s {
                Section::Config | Section::More => {
                    for (p, c) in parts.iter_mut().zip(CATS) {
                        *p = Part::Cat(c);
                    }
                    CATS.len()
                }
                Section::App => {
                    for (p, x) in parts.iter_mut().zip(Sub::APP) {
                        *p = Part::Sub(x);
                    }
                    Sub::APP.len()
                }
                Section::Session => {
                    for (p, x) in parts.iter_mut().zip(Sub::SESSION) {
                        *p = Part::Sub(x);
                    }
                    Sub::SESSION.len()
                }
                _ => 1,
            };
            if on {
                parts[..k].sort_by_key(|&p| best.part(s, p));
            }
            let mut any = 0;
            for &part in &parts[..k] {
                let from = self.items.len();
                if let Some(h) = part.head(s) {
                    self.items.push(Entry { item: h, rank: 0, found: 0 });
                }
                let first = self.items.len();
                for (i, _) in inv.rows.iter().enumerate().filter(|(_, r)| r.section == s && part.holds(r)) {
                    if let Some(f) = found[i] {
                        self.items.push(Entry { item: Item::Row(i as u16), rank: f.rank, found: f.row });
                    }
                }
                self.items[first..].sort_by_key(|e| e.rank);
                if self.items.len() == first {
                    self.items.truncate(from);
                } else {
                    any += self.items.len() - first;
                }
            }
            // Past the cap, said under a query too: a find covers the rows,
            // never what isn't one.
            let over = inv.over_in(s) > 0;
            if any == 0 && on && !over {
                self.items.truncate(start);
            } else if any == 0 && !on {
                self.items.push(Entry { item: Item::Empty(s), rank: 0, found: 0 });
            }
            if over {
                self.items.push(Entry { item: Item::Over(s), rank: 0, found: 0 });
            }
        }
        if on && self.items.is_empty() {
            self.items.push(Entry { item: Item::Nothing, rank: 0, found: 0 });
        }
        debug_assert!(self.items.len() <= MAX_ITEMS);
    }

    /// The head item of section `s`.
    #[cfg(test)]
    pub(crate) fn head(&self, s: Section) -> Option<usize> {
        self.items.iter().position(|e| e.item == Item::Head(s))
    }

    /// Where the tree's entry `n` jumps the list: its first head (a
    /// category's first: Daemon config's, else More's). None: not listed
    /// (More folded holds it, or the scope or the query left it out).
    pub(crate) fn target(&self, n: Node) -> Option<usize> {
        self.items.iter().position(|e| match (n, e.item) {
            (Node::Section(s), Item::Head(h)) => s == h,
            (Node::Cat(c), Item::Cat(_, x)) => c == x,
            (Node::Sub(x), Item::Sub(_, y)) => x == y,
            _ => false,
        })
    }

    /// The tree's entry for item `ix`: the last head at or above it.
    pub(crate) fn node_at(&self, ix: usize) -> Option<Node> {
        self.items.get(..=ix.min(self.items.len().checked_sub(1)?))?.iter().rev().find_map(|e| match e.item {
            Item::Head(Section::More) => Some(Node::Section(Section::Config)),
            Item::Head(s) => Some(Node::Section(s)),
            Item::Cat(_, c) => Some(Node::Cat(c)),
            Item::Sub(_, x) => Some(Node::Sub(x)),
            _ => None,
        })
    }

    /// The heads' items (sections' and categories'), in order.
    pub(crate) fn heads(&self) -> impl Iterator<Item = usize> + '_ {
        self.items.iter().enumerate().filter(|(_, e)| matches!(e.item, Item::Head(_) | Item::Cat(..) | Item::Sub(..))).map(|(i, _)| i)
    }

    #[cfg(test)]
    pub(crate) fn retained(&self) -> usize {
        let Results { items, counts: _, scopes: _, cats: _, subs: _ } = self;
        size_of::<Self>() + items.capacity() * size_of::<Entry>()
    }
}

/// An entry of the tree (PLAN §1.4): a section's group (Daemon config is
/// Config's and More's), or a category in one.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Node {
    Section(Section),
    Sub(Sub),
    Cat(Cat),
}

impl Node {
    /// Its group's section.
    pub(crate) fn group(self) -> Section {
        match self {
            Node::Section(s) => s,
            Node::Sub(x) if Sub::SESSION.contains(&x) => Section::Session,
            Node::Sub(_) => Section::App,
            Node::Cat(_) => Section::Config,
        }
    }

    /// What it says: `This app`, `This app › Look`, `Daemon config ›
    /// Context & cache`, `Connection › Providers` (the Connection group's
    /// own sections, PLAN §1.4).
    pub(crate) fn words(self) -> String {
        match self {
            Node::Section(s @ (Section::Providers | Section::Plugins)) => format!("{} › {}", Section::Connection.label(), s.label()),
            Node::Section(s) => s.label().to_string(),
            Node::Sub(x) => format!("{} › {}", self.group().label(), x.label()),
            Node::Cat(c) => format!("{} › {}", Section::Config.label(), c.label()),
        }
    }

    /// The narrow crumb menu's words (PLAN §1.2): its scope's, then its
    /// category's (`Daemon › Context & cache`).
    pub(crate) fn crumb(self) -> String {
        let scope = match self.group() {
            Section::App => "App",
            Section::Session => "Session",
            Section::Config | Section::More => "Daemon",
            s => s.label(),
        };
        match self {
            Node::Section(_) => scope.to_string(),
            Node::Sub(x) => format!("{scope} › {}", x.label()),
            Node::Cat(c) => format!("{scope} › {}", c.label()),
        }
    }
}

/// The tree's entries (PLAN §1.4): each group the scope lists, where its
/// first section is in the list (More's rows are Daemon config's), and
/// under each its categories: This app's and This session's, Daemon
/// config's TUI categories, and under Connection Providers and Plugins.
/// Each with what it holds (searching: what it found) and its depth.
pub(crate) const TREE_MAX: usize = 6 + 6 + 4 + 8;

#[derive(Clone, Copy, Debug)]
pub(crate) struct Tree {
    pub entries: [(Node, u16, u8); TREE_MAX],
    pub n: usize,
}

impl Tree {
    pub(crate) fn of(r: &Results, scope: ScopeTab) -> Tree {
        let mut t = Tree { entries: [(Node::Section(Section::Connection), 0, 0); TREE_MAX], n: 0 };
        let mut push = |node: Node, count: u16, depth: u8| {
            t.entries[t.n] = (node, count, depth);
            t.n += 1;
        };
        for &s in scope.sections() {
            match s {
                Section::More => {}
                Section::Config => {
                    push(Node::Section(s), r.counts[s.ix()] + r.counts[Section::More.ix()], 0);
                    for c in CATS {
                        push(Node::Cat(c), r.cats[cat_ix(c)], 1);
                    }
                }
                Section::App | Section::Session => {
                    push(Node::Section(s), r.counts[s.ix()], 0);
                    for &x in if s == Section::App { &Sub::APP[..] } else { &Sub::SESSION[..] } {
                        push(Node::Sub(x), r.subs[x as usize], 1);
                    }
                }
                Section::Connection => {
                    push(Node::Section(s), r.counts[s.ix()], 0);
                    for c in [Section::Providers, Section::Plugins] {
                        if scope.sections().contains(&c) {
                            push(Node::Section(c), r.counts[c.ix()], 1);
                        }
                    }
                }
                Section::Providers | Section::Plugins => {}
            }
        }
        t
    }

    pub(crate) fn entries(&self) -> &[(Node, u16, u8)] {
        &self.entries[..self.n]
    }
}

/// Row `r` to the find: its own strings, `'static` (known by where they
/// are), or a fact's, a provider's or a plugin's (known by what they say).
fn take(search: &mut Search, r: &RowState, help: Option<&str>) -> Option<Found> {
    match r.id.scope {
        Scope::Info => {
            // A cut name is found by what it kept, not by its `…` (a hit's
            // place in it is the same).
            let name = if r.name.is_some() { r.label().strip_suffix('…').unwrap_or(r.label()) } else { r.label() };
            let f = Fields { help: help.unwrap_or(""), label_cut: r.name_cut, ..Fields::fact(name, &r.shown) };
            search.take_made(&f)
        }
        Scope::Session if r.id.ix == 10 => {
            // Keep-warm: found by its own words, else (unlit) by the config
            // key's it shows. Both are taken, whatever is found: a walk
            // takes the same rows.
            let own = search.take(&Fields::new(r.label, r.key, r.help));
            let by_key = settings::def("cache_keepwarm").and_then(|d| search.take_unlit(&Fields::new(d.label, d.key, d.help)));
            own.or(by_key)
        }
        _ => search.take(&Fields::new(r.label, r.key, r.help)),
    }
}

/// The crumb pinned over the list: the head item it repeats, and its top,
/// in px from the list's top (negative: pushed partly out).
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Pin {
    pub item: usize,
    pub y: f32,
}

/// The head to pin over the list (PLAN §3.5). `heads`: the head items, in
/// order; `top`: the list's top item; `at(i)`: item `i`'s top in px from
/// the list's top, if the list laid it out; `pin`: where the crumb sits;
/// `h`: its height.
/// - The last head at or above the top, once it would sit above `pin`
///   (none while it is at `pin` or below: the head shows itself).
/// - The next head pushes it up by exactly the overlap; gone once it is
///   pushed wholly out.
pub(crate) fn place_head(heads: &[usize], top: usize, at: impl Fn(usize) -> Option<f32>, pin: f32, h: f32) -> Option<Pin> {
    let k = heads.partition_point(|&i| i <= top).checked_sub(1)?;
    let head = heads[k];
    // Above the top item, a head is above the list; the top item's own top
    // is where the list laid it.
    let natural = if head == top { at(head)? } else { f32::NEG_INFINITY };
    if natural >= pin {
        return None;
    }
    let y = heads.get(k + 1).and_then(|&n| at(n)).map_or(pin, |n| pin.min(n - h));
    (y + h > 0.).then_some(Pin { item: head, y })
}

#[cfg(test)]
#[path = "settings_rows_tests.rs"]
mod tests;
