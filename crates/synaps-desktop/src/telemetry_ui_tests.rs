//! Settings, Usage and the rail over synaps-dash's socket (`telemetry.rs`),
//! for a daemon on another machine, its socket forwarded (the launcher's
//! `$SYNAPS_TELEMETRY_SOCKET`): its config read and written there, its
//! gate's refusals said on the page, and Usage and today's spend from its
//! store. The socket is a fake one on this machine
//! (`telemetry::fake::Server`).

use gpui_kit::TestAppContext;
use serde_json::{Value, json};

use std::path::Path;

use super::settings_continuity_tests::{NARROW, Page, changed, click, drawn, edit, find, page, wheel_to, window};
use super::settle;
use crate::dash::Source;
use crate::tabs::Kind;
use crate::telemetry::fake::{self, Server};
use crate::telemetry::{self, Via};
use crate::views::{Answer, Sees};

const VERSION: &str = "0.13.0";
const FILE: &str = "~/.synaps-cli/config";

/// Settings for daemon pid 7 on another machine (no entry in this
/// machine's registry), its forwarded socket answering `info` as `hello`
/// over the config `values`: found, then read as Settings asks.
fn remote(cx: &mut TestAppContext, name: &str, hello: Value, values: Value) -> (Page, Server) {
    socket_page(cx, name, false, hello, values)
}

/// [`remote`], or (`local`) for daemon pid 7 on this machine, its run
/// dir's socket.
fn socket_page(cx: &mut TestAppContext, name: &str, local: bool, hello: Value, values: Value) -> (Page, Server) {
    let s = Server::new(name, hello, values);
    let found = telemetry::find(&s.path, if local { Via::RunDir } else { Via::Env }).expect("the socket answers info");
    let pg = page(cx, &format!("socket-{name}"), NARROW);
    changed(cx, &pg, |v| {
        v.model.daemon = Some(crate::model::Daemon { version: VERSION.into(), profile: None, pid: 7 });
        v.model.conn = crate::model::ConnState::Connected(VERSION.into());
        v.dash.local = if local { Some(Ok(())) } else { Some(Err("no registry entry on this machine has its pid 7".into())) };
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

// ── a write's own connection (Shady #135 P1) ─────────────────────────────

/// Its connection's `info` (as it opened, before anything is sent) after a
/// read proved the daemon: another daemon at the socket (another pid,
/// profile or version: a restart, a forward repointed), or writes off
/// there (the extension reloaded, `remote_config` off), Settings open
/// throughout. Nothing is sent; another daemon's config is not shown as
/// this one's, and no receipt is kept; the gate closes, and the page says
/// why: a forwarded daemon's values unknown, whose they are; a daemon
/// here's read from its local file, read-only, the gate's why. A window for
/// a daemon here and one forwarded alike. Red: a write sent on whatever
/// answers, the gate as the read left it.
#[gpui_kit::test]
fn a_write_goes_only_where_its_own_connection_serves_this_daemon(cx: &mut TestAppContext) {
    for local in [false, true] {
        for (name, now, why, forwarded) in [
            (
                "pid",
                fake::hello(8, None, VERSION, "on"),
                "synaps-dash's socket serves pid 8 (default), not this daemon's pid 7 (default)",
                "values unknown · the dash serves pid 8 (default), not this daemon",
            ),
            (
                "profile",
                fake::hello(7, Some("work"), VERSION, "on"),
                "synaps-dash's socket serves pid 7 (work), not this daemon's pid 7 (default)",
                "values unknown · the dash serves pid 7 (work), not this daemon",
            ),
            (
                "version",
                fake::hello(7, None, "0.12.0", "on"),
                "synaps-telemetry serves pid 7 (default) version 0.12.0, this daemon says 0.13.0",
                "values unknown · synaps-telemetry serves pid 7 (default) version 0.12.0, this daemon says 0.13.0",
            ),
            ("off", fake::hello(7, None, VERSION, "off"), telemetry::WRITES_OFF, ""),
        ] {
            let line = match (name, local) {
                ("off", _) => format!("{FILE} · CONFIG read-only: {why}"),
                (_, true) => format!("read from the local config · CONFIG read-only: {why}"),
                (_, false) => forwarded.to_string(),
            };
            let at = format!("{name}{}", if local { " (here)" } else { " (forwarded)" });
            let (pg, s) = socket_page(
                cx,
                &format!("moved-{name}-{local}"),
                local,
                fake::hello(7, None, VERSION, "on"),
                json!({"bash_timeout": "120"}),
            );
            let w = pg.w;
            assert_eq!(gate(cx, &pg), Ok(()), "{at}: open, as the read proved it");
            let receipts = pg.view.read_with(cx, |v, _| v.settings.wrote.len());
            s.with(|s| s.hello = now.clone());
            find(cx, w, "bash_timeout");
            edit(cx, w, "field-bash_timeout", "300");
            assert!(s.sets().is_empty(), "{at}: nothing sent");
            assert_eq!(s.holds("bash_timeout"), json!("120"), "{at}");
            assert_eq!(gate(cx, &pg), Err(why.to_string()), "{at}: closed");
            pg.view.read_with(cx, |v, _| {
                assert_eq!(v.settings.wrote.len(), receipts, "{at}: no receipt");
                assert_eq!(v.shown_config().is_some(), name == "off", "{at}: another daemon's config is not this one's");
                assert_eq!(v.model.tabs.view(), Some(Kind::Settings), "{at}: Settings stayed open");
            });
            click(cx, w, "settings-index 3");
            assert!(drawn(cx, w, &format!("group-line 3 = {line}")), "{at}: said: {line}");
        }
    }
}

/// Two writes, the second queued behind the first (its reply held), the
/// socket coming to serve another daemon between them: the first went
/// (its connection said this daemon), the second is not sent, and its row
/// says why. Red: the queued write sent to the other daemon.
#[gpui_kit::test]
fn a_queued_write_is_not_sent_to_another_daemon(cx: &mut TestAppContext) {
    let (pg, s) = remote(cx, "queued", fake::hello(7, None, VERSION, "on"), json!({"bash_timeout": "120", "cache_ttl": "5m"}));
    let w = pg.w;
    gate_up(cx, &pg);
    find(cx, w, "bash_timeout");
    edit(cx, w, "field-bash_timeout", "300");
    assert_eq!(s.sets().len(), 1, "the first, sent (its reply held)");
    find(cx, w, "cache_ttl");
    click(cx, w, "choice cache_ttl auto");
    assert_eq!(s.sets().len(), 1, "the second waits behind it");
    s.with(|s| s.hello = fake::hello(8, None, VERSION, "on"));
    drain(cx, &pg);
    assert_eq!(s.sets(), [json!({"key": "bash_timeout", "value": "300"})], "the second never sent");
    assert_eq!(s.holds("cache_ttl"), json!("5m"));
    assert!(gate(cx, &pg).is_err(), "closed");
    let why = "not sent: synaps-dash's socket serves pid 8 (default), not this daemon's pid 7 (default)";
    assert!(drawn(cx, w, &format!("refused cache_ttl = {why}")), "its row says why");
}

/// Writes turned off between a write's `info` and its `config.set` (a
/// reload just then): the server refuses it, `config_set_off`, and that is
/// the newer word: Settings goes read-only, said, its value as it was.
#[gpui_kit::test]
fn a_config_set_off_refusal_makes_settings_read_only(cx: &mut TestAppContext) {
    let (pg, s) = remote(cx, "off-race", fake::hello(7, None, VERSION, "on"), json!({"bash_timeout": "120"}));
    let w = pg.w;
    s.with(|s| s.refuse = Some(("config_set_off".into(), "config.set is off".into())));
    find(cx, w, "bash_timeout");
    edit(cx, w, "field-bash_timeout", "300");
    assert_eq!(s.sets().len(), 1, "sent: its info said on");
    assert_eq!(gate(cx, &pg), Err(telemetry::WRITES_OFF.into()), "read-only now");
    click(cx, w, "settings-index 3");
    assert!(drawn(cx, w, &format!("group-line 3 = {FILE} · CONFIG read-only: {}", telemetry::WRITES_OFF)), "said");
}

// ── the gate's held replies ──────────────────────────────────────────────

/// The gate up: replies are held as they land, the rail's poll's too.
fn gate_up(cx: &mut TestAppContext, pg: &Page) {
    pg.view.update(cx, |v, _| {
        v.dash.gate = Some(Vec::new());
        v.dash.gate_rail = true;
    });
}

/// How many replies the gate holds.
fn held(cx: &mut TestAppContext, pg: &Page) -> usize {
    pg.view.read_with(cx, |v, _| v.dash.gate.as_ref().map_or(0, Vec::len))
}

/// The `i`th reply the gate holds lands, alone.
fn land(cx: &mut TestAppContext, pg: &Page, i: usize) {
    pg.view.update(cx, |v, cx| {
        let apply = v.dash.gate.as_mut().expect("the gate up").remove(i);
        apply(v, cx);
    });
    settle(cx, pg.w, 8);
}

/// What the gate holds lands, then what that asks for, until it holds
/// nothing (the gate stays up).
fn drain(cx: &mut TestAppContext, pg: &Page) {
    for _ in 0..8 {
        if held(cx, pg) == 0 {
            return;
        }
        pg.view.update(cx, |v, cx| v.let_through(cx));
        settle(cx, pg.w, 8);
    }
}

// ── which source: the socket, the HTTP dash in its place (P2) ────────────

/// The HTTP dash's spend today (its store's: [`fake::http`]); the socket's
/// is the demo store's, every host's.
const HTTP_TODAY: f64 = 1234.5;
const SOCKET_TODAY: f64 = 2707.9559;
const URL_FILE: &str = "/run/user/1000/synaps-dash.url";

/// A window for daemon pid 7 on this machine, not on Settings, its finds
/// seeing the HTTP dash (by its URL file, a store of its own) and the
/// socket `sock` named by `via`: found, the rail asked.
fn local_window(cx: &mut TestAppContext, name: &str, sock: &Path, via: Via) -> Page {
    let pg = window(cx, &format!("source-{name}"), (1920., 1080.));
    let base = std::env::temp_dir().join(format!("sd-tel-base-{}-{name}", std::process::id()));
    let dash = fake::http(HTTP_TODAY);
    changed(cx, &pg, |v| {
        v.model.daemon = Some(crate::model::Daemon { version: VERSION.into(), profile: None, pid: 7 });
        v.model.conn = crate::model::ConnState::Connected(VERSION.into());
        v.window_active = true;
        v.usage.live = true;
        v.dash.base = Some(base);
        v.dash.sees = Some(Sees { dash: Some(Ok((dash, Source::UrlFile(URL_FILE.into())))), socket: Some((sock.to_path_buf(), via)) });
    });
    pg.view.update(cx, |v, cx| v.dash_find(cx));
    settle(cx, pg.w, 8);
    pg
}

/// The poll's beat (the window in front).
fn tick(cx: &mut TestAppContext, pg: &Page) {
    pg.view.update(cx, |v, cx| v.dash_tick(cx));
    settle(cx, pg.w, 8);
}

fn today(cx: &mut TestAppContext, pg: &Page) -> Option<f64> {
    pg.view.read_with(cx, |v, _| v.dash.today)
}

/// A socket at a path, gone: (the path, nothing there).
fn gone_socket(name: &str) -> std::path::PathBuf {
    Server::new(name, fake::hello(7, None, VERSION, "off"), json!({})).path.clone()
}

/// A local daemon whose run dir has no socket (a host still on the old
/// dash): the HTTP dash stands in, and the rail and Usage say so where its
/// numbers are, with why. The socket started, the next poll takes it (no
/// Settings, no reconnect). Gone after it answered: the HTTP dash does not
/// stand in (another store's numbers under the socket's name), Usage says
/// why; back, it is taken again. Red: the stand-in unsaid, and kept.
#[gpui_kit::test]
fn the_http_dash_stands_in_said_and_the_socket_is_taken_back(cx: &mut TestAppContext) {
    let name = "standin";
    let sock = gone_socket(name);
    let pg = local_window(cx, name, &sock, Via::RunDir);
    let w = pg.w;
    let why = format!("{}: No such file or directory (os error 2)", telemetry::shown(&sock));
    let via = format!("synaps-dash's HTTP API ({URL_FILE}), not its socket: {why}");
    assert_eq!(today(cx, &pg), Some(HTTP_TODAY), "the HTTP dash's");
    assert!(drawn(cx, w, &format!("rail-today-via {via}")), "the rail says whose: {via}");
    pg.view.update(cx, |v, cx| v.open_view(Kind::Usage, cx));
    settle(cx, w, 8);
    assert!(pg.view.read_with(cx, |v, _| v.usage.board.is_some()), "the HTTP dash's board");
    assert!(drawn(cx, w, &format!("usage-via {via}")), "Usage says whose");
    // Started: the next poll takes it.
    let s = Server::new(name, fake::hello(7, None, VERSION, "off"), json!({}));
    tick(cx, &pg);
    assert_eq!(today(cx, &pg), Some(SOCKET_TODAY), "the socket's, at the next poll");
    assert!(s.methods().iter().any(|m| m == "telemetry.spend"), "Usage over the socket");
    assert!(!drawn(cx, w, &format!("usage-via {via}")), "nothing to say");
    // Gone after it answered: the load fails, the next poll looks again.
    drop(s);
    tick(cx, &pg);
    tick(cx, &pg);
    pg.view.read_with(cx, |v, _| {
        assert_ne!(v.dash.today, Some(HTTP_TODAY), "not the HTTP dash's");
        assert!(v.dash.channel().is_none(), "no channel: {:?}", v.dash.channel());
        assert!(v.usage.board.is_none(), "no board");
        assert!(v.usage.error.as_ref().is_some_and(|e| e.contains(&why)), "Usage says why: {:?}", v.usage.error);
    });
    // Back: taken again.
    let _s = Server::new(name, fake::hello(7, None, VERSION, "off"), json!({}));
    tick(cx, &pg);
    assert_eq!(today(cx, &pg), Some(SOCKET_TODAY), "the socket's again");
    assert!(pg.view.read_with(cx, |v, _| v.usage.board.is_some() && v.usage.error.is_none()));
}

/// A socket that is there but not one this app reads (protocol 2), or one
/// named by --telemetry-socket that is not there: the HTTP dash never
/// stands in; the rail shows nothing, Usage says why. Red: the HTTP
/// dash's numbers, unsaid.
#[gpui_kit::test]
fn a_named_or_incompatible_socket_has_no_stand_in(cx: &mut TestAppContext) {
    let mut h = fake::hello(7, None, VERSION, "off");
    h["protocol"] = json!(2);
    let s = Server::new("incompatible", h, json!({}));
    let (named, _g) = fake::nowhere("named");
    for (name, sock, via, why) in [
        ("incompatible", s.path.clone(), Via::RunDir, "synaps-telemetry protocol 2; this app speaks protocol 1"),
        ("named", named, Via::Flag, "No such file or directory (os error 2)"),
    ] {
        let pg = local_window(cx, name, &sock, via);
        assert_eq!(today(cx, &pg), None, "{name}: not the HTTP dash's");
        pg.view.update(cx, |v, cx| v.open_view(Kind::Usage, cx));
        settle(cx, pg.w, 8);
        pg.view.read_with(cx, |v, _| {
            assert!(v.usage.board.is_none(), "{name}: no board");
            assert!(v.usage.error.as_ref().is_some_and(|e| e.contains(why)), "{name}: {:?}", v.usage.error);
        });
    }
}

// ── the rail's poll across a change of source (P2) ───────────────────────

/// The rail's poll asked of one source lands after a find chose another:
/// the HTTP dash's, the socket since started; and the socket's failure,
/// after a new daemon's find chose the HTTP dash. Neither is the new
/// source's: its own poll is asked and lands; the old one is dropped
/// whenever it lands; the answer and the retry stay the new source's.
/// Red: the old reply over the new source's spend, its failure marking the
/// new source down, and its busy state holding off the new source's poll.
#[gpui_kit::test]
fn a_late_rail_poll_never_lands_on_another_source(cx: &mut TestAppContext) {
    let owned = |cx: &mut TestAppContext, pg: &Page, want: f64, at: &str| {
        pg.view.read_with(cx, |v, _| {
            assert_eq!(v.dash.today, Some(want), "{at}: the new source's spend");
            assert_eq!(v.dash.answer, Answer::Up, "{at}: up");
            assert!(!v.dash_stale(true), "{at}: nothing to look for again");
        });
    };
    // The HTTP dash's poll, out as the socket is taken.
    let name = "late-up";
    let sock = gone_socket(name);
    let pg = local_window(cx, name, &sock, Via::RunDir);
    assert_eq!(today(cx, &pg), Some(HTTP_TODAY));
    gate_up(cx, &pg);
    pg.view.update(cx, |v, cx| v.ask_today(cx));
    settle(cx, pg.w, 8);
    assert_eq!(held(cx, &pg), 1, "the HTTP dash's poll, held");
    let _s = Server::new(name, fake::hello(7, None, VERSION, "off"), json!({}));
    pg.view.update(cx, |v, cx| v.dash_find(cx));
    settle(cx, pg.w, 8);
    assert_eq!(held(cx, &pg), 2, "and the find");
    land(cx, &pg, 1);
    assert_eq!(held(cx, &pg), 2, "the socket chosen: its own poll asked, the old one out still");
    land(cx, &pg, 0);
    pg.view.update(cx, |v, cx| v.ask_today(cx));
    settle(cx, pg.w, 8);
    assert_eq!(held(cx, &pg), 1, "the old one landed: the new one is still the one out");
    drain(cx, &pg);
    owned(cx, &pg, SOCKET_TODAY, "the socket");
    // The socket's poll fails as it goes; a new daemon, the HTTP dash.
    let name = "late-down";
    let s = Server::new(name, fake::hello(7, None, VERSION, "off"), json!({}));
    let pg = local_window(cx, name, &s.path, Via::RunDir);
    assert_eq!(today(cx, &pg), Some(SOCKET_TODAY));
    gate_up(cx, &pg);
    drop(s);
    pg.view.update(cx, |v, cx| v.ask_today(cx));
    settle(cx, pg.w, 8);
    assert_eq!(held(cx, &pg), 1, "the socket's failure, held");
    changed(cx, &pg, |v| {
        v.model.daemon = Some(crate::model::Daemon { version: VERSION.into(), profile: None, pid: 9 });
        v.model.daemon_gen += 1;
    });
    pg.view.update(cx, |v, cx| v.dash_find(cx));
    settle(cx, pg.w, 8);
    land(cx, &pg, 1);
    land(cx, &pg, 0);
    drain(cx, &pg);
    owned(cx, &pg, HTTP_TODAY, "the HTTP dash");
}

// ── a config's owner (Shady #135 R2) ─────────────────────────────────────

/// `bash_timeout` as Settings shows it, this daemon's (pid 7).
fn shown(cx: &mut TestAppContext, pg: &Page) -> Option<String> {
    pg.view.read_with(cx, |v, _| v.shown_config().and_then(|c| c.value("bash_timeout")).map(String::from))
}

/// The socket at the same path now serves `pid`, its config `bash_timeout`.
fn serves(s: &Server, pid: u32, bash_timeout: &str) {
    s.with(|s| {
        s.hello = fake::hello(pid, None, VERSION, "on");
        s.values.insert("bash_timeout".into(), json!(bash_timeout));
    });
}

/// Settings for daemon A (pid 7), its socket serving B (pid 8): B's
/// values read, not shown, read-only. The socket comes to serve A (A's
/// values), and only the rail's poll lands: B's values are never shown as
/// A's and nothing opens; a config read is asked of A, and until it lands
/// (held) still nothing; as it lands, A's values, the gate open. Red: the
/// poll's `info` relabels B's config as A's, and the gate opens on it.
#[gpui_kit::test]
fn a_later_connections_info_never_makes_another_daemons_config_this_ones(cx: &mut TestAppContext) {
    let (pg, s) = remote(cx, "relabel", fake::hello(8, None, VERSION, "on"), json!({"bash_timeout": "999"}));
    let w = pg.w;
    find(cx, w, "bash_timeout");
    let closed = |cx: &mut TestAppContext, at: &str| {
        assert_eq!(shown(cx, &pg), None, "{at}: B's values are not A's");
        assert!(!drawn(cx, w, "field-bash_timeout = 999"), "{at}: not drawn as A's");
        assert!(gate(cx, &pg).is_err(), "{at}: closed");
    };
    closed(cx, "B's read");
    gate_up(cx, &pg);
    serves(&s, 7, "120");
    pg.view.update(cx, |v, cx| v.ask_today(cx));
    settle(cx, w, 8);
    assert_eq!(held(cx, &pg), 1, "the rail's poll, held");
    land(cx, &pg, 0);
    closed(cx, "the poll's info, A's");
    assert_eq!(held(cx, &pg), 1, "a config read of A, asked and held");
    closed(cx, "A's read held");
    land(cx, &pg, 0);
    assert_eq!(shown(cx, &pg).as_deref(), Some("120"), "A's values, from A's read");
    assert_eq!(gate(cx, &pg), Ok(()), "open on A's read");
    assert!(drawn(cx, w, "field-bash_timeout = 120"));
    assert_eq!(held(cx, &pg), 0);
}

/// An older connection's `info` landing after a newer one's: the rail's
/// poll, out while the socket served A, lands after the socket came to
/// serve B and B's config was read; a write's, sent to A, lands after the
/// rail's poll said B. Neither shows B's config as A's or opens the gate.
/// Red: whichever lands last relabels the config, however old it is.
#[gpui_kit::test]
fn an_older_connections_info_never_relabels_what_a_newer_one_said(cx: &mut TestAppContext) {
    let closed = |cx: &mut TestAppContext, pg: &Page, at: &str| {
        assert_eq!(shown(cx, pg), None, "{at}: nothing shown as A's");
        assert!(gate(cx, pg).is_err(), "{at}: closed");
    };
    // The rail's poll, A's, across B's read.
    let (pg, s) = remote(cx, "stale-rail", fake::hello(7, None, VERSION, "on"), json!({"bash_timeout": "120"}));
    assert_eq!(gate(cx, &pg), Ok(()), "A's read: open");
    gate_up(cx, &pg);
    pg.view.update(cx, |v, cx| v.ask_today(cx));
    settle(cx, pg.w, 8);
    serves(&s, 8, "999");
    pg.view.update(cx, |v, cx| v.ask_config(cx));
    settle(cx, pg.w, 8);
    assert_eq!(held(cx, &pg), 2, "A's poll, B's read");
    land(cx, &pg, 1);
    closed(cx, &pg, "B's read");
    land(cx, &pg, 0);
    closed(cx, &pg, "A's older poll after it");
    drain(cx, &pg);
    closed(cx, &pg, "all landed");
    // A write's, A's, across the rail's poll saying B.
    let (pg, s) = remote(cx, "stale-write", fake::hello(7, None, VERSION, "on"), json!({"bash_timeout": "120"}));
    let w = pg.w;
    gate_up(cx, &pg);
    find(cx, w, "bash_timeout");
    edit(cx, w, "field-bash_timeout", "300");
    assert_eq!(s.sets().len(), 1, "sent to A, its reply held");
    serves(&s, 8, "999");
    pg.view.update(cx, |v, cx| v.ask_today(cx));
    settle(cx, w, 8);
    assert_eq!(held(cx, &pg), 2, "the write, the rail's poll");
    land(cx, &pg, 1);
    closed(cx, &pg, "the poll said B");
    land(cx, &pg, 0);
    closed(cx, &pg, "the write's older info after it");
    drain(cx, &pg);
    closed(cx, &pg, "all landed");
    assert_eq!(s.sets().len(), 1, "nothing more sent");
}

// ── the socket's history across a reconnect (Shady #135 R2) ──────────────

/// A `Welcome` as the desk takes it (the client's `Status::Connected`):
/// daemon `pid`, this version, the default profile.
fn welcome(cx: &mut TestAppContext, pg: &Page, pid: u32) {
    pg.view.update(cx, |v, cx| {
        let hello = synaps_client::Status::Connected { daemon_version: VERSION.into(), profile: None, pid, features: vec![] };
        let _ = v.model.apply(synaps_client::Event::Status(hello));
        v.dash_on_welcome(cx);
        v.views_changed(cx);
    });
    settle(cx, pg.w, 8);
}

/// The socket answered for daemon pid 7 and went (its extension stopped),
/// the HTTP dash still up; the daemon's control connection drops and comes
/// back to the same daemon (pid, profile and version as before), Usage on
/// screen: its find has no stand-in: no HTTP board, spend or channel, and
/// Usage says why. The socket back, the next poll takes it. Then another
/// daemon (pid 9), no socket: the HTTP dash stands in for it, said. Red:
/// every `Welcome` forgets that the socket answered.
#[gpui_kit::test]
fn a_reconnect_to_the_same_daemon_keeps_its_sockets_history(cx: &mut TestAppContext) {
    let name = "reconnect";
    let s = Server::new(name, fake::hello(7, None, VERSION, "off"), json!({}));
    let pg = local_window(cx, name, &s.path, Via::RunDir);
    let w = pg.w;
    let why = format!("{}: No such file or directory (os error 2)", telemetry::shown(&s.path));
    assert_eq!(today(cx, &pg), Some(SOCKET_TODAY), "the socket's");
    pg.view.update(cx, |v, cx| v.open_view(Kind::Usage, cx));
    settle(cx, w, 8);
    let g0 = pg.view.read_with(cx, |v, _| v.model.daemon_gen);
    drop(s);
    welcome(cx, &pg, 7);
    pg.view.read_with(cx, |v, _| {
        assert_eq!(v.model.daemon_gen, g0 + 1, "a new connection");
        assert!(v.dash.channel().is_none(), "no channel: {:?}", v.dash.channel());
        assert_eq!(v.dash.stand_in(), None, "no stand-in");
        assert_ne!(v.dash.today, Some(HTTP_TODAY), "not the HTTP dash's spend");
        assert!(v.usage.board.is_none(), "no board");
        assert!(v.usage.error.as_ref().is_some_and(|e| e.contains(&why)), "Usage says why: {:?}", v.usage.error);
    });
    let s = Server::new(name, fake::hello(7, None, VERSION, "off"), json!({}));
    tick(cx, &pg);
    assert_eq!(today(cx, &pg), Some(SOCKET_TODAY), "the socket's again");
    assert!(pg.view.read_with(cx, |v, _| v.usage.board.is_some() && v.usage.error.is_none()));
    // Another daemon, its socket not there: the HTTP dash stands in.
    let path = s.path.clone();
    drop(s);
    welcome(cx, &pg, 9);
    let via =
        format!("synaps-dash's HTTP API ({URL_FILE}), not its socket: {}: No such file or directory (os error 2)", telemetry::shown(&path));
    pg.view.read_with(cx, |v, _| {
        assert_eq!(v.dash.stand_in().as_deref(), Some(via.as_str()), "the HTTP dash, for pid 9");
        assert!(v.usage.board.is_some(), "its board");
    });
    assert_eq!(today(cx, &pg), Some(HTTP_TODAY), "its spend");
    assert!(drawn(cx, w, &format!("usage-via {via}")), "said");
}

// ── the rail's poll with no newer poll (Shady #135 R2, R9) ───────────────

/// A loopback URL nothing answers (its port closed): an HTTP dash gone.
/// The port stays closed while the socket returned lives: bound to it and
/// never listening, so no other socket can be handed it. A listener bound
/// and dropped frees its port, and a test running beside this one can be
/// handed it for a listener of its own, which then answers.
fn dead_dash() -> (crate::dash::Target, socket2::Socket) {
    let held = socket2::Socket::new(socket2::Domain::IPV4, socket2::Type::STREAM, None).expect("a socket");
    held.bind(&std::net::SocketAddr::from(([127, 0, 0, 1], 0)).into()).expect("a loopback port");
    let port = held.local_addr().expect("its port").as_socket().expect("an IP address").port();
    (crate::dash::Target::parse(&format!("http://127.0.0.1:{port}/?token=ab")).expect("a URL"), held)
}

/// The rail's poll out as a find moves the channel and asks no poll of its
/// own: Usage on screen (the find loads its board instead), the HTTP dash's
/// poll as the socket is taken; or no channel left, the socket's poll as
/// it goes. Its success or its failure lands after the new source's board
/// (or the find): dropped. The spend, the answer, the find and Usage stay
/// the new source's. Red (R9): only the token guards it.
#[gpui_kit::test]
fn a_late_rail_poll_with_no_newer_poll_never_lands_on_another_source(cx: &mut TestAppContext) {
    // The dead dash's port held closed to the test's end: its poll, and
    // any the first window asks of it later, is refused.
    let (dead, _held) = dead_dash();
    for fails in [false, true] {
        // Usage on screen; the HTTP dash's poll out, the socket taken.
        let name = format!("r9-usage-{fails}");
        let sock = gone_socket(&name);
        let pg = local_window(cx, &name, &sock, Via::RunDir);
        pg.view.update(cx, |v, cx| v.open_view(Kind::Usage, cx));
        settle(cx, pg.w, 8);
        assert!(pg.view.read_with(cx, |v, _| v.usage.board.is_some()), "{name}: the HTTP dash's board");
        if fails {
            changed(cx, &pg, |v| v.dash.found = Some(Ok((dead.clone(), Source::UrlFile(URL_FILE.into())))));
        }
        gate_up(cx, &pg);
        pg.view.update(cx, |v, cx| v.ask_today(cx));
        settle(cx, pg.w, 8);
        assert_eq!(held(cx, &pg), 1, "{name}: the HTTP dash's poll, held");
        let _s = Server::new(&name, fake::hello(7, None, VERSION, "off"), json!({}));
        pg.view.update(cx, |v, cx| v.dash_find(cx));
        settle(cx, pg.w, 8);
        land(cx, &pg, 1);
        assert_eq!(held(cx, &pg), 2, "{name}: the socket's board asked, no poll");
        land(cx, &pg, 1);
        let socket_board = |cx: &mut TestAppContext, at: &str| {
            pg.view.read_with(cx, |v, _| {
                assert_eq!(v.usage.error, None, "{name} {at}");
                assert_eq!(
                    v.usage.board.as_ref().map(|b| b.hosts.clone()),
                    Some(vec!["avante".into(), "bella".into(), "jade".into()]),
                    "{name} {at}"
                );
                assert_eq!(v.dash.answer, Answer::Up, "{name} {at}: up");
                assert!(!v.dash_stale(true), "{name} {at}: nothing to look for again");
            });
        };
        socket_board(cx, "the socket's board");
        land(cx, &pg, 0);
        socket_board(cx, "the old poll landed");
        assert_ne!(today(cx, &pg), Some(HTTP_TODAY), "{name}: not the HTTP dash's spend");
        drain(cx, &pg);
        socket_board(cx, "drained");
        assert_eq!(today(cx, &pg), Some(SOCKET_TODAY), "{name}: the socket's spend");
        // No channel left: the socket's poll out as it goes.
        let name = format!("r9-none-{fails}");
        let s = Server::new(&name, fake::hello(7, None, VERSION, "off"), json!({}));
        let pg = local_window(cx, &name, &s.path, Via::RunDir);
        assert_eq!(today(cx, &pg), Some(SOCKET_TODAY));
        gate_up(cx, &pg);
        let s = if fails {
            drop(s);
            None
        } else {
            Some(s)
        };
        pg.view.update(cx, |v, cx| v.ask_today(cx));
        settle(cx, pg.w, 8);
        assert_eq!(held(cx, &pg), 1, "{name}: the socket's poll, held");
        drop(s);
        pg.view.update(cx, |v, cx| v.dash_find(cx));
        settle(cx, pg.w, 8);
        land(cx, &pg, 1);
        assert_eq!(held(cx, &pg), 1, "{name}: no channel, no poll");
        land(cx, &pg, 0);
        drain(cx, &pg);
        pg.view.read_with(cx, |v, _| {
            assert!(v.dash.channel().is_none(), "{name}: no channel");
            assert_eq!(v.dash.today, None, "{name}: no spend");
            assert_eq!(v.dash.answer, Answer::Unknown, "{name}: not asked");
            assert!(!v.dash_stale(true), "{name}: the find stands");
        });
    }
}

// ── a config read that fails (Shady #135 R3) ─────────────────────────────

const TOO_LARGE: &str = "the config is over the reply's limit";

/// `config.get` refused (`too_large`, as a server may after `info`).
fn refused_get() -> Value {
    json!({"error": {"code": "too_large", "message": TOO_LARGE}})
}

/// `config.get` answered with something that is not a config.
fn undecodable_get() -> Value {
    json!({"result": "not a config"})
}

/// How many `config.get`s the socket took.
fn reads(s: &Server) -> usize {
    s.methods().iter().filter(|m| *m == "config.get").count()
}

/// The rail's poll asked and landed (held), and what it asks for held.
fn poll(cx: &mut TestAppContext, pg: &Page) {
    pg.view.update(cx, |v, cx| v.ask_today(cx));
    settle(cx, pg.w, 8);
    assert_eq!(held(cx, pg), 1, "the rail's poll, held");
    land(cx, pg, 0);
}

/// After a read whose `info` said this daemon (A, pid 7) and whose
/// `config.get` failed (`why`, as the gate says it): no config is shown
/// as A's (B's 999 neither shown nor drawn; no config or owner kept at
/// all), the gate is closed and says why, an edit sends nothing and keeps
/// no receipt, and nothing more is read until the next poll.
fn unread(cx: &mut TestAppContext, pg: &Page, s: &Server, why: &str, at: &str) {
    let w = pg.w;
    assert_eq!(held(cx, pg), 0, "{at}: the failed read asks no read of its own");
    let n = reads(s);
    settle(cx, w, 8);
    assert_eq!((held(cx, pg), reads(s)), (0, n), "{at}: nothing more read");
    assert_eq!(shown(cx, pg), None, "{at}: no config shown as A's");
    assert!(!drawn(cx, w, "field-bash_timeout = 999"), "{at}: B's values not drawn");
    pg.view.read_with(cx, |v, _| {
        assert!(v.dash.config.is_none() && v.dash.serves.is_none(), "{at}: neither a config nor whose it is kept");
    });
    let gate = gate(cx, pg);
    assert!(gate.as_ref().is_err_and(|g| g.starts_with(why)), "{at}: closed, said: {gate:?}");
    let receipts = pg.view.read_with(cx, |v, _| v.settings.wrote.len());
    pg.view.update(cx, |v, cx| v.config_write("bash_timeout", Some("300".into()), cx));
    settle(cx, w, 8);
    assert!(s.sets().is_empty(), "{at}: nothing sent");
    assert_eq!(s.holds("bash_timeout"), json!("120"), "{at}");
    assert_eq!(held(cx, pg), 0, "{at}: no write out");
    pg.view.read_with(cx, |v, _| assert_eq!(v.settings.wrote.len(), receipts, "{at}: no receipt"));
}

/// Settings for daemon A (pid 7), its socket serving B (pid 8): B's
/// values read and hidden. The socket comes to serve A, the rail's poll
/// says so, and A's config is read: its `info` says A, but `config.get` is
/// refused; the next poll's read gets something that is not a config.
/// After each, nothing is shown as A's or opens, and nothing more is read
/// until a poll; the next poll's read that gets A's config shows A's
/// values and opens the gate. A's own read failing alike hides A's
/// values until a read gets them again. Red: a failed read's `info`
/// relabels B's config as A's, and the gate opens on it.
#[gpui_kit::test]
fn a_failed_read_never_makes_another_daemons_config_this_ones(cx: &mut TestAppContext) {
    let (pg, s) = remote(cx, "unread", fake::hello(8, None, VERSION, "on"), json!({"bash_timeout": "999"}));
    let w = pg.w;
    find(cx, w, "bash_timeout");
    assert_eq!(shown(cx, &pg), None, "B's read: hidden");
    gate_up(cx, &pg);
    serves(&s, 7, "120");
    s.with(|s| s.get = Some(refused_get()));
    poll(cx, &pg);
    assert_eq!(held(cx, &pg), 1, "a config read of A, asked and held");
    land(cx, &pg, 0);
    unread(cx, &pg, &s, &format!("the config could not be read: {TOO_LARGE}"), "refused");
    click(cx, w, "settings-index 3");
    let line = format!("group-line 3 = values unknown · CONFIG read-only: the config could not be read: {TOO_LARGE}");
    assert!(drawn(cx, w, &line), "said: {line}");
    find(cx, w, "bash_timeout");
    // The next poll reads again, once.
    s.with(|s| s.get = Some(undecodable_get()));
    let n = reads(&s);
    poll(cx, &pg);
    assert_eq!((held(cx, &pg), reads(&s)), (1, n + 1), "the poll asks one read");
    land(cx, &pg, 0);
    unread(cx, &pg, &s, "the config could not be read: synaps-dash answered something unexpected", "undecodable");
    // A read that gets A's config: A's values, open.
    s.with(|s| s.get = None);
    poll(cx, &pg);
    assert_eq!(held(cx, &pg), 1, "the poll asks one read");
    land(cx, &pg, 0);
    assert_eq!(shown(cx, &pg).as_deref(), Some("120"), "A's values, from A's read");
    assert_eq!(gate(cx, &pg), Ok(()), "open on A's read");
    assert!(drawn(cx, w, "field-bash_timeout = 120"));
    assert_eq!(held(cx, &pg), 0);
    // A's own read failing: A's values are not proven now, and wait for
    // a read that gets them.
    s.with(|s| s.get = Some(refused_get()));
    pg.view.update(cx, |v, cx| v.ask_config(cx));
    settle(cx, w, 8);
    land(cx, &pg, 0);
    unread(cx, &pg, &s, &format!("the config could not be read: {TOO_LARGE}"), "A's own, refused");
    s.with(|s| s.get = None);
    poll(cx, &pg);
    land(cx, &pg, 0);
    assert_eq!(shown(cx, &pg).as_deref(), Some("120"), "A's values again");
    assert_eq!(gate(cx, &pg), Ok(()), "open again");
}
