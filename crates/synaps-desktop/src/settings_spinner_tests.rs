//! Settings' Spinner row (spinners PR B): the spinner style chosen as the
//! accent is, under This app, with the overhaul's rows (a value button
//! past four choices, its row's options; the find; the saved file and its
//! receipt; a run's pin read-only).

use gpui_kit::{AnyWindowHandle, AppContext as _, Bounds, Entity, Hsla, Pixels, ScaledPixels, TestAppContext};

use super::settings_continuity_tests::{NARROW, Page, click, drawn, find, mouse, page, painted, saved};
use super::{open_at, settle};
use crate::settings_controls::hex;
use crate::spinner::{SpinnerStyle, set_pinned, set_style, style};

/// The saved file's spinner, as the next launch reads it (`main.rs`).
fn relaunch(pg: &Page) -> SpinnerStyle {
    let saved = crate::theme::load_str(&pg.home.0, crate::spinner::SETTING);
    SpinnerStyle::resolve(None, saved.as_deref()).0
}

/// Every session in `view` busy: its rail row runs.
fn running(cx: &mut TestAppContext, w: AnyWindowHandle, view: &Entity<crate::app::AppView>) {
    view.update(cx, |v, cx| {
        for s in v.model.sessions.iter_mut() {
            (s.busy, s.subagents_running, s.workers) = (true, 0, Default::default());
        }
        v.model.rail_gen += 1;
        cx.notify();
    });
    settle(cx, w, 8);
}

/// A running rail row's glyph in `w`, in the style `s` (Reduced: its still,
/// drawn in the app's frame and selected by its style's name).
fn runs_in(cx: &mut TestAppContext, w: AnyWindowHandle, s: SpinnerStyle) -> bool {
    painted(cx, w, &format!("spin-{}-Run", s.key())).is_some()
}

/// Phosphor until chosen; the row's value button opens its three choices,
/// each its family at rest; a pick applies at once to every window (its
/// rail's running glyphs drawn in it, this window's and another's, nothing
/// notified but the pick), closes the row, saves `"spinner"` and its
/// receipt, and the next launch reads it. Red: the pick skips
/// `refresh_windows` (the other window keeps Phosphor), or `save_app`.
#[gpui_kit::test]
fn a_spinner_pick_applies_to_every_window_and_saves(cx: &mut TestAppContext) {
    set_style(SpinnerStyle::default());
    // The page's wall clock at 13:58, its receipt's time.
    use chrono::TimeZone as _;
    let t1358 = chrono::Local.with_ymd_and_hms(2026, 11, 28, 13, 58, 0).single().expect("a local time").timestamp_millis();
    crate::settings_saved::set_clock(Some(t1358));
    let pg = page(cx, "spinner-pick", NARROW);
    let w = pg.w;
    running(cx, w, &pg.view);
    let (w2, view2, _events2) = open_at(cx, (1000., 700.), crate::theme::Panels::default().text_size);
    running(cx, w2, &view2);
    assert!(runs_in(cx, w, SpinnerStyle::Phosphor) && runs_in(cx, w2, SpinnerStyle::Phosphor), "Phosphor, the default, in both windows");
    find(cx, w, "spinner");
    assert!(drawn(cx, w, "row app-spinner"), "found by its name");
    assert!(drawn(cx, w, "choice spinner = phosphor"), "its value");
    click(cx, w, "dropdown spinner");
    for s in SpinnerStyle::ALL {
        assert!(drawn(cx, w, &format!("option spinner {}", s.key())), "{s:?}: a choice");
        assert!(drawn(cx, w, &format!("spin-{}-preview", s.key())), "{s:?}: drawn at rest beside its name");
    }
    click(cx, w, "option spinner trace");
    assert_eq!(style(), SpinnerStyle::Trace, "applied");
    assert!(drawn(cx, w, "choice spinner = trace") && !drawn(cx, w, "option spinner trace"), "shown; the row closed");
    settle(cx, w2, 8);
    assert!(runs_in(cx, w, SpinnerStyle::Trace), "this window's rail, in Trace");
    assert!(runs_in(cx, w2, SpinnerStyle::Trace) && !runs_in(cx, w2, SpinnerStyle::Phosphor), "the other window's too, at once");
    saved(cx, &pg);
    assert_eq!(relaunch(&pg), SpinnerStyle::Trace, "read back");
    assert!(drawn(cx, w, "saved-at spinner = saved 13:58"), "its receipt: when it was saved");
    // And on: each pick its own.
    click(cx, w, "dropdown spinner");
    click(cx, w, "option spinner lock");
    saved(cx, &pg);
    assert_eq!((style(), relaunch(&pg)), (SpinnerStyle::Lock, SpinnerStyle::Lock));
    for retired in ["shift", "signal"] {
        assert!(!drawn(cx, w, &format!("option spinner {retired}")), "{retired}: retired, not offered");
    }
    crate::settings_saved::set_clock(None);
    set_style(SpinnerStyle::default());
}

/// Nothing saved, the launch's style is the default, Phosphor (Haseeb):
/// the row shows it, unchanged, its meta `default phosphor`, and open,
/// Phosphor is the current choice (its name in the ink). Lock picked is
/// saved as `"lock"` and the next launch keeps it (a saved choice is the
/// user's, the default or not), changed; its ↺ takes the key out and lands
/// on Phosphor, now and at the next launch. Red on the parent: Lock.
#[gpui_kit::test]
fn unset_is_phosphor_a_saved_lock_stays_and_the_reset_lands_on_phosphor(cx: &mut TestAppContext) {
    // As `main.rs` does with nothing saved.
    set_style(SpinnerStyle::resolve(None, None).0);
    let pg = page(cx, "spinner-default", NARROW);
    let w = pg.w;
    assert_eq!(crate::theme::load_value(&pg.home.0, crate::spinner::SETTING), None, "nothing saved");
    assert_eq!((style(), relaunch(&pg)), (SpinnerStyle::Phosphor, SpinnerStyle::Phosphor), "unset: Phosphor");
    find(cx, w, "spinner");
    assert!(drawn(cx, w, "choice spinner = phosphor"), "its value");
    assert!(drawn(cx, w, "default spinner = default phosphor"), "its default");
    assert!(!drawn(cx, w, "changed spinner") && !drawn(cx, w, "reset spinner"), "unset: not changed, nothing to reset");
    click(cx, w, "dropdown spinner");
    let p = cx.update(|cx| crate::theme::palette(cx));
    assert!(drawn(cx, w, &format!("label spinner phosphor {}", hex(p.ink))), "open: Phosphor the current one");
    assert!(!drawn(cx, w, &format!("label spinner lock {}", hex(p.ink))), "open: Lock not");
    click(cx, w, "option spinner lock");
    saved(cx, &pg);
    assert_eq!(crate::theme::load_value(&pg.home.0, crate::spinner::SETTING), Some(serde_json::json!("lock")), "saved by name");
    assert_eq!((style(), relaunch(&pg)), (SpinnerStyle::Lock, SpinnerStyle::Lock), "a saved lock stays Lock");
    assert!(drawn(cx, w, "choice spinner = lock") && drawn(cx, w, "changed spinner"), "set: changed");
    assert!(drawn(cx, w, "default spinner = default phosphor"), "not the default's value");
    assert!(drawn(cx, w, "reset spinner"), "its ↺");
    click(cx, w, "reset spinner");
    saved(cx, &pg);
    assert_eq!(crate::theme::load_value(&pg.home.0, crate::spinner::SETTING), None, "the ↺ unset it: no key");
    assert_eq!((style(), relaunch(&pg)), (SpinnerStyle::Phosphor, SpinnerStyle::Phosphor), "the ↺ lands on Phosphor");
    assert!(drawn(cx, w, "choice spinner = phosphor") && !drawn(cx, w, "changed spinner"), "unset again: Phosphor, not changed");
    set_style(SpinnerStyle::default());
}

/// The find reaches the row by what each family is called and is: its
/// help names all three (not the two retired).
#[gpui_kit::test]
fn the_find_reaches_the_spinner_row_by_a_familys_name(cx: &mut TestAppContext) {
    set_style(SpinnerStyle::Lock);
    let pg = page(cx, "spinner-find", NARROW);
    for q in ["phosphor", "trace", "matrix", "reticle"] {
        find(cx, pg.w, q);
        assert!(drawn(cx, pg.w, "row app-spinner"), "{q}");
    }
    for q in ["signal", "level meter"] {
        find(cx, pg.w, q);
        assert!(!drawn(cx, pg.w, "row app-spinner"), "{q}: retired");
    }
}

/// A style the run set (`$SYNAPS_DESK_SPINNER`): its row read-only, with
/// what pinned it, no button, and a pick (were one made) neither applied
/// nor saved. Red: `pinned()` is false.
#[gpui_kit::test]
fn a_spinner_pinned_by_the_run_is_read_only(cx: &mut TestAppContext) {
    set_style(SpinnerStyle::Trace);
    set_pinned(true);
    let pg = page(cx, "spinner-pin", NARROW);
    let w = pg.w;
    find(cx, w, "spinner");
    assert!(drawn(cx, w, "locked spinner = trace · set by $SYNAPS_DESK_SPINNER for this run"), "its value, and what set it");
    assert!(!drawn(cx, w, "dropdown spinner"), "no button");
    pg.view.update(cx, |v, cx| v.settings_pick(crate::settings_view::Pick::Spinner, "phosphor", cx));
    saved(cx, &pg);
    assert_eq!(style(), SpinnerStyle::Trace, "not applied");
    assert_eq!(crate::theme::load_str(&pg.home.0, crate::spinner::SETTING), None, "nothing saved");
    set_pinned(false);
    set_style(SpinnerStyle::default());
}

/// The open row's three families are stills: at Full, opening them adds
/// no site to the beat layer, and two seconds with them on screen draw no
/// app frame (0 repaints of their own; the demo's own running glyph is the
/// layer's, as before).
#[gpui_kit::test]
fn the_spinner_choices_ask_for_no_frames(cx: &mut TestAppContext) {
    set_style(SpinnerStyle::Lock);
    let pg = page(cx, "spinner-still", NARROW);
    let (w, view) = (pg.w, &pg.view);
    super::motion_level(cx, view, crate::motion::Level::Full);
    // Scrolled to, not found: no field focused (a caret's blink is a timer).
    super::settings_continuity_tests::wheel_to(cx, w, "dropdown spinner");
    let quiet = |cx: &mut TestAppContext| {
        // What Full moves on the page (a scroll, the row's open) lands first.
        super::wait(cx, w, view, 2000);
        let f0 = view.read_with(cx, |v, _| v.fx.frames());
        super::wait(cx, w, view, 2000);
        (view.read_with(cx, |v, _| v.fx.frames()) - f0, view.read_with(cx, |v, _| v.fx.sites().len()))
    };
    let (frames, sites) = quiet(cx);
    assert_eq!(frames, 0, "closed: no app frame");
    click(cx, w, "dropdown spinner");
    assert!(drawn(cx, w, "spin-phosphor-preview"), "open");
    assert_eq!(quiet(cx), (0, sites), "open: no app frame, no site of its own");
}

// ── what the row is drawn in (Shady #121 P2) ──────────────────────────

/// The fill painted last whose bounds are `b`'s: what `b` is drawn on.
fn fill(cx: &mut TestAppContext, w: AnyWindowHandle, b: Bounds<Pixels>) -> Hsla {
    cx.update_window(w, |_, window, _| {
        let k = window.scale_factor();
        let same = |q: &Bounds<ScaledPixels>| {
            (q.origin.x.0 - f32::from(b.origin.x) * k).abs() < 0.5
                && (q.origin.y.0 - f32::from(b.origin.y) * k).abs() < 0.5
                && (q.size.width.0 - f32::from(b.size.width) * k).abs() < 0.5
                && (q.size.height.0 - f32::from(b.size.height) * k).abs() < 0.5
        };
        window.painted_quads().iter().rev().filter(|q| same(&q.bounds)).find_map(|q| q.background.as_solid())
    })
    .expect("the window")
    .unwrap_or_else(|| panic!("nothing painted at {b:?}"))
}

/// The colours painted inside `b` (a preview's quads).
fn inside(cx: &mut TestAppContext, w: AnyWindowHandle, b: Bounds<Pixels>) -> Vec<Hsla> {
    cx.update_window(w, |_, window, _| {
        let k = window.scale_factor();
        // A figure leaves its box by 2 px (NOTES v2: 20 px in the 16 px box).
        let (x0, y0) = ((f32::from(b.origin.x) - 2.) * k - 0.5, (f32::from(b.origin.y) - 2.) * k - 0.5);
        let (x1, y1) = ((f32::from(b.right()) + 2.) * k + 0.5, (f32::from(b.bottom()) + 2.) * k + 0.5);
        window
            .painted_quads()
            .iter()
            .filter(|q| {
                let q = q.bounds;
                q.origin.x.0 >= x0 && q.origin.y.0 >= y0 && (q.origin.x + q.size.width).0 <= x1 && (q.origin.y + q.size.height).0 <= y1
            })
            .filter_map(|q| q.background.as_solid())
            .collect()
    })
    .expect("the window")
}

/// Every colour of `a` is near one of `b`'s, and back.
fn alike(a: &[Hsla], b: &[Hsla]) -> bool {
    use crate::spinner::near;
    a.iter().all(|x| b.iter().any(|y| near(*x, *y))) && b.iter().all(|y| a.iter().any(|x| near(*x, *y)))
}

fn rgb(c: Hsla) -> u32 {
    let c = gpui_kit::Rgba::from(c);
    let b = |v: f32| (v * 255.).round() as u32;
    (b(c.r) << 16) | (b(c.g) << 8) | b(c.b)
}

/// `c` reads on `g` at `floor`.
fn reads(c: Hsla, g: Hsla, floor: f64, what: &str) {
    let r = crate::theme::contrast(rgb(c), rgb(g));
    assert!(r >= floor, "{what}: {} on {} is {r:.2}:1, under {floor}", hex(c), hex(g));
}

/// `sel`'s place, painted this frame.
fn at(cx: &mut TestAppContext, w: AnyWindowHandle, sel: &str) -> Bounds<Pixels> {
    painted(cx, w, sel).unwrap_or_else(|| panic!("{sel}: not painted"))
}

/// The page in `theme` (`raw`) with `accent` (as its picker applies one).
fn themed(
    cx: &mut TestAppContext,
    w: AnyWindowHandle,
    theme: &str,
    raw: crate::palettes::Raw,
    accent: Option<u32>,
) -> crate::theme::Palette {
    cx.update(|cx| {
        let text = cx.global::<crate::theme::Scheme>().choice.text;
        crate::theme::apply(crate::theme::Choice { theme: theme.into(), raw, accent, text }, cx);
    });
    settle(cx, w, 8);
    cx.update(|cx| crate::theme::palette(cx))
}

/// A spinner choice's preview as painted (`spin-<style>-preview`) is the
/// style's preview (`spinner::preview_pose`) mixed on the ground it is
/// painted on now (selected or not, at rest, hovered or pressed), and its
/// brightest stroke reads there as the window painted it: the window's
/// quads in the mark, each at its own alpha over the ground (Shady #128
/// P2), worked out here, not by the unit tests' helper.
fn preview_on(cx: &mut TestAppContext, w: AnyWindowHandle, s: SpinnerStyle, g: Hsla, p: &crate::theme::Palette, what: &str) {
    let sel = format!("spin-{}-preview", s.key());
    let b = at(cx, w, &sel);
    let painted = inside(cx, w, b);
    let (strokes, all) = crate::settings_controls::tests::preview(s, p.ctl_mark, g);
    let quads: Vec<Hsla> = {
        let mut rec = crate::spinner::Recorder::new(1.);
        crate::spinner::preview_pose(s, &mut rec, crate::spinner::LIFE, crate::spinner::Ink { mark: p.ctl_mark, ground: g });
        rec.prims.iter().filter(|x| matches!(x, crate::spinner::Prim::Quad(..))).map(|x| x.color()).collect()
    };
    assert!(alike(&painted, &quads), "{what}: {sel} is not its preview mixed on {}: painted {painted:?}, its preview {quads:?}", hex(g));
    assert!(!all.is_empty() && !strokes.is_empty(), "{what}: {sel} draws its strokes");
    let (m, f) = (gpui_kit::Rgba::from(p.ctl_mark), gpui_kit::Rgba::from(g));
    let shown: Vec<(f32, Hsla)> = painted
        .iter()
        .map(|c| gpui_kit::Rgba::from(*c))
        .filter(|c| (c.r - m.r).abs() < 0.01 && (c.g - m.g).abs() < 0.01 && (c.b - m.b).abs() < 0.01)
        .map(|c| {
            let o = |v: f32, u: f32| u + (v - u) * c.a;
            (c.a, Hsla::from(gpui_kit::Rgba { r: o(c.r, f.r), g: o(c.g, f.g), b: o(c.b, f.b), a: 1. }))
        })
        .collect();
    let r = |c: Hsla| crate::theme::contrast(rgb(c), rgb(g));
    let best = shown.iter().map(|s| s.1).max_by(|a, b| r(*a).total_cmp(&r(*b)));
    let best = best.unwrap_or_else(|| panic!("{what}: {sel} paints nothing in the mark ({}): {painted:?}", hex(p.ctl_mark)));
    let all: Vec<(f32, String)> = shown.iter().map(|s| (s.0, hex(s.1))).collect();
    reads(best, g, crate::theme::MARK, &format!("{what}: {sel}'s brightest stroke as painted (alpha, shows: {all:?})"));
}

/// The Spinner row in `theme` with `accent` reads (Shady #121 P2): its
/// value (and `▾`) on the button's ground, at rest and hovered; open, each
/// choice's name on its ground (the current one's ink on `raised`, the
/// others' at rest, the hovered one's, the pressed one's) and its preview
/// mixed on the ground it is painted on, its strokes at `MARK`. And the
/// row the button and the choices came from (Text size) reads as well.
fn the_row_reads(cx: &mut TestAppContext, theme: &str, accent: Option<u32>) {
    let raw = crate::theme::builtin(theme).expect("a built-in").1;
    the_row_reads_in(cx, theme, raw, accent);
}

/// [`the_row_reads`], in `theme` as `raw`.
fn the_row_reads_in(cx: &mut TestAppContext, theme: &str, raw: crate::palettes::Raw, accent: Option<u32>) {
    use crate::settings_controls::{Under, ground};
    use crate::theme::TEXT;
    set_style(SpinnerStyle::Lock);
    let pg = page(cx, &format!("spinner-reads-{theme}"), NARROW);
    let w = pg.w;
    let p = themed(cx, w, theme, raw, accent);
    find(cx, w, "spinner");
    // Closed: the value, in `ctl_fg` (its afterglow over), `▾` dim.
    let b = at(cx, w, "dropdown spinner");
    assert!(drawn(cx, w, &format!("fg spinner {} {}", hex(p.ctl_fg), hex(p.ctl_dim))), "{theme}: the value in ctl_fg, ▾ in ctl_dim");
    for (u, how) in [(Under::Rest, "at rest"), (Under::Hover, "hovered")] {
        if u == Under::Hover {
            mouse(cx, w, b.center(), false);
            settle(cx, w, 8);
        }
        let g = fill(cx, w, b);
        assert!(
            crate::spinner::near(g, ground(&p, false, u)),
            "{theme}: the button {how} on {}, not {}",
            hex(g),
            hex(ground(&p, false, u))
        );
        reads(p.ctl_fg, g, TEXT, &format!("{theme}: the value {how}"));
        reads(p.ctl_dim, g, TEXT, &format!("{theme}: ▾ {how}"));
    }
    click(cx, w, "dropdown spinner");
    mouse(cx, w, gpui_kit::point(gpui_kit::px(4.), gpui_kit::px(4.)), false);
    settle(cx, w, 8);
    // Open, at rest: Lock the current one.
    for s in SpinnerStyle::ALL {
        let on = s == SpinnerStyle::Lock;
        let fg = if on { p.ink } else { p.ctl_fg };
        let b = at(cx, w, &format!("option spinner {}", s.key()));
        let g = fill(cx, w, b);
        let want = ground(&p, on, Under::Rest);
        assert!(crate::spinner::near(g, want), "{theme}: {s:?} on {}, not {}", hex(g), hex(want));
        assert!(drawn(cx, w, &format!("label spinner {} {}", s.key(), hex(fg))), "{theme}: {s:?}'s name in {}", hex(fg));
        reads(fg, g, TEXT, &format!("{theme}: {s:?}'s name"));
        preview_on(cx, w, s, g, &p, &format!("{theme}: {s:?} at rest"));
    }
    // Hovered, then pressed (held: not picked): Trace, whose track is its
    // faintest stroke (26 %), the one its ground shows through most; and
    // Phosphor, whose cells are lit by shares (Shady #128 P2).
    for s in [SpinnerStyle::Trace, SpinnerStyle::Phosphor] {
        let opt = format!("option spinner {}", s.key());
        if !drawn(cx, w, &opt) {
            click(cx, w, "dropdown spinner");
            mouse(cx, w, gpui_kit::point(gpui_kit::px(4.), gpui_kit::px(4.)), false);
            settle(cx, w, 8);
        }
        let tr = at(cx, w, &opt);
        mouse(cx, w, tr.center(), false);
        settle(cx, w, 8);
        let g = fill(cx, w, tr);
        assert!(crate::spinner::near(g, ground(&p, false, Under::Hover)), "{theme}: {s:?} hovered on {}", hex(g));
        reads(p.ctl_fg, g, TEXT, &format!("{theme}: a hovered name"));
        preview_on(cx, w, s, g, &p, &format!("{theme}: {s:?} hovered"));
        let ev = gpui_kit::MouseDownEvent {
            button: gpui_kit::MouseButton::Left,
            position: tr.center(),
            modifiers: gpui_kit::Modifiers::default(),
            click_count: 1,
            first_mouse: false,
        };
        super::settings_continuity_tests::input(cx, w, gpui_kit::PlatformInput::MouseDown(ev));
        settle(cx, w, 8);
        let g = fill(cx, w, tr);
        assert!(crate::spinner::near(g, ground(&p, false, Under::Press)), "{theme}: {s:?} pressed on {}", hex(g));
        reads(p.ctl_fg, g, TEXT, &format!("{theme}: a pressed name"));
        preview_on(cx, w, s, g, &p, &format!("{theme}: {s:?} pressed"));
        // Let go off it: nothing picked.
        mouse(cx, w, gpui_kit::point(gpui_kit::px(4.), gpui_kit::px(4.)), true);
        let ev = gpui_kit::MouseUpEvent {
            button: gpui_kit::MouseButton::Left,
            position: gpui_kit::point(gpui_kit::px(4.), gpui_kit::px(4.)),
            modifiers: gpui_kit::Modifiers::default(),
            click_count: 1,
        };
        super::settings_continuity_tests::input(cx, w, gpui_kit::PlatformInput::MouseUp(ev));
        settle(cx, w, 8);
        assert_eq!(style(), SpinnerStyle::Lock, "{theme}: let go elsewhere, not picked");
    }
    // Phosphor picked, then the choices again: it the current one, on
    // `raised`.
    if !drawn(cx, w, "option spinner phosphor") {
        click(cx, w, "dropdown spinner");
    }
    click(cx, w, "option spinner phosphor");
    saved(cx, &pg);
    assert_eq!(style(), SpinnerStyle::Phosphor, "{theme}: picked");
    click(cx, w, "dropdown spinner");
    mouse(cx, w, gpui_kit::point(gpui_kit::px(4.), gpui_kit::px(4.)), false);
    settle(cx, w, 8);
    let ph = at(cx, w, "option spinner phosphor");
    let g = fill(cx, w, ph);
    assert!(crate::spinner::near(g, ground(&p, true, Under::Rest)), "{theme}: Phosphor selected on {}", hex(g));
    assert!(drawn(cx, w, &format!("label spinner phosphor {}", hex(p.ink))), "{theme}: Phosphor's name in the ink");
    preview_on(cx, w, SpinnerStyle::Phosphor, g, &p, &format!("{theme}: Phosphor selected"));
    set_style(SpinnerStyle::Lock);
    // The row whose button and choices these are: Text size.
    find(cx, w, "text size");
    let b = at(cx, w, "dropdown text-size");
    reads(p.ctl_fg, fill(cx, w, b), TEXT, &format!("{theme}: text size's value"));
    click(cx, w, "dropdown text-size");
    let now = cx.update(|cx| cx.global::<crate::theme::Scheme>().choice.text).to_string();
    for t in crate::theme::TEXT_STEPS {
        let (t, on) = (t.to_string(), t.to_string() == now);
        let fg = if on { p.ink } else { p.ctl_fg };
        let b = at(cx, w, &format!("option text-size {t}"));
        let g = fill(cx, w, b);
        assert!(drawn(cx, w, &format!("label text-size {t} {}", hex(fg))), "{theme}: text size {t} in {}", hex(fg));
        reads(fg, g, TEXT, &format!("{theme}: text size {t}"));
    }
}

#[gpui_kit::test]
fn the_spinner_row_reads_in_paper(cx: &mut TestAppContext) {
    the_row_reads(cx, "paper", None);
}

/// Gruvbox: its code surface is lighter than the selected row; MILITECH's
/// gold, the accent's mark there.
#[gpui_kit::test]
fn the_spinner_row_reads_in_gruvbox_with_an_accent(cx: &mut TestAppContext) {
    the_row_reads(cx, "gruvbox", Some(0xf4b400));
}

#[gpui_kit::test]
fn the_spinner_row_reads_in_night_city(cx: &mut TestAppContext) {
    the_row_reads(cx, "night-city", None);
}

/// A theme of the user's whose prose reads on its canvas, not on its code
/// (`settings_controls::tests::user_theme`): the names, the value and Text
/// size's choices in `ctl_fg`, lifted off the prose (round 2's mutations
/// that drew them in `prose` passed every built-in theme).
#[gpui_kit::test]
fn the_spinner_row_reads_in_a_user_theme(cx: &mut TestAppContext) {
    let raw = crate::settings_controls::tests::user_theme();
    let r = crate::theme::resolve(&raw, None).0;
    assert_ne!(r.ctl_fg, r.prose, "its controls' labels are not its prose");
    the_row_reads_in(cx, "a-theme-file", raw, None);
}
