//! File tools' payloads as the wire carries them, captured before any
//! preview cuts them (synaps-desk open files, DESIGN §3.2). A
//! [`FileFold`] is fed what [`super::Transcript`] is fed, the history's
//! messages and the live stream's events, and yields [`FileEvent`]s. It
//! keeps no previews and changes none of the transcript's. No GUI.
//!
//! - **Admitted before copied.** Every payload is offered to an [`Admit`]
//!   (a plain trait object: the desk's ledger) by its length and
//!   provenance before a byte of it is copied. It is kept, kept in part
//!   (an excerpt, cut at a line boundary) or refused; a refusal copies
//!   nothing and the call keeps its metadata (path, op, outcome, time,
//!   sizes).
//! - **A read's content is the history's.** A live `ToolResult` is the UI
//!   lane's preview ([`super::reads::PREVIEW_TRUNCATED`]): it decides the call's
//!   outcome, never its content. The history's copy is parsed strictly
//!   ([`super::reads`]) on the borrowed text, then admitted.
//! - **Each call is consumed once.** The history's copy of a call heard
//!   live is matched by its id: the same input is the same call
//!   ([`FileEvent::Again`]: nothing copied twice); another input is the
//!   history's, which replaces it ([`FileCall::replaces`]). A provider that
//!   reuses ids (`call_0`) gets one key per call (`call_0#2`, …).
//! - **Order is what was heard.** `ToolQueued`, `ToolStarted` and
//!   `ToolResult` are numbered as they arrive ([`FileEvent::Heard`]): the
//!   only evidence of the order a step's calls ran in (§3.5). History
//!   order is model order, not run order.
//! - **Steps.** One assistant message's calls are a step: a history call's
//!   step is its message's place in the history; a live call's is its
//!   response's ([`LIVE_STEP`] on), until its history copy lands.
//!
//! What the CLI wrote is not proof of what ran: a hook can change a call's
//! input or its result. Nothing here says what is on disk.
#![allow(unused_variables, unused_imports, unused_mut, dead_code, reason = "red: P1a's stubs")]

use std::collections::HashMap;
use std::hash::{Hash, Hasher};
use std::sync::Arc;

use serde_json::Value;

use super::reads::{ReadRequest, ReadView, read_view};
use super::{ToolOutcome, message_at, tool_outcome};
use crate::protocol::LlmEvent;

/// A live call's step: live responses count from here, after every
/// history step (a history message's place).
pub const LIVE_STEP: u64 = 1 << 62;
/// The most of a failed call's first line kept ([`FileResult::said`]).
pub const SAID_MAX: usize = 240;
/// A failed call's result starts so (`RuntimeError::Tool`'s display).
pub const TOOL_FAILED: &str = "Tool execution failed: ";
/// A `read` of a file that isn't UTF-8 (`tools/read.rs`), around its path,
/// after [`TOOL_FAILED`]: its whole result.
pub const READ_BINARY: (&str, &str) = (
    "File '",
    "' appears to be binary (not valid UTF-8). Use `bash` with `xxd` or `file` to inspect binary files. Image files (png/jpg/gif/webp) are returned as images automatically.",
);
/// Results that say the call never ran, by how they start: an unknown or
/// unactivated tool, the budget's refusal, a checkpoint's.
const NOT_RUN: [&str; 4] =
    ["Unknown tool: ", "Tool call not executed", "No tools executed:", "Tool execution failed: tool activation denied:"];

/// What a file tool does.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum FileOp {
    /// `read`, as its input asks.
    Read(ReadRequest),
    Write,
    Edit,
    MultiEdit,
}

impl FileOp {
    /// The file tool `name` is, with its input.
    pub fn of(name: &str, input: &Value) -> Option<Self> {
        todo!("red: P1a")
    }
}

/// What a payload is, as admission weighs it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Provenance {
    /// A read's result, as the history holds it.
    ReadResult,
    /// A write's `content`.
    WriteContent,
    /// An edit's `old_string` and `new_string`, together.
    EditStrings,
    /// A multi_edit's ops (its `edits`, as JSON).
    MultiEditOps,
    /// A projection the desk derives (a write and edits on it).
    Projection,
}

impl Provenance {
    /// Text whose first part means something alone: an excerpt of it is
    /// kept rather than nothing. Edits and ops are all or nothing.
    pub fn excerpts(self) -> bool {
        todo!("red: P1a")
    }
}

/// Why a payload isn't kept.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Refused {
    /// Over the most one payload may be (`not kept: over 8 MiB`).
    OverMax,
    /// No room beside what is kept (`not kept: too large with the other
    /// open files`).
    NoRoom,
}

/// An admission's answer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Admission {
    Keep,
    /// Keep its first bytes, at most this many, cut at a line boundary.
    Excerpt(usize),
    Refuse(Refused),
}

/// Asked before any payload is copied: what may be kept of `len` bytes of
/// `what`. What it allows is the asker's to copy, and then the
/// admitter's to hold (the desk's ledger charges it at once).
pub trait Admit {
    fn admit(&mut self, len: usize, what: Provenance) -> Admission;
}

/// What was kept of a payload.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Payload {
    /// Nothing to keep (a stub, an empty result, a read's input).
    None,
    Kept(Arc<str>),
    /// Its first bytes (`text`), of `len`.
    Excerpt {
        text: Arc<str>,
        len: usize,
    },
    /// Not kept: `len` bytes, and why.
    Refused {
        len: usize,
        why: Refused,
    },
}

impl Payload {
    /// What is kept of it.
    pub fn text(&self) -> Option<&Arc<str>> {
        todo!("red: P1a")
    }

    /// Its whole length, kept or not (bytes).
    pub fn len(&self) -> usize {
        todo!("red: P1a")
    }

    /// Whether it has no bytes at all.
    pub fn is_empty(&self) -> bool {
        todo!("red: P1a")
    }

    /// What it holds (bytes).
    pub fn held(&self) -> usize {
        todo!("red: P1a")
    }
}

/// Where an excerpt of `s` at most `max` bytes long ends: after its last
/// whole line, else (one line longer than `max`) at a character boundary.
pub fn excerpt_end(s: &str, max: usize) -> usize {
    todo!("red: P1a")
}

/// `text`, admitted as `what` before anything is copied.
pub fn admitted(text: &str, what: Provenance, admit: &mut dyn Admit) -> Payload {
    todo!("red: P1a")
}

/// What a file call's input keeps.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Input {
    /// Nothing (a read).
    None,
    /// A write's content; a multi_edit's ops (JSON).
    Text(Payload),
    /// An edit's strings: admitted together, kept both or neither.
    Edit { old: Payload, new: Payload },
}

impl Input {
    /// What it holds (bytes).
    pub fn held(&self) -> usize {
        todo!("red: P1a")
    }
}

/// A file tool's call: its op, the paths its input names (raw, as spelled;
/// a multi_edit's each once, in the order first named) and its input.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FileCall {
    /// Its key: the tool_use id (a reused id's later calls: `id#2`, …).
    pub call: Arc<str>,
    pub op: FileOp,
    pub paths: Vec<Arc<str>>,
    pub input: Input,
    /// Its step, and its place in it (model order).
    pub step: u64,
    pub place: u32,
    /// Its message's time, or the live event's (RFC 3339).
    pub at: Option<Arc<str>>,
    /// The history's copy of a call heard live, with another input: it
    /// replaces that call's.
    pub replaces: bool,
}

/// A `bash` or `powershell` call: its command (the desk reads what it
/// writes from it, approximately).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ShellCall<'a> {
    pub call: Arc<str>,
    /// `bash` or `powershell`.
    pub tool: &'static str,
    pub command: &'a str,
    pub step: u64,
    pub place: u32,
    pub at: Option<Arc<str>>,
    pub replaces: bool,
}

/// What was heard live of a call, in order.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Heard {
    Queued,
    Started,
    Result,
}

/// A call's result.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FileResult {
    pub call: Arc<str>,
    pub outcome: ToolOutcome,
    /// False: it never ran (denied or blocked at its gate, refused before
    /// it started: a budget, a parse or a checkpoint refusal, the only
    /// results marked `is_error`; an unknown tool). True: it ran, or may
    /// have.
    pub ran: bool,
    /// The live preview's: an outcome, no content.
    pub live: bool,
    /// A read's, from the history: what it shows, and its text.
    pub read: Option<ReadResult>,
    /// A failure's first line, after [`TOOL_FAILED`] (at most
    /// [`SAID_MAX`] characters, controls dropped).
    pub said: Option<Arc<str>>,
    /// A `read` of a file that isn't text ([`READ_BINARY`]).
    pub binary: bool,
    pub at: Option<Arc<str>>,
}

/// A read's result: what it shows ([`super::reads`]) and its text (the
/// raw result: what its spans index; an unrecognized one's Raw view).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReadResult {
    pub view: ReadView,
    pub text: Payload,
}

/// What the fold says.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FileEvent<'a> {
    /// A file tool's call, first seen (or the history's other copy of one).
    Call(FileCall),
    /// A shell call, first seen.
    Shell(ShellCall<'a>),
    /// The history's copy of a call heard live, the same: its step and time.
    Again {
        call: Arc<str>,
        step: u64,
        place: u32,
        at: Option<Arc<str>>,
    },
    /// Heard live: `what` of `call`, the `n`th thing heard.
    Heard {
        call: Arc<str>,
        what: Heard,
        n: u64,
    },
    Result(FileResult),
    /// A live call of a response the stream reset: it never ran.
    Dropped {
        call: Arc<str>,
    },
}

/// What kind of call a key is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    File(FileOp),
    /// `bash` or `powershell`.
    Shell(&'static str),
}

/// A call seen.
#[derive(Clone, Copy, Debug)]
struct Seen {
    kind: Kind,
    /// Its input's digest ([`digest`]): another input is another copy.
    digest: u64,
    /// Seen in the history (not only live).
    history: bool,
}

/// One history's file calls, folded (one generation: a replaced history is
/// another fold).
#[derive(Clone, Debug, Default)]
pub struct FileFold {
    calls: HashMap<Arc<str>, Seen>,
    /// Each tool_use id's newest call's key.
    keys: HashMap<Arc<str>, Arc<str>>,
    /// History messages folded: the next one's step.
    folded: u64,
    /// Live responses heard: the live step.
    live_step: u64,
    /// The live calls of the response under way, in order.
    response: Vec<Arc<str>>,
    /// Things heard live (the arrival counter).
    heard: u64,
    /// An attach's replay is applied: a call heard again is the same call
    /// ([`FileFold::set_replaying`]).
    replaying: bool,
}

/// A file or shell tool's call in a `tool_use` (`name`, `input`).
fn kind(name: &str, input: &Value) -> Option<Kind> {
    todo!("red: P1a")
}

/// A hash of `v` that doesn't depend on its keys' order.
fn digest(v: &Value) -> u64 {
    todo!("red: P1a")
}

fn str_of<'a>(v: &'a Value, k: &str) -> &'a str {
    todo!("red: P1a")
}

/// The paths a file call's input names, each once, in order.
fn paths(op: FileOp, input: &Value) -> Vec<Arc<str>> {
    todo!("red: P1a")
}

/// Bytes `v` takes as compact JSON (counted, nothing kept).
fn json_len(v: &Value) -> usize {
    todo!("red: P1a")
}

/// A file call's input, admitted.
fn input(op: FileOp, input: &Value, admit: &mut dyn Admit) -> Input {
    todo!("red: P1a")
}

/// Whether `result` (with its block's `is_error`) says the call never ran.
pub fn nothing_ran(result: &str, is_error: bool) -> bool {
    todo!("red: P1a")
}

/// A failed result's first line, after [`TOOL_FAILED`]: at most
/// [`SAID_MAX`] characters, controls dropped.
fn said(result: &str) -> Arc<str> {
    todo!("red: P1a")
}

/// Whether `result` is a read's refusal of a file that isn't text.
pub fn is_binary_read(result: &str) -> bool {
    todo!("red: P1a")
}

impl FileFold {
    pub fn new() -> Self {
        todo!("red: P1a")
    }

    /// History messages folded.
    pub fn folded(&self) -> u64 {
        todo!("red: P1a")
    }

    /// An attach's replay starts (`true`) or ends: the in-flight turn's
    /// events again, calls the history already holds among them. Outside
    /// one, a live call with a history call's id is another call (a
    /// provider that reuses ids).
    pub fn set_replaying(&mut self, on: bool) {
        todo!("red: P1a")
    }

    /// The history's `messages`, after those folded so far (an append; a
    /// whole history on a new fold).
    pub fn history<'a>(&mut self, messages: &'a [Value], admit: &mut dyn Admit) -> Vec<FileEvent<'a>> {
        todo!("red: P1a")
    }

    /// A live event (`ts`: its envelope's time, empty if unknown).
    pub fn live<'a>(&mut self, ev: &'a LlmEvent, ts: &str, admit: &mut dyn Admit) -> Vec<FileEvent<'a>> {
        todo!("red: P1a")
    }

    /// `what` of call `id`, heard: numbered.
    fn heard(&mut self, id: &str, what: Heard) -> Option<FileEvent<'static>> {
        todo!("red: P1a")
    }

    /// A `tool_use` (`history`: the history's, else a live `ToolUse`).
    #[allow(clippy::too_many_arguments)]
    fn call<'a>(
        &mut self,
        id: &str,
        name: &str,
        input: &'a Value,
        step: u64,
        place: u32,
        at: Option<Arc<str>>,
        history: bool,
        admit: &mut dyn Admit,
    ) -> Option<FileEvent<'a>> {
        todo!("red: P1a")
    }

    /// A history `tool_result` block of a call this fold knows.
    fn history_result(&mut self, b: &Value, at: Option<Arc<str>>, admit: &mut dyn Admit) -> Option<FileResult> {
        todo!("red: P1a")
    }
}

/// A read's history text, parsed on the borrowed text, then admitted: an
/// excerpt shows only the lines it kept.
pub fn read_result(text: &str, req: &ReadRequest, admit: &mut dyn Admit) -> ReadResult {
    todo!("red: P1a")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_digest_ignores_key_order() {
        let a: Value = serde_json::from_str(r#"{"path":"a","content":"x","n":[1,{"b":1,"a":2}]}"#).unwrap();
        let b: Value = serde_json::from_str(r#"{"n":[1,{"a":2,"b":1}],"content":"x","path":"a"}"#).unwrap();
        assert_eq!(digest(&a), digest(&b));
        let c: Value = serde_json::from_str(r#"{"path":"a","content":"y","n":[1,{"b":1,"a":2}]}"#).unwrap();
        assert_ne!(digest(&a), digest(&c));
        assert_ne!(digest(&Value::Null), digest(&Value::Bool(false)));
        assert_ne!(digest(&serde_json::json!([1, 2])), digest(&serde_json::json!([[1], 2])));
    }

    #[test]
    fn json_len_is_what_to_string_writes() {
        let v = serde_json::json!({"edits": [{"path": "a/é", "op": "replace", "anchor": "x\"y", "text": "z\n"}]});
        assert_eq!(json_len(&v), v.to_string().len());
    }
}
