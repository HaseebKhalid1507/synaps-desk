//! Settings PR 8 (settings-overhaul PLAN v3.2 §4, "PR 8"): Changed,
//! defaults, reset, the write line and the filters, for App and Daemon
//! rows, driven through the UI. Changed means set explicitly (§2.3): the
//! key in settings.json (not absent, not null), or the dash's value not
//! null; never displayed equality. A reset writes `null` (App) or posts
//! `{"key": k, "value": null}` (Daemon). Unknown is not unset.
//!
//! Each case's doc says what turns it red on the parent (`d547c50`).

use gpui_kit::{AnyWindowHandle, AppContext as _, Bounds, Pixels, TestAppContext, px};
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

/// `theme` picked in the Theme row's grid (PR 11a; the picker its door
/// opened before): the row opened by its button, the theme brought into
/// view and clicked.
fn pick_theme(cx: &mut TestAppContext, w: AnyWindowHandle, theme: &str) {
    click(cx, w, "theme-button");
    let sel = format!("theme-option {theme}");
    super::settings_continuity_tests::wheel_to(cx, w, &sel);
    click(cx, w, &sel);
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
    pick_theme(cx, w, &followed);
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
    pick_theme(cx, w, "paper");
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
    pick_theme(cx, w, "paper");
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
    pick_theme(cx, w, "paper");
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

// ── Round 2 (Shady #124): overlaps and incomplete sources ─────────────

/// Settings left: Usage's key.
fn leave_settings(cx: &mut TestAppContext, pg: &Page) {
    let usage = crate::views::view_keys(cfg!(target_os = "macos"), cfg!(target_os = "linux")).1;
    super::keys_tests::press(cx, pg.w, usage);
    settle(cx, pg.w, 8);
    assert_eq!(pg.view.read_with(cx, |v, _| v.model.tabs.view()), Some(crate::tabs::Kind::Usage), "Usage's key leaves Settings");
}

/// Settings left and opened again (its key): a second opening, which
/// reads the file's bindings again.
fn reopen_settings(cx: &mut TestAppContext, pg: &Page) {
    leave_settings(cx, pg);
    open_settings(cx, pg);
}

/// Theme picked `paper` in its grid, and saved.
fn theme_paper(cx: &mut TestAppContext, pg: &Page) {
    app_theme(cx, pg.w);
    pick_theme(cx, pg.w, "paper");
    saved(cx, pg);
    press_escape(cx, pg.w);
}

/// Shady #124 P2-2: two openings of Settings. The first one's read of the
/// file's bindings is held after it read the file; a write lands, and a
/// second opening reads and applies the file; the first one's, let go
/// last, is older than the second's and changes nothing. Set: Theme saved
/// `paper`. Reset: Theme set before, then its ↺. The binding, the ↺, the
/// count, `@changed` and the file all say the write. Red on `5226bc0`:
/// one fence for every read, cleared as the second begins: the first
/// one's word comes back.
#[gpui_kit::test]
fn a_superseded_binding_read_changes_nothing(cx: &mut TestAppContext) {
    for (case, set) in [("set", true), ("reset", false)] {
        let pg = window(cx, &format!("read-race-two-{case}"), NARROW);
        let w = pg.w;
        if !set {
            open_settings(cx, &pg);
            theme_paper(cx, &pg);
            assert!(set_in_file(&pg, "theme"), "{case}: Theme set first: {}", file(&pg));
            leave_settings(cx, &pg);
        }
        let held = crate::settings_saved::gate::hold_read();
        open_settings(cx, &pg);
        if set {
            theme_paper(cx, &pg);
        } else {
            app_theme(cx, w);
            reset(cx, w, "theme");
            saved(cx, &pg);
        }
        assert_eq!(set_in_file(&pg, "theme"), set, "{case}: the write landed: {}", file(&pg));
        reopen_settings(cx, &pg);
        drop(held);
        settle(cx, w, 8);
        app_theme(cx, w);
        assert_eq!(drawn(cx, w, "changed theme"), set, "{case}: the binding is the write's");
        assert_eq!(drawn(cx, w, "reset theme"), set, "{case}: its ↺ too");
        find(cx, w, "");
        let n = usize::from(set);
        assert!(drawn(cx, w, &format!("settings-changed-link = {n} changed")), "{case}: counted {n}");
        find(cx, w, "@changed");
        assert_eq!(listed(cx, &pg).iter().any(|r| r == "app-theme"), set, "{case}: @changed: {:?}", listed(cx, &pg));
        assert_eq!(set_in_file(&pg, "theme"), set, "{case}: the file: {}", file(&pg));
    }
}

/// The OS's reduced-motion word, read through the app's adapter (what the
/// platform's readings call), never the kit's flag set by hand.
fn os_says(cx: &mut TestAppContext, w: AnyWindowHandle, reduced: bool) {
    cx.update(|cx| crate::motion::os_reading(reduced, cx));
    settle(cx, w, 8);
}

fn level_now(cx: &mut TestAppContext) -> Level {
    cx.update(|cx| Level::current(cx))
}

fn kit_reduces(cx: &mut TestAppContext) -> bool {
    cx.update(|cx| cx.reduce_motion())
}

/// Shady #124 P2-3: Motion's reset adopts the OS's word as last read,
/// though a pin kept that reading from the kit's flag; both directions.
/// Followed, then pinned; the OS changes to the pin's level while pinned:
/// the pin holds, and its meta says it is the default's value now; reset,
/// the level is the OS's now with no new reading, and the next reading is
/// followed. Red on `5226bc0`: the meta and the reset use the flag as it
/// was before the pin.
#[gpui_kit::test]
fn motion_reset_adopts_the_os_as_last_read(cx: &mut TestAppContext) {
    let os_level = |r: bool| if r { Level::Reduced } else { Level::Full };
    for (case, first, pin) in [("reduced, pinned full", true, Level::Full), ("full, pinned reduced", false, Level::Reduced)] {
        let pg = page(cx, &format!("motion-heard-{}", pin.key()), NARROW);
        let w = pg.w;
        // Nothing pinned: as a launch with no choice saved.
        cx.update(Level::follow_os);
        os_says(cx, w, first);
        assert_eq!(level_now(cx), os_level(first), "{case}: following the OS");
        find(cx, w, "motion");
        click(cx, w, &format!("choice motion {}", pin.key()));
        saved(cx, &pg);
        assert_eq!(file(&pg)["motion"], json!(pin.key()), "{case}: pinned");
        os_says(cx, w, !first);
        assert_eq!(level_now(cx), pin, "{case}: the pin holds");
        assert_eq!(kit_reduces(cx), pin != Level::Full, "{case}: the kit's flag the pin's");
        assert!(drawn(cx, w, "default motion = set · same as the default"), "{case}: the OS says the pin's level now");
        reset(cx, w, "motion");
        saved(cx, &pg);
        assert!(!set_in_file(&pg, "motion"), "{case}: null: {}", file(&pg));
        assert_eq!(level_now(cx), os_level(!first), "{case}: the OS's word now, with no new reading");
        assert_eq!(kit_reduces(cx), !first, "{case}: the kit's flag the OS's");
        os_says(cx, w, first);
        assert_eq!(level_now(cx), os_level(first), "{case}: the next reading followed");
        assert!(!drawn(cx, w, "changed motion"), "{case}: not changed");
    }
}

/// Shady #124 P2-3: a level pinned before the OS's first reading (the
/// portal answers a moment after the launch). The reading, while pinned,
/// moves nothing, and the meta says the pin is not the default's value;
/// reset, the level is that reading's. Red on `5226bc0`: the reading
/// takes the kit's flag over the pin, and the reset restores the flag
/// from before the pin, which no reading had reached.
#[gpui_kit::test]
fn motion_pinned_before_the_first_reading_resets_to_it(cx: &mut TestAppContext) {
    let pg = page(cx, "motion-first-reading", NARROW);
    let w = pg.w;
    find(cx, w, "motion");
    click(cx, w, "choice motion full");
    saved(cx, &pg);
    os_says(cx, w, true);
    assert_eq!(level_now(cx), Level::Full, "the pin holds");
    assert!(!kit_reduces(cx), "the kit's flag the pin's");
    assert!(drawn(cx, w, "default motion = default follows the OS"), "the OS says reduced: not the default's value");
    reset(cx, w, "motion");
    saved(cx, &pg);
    assert_eq!(level_now(cx), Level::Reduced, "the first reading's level");
    assert!(kit_reduces(cx), "the kit's flag too");
}

/// A local daemon's config folder (its `config` holding `text`), gone
/// with the case.
struct Config(std::path::PathBuf);

impl Config {
    fn new(name: &str, text: &str) -> Config {
        let dir = std::env::temp_dir().join(format!("synaps-desk-config-{name}-{}-{:?}", std::process::id(), std::thread::current().id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("the folder");
        std::fs::write(dir.join("config"), text).expect("its config");
        Config(dir)
    }

    /// Its config as this app reads a local daemon's (`read_reference`).
    fn read(&self) -> crate::settings_rows::Reference {
        crate::settings::read_reference(&self.0, None)
    }
}

impl Drop for Config {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn clipboard(cx: &mut TestAppContext) -> Option<String> {
    cx.read_from_clipboard().and_then(|c| c.text())
}

/// Shady #124 P2-4: a CONFIG row whose value is the local file's (no dash,
/// or a dash that doesn't expose the key): the row, its binding, the open
/// row's read line, Copy line and its ↺'s reason all say the file's `1h`.
/// Red on `5226bc0`: the read line made up from nothing, `cache_ttl =
/// auto`.
#[gpui_kit::test]
fn a_config_row_read_from_the_local_file_reads_its_line(cx: &mut TestAppContext) {
    for (case, values) in [("no dash", None), ("a dash without the key", Some(json!({"api_retries": "3"})))] {
        let name = format!("local-line-{}", values.is_some());
        let pg = page(cx, &name, NARROW);
        let w = pg.w;
        let config = Config::new(&name, "cache_ttl = 1h\n");
        let _dash = values.map(|values| {
            let dash = Dash::new(values);
            local(cx, &pg, &dash);
            dash
        });
        changed(cx, &pg, |v| {
            v.model.daemon = Some(crate::model::Daemon { version: "0.13.0".into(), profile: None, pid: 7 });
            v.model.conn = crate::model::ConnState::Connected("0.13.0".into());
            v.dash.local = Some(Ok(()));
            v.settings.set_reference(Some(config.read()));
        });
        find(cx, w, "cache_ttl");
        assert!(drawn(cx, w, "locked cache_ttl = 1h"), "{case}: the file's value");
        assert!(drawn(cx, w, "changed cache_ttl"), "{case}: set in the file: changed");
        open_row(cx, w, "cache_ttl");
        assert!(drawn(cx, w, "read-line cache_ttl = cache_ttl = 1h"), "{case}: the line as the file has it");
        assert!(!drawn(cx, w, "read-line cache_ttl = cache_ttl = auto"), "{case}: never made up");
        let why = "the daemon's values are unknown here";
        assert!(drawn(cx, w, &format!("write-why cache_ttl = {why}")), "{case}: why it can't be changed here");
        assert!(drawn(cx, w, &format!("reset-off cache_ttl = {why}")), "{case}: its ↺ off, for the same reason");
        click(cx, w, "copy-line cache_ttl");
        assert_eq!(clipboard(cx).as_deref(), Some("cache_ttl = 1h"), "{case}: copied as read");
    }
}

/// Shady #124 P2-5: a More row's value past 256 B, a two-byte character
/// across the cut: its read line is a preview and says so, its whole
/// length with it, and has no Copy line (the app holds 256 B a value,
/// PLAN §3.6 Part 1, and nothing more); a short value's line copies whole.
/// Red on `5226bc0`: Copy line copies the start and an `…` as the line.
#[gpui_kit::test]
fn a_reference_line_past_256_bytes_is_a_preview(cx: &mut TestAppContext) {
    // 252 bytes, then `é` across byte 256's cut, then 80 more.
    let long = format!("{}é{}", "a,".repeat(126), ",b".repeat(40));
    let pg = page(cx, "reference-preview", NARROW);
    let w = pg.w;
    let config = Config::new("reference-preview", &format!("tools.always_loaded = {long}\nprocess_scopes = off\n"));
    changed(cx, &pg, |v| v.settings.set_reference(Some(config.read())));
    cx.write_to_clipboard(gpui_kit::ClipboardItem::new_string("before".into()));
    find(cx, w, "tools.always_loaded");
    open_row(cx, w, "tools.always_loaded");
    let kept = &long[..252];
    assert!(drawn(cx, w, &format!("read-line tools.always_loaded = tools.always_loaded = {kept}…")), "its start, as read");
    let said = format!("read-cut tools.always_loaded = a preview: the first 252 of {} bytes", long.len());
    assert!(drawn(cx, w, &said), "a preview, and its whole length");
    assert!(!drawn(cx, w, "copy-line tools.always_loaded"), "no Copy line: not all of it is held");
    assert_eq!(clipboard(cx).as_deref(), Some("before"), "nothing copied");
    let held = pg.view.read_with(cx, |v, _| v.settings.reference_value("tools.always_loaded")).expect("read");
    assert!(held.len() <= crate::settings_rows::REFERENCE_MAX, "held: {} B", held.len());
    find(cx, w, "process_scopes");
    open_row(cx, w, "process_scopes");
    assert!(drawn(cx, w, "read-line process_scopes = process_scopes = off"), "a short one's line");
    click(cx, w, "copy-line process_scopes");
    assert_eq!(clipboard(cx).as_deref(), Some("process_scopes = off"), "copied whole");
}

/// The find's text, as its field holds it.
fn field_text(cx: &mut TestAppContext, pg: &Page) -> String {
    pg.view.read_with(cx, |v, cx| v.settings_find.read(cx).value().to_string())
}

/// The words the find searches for.
fn searched(cx: &mut TestAppContext, pg: &Page) -> Vec<String> {
    pg.view.read_with(cx, |v, _| {
        v.settings.view.borrow().as_ref().map(|s| s.search.query().words().map(String::from).collect()).unwrap_or_default()
    })
}

/// `text` typed over all the find holds.
fn type_find(cx: &mut TestAppContext, w: AnyWindowHandle, text: &str) {
    click(cx, w, "settings-find");
    let mut vcx = gpui_kit::VisualTestContext::from_window(w, cx);
    vcx.simulate_keystrokes(if cfg!(target_os = "macos") { "cmd-a backspace" } else { "ctrl-a backspace" });
    if !text.is_empty() {
        vcx.simulate_input(text);
    }
    settle(cx, w, 8);
}

/// Shady #124 P3-1: the Changed chip at the find's caps: 247, 248 and 256
/// bytes of words, 256 ending in a two-byte character, and 17 words. On,
/// the filter is on, the field holds the user's text whole and the
/// filter's word after it, and no `@` word is searched for; off, the field
/// holds the user's text again. Red on `5226bc0`: past 247 bytes the
/// chip's word is cut to `@change` (a word searched for) or lost, and
/// after 16 words it is never read.
#[gpui_kit::test]
fn the_changed_chip_holds_at_the_finds_caps(cx: &mut TestAppContext) {
    let (pg, _dash) = daemon_page(cx, "chip-caps", json!({"cache_ttl": "1h"}));
    let w = pg.w;
    let words = (0..17).map(|i| format!("w{i}")).collect::<Vec<_>>().join(" ");
    for (case, text) in [
        ("247 bytes", "a".repeat(247)),
        ("248 bytes", "a".repeat(248)),
        ("256 bytes", "a".repeat(256)),
        ("256 bytes, a two-byte character last", format!("{}é", "a".repeat(254))),
        ("17 words", words),
    ] {
        type_find(cx, w, &text);
        assert_eq!(field_text(cx, &pg), text, "{case}: typed");
        assert!(!drawn(cx, w, "settings-changed-chip on"), "{case}: the chip off");
        click(cx, w, "settings-changed-chip = Changed 1");
        assert!(drawn(cx, w, "settings-changed-chip on"), "{case}: the chip turns the filter on");
        assert_eq!(field_text(cx, &pg), format!("{text} @changed"), "{case}: the user's text whole, the filter's word after it");
        let words = searched(cx, &pg);
        assert!(words.iter().all(|w| !w.starts_with('@')), "{case}: no @ word searched for: {words:?}");
        click(cx, w, "settings-changed-chip = Changed 1");
        assert!(!drawn(cx, w, "settings-changed-chip on"), "{case}: and off");
        assert_eq!(field_text(cx, &pg), text, "{case}: the user's text again");
    }
}

/// Shady #124 P3-1, the rebuilt field: the find's input is made anew as
/// its Settings tab closes (its text and history go); that input's cap
/// counts the words' bytes too, so the chip's word fits at 248 bytes there
/// as in the first. Red without it (mutant R16): the chip's word refused,
/// the field left at 248 bytes.
#[gpui_kit::test]
fn the_changed_chip_holds_at_the_cap_in_a_rebuilt_find(cx: &mut TestAppContext) {
    let pg = page(cx, "chip-rebuilt", NARROW);
    let w = pg.w;
    type_find(cx, w, "bash");
    let first = pg.view.read_with(cx, |v, _| v.settings_find.entity_id());
    pg.view.update(cx, |v, cx| {
        let ix = v.model.tabs.iter().position(|t| t.kind == crate::tabs::Kind::Settings).expect("the Settings tab");
        v.close_tab(ix);
        cx.notify();
    });
    settle(cx, w, 8);
    open_settings(cx, &pg);
    assert_ne!(pg.view.read_with(cx, |v, _| v.settings_find.entity_id()), first, "the find's input made anew");
    let text = "a".repeat(248);
    type_find(cx, w, &text);
    assert_eq!(field_text(cx, &pg), text, "typed");
    click(cx, w, "settings-changed-chip");
    assert!(drawn(cx, w, "settings-changed-chip on"), "the chip turns the filter on");
    assert_eq!(field_text(cx, &pg), format!("{text} @changed"), "the user's text whole, the filter's word after it");
}

/// The find's refusal, under it.
const FIND_REFUSED: &str = "settings-find-note Not pasted: this field takes at most 256 bytes.";

/// A kit action on the input focused, then frames.
fn kit(cx: &mut TestAppContext, w: AnyWindowHandle, a: impl gpui_kit::Action) {
    cx.update_window(w, |_, window, cx| window.dispatch_action(Box::new(a), cx)).expect("the window");
    cx.run_until_parked();
    settle(cx, w, 4);
}

/// `text` on the clipboard, pasted into the find over its selection.
fn paste_find(cx: &mut TestAppContext, w: AnyWindowHandle, text: &str) {
    cx.write_to_clipboard(gpui_kit::ClipboardItem::new_string(text.to_string()));
    kit(cx, w, gpui_kit::component::input::Paste);
}

/// The find's first character selected: its caret home, then one right,
/// Shift held.
fn select_first(cx: &mut TestAppContext, w: AnyWindowHandle) {
    let mut vcx = gpui_kit::VisualTestContext::from_window(w, cx);
    vcx.simulate_keystrokes("home shift-right");
    settle(cx, w, 4);
}

fn find_charge(cx: &mut TestAppContext, pg: &Page) -> u32 {
    pg.view.update(cx, |v, _| v.field_guard(crate::settings_editor::Field::Find).charge())
}

fn find_resets(cx: &mut TestAppContext, pg: &Page) -> u32 {
    pg.view.update(cx, |v, _| v.field_guard(crate::settings_editor::Field::Find).resets)
}

/// Shady #124 R2-P3-1: the find takes by paste what it takes typed, on
/// the input `case`. Its 256 bytes are its words' (the filter words have
/// a room of their own), and the paste's cap counts them as its
/// validator does: the field with the chip's word (257 bytes, 248 of
/// words) copied whole and pasted into the empty find; one `a` of it
/// replaced; both filters, a two-byte character replaced by a three-byte
/// one (256 bytes of words, 274 in all). Refused: one byte of words more,
/// and 257 bytes of words pasted whole. Charged: the bytes, the filter
/// words' too. At the history's budget the find is reset first, on the
/// same input, and the paste (both filters) made on it. Red on `63f4f4f`:
/// every paste past 256 bytes in all is refused.
fn the_find_pastes_as_it_types(cx: &mut TestAppContext, pg: &Page, case: &str) {
    use crate::settings_editor::{EditGuard, FIND_BUDGET, FIND_CAP};
    let w = pg.w;
    let words = "a".repeat(248);
    let whole = format!("{words} @changed");
    type_find(cx, w, &words);
    click(cx, w, "settings-changed-chip");
    assert_eq!(field_text(cx, pg), whole, "{case}: the chip's word after the words");
    // The chip took the focus: the find's back.
    click(cx, w, "settings-find");
    kit(cx, w, gpui_kit::component::input::SelectAll);
    kit(cx, w, gpui_kit::component::input::Copy);
    assert_eq!(clipboard(cx).as_deref(), Some(whole.as_str()), "{case}: copied whole");
    type_find(cx, w, "");
    let charged = find_charge(cx, pg);
    kit(cx, w, gpui_kit::component::input::Paste);
    assert_eq!(field_text(cx, pg), whole, "{case}: pasted whole");
    assert!(drawn(cx, w, "settings-changed-chip on"), "{case}: the filter on");
    assert!(!drawn(cx, w, FIND_REFUSED), "{case}: no note");
    assert_eq!(
        find_charge(cx, pg) - charged,
        EditGuard::charge_of(0, whole.len(), false),
        "{case}: its bytes charged, the filter word's too"
    );
    select_first(cx, w);
    paste_find(cx, w, "b");
    assert_eq!(field_text(cx, pg), format!("b{} @changed", "a".repeat(247)), "{case}: one `a` replaced");
    // Both filters typed first (a filter word half typed is a word of
    // the 256), then a space before them, then the words before that (a
    // word typed against `@changed` would be one word with it).
    type_find(cx, w, "@changed @waiting");
    let mut vcx = gpui_kit::VisualTestContext::from_window(w, cx);
    vcx.simulate_keystrokes("home space home");
    vcx.simulate_input(&format!("é{}", "a".repeat(253)));
    settle(cx, w, 4);
    assert_eq!(field_text(cx, pg), format!("é{} @changed @waiting", "a".repeat(253)), "{case}: typed, 255 bytes of words");
    select_first(cx, w);
    paste_find(cx, w, "日");
    let at_cap = format!("日{} @changed @waiting", "a".repeat(253));
    assert_eq!(field_text(cx, pg), at_cap, "{case}: 256 bytes of words, both filters");
    assert!(!drawn(cx, w, FIND_REFUSED), "{case}: nothing refused");
    paste_find(cx, w, "x");
    assert_eq!(field_text(cx, pg), at_cap, "{case}: 257 bytes of words refused whole");
    assert!(drawn(cx, w, FIND_REFUSED), "{case}: the note");
    type_find(cx, w, "");
    paste_find(cx, w, &"q".repeat(FIND_CAP + 1));
    assert_eq!(field_text(cx, pg), "", "{case}: a query of 257 bytes refused whole");
    // The history's budget: distinct whole replacements until the next
    // one (both filters, over 256 bytes) passes it.
    let both = format!("{} @changed @waiting", "a".repeat(FIND_CAP));
    let input = pg.view.read_with(cx, |v, _| v.settings_find.entity_id());
    let was = find_resets(cx, pg);
    for i in 0.. {
        assert!(i < 20, "{case}: the budget reached");
        kit(cx, w, gpui_kit::component::input::SelectAll);
        paste_find(cx, w, &format!("{i:03}{}", "n".repeat(FIND_CAP - 3)));
        if find_charge(cx, pg) + EditGuard::charge_of(FIND_CAP, both.len(), false) > FIND_BUDGET {
            break;
        }
    }
    assert_eq!(find_resets(cx, pg), was, "{case}: no reset yet");
    kit(cx, w, gpui_kit::component::input::SelectAll);
    paste_find(cx, w, &both);
    assert_eq!(find_resets(cx, pg), was + 1, "{case}: reset first");
    assert_eq!(pg.view.read_with(cx, |v, _| v.settings_find.entity_id()), input, "{case}: on the same input");
    assert_eq!(field_text(cx, pg), both, "{case}: then pasted");
}

/// [`the_find_pastes_as_it_types`] on the find's first input.
#[gpui_kit::test]
fn the_find_pastes_as_it_types_in_its_first_input(cx: &mut TestAppContext) {
    let pg = page(cx, "find-paste", NARROW);
    the_find_pastes_as_it_types(cx, &pg, "the first input");
}

/// [`the_find_pastes_as_it_types`] on the input made anew as the Settings
/// tab closes (its validator built in `new_field`, not at the launch).
#[gpui_kit::test]
fn the_find_pastes_as_it_types_in_a_rebuilt_input(cx: &mut TestAppContext) {
    let pg = page(cx, "find-paste-rebuilt", NARROW);
    let w = pg.w;
    type_find(cx, w, "bash");
    let first = pg.view.read_with(cx, |v, _| v.settings_find.entity_id());
    pg.view.update(cx, |v, cx| {
        let ix = v.model.tabs.iter().position(|t| t.kind == crate::tabs::Kind::Settings).expect("the Settings tab");
        v.close_tab(ix);
        cx.notify();
    });
    settle(cx, w, 8);
    open_settings(cx, &pg);
    assert_ne!(pg.view.read_with(cx, |v, _| v.settings_find.entity_id()), first, "the find's input made anew");
    the_find_pastes_as_it_types(cx, &pg, "a rebuilt input");
}

/// Shady #124 R2-P3-1: the find's history budget counts a paste's bytes,
/// its filter words' too, though its cap counts its words alone. The
/// find's charge is brought to where replacing its text with both
/// filters and 256 bytes of words (274 bytes) passes the budget in bytes
/// but would not in words: the find is reset first and the paste made on
/// it, so one undo gives the text back. Red with the budget counting the
/// words (mutant Q7): the paste made, then the history reset at the
/// budget, nothing to undo.
#[gpui_kit::test]
fn the_finds_budget_counts_a_pastes_bytes(cx: &mut TestAppContext) {
    use crate::settings_editor::{EditGuard, FIND_BUDGET};
    let pg = page(cx, "find-paste-budget", NARROW);
    let w = pg.w;
    let both = format!("{} @changed @waiting", "a".repeat(256));
    // The charge `c`, `typed` bytes typed into the empty find (2 each), and
    // the paste of `len` bytes over them predicted.
    let after = |c: u32, typed: usize, len: usize| c + 2 * typed as u32 + EditGuard::charge_of(typed, len, false);
    let block = |i: usize| format!("{i:03}{}", "m".repeat(125));
    type_find(cx, w, "");
    paste_find(cx, w, &block(0));
    for i in 1.. {
        assert!(i < 40, "the budget reached");
        // Cleared from its 128 bytes, could 256 bytes typed reach the edge?
        if after(find_charge(cx, &pg) + EditGuard::charge_of(128, 0, false), 256, both.len()) > FIND_BUDGET {
            break;
        }
        kit(cx, w, gpui_kit::component::input::SelectAll);
        paste_find(cx, w, &block(i));
    }
    type_find(cx, w, "");
    let c = find_charge(cx, &pg);
    let m = (1..=256).find(|&m| after(c, m, both.len()) > FIND_BUDGET).expect("within the find's cap");
    assert!(after(c, m, 256) <= FIND_BUDGET, "in words it would not pass: {c}, {m} typed");
    let typed = "a".repeat(m);
    let mut vcx = gpui_kit::VisualTestContext::from_window(w, cx);
    vcx.simulate_input(&typed);
    settle(cx, w, 4);
    assert_eq!(find_charge(cx, &pg), c + 2 * m as u32, "each byte typed charged 2");
    let was = find_resets(cx, &pg);
    kit(cx, w, gpui_kit::component::input::SelectAll);
    paste_find(cx, w, &both);
    assert_eq!(field_text(cx, &pg), both, "pasted");
    assert_eq!(find_resets(cx, &pg), was + 1, "reset");
    kit(cx, w, gpui_kit::component::input::Undo);
    assert_eq!(field_text(cx, &pg), typed, "reset first: one undo gives the text back");
}
