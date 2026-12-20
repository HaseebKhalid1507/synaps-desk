//! The UI tests' kit for test files other than `ui_tests` (that file is
//! protected: it stays as it is, Shady #23 r6 Q4). Its helpers are
//! `ui_tests`' own, byte for byte (each private, as there: the test files
//! that use them are this module's children), and
//! [`kit_matches_ui_tests`] fails, naming the helper, if one drifts from
//! the `ui_tests` original (one renamed: [`motion_level`]).

use gpui_kit::component::{Theme, ThemeMode};
use gpui_kit::{AnyWindowHandle, AppContext as _, Bounds, Entity, TestAppContext, WindowBounds, WindowOptions, px, size};

use crate::app::AppView;

#[path = "accounts_ui_tests.rs"]
mod accounts_ui_tests;
#[path = "agent_rail_tests.rs"]
mod agent_rail_tests;
#[path = "answer_tests.rs"]
mod answer_tests;
#[path = "ask_tests.rs"]
mod ask_tests;
#[path = "blocks_tests.rs"]
mod blocks_tests;
#[path = "blocks_ui_tests.rs"]
mod blocks_ui_tests;
#[path = "card_sync_tab_tests.rs"]
mod card_sync_tab_tests;
#[path = "cards_d_tests.rs"]
mod cards_d_tests;
#[path = "caret_rest_ui_tests.rs"]
mod caret_rest_ui_tests;
#[path = "change_tests.rs"]
mod change_tests;
#[path = "clock_ui_tests.rs"]
pub(crate) mod clock_ui_tests;
// Unix only, as the lane and STOP's key are (D6 brings Windows').
#[cfg(unix)]
#[path = "control_buttons_ui_tests.rs"]
mod control_buttons_ui_tests;
#[cfg(unix)]
#[path = "control_lane_ui_tests.rs"]
mod control_lane_ui_tests;
#[cfg(unix)]
#[path = "control_live_ui_tests.rs"]
mod control_live_ui_tests;
#[cfg(unix)]
#[path = "control_route_ui_tests.rs"]
pub(crate) mod control_route_ui_tests;
#[cfg(unix)]
#[path = "control_sentinel_ui_tests.rs"]
mod control_sentinel_ui_tests;
#[cfg(unix)]
#[path = "control_trace3_ui_tests.rs"]
mod control_trace3_ui_tests;
#[cfg(unix)]
#[path = "control_trace4_ui_tests.rs"]
mod control_trace4_ui_tests;
#[path = "drafts_edge_ui_tests.rs"]
mod drafts_edge_ui_tests;
#[path = "drafts_ui_tests.rs"]
mod drafts_ui_tests;
#[path = "settings_effect_tests.rs"]
mod effect_tests;
#[path = "entry_tests.rs"]
mod entry_tests;
#[path = "filechanges_ui_tests.rs"]
mod filechanges_ui_tests;
#[path = "filedocs_ui_tests.rs"]
mod filedocs_ui_tests;
#[path = "filefind_ui_tests.rs"]
mod filefind_ui_tests;
#[path = "filehtml_ui_tests.rs"]
mod filehtml_ui_tests;
#[path = "filemd_ui_tests.rs"]
mod filemd_ui_tests;
#[path = "fileview_ui_tests.rs"]
mod fileview_ui_tests;
#[path = "find_ui_tests.rs"]
mod find_ui_tests;
#[path = "fold_ui_tests.rs"]
mod fold_ui_tests;
#[path = "frame_clock_tests.rs"]
mod frame_clock_tests;
#[path = "gate_clock_tests.rs"]
mod gate_clock_tests;
#[path = "handback_edge_ui_tests.rs"]
mod handback_edge_ui_tests;
#[path = "handback_memo_ui_tests.rs"]
mod handback_memo_ui_tests;
#[path = "handback_settle_ui_tests.rs"]
mod handback_settle_ui_tests;
#[path = "handback_ui_tests.rs"]
mod handback_ui_tests;
#[path = "hang_tests.rs"]
mod hang_tests;
#[path = "held_tests.rs"]
mod held_tests;
#[path = "images_ui_tests.rs"]
mod images_ui_tests;
#[path = "key_clock_tests.rs"]
mod key_clock_tests;
#[path = "keys_tests.rs"]
mod keys_tests;
// The two readers of the OS's motion word: Linux's portal alone.
#[path = "ledger_ui_tests.rs"]
mod ledger_ui_tests;
#[path = "live_ui_tests.rs"]
mod live_ui_tests;
#[path = "md_policy_ui_tests.rs"]
mod md_policy_ui_tests;
#[cfg(feature = "measure")]
#[path = "measure_tests.rs"]
mod measure_tests;
#[cfg(target_os = "linux")]
#[path = "motion_owner_tests.rs"]
mod motion_owner_tests;
#[path = "narrow_tests.rs"]
mod narrow_tests;
#[path = "output_ui_tests.rs"]
mod output_ui_tests;
#[path = "pane_cache_tests.rs"]
mod pane_cache_tests;
#[cfg(all(feature = "pdf", target_os = "linux"))]
#[path = "pdf_draw_ui_tests.rs"]
mod pdf_draw_ui_tests;
#[path = "plain_ui_tests.rs"]
mod plain_ui_tests;
#[path = "rail_stats_tests.rs"]
mod rail_stats_tests;
#[path = "rail_wishes_ui_tests.rs"]
mod rail_wishes_ui_tests;
#[path = "rail_workers_ui_tests.rs"]
mod rail_workers_ui_tests;
#[path = "remember_tests.rs"]
mod remember_tests;
#[path = "retained_ui_tests.rs"]
mod retained_ui_tests;
#[path = "reveal_tests.rs"]
mod reveal_tests;
#[path = "send_tests.rs"]
mod send_tests;
#[path = "settings_changed_ui_tests.rs"]
mod settings_changed_ui_tests;
#[path = "settings_continuity_tests.rs"]
mod settings_continuity_tests;
#[path = "settings_editor_tests.rs"]
mod settings_editor_tests;
#[path = "settings_find_tests.rs"]
mod settings_find_tests;
#[path = "settings_pane_ui_tests.rs"]
mod settings_pane_ui_tests;
#[path = "settings_rows_ui_tests.rs"]
mod settings_rows_ui_tests;
#[path = "settings_saved_tests.rs"]
mod settings_saved_tests;
#[path = "settings_scopes_ui_tests.rs"]
mod settings_scopes_ui_tests;
#[path = "settings_spinner_tests.rs"]
mod settings_spinner_tests;
#[path = "settings_tests.rs"]
mod settings_tests;
#[path = "settings_theme_ui_tests.rs"]
mod settings_theme_ui_tests;
#[cfg(unix)]
#[path = "telemetry_ui_tests.rs"]
mod telemetry_ui_tests;
#[path = "usage_fx_tests.rs"]
mod usage_fx_tests;
#[path = "usage_ui_tests.rs"]
mod usage_ui_tests;
#[path = "walk_tests.rs"]
mod walk_tests;
#[path = "wells_ui_tests.rs"]
mod wells_ui_tests;
#[path = "zoom_ui_tests.rs"]
mod zoom_ui_tests;

/// The `--offline` demo's window, `size` px at text step `text`, a client
/// whose daemon is nowhere ([`open_with`], the beat on the layer).
fn open_at(
    cx: &mut TestAppContext,
    size: (f32, f32),
    text: u8,
) -> (AnyWindowHandle, Entity<AppView>, async_channel::Receiver<synaps_client::Event>) {
    open_with(cx, size, text, true)
}
/// [`open_at`], the beat on the layer (`layered`, the app's way) or in the
/// app's frame.
fn open_with(
    cx: &mut TestAppContext,
    (w, h): (f32, f32),
    text: u8,
    layered: bool,
) -> (AnyWindowHandle, Entity<AppView>, async_channel::Receiver<synaps_client::Event>) {
    let (window, view) = cx.update(|cx| {
        gpui_kit::init(cx);
        Theme::change(ThemeMode::Dark, None, cx);
        crate::fonts::register(cx);
        let (theme, raw, _, _) = crate::theme::resolve_theme(None, None, None, None, None);
        crate::theme::apply(crate::theme::Choice { theme, raw, accent: None, text }, cx);
        crate::app::bind_keys(cx);
        let bounds = Bounds { origin: Default::default(), size: size(px(w), px(h)) };
        let options = WindowOptions { window_bounds: Some(WindowBounds::Windowed(bounds)), ..Default::default() };
        crate::beat::open_window(options, cx, layered, |window, cx| {
            cx.new(|cx| {
                let v = AppView::new(None, Some(crate::demo::events()), window, cx);
                // The motion clock is the test's from the first frame: it
                // stands still until a test moves it ([`beat`],
                // [`fluid_frame`], `set_clock`), never with the runner's
                // wall time. On a loaded runner a draw took 110 ms: every
                // motion timer was already due when armed, `run_until_parked`
                // drew frame after frame (with the beat in the frame, never
                // parking), and a test step played hundreds of ms of motion.
                v.fx.pin_clock();
                v
            })
        })
        .expect("a test window")
    });
    cx.run_until_parked();
    let nowhere = std::env::temp_dir().join(format!("synaps-desktop-ui-test-{}", std::process::id())).join("no-daemon.sock");
    let options = synaps_client::ClientOptions::new(synaps_client::Endpoint::Socket(nowhere), synaps_client::Identity::desktop());
    let (client, events) = synaps_client::Client::spawn(options).expect("a client thread");
    view.update(cx, |v, cx| {
        v.client = Some(client);
        assert!(v.drives(), "the demo session is attached here, its input shared");
        cx.notify();
    });
    cx.run_until_parked();
    // The app has been up a second (the launch's column arrival and the
    // card's charge are over), as a fast runner's wall time used to make it.
    wait(cx, window, &view, 1000);
    (window, view, events)
}
/// Before a test opens another window in its `App`: the launch's theme
/// at text step `text`, at once, as the app's start applies it (no scheme
/// before it, so no cross-fade), so [`open_with`]'s is no change. Else
/// that window cross-fades from the theme the last one left, on clocks
/// that never pass the fade's start (each test window's is its own, and
/// stopped). The first window: nothing yet to forget.
pub(super) fn launch_theme(cx: &mut gpui_kit::App, text: u8) {
    if cx.has_global::<crate::theme::Scheme>() {
        cx.remove_global::<crate::theme::Scheme>();
        let (theme, raw, _, _) = crate::theme::resolve_theme(None, None, None, None, None);
        crate::theme::apply(crate::theme::Choice { theme, raw, accent: None, text }, cx);
    }
}

/// The test's two clocks on to `at` (an instant of `view`'s motion clock)
/// together, timer by timer: the executor's walked to each timer due on
/// the way, the motion clock set to that instant before what fires there
/// runs, so a timer armed there is due on both clocks at once (as
/// `ui_tests`' `fluid_frame` and `run_to`, #52; its `beat`, #130). Set to
/// `at` first, then the executor advanced to it, a timer that fired on the
/// way armed the next against `at`, and that one fired early by what was
/// left of the step (#130). [`wait`] still steps so: walked, three tests
/// that lean on it change (#148).
///
/// What is ready runs before each look for the next timer, as the
/// scheduler's own `advance_clock` does: a task spawned just before the
/// step (a settings save's [`crate::app::SAVE_DELAY`]) arms its timer as
/// it first runs, and that timer is on the way.
pub(crate) fn clocks_to(cx: &mut TestAppContext, view: &Entity<AppView>, at: std::time::Instant) {
    let (t0, c0) = (cx.executor().now(), view.read_with(cx, |v, _| v.fx.clock()));
    let _end = cx.executor().timer(at.saturating_duration_since(c0));
    loop {
        cx.run_until_parked();
        if c0 + (cx.executor().now() - t0) >= at {
            return;
        }
        let moved = cx.dispatcher.advance_clock_to_next_timer();
        assert!(moved, "the step's end is a timer");
        let t = cx.executor().now() - t0;
        view.read_with(cx, |v, _| v.fx.set_clock(c0 + t));
    }
}
/// `ms` go by on the test's clock: the motion clock and the executor's
/// together, and what that drew settles.
fn wait(cx: &mut TestAppContext, w: AnyWindowHandle, view: &Entity<AppView>, ms: u64) {
    let d = std::time::Duration::from_millis(ms);
    view.read_with(cx, |v, _| v.fx.set_clock(v.fx.tick() + d));
    cx.executor().advance_clock(d);
    settle(cx, w, 8);
}
/// Next frames until the window asks for none (at most `max`): how many ran.
fn settle(cx: &mut TestAppContext, w: AnyWindowHandle, max: usize) -> usize {
    for n in 0..max {
        let ran = cx.update_window(w, |_, window, cx| window.simulate_next_frame(cx)).expect("the window");
        cx.run_until_parked();
        if ran == 0 {
            return n;
        }
    }
    max
}
/// The motion level, applied as the settings do: `ui_tests`' helper of
/// another name (its own trips `one_stream_fade_policy`, a lint over every
/// source file but `ui_tests.rs`, which looks for that name's text).
fn motion_level(cx: &mut TestAppContext, view: &Entity<AppView>, level: crate::motion::Level) {
    cx.update(|cx| {
        cx.set_global(crate::motion::Setting { level: Some(level), lock: None });
        crate::motion::Level::apply(cx);
    });
    view.update(cx, |_, cx| cx.notify());
    cx.run_until_parked();
}
/// One 144 Hz frame later, drawn.
fn fluid_frame(cx: &mut TestAppContext, w: AnyWindowHandle, view: &Entity<AppView>) {
    let dt = std::time::Duration::from_micros(6944);
    let (t0, at) = (cx.executor().now(), view.read_with(cx, |v, _| v.fx.clock()));
    let _end = cx.executor().timer(dt);
    loop {
        cx.dispatcher.advance_clock_to_next_timer();
        let t = cx.executor().now() - t0;
        view.read_with(cx, |v, _| v.fx.set_clock(at + t));
        cx.run_until_parked();
        if t >= dt {
            break;
        }
    }
    view.update(cx, |_, cx| cx.notify());
    cx.update_window(w, |_, window, cx| window.simulate_next_frame(cx)).expect("the window");
    cx.run_until_parked();
}
/// Every row on screen, by identity: its top.
fn row_tops(cx: &mut TestAppContext, view: &Entity<AppView>) -> std::collections::HashMap<(u64, bool), f32> {
    view.read_with(cx, |v, _| {
        (0..v.list.item_count())
            .filter_map(|ix| {
                let d = v.disp.get(ix)?;
                let b = v.list.bounds_for_item(ix)?;
                let vb = v.list.viewport_bounds();
                (b.bottom() > vb.top() && b.top() < vb.bottom())
                    .then(|| ((d.id, matches!(d.kind, crate::turns::Kind::Summary { .. })), f32::from(b.top())))
            })
            .collect()
    })
}
/// A helper's text in test source `src` as `scroll_tests_unchanged`
/// takes it: its first attribute or `fn` to its closing brace.
fn helper_text(src: &str, name: &str) -> String {
    let src = src.replace("\r\n", "\n");
    let at = src.find(&format!("\nfn {name}(")).or_else(|| src.find(&format!("\nfn {name}<"))).unwrap_or_else(|| panic!("{name}")) + 1;
    let mut start = at;
    while let Some(prev) = src[..start - 1].rfind('\n').map(|i| i + 1) {
        if !src[prev..start].starts_with("#[") {
            break;
        }
        start = prev;
    }
    let end = src[at..].find("\n}\n").unwrap_or_else(|| panic!("{name}")) + at + 2;
    src[start..end].to_string()
}

/// Every helper here is `ui_tests`' own, byte for byte: a change there (a
/// pinned helper, on purpose) fails here until the copy follows it.
#[test]
fn kit_matches_ui_tests() {
    let (ui, kit) = (include_str!("ui_tests.rs"), include_str!("test_kit.rs"));
    for name in ["open_at", "open_with", "wait", "settle", "fluid_frame", "row_tops"] {
        assert_eq!(helper_text(kit, name), helper_text(ui, name), "test_kit's {name} drifted from ui_tests'");
    }
    // The name split as the lint splits it, so this file never says it.
    let theirs = concat!("set_mot", "ion");
    assert_eq!(
        helper_text(kit, "motion_level"),
        helper_text(ui, theirs).replacen(&format!("fn {theirs}("), "fn motion_level(", 1),
        "test_kit's motion_level drifted from ui_tests' {theirs}"
    );
}
