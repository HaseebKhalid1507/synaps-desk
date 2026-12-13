//! A file tab on screen (DESIGN §5, §6, §7.1, §3.6): its caption, its
//! honest lines, and its version's text as rows (view B: a desk-owned
//! `uniform_list` drawing straight from the ledger's bytes, its gutter the
//! file's own line numbers and gap rows). What it shows is found by
//! [`crate::openfiles`]; how the text is laid out and toned by
//! [`crate::filetext`]; its view state is the window's [`ViewCache`] and
//! its highlighting a job of the window's work budget, one at a time, off
//! the UI thread.
//!
//! - **Entry points:** a file tool row's target (`read`, `write`, `edit`,
//!   `multi_edit`): a click opens the file tab, Ctrl/Cmd or a middle click
//!   a tab of its own, and the rest of the row still folds (D6). The right
//!   rail's FILES rows the same.
//! - **Modes:** Source (its lines, numbered as in the file, with its gaps)
//!   and Raw (the text the wire carried, as it came). Changes and live
//!   marks are P1c's, Rendered P1d's (Markdown is Source until P0 lands).
//! - **Lines** are selected whole (a gutter click, Shift extends) and
//!   copied with Ctrl/Cmd+C or the caption's Copy.
#![allow(dead_code, unused_variables, unused_imports, unused_mut, reason = "red: P1b's stubs")]

use std::collections::{HashMap, HashSet};
use std::ops::Range;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::app::{AppView, mono};
use crate::filetext::{self, Layout, Row, Tone};
use crate::fonts::{self, TextPx as _};
use crate::openfiles::{Look, Now};
use crate::tabs::{FileMode, FileTab, Kind};
use crate::theme::{Metrics, Palette};
use crate::viewcache::{self, FileJob, Hl, Tones, ViewKey};
use crate::wirefiles::{self, Attempt, Content, Held, PathKey};

/// What a tab whose lineage was replaced says (§3.6), with its time.
pub(crate) const REPLACED: &str = "older snapshot from before the conversation was replaced";
/// A view the view-state budget refused (§9.1).
pub(crate) const VIEW_REFUSED: &str = "not shown: too large with the other open files' views";
/// An empty file.
pub(crate) const EMPTY: &str = "an empty file";

/// The window's file tabs' state that isn't the tabs' (GPUI's): each
/// tab's scroll (per tab, so per pane), the highlighting job running and
/// the paths jobs are queued for.
#[derive(Default)]
pub(crate) struct FileViews {
    scroll: HashMap<u64, UniformListScrollHandle>,
    /// The job running, and what stops it (a preparation's).
    running: Option<(FileJob, Arc<AtomicBool>)>,
    /// Each queued preparation's path (its language).
    paths: HashMap<ViewKey, Arc<str>>,
    /// Each queued tones job's rows: the latest asked for.
    want: HashMap<ViewKey, Range<usize>>,
    /// Views drawn this frame (kept first, §9.1).
    drawn: HashSet<ViewKey>,
    /// Jobs started (tests).
    pub(crate) started: u64,
}

/// A time as the honest lines show it: local `HH:MM`.
fn clock(at: &str) -> Option<String> {
    todo!()
}

/// `path`'s folder (with its separator) and its name.
fn split(path: &str) -> (&str, &str) {
    todo!()
}

/// What a row is drawn with: the text, its tones' window, the gutter.
struct Rows {
    text: Arc<str>,
    layout: Arc<Layout>,
    tones: Option<(std::ops::Range<usize>, Tones)>,
    sel: Option<(u64, u64)>,
    gutter: f32,
    row_h: f32,
    size: f32,
    colors: [Hsla; 8],
    tab: u64,
}

impl Rows {
    fn row(&self, ix: usize, view: &WeakEntity<AppView>) -> AnyElement {
        todo!()
    }
}

impl AppView {
    /// Open `raw` (as session `session`'s calls spelled it) in the file
    /// tab, or (`own`) a tab of its own, at line `anchor`. `false`: its
    /// session's files aren't here (nothing of it was folded).
    pub(crate) fn open_file(&mut self, session: &str, raw: &str, own: bool, anchor: Option<u64>, cx: &mut Context<Self>) -> bool {
        false
    }

    /// The session the focused pane shows its own calls of (not a
    /// worker's: its files are P4's).
    pub(crate) fn files_session(&self) -> Option<String> {
        let live = &self.model.lives[self.panes.cur.live];
        if live.watch.focused().is_some() {
            return None;
        }
        live.active.as_ref().map(|a| a.session_id.clone())
    }

    /// File tab `tab`'s file, in whichever pane it is.
    fn file_tab_mut(&mut self, tab: u64) -> Option<&mut FileTab> {
        todo!()
    }

    /// Line `n` of file tab `tab` selected (`extend`: from the selection's
    /// first to it).
    pub(crate) fn select_line(&mut self, tab: u64, n: u64, extend: bool) {
        todo!()
    }

    /// File tab `tab` shows `mode`.
    pub(crate) fn file_mode(&mut self, tab: u64, mode: FileMode) {
        todo!()
    }

    /// The selected lines of the file tab on screen, as text, if any.
    pub(crate) fn file_selection(&mut self) -> Option<String> {
        todo!()
    }

    /// The focused pane's file tab's keys: Ctrl/Cmd+C copies its selected
    /// lines. `false`: not the file tab's.
    pub(crate) fn file_key(&mut self, ks: &Keystroke, cx: &mut Context<Self>) -> bool {
        false
    }

    /// The view a look shows in `f`'s mode: its key, its text and its
    /// layout (held in the view cache, built if there's room).
    fn file_text(&mut self, look: &Look, f: &FileTab) -> Option<(ViewKey, Arc<str>, Arc<Layout>)> {
        todo!()
    }

    /// This frame's file tabs (every pane's, and whether each is on
    /// screen) and the sessions on screen: what the window's open files
    /// hold follows them; views and jobs no longer wanted go.
    pub(crate) fn files_frame(&mut self) {}

    /// Start the next highlighting job, if none runs: its text borrowed
    /// from the ledger (charged, never evicted, until it lands), its
    /// scratch reserved from the work budget. One the budget refuses: its
    /// view plain. A preparation, or the tones of the rows around those on
    /// screen: both off the UI thread.
    fn file_pump(&mut self, cx: &Context<Self>) {
        todo!()
    }

    /// The file tab on screen in this pane (`w` × `h`): its caption (its
    /// folder and name, what it is, its modes and Copy), its honest lines,
    /// then its rows.
    pub(crate) fn render_file(&mut self, w: f32, h: f32, p: &Palette, m: &Metrics, cx: &Context<Self>) -> AnyElement {
        div().into_any_element()
    }

    /// The caption row (§6): the dim folder and the name; what it is; the
    /// modes and Copy.
    #[allow(clippy::too_many_arguments)]
    fn file_caption(
        &self,
        tab: u64,
        f: &FileTab,
        says: String,
        raw_ok: bool,
        p: &Palette,
        m: &Metrics,
        cx: &Context<Self>,
    ) -> impl IntoElement + use<> {
        div()
    }

    /// The rows of `text` (laid out as `layout`) in `room`: a
    /// `uniform_list` drawing only the rows on screen; tones for the rows
    /// around them once its highlighting is ready (asked for here, the
    /// first time).
    #[allow(clippy::too_many_arguments)]
    fn file_rows(
        &mut self,
        tab: u64,
        f: &FileTab,
        key: ViewKey,
        text: Arc<str>,
        layout: Arc<Layout>,
        room: (f32, f32),
        p: &Palette,
        m: &Metrics,
        cx: &Context<Self>,
    ) -> AnyElement {
        todo!()
    }
}
