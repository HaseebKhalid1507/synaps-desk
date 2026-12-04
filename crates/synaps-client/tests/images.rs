//! A transcript's images (synaps-desk images): a read's image and a user
//! message's are on their rows, from the history, keyed so that the daemon
//! retiring one (its exact words in its place) leaves the same key, and
//! what was there is the image last seen in that place, never another; a
//! source this client cannot read is unavailable, never retired; a live
//! result has none until its round's history lands.

use serde_json::{Value, json};
use synaps_client::HistoryUpdate;
use synaps_client::protocol::decode_event;
use synaps_client::transcript::{Gone, IMAGE_RETIRED, IMAGE_UNSENDABLE, ImageSource, Item, ItemKind, Transcript, image_hash};

const OMITTED: &str = "[Image omitted from this request by history retention. Re-read the file if needed.]";

/// A user message's image key: no journal or session here, its place, its words' hash, its own place.
fn user_key(at: usize, words: &str, n: usize) -> String {
    format!("@{at}:{:08x}#{n}", image_hash(words) as u32)
}

fn source(i: &Item, n: usize) -> ImageSource {
    i.images.as_deref().expect("its images")[n].source.clone()
}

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
    assert_eq!(source(&after, 0), ImageSource::Gone { why: Gone::Retired, was: Some(image_hash("AAAA")) }, "what was there");
    assert_eq!(after.id, before.id);
    assert_ne!(after.rev, before.rev, "its image went: changed");
    // Folded again as it is: the same rev (nothing to draw again).
    t.apply_update(&HistoryUpdate::Replace { messages: retired }).unwrap();
    assert_eq!(tool_row(&t, "toolu_1").rev, after.rev);
    assert_eq!(OMITTED, IMAGE_RETIRED);
}

#[test]
fn a_reads_summary_with_no_image_is_missing() {
    let mut t = Transcript::new();
    let gone = json!({"role": "user", "content": [{"type": "tool_result", "tool_use_id": "toolu_1",
        "content": "Image: /w/shot.png (800x600, image/png, 12 KB)"}]});
    t.apply_history(&[read_call("toolu_1"), gone]);
    let row = tool_row(&t, "toolu_1");
    assert_eq!(keys(row), ["toolu_1#0"]);
    assert_eq!(source(row, 0), ImageSource::Gone { why: Gone::Missing, was: None }, "missing, never said retired");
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
    assert_eq!(keys(users[0]), [user_key(0, "this one", 0), user_key(0, "this one", 1)], "keyed by its message's place and words");
    assert_eq!((users[1].text.as_str(), keys(users[1])), ("", vec![user_key(2, "", 0)]));
    assert_eq!(users[2].text, "and this", "the retired image's words are not the message's");
    assert_eq!(keys(users[2]), [user_key(4, "and this", 0)], "the daemon's words are not its words either");
    assert_eq!(source(users[2], 0), ImageSource::Gone { why: Gone::Retired, was: None });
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
    assert_eq!(users, [[user_key(0, "", 0)], [user_key(2, "", 0)], [user_key(4, "", 0)]]);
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
    let kinds: Vec<bool> = row.images.as_deref().unwrap().iter().map(|b| matches!(b.source, ImageSource::Gone { .. })).collect();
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

/// Shady #155 P2-06: only the daemon's exact words are an image gone, each
/// its reason; a source this client cannot read is unavailable, said why;
/// a person's words that merely start so are their words.
#[test]
fn only_the_daemons_exact_words_are_an_image_gone() {
    let mut t = Transcript::new();
    let said = "[Image omitted because I cropped it; see the second one]";
    t.apply_history(&[
        json!({"role": "user", "content": [{"type": "text", "text": said}, image("AAAA")]}),
        json!({"role": "assistant", "content": "ok"}),
        json!({"role": "user", "content": [
            {"type": "image", "source": {"type": "file", "file_id": "f_1"}},
            {"type": "image", "source": {"type": "base64", "media_type": "image/png"}},
            {"type": "image", "source": {"type": "url"}},
            {"type": "image", "source": {"type": "a\u{7}very-long-kind-of-source-nobody-has-heard-of-yet"}},
            {"type": "text", "text": IMAGE_UNSENDABLE},
            {"type": "text", "text": "four"}]}),
    ]);
    let users: Vec<&Item> = t.items().iter().filter(|i| i.kind == ItemKind::User).collect();
    assert_eq!(users[0].text, said, "a person's words stay theirs");
    assert_eq!(keys(users[0]), [user_key(0, said, 0)], "and take no image's place");
    let kinds: Vec<ImageSource> = users[1].images.as_deref().unwrap().iter().map(|b| b.source.clone()).collect();
    assert_eq!(
        kinds,
        [
            ImageSource::Gone { why: Gone::Unsupported("file".into()), was: None },
            ImageSource::Gone { why: Gone::NoData, was: None },
            ImageSource::Gone { why: Gone::NoData, was: None },
            ImageSource::Gone { why: Gone::Unsupported("avery-long-kind-of-source-nobody".into()), was: None },
            ImageSource::Gone { why: Gone::Unsendable, was: None },
        ]
    );
    assert_eq!(users[1].text, "four");
    // A tool's text that starts so is its text.
    let mut t = Transcript::new();
    t.apply_history(&[
        read_call("s"),
        json!({"role": "user", "content": [{"type": "tool_result", "tool_use_id": "s", "content": [
            {"type": "text", "text": "[Image omitted"}, {"type": "text", "text": "done"}]}]}),
    ]);
    assert!(tool_row(&t, "s").images.is_none());
}

/// Shady #155 P2-03: an image gone was the image last seen in its place,
/// and only that one: another image in between, a URL in between, another
/// message in its place (a rewind, a compaction), a new transcript (a
/// resume after a restart): never the first.
#[test]
fn an_image_gone_was_the_last_image_seen_in_its_place() {
    let retired = || json!({"type": "text", "text": OMITTED});
    let replace = |t: &mut Transcript, m: Vec<Value>| t.apply_update(&HistoryUpdate::Replace { messages: m }).unwrap();
    let ask = json!({"role": "user", "content": "look"});
    let was = |t: &Transcript| match source(tool_row(t, "r"), 0) {
        ImageSource::Gone { was, .. } => was,
        other => panic!("{other:?}"),
    };
    // A, then B in its place (never drawn), then gone: B.
    let mut t = Transcript::new();
    replace(&mut t, vec![ask.clone(), read_call("r"), read_result("r", image("AAAA"))]);
    replace(&mut t, vec![ask.clone(), read_call("r"), read_result("r", image("BBBB"))]);
    replace(&mut t, vec![ask.clone(), read_call("r"), read_result("r", retired())]);
    assert_eq!(was(&t), Some(image_hash("BBBB")));
    // A, then a URL in its place, then gone: none.
    let url = json!({"type": "image", "source": {"type": "url", "url": "https://x/y.png"}});
    let mut t = Transcript::new();
    replace(&mut t, vec![ask.clone(), read_call("r"), read_result("r", image("AAAA"))]);
    replace(&mut t, vec![ask.clone(), read_call("r"), read_result("r", url)]);
    replace(&mut t, vec![ask.clone(), read_call("r"), read_result("r", retired())]);
    assert_eq!(was(&t), None);
    // A compaction: the same call's image, gone, was its own.
    let mut t = Transcript::new();
    replace(&mut t, vec![ask.clone(), read_call("r"), read_result("r", image("AAAA"))]);
    replace(&mut t, vec![json!({"role": "user", "content": "Summary of the earlier talk."}), read_call("r"), read_result("r", retired())]);
    assert_eq!(was(&t), Some(image_hash("AAAA")));
    // The history keeps only a read's summary: missing, and it was the image seen there.
    let summary = json!({"role": "user", "content": [{"type": "tool_result", "tool_use_id": "r",
        "content": "Image: /w/shot.png (800x600, image/png, 12 KB)"}]});
    replace(&mut t, vec![ask.clone(), read_call("r"), summary]);
    assert_eq!(source(tool_row(&t, "r"), 0), ImageSource::Gone { why: Gone::Missing, was: Some(image_hash("AAAA")) });
    // A resume in a new transcript: nothing seen, nothing was.
    let mut t = Transcript::new();
    t.apply_history(&[ask.clone(), read_call("r"), read_result("r", retired())]);
    assert_eq!(was(&t), None);
    // A user's image: a rewind puts another message in its place, gone at once: not the first.
    let user_was = |t: &Transcript| {
        let u = t.items().iter().rev().find(|i| i.kind == ItemKind::User && i.images.is_some()).expect("a user's image");
        (keys(u), source(u, 0))
    };
    let mut t = Transcript::new();
    let ok = json!({"role": "assistant", "content": "ok"});
    replace(&mut t, vec![ask.clone(), ok.clone(), json!({"role": "user", "content": [image("AAAA"), {"type": "text", "text": "this"}]})]);
    replace(&mut t, vec![ask.clone(), ok.clone(), json!({"role": "user", "content": [retired(), {"type": "text", "text": "another"}]})]);
    assert_eq!(user_was(&t), (vec![user_key(2, "another", 0)], ImageSource::Gone { why: Gone::Retired, was: None }));
    // The same message retired in its place: its own image.
    let mut t = Transcript::new();
    replace(&mut t, vec![ask.clone(), ok.clone(), json!({"role": "user", "content": [image("AAAA"), {"type": "text", "text": "this"}]})]);
    replace(&mut t, vec![ask.clone(), ok.clone(), json!({"role": "user", "content": [retired(), {"type": "text", "text": "this"}]})]);
    assert_eq!(user_was(&t).1, ImageSource::Gone { why: Gone::Retired, was: Some(image_hash("AAAA")) });
    // A compaction moves a user's message: another place, nothing was.
    replace(&mut t, vec![json!({"role": "user", "content": [retired(), {"type": "text", "text": "this"}]})]);
    assert_eq!(user_was(&t), (vec![user_key(0, "this", 0)], ImageSource::Gone { why: Gone::Retired, was: None }));
}

/// The image places a transcript remembers are bounded: past the bound it
/// forgets them all, and an image gone then was none (unavailable, never
/// another).
#[test]
fn the_places_remembered_are_bounded() {
    let n = 4097;
    let result =
        |block: Value| json!({"role": "user", "content": [{"type": "tool_result", "tool_use_id": "s", "content": vec![block; n]}]});
    let mut t = Transcript::new();
    t.apply_history(&[read_call("s"), result(image("AAAA"))]);
    t.apply_update(&HistoryUpdate::Replace { messages: vec![read_call("s"), result(json!({"type": "text", "text": OMITTED}))] }).unwrap();
    let row = tool_row(&t, "s");
    assert_eq!(row.images.as_deref().unwrap().len(), n);
    assert_eq!(source(row, 0), ImageSource::Gone { why: Gone::Retired, was: None }, "forgotten past the bound");
}

/// Shady #155 R2-03: a place gone from the history forgets its image, and
/// a conversation cleared or resumed in this transcript starts with none:
/// an image there, then none (or the history cut before it), then gone in
/// the same place with the same words, was none; so was a call of the same
/// id in the next conversation. A compaction keeps the same call's own.
#[test]
fn a_place_gone_or_a_conversation_swapped_forgets_its_image() {
    let retired = || json!({"type": "text", "text": OMITTED});
    let replace = |t: &mut Transcript, m: Vec<Value>| t.apply_update(&HistoryUpdate::Replace { messages: m }).unwrap();
    let ask = json!({"role": "user", "content": "look"});
    let ok = json!({"role": "assistant", "content": "ok"});
    let user = |first: Value| json!({"role": "user", "content": [first, {"type": "text", "text": "this"}]});
    let user_source = |t: &Transcript| {
        let u = t.items().iter().rev().find(|i| i.kind == ItemKind::User && i.images.is_some()).expect("a user's image");
        source(u, 0)
    };
    let was = |t: &Transcript| match source(tool_row(t, "r"), 0) {
        ImageSource::Gone { was, .. } => was,
        other => panic!("{other:?}"),
    };
    let nothing = ImageSource::Gone { why: Gone::Retired, was: None };
    // A user's image, then the same words with none, then gone: none.
    let mut t = Transcript::new();
    replace(&mut t, vec![ask.clone(), ok.clone(), user(image("AAAA"))]);
    replace(&mut t, vec![ask.clone(), ok.clone(), json!({"role": "user", "content": "this"})]);
    replace(&mut t, vec![ask.clone(), ok.clone(), user(retired())]);
    assert_eq!(user_source(&t), nothing, "its place had none in between");
    // The history cut before it, then the same message there, gone: none.
    let mut t = Transcript::new();
    replace(&mut t, vec![ask.clone(), ok.clone(), user(image("AAAA"))]);
    replace(&mut t, vec![ask.clone(), ok.clone()]);
    replace(&mut t, vec![ask.clone(), ok.clone(), user(retired())]);
    assert_eq!(user_source(&t), nothing, "cut before it");
    // A call's image, then its result with none, then gone: none.
    let bare = json!({"role": "user", "content": [{"type": "tool_result", "tool_use_id": "r", "content": "done"}]});
    let mut t = Transcript::new();
    replace(&mut t, vec![ask.clone(), read_call("r"), read_result("r", image("AAAA"))]);
    replace(&mut t, vec![ask.clone(), read_call("r"), bare]);
    replace(&mut t, vec![ask.clone(), read_call("r"), read_result("r", retired())]);
    assert_eq!(was(&t), None, "its result had none in between");
    // Kept while its place stays: the same call's own, across a compaction.
    let mut t = Transcript::new();
    replace(&mut t, vec![ask.clone(), read_call("r"), read_result("r", image("AAAA"))]);
    replace(&mut t, vec![ask.clone(), read_call("r"), read_result("r", image("AAAA"))]);
    t.apply(&ev(json!({"ev": "compaction_applied", "session_id": "j-1", "msg_count": 2})));
    replace(&mut t, vec![json!({"role": "user", "content": "Summary."}), read_call("r"), read_result("r", retired())]);
    assert_eq!(was(&t), Some(image_hash("AAAA")), "a compaction keeps the call's own");
    // Gone, then gone again: still its own.
    replace(&mut t, vec![json!({"role": "user", "content": "Summary."}), read_call("r"), read_result("r", retired())]);
    assert_eq!(was(&t), Some(image_hash("AAAA")), "gone twice");
    // Its place gone, then back by an append, gone: none.
    let mut t = Transcript::new();
    replace(&mut t, vec![ask.clone(), read_call("r"), read_result("r", image("AAAA"))]);
    replace(&mut t, vec![ask.clone()]);
    t.apply_update(&HistoryUpdate::Append { base_len: 1, messages: vec![read_call("r"), read_result("r", retired())] }).unwrap();
    assert_eq!(was(&t), None, "back by an append");
    // Cleared or resumed here: the next conversation's call `r`, gone, was none.
    for swap in [
        json!({"ev": "cleared", "session_id": "j-2"}),
        json!({"ev": "resumed", "id": 7, "old_id": "j-1", "new_id": "j-3", "via": null, "clamp_notice": null}),
    ] {
        let mut t = Transcript::new();
        replace(&mut t, vec![ask.clone(), read_call("r"), read_result("r", image("AAAA"))]);
        t.apply(&ev(swap.clone()));
        replace(&mut t, vec![json!({"role": "user", "content": "another"}), read_call("r"), read_result("r", retired())]);
        assert_eq!(was(&t), None, "after {swap}");
    }
}
