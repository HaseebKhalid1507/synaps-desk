//! Stills of the Accounts band (take 4b, bricks + resets strip) and the
//! page's new top (Live now first), drawn as `usage_stills` (Anim A) and
//! #157's find stills draw theirs: GPUI's headless app with this
//! platform's text system and its headless GPU renderer, the `--offline`
//! demo, Usage open, the mock's logins (`accounts_fixtures`) landed as of
//! Fri 11:37 EST. The motion clock is pinned and moved a 144 Hz frame at
//! a time. Each still is the whole window as a PNG in `SYNAPS_STILLS`
//! (default `accounts-stills` in the temp dir); a `CROP` line says the
//! band's rectangle in it, cut as the mock's shots are cut.
//!
//! `cargo test -p synaps-desktop --features stills -- accounts_stills::`

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use gpui_kit::component::{Theme, ThemeMode};
use gpui_kit::{AnyWindowHandle, AppContext as _, Bounds, Entity, HeadlessAppContext, WindowBounds, WindowOptions, px, size};
use synaps_client::Event;

use crate::accounts::AccountKey;
use crate::accounts_fixtures::{self as fx, Broker, Canned, EST, Set};
use crate::app::AppView;
use crate::motion::Level;
use crate::tabs::Kind;
use crate::usage::Band;

const FRAME: Duration = Duration::from_micros(6944);
const MIN: u64 = 60_000;

struct Still {
    cx: HeadlessAppContext,
    w: AnyWindowHandle,
    view: Entity<AppView>,
    pane: f32,
    win: f32,
}

fn app(theme: &str) -> HeadlessAppContext {
    let text = gpui_kit::platform::current_platform(true).text_system();
    let mut cx = HeadlessAppContext::with_platform(text, Arc::new(crate::glyph::Sprites), gpui_kit::platform::current_headless_renderer);
    cx.update(|cx| {
        gpui_kit::init(cx);
        Theme::change(ThemeMode::Dark, None, cx);
        crate::fonts::register(cx);
        let raw = crate::theme::builtin(theme).expect("a built-in theme").1;
        let text = crate::theme::Panels::default().text_size;
        crate::theme::apply(crate::theme::Choice { theme: theme.into(), raw, accent: None, text }, cx);
        crate::app::bind_keys(cx);
    });
    cx
}

fn level(s: &mut Still, l: Level) {
    s.cx.update(|cx| {
        cx.set_global(crate::motion::Setting { level: Some(l), lock: None });
        crate::motion::Level::apply(cx);
    });
    s.view.update(&mut s.cx, |_, cx| cx.notify());
    s.cx.run_until_parked();
}

fn settle(cx: &mut HeadlessAppContext, w: AnyWindowHandle, max: usize) {
    for _ in 0..max {
        let ran = cx.update_window(w, |_, window, cx| window.simulate_next_frame(cx)).expect("the window");
        cx.run_until_parked();
        if ran == 0 {
            return;
        }
    }
}

fn frames(s: &mut Still, ms: u64) {
    let n = (u128::from(ms) * 1_000_000 / FRAME.as_nanos()).max(1);
    for _ in 0..n {
        let view = s.view.clone();
        s.cx.update(|cx| {
            let v = view.read(cx);
            v.fx.set_clock(v.fx.clock() + FRAME);
        });
        s.cx.advance_clock(FRAME);
        s.cx.run_until_parked();
        s.cx.update_window(s.w, |_, window, cx| window.simulate_next_frame(cx)).expect("the window");
        s.cx.run_until_parked();
    }
}

fn clock(s: &mut Still) -> std::time::Instant {
    let view = s.view.clone();
    s.cx.update(|cx| view.read(cx).fx.clock())
}

fn window(cx: &mut HeadlessAppContext, win: f32, tall: f32) -> (AnyWindowHandle, Entity<AppView>) {
    let (window, view) = cx.update(|cx| {
        cx.set_global(crate::motion::Setting { level: Some(Level::Off), lock: None });
        crate::motion::Level::apply(cx);
        let bounds = Bounds { origin: Default::default(), size: size(px(win), px(tall)) };
        let options = WindowOptions { window_bounds: Some(WindowBounds::Windowed(bounds)), ..Default::default() };
        crate::beat::open_window(options, cx, true, |window, cx| {
            cx.new(|cx| {
                let v = AppView::new(None, Some(crate::demo::events()), window, cx);
                v.fx.pin_clock();
                v
            })
        })
        .expect("a window")
    });
    cx.run_until_parked();
    settle(cx, window, 8);
    view.update(cx, |v, _| v.client = None);
    view.update(cx, |v, cx| v.open_view(Kind::Usage, cx));
    cx.run_until_parked();
    settle(cx, window, 8);
    (window, view)
}

/// Usage `pane` px wide in a window `tall`, in `theme`, the sessions at
/// rest (no Live glyph beats), at `l` and at rest.
fn open(theme: &str, pane: f32, tall: f32, l: Level) -> Still {
    let mut cx = app(theme);
    let mut win = pane + 280.;
    for _ in 0..4 {
        let (w, view) = window(&mut cx, win, tall);
        let got = cx.update(|cx| view.read(cx).view_width[crate::views::pane_slot(Kind::Usage)]);
        if (got - pane).abs() < 0.5 {
            let mut s = Still { cx, w, view, pane, win };
            s.view.update(&mut s.cx, |v, cx| {
                v.model.sessions.clear();
                v.model.view_dirty = true;
                v.views_changed(cx);
            });
            level(&mut s, l);
            frames(&mut s, 600);
            return s;
        }
        cx.update_window(w, |_, window, _| window.remove_window()).expect("the window");
        cx.run_until_parked();
        win += pane - got;
    }
    panic!("Usage's pane at {pane} px");
}

/// The mock's logins `set` landed as of `step` ms after 11:37 (`reads`:
/// later reads' worth used), and drawn.
fn accounts(s: &mut Still, set: Set, broker: Broker, step: u64, reads: u32) {
    s.view.update(&mut s.cx, |v, cx| {
        v.accounts_poll = None;
        v.accounts.zone = EST;
        v.accounts.source = Some(Arc::new(Canned { set, broker, reads }));
        v.accounts.read_at = None;
        v.accounts.asking = true;
        v.apply_batch(vec![Event::AuthState { report: Box::new(fx::report_at(set, step)), rejected: 0 }], cx);
    });
    s.cx.run_until_parked();
    settle(&mut s.cx, s.w, 8);
}

fn shot(s: &mut Still, name: &str, crop: Option<Band>) -> PathBuf {
    let dir = std::env::var_os("SYNAPS_STILLS").map_or_else(|| std::env::temp_dir().join("accounts-stills"), PathBuf::from);
    std::fs::create_dir_all(&dir).expect("the stills' directory");
    let path = dir.join(format!("{name}.png"));
    let img = s.cx.capture_screenshot(s.w).expect("a still");
    let k = img.width() as f32 / s.win;
    match crop.and_then(|b| s.cx.update(|cx| s.view.read(cx).fx.usage.band_bounds(b))) {
        Some(b) => {
            let (top, bottom) = (f32::from(b.top()).max(0.), f32::from(b.bottom()));
            eprintln!(
                "CROP {name} {} {} {} {}",
                ((s.win - s.pane) * k).round(),
                (top * k).round(),
                (s.pane * k).round(),
                ((bottom - top) * k).round()
            );
        }
        None => eprintln!("CROP {name} {} 0 {} {}", ((s.win - s.pane) * k).round(), (s.pane * k).round(), img.height()),
    }
    eprintln!("STILL {} {}x{} pane {}", path.display(), img.width(), img.height(), s.pane);
    img.save(&path).expect("the still written");
    path
}

fn at(s: &mut Still, t0: std::time::Instant, ms: u64, name: &str) {
    let now = clock(s).saturating_duration_since(t0).as_millis() as u64;
    if ms > now {
        frames(s, ms - now);
    }
    shot(s, name, Some(Band::Accounts));
}

fn rest(s: &mut Still) {
    frames(s, 1500);
}

fn key(p: &str, l: &str) -> AccountKey {
    AccountKey { provider: p.into(), label: l.into() }
}

fn lit(s: &mut Still, k: Option<AccountKey>) {
    s.view.update(&mut s.cx, |v, cx| {
        v.accounts.lit = k;
        v.views_changed(cx);
    });
    s.cx.run_until_parked();
    settle(&mut s.cx, s.w, 8);
}

/// Accounts folded by hand (`shut`) or opened.
fn fold(s: &mut Still, shut: bool) {
    let narrow = s.pane < crate::usage::Folds::NARROW;
    s.view.update(&mut s.cx, |v, cx| {
        if v.panels.usage_folds.shut(Band::Accounts, narrow) != shut {
            v.usage_fold(Band::Accounts, narrow, false, cx);
        }
    });
    s.cx.run_until_parked();
}

/// The band as it lands: the whole set, at rest, `name`.
fn still(theme: &str, pane: f32, tall: f32, set: Set, broker: Broker, step: u64, name: &str) {
    let mut s = open(theme, pane, tall, Level::Off);
    accounts(&mut s, set, broker, step, 0);
    rest(&mut s);
    shot(&mut s, name, Some(Band::Accounts));
}

#[test]
fn accounts_stills() {
    // The states, the widths, the themes (as the mock's shots 55..91).
    let tall = 3000.;
    still("default", 1640., tall, Set::Every, Broker::Up, 0, "55-wide-1640-4b-strip-every-state");
    still("default", 1100., tall, Set::Every, Broker::Up, 0, "57-mid-1100-4b-strip-every-state");
    still("default", 760., tall, Set::Every, Broker::Up, 0, "60-narrow-760-4b-strip-arrives-folded-every-state");
    still("default", 1640., tall, Set::Avante, Broker::Up, 0, "63-wide-1640-4b-strip-avante");
    still("default", 760., tall, Set::Avante, Broker::Up, 0, "65-narrow-760-4b-strip-avante");
    for theme in ["ocean", "night-city", "paper"] {
        still(theme, 1640., tall, Set::Every, Broker::Up, 0, &format!("6x-wide-1640-4b-strip-{theme}"));
    }
    for theme in ["ocean", "night-city"] {
        still(theme, 760., tall, Set::Every, Broker::Up, 0, &format!("7x-narrow-760-4b-strip-{theme}"));
        still(theme, 1640., tall, Set::Avante, Broker::Up, 0, &format!("7x-wide-1640-4b-strip-avante-{theme}"));
    }
    still("default", 1640., tall, Set::Every, Broker::Down, 0, "82-wide-1640-4b-strip-broker-down");
    still("default", 1640., tall, Set::Every, Broker::Up, 73 * MIN, "86-wide-1640-4b-strip-reset-due-not-read");
    still("default", 1640., tall, Set::Every, Broker::Up, 4 * 3_600_000, "88-wide-1640-4b-strip-plus-4h");
    still("default", 1100., tall, Set::Every, Broker::Up, 8 * 3_600_000, "89-mid-1100-4b-strip-plus-8h-resets-close-together");

    // Opened by hand at 760, OPEN ALL at 1640, folded by hand at 1640.
    let mut s = open("default", 760., tall, Level::Off);
    accounts(&mut s, Set::Every, Broker::Up, 0, 0);
    fold(&mut s, false);
    rest(&mut s);
    shot(&mut s, "59-narrow-760-4b-strip-every-state", Some(Band::Accounts));
    fold(&mut s, true);
    rest(&mut s);
    lit(&mut s, Some(key("anthropic", "work")));
    shot(&mut s, "91-narrow-760-4b-strip-folded-pointing-at-work", Some(Band::Accounts));
    drop(s);
    let mut s = open("default", 1640., tall, Level::Off);
    accounts(&mut s, Set::Every, Broker::Up, 0, 0);
    rest(&mut s);
    lit(&mut s, Some(key("anthropic", "inference2")));
    shot(&mut s, "90-wide-1640-4b-strip-pointing-at-inference2", Some(Band::Accounts));
    lit(&mut s, None);
    s.view.update(&mut s.cx, |v, cx| {
        v.accounts.all = true;
        v.views_changed(cx);
    });
    rest(&mut s);
    shot(&mut s, "80-wide-1640-4b-strip-open-all", Some(Band::Accounts));
    s.view.update(&mut s.cx, |v, cx| {
        v.accounts.all = false;
        v.views_changed(cx);
    });
    fold(&mut s, true);
    rest(&mut s);
    shot(&mut s, "61-wide-1640-4b-strip-band-folded-every-state", Some(Band::Accounts));
    drop(s);

    // Haseeb: every window says when it resets in its own row; the active
    // login (anthropic default, every pick's), healthy: in full (avante's
    // three logins), as its line (eight), and the band folded at 760.
    still("default", 1640., tall, Set::Avante, Broker::Up, 0, "100-wide-1640-active-login-resets-in-full");
    still("default", 1640., tall, Set::Every, Broker::Up, 0, "101-wide-1640-active-login-resets-in-its-line");
    still("default", 760., tall, Set::Every, Broker::Up, 0, "102-narrow-760-active-login-resets-band-folded");

    // Shady #163, round 2: a window's words in its column with every login
    // opened, at a narrow centre (480), a split's pane (320) and 1100 (four
    // windows: three across); and the clock's labels clear of NOW at 480
    // at 12:20.
    for (pane, name) in [
        (480., "105-narrow-480-open-all-words-in-their-column"),
        (320., "106-split-320-open-all-words-in-their-column"),
        (1100., "107-mid-1100-open-all-four-windows"),
    ] {
        let mut s = open("default", pane, tall, Level::Off);
        accounts(&mut s, Set::Every, Broker::Up, 0, 0);
        fold(&mut s, false);
        s.view.update(&mut s.cx, |v, cx| {
            v.accounts.all = true;
            v.views_changed(cx);
        });
        rest(&mut s);
        shot(&mut s, name, Some(Band::Accounts));
    }
    still("default", 480., tall, Set::Every, Broker::Up, 43 * MIN, "108-narrow-480-1220-the-clocks-labels-clear-now");

    // Haseeb: Live now heads the page. The top of the page as it opens,
    // 1920 × 1080 (as the Ledger mock's), and at 760.
    for (pane, name) in [(1640., "103-top-of-the-page-live-first-1640"), (760., "104-top-of-the-page-live-first-760")] {
        let mut s = open("default", pane, 1080., Level::Off);
        accounts(&mut s, Set::Every, Broker::Up, 0, 0);
        rest(&mut s);
        shot(&mut s, name, None);
    }

    // The effects at Full (93..99): the arrival, a read, a reset, printed.
    let mut s = open("default", 1640., tall, Level::Full);
    accounts(&mut s, Set::Every, Broker::Up, 0, 0);
    rest(&mut s);
    let b = s.view.update(&mut s.cx, |v, cx| {
        let b = v.usage.board.take();
        v.views_changed(cx);
        b
    });
    s.cx.run_until_parked();
    frames(&mut s, 300);
    let t0 = clock(&mut s);
    s.view.update(&mut s.cx, |v, cx| {
        v.usage.loading = false;
        v.set_usage_board(b.expect("a board"), cx);
    });
    s.cx.run_until_parked();
    // The mock's times are the band's own: from its sweep's start, after
    // the bands over it (Live now, Budget).
    frames(&mut s, 1);
    let band = s.cx.update(|cx| s.view.read(cx).fx.usage.sweep_start(Band::Accounts)).expect("the band swept");
    eprintln!("SWEEP accounts begins {} ms after the arrival", band.saturating_duration_since(t0).as_millis());
    for ms in [80, 180, 300, 480] {
        at(&mut s, band, ms, &format!("93-arrival-4b-strip-{ms}ms"));
    }
    rest(&mut s);
    // READING: the comet over the page while the store is read.
    s.view.update(&mut s.cx, |v, cx| {
        v.usage.loading = true;
        v.views_changed(cx);
    });
    s.cx.run_until_parked();
    frames(&mut s, 300);
    shot(&mut s, "84-wide-1640-4b-strip-reading", Some(Band::Accounts));
    s.view.update(&mut s.cx, |v, cx| {
        v.usage.loading = false;
        v.views_changed(cx);
    });
    rest(&mut s);
    // A read lands five minutes on, more used.
    let t0 = clock(&mut s);
    accounts(&mut s, Set::Every, Broker::Up, 5 * MIN, 1);
    for ms in [0, 120, 400] {
        at(&mut s, t0, ms, &format!("95-a-read-lands-4b-strip-{ms}ms"));
    }
    rest(&mut s);
    // codex's 5h window resets (at 12:49): the read after it.
    accounts(&mut s, Set::Every, Broker::Up, 70 * MIN, 1);
    rest(&mut s);
    let t0 = clock(&mut s);
    accounts(&mut s, Set::Every, Broker::Up, 75 * MIN, 1);
    for ms in [40, 160, 320] {
        at(&mut s, t0, ms, &format!("97-a-window-resets-4b-strip-{ms}ms"));
    }
    rest(&mut s);
    // The band folded, then opened: printed.
    fold(&mut s, true);
    rest(&mut s);
    let t0 = clock(&mut s);
    fold(&mut s, false);
    for ms in [80, 180, 300] {
        at(&mut s, t0, ms, &format!("99-the-band-opens-printed-4b-strip-{ms}ms"));
    }
}
