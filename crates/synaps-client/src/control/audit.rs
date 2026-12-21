//! One line per call, allowed or refused (§4.5), in a ring of 512; and the
//! `log` read (§4.6): the window's lines, newest last. Free-text args
//! appear as `{len}` only, with no hash, so a low-entropy name can't be
//! guessed offline; ids, numbers, flags and the registry's enum words
//! appear verbatim. At most 8 arg fields a line, depth 2, 256 B each. The
//! audit file beside the settings file (written off the UI thread) comes
//! with the app's wiring.

use std::collections::VecDeque;

use cards_spec::control::frame::Cmd;
use cards_spec::control::{DeskId, Fault, GrantId, PaneId, RequestId, TabId, WindowId};
use serde_json::{Map, Value, json};

/// Lines kept.
pub const RING: usize = 512;
/// Arg fields a line keeps; the rest are counted.
pub const ARGS_MAX: usize = 8;
/// An arg's text kept verbatim at most; longer is `{len}`.
pub const ARG_MAX: usize = 256;
/// How deep an arg's value is followed.
pub const DEPTH_MAX: usize = 2;
/// The `log` read's `--last` when not given.
pub const LAST_DEFAULT: usize = 20;

/// One call.
#[derive(Clone, Debug, PartialEq)]
pub struct Line {
    /// Desk ms (its monotonic clock since the desk's control state began).
    pub at_ms: u64,
    pub window: WindowId,
    /// The window's grant when the call arrived, if it had Any.
    pub grant: Option<GrantId>,
    pub epoch: u64,
    pub request_id: RequestId,
    /// The relay's peer pid for the CLI: audit only, never identity.
    pub pid: Option<u32>,
    pub cmd: Cmd,
    /// Already redacted ([`redact`]).
    pub args: Value,
    /// `None`: ok.
    pub outcome: Option<Fault>,
    pub replayed: bool,
    pub rev: Option<u64>,
    /// Not a call's line: the landing of `request_id`'s attach, committed
    /// before a STOP, after it (§4.5). Its outcome says so.
    pub landed_after_stop: bool,
}

impl Line {
    pub fn to_json(&self) -> Value {
        let caller = match self.pid {
            Some(p) => format!("caller not authenticated; connection pid {p}"),
            None => "caller not authenticated".into(),
        };
        let mut o = json!({
            "at_ms": self.at_ms,
            "window": self.window,
            "grant": self.grant,
            "epoch": self.epoch,
            "request_id": self.request_id,
            "subject": "any",
            "caller": caller,
            "cmd": self.cmd,
            "args": self.args,
            "outcome": if self.landed_after_stop {
                "landed_after_stop".to_string()
            } else {
                self.outcome.map_or_else(|| "ok".to_string(), |f| f.to_string())
            },
        });
        if self.replayed {
            o["replayed"] = json!(true);
        }
        if let Some(r) = self.rev {
            o["rev"] = json!(r);
        }
        o
    }
}

/// The ring.
#[derive(Debug, Default)]
pub struct Audit {
    ring: VecDeque<Line>,
    /// Lines ever pushed: the audit file takes those past what it has.
    pushed: u64,
}

impl Audit {
    pub fn new() -> Self {
        Audit::default()
    }

    pub fn len(&self) -> usize {
        self.ring.len()
    }

    pub fn is_empty(&self) -> bool {
        self.ring.is_empty()
    }

    pub fn push(&mut self, line: Line) {
        if self.ring.len() >= RING {
            self.ring.pop_front();
        }
        self.ring.push_back(line);
        self.pushed += 1;
    }

    /// How many lines were ever pushed.
    pub fn pushed(&self) -> u64 {
        self.pushed
    }

    /// The lines pushed after the first `seen` (oldest first): those the
    /// ring still holds.
    pub fn since(&self, seen: u64) -> impl Iterator<Item = &Line> {
        let new = usize::try_from(self.pushed.saturating_sub(seen)).unwrap_or(usize::MAX).min(self.ring.len());
        self.ring.iter().skip(self.ring.len() - new)
    }

    /// The `log` read: `window`'s lines, newest last, the last `last` of
    /// them; with `request_id`, that id's alone.
    pub fn log(&self, window: WindowId, last: usize, request_id: Option<&RequestId>) -> Value {
        let mine: Vec<&Line> = self.ring.iter().filter(|l| l.window == window && request_id.is_none_or(|r| l.request_id == *r)).collect();
        let from = mine.len().saturating_sub(last);
        json!({ "entries": mine[from..].iter().map(|l| l.to_json()).collect::<Vec<_>>() })
    }
}

/// A desk-made id: shown as it is.
fn is_id(s: &str) -> bool {
    RequestId::parse(s).is_ok()
        || TabId::parse(s).is_some()
        || PaneId::parse(s).is_some()
        || WindowId::parse(s).is_some()
        || DeskId::parse(s).is_some()
        || GrantId::parse(s).is_some()
}

/// An arg's name, as the registry spells them: kept if it is one.
fn is_name(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 24
        && s.as_bytes()[0].is_ascii_lowercase()
        && s.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_' || b == b'-')
}

/// A call's args as the audit keeps them. `verbatim(arg, value)`: the
/// registry says that value is one of the arg's enum words.
pub fn redact(args: &Map<String, Value>, verbatim: &dyn Fn(&str, &str) -> bool) -> Value {
    map(args, None, 1, verbatim)
}

/// An object's fields, sorted: names kept, the first [`ARGS_MAX`] of
/// them, the rest counted. Inside an arg, the arg's name stands for each.
fn map(o: &Map<String, Value>, arg: Option<&str>, depth: usize, verbatim: &dyn Fn(&str, &str) -> bool) -> Value {
    let mut keys: Vec<&String> = o.keys().collect();
    keys.sort();
    let mut out = Map::new();
    let mut more = 0usize;
    for k in keys {
        if out.len() >= ARGS_MAX || !is_name(k) {
            more += 1;
            continue;
        }
        out.insert(k.clone(), value(&o[k.as_str()], arg.unwrap_or(k), depth, verbatim));
    }
    if more > 0 {
        out.insert("_more".into(), json!(more));
    }
    Value::Object(out)
}

fn value(v: &Value, arg: &str, depth: usize, verbatim: &dyn Fn(&str, &str) -> bool) -> Value {
    match v {
        Value::Null | Value::Bool(_) | Value::Number(_) => v.clone(),
        Value::String(s) if s.len() <= ARG_MAX && (is_id(s) || verbatim(arg, s)) => v.clone(),
        Value::String(s) => json!({ "len": s.len() }),
        Value::Array(a) if depth < DEPTH_MAX => {
            let mut kept: Vec<Value> = a.iter().take(ARGS_MAX).map(|x| value(x, arg, depth + 1, verbatim)).collect();
            if a.len() > ARGS_MAX {
                kept.push(json!({ "_more": a.len() - ARGS_MAX }));
            }
            Value::Array(kept)
        }
        Value::Array(a) => json!({ "len": a.len() }),
        Value::Object(o) if depth < DEPTH_MAX => map(o, Some(arg), depth + 1, verbatim),
        Value::Object(o) => json!({ "len": o.len() }),
    }
}
