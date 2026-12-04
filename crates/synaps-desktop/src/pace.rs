//! The output's pace, for the right panel's LIVE section
//! ([`crate::rail_stats`]): tokens a second while a model call streams,
//! the turn's time to its first token, and each turn's tokens. A number
//! is exact only when every input to it is of the same call or turn and
//! was seen whole; else it is unknown (`None`), never borrowed.
//!
//! - **A call** is one model response: from its start (`ResponseStart`)
//!   to the next response's start, a tool's event, or the turn's end.
//! - **No `ResponseStart` heard, no call's numbers.** The Gemini and cloud
//!   transports send none: output with no call open opens one, but where
//!   one request ends and the next starts can't be seen (a steering
//!   continuation, a rejected `context_checkpoint` batch, a silent
//!   response send no event between). Such a call is *unbounded*: its
//!   output the estimate, its `Usage` none of its own (any of its requests'
//!   or none), its rate, prompt and calibration none, and its turn's count
//!   of calls unknown. While it streams, the live rate is the turn's
//!   stream's (over requests and the gaps between them), not a call's. A
//!   call heard from its middle (an attach's replay, or a lagged stream,
//!   lost its start) has no `Usage` of its own either.
//! - **While a call streams** the rate is an estimate: the streamed text,
//!   thinking and tool input in bytes, [`BYTES_PER_TOKEN`] to a token,
//!   over the last [`WINDOW`] in [`SLOT`] buckets, from the call's first
//!   delta heard live. Each call's `Usage` calibrates the next calls'
//!   estimates (the real output tokens against the estimate, averaged),
//!   and the call's own rate becomes the real one: its `output_tokens` over
//!   its stream's time (its first output to its `Usage`, on the daemon's
//!   clock where both have its time).
//! - **Whose a `Usage` is**, told by the wire alone, never by a pause. One
//!   naming another model is another call's (a worker's, a compaction's);
//!   one heard while no call is open is too (a worker's under the session's
//!   model, in a tool's run). One heard while a call is open is *held* as
//!   its own, and is its own when the call ends with it alone: at the next
//!   response's start, a tool's event or a worker's start, the turn's end
//!   (the Anthropic and OpenAI transports send at most one `Usage` a
//!   request, after its output, before any of those). A call that hears a
//!   second, or output after one, can't tell its own from another's (a
//!   worker's, unnamed or under the session's model): it is *ambiguous*,
//!   counted once, its output the estimate, its rate, prompt and
//!   calibration none. Nothing held is shown, or measures the prompt
//!   ([`Pace::confirmed`]), before its call ends.
//! - **A call cut short** (an abort, a provider's failure, a retry's
//!   reset, the session's end) is never exact either: a `Usage` it heard
//!   may be the engine's residual one (`emit_residual_usage`: a stream
//!   that died before its last event bills what its start said, the
//!   prompt's tokens and the output's placeholder, 0 or 1). Its own, but
//!   not its output's total: counted, its output the estimate, its rate,
//!   prompt and calibration none, as an ambiguous call's.
//! - **A `Usage` under what streamed** may not be its call's total
//!   either: a stream whose body ends cleanly before its last event (no
//!   failure, no cancel) ends whole to the daemon, and bills the residual
//!   placeholder all the same. One whose output is under [`CALIB`]'s floor
//!   of the streamed estimate (more than [`MAX_BYTES_PER_TOKEN`] streamed
//!   bytes a token) makes its call inexact. A conservative threshold, not
//!   a tokenizer's law: valid output can run denser (a long identifier, a
//!   run of spaces), and is downgraded too. Only ever a downgrade: a small
//!   whole response (`1` after `OK`) stays exact.
//! - **A response begun is a call.** One that opened (`ResponseStart`) and
//!   ended with no output and no `Usage` (cancelled or failed before its
//!   first event, an empty reply) is a call without its `Usage`, never no
//!   call: the turn's numbers are not complete without it.
//! - **A turn** runs from `TurnStarted` to `Idle` (or an abort, an end):
//!   its time to first token, the responses it began (each told at its
//!   `ResponseStart`, the open one with them), its ended calls' `Usage`
//!   summed, and its average rate ([`Turn::avg`]). It is *whole* when
//!   its start was heard live and every event of it since: else its
//!   numbers are unknown. Never from a replay: a round's checkpoint drops
//!   the replay's output and keeps the turn's start, so nothing in a
//!   replay proves it holds the turn's first output or every response.
//!   Nor across a lagged stream (the daemon dropped events of it), nor a
//!   change of model (another transport: one that sends no
//!   `ResponseStart`). A call that ends without its `Usage`, ambiguous,
//!   cut short or under what streamed is counted, its output only
//!   estimated; an unbounded one leaves the turn's count of calls unknown.
//!   Nothing measured is no zero: a turn no call of which said its `Usage`
//!   has no tokens of its own ([`crate::rail_stats::Shown`]).
//! - **An attach** ([`Pace::on_attached`]) keeps nothing of a turn or a
//!   call: what was running may have ended, or another may run, unseen. It
//!   reads the snapshot's replay (the turn's events since its last round,
//!   and its `TurnStarted` and `Usage`) on the daemon's clock: a call whose
//!   start and first output are in it is seen whole; the turn is not.
//!   Only the calibration is kept, for the same session.
//! - Nothing here is per frame: a delta is a bucket's add. [`Pace::rev`]
//!   moves on what the section shows that is not the live rate.
//! - **The rate held** ([`Pace::held`]): the live rate as last read at
//!   its instant (an event's, or the section's), its call's real rate
//!   once its `Usage` times it; the dial's needle holds it [`HOLD`] after
//!   it goes still in a turn. Nothing held carries into the next turn, or
//!   across an attach. Thinking and a tool call's input stream as output:
//!   their deltas keep a call live, as text's.
//! - **Its instant** ([`Pace::at`]): what the section shows that moves on
//!   time alone (the stream gone still, its live rate) is read at one
//!   instant, a live event's or the one the section took
//!   ([`Pace::settle`]), never at the wall clock: the app's place for the
//!   section and its draw read the same one.

use std::time::{Duration, Instant};

use serde_json::Value;
use synaps_client::Attached;
use synaps_client::protocol::{AgentEvent, LlmEvent, SessionEvent, SessionStreamEvent, StreamEvent};

/// The live rate's window.
pub(crate) const WINDOW: Duration = Duration::from_secs(2);
/// A call streams while its last output is under this old: past it the
/// rate stands still (and the section's tick stops) until output again.
/// The tick's, never whose a `Usage` is.
pub(crate) const STALE: Duration = Duration::from_millis(750);
/// The stream gone still in a turn (a tool's run, the next call's wait, a
/// pause), the dial's needle holds the last live rate this long from the
/// last instant it read it live ([`Pace::held`]); then idle revs.
pub(crate) const HOLD: Duration = Duration::from_secs(2);
/// Its buckets.
pub(crate) const SLOT: Duration = Duration::from_millis(250);
const SLOTS: usize = 8;
/// Streamed bytes to a token before any `Usage` calibrates it: the
/// daemon's own `token_estimate` (its prompt's bytes / 4).
pub(crate) const BYTES_PER_TOKEN: f64 = 4.0;
/// A stream shorter than this has no rate (one burst).
const MIN_STREAM: f64 = 0.05;
/// A call's live rate waits for this much of its stream (its first
/// deltas are a burst, not a pace).
pub(crate) const MIN_SPAN: Duration = Duration::from_millis(500);
/// The calibration's bounds (real over estimated tokens).
const CALIB: (f64, f64) = (0.25, 4.0);
/// The most streamed bytes a billed output token is taken to stand for:
/// the calibration's floor, a quarter of the estimate. A conservative
/// threshold, not a tokenizer's bound: most text and code run 3 to 5 bytes
/// a token, but a long identifier or a run of spaces can be one token of
/// 30 or 40. A `Usage` billing fewer tokens than its call's bytes over
/// this is not taken as the call's total (a whole dense response is
/// downgraded with the residual it can't be told from).
pub(crate) const MAX_BYTES_PER_TOKEN: f64 = BYTES_PER_TOKEN / CALIB.0;

/// When something happened: on this desk's clock (an event heard live),
/// and on the daemon's (its envelope's `ts`, when it sent one). A replayed
/// event has only the daemon's.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Stamp {
    at: Option<Instant>,
    ts: Option<f64>,
}

impl Stamp {
    pub(crate) fn new(at: Option<Instant>, ts: &str) -> Self {
        let ts = (!ts.is_empty())
            .then(|| chrono::DateTime::parse_from_rfc3339(ts).ok())
            .flatten()
            .map(|t| t.timestamp() as f64 + f64::from(t.timestamp_subsec_nanos()) / 1e9);
        Stamp { at, ts }
    }

    /// Seconds from this to `later` on a clock both have: the daemon's,
    /// else this desk's; `None` when they have none in common.
    pub(crate) fn secs_to(self, later: Stamp) -> Option<f64> {
        match (self.ts, later.ts, self.at, later.at) {
            (Some(a), Some(b), _, _) => Some((b - a).max(0.)),
            (_, _, Some(a), Some(b)) => Some(b.saturating_duration_since(a).as_secs_f64()),
            _ => None,
        }
    }
}

/// A model call's tokens, as its `Usage` said.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Used {
    pub input: u64,
    pub output: u64,
    pub cache_read: u64,
    pub cache_write: u64,
}

impl Used {
    fn of(e: &Value) -> Self {
        let n = |k: &str| e.get(k).and_then(Value::as_u64).unwrap_or(0);
        Used {
            input: n("input_tokens"),
            output: n("output_tokens"),
            cache_read: n("cache_read_input_tokens"),
            cache_write: n("cache_creation_input_tokens"),
        }
    }

    fn add(&mut self, o: Used) {
        self.input += o.input;
        self.output += o.output;
        self.cache_read += o.cache_read;
        self.cache_write += o.cache_write;
    }
}

/// One turn: from its start to its end.
#[derive(Clone, Debug)]
pub struct Turn {
    /// Its start, heard live (`None`: not heard, or from a replay).
    started: Option<Stamp>,
    /// Its first output came (or can no longer be told).
    first_seen: bool,
    /// Seconds from its start to its first output.
    pub ttft: Option<f64>,
    /// Its calls' `Usage`, summed.
    pub used: Used,
    /// The responses it began: each `ResponseStart` heard, the open one's
    /// with them.
    pub begun: u32,
    /// Its calls that said their `Usage`.
    pub calls: u32,
    /// Its calls that ended without their `Usage` (an abort, a retry), and
    /// their output, estimated and calibrated.
    pub unreported: u32,
    unreported_est: f64,
    /// A call of it was unbounded (no `ResponseStart`): how many requests
    /// it made can't be told.
    pub unbounded: bool,
    /// Heard live from its start, every event of it since, every call of
    /// it told apart: its numbers are its own and complete.
    pub whole: bool,
    /// Output tokens and stream seconds of its timed calls, and how many
    /// had output but no stream time (their start unseen, or no clock in
    /// common).
    streamed: u64,
    stream_secs: f64,
    untimed: u32,
}

impl Turn {
    fn new(started: Option<Stamp>) -> Self {
        Turn {
            started,
            first_seen: false,
            ttft: None,
            used: Used::default(),
            begun: 0,
            calls: 0,
            unreported: 0,
            unreported_est: 0.,
            unbounded: false,
            whole: started.is_some(),
            streamed: 0,
            stream_secs: 0.,
            untimed: 0,
        }
    }

    /// Not whole from now: what came may not all have been heard (a lagged
    /// stream, a change of model, a replay's lost round). Nothing of it is
    /// timed or waited for.
    fn spoil(&mut self) {
        self.whole = false;
        self.first_seen = true;
    }

    /// Its average output rate: its ended calls' output over their stream
    /// time (each call's first output to its `Usage`), summed. Each call
    /// that ended with its own `Usage` adds both, however short it ran (a
    /// burst under the hero's 50 ms adds its tokens and its time); one
    /// that reported no output adds neither, and is no unknown. None when
    /// the turn is not whole, a call ended without its own `Usage` (its
    /// output unknown: silent, cut short, ambiguous, unbounded), one had
    /// output but no stream time (none streamed, or no clock in common),
    /// or its calls streamed under [`MIN_STREAM`] in all.
    pub fn avg(&self) -> Option<f64> {
        (self.whole && self.unreported == 0 && self.untimed == 0 && self.stream_secs >= MIN_STREAM && self.streamed > 0)
            .then(|| self.streamed as f64 / self.stream_secs)
    }

    /// The output of its calls that ended without their `Usage`, estimated.
    pub fn unreported_out(&self) -> u64 {
        self.unreported_est.round() as u64
    }

    /// Its calls that ended, with their `Usage` or without.
    pub fn ended(&self) -> u32 {
        self.calls + self.unreported
    }

    /// Its start, heard live, on this desk's clock (the dial's self-test).
    pub fn started_at(&self) -> Option<Instant> {
        self.started.and_then(|s| s.at)
    }
}

/// The call open now.
#[derive(Clone, Copy, Debug)]
struct Call {
    /// Its first output (`None`: none yet).
    first: Option<Stamp>,
    /// Estimated tokens so far (calibrated as they came), and the bytes
    /// they were estimated from.
    est: f64,
    bytes: u64,
    /// Seen from its start.
    whole: bool,
    /// The one `Usage` heard while it is open: its own if it ends so.
    held: Option<(Used, Stamp)>,
    /// It heard a second `Usage`, or output after one (its own can't be
    /// told apart), or it was cut short with one (that one may be the
    /// residual): it ends with none.
    inexact: bool,
    /// Opened by its output, no `ResponseStart` (and not an attach's lost
    /// middle): requests may have started inside it unseen.
    unbounded: bool,
    /// Opened by its `ResponseStart`, heard: the only call a `Usage` is
    /// told the own of.
    started: bool,
}

/// The last call that ended: its real rate, or none to be had.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Latest {
    /// No call has ended since the attach.
    #[default]
    None,
    Timed(f64),
    /// It ended untimed: seen from its middle, a burst, without its
    /// `Usage`.
    Untimed,
    /// It was unbounded: no call's rate to be had.
    Unbounded,
}

#[derive(Clone, Debug, Default)]
pub struct Pace {
    turn: Option<Turn>,
    last: Option<Turn>,
    call: Option<Call>,
    pub latest: Latest,
    /// Estimated tokens per bucket, `head` the newest bucket's index.
    ring: [f32; SLOTS],
    head: u64,
    epoch: Option<Instant>,
    /// The streaming run's start (live deltas no more than [`WINDOW`] apart).
    since: Option<Instant>,
    last_delta: Option<Instant>,
    /// The instant the section reads it at ([`Pace::at`]).
    at: Option<Instant>,
    /// The live rate as last read ([`Pace::read`]), and the instant: the
    /// dial's needle holds it [`HOLD`] from then ([`Pace::held`]).
    held: Option<(f64, Instant)>,
    /// Real over estimated output tokens (0: no call has said yet).
    calib: f64,
    /// The next output may be a call's middle (an attach's replay lost the
    /// turn's start), until a boundary is seen.
    lost: bool,
    /// Reading an attach's replay.
    replaying: bool,
    /// Moves when what the section shows changes, but the live rate.
    pub rev: u64,
    /// The last call that ended with its own `Usage`: its tokens (its
    /// prompt's measure), and a count that moves with each.
    pub confirmed: Option<Used>,
    pub confirmed_rev: u64,
    /// Moves with each call opened.
    pub opened: u64,
}

/// Whether a `Usage`'s output is taken as its call's total: no fewer
/// tokens than the call's streamed bytes over [`MAX_BYTES_PER_TOKEN`] (a
/// conservative threshold: a dense valid response fails it too).
fn plausible(output: u64, bytes: u64) -> bool {
    output as f64 * MAX_BYTES_PER_TOKEN >= bytes as f64
}

/// Whether a `Usage` may be the session's own call's: not when it names
/// another model than the session's.
fn own(e: &Value, model: Option<&str>) -> bool {
    match (e["model"].as_str().filter(|m| !m.is_empty()), model.filter(|m| !m.is_empty())) {
        (Some(m), Some(s)) => crate::stats::same_model(m, s),
        _ => true,
    }
}

impl Pace {
    /// A live session event (never a replay), heard at `now`; `ts` is its
    /// envelope's, `model` the session's.
    pub fn on_event(&mut self, ev: &SessionEvent, raw: &Value, ts: &str, now: Instant, model: Option<&str>) {
        self.settle(now);
        self.event(ev, raw, Stamp::new(Some(now), ts), Some(now), model);
        self.read();
    }

    /// A (re-)attach: nothing of a turn or a call carries over; the
    /// replay, on the daemon's clock, says what it can. `same`: the same
    /// session (its calibration kept).
    pub fn on_attached(&mut self, a: &Attached, same: bool, model: Option<&str>) {
        let calib = if same { self.calib } else { 0. };
        *self = Pace { calib, rev: self.rev + 1, opened: self.opened, confirmed_rev: self.confirmed_rev, ..Pace::default() };
        let starts = a.replay.first().is_some_and(|e| e.event["ev"] == "turn_started");
        self.lost = !starts && (a.streaming || !a.replay.is_empty());
        self.replaying = true;
        for env in &a.replay {
            if let Ok(ev) = env.decode() {
                self.event(&ev, &env.event, Stamp::new(None, &env.ts), None, model);
            }
        }
        self.replaying = false;
        if a.streaming {
            self.turn.get_or_insert_with(|| Turn::new(None));
        } else {
            self.finish();
        }
    }

    fn event(&mut self, ev: &SessionEvent, raw: &Value, at: Stamp, now: Option<Instant>, model: Option<&str>) {
        match ev {
            // A replay's start proves nothing of what came after it: a
            // round's checkpoint dropped that round's output from it.
            SessionEvent::TurnStarted { .. } => {
                self.finish();
                self.turn = Some(Turn::new((!self.replaying).then_some(at)));
                self.lost = false;
                self.rev += 1;
            }
            SessionEvent::Stream { event: StreamEvent::Llm(l) } => match l {
                LlmEvent::Text { text } | LlmEvent::Thinking { text } => self.delta(text.len(), at, now),
                LlmEvent::ToolUseDelta { delta, .. } => self.delta(delta.len(), at, now),
                LlmEvent::ToolUseStart { tool_name, .. } => self.delta(tool_name.len(), at, now),
                LlmEvent::ToolUse { .. } => self.delta(0, at, now),
                // A new response: the last one ended (with its `Usage` or
                // not), this one opens.
                LlmEvent::ResponseStart => {
                    self.close();
                    self.open(true);
                }
                // A retry: the attempt was cut short.
                LlmEvent::ResponseReset => self.cut(),
                // Tools run once the response is whole.
                LlmEvent::ToolQueued { .. }
                | LlmEvent::ToolStarted { .. }
                | LlmEvent::ToolResult { .. }
                | LlmEvent::ToolResultDelta { .. } => self.close(),
                _ => {}
            },
            // So does a worker's start (only the subagent tools send it): a
            // tool that leads its lane sends nothing before its result, and
            // its worker's `Usage`, under the session's own model, may come
            // first.
            SessionEvent::Stream { event: StreamEvent::Agent(AgentEvent::SubagentStart { .. }) } => self.close(),
            SessionEvent::Stream { event: StreamEvent::Session(SessionStreamEvent::Usage { .. }) } => {
                self.usage(Used::of(&raw["event"]), at, own(&raw["event"], model));
            }
            // The provider failed: the turn ends after it.
            SessionEvent::Stream { event: StreamEvent::Session(SessionStreamEvent::Error { .. }) } => self.cut(),
            SessionEvent::Aborted { .. } | SessionEvent::Ended { .. } => {
                self.cut();
                self.finish();
            }
            SessionEvent::Idle => self.finish(),
            // The daemon dropped events of this stream and carried on.
            SessionEvent::SystemNotice { text } if synaps_client::protocol::stream_lagged(text) => self.gap(),
            _ => {}
        }
    }

    /// Events were dropped here: a call's output or `Usage`, a whole
    /// response, a turn's end or start. The open call will end without its
    /// `Usage` (its own may be gone, or the next response's heard as it);
    /// with none open, the next output may be a call's middle; the turn is
    /// not whole; the last call may have ended unheard.
    fn gap(&mut self) {
        match self.call.as_mut() {
            Some(c) => {
                c.held = None;
                c.inexact = true;
            }
            None => self.lost = true,
        }
        if let Some(t) = self.turn.as_mut() {
            t.spoil();
        }
        self.latest = Latest::Untimed;
        self.rev += 1;
    }

    /// The session's model changed: maybe its transport, to one that sends
    /// no `ResponseStart` (a request of it may be unseen). The last call is
    /// not known to be the last; the turn running is not whole.
    pub fn model_changed(&mut self) {
        if let Some(t) = self.turn.as_mut() {
            t.spoil();
        }
        self.latest = Latest::None;
        self.rev += 1;
    }

    /// A call opens (a turn with it, if none was seen to start: one running
    /// at the attach): by its `ResponseStart` (`started`: the turn began a
    /// response, told now), or its output (with none lost before it, an
    /// unbounded call: the turn's responses can't be counted from now).
    fn open(&mut self, started: bool) {
        let whole = !self.lost;
        let t = self.turn.get_or_insert_with(|| Turn::new(None));
        if started {
            t.begun += 1;
        }
        t.unbounded |= whole && !started;
        self.rev += 1;
        self.call = Some(Call { first: None, est: 0., bytes: 0, whole, held: None, inexact: false, unbounded: whole && !started, started });
        self.opened += 1;
    }

    fn delta(&mut self, bytes: usize, at: Stamp, now: Option<Instant>) {
        if self.call.is_none() {
            self.open(false);
        }
        let k = self.k();
        let c = self.call.as_mut().expect("a call");
        if c.held.take().is_some() {
            // Output after a `Usage`, and no new response: that `Usage`
            // was not this one's end, nor can its own be told from it.
            c.inexact = true;
        }
        let tok = bytes as f64 / BYTES_PER_TOKEN;
        c.est += tok * k;
        c.bytes += bytes as u64;
        if c.first.is_none() {
            c.first = Some(at);
            // A call's rate is its own: the window starts again (the
            // wait before it, a tool's run, is not its output's pace).
            self.ring = [0.; SLOTS];
            self.since = None;
            let t = self.turn.as_mut().expect("a turn");
            if !t.first_seen {
                t.first_seen = true;
                t.ttft = if t.whole { t.started.and_then(|s| s.secs_to(at)) } else { None };
            }
            self.rev += 1;
        }
        // The live window, on this desk's clock: never a replay's.
        let Some(now) = now else { return };
        if self.since.is_none() || self.last_delta.is_some_and(|l| now.saturating_duration_since(l) > WINDOW) {
            self.since = Some(now);
        }
        self.last_delta = Some(now);
        self.add(now, tok as f32);
    }

    /// A `Usage`: held by the open call, if it may be its (a second makes
    /// the call ambiguous); else another call's (a replay's with no call: a
    /// dropped round's, or another's: the turn can't be told whole).
    fn usage(&mut self, used: Used, at: Stamp, own: bool) {
        if !own {
            return;
        }
        match self.call.as_mut() {
            Some(c) if c.held.is_some() || c.inexact => {
                c.held = None;
                c.inexact = true;
            }
            Some(c) => c.held = Some((used, at)),
            None if self.replaying => {
                self.turn.get_or_insert_with(|| Turn::new(None)).spoil();
                self.rev += 1;
            }
            None => {}
        }
    }

    /// The open call was cut short: a `Usage` it holds may be the
    /// engine's residual one, its output a placeholder. It ends with none.
    fn cut(&mut self) {
        if let Some(c) = self.call.as_mut()
            && c.held.take().is_some()
        {
            c.inexact = true;
        }
        self.close();
    }

    /// The open call ended: with its own `Usage`, or without one.
    fn close(&mut self) {
        self.lost = false;
        if let Some(c) = self.call.take() {
            self.end(c);
        }
    }

    fn end(&mut self, c: Call) {
        self.rev += 1;
        let Some(t) = self.turn.as_mut() else { return };
        // An inexact call holds none; one whose start wasn't heard
        // (unbounded, or from its middle) has none of its own; one under
        // what streamed is not its total. A response begun that said
        // nothing (no output, no `Usage`) is a call all the same.
        let Some((used, at)) = c.held.filter(|(u, _)| c.started && plausible(u.output, c.bytes)) else {
            t.unreported += 1;
            t.unreported_est += c.est;
            self.latest = if c.unbounded { Latest::Unbounded } else { Latest::Untimed };
            return;
        };
        t.used.add(used);
        t.calls += 1;
        self.confirmed = Some(used);
        self.confirmed_rev += 1;
        let secs = c.whole.then(|| c.first.and_then(|f| f.secs_to(at))).flatten();
        self.latest = match secs {
            Some(s) if used.output > 0 => {
                t.streamed += used.output;
                t.stream_secs += s;
                if s >= MIN_STREAM { Latest::Timed(used.output as f64 / s) } else { Latest::Untimed }
            }
            _ => {
                t.untimed += u32::from(used.output > 0);
                Latest::Untimed
            }
        };
        // The rate held is its real one now, as the odometer's (the
        // hold's clock runs on).
        if let (Latest::Timed(r), Some((_, at))) = (self.latest, self.held) {
            self.held = Some((r, at));
        }
        // Calibrated by a call seen whole only (its estimate is its own).
        let raw = c.bytes as f64 / BYTES_PER_TOKEN;
        if c.whole && raw >= 8. && used.output > 0 {
            let r = (used.output as f64 / raw).clamp(CALIB.0, CALIB.1);
            self.calib = if self.calib == 0. { r } else { 0.5 * self.calib + 0.5 * r };
        }
    }

    fn finish(&mut self) {
        self.close();
        // The engine off: nothing held into the next turn.
        self.held = None;
        if let Some(t) = self.turn.take() {
            self.last = Some(t);
            self.rev += 1;
        }
    }

    fn slot(&mut self, now: Instant) -> u64 {
        let e = *self.epoch.get_or_insert(now);
        (now.saturating_duration_since(e).as_nanos() / SLOT.as_nanos()) as u64
    }

    fn add(&mut self, now: Instant, tok: f32) {
        let k = self.slot(now);
        if k > self.head {
            for i in (self.head + 1)..=k.min(self.head + SLOTS as u64) {
                self.ring[(i % SLOTS as u64) as usize] = 0.;
            }
            if k > self.head + SLOTS as u64 {
                self.ring = [0.; SLOTS];
            }
            self.head = k;
        }
        if k + (SLOTS as u64) > self.head {
            self.ring[(k % SLOTS as u64) as usize] += tok;
        }
    }

    /// The calibration (1 until a call has said its `Usage`).
    fn k(&self) -> f64 {
        if self.calib == 0. { 1. } else { self.calib }
    }

    /// The instant the section reads what moves on time alone at: the last
    /// live event's, or a later one it took ([`Pace::settle`]). None since
    /// an attach, until a live event: nothing then moves on time (no
    /// live output), whatever the instant.
    pub fn at(&self) -> Option<Instant> {
        self.at
    }

    /// The section takes `now` as its instant (never back).
    pub fn settle(&mut self, now: Instant) {
        self.at = Some(self.at.map_or(now, |at| at.max(now)));
        self.read();
    }

    /// The live rate at its instant, if a call streams with one: the rate
    /// the needle holds once it goes still.
    fn read(&mut self) {
        if let Some(at) = self.at
            && let Some(r) = self.rate(at)
        {
            self.held = Some((r, at));
        }
    }

    /// [`Pace::live`] at [`Pace::at`].
    pub fn live_at(&self) -> bool {
        self.at.is_some_and(|at| self.live(at))
    }

    /// A call streams: it has output, its last heard live under [`STALE`] old.
    pub fn streaming(&self, now: Instant) -> bool {
        self.call.is_some_and(|c| c.first.is_some()) && self.last_delta.is_some_and(|l| now.saturating_duration_since(l) < STALE)
    }

    /// The live rate while a call streams: estimated tokens a second over
    /// the last [`WINDOW`] of its live output, calibrated; none in its
    /// first [`MIN_SPAN`].
    pub fn rate(&self, now: Instant) -> Option<f64> {
        if !self.streaming(now) {
            return None;
        }
        let (e, since) = (self.epoch?, self.since?);
        if now.saturating_duration_since(since) < MIN_SPAN {
            return None;
        }
        let k = (now.saturating_duration_since(e).as_nanos() / SLOT.as_nanos()) as u64;
        let lo = k.saturating_sub(SLOTS as u64 - 1);
        let sum: f64 = (lo..=k.min(self.head))
            .filter(|i| *i + SLOTS as u64 > self.head)
            .map(|i| f64::from(self.ring[(i % SLOTS as u64) as usize]))
            .sum();
        let from = e + SLOT * lo as u32;
        let span = now.saturating_duration_since(since.max(from));
        Some(sum * self.k() / span.max(SLOT).as_secs_f64())
    }

    /// While the live rate reads ([`Pace::rate`]): the latest whole
    /// [`SLOT`]'s rate off it (tok/s, calibrated): the dial's flutter, the
    /// real spread of the output. None before a whole slot of live output.
    pub fn spread(&self, now: Instant) -> Option<f64> {
        let rate = self.rate(now)?;
        let (e, since) = (self.epoch?, self.since?);
        let k = (now.saturating_duration_since(e).as_nanos() / SLOT.as_nanos()) as u64;
        let i = k.checked_sub(1)?;
        if e + SLOT * (i as u32) < since {
            return None;
        }
        let tok = if i <= self.head && i + SLOTS as u64 > self.head { f64::from(self.ring[(i % SLOTS as u64) as usize]) } else { 0. };
        Some(tok * self.k() / SLOT.as_secs_f64() - rate)
    }

    /// The section's numbers move without an event: the rate, while a
    /// call streams. Nothing else ticks (a turn waiting for its first
    /// output says so and waits still: it may wait minutes).
    pub fn live(&self, now: Instant) -> bool {
        self.streaming(now)
    }

    /// The live rate last read (its call's real rate, once said), held
    /// at `now`: under [`HOLD`] after the instant it was read.
    pub fn held(&self, now: Instant) -> Option<f64> {
        self.held.filter(|(_, at)| now < *at + HOLD).map(|(r, _)| r)
    }

    /// When the hold ends, if the needle holds at [`Pace::at`] (a turn
    /// running, no call streaming): the section's one draw then.
    pub fn hold_end(&self) -> Option<Instant> {
        let end = self.held?.1 + HOLD;
        let at = self.at?;
        (self.running() && at < end && !self.streaming(at)).then_some(end)
    }

    /// A turn seen to start waits for its first output.
    pub fn waiting(&self) -> bool {
        self.turn.as_ref().is_some_and(|t| !t.first_seen && t.started.is_some())
    }

    /// The turn running, else the last one.
    pub fn turn(&self) -> Option<&Turn> {
        self.turn.as_ref().or(self.last.as_ref())
    }

    /// A turn is running.
    pub fn running(&self) -> bool {
        self.turn.is_some()
    }

    /// The open call's output so far, estimated and calibrated.
    pub fn call_out(&self) -> Option<u64> {
        self.call.map(|c| c.est.round() as u64)
    }

    /// A call is open.
    pub fn call_open(&self) -> bool {
        self.call.is_some()
    }

    /// The open call is unbounded: its live rate is the stream's, not a
    /// call's.
    pub fn call_unbounded(&self) -> bool {
        self.call.is_some_and(|c| c.unbounded)
    }

    /// The last turn that ended.
    #[cfg(test)]
    pub fn last_turn(&self) -> Option<&Turn> {
        self.last.as_ref()
    }
}

#[cfg(test)]
#[path = "pace_model_tests.rs"]
mod model_tests;

#[cfg(test)]
mod tests {
    use serde_json::json;
    use synaps_client::protocol::decode_event;

    use super::*;

    fn ev(v: Value) -> (SessionEvent, Value) {
        (decode_event(&v).unwrap(), v)
    }

    fn feed(p: &mut Pace, v: Value, ts: &str, at: Instant) {
        let (e, raw) = ev(v);
        p.on_event(&e, &raw, ts, at, None);
    }

    fn text(n: usize) -> Value {
        json!({"ev": "stream", "event": {"kind": "llm", "llm": "text", "text": "x".repeat(n)}})
    }

    fn usage(out: u64) -> Value {
        json!({"ev": "stream", "event": {"kind": "session", "session": "usage", "input_tokens": 10, "output_tokens": out,
            "cache_read_input_tokens": 900, "cache_creation_input_tokens": 90}})
    }

    fn started() -> Value {
        json!({"ev": "turn_started", "turn_baseline": 0, "trigger": "user"})
    }

    /// A new response: the last one ended.
    fn response_start() -> Value {
        json!({"ev": "stream", "event": {"kind": "llm", "llm": "response_start"}})
    }

    /// A boundary after a call: a tool's result.
    fn tool() -> Value {
        json!({"ev": "stream", "event": {"kind": "llm", "llm": "tool_result", "tool_id": "t", "result": "ok"}})
    }

    fn ms(t0: Instant, ms: u64) -> Instant {
        t0 + Duration::from_millis(ms)
    }

    /// 40 bytes every 50 ms is 10 estimated tokens per 50 ms: 200 a second.
    #[test]
    fn the_live_rate_is_the_windows_estimate() {
        let t0 = Instant::now();
        let mut p = Pace::default();
        feed(&mut p, started(), "", t0);
        assert!(p.waiting() && !p.live(ms(t0, 100)), "waiting for the first token: still");
        assert_eq!(p.rate(ms(t0, 100)), None);
        for i in 0..60 {
            feed(&mut p, text(40), "", ms(t0, 500 + i * 50));
        }
        let now = ms(t0, 500 + 59 * 50);
        let r = p.rate(now).expect("streaming");
        assert!((r - 200.).abs() < 25., "≈ 200 tok/s, got {r}");
        assert_eq!(p.turn().unwrap().ttft, Some(0.5));
        // The deltas stop: from 750 ms on, no live rate and nothing moves.
        assert!(p.live(ms(t0, 500 + 59 * 50 + 700)));
        assert!(!p.live(ms(t0, 500 + 59 * 50 + 750)));
        assert_eq!(p.rate(ms(t0, 500 + 59 * 50 + 750)), None);
    }

    /// The dial's flutter: the latest whole slot's rate off the window's,
    /// so a steady stream has none and a burst leans; none before a whole
    /// slot of live output, none once the stream stops.
    #[test]
    fn the_spread_is_the_latest_slot_off_the_window() {
        let t0 = Instant::now();
        let mut p = Pace::default();
        feed(&mut p, started(), "", t0);
        for i in 0..40 {
            feed(&mut p, text(40), "", ms(t0, 500 + i * 50));
        }
        let now = ms(t0, 500 + 39 * 50 + 10);
        let s = p.spread(now).expect("streaming");
        assert!(s.abs() < 25., "steady: ≈ 0, got {s}");
        // A burst: the latest slot at three times the rate.
        let b = ms(t0, 2500);
        for i in 0..15 {
            feed(&mut p, text(40), "", b + Duration::from_millis(i * 16));
        }
        let now = ms(t0, 2760);
        let (r, s) = (p.rate(now).unwrap(), p.spread(now).unwrap());
        assert!(s > 100. && (s + r - 600.).abs() < 1., "the slot's 600 tok/s off the window's {r}: {s}");
        assert_eq!(p.spread(ms(t0, 2760 + 800)), None, "stopped: none");
        let mut q = Pace::default();
        feed(&mut q, started(), "", t0);
        feed(&mut q, text(40), "", ms(t0, 500));
        feed(&mut q, text(40), "", ms(t0, 700));
        assert_eq!(q.spread(ms(t0, 710)), None, "no whole slot yet");
    }

    /// The real rate on `Usage`: its output tokens over its stream's time,
    /// and the turn's average over its calls; the next call's estimate is
    /// calibrated by the first's real tokens.
    #[test]
    fn usage_corrects_the_rate_and_calibrates_the_next() {
        let t0 = Instant::now();
        let mut p = Pace::default();
        feed(&mut p, started(), "", t0);
        feed(&mut p, response_start(), "", ms(t0, 900));
        for i in 0..=20 {
            feed(&mut p, text(40), "", ms(t0, 1000 + i * 100));
        }
        // 21 deltas of 10 estimated tokens: 210 estimated; 420 real over 2 s.
        feed(&mut p, usage(420), "", ms(t0, 3000));
        assert_eq!(p.latest, Latest::None, "held until a boundary");
        feed(&mut p, tool(), "", ms(t0, 3001));
        assert_eq!(p.latest, Latest::Timed(210.));
        assert!(!p.streaming(ms(t0, 3000)), "the call said its Usage: no live rate");
        let t = p.turn().unwrap();
        assert_eq!((t.calls, t.used.output, t.used.cache_read), (1, 420, 900));
        assert_eq!(t.avg(), Some(210.));
        // A second call: twice the estimate now (calibrated by 420 / 210).
        feed(&mut p, response_start(), "", ms(t0, 4900));
        for i in 0..=10 {
            feed(&mut p, text(40), "", ms(t0, 5000 + i * 100));
        }
        assert_eq!(p.call_out(), Some(220));
        feed(&mut p, usage(100), "", ms(t0, 6000));
        feed(&mut p, tool(), "", ms(t0, 6001));
        assert_eq!(p.latest, Latest::Timed(100.));
        assert_eq!(p.turn().unwrap().avg(), Some(520. / 3.));
        feed(&mut p, json!({"ev": "idle"}), "", ms(t0, 6100));
        assert!(!p.running());
        assert_eq!(p.last_turn().unwrap().used.output, 520);
    }

    /// The daemon's timestamps, where it sent them, time the turn: a desk
    /// that heard the start and the first token in one batch still has
    /// the time between.
    #[test]
    fn the_daemons_clock_times_the_first_token() {
        let t0 = Instant::now();
        let mut p = Pace::default();
        feed(&mut p, started(), "2026-11-30T10:00:00.000000000Z", t0);
        feed(&mut p, response_start(), "2026-11-30T10:00:01.000000000Z", t0);
        feed(&mut p, text(4), "2026-11-30T10:00:01.250000000Z", t0);
        assert_eq!(p.turn().unwrap().ttft, Some(1.25));
        feed(&mut p, usage(50), "2026-11-30T10:00:03.750000000Z", t0);
        feed(&mut p, json!({"ev": "idle"}), "2026-11-30T10:00:03.760000000Z", t0);
        assert_eq!(p.latest, Latest::Timed(20.));
    }

    /// Output with no turn seen to start: a turn not seen whole (no time
    /// to first token), its calls seen whole still timed.
    #[test]
    fn a_turn_not_seen_to_start_has_no_first_token_time() {
        let t0 = Instant::now();
        let mut p = Pace::default();
        feed(&mut p, response_start(), "", t0);
        feed(&mut p, text(40), "", t0);
        feed(&mut p, usage(40), "", ms(t0, 400));
        feed(&mut p, tool(), "", ms(t0, 401));
        let t = p.turn().unwrap();
        assert_eq!((t.ttft, t.calls, t.whole), (None, 1, false));
        assert_eq!(p.latest, Latest::Timed(100.));
        assert!(!p.waiting());
    }

    /// `rev` moves for what the section shows but the rate: a turn's
    /// start, its first token, a call's end, the turn's end; never for a
    /// delta after the first of a call, nor a `Usage` held: it is shown
    /// once a boundary confirms it, not when its call is still.
    #[test]
    fn gen_moves_on_the_shown_and_not_per_delta() {
        let t0 = Instant::now();
        let mut p = Pace::default();
        feed(&mut p, started(), "", t0);
        feed(&mut p, response_start(), "", ms(t0, 5));
        let g = p.rev;
        feed(&mut p, text(4), "", ms(t0, 10));
        assert_eq!(p.rev, g + 1, "the first token");
        for i in 0..50 {
            feed(&mut p, text(4), "", ms(t0, 20 + i));
        }
        assert_eq!(p.rev, g + 1, "no delta after it");
        // 51 deltas of 4 bytes: 51 tokens (round 5: a `Usage` far under
        // what streamed is not the call's total).
        feed(&mut p, usage(51), "", ms(t0, 100));
        assert_eq!((p.rev, p.latest), (g + 1, Latest::None), "held");
        assert!(!p.live(ms(t0, 69 + 750)), "its call is still");
        assert_eq!((p.rev, p.latest), (g + 1, Latest::None), "still held: a pause is no boundary");
        feed(&mut p, json!({"ev": "idle"}), "", ms(t0, 2000));
        assert!(matches!(p.latest, Latest::Timed(r) if (r - 51. / 0.09).abs() < 1e-6), "timed to its Usage");
        assert_eq!(p.rev, g + 3, "the call's end, the turn's");
    }

    /// A gap longer than the window empties it: the rate after it is the
    /// new run's, not diluted by the old.
    #[test]
    fn a_gap_starts_the_window_again() {
        let t0 = Instant::now();
        let mut p = Pace::default();
        feed(&mut p, response_start(), "", t0);
        for i in 0..10 {
            feed(&mut p, text(400), "", ms(t0, i * 100));
        }
        feed(&mut p, usage(500), "", ms(t0, 1000));
        feed(&mut p, response_start(), "", ms(t0, 9000));
        let at = ms(t0, 10_000);
        for i in 0..10 {
            feed(&mut p, text(40), "", at + Duration::from_millis(i * 100));
        }
        let r = p.rate(at + Duration::from_millis(900)).unwrap();
        // 100 estimated tokens over the run's 0.9 s, calibrated by 500 / 1000.
        assert!((r - 100. / 0.9 * 0.5).abs() < 0.01, "{r}");
    }

    /// A call's live rate is its own: the next call, 0.9 s after the
    /// last's `Usage` (inside the window), is timed from its first delta,
    /// not across the wait; and only once it has streamed half a second.
    #[test]
    fn each_call_starts_the_window_again() {
        let t0 = Instant::now();
        let mut p = Pace::default();
        feed(&mut p, started(), "", t0);
        feed(&mut p, response_start(), "", ms(t0, 50));
        for i in 0..40 {
            feed(&mut p, text(40), "", ms(t0, 100 + i * 50));
        }
        feed(&mut p, usage(400), "", ms(t0, 2100));
        feed(&mut p, response_start(), "", ms(t0, 2900));
        let next = ms(t0, 3000);
        for i in 0..20 {
            feed(&mut p, text(40), "", next + Duration::from_millis(i * 50));
        }
        assert_eq!(p.rate(next + Duration::from_millis(400)), None, "under half a second of it");
        let r = p.rate(next + Duration::from_millis(950)).unwrap();
        // 20 deltas of 10 estimated tokens over 0.95 s, calibrated by 400 / 400.
        assert!((r - 200. / 0.95).abs() < 0.01, "the call's own pace: {r}");
    }
}
