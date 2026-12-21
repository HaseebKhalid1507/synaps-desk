//! The auth broker's read-only API (`broker`) against a fake broker on a
//! loopback socket serving what avante's real broker served (scrubbed).

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use serde_json::json;
use synaps_client::broker::fake::{self, FakeBroker, Reply, Request};
use synaps_client::broker::{
    BankedResets, Broker, BrokerError, BrokerUrl, Credits, Discover, Found, LimitStatus, Limits, ProviderKind, Severity, TokenSource,
    UsedPercent, WindowScope, config_value, discover,
};

/// What no error, `Debug` output or request but the header may hold.
const TOKEN: &str = "SENTINEL_MACHINE_TOKEN_5f2c";

fn dir(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("synaps-broker-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn token_file(d: &Path, token: &str) -> PathBuf {
    let p = d.join("machine.token");
    std::fs::write(&p, format!("{token}\n")).unwrap();
    p
}

fn broker(fake: &FakeBroker, token: &Path) -> Broker {
    Broker::new(BrokerUrl::parse(&fake.url()).unwrap(), TokenSource::File(token.to_path_buf()), Found::Setting)
}

fn avante() -> FakeBroker {
    FakeBroker::start(fake::avante(TOKEN, fake::snapshots()))
}

/// Every way `e` is shown holds none of `secrets`.
fn clean(e: &BrokerError, secrets: &[&str]) {
    for shown in [e.to_string(), format!("{e:?}"), format!("{e:#?}")] {
        for s in secrets {
            assert!(!shown.contains(s), "{s:?} in {shown:?}");
        }
    }
}

#[test]
fn the_captured_provider_list_decodes_without_its_accounts() {
    let fake = avante();
    let d = dir("caps");
    let caps = broker(&fake, &token_file(&d, TOKEN)).capabilities().unwrap();
    assert_eq!(caps.providers.len(), 26);
    assert_eq!(caps.rejected, 0);
    let configured: Vec<(&str, ProviderKind)> = caps.providers.iter().filter(|c| c.configured).map(|c| (c.key.as_str(), c.kind)).collect();
    assert_eq!(
        configured,
        [
            ("anthropic", ProviderKind::OAuth),
            ("openai-codex", ProviderKind::OAuth),
            ("groq", ProviderKind::StaticKey),
            ("cerebras", ProviderKind::StaticKey),
            ("nvidia", ProviderKind::StaticKey),
            ("openrouter", ProviderKind::StaticKey),
            ("local", ProviderKind::LocalEndpoint),
        ]
    );
    // Nothing of the accounts is kept: no identity, prefix or fingerprint.
    let kept = format!("{caps:?}");
    for s in ["SCRUBBED_IDENTITY", "SCRUBPFX", "SCRUBBED_SEAT_FINGERPRINT", "example.invalid"] {
        assert!(!kept.contains(s), "{s} kept");
    }
    assert_eq!(
        fake.requests(),
        [Request { method: "GET".into(), target: "/capabilities".into(), authorization: Some(format!("Bearer {TOKEN}")) }]
    );
}

#[test]
fn a_row_that_does_not_decode_is_counted_and_the_rest_kept() {
    let fake = FakeBroker::start(|_| {
        Reply::Json(200, json!([{"key": "groq", "name": "Groq", "kind": "static_key", "configured": true}, {"key": 7}, {"key": "x", "name": "X", "kind": "quantum"}]).to_string())
    });
    let d = dir("caps-rows");
    let caps = broker(&fake, &token_file(&d, TOKEN)).capabilities().unwrap();
    assert_eq!(caps.rejected, 1);
    assert_eq!(caps.providers[0].kind, ProviderKind::StaticKey);
    assert_eq!(caps.providers[1].kind, ProviderKind::Unknown);
    assert!(!caps.providers[1].configured);
}

/// A limit's severity in the provider's words: a word this build does not
/// know is `Other`, never an error; none said, none.
#[test]
fn a_limits_severity_decodes_and_an_unknown_word_is_other() {
    let window = |status: serde_json::Value| {
        let w = json!({"id": "seven_day", "label": "7d", "scope": {"kind": "account"}, "used_percent": {"state": "valid", "percent": 93.0}, "limit_status": status});
        serde_json::from_value::<synaps_client::broker::UsageWindow>(w).unwrap().limit_status
    };
    let sev = |s: &str| window(json!({"severity": s, "active": true})).and_then(|l| l.severity);
    assert_eq!(sev("critical"), Some(Severity::Critical));
    assert_eq!(sev("warning"), Some(Severity::Warning));
    assert_eq!(sev("normal"), Some(Severity::Normal));
    assert_eq!(sev("dire"), Some(Severity::Other));
    assert_eq!(window(json!({"name": "Fable"})), Some(LimitStatus { severity: None, active: None }));
    assert_eq!(window(serde_json::Value::Null), None);
}

/// Credits and banked resets in a shape this build does not know are
/// none: the snapshot and its windows still decode.
#[test]
fn credits_of_an_unknown_shape_are_none() {
    let snap = |credits: serde_json::Value, banked: serde_json::Value| {
        let s = json!({"schema_version": 1, "provider": "openai-codex", "account": "default", "observed_at": 5, "windows": [], "credits": credits, "banked_resets": banked});
        serde_json::from_value::<synaps_client::broker::UsageSnapshot>(s).map(|s| (s.credits, s.banked_resets))
    };
    assert_eq!(snap(json!(51884), json!("two")).unwrap(), (None, None));
    assert_eq!(snap(json!({"remaining": "lots"}), json!({"available_count": -1})).unwrap(), (None, None));
    assert_eq!(
        snap(json!({"unlimited": true}), json!({})).unwrap(),
        (Some(Credits { has_credits: None, unlimited: Some(true), remaining: None }), Some(BankedResets { available_count: None }))
    );
}

#[test]
fn the_captured_snapshots_decode_window_by_window() {
    let fake = avante();
    let d = dir("snaps");
    let b = broker(&fake, &token_file(&d, TOKEN));
    let work = b.usage_snapshot("anthropic", "work").unwrap();
    assert_eq!((work.provider.as_str(), work.account.as_str()), ("anthropic", "work"));
    assert_eq!(work.observed_at, 1796161706398);
    let shown: Vec<(&str, &WindowScope, Option<u64>, &UsedPercent)> =
        work.windows.iter().map(|w| (w.label.as_str(), &w.scope, w.duration_secs, &w.used_percent)).collect();
    assert_eq!(
        shown,
        [
            ("7d", &WindowScope::Account, Some(604800), &UsedPercent::Valid { percent: 25.0 }),
            ("7d", &WindowScope::Model { model: "fable".into() }, Some(604800), &UsedPercent::Valid { percent: 10.0 }),
        ]
    );
    let resets: Vec<Option<u64>> = work.windows.iter().map(|w| w.reset_at).collect();
    assert_eq!(resets, [Some(1796675249369), Some(1796675249369)]);
    let status: Vec<Option<LimitStatus>> = work.windows.iter().map(|w| w.limit_status.clone()).collect();
    assert_eq!(
        status,
        [
            Some(LimitStatus { severity: Some(Severity::Normal), active: Some(true) }),
            Some(LimitStatus { severity: Some(Severity::Normal), active: Some(false) }),
        ],
        "the limit's own words (its name is not decoded)"
    );
    assert_eq!(work.plan, None);
    let codex = b.usage_snapshot("openai-codex", "default").unwrap();
    assert_eq!(codex.plan.as_deref(), Some("pro"));
    assert_eq!(codex.windows[0].limit_status, None, "no words: none");
    assert_eq!(codex.limit_reached, Some(true));
    assert_eq!(codex.windows[0].limit_reached, Some(true));
    assert_eq!(codex.windows[0].label, "7d");
    assert_eq!(codex.credits, Some(Credits { has_credits: Some(true), unlimited: Some(false), remaining: Some(51884.384425) }));
    assert_eq!(codex.banked_resets, Some(BankedResets { available_count: Some(2) }));
    assert_eq!((work.credits.as_ref(), work.banked_resets.as_ref()), (None, None), "null: none");
    // The identity fields are not decoded.
    let kept = format!("{codex:?}");
    assert!(!kept.contains("SCRUBPFX") && !kept.contains("SCRUBBED_SEAT_FINGERPRINT"), "{kept}");
    let targets: Vec<String> = fake.requests().into_iter().map(|r| r.target).collect();
    assert_eq!(targets, ["/usage/snapshot?provider=anthropic&account=work", "/usage/snapshot?provider=openai-codex&account=default"]);
}

#[test]
fn a_query_value_is_percent_encoded() {
    let fake = FakeBroker::start(|_| Reply::error(404, "no"));
    let d = dir("query");
    let e = broker(&fake, &token_file(&d, TOKEN)).usage_snapshot("anthropic", "a b&c=d/é").unwrap_err();
    assert_eq!(e, BrokerError::UnknownAccount);
    assert_eq!(fake.requests()[0].target, "/usage/snapshot?provider=anthropic&account=a%20b%26c%3Dd%2F%C3%A9");
}

#[test]
fn statuses_are_classified_and_the_brokers_words_dropped() {
    let words = format!("unknown account 'work' {TOKEN} /home/SENTINEL_HOME/.synaps-cli/auth.json alice@SENTINEL.example");
    for (code, want) in [
        (400, BrokerError::Unsupported),
        (401, BrokerError::Refused),
        (403, BrokerError::Denied),
        (404, BrokerError::UnknownAccount),
        (502, BrokerError::Upstream),
        (503, BrokerError::Unavailable),
        (500, BrokerError::Status(500)),
        (418, BrokerError::Status(418)),
    ] {
        let w = words.clone();
        let fake = FakeBroker::start(move |_| Reply::error(code, &w));
        let d = dir(&format!("status-{code}"));
        let b = broker(&fake, &token_file(&d, TOKEN));
        for e in [b.capabilities().unwrap_err(), b.usage_snapshot("anthropic", "work").unwrap_err()] {
            assert_eq!(e, want, "{code}");
            clean(&e, &[TOKEN, "SENTINEL_HOME", "alice@", "unknown account"]);
        }
    }
}

#[test]
fn a_redirect_is_an_error_and_never_followed() {
    let elsewhere = FakeBroker::start(|_| Reply::Json(200, "[]".into()));
    for code in [301, 302, 307, 308] {
        let to = format!("{}/capabilities", elsewhere.url());
        let fake = FakeBroker::start(move |_| Reply::redirect(code, &to));
        let d = dir(&format!("redirect-{code}"));
        let e = broker(&fake, &token_file(&d, TOKEN)).capabilities().unwrap_err();
        assert_eq!(e, BrokerError::Redirected(code));
        clean(&e, &[TOKEN, "127.0.0.1"]);
    }
    assert!(elsewhere.requests().is_empty(), "a redirect was followed: {:?}", elsewhere.requests());
}

#[test]
fn a_body_over_the_cap_is_refused_however_it_comes() {
    let big = format!("[{}]", vec!["0"; 40_000].join(","));
    assert!(big.len() > 64 * 1024);
    let length = big.clone();
    let close = big.clone();
    let chunked = big.clone();
    let replies: Vec<(&str, fake::Boxed)> = vec![
        ("content-length", Box::new(move |_| Reply::Json(200, length.clone()))),
        ("to the close", Box::new(move |_| Reply::Raw(format!("HTTP/1.1 200 OK\r\nConnection: close\r\n\r\n{close}").into_bytes()))),
        (
            "chunked",
            Box::new(move |_| {
                let mut b = b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n".to_vec();
                for part in chunked.as_bytes().chunks(4096) {
                    b.extend(format!("{:x}\r\n", part.len()).into_bytes());
                    b.extend(part);
                    b.extend(b"\r\n");
                }
                b.extend(b"0\r\n\r\n");
                Reply::Raw(b)
            }),
        ),
    ];
    for (how, reply) in replies {
        let fake = FakeBroker::start(reply);
        let d = dir("big");
        assert_eq!(broker(&fake, &token_file(&d, TOKEN)).capabilities().unwrap_err(), BrokerError::TooLarge, "{how}");
    }
}

#[test]
fn a_chunked_or_close_delimited_body_under_the_cap_reads_whole() {
    let caps = fake::CAPABILITIES.to_string();
    let fake = FakeBroker::start(move |_| {
        let mut b = b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n".to_vec();
        for part in caps.as_bytes().chunks(700) {
            b.extend(format!("{:X};x=1\r\n", part.len()).into_bytes());
            b.extend(part);
            b.extend(b"\r\n");
        }
        b.extend(b"0\r\n\r\n");
        Reply::Raw(b)
    });
    let d = dir("chunked");
    assert_eq!(broker(&fake, &token_file(&d, TOKEN)).capabilities().unwrap().providers.len(), 26);
    let caps = fake::CAPABILITIES.to_string();
    let fake = FakeBroker::start(move |_| Reply::Raw(format!("HTTP/1.1 200 OK\r\n\r\n{caps}").into_bytes()));
    assert_eq!(broker(&fake, &token_file(&d, TOKEN)).capabilities().unwrap().providers.len(), 26);
}

#[test]
fn a_broker_that_does_not_answer_times_out_by_the_deadline() {
    let fake = FakeBroker::start(|_| Reply::Hang(Duration::from_secs(4)));
    let d = dir("hang");
    let mut b = broker(&fake, &token_file(&d, TOKEN));
    b.limits = Limits { total: Duration::from_millis(400), ..Limits::default() };
    let t0 = Instant::now();
    let e = b.capabilities().unwrap_err();
    assert_eq!(e, BrokerError::Timeout);
    assert!(t0.elapsed() < Duration::from_secs(2), "{:?}", t0.elapsed());
    // A body that stops halfway: the same deadline.
    let fake =
        FakeBroker::start(|_| Reply::RawThenHang(b"HTTP/1.1 200 OK\r\nContent-Length: 100\r\n\r\n[".to_vec(), Duration::from_secs(4)));
    let mut b = broker(&fake, &token_file(&d, TOKEN));
    b.limits = Limits { total: Duration::from_millis(400), ..Limits::default() };
    let t0 = Instant::now();
    assert_eq!(b.capabilities().unwrap_err(), BrokerError::Timeout);
    assert!(t0.elapsed() < Duration::from_secs(2));
}

/// A loopback port nothing listens on, held: a socket bound to it and never
/// listening, so no other socket can be handed it while it is held. A
/// listener bound and dropped frees its port, and a test running beside
/// this one can be handed it for its `FakeBroker` before the connect; then
/// that broker answers (Windows: `Malformed`).
fn closed_port() -> (socket2::Socket, u16) {
    let s = socket2::Socket::new(socket2::Domain::IPV4, socket2::Type::STREAM, None).unwrap();
    s.bind(&std::net::SocketAddr::from(([127, 0, 0, 1], 0)).into()).unwrap();
    let port = s.local_addr().unwrap().as_socket().unwrap().port();
    (s, port)
}

#[test]
fn nothing_listening_is_unreachable() {
    let (_held, port) = closed_port();
    let d = dir("closed");
    let b =
        Broker::new(BrokerUrl::parse(&format!("http://127.0.0.1:{port}")).unwrap(), TokenSource::File(token_file(&d, TOKEN)), Found::Local);
    let e = b.capabilities().unwrap_err();
    assert_eq!(e, BrokerError::Unreachable);
    clean(&e, &[TOKEN]);
}

#[test]
fn not_http_or_not_the_shape_is_not_understood() {
    for (what, raw) in [
        ("not http", b"SSH-2.0-OpenSSH\r\n\r\n".to_vec()),
        ("not json", b"HTTP/1.1 200 OK\r\nContent-Length: 5\r\n\r\nhello".to_vec()),
        ("cut short", b"HTTP/1.1 200 OK\r\nContent-Length: 50\r\n\r\n[".to_vec()),
    ] {
        let fake = FakeBroker::start(move |_| Reply::Raw(raw.clone()));
        let d = dir("bad");
        assert_eq!(broker(&fake, &token_file(&d, TOKEN)).capabilities().unwrap_err(), BrokerError::Malformed, "{what}");
    }
}

#[test]
fn a_snapshot_of_another_schema_or_account_is_refused() {
    let mut snaps = fake::snapshots();
    snaps["anthropic/work"]["schema_version"] = json!(2);
    snaps["anthropic/default"]["account"] = json!("work");
    snaps["openai-codex/default"]["windows"][0]["used_percent"] = json!(42);
    let fake = FakeBroker::start(fake::avante(TOKEN, snaps));
    let d = dir("schema");
    let b = broker(&fake, &token_file(&d, TOKEN));
    assert_eq!(b.usage_snapshot("anthropic", "work").unwrap_err(), BrokerError::Schema(2));
    assert_eq!(b.usage_snapshot("anthropic", "default").unwrap_err(), BrokerError::Malformed);
    assert_eq!(b.usage_snapshot("openai-codex", "default").unwrap_err(), BrokerError::Malformed);
}

#[test]
fn the_token_is_read_at_each_request_and_sent_only_in_the_header() {
    let fake = FakeBroker::start(|_| Reply::Json(200, "[]".into()));
    let d = dir("reread");
    let file = token_file(&d, TOKEN);
    let b = broker(&fake, &file);
    b.capabilities().unwrap();
    std::fs::write(&file, "SECOND_TOKEN_77").unwrap();
    b.capabilities().unwrap();
    std::fs::remove_file(&file).unwrap();
    let e = b.capabilities().unwrap_err();
    assert_eq!(e, BrokerError::TokenUnreadable);
    let auth: Vec<Option<String>> = fake.requests().into_iter().map(|r| r.authorization).collect();
    assert_eq!(auth, [Some(format!("Bearer {TOKEN}")), Some("Bearer SECOND_TOKEN_77".into())], "no request without a token");
    for r in fake.requests() {
        assert!(!r.target.contains(TOKEN) && !r.target.contains("SECOND"));
        assert_eq!(r.method, "GET");
    }
    // The broker, its token's place and its errors show no token.
    for shown in [format!("{b:?}"), format!("{b:#?}"), format!("{:?}", b.token), b.url.to_string()] {
        assert!(!shown.contains(TOKEN) && !shown.contains("SECOND_TOKEN"), "{shown}");
    }
}

#[test]
fn a_token_that_is_not_a_header_value_is_never_sent() {
    let fake = FakeBroker::start(|_| Reply::Json(200, "[]".into()));
    let d = dir("inject");
    for bad in ["tok\r\nX-Evil: 1", "tok en", "", "   \n"] {
        let file = d.join("t");
        std::fs::write(&file, bad).unwrap();
        assert_eq!(broker(&fake, &file).capabilities().unwrap_err(), BrokerError::TokenUnreadable, "{bad:?}");
    }
    assert!(fake.requests().is_empty());
}

#[test]
fn a_config_token_is_read_from_the_config_at_the_request() {
    let fake = avante();
    let d = dir("config-token");
    let config = d.join("config");
    std::fs::write(&config, format!("# auth.machine_token = old\nauth.remote_endpoint = {}\nauth.machine_token = {TOKEN}\n", fake.url()))
        .unwrap();
    let b = discover(&Discover { url: None, token_file: None, env: &|_| None, base: &d, profile: None }).unwrap();
    assert_eq!(b.found, Found::Config);
    assert_eq!(b.token, TokenSource::Config(config.clone()));
    assert_eq!(b.capabilities().unwrap().providers.len(), 26);
    assert!(!format!("{b:?}").contains(TOKEN));
    std::fs::write(&config, format!("auth.remote_endpoint = {}\n", fake.url())).unwrap();
    assert_eq!(b.capabilities().unwrap_err(), BrokerError::TokenUnreadable);
}

#[test]
fn urls_parse_as_http_host_and_port_only() {
    let ok = |u: &str| BrokerUrl::parse(u).map(|b| b.to_string());
    assert_eq!(ok("http://192.168.1.187:8181"), Ok("192.168.1.187:8181".into()));
    assert_eq!(ok(" HTTP://Avante.local:8181/ "), Ok("avante.local:8181".into()));
    assert_eq!(ok("http://jade"), Ok("jade:80".into()));
    assert_eq!(ok("http://[::1]:8181"), Ok("[::1]:8181".into()));
    assert_eq!(ok("https://jade.jade:8181"), Err(BrokerError::Https));
    for bad in [
        "jade:8181",
        "ftp://jade",
        "http://",
        "http://user:pw@jade:8181",
        "http://jade:8181/capabilities",
        "http://jade:8181?x=1",
        "http://jade:8181#f",
        "http://jade:0",
        "http://jade:65536",
        "http://jade:81x",
        "http://ja de:8181",
        "http://jade\r\nX: y:8181",
        "http://[::1",
        "http://[zz]:8181",
    ] {
        assert_eq!(ok(bad), Err(BrokerError::BadUrl), "{bad:?}");
    }
}

#[test]
fn config_values_read_as_synaps_reads_them() {
    let c = "# auth.remote_endpoint = http://old:1\nauth.remote_endpoint = http://a:1\n  auth.remote_endpoint=http://b:2  \nauth.machine_token =\n";
    assert_eq!(config_value(c, "auth.remote_endpoint"), Some("http://b:2"));
    assert_eq!(config_value(c, "auth.machine_token"), None);
    assert_eq!(config_value(c, "model"), None);
}

#[test]
fn a_broker_is_found_in_order() {
    let d = dir("discover");
    let tok = token_file(&d, TOKEN);
    let none = |_: &str| -> Option<String> { None };
    let at = |base: &Path, url: Option<&str>, file: Option<&Path>, env: &dyn Fn(&str) -> Option<String>, profile: Option<&str>| {
        discover(&Discover { url, token_file: file, env, base, profile })
    };
    // Nothing: no broker.
    let empty = dir("discover-empty");
    assert_eq!(at(&empty, None, None, &none, None).unwrap_err(), BrokerError::NotFound);
    // A local broker's token file.
    std::fs::create_dir_all(empty.join("broker")).unwrap();
    std::fs::write(empty.join("broker/machine.token"), TOKEN).unwrap();
    let local = at(&empty, None, None, &none, None).unwrap();
    assert_eq!((local.found, local.url.to_string()), (Found::Local, "127.0.0.1:8181".into()));
    assert_eq!(local.token, TokenSource::File(empty.join("broker/machine.token")));
    // The synaps config beats it; the profile's when it has one.
    std::fs::write(empty.join("config"), format!("auth.remote_endpoint = http://192.168.1.187:8181\nauth.machine_token = {TOKEN}\n"))
        .unwrap();
    let config = at(&empty, None, None, &none, None).unwrap();
    assert_eq!((config.found, config.url.to_string()), (Found::Config, "192.168.1.187:8181".into()));
    std::fs::create_dir_all(empty.join("work")).unwrap();
    std::fs::write(empty.join("work/config"), format!("auth.remote_endpoint = http://jade:8181\nauth.machine_token = {TOKEN}\n")).unwrap();
    assert_eq!(at(&empty, None, None, &none, Some("work")).unwrap().url.to_string(), "jade:8181");
    assert_eq!(at(&empty, None, None, &none, Some("other")).unwrap().url.to_string(), "192.168.1.187:8181");
    assert_eq!(at(&empty, None, None, &none, Some("../work")).unwrap().url.to_string(), "192.168.1.187:8181");
    // The environment beats the config.
    let file = tok.display().to_string();
    let env = move |k: &str| match k {
        "SYNAPS_BROKER_URL" => Some("http://env-host:9000".to_string()),
        "SYNAPS_BROKER_TOKEN_FILE" => Some(file.clone()),
        _ => None,
    };
    let e = at(&empty, None, None, &env, None).unwrap();
    assert_eq!((e.found, e.url.to_string(), e.token.clone()), (Found::Env, "env-host:9000".into(), TokenSource::File(tok.clone())));
    // The desk's setting beats them all.
    let s = at(&empty, Some("http://setting-host:1234"), Some(&tok), &env, None).unwrap();
    assert_eq!((s.found, s.url.to_string()), (Found::Setting, "setting-host:1234".into()));
    // A broken one is its error, not the next one.
    assert_eq!(at(&empty, Some("http://setting-host:1234"), None, &env, None).unwrap_err(), BrokerError::NoTokenFile);
    assert_eq!(at(&empty, Some("https://setting-host"), Some(&tok), &env, None).unwrap_err(), BrokerError::Https);
    let url_only = |k: &str| (k == "SYNAPS_BROKER_URL").then(|| "http://env-host:9000".to_string());
    assert_eq!(at(&empty, None, None, &url_only, None).unwrap_err(), BrokerError::NoTokenFile);
    std::fs::write(empty.join("config"), "auth.remote_endpoint = http://192.168.1.187:8181\n").unwrap();
    assert_eq!(at(&empty, None, None, &none, None).unwrap_err(), BrokerError::ConfigNoToken);
    std::fs::write(empty.join("config"), format!("auth.remote_endpoint = 192.168.1.187\nauth.machine_token = {TOKEN}\n")).unwrap();
    assert_eq!(at(&empty, None, None, &none, None).unwrap_err(), BrokerError::BadUrl);
    // Blank values are none.
    let blank = |_: &str| Some("  ".to_string());
    std::fs::remove_file(empty.join("config")).unwrap();
    assert_eq!(at(&empty, Some(" "), None, &blank, None).unwrap().found, Found::Local);
}

#[test]
fn every_error_reads_in_fixed_words() {
    let all = [
        BrokerError::NotFound,
        BrokerError::BadUrl,
        BrokerError::Https,
        BrokerError::NoTokenFile,
        BrokerError::ConfigNoToken,
        BrokerError::TokenUnreadable,
        BrokerError::Unreachable,
        BrokerError::Timeout,
        BrokerError::Refused,
        BrokerError::Denied,
        BrokerError::UnknownAccount,
        BrokerError::Unsupported,
        BrokerError::Unavailable,
        BrokerError::Upstream,
        BrokerError::Status(418),
        BrokerError::Redirected(302),
        BrokerError::TooLarge,
        BrokerError::Malformed,
        BrokerError::Schema(2),
        BrokerError::BrokerChanged,
    ];
    let mut seen = std::collections::HashSet::new();
    for e in all {
        let s = e.to_string();
        assert!(!s.is_empty() && seen.insert(s.clone()), "{s}");
        clean(&e, &[TOKEN]);
    }
}

/// Shady #139 P1: an endpoint and a token are read from one version of the
/// config, at each request. The config replaced whole (a new file renamed
/// over it, as an editor writes it) with another broker and its token:
/// (a) between discovery and the first request, (b) while the provider
/// list is in flight, before the snapshots. The broker found is refused
/// (`BrokerChanged`); looked for again, the new one is read with its own
/// token. Neither broker ever gets the other's token; a rotation at the
/// same endpoint is still followed.
#[test]
fn a_config_switch_never_sends_one_brokers_token_to_the_other() {
    const A_TOKEN: &str = "SENTINEL_A_TOKEN_71d0";
    const B_TOKEN: &str = "SENTINEL_B_TOKEN_93e4";
    let d = dir("switch");
    let switch = {
        let d = d.clone();
        move |url: &str, token: &str| {
            let tmp = d.join("config.next");
            std::fs::write(&tmp, format!("auth.remote_endpoint = {url}\nauth.machine_token = {token}\n")).unwrap();
            std::fs::rename(&tmp, d.join("config")).unwrap();
        }
    };
    let find = |d: &Path| discover(&Discover { url: None, token_file: None, env: &|_| None, base: d, profile: None }).unwrap();
    let b = FakeBroker::start(fake::avante(B_TOKEN, fake::snapshots()));
    let leaked = |f: &FakeBroker, other: &str| f.requests().iter().any(|r| r.authorization.as_deref().is_some_and(|h| h.contains(other)));

    // (a) Between discovery and the first request.
    let a = FakeBroker::start(fake::avante(A_TOKEN, fake::snapshots()));
    switch(&a.url(), A_TOKEN);
    let found = find(&d);
    assert_eq!(found.url, BrokerUrl::parse(&a.url()).unwrap());
    switch(&b.url(), B_TOKEN);
    let e = found.capabilities().unwrap_err();
    assert_eq!(e, BrokerError::BrokerChanged, "(a) the config names another broker by now");
    clean(&e, &[A_TOKEN, B_TOKEN]);
    assert!(a.requests().is_empty() && b.requests().is_empty(), "(a) nothing sent: {:?} {:?}", a.requests(), b.requests());
    let again = find(&d);
    assert_eq!(again.capabilities().unwrap().providers.len(), 26, "(a) looked for again: B, with B's token");
    assert_eq!(b.requests().len(), 1);

    // (b) While A answers the provider list.
    let (to, answer) = (b.url(), fake::avante(A_TOKEN, fake::snapshots()));
    let on_list = switch.clone();
    let a = FakeBroker::start(move |r| {
        if r.target == "/capabilities" {
            on_list(&to, B_TOKEN);
        }
        answer(r)
    });
    switch(&a.url(), A_TOKEN);
    let found = find(&d);
    assert_eq!(found.capabilities().unwrap().providers.len(), 26, "(b) the list, from A with A's token");
    let e = found.usage_snapshot("anthropic", "work").unwrap_err();
    assert_eq!(e, BrokerError::BrokerChanged, "(b) the snapshot: the config names B by now");
    clean(&e, &[A_TOKEN, B_TOKEN]);
    assert_eq!(a.requests().len(), 1, "(b) A gets the list only: {:?}", a.requests());
    assert!(!format!("{found:?}").contains(A_TOKEN) && !format!("{found:?}").contains(B_TOKEN));

    assert!(!leaked(&a, B_TOKEN) && !leaked(&b, A_TOKEN), "a token went to the other broker");

    // A rotation at the same endpoint: the new token, at the next request.
    let any = FakeBroker::start(|_| Reply::Json(200, fake::CAPABILITIES.to_string()));
    switch(&any.url(), "SENTINEL_ROTATED_1");
    let found = find(&d);
    found.capabilities().unwrap();
    switch(&any.url(), "SENTINEL_ROTATED_2");
    found.capabilities().unwrap();
    let sent: Vec<Option<String>> = any.requests().into_iter().map(|r| r.authorization).collect();
    assert_eq!(sent, [Some("Bearer SENTINEL_ROTATED_1".to_string()), Some("Bearer SENTINEL_ROTATED_2".to_string())]);
    // The endpoint gone from the config, or not a URL: changed, nothing sent.
    for text in [
        String::new(),
        "auth.machine_token = SENTINEL_ROTATED_3\n".into(),
        "auth.remote_endpoint = ftp://x\nauth.machine_token = SENTINEL_ROTATED_3\n".into(),
    ] {
        std::fs::write(d.join("config"), text).unwrap();
        let e = found.capabilities().unwrap_err();
        assert_eq!(e, BrokerError::BrokerChanged);
        clean(&e, &["SENTINEL_ROTATED"]);
    }
    assert_eq!(any.requests().len(), 2);
}

/// Shady #139 P2: a chunk size the broker controls is bounded by what is
/// left of the cap before it is added to anything. After a one-byte chunk,
/// sizes at and near `usize::MAX` (and past it) are refused, not
/// overflowed, at the production cap and at small ones; a chunk that
/// fills the cap exactly reads, one byte more is too large.
#[test]
fn a_chunk_size_near_the_largest_is_refused_not_overflowed() {
    let reply = |text: String| move |_: &Request| Reply::Raw(text.clone().into_bytes());
    let head = "HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n";
    let huge = [
        format!("{:x}", usize::MAX),
        format!("{:x}", usize::MAX - 1),
        format!("{:x}", usize::MAX - 64 * 1024),
        format!("{:x}", usize::MAX / 2 + 1),
        format!("{:x}", usize::MAX / 2),
    ];
    for cap in [64 * 1024, 16, 1] {
        for size in &huge {
            for tail in ["X", "X\r\n0\r\n\r\n", ""] {
                let fake = FakeBroker::start(reply(format!("{head}1\r\n[\r\n{size}\r\n{tail}")));
                let d = dir("huge-chunk");
                let mut b = broker(&fake, &token_file(&d, TOKEN));
                b.limits.max_body = cap;
                assert_eq!(b.capabilities().unwrap_err(), BrokerError::TooLarge, "cap {cap}, size {size}, tail {tail:?}");
            }
        }
        // Past usize: not a size.
        let fake = FakeBroker::start(reply(format!("{head}1\r\n[\r\n1{}\r\nX", "0".repeat(16))));
        let d = dir("huge-chunk");
        let mut b = broker(&fake, &token_file(&d, TOKEN));
        b.limits.max_body = cap;
        assert_eq!(b.capabilities().unwrap_err(), BrokerError::Malformed, "cap {cap}: 17 hex digits");
    }
    // At the cap exactly (16 bytes, read whole: not a list, so not
    // understood), and one byte over it.
    for (second, want) in [("f", BrokerError::Malformed), ("10", BrokerError::TooLarge)] {
        let n = usize::from_str_radix(second, 16).unwrap();
        let fake = FakeBroker::start(reply(format!("{head}1\r\n[\r\n{second}\r\n{}\r\n0\r\n\r\n", "1".repeat(n))));
        let d = dir("cap-chunk");
        let mut b = broker(&fake, &token_file(&d, TOKEN));
        b.limits.max_body = 16;
        assert_eq!(b.capabilities().unwrap_err(), want, "1 + {n} bytes at a 16-byte cap");
    }
    // A chunk not followed by its CRLF is not read past.
    let fake = FakeBroker::start(reply(format!("{head}2\r\n[]XX0\r\n\r\n")));
    let d = dir("chunk-crlf");
    assert_eq!(broker(&fake, &token_file(&d, TOKEN)).capabilities().unwrap_err(), BrokerError::Malformed, "no CRLF after the chunk");
}
