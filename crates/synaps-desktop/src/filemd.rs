//! A Markdown file tab, Rendered (DESIGN §7.3, §12 P1d, D10): a complete
//! source within the caps drawn as a document through the render policy
//! (P0's [`render_policy`]: the allowlist, the pre-pass and the measured
//! tree), anything else its Source with a line saying why.
//!
//! - **Rendered or Source:** chosen per tab ([`FileMode`]); a Markdown file
//!   (by its extension) opens Rendered, or in the mode last chosen for one
//!   (D10's "remembered per type", this window's). A Partial, an Excerpt,
//!   a file over [`md_prepass::RENDER_MAX`] or one its plan refuses shows
//!   its Source and says why: a read's spans are never joined into what
//!   looks like a whole document.
//! - **Never parsed on the UI thread:** the document (a read's lines, one
//!   after another, or the text as written), its plan and the tree it
//!   measures are a job off the UI thread ([`Job`]). The view is made empty,
//!   laid out once on its own (the desk's extensions installed), then
//!   handed the source as an append: the kit parses an append on its
//!   executor, whatever its length (a full replacement of up to 4 KiB it
//!   parses in the frame).
//! - **One job at a time** with the file tabs' highlighting
//!   ([`crate::fileview`]): a tab's job holds its turn and its scratch
//!   (the window's work budget) from its plan until its view's parse
//!   lands. Its plan's is what its parse would hold, estimated as the
//!   transcript's is ([`md_tree::scratch`], by its largest block's
//!   pieces: its words and its bytes that may start an inline construct),
//!   and the source its assessment made it, which it holds
//!   ([`Job::scratch`]); over what a parse may hold, its assessment
//!   refuses it, before any plan. A late one (the tab closed, switched to Source,
//!   or shown another version) lands on nothing.
//! - **Tabs wait in order** (R195-02): a tab asks for a turn as it's
//!   drawn, and keeps its place in the queue while it's drawn, a new
//!   version in its tab's place; the first starts as a frame ends with the
//!   turn free. Tabs' jobs and ordinary file work's take turns.
//! - **Its view is the tab's** (its scroll and selection are the view's
//!   own), charged to its version's view state ([`view_bytes`],
//!   [`crate::viewcache::ViewCache::render`]) and let go for room
//!   (Rendered → Source, the tab says so), with its version, or with the
//!   tab.
//! - **An HTML file** ([`filehtml`]) takes the same path after a first
//!   phase of its own: its tree, written as Markdown, which is then
//!   assessed, planned and parsed as a Markdown file's text is.
//! - **Each reservation is a guard** ([`Guard`]) the job's memory owns:
//!   it goes off the UI thread with the phase's input, comes back with
//!   what the phase made, and is given back after what it covers is
//!   dropped, not when the tab stops wanting it. A view's parse outlives
//!   its window: the app keeps the view and its guard until the parse
//!   lands ([`AppView::md_outlive`], R195-01).
//! - **A panic is not recovered from:** release builds abort
//!   (`panic = "abort"`), so a guard is no panic cleanup; in a test's
//!   unwinding build a phase that panics never lands, and its turn is
//!   never given back (accepted: the test fails).

use std::borrow::Cow;
use std::collections::{HashMap, VecDeque};
use std::sync::Arc;

use gpui_kit::base::TextViewState;
use gpui_kit::component::v_flex;
use gpui_kit::*;
use synaps_client::transcript::reads::ReadLines;

use crate::app::{AppView, mono};
use crate::filehtml::{self, Converted};
use crate::md_prepass::{self, RENDER_MAX};
use crate::md_tree;
use crate::render_policy::{self, Why};
use crate::tabs::{FileMode, FileTab};
use crate::theme::{Metrics, Palette};
use crate::viewcache::ViewKey;
use crate::wirefiles::{self, Completeness, Content, SourceId, Version};
use crate::work::Guard;

/// The extensions of a Markdown file.
pub(crate) const EXTENSIONS: [&str; 6] = ["md", "markdown", "mdown", "mkd", "mkdn", "mdwn"];

/// What a tab chosen Rendered says while its view is made.
pub(crate) const RENDERING: &str = "rendering…";

/// Whether `path` names a Markdown file (by its extension).
pub(crate) fn markdown(path: &str) -> bool {
    let name = path.rsplit(['/', '\\']).next().unwrap_or(path);
    name.rsplit_once('.').is_some_and(|(stem, ext)| !stem.is_empty() && EXTENSIONS.iter().any(|m| ext.eq_ignore_ascii_case(m)))
}

/// Whether `path` names a file that may be Rendered: Markdown or HTML.
pub(crate) fn rendered(path: &str) -> bool {
    markdown(path) || filehtml::html(path)
}

/// The mode a file tab of `path` opens in: a Markdown or HTML file's the
/// one last chosen for its type (`chosen`), else Rendered; any other's
/// Source.
pub(crate) fn mode_for(path: &str, chosen: Option<FileMode>) -> FileMode {
    if rendered(path) { chosen.unwrap_or(FileMode::Rendered) } else { FileMode::Source }
}

/// Why a Markdown file chosen Rendered shows its Source.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum NotRendered {
    /// Some of its lines: rendered, they'd read as a whole document.
    Partial,
    /// Cut by this desk's own cap.
    Excerpt,
    /// Over [`RENDER_MAX`].
    Large,
    /// Its plan's: over a cap of the render policy, or safe mode.
    Policy(Why),
    /// An HTML file's tree or conversion: over a cap of its own.
    Html(crate::html_md::Refused),
    /// No room for its view, or for its job.
    NoRoom,
}

impl NotRendered {
    /// The line it says.
    pub(crate) fn words(self) -> String {
        match self {
            NotRendered::Partial => "not rendered: only part of the file was read; showing the source".into(),
            NotRendered::Excerpt => "not rendered: an excerpt of the file; showing the source".into(),
            NotRendered::Large => format!("not rendered: over {}; showing the source", wirefiles::size(RENDER_MAX)),
            NotRendered::Policy(why) => why.words().unwrap_or_default().into(),
            NotRendered::Html(r) => filehtml::words(r),
            NotRendered::NoRoom => "not rendered: no room for it with the other open files; showing the source".into(),
        }
    }
}

/// Whether version `v` may be rendered (§7.3, D10), by what it is: its
/// source if so; else why not (none: nothing to render, its own lines say
/// why). Its plan decides the rest ([`Job`]).
pub(crate) fn renderable(v: &Version) -> Result<SourceId, Option<NotRendered>> {
    let Content::Kept(id) = v.content else { return Err(None) };
    match v.completeness {
        Completeness::Partial => Err(Some(NotRendered::Partial)),
        Completeness::Excerpt => Err(Some(NotRendered::Excerpt)),
        Completeness::Complete if v.len > RENDER_MAX => Err(Some(NotRendered::Large)),
        Completeness::Complete => Ok(id),
    }
}

/// A file's text as a document: a read's lines, one after another (its
/// line endings and final newline unknown: `\n` each), else the text as
/// written.
pub(crate) fn document(text: &str, lines: Option<&ReadLines>) -> String {
    let Some(l) = lines else { return text.to_string() };
    let mut doc = String::with_capacity(text.len());
    for (_, line) in l.lines(text) {
        doc.push_str(line);
        doc.push('\n');
    }
    doc
}

/// A tab's job, first: its version's document, and what its parse would
/// hold, estimated (what the plan's scratch is reserved from).
pub(crate) struct Assess {
    pub(crate) text: Arc<str>,
    pub(crate) lines: Option<ReadLines>,
    pub(crate) safe: bool,
}

/// What an [`Assess`] made.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Assessed {
    /// To plan: its job, and what the parse of the source it is handed
    /// would hold, estimated (`parse`, [`md_tree::scratch`]). The work its
    /// plan reserves is [`Job::scratch`]: that and what it is handed.
    Plan {
        job: Job,
        parse: usize,
    },
    Refused(Why),
}

impl Assess {
    /// The document and its estimate (on whatever thread runs it): the
    /// render policy's first steps (lone CRs, the allowlist, the pre-pass),
    /// made once, here: its job is handed what they made (Shady's round 5
    /// on #179, R179-R5-01), not the document to make it again.
    pub(crate) fn run(self) -> Assessed {
        if self.safe {
            return Assessed::Refused(Why::Safe);
        }
        let doc = document(&self.text, self.lines.as_ref());
        let normal = md_tree::normalize(&doc);
        let rw = md_prepass::rewrite(&normal);
        let measured = rw.as_ref().map_or(&*normal, |r| r.text.as_str());
        // The pre-pass, then what its parse would hold, as the
        // transcript's are ([`md_tree::admit`]): over what a parse may
        // hold, refused here, before any plan is reserved or made.
        match md_tree::admit(measured) {
            Ok(a) => {
                let parse = md_tree::scratch(measured.len(), a.nodes, md_tree::block_pieces(measured));
                // The view's source: the rewrite (its edits dropped, its
                // room for the document given back), else the document,
                // and then what is measured if not that (its lone CRs).
                let job = match rw {
                    Some(r) => {
                        let mut source = r.text;
                        source.shrink_to_fit();
                        Job { source, normal: None }
                    }
                    None => {
                        let normal = match normal {
                            Cow::Owned(n) => Some(n),
                            Cow::Borrowed(_) => None,
                        };
                        Job { source: doc, normal }
                    }
                };
                Assessed::Plan { job, parse }
            }
            Err(r) => Assessed::Refused(Why::Complex(r)),
        }
    }
}

/// A tab's job, then: the render policy's plan of its document, its
/// first steps made by its [`Assess`]: the source its view is handed (the
/// document, or its rewrite), and the text its parser is (the source with
/// its lone CRs made line endings: none if the source has none).
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Job {
    pub(crate) source: String,
    pub(crate) normal: Option<String>,
}

/// What a [`Job`] made.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Made {
    /// To render: the source the view is handed (the document, or its
    /// rewrite) and its tree's nodes.
    Render { source: String, nodes: usize },
    /// Shown as source: why.
    Refused(Why),
}

impl Job {
    /// The bytes it is handed, which it holds until its view is made.
    pub(crate) fn held(&self) -> usize {
        self.source.capacity() + self.normal.as_ref().map_or(0, String::capacity)
    }

    /// The work its plan reserves, its parse's estimate being `parse`:
    /// that, and what it is handed ([`Job::held`]), held while it runs and
    /// then until its view is made.
    pub(crate) fn scratch(&self, parse: usize) -> usize {
        parse + self.held()
    }

    /// The plan, made (on whatever thread runs it): the bound on what its
    /// parser is handed ([`md_tree::Stream::hand`], as
    /// [`render_policy::plan_stream`] checks it), nothing made again.
    pub(crate) fn run(self) -> Made {
        let measured = self.normal.as_deref().unwrap_or(&self.source);
        match md_tree::Stream::hand(None, &self.source, measured).map(|s| s.nodes()) {
            Ok(nodes) => Made::Render { source: self.source, nodes },
            Err(e) => Made::Refused(Why::Complex(e)),
        }
    }
}

/// The work budget's reservation for a tab's [`Assess`] of a `len`-byte
/// file: its document, the allowlist's and the lone CRs' copies, and the
/// pre-pass's delimiter runs (at most one a byte, 24 bytes each, in a
/// vector that doubles: up to 48 bytes a byte, 72 while it grows if its
/// old buffer is copied to its new). Measured (`filemd_tests`): 49 bytes a
/// byte at worst, a run a byte.
pub(crate) fn assess_scratch(len: usize) -> usize {
    ASSESS_PER_BYTE * len + ASSESS_BASE
}

pub(crate) const ASSESS_PER_BYTE: usize = 80;
pub(crate) const ASSESS_BASE: usize = 16 << 10;

/// The view state a tab's rendered view of a `len`-byte source of `nodes`
/// nodes holds at most: the kit's copies of its text, its tree, and its
/// parser's. Measured (`filemd_ui_tests`): about 1.2 KiB a node at most
/// (headings), 3.5 bytes a byte (one fence, one node). Its layout's shaped
/// lines are the window's (as the transcript's are), not the view's.
pub(crate) fn view_bytes(len: usize, nodes: usize) -> usize {
    VIEW_PER_BYTE * len + VIEW_PER_NODE * nodes + VIEW_BASE
}

pub(crate) const VIEW_PER_BYTE: usize = 8;
pub(crate) const VIEW_PER_NODE: usize = 1280;
pub(crate) const VIEW_BASE: usize = 256 << 10;

/// A tab's rendered view.
enum TabMd {
    /// Its plan is being made: the job running (none other starts until
    /// it lands, so it's the one).
    Planning {
        source: SourceId,
    },
    /// Planned, its view's state reserved: the source to hand its view,
    /// made in the next frame that draws the tab (a layout needs one).
    /// From here until its parse lands its view state's charge is pinned
    /// (`pinned` bytes, [`ViewCache::pin`]): no close, eviction or room
    /// made for another view can spend it while the job may still make or
    /// parse the view (R179-R2-01).
    Planned {
        source: SourceId,
        text: String,
        pinned: usize,
    },
    /// Handed its source (`len` bytes); its parse pending.
    Parsing {
        source: SourceId,
        view: Entity<TextViewState>,
        _redraw: Subscription,
        len: usize,
        pinned: usize,
    },
    Ready {
        source: SourceId,
        view: Entity<TextViewState>,
        _redraw: Subscription,
    },
    /// No room for its view or its job: Source, saying so.
    NoRoom {
        source: SourceId,
    },
}

impl TabMd {
    fn source(&self) -> SourceId {
        match self {
            TabMd::Planning { source, .. }
            | TabMd::Planned { source, .. }
            | TabMd::Parsing { source, .. }
            | TabMd::Ready { source, .. }
            | TabMd::NoRoom { source } => *source,
        }
    }
}

/// Where a tab's job is: an HTML file's tree and conversion, its
/// assessment or its plan off the UI thread (a
/// landing gives its turn back if the tab no longer waits), planned (its
/// view to be made in a frame), its view's parse, or that view let go while
/// the kit may still be parsing it ([`Draining`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Phase {
    Convert,
    Assess,
    Plan,
    Planned,
    Parse,
    Drain,
}

/// A view let go while the kit may still be parsing it (R179-01): the kit
/// parses on its executor in one poll that dropping the view can't stop,
/// so the view (the parse's owner), its view state's charge (pinned) and
/// the job's turn and scratch are kept until that parse lands; then all go.
struct Draining {
    tab: u64,
    view: Entity<TextViewState>,
    _redraw: Subscription,
    len: usize,
    pinned: usize,
}

/// A tab's ask for a turn (R195-02): its version's source (`key`), whether
/// it's an HTML file's, its length and its read's lines; and whether its
/// tab asked in this frame (one that didn't leaves the queue as the frame
/// ends).
struct Waiting {
    tab: u64,
    key: ViewKey,
    html: bool,
    len: usize,
    lines: Option<ReadLines>,
    asked: bool,
}

/// A tab's job running, and its reservation while the UI thread holds
/// what it covers (from its plan's landing until its view's parse lands);
/// none while a phase off the UI thread owns it ([`Landed`]).
struct Running {
    tab: u64,
    phase: Phase,
    budget: Option<Guard>,
}

/// What a phase off the UI thread made, and its reservation: given back
/// after what it covers (a struct's fields drop in order).
pub(crate) struct Landed<T> {
    pub(crate) made: T,
    pub(crate) guard: Guard,
}

/// The window's Markdown file tabs' state: each tab's rendered view, the
/// versions their plans refused, and the job running.
#[derive(Default)]
pub(crate) struct MdFiles {
    tabs: HashMap<u64, TabMd>,
    /// Versions (by source) a plan, or an HTML file's tree or
    /// conversion, refused: why.
    refused: HashMap<SourceId, NotRendered>,
    /// The job running.
    running: Option<Running>,
    /// Its view let go while its parse may run (its phase [`Phase::Drain`]).
    draining: Option<Draining>,
    /// Tabs waiting for a turn, in the order they first asked: a new
    /// version keeps its tab's place (R195-02).
    waiting: VecDeque<Waiting>,
    /// A waiting tab goes before ordinary file work's next job: an
    /// ordinary job started since a tab's last did. The two take turns, so
    /// a tab drawn each frame starts within its place's worth of tabs'
    /// jobs, each followed by at most one ordinary job (R195-02).
    owed: bool,
    /// Ordinary work's next job waited for a tab's since the last frame
    /// ended: pumped again as the next ends.
    deferred: bool,
    /// The mode last chosen for a Markdown file (D10).
    pub(crate) chosen: Option<FileMode>,
    /// The mode last chosen for an HTML file (D10: per type).
    pub(crate) chosen_html: Option<FileMode>,
    /// Jobs started (tests).
    pub(crate) started: u64,
}

impl MdFiles {
    /// Whether a tab's job runs (highlighting waits its turn).
    pub(crate) fn busy(&self) -> bool {
        self.running.is_some()
    }

    /// Whether ordinary file work's next job waits for a tab's (owed the
    /// turn): if so, it's pumped again as the frame ends.
    pub(crate) fn yields(&mut self) -> bool {
        let first = self.owed && !self.waiting.is_empty();
        self.deferred |= first;
        first
    }

    /// An ordinary job started: a waiting tab's turn is next.
    pub(crate) fn ordinary_started(&mut self) {
        self.owed = true;
    }

    /// Tab `tab` asks for a turn for `version` (of `key`): in its place
    /// if it waits already (its version the latest), else last.
    fn ask(&mut self, tab: u64, key: ViewKey, html: bool, version: &Version) {
        match self.waiting.iter_mut().find(|w| w.tab == tab) {
            Some(w) => {
                w.asked = true;
                if w.key != key {
                    (w.key, w.html, w.len, w.lines) = (key, html, version.len, version.lines.clone());
                }
            }
            None => self.waiting.push_back(Waiting { tab, key, html, len: version.len, lines: version.lines.clone(), asked: true }),
        }
    }

    /// The mode last chosen for a file of `path`'s type, if any (D10).
    pub(crate) fn chosen_for(&self, path: &str) -> Option<FileMode> {
        if markdown(path) {
            self.chosen
        } else if filehtml::html(path) {
            self.chosen_html
        } else {
            None
        }
    }
}

/// `view`'s parse (of `len` bytes) and its reservation, kept by the app,
/// no window, until the parse lands (R195-01); then both go, the view
/// first. Already landed: both go now. (The view's own teardown after its
/// parse landed is #179's disclosed tail.)
fn outlive(view: Entity<TextViewState>, len: usize, guard: Guard, cx: &mut App) {
    let landed = move |view: &Entity<TextViewState>, cx: &App| view.read(cx).rendered_text().source().len() == len;
    if landed(&view, cx) {
        drop(view);
        drop(guard);
        return;
    }
    let mut kept = Some(Landed { made: view.clone(), guard });
    cx.observe(&view, move |view, cx| {
        if kept.is_some() && landed(&view, cx) {
            #[cfg(test)]
            crate::wakes::note(|| format!("markdown file view outlived its window, its parse of {len} bytes landed"));
            drop(kept.take());
        }
    })
    .detach();
}

/// What a file tab shows ([`AppView::md_shows`]): its mode as drawn, and
/// the line saying why Rendered shows the Source.
pub(crate) struct Shows {
    pub(crate) mode: FileMode,
    pub(crate) why: Option<String>,
}

impl AppView {
    /// What file tab `tab` (`f`, showing `version`) draws: Rendered while
    /// its view is made or drawn; Source (saying why) when its version
    /// can't be, its plan refused it, or there was no room.
    pub(crate) fn md_shows(&self, tab: u64, f: &FileTab, version: Option<&Version>) -> Shows {
        let source = |why: Option<NotRendered>| Shows { mode: FileMode::Source, why: why.map(NotRendered::words) };
        if f.mode != FileMode::Rendered {
            return Shows { mode: f.mode, why: None };
        }
        let Some(v) = version.filter(|_| rendered(&f.raw)) else { return source(None) };
        let id = match renderable(v) {
            Ok(id) => id,
            Err(why) => return source(why),
        };
        if render_policy::safe::on() {
            return source(Some(NotRendered::Policy(Why::Safe)));
        }
        let md = &self.file_views.md;
        if let Some(why) = md.refused.get(&id) {
            return source(Some(*why));
        }
        match md.tabs.get(&tab) {
            Some(TabMd::NoRoom { source: s }) if *s == id => source(Some(NotRendered::NoRoom)),
            _ => Shows { mode: FileMode::Rendered, why: None },
        }
    }

    /// File tab `tab`'s rendered view of `version` (its source `key`; an
    /// HTML file's if `html`), if made and parsed; else none (meanwhile a
    /// line says so), its turn asked for if it has no job.
    pub(crate) fn md_body(
        &mut self,
        tab: u64,
        version: &Version,
        key: ViewKey,
        html: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let md = &self.file_views.md;
        match md.tabs.get(&tab) {
            Some(TabMd::Ready { source, view, .. }) if *source == key.source => {
                if self.model.open_files.views.rendered(key, tab) {
                    let view = view.clone();
                    let this = cx.entity().downgrade();
                    let tv = render_policy::text_view(&view, false, &self.pictures, move |clicked, _, cx| {
                        // A file's own links (relative to it) aren't P2a's:
                        // not opened, as any other.
                        let (render_policy::Clicked::Refused(url) | render_policy::Clicked::File { url, .. }) = clicked;
                        let _ = this.update(cx, |v, cx| {
                            v.link_refused = Some(url);
                            cx.notify();
                        });
                    });
                    return Some(tv.scrollable(true).selectable(true).into_any_element());
                }
                // Let go for room: Source, saying so.
                self.md_drop(tab);
                self.file_views.md.tabs.insert(tab, TabMd::NoRoom { source: key.source });
                return None;
            }
            Some(TabMd::Planned { source, .. }) if *source == key.source => {
                if let Some(TabMd::Planned { text, pinned, .. }) = self.file_views.md.tabs.remove(&tab) {
                    self.md_make(tab, key.source, text, pinned, window, cx);
                }
                return None;
            }
            Some(t) if t.source() == key.source => return None,
            // Another version's: let go now, a planned one's turn given
            // back now (no frame may come to), a parse's as it lands.
            Some(_) => {
                self.md_drop(tab);
                self.md_lost(cx);
            }
            None => {}
        }
        // Its turn asked for, in its place: started as the frame ends, if
        // it's first and the turn is free ([`AppView::md_turn`]).
        self.file_views.md.ask(tab, key, html, version);
        None
    }

    /// The frame drawn (R195-02): tabs that didn't ask for a turn in it
    /// leave the queue; with the turn free, ordinary file work's next job
    /// if it's owed the turn, then the first waiting tab's (one that can't
    /// start goes, and the next is asked), then ordinary work's.
    pub(crate) fn md_turn(&mut self, cx: &mut Context<Self>) {
        let md = &mut self.file_views.md;
        if md.waiting.is_empty() && !std::mem::take(&mut md.deferred) {
            return;
        }
        md.deferred = false;
        md.waiting.retain_mut(|w| std::mem::take(&mut w.asked));
        self.file_pump(cx);
        while !self.files_busy()
            && let Some(w) = self.file_views.md.waiting.pop_front()
        {
            self.md_start(w, cx);
        }
        self.file_pump(cx);
    }

    /// Tab `w.tab`'s turn: its job's first phase reserved and started (an
    /// HTML file's tree and conversion, else its assessment); or no room,
    /// its Source saying so.
    fn md_start(&mut self, w: Waiting, cx: &mut Context<Self>) {
        let Waiting { tab, key, html, len, lines, .. } = w;
        let of = &mut self.model.open_files;
        let need = if html { filehtml::scratch(len, lines.is_some()) } else { assess_scratch(len) };
        let Some(budget) = of.wire.work.guard(need) else {
            self.file_views.md.tabs.insert(tab, TabMd::NoRoom { source: key.source });
            cx.notify();
            return;
        };
        let Some(parts) = of.wire.store.borrow(key.source) else {
            drop(budget);
            return;
        };
        let text = parts.first().cloned().unwrap_or_default();
        let md = &mut self.file_views.md;
        md.started += 1;
        md.owed = false;
        md.tabs.insert(tab, TabMd::Planning { source: key.source });
        let phase = if html { Phase::Convert } else { Phase::Assess };
        md.running = Some(Running { tab, phase, budget: None });
        if html {
            let job = filehtml::Convert { text, lines, guard: budget };
            #[cfg(test)]
            crate::wakes::note(|| format!("html file {tab} written off the frame, {} bytes", job.text.len()));
            let converted = cx.background_spawn(async move {
                let at = std::time::Instant::now();
                (job.run(), at.elapsed())
            });
            cx.spawn(async move |this, cx| {
                let (converted, spent) = converted.await;
                let _ = this.update(cx, |v, cx| {
                    v.model.open_files.wire.store.give_back(key.source);
                    v.md_converted(tab, key, converted, spent, cx)
                });
            })
            .detach();
            return;
        }
        let job = Landed { made: Assess { text, lines, safe: render_policy::safe::on() }, guard: budget };
        #[cfg(test)]
        crate::wakes::note(|| format!("markdown file plan {tab} off the frame, {} bytes", job.made.text.len()));
        self.md_assess(tab, key, job, true, std::time::Duration::ZERO, cx);
    }

    /// Tab `tab`'s HTML file (`key`) written as Markdown: its reservation
    /// exchanged for its assessment's, which goes on as a Markdown file's
    /// does; or refused, saying which cap; or no room. Dropped, with its
    /// reservation, if the tab no longer waits for it.
    fn md_converted(&mut self, tab: u64, key: ViewKey, converted: Converted, spent: std::time::Duration, cx: &mut Context<Self>) {
        if !self.md_waits(tab, key) {
            drop(converted);
            self.md_release(tab, cx);
            cx.notify();
            return;
        }
        let (text, mut guard) = match converted {
            Converted::Refused(r) => {
                self.file_views.md.refused.insert(key.source, NotRendered::Html(r));
                self.file_views.md.tabs.remove(&tab);
                self.md_release(tab, cx);
                cx.notify();
                return;
            }
            Converted::Markdown { text, guard } => (text, guard),
        };
        #[cfg(test)]
        crate::wakes::note(|| format!("html file {tab} written: {} bytes of Markdown, {} B kept", text.len(), guard.bytes()));
        if !guard.exchange(filehtml::assessment(text.len())) {
            drop(text);
            drop(guard);
            self.file_views.md.tabs.insert(tab, TabMd::NoRoom { source: key.source });
            self.md_release(tab, cx);
            cx.notify();
            return;
        }
        if let Some(r) = self.file_views.md.running.as_mut().filter(|r| r.tab == tab) {
            r.phase = Phase::Assess;
        }
        let job = Landed { made: Assess { text, lines: None, safe: render_policy::safe::on() }, guard };
        self.md_assess(tab, key, job, false, spent, cx);
    }

    /// Tab `tab`'s assessment, off the UI thread with its reservation;
    /// landing at [`AppView::md_assessed`], its text's borrow of the
    /// store given back then if `borrowed` (a Markdown file's; an HTML
    /// file's Markdown is its job's own).
    fn md_assess(
        &mut self,
        tab: u64,
        key: ViewKey,
        job: Landed<Assess>,
        borrowed: bool,
        spent: std::time::Duration,
        cx: &mut Context<Self>,
    ) {
        let assessed = cx.background_spawn(async move {
            let at = std::time::Instant::now();
            let Landed { made: job, guard } = job;
            let made = job.run();
            (Landed { made, guard }, at.elapsed())
        });
        cx.spawn(async move |this, cx| {
            let (landed, assessing) = assessed.await;
            let _ = this.update(cx, |v, cx| {
                if borrowed {
                    v.model.open_files.wire.store.give_back(key.source);
                }
                v.md_assessed(tab, key, landed, spent + assessing, cx)
            });
        })
        .detach();
    }

    /// Whether tab `tab` still waits for its job of `key`'s.
    fn md_waits(&self, tab: u64, key: ViewKey) -> bool {
        matches!(self.file_views.md.tabs.get(&tab), Some(TabMd::Planning { source }) if *source == key.source)
    }

    /// Tab `tab`'s assessment (of `key`) landed: its reservation
    /// exchanged for its plan's (from its estimate), its plan off the UI
    /// thread; or the version refused; or no room. Dropped, with its
    /// reservation, if the tab no longer waits for it.
    fn md_assessed(&mut self, tab: u64, key: ViewKey, landed: Landed<Assessed>, spent: std::time::Duration, cx: &mut Context<Self>) {
        if !self.md_waits(tab, key) {
            drop(landed);
            self.md_release(tab, cx);
            cx.notify();
            return;
        }
        let Landed { made, mut guard } = landed;
        let (job, parse) = match made {
            Assessed::Refused(why) => {
                drop(guard);
                self.file_views.md.refused.insert(key.source, NotRendered::Policy(why));
                self.file_views.md.tabs.remove(&tab);
                self.md_release(tab, cx);
                cx.notify();
                return;
            }
            Assessed::Plan { job, parse } => (job, parse),
        };
        // A view the window's view state could never hold (its text alone
        // over it), or no room for its plan beside the rest: no plan.
        let scratch = job.scratch(parse);
        #[cfg(test)]
        crate::wakes::note(|| format!("markdown file plan {tab} reserved {scratch} B: its parse {parse} B, handed {} B", job.held()));
        if view_bytes(job.source.len(), 0) > self.model.open_files.views.cap() || !guard.exchange(scratch) {
            drop(job);
            drop(guard);
            self.file_views.md.tabs.insert(tab, TabMd::NoRoom { source: key.source });
            self.md_release(tab, cx);
            cx.notify();
            return;
        }
        if let Some(r) = self.file_views.md.running.as_mut().filter(|r| r.tab == tab) {
            r.phase = Phase::Plan;
        }
        let job = Landed { made: job, guard };
        let made = cx.background_spawn(async move {
            let at = std::time::Instant::now();
            let Landed { made: job, guard } = job;
            let made = job.run();
            (Landed { made, guard }, at.elapsed())
        });
        cx.spawn(async move |this, cx| {
            let (landed, planned) = made.await;
            let _ = this.update(cx, |v, cx| {
                #[cfg(test)]
                crate::wakes::note(|| format!("markdown file plan {tab} made in {:.1} ms", (spent + planned).as_secs_f64() * 1e3));
                #[cfg(not(test))]
                let _ = (spent, planned);
                v.md_landed(tab, key, landed, cx)
            });
        })
        .detach();
    }

    /// Tab `tab`'s plan (of `key`) landed: its view's state
    /// reserved, its source kept for the frame that makes it; or the
    /// version refused; or no room. Dropped if the tab no longer waits for
    /// it.
    fn md_landed(&mut self, tab: u64, key: ViewKey, landed: Landed<Made>, cx: &mut Context<Self>) {
        if !self.md_waits(tab, key) {
            drop(landed);
            self.md_release(tab, cx);
            cx.notify();
            return;
        }
        let Landed { made, guard } = landed;
        match made {
            Made::Refused(why) => {
                drop(guard);
                self.file_views.md.refused.insert(key.source, NotRendered::Policy(why));
                self.file_views.md.tabs.remove(&tab);
                self.md_release(tab, cx);
            }
            Made::Render { source, nodes } => {
                let views = &mut self.model.open_files.views;
                if views.render(key, tab, view_bytes(source.len(), nodes)) {
                    let pinned = views.pin(key, tab);
                    let md = &mut self.file_views.md;
                    md.tabs.insert(tab, TabMd::Planned { source: key.source, text: source, pinned });
                    // From here its view (made in a frame, then the kit's
                    // parse of it) is the UI thread's: so is its guard.
                    if let Some(r) = md.running.as_mut().filter(|r| r.tab == tab) {
                        r.phase = Phase::Planned;
                        r.budget = Some(guard);
                    }
                } else {
                    drop(source);
                    drop(guard);
                    self.file_views.md.tabs.insert(tab, TabMd::NoRoom { source: key.source });
                    self.md_release(tab, cx);
                }
            }
        }
        cx.notify();
    }

    /// Tab `tab`'s view of `source`, made in a frame: empty and laid out
    /// once, as a root of its own (that installs the desk's extensions:
    /// raw HTML off), then handed `text` as an append, which the kit
    /// parses on its executor.
    fn md_make(&mut self, tab: u64, source: SourceId, text: String, pinned: usize, window: &mut Window, cx: &mut Context<Self>) {
        #[cfg(test)]
        let at = std::time::Instant::now();
        let view = cx.new(|cx| TextViewState::markdown("", cx));
        render_policy::text_view(&view, false, &self.pictures, |_, _, _| {}).into_any_element().layout_as_root(
            size(AvailableSpace::MinContent, AvailableSpace::MinContent),
            window,
            cx,
        );
        let redraw = cx.observe(&view, move |v, view, cx| v.md_file_parsed(tab, &view, cx));
        let len = text.len();
        view.update(cx, |s, cx| s.push_str(&text, cx));
        #[cfg(test)]
        {
            let parsed = view.read(cx).rendered_text().source().len();
            crate::wakes::note(|| format!("markdown file view {tab} handed {len} bytes, parsed {parsed} in the frame"));
            crate::wakes::note(|| format!("markdown file view {tab} made in {:.1} ms", at.elapsed().as_secs_f64() * 1e3));
        }
        let md = &mut self.file_views.md;
        md.tabs.insert(tab, TabMd::Parsing { source, view, _redraw: redraw, len, pinned });
        if let Some(r) = md.running.as_mut().filter(|r| r.tab == tab) {
            r.phase = Phase::Parse;
        }
        if len == 0 {
            self.md_ready(tab, cx);
        }
    }

    /// Tab `tab`'s view changed: drawn again, and once its parse has landed
    /// (all of its source), it's ready and the next job may start.
    fn md_file_parsed(&mut self, tab: u64, view: &Entity<TextViewState>, cx: &mut Context<Self>) {
        let landed = |len: usize, cx: &Context<Self>| view.read(cx).rendered_text().source().len() == len;
        let md = &self.file_views.md;
        if md.draining.as_ref().is_some_and(|d| d.view == *view && landed(d.len, cx)) {
            let d = self.file_views.md.draining.take().expect("draining");
            self.model.open_files.views.unpin(d.pinned);
            #[cfg(test)]
            crate::wakes::note(|| format!("markdown file view {} let go, its parse of {} bytes landed", d.tab, d.len));
            let tab = d.tab;
            drop(d);
            self.md_release(tab, cx);
        } else if let Some(TabMd::Parsing { len, .. }) = md.tabs.get(&tab)
            && landed(*len, cx)
        {
            self.md_ready(tab, cx);
        }
        cx.notify();
    }

    /// Tab `tab`'s parse landed: its view state's charge on its entry
    /// again, evictable as any rendered view's; its entry gone meanwhile
    /// (evicted off screen), the view goes too (made again when shown).
    fn md_ready(&mut self, tab: u64, cx: &mut Context<Self>) {
        let md = &mut self.file_views.md;
        if let Some(TabMd::Parsing { source, view, _redraw, pinned, .. }) = md.tabs.remove(&tab)
            && self.model.open_files.views.unpin_into(ViewKey { source, raw: false }, tab, pinned)
        {
            md.tabs.insert(tab, TabMd::Ready { source, view, _redraw });
        }
        self.md_release(tab, cx);
    }

    /// Tab `tab`'s job, if it runs, ended: its turn given back (and its
    /// reservation, if the UI thread holds it), the next job
    /// (highlighting's too) may start.
    fn md_release(&mut self, tab: u64, cx: &Context<Self>) {
        let md = &mut self.file_views.md;
        if md.running.as_ref().is_some_and(|r| r.tab == tab) {
            drop(md.running.take());
            self.file_pump(cx);
        }
    }

    /// Tab `tab`'s rendered view let go. A plan running for it keeps its
    /// turn until it lands (on nothing); so does a view parsing, kept, its
    /// view state's charge still pinned ([`Draining`]); a view not made
    /// gives its charge back now and its turn in the frame, or at once
    /// ([`AppView::md_lost`]).
    pub(crate) fn md_drop(&mut self, tab: u64) {
        let md = &mut self.file_views.md;
        md.waiting.retain(|w| w.tab != tab);
        let Some(t) = md.tabs.remove(&tab) else { return };
        let key = ViewKey { source: t.source(), raw: false };
        let views = &mut self.model.open_files.views;
        match t {
            TabMd::Parsing { view, _redraw, len, pinned, .. } => {
                if let Some(r) = md.running.as_mut().filter(|r| r.tab == tab) {
                    r.phase = Phase::Drain;
                }
                md.draining = Some(Draining { tab, view, _redraw, len, pinned });
            }
            TabMd::Planned { pinned, .. } => views.unpin(pinned),
            _ => views.unrender(key, tab),
        }
    }

    /// The window gone (its view released; R195-01): a view whose parse
    /// may still run, its tab's or let go ([`Draining`]), is kept by the
    /// app with its job's reservation until that parse lands
    /// ([`outlive`]): the kit parses in one poll that dropping the view
    /// can't stop, so its release is no acknowledgement. A job in any
    /// other phase is no window's to keep: off the UI thread its phase
    /// owns its guard (landing on nothing); planned, its source and guard
    /// go with the window, in that order.
    pub(crate) fn md_outlive(&mut self, cx: &mut App) {
        let md = &mut self.file_views.md;
        let Some(r) = md.running.take_if(|r| matches!(r.phase, Phase::Parse | Phase::Drain)) else { return };
        let parse = match r.phase {
            Phase::Parse => match md.tabs.remove(&r.tab) {
                Some(TabMd::Parsing { view, len, .. }) => Some((view, len)),
                _ => None,
            },
            _ => md.draining.take().map(|d| (d.view, d.len)),
        };
        if let (Some((view, len)), Some(guard)) = (parse, r.budget) {
            outlive(view, len, guard, cx);
        }
    }

    /// File tab `tab` shows `mode`: leaving Rendered lets its view go; a
    /// Markdown or HTML file's Rendered or Source is the next one's of its
    /// type (D10).
    pub(crate) fn md_mode(&mut self, tab: u64, f: &FileTab, mode: FileMode) {
        if mode != FileMode::Rendered {
            self.md_drop(tab);
        }
        // Rendered or Source only: never Raw, nor Changes (a path's calls,
        // not how its file reads).
        if matches!(mode, FileMode::Rendered | FileMode::Source) {
            let md = &mut self.file_views.md;
            if markdown(&f.raw) {
                md.chosen = Some(mode);
            } else if filehtml::html(&f.raw) {
                md.chosen_html = Some(mode);
            }
        }
    }

    /// A frame's open file tabs: rendered views of closed tabs, of
    /// versions let go, or evicted (off screen) go; one on screen let go
    /// for room says so. So do the refusals of sources gone. A plan whose
    /// tab went lands on nothing; a parse whose view went keeps its turn
    /// until it lands ([`Draining`]); a planned view not made gives its
    /// turn back now.
    pub(crate) fn md_frame(&mut self, open: &[(u64, bool)], cx: &Context<Self>) {
        let views = &self.model.open_files.views;
        let store = &self.model.open_files.wire.store;
        let mut gone: Vec<u64> = Vec::new();
        let mut short: Vec<(u64, SourceId)> = Vec::new();
        for (tab, t) in &self.file_views.md.tabs {
            let key = ViewKey { source: t.source(), raw: false };
            let drawn = matches!(t, TabMd::Planned { .. } | TabMd::Parsing { .. } | TabMd::Ready { .. });
            let shown = open.iter().find(|(id, _)| id == tab).map(|(_, on)| *on);
            // Planned, its tab no longer on screen: let go (made again
            // when it is), its turn given back.
            let unmade = matches!(t, TabMd::Planned { .. }) && shown != Some(true);
            if shown.is_none() || unmade || !store.contains(key.source) || drawn && views.held_layout(key).is_none() {
                gone.push(*tab);
            } else if matches!(t, TabMd::Ready { .. }) && !views.rendered(key, *tab) {
                short.push((*tab, key.source));
            }
        }
        self.file_views.md.refused.retain(|s, _| store.contains(*s));
        for tab in gone {
            self.md_drop(tab);
        }
        for (tab, source) in short {
            self.md_drop(tab);
            self.file_views.md.tabs.insert(tab, TabMd::NoRoom { source });
        }
        self.md_lost(cx);
    }

    /// A job whose tab no longer waits for it given back: a planned view
    /// not to be made. A plan's or an assessment's landing gives its own
    /// back, a parse let go its own as it lands ([`Draining`]).
    fn md_lost(&mut self, cx: &Context<Self>) {
        let md = &self.file_views.md;
        let lost = |r: &&Running| {
            !matches!(
                (r.phase, md.tabs.get(&r.tab)),
                (Phase::Convert | Phase::Assess | Phase::Plan | Phase::Drain, _)
                    | (Phase::Planned, Some(TabMd::Planned { .. }))
                    | (Phase::Parse, Some(TabMd::Parsing { .. }))
            )
        };
        if let Some(r) = md.running.as_ref().filter(lost) {
            let tab = r.tab;
            self.md_release(tab, cx);
        }
    }

    /// File tab `tab`'s Rendered body (its version's source `key`, `w`
    /// wide): its view, under the refused link's line if any; meanwhile a
    /// line saying it's being rendered (no Source rows: no highlighting
    /// job for a file shown Rendered).
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn md_drawn(
        &mut self,
        tab: u64,
        f: &FileTab,
        key: ViewKey,
        w: f32,
        p: &Palette,
        m: &Metrics,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let look = self.model.open_files.look(tab, f, true);
        let html = filehtml::html(&f.raw);
        let Some(tv) = look.version.as_ref().and_then(|v| self.md_body(tab, v, key, html, window, cx)) else {
            return mono(RENDERING, m.meta, p.dim)
                .px(px(16.))
                .py(px(8.))
                .debug_selector(move || format!("file-md-pending {tab}"))
                .into_any_element();
        };
        let refused = self.render_link_refused(p, m, cx);
        v_flex()
            .flex_1()
            .min_h_0()
            .w(px(w))
            .children(refused)
            .child(div().flex_1().min_h_0().px(px(16.)).py(px(8.)).debug_selector(move || format!("file-md {tab}")).child(tv))
            .into_any_element()
    }

    /// Tests: where file tab `tab`'s rendered view is, and whether its job
    /// is in the phase that state needs.
    #[cfg(test)]
    pub(crate) fn md_state(&self, tab: u64) -> Option<&'static str> {
        let md = &self.file_views.md;
        let phase = md.running.as_ref().filter(|r| r.tab == tab).map(|r| r.phase);
        Some(match (md.tabs.get(&tab)?, phase) {
            (TabMd::Planning { .. }, Some(Phase::Convert)) => "converting",
            (TabMd::Planning { .. }, Some(Phase::Assess | Phase::Plan)) => "planning",
            (TabMd::Planned { .. }, Some(Phase::Planned)) => "planned",
            (TabMd::Parsing { .. }, Some(Phase::Parse)) => "parsing",
            (TabMd::Ready { .. }, None) => "ready",
            (TabMd::NoRoom { .. }, None) => "no room",
            _ => "out of step",
        })
    }

    /// Tests: the phase of file tab `tab`'s job, if one runs for it.
    #[cfg(test)]
    pub(crate) fn md_phase(&self, tab: u64) -> Option<&'static str> {
        let r = self.file_views.md.running.as_ref().filter(|r| r.tab == tab)?;
        Some(match r.phase {
            Phase::Convert => "convert",
            Phase::Assess => "assess",
            Phase::Plan => "plan",
            Phase::Planned => "planned",
            Phase::Parse => "parse",
            Phase::Drain => "drain",
        })
    }

    /// Tests: the view key of file tab `tab`'s rendered view's source.
    #[cfg(test)]
    pub(crate) fn md_key(&self, tab: u64) -> Option<ViewKey> {
        self.file_views.md.tabs.get(&tab).map(|t| ViewKey { source: t.source(), raw: false })
    }

    /// Tests: file tab `tab`'s rendered view, if it has one.
    #[cfg(test)]
    pub(crate) fn md_view(&self, tab: u64) -> Option<Entity<TextViewState>> {
        match self.file_views.md.tabs.get(&tab)? {
            TabMd::Parsing { view, .. } | TabMd::Ready { view, .. } => Some(view.clone()),
            _ => None,
        }
    }
}

#[cfg(test)]
#[path = "filemd_tests.rs"]
pub(crate) mod tests;
