//! The ACCOUNTS block's model: what it draws of a real daemon's report and
//! of one with every kind, what a percent source fills, and when it asks.

use std::collections::BTreeMap;
use std::sync::atomic::AtomicBool;
use std::time::{Duration, Instant};

use synaps_client::AuthStateError;
use synaps_client::auth_state::AuthStateReport;
use synaps_client::protocol::{DaemonFrame, decode_frame};

use super::*;

const AVANTE: &str = include_str!("../../synaps-client/tests/fixtures/auth_state_avante.json");
const FULL: &str = include_str!("../../synaps-client/tests/fixtures/auth_state_full.json");

fn report(line: &str) -> (AuthStateReport, usize) {
    match decode_frame(line.trim()).unwrap() {
        DaemonFrame::AuthState { report, rejected } => (*report, rejected),
        other => panic!("{other:?}"),
    }
}

fn table(line: &str) -> Table {
    let (r, rejected) = report(line);
    Table::build(&r, rejected, &BTreeMap::new(), false, None)
}

fn texts(cells: &[Cell]) -> Vec<&str> {
    cells.iter().map(|c| c.text.as_str()).collect()
}

/// Windows with no time.
fn windows(windows: Vec<Window>) -> Reading {
    Reading::Windows { observed_at_ms: None, windows }
}

fn win5h(used: f64) -> Window {
    Window { label: "5h".into(), used_percent: Some(used), limit_reached: None, unknown: None }
}

/// A read of these readings, from nowhere said.
fn read(readings: Vec<(AccountKey, Reading)>) -> SourceRead {
    SourceRead { readings, ..Default::default() }
}

/// avante's daemon, as it answered: each account with its token, cooldown
/// and last read, as of the report; the last pick per model; LEFT unknown
/// for every account, and why.
#[test]
fn a_real_daemons_report_draws_each_account_and_pick() {
    let t = table(AVANTE);
    let who: Vec<(&str, &str)> = t.rows.iter().map(|r| (r.provider.as_str(), r.label.as_str())).collect();
    assert_eq!(who, [("anthropic", "default"), ("anthropic", "work"), ("openai-codex", "default")]);
    assert_eq!(
        t.rows.iter().map(|r| r.token.text.as_str()).collect::<Vec<_>>(),
        ["expires in 3h10m", "expires in 3h08m", "expires in 8h32m"]
    );
    assert!(t.rows.iter().all(|r| r.cooldown == Cell { text: "none".into(), tone: Tone::Dim }));
    assert_eq!(t.rows.iter().map(|r| r.read.text.as_str()).collect::<Vec<_>>(), ["ok · 3m ago", "ok · 3m ago", "not read yet"]);
    assert_eq!(t.rows[2].read.tone, Tone::Dim);
    assert!(t.rows.iter().all(|r| r.identity.is_none()), "all stable");
    assert!(t.windows.is_empty(), "no source: no window known");
    assert!(t.rows.iter().all(|r| texts(&r.left) == [NONE]), "one LEFT column, unknown for every account");
    assert!(t.left_note.as_deref().is_some_and(|n| n.contains("until a usage source is wired") && n.contains("never capacity")));
    let picks: Vec<(&str, &str, &str)> = t.picks.iter().map(|p| (p.model.as_str(), p.what.text.as_str(), p.age.as_str())).collect();
    assert_eq!(
        picks,
        [("claude-opus-5-5", "work", "3m ago"), ("claude-sonnet-5-5", "work", "3m ago"), ("claude-fable-5-2", "work", "15m ago")]
    );
    assert!(t.notes.is_empty(), "live, active, this schema, every row: {:?}", t.notes);
}

/// Every kind the CLI prints, said in the block's words: a whole-account
/// cooldown and a model's, a failed read with its status and Retry-After
/// and the last good one, a held refresh, a rotating identity, failed and
/// unvended picks, a pick for any model.
#[test]
fn every_kind_reads_as_the_cli_says() {
    let t = table(FULL);
    let (c5, c6) = (&t.rows[0], &t.rows[1]);
    assert_eq!(c5.token, Cell { text: "expires in 3h00m".into(), tone: Tone::Plain });
    assert_eq!(c5.cooldown, Cell { text: "41m left (anthropic_quota_exhausted)".into(), tone: Tone::Warn });
    assert_eq!(c5.read, Cell { text: "usage_rate_limited 429, retry 120s · 12s ago (last ok 6m ago)".into(), tone: Tone::Err });
    assert_eq!(c6.identity, Some("rotating"));
    assert_eq!(c6.token, Cell { text: "refresh held: refresh_rejected 400".into(), tone: Tone::Err });
    assert_eq!(c6.cooldown, Cell { text: "claude-fable-5 2h00m left".into(), tone: Tone::Warn });
    assert_eq!(c6.read.text, "not read yet");
    assert_eq!(t.rows[2].cooldown.text, "1h00m left (anthropic_quota_exhausted); claude-fable-5 2h00m left");
    let picks: Vec<(&str, &str, Tone)> = t.picks.iter().map(|p| (p.model.as_str(), p.what.text.as_str(), p.what.tone)).collect();
    assert_eq!(
        picks,
        [
            ("claude-opus-4-1", "none: usage_read_failed (claude5 usage_rate_limited)", Tone::Err),
            ("claude-x", "none: all_cooling_down (a cooling_down)", Tone::Err),
            ("any model", "default, token not vended: refresh_transient 503, retry 30s", Tone::Err),
        ]
    );
}

/// What is left of a window: unknown stays unknown (no percent, not a
/// number); a window the provider says is used up has nothing left; the
/// rest is clamped to 0..=100.
#[test]
fn unknown_is_never_capacity() {
    let w =
        |used: Option<f64>, reached: Option<bool>| Window { label: "5h".into(), used_percent: used, limit_reached: reached, unknown: None };
    assert_eq!(w(None, None).left(), None);
    assert_eq!(w(Some(f64::NAN), None).left(), None);
    assert_eq!(w(None, Some(false)).left(), None, "not used up is not a percent");
    assert_eq!(w(None, Some(true)).left(), Some(0.));
    assert_eq!(w(Some(12.), Some(true)).left(), Some(0.));
    assert_eq!(w(Some(12.), None).left(), Some(88.));
    assert_eq!(w(Some(112.), None).left(), Some(0.));
    assert_eq!(w(Some(-5.), None).left(), Some(100.));
}

/// A percent source's readings, as any source hands them in: a column per
/// window read, in first-seen order; a window an account has no reading of
/// is `—`, one it does not have is empty; an account the source could not
/// read, or did not, is `—` in every column.
#[test]
fn a_source_fills_a_left_column_per_window() {
    let (r, _) = report(AVANTE);
    let key = |p: &str, l: &str| AccountKey { provider: p.into(), label: l.into() };
    let win = |label: &str, used: Option<f64>| Window { label: label.into(), used_percent: used, limit_reached: None, unknown: None };
    let mut readings = BTreeMap::new();
    readings.insert(key("anthropic", "default"), windows(vec![win("5h", Some(12.)), win("7d", None), win("7d sonnet", Some(100.))]));
    readings.insert(key("anthropic", "work"), Reading::Unknown("token refused"));
    readings.insert(key("openai-codex", "default"), windows(vec![win("7d", Some(40.))]));
    let t = Table::build(&r, 0, &readings, true, None);
    assert_eq!(t.windows, ["5h", "7d", "7d sonnet"]);
    assert_eq!(texts(&t.rows[0].left), ["88 %", NONE, "0 %"]);
    assert_eq!(t.rows[0].left[2].tone, Tone::Err, "nothing left");
    assert_eq!(texts(&t.rows[1].left), ["— token refused"; 3], "unknown, and why, in every column");
    assert_eq!(texts(&t.rows[2].left), ["", "60 %", ""]);
    assert_eq!(t.left_note, None);
    // Wired, and nothing read: unknown, and the note says so.
    let t = Table::build(&r, 0, &BTreeMap::new(), true, Some(&Provenance::default()));
    assert!(t.rows.iter().all(|r| texts(&r.left) == [NONE]));
    assert!(t.left_note.as_deref().is_some_and(|n| n.starts_with("No account's usage could be read")));
    // Wired, before its first read lands.
    let t = Table::build(&r, 0, &BTreeMap::new(), true, None);
    assert!(t.left_note.as_deref().is_some_and(|n| n.starts_with("LEFT is — until the auth broker's snapshots are read")));
}

/// Usage's folded line, a login each: a cooldown first; else the tightest
/// window known and fresh (`warn` at 20 % left or under); else a dash and
/// why, its square hollow.
#[test]
fn folded_a_login_is_its_cooldown_or_its_tightest_window() {
    use crate::accounts_view::{FoldedLine, Square, folded};
    let (r, _) = report(AVANTE);
    let key = |p: &str, l: &str| AccountKey { provider: p.into(), label: l.into() };
    let win = |label: &str, used: Option<f64>| Window { label: label.into(), used_percent: used, limit_reached: None, unknown: None };
    let mut readings = BTreeMap::new();
    readings.insert(key("anthropic", "default"), windows(vec![win("5h", Some(12.)), win("7d", None), win("7d sonnet", Some(81.))]));
    readings.insert(key("anthropic", "work"), Reading::Unknown("token refused"));
    readings.insert(key("openai-codex", "default"), windows(vec![win("7d", Some(40.)), win("5h", Some(30.))]));
    let t = Table::build(&r, 0, &readings, true, None);
    let line = |square, who: &str, what: &str, tone| FoldedLine { square, who: who.into(), what: what.into(), tone };
    assert_eq!(
        folded(&t),
        [
            line(Square::Ok, "anthropic default", "19 % left of 7d sonnet", Tone::Warn),
            line(Square::Unknown, "anthropic work", "— token refused", Tone::Dim),
            line(Square::Ok, "openai-codex default", "60 % left of 7d", Tone::Plain),
        ]
    );
    // Stale: unknown, never its old figure.
    let old = BTreeMap::from([(key("anthropic", "default"), Reading::Windows { observed_at_ms: Some(0), windows: vec![win5h(10.)] })]);
    let t = Table::build(&r, 0, &old, true, None);
    assert_eq!(folded(&t)[0], line(Square::Unknown, "anthropic default", "— stale", Tone::Dim));
    // A cooldown says so, whatever is left.
    let t = table(FULL);
    let f = folded(&t);
    assert_eq!(
        f[0],
        line(
            Square::Warn,
            &format!("{} {}", t.rows[0].provider, t.rows[0].label),
            "cooling: 41m left (anthropic_quota_exhausted)",
            Tone::Warn
        )
    );
    assert!(f.iter().all(|l| l.square == Square::Warn), "{f:?}");
}

/// The plug: a source given the report reads it off the UI thread; its
/// readings land in the table, and an account that leaves the list takes
/// its reading with it.
#[test]
fn readings_land_and_follow_the_list() {
    struct Fixed;
    impl UsageSource for Fixed {
        fn read(&self, report: &AuthStateReport, _: &AtomicBool) -> SourceRead {
            read(report.accounts.iter().map(|a| (AccountKey::of(a), windows(vec![win5h(25.)]))).collect())
        }
    }
    let mut a = Accounts { source: Some(Arc::new(Fixed)), ..Default::default() };
    let (r, _) = report(AVANTE);
    let generation = a.landed(r.clone(), 0).expect("a source: read it");
    let got = a.source.as_ref().unwrap().read(&a.report.as_ref().unwrap().0, &AtomicBool::new(true));
    assert!(a.readings_landed(generation, got));
    let t = a.table.clone().unwrap();
    assert_eq!(t.windows, ["5h"]);
    assert!(t.rows.iter().all(|r| texts(&r.left) == ["75 %"]));
    let mut fewer = r;
    fewer.accounts.truncate(1);
    a.landed(fewer, 0);
    assert_eq!(a.readings.len(), 1, "the readings of accounts gone, gone");
    assert_eq!(Accounts::default().landed(report(AVANTE).0, 0), None, "no source: nothing to read");
}

/// Shady #136 (before a source is wired): a read of report A that finishes
/// after B's is dropped, not laid over B's; so is one of a report from
/// before a new connection (another daemon). Only the read of the report
/// shown lands.
#[test]
fn a_late_read_of_an_earlier_report_is_dropped() {
    struct Nothing;
    impl UsageSource for Nothing {
        fn read(&self, _: &AuthStateReport, _: &AtomicBool) -> SourceRead {
            SourceRead::default()
        }
    }
    let used = |pct: f64| {
        let key = AccountKey { provider: "anthropic".into(), label: "default".into() };
        read(vec![(key, windows(vec![win5h(pct)]))])
    };
    let left = |a: &Accounts| texts(&a.table.as_ref().unwrap().rows[0].left).concat();
    let mut a = Accounts { source: Some(Arc::new(Nothing)), ..Default::default() };
    let ga = a.landed(report(AVANTE).0, 0).unwrap();
    let gb = a.landed(report(AVANTE).0, 0).unwrap();
    assert_ne!(ga, gb, "each report its own");
    assert!(a.readings_landed(gb, used(70.)), "B's read, fast");
    assert_eq!(left(&a), "30 %");
    assert!(!a.readings_landed(ga, used(10.)), "A's read, late: dropped");
    assert_eq!(left(&a), "30 %", "B's reading stands");
    // Another daemon: the read of the report from before it is dropped.
    let gc = a.landed(report(AVANTE).0, 0).unwrap();
    a.connected();
    assert!(!a.readings_landed(gc, used(90.)), "a read from before the new connection");
    assert_eq!(left(&a), "30 %");
    let gd = a.landed(report(AVANTE).0, 0).unwrap();
    assert!(a.readings_landed(gd, used(90.)));
    assert_eq!(left(&a), "10 %");
}

/// When it asks: as the page comes on screen, not again while one is in
/// flight, and never while hidden; the reply (or its failure) frees the
/// next. An older daemon's answer takes the table away and says why.
#[test]
fn it_asks_only_while_shown_one_at_a_time() {
    let mut a = Accounts::default();
    assert!(!a.ask(), "not shown: no ask");
    assert_eq!(a.shown(false), Shown::Same);
    assert_eq!(a.shown(true), Shown::Opened);
    assert_eq!(a.shown(true), Shown::Same);
    assert!(a.ask());
    assert!(!a.ask(), "one in flight");
    a.landed(report(AVANTE).0, 0);
    assert!(a.ask(), "answered: the next");
    a.failed(&AuthStateError::Dropped);
    assert!(a.table.is_some(), "a dropped ask keeps the last table");
    assert_eq!(a.error.as_deref(), Some("Accounts: the connection dropped before the reply."));
    assert!(a.ask());
    a.failed(&AuthStateError::Refused(synaps_client::AuthRefusal::StoreUnreadable));
    assert_eq!(a.error.as_deref(), Some("Accounts: daemon refused: auth store unreadable."));
    assert!(a.table.is_some(), "a refusal keeps the last table");
    assert_eq!(a.shown(false), Shown::Hidden);
    assert!(!a.ask(), "hidden: no ask");
    assert_eq!(a.shown(true), Shown::Opened);
    assert!(a.ask());
    a.not_sent("offline");
    assert!(!a.asking && a.error.as_deref() == Some("offline"));
    assert!(a.ask());
    a.failed(&AuthStateError::DaemonPredates { daemon_version: "0.11.2".into() });
    assert!(a.table.is_none() && a.report.is_none(), "an older daemon has no accounts to show");
    assert!(a.error.as_deref().is_some_and(|e| e.contains("(0.11.2) predates account state")));
    assert_eq!(Accounts::query(), synaps_client::AuthStateQuery::default(), "every provider, nothing cleared");
    assert!(!Accounts::query().clear);
}

/// What a report says about itself: not the daemon's broker, a broker
/// that served nothing yet, another schema, rows that did not decode, no
/// accounts.
#[test]
fn a_report_says_what_it_cannot_show() {
    let (mut r, _) = report(AVANTE);
    let notes = |r: &AuthStateReport, rejected| Table::build(r, rejected, &BTreeMap::new(), false, None).notes;
    r.live = false;
    assert!(notes(&r, 0)[0].starts_with("Not the running daemon's broker"));
    r.live = true;
    r.broker_active = false;
    assert!(notes(&r, 0)[0].starts_with("The daemon's broker has served no request yet"));
    r.broker_active = true;
    r.schema_version = 2;
    assert_eq!(
        notes(&r, 2),
        ["The daemon's report is version 2; this build reads version 1.", "2 rows of the report did not decode (not shown)."]
    );
    r.schema_version = 1;
    r.accounts.clear();
    assert_eq!(notes(&r, 0), ["No stored accounts."]);
}

#[test]
fn spans_read_as_the_cli_writes_them() {
    assert_eq!([span(12_000), span(360_000), span(11_580_000), span(187_200_000)], ["12s", "6m", "3h13m", "2d04h"]);
}

/// A snapshot older than ten minutes as of the report is unknown, and so
/// is one more than two minutes ahead of it (another host's clock); a
/// window the source could not read says why.
#[test]
fn a_stale_snapshot_is_unknown_and_says_so() {
    let (r, _) = report(AVANTE);
    let now = r.generated_at_ms;
    let key = AccountKey { provider: "anthropic".into(), label: "default".into() };
    let left = |at: u64| {
        let readings = BTreeMap::from([(key.clone(), Reading::Windows { observed_at_ms: Some(at), windows: vec![win5h(40.)] })]);
        texts(&Table::build(&r, 0, &readings, true, None).rows[0].left).concat()
    };
    let m = 60_000;
    assert_eq!(left(now - 9 * m), "60 %");
    assert_eq!(left(now - 10 * m), "60 %", "ten minutes: still fresh");
    assert_eq!(left(now - 10 * m - 1), "— stale");
    assert_eq!(left(now - 3 * 60 * m), "— stale");
    assert_eq!(left(now + m), "60 %", "a minute ahead: a clock's skew");
    assert_eq!(left(now + 2 * m + 1), "— stale");
    assert!(stale(now, 0) && !stale(now, now));
    // A window with no percent says why; one used up is 0 whatever.
    let not_given = Window { label: "5h".into(), used_percent: None, limit_reached: None, unknown: Some("not given") };
    let used_up = Window { label: "7d".into(), used_percent: None, limit_reached: Some(true), unknown: Some("not given") };
    let readings = BTreeMap::from([(key, windows(vec![not_given, used_up]))]);
    let t = Table::build(&r, 0, &readings, true, None);
    assert_eq!(texts(&t.rows[0].left), ["— not given", "0 %"]);
    assert_eq!(texts(&t.rows[1].left), [NONE, NONE], "no reading: unknown, no reason to give");
}

/// What the source said: where it read (a host and how it was found),
/// why it read nothing, the providers with no quota, how many have no
/// credential.
#[test]
fn the_source_says_where_it_read_and_why_not() {
    let (r, _) = report(AVANTE);
    let notes = |p: &Provenance| Table::build(&r, 0, &BTreeMap::new(), true, Some(p)).notes;
    let ok = Provenance {
        from: Some("192.168.1.187:8181 (the synaps config)".into()),
        failed: None,
        keys: Some(vec![KeyRow { name: "Groq".into(), kind: "API key" }, KeyRow { name: "Local endpoint".into(), kind: "local endpoint" }]),
        unconfigured: 19,
    };
    assert_eq!(
        notes(&ok),
        [
            "Usage windows from the auth broker at 192.168.1.187:8181 (the synaps config).",
            "19 more providers at the broker have no credential (not shown)."
        ]
    );
    assert_eq!(Table::build(&r, 0, &BTreeMap::new(), true, Some(&ok)).keys, ok.keys.clone().unwrap());
    let refused = Provenance { failed: Some("the broker refused the machine token (HTTP 401)".into()), keys: None, unconfigured: 0, ..ok };
    assert_eq!(
        notes(&refused),
        ["Usage windows: the auth broker at 192.168.1.187:8181 (the synaps config): the broker refused the machine token (HTTP 401)."]
    );
    assert!(Table::build(&r, 0, &BTreeMap::new(), true, Some(&refused)).keys.is_empty());
    let none = Provenance { from: None, failed: Some("no auth broker found".into()), ..Default::default() };
    assert_eq!(notes(&none), ["Usage windows: no auth broker found."]);
}

/// When the source reads: as the page comes on screen, then on the report
/// that lands each five minutes (within half a minute's poll), one at a
/// time, never while hidden. A read dropped (a later report, a new
/// connection, the page gone) is made again on the next report.
#[test]
fn the_source_reads_as_the_page_comes_and_every_five_minutes() {
    let t0 = Instant::now();
    let at = |s: u64| t0 + Duration::from_secs(s);
    let mut a = Accounts::default();
    a.shown(true);
    assert!(!a.read_due(at(0)), "no source: nothing to read");
    a.source = Some(Arc::new(Nothing));
    a.shown(false);
    assert!(!a.read_due(at(0)), "hidden: no read");
    a.shown(true);
    assert!(a.live.load(std::sync::atomic::Ordering::Relaxed));
    let g = a.landed(report(AVANTE).0, 0).unwrap();
    assert!(a.read_due(at(0)), "as it comes");
    assert!(!a.read_due(at(1)), "one at a time");
    assert!(a.readings_landed(g, SourceRead::default()));
    for s in [60, 120, 180, 240, 269] {
        assert!(!a.read_due(at(s)), "{s} s: not yet");
    }
    assert!(a.read_due(at(270)), "the report within half a poll of five minutes");
    a.landed(report(AVANTE).0, 0).unwrap();
    // A later report lands while it reads: the read is dropped, and the
    // next report reads again.
    let late = a.generation - 1;
    assert!(!a.readings_landed(late, SourceRead::default()));
    assert!(a.read_due(at(330)), "dropped: read again at once");
    // The page goes while it reads: cut short, nothing lands; hidden, no
    // read; back, it reads at once.
    a.shown(false);
    assert!(!a.live.load(std::sync::atomic::Ordering::Relaxed), "a read in flight sees the page go");
    assert!(!a.readings_landed(a.generation, SourceRead { cancelled: true, ..Default::default() }));
    assert!(!a.read_due(at(1000)), "hidden");
    a.shown(true);
    assert!(a.read_due(at(1001)), "back: at once");
    // A read that landed, the page gone and back within the five minutes:
    // read at once all the same.
    assert!(a.readings_landed(a.generation, SourceRead::default()));
    a.shown(false);
    a.shown(true);
    assert!(a.read_due(at(1020)), "opened again after a read: at once");
    // A slow read: past the five minutes, still one at a time.
    assert!(!a.read_due(at(1400)), "a read in flight: no second");
    assert!(a.readings_landed(a.generation, SourceRead::default()));
    assert!(a.read_due(at(1400)), "landed: the next");
    assert_eq!(a.reads, 6);
}

/// Shady #139 P3: a read under way when the page goes lands nothing,
/// whether the page is still hidden as it lands or already back (hidden
/// and shown again: an old read is not revived). Back on screen, the next
/// report is read at once, one read at a time.
#[test]
fn a_read_from_before_a_hide_never_lands() {
    let t0 = Instant::now();
    let at = |s: u64| t0 + Duration::from_secs(s);
    let read = || SourceRead {
        provenance: Provenance { from: Some("192.0.2.1:8181 (the synaps config)".into()), keys: Some(Vec::new()), ..Default::default() },
        readings: Vec::new(),
        cancelled: false,
    };
    let mut a = Accounts { source: Some(Arc::new(Nothing)), ..Default::default() };
    a.shown(true);
    let g = a.landed(report(AVANTE).0, 0).unwrap();
    assert!(a.read_due(at(0)));
    // Hidden as it lands.
    a.shown(false);
    assert!(!a.readings_landed(g, read()), "hidden: dropped");
    assert!(a.provenance.is_none(), "nothing of it kept");
    a.shown(true);
    let g = a.landed(report(AVANTE).0, 0).unwrap();
    assert!(a.read_due(at(1)), "back: read at once");
    // Hidden and shown again before it lands, no report between.
    a.shown(false);
    a.shown(true);
    assert!(!a.read_due(at(2)), "one at a time: the old read is still under way");
    assert!(!a.readings_landed(g, read()), "hidden and back: the old read is not revived");
    assert!(a.provenance.is_none());
    assert!(a.read_due(at(3)), "landed (dropped): the next is read at once");
    let g = a.generation;
    assert!(a.readings_landed(g, read()), "a read of this showing lands");
    assert!(a.provenance.is_some());
}

struct Nothing;

impl UsageSource for Nothing {
    fn read(&self, _: &AuthStateReport, _: &AtomicBool) -> SourceRead {
        SourceRead::default()
    }
}
