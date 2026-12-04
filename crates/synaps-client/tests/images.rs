//! A transcript's images (synaps-desk images): a read's image and a user
//! message's are on their rows, from the history, keyed so that the daemon
//! retiring one (`[Image omitted…]`) leaves the same key; a live result
//! has none until its round's history lands.

use serde_json::{Value, json};
use synaps_client::HistoryUpdate;
use synaps_client::protocol::decode_event;
use synaps_client::transcript::{IMAGE_OMITTED, ImageSource, Item, ItemKind, Transcript, image_hash};

const OMITTED: &str = "[Image omitted from this request by history retention. Re-read the file if needed.]";

fn image(data: &str) -> Value {
    json!({"type": "image", "source": {"type": "base64", "media_type": "image/png", "data": data}})
}

fn read_call(id: &str) -> Value {
    json!({"role": "assistant", "content": [{"type": "tool_use", "id": id, "name": "read", "input": {"path": "/w/shot.png"}}]})
}

fn read_result(id: &str, second: Value) -> Value {
    json!({"role": "user", "content": [{"type": "tool_result", "tool_use_id": id, "content": [
        {"type": "text", "text": "Image: /w/shot.png (800x600, image/png, 12 KB)"}, second]}]})
}

fn tool_row<'a>(t: &'a Transcript, id: &str) -> &'a Item {
    t.items().iter().find(|i| i.tool.as_ref().is_some_and(|c| c.tool_id == id)).expect("the call's row")
}

fn keys(i: &Item) -> Vec<String> {
    i.images.as_deref().unwrap_or_default().iter().map(|b| b.key.to_string()).collect()
}

fn ev(v: Value) -> synaps_client::protocol::SessionEvent {
    decode_event(&v).unwrap()
}

#[test]
fn a_reads_image_is_on_its_row_once_its_round_lands() {
    let mut t = Transcript::new();
    t.apply_history(&[json!({"role": "user", "content": "look"})]);
    // Live: the result is its text preview, no image yet.
    t.apply(&ev(json!({"ev": "stream", "event": {"kind": "llm", "llm": "tool_use", "tool_name": "read", "tool_id": "toolu_1",
        "input": {"path": "/w/shot.png"}}})));
    t.apply(&ev(json!({"ev": "stream", "event": {"kind": "llm", "llm": "tool_result", "tool_id": "toolu_1",
        "result": "Image: /w/shot.png (800x600, image/png, 12 KB)"}})));
    let live = tool_row(&t, "toolu_1").clone();
    assert!(live.images.is_none(), "a live result has no image");
    // Its round's history: the image, matched by its call's id.
    let update = HistoryUpdate::Append { base_len: 1, messages: vec![read_call("toolu_1"), read_result("toolu_1", image("iVBORw0KGgo="))] };
    t.apply_update(&update).unwrap();
    let row = tool_row(&t, "toolu_1");
    assert_eq!(row.id, live.id, "the same row");
    assert_ne!(row.rev, live.rev, "a row that gained an image changed");
    assert_eq!(keys(row), ["toolu_1#0"]);
    match &row.images.as_deref().unwrap()[0].source {
        ImageSource::Base64 { data, media_type, hash } => {
            assert_eq!((&**data, &**media_type, *hash), ("iVBORw0KGgo=", "image/png", image_hash("iVBORw0KGgo=")));
        }
        other => panic!("{other:?}"),
    }
}

#[test]
fn a_retired_image_keeps_its_key_and_its_row_changes() {
    let mut t = Transcript::new();
    let first = vec![json!({"role": "user", "content": "look"}), read_call("toolu_1"), read_result("toolu_1", image("AAAA"))];
    t.apply_history(&first);
    let before = tool_row(&t, "toolu_1").clone();
    // The daemon retires it: the same place, its word.
    let retired = vec![first[0].clone(), first[1].clone(), read_result("toolu_1", json!({"type": "text", "text": OMITTED}))];
    t.apply_update(&HistoryUpdate::Replace { messages: retired.clone() }).unwrap();
    let after = tool_row(&t, "toolu_1").clone();
    assert_eq!(keys(&after), ["toolu_1#0"]);
    assert!(matches!(after.images.as_deref().unwrap()[0].source, ImageSource::Omitted));
    assert_eq!(after.id, before.id);
    assert_ne!(after.rev, before.rev, "its image went: changed");
    // Folded again as it is: the same rev (nothing to draw again).
    t.apply_update(&HistoryUpdate::Replace { messages: retired }).unwrap();
    assert_eq!(tool_row(&t, "toolu_1").rev, after.rev);
    assert!(OMITTED.starts_with(IMAGE_OMITTED));
}

#[test]
fn a_reads_summary_with_no_image_left_is_retired() {
    let mut t = Transcript::new();
    let gone = json!({"role": "user", "content": [{"type": "tool_result", "tool_use_id": "toolu_1",
        "content": "Image: /w/shot.png (800x600, image/png, 12 KB)"}]});
    t.apply_history(&[read_call("toolu_1"), gone]);
    let row = tool_row(&t, "toolu_1");
    assert_eq!(keys(row), ["toolu_1#0"]);
    assert!(matches!(row.images.as_deref().unwrap()[0].source, ImageSource::Omitted));
    // Another tool's text saying so is not an image.
    let mut t = Transcript::new();
    let bash = json!({"role": "assistant", "content": [{"type": "tool_use", "id": "b", "name": "bash", "input": {"command": "echo"}}]});
    let said = json!({"role": "user", "content": [{"type": "tool_result", "tool_use_id": "b", "content": "Image: /w/x.png (1x1, image/png, 1 KB)"}]});
    t.apply_history(&[bash, said]);
    assert!(tool_row(&t, "b").images.is_none());
}

#[test]
fn a_users_images_are_on_its_row_and_never_its_text() {
    let mut t = Transcript::new();
    t.apply_history(&[
        json!({"role": "user", "content": [image("AAAA"), {"type": "text", "text": "this one"}, image("BBBB")]}),
        json!({"role": "assistant", "content": "ok"}),
        // An image alone: a row of its own.
        json!({"role": "user", "content": [image("CCCC")]}),
        json!({"role": "assistant", "content": "ok"}),
        // Retired: its place, never its words in the message.
        json!({"role": "user", "content": [{"type": "text", "text": OMITTED}, {"type": "text", "text": "and this"}]}),
        // A URL source: kept as its URL.
        json!({"role": "user", "content": [{"type": "image", "source": {"type": "url", "url": "https://x/y.png"}}, {"type": "text", "text": "u"}]}),
    ]);
    let users: Vec<&Item> = t.items().iter().filter(|i| i.kind == ItemKind::User).collect();
    assert_eq!(users.len(), 4);
    assert_eq!(users[0].text, "this one");
    assert_eq!(keys(users[0]), ["@0#0", "@0#1"], "keyed by its message's place (no journal, no session here)");
    assert_eq!((users[1].text.as_str(), keys(users[1])), ("", vec!["@2#0".to_string()]));
    assert_eq!(users[2].text, "and this", "the retired image's words are not the message's");
    assert!(matches!(users[2].images.as_deref().unwrap()[0].source, ImageSource::Omitted));
    match &users[3].images.as_deref().unwrap()[0].source {
        ImageSource::Url(u) => assert_eq!(&**u, "https://x/y.png"),
        other => panic!("{other:?}"),
    }
    // A message of tool results has its images in them: no row of its own.
    let mut t = Transcript::new();
    t.apply_history(&[
        read_call("r"),
        json!({"role": "user", "content": [
        {"type": "tool_result", "tool_use_id": "r", "content": [image("AAAA")]}, image("BBBB")]}),
    ]);
    assert!(t.items().iter().all(|i| i.kind != ItemKind::User));
    assert_eq!(keys(tool_row(&t, "r")), ["r#0"]);
}

#[test]
fn a_users_image_is_keyed_by_its_place_in_the_whole_history() {
    // Each round's user image appended: keyed by its message's index in
    // the whole history, never in its round (two rounds' images are two).
    let mut t = Transcript::new();
    t.apply_history(&[json!({"role": "user", "content": [image("AAAA")]}), json!({"role": "assistant", "content": "ok"})]);
    let round = |data: &str| vec![json!({"role": "user", "content": [image(data)]}), json!({"role": "assistant", "content": "ok"})];
    t.apply_update(&HistoryUpdate::Append { base_len: 2, messages: round("BBBB") }).unwrap();
    t.apply_update(&HistoryUpdate::Append { base_len: 4, messages: round("CCCC") }).unwrap();
    let users: Vec<Vec<String>> = t.items().iter().filter(|i| i.kind == ItemKind::User).map(keys).collect();
    assert_eq!(users, [["@0#0"], ["@2#0"], ["@4#0"]]);
}

#[test]
fn every_image_of_a_result_in_order() {
    let mut t = Transcript::new();
    t.apply_history(&[
        read_call("s"),
        json!({"role": "user", "content": [{"type": "tool_result", "tool_use_id": "s", "content": [
            {"type": "text", "text": "2 shots"}, image("AAAA"), {"type": "text", "text": OMITTED}, image("CCCC")]}]}),
    ]);
    let row = tool_row(&t, "s");
    assert_eq!(keys(row), ["s#0", "s#1", "s#2"]);
    let kinds: Vec<bool> = row.images.as_deref().unwrap().iter().map(|b| matches!(b.source, ImageSource::Omitted)).collect();
    assert_eq!(kinds, [false, true, false]);
    // Its text is the result's, as before.
    assert!(row.tool.as_ref().unwrap().result.starts_with("2 shots"));
}

#[test]
fn the_hash_is_of_the_whole_source() {
    let a = "A".repeat(4096);
    let mut b = a.clone();
    b.replace_range(2000..2001, "B");
    assert_eq!(image_hash(&a), image_hash(&a.clone()));
    assert_ne!(image_hash(&a), image_hash(&b), "one character in the middle");
    assert_ne!(image_hash("AAAA"), image_hash("AAAAAAAA"), "its length");
    assert_ne!(image_hash("AAAAAAAAB"), image_hash("AAAAAAAAC"), "its tail");
}
