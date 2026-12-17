//! The render safety policy (file-viewer DESIGN §7.2), on every Markdown
//! view the desk builds (the transcript's in P0; files' from P1d):
//!
//! - **Its parser** ([`extensions`]): raw HTML in Markdown off (D13), so
//!   nothing from Markdown reaches an HTML parser, and the patched parser
//!   (`vendor/markdown/PATCHES.md`, D14). The kit sets a view's extensions
//!   only at its first layout and parses its text when it is made, so a view
//!   is made empty and given its text after that layout (`turns.rs`).
//! - **Before it** ([`plan`]): the allowlist and the complexity pre-pass
//!   ([`crate::md_prepass`]). Over a cap, or in [`safe`] mode, a source is
//!   drawn as plain text with a line saying why: never handed to another
//!   Markdown view. A text over [`PLAN_SYNC_MAX`] is planned off the UI
//!   thread, on the kit's executor ([`Job`]); the row draws its view as
//!   it was meanwhile, or its source ([`Why::Pending`]), and the plan
//!   lands only on the text it was made for (`turns::Views::landed`).
//! - **Images** ([`Pictures`]): the view's `image_source`, authoritative for
//!   drawing and for size, never falls back to the URI. A `data:` PNG, JPEG,
//!   GIF or WebP up to [`DATA_URL_MAX`] is decoded by [`images::decode`]
//!   under its caps and kept in the window's [`images::Store`] under
//!   [`images::THUMB_BYTES`]; everything else, and an image pending or
//!   failed, is a fixed-size inert placeholder. SVG is refused (its bytes
//!   are no raster: [`images::Format::sniff`]).
//! - **Links** ([`Link::of`]): a handler always, so the kit never opens a
//!   link itself (`App::open_url` takes any scheme). A primary click on
//!   `http(s)` opens the browser (its tooltip the URL, its host in ASCII);
//!   a path (a relative link, or the desk's own [`crate::filelinks`] link)
//!   opens its file tab if it is a key of the session's index (a middle
//!   or Ctrl/Cmd click, a tab of its own); anything else is not opened: a
//!   line says so, with Copy link (D12).
//! - **Survival** ([`survive`]): the desk's own Markdown entry, headless,
//!   for the release-profile corpus run (`--md-survival`,
//!   `scripts/md-survival.py`).

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, LazyLock, Mutex, OnceLock};

use gpui_kit::base::TextViewState;
use gpui_kit::base::text::{MarkdownExtensions, TextView, editor_host};
use gpui_kit::component::h_flex;
use gpui_kit::*;

use crate::app::AppView;
use crate::images;
use crate::md_prepass::{self, Refusal, Rewritten};
use crate::md_tree;
use crate::theme::{Metrics, Palette};

/// A `data:` image's URI, at most, before anything of it is decoded.
pub(crate) const DATA_URL_MAX: usize = 2 << 20;
/// What a Markdown image is decoded to fit, at most (px): it is drawn at
/// that size, or the column's width if less.
pub(crate) const PICTURE_BOX: (u32, u32) = (1024, 768);
/// The placeholder's size (px): a pending, failed or refused image.
pub(crate) const PLACEHOLDER: (u32, u32) = (24, 24);

// ── the parser ────────────────────────────────────────────────────────

/// The desk's Markdown extensions: raw HTML off. One value, cloned (its
/// revision with it), so a view handed it every frame never parses again.
/// Whether a source can hold raw HTML: every raw HTML construct (a tag, a
/// comment, a declaration, CDATA) and every autolink starts with `<`. One
/// with none parses to the same tree whatever the raw-HTML switch, so its
/// view can be made with its text and the kit's defaults, as it was before
/// the policy (no extensions to install, no parse again, no frame more).
pub(crate) fn tagless(source: &str) -> bool {
    !source.as_bytes().contains(&b'<')
}

pub(crate) fn extensions() -> MarkdownExtensions {
    static EXT: LazyLock<MarkdownExtensions> = LazyLock::new(|| MarkdownExtensions::default().raw_html(false));
    EXT.clone()
}

/// What a Markdown source is drawn as.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Plan {
    /// Parsed: the source, or (`Some`) its rewrite.
    Render(Option<Arc<Rewritten>>),
    /// Plain text, and why.
    Text(Why),
}

/// Why a Markdown source is drawn as plain text.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Why {
    /// Over a cap of the pre-pass.
    Complex(Refusal),
    /// [`safe`] mode: the parser crashed the desk.
    Safe,
    /// Its plan is being made off the UI thread ([`Job`]), and it has no
    /// view yet: its source, no line over it.
    Pending,
}

impl Why {
    /// The line over the text (none while pending).
    pub(crate) fn words(self) -> Option<&'static str> {
        match self {
            Why::Complex(Refusal::Scratch(_)) => Some("too large to render here; showing the source"),
            Why::Complex(_) => Some("too complex to render safely; showing the source"),
            Why::Safe => Some("Markdown is shown as text after a renderer crash"),
            Why::Pending => None,
        }
    }
}

impl Plan {
    /// The text the parser is handed.
    pub(crate) fn source<'a>(&'a self, text: &'a str) -> &'a str {
        match self {
            Plan::Render(Some(r)) => &r.text,
            _ => text,
        }
    }

    /// `r`, a range of the source text, in what the parser was handed.
    pub(crate) fn map(&self, r: std::ops::Range<usize>) -> std::ops::Range<usize> {
        match self {
            Plan::Render(Some(w)) => w.map(r),
            _ => r,
        }
    }
}

/// How `text` is drawn: its lone CRs made line endings and the allowlist
/// applied ([`md_tree::normalize`], [`md_prepass::rewrite`]), then the
/// bound on what the parser would be handed ([`md_tree::check`]: the
/// pre-pass as an early-out, then its tree measured). The kit is handed
/// the text or its rewrite: it parses a lone CR as the line ending it
/// is, so the tree is the one measured.
pub(crate) fn plan(text: &str, safe: bool) -> Plan {
    plan_stream(text, safe, None).0
}

/// A view of the kit's that a row's Markdown was handed: its source, what
/// it made of it ([`md_tree::Stream`]), and whether it was made tagless.
pub(crate) struct Fed<'a> {
    pub(crate) source: &'a str,
    pub(crate) stream: &'a md_tree::Stream,
    pub(crate) tagless: bool,
}

/// [`plan`], for a view that was handed a source (`fed`): if the new one
/// extends it, the view appends it, and what is measured is each parse the
/// kit makes of the append ([`md_tree::Stream::append`]). Otherwise it is
/// planned whole. With what the view makes of the source when it is
/// rendered.
pub(crate) fn plan_stream(text: &str, safe: bool, fed: Option<Fed<'_>>) -> (Plan, Option<md_tree::Stream>) {
    if safe {
        return (Plan::Text(Why::Safe), None);
    }
    let normal = md_tree::normalize(text);
    let rw = md_prepass::rewrite(&normal);
    let measured = rw.as_ref().map_or(&*normal, |r| r.text.as_str());
    // What the view is handed ([`Plan::source`]): the text as written, or
    // its rewrite.
    let source = rw.as_ref().map_or(text, |r| r.text.as_str());
    // A tagless view handed a `<` is made again: handed it whole.
    let fed = fed.filter(|f| !f.tagless || tagless(source)).map(|f| (f.source, f.stream));
    match md_tree::Stream::hand(fed, source, measured) {
        Ok(s) => (Plan::Render(rw.map(Arc::new)), Some(s)),
        Err(e) => (Plan::Text(Why::Complex(e)), None),
    }
}

/// A text longer than this (bytes) is planned off the UI thread ([`Job`]):
/// the allowlist, the pre-pass and the parse it measures are linear in it
/// at best (a 256 KiB reply's whole plan is ~92 ms on Linux, ~160 ms on
/// Windows). The kit's own bound on a parse in the frame (gpui-base 0.12.0
/// `MAX_SYNC_FULL_REPLACE_BYTES`): under it the plan costs about a
/// millisecond at worst, and a view made with it draws in the frame that
/// made it.
pub(crate) const PLAN_SYNC_MAX: usize = 4 * 1024;

/// The long parses a window makes at once (Shady's review of #179, P0's
/// follow-up): a plan off the UI thread ([`Job`]), or a view's parse of a
/// source over [`PLAN_SYNC_MAX`] bytes it was handed. Each holds at most
/// [`md_tree::PARSE_SCRATCH_MAX`]; one in the frame (a text up to
/// [`PLAN_SYNC_MAX`] bytes) at most that text's [`md_tree::scratch`].
pub(crate) const PARSES: usize = 2;

/// A window's turns at a long parse, [`PARSES`] of them: a plan off the UI
/// thread holds one until it lands; a view handed a long source, until its
/// parse lands (kept until then, if its row lets it go).
#[derive(Clone, Debug)]
pub(crate) struct Turns(std::rc::Rc<TurnsIn>);

#[derive(Debug)]
struct TurnsIn {
    cap: usize,
    free: std::cell::Cell<usize>,
    /// One was asked for and none was free: whoever gives one back asks
    /// for a frame.
    wanted: std::cell::Cell<bool>,
    /// The most taken at once (tests).
    peak: std::cell::Cell<usize>,
}

impl Default for Turns {
    fn default() -> Self {
        Turns::with(PARSES)
    }
}

impl Turns {
    pub(crate) fn with(cap: usize) -> Self {
        Turns(std::rc::Rc::new(TurnsIn { cap, free: cap.into(), wanted: false.into(), peak: 0.into() }))
    }

    /// A turn, if one is free; else none, and one is wanted.
    pub(crate) fn take(&self) -> Option<Turn> {
        let t = &self.0;
        if t.free.get() == 0 {
            t.wanted.set(true);
            return None;
        }
        t.free.set(t.free.get() - 1);
        t.peak.set(t.peak.get().max(t.cap - t.free.get()));
        Some(Turn(self.clone()))
    }

    /// A turn, if another is still free after it: what a row's links take
    /// ([`crate::filelinks`]), never the last, so they never hold up a plan
    /// or a view's parse. None: none, and one is wanted.
    pub(crate) fn spare(&self) -> Option<Turn> {
        if self.0.free.get() < 2 {
            self.0.wanted.set(true);
            return None;
        }
        self.take()
    }

    /// Whether a turn was wanted when none was free (asked once: a frame
    /// to take it in).
    pub(crate) fn wanted(&self) -> bool {
        self.0.wanted.take()
    }

    /// Whether these are `other` (the same window's).
    pub(crate) fn same(&self, other: &Turns) -> bool {
        std::rc::Rc::ptr_eq(&self.0, &other.0)
    }

    /// Turns taken now.
    #[cfg(test)]
    pub(crate) fn taken(&self) -> usize {
        self.0.cap - self.0.free.get()
    }

    /// The most taken at once.
    #[cfg(test)]
    pub(crate) fn peak(&self) -> usize {
        self.0.peak.get()
    }
}

/// A turn at a long parse ([`Turns`]), given back as it drops.
#[derive(Debug)]
pub(crate) struct Turn(Turns);

impl Drop for Turn {
    fn drop(&mut self) {
        let t = &self.0.0;
        t.free.set(t.free.get() + 1);
    }
}

/// A row's plan to make off the UI thread, on the kit's executor:
/// [`plan_stream`] on `text`, for a view handed `fed` (its text and plan,
/// what it made of it, and whether it was made tagless). `seq` tells its
/// result from any other the row's had ([`crate::turns::Views::landed`]).
#[derive(Debug)]
pub(crate) struct Job {
    pub(crate) id: u64,
    pub(crate) seq: u64,
    pub(crate) text: SharedString,
    pub(crate) safe: bool,
    pub(crate) fed: Option<(SharedString, Plan, md_tree::Stream, bool)>,
}

/// What a [`Job`] made: the text it planned, its plan and what its view
/// makes of it, as [`plan_stream`] answers.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Planned {
    pub(crate) text: SharedString,
    pub(crate) plan: Plan,
    pub(crate) stream: Option<md_tree::Stream>,
}

impl Job {
    /// The plan, made (on whatever thread runs it).
    pub(crate) fn run(self) -> Planned {
        let fed = self.fed.as_ref().map(|(text, plan, stream, tagless)| Fed { source: plan.source(text), stream, tagless: *tagless });
        let (plan, stream) = plan_stream(&self.text, self.safe, fed);
        Planned { text: self.text, plan, stream }
    }
}

/// What the desk's Markdown entry made of a source ([`survive`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Survived {
    /// Parsed: the tree's top-level blocks.
    Tree(usize),
    /// Plain text, and why.
    Text(Why),
}

/// The desk's Markdown entry, headless: [`plan`], then the parse the
/// transcript's views do (the kit's parser and tree, with [`extensions`]).
pub(crate) fn survive(text: &str, safe: bool) -> Result<Survived, String> {
    let plan = plan(text, safe);
    match &plan {
        Plan::Text(why) => Ok(Survived::Text(*why)),
        Plan::Render(_) => editor_host::parse_markdown(plan.source(text), Arc::new(extensions()))
            .map(|blocks| Survived::Tree(blocks.len()))
            .map_err(|e| e.to_string()),
    }
}

/// The kit's parse and tree of `text` with no pre-pass: its top-level
/// blocks.
pub(crate) fn parse_raw(text: &str) -> Result<usize, String> {
    editor_host::parse_markdown(text, Arc::new(extensions())).map(|b| b.len()).map_err(|e| e.to_string())
}

/// The smallest stack a parse may run on (KiB): an executor thread of
/// GCD's (macOS); Linux's are 2 MiB, Windows' and every UI thread 8 MB.
pub(crate) const SMALLEST_STACK_KIB: usize = 512;

/// `FILE` streamed: handed to a row `piece` bytes at a time, a frame a
/// piece, as the transcript hands a streamed reply: its rows' own plan
/// ([`crate::turns::Views::plan`]), each plan it sends off the UI thread
/// ([`Job`]) made on this thread and landed before the next frame, then
/// frames with the whole text until it settles. For each piece rendered,
/// each parse the kit makes of it (from where [`md_tree::Stream`] has it
/// parse) through the kit. Its pieces, how many rendered, the plans made
/// off the UI thread; the UI thread's time a frame (the row's plan, and a
/// job's landing) and each job's (µs): p50, p99, max.
/// Whether the stream run's row is settled on its whole `text`, `last`
/// its frame with it: kept as it was, nothing to plan, and its view
/// handed what the plan draws (`has`, what it was handed), or text with
/// no view.
fn settled(last: &crate::turns::Drawn, text: &str, has: Option<&str>) -> bool {
    last.keep == crate::turns::Keep::Same
        && last.job.is_none()
        && match &last.plan {
            Plan::Render(_) => has == Some(last.plan.source(text)),
            Plan::Text(why) => *why != Why::Pending && has.is_none(),
        }
}

pub(crate) fn stream_survival(text: &str, piece: usize) -> Result<String, String> {
    use crate::turns::{MdRow, Views};
    let ext = Arc::new(extensions());
    let mut rows = Views::default();
    // What the view has: its source, what it made of it, and whether it
    // was handed whole.
    let mut fed: Option<(String, md_tree::Stream, bool)> = None;
    let (mut ui, mut off, mut rendered): (Vec<u128>, Vec<u128>, usize) = (Vec::new(), Vec::new(), 0);
    let mut cuts: Vec<usize> = (piece..text.len()).step_by(piece.max(1)).filter(|&i| text.is_char_boundary(i)).collect();
    cuts.push(text.len());
    let pieces = cuts.len();
    // Then the whole text, until a frame changes nothing.
    cuts.extend([text.len(); 8]);
    let idle = |_: &MdRow, _: &str| false;
    for &c in &cuts {
        let now = SharedString::from(text[..c].to_string());
        let at = std::time::Instant::now();
        let drawn = rows.plan(1, &now, false, idle);
        if drawn.again {
            let row = MdRow { plan: drawn.plan.clone(), view: None, tagless: false, stream: drawn.stream.clone(), job: None };
            rows.put(1, drawn.text.clone(), row, std::time::Instant::now());
        }
        let mut spent = at.elapsed();
        let still = drawn.job.is_none() && drawn.stream.is_none() && drawn.text.len() == text.len();
        if let Some(job) = drawn.job {
            let (seq, at) = (job.seq, std::time::Instant::now());
            let planned = job.run();
            off.push(at.elapsed().as_micros());
            let at = std::time::Instant::now();
            rows.landed(1, seq, planned);
            spent += at.elapsed();
        }
        ui.push(spent.as_micros());
        // Text: no view.
        if matches!(drawn.plan, Plan::Text(_)) {
            fed = None;
        }
        if still {
            break;
        }
        let (Plan::Render(_), Some(stream)) = (&drawn.plan, drawn.stream) else { continue };
        rendered += 1;
        // What the view is handed: the text as written, or its rewrite.
        let source = drawn.plan.source(&drawn.text).to_string();
        // What the kit parses: from each state's last block, and the whole
        // text with the first append; else the whole text.
        let mut parses: Vec<usize> = Vec::new();
        let whole = match &fed {
            Some((old, _, whole)) if *old == source => *whole,
            Some((old, before, whole)) if md_tree::appends(old, &source) => {
                parses.extend(before.from().into_iter().map(|f| f.unwrap_or(old.len())));
                if *whole {
                    parses.push(0);
                }
                false
            }
            _ => {
                parses.push(0);
                true
            }
        };
        for from in parses {
            editor_host::parse_markdown(&source[from..], ext.clone()).map_err(|e| e.to_string())?;
        }
        fed = Some((source, stream, whole));
    }
    let last = rows.plan(1, &SharedString::from(text.to_string()), false, idle);
    if !settled(&last, text, fed.as_ref().map(|f| f.0.as_str())) {
        return Err(format!("the row never settled on the whole text: {:?}", last.plan));
    }
    let (u, o) = (
        (quantile(&mut ui, 0.5), quantile(&mut ui, 0.99), quantile(&mut ui, 1.)),
        (quantile(&mut off, 0.5), quantile(&mut off, 0.99), quantile(&mut off, 1.)),
    );
    Ok(format!(
        "stream {pieces} pieces {rendered} rendered {} off the frame; ui p50 {}us p99 {}us max {}us; off p50 {}us p99 {}us max {}us",
        off.len(),
        u.0,
        u.1,
        u.2,
        o.0,
        o.1,
        o.2
    ))
}

/// The `q` quantile of `times` (sorted here), the nearest rank; none, 0.
pub(crate) fn quantile(times: &mut [u128], q: f64) -> u128 {
    times.sort_unstable();
    times.get(((times.len() as f64 - 1.) * q).round() as usize).copied().unwrap_or(0)
}

/// `synaps-desktop --md-survival [--state DIR] [--stack KIB] [--raw |
/// --stream N] FILE`: the desk's Markdown entry on `FILE`, on a thread of
/// `KIB` (else [`SMALLEST_STACK_KIB`]), the release build's panic hook
/// installed ([`safe`], its marker in `DIR`, else the desk's own).
/// `--raw`: the parse and tree with no pre-pass and no bound (what the
/// caps rest on). `--stream N`: `FILE` streamed `N` bytes a piece
/// ([`stream_survival`]). Prints `tree N` (`--raw`: `tree N depth D`, the
/// tree's levels), `text WHY` or the stream's line and exits 0; an error
/// is 2; a crash is the process's.
pub(crate) fn survival_main(args: impl Iterator<Item = String>) -> i32 {
    const USAGE: &str = "usage: synaps-desktop --md-survival [--state DIR] [--stack KIB] [--raw | --stream N] FILE";
    let (mut state, mut stack, mut raw, mut file) = (None, SMALLEST_STACK_KIB, false, None);
    let mut streamed = None;
    let mut args = args.peekable();
    while let Some(a) = args.next() {
        match a.as_str() {
            "--raw" => raw = true,
            "--state" | "--stack" | "--stream" => {
                let Some(v) = args.next() else {
                    eprintln!("{USAGE}");
                    return 2;
                };
                match (a.as_str(), v.parse::<usize>()) {
                    ("--state", _) => state = Some(PathBuf::from(v)),
                    ("--stream", Ok(n)) if n > 0 => streamed = Some(n),
                    (_, Ok(k)) if k >= 64 => stack = k,
                    _ => {
                        eprintln!("{USAGE}");
                        return 2;
                    }
                }
            }
            f if !f.starts_with("--") && args.peek().is_none() => file = Some(PathBuf::from(f)),
            _ => {
                eprintln!("{USAGE}");
                return 2;
            }
        }
    }
    let Some(file) = file else {
        eprintln!("{USAGE}");
        return 2;
    };
    safe::init(state.or_else(safe::default_dir));
    let text = match std::fs::read(&file) {
        Ok(b) => String::from_utf8_lossy(&b).into_owned(),
        Err(e) => {
            eprintln!("{}: {e}", file.display());
            return 2;
        }
    };
    // `--raw`: the tree's levels too ([`md_tree::measure`]), what the caps
    // are in.
    let depth = raw.then(|| md_tree::measure(&text).depth);
    if let Some(n) = streamed {
        let run = std::thread::Builder::new().name("md-survival".into()).stack_size(stack << 10).spawn(move || stream_survival(&text, n));
        return match run.map(|t| t.join()) {
            Ok(Ok(Ok(line))) => {
                println!("{line}");
                0
            }
            Ok(Ok(Err(e))) => {
                println!("error {e}");
                2
            }
            _ => 2,
        };
    }
    let parse = move || if raw { parse_raw(&text).map(Survived::Tree) } else { survive(&text, safe::on()) };
    let run = std::thread::Builder::new().name("md-survival".into()).stack_size(stack << 10).spawn(parse);
    match run.map(|t| t.join()) {
        Ok(Ok(Ok(Survived::Tree(n)))) => match depth {
            Some(d) => println!("tree {n} depth {d}"),
            None => println!("tree {n}"),
        },
        Ok(Ok(Ok(Survived::Text(why)))) => println!("text {why:?}"),
        Ok(Ok(Err(e))) => {
            println!("error {e}");
            return 2;
        }
        _ => return 2,
    }
    0
}

// ── safe mode ─────────────────────────────────────────────────────────

/// Markdown safe mode (§7.2's residual risk): nothing proves the parser
/// can't panic, and under `panic = "abort"` a panic ends the desk. The
/// panic hook still runs first: a panic in the Markdown parser or the
/// kit's Markdown code writes a one-line marker to the desk's state
/// directory. At the next launch the marker makes every Markdown view
/// plain text, with a line and Render again (which clears it). A poisoned
/// session costs one crash, not one at every launch.
pub(crate) mod safe {
    use super::*;

    /// The marker's file name, in the state directory.
    pub(crate) const MARKER: &str = "markdown-crash";

    static ON: AtomicBool = AtomicBool::new(false);
    static DIR: OnceLock<Option<PathBuf>> = OnceLock::new();

    /// The desk's state directory: its settings file's.
    pub(crate) fn default_dir() -> Option<PathBuf> {
        crate::theme::settings_path().and_then(|p| p.parent().map(Path::to_path_buf))
    }

    /// At launch: the marker read (safe mode if it is there), and the
    /// panic hook installed, the one there was after it.
    pub(crate) fn init(dir: Option<PathBuf>) {
        let dir = DIR.get_or_init(|| dir).clone();
        ON.store(dir.as_ref().is_some_and(|d| d.join(MARKER).exists()), Ordering::Relaxed);
        let before = std::panic::take_hook();
        std::panic::set_hook(Box::new(move |info| {
            if let (Some(at), Some(dir)) = (info.location(), dir.as_ref())
                && is_markdown(at.file())
            {
                let _ = mark(dir, &format!("{}:{}", at.file(), at.line()));
            }
            before(info);
        }));
    }

    /// Whether Markdown is drawn as text.
    #[cfg(not(test))]
    pub(crate) fn on() -> bool {
        ON.load(Ordering::Relaxed)
    }

    // Tests: the test's own (tests run side by side in one process).
    #[cfg(test)]
    thread_local! {
        static TEST_ON: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    }

    /// Tests: whether Markdown is drawn as text, in this test.
    #[cfg(test)]
    pub(crate) fn on() -> bool {
        TEST_ON.with(std::cell::Cell::get)
    }

    /// Tests: safe mode on or off in this test, no marker.
    #[cfg(test)]
    pub(crate) fn set(on: bool) {
        TEST_ON.with(|c| c.set(on));
    }

    /// Render again: the marker gone, Markdown parsed again.
    pub(crate) fn clear() {
        if let Some(Some(dir)) = DIR.get() {
            let _ = std::fs::remove_file(dir.join(MARKER));
        }
        ON.store(false, Ordering::Relaxed);
        #[cfg(test)]
        set(false);
    }

    /// A launch sentinel's file name's start, in the state directory: one a
    /// running desk, `markdown-launch-PID`, locked while it runs and gone
    /// once it has run clean ([`launch_in`], [`Launch::ran_clean`]).
    pub(crate) const SENTINEL: &str = "markdown-launch";

    /// A launch's sentinel, held: its file, locked. Dropped without
    /// [`Launch::ran_clean`] (as a crash drops it), the lock goes and the
    /// file stays.
    pub(crate) struct Launch {
        path: PathBuf,
        _file: std::fs::File,
    }

    impl Launch {
        /// It ran clean: its sentinel gone.
        pub(crate) fn ran_clean(self) {
            let Launch { path, _file } = self;
            drop(_file);
            let _ = std::fs::remove_file(path);
        }
    }

    /// At a launch, in `dir`: whether a launch died before it ran clean (a
    /// crash no hook sees: a stack overflow), that is, a sentinel there
    /// that no running desk holds (another desk running holds its own). If
    /// so, the marker is written (this launch is safe, until Render again)
    /// and the sentinel goes. Then this launch's (`id`), held.
    pub(crate) fn launch_in(dir: &Path, id: u32) -> (bool, Option<Launch>) {
        let _ = std::fs::create_dir_all(dir);
        let mut died = false;
        for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
            if !e.file_name().to_string_lossy().starts_with(SENTINEL) {
                continue;
            }
            let free = std::fs::File::options().read(true).write(true).open(e.path()).is_ok_and(|f| f.try_lock().is_ok());
            if free {
                died = true;
                let _ = std::fs::remove_file(e.path());
            }
        }
        if died {
            let _ = mark(dir, "a launch that ended before it ran clean (a crash no hook saw)");
        }
        let path = dir.join(format!("{SENTINEL}-{id}"));
        let held = std::fs::File::create(&path).ok().filter(|f| f.try_lock().is_ok()).map(|_file| Launch { path, _file });
        (died, held)
    }

    /// How long a launch runs before it is clean: a session's rows are
    /// drawn (and a source that overflows has ended it) well before.
    pub(crate) const CLEAN_AFTER: std::time::Duration = std::time::Duration::from_secs(10);

    /// This process's launch, held until it runs clean.
    static LAUNCH: std::sync::Mutex<Option<Launch>> = std::sync::Mutex::new(None);

    /// This launch ran clean (after [`CLEAN_AFTER`], or at a quit).
    pub(crate) fn ran_clean() {
        if let Some(l) = LAUNCH.lock().ok().and_then(|mut l| l.take()) {
            l.ran_clean();
        }
    }

    /// The desk's launch ([`launch_in`] in its state directory, after
    /// [`init`]): safe if a launch died before it ran clean.
    pub(crate) fn launch() {
        let Some(Some(dir)) = DIR.get() else { return };
        let (died, held) = launch_in(dir, std::process::id());
        if died {
            ON.store(true, Ordering::Relaxed);
        }
        if let Ok(mut l) = LAUNCH.lock() {
            *l = held;
        }
        let _ = std::thread::Builder::new().name("markdown-launch".into()).spawn(|| {
            std::thread::sleep(CLEAN_AFTER);
            ran_clean();
        });
    }

    /// The marker written in `dir`: one line, where the panic was.
    pub(crate) fn mark(dir: &Path, at: &str) -> std::io::Result<()> {
        std::fs::create_dir_all(dir)?;
        let line: String = at.chars().filter(|c| !c.is_control()).take(512).collect();
        std::fs::write(dir.join(MARKER), format!("markdown renderer panic at {line}\n"))
    }

    /// A panic's file is the Markdown parser's (vendored or not) or the
    /// kit's text code (its parse, tree, layout and document: a panic made
    /// by content there loops as one in the parser does; a false one costs
    /// a Render again).
    pub(crate) fn is_markdown(file: &str) -> bool {
        let f = file.replace('\\', "/");
        f.contains("vendor/markdown/src/")
            || f.contains("/markdown-1.0.0/src/")
            || f.starts_with("markdown-1.0.0/src/")
            || (f.contains("gpui-base-") && f.contains("/src/text/"))
    }
}

// ── images ────────────────────────────────────────────────────────────

/// What a Markdown image's URI is ([`classify`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Picture {
    /// A `data:` raster under [`DATA_URL_MAX`]: its base64.
    Data(Arc<str>),
    /// Anything else: never loaded.
    Refused(Refused),
}

/// Why a Markdown image is not loaded.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Refused {
    /// A `data:` URI over [`DATA_URL_MAX`].
    TooLarge,
    /// A `data:` URI of another type, not base64, or malformed.
    NotRaster,
    /// A path, a relative URL, `file:`, `http(s)`, any other scheme: not on
    /// the wire as an image.
    NotOnTheWire,
}

/// What `uri` is, its length checked first, nothing decoded.
pub(crate) fn classify(uri: &str) -> Picture {
    let Some(rest) = uri.get(..5).filter(|s| s.eq_ignore_ascii_case("data:")).map(|_| &uri[5..]) else {
        return Picture::Refused(Refused::NotOnTheWire);
    };
    if uri.len() > DATA_URL_MAX {
        return Picture::Refused(Refused::TooLarge);
    }
    let Some((head, data)) = rest.split_once(',') else { return Picture::Refused(Refused::NotRaster) };
    let head = head.to_ascii_lowercase();
    let mut parts = head.split(';').map(str::trim);
    let mime = parts.next().unwrap_or_default();
    let base64 = parts.any(|p| p == "base64");
    let raster = matches!(mime, "image/png" | "image/jpeg" | "image/jpg" | "image/gif" | "image/webp");
    if !raster || !base64 || data.is_empty() {
        return Picture::Refused(Refused::NotRaster);
    }
    Picture::Data(data.into())
}

/// The placeholder: a fixed-size, inert square (mid grey, its edge darker),
/// made once.
pub(crate) fn placeholder() -> Arc<RenderImage> {
    static IMG: LazyLock<Arc<RenderImage>> = LazyLock::new(|| {
        let (w, h) = PLACEHOLDER;
        let buf = image::RgbaImage::from_fn(w, h, |x, y| {
            let edge = x == 0 || y == 0 || x + 1 == w || y + 1 == h;
            let v = if edge { 0x60 } else { 0x80 };
            image::Rgba([v, v, v, 0xff])
        });
        Arc::new(RenderImage::new(vec![image::Frame::new(buf)]))
    });
    IMG.clone()
}

/// A window's Markdown images: what its views' resolvers answer from, and
/// what they drew. The resolver runs as a view is laid out and can't reach
/// the window; the window's next frame ([`AppView::pump_pictures`]) asks
/// its [`images::Store`] for each (decoded there under its caps, charged to
/// [`images::THUMB_BYTES`], as the transcript's images are) and keeps the
/// answers. Nothing is held here that the store let go of: what was not
/// drawn in a frame goes from here at the next.
#[derive(Default)]
pub(crate) struct Pictures {
    inner: Mutex<Inner>,
    /// Wakes the window when an image not ready is first drawn.
    wake: OnceLock<async_channel::Sender<()>>,
}

#[derive(Default)]
struct Inner {
    /// Decoded, by the hash of their base64: the store's, as of the last
    /// frame.
    ready: HashMap<u64, Arc<RenderImage>>,
    /// Drawn since the last frame, by hash: their base64.
    drawn: HashMap<u64, Arc<str>>,
    /// Would not decode.
    failed: HashSet<u64>,
    /// Woke the window, not ready yet: no wake again until it lands, fails,
    /// or goes a frame undrawn. Its decode under way draws a frame when it
    /// lands; a wake each frame would draw every frame until then.
    asked: HashSet<u64>,
}

impl Pictures {
    /// The source a view draws for `uri`: never the URI.
    pub(crate) fn resolve(&self, uri: &SharedUri) -> ImageSource {
        let Picture::Data(data) = classify(uri) else { return ImageSource::Render(placeholder()) };
        let hash = synaps_client::transcript::image_hash(&data);
        let Ok(mut s) = self.inner.lock() else { return ImageSource::Render(placeholder()) };
        let ready = s.ready.get(&hash).cloned();
        let failed = s.failed.contains(&hash);
        if s.drawn.insert(hash, data).is_none()
            && ready.is_none()
            && !failed
            && s.asked.insert(hash)
            && let Some(w) = self.wake.get()
        {
            let _ = w.try_send(());
        }
        ImageSource::Render(ready.unwrap_or_else(placeholder))
    }

    /// The window's waker (set once).
    pub(crate) fn waker(&self, tx: async_channel::Sender<()>) {
        let _ = self.wake.set(tx);
    }

    /// At a frame's start: what was drawn since the last (what was not is
    /// asked for again when it is).
    fn take_drawn(&self) -> Vec<(u64, Arc<str>)> {
        let Ok(mut s) = self.inner.lock() else { return Vec::new() };
        let Inner { drawn, asked, .. } = &mut *s;
        asked.retain(|h| drawn.contains_key(h));
        drawn.drain().collect()
    }

    /// The store's answers for what was drawn, and what would not decode.
    fn settle(&self, held: Vec<(u64, Arc<RenderImage>)>, failed: Vec<u64>) {
        if let Ok(mut s) = self.inner.lock() {
            s.ready = held.into_iter().collect();
            s.failed.extend(failed);
            let Inner { ready, failed, asked, .. } = &mut *s;
            asked.retain(|h| !ready.contains_key(h) && !failed.contains(h));
        }
    }

    /// Tests: whether `hash`'s image is ready, and whether it failed.
    #[cfg(test)]
    pub(crate) fn state(&self, hash: u64) -> (bool, bool) {
        self.inner.lock().map(|s| (s.ready.contains_key(&hash), s.failed.contains(&hash))).unwrap_or_default()
    }
}

impl AppView {
    /// The Markdown images (`pictures`) wake the window ([`Pictures::resolve`]).
    pub(crate) fn wake_pictures(&mut self, cx: &mut Context<Self>) {
        let (tx, rx) = async_channel::bounded::<()>(1);
        self.pictures.waker(tx);
        cx.spawn(async move |this, cx| {
            while rx.recv().await.is_ok() {
                if this.update(cx, |_, cx| cx.notify()).is_err() {
                    break;
                }
            }
        })
        .detach();
    }

    /// At a frame's start: the Markdown images the last frame drew, from
    /// the store (marked drawn in this frame, so kept), those not there
    /// decoded at [`PICTURE_BOX`].
    pub(crate) fn pump_pictures(&mut self, cx: &mut Context<Self>) {
        let drawn = self.pictures.take_drawn();
        let (mut held, mut failed) = (Vec::new(), Vec::new());
        {
            let mut store = self.images.borrow_mut();
            for (hash, data) in drawn {
                if store.failed(hash).is_some() {
                    failed.push(hash);
                    continue;
                }
                let (have, want) = store.thumb(hash, PICTURE_BOX);
                if let Some(img) = have {
                    held.push((hash, img));
                }
                if want && store.start(hash, false) {
                    self.decode_picture(data, hash, cx);
                }
            }
        }
        self.pictures.settle(held, failed);
    }

    /// Markdown image `hash` decoded off the frame ([`images::decode`]
    /// under its caps), then every Markdown view laid out again (its size
    /// is the placeholder's until then).
    fn decode_picture(&self, data: Arc<str>, hash: u64, cx: &Context<Self>) {
        cx.spawn(async move |this, cx| {
            let r = cx.background_spawn(async move { images::decode(&data, PICTURE_BOX) }).await;
            let _ = this.update(cx, |v, cx| {
                v.images.borrow_mut().landed(hash, true, r);
                for pane in v.panes.iter() {
                    let views: Vec<_> = pane.texts.borrow().views().map(|(e, _)| e.clone()).collect();
                    for e in views {
                        e.update(cx, |s, cx| s.invalidate_inline_layout(cx));
                    }
                    pane.list.remeasure();
                }
                v.decode_ended(cx);
                v.drop_gone(None, cx);
                cx.notify();
            });
        })
        .detach();
    }

    /// The dock's line for a link not opened ([`Link::Refused`]): what it
    /// was, Copy link, Dismiss.
    pub(crate) fn render_link_refused(&self, p: &Palette, m: &Metrics, cx: &mut Context<Self>) -> Option<AnyElement> {
        let url = self.link_refused.clone()?;
        let shown: String = url.chars().filter(|c| !c.is_control()).take(160).collect();
        let more = if shown.len() < url.len() { "…" } else { "" };
        let copy = url.clone();
        let line = h_flex()
            .gap(px(12.))
            .pt(px(crate::fit::NOTICE_TOP))
            .debug_selector(|| "link-refused".into())
            .child(
                crate::app::mono(format!("not opened (only http and https links open): {shown}{more}"), m.meta, p.dim)
                    .min_w_0()
                    .overflow_hidden()
                    .text_ellipsis(),
            )
            .child(
                div()
                    .id("link-refused-copy")
                    .debug_selector(|| "link-refused-copy".into())
                    .flex_none()
                    .cursor_pointer()
                    .child(crate::app::mono("Copy link", m.meta, p.you))
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        cx.write_to_clipboard(ClipboardItem::new_string(copy.clone()));
                        this.link_refused = None;
                        cx.notify();
                    })),
            )
            .child(
                div()
                    .id("link-refused-dismiss")
                    .debug_selector(|| "link-refused-dismiss".into())
                    .flex_none()
                    .cursor_pointer()
                    .child(crate::app::mono("Dismiss", m.meta, p.dim))
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        this.link_refused = None;
                        cx.notify();
                    })),
            );
        Some(crate::app::column(self.panes.cur.layout, line).into_any_element())
    }
}

// ── links ─────────────────────────────────────────────────────────────

/// What a click on a link does.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Link {
    /// `http(s)`: the system browser, with this URL.
    Open(String),
    /// A path, as spelled (a relative link, an absolute path, the desk's
    /// own link to a code span's): its file tab if it is a key of the
    /// session's index, else not opened (file-viewer DESIGN §5, §7.2).
    File(String),
    /// A `#fragment`: nothing (the transcript has no anchors).
    Nothing,
    /// Anything else: not opened; a line says so, with Copy link.
    Refused(String),
}

impl Link {
    /// What a click on `url` does.
    pub(crate) fn of(url: &str) -> Link {
        let url = url.trim();
        if url.starts_with('#') {
            return Link::Nothing;
        }
        if let Some(rest) = url.strip_prefix(crate::filelinks::SCHEME) {
            return crate::filelinks::decode(rest).filter(|p| !p.is_empty()).map_or_else(|| Link::Refused(url.to_string()), Link::File);
        }
        match url::Url::parse(url) {
            Ok(u) if matches!(u.scheme(), "http" | "https") && u.host_str().is_some_and(|h| !h.is_empty()) => Link::Open(u.to_string()),
            // A drive (`C:\x`, `c:/x`) is a path's, not a scheme.
            Ok(u) if u.scheme().len() == 1 => Link::File(url.to_string()),
            // No scheme: a relative link or a path, its escapes read.
            Err(url::ParseError::RelativeUrlWithoutBase) if !url.is_empty() => {
                Link::File(crate::filelinks::decode(url).unwrap_or_else(|| url.to_string()))
            }
            _ => Link::Refused(url.to_string()),
        }
    }

    /// A link's tooltip: the URL, its host in ASCII (punycode), so a
    /// look-alike host shows as what it is; a file's, its path. Not a URL:
    /// as written.
    pub(crate) fn tooltip(url: &str) -> String {
        if let Link::File(path) = Link::of(url) {
            return crate::fileview::shown(&path);
        }
        match url::Url::parse(url.trim()) {
            Ok(u) => u.to_string(),
            Err(_) => url.to_string(),
        }
    }
}

/// A click opens: a primary one (the left button, a tap, Enter), never a
/// middle or right click.
pub(crate) fn primary(ev: &ClickEvent) -> bool {
    match ev {
        ClickEvent::Mouse(_) => ev.standard_click(),
        ClickEvent::Keyboard(_) => true,
        ClickEvent::Touch(t) => !t.long_press,
    }
}

/// A link click the view's owner acts on.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Clicked {
    /// Not opened: a line says so, with Copy link.
    Refused(String),
    /// A path ([`Link::File`]): its file tab if it is a key, else refused
    /// (`url`, as written). `own`: a middle or Ctrl/Cmd click.
    File { url: String, path: String, own: bool },
}

/// A Markdown view as the desk draws it: [`extensions`], the image
/// resolver, the link handler (what its owner acts on handed to `on`),
/// the links' tooltip.
pub(crate) fn text_view(
    view: &Entity<TextViewState>,
    tagless: bool,
    pictures: &Arc<Pictures>,
    on: impl Fn(Clicked, &mut Window, &mut App) + Send + Sync + 'static,
) -> TextView {
    let pictures = pictures.clone();
    let view = TextView::new(view);
    let view = if tagless { view } else { view.markdown_extensions(extensions()) };
    view.image_source(move |uri| pictures.resolve(uri))
        .on_link_click(move |url, ev, window, cx| {
            let link = Link::of(url);
            if let Link::File(path) = link {
                // A file's: as a tool row's path (§5), the left button in
                // the file tab, the middle one or Ctrl/Cmd in its own.
                let middle = ev.is_middle_click();
                if !middle && !primary(ev) {
                    return;
                }
                let own = middle || crate::tabstrip::click_place(ev, cx) == crate::tabs::Place::New;
                on(Clicked::File { url: url.to_string(), path, own }, window, cx);
                return;
            }
            if !primary(ev) {
                return;
            }
            match link {
                Link::Open(u) => cx.open_url(&u),
                Link::Nothing | Link::File(_) => {}
                Link::Refused(u) => on(Clicked::Refused(u), window, cx),
            }
        })
        .link_tooltip(|url, window, cx| crate::overlay::tip(Link::tooltip(url), window, cx))
}

#[cfg(test)]
#[path = "render_policy_tests.rs"]
mod tests;
