//! The band's model with the clock injected (`accounts-overhaul/NOTES.md`,
//! take 4b): the words of a countdown and a clock, the pace and its
//! thresholds, every honest state, tightest first, what folds to a line,
//! the header's count, and the resets strip with its labels placed.

use std::collections::BTreeMap;

use synaps_client::broker::{Severity, WindowScope};

use super::*;
use crate::accounts::{Tone, Window};
use crate::accounts_fixtures::{Broker, EST, NOW0, Set, table, table_at};

fn w(label: &str, used: Option<f64>, reset: Option<u64>, dur: Option<u64>) -> Window {
    Window {
        label: label.into(),
        used_percent: used,
        limit_reached: None,
        unknown: used.is_none().then_some("not given"),
        reset_at_ms: reset,
        duration_secs: dur.map(|d| d / 1000),
        scope: WindowScope::Account,
        severity: None,
    }
}

/// A 5h window `used` % used that resets `left_ms` from [`NOW0`], read now.
fn five(used: f64, left_ms: u64) -> Win {
    Win::of(&w("5h", Some(used), Some(NOW0 + left_ms), Some(5 * HOUR)), NOW0, NOW0, EST)
}

#[test]
fn countdowns_are_to_the_minute() {
    let c = |ms| countdown(ms);
    assert_eq!(
        [c(0), c(59_999), c(MIN), c(47 * MIN + 59_999), c(2 * HOUR + 14 * MIN), c(3 * DAY + 8 * HOUR + 59 * MIN), c(DAY)],
        ["under 1m", "under 1m", "1m", "47m", "2h 14m", "3d 08h", "1d 00h"]
    );
    assert_eq!(ago(NOW0, NOW0 - 38_000), "38s ago", "a read's age keeps its seconds (as of the report)");
    assert_eq!(ago(NOW0, NOW0 - 85 * MIN), "1h 25m ago");
    assert_eq!(ago(NOW0, NOW0 + 3_000), "in under 1m", "a clock that went back");
}

#[test]
fn the_clock_is_local_and_dated_a_week_out() {
    assert_eq!(clock(NOW0, NOW0, EST), "Fri 11:37");
    assert_eq!(clock(NOW0, NOW0 + 2 * HOUR + 14 * MIN, EST), "Fri 13:51");
    assert_eq!(clock(NOW0, NOW0 + 3 * DAY + 8 * HOUR + 23 * MIN, EST), "Mon 20:00");
    assert_eq!(clock(NOW0, NOW0 + 6 * DAY + 12 * HOUR - 1, EST), "Thu 23:36", "under six and a half days: its weekday");
    assert_eq!(clock(NOW0, NOW0 + 6 * DAY + 12 * HOUR, EST), "Dec 10 23:37", "six and a half: its date");
    assert_eq!(clock(NOW0, NOW0, Zone::Fixed(0)), "Fri 16:37", "another zone, another clock");
    assert_eq!([pct(0.), pct(0.4), pct(1.), pct(58.5), pct(100.)], ["0", "<1", "1", "59", "100"]);
}

/// Used over elapsed, as of the read: under 85 % of the time elapsed is
/// UNDER, 85 to 100 % ON, over it RUNS OUT (with when, and how long before
/// the reset); under 5 % of the window elapsed, no pace yet.
#[test]
fn the_pace_and_its_thresholds() {
    let (dur, reset) = (5 * HOUR, NOW0 + 2 * HOUR + 30 * MIN);
    // Half the window gone.
    let p = |used: f64| pace(Some(used), false, Some(reset), Some(dur), NOW0, NOW0);
    assert_eq!(p(42.5), Pace::Under { end_left: 15. }, "85 % of the time: still under");
    assert!(matches!(p(42.6), Pace::On { .. }), "just over 85 %: on");
    assert_eq!(p(50.), Pace::On { end_left: 0. }, "exactly the time: on, nothing left at the reset");
    match p(60.) {
        Pace::Out { at_ms, x, before_ms } => {
            // 60 % in 2h 30m: 100 % at 4h 10m into the window.
            assert_eq!(at_ms, reset - dur + 4 * HOUR + 10 * MIN);
            assert!((x - 250. / 300.).abs() < 1e-4, "{x}");
            assert_eq!(before_ms, 50 * MIN);
        }
        other => panic!("60 % at half time runs out: {other:?}"),
    }
    assert_eq!(p(10.), Pace::Under { end_left: 80. });
    assert_eq!(p(0.), Pace::Untouched);
    assert_eq!(p(100.), Pace::Limit);
    assert_eq!(pace(Some(30.), true, Some(reset), Some(dur), NOW0, NOW0), Pace::Limit, "the provider says so");
    // Under 5 % of the window gone: too early (15 of 300 minutes).
    let early = NOW0 + dur - 14 * MIN - 59_000;
    assert_eq!(pace(Some(3.), false, Some(early), Some(dur), NOW0, NOW0), Pace::Early);
    let begun = NOW0 + dur - 15 * MIN;
    assert!(matches!(pace(Some(3.), false, Some(begun), Some(dur), NOW0, NOW0), Pace::Under { .. }), "5 %: a pace");
    // As of the read, not of now: read an hour before, at half time then.
    let then = pace(Some(50.), false, Some(reset - HOUR), Some(dur), NOW0, NOW0 - HOUR);
    assert_eq!(then, Pace::On { end_left: 0. }, "the read's elapsed, not now's");
    // A dry instant already past: never a forecast into the past.
    let past = pace(Some(90.), false, Some(reset), Some(dur), NOW0 + 30 * MIN, NOW0 - 2 * HOUR);
    assert_eq!(past, Pace::None(Some("not read since it would have run out")));
    // What it cannot say.
    assert_eq!(pace(None, false, Some(reset), Some(dur), NOW0, NOW0), Pace::None(None), "unknown: no pace");
    assert_eq!(pace(Some(10.), false, None, Some(dur), NOW0, NOW0), Pace::None(Some("reset not given")));
    assert_eq!(pace(Some(10.), false, Some(reset), None, NOW0, NOW0), Pace::None(Some("window length not given")));
    assert_eq!(pace(Some(10.), false, Some(NOW0), Some(dur), NOW0, NOW0), Pace::Due, "its reset is now: due");
}

#[test]
fn the_pace_in_words() {
    let words = |p: &Pace| {
        let w = pace_words(p, NOW0, EST);
        (w.key, w.what, w.tone)
    };
    let out = Pace::Out { at_ms: NOW0 + 49 * MIN, x: 0.75, before_ms: 72 * MIN };
    assert_eq!(words(&out), ("RUNS OUT", "≈ Fri 12:26 · 1h 12m too soon".into(), Tone::Warn), "a forecast warns; never red");
    assert_eq!(words(&Pace::On { end_left: 8.2 }), ("ON PACE", "≈ 8% left at reset".into(), Tone::Plain));
    assert_eq!(words(&Pace::Under { end_left: 31. }), ("UNDER PACE", "≈ 31% left at reset".into(), Tone::Plain));
    assert_eq!(words(&Pace::Limit), ("AT ITS LIMIT", String::new(), Tone::Err));
    assert_eq!(words(&Pace::Early), ("JUST BEGAN", "too early for a pace".into(), Tone::Dim));
    assert_eq!(words(&Pace::Untouched), ("UNTOUCHED", String::new(), Tone::Dim));
    assert_eq!(words(&Pace::Due), ("RESET DUE", "as last read".into(), Tone::Dim));
    assert_eq!(words(&Pace::None(Some("window length not given"))), ("", "no pace: window length not given".into(), Tone::Dim));
}

/// A window's three answers: what is left, when it resets (the countdown
/// and the local clock), and its time (elapsed, its parts).
#[test]
fn a_window_says_what_is_left_and_when_it_resets() {
    let x = five(41., 2 * HOUR + 14 * MIN);
    assert_eq!((x.left, x.figure.as_str(), x.tone), (Some(59.), "59", Tone::Plain));
    assert_eq!(x.resets, Resets::At { lead: "resets in 2h 14m".into(), clock: "Fri 13:51".into() });
    assert!((x.elapsed.unwrap() - 166. / 300.).abs() < 1e-4, "{:?}", x.elapsed);
    assert_eq!(x.parts, 5, "a tick an hour");
    let week = Win::of(&w("7d", Some(28.), Some(NOW0 + 2 * DAY), Some(7 * DAY)), NOW0, NOW0, EST);
    assert_eq!(week.parts, 7, "a tick a day");
    // Low, at its limit, and the provider's words.
    assert_eq!(five(80., HOUR).tone, Tone::Warn, "20 % left: low");
    assert_eq!(five(79., HOUR).tone, Tone::Plain);
    let mut c = w("7d", Some(50.), Some(NOW0 + DAY), Some(7 * DAY));
    c.severity = Some(Severity::Critical);
    assert_eq!(Win::of(&c, NOW0, NOW0, EST).tone, Tone::Err, "critical: red, whatever is left");
    c.severity = Some(Severity::Warning);
    assert_eq!(Win::of(&c, NOW0, NOW0, EST).tone, Tone::Warn);
    let mut used_up = w("5h", Some(100.), Some(NOW0 + 72 * MIN), Some(5 * HOUR));
    used_up.limit_reached = Some(true);
    let u = Win::of(&used_up, NOW0, NOW0, EST);
    assert_eq!((u.figure.as_str(), u.tone, &u.pace), ("0", Tone::Err, &Pace::Limit));
    assert_eq!(u.resets.text(), "resets in 1h 12m · Fri 12:49", "used up: when it resets, in the same words");
}

/// Unknown is `—` with why, never 0, never full: no figure, a hollow
/// track (nothing used, nothing left), no pace.
#[test]
fn unknown_is_a_dash_with_why() {
    let x = Win::of(&w("5h", None, Some(NOW0 + 91 * MIN), Some(5 * HOUR)), NOW0, NOW0, EST);
    assert_eq!((x.left, x.used, x.figure.as_str(), x.why.as_deref()), (None, None, NONE, Some("not given")));
    assert_eq!(x.pace, Pace::None(None));
    assert_eq!(x.resets, Resets::At { lead: "resets in 1h 31m".into(), clock: "Fri 13:08".into() }, "its reset is still known");
    let mut nan = w("5h", Some(f64::NAN), None, None);
    nan.unknown = None;
    assert_eq!(Win::of(&nan, NOW0, NOW0, EST).figure, NONE, "not a number: unknown");
    // No reset: said; no length: no rail, no pace.
    let none = Win::of(&w("7d", Some(64.), None, Some(7 * DAY)), NOW0, NOW0, EST);
    assert_eq!((none.resets.clone(), none.elapsed), (Resets::NotGiven, None));
    let short = Win::of(&w("7d code-review", Some(30.), Some(NOW0 + DAY), None), NOW0, NOW0, EST);
    assert_eq!((short.elapsed, short.parts, short.words.what.as_str()), (None, 0, "no pace: window length not given"));
}

/// A window whose reset has passed with no read since: due, never rolled
/// forward. Its figure is as last read and dim, no now tick, no pace.
#[test]
fn a_reset_that_passed_unread_is_due() {
    let x = Win::of(&w("5h", Some(100.), Some(NOW0 - MIN), Some(5 * HOUR)), NOW0, NOW0 - 4 * MIN, EST);
    assert!(x.due);
    assert_eq!((x.figure.as_str(), x.tone, &x.resets, &x.pace), ("0", Tone::Dim, &Resets::Due, &Pace::Due));
    assert_eq!(x.words.key, "RESET DUE");
    assert!(!x.current(), "not counted as the login's tightest");
}

/// The mock's eight states at 11:37, tightest first: cooling down, then
/// by the least left, then not read, then no window.
#[test]
fn every_state_sorts_tightest_first() {
    let t = table(Set::Every);
    let who: Vec<String> = t.logins.iter().map(Login::who).collect();
    assert_eq!(
        who,
        [
            "openai-codex default",
            "anthropic work",
            "anthropic inference2",
            "openai-codex team",
            "anthropic default",
            "anthropic night",
            "anthropic lab",
            "github-copilot default"
        ]
    );
    let states: Vec<State> = t.logins.iter().map(|l| l.state).collect();
    use State::*;
    assert_eq!(states, [Cool, Ok, Ok, Ok, Ok, Unknown, Unknown, None]);
    let squares: Vec<Square> = t.logins.iter().map(|l| l.square).collect();
    use Square::{Hollow, Ok as Lit, Warn};
    assert_eq!(squares, [Warn, Lit, Lit, Lit, Lit, Hollow, Hollow, Hollow]);
    let tails: Vec<&str> = t.logins.iter().map(|l| l.tail.text.as_str()).collect();
    assert_eq!(
        tails,
        [
            "cooling down until Fri 12:49 · 1h 12m",
            "0% left of 7d fable",
            "5H runs out ≈ Fri 12:26, 1h 12m before it resets",
            "36% left of 7d",
            "59% left of 5h",
            "— stale · usage read failed 12m ago: usage_rate_limited 429, retry 120s, last ok 41m ago",
            "— token refused · refresh held: refresh_rejected 401, sign in again: synaps login",
            "no window reported"
        ]
    );
    // The order of windows across: the account's by length, then a model's.
    assert_eq!(t.columns, ["5h", "7d", "7d fable", "7d code-review"]);
    let first = &t.logins[0];
    assert_eq!(first.wins.iter().map(|w| w.label.as_str()).collect::<Vec<_>>(), ["5h", "7d"]);
    assert_eq!(first.lines[0].text, "cooling down until Fri 12:49");
    assert_eq!(first.lines[0].more, "1h 12m left · codex_quota_exhausted");
    let work = &t.logins[1];
    assert_eq!((work.lines[0].text.as_str(), work.lines[0].more.as_str()), ("fable is cooling down until Fri 12:24", "47m left"));
    let meta: Vec<&str> = work.meta.iter().map(|c| c.text.as_str()).collect();
    assert_eq!(meta, ["team", "read 41s ago", "token 1h 02m"]);
    // A login at the limit of a whole-account window that is not cooling down.
    let mut r = crate::accounts_fixtures::report(Set::Every);
    r.accounts.iter_mut().for_each(|a| a.cooldown = Option::None);
    let read = crate::accounts_fixtures::read_at(Set::Every, Broker::Up, 0);
    let readings: BTreeMap<_, _> = read.readings.into_iter().collect();
    let t = crate::accounts::Table::build_in(&r, 0, &readings, true, Some(&read.provenance), EST);
    assert_eq!((t.logins[0].who(), t.logins[0].state), ("openai-codex default".into(), State::Limit));
}

/// The honest states: stale shows none of its old figures, a refused
/// token and the broker down say why, and none of them is ever 0 or full.
#[test]
fn honest_states_never_show_capacity() {
    let t = table(Set::Every);
    let night = t.logins.iter().find(|l| l.who() == "anthropic night").unwrap();
    assert_eq!(night.why.as_deref(), Some("stale"));
    assert_eq!(night.wins.iter().map(|w| (w.label.as_str(), w.figure.as_str())).collect::<Vec<_>>(), [("5h", NONE), ("7d", NONE)]);
    assert!(night.wins.iter().all(|w| w.used.is_none() && w.reset_ms.is_none()));
    assert!(night.wins.iter().all(|w| w.resets.text() == "reset unknown · stale"), "not its stale reset, and not a blank");
    assert!(!night.drawable, "a line, never in full");
    let lab = t.logins.iter().find(|l| l.who() == "anthropic lab").unwrap();
    assert_eq!((lab.why.as_deref(), lab.wins.len()), (Some("token refused"), 0));
    assert_eq!(lab.lines.iter().map(|l| l.text.as_str()).collect::<Vec<_>>(), ["refresh held: refresh_rejected 401"]);
    assert_eq!(lab.identity, Some("rotating"));
    // Down: every login a line with `— offline`, the header says so.
    let t = table_at(Set::Every, Broker::Down, 0);
    assert!(t.down);
    assert!(t.logins.iter().all(|l| l.why.as_deref() == Some("offline") && l.wins.iter().all(|w| w.figure == NONE)));
    assert!(t.strip.is_empty(), "no strip with the broker down");
    assert!(!t.keys_read && t.keys.is_empty(), "its keys not read: not none");
    assert!(t.logins.iter().all(|l| l.credits.is_none()), "offline: no credits");
    let up = table_at(Set::Every, Broker::Up, 0);
    let with: Vec<(String, Option<&str>)> =
        up.logins.iter().filter(|l| l.credits.is_some()).map(|l| (l.who(), l.credits.as_deref())).collect();
    assert_eq!(with, [("openai-codex default".to_string(), Some("credits 51,380 · banked resets 2"))]);
    assert!(table_at(Set::Every, Broker::Up, 0).keys_read);
    assert_eq!(t.tally, [Tally { n: Option::None, text: "BROKER NOT ANSWERING", tone: Tone::Err }]);
    assert_eq!(t.source[0].tone, Tone::Err);
    assert!(t.source[0].text.contains("connection refused"));
    // Across every state and clock, a figure is a percent read or a dash.
    for step in [0, 33 * MIN, 73 * MIN, 4 * HOUR, 8 * HOUR] {
        for broker in [Broker::Up, Broker::Down] {
            for l in table_at(Set::Every, broker, step).logins {
                for w in &l.wins {
                    match w.left {
                        Some(x) => assert_eq!(w.figure, pct(x)),
                        Option::None => assert_eq!((w.figure.as_str(), w.used), (NONE, Option::None), "{} {}", l.who(), w.label),
                    }
                }
            }
        }
    }
}

/// Up to four logins all in full; over four, only those with something to
/// say (a cooldown, a window in warn or err, one on course to run out). By
/// hand or OPEN ALL, the rest too; one with nothing to draw stays a line.
#[test]
fn over_four_logins_the_quiet_fold_to_lines() {
    let t = table(Set::Every);
    let who = |ix: &[usize]| ix.iter().map(|&i| t.logins[i].who()).collect::<Vec<_>>();
    let (full, lines) = split(&t.logins, &BTreeMap::new(), false);
    assert_eq!(who(&full), ["openai-codex default", "anthropic work", "anthropic inference2"]);
    assert_eq!(who(&lines), ["openai-codex team", "anthropic default", "anthropic night", "anthropic lab", "github-copilot default"]);
    let (full, lines) = split(&t.logins, &BTreeMap::new(), true);
    assert_eq!(full.len(), 5, "OPEN ALL: every login with windows");
    assert_eq!(who(&lines), ["anthropic night", "anthropic lab", "github-copilot default"]);
    let mut by = BTreeMap::new();
    by.insert(t.logins[4].key.clone(), true);
    by.insert(t.logins[0].key.clone(), false);
    by.insert(t.logins[6].key.clone(), true);
    let (full, _) = split(&t.logins, &by, false);
    assert_eq!(who(&full), ["anthropic work", "anthropic inference2", "anthropic default"], "by hand; lab has nothing to open");
    let a = table(Set::Avante);
    assert_eq!(split(&a.logins, &BTreeMap::new(), false).0, [0, 1, 2], "three logins: all in full");
}

#[test]
fn the_header_counts_what_needs_attention() {
    let t = table(Set::Every);
    let said: Vec<(Option<usize>, &str, Tone)> = t.tally.iter().map(|x| (x.n, x.text, x.tone)).collect();
    assert_eq!(
        said,
        [(Some(1), "COOLING DOWN", Tone::Warn), (Some(1), "ON COURSE TO RUN OUT", Tone::Warn), (Some(2), "NOT READ", Tone::Dim)]
    );
    let a = table(Set::Avante);
    let said: Vec<(Option<usize>, &str)> = a.tally.iter().map(|x| (x.n, x.text)).collect();
    assert_eq!(said, [(Some(1), "ON COURSE TO RUN OUT")], "inference2's 7d runs out");
}

/// The strip at 11:37: each login's resets from now, one mark a login and
/// a reset, named, toned, in the order they come.
#[test]
fn the_strip_lays_each_reset_from_now() {
    let t = table(Set::Every);
    assert_eq!(t.strip.len(), 2);
    let marks = |r: &Row| r.marks.iter().map(|m| (m.text.clone(), m.tone)).collect::<Vec<_>>();
    let h = &t.strip[0];
    assert_eq!(
        (h.span, h.title, h.first.as_str(), h.of.as_deref(), h.now.as_str()),
        (Span::Hours, "RESETS · NEXT 5 H", "first in 1h 12m", Some("5 of 8 logins"), "11:37")
    );
    use MarkTone::*;
    assert_eq!(
        marks(h),
        [
            ("openai-codex default · back".into(), Err),
            ("team".into(), Lit),
            ("inference2".into(), Warn),
            ("anthropic default".into(), Lit),
            ("work".into(), Lit)
        ]
    );
    assert!((h.marks[0].x - 72. / 300.).abs() < 1e-4);
    assert_eq!(h.marks[2].aria, "anthropic inference2: 5h resets in 2h 02m, Fri 13:39");
    assert_eq!(h.marks[0].aria, "openai-codex default: 5h back in 1h 12m, Fri 12:49");
    let labels: Vec<(f32, Option<&str>)> = h.ticks.iter().map(|k| ((k.x * 300.).round(), k.label.as_deref())).collect();
    assert_eq!(labels, [(23., Option::None), (83., Some("13:00")), (143., Some("14:00")), (203., Some("15:00")), (263., Some("16:00"))]);
    let wk = &t.strip[1];
    assert_eq!((wk.first.as_str(), wk.of.as_deref()), ("first in 1d 02h", Some("5 of 8 logins")));
    assert_eq!(
        marks(wk),
        [
            ("team 7d code-review".into(), Lit),
            ("anthropic default".into(), Lit),
            ("inference2".into(), Warn),
            ("work · 7d fable back".into(), Err),
            ("openai-codex default".into(), Lit)
        ]
    );
    let days: Vec<&str> = wk.ticks.iter().filter_map(|k| k.label.as_deref()).collect();
    assert_eq!(days, ["SUN 6", "MON 7", "TUE 8", "WED 9", "THU 10", "FRI 11"]);
    // Avante: one clock (THE WEEK), every login on it.
    let a = table(Set::Avante);
    assert_eq!(a.strip.len(), 1);
    assert_eq!((a.strip[0].span, a.strip[0].of.as_deref()), (Span::Week, Option::None));
    assert_eq!(
        marks(&a.strip[0]).iter().map(|m| m.0.as_str()).collect::<Vec<_>>(),
        ["anthropic default", "inference2", "openai-codex default"]
    );
}

/// 73 minutes on: codex's 5h reset has passed and no read has landed since
/// (the last was at 12:47): a hollow mark at the NOW edge, `· due`; its
/// window dim, not counted as its tightest.
#[test]
fn a_reset_due_is_hollow_at_now() {
    let t = table_at(Set::Every, Broker::Up, 73 * MIN);
    let codex = t.logins.iter().find(|l| l.who() == "openai-codex default").unwrap();
    assert!(codex.wins[0].due);
    assert_eq!(codex.wins[0].resets, Resets::Due);
    let h = &t.strip[0];
    let m = h.marks.iter().find(|m| m.text.starts_with("openai-codex default")).unwrap();
    assert_eq!((m.text.as_str(), m.tone, m.x), ("openai-codex default · due", MarkTone::Hollow, 0.));
    assert_eq!(m.aria, "openai-codex default: 5h reset due, not read since");
    assert_eq!(h.first, "first in 18m", "the first still to come");
}

/// Minute-granular: a clock that moved under a minute builds the same
/// band; a minute moves only what counts down.
#[test]
fn the_band_moves_only_by_the_minute() {
    let a = table_at(Set::Every, Broker::Up, 1_000);
    let b = table_at(Set::Every, Broker::Up, 59_000);
    let words = |t: &crate::accounts::Table| -> Vec<String> {
        t.logins
            .iter()
            .flat_map(|l| l.wins.iter().map(|w| format!("{:?}", w.resets)))
            .chain(t.strip.iter().map(|r| r.first.clone()))
            .collect()
    };
    assert_eq!(words(&a), words(&b), "the same minute: the same words");
    let c = table_at(Set::Every, Broker::Up, 61_000);
    assert_ne!(words(&a), words(&c));
}

/// The labels placed: none crosses another label or stem on its level,
/// each inside the clock, the same each time.
#[test]
fn the_labels_settle_without_crossing() {
    for (set, step, w) in [(Set::Every, 0, 1048.), (Set::Every, 8 * HOUR, 844.), (Set::Every, 0, 728.), (Set::Avante, 0, 1048.)] {
        let t = table_at(set, Broker::Up, step);
        for r in &t.strip {
            let (places, levels) = settle(&r.marks, w);
            assert!((1..=LEVELS).contains(&levels));
            assert_eq!(places, settle(&r.marks, w).0, "the same each time");
            let mut spans: Vec<(u8, f32, f32)> = Vec::new();
            for (m, p) in r.marks.iter().zip(&places) {
                let Some(p) = p else { continue };
                let (x, lw) = (m.x * w, m.text.chars().count() as f32 * LABEL_ADVANCE + LABEL_PAD);
                let (a, b) = if p.flip { (x - lw, x + 3.) } else { (x - 3., x + lw) };
                assert!(a >= -3. && b <= w + 3., "{}: inside the clock: {a}..{b} of {w}", m.text);
                for &(l, c, d) in &spans {
                    assert!(!(l == p.level && a < d && b > c), "{} crosses a label at {c}..{d}", m.text);
                }
                spans.push((p.level, a, b));
            }
            if step == 0 {
                assert!(places.iter().all(Option::is_some), "{set:?} at {w}: every mark labelled");
            }
        }
    }
    // Eight resets in one hour on a narrow clock: some bare, never a crossing.
    let crowd: Vec<Mark> = (0..8)
        .map(|i| Mark {
            login: i,
            x: 0.1 + i as f32 * 0.03,
            at_ms: NOW0 + i as u64 * MIN,
            tone: MarkTone::Lit,
            text: format!("anthropic login-{i}"),
            aria: String::new(),
        })
        .collect();
    let (places, levels) = settle(&crowd, 400.);
    assert_eq!(levels, LEVELS, "three levels deep");
    assert!(places.iter().any(Option::is_none), "some go bare");
}

/// Haseeb: every window of every login says when it resets in its own
/// row (healthy, in use or used up), not only on the strip, never blank:
/// `resets in 2h 14m · Fri 13:51`; none given, `reset not given`.
#[test]
fn every_window_says_when_it_resets() {
    let t = table(Set::Every);
    let default = t.logins.iter().find(|l| l.who() == "anthropic default").unwrap();
    assert_eq!(default.state, State::Ok, "healthy, not used up");
    let said: Vec<(&str, String)> = default.wins.iter().map(|w| (w.label.as_str(), w.resets.text())).collect();
    assert_eq!(
        said,
        [
            ("5h", "resets in 2h 14m · Fri 13:51".to_string()),
            ("7d", "resets in 2d 13h · Mon 00:59".to_string()),
            ("7d fable", "resets in 2d 13h · Mon 00:59".to_string())
        ]
    );
    let team = t.logins.iter().find(|l| l.who() == "openai-codex team").unwrap();
    let said: Vec<String> = team.wins.iter().map(|w| w.resets.text()).collect();
    assert_eq!(
        said,
        ["resets in 1h 31m · Fri 13:08", "reset not given", "resets in 1d 02h · Sat 13:47"],
        "a percent not read still resets"
    );
    let codex = &t.logins[0];
    assert_eq!(codex.wins[0].resets.text(), "resets in 1h 12m · Fri 12:49", "used up: the same words");
    // The active account on avante (every pick's), healthy.
    let a = table(Set::Avante);
    let active = a.logins.iter().find(|l| l.who() == "anthropic default").unwrap();
    assert!(active.wins.iter().all(|w| w.resets.text() == "resets in 2d 13h · Mon 00:59"), "{:?}", active.wins);
    // Never blank, for any login, at any clock, the broker up or down.
    for set in [Set::Every, Set::Avante] {
        for broker in [Broker::Up, Broker::Down] {
            for step in [0, 33 * MIN, 73 * MIN, 4 * HOUR, 8 * HOUR] {
                for l in table_at(set, broker, step).logins {
                    for w in &l.wins {
                        let text = w.resets.text();
                        assert!(text.starts_with("reset"), "{} {}: {text:?}", l.who(), w.label);
                        if w.why.as_deref() != Some("stale") && w.reset_ms.is_some() && !w.due {
                            assert!(text.starts_with("resets in "), "{} {}: {text}", l.who(), w.label);
                        }
                    }
                }
            }
        }
    }
}
