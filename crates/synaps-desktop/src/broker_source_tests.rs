//! The broker source against a fake broker serving what avante's real one
//! served (scrubbed): what it reads into the ACCOUNTS block, each way a
//! read fails in fixed words, nothing asked once the page is hidden, and no
//! token or identity anywhere it shows.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use serde_json::json;
use synaps_client::auth_state::AuthStateReport;
use synaps_client::broker::Limits;
use synaps_client::broker::fake::{self, FakeBroker, Reply};
use synaps_client::protocol::{DaemonFrame, decode_frame};

use super::*;
use crate::accounts::{AccountKey, NONE, Table, Tone};

const AVANTE: &str = include_str!("../../synaps-client/tests/fixtures/auth_state_avante.json");

/// What no screen, error or `Debug` output may hold.
pub(crate) const TOKEN: &str = "SENTINEL_MACHINE_TOKEN_9d41";

/// What a snapshot or the provider list holds that no screen may show.
pub(crate) const IDENTITY: [&str; 4] = ["SCRUBBED_IDENTITY", "SCRUBPFX", "SCRUBBED_SEAT_FINGERPRINT", "example.invalid"];

fn report() -> AuthStateReport {
    match decode_frame(AVANTE.trim()).unwrap() {
        DaemonFrame::AuthState { report, .. } => *report,
        other => panic!("{other:?}"),
    }
}

fn dir(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("synaps-desktop-broker-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

/// A source for the fake at `url`, its token in a file under `d`.
pub(crate) fn source(url: &str, d: &Path) -> BrokerSource {
    let file = d.join("machine.token");
    std::fs::write(&file, TOKEN).unwrap();
    BrokerSource {
        url: Some(url.into()),
        token_file: Some(file),
        base: d.to_path_buf(),
        profile: None,
        env: |_| None,
        limits: Limits { total: Duration::from_millis(800), ..Limits::default() },
    }
}

fn read(s: &BrokerSource) -> SourceRead {
    s.read(&report(), &AtomicBool::new(true))
}

/// The block the read draws, as of the report.
fn table(got: &SourceRead) -> Table {
    let readings: BTreeMap<_, _> = got.readings.iter().cloned().collect();
    Table::build(&report(), 0, &readings, true, Some(&got.provenance))
}

/// Each login's left by the table's columns, in the report's order:
/// `75 %`, `— why`, or empty where it has no such window; a login not
/// read, `— why` in every column.
fn lefts(t: &Table) -> Vec<Vec<String>> {
    report()
        .accounts
        .iter()
        .map(|a| {
            let l = t.logins.iter().find(|l| l.key == AccountKey::of(a)).expect("every account a login");
            if l.wins.is_empty() {
                return vec![format!("{NONE} {}", l.why.as_deref().unwrap_or_default()); t.columns.len().max(1)];
            }
            t.columns
                .iter()
                .map(|c| match l.wins.iter().find(|w| &w.label == c) {
                    None => String::new(),
                    Some(w) if w.left.is_some() => format!("{} %", w.figure),
                    Some(w) => format!("{NONE} {}", w.why.as_deref().unwrap_or_default()).trim_end().to_string(),
                })
                .collect()
        })
        .collect()
}

/// What the source said of itself.
fn said(t: &Table) -> Vec<String> {
    t.source.iter().map(|c| c.text.clone()).collect()
}

/// Everything the block shows, and everything the read and the source
/// would print.
fn shown(s: &BrokerSource, got: &SourceRead) -> String {
    let t = table(got);
    format!("{t:?} {got:?} {:?} {:?}", s.url, s.token_file)
}

fn clean(all: &str) {
    for s in [TOKEN].iter().chain(IDENTITY.iter()) {
        assert!(!all.contains(s), "{s} shown");
    }
}

/// avante's broker, read whole: a column per window from the data (the
/// model's beside the account's), what is left of each, Codex's used up;
/// the API keys and the local endpoint, with no quota; the rest counted.
#[test]
fn avantes_broker_fills_every_account_and_lists_the_keys() {
    let fake = FakeBroker::start(fake::avante(TOKEN, fake::snapshots()));
    let d = dir("whole");
    let s = source(&fake.url(), &d);
    let got = read(&s);
    let t = table(&got);
    assert_eq!(t.columns, ["7d", "7d fable"]);
    assert_eq!(lefts(&t), [vec!["100 %", "100 %"], vec!["75 %", "90 %"], vec!["0 %", ""]]);
    let codex = t.logins.iter().find(|l| l.key.provider == "openai-codex").unwrap();
    assert_eq!((codex.wins[0].figure.as_str(), codex.wins[0].tone), ("0", Tone::Err), "Codex: the provider says used up");
    assert_eq!(codex.credits.as_deref(), Some("credits 51,884 · banked resets 2"), "Codex: its credits, in words");
    assert!(t.logins.iter().filter(|l| l.key.provider == "anthropic").all(|l| l.credits.is_none()), "none given: none said");
    let keys: Vec<(&str, &str)> = t.keys.iter().map(|k| (k.name.as_str(), k.kind)).collect();
    assert_eq!(
        keys,
        [
            ("Groq", "API key"),
            ("Cerebras", "API key"),
            ("NVIDIA NIM", "API key"),
            ("OpenRouter", "API key"),
            ("Local endpoint", "local endpoint")
        ]
    );
    assert_eq!(
        said(&t),
        [
            format!("Usage windows from the auth broker at {} (the desk's setting).", fake.addr),
            "19 more providers at the broker have no credential (not shown).".to_string()
        ]
    );
    assert_eq!(t.left_note, None);
    let targets: Vec<String> = fake.requests().into_iter().map(|r| r.target).collect();
    assert_eq!(
        targets,
        [
            "/capabilities",
            "/usage/snapshot?provider=anthropic&account=default",
            "/usage/snapshot?provider=anthropic&account=work",
            "/usage/snapshot?provider=openai-codex&account=default",
        ]
    );
    assert!(fake.requests().iter().all(|r| r.method == "GET" && r.authorization.as_deref() == Some(&*format!("Bearer {TOKEN}"))));
    clean(&shown(&s, &got));
}

/// What a snapshot's windows carry into the band, as the broker gave them:
/// when each resets, how long it is, what it covers (the model's beside
/// the account's), the provider's word for how close it is, and the plan.
#[test]
fn each_window_carries_its_reset_length_scope_and_severity() {
    use synaps_client::broker::{Severity, WindowScope};
    let fake = FakeBroker::start(fake::avante(TOKEN, fake::snapshots()));
    let d = dir("carried");
    let got = read(&source(&fake.url(), &d));
    let by = |provider: &str, label: &str| {
        let (_, r) = got.readings.iter().find(|(k, _)| k.provider == provider && k.label == label).expect("read");
        let Reading::Windows { plan, windows, .. } = r else { panic!("{provider} {label}: {r:?}") };
        let wins: Vec<_> =
            windows.iter().map(|w| (w.label.as_str(), w.reset_at_ms, w.duration_secs, w.scope.clone(), w.severity)).collect();
        (plan.clone(), wins)
    };
    let fable = WindowScope::Model { model: "fable".into() };
    let (week, normal) = (Some(604_800), Some(Severity::Normal));
    assert_eq!(
        by("anthropic", "work"),
        (
            None,
            vec![
                ("7d", Some(1_796_675_249_369), week, WindowScope::Account, normal),
                ("7d fable", Some(1_796_675_249_369), week, fable, normal)
            ]
        )
    );
    assert_eq!(
        by("openai-codex", "default"),
        (Some("pro".into()), vec![("7d", Some(1_796_179_729_018), week, WindowScope::Account, None)]),
        "Codex: its plan; no limit status, no severity"
    );
}

/// Credits and banked resets in words, as given: unlimited, none, a
/// remainder to the whole credit, each alone.
#[test]
fn credits_are_said_as_given() {
    let snap = |credits: serde_json::Value, banked: serde_json::Value| {
        let s = json!({"schema_version": 1, "provider": "openai-codex", "account": "default", "observed_at": 5, "credits": credits, "banked_resets": banked});
        super::credits(&serde_json::from_value(s).unwrap())
    };
    let none = serde_json::Value::Null;
    assert_eq!(
        snap(json!({"remaining": 1234567.9}), json!({"available_count": 0})).as_deref(),
        Some("credits 1,234,567 · banked resets 0")
    );
    assert_eq!(snap(json!({"remaining": 999.0}), none.clone()).as_deref(), Some("credits 999"));
    assert_eq!(snap(json!({"unlimited": true, "remaining": 5.0}), none.clone()).as_deref(), Some("credits unlimited"));
    assert_eq!(snap(json!({"has_credits": false, "remaining": 0.0}), none.clone()).as_deref(), Some("no credits"));
    assert_eq!(snap(none.clone(), json!({"available_count": 3})).as_deref(), Some("banked resets 3"));
    assert_eq!(snap(json!({"remaining": -1.0}), json!({})), None, "nothing to say: none");
    assert_eq!(snap(none.clone(), none), None);
}

/// Hidden: nothing is asked. Hidden halfway through a read: nothing more
/// is, and nothing of it lands.
#[test]
fn hidden_means_no_requests() {
    let fake = FakeBroker::start(fake::avante(TOKEN, fake::snapshots()));
    let d = dir("hidden");
    let s = source(&fake.url(), &d);
    let got = s.read(&report(), &AtomicBool::new(false));
    assert!(got.cancelled && got.readings.is_empty());
    assert!(fake.requests().is_empty(), "{:?}", fake.requests());
    // The page goes as the first snapshot is asked for.
    let shown = Arc::new(AtomicBool::new(true));
    let (flag, answer) = (shown.clone(), fake::avante(TOKEN, fake::snapshots()));
    let fake = FakeBroker::start(move |r| {
        if r.target.starts_with("/usage/snapshot") {
            flag.store(false, Ordering::Relaxed);
        }
        answer(r)
    });
    let s = source(&fake.url(), &d);
    let got = s.read(&report(), &shown);
    assert!(got.cancelled, "cut short");
    assert_eq!(fake.requests().len(), 2, "the list and one snapshot, no more: {:?}", fake.requests());
}

/// A broker that refuses, has no such account, is busy or failed upstream:
/// each read in fixed words, in full on the source's line and in a word or
/// two in every LEFT cell; the broker's words and the token nowhere.
#[test]
fn each_failure_reads_in_fixed_words() {
    let words = format!("bad machine auth {TOKEN} SCRUBBED_IDENTITY_1@example.invalid /home/SENTINEL_HOME");
    for (code, cell, line) in [
        (401, "— token refused", "the broker refused the machine token (HTTP 401)"),
        (404, "— not at broker", "the broker has no such account (HTTP 404)"),
        (503, "— broker busy", "no account available at the broker (HTTP 503)"),
        (502, "— provider failed", "the broker's read of the provider failed (HTTP 502)"),
        (500, "— broker error", "the broker answered HTTP 500"),
    ] {
        let w = words.clone();
        let fake = FakeBroker::start(move |_| Reply::error(code, &w));
        let d = dir(&format!("fail-{code}"));
        let s = source(&fake.url(), &d);
        let got = read(&s);
        let t = table(&got);
        assert_eq!(lefts(&t), vec![vec![cell.to_string()]; 3], "{code}");
        assert_eq!(said(&t), [format!("Usage windows: the auth broker at {} (the desk's setting): {line}.", fake.addr)]);
        assert!(t.keys.is_empty(), "the list unread: no keys said");
        assert_eq!(fake.requests().len(), 1, "the list failed: no snapshot asked");
        let all = shown(&s, &got);
        clean(&all);
        assert!(!all.contains("SENTINEL_HOME") && !all.contains("bad machine auth"), "{code}: the broker's words shown");
    }
}

/// One account the broker does not have, one whose provider it cannot
/// read: those cells say so, the rest are read.
#[test]
fn one_accounts_failure_is_its_own() {
    let mut snaps = fake::snapshots();
    snaps.as_object_mut().unwrap().remove("anthropic/work");
    let answer = fake::avante(TOKEN, snaps);
    let fake = FakeBroker::start(move |r| {
        if r.target.contains("openai-codex") {
            return Reply::error(400, "usage: no usage adapter for provider 'openai-codex'");
        }
        answer(r)
    });
    let d = dir("one");
    let got = read(&source(&fake.url(), &d));
    assert_eq!(
        lefts(&table(&got)),
        [vec!["100 %", "100 %"], vec!["— not at broker", "— not at broker"], vec!["— not offered", "— not offered"]]
    );
}

/// A redirect is refused (and its target never asked), a body over the cap
/// refused, a broker that does not answer timed out by the deadline.
#[test]
fn a_redirect_a_big_body_and_a_hang_are_refused() {
    let elsewhere = FakeBroker::start(fake::avante(TOKEN, fake::snapshots()));
    let to = format!("{}/capabilities", elsewhere.url());
    let big = format!("[{}]", vec!["0"; 40_000].join(","));
    let cases: Vec<(&str, fake::Boxed)> = vec![
        ("— redirect refused", Box::new(move |_| Reply::redirect(302, &to))),
        ("— too large", Box::new(move |_| Reply::Json(200, big.clone()))),
        ("— timed out", Box::new(|_| Reply::Hang(Duration::from_secs(3)))),
        ("— bad reply", Box::new(|_| Reply::Json(200, "{\"not\": \"a list\"}".into()))),
    ];
    for (cell, answer) in cases {
        let fake = FakeBroker::start(answer);
        let d = dir("refused");
        let s = source(&fake.url(), &d);
        let t0 = std::time::Instant::now();
        let got = read(&s);
        assert!(t0.elapsed() < Duration::from_secs(2), "{cell}: by the deadline");
        assert_eq!(lefts(&table(&got)), vec![vec![cell.to_string()]; 3]);
        clean(&shown(&s, &got));
    }
    assert!(elsewhere.requests().is_empty(), "a redirect was followed");
}

/// The broker's cached snapshot, eleven minutes old as of the report:
/// unknown, and the cell says stale.
#[test]
fn a_stale_snapshot_from_the_broker_is_unknown() {
    let mut snaps = fake::snapshots();
    let old = report().generated_at_ms - 11 * 60_000;
    snaps["anthropic/work"]["observed_at"] = json!(old);
    let fake = FakeBroker::start(fake::avante(TOKEN, snaps));
    let d = dir("stale");
    let got = read(&source(&fake.url(), &d));
    assert_eq!(lefts(&table(&got))[1], ["— stale", "— stale"]);
    assert_eq!(lefts(&table(&got))[0], ["100 %", "100 %"]);
}

/// A window whose percent the provider did not give: unknown, never 0 or
/// full; a window the broker labels nothing takes its duration's.
#[test]
fn a_window_with_no_percent_or_label_reads_from_the_data() {
    let mut snaps = fake::snapshots();
    snaps["anthropic/default"]["windows"][0]["used_percent"] = json!({"state": "unknown", "reason": "missing"});
    snaps["anthropic/default"]["windows"][1]["label"] = json!("unknown");
    snaps["anthropic/default"]["windows"][1]["duration_secs"] = json!(18_000);
    snaps["anthropic/default"]["windows"][1]["scope"] = json!({"kind": "account"});
    let fake = FakeBroker::start(fake::avante(TOKEN, snaps));
    let d = dir("labels");
    let t = table(&read(&source(&fake.url(), &d)));
    assert_eq!(t.columns, ["5h00m", "7d", "7d fable"], "the account's by length, then the model's");
    assert_eq!(lefts(&t)[0], ["100 %", "— not given", ""]);
}

/// No broker anywhere: said, and every cell unknown; nothing asked.
#[test]
fn no_broker_is_said() {
    let d = dir("none");
    let s = BrokerSource { url: None, token_file: None, base: d.clone(), profile: None, env: |_| None, limits: Limits::default() };
    let got = read(&s);
    let t = table(&got);
    assert_eq!(lefts(&t), vec![vec!["— no broker".to_string()]; 3]);
    assert!(said(&t)[0].starts_with("Usage windows: no auth broker found"), "{:?}", said(&t));
    // The synaps config's broker, named by how it was found; the token it
    // keeps is not shown.
    let fake = FakeBroker::start(fake::avante(TOKEN, fake::snapshots()));
    std::fs::write(d.join("config"), format!("auth.remote_endpoint = {}\nauth.machine_token = {TOKEN}\n", fake.url())).unwrap();
    let got = read(&s);
    assert_eq!(said(&table(&got))[0], format!("Usage windows from the auth broker at {} (the synaps config).", fake.addr));
    clean(&shown(&s, &got));
}

/// Every failure's cell words fit a LEFT column: no word over 8 letters.
#[test]
fn every_cell_word_fits_its_column() {
    use synaps_client::broker::BrokerError as E;
    let all = [
        E::NotFound,
        E::BadUrl,
        E::Https,
        E::NoTokenFile,
        E::ConfigNoToken,
        E::TokenUnreadable,
        E::Unreachable,
        E::Timeout,
        E::Refused,
        E::Denied,
        E::UnknownAccount,
        E::Unsupported,
        E::Unavailable,
        E::Upstream,
        E::Status(500),
        E::Redirected(302),
        E::TooLarge,
        E::Malformed,
        E::Schema(2),
        E::BrokerChanged,
    ];
    for w in all.iter().map(|e| short(*e)).chain(["stale", "not given", NONE]).flat_map(|s| s.split(' ')) {
        assert!(w.chars().count() <= 8, "{w}");
    }
}

/// The settings file's keys and a token file under the home dir.
#[test]
fn the_desks_setting_is_read_from_its_file() {
    let d = dir("setting");
    let settings = d.join("settings.json");
    std::fs::write(&settings, json!({"broker.url": "http://jade:8181", "broker.token_file": "~/keys/broker.token"}).to_string()).unwrap();
    let s = BrokerSource::new(Some(&settings), d.clone(), Some("work".into()));
    assert_eq!(s.url.as_deref(), Some("http://jade:8181"));
    let home = synaps_client::discovery::home_dir().unwrap();
    assert_eq!(s.token_file, Some(home.join("keys/broker.token")));
    assert_eq!(s.profile.as_deref(), Some("work"));
    let none = BrokerSource::new(None, d, None);
    assert!(none.url.is_none() && none.token_file.is_none());
}

/// The synaps config written whole (a new file renamed over it), naming
/// `url` and its `token`.
fn config(d: &Path, url: &str, token: &str) {
    let tmp = d.join("config.next");
    std::fs::write(&tmp, format!("auth.remote_endpoint = {url}\nauth.machine_token = {token}\n")).unwrap();
    std::fs::rename(&tmp, d.join("config")).unwrap();
}

/// A source with no setting: the broker the synaps config under `d` names.
fn by_config(d: &Path) -> BrokerSource {
    BrokerSource { url: None, token_file: None, base: d.to_path_buf(), profile: None, env: |_| None, limits: Limits::default() }
}

/// Shady #139 P1: the synaps config switches from broker A to broker B as
/// A answers the provider list. The read looks for the broker again and
/// reads B whole, with B's token; A gets the list only, and never B's
/// token. Switched again as B answers, the read says so in fixed words.
#[test]
fn a_broker_switched_mid_read_is_looked_for_again() {
    const A_TOKEN: &str = "SENTINEL_A_TOKEN_2b7e";
    const B_TOKEN: &str = "SENTINEL_B_TOKEN_c0f1";
    let d = dir("switch");
    let b = FakeBroker::start(fake::avante(B_TOKEN, fake::snapshots()));
    let (dd, to, answer) = (d.clone(), b.url(), fake::avante(A_TOKEN, fake::snapshots()));
    let a = FakeBroker::start(move |r| {
        if r.target == "/capabilities" {
            config(&dd, &to, B_TOKEN);
        }
        answer(r)
    });
    config(&d, &a.url(), A_TOKEN);
    let s = by_config(&d);
    let got = read(&s);
    let t = table(&got);
    assert_eq!(lefts(&t), [vec!["100 %", "100 %"], vec!["75 %", "90 %"], vec!["0 %", ""]], "B, read whole");
    assert_eq!(got.provenance.from, Some(format!("{} (the synaps config)", b.addr)));
    let targets = |f: &FakeBroker| f.requests().into_iter().map(|r| r.target).collect::<Vec<_>>();
    assert_eq!(targets(&a), ["/capabilities"], "A: the list only");
    assert_eq!(targets(&b).len(), 4, "B: the list and three snapshots");
    let leaked = |f: &FakeBroker, other: &str| f.requests().iter().any(|r| r.authorization.as_deref().is_some_and(|h| h.contains(other)));
    assert!(!leaked(&a, B_TOKEN) && !leaked(&b, A_TOKEN), "a token went to the other broker");
    let all = format!("{} {:?}", shown(&s, &got), s.base);
    assert!(!all.contains(A_TOKEN) && !all.contains(B_TOKEN));

    // Switched back as B answers it: the read says so; still no token crosses.
    let d = dir("flap");
    let (da, db) = (d.clone(), d.clone());
    let urls: Arc<std::sync::Mutex<(String, String)>> = Arc::default();
    let (ua, ub) = (urls.clone(), urls.clone());
    let (aa, ab) = (fake::avante(A_TOKEN, fake::snapshots()), fake::avante(B_TOKEN, fake::snapshots()));
    let a = FakeBroker::start(move |r| {
        if r.target == "/capabilities" {
            config(&da, &ua.lock().unwrap().1, B_TOKEN);
        }
        aa(r)
    });
    let b = FakeBroker::start(move |r| {
        if r.target == "/capabilities" {
            config(&db, &ub.lock().unwrap().0, A_TOKEN);
        }
        ab(r)
    });
    *urls.lock().unwrap() = (a.url(), b.url());
    config(&d, &a.url(), A_TOKEN);
    let got = read(&by_config(&d));
    assert_eq!(got.provenance.failed.as_deref(), Some("the synaps config named another broker during the read"));
    assert!(got.readings.iter().all(|(_, r)| *r == Reading::Unknown("broker changed")), "{:?}", got.readings);
    assert!(!leaked(&a, B_TOKEN) && !leaked(&b, A_TOKEN), "a token went to the other broker");
}

/// Shady #139 P3: the page goes while the read's last request is under
/// way (the last snapshot; the provider list, failing): nothing of it
/// lands, cut short as a hide at any other request.
#[test]
fn a_page_hidden_during_the_last_request_lands_nothing() {
    let d = dir("hidden-last");
    let report = report();
    let last = report.accounts.last().unwrap();
    let last = format!("/usage/snapshot?provider={}&account={}", last.provider, last.label);
    type Hides = Box<dyn Fn(&fake::Request) -> bool + Send + Sync>;
    let cases: Vec<(&str, Hides, usize)> = vec![
        ("the last snapshot", Box::new(move |r: &fake::Request| r.target == last), 4),
        ("the provider list", Box::new(|r: &fake::Request| r.target == "/capabilities"), 1),
    ];
    for (when, hides, asked) in cases {
        let shown = Arc::new(AtomicBool::new(true));
        let (flag, answer) = (shown.clone(), fake::avante(TOKEN, fake::snapshots()));
        let list_fails = asked == 1;
        let fake = FakeBroker::start(move |r| {
            if hides(r) {
                flag.store(false, Ordering::Relaxed);
                if list_fails {
                    return Reply::error(500, "boom");
                }
            }
            answer(r)
        });
        let s = source(&fake.url(), &d);
        let got = s.read(&report, &shown);
        assert!(got.cancelled, "{when}: cut short");
        assert!(got.readings.is_empty() && got.provenance.from.is_none() && got.provenance.failed.is_none(), "{when}: {got:?}");
        assert_eq!(fake.requests().len(), asked, "{when}");
    }
}
