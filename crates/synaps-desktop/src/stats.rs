//! The numbers the composer foot and the right-hand panel show, all from
//! the daemon: the runtime view (`Attached.view`, `setting_changed`), the
//! conversation's token totals and cost (`Attached.conversation`, every
//! `Conversation` digest), the last model call's prompt size (`Usage`, for
//! the context gauge, as the TUI computes it) and the files changed (the
//! history's file tools, [`crate::files`]). Nothing here is estimated: a
//! value the daemon has not sent is `None` and its widget says so.

use serde_json::Value;
use synaps_client::protocol::{LlmEvent, SessionEvent, StreamEvent};
use synaps_client::{Attached, HistoryUpdate};

use crate::files::Ledger;
use crate::subagents::Subagents;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Tokens {
    pub input: u64,
    pub output: u64,
    pub cache_read: u64,
    pub cache_creation: u64,
}

impl Tokens {
    /// `ConversationTokens`: `None` unless it is an object with numbers.
    pub fn from_value(v: &Value) -> Option<Self> {
        let o = v.as_object()?;
        let n = |k: &str| o.get(k).and_then(Value::as_u64);
        if o.is_empty() || ["input", "output", "cache_read", "cache_creation"].iter().all(|k| n(k).is_none()) {
            return None;
        }
        Some(Tokens {
            input: n("input").unwrap_or(0),
            output: n("output").unwrap_or(0),
            cache_read: n("cache_read").unwrap_or(0),
            cache_creation: n("cache_creation").unwrap_or(0),
        })
    }

    /// The conversation's own tokens: `total` less the keep-warm pings the
    /// daemon counts in it (`keepwarm_tokens`, absent from older daemons).
    pub fn conversation(total: &Value, keepwarm: &Value) -> Option<Self> {
        let t = Self::from_value(total)?;
        let k = Self::from_value(keepwarm).unwrap_or_default();
        Some(Tokens {
            input: t.input.saturating_sub(k.input),
            output: t.output.saturating_sub(k.output),
            cache_read: t.cache_read.saturating_sub(k.cache_read),
            cache_creation: t.cache_creation.saturating_sub(k.cache_creation),
        })
    }

    /// Share of prompt tokens served from the cache, if any were sent.
    pub fn cache_hit(&self) -> Option<f64> {
        let prompt = self.input + self.cache_read + self.cache_creation;
        (prompt > 0).then(|| self.cache_read as f64 / prompt as f64)
    }
}

/// `RuntimeView`'s fields the foot, the gauge and Settings' THIS
/// SESSION use.
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash)]
pub struct RuntimeInfo {
    pub model: String,
    /// `reasoning_level` (else `thinking_level`): "high", "low", "off", ...
    pub effort: String,
    /// Tokens; 0 when the daemon did not say.
    pub context_window: u64,
    pub compaction_model: String,
    /// `None`: not in the view (an older daemon).
    pub api_retries: Option<u64>,
    pub subagent_timeout: Option<u64>,
    pub max_tool_output: Option<u64>,
    pub bash_timeout: Option<u64>,
    pub bash_max_timeout: Option<u64>,
    /// The session's own system prompt (`None`: the daemon's default).
    pub system_prompt: Option<std::sync::Arc<str>>,
    /// The daemon's estimate of the system prompt's tokens
    /// (`prompt_inspection.token_estimate`: its bytes / 4), when it sent it.
    pub prompt_tokens: Option<u64>,
}

impl RuntimeInfo {
    pub fn from_value(v: &Value) -> Option<Self> {
        let o = v.as_object()?;
        let s = |k: &str| o.get(k).and_then(Value::as_str).unwrap_or("").to_string();
        let n = |k: &str| o.get(k).and_then(Value::as_u64);
        let effort = Some(s("reasoning_level")).filter(|e| !e.is_empty()).unwrap_or_else(|| s("thinking_level"));
        let info = RuntimeInfo {
            model: s("model"),
            effort,
            context_window: n("context_window").unwrap_or(0),
            compaction_model: s("compaction_model"),
            api_retries: n("api_retries"),
            subagent_timeout: n("subagent_timeout"),
            max_tool_output: n("max_tool_output"),
            bash_timeout: n("bash_timeout"),
            bash_max_timeout: n("bash_max_timeout"),
            system_prompt: o.get("system_prompt").and_then(Value::as_str).map(std::sync::Arc::from),
            prompt_tokens: o
                .get("prompt_inspection")
                .and_then(Value::as_str)
                .and_then(|j| serde_json::from_str::<Value>(j).ok())
                .and_then(|j| j["token_estimate"].as_u64()),
        };
        (info != RuntimeInfo::default()).then_some(info)
    }
}

/// The same model, with or without a `provider/` prefix. For telling a
/// side call's usage from the session's, never for the cache.
pub(crate) fn same_model(a: &str, b: &str) -> bool {
    let bare = |m: &str| m.rsplit_once('/').map_or(m, |(_, m)| m).to_string();
    a == b || bare(a) == bare(b)
}

/// The same model: the same provider-qualified id. Providers don't share a
/// prompt cache, a route or a credential, so `bedrock/m` is not
/// `anthropic/m`. The one alias is the default provider's: `anthropic/m`
/// is `m` (SynapsCLI `models.rs`; the daemon matches the
/// same way). The prompt cache and the pickers both use it.
pub(crate) fn same_model_id(a: &str, b: &str) -> bool {
    let id = |m: &str| m.strip_prefix("anthropic/").unwrap_or(m).to_owned();
    id(a) == id(b)
}

/// The cost unless it is the serde default of a daemon that sent neither
/// tokens nor a cost (an older one): then it is unknown, not "$0.00".
/// A call's prompt, as its `Usage` measured it: its input, read from the
/// cache and written to it.
fn prompt(u: crate::pace::Used) -> u64 {
    u.input + u.cache_read + u.cache_write
}

fn known_cost(cost: f64, tokens: Option<Tokens>) -> Option<f64> {
    (cost > 0.0 || tokens.is_some()).then_some(cost)
}

#[derive(Clone, Debug, Default)]
pub struct Stats {
    /// The session these are of (`Attached.meta.id`).
    pub session: Option<String>,
    pub view: Option<RuntimeInfo>,
    /// The conversation's tokens, keep-warm pings excluded.
    pub tokens: Option<Tokens>,
    /// The conversation's cost in USD as the daemon reports it.
    pub cost: Option<f64>,
    /// The prompt (input + cache read + cache creation) of the last model
    /// call that ended with its own `Usage` ([`crate::pace`]): what the
    /// context window holds, as last measured.
    pub context: Option<u64>,
    /// The context as last measured before a compaction cleared it (the
    /// meter's mark where it stood), until a call measures it again.
    pub context_before: Option<u64>,
    /// The attached session's folder (`Attached.meta.cwd`).
    pub cwd: Option<String>,
    pub files: Ledger,
    /// Its subagents, by the call that started each.
    pub subagents: Subagents,
    /// Its background workers' runs, with what each used
    /// ([`crate::rail_workers`]): from the histories and what is heard live,
    /// until another conversation (a re-attach of this one keeps them).
    pub workers: crate::rail_workers::Ledger,
    /// The conversation's journal (its header's id): another after a
    /// `/clear`, a `/resume` or a compaction, here or elsewhere.
    pub journal: String,
    /// The attachment ended: these are the last numbers seen, not live.
    pub detached: bool,
    /// Its keep-warm, as its last `Status` said ([`crate::warm`]); kept
    /// across a re-attach of the same session.
    pub warm: Option<crate::warm::Warm>,
    /// The daemon lifetime of the attach these came on
    /// (`Attached::daemon`): what a ping in flight is of ([`crate::warm::Flight`]).
    pub daemon: synaps_client::DaemonLife,
    /// Its prompt cache, as its last `cache_expiry` answer said; kept
    /// across a re-attach of the same session, dropped when the cache is
    /// not what it was (until the daemon answers again).
    pub expiry: Option<crate::warm::Expiry>,
    /// A `stale` answer was asked once more (and not answered since).
    pub expiry_retried: bool,
    /// The keep-warm pings' tokens and spend, as last said (the attach, a
    /// digest): a digest whose differ says a ping was booked
    /// ([`CacheNews::Pinged`]).
    pub keepwarm: Option<(Tokens, f64)>,
    /// The model's [`crate::model::Model::cache_epoch`] when `warm` and
    /// `expiry` were answered: a tab's numbers restored under a later one
    /// (the daemon refused the query, or lost it, since) keep neither.
    pub cache_epoch: u64,
    /// Its output's pace ([`crate::pace`]): fed by the model with each live
    /// event ([`Stats::pace_event`]), and an attach's replay; only its
    /// calibration carries across a re-attach of the same session.
    pub pace: crate::pace::Pace,
    /// What its context holds, by kind ([`crate::contents`]).
    pub contents: crate::contents::Contents,
    /// The prompt a live call's own `Usage` measured (`context`, then):
    /// the history and the system prompt as they were when the call
    /// opened, and its total. The breakdown's parts are of that moment,
    /// never of a history or a system prompt newer than the total they are
    /// scaled to. `None`: no prompt measured since the attach (a replayed
    /// call opened before this desk had a history).
    pub measured: Option<Measured>,
    /// Moves with `measured`.
    pub measured_rev: u64,
    /// The open call's history and system prompt, heard live when it
    /// opened: `measured` if it ends with its own `Usage`.
    pub pending: Option<(crate::contents::Contents, Option<u64>)>,
    /// The breakdown last made (the LIVE section's, made only while it is
    /// drawn open): its inputs, and it.
    pub breakdown: std::cell::RefCell<Option<(BreakdownKey, std::sync::Arc<crate::contents::Breakdown>)>>,
    /// Moves on every change but a streamed delta: the LIVE section draws
    /// again for it ([`crate::rail_stats`]).
    pub rev: u64,
}

/// A measured prompt ([`Stats::measured`]).
#[derive(Clone, Debug)]
pub struct Measured {
    pub contents: crate::contents::Contents,
    /// The system prompt's estimated tokens, when the daemon sent it.
    pub system: Option<u64>,
    pub total: u64,
}

/// What a breakdown is made from: the measured prompt's revision (paired
/// with its total) or the history's (not), the system prompt's tokens and
/// the last call's prompt.
pub type BreakdownKey = (bool, u64, Option<u64>, Option<u64>);

/// What a live event says of the session's prompt cache ([`Stats::on_session`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CacheNews {
    Nothing,
    /// Not what it was (the history replaced, the model changed): the
    /// countdown is dropped and the daemon asked again.
    New,
    /// A keep-warm ping was booked (a digest's keep-warm tokens or spend
    /// grew: a measured ping, or one sent and unmeasured, billed its worst
    /// case): the daemon is asked again, the countdown kept until it
    /// answers. One that failed unbilled books nothing, and says nothing
    /// ([`crate::warm::Flight`]).
    Pinged,
}

impl Stats {
    /// A (re-)attach: everything from the snapshot, then the in-flight
    /// turn's replay. A re-attach of the same session reuses the analysed
    /// file edits.
    pub fn on_attached(&mut self, a: &Attached) {
        let cwd = a.meta.cwd.clone().filter(|c| !c.is_empty());
        let same = self.session.as_deref() == Some(a.meta.id.as_str());
        let mut files = std::mem::take(&mut self.files);
        files.reset(&a.conversation.api_messages, cwd.as_deref(), same);
        let mut subagents = std::mem::take(&mut self.subagents);
        // The same conversation (its session and journal) keeps the runs
        // heard, what its history no longer says (a cut form, a run
        // compacted away) included; another starts from its history (a
        // `/clear` made while detached: the last one's workers are its).
        // An older daemon's, with no journal: no telling, so from its own.
        let journal = a.conversation.header.get("id").and_then(Value::as_str).unwrap_or(&a.meta.journal_id).to_string();
        let mut workers = std::mem::take(&mut self.workers);
        let known = same && !journal.is_empty() && !self.journal.is_empty();
        if !(known && journal == self.journal) {
            let last: Vec<String> = subagents.background().map(|b| crate::rail_workers::ident(b.key.map(|k| &**k), b.id)).collect();
            workers = crate::rail_workers::Ledger::default();
            if known {
                workers.clear(last);
            }
        }
        if same {
            // What ran when this window last looked is "started" until a row says.
            subagents.reattached();
        }
        subagents.reset(&a.conversation.api_messages, same);
        let tokens = Tokens::conversation(&a.conversation.tokens, &a.conversation.keepwarm_tokens);
        let (warm, expiry) = if same { (self.warm.take(), self.expiry.take()) } else { (None, None) };
        let cache_epoch = self.cache_epoch;
        let pace = std::mem::take(&mut self.pace);
        let mut contents = std::mem::take(&mut self.contents);
        contents.reset(&a.conversation.api_messages);
        // The replay and the history say a run again: once.
        workers.whole_history(&a.conversation.api_messages);
        *self = Stats {
            session: Some(a.meta.id.clone()),
            view: RuntimeInfo::from_value(&a.view),
            tokens,
            cost: known_cost(a.conversation.cost, tokens),
            context: None,
            context_before: None,
            cwd,
            files,
            subagents,
            workers,
            journal,
            detached: false,
            warm,
            daemon: a.daemon.clone(),
            expiry,
            expiry_retried: false,
            keepwarm: Tokens::from_value(&a.conversation.keepwarm_tokens).map(|t| (t, a.conversation.keepwarm_cost)),
            cache_epoch,
            pace,
            contents,
            measured: None,
            measured_rev: self.measured_rev + 1,
            pending: None,
            breakdown: Default::default(),
            rev: self.rev + 1,
        };
        let model = self.view.as_ref().map(|v| v.model.clone());
        self.pace.on_attached(a, same, model.as_deref());
        // A call of the replay that ended with its own `Usage`: its prompt
        // is the gauge's (nothing measured this history).
        self.context = self.pace.confirmed.map(prompt).filter(|&t| t > 0);
        self.subagents.replaying(true);
        // The replay is the actor's last turn, fresh as each begins (empty
        // when the actor parks), kept across an idle `/clear` or `/resume`
        // (SynapsCLI `session/actor.rs`): this conversation's
        // while that turn runs, after the replay's own last clear or
        // resume. Else only a run heard here takes from a completion in it.
        let boundary =
            |e: &synaps_client::protocol::Envelope| matches!(e.event.get("ev").and_then(Value::as_str), Some("cleared" | "resumed"));
        let fence = a.replay.iter().rposition(boundary);
        for (i, env) in a.replay.iter().enumerate() {
            if let Ok(ev) = env.decode() {
                self.workers.replaying(Some(a.streaming && fence.is_none_or(|f| i > f)));
                self.on_session(&ev, &env.event);
            }
        }
        self.workers.replaying(None);
        self.subagents.replaying(false);
    }

    /// A live event's pace ([`crate::pace`]), after [`Stats::on_session`].
    /// A call that opens keeps the history and the system prompt as they
    /// are; one that ends with its own `Usage` measured that prompt: the
    /// gauge's, and the breakdown's with what was kept. One that ends
    /// otherwise (without it, inexact, unbounded) measured nothing.
    pub fn pace_event(&mut self, ev: &SessionEvent, raw: &Value, ts: &str, now: std::time::Instant) {
        let model = self.view.as_ref().map(|v| v.model.as_str());
        let (opened, confirmed) = (self.pace.opened, self.pace.confirmed_rev);
        self.pace.on_event(ev, raw, ts, now, model);
        // A call timed: the model's peak, the dial's range ([`crate::dial::note`]).
        if self.pace.confirmed_rev != confirmed
            && let crate::pace::Latest::Timed(r) = self.pace.latest
            && let Some(m) = model
        {
            crate::dial::note(m, r, now);
        }
        if self.pace.confirmed_rev != confirmed
            && let Some(total) = self.pace.confirmed.map(prompt).filter(|&t| t > 0)
        {
            self.context = Some(total);
            self.context_before = None;
            if let Some((contents, system)) = self.pending.take() {
                self.measured = Some(Measured { contents, system, total });
                self.measured_rev += 1;
            }
            self.rev += 1;
        }
        if self.pace.opened != opened {
            self.pending = Some((self.contents.clone(), self.system()));
        } else if !self.pace.call_open() {
            self.pending = None;
        }
    }

    /// The attachment ended.
    pub fn on_detached(&mut self) {
        self.detached = true;
        self.rev += 1;
    }

    pub fn on_history(&mut self, update: &HistoryUpdate) {
        match update {
            HistoryUpdate::Append { messages, .. } => {
                self.files.append(messages);
                self.subagents.append(messages);
                self.workers.history(messages);
                self.contents.append(messages);
            }
            HistoryUpdate::Replace { messages } => {
                let cwd = self.cwd.clone();
                self.files.reset(messages, cwd.as_deref(), true);
                self.subagents.reset(messages, true);
                // A compaction's or a resync's: the runs heard stay (a
                // compacted one is gone from it, not from what it cost).
                self.workers.whole_history(messages);
                self.contents.reset(messages);
            }
            _ => {}
        }
        self.rev += 1;
    }

    /// A live event; `raw` is the wire event (fields the mirror drops).
    /// What it says of the session's prompt cache: not what it was (the
    /// countdown is dropped), or a ping booked.
    pub fn on_session(&mut self, ev: &SessionEvent, raw: &Value) -> CacheNews {
        // A completion an attach's replay says, not proven this
        // conversation's: not its list's worker's run either.
        if !(self.workers.unproven() && matches!(ev, SessionEvent::External { .. })) {
            self.subagents.on_session(ev);
        }
        // A streamed delta is the pace's ([`crate::pace`]), not a change.
        if !matches!(ev, SessionEvent::Stream { event: StreamEvent::Llm(_) }) {
            self.rev += 1;
        }
        let mut new_cache = false;
        let mut pinged = false;
        match ev {
            SessionEvent::Conversation { digest } => {
                // `keepwarm_tokens` is not on the decoded digest: from the wire event.
                let kw = &raw["digest"]["keepwarm_tokens"];
                if let Some(t) = Tokens::conversation(&digest.tokens, kw) {
                    self.tokens = Some(t);
                }
                if let Some(k) = Tokens::from_value(kw) {
                    let k = (k, raw["digest"]["keepwarm_cost"].as_f64().unwrap_or(0.));
                    pinged = self.keepwarm.is_some_and(|was| was != k);
                    self.keepwarm = Some(k);
                }
                if let Some(c) = known_cost(digest.cost, self.tokens) {
                    self.cost = Some(c);
                }
                if digest.messages_len == 0 {
                    (self.context, self.context_before) = (None, None);
                }
            }
            SessionEvent::Stream { event: StreamEvent::Llm(LlmEvent::ToolUse { tool_name, tool_id, input }) } => {
                self.files.tool_use(tool_name, tool_id, input);
            }
            SessionEvent::External { event } => self.workers.live(event),
            SessionEvent::Cleared { .. } | SessionEvent::Resumed { .. } | SessionEvent::CompactionApplied { .. } => {
                // Another conversation, its spend from zero (or its own):
                // its workers' too. A compaction's is the same one.
                // An attach's replay's came before its snapshot, whose
                // history and journal are the conversation after it.
                let replayed = self.workers.in_replay();
                if !replayed && !matches!(ev, SessionEvent::CompactionApplied { .. }) {
                    let known = self.subagents.background().map(|b| crate::rail_workers::ident(b.key.map(|k| &**k), b.id));
                    self.workers.clear(known.collect::<Vec<_>>());
                    // A `/clear`'s conversation is empty: whole (its
                    // history may not come, the mirror's empty already).
                    if matches!(ev, SessionEvent::Cleared { .. }) {
                        self.workers.whole_history(&[]);
                    }
                }
                // Its journal now (a compaction's too: the same conversation).
                if let SessionEvent::Cleared { session_id: j, .. }
                | SessionEvent::Resumed { new_id: j, .. }
                | SessionEvent::CompactionApplied { session_id: j, .. } = ev
                    && !replayed
                {
                    self.journal.clone_from(j);
                }
                // A compaction: where it stood is kept (the meter's mark).
                self.context_before = match ev {
                    SessionEvent::CompactionApplied { .. } => self.context.or(self.context_before),
                    _ => None,
                };
                self.context = None;
                new_cache = true;
            }
            // The actor is gone, and its ping with it: one made anew under
            // this id (within the same daemon lifetime) counts its periods
            // from the start again (Shady #100 R4.1).
            SessionEvent::Ended { .. } => {
                if let Some(w) = self.warm.as_mut() {
                    w.flight = None;
                }
            }
            _ if raw["ev"] == "setting_changed" => {
                if let Some(v) = RuntimeInfo::from_value(&raw["applied"]["view"]) {
                    // Only an effective change of model: a refused or
                    // same-model `Set`, or a thinking change, keeps it.
                    new_cache = self.view.as_ref().is_some_and(|o| !same_model_id(&o.model, &v.model));
                    if new_cache {
                        self.pace.model_changed();
                    }
                    self.view = Some(v);
                }
            }
            _ => {}
        }
        if new_cache {
            self.expiry = None;
            CacheNews::New
        } else if pinged {
            CacheNews::Pinged
        } else {
            CacheNews::Nothing
        }
    }

    /// The context's breakdown ([`crate::contents::breakdown`]): the
    /// history and the system prompt as they were when the last measured
    /// call opened, scaled to its total; with none measured since the
    /// attach, the history and the system prompt now, estimated and not
    /// scaled. Made again only when what it is made of
    /// changed, never per frame.
    pub fn breakdown(&self) -> std::sync::Arc<crate::contents::Breakdown> {
        let paired = self.measured.as_ref().filter(|m| Some(m.total) == self.context);
        let key = match paired {
            Some(m) => (true, self.measured_rev, m.system, self.context),
            None => (false, self.contents.rev, self.system(), self.context),
        };
        if let Some((k, b)) = self.breakdown.borrow().as_ref()
            && *k == key
        {
            return b.clone();
        }
        let b = match paired {
            Some(m) => crate::contents::breakdown(&m.contents, m.system, Some(m.total)),
            None => {
                crate::contents::Breakdown { unpaired: self.context, ..crate::contents::breakdown(&self.contents, self.system(), None) }
            }
        };
        let b = std::sync::Arc::new(b);
        *self.breakdown.borrow_mut() = Some((key, b.clone()));
        b
    }

    /// The system prompt's estimated tokens now, when the daemon sent it.
    fn system(&self) -> Option<u64> {
        self.view
            .as_ref()
            .and_then(|v| v.prompt_tokens.or_else(|| v.system_prompt.as_ref().map(|s| (s.len() as u64).div_ceil(crate::contents::BYTES))))
    }

    /// What the keep-warm pings cost, when they cost anything (it is in
    /// [`Stats::cost`]).
    pub fn keepwarm_cost(&self) -> Option<f64> {
        self.keepwarm.map(|(_, c)| c).filter(|&c| c > 0.)
    }

    /// The last measured prompt over the window, when both are known: past
    /// 1 when the prompt is (a window shrunk under it). The bars' fills stop
    /// at full, never the share's text.
    pub fn context_ratio(&self) -> Option<f64> {
        let w = self.view.as_ref().map(|v| v.context_window).filter(|&w| w > 0)?;
        Some(self.context? as f64 / w as f64)
    }
}

/// `18.5k`, `1.41M`, `512`.
pub fn compact(n: u64) -> String {
    match n {
        0..1_000 => n.to_string(),
        1_000..100_000 => format!("{:.1}k", n as f64 / 1e3),
        100_000..1_000_000 => format!("{:.0}k", n as f64 / 1e3),
        1_000_000..10_000_000 => format!("{:.2}M", n as f64 / 1e6),
        _ => format!("{:.1}M", n as f64 / 1e6),
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use serde_json::json;
    use synaps_client::protocol::{DaemonFrame, decode_event, decode_frame};

    use super::*;

    fn attached(v: Value) -> Box<Attached> {
        match decode_frame(&v.to_string()).unwrap() {
            DaemonFrame::Attached(a) => a,
            other => panic!("{other:?}"),
        }
    }

    fn ev(v: Value) -> (SessionEvent, Arc<Value>) {
        (decode_event(&v).unwrap(), Arc::new(v))
    }

    #[test]
    fn attach_snapshot_feeds_view_tokens_cost_and_files() {
        let a = attached(json!({"type": "attached", "client": 2, "meta": {"id": "s", "cwd": "/w/r"},
            "view": {"model": "anthropic/claude-opus-4-1", "thinking_level": "low", "reasoning_level": "high", "context_window": 200000},
            "conversation": {"api_messages": [
                {"role": "assistant", "content": [{"type": "tool_use", "id": "t", "name": "edit", "input": {"path": "/w/r/a.rs", "old_string": "a", "new_string": "b\nc"}}]},
                {"role": "user", "content": [{"type": "tool_result", "tool_use_id": "t", "content": "ok"}]}],
                "cost": 1.25, "tokens": {"input": 10, "output": 20, "cache_read": 70, "cache_creation": 20}},
            "input_owner": 2}));
        let mut s = Stats::default();
        s.on_attached(&a);
        let v = s.view.clone().unwrap();
        assert_eq!((v.model.as_str(), v.effort.as_str(), v.context_window), ("anthropic/claude-opus-4-1", "high", 200000));
        assert_eq!(s.tokens, Some(Tokens { input: 10, output: 20, cache_read: 70, cache_creation: 20 }));
        assert_eq!(s.tokens.unwrap().cache_hit(), Some(0.7));
        assert_eq!(s.cost, Some(1.25));
        assert_eq!(s.context, None, "not measured: the gauge has nothing");
        assert_eq!(s.context_ratio(), None);
        assert_eq!(s.files.files()[0].path, "a.rs");
        assert_eq!(s.files.totals(), (2, 1));
    }

    #[test]
    fn an_older_daemon_without_view_or_tokens_shows_nothing() {
        let a = attached(json!({"type": "attached", "client": 2, "meta": {"id": "s"}, "conversation": {"api_messages": []}}));
        let mut s = Stats::default();
        s.on_attached(&a);
        assert_eq!((s.view.is_none(), s.tokens.is_none()), (true, true));
        assert_eq!(s.cost, None, "no tokens and a default 0.0: unknown, not $0.00");
        assert_eq!(Tokens::from_value(&json!({})), None);
        assert_eq!(Tokens::from_value(&json!({"foo": 1})), None);
        assert_eq!(Tokens::from_value(&json!("x")), None);
        assert_eq!(Tokens::default().cache_hit(), None);
    }

    /// A live event as the model hears it: the stats, then the pace.
    fn heard(s: &mut Stats, v: Value) {
        let (e, raw) = ev(v);
        s.on_session(&e, &raw);
        s.pace_event(&e, &raw, "", std::time::Instant::now());
    }

    fn usage(input: u64, read: u64, write: u64, model: &str) -> Value {
        json!({"ev": "stream", "event": {"kind": "session", "session": "usage", "input_tokens": input,
            "output_tokens": 5, "cache_read_input_tokens": read, "cache_creation_input_tokens": write, "model": model}})
    }

    /// A model call heard: its start, its output, `usages`, the turn's end.
    fn call(s: &mut Stats, usages: Vec<Value>) {
        heard(s, json!({"ev": "stream", "event": {"kind": "llm", "llm": "response_start"}}));
        heard(s, json!({"ev": "stream", "event": {"kind": "llm", "llm": "text", "text": "x"}}));
        for u in usages {
            heard(s, u);
        }
        heard(s, json!({"ev": "idle"}));
    }

    /// The gauge is the prompt of the last call whose own `Usage` it is
    /// (Shady #129 round 3): not another model's, nor one heard while no
    /// call streams.
    #[test]
    fn usage_drives_the_gauge_and_digests_the_totals() {
        let mut s = Stats { view: Some(RuntimeInfo { context_window: 200_000, ..Default::default() }), ..Default::default() };
        call(&mut s, vec![usage(1000, 90000, 9000, "m")]);
        assert_eq!(s.context, Some(100_000));
        assert_eq!(s.context_ratio(), Some(0.5));
        // A call on another model (a compaction model) does not move the gauge.
        s.view.as_mut().unwrap().model = "anthropic/claude-opus-4-1".into();
        call(&mut s, vec![usage(5, 0, 0, "anthropic/claude-haiku-4-5")]);
        assert_eq!(s.context, Some(100_000));
        // Nor one heard while no call streams (a worker's, under the session's model).
        heard(&mut s, usage(5, 0, 0, "anthropic/claude-opus-4-1"));
        assert_eq!(s.context, Some(100_000));
        // The session's model's call, with or without the provider prefix, does.
        call(&mut s, vec![usage(1000, 89000, 0, "claude-opus-4-1")]);
        assert_eq!(s.context, Some(90_000));
        assert_eq!(s.context_ratio(), Some(0.45));
        let (e, raw) = ev(json!({"ev": "conversation", "digest": {"messages_len": 4, "messages_hash": 1, "cost": 0.5,
            "tokens": {"input": 1, "output": 2, "cache_read": 3, "cache_creation": 4}}}));
        s.on_session(&e, &raw);
        assert_eq!(s.tokens.unwrap().output, 2);
        assert_eq!(s.cost, Some(0.5));
        let (e, raw) = ev(json!({"ev": "setting_changed", "applied": {"setting": "model", "ok": true,
            "view": {"model": "m2", "thinking_level": "off", "reasoning_level": "off", "context_window": 1000000}}}));
        s.on_session(&e, &raw);
        assert_eq!(s.view.as_ref().unwrap().model, "m2");
        assert_eq!(s.context_ratio(), Some(0.09));
        let (e, raw) = ev(json!({"ev": "cleared", "session_id": "x"}));
        s.on_session(&e, &raw);
        assert_eq!(s.context, None);
    }

    #[test]
    fn keep_warm_pings_are_not_the_conversations_cache() {
        let a = attached(json!({"type": "attached", "client": 2, "meta": {"id": "s"},
            "conversation": {"api_messages": [], "cost": 0.0,
                "tokens": {"input": 100, "output": 50, "cache_read": 900, "cache_creation": 100},
                "keepwarm_tokens": {"input": 0, "output": 10, "cache_read": 800, "cache_creation": 0}}}));
        let mut s = Stats::default();
        s.on_attached(&a);
        assert_eq!(s.tokens, Some(Tokens { input: 100, output: 40, cache_read: 100, cache_creation: 100 }));
        assert_eq!(s.tokens.unwrap().cache_hit(), Some(1.0 / 3.0));
        assert_eq!(s.cost, Some(0.0), "tokens known: a real zero");
        // A digest's keep-warm share comes off too (from the wire event).
        let (e, raw) = ev(json!({"ev": "conversation", "digest": {"messages_len": 2, "messages_hash": 1, "cost": 0.1,
            "tokens": {"input": 100, "output": 50, "cache_read": 1900, "cache_creation": 100},
            "keepwarm_tokens": {"input": 0, "output": 10, "cache_read": 1800, "cache_creation": 0}}}));
        assert_eq!(s.on_session(&e, &raw), CacheNews::Pinged, "a ping booked since the attach");
        assert_eq!(s.tokens.unwrap().cache_read, 100);
        assert_eq!(s.on_session(&e, &raw), CacheNews::Nothing, "nothing booked since");
        // Sent, never measured: billed its worst case, the tokens as they were
        // (Shady #100 R2.1).
        let (e, raw) = ev(json!({"ev": "conversation", "digest": {"messages_len": 2, "messages_hash": 1, "cost": 0.35,
            "tokens": {"input": 100, "output": 50, "cache_read": 1900, "cache_creation": 100}, "keepwarm_cost": 0.25,
            "keepwarm_tokens": {"input": 0, "output": 10, "cache_read": 1800, "cache_creation": 0}}}));
        assert_eq!(s.on_session(&e, &raw), CacheNews::Pinged, "billed, unmeasured");
        assert_eq!(s.on_session(&e, &raw), CacheNews::Nothing, "the same digest again");
        // An attach says the spend too: the same digest after it is no news.
        let mut again = attached(json!({"type": "attached", "client": 2, "meta": {"id": "s"},
            "conversation": {"api_messages": [], "cost": 0.35, "keepwarm_cost": 0.25,
                "tokens": {"input": 100, "output": 50, "cache_read": 1900, "cache_creation": 100},
                "keepwarm_tokens": {"input": 0, "output": 10, "cache_read": 1800, "cache_creation": 0}}}));
        assert_eq!(again.conversation.keepwarm_cost, 0.25);
        s.on_attached(&again);
        assert_eq!(s.on_session(&e, &raw), CacheNews::Nothing, "booked before the attach");
        again.conversation.keepwarm_cost = 0.;
        s.on_attached(&again);
        assert_eq!(s.on_session(&e, &raw), CacheNews::Pinged, "booked since");
        assert!(!s.detached);
        s.on_detached();
        assert!(s.detached);
        // A re-attach of the same session is live again.
        s.on_attached(&a);
        assert!(!s.detached);
    }

    /// COST is the daemon's whole spend for the session, keep-warm pings in
    /// it (`ConversationSnapshot::keepwarm_cost`: "already in `cost`"), on
    /// an attach and a digest alike; its tokens are the conversation's, the
    /// pings' taken off. Known: a positive cost, or any with tokens (a real
    /// zero); an older daemon's default `0.0` with no tokens is unknown
    /// (Shady #129 R6-E).
    #[test]
    fn cost_is_the_sessions_whole_spend_keep_warm_in_it() {
        let snap = |conv: Value| attached(json!({"type": "attached", "client": 2, "meta": {"id": "s"}, "conversation": conv}));
        let mut s = Stats::default();
        s.on_attached(&snap(json!({"api_messages": [], "cost": 0.35, "keepwarm_cost": 0.25,
            "tokens": {"input": 100, "output": 50, "cache_read": 1900, "cache_creation": 100},
            "keepwarm_tokens": {"input": 0, "output": 10, "cache_read": 1800, "cache_creation": 0}})));
        assert_eq!((s.cost, s.keepwarm_cost()), (Some(0.35), Some(0.25)), "the attach: the whole spend, the pings' in it");
        assert_eq!(s.tokens, Some(Tokens { input: 100, output: 40, cache_read: 100, cache_creation: 100 }), "the pings' tokens off");
        let (e, raw) = ev(json!({"ev": "conversation", "digest": {"messages_len": 2, "messages_hash": 1, "cost": 0.5,
            "tokens": {"input": 200, "output": 50, "cache_read": 1900, "cache_creation": 100}, "keepwarm_cost": 0.3,
            "keepwarm_tokens": {"input": 0, "output": 10, "cache_read": 1800, "cache_creation": 0}}}));
        s.on_session(&e, &raw);
        assert_eq!((s.cost, s.keepwarm_cost()), (Some(0.5), Some(0.3)), "a digest: the same");
        let mut s = Stats::default();
        s.on_attached(&snap(json!({"api_messages": [], "cost": 0.5})));
        assert_eq!((s.cost, s.tokens, s.keepwarm_cost()), (Some(0.5), None, None), "a positive cost, no tokens: known");
        s.on_attached(&snap(
            json!({"api_messages": [], "cost": 0.0, "tokens": {"input": 0, "output": 0, "cache_read": 0, "cache_creation": 0}}),
        ));
        assert_eq!(s.cost, Some(0.0), "a zero with tokens: a real zero");
        s.on_attached(&snap(json!({"api_messages": []})));
        assert_eq!((s.cost, s.keepwarm_cost()), (None, None), "an older daemon's defaults: unknown");
        s.on_attached(&snap(
            json!({"api_messages": [], "cost": 0.1, "tokens": {"input": 100, "output": 50, "cache_read": 900, "cache_creation": 0},
            "keepwarm_tokens": {"input": 0, "output": 0, "cache_read": 0, "cache_creation": 0}}),
        ));
        assert_eq!((s.cost, s.keepwarm_cost()), (Some(0.1), None), "pings that cost nothing: no word of them");
    }

    /// `RuntimeView` has carried `bash_max_timeout` since 2026-09
    /// (SynapsCLI `session/view.rs:30`); THIS SESSION's row reads it.
    #[test]
    fn runtime_view_reads_bash_max_timeout() {
        let view = |max: u64| RuntimeInfo::from_value(&json!({"model": "m", "bash_timeout": 120, "bash_max_timeout": max}));
        assert_ne!(view(600), view(300), "two views that differ only in it differ");
        assert!(RuntimeInfo::from_value(&json!({"bash_max_timeout": 600})).is_some(), "a view of it alone is a view");
        assert_ne!(view(300), RuntimeInfo::from_value(&json!({"model": "m", "bash_timeout": 120})), "an older view, without it");
    }

    /// The system prompt's size is the daemon's: its `prompt_inspection`
    /// (a JSON string) `token_estimate`, else its text ÷ 4; the breakdown's
    /// first row, made once for what it is made of.
    #[test]
    fn the_system_prompt_is_the_daemons_estimate() {
        let insp = RuntimeInfo::from_value(&json!({"model": "m", "system_prompt": "x".repeat(4001),
            "prompt_inspection": "{\"generation\": 3, \"token_estimate\": 9000}"}))
        .unwrap();
        assert_eq!((insp.prompt_tokens, insp.system_prompt.as_deref().map(str::len)), (Some(9000), Some(4001)));
        let text = RuntimeInfo::from_value(&json!({"model": "m", "system_prompt": "x".repeat(4001)})).unwrap();
        assert_eq!(text.prompt_tokens, None);
        let mut s = Stats { view: Some(text), context: Some(50_000), ..Stats::default() };
        let b = s.breakdown();
        assert_eq!((b.rows[0].part, b.rows[0].tokens, b.system_known), (crate::contents::Part::System, 1001, true));
        assert!(std::sync::Arc::ptr_eq(&b, &s.breakdown()), "kept while nothing it is made of changed");
        s.view = Some(insp);
        assert_eq!(s.breakdown().rows[0].tokens, 9000, "made again for a new system prompt");
    }

    #[test]
    fn compact_numbers() {
        assert_eq!(compact(512), "512");
        assert_eq!(compact(18_500), "18.5k");
        assert_eq!(compact(250_000), "250k");
        assert_eq!(compact(1_850), "1.9k");
        assert_eq!(compact(1_410_000), "1.41M");
        assert_eq!(compact(25_000_000), "25.0M");
    }
}
