//! The LIVE section's numbers through the model, from the daemon's own
//! events (Shady #129 round 2): a number is exact only when every input is
//! of the same call or turn and complete; else `—`, or `≈`.
//!
//! - R2: an attach (fresh, a reconnect, another daemon) takes what it can
//!   from the snapshot's replay, on the daemon's clock, and carries nothing
//!   of a turn it did not see end; an abort without `Usage` is not a zero.
//! - R3: a `Usage` that is not the streaming call's (another model's, a
//!   keep-warm ping's, a worker's) never ends, counts or calibrates it.
//! - R4: the turn's numbers are its own and the call's are its own: no
//!   number borrowed from the turn or the call before.
//! - R6: the breakdown is the composition of the prompt its total measured.
//!
//! Round 3 (Shady #129 R2-A, R2-B): a `Usage` is a call's only when the
//! wire tells it apart, never by a pause; a call that heard two, or output
//! after one, is ambiguous: counted once, its figures `≈` or `—`, never
//! calibrating, its prompt measuring nothing. The measured breakdown keeps
//! the system prompt of its moment.
//!
//! Round 4 (Shady #129 R3-A): a call cut short (an abort, a provider's
//! failure, a retry's reset) is never exact: the `Usage` it heard may be
//! the engine's residual one, its output the response start's
//! placeholder.
//!
//! Round 5 (Shady #129 R4-A, R4-B): desk only ever downgrades. A `Usage`
//! under what streamed (a clean EOF's residual, no failure after it) is
//! not its call's total; a call no `ResponseStart` opened (the Gemini and
//! cloud transports) has no call's numbers, and its turn no count of calls.
//!
//! Round 6 (Shady #129 R5-A, R5-B): nothing measured is not zero. A
//! response that began (`ResponseStart`) and said nothing is a call
//! without its `Usage`, never no call. A turn is whole only if its start
//! was heard live, every event since with it: never from a replay (a round
//! checkpoint drops the replay's output and keeps the turn's start), nor
//! across a lagged stream or a change of model.
//!
//! Round 7 (Shady #129 R6-A to R6-D): what a figure counts is what it says.
//! CALLS is the responses the turn began (each `ResponseStart` heard), the
//! open one with them; a running turn's prompt figures and average are its
//! ended calls', and the section says so; a figure past its box says its
//! bound, a share past the window its own percentage; TURN AVG's rule is
//! the one its tests hold.

use std::sync::Arc;
use std::time::{Duration, Instant};

use serde_json::{Value, json};
use synaps_client::protocol::{DaemonFrame, decode_event, decode_frame};
use synaps_client::{AttachMode, Attached, Event, HistoryUpdate};

use crate::contents::Part;
use crate::live::LiveId;
use crate::model::{ConnState, Model};
use crate::rail_stats::{Shown, State};

const S: &str = "s-live";
const MODEL: &str = "anthropic/claude-opus-5-5";
const L: LiveId = LiveId::FIRST;

/// The daemon's time `ms` after the rig's start.
fn ts(ms: u64) -> String {
    let base = chrono::DateTime::parse_from_rfc3339("2026-12-01T10:00:00Z").expect("a time");
    (base + chrono::Duration::milliseconds(ms as i64)).to_rfc3339_opts(chrono::SecondsFormat::Nanos, true)
}

/// A replayed envelope: `seq`, sent at `ms`.
fn env(seq: u64, ms: u64, ev: Value) -> Value {
    json!({"session_id": S, "seq": seq, "ts": ts(ms), "event": ev})
}

fn started() -> Value {
    json!({"ev": "turn_started", "turn_baseline": 0, "trigger": "user"})
}

fn text(n: usize) -> Value {
    json!({"ev": "stream", "event": {"kind": "llm", "llm": "text", "text": "x".repeat(n)}})
}

/// A model call's `Usage` (`model`: the one it names, if any).
fn usage_of(model: Option<&str>, input: u64, out: u64) -> Value {
    let mut e = json!({"kind": "session", "session": "usage", "input_tokens": input, "output_tokens": out,
        "cache_read_input_tokens": 900, "cache_creation_input_tokens": 90});
    if let Some(m) = model {
        e["model"] = json!(m);
    }
    json!({"ev": "stream", "event": e})
}

fn usage(out: u64) -> Value {
    usage_of(None, 10, out)
}

fn tool_result() -> Value {
    json!({"ev": "stream", "event": {"kind": "llm", "llm": "tool_result", "tool_id": "t1", "result": "ok"}})
}

fn idle() -> Value {
    json!({"ev": "idle"})
}

fn response_start() -> Value {
    json!({"ev": "stream", "event": {"kind": "llm", "llm": "response_start"}})
}

fn response_reset() -> Value {
    json!({"ev": "stream", "event": {"kind": "llm", "llm": "response_reset"}})
}

fn frame(streaming: bool, msgs: &[Value], replay: Vec<Value>) -> Box<Attached> {
    let v = json!({"type": "attached", "client": 2, "input_owner": 2, "client_input": "shared",
        "meta": {"id": S, "model": MODEL, "lifecycle": "live"},
        "view": {"model": MODEL, "context_window": 200_000},
        "conversation": {"api_messages": msgs, "messages_len": msgs.len()},
        "streaming": streaming, "replay": replay});
    match decode_frame(&v.to_string()).expect("a frame") {
        DaemonFrame::Attached(a) => a,
        other => panic!("{other:?}"),
    }
}

/// A model with one store attached to session `S`, and the clock its live
/// events are heard on.
struct Rig {
    m: Model,
    t0: Instant,
    len: usize,
}

impl Rig {
    fn new(streaming: bool, msgs: &[Value], replay: Vec<Value>) -> Self {
        let mut m = Model::new(ConnState::Connecting);
        m.want(L, 1);
        m.asked_for(L, S);
        m.apply(Event::Attached { attach_seq: 1, attached: frame(streaming, msgs, replay), mode: AttachMode::Mirror, reconnect: false });
        Rig { m, t0: Instant::now(), len: msgs.len() }
    }

    fn idle() -> Self {
        Rig::new(false, &[], vec![])
    }

    /// The client's re-attach of the attachment it holds (after a drop, a
    /// daemon restart: `daemon`, its new lifetime).
    fn reattach(&mut self, streaming: bool, replay: Vec<Value>, daemon: Option<u64>) {
        let mut a = frame(streaming, &[], replay);
        if let Some(g) = daemon {
            a.daemon.boot_id = "boot".into();
            a.daemon.generation = g;
            a.daemon.pid = 7;
        }
        self.m.apply(Event::Reattaching { attach_seq: 1, session_id: S.into(), reason: "the link dropped".into() });
        self.m.apply(Event::Attached { attach_seq: 1, attached: a, mode: AttachMode::Mirror, reconnect: true });
        self.len = 0;
    }

    fn at(&self, ms: u64) -> Instant {
        self.t0 + Duration::from_millis(ms)
    }

    /// A live event, sent at `ms` and heard then.
    fn live(&mut self, ms: u64, v: Value) {
        self.m.now = Some(self.at(ms));
        let e = decode_event(&v).unwrap_or_else(|err| panic!("{err}: {v}"));
        self.m.apply(Event::session(1, S, 0, e, Arc::new(v)).with_ts(ts(ms)));
    }

    /// `n` deltas of 40 bytes (10 estimated tokens each), `step` ms apart
    /// from `from`.
    fn deltas(&mut self, from: u64, n: u64, step: u64) {
        for i in 0..n {
            self.live(from + i * step, text(40));
        }
    }

    fn append(&mut self, msgs: Vec<Value>) {
        let base_len = self.len;
        self.len += msgs.len();
        self.m.apply(Event::History {
            attach_seq: 1,
            session_id: S.into(),
            seq: 0,
            update: HistoryUpdate::Append { base_len, messages: msgs },
        });
    }

    fn replace(&mut self, msgs: Vec<Value>) {
        self.len = msgs.len();
        self.m.apply(Event::History { attach_seq: 1, session_id: S.into(), seq: 0, update: HistoryUpdate::Replace { messages: msgs } });
    }

    fn shown(&self, ms: u64) -> Shown {
        Shown::of(&self.m.lives[L].stats, self.at(ms), false)
    }

    /// The breakdown as the section reads it (kept), and the same made
    /// fresh: the key it is kept by holds all it is made of.
    fn breakdown(&self) -> Arc<crate::contents::Breakdown> {
        let s = &self.m.lives[L].stats;
        let kept = s.breakdown();
        *s.breakdown.borrow_mut() = None;
        let fresh = s.breakdown();
        assert_eq!(format!("{kept:?}"), format!("{fresh:?}"), "the kept breakdown is the one made fresh");
        fresh
    }
}

fn speed(s: &Shown) -> (&str, &str) {
    (s.speed.trim(), s.speed_note)
}

// ── R3: whose a Usage is ───────────────────────────────────────────────

/// A side model's `Usage` in the middle of the streaming call (a worker's,
/// a compaction model's) neither ends the call nor counts as one; the
/// call's own `Usage` times it from its first output; `Usage` heard while
/// no call streams (a worker's, a keep-warm ping's, named or not) is no
/// call of the turn. The next call is calibrated by the first alone.
#[test]
fn side_usage_neither_ends_nor_counts_the_call() {
    let mut r = Rig::idle();
    r.live(0, started());
    r.live(900, response_start());
    r.deltas(1000, 10, 100);
    r.live(1950, usage_of(Some("anthropic/claude-haiku-4-5"), 50, 2000));
    r.deltas(2000, 11, 100);
    // 21 deltas: 210 estimated tokens; 420 real over 2 s.
    r.live(3000, usage(420));
    r.live(3001, tool_result());
    let s = r.shown(3100);
    assert_eq!(speed(&s), ("210.0", "last call"), "{s:?}");
    assert_eq!((s.calls.as_str(), s.turn[1].as_str()), ("1", "420"), "{s:?}");
    // In the tool round: a worker's, a keep-warm ping's booked under the
    // session's model, a measured ping's (no model).
    r.live(3500, usage_of(Some("anthropic/claude-haiku-4-5"), 5, 900));
    r.live(3600, usage_of(Some(MODEL), 40, 5));
    r.live(3700, usage_of(None, 40, 1));
    let s = r.shown(3800);
    assert_eq!((s.calls.as_str(), s.turn[1].as_str(), s.turn[0].as_str()), ("1", "420", "10"), "no call of the turn: {s:?}");
    assert_eq!(speed(&s), ("210.0", "last call"));
    // The next call: 11 deltas, 110 estimated, × 2 (420 / 210).
    r.live(4900, response_start());
    r.deltas(5000, 11, 100);
    assert_eq!(r.shown(6000).turn[1], "≈640", "calibrated by the call alone");
    // Its own `Usage` (330 over 1.1 s), then a worker's before the tool
    // that ends the call: the call's stands.
    r.live(6100, usage(330));
    r.live(6150, usage_of(Some("anthropic/claude-haiku-4-5"), 7, 4000));
    r.live(6200, tool_result());
    let s = r.shown(6300);
    assert_eq!((speed(&s), s.calls.as_str(), s.turn[1].as_str()), (("300.0", "last call"), "2", "750"), "{s:?}");
}

/// A `Usage` with no model in the middle of the stream (a worker's,
/// forwarded into the turn) is not the call's end: the deltas go on and
/// the call is still live. Nor is it told apart from the call's own: the
/// call is counted once, its output the estimate, untimed (round 3).
#[test]
fn a_usage_mid_stream_is_not_the_calls_end() {
    let mut r = Rig::idle();
    r.live(0, started());
    r.live(900, response_start());
    r.deltas(1000, 10, 100);
    r.live(1950, usage_of(None, 40, 1));
    r.deltas(2000, 11, 100);
    let s = r.shown(2550);
    assert_eq!((s.state, s.speed_note), (State::Streaming, "≈ live"), "{s:?}");
    // Were the stream to pause now, the ping's `Usage` is still not the
    // call's end: the call has none yet.
    let s = r.shown(3800);
    assert_eq!((s.state, speed(&s)), (State::Running, ("—", "no call timed yet")), "{s:?}");
    r.live(3000, usage(420));
    r.live(3001, idle());
    let s = r.shown(3100);
    assert_eq!(speed(&s), ("—", "last call"), "{s:?}");
    assert_eq!((s.calls.as_str(), s.avg.as_str()), ("1", "—"), "{s:?}");
    assert_eq!(s.turn, ["—", "≈210", "—", "—"].map(String::from), "{s:?}");
}

// ── R2: what an attach saw ─────────────────────────────────────────────

/// Attached in the middle of a call: the replay has its turn's start and
/// its first output on the daemon's clock, so the call's `Usage` is timed
/// over its whole stream (1,000 tokens over 9 s), not the tail this desk
/// heard live. The turn is not whole (round 6): a replay can't prove it
/// holds the turn's first output, so no first token time, count or tokens.
#[test]
fn a_mid_call_attach_times_the_call_from_the_replay() {
    let mut replay = vec![env(1, 0, started()), env(2, 900, response_start())];
    replay.extend((0..80).map(|i| env(3 + i, 1000 + i * 100, text(40))));
    let mut r = Rig::new(true, &[], replay);
    assert_eq!(r.shown(8950).state, State::Running, "nothing heard live yet");
    r.deltas(9000, 10, 100);
    let s = r.shown(9950);
    assert_eq!((s.state, s.ttft.as_str()), (State::Streaming, "—"), "{s:?}");
    r.live(10_000, usage(1000));
    r.live(10_001, idle());
    let s = r.shown(10_100);
    assert_eq!(speed(&s), ("111.1", "last call"), "{s:?}");
    assert_eq!((s.ttft.as_str(), s.calls.as_str(), s.turn[1].as_str(), s.avg.as_str()), ("—", "—", "—", "—"), "{s:?}");
}

/// A replay that lost the turn's start (the daemon's cap) is a call seen
/// from its middle: its `Usage` has no rate, no calibration, measures no
/// prompt (round 6: its `ResponseStart` unheard, its `Usage` is not told
/// its own), and the turn has no first token, call count or tokens of its
/// own.
#[test]
fn a_replay_without_its_start_times_nothing() {
    let replay = (0..20).map(|i| env(500 + i, 5000 + i * 100, text(40))).collect();
    let mut r = Rig::new(true, &[], replay);
    r.deltas(7000, 11, 100);
    r.live(8000, usage(500));
    r.live(8001, idle());
    let s = r.shown(8100);
    assert_eq!(speed(&s), ("—", "last call"), "the call's start not seen: {s:?}");
    assert_eq!([s.ttft.as_str(), s.calls.as_str(), s.avg.as_str()], ["—", "—", "—"], "{s:?}");
    assert_eq!(s.turn, ["—", "—", "—", "—"].map(String::from), "{s:?}");
    assert_eq!(r.m.lives[L].stats.context, None, "its start unheard: no prompt measured");
    // Nothing calibrated: the next turn's estimate is its bytes / 4.
    r.live(9000, started());
    r.deltas(10_000, 11, 100);
    assert_eq!(r.shown(11_000).turn[1], "≈110", "uncalibrated");
}

/// Attached after the turn's first round was committed (its output gone
/// from the replay, its `Usage` kept; or none to keep, round 6: Gemini
/// sends none, cloud may not): the turn's tokens and calls can't be told,
/// and its first token is not known, never the next call's (5 s from the
/// start); the next call, seen whole, has its rate.
#[test]
fn an_attach_after_a_round_times_the_next_call_only() {
    for kept in [true, false] {
        let mut replay = vec![env(1, 0, started())];
        if kept {
            replay.push(env(40, 3000, usage(300)));
        }
        let mut r = Rig::new(true, &[], replay);
        r.live(4900, response_start());
        r.deltas(5000, 11, 100);
        assert_eq!(r.shown(5550).ttft, "—", "A's Usage kept: {kept}");
        r.live(6000, usage(250));
        r.live(6001, tool_result());
        let s = r.shown(6100);
        assert_eq!(speed(&s), ("250.0", "last call"), "kept: {kept}: {s:?}");
        assert_eq!([s.ttft.as_str(), s.calls.as_str(), s.avg.as_str()], ["—", "—", "—"], "kept: {kept}: {s:?}");
        assert_eq!(s.turn, ["—", "—", "—", "—"].map(String::from), "kept: {kept}: {s:?}");
    }
}

/// The link dropped while a turn waited for its first token, and the turn
/// ended unseen: the re-attach's snapshot is idle, so the section is; its
/// replay is that turn's, on the daemon's clock: its call timed, the turn
/// not whole (round 6).
#[test]
fn a_reconnect_after_a_missed_idle_is_idle() {
    let mut r = Rig::idle();
    r.live(0, started());
    assert_eq!(r.shown(500).state, State::Waiting);
    let mut replay = vec![env(1, 0, started()), env(2, 1100, response_start())];
    replay.extend((0..10).map(|i| env(3 + i, 1200 + i * 200, text(40))));
    replay.push(env(20, 3000, usage(300)));
    r.reattach(false, replay, None);
    let s = r.shown(10_000);
    assert_eq!((s.state, s.turn_label), (State::Idle, crate::fonts::label::LAST_TURN), "{s:?}");
    assert_eq!((s.ttft.as_str(), s.calls.as_str(), s.turn[1].as_str()), ("—", "—", "—"), "{s:?}");
    assert_eq!(speed(&s), ("166.7", "last call"), "300 over 1.8 s: {s:?}");
}

/// The daemon restarted under a streaming call: its turn died unseen. The
/// new lifetime's snapshot is idle with no replay: nothing of that turn is
/// running or counted.
#[test]
fn a_new_daemon_carries_no_running_turn() {
    let mut r = Rig::idle();
    r.live(0, started());
    r.deltas(1000, 5, 100);
    r.reattach(false, vec![], Some(2));
    let s = r.shown(5000);
    assert_eq!(s.state, State::Idle, "{s:?}");
    assert_eq!([s.ttft.as_str(), s.calls.as_str(), s.avg.as_str()], ["—", "—", "—"], "{s:?}");
    assert_eq!(s.turn, ["—", "—", "—", "—"].map(String::from), "{s:?}");
}

/// Re-attached into another turn than the one this desk saw start: none
/// of the old one's numbers, and none timed from the replayed start
/// (round 6): it runs, not waits.
#[test]
fn a_reconnect_into_another_turn_is_that_turns() {
    let mut r = Rig::idle();
    r.live(0, started());
    r.live(900, response_start());
    r.live(1000, text(40));
    assert_eq!(r.shown(1100).ttft, "1.00 s");
    r.reattach(true, vec![env(50, 60_000, started())], None);
    assert_eq!(r.shown(60_500).state, State::Running, "the new turn runs");
    r.live(61_400, response_start());
    r.live(61_500, text(40));
    let s = r.shown(61_600);
    // No call of it ended yet: none told (round 5), not `0`.
    assert_eq!((s.ttft.as_str(), s.calls.as_str()), ("—", "—"), "{s:?}");
}

/// A call that ends without its `Usage` (the turn aborted) is not a known
/// zero: its output is the estimate (`≈`), the prompt's tokens are not
/// known, and it is the last call, untimed.
#[test]
fn an_abort_without_usage_is_not_a_known_zero() {
    let mut r = Rig::idle();
    r.live(0, started());
    r.live(900, response_start());
    for i in 0..5 {
        r.live(1000 + i * 100, text(400));
    }
    r.live(1500, json!({"ev": "aborted", "context_saved": true}));
    let s = r.shown(2000);
    assert_eq!(s.turn_label, crate::fonts::label::LAST_TURN);
    assert_eq!(s.turn, ["—", "≈500", "—", "—"].map(String::from), "{s:?}");
    assert_eq!((s.calls.as_str(), s.avg.as_str()), ("1", "—"), "{s:?}");
    assert_eq!(speed(&s), ("—", "last call"), "{s:?}");
}

// ── R4: no borrowed numbers ────────────────────────────────────────────

/// Two turns at very different rates: the second's average is its own (none
/// before its first call ends), its first half second (no rate yet, the
/// needle idling) reads the last call's rate as the last call's, never as
/// its own (Shady #145 R2 P2-1), and a call it streams in one burst is the
/// last call, untimed, not the one before.
#[test]
fn the_turns_numbers_are_its_own() {
    let mut r = Rig::idle();
    r.live(0, started());
    r.live(900, response_start());
    r.deltas(1000, 21, 100);
    r.live(3000, usage(200));
    r.live(3001, idle());
    assert_eq!(r.shown(3100).avg, "100.0 tok/s");
    r.live(5000, started());
    let s = r.shown(5100);
    assert_eq!((s.avg.as_str(), s.calls.as_str()), ("—", "—"), "turn B has no average yet, nor a call: {s:?}");
    assert_eq!(speed(&s), ("100.0", "last call"), "the last call is A's, said so");
    // Folded, the one line says it too (Shady #129 R6-C): not B's rate.
    assert_eq!(s.summary, "100.0 tok/s last call", "{s:?}");
    r.live(5900, response_start());
    r.deltas(6000, 4, 100);
    let s = r.shown(6350);
    assert_eq!((speed(&s), s.speed_est, s.needle), (("100.0", "last call"), false, Needle::Idle), "warming up: {s:?}");
    r.deltas(6400, 7, 100);
    r.live(7000, usage(300));
    r.live(7001, tool_result());
    assert_eq!(speed(&r.shown(7100)), ("300.0", "last call"));
    // A burst: three deltas and its Usage within 30 ms.
    r.live(7900, response_start());
    r.deltas(8000, 3, 10);
    r.live(8030, usage(30));
    r.live(8031, tool_result());
    let s = r.shown(8100);
    assert_eq!(speed(&s), ("—", "last call"), "the last call untimed: {s:?}");
    // TURN AVG is the turn's, not its calls' rates averaged: the burst's
    // 30 tokens and 30 ms count toward it (its own rate, under 50 ms, is
    // not shown; the floor is on the turn's whole stream time, round 7).
    assert_eq!((s.calls.as_str(), s.avg.as_str()), ("2", "320.4 tok/s"), "330 tokens over 1.03 s: {s:?}");
}

// ── R6: the breakdown's epoch ──────────────────────────────────────────

fn row(b: &crate::contents::Breakdown, part: Part) -> u64 {
    b.rows.iter().find(|r| r.part == part).map_or(0, |r| r.tokens)
}

/// A small prompt (4,000) whose call writes a long reply and a large tool
/// result after it: the breakdown is the prompt the 4,000 measured, not
/// the history since; the next call's prompt holds them, and sums to its
/// own total. A replaced history keeps the measured prompt's; an attach's
/// replayed total, with no history of its moment, scales nothing.
#[test]
fn the_breakdown_is_the_prompt_its_total_measured() {
    let user = json!({"role": "user", "content": "u".repeat(400)});
    let mut r = Rig::new(false, &[user], vec![]);
    r.live(0, started());
    r.live(900, response_start());
    r.deltas(1000, 11, 100);
    r.live(2000, usage_of(None, 3010, 300));
    r.live(2001, idle());
    let b = r.breakdown();
    assert_eq!(b.total, Some(4000), "{b:?}");
    assert_eq!((row(&b, Part::User), row(&b, Part::Assistant)), (100, 0), "{b:?}");
    r.append(vec![
        json!({"role": "assistant", "content": [{"type": "text", "text": "a".repeat(48_000)},
            {"type": "tool_use", "id": "t1", "name": "read", "input": {"path": "big.rs"}}]}),
        json!({"role": "user", "content": [{"type": "tool_result", "tool_use_id": "t1", "content": "r".repeat(40_000)}]}),
    ]);
    let b = r.breakdown();
    assert_eq!(b.total, Some(4000));
    assert_eq!((row(&b, Part::User), row(&b, Part::Assistant), row(&b, Part::ToolResults)), (100, 0, 0), "the 4,000's prompt: {b:?}");
    r.live(3000, started());
    r.live(3900, response_start());
    r.deltas(4000, 11, 100);
    r.live(5000, usage_of(None, 25_010, 300));
    r.live(5001, idle());
    let b = r.breakdown();
    assert_eq!(b.total, Some(26_000));
    assert_eq!((row(&b, Part::Assistant), row(&b, Part::ToolResults)), (12_000, 10_000), "{b:?}");
    assert_eq!(b.rows.iter().map(|r| r.tokens).sum::<u64>(), 26_000);
    // A rewritten history (no new call): still the measured prompt's.
    r.replace(vec![json!({"role": "user", "content": "z".repeat(4000)})]);
    let b = r.breakdown();
    assert_eq!((b.total, row(&b, Part::Assistant)), (Some(26_000), 12_000), "{b:?}");
    // An attach whose replay has a `Usage` and no call of it: no call's
    // measure (round 3: a worker's is told apart from it by nothing).
    r.reattach(false, vec![env(1, 0, started()), env(9, 9000, usage_of(None, 8010, 30))], None);
    assert_eq!(r.m.lives[L].stats.context, None, "no call of it seen");
    assert_eq!(r.breakdown().total, None);
    // One whose replay has the call whole: the gauge has its prompt, but
    // nothing measured this history.
    let mut replay = vec![env(1, 0, started()), env(2, 900, response_start())];
    replay.extend((0..5).map(|i| env(3 + i, 1000 + i * 100, text(40))));
    replay.extend([env(10, 2000, usage_of(None, 8010, 30)), env(11, 2001, tool_result())]);
    r.reattach(true, replay, None);
    assert_eq!(r.m.lives[L].stats.context, Some(9000), "the gauge has it");
    let b = r.breakdown();
    assert_eq!((b.total, b.unpaired), (None, Some(9000)), "the history now, not scaled: {b:?}");
}

// ── Round 3 (R2-A): whose a Usage is, told by the wire alone ───────────

const WORKER: Option<&str> = None;

/// The sides a `Usage` no call can be told from comes from: unnamed (a
/// worker's, forwarded), and under the session's own model.
const SIDES: [Option<&str>; 2] = [WORKER, Some(MODEL)];

/// A turn of one clean call: 11 deltas (110 estimated) from 1 s, its own
/// `Usage` (220 out over 1 s; its prompt 2,000) and the turn's end. The
/// calibration is 2 after it, the context 2,000.
fn first_turn(r: &mut Rig) {
    r.live(0, started());
    r.live(900, response_start());
    r.deltas(1000, 11, 100);
    r.live(2000, usage_of(None, 1010, 220));
    r.live(2001, idle());
    let s = r.shown(2100);
    assert_eq!((speed(&s), s.turn[1].as_str()), (("220.0", "last call"), "220"), "{s:?}");
    assert_eq!(r.m.lives[L].stats.context, Some(2000));
}

/// What nobody can attribute leaves: no call ended yet, or one ended
/// ambiguous; the context and the breakdown still the first turn's.
fn unmeasured(r: &Rig, what: &str) {
    assert_eq!(r.m.lives[L].stats.context, Some(2000), "{what}: the context is the first turn's");
    let b = r.breakdown();
    assert_eq!((b.total, b.unpaired, row(&b, Part::User)), (Some(2000), None, 100), "{what}: {b:?}");
}

/// One call ended inexact (ambiguous, or cut short): counted once; its
/// output the estimate, its prompt and cache unknown, untimed; the turn
/// has no average; the next turn's estimate calibrated as before (× 2).
/// It counts `then` calls, before the turn's end and after: a response
/// begun since is one, at its start (round 7), silent or not (round 6).
fn inexact(r: &mut Rig, at: u64, out: &str, then: &str, what: &str) {
    let s = r.shown(at);
    assert_eq!((s.calls.as_str(), s.avg.as_str()), (then, "—"), "{what}: {s:?}");
    assert_eq!(s.turn, ["—", out, "—", "—"].map(String::from), "{what}: {s:?}");
    assert_eq!(speed(&s), ("—", "last call"), "{what}: {s:?}");
    unmeasured(r, what);
    r.live(at + 100, idle());
    let s = r.shown(at + 200);
    assert_eq!((s.turn_label, s.calls.as_str()), (crate::fonts::label::LAST_TURN, then), "{what}");
    assert_eq!(s.turn, ["—", out, "—", "—"].map(String::from), "{what}: {s:?}");
    r.live(20_000, started());
    r.deltas(21_000, 11, 100);
    assert_eq!(r.shown(22_050).turn[1], "≈220", "{what}: the next call calibrated by the first turn alone");
}

fn rig() -> Rig {
    Rig::new(false, &[json!({"role": "user", "content": "u".repeat(400)})], vec![])
}

/// Shady's counterexample 1, and its fast form: in one response, a side
/// `Usage` (unnamed, or under the session's model), its output pausing
/// 50, 650 or 850 ms, then going on to its own `Usage` and a tool. No
/// boundary came between: one call, ambiguous, whatever the pause; with
/// the section reading it all along or only at the end.
#[test]
fn a_side_usage_then_a_pause_is_one_ambiguous_call() {
    for side in SIDES {
        for gap in [50, 650, 850] {
            for look in [true, false] {
                let what = format!("side {side:?}, a pause of {gap} ms, looked at: {look}");
                let mut r = rig();
                first_turn(&mut r);
                r.live(3000, started());
                r.live(3500, response_start());
                r.deltas(4000, 10, 100);
                r.live(4950, usage_of(side, 3000, 1));
                if look {
                    let s = r.shown(4950 + gap - 1);
                    // The response begun: counted at its start (round 7).
                    assert_eq!((s.calls.as_str(), speed(&s).1), ("1", if gap > 750 { "last call" } else { "≈ live" }), "{what}: {s:?}");
                    if gap > 750 {
                        assert_eq!(speed(&s).0, "220.0", "{what}: the first turn's call, said so");
                    }
                    unmeasured(&r, &what);
                }
                // 21 deltas at 20 estimated tokens each (× 2).
                r.deltas(4950 + gap, 11, 100);
                r.live(7000, usage_of(None, 3010, 600));
                r.live(7001, tool_result());
                inexact(&mut r, 7100, "≈420", "1", &what);
            }
        }
    }
}

/// Shady's counterexample 2, and its mirror: after the response's last
/// output, its own `Usage` and a side one (unnamed, or under the session's
/// model), in either order, then a real boundary (a tool, the turn's end,
/// the next response). Neither overwrites the other: one call, ambiguous.
#[test]
fn two_usages_before_a_boundary_are_one_ambiguous_call() {
    for side in SIDES {
        for own_first in [true, false] {
            for (b, boundary) in [("a tool", tool_result()), ("the turn's end", idle()), ("the next response", response_start())] {
                let what = format!("side {side:?}, own first: {own_first}, then {b}");
                let mut r = rig();
                first_turn(&mut r);
                r.live(3000, started());
                r.live(3500, response_start());
                r.deltas(4000, 11, 100);
                let (own, other) = (usage_of(None, 3010, 600), usage_of(side, 2000, 1));
                let (a, z) = if own_first { (own, other) } else { (other, own) };
                r.live(5100, a);
                r.live(5150, z);
                r.live(5200, boundary);
                // The next response began and said nothing before the
                // turn's end: a call all the same (round 6).
                inexact(&mut r, 5300, "≈220", if b == "the next response" { "2" } else { "1" }, &what);
            }
        }
    }
}

/// Control: two responses of one turn, no tool between, told apart by the
/// second's start. Each is its own whole call: timed, counted, calibrating;
/// its prompt measured once the boundary confirms its `Usage` (not before).
#[test]
fn successive_responses_are_told_apart_by_their_start() {
    let mut r = rig();
    first_turn(&mut r);
    r.live(3000, started());
    r.live(3500, response_start());
    r.deltas(4000, 11, 100);
    r.live(5100, usage_of(None, 3010, 330));
    unmeasured(&r, "held: not yet the call's");
    r.live(5600, response_start());
    let s = r.shown(5700);
    // The second begun: counted at its start (round 7).
    assert_eq!((speed(&s), s.calls.as_str(), s.turn[1].as_str()), (("300.0", "last call"), "2", "330"), "{s:?}");
    assert_eq!(r.m.lives[L].stats.context, Some(4000));
    // Calibrated by both calls: (2 + 330 / 110) / 2.
    r.deltas(6000, 11, 100);
    assert_eq!(r.shown(7050).turn[1], "≈605", "330 and 110 × 2.5");
    r.live(7100, usage_of(None, 5010, 440));
    r.live(7101, idle());
    let s = r.shown(7200);
    assert_eq!((speed(&s), s.calls.as_str(), s.avg.as_str()), (("400.0", "last call"), "2", "350.0 tok/s"), "{s:?}");
    assert_eq!(s.turn, ["8.0k", "770", "1.8k", "180"].map(String::from), "{s:?}");
    assert_eq!(r.m.lives[L].stats.context, Some(6000));
    assert_eq!(r.breakdown().total, Some(6000));
}

/// Control: a response reset (a retry) before its `Usage`, then the retry
/// whole: two calls, the first without its `Usage` (`≈`, untimed), the
/// second timed and measured.
#[test]
fn a_reset_response_and_its_retry_are_two_calls() {
    let mut r = rig();
    first_turn(&mut r);
    r.live(3000, started());
    r.live(3500, response_start());
    r.deltas(4000, 6, 100);
    r.live(4600, response_reset());
    r.live(4700, response_start());
    r.deltas(5000, 11, 100);
    r.live(6100, usage_of(None, 3010, 330));
    r.live(6101, idle());
    let s = r.shown(6200);
    assert_eq!((speed(&s), s.calls.as_str(), s.avg.as_str()), (("300.0", "last call"), "2", "—"), "{s:?}");
    assert_eq!(s.turn, ["—", "≈450", "—", "—"].map(String::from), "{s:?}");
    assert_eq!(r.m.lives[L].stats.context, Some(4000));
}

/// A worker's start (`SubagentStart`: only the subagent tools send it, and
/// tools run once the response is whole) ends the call: a tool that leads
/// its lane sends no event of its own before its result, and the worker
/// it runs, under the session's own model, says its `Usage` before that
/// result. The call's own stands, timed and measured; the worker's is no
/// call of the turn.
#[test]
fn a_workers_start_ends_the_call_before_its_usage() {
    let mut r = rig();
    first_turn(&mut r);
    r.live(3000, started());
    r.live(3500, response_start());
    r.deltas(4000, 11, 100);
    r.live(5000, usage_of(None, 3010, 330));
    r.live(5100, json!({"ev": "stream", "event": {"kind": "agent", "agent": "subagent_start", "subagent_id": 1, "agent_name": "scout", "task_preview": "look"}}));
    r.live(9000, usage_of(Some(MODEL), 40_000, 900));
    r.live(9001, json!({"ev": "stream", "event": {"kind": "agent", "agent": "subagent_done", "subagent_id": 1, "agent_name": "scout", "result_preview": "done", "duration_secs": 3.9}}));
    r.live(9100, tool_result());
    let s = r.shown(9200);
    assert_eq!((speed(&s), s.calls.as_str()), (("330.0", "last call"), "1"), "{s:?}");
    assert_eq!(s.turn, ["3.0k", "330", "900", "90"].map(String::from), "{s:?}");
    assert_eq!(r.m.lives[L].stats.context, Some(4000));
    assert_eq!(r.breakdown().total, Some(4000));
}

/// A `Usage` heard while no call streams (a worker's under the session's
/// model, in a tool's run) moves neither the context nor the breakdown.
#[test]
fn a_usage_between_calls_measures_nothing() {
    let mut r = rig();
    first_turn(&mut r);
    r.live(3000, started());
    r.live(3500, response_start());
    r.deltas(4000, 11, 100);
    r.live(5000, usage_of(None, 3010, 330));
    r.live(5001, tool_result());
    assert_eq!(r.m.lives[L].stats.context, Some(4000));
    for side in SIDES {
        r.live(6000, usage_of(side, 50_000, 7));
        assert_eq!(r.m.lives[L].stats.context, Some(4000), "{side:?}");
        assert_eq!(r.breakdown().total, Some(4000), "{side:?}");
    }
}

/// The history appended while a call is open (its own reply, committed
/// before its tools run) is not in the prompt its `Usage` measured.
#[test]
fn the_breakdown_is_the_history_its_call_opened_with() {
    let mut r = rig();
    r.live(0, started());
    r.live(900, response_start());
    r.deltas(1000, 11, 100);
    r.live(2000, usage_of(None, 3010, 300));
    r.append(vec![json!({"role": "assistant", "content": [{"type": "text", "text": "a".repeat(4000)}]})]);
    r.live(2100, tool_result());
    let b = r.breakdown();
    assert_eq!((b.total, row(&b, Part::User), row(&b, Part::Assistant)), (Some(4000), 100, 0), "{b:?}");
}

// ── Round 3 (R2-B): the measured prompt's system prompt ────────────────

fn view_with(system: Option<u64>) -> Value {
    let mut v = json!({"model": MODEL, "context_window": 200_000});
    if let Some(t) = system {
        v["system_prompt"] = json!("s".repeat(t as usize * 4));
        v["prompt_inspection"] = json!(format!("{{\"generation\": 1, \"token_estimate\": {t}}}"));
    }
    v
}

fn set_system(r: &mut Rig, ms: u64, system: Option<u64>) {
    r.live(ms, json!({"ev": "setting_changed", "applied": {"setting": "system_prompt", "ok": true, "view": view_with(system)}}));
    assert_eq!(r.m.lives[L].stats.view.as_ref().and_then(|v| v.prompt_tokens), system, "applied");
}

/// A turn at `at` whose call measures a prompt of `total`.
fn measured_call(r: &mut Rig, at: u64, total: u64) {
    r.live(at, started());
    r.live(at + 900, response_start());
    r.deltas(at + 1000, 11, 100);
    r.live(at + 2000, usage_of(None, total - 990, 300));
    r.live(at + 2001, idle());
}

/// The breakdown's system prompt (known, its tokens), its total, its user
/// row: the same kept and made fresh.
fn epoch(r: &Rig) -> (bool, u64, Option<u64>, u64) {
    let b = r.breakdown();
    (b.system_known, row(&b, Part::System), b.total, row(&b, Part::User))
}

/// The system prompt changes after a measured call, and no call follows:
/// the breakdown is still that call's prompt, its system prompt as it was
/// (absent, 100, 16,000, absent again), until the next call measures one
/// with the new.
#[test]
fn the_measured_breakdown_keeps_its_system_prompt() {
    let mut r = rig();
    measured_call(&mut r, 0, 4000);
    assert_eq!(epoch(&r), (false, 0, Some(4000), 100), "no system prompt sent");
    set_system(&mut r, 3000, Some(100));
    assert_eq!(epoch(&r), (false, 0, Some(4000), 100), "absent to known: still the call's");
    measured_call(&mut r, 4000, 5000);
    assert_eq!(epoch(&r), (true, 100, Some(5000), 100));
    set_system(&mut r, 7000, Some(16_000));
    assert_eq!(epoch(&r), (true, 100, Some(5000), 100), "a larger one: still the call's");
    measured_call(&mut r, 8000, 19_000);
    assert_eq!(epoch(&r), (true, 16_000, Some(19_000), 100), "the next call's is the new one");
    set_system(&mut r, 11_000, None);
    assert_eq!(epoch(&r), (true, 16_000, Some(19_000), 100), "known to absent: still the call's");
    measured_call(&mut r, 12_000, 3000);
    assert_eq!(epoch(&r), (false, 0, Some(3000), 100));
    // Changed while a call streams: that call's request had the prompt it
    // opened with; the next has the new.
    r.live(15_000, started());
    r.live(15_900, response_start());
    r.deltas(16_000, 6, 100);
    set_system(&mut r, 16_550, Some(500));
    r.deltas(16_600, 5, 100);
    r.live(17_000, usage_of(None, 5010, 300));
    r.live(17_001, idle());
    assert_eq!(epoch(&r), (false, 0, Some(6000), 100), "the call opened with none");
    measured_call(&mut r, 18_000, 7000);
    assert_eq!(epoch(&r), (true, 500, Some(7000), 100));
}

// ── Round 4 (R3-A): a call cut short ───────────────────────────────────

/// The engine's residual `Usage` (agent-engine `runtime/api.rs`,
/// `emit_residual_usage`): a stream that dies before its `message_delta`
/// (a cancel, a provider's failure, a retry) bills what its
/// `message_start` said once, after the partial output: the prompt's
/// tokens and the output's placeholder (`1` in the engine's probed live
/// shape `PROBED_LIVE_START` and its cancelled-stream test, else `0`),
/// never the output's total. Unnamed, as the engine sends it.
fn residual(placeholder: u64) -> Value {
    usage_of(None, 3010, placeholder)
}

fn aborted() -> Value {
    json!({"ev": "aborted", "context_saved": true})
}

/// The provider's failure, as the actor forwards it before the turn's end
/// (agent-core `TurnError`).
fn failed() -> Value {
    json!({"ev": "stream", "event": {"kind": "session", "session": "error", "message": "provider request failed: overloaded",
        "outcome": {"kind": "provider_failed", "code": "overloaded_error", "correlation_id": "turn-1-0"}}})
}

/// The engine's retry notice (`SessionEvent::Retry`), before its reset.
fn retrying() -> Value {
    json!({"ev": "stream", "event": {"kind": "session", "session": "notice", "text": "API stream error, retrying (1/10)", "retry": true}})
}

fn tool_started() -> Value {
    json!({"ev": "stream", "event": {"kind": "llm", "llm": "tool_started", "tool_id": "t1"}})
}

/// Shady's R3-A: a response streams (110 estimated, × 2), or nothing yet;
/// its stream dies before its end, the engine bills its residual `Usage`
/// (output 0 or 1), and the turn ends aborted or failed, or the session
/// ends (its actor gone, no `Idle` after it). The call is counted; its
/// output the estimate (`—`, none streamed), its prompt and cache
/// unknown, its rate and the turn's average none; it calibrates nothing
/// (the next call's estimate as after the first turn) and measures no
/// prompt.
#[test]
fn a_call_cut_short_is_never_exact() {
    let ended = json!({"ev": "ended", "reason": "killed"});
    for (how, end) in [("aborted", vec![aborted(), idle()]), ("failed", vec![failed(), idle()]), ("ended", vec![ended])] {
        for placeholder in [0, 1] {
            for streamed in [true, false] {
                let what = format!("{how}, its residual output {placeholder}, streamed: {streamed}");
                let mut r = rig();
                first_turn(&mut r);
                r.live(3000, started());
                r.live(3500, response_start());
                if streamed {
                    r.deltas(4000, 11, 100);
                }
                r.live(5100, residual(placeholder));
                for (i, e) in end.iter().enumerate() {
                    r.live(5200 + i as u64, e.clone());
                }
                inexact(&mut r, 5300, if streamed { "≈220" } else { "—" }, "1", &what);
            }
        }
    }
}

/// Its retry: the attempt streams (60 estimated, × 2) or not, dies, the
/// engine bills its residual `Usage` (0 or 1), says it retries and resets
/// the response; the retry streams whole to its own `Usage`. Two calls:
/// the attempt's output only the estimate, so the turn's is `≈`, its
/// prompt and cache unknown, its average none; the retry timed (440 over
/// 1.1 s), measuring its prompt, the calibration its alone:
/// (2 + 440 / 110) / 2 = 3.
#[test]
fn a_reset_attempts_residual_usage_is_not_its_output() {
    for placeholder in [0, 1] {
        for streamed in [true, false] {
            let what = format!("its residual output {placeholder}, streamed: {streamed}");
            let mut r = rig();
            first_turn(&mut r);
            r.live(3000, started());
            r.live(3500, response_start());
            if streamed {
                r.deltas(4000, 6, 100);
            }
            r.live(4600, residual(placeholder));
            r.live(4601, retrying());
            r.live(4602, response_reset());
            r.live(5500, response_start());
            r.deltas(6000, 11, 100);
            r.live(7100, usage_of(None, 5010, 440));
            r.live(7101, idle());
            let s = r.shown(7200);
            assert_eq!((speed(&s), s.calls.as_str(), s.avg.as_str()), (("400.0", "last call"), "2", "—"), "{what}: {s:?}");
            let out = if streamed { "≈560" } else { "≈440" };
            assert_eq!(s.turn, ["—", out, "—", "—"].map(String::from), "{what}: {s:?}");
            assert_eq!(r.m.lives[L].stats.context, Some(6000), "{what}: the retry measured its prompt");
            r.live(20_000, started());
            r.deltas(21_000, 11, 100);
            assert_eq!(r.shown(22_050).turn[1], "≈330", "{what}: the next call calibrated by the retry alone");
        }
    }
}

/// Controls: a call's own `Usage`, then a tool's start, ends it exact. An
/// abort in that tool's run, or in the next response (cut short with its
/// residual `Usage`), takes nothing of it: its tokens, rate, prompt and
/// calibration stand, (2 + 330 / 110) / 2 = 2.5.
#[test]
fn an_abort_after_a_whole_call_keeps_it() {
    for next in [false, true] {
        let what = format!("the next response cut short: {next}");
        let mut r = rig();
        first_turn(&mut r);
        r.live(3000, started());
        r.live(3500, response_start());
        r.deltas(4000, 11, 100);
        r.live(5100, usage_of(None, 3010, 330));
        r.live(5101, tool_started());
        assert_eq!(r.m.lives[L].stats.context, Some(4000), "{what}: the tool's start ends the call");
        if next {
            r.live(8000, tool_result());
            r.live(8100, response_start());
            // 50 estimated, × 2.5.
            r.deltas(8500, 5, 100);
            r.live(9000, residual(1));
        }
        r.live(9100, aborted());
        r.live(9101, idle());
        let s = r.shown(9200);
        if next {
            assert_eq!((speed(&s), s.calls.as_str(), s.avg.as_str()), (("—", "last call"), "2", "—"), "{what}: {s:?}");
            assert_eq!(s.turn, ["—", "≈455", "—", "—"].map(String::from), "{what}: {s:?}");
        } else {
            assert_eq!((speed(&s), s.calls.as_str(), s.avg.as_str()), (("300.0", "last call"), "1", "300.0 tok/s"), "{what}: {s:?}");
            assert_eq!(s.turn, ["3.0k", "330", "900", "90"].map(String::from), "{what}: {s:?}");
        }
        assert_eq!(r.m.lives[L].stats.context, Some(4000), "{what}");
        assert_eq!(r.breakdown().total, Some(4000), "{what}");
        r.live(20_000, started());
        r.deltas(21_000, 11, 100);
        assert_eq!(r.shown(22_050).turn[1], "≈275", "{what}: calibrated by the whole call");
    }
}

// ── Round 5: only ever a downgrade ─────────────────────────────────────

/// Shady's R4-A: a response streams (440 bytes over 1 s: 110 estimated,
/// × 2); its HTTP body ends cleanly before its `message_delta`, no
/// failure, no cancel. The engine keeps the partial text, bills its
/// residual `Usage` (output 0 or 1: the start's placeholder) and ends the
/// turn whole: `Idle`, no `Error` or abort after it. That `Usage` bills
/// under a token per 16 bytes streamed: not the call's total. The call is
/// counted, its output the estimate, its prompt and cache unknown,
/// untimed; it calibrates nothing and measures no prompt.
#[test]
fn a_clean_eofs_residual_usage_is_not_the_calls_total() {
    for placeholder in [0, 1] {
        let what = format!("a clean EOF, its residual output {placeholder}");
        let mut r = rig();
        first_turn(&mut r);
        r.live(3000, started());
        r.live(3500, response_start());
        r.deltas(4000, 11, 100);
        r.live(5100, residual(placeholder));
        r.live(5101, idle());
        inexact(&mut r, 5200, "≈220", "1", &what);
    }
}

/// Its controls: a whole small response (`OK`, 2 bytes, billed 1) is
/// exact: its rate (1 over 0.1 s), its prompt, the turn's numbers; too
/// small to calibrate (the next call's estimate as after the first turn).
/// And the bound's edge: 440 bytes billed 28 tokens (15.7 bytes a token)
/// is exact and calibrates, (2 + 28 / 110) / 2; billed 27 (16.3) is not.
#[test]
fn a_usage_no_lower_than_what_streamed_stays_exact() {
    let mut r = rig();
    first_turn(&mut r);
    r.live(3000, started());
    r.live(3500, response_start());
    r.live(4000, text(2));
    r.live(4100, usage_of(None, 3010, 1));
    r.live(4101, idle());
    let s = r.shown(4200);
    assert_eq!((speed(&s), s.calls.as_str(), s.avg.as_str()), (("10.0", "last call"), "1", "10.0 tok/s"), "{s:?}");
    assert_eq!(s.turn, ["3.0k", "1", "900", "90"].map(String::from), "{s:?}");
    assert_eq!(r.m.lives[L].stats.context, Some(4000), "its prompt measured");
    r.live(20_000, started());
    r.deltas(21_000, 11, 100);
    assert_eq!(r.shown(22_050).turn[1], "≈220", "too small to calibrate");

    for (out, exact) in [(28, true), (27, false)] {
        let what = format!("440 bytes billed {out}");
        let mut r = rig();
        first_turn(&mut r);
        r.live(3000, started());
        r.live(3500, response_start());
        r.deltas(4000, 11, 100);
        r.live(5100, usage_of(None, 3010, out));
        r.live(5101, idle());
        if !exact {
            inexact(&mut r, 5200, "≈220", "1", &what);
            continue;
        }
        let s = r.shown(5200);
        assert_eq!((speed(&s), s.calls.as_str()), (("25.5", "last call"), "1"), "{what}: {s:?}");
        assert_eq!(s.turn, ["3.0k", "28", "900", "90"].map(String::from), "{what}: {s:?}");
        assert_eq!(r.m.lives[L].stats.context, Some(4000), "{what}");
        r.live(20_000, started());
        r.deltas(21_000, 11, 100);
        assert_eq!(r.shown(22_050).turn[1], "≈124", "{what}: calibrated by it");
    }
}

fn steered() -> Value {
    json!({"ev": "stream", "event": {"kind": "agent", "agent": "steering_delivered", "message": "and the tests"}})
}

fn tool_use_start(name: &str, id: &str) -> Value {
    json!({"ev": "stream", "event": {"kind": "llm", "llm": "tool_use_start", "tool_name": name, "tool_id": id}})
}

fn tool_use(name: &str, id: &str) -> Value {
    json!({"ev": "stream", "event": {"kind": "llm", "llm": "tool_use", "tool_name": name, "tool_id": id, "input": {}}})
}

/// Where response A ends and B starts, as the engine's outer loop sends it.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Between {
    /// A asks for a tool; it runs; B answers.
    Tool,
    /// A answers with text alone; steering came in while it streamed: the
    /// loop drains it (`SteeringDelivered`) and calls again.
    Steering,
    /// A asks for `context_checkpoint` with another tool: the loop rejects
    /// the batch into the history, no tool's event, and calls again.
    Checkpoint,
    /// A asks for a tool; it runs; B is silent (no output).
    Silent,
}

/// How a cloud turn's `Usage` came: one a response, or not.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Billed {
    /// Gemini: none.
    None,
    Each,
    /// A's missing.
    OnlyB,
    /// A's twice.
    ExtraA,
}

/// Shady's R4-B: a turn of two requests, A (11 deltas from 4 s, 110
/// estimated, × 2) and B (11 from 5.4 s, 400 ms after A's end and its
/// `Usage`), with or without their `ResponseStart`s, as `between` and
/// `billed` say. Without them (the Gemini and cloud transports) where A
/// ends can't be told: the turn's calls `—` (never `1`, whatever its
/// `Usage` was, one a response, missing or extra), its output the
/// estimate, its prompt and cache unknown, no rate after it ("no call
/// boundaries") nor average; its time to first token stands; while it
/// streams the rate is the stream's (`≈ stream`), never a call's; it
/// calibrates nothing, measures no prompt. With them (the Anthropic and
/// OpenAI transports, the control): two calls, exact, and B's live rate
/// its own (none in its first half second, then B's alone).
#[test]
fn no_response_start_no_calls_numbers() {
    let cases = [
        (Between::Tool, Billed::None),
        (Between::Steering, Billed::None),
        (Between::Checkpoint, Billed::None),
        (Between::Silent, Billed::None),
        (Between::Tool, Billed::Each),
        (Between::Steering, Billed::Each),
        (Between::Steering, Billed::OnlyB),
        (Between::Steering, Billed::ExtraA),
        (Between::Checkpoint, Billed::Each),
        (Between::Silent, Billed::Each),
    ];
    for start in [false, true] {
        for (between, billed) in cases {
            // The control's transports bill each response once.
            if start && billed != Billed::Each {
                continue;
            }
            let what = format!("{between:?}, billed {billed:?}, ResponseStart: {start}");
            let bill = |r: &mut Rig, at: u64, input: u64, out: u64| r.live(at, usage_of(None, input, out));
            let mut r = rig();
            first_turn(&mut r);
            r.live(3000, started());
            if start {
                r.live(3500, response_start());
            }
            r.deltas(4000, 11, 100);
            if between == Between::Checkpoint {
                // 18 + 4 bytes more of A: 5.5 estimated, × 2.
                r.live(5001, tool_use_start("context_checkpoint", "t1"));
                r.live(5002, tool_use("context_checkpoint", "t1"));
                r.live(5003, tool_use_start("read", "t2"));
                r.live(5004, tool_use("read", "t2"));
            }
            let s = r.shown(4600);
            let note = if start { "≈ live" } else { "≈ stream" };
            // A's billed output: its estimate (× 2), the calibration kept.
            let a_out = if between == Between::Checkpoint { 231 } else { 220 };
            assert_eq!((s.speed_note, s.ttft.as_str()), (note, "1.00 s"), "{what}: A streams: {s:?}");
            if matches!(billed, Billed::Each | Billed::ExtraA) {
                bill(&mut r, 5100, 3010, a_out);
            }
            if billed == Billed::ExtraA {
                bill(&mut r, 5150, 3010, a_out);
            }
            match between {
                Between::Tool | Between::Silent => {
                    r.live(5101, tool_started());
                    r.live(5200, tool_result());
                }
                Between::Steering => r.live(5101, steered()),
                Between::Checkpoint => {}
            }
            if start {
                r.live(5300, response_start());
            }
            if between != Between::Silent {
                r.deltas(5400, 5, 100);
                // B's first half second (Shady #145 R2 P2-1), as the
                // fixture says it (R2-P3-1). With its `ResponseStart`, B is
                // a call of its own with no rate yet: the needle holds A's
                // real rate (its `Usage` at 5.1 s, timed from its first
                // output at 4 s), the odometer says it as `last call`.
                // Without, where A ended can't be told. A tool's start
                // (Tool) ended a stream, and B's own has no rate yet: the
                // needle holds A's estimate as last read, at that start
                // (11 deltas, 110 estimated, × 2, from 4 s to 5.101 s); the
                // odometer, `no call boundaries`. Else (Steering,
                // Checkpoint) nothing ended it: the stream goes on, its rate
                // `≈ stream` (from 4 s, over 1.8 s: A's 110 estimated, the
                // checkpoint's tools' 5.5 more, B's 5 deltas' 50, × 2). To a
                // thousandth of a token a second (the envelopes' times are
                // epoch seconds: a call's span is good to a microsecond).
                let a_est = if between == Between::Checkpoint { 115.5 } else { 110. };
                let (needle, figure, note, est) = match (start, between) {
                    (true, _) => {
                        let r = a_out as f64 / 1.1;
                        (Needle::Held(r), format!("{r:.1}"), "last call", false)
                    }
                    (false, Between::Tool) => (Needle::Held(220. / 1.101), "—".to_string(), "no call boundaries", false),
                    (false, _) => {
                        let r = (a_est + 50.) * 2. / 1.8;
                        (Needle::Live(r), format!("{r:.1}"), "≈ stream", true)
                    }
                };
                let s = r.shown(5800);
                let near = match (s.needle, needle) {
                    (Needle::Held(a), Needle::Held(b)) | (Needle::Live(a), Needle::Live(b)) => (a - b).abs() < 1e-3,
                    _ => false,
                };
                assert!(near, "{what}: B's first half second: the needle {:?}, want {needle:?}: {s:?}", s.needle);
                assert_eq!((speed(&s), s.speed_est), ((figure.as_str(), note), est), "{what}: B's first half second: {s:?}");
                r.deltas(5900, 5, 100);
                let s = r.shown(6300);
                if start {
                    // B's own: 10 deltas, 100 estimated, × 2, over 0.9 s.
                    assert_eq!(speed(&s), ("222.2", "≈ live"), "{what}: B's alone: {s:?}");
                } else {
                    assert_eq!((s.speed_note, s.speed_est), ("≈ stream", true), "{what}: B streams: {s:?}");
                }
                r.live(6400, text(40));
            }
            let b_out = if between == Between::Silent { 0 } else { 220 };
            if billed != Billed::None {
                bill(&mut r, 6500, 5010, b_out);
            }
            r.live(6501, idle());
            let s = r.shown(6600);
            if start {
                assert_eq!((s.calls.as_str(), s.ttft.as_str()), ("2", "1.00 s"), "{what}: {s:?}");
                let out = (a_out + b_out).to_string();
                assert_eq!(s.turn, ["8.0k", out.as_str(), "1.8k", "180"].map(String::from), "{what}: {s:?}");
                assert_eq!(r.m.lives[L].stats.context, Some(6000), "{what}: B measured its prompt");
                continue;
            }
            assert_eq!((s.calls.as_str(), s.avg.as_str(), s.ttft.as_str()), ("—", "—", "1.00 s"), "{what}: {s:?}");
            assert_eq!(speed(&s), ("—", "no call boundaries"), "{what}: {s:?}");
            let out = match between {
                Between::Silent => "≈220",
                Between::Checkpoint => "≈451",
                _ => "≈440",
            };
            assert_eq!(s.turn, ["—", out, "—", "—"].map(String::from), "{what}: {s:?}");
            unmeasured(&r, &what);
            r.live(20_000, started());
            r.deltas(21_000, 11, 100);
            assert_eq!(r.shown(22_050).turn[1], "≈220", "{what}: the next call calibrated by the first turn alone");
        }
    }
}

/// How much a turn's one request said.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Said {
    /// No `ResponseStart`, no output, no `Usage`.
    Nothing,
    /// Its `ResponseStart` alone.
    Started,
    /// Its `ResponseStart` and a `Usage` billing no output (the control).
    Billed,
}

/// A turn whose one request said nothing. Without its `ResponseStart` no
/// call was seen (this model's transport sends its starts, the first
/// turn's did: no response began), and none can be said not to have
/// been: every figure of the turn `—`, never `0`; the last call still the
/// first turn's. With it and no `Usage` (round 6): one call, nothing of it
/// known; the last call it, untimed. With a `Usage` billing a real zero
/// (the control): one call, exact, a zero said is a zero. None measures or
/// calibrates anything but the control's prompt.
#[test]
fn a_turn_of_one_silent_request_is_not_no_calls() {
    for said in [Said::Nothing, Said::Started, Said::Billed] {
        let what = format!("{said:?}");
        let mut r = rig();
        first_turn(&mut r);
        r.live(3000, started());
        if said != Said::Nothing {
            r.live(3500, response_start());
        }
        if said == Said::Billed {
            r.live(4000, usage_of(None, 3010, 0));
        }
        r.live(4001, idle());
        let s = r.shown(4100);
        let (calls, turn, hero, ctx) = match said {
            Said::Nothing => ("—", ["—", "—", "—", "—"], ("220.0", "last call"), 2000),
            Said::Started => ("1", ["—", "—", "—", "—"], ("—", "last call"), 2000),
            Said::Billed => ("1", ["3.0k", "0", "900", "90"], ("—", "last call"), 4000),
        };
        assert_eq!((s.calls.as_str(), s.avg.as_str()), (calls, "—"), "{what}: {s:?}");
        assert_eq!(s.turn, turn.map(String::from), "{what}: {s:?}");
        assert_eq!(speed(&s), hero, "{what}: {s:?}");
        assert_eq!(r.m.lives[L].stats.context, Some(ctx), "{what}");
        r.live(20_000, started());
        r.deltas(21_000, 11, 100);
        assert_eq!(r.shown(22_050).turn[1], "≈220", "{what}: calibrated by the first turn alone");
    }
}

// ── Round 6 (R5-A): a response begun and silent ────────────────────────

/// Shady's R5-A: a response begins (`ResponseStart`: the API took the
/// request and its stream opened) and says nothing, no output and no
/// `Usage`: cancelled or failed before its first event, reset for a retry
/// refused before its stream, the session gone, or ended whole with no
/// `Usage` (an empty reply after a tool). Alone, or after A (whole) and
/// A's tool. It is a call whose numbers are unknown: counted; the turn's
/// output `≈` (A's, nothing estimated of it), its prompt and cache `—`, no
/// average; the last call it, untimed, never A labelled as it. A's own
/// stand: its prompt the context, its calibration the next call's,
/// (2 + 330 / 110) / 2 = 2.5.
#[test]
fn a_response_begun_and_silent_is_a_call() {
    let ends = [
        ("aborted", vec![aborted(), idle()]),
        ("failed", vec![failed(), idle()]),
        ("reset, its retry refused", vec![retrying(), response_reset(), failed(), idle()]),
        ("the session ended", vec![json!({"ev": "ended", "reason": "killed"})]),
        ("ended whole, no Usage", vec![idle()]),
    ];
    for after_a in [false, true] {
        for (how, end) in &ends {
            let what = format!("{how}, after A: {after_a}");
            let mut r = rig();
            first_turn(&mut r);
            r.live(3000, started());
            if after_a {
                r.live(3500, response_start());
                r.deltas(4000, 11, 100);
                r.live(5100, usage_of(None, 3010, 330));
                r.live(5101, tool_started());
                r.live(8000, tool_result());
            }
            r.live(8100, response_start());
            for (i, e) in end.iter().enumerate() {
                r.live(8200 + i as u64, e.clone());
            }
            let s = r.shown(8300);
            let (calls, out, ctx, next) = if after_a { ("2", "≈330", 4000, "≈275") } else { ("1", "—", 2000, "≈220") };
            assert_eq!((s.calls.as_str(), s.avg.as_str()), (calls, "—"), "{what}: {s:?}");
            assert_eq!(s.turn, ["—", out, "—", "—"].map(String::from), "{what}: {s:?}");
            assert_eq!(speed(&s), ("—", "last call"), "{what}: the last call is the silent one: {s:?}");
            assert_eq!(r.m.lives[L].stats.context, Some(ctx), "{what}: nothing of the silent one's measured");
            r.live(20_000, started());
            r.deltas(21_000, 11, 100);
            assert_eq!(r.shown(22_050).turn[1], next, "{what}: calibrated as before it");
        }
    }
}

/// Its control: the silent response says its `Usage`, a real zero output.
/// Two calls, exact: the turn's tokens both's, its average A's (B streamed
/// nothing, for no time: a reported zero adds neither tokens nor time to
/// TURN AVG, and is no unknown either; round 7's rule), the last call B's
/// (no output, no rate), the context B's prompt. (An abort while A's tool runs, no response begun
/// after it, takes nothing of A: [`an_abort_after_a_whole_call_keeps_it`].)
#[test]
fn a_silent_response_with_its_usage_is_exact() {
    let mut r = rig();
    first_turn(&mut r);
    r.live(3000, started());
    r.live(3500, response_start());
    r.deltas(4000, 11, 100);
    r.live(5100, usage_of(None, 3010, 330));
    r.live(5101, tool_started());
    r.live(8000, tool_result());
    r.live(8100, response_start());
    r.live(8200, usage_of(None, 5010, 0));
    r.live(8201, idle());
    let s = r.shown(8300);
    assert_eq!((s.calls.as_str(), s.avg.as_str(), s.ttft.as_str()), ("2", "300.0 tok/s", "1.00 s"), "{s:?}");
    assert_eq!(s.turn, ["8.0k", "330", "1.8k", "180"].map(String::from), "{s:?}");
    assert_eq!(speed(&s), ("—", "last call"), "{s:?}");
    assert_eq!(r.m.lives[L].stats.context, Some(6000));
}

// ── Round 6 (R5-B): a turn is whole only if heard from its start ───────

/// The history of a turn whose first round (A, its tool, its result) a
/// checkpoint committed.
fn round_a() -> Vec<Value> {
    vec![
        json!({"role": "user", "content": "u".repeat(400)}),
        json!({"role": "assistant", "content": [{"type": "text", "text": "a".repeat(440)},
            {"type": "tool_use", "id": "t1", "name": "read", "input": {"path": "a.rs"}}]}),
        json!({"role": "user", "content": [{"type": "tool_result", "tool_use_id": "t1", "content": "r".repeat(400)}]}),
    ]
}

/// Shady's R5-B: a round checkpoint drops the replay's output and keeps
/// the turn's start (and any `Usage`: A's none here, Gemini sends none,
/// cloud may not). Attached after A's round (A in the history, the replay
/// the turn's start alone), then B streams from 5 s, bounded (its
/// `ResponseStart`) or not. Fresh, or a reconnect after this desk heard A
/// (its first token 1 s in). The turn runs (not waits: its first output
/// may be gone), and its first token time is never start-to-B: `—`, nor
/// the 1 s heard before the attach (an attach keeps nothing of a turn);
/// its count, tokens and average `—`. B's own figures stand, a bounded B
/// seen whole timed (220 over 1.1 s).
#[test]
fn a_checkpointed_replay_times_no_first_token() {
    for reconnect in [false, true] {
        for bounded in [false, true] {
            let what = format!("reconnect: {reconnect}, B bounded: {bounded}");
            let mut r = if reconnect {
                let mut r = Rig::new(false, &round_a()[..1], vec![]);
                r.live(0, started());
                if bounded {
                    r.live(900, response_start());
                }
                r.deltas(1000, 11, 100);
                assert_eq!(r.shown(1100).ttft, "1.00 s", "{what}: heard live");
                r.live(2100, tool_started());
                r.live(3000, tool_result());
                r.reattach(true, vec![env(1, 0, started())], None);
                r
            } else {
                Rig::new(true, &round_a(), vec![env(1, 0, started())])
            };
            assert_eq!(r.shown(4000).state, State::Running, "{what}: not waiting");
            if bounded {
                r.live(4900, response_start());
            }
            r.deltas(5000, 11, 100);
            let s = r.shown(5550);
            assert_eq!((s.state, s.ttft.as_str()), (State::Streaming, "—"), "{what}: never start-to-B: {s:?}");
            if bounded {
                r.live(6100, usage_of(None, 5010, 220));
            }
            r.live(6101, idle());
            let s = r.shown(6200);
            assert_eq!([s.ttft.as_str(), s.calls.as_str(), s.avg.as_str()], ["—", "—", "—"], "{what}: {s:?}");
            assert_eq!(s.turn, ["—", "—", "—", "—"].map(String::from), "{what}: {s:?}");
            let hero = if bounded { ("200.0", "last call") } else { ("—", "no call boundaries") };
            assert_eq!(speed(&s), hero, "{what}: B's own: {s:?}");
        }
    }
}

/// Its control: the replay whole, A's start and first output in it (no
/// checkpoint yet). Nothing in a replay tells it from a trimmed one, so
/// the simple rule holds: a turn's start from a replay times no first
/// token (`—`, where the turn heard live reads 1.00 s, as in
/// [`a_response_begun_and_silent_is_a_call`]'s first turn). A's own call,
/// seen whole in it, is timed (220 over 1.1 s).
#[test]
fn a_whole_replay_times_no_first_token_either() {
    let mut replay = vec![env(1, 0, started()), env(2, 900, response_start())];
    replay.extend((0..11).map(|i| env(3 + i, 1000 + i * 100, text(40))));
    replay.push(env(20, 2100, usage(220)));
    let mut r = Rig::new(true, &[], replay);
    r.live(2101, tool_started());
    let s = r.shown(2200);
    assert_eq!([s.ttft.as_str(), s.calls.as_str(), s.avg.as_str()], ["—", "—", "—"], "{s:?}");
    assert_eq!(speed(&s), ("200.0", "last call"), "{s:?}");
}

// ── Round 6: what else breaks a turn's wholeness ──────────────────────

/// The daemon's word that it dropped events of this stream and carried on
/// (a client that couldn't keep up; `protocol::stream_lagged`).
fn lagged() -> Value {
    json!({"ev": "system_notice", "text": "event stream lagged; 3 dropped"})
}

/// The daemon dropped events of this stream: what can't be told (a
/// call's output, its `Usage`, a whole response). The turn is not whole
/// from then: its first token time (even the one heard before the gap),
/// count, tokens and average `—`. The call open across the gap is a call
/// without its `Usage` (untimed, measuring and calibrating nothing); the
/// next response begun after it is seen whole: its rate, its prompt. A gap
/// while no call is open may hold a whole response: the last call is not
/// known. The next turn heard from its start is whole again.
#[test]
fn a_lagged_stream_is_not_whole() {
    let mut r = rig();
    first_turn(&mut r);
    r.live(3000, started());
    r.live(3500, response_start());
    r.deltas(4000, 6, 100);
    assert_eq!(r.shown(4550).ttft, "1.00 s");
    r.live(4600, lagged());
    r.deltas(4700, 5, 100);
    r.live(5100, usage_of(None, 3010, 330));
    r.live(5101, tool_started());
    let s = r.shown(5200);
    assert_eq!([s.ttft.as_str(), s.calls.as_str(), s.avg.as_str()], ["—", "—", "—"], "{s:?}");
    assert_eq!(s.turn, ["—", "—", "—", "—"].map(String::from), "{s:?}");
    assert_eq!(speed(&s), ("—", "last call"), "the call across the gap: {s:?}");
    assert_eq!(r.m.lives[L].stats.context, Some(2000), "it measured nothing");
    r.live(8000, tool_result());
    r.live(8100, response_start());
    r.deltas(8200, 11, 100);
    r.live(9300, usage_of(None, 5010, 220));
    r.live(9301, tool_started());
    let s = r.shown(9400);
    assert_eq!(speed(&s), ("200.0", "last call"), "B, begun after the gap: {s:?}");
    assert_eq!([s.ttft.as_str(), s.calls.as_str()], ["—", "—"], "{s:?}");
    assert_eq!(r.m.lives[L].stats.context, Some(6000), "B's prompt");
    // A gap while no call is open: here it held the tool's result, C's
    // start and C's first output. C, heard from its middle, is a call
    // (`last call`, not `no call boundaries`), but nothing of its own is
    // known: its `Usage` measures nothing, its start unheard.
    r.live(9500, lagged());
    assert_eq!(speed(&r.shown(9550)), ("—", "last call"), "a response may have ended in the gap");
    r.deltas(9600, 5, 100);
    r.live(10_100, usage_of(None, 6010, 100));
    r.live(10_101, idle());
    assert_eq!(speed(&r.shown(10_200)), ("—", "last call"), "C, from its middle");
    assert_eq!(r.m.lives[L].stats.context, Some(6000), "still B's: C's start unheard");
    r.live(20_000, started());
    r.live(20_500, response_start());
    r.deltas(21_000, 11, 100);
    r.live(22_100, usage_of(None, 7010, 220));
    r.live(22_101, idle());
    let s = r.shown(22_200);
    assert_eq!([s.ttft.as_str(), s.calls.as_str()], ["1.00 s", "1"], "the next turn, heard whole: {s:?}");
    assert_eq!(s.turn[0], "7.0k", "{s:?}");
    // A gap while a turn waits for its first token: it may have come.
    r.live(30_000, started());
    assert_eq!(r.shown(30_100).state, State::Waiting);
    r.live(30_200, lagged());
    let s = r.shown(30_300);
    assert_eq!((s.state, s.ttft.as_str()), (State::Running, "—"), "{s:?}");
}

/// The session's model set to `model` (`setting_changed`).
fn model_set(model: &str) -> Value {
    json!({"ev": "setting_changed", "applied": {"setting": "model", "ok": true,
        "view": {"model": model, "thinking_level": "off", "reasoning_level": "off", "context_window": 1_000_000}}})
}

/// A change of model may change the transport (Gemini's and cloud's send
/// no `ResponseStart`): a request after it may go unseen. The last call
/// is then not known to be the last (`—`), and a turn it changes in is not
/// whole. The same model set again (the control) changes nothing.
#[test]
fn a_change_of_model_is_another_transport() {
    let mut r = rig();
    first_turn(&mut r);
    r.live(2500, model_set(MODEL));
    assert_eq!(speed(&r.shown(2600)), ("220.0", "last call"), "the same model");
    r.live(2700, model_set("google/gemini-3-pro"));
    assert_eq!(speed(&r.shown(2800)), ("—", "no call timed yet"), "another");

    let mut r = rig();
    first_turn(&mut r);
    r.live(3000, started());
    r.live(3500, response_start());
    r.deltas(4000, 11, 100);
    r.live(5100, usage_of(None, 3010, 330));
    r.live(5101, tool_started());
    r.live(6000, model_set("google/gemini-3-pro"));
    r.live(8000, tool_result());
    r.live(9000, idle());
    let s = r.shown(9100);
    assert_eq!([s.ttft.as_str(), s.calls.as_str(), s.avg.as_str()], ["—", "—", "—"], "{s:?}");
    assert_eq!(s.turn, ["—", "—", "—", "—"].map(String::from), "{s:?}");
    assert_eq!(speed(&s), ("—", "no call timed yet"), "{s:?}");
}

// ── Round 6: the bound is a threshold, not a tokenizer ─────────────────

fn say(t: &str) -> Value {
    json!({"ev": "stream", "event": {"kind": "llm", "llm": "text", "text": t}})
}

/// The 16-bytes-a-token bound is a conservative threshold, not a
/// tokenizer's law: valid output can run denser (Shady's `tiktoken`
/// checks: 32 spaces are one token, `.translatesAutoresizingMaskIntoConstraints`,
/// 42 bytes, one). Such a response billed its true total (here, one token
/// a delta: synthetic, as every fixture's billing) is downgraded on
/// purpose: counted, its output the estimate, untimed, measuring and
/// calibrating nothing. A loss of precision, never a wrong number.
#[test]
fn a_dense_valid_response_is_downgraded_on_purpose() {
    for (piece, est) in [(" ".repeat(32), "≈176"), (".translatesAutoresizingMaskIntoConstraints".to_string(), "≈231")] {
        let what = format!("11 × {:?}, billed 11", piece);
        let mut r = rig();
        first_turn(&mut r);
        r.live(3000, started());
        r.live(3500, response_start());
        for i in 0..11 {
            r.live(4000 + i * 100, say(&piece));
        }
        r.live(5100, usage_of(None, 3010, 11));
        r.live(5101, idle());
        inexact(&mut r, 5200, est, "1", &what);
    }
}

// ── Round 7 (Shady #129 R6-A): CALLS counts the responses begun ────────

fn rev(r: &Rig) -> u64 {
    r.m.lives[L].stats.pace.rev
}

/// CALLS is the responses the turn began, each told at its
/// `ResponseStart` (the section draws it then): the open one with those
/// that ended, waiting, streaming or holding its `Usage`; never told again
/// at its end, however it ends. None begun is `—`.
#[test]
fn calls_count_the_responses_begun() {
    for end in ["completes", "aborts", "says nothing"] {
        let what = format!("B {end}");
        let mut r = Rig::idle();
        r.live(0, started());
        assert_eq!(r.shown(100).calls, "—", "{what}: none begun");
        let g = rev(&r);
        r.live(900, response_start());
        assert!(rev(&r) > g, "{what}: the section draws A's start");
        assert_eq!(r.shown(950).calls, "1", "{what}: A begun, waiting");
        r.deltas(1000, 11, 100);
        assert_eq!(r.shown(1500).calls, "1", "{what}: A streams");
        r.live(2000, usage(300));
        assert_eq!(r.shown(2050).calls, "1", "{what}: A holds its Usage");
        r.live(2001, tool_started());
        assert_eq!(r.shown(2050).calls, "1", "{what}: A ended, counted once");
        r.live(3000, tool_result());
        let g = rev(&r);
        r.live(3100, response_start());
        assert!(rev(&r) > g, "{what}: the section draws B's start");
        assert_eq!(r.shown(3150).calls, "2", "{what}: B begun, waiting");
        if end != "says nothing" {
            r.deltas(3200, 6, 100);
            assert_eq!(r.shown(3650).calls, "2", "{what}: B streams");
        }
        match end {
            "completes" => {
                r.live(3800, usage(150));
                assert_eq!(r.shown(3850).calls, "2", "{what}: B holds its Usage");
                r.live(3801, idle());
            }
            "aborts" => r.live(3800, json!({"ev": "aborted", "context_saved": true})),
            _ => r.live(3800, idle()),
        }
        let s = r.shown(4000);
        assert_eq!((s.state, s.calls.as_str()), (State::Idle, "2"), "{what}: B counted once: {s:?}");
    }
}

/// Where a response may have begun unheard, the count is not told: a
/// response with no `ResponseStart` (its requests can't be told apart; not
/// one more, nor the count before it), a lag, a replay's turn (its starts
/// heard or not).
#[test]
fn calls_are_not_told_where_a_start_may_be_unheard() {
    let mut r = Rig::idle();
    r.live(0, started());
    r.live(900, response_start());
    r.deltas(1000, 11, 100);
    r.live(2000, usage(300));
    r.live(2001, tool_result());
    assert_eq!(r.shown(2050).calls, "1");
    r.deltas(3000, 3, 100);
    let s = r.shown(3250);
    assert_eq!((s.state, s.calls.as_str()), (State::Streaming, "—"), "output with no start: {s:?}");

    let mut r = Rig::idle();
    r.live(0, started());
    r.live(900, response_start());
    assert_eq!(r.shown(950).calls, "1");
    r.live(1000, lagged());
    assert_eq!(r.shown(1100).calls, "—", "a lag");

    let mut r = Rig::new(true, &[], vec![env(1, 0, started()), env(2, 900, response_start()), env(3, 1000, text(40))]);
    assert_eq!(r.shown(1100).calls, "—", "a replay's turn, its start in it");
    r.live(2000, usage(300));
    r.live(2001, tool_result());
    r.live(2100, response_start());
    assert_eq!(r.shown(2150).calls, "—", "its next response, heard live: still the replay's turn");
}

// ── Round 7 (Shady #129 R6-B): no figure saturates ─────────────────────

/// A rate past the hero's five places says its bound, never a capped
/// figure: 20,000 tokens over 100 ms is `>99k`, not `99999`; the turn's
/// average the same; folded, the one line too.
#[test]
fn a_rate_over_the_cap_says_its_bound() {
    let mut r = Rig::idle();
    r.live(0, started());
    r.live(900, response_start());
    r.live(1000, text(40));
    r.live(1100, usage(20_000));
    r.live(1101, idle());
    let s = r.shown(1200);
    assert_eq!(speed(&s), (">99k", "last call"), "{s:?}");
    assert_eq!(s.speed.chars().count(), 5, "its box: {s:?}");
    assert_eq!(s.avg, ">99k tok/s", "{s:?}");
    assert_eq!(s.summary, ">99k tok/s last call", "{s:?}");
}

/// A prompt measured past the model's window (the window shrank under it:
/// the last measured prompt is kept across a change of model, main's
/// rule): its share is its own, 200%, not 100%; only the bar's fill stops
/// at the full width.
#[test]
fn a_prompt_over_the_window_reads_its_real_share() {
    let mut r = Rig::idle();
    r.live(0, started());
    r.live(900, response_start());
    r.deltas(1000, 11, 100);
    r.live(2000, usage_of(None, 99_010, 300));
    r.live(2001, idle());
    let s = r.shown(2100);
    assert_eq!((s.ctx.as_str(), s.ratio), ("100k of 200k tokens", Some(0.5)), "{s:?}");
    r.live(
        3000,
        json!({"ev": "setting_changed", "applied": {"setting": "model", "ok": true,
        "view": {"model": "anthropic/claude-sonnet-5", "thinking_level": "off", "reasoning_level": "off", "context_window": 50_000}}}),
    );
    let s = r.shown(3100);
    assert_eq!((s.ctx.as_str(), s.ratio), ("100k of 50.0k tokens", Some(2.0)), "{s:?}");
    assert_eq!((crate::rail_stats::fill(s.ratio), crate::rail_stats::fill(Some(0.5))), (1.0, 0.5), "the bar's fill, bounded");
    assert_eq!(r.m.lives[L].stats.context_ratio(), Some(2.0), "the main section's and the strip's share");
}

// ── Round 7 (Shady #129 R6-C, R6-D): scopes said, the average's rule ───

/// While a turn runs, its prompt figures and its average are its ended
/// calls' (the open call's prompt comes with its `Usage`), and the section
/// says so: the average's key `ENDED AVG`, the turn's caption `ended
/// calls`, `ended calls + ≈ open` once OUT holds the open call's estimate.
/// The turn over, they are the whole turn's: `TURN AVG`, no caption.
#[test]
fn a_running_turns_figures_are_its_ended_calls() {
    use crate::fonts::label;
    let mut r = Rig::idle();
    r.live(0, started());
    r.live(900, response_start());
    r.deltas(1000, 12, 100);
    r.live(2100, usage_of(None, 3010, 330));
    r.live(2101, tool_started());
    r.live(3000, tool_result());
    r.live(3100, response_start());
    let s = r.shown(3200);
    assert_eq!(s.state, State::Running, "B waits for its first token: {s:?}");
    assert_eq!((s.calls.as_str(), s.avg.as_str(), s.avg_label), ("2", "300.0 tok/s", label::ENDED_AVG), "{s:?}");
    assert_eq!((s.turn_label, s.turn_note), (label::THIS_TURN, "ended calls"), "{s:?}");
    assert_eq!(s.turn, ["3.0k", "330", "900", "90"].map(String::from), "A's alone: {s:?}");
    assert_eq!(s.summary, "300.0 tok/s last call", "{s:?}");
    r.deltas(3300, 6, 100);
    let s = r.shown(3850);
    assert_eq!(s.state, State::Streaming, "{s:?}");
    assert_eq!((s.calls.as_str(), s.avg.as_str(), s.avg_label), ("2", "300.0 tok/s", label::ENDED_AVG), "{s:?}");
    assert_eq!((s.turn_label, s.turn_note), (label::THIS_TURN, "ended calls + ≈ open"), "{s:?}");
    let open = r.m.lives[L].stats.pace.call_out().expect("B open");
    assert_eq!(s.turn, ["3.0k".into(), format!("≈{}", 330 + open), "900".into(), "90".into()], "{s:?}");
    r.live(4000, usage_of(None, 4010, 60));
    r.live(4001, idle());
    let s = r.shown(4100);
    assert_eq!((s.calls.as_str(), s.avg.as_str(), s.avg_label), ("2", "216.7 tok/s", label::TURN_AVG), "390 over 1.8 s: {s:?}");
    assert_eq!((s.turn_label, s.turn_note), (label::LAST_TURN, ""), "{s:?}");
    assert_eq!(s.turn, ["7.0k", "390", "1.8k", "180"].map(String::from), "{s:?}");
}

/// TURN AVG's rule (round 7): the whole turn's calls that ended with
/// their own `Usage`, each adding its output and its stream time (its
/// first output to its `Usage`) whatever its own length; a reported zero
/// adds nothing. It is `—` if any call ended without its own `Usage`
/// (its output unknown), any had output but no stream time (a `Usage`
/// billing output for a response that streamed none), any began with no
/// `ResponseStart`, or the turn streamed under 50 ms in all.
#[test]
fn a_turn_average_withholds_what_it_cannot_time() {
    let mut r = Rig::idle();
    r.live(0, started());
    r.live(900, response_start());
    r.deltas(1000, 11, 100);
    r.live(2000, usage(300));
    r.live(2001, tool_result());
    assert_eq!(r.shown(2050).avg, "300.0 tok/s");
    r.live(2100, response_start());
    r.live(2200, usage(40));
    r.live(2201, idle());
    let s = r.shown(2300);
    assert_eq!((s.calls.as_str(), s.turn[1].as_str(), s.avg.as_str()), ("2", "340", "—"), "40 billed, none streamed: no time: {s:?}");

    let mut r = Rig::idle();
    r.live(0, started());
    r.live(900, response_start());
    r.deltas(1000, 3, 10);
    r.live(1030, usage(30));
    r.live(1031, idle());
    let s = r.shown(1100);
    assert_eq!((s.calls.as_str(), s.turn[1].as_str(), s.avg.as_str()), ("1", "30", "—"), "30 ms in all: {s:?}");
}

// ── the dial's needle through a turn ─────────────────────────────────────

use crate::dial::Needle;
use crate::pace::HOLD;

fn held(s: &Shown) -> f64 {
    match s.needle {
        Needle::Held(r) => r,
        n => panic!("held: {n:?} {s:?}"),
    }
}

fn live_rate(s: &Shown) -> f64 {
    match s.needle {
        Needle::Live(r) => r,
        n => panic!("live: {n:?} {s:?}"),
    }
}

/// The odometer, its caption and the folded line as the needle reads
/// (Shady #145 R2 P2-1): the live call's rate only while the needle reads
/// it; while it holds or idles (a call's first half second, a stream
/// resuming), the last call's figure as such, or why none, and never `live`.
fn reads(s: &Shown, speed: &str, note: &str, est: bool) {
    assert_eq!((s.speed.trim(), s.speed_note, s.speed_est), (speed, note, est), "the odometer: {s:?}");
    let lead = if est { format!("≈{speed} tok/s") } else { format!("{speed} tok/s") };
    assert_eq!(s.summary, format!("{lead} {}", note.trim_start_matches("≈ ")), "folded: {s:?}");
}

fn thinking(n: usize) -> Value {
    json!({"ev": "stream", "event": {"kind": "llm", "llm": "thinking", "text": "t".repeat(n)}})
}

fn tool_use_delta(n: usize) -> Value {
    json!({"ev": "stream", "event": {"kind": "llm", "llm": "tool_use_delta", "tool_id": "t1", "delta": "j".repeat(n)}})
}

/// Haseeb's report: the needle never drops to 0 in the middle of a turn.
/// Waiting for the first token: idle revs. A call streams: its live rate.
/// It ends and a tool runs 30 s: held [`HOLD`] from the instant it last
/// read live (its call's real rate, once its `Usage` says it: the
/// odometer's figure), then idle revs to the tool's end and through the
/// next call's first half second (no rate yet); its rate then. Never 0.
#[test]
fn a_tool_run_mid_turn_never_reads_zero() {
    let mut r = Rig::idle();
    r.live(0, started());
    assert_eq!(r.shown(100).needle, Needle::Idle, "waiting for the first token: idle revs");
    r.live(900, response_start());
    r.deltas(1000, 21, 100);
    let live = live_rate(&r.shown(3050));
    r.live(3050, usage(420));
    r.live(3060, tool_started());
    let s = r.shown(3060);
    let h = held(&s);
    assert_eq!((s.speed.as_str(), s.speed_note), (crate::rail_stats::rate(Some(h)).as_str(), "last call"), "its real rate ({live} live)");
    assert!((h - 420. / 2.05).abs() < 0.5, "{h}");
    let end = 3060 + HOLD.as_millis() as u64;
    for ms in (3060..end).step_by(50) {
        assert_eq!(r.shown(ms).needle, Needle::Held(h), "{ms}: held");
    }
    assert_eq!(r.m.lives[L].stats.pace.hold_end(), Some(r.at(end)));
    for ms in (end..33_000).step_by(250) {
        assert_eq!(r.shown(ms).needle, Needle::Idle, "{ms}: idle revs");
    }
    r.live(33_000, tool_result());
    r.live(33_100, response_start());
    assert_eq!(r.shown(33_200).needle, Needle::Idle);
    r.deltas(34_000, 5, 100);
    let s = r.shown(34_400);
    assert_eq!(s.needle, Needle::Idle, "its first half second: no rate yet");
    assert_eq!(s.state, crate::rail_stats::State::Streaming, "the session streams all the same");
    reads(&s, crate::rail_stats::rate(Some(h)).trim(), "last call", false);
    r.deltas(34_500, 16, 100);
    let s = r.shown(36_000);
    let v = live_rate(&s);
    assert!(v > 50., "it streams: its rate");
    reads(&s, crate::rail_stats::rate(Some(v)).trim(), "≈ live", true);
}

/// A call that ended without its `Usage` (no real rate to be had): the
/// live rate it last read, held.
#[test]
fn a_call_without_its_usage_holds_its_live_rate() {
    let mut r = Rig::idle();
    r.live(0, started());
    r.live(900, response_start());
    r.deltas(1000, 21, 100);
    let live = live_rate(&r.shown(3060));
    r.live(3060, tool_started());
    let s = r.shown(3060);
    assert_eq!((held(&s), s.speed.trim()), (live, "—"));
    assert_eq!(r.shown(5060).needle, Needle::Idle);
}

/// A call boundary inside the hold (a quick tool, the next call's first
/// token under [`HOLD`] on) never reads idle revs: the last rate holds
/// until the next call's own.
#[test]
fn a_call_boundary_inside_the_hold_holds() {
    let mut r = Rig::idle();
    r.live(0, started());
    r.live(900, response_start());
    r.deltas(1000, 21, 100);
    r.live(3050, usage(420));
    r.live(3060, tool_started());
    let h = held(&r.shown(3060));
    r.live(3400, tool_result());
    r.live(3500, response_start());
    for ms in (3060..4100).step_by(50) {
        assert_eq!(r.shown(ms).needle, Needle::Held(h), "{ms}");
    }
    r.deltas(4100, 5, 100);
    let s = r.shown(4550);
    assert_eq!(s.needle, Needle::Held(h), "its first half second: no rate yet");
    reads(&s, crate::rail_stats::rate(Some(h)).trim(), "last call", false);
    r.deltas(4600, 15, 100);
    let s = r.shown(6000);
    let v = live_rate(&s);
    assert!(v > 50.);
    reads(&s, crate::rail_stats::rate(Some(v)).trim(), "≈ live", true);
}

/// A pause inside a call (its output gone still, [`crate::pace::STALE`]):
/// the rate last read live at its instant (the last event's, or the
/// section's later), held from that instant; then idle revs; the stream
/// resuming climbs from there, its rate after its first half second again.
#[test]
fn a_pause_mid_call_holds_then_idles_and_resumes() {
    let mut r = Rig::idle();
    r.live(0, started());
    r.live(900, response_start());
    r.deltas(1000, 21, 100);
    let last = live_rate(&r.shown(3000));
    assert_eq!(held(&r.shown(3800)), last, "the rate as the last event read it live");
    // The section's tick reads it later, still live: that is the rate held.
    let tick = r.at(3500);
    r.m.lives[L].stats.pace.settle(tick);
    let read = live_rate(&r.shown(3500));
    assert!(read < last, "decayed: {read} {last}");
    let h = held(&r.shown(3800));
    assert_eq!(h, read);
    assert_eq!(r.shown(5499).needle, Needle::Held(h));
    assert_eq!(r.shown(5500).needle, Needle::Idle);
    r.deltas(9000, 4, 100);
    let s = r.shown(9300);
    assert_eq!(s.needle, Needle::Idle, "resumed: no rate yet");
    assert_eq!(s.state, crate::rail_stats::State::Streaming);
    reads(&s, "—", "no call timed yet", false);
    r.deltas(9400, 7, 100);
    let s = r.shown(10_000);
    let v = live_rate(&s);
    assert!(v > 50.);
    reads(&s, crate::rail_stats::rate(Some(v)).trim(), "≈ live", true);
}

/// The turn's end is the engine off: 0, at once, the hold or not; the next
/// turn's start, idle revs again (nothing held from the last turn).
#[test]
fn the_turns_end_is_engine_off() {
    let mut r = Rig::idle();
    assert_eq!(r.shown(0).needle, Needle::Off, "no turn: off");
    r.live(0, started());
    r.live(900, response_start());
    r.deltas(1000, 21, 100);
    r.live(3050, usage(420));
    r.live(3060, idle());
    assert_eq!(r.shown(3060).needle, Needle::Off);
    assert_eq!(r.m.lives[L].stats.pace.hold_end(), None, "nothing held past its turn");
    r.live(3500, started());
    assert_eq!(r.shown(3600).needle, Needle::Idle, "a new turn: idle revs, nothing of the last");
}

/// An attach in the middle of a turn: no rate seen yet, idle revs; an
/// idle session, off; the numbers as last seen (detached), off.
#[test]
fn an_attach_mid_turn_idles() {
    let r = Rig::new(true, &[], vec![]);
    assert_eq!(r.shown(0).needle, Needle::Idle);
    assert_eq!(Shown::of(&r.m.lives[L].stats, r.at(0), true).needle, Needle::Off, "last seen: off");
    let mut r = Rig::idle();
    r.live(0, started());
    r.live(900, response_start());
    r.deltas(1000, 21, 100);
    r.reattach(true, vec![], None);
    assert_eq!(r.shown(3100).needle, Needle::Idle, "a re-attach mid-call holds nothing it did not see live");
}

/// Thinking and a tool call's input are output: their deltas keep the
/// call live (`≈ live`), the needle on its rate through both, never held.
#[test]
fn thinking_and_tool_input_keep_it_live() {
    let mut r = Rig::idle();
    r.live(0, started());
    r.live(900, response_start());
    for i in 0..30 {
        let ms = 1000 + i * 100;
        match i {
            0..16 => r.live(ms, thinking(40)),
            16 => r.live(ms, tool_use_start("bash", "t1")),
            _ => r.live(ms, tool_use_delta(40)),
        }
        for at in [ms, ms + 50] {
            let s = r.shown(at);
            if at >= 1500 {
                assert!(live_rate(&s) > 50., "{at}: {s:?}");
                assert_eq!(s.speed_note, "≈ live", "{at}");
            }
        }
    }
}
