//! The ACCOUNTS block's model: what it draws of a real daemon's report and
//! of one with every kind, what a percent source fills, and when it asks.

use std::collections::BTreeMap;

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
    Table::build(&r, rejected, &BTreeMap::new(), false)
}

fn texts(cells: &[Cell]) -> Vec<&str> {
    cells.iter().map(|c| c.text.as_str()).collect()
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
    let w = |used: Option<f64>, reached: Option<bool>| Window { label: "5h".into(), used_percent: used, limit_reached: reached };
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
    let win = |label: &str, used: Option<f64>| Window { label: label.into(), used_percent: used, limit_reached: None };
    let mut readings = BTreeMap::new();
    readings
        .insert(key("anthropic", "default"), Reading::Windows(vec![win("5h", Some(12.)), win("7d", None), win("7d sonnet", Some(100.))]));
    readings.insert(key("anthropic", "work"), Reading::Unknown("usage_rate_limited".into()));
    readings.insert(key("openai-codex", "default"), Reading::Windows(vec![win("7d", Some(40.))]));
    let t = Table::build(&r, 0, &readings, true);
    assert_eq!(t.windows, ["5h", "7d", "7d sonnet"]);
    assert_eq!(texts(&t.rows[0].left), ["88 %", NONE, "0 %"]);
    assert_eq!(t.rows[0].left[2].tone, Tone::Err, "nothing left");
    assert_eq!(texts(&t.rows[1].left), [NONE, NONE, NONE]);
    assert_eq!(texts(&t.rows[2].left), ["", "60 %", ""]);
    assert_eq!(t.left_note, None);
    // Wired, and nothing read: unknown, and the note says so.
    let t = Table::build(&r, 0, &BTreeMap::new(), true);
    assert!(t.rows.iter().all(|r| texts(&r.left) == [NONE]));
    assert!(t.left_note.as_deref().is_some_and(|n| n.starts_with("No account's usage could be read")));
}

/// The plug: a source given the report reads it off the UI thread; its
/// readings land in the table, and an account that leaves the list takes
/// its reading with it.
#[test]
fn readings_land_and_follow_the_list() {
    struct Fixed;
    impl UsageSource for Fixed {
        fn read(&self, report: &AuthStateReport) -> Vec<(AccountKey, Reading)> {
            report
                .accounts
                .iter()
                .map(|a| {
                    (AccountKey::of(a), Reading::Windows(vec![Window { label: "5h".into(), used_percent: Some(25.), limit_reached: None }]))
                })
                .collect()
        }
    }
    let mut a = Accounts { source: Some(Arc::new(Fixed)), ..Default::default() };
    let (r, _) = report(AVANTE);
    let generation = a.landed(r.clone(), 0).expect("a source: read it");
    let got = a.source.as_ref().unwrap().read(&a.report.as_ref().unwrap().0);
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
        fn read(&self, _: &AuthStateReport) -> Vec<(AccountKey, Reading)> {
            Vec::new()
        }
    }
    let used = |pct: f64| {
        let key = AccountKey { provider: "anthropic".into(), label: "default".into() };
        vec![(key, Reading::Windows(vec![Window { label: "5h".into(), used_percent: Some(pct), limit_reached: None }]))]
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
    let notes = |r: &AuthStateReport, rejected| Table::build(r, rejected, &BTreeMap::new(), false).notes;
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
