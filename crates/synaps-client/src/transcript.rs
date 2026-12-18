//! The transcript model a UI renders: history (`api_messages`) folded into
//! display items, then live stream events applied on top. Pure data, no GUI,
//! so it is unit-tested here and shared by the desktop app and its benches.
//!
//! Feed it [`Transcript::load_attached`] on every `Event::Attached`,
//! [`Transcript::apply_update`] on every `Event::History` and
//! [`Transcript::apply`] on every `Event::Session`. It needs
//! `HistoryMode::Full` and refuses a `Digest` attach.
//!
//! Notices and errors (turn errors, "turn aborted", subagent start/done,
//! system notices) are not part of the history; they are kept across
//! refolds, anchored to the history position they arrived at. A re-attach
//! to the same session keeps them too, and its replay adds none it already
//! shows: a note knows the envelope (`seq`, `ts`) of the event that added
//! it ([`Transcript::apply_seq`]), and the replay sends that same event
//! again. One steer is one `steered:` note, however often its tab
//! comes back; the same words steered twice are two.
//!
//! An engine event ([`crate::events`]: `synaps send`, agent-comms, a
//! watcher) is one [`ItemKind::Event`] row, never a user row, whichever way
//! it came: the live `External` frame, the `steering_delivered` that
//! carried it into a running turn, or its `<event …>` message in the
//! history. One event is one row: a live row is a note until its history
//! message lands, then it is that message's row (same id, its live time and
//! sender kept). The engine's notes about the session's own workers
//! ([`crate::events::is_worker_note`]) stay notices from the history, as
//! before, and add no live row.
//!
//! The frame comes when the engine drains the event; the history has it
//! where the engine delivered it, which can be later: between two rounds
//! (a steer), at the turn's end (one buffered, or steered and not taken).
//! Until then its live row is held last, every row that streams meanwhile
//! going above it, so it never splits a response and never jumps when its
//! message lands. Delivered (`steering_delivered` with its form, a turn's
//! start, end or abort, or its message in the history), it stays where it
//! is, where the history has it. A stream retry (`response_reset`) keeps
//! it. A `never_persist` event never reaches the history: its row is placed
//! as any live row, and stays a note.
//!
//! A turn that fails (its stream's `error`, or a stream that ends with no
//! end) or a compaction that fails or is cancelled ends with events the
//! engine still holds (put back, or buffered): they reach the history only
//! at the next turn's end (agent-engine `actor.rs` `clear_stream`, the
//! `Done` flush). Their rows are stuck: held last through the next turn,
//! until their message lands (or the engine, by its digest's
//! `pending_events_len`, holds none). A `/clear` drops what the engine
//! held, and so their rows.
//!
//! The owner's steer in an event's form is the owner's `steered:` note;
//! its `steering_delivered`, with no frame, adds the event's row under it
//! (Shady #22 L2′), as the history has an event's message there: the TUI
//! shows both too.
//!
//! A history that replaces the one folded (a resync's, a rewrite's)
//! speaks for the calls it holds, by id. The daemon's histories hold whole
//! rounds only, so while a turn runs the round still open keeps its rows:
//! all of them when the history is the one folded already, else its calls;
//! a call the history holds without its result keeps one that landed
//! (Shady #196 R196-02; `Transcript::replace_history` has the rules). A
//! call a turn left when it ended is no running turn's: the next fold
//! takes it unless it holds it (Shady #197 R197-01; the client asks for the
//! history again at the end of a turn a resync's reply landed in).
//! Where the daemon says it dropped events for this connection, a call
//! still open takes no output after that gap until its result
//! ([`ToolCall::gap`]).
//!
//! Change tracking is splice-shaped for a virtual list: after a batch of
//! updates, [`Transcript::take_splice`] reports the first changed index and
//! the old/new lengths, so the UI remeasures only the rows that changed.

use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::Arc;

use serde_json::Value;

use crate::events::ExternalEvent;
use crate::history::{Hashed, HistoryUpdate, ImageBodies, ImageBody, ImagePlace};
use crate::protocol::*;

/// File tools' payloads, captured before any preview cuts them, each
/// admitted by the desk's ledger before it is copied (synaps-desk open files).
pub mod capture;
/// Documents (attachments, tool results' `document` blocks): chips, and a
/// text document's text admitted before it's copied (synaps-desk P2b).
pub mod docs;
/// What a call's final result says about its own extent: the framing
/// the daemon writes at its end, parsed strictly (synaps-desk retained output).
pub mod framing;
/// A `read`'s result as the history holds it, parsed strictly.
pub mod reads;

/// Bound on the tool input/result previews kept per tool row.
pub const PREVIEW_MAX: usize = 4 * 1024;
/// How much of a cut result's end a call keeps ([`ToolCall::tail`]).
const TAIL_MAX: usize = 512;
/// How far ahead id reuse looks for a row of the same kind.
const REUSE_LOOKAHEAD: usize = 8;
/// The host's record time of a history message (agent-core
/// `session_journal::MESSAGE_AT_KEY`): RFC 3339, UTC, whole seconds. Only
/// new messages carry it; a legacy one has none.
pub const MESSAGE_AT_KEY: &str = "_synaps_at";

/// When a history message was recorded ([`MESSAGE_AT_KEY`]), if it was.
pub fn message_at(m: &Value) -> Option<&str> {
    m.get(MESSAGE_AT_KEY).and_then(Value::as_str).filter(|s| !s.is_empty())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum ItemKind {
    User,
    Assistant,
    Thinking,
    Tool,
    Notice,
    Error,
    /// A slash command's answer ([`Transcript::output`]): this client's,
    /// never sent and not in the history.
    Output,
    /// An engine event ([`Item::event`]); `text` is its text as shown.
    Event,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum ToolStatus {
    Streaming,
    Queued,
    Running,
    Done,
    Failed,
    /// The turn ended (abort, interruption) before the tool reported, or
    /// the result says the call was canceled.
    Cancelled,
    /// Not run: an extension blocked it (a denied confirmation included) or
    /// the session's tool gate refused it.
    Denied,
    /// Ran, but did not finish on its own and the daemon does not know
    /// whether it succeeded: a `bash` command it stopped at its output limit
    /// (the result is still a success result).
    Unknown,
}

impl ToolStatus {
    pub fn is_terminal(self) -> bool {
        matches!(self, ToolStatus::Done | ToolStatus::Failed | ToolStatus::Cancelled | ToolStatus::Denied | ToolStatus::Unknown)
    }
}

/// How a finished tool call ended, read from its `tool_result`.
///
/// The engine sets `is_error` only on budget, parse and checkpoint refusals
/// (agent-engine `runtime/stream.rs`). A tool that failed, a call an
/// extension blocked (a denied confirmation is one), a gate denial and a
/// canceled call all come back as plain text, so the result is classified by
/// its text as the Synaps TUI does (`agent-tui render.rs`: a result starting
/// `Tool execution failed` or `Unknown tool` is an error), extended to the
/// engine's other non-success texts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum ToolOutcome {
    /// No marker recognized: the classifier's default, not a verified
    /// success (a marker it can't read, a tool's or a hook's own words,
    /// reads the same).
    Ok,
    Failed,
    Denied,
    Cancelled,
    /// Neither a success nor a failure: the daemon stopped the command at
    /// its output limit and says its exit status is unknown.
    Unknown,
}

impl ToolOutcome {
    pub fn status(self) -> ToolStatus {
        match self {
            ToolOutcome::Ok => ToolStatus::Done,
            ToolOutcome::Failed => ToolStatus::Failed,
            ToolOutcome::Denied => ToolStatus::Denied,
            ToolOutcome::Cancelled => ToolStatus::Cancelled,
            ToolOutcome::Unknown => ToolStatus::Unknown,
        }
    }
}

/// `CancelCause::phrase()` (agent-engine `runtime/types.rs`): a canceled
/// call's whole result, or `<phrase>.` plus a side-effect warning.
const CANCEL_PHRASES: [&str; 5] = [
    "Canceled by user",
    "Canceled (session cost cap reached)",
    "Canceled (Synaps restarted)",
    "Canceled (session stopped by the host)",
    "Canceled (session driver revoked)",
];

/// What a gated call's result says, in the engine's own words, about its
/// gate (synaps-desk #25): its whole result checked against the forms the
/// daemon writes, never a phrase searched for in what a tool printed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GateNote {
    /// Held at the gate: `Tool call blocked by extension: Tool call
    /// confirmation denied: …` (agent-engine `runtime/mod.rs`, wrapped by
    /// `runtime/stream.rs`), or the activation gate's refusal.
    Denied,
    /// Cancelled with nothing after the phrase (`Canceled by user`): a call
    /// held at its gate gets that, and so does one that ran silently with
    /// no side effects; it says nothing either way.
    BareCancel,
    /// Cancelled after it started: the partial-output note (`…\n\n[Canceled
    /// by user before the tool finished; the output above is partial.…]`)
    /// or `Canceled by user. It had already started and may have partially
    /// applied its effects.` (`canceled_tool_result_content`).
    StartedCancel,
}

/// The side-effect warning `canceled_tool_result_content` appends.
const STARTED: &str = " It had already started and may have partially applied its effects.";
/// The deny `resolve_before_tool_call_result` returns, as the stream wraps it.
const CONFIRM_DENIED: &str = "Tool call blocked by extension: Tool call confirmation denied: ";

/// [`GateNote`] of a result (`tail`: its end when [`preview`] cut it, as
/// [`ToolCall::tail`]). `None`: none of the daemon's forms, tool output
/// included. A tool whose whole output is byte for byte one of these forms
/// reads as it; only the daemon saying what it applied can tell them apart.
pub fn gate_note(result: &str, tail: &str) -> Option<GateNote> {
    // The confirm's deny ends with its extension's reason (any text); the
    // activation refusal is one fixed text, matched whole (Shady #64 r2,
    // C64-2): a prefix of it, or it followed by more, is output.
    if result.starts_with(CONFIRM_DENIED) || result.strip_prefix(ACTIVATION_DENIED) == Some(ACTIVATION_REFUSED_WHOLE) {
        return Some(GateNote::Denied);
    }
    if CANCEL_PHRASES.contains(&result) {
        return Some(GateNote::BareCancel);
    }
    if CANCEL_PHRASES.iter().any(|p| result.strip_prefix(p).and_then(|r| r.strip_prefix('.')) == Some(STARTED)) {
        return Some(GateNote::StartedCancel);
    }
    let end = if tail.is_empty() { result } else { tail };
    let last = end.trim_end().rsplit('\n').next().unwrap_or("");
    let note = |p: &str| {
        last.strip_prefix('[')
            .and_then(|l| l.strip_prefix(p))
            .and_then(|l| l.strip_prefix(" before the tool finished; the output above is partial."))
            .is_some_and(|l| l == "]" || l.strip_suffix(']') == Some(STARTED))
    };
    CANCEL_PHRASES.iter().any(|p| note(p)).then_some(GateNote::StartedCancel)
}

/// `activation_denied` (agent-engine `tools/discovery.rs`) as a tool error:
/// every `HostActivationError`, refusals and batch failures alike.
const ACTIVATION_DENIED: &str = "Tool execution failed: tool activation denied:";
/// The one `HostActivationError` that is a refusal, `ConfirmationRequired`
/// (`tools/activation.rs`): the user denied the prompt, the policy is
/// `deny`, or nothing could show a prompt. Its whole text after
/// [`ACTIVATION_DENIED`] (wrapped by `activation_denied` and
/// `RuntimeError::Tool`, SynapsCLI `dev`), matched whole (Shady #64 r2,
/// C64-2): a prefix of it, or it followed by more, is a failure's text.
const ACTIVATION_REFUSED_WHOLE: &str =
    " tool activation requires host confirmation authority; model-initiated activation was not confirmed";

/// The last line of a `bash` result whose output passed the daemon's limit
/// (agent-engine `tools/bash.rs`): `[output truncated at 262144]` (v0.11)
/// or, since `output_limit_notice`, `[output truncated at N bytes: the
/// command was stopped at this limit before it finished, so its exit status
/// is unknown. …]`. Either way the daemon killed the command there (the
/// process group, `kill_now`) and returned the result as a success.
const OUTPUT_LIMIT: &str = "[output truncated at ";
/// The note that ends a virtualised history result (agent-engine
/// `runtime/tool_spill.rs`, on by default above 12 KiB): the result's head,
/// a gap, its tail (the notice above ends it), a blank line, then this.
const VIRTUALISED: &str = "[Output virtualised: ";

/// Classify a tool result's text (`is_error` as the block carries it).
pub fn tool_outcome(result: &str, is_error: bool) -> ToolOutcome {
    tool_outcome_ends(result, result, true, is_error)
}

/// How much of a result's start [`tool_outcome_ends`] reads: past the
/// longest opening it looks for (the activation refusal, whole), so a
/// longer text's opening reads as the whole text's.
pub const OUTCOME_HEAD: usize = 256;

/// [`tool_outcome`] of a result read only at its two ends (a retained
/// output's, `retained-output.md` §3: never the whole of a long text on
/// the UI thread): `head`, its start (its first [`OUTCOME_HEAD`] bytes at
/// least, to a char boundary), and `tail`, its end; both are all of it
/// when `whole`. Its opening words are read from `head`; its last lines
/// from `tail`, only those `tail` holds whole: a last line that starts
/// before `tail` (longer than it) reads as no note: unrecognized, so the
/// result falls to the default, [`ToolOutcome::Ok`], where the whole text
/// might say cancelled or stopped. Every line the daemon writes is far
/// shorter than any tail, so for those the ends read as the whole does.
pub fn tool_outcome_ends(head: &str, tail: &str, whole: bool, is_error: bool) -> ToolOutcome {
    // `RuntimeError::Tool` and the activation gate's `Unknown tool:` (the
    // TUI's own test), the budget's `Tool call not executed`, and a
    // checkpoint refusal.
    const FAILED: [&str; 4] = ["Tool execution failed", "Unknown tool: ", "Tool call not executed", "No tools executed:"];
    // An extension's `Block` (`Tool call blocked by extension: Tool call
    // confirmation denied: …` after a denied prompt), `GateDenial`, and an
    // `activate_tools` the user did not confirm (`tools/discovery.rs`
    // `activation_denied`, a `RuntimeError::Tool`). Its other errors (a
    // guessed id, a duplicate, an already active tool: after AUTHORIZE)
    // are failures.
    const DENIED: [&str; 2] = ["Tool call blocked by extension", "Tool call denied:"];
    if let Some(why) = head.strip_prefix(ACTIVATION_DENIED) {
        return if whole && why == ACTIVATION_REFUSED_WHOLE { ToolOutcome::Denied } else { ToolOutcome::Failed };
    }
    if DENIED.iter().any(|p| head.starts_with(p)) {
        return ToolOutcome::Denied;
    }
    if FAILED.iter().any(|p| head.starts_with(p)) {
        return ToolOutcome::Failed;
    }
    let canceled = CANCEL_PHRASES.iter().any(|p| head.strip_prefix(p).is_some_and(|rest| (whole && rest.is_empty()) || rest.starts_with('.')))
        || (whole && head == "Operation canceled")
        // Partial output, then `[<phrase> before the tool finished; …]`.
        || last_lines(tail, whole).next().is_some_and(|l| {
            l.starts_with('[') && CANCEL_PHRASES.iter().any(|p| l[1..].starts_with(p)) && l.contains("before the tool finished")
        });
    let stopped = || {
        let mut lines = last_lines(tail, whole).filter(|l| !l.trim().is_empty());
        let last = lines.next().filter(|l| !l.starts_with(VIRTUALISED)).or_else(|| lines.next());
        last.is_some_and(|l| l.starts_with(OUTPUT_LIMIT) && l.trim_end().ends_with(']'))
    };
    if canceled {
        ToolOutcome::Cancelled
    } else if is_error {
        ToolOutcome::Failed
    } else if stopped() {
        ToolOutcome::Unknown
    } else {
        ToolOutcome::Ok
    }
}

/// `tail`'s lines, last first, after its trailing whitespace: only those
/// it holds whole. Unless `whole` (it's all of the text), what comes
/// before its first LF may go on from before it, so it's never one.
fn last_lines(tail: &str, whole: bool) -> impl Iterator<Item = &str> {
    let t = tail.trim_end();
    let t = if whole { Some(t) } else { t.split_once('\n').map(|(_, rest)| rest) };
    t.into_iter().flat_map(|t| t.rsplit('\n'))
}

/// Whether `result` is a cancel's words alone (a bare phrase, or the
/// phrase and its side-effect warning): no output of the call's with it.
pub fn cancel_alone(result: &str) -> bool {
    CANCEL_PHRASES.contains(&result)
        || result == "Operation canceled"
        || CANCEL_PHRASES.iter().any(|p| result.strip_prefix(p).and_then(|r| r.strip_prefix('.')) == Some(STARTED))
}

/// [`tool_outcome`] of a history `tool_result` block (`content` a string or
/// text parts, `is_error` optional).
pub fn tool_result_outcome(block: &Value) -> ToolOutcome {
    let is_error = block.get("is_error").and_then(Value::as_bool).unwrap_or(false);
    tool_outcome(&result_text(block.get("content").unwrap_or(&Value::Null)), is_error)
}

/// The words the daemon leaves where it retired an image by history
/// retention (agent-engine `runtime/image_retention.rs` `OMITTED`), exactly.
pub const IMAGE_RETIRED: &str = "[Image omitted from this request by history retention. Re-read the file if needed.]";

/// The words it leaves for a history image it could not send within its
/// image limits (`runtime/image_limits.rs` `UNSENDABLE`), exactly.
pub const IMAGE_UNSENDABLE: &str = "[Image omitted: it could not be sent within the image limits. Re-export it as a static PNG or JPEG at most 2000 pixels per side and attach or read it again if it is still needed.]";

/// How a `read` of an image says it (agent-engine `tools/read.rs`
/// `image_output`, its first block and its result's text): `Image: <path>
/// (<w>x<h>, <mime>, <n> KB)`.
pub const READ_IMAGE: &str = "Image: ";

/// An image a row shows (synaps-desk images): a tool result's (a `read`
/// of a PNG, JPEG, GIF or WebP) or a user message's (pasted, attached).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ImageBlock {
    /// Which image it is, the same after the daemon retires it: its call's
    /// id and its place among that result's images (`toolu_1#0`); a user
    /// message's, its conversation, its message's place in the history, a
    /// hash of its words, and its own place (`<journal>@12:1a2b3c4d#0`).
    pub key: Arc<str>,
    pub source: ImageSource,
}

/// Where an image's bytes are.
#[derive(Clone, PartialEq, Eq)]
pub enum ImageSource {
    /// In the history: its base64 as sent, its `media_type` as said (never
    /// trusted: the bytes say what they are), and a hash of the base64
    /// ([`image_hash`]), the same image read twice the same.
    Base64 { data: Arc<str>, media_type: Arc<str>, hash: u64 },
    /// A URL source: shown as text, never fetched.
    Url(Arc<str>),
    /// No image in its place: why ([`Gone`]). `was`: the hash of the image
    /// this transcript last saw in that place, if the last thing it saw
    /// there was one and the daemon's words (or a read's summary) say it
    /// went; a UI may show that image, and only that one.
    Gone { why: Gone, was: Option<u64> },
}

/// Why an image is not in the history.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Gone {
    /// The daemon retired it by history retention ([`IMAGE_RETIRED`]).
    Retired,
    /// It could not be sent within the daemon's image limits
    /// ([`IMAGE_UNSENDABLE`]).
    Unsendable,
    /// A read's summary says it read one, and its result has no image.
    Missing,
    /// A base64 source with no data.
    NoData,
    /// A source of a kind this client does not read: its `type`, cut to
    /// [`GONE_KIND_MAX`] characters, controls dropped.
    Unsupported(Arc<str>),
}

/// The most of an unsupported source's `type` kept ([`Gone::Unsupported`]).
pub const GONE_KIND_MAX: usize = 32;

/// Its base64 by its size, never its text.
impl std::fmt::Debug for ImageSource {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ImageSource::Base64 { data, media_type, hash } => write!(f, "Base64({media_type}, {} chars, {hash:016x})", data.len()),
            ImageSource::Url(u) => write!(f, "Url({u})"),
            ImageSource::Gone { why, was } => write!(f, "Gone({why:?}, was {was:016x?})"),
        }
    }
}

impl ImageBlock {
    /// Its base64's bytes (what a row's images hold).
    pub fn bytes(&self) -> usize {
        match &self.source {
            ImageSource::Base64 { data, .. } => data.len(),
            ImageSource::Url(u) => u.len(),
            ImageSource::Gone { why: Gone::Unsupported(k), .. } => k.len(),
            ImageSource::Gone { .. } => 0,
        }
    }
}

/// A 64-bit hash of `s` (8 bytes a step, then its length): a few ms for the
/// largest image a `read` sends (3.5 MB, 4.7 MB of base64), done once as
/// it is folded.
pub fn image_hash(s: &str) -> u64 {
    const K: u64 = 0x9e37_79b9_7f4a_7c15;
    let b = s.as_bytes();
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    let (chunks, rest) = b.as_chunks::<8>();
    for c in chunks {
        h = (h ^ u64::from_le_bytes(*c)).wrapping_mul(K).rotate_left(29);
    }
    for &x in rest {
        h = (h ^ u64::from(x)).wrapping_mul(K);
    }
    (h ^ b.len() as u64).wrapping_mul(K) ^ (h >> 31)
}

/// An `image` block's source ([`ImageSource`]), `None`: not an image block.
/// Its body `given` by the client's reader, if it is this block's
/// ([`ImageBody::is`]); else copied and hashed here.
fn image_source(b: &Value, given: Option<&ImageBody>) -> Option<ImageSource> {
    if b.get("type").and_then(Value::as_str) != Some("image") {
        return None;
    }
    let src = b.get("source").unwrap_or(&Value::Null);
    let field = |k: &str| src.get(k).and_then(Value::as_str);
    let gone = |why| ImageSource::Gone { why, was: None };
    Some(match field("type") {
        Some("base64") => match field("data") {
            Some(d) => {
                let (data, hash) = match given.filter(|g| g.is(d)) {
                    Some(g) => (g.data.clone(), g.hash),
                    None => {
                        IMAGE_BYTES.with(|n| n.set(n.get() + d.len() as u64));
                        (Arc::from(d), image_hash(d))
                    }
                };
                ImageSource::Base64 { data, media_type: Arc::from(field("media_type").unwrap_or("")), hash }
            }
            None => gone(Gone::NoData),
        },
        Some("url") => field("url").map_or(gone(Gone::NoData), |u| ImageSource::Url(Arc::from(u))),
        kind => {
            let kind: String = kind.unwrap_or("none").chars().filter(|c| !c.is_control()).take(GONE_KIND_MAX).collect();
            gone(Gone::Unsupported(Arc::from(kind)))
        }
    })
}

/// A text block that is exactly the daemon's words for an image it left
/// out ([`IMAGE_RETIRED`], [`IMAGE_UNSENDABLE`]): why. Any other text,
/// however it starts, is text.
fn omitted_image(b: &Value) -> Option<Gone> {
    if b.get("type").and_then(Value::as_str) != Some("text") {
        return None;
    }
    match b.get("text").and_then(Value::as_str)? {
        IMAGE_RETIRED => Some(Gone::Retired),
        IMAGE_UNSENDABLE => Some(Gone::Unsendable),
        _ => None,
    }
}

thread_local! {
    static IMAGE_BYTES: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

thread_local! {
    static TEXT_BYTES: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

/// Bytes of history text the fold copied into rows on this thread (tests:
/// the UI thread copies none of a history it takes,
/// [`Transcript::take_hashed`]).
pub fn text_bytes_here() -> u64 {
    TEXT_BYTES.with(std::cell::Cell::get)
}

fn copied(text: String) -> String {
    TEXT_BYTES.with(|n| n.set(n.get() + text.len() as u64));
    text
}

/// The messages a fold reads: borrowed (each row's text copied from its
/// message), or the caller's to take from ([`Transcript::take_hashed`]:
/// each row's text moved out of its message once that is folded).
enum Messages<'a> {
    Read(&'a [Value]),
    Take(&'a mut [Value]),
}

impl Messages<'_> {
    fn all(&self) -> &[Value] {
        match self {
            Messages::Read(m) => m,
            Messages::Take(m) => m,
        }
    }
}

/// Where a row's text is in its message ([`Transcript::push_lent`]): its
/// string content, or the text or thinking block at that place.
#[derive(Clone, Copy, Debug)]
enum Lent {
    Content,
    Text(usize),
    Thinking(usize),
}

/// Bytes of image bodies copied and hashed on this thread by the fold
/// (tests: the UI thread copies none the client's reader read).
pub fn image_bytes_here() -> u64 {
    IMAGE_BYTES.with(std::cell::Cell::get)
}

/// The images of a block list, in order (an image, or the daemon's words
/// for one it left out, takes the next place), each keyed `<key>#<n>`.
/// `place`: where the `n`th block is in the history, for its body given
/// ([`ImageBodies`]).
fn images_of(blocks: &[Value], key: &str, given: &ImageBodies, place: impl Fn(usize) -> ImagePlace) -> Option<Arc<[ImageBlock]>> {
    let out: Vec<ImageBlock> = blocks
        .iter()
        .enumerate()
        .filter_map(|(n, b)| {
            let body = b.pointer("/source/data").and_then(Value::as_str).and_then(|d| given.get(place(n), d));
            image_source(b, body).or_else(|| omitted_image(b).map(|why| ImageSource::Gone { why, was: None }))
        })
        .enumerate()
        .map(|(n, source)| ImageBlock { key: Arc::from(format!("{key}#{n}")), source })
        .collect();
    (!out.is_empty()).then(|| out.into())
}

/// The most image places a transcript remembers the last image of
/// ([`Transcript::image_seen`]): past it, it forgets them all (an image
/// gone then shows as unavailable, never as another).
const IMAGES_SEEN_MAX: usize = 4096;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ToolCall {
    pub tool_id: String,
    pub name: String,
    pub input: String,
    pub result: String,
    /// The result's end when [`preview`] cut it (`result` then ends `…`):
    /// its last whole lines, at most [`TAIL_MAX`] bytes; empty otherwise. A
    /// row says what the whole result held from it (a read's last line, a
    /// note the engine ends with), not from the preview's slice.
    pub tail: String,
    /// The whole result's size when `result` holds less of it ([`preview`]
    /// cut it, or a live call's deltas went past [`PREVIEW_MAX`]: `result`
    /// then ends `…`), so a row can say what it leaves out; `None`:
    /// `result` is all of it.
    pub whole: Option<Whole>,
    /// Its final result came (live, or the history's): `result`, `tail` and
    /// `whole` are that result's, and a delta after it writes none of them.
    /// The daemon forwards a call's deltas apart from its result, with
    /// nothing between them, so one can come after it (Shady #196
    /// R196-01). Not `Item::streaming`: a call the history holds without
    /// its result, still running, has that false too.
    pub landed: bool,
    /// The daemon dropped events for this connection while it was open,
    /// before its result came (its "event stream lagged" notice,
    /// [`crate::protocol::stream_lagged`]): deltas may be among them, so
    /// what it holds is what came before that gap, and no delta after it
    /// is written (none is put after a hole). Its result, when it comes
    /// (live, or the history's), is what it holds, and ends this (Shady
    /// #196 R196-02).
    pub gap: bool,
    pub status: Option<ToolStatus>,
    /// Its place among the calls this transcript heard start
    /// (`ToolStarted`, 1 for the first; 0: none heard). The rail's NOW
    /// names the earliest-started call still running (synaps-cards
    /// `docs/blocks.md` §4), so parallel calls never trade the label.
    pub started: u64,
}

/// A tool result's size, for what a row says its text leaves out: its
/// bytes and its lines (as `str::lines` counts them: a last line without
/// its LF is one, and CRLF one end).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Whole {
    pub bytes: usize,
    pub lines: usize,
    /// It ends inside a line (not at an LF): what comes next goes on in it.
    open: bool,
}

impl Whole {
    pub fn of(s: &str) -> Self {
        let mut w = Self::default();
        w.add(s);
        w
    }

    /// `s` more of it (a live call's delta).
    fn add(&mut self, s: &str) {
        if s.is_empty() {
            return;
        }
        let ends = s.bytes().filter(|&b| b == b'\n').count();
        let open = !s.ends_with('\n');
        self.lines = self.lines - usize::from(self.open) + ends + usize::from(open);
        self.bytes += s.len();
        self.open = open;
    }
}

#[derive(Debug, Clone)]
pub struct Item {
    /// Stable across edits (and reused when history replaces live rows).
    pub id: u64,
    /// Bumped on every change: a UI caches derived strings per `(id, rev)`.
    pub rev: u64,
    pub kind: ItemKind,
    pub text: String,
    pub tool: Option<ToolCall>,
    pub streaming: bool,
    /// When it happened, RFC 3339, the first time the row had: a live
    /// row's is the `ts` of the event that started it
    /// ([`Transcript::apply_at`], an attach's replay), kept when its history
    /// form lands; a row first seen in history has its message time
    /// ([`message_at`]). `None`: no recorded time (legacy history, a row fed
    /// without one), never "now". Not part of `rev`: it can change with
    /// `rev` unchanged (a live row without one, then its history form; a
    /// row of a swapped conversation), so key anything derived from it on
    /// it.
    pub at: Option<Arc<str>>,
    /// An [`ItemKind::Event`] row's event, as shown
    /// ([`ExternalEvent::shown`]; from the history: what its form keeps).
    pub event: Option<Arc<ExternalEvent>>,
    /// An event row's history form, read ([`ExternalEvent::history`]): what
    /// tells its message, a replay of its frame, or another event with the
    /// same id.
    form: Option<Arc<ExternalEvent>>,
    /// `Some(n)`: a client-side row (notice, error), not part of the
    /// history, shown after the first `n` history messages.
    anchor: Option<usize>,
    /// A note's event: its envelope's `seq` and `ts` ([`Origin`]), when
    /// both were known. `None`: any other row, or a note without them.
    origin: Option<Origin>,
    /// The agent card it draws ([`crate::cards`]): a card call's, an
    /// answer's, a close's. Part of `rev`: a row whose card changes (an
    /// answer came, it closed) is changed.
    pub card: Option<Arc<crate::cards::CardRow>>,
    /// What it draws of the blocks' board ([`crate::blocks`]): a block
    /// call's fate, the blocks anchored at it, its run's title. Part of
    /// `rev`: a row whose blocks change is changed.
    pub blocks: Option<Arc<crate::blocks::RowBlocks>>,
    /// A card or block call's input, whole ([`crate::blocks::keeps_input`]):
    /// [`ToolCall::input`] is a preview, and either input may be up to
    /// 8 KiB (synaps-cards design §2.1, blocks.md §5.1): the live call's
    /// (`ToolUse`), the history call's from its message. Rebuilt as kept
    /// ([`crate::blocks::canonical`]), never changed after: what it holds
    /// is what [`Item::kept_bytes`] charges.
    kept_input: Option<Arc<Value>>,
    /// A live row's place in the stream ([`Transcript::came`]; 0: not
    /// yet): its call, once no longer streaming (a user row: its message),
    /// and its result. The cards fold the live turn in this order, not the
    /// rows' ([`crate::cards`]): results need not come in call order.
    seq: [u64; 2],
    /// A history block call's committed fate (a board published it once,
    /// [`crate::blocks::Drawn::committed`]): its row keeps it, so no board
    /// keeps or publishes it again.
    fate: Option<crate::blocks::Fate>,
    /// The images it shows (synaps-desk images): a call's result's, a user
    /// message's, from the history. A live call has none until its round's
    /// history lands (the live result is a text preview). Part of `rev`.
    pub images: Option<Arc<[ImageBlock]>>,
    /// The documents it shows as chips (synaps-desk P2b, [`docs`]): a user
    /// message's attachments, a call's result's, from the history. No
    /// bytes: what each is. Part of `rev`.
    pub docs: Option<Arc<[docs::DocChip]>>,
}

impl Item {
    /// What its kept input holds (bytes, heap included: [`Item`]'s
    /// `kept_input`, a card or block call's input whole).
    pub fn kept_bytes(&self) -> usize {
        self.kept_input.as_deref().map_or(0, crate::blocks::kept_bytes)
    }

    /// A notice or error this client added (not part of the history).
    pub fn is_note(&self) -> bool {
        self.anchor.is_some()
    }

    /// A card or block call's whole input.
    pub(crate) fn kept_input(&self) -> Option<&Value> {
        self.kept_input.as_deref()
    }

    /// Its kept input's allocation (tests: who else keeps it).
    pub fn kept_allocation(&self) -> Option<&Arc<Value>> {
        self.kept_input.as_ref()
    }

    /// Its place in the live stream: its call's (or message's), its
    /// result's; 0 for not yet.
    pub(crate) fn seq(&self) -> [u64; 2] {
        self.seq
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Splice {
    pub start: usize,
    pub old_len: usize,
    pub new_len: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum TranscriptError {
    /// The attach carries a digest, not the history (`HistoryMode::Digest`).
    DigestHistory,
    /// An append for a history this transcript does not have (`base_len`
    /// differs from what was folded): call `Client::resync`.
    OutOfSync { have: usize, base_len: usize },
}

impl std::fmt::Display for TranscriptError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::DigestHistory => f.write_str("the transcript needs HistoryMode::Full; this attach carries a digest"),
            Self::OutOfSync { have, base_len } => {
                write!(f, "history append from message {base_len}, but {have} are folded; resync")
            }
        }
    }
}

impl std::error::Error for TranscriptError {}

/// Ids (and revs) of rows about to be rebuilt, for reuse by kind.
type Reuse = VecDeque<(ItemKind, u64, u64)>;

/// Which event a note came from: its envelope's `seq` (gapless, the
/// session actor's) and `ts`. An attach's replay is the same envelopes
/// again; an actor made anew (a reload, a restart) numbers from 0 again,
/// at other times.
type Origin = (u64, Arc<str>);

/// How many prompts' outcomes [`Transcript::resolved_outcome`] remembers:
/// far more than a window could hold back unrendered (a minimised window
/// resolves its card frames later), 16 bytes each.
pub const OUTCOMES_KEPT: usize = 1024;

/// How many calls [`Transcript::past_gate`] holds before it lets go of
/// those no longer in the transcript (it never lets go of one that is).
pub const PAST_GATE_KEPT: usize = 256;

#[derive(Clone, Debug, Default)]
pub struct Transcript {
    items: Vec<Item>,
    next_id: u64,
    session_id: Option<String>,
    /// The journal of the conversation shown (the attach's header `id`),
    /// kept current by clear, resume and compaction, whose events name the
    /// new one. The session's id stays the same through those; a re-attach
    /// to another journal is another conversation, and carries no time of
    /// this one's.
    journal_id: String,
    /// Compactions applied since it was made (the journal moved to its
    /// successor): D6b carries the predecessor's dismissals across.
    compactions: u64,
    /// The history is a compaction's successor: its first message is the
    /// summary ([`is_compaction_summary`]). The history's own word, the
    /// same for a desk that saw the compaction and one that attached
    /// after it (D8b's `compacted away`).
    successor: bool,
    /// `api_messages` folded so far, and where their items end.
    history_len: usize,
    history_end: usize,
    /// Index of the first live item of the current response (`ResponseReset`).
    response_start: Option<usize>,
    tools: HashMap<String, usize>,
    busy: bool,
    /// The last row id made before the running turn started (its
    /// `TurnStarted`'s): a live call at or below it is a turn's that ended
    /// with no fold since, never the open round's
    /// ([`Transcript::replace_history`], rules 1 and 4).
    turn_from: u64,
    title: Option<String>,
    pending_prompts: Vec<PromptRequest>,
    /// The last prompts resolved, each with whether a turn ran as it did
    /// ([`Transcript::resolved_busy`]).
    resolved: VecDeque<(u64, bool)>,
    /// What the daemon applied to the last [`OUTCOMES_KEPT`] prompts this
    /// attachment raised ([`Transcript::resolved_outcome`]), newest last.
    outcomes: VecDeque<(u64, crate::protocol::PromptOutcome)>,
    /// The calls that showed they got past their gate
    /// ([`Transcript::past_gate`]), and the size past which those no longer
    /// in the transcript are let go.
    past_gate: std::collections::HashSet<String>,
    past_gate_cap: usize,
    /// Rows are being rebuilt (an attach with its replay, a history append
    /// or replace): some calls are out of `items` for now, so
    /// [`Transcript::past_gate`] lets go of none until it is done.
    rebuilding: bool,
    subagents: Vec<Value>,
    cost_usd: f64,
    /// The conversation was swapped (clear, resume, compaction): the next
    /// replacement drops the notes of the old one.
    swapped: bool,
    dirty_from: Option<usize>,
    clean_len: usize,
    /// The rows a rebuild took out, until [`Transcript::keep_revs`].
    before: Vec<Item>,
    /// No notices for subagent starts and ends (a UI that shows the
    /// workers itself): [`Transcript::set_subagent_notices`].
    no_subagent_notices: bool,
    /// The time new rows get ([`Item::at`]): the message being folded's,
    /// or the event being applied's once a row takes it.
    stamp: Option<Arc<str>>,
    /// The `ts` of the event being applied (empty: none), shared into
    /// `stamp` by the first row it starts: most events start no row, so
    /// most never allocate.
    event_ts: String,
    /// The envelope `seq` of the event being applied, if known
    /// ([`Transcript::apply_seq`]).
    event_seq: Option<u64>,
    /// While an attach's replay is applied: the events whose notes the
    /// re-attach kept. Replayed again, they add no second one.
    kept_notes: HashSet<Origin>,
    /// Live event rows whose history message is in the fold under way: the
    /// message takes its row ([`Transcript::fold_event`]).
    held: Vec<Item>,
    /// Live event rows the engine has not delivered yet (row ids): always
    /// the last rows, live rows going in above them ([`Transcript::live_end`]).
    pending: Vec<u64>,
    /// Of `pending`, the rows of events the engine kept past their turn (a
    /// failed turn or compaction): a turn's start or end does not deliver
    /// them; their message does ([`Transcript::stick`]).
    stuck: Vec<u64>,
    /// Events the engine holds, by its last digest (`pending_events_len`).
    engine_pending: usize,
    /// An attach's replay is applied: the one time a frame can come after
    /// its own history row ([`same_event`]).
    replaying: bool,
    /// The message folded last was a compaction summary
    /// ([`is_compaction_summary`]): the next, if it is the acknowledgement
    /// the daemon writes after one ([`COMPACTION_ACKS`]), is not drawn
    /// either.
    after_summary: bool,
    /// The history index of the message being folded (a user message's
    /// images are keyed by it).
    fold_at: usize,
    /// The first message's block generation the client's reader worked
    /// out ([`Hashed::first`]), for the fold under way: taken by its first
    /// message, so it isn't worked out again here.
    first_given: Option<cards_spec::block::Generation>,
    /// Its messages' image bodies the client's reader read
    /// ([`Hashed::images`]), for the fold under way: each image takes its
    /// own from here, so none is copied or hashed again here.
    images_given: ImageBodies,
    /// While a fold takes its rows' text from its messages
    /// ([`Transcript::take_hashed`]): the rows the message being folded
    /// lent its strings to ([`Transcript::push_lent`]), each string's place.
    lent: Option<Vec<(u64, Lent)>>,
    /// The hash of the image last seen in each image place (by key), while
    /// the last thing seen there was an image: what an image gone from it
    /// was ([`ImageSource::Gone`]'s `was`). Any other source there (a URL,
    /// an unsupported one) forgets it. A whole history folded again keeps
    /// only the places it still has (Shady #155 R2-03); a conversation
    /// cleared or resumed here forgets them all.
    image_seen: HashMap<Arc<str>, u64>,
    /// While a whole history is folded again: the places remembered before
    /// it (those it still has are remembered again; the rest are not).
    image_before: Option<HashMap<Arc<str>, u64>>,
    /// The agent cards' fold over the history folded so far
    /// ([`crate::cards`]).
    cards: crate::cards::HistoryCards,
    /// Something the cards read changed since [`Transcript::sync_cards`].
    cards_dirty: bool,
    /// Rows that drew a card at the last [`Transcript::sync_cards`].
    card_rows: usize,
    /// The live stream's order so far ([`Item::seq()`]).
    live_seq: u64,
    /// The blocks' input over the history folded so far ([`crate::blocks`]).
    blocks: crate::blocks::HistoryBlocks,
    /// The live turn's protocol facts since the history's last fold
    /// ([`crate::blocks::LiveLog`]): the board's live input is read from
    /// them, never from rows.
    live_log: crate::blocks::LiveLog,
    /// The blocks' input's revision ([`Transcript::blocks_rev`]).
    blocks_rev: u64,
    /// The board the rows draw, once one is published ([`Transcript::set_drawn`]).
    drawn: Option<Arc<crate::blocks::Drawn>>,
    /// The epoch whose committed calls' fates the rows keep ([`Item::fate`]).
    fate_epoch: u64,
    /// Rows were taken to be folded again since the last sync: they draw
    /// the last board again ([`Transcript::sync_blocks`]).
    rows_moved: bool,
    /// The history's epoch and length, and the live log's version, at the
    /// last sync.
    blocks_seen: (u64, usize, (u64, u64)),
    /// A card call among the live rows: set as one starts, so a session
    /// without cards reads no row per event ([`Transcript::sync_cards`]).
    /// It may stay set once that row is gone: then the fold just runs.
    live_cards: bool,
    /// The history landed since [`Transcript::sync_cards`]: count
    /// [`Transcript::live_cards`] again.
    recount: bool,
    /// The cards the rows draw: the history's fold, then the live turn's
    /// on top ([`Transcript::cards`]).
    card_live: crate::cards::LiveCards,
    /// [`Transcript::card_live`] read every live row up to now but those
    /// in [`Transcript::card_touched`]: the next sync reads only those.
    /// Unset, what it kept let go ([`Transcript::card_unkeep`]), by what
    /// takes live rows away (a history's fold, a reset response, a trim)
    /// and by a detach: the next sync reads them all.
    card_kept: bool,
    /// The calls and user rows changed since the last sync, by id: where
    /// they were then.
    card_touched: HashMap<u64, usize>,
    /// Rows the card sync read, in all: its tests count them.
    card_visits: u64,
    /// The fold's revision ([`Transcript::cards_rev`]).
    card_rev: u64,
    /// The times of the rows that ask a card, hashed (0: none read):
    /// [`Transcript::sync_card_times`].
    card_times: u64,
    /// The length and hash of the history folded ([`Transcript::history_settled`]).
    mirror: crate::history::HistoryMirror,
    /// The latest `Conversation` digest since the attach (`None`: the
    /// attach's snapshot is the latest word).
    digest: Option<crate::protocol::ConversationDigest>,
    /// The steer the engine holds, by the latest word (the snapshot's or
    /// a digest's `queued_message`).
    queued: Option<String>,
    /// The calls heard start (`ToolStarted`): [`ToolCall::started`]'s count.
    started: u64,
    /// A compaction this attachment heard start has not ended.
    compacting: bool,
    /// The conversation was swapped (a compaction applied, a resume): the
    /// client asks for the new history at once, and until it lands the
    /// history held says nothing of the new one.
    swap_pending: bool,
    /// The daemon dropped events for this attachment
    /// ([`crate::protocol::stream_lagged`]): the client asks for the
    /// history again at once, and until it lands what is held may be behind
    /// what was dropped ([`Transcript::resyncing`]).
    resyncing: bool,
    /// Since the daemon dropped events, no word on the engine's slot
    /// ([`Transcript::slot_known`]).
    slot_unknown: bool,
}

impl Transcript {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn items(&self) -> &[Item] {
        &self.items
    }

    pub fn len(&self) -> usize {
        self.items.len()
    }

    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }

    /// Compactions applied since it was made.
    pub fn compactions(&self) -> u64 {
        self.compactions
    }

    /// Whether row `id` is one of the history's (not the live turn's).
    pub fn in_history(&self, id: u64) -> bool {
        self.items[..self.history_end.min(self.items.len())].iter().any(|i| i.id == id)
    }

    /// Whether row `id` is a message a compaction carried into this
    /// history, its successor (synaps-cards blocks.md §5.2: a queued
    /// message moves there): a history row before any of the agent's in
    /// a history whose first message is the summary. Nothing of this
    /// generation came before it, so a block it names that isn't there
    /// was the predecessor's. From the history alone: the same on a late
    /// attach as on the desk that saw the compaction.
    pub fn carried(&self, id: u64) -> bool {
        if !self.successor {
            return false;
        }
        for it in &self.items[..self.history_end.min(self.items.len())] {
            if it.id == id {
                return true;
            }
            if matches!(it.kind, ItemKind::Assistant | ItemKind::Thinking | ItemKind::Tool) {
                return false;
            }
        }
        false
    }

    /// A turn is running.
    pub fn busy(&self) -> bool {
        self.busy
    }

    /// The agent cards' fold, as the rows draw them: the history's, then
    /// the live turn's on top ([`crate::cards`]). What the card memo
    /// follows (synaps-cards §3.5); a click is checked on it too (no
    /// replacement or close heard since), and on the history's alone
    /// ([`Transcript::history_cards`]).
    pub fn cards(&self) -> &cards_spec::fold::Fold {
        self.card_live.fold()
    }

    /// The heap the card sync keeps to read what changed since it last read
    /// (beyond [`Transcript::cards`]), capacities counted: digests and
    /// places of the live events, not their inputs or text (the rows').
    /// A tab cache counts it.
    pub fn card_sync_bytes(&self) -> usize {
        self.card_live.bytes() + crate::cards::map_bytes(&self.card_touched)
    }

    /// Let go of what the card sync keeps to read what changed (a tab left
    /// for the cache: its next sync, if any, reads every row).
    pub fn shed_card_sync(&mut self) {
        self.card_unkeep();
    }

    /// Moves whenever the cards of [`Transcript::cards`] change, or the
    /// times of the rows that ask them ([`Item::at`], as the history
    /// settled them): what is built from the cards and their times is
    /// built again only when this moves. One counter for the process, so
    /// a revision this moved to is no other transcript's (two that never
    /// moved, empty or cloned, share theirs).
    pub fn cards_rev(&self) -> u64 {
        self.card_rev
    }

    /// The blocks' input's revision (blocks.md §1.7): it moves when the
    /// board's input does (the history's events, the live turn's as the
    /// board reads them), and only then, so a desk schedules the board's
    /// work again only when this moves. One counter for the process.
    pub fn blocks_rev(&self) -> u64 {
        self.blocks_rev
    }

    /// The board's input now ([`crate::blocks::Input`]): `None` with no
    /// block call in the history or the live turn.
    pub fn blocks_input(&self) -> Option<crate::blocks::Input> {
        crate::blocks::Input::of(&self.blocks, &self.live_log).map(|mut i| {
            i.rev = self.blocks_rev;
            i
        })
    }

    /// Whether the board's jobs keep the bound board itself, from the next
    /// one on ([`crate::blocks::HistoryBlocks::keep_bound`]): while a draft
    /// is held over this history's board (D8's pre-check).
    pub fn blocks_keep_bound(&self, on: bool) {
        self.blocks.keep_bound(on);
    }

    /// See [`Transcript::blocks_keep_bound`].
    pub fn blocks_keeps_bound(&self) -> bool {
        self.blocks.keeps_bound()
    }

    /// A block call in the history or the live turn: the board draws them.
    pub fn has_blocks(&self) -> bool {
        self.blocks.has_blocks() || self.live_log.has_blocks()
    }

    /// The history's epoch ([`crate::blocks::HistoryBlocks::epoch`]): a
    /// board folded from another epoch's input is another history's.
    pub fn blocks_epoch(&self) -> u64 {
        self.blocks.epoch()
    }

    /// The history's events read so far: within an epoch it only grows.
    pub fn blocks_len(&self) -> usize {
        self.blocks.len()
    }

    /// What the board's input and its output keep, heap included (bytes):
    /// the history's blocks with its worker's fold
    /// ([`crate::blocks::HistoryBlocks::bytes`]), the live turn's log
    /// ([`crate::blocks::LiveLog::bytes`]), and the board the rows draw
    /// ([`crate::blocks::Drawn::bytes`]), each owner once: a row's blocks
    /// are the board's, but for a row's own entry (a committed fate added
    /// to the board's: [`crate::blocks::RowBlocks::of`]).
    pub fn blocks_bytes(&self) -> usize {
        use crate::blocks::RowBlocks;
        let drawn = self.drawn.as_deref();
        let own = |(id, b): (u64, &Arc<RowBlocks>)| {
            let board = drawn.and_then(|d| d.rows.get(&id)).is_some_and(|r| Arc::ptr_eq(r, b));
            if board || RowBlocks::is_shared(b) { 0 } else { b.own_bytes() }
        };
        let rows: usize = self.items.iter().filter_map(|i| Some((i.id, i.blocks.as_ref()?))).map(own).sum();
        self.blocks.bytes() + self.live_log.bytes() + drawn.map_or(0, |d| d.bytes) + rows
    }

    /// The frame's work for the board's live input so far: the events its
    /// live log wrote and moved (tests: the events each live event adds,
    /// never the turn so far).
    #[doc(hidden)]
    pub fn blocks_work(&self) -> usize {
        self.live_log.work()
    }

    /// The live turn's log (tests: what it keeps).
    #[doc(hidden)]
    pub fn blocks_live(&self) -> &crate::blocks::LiveLog {
        &self.live_log
    }

    /// Where row `id`'s message is in the board's input
    /// ([`crate::blocks::Worker::event_of`]): `None` while a job holds the
    /// worker (ask again), never waiting for it on this thread.
    pub fn blocks_event_of(&self, id: u64) -> Option<Option<usize>> {
        match self.blocks.worker().try_lock() {
            Ok(w) => Some(w.event_of(id)),
            Err(std::sync::TryLockError::Poisoned(p)) => Some(p.into_inner().event_of(id)),
            Err(std::sync::TryLockError::WouldBlock) => None,
        }
    }

    /// What the history's worker keeps ([`crate::blocks::Retained`]).
    pub fn blocks_retained(&self) -> crate::blocks::Retained {
        self.blocks.worker().lock().unwrap_or_else(std::sync::PoisonError::into_inner).retained()
    }

    /// The board the rows draw, the last one published.
    pub fn drawn(&self) -> Option<&Arc<crate::blocks::Drawn>> {
        self.drawn.as_ref()
    }

    /// A finished board for the rows to draw ([`Item::blocks`]; `None`: no
    /// board, as after a `/clear`): the rows it or the last one draws on,
    /// and those of calls it says committed, are drawn again, and every
    /// changed row is touched; the first board of a history draws every row
    /// again. Rows are matched by id, so a board folded from an
    /// input the rows have moved past since draws on the rows still there,
    /// until the next one lands.
    pub fn set_drawn(&mut self, drawn: Option<Arc<crate::blocks::Drawn>>) {
        let old = std::mem::replace(&mut self.drawn, drawn);
        let Some(d) = self.drawn.clone() else {
            self.fate_epoch = 0;
            for it in &mut self.items {
                it.fate = None;
            }
            self.redraw_blocks();
            return;
        };
        let committed: HashMap<u64, crate::blocks::Fate> = d.committed.iter().copied().collect();
        if d.epoch != self.fate_epoch {
            // Another history's first board: its committed calls are all.
            self.fate_epoch = d.epoch;
            for it in &mut self.items {
                it.fate = committed.get(&it.id).copied();
            }
            self.redraw_blocks();
        } else {
            let mut ids: HashSet<u64> = d.rows.keys().chain(committed.keys()).copied().collect();
            ids.extend(old.iter().flat_map(|o| o.rows.keys().copied()));
            let mut changed = Vec::new();
            for (ix, it) in self.items.iter_mut().enumerate().filter(|(_, it)| ids.contains(&it.id)) {
                if let Some(&f) = committed.get(&it.id) {
                    it.fate = Some(f);
                }
                // The board's own, even if the same as the one before: an
                // older board's copy is let go (one owner, counted once).
                let want = crate::blocks::RowBlocks::of(Some(&d), it.id, it.fate);
                if it.blocks != want {
                    changed.push(ix);
                }
                it.blocks = want;
            }
            for ix in changed {
                self.touch(ix);
            }
        }
        if d.epoch == self.blocks.epoch() {
            self.blocks.took(d.committed_to);
        }
    }

    /// Every row's blocks as [`Transcript::drawn`] and its call's committed
    /// fate say; changed rows touched.
    fn redraw_blocks(&mut self) {
        let mut changed = Vec::new();
        for (ix, it) in self.items.iter_mut().enumerate() {
            let want = crate::blocks::RowBlocks::of(self.drawn.as_deref(), it.id, it.fate);
            if it.blocks != want {
                changed.push(ix);
            }
            it.blocks = want;
        }
        for ix in changed {
            self.touch(ix);
        }
    }

    /// The board's input again: [`Transcript::blocks_rev`] moves if the
    /// history's events or the live log's did (its version: nothing of the
    /// turn is read here, the log wrote each event as it came). Rows folded
    /// again (the history replaced them) draw the last board's blocks
    /// until the next one lands, so nothing blinks; no other row is read.
    fn sync_blocks(&mut self) {
        self.blocks.prune();
        // With no block call there is no board: its live turn is no input.
        let live = if self.has_blocks() { self.live_log.version() } else { (0, 0) };
        let seen = (self.blocks.epoch(), self.blocks.len(), live);
        if self.blocks_seen != seen {
            self.blocks_seen = seen;
            self.blocks_rev = next_card_rev();
        }
        if std::mem::take(&mut self.rows_moved) && (self.drawn.is_some() || self.fate_epoch != 0) {
            self.redraw_blocks();
        }
    }

    /// The agent cards' fold of the history alone, without the live turn:
    /// the bindings the history confirms. A click answers a card only
    /// while this holds it as it was drawn, on a settled history
    /// ([`Transcript::history_settled`]): the live rows draw a card before
    /// the history has it, and the history wins when it lands (Shady #81
    /// P2-1).
    pub fn history_cards(&self) -> &cards_spec::fold::Fold {
        self.cards.fold()
    }

    /// The history folded is the one the latest `Conversation` digest
    /// describes, its length and hash (synaps-cards §3.5, "settled view";
    /// [`crate::history::HistoryMirror::matches`]), or no digest came since
    /// the attach's snapshot. After a digest that disagrees the client asks
    /// for the history again: until it lands, not settled; nor after the
    /// daemon said it dropped events ([`Transcript::resyncing`]).
    pub fn history_settled(&self) -> bool {
        !self.swap_pending && !self.resyncing && self.digest.as_ref().is_none_or(|d| self.mirror.agrees(d))
    }

    /// The daemon said it dropped events for this attachment and carried on
    /// (its "event stream lagged" notice, [`crate::protocol::stream_lagged`]):
    /// the turn's checkpoint and its last digest may be among them, so the
    /// history held, and the digest before the notice, are no word on
    /// anything since. The client asks for the history again at once
    /// ([`crate::Client`], as after a swap); until that lands (a
    /// `HistoryUpdate::Replace`), not settled. Everything after the notice
    /// came after what was dropped (one ordered broadcast), so the history
    /// that lands then is past the gap. A reattach ends it too (its
    /// snapshot).
    pub fn resyncing(&self) -> bool {
        self.resyncing
    }

    /// The steer the engine holds for its next round or turn, by the latest
    /// word (meaningful on a settled view, [`Transcript::history_settled`],
    /// whose slot is known, [`Transcript::slot_known`]).
    pub fn queued_message(&self) -> Option<&str> {
        self.queued.as_deref()
    }

    /// What [`Transcript::queued_message`] says is the engine's word since
    /// the last events the daemon dropped for this attachment, if it
    /// dropped any. On its notice the slot is unknown: the digest that
    /// moved it, and the echoes, may be among what was dropped, and the
    /// history asked for again has no slot (a `Messages` reply). It is
    /// known again only from an event on this attachment's own ordered
    /// stream that states it, at its place: a `Conversation` digest after
    /// the notice, a `Dequeued` after it (the daemon sends one only once
    /// it took the slot: empty, SynapsCLI `189a5a19`,
    /// `session/actor.rs:3512-3514` and `:3630-3632`), or an attach's
    /// snapshot. Not `SteeringDelivered`: the daemon clears the slot only
    /// if it holds that text, and then says so with the digest it sends
    /// next (`:3839-3843`); nor `Steered` (a driver's leaves the slot,
    /// `:3327`). Nothing read out of band: no query answers the slot, and
    /// an attach on another connection can't be told from another
    /// client's (Shady #81 round 5). Not empty: unknown. A steer read as
    /// lost on a stale slot is sent twice when the engine holds it
    /// (Shady #81 round 4).
    pub fn slot_known(&self) -> bool {
        !self.slot_unknown
    }

    /// A compaction runs: one heard to start (`CompactionStarted`), not yet
    /// applied, failed or cancelled. An attach can't tell (its snapshot has
    /// no flag): `false` after one.
    pub fn compacting(&self) -> bool {
        self.compacting
    }

    pub fn title(&self) -> Option<&str> {
        self.title.as_deref()
    }

    pub fn pending_prompts(&self) -> &[PromptRequest] {
        &self.pending_prompts
    }

    /// Whether a turn ran when prompt `id` resolved: an answer lets it go
    /// on, a cancel resolves it first and ends the turn after. `None`: not
    /// among the last few resolved here.
    pub fn resolved_busy(&self, id: u64) -> Option<bool> {
        self.resolved.iter().rev().find(|r| r.0 == id).map(|r| r.1)
    }

    /// What the daemon applied when prompt `id` resolved (SynapsCLI #437),
    /// taken with its event ([`Transcript::apply_with`]). Kept for the
    /// last [`OUTCOMES_KEPT`] prompts this attachment raised and resolved,
    /// until the next attach (a restarted daemon numbers its prompts from 1
    /// again), so a card a window resolves frames later still has it
    /// however many resolved meanwhile (Shady #70 C70-3). `None`: a daemon
    /// that does not say, an outcome this build does not know.
    pub fn resolved_outcome(&self, id: u64) -> Option<crate::protocol::PromptOutcome> {
        self.outcomes.iter().rev().find(|o| o.0 == id).map(|o| o.1).filter(|o| *o != crate::protocol::PromptOutcome::Unknown)
    }

    /// [`Transcript::apply_with`] of the event sent as envelope `seq` (the
    /// session's, gapless; [`crate::Event::Session`]'s `seq`). The notes it
    /// adds know their event by `seq` and `ts` (when `ts` is known): an
    /// attach's replay of the same event adds none again
    /// ([`Transcript::load_attached`]).
    pub fn apply_seq(&mut self, ev: &SessionEvent, seq: u64, ts: &str, meta: &crate::protocol::EventMeta) {
        self.event_seq = Some(seq);
        self.apply_with(ev, ts, meta);
        self.event_seq = None;
    }

    /// [`Transcript::apply_at`] with what the event says beyond its typed
    /// form ([`crate::protocol::EventMeta`]), in one step: a resolution's
    /// outcome is the prompt's as it leaves the pending set.
    pub fn apply_with(&mut self, ev: &SessionEvent, ts: &str, meta: &crate::protocol::EventMeta) {
        let raised = match ev {
            SessionEvent::PromptResolved { prompt_id } => self.pending_prompts.iter().any(|p| p.id == *prompt_id).then_some(*prompt_id),
            _ => None,
        };
        self.apply_at(ev, ts);
        if let (Some(id), Some(o)) = (raised, meta.prompt_outcome) {
            if self.outcomes.len() == OUTCOMES_KEPT {
                self.outcomes.pop_front();
            }
            self.outcomes.push_back((id, o));
        }
    }

    /// Whether call `tool_id` showed it got past its gate: output streamed
    /// from it, or a result said it ran (done, failed, stopped at its
    /// limit) or that a cancel found it started ([`GateNote::StartedCancel`]).
    /// Kept once seen: a later bare cancel (the live result of a HALT is the
    /// bare phrase even after output, the history's says it started), a
    /// settle or a refold does not take it back (synaps-desk #64, C64-1).
    /// `ToolStarted` is not evidence: the daemon sends it before the gate.
    /// Kept as long as the call is in the transcript, however many calls
    /// come after it, and across a re-attach to the same session (Shady
    /// #64 r2, C64-1): a receipt reads it for as long as its call is there.
    pub fn past_gate(&self, tool_id: &str) -> bool {
        self.past_gate.contains(tool_id)
    }

    fn note_past_gate(&mut self, tool_id: &str) {
        if tool_id.is_empty() || !self.past_gate.insert(tool_id.to_string()) {
            return;
        }
        if !self.rebuilding {
            self.prune_past_gate();
        }
    }

    /// Past its size, let go of the calls no longer in the transcript (a
    /// bounded worker's dropped rows, another session's): only theirs. Never
    /// halfway through a rebuild (Shady #64 r3, C64-1), when a call still
    /// to be refolded is out of `items`.
    fn prune_past_gate(&mut self) {
        if self.past_gate.len() > self.past_gate_cap.max(PAST_GATE_KEPT) {
            let held: std::collections::HashSet<&str> =
                self.items.iter().filter_map(|i| i.tool.as_ref()).map(|t| t.tool_id.as_str()).collect();
            let mut kept = std::mem::take(&mut self.past_gate);
            kept.retain(|id| held.contains(id.as_str()));
            self.past_gate = kept;
            self.past_gate_cap = 2 * self.past_gate.len();
        }
    }

    /// Run `f`, a rebuild of the rows: [`Transcript::past_gate`] lets go
    /// of nothing until the outermost one is done.
    fn rebuild<R>(&mut self, f: impl FnOnce(&mut Self) -> R) -> R {
        let outer = std::mem::replace(&mut self.rebuilding, true);
        let r = f(self);
        self.rebuilding = outer;
        if !outer {
            self.prune_past_gate();
        }
        r
    }

    /// A result for `tool_id`: evidence it got past its gate, if it is.
    fn note_result(&mut self, tool_id: &str, result: &str, outcome: ToolOutcome) {
        let ran = matches!(outcome, ToolOutcome::Ok | ToolOutcome::Failed | ToolOutcome::Unknown)
            || gate_note(result, "") == Some(GateNote::StartedCancel);
        if ran {
            self.note_past_gate(tool_id);
        }
    }

    pub fn subagents(&self) -> &[Value] {
        &self.subagents
    }

    /// Whether a live `SubagentStart` / `SubagentDone` adds a notice
    /// ("subagent scout started: …"); on by default. A UI that shows the
    /// workers under their calls turns them off. Kept across attaches.
    pub fn set_subagent_notices(&mut self, on: bool) {
        self.no_subagent_notices = !on;
    }

    pub fn cost_usd(&self) -> f64 {
        self.cost_usd
    }

    /// Whether `update` folds onto this history (an append onto its
    /// length; a replacement, always): else [`TranscriptError::OutOfSync`].
    pub fn takes(&self, update: &HistoryUpdate) -> bool {
        match update {
            HistoryUpdate::Append { base_len, .. } => *base_len == self.history_len,
            HistoryUpdate::Replace { .. } => true,
        }
    }

    /// History messages folded so far.
    pub fn history_len(&self) -> usize {
        self.history_len
    }

    /// The session of the last [`Transcript::load_attached`].
    pub fn session_id(&self) -> Option<&str> {
        self.session_id.as_deref()
    }

    fn mark(&mut self, ix: usize) {
        self.dirty_from = Some(self.dirty_from.map_or(ix, |d| d.min(ix)));
    }

    /// The change since the last call, if any.
    pub fn take_splice(&mut self) -> Option<Splice> {
        let start = self.dirty_from.take()?;
        let s = Splice { start: start.min(self.clean_len), old_len: self.clean_len, new_len: self.items.len() };
        self.clean_len = self.items.len();
        Some(s)
    }

    fn push(&mut self, kind: ItemKind, text: String, tool: Option<ToolCall>, streaming: bool, reuse: &mut Reuse) -> usize {
        self.push_at(self.items.len(), kind, text, tool, streaming, reuse)
    }

    /// A row at `ix` (rows after it move down one).
    fn push_at(&mut self, ix: usize, kind: ItemKind, text: String, tool: Option<ToolCall>, streaming: bool, reuse: &mut Reuse) -> usize {
        // Reuse the next row of this kind within a short lookahead, dropping
        // the rows skipped over (each entry is consumed at most once).
        let found = reuse.iter().take(REUSE_LOOKAHEAD).position(|&(k, ..)| k == kind);
        let (id, rev) = match found {
            Some(p) => {
                let (_, id, rev) = reuse.drain(..=p).next_back().expect("p is in range");
                (id, rev + 1)
            }
            None => {
                self.next_id += 1;
                (self.next_id, 0)
            }
        };
        if ix < self.items.len() {
            for t in self.tools.values_mut().filter(|t| **t >= ix) {
                *t += 1;
            }
        }
        if let Some(t) = &tool {
            self.tools.insert(t.tool_id.clone(), ix);
        }
        if self.stamp.is_none() && !self.event_ts.is_empty() {
            self.stamp = Some(Arc::from(self.event_ts.as_str()));
        }
        let at = self.stamp.clone();
        self.items.insert(
            ix,
            Item {
                id,
                rev,
                kind,
                text,
                tool,
                streaming,
                at,
                event: None,
                form: None,
                anchor: None,
                origin: None,
                card: None,
                blocks: None,
                kept_input: None,
                seq: [0; 2],
                fate: None,
                images: None,
                docs: None,
            },
        );
        self.mark(ix);
        ix
    }

    /// A live row: above the events not delivered yet.
    fn push_new(&mut self, kind: ItemKind, text: String, tool: Option<ToolCall>, streaming: bool) -> usize {
        let ix = self.push_at(self.live_end(), kind, text, tool, streaming, &mut Reuse::new());
        // A user row is its message: it came now.
        if kind == ItemKind::User {
            self.came(ix, false);
        }
        ix
    }

    /// Row `ix`'s call (a user row's message), or its result, came now:
    /// its place in the live stream ([`Item::seq()`]), set once.
    fn came(&mut self, ix: usize, result: bool) {
        let k = usize::from(result);
        if self.items[ix].seq[k] == 0 {
            self.live_seq += 1;
            self.items[ix].seq[k] = self.live_seq;
            self.card_touch(ix);
        }
    }

    /// Where live rows end: the first of the last rows that are events not
    /// delivered yet ([`Transcript::pending`]), else the end.
    fn live_end(&self) -> usize {
        let mut end = self.items.len();
        while end > self.history_end && self.pending.contains(&self.items[end - 1].id) {
            end -= 1;
        }
        end
    }

    /// The engine dropped the events it held, with the conversation they
    /// were for (a `/clear`, Shady #22 N10; a `/resume`, N10′): so their
    /// rows, the held run at the end.
    fn drop_held(&mut self) {
        let run = self.live_end();
        if run < self.items.len() {
            self.items.truncate(run);
            self.mark(run);
        }
        self.pending.clear();
        self.stuck.clear();
    }

    /// Every event not delivered yet is (a turn started, ended or was
    /// aborted: the engine has put them in the conversation), but those it
    /// kept ([`Transcript::stuck`]): their rows stay where they are, and
    /// live rows go after them. The stuck ones stay held, last (under the
    /// others, if any came after them). A `never_persist` one right after
    /// the history is part of it now, kept there as a note is (no message
    /// will ever take it).
    fn deliver_all(&mut self) {
        let run = self.live_end();
        let pending = std::mem::take(&mut self.pending);
        if !self.stuck.is_empty() {
            let stuck = &self.stuck;
            let (mut rows, held): (Vec<Item>, Vec<Item>) = self.items.drain(run..).partition(|i| !stuck.contains(&i.id));
            rows.extend(held);
            self.items.extend(rows);
            self.mark(run);
            self.pending = pending.iter().copied().filter(|p| self.stuck.contains(p)).collect();
        }
        while let Some(it) = self.items.get(self.history_end).filter(|i| pending.contains(&i.id) && !self.pending.contains(&i.id)) {
            if !never_persist(it) {
                break;
            }
            self.history_end += 1;
        }
    }

    /// The engine kept the events it had not delivered (a failed turn puts
    /// back those steered and never taken; a failed or cancelled compaction
    /// keeps those buffered): until the next turn's end, which flushes them
    /// into the history. Their rows (not a `never_persist` one's: the
    /// engine keeps none) stay held until their message lands.
    fn stick(&mut self) {
        let from = self.history_end.min(self.items.len());
        for it in &self.items[from..] {
            if self.pending.contains(&it.id) && !never_persist(it) && !self.stuck.contains(&it.id) {
                self.stuck.push(it.id);
            }
        }
    }

    /// Stop holding row `id` (delivered).
    fn release(&mut self, id: u64) {
        self.pending.retain(|&p| p != id);
        self.stuck.retain(|&p| p != id);
    }

    /// Re-insert a kept note (same id; rev bumped as its index may differ).
    fn push_note(&mut self, mut item: Item, anchor: usize) {
        let ix = self.items.len();
        item.anchor = Some(anchor);
        item.rev += 1;
        self.items.push(item);
        self.mark(ix);
    }

    fn touch(&mut self, ix: usize) {
        self.items[ix].rev += 1;
        self.mark(ix);
        self.card_touch(ix);
    }

    /// Let go of what the card sync keeps to read what changed (the cards'
    /// fold kept): the next sync reads every row. What takes live rows
    /// away frees it here, not at the next sync.
    fn card_unkeep(&mut self) {
        self.card_kept = false;
        self.card_touched = HashMap::new();
        self.card_live.unkeep();
    }

    /// Row `ix` changed: the next card sync reads it, if it is a call or a
    /// user message ([`Transcript::card_touched`]).
    fn card_touch(&mut self, ix: usize) {
        let it = &self.items[ix];
        if self.card_kept && matches!(it.kind, ItemKind::Tool | ItemKind::User) {
            self.card_touched.insert(it.id, ix);
        }
    }

    /// Take every row, split into notes (kept) and reusable ids; the rows
    /// themselves are kept in `self.before` for [`Transcript::keep_revs`].
    fn take_rows(&mut self, from: usize) -> (Vec<Item>, Reuse) {
        self.mark(from);
        self.rows_moved = true;
        self.tools.retain(|_, ix| *ix < from);
        let mut notes = Vec::new();
        let mut reuse = Reuse::new();
        for it in self.items.drain(from..) {
            if it.anchor.is_some() {
                notes.push(it);
            } else {
                reuse.push_back((it.kind, it.id, it.rev));
                self.before.push(it);
            }
        }
        self.card_unkeep();
        (notes, reuse)
    }

    /// Rows rebuilt from history (an attach, a history append or replace)
    /// that came out exactly as they were keep their old `rev`: a UI's
    /// strings and measured heights for `(id, rev)` stay valid, so a
    /// re-attach redraws only what changed. A row that differs keeps the
    /// newer `rev`, which is past every one it had.
    ///
    /// A row's time is the first one it had ([`Item::at`]), as the TUI's
    /// live rows: the daemon dates a message when its round ends, which can
    /// be minutes after its row started streaming, and a time that moved
    /// would move the row's day too. The history's time fills only a row
    /// that had none. Unless `carry` is false (the conversation was
    /// swapped: its ids are reused for other messages), and only from the
    /// row's own form.
    fn keep_revs(&mut self, carry: bool) {
        if self.before.is_empty() {
            return;
        }
        let before: HashMap<u64, Item> = std::mem::take(&mut self.before).into_iter().map(|i| (i.id, i)).collect();
        let drawn = self.drawn.clone();
        for it in self.items.iter_mut().filter(|i| i.anchor.is_none()) {
            let Some(o) = before.get(&it.id) else { continue };
            // The same call, folded again: it keeps its committed fate
            // until the new history's board says (nothing blinks).
            if carry
                && o.fate.is_some()
                && it.fate.is_none()
                && o.tool.as_ref().zip(it.tool.as_ref()).is_some_and(|(a, b)| a.tool_id == b.tool_id)
            {
                it.fate = o.fate;
                it.blocks = crate::blocks::RowBlocks::of(drawn.as_deref(), it.id, it.fate);
            }
            // An event row refolded from its form keeps what only its frame
            // had (sender, ASK, time; a `local_only` text): the same event.
            if carry
                && o.kind == ItemKind::Event
                && it.kind == ItemKind::Event
                && o.event.as_ref().is_some_and(|e| e.timestamp.is_some())
                && it.event.as_ref().is_some_and(|e| e.timestamp.is_none())
                && o.form.is_some()
                && o.form == it.form
            {
                it.event.clone_from(&o.event);
                it.text.clone_from(&o.text);
            }
            let same = match (&o.tool, &it.tool) {
                (Some(a), Some(b)) => a.tool_id == b.tool_id,
                (None, None) => o.text == it.text,
                _ => false,
            };
            if carry && o.at.is_some() && o.kind == it.kind && same {
                it.at = o.at.clone();
            }
            if o.kind == it.kind
                && o.streaming == it.streaming
                && o.text == it.text
                && o.tool == it.tool
                && o.event == it.event
                && o.card == it.card
                && o.blocks == it.blocks
                && o.images == it.images
                && o.docs == it.docs
            {
                it.rev = o.rev;
            }
        }
    }

    /// Replace everything with an attach snapshot (`Attached`), then replay
    /// the in-flight turn's events. A re-attach to the same session (after a
    /// reload) keeps row ids and notes; another session starts fresh.
    pub fn load_attached(&mut self, a: &Attached) -> Result<(), TranscriptError> {
        self.load(a, Messages::Read(&a.conversation.api_messages))
    }

    /// [`Transcript::load_attached`], its rows' text taken out of `a`'s
    /// history, not copied, as [`Transcript::take_hashed`] takes it: as
    /// destructive (`a` is no longer the snapshot its `hashed` was made
    /// from, so is never loaded again).
    pub fn take_attached(&mut self, a: &mut Attached) -> Result<(), TranscriptError> {
        let mut messages = std::mem::take(&mut a.conversation.api_messages);
        let r = self.load(a, Messages::Take(&mut messages));
        a.conversation.api_messages = messages;
        r
    }

    /// An attach snapshot `a`, its history `messages`.
    fn load(&mut self, a: &Attached, messages: Messages<'_>) -> Result<(), TranscriptError> {
        if messages.all().is_empty() && a.conversation.messages_len > 0 {
            return Err(TranscriptError::DigestHistory);
        }
        let same = self.session_id.as_deref() == Some(a.meta.id.as_str());
        // A clear, resume or compaction made while detached (in the TUI,
        // another window) keeps the session's id and changes its journal.
        // The journal is the header's: the attach's `meta.journal_id` is
        // the one the session started with (0.11.1 sends its create-time
        // meta), and only an older daemon's header has no id.
        let journal = a.conversation.header.get("id").and_then(Value::as_str).unwrap_or(&a.meta.journal_id).to_string();
        let carry = same && self.journal_id == journal;
        let (notes, mut reuse) = if same { self.take_rows(0) } else { (Vec::new(), Reuse::new()) };
        // The replay sends again events whose notes these are (a tab that
        // comes back, a dropped link: the daemon keeps a turn's events
        // until the next one starts, the finished one's too).
        let kept_notes = notes.iter().filter_map(|n| n.origin.clone()).collect();
        let (next_id, clean_len, before) = (self.next_id, self.clean_len, std::mem::take(&mut self.before));
        let no_subagent_notices = self.no_subagent_notices;
        let pending = if same { std::mem::take(&mut self.pending) } else { Vec::new() };
        let stuck = if same { std::mem::take(&mut self.stuck) } else { Vec::new() };
        // Which calls ran: the same session's calls still are what they were.
        let (past_gate, past_gate_cap) = if same { (std::mem::take(&mut self.past_gate), self.past_gate_cap) } else { Default::default() };
        // The same conversation's rows draw its last board until the next
        // one lands (a reattach folds it again: nothing blinks).
        let drawn = if carry { self.drawn.take() } else { None };
        *self = Transcript {
            next_id,
            clean_len,
            before,
            no_subagent_notices,
            pending,
            stuck,
            past_gate,
            past_gate_cap,
            rebuilding: true,
            engine_pending: a.conversation.pending_events_len,
            session_id: Some(a.meta.id.clone()),
            journal_id: journal,
            compactions: if same { self.compactions } else { 0 },
            drawn,
            // Its log's bin carries over ([`crate::blocks::dispose`]).
            live_log: self.live_log.renewed(),
            ..Transcript::default()
        };
        self.dirty_from = Some(0);
        self.title = a.meta.title.clone().or_else(|| a.conversation.header.get("title").and_then(Value::as_str).map(str::to_string));
        self.cost_usd = a.conversation.cost;
        self.pending_prompts = a.pending_prompts.clone();
        // The client's reader hashed it (off the UI thread), else here.
        self.mirror = crate::history::HistoryMirror::default();
        let taken = self.mirror.replaced_hashed(messages.all(), None, a.hashed.as_ref());
        self.given(a.hashed.clone().filter(|_| taken));
        self.queued.clone_from(&a.conversation.queued_message);
        self.fold_with_notes(messages, notes, &mut reuse);
        self.given(None);
        self.busy = a.streaming;
        self.replaying = true;
        self.kept_notes = kept_notes;
        for env in &a.replay {
            if let Ok(ev) = env.decode() {
                self.apply_seq(&ev, env.seq, &env.ts, &crate::protocol::EventMeta::of(&env.event));
            }
        }
        self.kept_notes = HashSet::new();
        self.replaying = false;
        if !a.streaming {
            // No turn runs: a row still held is the engine's to flush at
            // the next turn's end, if it holds any (a turn failed while
            // detached), else delivered (and a `never_persist` one placed).
            self.busy = false;
            if self.engine_pending > 0 {
                self.stick();
            } else {
                self.stuck.clear();
            }
            self.deliver_all();
            self.settle();
        }
        self.sync_cards();
        self.keep_revs(carry);
        self.sync_card_times();
        // The rows, the history's and the replay's, are all back.
        self.rebuilding = false;
        self.prune_past_gate();
        Ok(())
    }

    /// An `Event::History` update from the client.
    pub fn apply_update(&mut self, update: &HistoryUpdate) -> Result<(), TranscriptError> {
        self.apply_hashed(update, None)
    }

    /// An `Event::History` update from the client, with what its reader
    /// hashed of it ([`Hashed`]): the mirror's hash is taken from there
    /// when it was fed onto this mirror's, so the messages aren't hashed
    /// again here (the UI thread); else worked out here.
    pub fn apply_hashed(&mut self, update: &HistoryUpdate, hashed: Option<Hashed>) -> Result<(), TranscriptError> {
        let r = match update {
            HistoryUpdate::Append { base_len, messages } => self.fold_update(Some(*base_len), Messages::Read(messages), hashed),
            HistoryUpdate::Replace { messages } => self.fold_update(None, Messages::Read(messages), hashed),
        };
        self.given(None);
        r
    }

    /// [`Transcript::apply_hashed`], its rows' text taken out of `update`'s
    /// messages, not copied: a message's string content, a text block
    /// that is its row's whole text, a thinking block, each left empty
    /// there once its message is folded. What reads `update` after reads
    /// no such text (its tool calls, results, images and documents are
    /// left whole).
    ///
    /// Destructive: once taken, `update` is no longer the history `hashed`
    /// was made from (its text is gone), so neither may be replayed, nor
    /// paired again ([`Hashed`]'s contract). Take an update once, then
    /// drop it; a caller that needs the history intact reads it
    /// ([`Transcript::apply_hashed`]).
    pub fn take_hashed(&mut self, update: &mut HistoryUpdate, hashed: Option<Hashed>) -> Result<(), TranscriptError> {
        let r = match update {
            HistoryUpdate::Append { base_len, messages } => self.fold_update(Some(*base_len), Messages::Take(messages), hashed),
            HistoryUpdate::Replace { messages } => self.fold_update(None, Messages::Take(messages), hashed),
        };
        self.given(None);
        r
    }

    /// What the client's reader worked out beside the history ([`Hashed`])
    /// for the fold under way, if the mirror took its hash: all of it or
    /// none (Shady #190: a handover refused is worked out here whole).
    fn given(&mut self, hashed: Option<Hashed>) {
        (self.first_given, self.images_given) = hashed.map(|h| (h.first, h.images)).unwrap_or_default();
    }

    /// An update's `messages`: appended after the first `base_len`, or
    /// (`None`) the whole history.
    fn fold_update(&mut self, base_len: Option<usize>, messages: Messages<'_>, hashed: Option<Hashed>) -> Result<(), TranscriptError> {
        match base_len {
            Some(base_len) => {
                if base_len != self.history_len {
                    return Err(TranscriptError::OutOfSync { have: self.history_len, base_len });
                }
                let taken = self.mirror.append_hashed(messages.all(), hashed.as_ref());
                self.given(hashed.filter(|_| taken));
                self.rebuild(|t| t.append_history(messages));
            }
            None => {
                // The history asked for again: one that still disagrees with
                // the digest on the hash alone is trusted by its length, as
                // the client's mirror does.
                let was = (self.mirror.len(), self.mirror.hash());
                let taken = self.mirror.replaced_hashed(messages.all(), self.digest.as_ref(), hashed.as_ref());
                self.given(hashed.filter(|_| taken));
                self.swap_pending = false;
                self.resyncing = false;
                // The history folded already, again (its length and hash).
                let again = (self.mirror.len(), self.mirror.hash()) == was;
                self.rebuild(|t| t.replace_history(messages, again));
            }
        }
        Ok(())
    }

    /// A full `MessageHistory` without a mirror (benches, digest-less
    /// replays): longer or equal is taken as an append, shorter as a
    /// replacement. Clients get [`HistoryUpdate`]s instead, which tell.
    pub fn apply_history(&mut self, messages: &[Value]) {
        self.rebuild(|t| {
            if messages.len() >= t.history_len {
                let start = t.history_len;
                t.mirror.append(&messages[start..]);
                t.append_history(Messages::Read(&messages[start..]));
            } else {
                t.mirror.reset(messages);
                t.replace_history(Messages::Read(messages), false);
            }
        });
    }

    /// Fold `messages` after the history folded so far. Live rows since
    /// the last fold are replaced by their history form (ids reused by
    /// kind); notes among them stay, after the new rows.
    fn append_history(&mut self, mut messages: Messages<'_>) {
        let (notes, mut reuse) = self.take_rows(self.history_end);
        let notes = self.hold_events(notes, messages.all());
        let n = messages.all().len();
        for i in 0..n {
            self.fold_at = self.history_len + i;
            self.fold_nth(&mut messages, i, &mut reuse);
        }
        self.history_len += n;
        let (pending, mut notes): (Vec<Item>, Vec<Item>) = notes.into_iter().partition(|n| self.pending.contains(&n.id));
        notes.append(&mut self.held);
        for n in notes {
            self.push_note(n, self.history_len);
        }
        self.history_end = self.items.len();
        self.push_pending(pending);
        self.response_start = None;
        // The live turn it took is the history's now.
        self.live_log = self.live_log.renewed();
        if !self.busy {
            self.settle();
        }
        // The live rows it took were the cards' live ones too.
        self.cards_dirty = true;
        self.sync_cards();
        // An append matched this conversation's prefix: the rows it took
        // are its own live ones, whatever swap came before it (a resume of
        // the same journal has no replacement to consume the flag).
        self.keep_revs(true);
        self.sync_card_times();
    }

    /// Rebuild from a whole history (resync, rewrite, clear, compaction);
    /// `again`: it is the history folded already (its length and hash).
    ///
    /// A call is its id, and a history speaks for the calls it holds
    /// (Shady #196 R196-02). The daemon sends whole rounds only, each call
    /// with its result, and never the round still open: a resync's reply
    /// (`Messages`) is its last round checkpoint, with no replay
    /// (SynapsCLI `dev` `013d1c47`, `agent-engine` `runtime/stream.rs`
    /// ROUND CHECKPOINT, `session/actor.rs` `SessionQuery::Messages`). So:
    ///
    /// 1. While this conversation's turn runs, the history folded already,
    ///    again, changes no row: every row after it is the open round's,
    ///    unless a call a turn that ended left is among them (no running
    ///    turn's: rule 4 has it; Shady #197 R197-01). Then it folds, and
    ///    every row the running turn made since the last fold (its prompt,
    ///    thinking, text, calls and notes) is kept as it was, where it was,
    ///    as rule 4 keeps a call: that history holds none of them (Shady
    ///    #197 R197-05).
    /// 2. A call it holds with its result is the history's: that result
    ///    replaces what came live.
    /// 3. A call it holds without its result (the daemon sends none; an
    ///    older daemon's or a legacy session's history might) keeps what
    ///    this transcript has of it: a result that landed (its text, size,
    ///    status and fence), or output that came, provisional.
    /// 4. A call it lacks: a live one (since the last fold) of this
    ///    conversation's running turn is the open round's, kept as it was
    ///    after the history's rows (its round's checkpoint makes it the
    ///    history's); any other (the history rewrote it away, no turn
    ///    runs, or a turn that ended left it) goes. A call kept so when
    ///    its turn ends stays (cancelled, as any call a turn leaves) until
    ///    the next fold: the client asks for the history again at the end
    ///    of a turn a resync's reply landed in ([`crate::Client`]), whose
    ///    digest may agree with the reply already (a lag dropped a retried
    ///    response's reset and the checkpoint without its call).
    /// 5. The open round's other live rows (a prompt, text, thinking) are
    ///    kept by 1, the history folded already; a history past it has the
    ///    word on them (they come back with their checkpoint): nothing
    ///    tells them from a round it holds.
    ///
    /// None of it carries across a swapped conversation (a clear, a
    /// resume, a compaction): the history has the word.
    fn replace_history(&mut self, messages: Messages<'_>, again: bool) {
        let open = self.busy && !self.swapped;
        if open && again && !self.ended_calls() {
            return;
        }
        let (kept, response) = if open { self.take_open_rows(&held_calls(messages.all()), again) } else { (Vec::new(), None) };
        // This turn's notes (after the last fold) go at the end; after a
        // conversation swap they are the only ones that still apply.
        let live_from = self.history_end.min(self.items.len());
        for it in &mut self.items[live_from..] {
            if it.anchor.is_some() {
                it.anchor = Some(usize::MAX);
            }
        }
        let (mut notes, mut reuse) = self.take_rows(0);
        let swapped = std::mem::take(&mut self.swapped);
        if swapped {
            notes.retain(|n| n.anchor == Some(usize::MAX));
        }
        // Only the image places this history still has are remembered.
        let before = std::mem::take(&mut self.image_seen);
        self.image_before = (before.len() <= IMAGES_SEEN_MAX).then_some(before);
        self.fold_with_notes(messages, notes, &mut reuse);
        self.image_before = None;
        self.response_start = None;
        if !swapped {
            self.carry_calls();
        }
        self.keep_open_rows(kept, response);
        if !self.busy {
            self.settle();
        }
        self.sync_cards();
        self.keep_revs(!swapped);
        self.sync_card_times();
    }

    /// [`Transcript::replace_history`]'s rule 4: the running turn's live
    /// calls (since the last fold) that `calls` doesn't hold, taken out
    /// whole, in order; with `all` (rule 1's fold of the history folded
    /// already), every row it made since, its notes too, each to stay
    /// where it was. Not an event's row not delivered yet: those are the
    /// last rows, an earlier turn's held among them, and the fold puts
    /// them all back last, in their order ([`Transcript::push_pending`];
    /// Shady #198 R198-01). And, a response started since the last fold
    /// (each fold ends one), how many of them came before it.
    fn take_open_rows(&mut self, calls: &HashSet<String>, all: bool) -> (Vec<Item>, Option<usize>) {
        let (from, turn_from, start) = (self.history_end.min(self.items.len()), self.turn_from, self.response_start);
        let (mut at, mut before) = (from, 0);
        let pending = &self.pending;
        let kept = self
            .items
            .extract_if(from.., |it| {
                let take = it.id > turn_from && !pending.contains(&it.id) && it.tool.as_ref().map_or(all, |t| !calls.contains(&t.tool_id));
                before += usize::from(take && start.is_some_and(|s| at < s));
                at += 1;
                take
            })
            .collect();
        (kept, start.map(|_| before))
    }

    /// A live call (since the last fold) a turn that ended left: made
    /// before the running turn started ([`Transcript::turn_from`]).
    fn ended_calls(&self) -> bool {
        let from = self.history_end.min(self.items.len());
        self.items[from..].iter().any(|it| it.tool.is_some() && it.id <= self.turn_from)
    }

    /// [`Transcript::replace_history`]'s rule 3, after the fold: each call
    /// the history holds without its result (not landed) takes what the
    /// row it replaced had of the same call ([`Transcript::before`]): its
    /// output, result, size, fence, gap and place among the calls heard
    /// start, and its status if its result came (else the history's). One
    /// the history holds the result of is the history's.
    fn carry_calls(&mut self) {
        if !self.items.iter().any(|i| i.tool.as_ref().is_some_and(|t| !t.landed)) {
            return;
        }
        let had: HashMap<&str, &ToolCall> = self.before.iter().filter_map(|i| i.tool.as_ref()).map(|t| (t.tool_id.as_str(), t)).collect();
        for it in &mut self.items {
            let Some(t) = it.tool.as_mut().filter(|t| !t.landed) else { continue };
            let Some(h) = had.get(t.tool_id.as_str()) else { continue };
            t.result.clone_from(&h.result);
            t.tail.clone_from(&h.tail);
            (t.whole, t.landed, t.gap, t.started) = (h.whole, h.landed, h.gap, h.started);
            if h.landed {
                t.status = h.status;
            }
        }
    }

    /// Rules 4 and 1, after the fold: the running turn's rows `kept`, back
    /// as they were after the history's rows (above the events not
    /// delivered yet), its open response from the `response`th of them on,
    /// if one was open; the live log hears them again as it heard them, a
    /// round after the history: a prompt, a response's text and thinking,
    /// its calls. (A delivered steer has no row: a log renewed here lacks
    /// its user message until the checkpoint, whose history has it.) An
    /// open response with no row to keep keeps its start all the same: a
    /// reset takes what comes after it (Shady #198 R198-02).
    fn keep_open_rows(&mut self, kept: Vec<Item>, response: Option<usize>) {
        let (from, n) = (self.live_end(), kept.len());
        if let Some(k) = response {
            self.response_start = Some(from + k);
        }
        // No call's row is at `from` or after (the fold's are all before
        // the events not delivered yet): no index moves.
        for (k, it) in kept.into_iter().enumerate() {
            let (at, row, kind, note, t) = (from + k, it.id, it.kind, it.is_note(), it.tool.clone());
            self.items.insert(at, it);
            self.mark(at);
            // Where the open response started. The log, renewed or after a
            // prompt, opens a round for what comes first all the same
            // ([`crate::blocks::LiveLog::response`] tells it one after another's content).
            if response == Some(k) {
                self.live_log.response();
            }
            let Some(t) = t else {
                // A note (a notice, an event's row) is none of the turn's
                // messages: the log heard none.
                if kind == ItemKind::User {
                    self.live_log.user(&self.blocks, &self.items[at].text, Some(row));
                } else if !note {
                    self.live_log.content(&self.blocks);
                }
                continue;
            };
            self.tools.insert(t.tool_id.clone(), at);
            self.live_log.started(&self.blocks, row, &t.tool_id, &t.name);
            if t.status != Some(ToolStatus::Streaming) {
                let input = self.items[at].kept_input.take();
                self.items[at].kept_input = self.live_log.call(&self.blocks, row, &t.tool_id, &t.name, input);
            }
            // A result past `PREVIEW_MAX` by its preview: the row keeps no more.
            if t.landed {
                self.live_log.result(&self.blocks, &t.tool_id, &t.result);
            }
        }
        // An open response nothing came in yet.
        if response == Some(n) {
            self.live_log.response();
        }
    }

    /// Fold a whole history from empty, interleaving `notes` by anchor.
    /// Events not delivered yet go last, whatever their anchors.
    fn fold_with_notes(&mut self, mut messages: Messages<'_>, notes: Vec<Item>, reuse: &mut Reuse) {
        let n = messages.all().len();
        self.after_summary = false;
        self.successor = messages.all().first().is_some_and(is_compaction_summary);
        self.cards = crate::cards::HistoryCards::default();
        self.blocks = crate::blocks::HistoryBlocks::default();
        self.live_log = self.live_log.renewed();
        self.cards_dirty = true;
        self.recount = true;
        let notes = self.hold_events(notes, messages.all());
        let (pending, mut notes): (Vec<Item>, Vec<Item>) = notes.into_iter().partition(|n| self.pending.contains(&n.id));
        notes.sort_by_key(|n| n.anchor);
        let mut notes = notes.into_iter().peekable();
        for i in 0..n {
            while let Some(note) = notes.next_if(|note| note.anchor.unwrap_or(0) <= i) {
                self.push_note(note, i);
            }
            self.fold_at = i;
            self.fold_nth(&mut messages, i, reuse);
        }
        for note in notes.chain(std::mem::take(&mut self.held)) {
            self.push_note(note, n);
        }
        self.history_len = n;
        self.history_end = self.items.len();
        self.push_pending(pending);
    }

    /// The rows of events not delivered yet, back after a fold: last, and
    /// after the history's end, so the next fold takes them again (for their
    /// message, or to put them last again).
    fn push_pending(&mut self, pending: Vec<Item>) {
        for n in pending {
            self.push_note(n, self.history_len);
        }
    }

    /// The live event rows among `notes` whose message is in `messages`,
    /// held for it ([`Transcript::held`]; delivered); the other notes back.
    fn hold_events(&mut self, notes: Vec<Item>, messages: &[Value]) -> Vec<Item> {
        if !notes.iter().any(|n| n.kind == ItemKind::Event) {
            return notes;
        }
        let mut forms: Vec<ExternalEvent> =
            messages.iter().flat_map(event_forms).filter_map(ExternalEvent::from_payload).filter(|e| !e.is_worker_note()).collect();
        // Every note's own form first; then, for those left, its id (a form
        // that drifted), never for a `never_persist` one (it has no message).
        // A note held takes its message's form: the fold finds it by that.
        let mut left = Vec::new();
        for mut n in notes {
            match forms.iter().position(|f| n.kind == ItemKind::Event && n.form.as_deref() == Some(f)) {
                Some(k) => {
                    n.form = Some(Arc::new(forms.remove(k)));
                    self.release(n.id);
                    self.held.push(n);
                }
                None => left.push(n),
            }
        }
        let mut rest = Vec::new();
        for mut n in left {
            let id = n.event.as_ref().filter(|_| n.kind == ItemKind::Event && !never_persist(&n)).map(|e| e.id.clone());
            match id.and_then(|id| forms.iter().position(|f| f.id == id)) {
                Some(k) => {
                    n.form = Some(Arc::new(forms.remove(k)));
                    self.release(n.id);
                    self.held.push(n);
                }
                None => rest.push(n),
            }
        }
        rest
    }

    /// A history message that is an event's agent form (`<event …>`): its
    /// row, the live one if it was seen ([`Transcript::held`]: same id, its
    /// live time and the fields only the live frame has), else a new one. A
    /// worker's note, or a form that does not parse, is a notice of the
    /// raw text, as before.
    fn fold_event(&mut self, s: &str, reuse: &mut Reuse) {
        let Some(ev) = ExternalEvent::from_payload(s).filter(|e| !e.is_worker_note()) else {
            self.push(ItemKind::Notice, s.to_string(), None, false, reuse);
            return;
        };
        let ev = Arc::new(ev);
        // `hold_events` gave each row it held its message's form.
        if let Some(k) = self.held.iter().position(|h| h.form.as_ref() == Some(&ev)) {
            let mut it = self.held.remove(k);
            it.anchor = None;
            it.form = Some(ev);
            let ix = self.items.len();
            self.items.push(it);
            self.mark(ix);
            return;
        }
        let ix = self.push(ItemKind::Event, ev.content.text.clone(), None, false, reuse);
        self.items[ix].event = Some(ev.clone());
        self.items[ix].form = Some(ev);
    }

    /// The `External` frame: its row, last (above it, every row streamed
    /// before; under it, none until the engine delivers it), a note until
    /// its message lands. A `never_persist` event, which the engine never
    /// delivers, is held so for the turn it came in (it stays where it was
    /// when the turn ends); idle, it goes where any live row goes. Not again for the same
    /// event ([`same_event`]: a replay, a frame after its history row),
    /// whose row then takes what only the frame has; another event with
    /// the same id is another row.
    fn live_event(&mut self, ev: &ExternalEvent) {
        if ev.is_worker_note() {
            return;
        }
        let shown = ev.shown();
        let form = ev.history();
        let hold = self.busy || ev.content.disclosure.as_deref() != Some("never_persist");
        if let Some(ix) = self.items.iter().rposition(|i| same_event(i, &shown, &form, self.replaying)) {
            if self.items[ix].event.as_ref().is_some_and(|e| e.timestamp.is_none()) && shown.timestamp.is_some() {
                self.items[ix].text.clone_from(&shown.content.text);
                self.items[ix].event = Some(Arc::new(shown));
                self.touch(ix);
            }
            // A replay (an attach's) of one not delivered: last again, until
            // its delivery replays too.
            let id = self.items[ix].id;
            if hold && self.items[ix].is_note() && !self.pending.contains(&id) && ix >= self.history_end {
                let it = self.items.remove(ix);
                for t in self.tools.values_mut().filter(|t| **t > ix) {
                    *t -= 1;
                }
                if let Some(s) = self.response_start.as_mut().filter(|s| **s > ix) {
                    *s -= 1;
                }
                self.items.push(it);
                self.mark(ix);
                self.pending.push(id);
            }
            return;
        }
        let at = if hold { self.items.len() } else { self.live_end() };
        let ix = self.push_at(at, ItemKind::Event, shown.content.text.clone(), None, false, &mut Reuse::new());
        let it = &mut self.items[ix];
        it.event = Some(Arc::new(shown));
        it.form = Some(Arc::new(form));
        it.anchor = Some(self.history_len);
        if hold {
            self.pending.push(it.id);
        }
    }

    /// `steering_delivered` with an event's form: the engine put it in the
    /// conversation, between two rounds, where its message will be. Its row
    /// (the frame's) goes first among those not delivered yet, and live rows
    /// go under it. Without a frame (attached after it), a row from the
    /// form, there.
    fn delivered(&mut self, h: ExternalEvent) {
        if h.is_worker_note() {
            return;
        }
        let run = self.live_end();
        let rows = &self.items[run..];
        let k = rows
            .iter()
            .position(|i| i.form.as_deref() == Some(&h))
            .or_else(|| rows.iter().position(|i| i.event.as_ref().is_some_and(|e| e.id == h.id)));
        if let Some(k) = k {
            let it = self.items.remove(run + k);
            self.release(it.id);
            self.items.insert(run, it);
            self.mark(run);
            return;
        }
        if self.items.iter().any(|i| i.form.as_deref() == Some(&h)) {
            return;
        }
        let ix = self.push_new(ItemKind::Event, h.content.text.clone(), None, false);
        let h = Arc::new(h);
        self.items[ix].event = Some(h.clone());
        self.items[ix].form = Some(h);
        self.items[ix].anchor = Some(self.history_len);
    }

    /// The daemon dropped events for this connection: each call without its
    /// result may have lost output there ([`ToolCall::gap`]).
    fn gaps(&mut self) {
        for ix in 0..self.items.len() {
            if let Some(t) = self.items[ix].tool.as_mut().filter(|t| !t.landed && !t.gap) {
                t.gap = true;
                self.touch(ix);
            }
        }
    }

    /// No turn runs: nothing streams and no tool is still pending. Tools
    /// without a result (aborted, interrupted) end `Cancelled`.
    fn settle(&mut self) {
        for ix in 0..self.items.len() {
            let it = &mut self.items[ix];
            let open_tool = it.tool.as_ref().and_then(|t| t.status).is_some_and(|s| !s.is_terminal());
            if !it.streaming && !open_tool {
                continue;
            }
            it.streaming = false;
            if let Some(t) = it.tool.as_mut().filter(|_| open_tool) {
                t.status = Some(ToolStatus::Cancelled);
            }
            // A call cut off ends now: its call and its result came.
            if open_tool {
                self.came(ix, false);
                self.came(ix, true);
            }
            self.touch(ix);
        }
    }

    /// The attachment ended: nothing will stream any more.
    pub fn set_detached(&mut self) {
        self.busy = false;
        self.settle();
        self.cards_dirty = true;
        self.sync_cards();
        // Nothing streams into it now: what reads what changed is no use.
        self.card_unkeep();
    }

    /// Message `i` of `messages` folded ([`Transcript::fold_message`]);
    /// when they are the fold's to take from, the text it lent its rows
    /// taken out of it after ([`Transcript::push_lent`]).
    fn fold_nth(&mut self, messages: &mut Messages<'_>, i: usize, reuse: &mut Reuse) {
        match messages {
            Messages::Read(ms) => self.fold_message(&ms[i], reuse),
            Messages::Take(ms) => {
                self.lent = Some(Vec::new());
                self.fold_message(&ms[i], reuse);
                self.take_lent(&mut ms[i]);
            }
        }
    }

    /// A row of `kind` whose text is `s`, the string at `at` in the
    /// message being folded: while the fold takes ([`Transcript::lent`]),
    /// moved there from the message once it is folded; else copied.
    fn push_lent(&mut self, kind: ItemKind, s: &str, at: Lent, reuse: &mut Reuse) -> usize {
        let text = if self.lent.is_some() { String::new() } else { copied(s.to_string()) };
        let ix = self.push(kind, text, None, false, reuse);
        let id = self.items[ix].id;
        if let Some(lent) = self.lent.as_mut() {
            lent.push((id, at));
        }
        ix
    }

    /// Message `m`, folded: the strings it lent its rows moved to them.
    fn take_lent(&mut self, m: &mut Value) {
        for (id, at) in self.lent.take().unwrap_or_default() {
            let content = m.get_mut("content");
            let s = match at {
                Lent::Content => content,
                Lent::Text(b) => content.and_then(|c| c.get_mut(b)).and_then(|b| b.get_mut("text")),
                Lent::Thinking(b) => content.and_then(|c| c.get_mut(b)).and_then(|b| b.get_mut("thinking")),
            };
            if let Some(Value::String(s)) = s
                && let Some(row) = self.items.iter_mut().rev().find(|i| i.id == id)
            {
                row.text = std::mem::take(s);
            }
        }
    }

    fn fold_message(&mut self, m: &Value, reuse: &mut Reuse) {
        // Its rows have its time or none: never the event's it came in.
        let outer = (std::mem::replace(&mut self.stamp, message_at(m).map(Arc::from)), std::mem::take(&mut self.event_ts));
        let first = self.items.len();
        self.fold_blocks(m, reuse);
        (self.stamp, self.event_ts) = outer;
        // Its rows are the ones it just pushed (notes go between messages).
        // Its cards' events read once: the history's cards and its blocks
        // share them (a user message's text copied once, not twice).
        let events = cards_spec::fold::events(std::slice::from_ref(m));
        self.cards.message(m, &self.items[first..], &events);
        // The first's generation, if the client's reader worked it out.
        if self.fold_at == 0
            && let Some(g) = self.first_given.take()
        {
            self.blocks.first_is(g);
        }
        self.blocks.message_with(m, &self.items[first..], events);
        self.cards_dirty = true;
        self.recount = true;
    }

    /// Every row's card ([`Item::card`]) as the fold now says: the
    /// history's, then the live rows'. A row whose card changed is touched.
    /// Read from what changed since the last sync when it can be
    /// ([`Transcript::step_cards`]); after what takes live rows away, from
    /// every row.
    fn sync_cards(&mut self) {
        if !std::mem::take(&mut self.cards_dirty) {
            return;
        }
        self.sync_blocks();
        let live = self.history_end.min(self.items.len());
        if std::mem::take(&mut self.recount) {
            self.live_cards = self.items[live..].iter().any(|i| i.tool.as_ref().is_some_and(|t| crate::cards::is_card_tool(&t.name)));
        }
        // No card called anywhere and none drawn: nothing to fold (a
        // session without cards pays only this, no row read).
        if self.cards.is_empty() && !self.live_cards && self.card_rows == 0 {
            if !self.card_live.fold().cards().is_empty() {
                self.card_rev = next_card_rev();
            }
            self.card_live = crate::cards::LiveCards::default();
            self.card_kept = false;
            self.card_touched = HashMap::new();
            return;
        }
        #[cfg(test)]
        if CARD_REREAD.get() {
            self.card_kept = false;
        }
        let touched = std::mem::take(&mut self.card_touched);
        if self.card_kept && self.step_cards(live, &touched) {
            return;
        }
        let had = std::mem::replace(&mut self.card_live, crate::cards::LiveCards::of(&self.cards, &self.items[live..]));
        self.card_visits += (self.items.len() - live) as u64;
        if had.fold().cards() != self.card_live.fold().cards() {
            self.card_rev = next_card_rev();
        }
        self.card_rows = self.card_live.want.len();
        let mut changed = Vec::new();
        self.card_visits += self.items.len() as u64;
        for (ix, it) in self.items.iter_mut().enumerate() {
            match self.card_live.want.get_mut(&it.id) {
                Some(card) => {
                    self.card_live.at.insert(it.id, ix);
                    match &it.card {
                        // The same card: the row's, kept, not a copy.
                        Some(was) if **was == **card => *card = was.clone(),
                        _ => {
                            it.card = Some(card.clone());
                            changed.push(ix);
                        }
                    }
                }
                None => {
                    if it.card.take().is_some() {
                        changed.push(ix);
                    }
                }
            }
        }
        self.card_live.share_closes();
        for ix in changed {
            self.touch(ix);
        }
        self.card_kept = true;
        self.sync_card_times();
    }

    /// The cards' sync of the rows `touched` alone (the calls and user rows
    /// that changed since the last, [`crate::cards::LiveCards::step`]), and
    /// of the rows whose card that changes. False if it can't be (a row
    /// moved, or changed otherwise than by new events): read them all.
    fn step_cards(&mut self, live: usize, touched: &HashMap<u64, usize>) -> bool {
        self.card_visits += touched.len() as u64;
        if touched.iter().any(|(&id, &ix)| self.items.get(ix).is_none_or(|i| i.id != id)) {
            return false;
        }
        let rows = touched.values().filter(|&&ix| ix >= live).map(|&ix| &self.items[ix]);
        let Some(step) = self.card_live.step(&self.cards, rows) else {
            return false;
        };
        if step.cards {
            self.card_rev = next_card_rev();
        }
        if step.rows.is_empty() {
            return true;
        }
        // Where each row is: a touched one's place, else where it was drawn.
        let mut at = touched.clone();
        for id in &step.rows {
            if !at.contains_key(id)
                && let Some(&ix) = self.card_live.at.get(id)
            {
                at.insert(*id, ix);
            }
        }
        let asked = |c: Option<&crate::cards::CardRow>| matches!(c, Some(crate::cards::CardRow::Ask(_)));
        let mut asks = false;
        let mut changed = Vec::new();
        for id in &step.rows {
            let ix = match at.get(id).copied().filter(|&ix| self.items.get(ix).is_some_and(|i| i.id == *id)) {
                Some(ix) => ix,
                None => {
                    // It moved (a row above it went): look for it.
                    self.card_visits += self.items.len() as u64;
                    match self.items.iter().position(|i| i.id == *id) {
                        Some(ix) => ix,
                        None => {
                            // Gone: nothing draws it.
                            self.card_live.at.remove(id);
                            continue;
                        }
                    }
                }
            };
            self.card_visits += 1;
            let card = self.card_live.want.get(id);
            asks |= asked(card.map(|c| &**c)) != asked(self.items[ix].card.as_deref());
            match card {
                Some(_) => self.card_live.at.insert(*id, ix),
                None => self.card_live.at.remove(id),
            };
            if self.items[ix].card.as_deref() != card.map(|c| &**c) {
                self.items[ix].card = card.cloned();
                changed.push(ix);
            }
        }
        let rows = self.card_live.want.len();
        // Redundant now (Shady #102): a row drawn first or last is an ask
        // whose own change set `asks` above. Kept, cheap, for a fold that
        // may draw an answer or a close with no ask.
        asks |= (rows == 0) != (self.card_rows == 0);
        self.card_rows = rows;
        // Its own touches are no change to read again.
        self.card_kept = false;
        for ix in changed {
            self.touch(ix);
        }
        self.card_kept = true;
        // The rows that ask a card changed: their times, in row order.
        if asks {
            let mut ixs = Vec::new();
            for (id, c) in &self.card_live.want {
                if !asked(Some(&**c)) {
                    continue;
                }
                self.card_visits += 1;
                match self.card_live.at.get(id).copied().filter(|&ix| self.items.get(ix).is_some_and(|i| i.id == *id)) {
                    Some(ix) => ixs.push(ix),
                    None => return false,
                }
            }
            ixs.sort_unstable();
            self.card_times_of(&ixs);
        }
        true
    }

    /// The times of the rows that ask a card ([`Item::at`]), once the
    /// history settled them (a time carried or filled by
    /// [`Transcript::keep_revs`]): the waiting order reads them, so a
    /// change moves [`Transcript::cards_rev`] as the cards' own do. Only
    /// the rows read, and none while no row draws a card.
    fn sync_card_times(&mut self) {
        let mut asks = Vec::new();
        if self.card_rows != 0 {
            self.card_visits += self.items.len() as u64;
            asks.extend((0..self.items.len()).filter(|&ix| matches!(self.items[ix].card.as_deref(), Some(crate::cards::CardRow::Ask(_)))));
        }
        self.card_times_of(&asks);
    }

    /// [`Transcript::sync_card_times`] of the rows `asks` (in row order).
    fn card_times_of(&mut self, asks: &[usize]) {
        let times = if self.card_rows == 0 {
            0
        } else {
            use std::hash::{Hash, Hasher};
            let mut h = std::collections::hash_map::DefaultHasher::new();
            for i in asks.iter().map(|&ix| &self.items[ix]) {
                (i.tool.as_ref().map(|t| t.tool_id.as_str()), i.at.as_deref()).hash(&mut h);
            }
            h.finish().max(1)
        };
        if times != self.card_times {
            self.card_times = times;
            self.card_rev = next_card_rev();
        }
    }

    fn fold_blocks(&mut self, m: &Value, reuse: &mut Reuse) {
        let role = m.get("role").and_then(Value::as_str).unwrap_or("");
        let content = m.get("content").unwrap_or(&Value::Null);
        // A compaction's two messages (#14), drawn as nothing, as the TUI
        // and the daemon's display projection do: the summary, and right
        // after it the daemon's acknowledgement, word for word (Shady
        // C63-1: not whatever the assistant said next; the projection draws
        // no string-content assistant message, this client draws all but
        // this one).
        let after_summary = std::mem::take(&mut self.after_summary);
        if is_compaction_summary(m) {
            self.after_summary = true;
            return;
        }
        if after_summary && role == "assistant" && content.as_str().is_some_and(|s| COMPACTION_ACKS.contains(&s)) {
            return;
        }
        match (role, content) {
            ("user", Value::String(s)) if is_event_form(role, s) => self.fold_event(s, reuse),
            ("user", Value::String(s)) => {
                self.push_lent(ItemKind::User, s, Lent::Content, reuse);
            }
            ("assistant", Value::String(s)) => {
                self.push_lent(ItemKind::Assistant, s, Lent::Content, reuse);
            }
            (_, Value::Array(blocks)) => {
                // A user message's own images (pasted, attached; the daemon's
                // word for one it retired is one too, not text): on its row.
                // A message of tool results has its images in them.
                let first = self.items.len();
                let results = blocks.iter().any(|b| b.get("type").and_then(Value::as_str) == Some("tool_result"));
                // Keyed by its conversation, its message's place and its
                // words: another message in that place (a rewind, a
                // compaction) is another image's place.
                let images = (role == "user" && !results)
                    .then(|| {
                        let conv = if self.journal_id.is_empty() { self.session_id.as_deref().unwrap_or("") } else { &self.journal_id };
                        let words: String = blocks
                            .iter()
                            .filter(|b| omitted_image(b).is_none())
                            .filter_map(|b| b.get("text").and_then(Value::as_str))
                            .collect::<Vec<_>>()
                            .join("\n");
                        let key = format!("{conv}@{}:{:08x}", self.fold_at, image_hash(&words) as u32);
                        images_of(blocks, &key, &self.images_given, |block| ImagePlace { message: self.fold_at, block, part: None })
                    })
                    .flatten()
                    .map(|i| self.remember_images(i));
                // Its documents, each a chip: a user message's own on its
                // row, a result's on its call's.
                let chips = docs::chips(blocks, self.fold_at as u64);
                let own: Vec<docs::DocChip> = chips.iter().filter(|c| c.call.is_none()).cloned().collect();
                let own = (role == "user" && !own.is_empty()).then(|| Arc::<[docs::DocChip]>::from(own));
                // The text blocks since the last other row (by place): one
                // lends its row its string; more are joined, a blank line
                // between each and the one before it, if that left any text.
                let mut text: Vec<usize> = Vec::new();
                let text_at = |at: usize| blocks[at].get("text").and_then(Value::as_str).unwrap_or("");
                let flush = |this: &mut Self, text: &mut Vec<usize>, reuse: &mut Reuse| {
                    if text.iter().any(|&at| !text_at(at).trim().is_empty()) {
                        let kind = if role == "assistant" { ItemKind::Assistant } else { ItemKind::User };
                        if let [at] = text[..] {
                            this.push_lent(kind, text_at(at), Lent::Text(at), reuse);
                        } else {
                            let mut joined = String::new();
                            for &at in text.iter() {
                                if !joined.is_empty() {
                                    joined.push_str("\n\n");
                                }
                                joined.push_str(text_at(at));
                            }
                            this.push(kind, copied(joined), None, false, reuse);
                        }
                    }
                    text.clear();
                };
                for (block, b) in blocks.iter().enumerate() {
                    match b.get("type").and_then(Value::as_str).unwrap_or("") {
                        // An event's form in a user message's blocks: its row.
                        "text" if b.get("text").and_then(Value::as_str).is_some_and(|t| is_event_form(role, t)) => {
                            flush(self, &mut text, reuse);
                            self.fold_event(b.get("text").and_then(Value::as_str).unwrap_or(""), reuse);
                        }
                        "text" if images.is_some() && omitted_image(b).is_some() => {}
                        "text" => text.push(block),
                        "thinking" => {
                            flush(self, &mut text, reuse);
                            let t = b.get("thinking").and_then(Value::as_str).unwrap_or("");
                            if !t.is_empty() {
                                self.push_lent(ItemKind::Thinking, t, Lent::Thinking(block), reuse);
                            }
                        }
                        "tool_use" => {
                            flush(self, &mut text, reuse);
                            let tool = ToolCall {
                                tool_id: b.get("id").and_then(Value::as_str).unwrap_or("").to_string(),
                                name: b.get("name").and_then(Value::as_str).unwrap_or("tool").to_string(),
                                input: preview(&compact(b.get("input").unwrap_or(&Value::Null))),
                                result: String::new(),
                                tail: String::new(),
                                whole: None,
                                landed: false,
                                gap: false,
                                status: Some(ToolStatus::Running),
                                started: 0,
                            };
                            let kept = crate::blocks::keeps_input(&tool.name)
                                .then(|| Arc::new(crate::blocks::canonical(b.get("input").unwrap_or(&Value::Null))));
                            let ix = self.push(ItemKind::Tool, String::new(), Some(tool), false, reuse);
                            self.items[ix].kept_input = kept;
                        }
                        "tool_result" => {
                            flush(self, &mut text, reuse);
                            let id = b.get("tool_use_id").and_then(Value::as_str).unwrap_or("");
                            let is_error = b.get("is_error").and_then(Value::as_bool).unwrap_or(false);
                            let result = result_text(b.get("content").unwrap_or(&Value::Null));
                            if let Some(&ix) = self.tools.get(id) {
                                let outcome = tool_outcome(&result, is_error);
                                self.note_result(id, &result, outcome);
                                if let Some(t) = self.items[ix].tool.as_mut() {
                                    t.status = Some(outcome.status());
                                    t.result = preview(&result);
                                    t.tail = tail(&result);
                                    t.whole = whole(&result);
                                    t.landed = true;
                                }
                                let read = self.items[ix].tool.as_ref().is_some_and(|t| t.name == "read");
                                let message = self.fold_at;
                                let place = |part| ImagePlace { message, block, part: Some(part) };
                                let images = match b
                                    .get("content")
                                    .and_then(Value::as_array)
                                    .and_then(|c| images_of(c, id, &self.images_given, place))
                                {
                                    // A read's image the history does not have (its
                                    // summary says there was one): missing.
                                    None if read && result.starts_with(READ_IMAGE) => Some(Arc::from([ImageBlock {
                                        key: Arc::from(format!("{id}#0")),
                                        source: ImageSource::Gone { why: Gone::Missing, was: None },
                                    }])),
                                    images => images,
                                };
                                self.items[ix].images = images.map(|i| self.remember_images(i));
                                let theirs: Vec<docs::DocChip> = chips.iter().filter(|c| c.call.as_deref() == Some(id)).cloned().collect();
                                self.items[ix].docs = (!theirs.is_empty()).then(|| theirs.into());
                                self.touch(ix);
                            }
                        }
                        _ => {}
                    }
                }
                flush(self, &mut text, reuse);
                if images.is_some() || own.is_some() {
                    // Its last row, else a row of its own (an image or a
                    // document alone).
                    let ix = match self.items[first..].iter().rposition(|i| i.kind == ItemKind::User) {
                        Some(at) => first + at,
                        None => self.push(ItemKind::User, String::new(), None, false, reuse),
                    };
                    self.items[ix].images = images;
                    self.items[ix].docs = own;
                }
            }
            _ => {}
        }
    }

    /// A row's images, each place's last image remembered: an image there
    /// is; a source of another kind forgets it; one gone (retired, left
    /// out, missing) was the image last seen there, if any.
    fn remember_images(&mut self, images: Arc<[ImageBlock]>) -> Arc<[ImageBlock]> {
        if self.image_seen.len() > IMAGES_SEEN_MAX {
            self.image_seen.clear();
        }
        let mut out = images.to_vec();
        for b in &mut out {
            match &mut b.source {
                ImageSource::Base64 { hash, .. } => {
                    self.image_seen.insert(b.key.clone(), *hash);
                }
                ImageSource::Gone { why: Gone::Retired | Gone::Unsendable | Gone::Missing, was } => {
                    *was = self.image_seen.get(&b.key).or_else(|| self.image_before.as_ref()?.get(&b.key)).copied();
                    if let Some(h) = *was {
                        self.image_seen.insert(b.key.clone(), h);
                    }
                }
                ImageSource::Gone { .. } | ImageSource::Url(_) => {
                    self.image_seen.remove(&b.key);
                }
            }
        }
        out.into()
    }

    fn live_tail(&self, kind: ItemKind) -> Option<usize> {
        let ix = self.live_end().checked_sub(1)?;
        let it = &self.items[ix];
        (ix >= self.history_end && it.kind == kind && it.streaming).then_some(ix)
    }

    fn append_live(&mut self, kind: ItemKind, delta: &str) {
        if let Some(ix) = self.live_tail(kind) {
            self.items[ix].text.push_str(delta);
            self.touch(ix);
        } else {
            self.end_streaming_text();
            self.push_new(kind, delta.to_string(), None, true);
        }
    }

    fn end_streaming_text(&mut self) {
        if let Some(ix) = self.live_end().checked_sub(1)
            && self.items[ix].streaming
            && self.items[ix].kind != ItemKind::Tool
        {
            self.items[ix].streaming = false;
            self.touch(ix);
        }
    }

    /// The time of call `tool_id`'s row (its message's, or its live
    /// event's), if it has one: a lookup of the row by its call, never a
    /// walk of the rows (D7's op log and revision labels, at most 256 a
    /// view).
    pub fn call_at(&self, tool_id: &str) -> Option<&Arc<str>> {
        let ix = self.tools.get(tool_id).copied()?;
        self.items.get(ix).filter(|i| i.tool.as_ref().is_some_and(|t| t.tool_id == tool_id)).and_then(|i| i.at.as_ref())
    }

    /// The conversation it holds (its journal): a compaction, a clear or a
    /// resume moves it on.
    pub fn journal(&self) -> &str {
        &self.journal_id
    }

    fn tool_mut(&mut self, tool_id: &str) -> Option<usize> {
        self.tools.get(tool_id).copied().filter(|&ix| ix < self.items.len())
    }

    /// Slash command `name`'s answer, as the TUI prints it into its
    /// scrollback: a client-side row at the end ([`ItemKind::Output`]), its
    /// command on the first line, then `text`. Never sent, not in the
    /// history; kept across history refolds as a notice is.
    pub fn output(&mut self, name: &str, text: &str) {
        self.notice(ItemKind::Output, format!("/{name}\n{}", text.trim_end()));
    }

    /// A client-side row: kept across history refolds, and across a
    /// re-attach's replay of the event that added it (its [`Origin`]).
    fn notice(&mut self, kind: ItemKind, text: impl Into<String>) {
        self.end_streaming_text();
        let origin = self.event_seq.filter(|_| !self.event_ts.is_empty()).map(|seq| (seq, Arc::from(self.event_ts.as_str())));
        if self.replaying && origin.as_ref().is_some_and(|o| self.kept_notes.contains(o)) {
            return;
        }
        let ix = self.push_new(kind, text.into(), None, false);
        self.items[ix].anchor = Some(self.history_len);
        self.items[ix].origin = origin;
    }

    /// One entry of a worker's watch journal (`Client::watch_subagent`), on
    /// a transcript of the worker's own: it replays through the same path
    /// as [`Transcript::apply`]'s stream events, so a worker's rows are the
    /// main conversation's rows. A steer it took in is a user row (unless
    /// it is a drained event's payload, `<event …>`: its parent's
    /// business); a failure is an error row with its category.
    pub fn apply_watch(&mut self, ev: &WatchEvent) {
        self.apply_watch_at(ev, "");
    }

    /// [`Transcript::apply_watch`] of an entry recorded at `at` (RFC 3339;
    /// empty: unknown): the rows it starts carry it ([`Item::at`]).
    pub fn apply_watch_at(&mut self, ev: &WatchEvent, at: &str) {
        self.event_ts.push_str(at);
        self.watch_event(ev);
        self.event_ts.clear();
        self.stamp = None;
    }

    fn watch_event(&mut self, ev: &WatchEvent) {
        match ev {
            WatchEvent::Steered { text } if !ExternalEvent::is_payload(text.trim_start()) => {
                self.end_streaming_text();
                let ix = self.push_new(ItemKind::User, text.clone(), None, false);
                self.live_log.user(&self.blocks, text, Some(self.items[ix].id));
            }
            // A drained event's payload: its parent's business (its history
            // holds it as a user message all the same).
            WatchEvent::Steered { text } => self.live_log.user(&self.blocks, text, None),
            WatchEvent::Failed { category } => self.notice(ItemKind::Error, format!("subagent failed [{category}]")),
            other => {
                if let Some(s) = other.to_stream() {
                    self.apply_stream(&s);
                }
            }
        }
    }

    /// A transcript fed by hand (a worker's): whether its run is still
    /// going. Settled when it stops (no row streams, an open tool ends
    /// `Cancelled`), as at a turn's end.
    pub fn set_busy(&mut self, busy: bool) {
        self.busy = busy;
        if !busy {
            self.settle();
        }
    }

    /// Drop the oldest rows of a transcript that has no history folded (a
    /// worker's, fed by [`Transcript::apply_watch`]) until at most
    /// `max_items` rows and about `max_bytes` of text, tool inputs and
    /// results are left (the newest row always stays). Returns how many
    /// went; the next splice starts at 0. A transcript with history is
    /// never trimmed (0).
    pub fn trim_live_front(&mut self, max_items: usize, max_bytes: usize) -> usize {
        if self.history_len != 0 || self.history_end != 0 {
            return 0;
        }
        let size =
            |i: &Item| 64 + i.text.len() + i.tool.as_ref().map_or(0, |t| t.tool_id.len() + t.name.len() + t.input.len() + t.result.len());
        let mut bytes: usize = self.items.iter().map(size).sum();
        let mut n = 0;
        while n + 1 < self.items.len() && (self.items.len() - n > max_items || bytes > max_bytes) {
            bytes -= size(&self.items[n]);
            n += 1;
        }
        if n == 0 {
            return 0;
        }
        self.items.drain(..n);
        // No history: no board reads the turn (a worker's), and its facts
        // would outgrow the rows they left.
        self.live_log = self.live_log.renewed();
        self.tools.retain(|_, ix| *ix >= n);
        for ix in self.tools.values_mut() {
            *ix -= n;
        }
        self.response_start = self.response_start.map(|s| s.saturating_sub(n));
        self.card_unkeep();
        self.mark(0);
        n
    }

    /// Apply one live session event.
    pub fn apply(&mut self, ev: &SessionEvent) {
        self.apply_at(ev, "");
    }

    /// [`Transcript::apply`] of an event sent at `ts` (its envelope's, RFC
    /// 3339; empty: unknown): the rows it starts carry it ([`Item::at`]).
    pub fn apply_at(&mut self, ev: &SessionEvent, ts: &str) {
        self.event_ts.push_str(ts);
        self.apply_event(ev);
        self.event_ts.clear();
        self.stamp = None;
        // What the cards read changes with a call's input or result, a
        // turn's start (its user message), a stream reset, a turn's end;
        // never with the deltas that stream text in.
        let delta = matches!(
            ev,
            SessionEvent::Stream {
                event: StreamEvent::Llm(
                    LlmEvent::Text { .. }
                        | LlmEvent::Thinking { .. }
                        | LlmEvent::ToolUseStart { .. }
                        | LlmEvent::ToolUseDelta { .. }
                        | LlmEvent::ToolResultDelta { .. }
                )
            }
        );
        self.cards_dirty |= !delta;
        self.sync_cards();
    }

    fn apply_event(&mut self, ev: &SessionEvent) {
        match ev {
            SessionEvent::TurnStarted { user_text, .. } => {
                self.busy = true;
                self.turn_from = self.next_id;
                self.deliver_all();
                if let Some(t) = user_text {
                    let ix = self.push_new(ItemKind::User, t.clone(), None, false);
                    self.live_log.user(&self.blocks, t, Some(self.items[ix].id));
                }
            }
            SessionEvent::Stream { event } => self.apply_stream(event),
            SessionEvent::Conversation { digest } => {
                if let Some(t) = digest.header.get("title").and_then(Value::as_str) {
                    self.title = Some(t.to_string());
                }
                // A digest that matches by hash trusts the hash again.
                self.mirror.matches(digest);
                self.queued.clone_from(&digest.queued_message);
                self.slot_unknown = false;
                self.digest = Some(crate::protocol::ConversationDigest { header: Value::Null, tokens: Value::Null, ..digest.clone() });
                self.cost_usd = digest.cost;
                self.engine_pending = digest.pending_events_len;
                if self.engine_pending == 0 {
                    // It holds none: none of ours is stuck (flushed, or
                    // dropped), so the next delivery delivers them.
                    self.stuck.clear();
                }
            }
            SessionEvent::Idle => {
                // Idle with events the engine still holds: the turn ended
                // with no end (its stream closed), or failed as an error
                // frame said.
                if self.engine_pending > 0 {
                    self.stick();
                }
                self.busy = false;
                self.deliver_all();
                self.settle();
            }
            SessionEvent::Prompt { request } => self.pending_prompts.push(request.clone()),
            SessionEvent::PromptResolved { prompt_id } => {
                self.pending_prompts.retain(|p| p.id != *prompt_id);
                if self.resolved.len() == 16 {
                    self.resolved.pop_front();
                }
                self.resolved.push_back((*prompt_id, self.busy));
            }
            SessionEvent::External { event } => self.live_event(event),
            // The input owner's own steer, whatever it looks like: events
            // come as `External` and `steering_delivered`, never so.
            // An agent card's answer (its grammar, synaps-cards §3.3): its
            // card says where it is (queued, then answered), never its JSON.
            // A card's answer, a block's hand-back: their own rows say.
            SessionEvent::Steered { text, .. }
                if cards_spec::message::parse(text).is_some()
                    || cards_spec::block::message::parse(cards_spec::block::message::split(text).0).is_some() => {}
            SessionEvent::Steered { text, .. } => self.notice(ItemKind::Notice, format!("steered: {text}")),
            SessionEvent::SystemNotice { text } => {
                // Events were dropped here ([`Transcript::resyncing`]): the
                // digest before them may describe a history they moved past,
                // and one after them is checked against the history asked
                // for again. A replay's is a past connection's.
                if crate::protocol::stream_lagged(text) && !self.replaying {
                    self.resyncing = true;
                    self.digest = None;
                    self.slot_unknown = true;
                    self.gaps();
                }
                self.notice(ItemKind::Notice, text.clone())
            }
            SessionEvent::Aborted { .. } => {
                self.busy = false;
                self.deliver_all();
                self.settle();
                self.notice(ItemKind::Notice, "turn aborted");
            }
            SessionEvent::Ended { reason } => self.notice(ItemKind::Notice, format!("session ended ({reason})")),
            SessionEvent::Cleared { session_id } => {
                self.drop_held();
                // Another conversation: no image place carries over.
                self.image_seen.clear();
                self.journal_id.clone_from(session_id);
                // Clearing an empty conversation changes nothing: its digest
                // matches, no replacement follows to consume the flag, and
                // a later unrelated one would drop this conversation's notes.
                self.swapped |= self.history_len > 0;
                self.notice(ItemKind::Notice, "conversation cleared");
            }
            SessionEvent::Resumed { new_id, clamp_notice, .. } => {
                self.swap_pending = true;
                self.drop_held();
                self.image_seen.clear();
                self.swapped = true;
                self.journal_id.clone_from(new_id);
                self.notice(ItemKind::Notice, format!("resumed {new_id}"));
                if let Some(n) = clamp_notice {
                    self.notice(ItemKind::Notice, n.clone());
                }
            }
            SessionEvent::CompactionStarted => self.compacting = true,
            SessionEvent::CompactionApplied { session_id, msg_count, .. } => {
                self.compacting = false;
                self.compactions += 1;
                self.swap_pending = true;
                self.swapped = true;
                self.journal_id.clone_from(session_id);
                self.notice(ItemKind::Notice, format!("conversation compacted ({msg_count} messages)"));
            }
            SessionEvent::CompactionFailed { message } => {
                self.compacting = false;
                self.stick();
                self.notice(ItemKind::Error, format!("compaction failed: {message}"))
            }
            SessionEvent::CompactionCancelled => {
                self.compacting = false;
                self.stick();
            }
            // The daemon took the slot (`queued_message`) and gives its
            // text back: empty now, at this place, dropped events or not
            // ([`Transcript::slot_known`]). A replay's is from before the
            // snapshot, which says the slot.
            SessionEvent::Dequeued { .. } if !self.replaying => {
                self.queued = None;
                self.slot_unknown = false;
            }
            SessionEvent::SubagentRows { rows } => self.subagents = rows.clone(),
            SessionEvent::Reloading { .. } => self.notice(ItemKind::Notice, "daemon reloading, reconnecting..."),
            _ => {}
        }
    }

    fn apply_stream(&mut self, ev: &StreamEvent) {
        match ev {
            StreamEvent::Llm(l) => match l {
                LlmEvent::ResponseStart => {
                    self.end_streaming_text();
                    self.response_start = Some(self.live_end());
                    self.live_log.response();
                }
                // The response's rows go; an event's that came meanwhile stays.
                LlmEvent::ResponseReset => {
                    if let Some(s) = self.response_start.filter(|&s| s >= self.history_end && s <= self.items.len()) {
                        let kept: Vec<Item> = self.items.drain(s..).filter(|i| i.kind == ItemKind::Event && i.is_note()).collect();
                        self.card_unkeep();
                        self.items.extend(kept);
                        self.tools.retain(|_, ix| *ix < s);
                        self.mark(s);
                        self.live_log.reset();
                    }
                }
                LlmEvent::Thinking { text } => {
                    self.live_log.content(&self.blocks);
                    self.append_live(ItemKind::Thinking, text)
                }
                LlmEvent::Text { text } => {
                    self.live_log.content(&self.blocks);
                    self.append_live(ItemKind::Assistant, text)
                }
                LlmEvent::ToolUseStart { tool_name, tool_id } => {
                    self.end_streaming_text();
                    self.live_cards |= crate::cards::is_card_tool(tool_name);
                    let tool = ToolCall {
                        tool_id: tool_id.clone(),
                        name: tool_name.clone(),
                        status: Some(ToolStatus::Streaming),
                        ..Default::default()
                    };
                    let ix = self.push_new(ItemKind::Tool, String::new(), Some(tool), true);
                    self.live_log.started(&self.blocks, self.items[ix].id, tool_id, tool_name);
                }
                LlmEvent::ToolUseDelta { tool_id, delta } => {
                    if let Some(ix) = self.tool_mut(tool_id) {
                        if let Some(t) = self.items[ix].tool.as_mut()
                            && t.input.len() < PREVIEW_MAX
                        {
                            t.input.push_str(delta);
                        }
                        self.touch(ix);
                    }
                }
                LlmEvent::ToolUse { tool_name, tool_id, input } => {
                    let ix = match self.tool_mut(tool_id) {
                        Some(ix) => ix,
                        None => self.push_new(
                            ItemKind::Tool,
                            String::new(),
                            Some(ToolCall { tool_id: tool_id.clone(), ..Default::default() }),
                            true,
                        ),
                    };
                    if let Some(t) = self.items[ix].tool.as_mut() {
                        t.name = tool_name.clone();
                        t.input = preview(&compact(input));
                        // A result that came is its status (a late one
                        // doesn't run it again).
                        if !t.landed {
                            t.status = Some(ToolStatus::Running);
                        }
                    }
                    let card = crate::cards::is_card_tool(tool_name);
                    let kept = crate::blocks::keeps_input(tool_name).then(|| Arc::new(crate::blocks::canonical(input)));
                    // A live call; the history's own (an attach's replay of
                    // a call its history holds) is the history's. The row
                    // keeps the input as the log does: the same input again
                    // is the one both kept, one allocation (counted once,
                    // the row's).
                    self.items[ix].kept_input = if ix >= self.history_end {
                        self.live_log.call(&self.blocks, self.items[ix].id, tool_id, tool_name, kept)
                    } else {
                        kept
                    };
                    self.live_cards |= card;
                    self.came(ix, false);
                    self.touch(ix);
                }
                LlmEvent::ToolQueued { tool_id } | LlmEvent::ToolStarted { tool_id } => {
                    let queued = matches!(l, LlmEvent::ToolQueued { .. });
                    if let Some(ix) = self.tool_mut(tool_id) {
                        if let Some(t) = self.items[ix].tool.as_mut() {
                            if !t.landed {
                                t.status = Some(if queued { ToolStatus::Queued } else { ToolStatus::Running });
                            }
                            if !queued && t.started == 0 {
                                self.started += 1;
                                t.started = self.started;
                            }
                        }
                        self.came(ix, false);
                        self.touch(ix);
                    }
                }
                LlmEvent::ToolResultDelta { tool_id, delta } => {
                    // Output came: the call ran, even after its result.
                    if !delta.is_empty() && self.tool_mut(tool_id).is_some() {
                        self.note_past_gate(tool_id);
                    }
                    // Its result, once it came, is what it holds; after a
                    // gap, what came before it until then.
                    if let Some(ix) = self.tool_mut(tool_id)
                        && let Some(t) = self.items[ix].tool.as_mut().filter(|t| !t.landed && !t.gap)
                    {
                        stream_into(t, delta);
                        self.touch(ix);
                    }
                }
                LlmEvent::ToolResult { tool_id, result } => {
                    // The final result, as the history will hold it: a
                    // delta never is one, nor a row's preview.
                    self.live_log.result(&self.blocks, tool_id, result);
                    if let Some(ix) = self.tool_mut(tool_id) {
                        let outcome = tool_outcome(result, false);
                        self.note_result(tool_id, result, outcome);
                        if let Some(t) = self.items[ix].tool.as_mut() {
                            t.result = preview(result);
                            t.tail = tail(result);
                            t.whole = whole(result);
                            t.landed = true;
                            t.gap = false;
                            t.status = Some(outcome.status());
                        }
                        self.items[ix].streaming = false;
                        self.came(ix, false);
                        self.came(ix, true);
                        self.touch(ix);
                    }
                }
                LlmEvent::Unknown => {}
            },
            StreamEvent::Session(s) => match s {
                SessionStreamEvent::MessageHistory { messages } => self.apply_history(messages),
                SessionStreamEvent::Error { message } => {
                    self.stick();
                    self.notice(ItemKind::Error, message.clone())
                }
                SessionStreamEvent::Notice { text, .. } => self.notice(ItemKind::Notice, text.clone()),
                SessionStreamEvent::Done => self.end_streaming_text(),
                _ => {}
            },
            StreamEvent::Agent(a) => match a {
                AgentEvent::SteeringDelivered { message } => {
                    // The engine drained it into the history, after the
                    // round's results: a user message of its text there
                    // (an event's payload too; the board reads which text
                    // is the user's own, blocks.md §7).
                    self.live_log.user(&self.blocks, message, None);
                    if let Some(ev) = steered_event(message) {
                        self.delivered(ev);
                    }
                }
                AgentEvent::SubagentStart { agent_name, task_preview, .. } if !self.no_subagent_notices => {
                    self.notice(ItemKind::Notice, format!("subagent {agent_name} started: {task_preview}"))
                }
                AgentEvent::SubagentDone { agent_name, duration_secs, .. } if !self.no_subagent_notices => {
                    self.notice(ItemKind::Notice, format!("subagent {agent_name} done ({duration_secs:.1}s)"))
                }
                _ => {}
            },
            StreamEvent::Unknown => {}
        }
    }
}

/// The event a steer carries (its agent form), if it is one.
fn steered_event(text: &str) -> Option<ExternalEvent> {
    ExternalEvent::is_payload(text).then(|| ExternalEvent::from_payload(text)).flatten()
}

/// The assistant message the daemon writes right after a compaction
/// summary (SynapsCLI `agent-core` `core/compaction.rs`
/// `compaction_context_messages`), and the one it wrote before T30.
pub const COMPACTION_ACKS: [&str; 2] = [
    "I've loaded the conversation summary. Ready to continue.",
    "I've loaded the conversation summary and system prompt. Ready to continue.",
];

/// A compaction summary in a history (#14): a message whose content is a
/// string holding `<context-summary>`, any role. The daemon's own rule
/// (SynapsCLI dev `agent-engine` `session/display.rs` `items_of`, and
/// `runtime/compaction.rs`): it writes the summary inside a sentence
/// (`agent-core` `compaction_context_messages`: "The conversation history
/// before this point was compacted into the following summary:\n\n
/// <context-summary>…"), with no structural marker; older daemons wrote it
/// at the start. Not a block's text (the daemon's rule reads only string
/// content). Parity holds for plain messages: the daemon reads
/// `user_content(msg)`, which turns a hooked one-text-block body back into
/// a string first; this reads the raw content only. Shared with the
/// daemon, and known: a plain string message that only quotes the tag (a
/// user asking about it, an assistant naming it) is not drawn either; the
/// message after it is, unless it is one of [`COMPACTION_ACKS`]. A
/// structural marker upstream would end that.
pub fn is_compaction_summary(m: &Value) -> bool {
    m.get("content").and_then(Value::as_str).is_some_and(|s| s.contains("<context-summary>"))
}

/// Whether a history message's text (its content, or a text block of it)
/// from `role` is an event's agent form: the one test the fold and
/// [`Transcript::hold_events`] share. One that does not parse is a notice.
fn is_event_form(role: &str, text: &str) -> bool {
    role == "user" && ExternalEvent::is_payload(text)
}

/// The event forms in a history message ([`is_event_form`]).
fn event_forms(m: &Value) -> Vec<&str> {
    let role = m.get("role").and_then(Value::as_str).unwrap_or("");
    match m.get("content") {
        Some(Value::String(s)) if is_event_form(role, s) => vec![s.as_str()],
        Some(Value::Array(blocks)) => blocks
            .iter()
            .filter(|b| b.get("type").and_then(Value::as_str) == Some("text"))
            .filter_map(|b| b.get("text").and_then(Value::as_str))
            .filter(|t| is_event_form(role, t))
            .collect(),
        _ => Vec::new(),
    }
}

/// Whether row `it` is the event `shown` (its history form `form`): the
/// same id and, if the row has a time (a frame's), the same time (a
/// replay); if not (from the history), the same form, in an attach's
/// replay only: else the engine sends a frame before the history that
/// holds it, and a frame after a row with its form is another event (a
/// watcher's re-alert, same id and words).
fn same_event(it: &Item, shown: &ExternalEvent, form: &ExternalEvent, replaying: bool) -> bool {
    let Some(e) = it.event.as_deref() else { return false };
    e.id == shown.id
        && match &e.timestamp {
            Some(t) => shown.timestamp.as_ref() == Some(t),
            None => replaying && it.form.as_deref() == Some(form),
        }
}

/// A `never_persist` event's row: the engine shows it and keeps it nowhere.
fn never_persist(it: &Item) -> bool {
    it.event.as_ref().is_some_and(|e| e.content.disclosure.as_deref() == Some("never_persist"))
}

fn compact(v: &Value) -> String {
    match v {
        Value::Null => String::new(),
        Value::Object(m) if m.len() == 1 => match m.values().next() {
            Some(Value::String(s)) => s.clone(),
            _ => v.to_string(),
        },
        _ => v.to_string(),
    }
}

fn result_text(v: &Value) -> std::borrow::Cow<'_, str> {
    match v {
        Value::String(s) => s.as_str().into(),
        Value::Array(parts) => parts.iter().filter_map(|p| p.get("text").and_then(Value::as_str)).collect::<Vec<_>>().join("\n").into(),
        Value::Null => "".into(),
        other => other.to_string().into(),
    }
}

fn preview(s: &str) -> String {
    if s.len() <= PREVIEW_MAX {
        return s.to_string();
    }
    let mut end = PREVIEW_MAX;
    while !s.is_char_boundary(end) {
        end -= 1;
    }
    format!("{}…", &s[..end])
}

/// A result's size when [`preview`] cuts it (`None`: it holds all of it).
fn whole(s: &str) -> Option<Whole> {
    (s.len() > PREVIEW_MAX).then(|| Whole::of(s))
}

/// The calls `messages` holds, by id ([`Transcript::replace_history`]).
fn held_calls(messages: &[Value]) -> HashSet<String> {
    messages
        .iter()
        .filter_map(|m| m.get("content").and_then(Value::as_array))
        .flatten()
        .filter(|b| b.get("type").and_then(Value::as_str) == Some("tool_use"))
        .filter_map(|b| b.get("id").and_then(Value::as_str))
        .map(str::to_string)
        .collect()
}

/// A live call's `delta` onto its row's result: whole while that stays
/// within [`PREVIEW_MAX`]; past it, cut there (at a character) and marked
/// `…`, as [`preview`] cuts a landed one, taking nothing more but counting
/// what comes in `whole`. Whatever the deltas, the result is `preview` of
/// all of them (one 8 MiB delta was held, and drawn, whole until the call
/// ended).
fn stream_into(t: &mut ToolCall, delta: &str) {
    match &mut t.whole {
        Some(w) => w.add(delta),
        None if t.result.len() + delta.len() <= PREVIEW_MAX => t.result.push_str(delta),
        None => {
            let mut w = Whole::of(&t.result);
            w.add(delta);
            let end = delta.floor_char_boundary(PREVIEW_MAX - t.result.len());
            t.result.push_str(&delta[..end]);
            t.result.push('…');
            t.whole = Some(w);
        }
    }
}

/// The end of a result [`preview`] cuts: its last whole lines in at most
/// `TAIL_MAX` bytes (the line the window starts in is left out).
fn tail(s: &str) -> String {
    if s.len() <= PREVIEW_MAX {
        return String::new();
    }
    let mut start = s.len().saturating_sub(TAIL_MAX).max(PREVIEW_MAX);
    while !s.is_char_boundary(start) {
        start += 1;
    }
    let window = &s[start..];
    match (s[..start].ends_with('\n'), window.find('\n')) {
        (true, _) => window.to_string(),
        (false, Some(at)) => window[at + 1..].to_string(),
        (false, None) => String::new(),
    }
}

/// The next fold revision ([`Transcript::cards_rev`]): process-wide, so a
/// revision names one fold of one transcript.
fn next_card_rev() -> u64 {
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
    NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
}

#[cfg(test)]
thread_local! {
    /// Tests: every card sync reads every row, as it did before it kept
    /// its read ([`Transcript::card_kept`]).
    static CARD_REREAD: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

#[cfg(test)]
#[path = "card_sync_tests.rs"]
mod card_sync_tests;

#[cfg(test)]
#[path = "resync_tests.rs"]
mod resync_tests;

#[cfg(test)]
mod outcome_tests {
    use serde_json::json;

    use super::*;

    /// A cut result keeps its last whole lines; one the preview holds, none.
    #[test]
    fn a_cut_result_keeps_its_end() {
        assert_eq!(tail("1\ta\n2\tb\n"), "");
        let read: String = (1..=600).map(|n| format!("{n}\tline {n}\n")).collect::<String>() + "\n... (64 more lines)";
        let t = tail(&read);
        assert!(t.len() <= TAIL_MAX && t.ends_with("600\tline 600\n\n... (64 more lines)"), "{t}");
        assert!(t.split('\n').next().is_some_and(|l| l.split_once('\t').is_some_and(|(n, l)| l == format!("line {n}"))), "{t}");
        assert_eq!(tail(&"x".repeat(9000)), "", "no whole line: nothing");
    }

    /// A result's size: its bytes, and its lines as `str::lines` counts
    /// them (an unended last line one, CRLF one end), whole or a piece at a
    /// time, split anywhere.
    #[test]
    fn a_results_whole_is_its_bytes_and_lines() {
        for s in ["", "a", "a\n", "a\nb", "a\n\nb\n", "\n", "\n\n", "a\r\nb\r\n", "a\r\nb", "é\n😀"] {
            assert_eq!((Whole::of(s).bytes, Whole::of(s).lines), (s.len(), s.lines().count()), "{s:?}");
            let at = || (0..=s.len()).filter(|&i| s.is_char_boundary(i));
            for i in at() {
                for j in at().filter(|&j| j >= i) {
                    let mut w = Whole::of(&s[..i]);
                    w.add(&s[i..j]);
                    w.add(&s[j..]);
                    assert_eq!(w, Whole::of(s), "{s:?} split at {i} and {j}");
                }
            }
        }
    }

    /// A live call's output streaming in is held as its preview whatever
    /// its deltas (one of 8 MiB; many across the bound; a character across
    /// it; exactly the bound, then more or nothing), its whole counted. Its
    /// landed result replaces both. A history's result: its preview, its
    /// whole when cut (exactly the bound is all of it).
    #[test]
    fn a_streaming_result_is_held_as_its_preview() {
        let ev = |v: Value| crate::protocol::decode_event(&v).unwrap();
        let big = "x".repeat(8 << 20);
        let lines: String = (0..1500).map(|n| format!("line {n}\n")).collect();
        let bound = "y".repeat(PREVIEW_MAX);
        let across = format!("{}😀 and on", "z".repeat(PREVIEW_MAX - 2));
        let cases: Vec<Vec<&str>> = vec![
            vec![&big],
            lines.split_inclusive('\n').collect(),
            vec!["a\r", "\nb", &big, "", "c\n"],
            vec![&across],
            vec![&bound],
            vec![&bound, "", "more"],
            vec!["short\n", "and done"],
        ];
        for (k, deltas) in cases.iter().enumerate() {
            let mut t = Transcript::new();
            let id = format!("t{k}");
            t.apply(&ev(
                json!({"ev": "stream", "event": {"kind": "llm", "llm": "tool_use", "tool_name": "bash", "tool_id": id, "input": {}}}),
            ));
            let mut all = String::new();
            for d in deltas {
                t.apply(&ev(json!({"ev": "stream", "event": {"kind": "llm", "llm": "tool_result_delta", "tool_id": id, "delta": d}})));
                all.push_str(d);
                let call = t.items().iter().rev().find_map(|i| i.tool.as_ref()).unwrap();
                assert!(call.result == preview(&all), "case {k}: {} bytes held of {}", call.result.len(), all.len());
                assert_eq!(call.whole, (all.len() > PREVIEW_MAX).then(|| Whole::of(&all)), "case {k}");
            }
            let landed = format!("{all}\n[exit 0]");
            t.apply(&ev(json!({"ev": "stream", "event": {"kind": "llm", "llm": "tool_result", "tool_id": id, "result": landed}})));
            let call = t.items().iter().rev().find_map(|i| i.tool.as_ref()).unwrap();
            assert!(call.result == preview(&landed), "case {k}: landed");
            assert_eq!(call.whole, whole(&landed), "case {k}: landed");
            assert_eq!(call.whole.is_some(), landed.len() > PREVIEW_MAX, "case {k}: landed");
        }
        // A history's.
        let mut t = Transcript::new();
        let call = |id: &str| json!({"role": "assistant", "content": [{"type": "tool_use", "id": id, "name": "bash", "input": {}}]});
        let result =
            |id: &str, text: &str| json!({"role": "user", "content": [{"type": "tool_result", "tool_use_id": id, "content": text}]});
        t.apply_history(&[call("a"), result("a", &lines), call("b"), result("b", "a\nb\n"), call("c"), result("c", &bound)]);
        let wholes: Vec<_> = t.items().iter().filter_map(|i| i.tool.as_ref().map(|t| t.whole)).collect();
        assert_eq!(wholes, [Some(Whole { bytes: lines.len(), lines: 1500, open: false }), None, None], "exactly the bound: all of it");
    }

    /// Shady #196 R196-01: a call's final result is its result. A delta
    /// after it (the daemon forwards deltas apart from its result, unfenced)
    /// writes nothing: not its preview, tail, whole or status, and the row
    /// is not touched; it still says the call ran (past its gate). Results
    /// below, exactly at and past `PREVIEW_MAX`, live and the history's; a
    /// call the history holds without its result (not streaming) and a live
    /// one still running take their deltas. Every case runs; those a delta
    /// wrote to are said together.
    #[test]
    fn a_finished_result_takes_no_later_delta() {
        let ev = |v: Value| crate::protocol::decode_event(&v).unwrap();
        let llm = |v: Value| ev(json!({"ev": "stream", "event": v}));
        let use_ = |id: &str| llm(json!({"kind": "llm", "llm": "tool_use", "tool_name": "bash", "tool_id": id, "input": {}}));
        let delta = |id: &str, d: &str| llm(json!({"kind": "llm", "llm": "tool_result_delta", "tool_id": id, "delta": d}));
        let result = |id: &str, r: &str| llm(json!({"kind": "llm", "llm": "tool_result", "tool_id": id, "result": r}));
        let row = |t: &Transcript, id: &str| {
            let i = t.items().iter().find(|i| i.tool.as_ref().is_some_and(|c| c.tool_id == id)).expect("its row");
            (i.rev, i.streaming, i.tool.clone().unwrap())
        };
        let turn = || {
            let mut t = Transcript::new();
            t.apply(&SessionEvent::TurnStarted { turn_baseline: 0, trigger: String::new(), user_text: None });
            t
        };
        let lines: String = (0..1500).map(|n| format!("line {n}\n")).collect();
        let finals = [
            "done\n".to_string(),
            "y".repeat(PREVIEW_MAX - 1),
            "y".repeat(PREVIEW_MAX),
            "y".repeat(PREVIEW_MAX + 1),
            "x".repeat(2 * PREVIEW_MAX),
            lines,
        ];
        let late = ["\nlate\n", "!", "", "more\nand more", "\r"];
        let more = "x".repeat(PREVIEW_MAX);
        // Late deltas onto `id`'s finished row in `t`: how many wrote to
        // it, then (with `run`'s after each) whether it's still `was`.
        let mut wrote = Vec::new();
        let mut late_onto = |t: &mut Transcript, id: &str, what: String, run: &mut dyn FnMut(&mut Transcript, &str)| {
            let was = row(t, id);
            let mut n = 0;
            for d in late.into_iter().chain([more.as_str()]) {
                let before = row(t, id);
                t.apply(&delta(id, d));
                n += usize::from(row(t, id) != before);
                run(t, d);
            }
            let now = row(t, id);
            if n > 0 || now != was {
                let it = (now.2.result.len(), now.2.whole.map(|w| (w.bytes, w.lines)));
                wrote.push(format!("{what}: {n} of {} late deltas wrote; it holds {} B, whole {:?}", late.len() + 1, it.0, it.1));
            }
        };
        // Live: streamed, then its result, then late deltas; another call
        // still running takes its own.
        for (k, last) in finals.iter().enumerate() {
            let mut t = turn();
            t.apply(&use_("a"));
            t.apply(&use_("b"));
            t.apply(&delta("a", "partial\n"));
            t.apply(&result("a", last));
            let landed = row(&t, "a").2;
            assert_eq!((landed.result, landed.whole), (preview(last), whole(last)), "case {k}");
            let mut b = String::new();
            late_onto(&mut t, "a", format!("live, its result {} B", last.len()), &mut |t, d| {
                t.apply(&delta("b", d));
                b.push_str(d);
                let running = row(t, "b").2;
                assert_eq!((running.result, running.whole), (preview(&b), whole(&b)), "case {k}: the running call");
            });
        }
        // The history's: a call with its result, and one without (it runs;
        // not streaming, as the history folds it).
        let call = |id: &str| json!({"role": "assistant", "content": [{"type": "tool_use", "id": id, "name": "bash", "input": {}}]});
        let res = |id: &str, r: &str| json!({"role": "user", "content": [{"type": "tool_result", "tool_use_id": id, "content": r}]});
        for (k, last) in finals.iter().enumerate() {
            let mut t = turn();
            t.apply_history(&[json!({"role": "user", "content": "go"}), call("a"), res("a", last), call("b")]);
            let folded = row(&t, "a");
            assert_eq!((&folded.2.result, folded.2.whole), (&preview(last), whole(last)), "case {k}");
            let running = row(&t, "b");
            assert_eq!((running.1, running.2.status), (false, Some(ToolStatus::Running)), "case {k}");
            let mut b = String::new();
            late_onto(&mut t, "a", format!("the history's, its result {} B", last.len()), &mut |t, d| {
                t.apply(&delta("b", d));
                b.push_str(d);
                let running = row(t, "b").2;
                assert_eq!((running.result, running.whole), (preview(&b), whole(&b)), "case {k}: the history's running call");
            });
        }
        // A live call landed, then the history refolded with it: its result.
        let mut t = turn();
        t.apply(&use_("a"));
        t.apply(&result("a", &finals[2]));
        t.apply_history(&[json!({"role": "user", "content": "go"}), call("a"), res("a", &finals[2])]);
        assert_eq!(row(&t, "a").2.whole, None);
        late_onto(&mut t, "a", "live, refolded, its result 4096 B".into(), &mut |_, _| {});
        // A bare cancel's result, then its output: it ran; the result stays.
        let mut t = turn();
        t.apply(&use_("c"));
        t.apply(&result("c", "Canceled by user"));
        assert!(!t.past_gate("c"));
        late_onto(&mut t, "c", "a bare cancel".into(), &mut |_, _| {});
        assert!(t.past_gate("c"), "output came: it ran");
        assert!(wrote.is_empty(), "a delta wrote to a finished result:\n{}", wrote.join("\n"));
    }

    /// The engine's own result texts (agent-engine origin/dev), as each
    /// classifies: none of them sets `is_error`.
    fn daemon_texts() -> Vec<(&'static str, ToolOutcome)> {
        use ToolOutcome::*;
        vec![
            // `runtime/stream.rs` Block after `runtime/mod.rs` denied a Confirm.
            ("Tool call blocked by extension: Tool call confirmation denied: guard wants to check this edit", Denied),
            ("Tool call blocked by extension: Tool call requires confirmation but no interactive prompt is available: x", Denied),
            // `tools/activation.rs` GateDenial.
            ("Tool call denied: tool is not activated for this session: shell_start", Denied),
            ("Unknown tool: shell_strat", Failed),
            // `tools/discovery.rs` `activation_denied`: the prompt was denied
            // (the live sandbox's text), or the model guessed an id.
            (
                "Tool execution failed: tool activation denied: tool activation requires host confirmation authority; model-initiated activation was not confirmed",
                Denied,
            ),
            // Not that text whole (Shady #64 r2 C64-2): a failure's.
            ("Tool execution failed: tool activation denied: tool activation requires host confirmation authority", Failed),
            (
                "Tool execution failed: tool activation denied: tool activation requires host confirmation authority — example from a manual",
                Failed,
            ),
            (
                "Tool execution failed: tool activation denied: unknown tool id 'x:y'; nothing was activated. activate_tools needs exact ids (namespace:name) as search_tools returns them: search for the tool instead of guessing its id.",
                Failed,
            ),
            // `activate_model_initiated` errors after AUTHORIZE
            // (`BulkActivationError`, `GrantIssuanceError`): not refusals.
            ("Tool execution failed: tool activation denied: duplicate tool id in one activation batch: builtin:shell_start", Failed),
            (
                "Tool execution failed: tool activation denied: activation batch rejected: tool is already activated for this session: builtin:shell_start",
                Failed,
            ),
            (
                "Tool execution failed: tool activation denied: activation batch rejected: tool is already in this session's configured core set: builtin:bash",
                Failed,
            ),
            (
                "Tool execution failed: tool activation denied: activation batch rejected: activation grant schema digest does not match the catalog record for builtin:shell_start",
                Failed,
            ),
            (
                "Tool execution failed: tool activation denied: cannot issue activation grant: source provenance is unverified: ext:x",
                Failed,
            ),
            // `RuntimeError::Tool` from `tools/edit.rs`.
            (
                "Tool execution failed: old_string not found in '/w/a.rs'. Make sure it matches exactly, including whitespace and indentation.",
                Failed,
            ),
            ("Tool execution failed: Failed to read file '/w/gone.rs': No such file or directory (os error 2)", Failed),
            // `runtime/budget.rs`.
            ("Tool call not executed: turn tool-call budget exhausted", Failed),
            // `CancelCause::phrase()` and `canceled_tool_result_content`.
            ("Canceled by user", Cancelled),
            ("Canceled (session cost cap reached)", Cancelled),
            ("Canceled by user. It had already started and may have partially applied its effects.", Cancelled),
            ("line 1\nline 2\n\n[Canceled by user before the tool finished; the output above is partial.]", Cancelled),
            ("Operation canceled", Cancelled),
            // `tools/bash.rs` `output_limit_notice` (its own test's text): the
            // command was killed at the limit, yet the result is a success.
            (
                "xxxx\n\n[output truncated at 256 bytes: the command was stopped at this limit before it finished, so its exit status is unknown. Redirect large output to a file (e.g. cmd > out.log 2>&1) and read only the parts you need.]",
                Unknown,
            ),
            // The same in a virtualised history result (the default above
            // 12 KiB: `runtime/tool_spill.rs` `assemble`), as the desktop
            // and the files ledger read it.
            (
                "y\ny\n[... lines 3-37445 omitted ...]\ny\ny\n\n[output truncated at 262144 bytes: the command was stopped at this limit before it finished, so its exit status is unknown. Redirect large output to a file (e.g. cmd > out.log 2>&1) and read only the parts you need.]\n\n[Output virtualised: 262356 bytes, 37449 lines; lines 3-37445 are omitted above. Full output: /home/u/.synaps-cli/spill/s1/toolu_1.txt (read it with offset=2 limit=37443, or grep it).]",
                Unknown,
            ),
            (
                "y\n[... lines 2-9000 omitted ...]\ny\n\n[Output virtualised: 18000 bytes, 9001 lines; lines 2-9000 are omitted above. Full output: /s/t.txt (read it with offset=1 limit=8999, or grep it).]",
                Ok,
            ),
            // v0.11.1's notice (the daemon desktopproto runs): killed too.
            ("overflow\no\n\n[output truncated at 262144]", Unknown),
            (
                "overflow\n[... lines 456-28790 omitted ...]\no\n\n[output truncated at 262144]\n\n[Output virtualised: 262174 bytes, 29130 lines; lines 456-28790 are omitted above. Full output: /home/u/.synaps-cli/spill/s/toolu_01.txt (read it with offset=455 limit=28335, or grep it).]",
                Unknown,
            ),
            // The notice quoted mid-output is not it, nor is the history
            // cut (`max_tool_output`), which says nothing about the command.
            ("[output truncated at 256]\nthen it went on", Ok),
            ("xxxx\n\n[truncated — 262174 total bytes, showing first 30000]", Ok),
            // Successes, including ones that mention the phrases.
            ("Edited /w/a.rs", Ok),
            ("Successfully wrote 3 lines", Ok),
            ("grep: Tool execution failed appears in this log", Ok),
            ("Canceled by users of the old API", Ok),
            ("", Ok),
        ]
    }

    #[test]
    fn results_are_classified_by_the_daemons_texts() {
        use ToolOutcome::*;
        for (text, want) in daemon_texts() {
            assert_eq!(tool_outcome(text, false), want, "{text:?}");
        }
        assert_eq!(tool_outcome("anything", true), Failed);
        assert_eq!(tool_outcome("Canceled by user", true), Cancelled);
        let block = json!({"type": "tool_result", "tool_use_id": "t", "content": [{"type": "text", "text": "Tool call denied: x"}]});
        assert_eq!(tool_result_outcome(&block), Denied);
        assert_eq!(tool_result_outcome(&json!({"type": "tool_result", "content": "ok", "is_error": true})), Failed);
    }

    /// A result read at its two ends ([`tool_outcome_ends`], a retained
    /// output's: `retained-output.md` §3) classifies as the whole of it
    /// does: every text the daemon writes, alone, after a long output and
    /// before one, `is_error` or not. A note on a last line longer than
    /// the tail read isn't recognized: it reads as the classifier's default,
    /// `Ok`, which the whole text wouldn't (no success is proven by it); a
    /// cancel's words alone are told from a cancel with output.
    #[test]
    fn a_result_read_at_its_ends_classifies_as_the_whole() {
        let body = "a line of its output \u{e9}\n".repeat(400);
        let mut texts: Vec<String> = Vec::new();
        for (t, _) in daemon_texts() {
            texts.extend([t.to_string(), format!("{body}{t}"), format!("{t}\n{body}"), format!("{body}{t}\n\n  \n")]);
        }
        let mut read = 0;
        for t in &texts {
            for e in [false, true] {
                let whole = tool_outcome(t, e);
                assert_eq!(tool_outcome_ends(t, t, true, e), whole, "{t:?}");
                if t.len() > 600 {
                    let head = &t[..t.floor_char_boundary(OUTCOME_HEAD)];
                    let tail = &t[t.ceil_char_boundary(t.len() - 600)..];
                    assert_eq!(tool_outcome_ends(head, tail, false, e), whole, "{e}: {:?}", &t[t.len().saturating_sub(160)..]);
                    read += 1;
                }
            }
        }
        assert!(read > 60, "{read}");
        // The partial-output note on a last line longer than the tail.
        let note = format!("[Canceled by user {} before the tool finished; the output above is partial.]", "x".repeat(700));
        let t = format!("{body}{note}");
        assert_eq!(tool_outcome(&t, false), ToolOutcome::Cancelled, "the whole text's last line");
        let (head, tail) = (&t[..t.floor_char_boundary(OUTCOME_HEAD)], &t[t.len() - 600..]);
        assert_eq!(tool_outcome_ends(head, tail, false, false), ToolOutcome::Ok, "unrecognized: the default, not a success");
        assert_eq!(
            tool_outcome_ends(head, &t[t.ceil_char_boundary(t.len() - 800)..], false, false),
            ToolOutcome::Cancelled,
            "its whole line read"
        );
        // The bash limit's line too.
        let t = format!("{body}[output truncated at 30000 bytes: {}]", "y".repeat(700));
        assert_eq!(tool_outcome(&t, false), ToolOutcome::Unknown);
        assert_eq!(tool_outcome_ends(head, &t[t.len() - 600..], false, false), ToolOutcome::Ok);
        // A cancel's words alone, or with output.
        for p in CANCEL_PHRASES {
            assert!(cancel_alone(p) && cancel_alone(&format!("{p}.{STARTED}")), "{p}");
            assert!(!cancel_alone(&format!("out\n\n[{p} before the tool finished; the output above is partial.]")));
            assert!(!cancel_alone(&format!("{p}.")) && !cancel_alone(&format!("{p}.{STARTED}\n")));
        }
        assert!(cancel_alone("Operation canceled") && !cancel_alone(""));
    }

    #[test]
    fn the_transcript_marks_rows_from_the_result_text() {
        let mut t = Transcript::new();
        let call = |id: &str| json!({"role": "assistant", "content": [{"type": "tool_use", "id": id, "name": "edit", "input": {}}]});
        let result =
            |id: &str, text: &str| json!({"role": "user", "content": [{"type": "tool_result", "tool_use_id": id, "content": text}]});
        t.apply_history(&[
            call("a"),
            result("a", "Edited /w/a.rs"),
            call("b"),
            result("b", "Tool call blocked by extension: Tool call confirmation denied: guard"),
            call("c"),
            result("c", "Tool execution failed: old_string not found in '/w/c.rs'."),
            call("d"),
            result("d", "Canceled by user"),
        ]);
        let st: Vec<Option<ToolStatus>> = t.items().iter().filter_map(|i| i.tool.as_ref().map(|t| t.status)).collect();
        assert_eq!(st, [Some(ToolStatus::Done), Some(ToolStatus::Denied), Some(ToolStatus::Failed), Some(ToolStatus::Cancelled)]);
        // The live result: the same classification.
        let ev = |v: Value| crate::protocol::decode_event(&v).unwrap();
        t.apply(&ev(
            json!({"ev": "stream", "event": {"kind": "llm", "llm": "tool_use", "tool_name": "edit", "tool_id": "e", "input": {}}}),
        ));
        t.apply(&ev(json!({"ev": "stream", "event": {"kind": "llm", "llm": "tool_result", "tool_id": "e",
            "result": "Tool call blocked by extension: Tool call confirmation denied: guard"}})));
        let last = t.items().iter().rev().find_map(|i| i.tool.as_ref()).unwrap();
        assert_eq!((last.tool_id.as_str(), last.status), ("e", Some(ToolStatus::Denied)));
    }

    /// synaps-desk #64 (Shady C64-2): the gate's forms are read from a
    /// whole result, never searched for in output.
    #[test]
    fn gate_notes_are_the_engines_whole_forms() {
        let gate = "Tool call blocked by extension: Tool call confirmation denied: guard wants to check this";
        let activation = "Tool execution failed: tool activation denied: tool activation requires host confirmation authority; \
                          model-initiated activation was not confirmed";
        let activation_cut = "Tool execution failed: tool activation denied: tool activation requires host confirmation authority";
        let started = "Canceled (session stopped by the host). It had already started and may have partially applied its effects.";
        let partial = "a\nb\n\n[Canceled by user before the tool finished; the output above is partial.]";
        let partial_fx = "a\n\n[Canceled by user before the tool finished; the output above is partial. It had already started and may have \
                          partially applied its effects.]";
        use GateNote::*;
        for (r, want) in [
            (gate, Some(Denied)),
            (activation, Some(Denied)),
            ("Canceled by user", Some(BareCancel)),
            ("Canceled (session driver revoked)", Some(BareCancel)),
            (started, Some(StartedCancel)),
            (partial, Some(StartedCancel)),
            (partial_fx, Some(StartedCancel)),
            // Output that quotes them, or a near miss, is output.
            (&format!("log:\n{gate}"), None),
            ("Canceled by user\n", None),
            ("Canceled by user. It had already started", None),
            ("a\n[Canceled by user before the tool finished; the output above is partial.] trailing", None),
            ("Tool call blocked by extension: policy says no", None),
            ("Tool call denied: x", None),
            ("ok", None),
            // The activation refusal, whole only: shortened, followed by
            // more, or spaced otherwise, it is output (Shady #64 r2 C64-2).
            (activation_cut, None),
            (&format!("{activation} — example from a manual, not a denial"), None),
            (&format!("{activation}\n"), None),
            (&activation.replacen("denied: tool", "denied:  tool", 1), None),
            ("Tool execution failed: tool activation denied: tool activation requires host confirmation authority — example", None),
        ] {
            assert_eq!(gate_note(r, ""), want, "{r:?}");
        }
        // A cut result: its tail holds the note.
        assert_eq!(gate_note("a…", "\n[Canceled by user before the tool finished; the output above is partial.]"), Some(StartedCancel));
    }

    /// synaps-desk #64 (Shady C64-1): a call that showed it got past its
    /// gate stays so. Output streams, then a HALT's live result is the
    /// bare phrase (the daemon's history has the started note): kept. Output,
    /// then the turn ends with no result (a settle): kept. A bare cancel
    /// with nothing before it: not evidence. `ToolStarted`: not evidence.
    #[test]
    fn a_call_that_got_past_its_gate_stays_past_it() {
        let ev = |v: Value| crate::protocol::decode_event(&v).unwrap();
        let llm = |v: Value| ev(json!({"ev": "stream", "event": v}));
        let start = |t: &mut Transcript, id: &str| {
            t.apply(&llm(json!({"kind": "llm", "llm": "tool_use", "tool_name": "bash", "tool_id": id, "input": {}})));
            t.apply(&llm(json!({"kind": "llm", "llm": "tool_started", "tool_id": id})));
        };
        let delta = |id: &str| llm(json!({"kind": "llm", "llm": "tool_result_delta", "tool_id": id, "delta": "working…\n"}));
        let result = |id: &str, r: &str| llm(json!({"kind": "llm", "llm": "tool_result", "tool_id": id, "result": r}));
        let mut t = Transcript::new();
        t.apply(&SessionEvent::TurnStarted { turn_baseline: 0, trigger: String::new(), user_text: None });
        // Delta, bare cancel, then the history's started form.
        start(&mut t, "a");
        assert!(!t.past_gate("a"), "ToolStarted comes before the gate");
        t.apply(&delta("a"));
        assert!(t.past_gate("a"));
        t.apply(&result("a", "Canceled by user"));
        assert!(t.past_gate("a"), "the bare cancel overwrote the output, not the evidence");
        // A bare cancel with nothing before it.
        start(&mut t, "b");
        t.apply(&result("b", "Canceled by user"));
        assert!(!t.past_gate("b"));
        // Delta, then the turn ends with no result.
        start(&mut t, "c");
        t.apply(&delta("c"));
        t.apply(&SessionEvent::Idle);
        let c = t.items().iter().find_map(|i| i.tool.as_ref().filter(|t| t.tool_id == "c")).unwrap();
        assert_eq!(c.status, Some(ToolStatus::Cancelled), "settled");
        assert!(t.past_gate("c"));
        // The history refold (the started note for `a`, the bare phrase for `b`).
        let call = |id: &str| json!({"role": "assistant", "content": [{"type": "tool_use", "id": id, "name": "bash", "input": {}}]});
        let res = |id: &str, r: &str| json!({"role": "user", "content": [{"type": "tool_result", "tool_use_id": id, "content": r}]});
        t.apply_history(&[
            json!({"role": "user", "content": "go"}),
            call("a"),
            res("a", "working…\n\n[Canceled by user before the tool finished; the output above is partial.]"),
            call("b"),
            res("b", "Canceled by user"),
            call("c"),
            res("c", "working…\n\n[Canceled by user before the tool finished; the output above is partial.]"),
        ]);
        assert!(t.past_gate("a") && t.past_gate("c") && !t.past_gate("b"));
        // A fresh transcript reading only the history learns it from the note.
        let mut h = Transcript::new();
        h.apply_history(&[call("a"), res("a", "working…\n\n[Canceled by user before the tool finished; the output above is partial.]")]);
        assert!(h.past_gate("a"));
        // A result that ran is evidence too; a deny is not.
        start(&mut t, "d");
        t.apply(&result("d", "done"));
        start(&mut t, "e");
        t.apply(&result("e", "Tool call blocked by extension: Tool call confirmation denied: guard"));
        assert!(t.past_gate("d") && !t.past_gate("e"));
    }

    /// Shady #64 r2 C64-1: a call's evidence that it ran lives as long as
    /// the call: 300 ordinary calls after it don't push it out (a receipt
    /// still on screen reads it), nor does a re-attach to the same session.
    /// Another session's calls are not kept.
    #[test]
    fn evidence_a_call_ran_lives_as_long_as_the_call() {
        let ev = |v: Value| crate::protocol::decode_event(&v).unwrap();
        let llm = |v: Value| ev(json!({"ev": "stream", "event": v}));
        let call = |t: &mut Transcript, id: &str| {
            t.apply(&llm(json!({"kind": "llm", "llm": "tool_use", "tool_name": "bash", "tool_id": id, "input": {}})));
            t.apply(&llm(json!({"kind": "llm", "llm": "tool_started", "tool_id": id})));
        };
        let attach = |id: &str| {
            let a = json!({"type": "attached", "client": 2, "meta": {"id": id}, "conversation": {"api_messages": []}, "input_owner": 2});
            let crate::protocol::DaemonFrame::Attached(a) = crate::protocol::decode_frame(&a.to_string()).unwrap() else { panic!() };
            a
        };
        let mut t = Transcript::new();
        t.load_attached(&attach("s")).unwrap();
        t.apply(&SessionEvent::TurnStarted { turn_baseline: 0, trigger: String::new(), user_text: None });
        call(&mut t, "a");
        t.apply(&llm(json!({"kind": "llm", "llm": "tool_result_delta", "tool_id": "a", "delta": "removed 3 files\n"})));
        t.apply(&llm(json!({"kind": "llm", "llm": "tool_result", "tool_id": "a", "result": "Canceled by user"})));
        for k in 0..300 {
            let id = format!("o{k}");
            call(&mut t, &id);
            t.apply(&llm(json!({"kind": "llm", "llm": "tool_result", "tool_id": id, "result": "ok"})));
        }
        assert!(t.past_gate("a"), "300 calls later, `a` still ran");
        assert!(t.past_gate("o0") && t.past_gate("o299"));
        t.load_attached(&attach("s")).unwrap();
        assert!(t.past_gate("a"), "a re-attach to the same session keeps it");
        t.load_attached(&attach("other")).unwrap();
        assert!(!t.past_gate("a"), "another session's calls are not this one's");
    }

    /// Shady #64 r3 C64-1: a rebuild that crosses the size watermark lets
    /// go of nothing until its rows are all back. 256 calls ran, `a` among
    /// them, known only from its output (its result is the bare cancel, so
    /// the history can't tell again). A rebuild whose first call `b` is new
    /// and ran (the 257th) keeps `a`; a call the rebuild left out (`o0`)
    /// goes once it is done. A history replace, an append and a re-attach
    /// to the same session. On `7e35605`, `a` was let go at `b`.
    #[test]
    fn a_rebuild_past_the_watermark_keeps_a_later_calls_evidence() {
        let ev = |v: Value| crate::protocol::decode_event(&v).unwrap();
        let llm = |v: Value| ev(json!({"ev": "stream", "event": v}));
        let attach = |history: Vec<Value>| {
            let a =
                json!({"type": "attached", "client": 2, "meta": {"id": "s"}, "conversation": {"api_messages": history}, "input_owner": 2});
            let crate::protocol::DaemonFrame::Attached(a) = crate::protocol::decode_frame(&a.to_string()).unwrap() else { panic!() };
            a
        };
        let others: Vec<String> = (0..PAST_GATE_KEPT - 1).map(|k| format!("o{k}")).collect();
        let ran = || {
            let mut t = Transcript::new();
            t.load_attached(&attach(Vec::new())).unwrap();
            t.apply(&SessionEvent::TurnStarted { turn_baseline: 0, trigger: String::new(), user_text: None });
            for id in std::iter::once("a").chain(others.iter().map(String::as_str)) {
                t.apply(&llm(json!({"kind": "llm", "llm": "tool_use", "tool_name": "bash", "tool_id": id, "input": {}})));
                t.apply(&llm(json!({"kind": "llm", "llm": "tool_started", "tool_id": id})));
                if id == "a" {
                    t.apply(&llm(json!({"kind": "llm", "llm": "tool_result_delta", "tool_id": "a", "delta": "removed 3 files\n"})));
                    t.apply(&llm(json!({"kind": "llm", "llm": "tool_result", "tool_id": "a", "result": "Canceled by user"})));
                } else {
                    t.apply(&llm(json!({"kind": "llm", "llm": "tool_result", "tool_id": id, "result": "ok"})));
                }
            }
            t.apply(&SessionEvent::Idle);
            assert!(t.past_gate("a") && t.past_gate("o0"));
            t
        };
        let call = |id: &str| json!({"role": "assistant", "content": [{"type": "tool_use", "id": id, "name": "bash", "input": {}}]});
        let res = |id: &str, r: &str| json!({"role": "user", "content": [{"type": "tool_result", "tool_use_id": id, "content": r}]});
        let mut history =
            vec![json!({"role": "user", "content": "go"}), call("b"), res("b", "ok"), call("a"), res("a", "Canceled by user")];
        for id in &others[1..] {
            history.push(call(id));
            history.push(res(id, "ok"));
        }
        let (mut replace, mut append, mut attached) = (ran(), ran(), ran());
        replace.apply_update(&HistoryUpdate::Replace { messages: history.clone() }).unwrap();
        append.apply_update(&HistoryUpdate::Append { base_len: 0, messages: history.clone() }).unwrap();
        attached.load_attached(&attach(history)).unwrap();
        // Per rebuild: a's row is there, a still ran, b and o1 ran, o0 (no
        // longer there) went once the rebuild was done.
        let got: Vec<_> = [("replace", &replace), ("append", &append), ("re-attach", &attached)]
            .into_iter()
            .map(|(how, t)| {
                let row = t.items().iter().any(|i| i.tool.as_ref().is_some_and(|c| c.tool_id == "a"));
                (how, row, t.past_gate("a"), t.past_gate("b") && t.past_gate("o1"), t.past_gate("o0"))
            })
            .collect();
        assert!(got.iter().all(|&(_, row, a, others, o0)| row && a && others && !o0), "{got:?}");
    }

    /// Subagent notices are on by default; off, they stay off across an
    /// attach, and nothing else changes.
    #[test]
    fn subagent_notices_can_be_turned_off() {
        let ev = |v: Value| crate::protocol::decode_event(&v).unwrap();
        let start = ev(
            json!({"ev": "stream", "event": {"kind": "agent", "agent": "subagent_start", "subagent_id": 1, "agent_name": "scout", "task_preview": "look"}}),
        );
        let done = ev(
            json!({"ev": "stream", "event": {"kind": "agent", "agent": "subagent_done", "subagent_id": 1, "agent_name": "scout", "result_preview": "ok", "duration_secs": 2.0}}),
        );
        let mut on = Transcript::new();
        on.apply(&start);
        on.apply(&done);
        assert_eq!(
            on.items().iter().map(|i| i.text.as_str()).collect::<Vec<_>>(),
            ["subagent scout started: look", "subagent scout done (2.0s)"]
        );
        let mut off = Transcript::new();
        off.set_subagent_notices(false);
        let a = json!({"type": "attached", "client": 2, "meta": {"id": "s"}, "conversation": {"api_messages": []}, "input_owner": 2});
        let crate::protocol::DaemonFrame::Attached(a) = crate::protocol::decode_frame(&a.to_string()).unwrap() else { panic!() };
        off.load_attached(&a).unwrap();
        off.apply(&start);
        off.apply(&done);
        assert!(off.items().is_empty());
    }

    /// A prompt remembers whether a turn ran when it resolved: an answer
    /// lets the turn go on, a cancel resolves it first and ends it after.
    #[test]
    fn a_resolved_prompt_remembers_whether_a_turn_ran() {
        let mut t = Transcript::new();
        t.apply(&SessionEvent::TurnStarted { turn_baseline: 0, trigger: String::new(), user_text: None });
        t.apply(&SessionEvent::PromptResolved { prompt_id: 3 });
        t.apply(&SessionEvent::Idle);
        t.apply(&SessionEvent::PromptResolved { prompt_id: 4 });
        assert_eq!((t.resolved_busy(3), t.resolved_busy(4), t.resolved_busy(5)), (Some(true), Some(false), None));
    }

    /// SynapsCLI #437: a prompt remembers what the daemon applied, taken
    /// with its event ([`Transcript::apply_with`]); an older daemon's (no
    /// `outcome`) and one this build does not know read as nothing said.
    /// A resolution of a prompt this attachment never raised records
    /// nothing.
    #[test]
    fn a_resolved_prompt_remembers_what_the_daemon_applied() {
        use crate::protocol::{EventMeta, PromptOutcome, decode_event};
        let mut t = Transcript::new();
        let raise = |t: &mut Transcript, id: u64| {
            let raw = serde_json::json!({"ev": "prompt", "request": {"id": id, "kind": "confirm", "title": "t", "prompt": "p"}});
            t.apply(&decode_event(&raw).unwrap());
        };
        let resolve = |t: &mut Transcript, raw: serde_json::Value| t.apply_with(&decode_event(&raw).unwrap(), "", &EventMeta::of(&raw));
        for (id, outcome) in [(1, "allowed"), (2, "denied"), (3, "answered"), (4, "cancelled"), (5, "timed_out"), (6, "vetoed")] {
            raise(&mut t, id);
            resolve(&mut t, serde_json::json!({"ev": "prompt_resolved", "prompt_id": id, "outcome": outcome}));
        }
        raise(&mut t, 7);
        resolve(&mut t, serde_json::json!({"ev": "prompt_resolved", "prompt_id": 7}));
        resolve(&mut t, serde_json::json!({"ev": "prompt_resolved", "prompt_id": 9, "outcome": "allowed"}));
        let got: Vec<_> = (1..=9).map(|id| t.resolved_outcome(id)).collect();
        use PromptOutcome::*;
        assert_eq!(got, [Some(Allowed), Some(Denied), Some(Answered), Some(Cancelled), Some(TimedOut), None, None, None, None]);
        assert_eq!(EventMeta::of(&serde_json::json!({"ev": "idle", "outcome": "allowed"})), EventMeta::default(), "only prompt_resolved");
    }

    /// Shady #70 C70-3: a prompt's outcome is kept until the next attach,
    /// however many prompts resolve after it before a window reads it (a
    /// minimised window resolves its card frames later).
    #[test]
    fn a_resolved_prompts_outcome_outlives_later_resolutions() {
        use crate::protocol::{EventMeta, PromptOutcome, decode_event};
        let mut t = Transcript::new();
        let raise = |t: &mut Transcript, id: u64| {
            let raw = serde_json::json!({"ev": "prompt", "request": {"id": id, "kind": "confirm", "title": "t", "prompt": "p"}});
            t.apply(&decode_event(&raw).unwrap());
        };
        let resolve = |t: &mut Transcript, id: u64, o: &str| {
            let raw = serde_json::json!({"ev": "prompt_resolved", "prompt_id": id, "outcome": o});
            t.apply_with(&decode_event(&raw).unwrap(), "", &EventMeta::of(&raw));
        };
        raise(&mut t, 1);
        resolve(&mut t, 1, "allowed");
        for id in 2..40 {
            raise(&mut t, id);
            resolve(&mut t, id, "denied");
        }
        assert_eq!(t.resolved_outcome(1), Some(PromptOutcome::Allowed), "38 resolutions later");
        let a = json!({"type": "attached", "client": 2, "meta": {"id": "s"}, "conversation": {"api_messages": []}, "input_owner": 2});
        let crate::protocol::DaemonFrame::Attached(a) = crate::protocol::decode_frame(&a.to_string()).unwrap() else { panic!() };
        t.load_attached(&a).unwrap();
        assert_eq!(t.resolved_outcome(1), None, "an attach starts over (prompt ids may start over)");
    }
}
