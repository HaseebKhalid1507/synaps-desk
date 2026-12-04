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
    AnyWindowHandle, Bounds, Entity, ListOffset, Modifiers, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels,
    TestAppContext, VisualTestContext, px,
};
use serde_json::{Value, json};

use super::answer_tests::{attachment, heard, land, llm, play};
use super::{open_at, settle};
use crate::app::AppView;
use crate::demo::{IMAGES, picture, read_image};
use crate::images::{self, MAX_H};
use crate::tabs::Kind;

type Window = (AnyWindowHandle, Entity<AppView>, async_channel::Receiver<synaps_client::Event>);

/// The demo's window, `h` px tall, showing its session `id` (no client:
/// nothing is sent).
fn open(cx: &mut TestAppContext, id: &str, h: f32) -> Window {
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
fn decoded(cx: &mut TestAppContext, w: AnyWindowHandle, view: &Entity<AppView>) {
    for _ in 0..40 {
        cx.run_until_parked();
        settle(cx, w, 8);
        if view.read_with(cx, |v, _| v.images.borrow().sizes().3) == 0 {
            return;
        }
    }
    panic!("decodes still under way");
}

fn bounds(cx: &mut TestAppContext, w: AnyWindowHandle, sel: String) -> Option<Bounds<Pixels>> {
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
/// header: its session's id).
fn user_key() -> String {
    format!("{IMAGES}@0#0")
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
        v.apply_batch(vec![synaps_client::Event::History { attach_seq: seq, session_id: sid, seq: 0, update }], cx);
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
        v.apply_batch(vec![synaps_client::Event::History { attach_seq: seq, session_id: sid, seq: 0, update }], cx);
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
    let kept_full = |cx: &mut TestAppContext| view.read_with(cx, |v, _| v.images.borrow().full(hash).0.is_some());
    assert!(kept_full(cx), "whole while it is on screen");
    let px = view.read_with(cx, |v, _| v.images.borrow().full(hash).0.map(|i| i.size(0))).unwrap();
    assert_eq!((px.width.0, px.height.0), (1280, 720), "decoded whole, not at its inline size");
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
