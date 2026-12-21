//! Synaps Desktop (GPUI spike): a thin client for the Synaps daemon.
//!
//! ```text
//! synaps-desktop [--profile P | --socket PATH | --offline] [--session ID] [--theme NAME] [--accent #RRGGBB] [--palette goto|commands] [--size WxH] [--telemetry-socket PATH] [--control-socket PATH] [--dash URL|FILE] [--motion full|reduced|off]
//! synaps-desktop --bench [--profile P --prompt TEXT] [--refresh-hz HZ]
//! synaps-desktop --bench-tabs [--bench-history FILE] [--refresh-hz HZ]
//! synaps-desktop --bench-motion [--refresh-hz HZ]
//! synaps-desktop --bench-first-frame
//! synaps-desktop --agent-surface FILE [--theme NAME] [--accent #RRGGBB] [--size WxH] [--motion full|reduced|off]
//! synaps-desktop --b5-desk [--state DIR]
//! ```
//! `--bench` connects to a daemon only when `--profile` or `--socket` is
//! given (never the default daemon), runs the synthetic scenarios, prints
//! JSON and exits (watchdog: 30 s). `--offline` shows the synthetic
//! transport's sessions ([`demo`]). The theme (one of the Synaps TUI's):
//! `--theme`, else `$SYNAPS_THEME`, else the settings file Settings' Theme row
//! writes ([`theme::settings_path`]), else `theme =` in the Synaps config,
//! else nord. The accent override: `--accent`, else
//! `$SYNAPS_DESKTOP_ACCENT`, else the settings file, else none. The same
//! file keeps which side panels are folded (Ctrl+B, Ctrl+Alt+B), the
//! text size (Ctrl+= / Ctrl+- / Ctrl+0) and the open tabs (per daemon);
//! `--bench` reads none of them.
//! `--size`: the window's size in logical pixels (screenshots).
//! `--telemetry-socket PATH`: the daemon's synaps-dash socket where it is
//! not in this machine's run dir, a forward (also `$SYNAPS_TELEMETRY_SOCKET`:
//! `scripts/synaps-desktop-remote` sets it) ([`telemetry`]).
//! `--control-socket PATH`: app control's relay where it is not in this
//! machine's run dir, a forward (also `$SYNAPS_DESK_CONTROL_SOCKET`), dialed
//! only while a window lets any caller control it ([`control_lane`]).
//! Motion ([`motion`]): `$SYNAPS_NO_BOOT_FX` set turns it off, else
//! `--motion` for this run, else the settings file, else the OS's.
//! The spinner style ([`spinner`]): `$SYNAPS_DESK_SPINNER` for this run,
//! else the settings file's `spinner`, else Lock.
//! `--b5-desk` (first): the B5 eval's desk on stdin and stdout, no window
//! ([`b5_desk`]).
//! With the `pdf` feature (Linux; off by default, P3a): `--pdf-helper`
//! (first of all) is the PDF helper, re-executed by its parent
//! (`pdf_host`); `--pdf-survival FILE...` runs documents through it,
//! headless (`pdf_survival`).

// serde_json's `json!` in the synthetic transport and its tests nests deep.
#![recursion_limit = "256"]
// The view-level split tests (`split_tests`) need a unix socket, so they only
// build on unix. Test-only helpers whose one caller is there are dead code in
// a Windows test build, and `-D warnings` failed CI on windows-latest for
// each new one (#32 `enter`, #36 `parked`, #47 `thumbs`). Linux clippy, where
// every test module builds, stays the authority on dead code.
#![cfg_attr(all(test, not(unix)), allow(dead_code))]
// The lane compiled out (`lane-less`, app-control D2's 6b): what only it
// reached is never called in that build.
#![cfg_attr(feature = "lane-less", allow(dead_code))]

// The test binary's global allocator: synaps-client's counting one
// (#102's, one copy of it), whose accounts the kit-input gates read
// (settings-overhaul PLAN §3.4, `settings_editor_tests.rs`).
mod accounts;
#[cfg(test)]
mod accounts_fixtures;
mod accounts_model;
#[cfg(all(test, feature = "stills"))]
mod accounts_stills;
mod accounts_view;
mod agent_rail;
mod agent_rail_view;
mod agent_surface;
mod answer;
mod app;
mod ask;
mod ask_keys;
mod authorize;
mod b5_desk;
mod beat;
mod bench;
mod blockfiles;
mod blocks;
mod board;
mod broker_source;
mod budget;
mod buttons;
mod cards;
mod changes;
mod chart;
mod choice;
mod chrome;
mod clock;
#[cfg(all(test, feature = "stills"))]
mod clock_stills;
mod clock_view;
mod commands;
mod contents;
mod control;
#[cfg(test)]
mod control_alloc_tests;
#[cfg(any(test, all(feature = "control-budget", unix)))]
mod control_budget;
mod control_lane;
#[cfg(all(test, target_os = "linux"))]
mod control_pump_tests;
mod control_route;
#[cfg(feature = "control-smoke")]
mod control_smoke;
mod control_state;
mod control_ui;
mod cut;
mod dash;
mod deliver;
mod demo;
mod desires;
mod detail;
mod diag;
mod dial;
mod diff;
mod dnd;
mod draft_view;
mod drafts;
mod events;
mod favourites;
#[cfg(all(test, feature = "stills"))]
mod file_stills;
mod filechanges;
mod filehtml;
mod filelinks;
mod filemd;
mod files;
mod filetext;
mod fileview;
mod find;
#[cfg(all(test, feature = "stills"))]
mod find_stills;
mod find_view;
mod fit;
mod fonts;
mod forms;
#[cfg(test)]
mod forms_tests;
mod glyph;
mod handback;
mod handback_view;
#[cfg(test)]
#[path = "../../synaps-client/tests/heap/mod.rs"]
mod heap;
mod html_md;
mod html_tree;
mod images;
mod layout;
mod lease;
mod live;
mod lock;
mod mark;
mod md_prepass;
mod md_tree;
#[cfg(all(test, feature = "measure"))]
mod measure;
mod mem;
mod menu;
mod meter;
mod model;
mod model_list;
mod motion;
#[cfg(target_os = "linux")]
mod motion_portal;
mod named;
mod notify;
mod opener;
mod openfiles;
mod oplog;
mod overlay;
mod pace;
mod palette;
mod palettes;
mod pane;
mod reaim;
// The PDF helper and its parent (file-viewer p3-pdf-spike.md, P3a): built
// only with the `pdf` feature, Linux only, until every applicable gate
// (G1–G7) passes.
#[cfg(all(feature = "pdf", target_os = "linux"))]
mod pdf_alloc;
// P3b-1c-2: a PDF tab's pages drawn, and their input.
#[cfg(all(feature = "pdf", target_os = "linux"))]
mod pdf_draw;
// P3b-1c-3b: the parent's CJK faces, passed at spawn.
#[cfg(all(feature = "pdf", target_os = "linux"))]
mod pdf_fonts;
#[cfg(all(feature = "pdf", target_os = "linux"))]
mod pdf_helper;
#[cfg(all(feature = "pdf", target_os = "linux"))]
mod pdf_host;
#[cfg(all(feature = "pdf", target_os = "linux"))]
mod pdf_jobs;
#[cfg(all(feature = "pdf", target_os = "linux"))]
mod pdf_proto;
#[cfg(all(feature = "pdf", target_os = "linux"))]
mod pdf_sandbox;
#[cfg(all(feature = "pdf", target_os = "linux"))]
mod pdf_survival;
#[cfg(all(test, feature = "pdf", target_os = "linux"))]
mod pdf_test_roles;
// P3b: the viewer's pages, as numbers.
#[cfg(all(feature = "pdf", target_os = "linux"))]
mod pdf_view;
#[cfg(all(feature = "pdf", target_os = "linux"))]
mod pdf_window;
mod phosphor;
mod plain;
mod presence;
mod presentation;
mod rail;
mod rail_stats;
mod rail_wishes;
mod rail_workers;
#[cfg(all(test, feature = "stills"))]
mod rail_workers_stills;
mod readbook;
mod recall;
#[cfg(test)]
mod receipt_tests;
mod render_policy;
mod rev_budget;
mod revisions;
mod scroll;
mod scrollbar;
mod settings;
mod settings_changed;
mod settings_controls;
mod settings_editor;
mod settings_effect;
mod settings_find;
mod settings_rows;
mod settings_saved;
mod settings_value;
mod settings_view;
mod shell;
mod spinner;
mod split;
#[cfg(all(test, unix))]
mod split_motion_tests;
#[cfg(all(test, unix))]
mod split_tests;
mod stats;
mod sticky;
#[cfg(test)]
mod style_tests;
mod subagents;
mod tabs;
mod tabstrip;
mod telemetry;
#[cfg(test)]
mod test_exe;
#[cfg(test)]
mod test_kit;
#[cfg(all(test, unix))]
mod test_waits;
mod theme;
mod times;
mod trace;
mod tray;
mod turns;
#[cfg(test)]
mod ui_tests;
#[cfg(all(test, feature = "stills"))]
mod upgrade_stills;
mod usage;
mod usage_fx;
mod usage_live;
mod usage_live_view;
mod usage_view;
mod viewcache;
mod views;
mod waiting;
#[cfg(test)]
mod wakes;
mod walk;
mod warm;
mod watch;
mod wirefiles;
mod work;
mod wtabs;
mod zoom;
#[cfg(all(test, feature = "stills"))]
mod zoom_stills;

use std::path::PathBuf;
use std::time::{Duration, Instant};

use gpui_kit::component::{Theme, ThemeMode};
use gpui_kit::*;
use synaps_client::{Client, ClientOptions, Endpoint, Identity};

fn main() {
    // The PDF helper, before anything else: no thread, no runtime, no
    // settings, no logging (p3-pdf-spike.md §3.3). Exactly one argument.
    #[cfg(all(feature = "pdf", target_os = "linux"))]
    if std::env::args_os().len() == 2 && std::env::args_os().nth(1).is_some_and(|a| a == "--pdf-helper") {
        std::process::exit(pdf_helper::main());
    }
    // PDFs through the real re-executed desk, headless (`scripts/pdf-survival.py`).
    #[cfg(all(feature = "pdf", target_os = "linux"))]
    if std::env::args().nth(1).as_deref() == Some("--pdf-survival") {
        std::process::exit(pdf_survival::main(std::env::args().skip(2)));
    }
    // The cost of `rev`'s layout signature in this build (app-control D2's
    // 8b), on the headless platform: no Any, no lane; it measures and exits.
    if std::env::args().nth(1).as_deref() == Some("--bench-rev") {
        std::process::exit(rev_budget::main(std::env::args().skip(2)));
    }
    // App control's turn budget (D2's 8a), on the headless platform: the
    // `control-budget` feature's alone, never a shipped build's.
    #[cfg(all(feature = "control-budget", unix))]
    if std::env::args().nth(1).as_deref() == Some("--control-budget") {
        std::process::exit(control_budget::main(std::env::args().skip(2)));
    }
    if std::env::args().nth(1).as_deref() == Some("--b5-desk") {
        std::process::exit(b5_desk::main(std::env::args().skip(2)));
    }
    // The desk's Markdown entry, headless (`scripts/md-survival.py`).
    if std::env::args().nth(1).as_deref() == Some("--md-survival") {
        std::process::exit(render_policy::survival_main(std::env::args().skip(2)));
    }
    // The HTML reader's counting tree, headless (`scripts/html-survival.py`).
    if std::env::args().nth(1).as_deref() == Some("--html-survival") {
        std::process::exit(html_tree::survival_main(std::env::args().skip(2)));
    }
    // Markdown safe mode: a marker left by a parser panic makes Markdown
    // plain text; the hook leaves one (file-viewer DESIGN §7.2).
    render_policy::safe::init(render_policy::safe::default_dir());
    let t_main = Instant::now();
    diag::init(t_main);
    let exec_to_main_ms = mem::process_age_ms();
    let mut profile: Option<String> = None;
    let mut socket: Option<PathBuf> = None;
    let mut offline = false;
    let mut surface_file = None;
    let mut bench = false;
    let mut diag_mode = false;
    let mut bench_tabs = false;
    let mut bench_motion = false;
    let mut bench_panels = false;
    let mut bench_first_frame = false;
    let mut history_file: Option<PathBuf> = None;
    let mut prompt: Option<String> = None;
    let mut refresh_hz: Option<f64> = None;
    let mut accent: Option<String> = None;
    let mut theme_flag: Option<String> = None;
    let mut start_session: Option<String> = None;
    let mut open_palette = None;
    let mut window_size: Option<(f32, f32)> = None;
    let mut dash_flag: Option<String> = None;
    let mut telemetry_flag: Option<String> = None;
    let mut control_flag: Option<String> = None;
    let mut motion_flag: Option<String> = None;
    let mut args = std::env::args().skip(1);
    // A flag's value; another flag in its place is a usage error, not the value.
    let value = |args: &mut std::iter::Skip<std::env::Args>, flag: &str| match args.next() {
        Some(v) if !v.starts_with("--") => v,
        _ => {
            eprintln!("{flag} needs a value");
            std::process::exit(2);
        }
    };
    while let Some(a) = args.next() {
        match a.as_str() {
            "--profile" => profile = Some(value(&mut args, "--profile")),
            "--socket" => socket = Some(PathBuf::from(value(&mut args, "--socket"))),
            "--offline" => offline = true,
            "--agent-surface" => surface_file = Some(value(&mut args, "--agent-surface")),
            "--bench" => bench = true,
            "--diag" => {
                bench = true;
                diag_mode = true;
            }
            "--bench-tabs" => {
                bench = true;
                bench_tabs = true;
            }
            "--bench-motion" => {
                bench = true;
                bench_motion = true;
            }
            "--bench-panels" => {
                bench = true;
                bench_panels = true;
            }
            "--bench-first-frame" => {
                bench = true;
                bench_first_frame = true;
            }
            "--bench-history" => history_file = Some(PathBuf::from(value(&mut args, "--bench-history"))),
            "--prompt" => prompt = Some(value(&mut args, "--prompt")),
            "--refresh-hz" => refresh_hz = value(&mut args, "--refresh-hz").parse().ok(),
            "--accent" => accent = Some(value(&mut args, "--accent")),
            "--theme" => theme_flag = Some(value(&mut args, "--theme")),
            "--motion" => motion_flag = Some(value(&mut args, "--motion")),
            "--session" => start_session = Some(value(&mut args, "--session")),
            "--palette" => {
                open_palette = Some(match value(&mut args, "--palette").as_str() {
                    "goto" => palette::Mode::GoTo,
                    "commands" => palette::Mode::Commands,
                    v => {
                        eprintln!("--palette takes goto or commands: {v}");
                        std::process::exit(2);
                    }
                })
            }
            "--dash" => {
                let v = value(&mut args, "--dash");
                // A token on a command line is readable by every local user.
                if dash::flag_has_token(&v) {
                    eprintln!("{}", dash::FLAG_TOKEN);
                    std::process::exit(2);
                }
                dash_flag = Some(v);
            }
            // The daemon's synaps-dash socket, forwarded (`telemetry::candidate`).
            "--telemetry-socket" => telemetry_flag = Some(value(&mut args, "--telemetry-socket")),
            // App control's relay, forwarded (`synaps_client::control::candidate`).
            "--control-socket" => control_flag = Some(value(&mut args, "--control-socket")),
            "--size" => {
                let v = value(&mut args, "--size");
                let parsed = v.split_once('x').and_then(|(w, h)| Some((w.parse::<f32>().ok()?, h.parse::<f32>().ok()?)));
                match parsed.filter(|&(w, h)| (640.0..=8192.0).contains(&w) && (420.0..=8192.0).contains(&h)) {
                    Some(s) => window_size = Some(s),
                    None => {
                        eprintln!("--size takes WxH, at least 640x420: {v}");
                        std::process::exit(2);
                    }
                }
            }
            "-h" | "--help" => {
                let names: Vec<&str> = palettes::THEMES.iter().map(|t| t.0).collect();
                println!(
                    "synaps-desktop [--profile P | --socket PATH | --offline] [--session ID] [--theme NAME] [--accent #RRGGBB] [--palette goto|commands] [--size WxH] [--telemetry-socket PATH] [--control-socket PATH] [--dash URL|FILE] [--motion full|reduced|off] [--bench [--prompt TEXT] [--refresh-hz HZ] | --bench-tabs [--bench-history FILE] | --bench-motion | --bench-panels | --bench-first-frame]\n\
                     theme: --theme, else ${}, else the app's settings file ({}), else `theme =` in the Synaps config, else {}\n\
                     themes: {}\n\
                     accent (overrides the theme's \"you\" and focus colours): --accent, else ${}, else the settings file, else none",
                    theme::ENV_THEME,
                    theme::settings_path().map(|p| p.display().to_string()).unwrap_or_else(|| "none".into()),
                    theme::DEFAULT_THEME,
                    names.join(" "),
                    theme::ENV_ACCENT,
                );
                return;
            }
            other => {
                eprintln!("unknown argument {other}");
                std::process::exit(2);
            }
        }
    }
    if bench {
        gpui_kit::profiler::set_trace_enabled(true);
    }
    let settings = theme::settings_path();
    let env_accent = std::env::var(theme::ENV_ACCENT).ok();
    let saved_accent = settings.as_deref().and_then(theme::load_accent);
    // A bench measures the default layout, whatever was folded last.
    let panels = if bench { theme::Panels::default() } else { settings.as_deref().map(theme::load_panels).unwrap_or_default() };
    let (accent, accent_source, mut warnings) = theme::resolve_accent(accent.as_deref(), env_accent.as_deref(), saved_accent.as_deref());
    // The theme: the Synaps config this profile reads, as the TUI does.
    let base = synaps_client::discovery::base_dir();
    let profile_name = profile.clone().or_else(|| std::env::var("SYNAPS_PROFILE").ok());
    let env_theme = std::env::var(theme::ENV_THEME).ok();
    let saved_theme = settings.as_deref().and_then(theme::load_theme);
    let looks = theme::launch(theme_flag.as_deref(), env_theme.as_deref(), saved_theme.as_deref(), &base, profile_name.as_deref());
    warnings.extend(looks.warnings.iter().cloned());
    // Motion: the TUI's switch, the flag, the saved choice; a bench reads
    // no saved setting (it measures the default).
    let saved_motion = if bench { None } else { settings.as_deref().and_then(|p| theme::load_str(p, "motion")) };
    let no_boot_fx = std::env::var(motion::ENV_NO_BOOT_FX).ok();
    let (motion_setting, motion_warning) = motion::Setting::resolve(motion_flag.as_deref(), no_boot_fx.as_deref(), saved_motion.as_deref());
    warnings.extend(motion_warning);
    // The spinner style: `SYNAPS_DESK_SPINNER` for a run, else the saved
    // choice, else Phosphor (the default). The UI thread's, set before
    // the app runs on it; a bench measures the default unless the run says.
    let saved_spinner = if bench { None } else { settings.as_deref().and_then(|p| theme::load_str(p, spinner::SETTING)) };
    let spinner_env = std::env::var(spinner::ENV).ok();
    let (style, spinner_warnings) = spinner::SpinnerStyle::resolve(spinner_env.as_deref(), saved_spinner.as_deref());
    spinner::set_style(style);
    // The run's own (Settings shows it read-only, as `--motion`'s).
    spinner::set_pinned(spinner_env.as_deref().and_then(spinner::SpinnerStyle::parse).is_some());
    warnings.extend(spinner_warnings);
    // The top bar's clock: the saved choice, else HH:MM:SS (a bench too:
    // it measures the default).
    let saved_clock = if bench { None } else { settings.as_deref().and_then(|p| theme::load_str(p, clock::SETTING)) };
    let clock_mode = match saved_clock.as_deref() {
        Some(v) => clock::Mode::parse(v).unwrap_or_else(|| {
            warnings.push(format!("settings' {} takes {}: {v}", clock::SETTING, clock::Mode::ALL.map(clock::Mode::key).join(", ")));
            clock::Mode::default()
        }),
        None => clock::Mode::default(),
    };
    for w in warnings {
        eprintln!("synaps-desktop: {w}");
    }
    let choice = theme::Choice { theme: looks.name.clone(), raw: looks.raw, accent, text: panels.text_size };
    // `--agent-surface`: a bounded local fixture, read only, on the desk's
    // theme, fonts and text size (the settings and the config above are
    // only read). Never the daemon, never a settings write.
    if let Some(path) = surface_file {
        let surface = agent_surface::Surface::read(&path).unwrap_or_else(|e| {
            eprintln!("agent surface: {e}");
            std::process::exit(2);
        });
        gpui_kit::application().with_assets(glyph::Sprites).run(move |cx| {
            let options = window_options(window_size, false, cx);
            agent_surface::launch(surface, motion_setting, choice, options, cx);
            cx.activate(true);
        });
        return;
    }
    // The synthetic transport, only for an interactive `--offline` window.
    let synthetic = (offline && !bench).then(demo::events);
    // In bench mode only an explicitly named daemon is ever contacted.
    let connect = !offline && (!bench || profile.is_some() || socket.is_some());
    // The open tabs are saved per daemon (the socket it resolves to), and
    // `--offline`'s apart; a bench neither reads nor writes them. Two
    // windows on one daemon: the last to save wins.
    let mut tabs_key = (offline && !bench).then(|| "offline".to_string());
    let mut legacy_key = None;
    // How Settings and Usage find the daemon's synaps-dash (`views::Launch`).
    let mut launch = views::Launch { dash_flag, telemetry_flag, control_flag, ..Default::default() };
    // No --profile: `$SYNAPS_PROFILE`, else the default daemon (as the TUI).
    let client = if connect {
        let endpoint = match socket {
            Some(s) => Endpoint::Socket(s),
            None => Endpoint::profile(profile.as_deref()),
        };
        launch.endpoint = Some(endpoint.clone());
        if !bench {
            tabs_key = Some(format!("socket:{}", canonical_socket(&endpoint.resolve()).display()));
            // What builds before this one keyed them by (read once).
            legacy_key = Some(match &endpoint {
                Endpoint::Socket(s) => format!("socket:{}", s.display()),
                Endpoint::Profile(p) => format!("profile:{}", p.as_deref().unwrap_or("default")),
            });
        }
        match Client::spawn(ClientOptions::new(endpoint, Identity::desktop()).poll_sessions(Duration::from_secs(3))) {
            Ok(c) => Some(c),
            Err(e) => {
                eprintln!("synaps-desktop: cannot start the connection thread: {e}");
                None
            }
        }
    } else {
        None
    };

    let load = |k: Option<&str>| k.and_then(|k| settings.as_deref().and_then(|p| theme::load_tabs(p, k)));
    // The split layout first (split panes step 5): whole and still the
    // tabs' union, else the tabs as one pane (an older file, or one an
    // older build wrote since).
    // Split panes off, the layout is never read (Shady #55 n2); the file
    // is read once for both (n3).
    let split_env = settings_view::split_env();
    let (restore_layout, tabs) =
        tabs_key.as_deref().zip(settings.as_deref()).map(|(k, p)| theme::load_restore(p, k, split_env)).unwrap_or_default();
    let restore_tabs = tabs.or_else(|| load(legacy_key.as_deref()));
    // The favourites, under the same key (a bench has none).
    let favs = tabs_key.as_deref().zip(settings.as_deref()).map(|(k, p)| theme::load_favourites(p, k)).unwrap_or_default();
    if let (Some(k), Some(p)) = (tabs_key.as_deref(), settings.as_deref()) {
        theme::carry_favourites(p, k, &favs);
    }

    // What live turns let go is dropped off the frame by the app's own
    // disposer (`synaps_client::blocks::dispose`): the main thread's, so
    // every transcript the app makes hands over to it. It shuts down (its
    // queue closed, drained, its thread joined `JOIN` at most, `JOIN`
    // being its wait for the thread's last drop) when `run` returns, as
    // Linux's and Windows' do once the app quits. macOS exits from within
    // `run`, and a Windows end-session may exit the process from its
    // handler: what it held then is memory only.
    let disposer = synaps_client::blocks::dispose::Disposer::start();
    let _disposing = disposer.install();
    // The rail's two files (D6b, `rail_wishes::Home`): their locks taken
    // once, now, for the process (another desk has them: memory only), and
    // their writer. The app's quit waits for what it holds, the windows'
    // last snapshots included, a window open or not (`Home::on_quit`),
    // `blockfiles::JOIN` at most; then the locks go.
    let wishes = rail_wishes::Home::take(desires::path(), presentation::path());
    let wishes_home = wishes.clone();
    diag::mark("before_application");
    // Markdown safe mode's launch sentinel: a launch that died before it ran
    // clean (a stack overflow: no hook sees it) makes the next one safe. Not
    // for a bench, which may end sooner by design.
    if !bench && !diag_mode {
        render_policy::safe::launch();
    }
    // The assets: the stroked glyphs' sprites (`glyph::Sprites`).
    gpui_kit::application().with_assets(glyph::Sprites).run(move |cx| {
        diag::mark("app_run_callback");
        wishes_home.on_quit(cx);
        // A clean quit is a clean run, however soon.
        cx.on_app_quit(|_| async { render_policy::safe::ran_clean() }).detach();
        house(motion_setting, choice, cx);
        cx.set_global(clock_view::Setting(clock_mode));
        app::bind_keys(cx);
        let mut options = window_options(window_size, bench, cx);
        if bench {
            // Measure the renderer, not the background throttles.
            options.inactive_frame_interval = None;
            options.low_power_frame_interval = None;
            options.thermal_frame_interval = None;
        }
        let (_window, view) = beat::open_window(options, cx, beat::layered_by_env(), |window, cx| {
            cx.new(|cx| {
                let mut v = app::AppView::new(client, synthetic, window, cx);
                // Its PDFs through the real helper; every other window's
                // (the stills', the tests') through none or their own.
                #[cfg(all(feature = "pdf", target_os = "linux"))]
                {
                    v.file_views.pdfs = pdf_window::Pdfs::with_start(pdf_window::own_service);
                }
                v.start_session = start_session;
                v.tabs_key = tabs_key;
                v.restore_tabs = restore_tabs;
                v.restore_layout = restore_layout;
                v.model.favs = favourites::Favourites::new(favs);
                if let Some(mode) = open_palette {
                    v.open_palette(mode, window, cx);
                }
                v.panels = panels;
                // OLDER left open: list up to the wire's cap from the start.
                v.model.named.deep = panels.history_open & rail::Bucket::Older.bit() != 0;
                v.model.named.deep_wanted = v.model.named.deep;
                v.accent_source = accent_source;
                v.launched(&looks, profile_name.clone());
                v.app_settings = settings_view::AppSettings::load(theme::settings_path().as_deref());
                // Usage's percents: the auth broker, read directly, for a
                // daemon's accounts (the demo has no broker).
                if v.client.is_some() {
                    v.accounts.source = Some(std::sync::Arc::new(broker_source::BrokerSource::new(
                        theme::settings_path().as_deref(),
                        base.clone(),
                        profile_name.clone(),
                    )));
                }
                // Agent cards' remembered choices: read now unless turned off
                // (and what a crash left beside the file swept, off this thread).
                let remember = recall::enabled(theme::settings_path().and_then(|p| theme::load_value(&p, recall::SETTING)).as_ref());
                v.start_recall(remember, recall::path(), cx);
                // The rail's dismissals and placements: this desk's files,
                // read now (what a crash left swept off this thread).
                v.start_wishes(wishes_home.clone(), cx);
                v.usage = usage_view::UsageUi::new(v.app_settings.usage_host.clone(), v.app_settings.usage_range);
                v.dash.socket = launch.endpoint.as_ref().map(|e| e.resolve());
                v.dash.launch = launch;
                if !bench {
                    v.start_dash_poll(cx);
                }
                v
            })
        })
        .expect("failed to open the window");
        diag::mark("window_opened");
        // The platform smoke's preset (a debug build with the feature only).
        #[cfg(feature = "control-smoke")]
        control_smoke::preset(_window, &view, cx);
        if bench {
            let opts = bench::BenchOptions {
                t_main,
                exec_to_main_ms,
                refresh_hz,
                prompt: prompt.or(Some("Reply with one short sentence about Rust.".into())),
                stream_secs: 5.0,
                scroll_secs: 6.0,
                scroll_px_per_s: 4000.0,
                drag_secs: 2.5,
                history_messages: 2000,
                diag: diag_mode,
                tabs: bench_tabs,
                history_file,
                motion: bench_motion,
                panels: bench_panels,
                first_frame: bench_first_frame,
            };
            let _ = cx.windows().first().and_then(|w| w.update(cx, |_, window, cx| bench::start(&view, opts, window, cx)).ok());
        }
        cx.activate(true);
    });
    // Linux's and Windows' `run` returns here (macOS exits within it): the
    // quit waited already (`Home::on_quit`); a `run` that ended without
    // one waits now.
    wishes.shutdown();
}

/// The house look on a new app, the desk's window and the `--agent-surface`
/// preview alike: the kit, the motion level, the kit's dark theme, the
/// embedded fonts, and the palette at its text size.
fn house(motion: motion::Setting, choice: theme::Choice, cx: &mut App) {
    gpui_kit::init(cx);
    diag::mark("kit_init_done");
    // Who the OS notifications are from (D3's): the window's app id.
    cx.set_app_identity("synaps-desktop", "Synaps");
    // After the kit read the OS's reduced-motion preference: a pinned
    // level wins over it (the kit's own motion follows ours).
    cx.set_global(motion);
    motion::Level::apply(cx);
    // The OS's preference read by the app too (Linux's portal), each
    // reading kept, pinned or not: a reset goes to the OS's word now.
    #[cfg(all(target_os = "linux", not(test)))]
    motion_portal::follow(cx);
    Theme::change(ThemeMode::Dark, None, cx);
    fonts::register(cx);
    theme::apply(choice, cx);
}

/// The window: `size` (else 1360×860), centred, as the app the desk is
/// (its app id, its title, its minimum).
fn window_options(window_size: Option<(f32, f32)>, bench: bool, cx: &mut App) -> WindowOptions {
    let (w, h) = window_size.unwrap_or((1360., 860.));
    let size = size(px(w), px(h));
    // A dialog-type window floats in tiling WMs (i3) instead of
    // re-tiling the user's workspace: benches and screenshot runs.
    let float = cfg!(target_os = "linux") && (bench || std::env::var_os("SYNAPS_DESKTOP_FLOAT").is_some());
    WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(Bounds::centered(None, size, cx))),
        titlebar: Some(TitlebarOptions { title: Some("Synaps".into()), ..Default::default() }),
        app_id: Some("synaps-desktop".into()),
        window_min_size: Some(gpui_kit::size(px(640.), px(420.))),
        kind: if float { WindowKind::Dialog } else { WindowKind::Normal },
        ..Default::default()
    }
}

/// A daemon's socket path as one key, however it was reached: absolute,
/// its folder's symlinks resolved (the socket itself may not exist yet).
fn canonical_socket(p: &std::path::Path) -> PathBuf {
    let abs =
        if p.is_absolute() { p.to_path_buf() } else { std::env::current_dir().map(|d| d.join(p)).unwrap_or_else(|_| p.to_path_buf()) };
    match (abs.parent().and_then(|d| d.canonicalize().ok()), abs.file_name()) {
        (Some(dir), Some(name)) => dir.join(name),
        _ => abs,
    }
}
