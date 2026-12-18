//! Stills of a file tab ([`crate::fileview`]): the test kit's window drawn
//! for real, as `zoom_stills` draws its own (GPUI's headless app with this
//! platform's text system and its headless GPU renderer). The `--offline`
//! demo's main session, Motion off, at 1440 × 900; each still is a PNG in
//! `SYNAPS_STILLS` (default: `file-stills` in the temp dir):
//!
//! - `file-write`: the write of `tests/refresh_race.rs`, its caption
//!   (`write payload · reported successful`), its 14 lines highlighted;
//! - `file-read`: the range read of `token_store.rs`: the lines it read
//!   (41–50, their numbers the file's), the gap rows around them, and its
//!   honest lines (an older snapshot: edited after it; what it didn't read;
//!   what a read can't show);
//! - `file-raw`: the read in Raw, the result as the wire carried it;
//! - `file-md-rendered` and `file-md-source` (P1d): a Markdown file the
//!   session wrote, Rendered (its view, through the render policy: a raw
//!   tag as text, `<br>` a break) and as Source;
//! - `goto-files` and `transcript-links` (P2a, [`file_find_stills`]): Go
//!   To's FILES, and a reply whose code spans that are keys are links.
//!
//! `cargo test -p synaps-desktop --features stills -- file_stills::` (a GPU,
//! no display needed).
//!
//! And §7.1's first paint, measured (G178-01: [`file_first_paint`]): a
//! click on a 1 MiB source to its first frame drawn and rendered, cold and
//! warm, run in release:
//! `cargo test --release -p synaps-desktop --features stills -- file_stills::file_first_paint --nocapture`.
//!
//! And a 1 MiB Markdown file opened Rendered ([`file_md_open`], P1d): the
//! click's frame, its plan off the UI thread, its landing (the view made
//! and handed its source) on it, the kit's parse off it, and its first
//! rendered frame.

use std::path::PathBuf;
use std::sync::Arc;

use gpui_kit::component::{Theme, ThemeMode};
use gpui_kit::{AnyWindowHandle, AppContext as _, Bounds, Entity, HeadlessAppContext, WindowBounds, WindowOptions, px, size};

use crate::app::AppView;
use crate::demo::{CWD, SID};

fn app() -> HeadlessAppContext {
    let text = gpui_kit::platform::current_platform(true).text_system();
    HeadlessAppContext::with_platform(text, Arc::new(crate::glyph::Sprites), gpui_kit::platform::current_headless_renderer)
}

/// Frames until the window asks for none and no highlighting job is
/// queued or running, the clock on a little each.
fn settle(cx: &mut HeadlessAppContext, w: AnyWindowHandle, view: &Entity<AppView>) {
    for _ in 0..60 {
        let d = std::time::Duration::from_millis(50);
        cx.update(|cx| view.read(cx).fx.set_clock(view.read(cx).fx.tick() + d));
        cx.advance_clock(d);
        cx.run_until_parked();
        let ran = cx.update_window(w, |_, window, cx| window.simulate_next_frame(cx)).expect("the window");
        cx.run_until_parked();
        let busy = cx.update(|cx| {
            let v = view.read(cx);
            v.model.open_files.wire.work.queued() + usize::from(v.files_busy())
        });
        if ran == 0 && busy == 0 {
            break;
        }
    }
}

/// The demo's window on its main session, Motion off.
fn open(cx: &mut HeadlessAppContext) -> (AnyWindowHandle, Entity<AppView>) {
    let (window, view) = cx.update(|cx| {
        gpui_kit::init(cx);
        Theme::change(ThemeMode::Dark, None, cx);
        crate::fonts::register(cx);
        let (theme, raw, _, _) = crate::theme::resolve_theme(None, None, None, None, None);
        let text = crate::theme::Panels::default().text_size;
        crate::theme::apply(crate::theme::Choice { theme, raw, accent: None, text }, cx);
        crate::app::bind_keys(cx);
        cx.set_global(crate::motion::Setting { level: Some(crate::motion::Level::Off), lock: None });
        crate::motion::Level::apply(cx);
        let bounds = Bounds { origin: Default::default(), size: size(px(1440.), px(900.)) };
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
    settle(cx, window, &view);
    view.update(cx, |v, cx| {
        let open = crate::app::Open::Attach { session_id: SID.into(), fallback: None, open: false };
        v.open_tab(open, crate::tabs::Place::Current);
        cx.notify();
    });
    cx.run_until_parked();
    settle(cx, window, &view);
    (window, view)
}

/// `path` (under the demo's folder) opened in the file tab, in `mode`.
fn show(cx: &mut HeadlessAppContext, w: AnyWindowHandle, view: &Entity<AppView>, path: &str, mode: crate::tabs::FileMode) {
    view.update(cx, |v, cx| {
        assert!(v.open_file(SID, &format!("{CWD}/{path}"), false, None, cx), "the session's files are here");
        let tab = v.model.tabs.visible().map(|t| t.id).expect("the file tab");
        v.file_mode(tab, mode);
        cx.notify();
    });
    cx.run_until_parked();
    settle(cx, w, view);
}

/// The still, said with what the tab's view holds.
fn shot(cx: &mut HeadlessAppContext, w: AnyWindowHandle, view: &Entity<AppView>, name: &str) -> PathBuf {
    let dir = std::env::var_os("SYNAPS_STILLS").map_or_else(|| std::env::temp_dir().join("file-stills"), PathBuf::from);
    std::fs::create_dir_all(&dir).expect("the stills' directory");
    let path = dir.join(format!("{name}.png"));
    let (views, held, work) = cx.update(|cx| {
        let of = &view.read(cx).model.open_files;
        (of.views.len(), of.views.held(), of.wire.work.held())
    });
    let img = cx.capture_screenshot(w).expect("a still");
    img.save(&path).expect("the still written");
    eprintln!("STILL {} {}x{} views {views} view state {held} B work held {work} B", path.display(), img.width(), img.height());
    path
}

#[test]
fn file_stills() {
    let mut cx = app();
    let (w, view) = open(&mut cx);
    show(&mut cx, w, &view, "crates/relay/tests/refresh_race.rs", crate::tabs::FileMode::Source);
    shot(&mut cx, w, &view, "file-write");
    show(&mut cx, w, &view, "crates/relay/src/token_store.rs", crate::tabs::FileMode::Source);
    shot(&mut cx, w, &view, "file-read");
    show(&mut cx, w, &view, "crates/relay/src/token_store.rs", crate::tabs::FileMode::Raw);
    shot(&mut cx, w, &view, "file-raw");
    // P1c: Changes (an edit's body, a read's line); a shell's; marks.
    show(&mut cx, w, &view, "crates/relay/src/token_store.rs", crate::tabs::FileMode::Changes);
    shot(&mut cx, w, &view, "file-changes");
    show(&mut cx, w, &view, "crates/relay/src/lib.rs", crate::tabs::FileMode::Changes);
    shot(&mut cx, w, &view, "file-changes-shell");
    show(&mut cx, w, &view, "crates/relay/tests/refresh_race.rs", crate::tabs::FileMode::Source);
    let old = "    for t in tasks {\n        t.await.unwrap();\n    }\n";
    let new = "    // All at once: exactly one rotation wins.\n    for t in tasks {\n        let token = t.await.unwrap();\n        assert!(token.is_fresh());\n    }\n";
    edited(&mut cx, &view, "crates/relay/tests/refresh_race.rs", "e1", old, new);
    settle(&mut cx, w, &view);
    shot(&mut cx, w, &view, "file-marks");
    wrote(&mut cx, &view, "docs/RELAY.md", "md1", RELAY_MD);
    show(&mut cx, w, &view, "docs/RELAY.md", crate::tabs::FileMode::Rendered);
    shot(&mut cx, w, &view, "file-md-rendered");
    show(&mut cx, w, &view, "docs/RELAY.md", crate::tabs::FileMode::Source);
    shot(&mut cx, w, &view, "file-md-source");
    let work = cx.update(|cx| view.read(cx).model.open_files.wire.work.held());
    assert_eq!(work, 0, "nothing held at rest");
}

/// P2a: Go To's FILES (every path key, newest first, each with what its
/// newest content carried) as `goto-files`; then a reply naming paths in
/// code spans, those that are keys drawn as links, as `transcript-links`.
#[test]
fn file_find_stills() {
    let mut cx = app();
    let (w, view) = open(&mut cx);
    cx.update_window(w, |_, window, cx| view.update(cx, |v, cx| v.open_palette(crate::palette::Mode::GoTo, window, cx)))
        .expect("the window");
    settle(&mut cx, w, &view);
    cx.update_window(w, |_, window, cx| {
        view.update(cx, |v, cx| {
            v.palette_input.update(cx, |s, cx| s.set_value("rs", window, cx));
            if let Some(p) = v.palette.as_mut() {
                p.set_query("rs");
            }
            cx.notify();
        })
    })
    .expect("the window");
    settle(&mut cx, w, &view);
    shot(&mut cx, w, &view, "goto-files");
    cx.update_window(w, |_, window, cx| view.update(cx, |v, cx| v.close_palette(window, cx))).expect("the window");
    let text = "The race is pinned by `crates/relay/tests/refresh_race.rs:12`; the lock is in \
                `crates/relay/src/token_store.rs`. `crates/relay/src/nowhere.rs` was never touched, so it stays code.";
    view.update(&mut cx, |v, cx| {
        let l = &v.model.lives[v.panes.cur.live];
        let (seq, sid) = (l.attachment().expect("attached"), l.active.as_ref().expect("attached").session_id.clone());
        let base_len = l.transcript.history_len();
        let messages = vec![serde_json::json!({"role": "assistant", "content": [{"type": "text", "text": text}]})];
        let update = synaps_client::HistoryUpdate::Append { base_len, messages };
        v.apply_batch(vec![synaps_client::Event::History { attach_seq: seq, session_id: sid, seq: 0, update, hashed: None }], cx);
    });
    cx.run_until_parked();
    settle(&mut cx, w, &view);
    shot(&mut cx, w, &view, "transcript-links");
}

/// The Markdown file the stills show.
const RELAY_MD: &str = "# Relay token refresh\n\n\
The relay keeps one **token** per session and rotates it before it expires. \
Two refreshes that race used to rotate twice; see [the fix](https://example.com/pr/42).<br>\
Rotation is now serialized in `TokenStore`.\n\n\
## What changed\n\n\
- `TokenStore::rotate` holds the `rotation` lock\n\
- `Session` no longer retries on `Expired`\n\
  - its regression test: `tests/refresh_race.rs`\n\
- a raw tag stays text: <script>alert(1)</script>\n\n\
| Step | Before | After |\n|---|---|---|\n| 1 | rotate | lock, rotate |\n| 2 | rotate again | wait |\n\n\
```rust\npub async fn rotate(&self, id: SessionId) -> Result<Token> {\n    let _turn = self.rotation.lock().await;\n    self.inner.lock().await.rotate(id).await\n}\n```\n\n\
> Keep the public API unchanged.\n";

/// A 1 MiB Markdown file opened (P1d): at the window's budgets, its
/// Source. Then the longest prose of its sections that renders (what its
/// parse would hold under what a parse may, `md_tree::PARSE_SCRATCH_MAX`
/// since #181) opened Rendered: the click's frame (it draws a line, its
/// plan's job started), the plan off the UI thread, its landing on it (the
/// view made, laid out once, handed its source), the kit's parse off it,
/// the first rendered frame (drawn and rendered by the GPU); each run's
/// times, cold and warm.
#[test]
fn file_md_open() {
    let mut cx = app();
    let (w, view) = open(&mut cx);
    let section = |i: usize| {
        format!(
            "## Section {i}\n\nThe relay keeps one token per session and rotates it before it expires; a refresh that races another waits its turn, as section {i} says. \
             The words go on for a while so that each paragraph is a few hundred bytes long, as prose in a document is, with **one** span in it.\n\n"
        )
    };
    let mut text = String::new();
    let mut i = 0;
    while text.len() < (1 << 20) - 512 {
        text.push_str(&section(i));
        i += 1;
    }
    let assess = |t: &str| (crate::filemd::Assess { text: t.into(), lines: None, safe: false }).run();
    let (mut lo, mut hi) = (1, i);
    while lo < hi {
        let mid = (lo + hi).div_ceil(2);
        if matches!(assess(&(0..mid).map(section).collect::<String>()), crate::filemd::Assessed::Plan { .. }) {
            lo = mid
        } else {
            hi = mid - 1
        }
    }
    let long: String = (0..lo).map(section).collect();
    let nodes = match assess(&long) {
        crate::filemd::Assessed::Plan { job, parse } => {
            let scratch = job.scratch(parse);
            match job.run() {
                crate::filemd::Made::Render { nodes, .. } => (nodes, scratch),
                crate::filemd::Made::Refused(why) => panic!("refused: {why:?}"),
            }
        }
        crate::filemd::Assessed::Refused(why) => panic!("refused: {why:?}"),
    };
    // Its view's state is over the window's budget (`filemd::view_bytes`):
    // with the window's budgets a 1 MiB file is shown as Source, saying so.
    // Timed: the click to its Source drawn.
    let (nodes, scratch) = nodes;
    let need = (scratch, crate::filemd::view_bytes(long.len(), nodes));
    let raw = wrote(&mut cx, &view, "docs/big.md", "big", &text);
    let t = std::time::Instant::now();
    view.update(&mut cx, |v, cx| {
        assert!(v.open_file(SID, &raw, false, None, cx));
        cx.notify();
    });
    let click = t.elapsed();
    let mut source = None;
    for _ in 0..2000 {
        cx.run_until_parked();
        let _ = cx.update_window(w, |_, window, cx| window.simulate_next_frame(cx));
        let idle = cx.update(|cx| !view.read(cx).files_busy());
        let lines = view.update(&mut cx, |v, _| {
            let t = v.model.tabs.visible().cloned().expect("its tab");
            v.file_words(t.id, t.file.as_ref().expect("a file tab")).lines
        });
        if idle && lines.iter().any(|l| l.contains("no room")) {
            source = Some(t.elapsed());
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(1));
    }
    let source = source.expect("shown as Source, saying so");
    // No job ran: its assessment's reservation (80 B a byte) is over the
    // work budget, refused before it starts. The time is the Source's
    // (laid out, highlighted, settled), not an assessment's.
    assert_eq!(view.update(&mut cx, |v, _| v.file_views.md.started), 0, "no assessment at the window's budgets");
    let f = std::time::Instant::now();
    cx.capture_screenshot(w).expect("the frame rendered");
    let budgets = format!(
        "the window's budgets: no job (its assessment's reservation over the work budget), Source, saying no room: click's frame {:.1} ms, Source laid out, highlighted and settled {:.1} ms after the click, rendered {:.1} ms",
        click.as_secs_f64() * 1e3,
        source.as_secs_f64() * 1e3,
        f.elapsed().as_secs_f64() * 1e3
    );
    view.update(&mut cx, |v, _| {
        v.model.open_files.views = crate::viewcache::ViewCache::with_cap(1 << 30);
        v.model.open_files.wire.work = crate::work::Work::with_cap(1 << 30);
    });
    let mut runs = Vec::new();
    for (k, run) in ["cold", "warm"].into_iter().enumerate() {
        let raw = wrote(&mut cx, &view, &format!("docs/big{k}.md"), &format!("big{k}"), &long);
        crate::wakes::start();
        let t = std::time::Instant::now();
        let tab = view.update(&mut cx, |v, cx| {
            assert!(v.open_file(SID, &raw, false, None, cx));
            cx.notify();
            v.model.tabs.visible().map(|t| t.id).expect("its tab")
        });
        let click = t.elapsed();
        // Until its view's parse has landed.
        let mut parsed = None;
        for _ in 0..2000 {
            cx.run_until_parked();
            let _ = cx.update_window(w, |_, window, cx| window.simulate_next_frame(cx));
            let done = cx.update(|cx| view.read(cx).md_view(tab).is_some_and(|m| m.read(cx).rendered_text().source().len() == long.len()));
            if done && !cx.update(|cx| view.read(cx).files_busy()) {
                parsed = Some(t.elapsed());
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        let parsed = parsed.expect("its view parsed");
        let f = std::time::Instant::now();
        view.update(&mut cx, |_, cx| cx.notify());
        let drawn = f.elapsed();
        let f = std::time::Instant::now();
        cx.capture_screenshot(w).expect("the frame rendered");
        let rendered = f.elapsed();
        let notes = crate::wakes::take();
        let landed = notes.iter().find_map(|n| n.strip_prefix(&format!("markdown file view {tab} made in "))).unwrap_or("?").to_string();
        let planned = notes.iter().find_map(|n| n.strip_prefix(&format!("markdown file plan {tab} made in "))).unwrap_or("?").to_string();
        runs.push(format!(
            "{run}: click's frame {:.1} ms; plan (off the UI thread) {planned}; landing (UI thread) {landed}; parsed {:.1} ms after the click; first rendered frame drawn {:.1} ms + rendered {:.1} ms",
            click.as_secs_f64() * 1e3,
            parsed.as_secs_f64() * 1e3,
            drawn.as_secs_f64() * 1e3,
            rendered.as_secs_f64() * 1e3
        ));
    }
    let mode = if cfg!(debug_assertions) { "debug" } else { "release" };
    eprintln!(
        "MD-OPEN {mode} 1 MiB Markdown ({} bytes):\n  {budgets}\n  the longest of its prose that renders ({} bytes, {nodes} nodes; its plan reserves {} B of work, its view {} B of view state), with room for it:\n  {}",
        text.len(),
        long.len(),
        need.0,
        need.1,
        runs.join("\n  ")
    );
}

/// A write of `text` at `path` (under the demo's folder) by the demo's
/// session, on the wire as the daemon sends it: its call, its result.
fn wrote(cx: &mut HeadlessAppContext, view: &Entity<AppView>, path: &str, id: &str, text: &str) -> String {
    use serde_json::json;
    let raw = format!("{CWD}/{path}");
    view.update(cx, |v, cx| {
        let ev = |e: serde_json::Value| synaps_client::protocol::decode_event(&json!({"ev": "stream", "event": e})).unwrap();
        let of = &mut v.model.open_files;
        let call = json!({"kind": "llm", "llm": "tool_use", "tool_name": "write", "tool_id": id, "input": {"path": raw, "content": text}});
        of.event(SID, &ev(call), "2026-12-12T14:30:00Z", None);
        of.event(SID, &ev(json!({"kind": "llm", "llm": "tool_result", "tool_id": id, "result": "ok"})), "2026-12-12T14:30:01Z", None);
        cx.notify();
    });
    cx.run_until_parked();
    raw
}

/// An edit of `path` by the demo's session (its call, its result).
fn edited(cx: &mut HeadlessAppContext, view: &Entity<AppView>, path: &str, id: &str, old: &str, new: &str) {
    use serde_json::json;
    let raw = format!("{CWD}/{path}");
    view.update(cx, |v, cx| {
        let ev = |e: serde_json::Value| synaps_client::protocol::decode_event(&json!({"ev": "stream", "event": e})).unwrap();
        let of = &mut v.model.open_files;
        of.event(SID, &ev(json!({"kind": "llm", "llm": "response_start"})), "2026-12-12T14:40:00Z", None);
        let call = json!({"kind": "llm", "llm": "tool_use", "tool_name": "edit", "tool_id": id, "input": {"path": raw, "old_string": old, "new_string": new}});
        of.event(SID, &ev(call), "2026-12-12T14:40:00Z", None);
        of.event(SID, &ev(json!({"kind": "llm", "llm": "tool_result", "tool_id": id, "result": "ok"})), "2026-12-12T14:40:01Z", None);
        cx.notify();
    });
    cx.run_until_parked();
}

/// The process's RSS, in KiB (Linux; else 0).
fn rss_kb() -> u64 {
    crate::mem::sample()["rss_kb"].as_u64().unwrap_or(0)
}

/// §7.1's first paint (G178-01): a 1 MiB Rust source opened (as a click
/// opens it) to its first frame: drawn (the frame's layout, prepaint and
/// paint, its text indexed on the way) in the update that opens it, as the
/// window draws a dirty frame, and then rendered by the GPU (the scene
/// rasterized and read back: an upper bound on presenting it). Cold: the
/// process's first file tab. Warm: another 1 MiB file once one has been
/// seen. Shared: the first file again, a tab of its own (its view held).
/// Then its tones settle, every tab closes, and what's held goes: RSS at
/// each step, the ledger's view state at its peak and after.
#[test]
fn file_first_paint() {
    let mut cx = app();
    let (w, view) = open(&mut cx);
    let source = |seed: usize| -> String {
        let mut s = String::new();
        let mut i = 0;
        while s.len() < (1 << 20) - 128 {
            s.push_str(&format!("pub fn f{seed}_{i}(x: u64) -> u64 {{ x.wrapping_mul({i}).rotate_left(7) ^ 0x{i:08x} }}\n"));
            i += 1;
        }
        s
    };
    let (a, b) = (source(1), source(2));
    let ra = wrote(&mut cx, &view, "crates/relay/src/big_a.rs", "big_a", &a);
    let rb = wrote(&mut cx, &view, "crates/relay/src/big_b.rs", "big_b", &b);
    cx.update(|_| crate::mem::trim());
    let rss0 = rss_kb();
    let paint = |cx: &mut HeadlessAppContext, raw: &str, own: bool| -> (f64, f64, f64) {
        let t = std::time::Instant::now();
        view.update(cx, |v, cx| {
            assert!(v.open_file(SID, raw, own, None, cx));
            cx.notify();
        });
        let drawn = t.elapsed();
        let t = std::time::Instant::now();
        cx.capture_screenshot(w).expect("the frame rendered");
        let rendered = t.elapsed();
        // The same scene again: its raster and read-back alone (no glyph
        // new), what of `rendered` isn't the first frame's own.
        let t = std::time::Instant::now();
        cx.capture_screenshot(w).expect("the frame rendered");
        let again = t.elapsed();
        let lines = cx.update(|cx| {
            let of = &view.read(cx).model.open_files;
            of.views.keys().into_iter().filter_map(|k| of.views.held_layout(k)).map(|l| l.lines()).max()
        });
        assert!(lines.is_some_and(|n| n > 10_000), "its rows laid out on that frame: {lines:?}");
        (drawn.as_secs_f64() * 1e3, rendered.as_secs_f64() * 1e3, again.as_secs_f64() * 1e3)
    };
    let cold = paint(&mut cx, &ra, false);
    let rss_cold = rss_kb();
    settle(&mut cx, w, &view);
    let warm = paint(&mut cx, &rb, false);
    settle(&mut cx, w, &view);
    let shared = paint(&mut cx, &ra, true);
    settle(&mut cx, w, &view);
    let (peak_views, peak_held, peak_rss) = cx.update(|cx| {
        let of = &view.read(cx).model.open_files;
        (of.views.len(), of.views.held(), rss_kb())
    });
    // Every file tab closed: what they held goes; the heap trimmed.
    view.update(&mut cx, |v, cx| {
        loop {
            let Some(ix) = v.model.tabs.iter().position(|t| t.kind == crate::tabs::Kind::File) else { break };
            v.model.tabs.close(ix);
        }
        cx.notify();
    });
    settle(&mut cx, w, &view);
    let (views, held, work) = cx.update(|cx| {
        let of = &view.read(cx).model.open_files;
        (of.views.len(), of.views.held(), of.wire.work.held())
    });
    cx.update(|_| crate::mem::trim());
    let rss_closed = rss_kb();
    // The same again, from closed: what stays after the first time is the
    // process's once (its glyphs, its tables), not each file's.
    paint(&mut cx, &ra, false);
    settle(&mut cx, w, &view);
    paint(&mut cx, &rb, false);
    settle(&mut cx, w, &view);
    let rss_peak2 = rss_kb();
    view.update(&mut cx, |v, cx| {
        loop {
            let Some(ix) = v.model.tabs.iter().position(|t| t.kind == crate::tabs::Kind::File) else { break };
            v.model.tabs.close(ix);
        }
        cx.notify();
    });
    settle(&mut cx, w, &view);
    cx.update(|_| crate::mem::trim());
    let rss_closed2 = rss_kb();
    let mode = if cfg!(debug_assertions) { "debug" } else { "release" };
    eprintln!(
        "FIRST-PAINT {mode} 1 MiB ({} lines): cold drawn {:.1} ms + rendered {:.1} ms (again {:.1}); warm {:.1} + {:.1} ({:.1}) ms; shared view {:.1} + {:.1} ({:.1}) ms",
        a.lines().count(),
        cold.0,
        cold.1,
        cold.2,
        warm.0,
        warm.1,
        warm.2,
        shared.0,
        shared.1,
        shared.2
    );
    eprintln!(
        "FILE-MEMORY {mode}: RSS before {rss0} KiB, after the first paint {rss_cold} KiB, peak (3 tabs, {peak_views} views, {peak_held} B view state) {peak_rss} KiB; all closed: {views} views, {held} B view state, {work} B work, RSS {rss_closed} KiB; again: peak {rss_peak2} KiB, closed {rss_closed2} KiB"
    );
    assert_eq!((views, held, work), (0, 0, 0), "nothing held once closed");
    assert!(peak_held <= crate::viewcache::FILE_VIEW_STATE_BYTES);
}
