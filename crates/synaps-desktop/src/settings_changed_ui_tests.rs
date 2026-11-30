//! Settings PR 8 (settings-overhaul PLAN v3.2 §4, "PR 8"): Changed,
//! defaults, reset, the write line and the filters, for App and Daemon
//! rows, driven through the UI. Changed means set explicitly (§2.3): the
//! key in settings.json (not absent, not null), or the dash's value not
//! null; never displayed equality. A reset writes `null` (App) or posts
//! `{"key": k, "value": null}` (Daemon). Unknown is not unset.
//!
//! Each case's doc says what turns it red on the parent (`d547c50`).

use gpui_kit::{AnyWindowHandle, Bounds, Pixels, TestAppContext, px};
use serde_json::{Value, json};

use super::settings_continuity_tests::{
    Dash, NARROW, Page, changed, click, daemon_page, drawn, edit, find, local, open_settings, page, painted, saved, window,
};
use super::{motion_level, settle};
use crate::motion::Level;
use crate::settings_rows::RowId;
use crate::settings_saved::AppKey;

/// From this pane width Settings has its tree.
const WIDE: (f32, f32) = (1920., 1080.);

/// The settings file, as JSON (`{}`: none yet).
fn file(pg: &Page) -> Value {
    std::fs::read_to_string(&pg.home.0).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_else(|| json!({}))
}

/// `key` set in the settings file: present and not null (§2.3).
fn set_in_file(pg: &Page, key: &str) -> bool {
    file(pg).get(key).is_some_and(|v| !v.is_null())
}

/// The rows the list holds, by name, and its groups.
fn listed(cx: &mut TestAppContext, pg: &Page) -> Vec<String> {
    pg.view.read_with(cx, |v, _| v.settings_listed().0)
}

/// What `sel` drew, as painted (head and tree selectors).
fn at(cx: &mut TestAppContext, w: AnyWindowHandle, sel: &str) -> Bounds<Pixels> {
    painted(cx, w, sel).unwrap_or_else(|| panic!("{sel}: not painted"))
}

/// The text a selector of the form `<prefix> = <text>` carries, if one with
/// that prefix is painted (its text read back from the test's candidates).
fn said(cx: &mut TestAppContext, w: AnyWindowHandle, prefix: &str, candidates: &[String]) -> Option<String> {
    candidates.iter().find(|c| drawn(cx, w, &format!("{prefix} = {c}"))).cloned()
}

/// The open row of `key` (a click on its label's line), and drawn.
fn open_row(cx: &mut TestAppContext, w: AnyWindowHandle, key: &str) {
    let help = format!("help {key}");
    assert!(drawn(cx, w, &help), "{key}: its row on screen");
    click(cx, w, &help);
}

/// The ↺ of `key`, enabled, clicked.
fn reset(cx: &mut TestAppContext, w: AnyWindowHandle, key: &str) {
    let sel = format!("reset {key}");
    assert!(drawn(cx, w, &sel), "{key}: its ↺, enabled");
    click(cx, w, &sel);
}

/// This app's Theme row found, the App scope alone: the Daemon config's
/// `theme` (the TUI's own) has the same key, so its selectors would be
/// this row's too.
fn app_theme(cx: &mut TestAppContext, w: AnyWindowHandle) {
    find(cx, w, "theme");
    click(cx, w, "settings-scope App");
}

/// The view's daemon version, for the 0.13.0 rules.
fn version(cx: &mut TestAppContext, pg: &Page, v: &str) {
    let v = v.to_string();
    changed(cx, pg, move |a| {
        a.model.daemon = Some(crate::model::Daemon { version: v.clone(), profile: None, pid: 7 });
        a.model.conn = crate::model::ConnState::Connected(v);
    });
}

/// Settings over a local daemon whose dash holds `values` and answers
/// `extra` (`idleExitRunning`, `writePath`), at `size`.
fn dash_page(cx: &mut TestAppContext, name: &str, size: (f32, f32), values: Value, extra: &[(&str, Value)]) -> (Page, Dash) {
    let pg = page(cx, name, size);
    let dash = Dash::new(values);
    for (k, v) in extra {
        dash.answer(k, v.clone());
    }
    local(cx, &pg, &dash);
    (pg, dash)
}

// ── App: changed is the file's binding ────────────────────────────────

/// Theme picked explicitly, the very theme following the Synaps config
/// shows: it is changed (set, the same as the default), and its ↺ writes
/// `"theme": null`, so it follows again. Red on the parent: no changed
/// bar, no ↺.
#[gpui_kit::test]
fn explicit_theme_equal_to_the_followed_one_is_changed_and_resets_to_follow(cx: &mut TestAppContext) {
    let pg = page(cx, "theme-equal", NARROW);
    let w = pg.w;
    app_theme(cx, w);
    let followed = pg.view.read_with(cx, |v, _| v.config_choice().0);
    assert!(!drawn(cx, w, "changed theme"), "following: not changed");
    assert!(drawn(cx, w, "default theme = default follows the Synaps config"), "its default says so");
    click(cx, w, "app-theme-pick");
    click(cx, w, &format!("picker-theme {followed}"));
    saved(cx, &pg);
    assert_eq!(file(&pg)["theme"], json!(followed), "written as a name");
    assert!(!pg.view.read_with(cx, |v, _| v.theme_follows_config), "picked, not followed");
    press_escape(cx, w);
    app_theme(cx, w);
    assert!(drawn(cx, w, "changed theme"), "set explicitly: changed, though it shows what following would");
    assert!(drawn(cx, w, "default theme = set · same as the default"), "the meta says it is the default's value");
    reset(cx, w, "theme");
    saved(cx, &pg);
    assert!(!set_in_file(&pg, "theme"), "the reset wrote null: {}", file(&pg));
    assert!(pg.view.read_with(cx, |v, _| v.theme_follows_config), "it follows again");
    assert!(!drawn(cx, w, "changed theme"), "no longer changed");
    assert!(!drawn(cx, w, "reset theme"), "nothing to reset");
}

fn press_escape(cx: &mut TestAppContext, w: AnyWindowHandle) {
    super::keys_tests::press(cx, w, "escape");
    settle(cx, w, 8);
}

/// After the theme's reset, a later change to the Synaps config's `theme
/// =` is what the next launch shows: the reset wrote `null`, never the
/// name it showed. Red on the parent: no ↺.
#[gpui_kit::test]
fn after_reset_theme_follows_a_later_config_change(cx: &mut TestAppContext) {
    let pg = page(cx, "theme-later", NARROW);
    let w = pg.w;
    app_theme(cx, w);
    click(cx, w, "app-theme-pick");
    click(cx, w, "picker-theme paper");
    saved(cx, &pg);
    press_escape(cx, w);
    app_theme(cx, w);
    reset(cx, w, "theme");
    saved(cx, &pg);
    assert!(!set_in_file(&pg, "theme"), "no theme saved: {}", file(&pg));
    // The Synaps config changes later: `theme = gruvbox`. The next launch
    // reads the settings file (no theme) and then that config.
    let base = pg.home.0.parent().expect("the settings folder").join("synaps-base");
    std::fs::create_dir_all(&base).expect("a base dir");
    std::fs::write(base.join("config"), "theme = gruvbox\n").expect("the config");
    let saved_theme = crate::theme::load_theme(&pg.home.0);
    assert_eq!(saved_theme, None, "the next launch has no saved theme");
    let (name, ..) = crate::theme::follow_config(None, &base, None);
    assert_eq!(name, "gruvbox", "so it shows the config's new theme");
    assert!(pg.view.read_with(cx, |v, _| v.theme_follows_config), "and this run follows");
}

/// Motion pinned to `full` while the OS says full: changed (set, the same
/// as the default). Red on the parent: no changed bar.
#[gpui_kit::test]
fn pinned_full_motion_while_the_os_says_full_is_changed(cx: &mut TestAppContext) {
    let pg = page(cx, "motion-full", NARROW);
    let w = pg.w;
    motion_level(cx, &pg.view, Level::Off);
    cx.update(|cx| cx.set_global(crate::motion::Setting { level: None, lock: None }));
    cx.update(|cx| cx.set_reduce_motion(false));
    find(cx, w, "motion");
    assert!(drawn(cx, w, "choice motion = full"), "the OS's: full");
    assert!(!drawn(cx, w, "changed motion"), "following the OS: not changed");
    assert!(drawn(cx, w, "default motion = default follows the OS"));
    click(cx, w, "choice motion full");
    saved(cx, &pg);
    assert_eq!(file(&pg)["motion"], json!("full"), "pinned");
    assert!(drawn(cx, w, "changed motion"), "pinned: changed, though the OS says the same");
    assert!(drawn(cx, w, "default motion = set · same as the default"));
    assert!(drawn(cx, w, "reset motion"), "its ↺");
}

/// After Motion's reset (`"motion": null`), the level is the OS's: the
/// OS says reduced, and the app is reduced. Red on the parent: no ↺.
#[gpui_kit::test]
fn after_reset_motion_follows_the_os(cx: &mut TestAppContext) {
    let pg = page(cx, "motion-os", NARROW);
    let w = pg.w;
    motion_level(cx, &pg.view, Level::Off);
    find(cx, w, "motion");
    click(cx, w, "choice motion reduced");
    saved(cx, &pg);
    assert_eq!(file(&pg)["motion"], json!("reduced"));
    reset(cx, w, "motion");
    saved(cx, &pg);
    assert!(!set_in_file(&pg, "motion"), "null: {}", file(&pg));
    let level = cx.update(|cx| cx.try_global::<crate::motion::Setting>().and_then(|s| s.level));
    assert_eq!(level, None, "nothing pinned");
    for (os, want) in [(true, Level::Reduced), (false, Level::Full), (true, Level::Reduced)] {
        cx.update(|cx| cx.set_reduce_motion(os));
        settle(cx, w, 8);
        assert_eq!(cx.update(|cx| Level::current(cx)), want, "the OS says reduced: {os}");
    }
    assert!(!drawn(cx, w, "changed motion"), "not changed");
}

/// The bindings read as Settings opens never undo a write that landed
/// while the read was out: the file read before Theme was saved, its word
/// applied after the save. Theme stays changed. Red on the parent: no
/// changed bar; with the read's word taking over (mutant M20): not changed.
#[gpui_kit::test]
fn a_binding_read_older_than_a_write_keeps_the_write(cx: &mut TestAppContext) {
    let pg = window(cx, "read-race", NARROW);
    let w = pg.w;
    let held = crate::settings_saved::gate::hold_read();
    open_settings(cx, &pg);
    app_theme(cx, w);
    click(cx, w, "app-theme-pick");
    click(cx, w, "picker-theme paper");
    saved(cx, &pg);
    press_escape(cx, w);
    assert!(set_in_file(&pg, "theme"), "saved: {}", file(&pg));
    app_theme(cx, w);
    assert!(drawn(cx, w, "changed theme"), "the write landed: changed");
    drop(held);
    settle(cx, w, 8);
    app_theme(cx, w);
    assert!(drawn(cx, w, "changed theme"), "the older read applied: still changed");
}

// ── Daemon: changed is the dash's value ───────────────────────────────

/// A daemon value equal to its default (`api_retries = 3`) is changed:
/// set explicitly, the meta says so, and its ↺ is offered. Red on the
/// parent: no changed bar, no default.
#[gpui_kit::test]
fn daemon_value_equal_to_its_default_is_changed(cx: &mut TestAppContext) {
    let (pg, _dash) = daemon_page(cx, "daemon-equal", json!({"api_retries": "3", "bash_timeout": null}));
    let w = pg.w;
    find(cx, w, "api_retries");
    assert!(drawn(cx, w, "changed api_retries"), "3 is set: changed");
    assert!(drawn(cx, w, "default api_retries = set · same as the default"), "the meta");
    assert!(drawn(cx, w, "reset api_retries"), "its ↺");
    find(cx, w, "bash_timeout");
    assert!(drawn(cx, w, "default bash_timeout = default 30 s"), "a default, pinned");
}

/// A daemon value that is null is not changed: no bar, no ↺, its default
/// shown, and not counted. Red on the parent: no default.
#[gpui_kit::test]
fn daemon_null_is_not_changed(cx: &mut TestAppContext) {
    let (pg, _dash) = daemon_page(cx, "daemon-null", json!({"api_retries": null, "cache_ttl": null}));
    let w = pg.w;
    find(cx, w, "api_retries");
    assert!(drawn(cx, w, "default api_retries = default 3"), "its default");
    assert!(!drawn(cx, w, "changed api_retries") && !drawn(cx, w, "reset api_retries"), "unset: no bar, no ↺");
    find(cx, w, "cache_ttl");
    assert!(drawn(cx, w, "default cache_ttl = default auto (unset)"), "auto is the key unset");
    assert!(!drawn(cx, w, "changed cache_ttl"));
    find(cx, w, "");
    assert!(drawn(cx, w, "settings-changed-link = 0 changed"), "none counted");
}

/// A remote daemon whose values can't be read here: unknown, not unset.
/// No bar, no ↺, not counted, and the summary says how many rows can't be
/// read. Red on the parent: no note.
#[gpui_kit::test]
fn remote_unreadable_is_not_unset(cx: &mut TestAppContext) {
    let pg = page(cx, "unreadable", NARROW);
    let w = pg.w;
    changed(cx, &pg, |v| {
        v.model.daemon = Some(crate::model::Daemon { version: "0.13.0".into(), profile: None, pid: 7 });
        v.model.conn = crate::model::ConnState::Connected("0.13.0".into());
        v.dash.local = Some(Err("pid 7 is not in this machine's registry".into()));
        v.dash.config = None;
        v.settings.set_reference(None);
    });
    find(cx, w, "cache_ttl");
    assert!(drawn(cx, w, "row config-cache_ttl"), "the row");
    assert!(!drawn(cx, w, "changed cache_ttl"), "unknown: no bar");
    assert!(!drawn(cx, w, "reset cache_ttl") && !drawn(cx, w, "reset-off cache_ttl"), "unknown: no ↺ at all");
    assert!(drawn(cx, w, "default cache_ttl = default unknown"), "its default unknown");
    find(cx, w, "");
    assert!(drawn(cx, w, "settings-changed-link = 0 changed"), "not counted");
    assert!(drawn(cx, w, "settings-unread = 89 rows can't be read here"), "the note");
}

// ── Resets ────────────────────────────────────────────────────────────

/// A daemon row's ↺ posts `{"key":"cache_ttl","value":null}`: the dash
/// removes the line, and the row is no longer changed. Red on the parent:
/// no ↺.
#[gpui_kit::test]
fn reset_daemon_row_posts_null(cx: &mut TestAppContext) {
    let (pg, dash) = daemon_page(cx, "reset-daemon", json!({"cache_ttl": "1h"}));
    let w = pg.w;
    find(cx, w, "cache_ttl");
    assert!(drawn(cx, w, "changed cache_ttl"));
    reset(cx, w, "cache_ttl");
    settle(cx, w, 8);
    assert_eq!(dash.posts(), vec![json!({"key": "cache_ttl", "value": null})], "the POST");
    assert_eq!(dash.holds("cache_ttl"), Value::Null, "removed");
    assert!(!drawn(cx, w, "changed cache_ttl"), "no longer changed");
}

/// An app row's ↺ writes `null`: text size, picked 18, reset: the file has
/// no text size, the app's is the default again, and the row glows as its
/// save lands. Red on the parent: no ↺.
#[gpui_kit::test]
fn reset_app_row_writes_null_and_glows(cx: &mut TestAppContext) {
    let pg = page(cx, "reset-app", NARROW);
    let w = pg.w;
    find(cx, w, "text_size");
    click(cx, w, "dropdown text-size");
    click(cx, w, "option text-size 18");
    saved(cx, &pg);
    assert_eq!(file(&pg)["text_size"], json!(18));
    assert!(drawn(cx, w, "changed text_size"), "18, set");
    reset(cx, w, "text_size");
    let def = crate::theme::DEFAULT_TEXT;
    assert_eq!(pg.view.read_with(cx, |v, _| v.panels.text_size), def, "the default");
    saved(cx, &pg);
    assert!(!set_in_file(&pg, "text_size"), "null: {}", file(&pg));
    let id = RowId::app(AppKey::TextSize);
    let k = pg.view.read_with(cx, |v, cx| v.settings_glow(id, &def.to_string(), false, cx));
    assert!(k > 0., "its save glows: {k}");
    assert!(!drawn(cx, w, "changed text_size"), "not changed");
}

/// The sessions rail's ↺ resets its fold only: `"rail_collapsed": null`,
/// its dragged width kept in the app and in the file. Red on the parent:
/// no ↺.
#[gpui_kit::test]
fn rail_reset_clears_collapse_not_width(cx: &mut TestAppContext) {
    let pg = page(cx, "rail-reset", WIDE);
    let w = pg.w;
    pg.view.update(cx, |v, cx| {
        let mut p = v.panels;
        p.rail_width = Some(420);
        v.set_panels_pub(p, cx);
    });
    saved(cx, &pg);
    find(cx, w, "rail_collapsed");
    click(cx, w, "choice app-rail folded");
    saved(cx, &pg);
    assert_eq!(file(&pg)["rail_collapsed"], json!(true), "folded, saved");
    assert_eq!(file(&pg)["rail_width"], json!(420), "its width saved");
    assert!(drawn(cx, w, "changed rail_collapsed"));
    reset(cx, w, "rail_collapsed");
    saved(cx, &pg);
    assert!(!pg.view.read_with(cx, |v, _| v.panels.rail_collapsed), "shown again");
    assert!(!set_in_file(&pg, "rail_collapsed"), "the fold reset: {}", file(&pg));
    assert_eq!(pg.view.read_with(cx, |v, _| v.panels.rail_width), Some(420), "the width kept");
    assert_eq!(file(&pg)["rail_width"], json!(420), "and in the file");
}

// ── The write line ────────────────────────────────────────────────────

/// A reset's write line shows the keys it writes: the rail's fold, never
/// its width; the theme's `"theme": null`. Red on the parent: no line.
#[gpui_kit::test]
fn write_line_shows_the_keys_a_reset_writes(cx: &mut TestAppContext) {
    let pg = page(cx, "reset-line", WIDE);
    let w = pg.w;
    find(cx, w, "rail_collapsed");
    click(cx, w, "choice app-rail folded");
    saved(cx, &pg);
    open_row(cx, w, "rail_collapsed");
    assert!(drawn(cx, w, "reset-line rail_collapsed = \"rail_collapsed\": null"), "the fold's key, null");
    assert!(!drawn(cx, w, "reset-line rail_collapsed = \"rail_collapsed\": null, \"rail_width\": null"), "never the width");
    app_theme(cx, w);
    click(cx, w, "app-theme-pick");
    click(cx, w, "picker-theme paper");
    saved(cx, &pg);
    press_escape(cx, w);
    app_theme(cx, w);
    open_row(cx, w, "theme");
    assert!(drawn(cx, w, "reset-line theme = \"theme\": null"), "the theme's");
    assert!(drawn(cx, w, "write-line theme = \"theme\": \"paper\""), "and its value's line");
}

/// A daemon row's open row shows the exact line it writes, and where:
/// `cache_ttl = hybrid` to the dash's `writePath`, through synaps-dash;
/// [Copy line] copies it. Red on the parent: no line.
#[gpui_kit::test]
fn open_row_shows_the_exact_line(cx: &mut TestAppContext) {
    let (pg, _dash) = dash_page(cx, "exact-line", NARROW, json!({"cache_ttl": "hybrid"}), &[("writePath", json!("~/.synaps-cli/config"))]);
    let w = pg.w;
    find(cx, w, "cache_ttl");
    open_row(cx, w, "cache_ttl");
    assert!(drawn(cx, w, "write-line cache_ttl = cache_ttl = hybrid"), "the line");
    assert!(drawn(cx, w, "write-to cache_ttl = ~/.synaps-cli/config through synaps-dash"), "where it goes");
    assert!(!drawn(cx, w, "write-removes cache_ttl"), "a value, not a removal");
    click(cx, w, "copy-line cache_ttl");
    let copied = cx.read_from_clipboard().and_then(|c| c.text());
    assert_eq!(copied.as_deref(), Some("cache_ttl = hybrid"), "copied");
}

/// `auto` (the key unset) and a reset show the line struck through: "removes
/// the line". Red on the parent: no line.
#[gpui_kit::test]
fn auto_and_reset_show_removal(cx: &mut TestAppContext) {
    let (pg, _dash) = daemon_page(cx, "removal", json!({"cache_ttl": null, "context_window": "1m"}));
    let w = pg.w;
    find(cx, w, "cache_ttl");
    open_row(cx, w, "cache_ttl");
    assert!(drawn(cx, w, "write-removes cache_ttl = removes the line"), "auto: the line removed");
    assert!(drawn(cx, w, "write-line cache_ttl = cache_ttl = auto"), "struck through, as it would read");
    find(cx, w, "context_window");
    open_row(cx, w, "context_window");
    assert!(drawn(cx, w, "write-line context_window = context_window = 1m"), "its value's line");
    assert!(drawn(cx, w, "reset-line context_window = context_window = 1m"), "the reset's, struck through");
    assert!(drawn(cx, w, "reset-removes context_window = removes the line"), "a removal");
}

/// Booleans show as the dash writes them: `progressive_tool_disclosure =
/// false`, the row's control saying `off`. Red on the parent: no line.
#[gpui_kit::test]
fn booleans_show_as_written(cx: &mut TestAppContext) {
    let (pg, _dash) = daemon_page(cx, "booleans", json!({"progressive_tool_disclosure": "false"}));
    let w = pg.w;
    find(cx, w, "progressive_tool_disclosure");
    assert!(drawn(cx, w, "choice progressive_tool_disclosure = off"), "shown off");
    open_row(cx, w, "progressive_tool_disclosure");
    assert!(drawn(cx, w, "write-line progressive_tool_disclosure = progressive_tool_disclosure = false"), "written false");
}

/// A remote daemon's open row (the gate closed, its values read through
/// a forwarded dash): the line as read, [Copy line], and the gate's own
/// sentence beside it; its ↺ disabled with that reason. Red on the
/// parent: no line.
#[gpui_kit::test]
fn remote_open_row_shows_the_gate_sentence(cx: &mut TestAppContext) {
    let (pg, dash) = daemon_page(cx, "remote-line", json!({"cache_ttl": "1h"}));
    let w = pg.w;
    let why = "pid 7 is not in this machine's registry";
    changed(cx, &pg, |v| v.dash.local = Some(Err(why.into())));
    find(cx, w, "cache_ttl");
    assert!(drawn(cx, w, "changed cache_ttl"), "read: set, changed");
    open_row(cx, w, "cache_ttl");
    assert!(drawn(cx, w, "read-line cache_ttl = cache_ttl = 1h"), "the line as read");
    let gate = format!("the daemon is not provably on this machine: {why}");
    assert!(drawn(cx, w, &format!("write-why cache_ttl = {gate}")), "the gate's own sentence");
    assert!(drawn(cx, w, "copy-line cache_ttl"), "[Copy line]");
    assert!(drawn(cx, w, &format!("reset-off cache_ttl = {gate}")), "its ↺ disabled, with the reason");
    assert!(dash.posts().is_empty(), "nothing posts");
}

// ── Compaction model and the 0.13.0 rules (§2.6) ──────────────────────

/// On 0.13.0 `match` is the key unset: typed, it posts
/// `{"key":"compaction_model","value":null}`. Red on the parent: `check`
/// refuses `match`.
#[gpui_kit::test]
fn daemon_compaction_match_posts_null_on_0_13(cx: &mut TestAppContext) {
    let (pg, dash) = daemon_page(cx, "match-013", json!({"compaction_model": "anthropic/claude-haiku-5-5"}));
    let w = pg.w;
    find(cx, w, "compaction_model");
    edit(cx, w, "field-compaction_model", "match");
    settle(cx, w, 8);
    assert_eq!(dash.posts(), vec![json!({"key": "compaction_model", "value": null})], "match: unset");
    assert!(drawn(cx, w, "default compaction_model = default match (unset)"), "its default");
}

/// Before 0.13.0 the editor offers `default` (the key unset), not
/// `match`: `default` posts null, `match` is refused here and never sent.
/// Red on the parent: `check` refuses `default`.
#[gpui_kit::test]
fn daemon_compaction_before_0_13_offers_default_not_match(cx: &mut TestAppContext) {
    let (pg, dash) = daemon_page(cx, "match-012", json!({"compaction_model": "anthropic/claude-haiku-5-5"}));
    let w = pg.w;
    version(cx, &pg, "0.12.4");
    find(cx, w, "compaction_model");
    let notes = [
        "This editor takes provider/model, or default to unset. match and provider-small need SynapsCLI 0.13.0.".to_string(),
        "This editor takes match (unset) or provider/model. provider-small and bare model ids can be set only in the config file or the TUI.".to_string(),
    ];
    let note = said(cx, w, "config-note compaction_model", &notes);
    assert_eq!(note.as_deref(), Some(notes[0].as_str()), "before 0.13.0: default, not match");
    edit(cx, w, "field-compaction_model", "match");
    settle(cx, w, 8);
    assert!(dash.posts().is_empty(), "match: refused here");
    assert!(
        matches!(pg.view.read_with(cx, |v, _| v.settings_write("compaction_model")), Some(crate::settings_view::Write::Refused(_))),
        "said under the row"
    );
    edit(cx, w, "field-compaction_model", "default");
    settle(cx, w, 8);
    assert_eq!(dash.posts(), vec![json!({"key": "compaction_model", "value": null})], "default: unset");
    version(cx, &pg, "0.13.0");
    assert_eq!(said(cx, w, "config-note compaction_model", &notes).as_deref(), Some(notes[1].as_str()), "0.13.0: match");
}

// ── The filters ───────────────────────────────────────────────────────

/// The rows a daemon page with some values set and idle exit differing
/// from the running daemon's: `@changed` lists the changed ones only (and
/// lights the chip), `@waiting` the observed wait only. Red on the parent:
/// both are searched as words, and nothing matches.
#[gpui_kit::test]
fn at_changed_and_at_waiting_filter(cx: &mut TestAppContext) {
    let values = json!({"cache_ttl": "1h", "bash_timeout": "120", "daemon.idle_exit_secs": "600", "api_retries": null});
    let (pg, _dash) = dash_page(cx, "filters", NARROW, values, &[("idleExitRunning", json!(30))]);
    let w = pg.w;
    // Split panes as the file says, no wait there: the split-on lane's
    // views start with them on and no file read.
    changed(cx, &pg, |v| {
        let s = &mut v.app_settings;
        (s.split_file, s.split_chosen) = (s.split, s.split);
    });
    find(cx, w, "@changed");
    let rows = listed(cx, &pg);
    for r in ["config-cache_ttl", "config-bash_timeout", "config-daemon.idle_exit_secs"] {
        assert!(rows.iter().any(|x| x == r), "@changed: {r} listed: {rows:?}");
    }
    assert!(!rows.iter().any(|x| x == "config-api_retries"), "@changed: an unset row isn't: {rows:?}");
    assert!(rows.iter().all(|r| !r.starts_with("session-") && !r.starts_with("fact-")), "no session or fact row: {rows:?}");
    assert!(drawn(cx, w, "settings-changed-chip on"), "the chip lit");
    find(cx, w, "@waiting");
    assert_eq!(listed(cx, &pg), vec!["config-daemon.idle_exit_secs".to_string()], "@waiting: the observed wait only");
    assert!(!drawn(cx, w, "settings-changed-chip on"), "the chip not lit");
    find(cx, w, "@changed @waiting");
    assert_eq!(listed(cx, &pg), vec!["config-daemon.idle_exit_secs".to_string()], "both: and");
}

/// Observed waits only: Split differing from the launch's, idle exit
/// differing from the running daemon's, and every unobserved key saved
/// this run (none of which waits). The summary's count and `@waiting`
/// both say 2. Red on the parent: no count.
#[gpui_kit::test]
fn waiting_counts_only_observed_waits(cx: &mut TestAppContext) {
    let values = json!({"cache_ttl": null, "api_retries": "2", "daemon.idle_exit_secs": "600"});
    let (pg, dash) = dash_page(cx, "waiting", NARROW, values, &[("idleExitRunning", json!(30))]);
    let w = pg.w;
    changed(cx, &pg, |v| {
        let s = &mut v.app_settings;
        s.split_file = !s.split;
        s.split_chosen = s.split_file;
    });
    // Unobserved keys saved this run.
    find(cx, w, "cache_ttl");
    click(cx, w, "choice cache_ttl 1h");
    find(cx, w, "api_retries");
    edit(cx, w, "field-api_retries", "4");
    settle(cx, w, 8);
    assert_eq!(dash.posts().len(), 2, "both saved");
    find(cx, w, "");
    let link = said(cx, w, "settings-waiting-link", &["2 wait".to_string(), "2 waiting".to_string()]);
    assert_eq!(link.as_deref(), Some("2 wait"), "two observed waits");
    find(cx, w, "@waiting");
    let mut rows = listed(cx, &pg);
    rows.sort();
    assert_eq!(rows, vec!["app-split".to_string(), "config-daemon.idle_exit_secs".to_string()], "@waiting: the same two");
    find(cx, w, "");
    click(cx, w, "settings-waiting-link = 2 wait");
    assert_eq!(pg.view.read_with(cx, |v, _| v.settings_query()), "@waiting", "the link sets the filter");
}

/// The Changed filter and a query: and. `@changed bash` lists the changed
/// bash rows only; the chip toggles `@changed` in the query, and the
/// summary's link sets it. Red on the parent: no chip.
#[gpui_kit::test]
fn changed_filter_and_query_and(cx: &mut TestAppContext) {
    let values = json!({"bash_timeout": "120", "bash_max_timeout": null, "cache_ttl": "1h"});
    let (pg, _dash) = daemon_page(cx, "changed-and", values);
    let w = pg.w;
    find(cx, w, "@changed bash");
    assert_eq!(listed(cx, &pg), vec!["config-bash_timeout".to_string()], "changed and bash");
    find(cx, w, "bash");
    let all = listed(cx, &pg);
    assert!(all.iter().any(|r| r == "config-bash_max_timeout"), "bash alone: {all:?}");
    assert!(drawn(cx, w, "settings-changed-chip = Changed 2"), "the chip's count");
    click(cx, w, "settings-changed-chip = Changed 2");
    assert_eq!(pg.view.read_with(cx, |v, _| v.settings_query()), "bash @changed", "the chip adds the filter");
    assert_eq!(listed(cx, &pg), vec!["config-bash_timeout".to_string()], "and");
    assert!(drawn(cx, w, "settings-changed-chip on"));
    click(cx, w, "settings-changed-chip = Changed 2");
    assert_eq!(pg.view.read_with(cx, |v, _| v.settings_query()), "bash", "and takes it away");
    find(cx, w, "");
    click(cx, w, "settings-changed-link = 2 changed");
    assert_eq!(pg.view.read_with(cx, |v, _| v.settings_query()), "@changed", "the summary's link sets it");
}

/// The tree marks a category (and its group) that has changed rows, and
/// the scope bar a scope that has. Red on the parent: no marks.
#[gpui_kit::test]
fn tree_marks_categories_with_changes(cx: &mut TestAppContext) {
    let (pg, _dash) = dash_page(cx, "tree-marks", WIDE, json!({"cache_ttl": "1h", "api_retries": null}), &[]);
    let w = pg.w;
    assert!(drawn(cx, w, "settings-tree Daemon config › Context & cache"), "the tree");
    assert!(drawn(cx, w, "settings-tree-mark Daemon config › Context & cache"), "Context & cache: changed");
    assert!(drawn(cx, w, "settings-tree-mark Daemon config"), "and its group");
    assert!(!drawn(cx, w, "settings-tree-mark Daemon config › Agent"), "Agent: none");
    assert!(!drawn(cx, w, "settings-tree-mark This app › Look"), "Look: none yet");
    assert!(drawn(cx, w, "settings-scope-mark Daemon") && !drawn(cx, w, "settings-scope-mark App"), "the scope bar");
    find(cx, w, "text_size");
    click(cx, w, "dropdown text-size");
    click(cx, w, "option text-size 18");
    saved(cx, &pg);
    find(cx, w, "");
    assert!(drawn(cx, w, "settings-tree-mark This app › Look"), "Look: text size set");
    assert!(drawn(cx, w, "settings-scope-mark App"), "App too");
}

/// At 1280 the open row's write line wraps inside the row: a long write
/// path, every line of it inside the pane, nothing clipped. Red on the
/// parent: no line.
#[gpui_kit::test]
fn open_row_at_1280_wraps_without_clipping(cx: &mut TestAppContext) {
    let long = format!("~/{}/config", ["a-rather-long-folder-name"; 8].join("/"));
    let (pg, _dash) = dash_page(cx, "wrap-1280", (1280., 800.), json!({"cache_ttl": "hybrid"}), &[("writePath", json!(long))]);
    let w = pg.w;
    find(cx, w, "cache_ttl");
    open_row(cx, w, "cache_ttl");
    let dest = format!("write-to cache_ttl = {long} through synaps-dash");
    assert!(drawn(cx, w, &dest), "the destination");
    let (line, to, row, pane) = (
        at(cx, w, "write-line cache_ttl = cache_ttl = hybrid"),
        at(cx, w, &dest),
        at(cx, w, "row config-cache_ttl"),
        at(cx, w, "settings-pane"),
    );
    let inside = |b: Bounds<Pixels>, o: Bounds<Pixels>| b.left() >= o.left() - px(0.5) && b.right() <= o.right() + px(0.5);
    assert!(inside(line, row) && inside(to, row) && inside(row, pane), "inside: {line:?} {to:?} in {row:?} in {pane:?}");
    assert!(to.size.height > px(20.), "the path wraps: {to:?}");
    assert!(to.bottom() <= row.bottom() + px(0.5), "nothing below the row: {to:?} in {row:?}");
}
