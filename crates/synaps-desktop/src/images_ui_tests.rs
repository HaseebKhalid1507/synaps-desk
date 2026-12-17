//! Images in the transcript, in the window ([`crate::images`]): a read's
//! image under its card and a user's under its message, at their aspect
//! inside the column and 320 px; a read's placeholder its size until its
//! round's history lands; what the daemon retired drawn from what this
//! desk kept, else one line; what can't be drawn one line, never decoded;
//! only what is drawn is decoded, and nothing runs at rest; a click opens
//! the image tab, a middle click a tab of its own, and the viewer's whole
//! image goes with its tab.
//!
//! The demo's [`crate::demo::IMAGES`] session has a screenshot the user
//! attached, a read, a strip of two, and one retired before it was seen.
//! The helpers are `ui_tests`' own, from [`super`] (`test_kit`), and
//! `answer_tests`' (live events, a round's history).

use std::collections::HashSet;

use gpui_kit::{
    AnyWindowHandle, AppContext as _, Bounds, Entity, ListOffset, Modifiers, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent,
    Pixels, PlatformInput, ScrollDelta, ScrollEvent, ScrollSource, TestAppContext, TouchPhase, VisualTestContext, px,
};
use serde_json::{Value, json};

use super::answer_tests::{attachment, heard, land, llm, play};
use super::{open_at, settle};
use crate::app::AppView;
use crate::demo::{IMAGES, image_block, picture, read_image};
use crate::images::{self, MAX_H};
use crate::tabs::Kind;

type Window = (AnyWindowHandle, Entity<AppView>, async_channel::Receiver<synaps_client::Event>);

/// The demo's window, `h` px tall, showing its session `id` (no client:
/// nothing is sent).
pub(super) fn open(cx: &mut TestAppContext, id: &str, h: f32) -> Window {
    let (w, view, events) = open_at(cx, (1440., h), crate::theme::Panels::default().text_size);
    view.update(cx, |v, cx| {
        v.client = None;
        let open = crate::app::Open::Attach { session_id: id.into(), fallback: None, open: false };
        v.open_tab(open, crate::tabs::Place::Current);
        cx.notify();
    });
    cx.run_until_parked();
    settle(cx, w, 8);
    decoded(cx, w, &view);
    (w, view, events)
}

/// Until no decode is under way (each landing draws the frame that asks
/// for the next).
pub(super) fn decoded(cx: &mut TestAppContext, w: AnyWindowHandle, view: &Entity<AppView>) {
    for _ in 0..40 {
        cx.run_until_parked();
        settle(cx, w, 8);
        if view.read_with(cx, |v, _| v.images.borrow().sizes().3) == 0 {
            return;
        }
    }
    panic!("decodes still under way");
}

pub(super) fn bounds(cx: &mut TestAppContext, w: AnyWindowHandle, sel: String) -> Option<Bounds<Pixels>> {
    VisualTestContext::from_window(w, cx).debug_bounds(String::leak(sel))
}

fn size(b: Bounds<Pixels>) -> (f32, f32) {
    (f32::from(b.size.width), f32::from(b.size.height))
}

/// The room an image has across under a tool card and in a user message.
fn rooms(cx: &mut TestAppContext, view: &Entity<AppView>) -> (f32, f32) {
    view.read_with(cx, |v, cx| {
        let m = crate::theme::metrics(cx);
        let g = crate::cards::Geo::of(&m);
        let col = v.panes.cur.layout.column;
        (col - 2. * (g.edge + g.inset) - 2. * g.pad, col - 2. * m.pad_x)
    })
}

/// Decodes asked, decoded images kept.
fn counts(cx: &mut TestAppContext, view: &Entity<AppView>) -> (u64, usize) {
    view.read_with(cx, |v, _| (v.images.borrow().asked, v.images.borrow().thumbs()))
}

fn press(cx: &mut TestAppContext, w: AnyWindowHandle, sel: String, button: MouseButton, modifiers: Modifiers) {
    let position = bounds(cx, w, sel.clone()).unwrap_or_else(|| panic!("{sel} drawn")).center();
    let mut vcx = VisualTestContext::from_window(w, cx);
    vcx.simulate_event(MouseMoveEvent { position, pressed_button: None, modifiers });
    vcx.simulate_event(MouseDownEvent { button, position, modifiers, click_count: 1, first_mouse: false });
    vcx.simulate_event(MouseUpEvent { button, position, modifiers, click_count: 1 });
    vcx.run_until_parked();
    settle(cx, w, 8);
}

/// The key of the user's image in [`IMAGES`] (no journal in the demo's
/// header: its session's id; its message's place and words).
pub(super) fn user_key() -> String {
    let words = "The dashboard's cards overlap at this width. Screenshot attached.";
    format!("{IMAGES}@0:{:08x}#0", synaps_client::transcript::image_hash(words) as u32)
}

#[gpui_kit::test]
fn each_image_draws_at_its_aspect_under_its_card_or_message(cx: &mut TestAppContext) {
    let (w, view, _e) = open(cx, IMAGES, 2400.);
    let (tool, user) = rooms(cx, &view);
    let b = bounds(cx, w, "image toolu_i1#0".into()).expect("the read's image, drawn");
    assert_eq!(size(b), images::fit((1280, 720), tool, MAX_H), "at its aspect, 320 px tall");
    assert_eq!(size(b).1, MAX_H);
    let row_id = tool_row_id(cx, &view, "toolu_i1");
    let row = bounds(cx, w, format!("tool-row {row_id}")).expect("its card's row");
    assert!(b.top() >= row.bottom(), "under its card's row");
    let u = bounds(cx, w, format!("image {}", user_key())).expect("the user's screenshot, drawn");
    assert_eq!(size(u), images::fit((960, 600), user, MAX_H));
    // The strip: both of the result's, side by side, one height.
    let (a, c) = (bounds(cx, w, "image toolu_i2#0".into()).unwrap(), bounds(cx, w, "image toolu_i2#1".into()).unwrap());
    let strip = images::strip(&[(760, 900), (1280, 800)], tool, MAX_H);
    assert_eq!((size(a), size(c)), (strip[0], strip[1]));
    assert_eq!((a.top(), a.size.height), (c.top(), c.size.height), "one strip");
    assert!(c.left() > a.right(), "side by side");
    // Named by its path, else its tool (never its arguments), else attached.
    let names: Vec<(String, String)> = view.read_with(cx, |v, _| {
        v.panes
            .cur
            .rows
            .iter()
            .flat_map(|r| r.images.as_deref().unwrap_or_default())
            .map(|s| (s.key.to_string(), s.name.to_string()))
            .collect()
    });
    let name = |key: &str| names.iter().find(|(k, _)| k == key).map(|(_, n)| n.clone()).unwrap_or_default();
    assert!(name("toolu_i1#0").ends_with("/docs/shots/dashboard-ref.png"), "{names:?}");
    assert_eq!((name("toolu_i2#0"), name("toolu_i2#1"), name(&user_key())), ("screenshot".into(), "screenshot".into(), "attached".into()));
    // Retired before this desk saw it: one line, no frame.
    assert!(bounds(cx, w, "image-line toolu_i3#0".into()).is_some());
    assert!(bounds(cx, w, "image toolu_i3#0".into()).is_none() && bounds(cx, w, "image-wait toolu_i3#0".into()).is_none());
    // Each decoded once, to the box it is drawn in (device px), never bigger.
    assert_eq!(counts(cx, &view), (4, 4));
    view.read_with(cx, |v, _| {
        let mut s = v.images.borrow_mut();
        let hash = |key: &str| {
            let items = v.model.lives[v.panes.cur.live].transcript.items();
            items.iter().flat_map(|i| i.images.as_deref().unwrap_or_default()).find(|b| &*b.key == key).and_then(|b| match &b.source {
                synaps_client::transcript::ImageSource::Base64 { hash, .. } => Some(*hash),
                _ => None,
            })
        };
        let shown = images::fit((1280, 720), tool, MAX_H);
        let (img, want) = s.thumb(hash("toolu_i1#0").expect("its source"), images::Store::box_for(shown, v.scale));
        assert!(!want, "kept at its box");
        let px = img.expect("decoded").size(0);
        assert_eq!(px.height.0 as f32, (shown.1 * v.scale).ceil(), "its height in device px");
        assert!((px.width.0 as f32 - shown.0 * v.scale).abs() <= 1., "its width in device px: {px:?}");
    });
    // At rest (the session's arrival played out): no frame asks for
    // another, nothing decodes.
    play(cx, w, &view);
    assert_eq!(settle(cx, w, 8), 0, "nothing runs at rest");
    assert_eq!(counts(cx, &view).0, 4);
}

fn tool_row_id(cx: &mut TestAppContext, view: &Entity<AppView>, call: &str) -> u64 {
    view.read_with(cx, |v, _| {
        v.model.lives[v.panes.cur.live]
            .transcript
            .items()
            .iter()
            .find(|i| i.tool.as_ref().is_some_and(|t| t.tool_id == call))
            .map(|i| i.id)
            .expect("the call")
    })
}

#[gpui_kit::test]
fn a_read_holds_its_place_until_its_round_lands(cx: &mut TestAppContext) {
    let (w, view, _e) = open(cx, IMAGES, 2400.);
    let asked = counts(cx, &view).0;
    let path = "/home/you/work/relay-gateway/docs/shots/live.png";
    let png = picture(400, 300, 2);
    let (call, result) = read_image("toolu_live", path, 400, 300, &png);
    let summary = result["content"][0]["text"].as_str().unwrap().to_string();
    heard(
        cx,
        w,
        &view,
        vec![
            json!({"ev": "turn_started", "turn_baseline": 40, "trigger": "user", "user_text": "and this one"}),
            llm(json!({"kind": "llm", "llm": "response_start"})),
            llm(json!({"kind": "llm", "llm": "tool_use_start", "tool_name": "read", "tool_id": "toolu_live"})),
            llm(json!({"kind": "llm", "llm": "tool_use", "tool_name": "read", "tool_id": "toolu_live", "input": {"path": path}})),
            llm(json!({"kind": "llm", "llm": "tool_result", "tool_id": "toolu_live", "result": summary})),
        ],
    );
    // Its summary says its size: a quiet placeholder that tall, nothing to decode yet.
    let wait = bounds(cx, w, "image-wait toolu_live#0".into()).expect("its placeholder");
    assert_eq!(size(wait), (400., 300.), "its size from the read's summary");
    assert!(bounds(cx, w, "image toolu_live#0".into()).is_none());
    assert_eq!(counts(cx, &view).0, asked, "no bytes, no decode");
    // The round's history: the image, by its call's id, in the same place.
    land(
        cx,
        w,
        &view,
        vec![
            json!({"role": "user", "content": "and this one"}),
            json!({"role": "assistant", "content": [call]}),
            json!({"role": "user", "content": [result]}),
        ],
    );
    decoded(cx, w, &view);
    let drawn = bounds(cx, w, "image toolu_live#0".into()).expect("the image, filled in");
    assert_eq!(drawn, wait, "where its placeholder was, as big: nothing moved");
    assert_eq!(counts(cx, &view).0, asked + 1, "decoded once");
}

#[gpui_kit::test]
fn a_retired_image_stays_as_this_desk_saw_it(cx: &mut TestAppContext) {
    let (w, view, _e) = open(cx, IMAGES, 2400.);
    let before = (bounds(cx, w, "image toolu_i1#0".into()).unwrap(), bounds(cx, w, format!("image {}", user_key())).unwrap());
    let asked = counts(cx, &view).0;
    // The daemon retires both: their places, its words.
    let omitted = json!({"type": "text", "text": "[Image omitted from this request by history retention. Re-read the file if needed.]"});
    let mut msgs = crate::demo::images_history();
    msgs[0]["content"][0] = omitted.clone();
    msgs[2]["content"][0]["content"][1] = omitted;
    let (seq, sid) = attachment(cx, &view);
    view.update(cx, |v, cx| {
        let update = synaps_client::HistoryUpdate::Replace { messages: msgs };
        v.apply_batch(vec![synaps_client::Event::History { attach_seq: seq, session_id: sid, seq: 0, update, hashed: None }], cx);
    });
    cx.run_until_parked();
    settle(cx, w, 8);
    decoded(cx, w, &view);
    let after = (bounds(cx, w, "image toolu_i1#0".into()), bounds(cx, w, format!("image {}", user_key())));
    assert_eq!(after, (Some(before.0), Some(before.1)), "drawn as before, from what this desk kept");
    assert!(bounds(cx, w, "image-line toolu_i1#0".into()).is_none());
    assert_eq!(counts(cx, &view).0, asked, "kept decoded: nothing decoded again");
}

#[gpui_kit::test]
fn what_cannot_be_drawn_is_one_line_and_never_decoded(cx: &mut TestAppContext) {
    let (w, view, _e) = open(cx, IMAGES, 2400.);
    let asked = counts(cx, &view).0;
    let mut broken = picture(64, 48, 1);
    broken.truncate(broken.len() / 2);
    let mut huge = b"\x89PNG\r\n\x1a\n\0\0\0\x0dIHDR".to_vec();
    huge.extend(9000u32.to_be_bytes());
    huge.extend(9000u32.to_be_bytes());
    huge.extend([8, 6, 0, 0, 0, 0, 0, 0, 0]);
    let b64 = |d: &[u8]| images::b64_encode(d);
    let img = |data: String| json!({"type": "image", "source": {"type": "base64", "media_type": "image/png", "data": data}});
    let results: Vec<(&str, Value)> = vec![
        ("bad_b64", img("@@ not base64 @@".into())),
        ("bad_kind", img(b64(b"BM6\0\0\0 a bitmap, or anything else"))),
        ("bad_huge", img(b64(&huge))),
        ("bad_url", json!({"type": "image", "source": {"type": "url", "url": "https://example.com/x.png"}})),
        ("bad_body", img(b64(&broken))),
        ("bad_file", json!({"type": "image", "source": {"type": "file", "file_id": "f_1"}})),
        ("bad_none", json!({"type": "image", "source": {"type": "base64", "media_type": "image/png"}})),
    ];
    let mut msgs = vec![json!({"role": "user", "content": "what are these"})];
    for (id, block) in &results {
        msgs.push(json!({"role": "assistant", "content": [{"type": "text", "text": format!("Trying {id}.")},
            {"type": "tool_use", "id": id, "name": "screenshot", "input": {"name": id}}]}));
        msgs.push(json!({"role": "user", "content": [{"type": "tool_result", "tool_use_id": id, "content": [block.clone()]}]}));
    }
    land(cx, w, &view, msgs);
    decoded(cx, w, &view);
    for (id, _) in &results {
        assert!(bounds(cx, w, format!("image-line {id}#0")).is_some(), "{id}: one line");
        assert!(
            bounds(cx, w, format!("image {id}#0")).is_none() && bounds(cx, w, format!("image-wait {id}#0")).is_none(),
            "{id}: no frame"
        );
    }
    // Only the one whose header read (its body cut short) was decoded; it
    // failed there, and is not asked again.
    assert_eq!(counts(cx, &view).0, asked + 1);
    view.update(cx, |_, cx| cx.notify());
    settle(cx, w, 8);
    assert_eq!(counts(cx, &view).0, asked + 1);
    // Shady #155 P2-06: a source this desk cannot read says so, never
    // "retired" or "no longer in context".
    assert_eq!(line_of(cx, &view, "bad_file#0"), "image unavailable: unsupported source “file” · screenshot");
    assert_eq!(line_of(cx, &view, "bad_none#0"), "image unavailable: its source has no data · screenshot");
    assert_eq!(line_of(cx, &view, "bad_url#0"), "image at https://example.com/x.png · not fetched");
}

/// The one line slot `key` draws in its image's place, as this desk has it.
fn line_of(cx: &mut TestAppContext, view: &Entity<AppView>, key: &str) -> String {
    view.read_with(cx, |v, _| {
        let s = slot_of(v, key);
        let r = v.images.borrow_mut().resolve(&s);
        match r {
            None => s.line(false),
            Some(r) => r.line(true),
        }
        .map(|l| l.to_string())
        .unwrap_or_default()
    })
}

/// Slot `key` of the focused pane's rows.
pub(super) fn slot_of(v: &AppView, key: &str) -> images::Slot {
    v.panes.cur.rows.iter().flat_map(|r| r.images.as_deref().unwrap_or_default()).find(|s| &*s.key == key).cloned().expect("its slot")
}

/// A session of `n` reads, each its own turn, each its own image.
fn reads(n: usize) -> Vec<Value> {
    let mut out = Vec::new();
    for i in 0..n {
        // Bytes after its end: another image to the hash, the same to a decoder.
        let mut png = picture(320, 240, i as u32);
        png.extend((i as u32).to_le_bytes());
        let (call, result) = read_image(&format!("toolu_{i}"), &format!("/w/shot-{i}.png"), 320, 240, &png);
        out.push(json!({"role": "user", "content": format!("shot {i}")}));
        out.push(json!({"role": "assistant", "content": [{"type": "text", "text": format!("Reading shot {i}.")}, call]}));
        out.push(json!({"role": "user", "content": [result]}));
        out.push(json!({"role": "assistant", "content": format!("Shot {i} read.")}));
    }
    out
}

#[gpui_kit::test]
fn only_what_is_drawn_is_decoded(cx: &mut TestAppContext) {
    let (w, view, _e) = open(cx, IMAGES, 900.);
    let asked = counts(cx, &view).0;
    let (seq, sid) = attachment(cx, &view);
    view.update(cx, |v, cx| {
        let update = synaps_client::HistoryUpdate::Replace { messages: reads(24) };
        v.apply_batch(vec![synaps_client::Event::History { attach_seq: seq, session_id: sid, seq: 0, update, hashed: None }], cx);
        v.panes.cur.list.scroll_to_end();
    });
    cx.run_until_parked();
    play(cx, w, &view);
    decoded(cx, w, &view);
    let drawn = |cx: &mut TestAppContext| (0..24).filter(|i| bounds(cx, w, format!("image toolu_{i}#0")).is_some()).count();
    let at_end = counts(cx, &view).0 - asked;
    assert!(at_end >= 1 && drawn(cx) >= 1, "the last ones drawn and decoded");
    assert!(at_end <= 6, "only those near the view: {at_end} of 24");
    assert_eq!(settle(cx, w, 8), 0, "at rest");
    // The top: its own, and only those.
    view.update(cx, |v, cx| {
        v.panes.cur.list.scroll_to(ListOffset { item_ix: 0, offset_in_item: px(0.) });
        cx.notify();
    });
    cx.run_until_parked();
    settle(cx, w, 8);
    decoded(cx, w, &view);
    assert!(bounds(cx, w, "image toolu_0#0".into()).is_some(), "the first, decoded and drawn");
    let total = counts(cx, &view).0 - asked;
    assert!(total <= 2 * at_end + 2, "{total} decoded of 24");
    assert!(view.read_with(cx, |v, _| v.images.borrow().sizes().0) <= images::THUMB_BYTES);
}

#[gpui_kit::test]
fn a_click_opens_the_image_tab_a_middle_click_a_tab_of_its_own(cx: &mut TestAppContext) {
    let (w, view, _e) = open(cx, IMAGES, 2400.);
    let image_tabs = |cx: &mut TestAppContext| {
        view.read_with(cx, |v, _| {
            v.model.tabs.iter().filter(|t| t.kind == Kind::Image).map(|t| t.image.clone().unwrap()).collect::<Vec<_>>()
        })
    };
    press(cx, w, "image-cell toolu_i1#0".into(), MouseButton::Left, Modifiers::default());
    let tabs = image_tabs(cx);
    assert_eq!(tabs.len(), 1);
    assert_eq!((&*tabs[0].key, tabs[0].own), ("toolu_i1#0", false));
    assert_eq!(view.read_with(cx, |v, _| v.model.tabs.view()), Some(Kind::Image), "on screen");
    decoded(cx, w, &view);
    let full = bounds(cx, w, "viewer toolu_i1#0".into()).expect("the viewer draws it");
    let pane = bounds(cx, w, "viewer-caption".into()).expect("its caption").size.width;
    assert_eq!(size(full), images::fit((1280, 720), f32::from(pane) - 32., 1e6), "a pixel a pixel, scaled down to fit its pane");
    let hash = tabs[0].hash;
    let kept_full = |cx: &mut TestAppContext| view.read_with(cx, |v, _| v.images.borrow().fulls().iter().any(|f| f.0 == hash));
    assert!(kept_full(cx), "kept while it is on screen");
    let (fulls, scale) = view.read_with(cx, |v, _| (v.images.borrow().fulls(), v.scale));
    let (_, at, px) = fulls[0];
    assert_eq!(px, images::inside((1280, 720), at), "decoded for its box");
    assert!(
        px == (1280, 720) || (px.0 as f32 >= size(full).0 * scale - 1. && px.1 as f32 >= size(full).1 * scale - 1.),
        "whole, or at least as it is drawn: never at its inline size: {px:?}"
    );
    // Back to the session: its whole image goes.
    view.update(cx, |v, cx| {
        let ix = v.model.tabs.iter().position(|t| t.kind == Kind::Session && t.session.as_deref() == Some(IMAGES)).unwrap();
        v.focus_tab(ix);
        cx.notify();
    });
    cx.run_until_parked();
    settle(cx, w, 8);
    assert!(!kept_full(cx), "the viewer off screen: its whole image let go");
    // Another image, a left click: the same tab, showing it.
    press(cx, w, format!("image-cell {}", user_key()), MouseButton::Left, Modifiers::default());
    let tabs = image_tabs(cx);
    assert_eq!(tabs.len(), 1, "the image tab, again");
    assert_eq!(tabs[0].key.to_string(), user_key());
    // A middle click: a tab of its own; Ctrl/Cmd too.
    view.update(cx, |v, cx| {
        let ix = v.model.tabs.iter().position(|t| t.kind == Kind::Session && t.session.as_deref() == Some(IMAGES)).unwrap();
        v.focus_tab(ix);
        cx.notify();
    });
    cx.run_until_parked();
    settle(cx, w, 8);
    press(cx, w, "image-cell toolu_i2#1".into(), MouseButton::Middle, Modifiers::default());
    let tabs = image_tabs(cx);
    assert_eq!(tabs.len(), 2);
    assert_eq!((&*tabs[1].key, tabs[1].own), ("toolu_i2#1", true));
    view.update(cx, |v, cx| {
        let ix = v.model.tabs.iter().position(|t| t.kind == Kind::Session && t.session.as_deref() == Some(IMAGES)).unwrap();
        v.focus_tab(ix);
        cx.notify();
    });
    cx.run_until_parked();
    settle(cx, w, 8);
    let ctrl = cx.update(|cx| Modifiers::secondary_key(cx));
    press(cx, w, "image-cell toolu_i2#0".into(), MouseButton::Left, ctrl);
    assert_eq!(image_tabs(cx).len(), 3, "Ctrl/Cmd+click: a tab of its own");
    // Every image tab closed: nothing whole is kept.
    view.update(cx, |v, cx| {
        loop {
            let Some(ix) = v.model.tabs.iter().position(|t| t.kind == Kind::Image) else { break };
            v.close_tab(ix);
        }
        cx.notify();
    });
    cx.run_until_parked();
    settle(cx, w, 8);
    assert_eq!(view.read_with(cx, |v, _| v.images.borrow().sizes().1), 0);
    let shown: HashSet<u64> = view.read_with(cx, |v, _| v.image_tabs_shown());
    assert!(shown.is_empty());
}

#[gpui_kit::test]
fn a_folded_run_keeps_its_images_in_sight(cx: &mut TestAppContext) {
    let (w, view, _e) = open(cx, IMAGES, 2400.);
    let png = picture(320, 240, 2);
    let (read, result) = read_image("toolu_f3", "/w/f.png", 320, 240, &png);
    let bash = |id: &str| json!({"type": "tool_use", "id": id, "name": "bash", "input": {"command": "true"}});
    let ok = |id: &str| json!({"type": "tool_result", "tool_use_id": id, "content": "ok"});
    land(
        cx,
        w,
        &view,
        vec![
            json!({"role": "user", "content": "check it"}),
            json!({"role": "assistant", "content": [bash("toolu_f1"), bash("toolu_f2"), read, bash("toolu_f4")]}),
            json!({"role": "user", "content": [ok("toolu_f1"), ok("toolu_f2"), result, ok("toolu_f4")]}),
            json!({"role": "assistant", "content": "Done."}),
        ],
    );
    decoded(cx, w, &view);
    let folded =
        view.read_with(cx, |v, _| v.panes.cur.disp.iter().any(|d| matches!(d.kind, crate::turns::Kind::Summary { open: false, .. })));
    assert!(folded, "the run of four folded");
    assert_eq!(size(bounds(cx, w, "image toolu_f3#0".into()).expect("its image, under the summary")), (320., 240.));
}

/// The window split in two, the session in both, the new pane focused and
/// `wide` of the room (its divider dragged there).
pub(super) fn split(cx: &mut TestAppContext, w: AnyWindowHandle, view: &Entity<AppView>, wide: f32) {
    view.update(cx, |v, _| v.app_settings.split = true);
    let _ = cx.update_window(w, |_, window, cx| view.update(cx, |v, cx| v.split_pane(Some(crate::split::Side::Right), window, cx)));
    cx.run_until_parked();
    play(cx, w, view);
    view.update(cx, |v, cx| {
        let (aw, ah) = v.centre.get();
        let ds = v.panes.tree.dividers(crate::split::Rect { x: 0., y: 0., w: aw, h: ah });
        v.panes.tree.drag(&ds[0], aw * (1. - wide));
        cx.notify();
    });
    cx.run_until_parked();
    play(cx, w, view);
    decoded(cx, w, view);
}

/// Every image tab of the window: its key and whether a left click reuses it.
fn image_tab_keys(cx: &mut TestAppContext, view: &Entity<AppView>) -> Vec<(String, bool)> {
    view.read_with(cx, |v, _| {
        let mut out: Vec<(String, bool)> = v
            .panes
            .iter()
            .flat_map(|p| if p.id == v.panes.cur.id { v.model.tabs.iter() } else { p.parked.tabs.iter() })
            .filter_map(|t| t.image.as_ref().map(|i| (i.key.to_string(), i.own)))
            .collect();
        out.sort();
        out
    })
}

/// Shady #155 P2-01: one image at two sizes, alone and in a strip, then in
/// two panes of different widths, is decoded for the larger place and then
/// nothing more: no decode, no frame.
#[gpui_kit::test]
fn one_image_at_two_sizes_settles(cx: &mut TestAppContext) {
    let (w, view, _e) = open(cx, IMAGES, 2400.);
    let shot = picture(1280, 720, 7);
    let (read, result) = read_image("toolu_s1", "/w/same.png", 1280, 720, &shot);
    let pair =
        json!({"type": "tool_result", "tool_use_id": "toolu_s2", "content": [image_block(&shot), image_block(&picture(400, 900, 1))]});
    let (seq, sid) = attachment(cx, &view);
    view.update(cx, |v, cx| {
        let messages = vec![
            json!({"role": "user", "content": "compare"}),
            json!({"role": "assistant", "content": [read]}),
            json!({"role": "user", "content": [result]}),
            json!({"role": "assistant", "content": [{"type": "tool_use", "id": "toolu_s2", "name": "screenshot", "input": {}}]}),
            json!({"role": "user", "content": [pair]}),
            json!({"role": "assistant", "content": "The same."}),
        ];
        let update = synaps_client::HistoryUpdate::Replace { messages };
        v.apply_batch(vec![synaps_client::Event::History { attach_seq: seq, session_id: sid, seq: 0, update, hashed: None }], cx);
    });
    cx.run_until_parked();
    play(cx, w, &view);
    decoded(cx, w, &view);
    let alone = size(bounds(cx, w, "image toolu_s1#0".into()).expect("alone"));
    let in_strip = size(bounds(cx, w, "image toolu_s2#0".into()).expect("in the strip"));
    assert_ne!(alone, in_strip, "two sizes");
    let at_rest = |cx: &mut TestAppContext| {
        let asked = counts(cx, &view).0;
        for _ in 0..3 {
            view.update(cx, |_, cx| cx.notify());
            settle(cx, w, 8);
        }
        assert_eq!(counts(cx, &view).0, asked, "nothing more decoded");
        assert_eq!(settle(cx, w, 8), 0, "no frame asks for another");
    };
    at_rest(cx);
    // Two panes, the session in both, one wider than the other.
    split(cx, w, &view, 0.3);
    let widths: Vec<f32> = view.read_with(cx, |v, _| v.panes.iter().map(|p| p.layout.column).collect());
    assert!(widths.len() == 2 && (widths[0] - widths[1]).abs() > 100., "{widths:?}");
    at_rest(cx);
}

/// Shady #155 P2-02: the viewers on screen keep only what they draw, each
/// under its share of [`images::VIEWER_BYTES`], counted as held.
#[gpui_kit::test]
fn viewers_on_screen_share_their_cap(cx: &mut TestAppContext) {
    let (w, view, _e) = open(cx, IMAGES, 1600.);
    // A small cap: the share shows with the demo's images.
    let cap = 2 << 20;
    view.update(cx, |v, _| v.images.borrow_mut().cap_viewers(cap));
    split(cx, w, &view, 0.5);
    view.update(cx, |v, cx| {
        let s = slot_of(v, "toolu_i1#0");
        v.open_image(&s, false, cx);
    });
    cx.run_until_parked();
    settle(cx, w, 8);
    view.update(cx, |v, cx| v.focus_nth(0, cx));
    cx.run_until_parked();
    settle(cx, w, 8);
    view.update(cx, |v, cx| {
        let s = slot_of(v, &user_key());
        v.open_image(&s, false, cx);
    });
    cx.run_until_parked();
    settle(cx, w, 8);
    decoded(cx, w, &view);
    assert!(bounds(cx, w, "viewer toolu_i1#0".into()).is_some() && bounds(cx, w, format!("viewer {}", user_key())).is_some(), "both drawn");
    view.read_with(cx, |v, _| {
        let s = v.images.borrow();
        let fulls = s.fulls();
        assert_eq!(fulls.len(), 2, "one each: {fulls:?}");
        for (_, at, px) in &fulls {
            assert!(px.0 <= at.0 && px.1 <= at.1 && at.0 as usize * at.1 as usize * 4 <= cap / 2, "its share of the cap: {fulls:?}");
        }
        assert_eq!(s.held().1, s.sizes().1, "its count is what it holds");
        assert!(s.sizes().1 <= cap);
    });
    // One back to its session: its viewer's image goes, the other's stays.
    view.update(cx, |v, cx| {
        let ix = v.model.tabs.iter().position(|t| t.kind == Kind::Session).unwrap();
        v.focus_tab(ix);
        cx.notify();
    });
    cx.run_until_parked();
    settle(cx, w, 8);
    view.read_with(cx, |v, _| {
        let s = v.images.borrow();
        assert_eq!(s.fulls().len(), 1);
        assert_eq!(s.held().1, s.sizes().1);
    });
}

/// Shady #155 P2-02: an image tab owns no source. Its row's image gone and
/// this desk's kept sources full, nothing holds it: the tab draws what it
/// has or one line, never a broken frame, and decodes nothing.
#[gpui_kit::test]
fn an_image_tab_owns_no_source(cx: &mut TestAppContext) {
    let (w, view, _e) = open(cx, IMAGES, 2400.);
    view.update(cx, |v, cx| {
        let s = slot_of(v, "toolu_i1#0");
        v.open_image(&s, true, cx);
    });
    cx.run_until_parked();
    settle(cx, w, 8);
    decoded(cx, w, &view);
    let hash = view.read_with(cx, |v, _| v.model.tabs.iter().find_map(|t| t.image.as_ref().map(|i| i.hash)).expect("its tab"));
    assert!(view.read_with(cx, |v, _| v.image_source(hash).is_some()), "its row has it");
    // Not kept (another source as big as all this desk keeps, no frame
    // between): found in its row's history.
    let source = view.update(cx, |v, _| {
        let big = images::Slot {
            key: "big#0".into(),
            what: images::What::Data { data: std::sync::Arc::from("B".repeat(images::KEEP_BYTES)), hash: 0xb17 },
            dims: Some((1, 1)),
            bytes: None,
            name: "big".into(),
            caption: "".into(),
        };
        v.images.borrow_mut().keep(&big, HashSet::new);
        assert!(v.images.borrow().source(hash).is_none(), "not kept");
        v.image_source(hash)
    });
    assert!(source.is_some(), "in its row's history");
    drop(source);
    // Back to the session; the daemon retires the image; this desk keeps another source as big as all it keeps.
    view.update(cx, |v, cx| {
        let ix = v.model.tabs.iter().position(|t| t.kind == Kind::Session).unwrap();
        v.focus_tab(ix);
        cx.notify();
    });
    cx.run_until_parked();
    settle(cx, w, 8);
    let omitted = json!({"type": "text", "text": synaps_client::transcript::IMAGE_RETIRED});
    let mut msgs = crate::demo::images_history();
    msgs[2]["content"][0]["content"][1] = omitted;
    let (seq, sid) = attachment(cx, &view);
    view.update(cx, |v, cx| {
        let update = synaps_client::HistoryUpdate::Replace { messages: msgs };
        v.apply_batch(vec![synaps_client::Event::History { attach_seq: seq, session_id: sid, seq: 0, update, hashed: None }], cx);
    });
    cx.run_until_parked();
    settle(cx, w, 8);
    assert!(bounds(cx, w, "image toolu_i1#0".into()).is_some(), "the row draws the image it kept");
    assert!(view.read_with(cx, |v, _| v.image_source(hash).is_some()), "kept: the history has it no more");
    view.update(cx, |v, cx| {
        let big = images::Slot {
            key: "big#0".into(),
            what: images::What::Data { data: std::sync::Arc::from("A".repeat(images::KEEP_BYTES)), hash: 0xb16 },
            dims: Some((1, 1)),
            bytes: None,
            name: "big".into(),
            caption: "".into(),
        };
        let tabs = v.image_tab_hashes();
        v.images.borrow_mut().keep(&big, || tabs);
        cx.notify();
    });
    cx.run_until_parked();
    settle(cx, w, 8);
    // Two frames on: the frame that drew it kept is gone too.
    for _ in 0..2 {
        view.update(cx, |_, cx| cx.notify());
        settle(cx, w, 8);
    }
    assert!(view.read_with(cx, |v, _| v.image_source(hash).is_none()), "nothing has its source: not the row, not the kept");
    view.read_with(cx, |v, _| {
        let s = v.images.borrow();
        assert_eq!(s.held().2, s.sizes().2);
        assert!(s.sizes().2 <= images::KEEP_BYTES);
    });
    assert!(bounds(cx, w, "image-line toolu_i1#0".into()).is_some(), "the row: one line");
    let asked = counts(cx, &view).0;
    view.update(cx, |v, cx| {
        let ix = v.model.tabs.iter().position(|t| t.kind == Kind::Image).unwrap();
        v.focus_tab(ix);
        cx.notify();
    });
    cx.run_until_parked();
    settle(cx, w, 8);
    let drawn = bounds(cx, w, "viewer toolu_i1#0".into()).is_some() || bounds(cx, w, "viewer-line toolu_i1#0".into()).is_some();
    assert!(drawn, "what it has, or one line");
    assert!(bounds(cx, w, "viewer-wait toolu_i1#0".into()).is_none(), "never a frame waiting for nothing");
    assert_eq!(counts(cx, &view).0, asked, "nothing to decode from");
}

/// Shady #155 P2-03: an image replaced while it was not drawn, then gone,
/// never comes back as the image drawn before.
#[gpui_kit::test]
fn an_image_replaced_unseen_never_comes_back_as_the_old(cx: &mut TestAppContext) {
    let (w, view, _e) = open(cx, IMAGES, 2400.);
    assert!(bounds(cx, w, "image toolu_i1#0".into()).is_some(), "A drawn, kept");
    let asked = counts(cx, &view).0;
    let omitted = json!({"type": "text", "text": synaps_client::transcript::IMAGE_RETIRED});
    let (mut with_b, mut gone) = (crate::demo::images_history(), crate::demo::images_history());
    with_b[2]["content"][0]["content"][1] = image_block(&picture(1280, 720, 9));
    gone[2]["content"][0]["content"][1] = omitted;
    let (seq, sid) = attachment(cx, &view);
    // B in its place, then the daemon's words, in one batch: B is never drawn.
    view.update(cx, |v, cx| {
        let events = [with_b, gone]
            .into_iter()
            .map(|messages| synaps_client::Event::History {
                attach_seq: seq,
                session_id: sid.clone(),
                seq: 0,
                update: synaps_client::HistoryUpdate::Replace { messages },
                hashed: None,
            })
            .collect();
        v.apply_batch(events, cx);
    });
    cx.run_until_parked();
    settle(cx, w, 8);
    decoded(cx, w, &view);
    assert!(bounds(cx, w, "image toolu_i1#0".into()).is_none(), "never A");
    assert_eq!(
        line_of(cx, &view, "toolu_i1#0"),
        format!("image omitted by history retention · {}/docs/shots/dashboard-ref.png", tilde_cwd())
    );
    assert_eq!(counts(cx, &view).0, asked, "nothing decoded");
}

/// The demo's working directory as a row shows it.
fn tilde_cwd() -> String {
    crate::turns::tilde(crate::demo::CWD, false).to_string()
}

/// Shady #155 P2-04: an image tab moved into a pane with another, and
/// panes joined, keeps every image: two images are two tabs, and a strip
/// keeps one tab a left click reuses.
#[gpui_kit::test]
fn image_tabs_survive_a_move_and_a_join(cx: &mut TestAppContext) {
    let (w, view, _e) = open(cx, IMAGES, 1600.);
    split(cx, w, &view, 0.5);
    view.update(cx, |v, cx| {
        let s = slot_of(v, "toolu_i1#0");
        v.open_image(&s, false, cx);
    });
    cx.run_until_parked();
    view.update(cx, |v, cx| v.focus_nth(0, cx));
    cx.run_until_parked();
    view.update(cx, |v, cx| {
        let (b, c) = (slot_of(v, &user_key()), slot_of(v, "toolu_i2#0"));
        v.open_image(&b, false, cx);
        v.open_image(&c, true, cx);
    });
    cx.run_until_parked();
    settle(cx, w, 8);
    let all = vec![(user_key(), false), ("toolu_i1#0".to_string(), false), ("toolu_i2#0".to_string(), true)];
    let mut want = all.clone();
    want.sort();
    assert_eq!(image_tab_keys(cx, &view), want);
    // The user's (pane 0's left-click tab) into pane 1, which has its own.
    view.update(cx, |v, cx| {
        let from = v.panes.cur.id;
        let t = v.model.tabs.iter().find(|t| t.image.as_ref().is_some_and(|i| *i.key == *user_key())).cloned().unwrap();
        v.focus_nth(1, cx);
        v.bring_tab(from, &t, None, false, cx);
    });
    cx.run_until_parked();
    settle(cx, w, 8);
    let mut moved: Vec<(String, bool)> = vec![(user_key(), true), ("toolu_i1#0".to_string(), false), ("toolu_i2#0".to_string(), true)];
    moved.sort();
    assert_eq!(image_tab_keys(cx, &view), moved, "moved in as a tab of its own; nothing lost");
    let here: Vec<String> =
        view.read_with(cx, |v, _| v.model.tabs.iter().filter_map(|t| t.image.as_ref().map(|i| i.key.to_string())).collect());
    assert_eq!(here.len(), 2, "both in the pane it moved to: {here:?}");
    // Join all panes: every image tab, one a left click reuses.
    view.update(cx, |v, cx| v.join_panes(cx));
    cx.run_until_parked();
    settle(cx, w, 40);
    assert_eq!(view.read_with(cx, |v, _| v.panes.len()), 1);
    let joined = image_tab_keys(cx, &view);
    assert_eq!(joined.len(), 3, "every image: {joined:?}");
    assert_eq!(joined.iter().filter(|k| !k.1).count(), 1, "one tab a left click reuses: {joined:?}");
}

/// A JPEG `w` × `h` whose size is past the bytes its header is read from:
/// two 60,000-byte APP15 segments before its frame.
fn late_jpeg(w: u32, h: u32) -> Vec<u8> {
    let rgb = image::RgbImage::from_fn(w, h, |x, y| image::Rgb([(x % 256) as u8, (y % 256) as u8, 128]));
    let mut jpg = Vec::new();
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut jpg, 80).encode(rgb.as_raw(), w, h, image::ExtendedColorType::Rgb8).unwrap();
    let mut out = jpg[..2].to_vec();
    for _ in 0..2 {
        out.extend([0xff, 0xef]);
        out.extend(60_002u16.to_be_bytes());
        out.extend(std::iter::repeat_n(0u8, 60_000));
    }
    out.extend(&jpg[2..]);
    out
}

/// Shady #155 P2-05: a valid JPEG whose size its header read does not
/// reach is drawn at its aspect once decoded, its caption with its size,
/// its row measured again as tall as a row whose size was known.
#[gpui_kit::test]
fn a_size_past_the_header_is_drawn_once_decoded(cx: &mut TestAppContext) {
    let (w, view, _e) = open(cx, IMAGES, 2400.);
    let jpg = late_jpeg(300, 100);
    assert_eq!(images::head_b64(&images::b64_encode(&jpg)).map(|h| h.1), Ok(None), "its header read says no size");
    let jpeg = json!({"type": "image", "source": {"type": "base64", "media_type": "image/jpeg", "data": images::b64_encode(&jpg)}});
    let (known, known_result) = read_image("toolu_k", "/w/known.png", 300, 100, &picture(300, 100, 3));
    let (seq, sid) = attachment(cx, &view);
    view.update(cx, |v, cx| {
        let messages = vec![
            json!({"role": "user", "content": "this one"}),
            json!({"role": "assistant", "content": [{"type": "tool_use", "id": "toolu_j", "name": "screenshot", "input": {}}]}),
            json!({"role": "user", "content": [{"type": "tool_result", "tool_use_id": "toolu_j", "content": [jpeg]}]}),
            json!({"role": "assistant", "content": "One."}),
            json!({"role": "user", "content": "and that one"}),
            json!({"role": "assistant", "content": [known]}),
            json!({"role": "user", "content": [known_result]}),
            json!({"role": "assistant", "content": "Two."}),
        ];
        let update = synaps_client::HistoryUpdate::Replace { messages };
        v.apply_batch(vec![synaps_client::Event::History { attach_seq: seq, session_id: sid, seq: 0, update, hashed: None }], cx);
    });
    cx.run_until_parked();
    play(cx, w, &view);
    decoded(cx, w, &view);
    settle(cx, w, 8);
    let late = bounds(cx, w, "image toolu_j#0".into()).expect("drawn");
    assert_eq!(size(late), (300., 100.), "at its aspect, not a square");
    let caption = view.read_with(cx, |v, _| {
        let s = slot_of(v, "toolu_j#0");
        v.images.borrow_mut().resolve(&s).map(|r| r.caption.to_string()).unwrap_or_default()
    });
    assert!(caption.starts_with("300×100 · "), "{caption}");
    // Its row as tall as the known one's: measured again.
    let tail = |cx: &mut TestAppContext, key: &str| {
        let cell = bounds(cx, w, format!("image-cell {key}")).unwrap();
        let row = view.read_with(cx, |v, _| {
            let ix = v.panes.cur.disp.iter().position(|d| {
                v.panes.cur.rows.get(d.item).is_some_and(|r| r.images.as_deref().is_some_and(|s| s.iter().any(|s| &*s.key == key)))
            });
            ix.and_then(|ix| v.panes.cur.list.bounds_for_item(ix))
        });
        f32::from(row.expect("its row").bottom() - cell.bottom())
    };
    let (a, b) = (tail(cx, "toolu_j#0"), tail(cx, "toolu_k#0"));
    assert!((a - b).abs() < 1., "below its image as below the known one's: {a} vs {b}");
}

/// An image tab whose own row's image went draws it from what this desk
/// keeps of the same image from another row: decoded for its box, not left
/// at a row's stand-in.
#[gpui_kit::test]
fn an_image_tab_draws_its_image_kept_from_another_row(cx: &mut TestAppContext) {
    let (w, view, _e) = open(cx, IMAGES, 2400.);
    // A second read of the reference shot: the same bytes, its own row.
    let mut msgs = crate::demo::images_history();
    let (read, result) = read_image("toolu_dup", "/w/again.png", 1280, 720, &picture(1280, 720, 2));
    msgs.extend([
        json!({"role": "user", "content": "again"}),
        json!({"role": "assistant", "content": [read]}),
        json!({"role": "user", "content": [result]}),
        json!({"role": "assistant", "content": "The same."}),
    ]);
    let replace = |cx: &mut TestAppContext, messages: Vec<Value>| {
        let (seq, sid) = attachment(cx, &view);
        view.update(cx, |v, cx| {
            let update = synaps_client::HistoryUpdate::Replace { messages };
            v.apply_batch(vec![synaps_client::Event::History { attach_seq: seq, session_id: sid, seq: 0, update, hashed: None }], cx);
        });
        cx.run_until_parked();
        settle(cx, w, 8);
        decoded(cx, w, &view);
    };
    replace(cx, msgs.clone());
    let hash = view.read_with(cx, |v, _| slot_of(v, "toolu_dup#0").data().map(|d| d.1)).expect("its source");
    assert_eq!(Some(hash), view.read_with(cx, |v, _| slot_of(v, "toolu_i1#0").data().map(|d| d.1)), "the same image");
    view.update(cx, |v, cx| {
        let s = slot_of(v, "toolu_dup#0");
        v.open_image(&s, true, cx);
    });
    cx.run_until_parked();
    settle(cx, w, 8);

    let to = |cx: &mut TestAppContext, kind: Kind| {
        view.update(cx, |v, cx| {
            let ix = v.model.tabs.iter().position(|t| t.kind == kind).unwrap();
            v.focus_tab(ix);
            cx.notify();
        });
        cx.run_until_parked();
        settle(cx, w, 8);
    };
    to(cx, Kind::Session);
    // Its row's image retired: its row's source is gone (two frames on, nothing drawn holds it).
    let last = msgs.len() - 2;
    msgs[last]["content"][0]["content"][1] = json!({"type": "text", "text": synaps_client::transcript::IMAGE_RETIRED});
    replace(cx, msgs);
    for _ in 0..2 {
        view.update(cx, |_, cx| cx.notify());
        settle(cx, w, 8);
    }
    assert!(view.read_with(cx, |v, _| slot_of(v, "toolu_dup#0").data().is_none()), "its own row's source is gone");
    to(cx, Kind::Image);
    decoded(cx, w, &view);
    assert!(view.read_with(cx, |v, _| v.images.borrow().fulls().iter().any(|f| f.0 == hash)), "decoded for its box from what is kept");
    assert!(bounds(cx, w, "viewer toolu_dup#0".into()).is_some());
}

/// A size learned for a row the list keeps measured but does not draw (in
/// its overdraw, below the view) is measured again: its height when it
/// comes into view is the one the list had for it.
#[gpui_kit::test]
fn a_size_learned_below_the_view_is_measured_again(cx: &mut TestAppContext) {
    let (w, view, _e) = open(cx, IMAGES, 600.);
    let mut hit = false;
    for k in 1..60u8 {
        let mut jpg = late_jpeg(300, 100);
        jpg.push(k);
        let jpeg = json!({"type": "image", "source": {"type": "base64", "media_type": "image/jpeg", "data": images::b64_encode(&jpg)}});
        let mut messages = Vec::new();
        for i in 0..k {
            messages.push(json!({"role": "user", "content": format!("filler {i}")}));
            messages.push(json!({"role": "assistant", "content": format!("ok {i}")}));
        }
        messages.extend([
            json!({"role": "user", "content": "this one"}),
            json!({"role": "assistant", "content": [{"type": "tool_use", "id": "toolu_j", "name": "screenshot", "input": {}}]}),
            json!({"role": "user", "content": [{"type": "tool_result", "tool_use_id": "toolu_j", "content": [jpeg]}]}),
        ]);
        let (seq, sid) = attachment(cx, &view);
        view.update(cx, |v, cx| {
            let update = synaps_client::HistoryUpdate::Replace { messages };
            v.apply_batch(vec![synaps_client::Event::History { attach_seq: seq, session_id: sid, seq: 0, update, hashed: None }], cx);
            v.panes.cur.list.set_follow_mode(gpui_kit::FollowMode::Normal);
            v.panes.cur.list.scroll_to(gpui_kit::ListOffset { item_ix: 0, offset_in_item: px(0.) });
        });
        cx.run_until_parked();
        settle(cx, w, 8);
        decoded(cx, w, &view);
        settle(cx, w, 8);
        let (ix, below, kept) = view.read_with(cx, |v, _| {
            let ix = v.panes.cur.disp.iter().position(|d| {
                v.panes.cur.rows.get(d.item).is_some_and(|r| r.images.as_deref().is_some_and(|s| s.iter().any(|s| &*s.key == "toolu_j#0")))
            });
            let ix = ix.expect("its row");
            (ix, v.panes.cur.list.item_is_below_viewport(ix), v.panes.cur.list.bounds_for_item(ix))
        });
        let Some(kept) = kept.filter(|_| below == Some(true)) else { continue };
        let learned = view.read_with(cx, |v, _| {
            let s = slot_of(v, "toolu_j#0");
            v.images.borrow_mut().resolve(&s).and_then(|r| r.dims)
        });
        if learned != Some((300, 100)) {
            continue;
        }
        hit = true;
        view.update(cx, |v, cx| {
            v.panes.cur.list.scroll_to_reveal_item(ix);
            cx.notify();
        });
        settle(cx, w, 8);
        let seen = view.read_with(cx, |v, _| v.panes.cur.list.bounds_for_item(ix)).expect("in view");
        assert_eq!(f32::from(kept.size.height), f32::from(seen.size.height), "measured again below the view (k = {k})");
        break;
    }
    assert!(hit, "a row in the overdraw, its size learned");
}

/// A `w` × `h` PNG of noise: it does not compress, so its source is about
/// its pixels' size.
fn noise_png(w: u32, h: u32) -> Vec<u8> {
    let mut x = 0x9e37_79b9u32;
    let img = image::RgbImage::from_fn(w, h, |_, _| {
        x ^= x << 13;
        x ^= x >> 17;
        x ^= x << 5;
        image::Rgb([x as u8, (x >> 8) as u8, (x >> 16) as u8])
    });
    let mut out = Vec::new();
    img.write_to(&mut std::io::Cursor::new(&mut out), image::ImageFormat::Png).unwrap();
    out
}

/// Shady #155 R2-02: an image tab holds none of its source's bytes. Its
/// row's image retired, this desk's kept sources full and two frames
/// drawn, the source's allocation is freed with its tab still open:
/// counted by the allocator (the account the history's copy was made on),
/// not by a weak pointer, which would keep the bytes it points at.
#[gpui_kit::test]
fn an_image_tabs_source_is_freed_with_its_tab_open(cx: &mut TestAppContext) {
    let (w, view, _e) = open(cx, IMAGES, 2400.);
    let noise = noise_png(1100, 900);
    let path = format!("{}/docs/shots/dashboard-ref.png", crate::demo::CWD);
    let (_, result) = read_image("toolu_i1", &path, 1100, 900, &noise);
    let mut msgs = crate::demo::images_history();
    msgs[2] = json!({"role": "user", "content": [result]});
    let size = images::b64_encode(&noise).len() as isize;
    assert!(size > 3 << 20, "{size}");
    let (seq, sid) = attachment(cx, &view);
    let update = synaps_client::HistoryUpdate::Replace { messages: msgs.clone() };
    // The history's copy of its source is this account's; all after, another's.
    let first = crate::heap::mine();
    view.update(cx, |v, cx| {
        v.apply_batch(vec![synaps_client::Event::History { attach_seq: seq, session_id: sid.clone(), seq: 0, update, hashed: None }], cx);
    });
    crate::heap::mine();
    assert!(crate::heap::held_by(first) >= size, "the history's copy: {} of {size}", crate::heap::held_by(first));
    cx.run_until_parked();
    settle(cx, w, 8);
    decoded(cx, w, &view);
    view.update(cx, |v, cx| {
        let s = slot_of(v, "toolu_i1#0");
        v.open_image(&s, true, cx);
    });
    cx.run_until_parked();
    settle(cx, w, 8);
    decoded(cx, w, &view);
    // Back to the session; its image retired; this desk keeps another source as big as all it keeps.
    view.update(cx, |v, cx| {
        let ix = v.model.tabs.iter().position(|t| t.kind == Kind::Session).unwrap();
        v.focus_tab(ix);
        cx.notify();
    });
    cx.run_until_parked();
    settle(cx, w, 8);
    msgs[2]["content"][0]["content"][1] = json!({"type": "text", "text": synaps_client::transcript::IMAGE_RETIRED});
    let (seq, sid) = attachment(cx, &view);
    view.update(cx, |v, cx| {
        let update = synaps_client::HistoryUpdate::Replace { messages: msgs };
        v.apply_batch(vec![synaps_client::Event::History { attach_seq: seq, session_id: sid, seq: 0, update, hashed: None }], cx);
    });
    cx.run_until_parked();
    settle(cx, w, 8);
    view.update(cx, |v, cx| {
        let big = images::Slot {
            key: "big#0".into(),
            what: images::What::Data { data: std::sync::Arc::from("A".repeat(images::KEEP_BYTES)), hash: 0xb16 },
            dims: Some((1, 1)),
            bytes: None,
            name: "big".into(),
            caption: "".into(),
        };
        let tabs = v.image_tab_hashes();
        v.images.borrow_mut().keep(&big, || tabs);
        cx.notify();
    });
    cx.run_until_parked();
    for _ in 0..3 {
        view.update(cx, |_, cx| cx.notify());
        settle(cx, w, 8);
    }
    assert!(
        view.read_with(cx, |v, _| v.model.tabs.iter().any(|t| t.image.as_ref().is_some_and(|i| &*i.key == "toolu_i1#0"))),
        "its tab is open"
    );
    let left = crate::heap::held_by(first);
    assert!(left < size / 4, "its source's {size} B freed with its tab open: {left} B left");
}

/// Shady #155 R2-04: a window drawing more than the decoded images' cap
/// holds draws them all, smaller, under it: what it decoded before over the
/// cap goes at the next frame with no decode landing, and it settles with
/// nothing more to decode.
#[gpui_kit::test]
fn a_window_drawing_more_than_the_cap_draws_them_all_smaller(cx: &mut TestAppContext) {
    let (w, view, _e) = open(cx, IMAGES, 2400.);
    decoded(cx, w, &view);
    let shown = |cx: &mut TestAppContext| {
        let keys: Vec<String> = view.read_with(cx, |v, _| {
            v.panes
                .cur
                .rows
                .iter()
                .flat_map(|r| r.images.as_deref().unwrap_or_default())
                .filter(|s| s.data().is_some())
                .map(|s| s.key.to_string())
                .collect()
        });
        keys.into_iter().filter(|k| bounds(cx, w, format!("image {k}")).is_some()).count()
    };
    let all = shown(cx);
    let held = view.read_with(cx, |v, _| v.images.borrow().sizes().0);
    assert!(all >= 4 && held > 1 << 20, "{all} images, {held} B");
    // A cap a third of what they take: the next frame, under it, with no decode landing.
    let cap = held / 3;
    view.update(cx, |v, cx| {
        v.images.borrow_mut().cap_thumbs(cap);
        cx.notify();
    });
    // One frame, nothing else run: no decode can land.
    cx.update_window(w, |_, window, cx| window.simulate_next_frame(cx)).expect("the window");
    let now = view.read_with(cx, |v, _| v.images.borrow().sizes());
    assert!(now.0 <= cap, "{} B of {cap}", now.0);
    assert_eq!(view.read_with(cx, |v, _| v.images.borrow().gone_len()), 0, "their tiles left the atlas with that frame");
    // Drawn again, smaller: all of them, under it, settled.
    decoded(cx, w, &view);
    settle(cx, w, 8);
    assert_eq!(shown(cx), all, "every image drawn");
    assert!(view.read_with(cx, |v, _| v.images.borrow().sizes().0) <= cap);
    let asked = counts(cx, &view).0;
    for _ in 0..3 {
        view.update(cx, |_, cx| cx.notify());
        settle(cx, w, 8);
    }
    assert_eq!(counts(cx, &view).0, asked, "nothing more to decode");
}

/// A viewer waiting for its decode, with no stand-in, draws a placeholder,
/// never the line for a source this desk does not have: its source is
/// sought while it has nothing to draw, not only when it asks a decode.
#[gpui_kit::test]
fn a_viewer_waiting_for_its_decode_draws_a_placeholder(cx: &mut TestAppContext) {
    let (w, view, _e) = open(cx, IMAGES, 2400.);
    decoded(cx, w, &view);
    // A new read's image, its tab opened before any frame draws its row: no stand-in.
    let (call, result) = read_image("toolu_new", "/w/new.png", 640, 400, &picture(640, 400, 3));
    let mut msgs = crate::demo::images_history();
    msgs.extend([
        json!({"role": "user", "content": "and this"}),
        json!({"role": "assistant", "content": [call]}),
        json!({"role": "user", "content": [result]}),
    ]);
    let (seq, sid) = attachment(cx, &view);
    view.update(cx, |v, cx| {
        let update = synaps_client::HistoryUpdate::Replace { messages: msgs };
        v.apply_batch(vec![synaps_client::Event::History { attach_seq: seq, session_id: sid, seq: 0, update, hashed: None }], cx);
        let live = v.panes.cur.live;
        let (data, hash) = v.model.lives[live]
            .transcript
            .items()
            .iter()
            .flat_map(|i| i.images.as_deref().unwrap_or_default())
            .find_map(|b| match &b.source {
                synaps_client::transcript::ImageSource::Base64 { data, hash, .. } if &*b.key == "toolu_new#0" => {
                    Some((data.clone(), *hash))
                }
                _ => None,
            })
            .expect("its source");
        let s = images::Slot {
            key: "toolu_new#0".into(),
            what: images::What::Data { data, hash },
            dims: Some((640, 400)),
            bytes: None,
            name: "/w/new.png".into(),
            caption: "".into(),
        };
        v.open_image(&s, true, cx);
    });
    // Two frames, nothing else run: its decode asked, then under way.
    for n in 0..2 {
        view.update(cx, |_, cx| cx.notify());
        cx.update_window(w, |_, window, cx| window.simulate_next_frame(cx)).expect("the window");
        assert!(bounds(cx, w, "viewer-wait toolu_new#0".into()).is_some(), "frame {n}: waiting");
        assert!(bounds(cx, w, "viewer-line toolu_new#0".into()).is_none(), "frame {n}: never the line");
    }
    assert_eq!(view.read_with(cx, |v, _| v.images.borrow().sizes().3), 1, "its decode under way, the only one");
}

/// Shady #155 R3-01: an image tab's source is found where its session is
/// cached. Its session left for another (cached, still owning the image),
/// the kept source and the inline decodes gone, its tab shown with the
/// other session the last one decodes it at the viewer's size, from that
/// cache. With the cache gone too nothing owns it, the tab included: one
/// line.
#[gpui_kit::test]
fn an_image_tabs_source_is_found_in_its_cached_session(cx: &mut TestAppContext) {
    let (w, view, _e) = open(cx, IMAGES, 2400.);
    view.update(cx, |v, cx| {
        let s = slot_of(v, "toolu_i1#0");
        v.open_image(&s, true, cx);
    });
    cx.run_until_parked();
    settle(cx, w, 8);
    decoded(cx, w, &view);
    let hash = view.read_with(cx, |v, _| v.model.tabs.iter().find_map(|t| t.image.as_ref().map(|i| i.hash)).expect("its tab"));
    // The tab of `session` (`None`: the image's).
    let focus = |cx: &mut TestAppContext, session: Option<&str>| {
        view.update(cx, |v, cx| {
            let ix = v
                .model
                .tabs
                .iter()
                .position(|t| match session {
                    Some(sid) => t.kind == Kind::Session && t.session.as_deref() == Some(sid),
                    None => t.kind == Kind::Image,
                })
                .unwrap();
            v.focus_tab(ix);
            cx.notify();
        });
        cx.run_until_parked();
        settle(cx, w, 8);
        decoded(cx, w, &view);
    };
    // Back to its session, then another in a tab of its own: its session cached.
    focus(cx, Some(IMAGES));
    view.update(cx, |v, cx| {
        v.open_tab(crate::app::Open::Attach { session_id: crate::demo::SID.into(), fallback: None, open: false }, crate::tabs::Place::New);
        cx.notify();
    });
    cx.run_until_parked();
    settle(cx, w, 8);
    let owned = |v: &AppView| {
        let a = v.tab_cache.peek(IMAGES)?;
        a.transcript.items().iter().flat_map(|i| i.images.as_deref().unwrap_or_default()).find_map(|b| match &b.source {
            synaps_client::transcript::ImageSource::Base64 { data, hash: h, .. } if *h == hash => Some(data.clone()),
            _ => None,
        })
    };
    let ours = view.read_with(cx, |v, _| {
        assert!(v.model.lives.iter().all(|l| l.transcript.session_id() != Some(IMAGES)), "not live");
        owned(v).expect("its session cached, owning it")
    });
    // Not kept (another source as big as all this desk keeps), no inline
    // decode to stand in.
    view.update(cx, |v, cx| {
        let big = images::Slot {
            key: "big#0".into(),
            what: images::What::Data { data: std::sync::Arc::from("B".repeat(images::KEEP_BYTES)), hash: 0xb17 },
            dims: Some((1, 1)),
            bytes: None,
            name: "big".into(),
            caption: "".into(),
        };
        let mut s = v.images.borrow_mut();
        s.keep(&big, HashSet::new);
        s.cap_thumbs(0);
        assert!(s.source(hash).is_none(), "not kept");
        cx.notify();
    });
    cx.run_until_parked();
    settle(cx, w, 8);
    view.read_with(cx, |v, _| {
        let s = v.images.borrow();
        assert_eq!((s.thumbs(), s.fulls().len()), (0, 0), "nothing decoded to stand in");
    });
    // Its tab, the other session the last one: its source found in the cache, decoded at the viewer's size.
    focus(cx, None);
    view.read_with(cx, |v, _| {
        assert_eq!(v.model.lives[v.panes.cur.live].transcript.session_id(), Some(crate::demo::SID), "the other session the last");
        assert!(owned(v).is_some(), "still cached");
        let found = v.image_source(hash).expect("found where its session is cached");
        assert!(std::sync::Arc::ptr_eq(&found, &ours), "its own source, not a copy or another's");
        assert!(v.images.borrow().fulls().iter().any(|f| f.0 == hash), "decoded for the viewer");
    });
    assert!(bounds(cx, w, "viewer toolu_i1#0".into()).is_some(), "drawn");
    assert!(bounds(cx, w, "viewer-line toolu_i1#0".into()).is_none(), "not the line");
    drop(ours);
    // Its session's cache gone: nothing owns it, the tab included. Away and
    // back (its decode gone with it): one line.
    view.update(cx, |v, _| {
        let _ = v.tab_cache.take(&IMAGES.to_string());
        assert!(v.image_source(hash).is_none(), "no owner: none");
    });
    focus(cx, Some(crate::demo::SID));
    assert_eq!(view.read_with(cx, |v, _| v.images.borrow().fulls().len()), 0);
    focus(cx, None);
    assert!(bounds(cx, w, "viewer-line toolu_i1#0".into()).is_some(), "one line");
    assert!(bounds(cx, w, "viewer toolu_i1#0".into()).is_none(), "never a broken frame");
}

/// The scratch the decodes freed is handed back once they go idle
/// ([`images::TRIM_IDLE`]), on a background thread: once after the demo's
/// decodes, never again before another decode ends (a viewer's is one),
/// and a decode ending in the wait starts it again. Counted where it
/// trims ([`images::Trim::op`]): no trim run, no count.
#[gpui_kit::test]
fn the_heap_is_trimmed_once_the_decodes_go_idle(cx: &mut TestAppContext) {
    let (w, view, _e) = open(cx, IMAGES, 2400.);
    let count = std::sync::Arc::new(std::sync::atomic::AtomicU64::new(0));
    let c = count.clone();
    view.update(cx, |v, _| {
        // The motion clock moves only with the executor's: a slow runner's
        // wall time is no quiet of the window's.
        v.fx.pin_clock();
        v.images.borrow_mut().trim.op = std::sync::Arc::new(move || {
            c.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        });
    });
    let trims = |_: &mut TestAppContext| count.load(std::sync::atomic::Ordering::SeqCst);
    let later = |cx: &mut TestAppContext, ms: u64| {
        let d = std::time::Duration::from_millis(ms);
        view.read_with(cx, |v, _| v.fx.set_clock(v.fx.tick() + d));
        cx.executor().advance_clock(d);
        cx.run_until_parked();
    };
    let idle = images::TRIM_IDLE.as_millis() as u64;
    assert!(view.read_with(cx, |v, _| v.images.borrow().asked) > 0, "the demo decoded");
    assert_eq!(trims(cx), 0, "not before the wait");
    later(cx, idle - 1);
    assert_eq!(trims(cx), 0, "not before the wait is over");
    later(cx, 1);
    assert_eq!(trims(cx), 1, "the decodes idle for the wait: trimmed once");
    later(cx, 5 * idle);
    assert_eq!(trims(cx), 1, "nothing decoded since: never again");
    // A viewer's decode, alone: its wait trims too.
    let asked = view.read_with(cx, |v, _| v.images.borrow().asked);
    view.update(cx, |v, cx| {
        let s = slot_of(v, "toolu_i1#0");
        v.open_image(&s, false, cx);
    });
    cx.run_until_parked();
    settle(cx, w, 8);
    decoded(cx, w, &view);
    let (asked, fulls) = view.read_with(cx, |v, _| (v.images.borrow().asked - asked, v.images.borrow().fulls().len()));
    assert!(asked == 1 && fulls == 1, "the viewer's decode alone: {asked} asked, {fulls} for viewers");
    assert_eq!(trims(cx), 1, "not before its wait");
    later(cx, idle);
    assert_eq!(trims(cx), 2, "the viewer's decode idle for the wait: trimmed");
    // Two decodes end half a wait apart: one trim, after the second's wait.
    view.update(cx, |v, cx| v.decode_ended(cx));
    later(cx, idle / 2);
    view.update(cx, |v, cx| v.decode_ended(cx));
    later(cx, idle / 2 + idle / 10);
    assert_eq!(trims(cx), 2, "the first's wait over, but another ended in it");
    later(cx, idle / 2);
    assert_eq!(trims(cx), 3, "the second's wait over: trimmed");
    later(cx, 5 * idle);
    assert_eq!(trims(cx), 3, "once");
    // A decode under way when the wait ends: no trim; its own end's wait
    // trims.
    view.update(cx, |v, cx| {
        assert!(v.images.borrow_mut().start(42, false), "under way");
        v.decode_ended(cx);
    });
    later(cx, 2 * idle);
    assert_eq!(trims(cx), 3, "one under way: its end decides");
    view.update(cx, |v, cx| {
        v.images.borrow_mut().landed(42, false, Err(images::Refusal::Corrupt));
        v.decode_ended(cx);
    });
    later(cx, idle);
    assert_eq!(trims(cx), 4, "its end's wait over: trimmed");
}

/// The bench's scroll and its edge's drag stand for the user's wheel and
/// hand: each frame of them marks the window active (the images bench's
/// trims wait for its scroll to stop); its frames alone do not.
#[gpui_kit::test]
fn the_benchs_scroll_and_drag_mark_the_window_active(cx: &mut TestAppContext) {
    let (w, view, _e) = open(cx, IMAGES, 1200.);
    view.update(cx, |v, _| v.fx.pin_clock());
    let step = |cx: &mut TestAppContext, set: fn(&mut crate::bench::BenchState)| {
        view.update(cx, |v, cx| {
            v.fx.set_clock(v.fx.clock() + std::time::Duration::from_secs(1));
            set(v.bench.get_or_insert_with(crate::bench::BenchState::new));
            cx.notify();
        });
        cx.update_window(w, |_, window, cx| window.simulate_next_frame(cx)).expect("the window");
        view.read_with(cx, |v, _| (v.fx.busy_at(), v.fx.clock()))
    };
    let (mark, t) = step(cx, |b| b.scroll = Some((std::time::Instant::now(), 300.)));
    assert_eq!(mark, Some(t), "a frame of its scroll");
    let (mark, _) = step(cx, |b| b.scroll = None);
    assert_eq!(mark, Some(t), "its frames alone: not");
    let (mark, t) = step(cx, |b| b.drag = Some((std::time::Instant::now(), true)));
    assert_eq!(mark, Some(t), "a frame of its edge's drag");
    let (mark, _) = step(cx, |b| b.drag = None);
    assert_eq!(mark, Some(t), "not");
}

/// A wheel's notch at `at` over the window, heard: no frame drawn for it.
fn notch(cx: &mut TestAppContext, w: AnyWindowHandle, at: gpui_kit::Point<Pixels>, dy: f32) {
    let ev = ScrollEvent {
        position: at,
        delta: ScrollDelta::Pixels(gpui_kit::point(px(0.), px(-dy))),
        modifiers: Modifiers::default(),
        touch_phase: TouchPhase::Moved,
        source: ScrollSource::Pointer,
    };
    super::settings_continuity_tests::input(cx, w, PlatformInput::Scroll(ev));
}

/// What puts the decodes' trim off is the window's activity, heard as it
/// comes, never its frames' spacing (Shady #162 R2-P2-01, -02):
/// - a wheel over the transcript every 125 ms for three waits, one app
///   frame a notch (a scroll on a loaded machine; Motion Off: the list's
///   own wheel, no glide): no trim while it runs, one a wait after its
///   last notch;
/// - a key in the composer, a drag, a stream's delta landing, a press:
///   each marks the window active as it is heard; the pointer only moving
///   does not;
/// - passive frames for 12 s, one each at 0, 40 and 80 ms into each second
///   (the elapsed clock, the right panel's keep-warm and expiry
///   countdowns), the composer's caret blinking: the trim at the end of
///   its wait.
#[gpui_kit::test]
fn the_trim_waits_for_activity_not_frames(cx: &mut TestAppContext) {
    let (w, view, _e) = open(cx, IMAGES, 2400.);
    let count = std::sync::Arc::new(std::sync::atomic::AtomicU64::new(0));
    let c = count.clone();
    view.update(cx, |v, _| {
        v.fx.pin_clock();
        v.images.borrow_mut().trim.op = std::sync::Arc::new(move || {
            c.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        });
    });
    let trims = |_: &mut TestAppContext| count.load(std::sync::atomic::Ordering::SeqCst);
    let later = |cx: &mut TestAppContext, ms: u64| {
        let d = std::time::Duration::from_millis(ms);
        view.read_with(cx, |v, _| v.fx.set_clock(v.fx.tick() + d));
        cx.executor().advance_clock(d);
        cx.run_until_parked();
    };
    let frames = |cx: &mut TestAppContext| view.read_with(cx, |v, _| v.fx.frames());
    // One app frame for what just happened, if it drew none.
    let one_frame = |cx: &mut TestAppContext, before: u64| {
        if frames(cx) == before {
            cx.update_window(w, |_, window, cx| window.simulate_next_frame(cx)).expect("the window");
            cx.run_until_parked();
        }
    };
    let now = |cx: &mut TestAppContext| view.read_with(cx, |v, _| v.fx.clock());
    let mark = |cx: &mut TestAppContext| view.read_with(cx, |v, _| v.fx.busy_at());
    let idle = images::TRIM_IDLE.as_millis() as u64;
    later(cx, 2 * idle);
    assert_eq!(trims(cx), 1, "the demo's decodes: trimmed");
    super::motion_level(cx, &view, crate::motion::Level::Off);
    settle(cx, w, 8);
    let at = bounds(cx, w, "image-cell toolu_i1#0".into()).expect("its image, drawn").center();

    // A slow scroll: a notch, and its frame, every 125 ms.
    later(cx, 2 * idle);
    view.update(cx, |v, cx| v.decode_ended(cx));
    let mut last = now(cx);
    for k in 0..3 * idle / 125 {
        let before = frames(cx);
        last = now(cx);
        notch(cx, w, at, if k % 2 == 0 { 40. } else { -40. });
        one_frame(cx, before);
        later(cx, 125);
        assert_eq!(trims(cx), 1, "notch {k}: scrolling, no trim");
    }
    assert_eq!(mark(cx), Some(last), "each notch heard");
    later(cx, idle - 125 - 1);
    assert_eq!(trims(cx), 1, "not a wait since its last notch");
    later(cx, 1);
    assert_eq!(trims(cx), 2, "a wait since its last notch: trimmed");

    // A key, a drag, a delta: each heard. The pointer only moving: not.
    cx.update_window(w, |_, window, cx| view.update(cx, |v, cx| v.composer.update(cx, |s, cx| s.focus(window, cx)))).expect("the window");
    settle(cx, w, 8);
    later(cx, 2 * idle);
    VisualTestContext::from_window(w, cx).simulate_input("x");
    cx.run_until_parked();
    assert_eq!(mark(cx), Some(now(cx)), "a key in the composer");
    later(cx, idle);
    let mv = |cx: &mut TestAppContext, held: bool| super::settings_continuity_tests::mouse(cx, w, at, held);
    mv(cx, true);
    assert_eq!(mark(cx), Some(now(cx)), "a drag");
    let dragged = now(cx);
    later(cx, idle);
    mv(cx, false);
    assert_eq!(mark(cx), Some(dragged), "the pointer only moving: not");
    later(cx, idle);
    heard(cx, w, &view, vec![llm(json!({"kind": "llm", "llm": "text", "text": "x"}))]);
    assert_eq!(mark(cx), Some(now(cx)), "a stream's delta landing");

    // Passive frames for 12 s, at 0, 40 and 80 ms into each second, the
    // caret blinking: the trim at the end of its wait, once.
    later(cx, 2 * idle);
    view.update(cx, |v, cx| v.decode_ended(cx));
    let mut t = 0;
    for s in 0..12u64 {
        for o in [0u64, 40, 80] {
            later(cx, 1000 * s + o - t);
            t = 1000 * s + o;
            let before = frames(cx);
            view.update(cx, |_, cx| cx.notify());
            one_frame(cx, before);
            assert_eq!(trims(cx), 2 + u64::from(t >= idle), "{t} ms into the clocks' frames");
        }
    }

    // A press: heard.
    later(cx, idle);
    {
        let ev =
            MouseDownEvent { button: MouseButton::Left, position: at, modifiers: Modifiers::default(), click_count: 1, first_mouse: false };
        super::settings_continuity_tests::input(cx, w, PlatformInput::MouseDown(ev));
    }
    assert_eq!(mark(cx), Some(now(cx)), "a press");
}

// ── what else marks the window active (Shady #162 R3) ──────────────────

/// The trim counted where it trims ([`images::Trim::op`]), the motion
/// clock pinned (it moves only with [`later`]).
fn counted(cx: &mut TestAppContext, view: &Entity<AppView>) -> std::sync::Arc<std::sync::atomic::AtomicU64> {
    let count = std::sync::Arc::new(std::sync::atomic::AtomicU64::new(0));
    let c = count.clone();
    view.update(cx, |v, _| {
        v.fx.pin_clock();
        v.images.borrow_mut().trim.op = std::sync::Arc::new(move || {
            c.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        });
    });
    count
}

/// `ms` on: the motion clock and the executor's.
pub(super) fn later(cx: &mut TestAppContext, view: &Entity<AppView>, ms: u64) {
    let d = std::time::Duration::from_millis(ms);
    view.read_with(cx, |v, _| v.fx.set_clock(v.fx.tick() + d));
    cx.executor().advance_clock(d);
    cx.run_until_parked();
}

/// The window's activity mark ([`crate::motion::Motion::busy_at`]) and its
/// clock.
fn mark(cx: &mut TestAppContext, view: &Entity<AppView>) -> (Option<std::time::Instant>, std::time::Instant) {
    view.read_with(cx, |v, _| (v.fx.busy_at(), v.fx.clock()))
}

/// The demo open, its decodes trimmed, at motion `level`, settled; then
/// quiet for two waits and a decode ended: a trim pending. Its count.
fn armed(cx: &mut TestAppContext, level: crate::motion::Level) -> (Window, std::sync::Arc<std::sync::atomic::AtomicU64>) {
    let (w, view, e) = open(cx, IMAGES, 1200.);
    let count = counted(cx, &view);
    let idle = images::TRIM_IDLE.as_millis() as u64;
    later(cx, &view, 2 * idle);
    assert_eq!(count.load(std::sync::atomic::Ordering::SeqCst), 1, "the demo's decodes: trimmed");
    super::motion_level(cx, &view, level);
    settle(cx, w, 8);
    ((w, view, e), count)
}

/// The demo's own session (its composer takes text), the window active,
/// at Motion Off, the composer focused holding `text` with the caret at
/// its end; quiet for two waits, then a decode ended: a trim pending. The
/// trims so far, and the composer.
#[allow(clippy::type_complexity)]
fn composing(
    cx: &mut TestAppContext,
    text: &str,
) -> (Window, std::sync::Arc<std::sync::atomic::AtomicU64>, u64, Entity<gpui_kit::component::input::TextareaState>) {
    let (w, view, e) = open_at(cx, (1440., 1200.), crate::theme::Panels::default().text_size);
    cx.update_window(w, |_, window, _| window.activate_window()).expect("the window");
    let count = counted(cx, &view);
    super::motion_level(cx, &view, crate::motion::Level::Off);
    let composer = view.read_with(cx, |v, _| v.panes.cur.composer.clone());
    cx.update_window(w, |_, window, cx| {
        composer.update(cx, |s, cx| {
            s.set_value(text.to_string(), window, cx);
            s.set_selected_range(text.len()..text.len(), cx);
            s.focus(window, cx);
        })
    })
    .expect("the window");
    settle(cx, w, 8);
    let idle = images::TRIM_IDLE.as_millis() as u64;
    later(cx, &view, 2 * idle);
    view.update(cx, |v, cx| v.decode_ended(cx));
    let base = count.load(std::sync::atomic::Ordering::SeqCst);
    ((w, view, e), count, base, composer)
}

/// A key a binding takes before any element's key listener runs
/// (Backspace in the composer: the kit's action consumes it, gpui-pre
/// 0.3.12 window.rs:6435–6449) marks the window active as it is pressed
/// (Shady #162 R3-P2-01): one every 125 ms for two waits, no trim while
/// they come, one a wait after the last.
#[gpui_kit::test]
fn a_key_a_binding_takes_marks_the_window_active(cx: &mut TestAppContext) {
    let ((w, view, _e), count, base, composer) = composing(cx, &"x".repeat(64));
    let trims = || count.load(std::sync::atomic::Ordering::SeqCst) - base;
    let idle = images::TRIM_IDLE.as_millis() as u64;
    let len = |cx: &mut TestAppContext| composer.read_with(cx, |s, _| s.value().len());
    assert_eq!(len(cx), 64, "the composer takes text");
    for k in 0..2 * idle / 125 {
        let (before, t) = (len(cx), mark(cx, &view).1);
        VisualTestContext::from_window(w, cx).simulate_keystrokes("backspace");
        assert_eq!(len(cx), before - 1, "key {k}: the binding took it");
        assert_eq!(mark(cx, &view).0, Some(t), "key {k}: heard");
        later(cx, &view, 125);
        assert_eq!(trims(), 0, "key {k}: no trim");
    }
    later(cx, &view, idle - 125 - 1);
    assert_eq!(trims(), 0, "not a wait since the last key");
    later(cx, &view, 1);
    assert_eq!(trims(), 1, "a wait since the last key: trimmed");
}

/// The platform's input handler over text field `i`, as the last frame
/// drew it: what an IME calls, with no key event (gpui-pre-linux 0.3.12
/// x11/window.rs:1224–1246, wayland/window.rs:1488–1491). Kept, as a
/// platform keeps it ([`super::settings_editor_tests`]' `adapter`).
pub(super) fn ime<T: gpui_kit::EntityInputHandler>(
    cx: &mut TestAppContext,
    w: AnyWindowHandle,
    i: &Entity<T>,
    bounds: Bounds<Pixels>,
) -> gpui_kit::PlatformInputHandler {
    cx.update_window(w, |_, window, cx| {
        gpui_kit::PlatformInputHandler::new(window.to_async(cx), Box::new(gpui_kit::ElementInputHandler::new(bounds, i.clone())))
    })
    .expect("the window")
}

/// An IME's composition in the composer, through the platform's input
/// handler with no key event, its preedits emitting no `InputEvent::Change`
/// (gpui-base 0.9.1 state.rs:4939–4943): each preedit, the commit and a
/// cancel mark the window active as they land (Shady #162 R3-P2-01).
/// Preedits every 125 ms for two waits (two of one length in turn: what
/// it holds counts, not its length), no trim while they come; the commit;
/// one trim a wait after it. Its caret moved in the composition (the
/// selection alone changes) and a deletion after the caret with no key
/// (Wayland's delete-surrounding: the length alone) are edits too. A
/// redraw of the field alone (what its caret's blink is: gpui-base 0.9.1
/// state.rs:955) is not, nor a field made and redrawn.
#[gpui_kit::test]
fn an_ime_composition_marks_the_window_active(cx: &mut TestAppContext) {
    let ((w, view, _e), count, base, composer) = composing(cx, "");
    let trims = || count.load(std::sync::atomic::Ordering::SeqCst) - base;
    let idle = images::TRIM_IDLE.as_millis() as u64;
    let bounds = composer.read_with(cx, |s, _| s.text_bounds()).expect("the composer drawn");
    let mut h = ime(cx, w, &composer, bounds);
    for k in 0..2 * idle / 125 {
        let t = mark(cx, &view).1;
        h.replace_and_mark_text_in_range(None, if k % 2 == 0 { "日本" } else { "二本" }, None);
        assert!(h.marked_text_range().is_some(), "preedit {k}: composing");
        assert_eq!(mark(cx, &view).0, Some(t), "preedit {k}: heard as it lands");
        later(cx, &view, 125);
        assert_eq!(trims(), 0, "preedit {k}: no trim");
    }
    let t = mark(cx, &view).1;
    h.replace_text_in_range(None, "日本");
    assert_eq!(h.marked_text_range(), None, "committed");
    assert_eq!(composer.read_with(cx, |s, _| s.value().to_string()), "日本");
    assert_eq!(mark(cx, &view).0, Some(t), "the commit");
    later(cx, &view, idle - 1);
    assert_eq!(trims(), 0, "not a wait since the commit");
    later(cx, &view, 1);
    assert_eq!(trims(), 1, "a wait since the commit: trimmed");
    // A cancel: a preedit, then the IME's empty one.
    later(cx, &view, idle);
    h.replace_and_mark_text_in_range(None, "に", None);
    later(cx, &view, idle / 2);
    let t = mark(cx, &view).1;
    h.replace_and_mark_text_in_range(None, "", None);
    assert_eq!(h.marked_text_range(), None, "cancelled");
    assert_eq!(mark(cx, &view).0, Some(t), "the cancel");
    // The IME's caret moved in its composition: the selection alone.
    later(cx, &view, idle / 2);
    h.replace_and_mark_text_in_range(None, "日本", Some(0..0));
    later(cx, &view, idle / 2);
    let t = mark(cx, &view).1;
    h.replace_and_mark_text_in_range(None, "日本", Some(1..1));
    assert_eq!(mark(cx, &view).0, Some(t), "the composition's caret moved");
    h.replace_text_in_range(None, "日本");
    assert_eq!(composer.read_with(cx, |s, _| s.value().to_string()), "日本日本");
    // A deletion after the caret, no key: the length alone.
    composer.update(cx, |s, cx| s.set_selected_range(0..0, cx));
    later(cx, &view, idle / 2);
    let t = mark(cx, &view).1;
    h.replace_text_in_range(Some(0..1), "");
    assert_eq!(composer.read_with(cx, |s, _| (s.value().to_string(), s.selected_range())), ("本日本".to_string(), 0..0));
    assert_eq!(mark(cx, &view).0, Some(t), "a deletion after the caret");
    // The field redrawn alone, as its caret's blink redraws it: not.
    for _ in 0..4 {
        later(cx, &view, idle / 4);
        composer.update(cx, |_, cx| cx.notify());
        cx.run_until_parked();
    }
    assert_eq!(mark(cx, &view).0, Some(t), "a redraw alone: not");
    let made = cx
        .update_window(w, |_, window, cx| cx.new(|cx| gpui_kit::component::input::InputState::new(window, cx).placeholder("made")))
        .expect("the window");
    cx.run_until_parked();
    made.update(cx, |_, cx| cx.notify());
    cx.run_until_parked();
    assert_eq!(mark(cx, &view).0, Some(t), "a field made, redrawn: not");
}

/// A resize the window manager drives (a configure: no input of the
/// window's, gpui-pre-linux 0.3.12 x11/client.rs:1036–1051) marks the
/// window active as its size changes, before it draws again (Shady #162
/// R3-P2-02): a new size every 125 ms for two waits, no trim while they
/// come, one a wait after the last; the same size again (a move) does
/// not; a new scale (another display) does.
#[gpui_kit::test]
fn a_resize_marks_the_window_active(cx: &mut TestAppContext) {
    let ((w, view, _e), count) = armed(cx, crate::motion::Level::Off);
    let trims = || count.load(std::sync::atomic::Ordering::SeqCst);
    let idle = images::TRIM_IDLE.as_millis() as u64;
    let viewport = |cx: &mut TestAppContext| cx.update_window(w, |_, window, _| window.viewport_size()).expect("the window");
    later(cx, &view, 2 * idle);
    view.update(cx, |v, cx| v.decode_ended(cx));
    let mut last = viewport(cx);
    let mut t = mark(cx, &view).1;
    for k in 0..2 * idle / 125 {
        let to = if k % 2 == 0 { gpui_kit::size(px(1400.), px(1180.)) } else { gpui_kit::size(px(1380.), px(1150.)) };
        t = mark(cx, &view).1;
        cx.simulate_window_resize(w, to);
        assert_eq!(viewport(cx), to, "resize {k}: its size");
        assert_eq!(mark(cx, &view).0, Some(t), "resize {k}: heard as it lands");
        last = to;
        later(cx, &view, 125);
        assert_eq!(trims(), 1, "resize {k}: no trim");
    }
    cx.simulate_window_resize(w, last);
    assert_eq!(mark(cx, &view).0, Some(t), "the same size again: not");
    later(cx, &view, idle - 125 - 1);
    assert_eq!(trims(), 1, "not a wait since the last resize");
    later(cx, &view, 1);
    assert_eq!(trims(), 2, "a wait since the last resize: trimmed");
    later(cx, &view, idle);
    let t = mark(cx, &view).1;
    cx.simulate_window_scale_factor_change(w, 1.0);
    assert_eq!(mark(cx, &view).0, Some(t), "a new scale");
}

/// The window hears a wheel in the capture phase, ahead of every element
/// ([`crate::motion::watch_input`]): over the transcript at Full the
/// list's wheel owner takes it there (`scroll::owner` stops it: no
/// element's handler meets it), yet the window is active at the wheel's
/// own instant, as it is dispatched, before any frame (its glide's) draws.
/// A wheel 1 ms before the trim's wait is over puts it off (Shady #162
/// R3-P3-03).
#[gpui_kit::test]
fn a_wheel_the_list_takes_is_heard_as_it_comes(cx: &mut TestAppContext) {
    let ((w, view, _e), count) = armed(cx, crate::motion::Level::Full);
    let trims = || count.load(std::sync::atomic::Ordering::SeqCst);
    let idle = images::TRIM_IDLE.as_millis() as u64;
    let at = bounds(cx, w, "image-cell toolu_i1#0".into()).expect("its image, drawn").center();
    super::settings_continuity_tests::mouse(cx, w, at, false);
    later(cx, &view, 2 * idle);
    view.update(cx, |v, cx| v.decode_ended(cx));
    later(cx, &view, idle - 1);
    assert_eq!(trims(), 1, "not yet");
    let t = mark(cx, &view).1;
    cx.update(|cx| cx.set_global(crate::motion::Met(None)));
    let ev = ScrollEvent {
        position: at,
        delta: ScrollDelta::Pixels(gpui_kit::point(px(0.), px(-40.))),
        modifiers: Modifiers::default(),
        touch_phase: TouchPhase::Moved,
        source: ScrollSource::Pointer,
    };
    cx.update_window(w, |_, window, cx| {
        window.dispatch_event(PlatformInput::Scroll(ev), cx);
        assert_eq!(view.read(cx).fx.busy_at(), Some(t), "heard as it is dispatched, before any frame");
        assert_eq!(cx.try_global::<crate::motion::Met>().copied(), Some(crate::motion::Met(None)), "the list took it");
    })
    .expect("the window");
    later(cx, &view, 1);
    assert_eq!(trims(), 1, "the wait over, but a wheel 1 ms before it: no trim");
}
