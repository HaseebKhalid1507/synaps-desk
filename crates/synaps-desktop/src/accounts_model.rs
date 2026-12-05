//! The ACCOUNTS band's model without GPUI, take 4b of the Accounts
//! overhaul (`accounts-overhaul/NOTES.md`: Bricks under a resets strip).
//! For each window, three answers: how much is left (a figure and twenty
//! lit bricks), when it resets (a countdown and the local clock, `resets
//! in 2h 14m · Fri 13:51`), and whether it will last (the pace). For each
//! login, what it is in one line (folded) and where it sorts (tightest
//! first). Over every login, the resets strip: the next five hours and
//! the next seven days, from now.
//!
//! Everything here is built once per arrival (a report, a source's read),
//! never per frame, as of the report's `generated_at_ms`: every time is to
//! the minute, so nothing moves between the minute's reports. The pace is
//! as of the read (`observed_at`), the now tick as of the report. A window
//! whose reset is before the report is "reset due": never rolled forward.
//! Unknown is `—` with why, never 0, never full; a stale snapshot is
//! unknown ([`crate::accounts::STALE_MS`]).

use std::collections::BTreeMap;

use chrono::{DateTime, Datelike as _, Local, LocalResult, NaiveDateTime, TimeDelta, TimeZone as _, Timelike as _, Utc};
use synaps_client::broker::Severity;

use crate::accounts::{AccountKey, Cell, NONE, Tone, Window};

pub(crate) const MIN: u64 = 60_000;
pub(crate) const HOUR: u64 = 60 * MIN;
pub(crate) const DAY: u64 = 24 * HOUR;

/// At this much left (%) or under, a window is low (`warn`).
pub(crate) const LOW: f64 = 20.;
/// Used over this share of the time elapsed: ON PACE; over all of it:
/// RUNS OUT; under it: UNDER PACE.
pub(crate) const ON_PACE: f64 = 0.85;
/// Under this share of a window elapsed there is no pace (JUST BEGAN).
pub(crate) const TOO_EARLY: f64 = 0.05;
/// Up to this many logins all are drawn in full.
pub(crate) const IN_FULL: usize = 4;
/// A window's track, and a folded line's.
pub(crate) const BRICKS: usize = 20;
pub(crate) const MINI_BRICKS: usize = 10;
/// A reset this far from now or more reads its date (`Dec 11 13:40`).
const DATED: u64 = 6 * DAY + 12 * HOUR;
/// A window this long or longer is ruled in days, else in hours; ruled
/// only up to this many parts.
const IN_DAYS: u64 = 6 * DAY;
const MOST_PARTS: u32 = 12;

/// The time zone the clock strings are read in: the system's, or (tests,
/// stills) a fixed offset east of UTC, in seconds.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Zone {
    #[default]
    Local,
    /// Seconds east of UTC (tests and stills: the mock's EST).
    #[cfg(test)]
    Fixed(i32),
    /// Tests: a zone's rules as IANA's data gives them, `(from, east)`:
    /// seconds east of UTC from epoch ms `from` on (the first, before it
    /// too).
    #[cfg(test)]
    Rules(&'static [(i64, i32)]),
}

impl Zone {
    #[cfg(test)]
    fn fixed(east: i32) -> chrono::FixedOffset {
        chrono::FixedOffset::east_opt(east).unwrap_or_else(|| chrono::FixedOffset::east_opt(0).expect("UTC"))
    }

    /// Under `rules`, the seconds east of UTC at `ms`.
    #[cfg(test)]
    fn east_at(rules: &[(i64, i32)], ms: i64) -> i32 {
        rules.iter().rev().find(|r| r.0 <= ms).or(rules.first()).map_or(0, |r| r.1)
    }

    /// The wall clock at `ms` (epoch ms).
    pub(crate) fn wall(self, ms: u64) -> NaiveDateTime {
        let t = DateTime::<Utc>::from_timestamp_millis(i64::try_from(ms).unwrap_or(i64::MAX)).unwrap_or_default();
        match self {
            Zone::Local => t.with_timezone(&Local).naive_local(),
            #[cfg(test)]
            Zone::Fixed(east) => t.with_timezone(&Self::fixed(east)).naive_local(),
            #[cfg(test)]
            Zone::Rules(r) => t.with_timezone(&Self::fixed(Self::east_at(r, t.timestamp_millis()))).naive_local(),
        }
    }

    /// Every instant a wall time is, the earlier first: one; two where the
    /// clock goes back over it; none in a gap where it jumps it.
    pub(crate) fn instants(self, w: NaiveDateTime) -> Vec<u64> {
        let all: Vec<i64> = match self {
            Zone::Local => match Local.from_local_datetime(&w) {
                LocalResult::Single(t) => vec![t.timestamp_millis()],
                LocalResult::Ambiguous(a, b) => vec![a.timestamp_millis(), b.timestamp_millis()],
                LocalResult::None => Vec::new(),
            },
            #[cfg(test)]
            Zone::Fixed(east) => vec![w.and_utc().timestamp_millis() - i64::from(east) * 1000],
            #[cfg(test)]
            Zone::Rules(r) => {
                let utc = w.and_utc().timestamp_millis();
                let mut v: Vec<i64> =
                    r.iter().map(|x| utc - i64::from(x.1) * 1000).filter(|&t| i64::from(Self::east_at(r, t)) * 1000 == utc - t).collect();
                v.sort_unstable();
                v.dedup();
                v
            }
        };
        all.into_iter().filter_map(|t| u64::try_from(t).ok()).collect()
    }

    /// The instant a wall time is (the earlier, where a clock goes back;
    /// none, in a gap where it goes forward).
    pub(crate) fn instant(self, w: NaiveDateTime) -> Option<u64> {
        self.instants(w).first().copied()
    }
}

// ── words ────────────────────────────────────────────────────────────────

/// A countdown, to the minute: `under 1m`, `47m`, `2h 14m`, `3d 08h`.
pub(crate) fn countdown(ms: u64) -> String {
    match ms / MIN {
        0 => "under 1m".into(),
        m if m < 60 => format!("{m}m"),
        m if m < 1440 => format!("{}h {:02}m", m / 60, m % 60),
        m => format!("{}d {:02}h", m / 1440, (m % 1440) / 60),
    }
}

/// A time past, as of the report: `38s ago` under a minute (it changes
/// only with the report), then as a countdown.
pub(crate) fn ago(now: u64, at: u64) -> String {
    match now.checked_sub(at) {
        Some(d) if d < MIN => format!("{}s ago", d / 1000),
        Some(d) => format!("{} ago", countdown(d)),
        // A clock that moved backwards.
        None => format!("in {}", countdown(at - now)),
    }
}

/// The local clock at `t`: `Fri 13:40`; six and a half days or more from
/// `now`, `Dec 11 13:40`.
pub(crate) fn clock(now: u64, t: u64, z: Zone) -> String {
    let w = z.wall(t);
    if t.abs_diff(now) >= DATED { w.format("%b %-d %H:%M").to_string() } else { w.format("%a %H:%M").to_string() }
}

/// A percent as a figure: whole, and `<1` for a sliver.
pub(crate) fn pct(v: f64) -> String {
    if v > 0. && v < 1. { "<1".into() } else { format!("{}", v.round() as i64) }
}

// ── one window ───────────────────────────────────────────────────────────

/// Where a window is going at the pace it has kept since it began: used
/// over elapsed, carried on in a straight line, as of the read.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Pace {
    /// No pace, and why (`None`: nothing known to say it of).
    None(Option<&'static str>),
    /// At its limit: the provider says so, or nothing is left.
    Limit,
    /// Its reset has passed and no read has landed since.
    Due,
    /// Nothing used.
    Untouched,
    /// Under [`TOO_EARLY`] of it elapsed at the read.
    Early,
    /// Runs dry at `at_ms`, `x` of the way through the window, this long
    /// before it resets.
    Out {
        at_ms: u64,
        x: f32,
        before_ms: u64,
    },
    /// At the reset about this much is left (%).
    On {
        end_left: f64,
    },
    Under {
        end_left: f64,
    },
}

/// The pace of a window `used` % used (`at_limit`: the provider says it
/// is used up) that resets at `reset` and is `dur` ms long, read at
/// `read_at`, as of `now`.
pub(crate) fn pace(used: Option<f64>, at_limit: bool, reset: Option<u64>, dur: Option<u64>, now: u64, read_at: u64) -> Pace {
    let Some(used) = used else { return Pace::None(None) };
    if reset.is_some_and(|r| r <= now) {
        return Pace::Due;
    }
    if at_limit || used >= 100. {
        return Pace::Limit;
    }
    let Some(reset) = reset else { return Pace::None(Some("reset not given")) };
    let Some(dur) = dur.filter(|d| *d > 0) else { return Pace::None(Some("window length not given")) };
    if used <= 0. {
        return Pace::Untouched;
    }
    let (start, len) = (reset as f64 - dur as f64, dur as f64);
    let read = read_at.min(now) as f64;
    let e = (read - start) / len;
    if e < TOO_EARLY {
        return Pace::Early;
    }
    let ratio = used / (e * 100.);
    if ratio > 1. {
        let at = start + (read - start) * 100. / used;
        if at <= now as f64 {
            return Pace::None(Some("not read since it would have run out"));
        }
        let at_ms = at.round() as u64;
        return Pace::Out { at_ms, x: ((at - start) / len) as f32, before_ms: reset.saturating_sub(at_ms) };
    }
    let end_left = 100. - (used / e).min(100.);
    if ratio > ON_PACE { Pace::On { end_left } } else { Pace::Under { end_left } }
}

/// The pace in words: its state in capitals, then what it comes to (a
/// projection carries `≈`), and its tone. A forecast is never red.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct PaceWords {
    pub key: &'static str,
    pub what: String,
    pub tone: Tone,
}

pub(crate) fn pace_words(p: &Pace, now: u64, z: Zone) -> PaceWords {
    let w = |key, what: String, tone| PaceWords { key, what, tone };
    match p {
        Pace::Limit => w("AT ITS LIMIT", String::new(), Tone::Err),
        Pace::Due => w("RESET DUE", "as last read".into(), Tone::Dim),
        Pace::Untouched => w("UNTOUCHED", String::new(), Tone::Dim),
        Pace::Early => w("JUST BEGAN", "too early for a pace".into(), Tone::Dim),
        Pace::Out { at_ms, before_ms, .. } => {
            w("RUNS OUT", format!("≈ {} · {} too soon", clock(now, *at_ms, z), countdown(*before_ms)), Tone::Warn)
        }
        Pace::On { end_left } => w("ON PACE", format!("≈ {}% left at reset", pct(*end_left)), Tone::Plain),
        Pace::Under { end_left } => w("UNDER PACE", format!("≈ {}% left at reset", pct(*end_left)), Tone::Plain),
        Pace::None(Some(why)) => w("", format!("no pace: {why}"), Tone::Dim),
        Pace::None(None) => w("", String::new(), Tone::Dim),
    }
}

/// When a window resets, in words: said in its row for every window of
/// every login (healthy, in use or used up), never left blank.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Resets {
    /// `reset unknown · stale`: its login's windows are unknown now (a
    /// stale snapshot's reset is not shown, as none of its figures are).
    Unknown(String),
    /// `reset not given`: the broker gave none.
    NotGiven,
    /// `reset due · not read since`.
    Due,
    /// `resets in 2h 14m` and `Fri 13:51`.
    At { lead: String, clock: String },
}

impl Resets {
    /// The row's words: `resets in 2h 14m · Fri 13:51`.
    pub(crate) fn text(&self) -> String {
        match self {
            Resets::Unknown(why) => format!("reset unknown · {why}"),
            Resets::NotGiven => "reset not given".into(),
            Resets::Due => "reset due · not read since".into(),
            Resets::At { lead, clock } => format!("{lead} · {clock}"),
        }
    }

    /// The row's words in the pieces a narrow column wraps between, never
    /// inside: `resets in 2h 14m` and `· Fri 13:51` ([`Resets::text`] is
    /// them on one line).
    pub(crate) fn pieces(&self) -> (String, Option<String>) {
        match self {
            Resets::Unknown(why) => ("reset unknown".into(), Some(format!("· {why}"))),
            Resets::NotGiven => ("reset not given".into(), None),
            Resets::Due => ("reset due".into(), Some("· not read since".into())),
            Resets::At { lead, clock } => (lead.clone(), Some(format!("· {clock}"))),
        }
    }
}

/// One window, as shown.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Win {
    /// `5h`, `7d`, `7d fable`.
    pub label: String,
    /// It covers the whole account (not one model or feature).
    pub account: bool,
    /// Left and used, 0..=100; `None`: unknown (never 0, never full).
    pub left: Option<f64>,
    pub used: Option<f64>,
    /// The figure: `59`, `<1`, `—`.
    pub figure: String,
    /// Why it is unknown (`not given`, `stale`).
    pub why: Option<String>,
    /// The figure's and the lit bricks' tone: `Err` at its limit or
    /// `critical`, `Warn` low or `warning`, `Dim` due.
    pub tone: Tone,
    pub at_limit: bool,
    pub reset_ms: Option<u64>,
    pub dur_ms: Option<u64>,
    /// Its reset has passed, as of the report.
    pub due: bool,
    pub resets: Resets,
    /// How much of it has elapsed (the rail and the now tick); `None`: not
    /// known (no reset or no length).
    pub elapsed: Option<f32>,
    /// The rail's parts: its days (a week) or hours; 0: none ruled.
    pub parts: u32,
    pub pace: Pace,
    pub words: PaceWords,
}

impl Win {
    /// A window of a login whose windows are unknown now (stale, refused,
    /// offline): its label, a hollow track, `—` and why.
    fn unknown(label: &str, account: bool, why: &str) -> Win {
        Win {
            label: label.to_string(),
            account,
            left: None,
            used: None,
            figure: NONE.into(),
            why: Some(why.to_string()),
            tone: Tone::Dim,
            at_limit: false,
            reset_ms: None,
            dur_ms: None,
            due: false,
            resets: Resets::Unknown(why.to_string()),
            elapsed: None,
            parts: 0,
            pace: Pace::None(None),
            words: pace_words(&Pace::None(None), 0, Zone::Local),
        }
    }

    /// `w` as read at `read_at`, as of `now`.
    pub(crate) fn of(w: &Window, now: u64, read_at: u64, z: Zone) -> Win {
        let left = w.left();
        let used = left.map(|l| 100. - l);
        let at_limit = w.limit_reached == Some(true) || left.is_some_and(|l| l <= 0.);
        let reset = w.reset_at_ms;
        let dur = w.duration_secs.filter(|s| *s > 0).map(|s| s.saturating_mul(1000));
        let due = reset.is_some_and(|r| r <= now);
        let tone = match left {
            None => Tone::Dim,
            Some(_) if due => Tone::Dim,
            Some(l) if l <= 0. || w.severity == Some(Severity::Critical) => Tone::Err,
            Some(l) if l <= LOW || w.severity == Some(Severity::Warning) => Tone::Warn,
            Some(_) => Tone::Plain,
        };
        let resets = match reset {
            None => Resets::NotGiven,
            Some(_) if due => Resets::Due,
            // Used up or not, the same words: when it comes back is when it
            // resets (AT ITS LIMIT says the rest).
            Some(r) => Resets::At { lead: format!("resets in {}", countdown(r - now)), clock: clock(now, r, z) },
        };
        let elapsed = match (reset, dur) {
            (Some(r), Some(d)) => Some(((now as f64 - (r as f64 - d as f64)) / d as f64).clamp(0., 1.) as f32),
            _ => None,
        };
        let parts = dur.map_or(0, |d| {
            let n = if d >= IN_DAYS { (d as f64 / DAY as f64).round() } else { (d as f64 / HOUR as f64).round() } as u32;
            if n <= MOST_PARTS { n } else { 0 }
        });
        let pace = pace(used, at_limit, reset, dur, now, read_at);
        Win {
            label: w.label.clone(),
            account: w.scope == synaps_client::broker::WindowScope::Account,
            left,
            used,
            figure: left.map_or_else(|| NONE.to_string(), pct),
            why: left.is_none().then(|| w.unknown.unwrap_or("not given").to_string()),
            tone,
            at_limit,
            reset_ms: reset,
            dur_ms: dur,
            due,
            resets,
            elapsed,
            parts,
            words: pace_words(&pace, now, z),
            pace,
        }
    }

    /// Known, and saying something of now (not due).
    pub(crate) fn current(&self) -> bool {
        self.left.is_some() && !self.due
    }

    pub(crate) fn runs_out(&self) -> bool {
        matches!(self.pace, Pace::Out { .. })
    }
}

/// The order windows go across: the account's by length (5h, 7d), then a
/// model's or feature's (`7d fable`).
pub(crate) fn order_key(account: bool, dur_ms: Option<u64>, label: &str) -> (bool, u64, String) {
    (!account, dur_ms.unwrap_or(u64::MAX), label.to_string())
}

// ── one login ────────────────────────────────────────────────────────────

/// What a login is now: it decides its square, its place and its line.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum State {
    /// The broker is cooling the whole account down.
    Cool,
    /// A window of the whole account is at its limit.
    Limit,
    /// Its windows are known.
    Ok,
    /// Not known now (stale, refused, offline, not read).
    Unknown,
    /// Read, and the provider lists no window.
    None,
}

impl State {
    /// Tightest first: what cannot be used now, then what is known (by
    /// the least left), then what is not, then what has no window.
    fn rank(self) -> u8 {
        match self {
            State::Cool | State::Limit => 0,
            State::Ok => 1,
            State::Unknown => 2,
            State::None => 3,
        }
    }
}

/// A login's square: `ok`, `warn_mark`, or hollow.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Square {
    Ok,
    Warn,
    Hollow,
}

/// A line under a login: a cooldown, a held refresh, a failed read.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Line {
    pub text: String,
    pub more: String,
    pub tone: Tone,
}

/// One login, as shown.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Login {
    pub key: AccountKey,
    /// `rotating` (or a newer daemon's kind); `None` when stable.
    pub identity: Option<&'static str>,
    /// Its name on the strip: its label, or with its provider where
    /// another login has the same label.
    pub name: String,
    /// The dim words under its name: plan, the read, the token.
    pub meta: Vec<Cell>,
    pub lines: Vec<Line>,
    /// Its windows, in [`order_key`]'s order.
    pub wins: Vec<Win>,
    /// Why its windows are unknown.
    pub why: Option<String>,
    pub state: State,
    pub square: Square,
    /// Its tightest current window (by `wins` index).
    pub tight: Option<usize>,
    /// Folded to a line, the one thing to know.
    pub tail: Cell,
    /// It has something to say: drawn in full however many logins.
    pub loud: bool,
    /// It has windows to draw in full.
    pub drawable: bool,
    /// Its credits in words (`credits 51,884 · banked resets 2`).
    pub credits: Option<String>,
}

impl Login {
    pub(crate) fn who(&self) -> String {
        format!("{} {}", self.key.provider, self.key.label)
    }
}

/// What [`login`] is given of an account beside its windows.
pub(crate) struct Facts {
    pub key: AccountKey,
    pub identity: Option<&'static str>,
    pub plan: Option<String>,
    /// The read and the token, as the meta line says them.
    pub read: Cell,
    pub token: Option<Cell>,
    pub lines: Vec<Line>,
    /// A refused refresh is held: it cannot be used until signed in.
    pub held: bool,
    /// The whole account is cooling down: until, and how long.
    pub cooling: Option<String>,
    /// Its credits in words, under its windows.
    pub credits: Option<String>,
}

/// One login, from what is known of it: `windows` read at `read_at`, or
/// unknown and why.
/// A login's windows as read (and when), or, unknown, the labels and
/// kinds (`true`: the account's) of those it had, and why.
pub(crate) type Read<'a> = Result<(&'a [Window], u64), (Vec<(String, bool)>, String)>;

pub(crate) fn login(f: Facts, windows: Read<'_>, now: u64, z: Zone) -> Login {
    let (mut wins, why) = match windows {
        Ok((ws, read_at)) => (ws.iter().map(|w| Win::of(w, now, read_at, z)).collect::<Vec<_>>(), None),
        Err((labels, why)) => (labels.iter().map(|(l, account)| Win::unknown(l, *account, &why)).collect(), Some(why)),
    };
    wins.sort_by_key(|w| order_key(w.account, w.dur_ms, &w.label));
    let tight = wins
        .iter()
        .enumerate()
        .filter(|(_, w)| w.current())
        .min_by(|a, b| a.1.left.unwrap_or(f64::MAX).total_cmp(&b.1.left.unwrap_or(f64::MAX)))
        .map(|(i, _)| i);
    let state = if why.is_some() || f.held {
        State::Unknown
    } else if f.cooling.is_some() {
        State::Cool
    } else if wins.iter().any(|w| w.account && w.current() && w.at_limit) {
        State::Limit
    } else if wins.is_empty() {
        State::None
    } else {
        State::Ok
    };
    let square = match state {
        State::Ok => Square::Ok,
        State::Cool | State::Limit => Square::Warn,
        State::Unknown | State::None => Square::Hollow,
    };
    let out = wins.iter().filter(|w| w.current()).filter_map(|w| match w.pace {
        Pace::Out { at_ms, before_ms, .. } => Some((at_ms, before_ms, w)),
        _ => None,
    });
    let out = out.min_by_key(|x| x.0);
    let failed = f.lines.iter().find(|l| l.tone == Tone::Err);
    let tail = if let Some(c) = &f.cooling {
        Cell { text: c.clone(), tone: Tone::Warn }
    } else if why.is_some() || f.held {
        let mut s = why.as_ref().map(|w| format!("{NONE} {w}")).unwrap_or_default();
        if let Some(l) = failed {
            let more = if l.more.is_empty() { String::new() } else { format!(", {}", l.more) };
            s = if s.is_empty() { format!("{}{more}", l.text) } else { format!("{s} · {}{more}", l.text) };
        }
        Cell { text: s, tone: if failed.is_some() { Tone::Err } else { Tone::Dim } }
    } else if wins.is_empty() {
        Cell { text: "no window reported".into(), tone: Tone::Dim }
    } else if let Some((at, before, w)) = out {
        Cell {
            text: format!("{} runs out ≈ {}, {} before it resets", w.label.to_uppercase(), clock(now, at, z), countdown(before)),
            tone: Tone::Warn,
        }
    } else if let Some(w) = tight.map(|i| &wins[i]) {
        // When it resets is said by each window's own row.
        let left = w.left.unwrap_or_default();
        Cell { text: format!("{}% left of {}", pct(left), w.label), tone: w.tone }
    } else if let Some(w) = wins.iter().find(|w| w.left.is_none()) {
        // None current: never a bare dash, its why.
        Cell { text: format!("{NONE} {}", w.why.as_deref().unwrap_or("not given")), tone: Tone::Dim }
    } else {
        // Every window due.
        Cell { text: Resets::Due.text(), tone: Tone::Dim }
    };
    let loud = state.rank() == 0 || !f.lines.is_empty() || wins.iter().any(|w| w.left.is_some() && (w.tone != Tone::Plain || w.runs_out()));
    let drawable = why.is_none() && wins.iter().any(|w| w.left.is_some() || w.reset_ms.is_some());
    let mut meta = Vec::new();
    if let Some(p) = f.plan.filter(|p| !p.is_empty()) {
        meta.push(Cell { text: p, tone: Tone::Dim });
    }
    meta.push(f.read);
    meta.extend(f.token);
    if let Some(kind) = f.identity {
        meta.push(Cell { text: kind.into(), tone: Tone::Dim });
    }
    Login {
        name: f.key.label.clone(),
        key: f.key,
        identity: f.identity,
        meta,
        lines: f.lines,
        wins,
        why,
        state,
        square,
        tight,
        tail,
        loud,
        drawable,
        credits: f.credits,
    }
}

/// Tightest first, then the broker's order: what cannot be used now, then
/// by the least left in any window, then what is not known, then what has
/// no window.
pub(crate) fn sort(logins: &mut [Login]) {
    logins.sort_by(|a, b| {
        let key = |l: &Login| l.tight.and_then(|i| l.wins[i].left).unwrap_or(101.);
        a.state.rank().cmp(&b.state.rank()).then(key(a).total_cmp(&key(b)))
    });
}

/// A strip name for each login: its label, or its provider and label
/// where another login has the same label.
pub(crate) fn name(logins: &mut [Login]) {
    let mut seen: BTreeMap<String, usize> = BTreeMap::new();
    for l in logins.iter() {
        *seen.entry(l.key.label.clone()).or_default() += 1;
    }
    for l in logins.iter_mut() {
        l.name = if seen[&l.key.label] > 1 { l.who() } else { l.key.label.clone() };
    }
}

/// Which logins are drawn in full (by index), and which as a line: up to
/// [`IN_FULL`] all of them; over that, those with something to say. A
/// login opened or folded by hand (`by`) stays so; `all`: OPEN ALL. One
/// with nothing to draw in full is always a line.
pub(crate) fn split(logins: &[Login], by: &BTreeMap<AccountKey, bool>, all: bool) -> (Vec<usize>, Vec<usize>) {
    let few = logins.len() <= IN_FULL;
    let (mut full, mut lines) = (Vec::new(), Vec::new());
    for (i, l) in logins.iter().enumerate() {
        let open = l.drawable && by.get(&l.key).copied().unwrap_or(all || few || l.loud);
        if open { full.push(i) } else { lines.push(i) }
    }
    (full, lines)
}

// ── the header's count ───────────────────────────────────────────────────

/// What needs attention, in the band's margin: `1 COOLING DOWN`.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Tally {
    pub n: Option<usize>,
    pub text: &'static str,
    pub tone: Tone,
}

/// A window that says it lasts to its reset: read, current, and on or
/// under pace, or untouched.
fn lasts(w: &Win) -> bool {
    w.current() && matches!(w.pace, Pace::On { .. } | Pace::Under { .. } | Pace::Untouched)
}

/// A window with no pace to tell: its percent not read, no reset or no
/// length given, just begun, due, or not read since it would have run out.
fn no_pace(w: &Win) -> bool {
    matches!(w.pace, Pace::None(_) | Pace::Early | Pace::Due)
}

/// What needs attention, and ALL WITHIN PACE only where every window of
/// every login read says it lasts: never of what is not known.
pub(crate) fn tally(logins: &[Login], down: bool) -> Vec<Tally> {
    if down {
        return vec![Tally { n: None, text: "BROKER NOT ANSWERING", tone: Tone::Err }];
    }
    let n = |f: &dyn Fn(&Login) -> bool| logins.iter().filter(|l| f(l)).count();
    let out = [
        (n(&|l| matches!(l.state, State::Cool | State::Limit)), "COOLING DOWN", Tone::Warn),
        (n(&|l| l.state == State::Ok && l.wins.iter().any(|w| w.current() && w.runs_out())), "ON COURSE TO RUN OUT", Tone::Warn),
        (n(&|l| l.state == State::Unknown), "NOT READ", Tone::Dim),
        (n(&|l| l.state == State::Ok && l.wins.iter().any(no_pace)), "PACE NOT KNOWN", Tone::Dim),
    ];
    let out: Vec<Tally> = out.into_iter().filter(|x| x.0 > 0).map(|(n, text, tone)| Tally { n: Some(n), text, tone }).collect();
    let mut read = logins.iter().filter(|l| l.state == State::Ok).peekable();
    if out.is_empty() && read.peek().is_some() && read.all(|l| l.wins.iter().all(lasts)) {
        return vec![Tally { n: None, text: "ALL WITHIN PACE", tone: Tone::Ok }];
    }
    out
}

// ── the resets strip ─────────────────────────────────────────────────────

/// The strip's two clocks: the next five hours (windows of six hours or
/// less) and the next seven days (the rest).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Span {
    Hours,
    Week,
}

impl Span {
    pub(crate) fn len(self) -> u64 {
        match self {
            Span::Hours => 5 * HOUR,
            Span::Week => 7 * DAY,
        }
    }

    fn title(self) -> &'static str {
        match self {
            Span::Hours => "RESETS · NEXT 5 H",
            Span::Week => "RESETS · NEXT 7 D",
        }
    }

    /// `w` is on this clock: by its length, or with none by when it resets.
    fn holds(self, w: &Win, now: u64) -> bool {
        let short = match w.dur_ms {
            Some(d) => d <= 6 * HOUR,
            None => w.reset_ms.is_some_and(|r| r.saturating_sub(now) <= 6 * HOUR),
        };
        short == (self == Span::Hours)
    }
}

/// A reset's square.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum MarkTone {
    /// A reset (`s1`).
    Lit,
    /// A window ending there runs out before it (`warn_mark`).
    Warn,
    /// One is at its limit until it (`err`).
    Err,
    /// Due and not read since (at the NOW edge), or past the strip's end
    /// (at its far edge): hollow.
    Hollow,
}

/// One login's reset on a clock: its windows that reset at that minute.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Mark {
    /// Its login, by [`Table`](crate::accounts::Table) index.
    pub login: usize,
    /// Where, 0 (now) ..= 1 (the strip's end).
    pub x: f32,
    pub at_ms: u64,
    pub tone: MarkTone,
    /// Its label: `inference2`, `team 7d code-review`, `work · 7d fable
    /// back`, `openai-codex default · due`.
    pub text: String,
    /// Its name in full, for assistive technology.
    pub aria: String,
}

/// A clock tick: where, and its label (`14:00`, `SUN 6`), shown where it
/// fits ([`tick_labels`]).
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Tick {
    pub x: f32,
    pub label: String,
}

/// One row of the strip.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Row {
    pub span: Span,
    /// `RESETS · NEXT 5 H`.
    pub title: &'static str,
    /// `first in 1h 12m`, or `all due`.
    pub first: String,
    /// `5 of 8 logins`, when not every login has a mark.
    pub of: Option<String>,
    /// `11:37`, after NOW.
    pub now: String,
    pub ticks: Vec<Tick>,
    /// In the order they reset.
    pub marks: Vec<Mark>,
}

/// The clock's ticks from `now` over `span`: each local hour, or each
/// local midnight, at its real instant. An hour the clock jumps (a gap)
/// has none, one it goes back over has two, and an hour is never an
/// hour's step labelled as if the clock had not moved (a half-hour shift).
fn ticks(span: Span, now: u64, z: Zone) -> Vec<Tick> {
    let (len, end) = (span.len(), now + span.len());
    let mut at = Vec::new();
    let w = z.wall(now);
    match span {
        Span::Hours => {
            // Five hours from now cross six local hours at most, a shift
            // of the clock with them.
            let top = w.with_minute(0).and_then(|w| w.with_second(0)).and_then(|w| w.with_nanosecond(0));
            for h in (0..=7).filter_map(|k| top?.checked_add_signed(TimeDelta::hours(k))) {
                for t in z.instants(h) {
                    if (now..=end).contains(&t) {
                        at.push((t, h.format("%H:00").to_string()));
                    }
                }
            }
        }
        Span::Week => {
            let mut d = w.date();
            for _ in 0..9 {
                if let Some(t) = d.and_hms_opt(0, 0, 0).and_then(|m| z.instant(m))
                    && (now..=end).contains(&t)
                {
                    at.push((t, format!("{} {}", d.format("%a").to_string().to_uppercase(), d.day())));
                }
                match d.succ_opt() {
                    Some(n) => d = n,
                    None => break,
                }
            }
        }
    }
    // In time order as made: the hours and the days in turn, a wall time's
    // instants the earlier first.
    at.into_iter().map(|(t, label)| Tick { x: ((t - now) as f64 / len as f64) as f32, label }).collect()
}

/// NOW's label: this far into a clock.
pub(crate) const NOW_AT: f32 = 7.;
/// Room kept between a tick's label and the words beside it.
pub(crate) const TICK_GAP: f32 = 8.;

/// Which ticks show their labels on a clock `w` px wide whose NOW label is
/// `now_w` px wide (at [`NOW_AT`]): each centred on its tick as drawn,
/// whole inside the clock, [`TICK_GAP`] clear of NOW's label and of the
/// label before it. Measured, so it holds at any width and any minute.
pub(crate) fn tick_labels(ticks: &[Tick], w: f32, now_w: f32) -> Vec<bool> {
    let mut free = NOW_AT + now_w + TICK_GAP;
    ticks
        .iter()
        .map(|t| {
            let lw = t.label.chars().count() as f32 * LABEL_ADVANCE;
            let a = ((t.x * w).round() - lw / 2.).round();
            let shown = a >= free && a + lw <= w;
            if shown {
                free = a + lw + TICK_GAP;
            }
            shown
        })
        .collect()
}

/// The strip: a row a clock with a mark on it, each login's resets laid
/// from now (`logins` in the band's order). A login whose windows are
/// unknown, or that gave no reset, has none; `of` says so.
pub(crate) fn strip(logins: &[Login], now: u64, z: Zone) -> Vec<Row> {
    let mut rows = Vec::new();
    for span in [Span::Hours, Span::Week] {
        let len = span.len();
        let mut marks = Vec::new();
        for (i, l) in logins.iter().enumerate() {
            let here: Vec<&Win> = l.wins.iter().filter(|w| span.holds(w, now) && (w.reset_ms.is_some() || w.left.is_some())).collect();
            // One mark a login and a reset: `7d` and `7d fable` that reset
            // in the same minute are one.
            let mut by: BTreeMap<u64, Vec<&Win>> = BTreeMap::new();
            for w in &here {
                if let Some(r) = w.reset_ms {
                    by.entry((r + MIN / 2) / MIN).or_default().push(w);
                }
            }
            for wins in by.into_values() {
                let t = wins[0].reset_ms.unwrap_or(now);
                let (due, far) = (t <= now, t > now + len);
                let lim: Vec<&str> = wins.iter().filter(|w| w.at_limit).map(|w| w.label.as_str()).collect();
                let tone = if due || far {
                    MarkTone::Hollow
                } else if !lim.is_empty() {
                    MarkTone::Err
                } else if wins.iter().any(|w| w.runs_out()) {
                    MarkTone::Warn
                } else {
                    MarkTone::Lit
                };
                let labels: Vec<&str> = wins.iter().map(|w| w.label.as_str()).collect();
                let mut text = l.name.clone();
                // Not every window of the login on this clock: it names its own.
                if wins.len() < here.len() {
                    text.push(' ');
                    text.push_str(&labels.join(", "));
                }
                if due {
                    text.push_str(" · due");
                } else if far {
                    text.push_str(&format!(" · {}", clock(now, t, z)));
                } else if !lim.is_empty() {
                    if lim.len() < wins.len() {
                        text.push_str(&format!(" · {} back", lim.join(", ")));
                    } else {
                        text.push_str(" · back");
                    }
                }
                let when = if due {
                    "reset due, not read since".to_string()
                } else {
                    format!("{} in {}, {}", if lim.is_empty() { "resets" } else { "back" }, countdown(t - now), clock(now, t, z))
                };
                let aria = format!("{}: {} {when}", l.who(), labels.join(", "));
                let x = ((t as f64 - now as f64) / len as f64).clamp(0., 1.) as f32;
                marks.push(Mark { login: i, x, at_ms: t, tone, text, aria });
            }
        }
        if marks.is_empty() {
            continue;
        }
        marks.sort_by_key(|m| m.at_ms);
        let on = marks.iter().map(|m| m.login).collect::<std::collections::BTreeSet<_>>().len();
        let first = match marks.iter().find(|m| m.at_ms > now) {
            Some(m) => format!("first in {}", countdown(m.at_ms - now)),
            None => "all due".into(),
        };
        rows.push(Row {
            span,
            title: span.title(),
            first,
            of: (on < logins.len()).then(|| format!("{on} of {} logins", logins.len())),
            now: z.wall(now).format("%H:%M").to_string(),
            ticks: ticks(span, now, z),
            marks,
        });
    }
    rows
}

/// A label's advance: the mono face at 12 px is 0.6 em a character, so a
/// label's width is its length (no shaping).
pub(crate) const LABEL_ADVANCE: f32 = 7.2;
/// Room a label keeps beside its stem (its 7 px gap, and as much after).
pub(crate) const LABEL_PAD: f32 = 14.;
/// The levels a label may drop to.
pub(crate) const LEVELS: u8 = 3;

/// Where a mark's label sits: a level down, and left of its stem (`flip`)
/// or right.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Place {
    pub level: u8,
    pub flip: bool,
}

/// A row laid on a clock `w` px wide: its marks' labels placed, the levels
/// they take, and which ticks show their labels.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Laid {
    pub places: Vec<Option<Place>>,
    pub levels: u8,
    pub ticks: Vec<bool>,
}

/// `row` laid on a clock `w` px wide, its NOW label `now_w` px wide.
pub(crate) fn lay(row: &Row, w: f32, now_w: f32) -> Laid {
    let (places, levels) = settle(&row.marks, w);
    Laid { places, levels, ticks: tick_labels(&row.ticks, w, now_w) }
}

/// A row's labels placed on a clock `w` px wide: beside its stem, right or
/// left, on the first of [`LEVELS`] where it crosses no other label and no
/// other stem. Eight greedy orders (from the right or the left; level
/// first or side first; right first or left first); kept, the one with the
/// fewest marks left bare, then the fewest levels, then the fewest on the
/// left. A bare mark (`None`) is its square alone. The levels used: 1..=3.
pub(crate) fn settle(marks: &[Mark], w: f32) -> (Vec<Option<Place>>, u8) {
    let items: Vec<(usize, f32, f32)> =
        marks.iter().enumerate().map(|(i, m)| (i, m.x * w, m.text.chars().count() as f32 * LABEL_ADVANCE + LABEL_PAD)).collect();
    let mut sorted = items.clone();
    sorted.sort_by(|a, b| a.1.total_cmp(&b.1));
    let lay = |from_right: bool, side_first: bool, left_first: bool| {
        let mut taken: Vec<Vec<(f32, f32)>> = vec![Vec::new(); LEVELS as usize];
        let hit = |taken: &Vec<Vec<(f32, f32)>>, l: usize, a: f32, b: f32| taken[l].iter().any(|&(c, d)| a < d && b > c);
        let mut out = vec![None; marks.len()];
        let (mut bare, mut deep, mut flips) = (0u32, 0u8, 0u32);
        let order: Vec<&(usize, f32, f32)> = if from_right { sorted.iter().rev().collect() } else { sorted.iter().collect() };
        let sides = if left_first { [true, false] } else { [false, true] };
        for &&(i, x, lw) in &order {
            let mut free = Vec::new();
            for l in 0..LEVELS as usize {
                for flip in sides {
                    let (a, b) = if flip { (x - lw, x + 3.) } else { (x - 3., x + lw) };
                    if a >= -3. && b <= w + 3. && !hit(&taken, l, a, b) {
                        free.push((l, flip, a, b));
                    }
                }
                // Its stem would cross a label here: no deeper.
                if hit(&taken, l, x - 3., x + 3.) {
                    break;
                }
            }
            let at = if side_first { free.iter().find(|f| f.1 == sides[0]).or(free.first()) } else { free.first() };
            let Some(&(l, flip, a, b)) = at else {
                bare += 1;
                taken[0].push((x - 3., x + 3.));
                continue;
            };
            taken[l].push((a, b));
            for t in taken.iter_mut().take(l) {
                t.push((x - 3., x + 3.));
            }
            deep = deep.max(l as u8);
            flips += u32::from(flip);
            out[i] = Some(Place { level: l as u8, flip });
        }
        (bare * 1000 + u32::from(deep) * 10 + flips, out, deep)
    };
    let mut best: Option<(u32, Vec<Option<Place>>, u8)> = None;
    for k in 0..8u8 {
        let got = lay(k & 4 == 0, k & 2 != 0, k & 1 != 0);
        if best.as_ref().is_none_or(|b| got.0 < b.0) {
            best = Some(got);
        }
    }
    let (_, out, deep) = best.unwrap_or_default();
    (out, deep + 1)
}

#[cfg(test)]
#[path = "accounts_model_tests.rs"]
mod tests;
