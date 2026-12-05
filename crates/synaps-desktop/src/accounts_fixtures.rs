//! The Accounts overhaul mock's data sets (`accounts-overhaul/src/data.js`),
//! as the band is built from them: a report from the daemon and what the
//! auth broker read. `Every`: one login for each state the band has to say
//! honestly (made up). `Avante`: avante's broker as read on Fri Dec 4
//! 11:37 (the windows real, the rest made up in AuthState's shape). At
//! [`NOW0`] in [`EST`], as the mock's shots are. Tests and stills only.

use std::collections::BTreeMap;
use std::sync::atomic::AtomicBool;

use serde_json::{Value, json};
use synaps_client::auth_state::AuthStateReport;
use synaps_client::broker::{Severity, WindowScope};

use crate::accounts::{AccountKey, KeyRow, Provenance, Reading, SourceRead, Table, UsageSource, Window};
use crate::accounts_model::{DAY, HOUR, MIN, Zone};

/// Fri Dec 4 2026 11:37 on avante (EST).
pub(crate) const NOW0: u64 = 1_796_402_220_000;
pub(crate) const EST: Zone = Zone::Fixed(-5 * 3600);
const SEC: u64 = 1000;
/// The broker reads every five minutes.
const READ_EVERY: u64 = 5 * MIN;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Set {
    Every,
    Avante,
}

/// What the broker answers: read, or down (every login `offline`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Broker {
    Up,
    Down,
}

struct Snap {
    /// When observed, from [`NOW0`] (ms, negative: before it).
    at: i64,
    /// A read that keeps failing: it does not move with the clock.
    frozen: bool,
    plan: Option<&'static str>,
    wins: Vec<Window>,
}

/// The mock's Codex credits (`index.html`: `credits: 51380, banked: 2`).
const CODEX_CREDITS: &str = "credits 51,380 · banked resets 2";

struct Login {
    provider: &'static str,
    label: &'static str,
    account: Value,
    snap: Result<Snap, &'static str>,
}

fn at(ms: i64) -> u64 {
    (NOW0 as i64 + ms) as u64
}

/// A window as the broker gives it: `used` none (`not given`), a reset
/// from [`NOW0`] or none, a length or none.
fn win(label: &str, scope: WindowScope, dur: Option<u64>, used: Option<f64>, reset: Option<u64>) -> Window {
    Window {
        label: label.into(),
        used_percent: used,
        limit_reached: None,
        unknown: used.is_none().then_some("not given"),
        reset_at_ms: reset,
        duration_secs: dur.map(|d| d / 1000),
        scope,
        severity: None,
    }
}

fn model(m: &str) -> WindowScope {
    WindowScope::Model { model: m.into() }
}

fn limited(mut w: Window) -> Window {
    w.limit_reached = Some(true);
    w
}

fn critical(mut w: Window) -> Window {
    w.severity = Some(Severity::Critical);
    w
}

const A: WindowScope = WindowScope::Account;
const H5: Option<u64> = Some(5 * HOUR);
const D7: Option<u64> = Some(7 * DAY);

fn ms(h: u64, m: u64) -> u64 {
    h * HOUR + m * MIN
}

fn account(provider: &str, label: &str, token_in: Option<i64>, read: Value) -> Value {
    let mut a = json!({ "provider": provider, "label": label, "identity": "stable", "last_usage": read });
    if let Some(t) = token_in {
        a["access_expires_ms"] = json!(at(t));
    }
    a
}

fn ok(ago: u64) -> Value {
    json!({ "at_ms": at(-(ago as i64)) })
}

fn logins(set: Set) -> Vec<Login> {
    let s = |m: u64| (m * SEC) as i64;
    let mins = |m: u64| (m * MIN) as i64;
    match set {
        Set::Avante => vec![
            Login {
                provider: "anthropic",
                label: "default",
                account: account("anthropic", "default", Some(mins(193)), ok(38 * SEC)),
                snap: Ok(Snap {
                    at: -s(38),
                    frozen: false,
                    plan: None,
                    wins: vec![
                        win("7d", A, D7, Some(2.), Some(1_796_623_199_873)),
                        win("7d fable", model("fable"), D7, Some(2.), Some(1_796_623_199_873)),
                    ],
                }),
            },
            Login {
                provider: "anthropic",
                label: "inference2",
                account: account("anthropic", "inference2", Some(mins(191)), ok(38 * SEC)),
                snap: Ok(Snap {
                    at: -s(38),
                    frozen: false,
                    plan: None,
                    wins: vec![
                        critical(win("7d", A, D7, Some(93.), Some(1_796_691_600_054))),
                        win("7d fable", model("fable"), D7, Some(67.), Some(1_796_691_600_054)),
                    ],
                }),
            },
            Login {
                provider: "openai-codex",
                label: "default",
                account: account("openai-codex", "default", Some(mins(515)), ok(37 * SEC)),
                snap: Ok(Snap {
                    at: -s(37),
                    frozen: false,
                    plan: Some("pro"),
                    wins: vec![win("7d", A, D7, Some(17.), Some(1_796_902_226_000))],
                }),
            },
        ],
        Set::Every => {
            let r = |h: u64, m: u64| Some(NOW0 + ms(h, m));
            let d = |d: u64, h: u64, m: u64| Some(NOW0 + d * DAY + ms(h, m));
            let mut codex = account("openai-codex", "default", Some(mins(515)), ok(37 * SEC));
            codex["cooldown"] = json!({ "until_ms": at(mins(72)), "reason": "codex_quota_exhausted" });
            let mut work = account("anthropic", "work", Some(mins(62)), ok(41 * SEC));
            work["model_cooldowns"] = json!([{ "until_ms": at(mins(47)), "reason": "anthropic_quota_exhausted", "model": "fable" }]);
            let mut night = account(
                "anthropic",
                "night",
                Some(mins(160)),
                json!({
                    "at_ms": at(-mins(12)),
                    "failure": { "kind": "usage_rate_limited", "http_status": 429, "retry_after_s": 120 }
                }),
            );
            night["last_usage_ok_ms"] = json!(at(-mins(41)));
            let mut lab = account(
                "anthropic",
                "lab",
                None,
                json!({
                    "at_ms": at(-mins(9)),
                    "failure": { "kind": "usage_unauthorized", "http_status": 401 }
                }),
            );
            lab["identity"] = json!("rotating");
            lab["refresh_hold"] = json!({
                "failure": { "kind": "refresh_rejected", "http_status": 401 },
                "refused_at_ms": at(-mins(20)),
                "until_ms": at(mins(40))
            });
            vec![
                // Healthy, under pace everywhere.
                Login {
                    provider: "anthropic",
                    label: "default",
                    account: account("anthropic", "default", Some(mins(193)), ok(38 * SEC)),
                    snap: Ok(Snap {
                        at: -s(38),
                        frozen: false,
                        plan: Some("max"),
                        wins: vec![
                            win("5h", A, H5, Some(41.), r(2, 14)),
                            win("7d", A, D7, Some(28.), d(2, 13, 22)),
                            win("7d fable", model("fable"), D7, Some(14.), d(2, 13, 22)),
                        ],
                    }),
                },
                // Burning ahead of pace: every window runs out before it resets.
                Login {
                    provider: "anthropic",
                    label: "inference2",
                    account: account("anthropic", "inference2", Some(mins(191)), ok(38 * SEC)),
                    snap: Ok(Snap {
                        at: -s(38),
                        frozen: false,
                        plan: Some("max"),
                        wins: vec![
                            win("5h", A, H5, Some(78.), r(2, 2)),
                            critical(win("7d", A, D7, Some(93.), d(3, 8, 23))),
                            win("7d fable", model("fable"), D7, Some(67.), d(3, 8, 23)),
                        ],
                    }),
                },
                // Used up; the broker cools it down until the window resets.
                Login {
                    provider: "openai-codex",
                    label: "default",
                    account: codex,
                    snap: Ok(Snap {
                        at: -s(37),
                        frozen: false,
                        plan: Some("pro"),
                        wins: vec![limited(win("5h", A, H5, Some(100.), r(1, 12))), win("7d", A, D7, Some(12.), d(5, 18, 53))],
                    }),
                },
                // A model cooling down; a model's window at its limit; a 5h
                // window that just began.
                Login {
                    provider: "anthropic",
                    label: "work",
                    account: work,
                    snap: Ok(Snap {
                        at: -s(41),
                        frozen: false,
                        plan: Some("team"),
                        wins: vec![
                            win("5h", A, H5, Some(3.), r(4, 48)),
                            win("7d", A, D7, Some(46.), d(3, 12, 5)),
                            limited(win("7d fable", model("fable"), D7, Some(100.), d(3, 12, 5))),
                        ],
                    }),
                },
                // A percent not read; a window with no reset; one with no length.
                Login {
                    provider: "openai-codex",
                    label: "team",
                    account: account("openai-codex", "team", Some(mins(380)), ok(52 * SEC)),
                    snap: Ok(Snap {
                        at: -s(52),
                        frozen: false,
                        plan: Some("plus"),
                        wins: vec![
                            win("5h", A, H5, None, r(1, 31)),
                            win("7d", A, D7, Some(64.), None),
                            win("7d code-review", WindowScope::Feature { feature: "code-review".into() }, None, Some(30.), d(1, 2, 10)),
                        ],
                    }),
                },
                // The last read failed and the last good one is too old.
                Login {
                    provider: "anthropic",
                    label: "night",
                    account: night,
                    snap: Ok(Snap {
                        at: -mins(41),
                        frozen: true,
                        plan: Some("max"),
                        wins: vec![win("5h", A, H5, Some(22.), r(3, 5)), win("7d", A, D7, Some(35.), d(4, 6, 0))],
                    }),
                },
                // The broker will not vend its token.
                Login { provider: "anthropic", label: "lab", account: lab, snap: Err("token refused") },
                // Read fine, and the provider lists no window.
                Login {
                    provider: "github-copilot",
                    label: "default",
                    account: account("github-copilot", "default", None, ok(2 * MIN)),
                    snap: Ok(Snap { at: -mins(2), frozen: false, plan: Some("pro"), wins: Vec::new() }),
                },
            ]
        }
    }
}

/// How far the reads have moved with a clock `step` ms on: to the last
/// five-minute read.
fn moved(step: u64) -> u64 {
    step / READ_EVERY * READ_EVERY
}

/// The daemon's report `step` ms after [`NOW0`].
pub(crate) fn report_at(set: Set, step: u64) -> AuthStateReport {
    let shift = moved(step) as i64;
    let accounts: Vec<Value> = logins(set)
        .into_iter()
        .map(|l| {
            let mut a = l.account;
            let frozen = l.snap.as_ref().is_ok_and(|s| s.frozen);
            if !frozen && let Some(t) = a["last_usage"]["at_ms"].as_i64() {
                a["last_usage"]["at_ms"] = json!(t + shift);
            }
            a
        })
        .collect();
    let picks = match set {
        Set::Avante => json!([
            { "provider": "anthropic", "model": "claude-opus-5-5", "at_ms": at(-14_000), "chosen": "default" },
            { "provider": "anthropic", "model": "claude-fable-5-2", "at_ms": at(-120_000), "chosen": "default" },
            { "provider": "openai-codex", "model": "gpt-6-astra", "at_ms": at(-64 * 60_000), "chosen": "default" }
        ]),
        Set::Every => json!([
            { "provider": "anthropic", "model": "claude-opus-5-5", "at_ms": at(-14_000), "chosen": "default" },
            { "provider": "anthropic", "model": "claude-fable-5-2", "at_ms": at(-120_000), "chosen": "default" },
            { "provider": "openai-codex", "model": "gpt-6-astra", "at_ms": at(-64 * 60_000),
              "failure": { "kind": "all_cooling_down", "accounts": [{ "account": "default", "kind": "cooling_down" }] } }
        ]),
    };
    serde_json::from_value(json!({
        "schema_version": synaps_client::auth_state::AUTH_STATE_SCHEMA_VERSION,
        "live": true,
        "broker_active": true,
        "generated_at_ms": NOW0 + step,
        "store": "/home/u/.synaps-cli/auth.json",
        "accounts": accounts,
        "selections": picks,
    }))
    .expect("the fixture's report")
}

pub(crate) fn report(set: Set) -> AuthStateReport {
    report_at(set, 0)
}

/// What the broker read, `step` ms after [`NOW0`].
pub(crate) fn read_at(set: Set, broker: Broker, step: u64) -> SourceRead {
    let from = Some("127.0.0.1:8181 (a local broker)".to_string());
    let keys = ["Groq", "Cerebras", "NVIDIA NIM", "OpenRouter"].map(|n| KeyRow { name: n.into(), kind: "API key" }).to_vec();
    let unconfigured = if set == Set::Avante { 14 } else { 13 };
    if broker == Broker::Down {
        return SourceRead {
            provenance: Provenance { from, failed: Some("connection refused".into()), keys: None, unconfigured: 0 },
            readings: logins(set)
                .iter()
                .map(|l| (AccountKey { provider: l.provider.into(), label: l.label.into() }, Reading::Unknown("offline")))
                .collect(),
            cancelled: false,
        };
    }
    let shift = moved(step) as i64;
    let readings = logins(set)
        .into_iter()
        .map(|l| {
            let key = AccountKey { provider: l.provider.into(), label: l.label.into() };
            let r = match l.snap {
                Ok(s) => {
                    let observed = at(s.at + if s.frozen { 0 } else { shift });
                    // A window whose reset a later read passed is the next
                    // one, as the broker's next read reports it (its new
                    // reset, a little used): the broker's doing, never the
                    // desk's.
                    let windows = s
                        .wins
                        .into_iter()
                        .map(|mut w| {
                            if let (Some(mut r), Some(d)) = (w.reset_at_ms, w.duration_secs.map(|d| d * 1000))
                                && r <= observed
                                && !s.frozen
                            {
                                while r <= observed {
                                    r += d;
                                }
                                w.reset_at_ms = Some(r);
                                w.used_percent =
                                    Some(if w.limit_reached == Some(true) { 2. } else { w.used_percent.unwrap_or(0.).min(2.) });
                                w.limit_reached = None;
                            }
                            w
                        })
                        .collect();
                    let credits = (l.provider == "openai-codex" && l.label == "default").then(|| CODEX_CREDITS.to_string());
                    Reading::Windows { observed_at_ms: Some(observed), plan: s.plan.map(String::from), credits, windows }
                }
                Err(why) => Reading::Unknown(why),
            };
            (key, r)
        })
        .collect();
    SourceRead { provenance: Provenance { from, failed: None, keys: Some(keys), unconfigured }, readings, cancelled: false }
}

/// The band built from `set` `step` ms after [`NOW0`], in [`EST`].
pub(crate) fn table_at(set: Set, broker: Broker, step: u64) -> Table {
    let read = read_at(set, broker, step);
    let readings: BTreeMap<_, _> = read.readings.into_iter().collect();
    Table::build_in(&report_at(set, step), 0, &readings, true, Some(&read.provenance), EST)
}

pub(crate) fn table(set: Set) -> Table {
    table_at(set, Broker::Up, 0)
}

/// What later reads find (the mock's PLAY › a read lands): used, in
/// points a read, by login and window.
fn bump(read: &mut SourceRead, reads: u32) {
    type Used = (&'static str, &'static str, &'static [(&'static str, f64)]);
    let by: &[Used] = &[
        ("anthropic", "default", &[("5h", 7.), ("7d", 1.)]),
        ("anthropic", "inference2", &[("5h", 6.), ("7d", 2.), ("7d fable", 3.)]),
        ("openai-codex", "default", &[("7d", 2.)]),
        ("anthropic", "work", &[("5h", 9.), ("7d", 1.)]),
        ("openai-codex", "team", &[("7d", 4.)]),
    ];
    for (key, r) in &mut read.readings {
        let Reading::Windows { windows, .. } = r else { continue };
        let Some((_, _, wins)) = by.iter().find(|b| b.0 == key.provider && b.1 == key.label) else { continue };
        for w in windows.iter_mut() {
            if let (Some(u), Some((_, n))) = (w.used_percent, wins.iter().find(|x| x.0 == w.label)) {
                let most = if w.limit_reached == Some(true) { 100. } else { 99. };
                w.used_percent = Some((u + f64::from(reads) * n).min(most));
            }
        }
    }
}

/// A source that reads `set` as of the report it is given; `reads`: that
/// many later reads' worth used.
pub(crate) struct Canned {
    pub set: Set,
    pub broker: Broker,
    pub reads: u32,
}

impl UsageSource for Canned {
    fn read(&self, report: &AuthStateReport, _: &AtomicBool) -> SourceRead {
        let mut read = read_at(self.set, self.broker, report.generated_at_ms.saturating_sub(NOW0));
        bump(&mut read, self.reads);
        read
    }
}
