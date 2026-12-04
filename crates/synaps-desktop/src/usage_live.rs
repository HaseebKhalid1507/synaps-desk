//! Usage's Live now band (`telemetry-native/mock/NOTES.md`, port spec §2
//! `live`, build step 7) as data: what runs on the daemon this window is
//! attached to, built at each draw from what desk already holds, and
//! nothing it does not.
//!
//! - **The sessions**: the daemon's session list, each one not at rest
//!   (NEEDS YOU, RUNNING, ASKED, WORKERS: the rail's [`State`]), in its
//!   order. Its title, word, model, age (`created_at`) and spend are the
//!   list's (the spend its store's when attached, as the rail's).
//! - **What only an attachment holds**: context fill, what it is doing
//!   (the agent rail's NOW) and the cache (the right panel's
//!   `cache_expiry` and keep-warm answers, [`crate::warm`]: the same
//!   store, never asked again here). A session this window is not attached
//!   to shows a dash and why ([`NOT_HERE`]), its doing what the list says.
//! - **Its workers**: the list's worker rows (SynapsCLI #416), what an
//!   attached store has heard of them over them; their spend the store's
//!   (`telemetry.session`), a dash until it arrives.
//! - **The tape**: `telemetry.session`'s timeline, the last
//!   [`crate::usage::TAPE_ROWS`] requests ([`crate::usage::Tape`]).
//!
//! Nothing here ticks: an age or a countdown is read at the draw, and the
//! next draw is asked for when the first of them changes
//! ([`next_change`]): each second at Full while one counts in seconds,
//! else each minute (Reduced and Off read to the minute).

use std::time::{Duration, Instant};

use synaps_client::protocol::WorkerRow;

use crate::rail::State;
use crate::subagents::{Liveness, Status, Tick};
use crate::usage::NONE;
use crate::warm::{Expiry, Moment, Tone, Warm};

/// A cache line's ticks (port spec §2 `expiry_ticks`).
pub(crate) const TICKS: usize = 30;
/// Why a session shows a dash for what only an attachment holds.
pub(crate) const NOT_HERE: &str = "not attached in this window";
/// The daemon doesn't answer the cache query.
pub(crate) const NO_CACHE: &str = "this daemon doesn't report it";

/// The band: each session not at rest, and the workers running in all.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Live {
    pub sessions: Vec<Session>,
    pub running: usize,
}

impl Live {
    /// The margin's caption: `4 SESSIONS · 7 WORKERS`.
    pub(crate) fn caption(&self) -> String {
        let n = self.sessions.len();
        crate::usage::tracked(&format!("{n} {} · {} {}", plural(n, "session"), self.running, plural(self.running, "worker")))
    }
}

fn plural(n: usize, one: &str) -> String {
    if n == 1 { one.to_string() } else { format!("{one}s") }
}

/// One session not at rest.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Session {
    pub id: String,
    /// The store's id for it (the journal's).
    pub journal: String,
    /// Its indicator's clock: the rail row's ([`crate::rail::key_of`]).
    pub key: u64,
    pub title: String,
    pub state: State,
    /// Beside the word: WORKERS' count, NEEDS YOU's prompts past one.
    pub count: Option<usize>,
    pub model: String,
    /// When it began (unix seconds).
    pub created: Option<i64>,
    pub spend: Option<f64>,
    /// Its prompt over its window, attached; else why not.
    pub fill: Result<f64, &'static str>,
    /// Its context window, attached (the tape's scale).
    pub window: Option<u64>,
    pub doing: String,
    pub attached: bool,
    pub workers: Vec<Worker>,
    /// Workers the list holds but did not send a row of.
    pub more: usize,
    /// Its workers running, as the rail counts them.
    pub running: usize,
}

impl Session {
    /// Line 2: `opus-4-1 · 1h 12m · $41.20 · 74% full`.
    pub(crate) fn line2(&self, now: i64, calm: bool) -> String {
        let age = self.created.map_or_else(|| NONE.to_string(), |c| dur((now - c).max(0) as u64, calm));
        let spend = self.spend.map_or_else(|| NONE.to_string(), crate::usage::money);
        let fill = self.fill.map_or_else(|_| NONE.to_string(), |f| format!("{:.0}%", f * 100.));
        format!("{} · {age} · {spend} · {fill} full", self.model)
    }
}

/// One worker of a session.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Worker {
    pub handle: String,
    /// Its indicator's clock ([`crate::glyph::worker_key`]).
    pub key: u64,
    pub agent: String,
    pub life: Liveness,
    pub doing: Option<String>,
    pub age: Age,
}

/// How long a worker has run, as what said it can tell.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Age {
    /// Running since (unix seconds, the daemon's stamp).
    Since(i64),
    /// Running: the daemon's last count, carried on this clock.
    Tick(Tick),
    /// Ended after this long.
    Ran(u64),
    Unknown,
}

impl Age {
    /// Its seconds now (`now`: unix seconds; `mono`: this clock's now).
    pub(crate) fn secs(&self, now: i64, mono: Instant) -> Option<u64> {
        match *self {
            Age::Since(t) => Some((now - t).max(0) as u64),
            Age::Tick(t) => Some(t.whole(mono).0),
            Age::Ran(s) => Some(s),
            Age::Unknown => None,
        }
    }

    /// It counts on.
    pub(crate) fn counting(&self) -> bool {
        matches!(self, Age::Since(_) | Age::Tick(_))
    }
}

/// An age or a run: `41s`, `2m 14s`, `1h 02m`; to the minute when `calm`
/// (Reduced and Off): `under 1m`, `2m`, `1h 02m`.
pub(crate) fn dur(s: u64, calm: bool) -> String {
    match s {
        s if s >= 3600 => format!("{}h {:02}m", s / 3600, s % 3600 / 60),
        s if calm && s < 60 => "under 1m".into(),
        s if calm => format!("{}m", s / 60),
        s if s >= 60 => format!("{}m {:02}s", s / 60, s % 60),
        s => format!("{s}s"),
    }
}

/// The worker count line under 900 px: `5 workers: 3 running · 1 queued ·
/// 1 failed`, each part and whether it is a failure's (drawn in `err`).
pub(crate) fn workers_line(ws: &[Worker], more: usize, running: usize) -> Vec<(String, bool)> {
    if ws.is_empty() && more == 0 {
        return vec![(format!("{running} {} running", plural(running, "worker")), false)];
    }
    let n = |f: fn(Liveness) -> bool| ws.iter().filter(|w| f(w.life)).count();
    let parts = [
        (n(|l| matches!(l, Liveness::Running | Liveness::Cancelling | Liveness::LastSeen)), "running", false),
        (n(|l| l == Liveness::Started), "queued", false),
        (n(|l| l == Liveness::Done), "done", false),
        (n(|l| matches!(l, Liveness::Cancelled | Liveness::Gone)), "cancelled", false),
        (n(|l| matches!(l, Liveness::Failed | Liveness::TimedOut)), "failed", true),
        (more, "more", false),
    ];
    let total = ws.len() + more;
    let mut out = vec![(format!("{total} {}: ", plural(total, "worker")), false)];
    for (i, (k, word, bad)) in parts.into_iter().filter(|p| p.0 > 0).enumerate() {
        if i > 0 {
            out.push((" · ".into(), false));
        }
        out.push((format!("{k} {word}"), bad));
    }
    out
}

/// A session's workers: the list's rows, in its order (running oldest
/// first, then finished newest first), what an attached store has heard
/// of each over it where it is the newer word ([`heard_over`]); then the
/// store's own running or cancelling workers the list has no row of yet.
pub(crate) fn workers(rows: &[WorkerRow], heard: Option<&[crate::subagents::Live]>) -> Vec<Worker> {
    let heard = heard.unwrap_or_default();
    let of = |id: u64| heard.iter().find(|h| h.id == id && h.watchable);
    let at = |t: &str| crate::named::parse_rfc3339(t);
    let mut out: Vec<Worker> = rows
        .iter()
        .map(|r| {
            let life = match r.status.as_str() {
                "running" => Liveness::Running,
                "completed" => Liveness::Done,
                "failed" => Liveness::Failed,
                "cancelled" => Liveness::Cancelled,
                "timed_out" => Liveness::TimedOut,
                _ => Liveness::Started,
            }
            .cancelling(r.cancel_requested && r.status == "running");
            let doing = (!r.step.trim().is_empty()).then(|| crate::subagents::tray_step(&r.step));
            let age = match (at(&r.started_at), r.finished_at.as_deref().and_then(at)) {
                (Some(s), Some(f)) => Age::Ran((f - s).max(0) as u64),
                (Some(s), None) if !life.ended() => Age::Since(s),
                _ => Age::Unknown,
            };
            let w = Worker {
                handle: r.handle_id.clone(),
                key: crate::glyph::worker_key(&r.handle_id),
                agent: r.agent_name.clone(),
                life,
                doing,
                age,
            };
            match of(r.subagent_id) {
                Some(h) => heard_over(w, h),
                None => w,
            }
        })
        .collect();
    for h in heard.iter().filter(|h| h.watchable && !h.demoted && matches!(h.status, Status::Running | Status::Cancelling)) {
        let handle = format!("sa_{}", h.id);
        if rows.iter().any(|r| r.subagent_id == h.id) {
            continue;
        }
        let w = Worker {
            key: crate::glyph::worker_key(&handle),
            handle,
            agent: h.name.clone(),
            life: Liveness::Started,
            doing: None,
            age: Age::Unknown,
        };
        out.push(heard_over(w, h));
    }
    out
}

/// How far on a worker's life is: queued, running, cancelling, ended. It
/// only goes on.
fn stage(l: Liveness) -> u8 {
    match l {
        Liveness::Started => 0,
        Liveness::Running | Liveness::LastSeen => 1,
        Liveness::Cancelling => 2,
        _ => 3,
    }
}

/// What an attached store heard of a worker, over its row, when it is the
/// newer word (Shady #150 R1 P2-3): its state, its line, its clock
/// (running) or its run (ended). A re-attach's demoted start is no word;
/// a row further on stands (an end is for good, a cancel the list says
/// stays), as does a row that ended when the store says so too.
fn heard_over(w: Worker, h: &crate::subagents::Live) -> Worker {
    let life = Liveness::of(Some(h.status), true, true);
    if h.demoted || stage(life) < stage(w.life) || (w.life.ended() && life.ended()) {
        return w;
    }
    let age = match (h.tick, h.elapsed) {
        (Some(t), _) if !life.ended() => Age::Tick(t),
        (_, Some(e)) if life.ended() => Age::Ran(e.max(0.).round() as u64),
        _ => w.age,
    };
    let doing = Some(h.line.clone()).filter(|l| !l.is_empty()).or(w.doing);
    Worker { life, age, doing, ..w }
}

/// What a session this window is not attached to is doing, as the list
/// says it.
pub(crate) fn listed_doing(state: State, waiting: usize, workers: usize) -> String {
    match state {
        State::NeedsYou if waiting > 1 => format!("waiting for you · {waiting} prompts"),
        State::NeedsYou => "waiting for you".into(),
        State::Asked => "a card is open".into(),
        State::Workers => format!("waiting on {workers} {}", plural(workers, "worker")),
        _ => "a turn is running".into(),
    }
}

/// A session's cache line (port spec §2 `expiry_ticks` and its words).
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Cache {
    /// The ticks lit (of [`TICKS`]); `None`: no countdown, none lit.
    pub lit: Option<usize>,
    /// Under a minute left: `warn`.
    pub hot: bool,
    pub text: String,
    /// The keep-warm clause: `keep-warm in 3m`.
    pub keep: Option<String>,
    pub tone: Tone,
}

/// The cache line of an attached session's store (`attached`), from the
/// right panel's answers ([`crate::warm`]); `asked`: the daemon answers the
/// query. Not attached, or a daemon that doesn't answer: a dash and why.
pub(crate) fn cache(e: Option<&Expiry>, w: Option<&Warm>, asked: bool, attached: bool, now: Moment, calm: bool) -> Cache {
    let dash = |why: &str| Cache { lit: None, hot: false, text: format!("{NONE} {why}"), keep: None, tone: Tone::Dim };
    if !attached {
        return dash(NOT_HERE);
    }
    if !asked {
        return dash(NO_CACHE);
    }
    // A ping in flight (the daemon says `0`, or `in_flight`): pinging now;
    // one whose countdown ran out before the next answer: due now; else in
    // whole minutes, up (`1m` its last minute). Shady #150 R1 P3-1.
    let keep = w.and_then(|w| match w.ping_in(now) {
        _ if w.flight.is_some() => Some("keep-warm pinging now".to_string()),
        Some(d) if d.is_zero() => Some("keep-warm due now".to_string()),
        Some(d) => Some(format!("keep-warm in {}m", (d.as_secs_f64() / 60.).ceil() as u64)),
        None => None,
    });
    let h = crate::warm::headline(e, true, now);
    let left = e.and_then(|e| e.warm_left(now));
    let ttl = e.and_then(|e| e.answer.as_ref().ok()?.proof_ttl_secs).filter(|t| *t > 0);
    let lit = |l: Duration| match ttl {
        _ if l.is_zero() => Some(0),
        Some(t) => Some(((l.as_secs_f64() / t as f64 * TICKS as f64).ceil() as usize).min(TICKS)),
        None => None,
    };
    let c = |text: String, lit, hot, tone| Cache { lit, hot, text, keep: keep.clone(), tone };
    match (h.word, left) {
        (crate::warm::Word::Warm, Some(l)) if !l.is_zero() => {
            let hot = l < Duration::from_secs(60);
            let words = match l.as_secs() {
                _ if !hot => format!("about {}m", l.as_secs() / 60),
                _ if calm => "under 1m".into(),
                s => format!("{s}s"),
            };
            let of = match e.and_then(crate::warm::ttl_line) {
                Some(t) if t.contains(" of ") => format!(" left · ttl {t}"),
                Some(t) => format!(" left of {t}"),
                None => " left".into(),
            };
            c(format!("{words}{of}"), lit(l), hot, if hot { Tone::Warn } else { Tone::Dim })
        }
        (crate::warm::Word::Warm, _) => c("warm".into(), None, false, Tone::Dim),
        (crate::warm::Word::Cold, _) => c(h.lead.or(h.why.map(|w| w.0)).unwrap_or_else(|| "cold".into()), Some(0), false, Tone::Dim),
        (crate::warm::Word::Unknown, _) => {
            let (why, tone) = h.why.unwrap_or_else(|| ("no reading yet".into(), Tone::Dim));
            c(why, left.and_then(lit), false, tone)
        }
    }
}

/// When the first thing the band says changes, from `now` (unix seconds)
/// and `mono` (this clock's now): an age (a session's; a worker's,
/// `workers` drawn), a cache countdown or a keep-warm's. Each second while
/// one counts in seconds (at Full: under an hour; a countdown under a
/// minute), else at its next minute. `None`: nothing counts.
pub(crate) fn next_change(
    live: &Live,
    caches: &[Option<(Duration, Option<Duration>)>],
    now: i64,
    mono: Instant,
    calm: bool,
    workers: bool,
) -> Option<Duration> {
    let minute = |s: u64| Duration::from_secs(60 - s % 60);
    // An age: each second at Full under an hour, else at its next minute.
    let age = |s: u64| if !calm && s < 3600 { Duration::from_secs(1) } else { minute(s) };
    let ages = live.sessions.iter().flat_map(|s| {
        let own = s.created.map(|c| age((now - c).max(0) as u64));
        let theirs = s
            .workers
            .iter()
            .filter(|w| workers && w.age.counting() && w.life != Liveness::Started)
            .filter_map(|w| w.age.secs(now, mono).map(age));
        own.into_iter().chain(theirs)
    });
    // A countdown: each second at Full under a minute (calm: `under 1m`
    // till zero), else at its next whole minute down; a keep-warm's (in
    // minutes, up) at its next whole minute down.
    let down = |l: Duration, keep: bool| {
        let whole = Duration::from_secs(l.as_secs() / 60 * 60);
        match l.as_secs() {
            s if keep || s >= 60 => Some(l - whole).filter(|r| !r.is_zero()).unwrap_or(Duration::from_millis(1)),
            _ if calm => l,
            _ => Some(l - Duration::from_secs(l.as_secs())).filter(|f| !f.is_zero()).unwrap_or(Duration::from_secs(1)),
        }
    };
    let counts = caches.iter().flatten().flat_map(|(left, ping)| {
        let left = Some(*left).filter(|l| !l.is_zero()).map(|l| down(l, false));
        let ping = ping.filter(|p| !p.is_zero()).map(|p| down(p, true));
        left.into_iter().chain(ping)
    });
    ages.chain(counts).min()
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant};

    use serde_json::json;
    use synaps_client::protocol::WorkerRow;

    use super::{
        Age, Cache, Live, NO_CACHE, NOT_HERE, Session, TICKS, Worker, cache, dur, listed_doing, next_change, workers, workers_line,
    };
    use crate::rail::State;
    use crate::subagents::{Live as Heard, Liveness, Status, Tick};
    use crate::warm::{Expiry, Moment, Tone, Warm};

    fn rows(v: serde_json::Value) -> Vec<WorkerRow> {
        serde_json::from_value(v).unwrap()
    }

    fn secs(t: &str) -> i64 {
        crate::named::parse_rfc3339(t).unwrap()
    }

    /// An age (the mock's `F.dur`): seconds under a minute, minutes and
    /// seconds under an hour, then hours and minutes; Reduced and Off read
    /// to the minute.
    #[test]
    fn an_age_reads_to_the_second_at_full_and_to_the_minute_calm() {
        for (s, full, calm) in [
            (0, "0s", "under 1m"),
            (41, "41s", "under 1m"),
            (60, "1m 00s", "1m"),
            (134, "2m 14s", "2m"),
            (3599, "59m 59s", "59m"),
            (3600, "1h 00m", "1h 00m"),
            (4335, "1h 12m", "1h 12m"),
            (26 * 3600 + 5 * 60, "26h 05m", "26h 05m"),
        ] {
            assert_eq!((dur(s, false).as_str(), dur(s, true).as_str()), (full, calm), "{s} s");
        }
    }

    fn listed() -> Vec<WorkerRow> {
        rows(json!([
            {"handle_id": "sa_4", "subagent_id": 4, "agent_name": "spike", "status": "running", "started_at": "2026-11-18T12:00:00Z",
             "step": "\u{2699} bash (tool #3)"},
            {"handle_id": "sa_5", "subagent_id": 5, "agent_name": "shady", "status": "running", "cancel_requested": true,
             "started_at": "2026-11-18T12:01:00Z"},
            {"handle_id": "sa_2", "subagent_id": 2, "agent_name": "zero", "status": "failed", "started_at": "2026-11-18T11:00:00Z",
             "finished_at": "2026-11-18T11:05:30Z"},
            {"handle_id": "sa_3", "subagent_id": 3, "agent_name": "okarin", "status": "completed", "started_at": "2026-11-18T11:10:00Z",
             "finished_at": "2026-11-18T11:11:02Z"},
            {"handle_id": "sa_6", "subagent_id": 6, "agent_name": "gojo", "status": "a word from later", "started_at": "2026-11-18T12:02:00Z"}
        ]))
    }

    /// A session's workers are the list's rows in the list's order: each
    /// its handle's clock, agent, state (a cancel on its way is
    /// cancelling; a status this desk does not know, started), its step and
    /// its age: since its start while it runs, its run once it ended.
    #[test]
    fn a_sessions_workers_are_the_lists_rows() {
        let w = workers(&listed(), None);
        assert_eq!(
            w.iter().map(|w| (w.handle.as_str(), w.agent.as_str(), w.life)).collect::<Vec<_>>(),
            [
                ("sa_4", "spike", Liveness::Running),
                ("sa_5", "shady", Liveness::Cancelling),
                ("sa_2", "zero", Liveness::Failed),
                ("sa_3", "okarin", Liveness::Done),
                ("sa_6", "gojo", Liveness::Started),
            ]
        );
        assert_eq!(w[0].key, crate::glyph::worker_key("sa_4"), "the clock every surface gives it");
        assert_eq!((w[0].doing.as_deref(), w[1].doing.as_deref()), (Some("bash"), None), "the tray's words for its step; none sampled");
        assert_eq!(
            w.iter().map(|w| w.age).collect::<Vec<_>>(),
            [
                Age::Since(secs("2026-11-18T12:00:00Z")),
                Age::Since(secs("2026-11-18T12:01:00Z")),
                Age::Ran(330),
                Age::Ran(62),
                Age::Since(secs("2026-11-18T12:02:00Z"))
            ]
        );
    }

    fn heard(id: u64, name: &str, status: Status, line: &str, elapsed: Option<f64>, tick: Option<Tick>) -> Heard {
        Heard { id, call: None, name: name.into(), status, line: line.into(), tools: None, elapsed, tick, watchable: true, demoted: false }
    }

    /// Attached, what the session's store heard runs ahead of the poll: a
    /// row's state and doing are its, its clock the store's; a running
    /// worker the list has no row of yet comes after the rows; one that
    /// ended and is not listed (collected) does not, nor a blocking one.
    #[test]
    fn attached_what_its_store_heard_is_over_the_rows() {
        let at = Instant::now();
        let tick = Tick::new(75., at);
        let h = [
            heard(4, "spike", Status::Running, "cargo test -p synaps-desktop", Some(75.), Some(tick)),
            heard(5, "shady", Status::Done, "LGTM", Some(40.), None),
            heard(7, "kenpachi", Status::Running, "reading results", Some(12.), Some(Tick::new(12., at))),
            heard(1, "old", Status::Done, "done long ago", Some(5.), None),
            Heard { watchable: false, ..heard(8, "subagent", Status::Running, "blocking", None, None) },
        ];
        let w = workers(&listed(), Some(&h));
        assert_eq!(
            w.iter().map(|w| (w.handle.as_str(), w.life, w.doing.as_deref())).collect::<Vec<_>>(),
            [
                ("sa_4", Liveness::Running, Some("cargo test -p synaps-desktop")),
                ("sa_5", Liveness::Done, Some("LGTM")),
                ("sa_2", Liveness::Failed, None),
                ("sa_3", Liveness::Done, None),
                ("sa_6", Liveness::Started, None),
                ("sa_7", Liveness::Running, Some("reading results")),
            ]
        );
        assert_eq!((w[0].age, w[1].age, w[5].age), (Age::Tick(tick), Age::Ran(40), Age::Tick(Tick::new(12., at))));
        assert_eq!(w[5].key, crate::glyph::worker_key("sa_7"));
        // A daemon that sends no rows: the store's running ones.
        let w = workers(&[], Some(&h));
        assert_eq!(w.iter().map(|w| w.handle.as_str()).collect::<Vec<_>>(), ["sa_4", "sa_7"]);
    }

    /// The newer word on a worker wins and an end is for good (Shady #150
    /// R1 P2-3): a row that ended stands over a store still running it, and
    /// over a store's other end; a
    /// re-attach's demoted start never stands over a row the list says
    /// runs; a cancel the list says stays cancelling over a store's
    /// running; a store's end stands over a row still running; a store's
    /// cancelling worker with no row yet is drawn. Each with its clock.
    #[test]
    fn the_newer_word_on_a_worker_wins_and_an_end_is_for_good() {
        let at = Instant::now();
        let t = Some(Tick::new(30., at));
        let h = [
            Heard { demoted: true, ..heard(4, "spike", Status::Started, "", None, None) },
            heard(5, "shady", Status::Running, "still going", Some(30.), t),
            heard(2, "zero", Status::Done, "done, it says", Some(30.), None),
            heard(3, "okarin", Status::Running, "", Some(30.), t),
            heard(6, "gojo", Status::Done, "finished", Some(9.), None),
            heard(9, "kenny", Status::Cancelling, "stopping", Some(3.), Some(Tick::new(3., at))),
        ];
        let w = workers(&listed(), Some(&h));
        assert_eq!(
            w.iter().map(|w| (w.handle.as_str(), w.life)).collect::<Vec<_>>(),
            [
                ("sa_4", Liveness::Running),
                ("sa_5", Liveness::Cancelling),
                ("sa_2", Liveness::Failed),
                ("sa_3", Liveness::Done),
                ("sa_6", Liveness::Done),
                ("sa_9", Liveness::Cancelling),
            ]
        );
        assert_eq!(
            (w[0].age, w[2].age, w[3].age, w[4].age),
            (Age::Since(secs("2026-11-18T12:00:00Z")), Age::Ran(330), Age::Ran(62), Age::Ran(9)),
            "the clock of the word that stands"
        );
        assert_eq!((w[2].doing.as_deref(), w[4].doing.as_deref()), (None, Some("finished")));
        // A demoted start over a row of a word this desk doesn't know (as
        // far on): no word, the row's (its line and its clock).
        let h = [Heard { demoted: true, ..heard(6, "gojo", Status::Started, "a line from before", None, None) }];
        let w = workers(&listed(), Some(&h));
        assert_eq!((w[4].life, w[4].doing.as_deref(), w[4].age), (Liveness::Started, None, Age::Since(secs("2026-11-18T12:02:00Z"))));
    }

    /// The keep-warm clause says what is true of the ping (Shady #150 R1
    /// P3-1): one scheduled, in whole minutes up; one in flight (the
    /// daemon says `0` or `in_flight`), pinging now; one whose countdown
    /// ran out before the next answer, due now. Never `in 1m` for either.
    #[test]
    fn the_keep_warm_clause_says_what_is_true_of_the_ping() {
        let at = Moment::now();
        let st =
            |p: serde_json::Value| Warm::from_status(&json!({"keepwarm": {"mode": "auto", "period": p}}), at, None, &Default::default());
        let keep = |w: &Warm, now: Moment| cache(None, Some(w), true, true, now, false).keep;
        let scheduled = st(json!({"next_ping_in_secs": 90}));
        assert_eq!(keep(&scheduled, at).as_deref(), Some("keep-warm in 2m"));
        assert_eq!(keep(&scheduled, later(at, 89)).as_deref(), Some("keep-warm in 1m"));
        assert_eq!(keep(&scheduled, later(at, 90)).as_deref(), Some("keep-warm due now"), "its countdown ran out");
        assert_eq!(keep(&st(json!({"next_ping_in_secs": 0})), at).as_deref(), Some("keep-warm pinging now"));
        assert_eq!(keep(&st(json!({"in_flight": true, "next_ping_in_secs": 120})), at).as_deref(), Some("keep-warm pinging now"));
        assert_eq!(keep(&st(json!({})), at), None, "no ping scheduled: no clause");
    }

    fn worker(life: Liveness) -> Worker {
        Worker { handle: "sa_1".into(), key: 1, agent: "a".into(), life, doing: None, age: Age::Unknown }
    }

    /// Under 900 px a session's workers are one line: how many, then each
    /// state's count (a failure apart, drawn in `err`), and the ones the
    /// list did not send; no rows at all, the list's count.
    #[test]
    fn under_900_the_workers_are_one_line() {
        use Liveness::*;
        let ws: Vec<Worker> = [Running, Running, Cancelling, Started, Failed].into_iter().map(worker).collect();
        let line = workers_line(&ws, 0, 3);
        assert_eq!(
            line,
            [
                ("5 workers: ".to_string(), false),
                ("3 running".into(), false),
                (" · ".into(), false),
                ("1 queued".into(), false),
                (" · ".into(), false),
                ("1 failed".into(), true)
            ]
        );
        let text = |l: Vec<(String, bool)>| l.into_iter().map(|p| p.0).collect::<String>();
        assert_eq!(text(workers_line(&[worker(Done)], 0, 0)), "1 worker: 1 done");
        assert_eq!(text(workers_line(&[worker(TimedOut), worker(Cancelled)], 2, 0)), "4 workers: 1 cancelled · 1 failed · 2 more");
        assert_eq!(text(workers_line(&[], 0, 2)), "2 workers running", "an older daemon: its count");
    }

    /// Not attached, what a session is doing is what the list says.
    #[test]
    fn not_attached_its_doing_is_the_lists() {
        assert_eq!(listed_doing(State::Running, 0, 0), "a turn is running");
        assert_eq!(listed_doing(State::NeedsYou, 1, 0), "waiting for you");
        assert_eq!(listed_doing(State::NeedsYou, 3, 0), "waiting for you · 3 prompts");
        assert_eq!(listed_doing(State::Workers, 0, 1), "waiting on 1 worker");
        assert_eq!(listed_doing(State::Workers, 0, 5), "waiting on 5 workers");
    }

    fn answer(v: serde_json::Value, at: Moment) -> Expiry {
        Expiry::new(synaps_client::decode_query_reply(&v), at)
    }

    fn later(at: Moment, s: u64) -> Moment {
        Moment { mono: at.mono + Duration::from_secs(s), wall: at.wall + Duration::from_secs(s) }
    }

    /// A session's cache line is the right panel's answers (its store's
    /// `cache_expiry` and keep-warm, aged): what is left of the TTL the
    /// server honours, in minutes, under a minute in seconds (Full) and
    /// `warn`, the ticks lit for what is left of it; the keep-warm's next
    /// ping. No countdown: the panel's word for why, no tick lit. Not
    /// attached here, or a daemon that doesn't answer: a dash and why.
    #[test]
    fn a_cache_line_is_the_right_panels_answer() {
        let at = Moment::now();
        let warm =
            Warm::from_status(&json!({"keepwarm": {"mode": "auto", "period": {"next_ping_in_secs": 240}}}), at, None, &Default::default());
        let e = answer(json!({"state": "warm", "warm_for_secs": 268, "proof_ttl_secs": 300}), at);
        let c = cache(Some(&e), Some(&warm), true, true, at, false);
        assert_eq!(
            c,
            Cache { lit: Some(27), hot: false, text: "about 4m left of 5m".into(), keep: Some("keep-warm in 4m".into()), tone: Tone::Dim }
        );
        let c = cache(Some(&e), Some(&warm), true, true, later(at, 230), false);
        assert_eq!(
            (c.text.as_str(), c.lit, c.hot, c.keep.as_deref(), c.tone),
            ("38s left of 5m", Some(4), true, Some("keep-warm in 1m"), Tone::Warn)
        );
        assert_eq!(cache(Some(&e), None, true, true, later(at, 230), true).text, "under 1m left of 5m", "calm: to the minute");
        let hour = answer(json!({"state": "warm", "warm_for_secs": 2340, "proof_ttl_secs": 3600, "requested_ttl_secs": 3600}), at);
        assert_eq!(
            cache(Some(&hour), None, true, true, at, false),
            Cache { lit: Some(20), hot: false, text: "about 39m left of 1h".into(), keep: None, tone: Tone::Dim }
        );
        // 1h asked, 5m proved: counted against what the server honours,
        // and the ask said.
        let asked = answer(json!({"state": "warm", "warm_for_secs": 268, "proof_ttl_secs": 300, "requested_ttl_secs": 3600}), at);
        assert_eq!(
            (cache(Some(&asked), None, true, true, at, false).text.as_str(), cache(Some(&asked), None, true, true, at, false).lit),
            ("about 4m left · ttl 5m of 1h", Some(27))
        );
        // Run out: may have expired, as the panel says.
        let c = cache(Some(&e), None, true, true, later(at, 300), false);
        assert_eq!((c.text.as_str(), c.lit, c.tone), ("may have expired", Some(0), Tone::Warn));
        let c = cache(Some(&answer(json!({"state": "cold", "reason": "expired", "proof_ttl_secs": 300}), at)), None, true, true, at, false);
        assert_eq!((c.text.as_str(), c.lit), ("expired", Some(0)));
        let c = cache(Some(&answer(json!({"state": "unknown", "reason": "busy"}), at)), None, true, true, at, false);
        assert_eq!((c.text.as_str(), c.lit, c.tone), ("busy", None, Tone::Dim));
        assert_eq!(cache(None, None, true, true, at, false).text, "no reading yet");
        assert_eq!(cache(Some(&e), Some(&warm), false, true, at, false).text, format!("— {NO_CACHE}"), "a daemon that can't say");
        let c = cache(Some(&e), Some(&warm), true, false, at, false);
        assert_eq!((c.text, c.lit, c.keep), (format!("— {NOT_HERE}"), None, None), "not attached: nothing of another store's");
        assert_eq!(TICKS, 30);
    }

    fn session(created: Option<i64>, workers: Vec<Worker>) -> Session {
        Session {
            id: "s".into(),
            journal: "s".into(),
            key: 1,
            title: "t".into(),
            state: State::Running,
            count: None,
            model: "opus-4-1".into(),
            created,
            spend: Some(41.2),
            fill: Ok(0.74),
            window: None,
            doing: String::new(),
            attached: true,
            workers,
            more: 0,
            running: 0,
        }
    }

    /// Line 2: model, age, spend and context fill; not attached, a dash
    /// for the fill. The caption counts the sessions and the workers
    /// running.
    #[test]
    fn a_sessions_second_line_and_the_caption() {
        let now = 1_000_000;
        let s = session(Some(now - 4335), vec![]);
        assert_eq!(s.line2(now, false), "opus-4-1 · 1h 12m · $41.20 · 74% full");
        let s = Session { fill: Err(NOT_HERE), spend: None, created: Some(now - 134), ..s };
        assert_eq!(s.line2(now, false), "opus-4-1 · 2m 14s · — · — full");
        assert_eq!(s.line2(now, true), "opus-4-1 · 2m · — · — full");
        let live = Live { sessions: vec![s.clone(), s.clone(), s.clone(), s], running: 7 };
        assert_eq!(live.caption(), "4   S E S S I O N S   ·   7   W O R K E R S");
        assert_eq!(Live { sessions: vec![session(None, vec![])], running: 1 }.caption(), "1   S E S S I O N   ·   1   W O R K E R");
    }

    /// The next draw is asked for when the first thing said changes: at
    /// Full each second while an age under an hour counts (a session's; a
    /// worker's while its rows are drawn) or a countdown is under a
    /// minute; else at its next minute (Reduced and Off: every age and
    /// countdown to the minute). Nothing counting: none.
    #[test]
    fn the_band_draws_again_when_what_it_says_changes() {
        let (now, mono) = (1_000_000, Instant::now());
        let s = Duration::from_secs;
        let at = |sessions: Vec<Session>| Live { sessions, running: 0 };
        assert_eq!(next_change(&at(vec![]), &[], now, mono, false, true), None, "nothing counts");
        let old = session(Some(now - 4335), vec![]);
        assert_eq!(next_change(&at(vec![old.clone()]), &[], now, mono, false, true), Some(s(45)), "1h 12m 15s: at 1h 13m");
        let young = session(Some(now - 134), vec![]);
        assert_eq!(next_change(&at(vec![old.clone(), young.clone()]), &[], now, mono, false, true), Some(s(1)), "2m 14s: each second");
        assert_eq!(next_change(&at(vec![young]), &[], now, mono, true, true), Some(s(46)), "calm: at 3m");
        let w = |age| Worker { age, ..worker(Liveness::Running) };
        let busy = session(Some(now - 4335), vec![w(Age::Since(now - 20)), w(Age::Ran(30))]);
        assert_eq!(next_change(&at(vec![busy.clone()]), &[], now, mono, false, true), Some(s(1)), "a worker's age, drawn");
        assert_eq!(next_change(&at(vec![busy]), &[], now, mono, false, false), Some(s(45)), "not drawn under 900 px");
        let ended = session(None, vec![w(Age::Ran(30))]);
        assert_eq!(next_change(&at(vec![ended.clone()]), &[], now, mono, false, true), None, "an ended run counts no more");
        // A countdown: about 4m left (4m 28s) changes at 4m; 38 s, each second.
        let c = |left: u64, ping: Option<u64>| vec![Some((s(left), ping.map(s)))];
        assert_eq!(next_change(&at(vec![ended.clone()]), &c(268, None), now, mono, false, true), Some(s(28)));
        assert_eq!(next_change(&at(vec![ended.clone()]), &c(38, None), now, mono, false, true), Some(s(1)));
        assert_eq!(next_change(&at(vec![ended.clone()]), &c(38, None), now, mono, true, true), Some(s(38)), "calm: at zero");
        assert_eq!(
            next_change(&at(vec![ended.clone()]), &c(268, Some(130)), now, mono, false, true),
            Some(s(10)),
            "keep-warm in 2m: at 1m"
        );
        assert_eq!(next_change(&at(vec![ended]), &[None], now, mono, false, true), None, "no countdown");
    }
}
