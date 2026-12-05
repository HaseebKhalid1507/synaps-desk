//! The right panel's WORKERS: the session's background workers' runs
//! (`subagent_start`, `subagent_resume`), finished and running, with what
//! each used, and the sum the Session section adds to the session's own
//! spend and tokens. Pure: no GPUI here but the section's drawing
//! ([`AppView::render_workers`]).
//!
//! **Where the numbers come from.** Each finished run's completion event
//! (agent-engine `tools/subagent/finalize.rs`, `build_completion_event`):
//! its `Data` has `handle_id`, `subagent_id`, `agent_name`, `status`,
//! `duration_secs`, `resumed_from` and `usage` (`runtime/subagent/usage.rs`
//! `WorkerUsage`: tokens by kind, requests, `cost_usd` at list prices,
//! absent when a model has no list price). It reaches this window two
//! ways, read alike ([`completion`]): live, the `External` frame the
//! daemon sends as it drains the event (the whole data); in the history,
//! its agent form's `Data:` line (cut at 1,000 characters: a longer one,
//! a long error's, is no data there, and the run reads from its text with
//! its usage not reported, unless it was also heard live).
//!
//! **Not in the session's own figures.** A background worker's usage is
//! its own (`WorkerUsage`); the session's `cost` and tokens are its own
//! model calls' (and keep-warm's). The blocking `subagent` is the other
//! way round: the daemon books its usage into the session's, and it sends
//! no completion event, so it is not a run here and is never added twice.
//!
//! **One run, once.** A run is its completion: its handle, its id and the
//! event's id, the same in its frame and its history form. Heard again (its
//! history message after its frame, a re-attach's history and replay) it
//! is the run it was. A cold-started daemon numbers its workers from 1
//! again: the same handle with another event is another run. A resume is
//! a new run whose usage starts at zero: a chain's sum is its runs'.
//!
//! **What it does not know.** A worker the user cancelled sends no
//! completion: it is listed, its usage not reported. A running worker's
//! usage comes with its end. Runs before the history's last compaction
//! are not in it: those this window heard are kept while it shows the
//! session; others are not counted.

use serde_json::{Map, Value};
use synaps_client::events::ExternalEvent;

use crate::stats::Tokens;
use crate::subagents::Liveness;

/// What one run used (`WorkerUsage`).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct Usage {
    pub(crate) requests: u64,
    pub(crate) input: u64,
    pub(crate) output: u64,
    pub(crate) cache_read: u64,
    pub(crate) cache_write: u64,
    /// USD at list prices; `None`: unpriced (a model with no list price).
    pub(crate) cost: Option<f64>,
}

impl Usage {
    pub(crate) fn tokens(&self) -> u64 {
        self.input + self.output + self.cache_read + self.cache_write
    }
}

/// How a run ended: the completion's `status`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum End {
    Completed,
    TimedOut,
    Failed,
    Cancelled,
}

/// One finished run, from its completion event.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Run {
    /// `sa_N`.
    pub(crate) handle: String,
    pub(crate) id: u64,
    /// The completion event's id.
    pub(crate) event: String,
    pub(crate) name: String,
    pub(crate) end: End,
    pub(crate) secs: Option<f64>,
    /// `None`: not reported (an older daemon, a reload's word, data the
    /// history's form cut).
    pub(crate) usage: Option<Usage>,
    /// The handle it continues (`subagent_resume`).
    pub(crate) resumed_from: Option<String>,
    /// When this window first heard it, in order.
    pub(crate) order: u64,
    /// Heard live in this window (its frame).
    pub(crate) live: bool,
}

/// The run in a completion event, if it is one.
pub(crate) fn completion(_ev: &ExternalEvent) -> Option<Run> {
    None
}

/// The runs of the session on view, as heard.
#[derive(Clone, Debug, Default)]
pub(crate) struct Ledger {
    runs: Vec<Run>,
    next: u64,
    rev: u64,
}

impl Ledger {
    /// History messages: the completions in its user messages.
    pub(crate) fn history(&mut self, _messages: &[Value]) {}

    /// A live `External` frame.
    pub(crate) fn live(&mut self, _ev: &ExternalEvent) {}

    /// Another conversation (`/clear`, `/resume`, another session).
    pub(crate) fn clear(&mut self) {}

    pub(crate) fn runs(&self) -> &[Run] {
        &self.runs
    }

    pub(crate) fn rev(&self) -> u64 {
        self.rev
    }

    /// Every run's sum.
    pub(crate) fn sum(&self) -> Sum {
        Sum::default()
    }
}

/// Runs summed: tokens of every run that reported usage, the cost of the
/// priced ones.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct Sum {
    pub(crate) runs: usize,
    pub(crate) priced: usize,
    pub(crate) unpriced: usize,
    /// Usage not reported (and a running worker's, not yet).
    pub(crate) unreported: usize,
    pub(crate) running: usize,
    /// `cost`: the priced runs' (`None`: none priced).
    pub(crate) usage: Usage,
    /// Seconds, of the runs that said.
    pub(crate) secs: f64,
}

/// A worker as the session's list knows it now ([`crate::subagents::Subagents::live`]).
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Current {
    pub(crate) id: u64,
    pub(crate) name: String,
    pub(crate) live: Liveness,
    pub(crate) secs: Option<f64>,
    /// The worker it resumes (`sa_N`'s N).
    pub(crate) from: Option<u64>,
    pub(crate) call: Option<gpui_kit::SharedString>,
}

/// A row of the section.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Entry {
    pub(crate) handle: String,
    pub(crate) id: u64,
    /// Its completion's id; empty: none heard (running, cancelled).
    pub(crate) event: String,
    pub(crate) name: String,
    pub(crate) live: Liveness,
    pub(crate) secs: Option<f64>,
    pub(crate) usage: Option<Usage>,
    /// The worker the session's list has under its id now is this run.
    pub(crate) current: Option<Current>,
}

/// A worker's runs, chained by `resumed_from`, newest first; one run alone
/// is a chain of one.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Group {
    pub(crate) entries: Vec<Entry>,
    pub(crate) sum: Sum,
}

/// The section's groups, newest first.
pub(crate) fn groups(_ledger: &Ledger, _now: &[Current]) -> Vec<Group> {
    Vec::new()
}

/// The session's figures with the workers'.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Totals {
    pub(crate) cost: Option<f64>,
    pub(crate) tokens: Option<Tokens>,
}

/// The session's own `cost` and `tokens` with `w`'s added: an unknown
/// stays unknown.
pub(crate) fn with_workers(cost: Option<f64>, tokens: Option<Tokens>, _w: &Sum) -> Totals {
    Totals { cost, tokens }
}

/// The split the Session section says under its spend, when the workers
/// reported any usage.
pub(crate) fn split(_w: &Sum) -> Option<String> {
    None
}

/// A run's cost: `$2.97`, `<$0.01`, `unpriced`, `—` (not reported).
pub(crate) fn cost_text(_u: Option<&Usage>) -> String {
    String::new()
}

/// A run's tokens by kind.
pub(crate) fn token_facts(_u: Option<&Usage>) -> [(&'static str, String); 4] {
    Default::default()
}

pub(crate) fn time_text(_secs: Option<f64>) -> String {
    String::new()
}

#[allow(dead_code)]
fn _unused(_: &Map<String, Value>) {}

#[cfg(test)]
#[path = "rail_workers_tests.rs"]
mod tests;
