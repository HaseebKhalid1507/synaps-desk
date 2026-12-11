//! Agent pages, R3 optimisation step B: a page's kept text
//! ([`crate::page_text`]), held to Shady's B preconditions
//! (`review-pr-desk159-shady.md`, "Diagnostic and experiment C", §5) and
//! SPEC §8.4's retained-text row (approved 2026-12-10, card cdo0paz).
//!
//! Shapes are counted where they happen: the platform text system's
//! `layout_line` ([`Counting`]), what GPUI's line cache calls on a miss.
//! B's own counts ([`page_text::Counts`]) say what it took and what it
//! asked for; the platform's say what was really shaped.

use std::collections::HashMap;
use std::rc::Rc;
use std::sync::{Arc, Mutex};

use gpui_kit::component::{Theme, ThemeMode};
use gpui_kit::{
    AnyWindowHandle, AppContext as _, Bounds, Context, DevicePixels, Div, Entity, Font, FontFallbacks, FontFeatures, FontId, FontMetrics,
    FontRun, FontWeight, GlyphId, Hsla, IntoElement, LineLayout, NoopTextSystem, ParentElement as _, Pixels, PlatformTextSystem, Render,
    RenderGlyphParams, ShapedGlyph, ShapedRun, SharedString, Size, Styled as _, TestAppContext, TextRenderingMode, Window, WindowHandle,
    div, hsla, px,
};

use super::keys_tests::press;
use super::page_gate_tests::{Pg, app_frame, close, open_page, page_window, value};
use super::settings_continuity_tests::Page as Win;
use super::settle;
use crate::fonts::{self, TextPx as _};
use crate::motion::Motion;
use crate::page::{self as pages, BLOCKS, ROWS, TextProbe};
use crate::page_text::{
    self, Counts, HIDDEN, PAGE_OWN, PAGE_PEAK, PAGE_STEADY, PageText, TURNOVER, WINDOW_OWN, WINDOW_PEAK, WINDOW_STEADY, WindowText,
};

// ── the platform's shapes, counted ────────────────────────────────────

/// The test platform's text system, each line it lays out (a shape GPUI's
/// cache didn't have) counted by its text.
pub(super) struct Counting {
    inner: Arc<dyn PlatformTextSystem>,
    shaped: Mutex<HashMap<String, u64>>,
}

impl Counting {
    pub(super) fn over(inner: Arc<dyn PlatformTextSystem>) -> Self {
        Counting { inner, shaped: Mutex::default() }
    }

    /// Lines shaped whose text is one of `texts`.
    pub(super) fn of<S: AsRef<str>>(&self, texts: &[S]) -> u64 {
        let m = self.shaped.lock().expect("the counts");
        texts.iter().map(|t| m.get(t.as_ref()).copied().unwrap_or(0)).sum()
    }

    /// Every line shaped.
    pub(super) fn all(&self) -> u64 {
        self.shaped.lock().expect("the counts").values().sum()
    }
}

impl PlatformTextSystem for Counting {
    fn add_fonts(&self, fonts: Vec<std::borrow::Cow<'static, [u8]>>) -> anyhow::Result<()> {
        self.inner.add_fonts(fonts)
    }
    fn all_font_names(&self) -> Vec<String> {
        self.inner.all_font_names()
    }
    fn font_id(&self, descriptor: &Font) -> anyhow::Result<FontId> {
        self.inner.font_id(descriptor)
    }
    fn prewarm_fonts(&self, font_ids: &[FontId]) {
        self.inner.prewarm_fonts(font_ids)
    }
    fn font_metrics(&self, font_id: FontId) -> FontMetrics {
        self.inner.font_metrics(font_id)
    }
    fn typographic_bounds(&self, font_id: FontId, glyph_id: GlyphId) -> anyhow::Result<Bounds<f32>> {
        self.inner.typographic_bounds(font_id, glyph_id)
    }
    fn advance(&self, font_id: FontId, glyph_id: GlyphId) -> anyhow::Result<Size<f32>> {
        self.inner.advance(font_id, glyph_id)
    }
    fn glyph_for_char(&self, font_id: FontId, ch: char) -> Option<GlyphId> {
        self.inner.glyph_for_char(font_id, ch)
    }
    fn glyph_raster_bounds(&self, params: &RenderGlyphParams) -> anyhow::Result<Bounds<DevicePixels>> {
        self.inner.glyph_raster_bounds(params)
    }
    fn rasterize_glyph(
        &self,
        params: &RenderGlyphParams,
        raster_bounds: Bounds<DevicePixels>,
    ) -> anyhow::Result<(Size<DevicePixels>, Vec<u8>)> {
        self.inner.rasterize_glyph(params, raster_bounds)
    }
    fn layout_line(&self, text: &str, font_size: Pixels, runs: &[FontRun]) -> LineLayout {
        *self.shaped.lock().expect("the counts").entry(text.to_string()).or_default() += 1;
        self.inner.layout_line(text, font_size, runs)
    }
    fn recommended_rendering_mode(&self, font_id: FontId, font_size: Pixels) -> TextRenderingMode {
        self.inner.recommended_rendering_mode(font_id, font_size)
    }
    fn glyph_dilation_for_color(&self, color: Hsla) -> u8 {
        self.inner.glyph_dilation_for_color(color)
    }
}

/// `f` in a test app whose text system's shapes are counted.
fn shapes(name: &'static str, f: fn(&mut TestAppContext, &Counting)) {
    gpui_kit::run_test(
        1,
        &[],
        0,
        &mut |dispatcher, _| {
            let text = Arc::new(Counting::over(Arc::new(NoopTextSystem)));
            let mut cx = TestAppContext::build_with_text_system(dispatcher.clone(), Some(name), text.clone());
            f(&mut cx, &text);
            cx.run_until_parked();
            cx.update(|cx| {
                cx.background_executor().forbid_parking();
                cx.quit();
            });
            cx.run_until_parked();
        },
        None,
    );
}

// ── a page's rows ─────────────────────────────────────────────────────

/// The page's kept text, and its window's.
fn kept(cx: &mut TestAppContext, p: &Pg) -> (Rc<PageText>, Rc<WindowText>) {
    (p.page.read_with(cx, |pg, _| pg.text.clone().expect("its kept text")), p.view().read_with(cx, |v, _| v.page_text.clone()))
}

/// Every block's rows as drawn now.
fn texts(cx: &mut TestAppContext, page: &Entity<pages::Page>) -> Vec<SharedString> {
    page.read_with(cx, |pg, cx| pg.blocks.iter().enumerate().flat_map(|(i, b)| pages::rows_of(i, b.read(cx).value)).collect())
}

const KEPT: usize = BLOCKS * (ROWS + 1);

/// Usage on screen (the page hidden), then `n` of the app's frames.
fn away(cx: &mut TestAppContext, p: &Win, n: usize) {
    press(cx, p.w, crate::views::view_keys(cfg!(target_os = "macos"), cfg!(target_os = "linux")).1);
    settle(cx, p.w, 8);
    assert_eq!(p.view.read_with(cx, |v, _| v.model.tabs.view()), Some(crate::tabs::Kind::Usage), "Usage on screen");
    others(cx, p, n);
}

/// `n` of the app's frames.
fn others(cx: &mut TestAppContext, p: &Win, n: usize) {
    for _ in 0..n {
        app_frame(cx, &p.view);
        settle(cx, p.w, 4);
    }
}

/// The window's page dropped (closed: no page in it), and `n` frames.
fn drop_page(cx: &mut TestAppContext, p: &Win, n: usize) {
    p.view.update(cx, |v, cx| {
        v.page = None;
        cx.notify();
    });
    others(cx, p, n);
}

/// The grid drawn fresh, nothing in it changed.
fn fresh(cx: &mut TestAppContext, p: &Pg) {
    let grid = p.page.read_with(cx, |pg, _| pg.grid.clone());
    grid.update(cx, |_, cx| cx.notify());
    settle(cx, p.w(), 4);
}

/// The window's and the page's charges within the envelope.
fn within(page: &PageText, w: &WindowText, what: &str) {
    assert!(page.live() <= PAGE_STEADY, "{what}: the page keeps {} > {PAGE_STEADY}", page.live());
    assert!(page.peak() <= PAGE_PEAK, "{what}: the page's peak {} > {PAGE_PEAK}", page.peak());
    assert!(w.live() <= WINDOW_STEADY, "{what}: the window keeps {} > {WINDOW_STEADY}", w.live());
    assert!(w.peak() <= WINDOW_PEAK, "{what}: the window's peak {} > {WINDOW_PEAK}", w.peak());
}

// ── the kept page ─────────────────────────────────────────────────────

/// A page made and never drawn keeps nothing and shapes nothing (SPEC
/// §8.4: a page never shown is its index row; B shapes nothing in the
/// background).
#[test]
fn b_a_page_never_drawn_keeps_nothing() {
    shapes("b_a_page_never_drawn_keeps_nothing", |cx, shaped| {
        let pg = super::settings_continuity_tests::window(cx, "b-never", (1440., 900.));
        let page = cx
            .update_window(pg.w, |_, window, cx| {
                pg.view.update(cx, |v, cx| {
                    let page = pages::Page::make(v.fx.clone(), &v.page_text, BLOCKS, window, cx);
                    v.page = Some(page.clone());
                    cx.notify();
                    page
                })
            })
            .expect("the window");
        settle(cx, pg.w, 8);
        let rows = texts(cx, &page);
        let (text, w) =
            (page.read_with(cx, |p, _| p.text.clone().expect("its kept text")), pg.view.read_with(cx, |v, _| v.page_text.clone()));
        assert_eq!((text.rows(), text.live(), w.live()), (0, PAGE_OWN, w.fixed()), "nothing kept but its own block");
        assert_eq!(text.counts(), Counts::default(), "nothing asked for");
        assert_eq!(shaped.of(&rows), 0, "no block row shaped");
    });
}

/// The page's first show shapes each block row once and keeps it; the
/// page within its 256 KiB.
#[test]
fn b_the_first_show_shapes_each_row_once_and_keeps_it() {
    shapes("b_the_first_show_shapes_each_row_once_and_keeps_it", |cx, shaped| {
        let p = page_window(cx, "b-first", (1440., 900.), BLOCKS);
        let (text, w) = kept(cx, &p);
        let rows = texts(cx, &p.page);
        let c = text.counts();
        eprintln!(
            "B-FIRST: {c:?}; kept {} rows, {} bytes ({} a row); window {}",
            text.rows(),
            text.live(),
            text.live() / KEPT.max(1),
            w.live()
        );
        assert_eq!(text.rows(), KEPT, "every block row kept");
        assert_eq!(c.misses, KEPT as u64, "each row asked for once");
        assert_eq!(c.refused, 0, "none refused");
        for r in &rows {
            assert_eq!(shaped.of(&[r]), 1, "{r:?} shaped once");
        }
        within(&text, &w, "first show");
    });
}

/// A fresh layout of rows unchanged, after many of the app's frames: B
/// takes every row and asks GPUI's cache for none. B off, the platform
/// shapes none of them either: while the page is on screen GPUI carries
/// a replayed view's layouts from frame to frame (`reuse_layouts`), so B
/// saves no shaping here, only GPUI's cache lookups.
#[test]
fn b_a_fresh_layout_of_unchanged_rows_shapes_none() {
    shapes("b_a_fresh_layout_of_unchanged_rows_shapes_none", |cx, shaped| {
        let p = page_window(cx, "b-unchanged", (1440., 900.), BLOCKS);
        let (text, _) = kept(cx, &p);
        let rows = texts(cx, &p.page);
        for retain in [true, false] {
            p.page.read_with(cx, |pg, _| pg.gate.retain.set(retain));
            fresh(cx, &p);
            others(cx, &p.pg, 10);
            let (c0, s0) = (text.counts(), shaped.of(&rows));
            fresh(cx, &p);
            let (c, s) = (text.counts().since(&c0), shaped.of(&rows) - s0);
            eprintln!("B-UNCHANGED retain {retain}: {c:?}, {s} block rows shaped");
            if retain {
                assert_eq!((c.hits, c.misses, s), (KEPT as u64, 0, 0), "kept: every row taken, none shaped");
            } else {
                assert_eq!((c.hits, c.misses, s), (0, 0, 0), "B off: nothing asked of B, GPUI's cache had every row");
            }
        }
    });
}

/// The kept page shown again after Usage and many of the app's frames
/// (`page:switch`, B's target) shapes no block row; B off, every one.
#[test]
fn b_the_kept_page_shown_again_shapes_no_block_row() {
    shapes("b_the_kept_page_shown_again_shapes_no_block_row", |cx, shaped| {
        let p = page_window(cx, "b-switch", (1440., 900.), BLOCKS);
        let (text, w) = kept(cx, &p);
        let rows = texts(cx, &p.page);
        for retain in [true, false] {
            p.page.read_with(cx, |pg, _| pg.gate.retain.set(retain));
            fresh(cx, &p);
            let live = text.live();
            away(cx, &p.pg, 20);
            assert!(!text.shown(), "hidden");
            if retain {
                assert_eq!(text.live(), live, "kept while hidden");
            }
            let (c0, s0) = (text.counts(), shaped.of(&rows));
            open_page(cx, &p.pg, BLOCKS);
            assert!(text.shown(), "shown");
            let (c, s) = (text.counts().since(&c0), shaped.of(&rows) - s0);
            eprintln!("B-SWITCH retain {retain}: {c:?}, {s} block rows shaped; kept {} bytes, window {}", text.live(), w.live());
            if retain {
                assert_eq!((c.misses, s), (0, 0), "kept: no row shaped");
                assert!(c.hits >= KEPT as u64, "every row taken: {c:?}");
            } else {
                assert_eq!(s, KEPT as u64, "B off: every row shaped again");
            }
        }
    });
}

/// One block's value: its rows shaped and kept, every other row taken;
/// the old rows retiring until GPUI lets them go, then freed.
#[test]
fn b_one_changed_block_shapes_only_its_rows() {
    shapes("b_one_changed_block_shapes_only_its_rows", |cx, shaped| {
        let p = page_window(cx, "b-one-block", (1440., 900.), BLOCKS);
        let (text, w) = kept(cx, &p);
        others(cx, &p.pg, 10);
        let old = text.layouts();
        let (c0, s0, live) = (text.counts(), shaped.all(), text.live());
        value(cx, &p.page, 7);
        cx.run_until_parked();
        cx.update_window(p.w(), |_, window, cx| window.simulate_next_frame(cx)).expect("the window");
        cx.run_until_parked();
        let c = text.counts().since(&c0);
        let mine = pages::rows_of(7, 1);
        assert_eq!((c.misses, c.released), ((ROWS + 1) as u64, (ROWS + 1) as u64), "block 7's rows: {c:?}");
        assert_eq!(c.hits, (KEPT - ROWS - 1) as u64, "every other row taken: {c:?}");
        assert_eq!(shaped.of(&mine), (ROWS + 1) as u64, "block 7's new rows shaped once");
        assert_eq!(shaped.all() - s0, (ROWS + 1) as u64, "nothing else shaped on the page's account (the app shaped nothing new)");
        assert!(text.retiring() > 0, "the old rows retiring");
        settle(cx, p.w(), 8);
        others(cx, &p.pg, TURNOVER as usize + 1);
        assert_eq!((text.retiring(), w.retiring()), (0, 0), "let go of");
        // Block 7's old layouts freed, but one another kept row shares (row
        // 0 at value 0 is "00   7919    0" in every block: GPUI's cache gave
        // each the same layout).
        let now: Vec<*const LineLayout> = text.layouts().iter().filter_map(|l| l.upgrade()).map(|l| Arc::as_ptr(&l)).collect();
        let (mut freed, mut shared) = (0, 0);
        for l in &old {
            match l.upgrade() {
                None => freed += 1,
                Some(l) if now.contains(&Arc::as_ptr(&l)) => shared += 1,
                Some(_) => {}
            }
        }
        assert_eq!(freed + shared, old.len(), "every old layout freed, or another kept row's: {freed} freed, {shared} shared");
        assert!(freed >= ROWS, "block 7's own old layouts freed: {freed}");
        assert!(text.live().abs_diff(live) < 2048, "the page's charge back to about what it was: {live} → {}", text.live());
        within(&text, &w, "one block");
    });
}

/// A page closed: its rows released and, within a few draws, let go of
/// (window back to nothing, every layout freed); a page made again starts
/// with nothing of the last one's (its first show asks for every row).
#[test]
fn b_a_closed_page_lets_go_and_a_new_one_starts_empty() {
    shapes("b_a_closed_page_lets_go_and_a_new_one_starts_empty", |cx, _| {
        let Pg { pg, page } = page_window(cx, "b-close", (1440., 900.), BLOCKS);
        let (text, w) =
            (page.read_with(cx, |p, _| p.text.clone().expect("its kept text")), pg.view.read_with(cx, |v, _| v.page_text.clone()));
        let held = text.layouts();
        assert_eq!(held.len(), KEPT, "kept");
        away(cx, &pg, 0);
        drop((text, page));
        drop_page(cx, &pg, 0);
        let mut draws = 0;
        while (w.live() > w.fixed() || w.retiring() > 0 || held.iter().any(|l| l.strong_count() > 0)) && draws < 10 {
            others(cx, &pg, 1);
            draws += 1;
        }
        eprintln!("B-CLOSE: let go of within {draws} draws");
        assert_eq!((w.live(), w.retiring()), (WINDOW_OWN, 0), "the window keeps nothing but its own block");
        assert!(held.iter().all(|l| l.strong_count() == 0), "every layout freed");
        assert!(draws <= TURNOVER as usize + 2, "within a bounded turnover: {draws} draws");
        let page = open_page(cx, &pg, BLOCKS);
        let text = page.read_with(cx, |p, _| p.text.clone().expect("its kept text"));
        let c = text.counts();
        assert_eq!((c.hits, c.misses), (0, KEPT as u64), "the new page asked for every row: {c:?}");
        close(cx, Pg { pg, page });
    });
}

/// Two windows: each its own pages' sum. A scale change in one purges its
/// page (kept again at the next layout), not the other's.
#[test]
fn b_windows_are_apart_and_a_scale_change_purges() {
    shapes("b_windows_are_apart_and_a_scale_change_purges", |cx, _| {
        let a = page_window(cx, "b-win-a", (1440., 900.), BLOCKS);
        let b = page_window(cx, "b-win-b", (1440., 900.), BLOCKS);
        let ((ta, wa), (tb, wb)) = (kept(cx, &a), kept(cx, &b));
        assert!(!Rc::ptr_eq(&wa, &wb), "a window's own sum");
        assert_eq!(
            (wa.live() - wa.fixed(), wb.live() - wb.fixed()),
            (ta.live() - PAGE_OWN, tb.live() - PAGE_OWN),
            "each window holds its own page's"
        );
        let (ca, cb) = (ta.counts(), tb.counts());
        cx.simulate_window_scale_factor_change(a.w(), 1.);
        settle(cx, a.w(), 8);
        others(cx, &a.pg, 2);
        others(cx, &b.pg, 2);
        let (da, db) = (ta.counts().since(&ca), tb.counts().since(&cb));
        eprintln!("B-SCALE: a {da:?}, b {db:?}");
        assert_eq!(da.purged, 1, "a's page purged");
        assert_eq!(da.misses, KEPT as u64, "a's rows asked for again at the new scale");
        assert_eq!(ta.rows(), KEPT, "and kept");
        assert_eq!((db.purged, db.misses), (0, 0), "b's untouched");
        assert_eq!(tb.rows(), KEPT, "b keeps its rows");
    });
}

/// The font database changed (the app's fonts added again): every page
/// purged, its rows shaped again (GPUI cleared its cache too).
#[test]
fn b_a_font_change_purges() {
    shapes("b_a_font_change_purges", |cx, shaped| {
        let p = page_window(cx, "b-fonts", (1440., 900.), BLOCKS);
        let (text, _) = kept(cx, &p);
        let rows = texts(cx, &p.page);
        let (c0, s0) = (text.counts(), shaped.of(&rows));
        let g0 = cx.update(|cx| crate::fonts::generation(cx));
        cx.update(crate::fonts::register);
        assert_eq!(cx.update(|cx| crate::fonts::generation(cx)), g0 + 1, "the generation moved");
        fresh(cx, &p);
        let (c, s) = (text.counts().since(&c0), shaped.of(&rows) - s0);
        assert_eq!(c.purged, 1, "purged: {c:?}");
        assert_eq!((c.hits, c.misses), (0, KEPT as u64), "every row asked for again: {c:?}");
        assert_eq!(s, KEPT as u64, "and shaped again");
    });
}

/// The app's only add to the font database is [`crate::fonts::register`]:
/// [`crate::fonts::generation`] counts every one.
#[test]
fn b_the_font_generation_sees_every_add() {
    let src = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    // A call of the app's text system's add (a platform text system's own
    // method, delegated by a test's, isn't one).
    let needle = concat!(".add_", "fonts(");
    let mut at = Vec::new();
    for e in std::fs::read_dir(&src).expect("the sources") {
        let path = e.expect("an entry").path();
        if path.extension().is_some_and(|x| x == "rs") {
            let s = std::fs::read_to_string(&path).expect("a source");
            for (n, l) in s.lines().enumerate() {
                let l = l.trim_start();
                if l.contains(needle) && !l.starts_with("//") && !l.contains("self.inner.") {
                    at.push(format!("{}:{}", path.file_name().unwrap().to_string_lossy(), n + 1));
                }
            }
        }
    }
    assert_eq!(at.len(), 1, "one add to the font database: {at:?}");
    assert!(at[0].starts_with("fonts.rs:"), "fonts::register's: {at:?}");
}

// ── each key and paint input, on a probe ──────────────────────────────

/// The kit's setup a page's window needs (as the app's test windows).
fn kit(cx: &mut TestAppContext) {
    cx.update(|cx| {
        gpui_kit::init(cx);
        Theme::change(ThemeMode::Dark, None, cx);
        crate::fonts::register(cx);
        let (theme, raw, _, _) = crate::theme::resolve_theme(None, None, None, None, None);
        let text = crate::theme::Panels::default().text_size;
        crate::theme::apply(crate::theme::Choice { theme, raw, accent: None, text }, cx);
    });
}

/// A probe of `blocks` in a 600 × 900 window, drawn.
fn probe(cx: &mut TestAppContext, blocks: Vec<Vec<SharedString>>) -> (WindowHandle<TextProbe>, Entity<TextProbe>, Rc<WindowText>) {
    let text = WindowText::new();
    let t = text.clone();
    let w = cx.add_window(move |window, _| TextProbe::new(window, &t, blocks));
    let e = w.root(cx).expect("the probe");
    draw(cx, w.into());
    (w, e, text)
}

/// A probe's style over its surface's.
type Restyle = Rc<dyn Fn(Div) -> Div>;

/// One draw of the window, its root laid out again.
fn draw(cx: &mut TestAppContext, w: AnyWindowHandle) {
    cx.run_until_parked();
    cx.update_window(w, |_, window, cx| {
        window.refresh();
        window.simulate_next_frame(cx)
    })
    .expect("the window");
    cx.run_until_parked();
}

fn rows(b: usize, n: usize, len: usize) -> Vec<SharedString> {
    (0..n).map(|r| SharedString::from(format!("{b:02}.{r:02} {}", "x".repeat(len)))).collect()
}

/// The probe restyled (`f` over its surface), drawn; what B did.
fn restyle(cx: &mut TestAppContext, w: &WindowHandle<TextProbe>, e: &Entity<TextProbe>, f: impl Fn(Div) -> Div + 'static) -> Counts {
    let t = e.read_with(cx, |p, _| p.kept.clone().expect("kept"));
    let c0 = t.counts();
    e.update(cx, |p, _| p.styled = Rc::new(f));
    draw(cx, (*w).into());
    t.counts().since(&c0)
}

/// Each shaping input of the key misses every row; each paint input
/// (colour, line height) misses none and is painted at once; a row's text
/// misses that row; a decoration or an alignment releases the rows and
/// shapes them GPUI's way, kept again when plain.
#[test]
fn b_every_input_invalidates_or_is_painted_fresh() {
    shapes("b_every_input_invalidates_or_is_painted_fresh", |cx, _| {
        kit(cx);
        let blocks: Vec<Vec<SharedString>> = (0..3).map(|b| rows(b, 4, 8)).collect();
        let n = 12u64;
        let (w, e, _) = probe(cx, blocks);
        let (t, gate) = e.read_with(cx, |p, _| (p.kept.clone().expect("kept"), p.gate.clone()));
        assert_eq!((t.rows(), t.counts().misses), (12, 12), "kept");
        let same = restyle(cx, &w, &e, |d| d);
        assert_eq!((same.hits, same.misses), (n, 0), "unchanged: taken");
        let family = |f: &'static str| move |d: Div| d.font_family(f);
        let misses: [(&str, Restyle); 7] = [
            ("family", Rc::new(family("Hybrid Mono"))),
            ("weight", Rc::new(|d: Div| d.font_weight(FontWeight::BOLD))),
            ("style", Rc::new(|d: Div| d.italic())),
            ("size", Rc::new(|d: Div| d.text_px(13.))),
            ("features", Rc::new(|d: Div| fonts::font_features(d, Some(FontFeatures(Arc::new(vec![("calt".into(), 0)]))), None))),
            ("fallbacks", Rc::new(|d: Div| fonts::font_features(d, None, Some(FontFallbacks::from_fonts(vec!["Hybrid Sans".into()]))))),
            ("rem", Rc::new(|d: Div| fonts::text_rems(d, 0.8))),
        ];
        for (what, f) in misses {
            let f2 = f.clone();
            let c = restyle(cx, &w, &e, move |d| f2(d));
            assert_eq!((c.hits, c.misses), (0, n), "{what}: every row asked for again: {c:?}");
            let c = restyle(cx, &w, &e, move |d| f(d));
            assert_eq!((c.hits, c.misses), (n, 0), "{what}: then taken: {c:?}");
            restyle(cx, &w, &e, |d| d);
        }
        // The rem's size: the window's rem changed under the same style.
        restyle(cx, &w, &e, |d| fonts::text_rems(d, 0.8));
        let c0 = t.counts();
        cx.update_window(w.into(), |_, window, _| window.set_rem_size(px(20.))).expect("the window");
        draw(cx, w.into());
        let c = t.counts().since(&c0);
        assert_eq!((c.hits, c.misses), (0, n), "the window's rem: every row asked for again: {c:?}");
        restyle(cx, &w, &e, |d| d);
        // Paint inputs: no row shaped (painted in the new state: the stills,
        // `page_stills::b_hard_text_kept_draws_what_it_did_and_its_charge_covers_it`).
        let red = hsla(0., 0.9, 0.5, 1.);
        let c = restyle(cx, &w, &e, move |d| d.text_color(red));
        assert_eq!((c.hits, c.misses), (n, 0), "colour: taken");
        let c = restyle(cx, &w, &e, |d| d.line_height(px(19.)));
        assert_eq!((c.hits, c.misses), (n, 0), "line height: taken (laid out fresh)");
        // Decorations and alignment: released, GPUI's way, kept again when plain.
        for (what, f) in [
            ("underline", Rc::new(|d: Div| d.underline()) as Rc<dyn Fn(Div) -> Div>),
            ("strikethrough", Rc::new(|d: Div| d.line_through())),
            ("background", Rc::new(|d: Div| d.text_bg(hsla(0.5, 0.5, 0.5, 1.)))),
            ("centred", Rc::new(|d: Div| d.text_center())),
        ] {
            let own = gate.text_own_layer.get();
            let c = restyle(cx, &w, &e, move |d| f(d));
            assert_eq!((c.hits, c.misses, c.released), (0, 0, n), "{what}: released, none kept: {c:?}");
            assert_eq!(t.rows(), 0, "{what}: nothing kept");
            assert!(gate.text_own_layer.get() >= own + n, "{what}: painted GPUI's way");
            let c = restyle(cx, &w, &e, |d| d);
            assert_eq!((c.hits, c.misses), (0, n), "{what}: plain again, kept again: {c:?}");
        }
        // A row's text: that row; a row of two lines: not kept, the rest are.
        e.update(cx, |p, _| {
            p.blocks[1][2] = "changed".into();
        });
        let c0 = t.counts();
        draw(cx, w.into());
        let c = t.counts().since(&c0);
        assert_eq!((c.hits, c.misses, c.released), (n - 1, 1, 1), "one row's text: that row: {c:?}");
        e.update(cx, |p, _| {
            p.blocks[1][2] = "two\nlines".into();
        });
        let c0 = t.counts();
        draw(cx, w.into());
        let c = t.counts().since(&c0);
        assert_eq!((c.hits, c.misses, c.released), (n - 1, 0, 1), "two lines: not kept: {c:?}");
        assert_eq!(t.rows(), 11, "the rest kept");
        // Fewer rows: those past released.
        e.update(cx, |p, _| {
            p.blocks[0].truncate(1);
        });
        let c0 = t.counts();
        draw(cx, w.into());
        let c = t.counts().since(&c0);
        assert_eq!(c.released, 3, "block 0's three rows past its one released: {c:?}");
        // B off: released, and shaped every layout.
        gate.retain.set(false);
        let c = restyle(cx, &w, &e, |d| d);
        assert_eq!((c.hits, c.misses), (0, 0), "B off: nothing asked");
        assert_eq!(t.rows(), 0, "B off: nothing kept");
    });
}

/// Over a page's 256 KiB: rows refused, shaped GPUI's way every layout and
/// painted all the same (never truncated); the page under its cap.
#[test]
fn b_pressure_refuses_and_falls_back() {
    shapes("b_pressure_refuses_and_falls_back", |cx, shaped| {
        kit(cx);
        // 24 blocks of 24 rows of 400 characters: far over a page's room.
        let blocks: Vec<Vec<SharedString>> = (0..24).map(|b| rows(b, 24, 400)).collect();
        let all: Vec<SharedString> = blocks.iter().flatten().cloned().collect();
        let (w, e, wt) = probe(cx, blocks);
        let (t, gate) = e.read_with(cx, |p, _| (p.kept.clone().expect("kept"), p.gate.clone()));
        let c = t.counts();
        eprintln!("B-PRESSURE: {c:?}; kept {} of {} rows, {} bytes", t.rows(), all.len(), t.live());
        assert!(c.refused > 0, "some refused");
        within(&t, &wt, "pressure");
        let (c0, s0, inl) = (t.counts(), shaped.of(&all), gate.text_in_layer.get());
        restyle(cx, &w, &e, |d| d);
        let (c, s) = (t.counts().since(&c0), shaped.of(&all) - s0);
        assert_eq!(c.hits as usize, t.rows(), "the kept rows taken");
        assert_eq!(
            (c.misses, c.refused),
            ((all.len() - t.rows()) as u64, (all.len() - t.rows()) as u64),
            "the rest asked for again and refused: {c:?}"
        );
        assert_eq!(gate.text_in_layer.get() - inl, all.len() as u64, "every row painted");
        eprintln!("B-PRESSURE again: {c:?}; {s} rows shaped by the platform");
        within(&t, &wt, "pressure, again");
    });
}

/// The window's one replacement allowance: two pages at their cap both
/// replacing every row in one draw; one may hold old and new (up to 512
/// KiB), the other is refused for that draw; the window under 3.5 MiB;
/// the allowance given back once the old rows are let go of.
#[test]
fn b_one_replacement_at_a_time() {
    shapes("b_one_replacement_at_a_time", |cx, _| {
        kit(cx);
        let blocks = |k: usize, len: usize| -> Vec<Vec<SharedString>> {
            (0..24).map(|b| (0..10).map(|r| SharedString::from(format!("{k}:{b:02}.{r:02} {}", "y".repeat(len)))).collect()).collect()
        };
        let text = WindowText::new();
        let (t1, t2) = (text.clone(), text.clone());
        let w1 = cx.add_window(move |window, _| TextProbe::new(window, &t1, blocks(1, 22)));
        let e1 = w1.root(cx).expect("a probe");
        let e2 = cx
            .update_window(w1.into(), |_, window, cx| {
                let mut p = TextProbe::new(window, &t2, blocks(2, 22));
                p.text = None;
                cx.new(|_| p)
            })
            .expect("the window");
        // Both probes drawn in one window: the second inside the first.
        let inner = e2.clone();
        e1.update(cx, |p, cx| {
            p.styled = Rc::new(move |d| d.child(inner.clone()));
            cx.notify();
        });
        draw(cx, w1.into());
        let (k1, k2) = (e1.read_with(cx, |p, _| p.kept.clone().expect("kept")), e2.read_with(cx, |p, _| p.kept.clone().expect("kept")));
        eprintln!("B-REPLACE before: {} and {} kept, window {}", k1.live(), k2.live(), text.live());
        assert!(k1.live() > PAGE_STEADY / 2 && k2.live() > PAGE_STEADY / 2, "both pages hold much");
        let (c1, c2) = (k1.counts(), k2.counts());
        e1.update(cx, |p, _| p.blocks = blocks(3, 22));
        e2.update(cx, |p, _| p.blocks = blocks(4, 22));
        for f in 0..4 {
            draw(cx, w1.into());
            eprintln!(
                "B-REPLACE draw {f}: page 1 {} kept {} retiring, page 2 {} kept {} retiring; window {} + {}; token {:?}",
                k1.live(),
                k1.retiring(),
                k2.live(),
                k2.retiring(),
                text.live(),
                text.retiring(),
                text.token()
            );
        }
        let (d1, d2) = (k1.counts().since(&c1), k2.counts().since(&c2));
        eprintln!("B-REPLACE: {d1:?} / {d2:?}; peaks {} {} window {}; token {:?}", k1.peak(), k2.peak(), text.peak(), text.token());
        let over = [&k1, &k2].iter().filter(|k| k.peak() > PAGE_STEADY).count();
        assert!(over <= 1, "at most one page over its steady room");
        assert!(k1.peak() <= PAGE_PEAK && k2.peak() <= PAGE_PEAK, "each under 512 KiB");
        assert!(text.peak() <= WINDOW_PEAK, "the window under 3.5 MiB");
        assert_eq!(text.retiring(), 0, "the old rows let go of");
        assert_eq!(text.token(), None, "the allowance given back");
    });
}

// ── nine pages on screen, four hidden ─────────────────────────────────

/// A window of pages, those `shown` drawn (each in place, 480 × 300),
/// the others hidden; the window's draw begun as the root begins one.
struct Many {
    text: Rc<WindowText>,
    pages: Vec<Entity<pages::Page>>,
    shown: Vec<usize>,
}

impl Render for Many {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        for (i, p) in self.pages.iter().enumerate() {
            if let Some(t) = &p.read(cx).text {
                t.set_shown(self.shown.contains(&i));
            }
        }
        self.text.tick(crate::fonts::generation(cx), window.scale_factor());
        div().size_full().flex().flex_wrap().children(
            self.shown
                .iter()
                .map(|&i| div().relative().w(px(480.)).h(px(300.)).overflow_hidden().child(pages::drawn_in_place(&self.pages[i], cx))),
        )
    }
}

/// Fourteen pages in one window, each its own values: nine shown and four
/// hidden keep their text within the window's 3.25 MiB; a fifth hidden
/// evicts the one shown longest ago; its rows let go of.
#[test]
fn b_nine_shown_four_hidden_and_the_lru_evicted() {
    shapes("b_nine_shown_four_hidden_and_the_lru_evicted", |cx, _| {
        kit(cx);
        let w = cx.add_window(|window, cx| {
            let text = WindowText::new();
            let pages: Vec<_> = (0..14).map(|_| pages::Page::make(Rc::new(Motion::default()), &text, BLOCKS, window, cx)).collect();
            for (k, p) in pages.iter().enumerate() {
                for b in p.read(cx).blocks.clone() {
                    b.update(cx, |b, _| b.value = k as u64 * 1000);
                }
            }
            Many { text, pages, shown: (0..9).collect() }
        });
        let e = w.root(cx).expect("the window");
        let show = |cx: &mut TestAppContext, shown: Vec<usize>| {
            e.update(cx, |m, cx| {
                m.shown = shown;
                cx.notify();
            });
            draw(cx, w.into());
        };
        draw(cx, w.into());
        let (text, texts) = e.read_with(cx, |m, cx| {
            (m.text.clone(), m.pages.iter().map(|p| p.read(cx).text.clone().expect("its kept text")).collect::<Vec<_>>())
        });
        show(cx, (4..13).collect());
        let holding = texts.iter().filter(|t| t.rows() > 0).count();
        eprintln!(
            "B-MANY 9+4: {holding} pages keep text, window {} (steady cap {WINDOW_STEADY}), peak {} (cap {WINDOW_PEAK}), each {:?}, refused {:?}",
            text.live(),
            text.peak(),
            texts.iter().map(|t| t.live()).collect::<Vec<_>>(),
            texts.iter().map(|t| t.counts().refused).collect::<Vec<_>>()
        );
        assert_eq!(holding, 13, "nine shown and four hidden keep their text");
        for t in &texts {
            within(t, &text, "nine and four");
        }
        let hidden: Vec<usize> = (0..14).filter(|i| !texts[*i].shown() && texts[*i].rows() > 0).collect();
        assert_eq!(hidden, vec![0, 1, 2, 3], "four hidden");
        let old = texts[0].layouts();
        show(cx, (5..14).collect());
        let hidden: Vec<usize> = (0..14).filter(|i| !texts[*i].shown() && texts[*i].rows() > 0).collect();
        assert_eq!(hidden.len(), HIDDEN, "four hidden at most: {hidden:?}");
        assert_eq!(hidden, vec![1, 2, 3, 4], "the one shown longest ago evicted (page 0)");
        assert_eq!(texts[0].counts().evicted, 1, "page 0 evicted once");
        for t in &texts {
            within(t, &text, "a fifth hidden");
        }
        for _ in 0..TURNOVER + 1 {
            draw(cx, w.into());
        }
        assert_eq!(texts[0].retiring(), 0, "its rows let go of");
        assert!(old.iter().all(|l| l.strong_count() == 0), "its layouts freed");
    });
}

// ── memory: the charge against the heap ───────────────────────────────

/// The charge covers what the kept rows really hold: the page hidden (so
/// GPUI's cache no longer carries its rows: only B holds them), the heap
/// freed when its rows are released and GPUI has let go of them is no more
/// than their charge (the charge counts the allocator's blocks; the heap
/// counts requests). Printed for the PR: the page's rows, their charge,
/// what they held.
#[test]
fn b_the_charge_covers_the_heap() {
    shapes("b_the_charge_covers_the_heap", |cx, _| {
        crate::heap::mine();
        let p = page_window(cx, "b-heap", (1440., 900.), BLOCKS);
        let (text, w) = kept(cx, &p);
        away(cx, &p.pg, 6);
        let (rows, charged) = (text.rows(), text.live() - PAGE_OWN);
        let before = crate::heap::held();
        text.release_all();
        others(cx, &p.pg, TURNOVER as usize + 2);
        assert_eq!((text.live(), w.live(), w.retiring()), (PAGE_OWN, w.fixed(), 0), "released and let go of");
        let freed = before - crate::heap::held();
        eprintln!(
            "B-HEAP: {rows} rows charged {charged} bytes ({} a row); the heap freed {freed} ({} a row); charge / heap {:.2}",
            charged / rows,
            freed / rows as isize,
            charged as f64 / freed as f64
        );
        assert_eq!(rows, KEPT, "every row kept");
        assert!(freed > 0, "the rows held memory");
        assert!(freed as usize <= charged, "the charge covers the heap: {freed} > {charged}");
        assert!(charged <= 2 * freed as usize, "and isn't a guess far over it: {charged} vs {freed}");
    });
}

/// The window's page made (or shown again) with B on or off, the page's
/// tab on screen.
fn show(cx: &mut TestAppContext, pg: &Win, retain: bool) -> Entity<crate::page::Page> {
    cx.update_window(pg.w, |_, window, cx| {
        pg.view.update(cx, |v, cx| {
            v.open_page(BLOCKS, window, cx);
            if let Some(p) = &v.page {
                p.read(cx).gate.retain.set(retain);
            }
        })
    })
    .expect("the window");
    open_page(cx, pg, BLOCKS)
}

/// One cycle on the window's page: three edits, hidden and shown again,
/// swapped (dropped and made again), closed; every page made in it with B
/// on or off. The layouts its pages kept, and the heap at its end.
fn cycle(cx: &mut TestAppContext, pg: &Win, retain: bool) -> (Vec<std::sync::Weak<LineLayout>>, isize) {
    let mut kept = Vec::new();
    let page = show(cx, pg, retain);
    kept.extend(page.read_with(cx, |p, _| p.text.as_ref().map(|t| t.layouts()).unwrap_or_default()));
    for i in [3, 11, 19] {
        value(cx, &page, i);
    }
    settle(cx, pg.w, 4);
    drop(page);
    away(cx, pg, 4);
    drop(show(cx, pg, retain));
    away(cx, pg, 0);
    drop_page(cx, pg, 2);
    let page = show(cx, pg, retain);
    kept.extend(page.read_with(cx, |p, _| p.text.as_ref().map(|t| t.layouts()).unwrap_or_default()));
    drop(page);
    away(cx, pg, 0);
    drop_page(cx, pg, TURNOVER as usize + 3);
    (kept, crate::heap::held())
}

/// Repeated edits, hides and shows, page swaps and closes return to the
/// baseline: after each cycle the window's ledger is its own block and
/// nothing retiring, and every layout its pages kept is freed. With B on,
/// once four cycles have grown the app's and GPUI's maps to their size (a
/// page swap holds the old page's lines and the new one's in a frame; the
/// heap grows once, in the third cycle, both ways), three more cycles grow
/// the heap by at most 4 KiB: nothing B made or pinned piles up. B off is
/// measured alike and printed (its growth isn't B's to bound).
#[test]
fn b_cycles_return_to_baseline() {
    shapes("b_cycles_return_to_baseline", |cx, _| {
        crate::heap::mine();
        let Pg { pg, page } = page_window(cx, "b-cycles", (1440., 900.), BLOCKS);
        page.read_with(cx, |p, _| p.text.as_ref().map(|t| t.release_all()));
        drop(page);
        away(cx, &pg, 0);
        drop_page(cx, &pg, TURNOVER as usize + 3);
        let w = pg.view.read_with(cx, |v, _| v.page_text.clone());
        let peak0 = w.peak();
        let mut heap: [Vec<isize>; 2] = [Vec::new(), Vec::new()];
        for (pass, retain) in [(0, false), (1, true)] {
            for k in 0..7 {
                let (kept, held) = cycle(cx, &pg, retain);
                assert_eq!((w.live(), w.retiring()), (WINDOW_OWN, 0), "B {retain}, cycle {k}: the window keeps nothing but its own block");
                assert!(kept.iter().all(|l| l.strong_count() == 0), "B {retain}, cycle {k}: every layout its pages kept freed");
                assert_eq!(kept.is_empty(), !retain, "B {retain}: its pages kept rows, or none");
                heap[pass].push(held);
            }
            if !retain {
                assert_eq!(w.peak(), peak0, "B off: nothing kept");
            }
        }
        let grew = |h: &[isize]| h[6] - h[3];
        let (off, on) = (grew(&heap[0]), grew(&heap[1]));
        eprintln!(
            "B-CYCLES: the heap after each cycle, B off {:?}, B on {:?}; over the last three, {off} off, {on} on; the window's peak {}",
            heap[0],
            heap[1],
            w.peak()
        );
        assert!(on <= 4 * 1024, "B on grows the heap cycle after cycle: {on} over three ({:?})", heap[1]);
        assert!(w.peak() <= WINDOW_PEAK, "the window's peak");
    });
}

// ── the envelope's arithmetic: page_text alone ─────────────────────────

/// A row's layout with room for `glyphs` glyphs (its charge's size).
fn fake(glyphs: usize) -> Arc<LineLayout> {
    Arc::new(LineLayout { runs: vec![ShapedRun { font_id: FontId(0), glyphs: Vec::with_capacity(glyphs) }], ..Default::default() })
}

/// One key for every fake row.
fn key() -> page_text::Style {
    page_text::Style { font: gpui_kit::font(crate::fonts::SANS), size: px(12.), generation: 0, scale: 1. }
}

/// Glyphs' room that makes a row's charge about 8 KiB (48 of them are
/// over a page's room).
const G: usize = 320;

/// Block 0 of `p` given `n` rows `tag`0.. (each a fresh layout the test
/// holds in `held`, so a released one stays retiring until the turnover):
/// how many were kept.
fn fill(p: &PageText, tag: &str, n: usize, held: &mut Vec<Arc<LineLayout>>) -> usize {
    (0..n)
        .filter(|&r| {
            let l = fake(G);
            held.push(l.clone());
            p.put(0, r, n, &key(), SharedString::from(format!("{tag}{r}")), l)
        })
        .count()
}

/// The charge is the row's whole graph, term by term
/// (`docs/pages-retained-text.md`, "What is charged"): the layout in its
/// `Arc`; its runs and glyphs at capacity; GPUI's cache key in its `Arc`
/// (96 bytes) and its two map slots (80); the key's font runs when there
/// are more than one (16 bytes a run); the text twice, ours and the key's,
/// each in an `Arc`; every allocation at glibc's block.
#[test]
fn b_the_charge_is_the_row_s_whole_graph() {
    use std::mem::size_of;
    let b = page_text::block;
    let arc = |n: usize| b(16 + n);
    let run = |n: usize, cap: usize| {
        let mut glyphs = Vec::with_capacity(cap);
        glyphs.extend((0..n).map(|i| ShapedGlyph { id: GlyphId(1), position: Default::default(), index: i, is_emoji: false }));
        ShapedRun { font_id: FontId(0), glyphs }
    };
    let one = LineLayout { runs: vec![run(5, 8)], len: 5, ..Default::default() };
    assert_eq!(one.runs.capacity(), 1);
    let want =
        arc(size_of::<LineLayout>()) + b(size_of::<ShapedRun>()) + b(8 * size_of::<ShapedGlyph>()) + arc(96) + 80 + 2 * arc("hello".len());
    assert_eq!(page_text::row_charge("hello", &one), want, "one run");
    let mut runs = Vec::with_capacity(3);
    runs.extend([run(3, 3), run(2, 4)]);
    let two = LineLayout { runs, len: 5, ..Default::default() };
    let want = arc(size_of::<LineLayout>())
        + b(3 * size_of::<ShapedRun>())
        + b(3 * size_of::<ShapedGlyph>())
        + b(4 * size_of::<ShapedGlyph>())
        + arc(96)
        + b(2 * 16)
        + 80
        + 2 * arc("a much longer row's text".len());
    assert_eq!(page_text::row_charge("a much longer row's text", &two), want, "two runs: the key's font runs");
}

/// A page's charge is its rows' and their containers': the containers are
/// charged, and admitted with the row that grows them (a row that would
/// take the page past its room with its container is refused).
#[test]
fn b_the_containers_are_charged_and_admitted() {
    let w = WindowText::new();
    let p = page(&w, 1);
    p.set_shown(true);
    let l = fake(G);
    let row = page_text::row_charge("r0", &l);
    assert!(p.put(0, 0, 1, &key(), "r0".into(), l));
    let small = p.live();
    assert!(small > row, "a container charged: {small} vs the row's {row}");
    // A block of 5000 rows: its row container is 5000 slots, at least a
    // pointer each.
    let q = page(&w, 1);
    q.set_shown(true);
    assert!(q.put(0, 0, 5000, &key(), "r0".into(), fake(G)));
    assert!(q.live() >= row + 5000 * 8, "the 5000-row container charged: {}", q.live());
    // Near the page's room, a row whose container would take it past is
    // refused: it never holds more than its room.
    let z = page(&w, 3);
    z.set_shown(true);
    let mut held = Vec::new();
    let mut r = 0;
    while z.live() + 2 * row < PAGE_STEADY - 64 * 1024 {
        let l = fake(G);
        held.push(l.clone());
        assert!(z.put(1, r, 40, &key(), format!("z{r}").into(), l));
        r += 1;
    }
    let before = z.live();
    let l = fake(G);
    held.push(l.clone());
    assert!(!z.put(2, 0, 9000, &key(), "big".into(), l), "the row and its 9000-slot container refused ({before} kept)");
    assert!(z.live() <= PAGE_STEADY, "the page within its room: {}", z.live());
}

/// A page past its room keeps what fits and refuses the rest; replacing
/// its text, it holds the window's allowance and may hold old and new up
/// to 512 KiB; replacing it again while the old rows are still held, it is
/// refused past 512 KiB; the allowance comes back once the old rows go.
#[test]
fn b_the_envelope_a_page_s_peak() {
    let w = WindowText::new();
    let x = page(&w, 1);
    x.set_shown(true);
    let mut held = Vec::new();
    let a = fill(&x, "a", 48, &mut held);
    assert!(a < 48 && x.live() <= PAGE_STEADY, "a page's room: {a} of 48 kept, {} bytes", x.live());
    let b = fill(&x, "b", 48, &mut held);
    assert_eq!(b, a, "the replacement kept as much (the allowance)");
    assert!(w.token().is_some(), "the page holds the allowance");
    // A draw on: the old rows, still held (here, by the test), stay charged.
    w.tick(0, 1.);
    assert!(x.retiring() > 0, "the old rows still held stay retiring for the turnover");
    let c = fill(&x, "c", 48, &mut held);
    eprintln!("B-PEAK: kept {a}, {b}, {c}; the page's peak {} (cap {PAGE_PEAK})", x.peak());
    assert!(c < a, "refused past 512 KiB: {c} of {a}");
    assert!(x.peak() <= PAGE_PEAK, "the page's peak {} > {PAGE_PEAK}", x.peak());
    // Charged for the turnover, freed or not; then let go of.
    drop(held);
    w.tick(0, 1.);
    assert!(x.retiring() > 0, "the old rows still charged a draw on, though freed");
    w.tick(0, 1.);
    assert_eq!((x.retiring(), w.token()), (0, None), "the old rows let go of at the turnover, the allowance back");
}

/// Thirteen pages fill the window; one lets its text go (its rows still
/// held, so retiring) and another takes the room: it holds the allowance
/// and the window goes over 3.25 MiB, never over 3.5; its replacement then
/// is refused at the window's peak.
#[test]
fn b_the_envelope_the_window_s_peak() {
    let w = WindowText::new();
    let mut held = Vec::new();
    let pages: Vec<_> = (0..13)
        .map(|k| {
            let p = page(&w, 1);
            p.set_shown(true);
            fill(&p, &format!("p{k}."), 48, &mut held);
            p
        })
        .collect();
    assert!(w.live() <= WINDOW_STEADY && w.live() > WINDOW_STEADY - 13 * PAGE_STEADY / 20, "the window nearly full: {}", w.live());
    pages[0].release_all();
    let x = page(&w, 1);
    x.set_shown(true);
    let a = fill(&x, "a", 48, &mut held);
    assert!(a > 0 && w.token().is_some(), "the room taken, over the steady sum with the allowance: {a}");
    let b = fill(&x, "b", 48, &mut held);
    eprintln!("B-WINDOW-PEAK: kept {a} then {b}; the window's peak {} (cap {WINDOW_PEAK})", w.peak());
    assert!(b < a, "the replacement refused at the window's peak: {b} of {a}");
    assert!(w.peak() <= WINDOW_PEAK, "the window's peak {} > {WINDOW_PEAK}", w.peak());
    assert!(w.live() <= WINDOW_STEADY, "the window keeps {} > {WINDOW_STEADY}", w.live());
}

/// Thirteen pages fill the window: a fourteenth on screen is refused (no
/// page hidden to make room); with one of them hidden, the hidden one is
/// evicted for it, and it keeps its rows.
#[test]
fn b_the_envelope_the_window_s_room() {
    let w = WindowText::new();
    let mut held = Vec::new();
    let pages: Vec<_> = (0..13)
        .map(|k| {
            let p = page(&w, 1);
            p.set_shown(true);
            fill(&p, &format!("p{k}."), 48, &mut held);
            p
        })
        .collect();
    let full = pages[1].rows();
    let z = page(&w, 1);
    z.set_shown(true);
    let kept = fill(&z, "z", 48, &mut held);
    assert!(kept < full, "no room: {kept} of {full} kept");
    assert!(w.live() <= WINDOW_STEADY, "the window keeps {} > {WINDOW_STEADY}", w.live());
    pages[5].set_shown(false);
    let again = fill(&z, "y", 48, &mut held);
    eprintln!("B-WINDOW-ROOM: the fourteenth kept {kept} with none hidden, {again} with one hidden (evicted {:?})", pages[5].counts());
    assert_eq!(pages[5].counts().evicted, 1, "the hidden page evicted for the room");
    assert_eq!(pages[5].live(), PAGE_OWN, "and keeps nothing but its own block");
    assert_eq!(again, full, "the fourteenth keeps a page's rows");
    assert!(w.live() <= WINDOW_STEADY, "the window keeps {} > {WINDOW_STEADY}", w.live());
}

/// Five hidden pages with room to spare: a draw evicts the one shown
/// longest ago, and only it.
#[test]
fn b_the_fifth_hidden_page_is_evicted_at_a_draw() {
    let w = WindowText::new();
    let mut held = Vec::new();
    let pages: Vec<_> = (0..5)
        .map(|k| {
            let p = page(&w, 1);
            p.set_shown(true);
            w.tick(0, 1.);
            fill(&p, &format!("p{k}."), 3, &mut held);
            p
        })
        .collect();
    // Shown last in the order 2, 0, 3, 4, 1: page 2 was shown longest ago.
    for k in [2, 0, 3, 4, 1] {
        pages[k].set_shown(true);
        w.tick(0, 1.);
    }
    for p in &pages {
        p.set_shown(false);
    }
    w.tick(0, 1.);
    let evicted: Vec<u64> = pages.iter().map(|p| p.counts().evicted).collect();
    assert_eq!(evicted, vec![0, 0, 1, 0, 0], "page 2, shown longest ago, and only it");
    assert!(pages.iter().enumerate().all(|(k, p)| (p.rows() == 0) == (k == 2)), "the others keep their rows");
}

/// A row kept under a new key releases its block's rows kept under the
/// old one: none of them is ever taken under the new key.
#[test]
fn b_a_row_kept_under_a_new_key_releases_its_block() {
    let w = WindowText::new();
    let p = page(&w, 1);
    p.set_shown(true);
    let (a, b) = (key(), page_text::Style { size: px(13.), ..key() });
    assert!(p.put(0, 0, 2, &a, "r0".into(), fake(G)));
    assert!(p.put(0, 1, 2, &a, "r1".into(), fake(G)));
    assert!(p.put(0, 0, 2, &b, "r0".into(), fake(G)));
    assert!(p.get(0, 1, &b, "r1").is_none(), "row 1, kept under the old key, not taken under the new");
    assert_eq!(p.counts().released, 2, "both old rows released");
}

/// The key alone holds the font generation and the window's scale: a probe
/// that begins no draw for its window's text (so no purge) misses every
/// row after a font add, and again after a scale change.
#[test]
fn b_the_key_alone_holds_the_generation_and_the_scale() {
    shapes("b_the_key_alone_holds_the_generation_and_the_scale", |cx, _| {
        kit(cx);
        let blocks: Vec<Vec<SharedString>> = (0..2).map(|b| rows(b, 4, 8)).collect();
        let (w, e, _) = probe(cx, blocks);
        e.update(cx, |p, _| p.text = None);
        let same = restyle(cx, &w, &e, |d| d);
        assert_eq!((same.hits, same.misses), (8, 0), "kept");
        cx.update(crate::fonts::register);
        let c = restyle(cx, &w, &e, |d| d);
        assert_eq!((c.hits, c.misses, c.purged), (0, 8, 0), "a font add: every row asked for again, by its key: {c:?}");
        let c = restyle(cx, &w, &e, |d| d);
        assert_eq!((c.hits, c.misses), (8, 0), "then taken");
        // The resize the scale change makes draws the window at once.
        let t = e.read_with(cx, |p, _| p.kept.clone().expect("kept"));
        let c0 = t.counts();
        let scale = cx.update_window(w.into(), |_, window, _| window.scale_factor()).expect("the window");
        cx.simulate_window_scale_factor_change(w.into(), scale + 1.);
        draw(cx, w.into());
        let c = t.counts().since(&c0);
        assert_eq!((c.misses, c.purged), (8, 0), "a scale change: every row asked for again, by its key: {c:?}");
    });
}

/// [`page_text::block`] is glibc's block: 8 bytes of header, 16-byte
/// steps, 32 at least.
#[test]
fn b_the_allocators_block() {
    assert_eq!(page_text::block(0), 0);
    assert_eq!(page_text::block(1), 32);
    assert_eq!(page_text::block(24), 32);
    assert_eq!(page_text::block(25), 48);
    assert_eq!(page_text::block(40), 48);
    assert_eq!(page_text::block(41), 64);
}

// ── memory: the allocator's own count against the ledger ──────────────
//
// Independent witnesses (Shady's B-P2-1): what this thread's allocations
// hold, counted by the test binary's allocator (`crate::heap`: requested
// bytes, allocator-independent), never by the charge's own formula. Each
// row's text and layout are made just before they are handed over, and the
// test keeps no other hold of them, so what is held is what B holds. A
// witness prints only after its last measure: libtest's capture of a
// test's output is a buffer this thread allocates and holds.

/// A page of `n` blocks' kept text in `w`.
fn page(w: &Rc<WindowText>, n: usize) -> Rc<PageText> {
    PageText::new(w, n).expect("room for its own block")
}

/// This thread's own count from now on, every lazy first use the witnessed
/// code makes already made: the count's start. A test alone in its process
/// (as under nextest) makes them on its own thread, and they live as long
/// as the process: GPUI's shared empty font features (`FontFeatures::
/// default`, a `LazyLock`) is one, and it isn't B's.
fn counting() -> isize {
    let w = WindowText::new();
    let p = page(&w, 2);
    p.set_shown(true);
    let (style, spare) = (key(), spare_style());
    let _ = p.put(0, 0, 1, &style, "warm".into(), fake(8));
    let _ = p.put(1, 0, 1, &spare, "warm".into(), fake(8));
    let _ = p.get(0, 0, &style, "warm");
    p.release_all();
    for _ in 0..=TURNOVER {
        w.tick(0, 1.);
    }
    drop((p, w, style, spare));
    crate::heap::mine();
    crate::heap::held()
}

/// What this thread holds above `base`: every block allocated since, not
/// freed.
fn resident(base: isize) -> usize {
    usize::try_from(crate::heap::held() - base).unwrap_or(0)
}

/// The window's whole ledger: kept and retiring.
fn ledger(w: &WindowText) -> usize {
    w.live() + w.retiring()
}

/// A font whose fallbacks' list has room for 16384 names (384 KiB) and
/// holds one: the same key's text and glyphs, far more memory.
fn spare_style() -> page_text::Style {
    let mut names = Vec::with_capacity(16 * 1024);
    names.push("Noto Sans".to_string());
    page_text::Style { font: Font { fallbacks: Some(FontFallbacks(Arc::new(names))), ..key().font }, ..key() }
}

/// A window, and pages that keep nothing: what they hold (their own
/// blocks, the window's list of its pages) is in the ledger; so with 63 of
/// 64 pages closed, and after the turnover.
#[test]
fn b_witness_empty_pages_and_their_window() {
    let base = counting();
    let w = WindowText::new();
    let one = page(&w, 24);
    let (held, charged) = (resident(base), ledger(&w));
    assert!(held > 0 && held <= charged, "an empty page and its window: {held} held, {charged} charged");
    let more: Vec<_> = (0..63).map(|_| page(&w, 24)).collect();
    assert!(resident(base) <= ledger(&w), "64 pages: {} held, {} charged", resident(base), ledger(&w));
    drop(more);
    assert!(resident(base) <= ledger(&w), "63 closed: {} held, {} charged", resident(base), ledger(&w));
    for _ in 0..=TURNOVER {
        w.tick(0, 1.);
    }
    assert!(resident(base) <= ledger(&w), "a turnover on: {} held, {} charged", resident(base), ledger(&w));
    drop((one, w));
    assert_eq!(resident(base), 0, "all of it let go of");
    eprintln!("B-WITNESS empty: a window and a page hold {held}, charged {charged}");
}

/// A row under a style whose fallbacks' list has 384 KiB of room: the room
/// the block pins with the style is charged, so the row is refused (more
/// than a page's room), and nothing of the style stays once its caller
/// lets go of it.
#[test]
fn b_witness_a_style_s_spare_room() {
    let base = counting();
    let w = WindowText::new();
    let p = page(&w, 1);
    p.set_shown(true);
    let big = spare_style();
    let kept = p.put(0, 0, 1, &big, "r0".into(), fake(8));
    drop(big);
    let (held, charged) = (resident(base), ledger(&w));
    eprintln!("B-WITNESS style: kept {kept}, {held} held, {charged} charged");
    assert!(held <= charged, "the style's room charged: {held} held, {charged} charged");
    assert!(!kept && p.live() <= PAGE_STEADY, "refused: the page within its room");
}

/// Asked for a row under a new style, a block keeps nothing of it unless a
/// row under it is admitted: a style asked about, then let go of by its
/// caller, pins nothing uncharged.
#[test]
fn b_witness_a_style_asked_about_is_not_kept() {
    let base = counting();
    let w = WindowText::new();
    let p = page(&w, 1);
    p.set_shown(true);
    assert!(p.put(0, 0, 1, &key(), "r0".into(), fake(8)));
    let big = spare_style();
    assert!(p.get(0, 0, &big, "r0").is_none(), "not kept under the new style");
    drop(big);
    assert!(resident(base) <= ledger(&w), "nothing of the style held uncharged: {} held, {} charged", resident(base), ledger(&w));
    assert!(
        p.live() <= PAGE_STEADY && ledger(&w) < 64 * 1024,
        "nothing of the style kept: the page {}, the window {}",
        p.live(),
        ledger(&w)
    );
}

/// A row kept under a style that owns its heap (its family a `String`'s
/// text, a fallbacks' list of its own with room for 256 names): once its
/// caller lets go of the style, what the block holds of it is in the ledger.
#[test]
fn b_witness_a_kept_style_is_charged() {
    let base = counting();
    let w = WindowText::new();
    let p = page(&w, 1);
    p.set_shown(true);
    let mut names = Vec::with_capacity(256);
    names.push("Noto Sans".to_string());
    let font =
        Font { family: SharedString::from(String::from("Owned Sans")), fallbacks: Some(FontFallbacks(Arc::new(names))), ..key().font };
    let style = page_text::Style { font, ..key() };
    assert!(p.put(0, 0, 1, &style, "r0".into(), fake(8)), "kept");
    drop(style);
    let (held, charged) = (resident(base), ledger(&w));
    assert!(held > 6 * 1024, "the block holds the style's room: {held}");
    assert!(held <= charged, "the kept style charged: {held} held, {charged} charged");
    drop((p, w));
    assert_eq!(resident(base), 0, "all of it let go of");
    eprintln!("B-WITNESS kept style: {held} held, {charged} charged");
}

/// A closed page's rows are released, not only dropped: the window charges
/// them as retiring for the turnover (GPUI's frame cache may hold their
/// layouts that long), then lets them go.
#[test]
fn b_a_closed_page_s_rows_retire_for_the_turnover() {
    let w = WindowText::new();
    let p = page(&w, 1);
    p.set_shown(true);
    let l = fake(8);
    let one = page_text::row_charge("r0", &l);
    assert!(p.put(0, 0, 2, &key(), "r0".into(), l));
    assert!(p.put(0, 1, 2, &key(), "r1".into(), fake(8)));
    drop(p);
    assert_eq!((w.live(), w.retiring()), (WINDOW_OWN, 2 * one), "closed: its two rows retiring, the rest freed");
    w.tick(0, 1.);
    assert_eq!(w.retiring(), 2 * one, "a draw on: still charged");
    w.tick(0, 1.);
    assert_eq!(w.retiring(), 0, "the turnover: let go of");
}

/// A new page's admission counts the window's old list of pages beside the
/// new one while the list grows. A window whose sum leaves room, under its
/// steady 3.25 MiB, for the page's own block and the new list but not for
/// the old list too must take the replacement allowance for that moment.
#[test]
fn b_a_growing_list_counts_its_old_self() {
    use std::mem::size_of;
    let w = WindowText::new();
    let slot = size_of::<std::rc::Weak<PageText>>();
    let pages: Vec<_> = (0..16).map(|_| page(&w, 1)).collect();
    let making = page_text::block(16 * slot);
    let n = PAGE_OWN + page_text::block(32 * slot) - making;
    let target = WINDOW_STEADY - n;
    let big = page_text::row_charge("big.000", &fake(G));
    let mut last = None;
    'fill: for (i, p) in pages.iter().enumerate() {
        p.set_shown(true);
        for r in 0..64 {
            if ledger(&w) + big + 8 * 1024 > target {
                break 'fill;
            }
            if p.live() + big + 24 * 1024 > PAGE_STEADY {
                break;
            }
            assert!(p.put(0, r, 64, &key(), format!("big.{r:03}").into(), fake(G)), "page {i} row {r} kept");
            last = Some((i, r + 1));
        }
    }
    // One more row brings the window's sum into the band: room for the new
    // page and its new list, not for the old list as well.
    let (i, r) = last.expect("rows kept");
    let rem = target - ledger(&w);
    let (text, g) = (0..4096)
        .find_map(|g| {
            let l = fake(g);
            (1..64).map(|len| "t".repeat(len)).find(|t| (rem - making + 1..=rem).contains(&page_text::row_charge(t, &l))).map(|t| (t, g))
        })
        .expect("a row of that charge");
    assert!(pages[i].put(0, r, 64, &key(), text.into(), fake(g)), "the last row kept");
    let sum = ledger(&w);
    assert!(sum + n <= WINDOW_STEADY && sum + n + making > WINDOW_STEADY, "the band: {sum} + {n} (+ {making})");
    assert_eq!(w.token(), None, "nobody holds the allowance");
    let probe = page(&w, 1);
    assert!(w.token().is_some(), "the old list beside the new: over the steady room for a moment, the allowance taken");
    drop((probe, pages));
}

/// A page replaces its 256 rows eight times, a draw between, then lets them
/// all go: what B holds (its bookkeeping for the rows it let go of too) is
/// in the ledger at every step, and after the turnover.
#[test]
fn b_witness_released_rows_leave_nothing_uncharged() {
    let base = counting();
    let w = WindowText::new();
    let p = page(&w, 1);
    p.set_shown(true);
    for round in 0..8 {
        for r in 0..256 {
            p.put(0, r, 256, &key(), SharedString::from(format!("{round}.{r}")), fake(4));
        }
        w.tick(0, 1.);
        assert!(resident(base) <= ledger(&w), "round {round}: {} held, {} charged", resident(base), ledger(&w));
    }
    p.release_all();
    for _ in 0..=TURNOVER {
        w.tick(0, 1.);
    }
    let (held, charged) = (resident(base), ledger(&w));
    eprintln!("B-WITNESS released: {held} held, {charged} charged after the turnover");
    assert!(held <= charged, "after the turnover: {held} held, {charged} charged");
}

/// The most B holds at once (the allocator's high-water, each row's text
/// and layout made just before it is handed over) is within the ledger's
/// peak and the one row in flight, while a block grows from 4 rows to 3000
/// then is trimmed, a page replaces its text, thirteen pages fill the
/// window, a hidden one is evicted for a fourteenth's room, and they close.
#[test]
fn b_witness_the_peak() {
    let base = counting();
    let w = WindowText::new();
    let mut most = 0;
    let mut put = |p: &PageText, b: usize, r: usize, n: usize, tag: &str, glyphs: usize| {
        let at = resident(base);
        let (text, layout) = (SharedString::from(format!("{tag}.{r}.{}", "x".repeat(24))), fake(glyphs));
        let inflight = resident(base) - at;
        let (kept, rise) = crate::heap::rise(|| p.put(b, r, n, &key(), text, layout));
        let during = at + inflight + usize::try_from(rise).unwrap_or(0);
        assert!(during <= w.peak().max(ledger(&w)) + inflight, "{tag} row {r}: {during} held at most, the ledger's peak {}", w.peak());
        assert!(resident(base) <= ledger(&w), "{tag} row {r}: {} held, {} charged", resident(base), ledger(&w));
        most = most.max(during);
        kept
    };
    let z = page(&w, 2);
    z.set_shown(true);
    for r in 0..4 {
        put(&z, 1, r, 4, "small", 8);
    }
    put(&z, 1, 5, 3000, "grown", 8);
    z.trim(1, 2);
    for tag in ["a", "b"] {
        for r in 0..16 {
            put(&z, 0, r, 16, tag, G);
        }
    }
    for _ in 0..=TURNOVER {
        w.tick(0, 1.);
    }
    let pages: Vec<_> = (0..12).map(|_| page(&w, 1)).collect();
    for (k, p) in pages.iter().enumerate() {
        p.set_shown(true);
        for r in 0..32 {
            put(p, 0, r, 32, &format!("p{k}"), G);
        }
    }
    pages[3].set_shown(false);
    let y = page(&w, 1);
    y.set_shown(true);
    for r in 0..32 {
        put(&y, 0, r, 32, "y", G);
    }
    assert_eq!(pages[3].counts().evicted, 1, "the hidden page evicted for room");
    drop((pages, z, y));
    for _ in 0..=TURNOVER {
        w.tick(0, 1.);
    }
    let (now, charged) = (resident(base), ledger(&w));
    assert!(now <= charged, "at the end: {now} held, {charged} charged");
    eprintln!("B-WITNESS peak: {most} held at most; the ledger's peak {}; now {now} held, {charged} charged", w.peak());
}

// ── the ledger's terms (Shady's B-P2-1) ───────────────────────────────

/// A block's style is charged term by term: the family in its `Arc`, the
/// features' list in its `Arc` at its capacity and each name at its
/// capacity, the fallbacks' alike.
#[test]
fn b_a_style_s_charge_is_its_graph() {
    use std::mem::size_of;
    let b = page_text::block;
    let arc = |n: usize| b(16 + n);
    let mut features = Vec::with_capacity(5);
    features.push((String::with_capacity(40), 1));
    let mut fallbacks = Vec::with_capacity(9);
    fallbacks.extend([String::with_capacity(70), "Noto".to_string()]);
    let font = Font {
        family: "A family name longer than its inline room".into(),
        features: FontFeatures(Arc::new(features)),
        fallbacks: Some(FontFallbacks(Arc::new(fallbacks))),
        ..key().font
    };
    let want = arc("A family name longer than its inline room".len())
        + arc(size_of::<Vec<(String, u32)>>())
        + b(5 * size_of::<(String, u32)>())
        + b(40)
        + arc(size_of::<Vec<String>>())
        + b(9 * size_of::<String>())
        + b(70)
        + b(4);
    assert_eq!(page_text::style_charge(&font), want);
    let none = Font { fallbacks: None, ..font.clone() };
    assert_eq!(
        page_text::style_charge(&none),
        want - arc(size_of::<Vec<String>>()) - b(9 * size_of::<String>()) - b(70) - b(4),
        "no fallbacks"
    );
}

/// A page's own block, its lists and its style are in its ledger: a page
/// keeping nothing is its own block; a kept row adds its charge, its block
/// list (made at once at the page's count), its row list and its style.
#[test]
fn b_a_page_s_ledger_is_every_term() {
    use std::mem::size_of;
    let w = WindowText::new();
    assert_eq!(w.live(), WINDOW_OWN, "the window: its own block");
    let p = page(&w, 3);
    assert_eq!(p.live(), PAGE_OWN, "a page keeping nothing: its own block");
    assert_eq!(w.live(), WINDOW_OWN + page_text::block(4 * size_of::<std::rc::Weak<PageText>>()) + PAGE_OWN, "the window's list of pages");
    p.set_shown(true);
    let l = fake(8);
    let row = page_text::row_charge("r0", &l);
    assert!(p.put(1, 0, 5, &key(), "r0".into(), l));
    let lists = p.live() - PAGE_OWN - row - page_text::style_charge(&key().font);
    assert!(lists > 0, "the lists charged");
    assert!(p.put(1, 1, 5, &key(), "r1".into(), fake(8)));
    assert_eq!(p.live(), PAGE_OWN + lists + 2 * row + page_text::style_charge(&key().font), "a second row: its charge alone");
    let before = p.live();
    assert!(!p.put(3, 0, 1, &key(), "r0".into(), fake(8)), "a block past the page's count refused");
    assert_eq!(p.live(), before, "and nothing of it kept");
    p.release_block(1);
    let left = p.live();
    assert!(left > PAGE_OWN && left < PAGE_OWN + lists, "an emptied block frees its row list and style; the block list stays: {left}");
    p.release_all();
    assert_eq!(p.live(), PAGE_OWN, "all let go of: its own block");
}

/// A block's row list too short for its rows is released and made again at
/// the new count (never grown beside its old self); its style stays,
/// charged once.
#[test]
fn b_a_block_grown_is_made_again() {
    let w = WindowText::new();
    let p = page(&w, 1);
    p.set_shown(true);
    for r in 0..4 {
        assert!(p.put(0, r, 4, &key(), format!("r{r}").into(), fake(8)));
    }
    let c0 = p.counts();
    assert!(p.put(0, 5, 8, &key(), "r5".into(), fake(8)));
    assert_eq!(p.counts().since(&c0).released, 4, "its four rows released");
    assert_eq!(p.rows(), 1, "the new row kept");
    let l = fake(8);
    let row = page_text::row_charge("r5", &l);
    let one = p.live();
    let q = page(&w, 1);
    q.set_shown(true);
    assert!(q.put(0, 5, 8, &key(), "r5".into(), l));
    assert_eq!(q.live(), one, "as a block made at 8 at once: {} vs {one}", q.live());
    assert!(one > PAGE_OWN + row, "with its lists and style");
    q.trim(0, 0);
    assert!(q.live() < one - row, "trimmed to none: its row list and style let go of");
}

/// Released rows stay charged for exactly the turnover, freed or not: no
/// per-row bookkeeping to keep.
#[test]
fn b_released_rows_are_charged_for_the_turnover() {
    let w = WindowText::new();
    let p = page(&w, 1);
    p.set_shown(true);
    let l = fake(8);
    let gone = page_text::row_charge("r0", &l);
    assert!(p.put(0, 0, 1, &key(), "r0".into(), l));
    p.release_all();
    assert_eq!(p.live(), PAGE_OWN, "its lists and style freed at once");
    assert_eq!((p.retiring(), w.retiring()), (gone, gone), "the row retiring at once");
    w.tick(0, 1.);
    assert_eq!((p.retiring(), w.retiring()), (gone, gone), "a draw on: still charged (its layout long freed)");
    w.tick(0, 1.);
    assert_eq!((p.retiring(), w.retiring()), (0, 0), "the turnover: let go of");
    drop(p);
    assert_eq!(w.retiring(), 0);
}

/// The window's list of pages: charged at its capacity, grown as `Vec`
/// would with the old list beside the new in the peak, and freed when
/// its last page closes. A closed page takes itself out at once: its own
/// block is freed with it.
#[test]
fn b_the_window_s_list_of_pages() {
    use std::mem::size_of;
    let w = WindowText::new();
    let slot = size_of::<std::rc::Weak<PageText>>();
    let pages: Vec<_> = (0..5).map(|_| page(&w, 1)).collect();
    assert_eq!(w.live(), WINDOW_OWN + page_text::block(8 * slot) + 5 * PAGE_OWN, "five pages: a list of 8");
    assert!(w.peak() >= w.live() + page_text::block(4 * slot), "the old list of 4 beside the new in the peak: {}", w.peak());
    assert_eq!(w.fixed(), w.live(), "nothing kept: all fixed");
    drop(pages);
    assert_eq!(w.live(), WINDOW_OWN, "all closed: the list freed");
}

/// A window with no room for another page's own block: the page keeps
/// nothing (no `PageText`), and the window stays within its room.
#[test]
fn b_a_page_without_room_keeps_nothing() {
    let w = WindowText::new();
    let mut held = Vec::new();
    let pages: Vec<_> = (0..13)
        .map(|k| {
            let p = page(&w, 1);
            p.set_shown(true);
            fill(&p, &format!("p{k}."), 48, &mut held);
            p
        })
        .collect();
    let mut more = Vec::new();
    while let Some(p) = PageText::new(&w, 1) {
        more.push(p);
        assert!(more.len() < 10_000, "a window's room ends");
    }
    eprintln!("B-NO-ROOM: {} more pages' own blocks, then none; the window keeps {}", more.len(), w.live());
    assert!(w.live() <= WINDOW_STEADY, "the window keeps {} > {WINDOW_STEADY}", w.live());
    drop((pages, more));
}
