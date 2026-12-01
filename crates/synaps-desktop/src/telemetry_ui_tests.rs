//! Settings, Usage and the rail over synaps-dash's socket (`telemetry.rs`),
//! for a daemon on another machine, its socket forwarded (the launcher's
//! `$SYNAPS_TELEMETRY_SOCKET`): its config read and written there, its
//! gate's refusals said on the page, and Usage and today's spend from its
//! store. The socket is a fake one on this machine
//! (`telemetry::fake::Server`).

use gpui_kit::TestAppContext;
use serde_json::{Value, json};

use super::settings_continuity_tests::{NARROW, Page, changed, click, drawn, edit, find, page, wheel_to};
use super::settle;
use crate::telemetry::fake::{self, Server};
use crate::telemetry::{self, Via};

const VERSION: &str = "0.13.0";
const FILE: &str = "~/.synaps-cli/config";

/// Settings for daemon pid 7 on another machine (no entry in this
/// machine's registry), its forwarded socket answering `info` as `hello`
/// over the config `values`: found, then read as Settings asks.
fn remote(cx: &mut TestAppContext, name: &str, hello: Value, values: Value) -> (Page, Server) {
    let s = Server::new(name, hello, values);
    let found = telemetry::find(&s.path, Via::Env).expect("the forward answers info");
    let pg = page(cx, &format!("socket-{name}"), NARROW);
    changed(cx, &pg, |v| {
        v.model.daemon = Some(crate::model::Daemon { version: VERSION.into(), profile: None, pid: 7 });
        v.model.conn = crate::model::ConnState::Connected(VERSION.into());
        v.dash.local = Some(Err("no registry entry on this machine has its pid 7".into()));
        v.dash.telemetry = Some(Ok(found));
        let g = v.model.daemon_gen;
        v.dash.found_now(g);
        v.dash.under_way(false, false);
    });
    pg.view.update(cx, |v, cx| v.ask_config(cx));
    settle(cx, pg.w, 8);
    (pg, s)
}

fn gate(cx: &mut TestAppContext, pg: &Page) -> Result<(), String> {
    pg.view.read_with(cx, |v, _| v.config_gate())
}

/// A remote daemon's config over its socket: `info` then `config.get`
/// on a connection, its values shown, the gate open (its config says
/// `remote_config = on`); a field edited is `config.set` there, held and
/// shown. Red: a gate that still asks where the daemon runs.
#[gpui_kit::test]
fn a_remote_daemons_config_reads_and_writes_over_its_socket(cx: &mut TestAppContext) {
    let (pg, s) = remote(cx, "rw", fake::hello(7, None, VERSION, "on"), json!({"bash_timeout": "120", "cache_ttl": "5m"}));
    let w = pg.w;
    assert_eq!(gate(cx, &pg), Ok(()), "the gate is open for a daemon on another machine");
    let methods = s.methods();
    assert_eq!(methods[..3], ["info", "info", "config.get"], "the find's info, then a read: info and config.get");
    click(cx, w, "settings-index 3");
    assert!(drawn(cx, w, &format!("group-line 3 = {FILE} · saved through synaps-dash")), "DAEMON CONFIG, writable");
    find(cx, w, "bash_timeout");
    assert!(drawn(cx, w, "field-bash_timeout = 120"), "the remote's value");
    edit(cx, w, "field-bash_timeout", "300");
    assert_eq!(s.sets(), [json!({"key": "bash_timeout", "value": "300"})], "config.set, over the socket");
    assert_eq!(s.holds("bash_timeout"), json!("300"), "held there");
    assert!(drawn(cx, w, "field-bash_timeout = 300"), "shown");
    find(cx, w, "cache_ttl");
    click(cx, w, "choice cache_ttl auto");
    assert_eq!(s.sets()[1], json!({"key": "cache_ttl", "value": null}), "auto: unset, null");
    assert_eq!(s.holds("cache_ttl"), Value::Null);
    // The forward gone: lost, read-only, said.
    drop(s);
    pg.view.update(cx, |v, cx| v.ask_config(cx));
    settle(cx, w, 8);
    pg.view.read_with(cx, |v, _| {
        assert!(
            matches!(&v.dash.answer, crate::views::Answer::Down(crate::dash::Fail::Unreachable(e)) if e.contains("synaps-telemetry.sock")),
            "{:?}",
            v.dash.answer
        );
    });
    assert!(gate(cx, &pg).is_err(), "closed");
}

/// The daemon's config says no (`remote_config` off): its values are
/// shown, read-only, and the page says why; nothing is sent. Red: a gate
/// that ignores `info.config_set`.
#[gpui_kit::test]
fn writes_off_on_the_daemon_are_read_only_and_say_why(cx: &mut TestAppContext) {
    let (pg, s) = remote(cx, "off", fake::hello(7, None, VERSION, "off"), json!({"bash_timeout": "120"}));
    let w = pg.w;
    assert_eq!(gate(cx, &pg), Err(telemetry::WRITES_OFF.into()));
    click(cx, w, "settings-index 3");
    assert!(drawn(cx, w, &format!("group-line 3 = {FILE} · CONFIG read-only: {}", telemetry::WRITES_OFF)), "why, on the page");
    wheel_to(cx, w, "locked bash_timeout = 120");
    assert!(drawn(cx, w, "locked bash_timeout = 120") && !drawn(cx, w, "field-bash_timeout"), "its value, read-only");
    click(cx, w, "locked bash_timeout = 120");
    assert!(s.sets().is_empty(), "nothing sent");
}

/// A socket serving another daemon (another pid, or the same pid at
/// another version): none of its config is shown as this daemon's, and
/// the gate says whose it is. Red: `config_of` without the socket's `info`.
#[gpui_kit::test]
fn a_socket_for_another_daemon_shows_none_of_its_config(cx: &mut TestAppContext) {
    for (name, hello, whose) in [
        ("pid", fake::hello(8, None, VERSION, "on"), "the dash serves pid 8 (default), not this daemon".to_string()),
        (
            "version",
            fake::hello(7, None, "0.12.0", "on"),
            "synaps-telemetry serves pid 7 (default) version 0.12.0, this daemon says 0.13.0".to_string(),
        ),
        ("profile", fake::hello(7, Some("work"), VERSION, "on"), "the dash serves pid 7 (work), not this daemon".to_string()),
    ] {
        let (pg, s) = remote(cx, &format!("other-{name}"), hello, json!({"bash_timeout": "120"}));
        let (shown, foreign) = pg.view.read_with(cx, |v, _| (v.shown_config().is_some(), v.config_foreign()));
        assert!(!shown, "{name}: not shown");
        assert_eq!(foreign.as_deref(), Some(whose.as_str()), "{name}");
        assert!(gate(cx, &pg).is_err(), "{name}: closed");
        click(cx, pg.w, "settings-index 3");
        assert!(drawn(cx, pg.w, &format!("group-line 3 = values unknown · {whose}")), "{name}: said");
        assert!(s.sets().is_empty());
    }
}

/// A write the daemon's synaps-dash refuses (its lock held) says so under
/// the row, in its words, the value as it was.
#[gpui_kit::test]
fn a_refused_write_says_the_sockets_words(cx: &mut TestAppContext) {
    let (pg, s) = remote(cx, "refused", fake::hello(7, None, VERSION, "on"), json!({"bash_timeout": "120"}));
    let w = pg.w;
    s.with(|s| s.refuse = Some(("conflict".into(), "the config lock is held by another writer".into())));
    find(cx, w, "bash_timeout");
    edit(cx, w, "field-bash_timeout", "300");
    assert_eq!(s.sets().len(), 1, "sent");
    assert!(drawn(cx, w, "refused bash_timeout = the config lock is held by another writer"), "its words, under the row");
    assert!(drawn(cx, w, "field-bash_timeout = 120"), "the value as it was");
    assert_eq!(gate(cx, &pg), Ok(()), "a refusal is an answer: still open");
}

/// Usage and the rail's spend today from the socket's store (the demo's,
/// served by method): the board loaded, today's spend the unfiltered
/// summary's, every question over the socket.
#[gpui_kit::test]
fn usage_and_todays_spend_come_over_the_socket(cx: &mut TestAppContext) {
    let (pg, s) = remote(cx, "usage", fake::hello(7, None, VERSION, "off"), json!({}));
    pg.view.update(cx, |v, _| v.usage.live = true);
    pg.view.update(cx, |v, cx| v.open_view(crate::tabs::Kind::Usage, cx));
    settle(cx, pg.w, 8);
    let all: Value = serde_json::from_str(include_str!("../fixtures/usage/all.json")).unwrap();
    pg.view.read_with(cx, |v, _| {
        assert_eq!(v.usage.error, None);
        let board = v.usage.board.as_ref().expect("Usage's board, from the socket");
        assert_eq!(board.hosts, ["avante", "bella", "jade"]);
        assert_eq!(v.dash.today, all["summary"]["now"]["spend_today"].as_f64(), "today's spend");
    });
    let methods = s.methods();
    for m in ["telemetry.summary", "telemetry.spend", "telemetry.sessions", "telemetry.health"] {
        assert!(methods.iter().any(|x| x == m), "{m} asked: {methods:?}");
    }
    assert!(methods.iter().all(|m| m == "info" || m == "config.get" || m.starts_with("telemetry.")), "{methods:?}");
}
