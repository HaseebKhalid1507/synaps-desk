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
        "relative/path.md",
        "./a.md",
        "/abs/path",
        "http://",
        "",
    ] {
        assert!(matches!(Link::of(u), Link::Refused(_)), "{u}: {:?}", Link::of(u));
    }
    assert_eq!(Link::of("#section"), Link::Nothing);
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
            if !tagless(&text) || md_prepass::assess(&text).is_err() {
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
/// the smallest stack a parse runs on, here unwinding (the release-profile
/// run is `scripts/md-survival.py`).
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
        let run = std::thread::Builder::new().stack_size(SMALLEST_STACK_KIB << 10).spawn(move || survive(&text, false));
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
    ] {
        assert!(safe::is_markdown(f), "{f}");
    }
    for f in ["crates/synaps-desktop/src/app.rs", "/x/gpui-base-0.12.0/src/text/format/html.rs", "/x/markdown-it/src/lib.rs", "src/main.rs"]
    {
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

#[test]
fn why_says_what_the_design_says() {
    assert_eq!(Why::Complex(Refusal::Large(1)).words(), "too complex to render safely; showing the source");
    assert_eq!(Why::Safe.words(), "Markdown is shown as text after a renderer crash");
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

/// What the pre-pass lets reach the parser at its deepest parses into a
/// tree, here on the UI thread's stack (8 MiB; a debug build's frames are
/// several times a release build's). On the smallest stack, in the release
/// profile, with each shape's limit: `scripts/md-survival.py` (`--raw`).
#[test]
fn the_parser_takes_nest_max_nesting() {
    for (name, text) in nest_max_shapes() {
        let run = std::thread::Builder::new().stack_size(8 << 20).spawn(move || parse_raw(&text));
        let r = run.expect("a thread").join().unwrap_or_else(|_| panic!("{name}: panicked"));
        assert!(r.is_ok_and(|n| n > 0), "{name}");
    }
}

/// What the pre-pass lets reach the parser at its deepest,
/// [`md_prepass::NEST_MAX`] tree levels in all: inline nesting alone (the
/// bound's cap: the model may count less), emphasis, #280's image label,
/// brackets; and containers as deep as the model lets them be (it counts
/// their levels as they are), block quotes or a list, with emphasis inside
/// (`fuzz/markdown/corpus/raw-*`).
pub(crate) fn nest_max_shapes() -> [(&'static str, String); 5] {
    let n = md_prepass::NEST_MAX;
    let c = md_prepass::RENDER_DEPTH_MAX - 4;
    let em = |k: usize| format!("{}x{}", "*".repeat(k), "*".repeat(k));
    let list: String = (0..c / 2).map(|k| format!("{}- x\n", "  ".repeat(k))).collect();
    [
        ("emphasis", em(n)),
        ("image-label", format!("![{}x{}](y)", "**".repeat(n / 2), "**".repeat(n / 2))),
        ("brackets", format!("{}x{}", "[".repeat(n), "](y)".repeat(n))),
        ("quotes-emphasis", format!("{} {}", ">".repeat(c), em(n - c))),
        ("list-emphasis", format!("{list}{}{}", "  ".repeat(c / 2), em(n - c))),
    ]
}

/// The corpus's `raw-*` files are [`nest_max_shapes`].
#[test]
fn the_raw_corpus_is_the_nest_max_shapes() {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fuzz/markdown/corpus");
    let raw = std::fs::read_dir(&dir)
        .expect("the corpus")
        .filter(|e| e.as_ref().is_ok_and(|e| e.file_name().to_string_lossy().starts_with("raw-")))
        .count();
    assert_eq!(raw, 5);
    for (name, text) in nest_max_shapes() {
        let file = std::fs::read_to_string(dir.join(format!("raw-nest-max-{name}.md"))).expect("the file");
        assert_eq!(file, text, "{name}");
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
        // The deep ones are the pre-pass's (a stack overflow is no panic).
        if md_prepass::assess(&text).is_err() {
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
