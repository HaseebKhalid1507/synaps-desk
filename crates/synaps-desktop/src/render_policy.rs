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
//!   Markdown view.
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
//!   any other scheme is not opened: a line says so, with Copy link (D12).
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
    // Not yet (red).
    let _ = source;
    false
}

pub(crate) fn extensions() -> MarkdownExtensions {
    // Not yet (red): the kit's defaults, raw HTML on.
    MarkdownExtensions::default()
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
}

impl Why {
    /// The line over the text.
    pub(crate) fn words(self) -> &'static str {
        match self {
            Why::Complex(_) => "too complex to render safely; showing the source",
            Why::Safe => "Markdown is shown as text after a renderer crash",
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

/// How `text` is drawn: the allowlist applied, then the pre-pass on what
/// the parser would be handed.
pub(crate) fn plan(text: &str, safe: bool) -> Plan {
    // Not yet planned (red).
    let _ = (text, safe);
    Plan::Render(None)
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

/// `synaps-desktop --md-survival [--state DIR] [--stack KIB] [--raw] FILE`:
/// the desk's Markdown entry on `FILE`, on a thread of `KIB` (else
/// [`SMALLEST_STACK_KIB`]), the release build's panic hook installed
/// ([`safe`], its marker in `DIR`, else the desk's own). `--raw`: the
/// parse and tree with no pre-pass (what the caps rest on). Prints
/// `tree N` or `text WHY` and exits 0; an error is 2; a crash is the
/// process's.
pub(crate) fn survival_main(args: impl Iterator<Item = String>) -> i32 {
    const USAGE: &str = "usage: synaps-desktop --md-survival [--state DIR] [--stack KIB] [--raw] FILE";
    let (mut state, mut stack, mut raw, mut file) = (None, SMALLEST_STACK_KIB, false, None);
    let mut args = args.peekable();
    while let Some(a) = args.next() {
        match a.as_str() {
            "--raw" => raw = true,
            "--state" | "--stack" => {
                let Some(v) = args.next() else {
                    eprintln!("{USAGE}");
                    return 2;
                };
                match (a.as_str(), v.parse::<usize>()) {
                    ("--state", _) => state = Some(PathBuf::from(v)),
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
    let parse = move || if raw { parse_raw(&text).map(Survived::Tree) } else { survive(&text, safe::on()) };
    let run = std::thread::Builder::new().name("md-survival".into()).stack_size(stack << 10).spawn(parse);
    match run.map(|t| t.join()) {
        Ok(Ok(Ok(Survived::Tree(n)))) => println!("tree {n}"),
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
        // Not yet (red): no marker read, no hook.
        let _ = DIR.get_or_init(|| dir);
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

    /// The marker written in `dir`: one line, where the panic was.
    pub(crate) fn mark(dir: &Path, at: &str) -> std::io::Result<()> {
        // Not yet (red).
        let _ = (dir, at);
        Ok(())
    }

    /// A panic's file is the Markdown parser's (vendored or not) or the
    /// kit's Markdown code.
    pub(crate) fn is_markdown(file: &str) -> bool {
        // Not yet (red).
        let _ = file;
        false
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
    // Not yet classified (red).
    Picture::Data(uri.into())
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
        // Not yet (red): the URI, as the kit has it.
        ImageSource::from(uri.clone())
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
        // Not yet (red).
        let _ = cx;
    }

    /// Markdown image `hash` decoded off the frame ([`images::decode`]
    /// under its caps), then every Markdown view laid out again (its size
    /// is the placeholder's until then).
    fn decode_picture(&self, data: Arc<str>, hash: u64, cx: &Context<Self>) {
        let _ = (data, hash, cx);
    }

    /// The dock's line for a link not opened ([`Link::Refused`]): what it
    /// was, Copy link, Dismiss.
    pub(crate) fn render_link_refused(&self, p: &Palette, m: &Metrics, cx: &mut Context<Self>) -> Option<AnyElement> {
        // Not yet (red).
        let _ = (p, m, cx);
        None
    }
}

// ── links ─────────────────────────────────────────────────────────────

/// What a click on a link does.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Link {
    /// `http(s)`: the system browser, with this URL.
    Open(String),
    /// A `#fragment`: nothing (the transcript has no anchors).
    Nothing,
    /// Anything else: not opened; a line says so, with Copy link.
    Refused(String),
}

impl Link {
    /// What a click on `url` does. A relative link or a path opens a file
    /// tab from P1; here, as any scheme but `http(s)`, it is not opened.
    pub(crate) fn of(url: &str) -> Link {
        // Not yet (red): every link opens.
        Link::Open(url.to_string())
    }

    /// A link's tooltip: the URL, its host in ASCII (punycode), so a
    /// look-alike host shows as what it is. Not a URL: as written.
    pub(crate) fn tooltip(url: &str) -> String {
        url.to_string()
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

/// A Markdown view as the desk draws it: [`extensions`], the image
/// resolver, the link handler (a refused link handed to `refused`), the
/// links' tooltip.
pub(crate) fn text_view(
    view: &Entity<TextViewState>,
    tagless: bool,
    pictures: &Arc<Pictures>,
    refused: impl Fn(String, &mut Window, &mut App) + Send + Sync + 'static,
) -> TextView {
    // Not yet (red): the kit's view, no handler.
    let _ = (tagless, pictures, refused);
    TextView::new(view)
}

#[cfg(test)]
#[path = "render_policy_tests.rs"]
mod tests;
