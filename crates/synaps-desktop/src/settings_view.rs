//! The Settings view (settings-overhaul PLAN v3.2 §1.5, §1.6, §3.1, §3.5,
//! §3.6; PRs 6 and 7): a head (the title, the find, the scope bar), the
//! tree, then a `list` of today's seven groups as sections, each row in it
//! built only while the list shows it. APP rows save to this
//! machine's `settings.json`; DAEMON CONFIG rows go through synaps-dash's
//! `POST /api/config` only when [`crate::views::DashUi::config_gate`] proves
//! the daemon and its dash are this machine's; everything else is shown
//! read-only with its value and the reason, never as a disabled control.
//!
//! - **Rows** are plain data ([`crate::settings_rows`]), built when a value
//!   changes, never because the page draws (a scroll, a glow, a resize).
//! - **The open row** (a click on a row's label or help, or a value
//!   button): its full help, its choices as wrapping segments, the theme
//!   and accent door, full read-only reasons, the system prompt's body.
//! - **The sticky crumb** pins the section and category at the list's top
//!   over it, placed after the list's layout ([`crate::sticky::layer`]).
//! - **The scope bar** narrows the list to a scope's rows (typing widens it
//!   to All again); its underline springs to the tab chosen.
//! - **The tree** (a pane of 880 px and more; narrower, the scope bar's
//!   crumb menu): each group and category with its count, a jump to it,
//!   and a bar on the category at the list's top, all on [`ListState`].
//! - **Three forms** by the pane's width (PLAN §1.2), and a compact head
//!   under 760 px of height.
//!
//! It draws in a cached pane ([`crate::views::ViewPane`]). Its state is
//! [`SettingsView`], dropped when the tab closes.

use std::cell::{Cell, RefCell};
use std::mem::size_of;
use std::path::Path;
use std::rc::Rc;

use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::app::{AppView, display, mono};
use crate::dash::Fail;
use crate::fonts;
use crate::fonts::TextPx as _;
use crate::model::ConnState;
use crate::rail::State;
use crate::settings;
use crate::settings_editor::Field;
use crate::settings_find::{self as find, Hit, Query, Search};
use crate::settings_rows::{
    Inventory, Item, Lock, MAX_ITEMS, Node, Pin, Reference, Results, RowId, RowState, Scope, ScopeTab, Section, SessionSource, Slot,
    Sources, Tree,
};
use crate::settings_saved::{AppKey, AppValue, SettingsWriter};
use crate::theme::{self, Palette};
use crate::usage::Range;
use crate::views::{Answer, ViewCx};

/// A field's width, and a row's control's column at its narrowest.
pub(crate) const CONTROL: f32 = 240.;
/// The sticky crumb's band, and a category's head (a tree jump puts the
/// head where the band goes, its rows under it).
const BAND: f32 = 36.;
/// A tree entry's height.
const ENTRY: f32 = 28.;
/// A row's least height.
const ROW_MIN: f32 = 56.;
/// The sticky band pins only over a list `h` px tall that shows a row's
/// least height under it. Shorter (the shortest legal pane: 58 px of list
/// at 320 × 240), it would leave 22 px of a 28 px field (Shady #151 R1
/// 11a-02); the head's crumb menu, or the tree, says where the list is.
fn band_pins(h: f32) -> bool {
    h >= BAND + ROW_MIN
}

/// Exact colour…'s reveal: how many frames it may take ([`SettingsView::reveal_field`]).
pub(crate) const REVEAL_PASSES: u8 = 6;

#[cfg(test)]
thread_local! {
    static REVEAL_MISSED: Cell<u32> = const { Cell::new(0) };
}

/// Tests: the frames Exact colour…'s reveal found its field not laid out,
/// on this thread (a GPUI test's).
#[cfg(test)]
pub(crate) fn reveal_missed() -> u32 {
    REVEAL_MISSED.get()
}
/// What the list lays out past its viewport, each way.
pub(crate) const OVERDRAW: f32 = 120.;

/// The segmented control's bar: its x and width springs, and where the
/// control was laid out (each a key space of its own).
pub(crate) const SEG_X: u64 = 0x7AE0 << 48;
pub(crate) const SEG_W: u64 = 0x7AE1 << 48;
pub(crate) const SEG_AT: u64 = 0x7AE2 << 48;
/// The scope tabs' underline: its x and width springs, and where each tab
/// was laid out (PLAN §3.5: the segmented recipe, in key spaces of its
/// own).
const SCOPE_X: u64 = 0x7AE3 << 48;
const SCOPE_W: u64 = 0x7AE4 << 48;
const SCOPE_AT: u64 = 0x7AE5 << 48;
/// The tree's in-view bar: its y and height springs, and where each entry
/// was laid out; and the list's glide to a category (its offset).
const TREE_Y: u64 = 0x7AE6 << 48;
const TREE_H: u64 = 0x7AE7 << 48;
const TREE_AT: u64 = 0x7AE8 << 48;
const GLIDE: u64 = 0x7AE9 << 48;

/// The accent's hex field refuses what isn't a colour, under its row.
const ACCENT_REFUSED: &str = "not a colour: use #RRGGBB";

/// This app's row of `k`.
fn app_row(k: AppKey) -> RowId {
    RowId::new(Scope::App, AppKey::ALL.iter().position(|x| *x == k).unwrap_or_default() as u8)
}

/// A cell of Theme's grid, by what choosing it does, never by a name (a
/// theme may be named `follow`, Shady #151 R2-01): Follow the Synaps
/// config, one of the 20 (its index), or the theme bound now, none of them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ThemeCell {
    Follow,
    Named(usize),
    Kept,
}

/// Theme's grid (PR 11a): two columns, each at most this wide.
const GRID_CELL: f32 = 220.;
/// Follow's words in the grid, whole in its tooltip.
const FOLLOW_WORDS: &str = "Follow the Synaps config";

/// A write's words (a value on its way, or the refusal) are cut past this.
pub(crate) const WRITE_MAX: usize = 256;

/// A config write on its way, or refused (the dash's message): at most
/// 256 B each ([`WRITE_MAX`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Write {
    Sending(Box<str>),
    Refused(Box<str>),
}

const _: () = assert!(size_of::<Option<Write>>() == 24);

impl Write {
    pub(crate) fn sending(v: &str) -> Write {
        Write::Sending(crate::settings_rows::capped(v, WRITE_MAX).as_ref().into())
    }

    pub(crate) fn refused(why: &str) -> Write {
        Write::Refused(crate::settings_rows::capped(why, WRITE_MAX).as_ref().into())
    }

    #[cfg(test)]
    fn text(&self) -> &str {
        match self {
            Write::Sending(s) | Write::Refused(s) => s,
        }
    }
}

/// The writes' slots: the 22 daemon keys synaps-dash writes, then the
/// app keys.
pub(crate) const WRITES: usize = 22 + crate::settings_saved::APP_KEYS;

/// Sends in flight and refusals, a slot per writable key.
#[derive(Debug)]
pub(crate) struct Writes([Option<Write>; WRITES]);

impl Default for Writes {
    fn default() -> Self {
        Writes(std::array::from_fn(|_| None))
    }
}

impl Writes {
    fn slot(key: &str) -> Option<usize> {
        let daemon = settings::CONFIG_GROUPS.iter().flat_map(|(_, k)| k.iter()).position(|k| *k == key);
        daemon.or_else(|| AppKey::ALL.iter().position(|k| k.key() == key).map(|i| 22 + i))
    }

    pub(crate) fn get(&self, key: &str) -> Option<&Write> {
        self.0[Self::slot(key)?].as_ref()
    }

    pub(crate) fn insert(&mut self, key: &str, w: Write) {
        if let Some(i) = Self::slot(key) {
            self.0[i] = Some(w);
        }
    }

    pub(crate) fn remove(&mut self, key: &str) {
        if let Some(i) = Self::slot(key) {
            self.0[i] = None;
        }
    }

    /// The value on its way for `key`.
    pub(crate) fn sending(&self, key: &str) -> Option<&str> {
        match self.get(key)? {
            Write::Sending(v) => Some(v),
            Write::Refused(_) => None,
        }
    }

    /// Bytes held: the slots and each payload (PLAN §3.6 Part 1).
    #[cfg(test)]
    pub(crate) fn retained(&self) -> usize {
        size_of::<Self>() + self.0.iter().flatten().map(|w| w.text().len()).sum::<usize>()
    }
}

/// The new keys of `settings.json` (THIS APP).
#[derive(Clone, Debug, Default)]
pub(crate) struct AppSettings {
    /// Names a remote daemon in headers (`Welcome` carries no host name).
    pub daemon_label: Option<String>,
    /// A remote daemon's dash (a loopback forward). A token pasted with it
    /// is kept for this run only; it is saved without one.
    pub dash_url: Option<String>,
    pub usage_range: Range,
    pub usage_host: Option<String>,
    /// Split panes (`panes.split`), as this run launched with them: on by
    /// default since split panes step 6; `"panes.split": false` in the file
    /// turns them off, and `SYNAPS_DESK_SPLIT=0` (or `=1`) for a run. Off,
    /// the window is one pane, as before them. (The tests' views start off,
    /// `Default`, or on with the `split-on-tests` feature: Shady #59 M1.)
    pub split: bool,
    /// Split panes as chosen here: what the writer saves to `panes.split`
    /// (a save not landed yet, or one that failed, included).
    pub split_chosen: bool,
    /// What `panes.split` says in the file (on when unset), as read at
    /// launch or written by a save that landed: the next launch's, unless
    /// the variable is set (PLAN §2.1). Only this is evidence of the next
    /// launch (Shady #118 B1): a choice isn't, until it's saved.
    pub split_file: bool,
    /// Where the model picker's favourites and logins come from
    /// (`pickers.source`, [`crate::model_list::Source`]).
    pub pickers: crate::model_list::Source,
    /// No OS notification for a waiting agent card (`notify.cards`: `false`
    /// or `"off"`; [`crate::presence`]). Unset: they notify.
    pub quiet: bool,
}

impl AppSettings {
    pub fn load(path: Option<&Path>) -> Self {
        let get = |k: &str| path.and_then(|p| theme::load_str(p, k));
        let split_file = path.is_none_or(theme::load_split);
        AppSettings {
            daemon_label: get("daemon_label"),
            dash_url: get("dash_url"),
            usage_range: get("usage_range").and_then(|r| Range::parse(&r)).unwrap_or_default(),
            usage_host: get("usage_host").filter(|h| h != "all"),
            split: split_env().unwrap_or(split_file),
            split_chosen: split_file,
            split_file,
            pickers: crate::model_list::Source::parse(path.and_then(|p| theme::load_value(p, crate::model_list::SETTING)).as_ref()),
            quiet: crate::presence::quiet(path.and_then(|p| theme::load_value(p, NOTIFY)).as_ref()),
        }
    }
}

/// The settings file's key for the cards' OS notifications.
pub(crate) const NOTIFY: &str = "notify.cards";

/// `SYNAPS_DESK_SPLIT=1` or `=0`: split panes on or off for this run,
/// whatever the file says; unset (or anything else): the file's.
pub fn split_env() -> Option<bool> {
    match std::env::var("SYNAPS_DESK_SPLIT").as_deref() {
        Ok("1") => Some(true),
        Ok("0") => Some(false),
        _ => None,
    }
}

/// What the shared edit field is editing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Edit {
    Config(&'static str),
    DaemonLabel,
    DashUrl,
    /// The accent's hex field, in its open row (PR 11a).
    Accent,
}

/// What a click on a choice sets.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Pick {
    Config(&'static str),
    TextSize,
    Motion,
    Rail,
    Right,
    /// Split panes (`panes.split`), for the next launch.
    Split,
    /// The cards' OS notifications: on or off (D3).
    Notify,
    /// The cards' remembered choices: on or off (D4, [`crate::recall`]).
    Remember,
    /// The spinner style ([`crate::spinner`]): applied to every window at once.
    Spinner,
    /// The top bar's clock ([`crate::clock`]): every window's at once.
    Clock,
    Range,
    Host,
}

/// A usage host longer than this isn't offered (the writer's bound, PLAN
/// §3.6 Part 2).
pub(crate) const HOST_MAX: usize = 256;

/// Settings' state while its tab is open (PLAN §3.6 Part 1): the rows, the
/// list's items and the list, the find, the open row, the writes and the
/// local config. Dropped when the tab closes, so it holds nothing then.
pub(crate) struct SettingsView {
    pub(crate) inv: Inventory,
    pub(crate) results: Results,
    pub(crate) list: ListState,
    /// The find: its query, and what each row was found as, with its hits
    /// (settings_find.rs). A row is matched when the query or its strings
    /// change; a draw reads what was found.
    pub(crate) search: Search,
    /// The open row.
    pub(crate) open: Option<Slot>,
    pub(crate) writes: Writes,
    /// A local daemon's config (REFERENCE values), read off the UI thread
    /// when Settings opens (`Err`: it could not be read; its rows show `—`).
    pub(crate) reference: Option<Reference>,
    /// What the rows were built at: the stamp ([`SettingsUi::stamp`]),
    /// More's fold and what they read of the rest of the app
    /// ([`AppView::view_inputs`]); and the query the list's items are for.
    built: Option<(u64, bool, u64, ScopeTab)>,
    query: Query,
    /// The scope chosen (PLAN §1.3), and the one the list's items are for.
    pub(crate) scope: ScopeTab,
    listed: ScopeTab,
    /// The narrow crumb menu is open, and where its button was last laid
    /// out (in the window): a press there is the button's.
    pub(crate) menu: bool,
    menu_at: Rc<Cell<Option<Bounds<Pixels>>>>,
    /// A tree jump gliding (Full): the item it lands on, and the list's
    /// top as this glide last set it (the wheel moved it since: it stops).
    glide: Option<(usize, ListOffset)>,
    /// The room after the list's last item (px, [`SettingsView::room`]),
    /// and the jump it is held for: the item it landed at the top.
    pub(crate) room: Cell<f32>,
    landing: Option<usize>,
    /// What of the room the view showed as the list last laid out while a
    /// jump glides (px, [`SettingsView::room_shown`]): what a jump stopped
    /// on its way leaves of it ([`AppView::glide_step`]).
    shown: Cell<f32>,
    /// The room's item while a jump holds it (`usize::MAX`: none), as the
    /// list's readiness asks ([`SettingsView::hold_room`]).
    held: Rc<Cell<usize>>,
    /// The height the list gives an item it hasn't drawn (px), and the
    /// width it last gave it at ([`guess`]).
    hint: Cell<(f32, f32)>,
    /// A row's guess in the form last drawn ([`Geo::row_guess`]).
    row: Cell<f32>,
    /// Exact colour…'s reveal ([`SettingsView::reveal_field`]): the
    /// passes left (0: none), the row's item, whether a frame of its drew
    /// no field (the field's focus lost with it), and where the field being
    /// edited was laid out in this frame (its own prepaint sets it).
    reveal: Cell<u8>,
    reveal_row: Cell<usize>,
    reveal_lost: Cell<bool>,
    pub(crate) field_at: Cell<Option<Bounds<Pixels>>>,
    /// Tests: each row's help as it was last drawn, its text and its hit
    /// runs, by key; kept once a test asks (`Some`).
    #[cfg(test)]
    pub(crate) helps: RefCell<Option<std::collections::HashMap<&'static str, DrawnHelp>>>,
}

/// Tests: a row's help as drawn: the text it was handed (its selector's),
/// what its line shows of that, and that's hit runs.
#[cfg(test)]
pub(crate) type DrawnHelp = (String, String, Vec<std::ops::Range<usize>>);

/// Tests: a closed row's line of `help` for `hits` (a line of `fit`
/// characters, before its cut at the line's width), and its hit runs.
#[cfg(test)]
pub(crate) fn closed_help_runs(help: &str, hits: &[Hit], fit: usize) -> (String, Vec<std::ops::Range<usize>>) {
    let (text, runs) = closed_help(help, hits, fit);
    (text.to_string(), runs.iter().collect())
}

#[cfg(test)]
impl SettingsView {
    /// Tests: the height the list gives a row it hasn't drawn.
    pub(crate) fn row_guess(&self) -> f32 {
        self.row.get()
    }

    /// Tests: a jump's state as the list last laid out: gliding, its
    /// landing held, and the room held (not "ready", [`SettingsView::hold_room`]).
    pub(crate) fn jump_state(&self) -> (bool, bool, bool) {
        (self.glide.is_some(), self.landing.is_some(), self.held.get() != usize::MAX)
    }
}

/// An item's height before the list draws it (Shady #118 A2): the list's
/// length, so the scrollbar's extent and the wheel's reach, is the whole
/// page's from its first frame, never the part drawn so far. GPUI's list
/// counts an item it hasn't measured at its hint, or 0 without one
/// (gpui-pre 0.3.12 `list.rs:1680–1693`); its scroll's end and the bar's
/// drag read that length (`:1390–1403`, `:848–854`). Its one hint for all
/// the items it hasn't drawn (`with_uniform_item_height`, `:347`; nothing
/// measures them, no `measure_all`) is this page's mean, so the length is
/// about right before the rows are seen and exact as they are. A guess
/// leans long: a drag to the end lands past it and the list draws its end.
/// A row's is its form's ([`Geo::row_guess`]).
fn guess(item: Item, row: f32) -> f32 {
    match item {
        Item::Head(_) => 96.,
        Item::Cat(..) | Item::Sub(..) => BAND,
        Item::Row(_) => row,
        Item::Empty(_) | Item::Over(_) => 36.,
        Item::Nothing => 60.,
    }
}

/// `r`'s items' mean [`guess`], a row's `row`.
fn mean(r: &Results, row: f32) -> f32 {
    r.items.iter().map(|e| guess(e.item, row)).sum::<f32>() / r.items.len().max(1) as f32
}

impl SettingsView {
    fn new() -> SettingsView {
        let list = ListState::new(0, ListAlignment::Top, px(OVERDRAW));
        let held = Rc::new(Cell::new(usize::MAX));
        let room = held.clone();
        list.set_item_measurement_readiness(move |ix, _| ix != room.get());
        SettingsView {
            inv: Inventory::default(),
            results: Results::default(),
            list,
            search: Search::default(),
            open: None,
            writes: Writes::default(),
            reference: None,
            built: None,
            query: Query::EMPTY,
            scope: ScopeTab::All,
            listed: ScopeTab::All,
            menu: false,
            menu_at: Rc::default(),
            glide: None,
            room: Cell::new(0.),
            landing: None,
            shown: Cell::new(0.),
            held,
            hint: Cell::new((0., f32::NAN)),
            row: Cell::new(88.),
            reveal: Cell::new(0),
            reveal_row: Cell::new(usize::MAX),
            reveal_lost: Cell::new(false),
            field_at: Cell::new(None),
            #[cfg(test)]
            helps: RefCell::default(),
        }
    }

    /// Every item the list hasn't measured gets the page's [`guess`]: as
    /// the items change, and when the list's width changed (GPUI drops
    /// every measure and hint then, `list.rs:1571–1582`, as at its first
    /// layout). `width`: the list's, as laid out (`None`: as the items
    /// changed).
    fn hint(&self, width: Option<f32>) {
        let (mut h, at) = self.hint.get();
        if let Some(w) = width {
            if w == at {
                return;
            }
            // A new width: a new form, maybe, and its rows' guess.
            h = self.mean();
            self.hint.set((h, w));
        }
        if h > 0. {
            self.list.clone().with_uniform_item_height(px(h));
        }
    }

    /// The room after the list's last item: what lets a jump put a short
    /// last category's head at the top (Shady #122 P2-2). GPUI lays a list
    /// out from its top item down, and when what follows the top doesn't
    /// fill the view it walks back up and moves the top there (gpui-pre
    /// 0.3.12 `list.rs:1133–1188`): a jump near the end would land on an
    /// earlier row. The room is the list's last item, so the bar's extent,
    /// the wheel's reach and the list's offset all count it. A jump sets it
    /// a view's height (nothing it follows is measured yet), and once both
    /// are laid out what the head at the top needs, exactly; the list moved
    /// off the landing, it shrinks to what is on screen of it, never more,
    /// and none once it is off the view: the wheel never uncovers more of
    /// it, and the list's own end comes back. A jump stopped on its way
    /// leaves no more of it than its last frame showed. Its height set
    /// anew: the item measured again.
    fn set_room(&self, h: f32) {
        let n = self.results.items.len();
        if (h - self.room.get()).abs() < 0.01 || self.list.item_count() != n + 1 {
            return;
        }
        self.room.set(h);
        self.list.splice(n..n + 1, 1);
    }

    /// While a jump holds its landing (gliding there, or landed), the room
    /// is never a measurement the list may act on (Shady #122 R2-P2-1): it
    /// is the list's one item not "ready" (gpui-pre 0.3.12 `list.rs:650`,
    /// `:951`), and a layout with an item not ready never walks the list's
    /// top back up (`:1136`, its test `:2249`). So what changes the list's
    /// layout and isn't the user moving it (a new width, which drops every
    /// measure, `:1562–1583`; a taller view; a row opened or closed) keeps
    /// the head at the top, the room what the last layout made it until
    /// [`SettingsView::room_after_layout`] makes it what this one needs.
    /// The wheel or the bar moving the list ends the landing, landed or on
    /// its way ([`AppView::glide_step`]), and a change of items one on its
    /// way, before the next layout: the room is a measurement again. Set
    /// as the pane draws, before its list's layout.
    fn hold_room(&self) {
        let n = self.results.items.len();
        self.held.set(if self.landing.is_some() { n } else { usize::MAX });
    }

    /// The room after a layout ([`SettingsView::set_room`]): `true` when
    /// it changed, for a frame that lays it out again. Read before
    /// [`SettingsView::hint`] drops this layout's measures (a new width).
    fn room_after_layout(&self) -> bool {
        let n = self.results.items.len();
        let was = self.room.get();
        let view = self.list.viewport_bounds();
        let want = match self.landing {
            // On its way: a view's height, as the jump set it; what of it
            // the view shows kept, for a stop on the way.
            Some(_) if self.glide.is_some() => {
                self.shown.set(self.room_shown());
                was
            }
            // Landed: what its head at the top needs, a quarter pixel spare
            // (a layout's rounding never walks it). The room held isn't
            // measured ([`SettingsView::hold_room`]): where the list's
            // items end is its last one's bottom.
            Some(t) => match (self.list.bounds_for_item(t), n.checked_sub(1).and_then(|l| self.list.bounds_for_item(l))) {
                (Some(top), Some(last)) => {
                    let need = f32::from(view.size.height - (last.bottom() - top.top()));
                    if need > 0. { need + 0.25 } else { 0. }
                }
                // The list laid out from its head, its last item past the
                // view and the overdraw: what follows the head fills it.
                (Some(_), None) => 0.,
                // The head not laid out: the list was moved off it (the
                // landing ends as the pane draws next).
                (None, _) => was,
            },
            None => match self.list.bounds_for_item(n) {
                Some(e) => was.min(f32::from(view.bottom() - e.top()).max(0.)),
                None => 0.,
            },
        };
        let changed = (want - was).abs() >= 0.01;
        self.set_room(want);
        changed
    }

    /// Exact colour…'s reveal (Shady #151 R1 11a-02), after the list's
    /// layout: the field being edited, laid out in this frame, scrolled to
    /// as little as shows it whole in the list's view under the band (as
    /// the Ledger's [`crate::usage::reveal`], #147 Round 3). GPUI's own
    /// autoscroll for a newly focused input knows nothing of the band: it
    /// can leave the field under it (a tall row closing above Accent, in a
    /// short window). Its row not laid out, the row brought in from this
    /// layout first (Shady #151 R3-01). A few passes at most, each in a
    /// frame of its own. Says whether the list moved, to be drawn again,
    /// and whether the field, laid out after a frame that drew none, is to
    /// be focused again: an input a frame doesn't draw loses its focus to
    /// the app's (`app.rs`' focus-lost fallback).
    fn reveal_field(&self) -> (bool, bool) {
        let left = self.reveal.get();
        if left == 0 {
            return (false, false);
        }
        self.reveal.set(left - 1);
        let view = self.list.viewport_bounds();
        // Not laid out: the row past this layout's view and overdraw. Its
        // handler's scroll was reckoned in the view the list last laid out,
        // which needn't be this one: Settings hidden behind another tab
        // while the window was resized lays out at the new size only now
        // (Shady #151 R3-01). The row brought in from this layout, its
        // field measured in the next.
        let Some(at) = self.field_at.take() else {
            #[cfg(test)]
            REVEAL_MISSED.set(REVEAL_MISSED.get() + 1);
            self.reveal_lost.set(true);
            let ix = self.reveal_row.get();
            if ix < self.list.item_count() {
                self.list.scroll_to_reveal_item(ix);
            }
            return (left > 1, false);
        };
        let refocus = self.reveal_lost.replace(false);
        // From the view's top, under the band (where it pins), and its
        // height there.
        let band = if band_pins(f32::from(view.size.height)) { BAND } else { 0. };
        let top = f32::from(at.top() - view.top()) - band;
        let bottom = f32::from(at.bottom() - view.top()) - band;
        let room = f32::from(view.size.height) - band;
        let by = if top < 0. { top } else { (bottom - room).max(0.).min(top) };
        if by.abs() < 0.5 {
            self.reveal.set(0);
            return (false, refocus);
        }
        self.list.scroll_by(px(by));
        (true, refocus)
    }

    /// A jump stopped on its way (the wheel, the bar, its items changed):
    /// it ends there, in the frame that draws the stop, before the list's
    /// layout (Shady #122 R3-P2-1). Its landing with it, so the room is a
    /// measurement again ([`SettingsView::hold_room`]); and of the view's
    /// height the jump gave the room, no more than its last frame showed
    /// (none, if none): nothing on the view moves, and the list's end,
    /// asked for, is its rows, never a view of room. From there it only
    /// shrinks, as after a landing.
    fn stop(&mut self) {
        (self.glide, self.landing) = (None, None);
        self.set_room(self.room.get().min(self.shown.get()));
    }

    /// What of the room the list's view shows as it last laid out (px):
    /// the view under its last item, as much as the room is; none when
    /// that item isn't laid out (past the view's foot, or a view of room:
    /// stopped there, the list's end is its rows again). Held, the room is
    /// never a measure the list keeps (`list.rs:243–254`), so its own
    /// bounds are never there.
    fn room_shown(&self) -> f32 {
        let n = self.results.items.len();
        let view = self.list.viewport_bounds();
        let last = n.checked_sub(1).and_then(|l| self.list.bounds_for_item(l));
        last.map_or(0., |b| f32::from(view.bottom() - b.bottom()).max(0.)).min(self.room.get())
    }

    /// The items' mean [`guess`], rows at their form's.
    fn mean(&self) -> f32 {
        mean(&self.results, self.row.get())
    }

    /// Tests: every container's reserved capacity (the churn's gate, PLAN
    /// §4): the rows, the list's items, the find's walk and hits, the local
    /// config's values.
    #[cfg(test)]
    pub(crate) fn capacities(&self) -> Vec<usize> {
        let (walk, hits) = self.search.capacities();
        let reference = self.reference.as_ref().and_then(|r| r.values.as_ref().ok()).map_or(0, Vec::capacity);
        vec![self.inv.rows.capacity(), self.results.items.capacity(), walk, hits, reference]
    }

    /// Bytes held (PLAN §3.6 Part 1), field by field: a field added later
    /// doesn't compile until it is counted. The list's own tree is GPUI's
    /// (Part 4), measured by `retained_view_misses_no_heap_owner`.
    #[cfg(test)]
    pub(crate) fn retained(&self) -> usize {
        let SettingsView {
            inv,
            results,
            list: _,
            search,
            open: _,
            writes,
            reference,
            built: _,
            query: _,
            scope: _,
            listed: _,
            menu: _,
            menu_at: _,
            glide: _,
            room: _,
            landing: _,
            shown: _,
            held: _,
            hint: _,
            row: _,
            reveal: _,
            reveal_row: _,
            reveal_lost: _,
            field_at: _,
            helps: _,
        } = self;
        size_of::<Self>() - size_of::<Inventory>() - size_of::<Results>() - size_of::<Search>() - size_of::<Writes>()
            // `held`'s cell and its two counts, and the readiness closure
            // that holds the other `Rc` (the list's).
            + size_of::<[usize; 2]>()
            + size_of::<Cell<usize>>()
            + size_of::<Rc<Cell<usize>>>()
            + inv.retained()
            + results.retained()
            + search.retained()
            + writes.retained()
            + reference.as_ref().map_or(0, Reference::retained)
    }
}

#[derive(Default)]
pub(crate) struct SettingsUi {
    /// While the tab is open ([`SettingsView`]).
    pub(crate) view: RefCell<Option<SettingsView>>,
    /// Bumped when what the rows read may have changed
    /// ([`AppView::views_changed`], and what the pane reads of the rest of
    /// the app): the rows are built again at the next draw.
    pub(crate) stamp: Cell<u64>,
    pub editing: Option<Edit>,
    /// More daemon config unfolded (a query unfolds it too). Kept from
    /// today's page: the continuity suite's cases 23 and 24 fold it.
    pub more_open: bool,
    /// The window's writer: what waits to be saved, what failed, and the
    /// receipts ([`crate::settings_saved`]). Its fields read as this one's.
    pub(crate) writer: SettingsWriter,
}

impl std::ops::Deref for SettingsUi {
    type Target = SettingsWriter;
    fn deref(&self) -> &SettingsWriter {
        &self.writer
    }
}

impl std::ops::DerefMut for SettingsUi {
    fn deref_mut(&mut self) -> &mut SettingsWriter {
        &mut self.writer
    }
}

impl SettingsUi {
    /// A daemon value is on its way for `key`.
    pub(crate) fn is_sending(&self, key: &str) -> bool {
        self.view.borrow().as_ref().is_some_and(|v| v.writes.sending(key).is_some())
    }

    /// The rows are to be built again.
    pub(crate) fn touch(&self) {
        self.stamp.set(self.stamp.get().wrapping_add(1));
    }

    /// The view, made when Settings first needs it.
    pub(crate) fn view(&mut self) -> &mut SettingsView {
        self.view.get_mut().get_or_insert_with(SettingsView::new)
    }

    /// A write's state, while the tab is open.
    pub(crate) fn write(&mut self, key: &str, w: Write) {
        if let Some(v) = self.view.get_mut() {
            v.writes.insert(key, w);
        }
    }

    /// Every write's state forgotten (the dash moved).
    pub(crate) fn clear_writes(&mut self) {
        if let Some(v) = self.view.get_mut() {
            v.writes = Writes::default();
        }
    }

    pub(crate) fn unwrite(&mut self, key: &str) {
        if let Some(v) = self.view.get_mut() {
            v.writes.remove(key);
        }
    }

    pub(crate) fn has_reference(&self) -> bool {
        self.view.borrow().as_ref().is_some_and(|v| v.reference.is_some())
    }

    pub(crate) fn set_reference(&mut self, r: Option<Reference>) {
        self.view().reference = r;
    }

    /// Out of sight: the local config's values and the writes' states go
    /// (read again, and sent again, when it shows).
    pub(crate) fn release_reads(&mut self) {
        if let Some(v) = self.view.get_mut() {
            v.reference = None;
            v.writes = Writes::default();
        }
    }

    /// The tab closed: its view state goes, all of it.
    pub(crate) fn drop_view(&mut self) {
        *self.view.get_mut() = None;
    }

    /// Bytes the view state holds (0 once the tab closed).
    #[cfg(test)]
    pub(crate) fn retained_view(&self) -> usize {
        self.view.borrow().as_ref().map_or(0, SettingsView::retained)
    }
}

fn sans(text: impl Into<SharedString>, size: f32, line: f32, color: Hsla) -> Div {
    sans_in(size, line, color).child(text.into())
}

/// [`sans`] with no text in it yet.
fn sans_in(size: f32, line: f32, color: Hsla) -> Div {
    div().text_px(size).line_height(px(line)).text_color(color)
}

/// `app::mono` with no text in it yet.
fn mono_in(size: f32, color: Hsla) -> Div {
    div().font_family(fonts::MONO).text_px(size).text_color(color).whitespace_nowrap()
}

/// A text's hit runs (one field's, from a find), at most a row's 8: those
/// within `from..to` of the field, moved to start at `at` in the text
/// drawn; sorted, an overlap merged (`StyledText` takes them so).
#[derive(Clone, Copy, Default)]
struct Runs {
    at: [(u16, u16); find::HITS_PER_ROW],
    n: u8,
}

impl Runs {
    fn of(hits: &[Hit], field: u8, from: usize, to: usize, at: usize) -> Runs {
        let mut r = Runs::default();
        for h in hits.iter().filter(|h| h.field == field) {
            let (s, e) = (usize::from(h.start), usize::from(h.end));
            if s < from || e > to || usize::from(r.n) == r.at.len() {
                continue;
            }
            r.at[usize::from(r.n)] = ((s - from + at) as u16, (e - from + at) as u16);
            r.n += 1;
        }
        r.at[..usize::from(r.n)].sort_unstable();
        let mut k = 0;
        for i in 0..usize::from(r.n) {
            let (s, e) = r.at[i];
            if k > 0 && s < r.at[k - 1].1 {
                r.at[k - 1].1 = r.at[k - 1].1.max(e);
            } else {
                r.at[k] = (s, e);
                k += 1;
            }
        }
        r.n = k as u8;
        r
    }

    fn is_empty(&self) -> bool {
        self.n == 0
    }

    /// The runs before byte `to`, ended there.
    fn clip(mut self, to: usize) -> Runs {
        let mut k = 0;
        for i in 0..usize::from(self.n) {
            let (s, e) = self.at[i];
            if usize::from(s) < to {
                self.at[k] = (s, e.min(to as u16));
                k += 1;
            }
        }
        self.n = k as u8;
        self
    }

    fn iter(&self) -> impl Iterator<Item = std::ops::Range<usize>> + '_ {
        self.at[..usize::from(self.n)].iter().map(|&(s, e)| usize::from(s)..usize::from(e))
    }
}

/// `el` with `text` in it, its hit runs in `you` (PLAN §1.7). `said`: its
/// selector (tests) names them, `hits {name} {field} = a|b`.
fn lit(el: Div, text: SharedString, runs: Runs, you: Hsla, said: Option<(SharedString, &'static str)>) -> Div {
    if runs.is_empty() {
        return el.child(text);
    }
    let style = HighlightStyle { color: Some(you), ..Default::default() };
    let el = match said {
        Some((name, field)) => {
            let text = text.clone();
            el.debug_selector(move || format!("hits {name} {field} = {}", runs.iter().map(|r| &text[r]).collect::<Vec<_>>().join("|")))
        }
        None => el,
    };
    el.child(StyledText::new(text).with_highlights(runs.iter().map(move |r| (r, style))))
}

/// The value a session row shows.
fn ctx_window(n: u64) -> String {
    match n {
        0 => crate::usage::NONE.into(),
        200_000 => "200k".into(),
        1_000_000 => "1m".into(),
        n => format!("{} tokens", crate::usage::thousands(n)),
    }
}

/// A shown value's hash.
fn hash_of(value: &str) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    value.hash(&mut h);
    h.finish()
}

/// A closed row's line of help (PLAN §1.6.1; Shady #122 P2-4): its first
/// sentence, or the sentence that holds the find's first hit past it
/// (with `…`, today's), when what the line shows (`fit` characters, at
/// least) reaches the hit's end; else the line from a few words before the
/// hit (`…` before it), so what it was found by is on the line, lit;
/// [`cut_line`] cuts the rest at the line's width, `…` after it. A hit
/// that runs on past its sentence's end (the find reads over a full stop
/// and a space: `fromit`, "from. It"), the text runs to the end of the
/// sentence its last character is in (Shady #122 R2-P3-1). Its hit runs,
/// moved as the text is.
fn closed_help(help: &str, hits: &[Hit], fit: usize) -> (SharedString, Runs) {
    let lead = settings::first_sentence(help);
    let Some(hit) = hits.iter().filter(|h| h.field == find::HELP).min_by_key(|h| h.start) else {
        return (lead.into(), Runs::of(hits, find::HELP, 0, lead.len(), 0));
    };
    let (start, end) = (usize::from(hit.start), usize::from(hit.end));
    let (from, to, mark) = match start >= lead.len() {
        true => {
            let s = settings::sentence_at(help, start);
            (s.start, s.end, "… ")
        }
        false => (0, lead.len(), ""),
    };
    let to = to.max(settings::sentence_at(help, end.saturating_sub(1)).end);
    let chars = |s: &str| s.chars().count();
    // The line's last character may be its cut's `…`.
    let fit = fit.saturating_sub(1);
    if chars(mark) + chars(&help[from..end]) <= fit {
        let text: SharedString = if mark.is_empty() { help[from..to].into() } else { format!("{mark}{}", &help[from..to]).into() };
        return (text, Runs::of(hits, find::HELP, from, to, mark.len()));
    }
    // From a word's start, at most what leaves the hit on the line.
    let room = fit.saturating_sub(chars("… ") + chars(&help[start..end]));
    let back = help[from..start].char_indices().rev().nth(room.saturating_sub(1)).map_or(from, |(i, _)| from + i);
    let at = match help[back..start].find(' ') {
        Some(i) if back > from => back + i + 1,
        _ if back == from => from,
        _ => start,
    };
    (format!("… {}", &help[at..to]).into(), Runs::of(hits, find::HELP, at, to, "… ".len()))
}

/// `text` (13 px sans) as it shows in `width` px: whole, or cut with `…`
/// by GPUI's line wrapper ([`cut_line`]'s), which sums each character's
/// advance. GPUI's own truncation first keeps a shaped whole that fits,
/// so at a boundary a fraction of a pixel wide they may differ; the cell
/// clips either way (Shady #151 R2).
fn cut_words(text: &'static str, width: f32, cx: &App) -> SharedString {
    let mut wrapper = cx.text_system().line_wrapper(font(fonts::SANS), px(13.));
    wrapper.truncate_line(text.into(), px(width), "…", &[], TruncateFrom::End).0
}

/// What a closed row's line shows of its help `text` (Shady #122 P2-4):
/// all of it when it fits the line (`width`, [`Geo::lead`]), else what does
/// with `…` after it, measured by GPUI's own truncation: its characters'
/// advances, which never come to less than the shaped width (gpui-pre
/// 0.3.12 `text_system/line_wrapper.rs:348`, and `elements/text.rs:715–727`
/// on why). Cut here, not by the text element's `text_ellipsis` alone:
/// that shapes the whole line and then its cut (`elements/text.rs:704–753`),
/// two entries a row in the window's line cache where this is one. The
/// hit stays on it: [`closed_help`] put it in the first `fit_chars`, at
/// the mono advance, wider than the sans one. Its runs, ended at the cut.
fn cut_line(text: SharedString, runs: Runs, width: f32, cx: &App) -> (SharedString, Runs) {
    let mut wrapper = cx.text_system().line_wrapper(font(fonts::SANS), px(13.));
    let (line, _) = wrapper.truncate_line(text.clone(), px(width), "…", &[], TruncateFrom::End);
    if line == text {
        return (text, runs);
    }
    let end = line.len() - "…".len();
    (line, runs.clip(end))
}

/// Where things sit in a pane `P` wide (PLAN §1.2), in px from its left:
/// the block (the tree, its gap and the list), the tree, and the list's
/// column; a row's gutter and control column, its meta beside the control
/// (wide) or under it, its control on a line of its own (under 640); the
/// head compact (a pane under 760 tall). Narrow, how the scope bar fits
/// ([`Geo::fit`]). Settings' chrome is fixed px.
#[derive(Clone, Copy, Debug)]
struct Geo {
    block: (f32, f32),
    tree: Option<(f32, f32)>,
    left: f32,
    col: f32,
    gutter: f32,
    control: f32,
    meta: bool,
    stack: bool,
    compact: bool,
    /// The scope tabs' gap; narrow, the crumb menu on a row of its own
    /// under them (they and it don't fit one); the tabs scroll sideways
    /// (they don't fit the block at their least gap). Compact, the title
    /// on the find's row (a block under 400 gives the find its room).
    tab_gap: f32,
    crumb_row: bool,
    tabs_scroll: bool,
    title: bool,
}

/// A mono 13 character's advance (px): IBM Plex Mono's 600 units an em,
/// the scope tabs' face. Sans text is narrower on average, so a line's
/// characters at this advance are what fits at least ([`Geo::fit_chars`]).
const MONO_13: f32 = 7.8;

/// The crumb menu's width, and its button's at most.
const MENU_W: f32 = 280.;

/// The crumb menu's button at its least beside the tabs: its words' room
/// for a short category (`Look`, `Limits`), and `▾`.
const CRUMB_MIN: f32 = 120.;

impl Geo {
    /// A margin at least this each side.
    const MARGIN: f32 = 24.;

    /// A closed row's height before it is drawn (PLAN §1.6.1): its label
    /// line and one line of help between 10 px pads, 64, and its rule;
    /// under 640 its control's line too (8 and 28). Its meta under its
    /// control (medium) fits the same two lines.
    fn row_guess(self) -> f32 {
        65. + if self.stack { 36. } else { 0. }
    }

    /// The width a closed row's line of help has: what the gutter, the
    /// control column and the meta leave it (under 640, the body's).
    fn lead(self) -> f32 {
        let beside = if self.meta { 140. + 24. } else { 0. };
        if self.stack { self.col - self.gutter } else { self.col - self.gutter - self.control - 24. - beside }
    }

    /// How many characters of help one line shows at least: at the mono
    /// advance, wider than the sans help's on average.
    fn fit_chars(self) -> usize {
        (self.lead() / MONO_13).floor().max(8.) as usize
    }

    /// The scope bar fitted to the block (PLAN §1.3), its tabs' counts
    /// `counts` (each tab its label, a 6 px gap and its count, mono 13):
    /// at their 16 px gaps with the crumb menu (narrow) beside them, at its
    /// least; else (narrow) the crumb menu on a row of its own and the
    /// tabs' gaps down to what fits, 8 at the least; past that the tabs
    /// scroll sideways. Every tab and the menu's button stay in the pane
    /// down to its legal minimum (`split::PANE_MIN_W`, Shady #122 P2-1).
    fn fit(mut self, counts: [u16; 4]) -> Geo {
        let tabs: f32 = ScopeTab::ALL
            .iter()
            .zip(counts)
            .map(|(t, n)| ((t.label().len() + n.to_string().len()) as f32 * MONO_13 + 6.).ceil() + 1.)
            .sum();
        let room = self.block.1;
        if self.tree.is_some() || tabs + 3. * 16. + 16. + CRUMB_MIN <= room {
            self.tab_gap = if self.tree.is_some() { 24. } else { 16. };
            return self;
        }
        self.crumb_row = true;
        self.tab_gap = ((room - tabs) / 3.).floor().clamp(8., 16.);
        self.tabs_scroll = tabs + 3. * self.tab_gap > room;
        self
    }

    fn of(pane: f32, height: f32) -> Geo {
        let m = Self::MARGIN;
        let compact = height < 760.;
        if pane >= 1180. {
            // The tree 240, a 32 gap, the list at most 1120: centred together.
            let col = (pane - 2. * m - 272.).min(1120.);
            let left = ((pane - 272. - col) / 2.).max(m);
            Geo {
                block: (left, 272. + col),
                tree: Some((left, 240.)),
                left: left + 272.,
                col,
                gutter: 72.,
                control: 280.,
                meta: true,
                stack: false,
                compact,
                tab_gap: 24.,
                crumb_row: false,
                tabs_scroll: false,
                title: true,
            }
        } else if pane >= 880. {
            let col = pane - 2. * m - 224.;
            Geo {
                block: (m, 224. + col),
                tree: Some((m, 200.)),
                left: m + 224.,
                col,
                gutter: 64.,
                control: CONTROL,
                meta: false,
                stack: false,
                compact,
                tab_gap: 24.,
                crumb_row: false,
                tabs_scroll: false,
                title: true,
            }
        } else {
            // Down to the legal minimum (320): the block is what the
            // margins leave.
            let col = pane - 2. * m;
            Geo {
                block: (m, col),
                tree: None,
                left: m,
                col,
                gutter: 56.,
                control: CONTROL,
                meta: false,
                stack: pane < 640.,
                compact,
                tab_gap: 16.,
                crumb_row: false,
                tabs_scroll: false,
                title: !compact || col >= 400.,
            }
        }
    }
}

/// A row's place in the list's items, as its item builder reads it.
struct Drawn {
    row: RowState,
    hits: [Hit; find::HITS_PER_ROW],
    n: usize,
    open: bool,
    first: bool,
}

impl AppView {
    /// The section a pick or a typed value lands in.
    pub(crate) fn settings_pick(&mut self, what: Pick, value: &str, cx: &mut Context<Self>) {
        match what {
            Pick::Config(key) => match crate::settings_value::daemon(key, value, self.daemon_version()) {
                Ok(v) => self.config_write(key, v, cx),
                Err(why) => self.settings.write(key, Write::refused(&why)),
            },
            Pick::TextSize => {
                if let Ok(n) = value.parse::<u8>() {
                    self.set_text_size(n, cx);
                }
            }
            Pick::Motion => {
                // Choosing pins it (unset follows the OS).
                if let Some(l) = crate::motion::Level::parse(value) {
                    let mut st = cx.try_global::<crate::motion::Setting>().copied().unwrap_or_default();
                    st.level = Some(l);
                    cx.set_global(st);
                    crate::motion::Level::apply(cx);
                    self.save_app(AppKey::Motion, AppValue::Str(l.key().into()), cx);
                    cx.notify();
                }
            }
            Pick::Spinner => {
                if let Some(s) = crate::spinner::SpinnerStyle::parse(value)
                    && !crate::spinner::pinned()
                {
                    crate::spinner::set_style(s);
                    self.save_app(AppKey::Spinner, AppValue::Str(s.key().into()), cx);
                    // Every window's indicators drawn again in it, those in
                    // cached panes too (a refresh reuses no cached view).
                    cx.refresh_windows();
                }
            }
            Pick::Clock => {
                if let Some(m) = crate::clock::Mode::parse(value) {
                    // Every window's clock and top bar follow the global.
                    cx.set_global(crate::clock_view::Setting(m));
                    self.save_app(AppKey::Clock, AppValue::Str(m.key().into()), cx);
                }
            }
            Pick::Rail | Pick::Right => {
                let rail = what == Pick::Rail;
                let folded = if rail { self.panels.rail_collapsed } else { self.panels.right_collapsed };
                if (value == "folded") != folded {
                    self.toggle_panel(rail, cx);
                }
            }
            Pick::Split => {
                // The next launch's: this run keeps the panes it has.
                let on = value == "on";
                self.app_settings.split_chosen = on;
                self.save_app(AppKey::Split, AppValue::Bool(on), cx);
            }
            Pick::Notify => {
                self.app_settings.quiet = value == "off";
                self.save_app(AppKey::Notify, AppValue::Str(value.into()), cx);
            }
            Pick::Remember => {
                self.set_recall(value == "on", cx);
                self.save_app(AppKey::Remember, AppValue::Str(value.into()), cx);
            }
            Pick::Range => {
                if let Some(r) = Range::parse(value) {
                    self.app_settings.usage_range = r;
                    self.save_app(AppKey::UsageRange, AppValue::Str(r.key().into()), cx);
                }
            }
            Pick::Host => {
                let h = (value != "all").then(|| value.to_string());
                self.app_settings.usage_host = h.clone();
                self.save_app(AppKey::UsageHost, AppValue::of(h), cx);
            }
        }
        self.views_changed(cx);
    }

    /// Start editing a field: the shared input takes its value and focus.
    pub(crate) fn settings_edit(&mut self, e: Edit, window: &mut Window, cx: &mut Context<Self>) {
        let value = match e {
            Edit::Config(k) => self.shown_config().and_then(|c| c.value(k)).unwrap_or("").to_string(),
            Edit::DaemonLabel => self.app_settings.daemon_label.clone().unwrap_or_default(),
            Edit::DashUrl => self.app_settings.dash_url.as_deref().map(crate::dash::strip_token).unwrap_or_default(),
            Edit::Accent => self.bound_look(cx).2.map(theme::to_hex).unwrap_or_default(),
        };
        // Fresh on each open (its history starts empty); a value past the
        // field's cap never opens it (its row says so).
        if value.len() > crate::settings_editor::VALUE_CAP {
            return;
        }
        self.settings.editing = Some(e);
        self.new_field(crate::settings_editor::Field::Value, &value, window, cx);
        self.settings_input_guard.fresh();
        self.settings_input.update(cx, |s, cx| s.focus(window, cx));
        self.views_changed(cx);
    }

    /// Enter in the edit field.
    pub(crate) fn settings_commit(&mut self, cx: &mut Context<Self>) {
        let Some(e) = self.settings.editing.take() else { return };
        let typed = self.settings_input.read(cx).value().trim().to_string();
        match e {
            Edit::Config(k) => match crate::settings_value::daemon(k, &typed, self.daemon_version()) {
                Err(why) => self.settings.write(k, Write::refused(&why)),
                Ok(v) => self.config_write(k, v, cx),
            },
            Edit::DaemonLabel => {
                let v = (!typed.is_empty()).then_some(typed);
                self.app_settings.daemon_label = v.clone();
                self.save_app(AppKey::DaemonLabel, AppValue::of(v), cx);
            }
            Edit::DashUrl => {
                let saved = (!typed.is_empty()).then(|| crate::dash::strip_token(&typed));
                self.app_settings.dash_url = (!typed.is_empty()).then_some(typed);
                self.save_app(AppKey::DashUrl, AppValue::of(saved), cx);
                self.dash_refind(cx);
            }
            // A colour applies and saves; nothing clears it (the theme's
            // own); anything else is refused under the row.
            Edit::Accent => match theme::parse_hex(&typed) {
                _ if typed.is_empty() => self.set_accent(None, cx),
                Some(hex) => self.set_accent(Some(hex), cx),
                None => self.settings.write(AppKey::Accent.key(), Write::refused(ACCENT_REFUSED)),
            },
        }
        self.views_changed(cx);
    }

    pub(crate) fn set_text_size(&mut self, n: u8, cx: &mut Context<Self>) {
        if !theme::TEXT_STEPS.contains(&n) || n == self.panels.text_size {
            return;
        }
        theme::update(cx, |c| c.text = n);
        self.text_metrics_changed();
        let mut p = self.panels;
        p.text_size = n;
        self.set_panels_pub(p, cx);
    }

    /// The find field changed: its query (at most 16 words in 256 bytes).
    /// Editing it widens the list to All (PLAN §1.7).
    pub(crate) fn settings_find(&mut self, text: String, cx: &mut Context<Self>) {
        let v = self.settings.view();
        if v.search.set(Query::parse(&text)) {
            (v.scope, v.menu) = (ScopeTab::All, false);
            self.views_changed(cx);
        }
    }

    /// The query a composition left when an IME's Esc ended it through the
    /// kit's `Escape` ([`AppView::esc_commit`]): the list follows it, and
    /// the menu and the scope stay as they were. That Esc closes nothing
    /// (Shady #122 R2-P2-2); gpui-base 0.12 reports the commit it makes,
    /// which [`Self::settings_find`] would take as an edit of the query.
    pub(crate) fn settings_find_kept(&mut self, text: String, cx: &mut Context<Self>) {
        if self.settings.view().search.set(Query::parse(&text)) {
            self.views_changed(cx);
        }
    }

    /// A scope chosen on the scope bar: the list narrowed to it, a query's
    /// too (PLAN §1.7), from its top.
    pub(crate) fn settings_scope(&mut self, tab: ScopeTab, cx: &mut Context<Self>) {
        let v = self.settings.view();
        (v.scope, v.menu) = (tab, false);
        self.views_changed(cx);
    }

    /// The narrow crumb menu opened, or closed (its button).
    pub(crate) fn settings_menu(&mut self, cx: &mut Context<Self>) {
        let v = self.settings.view();
        v.menu = !v.menu;
        self.views_changed(cx);
    }

    /// The crumb menu open: a press outside it, anywhere in the window (a
    /// neighbouring pane's too, which still takes it), closes it; one on
    /// its button is the button's, which closes it itself. Shady #122 P2-3.
    fn settings_menu_out(&mut self, at: Point<Pixels>, cx: &mut Context<Self>) {
        let Some(v) = self.settings.view.get_mut() else { return };
        if v.menu && !v.menu_at.get().is_some_and(|b| b.contains(&at)) {
            v.menu = false;
            self.views_changed(cx);
        }
    }

    /// Escape, the crumb menu open: it closes, before anything under it
    /// (an open row, a field being edited) hears the key. `false`: it
    /// wasn't open.
    pub(crate) fn settings_menu_close(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(v) = self.settings.view.get_mut().as_mut().filter(|v| v.menu) else { return false };
        v.menu = false;
        self.views_changed(cx);
        true
    }

    /// A tree entry (or the crumb menu's) picked: the list to its head, the
    /// head where the band goes (PLAN §1.9), gliding at Full, at once under
    /// Reduced and Off. A category More daemon config alone holds unfolds
    /// it. A click jumps; it never narrows.
    pub(crate) fn settings_tree_jump(&mut self, n: Node, cx: &mut Context<Self>) {
        self.settings.view().menu = false;
        let mut to = self.settings.view().results.target(n);
        if to.is_none() && matches!(n, Node::Cat(_)) && !self.settings.more_open {
            self.settings.more_open = true;
            self.settings_sync(cx);
            to = self.settings.view().results.target(n);
        }
        let full = self.fx.level() == crate::motion::Level::Full;
        if let (Some(to), Some(v)) = (to, self.settings.view.get_mut()) {
            let at = ListOffset { item_ix: to, offset_in_item: px(0.) };
            // Room for it at the top, whatever follows it: a view's height
            // at first, then what it needs ([`SettingsView::room`]).
            v.landing = Some(to);
            v.shown.set(v.room_shown());
            v.set_room(f32::from(v.list.viewport_bounds().size.height).max(1.));
            if full {
                let (from, target) = Self::glide_ends(&v.list, at);
                self.fx.spring_jump(GLIDE, from, target, crate::motion::GLIDE_RESPONSE);
                v.glide = Some((to, v.list.logical_scroll_top()));
            } else {
                v.glide = None;
                v.list.scroll_to(at);
            }
        }
        self.views_changed(cx);
    }

    /// A glide's ends, in px down the list as it holds its items (each one
    /// measured, or at the list's guess): where the list is, and where it
    /// is with `at` at its top. Moves nothing.
    fn glide_ends(list: &ListState, at: ListOffset) -> (f32, f32) {
        let now = list.logical_scroll_top();
        let from = -f32::from(list.scroll_px_offset_for_scrollbar().y);
        list.scroll_to(at);
        let to = -f32::from(list.scroll_px_offset_for_scrollbar().y);
        list.scroll_to(now);
        (from, to)
    }

    /// A gliding jump's step, as the pane draws: the list's offset sprung
    /// toward its head (`GLIDE_RESPONSE`), landed on the head itself. The
    /// wheel since its last step stops it where it is.
    fn glide_step(&self) {
        let mut b = self.settings.view.borrow_mut();
        let Some(v) = b.as_mut() else { return };
        // A landing held until the list is moved off it (the wheel, the
        // bar, a keyboard's scroll): its room then only shrinks.
        if let (Some(t), None) = (v.landing, v.glide)
            && v.list.logical_scroll_top() != (ListOffset { item_ix: t, offset_in_item: px(0.) })
        {
            v.landing = None;
        }
        let Some((to, set)) = v.glide else { return };
        if v.list.logical_scroll_top() != set || to >= v.list.item_count() {
            return v.stop();
        }
        let at = ListOffset { item_ix: to, offset_in_item: px(0.) };
        let (from, target) = Self::glide_ends(&v.list, at);
        let (y, moving) = self.fx.spring_held(GLIDE, target, crate::motion::GLIDE_RESPONSE);
        if moving {
            v.list.scroll_by(px(y - from));
            v.glide = Some((to, v.list.logical_scroll_top()));
        } else {
            v.list.scroll_to(at);
            v.glide = None;
        }
    }

    /// A row opened, or closed when it was the open one. Theme's opened,
    /// by any route (its value button, its words, a control's button):
    /// what each entry of its grid paints, read now (Shady #151 R2-02), off
    /// the UI thread (R3-02).
    pub(crate) fn settings_open(&mut self, slot: Slot, cx: &mut Context<Self>) {
        let v = self.settings.view();
        v.open = if v.open == Some(slot) { None } else { Some(slot) };
        if v.open == Some(slot) && slot.row == app_row(AppKey::Theme) {
            self.read_theme_choices(cx);
        }
        self.views_changed(cx);
    }

    /// Ctrl K's Exact colour… (PLAN §1.10): Settings on screen at This app
    /// › Look, the Accent row open and its hex field focused. A find or a
    /// scope that hides the row is cleared first.
    pub(crate) fn settings_accent_field(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.open_view(crate::tabs::Kind::Settings, cx);
        let id = app_row(AppKey::Accent);
        let listed = |v: &SettingsView| {
            v.results.items.iter().any(|e| matches!(e.item, Item::Row(i) if v.inv.rows.get(usize::from(i)).is_some_and(|r| r.id == id)))
        };
        self.settings_sync(cx);
        if !listed(self.settings.view()) {
            self.settings_find.update(cx, |s, cx| s.set_value("", window, cx));
            self.settings_find(String::new(), cx);
            self.settings_scope(ScopeTab::All, cx);
            self.settings_sync(cx);
        }
        // The row itself brought into view, then its field as it lays out
        // ([`SettingsView::reveal_field`]): no jump to Look's head and no
        // landing held there, nothing to pull the field back out of view
        // (Shady #151 R1 11a-02).
        let v = self.settings.view();
        v.menu = false;
        v.stop();
        let row = v
            .results
            .items
            .iter()
            .position(|e| matches!(e.item, Item::Row(i) if v.inv.rows.get(usize::from(i)).is_some_and(|r| r.id == id)));
        v.open = v.inv.rows.iter().find(|r| r.id == id).map(RowState::slot);
        if let Some(ix) = row {
            v.list.scroll_to_reveal_item(ix);
            v.field_at.set(None);
            v.reveal_row.set(ix);
            v.reveal_lost.set(false);
            v.reveal.set(REVEAL_PASSES);
        }
        self.settings_edit(Edit::Accent, window, cx);
        self.views_changed(cx);
    }

    /// The open row closed (its caller draws).
    pub(crate) fn settings_close(&mut self) {
        if let Some(v) = self.settings.view.get_mut() {
            v.open = None;
        }
    }

    /// The open row, if any.
    pub(crate) fn settings_opened(&self) -> Option<Slot> {
        self.settings.view.borrow().as_ref().and_then(|v| v.open)
    }

    /// Tests: the list jumps to section `s`'s head.
    #[cfg(test)]
    pub(crate) fn settings_jump(&mut self, s: Section, cx: &mut Context<Self>) {
        if let Some(v) = self.settings.view.get_mut()
            && let Some(ix) = v.results.head(s)
        {
            v.list.scroll_to(ListOffset { item_ix: ix, offset_in_item: px(0.) });
        }
        self.views_changed(cx);
    }

    /// Tests: the section whose head is the list's top item, at its top.
    #[cfg(test)]
    pub(crate) fn settings_top_head(&self) -> Option<Section> {
        let b = self.settings.view.borrow();
        let v = b.as_ref()?;
        let top = v.list.logical_scroll_top();
        match v.results.items.get(top.item_ix)?.item {
            Item::Head(s) if top.offset_in_item.abs() < px(1.) => Some(s),
            _ => None,
        }
    }

    /// Tests: section `s`'s head's top in the window (px), drawn or not:
    /// each item above it as the list holds it, measured, else at the
    /// list's guess. Moves and measures nothing.
    #[cfg(test)]
    pub(crate) fn settings_head_top(&self, s: Section) -> Option<f32> {
        let b = self.settings.view.borrow();
        let v = b.as_ref()?;
        let at = v.results.head(s)?;
        let top = v.list.logical_scroll_top();
        if at < top.item_ix {
            return None;
        }
        let guess = v.hint.get().0;
        let mut y = f32::from(v.list.viewport_bounds().top() - top.offset_in_item);
        for ix in top.item_ix..at {
            y += v.list.bounds_for_item(ix).map_or(guess, |b| f32::from(b.size.height));
        }
        Some(y)
    }

    /// A shown value's afterglow once saved (motion.md §6.8: the
    /// confirmation, no toast): a THIS APP value when the write that saved
    /// it finished (none if it failed), a daemon one when its write is
    /// answered. Never on first sight: what changed while Settings was not
    /// shown is history (the glows are forgotten when it hides). Its `k`.
    pub(crate) fn saved_glow(&self, row: RowId, value: &str, sending: bool) -> f32 {
        let hash = hash_of(value);
        let now = self.fx.now();
        let wrote = self.settings.app_wrote;
        let pending = row.scope == Scope::App && self.app_pending(row);
        let since = {
            let mut b = self.settings.view.borrow_mut();
            let Some(g) = b.as_mut().and_then(|v| v.inv.row_mut(row)).map(|r| &mut r.glow) else { return 0. };
            match *g {
                g0 if !g0.seen => {
                    *g = crate::settings_rows::Glow { hash, sending, seen: true, ..Default::default() };
                    None
                }
                g0 if (g0.hash, g0.sending) != (hash, sending) => {
                    let (since, wait) = match (sending, g0.sending) {
                        (true, _) => (None, 0),
                        (false, true) => (Some(now), 0),
                        // Changed, not by a send: this app's own key waits for
                        // its write; anything else (another client, the
                        // daemon) glows as it lands.
                        (false, false) if pending && Self::panel_key(row) => (None, crate::settings_rows::Glow::PANELS),
                        (false, false) if pending => (None, self.settings.app_gen + 1),
                        (false, false) => (Some(now), 0),
                    };
                    *g = crate::settings_rows::Glow { hash, sending, since, wait, seen: true };
                    since
                }
                g0 if g0.since.is_none() && g0.wait > 0 => match wrote.filter(|&(w, _)| w >= g0.wait - 1) {
                    Some((_, at)) => {
                        g.since = Some(at);
                        g.wait = 0;
                        Some(at)
                    }
                    None => None,
                },
                g0 => g0.since,
            }
        };
        self.fx.afterglow(since)
    }

    /// THIS APP's key of `row` is waiting to be written, or being written:
    /// with the app's batch, or (text size, the folds) the panels'.
    fn app_pending(&self, row: RowId) -> bool {
        let Some(k) = AppKey::ALL.get(usize::from(row.ix)).copied() else { return false };
        let panels = self.panels_pending();
        let panel = match k {
            AppKey::TextSize => panels.text_size,
            AppKey::Rail => panels.rail,
            AppKey::Right => panels.right,
            _ => false,
        };
        panel
            || self.settings.app_dirty.get(k).is_some()
            || self.settings.app_writing.as_ref().is_some_and(|(batch, _)| batch.get(k).is_some())
    }

    /// `row` is a panel key's (text size, a fold): the panels' write saves it.
    fn panel_key(row: RowId) -> bool {
        row.scope == Scope::App && matches!(AppKey::ALL.get(usize::from(row.ix)), Some(AppKey::TextSize | AppKey::Rail | AppKey::Right))
    }

    /// The connected daemon's `Welcome.daemon_version` (empty: none).
    pub(crate) fn daemon_version(&self) -> &str {
        self.model.daemon.as_ref().map_or("", |d| d.version.as_str())
    }

    // ── the rows' sources ──────────────────────────────────────────────

    /// Connection's 9 facts, and its line.
    fn connection_facts(&self) -> ([(&'static str, String); 9], String) {
        let d = self.model.daemon.as_ref();
        let socket = self.dash.socket.as_ref().map(|s| s.display().to_string()).unwrap_or_else(|| crate::usage::NONE.into());
        let kind = match (&self.dash.local, d) {
            (_, None) if self.synthetic => "offline (synthetic sessions)".to_string(),
            (_, None) => "not connected".to_string(),
            (Some(Ok(())), _) => "local daemon".to_string(),
            (None, _) => "checking where it runs".to_string(),
            (Some(Err(_)), _) => match &self.app_settings.daemon_label {
                Some(l) => format!("{l} · remote daemon"),
                None => "remote daemon".to_string(),
            },
        };
        let place = match &self.dash.local {
            Some(Ok(())) => "this machine's registry has its pid and socket".to_string(),
            Some(Err(why)) => why.clone(),
            None => crate::usage::NONE.into(),
        };
        // Nit 6: the last Welcome's daemon, while not connected to it, is
        // what it was, not what it is.
        let kind = match (&self.model.conn, d) {
            (ConnState::Connected(_), _) | (_, None) => kind,
            (ConnState::Off(e), _) => format!("offline ({e}) · last: {kind}"),
            (ConnState::Incompatible(e), _) => format!("{e} · last: {kind}"),
            (ConnState::Connecting | ConnState::Reconnecting, _) => format!("reconnecting · last: {kind}"),
        };
        let line = match d {
            Some(d) => format!("{kind} · v{} · pid {} · {}", d.version, d.pid, crate::named::home_short(&socket)),
            None => kind.clone(),
        };
        let state = match &self.dash.answer {
            Answer::Up => "answers".to_string(),
            Answer::Unknown => "not asked yet".to_string(),
            Answer::Down(e) => self.fail_text(e),
        };
        let serves = match self.dash.serving() {
            Some(Ok(i)) => format!(" · serves pid {} ({})", i.pid, crate::dash::profile_name(i.profile.as_deref())),
            _ => String::new(),
        };
        // Its socket, else its HTTP API (a socket that did not answer says
        // why first).
        let socket = match &self.dash.telemetry {
            Some(Err(e)) => format!("socket not used: {e} · "),
            _ => String::new(),
        };
        let dash = match (self.dash.socket(), &self.dash.found) {
            (Some(f), _) => format!(
                "socket {} · {state}{serves} · from {} · config writes {}",
                crate::telemetry::shown(&f.path),
                f.via.describe(),
                if f.hello.writes() { "on" } else { "off" }
            ),
            (None, None) => format!("{socket}not found: no URL file, --dash, $SYNAPS_DASH_URL or dash_url"),
            (None, Some(Err(e))) => format!("{socket}not used: {e}"),
            (None, Some(Ok((t, src)))) => format!("{socket}{} · {state}{serves} · from {}", t.shown(), src.describe()),
        };
        let sources = self
            .usage
            .board
            .as_ref()
            .map(|b| b.sources.iter().map(|s| s.text.clone()).collect::<Vec<_>>().join(" · "))
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| "open Usage to read them".into());
        let none = || crate::usage::NONE.to_string();
        let facts = [
            ("Daemon", kind),
            ("Where", place),
            ("Version", d.map(|d| d.version.clone()).unwrap_or_else(none)),
            ("Process", d.map(|d| d.pid.to_string()).unwrap_or_else(none)),
            ("Profile", d.map(|d| d.profile.clone().unwrap_or_else(|| "default".into())).unwrap_or_else(none)),
            ("Protocol", synaps_client::protocol::PROTOCOL_VERSION.to_string()),
            ("Socket", socket),
            ("synaps-dash", dash),
            ("Telemetry sources", sources),
        ];
        (facts, line)
    }

    /// The app rows' values, in `AppKey::ALL`'s order, and their locks.
    fn app_values(&self, cx: &App) -> [(String, Option<Lock>); crate::settings_saved::APP_KEYS] {
        let (theme_pin, accent_pin) = (self.theme_pin(), self.accent_pin());
        // As bound: under Ctrl K's picker, what it opened on.
        let (name, _, accent) = self.bound_look(cx);
        let accent = accent.map(theme::to_hex).unwrap_or_else(|| "none (the theme's)".into());
        let theme = match (theme_pin, self.theme_follows_config) {
            (Some(why), _) => format!("{name} · {why}"),
            (None, true) => format!("{name} · follows the Synaps config"),
            (None, false) => name.to_string(),
        };
        let motion = cx.try_global::<crate::motion::Setting>().copied().unwrap_or_default();
        let level = crate::motion::Level::current(cx);
        let motion = match motion.lock {
            Some(crate::motion::Lock::Flag) => {
                (format!("{} · set by --motion for this run", level.key()), Some(Lock::Pinned("set by --motion")))
            }
            Some(crate::motion::Lock::NoBootFx) => {
                (format!("off · set by ${}", crate::motion::ENV_NO_BOOT_FX), Some(Lock::Pinned(crate::motion::PIN_NO_BOOT_FX)))
            }
            None => (level.key().to_string(), None),
        };
        let style = crate::spinner::style().key();
        let spinner = match crate::spinner::pinned() {
            true => (format!("{style} · {} for this run", crate::spinner::PIN), Some(Lock::Pinned(crate::spinner::PIN))),
            false => (style.to_string(), None),
        };
        let on = |b: bool| if b { "on" } else { "off" }.to_string();
        let s = &self.app_settings;
        let split_pin = split_env().map(|_| Lock::Pinned("set by $SYNAPS_DESK_SPLIT"));
        [
            (theme, theme_pin.map(Lock::Pinned)),
            (
                match accent_pin {
                    Some(why) => format!("{accent} · {why}"),
                    None => accent,
                },
                accent_pin.map(Lock::Pinned),
            ),
            (self.panels.text_size.to_string(), None),
            motion,
            spinner,
            (crate::clock_view::mode(cx).key().to_string(), None),
            (on(!s.quiet), None),
            (on(self.recall.on()), None),
            (if self.panels.rail_collapsed { "folded" } else { "shown" }.into(), None),
            (if self.panels.right_collapsed { "folded" } else { "shown" }.into(), None),
            (on(s.split_chosen), split_pin),
            (s.daemon_label.clone().unwrap_or_else(|| "none".into()), None),
            (s.dash_url.as_deref().map(crate::dash::strip_token).unwrap_or_else(|| "discover".into()), None),
            (s.usage_range.label().to_string(), None),
            (s.usage_host.clone().unwrap_or_else(|| "all".into()), None),
            (s.pickers.describe(), Some(Lock::FileOnly)),
        ]
    }

    /// The session on screen's values, if a session is.
    /// Settings' own pane's session: its current session tab (the one
    /// behind Settings) and its live store. Settings is drawn apart, after
    /// every pane's draw, the focused pane current then: it reads its own
    /// pane's, whichever has the focus (Shady #118 round 2). The focused
    /// pane's when no pane has it open.
    pub(crate) fn settings_session(&self) -> (Option<&crate::tabs::Tab>, crate::live::LiveId) {
        let own = self.panes.rest.iter().find(|p| p.parked.tabs.iter().any(|t| t.kind == crate::tabs::Kind::Settings));
        match own {
            Some(p) => (p.parked.tabs.current(), p.live),
            None => (self.model.tabs.current(), self.panes.cur.live),
        }
    }

    fn session_source(&self) -> Option<SessionSource> {
        let (tab, live) = self.settings_session();
        tab?;
        let live = &self.model.lives[live];
        live.active.as_ref()?;
        let mut s = SessionSource::default();
        for (i, key) in settings::SESSION_KEYS.iter().enumerate() {
            s.values[i] = self.session_value(key);
        }
        s.prompt = live.stats.view.as_ref().and_then(|v| v.system_prompt.as_ref()).map(|p| p.chars().count());
        s.keepwarm =
            live.stats.warm.as_ref().map(|w| w.mode.clone()).filter(|m| !m.is_empty()).unwrap_or_else(|| crate::usage::NONE.into());
        Some(s)
    }

    /// The session rows' current value, from its `RuntimeView`.
    fn session_value(&self, key: &str) -> String {
        let Some(v) = self.model.lives[self.settings_session().1].stats.view.as_ref() else { return crate::usage::NONE.into() };
        let n = |x: Option<u64>, unit: &str| {
            x.map(|x| if unit.is_empty() { x.to_string() } else { format!("{x} {unit}") }).unwrap_or_else(|| crate::usage::NONE.into())
        };
        let s = |x: &str| if x.is_empty() { crate::usage::NONE.to_string() } else { x.to_string() };
        match key {
            "model" => s(&v.model),
            "thinking" => s(&v.effort),
            "context_window" => ctx_window(v.context_window),
            "compaction_model" => s(&v.compaction_model),
            "api_retries" => n(v.api_retries, ""),
            "subagent_timeout" => n(v.subagent_timeout, "s"),
            "max_tool_output" => n(v.max_tool_output, "bytes"),
            "bash_timeout" => n(v.bash_timeout, "s"),
            "bash_max_timeout" => n(v.bash_max_timeout, "s"),
            _ => crate::usage::NONE.into(),
        }
    }

    /// The sections' lines, under their heads.
    fn lines(&self, connection: String, reference: Option<&Reference>) -> [String; 7] {
        let path =
            theme::settings_path().map(|p| crate::named::home_short(&p.display().to_string())).unwrap_or_else(|| "no config folder".into());
        let (tab, live) = self.settings_session();
        let session = match tab.filter(|_| self.model.lives[live].active.is_some()) {
            None => "no session open".to_string(),
            Some(tab) => {
                let title = [self.model.lives[live].transcript.title(), self.model.active_name(live), Some(tab.label.as_str())]
                    .into_iter()
                    .flatten()
                    .find(|t| !t.trim().is_empty())
                    .unwrap_or("New session")
                    .to_string();
                format!(
                    "“{}” · live values · its model and thinking change from the composer, this session only; the rest is read-only here",
                    crate::app::one_line(&title, 60)
                )
            }
        };
        // The file the dash wrote, else the one read here.
        let gate = self.config_gate();
        let file = self
            .shown_config()
            .map(|c| c.path.clone())
            .filter(|s| !s.is_empty())
            .or_else(|| reference.map(|r| r.path.to_string()))
            .unwrap_or_else(|| "the local config".into());
        let local = self.dash.is_local();
        let foreign = self.config_foreign();
        let config = match (&gate, &self.dash.answer, self.shown_config()) {
            (Ok(()), _, _) => format!("{file} · saved through synaps-dash"),
            (Err(why), Answer::Up, Some(_)) => format!("{file} · CONFIG read-only: {why}"),
            (_, Answer::Down(Fail::Token), _) => "synaps-dash token changed: reading its URL file again · CONFIG read-only".into(),
            (_, Answer::Down(e), _) if !local => format!("{} · values unknown", self.fail_text(e)),
            // N-M1: the dash answers for another daemon (avante's dash read
            // for a forwarded jade): its values are not this daemon's.
            (_, _, None) if !local && foreign.is_some() => format!("values unknown · {}", foreign.unwrap_or_default()),
            (Err(why), _, _) if local => format!("read from {file} · CONFIG read-only: {why}"),
            (Err(why), _, _) => format!("values unknown · CONFIG read-only: {why}"),
        };
        let source = match reference {
            Some(Reference { path, values: Ok(_) }) => format!("values from {path}"),
            Some(Reference { path, values: Err(e) }) => format!("{path} could not be read ({e}): —"),
            None if self.dash.is_local() => "reading the local config".to_string(),
            None => "a remote daemon's values: —".to_string(),
        };
        [
            connection,
            format!("saved on this machine · {path}"),
            session,
            config,
            format!("67 keys · edit with /settings in the TUI on the daemon's machine · {source}"),
            "read-only · keys and installs are managed in the TUI · never a key".into(),
            "read-only · keys and installs are managed in the TUI".into(),
        ]
    }

    /// The rows built again if what they read may have changed, then the
    /// list's items, the list told what changed (a new query: from the top).
    fn settings_sync(&self, cx: &App) {
        let mut b = self.settings.view.borrow_mut();
        let v = b.get_or_insert_with(SettingsView::new);
        // A few fields hashed, no text made: any route that draws the pane
        // again sees what changed.
        let at = (self.settings.stamp.get(), self.settings.more_open, self.view_inputs(crate::tabs::Kind::Settings), v.scope);
        if v.built == Some(at) {
            return;
        }
        v.built = Some(at);
        let SettingsView { inv, results, list, search, writes, reference, query, scope, listed, .. } = v;
        let (facts, connection) = self.connection_facts();
        let session = self.session_source();
        let gate = self.config_gate();
        let sending = |k: &str| writes.sending(k);
        let src = Sources {
            facts,
            app: self.app_values(cx),
            session: session.as_ref(),
            config: self.shown_config(),
            gate: gate.as_ref().map(|_| ()).map_err(String::as_str),
            version: self.daemon_version(),
            reference: reference.as_ref(),
            sending: &sending,
            lines: self.lines(connection, reference.as_ref()),
        };
        inv.build(&src);
        inv.bind(self.settings.bound, crate::settings_effect::split_evidence(self.app_settings.split_file, self.app_settings.split));
        let mut old = [Item::Nothing; MAX_ITEMS];
        let n_old = results.items.len();
        for (o, e) in old.iter_mut().zip(&results.items) {
            *o = e.item;
        }
        let config = self.shown_config();
        results.of_in(inv, search, self.settings.more_open, *scope, |r| {
            let i = usize::from(r.id.ix).checked_sub(9 + crate::settings_rows::MAX_PROVIDERS)?;
            config.filter(|_| r.section == Section::Plugins).and_then(|c| c.plugins.get(i)).map(|p| p.description.as_str())
        });
        let n = results.items.len();
        v.hint.set((mean(results, v.row.get()), v.hint.get().1));
        // A new query or a new scope: from the top. The list holds the
        // items and, last, the room after them ([`SettingsView::room`]).
        if *search.query() != *query || *scope != *listed || list.item_count() != n_old + 1 {
            (*query, *listed) = (*search.query(), *scope);
            list.reset(n + 1);
            (v.glide, v.landing) = (None, None);
            v.room.set(0.);
            return v.hint(None);
        }
        let pre = old[..n_old].iter().zip(&results.items).take_while(|(o, e)| **o == e.item).count();
        let room = n_old.min(n) - pre;
        let suf = old[..n_old].iter().rev().zip(results.items.iter().rev()).take(room).take_while(|(o, e)| **o == e.item).count();
        if pre + suf < n_old.max(n) {
            // A landing on a head inside what changed, the head still there
            // (Shady #122 R4-P3-1): an item's identity is its head's, not its
            // place (a provider added renumbers the plugins' rows after it,
            // so one splice of what changed holds Plugins' head). The head
            // re-found, the change is two splices round it, the later first:
            // the head keeps its height, the list's top on it keeps its
            // offset (gpui-pre 0.3.12 `list.rs:525–538`: a splice wholly
            // before the top moves it with the items; one holding it would
            // put it at the splice's start), and the landing stays held.
            let kept = v.landing.filter(|&t| v.glide.is_none() && (pre..n_old - suf).contains(&t)).and_then(|t| {
                let item = old[t];
                let at =
                    (!matches!(item, Item::Row(_) | Item::Nothing)).then(|| results.items.iter().position(|e| e.item == item)).flatten()?;
                (pre..n - suf).contains(&at).then_some((t, at))
            });
            match kept {
                Some((t, at)) => {
                    list.splice(t + 1..n_old - suf, n - suf - (at + 1));
                    list.splice(pre..t, at - pre);
                    v.landing = Some(at);
                }
                None => {
                    list.splice(pre..n_old - suf, n - pre - suf);
                    // A jump and the items that changed (Shady #122 R3's
                    // follow-up): on its way, it stops ([`SettingsView::stop`]).
                    // Landed on an item past them: the same item, moved with
                    // them, as the list's top moved, still held. Landed in
                    // them, its item gone: the landing with it.
                    if v.glide.is_some() {
                        v.stop();
                    } else if let Some(t) = v.landing {
                        v.landing = if t < pre { Some(t) } else { (t >= n_old - suf).then(|| t + n - n_old) };
                    }
                }
            }
            v.hint(None);
        }
    }

    // ── the page ───────────────────────────────────────────────────────

    /// The Settings view, `pane` px wide and `height` tall. Reads, never
    /// changes, the app (but for the rows it builds when their sources
    /// changed, and a gliding jump's step).
    pub(crate) fn render_settings(&self, pane: f32, height: f32, p: &Palette, cx: &ViewCx) -> AnyElement {
        self.fx.pane_renders.set(self.fx.pane_renders.get() + 1);
        let g = Geo::of(pane, height);
        if let Some(v) = self.settings.view.borrow().as_ref() {
            v.row.set(g.row_guess());
        }
        self.settings_sync(cx);
        let g = g.fit(self.settings.view.borrow().as_ref().map_or([0; 4], |v| v.results.scopes));
        self.glide_step();
        let list_state = self.settings.view.borrow().as_ref().map(|v| {
            v.hold_room();
            v.list.clone()
        });
        let list_state = list_state.expect("the view, synced");
        let weak = cx.weak();
        let palette = *p;
        let items = {
            let weak = weak.clone();
            list(list_state.clone(), move |ix, _window, cx| {
                let Some(app) = weak.upgrade() else { return div().into_any_element() };
                let vc = ViewCx::new(weak.clone(), cx);
                let a = app.read(cx);
                a.fx.item_builds.set(a.fx.item_builds.get() + 1);
                #[cfg(test)]
                let at = std::time::Instant::now();
                a.fx.in_pane(Some(crate::views::pane_slot(crate::tabs::Kind::Settings)));
                let el = a.settings_item(ix, g, &palette, &vc);
                a.fx.in_pane(None);
                #[cfg(test)]
                a.fx.build_ns.set(a.fx.build_ns.get() + at.elapsed().as_nanos() as u64);
                el
            })
            .size_full()
        };
        let crumb = {
            let weak = weak.clone();
            crate::sticky::layer(self.fx.clone(), move |b, _window, cx| {
                let app = weak.upgrade()?;
                let a = app.read(cx);
                #[cfg(test)]
                let at = std::time::Instant::now();
                a.fx.in_pane(Some(crate::views::pane_slot(crate::tabs::Kind::Settings)));
                let pinned = a.settings_crumb(b, g, &palette);
                a.fx.in_pane(None);
                #[cfg(test)]
                a.fx.build_ns.set(a.fx.build_ns.get() + at.elapsed().as_nanos() as u64);
                pinned
            })
        };
        // After the list's layout, before the bar reads its length: the room
        // after its end as this layout needs it, laid out in the next frame
        // ([`SettingsView::room`]: `request_animation_frame` notifies the
        // pane drawing); then a new width's items hinted again
        // ([`SettingsView::hint`], which drops this layout's measures).
        let hints = {
            let weak = weak.clone();
            canvas(
                move |_, window, cx| {
                    let Some(app) = weak.upgrade() else { return };
                    let mut refocus = false;
                    if let Some(v) = app.read(cx).settings.view.borrow().as_ref() {
                        let changed = v.room_after_layout();
                        v.hint(Some(f32::from(v.list.viewport_bounds().size.width)));
                        let (moved, again) = v.reveal_field();
                        refocus = again;
                        if changed || moved {
                            window.request_animation_frame();
                        }
                    }
                    // Exact colour…'s field, laid out after a frame that drew
                    // none: its focus back, as this frame ends (Shady #151
                    // R3-01).
                    if refocus {
                        let input = app.read(cx).settings_input.clone();
                        window.defer(cx, move |window, cx| input.update(cx, |s, cx| s.focus(window, cx)));
                    }
                },
                |_, _, _, _| {},
            )
            .absolute()
            .size_0()
        };
        let bar = crate::scrollbar::rows(&list_state, 0., &self.bars.settings);
        // The crumb menu over the list, drawn last: nothing under it takes
        // the pointer. At most as tall as the list's view (8 px short of
        // its foot), in the block's right edge, as wide as the block lets.
        let menu = self.settings.view.borrow().as_ref().is_some_and(|v| v.menu && g.tree.is_none()).then(|| {
            div()
                .absolute()
                .top_0()
                .bottom(px(8.))
                .right(px(pane - g.block.0 - g.block.1))
                .w(px(MENU_W.min(g.block.1)))
                .child(self.crumb_list(p, cx))
        });
        let body = div()
            .relative()
            .flex_1()
            .min_h_0()
            .w_full()
            .child(items)
            .child(hints)
            .child(crumb)
            .child(bar)
            .children(self.settings_tree(g, p, cx))
            .children(menu);
        v_flex()
            .relative()
            .size_full()
            .bg(p.canvas)
            .debug_selector(|| "settings-pane".into())
            .child(self.settings_head(g, p, cx))
            .child(body)
            .child(self.settings_foot(g, p))
            .into_any_element()
    }

    /// The head's height: title, find and scope bar; compact, the title
    /// and the find on one row (PLAN §1.2, §1.3).
    fn head_h(g: Geo) -> f32 {
        (if g.compact { 84. } else { 152. }) + if g.crumb_row { 36. } else { 0. }
    }

    /// The head (PLAN §1.3), over the block: the title and how many
    /// settings there are; the find, a `/` before it and its result count
    /// after; the scope bar. Compact (a pane under 760 tall): the title and
    /// the find on one row.
    fn settings_head(&self, g: Geo, p: &Palette, cx: &ViewCx) -> AnyElement {
        let (note, results, total) = {
            let b = self.settings.view.borrow();
            let v = b.as_ref();
            let q = v.map(|v| v.search.query());
            let found = v.map_or(0, |v| v.results.items.iter().filter(|e| matches!(e.item, Item::Row(_))).count());
            let total = v.map_or(0, |v| v.inv.rows.iter().filter(|r| r.id.scope != Scope::Info).count());
            (q.and_then(|q| q.note()), q.is_some_and(|q| !q.is_blank()).then_some(found), total)
        };
        let field = div()
            .relative()
            .flex_1()
            .min_w_0()
            .child(
                h_flex()
                    .relative()
                    .w_full()
                    .h(px(32.))
                    .px(px(10.))
                    .items_center()
                    .bg(crate::settings_controls::ground(p, false, crate::settings_controls::Under::Rest))
                    .debug_selector(|| "settings-find".into())
                    .child(
                        div()
                            .flex_1()
                            .font_family(crate::fonts::MONO)
                            .text_px(13.)
                            .capture_action(cx.listener(|this, _: &gpui_kit::component::input::Paste, window, cx| {
                                this.field_paste(Field::Find, window, cx)
                            }))
                            .child(gpui_kit::component::input::Input::new(&self.settings_find).appearance(false)),
                    )
                    .children(results.map(|n| {
                        let said: SharedString = if n == 1 { "1 result".into() } else { format!("{n} results").into() };
                        let s = said.clone();
                        mono(said, 12., p.dim).flex_none().debug_selector(move || format!("settings-results = {s}"))
                    })),
            )
            // A query cut to its first 16 words or 256 bytes says so, under
            // the field (taking no room from the page); so does a paste
            // refused, or its history cleared.
            .when_some(self.field_note(Field::Find).map(SharedString::from).or(note.map(SharedString::from)), |d, n| {
                d.child(
                    mono(n.clone(), 12., p.dim)
                        .absolute()
                        .top(px(36.))
                        .right(px(0.))
                        .debug_selector(move || format!("settings-find-note {n}")),
                )
            });
        let search = h_flex()
            .flex_1()
            .min_w_0()
            .h(px(36.))
            .gap(px(12.))
            .items_center()
            .child(mono("/", 13., p.dim).flex_none())
            .child(field)
            .child(self.changed_chip(g.block.1 < 480., p, cx));
        let title = display("Settings", fonts::size::D_L, p.header).flex_none().debug_selector(|| "settings-title".into());
        let rows = if g.compact {
            // A block under 400: the find takes the title's room.
            let row = h_flex().h(px(36.)).gap(px(24.)).items_center();
            v_flex().pt(px(12.)).child(if g.title { row.child(title) } else { row }.child(search))
        } else {
            let summary: SharedString = format!("{total} settings").into();
            let s = summary.clone();
            v_flex()
                .pt(px(20.))
                .gap(px(4.))
                .child(
                    h_flex().h(px(36.)).gap(px(16.)).items_baseline().child(title).child(
                        h_flex()
                            .min_w_0()
                            .gap(px(8.))
                            .items_baseline()
                            .child(mono(summary, 12., p.dim).flex_none().debug_selector(move || format!("settings-summary = {s}")))
                            .children(self.summary_links(p, cx)),
                    ),
                )
                .child(search)
                .child(div().h(px(4.)))
        };
        h_flex()
            .w_full()
            .h(px(Self::head_h(g)))
            .flex_none()
            .pl(px(g.block.0))
            .child(v_flex().w(px(g.block.1)).child(rows).child(self.scope_bar(g, p, cx)))
            .into_any_element()
    }

    /// The scope bar (PLAN §1.3): `All 116 · App 16 · Session 11 · Daemon
    /// 89`, each count its settings' (searching, what it found), the one
    /// chosen in ink over its 2 px `you_bar`. The bar springs to a newly
    /// chosen tab (the segmented recipe, §3.5: each tab's place last frame,
    /// `SNAP_RESPONSE`); at rest, and under Reduced and Off, the tab draws
    /// its own. Narrow, the crumb menu at its right end.
    fn scope_bar(&self, g: Geo, p: &Palette, cx: &ViewCx) -> AnyElement {
        let (chosen, counts, crumb) = {
            let b = self.settings.view.borrow();
            let v = b.as_ref();
            let crumb = v.and_then(|v| v.results.node_at(v.list.logical_scroll_top().item_ix)).map(Node::crumb);
            (v.map_or(ScopeTab::All, |v| v.scope), v.map_or([0; 4], |v| v.results.scopes), crumb)
        };
        let changes = self.settings_changes();
        let fx = &self.fx;
        let sel = ScopeTab::ALL.iter().position(|&t| t == chosen).unwrap_or(0);
        let (bar_x, bar_w, origin) = (SCOPE_X, SCOPE_W, crate::motion::key(SCOPE_AT, 99));
        let places = self.seg_places.borrow();
        let place =
            |i: usize| places.get(&crate::motion::key(SCOPE_AT, i as u64)).zip(places.get(&origin)).map(|(&(x, w), &(o, _))| (x - o, w));
        let moved = fx.changed(SCOPE_AT, sel as u64).is_some_and(|(_, at)| at == fx.now());
        let mut moving = None;
        if let Some((x, w)) = place(sel) {
            if moved && let (Some(x0), Some(w0)) = (fx.spring_at(bar_x), fx.spring_at(bar_w)) {
                fx.spring_jump(bar_x, x0, x, crate::motion::SNAP_RESPONSE);
                fx.spring_jump(bar_w, w0, w, crate::motion::SNAP_RESPONSE);
            }
            let ((bx, mx), (bw, mw)) =
                (fx.spring_held(bar_x, x, crate::motion::SNAP_RESPONSE), fx.spring_held(bar_w, w, crate::motion::SNAP_RESPONSE));
            if mx || mw {
                moving = Some((bx, bw));
            }
        }
        drop(places);
        let sink = self.seg_places.clone();
        let mut tabs = h_flex().relative().flex_none().h_full().gap(px(g.tab_gap)).items_stretch().child({
            let sink = sink.clone();
            canvas(move |b, _, _| _ = sink.borrow_mut().insert(origin, (f32::from(b.origin.x), f32::from(b.size.width))), |_, _, _, _| {})
                .absolute()
                .inset_0()
        });
        for (i, (tab, n)) in ScopeTab::ALL.into_iter().zip(counts).enumerate() {
            let on = tab == chosen;
            let label = tab.label();
            let key = crate::motion::key(SCOPE_AT, i as u64);
            let sink = sink.clone();
            let place =
                canvas(move |b, _, _| _ = sink.borrow_mut().insert(key, (f32::from(b.origin.x), f32::from(b.size.width))), |_, _, _, _| {})
                    .absolute()
                    .inset_0();
            tabs = tabs.child(
                h_flex()
                    .id(("settings-scope", i))
                    .debug_selector(move || format!("settings-scope {label}"))
                    .relative()
                    .gap(px(6.))
                    .items_center()
                    .cursor_pointer()
                    .child(place)
                    .child(mono(label, 13., if on { p.ink } else { p.prose }))
                    .child(mono(n.to_string(), 13., p.dim).debug_selector(move || format!("settings-scope-count {label} = {n}")))
                    .when(changes.in_scope(tab), |d| d.child(Self::changed_mark(format!("settings-scope-mark {label}"), p)))
                    .when(on && moving.is_none(), |d| {
                        d.child(
                            div()
                                .absolute()
                                .bottom_0()
                                .left_0()
                                .right_0()
                                .h(px(2.))
                                .bg(p.you_bar)
                                .debug_selector(move || format!("settings-scope-bar {label}")),
                        )
                    })
                    .hover(|d| d.text_color(p.ink))
                    .on_click(cx.listener(move |this, _, _, cx| this.settings_scope(tab, cx))),
            );
        }
        // Over the tabs on its way.
        let tabs = tabs.children(moving.map(|(x, w)| {
            div().absolute().bottom_0().left(px(x)).w(px(w)).h(px(2.)).bg(p.you_bar).debug_selector(|| "settings-scope-bar".into())
        }));
        let menu = (g.tree.is_none()).then(|| {
            let words: SharedString = crumb.unwrap_or_default().into();
            let said = words.clone();
            // Where its button is: a press on it is its own (it toggles),
            // not the open menu's outside ([`Self::crumb_list`]).
            let at = self.settings.view.borrow().as_ref().map(|v| v.menu_at.clone());
            h_flex()
                .id("settings-crumb-menu")
                .debug_selector(|| "settings-crumb-menu".into())
                .relative()
                .h(px(28.))
                .min_w_0()
                .max_w(px(MENU_W))
                .when(!g.crumb_row, |d| d.ml(px(16.)))
                .when(g.crumb_row, |d| d.flex_1())
                .px(px(10.))
                .gap(px(8.))
                .items_center()
                .bg(crate::settings_controls::ground(p, false, crate::settings_controls::Under::Rest))
                .cursor_pointer()
                .hover(|d| d.bg(crate::settings_controls::ground(p, false, crate::settings_controls::Under::Hover)))
                .child(
                    sans(words, 13., 20., p.ctl_fg)
                        .min_w_0()
                        .overflow_hidden()
                        .text_ellipsis()
                        .whitespace_nowrap()
                        .debug_selector(move || format!("settings-crumb-menu-words = {said}")),
                )
                .child(mono("▾", 13., p.ctl_dim).flex_none())
                .children(at.map(|at| canvas(move |b, _, _| at.set(Some(b)), |_, _, _, _| {}).absolute().inset_0()))
                // A press on it takes no focus from a field being edited
                // (it would close it): the menu opens over the field.
                .on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default())
                .on_click(cx.listener(|this, _, _, cx| this.settings_menu(cx)))
        });
        // Past their least gap, the tabs scroll sideways in the block.
        let tabs = match g.tabs_scroll {
            true => div().id("settings-scope-tabs").flex_1().min_w_0().h_full().overflow_x_scroll().child(tabs).into_any_element(),
            false => tabs.into_any_element(),
        };
        let bar = h_flex().w_full().h(px(36.)).flex_none().items_center().border_b_1().border_color(p.hair).child(tabs);
        // Narrow and tight, the menu's row under the tabs'.
        let bar = match (menu, g.crumb_row) {
            (Some(m), true) => v_flex().w_full().child(bar).child(h_flex().w_full().h(px(36.)).items_center().justify_end().child(m)),
            (Some(m), false) => v_flex().w_full().child(bar.child(div().flex_1().min_w_0()).child(m)),
            (None, _) => v_flex().w_full().child(bar),
        };
        bar.flex_none().debug_selector(|| "settings-scopes".into()).into_any_element()
    }

    /// The foot (PLAN §1.2), under the block: what failed to save (PR 5's
    /// notes), else all saved; and the keys a field takes while one is
    /// open (the list's own keys come with them, PR 9).
    fn settings_foot(&self, g: Geo, p: &Palette) -> AnyElement {
        let keys = [&self.settings.app_note, &self.settings.panels_note].into_iter().flatten().fold(0u16, |k, n| k | n.keys);
        let n = keys.count_ones();
        let text: SharedString = if n == 0 { "all saved".into() } else { format!("{n} not saved").into() };
        let said = text.clone();
        let hints = self.settings.editing.is_some().then(|| mono("Enter apply · Esc cancel", 12., p.dim));
        h_flex()
            .w_full()
            .flex_none()
            .h(px(28.))
            .pl(px(g.block.0))
            .child(
                h_flex()
                    .w(px(g.block.1))
                    .h_full()
                    .items_center()
                    .border_t_1()
                    .border_color(p.hair)
                    .child(mono(text, 12., if n == 0 { p.dim } else { p.err }).debug_selector(move || format!("settings-foot = {said}")))
                    .child(div().flex_1())
                    .children(hints),
            )
            .into_any_element()
    }

    /// The tree (PLAN §1.4), left of the list in a pane of 880 px and
    /// more: each group the scope lists and its categories, with counts
    /// (searching, what each found; none, dim); a click jumps the list
    /// there. The 2 px `you_mark` bar on the category at the list's top
    /// springs in y to a new one (`SNAP_RESPONSE`; at once under Reduced
    /// and Off). It scrolls on its own when it is taller than the pane.
    fn settings_tree(&self, g: Geo, p: &Palette, cx: &ViewCx) -> Option<AnyElement> {
        let (x, w) = g.tree?;
        let (tree, top, searching) = {
            let b = self.settings.view.borrow();
            let v = b.as_ref()?;
            let top = v.results.node_at(v.list.logical_scroll_top().item_ix);
            (Tree::of(&v.results, v.scope), top, !v.search.query().is_blank())
        };
        let on = top.and_then(|t| tree.entries().iter().position(|(n, ..)| *n == t));
        let fx = &self.fx;
        let origin = crate::motion::key(TREE_AT, 999);
        let places = self.seg_places.borrow();
        let place =
            |i: usize| places.get(&crate::motion::key(TREE_AT, i as u64)).zip(places.get(&origin)).map(|(&(y, h), &(o, _))| (y - o, h));
        let moved = on.and_then(|i| fx.changed(TREE_AT, i as u64)).is_some_and(|(_, at)| at == fx.now());
        let mut moving = None;
        if let Some((y, h)) = on.and_then(place) {
            if moved && let (Some(y0), Some(h0)) = (fx.spring_at(TREE_Y), fx.spring_at(TREE_H)) {
                fx.spring_jump(TREE_Y, y0, y, crate::motion::SNAP_RESPONSE);
                fx.spring_jump(TREE_H, h0, h, crate::motion::SNAP_RESPONSE);
            }
            let ((by, my), (bh, mh)) =
                (fx.spring_held(TREE_Y, y, crate::motion::SNAP_RESPONSE), fx.spring_held(TREE_H, h, crate::motion::SNAP_RESPONSE));
            if my || mh {
                moving = Some((by, bh));
            }
        }
        drop(places);
        let sink = self.seg_places.clone();
        let mut list = v_flex().relative().w_full().pt(px(16.)).pb(px(16.)).child({
            let sink = sink.clone();
            canvas(move |b, _, _| _ = sink.borrow_mut().insert(origin, (f32::from(b.origin.y), f32::from(b.size.height))), |_, _, _, _| {})
                .absolute()
                .inset_0()
        });
        for (i, &(node, count, depth)) in tree.entries().iter().enumerate() {
            let sink = sink.clone();
            let key = crate::motion::key(TREE_AT, i as u64);
            let place = canvas(
                move |b, _, _| _ = sink.borrow_mut().insert(key, (f32::from(b.origin.y), f32::from(b.size.height))),
                |_, _, _, _| {},
            )
            .absolute()
            .inset_0();
            list =
                list.child(self.tree_entry(node, count, depth, (on == Some(i)).then_some(moving.is_none()), searching, p, cx).child(place));
        }
        let list = list.children(moving.map(|(y, h)| {
            div().absolute().left_0().top(px(y)).w(px(2.)).h(px(h)).bg(p.you_mark).debug_selector(|| "settings-tree-bar".into())
        }));
        Some(
            div()
                .id("settings-tree")
                .debug_selector(|| "settings-tree".into())
                .absolute()
                .top_0()
                .bottom_0()
                .left(px(x))
                .w(px(w))
                .overflow_y_scroll()
                .child(list)
                .into_any_element(),
        )
    }

    /// A tree entry (the tree's, or the crumb menu's): its words and count,
    /// a jump on its click. `bar`: the list's top is in it (`true`: its bar
    /// drawn here, at rest). Its selectors: `settings-tree <words>`, and
    /// for a section's the index's (`settings-index <section>`) it took the
    /// place of.
    #[allow(clippy::too_many_arguments)]
    fn tree_entry(&self, node: Node, count: u16, depth: u8, bar: Option<bool>, searching: bool, p: &Palette, cx: &ViewCx) -> Div {
        let words = node.words();
        let (said, bar_said, mark_said) = (words.clone(), words.clone(), words.clone());
        let label: SharedString = match node {
            Node::Section(s) => s.label().into(),
            Node::Sub(x) => x.label().into(),
            Node::Cat(c) => c.label().into(),
        };
        let index = match node {
            Node::Section(s) => Some(s.ix()),
            _ => None,
        };
        let dim = searching && count == 0;
        let color = match (bar.is_some(), dim) {
            (_, true) => p.dim,
            (true, false) => p.ink,
            (false, false) => {
                if depth == 0 {
                    p.prose
                } else {
                    p.dim
                }
            }
        };
        let count = (node != Node::Section(Section::Connection)).then(|| mono(count.to_string(), 12., p.dim).flex_none());
        let rest_bar = bar.filter(|&b| b).map(|_| {
            let bar = crate::glyph::bar(p.you_mark).debug_selector(move || format!("settings-tree-bar {bar_said}"));
            match index {
                Some(ix) => div().absolute().inset_0().debug_selector(move || format!("settings-index-bar {ix}")).child(bar),
                None => div().absolute().inset_0().child(bar),
            }
        });
        let entry = h_flex()
            .id(SharedString::from(format!("settings-tree-{words}")))
            .debug_selector(move || format!("settings-tree {said}"))
            .relative()
            .w_full()
            .h(px(ENTRY))
            .pl(px(12. + 14. * f32::from(depth)))
            .pr(px(8.))
            .gap(px(8.))
            .items_center()
            .cursor_pointer()
            .children(rest_bar)
            .child(sans(label, 13., 20., color).flex_1().min_w_0().overflow_hidden().text_ellipsis())
            .children(count)
            .when(self.settings_changes().in_node(node), |d| d.child(Self::changed_mark(format!("settings-tree-mark {mark_said}"), p)))
            .hover(|d| d.bg(p.raised))
            .on_click(cx.listener(move |this, _, _, cx| this.settings_tree_jump(node, cx)));
        match index {
            Some(ix) => div().relative().w_full().debug_selector(move || format!("settings-index {ix}")).child(entry),
            None => div().relative().w_full().child(entry),
        }
    }

    /// The narrow crumb menu, open (PLAN §1.2): the tree's entries, as
    /// tall as the list's view at most (taller, it scrolls); one picked
    /// jumps there and closes it, and its button closes it too, as a press
    /// outside it does ([`AppView::settings_menu_out`]) and Escape.
    fn crumb_list(&self, p: &Palette, cx: &ViewCx) -> AnyElement {
        let (tree, top, searching) = {
            let b = self.settings.view.borrow();
            let Some(v) = b.as_ref() else { return div().into_any_element() };
            (Tree::of(&v.results, v.scope), v.results.node_at(v.list.logical_scroll_top().item_ix), !v.search.query().is_blank())
        };
        let mut list = v_flex().py(px(6.));
        for &(node, count, depth) in tree.entries() {
            list = list.child(self.tree_entry(node, count, depth, (top == Some(node)).then_some(true), searching, p, cx));
        }
        div()
            .id("settings-crumb-list")
            .debug_selector(|| "settings-crumb-list".into())
            .w_full()
            .max_h_full()
            .overflow_y_scroll()
            .bg(p.raised)
            .border_1()
            .border_color(p.hair)
            .occlude()
            .on_mouse_down_out(cx.listener(|this, e: &MouseDownEvent, _, cx| this.settings_menu_out(e.position, cx)))
            .child(list)
            .into_any_element()
    }

    /// The crumb pinned over the list (PLAN §3.5): the section, and the
    /// category, of the list's top, on an opaque band that takes the
    /// pointer but not the wheel. Placed after the list's layout, in the
    /// same frame: placement, not motion.
    fn settings_crumb(&self, b: Bounds<Pixels>, g: Geo, p: &Palette) -> Option<crate::sticky::Pinned> {
        if !band_pins(f32::from(b.size.height)) {
            return None;
        }
        let (crumb, section, y) = self.crumb_at(b.top())?;
        let line = self.settings.view.borrow().as_ref()?.inv.lines[section.ix()].clone();
        let said = crumb.clone();
        let band = h_flex()
            .absolute()
            .left(px(g.left))
            .top(px(y))
            .w(px(g.col))
            .h(px(BAND))
            .gap(px(16.))
            .items_center()
            .bg(p.canvas)
            .border_b_1()
            .border_color(p.hair)
            // It hides live rows: nothing under it is clicked or hovered.
            .block_mouse_except_scroll()
            .debug_selector(move || format!("settings-crumb {said}"))
            .child(display(crumb, 15., p.header).flex_shrink(1.).min_w_0().overflow_hidden().text_ellipsis())
            .child(mono(line, 12., p.dim).flex_1().min_w_0().overflow_hidden().text_ellipsis());
        let cover = Bounds::from_corners(
            point(b.left() + px(g.left), b.top() + px(y.max(0.))),
            point(b.left() + px(g.left + g.col), b.top() + px(y + BAND)),
        );
        Some(crate::sticky::Pinned { el: div().size_full().child(band).into_any_element(), cover: Some(cover) })
    }

    /// The crumb as the list was last laid out (its top at window `top`):
    /// its words, its section, and its y from the list's top.
    fn crumb_at(&self, top: Pixels) -> Option<(SharedString, Section, f32)> {
        let view = self.settings.view.borrow();
        let v = view.as_ref()?;
        let mut heads = [0usize; 48];
        let mut n = 0;
        for h in v.results.heads().take(heads.len()) {
            heads[n] = h;
            n += 1;
        }
        let first = v.list.logical_scroll_top().item_ix;
        let at = |i: usize| v.list.bounds_for_item(i).map(|r| f32::from(r.top() - top));
        let Pin { item, y } = crate::settings_rows::place_head(&heads[..n], first, at, 0., BAND)?;
        let (section, cat) = match v.results.items.get(item)?.item {
            Item::Head(s) => (s, None),
            Item::Cat(s, c) => (s, Some(c.label())),
            Item::Sub(s, x) => (s, Some(x.label())),
            _ => return None,
        };
        let crumb: SharedString = match cat {
            Some(c) => format!("{} › {c}", section.label()).into(),
            None => section.label().into(),
        };
        Some((crumb, section, y))
    }

    /// The list's item `ix`, in the column.
    fn settings_item(&self, ix: usize, g: Geo, p: &Palette, cx: &ViewCx) -> AnyElement {
        let (entry, drawn, line, said) = {
            let view = self.settings.view.borrow();
            let Some(v) = view.as_ref() else { return div().into_any_element() };
            if ix == v.results.items.len() {
                let h = v.room.get();
                return div().w_full().h(px(h)).debug_selector(move || format!("settings-room {h}")).into_any_element();
            }
            let Some(&e) = v.results.items.get(ix) else { return div().into_any_element() };
            let first = ix == 0 || matches!(v.results.items[ix - 1].item, Item::Head(_) | Item::Cat(..) | Item::Sub(..));
            let drawn = match e.item {
                Item::Row(i) => {
                    let row = v.inv.rows[usize::from(i)].clone();
                    let mut hits = [Hit::default(); find::HITS_PER_ROW];
                    let found = v.search.hits_of(e.found);
                    let n = found.len().min(hits.len());
                    hits[..n].copy_from_slice(&found[..n]);
                    let open = v.open == Some(row.slot());
                    Some(Drawn { row, hits, n, open, first })
                }
                _ => None,
            };
            let line = match e.item {
                Item::Head(s) => Some(v.inv.lines[s.ix()].clone()),
                _ => None,
            };
            (e, drawn, line, v.search.query().text().to_string())
        };
        let inner = match (entry.item, drawn) {
            (Item::Head(s), _) => self.section_head(s, line.unwrap_or_default(), p, cx),
            (Item::Cat(_, c), _) => Self::cat_head(c.label(), p),
            (Item::Sub(_, x), _) => Self::cat_head(x.label(), p),
            (Item::Empty(s), _) => {
                let text = match (s, self.shown_config()) {
                    (Section::Providers, Some(_)) => "No providers configured.",
                    (Section::Plugins, Some(_)) => "No plugins installed.",
                    _ => crate::usage::NONE,
                };
                sans(text, 13., 20., p.dim).py(px(8.)).into_any_element()
            }
            (Item::Over(s), _) => {
                let n = self.settings.view.borrow().as_ref().map_or(0, |v| v.inv.over_in(s));
                let (cap, what) = match s {
                    Section::Providers => (crate::settings_rows::MAX_PROVIDERS, if n == 1 { "provider" } else { "providers" }),
                    _ => (crate::settings_rows::MAX_PLUGINS, if n == 1 { "plugin" } else { "plugins" }),
                };
                let text = format!("and {n} more {what}, past the list's {cap}: not listed, not searched");
                let ix = s.ix();
                let said = text.clone();
                sans(text, 13., 20., p.dim).py(px(8.)).debug_selector(move || format!("over {ix} = {said}")).into_any_element()
            }
            (Item::Nothing, _) => sans(format!("Nothing matches “{said}”."), 13., 20., p.dim)
                .pt(px(40.))
                .debug_selector(move || format!("settings-nothing {said}"))
                .into_any_element(),
            (Item::Row(_), Some(d)) => self.row_item(d, g, p, cx),
            (Item::Row(_), None) => div().into_any_element(),
        };
        h_flex().w_full().pl(px(g.left)).child(div().w(px(g.col)).flex_none().child(inner)).into_any_element()
    }

    /// A category's head: 36 tall (the band's height: a tree jump puts it
    /// where the band goes), its label over a hairline.
    fn cat_head(label: &'static str, p: &Palette) -> AnyElement {
        h_flex()
            .h(px(BAND))
            .items_end()
            .pb(px(6.))
            .border_b_1()
            .border_color(p.hair)
            .debug_selector(move || format!("cat {label}"))
            .child(display(label, 15., p.header))
            .into_any_element()
    }

    fn section_head(&self, s: Section, line: SharedString, p: &Palette, cx: &ViewCx) -> AnyElement {
        let ix = s.ix();
        let said = line.clone();
        let more = s == Section::More;
        let open = self.settings.more_open || self.settings.view.borrow().as_ref().is_some_and(|v| !v.search.query().is_blank());
        let head = h_flex()
            .id(("group-head", ix))
            .debug_selector(move || format!("group {ix}"))
            .gap(px(10.))
            .items_baseline()
            .when(more, |d| {
                d.cursor_pointer()
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.settings.more_open = !this.settings.more_open;
                        this.views_changed(cx);
                    }))
                    .child(mono(if open { "−" } else { "+" }, 13., p.dim))
            })
            .child(display(s.label(), 17., p.header));
        v_flex()
            .pt(px(32.))
            .pb(px(8.))
            .gap(px(4.))
            .child(head)
            .child(mono(line, 12., p.dim).whitespace_normal().debug_selector(move || format!("group-line {ix} = {said}")))
            .into_any_element()
    }

    // ── rows ───────────────────────────────────────────────────────────

    /// A row, closed or open: the gutter (where it writes, when this app
    /// saved it), its label, key and help, its control and what is under it.
    fn row_item(&self, d: Drawn, g: Geo, p: &Palette, cx: &ViewCx) -> AnyElement {
        let r = &d.row;
        let hits = &d.hits[..d.n];
        if r.id.scope == Scope::Info {
            // Under 640, its label takes at most 2/5 of the body.
            let label = if g.stack { ((g.col - g.gutter) * 0.4).floor().min(180.) } else { 180. };
            return self.fact_row(r, hits, d.first, d.open, (g.gutter, label), p, cx);
        }
        let d_open = d.open;
        let (control_el, under, open, at) = match r.id.scope {
            Scope::App => self.app_row(r, d.open, g, p, cx),
            Scope::Session => self.session_row(r, p),
            _ if r.section == Section::More => (self.reference_control(r, p), Vec::new(), Vec::new(), None),
            _ => self.config_row(r, d.open, p, cx),
        };
        let key = r.key;
        // Its help: all of it when open, wrapping; closed, one line of it
        // ([`closed_help`]), and what that line shows of it ([`cut_line`]).
        // Its selector says the text it was handed (`said`, tests).
        let (said, help, help_runs): (SharedString, SharedString, Runs) = match d.open {
            true => (r.help.into(), r.help.into(), Runs::of(hits, find::HELP, 0, r.help.len(), 0)),
            false => {
                let (said, runs) = closed_help(r.help, hits, g.fit_chars());
                let (line, runs) = cut_line(said.clone(), runs, g.lead(), cx);
                (said, line, runs)
            }
        };
        #[cfg(test)]
        if let Some(v) = self.settings.view.borrow().as_ref()
            && let Some(h) = v.helps.borrow_mut().as_mut()
        {
            h.insert(key, (said.to_string(), help.to_string(), help_runs.iter().collect()));
        }
        let (label_runs, key_runs) = (Runs::of(hits, find::LABEL, 0, r.label.len(), 0), Runs::of(hits, find::KEY, 0, r.key.len(), 0));
        let id = row_name(r);
        let name: SharedString = key.into();
        let tag = r.effect.filter(|_| r.id.scope == Scope::Daemon && r.lock.is_none()).map(crate::settings_effect::Effect::word);
        let slot = r.slot();
        let lock = r.lock;
        // The gutter: where it writes, and when this app saved it (`13:58`;
        // its selector in the receipt's words, `saved 13:58`, as PR 5's).
        let gutter =
            v_flex().w(px(g.gutter)).flex_none().pt(px(3.)).gap(px(2.)).child(mono(r.id.scope.word(), 12., p.dim)).children(at.map(|at| {
                let said = at.clone();
                mono(at, 12., p.dim).debug_selector(move || format!("saved-at {key} = saved {said}"))
            }));
        let lead_line = v_flex()
            .id("help")
            .debug_selector(move || format!("help {key}"))
            .flex_1()
            .min_w_0()
            .gap(px(2.))
            .cursor_pointer()
            .on_click(cx.listener(move |this, _, _, cx| this.settings_open(slot, cx)))
            .child(
                h_flex()
                    .gap(px(10.))
                    .items_baseline()
                    .when(!label_runs.is_empty() || !key_runs.is_empty(), |d| {
                        let name = name.clone();
                        d.debug_selector(move || format!("hit-{name}"))
                    })
                    .min_w_0()
                    .child(
                        lit(sans_in(14., 22., p.ink), r.label.into(), label_runs, p.you, Some((name.clone(), "label")))
                            .flex_none()
                            .whitespace_nowrap(),
                    )
                    .when(!key.is_empty(), |d| {
                        d.child(
                            lit(mono_in(12., p.dim), key.into(), key_runs, p.you, Some((name.clone(), "key"))).min_w_0().text_ellipsis(),
                        )
                    }),
            )
            .when(!r.help.is_empty(), |d| {
                // Closed, one line, cut to it already ([`cut_line`]); the
                // text system's `…` only should the line be narrower.
                let text = lit(sans_in(13., 20., p.dim), help, help_runs, p.you, None);
                let text = match d_open {
                    true => text.whitespace_normal(),
                    false => text.whitespace_nowrap().text_ellipsis(),
                };
                d.child(text.debug_selector(move || format!("help-text {key} = {said}")))
            });
        // Its meta (PLAN §1.6.1): when a change takes effect, or on a
        // read-only row its short reason. Wide, a column right of the
        // control; else under it.
        let meta: Option<(SharedString, AnyElement)> = match (lock, tag) {
            (Some(l), _) => Some((l.short().into(), mono(l.short(), 12., p.dim).into_any_element())),
            (None, Some(t)) => Some((t.into(), mono(t, 12., p.dim).debug_selector(move || format!("tag {key} = {t}")).into_any_element())),
            _ => None,
        };
        let meta = meta.map(|(said, el)| div().flex().whitespace_normal().debug_selector(move || format!("meta {key} = {said}")).child(el));
        // Its default (PLAN §1.6.1, §2.3), and its ↺ (PR 8). Under 640 a
        // closed row has no room for it: its open row says it.
        let def = self.default_said(r, cx).filter(|_| !g.stack || d.open).map(|d| {
            let said = d.clone();
            mono(d, 12., p.dim).min_w_0().overflow_hidden().text_ellipsis().debug_selector(move || format!("default {key} = {said}"))
        });
        let reset = self.reset_el(r, d.open, p, cx);
        // The control column (PLAN §1.2): its width, what's in it wrapping
        // or cut there; under 640, the body's.
        let control = match g.stack {
            true => div().w_full().min_w_0(),
            false => div().flex_none().w(px(g.control)),
        };
        let control = control.flex().flex_col().gap(px(4.)).child(control_el);
        let (control, beside) = match (meta.is_some() || def.is_some() || reset.is_some(), g.meta) {
            // Wide: the meta column, its effect (or reason) over its default
            // (that alone, two lines at most), the ↺ at its right.
            (true, true) => {
                let lone = meta.is_none();
                let def = def.map(|d| if lone { d.whitespace_normal().line_clamp(2) } else { d.whitespace_nowrap() }.line_height(px(16.)));
                let words = v_flex().flex_1().min_w_0().children(meta).children(def);
                (
                    control.items_end(),
                    Some(h_flex().w(px(140.)).flex_none().pt(px(4.)).gap(px(6.)).items_start().child(words).children(reset)),
                )
            }
            // Under the control, on the help's line: 28 and 16, the label's
            // and the help's 44 (a closed row's two lines, PLAN §1.6.1). The
            // effect (or reason) at the column's right, as before; the ↺
            // and the default before it.
            (true, false) => {
                let def = def.map(|d| d.whitespace_nowrap().flex_shrink(1.).line_height(px(16.)));
                let line = h_flex().max_w_full().min_w_0().h(px(16.)).gap(px(6.)).items_center().children(reset).children(def);
                let line = line.children(meta.map(|m| m.flex_none().line_height(px(16.))));
                (control.items_end().gap(px(0.)).child(line), None)
            }
            (false, true) => (control.items_end(), Some(div().w(px(140.)).flex_none())),
            (false, false) => (control.items_end(), None),
        };
        let line = if g.stack {
            v_flex().w_full().gap(px(8.)).child(lead_line).child(control.items_start())
        } else {
            h_flex().w_full().gap(px(24.)).items_start().child(lead_line).child(control).children(beside)
        };
        // Read-only: its full reasons, open.
        // The gate's whole sentence from its source ([`Self::config_gate`]),
        // for this draw: the inventory keeps a preview cut at 256 B
        // (Shady #118 R2-B2b).
        let reasons = lock.filter(|_| d.open).map(|l| {
            let gate = matches!(l, Lock::Gate).then(|| self.config_gate().err()).flatten();
            let full = l.full(key, gate.as_deref().or(self.settings.view.borrow().as_ref().and_then(|v| v.inv.gate.as_deref())));
            let said = full.clone();
            h_flex()
                .gap(px(8.))
                .items_start()
                .child(crate::glyph::session_mark(State::Locked, crate::glyph::Ground::Canvas, p))
                .child(mono(full, 12., p.dim).whitespace_normal().flex_1().min_w_0())
                .debug_selector(move || format!("reason {key} = {said}"))
        });
        let whole = d.open.then(|| self.whole_of(r, &id, p, cx)).flatten();
        let writes = d.open.then(|| self.write_block(r, p, cx)).flatten();
        let body = v_flex()
            .flex_1()
            .min_w_0()
            .gap(px(2.))
            .child(line)
            .children(under)
            .children(reasons)
            .children(whole)
            .children(writes)
            .children(open);
        // Set explicitly (PLAN §1.6.1, §2.3): a 2 px `you_bar` at the
        // gutter's right edge, the row's full height. The only mark.
        let bar = r.changed().then(|| {
            div()
                .absolute()
                .top_0()
                .bottom_0()
                .left(px(g.gutter - 8.))
                .w(px(2.))
                .bg(p.you_bar)
                .debug_selector(move || format!("changed {key}"))
        });
        h_flex()
            .debug_selector(move || format!("row {id}"))
            .id(SharedString::from(format!("settings-row-{}-{}", r.id.scope.word(), r.id.ix)))
            .group(crate::settings_changed::ROW_GROUP)
            .relative()
            .w_full()
            .min_h(px(ROW_MIN))
            .py(px(10.))
            .items_start()
            .when(!d.first, |d| d.border_t_1().border_color(p.hair))
            .when(d.open, |d| d.bg(p.raised))
            .children(bar)
            .child(gutter)
            .child(body)
            .into_any_element()
    }

    /// A fact (Connection, a provider, a plugin): its label and value. A
    /// click opens it: its name and value whole, where its row cut them.
    #[allow(clippy::too_many_arguments)]
    fn fact_row(
        &self,
        r: &RowState,
        hits: &[Hit],
        first: bool,
        open: bool,
        (gutter, label_w): (f32, f32),
        p: &Palette,
        cx: &ViewCx,
    ) -> AnyElement {
        let label: SharedString = r.name.as_ref().map_or_else(|| r.label.into(), |n| SharedString::from(n.to_string()));
        let value = r.shown.clone();
        let (lr, vr) = (Runs::of(hits, find::LABEL, 0, label.len(), 0), Runs::of(hits, find::VALUE, 0, value.len(), 0));
        let said = (label.clone(), value.clone());
        let id = row_name(r);
        let slot = r.slot();
        let line = h_flex()
            .debug_selector(move || format!("fact {} = {}", said.0, said.1))
            .w_full()
            .gap(px(0.))
            .items_center()
            .child(mono(Scope::Info.word(), 12., p.dim).w(px(gutter)).flex_none())
            .child(
                lit(sans_in(14., 22., p.ink), label.clone(), lr, p.you, Some((label.clone(), "label")))
                    .w(px(label_w))
                    .mr(px(24.))
                    .flex_none()
                    .overflow_hidden()
                    .text_ellipsis(),
            )
            .child(lit(mono_in(13., p.prose), value, vr, p.you, Some((label, "value"))).flex_1().min_w_0().whitespace_normal());
        let whole = open.then(|| self.whole_of(r, &id, p, cx)).flatten();
        v_flex()
            .id(SharedString::from(format!("settings-row-{id}")))
            .debug_selector(move || format!("row {id}"))
            .w_full()
            .min_h(px(36.))
            .py(px(8.))
            .gap(px(4.))
            .cursor_pointer()
            .on_click(cx.listener(move |this, _, _, cx| this.settings_open(slot, cx)))
            .when(!first, |d| d.border_t_1().border_color(p.hair))
            .when(open, |d| d.bg(p.raised))
            .child(line)
            .children(whole.map(|w| div().pl(px(gutter)).child(w)))
            .into_any_element()
    }

    /// An open row's name and value whole, wrapping, where its row can cut
    /// them ([`Self::whole`]): at `whole-name <id> = …` and `whole <id> = …`.
    fn whole_of(&self, r: &RowState, id: &str, p: &Palette, cx: &ViewCx) -> Option<AnyElement> {
        let (name, value) = self.whole(r, cx);
        if name.is_none() && value.is_none() {
            return None;
        }
        let line = |text: String, what: &'static str| {
            let (id, said) = (id.to_string(), text.clone());
            mono(text, 12., p.prose).whitespace_normal().debug_selector(move || format!("{what} {id} = {said}"))
        };
        Some(
            v_flex()
                .w_full()
                .min_w_0()
                .gap(px(2.))
                .children(name.map(|n| line(n, "whole-name")))
                .children(value.map(|v| line(v, "whole")))
                .into_any_element(),
        )
    }

    /// Row `r`'s name and value whole, where its row can cut them (`None`:
    /// it can't): read from where they live (the connection, the app, the
    /// session, the dash's snapshot), for the open row's draw, never kept
    /// (PLAN §3.6: "The open row reads the full value from the snapshot").
    /// A value's preview is cut at 256 B and a name's at 64 B, but a control
    /// cuts either at its width, under those too (a locked value's, a
    /// field's, a provider's 180 px label): every name, and every value but
    /// a fact's, which wraps in its row, is given whole (Shady #118 B2,
    /// R2-B2a). A local REFERENCE value keeps its start and length, by
    /// design. Nothing runs to make one (a model list's command is named).
    pub(crate) fn whole(&self, r: &RowState, cx: &App) -> (Option<String>, Option<String>) {
        use crate::settings_rows::{MAX_PROVIDERS, plugin_detail, provider_detail};
        let ix = usize::from(r.id.ix);
        let (name, value) = match r.id.scope {
            Scope::Info if r.section == Section::Connection => (None, self.connection_facts().0.get(ix).map(|f| f.1.clone())),
            Scope::Info if r.section == Section::Providers => {
                let v = self.shown_config().and_then(|c| c.providers.get(ix.saturating_sub(9)));
                (v.map(|v| v.name.clone()), v.map(provider_detail))
            }
            Scope::Info => {
                let v = self.shown_config().and_then(|c| c.plugins.get(ix.saturating_sub(9 + MAX_PROVIDERS)));
                (v.map(|v| v.name.clone()), v.map(plugin_detail))
            }
            Scope::App => (None, self.app_values(cx).into_iter().nth(ix).map(|(v, _)| v)),
            Scope::Session => {
                let s = self.session_source();
                (None, s.and_then(|s| if r.key == "keepwarm" { Some(s.keepwarm) } else { s.values.get(ix).cloned() }))
            }
            // A value on its way shows as sent, not as the snapshot's.
            Scope::Daemon if r.section == Section::Config && !self.settings.is_sending(r.key) => {
                (None, self.shown_config().filter(|c| c.exposes(r.key)).map(|c| settings::shown(r.key, c.value(r.key))))
            }
            Scope::Daemon => (None, None),
        };
        // A fact's value wraps in its row: only its bytes cut it.
        let wraps = r.id.scope == Scope::Info;
        (name, value.filter(|v| !wraps || v.as_str() != r.shown.as_ref()))
    }

    /// A read-only value: dim text, no border, then the rail's LOCKED glyph
    /// (at `locked <key> = <value>`).
    fn locked(key: &str, value: impl Into<SharedString>, p: &Palette) -> AnyElement {
        let value = value.into();
        Self::locked_div(value.clone(), p).debug_selector(move || format!("locked {key} = {value}")).into_any_element()
    }

    fn locked_div(value: SharedString, p: &Palette) -> Div {
        h_flex()
            .gap(px(10.))
            .items_center()
            .justify_end()
            .max_w_full()
            .child(mono(value, 13., p.dim).min_w_0().overflow_hidden().text_ellipsis())
            .child(crate::glyph::session_mark(State::Locked, crate::glyph::Ground::Canvas, p))
    }

    /// A read-only daemon row's control: its value, the lock and its short
    /// reason (at `reference <key> = <value>`).
    fn reference_control(&self, r: &RowState, p: &Palette) -> AnyElement {
        let (key, value) = (r.key, r.shown.clone());
        Self::locked_div(value.clone(), p).debug_selector(move || format!("reference {key} = {value}")).into_any_element()
    }

    /// A THIS APP row's failed save: the app values' write's note, or the
    /// panels', if it names the key.
    fn note_of(&self, key: &'static str) -> Option<&crate::settings_saved::Note> {
        let bit = crate::settings_saved::AppKeySet::default().with(AppKey::of(key)?).0;
        [&self.settings.app_note, &self.settings.panels_note].into_iter().flatten().find(|n| n.keys & bit != 0)
    }

    /// Under a THIS APP row: its key's failed save `n` ([`Self::note_of`]),
    /// `not saved: … · Retry`.
    fn not_saved(&self, key: &'static str, n: &crate::settings_saved::Note, p: &Palette, cx: &ViewCx) -> AnyElement {
        let why = n.why.clone();
        let retry = div()
            .id(SharedString::from(format!("retry-{key}")))
            .debug_selector(move || format!("retry {key}"))
            .cursor_pointer()
            .child(mono("Retry", 12., p.you))
            .on_click(cx.listener(|this, _, _, cx| this.retry_saves(cx)));
        // The words wrap beside Retry: a long one (a path) never pushes it
        // past the row.
        h_flex()
            .w_full()
            .gap(px(6.))
            .items_start()
            .debug_selector(move || format!("not-saved {key} = {why}"))
            .child(mono(n.why.to_string(), 12., p.err).whitespace_normal().flex_1().min_w_0())
            .child(mono("·", 12., p.dim).flex_none())
            .child(retry.flex_none())
            .into_any_element()
    }

    /// A THIS APP row: its control, the lines under it, the open row's
    /// extras, and when this app saved it.
    #[allow(clippy::type_complexity)]
    fn app_row(
        &self,
        r: &RowState,
        open: bool,
        g: Geo,
        p: &Palette,
        cx: &ViewCx,
    ) -> (AnyElement, Vec<AnyElement>, Vec<AnyElement>, Option<SharedString>) {
        let Some(k) = AppKey::ALL.get(usize::from(r.id.ix)).copied() else { return (div().into_any_element(), vec![], vec![], None) };
        let key = r.key;
        let shown = r.shown.clone();
        let (mut under, mut extras) = (Vec::new(), Vec::new());
        let on_off: [SharedString; 2] = ["on".into(), "off".into()];
        let control = match (k, r.lock) {
            (_, Some(_)) => Self::locked(key, shown.clone(), p),
            (AppKey::Theme, None) => {
                // Closed, a value button with the theme's colours; open,
                // the grid (PLAN §1.6.2–§1.6.3).
                if open {
                    extras.push(self.theme_grid(g, p, cx));
                }
                let k = self.saved_glow(r.id, &shown, false);
                self.theme_button(r.slot(), shown.clone(), k, p, cx)
            }
            (AppKey::Accent, None) => {
                // The 7 swatches, closed or open; open, the hex field too.
                if open {
                    let now: SharedString = self.bound_look(cx).2.map(theme::to_hex).unwrap_or_default().into();
                    extras.push(self.field(Edit::Accent, r.id, now.clone(), now.len(), "", false, p, cx));
                }
                let refused = self.settings.view.borrow().as_ref().and_then(|v| match v.writes.get(key) {
                    Some(Write::Refused(m)) => Some(m.to_string()),
                    _ => None,
                });
                under.extend(refused.map(|m| {
                    let said = m.clone();
                    mono(m, 12., p.err).whitespace_normal().debug_selector(move || format!("refused {key} = {said}")).into_any_element()
                }));
                self.accent_swatches(shown.clone(), p, cx)
            }
            (AppKey::TextSize, None) => {
                let steps: Vec<SharedString> = theme::TEXT_STEPS.iter().map(|s| SharedString::from(s.to_string())).collect();
                if open {
                    extras.push(self.wrapping("text-size", Pick::TextSize, &steps, Some(&shown), p, cx));
                }
                let k = self.saved_glow(r.id, &shown, false);
                self.value_button("text-size", r.slot(), shown.clone(), k, false, p, cx)
            }
            (AppKey::Motion, None) => {
                let levels: Vec<SharedString> = crate::motion::Level::ALL.iter().map(|l| SharedString::from(l.key())).collect();
                self.segmented("motion", Pick::Motion, &levels, Some(&shown), None, p, cx)
            }
            (AppKey::Spinner, None) => {
                // Five: closed, its value; open, each family at rest.
                if open {
                    extras.push(self.spinner_options(&shown, p, cx));
                }
                let k = self.saved_glow(r.id, &shown, false);
                self.value_button(crate::spinner::SETTING, r.slot(), shown.clone(), k, false, p, cx)
            }
            (AppKey::Clock, None) => {
                let modes: Vec<SharedString> = crate::clock::Mode::ALL.iter().map(|m| SharedString::from(m.key())).collect();
                self.segmented(crate::clock::SETTING, Pick::Clock, &modes, Some(&shown), None, p, cx)
            }
            (AppKey::Notify, None) => self.segmented(NOTIFY, Pick::Notify, &on_off, Some(&shown), None, p, cx),
            (AppKey::Split, None) => self.segmented("panes.split", Pick::Split, &on_off, Some(&shown), None, p, cx),
            (AppKey::Remember, None) => {
                // Forget while anything may be there: off (the file unread),
                // a choice remembered, the file there (an unreadable one
                // too), or a removal or a sweep that failed, said under it.
                let forget: AnyElement = if !self.recall.offers_forget() {
                    mono("nothing remembered", 12., p.dim).debug_selector(|| "recall-none".into()).into_any_element()
                } else {
                    div()
                        .id("recall-forget")
                        .debug_selector(|| "recall-forget".into())
                        .cursor_pointer()
                        .child(mono("Forget remembered choices", 12., p.dim))
                        .hover(|d| d.text_color(p.ink))
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.forget_card_choices(cx);
                            this.views_changed(cx);
                        }))
                        .into_any_element()
                };
                under.extend(self.recall.not_removed().map(|why| {
                    mono(format!("couldn't remove {why}"), 12., p.err)
                        .whitespace_normal()
                        .debug_selector(|| "recall-failed".into())
                        .into_any_element()
                }));
                // Wider than its column: the segments wrap under Forget.
                h_flex()
                    .flex_wrap()
                    .justify_end()
                    .gap(px(12.))
                    .items_center()
                    .child(forget)
                    .child(self.segmented(crate::recall::SETTING, Pick::Remember, &on_off, Some(&shown), None, p, cx))
                    .into_any_element()
            }
            (AppKey::Rail | AppKey::Right, None) => {
                let rail = k == AppKey::Rail;
                let width = if rail { self.panels.rail_width } else { self.panels.right_width };
                let mut control = h_flex().flex_wrap().justify_end().gap(px(12.)).items_center();
                if width.is_some() {
                    control = control.child(
                        div()
                            .id(if rail { "rail-reset" } else { "right-reset" })
                            .debug_selector(move || if rail { "rail-reset" } else { "right-reset" }.into())
                            .cursor_pointer()
                            .child(mono("Reset width", 12., p.dim))
                            .hover(|d| d.text_color(p.ink))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                let mut pn = this.panels;
                                if rail {
                                    pn.rail_width = None;
                                } else {
                                    pn.right_width = None;
                                }
                                this.set_panels_pub(pn, cx);
                            })),
                    );
                }
                let opts: [SharedString; 2] = ["shown".into(), "folded".into()];
                let (id, what) = if rail { ("app-rail", Pick::Rail) } else { ("app-right", Pick::Right) };
                control.child(self.segmented(id, what, &opts, Some(&shown), None, p, cx)).into_any_element()
            }
            (AppKey::DaemonLabel, None) => {
                let len = self.app_settings.daemon_label.as_deref().map_or(0, str::len);
                self.field(Edit::DaemonLabel, r.id, shown.clone(), len, "", false, p, cx)
            }
            (AppKey::DashUrl, None) => {
                let len = self.app_settings.dash_url.as_deref().map_or(0, |u| crate::dash::strip_token(u).len());
                self.field(Edit::DashUrl, r.id, shown.clone(), len, "", false, p, cx)
            }
            (AppKey::UsageRange, None) => {
                let ranges: Vec<SharedString> = Range::ALL.iter().map(|r| SharedString::from(r.label())).collect();
                self.segmented("usage-range", Pick::Range, &ranges, Some(&shown), None, p, cx)
            }
            (AppKey::UsageHost, None) => {
                let mut hosts: Vec<SharedString> = vec!["all".into()];
                // A host is offered only up to the writer's bound for it.
                hosts.extend(self.usage.chips.iter().filter(|h| h.len() <= HOST_MAX).map(|h| SharedString::from(h.clone())));
                if hosts.len() <= 4 {
                    self.segmented("usage-host", Pick::Host, &hosts, Some(&shown), None, p, cx)
                } else {
                    if open {
                        extras.push(self.wrapping("usage-host", Pick::Host, &hosts, Some(&shown), p, cx));
                    }
                    let k = self.saved_glow(r.id, &shown, false);
                    self.value_button("usage-host", r.slot(), shown.clone(), k, false, p, cx)
                }
            }
            (AppKey::PickersSource, None) => Self::locked(key, shown.clone(), p),
        };
        if k == AppKey::Split {
            under.extend(self.split_under(p));
        }
        if let Some(n) = self.note_of(key) {
            under.push(self.not_saved(key, n, p, cx));
        }
        let at = self.app_saved_at(k, cx).map(|s| SharedString::from(s.trim_start_matches("saved ").to_string()));
        (control, under, extras, at)
    }

    /// Split panes' line: when its change takes effect, and whether it
    /// waits: the file's value against this run's (PLAN §2.1), never the
    /// choice before it's saved (Shady #118 B1). A choice the file doesn't
    /// hold yet says so: on its way, or (its save failed) the row's
    /// `not saved` line says why.
    fn split_under(&self, p: &Palette) -> Option<AnyElement> {
        let s = &self.app_settings;
        let (text, warn) = match crate::settings_effect::split_evidence(s.split_file, s.split) {
            crate::settings_effect::Evidence::InForce => ("next launch · in force".to_string(), false),
            _ => ("waits for next launch".to_string(), true),
        };
        let said = text.clone();
        let line = mono(text, 12., if warn { p.warn } else { p.dim }).debug_selector(move || format!("effect panes.split = {said}"));
        let line =
            if warn { div().debug_selector(|| "warn panes.split".into()).child(line).into_any_element() } else { line.into_any_element() };
        let failed = self.settings.app_note.as_ref().is_some_and(|n| crate::settings_saved::AppKeySet(n.keys).has(AppKey::Split));
        // A save on the way: the choice differs from the file, or a write
        // of it is out or queued (an older one may land first).
        let st = &self.settings;
        let on_the_way =
            st.app_dirty.keys().has(AppKey::Split) || st.app_writing.as_ref().is_some_and(|(b, _)| b.keys().has(AppKey::Split));
        if failed || (s.split_chosen == s.split_file && !on_the_way) {
            return Some(line);
        }
        let said = format!("{} · saving", if s.split_chosen { "on" } else { "off" });
        let pending = mono(said.clone(), 12., p.dim).debug_selector(move || format!("pending panes.split = {said}"));
        Some(v_flex().child(line).child(pending).into_any_element())
    }

    /// Theme's closed control (PLAN §1.6.3): a value button with the
    /// theme's three colours (`theme-chips`), its value and `▾`; it opens
    /// the row and its grid. Glows as its value lands.
    fn theme_button(&self, slot: Slot, shown: SharedString, k: f32, p: &Palette, cx: &ViewCx) -> AnyElement {
        let c = crate::palette::chips(self.bound_look(cx).1);
        let said = (shown.clone(), c.map(theme::to_hex).join(" "));
        h_flex()
            .id("theme-button")
            .debug_selector(|| "theme-button".into())
            .max_w_full()
            .h(px(28.))
            .px(px(10.))
            .gap(px(8.))
            .bg(crate::settings_controls::ground(p, false, crate::settings_controls::Under::Rest))
            .items_center()
            .cursor_pointer()
            .hover(|d| d.bg(crate::settings_controls::ground(p, false, crate::settings_controls::Under::Hover)))
            .child(Self::chips(c, p).debug_selector({
                let s = said.1.clone();
                move || format!("theme-chips = {s}")
            }))
            .child(
                mono(shown, 13., crate::motion::mix(p.ctl_fg, p.ink, k))
                    .min_w_0()
                    .overflow_hidden()
                    .text_ellipsis()
                    .debug_selector(move || format!("value theme = {}", said.0)),
            )
            .child(mono("▾", 12., p.ctl_dim).flex_none())
            .on_click(cx.listener(move |this, _, _, cx| this.settings_open(slot, cx)))
            .into_any_element()
    }

    /// A theme's three colours, 10 × 10 each, on a hairline.
    fn chips(c: [u32; 3], p: &Palette) -> Div {
        h_flex().flex_none().gap(px(2.)).children(c.map(|c| div().size(px(10.)).bg(rgb(c)).border_1().border_color(p.hair)))
    }

    /// Theme's open control (PLAN §1.6.2): Follow the Synaps config, then
    /// the 20 themes, each with its three colours, in two columns (`theme-
    /// option <entry>`); the current choice on `raised` with its 2 px
    /// `you_bar` (`theme-on <entry>`), as bound (never what Ctrl K's
    /// picker previews). A click applies at once and saves; the grid stays
    /// open, to try another. A picked theme none of the 20 (a `themes/`
    /// file) is a cell of its own after them, marked; a click on it keeps
    /// it (Shady #151 R1 11a-03).
    ///
    /// Every cell holds its colours and words, down to the legal pane
    /// (Shady #151 R1 11a-01): a theme's name cut with `…`; Follow's label
    /// cut to what its cell leaves it ([`cut_words`]), its whole words and
    /// the theme it follows in its tooltip. Each cell's colours are what
    /// choosing it paints, read as the row opened (11a-04, R2-02, R2-03).
    fn theme_grid(&self, g: Geo, p: &Palette, cx: &ViewCx) -> AnyElement {
        use crate::settings_controls::{Under, ground};
        let (name, raw, _) = self.bound_look(cx);
        let on = match self.theme_follows_config {
            true => ThemeCell::Follow,
            false => crate::palettes::THEMES.iter().position(|t| t.0 == name).map_or(ThemeCell::Kept, ThemeCell::Named),
        };
        // Each cell's colours, what choosing it paints, read as the row
        // opened (Shady #151 R2-02, R2-03): Follow's what following
        // resolves to, picked or following (not the colours on screen,
        // resolved before); each of the 20 its name's (a `themes/` file
        // over the built-in); the kept one its own, as it was bound.
        let config = self.config_raw.or_else(|| theme::builtin(&self.config_theme).map(|t| t.1));
        // A cell's words get what its padding (10 a side), its colours (3
        // of 10 and 2 gaps of 2) and their gap (8) leave of its column.
        let grid_w = (g.col - g.gutter).min(2. * GRID_CELL + 4.);
        let words = ((grid_w - 4.) / 2. - 20. - 34. - 8.).max(0.);
        let follow_said = cut_words(FOLLOW_WORDS, words, cx);
        let follow = (
            ThemeCell::Follow,
            // Tests: a key no theme's name can be.
            SharedString::from("@follow"),
            config.map(|r| crate::palette::chips(&r)),
            h_flex()
                .min_w_0()
                .overflow_hidden()
                // At its own width: cut to the cell, it fits it (the box
                // round it clips, should a font measure otherwise).
                .child(
                    sans_in(13., 20., p.ctl_fg)
                        .flex_none()
                        .whitespace_nowrap()
                        .child(follow_said)
                        .debug_selector(|| "theme-said @follow".into()),
                )
                .debug_selector(|| "theme-label @follow".into())
                .into_any_element(),
        );
        let named = |cell: ThemeCell, t: SharedString, r: &crate::palettes::Raw| {
            let words = mono(t.clone(), 13., p.ctl_fg).min_w_0().overflow_hidden().text_ellipsis();
            let said = t.clone();
            (cell, t, Some(crate::palette::chips(r)), words.debug_selector(move || format!("theme-label {said}")).into_any_element())
        };
        let themes = crate::palettes::THEMES
            .iter()
            .zip(&self.named_raw)
            .enumerate()
            .map(|(i, ((t, _), r))| named(ThemeCell::Named(i), SharedString::from(*t), r));
        let kept = (on == ThemeCell::Kept).then(|| named(ThemeCell::Kept, SharedString::from(name.to_string()), raw));
        let tip: SharedString = format!("{FOLLOW_WORDS} · {}", self.config_theme).into();
        let mut cells: Vec<AnyElement> = Vec::with_capacity(22);
        for (i, (cell, key, c, label)) in std::iter::once(follow).chain(themes).chain(kept).enumerate() {
            let is = cell == on;
            let chips = c.map(|c| {
                let (said, key) = (c.map(theme::to_hex).join(" "), key.clone());
                Self::chips(c, p).debug_selector(move || format!("theme-chips {key} = {said}"))
            });
            let (sel, bar) = (key.clone(), key.clone());
            let tip = (cell == ThemeCell::Follow).then(|| tip.clone());
            cells.push(
                h_flex()
                    .id(("theme-option", i))
                    .debug_selector(move || format!("theme-option {sel}"))
                    .relative()
                    .flex_1()
                    .min_w_0()
                    .overflow_hidden()
                    .h(px(28.))
                    .px(px(10.))
                    .gap(px(8.))
                    .items_center()
                    .bg(ground(p, is, Under::Rest))
                    .when(is, |d| {
                        d.child(
                            div()
                                .absolute()
                                .top_0()
                                .left_0()
                                .right_0()
                                .h(px(2.))
                                .bg(p.you_bar)
                                .debug_selector(move || format!("theme-on {bar}")),
                        )
                    })
                    .cursor_pointer()
                    .when(!is, |d| d.hover(|d| d.bg(ground(p, false, Under::Hover))))
                    .active(|d| d.bg(ground(p, is, Under::Press)))
                    .children(chips)
                    .child(label)
                    .when_some(tip, |d, tip| {
                        d.tooltip(move |window, cx| {
                            let tip = tip.clone();
                            crate::overlay::element(
                                move |_, cx| {
                                    let (p, said) = (theme::palette(cx), tip.clone());
                                    div()
                                        .px(px(8.))
                                        .py(px(4.))
                                        .font_family(fonts::SANS)
                                        .text_px(13.)
                                        .line_height(px(18.))
                                        .text_color(p.prose_k)
                                        .debug_selector(move || format!("theme-tip @follow = {said}"))
                                        .child(tip.clone())
                                },
                                window,
                                cx,
                            )
                        })
                    })
                    .on_click(cx.listener(move |this, _, _, cx| match cell {
                        ThemeCell::Follow => this.follow_config(cx),
                        ThemeCell::Named(i) => this.set_theme(crate::palettes::THEMES[i].0, cx),
                        // The binding as it is: nothing to write.
                        ThemeCell::Kept => {}
                    }))
                    .into_any_element(),
            );
        }
        // Pairs, one line each; an odd one out keeps its column's width (its
        // neighbour padded as a cell is: a flex basis of 0 still counts it).
        let mut grid = v_flex().debug_selector(|| "theme-grid".into()).w_full().max_w(px(2. * GRID_CELL + 4.)).pt(px(6.)).gap(px(4.));
        let mut cells = cells.into_iter();
        while let Some(a) = cells.next() {
            let b = cells.next().unwrap_or_else(|| div().flex_1().min_w_0().px(px(10.)).into_any_element());
            grid = grid.child(h_flex().w_full().gap(px(4.)).child(a).child(b));
        }
        grid.into_any_element()
    }

    /// Accent's control (PLAN §1.6.3): 7 swatches, 20 × 20, the theme's own
    /// colour and the 6 presets (`accent-swatch <name>`, `theme` the
    /// theme's), the one set ringed (`accent-on <name>`), and under them
    /// its value (an exact colour is none of the 7). A click applies at
    /// once and saves.
    fn accent_swatches(&self, shown: SharedString, p: &Palette, cx: &ViewCx) -> AnyElement {
        let (_, raw, now) = self.bound_look(cx);
        let all = std::iter::once(("theme", raw.prompt_fg, None)).chain(theme::PRESETS.iter().map(|&(n, c)| (n, c, Some(c))));
        let mut row = h_flex().debug_selector(|| "accent-swatches".into()).gap(px(8.)).items_center();
        for (i, (name, colour, set)) in all.enumerate() {
            row = row.child(
                div()
                    .id(("accent-swatch", i))
                    .debug_selector(move || format!("accent-swatch {name}"))
                    .relative()
                    .flex_none()
                    .size(px(20.))
                    .cursor_pointer()
                    .child(
                        div()
                            .absolute()
                            .inset_0()
                            .bg(rgb(colour))
                            .debug_selector(move || format!("accent-colour {name} = {}", theme::to_hex(colour))),
                    )
                    .when(set == now, |d| {
                        d.child(
                            div()
                                .absolute()
                                .top(px(-3.))
                                .left(px(-3.))
                                .size(px(26.))
                                .border_1()
                                .border_color(p.ink)
                                .debug_selector(move || format!("accent-on {name}")),
                        )
                    })
                    .on_click(cx.listener(move |this, _, _, cx| this.set_accent(set, cx))),
            );
        }
        let said = shown.clone();
        v_flex()
            .items_end()
            .gap(px(4.))
            .child(row)
            .child(mono(shown, 12., p.dim).debug_selector(move || format!("value accent = {said}")))
            .into_any_element()
    }

    /// A THIS SESSION row: its value, read-only; the system prompt's body
    /// in its well.
    #[allow(clippy::type_complexity)]
    fn session_row(&self, r: &RowState, p: &Palette) -> (AnyElement, Vec<AnyElement>, Vec<AnyElement>, Option<SharedString>) {
        let key = r.key;
        if key == "system_prompt" {
            // The prompt's body in its well, open or not, as today.
            let control = Self::locked(key, r.shown.clone(), p);
            let mut extras = Vec::new();
            {
                let prompt = self.model.lives[self.settings_session().1].stats.view.as_ref().and_then(|v| v.system_prompt.clone());
                extras.push(match prompt {
                    Some(text) => {
                        // Its selector says the body it was handed (tests).
                        let body = SharedString::from(text);
                        let said = body.clone();
                        v_flex()
                            .child(
                                div()
                                    .id("system-prompt")
                                    .debug_selector(move || format!("system-prompt = {said}"))
                                    .mt(px(8.))
                                    .max_h(px(12. * 20.))
                                    .overflow_y_scroll()
                                    .track_scroll(&self.bars.prompt.scroll)
                                    .p(px(10.))
                                    .bg(p.code)
                                    .font_family(crate::fonts::MONO)
                                    .text_px(13.)
                                    .line_height(px(20.))
                                    .text_color(p.code_fg)
                                    .whitespace_normal()
                                    .child(body),
                            )
                            .child(self.bars.prompt.bar(crate::scrollbar::Ground::Canvas))
                            .into_any_element()
                    }
                    None => mono("the daemon's default prompt", 13., p.dim)
                        .mt(px(4.))
                        .debug_selector(|| "system-prompt-none".into())
                        .into_any_element(),
                });
            }
            return (control, Vec::new(), extras, None);
        }
        let value = r.shown.clone();
        let selector = format!("session-{key}-value {value}");
        let control = Self::locked_div(value, p).debug_selector(move || selector).into_any_element();
        (control, Vec::new(), Vec::new(), None)
    }

    /// A DAEMON CONFIG row: its control (editable through the dash, else
    /// its value read-only), what is under it, and when this app saved it.
    #[allow(clippy::type_complexity)]
    fn config_row(
        &self,
        r: &RowState,
        open: bool,
        p: &Palette,
        cx: &ViewCx,
    ) -> (AnyElement, Vec<AnyElement>, Vec<AnyElement>, Option<SharedString>) {
        let key = r.key;
        let writable = r.lock.is_none();
        let mut extras = Vec::new();
        let (sending, raw) = {
            let b = self.settings.view.borrow();
            let sending = b.as_ref().and_then(|v| v.writes.sending(key)).map(str::to_string);
            (sending, self.shown_config().and_then(|c| c.value(key)).map(str::to_string))
        };
        let shown = r.shown.clone();
        let control = if !writable {
            Self::locked(key, shown.clone(), p)
        } else {
            match settings::config_choices(key) {
                Some(opts) if opts.len() <= 4 => {
                    let opts: Vec<SharedString> = opts.iter().map(|o| SharedString::from(*o)).collect();
                    let selected = settings::shown(key, raw.as_deref());
                    self.segmented(key, Pick::Config(key), &opts, Some(&selected), sending.as_deref(), p, cx)
                }
                Some(opts) => {
                    let opts: Vec<SharedString> = opts.iter().map(|o| SharedString::from(*o)).collect();
                    if open {
                        extras.push(self.wrapping(key, Pick::Config(key), &opts, Some(&shown), p, cx));
                    }
                    let k = self.saved_glow(r.id, &shown, sending.is_some());
                    self.value_button(key, r.slot(), shown.clone(), k, sending.is_some(), p, cx)
                }
                None => {
                    let len = raw.as_deref().map_or(0, str::len);
                    self.field(Edit::Config(key), r.id, shown.clone(), len, settings::unit(key), sending.is_some(), p, cx)
                }
            }
        };
        let at = sending.is_none().then(|| self.daemon_saved_at(key, raw.as_deref())).flatten();
        let at = at.map(|r| SharedString::from(crate::settings_saved::when(r.at_ms, crate::settings_saved::now_ms())));
        (control, self.config_under(key, writable, open, p), extras, at)
    }

    /// Lines under a CONFIG row: what its editor takes when the row's help
    /// names more ([`settings::editor_note`], at `config-note-<key>`), the
    /// refusal, and when its change takes effect ([`crate::settings_effect::lines`], at
    /// `effect <key> = <lines>`; a wait in warn, at `warn <key>`).
    fn config_under(&self, key: &'static str, writable: bool, open: bool, p: &Palette) -> Vec<AnyElement> {
        let mut out = Vec::new();
        let editor = writable && self.shown_config().is_some_and(|c| c.exposes(key));
        if let Some(note) = settings::editor_note(key, self.daemon_version()).filter(|_| editor) {
            let selector = format!("config-note-{key}");
            let said = format!("config-note {key} = {note}");
            out.push(
                div()
                    .debug_selector(move || said)
                    .child(mono(note, 12., p.dim).whitespace_normal().debug_selector(move || selector))
                    .into_any_element(),
            );
        }
        let refused = self.settings.view.borrow().as_ref().and_then(|v| match v.writes.get(key) {
            Some(Write::Refused(m)) => Some(m.to_string()),
            _ => None,
        });
        if let Some(m) = refused {
            let said = m.clone();
            out.push(mono(m, 12., p.err).whitespace_normal().debug_selector(move || format!("refused {key} = {said}")).into_any_element());
        }
        if let Some(c) = self.shown_config().filter(|c| c.exposes(key)) {
            let wrote = self.daemon_saved_at(key, c.value(key)).is_some();
            let seen = crate::settings_effect::Observed { idle_exit_running: c.idle_exit_running };
            let lines = crate::settings_effect::lines(key, self.daemon_version(), c.value(key), &seen, wrote, open);
            if !lines.is_empty() {
                let said = lines.iter().map(|(l, _)| l.as_str()).collect::<Vec<_>>().join(" | ");
                let lines = lines.into_iter().map(|(text, warn)| {
                    let line = mono(text, 12., if warn { p.warn } else { p.dim }).whitespace_normal();
                    if warn { line.debug_selector(move || format!("warn {key}")) } else { line }
                });
                out.push(v_flex().gap(px(2.)).debug_selector(move || format!("effect {key} = {said}")).children(lines).into_any_element());
            }
            // Its save's time is this run's only: its write failed.
            if let Some(n) =
                self.settings.receipts_note.as_ref().filter(|_| self.daemon_saved_at(key, c.value(key)).is_some_and(|r| r.failed()))
            {
                let why = n.why.clone();
                out.push(
                    mono(n.why.to_string(), 12., p.err)
                        .whitespace_normal()
                        .debug_selector(move || format!("not-kept {key} = {why}"))
                        .into_any_element(),
                );
            }
        }
        out
    }

    // ── tests' reads ───────────────────────────────────────────────────

    /// A key's write, while the tab is open (tests).
    #[cfg(test)]
    pub(crate) fn settings_write(&self, key: &str) -> Option<Write> {
        self.settings.view.borrow().as_ref().and_then(|v| v.writes.get(key).cloned())
    }

    /// How far the list is scrolled, as a scroll handle's offset (≤ 0).
    #[cfg(test)]
    pub(crate) fn settings_scroll_y(&self) -> f32 {
        self.settings.view.borrow().as_ref().map_or(0., |v| f32::from(v.list.scroll_px_offset_for_scrollbar().y))
    }

    /// The first row of `key` opened (tests: today's `open_help = key`).
    #[cfg(test)]
    pub(crate) fn settings_open_key(&mut self, key: &str, cx: &mut Context<Self>) {
        let slot = self.settings.view().inv.rows.iter().find(|r| r.key == key).map(RowState::slot);
        if let Some(s) = slot {
            self.settings.view().open = Some(s);
            if s.row == app_row(AppKey::Theme) {
                self.read_theme_choices(cx);
            }
        }
        self.views_changed(cx);
    }

    /// The open row's key.
    #[cfg(test)]
    pub(crate) fn settings_open_row_key(&self) -> Option<&'static str> {
        let b = self.settings.view.borrow();
        let v = b.as_ref()?;
        let open = v.open?;
        v.inv.row(open.row).map(|r| r.key)
    }

    /// [`AppView::saved_glow`] of `row`, its rows built first, as a
    /// Settings render builds them (tests: the window may show a session).
    #[cfg(test)]
    pub(crate) fn settings_glow(&self, row: RowId, value: &str, sending: bool, cx: &App) -> f32 {
        self.settings_sync(cx);
        self.saved_glow(row, value, sending)
    }

    /// The crumb's words, as the list was last laid out (tests).
    #[cfg(test)]
    pub(crate) fn settings_crumb_words(&self) -> Option<String> {
        let top = self.settings.view.borrow().as_ref()?.list.viewport_bounds().top();
        self.crumb_at(top).map(|(c, ..)| c.to_string())
    }

    /// The list's items a frame may lay out: in view, or within the
    /// overdraw past either edge (tests).
    #[cfg(test)]
    pub(crate) fn settings_items_in_reach(&self) -> u64 {
        let b = self.settings.view.borrow();
        let Some(v) = b.as_ref() else { return 0 };
        let view = v.list.viewport_bounds();
        let (from, to) = (view.top() - px(OVERDRAW), view.bottom() + px(OVERDRAW));
        (0..v.list.item_count()).filter_map(|i| v.list.bounds_for_item(i)).filter(|r| r.bottom() > from && r.top() < to).count() as u64
    }

    /// The Settings pane told to draw again (tests: one frame of it).
    #[cfg(test)]
    pub(crate) fn settings_redraw(&mut self, cx: &mut Context<Self>) {
        let pane = self.pane(crate::tabs::Kind::Settings).clone();
        cx.defer(move |cx| pane.update(cx, |_, cx| cx.notify()));
    }

    /// The query set as `settings_find` sets it, the rows to be built
    /// again, no frame asked for (the bench).
    #[cfg(test)]
    pub(crate) fn settings_query_set(&mut self, q: crate::settings_find::Query) {
        self.settings.view().search.set(q);
        self.settings.touch();
    }

    /// Tests' inventory, drawn or not: the rows the list holds, by name
    /// ([`row_name`]), and the sections whose heads it holds.
    #[cfg(test)]
    pub(crate) fn settings_listed(&self) -> (Vec<String>, Vec<usize>) {
        let b = self.settings.view.borrow();
        let Some(v) = b.as_ref() else { return Default::default() };
        let rows = v.results.items.iter().filter_map(|e| match e.item {
            Item::Row(ix) => v.inv.rows.get(usize::from(ix)).map(row_name),
            _ => None,
        });
        let heads = v.results.items.iter().filter_map(|e| match e.item {
            Item::Head(s) => Some(s.ix()),
            _ => None,
        });
        (rows.collect(), heads.collect())
    }

    /// The find's query, as parsed.
    #[cfg(test)]
    pub(crate) fn settings_query(&self) -> String {
        self.settings.view.borrow().as_ref().map(|v| v.search.query().text().to_string()).unwrap_or_default()
    }
}

#[cfg(test)]
impl SettingsUi {
    /// A local config value, as read for the read-only rows.
    pub(crate) fn reference_value(&self, key: &str) -> Option<String> {
        self.view.borrow().as_ref()?.reference.as_ref()?.get(key).map(|(v, _)| v.to_string())
    }

    /// Any write held (a send or a refusal).
    pub(crate) fn has_writes(&self) -> bool {
        self.view.borrow().as_ref().is_some_and(|v| v.writes.0.iter().any(Option::is_some))
    }
}

/// A row's name in `row <name>`: `app-…`, `session-…`, `config-…`, as
/// today's page named them.
pub(crate) fn row_name(r: &RowState) -> String {
    match r.id.scope {
        Scope::App => match AppKey::ALL.get(usize::from(r.id.ix)) {
            Some(AppKey::Theme) => "app-theme".into(),
            Some(AppKey::Accent) => "app-accent".into(),
            Some(AppKey::TextSize) => "app-text".into(),
            Some(AppKey::Motion) => "app-motion".into(),
            Some(AppKey::Spinner) => "app-spinner".into(),
            Some(AppKey::Clock) => "app-clock".into(),
            Some(AppKey::Notify) => "app-notify".into(),
            Some(AppKey::Remember) => "app-recall".into(),
            Some(AppKey::Rail) => "app-rail".into(),
            Some(AppKey::Right) => "app-right".into(),
            Some(AppKey::Split) => "app-split".into(),
            Some(AppKey::DaemonLabel) => "app-label".into(),
            Some(AppKey::DashUrl) => "app-dash".into(),
            Some(AppKey::UsageRange) => "app-usage".into(),
            Some(AppKey::UsageHost) => "app-host".into(),
            Some(AppKey::PickersSource) | None => "app-pickers".into(),
        },
        Scope::Session if r.key == "system_prompt" => "session-system".into(),
        Scope::Session => format!("session-{}", r.key),
        Scope::Daemon if r.section == Section::More => format!("reference-{}", r.key),
        Scope::Daemon => format!("config-{}", r.key),
        Scope::Info => format!("fact-{}", r.id.ix),
    }
}
