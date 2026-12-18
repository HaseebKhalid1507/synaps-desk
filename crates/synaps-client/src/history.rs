//! Keeping a `Full`-mode history mirror honest, as Synaps'
//! `SocketTransport::absorb` does.
//!
//! The daemon sends the whole `api_messages` in `Attached` and in every
//! `Stream(MessageHistory)`, and after any change a `Conversation` digest
//! (`messages_len` + FNV-1a `messages_hash`). `/clear`, `/resume` and
//! compaction send *only* the digest: a client that does not compare it
//! keeps showing the old conversation, or splices two together.
//!
//! [`HistoryMirror`] keeps the length and the running hash (not the
//! messages), classifies each new history as an append or a replacement,
//! and says when a digest means "re-query `Messages`".

use std::collections::HashMap;
use std::sync::Arc;

use cards_spec::block::Generation;
use serde_json::Value;

use crate::protocol::ConversationDigest;

pub(crate) const FNV_OFFSET: u64 = 0xcbf2_9ce4_8422_2325;
const FNV_PRIME: u64 = 0x0000_0100_0000_01b3;

/// Feed `messages` into a running FNV-1a 64 state, as `wire::messages_hash`
/// does: each message's canonical JSON, then `0x1f`.
pub(crate) fn feed(h: u64, messages: &[Value]) -> u64 {
    messages.iter().fold(h, feed_one)
}

/// [`feed`] of one message.
fn feed_one(mut h: u64, m: &Value) -> u64 {
    if let Ok(bytes) = serde_json::to_vec(m) {
        HASHED.with(|n| n.set(n.get() + bytes.len() as u64));
        for b in bytes {
            h ^= b as u64;
            h = h.wrapping_mul(FNV_PRIME);
        }
    }
    h ^= 0x1f;
    h.wrapping_mul(FNV_PRIME)
}

/// A whole history's hash, with the state at each message boundary as it
/// went (`bounds[k]`: the hash of the first `k` messages; `bounds[0]` the
/// empty history's, the last the whole's). The same pass as
/// [`messages_hash`], no second one (`retained-output.md` §4 rule 5).
fn bounds(messages: &[Value]) -> Arc<[u64]> {
    let mut out = Vec::with_capacity(messages.len() + 1);
    out.push(FNV_OFFSET);
    let mut h = FNV_OFFSET;
    for m in messages {
        h = feed_one(h, m);
        out.push(h);
    }
    out.into()
}

/// `wire::messages_hash`. The daemon serialises maps in sorted key order
/// (its `serde_json` has no `preserve_order`). A parsed message
/// re-serialises sorted here too, or, with `preserve_order` on, in the
/// order it arrived, which is that sorted order: the bytes match either
/// way. Floats parse with `float_roundtrip`, as the daemon's do.
pub fn messages_hash(messages: &[Value]) -> u64 {
    feed(FNV_OFFSET, messages)
}

/// Bytes of messages' JSON [`messages_hash`] (and the mirror) fed on this
/// thread (tests: the UI thread hashes none of a history the client's
/// reader hashed).
pub fn hashed_here() -> u64 {
    HASHED.with(std::cell::Cell::get)
}

thread_local! {
    static HASHED: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

/// What the client's reader hashed of a history update or an attach's
/// history, off the UI thread (`Event::History`, `Attached::hashed`): the
/// transcript takes them from here instead of hashing the messages again
/// (its mirror's hash: their JSON a byte at a time, 72 ms for a 44 MB
/// message; their first's generation: its canonical JSON's SHA-256; each
/// image's body, copied and hashed: 3 ms for 8 MiB). All of it or none: a
/// handover the mirror refuses (fed onto another hash, of another length)
/// is worked out here whole.
///
/// # Its contract: made from the messages it goes with
///
/// A `Hashed` is the producer's word, trusted in process, not checked
/// against the messages it's handed over with (Shady #191, finding 1). It
/// must be made from exactly those messages, unchanged since: the reader
/// makes one from each update it emits (`Hashed::of` on an attach's
/// history or a resync's replacement, [`ImageBodies::of`] on an append's
/// messages at their place in the history), and the two travel together
/// (`Event::History`'s `update` and `hashed`, `Attached`'s history and
/// `hashed`). Nothing downstream proves the pairing: the mirror takes its
/// hash when `onto` and `len` fit its own (the prefix it was fed onto, the
/// length it makes), never reading the messages; the fold takes the image
/// body at a block's place when [`ImageBody::is`] passes, which compares
/// its length and its ends only. Paired with other messages (a body from a
/// cache keyed by call, another update's, messages changed after it was
/// made), its hash and its bodies are taken as theirs: a stale image under
/// a correct conversation hash. Never make one from anything but the
/// messages it goes with, never change those after, and never reuse one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Hashed {
    /// The history's length after it.
    pub len: usize,
    /// The hash its messages were fed onto: an append's prefix's, a
    /// replacement's the empty history's ([`messages_hash`] of none).
    pub onto: u64,
    /// The whole history's hash after it.
    pub hash: u64,
    /// The history's first message's block generation
    /// (`cards_spec::block::Generation::of`), when it holds the first
    /// message (a replacement, an append onto nothing); else `None`.
    pub first: Option<Generation>,
    /// Its messages' base64 image bodies, each read here ([`ImageBodies`]).
    pub images: ImageBodies,
    /// A whole history's state at each message boundary, recorded as it
    /// was hashed (`prefixes[k]`: the hash of its first `k` messages, so
    /// `len + 1` of them); `None` for an append, whose `onto` says its
    /// prefix's. What proves a replacement's prefix unchanged ([`PrefixProof`]).
    pub prefixes: Option<Arc<[u64]>>,
}

impl Hashed {
    /// What the reader hashed of a whole history, `messages`.
    pub fn of(messages: &[Value]) -> Self {
        let prefixes = bounds(messages);
        Self {
            len: messages.len(),
            onto: FNV_OFFSET,
            hash: prefixes[messages.len()],
            first: first_generation(messages),
            images: ImageBodies::of(messages, 0),
            prefixes: None,
        }
    }

    /// Its prefix proof, cloned out before the transcript takes it: an
    /// `Arc` and three integers.
    pub fn proof(&self) -> PrefixProof {
        PrefixProof { len: self.len, onto: self.onto, hash: self.hash, prefixes: self.prefixes.clone() }
    }
}

/// What the client's reader proved of a history update, as it was sent and
/// before anything took from it ([`Hashed::proof`]): the hash it was fed
/// onto, its length and hash after, and, for a whole history, the hash at
/// each message boundary. The desk's retained-output index takes it
/// instead of hashing messages (`retained-output.md` §4 rule 5): what it
/// was given may have lost its text to the transcript by then. Paired with
/// its update by [`Hashed`]'s contract.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PrefixProof {
    pub len: usize,
    pub onto: u64,
    pub hash: u64,
    pub prefixes: Option<Arc<[u64]>>,
}

impl PrefixProof {
    /// The hash of the first `k` messages of the whole history it proves,
    /// if it's one (fed onto nothing) whose boundaries are all there and
    /// agree with its own ends, and `k` is within it. Checked before a
    /// boundary is read: a proof of another shape proves nothing.
    pub fn prefix(&self, k: usize) -> Option<u64> {
        let b = self.prefixes.as_deref()?;
        let whole = self.onto == FNV_OFFSET && b.len() == self.len + 1 && b[0] == FNV_OFFSET && b[self.len] == self.hash;
        whole.then(|| b.get(k).copied()).flatten()
    }
}

/// A base64 image's body, read by the client's reader: its data, shared,
/// and its [`crate::transcript::image_hash`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImageBody {
    pub data: Arc<str>,
    pub hash: u64,
}

impl ImageBody {
    /// Whether this may be `data`'s body: its length, and its ends (the
    /// first and last [`IMAGE_ENDS`] bytes), are `data`'s. A sanity check
    /// against a body at the wrong place, not equality: a body of the same
    /// length that differs only between its ends passes. That it is
    /// `data`'s is [`Hashed`]'s contract (made from the messages `data` is
    /// in), which a full comparison here would only spend the UI thread on.
    pub fn is(&self, data: &str) -> bool {
        let (a, b) = (self.data.as_bytes(), data.as_bytes());
        let n = IMAGE_ENDS.min(a.len());
        a.len() == b.len() && a[..n] == b[..n] && a[a.len() - n..] == b[b.len() - n..]
    }
}

/// The bytes at each end of an image's body [`ImageBody::is`] compares.
pub const IMAGE_ENDS: usize = 64;

/// Where an image block is in a history: its message's index, its
/// block's in the message, and, in a `tool_result`'s content, its part's
/// there (`None`: the block is the image).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct ImagePlace {
    pub message: usize,
    pub block: usize,
    pub part: Option<usize>,
}

/// The base64 image bodies of a history update's messages, by place
/// ([`ImagePlace`]): each copied once into its shared data and hashed by
/// the client's reader, off the UI thread, so the transcript's fold
/// takes it from here. `None`: no image.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ImageBodies(Option<Arc<HashMap<ImagePlace, ImageBody>>>);

impl ImageBodies {
    /// The image bodies of `messages`, the history's from index `from` on:
    /// a message's own image blocks, and those in its `tool_result`s'
    /// content (as the transcript's fold reads them).
    pub fn of(messages: &[Value], from: usize) -> Self {
        let mut out = HashMap::new();
        let mut put = |place: ImagePlace, b: &Value| {
            if let Some(d) = base64_image(b) {
                out.insert(place, ImageBody { data: Arc::from(d), hash: crate::transcript::image_hash(d) });
            }
        };
        for (i, m) in messages.iter().enumerate() {
            for (block, b) in m.get("content").and_then(Value::as_array).into_iter().flatten().enumerate() {
                let message = from + i;
                put(ImagePlace { message, block, part: None }, b);
                if b.get("type").and_then(Value::as_str) == Some("tool_result") {
                    for (part, p) in b.get("content").and_then(Value::as_array).into_iter().flatten().enumerate() {
                        put(ImagePlace { message, block, part: Some(part) }, p);
                    }
                }
            }
        }
        Self((!out.is_empty()).then(|| Arc::new(out)))
    }

    /// The body at `place`, if it passes [`ImageBody::is`] against `data`
    /// (its length and ends): `data`'s by [`Hashed`]'s contract, not by
    /// this check.
    pub fn get(&self, place: ImagePlace, data: &str) -> Option<&ImageBody> {
        self.0.as_ref()?.get(&place).filter(|b| b.is(data))
    }
}

/// An `image` block's base64 data, if it has one.
fn base64_image(b: &Value) -> Option<&str> {
    let src = b.get("source").filter(|_| b.get("type").and_then(Value::as_str) == Some("image"))?;
    (src.get("type").and_then(Value::as_str) == Some("base64")).then(|| src.get("data").and_then(Value::as_str)).flatten()
}

/// `messages`' first one's block generation ([`Hashed::first`]).
pub fn first_generation(messages: &[Value]) -> Option<Generation> {
    messages.first().map(|m| {
        GENERATIONS.with(|n| n.set(n.get() + 1));
        Generation::of(m)
    })
}

/// First messages' generations [`first_generation`] worked out on this
/// thread (tests: the UI thread works out none the reader did).
pub fn generations_here() -> u64 {
    GENERATIONS.with(std::cell::Cell::get)
}

thread_local! {
    static GENERATIONS: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

/// How the folded history changes. Crosses to the UI instead of the raw
/// `MessageHistory`, so the already-folded prefix never does.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub enum HistoryUpdate {
    /// `messages` follow the first `base_len` messages, which are unchanged.
    Append { base_len: usize, messages: Vec<Value> },
    /// The whole history is `messages` (clear, resume, compaction, a rewrite
    /// that kept or grew the length, or a resync).
    Replace { messages: Vec<Value> },
}

impl HistoryUpdate {
    /// The history length after this update.
    pub fn len(&self) -> usize {
        match self {
            Self::Append { base_len, messages } => base_len + messages.len(),
            Self::Replace { messages } => messages.len(),
        }
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

/// Length + running hash of the messages a consumer has folded.
#[derive(Debug, Clone)]
pub struct HistoryMirror {
    len: usize,
    hash: u64,
    /// Cleared when a fresh `Messages` result still disagrees with the
    /// digest on the hash alone: then digests are compared by length only
    /// (rather than re-querying on every round) and every history is a
    /// `Replace` (as `absorb` does), until a digest matches by hash again.
    hash_ok: bool,
}

impl Default for HistoryMirror {
    fn default() -> Self {
        Self { len: 0, hash: FNV_OFFSET, hash_ok: true }
    }
}

impl HistoryMirror {
    pub fn new(messages: &[Value]) -> Self {
        let mut m = Self::default();
        m.reset(messages);
        m
    }

    pub fn len(&self) -> usize {
        self.len
    }

    pub fn is_empty(&self) -> bool {
        self.len == 0
    }

    pub fn hash(&self) -> u64 {
        self.hash
    }

    pub fn hash_trusted(&self) -> bool {
        self.hash_ok
    }

    pub fn reset(&mut self, messages: &[Value]) {
        self.len = messages.len();
        self.hash = messages_hash(messages);
    }

    /// [`HistoryMirror::reset`], its boundaries kept ([`Hashed::prefixes`]).
    fn reset_bounds(&mut self, messages: &[Value]) -> Arc<[u64]> {
        let b = bounds(messages);
        self.len = messages.len();
        self.hash = b[messages.len()];
        b
    }

    /// `messages` follow the ones mirrored (an [`HistoryUpdate::Append`]).
    pub fn append(&mut self, messages: &[Value]) {
        self.len += messages.len();
        self.hash = feed(self.hash, messages);
    }

    /// The mirror of a history of `len` messages whose hash is `hash`,
    /// worked out elsewhere (the client's reader, [`Hashed`]).
    pub fn hashed(len: usize, hash: u64) -> Self {
        Self { len, hash, hash_ok: true }
    }

    /// [`HistoryMirror::append`], its hash taken from `hashed` when it was
    /// fed onto this mirror's and ends where these messages do; else
    /// worked out here. Whether it was taken: what else the reader worked
    /// out is taken with it or not at all.
    pub fn append_hashed(&mut self, messages: &[Value], hashed: Option<&Hashed>) -> bool {
        match hashed {
            Some(h) if h.onto == self.hash && h.len == self.len + messages.len() => {
                self.len = h.len;
                self.hash = h.hash;
                true
            }
            _ => {
                self.append(messages);
                false
            }
        }
    }

    /// [`HistoryMirror::replaced`], its hash taken from `hashed` when it
    /// is a whole history's of these messages' length; else worked out
    /// here. Whether it was taken, as [`HistoryMirror::append_hashed`].
    pub fn replaced_hashed(&mut self, messages: &[Value], digest: Option<&ConversationDigest>, hashed: Option<&Hashed>) -> bool {
        match hashed {
            Some(h) if h.onto == FNV_OFFSET && h.len == messages.len() => {
                self.len = h.len;
                self.hash = h.hash;
                self.distrust_if(digest);
                true
            }
            _ => {
                self.replaced(messages, digest);
                false
            }
        }
    }

    /// [`HistoryMirror::update`], with what it hashed ([`Hashed`]): a
    /// replacement's boundaries recorded as it's hashed.
    pub fn update_hashed(&mut self, messages: Vec<Value>) -> (HistoryUpdate, Hashed) {
        let onto = self.hash;
        let (update, _) = self.classify(messages);
        let prefixes = None;
        let (onto, first, images) = match &update {
            HistoryUpdate::Append { base_len, messages } => {
                (onto, if *base_len == 0 { first_generation(messages) } else { None }, ImageBodies::of(messages, *base_len))
            }
            HistoryUpdate::Replace { messages } => (FNV_OFFSET, first_generation(messages), ImageBodies::of(messages, 0)),
        };
        (update, Hashed { len: self.len, onto, hash: self.hash, first, images, prefixes })
    }

    /// [`HistoryMirror::resynced`], with what it hashed ([`Hashed`]), its
    /// boundaries recorded as it's hashed.
    pub fn resynced_hashed(&mut self, messages: Vec<Value>, digest: Option<&ConversationDigest>) -> (HistoryUpdate, Hashed) {
        let (first, images) = (first_generation(&messages), ImageBodies::of(&messages, 0));
        let prefixes = self.reset_bounds(&messages);
        self.distrust_if(digest);
        let update = HistoryUpdate::Replace { messages };
        let _ = prefixes;
        (update, Hashed { len: self.len, onto: FNV_OFFSET, hash: self.hash, first, images, prefixes: None })
    }

    /// Whether `digest` describes the mirrored messages, as
    /// [`HistoryMirror::matches`] says, without re-arming a distrusted
    /// hash.
    pub fn agrees(&self, digest: &ConversationDigest) -> bool {
        digest.messages_len == self.len && (!self.hash_ok || digest.messages_hash == self.hash)
    }

    /// Classify a full `MessageHistory`: an append when its first `len`
    /// messages hash to the mirror's state, else a replacement. While the
    /// hash is distrusted nothing can be told apart: always a replacement.
    pub fn update(&mut self, messages: Vec<Value>) -> HistoryUpdate {
        self.classify(messages).0
    }

    /// [`HistoryMirror::update`], with a replacement's boundaries.
    fn classify(&mut self, mut messages: Vec<Value>) -> (HistoryUpdate, Option<Arc<[u64]>>) {
        if self.hash_ok && messages.len() >= self.len {
            let prefix = feed(FNV_OFFSET, &messages[..self.len]);
            if prefix == self.hash {
                let base_len = self.len;
                let suffix = messages.split_off(base_len);
                self.hash = feed(prefix, &suffix);
                self.len = base_len + suffix.len();
                return (HistoryUpdate::Append { base_len, messages: suffix }, None);
            }
        }
        let prefixes = self.reset_bounds(&messages);
        (HistoryUpdate::Replace { messages }, Some(prefixes))
    }

    /// The result of a `Messages` query for `digest`: always a replacement.
    pub fn resynced(&mut self, messages: Vec<Value>, digest: Option<&ConversationDigest>) -> HistoryUpdate {
        self.replaced(&messages, digest);
        HistoryUpdate::Replace { messages }
    }

    /// The mirror of a whole history `messages` that was asked for after
    /// `digest` ([`HistoryMirror::resynced`], the messages borrowed): one
    /// that still disagrees with it on the hash alone distrusts the hash.
    pub fn replaced(&mut self, messages: &[Value], digest: Option<&ConversationDigest>) {
        self.reset(messages);
        self.distrust_if(digest);
    }

    /// A whole history just mirrored that `digest` (the one it was asked
    /// for after) still disagrees with on the hash alone: the hash is
    /// distrusted.
    fn distrust_if(&mut self, digest: Option<&ConversationDigest>) {
        if let Some(d) = digest
            && d.messages_len == self.len
            && d.messages_hash != self.hash
        {
            self.hash_ok = false;
        }
    }

    /// Whether `digest` describes the mirrored messages. A digest that
    /// matches by hash re-arms a distrusted hash.
    pub fn matches(&mut self, digest: &ConversationDigest) -> bool {
        if digest.messages_len != self.len {
            return false;
        }
        if digest.messages_hash == self.hash {
            self.hash_ok = true;
        }
        !self.hash_ok || digest.messages_hash == self.hash
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    /// Each boundary's hash, worked out one prefix at a time.
    fn by_hand(m: &[Value]) -> Option<Arc<[u64]>> {
        Some((0..=m.len()).map(|k| messages_hash(&m[..k])).collect())
    }

    /// The boundaries come out of the pass that hashes the history: the
    /// same bytes fed as [`messages_hash`], not one more.
    #[test]
    fn the_reader_records_each_boundary_in_the_pass_it_hashes() {
        let m = msgs(5);
        let before = hashed_here();
        let whole = messages_hash(&m);
        let once = hashed_here() - before;
        let before = hashed_here();
        let h = Hashed::of(&m);
        assert_eq!(hashed_here() - before, once, "one pass");
        assert_eq!((h.hash, h.prefixes.clone()), (whole, by_hand(&m)));
        let p = h.proof();
        assert_eq!((p.len, p.onto, p.hash, p.prefixes), (5, FNV_OFFSET, whole, by_hand(&m)));
        // A replacement through the mirror records its own; an append none.
        let mut r = HistoryMirror::new(&m[..3]);
        let (_, grown) = r.update_hashed(m.clone());
        assert_eq!(grown.prefixes, None);
        let mut other = m.clone();
        other[1] = json!({"role": "user", "content": "changed"});
        let (_, replaced) = r.update_hashed(other.clone());
        assert_eq!(replaced.prefixes, by_hand(&other));
    }

    /// A proof is read at a boundary only when it's a whole history's,
    /// its boundaries all there and agreeing with its own ends.
    #[test]
    fn a_proof_of_another_shape_proves_no_prefix() {
        let m = msgs(4);
        let good = Hashed::of(&m).proof();
        assert_eq!((0..=4).map(|k| good.prefix(k)).collect::<Vec<_>>(), by_hand(&m).unwrap().iter().map(|&h| Some(h)).collect::<Vec<_>>());
        assert_eq!(good.prefix(5), None, "past its end");
        let bad = [
            PrefixProof { prefixes: None, ..good.clone() },
            PrefixProof { onto: messages_hash(&m[..1]), ..good.clone() },
            PrefixProof { len: 3, ..good.clone() },
            PrefixProof { len: 5, ..good.clone() },
            PrefixProof { hash: good.hash ^ 1, ..good.clone() },
            PrefixProof { prefixes: Some(by_hand(&m).unwrap()[1..].into()), len: 3, ..good.clone() },
            PrefixProof { prefixes: Some(by_hand(&m).unwrap()[..4].into()), ..good.clone() },
        ];
        for p in bad {
            assert_eq!((0..=5).filter_map(|k| p.prefix(k)).count(), 0, "{p:?}");
        }
    }

    fn msgs(n: usize) -> Vec<Value> {
        (0..n).map(|i| json!({"role": if i % 2 == 0 { "user" } else { "assistant" }, "content": format!("m{i}")})).collect()
    }

    #[test]
    fn running_hash_equals_the_whole_hash() {
        let m = msgs(5);
        assert_eq!(feed(feed(FNV_OFFSET, &m[..2]), &m[2..]), messages_hash(&m));
        assert_eq!(messages_hash(&[]), FNV_OFFSET);
    }

    #[test]
    fn appends_and_rewrites_are_told_apart() {
        let mut mirror = HistoryMirror::new(&msgs(2));
        let up = mirror.update(msgs(4));
        assert_eq!(up, HistoryUpdate::Append { base_len: 2, messages: msgs(4)[2..].to_vec() });
        assert_eq!(mirror.len(), 4);
        // Same length, one message rewritten: a replacement.
        let mut other = msgs(4);
        other[1] = json!({"role": "assistant", "content": "rewritten"});
        assert!(matches!(mirror.update(other.clone()), HistoryUpdate::Replace { .. }));
        assert_eq!(mirror.hash(), messages_hash(&other));
        // Longer, but a different conversation: a replacement, not a splice.
        let resumed: Vec<Value> = (0..6).map(|i| json!({"role": "user", "content": format!("other {i}")})).collect();
        assert!(matches!(mirror.update(resumed), HistoryUpdate::Replace { .. }));
        // Shorter: a replacement.
        assert!(matches!(mirror.update(msgs(1)), HistoryUpdate::Replace { .. }));
    }

    #[test]
    fn digest_mismatch_and_hash_distrust() {
        let m = msgs(3);
        let mut mirror = HistoryMirror::new(&m);
        let good = ConversationDigest { messages_len: 3, messages_hash: messages_hash(&m), ..Default::default() };
        assert!(mirror.matches(&good));
        let same_len_other = ConversationDigest { messages_len: 3, messages_hash: 7, ..Default::default() };
        assert!(!mirror.matches(&same_len_other));
        // The re-query returns these messages, yet the hash still disagrees:
        // stop trusting hashes (length only) instead of re-querying forever.
        let _ = mirror.resynced(m.clone(), Some(&same_len_other));
        assert!(!mirror.hash_trusted());
        assert!(mirror.matches(&same_len_other));
        assert!(!mirror.matches(&ConversationDigest { messages_len: 4, ..Default::default() }));
    }

    /// Shady #187's follow-up: a hash the reader worked out ([`Hashed`]) is
    /// taken only onto the hash it was fed onto, to the length it ends at:
    /// then nothing is hashed here; else it's worked out here, as before.
    #[test]
    fn a_hash_handed_over_is_taken_only_onto_its_own() {
        let m = msgs(4);
        let mut reader = HistoryMirror::new(&m[..2]);
        let (up, hashed) = reader.update_hashed(m.clone());
        assert_eq!(
            hashed,
            Hashed {
                len: 4,
                onto: messages_hash(&m[..2]),
                hash: messages_hash(&m),
                first: None,
                images: ImageBodies::default(),
                prefixes: None
            }
        );
        let HistoryUpdate::Append { messages: tail, .. } = &up else { panic!("{up:?}") };
        let mut ui = HistoryMirror::new(&m[..2]);
        let before = hashed_here();
        assert!(ui.append_hashed(tail, Some(&hashed)), "taken");
        assert_eq!((hashed_here() - before, ui.len(), ui.hash()), (0, 4, messages_hash(&m)));
        // Onto another history of that length, or to another length:
        // worked out here.
        let two = [json!("x"), json!("y")];
        for (mut other, h) in [
            (HistoryMirror::new(&two), hashed.clone()),
            (HistoryMirror::new(&m[..2]), Hashed { len: 5, ..hashed.clone() }),
            (HistoryMirror::new(&m[..2]), Hashed { len: 3, ..hashed.clone() }),
        ] {
            let at = other.hash();
            let before = hashed_here();
            assert!(!other.append_hashed(tail, Some(&h)), "{h:?}: refused");
            assert!(hashed_here() > before, "{h:?}");
            assert_eq!((other.len(), other.hash()), (4, feed(at, tail)));
        }
        let mut none = HistoryMirror::new(&m[..2]);
        assert!(!none.append_hashed(tail, None));
        assert_eq!(none.hash(), messages_hash(&m));

        // A replacement: fed onto nothing, taken at its length.
        let three = msgs(3);
        let (up, hashed) = reader.resynced_hashed(three.clone(), None);
        assert_eq!(up, HistoryUpdate::Replace { messages: three.clone() });
        assert_eq!(
            hashed,
            Hashed {
                len: 3,
                onto: FNV_OFFSET,
                hash: messages_hash(&three),
                first: Some(Generation::of(&three[0])),
                images: ImageBodies::default(),
                prefixes: by_hand(&three),
            }
        );
        assert_eq!(hashed, Hashed::of(&three));
        let before = hashed_here();
        assert!(ui.replaced_hashed(&three, None, Some(&hashed)), "taken");
        assert_eq!((hashed_here() - before, ui.len(), ui.hash()), (0, 3, messages_hash(&three)));
        for h in [Hashed { onto: 7, ..hashed.clone() }, Hashed { len: 2, ..hashed.clone() }, Hashed { len: 4, ..hashed.clone() }] {
            let mut other = HistoryMirror::new(&m);
            let before = hashed_here();
            assert!(!other.replaced_hashed(&three, None, Some(&h)), "{h:?}: refused");
            assert!(hashed_here() > before, "{h:?}");
            assert_eq!((other.len(), other.hash()), (3, messages_hash(&three)));
        }
        // One that still disagrees with the digest it was asked for after:
        // the hash distrusted, as [`HistoryMirror::replaced`] does.
        let off = ConversationDigest { messages_len: 3, messages_hash: 7, ..Default::default() };
        ui.replaced_hashed(&three, Some(&off), Some(&hashed));
        assert!(!ui.hash_trusted());
        let longer = ConversationDigest { messages_len: 4, messages_hash: 7, ..Default::default() };
        let mut ok = HistoryMirror::new(&three);
        ok.replaced_hashed(&three, Some(&longer), Some(&hashed));
        assert!(ok.hash_trusted());

        // A rewrite the reader classes as a replacement: onto nothing.
        let mut rewritten = m.clone();
        rewritten[0] = json!({"role": "user", "content": "rewritten"});
        let (up, hashed) = reader.update_hashed(rewritten.clone());
        assert!(matches!(up, HistoryUpdate::Replace { .. }));
        assert_eq!(
            hashed,
            Hashed {
                len: 4,
                onto: FNV_OFFSET,
                hash: messages_hash(&rewritten),
                first: Some(Generation::of(&rewritten[0])),
                images: ImageBodies::default(),
                prefixes: by_hand(&rewritten),
            }
        );
        // Grown from nothing: an append that holds the first message.
        let mut empty = HistoryMirror::default();
        let (up, hashed) = empty.update_hashed(m.clone());
        assert!(matches!(up, HistoryUpdate::Append { base_len: 0, .. }));
        assert_eq!(
            hashed,
            Hashed {
                len: 4,
                onto: FNV_OFFSET,
                hash: messages_hash(&m),
                first: Some(Generation::of(&m[0])),
                images: ImageBodies::default(),
                prefixes: None,
            }
        );
        assert_eq!(
            Hashed::of(&[]),
            Hashed { len: 0, onto: FNV_OFFSET, hash: FNV_OFFSET, first: None, images: ImageBodies::default(), prefixes: by_hand(&[]) }
        );
        let before = generations_here();
        assert_eq!(first_generation(&m[1..]), Some(Generation::of(&m[1])));
        assert_eq!(generations_here() - before, 1);
    }

    /// An image's body passes as a block's when its length and its ends
    /// are the block's data's: one that differs at either end, or in
    /// length, is another's. A body that differs only inside, past both
    /// ends, passes: the check is a sanity check, not equality; that the
    /// body is the block's is the handover's contract ([`Hashed`]), not
    /// something the consumer checks.
    #[test]
    fn an_image_body_is_the_data_it_was_read_from() {
        let data: String = (0..200u8).map(|i| char::from(b'A' + i % 26)).collect();
        let body = ImageBody { data: Arc::from(data.as_str()), hash: crate::transcript::image_hash(&data) };
        assert!(body.is(&data));
        let at = |k: usize| {
            let mut d = data.clone().into_bytes();
            d[k] = b'z';
            String::from_utf8(d).unwrap()
        };
        assert!(!body.is(&at(0)), "its head");
        assert!(!body.is(&at(IMAGE_ENDS - 1)));
        assert!(!body.is(&at(199)), "its tail");
        assert!(!body.is(&at(200 - IMAGE_ENDS)));
        assert!(body.is(&at(100)), "inside: not compared");
        assert!(!body.is(&data[..199]) && !body.is(&format!("{data}A")), "its length");
        let short = ImageBody { data: Arc::from("aGk="), hash: 0 };
        assert!(short.is("aGk=") && !short.is("aGl=") && !short.is("aGk"));
    }

    /// N1: under distrust no history is append-shaped: a same-length or a
    /// longer rewrite is a `Replace`, never folded onto the old rows. A
    /// digest that matches by hash again restores appends.
    #[test]
    fn distrust_replaces_every_history_until_a_hash_matches() {
        let m = msgs(3);
        let mut mirror = HistoryMirror::new(&m);
        let off = ConversationDigest { messages_len: 3, messages_hash: 7, ..Default::default() };
        let _ = mirror.resynced(m.clone(), Some(&off));
        assert!(!mirror.hash_trusted());

        let mut same_len = m.clone();
        same_len[2] = json!({"role": "user", "content": "repaired"});
        assert_eq!(mirror.update(same_len.clone()), HistoryUpdate::Replace { messages: same_len.clone() });
        let mut longer: Vec<Value> = (0..5).map(|i| json!({"role": "user", "content": format!("rewritten {i}")})).collect();
        assert_eq!(mirror.update(longer.clone()), HistoryUpdate::Replace { messages: longer.clone() });
        assert_eq!(mirror.len(), 5);

        let good = ConversationDigest { messages_len: 5, messages_hash: messages_hash(&longer), ..Default::default() };
        assert!(mirror.matches(&good));
        assert!(mirror.hash_trusted());
        longer.push(json!({"role": "assistant", "content": "next"}));
        assert!(matches!(mirror.update(longer), HistoryUpdate::Append { base_len: 5, .. }));
    }
}
