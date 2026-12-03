//! Settings PR 11a (settings-overhaul PLAN v3.2 §1.6.2–§1.6.3, §1.10's
//! "Pickers with live preview", and §4 PR 11's tests for theme and accent):
//! the top bar's theme control is gone. Settings › Look's Theme row opens a
//! grid: Follow the Synaps config and the 20 themes, each with its three
//! colours, in two columns, the current one marked. Its Accent row has 7
//! swatches (the theme's own and the 6 presets) and, open, a hex field.
//! Each saves through the app's one writer. Ctrl K's Change theme… and
//! Change accent… preview across the window as the selection moves,
//! commit once through that writer, and put the raw binding back on a
//! cancel: Esc, a click outside, the tab under it closed, the window
//! losing focus.
//!
//! Each case's doc says what turns it red on the parent (`dd0c16e`).

use std::path::PathBuf;

use gpui_kit::{
    AnyWindowHandle, AppContext as _, Bounds, Entity, Focusable as _, Modifiers, MouseButton, MouseDownEvent, MouseUpEvent, Pixels,
    PlatformInput, TestAppContext, VisualTestContext, point, px,
};
use serde_json::{Value, json};

use super::keys_tests::{press, repeat};
use super::settings_continuity_tests::{
    NARROW, Page, changed, click, drawn, find, input, open_settings, page, painted, saved, wheel_to, window,
};
use super::settings_rows_ui_tests::{delta, idle_for, meters};
use super::{motion_level, settle, wait};
use crate::app::AppView;
use crate::motion::Level;
use crate::settings_saved::STORE;
use crate::theme::{PRESETS, to_hex};

// ── the fixture ───────────────────────────────────────────────────────

/// What the window is painted with: the theme's name and the accent.
fn scheme(cx: &mut TestAppContext) -> (String, Option<u32>) {
    cx.update(|cx| {
        let c = &cx.global::<crate::theme::Scheme>().choice;
        (c.theme.clone(), c.accent)
    })
}

/// The window follows the Synaps config (no theme picked).
fn follows(cx: &mut TestAppContext, pg: &Page) -> bool {
    pg.view.read_with(cx, |v, _| v.theme_follows_config)
}

/// The settings file, byte for byte (none: never written).
fn bytes(pg: &Page) -> Option<Vec<u8>> {
    std::fs::read(&pg.home.0).ok()
}

/// The settings file, as JSON (`{}`: none yet).
fn file(pg: &Page) -> Value {
    std::fs::read_to_string(&pg.home.0).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_else(|| json!({}))
}

/// The receipts the settings file holds, by id.
fn receipt_ids(pg: &Page) -> Vec<String> {
    let mut ids: Vec<String> = file(pg)[STORE]["e"].as_object().map(|e| e.keys().cloned().collect()).unwrap_or_default();
    ids.sort();
    ids
}

/// This test's Synaps config says `theme = <theme>` (its base folder,
/// which following the Synaps config reads), and the window follows it
/// now: the theme it names on screen, nothing saved.
fn config_says(cx: &mut TestAppContext, pg: &Page, theme: &str) -> PathBuf {
    let base = pg.home.0.parent().expect("the settings folder").join("synaps-base");
    std::fs::create_dir_all(&base).expect("a base folder");
    std::fs::write(base.join("config"), format!("theme = {theme}\n")).expect("its config");
    crate::theme::test_home::set_synaps_base(Some(base.clone()));
    let raw = crate::theme::builtin(theme).expect("built in").1;
    changed(cx, pg, |v| v.theme_follows_config = true);
    cx.update(|cx| {
        crate::theme::update(cx, |c| {
            c.theme = theme.into();
            c.raw = raw;
        })
    });
    settle(cx, pg.w, 8);
    base
}

/// The theme's three colours a chip row shows: its canvas, `prompt_fg`
/// and `claude_label`, as the old picker told them apart.
fn chips(name: &str) -> String {
    let raw = crate::theme::builtin(name).expect("built in").1;
    format!("{} {} {}", to_hex(raw.message_bg), to_hex(raw.prompt_fg), to_hex(raw.claude_label))
}

/// This app's Theme row, alone in the App scope (the daemon's read-only
/// `theme` shares its key).
fn theme_row(cx: &mut TestAppContext, w: AnyWindowHandle) {
    find(cx, w, "theme");
    click(cx, w, "settings-scope App");
}

/// The Theme row's grid open (its value button clicked).
fn grid(cx: &mut TestAppContext, w: AnyWindowHandle) {
    theme_row(cx, w);
    click(cx, w, "theme-button");
    assert!(painted(cx, w, "theme-grid").is_some(), "the row open: its grid");
}

/// A grid entry (`follow`, or a theme's name) brought into view and
/// clicked.
fn grid_pick(cx: &mut TestAppContext, w: AnyWindowHandle, entry: &str) {
    let sel = format!("theme-option {entry}");
    wheel_to(cx, w, &sel);
    click(cx, w, &sel);
}

/// The settings lock made impossible to take: a directory in its place.
fn unlockable(pg: &Page) {
    let lock = pg.home.0.with_extension("json.lock");
    std::fs::create_dir_all(lock.parent().expect("its folder")).expect("the folder");
    let _ = std::fs::remove_file(&lock);
    std::fs::create_dir_all(&lock).expect("a directory where the lock goes");
}

// ── Ctrl K ────────────────────────────────────────────────────────────

/// The palette's selected row's title (none: closed, or nothing shown).
fn selected(cx: &mut TestAppContext, view: &Entity<AppView>) -> Option<String> {
    view.read_with(cx, |v, _| v.palette.as_ref().and_then(|p| p.selected()).map(|e| e.title.to_string()))
}

/// The palette's rows as shown, by title.
fn rows(cx: &mut TestAppContext, view: &Entity<AppView>) -> Vec<String> {
    view.read_with(cx, |v, _| {
        v.palette.as_ref().map(|p| p.shown.iter().map(|&i| p.entries()[i].title.to_string()).collect()).unwrap_or_default()
    })
}

fn palette_open(cx: &mut TestAppContext, view: &Entity<AppView>) -> bool {
    view.read_with(cx, |v, _| v.palette.is_some())
}

/// `text` typed into what has the focus.
fn type_in(cx: &mut TestAppContext, w: AnyWindowHandle, text: &str) {
    VisualTestContext::from_window(w, cx).simulate_input(text);
    settle(cx, w, 8);
}

/// Ctrl K (Cmd K), `title` typed, and Enter on the row it finds first,
/// which is `title`'s.
fn command(cx: &mut TestAppContext, pg: &Page, title: &str) {
    press(cx, pg.w, crate::app::palette_keys(cfg!(target_os = "macos")).1);
    type_in(cx, pg.w, title);
    assert_eq!(selected(cx, &pg.view).as_deref(), Some(title), "Ctrl K finds {title}");
    press(cx, pg.w, "enter");
}

/// The theme picker's rows: Follow the Synaps config, then the 20.
fn theme_rows() -> Vec<String> {
    std::iter::once("Follow the Synaps config".to_string()).chain(crate::palettes::THEMES.iter().map(|t| t.0.to_string())).collect()
}

/// The accent picker's rows: the theme's own, the 6 presets, an exact colour.
fn accent_rows() -> Vec<String> {
    std::iter::once("The theme's own".to_string())
        .chain(PRESETS.iter().map(|p| p.0.to_string()))
        .chain(std::iter::once("Exact colour…".to_string()))
        .collect()
}

/// A press and release of the left button at `at`.
fn click_at(cx: &mut TestAppContext, w: AnyWindowHandle, at: gpui_kit::Point<Pixels>) {
    let down =
        MouseDownEvent { button: MouseButton::Left, position: at, modifiers: Modifiers::default(), click_count: 1, first_mouse: false };
    input(cx, w, PlatformInput::MouseDown(down));
    let up = MouseUpEvent { button: MouseButton::Left, position: at, modifiers: Modifiers::default(), click_count: 1 };
    input(cx, w, PlatformInput::MouseUp(up));
    settle(cx, w, 8);
}

/// No session in the demo runs (no glyph beats), as Settings' idle gates
/// start.
fn at_rest(cx: &mut TestAppContext, pg: &Page) {
    pg.view.update(cx, |v, cx| {
        for s in &mut v.model.sessions {
            (s.busy, s.awaiting_input, s.subagents_running) = (false, 0, 0);
            s.workers = Default::default();
        }
        let live = v.panes.cur.live;
        v.model.lives[live].transcript.set_busy(false);
        v.model.rail_gen += 1;
        cx.notify();
    });
    settle(cx, pg.w, 8);
}

// ── the top bar ───────────────────────────────────────────────────────

/// Nothing about themes is left in the top bar: its render names no
/// theme, accent or picker (its swatch, THEME, the picker it opened); the
/// bar's fitting has no THEME to fit; no flag opens a picker at launch.
/// (A source lint: the control had no selector to look for.) Red on the
/// parent: the accent picker's control, its word, `--accent-picker`.
#[test]
fn nothing_about_themes_is_left_in_the_top_bar() {
    let chrome = include_str!("chrome.rs").replace("\r\n", "\n");
    let at = chrome.find("    pub(crate) fn render_top(").expect("the top bar's render");
    let end = chrome[at..].find("\n    }\n").expect("its end") + at;
    let top = chrome[at..end].to_lowercase();
    for word in ["theme", "accent", "picker"] {
        assert!(!top.contains(word), "the top bar's render names `{word}`");
    }
    let fit = include_str!("fit.rs");
    assert!(!fit.contains("pub(crate) theme:"), "the top bar fits no THEME");
    assert!(!include_str!("main.rs").contains("--accent-picker"), "no flag opens a picker");
}

// ── Settings › Look › Theme ───────────────────────────────────────────

/// The Theme row, closed: its value and the current theme's three
/// colours on its button. Open: the grid. Follow the Synaps config, then
/// the 20 themes, each with its three colours, two columns. Red on the
/// parent: the row has the door, no grid.
#[gpui_kit::test]
fn the_theme_row_opens_a_grid_of_follow_and_every_theme_in_two_columns(cx: &mut TestAppContext) {
    let pg = page(cx, "grid", NARROW);
    let w = pg.w;
    config_says(cx, &pg, "dracula");
    theme_row(cx, w);
    assert!(drawn(cx, w, "value theme = dracula · follows the Synaps config"), "its value");
    assert!(drawn(cx, w, &format!("theme-chips = {}", chips("dracula"))), "and the theme's colours on its button");
    assert!(!drawn(cx, w, "app-theme-pick"), "no door");
    grid(cx, w);
    let mut at: Vec<Bounds<Pixels>> = Vec::new();
    for (i, entry) in std::iter::once("follow").chain(crate::palettes::THEMES.iter().map(|t| t.0)).enumerate() {
        let sel = format!("theme-option {entry}");
        wheel_to(cx, w, &sel);
        at.push(painted(cx, w, &sel).unwrap_or_else(|| panic!("{sel}")));
        if i > 0 {
            assert!(drawn(cx, w, &format!("theme-chips {entry} = {}", chips(entry))), "{entry}: its three colours");
        }
    }
    assert!(drawn(cx, w, "theme-option follow"), "Follow the Synaps config first");
    assert_eq!(at.len(), 21, "follow and the 20");
    // Two columns: even entries at one left, odd at another; each pair on
    // one line, as wide as each other.
    let left = |i: usize| f32::from(at[i].left());
    let (l0, l1) = (left(0), left(1));
    assert!(l1 > l0 + 40., "two columns side by side: {l0} {l1}");
    let tops = |i: usize| f32::from(at[i].top()) - f32::from(at[i - i % 2].top());
    for i in 0..at.len() {
        assert_eq!(left(i), if i % 2 == 0 { l0 } else { l1 }, "entry {i}'s column");
        assert_eq!(tops(i), 0., "entry {i} on its pair's line");
        assert!((f32::from(at[i].size.width) - f32::from(at[0].size.width)).abs() < 1., "entry {i}: as wide as the rest");
    }
}

/// The current theme is marked in the grid, and only it: following,
/// Follow the Synaps config; a theme picked, that theme. Red on the
/// parent: no grid.
#[gpui_kit::test]
fn the_grid_marks_the_current_theme(cx: &mut TestAppContext) {
    let pg = page(cx, "grid-mark", NARROW);
    let w = pg.w;
    config_says(cx, &pg, "dracula");
    grid(cx, w);
    let marked = |cx: &mut TestAppContext| -> Vec<String> {
        std::iter::once("follow")
            .chain(crate::palettes::THEMES.iter().map(|t| t.0))
            .filter(|e| painted(cx, w, &format!("theme-on {e}")).is_some())
            .map(String::from)
            .collect()
    };
    wheel_to(cx, w, "theme-option follow");
    assert_eq!(marked(cx), ["follow"], "following: Follow the Synaps config, though dracula shows");
    grid_pick(cx, w, "nord");
    wheel_to(cx, w, "theme-option nord");
    assert_eq!(marked(cx), ["nord"], "nord picked");
}

/// A click in the grid applies at once and saves through the app's one
/// writer: the batch's timer, the file and its receipt; with the settings
/// lock not to be taken, it isn't saved and the row says so. Red on the
/// parent: no grid.
#[gpui_kit::test]
fn a_grid_click_applies_and_saves_through_the_app_writer(cx: &mut TestAppContext) {
    let pg = page(cx, "grid-save", NARROW);
    let w = pg.w;
    grid(cx, w);
    grid_pick(cx, w, "paper");
    assert_eq!(scheme(cx).0, "paper", "applied at once");
    assert!(!follows(cx, &pg), "picked, not followed");
    assert_eq!(bytes(&pg), None, "not written on the UI thread");
    saved(cx, &pg);
    assert_eq!(file(&pg)["theme"], json!("paper"), "the batch wrote it");
    assert_eq!(receipt_ids(&pg), ["app#theme"], "with its receipt");
    let before = bytes(&pg);
    unlockable(&pg);
    grid_pick(cx, w, "gruvbox");
    assert_eq!(scheme(cx).0, "gruvbox", "applied");
    saved(cx, &pg);
    assert_eq!(bytes(&pg), before, "under the lock: not written");
    let why = pg.view.read_with(cx, |v, _| v.settings.app_note.as_ref().map(|n| n.why.to_string())).expect("its failure");
    assert!(why.starts_with("not saved: "), "{why}");
    wheel_to(cx, w, &format!("not-saved theme = {why}"));
}

// ── Settings › Look › Accent ──────────────────────────────────────────

/// The Accent row's 7 swatches, 20 × 20: the theme's own colour and the
/// 6 presets, the current one marked. Red on the parent: the door.
#[gpui_kit::test]
fn the_accent_row_has_the_themes_own_and_six_presets_at_20(cx: &mut TestAppContext) {
    let pg = page(cx, "swatches", NARROW);
    let w = pg.w;
    // Monokai: the accent replaces its `prompt_fg` and `border_active`,
    // and they differ; the theme's own swatch is the "you" colour,
    // `prompt_fg` (dracula's are one colour: `theme-11a` S1).
    config_says(cx, &pg, "monokai");
    find(cx, w, "accent");
    assert!(drawn(cx, w, "accent-swatches"), "the swatches");
    let raw = crate::theme::builtin("monokai").expect("built in").1;
    assert_ne!(raw.prompt_fg, raw.border_active, "two colours to tell apart");
    let own = raw.prompt_fg;
    let all: Vec<(&str, u32)> = std::iter::once(("theme", own)).chain(PRESETS.iter().copied()).collect();
    assert_eq!(all.len(), 7);
    let mut xs = Vec::new();
    for (name, hex) in &all {
        let b = painted(cx, w, &format!("accent-swatch {name}")).unwrap_or_else(|| panic!("{name}'s swatch"));
        assert_eq!((f32::from(b.size.width), f32::from(b.size.height)), (20., 20.), "{name}: 20 × 20");
        assert!(drawn(cx, w, &format!("accent-colour {name} = {}", to_hex(*hex))), "{name}: its colour");
        xs.push(f32::from(b.left()));
    }
    assert!(xs.windows(2).all(|p| p[1] > p[0]), "in a row, the theme's first: {xs:?}");
    let marked: Vec<&str> = all.iter().map(|a| a.0).filter(|n| painted(cx, w, &format!("accent-on {n}")).is_some()).collect();
    assert_eq!(marked, ["theme"], "none set: the theme's own");
    assert!(drawn(cx, w, "value accent = none (the theme's)"), "its value");
}

/// A swatch applies the accent and saves it; the theme's own removes it.
/// Red on the parent: no swatches.
#[gpui_kit::test]
fn an_accent_swatch_applies_and_saves(cx: &mut TestAppContext) {
    let pg = page(cx, "swatch-save", NARROW);
    let w = pg.w;
    find(cx, w, "accent");
    let (name, hex) = PRESETS[1];
    click(cx, w, &format!("accent-swatch {name}"));
    assert_eq!(scheme(cx).1, Some(hex), "applied at once");
    assert!(painted(cx, w, &format!("accent-on {name}")).is_some() && painted(cx, w, "accent-on theme").is_none(), "marked");
    assert!(drawn(cx, w, &format!("value accent = {}", to_hex(hex))), "its value");
    assert_eq!(bytes(&pg), None, "batched");
    saved(cx, &pg);
    assert_eq!(crate::theme::load_accent(&pg.home.0), Some(to_hex(hex)), "saved");
    assert_eq!(receipt_ids(&pg), ["app#accent"], "by the app's writer");
    click(cx, w, "accent-swatch theme");
    assert_eq!(scheme(cx).1, None, "the theme's own");
    saved(cx, &pg);
    assert!(file(&pg).get("accent").is_none_or(Value::is_null), "the key gone: {}", file(&pg));
}

/// The open Accent row's hex field: a colour applies and saves; what isn't
/// one is refused under the row, and nothing changes. Red on the parent:
/// no field in the row.
#[gpui_kit::test]
fn the_hex_field_applies_and_refuses_what_is_not_a_colour(cx: &mut TestAppContext) {
    let pg = page(cx, "hex", NARROW);
    let w = pg.w;
    find(cx, w, "accent");
    click(cx, w, "help accent");
    click(cx, w, "field-accent");
    super::settings_continuity_tests::type_over(cx, w, "#35f2ff");
    press(cx, w, "enter");
    assert_eq!(scheme(cx).1, Some(0x35f2ff), "applied");
    assert!(drawn(cx, w, "value accent = #35f2ff"), "the row says so");
    saved(cx, &pg);
    assert_eq!(crate::theme::load_accent(&pg.home.0).as_deref(), Some("#35f2ff"), "saved");
    let before = bytes(&pg);
    click(cx, w, "field-accent");
    super::settings_continuity_tests::type_over(cx, w, "nope");
    press(cx, w, "enter");
    assert!(drawn(cx, w, "refused accent = not a colour: use #RRGGBB"), "refused, under the row");
    assert_eq!(scheme(cx).1, Some(0x35f2ff), "unchanged");
    saved(cx, &pg);
    assert_eq!(bytes(&pg), before, "nothing written");
}

// ── Ctrl K: Change theme… and Change accent… ──────────────────────────

/// Ctrl K offers Change theme… and Change accent…; "Accent colour…", the
/// door to the old picker, is gone. Red on the parent: neither is there.
#[gpui_kit::test]
fn ctrl_k_offers_change_theme_and_change_accent(cx: &mut TestAppContext) {
    let pg = window(cx, "offers", NARROW);
    press(cx, pg.w, crate::app::palette_keys(cfg!(target_os = "macos")).1);
    let (titles, metas): (Vec<String>, Vec<String>) = pg
        .view
        .read_with(cx, |v, _| v.palette.as_ref().expect("open").commands.iter().map(|e| (e.title.to_string(), e.meta.to_string())).unzip());
    assert!(titles.iter().any(|t| t == "Change theme…") && titles.iter().any(|t| t == "Change accent…"), "{titles:?}");
    assert!(!titles.iter().any(|t| t == "Accent colour…"), "the old door's gone");
    assert!(!metas.iter().any(|m| m.contains("theme picker")), "nothing points at a picker: {metas:?}");
}

/// Change theme… opens its sub-list in place, the current choice
/// selected; ↓ previews each theme across the window and saves nothing;
/// Esc puts the theme back. Red on the parent: no such command.
#[gpui_kit::test]
fn change_theme_previews_and_esc_reverts(cx: &mut TestAppContext) {
    let pg = window(cx, "pick-theme", NARROW);
    config_says(cx, &pg, "dracula");
    let before = bytes(&pg);
    command(cx, &pg, "Change theme…");
    assert!(palette_open(cx, &pg.view), "it stays open: the sub-list");
    assert_eq!(rows(cx, &pg.view), theme_rows(), "follow, then the 20");
    assert_eq!(selected(cx, &pg.view).as_deref(), Some("Follow the Synaps config"), "the current choice");
    assert_eq!(scheme(cx).0, "dracula", "nothing previewed yet");
    for t in &crate::palettes::THEMES[..3] {
        press(cx, pg.w, "down");
        assert_eq!(scheme(cx).0, t.0, "↓ previews {}", t.0);
        assert!(follows(cx, &pg), "a preview isn't a choice");
    }
    saved(cx, &pg);
    assert_eq!(bytes(&pg), before, "nothing saved");
    press(cx, pg.w, "escape");
    assert!(!palette_open(cx, &pg.view), "Esc closes it");
    assert_eq!(scheme(cx).0, "dracula", "and puts the theme back");
    assert!(follows(cx, &pg), "still following");
    assert_eq!(bytes(&pg), before, "nothing saved");
}

/// Change accent…'s ↓ changes the scheme's accent; settings.json is byte
/// for byte what it was; Esc restores the accent. Red on the parent: no
/// such command.
#[gpui_kit::test]
fn change_accent_previews_and_esc_reverts(cx: &mut TestAppContext) {
    let pg = window(cx, "pick-accent", NARROW);
    let before = bytes(&pg);
    command(cx, &pg, "Change accent…");
    assert_eq!(rows(cx, &pg.view), accent_rows(), "the theme's own, the 6, an exact colour");
    assert_eq!(selected(cx, &pg.view).as_deref(), Some("The theme's own"), "the current choice");
    press(cx, pg.w, "down");
    assert_eq!(scheme(cx).1, Some(PRESETS[0].1), "↓ previews {}", PRESETS[0].0);
    press(cx, pg.w, "down");
    assert_eq!(scheme(cx).1, Some(PRESETS[1].1), "and the next");
    saved(cx, &pg);
    assert_eq!(bytes(&pg), before, "byte for byte");
    press(cx, pg.w, "escape");
    assert_eq!(scheme(cx).1, None, "Esc: the theme's own again");
    assert_eq!(bytes(&pg), before, "byte for byte");
}

/// A theme that followed the Synaps config follows it again after a
/// cancel, not the theme it showed when the picker opened: the config
/// changed meanwhile, and the window shows its new theme. Red on the
/// parent: no such command.
#[gpui_kit::test]
fn preview_then_cancel_keeps_following(cx: &mut TestAppContext) {
    let pg = window(cx, "pick-follow", NARROW);
    let base = config_says(cx, &pg, "dracula");
    let before = bytes(&pg);
    command(cx, &pg, "Change theme…");
    press(cx, pg.w, "down");
    press(cx, pg.w, "down");
    assert_ne!(scheme(cx).0, "dracula", "previewing");
    std::fs::write(base.join("config"), "theme = paper\n").expect("the config changes");
    press(cx, pg.w, "escape");
    assert_eq!(scheme(cx).0, "paper", "it follows the config again: its theme now");
    assert!(follows(cx, &pg), "following");
    saved(cx, &pg);
    assert_eq!(bytes(&pg), before, "nothing saved: still no theme in the file");
}

/// A click outside the palette, the tab under it closed, and the window
/// losing focus each cancel a preview: the accent is the theme's own
/// again, nothing saved. Red on the parent: no such command.
#[gpui_kit::test]
fn outside_click_tab_close_and_focus_loss_revert(cx: &mut TestAppContext) {
    for how in ["a click outside", "the tab closed", "the window inactive"] {
        let pg = window(cx, &format!("pick-cancel-{}", how.len()), NARROW);
        let before = bytes(&pg);
        command(cx, &pg, "Change accent…");
        press(cx, pg.w, "down");
        assert_eq!(scheme(cx).1, Some(PRESETS[0].1), "{how}: previewing");
        match how {
            "a click outside" => click_at(cx, pg.w, point(px(12.), px(NARROW.1 - 12.))),
            "the tab closed" => {
                pg.view.update(cx, |v, cx| v.tab_act(crate::app::TabKey::Close, cx));
                settle(cx, pg.w, 8);
            }
            _ => {
                VisualTestContext::from_window(pg.w, cx).deactivate_window();
                settle(cx, pg.w, 8);
            }
        }
        assert_eq!(scheme(cx).1, None, "{how}: the raw binding back");
        assert!(!palette_open(cx, &pg.view), "{how}: closed");
        saved(cx, &pg);
        assert_eq!(bytes(&pg), before, "{how}: nothing saved");
    }
}

/// ↓ held through the accents: each previews, none is saved or waits to
/// be. Red on the parent: no such command.
#[gpui_kit::test]
fn holding_down_through_accents_saves_nothing(cx: &mut TestAppContext) {
    let pg = window(cx, "hold", NARROW);
    let before = bytes(&pg);
    command(cx, &pg, "Change accent…");
    let mut seen = Vec::new();
    for _ in 0..20 {
        repeat(cx, pg.w, "down");
        seen.push(scheme(cx).1);
    }
    for (_, hex) in PRESETS {
        assert!(seen.contains(&Some(*hex)), "{hex:06x} previewed: {seen:?}");
    }
    let waits =
        pg.view.read_with(cx, |v, _| (v.settings.app_dirty.is_empty(), v.settings.app_save.is_none(), v.settings.app_writing.is_none()));
    assert_eq!(waits, (true, true, true), "nothing waits to be saved");
    saved(cx, &pg);
    assert_eq!(bytes(&pg), before, "nothing saved");
    press(cx, pg.w, "escape");
    assert_eq!(scheme(cx).1, None, "back");
}

/// Enter commits the selection once, through Settings' writer: one save,
/// its receipt timed, the row saying when. Red on the parent: no such
/// command.
#[gpui_kit::test]
fn enter_commits_once_and_stamps(cx: &mut TestAppContext) {
    use chrono::TimeZone as _;
    let t = chrono::Local.with_ymd_and_hms(2026, 11, 28, 13, 58, 0).single().expect("a local time").timestamp_millis();
    crate::settings_saved::set_clock(Some(t));
    let pg = window(cx, "commit", NARROW);
    let gen0 = pg.view.read_with(cx, |v, _| v.settings.app_gen);
    command(cx, &pg, "Change accent…");
    press(cx, pg.w, "down");
    press(cx, pg.w, "down");
    press(cx, pg.w, "enter");
    assert!(!palette_open(cx, &pg.view), "committed: closed");
    assert_eq!(scheme(cx).1, Some(PRESETS[1].1), "the one selected");
    assert_eq!(pg.view.read_with(cx, |v, _| v.settings.app_gen) - gen0, 1, "one save");
    saved(cx, &pg);
    assert_eq!(crate::theme::load_accent(&pg.home.0), Some(to_hex(PRESETS[1].1)), "saved");
    assert_eq!(receipt_ids(&pg), ["app#accent"], "with its receipt");
    open_settings(cx, &pg);
    find(cx, pg.w, "accent");
    assert!(drawn(cx, pg.w, "saved-at accent = saved 13:58"), "stamped: the row says when");
    crate::settings_saved::set_clock(None);
}

/// A preview's cross-fade ends, and then nothing draws: 0 window paints
/// with the picker still open (past its field's caret rest), over
/// Settings (a session's transcript has its own running glyphs). Red on
/// the parent: no such command.
#[gpui_kit::test]
fn preview_settles_to_zero_frames(cx: &mut TestAppContext) {
    let pg = page(cx, "settles", NARROW);
    at_rest(cx, &pg);
    motion_level(cx, &pg.view, Level::Full);
    command(cx, &pg, "Change theme…");
    press(cx, pg.w, "down");
    let fading = |cx: &mut TestAppContext| cx.update(|cx| cx.global::<crate::theme::Scheme>().fading().is_some());
    assert!(fading(cx), "Full: the preview cross-fades");
    wait(cx, pg.w, &pg.view, 12_000);
    assert!(!fading(cx), "and ends");
    assert!(palette_open(cx, &pg.view), "the picker still open");
    let sites: Vec<String> = pg.view.read_with(cx, |v, _| v.fx.sites().iter().map(|s| format!("{s:?}")).collect());
    assert!(sites.is_empty(), "nothing on screen beats: {sites:?}");
    let m0 = meters(cx, &pg.view);
    idle_for(cx, &pg.view, 5_000);
    assert_eq!(delta(m0, meters(cx, &pg.view))[0], 0, "settled: no window paints");
    press(cx, pg.w, "escape");
}

/// Exact colour… opens Settings › Accent, its hex field focused: what is
/// typed there applies. Red on the parent: no such command.
#[gpui_kit::test]
fn exact_colour_opens_settings_accent_with_the_hex_field_focused(cx: &mut TestAppContext) {
    let pg = window(cx, "exact", NARROW);
    command(cx, &pg, "Change accent…");
    type_in(cx, pg.w, "exact");
    assert_eq!(selected(cx, &pg.view).as_deref(), Some("Exact colour…"));
    press(cx, pg.w, "enter");
    assert!(!palette_open(cx, &pg.view), "closed");
    assert_eq!(pg.view.read_with(cx, |v, _| v.model.tabs.view()), Some(crate::tabs::Kind::Settings), "Settings");
    assert_eq!(pg.view.read_with(cx, |v, _| v.settings_open_row_key()), Some("accent"), "its Accent row open");
    assert!(drawn(cx, pg.w, "field-accent"), "the hex field on screen");
    let focused = cx
        .update_window(pg.w, |_, window, cx| pg.view.read(cx).settings_input.read(cx).focus_handle(cx).is_focused(window))
        .expect("the window");
    assert!(focused, "and focused");
    type_in(cx, pg.w, "#2bd47d");
    press(cx, pg.w, "enter");
    assert_eq!(scheme(cx).1, Some(0x2bd47d), "typed, applied");
    saved(cx, &pg);
    assert_eq!(crate::theme::load_accent(&pg.home.0).as_deref(), Some("#2bd47d"), "saved");
}

/// Pinned for this run (`--theme`, `$SYNAPS_DESKTOP_ACCENT`), as their
/// rows are read-only: Ctrl K's pickers can't act, and say why. Red on the
/// parent: no such commands.
#[gpui_kit::test]
fn pinned_theme_and_accent_pickers_say_why(cx: &mut TestAppContext) {
    let pg = window(cx, "pinned-pick", NARROW);
    changed(cx, &pg, |v| {
        v.theme_source = crate::theme::Source::Flag;
        v.accent_source = crate::theme::Source::Env;
    });
    press(cx, pg.w, crate::app::palette_keys(cfg!(target_os = "macos")).1);
    let off = |cx: &mut TestAppContext, title: &str| -> Option<String> {
        pg.view.read_with(cx, |v, _| {
            let p = v.palette.as_ref().expect("open");
            p.commands.iter().find(|e| e.title.as_ref() == title).and_then(|e| e.off.as_ref().map(|o| o.to_string()))
        })
    };
    assert_eq!(off(cx, "Change theme…").as_deref(), Some("set by --theme for this run"));
    assert_eq!(off(cx, "Change accent…").as_deref(), Some(crate::theme::PIN_ACCENT_ENV));
    press(cx, pg.w, "escape");
    let before = scheme(cx);
    command(cx, &pg, "Change theme…");
    assert!(!palette_open(cx, &pg.view), "no sub-list");
    assert_eq!(scheme(cx), before, "nothing changed");
}

/// Settings open under the theme picker: the window previews, the Theme
/// row keeps saying what is chosen (still following the config, its
/// theme), the grid marks it; Esc, and the window is back. Red on the
/// parent: no such command.
#[gpui_kit::test]
fn a_preview_leaves_the_rows_value_the_binding(cx: &mut TestAppContext) {
    let pg = page(cx, "under", NARROW);
    let w = pg.w;
    config_says(cx, &pg, "dracula");
    grid(cx, w);
    command(cx, &pg, "Change theme…");
    press(cx, w, "down");
    assert_eq!(scheme(cx).0, crate::palettes::THEMES[0].0, "the window previews");
    assert!(drawn(cx, w, "value theme = dracula · follows the Synaps config"), "the row: what is chosen");
    assert!(drawn(cx, w, &format!("theme-chips = {}", chips("dracula"))), "its colours: the binding's");
    assert!(painted(cx, w, "theme-on follow").is_some(), "the grid marks it");
    wait(cx, w, &pg.view, 1_000);
    press(cx, w, "escape");
    assert_eq!(scheme(cx).0, "dracula", "Esc: back");
    assert!(drawn(cx, w, "value theme = dracula · follows the Synaps config"));
    assert_eq!(bytes(&pg), None, "nothing saved");
}

/// A preview leaves the Theme row's meta the binding's too: set to the
/// theme following would show, it says `set · same as the default` while
/// Change theme… paints another, and after. Found in the stills (`theme-11a`,
/// bella): previewing `paper` over `nord`, the meta said the default's words.
#[gpui_kit::test]
fn a_preview_leaves_the_rows_meta_the_binding(cx: &mut TestAppContext) {
    let pg = page(cx, "under-meta", NARROW);
    let w = pg.w;
    config_says(cx, &pg, "dracula");
    grid(cx, w);
    grid_pick(cx, w, "dracula");
    saved(cx, &pg);
    assert_eq!(file(&pg)["theme"], json!("dracula"), "set explicitly");
    assert!(drawn(cx, w, "default theme = set · same as the default"), "set, the default's value");
    command(cx, &pg, "Change theme…");
    press(cx, w, "down");
    assert_ne!(scheme(cx).0, "dracula", "the window previews another");
    assert!(drawn(cx, w, "default theme = set · same as the default"), "the meta under a preview: the binding's");
    press(cx, w, "escape");
    assert_eq!(scheme(cx).0, "dracula", "Esc: back");
    assert!(drawn(cx, w, "default theme = set · same as the default"));
}

// ── Added with the mutations ──────────────────────────────────────────

/// The pickers open on the current choice wherever it is in the list (a
/// picked theme, a preset, an exact accent: its own row), and follow what
/// is typed (its first match, previewed); Tab leaves the list where it is.
/// Esc puts each back. Added with the mutations (`theme-11a` K8, K9,
/// K10): every other test opens them on their first row.
#[gpui_kit::test]
fn the_pickers_open_on_the_current_choice_and_follow_what_is_typed(cx: &mut TestAppContext) {
    let pg = window(cx, "current", NARROW);
    pg.view.update(cx, |v, cx| v.set_theme("nord", cx));
    saved(cx, &pg);
    let before = bytes(&pg);
    command(cx, &pg, "Change theme…");
    assert_eq!(selected(cx, &pg.view).as_deref(), Some("nord"), "a picked theme: its row");
    press(cx, pg.w, "tab");
    assert_eq!(rows(cx, &pg.view), theme_rows(), "Tab: still the list");
    type_in(cx, pg.w, "paper");
    assert_eq!(selected(cx, &pg.view).as_deref(), Some("paper"));
    assert_eq!(scheme(cx).0, "paper", "typed: its first match, previewed");
    press(cx, pg.w, "escape");
    assert_eq!(scheme(cx).0, "nord", "put back");
    assert!(!follows(cx, &pg), "still picked");
    let (name, hex) = PRESETS[2];
    pg.view.update(cx, |v, cx| v.set_accent(Some(hex), cx));
    command(cx, &pg, "Change accent…");
    assert_eq!(selected(cx, &pg.view).as_deref(), Some(name), "a preset: its row");
    press(cx, pg.w, "escape");
    pg.view.update(cx, |v, cx| v.set_accent(Some(0x12_3456), cx));
    command(cx, &pg, "Change accent…");
    let mut want = accent_rows();
    want.insert(7, "#123456".into());
    assert_eq!(rows(cx, &pg.view), want, "an exact accent: a row of its own, before Exact colour…");
    assert_eq!(selected(cx, &pg.view).as_deref(), Some("#123456"), "selected");
    press(cx, pg.w, "up");
    assert_eq!(scheme(cx).1, Some(PRESETS[5].1), "↑ previews the preset above it");
    press(cx, pg.w, "escape");
    assert_eq!(scheme(cx).1, Some(0x12_3456), "put back");
    saved(cx, &pg);
    assert_ne!(bytes(&pg), before, "the accents set above were saved");
}

/// The hex field emptied: the theme's own accent, the key gone from the
/// file, and the refusal before it gone from under the row. Added with
/// the mutations (`theme-11a` H2, H4).
#[gpui_kit::test]
fn an_empty_hex_field_is_the_themes_own(cx: &mut TestAppContext) {
    let pg = page(cx, "hex-empty", NARROW);
    let w = pg.w;
    find(cx, w, "accent");
    click(cx, w, &format!("accent-swatch {}", PRESETS[0].0));
    saved(cx, &pg);
    assert_eq!(crate::theme::load_accent(&pg.home.0), Some(to_hex(PRESETS[0].1)), "a preset saved");
    click(cx, w, "help accent");
    click(cx, w, "field-accent");
    super::settings_continuity_tests::type_over(cx, w, "nope");
    press(cx, w, "enter");
    assert!(drawn(cx, w, "refused accent = not a colour: use #RRGGBB"), "refused first");
    click(cx, w, "field-accent");
    super::settings_continuity_tests::type_over(cx, w, "");
    press(cx, w, "enter");
    assert_eq!(scheme(cx).1, None, "the theme's own");
    assert!(drawn(cx, w, "value accent = none (the theme's)"), "the row says so");
    assert!(!drawn(cx, w, "refused accent = not a colour: use #RRGGBB"), "not refused");
    saved(cx, &pg);
    assert!(file(&pg).get("accent").is_none_or(Value::is_null), "the key gone: {}", file(&pg));
}
