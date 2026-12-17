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

use std::collections::HashMap;
use std::hash::{Hash, Hasher};
use std::sync::Arc;

use serde_json::Value;

use super::docs::{self, DocChip};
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
        Some(match name {
            "read" => FileOp::Read(ReadRequest::of(input)),
            "write" => FileOp::Write,
            "edit" => FileOp::Edit,
            "multi_edit" => FileOp::MultiEdit,
            _ => return None,
        })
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
    /// A `bash` or `powershell` command that touched a file (what Changes
    /// shows of it: its effect isn't on the wire).
    ShellCommand,
    /// A text document's text: an attachment's, a tool result's
    /// ([`super::docs`]).
    Document,
}

impl Provenance {
    /// Text whose first part means something alone: an excerpt of it is
    /// kept rather than nothing. Edits and ops are all or nothing.
    pub fn excerpts(self) -> bool {
        matches!(self, Provenance::ReadResult | Provenance::WriteContent | Provenance::ShellCommand | Provenance::Document)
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
        match self {
            Payload::Kept(t) | Payload::Excerpt { text: t, .. } => Some(t),
            Payload::None | Payload::Refused { .. } => None,
        }
    }

    /// Its whole length, kept or not (bytes).
    pub fn len(&self) -> usize {
        match self {
            Payload::None => 0,
            Payload::Kept(t) => t.len(),
            Payload::Excerpt { len, .. } | Payload::Refused { len, .. } => *len,
        }
    }

    /// Whether it has no bytes at all.
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// What it holds (bytes).
    pub fn held(&self) -> usize {
        self.text().map_or(0, |t| t.len())
    }
}

/// Where an excerpt of `s` at most `max` bytes long ends: after its last
/// whole line, else (one line longer than `max`) at a character boundary.
pub fn excerpt_end(s: &str, max: usize) -> usize {
    let max = max.min(s.len());
    match s.as_bytes()[..max].iter().rposition(|&b| b == b'\n') {
        Some(i) => i + 1,
        None => (0..=max).rev().find(|&i| s.is_char_boundary(i)).unwrap_or(0),
    }
}

/// `text`, admitted as `what` before anything is copied.
pub fn admitted(text: &str, what: Provenance, admit: &mut dyn Admit) -> Payload {
    let len = text.len();
    match admit.admit(len, what) {
        Admission::Keep => Payload::Kept(Arc::from(text)),
        Admission::Excerpt(max) if max >= len => Payload::Kept(Arc::from(text)),
        Admission::Excerpt(max) if what.excerpts() => Payload::Excerpt { text: Arc::from(&text[..excerpt_end(text, max)]), len },
        Admission::Excerpt(_) => Payload::Refused { len, why: Refused::OverMax },
        Admission::Refuse(why) => Payload::Refused { len, why },
    }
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
        match self {
            Input::None => 0,
            Input::Text(p) => p.held(),
            Input::Edit { old, new } => old.held() + new.held(),
        }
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
    /// It ran no earlier than this (RFC 3339): the last time the history
    /// stamped before its message. The CLI stamps a round's call and
    /// results together, after they ran, so `at` bounds it only from above.
    /// `None`: unknown, as for every live call (a live event's time is its
    /// forwarding's, which can follow the run).
    pub since: Option<Arc<str>>,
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
    /// As [`FileCall::since`].
    pub since: Option<Arc<str>>,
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
    /// The history's copy of a call heard live, the same: its step and
    /// times ([`FileCall::since`]).
    Again {
        call: Arc<str>,
        step: u64,
        place: u32,
        at: Option<Arc<str>>,
        since: Option<Arc<str>>,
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
    /// A document in a history message (an attachment, a tool result's):
    /// each once, as its message is folded.
    Doc(DocCapture),
}

/// A document the history carried ([`super::docs`]): what it is, and
/// what was kept of it (a text document's text, admitted; nothing of any
/// other).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DocCapture {
    pub chip: DocChip,
    pub payload: Payload,
    /// Its message's time (RFC 3339).
    pub at: Option<Arc<str>>,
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
    /// The last time the history stamped ([`FileCall::since`]).
    stamped: Option<Arc<str>>,
}

/// A file or shell tool's call in a `tool_use` (`name`, `input`).
fn kind(name: &str, input: &Value) -> Option<Kind> {
    match name {
        "bash" => Some(Kind::Shell("bash")),
        "powershell" => Some(Kind::Shell("powershell")),
        _ => FileOp::of(name, input).map(Kind::File),
    }
}

/// A hash of `v` that doesn't depend on its keys' order.
fn digest(v: &Value) -> u64 {
    fn feed(v: &Value, h: &mut std::collections::hash_map::DefaultHasher) {
        match v {
            Value::Null => 0u8.hash(h),
            Value::Bool(b) => (1u8, b).hash(h),
            Value::Number(n) => (2u8, n.to_string()).hash(h),
            Value::String(s) => (3u8, s).hash(h),
            Value::Array(a) => {
                (4u8, a.len()).hash(h);
                a.iter().for_each(|x| feed(x, h));
            }
            Value::Object(m) => {
                (5u8, m.len()).hash(h);
                let mut keys: Vec<&String> = m.keys().collect();
                keys.sort();
                for k in keys {
                    k.hash(h);
                    feed(&m[k], h);
                }
            }
        }
    }
    let mut h = std::collections::hash_map::DefaultHasher::new();
    feed(v, &mut h);
    h.finish()
}

fn str_of<'a>(v: &'a Value, k: &str) -> &'a str {
    v.get(k).and_then(Value::as_str).unwrap_or("")
}

/// The paths file tool `name`'s call names (raw, as spelled), each once,
/// in order: none if it isn't a file tool's (a tool row's link, the desk).
pub fn file_paths(name: &str, input: &Value) -> Vec<Arc<str>> {
    FileOp::of(name, input).map_or_else(Vec::new, |op| paths(op, input))
}

/// The paths a file call's input names, each once, in order.
fn paths(op: FileOp, input: &Value) -> Vec<Arc<str>> {
    let mut out: Vec<Arc<str>> = Vec::new();
    let mut add = |p: &str| {
        if !p.is_empty() && !out.iter().any(|q| &**q == p) {
            out.push(Arc::from(p));
        }
    };
    match op {
        FileOp::MultiEdit => input.get("edits").and_then(Value::as_array).into_iter().flatten().for_each(|e| add(str_of(e, "path"))),
        _ => add(str_of(input, "path")),
    }
    out
}

/// Bytes `v` takes as compact JSON (counted, nothing kept).
fn json_len(v: &Value) -> usize {
    struct Count(usize);
    impl std::io::Write for Count {
        fn write(&mut self, b: &[u8]) -> std::io::Result<usize> {
            self.0 += b.len();
            Ok(b.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }
    let mut c = Count(0);
    serde_json::to_writer(&mut c, v).map_or(usize::MAX, |()| c.0)
}

/// A file call's input, admitted.
fn input(op: FileOp, input: &Value, admit: &mut dyn Admit) -> Input {
    match op {
        FileOp::Read(_) => Input::None,
        FileOp::Write => Input::Text(admitted(str_of(input, "content"), Provenance::WriteContent, admit)),
        FileOp::Edit => {
            let (old, new) = (str_of(input, "old_string"), str_of(input, "new_string"));
            let len = old.len() + new.len();
            match admit.admit(len, Provenance::EditStrings) {
                Admission::Keep => Input::Edit { old: Payload::Kept(Arc::from(old)), new: Payload::Kept(Arc::from(new)) },
                Admission::Excerpt(max) if max >= len => {
                    Input::Edit { old: Payload::Kept(Arc::from(old)), new: Payload::Kept(Arc::from(new)) }
                }
                answer => {
                    let why = match answer {
                        Admission::Refuse(why) => why,
                        _ => Refused::OverMax,
                    };
                    let refused = |s: &str| Payload::Refused { len: s.len(), why };
                    Input::Edit { old: refused(old), new: refused(new) }
                }
            }
        }
        FileOp::MultiEdit => {
            let edits = input.get("edits").unwrap_or(&Value::Null);
            let len = json_len(edits);
            match admit.admit(len, Provenance::MultiEditOps) {
                Admission::Keep => Input::Text(Payload::Kept(Arc::from(edits.to_string()))),
                Admission::Excerpt(max) if max >= len => Input::Text(Payload::Kept(Arc::from(edits.to_string()))),
                Admission::Refuse(why) => Input::Text(Payload::Refused { len, why }),
                Admission::Excerpt(_) => Input::Text(Payload::Refused { len, why: Refused::OverMax }),
            }
        }
    }
}

/// Whether `result` (with its block's `is_error`) says the call never ran.
pub fn nothing_ran(result: &str, is_error: bool) -> bool {
    is_error || tool_outcome(result, false) == ToolOutcome::Denied || NOT_RUN.iter().any(|p| result.starts_with(p))
}

/// A failed result's first line, after [`TOOL_FAILED`]: at most
/// [`SAID_MAX`] characters, controls dropped.
fn said(result: &str) -> Arc<str> {
    let line = result.strip_prefix(TOOL_FAILED).unwrap_or(result).lines().next().unwrap_or("");
    line.chars().filter(|c| !c.is_control()).take(SAID_MAX).collect::<String>().into()
}

/// Whether `result` is a read's refusal of a file that isn't text.
pub fn is_binary_read(result: &str) -> bool {
    result.strip_prefix(TOOL_FAILED).and_then(|r| r.strip_prefix(READ_BINARY.0)).is_some_and(|r| r.ends_with(READ_BINARY.1))
}

impl FileFold {
    pub fn new() -> Self {
        Self::default()
    }

    /// History messages folded.
    pub fn folded(&self) -> u64 {
        self.folded
    }

    /// An attach's replay starts (`true`) or ends: the in-flight turn's
    /// events again, calls the history already holds among them. Outside
    /// one, a live call with a history call's id is another call (a
    /// provider that reuses ids).
    pub fn set_replaying(&mut self, on: bool) {
        self.replaying = on;
    }

    /// The history's `messages`, after those folded so far (an append; a
    /// whole history on a new fold).
    pub fn history<'a>(&mut self, messages: &'a [Value], admit: &mut dyn Admit) -> Vec<FileEvent<'a>> {
        let mut out = Vec::new();
        for m in messages {
            let step = self.folded;
            self.folded += 1;
            let at = message_at(m).map(Arc::from);
            // Its calls ran after the last stamp before it: their round's
            // request went out after that message was stamped.
            let since = self.stamped.clone();
            if at.is_some() {
                self.stamped.clone_from(&at);
            }
            let Some(blocks) = m.get("content").and_then(Value::as_array) else { continue };
            // Its documents, each once: as its message is folded.
            for (n, (b, call)) in docs::documents(blocks).into_iter().enumerate() {
                let chip = docs::chip(b, step, n as u32, call);
                let payload = docs::payload(b, &chip, admit);
                out.push(FileEvent::Doc(DocCapture { chip, payload, at: at.clone() }));
            }
            let mut place = 0u32;
            for b in blocks {
                match b.get("type").and_then(Value::as_str) {
                    Some("tool_use") => {
                        let (id, name) = (str_of(b, "id"), str_of(b, "name"));
                        let input = b.get("input").unwrap_or(&Value::Null);
                        if let Some(e) = self.call(id, name, input, step, place, (at.clone(), since.clone()), true, admit) {
                            out.push(e);
                        }
                        place += 1;
                    }
                    Some("tool_result") => {
                        if let Some(r) = self.history_result(b, at.clone(), admit) {
                            out.push(FileEvent::Result(r));
                        }
                    }
                    _ => {}
                }
            }
        }
        // The live calls it held are the history's now.
        self.response.retain(|k| self.calls.get(k).is_some_and(|s| !s.history));
        out
    }

    /// A live event (`ts`: its envelope's time, empty if unknown).
    pub fn live<'a>(&mut self, ev: &'a LlmEvent, ts: &str, admit: &mut dyn Admit) -> Vec<FileEvent<'a>> {
        let at = (!ts.is_empty()).then(|| Arc::from(ts));
        match ev {
            LlmEvent::ResponseStart => {
                self.live_step += 1;
                self.response.clear();
                Vec::new()
            }
            LlmEvent::ResponseReset => {
                let gone: Vec<Arc<str>> =
                    std::mem::take(&mut self.response).into_iter().filter(|k| self.calls.get(k).is_some_and(|s| !s.history)).collect();
                for call in &gone {
                    self.calls.remove(call);
                    self.keys.retain(|_, k| k != call);
                }
                gone.into_iter().map(|call| FileEvent::Dropped { call }).collect()
            }
            LlmEvent::ToolUse { tool_name, tool_id, input } => {
                let place = self.response.len() as u32;
                let step = LIVE_STEP + self.live_step;
                // Its time is when the session's actor forwarded it, which
                // can follow the run: no bound below (its history's is).
                self.call(tool_id, tool_name, input, step, place, (at, None), false, admit).into_iter().collect()
            }
            LlmEvent::ToolQueued { tool_id } => self.heard(tool_id, Heard::Queued).into_iter().collect(),
            LlmEvent::ToolStarted { tool_id } => self.heard(tool_id, Heard::Started).into_iter().collect(),
            LlmEvent::ToolResult { tool_id, result } => {
                let Some(e) = self.heard(tool_id, Heard::Result) else { return Vec::new() };
                let call = self.keys[tool_id.as_str()].clone();
                let outcome = tool_outcome(result, false);
                let r = FileResult {
                    call,
                    outcome,
                    ran: !nothing_ran(result, false),
                    live: true,
                    read: None,
                    said: (outcome == ToolOutcome::Failed).then(|| said(result)),
                    binary: is_binary_read(result),
                    at,
                };
                vec![e, FileEvent::Result(r)]
            }
            _ => Vec::new(),
        }
    }

    /// `what` of call `id`, heard: numbered.
    fn heard(&mut self, id: &str, what: Heard) -> Option<FileEvent<'static>> {
        let call = self.keys.get(id)?.clone();
        self.heard += 1;
        Some(FileEvent::Heard { call, what, n: self.heard })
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
        (at, since): (Option<Arc<str>>, Option<Arc<str>>),
        history: bool,
        admit: &mut dyn Admit,
    ) -> Option<FileEvent<'a>> {
        let kind = kind(name, input)?;
        if id.is_empty() {
            return None;
        }
        let digest = digest(input);
        let same = |s: &Seen| s.digest == digest && s.kind == kind;
        let mut replaces = false;
        let key: Arc<str> = match self.keys.get(id).and_then(|k| Some((k.clone(), *self.calls.get(k)?))) {
            // The history's copy of a call heard live: the same input is
            // the same call; another is the history's, which replaces it.
            Some((k, seen)) if history && !seen.history => {
                if same(&seen) {
                    self.calls.insert(k.clone(), Seen { history: true, ..seen });
                    return Some(FileEvent::Again { call: k, step, place, at, since });
                }
                replaces = true;
                k
            }
            // A live call heard again: the same call (an attach's replay,
            // of one the history holds or not yet).
            Some((_, seen)) if !history && (self.replaying || !seen.history) && same(&seen) => return None,
            // A provider that reuses ids: another call.
            Some(_) => {
                let n = (2..).find(|n| !self.calls.contains_key(format!("{id}#{n}").as_str())).unwrap_or(2);
                Arc::from(format!("{id}#{n}"))
            }
            None => Arc::from(id),
        };
        self.keys.insert(Arc::from(id), key.clone());
        self.calls.insert(key.clone(), Seen { kind, digest, history });
        // A live call is its response's until its history lands (only a
        // history copy replaces).
        if !history {
            self.response.push(key.clone());
        }
        Some(match kind {
            Kind::Shell(tool) => {
                FileEvent::Shell(ShellCall { call: key, tool, command: str_of(input, "command"), step, place, at, since, replaces })
            }
            Kind::File(op) => FileEvent::Call(FileCall {
                call: key,
                op,
                paths: paths(op, input),
                input: self::input(op, input, admit),
                step,
                place,
                at,
                since,
                replaces,
            }),
        })
    }

    /// A history `tool_result` block of a call this fold knows.
    fn history_result(&mut self, b: &Value, at: Option<Arc<str>>, admit: &mut dyn Admit) -> Option<FileResult> {
        let id = str_of(b, "tool_use_id");
        let call = self.keys.get(id)?.clone();
        let seen = *self.calls.get(&call)?;
        let is_error = b.get("is_error").and_then(Value::as_bool).unwrap_or(false);
        let content = b.get("content").unwrap_or(&Value::Null);
        // Its text, borrowed: never copied before admission. The engine's
        // own words (failures, refusals, cancels) are one string; a rich
        // result's are read from its first text part.
        let text: &str = match content {
            Value::String(s) => s,
            Value::Array(parts) => parts.iter().find_map(|p| p.get("text").and_then(Value::as_str)).unwrap_or(""),
            _ => "",
        };
        let outcome = super::tool_outcome(text, is_error);
        let read = match seen.kind {
            Kind::File(FileOp::Read(req)) if outcome == ToolOutcome::Ok => Some(match content {
                Value::String(s) => read_result(s, &req, admit),
                // A rich result: an image is the image viewer's; text in
                // parts is no read's form (its row shows it raw).
                Value::Array(parts) if parts.iter().any(|p| p.get("type").and_then(Value::as_str) == Some("image")) => {
                    ReadResult { view: ReadView::Image, text: Payload::None }
                }
                _ => ReadResult { view: ReadView::Unrecognized, text: Payload::None },
            }),
            _ => None,
        };
        Some(FileResult {
            call,
            outcome,
            ran: !nothing_ran(text, is_error),
            live: false,
            read,
            said: (outcome == ToolOutcome::Failed).then(|| said(text)),
            binary: is_binary_read(text),
            at,
        })
    }
}

/// A read's history text, parsed on the borrowed text, then admitted: an
/// excerpt shows only the lines it kept.
pub fn read_result(text: &str, req: &ReadRequest, admit: &mut dyn Admit) -> ReadResult {
    let mut view = read_view(text, req);
    let keeps = matches!(view, ReadView::Lines(_) | ReadView::Unrecognized);
    let text = if keeps { admitted(text, Provenance::ReadResult, admit) } else { Payload::None };
    // A refused text's lines stay known (spans, total), its text doesn't.
    if let (ReadView::Lines(l), Payload::Excerpt { text: kept, .. }) = (&mut view, &text) {
        l.clip(kept, kept.len());
    }
    ReadResult { view, text }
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
    fn a_file_tools_paths_are_its_inputs_each_once() {
        let edits = serde_json::json!({"edits": [{"path": "a"}, {"path": "b"}, {"path": "a"}, {"path": ""}]});
        assert_eq!(file_paths("multi_edit", &edits), [Arc::from("a"), Arc::from("b")]);
        for tool in ["read", "write", "edit"] {
            assert_eq!(file_paths(tool, &serde_json::json!({"path": "src/x.rs"})), [Arc::from("src/x.rs")], "{tool}");
        }
        assert!(file_paths("read", &serde_json::json!({})).is_empty());
        assert!(file_paths("bash", &serde_json::json!({"path": "x"})).is_empty());
    }

    #[test]
    fn json_len_is_what_to_string_writes() {
        let v = serde_json::json!({"edits": [{"path": "a/é", "op": "replace", "anchor": "x\"y", "text": "z\n"}]});
        assert_eq!(json_len(&v), v.to_string().len());
    }
}
