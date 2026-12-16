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
//! - **Its view is the tab's** (its scroll and selection are the view's
//!   own), charged to its version's view state ([`view_bytes`],
//!   [`crate::viewcache::ViewCache::render`]) and let go for room
//!   (Rendered → Source, the tab says so), with its version, or with the
//!   tab.

use std::borrow::Cow;
use std::collections::HashMap;
use std::sync::Arc;

use gpui_kit::base::TextViewState;
use gpui_kit::component::v_flex;
use gpui_kit::*;
use synaps_client::transcript::reads::ReadLines;

use crate::app::{AppView, mono};
use crate::html_prepass;
use crate::md_prepass::{self, RENDER_MAX};
use crate::md_tree;
use crate::render_policy::{self, Why};
use crate::tabs::{FileMode, FileTab};
use crate::theme::{Metrics, Palette};
use crate::viewcache::ViewKey;
use crate::wirefiles::{self, Completeness, Content, SourceId, Version};

/// The extensions of a Markdown file.
pub(crate) const EXTENSIONS: [&str; 6] = ["md", "markdown", "mdown", "mkd", "mkdn", "mdwn"];

/// What a tab chosen Rendered says while its view is made.
pub(crate) const RENDERING: &str = "rendering…";

/// The extensions of an HTML file.
pub(crate) const HTML_EXTENSIONS: [&str; 2] = ["html", "htm"];

/// Whether `path`'s extension is one of `of`.
fn extension(path: &str, of: &[&str]) -> bool {
    let name = path.rsplit(['/', '\\']).next().unwrap_or(path);
    name.rsplit_once('.').is_some_and(|(stem, ext)| !stem.is_empty() && of.iter().any(|m| ext.eq_ignore_ascii_case(m)))
}

/// Whether `path` names a Markdown file (by its extension).
pub(crate) fn markdown(path: &str) -> bool {
    extension(path, &EXTENSIONS)
}

/// Whether `path` names an HTML file (by its extension): rendered by the
/// reader (DESIGN §7.4), its pre-pass [`html_prepass`].
pub(crate) fn html(path: &str) -> bool {
    extension(path, &HTML_EXTENSIONS)
}

/// Whether `path` names a file that may be Rendered: Markdown or HTML.
pub(crate) fn renders(path: &str) -> bool {
    markdown(path) || html(path)
}

/// The mode a file tab of `path` opens in: a Markdown or HTML file's the
/// one last chosen for one of its type (`chosen`), else Rendered; any
/// other's Source.
pub(crate) fn mode_for(path: &str, chosen: Option<FileMode>) -> FileMode {
    if renders(path) { chosen.unwrap_or(FileMode::Rendered) } else { FileMode::Source }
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
    /// No room for its view, or for its job.
    NoRoom,
    /// An HTML file in safe mode (`Policy(Why::Safe)` says Markdown).
    SafeHtml,
}

impl NotRendered {
    /// The line it says.
    pub(crate) fn words(self) -> String {
        match self {
            NotRendered::Partial => "not rendered: only part of the file was read; showing the source".into(),
            NotRendered::Excerpt => "not rendered: an excerpt of the file; showing the source".into(),
            NotRendered::Large => format!("not rendered: over {}; showing the source", wirefiles::size(RENDER_MAX)),
            NotRendered::Policy(why) => why.words().unwrap_or_default().into(),
            NotRendered::NoRoom => "not rendered: no room for it with the other open files; showing the source".into(),
            NotRendered::SafeHtml => "HTML is shown as its source after a renderer crash".into(),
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

/// What an [`Assess`] (or an [`HtmlAssess`]) made.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Assessed {
    /// To plan: its job, and what the parse of the source it is handed
    /// would hold, estimated (`parse`, [`md_tree::scratch`]). The work its
    /// plan reserves is [`Job::scratch`]: that and what it is handed.
    Plan {
        job: Job,
        parse: usize,
    },
    /// HTML, planned by its pre-pass: the source its view is handed, its
    /// tree's nodes (estimated), and what its parse would hold
    /// ([`html_scratch`]).
    Html {
        source: String,
        nodes: usize,
        parse: usize,
    },
    Refused(Why),
}

/// A tab's job for an HTML file: its version's document, and its
/// pre-pass ([`html_prepass::assess`]), which is its plan: the kit's HTML
/// path has nothing to plan further (no rewrite, no streamed parse).
pub(crate) struct HtmlAssess {
    pub(crate) text: Arc<str>,
    pub(crate) lines: Option<ReadLines>,
    /// Safe mode on (after a renderer crash): refused.
    pub(crate) safe: bool,
}

impl HtmlAssess {
    /// The document and its pre-pass (on whatever thread runs it): over a
    /// cap, or over what a parse may hold, refused.
    pub(crate) fn run(self) -> Assessed {
        if self.safe {
            return Assessed::Refused(Why::Safe);
        }
        let mut source = document(&self.text, self.lines.as_ref());
        match html_prepass::assess(&source) {
            Ok(a) => {
                let parse = html_scratch(source.len(), a.nodes);
                if parse > md_tree::PARSE_SCRATCH_MAX {
                    return Assessed::Refused(Why::Complex(md_prepass::Refusal::Scratch(parse)));
                }
                source.shrink_to_fit();
                Assessed::Html { source, nodes: a.nodes, parse }
            }
            Err(r) => Assessed::Refused(Why::Complex(r)),
        }
    }
}

/// What the kit's HTML parse of a `len`-byte source of `nodes` nodes
/// (estimated, [`html_prepass`]) holds at once: its minifier's tree and
/// output, the tree it builds of that, and the blocks it makes. Measured
/// (`html_kit_tests`).
pub(crate) fn html_scratch(len: usize, nodes: usize) -> usize {
    HTML_PER_BYTE * len + HTML_PER_NODE * nodes + HTML_BASE
}

pub(crate) const HTML_PER_BYTE: usize = 24;
pub(crate) const HTML_PER_NODE: usize = 2048;
pub(crate) const HTML_BASE: usize = 64 << 10;

/// The view state a tab's rendered view of a `len`-byte HTML source of
/// `nodes` nodes (estimated) holds at most, as [`view_bytes`] for
/// Markdown: the kit's copies of its text and its tree. Measured
/// (`html_kit_tests`).
pub(crate) fn html_view_bytes(len: usize, nodes: usize) -> usize {
    HTML_VIEW_PER_BYTE * len + HTML_VIEW_PER_NODE * nodes + VIEW_BASE
}

pub(crate) const HTML_VIEW_PER_BYTE: usize = 8;
pub(crate) const HTML_VIEW_PER_NODE: usize = 2048;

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
        html: bool,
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

/// Where a tab's job is: its assessment or its plan off the UI thread (a
/// landing gives its turn back if the tab no longer waits), planned (its
/// view to be made in a frame), its view's parse, or that view let go while
/// the kit may still be parsing it ([`Draining`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Phase {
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

/// A tab's job running, and its scratch.
struct Running {
    tab: u64,
    phase: Phase,
    budget: crate::work::Job,
}

/// The window's Markdown file tabs' state: each tab's rendered view, the
/// versions their plans refused, and the job running.
#[derive(Default)]
pub(crate) struct MdFiles {
    tabs: HashMap<u64, TabMd>,
    /// Versions (by source) a plan refused: why.
    refused: HashMap<SourceId, Why>,
    /// The job running.
    running: Option<Running>,
    /// Its view let go while its parse may run (its phase [`Phase::Drain`]).
    draining: Option<Draining>,
    /// The mode last chosen for a Markdown file (D10).
    pub(crate) chosen: Option<FileMode>,
    /// The mode last chosen for an HTML file (D10).
    pub(crate) chosen_html: Option<FileMode>,
    /// Jobs started (tests).
    pub(crate) started: u64,
}

impl MdFiles {
    /// Whether a tab's job runs (highlighting waits its turn).
    pub(crate) fn busy(&self) -> bool {
        self.running.is_some()
    }

    /// The mode last chosen for a file of `path`'s type (D10).
    pub(crate) fn chosen_for(&self, path: &str) -> Option<FileMode> {
        if html(path) { self.chosen_html } else { self.chosen }
    }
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
        let Some(v) = version.filter(|_| renders(&f.raw)) else { return source(None) };
        let id = match renderable(v) {
            Ok(id) => id,
            Err(why) => return source(why),
        };
        // Safe mode (after a renderer crash) renders neither Markdown nor
        // HTML.
        if render_policy::safe::on() {
            return source(Some(if html(&f.raw) { NotRendered::SafeHtml } else { NotRendered::Policy(Why::Safe) }));
        }
        let md = &self.file_views.md;
        if let Some(why) = md.refused.get(&id) {
            return source(Some(NotRendered::Policy(*why)));
        }
        match md.tabs.get(&tab) {
            Some(TabMd::NoRoom { source: s }) if *s == id => source(Some(NotRendered::NoRoom)),
            _ => Shows { mode: FileMode::Rendered, why: None },
        }
    }

    /// File tab `tab`'s rendered view of `version` (its source `key`), if
    /// made and parsed; else none (meanwhile a line says so), its job
    /// started if it has none and none runs.
    pub(crate) fn md_body(
        &mut self,
        tab: u64,
        version: &Version,
        html: bool,
        key: ViewKey,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let md = &self.file_views.md;
        match md.tabs.get(&tab) {
            Some(TabMd::Ready { source, view, .. }) if *source == key.source => {
                if self.model.open_files.views.rendered(key, tab) {
                    let view = view.clone();
                    let this = cx.entity().downgrade();
                    let tv = render_policy::text_view(&view, false, &self.pictures, move |url, _, cx| {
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
                if let Some(TabMd::Planned { text, pinned, html, .. }) = self.file_views.md.tabs.remove(&tab) {
                    self.md_make(tab, key.source, text, pinned, html, window, cx);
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
        if self.files_busy() {
            return None;
        }
        let of = &mut self.model.open_files;
        let Some(budget) = of.wire.work.reserve(assess_scratch(version.len)) else {
            self.file_views.md.tabs.insert(tab, TabMd::NoRoom { source: key.source });
            cx.notify();
            return None;
        };
        let Some(parts) = of.wire.store.borrow(key.source) else {
            of.wire.work.release(budget);
            return None;
        };
        let md = &mut self.file_views.md;
        md.started += 1;
        md.tabs.insert(tab, TabMd::Planning { source: key.source });
        md.running = Some(Running { tab, phase: Phase::Assess, budget });
        let (text, lines) = (parts.first().cloned().unwrap_or_default(), version.lines.clone());
        #[cfg(test)]
        crate::wakes::note(|| format!("markdown file plan {tab} off the frame, {} bytes", text.len()));
        let assessed = if html {
            let job = HtmlAssess { text, lines, safe: render_policy::safe::on() };
            cx.background_spawn(async move {
                let at = std::time::Instant::now();
                (job.run(), at.elapsed())
            })
        } else {
            let job = Assess { text, lines, safe: render_policy::safe::on() };
            cx.background_spawn(async move {
                let at = std::time::Instant::now();
                (job.run(), at.elapsed())
            })
        };
        cx.spawn(async move |this, cx| {
            let (assessed, spent) = assessed.await;
            let _ = this.update(cx, |v, cx| v.md_assessed(tab, key, assessed, spent, cx));
        })
        .detach();
        None
    }

    /// Whether tab `tab` still waits for its job of `key`'s.
    fn md_waits(&self, tab: u64, key: ViewKey) -> bool {
        matches!(self.file_views.md.tabs.get(&tab), Some(TabMd::Planning { source }) if *source == key.source)
    }

    /// Tab `tab`'s assessment (of `key`) landed: its plan's
    /// scratch reserved from its estimate, its plan off the UI thread; or
    /// the version refused; or no room. Dropped if the tab no longer waits
    /// for it.
    fn md_assessed(&mut self, tab: u64, key: ViewKey, assessed: Assessed, spent: std::time::Duration, cx: &mut Context<Self>) {
        self.model.open_files.wire.store.give_back(key.source);
        let (job, parse) = match assessed {
            _ if !self.md_waits(tab, key) => {
                self.md_release(tab, cx);
                cx.notify();
                return;
            }
            Assessed::Refused(why) => {
                self.file_views.md.refused.insert(key.source, why);
                self.file_views.md.tabs.remove(&tab);
                self.md_release(tab, cx);
                cx.notify();
                return;
            }
            Assessed::Plan { job, parse } => (job, parse),
            Assessed::Html { source, nodes, parse } => return self.html_assessed(tab, key, source, nodes, parse, cx),
        };
        // A view the window's view state could never hold (its text alone
        // over it): no plan for it.
        if view_bytes(job.source.len(), 0) > self.model.open_files.views.cap() {
            self.file_views.md.tabs.insert(tab, TabMd::NoRoom { source: key.source });
            self.md_release(tab, cx);
            cx.notify();
            return;
        }
        // Its turn kept: the assessment's scratch for the plan's.
        let Some(r) = self.file_views.md.running.take_if(|r| r.tab == tab) else { return };
        let work = &mut self.model.open_files.wire.work;
        work.release(r.budget);
        let scratch = job.scratch(parse);
        #[cfg(test)]
        crate::wakes::note(|| format!("markdown file plan {tab} reserved {scratch} B: its parse {parse} B, handed {} B", job.held()));
        let Some(budget) = work.reserve(scratch) else {
            self.file_views.md.tabs.insert(tab, TabMd::NoRoom { source: key.source });
            self.file_pump(cx);
            cx.notify();
            return;
        };
        self.file_views.md.running = Some(Running { tab, phase: Phase::Plan, budget });
        let made = cx.background_spawn(async move {
            let at = std::time::Instant::now();
            (job.run(), at.elapsed())
        });
        cx.spawn(async move |this, cx| {
            let (made, planned) = made.await;
            let _ = this.update(cx, |v, cx| {
                #[cfg(test)]
                crate::wakes::note(|| format!("markdown file plan {tab} made in {:.1} ms", (spent + planned).as_secs_f64() * 1e3));
                #[cfg(not(test))]
                let _ = (spent, planned);
                v.md_landed(tab, key, made, false, cx)
            });
        })
        .detach();
    }

    /// Tab `tab`'s HTML pre-pass (of `key`) landed, which is its plan: the
    /// assessment's scratch given back for what its parse would hold and
    /// the source it holds, then landed as a plan lands
    /// ([`AppView::md_landed`]). A view the window's view state could
    /// never hold, or no room for its scratch: Source, saying so.
    fn html_assessed(&mut self, tab: u64, key: ViewKey, source: String, nodes: usize, parse: usize, cx: &mut Context<Self>) {
        if html_view_bytes(source.len(), nodes) > self.model.open_files.views.cap() {
            self.file_views.md.tabs.insert(tab, TabMd::NoRoom { source: key.source });
            self.md_release(tab, cx);
            cx.notify();
            return;
        }
        let Some(r) = self.file_views.md.running.take_if(|r| r.tab == tab) else { return };
        let work = &mut self.model.open_files.wire.work;
        work.release(r.budget);
        let held = source.capacity();
        let Some(budget) = work.reserve(parse + held) else {
            self.file_views.md.tabs.insert(tab, TabMd::NoRoom { source: key.source });
            self.file_pump(cx);
            cx.notify();
            return;
        };
        #[cfg(test)]
        crate::wakes::note(|| format!("html file plan {tab} reserved {} B: its parse {parse} B, handed {held} B", budget.bytes()));
        self.file_views.md.running = Some(Running { tab, phase: Phase::Plan, budget });
        self.md_landed(tab, key, Made::Render { source, nodes }, true, cx);
    }

    /// Tab `tab`'s plan (of `key`) landed: its view's state
    /// reserved, its source kept for the frame that makes it; or the
    /// version refused; or no room. Dropped if the tab no longer waits for
    /// it.
    fn md_landed(&mut self, tab: u64, key: ViewKey, made: Made, html: bool, cx: &mut Context<Self>) {
        if !self.md_waits(tab, key) {
            self.md_release(tab, cx);
            cx.notify();
            return;
        }
        match made {
            Made::Refused(why) => {
                self.file_views.md.refused.insert(key.source, why);
                self.file_views.md.tabs.remove(&tab);
                self.md_release(tab, cx);
            }
            Made::Render { source, nodes } => {
                let views = &mut self.model.open_files.views;
                let bytes = if html { html_view_bytes(source.len(), nodes) } else { view_bytes(source.len(), nodes) };
                if views.render(key, tab, bytes) {
                    let pinned = views.pin(key, tab);
                    let md = &mut self.file_views.md;
                    md.tabs.insert(tab, TabMd::Planned { source: key.source, text: source, pinned, html });
                    if let Some(r) = md.running.as_mut().filter(|r| r.tab == tab) {
                        r.phase = Phase::Planned;
                    }
                } else {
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
    #[allow(clippy::too_many_arguments)]
    fn md_make(
        &mut self,
        tab: u64,
        source: SourceId,
        text: String,
        pinned: usize,
        html: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        #[cfg(test)]
        let at = std::time::Instant::now();
        let view = cx.new(|cx| if html { TextViewState::html("", cx) } else { TextViewState::markdown("", cx) });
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
            self.md_release(d.tab, cx);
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

    /// Tab `tab`'s job, if it runs, ended: its scratch given back, the next
    /// job (highlighting's too) may start.
    fn md_release(&mut self, tab: u64, cx: &Context<Self>) {
        let md = &mut self.file_views.md;
        if md.running.as_ref().is_some_and(|r| r.tab == tab) {
            let r = md.running.take().expect("running");
            self.model.open_files.wire.work.release(r.budget);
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

    /// File tab `tab` shows `mode`: leaving Rendered lets its view go; a
    /// Markdown file's Rendered or Source is the next one's (D10).
    pub(crate) fn md_mode(&mut self, tab: u64, f: &FileTab, mode: FileMode) {
        if mode != FileMode::Rendered {
            self.md_drop(tab);
        }
        // Rendered or Source only: never Raw, nor Changes (a path's calls,
        // not how its file reads).
        if renders(&f.raw) && matches!(mode, FileMode::Rendered | FileMode::Source) {
            let md = &mut self.file_views.md;
            *(if html(&f.raw) { &mut md.chosen_html } else { &mut md.chosen }) = Some(mode);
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
                (Phase::Assess | Phase::Plan | Phase::Drain, _)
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
        let html = html(&f.raw);
        let Some(tv) = look.version.as_ref().and_then(|v| self.md_body(tab, v, html, key, window, cx)) else {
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
            (TabMd::Planning { .. }, Some(Phase::Assess | Phase::Plan)) => "planning",
            (TabMd::Planned { .. }, Some(Phase::Planned)) => "planned",
            (TabMd::Parsing { .. }, Some(Phase::Parse)) => "parsing",
            (TabMd::Ready { .. }, None) => "ready",
            (TabMd::NoRoom { .. }, None) => "no room",
            _ => "out of step",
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

#[cfg(test)]
#[path = "html_kit_tests.rs"]
mod html_kit_tests;
