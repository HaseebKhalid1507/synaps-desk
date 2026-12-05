//! The right panel's WORKERS: the session's background workers' runs
//! (`subagent_start`, `subagent_resume`), finished and running, with what
//! each used, and the sum the Session section adds to the session's own
//! spend and tokens. Pure: no GPUI here but the section's drawing
//! (`AppView::render_workers`).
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
//! **This conversation's.** An attach's replay is the actor's last turn:
//! the daemon starts a fresh one as each turn begins (and empties it when
//! the actor parks), and keeps it across an idle `/clear` or `/resume`. A
//! completion in it is this conversation's while that turn runs (after the
//! replay's own last clear or resume); else only a run this history has
//! (or this window heard here) takes from it.
//!
//! **A resume's run before.** Only the call it resumed (recorded as it
//! came), the call's past runs under an id a cold-started daemon gave
//! again included. No call to follow (compacted away), or its call not
//! found: alone, its run before unknown, its sum at least. Never by its
//! handle: a handle is no proof of which worker it was.
//!
//! **What it does not know.** A worker the user cancelled sends no
//! completion: it is listed, its usage not reported. A running worker's
//! usage comes with its end. Runs before the history's last compaction
//! are not in it: those this window heard are kept while it shows the
//! conversation; others are not counted. The section says so
//! ([`Coverage`]): none listed is "none in this conversation" only when
//! its history is whole.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use serde_json::{Map, Value};
use synaps_client::events::ExternalEvent;

use crate::stats::{Tokens, compact};
use crate::subagents::{Liveness, Subagents};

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

/// The run in a completion event, if it is one: from its data, else
/// (data the history's form cut, a reload's word) from its text.
pub(crate) fn completion(ev: &ExternalEvent) -> Option<Run> {
    if ev.content.content_type != "subagent_completion" || ev.source.source_type != "subagent" {
        return None;
    }
    let data = ev.content.data.as_ref().and_then(Value::as_object).and_then(|d| of_data(&ev.id, d));
    data.or_else(|| of_text(&ev.id, &ev.content.text))
}

fn of_data(event: &str, d: &Map<String, Value>) -> Option<Run> {
    let handle = d.get("handle_id")?.as_str()?.to_string();
    let id = d.get("subagent_id").and_then(Value::as_u64).or_else(|| handle_n(&handle))?;
    let end = End::word(d.get("status")?.as_str()?)?;
    Some(Run {
        id,
        event: event.to_string(),
        name: d.get("agent_name").and_then(Value::as_str).unwrap_or("").to_string(),
        end,
        secs: d.get("duration_secs").and_then(Value::as_f64).filter(|s| s.is_finite() && *s >= 0.),
        usage: d.get("usage").and_then(Usage::of),
        resumed_from: d.get("resumed_from").and_then(Value::as_str).filter(|h| !h.is_empty()).map(str::to_string),
        handle,
        order: 0,
        live: false,
    })
}

/// `Subagent 'x' (sa_2) finished with status 'failed' after 3.5s. …`, or
/// a reload's `Subagent 'x' (sa_2) was stopped after 12s by a daemon
/// reload …` (cancelled).
fn of_text(event: &str, text: &str) -> Option<Run> {
    let rest = text.trim_start().strip_prefix("Subagent '")?;
    let (name, rest) = rest.split_once("' (")?;
    let (handle, rest) = rest.split_once(") ")?;
    let id = handle_n(handle)?;
    let (end, secs) = if let Some(r) = rest.strip_prefix("finished with status '") {
        let (status, r) = r.split_once("' after ")?;
        (End::word(status)?, r.split_once("s.").and_then(|(s, _)| s.parse().ok()))
    } else {
        let r = rest.strip_prefix("was stopped after ")?;
        (End::Cancelled, r.split_once("s by a daemon reload").and_then(|(s, _)| s.parse().ok()))
    };
    Some(Run {
        handle: handle.to_string(),
        id,
        event: event.to_string(),
        name: name.to_string(),
        end,
        secs: secs.filter(|s: &f64| s.is_finite() && *s >= 0.),
        usage: None,
        resumed_from: None,
        order: 0,
        live: false,
    })
}

/// `sa_7` → 7.
fn handle_n(h: &str) -> Option<u64> {
    h.strip_prefix("sa_")?.parse().ok()
}

impl End {
    fn word(s: &str) -> Option<Self> {
        Some(match s {
            "completed" => End::Completed,
            "timed_out" => End::TimedOut,
            "failed" => End::Failed,
            "cancelled" => End::Cancelled,
            _ => return None,
        })
    }

    pub(crate) fn liveness(self) -> Liveness {
        match self {
            End::Completed => Liveness::Done,
            End::TimedOut => Liveness::TimedOut,
            End::Failed => Liveness::Failed,
            End::Cancelled => Liveness::Cancelled,
        }
    }
}

impl Usage {
    /// `WorkerUsage`'s fields. A cost that is no price (absent, not a
    /// number, negative) is unpriced, unless nothing was used: then nothing
    /// was spent.
    fn of(v: &Value) -> Option<Self> {
        let o = v.as_object()?;
        let n = |k: &str| o.get(k).and_then(Value::as_u64).unwrap_or(0);
        let u = Usage {
            requests: n("requests"),
            input: n("input_tokens"),
            output: n("output_tokens"),
            cache_read: n("cache_read_tokens"),
            cache_write: n("cache_write_tokens"),
            cost: o.get("cost_usd").and_then(Value::as_f64).filter(|c| c.is_finite() && *c >= 0.),
        };
        Some(Usage { cost: u.cost.or((u.tokens() == 0).then_some(0.)), ..u })
    }
}

/// The runs of the session on view, as heard, and their sum.
#[derive(Clone, Debug, Default)]
pub(crate) struct Ledger {
    runs: Vec<Run>,
    /// Each run's place in `runs`, by what it is (handle, id, event).
    at: HashMap<(String, u64, String), usize>,
    next: u64,
    rev: u64,
    /// The workers the session's list had when the conversation was
    /// cleared ([`ident`]): theirs, not this one's.
    cleared: HashSet<String>,
    /// Every run's, kept as they are heard.
    total: Sum,
    /// While an attach's replay is applied: whether what it says is proven
    /// this conversation's ([`Ledger::replaying`]).
    replay: Option<bool>,
    /// What the history last read covers ([`Ledger::whole_history`]).
    coverage: Coverage,
    /// The section as last built ([`Ledger::view`]).
    memo: RefCell<Memo>,
}

impl Ledger {
    /// A whole history (an attach's snapshot, a `Replace`): what it covers
    /// (the conversation from its start, or since a compaction: its first
    /// message the summary), and its completions.
    pub(crate) fn whole_history(&mut self, messages: &[Value]) {
        let coverage = if messages.first().is_some_and(synaps_client::transcript::is_compaction_summary) {
            Coverage::Compacted
        } else {
            Coverage::Whole
        };
        if coverage != self.coverage {
            self.coverage = coverage;
            self.rev += 1;
        }
        self.history(messages);
    }

    /// History messages: the completions in its user messages (a string,
    /// or text blocks; one event or more each).
    pub(crate) fn history(&mut self, messages: &[Value]) {
        for m in messages {
            if m.get("role").and_then(Value::as_str) != Some("user") {
                continue;
            }
            match m.get("content") {
                Some(Value::String(s)) => self.forms(s),
                Some(Value::Array(blocks)) => {
                    for b in blocks.iter().filter(|b| b.get("type").and_then(Value::as_str) == Some("text")) {
                        self.forms(b.get("text").and_then(Value::as_str).unwrap_or(""));
                    }
                }
                _ => {}
            }
        }
    }

    /// The event forms in a user message's text, read as the history's
    /// own parser reads them.
    fn forms(&mut self, text: &str) {
        if !text.contains("subagent_completion") {
            return;
        }
        for piece in text.split("<event ").skip(1) {
            let Some(end) = piece.find("</event>") else { continue };
            let form = format!("<event {}</event>", &piece[..end]);
            if let Some(r) = ExternalEvent::from_payload(&form).as_ref().and_then(completion) {
                self.add(r);
            }
        }
    }

    /// A live `External` frame. One an attach's replay says, not proven
    /// this conversation's: a run heard here takes from it, none is added.
    pub(crate) fn live(&mut self, ev: &ExternalEvent) {
        if let Some(r) = completion(ev)
            && (self.replay != Some(false) || self.at.contains_key(&(r.handle.clone(), r.id, r.event.clone())))
        {
            self.add(Run { live: true, ..r });
        }
    }

    /// An attach's replay is applied (`Some`: what follows is, or is not
    /// proven, this conversation's), or done (`None`).
    pub(crate) fn replaying(&mut self, ours: Option<bool>) {
        self.replay = ours;
    }

    /// An attach's replay is applied ([`Ledger::replaying`]).
    pub(crate) fn in_replay(&self) -> bool {
        self.replay.is_some()
    }

    /// What an attach's replay says now is not proven this conversation's.
    pub(crate) fn unproven(&self) -> bool {
        self.replay == Some(false)
    }

    /// A run heard: new, or what the one heard before lacked.
    fn add(&mut self, r: Run) {
        let key = (r.handle.clone(), r.id, r.event.clone());
        if let Some(&i) = self.at.get(&key) {
            let have = &mut self.runs[i];
            let before = have.clone();
            have.usage = have.usage.or(r.usage);
            have.secs = have.secs.or(r.secs);
            if have.name.is_empty() {
                have.name = r.name;
            }
            if have.resumed_from.is_none() {
                have.resumed_from = r.resumed_from;
            }
            have.live |= r.live;
            if *have != before {
                // Rare (a cut form, then its frame): summed again.
                if (have.usage, have.secs) != (before.usage, before.secs) {
                    self.total = Sum::of(self.runs.iter().map(|r| (r.usage.as_ref(), r.secs, false)));
                }
                self.rev += 1;
            }
            return;
        }
        self.total.add(r.usage.as_ref(), r.secs, false);
        self.at.insert(key, self.runs.len());
        self.runs.push(Run { order: self.next, ..r });
        self.next += 1;
        self.rev += 1;
    }

    /// Another conversation (`/clear`, `/resume`); `known`: the workers the
    /// session's list has now ([`ident`]: those that ended are the last
    /// one's). Its history unread until it comes.
    pub(crate) fn clear(&mut self, known: impl IntoIterator<Item = String>) {
        self.runs.clear();
        self.at.clear();
        self.total = Sum::default();
        self.cleared.extend(known);
        self.coverage = Coverage::Unread;
        self.rev += 1;
    }

    #[cfg_attr(not(test), allow(dead_code))]
    pub(crate) fn runs(&self) -> &[Run] {
        &self.runs
    }

    /// Moves on every change.
    #[cfg_attr(not(test), allow(dead_code))]
    pub(crate) fn rev(&self) -> u64 {
        self.rev
    }

    /// Every run's sum.
    pub(crate) fn sum(&self) -> Sum {
        self.total
    }

    /// The section: built again only when the runs or the session's list
    /// changed (a running worker's time alone is no change: it is read as
    /// drawn, [`Subagents::elapsed`]); a redraw reads what was built.
    pub(crate) fn view(&self, subagents: &Subagents, attached: bool) -> Arc<View> {
        let mut m = self.memo.borrow_mut();
        let key = (self.rev, subagents.revision(), attached);
        if m.key != Some(key) {
            m.looks += 1;
            let now = current(subagents, attached);
            if m.key.is_none_or(|k| k.0 != self.rev) || now != m.now {
                m.builds += 1;
                m.view = Arc::new(View::of(self, &now));
                m.now = now;
            }
            m.key = Some(key);
        }
        m.view.clone()
    }

    /// How often [`Ledger::view`] looked at the session's list, and built.
    #[cfg(test)]
    pub(crate) fn memo_counts(&self) -> (u64, u64) {
        let m = self.memo.borrow();
        (m.looks, m.builds)
    }
}

/// What [`Ledger::view`] built, and of what.
#[derive(Clone, Debug, Default)]
struct Memo {
    /// The ledger's revision, the session's list's, attached.
    key: Option<(u64, u64, bool)>,
    now: Vec<Current>,
    view: Arc<View>,
    looks: u64,
    builds: u64,
}

/// Runs summed: tokens of every run that reported usage, the cost of the
/// priced ones.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct Sum {
    pub(crate) runs: usize,
    pub(crate) priced: usize,
    pub(crate) unpriced: usize,
    /// Ended, its usage not reported.
    pub(crate) unreported: usize,
    /// Running: its usage comes with its end.
    pub(crate) running: usize,
    /// A resume whose run before it is not known (its call's not found,
    /// its handle no one's for sure): what that run used is not in it.
    pub(crate) unlinked: usize,
    /// `cost`: the priced runs' (`None`: none priced).
    pub(crate) usage: Usage,
    /// Seconds, of the ended runs that said.
    pub(crate) secs: f64,
}

impl Sum {
    fn of<'a>(runs: impl IntoIterator<Item = (Option<&'a Usage>, Option<f64>, bool)>) -> Self {
        let mut s = Sum::default();
        for (u, secs, running) in runs {
            s.add(u, secs, running);
        }
        s
    }

    fn add(&mut self, u: Option<&Usage>, secs: Option<f64>, running: bool) {
        self.runs += 1;
        match u {
            Some(u) => {
                let t = &mut self.usage;
                t.requests += u.requests;
                t.input += u.input;
                t.output += u.output;
                t.cache_read += u.cache_read;
                t.cache_write += u.cache_write;
                match u.cost {
                    Some(c) => {
                        self.priced += 1;
                        t.cost = Some(t.cost.unwrap_or(0.) + c);
                    }
                    None => self.unpriced += 1,
                }
            }
            None if running => self.running += 1,
            None => self.unreported += 1,
        }
        if !running {
            self.secs += secs.unwrap_or(0.);
        }
    }
}

/// A worker as the session's list knows it now ([`Subagents::background`]).
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Current {
    pub(crate) id: u64,
    pub(crate) name: String,
    pub(crate) live: Liveness,
    /// Ended: how long it ran. Running: `None` from the list (its time is
    /// read as drawn).
    pub(crate) secs: Option<f64>,
    /// The worker it resumes (`sa_N`'s N).
    pub(crate) from: Option<u64>,
    /// Its call's tool id, when the call's own result named it.
    pub(crate) call: Option<gpui_kit::SharedString>,
    /// Its call's tool id (`None`: a worker no call claimed): which worker
    /// it is, whatever its id (a cold-started daemon numbers from 1 again).
    pub(crate) key: Option<String>,
    /// A resume's: the call whose worker it continues, as the list had it
    /// when the resume came.
    pub(crate) resumes: Option<String>,
    /// Its completion's event id, once heard: the run it is.
    pub(crate) event: Option<String>,
    /// A later call holds its id now (a cold-started daemon's): listed as
    /// it ended, its view never opened from here.
    pub(crate) superseded: bool,
}

impl Current {
    fn running(&self) -> bool {
        matches!(self.live, Liveness::Started | Liveness::Running | Liveness::Cancelling | Liveness::LastSeen)
    }
}

/// Which worker: its call's tool id, else its handle (no call claimed it).
pub(crate) fn ident(key: Option<&str>, id: u64) -> String {
    key.map_or_else(|| format!("sa_{id}"), str::to_string)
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
    /// Running: its usage comes with its end, its time is the list's.
    pub(crate) running: bool,
    /// The worker the session's list has under its id now, when it is this
    /// run: its view opens.
    pub(crate) opens: Option<Opens>,
}

/// The worker whose view a row opens.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Opens {
    pub(crate) id: u64,
    pub(crate) name: String,
    pub(crate) call: Option<gpui_kit::SharedString>,
}

impl Opens {
    fn of(c: &Current) -> Self {
        Opens { id: c.id, name: c.name.clone(), call: c.call.clone() }
    }
}

/// A worker's runs, chained by `resumed_from`, newest first; one run alone
/// is a chain of one.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Group {
    pub(crate) entries: Vec<Entry>,
    pub(crate) sum: Sum,
    /// Its fold's key: its first run's, which a resume keeps.
    pub(crate) key: String,
    /// Its running workers' ids (their time is read as drawn).
    pub(crate) running: Vec<u64>,
}

/// The section, built: its groups, how many rows and how many run.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct View {
    pub(crate) groups: Vec<Group>,
    pub(crate) runs: usize,
    pub(crate) running: usize,
    pub(crate) coverage: Coverage,
}

impl View {
    fn of(ledger: &Ledger, now: &[Current]) -> Self {
        let groups = groups(ledger, now);
        let (runs, running) = groups.iter().fold((0, 0), |(n, r), g| (n + g.entries.len(), r + g.sum.running));
        View { groups, runs, running, coverage: ledger.coverage }
    }
}

/// How much of the conversation the history read covers: what the
/// section can say of runs it does not list.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Coverage {
    /// None read since the ledger began or the conversation changed (a
    /// `/resume`'s history on its way).
    #[default]
    Unread,
    /// From the conversation's start: every run it had is here.
    Whole,
    /// Since a compaction: runs before it are here only if this window
    /// was attached as it happened.
    Compacted,
}

impl Coverage {
    /// The line under the section's title, and what it says with no runs.
    /// Only a whole history says none ran.
    pub(crate) fn words(self) -> (&'static str, &'static str) {
        match self {
            Coverage::Whole => ("background runs in this conversation", "No background workers in this conversation"),
            Coverage::Compacted => (
                "this conversation was compacted: runs before a compaction this window missed aren't counted, even ones it showed",
                "No background workers since the last compaction",
            ),
            Coverage::Unread => {
                ("this conversation's history is still loading: its runs aren't counted yet", "No background workers loaded yet")
            }
        }
    }
}

/// The section's groups, newest first: the ledger's runs, and the workers
/// the session's list has that no run stands for: running, and cancelled
/// by the user (no completion comes). A worker is the run whose completion
/// it heard (its event): never by its handle or name, which a cold-started
/// daemon gives another. One that ended otherwise is its completion's run,
/// or out of the ledger's reach (a compaction, another conversation): not
/// listed as if it said nothing. Linear in the runs and workers, bar the
/// groups' sort.
pub(crate) fn groups(ledger: &Ledger, now: &[Current]) -> Vec<Group> {
    let runs = &ledger.runs;
    let by_event: HashMap<&str, &Current> = now.iter().filter_map(|c| Some((c.event.as_deref()?, c))).collect();
    // Each entry, its rank (running, then ended with no run, then the runs
    // by when they were heard), its worker's call and the run it continues
    // (the call that resumed, else the handle).
    struct Item<'a> {
        e: Entry,
        rank: (u8, u64),
        key: Option<&'a str>,
        resumes: Option<&'a str>,
        from: Option<String>,
    }
    let mut items: Vec<Item> = Vec::with_capacity(runs.len() + now.len());
    for r in runs {
        let c = by_event.get(r.event.as_str()).copied();
        items.push(Item {
            e: Entry {
                handle: r.handle.clone(),
                id: r.id,
                event: r.event.clone(),
                name: r.name.clone(),
                live: r.end.liveness(),
                secs: r.secs,
                usage: r.usage,
                running: false,
                opens: c.filter(|c| !c.superseded).map(Opens::of),
            },
            rank: (0, r.order),
            key: c.and_then(|c| c.key.as_deref()),
            resumes: c.and_then(|c| c.resumes.as_deref()),
            from: r.resumed_from.clone(),
        });
    }
    for (i, c) in now.iter().enumerate() {
        // Its completion heard: that run (or out of reach), never twice.
        if c.event.is_some() {
            continue;
        }
        // A past call's running is a word no row will change (its id is
        // another's now): not listed.
        let listed =
            (c.running() && !c.superseded) || (c.live == Liveness::Cancelled && !ledger.cleared.contains(&ident(c.key.as_deref(), c.id)));
        if !listed {
            continue;
        }
        items.push(Item {
            e: Entry {
                handle: format!("sa_{}", c.id),
                id: c.id,
                event: String::new(),
                name: c.name.clone(),
                live: c.live,
                secs: c.secs,
                usage: None,
                running: c.running(),
                opens: (!c.superseded).then(|| Opens::of(c)),
            },
            rank: (if c.running() { 2 } else { 1 }, i as u64),
            key: c.key.as_deref(),
            resumes: c.resumes.as_deref(),
            from: c.from.map(|f| format!("sa_{f}")),
        });
    }
    let n = items.len();
    // The run each continues: the one its resume's call found. No call to
    // follow (compacted away), or its call not found: unknown. Never by
    // handle: a handle is no proof (Shady #167 R3-1).
    let by_key: HashMap<&str, usize> = items.iter().enumerate().filter_map(|(i, it)| Some((it.key?, i))).collect();
    let link = |i: usize| -> Link {
        let it = &items[i];
        match (it.resumes, &it.from) {
            (Some(k), _) => by_key.get(k).copied().filter(|&j| j != i).map_or(Link::Unknown, Link::To),
            (None, Some(_)) => Link::Unknown,
            (None, None) => Link::None,
        }
    };
    let links: Vec<Link> = (0..n).map(link).collect();
    let pred: Vec<Option<usize>> = links.iter().map(|l| if let Link::To(j) = *l { Some(j) } else { None }).collect();
    // Each entry's first run and how far it is from it, each walk stopping
    // at one known (a loop's last is a first): linear.
    const UNKNOWN: usize = usize::MAX;
    const WALKING: usize = usize::MAX - 1;
    let (mut root, mut depth) = (vec![UNKNOWN; n], vec![0usize; n]);
    let mut path = Vec::new();
    for i in 0..n {
        let mut j = i;
        let (r, mut d) = loop {
            if root[j] < WALKING {
                break (root[j], depth[j]);
            }
            let first = root[j] == WALKING || pred[j].is_none();
            if !first {
                root[j] = WALKING;
                path.push(j);
                j = pred[j].expect("checked");
                continue;
            }
            // A first run: `j` (no run before it), or a loop's last walked.
            let f = if root[j] == WALKING { path.pop().expect("walked") } else { j };
            root[f] = f;
            depth[f] = 0;
            break (f, 0);
        };
        while let Some(k) = path.pop() {
            d += 1;
            root[k] = r;
            depth[k] = d;
        }
    }
    let mut members: HashMap<usize, Vec<usize>> = HashMap::new();
    for (i, &r) in root.iter().enumerate() {
        members.entry(r).or_default().push(i);
    }
    let mut out: Vec<_> = members
        .into_iter()
        .map(|(r, mut m)| {
            // Newest first: the furthest from the first run, then the latest.
            m.sort_by_key(|&i| std::cmp::Reverse((depth[i], items[i].rank)));
            let mut sum = Sum::of(m.iter().map(|&i| (items[i].e.usage.as_ref(), items[i].e.secs, items[i].e.running)));
            sum.unlinked = usize::from(links[r] == Link::Unknown);
            let running: Vec<u64> = m.iter().filter(|&&i| items[i].e.running).map(|&i| items[i].e.id).collect();
            let key = format!("{}:{}", items[r].e.handle, items[r].e.event);
            let rank = (!running.is_empty(), items[m[0]].rank);
            (rank, Group { entries: m.into_iter().map(|i| items[i].e.clone()).collect(), sum, key, running })
        })
        .collect();
    out.sort_by_key(|(rank, _)| std::cmp::Reverse(*rank));
    out.into_iter().map(|(_, g)| g).collect()
}

/// What a run continues: nothing (no resume), the run found, or a run not
/// known.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Link {
    None,
    To(usize),
    Unknown,
}

/// The session's figures with the workers'.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Totals {
    pub(crate) cost: Option<f64>,
    pub(crate) tokens: Option<Tokens>,
}

/// The session's own `cost` and `tokens` with `w`'s added: an unknown
/// stays unknown (never the workers' alone, as if it were the whole).
pub(crate) fn with_workers(cost: Option<f64>, tokens: Option<Tokens>, w: &Sum) -> Totals {
    let u = &w.usage;
    Totals {
        cost: cost.map(|c| c + u.cost.unwrap_or(0.)),
        tokens: tokens.map(|t| Tokens {
            input: t.input + u.input,
            output: t.output + u.output,
            cache_read: t.cache_read + u.cache_read,
            cache_creation: t.cache_creation + u.cache_write,
        }),
    }
}

/// The split the Session section says under its spend, when the workers
/// reported any usage: their spend and tokens in it, and the unpriced runs
/// whose tokens are in it and whose cost is not.
pub(crate) fn split(w: &Sum) -> Option<String> {
    if w.priced + w.unpriced == 0 {
        return None;
    }
    let mut s = format!("incl. workers ${:.2} · {} tokens", w.usage.cost.unwrap_or(0.), compact(w.usage.tokens()));
    if w.unpriced > 0 {
        s.push_str(&format!(" · {} unpriced, not in $", w.unpriced));
    }
    Some(s)
}

/// A run's cost: `$2.97`, `<$0.01`, `unpriced`, `—` (not reported).
pub(crate) fn cost_text(u: Option<&Usage>) -> String {
    match u.map(|u| u.cost) {
        None => "—".into(),
        Some(None) => "unpriced".into(),
        Some(Some(c)) if c > 0. && c < 0.005 => "<$0.01".into(),
        Some(Some(c)) => format!("${c:.2}"),
    }
}

/// A run's tokens by kind (`—`: not reported).
pub(crate) fn token_facts(u: Option<&Usage>) -> [(&'static str, String); 4] {
    let f = |n: Option<u64>| n.map_or_else(|| "—".to_string(), compact);
    [
        ("in", f(u.map(|u| u.input))),
        ("out", f(u.map(|u| u.output))),
        ("read", f(u.map(|u| u.cache_read))),
        ("write", f(u.map(|u| u.cache_write))),
    ]
}

/// A run's time: `3.4s`, `2m 05s`, `1h 02m`; `—` unknown.
pub(crate) fn time_text(secs: Option<f64>) -> String {
    secs.map_or_else(|| "—".into(), crate::subagents::fmt_secs)
}

// ── the section ──────────────────────────────────────────────────────────

/// A chain's line: its cost, whether its tokens are a lower bound, and
/// what its sum lacks.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct ChainText {
    /// `≥$7.50`: at least (a run in it unpriced, not reported, running).
    pub(crate) cost: String,
    /// Its tokens are its reported runs' (one not reported or running).
    pub(crate) tokens_at_least: bool,
    /// `1 not reported · 1 running`: the runs its sum lacks.
    pub(crate) missing: Option<String>,
}

/// What a chain's line says of its sum: never a part as if the whole.
pub(crate) fn chain_text(s: &Sum) -> ChainText {
    let reported = s.priced + s.unpriced > 0;
    let cost = cost_text(reported.then_some(&s.usage));
    let partial = s.unpriced + s.unreported + s.running + s.unlinked > 0;
    let cost = if s.priced > 0 && partial { format!("≥{cost}") } else { cost };
    let mut missing = Vec::new();
    if s.unreported > 0 {
        missing.push(format!("{} not reported", s.unreported));
    }
    if s.running > 0 {
        missing.push(format!("{} running", s.running));
    }
    if s.unlinked > 0 {
        missing.push("predecessor unknown".into());
    }
    ChainText {
        cost,
        tokens_at_least: reported && s.unreported + s.running + s.unlinked > 0,
        missing: (!missing.is_empty()).then(|| missing.join(" · ")),
    }
}

/// Groups shown before `+N more`; each `+N more` shows [`PAGE`] more.
pub(crate) const SHOWN: usize = 4;
pub(crate) const PAGE: usize = 20;
/// An opened chain's runs shown, and each of its `+N more` more.
pub(crate) const LINKS: usize = 10;
const UNPRICED_NOTE: &str = "unpriced: no list price for its model; its tokens are in the totals, its cost is not";
const UNREPORTED_NOTE: &str = "—: usage not reported (a cancel, a reload, an older daemon)";
const AT_LEAST_NOTE: &str = "≥: a sum so far: runs unpriced, not reported or running, or a resume's unknown predecessor, aren't in it";

/// The section's folds: the pages shown past the first groups, and each
/// chain opened (its pages). In memory only.
#[derive(Clone, Debug, Default)]
pub(crate) struct Ui {
    pub(crate) more: usize,
    pub(crate) open: HashMap<String, usize>,
}

impl Ui {
    /// How many of `n` groups are shown.
    pub(crate) fn shown(&self, n: usize) -> usize {
        n.min(SHOWN + self.more * PAGE)
    }

    /// How many runs of chain `key` (of `n`) are shown: `None`, folded.
    pub(crate) fn links(&self, key: &str, n: usize) -> Option<usize> {
        self.open.get(key).map(|pages| n.min(pages * LINKS))
    }
}

/// The workers the session's list has now, as the section takes them: the
/// background ones (the blocking `subagent`'s usage is the session's own),
/// a running one's time left to the drawing.
pub(crate) fn current(subagents: &Subagents, attached: bool) -> Vec<Current> {
    subagents
        .background()
        .map(|b| {
            let live = crate::glyph::steady(Liveness::of(Some(b.status), attached, true), b.demoted);
            let running = matches!(live, Liveness::Started | Liveness::Running | Liveness::Cancelling | Liveness::LastSeen);
            Current {
                id: b.id,
                name: b.name.to_string(),
                live,
                secs: b.elapsed.filter(|_| !running),
                from: b.from,
                call: b.call.cloned(),
                key: b.key.map(|k| k.to_string()),
                resumes: b.resumes.map(str::to_string),
                event: b.event.map(str::to_string),
                superseded: !b.current,
            }
        })
        .collect()
}

mod draw {
    use gpui_kit::component::{h_flex, v_flex};
    use gpui_kit::prelude::FluentBuilder as _;
    use gpui_kit::*;

    use super::*;
    use crate::app::{AppView, mono};
    use crate::fonts::TextPx as _;
    use crate::fonts::{label, size};
    use crate::glyph::{self, Ground};
    use crate::rail_stats::statement as st;
    use crate::theme::Palette;
    use crate::wtabs::Who;

    impl AppView {
        /// WORKERS (`sec`: the section's frame, its rule and padding): what
        /// [`Ledger::view`] built, the groups shown and no more.
        pub(crate) fn render_workers(&self, sec: Div, width: f32, attached: bool, p: &Palette, frame: &Palette, cx: &Context<Self>) -> Div {
            let s = &self.model.lives[self.panes.cur.live].stats;
            let view = s.workers.view(&s.subagents, attached);
            let (runs, running) = (view.runs, view.running);
            crate::rail_stats::facts::begin("workers");
            // `3 runs`, and how many run when it fits beside the title.
            let lead = (runs > 0).then(|| {
                let mut t = format!("{runs} run{}", if runs == 1 { "" } else { "s" });
                let more = format!("{t} · {running} running");
                let room = width - 2. * st::pad(width) - st::key_w(label::WORKERS) - st::KEY_GAP;
                if running > 0 && st::value_w(&more, size::META) <= room {
                    t = more;
                }
                crate::rail_stats::facts::drawn("workers-count", None, &t);
                let sel = format!("workers-count {t}");
                mono(t, size::META, p.dim_ch).flex_none().debug_selector(move || sel.clone())
            });
            let mut sec = sec.debug_selector(|| "right-workers".into()).child(st::head(label::WORKERS, lead, p));
            let groups = &view.groups;
            // What its runs are; with none, what that says, and what the
            // history does not cover (a whole one's says it all).
            let (scope, none) = view.coverage.words();
            let scope_line = || {
                crate::rail_stats::facts::drawn("workers-scope", None, scope);
                mono(scope, 12., p.dim_ch)
                    .whitespace_normal()
                    .mt(px(6.))
                    .mb(px(4.))
                    .debug_selector(move || format!("workers-scope {scope}"))
            };
            if groups.is_empty() {
                crate::rail_stats::facts::drawn("workers-empty", None, none);
                return sec
                    .child(
                        div()
                            .mt(px(10.))
                            .text_px(size::TITLE)
                            .text_color(p.dim_ch)
                            .debug_selector(move || format!("workers-empty {none}"))
                            .child(none),
                    )
                    .when(view.coverage != Coverage::Whole, |d| d.child(scope_line()));
            }
            sec = sec.child(scope_line());
            let ui = &self.workers_ui;
            let shown = &groups[..ui.shown(groups.len())];
            for g in shown {
                sec = sec.child(self.render_group(g, ui.links(&g.key, g.entries.len()), &s.subagents, p, frame, cx));
            }
            let hidden = runs - shown.iter().map(|g| g.entries.len()).sum::<usize>();
            if hidden > 0 || ui.more > 0 {
                let button = |id: &'static str, t: String, sel: String| {
                    h_flex()
                        .id(id)
                        .h(px(22.))
                        .px(px(2.))
                        .items_center()
                        .cursor_pointer()
                        .debug_selector(move || sel.clone())
                        .child(mono(t, size::META, p.dim_ch))
                        .hover(|d| d.bg(frame.raised))
                };
                sec = sec.child(
                    h_flex()
                        .mt(px(6.))
                        .gap(px(12.))
                        .when(hidden > 0, |d| {
                            d.child(button("workers-more", format!("+{hidden} more"), format!("workers-more {hidden}")).on_click(
                                cx.listener(|this, _, _, cx| {
                                    this.workers_ui.more += 1;
                                    cx.notify();
                                }),
                            ))
                        })
                        .when(ui.more > 0, |d| {
                            d.child(button("workers-fewer", "fewer".into(), "workers-fewer".into()).on_click(cx.listener(
                                |this, _, _, cx| {
                                    this.workers_ui.more = 0;
                                    cx.notify();
                                },
                            )))
                        }),
                );
            }
            // The notes say what the rows shown say.
            let (mut unpriced, mut unreported, mut at_least) = (0, 0, false);
            for g in shown {
                unpriced += g.sum.unpriced;
                unreported += g.sum.unreported;
                at_least |= (g.entries.len() > 1 || g.sum.unlinked > 0) && {
                    let t = chain_text(&g.sum);
                    t.cost.starts_with('≥') || t.tokens_at_least
                };
            }
            if unpriced > 0 {
                sec = sec.child(st::note(UNPRICED_NOTE, p.dim_ch).mt(px(8.)).debug_selector(|| "workers-note unpriced".into()));
            }
            if unreported > 0 {
                sec = sec.child(st::note(UNREPORTED_NOTE, p.dim_ch).mt(px(4.)).debug_selector(|| "workers-note unreported".into()));
            }
            if at_least {
                sec = sec.child(st::note(AT_LEAST_NOTE, p.dim_ch).mt(px(4.)).debug_selector(|| "workers-note at-least".into()));
            }
            sec
        }

        /// A run alone, or a chain: its newest run's state and name, its
        /// runs' sum, and (opened: `links` of its runs) each run under it.
        fn render_group(
            &self,
            g: &Group,
            links: Option<usize>,
            list: &Subagents,
            p: &Palette,
            frame: &Palette,
            cx: &Context<Self>,
        ) -> AnyElement {
            let head = &g.entries[0];
            if g.entries.len() == 1 {
                // Alone; a resume whose run before is unknown says its sum is at least.
                let shape = if g.sum.unlinked > 0 { As::Partial(chain_text(&g.sum), g.key.clone()) } else { As::Run };
                return self.render_run(head, shape, list, p, frame, cx);
            }
            let n = g.entries.len();
            // The chain's line: its sum, said as what it is (`≥`, what it
            // lacks); its running runs' time as drawn.
            let text = chain_text(&g.sum);
            let usage = (g.sum.priced + g.sum.unpriced > 0).then_some(g.sum.usage);
            let secs = g.sum.secs + g.running.iter().filter_map(|&id| list.elapsed(id)).sum::<f64>();
            let total = Entry { secs: Some(secs), usage, running: false, ..head.clone() };
            let chain = Chain { runs: n, open: links.is_some(), key: g.key.clone(), text };
            let mut col = v_flex().child(self.render_run(&total, As::Chain(chain), list, p, frame, cx));
            if let Some(k) = links {
                let mut runs = v_flex().ml(px(4.)).pl(px(12.)).border_l_1().border_color(frame.hair);
                for e in &g.entries[..k] {
                    runs = runs.child(self.render_run(e, As::Link, list, p, frame, cx));
                }
                if k < n {
                    let (rest, key) = (n - k, g.key.clone());
                    let sel = format!("workers-links-more {} {rest}", g.key);
                    runs = runs.child(
                        h_flex()
                            .id(SharedString::from(format!("workers-links-more-{}", g.key)))
                            .h(px(22.))
                            .items_center()
                            .cursor_pointer()
                            .debug_selector(move || sel.clone())
                            .child(mono(format!("+{rest} more"), size::META, p.dim_ch))
                            .hover(|d| d.bg(frame.raised))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                *this.workers_ui.open.entry(key.clone()).or_insert(1) += 1;
                                cx.notify();
                            })),
                    );
                }
                col = col.child(runs);
            }
            col.into_any_element()
        }

        /// A run's two lines: its state, name, time and cost; its state's
        /// word and its tokens. One the session's list has now opens its
        /// view.
        fn render_run(&self, e: &Entry, shape: As, list: &Subagents, p: &Palette, frame: &Palette, cx: &Context<Self>) -> AnyElement {
            // A chain's run is named by its handle: its name is the chain's.
            let shown = if matches!(shape, As::Link) { e.handle.clone() } else { e.name.clone() };
            let (chain, partial) = match shape {
                As::Chain(c) => (Some(c), None),
                As::Partial(t, key) => (None, Some((t, key))),
                As::Run | As::Link => (None, None),
            };
            // What its line says of a sum: a chain's, or a lone resume's.
            let said = chain.as_ref().map(|c| (&c.text, &c.key)).or(partial.as_ref().map(|(t, k)| (t, k)));
            let (g, _, word, family) = glyph::worker(e.live);
            let (word_c, mark) = glyph::ink(family, Ground::Chrome, p);
            let cost = said.map_or_else(|| cost_text(e.usage.as_ref()), |(t, _)| t.cost.clone());
            let priced = e.usage.is_some_and(|u| u.cost.is_some());
            let time = time_text(if e.running { list.elapsed(e.id).or(e.secs) } else { e.secs });
            let what = if chain.is_some() { "workers-chain" } else { "workers-run" };
            let sel = format!("{what} {} {} {word} {time} {cost}", e.handle, e.name);
            let line = h_flex()
                .w_full()
                .h(px(22.))
                .gap(px(8.))
                .items_center()
                .when_some(chain.as_ref(), |d, c| {
                    d.child(
                        div()
                            .size(px(10.))
                            .flex()
                            .flex_none()
                            .items_center()
                            .justify_center()
                            .child(glyph::turn(if c.open { 1. } else { 0. }, p.dim_ch)),
                    )
                })
                .child(div().size(px(10.)).flex().flex_none().items_center().justify_center().child(glyph::draw(g, mark)))
                .child(
                    mono(SharedString::from(shown), st::VALUE, p.prose_ch).flex_shrink(1.).min_w(px(20.)).overflow_hidden().text_ellipsis(),
                )
                .child(st::spacer())
                .child(mono(SharedString::from(time), size::META, p.dim_ch).flex_none())
                .child(mono(SharedString::from(cost), st::VALUE, if priced { p.cost_ch } else { p.dim_ch }).flex_none());
            let facts = h_flex()
                .w_full()
                .pl(px(if chain.is_some() { 36. } else { 18. }))
                .flex_wrap()
                .gap_x(px(10.))
                .child(mono(word, size::META, word_c).flex_none())
                // A chain's count under its name: its line keeps the room.
                .when_some(chain.as_ref(), |d, c| d.child(mono(format!("{} runs", c.runs), size::META, p.dim_ch).flex_none()));
            // A chain's tokens: its reported runs' (`≥` when one is not).
            let at_least = said.is_some_and(|(t, _)| t.tokens_at_least);
            let missing = said.and_then(|(t, key)| t.missing.clone().map(|m| (m, key.clone())));
            let facts = match (&e.usage, e.running) {
                (Some(u), _) => facts.children(token_facts(Some(u)).into_iter().map(|(k, v)| {
                    let v = if at_least { format!("≥{v}") } else { v };
                    h_flex().flex_none().gap(px(4.)).child(mono(k, size::META, p.dim_ch)).child(mono(v, size::META, p.prose_ch))
                })),
                _ if missing.is_some() => facts,
                (None, true) => facts.child(mono("usage when it ends", size::META, p.dim_ch).flex_none()),
                (None, false) => facts.child(mono("usage not reported", size::META, p.dim_ch).flex_none()),
            };
            let facts = facts.when_some(missing, |d, (m, key)| {
                let sel = format!("workers-missing {key} {m}");
                d.child(mono(m, size::META, p.dim_ch).flex_none().debug_selector(move || sel.clone()))
            });
            let row = v_flex().w_full().py(px(3.)).debug_selector(move || sel.clone()).child(line).child(facts);
            let who = e.opens.as_ref().map(|o| Who::new(o.id, o.name.clone(), o.call.clone()));
            let id = SharedString::from(format!("{what}-{}-{}", e.id, e.event));
            match (chain, who) {
                // A chain's line opens and folds it; its runs open their views.
                (Some(c), _) => row
                    .id(id)
                    .cursor_pointer()
                    .hover(|d| d.bg(frame.raised))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if this.workers_ui.open.remove(&c.key).is_none() {
                            this.workers_ui.open.insert(c.key.clone(), 1);
                        }
                        cx.notify();
                    }))
                    .into_any_element(),
                (None, Some(who)) => row
                    .id(id)
                    .cursor_pointer()
                    .hover(|d| d.bg(frame.raised))
                    .tooltip(|window, cx| crate::overlay::tip("Open its view", window, cx))
                    .on_click(cx.listener(move |this, _, _, cx| this.watch_worker(&who, cx)))
                    .into_any_element(),
                (None, None) => row.into_any_element(),
            }
        }
    }

    /// How a run is drawn: alone, as a chain's line (its sum), or as one of
    /// an opened chain's runs.
    enum As {
        Run,
        /// Alone, what its sum lacks said (its fold's key).
        Partial(ChainText, String),
        Chain(Chain),
        Link,
    }

    /// A chain's line: how many runs, opened, its fold's key, and what its
    /// sum says.
    struct Chain {
        runs: usize,
        open: bool,
        key: String,
        text: ChainText,
    }
}

#[cfg(test)]
#[path = "rail_workers_tests.rs"]
mod tests;
