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
//! - **Modes:** Source (its lines, numbered as in the file, with its gaps),
//!   Raw (the text the wire carried, as it came), Changes (every call on
//!   its path, [`crate::filechanges`]) and a Markdown file's Rendered
//!   ([`crate::filemd`]).
//! - **Live** (§8): a change heard and unanswered is said in the caption;
//!   content moves only after a result; the last change is marked
//!   ([`crate::filechanges`]), the view never scrolls by itself.
//! - **Lines** are selected whole (a gutter click, Shift extends) and
//!   copied with Ctrl/Cmd+C or the caption's Copy.

use std::cell::Cell;
use std::collections::{HashMap, HashSet};
use std::ops::Range;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::app::{AppView, mono};
use crate::diff::Diff;
use crate::filetext::{self, Layout, Row, Tone};
use crate::fonts::{self, TextPx as _};
use crate::opener;
use crate::openfiles::{Look, Now};
use crate::tabs::{FileMode, FileTab, Kind, Target};
use crate::theme::{Metrics, Palette};
use crate::viewcache::{self, Cold, FileJob, Hl, Tones, ViewKey};
use crate::wirefiles::{self, Attempt, Content, Doc, FileView, Held, OutputKey, PathKey};
use synaps_client::transcript::docs::{DocChip, DocKind, Unread};

/// What a tab whose lineage was replaced says (§3.6), with its time.
pub(crate) const REPLACED: &str = "older snapshot from before the conversation was replaced";
/// A view the view-state budget refused (§9.1).
pub(crate) const VIEW_REFUSED: &str = "not shown: too large with the other open files' views";
/// An empty file.
pub(crate) const EMPTY: &str = "an empty file";
/// A retained output's lines being found off the UI thread (Shady #205
/// R205-01): its rows once they are.
pub(crate) const INDEXING: &str = "being indexed: its lines show once they're found";
/// A retained output's index refused for room (its view's, or its job's
/// work): asked for again once it's shown again.
pub(crate) const INDEX_NO_ROOM: &str = "not shown: no room to index it with the other open files (tried again when it's shown again)";
/// A document being read (R187-01): its card until its text is here.
pub(crate) const DOC_READING: &str = "being read: its text shows once it's read";
/// A PDF's info card (P2b, §7.8): why there's no preview.
pub(crate) const NO_PDF_PREVIEW: &str = "no preview until PDF support";
/// Any other document's (not text, not a PDF).
pub(crate) const NO_DOC_PREVIEW: &str = "no preview: this desk shows text documents, and PDFs once it supports them";
/// A document whose bytes weren't read: why (its chip's size is unknown).
pub(crate) fn unread_line(u: Unread) -> String {
    match u {
        Unread::OverMax(n) => format!(
            "not read: {} of base64, over {}",
            wirefiles::size(n),
            wirefiles::size(synaps_client::transcript::docs::DOC_ENCODED_MAX)
        ),
        Unread::BadBase64 => "not read: its data isn't valid base64".into(),
        Unread::NoData => "not read: the history holds no data for it".into(),
    }
}

/// A document's info card's facts (§7.8): its kind (by its bytes; the
/// media type it said, never trusted, beside "document"), its size (or why
/// it's unknown), and why there's no preview.
pub(crate) fn card_facts(d: &Doc) -> (String, String, &'static str) {
    let kind = match d.chip.kind {
        DocKind::Pdf => "PDF (its bytes start %PDF-)".to_string(),
        DocKind::Text => "text".to_string(),
        DocKind::Other if d.chip.media.is_empty() => "document".to_string(),
        DocKind::Other => format!("document ({})", d.chip.media),
    };
    let size = match d.chip.unread {
        Some(u) => unread_line(u),
        None => wirefiles::size(d.chip.len),
    };
    if d.reading() {
        return (kind, "…".into(), DOC_READING);
    }
    let why = if d.chip.kind == DocKind::Pdf { NO_PDF_PREVIEW } else { NO_DOC_PREVIEW };
    (kind, size, why)
}

/// A retained output's info card (`retained-output.md` §8): under the
/// caption, a tool card's ground (`card_d`, square, no outline) and words
/// (small Sans, its keys `dim_t`, its facts `prose_t`), a plain line each,
/// wrapping. Its source's tooltip (Live's) on its source.
fn output_card(card: wirefiles::OutputCard, p: &Palette, m: &Metrics) -> AnyElement {
    let tip = card.tip;
    // Its own id: its facts' (each its key's) never the caption's modes'.
    v_flex()
        .id("output-card")
        .flex_none()
        .w_full()
        .px(px(16.))
        .py(px(8.))
        .gap(px(4.))
        .bg(p.card_d)
        .font_family(fonts::SANS)
        .text_px(m.meta)
        .debug_selector(|| "output-card".into())
        .children(card.facts.into_iter().map(|(key, fact)| {
            let fact = div()
                .id(key)
                .flex_1()
                .min_w_0()
                .whitespace_normal()
                .text_color(p.prose_t)
                .debug_selector(move || format!("output-card {key}"))
                .child(shown(&fact))
                .when_some(tip.filter(|_| key == "Source"), |d, tip| {
                    d.tooltip(move |window, cx| source_tip(tip, "output-card-tip", window, cx))
                });
            h_flex().items_start().gap(px(12.)).child(div().w(px(80.)).flex_none().text_color(p.dim_t).child(key)).child(fact)
        }))
        .into_any_element()
}

/// A source's tooltip (`tip`, Live's: §6), as the house draws one with
/// words of its own: the overlay box, its body `sel`.
fn source_tip(tip: &'static str, sel: &'static str, window: &mut Window, cx: &mut App) -> AnyView {
    crate::overlay::element(
        move |_, cx| {
            let p = crate::theme::palette(cx);
            div()
                .max_w(px(320.))
                .px(px(8.))
                .py(px(4.))
                .font_family(fonts::SANS)
                .text_px(fonts::size::TITLE)
                .line_height(px(18.))
                .text_color(p.prose_k)
                .whitespace_normal()
                .debug_selector(move || sel.into())
                .child(tip)
        },
        window,
        cx,
    )
}

/// A row's chip's id, under its row's (R187-03): the row's, then its
/// index, never packed together, so no two chips share one.
pub(crate) fn chip_ids(item: u64, n: usize) -> (ElementId, ElementId) {
    (("doc-chips", item).into(), ("doc-chip", n as u64).into())
}

/// A document chip's words: its name, its size, its kind; `…` while its
/// job reads it (R187-01).
pub(crate) fn chip_words(c: &DocChip, reading: bool) -> String {
    if reading {
        return format!("{} · …", shown(c.name()));
    }
    let size = if c.unread.is_some() { "size unknown".to_string() } else { wirefiles::size(c.len) };
    format!("{} · {size} · {}", shown(c.name()), c.kind.word())
}

/// What a file tab says ([`AppView::file_words`]).
pub(crate) struct FileWords {
    /// Its caption's words: what it is, its lines.
    pub(crate) says: String,
    /// Its honest lines, a banner each.
    pub(crate) lines: Vec<String>,
    /// Its text to draw, if any: its view's key, the text, its layout.
    pub(crate) body: Option<(ViewKey, Arc<str>, Arc<Layout>)>,
    /// Whether Raw has anything to show.
    pub(crate) raw_ok: bool,
    /// Its last change's marks (Source, as drawn), made and not seen.
    pub(crate) marks: Option<Arc<Diff>>,
    /// Changes: its path's calls.
    pub(crate) walk: Option<Arc<FileView>>,
    /// Its external open (§7.8), if its bytes are the file: the action's
    /// words, its warning to consent to (HTML), and the document.
    pub(crate) open: Option<(&'static str, Option<String>, opener::Doc)>,
    /// The mode it draws ([`AppView::md_shows`]; Changes its own).
    pub(crate) shows: FileMode,
    /// A retained output's info card while it's kept (§8): its facts and
    /// its source's tooltip (Live's), the caption's too.
    pub(crate) card: Option<wirefiles::OutputCard>,
}

/// What a tab's caption says while a change of its file is under way
/// (§8.1): content moves only after its result.
pub(crate) const CHANGING: &str = "agent changing this file…";

/// Its honest line when its highlighting was refused or let go for room
/// (§9: plain, never over a budget).
pub(crate) const NO_ROOM: &str = "not highlighted: no room for it with the other open files";

/// Its honest line when its preparation declined it (a line too long, or
/// its parse too large for what's reserved: R178-10).
pub(crate) const TOO_COMPLEX: &str = "not highlighted: a line too long, or too complex to highlight";

/// The window's file tabs' state that isn't the tabs' (GPUI's): each
/// tab's scroll (per tab, so per pane), the highlighting job running and
/// the paths jobs are queued for.
#[derive(Default)]
pub(crate) struct FileViews {
    pub(crate) scroll: HashMap<u64, UniformListScrollHandle>,
    /// The tab whose retained output's info card is open (one at a time).
    pub(crate) info: Option<u64>,
    /// The job running, and what stops it (a preparation's).
    pub(crate) running: Option<(FileJob, Arc<AtomicBool>)>,
    /// Each queued preparation's path (its language).
    paths: HashMap<ViewKey, Arc<str>>,
    /// Each queued tones job's rows (by view and tab): the latest asked
    /// for.
    want: HashMap<(ViewKey, u64), Range<usize>>,
    /// Views drawn this frame (kept first, §9.1).
    drawn: HashSet<ViewKey>,
    /// Highlighting jobs started (tests; Changes' and marks': `changes.made`).
    pub(crate) started: u64,
    /// The window listens for its PDFs' releases ([`AppView::listen_for_releases`]).
    pub(crate) releases: bool,
    /// The window's PDF viewers, its table of their jobs and its service
    /// (P3b-1c).
    #[cfg(all(feature = "pdf", target_os = "linux"))]
    pub(crate) pdfs: crate::pdf_window::Pdfs,
    /// Changes' and marks' state ([`crate::filechanges`]).
    pub(crate) changes: crate::filechanges::ChangesViews,
    /// Markdown file tabs' rendered views, and their jobs.
    pub(crate) md: crate::filemd::MdFiles,
    /// External opens: copies, and each tab's last line (§7.8).
    pub(crate) opener: crate::opener::Opener,
    /// Each text tab's byte brought into view (its anchor's column).
    pub(crate) reveal: HashMap<u64, Reveal>,
    /// Each tab's extent across: the widest part a byte brought into view
    /// was shaped or drawn (its text's, px), for the view it showed; the
    /// list scrolls across at least that (Shady #192 round 3), as long as
    /// the tab shows that view.
    wide: Extents,
    /// Each tab's rows' widest as drawn ([`Drew`]): held in its extent the
    /// next frame (Shady #192 R192-08).
    drew: HashMap<u64, Drew>,
    /// A byte's first placement across (px), put here instead: one put
    /// wrong, for the tests of its check.
    #[cfg(test)]
    pub(crate) misplace: Option<f32>,
    /// A byte's part's shaped width left out of the extent at its first
    /// placement (as if shaped narrower than it's drawn), for the tests of
    /// its check.
    #[cfg(test)]
    pub(crate) unheld: bool,
    /// The row a list measures its width from and its ruler's columns
    /// ([`Layout::widest`]), put here instead: a row narrower than a part,
    /// as a fallback font can draw one wider than its columns say (Shady
    /// #192 round 3), for the tests of the extent.
    #[cfg(test)]
    pub(crate) ruler: Option<(usize, usize)>,
}

#[cfg(test)]
impl FileViews {
    /// What a row of tab `tab` said last frame it's drawn as, past what
    /// its list scrolls across (R192-08), and what the tab's extent holds
    /// (px): `None`, no row said so.
    pub(crate) fn asked(&self, tab: u64) -> Option<(f32, f32)> {
        let (key, w) = self.drew.get(&tab)?.get()?;
        Some((w, self.wide.of(tab, key)))
    }
}

/// Where a row's own layout drew a byte, and how wide it drew the row's
/// text, once it's prepainted ([`Reveal`]).
type Seen = Rc<Cell<Option<(Point<Pixels>, Pixels)>>>;

/// The widest a tab's rows drew their text (px) past what its list scrolls
/// across, a frame, and the view it was of: a bounded row's own layout,
/// read once it's prepainted ([`Rows::line`]); never the whole text shaped.
type Drew = Rc<Cell<Option<(ViewKey, f32)>>>;

/// Each tab's extent across ([`FileViews::wide`]): px, and the view it's
/// of.
#[derive(Default)]
struct Extents(HashMap<u64, (ViewKey, f32)>);

impl Extents {
    /// Tab `tab`'s, showing view `key` (0: none held).
    fn of(&self, tab: u64, key: ViewKey) -> f32 {
        self.0.get(&tab).filter(|w| w.0 == key).map_or(0., |w| w.1)
    }

    /// Tab `tab`'s (showing `key`) held at least `w` px. Whether it grew.
    fn hold(&mut self, tab: u64, key: ViewKey, w: f32) -> bool {
        let was = self.of(tab, key);
        self.0.insert(tab, (key, was.max(w)));
        w > was
    }
}

/// A text tab's byte brought into view (its anchor's column, Shady #192
/// R192-06): line `from.0`'s byte `from.1`, on row `ix`, byte `at` of the
/// row as it draws it ([`filetext::styled`]'s); where the row's own layout
/// drew it (each frame it's drawn, once it's prepainted: [`Rows::line`]);
/// its tries ([`REVEAL_TRIES`]); whether it's done.
pub(crate) struct Reveal {
    from: (u64, usize),
    ix: usize,
    at: usize,
    seen: Seen,
    tries: u8,
    done: bool,
}

/// The row at the top of a list scrolled by `scroll` (rows `row_h` high).
pub(crate) fn top_row(scroll: &UniformListScrollHandle, row_h: f32) -> usize {
    let y = -f32::from(scroll.0.borrow().base_handle.offset().y);
    (y / row_h + 1e-3).max(0.) as usize
}

/// A time as the honest lines show it: local `HH:MM`.
pub(crate) fn clock(at: &str) -> Option<String> {
    crate::times::Stamp::local(at).map(|s| s.hhmm.to_string())
}

/// `s` as one line of display text (the cards' sanitizer, §10: controls,
/// bidi marks and other invisibles dropped, newlines and tabs spaces): a
/// path is the wire's, never trusted to draw as it is (R178-06). What it
/// is (its key, Copy path) stays as it came.
pub(crate) fn shown(s: &str) -> String {
    cards_spec::ui_sanitize(s, cards_spec::Lines::Single)
}

/// Where byte `at` of row text `s` is drawn, px from the row's text's
/// start, and how wide it's drawn: `s` as its row draws it
/// ([`filetext::styled`], the mono face at `size`), shaped by the window's
/// text system, its fallback fonts and all (Shady #192 R192-06: never a
/// sum of the mono face's advances, which a CJK or emoji glyph isn't drawn
/// in). A row is at most [`filetext::LINE_DRAW_MAX`] chars: a part's,
/// bounded.
fn shaped(s: &str, at: usize, size: f32, window: &Window) -> (f32, f32) {
    let d = filetext::styled(s, &[]).text;
    let ix = filetext::styled(&s[..at], &[]).text.len();
    let run = TextRun {
        len: d.len(),
        font: font(fonts::MONO),
        color: Hsla::default(),
        background_color: None,
        underline: None,
        strikethrough: None,
    };
    let line = window.text_system().shape_line(d.into(), px(size), &[run], None);
    (f32::from(line.x_for_index(ix)), f32::from(line.width))
}

/// The tries a byte brought into view is checked and put right in before
/// its anchor is let go of anyway: frames its row wasn't drawn in, or was
/// out of view with all of it in the extent already (a pane too small to
/// show it).
const REVEAL_TRIES: u8 = 4;

/// The line `s` ends on (1-based): its line ends, and one.
fn lines_to(s: &str) -> u64 {
    s.bytes().filter(|&c| c == b'\n').count() as u64 + 1
}

/// `path`'s folder (with its separator) and its name.
fn split(path: &str) -> (&str, &str) {
    match path.rfind(['/', '\\']) {
        Some(i) => path.split_at(i + 1),
        None => ("", path),
    }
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
    /// The row the list measures its width from, and a ruler for it: at
    /// least as wide as any row draws ([`Layout::widest`], R178-07)...
    ruler: (usize, SharedString),
    /// ...and as its tab's extent (px, its text's: [`FileViews::wide`], a
    /// part drawn wider than its columns say, Shady #192 round 3).
    wide: f32,
    /// Its last change's marks (rows), and its wash now (1 → 0).
    marks: Option<Arc<Diff>>,
    wash: f32,
    /// A mark's ground at rest, at its wash's height, and its bar.
    mark: [Hsla; 3],
    /// The byte brought into view's row, its byte as drawn, and where
    /// its layout drew it ([`Reveal`]).
    reveal: Option<(usize, usize, Seen)>,
    /// Where a row drawn past the list's width says so, and the view
    /// drawn; the list's scroll (its width this frame).
    drew: (ViewKey, Drew),
    scroll: UniformListScrollHandle,
}

impl Rows {
    /// Row `ix`'s text; the measured row's with the ruler under it (no
    /// height, not seen): the list scrolls across the widest row drawn.
    fn ruled(&self, ix: usize, text: Div) -> AnyElement {
        if ix != self.ruler.0 {
            return text.into_any_element();
        }
        let ruler =
            div().h(px(0.)).min_w(px(self.wide)).overflow_hidden().text_color(gpui_kit::transparent_black()).child(self.ruler.1.clone());
        v_flex().flex_none().child(text).child(ruler).into_any_element()
    }

    /// Row `ix` is in its last change, or lines were cut before it.
    fn marked(&self, ix: usize) -> (bool, bool) {
        self.marks.as_ref().map_or((false, false), |d| d.at(ix as u32))
    }

    fn row(&self, ix: usize, view: &WeakEntity<AppView>) -> AnyElement {
        let dim = self.colors[1];
        let base = h_flex().h(px(self.row_h)).w_full().flex_none().font_family(fonts::MONO).text_px(self.size).whitespace_nowrap();
        match self.layout.row(&self.text, ix) {
            Some(Row::Line { n, text }) => self.line(ix, n, 0, text, view, base),
            Some(Row::More { n, part, text }) => self.line(ix, n, part, text, view, base),
            Some(Row::Gap(g)) => {
                let first = g.first;
                base.debug_selector(move || format!("file-gap {first}"))
                    .child(div().w(px(3.)).flex_none())
                    .child(div().flex_none().w(px(self.gutter)).pr(px(12.)).flex().justify_end().text_color(dim).child("⋯"))
                    .child(self.ruled(ix, div().flex_none().text_color(dim).child(g.words())))
                    .into_any_element()
            }
            None => base.into_any_element(),
        }
    }

    /// Row `ix`: line `n`'s part `part` (0: the line, numbered; after it,
    /// a parted line's next, its number not said again), `text`.
    fn line(&self, ix: usize, n: u64, part: usize, text: &str, view: &WeakEntity<AppView>, base: Div) -> AnyElement {
        let [fg, dim, sel_bg, kw, string, num, com, warn] = self.colors;
        let (marked, cut) = self.marked(ix);
        let [rest, washed, bar] = self.mark;
        let tone_ink = |t: Tone| match t {
            Tone::Plain => fg,
            Tone::Keyword => kw,
            Tone::Str => string,
            Tone::Number => num,
            Tone::Comment => com,
            Tone::Control => warn,
        };
        let d = filetext::styled(text, viewcache::row_tones(self.tones.as_ref(), ix));
        let runs: Vec<(std::ops::Range<usize>, HighlightStyle)> =
            d.toned().map(|(r, t)| (r.clone(), HighlightStyle { color: Some(tone_ink(*t)), ..Default::default() })).collect();
        let selected = self.sel.is_some_and(|(a, b)| (a..=b).contains(&n));
        let (tab, view) = (self.tab, view.clone());
        let styled = StyledText::new(d.text).with_highlights(runs);
        // Its text drawn past what the list scrolls across (a part a
        // fallback font draws wider than the row the list measures,
        // scrolled to by hand: Shady #192 R192-08): said, and held in the
        // extent the next frame. The list's width this frame is set before
        // its rows are prepainted.
        let wider = {
            let (layout, (key, drew), scroll, lead) = (styled.layout().clone(), self.drew.clone(), self.scroll.clone(), 3. + self.gutter);
            canvas(
                move |_, window, _| {
                    let x = |i| layout.position_for_index(i);
                    let Some(w) = x(layout.len()).zip(x(0)).map(|(b, a)| f32::from(b.x - a.x)) else { return };
                    let room = scroll.0.borrow().last_item_size.map(|s| f32::from(s.contents.width) - lead);
                    if room.is_some_and(|room| w > room + 0.5) {
                        let was = drew.get().filter(|d| d.0 == key).map_or(0., |d| d.1);
                        drew.set(Some((key, was.max(w))));
                        window.request_animation_frame();
                    }
                },
                |_, _, _, _| {},
            )
            .absolute()
            .size_0()
        };
        // The byte brought into view (R192-06): where this row's own layout
        // drew it, read once it's prepainted (a canvas after it; a row the
        // list only measures is never prepainted).
        let seen = self.reveal.as_ref().filter(|r| r.0 == ix).map(|(_, at, seen)| (*at, seen.clone(), styled.layout().clone()));
        // A part's selectors name its line and part (`3.2`).
        let at = move || if part == 0 { n.to_string() } else { format!("{n}.{part}") };
        base.when(marked && !selected, |d| d.bg(crate::motion::mix(rest, washed, self.wash)))
            .when(selected, |d| d.bg(sel_bg))
            .when(cut, |d| d.border_t_1().border_color(bar))
            .debug_selector(move || format!("file-line {}", at()))
            .child(
                div()
                    .w(px(3.))
                    .h_full()
                    .flex_none()
                    .when(marked, |d| d.bg(bar).debug_selector(move || format!("file-mark {}", at())))
                    .when(cut, |d| d.debug_selector(move || format!("file-cut {}", at()))),
            )
            .child(
                div()
                    .id(("file-gutter", ix))
                    .flex_none()
                    .w(px(self.gutter))
                    .pr(px(12.))
                    .flex()
                    .justify_end()
                    .text_color(dim)
                    .cursor_pointer()
                    .debug_selector(move || format!("file-gutter {}", at()))
                    .on_click(move |ev: &ClickEvent, _, cx: &mut App| {
                        let extend = ev.modifiers().shift;
                        let _ = view.update(cx, |v, cx| {
                            v.select_line(tab, n, extend);
                            cx.notify();
                        });
                    })
                    .when(part == 0, |d| d.child(div().debug_selector(move || format!("file-number {n}")).child(n.to_string()))),
            )
            .child(self.ruled(ix, div().flex_none().text_color(fg).debug_selector(move || format!("file-text {}", at())).child(styled)))
            .child(wider)
            .when_some(seen, |d, (at, seen, drawn)| {
                // (Its text drawn from 0 to its end: how wide.)
                let drew = move || {
                    let x = |i| drawn.position_for_index(i);
                    Some((x(at)?, x(drawn.len())?.x - x(0)?.x))
                };
                d.child(canvas(move |_, _, _| seen.set(drew()), |_, _, _, _| {}).absolute().size_0())
            })
            .into_any_element()
    }
}

impl AppView {
    /// Open `raw` (as session `session`'s calls spelled it) in the file
    /// tab, or (`own`) a tab of its own, at line `anchor`. `false`: its
    /// session's files aren't here (nothing of it was folded).
    pub(crate) fn open_file(&mut self, session: &str, raw: &str, own: bool, anchor: Option<u64>, cx: &mut Context<Self>) -> bool {
        let Some((tab, label)) = self.file_tab_for(session, raw, own, anchor) else { return false };
        if self.model.tabs.open_file(tab, &label) {
            self.model.rail_gen += 1;
            self.reconcile(None);
        }
        cx.notify();
        true
    }

    /// The file tab for `raw` (as session `session`'s calls spelled it),
    /// and its title; none if its session's files aren't here.
    pub(crate) fn file_tab_for(&self, session: &str, raw: &str, own: bool, anchor: Option<u64>) -> Option<(FileTab, String)> {
        let cwd = self.model.open_files.cwd(session)?;
        self.file_tab_keyed(session, PathKey::new(&cwd, raw), raw, own, anchor)
    }

    /// [`AppView::file_tab_for`], by its key (`raw`: how it's shown).
    fn file_tab_keyed(&self, session: &str, key: PathKey, raw: &str, own: bool, anchor: Option<u64>) -> Option<(FileTab, String)> {
        let lineage = self.model.open_files.lineage(session)?;
        let label = shown(match split(raw).1 {
            "" => raw,
            name => name,
        });
        let mode = crate::filemd::mode_for(raw, self.file_views.md.chosen_for(raw));
        Some((FileTab { lineage, target: Target::Path(key), raw: raw.into(), mode, own, anchor, col: None, sel: None }, label))
    }

    /// Document `chip` of session `session`'s history (an attachment, a
    /// tool result's: P2b) in the file tab, or (`own`) a tab of its own.
    /// Found by its key, never by a path. `false`: its session's files
    /// aren't here.
    pub(crate) fn open_doc(&mut self, session: &str, chip: &DocChip, own: bool, cx: &mut Context<Self>) -> bool {
        let Some(lineage) = self.model.open_files.lineage(session) else { return false };
        let raw: Arc<str> = chip.name().into();
        let mode = crate::filemd::mode_for(&raw, self.file_views.md.chosen_for(&raw));
        let label = shown(&raw);
        let tab = FileTab { lineage, target: Target::Doc(chip.key), raw, mode, own, anchor: None, col: None, sel: None };
        if self.model.tabs.open_file(tab, &label) {
            self.model.rail_gen += 1;
            self.reconcile(None);
        }
        cx.notify();
        true
    }

    /// Row `id`'s text in the file tab (`own`: a tab of its own): a row
    /// drawn as plain text, too long to draw whole ([`crate::plain`]), of
    /// the session on screen or of the worker its pane shows. Its text kept
    /// as it is now ([`wirefiles::Wire::keep_text`]), the tab opens at what
    /// the row left out (the first line, or where in its line the head
    /// stopped), or at find's current match there, its line selected.
    /// `false`: no such row, or no index of its session.
    pub(crate) fn open_text(&mut self, id: u64, own: bool, cx: &mut Context<Self>) -> bool {
        // A worker's view's rows are its own (their ids its transcript's):
        // its texts are kept apart from the session's by the view's
        // generation (R192-02).
        let live = &self.model.lives[self.panes.cur.live];
        let worker = live.watch.focus_key().map(|(_, g)| g);
        let Some(session) = live.active.as_ref().map(|a| a.session_id.clone()) else { return false };
        let Some(lineage) = self.model.open_files.lineage(&session) else { return false };
        let Some(row) = self.panes.cur.rows.iter().find(|r| r.id_is(id)) else { return false };
        let Some((_, cut)) = row.head.as_ref() else { return false };
        let text: Arc<str> = row.text.clone().into();
        // Where it opens: find's current match past the head (its line
        // selected), else the first byte left out: in the head's last line
        // (cut in it), or the next line's start.
        let marks = self.find_marks(id, crate::find::Slot::Body);
        let past = crate::plain::current_past(&marks, cut).filter(|r| text.is_char_boundary(r.start.min(text.len())));
        let (at, select) = match past {
            Some(r) => (r.start.min(text.len()), true),
            None if cut.mid => (cut.at, false),
            None => (text[cut.at..].find('\n').map_or(text.len(), |i| cut.at + i + 1), false),
        };
        let before = &text[..at];
        let line = lines_to(before);
        let col = at - before.rfind('\n').map_or(0, |i| i + 1);
        let sel = select.then_some((line, line));
        let items = self.model.lives[self.panes.cur.live].shown().items();
        let item = items.iter().find(|i| i.id == id);
        let when = item.and_then(|i| i.at.clone());
        let raw: Arc<str> = match item.map(|i| i.kind) {
            Some(synaps_client::transcript::ItemKind::User) => "your message".into(),
            Some(synaps_client::transcript::ItemKind::Thinking) => "thinking".into(),
            _ => "reply".into(),
        };
        let key = wirefiles::TextKey::of(worker, id, &text);
        if !self.model.open_files.wire.keep_text(&lineage, key, text, when) {
            return false;
        }
        let label = shown(&raw);
        let tab = FileTab { lineage, target: Target::Text(key), raw, mode: FileMode::Source, own, anchor: Some(line), col: Some(col), sel };
        if self.model.tabs.open_file(tab, &label) {
            self.model.rail_gen += 1;
            self.reconcile(None);
        }
        cx.notify();
        true
    }

    /// Row `id`'s call's retained output in the file tab
    /// (`retained-output.md` §8, §9): by its call, never a path; a small
    /// final's (its row holds all of it) copied first, on this click (T9).
    /// A worker view's are O2's. `false`: no such row, or no index of its
    /// session.
    pub(crate) fn open_output(&mut self, id: u64, own: bool, cx: &mut Context<Self>) -> bool {
        let live = &self.model.lives[self.panes.cur.live];
        if live.watch.focus_key().is_some() {
            return false;
        }
        let Some(session) = live.active.as_ref().map(|a| a.session_id.clone()) else { return false };
        let Some(lineage) = self.model.open_files.lineage(&session) else { return false };
        let Some((call, raw, small)) = self.panes.cur.rows.iter().find(|r| r.id_is(id)).and_then(|r| r.retained.clone()) else {
            return false;
        };
        if small {
            // Its row's result borrowed through the admission (the window's
            // lives beside its open files): copied once, only if admitted,
            // never on another click (Shady #205 R205-03).
            let items = self.model.lives[self.panes.cur.live].shown().items();
            let Some(result) = items.iter().find(|i| i.id == id).and_then(|i| i.tool.as_ref()) else {
                return false;
            };
            let failed = result.status == Some(synaps_client::transcript::ToolStatus::Failed);
            if !self.model.open_files.wire.open_row(&lineage, &call, &result.result, failed) {
                return false;
            }
            self.model.open_files.wire_gen += 1;
        }
        let label = shown(&raw);
        let target = Target::Output(OutputKey { call });
        let tab = FileTab { lineage, target, raw, mode: FileMode::Source, own, anchor: None, col: None, sel: None };
        if self.model.tabs.open_file(tab, &label) {
            self.model.rail_gen += 1;
            self.reconcile(None);
        }
        cx.notify();
        true
    }

    /// A row's documents as chips (P2b, §5): name, size and kind, under
    /// its words as its images sit. A click opens one in the file tab,
    /// Ctrl/Cmd or a middle click in a tab of its own.
    pub(crate) fn doc_chips(&self, docs: &Arc<[DocChip]>, item: u64, p: &Palette, m: &Metrics, cx: &Context<Self>) -> Stateful<Div> {
        let session = self.files_session();
        let of = &self.model.open_files;
        let lineage = session.as_deref().and_then(|s| of.lineage(s));
        // Each chip's id under its row's (R187-03): never two alike, however
        // many a row has.
        let mut out = h_flex().id(chip_ids(item, 0).0).w_full().flex_wrap().gap(px(8.)).pt(px(6.));
        for (n, c) in docs.iter().enumerate() {
            // What its job read, once it has (its kind, its size).
            let held = lineage.as_ref().and_then(|l| of.wire.doc(l, &c.key));
            let words = match &held {
                Some(d) => chip_words(&d.chip, d.reading()),
                None => chip_words(c, false),
            };
            let sel = format!("doc-chip {item} {n}");
            let chip = mono(words, m.meta, p.dim)
                .id(chip_ids(item, n).1)
                .flex_none()
                .px(px(8.))
                .py(px(2.))
                .bg(p.raised)
                .border_1()
                .border_color(p.hair)
                .debug_selector(move || sel.clone());
            let chip = match session.clone() {
                Some(s) => {
                    let (a, b, s2) = (c.clone(), c.clone(), s.clone());
                    chip.cursor_pointer()
                        .on_click(cx.listener(move |this, ev: &ClickEvent, _, cx| {
                            cx.stop_propagation();
                            let own = crate::tabstrip::click_place(ev, cx) == crate::tabs::Place::New;
                            this.open_doc(&s, &a, own, cx);
                        }))
                        .on_aux_click(cx.listener(move |this, ev: &ClickEvent, _, cx| {
                            if ev.is_middle_click() {
                                cx.stop_propagation();
                                this.open_doc(&s2, &b, true, cx);
                            }
                        }))
                }
                None => chip,
            };
            out = out.child(chip);
        }
        out
    }

    /// A document with no text view (P2b, §7.8): its info card. Its name,
    /// size and kind (sniffed from its bytes, never its media type), why
    /// there's no preview, and Copy name. A PDF never reaches a text view.
    fn render_doc_card(&self, f: &FileTab, d: &Doc, p: &Palette, m: &Metrics) -> AnyElement {
        let why = card_facts(d).2;
        self.doc_card(f, d, why.into(), None, p, m)
    }

    /// A document's info card, its line `why` (a PDF's state's, P3b-1c-3,
    /// with its Retry under it).
    pub(crate) fn doc_card(&self, f: &FileTab, d: &Doc, why: String, action: Option<AnyElement>, p: &Palette, m: &Metrics) -> AnyElement {
        let (kind, size, _) = card_facts(d);
        let fact = |label: &'static str, value: String| {
            h_flex()
                .gap(px(12.))
                .child(mono(label, m.meta, p.dim).w(px(48.)).flex_none())
                .child(mono(shown(&value), m.meta, p.ink).debug_selector(move || format!("doc-card {label}")))
        };
        v_flex()
            .size_full()
            .bg(p.code)
            .debug_selector(|| "doc-card".into())
            .child(self.doc_caption(f, d, p, m))
            .child(
                v_flex()
                    .p(px(16.))
                    .gap(px(6.))
                    .child(fact("name", f.raw.to_string()))
                    .child(fact("size", size))
                    .child(fact("kind", kind))
                    .child(mono(why, m.meta, p.dim).pt(px(6.)).debug_selector(|| "doc-card why".into()))
                    .children(action),
            )
            .into_any_element()
    }

    /// A document's caption: its name, `attachment · sent 14:00`, Copy
    /// name (its card's, and a PDF's pages').
    pub(crate) fn doc_caption(&self, f: &FileTab, d: &Doc, p: &Palette, m: &Metrics) -> Div {
        let sent = d.at.as_deref().and_then(clock).map(|t| format!(" · sent {t}")).unwrap_or_default();
        let name = f.raw.to_string();
        let copy = mono("Copy name", m.meta, p.dim)
            .id("doc-copy-name")
            .flex_none()
            .cursor_pointer()
            .debug_selector(|| "doc-copy-name".into())
            .on_click(move |_: &ClickEvent, _, cx: &mut App| cx.write_to_clipboard(ClipboardItem::new_string(name.clone())));
        // The opener (#185) joins Copy name here for a PDF once its bytes
        // are a source the ledger holds (a bytes class, not yet): a text
        // document's tab already has Open outside, its kept text the file.
        h_flex()
            .h(px(m.mono_line + 16.))
            .flex_none()
            .w_full()
            .px(px(16.))
            .gap(px(12.))
            .items_center()
            .bg(p.chrome)
            .border_b_1()
            .border_color(p.hair)
            .debug_selector(|| "file-caption".into())
            .child(mono(shown(&f.raw), m.meta, p.ink).flex_none().debug_selector(|| "file-name".into()))
            .child(
                mono(format!("attachment{sent}"), m.meta, p.dim)
                    .flex_1()
                    .min_w_0()
                    .overflow_hidden()
                    .text_ellipsis()
                    .debug_selector(|| "file-says".into()),
            )
            .child(copy)
    }

    /// Path key `key` of session `session`'s index (Go To's FILES, §5) in
    /// the file tab, or (`own`) a tab of its own, at line `anchor`.
    /// `false`: its session's files aren't here.
    pub(crate) fn open_key(&mut self, session: &str, key: &PathKey, own: bool, anchor: Option<u64>, cx: &mut Context<Self>) -> bool {
        // As the wire spelled it, or (a key not normalized) as it came.
        let raw = key.as_str().strip_prefix('?').unwrap_or(key.as_str()).to_string();
        let Some((tab, label)) = self.file_tab_keyed(session, key.clone(), &raw, own, anchor) else { return false };
        if self.model.tabs.open_file(tab, &label) {
            self.model.rail_gen += 1;
            self.reconcile(None);
        }
        cx.notify();
        true
    }

    /// A transcript link's path (`path`, maybe with `:line`) in session
    /// `session`'s file tab, or (`own`) a tab of its own, if it is a key of
    /// its index (§5, §7.2): nothing else opens, and nothing is probed.
    pub(crate) fn open_spelled(&mut self, session: &str, path: &str, own: bool, cx: &mut Context<Self>) -> bool {
        let of = &self.model.open_files;
        let Some((raw, line)) = crate::filelinks::resolve(path, |raw| of.is_key(session, raw)) else { return false };
        let Some(cwd) = of.cwd(session) else { return false };
        // By its key, as Go To opens it: one tab, however it's spelled.
        let key = PathKey::new(&cwd, raw);
        self.open_key(session, &key, own, line, cx)
    }

    /// Whether a file tab's job runs (a trim waits for it).
    pub(crate) fn files_busy(&self) -> bool {
        self.file_views.running.is_some() || self.file_views.md.busy()
    }

    /// Tab `tab`'s byte placed ([`Reveal`]): where its row as drawn put it
    /// (last frame's), in its list's bounds: its row's middle (rows `row_h`
    /// high; its text's line, centred in it, can be taller) and its start?
    /// Done if so. Drawn out of view: its row as drawn held in the tab's
    /// extent (showing `key`: the list scrolls across all of it, never
    /// clamped short of it, Shady #192 round 3), its row at the top again,
    /// a third of the way in from where it was drawn, checked again next
    /// frame. A frame that widened the extent isn't a try: let go of after
    /// [`REVEAL_TRIES`] tries, frames it wasn't drawn in or was with
    /// nothing left to hold (a pane too small to show it).
    fn reveal_check(&mut self, tab: u64, key: ViewKey, scroll: &UniformListScrollHandle, row_h: f32, window: &Window) -> bool {
        let fv = &mut self.file_views;
        let Some(r) = fv.reveal.get_mut(&tab) else { return true };
        let b = scroll.0.borrow().base_handle.bounds();
        let seen = r.seen.take();
        let down = seen.is_some_and(|(p, _)| (b.top()..b.bottom()).contains(&(p.y + px(row_h / 2.))));
        let across = seen.is_some_and(|(p, _)| (b.left()..b.right()).contains(&p.x));
        if down && across {
            r.done = true;
            return true;
        }
        if !seen.is_some_and(|(_, w)| fv.wide.hold(tab, key, f32::from(w))) {
            if r.tries >= REVEAL_TRIES {
                r.done = true;
                return true;
            }
            r.tries += 1;
        }
        if let Some((p, _)) = seen {
            scroll.scroll_to_item_strict(r.ix, ScrollStrategy::Top);
            let state = scroll.0.borrow();
            let off = state.base_handle.offset();
            let x = (off.x - (p.x - (b.left() + b.size.width / 3.))).min(px(0.));
            state.base_handle.set_offset(point(x, off.y));
        }
        window.request_animation_frame();
        false
    }

    /// Where tab `tab`'s byte brought into view was last drawn, its list's
    /// bounds, and the frames it was put right in (tests).
    #[cfg(test)]
    pub(crate) fn revealed(&self, tab: u64) -> Option<(Point<Pixels>, Bounds<Pixels>, u8)> {
        let r = self.file_views.reveal.get(&tab)?;
        let b = self.file_views.scroll.get(&tab)?.0.borrow().base_handle.bounds();
        Some((r.seen.get()?.0, b, r.tries))
    }

    /// The session the focused pane shows its own calls of (not a
    /// worker's: its files are P4's).
    pub(crate) fn files_session(&self) -> Option<String> {
        self.files_session_of().map(str::to_string)
    }

    /// [`AppView::files_session`], borrowed (a row drawn asks it each
    /// frame: nothing made).
    pub(crate) fn files_session_of(&self) -> Option<&str> {
        let live = &self.model.lives[self.panes.cur.live];
        if live.watch.focused().is_some() {
            return None;
        }
        live.active.as_ref().map(|a| a.session_id.as_str())
    }

    /// Tests: how far file tab `tab`'s rows scroll, across and down.
    #[cfg(test)]
    pub(crate) fn file_scroll_max(&self, tab: u64) -> Option<Point<Pixels>> {
        self.file_views.scroll.get(&tab).map(|s| s.0.borrow().base_handle.max_offset())
    }

    /// File tab `tab`'s file, in whichever pane it is.
    fn file_tab_mut(&mut self, tab: u64) -> Option<&mut FileTab> {
        if self.model.tabs.iter().any(|t| t.id == tab) {
            return self.model.tabs.file_mut(tab);
        }
        let cur = self.panes.cur.id;
        self.panes.iter_mut().filter(|p| p.id != cur).find_map(|p| p.parked.tabs.file_mut(tab))
    }

    /// Line `n` of file tab `tab` selected (`extend`: from the selection's
    /// first to it).
    pub(crate) fn select_line(&mut self, tab: u64, n: u64, extend: bool) {
        let Some(f) = self.file_tab_mut(tab) else { return };
        f.sel = match (f.sel, extend) {
            (Some((a, _)), true) => Some((a.min(n), a.max(n))),
            _ => Some((n, n)),
        };
    }

    /// File tab `tab` shows `mode`.
    pub(crate) fn file_mode(&mut self, tab: u64, mode: FileMode) {
        if let Some(f) = self.file_tab_mut(tab) {
            // Changes: a path's only (R205-02).
            if mode == FileMode::Changes && f.path().is_none() {
                return;
            }
            f.mode = mode;
            let f = f.clone();
            self.md_mode(tab, &f, mode);
        }
    }

    /// The selected lines of the file tab on screen, as text, if any: each
    /// whole (a parted line's every part), as its text has them (a CR
    /// before a line's LF is the line's). Its last line a whole text's, the
    /// line end after it too: every line selected is all of the text, byte
    /// for byte (Shady #192 R192-03).
    pub(crate) fn file_selection(&mut self) -> Option<String> {
        let t = self.model.tabs.visible()?;
        let (tab, f) = (t.id, t.file.clone()?);
        let (a, b) = f.sel?;
        let look = self.model.open_files.look(tab, &f, true);
        let (_, text, layout) = self.file_text(&look, &f)?;
        let lines: Vec<&str> = (a..=b).filter_map(|n| layout.line(&text, n)).collect();
        if lines.is_empty() {
            return None;
        }
        let mut out = lines.join("\n");
        if layout.terminated(&text, b) {
            out.push('\n');
        }
        Some(out)
    }

    /// The focused pane's file tab's keys: Ctrl/Cmd+C copies its selected
    /// lines, Ctrl/Cmd+A selects every line it has. `false`: not the file
    /// tab's.
    pub(crate) fn file_key(&mut self, ks: &Keystroke, cx: &mut Context<Self>) -> bool {
        // The PDF on screen's bare keys (P3b-1c-2).
        #[cfg(all(feature = "pdf", target_os = "linux"))]
        if self.pdf_key(ks, cx) {
            return true;
        }
        let m = &ks.modifiers;
        let secondary = if cfg!(target_os = "macos") { m.platform } else { m.control };
        if !secondary || m.shift || m.alt {
            return false;
        }
        match ks.key.as_str() {
            "c" => {
                let Some(text) = self.file_selection() else { return false };
                cx.write_to_clipboard(ClipboardItem::new_string(text));
                true
            }
            "a" => {
                let selected = self.file_select_all();
                cx.notify();
                selected
            }
            _ => false,
        }
    }

    /// Every line of the file tab on screen selected, its first to its
    /// last. `false`: no file tab on screen, or no lines.
    pub(crate) fn file_select_all(&mut self) -> bool {
        let Some((tab, f)) = self.model.tabs.visible().and_then(|t| Some((t.id, t.file.clone()?))) else { return false };
        let look = self.model.open_files.look(tab, &f, true);
        let Some((first, last)) = self.file_text(&look, &f).and_then(|(_, _, layout)| layout.span()) else { return false };
        let Some(t) = self.file_tab_mut(tab) else { return false };
        t.sel = Some((first, last));
        true
    }

    /// The view a look shows in `f`'s mode: its key, its text and its
    /// layout (held in the view cache, built if there's room).
    fn file_text(&mut self, look: &Look, f: &FileTab) -> Option<(ViewKey, Arc<str>, Arc<Layout>)> {
        let raw = f.mode == FileMode::Raw;
        let (id, lines) = match (&look.version, &look.attempt) {
            (Some(v), _) => match v.content {
                Content::Kept(id) => (id, v.lines.as_ref().filter(|_| !raw)),
                _ => return None,
            },
            // A result not recognized: its text, in Raw.
            (None, Some((_, Attempt::Unrecognized(Held::Kept(id) | Held::Excerpt(id, _))))) if raw => (*id, None),
            _ => return None,
        };
        let of = &mut self.model.open_files;
        let text = of.wire.store.get(id)?.first()?.clone();
        let key = ViewKey { source: id, raw };
        // A retained output's: found off the UI thread, never here
        // (R205-01); its job queued the first time it's asked for (the
        // frame's pump starts it).
        if matches!(f.target, Target::Output(_)) {
            let estimate = Layout::estimate_parted(text.len());
            return match of.views.cold(key, estimate) {
                Cold::Held(layout) => Some((key, text, layout)),
                Cold::Asked => {
                    of.wire.work.queue(FileJob::Layout(key), filetext::parted_scratch(text.len()));
                    None
                }
                Cold::Pending | Cold::NoRoom => None,
            };
        }
        // A message's text: its long lines in parts (all of it readable,
        // R192-01). A file's: as §7.1 draws them.
        let parted = matches!(f.target, Target::Text(_));
        let estimate = if parted { Layout::estimate_parted(text.len()) } else { Layout::estimate(text.len()) };
        let layout = of.views.layout(key, estimate, || match lines {
            Some(l) => Layout::read(&text, l),
            None if parted => Layout::whole_parted(&text),
            None => Layout::whole(&text),
        })?;
        Some((key, text, layout))
    }

    /// This frame's file tabs (every pane's, and whether each is on
    /// screen) and the sessions on screen: what the window's open files
    /// hold follows them; views and jobs no longer wanted go.
    pub(crate) fn files_frame(&mut self, cx: &Context<Self>) {
        let cur = self.panes.cur.id;
        let on_screen: HashSet<u64> = self.tabs_on_screen().filter_map(|t| t.visible()).map(|t| t.id).collect();
        let mut tabs: Vec<(u64, bool)> = Vec::new();
        let mut sessions: HashSet<Arc<str>> = HashSet::new();
        for p in self.panes.iter() {
            let strip = if p.id == cur { &self.model.tabs } else { &p.parked.tabs };
            for t in strip.iter() {
                if t.kind == Kind::File {
                    tabs.push((t.id, on_screen.contains(&t.id)));
                }
                if on_screen.contains(&t.id)
                    && t.kind == Kind::Session
                    && let Some(s) = t.session.as_deref()
                {
                    sessions.insert(s.into());
                }
            }
        }
        let of = &mut self.model.open_files;
        // Tabs closed, views let go: a trim once the window is quiet
        // (§9.1's one-shot, as an image decode's).
        if of.frame(&tabs, &sessions) {
            self.decode_ended(cx);
        }
        if !self.file_views.releases {
            self.file_views.releases = true;
            self.listen_for_releases(cx);
        }
        // A PDF viewer's share of the viewers' bytes now (R228-01).
        #[cfg(all(feature = "pdf", target_os = "linux"))]
        let share = self.pdf_share();
        let of = &mut self.model.open_files;
        let fv = &mut self.file_views;
        // PDFs let go of since the last frame: their documents say so
        // (bounded: each died once since the last look).
        of.wire.settle_pdfs();
        // Their viewers follow their tabs (P3b-1c), each within its share
        // before any is drawn.
        #[cfg(all(feature = "pdf", target_os = "linux"))]
        {
            let tabs = of.pdf_tabs();
            fv.pdfs.frame(&tabs, share, &mut of.wire.store, &of.wire.work);
        }
        of.views.set_shown(std::mem::take(&mut fv.drawn));
        fv.scroll.retain(|t, _| tabs.iter().any(|(id, _)| id == t));
        fv.reveal.retain(|t, _| tabs.iter().any(|(id, _)| id == t));
        fv.wide.0.retain(|t, _| tabs.iter().any(|(id, _)| id == t));
        fv.drew.retain(|t, _| tabs.iter().any(|(id, _)| id == t));
        // Changes' bodies and marks' diffs no open tab draws go, and those
        // of sources let go of (§9.1's after-close).
        fv.changes.frame(&tabs, &mut of.views, &of.wire.store);
        // A closed tab's tones and rendered views go with it.
        of.views.keep_tabs(|t| tabs.iter().any(|(id, _)| *id == t));
        // Jobs for views let go of: dropped before they start, stopped if
        // running (a late one lands on nothing).
        let views = &of.views;
        let wanted = |j: &FileJob| match j {
            FileJob::Prepare(k) => views.hl(*k).is_some(),
            FileJob::Tones(k, _) => views.prepared(*k).is_some(),
            FileJob::Make(x) => views.pending(*x),
            FileJob::Layout(k) => views.building(*k),
            // A document's: until it starts (one gone is dropped then).
            FileJob::Doc(_) | FileJob::Pdf(_) | FileJob::Copy(_) => true,
        };
        of.wire.work.cancel(wanted);
        fv.paths.retain(|k, _| views.hl(*k).is_some());
        fv.want.retain(|(k, _), _| views.prepared(*k).is_some());
        fv.changes.making.retain(|x, _| views.pending(*x));
        if let Some((j, stop)) = &fv.running
            && !wanted(j)
        {
            stop.store(true, Ordering::Relaxed);
        }
        self.md_frame(&tabs, cx);
        #[cfg(all(feature = "pdf", target_os = "linux"))]
        self.listen_for_pdfs(cx);
    }

    /// Tab `tab`'s PDF drawn: its viewer asks for what it lacks
    /// ([`crate::pdf_window::Pdfs::show`]).
    #[cfg(all(feature = "pdf", target_os = "linux"))]
    fn pdf_shown(&mut self, tab: u64, cx: &Context<Self>) {
        let of = &mut self.model.open_files;
        if let Some(id) = of.pdf_source(tab) {
            self.file_views.pdfs.show(tab, id, &mut of.wire.store, &of.wire.work);
        }
        self.listen_for_pdfs(cx);
    }

    /// Its PDF service started: the window takes each view's answer as
    /// its job ends, and draws again if one was taken (a slot back, a
    /// document answered) or a view on screen waits for the room a job's
    /// end gave back ([`crate::pdf_window::Pdfs::answers`], R222-01). A
    /// document's column and a page's image are made off the UI thread
    /// ([`crate::pdf_window::land`]), then kept if still wanted, and the
    /// window draws again; the rasters that let go of leave the atlas.
    #[cfg(all(feature = "pdf", target_os = "linux"))]
    fn listen_for_pdfs(&mut self, cx: &Context<Self>) {
        let Some(answered) = self.file_views.pdfs.take_answered() else { return };
        cx.spawn(async move |this, cx| {
            while answered.recv().await.is_ok() {
                let Ok(landing) = this.update(cx, |v, cx| {
                    if v.file_views.pdfs.answers() {
                        cx.notify();
                    }
                    v.file_views.pdfs.take_landing()
                }) else {
                    break;
                };
                if landing.is_empty() {
                    continue;
                }
                let landed = cx.background_spawn(async move { landing.into_iter().map(crate::pdf_window::land).collect::<Vec<_>>() }).await;
                let kept = this.update(cx, |v, cx| {
                    let mut any = false;
                    for l in landed {
                        any |= v.file_views.pdfs.landed(l);
                    }
                    v.pdf_gone(None, cx);
                    // A landing let go of pays for what waits (R228-01).
                    if any || v.file_views.pdfs.waiting() {
                        cx.notify();
                    }
                });
                if kept.is_err() {
                    break;
                }
            }
        })
        .detach();
    }

    /// A text document's one read (R187-01), off the UI thread: its source
    /// taken from its message, its admitted bytes held for it until it
    /// lands; `false`: no longer wanted (the next may start).
    fn start_doc(&mut self, id: u64, budget: crate::work::Job, cx: &Context<Self>) -> bool {
        let of = &mut self.model.open_files;
        let job = FileJob::Doc(id);
        let Some(input) = of.wire.doc_input(id) else {
            of.wire.work.done(&job, budget);
            return false;
        };
        self.file_views.running = Some((job, Arc::new(AtomicBool::new(false))));
        self.file_views.started += 1;
        cx.spawn(async move |this, cx| {
            let ex = cx.background_executor().clone();
            let (input, read, back) = crate::app::off_ui(ex, move || crate::wirefiles::read_doc(input)).await;
            let _ = this.update(cx, |v, cx| {
                let of = &mut v.model.open_files;
                of.wire.work.done(&job, budget);
                of.wire.doc_landed(input, read, back, None);
                of.wire_gen += 1;
                v.file_views.running = None;
                v.file_pump(cx);
                if !v.files_busy() {
                    v.decode_ended(cx);
                }
                cx.notify();
            });
        })
        .detach();
        true
    }

    /// A lend's release woke the window (`p3b-source.md` §5): the ledger
    /// sweeps what nothing holds and trims its orphans, with no other UI
    /// action; what died is its documents' to say.
    fn listen_for_releases(&mut self, cx: &Context<Self>) {
        let woken = self.model.open_files.wire.store.woken();
        cx.spawn(async move |this, cx| {
            while woken.recv().await.is_ok() {
                // A PDF died: its tab says so, its viewer closes.
                let swept = this.update(cx, |v, cx| {
                    if v.model.open_files.wire.released() {
                        cx.notify();
                    }
                });
                if swept.is_err() {
                    break;
                }
            }
        })
        .detach();
    }

    /// A wire PDF's one check (§4 step 4), off the UI thread: its source
    /// lent to it (pinned, never evicted) until it has read it once; it
    /// lands only as its document's current check, on that source still
    /// held ([`crate::wirefiles::Wire::pdf_checked`]). `false`: no longer
    /// wanted, or its source let go of (the next may start).
    fn start_pdf_check(&mut self, id: crate::wirefiles::SourceId, budget: crate::work::Job, cx: &Context<Self>) -> bool {
        let of = &mut self.model.open_files;
        let job = FileJob::Pdf(id);
        let Some(lend) = of.wire.pdf_lend(id) else {
            of.wire.work.done(&job, budget);
            return false;
        };
        // Not a highlighting job (`started`), and nothing a path's look or
        // Go To caches reads (`wire_gen`): what draws a PDF (P3b-1c) asks.
        self.file_views.running = Some((job, Arc::new(AtomicBool::new(false))));
        cx.spawn(async move |this, cx| {
            let ex = cx.background_executor().clone();
            let read = crate::app::off_ui(ex, move || crate::wirefiles::check_pdf(lend)).await;
            let _ = this.update(cx, |v, cx| {
                let of = &mut v.model.open_files;
                of.wire.work.done(&job, budget);
                of.wire.pdf_checked(id, read);
                v.file_views.running = None;
                v.file_pump(cx);
                cx.notify();
            });
        })
        .detach();
        true
    }

    /// A replace's copy of a wire PDF checked (`p3b-source.md` §7), off
    /// the UI thread: the copy and its charge go to the worker and come
    /// back with its verdict, landing by §7's rule
    /// ([`crate::wirefiles::Wire::pdf_replaced`]); dropped wherever it's
    /// dropped (the window gone), its charge goes back. `false`: no longer
    /// wanted (the next may start).
    fn start_pdf_copy_check(&mut self, id: u64, budget: crate::work::Job, cx: &Context<Self>) -> bool {
        let of = &mut self.model.open_files;
        let job = FileJob::Copy(id);
        let Some(input) = of.wire.pdf_copy(id) else {
            of.wire.work.done(&job, budget);
            return false;
        };
        self.file_views.running = Some((job, Arc::new(AtomicBool::new(false))));
        cx.spawn(async move |this, cx| {
            let ex = cx.background_executor().clone();
            let (input, read) = crate::app::off_ui(ex, move || crate::wirefiles::check_pdf_copy(input)).await;
            let _ = this.update(cx, |v, cx| {
                let of = &mut v.model.open_files;
                of.wire.work.done(&job, budget);
                of.wire.pdf_replaced(input, read);
                v.file_views.running = None;
                v.file_pump(cx);
                cx.notify();
            });
        })
        .detach();
        true
    }

    /// A retained output's line index (R205-01), off the UI thread: its
    /// source borrowed from the ledger (charged, never evicted) until it
    /// lands, its scratch (`budget`) reserved from the work budget. It
    /// lands only if its version's view is still asked for
    /// ([`viewcache::ViewCache::built`]). `false`: no longer wanted, or its
    /// text let go of (its reservation given back; the next may start).
    fn start_layout(&mut self, key: ViewKey, budget: crate::work::Job, cx: &Context<Self>) -> bool {
        let of = &mut self.model.open_files;
        let job = FileJob::Layout(key);
        let parts = if of.views.building(key) { of.wire.store.borrow(key.source) } else { None };
        let Some(parts) = parts else {
            of.wire.work.done(&job, budget);
            return false;
        };
        self.file_views.running = Some((job, Arc::new(AtomicBool::new(false))));
        self.file_views.started += 1;
        cx.spawn(async move |this, cx| {
            let ex = cx.background_executor().clone();
            let layout = crate::app::off_ui(ex, move || {
                let text = parts.first().map_or("", |t| &**t);
                Layout::whole_parted(text)
            })
            .await;
            let _ = this.update(cx, |v, cx| {
                let of = &mut v.model.open_files;
                of.wire.store.give_back(key.source);
                of.wire.work.done(&job, budget);
                of.views.built(key, layout);
                v.file_views.running = None;
                v.file_pump(cx);
                // Its scratch freed: a trim once the window is quiet (one
                // still busy waits for it: `Trim::due`).
                v.decode_ended(cx);
                cx.notify();
            });
        })
        .detach();
        true
    }

    /// Start the next highlighting job, if none runs and no waiting
    /// rendered tab is owed the turn (R195-02): its text borrowed
    /// from the ledger (charged, never evicted, until it lands), its
    /// scratch reserved from the work budget. One the budget refuses: its
    /// view plain. A preparation, or the tones of the rows around those on
    /// screen: both off the UI thread.
    pub(crate) fn file_pump(&mut self, cx: &Context<Self>) {
        // A waiting rendered tab's turn first, if it's owed one (R195-02):
        // it starts as the frame ends ([`AppView::md_turn`]).
        if self.files_busy() || self.file_views.md.yields() {
            return;
        }
        loop {
            let of = &mut self.model.open_files;
            let fv = &mut self.file_views;
            let Some(next) = of.wire.work.next() else { return };
            let (job, budget) = match next {
                Ok(j) => {
                    fv.md.ordinary_started();
                    j
                }
                Err(FileJob::Doc(id)) => {
                    // No room in the work budget: not read, and it says so.
                    of.wire.doc_refused(id);
                    continue;
                }
                Err(FileJob::Make(x)) => {
                    // No room in the work budget: not made, and it says so.
                    of.views.no_room_extra(x);
                    fv.changes.making.remove(&x);
                    continue;
                }
                Err(FileJob::Layout(key)) => {
                    // No room in the work budget: not indexed, and it says
                    // so (never indexed here instead).
                    of.views.no_room_to_build(key);
                    continue;
                }
                Err(FileJob::Pdf(id)) => {
                    // No room to check it: not kept, and it says so.
                    of.wire.pdf_refused(id);
                    continue;
                }
                Err(FileJob::Copy(id)) => {
                    of.wire.pdf_copy_refused(id);
                    continue;
                }
                Err(j) => {
                    // No room in the work budget: plain, and it says so.
                    let key = j.view().expect("a view's");
                    of.views.short(key);
                    fv.paths.remove(&key);
                    fv.want.retain(|(k, _), _| *k != key);
                    continue;
                }
            };
            let key = match job {
                FileJob::Prepare(key) | FileJob::Tones(key, _) => key,
                // A Changes body or a diff ([`crate::filechanges`]).
                FileJob::Make(x) => {
                    if self.start_make(x, budget, cx) {
                        return;
                    }
                    continue;
                }
                FileJob::Doc(id) => {
                    if self.start_doc(id, budget, cx) {
                        return;
                    }
                    continue;
                }
                FileJob::Layout(key) => {
                    if self.start_layout(key, budget, cx) {
                        return;
                    }
                    continue;
                }
                FileJob::Pdf(id) => {
                    if self.start_pdf_check(id, budget, cx) {
                        return;
                    }
                    continue;
                }
                FileJob::Copy(id) => {
                    if self.start_pdf_copy_check(id, budget, cx) {
                        return;
                    }
                    continue;
                }
            };
            let layout = of.views.held_layout(key);
            let prepared = of.views.prepared(key);
            let input = match job {
                FileJob::Prepare(_) => fv.paths.remove(&key).map(Ok),
                FileJob::Tones(_, tab) => fv.want.remove(&(key, tab)).zip(prepared).map(|(w, p)| Err((tab, w, p))),
                FileJob::Make(_) | FileJob::Doc(_) | FileJob::Layout(_) | FileJob::Pdf(_) | FileJob::Copy(_) => None,
            };
            let parts = layout.as_ref().and(input.as_ref()).and_then(|_| of.wire.store.borrow(key.source));
            let (Some(layout), Some(input), Some(parts)) = (layout, input, parts) else {
                of.wire.work.done(&job, budget);
                if let FileJob::Prepare(_) = job {
                    of.views.plain(key);
                }
                continue;
            };
            let stop = Arc::new(AtomicBool::new(false));
            fv.running = Some((job, stop.clone()));
            fv.started += 1;
            cx.spawn(async move |this, cx| {
                let done = cx
                    .background_spawn(async move {
                        let text = parts.first().cloned().unwrap_or_default();
                        let done = match input {
                            Ok(path) => Ok(filetext::prepare(&path, &text, &layout, &|| stop.load(Ordering::Relaxed))),
                            Err((tab, want, p)) => {
                                let tones = filetext::highlight(&p, &layout, &text, want.clone());
                                Err((tab, want, p, tones))
                            }
                        };
                        drop(parts);
                        done
                    })
                    .await;
                let _ = this.update(cx, |v, cx| {
                    let of = &mut v.model.open_files;
                    of.wire.store.give_back(key.source);
                    of.wire.work.done(&job, budget);
                    match done {
                        Ok(p) => {
                            of.views.ready(key, p);
                        }
                        Err((tab, want, p, tones)) => {
                            of.views.store_tones(key, tab, &p, want, tones);
                        }
                    }
                    v.file_views.running = None;
                    v.file_pump(cx);
                    // The burst's last job (Markdown's too): a trim once
                    // the window is quiet.
                    if !v.files_busy() {
                        v.decode_ended(cx);
                    }
                    cx.notify();
                });
            })
            .detach();
            return;
        }
    }

    /// What a file tab says (§3.6, §6): its caption's words, its honest
    /// lines (a banner each), its text to draw, and whether Raw has
    /// anything to show.
    pub(crate) fn file_words(&mut self, tab: u64, f: &FileTab) -> FileWords {
        let look = self.model.open_files.look(tab, f, true);
        self.file_views.changes.unmark(tab);
        // Changes: its own words; never Markdown's (`md_shows`).
        if f.mode == FileMode::Changes {
            return self.changes_words(&look);
        }
        let shows = self.md_shows(tab, f, look.version.as_ref());
        // A retained output's: its own caption, or why it isn't kept
        // (`retained-output.md` §6), from its entry and its receipt.
        let (output, not_kept, card) = match &f.target {
            Target::Output(k) if look.now == Now::Current => {
                let wire = &self.model.open_files.wire;
                let (says, why) = wire.output_words(&f.lineage, &k.call);
                (Some(says), why, wire.output_card(&f.lineage, &k.call))
            }
            _ => (None, None, None),
        };
        let says = match output {
            Some(says) => says,
            None => look.version.as_ref().map(|v| wirefiles::caption(v, &clock)).unwrap_or_default(),
        };
        // Its honest lines (§3.6): one banner each.
        let mut lines: Vec<String> = Vec::new();
        match (look.now, &look.version, &look.attempt) {
            (Now::Closed, ..) => lines.push(wirefiles::EVICTED.into()),
            (Now::Replaced, Some(v), _) => {
                let at = v.at.as_deref().and_then(clock).map(|t| format!(" · {t}")).unwrap_or_default();
                lines.push(format!("{REPLACED}{at}"));
                lines.extend(wirefiles::content_line(v));
            }
            (Now::Replaced, None, _) => lines.push(wirefiles::NOT_KEPT_HISTORY.into()),
            (Now::Current, Some(v), _) => {
                lines.extend(wirefiles::stale_line(v, &clock));
                lines.extend(wirefiles::content_line(v));
                if v.content == Content::Empty {
                    lines.push(EMPTY.into());
                }
            }
            (Now::Current, None, Some((_, a))) => lines.extend(wirefiles::attempt_line(a, &f.raw)),
            (Now::Current, None, None) if not_kept.is_some() => lines.extend(not_kept.map(String::from)),
            // A document or a message's text no longer held: never "not on
            // the wire" (R192-04).
            (Now::Current, None, None) if f.path().is_none() => lines.push(wirefiles::EVICTED.into()),
            (Now::Current, None, None) => lines.push(wirefiles::NOT_ON_WIRE.into()),
        }
        // Rendered, showing its Source: why.
        lines.extend(shows.why);
        // A read's lines: what it can't show (§12 P1 acceptance 3).
        if shows.mode == FileMode::Source
            && look.now != Now::Closed
            && look.version.as_ref().is_some_and(|v| v.kind == wirefiles::Kind::ReadSnapshot && matches!(v.content, Content::Kept(_)))
        {
            lines.push(wirefiles::LINES_NOT_BYTES.into());
        }
        let body = self.file_text(&look, f);
        // A retained output's index being found off the UI thread, or
        // refused for room (R205-01).
        let unbuilt = match (&f.target, look.version.as_ref().map(|v| v.content)) {
            (Target::Output(_), Some(Content::Kept(source))) => {
                self.model.open_files.views.unbuilt(ViewKey { source, raw: f.mode == FileMode::Raw })
            }
            _ => None,
        };
        match unbuilt {
            Some(false) => lines.push(INDEXING.into()),
            Some(true) => lines.push(INDEX_NO_ROOM.into()),
            // Kept, but no room for its view; or for its highlighting.
            None if body.is_none() && look.version.as_ref().is_some_and(|v| matches!(v.content, Content::Kept(_))) => {
                lines.push(VIEW_REFUSED.into());
            }
            None => {}
        }
        if shows.mode == FileMode::Source && body.as_ref().is_some_and(|(key, ..)| self.model.open_files.views.no_room(*key)) {
            lines.push(NO_ROOM.into());
        }
        if shows.mode == FileMode::Source && body.as_ref().is_some_and(|(key, ..)| self.model.open_files.views.too_complex(*key)) {
            lines.push(TOO_COMPLEX.into());
        }
        let facts = body.as_ref().filter(|_| shows.mode == FileMode::Source).map(|(_, _, l)| match l.lines() {
            1 => "1 line".to_string(),
            n => format!("{} lines", filetext::grouped(n)),
        });
        let says = match (says.is_empty(), facts) {
            (false, Some(n)) if !says.contains(" lines") => format!("{says} · {n}"),
            (true, Some(n)) => n,
            _ => says,
        };
        let raw_ok = look.version.as_ref().is_some_and(|v| matches!(v.content, Content::Kept(_)))
            || matches!(look.attempt, Some((_, Attempt::Unrecognized(Held::Kept(_) | Held::Excerpt(..)))));
        // Its last change (§8): marked on its rows, or said why not; on
        // the Source drawn (Rendered's too, showing its Source), never on
        // a rendered document.
        let mut marks = None;
        if shows.mode == FileMode::Source {
            lines.extend(self.file_marks(tab, &look, &clock));
            marks = self.file_views.changes.marks(tab).and_then(|m| m.diff.clone()).filter(|d| !d.hunks.is_empty());
        }
        let says = if look.changing {
            [says.as_str(), CHANGING].iter().filter(|s| !s.is_empty()).copied().collect::<Vec<_>>().join(" · ")
        } else {
            says
        };
        // Its external open (§7.8): the file's bytes only; a projection
        // says what it is; a refusal's line, until the next open.
        let open = look.version.as_ref().filter(|v| look.now != Now::Closed && opener::wire(v).is_ok()).and_then(|v| {
            if opener::extension(&f.raw).is_some_and(|e| opener::NEVER.contains(&e.as_str())) {
                return None;
            }
            lines.extend(opener::caveat(v));
            let (words, warning) = opener::action(&f.raw, false);
            let doc = opener::Doc { lineage: f.lineage.clone(), target: f.target.clone(), chain: v.chain.clone(), content: v.content };
            Some((words, warning, doc))
        });
        lines.extend(self.file_views.opener.said.get(&tab).cloned());
        FileWords { says, lines, body, raw_ok, marks, walk: None, shows: shows.mode, open, card }
    }

    /// The file tab on screen in this pane (`w` × `h`): its caption (its
    /// folder and name, what it is, its modes and Copy), its honest lines,
    /// then its rows.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn render_file(
        &mut self,
        w: f32,
        h: f32,
        p: &Palette,
        m: &Metrics,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Some((tab, f)) = self.model.tabs.visible().and_then(|x| Some((x.id, x.file.clone()?))) else {
            return div().into_any_element();
        };
        // A document that isn't text (a PDF): its info card, never a text
        // view (P2b).
        if matches!(f.target, Target::Doc(_)) {
            let look = self.model.open_files.look(tab, &f, true);
            if let Some(d) = look.doc.as_ref().filter(|d| d.chip.kind != DocKind::Text) {
                // A valid PDF's pages, once its column is made (P3b-1c-2).
                #[cfg(all(feature = "pdf", target_os = "linux"))]
                {
                    self.pdf_shown(tab, cx);
                    if let Some(pages) = self.render_pdf(tab, &f, d, w, h, p, m, window, cx) {
                        return pages;
                    }
                    // No pages: its state's card (P3b-1c-3).
                    if let Some(card) = self.render_pdf_card(tab, &f, d, p, m, cx) {
                        return card;
                    }
                }
                return self.render_doc_card(&f, d, p, m);
            }
        }
        // What it draws now is what it keeps (§9.1).
        self.file_views.changes.begin(tab);
        let FileWords { says, lines, body, raw_ok, marks, walk, shows, open, card } = self.file_words(tab, &f);
        // An open asked for is its document's: this tab showing another
        // (a reused tab), or a newer version, drops it.
        let doc = open.as_ref().map(|o| o.2.clone());
        let asking = &mut self.file_views.opener.asking;
        if asking.as_ref().is_some_and(|(t, d)| *t == tab && Some(d) != doc.as_ref()) {
            *asking = None;
        }
        let asked = asking.as_ref().filter(|(t, _)| *t == tab).and_then(|(_, d)| Some((open.as_ref()?.1.clone()?, d.clone())));
        let consent = asked.map(|(w, d)| self.open_consent(tab, w, d, p, m, cx));
        // A retained output's info card, under the caption when asked for.
        let info = card.as_ref().map(|c| c.tip);
        let card = card.filter(|_| self.file_views.info == Some(tab)).map(|c| output_card(c, p, m));
        let caption = self.file_caption(tab, &f, shows, shown(&says), raw_ok, marks, open, info, p, m, cx);
        let cap_h = m.mono_line + 16.;
        let banners: Vec<AnyElement> = lines
            .into_iter()
            .enumerate()
            .map(|(k, l)| {
                mono(shown(&l), m.meta, p.dim)
                    .px(px(16.))
                    .py(px(4.))
                    .w_full()
                    .whitespace_normal()
                    .border_b_1()
                    .border_color(p.hair)
                    .debug_selector(move || format!("file-note {k}"))
                    .into_any_element()
            })
            .collect();
        let list = match (walk, shows, body) {
            // Changes: its path's calls ([`crate::filechanges`]).
            (Some(walk), ..) => Some(self.render_changes(tab, &f, walk, (w, h - cap_h), p, m, cx)),
            // Rendered: its view ([`crate::filemd`]), drawn this frame.
            (None, FileMode::Rendered, Some((key, ..))) => {
                self.file_views.drawn.insert(key);
                Some(self.md_drawn(tab, &f, key, w, p, m, window, cx))
            }
            // Source (asked, or Rendered's) or Raw: its rows.
            (None, shows, body) => {
                body.map(|(key, text, layout)| self.file_rows(tab, &f, shows, key, text, layout, (w, h - cap_h), p, m, window, cx))
            }
        };
        // What was asked for while it was found (a diff, a body): started.
        self.file_pump(cx);
        v_flex()
            .size_full()
            .bg(p.code)
            .debug_selector(move || format!("file-tab {tab}"))
            .child(caption)
            .children(consent)
            .children(card)
            .children(banners)
            .children(list)
            .into_any_element()
    }

    /// The caption row (§6): the dim folder and the name; what it is; the
    /// modes and Copy.
    #[allow(clippy::too_many_arguments)]
    fn file_caption(
        &self,
        tab: u64,
        f: &FileTab,
        shows: FileMode,
        says: String,
        raw_ok: bool,
        marks: Option<Arc<Diff>>,
        open: Option<(&'static str, Option<String>, opener::Doc)>,
        info: Option<Option<&'static str>>,
        p: &Palette,
        m: &Metrics,
        cx: &Context<Self>,
    ) -> impl IntoElement + use<> {
        let (dir, name) = split(&f.raw);
        let (dir, name) = (shown(dir), shown(name));
        let mode = |which: FileMode, words: &'static str| {
            let on = shows == which;
            let ink = if on { p.ink } else { p.dim };
            mono(words, m.meta, ink)
                .id(words)
                .flex_none()
                .px(px(6.))
                .cursor_pointer()
                .when(on, |d| d.bg(p.raised).child(div().absolute().size_0().debug_selector(move || format!("file-mode on {words}"))))
                .debug_selector(move || format!("file-mode {words}"))
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    cx.stop_propagation();
                    this.file_mode(tab, which);
                    cx.notify();
                }))
        };
        // A document has a name, never a path.
        let (words, sel, path) = match f.path() {
            Some(k) => ("Copy path", "file-copy-path", k.as_str().to_string()),
            None => ("Copy name", "doc-copy-name", f.raw.to_string()),
        };
        let copy_path = mono(words, m.meta, p.dim)
            .id(sel)
            .flex_none()
            .cursor_pointer()
            .debug_selector(move || sel.into())
            .on_click(move |_: &ClickEvent, _, cx: &mut App| cx.write_to_clipboard(ClipboardItem::new_string(path.clone())));
        // Its external open (§7.8): at once, or (HTML) its warning first,
        // in a row of its own under the caption.
        let open = open.map(|(words, warning, doc)| {
            mono(words, m.meta, p.dim)
                .id("file-open")
                .flex_none()
                .cursor_pointer()
                .debug_selector(move || format!("file-open {words}"))
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    cx.stop_propagation();
                    if warning.is_some() {
                        this.file_views.opener.asking = Some((tab, doc.clone()));
                    } else {
                        this.file_open_external(tab, cx);
                    }
                    cx.notify();
                }))
        });
        // Changes is a path's calls: never a retained output's, a
        // document's or a message's text (R205-02).
        let changes = f.path().is_some();
        // A retained output's: its info card, opened and closed here (§8),
        // as a mode is; its source's tooltip on what it says.
        let tip = info.flatten();
        let info = info.map(|_| {
            let on = self.file_views.info == Some(tab);
            mono("Info", m.meta, if on { p.ink } else { p.dim })
                .id("file-info")
                .flex_none()
                .px(px(6.))
                .cursor_pointer()
                .when(on, |d| d.bg(p.raised).child(div().absolute().size_0().debug_selector(|| "file-info on".into())))
                .debug_selector(|| "file-info".into())
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    cx.stop_propagation();
                    let info = &mut this.file_views.info;
                    *info = if *info == Some(tab) { None } else { Some(tab) };
                    cx.notify();
                }))
        });
        // Its last change's marks: a chip to the next, and Mark seen.
        let marks = marks.map(|d| self.marks_chip(tab, &d, p, m, cx));
        let copy_lines = f.sel.map(|_| {
            mono("Copy lines", m.meta, p.dim)
                .id("file-copy-lines")
                .flex_none()
                .cursor_pointer()
                .debug_selector(|| "file-copy-lines".into())
                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                    if let Some(t) = this.file_selection() {
                        cx.write_to_clipboard(ClipboardItem::new_string(t));
                    }
                }))
        });
        // One line when it fits, as tall as ever (`cap_h`); narrower,
        // what doesn't fit wraps under it (its height follows, the rows
        // below take what's left).
        h_flex()
            .flex_none()
            .w_full()
            .flex_wrap()
            .min_h(px(m.mono_line + 16.))
            .px(px(16.))
            .gap_x(px(12.))
            .gap_y(px(4.))
            .items_center()
            .bg(p.chrome)
            .border_b_1()
            .border_color(p.hair)
            .debug_selector(|| "file-caption".into())
            .child(
                h_flex()
                    .flex_shrink(1.)
                    .min_w_0()
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .child(mono(dir, m.meta, p.dim).flex_shrink(1.).min_w_0().overflow_hidden().text_ellipsis())
                    .child(mono(name, m.meta, p.ink).flex_none().debug_selector(|| "file-name".into())),
            )
            .child(
                mono(says, m.meta, p.dim)
                    .id("file-says")
                    .flex_grow(1.)
                    .flex_shrink(1.)
                    .min_w_0()
                    .overflow_hidden()
                    .text_ellipsis()
                    .debug_selector(|| "file-says".into())
                    .when_some(tip, |d, tip| d.tooltip(move |window, cx| source_tip(tip, "file-says-tip", window, cx))),
            )
            .children(marks)
            .when(crate::filemd::rendered(&f.raw), |d| d.child(mode(FileMode::Rendered, "Rendered")))
            .child(mode(FileMode::Source, "Source"))
            .when(raw_ok, |d| d.child(mode(FileMode::Raw, "Raw")))
            .when(changes, |d| d.child(mode(FileMode::Changes, "Changes")))
            .children(info)
            .children(copy_lines)
            .children(open)
            .child(copy_path)
    }

    /// An active HTML open's consent (§7.8), under the caption: its whole
    /// warning (wrapping), then the open and Cancel.
    fn open_consent(&self, tab: u64, warning: String, doc: opener::Doc, p: &Palette, m: &Metrics, cx: &mut Context<Self>) -> AnyElement {
        let button = |words: &'static str, color: Hsla, go: bool| {
            let doc = doc.clone();
            mono(words, m.meta, color)
                .id(words)
                .flex_none()
                .cursor_pointer()
                .debug_selector(move || format!("file-open-{}", if go { "go" } else { "cancel" }))
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    cx.stop_propagation();
                    // Consent is for a document: opened only if it's still
                    // asked for (whichever tab asked) and this tab still
                    // shows it.
                    let asked = this.file_views.opener.asking.take();
                    if go && asked.is_some_and(|(_, d)| d == doc) && this.outside_doc(tab).as_ref() == Some(&doc) {
                        this.file_open_external(tab, cx);
                    }
                    cx.notify();
                }))
        };
        v_flex()
            .w_full()
            .px(px(16.))
            .py(px(6.))
            .gap(px(6.))
            .bg(p.chrome)
            .border_b_1()
            .border_color(p.hair)
            .debug_selector(|| "file-open-confirm".into())
            .child(mono(warning, m.meta, p.ink).w_full().whitespace_normal().debug_selector(|| "file-open-warning".into()))
            .child(
                h_flex()
                    .flex_wrap()
                    .gap_x(px(16.))
                    .gap_y(px(4.))
                    .child(button("Open in browser", p.ink, true))
                    .child(button("Cancel", p.dim, false)),
            )
            .into_any_element()
    }

    /// The document tab `tab` would open outside now ([`opener::Doc`]).
    fn outside_doc(&mut self, tab: u64) -> Option<opener::Doc> {
        let f = self.file_tab_mut(tab).map(|f| f.clone())?;
        let v = self.model.open_files.look(tab, &f, true).version?;
        Some(opener::Doc { lineage: f.lineage, target: f.target, chain: v.chain, content: v.content })
    }

    /// Tab `tab`'s file opened outside the desk (§7.8): its bytes, if they
    /// are the file, copied on a background thread (typed by their
    /// content, private, exclusive), then handed to the system; or the
    /// line saying why not.
    pub(crate) fn file_open_external(&mut self, tab: u64, cx: &mut Context<Self>) {
        let Some(f) = self.file_tab_mut(tab).map(|f| f.clone()) else { return };
        let look = self.model.open_files.look(tab, &f, true);
        let Some(v) = look.version else { return };
        let said = &mut self.file_views.opener.said;
        if let Err(why) = opener::wire(&v) {
            said.insert(tab, why.words());
            cx.notify();
            return;
        }
        said.remove(&tab);
        let store = &mut self.model.open_files.wire.store;
        let (text, id) = match v.content {
            Content::Kept(id) => match store.borrow(id).and_then(|p| p.first().cloned()) {
                Some(t) => (t, Some(id)),
                None => {
                    store.give_back(id);
                    self.file_views.opener.said.insert(tab, opener::Refused::NotKept.words());
                    cx.notify();
                    return;
                }
            },
            _ => (Arc::from(""), None),
        };
        let (name, root, temps) = (f.raw.clone(), self.file_views.opener.root.clone(), self.file_views.opener.temps.clone());
        let job = cx
            .background_spawn(async move { opener::export(&temps, root.as_deref(), &name, text.as_bytes(), std::time::SystemTime::now()) });
        cx.spawn(async move |this, cx| {
            let done = job.await;
            let _ = this.update(cx, |v, cx| {
                if let Some(id) = id {
                    v.model.open_files.wire.store.give_back(id);
                }
                match done {
                    Ok(path) => v.launch(&path, cx),
                    Err(why) => {
                        v.file_views.opener.said.insert(tab, why.words());
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// `path` handed to the system's default app (no shell); tests note it.
    fn launch(&mut self, path: &std::path::Path, cx: &mut Context<Self>) {
        #[cfg(test)]
        {
            let _ = cx;
            self.file_views.opener.launched.push(path.to_path_buf());
        }
        #[cfg(not(test))]
        cx.open_with_system(path);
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
        shows: FileMode,
        key: ViewKey,
        text: Arc<str>,
        layout: Arc<Layout>,
        room: (f32, f32),
        p: &Palette,
        m: &Metrics,
        window: &mut Window,
        cx: &Context<Self>,
    ) -> AnyElement {
        self.file_views.drawn.insert(key);
        let row_h = m.mono_line;
        let rows = layout.rows();
        let scroll = self.file_views.scroll.entry(tab).or_default().clone();
        let digits = layout.last_number().max(1).to_string().len().max(3) as f32;
        let gutter = (digits * m.mono * 0.62).ceil() + 24.;
        // Its anchor: the line it opened at, at the top. A byte of it (a
        // text's, R192-06): the row it's drawn on (its part's) at the top,
        // and the view scrolled across to put it a third of the way in, as
        // that row shaped puts it; then, once the row is drawn, checked
        // where its own layout drew it and put right. The anchor is let go
        // of once it's in view.
        if let Some(n) = f.anchor {
            let from = (n, f.col.unwrap_or(0));
            let at = f.col.and_then(|c| layout.row_at(&text, n, c));
            let placed = self.file_views.reveal.get(&tab).is_some_and(|r| !r.done && r.from == from);
            let mut done = false;
            if placed && at.is_some() {
                done = self.reveal_check(tab, key, &scroll, row_h, window);
            } else if let Some(ix) = at.map(|(ix, _)| ix).or_else(|| layout.row_of_line(n)) {
                scroll.scroll_to_item_strict(ix, ScrollStrategy::Top);
                let part = |ix| match layout.row(&text, ix) {
                    Some(Row::Line { text, .. } | Row::More { text, .. }) => Some(text),
                    _ => None,
                };
                match at.and_then(|(ix, before)| Some((ix, before, part(ix)?))) {
                    Some((ix, before, part)) => {
                        let (x, w) = shaped(part, before.len(), m.mono, window);
                        let x = 3. + gutter + x - room.0 / 3.;
                        #[cfg(test)]
                        let x = self.file_views.misplace.unwrap_or(x);
                        // All of its part in the extent: never clamped short
                        // of it (Shady #192 round 3).
                        #[cfg(test)]
                        let w = if self.file_views.unheld { 0. } else { w };
                        self.file_views.wide.hold(tab, key, w);
                        let state = scroll.0.borrow();
                        state.base_handle.set_offset(point(px(-x.max(0.)), state.base_handle.offset().y));
                        let r =
                            Reveal { from, ix, at: filetext::styled(before, &[]).text.len(), seen: Rc::default(), tries: 0, done: false };
                        self.file_views.reveal.insert(tab, r);
                        window.request_animation_frame();
                    }
                    None => done = true,
                }
            }
            if done && let Some(t) = self.file_tab_mut(tab) {
                t.anchor = None;
                t.col = None;
            }
        }
        // Its last change: its top line held where the change moved it
        // (the view never scrolls by itself, §8). Source as drawn: a
        // Markdown file's Rendered showing its Source too.
        if shows == FileMode::Source {
            let top = top_row(&scroll, row_h);
            if let Some(to) = self.hold_top(tab, key, top) {
                scroll.scroll_to_item_strict(to, ScrollStrategy::Top);
            }
        }
        // Highlighting: asked for once (Source, a row a line: not parted).
        // Binary or over its cap, it has no language: plain below.
        let of = &mut self.model.open_files;
        if matches!(of.views.hl(key), Some(Hl::Unasked)) {
            if key.raw || layout.parted() {
                of.views.plain(key);
            } else if let Some(lang) = filetext::language(&f.raw, &text, &layout) {
                if of.views.pend(key, filetext::Prepared::estimate(layout.lines(), layout.run_count())) {
                    // Its grammar is the job's: reserved with it.
                    let scratch = filetext::prepare_scratch(layout.lines(), layout.run_count(), &lang.name);
                    of.wire.work.queue(FileJob::Prepare(key), scratch);
                    self.file_views.paths.insert(key, f.raw.clone());
                    self.file_pump(cx);
                }
            } else {
                of.views.plain(key);
            }
        }
        // The rows on screen (from the scroll), and the tones around them.
        let top = (-f32::from(scroll.0.borrow().base_handle.offset().y) / row_h).max(0.) as usize;
        let shown = top.min(rows)..(top + (room.1 / row_h).ceil() as usize + 1).min(rows);
        // Their tones: the window held; one around them made off the UI
        // thread if it doesn't hold them all (meanwhile, what it holds).
        let of = &mut self.model.open_files;
        let tones = of.views.window(key, tab);
        if let Some(lang) = of.views.prepared(key).and_then(|p| p.language())
            && !tones.as_ref().is_some_and(|(r, _)| viewcache::covers(r, &shown))
        {
            let want = filetext::margin(shown, rows);
            // Queued once; asked again, its rows and its reservation the
            // latest (R178-04).
            of.wire.work.queue(FileJob::Tones(key, tab), filetext::tones_scratch(&layout, &text, want.clone(), lang));
            self.file_views.want.insert((key, tab), want);
            self.file_pump(cx);
        }
        if layout.binary {
            return mono(filetext::BINARY, m.meta, p.dim).px(px(16.)).py(px(8.)).into_any_element();
        }
        // Its rows as drawn last frame: the widest held in its extent.
        let drew = self.file_views.drew.entry(tab).or_default().clone();
        if let Some((k, w)) = drew.take()
            && k == key
        {
            self.file_views.wide.hold(tab, key, w);
        }
        let widest = layout.widest();
        #[cfg(test)]
        let widest = self.file_views.ruler.unwrap_or(widest);
        // Its last change's marks, and their wash (Source).
        let now = self.file_views.changes.marks(tab).cloned().filter(|_| shows == FileMode::Source).unwrap_or_default();
        let wash = match (&now.diff, now.of) {
            (Some(_), Some(x)) => self.wash(tab, x),
            _ => 0.,
        };
        let r = Rows {
            text,
            layout: layout.clone(),
            tones,
            sel: f.sel,
            gutter,
            row_h,
            size: m.mono,
            colors: [p.code_fg, p.dim, p.sel, p.kw, p.string, p.num, p.com, p.warn],
            tab,
            ruler: (widest.1, "0".repeat(widest.0).into()),
            wide: self.file_views.wide.of(tab, key),
            marks: now.diff,
            wash,
            mark: [p.add_bg, crate::motion::mix(p.add_bg, p.ok_o, 0.45), p.ok_o],
            reveal: self.file_views.reveal.get(&tab).map(|r| (r.ix, r.at, r.seen.clone())),
            drew: (key, drew),
            scroll: scroll.clone(),
        };
        let view = cx.entity().downgrade();
        uniform_list(("file-rows", tab), rows, move |range, _, _| range.map(|ix| r.row(ix, &view)).collect::<Vec<_>>())
            .with_horizontal_sizing_behavior(ListHorizontalSizingBehavior::Unconstrained)
            .with_width_from_item(Some(widest.1))
            .track_scroll(&scroll)
            .flex_1()
            .w(px(room.0))
            .debug_selector(move || format!("file-rows {tab}"))
            .into_any_element()
    }
}
