//! The output's pace, for the right panel's LIVE section
//! ([`crate::rail_stats`]): tokens a second while a model call streams,
//! the turn's time to its first token, and each turn's tokens. A number
//! is exact only when every input to it is of the same call or turn and
//! was seen whole; else it is unknown (`None`), never borrowed.
//!
//! - **While a call streams** the rate is an estimate: the streamed text,
//!   thinking and tool input in bytes, [`BYTES_PER_TOKEN`] to a token,
//!   over the last [`WINDOW`] in [`SLOT`] buckets, from the call's first
//!   delta heard live. Each call's `Usage` calibrates the next calls'
//!   estimates (the real output tokens against the estimate, averaged),
//!   and the call's own rate becomes the real one: its `output_tokens` over
//!   its stream's time (its first output to its `Usage`, on the daemon's
//!   clock where both have its time).
//! - **Whose a `Usage` is.** One naming another model is another call's (a
//!   worker's, a compaction's); one heard while no call streams is too (a
//!   keep-warm ping's, a worker's under the session's model). One heard
//!   while a call streams is taken as its end, *held* until a boundary
//!   confirms it (a tool, the next response, the turn's end, or output
//!   again after [`STALE`]); output again sooner says it was another's (a
//!   keep-warm ping sent while the response streams, forwarded unnamed) and
//!   the call goes on. A held `Usage` is shown once the call is no longer
//!   streaming ([`Pace::settled`]).
//! - **A turn** runs from `TurnStarted` to `Idle` (or an abort, an end):
//!   its time to first token, its calls' `Usage` summed, and its average
//!   rate (its calls' output over their stream time). It is *whole* when
//!   seen from its start with every call of it told apart; else its
//!   numbers are unknown. A call that ends without its `Usage` (an abort, a
//!   retry) is counted, its output only estimated.
//! - **An attach** ([`Pace::on_attached`]) keeps nothing of a turn or a
//!   call: what was running may have ended, or another may run, unseen. It
//!   reads the snapshot's replay (the turn's events since its last round,
//!   and its `TurnStarted` and `Usage`) on the daemon's clock: a turn whose
//!   replay starts with its start is seen from it; a call whose first
//!   output is in it is seen whole. Only the calibration is kept, for the
//!   same session.
//! - Nothing here is per frame: a delta is a bucket's add. [`Pace::rev`]
//!   moves on what the section shows that is not the live rate.

use std::time::{Duration, Instant};

use serde_json::Value;
use synaps_client::Attached;
use synaps_client::protocol::{LlmEvent, SessionEvent, SessionStreamEvent, StreamEvent};

/// The live rate's window.
pub(crate) const WINDOW: Duration = Duration::from_secs(2);
/// A call streams while its last output is under this old: past it the
/// rate stands still (and the section's tick stops) until output again. A
/// held `Usage` with output again sooner was another call's.
pub(crate) const STALE: Duration = Duration::from_millis(750);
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
    /// Its start (`None`: not seen).
    started: Option<Stamp>,
    /// Its first output came (or can no longer be told).
    first_seen: bool,
    /// Seconds from its start to its first output.
    pub ttft: Option<f64>,
    /// Its calls' `Usage`, summed.
    pub used: Used,
    /// Its calls that said their `Usage`.
    pub calls: u32,
    /// Its calls that ended without their `Usage` (an abort, a retry), and
    /// their output, estimated and calibrated.
    pub unreported: u32,
    unreported_est: f64,
    /// Seen from its start, every call of it told apart: its numbers are
    /// its own and complete.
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
            calls: 0,
            unreported: 0,
            unreported_est: 0.,
            whole: started.is_some(),
            streamed: 0,
            stream_secs: 0.,
            untimed: 0,
        }
    }

    /// Its average output rate (tokens a second while streaming), when
    /// every call of it with output was timed.
    pub fn avg(&self) -> Option<f64> {
        (self.whole && self.unreported == 0 && self.untimed == 0 && self.stream_secs >= MIN_STREAM && self.streamed > 0)
            .then(|| self.streamed as f64 / self.stream_secs)
    }

    /// The output of its calls that ended without their `Usage`, estimated.
    pub fn unreported_out(&self) -> u64 {
        self.unreported_est.round() as u64
    }
}

/// The call streaming now.
#[derive(Clone, Copy, Debug)]
struct Call {
    first: Stamp,
    /// Estimated tokens so far (calibrated as they came).
    est: f64,
    /// Seen from its first output.
    whole: bool,
    /// The `Usage` taken for its end, until confirmed.
    held: Option<(Used, Stamp)>,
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
    /// Real over estimated output tokens (0: no call has said yet).
    calib: f64,
    /// The next output may be a call's middle (an attach's replay lost the
    /// turn's start), until a boundary is seen.
    lost: bool,
    /// Reading an attach's replay.
    replaying: bool,
    /// Moves when what the section shows changes, but the live rate.
    pub rev: u64,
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
    /// envelope's, `model` the session's. True when it was a `Usage` taken
    /// as the streaming call's.
    pub fn on_event(&mut self, ev: &SessionEvent, raw: &Value, ts: &str, now: Instant, model: Option<&str>) -> bool {
        self.event(ev, raw, Stamp::new(Some(now), ts), Some(now), model)
    }

    /// A (re-)attach: nothing of a turn or a call carries over; the
    /// replay, on the daemon's clock, says what it can. `same`: the same
    /// session (its calibration kept).
    pub fn on_attached(&mut self, a: &Attached, same: bool, model: Option<&str>) {
        let calib = if same { self.calib } else { 0. };
        *self = Pace { calib, rev: self.rev + 1, ..Pace::default() };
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

    fn event(&mut self, ev: &SessionEvent, raw: &Value, at: Stamp, now: Option<Instant>, model: Option<&str>) -> bool {
        match ev {
            SessionEvent::TurnStarted { .. } => {
                self.finish();
                self.turn = Some(Turn::new(Some(at)));
                self.lost = false;
                self.rev += 1;
            }
            SessionEvent::Stream { event: StreamEvent::Llm(l) } => match l {
                LlmEvent::Text { text } | LlmEvent::Thinking { text } => self.delta(text.len(), at, now),
                LlmEvent::ToolUseDelta { delta, .. } => self.delta(delta.len(), at, now),
                LlmEvent::ToolUseStart { tool_name, .. } => self.delta(tool_name.len(), at, now),
                LlmEvent::ToolUse { .. } => self.delta(0, at, now),
                // A new response: the last one ended (with its `Usage` or not).
                LlmEvent::ResponseStart => self.close(),
                // A retry: the attempt ended; its `Usage`, if it said one,
                // is billed but times nothing.
                LlmEvent::ResponseReset => {
                    if let Some(c) = self.call.as_mut() {
                        c.whole = false;
                    }
                    self.close();
                }
                LlmEvent::ToolQueued { .. }
                | LlmEvent::ToolStarted { .. }
                | LlmEvent::ToolResult { .. }
                | LlmEvent::ToolResultDelta { .. } => {
                    self.confirm();
                }
                _ => {}
            },
            SessionEvent::Stream { event: StreamEvent::Session(SessionStreamEvent::Usage { .. }) } => {
                return self.usage(Used::of(&raw["event"]), at, own(&raw["event"], model));
            }
            SessionEvent::Idle | SessionEvent::Aborted { .. } | SessionEvent::Ended { .. } => self.finish(),
            _ => {}
        }
        false
    }

    fn delta(&mut self, bytes: usize, at: Stamp, now: Option<Instant>) {
        if self.turn.is_none() {
            // Output with no turn seen to start: one running at the attach.
            self.turn = Some(Turn::new(None));
            self.rev += 1;
        }
        if let Some((_, held)) = self.call.and_then(|c| c.held) {
            if held.secs_to(at).is_some_and(|s| s >= STALE.as_secs_f64()) {
                // Output again long after: the next call.
                self.confirm();
            } else if let Some(c) = self.call.as_mut() {
                // Output again at once: the `Usage` was another call's.
                c.held = None;
                self.rev += 1;
            }
        }
        if self.call.is_none() {
            self.call = Some(Call { first: at, est: 0., whole: !self.lost, held: None });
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
        let tok = bytes as f64 / BYTES_PER_TOKEN;
        let k = self.k();
        if let Some(c) = self.call.as_mut() {
            c.est += tok * k;
        }
        // The live window, on this desk's clock: never a replay's.
        let Some(now) = now else { return };
        if self.since.is_none() || self.last_delta.is_some_and(|l| now.saturating_duration_since(l) > WINDOW) {
            self.since = Some(now);
        }
        self.last_delta = Some(now);
        self.add(now, tok as f32);
    }

    /// A `Usage`: held as the streaming call's end, if it may be its; else
    /// another call's (a replay's with no call: a dropped round's, or
    /// another's: the turn can't be told whole).
    fn usage(&mut self, used: Used, at: Stamp, own: bool) -> bool {
        if !own {
            return false;
        }
        match self.call.as_mut() {
            Some(c) => {
                // A second one: the first was another call's.
                c.held = Some((used, at));
                true
            }
            None => {
                if self.replaying {
                    let t = self.turn.get_or_insert_with(|| Turn::new(None));
                    t.whole = false;
                    t.first_seen = true;
                    self.rev += 1;
                }
                false
            }
        }
    }

    /// A boundary: the streaming call's held `Usage` is its end.
    fn confirm(&mut self) {
        self.lost = false;
        let Some(c) = self.call.filter(|c| c.held.is_some()) else { return };
        self.call = None;
        let (used, at) = c.held.expect("held");
        self.end(c, Some((used, at)));
    }

    /// The streaming call ended: with its held `Usage`, or without one.
    fn close(&mut self) {
        self.lost = false;
        if let Some(c) = self.call.take() {
            self.end(c, c.held);
        }
    }

    fn end(&mut self, c: Call, usage: Option<(Used, Stamp)>) {
        self.rev += 1;
        let Some(t) = self.turn.as_mut() else { return };
        let Some((used, at)) = usage else {
            t.unreported += 1;
            t.unreported_est += c.est;
            self.latest = Latest::Untimed;
            return;
        };
        t.used.add(used);
        t.calls += 1;
        let secs = c.whole.then(|| c.first.secs_to(at)).flatten();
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
        // Calibrated by a call seen whole only (its estimate is its own).
        let raw = c.est / self.k();
        if c.whole && raw >= 8. && used.output > 0 {
            let r = (used.output as f64 / raw).clamp(CALIB.0, CALIB.1);
            self.calib = if self.calib == 0. { r } else { 0.5 * self.calib + 0.5 * r };
        }
    }

    fn finish(&mut self) {
        self.close();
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

    /// A call streams: its last output, heard live, is under [`STALE`] old.
    pub fn streaming(&self, now: Instant) -> bool {
        self.call.is_some() && self.last_delta.is_some_and(|l| now.saturating_duration_since(l) < STALE)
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

    /// As shown at `now`: a held `Usage` is the call's end once the call no
    /// longer streams.
    pub fn settled(&self, now: Instant) -> Pace {
        let mut p = self.clone();
        if !p.streaming(now) {
            p.confirm();
        }
        p
    }

    /// The section's numbers move without an event: the rate, while a
    /// call streams. Nothing else ticks (a turn waiting for its first
    /// output says so and waits still: it may wait minutes).
    pub fn live(&self, now: Instant) -> bool {
        self.streaming(now)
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

    /// The streaming call's output so far, estimated and calibrated.
    pub fn call_out(&self) -> Option<u64> {
        self.call.map(|c| c.est.round() as u64)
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

    /// The real rate on `Usage`: its output tokens over its stream's time,
    /// and the turn's average over its calls; the next call's estimate is
    /// calibrated by the first's real tokens.
    #[test]
    fn usage_corrects_the_rate_and_calibrates_the_next() {
        let t0 = Instant::now();
        let mut p = Pace::default();
        feed(&mut p, started(), "", t0);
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
        let g = p.rev;
        feed(&mut p, text(4), "", ms(t0, 10));
        assert_eq!(p.rev, g + 1, "the first token");
        for i in 0..50 {
            feed(&mut p, text(4), "", ms(t0, 20 + i));
        }
        assert_eq!(p.rev, g + 1, "no delta after it");
        feed(&mut p, usage(10), "", ms(t0, 100));
        assert_eq!((p.rev, p.latest), (g + 1, Latest::None), "held");
        assert!(!p.live(ms(t0, 69 + 750)), "its call is still");
        assert_eq!((p.rev, p.latest), (g + 1, Latest::None), "still held: a pause is no boundary");
        feed(&mut p, json!({"ev": "idle"}), "", ms(t0, 2000));
        assert!(matches!(p.latest, Latest::Timed(r) if (r - 10. / 0.09).abs() < 1e-6), "timed to its Usage");
        assert_eq!(p.rev, g + 3, "the call's end, the turn's");
    }

    /// A gap longer than the window empties it: the rate after it is the
    /// new run's, not diluted by the old.
    #[test]
    fn a_gap_starts_the_window_again() {
        let t0 = Instant::now();
        let mut p = Pace::default();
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
