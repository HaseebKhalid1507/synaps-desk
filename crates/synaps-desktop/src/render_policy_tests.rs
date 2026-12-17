//! [`super`]: the render policy (file-viewer DESIGN §7.2, the P0 gates).

// `super`'s glob brings GPUI's `test` attribute: the built-in one here.
use core::prelude::v1::test;

use super::*;

fn b64(bytes: &[u8]) -> String {
    images::b64_encode(bytes)
}

/// A PNG of `w` × `h`, every pixel opaque red.
fn png(w: u32, h: u32) -> Vec<u8> {
    let img = image::RgbaImage::from_pixel(w, h, image::Rgba([255, 0, 0, 255]));
    let mut out = std::io::Cursor::new(Vec::new());
    img.write_to(&mut out, image::ImageFormat::Png).expect("a png");
    out.into_inner()
}

fn uri(s: &str) -> SharedUri {
    SharedUri::from(s.to_string())
}

fn is_placeholder(src: &ImageSource) -> bool {
    matches!(src, ImageSource::Render(img) if Arc::ptr_eq(img, &placeholder()))
}

// ── images ────────────────────────────────────────────────────────────

#[test]
fn a_data_raster_under_the_cap_is_data() {
    let data = b64(&png(4, 4));
    for head in
        ["data:image/png;base64,", "DATA:image/PNG;base64,", "data:image/jpeg;base64,", "data:image/gif;base64,", "data:image/webp;base64,"]
    {
        assert_eq!(classify(&format!("{head}{data}")), Picture::Data(data.clone().into()), "{head}");
    }
}

#[test]
fn a_data_uri_over_the_cap_is_refused_before_it_is_read() {
    let big = format!("data:image/png;base64,{}", "A".repeat(DATA_URL_MAX));
    assert_eq!(classify(&big), Picture::Refused(Refused::TooLarge));
    // The cap is the URI's length, inclusive: at it, read; a byte over, not.
    let head = "data:image/png;base64,";
    let at = format!("{head}{}", "A".repeat(DATA_URL_MAX - head.len()));
    assert_eq!(classify(&at), Picture::Data("A".repeat(DATA_URL_MAX - head.len()).into()));
    assert_eq!(classify(&format!("{at}A")), Picture::Refused(Refused::TooLarge));
    // Its type is not read either: a non-raster over the cap is too large.
    let big = format!("data:image/svg+xml;base64,{}", "A".repeat(DATA_URL_MAX));
    assert_eq!(classify(&big), Picture::Refused(Refused::TooLarge));
}

#[test]
fn svg_and_other_data_types_are_refused() {
    for u in [
        "data:image/svg+xml;base64,PHN2Zz48L3N2Zz4=",
        "data:image/svg+xml,<svg><image href='file:///etc/passwd'/></svg>",
        "data:text/html;base64,PGI+eDwvYj4=",
        "data:image/png,not-base64",
        "data:image/png;base64,",
        "data:,",
        "data:",
    ] {
        assert_eq!(classify(u), Picture::Refused(Refused::NotRaster), "{u}");
    }
}

/// An SVG labelled PNG decodes to nothing: the bytes say what they are.
#[test]
fn svg_bytes_labelled_png_do_not_decode() {
    let svg = b64(b"<svg xmlns='http://www.w3.org/2000/svg'><image href='file:///etc/passwd'/></svg>");
    assert!(matches!(classify(&format!("data:image/png;base64,{svg}")), Picture::Data(_)));
    assert!(images::decode(&svg, PICTURE_BOX).is_err());
}

#[test]
fn paths_files_and_the_network_are_not_on_the_wire() {
    for u in [
        "x.png",
        "./a/b.png",
        "/etc/passwd",
        "file:///etc/passwd",
        "http://example.com/x.png",
        "https://example.com/x.png",
        "ftp://x/y",
        "javascript:alert(1)",
        "",
    ] {
        assert_eq!(classify(u), Picture::Refused(Refused::NotOnTheWire), "{u}");
    }
}

#[test]
fn a_decode_bomb_is_refused_by_the_decoder() {
    // Small encoded, over MAX_PIXELS decoded: a PNG header that says so.
    let mut bomb = png(1, 1);
    // IHDR's width and height (bytes 16..24): 30000 × 30000.
    bomb[16..20].copy_from_slice(&30000u32.to_be_bytes());
    bomb[20..24].copy_from_slice(&30000u32.to_be_bytes());
    let data = b64(&bomb);
    assert!(data.len() < DATA_URL_MAX);
    assert!(images::decode(&data, PICTURE_BOX).is_err());
}

#[test]
fn the_resolver_never_falls_back_to_the_uri() {
    let pics = Pictures::default();
    let data = b64(&png(8, 8));
    for u in [
        format!("data:image/png;base64,{data}"),
        "https://example.com/x.png".into(),
        "file:///etc/passwd".into(),
        "x.png".into(),
        "data:image/svg+xml;base64,PHN2Zz48L3N2Zz4=".into(),
    ] {
        let src = pics.resolve(&uri(&u));
        assert!(is_placeholder(&src), "{u}: pending or refused, the placeholder");
    }
    // Drawn, not ready: pending.
    let hash = synaps_client::transcript::image_hash(&data);
    assert_eq!(pics.state(hash), (false, false));
}

#[test]
fn a_pending_image_wakes_the_window_once() {
    let pics = Pictures::default();
    let (tx, rx) = async_channel::bounded(1);
    pics.waker(tx);
    let data = format!("data:image/png;base64,{}", b64(&png(2, 2)));
    pics.resolve(&uri(&data));
    pics.resolve(&uri(&data));
    assert_eq!(rx.try_recv(), Ok(()));
    assert!(rx.try_recv().is_err(), "asked once a frame");
    // Drawn again, its decode under way: no wake (it lands with one).
    let _ = pics.take_drawn();
    pics.resolve(&uri(&data));
    assert!(rx.try_recv().is_err(), "asked once until it lands");
    // A frame not drawing it, then drawn: asked again.
    let _ = pics.take_drawn();
    let _ = pics.take_drawn();
    pics.resolve(&uri(&data));
    assert_eq!(rx.try_recv(), Ok(()));
    // Failed: asked no more.
    let hash = synaps_client::transcript::image_hash(&data["data:image/png;base64,".len()..]);
    pics.settle(Vec::new(), vec![hash]);
    let _ = pics.take_drawn();
    pics.resolve(&uri(&data));
    assert!(rx.try_recv().is_err(), "failed");
    // A refused one wakes nothing.
    pics.resolve(&uri("https://example.com/x.png"));
    assert!(rx.try_recv().is_err());
}

/// An image the store let go of (ready, then not held) wakes the window
/// again when it is drawn: its landing ended its ask.
#[test]
fn an_image_let_go_wakes_the_window_when_drawn_again() {
    let pics = Pictures::default();
    let (tx, rx) = async_channel::bounded(1);
    pics.waker(tx);
    let data = format!("data:image/png;base64,{}", b64(&png(2, 2)));
    let hash = synaps_client::transcript::image_hash(&data["data:image/png;base64,".len()..]);
    pics.resolve(&uri(&data));
    assert_eq!(rx.try_recv(), Ok(()));
    // It lands: drawn, no wake.
    let _ = pics.take_drawn();
    let img = Arc::new(RenderImage::new(vec![image::Frame::new(image::RgbaImage::new(2, 2))]));
    pics.settle(vec![(hash, img.clone())], Vec::new());
    assert!(matches!(pics.resolve(&uri(&data)), ImageSource::Render(i) if Arc::ptr_eq(&i, &img)));
    assert!(rx.try_recv().is_err(), "ready: no wake");
    // The store let it go: the placeholder, and a wake to ask again.
    let _ = pics.take_drawn();
    pics.settle(Vec::new(), Vec::new());
    assert!(is_placeholder(&pics.resolve(&uri(&data))));
    assert_eq!(rx.try_recv(), Ok(()), "asked again");
    // Failed after its ask: asked no more, even drawn again after a frame
    // not drawing it.
    let _ = pics.take_drawn();
    pics.settle(Vec::new(), vec![hash]);
    pics.resolve(&uri(&data));
    assert!(rx.try_recv().is_err(), "failed");
    assert_eq!(pics.state(hash), (false, true));
}

// ── links ─────────────────────────────────────────────────────────────

/// Only a primary click opens: the left button, Enter, a tap; never a
/// middle or right click, or a long press.
#[test]
fn only_a_primary_click_opens() {
    use gpui_kit::{KeyboardClickEvent, MouseButton, MouseClickEvent, MouseDownEvent, MouseUpEvent, TouchClickEvent};
    let mouse = |button| {
        ClickEvent::Mouse(MouseClickEvent {
            down: MouseDownEvent { button, ..Default::default() },
            up: MouseUpEvent { button, ..Default::default() },
        })
    };
    assert!(primary(&mouse(MouseButton::Left)));
    assert!(!primary(&mouse(MouseButton::Right)));
    assert!(!primary(&mouse(MouseButton::Middle)));
    assert!(primary(&ClickEvent::Keyboard(KeyboardClickEvent::default())));
    assert!(primary(&ClickEvent::Touch(TouchClickEvent { long_press: false, ..Default::default() })));
    assert!(!primary(&ClickEvent::Touch(TouchClickEvent { long_press: true, ..Default::default() })));
}

#[test]
fn the_placeholder_is_fixed_and_inert() {
    let a = placeholder();
    assert!(Arc::ptr_eq(&a, &placeholder()), "made once");
    let size = a.size(0);
    assert_eq!((size.width.0 as u32, size.height.0 as u32), PLACEHOLDER);
    // Mid grey, its one-pixel edge darker, opaque.
    let (w, h) = (PLACEHOLDER.0 as usize, PLACEHOLDER.1 as usize);
    let px = a.as_bytes(0).expect("its pixels");
    assert_eq!(px.len(), w * h * 4);
    for y in 0..h {
        for x in 0..w {
            let edge = x == 0 || y == 0 || x == w - 1 || y == h - 1;
            let v = if edge { 0x60 } else { 0x80 };
            assert_eq!(&px[(y * w + x) * 4..][..4], &[v, v, v, 0xff], "({x}, {y})");
        }
    }
}

// ── links ─────────────────────────────────────────────────────────────

#[test]
fn only_http_and_https_open() {
    assert_eq!(Link::of("https://example.com/a?b#c"), Link::Open("https://example.com/a?b#c".into()));
    assert_eq!(Link::of("http://example.com"), Link::Open("http://example.com/".into()));
    assert_eq!(Link::of("  HTTPS://Example.COM/x "), Link::Open("https://example.com/x".into()));
    // WHATWG's reading (a special scheme needs no slashes): https, and the
    // tooltip shows it as it opens.
    assert_eq!(Link::of("https:example.com"), Link::Open("https://example.com/".into()));
    for u in [
        "file:///etc/passwd",
        "javascript:alert(1)",
        "JavaScript:alert(1)",
        "ms-msdt:/id PCWDiagnostic",
        "vscode://file/etc/passwd",
        "mailto:a@b.c",
        "data:text/html,<b>x</b>",
        "x-custom:thing",
        "synaps-file:%zz",
        "synaps-file:",
        "http://",
        "",
    ] {
        assert!(matches!(Link::of(u), Link::Refused(_)), "{u}: {:?}", Link::of(u));
    }
    assert_eq!(Link::of("#section"), Link::Nothing);
}

/// A path (a relative link, an absolute path, a drive's, the desk's own
/// link to a code span) is a file's: opened only if it is a key of the
/// session's index, which the click asks (file-viewer DESIGN §5, §7.2).
#[test]
fn a_path_is_a_files_link() {
    for (u, path) in [
        ("relative/path.md", "relative/path.md"),
        ("./a.md", "./a.md"),
        ("/abs/path", "/abs/path"),
        (r"C:\x\a.rs", r"C:\x\a.rs"),
        ("dir%20with%20space/a.md", "dir with space/a.md"),
        ("synaps-file:src/a.rs%3A12", "src/a.rs:12"),
        ("synaps-file:dir%20(x)/b.rs", "dir (x)/b.rs"),
    ] {
        assert_eq!(Link::of(u), Link::File(path.into()), "{u}");
    }
    assert_eq!(Link::tooltip("synaps-file:src/a.rs%3A12"), "src/a.rs:12");
    assert_eq!(Link::tooltip("synaps-file:a%E2%80%AEb.rs"), "ab.rs", "its bidi marks dropped");
}

#[test]
fn a_tooltip_shows_the_host_in_ascii() {
    assert_eq!(Link::tooltip("https://аррӏе.com/x"), "https://xn--80ak6aa92e.com/x");
    assert_eq!(Link::tooltip("https://example.com"), "https://example.com/");
    assert_eq!(Link::tooltip("not a url"), "not a url");
}

// ── the parser and the plan ───────────────────────────────────────────

/// No `<`, no raw HTML: such a source parses to the same tree with the
/// kit's defaults (raw HTML on) as with the desk's, so its view is made
/// with its text ([`tagless`]). Every corpus file the pre-pass passes.
#[test]
fn a_source_with_no_tag_parses_the_same_either_way() {
    assert!(tagless("a *b* `c` [d](e) ![f](data:image/png;base64,AA) x > y & z"));
    for s in ["<b>", "a <x", "<https://e.com>", "<!-- c -->", "<![CDATA[x]]>"] {
        assert!(!tagless(s), "{s}");
    }
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fuzz/markdown/corpus");
    let run = std::thread::Builder::new().stack_size(8 << 20).spawn(move || {
        let mut n = 0;
        for e in std::fs::read_dir(&dir).expect("the corpus") {
            let p = e.expect("an entry").path();
            let text = std::fs::read_to_string(&p).unwrap_or_default();
            if !tagless(&text) || !matches!(plan(&text, false), Plan::Render(None)) {
                continue;
            }
            let kit = editor_host::parse_markdown(&text, Arc::new(MarkdownExtensions::default()));
            let desk = editor_host::parse_markdown(&text, Arc::new(extensions()));
            assert_eq!(format!("{kit:?}"), format!("{desk:?}"), "{}", p.display());
            n += 1;
        }
        n
    });
    let n = run.expect("a thread").join().expect("no panic");
    assert!(n > 200, "{n} tagless files");
}

#[test]
fn raw_html_is_off_in_the_desk_extensions() {
    // Its tags are text: `<b>` is not bold, `<img>` loads nothing.
    for (src, shows) in [
        ("<div><b>x</b></div>", "<div>"),
        ("a <img src='x.png'> b", "<img src='x.png'>"),
        ("<script>alert(1)</script>", "<script>"),
        ("<div></span><div></span>", "<div></span><div></span>"),
    ] {
        let blocks = editor_host::parse_markdown(src, Arc::new(extensions())).expect("parsed");
        let text = format!("{blocks:?}");
        assert!(text.contains(shows), "{src}: {text}");
    }
}

#[test]
fn a_plan_rewrites_the_allowlist_and_refuses_over_the_caps() {
    assert_eq!(plan("plain", false), Plan::Render(None));
    let Plan::Render(Some(r)) = plan("a<br>b", false) else { panic!("rewritten") };
    assert_eq!(r.text, "a\\\nb");
    assert_eq!(plan("a<br>b", false).source("a<br>b"), "a\\\nb");
    assert!(matches!(plan(&">".repeat(200), false), Plan::Text(Why::Complex(Refusal::Deep { .. }))));
    assert!(matches!(plan(&"a".repeat(md_prepass::RENDER_MAX + 1), false), Plan::Text(Why::Complex(Refusal::Large(_)))));
    assert_eq!(plan("plain", true), Plan::Text(Why::Safe));
    // A rewrite's caps are the rewrite's: `<b>` pairs become `**`.
    let deep = format!("{}x{}", "<b>".repeat(100), "</b>".repeat(100));
    assert!(matches!(plan(&deep, false), Plan::Text(Why::Complex(_))));
}

#[test]
fn a_plan_maps_find_ranges_into_the_rewrite() {
    let src = "one<br>two <kbd>three</kbd>";
    let p = plan(src, false);
    let at = |w: &str| src.find(w).map(|i| i..i + w.len()).expect("in the source");
    for w in ["one", "two", "three"] {
        assert_eq!(&p.source(src)[p.map(at(w))], w);
    }
    let plain = plan("one two", false);
    assert_eq!(plain.map(4..7), 4..7);
}

/// The corpus at its caps (`fuzz/markdown/corpus`): the desk's entry on
/// the smallest stack a parse runs on, here unwinding, in a debug build
/// four times it (its frames are several times a release build's: the
/// release-profile run on the smallest stack is `scripts/md-survival.py`).
#[test]
fn the_corpus_survives_the_smallest_stack() {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fuzz/markdown/corpus");
    let mut files: Vec<_> = std::fs::read_dir(&dir).expect("the corpus").map(|e| e.expect("an entry").path()).collect();
    files.sort();
    assert!(files.len() > 650, "{}", files.len());
    let mut texts = 0;
    for f in files {
        let text = String::from_utf8_lossy(&std::fs::read(&f).expect("read")).into_owned();
        let name = f.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let kib = if cfg!(debug_assertions) { 4 * SMALLEST_STACK_KIB } else { SMALLEST_STACK_KIB };
        let run = std::thread::Builder::new().name(name.clone()).stack_size(kib << 10).spawn(move || survive(&text, false));
        let r = run.expect("a thread").join().unwrap_or_else(|_| panic!("{name}: panicked"));
        match r {
            Ok(Survived::Tree(_)) => assert!(!name.contains("twice") && !name.contains("over-cap"), "{name}: over a cap, rendered"),
            Ok(Survived::Text(_)) => {
                assert!(!name.contains("at-cap") && !name.starts_with("spec-"), "{name}: under the caps, refused");
                texts += 1;
            }
            Err(e) => panic!("{name}: {e}"),
        }
    }
    assert!(texts >= 8, "{texts}");
}

// ── safe mode ─────────────────────────────────────────────────────────

#[test]
fn a_panic_is_markdown_by_its_file() {
    for f in [
        "vendor/markdown/src/construct/heading_setext.rs",
        "/home/x/synaps-desk/vendor/markdown/src/to_mdast.rs",
        "C:\\b\\vendor\\markdown\\src\\subtokenize.rs",
        "/home/x/.cargo/registry/src/index.crates.io-1949cf8c6b5b557f/markdown-1.0.0/src/to_mdast.rs",
        "/home/x/.cargo/registry/src/index.crates.io-1949cf8c6b5b557f/gpui-base-0.12.0/src/text/format/markdown.rs",
        "/home/x/.cargo/registry/src/index.crates.io-1949cf8c6b5b557f/gpui-base-0.12.0/src/text/markdown_ext.rs",
        // The kit's text code at large (P2-3): a content-made panic in its
        // tree, layout or document loops as one in its parse does.
        "/home/x/.cargo/registry/src/index.crates.io-1949cf8c6b5b557f/gpui-base-0.12.0/src/text/node.rs",
        "/home/x/.cargo/registry/src/index.crates.io-1949cf8c6b5b557f/gpui-base-0.12.0/src/text/inline.rs",
        "C:\\c\\gpui-base-0.12.0\\src\\text\\document.rs",
    ] {
        assert!(safe::is_markdown(f), "{f}");
    }
    for f in ["crates/synaps-desktop/src/app.rs", "/x/gpui-base-0.12.0/src/input/state.rs", "/x/markdown-it/src/lib.rs", "src/main.rs"] {
        assert!(!safe::is_markdown(f), "{f}");
    }
}

#[test]
fn the_marker_is_one_line_in_the_state_dir() {
    let state = std::env::temp_dir().join(format!("synaps-md-safe-{}", std::process::id())).join("state");
    safe::mark(&state, "vendor/markdown/src/x.rs:1\nsecond line").expect("written");
    let marker = std::fs::read_to_string(state.join(safe::MARKER)).expect("the marker");
    assert_eq!(marker.lines().count(), 1, "{marker:?}");
    assert!(marker.starts_with("markdown renderer panic at vendor/markdown/src/x.rs:1"), "{marker}");
    let _ = std::fs::remove_dir_all(state.parent().expect("its parent"));
}

/// A launch that died before it ran clean (a stack overflow: no hook runs)
/// leaves its sentinel, its lock gone with it; the next launch finds it and
/// is safe, its marker written. One that ran clean leaves none, and another
/// desk running holds its own. An overflow costs one crash.
#[test]
fn a_launch_that_died_makes_the_next_one_safe() {
    let state = std::env::temp_dir().join(format!("synaps-md-launch-{}", std::process::id())).join("state");
    let _ = std::fs::remove_dir_all(&state);
    // A first launch: nothing before it.
    let (died, a) = safe::launch_in(&state, 1);
    assert!(!died, "nothing died");
    let a = a.expect("its sentinel, held");
    assert!(state.join(format!("{}-1", safe::SENTINEL)).exists());
    // Another desk, launched while it runs: its sentinel is held.
    let (died, b) = safe::launch_in(&state, 2);
    assert!(!died, "a running desk is no death");
    // That one runs clean: its sentinel goes.
    b.expect("held").ran_clean();
    assert!(!state.join(format!("{}-2", safe::SENTINEL)).exists(), "gone");
    assert!(!state.join(safe::MARKER).exists());
    // The first dies before it runs clean (dropped: its lock goes, its file
    // stays). The next launch is safe, its marker there (Render again
    // clears it, as a panic's).
    drop(a);
    let (died, c) = safe::launch_in(&state, 3);
    assert!(died, "the first died");
    let marker = std::fs::read_to_string(state.join(safe::MARKER)).expect("the marker");
    assert_eq!(marker.lines().count(), 1, "{marker:?}");
    assert!(!state.join(format!("{}-1", safe::SENTINEL)).exists(), "found once");
    c.expect("held").ran_clean();
    assert!(!safe::launch_in(&state, 4).0, "counted once");
    let _ = std::fs::remove_dir_all(state.parent().expect("its parent"));
}

#[test]
fn why_says_what_the_design_says() {
    assert_eq!(Why::Complex(Refusal::Large(1)).words(), Some("too complex to render safely; showing the source"));
    assert_eq!(Why::Safe.words(), Some("Markdown is shown as text after a renderer crash"));
    assert_eq!(Why::Pending.words(), None, "its source, no line");
}

// ── the pinned parser ─────────────────────────────────────────────────

/// `Cargo.lock` resolves `markdown` to the vendored copy (a path: no
/// source, no checksum), version 1.0.0, patched in by the workspace: an
/// update can't drop it silently (D14).
#[test]
fn the_lockfile_pins_the_vendored_parser() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    // Text as checked out (CRLF on Windows), read as LF.
    let read = |p: &str| std::fs::read_to_string(root.join(p)).unwrap_or_else(|e| panic!("{p}: {e}")).replace("\r\n", "\n");
    let lock = read("Cargo.lock");
    let pkgs: Vec<&str> = lock.split("[[package]]").filter(|p| p.contains("\nname = \"markdown\"\n")).collect();
    assert_eq!(pkgs.len(), 1, "one markdown: {pkgs:?}");
    assert!(pkgs[0].contains("\nversion = \"1.0.0\"\n"), "{}", pkgs[0]);
    assert!(!pkgs[0].contains("source =") && !pkgs[0].contains("checksum ="), "not the vendored copy: {}", pkgs[0]);
    let manifest = read("Cargo.toml");
    let patch = manifest.split("[patch.crates-io]").nth(1).expect("a patch section");
    assert!(patch.lines().any(|l| l.trim() == "markdown = { path = \"vendor/markdown\" }"), "{patch}");
    let vendored = read("vendor/markdown/Cargo.toml");
    assert!(vendored.contains("\nname = \"markdown\"\nversion = \"1.0.0\"\n"), "{vendored}");
    // Its fixes, each listed.
    let patches = read("vendor/markdown/PATCHES.md");
    for fix in ["#287", "#263", "#79", "#23"] {
        assert!(patches.contains(fix), "{fix}");
    }
}

/// What the bound lets reach the kit at its deepest parses into a
/// tree, here on the UI thread's stack (8 MiB; a debug build's frames are
/// several times a release build's). On the smallest stack, in the release
/// profile, with each shape's limit: `scripts/md-survival.py` (`--raw`).
#[test]
fn the_kit_takes_trees_at_the_cap() {
    for (name, text) in cap_shapes() {
        let run = std::thread::Builder::new().stack_size(8 << 20).spawn(move || parse_raw(&text));
        let r = run.expect("a thread").join().unwrap_or_else(|_| panic!("{name}: panicked"));
        assert!(r.is_ok_and(|n| n > 0), "{name}");
    }
}

/// A shape: its name, and its text `k` levels of its kind deep.
type Shape = (&'static str, fn(usize) -> String);

/// The shapes a tree is deep in, each `k` levels of its kind deep: inline
/// nesting (emphasis one `*` a side a level, strong, strikethrough; in a
/// link, a table cell, a heading, a math span the kit parses as prose),
/// containers (quotes, lists, footnote definitions), and containers with
/// emphasis inside (`scripts/md-survival.py` has them too).
pub(crate) fn shapes() -> Vec<Shape> {
    fn em(k: usize) -> String {
        "*a ".repeat(k) + "x" + &" a*".repeat(k)
    }
    fn list(k: usize) -> String {
        (0..k).map(|j| format!("{}- x\n", "  ".repeat(j))).collect()
    }
    vec![
        ("emphasis", em),
        ("strong", |k| "**a ".repeat(k) + "x" + &" a**".repeat(k)),
        ("strikethrough", |k| "~~a ".repeat(k) + "x" + &" a~~".repeat(k)),
        ("link-emphasis", |k| format!("[{}](y)", em(k))),
        ("table-emphasis", |k| format!("| {} |\n|---|\n| x |", em(k))),
        ("heading-emphasis", |k| format!("# {}", em(k))),
        ("math-emphasis", |k| format!("${}$", em(k))),
        ("quotes", |k| ">".repeat(k) + " x"),
        ("list", |k| list(k) + &"  ".repeat(k) + "x"),
        ("footnotes", |k| "[^a]: ".repeat(k) + "x"),
        ("quotes-emphasis", |k| ">".repeat(20) + " " + &em(k)),
        ("list-emphasis", |k| list(10) + &"  ".repeat(10) + &em(k)),
    ]
}

/// What the bound lets reach the kit at its deepest: each shape as deep as
/// it goes at [`md_tree::TREE_DEPTH_MAX`] levels or under, measured
/// (`fuzz/markdown/corpus/raw-*`).
pub(crate) fn cap_shapes() -> Vec<(&'static str, String)> {
    let t = md_tree::TREE_DEPTH_MAX;
    shapes()
        .into_iter()
        .map(|(name, f)| {
            let k = (1..400).take_while(|&k| md_tree::measure(&f(k)).depth <= t).last().unwrap_or(0);
            let text = f(k);
            let d = md_tree::measure(&text).depth;
            assert!(d + 2 >= t, "{name}: {d} levels at most");
            (name, text)
        })
        .collect()
}

/// The corpus's `raw-*` files are [`cap_shapes`].
#[test]
fn the_raw_corpus_is_the_cap_shapes() {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fuzz/markdown/corpus");
    let raw = std::fs::read_dir(&dir)
        .expect("the corpus")
        .filter(|e| e.as_ref().is_ok_and(|e| e.file_name().to_string_lossy().starts_with("raw-")))
        .count();
    let shapes = cap_shapes();
    assert_eq!(raw, shapes.len());
    for (name, text) in shapes {
        let file = std::fs::read_to_string(dir.join(format!("raw-cap-{name}.md"))).expect("the file");
        assert_eq!(file, text, "{name}");
    }
}

/// Writes the corpus's `raw-*` files ([`cap_shapes`]); run by hand when the
/// cap or a shape changes.
#[test]
#[ignore = "writes the corpus"]
fn write_the_raw_corpus() {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fuzz/markdown/corpus");
    for e in std::fs::read_dir(&dir).expect("the corpus").flatten() {
        if e.file_name().to_string_lossy().starts_with("raw-") {
            std::fs::remove_file(e.path()).expect("removed");
        }
    }
    for (name, text) in cap_shapes() {
        std::fs::write(dir.join(format!("raw-cap-{name}.md")), text).expect("written");
    }
}

/// The desk's parser options (the kit's `parse_options` with raw HTML off),
/// and without math (its re-parse of an unclaimed math span).
fn options() -> [markdown::ParseOptions; 2] {
    [true, false].map(|math| {
        let mut o = markdown::ParseOptions::gfm();
        o.constructs.math_text = math;
        o.constructs.math_flow = math;
        o.constructs.html_flow = false;
        o.constructs.html_text = false;
        o
    })
}

/// Every file of the corpus through `to_mdast` with the desk's options, no
/// pre-pass: not one panics (the kit's own `catch_unwind` is no help in a
/// release build, which aborts). Unwinding here; the release-profile run is
/// `scripts/md-survival.py`.
#[test]
fn the_parser_never_panics_on_the_corpus() {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fuzz/markdown/corpus");
    let mut panics = Vec::new();
    for e in std::fs::read_dir(&dir).expect("the corpus") {
        let f = e.expect("an entry").path();
        let text = String::from_utf8_lossy(&std::fs::read(&f).expect("read")).into_owned();
        // The deep ones are the bound's (a stack overflow is no panic).
        if md_tree::check(&md_tree::normalize(&text)).is_err() {
            continue;
        }
        for o in options() {
            let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| markdown::to_mdast(&text, &o).map(|_| ())));
            if !matches!(r, Ok(Ok(()))) {
                panics.push(f.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default());
            }
        }
    }
    panics.sort();
    panics.dedup();
    assert!(panics.is_empty(), "{} panic: {panics:?}", panics.len());
}

// ── the bound (Shady's review of #176: P1-1 to P1-4, P2-2) ─────────────

/// `n` nested emphasis, one `*` a side a level: one level a delimiter.
fn one_to_one(n: usize) -> String {
    "*a ".repeat(n) + "x" + &" a*".repeat(n)
}

/// Shady's repros, made here (none kept in a file), each at a size well
/// over the caps: the review names each one.
fn repros() -> Vec<(&'static str, String)> {
    // P1-3: line 0 opens `c` items; each later line continues all before it
    // by indentation, then opens a quote and `c` items in it.
    let (c, q) = (5, 10);
    let mut indented = vec!["- ".repeat(c) + "a"];
    for j in 1..=q {
        indented.push(" ".repeat(2 * c) + &(">".to_string() + &" ".repeat(2 * c + 1)).repeat(j - 1) + ">" + &" -".repeat(c) + " a");
    }
    vec![
        ("P1-1: a lone CR before quotes", "x\r".to_string() + &">".repeat(1000) + " y"),
        ("P1-2a: $$ with a $ in its meta", "$$ $\n".to_string() + &one_to_one(300)),
        ("P1-2b: a fence in a list item", "- a\n  ```\n".to_string() + &one_to_one(300)),
        ("P1-2c: a fence closed by a lone CR", "```\n```\r".to_string() + &one_to_one(300)),
        ("P1-3: indentation before quotes", indented.join("\n")),
        ("P1-4: a code span's backslash", "`\\` ".to_string() + &one_to_one(100) + " `"),
        ("P2-2: lone CR paragraphs", "a\r\r".repeat(30_000)),
        ("P2-2: www autolinks", "www.a.b ".repeat(30_000)),
    ]
}

/// No source is rendered whose tree, as the parser builds it, is over the
/// caps: whatever the pre-pass makes of it, the tree is measured.
#[test]
fn no_plan_renders_a_tree_over_the_caps() {
    for (name, text) in repros() {
        if let Plan::Render(rw) = plan(&text, false) {
            let source = rw.as_ref().map_or(text.as_str(), |r| r.text.as_str());
            let t = md_tree::measure(source);
            assert!(t.depth <= md_tree::TREE_DEPTH_MAX && t.nodes <= md_tree::RENDER_NODES_MAX, "{name}: rendered, {t:?}");
        }
    }
}

/// The 1:1 shape at the cap renders, one level past it does not: the cap
/// is in the tree's levels.
#[test]
fn the_cap_is_in_tree_levels() {
    // root, paragraph, n emphasis, text: n + 3 levels.
    let at = md_tree::TREE_DEPTH_MAX - 3;
    assert_eq!(md_tree::measure(&one_to_one(at)).depth, md_tree::TREE_DEPTH_MAX);
    assert!(matches!(plan(&one_to_one(at), false), Plan::Render(_)));
    assert!(matches!(plan(&one_to_one(at + 1), false), Plan::Text(Why::Complex(_))));
}

/// A lone CR is a line ending to the parser: the pre-pass reads the text
/// as the parser does, CRs made `\n` byte for byte.
#[test]
fn a_lone_cr_is_a_line_ending() {
    assert_eq!(md_tree::normalize("a\rb\r\nc\r"), "a\nb\r\nc\n");
    assert!(matches!(md_tree::normalize("a\r\nb"), std::borrow::Cow::Borrowed(_)));
    let deep = "x\r".to_string() + &">".repeat(200) + " y";
    assert!(matches!(plan(&deep, false), Plan::Text(Why::Complex(_))), "its quotes counted");
    // Its rewrite's ranges are the text's, CRs and all.
    let p = plan("a<br>b\rc <kbd>k</kbd>", false);
    let Plan::Render(Some(rw)) = &p else { panic!("{p:?}") };
    assert_eq!(rw.text, "a\\\nb\nc `k`");
    assert_eq!(p.map(9..21), 7..10, "the <kbd> pair, its code span");
}

/// The measure counts what the kit builds: an inline math span no plugin
/// claims is parsed again as prose, its tree where the span was.
#[test]
fn the_tree_counts_a_math_span_parsed_as_prose() {
    let plain = md_tree::measure("a *b* c");
    let math = md_tree::measure("a $*b*$ c");
    assert!(math.depth > plain.depth, "{plain:?} {math:?}");
    assert_eq!(md_tree::measure("> > x").depth, 5, "root, two quotes, paragraph, text");
    // Parsed as the kit parses it, GFM (a strikethrough is a node), not
    // CommonMark's defaults.
    assert!(md_tree::measure("a $~~b~~$ c").depth > md_tree::measure("a $b$ c").depth, "GFM");
}

// ── the stream (Shady's review of #176, round 2: P1-R2-1) ─────────────

/// P1-R2-1's shape: a link definition, then a paragraph of `n` openers
/// the model takes for closers (Ⓐ is punctuation to the parser, a letter
/// to the model; a zero-width space the reverse) and `n` references to
/// the definition, each confining the `*` in its label.
fn defined_then(n: usize) -> (String, String) {
    ("[a*]: /u\n\n".to_string(), "\u{24b6}*\u{200b} ".repeat(n) + "x" + &" [a*]".repeat(n))
}

/// A first line, then a fence its next line unmakes (its info string
/// gains a backtick) and `n` levels the first line's backtick, in the
/// whole text, makes a code span of.
fn unmade_fence(n: usize) -> (String, String) {
    ("`\n```".to_string(), "x``\n".to_string() + &one_to_one(n) + " `")
}

/// The top-level blocks' starts of `text`'s tree.
fn roots(text: &str) -> Vec<usize> {
    md_tree::parse(text).1.iter().map(|b| b.start).collect()
}

/// The kit's view as a stream is handed to it (gpui-base 0.12.0
/// `text/state.rs` `parse_content`), made here apart from
/// [`md_tree::Stream`]: its document's block starts. An append parses
/// from the last one's start to the end (with none, what came after) and
/// that block becomes the parse's.
struct Kit {
    starts: Vec<usize>,
    len: usize,
}

impl Kit {
    fn whole(text: &str) -> Kit {
        Kit { starts: roots(text), len: text.len() }
    }

    /// What it parses of `text`, appended.
    fn append<'a>(&mut self, text: &'a str) -> &'a str {
        let from = self.starts.pop().unwrap_or(self.len);
        self.starts.extend(roots(&text[from..]).into_iter().map(|s| from + s));
        self.len = text.len();
        &text[from..]
    }
}

/// `text` handed to a row's view a piece at a time, ending at each of
/// `cuts` and then whole, as the transcript hands it ([`plan_stream`]).
/// For each piece rendered, every parse the kit makes of it ([`Kit`]; the
/// first append after a whole text parsed whole with it if `whole_first`)
/// is within the caps. The pieces rendered.
fn streamed(name: &str, text: &str, cuts: &[usize], whole_first: bool) -> Vec<bool> {
    let within = |what: &str, parsed: &str| {
        let t = md_tree::measure(parsed);
        assert!(t.depth <= md_tree::TREE_DEPTH_MAX && t.nodes <= md_tree::RENDER_NODES_MAX, "{name}: {what} the kit parses, {t:?}");
    };
    let mut fed: Option<(String, md_tree::Stream, Kit, bool)> = None;
    let mut rendered = Vec::new();
    for &c in cuts.iter().chain([&text.len()]) {
        let piece = &text[..c];
        let (plan, stream) = plan_stream(piece, false, fed.as_ref().map(|(source, stream, _, _)| Fed { source, stream, tagless: false }));
        rendered.push(matches!(plan, Plan::Render(_)));
        let Some(stream) = stream.filter(|_| matches!(plan, Plan::Render(_))) else {
            fed = None;
            continue;
        };
        // What the view is handed: the text as written, or its rewrite.
        let source = plan.source(piece).to_string();
        let (kit, whole) = match fed.take() {
            Some((old, _, kit, whole)) if old == source => (kit, whole),
            Some((old, _, mut kit, whole)) if md_tree::appends(&old, &source) => {
                if whole && whole_first {
                    within("parsed whole with its first append,", &source);
                    (Kit::whole(&source), false)
                } else {
                    within("an append", kit.append(&source));
                    (kit, false)
                }
            }
            _ => {
                within("whole,", &source);
                (Kit::whole(&source), true)
            }
        };
        fed = Some((source, stream, kit, whole));
    }
    rendered
}

/// Byte offsets cutting `text` in about `n` pieces, on char boundaries.
fn cuts(text: &str, n: usize) -> Vec<usize> {
    let step = (text.len() / n.max(1)).max(1);
    (1..text.len()).step_by(step).filter(|&i| text.is_char_boundary(i)).collect()
}

/// P1-R2-1: whole, the definition confines each label's `*` and the tree
/// is shallow; streamed, the kit parses the paragraph alone, deep. The
/// desk measures what the kit parses: the row is text once that is over
/// a cap, and every parse of a piece rendered is within them.
#[test]
fn a_streamed_append_is_measured_as_the_kit_parses_it() {
    let (d, p) = defined_then(100);
    let whole = format!("{d}{p}");
    assert!(matches!(plan(&whole, false), Plan::Render(_)), "whole: shallow");
    assert!(md_tree::measure(&p).depth > md_tree::TREE_DEPTH_MAX, "the paragraph alone: deep");
    let cuts: Vec<usize> = (d.len() + 1..whole.len()).step_by(5).filter(|&i| whole.is_char_boundary(i)).collect();
    for whole_first in [false, true] {
        let rendered = streamed("P1-R2-1", &whole, &cuts, whole_first);
        assert!(rendered[0] && rendered.contains(&false), "rendered, then text: {rendered:?}");
    }
    // The refusal: the append's parse, measured.
    let first = &whole[..d.len() + 4];
    let (_, stream) = plan_stream(first, false, None);
    let stream = stream.expect("rendered");
    let (plan, _) = plan_stream(&whole, false, Some(Fed { source: first, stream: &stream, tagless: false }));
    assert!(matches!(plan, Plan::Text(Why::Complex(Refusal::Streamed { depth, .. })) if depth > md_tree::TREE_DEPTH_MAX), "{plan:?}");
}

/// The kit splits where its last parse had a block, and a later line can
/// unmake that block: then where it parses from is no block of the whole
/// text's (so what is measured is the kit's own split, not the whole
/// text's blocks).
#[test]
fn the_kit_parses_from_its_own_split_not_the_whole_texts() {
    let (head, tail) = unmade_fence(80);
    let whole = format!("{head}{tail}");
    assert_eq!(roots(&head), [0, 2], "a paragraph, then a fence");
    assert_eq!(roots(&whole), [0], "one paragraph: the fence unmade");
    assert!(matches!(plan(&whole, false), Plan::Render(_)), "whole: a code span, shallow");
    for whole_first in [false, true] {
        assert_eq!(streamed("an unmade fence", &whole, &[head.len()], whole_first), [true, false]);
    }
    // The two states the view may be in: the kit's split, or (the first
    // append parsed with the whole text) the whole text's.
    let shallow = format!("{head}x``\ny `");
    let stream = md_tree::Stream::whole(md_tree::parse(&head).1);
    assert_eq!(stream.append(head.len(), &shallow).map(|s| s.from()), Ok(vec![Some(2), Some(0)]));
}

/// A text handed whole may be parsed again with the first append, whole:
/// that parse is measured too. After it, an append is parsed from the last
/// block only.
#[test]
fn the_first_append_may_be_parsed_whole() {
    // Deep, and passed by the early-out (P1-R2-1's paragraph, alone).
    let deep = defined_then(100).1;
    let text = format!("{deep}\n\nb");
    // A state whose last block is past the deep paragraph.
    let past = md_tree::Stream::whole(vec![md_tree::Block { start: deep.len() + 2, nodes: 3 }]);
    assert!(matches!(past.append(text.len(), &format!("{text} c")), Err(Refusal::Tree { .. })));
    let st = md_tree::Stream::whole(md_tree::parse("a\n\nb").1).append(4, "a\n\nb c").expect("shallow");
    assert_eq!(st.from(), [Some(3)]);
    let st = st.append(6, "a\n\nb c\n\nd").expect("shallow");
    assert_eq!(st.from(), [Some(8)]);
}

/// An append counts the nodes of the whole document it is part of: the
/// blocks before its parse as they were, and its own; the cap inclusive.
#[test]
fn an_append_counts_the_documents_nodes() {
    let block = |start, nodes| md_tree::Block { start, nodes };
    let max = md_tree::RENDER_NODES_MAX;
    // Past the first append (the whole text's parse done): "b" is a root,
    // a paragraph and a text.
    let st = |n| md_tree::Stream::whole(vec![block(0, n), block(3, 1)]).append(4, "a\n\nb").expect("under the cap");
    // "b *c*": a root, a paragraph, a text, an emphasis and its text.
    assert!(st(max - 5).append(4, "a\n\nb *c*").is_ok());
    assert_eq!(st(max - 4).append(4, "a\n\nb *c*"), Err(Refusal::Streamed { depth: 4, nodes: max + 1 }));
}

/// A tree is over the caps one level or one node past them.
#[test]
fn a_tree_at_the_caps_is_not_over_them() {
    let at = md_tree::Tree { depth: md_tree::TREE_DEPTH_MAX, nodes: md_tree::RENDER_NODES_MAX };
    assert!(!md_tree::over(at));
    assert!(md_tree::over(md_tree::Tree { depth: at.depth + 1, ..at }));
    assert!(md_tree::over(md_tree::Tree { nodes: at.nodes + 1, ..at }));
}

/// The corpus and the repros streamed: every parse the kit makes of a
/// piece rendered is within the caps, the first append parsed alone or
/// whole with the text before it.
#[test]
fn every_parse_of_a_streamed_row_is_within_the_caps() {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fuzz/markdown/corpus");
    let mut texts: Vec<(String, String)> = std::fs::read_dir(&dir)
        .expect("the corpus")
        .map(|e| e.expect("an entry").path())
        .map(|f| (f.display().to_string(), String::from_utf8_lossy(&std::fs::read(&f).expect("read")).into_owned()))
        .collect();
    texts.extend(repros().into_iter().map(|(n, t)| (n.to_string(), t)));
    let (d, p) = defined_then(100);
    texts.push(("P1-R2-1".into(), d + &p));
    let (h, t) = unmade_fence(80);
    texts.push(("an unmade fence".into(), h + &t));
    let mut refused = 0;
    for (name, text) in &texts {
        let n = if text.len() > 32 << 10 { 4 } else { 12 };
        for whole_first in [false, true] {
            let r = streamed(name, text, &cuts(text, n), whole_first);
            refused += usize::from(r.contains(&true) && r.contains(&false));
        }
    }
    assert!(texts.len() > 700 && refused > 0, "{} texts, {refused} streams partly refused", texts.len());
}

/// A parse's top-level blocks: each one's start, and its nodes (its own
/// and all below it), what an append counts the blocks before it by.
#[test]
fn a_parse_has_its_blocks_starts_and_nodes() {
    let (t, blocks) = md_tree::parse("a\n\nb *c*");
    assert_eq!(t, md_tree::Tree { depth: 4, nodes: 7 });
    assert_eq!(blocks, [md_tree::Block { start: 0, nodes: 2 }, md_tree::Block { start: 3, nodes: 4 }]);
}

/// A view appends a text that extends its own, if its own is not empty;
/// handed the same text it parses nothing, and any other it parses whole.
#[test]
fn a_view_appends_only_a_text_that_extends_its_own() {
    for (old, new, appends) in [("", "a", false), ("a", "a", false), ("a", "ab", true), ("ab", "ac", false), ("ab", "a", false)] {
        assert_eq!(md_tree::appends(old, new), appends, "{old:?} then {new:?}");
    }
    let st = md_tree::Stream::whole(md_tree::parse("a\n\nb").1);
    let more = st.append(4, "a\n\nb c").expect("shallow");
    assert_eq!(md_tree::Stream::hand(Some(("a\n\nb c", &more)), "a\n\nb c", "a\n\nb c"), Ok(more.clone()), "the same text");
    assert_eq!(md_tree::Stream::hand(Some(("a\n\nb", &st)), "x y z w", "x y z w").map(|s| s.from()), Ok(vec![Some(0)]), "another, whole");
    assert_eq!(md_tree::Stream::hand(Some(("a\n\nb", &st)), "a\n\nb c", "a\n\nb c").map(|s| s.from()), Ok(vec![Some(3)]), "more, appended");
}

/// A view made tagless (the kit's defaults) and handed a `<` is made
/// again, handed it whole; one made with the desk's extensions appends it.
#[test]
fn a_tagless_view_handed_a_tag_is_planned_whole() {
    let (old, new) = ("a\n\nb", "a\n\nb <x>");
    let st = md_tree::Stream::whole(md_tree::parse(old).1);
    let fed = |tagless| Fed { source: old, stream: &st, tagless };
    assert_eq!(plan_stream(new, false, Some(fed(false))).1, Some(st.append(old.len(), new).expect("an append")));
    assert_eq!(plan_stream(new, false, Some(fed(true))).1, Some(md_tree::Stream::whole(md_tree::parse(new).1)));
}

/// An append over [`md_prepass::RENDER_MAX`] bytes is `Large`; one at it
/// is measured (its part; the whole text, parsed with the first append,
/// would hold too much: `Scratch`).
#[test]
fn an_append_over_render_max_is_large() {
    let max = md_prepass::RENDER_MAX;
    let at = "a".repeat(max);
    // Its last block a byte from the end.
    let whole = md_tree::Stream::whole(vec![md_tree::Block { start: max - 1, nodes: 2 }]);
    assert!(matches!(whole.append(max - 1, &at), Err(Refusal::Scratch(_))), "its part measured, the whole text's parse too large");
    assert_eq!(whole.append(max, &(at + "a")), Err(Refusal::Large(max + 1)));
}

/// A text with a lone CR: the view is handed it as written and decides on
/// that whether it appends, so the desk does too (the bytes it measures
/// have the CR made a line ending). Found by the fuzz target's stream
/// oracle (CI run 49081813104): P1-R2-1's repro, its blank line two lone
/// CRs, was planned whole each piece while the kit appended.
#[test]
fn a_text_with_a_lone_cr_is_appended_as_the_view_appends_it() {
    let (d, p) = defined_then(100);
    let whole = d.replace('\n', "\r") + &p;
    let cuts: Vec<usize> = (d.len() + 1..whole.len()).step_by(5).filter(|&i| whole.is_char_boundary(i)).collect();
    for whole_first in [false, true] {
        let rendered = streamed("P1-R2-1, lone CRs", &whole, &cuts, whole_first);
        assert!(rendered[0] && rendered.contains(&false), "rendered, then text: {rendered:?}");
    }
}

/// An append whose last block starts off the text (past its end, or not
/// on a character's boundary) is refused, not measured as nothing (Shady's
/// review of #176, round 3, P3-R3-1).
#[test]
fn an_append_from_off_the_text_is_refused() {
    let past = md_tree::Stream::whole(vec![md_tree::Block { start: 10, nodes: 1 }]);
    assert!(matches!(past.append(1, "a b c"), Err(Refusal::Streamed { .. })), "past its end");
    let inside = md_tree::Stream::whole(vec![md_tree::Block { start: 1, nodes: 1 }]);
    assert!(matches!(inside.append(1, "é b c"), Err(Refusal::Streamed { .. })), "inside a character");
}

/// A streamed paragraph of close-only runs is refused once its walk is
/// over the cap: the append's part is assessed (P2-R3-1).
#[test]
fn a_streamed_paragraph_of_close_only_runs_is_refused_for_its_walk() {
    let old = "a* ".repeat(1_000);
    let st = md_tree::Stream::whole(md_tree::parse(&old).1);
    let new = "a* ".repeat(2_500);
    assert_eq!(st.append(old.len(), &new), Err(Refusal::Walk(2_500 * 2_500)));
}

// ── off the UI thread (Jawz, #176 round 4) ────────────────────────────

/// A job plans as the frame would: [`plan_stream`] on its text, for the
/// view it was handed.
#[test]
fn a_job_plans_as_the_frame_would() {
    let (a, b) = ("a <b>x</b> *y*", "a <b>x</b> *y* and <kbd>z</kbd>");
    let (plan, stream) = plan_stream(a, false, None);
    let whole = Job { id: 1, seq: 1, text: a.into(), safe: false, fed: None }.run();
    assert_eq!(whole, Planned { text: a.into(), plan: plan.clone(), stream: stream.clone() });
    let stream = stream.expect("rendered");
    let fed = Some((SharedString::from(a), plan.clone(), stream.clone(), false));
    let grown = Job { id: 1, seq: 2, text: b.into(), safe: false, fed }.run();
    let (p, s) = plan_stream(b, false, Some(Fed { source: plan.source(a), stream: &stream, tagless: false }));
    assert_eq!((grown.plan, grown.stream), (p, s));
    let safe = Job { id: 1, seq: 3, text: a.into(), safe: true, fed: None }.run();
    assert_eq!((safe.plan, safe.stream), (Plan::Text(Why::Safe), None));
}

/// `field`'s number in a stream line.
fn field(line: &str, field: &str) -> usize {
    let at = line.find(field).unwrap_or_else(|| panic!("{field} in {line}"));
    line[..at].split_whitespace().last().and_then(|n| n.parse().ok()).unwrap_or_else(|| panic!("{field} in {line}"))
}

/// The streamed survival run drives the transcript's own rows: a long
/// reply's plans go off the frame and it settles on the whole text; a
/// short one's are all made in the frame; a long one a cap makes text
/// settles as text.
#[test]
fn the_stream_run_plans_as_the_transcript_does() {
    let long: String = (0..500).map(|k| format!("w{k} *e*\n\n")).collect();
    assert!(long.len() > PLAN_SYNC_MAX);
    let line = stream_survival(&long, 512).expect("ran");
    assert_eq!(field(&line, "pieces"), long.len().div_ceil(512), "{line}");
    assert!(field(&line, "rendered") > 1 && field(&line, "off the frame") > 1, "{line}");
    assert!(line.contains("; ui p50 ") && line.contains("; off p50 "), "{line}");
    let line = stream_survival("a *b* c", 2).expect("ran");
    assert_eq!((field(&line, "pieces"), field(&line, "off the frame")), (4, 0), "{line}");
    let deep = format!("{} x\n\n{long}", ">".repeat(300));
    let line = stream_survival(&deep, deep.len()).expect("ran");
    assert_eq!((field(&line, "rendered"), field(&line, "off the frame")), (0, 1), "{line}");
    // Rendered, then over a cap with its last piece: settled as text, its
    // view let go (`one-to-one-over-cap.md` in the corpus streamed).
    let first = "a".repeat(400) + "\n\n";
    let over = format!("{first}{} x", ">".repeat(300));
    let line = stream_survival(&over, first.len()).expect("settled as text");
    assert_eq!((field(&line, "pieces"), field(&line, "rendered")), (2, 1), "{line}");
    // Over a cap with its first piece, and streamed on: run to its end,
    // text all the way (Shady's review of #176, round 4: a run stopped at
    // the refused piece would not settle).
    let early = ">".repeat(300) + " x\n\n" + &"word\n\n".repeat(600);
    assert!(matches!(plan_stream(&early[..512], false, None).0, Plan::Text(Why::Complex(_))));
    let line = stream_survival(&early, 512).expect("settled as text");
    assert_eq!((field(&line, "pieces"), field(&line, "rendered")), (early.len().div_ceil(512), 0), "{line}");
}

/// The stream run's settle check holds each of its parts: the whole text
/// kept as it was, nothing to plan, and its view handed what the plan
/// draws, or text (its plan made) with no view.
#[test]
fn the_stream_runs_settle_check_holds_each_part() {
    use crate::turns::{Drawn, Keep};
    let text = "a *b*";
    let d = |keep: Keep, plan: Plan, job: bool| Drawn {
        keep,
        plan,
        stream: None,
        again: false,
        text: text.into(),
        job: job.then(|| Job { id: 1, seq: 1, text: text.into(), safe: false, fed: None }),
        turn: None,
        catch_up: false,
    };
    let (render, safe) = (|| Plan::Render(None), || Plan::Text(Why::Safe));
    assert!(settled(&d(Keep::Same, render(), false), text, Some(text)), "settled");
    assert!(!settled(&d(Keep::Append, render(), false), text, Some(text)), "not kept as it was");
    assert!(!settled(&d(Keep::Same, render(), true), text, Some(text)), "a plan to make");
    assert!(!settled(&d(Keep::Same, render(), false), text, Some("a")), "its view not handed it");
    assert!(!settled(&d(Keep::Same, render(), false), text, None), "no view");
    assert!(settled(&d(Keep::Same, safe(), false), text, None), "text, no view");
    assert!(!settled(&d(Keep::Same, Plan::Text(Why::Pending), false), text, None), "its plan still made");
    assert!(!settled(&d(Keep::Same, safe(), false), text, Some(text)), "text, a view still held");
}

/// A run's times at a quantile: the nearest rank.
#[test]
fn a_quantile_is_the_nearest_rank() {
    let mut times: Vec<u128> = (1..=100).rev().collect();
    assert_eq!([0.5, 0.99, 1.].map(|q| quantile(&mut times, q)), [51, 99, 100]);
    assert_eq!(quantile(&mut [7], 0.99), 7);
    assert_eq!(quantile(&mut [], 0.5), 0);
}

// ── a parse's memory (Shady's review of #179, P0's follow-up) ─────────

/// Texts of `len` bytes, each one shape repeated: what a parse holds goes
/// by its bytes, its nodes (a heading, a list's items, a table's cells),
/// and its pieces (plain prose, markers: the parser's events).
fn sized(len: usize) -> Vec<(&'static str, String)> {
    sized_shapes().into_iter().map(|(name, f)| (name, f(len))).collect()
}

/// A shape: its name, and its text of `n` bytes.
type SizedShape = (&'static str, fn(usize) -> String);

/// [`sized`]'s shapes.
fn sized_shapes() -> Vec<SizedShape> {
    fn fill(unit: &str, n: usize) -> String {
        unit.repeat(n / unit.len() + 1)
    }
    vec![
        ("prose", |n| fill("Some words in a paragraph, and **bold** and `code`.\n\n", n)),
        ("headings", |n| fill("## A heading\n\nA line.\n\n", n)),
        ("list", |n| fill("- an item with [a link](https://example.com/a)\n  - nested *one*\n", n)),
        ("table", |n| format!("| a | b | c |\n|---|---|---|\n{}", fill("| x *y* | `z` | w |\n", n))),
        ("code", |n| fill("```rust\nfn f() { let x = 1; }\n```\n\n", n)),
        ("fence", |n| format!("```rust\n{}```\n", fill("    let x = f(a, \"b\", 3) + y.z(); // c\n", n))),
        ("quotes", |n| fill("> a quote with *one* word\n> - and a list\n\n", n)),
        ("dense", |n| fill("*a* ", n)),
        ("lines", |n| fill("x\n", n)),
        ("line", |n| fill("word ", n)),
        ("letters", |n| fill("a ", n)),
        ("long words", |n| fill("abcdefghijklmnopqrstuvwxyz ", n)),
        ("runs", |n| fill("*_", n)),
        ("brackets", |n| fill("[", n)),
        ("tags", |n| fill("<b><i><u><s><em><strong>", n)),
        ("paragraphs", |n| fill("Plain words in a paragraph, one after another.\n\n", n)),
        // What splits the parser's text where no node is (Shady's review
        // of #181, R181-01): a construct's marker that starts none (MDX's
        // `{`, a literal's `h`, `w`), and a line the parser does not take
        // for blank (a form feed's).
        ("braces", |n| fill("{", n)),
        ("h", |n| fill("h", n)),
        ("H", |n| fill("H", n)),
        ("w", |n| fill("w", n)),
        ("W", |n| fill("W", n)),
        ("marker words", |n| fill("h{w}H[W]x", n)),
        ("form feeds", |n| fill("words and words\n\x0c\n", n)),
        ("blank lines", |n| fill("\n", n)),
        ("indented", |n| fill("    a\n\n", n)),
        ("quoted lines", |n| fill(">\n", n)),
        ("all markers", |n| fill("!$&*<HW[\\]_`hw{~ ", n)),
    ]
}

/// What a parse is estimated to hold ([`md_tree::scratch`]) is never below
/// what it holds at once: the plan's parse ([`md_tree::parse`]: the
/// parser's events, its tree, counted and dropped) and the kit's of the
/// same text (its tree made of the parser's). Measured on each shape at
/// sizes to 256 KiB and of one unit; nor is it loose (the worst is over
/// half of it).
#[test]
fn a_parses_estimate_is_never_below_what_it_holds() {
    crate::heap::mine();
    let ext = Arc::new(extensions());
    let (mut worst, mut over, mut measured) = (0f64, Vec::new(), 0);
    // 160 KiB: 32,769 `word `s, just past a doubling of the parser's
    // events (what it holds steps up there; its estimate does not).
    for len in [1, 1 << 10, 16 << 10, 64 << 10, 160 << 10, 256 << 10] {
        for (name, text) in sized(len) {
            let Ok(a) = md_prepass::assess(&text) else { continue };
            let est = md_tree::scratch(text.len(), a.nodes, md_tree::block_pieces(&text));
            let (_, plan) = crate::heap::rise(|| md_tree::parse(&text));
            let (parsed, kit) = crate::heap::rise(|| editor_host::parse_markdown(&text, ext.clone()));
            assert!(parsed.is_ok(), "{name}");
            measured += 1;
            let most = plan.max(kit).max(0) as usize;
            eprintln!(
                "SCRATCH {name} {} B, {} nodes, {} pieces: plan {plan} B, kit {kit} B, est {est} B",
                text.len(),
                a.nodes,
                md_tree::block_pieces(&text)
            );
            worst = worst.max(most as f64 / est.max(1) as f64);
            over.extend((most > est).then(|| format!("{name} at {len}: {most} B held, {est} B estimated")));
        }
    }
    eprintln!("SCRATCH worst {:.0}% of its estimate", worst * 100.);
    assert!(over.is_empty(), "{over:#?}");
    assert!(measured >= 40, "measured on {measured} parses");
    assert!(worst > 0.5, "an estimate twice what is held: {worst}");
}

/// The longest source of each shape admitted ([`md_tree::admit`]), and
/// sources over the octave below it: what their parses hold (the plan's,
/// the kit's, and the plan of it streamed onto a view that has its first
/// line) is never over the estimate (Shady's review of #181, R181-01).
#[test]
fn a_parses_estimate_holds_at_the_cap() {
    crate::heap::mine();
    let ext = Arc::new(extensions());
    let (mut over, mut measured, mut worst) = (Vec::new(), 0, 0f64);
    for (name, at) in sized_shapes() {
        if md_tree::admit(&at(1)).is_err() {
            continue;
        }
        // The longest admitted, to a byte.
        let (mut lo, mut hi) = (1, md_prepass::RENDER_MAX);
        while lo < hi {
            let mid = (lo + hi).div_ceil(2);
            if md_tree::admit(&at(mid)).is_ok() { lo = mid } else { hi = mid - 1 }
        }
        // What a parse holds steps up as its vectors double, while its
        // estimate grows with the text: measured over the octave below
        // the cap, at four points to the octave.
        for step in 0..=4 {
            let text = at((lo as f64 * 2f64.powf(-f64::from(step) / 4.)) as usize);
            let a = md_tree::admit(&text).expect("admitted");
            let est = md_tree::scratch(text.len(), a.nodes, md_tree::block_pieces(&text));
            let (_, plan) = crate::heap::rise(|| md_tree::parse(&text));
            let (parsed, kit) = crate::heap::rise(|| editor_host::parse_markdown(&text, ext.clone()));
            assert!(parsed.is_ok(), "{name}");
            let first = &text[..text.find('\n').unwrap_or(5).clamp(1, 5.min(text.len()))];
            let st = md_tree::Stream::whole(md_tree::parse(first).1);
            let fed = Fed { source: first, stream: &st, tagless: false };
            let (_, streamed) = crate::heap::rise(|| plan_stream(&text, false, Some(fed)));
            measured += 1;
            eprintln!("CAP {name} {} B: plan {plan} B, kit {kit} B, streamed {streamed} B, est {est} B", text.len());
            let most = plan.max(kit).max(streamed).max(0) as usize;
            worst = worst.max(most as f64 / est as f64);
            over.extend((most > est).then(|| format!("{name} at {} B: {most} B held, {est} B estimated", text.len())));
        }
    }
    eprintln!("CAP worst {:.0}% of its estimate", worst * 100.);
    assert!(over.is_empty(), "{over:#?}");
    assert!(measured >= 100, "measured {measured} parses");
}

/// 1 MiB replies under P0's caps (P0's follow-up, rated P1): plain prose,
/// words, one-letter words. Nothing bounded what their parses held (the
/// red run prints it): now each is refused before any parse, whole or as
/// an append to a view that has its first line. Text, saying it is too
/// large; what the plan holds is the pre-pass's (an allocator witness).
#[test]
fn a_reply_too_large_to_parse_is_refused_before_any_parse() {
    crate::heap::mine();
    assert_eq!(Why::Complex(Refusal::Scratch(0)).words(), Some("too large to render here; showing the source"));
    let mib = |unit: &str| unit.repeat((md_prepass::RENDER_MAX - 1024) / unit.len());
    let prose = "Plain words in a paragraph of prose, as a reply has them, one after another. ".repeat(3) + "\n\n";
    let refused = |p: &Plan| matches!(p, Plan::Text(Why::Complex(Refusal::Scratch(_))));
    let mut bad = Vec::new();
    for (name, text) in [("prose", mib(&prose)), ("words", mib("word ")), ("letters", mib("a "))] {
        let (p, plan_held) = crate::heap::rise(|| plan(&text, false));
        let (s, kit_held) = crate::heap::rise(|| survive(&text, false));
        // Streamed: its view has its first line.
        let first = &text[..text.find('\n').unwrap_or(5).max(5)];
        let st = md_tree::Stream::whole(md_tree::parse(first).1);
        let fed = Fed { source: first, stream: &st, tagless: false };
        let ((sp, stream), stream_held) = crate::heap::rise(|| plan_stream(&text, false, Some(fed)));
        eprintln!("1 MiB {name}: plan {plan_held} B, kit {kit_held} B, streamed plan {stream_held} B held");
        bad.extend((!refused(&p) || plan_held >= 16 << 20).then(|| format!("{name}: plan {plan_held} B")));
        let kit_refused = matches!(s, Ok(Survived::Text(Why::Complex(Refusal::Scratch(_)))));
        bad.extend((!kit_refused || kit_held >= 16 << 20).then(|| format!("{name}: the kit's parse {kit_held} B")));
        bad.extend((!refused(&sp) || stream.is_some() || stream_held >= 16 << 20).then(|| format!("{name} streamed: {stream_held} B")));
    }
    assert!(bad.is_empty(), "{bad:#?}");
}

/// A block's pieces, what its parse holds one of: its words and its
/// bytes that may start an inline construct (the parser's text splits at
/// each), counted between blank lines (only spaces and tabs before the
/// line's end, as the parser's), the most of any block.
#[test]
fn a_blocks_pieces_are_counted_between_blank_lines() {
    for (text, n) in [
        ("{{{", 4),
        ("hHwW", 5),
        ("word", 2),
        ("a{b", 2),
        ("h{w}H[W]x", 8),
        ("!$&*<HW[\\]_`hw{~", 17),
        ("a b\n\x0c\nc", 3),
        ("a b\n\x0b\nc", 4),
        ("a b\n \r\nc", 2),
        ("", 0),
        ("a b", 2),
        ("a b\n\nc", 2),
        ("a\nb\nc", 3),
        ("a b c\n  \t\nd", 3),
        ("a\n\n\n\nb c d e", 4),
        ("**x** y", 6),
        ("a\r\rb", 2),
        ("  a\tb\n", 2),
        ("- a\n- b\n\n- c", 4),
    ] {
        assert_eq!(md_tree::block_pieces(text), n, "{text:?}");
    }
}

/// A source estimated at the cap, to the byte, is admitted; a byte more
/// is refused, unparsed.
#[test]
fn a_source_estimated_at_the_cap_is_admitted() {
    let est = |t: &str| md_tree::scratch(t.len(), md_prepass::assess(t).expect("assessed").nodes, md_tree::block_pieces(t));
    // One word: its estimate grows by `SCRATCH_PER_BYTE` a byte.
    let len = 1 + (md_tree::PARSE_SCRATCH_MAX - est("a")) / md_tree::SCRATCH_PER_BYTE;
    let at = "a".repeat(len);
    assert_eq!(est(&at), md_tree::PARSE_SCRATCH_MAX, "at the cap");
    assert!(md_tree::admit(&at).is_ok(), "admitted");
    let over = format!("{at}a");
    let refused = md_tree::admit(&over).err();
    assert_eq!(refused, Some(Refusal::Scratch(md_tree::PARSE_SCRATCH_MAX + md_tree::SCRATCH_PER_BYTE)), "a byte over");
}

/// A long reply of paragraphs is parsed a paragraph's words at a time: one
/// of 256 KiB renders, while the same words in one paragraph would hold
/// too much and are text.
#[test]
fn a_long_reply_of_paragraphs_renders_and_one_paragraph_of_it_is_text() {
    let para = "Plain words in a paragraph of prose, as a reply has them, one after another. ".repeat(3);
    let n = (256 << 10) / (para.len() + 2);
    let paragraphs = format!("{para}\n\n").repeat(n);
    let one = format!("{para} ").repeat(n);
    assert!(matches!(plan(&paragraphs, false), Plan::Render(_)), "paragraphs");
    assert!(matches!(plan(&one, false), Plan::Text(Why::Complex(Refusal::Scratch(_)))), "one paragraph");
}
