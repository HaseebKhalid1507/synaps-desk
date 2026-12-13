//! The render policy on the transcript's Markdown (file-viewer DESIGN §7.2,
//! the P0 gates): raw HTML shows as text, the allowlist's tags as their
//! Markdown; a view is made empty and handed its text after its first
//! layout (the desk's extensions installed); over a cap, or in safe mode, a
//! row is plain text with a line saying why; Render again parses it; a
//! link not opened says so, with Copy link; a `data:` image decodes into
//! the store, an SVG or a bomb never draws; no HTTP client is installed.

use gpui_kit::{AnyWindowHandle, AppContext as _, Entity, Modifiers, TestAppContext, VisualTestContext};
use serde_json::json;

use super::answer_tests::{has, land, open, play};
use super::keys_tests::at_rest;
use super::settle;
use crate::app::AppView;
use crate::render_policy::{self, Plan, Why};
use crate::turns::Kind;

fn idle(cx: &mut TestAppContext) -> (AnyWindowHandle, Entity<AppView>) {
    let (w, view, _events) = open(cx, crate::demo::IDLE_CPU);
    at_rest(cx, w, &view);
    (w, view)
}

/// A reply with `text` lands and plays out: its item id.
fn reply(cx: &mut TestAppContext, w: AnyWindowHandle, view: &Entity<AppView>, text: &str) -> u64 {
    land(cx, w, view, vec![json!({"role": "assistant", "content": [{"type": "text", "text": text}]})]);
    play(cx, w, view);
    view.read_with(cx, |v, _| v.model.lives[v.panes.cur.live].shown().items().last().expect("an item").id)
}

/// Item `id`'s view: what it parsed, and the text it draws.
fn drawn(cx: &mut TestAppContext, view: &Entity<AppView>, id: u64) -> Option<(String, String)> {
    view.read_with(cx, |v, cx| {
        let t = v.panes.cur.texts.borrow().view_of(id)?;
        let r = t.read(cx).rendered_text();
        Some((r.source().to_string(), r.as_str().to_string()))
    })
}

fn plan(cx: &mut TestAppContext, view: &Entity<AppView>, id: u64) -> Option<Plan> {
    view.read_with(cx, |v, _| v.panes.cur.texts.borrow().plan_of(id).cloned())
}

/// One frame, its effects run.
fn frame(cx: &mut TestAppContext, w: AnyWindowHandle) {
    cx.update_window(w, |_, window, cx| window.simulate_next_frame(cx)).expect("the window");
}

fn click(cx: &mut TestAppContext, w: AnyWindowHandle, sel: &'static str) {
    let mut vcx = VisualTestContext::from_window(w, cx);
    let at = vcx.debug_bounds(sel).unwrap_or_else(|| panic!("{sel} drawn")).center();
    vcx.simulate_click(at, Modifiers::none());
    cx.run_until_parked();
    settle(cx, w, 8);
}

const RAW: &str = "<div align=\"center\"><img src=\"https://example.com/x.png\"></div>\n\n\
                   Some <b>bold</b>, a <script>alert(1)</script>, and <div></span><div></span>.";

/// Every raw tag of a reply shows as written; `<b>` is bold (no tag shown).
#[gpui_kit::test]
fn raw_html_in_a_reply_shows_as_text(cx: &mut TestAppContext) {
    let (w, view) = idle(cx);
    let id = reply(cx, w, &view, RAW);
    let (source, text) = drawn(cx, &view, id).expect("its view");
    assert!(source.contains("**bold**"), "{source}");
    for tag in
        ["<div align=\"center\"><img src=\"https://example.com/x.png\"></div>", "<script>alert(1)</script>", "<div></span><div></span>"]
    {
        assert!(text.contains(tag), "{tag} not in {text:?}");
    }
    assert!(text.contains("Some bold,") && !text.contains("<b>"), "{text:?}");
}

/// A view is made empty and laid out once on its own, which installs the
/// desk's extensions (raw HTML off); its text comes after that, in the
/// frame that made it, which draws it: no frame more (the split audit's
/// count, `split_tests`).
#[gpui_kit::test]
fn a_view_gets_its_text_after_its_first_layout(cx: &mut TestAppContext) {
    let (w, view) = idle(cx);
    let id = reply(cx, w, &view, RAW);
    // Made again, as a row far off screen's is when it comes back, in a
    // still window: fed in the frame that made it, nothing else to draw one.
    crate::wakes::start();
    view.update(cx, |v, cx| {
        v.panes.cur.texts.borrow_mut().clear();
        cx.notify();
    });
    frame(cx, w);
    cx.run_until_parked();
    settle(cx, w, 8);
    let notes = crate::wakes::take();
    let find = |n: &str| notes.iter().position(|x| x == n).unwrap_or_else(|| panic!("{n:?} in {notes:?}"));
    let made = notes.iter().find_map(|n| n.strip_prefix(&format!("markdown view {id} made in frame ")).and_then(|f| f.parse::<u64>().ok()));
    let made = made.expect("made");
    // Made in a frame and fed in it, after its first layout (the desk's
    // extensions installed): its text draws in that frame, and the still
    // window draws no frame more for it.
    let (at, fed) =
        (find(&format!("markdown view {id} made in frame {made}")), find(&format!("markdown view {id} fed after frame {made}")));
    assert!(at < fed, "no text before its first layout: {notes:?}");
    let more = format!("transcript frame {} begins", made + 1);
    assert!(!notes.contains(&more), "a frame more for its text: {notes:?}");
    let (source, text) = drawn(cx, &view, id).expect("its view");
    assert!(source.contains("<script>alert(1)</script>"), "{source}");
    assert!(text.contains("<script>alert(1)</script>"), "{text}");
}

/// Streamed text appends to a fed view, through the allowlist.
#[gpui_kit::test]
fn streamed_text_goes_through_the_allowlist(cx: &mut TestAppContext) {
    let (w, view) = idle(cx);
    let id = reply(cx, w, &view, "first<br>");
    let (source, _) = drawn(cx, &view, id).expect("its view");
    assert_eq!(source, "first");
    // The same row, its text grown (as a stream grows it).
    let grown: gpui_kit::SharedString = "first<br>second <kbd>Esc</kbd>".into();
    view.update(cx, |v, cx| {
        let ix = v.panes.cur.disp.iter().position(|d| d.id == id && d.kind == Kind::Prose).expect("its row");
        let item = v.panes.cur.disp[ix].item;
        v.panes.cur.rows[item].text = grown.clone();
        cx.notify();
    });
    settle(cx, w, 8);
    let (source, text) = drawn(cx, &view, id).expect("its view");
    assert_eq!(source, "first\\\nsecond `Esc`");
    assert!(text.contains("second Esc"), "{text:?}");
}

/// Too deep: plain text, the line saying why over it, no view made.
#[gpui_kit::test]
fn a_reply_over_a_cap_is_drawn_as_text(cx: &mut TestAppContext) {
    let (w, view) = idle(cx);
    let deep = format!("{} x", ">".repeat(200));
    let id = reply(cx, w, &view, &deep);
    assert!(matches!(plan(cx, &view, id), Some(Plan::Text(Why::Complex(_)))));
    assert!(has(cx, w, format!("md-as-text {id}")), "the line");
    assert!(drawn(cx, &view, id).is_none(), "no view");
    assert!(!has(cx, w, "md-render-again".into()), "nothing to render again");
}

/// Safe mode: every row's Markdown is text, with Render again; Render
/// again parses them.
#[gpui_kit::test]
fn safe_mode_draws_text_until_render_again(cx: &mut TestAppContext) {
    let (w, view) = idle(cx);
    let id = reply(cx, w, &view, "Some **bold** text");
    assert!(drawn(cx, &view, id).is_some());
    render_policy::safe::set(true);
    view.update(cx, |v, cx| {
        v.panes.cur.texts.borrow_mut().clear();
        cx.notify();
    });
    settle(cx, w, 8);
    assert_eq!(plan(cx, &view, id), Some(Plan::Text(Why::Safe)));
    assert!(has(cx, w, format!("md-as-text {id}")));
    assert!(drawn(cx, &view, id).is_none(), "no view in safe mode");
    click(cx, w, "md-render-again");
    assert!(!render_policy::safe::on());
    settle(cx, w, 8);
    let (source, _) = drawn(cx, &view, id).expect("parsed again");
    assert_eq!(source, "Some **bold** text");
    assert!(!has(cx, w, format!("md-as-text {id}")));
}

/// A link not opened: one line, with Copy link (the whole URL) and Dismiss.
#[gpui_kit::test]
fn a_refused_link_says_so_with_copy_link(cx: &mut TestAppContext) {
    let (w, view) = idle(cx);
    let url = "ms-msdt:/id PCWDiagnostic /skip force";
    view.update(cx, |v, cx| {
        v.link_refused = Some(url.into());
        cx.notify();
    });
    settle(cx, w, 8);
    assert!(has(cx, w, "link-refused".into()));
    click(cx, w, "link-refused-copy");
    assert_eq!(cx.read_from_clipboard().and_then(|c| c.text()).as_deref(), Some(url));
    assert!(!has(cx, w, "link-refused".into()), "gone once copied");
    view.update(cx, |v, cx| {
        v.link_refused = Some("file:///etc/passwd".into());
        cx.notify();
    });
    settle(cx, w, 8);
    click(cx, w, "link-refused-dismiss");
    assert!(!has(cx, w, "link-refused".into()));
}

/// A `data:` PNG in a reply decodes into the window's store; an SVG and a
/// bomb never draw.
#[gpui_kit::test]
fn data_images_decode_into_the_store_and_bombs_fail(cx: &mut TestAppContext) {
    let (w, view) = idle(cx);
    let png = {
        let img = image::RgbaImage::from_pixel(8, 8, image::Rgba([0, 128, 255, 255]));
        let mut out = std::io::Cursor::new(Vec::new());
        img.write_to(&mut out, image::ImageFormat::Png).expect("a png");
        out.into_inner()
    };
    let mut bomb = png.clone();
    bomb[16..20].copy_from_slice(&30000u32.to_be_bytes());
    bomb[20..24].copy_from_slice(&30000u32.to_be_bytes());
    let (good, bad) = (crate::images::b64_encode(&png), crate::images::b64_encode(&bomb));
    let svg = crate::images::b64_encode(b"<svg xmlns='http://www.w3.org/2000/svg'/>");
    let text =
        format!("![dot](data:image/png;base64,{good})\n\n![bomb](data:image/png;base64,{bad})\n\n![svg](data:image/svg+xml;base64,{svg})");
    let _ = reply(cx, w, &view, &text);
    for _ in 0..6 {
        cx.run_until_parked();
        settle(cx, w, 8);
    }
    let hash = |d: &str| synaps_client::transcript::image_hash(d);
    let (ok, bomb, svg) =
        view.read_with(cx, |v, _| (v.pictures.state(hash(&good)), v.pictures.state(hash(&bad)), v.pictures.state(hash(&svg))));
    assert_eq!(ok, (true, false), "the PNG is ready");
    assert_eq!(bomb, (false, true), "the bomb failed");
    assert_eq!(svg, (false, false), "the SVG never asked for");
}

/// No network: the desk installs no HTTP client, so GPUI's
/// `NullHttpClient` (`Application::with_platform`) stays. The policy does
/// not depend on it (no URI is loaded), but nothing replaces it.
#[test]
fn no_http_client_is_installed() {
    let src = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    for e in std::fs::read_dir(&src).expect("src") {
        let p = e.expect("an entry").path();
        if p.extension().is_some_and(|x| x == "rs") && !p.ends_with("md_policy_ui_tests.rs") {
            let text = std::fs::read_to_string(&p).expect("read");
            for word in ["set_http_client", "with_http_client", "HttpClient"] {
                assert!(!text.contains(word), "{}: {word}", p.display());
            }
        }
    }
    let main = std::fs::read_to_string(src.join("main.rs")).expect("main.rs");
    assert!(main.contains("gpui_kit::application()"), "the platform's application, NullHttpClient's");
}
