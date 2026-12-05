//! The ACCOUNTS block's model: what it draws of a real daemon's report and
//! of one with every kind, what a percent source fills, and when it asks.

use std::collections::BTreeMap;
use std::sync::atomic::AtomicBool;
use std::time::{Duration, Instant};

use synaps_client::AuthStateError;
use synaps_client::auth_state::AuthStateReport;
use synaps_client::protocol::{DaemonFrame, decode_frame};

use synaps_client::broker::WindowScope;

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

/// Each login's figures (`—` unknown), by window.
fn figures(t: &Table, i: usize) -> Vec<String> {
    t.logins[i].wins.iter().map(|w| format!("{} {}", w.label, w.figure)).collect()
}

/// Windows with no time.
fn windows(windows: Vec<Window>) -> Reading {
    Reading::Windows { observed_at_ms: None, plan: None, credits: None, windows }
}

fn win(label: &str, used: Option<f64>) -> Window {
    Window {
        label: label.into(),
        used_percent: used,
        limit_reached: None,
        unknown: None,
        reset_at_ms: None,
        duration_secs: None,
        scope: WindowScope::Account,
        severity: None,
    }
}

fn win5h(used: f64) -> Window {
    win("5h", Some(used))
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
    let who: Vec<String> = t.logins.iter().map(|l| l.who()).collect();
    assert_eq!(who, ["anthropic default", "anthropic work", "openai-codex default"], "none known: the broker's order");
    let meta: Vec<Vec<&str>> = t.logins.iter().map(|l| l.meta.iter().map(|c| c.text.as_str()).collect()).collect();
    assert_eq!(meta, [vec!["read 3m ago", "token 3h 10m"], vec!["read 3m ago", "token 3h 08m"], vec!["not read yet", "token 8h 32m"]]);
    assert!(t.logins.iter().all(|l| l.lines.is_empty()), "no cooldown, no failure");
    assert!(t.logins.iter().all(|l| l.identity.is_none()), "all stable");
    assert!(t.columns.is_empty(), "no source: no window known");
    assert!(t.logins.iter().all(|l| l.why.as_deref() == Some("not read") && l.tail.text == "— not read"), "unknown for every account");
    assert!(t.strip.is_empty(), "no reset known: no strip");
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
    let (r, rejected) = report(FULL);
    let t = Table::build_in(&r, rejected, &BTreeMap::new(), false, None, crate::accounts_model::Zone::Fixed(0));
    let by = |label: &str| t.logins.iter().find(|l| l.key.label == label).unwrap();
    let lines = |l: &crate::accounts_model::Login| l.lines.iter().map(|x| (x.text.clone(), x.more.clone(), x.tone)).collect::<Vec<_>>();
    let (c5, c6) = (by("claude5"), by("claude6"));
    assert_eq!(
        c5.meta.iter().map(|c| (c.text.as_str(), c.tone)).collect::<Vec<_>>(),
        [("read failed 12s ago", Tone::Err), ("token 3h 00m", Tone::Dim)]
    );
    let until = |ms: u64| crate::accounts_model::clock(r.generated_at_ms, r.generated_at_ms + ms, crate::accounts_model::Zone::Fixed(0));
    assert_eq!(
        lines(c5),
        [
            (format!("cooling down until {}", until(41 * 60_000)), "41m left · anthropic_quota_exhausted".into(), Tone::Warn),
            ("usage read failed 12s ago: usage_rate_limited 429, retry 120s".into(), "last ok 6m ago".into(), Tone::Err),
        ]
    );
    assert_eq!((c5.state, c5.tail.tone), (crate::accounts_model::State::Unknown, Tone::Warn), "not read, and cooling: its cooldown first");
    assert_eq!(c6.identity, Some("rotating"));
    assert_eq!(
        lines(c6),
        [
            (format!("claude-fable-5 is cooling down until {}", until(2 * 3_600_000)), "2h 00m left".into(), Tone::Warn),
            ("refresh held: refresh_rejected 400".into(), "sign in again: synaps login".into(), Tone::Err),
        ]
    );
    assert_eq!(c6.meta.iter().map(|c| c.text.as_str()).collect::<Vec<_>>(), ["not read yet", "rotating"], "held: no token line");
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
    let w = |used: Option<f64>, reached: Option<bool>| Window { limit_reached: reached, ..win("5h", used) };
    assert_eq!(w(None, None).left(), None);
    assert_eq!(w(Some(f64::NAN), None).left(), None);
    assert_eq!(w(None, Some(false)).left(), None, "not used up is not a percent");
    assert_eq!(w(None, Some(true)).left(), Some(0.));
    assert_eq!(w(Some(12.), Some(true)).left(), Some(0.));
    assert_eq!(w(Some(12.), None).left(), Some(88.));
    assert_eq!(w(Some(112.), None).left(), Some(0.));
    assert_eq!(w(Some(-5.), None).left(), Some(100.));
}

/// A percent source's readings, as any source hands them in: a column
/// per window read (the account's by length, then the rest); a window an
/// account has no reading of is `—`; an account the source could not read,
/// or did not, is `—` and why, with no window.
#[test]
fn a_source_fills_a_column_per_window() {
    let (r, _) = report(AVANTE);
    let key = |p: &str, l: &str| AccountKey { provider: p.into(), label: l.into() };
    let mut readings = BTreeMap::new();
    let sonnet = Window { scope: WindowScope::Model { model: "sonnet".into() }, ..win("7d sonnet", Some(100.)) };
    let seven = Window { duration_secs: Some(604_800), ..win("7d", None) };
    let five = Window { duration_secs: Some(18_000), ..win("5h", Some(12.)) };
    readings.insert(key("anthropic", "default"), windows(vec![sonnet, seven.clone(), five]));
    readings.insert(key("anthropic", "work"), Reading::Unknown("token refused"));
    readings.insert(key("openai-codex", "default"), windows(vec![Window { used_percent: Some(40.), ..seven }]));
    let t = Table::build(&r, 0, &readings, true, None);
    assert_eq!(t.columns, ["5h", "7d", "7d sonnet"]);
    let i = |label: &str| {
        t.logins.iter().position(|l| l.key == key(label.split(' ').next().unwrap(), label.split(' ').nth(1).unwrap())).unwrap()
    };
    assert_eq!(figures(&t, i("anthropic default")), ["5h 88", "7d —", "7d sonnet 0"]);
    assert_eq!(t.logins[i("anthropic default")].wins[2].tone, Tone::Err, "nothing left");
    assert_eq!(t.logins[i("anthropic default")].wins[1].why.as_deref(), Some("not given"));
    let work = &t.logins[i("anthropic work")];
    assert_eq!((work.why.as_deref(), work.wins.len(), work.tail.text.as_str()), (Some("token refused"), 0, "— token refused"));
    assert_eq!(figures(&t, i("openai-codex default")), ["7d 60"]);
    assert_eq!(t.left_note, None);
    // Wired, and nothing read: unknown, and the note says so.
    let t = Table::build(&r, 0, &BTreeMap::new(), true, Some(&Provenance::default()));
    assert!(t.logins.iter().all(|l| l.wins.is_empty() && l.why.is_some()));
    assert!(t.left_note.as_deref().is_some_and(|n| n.starts_with("No account's usage could be read")));
    // Wired, before its first read lands.
    let t = Table::build(&r, 0, &BTreeMap::new(), true, None);
    assert!(t.left_note.as_deref().is_some_and(|n| n.starts_with("What is left is — until the auth broker's snapshots are read")));
}

/// A login folded to a line: its cooldown first; else what runs out
/// first; else its tightest window known and fresh (`warn` at 20 % left or
/// under); else a dash and why, its square hollow.
#[test]
fn folded_a_login_is_its_cooldown_or_its_tightest_window() {
    use crate::accounts_model::Square;
    let (r, _) = report(AVANTE);
    let key = |p: &str, l: &str| AccountKey { provider: p.into(), label: l.into() };
    let mut readings = BTreeMap::new();
    readings.insert(key("anthropic", "default"), windows(vec![win("5h", Some(12.)), win("7d", None), win("7d sonnet", Some(81.))]));
    readings.insert(key("anthropic", "work"), Reading::Unknown("token refused"));
    readings.insert(key("openai-codex", "default"), windows(vec![win("7d", Some(40.)), win("5h", Some(30.))]));
    let t = Table::build(&r, 0, &readings, true, None);
    let lines: Vec<(Square, String, String, Tone)> =
        t.logins.iter().map(|l| (l.square, l.who(), l.tail.text.clone(), l.tail.tone)).collect();
    assert_eq!(
        lines,
        [
            (Square::Ok, "anthropic default".into(), "19% left of 7d sonnet".into(), Tone::Warn),
            (Square::Ok, "openai-codex default".into(), "60% left of 7d".into(), Tone::Plain),
            (Square::Hollow, "anthropic work".into(), "— token refused".into(), Tone::Dim),
        ],
        "tightest first"
    );
    // Stale: unknown, never its old figure.
    let old = BTreeMap::from([(
        key("anthropic", "default"),
        Reading::Windows { observed_at_ms: Some(0), plan: None, credits: None, windows: vec![win5h(10.)] },
    )]);
    let t = Table::build(&r, 0, &old, true, None);
    let i = t.logins.iter().position(|l| l.key == key("anthropic", "default")).unwrap();
    assert_eq!((t.logins[i].square, t.logins[i].tail.text.as_str(), figures(&t, i)), (Square::Hollow, "— stale", vec!["5h —".to_string()]));
    // A cooldown says so, whatever is left.
    let t = table(FULL);
    let cooling: Vec<&str> =
        t.logins.iter().filter(|l| l.tail.text.starts_with("cooling down until ")).map(|l| l.key.label.as_str()).collect();
    assert_eq!(cooling, ["claude5", "a"]);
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
    assert_eq!(t.columns, ["5h"]);
    assert!((0..t.logins.len()).all(|i| figures(&t, i) == ["5h 75"]));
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
    let left = |a: &Accounts| {
        let t = a.table.as_ref().unwrap();
        let i = t.logins.iter().position(|l| l.key.label == "default" && l.key.provider == "anthropic").unwrap();
        figures(t, i).concat()
    };
    let mut a = Accounts { source: Some(Arc::new(Nothing)), ..Default::default() };
    let ga = a.landed(report(AVANTE).0, 0).unwrap();
    let gb = a.landed(report(AVANTE).0, 0).unwrap();
    assert_ne!(ga, gb, "each report its own");
    assert!(a.readings_landed(gb, used(70.)), "B's read, fast");
    assert_eq!(left(&a), "5h 30");
    assert!(!a.readings_landed(ga, used(10.)), "A's read, late: dropped");
    assert_eq!(left(&a), "5h 30", "B's reading stands");
    // Another daemon: the read of the report from before it is dropped.
    let gc = a.landed(report(AVANTE).0, 0).unwrap();
    a.connected();
    assert!(!a.readings_landed(gc, used(90.)), "a read from before the new connection");
    assert_eq!(left(&a), "5h 30");
    let gd = a.landed(report(AVANTE).0, 0).unwrap();
    assert!(a.readings_landed(gd, used(90.)));
    assert_eq!(left(&a), "5h 10");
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
        let readings = BTreeMap::from([(
            key.clone(),
            Reading::Windows { observed_at_ms: Some(at), plan: None, credits: Some("credits 9".into()), windows: vec![win5h(40.)] },
        )]);
        let t = Table::build(&r, 0, &readings, true, None);
        let l = t.logins.iter().find(|l| l.key == key).unwrap();
        // Credits are figures too: none of a stale snapshot's.
        assert_eq!(l.credits.is_some(), l.why.is_none(), "{:?}: credits with the figures, never alone", l.why);
        format!("{} {}", l.wins[0].figure, l.why.as_deref().unwrap_or(""))
    };
    let m = 60_000;
    assert_eq!(left(now - 9 * m), "60 ");
    assert_eq!(left(now - 10 * m), "60 ", "ten minutes: still fresh");
    assert_eq!(left(now - 10 * m - 1), "— stale");
    assert_eq!(left(now - 3 * 60 * m), "— stale");
    assert_eq!(left(now + m), "60 ", "a minute ahead: a clock's skew");
    assert_eq!(left(now + 2 * m + 1), "— stale");
    assert!(stale(now, 0) && !stale(now, now));
    // A window with no percent says why; one used up is 0 whatever.
    let not_given = Window { unknown: Some("not given"), ..win("5h", None) };
    let used_up = Window { limit_reached: Some(true), unknown: Some("not given"), ..win("7d", None) };
    let readings = BTreeMap::from([(key.clone(), windows(vec![not_given, used_up]))]);
    let t = Table::build(&r, 0, &readings, true, None);
    let l = t.logins.iter().find(|l| l.key == key).unwrap();
    let said: Vec<(&str, Option<&str>)> = l.wins.iter().map(|w| (w.figure.as_str(), w.why.as_deref())).collect();
    assert_eq!(said, [(NONE, Some("not given")), ("0", None)]);
    assert!(
        t.logins.iter().filter(|o| o.key != key).all(|o| o.wins.is_empty() && o.why.as_deref() == Some("not read")),
        "no reading: unknown"
    );
}

/// What the source said: where it read (a host and how it was found),
/// why it read nothing, the providers with no quota, how many have no
/// credential.
#[test]
fn the_source_says_where_it_read_and_why_not() {
    let (r, _) = report(AVANTE);
    let notes =
        |p: &Provenance| Table::build(&r, 0, &BTreeMap::new(), true, Some(p)).source.into_iter().map(|c| c.text).collect::<Vec<_>>();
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

/// Two arrivals before a draw (a report, then the source's read of it):
/// the strip is laid for the table drawn, and the arrival is seen, never
/// taken for a table an address held before (Shady #163 finding 5: a freed
/// table's address is reused). Each build its own revision; forty rounds,
/// the strip's rows and marks changing each time.
#[test]
fn a_table_is_known_by_its_build_not_its_address() {
    use crate::accounts_fixtures::{self as fx, Broker, Set};
    let mut a = Accounts { zone: fx::EST, source: Some(Arc::new(Nothing)), ..Default::default() };
    let w = 1048.;
    let mut revs = Vec::new();
    for round in 0..40 {
        // A, drawn.
        let g = a.landed(fx::report(Set::Every), 0).unwrap();
        assert!(a.readings_landed(g, fx::read_at(Set::Every, Broker::Up, 0)));
        let t = a.table.clone().unwrap();
        assert_eq!(a.settled(&t, w, || 60.).len(), 2, "round {round}: the 5h clock and the week");
        revs.push(t.rev);
        drop(t);
        a.landed_since_drawn();
        // B, then C, before the next draw: one clock, three marks.
        let g = a.landed(fx::report(Set::Avante), 0).unwrap();
        revs.push(a.table.as_ref().unwrap().rev);
        assert!(a.readings_landed(g, fx::read_at(Set::Avante, Broker::Up, 0)));
        let t = a.table.clone().unwrap();
        revs.push(t.rev);
        assert!(a.landed_since_drawn(), "round {round}: an arrival since the last draw");
        let laid = a.settled(&t, w, || 60.);
        assert_eq!(laid.len(), t.strip.len(), "round {round}: laid for this table");
        for (row, l) in t.strip.iter().zip(laid.iter()) {
            assert_eq!((l.places.len(), l.ticks.len()), (row.marks.len(), row.ticks.len()), "round {round}");
        }
        assert!(!a.landed_since_drawn(), "round {round}: drawn, nothing since");
    }
    let mut seen = revs.clone();
    seen.sort_unstable();
    seen.dedup();
    assert_eq!(seen.len(), revs.len(), "a revision is never reused");
}

/// The pointer over a login: lit once (the pane draws); over it again, or
/// over another of its marks, nothing changes and nothing draws; away,
/// unlit once.
#[test]
fn pointing_at_the_lit_login_again_changes_nothing() {
    let mut a = Accounts::default();
    let k = AccountKey { provider: "anthropic".into(), label: "work".into() };
    assert!(a.point(Some(k.clone())), "lit");
    assert!(!a.point(Some(k.clone())), "the same login: nothing to draw");
    assert_eq!(a.lit, Some(k));
    assert!(a.point(None), "unlit");
    assert!(!a.point(None), "and stays so");
}
