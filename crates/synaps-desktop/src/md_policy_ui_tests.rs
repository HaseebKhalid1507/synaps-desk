//! The render policy on the transcript's Markdown (file-viewer DESIGN §7.2,
//! the P0 gates): raw HTML shows as text, the allowlist's tags as their
//! Markdown; a view is made empty and handed its text after its first
//! layout (the desk's extensions installed); over a cap, or in safe mode, a
//! row is plain text with a line saying why; Render again parses it; a
//! link not opened says so, with Copy link; a `data:` image decodes into
//! the store, an SVG or a bomb never draws; no HTTP client is installed.
//! Also: a `<`-free view made with its text, and made again when it gains
//! a `<`; a row waiting for its parse at its estimated height; a link
//! answering the left button only; the refused link's line; a picture
//! waking its window; a user message in the user style.

use gpui_kit::{AnyWindowHandle, AppContext as _, Entity, Modifiers, MouseButton, TestAppContext, VisualTestContext, point, px};
use serde_json::json;

use super::answer_tests::{has, land, open, play};
use super::keys_tests::at_rest;
use super::{settle, wait};
use crate::app::AppView;
use crate::md_prepass::Refusal;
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
    let (at, fed) = (find(&format!("markdown view {id} made in frame {made}")), find(&format!("markdown view {id} fed in frame {made}")));
    assert!(at < fed, "no text before its first layout: {notes:?}");
    // What its first parse of the text made, read as it was fed (a source
    // under 4 KiB parses there and then): every tag as text. Parsed with
    // raw HTML on (the kit's defaults, its extensions not yet installed),
    // the script element would be gone from it, whatever a later parse
    // made of it (Shady's P2-4 on #176).
    let first = notes.iter().find_map(|n| n.strip_prefix(&format!("markdown view {id} parsed: "))).expect("its first parse");
    assert!(first.contains("<script>alert(1)</script>"), "{first:?}");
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

/// Row `id`'s text grown to `text`, as a stream grows it (not drawn yet).
fn grow(cx: &mut TestAppContext, view: &Entity<AppView>, id: u64, text: &str) {
    let text: gpui_kit::SharedString = text.to_string().into();
    view.update(cx, |v, cx| {
        let ix = v.panes.cur.disp.iter().position(|d| d.id == id && d.kind == Kind::Prose).expect("its row");
        let item = v.panes.cur.disp[ix].item;
        v.panes.cur.rows[item].text = text;
        cx.notify();
    });
}

/// The text row `id`'s view was handed.
fn handed(cx: &mut TestAppContext, view: &Entity<AppView>, id: u64) -> Option<String> {
    view.read_with(cx, |v, _| v.panes.cur.texts.borrow().kept().find(|&(i, _)| i == id).map(|(_, t)| t.to_string()))
}

/// A reply streamed below a link definition: the kit parses each append
/// from its last block, the definition not in it, and there 60 openers
/// the definition confined nest (Shady's review of #176, round 2,
/// P1-R2-1). The desk measures that parse: the row is text once it is
/// over a cap, its view let go, and stays text while the reply streams on.
#[gpui_kit::test]
fn a_reply_streamed_below_a_definition_is_measured_as_the_kit_parses_it(cx: &mut TestAppContext) {
    let (w, view) = idle(cx);
    let mut text = "[a*]: /u\n\n".to_string() + &"\u{24b6}*\u{200b} ".repeat(60) + "x";
    let id = reply(cx, w, &view, &text);
    assert!(matches!(plan(cx, &view, id), Some(Plan::Render(_))));
    for _ in 0..6 {
        text += &" [a*]".repeat(10);
        grow(cx, &view, id, &text);
        settle(cx, w, 8);
    }
    let refused = |p: Option<Plan>| matches!(p, Some(Plan::Text(Why::Complex(Refusal::Streamed { .. }))));
    assert!(refused(plan(cx, &view, id)), "{:?}", plan(cx, &view, id));
    assert!(matches!(render_policy::plan(&text, false), Plan::Render(_)), "whole, it renders");
    assert!(drawn(cx, &view, id).is_none(), "its view let go");
    assert!(has(cx, w, format!("md-as-text {id}")), "the line");
    text += " and more";
    grow(cx, &view, id, &text);
    settle(cx, w, 8);
    assert!(refused(plan(cx, &view, id)), "still text: {:?}", plan(cx, &view, id));
    assert!(drawn(cx, &view, id).is_none(), "no view made");
}

/// A view still parsing what it was handed is handed nothing more (the kit
/// would parse two appends as one, from where neither was measured); its
/// parse landing hands it the rest.
#[gpui_kit::test]
fn a_view_is_handed_more_once_its_parse_has_landed(cx: &mut TestAppContext) {
    let (w, view) = idle(cx);
    let id = reply(cx, w, &view, "first");
    grow(cx, &view, id, "first second");
    frame(cx, w);
    assert_eq!(handed(cx, &view, id).as_deref(), Some("first second"), "an append, its parse pending");
    assert_eq!(drawn(cx, &view, id).map(|(s, _)| s).as_deref(), Some("first"), "pending");
    grow(cx, &view, id, "first second third");
    frame(cx, w);
    assert_eq!(handed(cx, &view, id).as_deref(), Some("first second"), "held");
    cx.run_until_parked();
    settle(cx, w, 8);
    assert_eq!(handed(cx, &view, id).as_deref(), Some("first second third"), "handed the rest");
    assert_eq!(drawn(cx, &view, id).map(|(s, _)| s).as_deref(), Some("first second third"));
}

/// Plain rows: the agent's prose draws as plain text, with no view and no
/// plan; a user's message is still Markdown.
#[gpui_kit::test]
fn plain_rows_draw_the_agents_prose_with_no_view(cx: &mut TestAppContext) {
    let (w, view) = idle(cx);
    view.update(cx, |v, cx| {
        v.plain_rows = true;
        cx.notify();
    });
    let id = reply(cx, w, &view, "some *prose*");
    assert!(drawn(cx, &view, id).is_none(), "no view");
    assert!(plan(cx, &view, id).is_none(), "no plan");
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

/// A `<`-free source's view is made with its text (no layout of its own:
/// it can hold no raw HTML). When its text gains a `<`, the view is made
/// again with the desk's extensions, and the tag shows as written.
#[gpui_kit::test]
fn a_tagless_view_is_made_again_when_its_text_gains_a_tag(cx: &mut TestAppContext) {
    let (w, view) = idle(cx);
    crate::wakes::start();
    let id = reply(cx, w, &view, "plain words");
    let notes = crate::wakes::take();
    assert!(!notes.iter().any(|n| n.starts_with(&format!("markdown view {id} made"))), "made with its text: {notes:?}");
    let entity = |cx: &mut TestAppContext| {
        view.read_with(cx, |v, _| v.panes.cur.texts.borrow().view_of(id).map(|t| t.entity_id())).expect("its view")
    };
    let before = entity(cx);
    let grown: gpui_kit::SharedString = "plain words <script>alert(1)</script>".into();
    view.update(cx, |v, cx| {
        let ix = v.panes.cur.disp.iter().position(|d| d.id == id && d.kind == Kind::Prose).expect("its row");
        let item = v.panes.cur.disp[ix].item;
        v.panes.cur.rows[item].text = grown.clone();
        cx.notify();
    });
    settle(cx, w, 8);
    assert_ne!(entity(cx), before, "made again");
    let notes = crate::wakes::take();
    assert!(notes.iter().any(|n| n.starts_with(&format!("markdown view {id} made"))), "laid out on its own first: {notes:?}");
    let (source, text) = drawn(cx, &view, id).expect("its view");
    assert_eq!(source, grown.as_ref());
    assert!(text.contains("<script>alert(1)</script>"), "{text:?}");
}

/// A row over what is planned in the frame is drawn as its source, no line
/// over it, while its plan is made off the UI thread; landed, its view is
/// made, and while the view's parse has not landed the row holds its
/// text's estimated height, a line a source line at least, not its empty
/// view's (a user message: its block is the row).
#[gpui_kit::test]
fn a_row_waiting_for_its_parse_holds_its_estimated_height(cx: &mut TestAppContext) {
    let (w, view) = idle(cx);
    let text = (0..240).map(|k| format!("paragraph {k} of the tall message")).collect::<Vec<_>>().join("\n\n");
    assert!(text.len() > 4096, "parsed off the frame");
    land(cx, w, &view, vec![json!({"role": "user", "content": text.clone()})]);
    play(cx, w, &view);
    let id = view.read_with(cx, |v, _| v.model.lives[v.panes.cur.live].shown().items().last().expect("an item").id);
    // Its view gone, as a row far off screen's goes: planned again as it
    // is drawn, off the frame, its source drawn meanwhile.
    view.update(cx, |v, cx| {
        v.panes.cur.texts.borrow_mut().clear();
        cx.notify();
    });
    frame(cx, w);
    assert_eq!(plan(cx, &view, id), Some(Plan::Text(Why::Pending)));
    assert!(drawn(cx, &view, id).is_none(), "no view yet");
    assert!(has(cx, w, format!("md-pending {id}")) && !has(cx, w, format!("md-as-text {id}")), "its source, no line");
    assert!(view.read_with(cx, |v, _| v.panes.cur.texts.borrow().pending()), "a layout to come");
    // Its plan landed: its view made as it is drawn, its parse pending.
    // One task at a time, so the view's parse is not run with the plan.
    for _ in 0..64 {
        if drawn(cx, &view, id).is_some() {
            break;
        }
        if !cx.executor().tick() {
            frame(cx, w);
        }
    }
    let (pending, line) = view.read_with(cx, |v, cx| {
        let pending = v.panes.cur.texts.borrow().view_of(id).is_some_and(|t| t.read(cx).rendered_text().source().is_empty());
        (pending, crate::theme::metrics(cx).body_line)
    });
    assert!(pending, "its parse pending");
    let block = VisualTestContext::from_window(w, cx).debug_bounds(String::leak(format!("user-block {id}"))).expect("its block");
    let (h, lines) = (f32::from(block.size.height), text.lines().count() as f32);
    assert!(h >= lines * line, "its estimate: {h} for {lines} lines of {line}");
    cx.run_until_parked();
    settle(cx, w, 8);
    let (source, _) = drawn(cx, &view, id).expect("its view");
    assert_eq!(source, text, "landed");
}

/// A long reply streamed on draws its view as it was while the append's
/// plan is made off the frame; landed, the view is handed it.
#[gpui_kit::test]
fn a_long_reply_streams_on_its_view_while_its_plan_is_made(cx: &mut TestAppContext) {
    let (w, view) = idle(cx);
    let text = (0..200).map(|k| format!("paragraph {k} of the *long* reply")).collect::<Vec<_>>().join("\n\n");
    assert!(text.len() > render_policy::PLAN_SYNC_MAX);
    let id = reply(cx, w, &view, &text);
    assert_eq!(drawn(cx, &view, id).map(|(s, _)| s), Some(text.clone()), "rendered");
    let grown = format!("{text} and **more**");
    crate::wakes::start();
    grow(cx, &view, id, &grown);
    frame(cx, w);
    let notes = crate::wakes::take();
    let off = format!("markdown plan {id} off the frame, {} bytes", grown.len());
    assert!(notes.contains(&off), "{notes:?}");
    assert_eq!(handed(cx, &view, id), Some(text.clone()), "its view as it was");
    assert_eq!(drawn(cx, &view, id).map(|(s, _)| s), Some(text.clone()));
    assert!(!has(cx, w, format!("md-pending {id}")), "not its source");
    cx.run_until_parked();
    settle(cx, w, 8);
    assert_eq!(handed(cx, &view, id), Some(grown.clone()), "landed: handed it");
    assert_eq!(drawn(cx, &view, id).map(|(s, _)| s), Some(grown));
}

/// A plan landed for a text older than the row's catches the row up by
/// itself (Shady's review of #176, round 4, P2-R4-1). Here the landed
/// text's rewrite is what the view has (an unpaired `<details>` dropped):
/// the view parses nothing and asks no frame, yet the text streamed in
/// while it was made is planned and handed, with no frame but those the
/// window asks for (motion off, no find).
#[gpui_kit::test]
fn a_landed_plan_older_than_its_row_catches_up_by_itself(cx: &mut TestAppContext) {
    let (w, view) = idle(cx);
    super::motion_level(cx, &view, crate::motion::Level::Off);
    settle(cx, w, 8);
    let a = "word ".repeat(1000);
    assert!(a.len() > render_policy::PLAN_SYNC_MAX);
    let id = reply(cx, w, &view, &a);
    assert_eq!(drawn(cx, &view, id).map(|(s, _)| s), Some(a.clone()), "rendered");
    // B's plan goes off the frame; C streams in while it is made, the
    // pending frame drawn (each `grow` draws; nothing runs the job yet).
    let b = format!("{a}<details>");
    crate::wakes::start();
    grow(cx, &view, id, &b);
    let notes = crate::wakes::take();
    assert!(notes.contains(&format!("markdown plan {id} off the frame, {} bytes", b.len())), "{notes:?}");
    let c = format!("{b}VISIBLE TAIL");
    grow(cx, &view, id, &c);
    frame(cx, w);
    assert_eq!(handed(cx, &view, id), Some(a.clone()), "its plan still made");
    // B's plan lands: drawn with B, whose rewrite is the view's text.
    cx.run_until_parked();
    assert_eq!(handed(cx, &view, id), Some(b.clone()), "landed: drawn with the text it was made for");
    assert_eq!(drawn(cx, &view, id).map(|(s, _)| s), Some(a.clone()), "its rewrite: what the view has");
    settle(cx, w, 8);
    assert_eq!(handed(cx, &view, id), Some(c.clone()), "caught up");
    let (source, shown) = drawn(cx, &view, id).expect("its view");
    assert!(source.ends_with("VISIBLE TAIL") && shown.contains("VISIBLE TAIL"), "{:?}", &source[source.len() - 40..]);
}

/// A plan made off the UI thread holds its transcript's rows weakly: a
/// pane let go while it is made is not kept for it (the plan landing finds
/// none, and is dropped).
#[gpui_kit::test]
fn a_plan_made_off_the_frame_holds_its_rows_weakly(cx: &mut TestAppContext) {
    let (w, view) = idle(cx);
    let text = "word ".repeat(1000);
    let id = reply(cx, w, &view, &text);
    let held = |cx: &mut TestAppContext| view.read_with(cx, |v, _| std::rc::Rc::strong_count(&v.panes.cur.texts));
    let before = held(cx);
    let more = format!("{text} more");
    crate::wakes::start();
    grow(cx, &view, id, &more);
    let notes = crate::wakes::take();
    assert!(notes.contains(&format!("markdown plan {id} off the frame, {} bytes", more.len())), "{notes:?}");
    assert_eq!(held(cx), before, "its plan holds no row");
    cx.run_until_parked();
    settle(cx, w, 8);
    assert_eq!(handed(cx, &view, id), Some(more), "landed");
}

/// A link in a reply answers the left button only: a refused one's line
/// comes on a left click, never on a right or middle one.
#[gpui_kit::test]
fn a_link_answers_the_left_button_only(cx: &mut TestAppContext) {
    let (w, view) = idle(cx);
    let url = "file:///etc/passwd";
    let id = reply(cx, w, &view, &format!("[{}]({url})", "a".repeat(40)));
    let (b, line) = view
        .read_with(cx, |v, cx| v.panes.cur.texts.borrow().view_of(id).map(|t| (t.read(cx).bounds(), crate::theme::metrics(cx).body_line)))
        .expect("its view");
    let at = point(b.left() + px(20.), b.top() + px(line / 2.));
    let refused = |cx: &mut TestAppContext| view.read_with(cx, |v, _| v.link_refused.clone());
    for button in [MouseButton::Right, MouseButton::Middle] {
        let mut vcx = VisualTestContext::from_window(w, cx);
        vcx.simulate_mouse_move(at, None, Modifiers::none());
        vcx.simulate_mouse_down(at, button, Modifiers::none());
        vcx.simulate_mouse_up(at, button, Modifiers::none());
        cx.run_until_parked();
        settle(cx, w, 8);
        assert_eq!(refused(cx), None, "{button:?}");
    }
    let mut vcx = VisualTestContext::from_window(w, cx);
    vcx.simulate_click(at, Modifiers::none());
    cx.run_until_parked();
    settle(cx, w, 8);
    assert_eq!(refused(cx).as_deref(), Some(url), "the left button");
}

/// The refused link's line shows the URL as written, its controls
/// dropped, an ellipsis when anything was: what it shows is that long
/// (the Copy link button after it moves by as many characters).
#[gpui_kit::test]
fn a_refused_links_line_shows_what_it_dropped(cx: &mut TestAppContext) {
    let (w, view) = idle(cx);
    let mut at = |url: &str| -> f32 {
        view.update(cx, |v, cx| {
            v.link_refused = Some(url.into());
            cx.notify();
        });
        settle(cx, w, 8);
        let mut vcx = VisualTestContext::from_window(w, cx);
        let line = vcx.debug_bounds("link-refused").expect("the line");
        let copy = vcx.debug_bounds("link-refused-copy").expect("Copy link");
        f32::from(copy.left() - line.left())
    };
    let (six, ten, control) = (at("x:aaaa"), at("x:aaaaaaaa"), at("x:aaaa\u{7}"));
    let ch = (ten - six) / 4.;
    assert!(ch > 1., "a character a character: {six} {ten}");
    // Laid out to whole pixels: within half a character.
    assert!((control - (six + ch)).abs() < ch / 2., "the control dropped, an ellipsis for it: {six} {control}, {ch} a character");
}

/// A picture drawn in a still window wakes it: the frame it draws asks
/// the window's store, which decodes it.
#[gpui_kit::test]
fn a_picture_drawn_wakes_its_window(cx: &mut TestAppContext) {
    let (w, view) = idle(cx);
    // Past the caret's blink: still.
    for _ in 0..30 {
        wait(cx, w, &view, 500);
    }
    let f0 = view.read_with(cx, |v, _| v.fx.frames());
    wait(cx, w, &view, 500);
    assert_eq!(view.read_with(cx, |v, _| v.fx.frames()), f0, "still");
    let png = {
        let img = image::RgbaImage::from_pixel(4, 4, image::Rgba([0, 128, 255, 255]));
        let mut out = std::io::Cursor::new(Vec::new());
        img.write_to(&mut out, image::ImageFormat::Png).expect("a png");
        out.into_inner()
    };
    let data = crate::images::b64_encode(&png);
    let hash = synaps_client::transcript::image_hash(&data);
    let uri = gpui_kit::SharedUri::from(format!("data:image/png;base64,{data}"));
    // As a view's resolver asks, laid out.
    view.read_with(cx, |v, _| {
        let _ = v.pictures.resolve(&uri);
    });
    settle(cx, w, 8);
    assert!(view.read_with(cx, |v, _| v.fx.frames()) > f0, "woken");
    for _ in 0..4 {
        cx.run_until_parked();
        settle(cx, w, 8);
    }
    let held = view.update(cx, |v, _| v.images.borrow_mut().thumb(hash, render_policy::PICTURE_BOX).0.is_some());
    assert!(held, "asked for and decoded");
}

/// A user message's Markdown is drawn in the user surface's style, a
/// reply's in the transcript's: each's struck text has its line in its
/// style's text colour.
#[gpui_kit::test]
fn a_user_messages_markdown_has_the_user_style(cx: &mut TestAppContext) {
    let (w, view) = idle(cx);
    land(cx, w, &view, vec![json!({"role": "user", "content": "some ~~struck~~ words"})]);
    play(cx, w, &view);
    let user = view.read_with(cx, |v, _| v.model.lives[v.panes.cur.live].shown().items().last().expect("an item").id);
    let reply = reply(cx, w, &view, "more ~~struck~~ words");
    settle(cx, w, 8);
    let p = view.read_with(cx, |_, cx| crate::theme::palette(cx));
    assert_ne!(p.ink, p.prose, "the two text colours differ");
    // The lines (underlines, strikethroughs) painted inside row `id`'s view.
    let lines = |cx: &mut TestAppContext, id: u64| {
        let b = view.read_with(cx, |v, cx| v.panes.cur.texts.borrow().view_of(id).map(|t| t.read(cx).bounds())).expect("its view");
        cx.update_window(w, |_, window, _| {
            let s = window.scale_factor();
            let (top, bottom) = (f32::from(b.top()), f32::from(b.bottom()));
            window
                .painted_underlines()
                .into_iter()
                .filter(|u| (top..=bottom).contains(&(u.bounds.origin.y.0 / s)))
                .map(|u| u.color)
                .collect::<Vec<_>>()
        })
        .expect("the window")
    };
    assert_eq!(lines(cx, user), [p.ink], "the user's");
    assert_eq!(lines(cx, reply), [p.prose], "the reply's");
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

/// A long reply's parses each hold one of the window's turns at a long
/// parse (Shady's review of #179, P0's follow-up): its plan off the frame
/// until it has run, then its view's parse of what it was handed until
/// that lands; at rest, none. A view let go while it parses (a new
/// transcript) is kept, its turn held, until its parse lands: the kit's
/// parse runs on regardless.
#[gpui_kit::test]
fn a_long_replys_parses_hold_a_turn_until_they_land(cx: &mut TestAppContext) {
    let (w, view) = idle(cx);
    let text = "word ".repeat(1000);
    let id = reply(cx, w, &view, &text);
    let turns = view.read_with(cx, |v, _| v.md_turns.clone());
    assert_eq!(drawn(cx, &view, id).map(|(s, _)| s), Some(text.clone()), "rendered");
    assert_eq!(turns.taken(), 0, "none at rest");
    assert!(turns.peak() >= 1, "its plan and its view's parse took one");
    let more = format!("{text} and *more*");
    grow(cx, &view, id, &more);
    assert_eq!(turns.taken(), 1, "its plan's, while it is made");
    assert_eq!(drawn(cx, &view, id).map(|(s, _)| s), Some(text.clone()), "its view as it was, while its plan is made");
    // Its plan lands and its view is handed the text (one task at a time).
    for _ in 0..200 {
        if handed(cx, &view, id).as_deref() == Some(more.as_str()) || !cx.executor().tick() {
            break;
        }
    }
    assert_eq!(handed(cx, &view, id).as_deref(), Some(more.as_str()), "handed");
    let parsing = view.read_with(cx, |v, _| v.panes.cur.texts.borrow().view_of(id)).expect("its view");
    let source = |cx: &mut TestAppContext| parsing.read_with(cx, |s, _| s.rendered_text().source().len());
    assert_ne!(source(cx), more.len(), "its parse not landed");
    assert_eq!(turns.taken(), 1, "its view's parse's");
    // Drawn again, nothing new: the same view, handed nothing.
    view.update(cx, |_, cx| cx.notify());
    frame(cx, w);
    let now = view.read_with(cx, |v, _| v.panes.cur.texts.borrow().view_of(id)).expect("its view");
    assert!(now == parsing, "the same view");
    drop(now);
    let owner = parsing.downgrade();
    drop(parsing);
    // A new transcript lets its view go: kept, its turn held.
    view.update(cx, |v, cx| {
        v.panes.cur.texts.borrow_mut().clear();
        cx.notify();
    });
    frame(cx, w);
    let lent = |cx: &mut TestAppContext| view.read_with(cx, |v, _| v.md_lent.borrow().len());
    assert!(owner.upgrade().is_some(), "kept while it parses");
    assert_eq!(lent(cx), 1, "its turn held while it parses");
    cx.run_until_parked();
    settle(cx, w, 8);
    assert_eq!((lent(cx), turns.taken()), (0, 0), "given back as it landed; none at rest");
    assert!(owner.upgrade().is_none(), "let go once it landed");
    assert_eq!(drawn(cx, &view, id).map(|(s, _)| s), Some(more), "the row made again");
}

/// A reply whose parse would hold too much (its words: P0's follow-up) is
/// plain text, the line saying it is too large, and never reaches a
/// parser: no view is made for it.
#[gpui_kit::test]
fn a_reply_too_large_to_parse_is_drawn_as_text(cx: &mut TestAppContext) {
    let (w, view) = idle(cx);
    let text = "a ".repeat(50_000);
    crate::wakes::start();
    let id = reply(cx, w, &view, &text);
    let notes = crate::wakes::take();
    assert!(matches!(plan(cx, &view, id), Some(Plan::Text(Why::Complex(Refusal::Scratch(_))))), "{:?}", plan(cx, &view, id));
    assert!(has(cx, w, format!("md-as-text {id}")), "the line");
    assert!(drawn(cx, &view, id).is_none(), "no view");
    assert!(!notes.iter().any(|n| n.starts_with(&format!("markdown view {id} made"))), "{notes:?}");
}

/// A row rewritten while its view parses a long source it was lent a turn
/// for: that view is handed nothing more (the kit would parse the two as
/// one, and its turn never see what it covers land); a new view draws the
/// rewrite, and the old one is kept, its turn held, until its parse lands.
#[gpui_kit::test]
fn a_view_parsing_is_handed_nothing_more(cx: &mut TestAppContext) {
    let (w, view) = idle(cx);
    let text = "word ".repeat(1000);
    let id = reply(cx, w, &view, &text);
    let turns = view.read_with(cx, |v, _| v.md_turns.clone());
    let more = format!("{text} and *more*");
    grow(cx, &view, id, &more);
    for _ in 0..200 {
        if handed(cx, &view, id).as_deref() == Some(more.as_str()) || !cx.executor().tick() {
            break;
        }
    }
    let parsing = view.read_with(cx, |v, _| v.panes.cur.texts.borrow().view_of(id)).expect("its view");
    assert_ne!(parsing.read_with(cx, |s, _| s.rendered_text().source().len()), more.len(), "its parse not landed");
    assert_eq!(turns.taken(), 1, "its view's parse's");
    let rewrite = "A *rewrite*.";
    grow(cx, &view, id, rewrite);
    frame(cx, w);
    let now = view.read_with(cx, |v, _| v.panes.cur.texts.borrow().view_of(id)).expect("its view");
    assert!(now != parsing, "a new view for the rewrite");
    assert_eq!(now.read_with(cx, |s, _| s.rendered_text().source().to_string()), rewrite);
    let lent = |cx: &mut TestAppContext| view.read_with(cx, |v, _| v.md_lent.borrow().len());
    assert_eq!((lent(cx), turns.taken()), (1, 1), "the old view's turn held while it parses");
    let owner = parsing.downgrade();
    drop((parsing, now));
    cx.run_until_parked();
    settle(cx, w, 8);
    assert_eq!((lent(cx), turns.taken()), (0, 0), "given back as it landed");
    assert!(owner.upgrade().is_none(), "let go once it landed");
    assert_eq!(drawn(cx, &view, id).map(|(s, _)| s).as_deref(), Some(rewrite));
}

/// A long rewrite's plan is made off the frame: meanwhile the row draws
/// its new source (its plan pending), not its old view.
#[gpui_kit::test]
fn a_long_rewrite_draws_its_source_while_its_plan_is_made(cx: &mut TestAppContext) {
    let (w, view) = idle(cx);
    let id = reply(cx, w, &view, &"word ".repeat(1000));
    let other = "other ".repeat(1000);
    crate::wakes::start();
    grow(cx, &view, id, &other);
    let notes = crate::wakes::take();
    assert!(notes.contains(&format!("markdown plan {id} off the frame, {} bytes", other.len())), "{notes:?}");
    assert!(matches!(plan(cx, &view, id), Some(Plan::Text(Why::Pending))), "{:?}", plan(cx, &view, id));
    assert!(drawn(cx, &view, id).is_none(), "its source, no view");
    cx.run_until_parked();
    settle(cx, w, 8);
    assert_eq!(drawn(cx, &view, id).map(|(s, _)| s), Some(other));
}

/// Only a view lent a turn is handed nothing more: another row's view is
/// handed its append while that one parses.
#[gpui_kit::test]
fn a_view_is_handed_its_append_while_another_parses(cx: &mut TestAppContext) {
    let (w, view) = idle(cx);
    // One line high, so both rows are drawn.
    let text = format!("```\n{}\n```", "x".repeat(5000));
    let a = reply(cx, w, &view, &text);
    let short = "A *short* reply.";
    let b = reply(cx, w, &view, short);
    let view_of = |cx: &mut TestAppContext, id: u64| view.read_with(cx, |v, _| v.panes.cur.texts.borrow().view_of(id));
    let was = view_of(cx, b).expect("b's view");
    let more = format!("{text}\n\nand *more*");
    grow(cx, &view, a, &more);
    for _ in 0..200 {
        if handed(cx, &view, a).as_deref() == Some(more.as_str()) || !cx.executor().tick() {
            break;
        }
    }
    let parsing = view_of(cx, a).expect("a's view");
    assert_ne!(parsing.read_with(cx, |s, _| s.rendered_text().source().len()), more.len(), "a's parse not landed");
    assert_eq!(view.read_with(cx, |v, _| v.md_lent.borrow().len()), 1, "a's view lent a turn");
    let longer = format!("{short} And *more*.");
    grow(cx, &view, b, &longer);
    frame(cx, w);
    assert_eq!(handed(cx, &view, b).as_deref(), Some(longer.as_str()), "b handed its append");
    assert!(view_of(cx, b).expect("b's view") == was, "b's own view");
}

/// The window's turns all taken, a long row waits: grown, as it was (its
/// view); rewritten, as its source. A turn given back as a plan lands asks
/// the frame it waits for: both rows planned and handed with no frame but
/// those asked (motion off).
#[gpui_kit::test]
fn a_plan_landing_wakes_a_row_waiting_for_a_turn(cx: &mut TestAppContext) {
    let (w, view) = idle(cx);
    super::motion_level(cx, &view, crate::motion::Level::Off);
    view.update(cx, |v, _| v.md_turns = render_policy::Turns::with(1));
    settle(cx, w, 8);
    // A few lines high (its links' text), so both rows are drawn.
    let text = "[a](https://example.com/a) ".repeat(200);
    let a = reply(cx, w, &view, &text);
    let b = reply(cx, w, &view, &text);
    let turns = view.read_with(cx, |v, _| v.md_turns.clone());
    let (more_a, more_b) = (format!("{text}\n\nand *a*"), format!("{text}\n\nand *b*"));
    grow(cx, &view, a, &more_a);
    grow(cx, &view, b, &more_b);
    assert_eq!(turns.taken(), 1, "a's plan's; b waits");
    assert_eq!(handed(cx, &view, b), Some(text.clone()), "b as it was");
    assert!(drawn(cx, &view, b).is_some() && !has(cx, w, format!("md-pending {b}")), "b's view");
    // Rewritten, its source; grown again, its view (its source is tall:
    // drawn no longer than this, so a stays in view).
    grow(cx, &view, b, &"other ".repeat(1000));
    assert!(has(cx, w, format!("md-pending {b}")), "b rewritten: its source");
    grow(cx, &view, b, &more_b);
    assert!(!has(cx, w, format!("md-pending {b}")), "b grown: its view again");
    cx.run_until_parked();
    assert_eq!((handed(cx, &view, a), handed(cx, &view, b)), (Some(more_a), Some(more_b)), "each handed as a turn came back");
    assert_eq!((turns.taken(), turns.peak()), (0, 1));
}

/// A view let go while it parses (a new transcript: its row made again,
/// no turn free) gives its turn back as its parse lands, not before (its
/// other changes keep it), and that asks the frame its row waits for: the
/// view is no row's, so its landing asks none itself (motion off).
#[gpui_kit::test]
fn a_view_let_go_wakes_its_row_as_its_parse_lands(cx: &mut TestAppContext) {
    let (w, view) = idle(cx);
    super::motion_level(cx, &view, crate::motion::Level::Off);
    view.update(cx, |v, _| v.md_turns = render_policy::Turns::with(1));
    settle(cx, w, 8);
    let text = "word ".repeat(1000);
    let id = reply(cx, w, &view, &text);
    let turns = view.read_with(cx, |v, _| v.md_turns.clone());
    let more = format!("{text} and *more*");
    grow(cx, &view, id, &more);
    for _ in 0..200 {
        if handed(cx, &view, id).as_deref() == Some(more.as_str()) || !cx.executor().tick() {
            break;
        }
    }
    let parsing = view.read_with(cx, |v, _| v.panes.cur.texts.borrow().view_of(id)).expect("its view");
    assert_ne!(parsing.read_with(cx, |s, _| s.rendered_text().source().len()), more.len(), "its parse not landed");
    let lent = |cx: &mut TestAppContext| view.read_with(cx, |v, _| v.md_lent.borrow().len());
    assert_eq!((lent(cx), turns.taken()), (1, 1), "its view's parse's");
    // A new transcript: its row made again waits, no turn free.
    view.update(cx, |v, cx| {
        v.panes.cur.texts.borrow_mut().clear();
        cx.notify();
    });
    frame(cx, w);
    assert_eq!(handed(cx, &view, id), None, "its row waits");
    // Its view changes before its parse lands: its turn held.
    parsing.update(cx, |_, cx| cx.notify());
    assert_eq!((lent(cx), turns.taken()), (1, 1), "held until it lands");
    drop(parsing);
    cx.run_until_parked();
    assert_eq!(handed(cx, &view, id).as_deref(), Some(more.as_str()), "woken as the turn came back");
    assert_eq!(lent(cx), 0);
}

/// A long row's rewrite as long as what its view has (`<i>` unpaired,
/// then paired: `*…*`) is a parse the kit makes, so its turn is held until
/// that lands, not given back as it is handed (Shady's review of #181,
/// R181-02). A row waiting meanwhile starts only then; the view's other
/// changes, and a new transcript, keep the turn and the view (motion off,
/// one turn).
#[gpui_kit::test]
fn a_rewrite_as_long_as_its_views_text_holds_its_turn_until_it_lands(cx: &mut TestAppContext) {
    let (w, view) = idle(cx);
    super::motion_level(cx, &view, crate::motion::Level::Off);
    view.update(cx, |v, _| v.md_turns = render_policy::Turns::with(1));
    settle(cx, w, 8);
    // A few lines high (its links' text), so both rows are drawn.
    let links = "[a](https://example.com/a) ".repeat(200);
    let old = format!("<i>{}", links.trim_end());
    let next = format!("{old}x</i>");
    let source = |t: &str| render_policy::plan(t, false).source(t).to_string();
    assert_eq!(source(&old), old, "unpaired: as written");
    let rewritten = source(&next);
    assert!(rewritten.len() == old.len() && rewritten != old, "paired: another text, as long");
    let a = reply(cx, w, &view, &old);
    let b = reply(cx, w, &view, &links);
    cx.run_until_parked();
    settle(cx, w, 8);
    let turns = view.read_with(cx, |v, _| v.md_turns.clone());
    let lent = |cx: &mut TestAppContext| view.read_with(cx, |v, _| v.md_lent.borrow().len());
    let view_of = |cx: &mut TestAppContext, id| view.read_with(cx, |v, _| v.panes.cur.texts.borrow().view_of(id)).expect("its view");
    let has_text =
        |cx: &mut TestAppContext, v: &Entity<gpui_kit::base::TextViewState>| v.read_with(cx, |s, _| s.rendered_text().source().to_string());
    let parsing = view_of(cx, a);
    assert_eq!((has_text(cx, &parsing), turns.taken()), (old.clone(), 0), "landed");
    grow(cx, &view, a, &next);
    for _ in 0..200 {
        if handed(cx, &view, a).as_deref() == Some(next.as_str()) || !cx.executor().tick() {
            break;
        }
    }
    assert_eq!(handed(cx, &view, a).as_deref(), Some(next.as_str()), "handed its rewrite");
    assert!(view_of(cx, a) == parsing, "the same view");
    assert_eq!(has_text(cx, &parsing), old, "its parse not landed");
    assert_eq!((lent(cx), turns.taken()), (1, 1), "its turn held while it parses");
    // A row grown meanwhile waits as it was.
    let more_b = format!("{links}\n\nand *b*");
    grow(cx, &view, b, &more_b);
    frame(cx, w);
    assert_eq!(handed(cx, &view, b).as_deref(), Some(links.as_str()), "b waits");
    // Its view's other changes keep the turn.
    parsing.update(cx, |_, cx| cx.notify());
    frame(cx, w);
    assert_eq!((lent(cx), turns.taken()), (1, 1), "held while it parses");
    // A new transcript: the view kept, its turn held, until it lands.
    view.update(cx, |v, cx| {
        v.panes.cur.texts.borrow_mut().clear();
        cx.notify();
    });
    frame(cx, w);
    assert_eq!((lent(cx), turns.taken()), (1, 1), "held until it lands");
    let owner = parsing.downgrade();
    drop(parsing);
    cx.run_until_parked();
    assert_eq!(handed(cx, &view, b).as_deref(), Some(more_b.as_str()), "b woken as the turn came back");
    assert_eq!((lent(cx), turns.taken(), turns.peak()), (0, 0, 1));
    assert!(owner.upgrade().is_none(), "let go once it landed");
}
