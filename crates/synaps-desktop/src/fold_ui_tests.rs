//! A large history applied on the UI thread (Shady #187's follow-up): the
//! window folds it without hashing its messages again (the client's
//! reader hashed them, off the UI thread: `history::Hashed`), nor copying
//! or hashing its images' bodies (the reader's, shared), nor copying its
//! text (its rows take it out of the messages), whatever they carry
//! (documents, images, text), and the conversation's digest still settles
//! it, or doesn't.

use std::sync::Arc;

use gpui_kit::{Entity, TestAppContext};
use serde_json::{Value, json};
use synaps_client::history::{Hashed, ImageBodies, first_generation, generations_here, hashed_here, messages_hash};
use synaps_client::protocol::decode_event;
use synaps_client::transcript::{image_bytes_here, text_bytes_here};
use synaps_client::{Event, HistoryUpdate};

use super::answer_tests::attachment;
use super::images_ui_tests::open;
use crate::app::AppView;
use crate::demo::IMAGES;

/// Each large body's bytes: #187's measured case's.
const BIG: usize = 8 << 20;

/// 4 × 8 MiB base64 text documents in one message (#187's measured case).
pub(super) fn documents() -> Vec<Value> {
    let content: Vec<Value> = (0..4)
        .map(|i| {
            let data = crate::images::b64_encode(format!("{i}\n").repeat(BIG / 2).as_bytes());
            json!({"type": "document", "title": format!("t{i}.txt"), "source": {"type": "base64", "media_type": "text/plain", "data": data}})
        })
        .collect();
    vec![json!({"role": "user", "_synaps_at": "2026-12-12T14:00:00Z", "content": content})]
}

/// Four prompts, each with an 8 MiB base64 image (a PNG's head, then
/// its bytes), the first the history's first message, and their replies.
pub(super) fn images() -> Vec<Value> {
    let mut png = crate::demo::picture(64, 48, 1);
    png.resize(BIG / 4 * 3, 0);
    let data = crate::images::b64_encode(&png);
    (0..4)
        .flat_map(|i| {
            let image = json!({"type": "image", "source": {"type": "base64", "media_type": "image/png", "data": data.clone()}});
            [
                json!({"role": "user", "content": [image, {"type": "text", "text": format!("look {i}")}]}),
                json!({"role": "assistant", "content": format!("seen {i}")}),
            ]
        })
        .collect()
}

/// 8 MiB of text in a prompt, a reply, a call's result and thinking.
pub(super) fn texts() -> Vec<Value> {
    let big = "lorem ipsum dolor\n".repeat(BIG / 18);
    vec![
        json!({"role": "user", "content": big.clone()}),
        json!({"role": "assistant", "content": [{"type": "text", "text": big.clone()}, {"type": "tool_use", "id": "toolu_1", "name": "bash", "input": {"command": "cat big"}}]}),
        json!({"role": "user", "content": [{"type": "tool_result", "tool_use_id": "toolu_1", "content": big.clone()}]}),
        json!({"role": "assistant", "content": [{"type": "thinking", "thinking": big, "signature": "s"}, {"type": "text", "text": "done"}]}),
    ]
}

/// The client's word on the conversation: `len` messages hashing to `hash`.
fn digest(seq: u64, sid: &str, len: usize, hash: u64) -> Event {
    let d = json!({"ev": "conversation", "digest": {"messages_len": len, "messages_hash": hash}});
    Event::session(seq, sid, 0, decode_event(&d).unwrap(), Arc::new(d))
}

fn settled(cx: &mut TestAppContext, view: &Entity<AppView>) -> bool {
    view.read_with(cx, |v, _| v.model.lives[v.panes.cur.live].transcript.history_settled())
}

/// What the UI thread did of a history's bytes: its messages' JSON
/// hashed, first messages' generations worked out, image bodies copied
/// and hashed, text copied into rows.
type Work = (u64, u64, u64, u64);

fn work_here() -> Work {
    (hashed_here(), generations_here(), image_bytes_here(), text_bytes_here())
}

/// `batch` applied as the window applies it: what it did on this thread
/// ([`Work`]), and how long `apply_batch` took (the window's draw that
/// follows it in a test's update aside).
fn apply(cx: &mut TestAppContext, view: &Entity<AppView>, batch: Vec<Event>) -> (Work, std::time::Duration) {
    let before = work_here();
    let took = view.update(cx, |v, cx| {
        let t0 = std::time::Instant::now();
        v.apply_batch(batch, cx);
        t0.elapsed()
    });
    let after = work_here();
    ((after.0 - before.0, after.1 - before.1, after.2 - before.2, after.3 - before.3), took)
}

/// A large history, replaced then grown, as the client hands it over
/// (what its reader hashed beside it): the UI thread hashes none of it;
/// the digests that describe it settle it; one that disagrees on the hash
/// alone doesn't (the conversation check is as it was).
#[gpui_kit::test]
fn a_large_history_is_never_hashed_on_the_ui_thread(cx: &mut TestAppContext) {
    for (what, messages) in [("documents", documents()), ("images", images()), ("text", texts())] {
        let (_w, view, _e) = open(cx, IMAGES, 2400.);
        let (seq, sid) = attachment(cx, &view);
        let n = messages.len();
        // The reader's work, off the UI thread.
        let mut all = messages.clone();
        all.extend(messages.iter().cloned());
        let (hash, grown) = (messages_hash(&messages), messages_hash(&all));
        let update = HistoryUpdate::Replace { messages: messages.clone() };
        let hashed = Some(Hashed {
            len: n,
            onto: messages_hash(&[]),
            hash,
            first: first_generation(&messages),
            images: ImageBodies::of(&messages, 0),
            prefixes: None,
        });
        let (bytes, took) = apply(cx, &view, vec![Event::History { attach_seq: seq, session_id: sid.clone(), seq: 0, update, hashed }]);
        println!("MEASURE apply_batch, {what} (a replacement): {took:?}");
        assert_eq!(bytes, (0, 0, 0, 0), "{what}: the UI thread hashes none of it, nor copies it");
        apply(cx, &view, vec![digest(seq, &sid, n, hash)]);
        assert!(settled(cx, &view), "{what}: its digest settles it");

        let update = HistoryUpdate::Append { base_len: n, messages: messages.clone() };
        let hashed =
            Some(Hashed { len: 2 * n, onto: hash, hash: grown, first: None, images: ImageBodies::of(&messages, n), prefixes: None });
        let (bytes, took) = apply(cx, &view, vec![Event::History { attach_seq: seq, session_id: sid.clone(), seq: 0, update, hashed }]);
        println!("MEASURE apply_batch, {what} (an append): {took:?}");
        assert_eq!(bytes, (0, 0, 0, 0), "{what}: none of what it grew by");
        apply(cx, &view, vec![digest(seq, &sid, 2 * n, grown)]);
        assert!(settled(cx, &view), "{what}: the grown one's digest settles it");
        apply(cx, &view, vec![digest(seq, &sid, 2 * n, grown ^ 1)]);
        assert!(!settled(cx, &view), "{what}: a digest that disagrees on the hash");
    }
}

/// A history handed over without its hash (an event made by hand): the
/// transcript works it out, and the check holds as before.
#[gpui_kit::test]
fn a_history_without_its_hash_is_hashed_as_before(cx: &mut TestAppContext) {
    let (_w, view, _e) = open(cx, IMAGES, 2400.);
    let (seq, sid) = attachment(cx, &view);
    let messages = vec![json!({"role": "user", "content": "hello"}), json!({"role": "assistant", "content": "hi"})];
    let hash = messages_hash(&messages);
    let update = HistoryUpdate::Replace { messages: messages.clone() };
    let (bytes, _) = apply(cx, &view, vec![Event::History { attach_seq: seq, session_id: sid.clone(), seq: 0, update, hashed: None }]);
    assert!(bytes.0 > 0 && bytes.1 == 1, "worked out here: {bytes:?}");
    assert_eq!((bytes.2, bytes.3), (0, 0), "its text taken all the same: {bytes:?}");
    apply(cx, &view, vec![digest(seq, &sid, 2, hash)]);
    assert!(settled(cx, &view));
    apply(cx, &view, vec![digest(seq, &sid, 2, hash ^ 1)]);
    assert!(!settled(cx, &view));
}
