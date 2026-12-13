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

use super::keys_tests::{down, press, repeat, up};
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

/// A grid entry (`@follow`, Follow the Synaps config's key, or a theme's
/// name) brought into view and clicked.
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
    for (i, entry) in std::iter::once("@follow").chain(crate::palettes::THEMES.iter().map(|t| t.0)).enumerate() {
        let sel = format!("theme-option {entry}");
        wheel_to(cx, w, &sel);
        at.push(painted(cx, w, &sel).unwrap_or_else(|| panic!("{sel}")));
        if i > 0 {
            assert!(drawn(cx, w, &format!("theme-chips {entry} = {}", chips(entry))), "{entry}: its three colours");
        }
    }
    assert!(drawn(cx, w, "theme-option @follow"), "Follow the Synaps config first");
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
        std::iter::once("@follow")
            .chain(crate::palettes::THEMES.iter().map(|t| t.0))
            .filter(|e| painted(cx, w, &format!("theme-on {e}")).is_some())
            .map(String::from)
            .collect()
    };
    wheel_to(cx, w, "theme-option @follow");
    assert_eq!(marked(cx), ["@follow"], "following: Follow the Synaps config, though dracula shows");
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
/// Settings (a session's transcript has its own running glyphs), but the
/// top bar clock's, one a second. Red on the parent: no such command.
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
    let d = delta(m0, meters(cx, &pg.view));
    assert_eq!((d[0], d[5]), (0, 5), "settled: no window paints but the clock's");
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
    assert!(painted(cx, w, "theme-on @follow").is_some(), "the grid marks it");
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

// ── Round 2 (Shady #151 R1 at 59bc961) ────────────────────────────────

/// A palette's three colours as a chip row shows them.
fn chips_of(raw: &crate::palettes::Raw) -> String {
    format!("{} {} {}", to_hex(raw.message_bg), to_hex(raw.prompt_fg), to_hex(raw.claude_label))
}

/// This test's Synaps base folder (what following the config reads), its
/// `themes/` folder made, and nothing in it yet.
fn base_of(pg: &Page) -> PathBuf {
    let base = pg.home.0.parent().expect("the settings folder").join("synaps-base");
    std::fs::create_dir_all(base.join("themes")).expect("a base folder");
    crate::theme::test_home::set_synaps_base(Some(base.clone()));
    base
}

/// The app launched with `theme` saved as its theme: resolved as
/// `main.rs` resolves it ([`crate::theme::resolve_theme`] over the Synaps
/// config's), explicit, the settings file saying so.
fn launched_with(cx: &mut TestAppContext, pg: &Page, theme: &str, base: &std::path::Path) {
    let (config, _) = crate::theme::synaps_theme(base, None);
    let (name, raw, src, warnings) = crate::theme::resolve_theme(None, None, Some(theme), config, Some(base));
    assert_eq!((src, warnings.len()), (crate::theme::Source::Settings, 0), "{theme}: the saved theme, explicit");
    std::fs::write(&pg.home.0, json!({ "theme": theme }).to_string()).expect("the settings file");
    changed(cx, pg, |v| {
        v.theme_follows_config = false;
        v.theme_source = src;
    });
    cx.update(|cx| {
        crate::theme::update(cx, |c| {
            c.theme = name.clone();
            c.raw = raw;
        })
    });
    settle(cx, pg.w, 8);
}

/// The palette's rows marked `current`, by title.
fn current_rows(cx: &mut TestAppContext, view: &Entity<AppView>) -> Vec<String> {
    view.read_with(cx, |v, _| {
        let Some(p) = v.palette.as_ref() else { return Vec::new() };
        p.shown.iter().map(|&i| &p.entries()[i]).filter(|e| e.meta.ends_with("current")).map(|e| e.title.to_string()).collect()
    })
}

/// What the window paints with: its palette.
fn raw_now(cx: &mut TestAppContext) -> crate::palettes::Raw {
    cx.update(|cx| cx.global::<crate::theme::Scheme>().choice.raw)
}

/// Saves asked of the app's writer so far.
fn app_gen(cx: &mut TestAppContext, pg: &Page) -> u64 {
    pg.view.read_with(cx, |v, _| v.settings.app_gen)
}

/// Shady #151 R1 11a-01: at the legal minimum (320) and up (360, 480) and
/// in a normal pane, every grid entry keeps its colours and its words in
/// its own cell, and its cell in the pane; Follow's label is cut to its
/// cell, its whole words (and the theme it follows) in its tooltip. A
/// click just inside Follow's neighbour picks the neighbour. Red on
/// `59bc961`: Follow's label, never shrinking, ran 145 px into a 106 px
/// cell at 320, over `default`.
#[gpui_kit::test]
fn the_grid_keeps_each_entry_in_its_cell_down_to_the_legal_minimum(cx: &mut TestAppContext) {
    use super::settings_scopes_ui_tests::{inside, pane_box, split_page, split_to};
    let pg = split_page(cx, "grid-narrow", (2560., 1080.));
    let w = pg.w;
    pg.view.update(cx, |v, cx| v.set_theme("paper", cx));
    let (name, raw) = pg.view.read_with(cx, |v, _| v.config_choice());
    for target in [320., 360., 480., 900.] {
        split_to(cx, &pg, target);
        grid(cx, w);
        let pb = pane_box(cx, w);
        let entries = std::iter::once(("@follow", raw)).chain(crate::palettes::THEMES.iter().map(|(t, r)| (*t, *r)));
        for (entry, r) in entries {
            let cell_sel = format!("theme-option {entry}");
            wheel_to(cx, w, &cell_sel);
            let cell = painted(cx, w, &cell_sel).expect("its cell");
            assert!(inside(cell, pb), "{target} {entry}: its cell in the pane: {cell:?} {pb:?}");
            let chips = painted(cx, w, &format!("theme-chips {entry} = {}", chips_of(&r)));
            assert!(chips.is_some_and(|c| inside(c, cell)), "{target} {entry}: its colours in its cell: {chips:?} {cell:?}");
            let words = painted(cx, w, &format!("theme-label {entry}"));
            assert!(words.is_some_and(|b| inside(b, cell)), "{target} {entry}: its words in its cell: {words:?} {cell:?}");
        }
        let cell = painted(cx, w, "theme-option @follow").expect("Follow");
        let label = painted(cx, w, "theme-said @follow");
        assert!(label.is_some_and(|b| inside(b, cell)), "{target}: Follow's label in its cell: {label:?} {cell:?}");
        // Its whole words, in its tooltip.
        let at = cell.center();
        super::settings_continuity_tests::mouse(cx, w, at, false);
        wait(cx, w, &pg.view, 800);
        super::settings_continuity_tests::mouse(cx, w, at, false);
        let tip = format!("theme-tip @follow = Follow the Synaps config · {name}");
        assert!(drawn(cx, w, &tip), "{target}: {tip}");
        super::settings_continuity_tests::mouse(cx, w, point(pb.right() - px(4.), pb.bottom() - px(4.)), false);
        // Closed for the next width (its button would close it).
        pg.view.update(cx, |v, cx| {
            v.settings_close();
            cx.notify();
        });
        settle(cx, w, 8);
    }
    // At 320, a click just inside the neighbour is the neighbour's.
    split_to(cx, &pg, 320.);
    grid(cx, w);
    wheel_to(cx, w, "theme-option default");
    let next = painted(cx, w, "theme-option default").expect("default");
    click_at(cx, w, point(next.left() + px(6.), next.center().y));
    assert_eq!((scheme(cx).0.as_str(), follows(cx, &pg)), ("default", false), "the neighbour picked");
}

/// Exact colour… in `pg` (Ctrl K, Change accent…, Exact colour…): the
/// hex field whole in the list's view, under the band, within the
/// reveal's frames with the clock held ([`exact_enter`]) and still 1.5 s
/// on, and what is typed in it, at each motion level, with nothing found,
/// with a find and a scope that hid the Accent row, and with the list at
/// its end, the row above the view: it comes in at the view's top, its
/// field under it (Round 2's mutants R10 and R14: no case needed the
/// reveal, the row's own scroll showed the field).
fn exact_shows_the_field(cx: &mut TestAppContext, pg: &Page, what: &str) {
    let w = pg.w;
    for level in [Level::Off, Level::Reduced, Level::Full] {
        motion_level(cx, &pg.view, level);
        for hide in ["", "bash", "scope Session", "below", "theme open"] {
            open_settings(cx, pg);
            match hide {
                "scope Session" => {
                    find(cx, w, "");
                    click(cx, w, "settings-scope Session");
                }
                "below" => {
                    use super::settings_scopes_ui_tests::{viewport, wheel};
                    click(cx, w, "settings-scope All");
                    find(cx, w, "");
                    let vp = viewport(cx, pg);
                    wheel(cx, w, vp.center(), 1_000_000.);
                    assert!(!drawn(cx, w, "row app-accent"), "{what}, {level:?}: Accent's row above the view");
                }
                "theme open" => {
                    // Theme's grid open above Accent, the list scrolled into
                    // it: opening Accent closes it, so what the row's
                    // scroll measured above Accent is gone as it lays out.
                    click(cx, w, "settings-scope All");
                    find(cx, w, "");
                    wheel_to(cx, w, "theme-button");
                    click(cx, w, "theme-button");
                    let last = crate::palettes::THEMES[crate::palettes::THEMES.len() - 1].0;
                    wheel_to(cx, w, &format!("theme-option {last}"));
                    assert!(!drawn(cx, w, "theme-button"), "{what}, {level:?}: into Theme's grid, its button above the view");
                }
                q => {
                    click(cx, w, "settings-scope All");
                    find(cx, w, q);
                }
            }
            command(cx, pg, "Change accent…");
            type_in(cx, w, "exact");
            let case = format!("{what}, {level:?}, “{hide}”");
            exact_enter(cx, pg, &case);
            wait(cx, w, &pg.view, 1_500);
            field_in_view(cx, w, &format!("{case}, 1.5 s on"));
            type_in(cx, w, "#2bd47d");
            field_in_view(cx, w, &format!("{case}, typed"));
            let typed = pg.view.read_with(cx, |v, cx| v.settings_input.read(cx).value().to_string());
            assert_eq!(typed, "#2bd47d", "{case}: what is typed, in it");
            press(cx, w, "escape");
            pg.view.update(cx, |v, cx| {
                v.settings_close();
                cx.notify();
            });
            settle(cx, w, 8);
        }
    }
}

/// Shady #151 R1 11a-02: Exact colour… brings the hex field into view in
/// the shortest legal split pane (320 × 240). Red on `59bc961`: Look's
/// head held at the top, the field under the view's foot.
#[gpui_kit::test]
fn exact_colour_shows_the_field_in_the_shortest_legal_pane(cx: &mut TestAppContext) {
    let pg = shortest_pane(cx, "exact-short-pane");
    exact_shows_the_field(cx, &pg, "320 × 240");
}

/// Two panes, the first the shortest legal one (320 × 240) and focused;
/// Settings not open in either.
fn shortest_pane(cx: &mut TestAppContext, name: &str) -> Page {
    use super::settings_scopes_ui_tests::{resize, split_page, split_to};
    let pg = split_page(cx, name, (1920., 1080.));
    // The window as short as leaves the pane its legal least, 240.
    let mut h = crate::split::PANE_MIN_H + crate::chrome::TOP;
    for _ in 0..6 {
        resize(cx, &pg, (1920., h));
        split_to(cx, &pg, 320.);
        let got = pg.view.read_with(cx, |v, _| v.view_height[0]);
        if (got - crate::split::PANE_MIN_H).abs() < 0.5 {
            break;
        }
        h += crate::split::PANE_MIN_H - got;
    }
    assert_eq!(pg.view.read_with(cx, |v, _| v.view_height[0]), crate::split::PANE_MIN_H, "the shortest legal pane");
    pg
}

/// Enter on Exact colour…: the field laid out in the frame that draws it;
/// then frames alone, the clock held, and the field whole in view under
/// the band within the reveal's passes, each a frame
/// ([`crate::settings_view::REVEAL_PASSES`]), never waiting on a frame
/// something else asks for. Added with Round 2's mutants (R10, R14).
fn exact_enter(cx: &mut TestAppContext, pg: &Page, case: &str) {
    down(cx, pg.w, "enter");
    // In the frame Exact colour… draws, the field laid out: the row's own
    // scroll brought it in, on every route (what the reveal measures from;
    // none needs the row brought in again, Round 2's R11).
    assert!(painted(cx, pg.w, "field-accent").is_some(), "{case}: the field laid out in Exact colour…'s own frame");
    up(cx, pg.w, "enter");
    settle(cx, pg.w, usize::from(crate::settings_view::REVEAL_PASSES));
    crate::app::next_press();
    field_in_view(cx, pg.w, &format!("{case}, its frames"));
}

/// The hex field drawn whole in the list's view, under the band.
fn field_in_view(cx: &mut TestAppContext, w: AnyWindowHandle, case: &str) {
    let view = super::settings_continuity_tests::in_view(cx, w).expect("the Settings list");
    let field = painted(cx, w, "field-accent").unwrap_or_else(|| panic!("{case}: the hex field drawn"));
    let shown = field.top() >= view.top() - px(0.5) && field.bottom() <= view.bottom() + px(0.5);
    assert!(shown, "{case}: the field whole in the list's view, under the band: {field:?} in {view:?}");
}

/// Exact colour… where the list measured nothing of what is between its
/// view and the Accent row, so the row's scroll is a guess: Settings never
/// drawn (its list never laid out, no height), in the shortest pane and a
/// short window; and drawn, then the window narrowed (GPUI forgets every
/// height at a new width, the rows off the view then a mean). The field is
/// laid out in the frame Exact colour… draws, and in view ([`exact_enter`]).
/// Added with Round 2's mutants (R11: no route needs the row brought in
/// again).
#[gpui_kit::test]
fn exact_colour_shows_the_field_where_the_list_measured_nothing(cx: &mut TestAppContext) {
    use super::settings_scopes_ui_tests::resize;
    for (what, pane) in [("320 × 240, never drawn", Some(true)), ("1440 × 480, never drawn", Some(false)), ("1440 → 820, narrowed", None)]
    {
        let pg = if pane == Some(true) {
            // Sized with Settings in it; its tab closed, its view goes
            // with it (no Settings tab, no view: PLAN §3.6).
            let pg = shortest_pane(cx, "exact-cold-pane");
            pg.view.update(cx, |v, cx| v.tab_act(crate::app::TabKey::Close, cx));
            settle(cx, pg.w, 8);
            assert_eq!(pg.view.read_with(cx, |v, _| v.reading_order().len()), 2, "{what}: still two panes");
            pg
        } else {
            window(cx, if pane.is_some() { "exact-cold-window" } else { "exact-narrowed" }, (1440., 480.))
        };
        motion_level(cx, &pg.view, Level::Off);
        if pane.is_some() {
            let cold = pg
                .view
                .read_with(cx, |v, _| v.settings.view.borrow().as_ref().is_none_or(|s| s.list.viewport_bounds().size.height == px(0.)));
            assert!(cold, "{what}: Settings' list never laid out");
        } else {
            open_settings(cx, &pg);
            resize(cx, &pg, (820., 480.));
        }
        command(cx, &pg, "Change accent…");
        type_in(cx, pg.w, "exact");
        exact_enter(cx, &pg, what);
        if pane == Some(true) {
            let h = pg.view.read_with(cx, |v, _| v.view_height[0]);
            assert_eq!(h, crate::split::PANE_MIN_H, "{what}: Settings in the short pane");
        }
        type_in(cx, pg.w, "#2bd47d");
        let typed = pg.view.read_with(cx, |v, cx| v.settings_input.read(cx).value().to_string());
        assert_eq!(typed, "#2bd47d", "{what}: what is typed, in it");
    }
}

/// Exact colour… while a jump is on its way (Full: a click on Plugins in
/// the tree, far past Look, just started) stops it, and a jump landed
/// (Off: on Look, its landing held) lets it go: nothing of the jump left,
/// and the field in view once the glide would have landed. Accent's row
/// on the view as it is chosen, so bringing the row in moves nothing, and
/// nothing but the stop ends the jump (the list moved off a glide's step
/// or a landing's head would). Added with Round 2's mutants (R12: the
/// glide went on and carried the list to Plugins).
#[gpui_kit::test]
fn exact_colour_stops_a_jump_on_its_way(cx: &mut TestAppContext) {
    use super::settings_scopes_ui_tests::{hold_at, jump_state, scrolled};
    let pg = window(cx, "exact-glide", (1440., 1080.));
    let w = pg.w;
    for (level, to) in [(Level::Full, "Connection › Plugins"), (Level::Off, "This app › Look")] {
        motion_level(cx, &pg.view, level);
        open_settings(cx, &pg);
        click(cx, w, "settings-scope All");
        find(cx, w, "");
        let from = scrolled(cx, &pg);
        click(cx, w, &format!("settings-tree {to}"));
        if level == Level::Full {
            // A millisecond at a time until the list's top is past its
            // first item, Accent still on the view.
            let top = |cx: &mut TestAppContext| {
                pg.view.read_with(cx, |v, _| v.settings.view.borrow().as_ref().map_or(0, |s| s.list.logical_scroll_top().item_ix))
            };
            for _ in 0..400 {
                if top(cx) >= 1 {
                    break;
                }
                hold_at(cx, &pg, 1);
            }
            assert!(top(cx) >= 1 && scrolled(cx, &pg) > from, "{level:?}: on its way to {to}, past the list's first item");
        }
        let jump = (level == Level::Full, true, true);
        assert_eq!(jump_state(cx, &pg), jump, "{level:?}: the jump, before Ctrl K");
        command(cx, &pg, "Change accent…");
        type_in(cx, w, "exact");
        assert_eq!(jump_state(cx, &pg), jump, "{level:?}: the jump, as Exact colour… is chosen");
        // Accent's row whole on the view: bringing it in moves nothing, so
        // nothing but Exact colour…'s own stop ends the jump.
        let view = super::settings_continuity_tests::in_view(cx, w).expect("the Settings list");
        let row = painted(cx, w, "row app-accent").expect("Accent's row drawn");
        assert!(row.top() >= view.top() && row.bottom() <= view.bottom(), "{level:?}: Accent's row whole on the view: {row:?} in {view:?}");
        let at = scrolled(cx, &pg);
        exact_enter(cx, &pg, &format!("{level:?}, a jump to {to}"));
        assert!((scrolled(cx, &pg) - at).abs() < 0.5, "{level:?}: the list where it was: {at} → {}", scrolled(cx, &pg));
        // Past when the glide would have landed.
        wait(cx, w, &pg.view, 1_500);
        field_in_view(cx, w, &format!("{level:?}, a jump to {to}, 1.5 s on"));
        assert!((scrolled(cx, &pg) - at).abs() < 0.5, "{level:?}: 1.5 s on, still where it was: {at} → {}", scrolled(cx, &pg));
        assert_eq!(jump_state(cx, &pg), (false, false, false), "{level:?}: nothing of the jump left");
        press(cx, w, "escape");
        pg.view.update(cx, |v, cx| {
            v.settings_close();
            cx.notify();
        });
        settle(cx, w, 8);
    }
}

/// Shady #151 R1 11a-02: and in a short window, one pane.
#[gpui_kit::test]
fn exact_colour_shows_the_field_in_a_short_window(cx: &mut TestAppContext) {
    let pg = window(cx, "exact-short-window", (1440., 480.));
    exact_shows_the_field(cx, &pg, "1440 × 480");
}

/// Shady #151 R1 11a-03: an explicit theme that is none of the 20 (a
/// `themes/studio` file, saved as the app's theme and resolved as launch
/// resolves it) is a row of its own in Change theme…, after the 20, marked
/// current and selected; Follow is not, though studio's colours are the
/// followed theme's (colours are not a binding). A preview and Esc put it
/// back; Enter on it unmoved keeps it and writes nothing. Settings' grid
/// marks it too. Red on `59bc961`: Follow the Synaps config · current,
/// and Enter followed the config.
#[gpui_kit::test]
fn an_explicit_custom_theme_is_its_own_current_row(cx: &mut TestAppContext) {
    let pg = page(cx, "custom", NARROW);
    let w = pg.w;
    let base = base_of(&pg);
    std::fs::write(base.join("config"), "theme = default\n").expect("its config");
    std::fs::write(base.join("themes").join("studio"), "# default's colours, by another name\n").expect("studio");
    launched_with(cx, &pg, "studio", &base);
    let studio = raw_now(cx);
    assert_eq!(studio, crate::theme::builtin("default").expect("built in").1, "the followed theme's colours");
    let (before, gen0) = (bytes(&pg), app_gen(cx, &pg));
    command(cx, &pg, "Change theme…");
    let mut want = theme_rows();
    want.push("studio".into());
    assert_eq!(rows(cx, &pg.view), want, "studio, after the 20");
    assert_eq!(current_rows(cx, &pg.view), ["studio"], "the one current");
    assert_eq!(selected(cx, &pg.view).as_deref(), Some("studio"), "selected");
    press(cx, w, "up");
    assert_eq!(scheme(cx).0, "paper", "↑ previews the one above");
    press(cx, w, "escape");
    assert_eq!((scheme(cx).0, raw_now(cx)), ("studio".to_string(), studio), "Esc: studio back");
    command(cx, &pg, "Change theme…");
    press(cx, w, "enter");
    assert!(!palette_open(cx, &pg.view), "closed");
    assert_eq!((scheme(cx).0, raw_now(cx), follows(cx, &pg)), ("studio".to_string(), studio, false), "Enter unmoved: still studio");
    assert_eq!(app_gen(cx, &pg), gen0, "nothing asked of the writer");
    saved(cx, &pg);
    assert_eq!(bytes(&pg), before, "the file as it was");
    grid(cx, w);
    assert!(painted(cx, w, "theme-on studio").is_some(), "the grid marks studio");
    assert!(painted(cx, w, "theme-on @follow").is_none(), "not Follow");
}

/// Shady #151 R1 11a-03: Enter on the current row, unmoved, is nothing:
/// following, a picked theme, a preset accent. Red on `59bc961`: each
/// asked the writer to save what it held.
#[gpui_kit::test]
fn enter_on_the_current_row_keeps_the_binding_and_writes_nothing(cx: &mut TestAppContext) {
    let pg = window(cx, "enter-current", NARROW);
    config_says(cx, &pg, "dracula");
    for (what, set) in [("following", None), ("nord, picked", Some("nord"))] {
        if let Some(t) = set {
            pg.view.update(cx, |v, cx| v.set_theme(t, cx));
            saved(cx, &pg);
        }
        let (gen0, before, now) = (app_gen(cx, &pg), bytes(&pg), scheme(cx).0);
        command(cx, &pg, "Change theme…");
        press(cx, pg.w, "enter");
        assert!(!palette_open(cx, &pg.view), "{what}: closed");
        assert_eq!((scheme(cx).0, follows(cx, &pg)), (now, set.is_none()), "{what}: kept");
        assert_eq!(app_gen(cx, &pg), gen0, "{what}: nothing asked of the writer");
        saved(cx, &pg);
        assert_eq!(bytes(&pg), before, "{what}: the file as it was");
    }
    pg.view.update(cx, |v, cx| v.set_accent(Some(PRESETS[3].1), cx));
    saved(cx, &pg);
    let (gen0, before) = (app_gen(cx, &pg), bytes(&pg));
    command(cx, &pg, "Change accent…");
    assert_eq!(selected(cx, &pg.view).as_deref(), Some(PRESETS[3].0));
    press(cx, pg.w, "enter");
    assert_eq!(scheme(cx).1, Some(PRESETS[3].1), "the accent kept");
    assert_eq!(app_gen(cx, &pg), gen0, "the accent: nothing asked of the writer");
    saved(cx, &pg);
    assert_eq!(bytes(&pg), before, "the accent: the file as it was");
}

/// Shady #151 R1 11a-04: with a theme picked, Follow's colours in the grid
/// are what following would paint, resolved as following resolves it: a
/// config naming a `themes/` file, a built-in's name with a file over it,
/// a `theme` file; and Follow clicked paints just those. Red on
/// `59bc961`: no colours for the first and the last, built-in nord's for
/// the second.
#[gpui_kit::test]
fn follows_colours_are_what_following_would_paint(cx: &mut TestAppContext) {
    let pg = page(cx, "follow-chips", NARROW);
    let w = pg.w;
    let base = base_of(&pg);
    let studio = "message_bg = #203040\nprompt_fg = #e0a030\nclaude_label = #40c0a0\n";
    let mine = "message_bg = #302010\nprompt_fg = #30e0a0\nclaude_label = #a040c0\n";
    let own = "message_bg = #102030\nprompt_fg = #c0e030\nclaude_label = #3040e0\n";
    std::fs::write(base.join("themes").join("studio"), studio).expect("studio");
    pg.view.update(cx, |v, cx| v.set_theme("paper", cx));
    let cases = [
        ("a config naming a themes/ file", "theme = studio\n", None, studio),
        ("a built-in's name, a file over it", "theme = nord\n", Some(base.join("themes").join("nord")), mine),
        ("a theme file", "theme = nord\n", Some(base.join("theme")), own),
    ];
    for (what, config, file, text) in cases {
        std::fs::write(base.join("config"), config).expect("its config");
        if let Some(f) = file {
            std::fs::write(f, text).expect("its file");
        }
        grid(cx, w);
        let want = chips_of(&crate::theme::parse_theme_file(text));
        assert!(drawn(cx, w, &format!("theme-chips @follow = {want}")), "{what}: Follow's colours, {want}");
        click(cx, w, "theme-button");
        assert!(!drawn(cx, w, "theme-grid"), "{what}: closed again");
    }
    grid(cx, w);
    grid_pick(cx, w, "@follow");
    assert!(follows(cx, &pg), "following");
    assert_eq!(chips_of(&raw_now(cx)), chips_of(&crate::theme::parse_theme_file(own)), "Follow paints what its colours said");
}

// ── Round 3 (Shady #151 R2 at 9ed0af6) ────────────────────────────────

/// Change theme…'s row titled `title`: its three colours (none: no such
/// row, or none shown).
fn list_chips(cx: &mut TestAppContext, view: &Entity<AppView>, title: &str) -> Option<String> {
    view.read_with(cx, |v, _| {
        let e = v.palette.as_ref()?.entries().iter().find(|e| e.title.as_ref() == title)?;
        match e.lead {
            crate::palette::Lead::Chips(c) => Some(c.map(to_hex).join(" ")),
            _ => None,
        }
    })
}

/// The grid's entries marked current, by key (`@follow`, a theme's name),
/// each brought into view to be looked at.
fn grid_marked(cx: &mut TestAppContext, w: AnyWindowHandle, keys: &[&str]) -> Vec<String> {
    let mut on = Vec::new();
    for k in keys {
        wheel_to(cx, w, &format!("theme-option {k}"));
        if painted(cx, w, &format!("theme-on {k}")).is_some() {
            on.push(k.to_string());
        }
    }
    on
}

/// A theme file of three colours, each `k` on from a base.
fn palette_text(k: u32) -> String {
    format!(
        "message_bg = #{:06x}\nprompt_fg = #{:06x}\nclaude_label = #{:06x}\n",
        0x203040 + k * 0x010101,
        0xe0a030 - k * 0x010100,
        0x40c0a0 + k * 0x000101
    )
}

/// Shady #151 R2-01: a custom theme named `follow` (a `themes/follow`
/// file, saved as the app's theme and resolved as launch resolves it, the
/// config naming nord) is a cell of its own after the 20 and the one
/// marked; Follow the Synaps config is an action no theme's name can be.
/// Its cell has no Follow tooltip; a click on it keeps it (its colours,
/// explicit, nothing asked of the writer, the file as it was). Ctrl K
/// agrees. Follow itself still follows. Red on `9ed0af6`: both cells
/// marked, the `follow` cell with Follow's tooltip, and its click followed
/// the config.
#[gpui_kit::test]
fn a_custom_theme_named_follow_is_not_follow(cx: &mut TestAppContext) {
    let pg = page(cx, "named-follow", NARROW);
    let w = pg.w;
    let base = base_of(&pg);
    std::fs::write(base.join("config"), "theme = nord\n").expect("its config");
    let text = palette_text(3);
    std::fs::write(base.join("themes").join("follow"), &text).expect("follow");
    launched_with(cx, &pg, "follow", &base);
    let mine = raw_now(cx);
    assert_eq!(chips_of(&mine), chips_of(&crate::theme::parse_theme_file(&text)), "its own colours");
    let (before, gen0) = (bytes(&pg), app_gen(cx, &pg));
    // Ctrl K: its own row, current and selected; Follow not.
    command(cx, &pg, "Change theme…");
    assert_eq!(current_rows(cx, &pg.view), ["follow"], "Ctrl K: the one current");
    assert_eq!(selected(cx, &pg.view).as_deref(), Some("follow"), "Ctrl K: selected");
    press(cx, w, "escape");
    grid(cx, w);
    let mut keys = vec!["@follow"];
    keys.extend(crate::palettes::THEMES.iter().map(|t| t.0));
    keys.push("follow");
    assert_eq!(grid_marked(cx, w, &keys), ["follow"], "the one marked: the theme named follow, not Follow");
    // Its cell, hovered: no tooltip of Follow's.
    let at = painted(cx, w, "theme-option follow").expect("its cell").center();
    super::settings_continuity_tests::mouse(cx, w, at, false);
    wait(cx, w, &pg.view, 800);
    super::settings_continuity_tests::mouse(cx, w, at, false);
    assert!(!drawn(cx, w, "theme-tip @follow = Follow the Synaps config · nord"), "no Follow tooltip on the theme named follow");
    // A click on it keeps it.
    grid_pick(cx, w, "follow");
    assert_eq!((scheme(cx).0, chips_of(&raw_now(cx)), follows(cx, &pg)), ("follow".to_string(), chips_of(&mine), false), "kept");
    assert_eq!(app_gen(cx, &pg), gen0, "nothing asked of the writer");
    saved(cx, &pg);
    assert_eq!(bytes(&pg), before, "the file as it was");
    // Follow follows.
    grid_pick(cx, w, "@follow");
    assert_eq!((scheme(cx).0.as_str(), follows(cx, &pg)), ("nord", true), "Follow: the config's nord, followed");
    saved(cx, &pg);
    assert_eq!(file(&pg)["theme"], Value::Null, "no theme saved: it follows");
}

/// Shady #151 R2-02: Follow's colours are what following resolves to now,
/// read as any route opens a picker: the Theme row by its value button
/// and by its words (`help theme`), Ctrl K's Change theme…; with a theme
/// picked and while following (then not the colours on screen, resolved
/// before the config's file changed); and with that file gone. Clicking
/// Follow paints them. Red on `9ed0af6`: the row's words opened the grid
/// on what was read last, and following showed the colours on screen.
#[gpui_kit::test]
fn follows_colours_are_read_on_every_route_that_opens_a_picker(cx: &mut TestAppContext) {
    let pg = page(cx, "follow-routes", NARROW);
    let w = pg.w;
    let base = base_of(&pg);
    std::fs::write(base.join("config"), "theme = studio\n").expect("its config");
    let studio = base.join("themes").join("studio");
    std::fs::write(&studio, palette_text(0)).expect("studio");
    let mut k = 0;
    for binding in ["paper, picked", "following"] {
        match binding {
            "following" => pg.view.update(cx, |v, cx| v.follow_config(cx)),
            _ => pg.view.update(cx, |v, cx| v.set_theme("paper", cx)),
        }
        settle(cx, w, 8);
        for route in ["its words", "its value button", "Ctrl K"] {
            k += 1;
            std::fs::write(&studio, palette_text(k)).expect("studio, changed");
            let want = chips_of(&crate::theme::parse_theme_file(&palette_text(k)));
            let resolved = pg.view.read_with(cx, |v, _| v.config_choice());
            assert_eq!((resolved.0.as_str(), chips_of(&resolved.1)), ("studio", want.clone()), "the resolver reads the new file");
            assert_ne!(chips_of(&raw_now(cx)), want, "{binding}: the screen's colours are not the new file's");
            let case = format!("{binding}, {route}");
            match route {
                "Ctrl K" => {
                    command(cx, &pg, "Change theme…");
                    assert_eq!(list_chips(cx, &pg.view, "Follow the Synaps config"), Some(want.clone()), "{case}: Follow's colours");
                    press(cx, w, "escape");
                }
                _ => {
                    theme_row(cx, w);
                    let by = if route == "its words" { "help theme" } else { "theme-button" };
                    click(cx, w, by);
                    assert!(drawn(cx, w, "theme-grid"), "{case}: the grid open");
                    wheel_to(cx, w, "theme-option @follow");
                    assert!(drawn(cx, w, &format!("theme-chips @follow = {want}")), "{case}: Follow's colours, {want}");
                    wheel_to(cx, w, by);
                    click(cx, w, by);
                    assert!(!drawn(cx, w, "theme-grid"), "{case}: closed again");
                }
            }
        }
    }
    // The file gone: what the resolver falls back to.
    std::fs::remove_file(&studio).expect("studio, gone");
    let want = chips_of(&pg.view.read_with(cx, |v, _| v.config_choice()).1);
    theme_row(cx, w);
    click(cx, w, "help theme");
    wheel_to(cx, w, "theme-option @follow");
    assert!(drawn(cx, w, &format!("theme-chips @follow = {want}")), "the file gone: Follow's colours, {want}");
    grid_pick(cx, w, "@follow");
    assert_eq!(chips_of(&raw_now(cx)), want, "Follow paints what its colours said");
}

/// Shady #151 R2-03: a built-in's name with a `themes/<name>` file over
/// it shows the file's colours in Ctrl K's list and Settings' grid, each
/// read as it opens, what previewing and picking it paint; the file
/// changed, or gone, the next opening shows that. A file changed while the
/// grid is open: picking paints what its cell shows and asks for a reading
/// (Shady #151 R4-01), which lands within the pick's frames, on the cell
/// and the window: the new file's colours. Red on `9ed0af6`: the compiled
/// nord's colours while the pick and the preview painted the file's.
#[gpui_kit::test]
fn named_entries_show_what_their_name_resolves_to(cx: &mut TestAppContext) {
    let pg = page(cx, "named-files", NARROW);
    let w = pg.w;
    let base = base_of(&pg);
    let over = base.join("themes").join("nord");
    let compiled = chips_of(&crate::theme::builtin("nord").expect("built in").1);
    let nord = || chips_of(&crate::theme::lookup("nord", Some(&base)).expect("nord"));
    for (what, text) in [("a file over nord", Some(palette_text(5))), ("the file changed", Some(palette_text(9))), ("the file gone", None)]
    {
        pg.view.update(cx, |v, cx| v.set_theme("paper", cx));
        settle(cx, w, 8);
        match &text {
            Some(t) => std::fs::write(&over, t).expect("nord's file"),
            None => std::fs::remove_file(&over).expect("nord's file, gone"),
        }
        let want = nord();
        assert_eq!(want != compiled, text.is_some(), "{what}: the file's colours are not the compiled nord's");
        // Ctrl K's list first (nothing else read the file since), and its
        // preview.
        command(cx, &pg, "Change theme…");
        assert_eq!(list_chips(cx, &pg.view, "nord"), Some(want.clone()), "{what}: Ctrl K's nord");
        type_in(cx, w, "nord");
        assert_eq!((selected(cx, &pg.view).as_deref(), chips_of(&raw_now(cx))), (Some("nord"), want.clone()), "{what}: its preview");
        press(cx, w, "escape");
        // Settings' grid, and its pick.
        grid(cx, w);
        wheel_to(cx, w, "theme-option nord");
        assert!(drawn(cx, w, &format!("theme-chips nord = {want}")), "{what}: the grid's nord, {want}");
        grid_pick(cx, w, "nord");
        assert_eq!(chips_of(&raw_now(cx)), want, "{what}: picking nord paints them");
        wheel_to(cx, w, "theme-option nord");
        assert!(drawn(cx, w, &format!("theme-chips nord = {want}")), "{what}: nord, picked, the same");
        wheel_to(cx, w, "theme-button");
        click(cx, w, "theme-button");
    }
    // A file changed while the grid is open.
    pg.view.update(cx, |v, cx| v.set_theme("paper", cx));
    grid(cx, w);
    std::fs::write(&over, palette_text(12)).expect("nord's file, while open");
    let want = nord();
    grid_pick(cx, w, "nord");
    assert_eq!(chips_of(&raw_now(cx)), want, "changed while open: picking paints the new file");
    wheel_to(cx, w, "theme-option nord");
    assert!(drawn(cx, w, &format!("theme-chips nord = {want}")), "changed while open: nord's cell says what it painted");
}

// ── Round 4 (Shady #151 R3 at 0bfc9fc) ────────────────────────────────

/// Shady #151 R3-01: Exact colour… from another tab, Settings hidden
/// behind it (its tab and its list kept) while the window got shorter.
/// Settings' list last laid out in the tall window: Accent's row whole in
/// its view, the list at its top, every row closed. The row's own scroll
/// is reckoned in that view, so it moves nothing; back in front at the
/// short height, Settings lays Accent's row out past its view and its
/// overdraw (from the list's top), and the reveal finds no field to
/// measure. Within its frames the row comes in from the layout the list
/// has now, the field whole in view under the band and focused; then
/// nothing asks for a frame. Red on `0bfc9fc`: the reveal ended with no
/// field to measure, and the field was never drawn.
#[gpui_kit::test]
fn exact_colour_shows_the_field_after_a_hidden_resize(cx: &mut TestAppContext) {
    use super::settings_scopes_ui_tests::{resize, scrolled};
    let pg = window(cx, "exact-hidden-resize", (1440., 1080.));
    let w = pg.w;
    motion_level(cx, &pg.view, Level::Off);
    open_settings(cx, &pg);
    click(cx, w, "settings-scope All");
    find(cx, w, "");
    let list = |cx: &mut TestAppContext| {
        pg.view.read_with(cx, |v, _| v.settings.view.borrow().as_ref().map(|s| s.list.viewport_bounds()).expect("Settings' list"))
    };
    let tall = list(cx);
    assert!(scrolled(cx, &pg).abs() < 0.5, "the list at its top");
    assert_eq!(pg.view.read_with(cx, |v, _| v.settings_opened()), None, "every row closed");
    let view = super::settings_continuity_tests::in_view(cx, w).expect("the list's view");
    let row = painted(cx, w, "row app-accent").expect("Accent's row drawn");
    assert!(row.top() >= view.top() && row.bottom() <= view.bottom(), "1440 × 1080: Accent's row whole in the view: {row:?} in {view:?}");
    let below = f32::from(row.top() - tall.top());
    // Usage's key: Settings behind it, its tab and its view kept.
    press(cx, w, crate::views::view_keys(cfg!(target_os = "macos"), cfg!(target_os = "linux")).1);
    settle(cx, w, 8);
    let (front, tab, kept) = pg.view.read_with(cx, |v, _| {
        (v.model.tabs.view(), v.model.tabs.iter().any(|t| t.kind == crate::tabs::Kind::Settings), v.settings.view.borrow().is_some())
    });
    assert_eq!((front, tab, kept), (Some(crate::tabs::Kind::Usage), true, true), "Usage in front; Settings' tab and view kept");
    resize(cx, &pg, (1440., 480.));
    assert_eq!(list(cx), tall, "hidden, its list's view the tall one it last laid out");
    command(cx, &pg, "Change accent…");
    type_in(cx, w, "exact");
    let missed = crate::settings_view::reveal_missed();
    down(cx, w, "enter");
    up(cx, w, "enter");
    let passes = usize::from(crate::settings_view::REVEAL_PASSES);
    let frames = settle(cx, w, 4 * passes);
    crate::app::next_press();
    // The row's scroll, reckoned in the tall view, moved nothing; Settings
    // in front laid its list out short, from its top, Accent's row past
    // its view and its overdraw: the reveal found no field to measure.
    let short = list(cx);
    assert!(short.size.height < tall.size.height, "Settings in front, its list as tall as the window lets: {short:?}");
    let past = f32::from(short.size.height) + crate::settings_view::OVERDRAW;
    assert!(below > past, "Accent's row, from the list's top, past the short view and its overdraw: {below} > {past}");
    assert!(crate::settings_view::reveal_missed() > missed, "a frame of the reveal's with the field not laid out");
    assert!(frames <= passes, "within the reveal's frames, then none asked for: {frames}");
    field_in_view(cx, w, "after a hidden resize, its frames");
    wait(cx, w, &pg.view, 1_500);
    field_in_view(cx, w, "after a hidden resize, 1.5 s on");
    type_in(cx, w, "#2bd47d");
    let typed = pg.view.read_with(cx, |v, cx| v.settings_input.read(cx).value().to_string());
    assert_eq!(typed, "#2bd47d", "focused: what is typed, in it");
}

/// Shady #151 R3-03: the theme bound now is nord, painted from its
/// `themes/nord` file; the file then changes, or goes. Ctrl K's nord row,
/// still the current one, shows what nord resolves to now, its preview
/// paints that, and Enter keeps what the preview showed: nord, explicit,
/// those colours, nothing asked of the writer (the binding, a name, is
/// unchanged). Enter on it unmoved, nothing previewed, does the same; Esc
/// after its preview puts back what was on screen. Red on `0bfc9fc`: Enter
/// put back the colours nord was painted with, under a row and a preview
/// that said otherwise.
#[gpui_kit::test]
fn enter_on_the_current_theme_keeps_what_its_row_shows(cx: &mut TestAppContext) {
    let pg = window(cx, "current-named", NARROW);
    let w = pg.w;
    let base = base_of(&pg);
    let over = base.join("themes").join("nord");
    let was = chips_of(&crate::theme::parse_theme_file(&palette_text(1)));
    for (what, next) in [("its file changed", Some(palette_text(3))), ("its file gone", None)] {
        for how in ["Esc after its preview", "Enter after its preview", "Enter, unmoved"] {
            std::fs::write(&over, palette_text(1)).expect("nord's file");
            pg.view.update(cx, |v, cx| v.set_theme("nord", cx));
            saved(cx, &pg);
            assert_eq!(chips_of(&raw_now(cx)), was, "{what}: nord, painted from its file");
            match &next {
                Some(t) => std::fs::write(&over, t).expect("nord's file, changed"),
                None => std::fs::remove_file(&over).expect("nord's file, gone"),
            }
            let now = chips_of(&crate::theme::lookup("nord", Some(&base)).expect("nord"));
            assert_ne!(now, was, "{what}: nord resolves to other colours now");
            let case = format!("{what}, {how}");
            let (gen0, before) = (app_gen(cx, &pg), bytes(&pg));
            command(cx, &pg, "Change theme…");
            assert_eq!(current_rows(cx, &pg.view), ["nord"], "{case}: nord, current");
            assert_eq!(list_chips(cx, &pg.view, "nord"), Some(now.clone()), "{case}: its row's colours");
            assert_eq!(chips_of(&raw_now(cx)), was, "{case}: the screen as it was, nothing previewed");
            if how != "Enter, unmoved" {
                type_in(cx, w, "nord");
                assert_eq!(selected(cx, &pg.view).as_deref(), Some("nord"), "{case}: nord selected");
                assert_eq!(chips_of(&raw_now(cx)), now, "{case}: its preview");
            }
            let esc = how.starts_with("Esc");
            press(cx, w, if esc { "escape" } else { "enter" });
            assert!(!palette_open(cx, &pg.view), "{case}: closed");
            let want = if esc { was.clone() } else { now.clone() };
            assert_eq!((scheme(cx).0, follows(cx, &pg), chips_of(&raw_now(cx))), ("nord".to_string(), false, want), "{case}: on screen");
            assert_eq!(app_gen(cx, &pg), gen0, "{case}: nothing asked of the writer");
            saved(cx, &pg);
            assert_eq!(bytes(&pg), before, "{case}: the file as it was");
        }
    }
}

/// What the pickers' last reading skipped, and why.
fn skipped(cx: &mut TestAppContext, pg: &Page) -> Vec<String> {
    pg.view.read_with(cx, |v, _| v.theme_files.skipped.clone())
}

/// Shady #151 R3-02: a FIFO with no writer at an entry not in use
/// (`themes/nord`, paper picked). Launch, Settings' Theme row and Ctrl K's
/// Change theme… never open it, so nothing waits on it: nord's entry shows
/// the compiled colours, previews and picks them, and the reading says
/// why. Saved as the theme itself, launch skips it too, and warns. Red on
/// `0bfc9fc`: launch (and each opening) opened it on the UI thread and
/// waited there until the test's guard let it go.
#[cfg(unix)]
#[gpui_kit::test]
fn a_fifo_among_the_themes_is_never_opened(cx: &mut TestAppContext) {
    let pg = page(cx, "theme-fifo", NARROW);
    let w = pg.w;
    let base = base_of(&pg);
    std::fs::write(base.join("config"), "theme = dracula\n").expect("its config");
    pg.view.update(cx, |v, cx| v.set_theme("paper", cx));
    settle(cx, w, 8);
    let fifo = crate::theme::test_fifo::Fifo::at(&base.join("themes").join("nord"));
    let why = format!("{}: not a regular file; skipped", fifo.path.display());
    let compiled = chips("nord");
    let l = crate::theme::launch(None, None, Some("paper"), &base, None);
    let got = (l.name.as_str(), l.source, l.follow.0.as_str());
    assert_eq!(got, ("paper", crate::theme::Source::Settings, "dracula"), "launch: paper, Follow's dracula");
    pg.view.update(cx, |v, cx| {
        v.launched(&l, None);
        cx.notify();
    });
    settle(cx, w, 8);
    assert_eq!(fifo.opened(), 0, "launch: the FIFO never opened");
    let follow = pg.view.read_with(cx, |v, _| (v.config_theme.to_string(), v.config_raw.map(|r| chips_of(&r))));
    assert_eq!(follow, ("dracula".to_string(), Some(chips("dracula"))), "launch: Follow's, as launch read it");
    grid(cx, w);
    wheel_to(cx, w, "theme-option nord");
    assert!(drawn(cx, w, &format!("theme-chips nord = {compiled}")), "the grid: nord's compiled colours");
    assert_eq!(fifo.opened(), 0, "the Theme row: never opened");
    assert_eq!(skipped(cx, &pg), std::slice::from_ref(&why), "the grid: why");
    grid_pick(cx, w, "nord");
    assert_eq!(chips_of(&raw_now(cx)), compiled, "picked: the compiled nord");
    wheel_to(cx, w, "theme-button");
    click(cx, w, "theme-button");
    pg.view.update(cx, |v, cx| v.set_theme("paper", cx));
    command(cx, &pg, "Change theme…");
    assert_eq!(list_chips(cx, &pg.view, "nord"), Some(compiled.clone()), "Ctrl K: nord's compiled colours");
    type_in(cx, w, "nord");
    assert_eq!(chips_of(&raw_now(cx)), compiled, "Ctrl K: its preview");
    press(cx, w, "escape");
    assert_eq!(fifo.opened(), 0, "Ctrl K: never opened");
    assert_eq!(skipped(cx, &pg), std::slice::from_ref(&why), "Ctrl K: why");
    // Saved as the theme: launch paints the compiled nord, and says why.
    let l = crate::theme::launch(None, None, Some("nord"), &base, None);
    assert_eq!((l.name.as_str(), chips_of(&l.raw)), ("nord", compiled), "launch, nord saved: the compiled nord");
    assert!(l.warnings.contains(&why), "and why: {:?}", l.warnings);
    assert_eq!(fifo.opened(), 0, "never opened");
}

/// Shady #151 R3-02: a `themes/nord` file one byte longer than 64 KiB, its
/// colours in its last lines, is not read: nord's entry shows the compiled
/// colours in Settings' grid and Ctrl K's list, previews and picks them,
/// and the reading says why; saved as the theme, launch paints the
/// compiled nord and warns. Exactly 64 KiB, it is read. Red on `0bfc9fc`:
/// read whole and parsed, its colours everywhere.
#[gpui_kit::test]
fn a_theme_file_over_64_kib_is_not_read(cx: &mut TestAppContext) {
    let pg = page(cx, "theme-big", NARROW);
    let w = pg.w;
    let base = base_of(&pg);
    let over = base.join("themes").join("nord");
    let sized = |n: u64, k: u32| {
        let tail = palette_text(k);
        let text = format!("{}\n{tail}", "#".repeat(n as usize - tail.len() - 1));
        assert_eq!(text.len() as u64, n, "{n} bytes");
        text
    };
    let compiled = chips("nord");
    let why = format!("{}: longer than 64 KiB; skipped", over.display());
    pg.view.update(cx, |v, cx| v.set_theme("paper", cx));
    settle(cx, w, 8);
    std::fs::write(&over, sized(crate::theme::FILE_CAP + 1, 6)).expect("nord's file, a byte too long");
    grid(cx, w);
    wheel_to(cx, w, "theme-option nord");
    assert!(drawn(cx, w, &format!("theme-chips nord = {compiled}")), "the grid: the compiled colours, not the file's");
    assert_eq!(skipped(cx, &pg), std::slice::from_ref(&why), "and why");
    grid_pick(cx, w, "nord");
    assert_eq!(chips_of(&raw_now(cx)), compiled, "picked: the compiled nord");
    wheel_to(cx, w, "theme-button");
    click(cx, w, "theme-button");
    pg.view.update(cx, |v, cx| v.set_theme("paper", cx));
    command(cx, &pg, "Change theme…");
    assert_eq!(list_chips(cx, &pg.view, "nord"), Some(compiled.clone()), "Ctrl K: the compiled colours");
    type_in(cx, w, "nord");
    assert_eq!(chips_of(&raw_now(cx)), compiled, "Ctrl K: its preview");
    press(cx, w, "escape");
    let l = crate::theme::launch(None, None, Some("nord"), &base, None);
    assert_eq!(chips_of(&l.raw), compiled, "launch, nord saved: the compiled nord");
    assert!(l.warnings.contains(&why), "and why: {:?}", l.warnings);
    // Exactly 64 KiB: read.
    let text = sized(crate::theme::FILE_CAP, 7);
    std::fs::write(&over, &text).expect("nord's file, 64 KiB");
    let want = chips_of(&crate::theme::parse_theme_file(&text));
    grid(cx, w);
    wheel_to(cx, w, "theme-option nord");
    assert!(drawn(cx, w, &format!("theme-chips nord = {want}")), "64 KiB: the file's colours, {want}");
    assert!(skipped(cx, &pg).is_empty(), "64 KiB: nothing skipped");
}

/// Tests: a theme files' reader that, at a path ending in `tail`
/// (`themes/nord`, `config`), reads the file and then waits until let go
/// before it hands back what it read, noting the thread it ran on; every
/// file read as the app reads it. It waits however long the test takes:
/// no deadline of the wall clock's lets a held reading land mid-test on a
/// loaded machine (one of 5 s did, beside a CPU hog, every run). A test
/// that fails before letting go leaves that reading's thread waiting; it
/// holds nothing another test needs.
#[derive(Default)]
struct Held {
    go: std::sync::Mutex<bool>,
    cv: std::sync::Condvar,
    on: std::sync::Mutex<Vec<std::thread::ThreadId>>,
    came: std::sync::Condvar,
    done: std::sync::atomic::AtomicUsize,
}

impl Held {
    fn reader(self: &std::sync::Arc<Self>, tail: &'static str) -> crate::app::ThemeReader {
        let me = self.clone();
        std::sync::Arc::new(move |p: &std::path::Path| {
            let got = crate::theme::read_bounded(p);
            if p.ends_with(tail) {
                me.on.lock().expect("its threads").push(std::thread::current().id());
                me.came.notify_all();
                let go = me.go.lock().expect("its gate");
                drop(me.cv.wait_while(go, |go| !*go).expect("its gate"));
                me.done.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            }
            got
        })
    }

    fn go(&self) {
        *self.go.lock().expect("its gate") = true;
        self.cv.notify_all();
    }

    fn hold(&self) {
        *self.go.lock().expect("its gate") = false;
    }

    /// Waits until `n` readings have come to the file, and says how many
    /// have. A reading runs on a thread of its own, which gets there in its
    /// own time, not the test's: a count read without waiting races it (at
    /// most 10 s, then whatever count it is, for the assert to report).
    fn arrived(&self, n: usize) -> usize {
        let on = self.on.lock().expect("its threads");
        let (on, _) = self.came.wait_timeout_while(on, std::time::Duration::from_secs(10), |on| on.len() < n).expect("its threads");
        on.len()
    }

    /// Readings at the file begun, and handed back.
    fn begun(&self) -> usize {
        self.on.lock().expect("its threads").len()
    }

    fn done(&self) -> usize {
        self.done.load(std::sync::atomic::Ordering::SeqCst)
    }

    fn ran_on(&self, t: std::thread::ThreadId) -> bool {
        self.on.lock().expect("its threads").contains(&t)
    }
}

/// Tests, on demand (Shady #160 P3-160-01): with `SYNAPS_TEST_THEME_LATE_MS`
/// set, a reading begun through [`Late::reader`] waits before it reads
/// `themes/nord` until [`Late::go`] lets it go, or that many ms pass. `go`
/// then waits until such a reading has come and its thread has ended, its
/// reading handed back: it lands in the test's next frames. A reading
/// Ctrl K asks for behind one running then reads nord's file after the
/// test's next write and lands in its next `press`, as on a slow Windows
/// runner. Unset (CI, `cargo test`), it holds and waits for nothing.
#[derive(Default)]
struct Late {
    ms: Option<u64>,
    go: std::sync::Mutex<bool>,
    gate: std::sync::Condvar,
    /// Readings' threads it held back, and of those, threads ended.
    held: std::sync::Mutex<(usize, usize)>,
    ended: std::sync::Condvar,
}

thread_local! {
    /// A held-back reading's thread: dropped as it ends, after `off_ui`
    /// has sent what it read.
    static LATE_END: std::cell::RefCell<Option<LateEnd>> = const { std::cell::RefCell::new(None) };
}

struct LateEnd(std::sync::Arc<Late>);

impl Drop for LateEnd {
    fn drop(&mut self) {
        self.0.held.lock().expect("its count").1 += 1;
        self.0.ended.notify_all();
    }
}

impl Late {
    fn new() -> std::sync::Arc<Self> {
        let ms = std::env::var("SYNAPS_TEST_THEME_LATE_MS").ok().and_then(|v| v.parse().ok());
        std::sync::Arc::new(Late { ms, ..Default::default() })
    }

    /// `then`, held back as above (unset: `then` itself).
    fn reader(self: &std::sync::Arc<Self>, then: crate::app::ThemeReader) -> crate::app::ThemeReader {
        let Some(ms) = self.ms else { return then };
        let me = self.clone();
        std::sync::Arc::new(move |p: &std::path::Path| {
            if p.ends_with("themes/nord") {
                LATE_END.with(|e| {
                    let mut e = e.borrow_mut();
                    if e.is_none() {
                        *e = Some(LateEnd(me.clone()));
                        me.held.lock().expect("its count").0 += 1;
                    }
                });
                let go = me.go.lock().expect("its gate");
                drop(me.gate.wait_timeout_while(go, std::time::Duration::from_millis(ms), |go| !*go).expect("its gate"));
            }
            then(p)
        })
    }

    fn go(&self) {
        if self.ms.is_none() {
            return;
        }
        *self.go.lock().expect("its gate") = true;
        self.gate.notify_all();
        let held = self.held.lock().expect("its count");
        let ten = std::time::Duration::from_secs(10);
        let (held, _) = self.ended.wait_timeout_while(held, ten, |(n, ended)| *n == 0 || ended < n).expect("its count");
        assert!(held.0 > 0 && held.1 >= held.0, "a held-back reading came, and its thread ended: {:?}", *held);
    }
}

/// `text` written to `path`, its mtime an hour ahead: the pickers' cache
/// never keeps a file whose mtime is not 2 s older than its reading, so
/// every reading reads it, however slowly the test runs (on time, a file
/// read 2 s after it was written is kept, and a reading after that takes
/// it unread).
fn written_ahead(path: &std::path::Path, text: &str) {
    std::fs::write(path, text).expect("its text");
    let ahead = std::time::SystemTime::now() + std::time::Duration::from_secs(3600);
    std::fs::File::options().write(true).open(path).and_then(|f| f.set_modified(ahead)).expect("its mtime, ahead");
}

/// Readings on threads of their own from now on (`off_ui`), their wakes
/// let in (GPUI's leave for real I/O: the thread that hands a reading back
/// wakes the window's task); `false`, the test deterministic again.
fn readings_on_threads(cx: &mut TestAppContext, on: bool) {
    crate::app::jobs_on_threads(on);
    match on {
        true => cx.executor().allow_parking(),
        false => cx.executor().forbid_parking(),
    }
}

/// The window's tasks run until `landed` (a reading on a thread of its own
/// goes on by itself; what it sends back is the window's to take).
fn until_landed(cx: &mut TestAppContext, what: &str, landed: impl Fn(&mut TestAppContext) -> bool) {
    let t0 = std::time::Instant::now();
    loop {
        cx.run_until_parked();
        if landed(cx) {
            return;
        }
        assert!(t0.elapsed() < std::time::Duration::from_secs(10), "{what}: never landed");
        std::thread::sleep(std::time::Duration::from_millis(2));
    }
}

/// Shady #151 R3-02: a theme file slow to read (a test's reader that reads
/// `themes/nord`, then waits until let go) holds up nothing, on a thread
/// of its own as the app's background executor runs it.
///
/// - Settings' Theme row opens at once, its grid drawn, nord's cell in the
///   compiled colours, the reader never on the UI thread and still waiting.
/// - Opened again while that reading runs, no second one starts; let go,
///   the first lands and the one asked for then follows it: nord's cell
///   shows the file as it is now, in the open grid.
/// - A pick of nord while a reading runs paints at once what nord's cell
///   shows, reading nothing (Shady #151 R4-01); the reading it asked for
///   follows the one running and lands with nord's file as it is now, on
///   its cell and on the window together, nord still the choice.
/// - Ctrl K's Change theme…: its nord row, and its preview, show what was
///   read last until the new reading lands, then both what it read. With
///   nothing reading, the file changed again, Enter reads nothing and
///   paints what the preview showed.
///
/// Red on `0bfc9fc`: the opening read every file on the UI thread and
/// waited there on the reader. Shady #160 P3-160-01: the row alone was
/// waited for, but it shows set_theme's reading, and the one Ctrl K asked
/// for, which follows it, may not have read nord's file yet; written
/// again, it landed with the later file (Windows CI). Red on `1787a3f`
/// with `SYNAPS_TEST_THEME_LATE_MS=3000` ([`Late`]): every run.
#[gpui_kit::test]
fn a_slow_theme_file_holds_up_no_opening(cx: &mut TestAppContext) {
    let pg = page(cx, "theme-slow", NARROW);
    let w = pg.w;
    let base = base_of(&pg);
    let over = base.join("themes").join("nord");
    let ix = crate::palettes::THEMES.iter().position(|t| t.0 == "nord").expect("nord");
    let text = |k: u32| chips_of(&crate::theme::parse_theme_file(&palette_text(k)));
    let nord_is = |cx: &mut TestAppContext, want: &str| pg.view.read_with(cx, |v, _| chips_of(&v.named_raw[ix]) == want);
    let cell = |cx: &mut TestAppContext, want: &str, what: &str| {
        wheel_to(cx, w, "theme-option nord");
        assert!(drawn(cx, w, &format!("theme-chips nord = {want}")), "{what}: nord's cell, {want}");
    };
    let close = |cx: &mut TestAppContext| {
        wheel_to(cx, w, "theme-button");
        click(cx, w, "theme-button");
        assert!(!drawn(cx, w, "theme-grid"), "closed");
    };
    pg.view.update(cx, |v, cx| v.set_theme("paper", cx));
    settle(cx, w, 8);
    let held = std::sync::Arc::new(Held::default());
    pg.view.update(cx, |v, _| v.theme_files.reader = held.reader("themes/nord"));
    readings_on_threads(cx, true);
    let ui = std::thread::current().id();
    // At once, the compiled colours while the file is read.
    written_ahead(&over, &palette_text(4));
    grid(cx, w);
    assert_eq!(held.arrived(1), 1, "a reading at nord's file");
    assert!(!held.ran_on(ui), "the reader never on the UI thread");
    cell(cx, &chips("nord"), "while its file is read, the compiled colours");
    assert_eq!((held.begun(), held.done()), (1, 0), "its reading still waiting");
    // Opened again meanwhile: one reading at a time, the next after it.
    written_ahead(&over, &palette_text(5));
    close(cx);
    grid(cx, w);
    assert_eq!((held.begun(), held.done()), (1, 0), "opened again: no second reading while the first runs");
    held.go();
    until_landed(cx, "the grid", |cx| nord_is(cx, &text(5)));
    settle(cx, w, 8);
    assert_eq!(held.begun(), 2, "the reading asked for meanwhile, after the first");
    assert!(drawn(cx, w, "theme-grid"), "the grid still open");
    cell(cx, &text(5), "the file as it is now, in place");
    // A pick while a reading runs: what nord's cell shows, at once; the
    // reading it asked for, after the one running, lands on both.
    held.hold();
    close(cx);
    grid(cx, w);
    // Its file read (as it was) before it changes: the reading the pick
    // asks for then finds it changed, never kept from this one.
    assert_eq!(held.arrived(3), 3, "the opening's reading at nord's file");
    written_ahead(&over, &palette_text(9));
    grid_pick(cx, w, "nord");
    assert_eq!(chips_of(&raw_now(cx)), text(5), "picked: what nord's cell shows, at once");
    held.go();
    until_landed(cx, "the reading the pick asked for", |cx| pg.view.read_with(cx, |v, _| !v.theme_files.reading()));
    assert_eq!(held.done(), 4, "the reading running, then the one the pick asked for");
    settle(cx, w, 8);
    cell(cx, &text(9), "landed: nord's file as it is now");
    assert_eq!(chips_of(&raw_now(cx)), text(9), "and the window, nord still the choice");
    close(cx);
    // Ctrl K: what was read last, until the new reading lands.
    pg.view.update(cx, |v, cx| v.set_theme("paper", cx));
    // The reading Ctrl K asks for behind that one, through `late`.
    let late = Late::new();
    pg.view.update(cx, |v, _| v.theme_files.reader = late.reader(held.reader("themes/nord")));
    held.hold();
    written_ahead(&over, &palette_text(8));
    command(cx, &pg, "Change theme…");
    assert_eq!(list_chips(cx, &pg.view, "nord"), Some(text(9)), "Ctrl K: nord's row, what was read last");
    type_in(cx, w, "nord");
    assert_eq!(chips_of(&raw_now(cx)), text(9), "its preview, the same");
    held.go();
    // set_theme's reading lands first, and nord's row shows it; the one
    // Ctrl K asked for starts as it lands and may not have read nord's file
    // yet. Both landed, nothing reading, before the file changes again.
    let idle = |cx: &mut TestAppContext| pg.view.read_with(cx, |v, _| !v.theme_files.reading());
    until_landed(cx, "Ctrl K", |cx| list_chips(cx, &pg.view, "nord") == Some(text(8)) && idle(cx));
    assert_eq!((held.begun(), held.done()), (6, 6), "set_theme's reading, then the one Ctrl K asked for");
    settle(cx, w, 8);
    assert_eq!(chips_of(&raw_now(cx)), text(8), "its preview, what was read now");
    assert!(!held.ran_on(ui), "the reader never on the UI thread");
    written_ahead(&over, &palette_text(10));
    late.go();
    press(cx, w, "enter");
    assert_eq!((idle(cx), held.begun()), (true, 6), "Enter: no reading asked for");
    assert_eq!((scheme(cx).0, chips_of(&raw_now(cx))), ("nord".to_string(), text(8)), "Enter paints what the preview showed");
    readings_on_threads(cx, false);
}

/// Shady #151 R3-02, R4-01: Follow picked while a reading runs that read
/// the Synaps config before it changed. The config names paper; a reading
/// (the test's reader holding it at the config, read) waits; the config
/// then names dracula, and Follow clicked in the grid paints at once what
/// its cell shows, paper, reading nothing. Let go, the reading lands, then
/// the one the pick asked for, with dracula: Follow's cell and the window
/// both dracula, still following. Red on `0bfc9fc`: the opening read the
/// config on the UI thread, never through the pickers' reader.
#[gpui_kit::test]
fn following_while_a_reading_runs_lands_the_config_as_it_is(cx: &mut TestAppContext) {
    let pg = page(cx, "theme-follow-held", NARROW);
    let w = pg.w;
    let base = base_of(&pg);
    written_ahead(&base.join("config"), "theme = paper\n");
    pg.view.update(cx, |v, cx| v.set_theme("nord", cx));
    settle(cx, w, 8);
    let held = std::sync::Arc::new(Held::default());
    pg.view.update(cx, |v, _| v.theme_files.reader = held.reader("config"));
    readings_on_threads(cx, true);
    let ui = std::thread::current().id();
    grid(cx, w);
    assert_eq!((held.arrived(1), held.done(), held.ran_on(ui)), (1, 0, false), "a reading at the config, off the UI thread, waiting");
    written_ahead(&base.join("config"), "theme = dracula\n");
    grid_pick(cx, w, "@follow");
    assert_eq!((follows(cx, &pg), scheme(cx).0), (true, "paper".to_string()), "Follow: what its cell shows, at once");
    held.go();
    until_landed(cx, "the readings", |cx| pg.view.read_with(cx, |v, _| !v.theme_files.reading()));
    assert_eq!(held.done(), 2, "the reading running, then the one the pick asked for");
    settle(cx, w, 8);
    let follow = pg.view.read_with(cx, |v, _| v.config_theme.to_string());
    assert_eq!(
        (follow.as_str(), scheme(cx).0.as_str(), follows(cx, &pg)),
        ("dracula", "dracula", true),
        "Follow's and the window's: the config as it is now"
    );
    wheel_to(cx, w, "theme-option @follow");
    let want = chips("dracula");
    assert!(drawn(cx, w, &format!("theme-chips @follow = {want}")), "Follow's cell: {want}");
    readings_on_threads(cx, false);
}

/// Shady #151 R3-02: the pickers' reading keeps what it read of each file
/// by path, as its modification time and length were, and an opening reads
/// again only what changed. A file last changed an hour ago is read once
/// over two openings; rewritten to another length (its mtime put back), or
/// another mtime (the same length), it is read again. A file whose mtime
/// is not 2 s older than its reading is never kept (a rewrite that quick,
/// of the same length, may keep its mtime): one dated an hour ahead, so
/// however slow the test, each opening reads it. Each cell shows what was
/// read. Red on `0bfc9fc`: every opening read every file.
#[gpui_kit::test]
fn the_pickers_read_again_only_what_changed(cx: &mut TestAppContext) {
    let pg = page(cx, "theme-cache", NARROW);
    let w = pg.w;
    let base = base_of(&pg);
    let reads: std::sync::Arc<std::sync::Mutex<Vec<PathBuf>>> = Default::default();
    let log = reads.clone();
    pg.view.update(cx, |v, _| {
        v.theme_files.reader = std::sync::Arc::new(move |p: &std::path::Path| {
            log.lock().expect("the reads").push(p.to_path_buf());
            crate::theme::read_bounded(p)
        })
    });
    let (nord, dracula) = (base.join("themes").join("nord"), base.join("themes").join("dracula"));
    let hour = std::time::SystemTime::now() - std::time::Duration::from_secs(3600);
    let aged = |p: &std::path::Path, text: &str, at: std::time::SystemTime| {
        std::fs::write(p, text).expect("its text");
        std::fs::File::options().write(true).open(p).and_then(|f| f.set_modified(at)).expect("its mtime");
    };
    aged(&nord, &palette_text(2), hour);
    aged(&dracula, &palette_text(3), std::time::SystemTime::now() + std::time::Duration::from_secs(3600));
    let count = |p: &std::path::Path| reads.lock().expect("the reads").iter().filter(|q| q.as_path() == p).count();
    let open = |cx: &mut TestAppContext, text: &str| {
        let want = chips_of(&crate::theme::parse_theme_file(text));
        grid(cx, w);
        wheel_to(cx, w, "theme-option nord");
        assert!(drawn(cx, w, &format!("theme-chips nord = {want}")), "nord's cell: {want}");
        wheel_to(cx, w, "theme-button");
        click(cx, w, "theme-button");
    };
    open(cx, &palette_text(2));
    open(cx, &palette_text(2));
    assert_eq!(count(&nord), 1, "nord, unchanged for an hour: read once");
    assert_eq!(count(&dracula), 2, "dracula, dated ahead: read at each opening");
    let longer = format!("{}# more\n", palette_text(5));
    aged(&nord, &longer, hour);
    open(cx, &longer);
    assert_eq!(count(&nord), 2, "nord, another length, its mtime as it was: read again");
    let same = format!("{}# more\n", palette_text(6));
    aged(&nord, &same, hour - std::time::Duration::from_secs(60));
    open(cx, &same);
    assert_eq!(count(&nord), 3, "nord, the same length, another mtime: read again");
    open(cx, &same);
    assert_eq!(count(&nord), 3, "and then kept");
}

// ── Round 5 (Shady #151 R4 at d9c5b5d) ────────────────────────────────

/// The files read on the UI thread (this test's own) since the last look,
/// each by its path under `base` ([`crate::theme::test_looks`]).
fn ui_reads(base: &std::path::Path) -> Vec<String> {
    crate::theme::test_looks::taken().iter().map(|p| p.strip_prefix(base).unwrap_or(p).display().to_string()).collect()
}

/// The window launched following this test's Synaps config, as `main.rs`
/// resolves it ([`crate::theme::launch`]): its theme painted, Follow's
/// entry what launch read.
fn launched_following(cx: &mut TestAppContext, pg: &Page, base: &std::path::Path) {
    let l = crate::theme::launch(None, None, None, base, None);
    assert!(l.follows, "launch follows the config");
    pg.view.update(cx, |v, cx| {
        v.launched(&l, None);
        crate::app::paint_theme(l.name.clone(), l.raw, cx);
        v.views_changed(cx);
    });
    settle(cx, pg.w, 8);
}

/// Change theme…'s list as shown: each row's title and where the query
/// marks it (its title's chars, its meta's), the row selected, and what
/// the window paints.
type Listed = (Vec<(String, Vec<usize>, Vec<usize>)>, Option<String>, String);
fn listed(cx: &mut TestAppContext, view: &Entity<AppView>) -> Listed {
    let rows = view.read_with(cx, |v, _| {
        let Some(p) = v.palette.as_ref() else { return Vec::new() };
        p.shown.iter().zip(&p.marks).map(|(&i, (t, m))| (p.entries()[i].title.to_string(), t.clone(), m.clone())).collect()
    });
    (rows, selected(cx, view), chips_of(&raw_now(cx)))
}

/// Shady #151 R4-01, as Haseeb scoped it: no picker action reads a file on
/// the UI thread. The window follows the config (paper); nord's file (a
/// link to one elsewhere, where Unix has links) is read by the pickers'
/// reading, which waits there (on a thread of its own) until let go.
/// While it waits, each of these paints at once, as its handler returns,
/// what its row shows, and no file is read on the UI thread
/// ([`crate::theme::test_looks`]):
///
/// - the grid's nord (the compiled colours: nothing read yet), its Follow
///   (paper, as launch read it);
/// - Ctrl K's Change theme…, nord previewed, then Esc: Follow again;
/// - Next theme, from paper: default;
/// - nord picked again, then dracula.
///
/// Let go, the reading lands: nord's cell shows its file, and the window
/// still paints dracula (nord's late colours never over the newer choice).
/// nord picked then paints what its cell shows, its file's. Its file
/// changed (written through its own path: on Unix the link's, so what
/// changes is the file elsewhere; on Windows the copy's), nord picked: its
/// cell's colours at once, and the reading that pick asked for lands on
/// its cell and the window together, nord still the choice; picked then
/// left for dracula before it lands, the window stays dracula. Red on `d9c5b5d`: the grid's picks, the cancel back to
/// Follow and Next theme each read their files on the UI thread, and
/// painted what they said, not what the row showed.
#[gpui_kit::test]
fn no_picker_action_reads_a_file_on_the_ui_thread(cx: &mut TestAppContext) {
    let pg = page(cx, "theme-ui-thread", NARROW);
    let w = pg.w;
    let base = base_of(&pg);
    std::fs::write(base.join("config"), "theme = paper\n").expect("its config");
    let source = base.join("nord-elsewhere");
    std::fs::write(&source, palette_text(4)).expect("nord's colours");
    let nord = base.join("themes").join("nord");
    #[cfg(unix)]
    std::os::unix::fs::symlink(&source, &nord).expect("nord's file, a link");
    #[cfg(not(unix))]
    std::fs::copy(&source, &nord).expect("nord's file");
    let text = |k: u32| chips_of(&crate::theme::parse_theme_file(&palette_text(k)));
    launched_following(cx, &pg, &base);
    let held = std::sync::Arc::new(Held::default());
    pg.view.update(cx, |v, _| v.theme_files.reader = held.reader("themes/nord"));
    readings_on_threads(cx, true);
    let idle = |cx: &mut TestAppContext| pg.view.read_with(cx, |v, _| !v.theme_files.reading());
    grid(cx, w);
    assert_eq!((held.arrived(1), held.done()), (1, 0), "a reading, waiting at nord's file");
    let _ = ui_reads(&base);
    let mut log: Vec<(String, String)> = Vec::new();
    let mut step = |cx: &mut TestAppContext, what: &str, shown: String| {
        let got = format!("{what}: {} · read on the UI thread {:?}", chips_of(&raw_now(cx)), ui_reads(&base));
        log.push((got, format!("{what}: {shown} · read on the UI thread []")));
    };
    grid_pick(cx, w, "nord");
    step(cx, "the grid's nord", chips("nord"));
    grid_pick(cx, w, "@follow");
    step(cx, "the grid's Follow", chips("paper"));
    command(cx, &pg, "Change theme…");
    type_in(cx, w, "nord");
    step(cx, "Ctrl K's nord, previewed", chips("nord"));
    press(cx, w, "escape");
    step(cx, "Esc, back to Follow", chips("paper"));
    command(cx, &pg, "Next theme");
    step(cx, "Next theme, from paper", chips("default"));
    grid_pick(cx, w, "nord");
    grid_pick(cx, w, "dracula");
    step(cx, "nord, then dracula", chips("dracula"));
    let (got, want): (Vec<_>, Vec<_>) = log.into_iter().unzip();
    assert_eq!(got, want, "each, at once, what its row shows; no file read on the UI thread");
    assert_eq!((held.begun(), held.done()), (1, 0), "all while the reading waited at nord's file");
    // Let go: the late reading lands on the cells, not over the newer choice.
    held.go();
    until_landed(cx, "the readings", idle);
    settle(cx, w, 8);
    wheel_to(cx, w, "theme-option nord");
    assert!(drawn(cx, w, &format!("theme-chips nord = {}", text(4))), "landed: nord's cell, its file's colours");
    assert_eq!(
        (scheme(cx).0, chips_of(&raw_now(cx))),
        ("dracula".to_string(), chips("dracula")),
        "nord's late colours, never over dracula"
    );
    grid_pick(cx, w, "nord");
    assert_eq!(
        (chips_of(&raw_now(cx)), ui_reads(&base)),
        (text(4), Vec::<String>::new()),
        "nord now: what its cell shows, read on no UI thread"
    );
    until_landed(cx, "nord's reading", idle);
    // Its file changed, nord picked: its cell's colours at once; what that
    // pick's reading read, on its cell and the window together.
    held.hold();
    std::fs::write(&nord, palette_text(6)).expect("nord's colours, changed (through its link, on Unix)");
    let before = held.begun();
    grid_pick(cx, w, "nord");
    let painted = (chips_of(&raw_now(cx)), ui_reads(&base));
    assert_eq!(
        (painted, held.arrived(before + 1), held.done()),
        ((text(4), Vec::<String>::new()), before + 1, before),
        "its cell's colours at once; its reading at nord's file, waiting"
    );
    held.go();
    until_landed(cx, "the pick's reading", idle);
    settle(cx, w, 8);
    wheel_to(cx, w, "theme-option nord");
    assert!(drawn(cx, w, &format!("theme-chips nord = {}", text(6))), "landed: nord's cell, its file's colours now");
    assert_eq!((scheme(cx).0, chips_of(&raw_now(cx))), ("nord".to_string(), text(6)), "and the window, nord still the choice");
    // Picked, then left for dracula before its reading lands.
    held.hold();
    std::fs::write(&nord, palette_text(7)).expect("nord's colours, changed again");
    grid_pick(cx, w, "nord");
    grid_pick(cx, w, "dracula");
    held.go();
    until_landed(cx, "the last readings", idle);
    settle(cx, w, 8);
    wheel_to(cx, w, "theme-option nord");
    assert!(drawn(cx, w, &format!("theme-chips nord = {}", text(7))), "landed: nord's cell");
    assert_eq!((scheme(cx).0, chips_of(&raw_now(cx))), ("dracula".to_string(), chips("dracula")), "the window: dracula, the newer choice");
    assert!(ui_reads(&base).is_empty(), "no file read on the UI thread");
    readings_on_threads(cx, false);
}

/// Shady #151 R4-02: the window follows the config, which names paper,
/// and Change theme…'s reading has landed: Follow's row says `now paper`,
/// its chips paper's, current. The config then names dracula (after that
/// reading; nothing watches it). Enter on Follow, unmoved or after its
/// preview, keeps what its row and its preview show: paper, still
/// following, no file read on the UI thread, no reading asked for, nothing
/// asked of the writer, the settings file as it was. Esc after its
/// preview follows the config again: paper at once (what its row shows),
/// no file read on the UI thread, then the reading it asked for, which
/// lands with dracula, painted; nothing written either. Red on `d9c5b5d`:
/// Enter put the binding back as a cancel does, reading the config on the
/// UI thread, and painted dracula, which nothing had shown.
#[gpui_kit::test]
fn enter_on_the_current_follow_row_keeps_what_it_shows(cx: &mut TestAppContext) {
    let pg = window(cx, "current-follow", NARROW);
    let w = pg.w;
    let base = base_of(&pg);
    std::fs::write(base.join("config"), "theme = paper\n").expect("its config");
    launched_following(cx, &pg, &base);
    let held = std::sync::Arc::new(Held::default());
    held.go();
    pg.view.update(cx, |v, _| v.theme_files.reader = held.reader("config"));
    readings_on_threads(cx, true);
    let idle = |cx: &mut TestAppContext| pg.view.read_with(cx, |v, _| !v.theme_files.reading());
    let follow = "Follow the Synaps config";
    let mut log: Vec<(String, String)> = Vec::new();
    for how in ["Enter, unmoved", "Enter after its preview", "Esc after its preview"] {
        std::fs::write(base.join("config"), "theme = paper\n").expect("its config, paper");
        command(cx, &pg, "Change theme…");
        until_landed(cx, how, idle);
        settle(cx, w, 8);
        assert_eq!(list_chips(cx, &pg.view, follow), Some(chips("paper")), "{how}: Follow's row, as read: paper");
        assert_eq!(current_rows(cx, &pg.view), [follow], "{how}: Follow, current");
        std::fs::write(base.join("config"), "theme = dracula\n").expect("its config, dracula");
        let _ = ui_reads(&base);
        let (gen0, before, read0) = (app_gen(cx, &pg), bytes(&pg), held.begun());
        if how != "Enter, unmoved" {
            type_in(cx, w, "follow");
            assert_eq!(selected(cx, &pg.view).as_deref(), Some(follow), "{how}: Follow selected");
            assert_eq!(chips_of(&raw_now(cx)), chips("paper"), "{how}: its preview, paper");
        }
        let esc = how.starts_with("Esc");
        // A reading the key asks for waits at the config until the look at
        // once is taken: on its thread, it could land within the key's frames.
        held.hold();
        press(cx, w, if esc { "escape" } else { "enter" });
        assert!(!palette_open(cx, &pg.view), "{how}: closed");
        let at_once = format!("{} following {} read on the UI thread {:?}", chips_of(&raw_now(cx)), follows(cx, &pg), ui_reads(&base));
        held.go();
        until_landed(cx, how, idle);
        settle(cx, w, 8);
        saved(cx, &pg);
        let then = format!(
            "{} following {}, readings asked {}, writes {}, the settings file as it was {}",
            chips_of(&raw_now(cx)),
            follows(cx, &pg),
            held.begun() - read0,
            app_gen(cx, &pg) - gen0,
            bytes(&pg) == before
        );
        let (paper, dracula) = (chips("paper"), chips("dracula"));
        let want = match esc {
            false => format!(
                "{how}: {paper} following true read on the UI thread []; then {paper} following true, readings asked 0, writes 0, the settings file as it was true"
            ),
            true => format!(
                "{how}: {paper} following true read on the UI thread []; then {dracula} following true, readings asked 1, writes 0, the settings file as it was true"
            ),
        };
        log.push((format!("{how}: {at_once}; then {then}"), want));
    }
    let (got, want): (Vec<_>, Vec<_>) = log.into_iter().unzip();
    assert_eq!(got, want);
    readings_on_threads(cx, false);
}

/// Shady #151 R4-03: a reading that lands under a query matches the list
/// again. A theme of the test's own, `sea`, is a file; the config names
/// it, and a reading has landed: Follow's row says `now sea`.
///
/// - The config then names dracula, and Change theme… opens with its
///   reading waiting at the config. `sea` typed: Follow's row (by its `now
///   sea`), then solarized-dark's (s…e…a); Follow selected, previewed.
///   Landed, Follow says `now dracula` and matches no more: the list is
///   solarized-dark's row alone, marked at s, e, a, selected and
///   previewed (the first match, as typing leaves it).
/// - The config names sea again; opened, its reading waiting, `sea`
///   typed: solarized-dark's row alone (Follow says `now dracula`),
///   selected, previewed. Landed, Follow's row comes in ahead of it,
///   marked at `sea` in its meta; solarized-dark still selected and
///   previewed.
///
/// Red on `d9c5b5d`: the rows took the reading's words, not its matches:
/// Follow stayed under `sea`, selected, its marks on `now dracula`, and
/// its preview dracula; with `sea` matched anew it never came in.
#[gpui_kit::test]
fn a_reading_landing_under_a_query_matches_the_list_again(cx: &mut TestAppContext) {
    let pg = window(cx, "theme-query", NARROW);
    let w = pg.w;
    let base = base_of(&pg);
    std::fs::write(base.join("themes").join("sea"), palette_text(3)).expect("a theme of its own, sea");
    std::fs::write(base.join("config"), "theme = sea\n").expect("its config, sea");
    let held = std::sync::Arc::new(Held::default());
    held.go();
    pg.view.update(cx, |v, _| v.theme_files.reader = held.reader("config"));
    readings_on_threads(cx, true);
    let idle = |cx: &mut TestAppContext| pg.view.read_with(cx, |v, _| !v.theme_files.reading());
    let (follow, solar) = ("Follow the Synaps config", "solarized-dark");
    let sea = chips_of(&crate::theme::parse_theme_file(&palette_text(3)));
    command(cx, &pg, "Change theme…");
    until_landed(cx, "the first reading", idle);
    settle(cx, w, 8);
    assert_eq!(list_chips(cx, &pg.view, follow), Some(sea.clone()), "Follow's row, as read: sea");
    press(cx, w, "escape");
    until_landed(cx, "Esc", idle);
    let mut log: Vec<(Listed, Listed)> = Vec::new();
    // Matched by its old words.
    std::fs::write(base.join("config"), "theme = dracula\n").expect("its config, dracula");
    held.hold();
    command(cx, &pg, "Change theme…");
    type_in(cx, w, "sea");
    assert_eq!(rows(cx, &pg.view), [follow, solar], "`sea`: Follow's row by its `now sea`, then solarized-dark's");
    assert_eq!((selected(cx, &pg.view).as_deref(), chips_of(&raw_now(cx))), (Some(follow), sea.clone()), "Follow selected, previewed");
    held.go();
    until_landed(cx, "Follow, dracula", idle);
    settle(cx, w, 8);
    log.push((listed(cx, &pg.view), (vec![(solar.to_string(), vec![0, 7, 11], vec![])], Some(solar.to_string()), chips(solar))));
    press(cx, w, "escape");
    until_landed(cx, "Esc", idle);
    // Matched by its new words.
    std::fs::write(base.join("config"), "theme = sea\n").expect("its config, sea again");
    held.hold();
    command(cx, &pg, "Change theme…");
    type_in(cx, w, "sea");
    assert_eq!(rows(cx, &pg.view), [solar], "`sea`: solarized-dark's row alone, Follow saying `now dracula`");
    assert_eq!(
        (selected(cx, &pg.view).as_deref(), chips_of(&raw_now(cx))),
        (Some(solar), chips(solar)),
        "solarized-dark selected, previewed"
    );
    held.go();
    until_landed(cx, "Follow, sea", idle);
    settle(cx, w, 8);
    log.push((
        listed(cx, &pg.view),
        (
            vec![(follow.to_string(), vec![], vec![4, 5, 6]), (solar.to_string(), vec![0, 7, 11], vec![])],
            Some(solar.to_string()),
            chips(solar),
        ),
    ));
    let (got, want): (Vec<_>, Vec<_>) = log.into_iter().unzip();
    assert_eq!(got, want, "each landing: the list matched again, its selection and its preview");
    press(cx, w, "escape");
    until_landed(cx, "Esc", idle);
    readings_on_threads(cx, false);
}

/// Shady #151 R4-03: the row a landing selects is in view. A short window,
/// its list a few rows tall; the config names rose-pine, and a reading has
/// landed: Follow says `now rose-pine`. The config then names dracula, and
/// Change theme… opens with its reading waiting at the config. `r` typed:
/// eleven themes, then Follow (by its `now rose-pine`), last, out of view;
/// ↑ selects it, the list scrolled down to it. Landed, Follow matches `r`
/// no more (`now dracula`: an r, not at a word's start): rose-pine, the
/// first match, selected, previewed, and in view, the list at its top.
/// Red on `d9c5b5d`: Follow stayed, selected, the list where it was.
#[gpui_kit::test]
fn a_reading_landing_under_a_query_keeps_the_selection_in_view(cx: &mut TestAppContext) {
    let pg = window(cx, "theme-query-view", (1440., 560.));
    let w = pg.w;
    let base = base_of(&pg);
    std::fs::write(base.join("config"), "theme = rose-pine\n").expect("its config, rose-pine");
    let held = std::sync::Arc::new(Held::default());
    held.go();
    pg.view.update(cx, |v, _| v.theme_files.reader = held.reader("config"));
    readings_on_threads(cx, true);
    let idle = |cx: &mut TestAppContext| pg.view.read_with(cx, |v, _| !v.theme_files.reading());
    let y = |cx: &mut TestAppContext| pg.view.read_with(cx, |v, _| f32::from(v.palette_scroll.offset().y));
    let follow = "Follow the Synaps config";
    command(cx, &pg, "Change theme…");
    until_landed(cx, "the first reading", idle);
    settle(cx, w, 8);
    assert_eq!(list_chips(cx, &pg.view, follow), Some(chips("rose-pine")), "Follow's row, as read: rose-pine");
    press(cx, w, "escape");
    until_landed(cx, "Esc", idle);
    std::fs::write(base.join("config"), "theme = dracula\n").expect("its config, dracula");
    held.hold();
    command(cx, &pg, "Change theme…");
    type_in(cx, w, "r");
    let shown = rows(cx, &pg.view);
    assert_eq!(
        (shown.len(), shown.first().map(String::as_str), shown.last().map(String::as_str)),
        (12, Some("rose-pine"), Some(follow)),
        "`r`: {shown:?}"
    );
    assert_eq!(y(cx), 0., "the list at its top");
    press(cx, w, "up");
    assert_eq!(selected(cx, &pg.view).as_deref(), Some(follow), "↑: Follow, the last");
    assert!(y(cx) < 0., "the list scrolled down to it");
    held.go();
    until_landed(cx, "Follow, dracula", idle);
    settle(cx, w, 8);
    assert_eq!(
        (rows(cx, &pg.view).len(), selected(cx, &pg.view), chips_of(&raw_now(cx)), y(cx)),
        (11, Some("rose-pine".to_string()), chips("rose-pine"), 0.),
        "landed: Follow gone, rose-pine selected, previewed, in view"
    );
    press(cx, w, "escape");
    until_landed(cx, "Esc", idle);
    readings_on_threads(cx, false);
}
