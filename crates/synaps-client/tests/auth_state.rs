//! `AuthState` (`synaps auth state`) against SynapsCLI's wire shape
//! (origin/dev `013d1c4`): a report captured from a real daemon, one with
//! every nested type, a newer daemon's fields and kinds, rows that do not
//! decode, the query's encoding, and an older daemon's reply.

use serde_json::{Value, json};
use synaps_client::auth_state::{
    AccountFailureKind, AuthStateQuery, AuthStateReport, CooldownReason, IdentityKind, SelectionFailureKind, predates_auth_state,
};
use synaps_client::protocol::{ClientFrame, DaemonFrame, decode_frame};

fn fixture(name: &str) -> String {
    std::fs::read_to_string(format!("{}/tests/fixtures/{name}", env!("CARGO_MANIFEST_DIR"))).unwrap()
}

fn report(line: &str) -> (AuthStateReport, usize) {
    match decode_frame(line.trim()).unwrap() {
        DaemonFrame::AuthState { report, rejected } => (*report, rejected),
        other => panic!("not an auth_state frame: {other:?}"),
    }
}

/// The reply avante's daemon (0.12.0) gave a control connection's
/// `{"type":"auth_state","clear":false}`, labels and the store's path
/// scrubbed: it decodes whole, and encodes back to what came.
#[test]
fn a_real_daemons_report_decodes_whole_and_encodes_back() {
    let line = fixture("auth_state_avante.json");
    let (r, rejected) = report(&line);
    assert_eq!(rejected, 0);
    assert!(r.live && r.broker_active);
    assert_eq!(r.schema_version, synaps_client::auth_state::AUTH_STATE_SCHEMA_VERSION);
    let who: Vec<(&str, &str)> = r.accounts.iter().map(|a| (a.provider.as_str(), a.label.as_str())).collect();
    assert_eq!(who, [("anthropic", "default"), ("anthropic", "work"), ("openai-codex", "default")]);
    assert!(r.accounts.iter().all(|a| a.identity == IdentityKind::Stable && a.access_expires_ms.is_some()));
    assert!(r.accounts[0].last_usage.as_ref().is_some_and(|u| u.failure.is_none()));
    assert!(r.accounts[1].last_refresh.is_some());
    assert!(r.accounts[2].last_usage.is_none(), "codex: not read yet");
    let picks: Vec<(&str, &str)> =
        r.selections.iter().map(|s| (s.model.as_deref().unwrap_or_default(), s.chosen.as_deref().unwrap_or_default())).collect();
    assert_eq!(picks, [("claude-opus-5-5", "work"), ("claude-sonnet-5-5", "work"), ("claude-fable-5-2", "work")]);
    let sent: Value = serde_json::from_str(line.trim()).unwrap();
    assert_eq!(serde_json::to_value(&r).unwrap(), sent["report"], "the same shape back, field for field");
}

/// Every nested type SynapsCLI's own wire and report tests build (cooldowns
/// of the account and of one model, a failed read with its status and
/// Retry-After, a refresh hold, failed and vend-failed selections, a
/// `clear`'s list) decodes and encodes back unchanged.
#[test]
fn every_nested_type_decodes_and_encodes_back() {
    let line = fixture("auth_state_full.json");
    let (r, rejected) = report(&line);
    assert_eq!(rejected, 0);
    assert_eq!(r.accounts.len(), 3);
    let c5 = &r.accounts[0];
    assert_eq!(c5.cooldown.as_ref().map(|c| c.reason), Some(CooldownReason::AnthropicQuotaExhausted));
    let f = c5.last_usage.as_ref().and_then(|u| u.failure.as_ref()).unwrap();
    assert_eq!((f.kind, f.http_status, f.retry_after_s), (AccountFailureKind::UsageRateLimited, Some(429), Some(120)));
    let c6 = &r.accounts[1];
    assert_eq!(c6.identity, IdentityKind::Rotating);
    assert_eq!(c6.model_cooldowns[0].model.as_deref(), Some("claude-fable-5"));
    assert_eq!(c6.refresh_hold.as_ref().map(|h| h.failure.kind), Some(AccountFailureKind::RefreshRejected));
    let s = &r.selections;
    assert_eq!(s[0].failure.as_ref().map(|f| f.kind), Some(SelectionFailureKind::UsageReadFailed));
    let cooling = &s[1].failure.as_ref().unwrap().accounts[0];
    assert!(cooling.cooling_down && cooling.cooldown_model.as_deref() == Some("claude-fable-5"));
    assert_eq!(s[2].vend_failure.as_ref().map(|f| f.kind), Some(AccountFailureKind::RefreshTransient));
    assert_eq!(s[2].model, None, "any model");
    assert_eq!(r.cleared, ["anthropic:b"]);
    let sent: Value = serde_json::from_str(line.trim()).unwrap();
    assert_eq!(serde_json::to_value(&r).unwrap(), sent["report"]);
}

/// A newer daemon: fields this build does not know, at every level, are
/// ignored; kinds it does not know read as `unknown` (a cooldown reason as
/// `other`), and the report is kept whole.
#[test]
fn a_newer_daemons_fields_are_ignored_and_its_kinds_read_unknown() {
    let mut v: Value = serde_json::from_str(fixture("auth_state_full.json").trim()).unwrap();
    v["seq"] = json!(9);
    v["report"]["usage"] = json!({"anthropic:claude5": {"five_hour": 12.5}});
    let a = &mut v["report"]["accounts"][0];
    a["plan"] = json!("max");
    a["identity"] = json!("per_org");
    a["cooldown"]["reason"] = json!("sk-ant-oat01-raw");
    a["cooldown"]["source"] = json!("broker");
    a["last_usage"]["failure"]["kind"] = json!("usage_brand_new");
    a["last_usage"]["failure"]["body"] = json!("ignored");
    let s = &mut v["report"]["selections"][0];
    s["strategy"] = json!("lowest_utilization");
    s["failure"]["kind"] = json!("brand_new_headline");
    s["failure"]["accounts"][0]["kind"] = json!("usage_brand_new");
    s["failure"]["accounts"][0]["window"] = json!("five_hour");
    let (r, rejected) = report(&v.to_string());
    assert_eq!(rejected, 0, "no row lost to a field or a kind");
    assert_eq!(r.accounts.len(), 3);
    let a = &r.accounts[0];
    assert_eq!(a.identity, IdentityKind::Unknown);
    assert_eq!(a.cooldown.as_ref().unwrap().reason, CooldownReason::Other);
    assert_eq!(a.last_usage.as_ref().unwrap().failure.as_ref().unwrap().kind, AccountFailureKind::Unknown);
    let f = r.selections[0].failure.as_ref().unwrap();
    assert_eq!((f.kind, f.accounts[0].kind), (SelectionFailureKind::Unknown, AccountFailureKind::Unknown));
    assert_eq!(r.accounts[1].identity, IdentityKind::Rotating, "known kinds untouched");
}

/// A row that does not decode is skipped and counted; the rest stay. A
/// report that is not one at all is a malformed `auth_state` frame, not
/// a frame this client does not know.
#[test]
fn a_row_that_does_not_decode_is_skipped_and_counted() {
    let mut v: Value = serde_json::from_str(fixture("auth_state_avante.json").trim()).unwrap();
    v["report"]["accounts"][1] = json!({"label": "no provider", "identity": "stable"});
    v["report"]["selections"][2]["at_ms"] = json!("yesterday");
    let (r, rejected) = report(&v.to_string());
    assert_eq!(rejected, 2);
    assert_eq!(r.accounts.iter().map(|a| a.provider.as_str()).collect::<Vec<_>>(), ["anthropic", "openai-codex"]);
    assert_eq!(r.selections.len(), 2);
    for bad in [
        json!({"type": "auth_state"}),
        json!({"type": "auth_state", "report": []}),
        json!({"type": "auth_state", "report": {"live": true}}),
    ] {
        match decode_frame(&bad.to_string()).unwrap() {
            DaemonFrame::Malformed { kind, .. } => assert_eq!(kind, "auth_state"),
            other => panic!("{bad}: {other:?}"),
        }
    }
}

/// The query as SynapsCLI encodes `ClientFrame::AuthState(query)` (a
/// newtype variant: the query's fields beside `type`), and as its daemon
/// decodes it: `clear` always present, an absent filter omitted.
#[test]
fn the_query_encodes_as_synapscli_does() {
    let frame = |q: AuthStateQuery| serde_json::to_value(ClientFrame::AuthState(q)).unwrap();
    assert_eq!(frame(AuthStateQuery::default()), json!({"type": "auth_state", "clear": false}));
    let q = AuthStateQuery { provider: Some("anthropic".into()), account: Some("b".into()), clear: true };
    assert_eq!(frame(q.clone()), json!({"type": "auth_state", "provider": "anthropic", "account": "b", "clear": true}));
    let back: AuthStateQuery = serde_json::from_value(json!({"provider": "anthropic", "account": "b", "clear": true})).unwrap();
    assert_eq!(back, q);
    assert_eq!(
        format!("{:?}", ClientFrame::AuthState(AuthStateQuery::default())),
        "AuthState(AuthStateQuery { provider: None, account: None, clear: false })"
    );
}

/// An older daemon decodes a `ClientFrame` without the variant, fails, and
/// answers `format!("malformed frame: {e}")` (daemon/conn.rs `Read::Bad`).
/// That reply, and no other error, means it predates `AuthState`.
#[test]
fn predates_matches_an_old_daemons_decode_error_and_nothing_else() {
    #[derive(serde::Deserialize)]
    #[serde(tag = "type", rename_all = "snake_case")]
    #[allow(dead_code)]
    enum OldClientFrame {
        Hello(Value),
        Ping,
        Sessions,
        CatalogPage { req: u64 },
        Rename { session_id: String },
        Bye,
    }
    for q in [AuthStateQuery::default(), AuthStateQuery { provider: Some("anthropic".into()), account: Some("b".into()), clear: true }] {
        let line = serde_json::to_string(&ClientFrame::AuthState(q)).unwrap();
        let err = serde_json::from_str::<OldClientFrame>(&line).err().expect("an old daemon cannot decode it");
        let reply = format!("malformed frame: {err}");
        assert!(predates_auth_state(&reply), "{reply}");
        assert!(reply.contains("catalog_page"), "its list of the frames it knows names others: {reply}");
    }
    for other in [
        "auth state: unknown account `zzz`",
        "malformed frame: expected value at line 1 column 1",
        "malformed frame: unknown variant `auth_status`, expected one of `hello`, `ping`",
        "malformed frame: unknown variant `catalog_page`, expected one of `hello`, `auth_state`",
        "malformed frame: missing field `clear`",
        "control frames are not accepted on an attached connection",
        "",
    ] {
        assert!(!predates_auth_state(other), "{other:?}");
    }
}
