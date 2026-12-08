//! Agent pages R3, step 3a (Shady S2-P3-1): the chart in one paint layer
//! draws what it drew quad by quad, the whole picture; and optimisation
//! step A (the page's text in one paint layer a surface, Shady's §8
//! ruling) draws what step 2 did. GPUI's headless app with this platform's
//! text system (real glyphs) and its headless GPU renderer, behind a
//! recorder that keeps each rendered scene's picture (every primitive
//! class, in the renderer's own sequence). In each case (the page at 1440
//! × 900, block 1's overlay over block 2, the frame after it with the page
//! reused, the grid clipped in a 1000 × 700 window, the grid scrolled, the
//! dock's menu over it, the app's command palette over it) step A's page,
//! the layered and the quad by quad page give the same scene picture and
//! the same pixels, and a reused frame the rendered one's; and in each,
//! what must cover a block's text (its chart, a grab, the overlay) is
//! drawn over it. The stills (PNG) go to `SYNAPS_STILLS` (default:
//! `page-stills` in the temp dir).
//!
//! The picture ([`Picture`]) is this chart's check, not a general scene
//! oracle (Shady #159 S3-P3-1): it keeps every primitive's whole payload
//! but its draw order (a path's vertices too) and refuses a surface or a
//! native view (its content is not in the scene); identical primitives are
//! told apart by their occurrence, so a sequence of repeated identical
//! primitives keeps its order. The pixels are the backstop. Each case
//! checks that what it compares was drawn: the grid rendered, each way as
//! asked (a layer a block's chart, or none; the text in one layer a
//! surface, or a layer a line), the port's frame fresh. And a change to
//! one block is seen by both.
//!
//! `cargo test -p synaps-desktop --features stills -- page_stills::` (a
//! GPU, no display needed: the feature links the real platform).

use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use gpui_kit::component::{Theme, ThemeMode};
use gpui_kit::{
    AnyWindowHandle, AppContext as _, Bounds, ContentMask, DevicePixels, Entity, HeadlessAppContext, PlatformAtlas,
    PlatformHeadlessRenderer, PrimitiveBatch, ScaledPixels, Scene, SharedString, Size, Window, WindowBounds, WindowOptions, point, px,
    size,
};

use crate::app::AppView;
use crate::page::{self as pages, BLOCKS, Surface, fill_of};
use crate::tabs::Kind;

/// What a scene draws, in the renderer's sequence: each primitive by what
/// it paints (its class and its whole payload: place, clip, colours, atlas
/// tile, a path's vertices; all but its draw order and a path's id) and
/// where it shows (its bounds in its clip).
type Drawn = Vec<(String, [f32; 4])>;

/// The real headless renderer, its scene recorded as it renders an image.
struct Recorder {
    inner: Box<dyn PlatformHeadlessRenderer>,
    last: Arc<Mutex<Drawn>>,
}

thread_local! {
    /// The last recorded scene's draw order and clip of each primitive, in
    /// [`Drawn`]'s sequence ([`orders`]).
    static ORDERS: std::cell::RefCell<Vec<(u32, [f32; 4])>> = const { std::cell::RefCell::new(Vec::new()) };
    /// The last recorded scene's paint layers ([`layers`]).
    static LAYERS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// The paint layers a scene was made with, fresh or replayed (empty ones
/// too): GPUI's scene records each kept primitive once, and a layer's
/// start and its end (`Scene::len`, its paint operations; gpui-pre 0.3.15
/// `scene.rs:131-150`, `:220-250`), so what isn't a primitive is a layer's
/// two operations.
fn layers(scene: &Scene) -> usize {
    let kept = scene.shadows.len()
        + scene.quads.len()
        + scene.paths.len()
        + scene.underlines.len()
        + scene.monochrome_sprites.len()
        + scene.subpixel_sprites.len()
        + scene.polychrome_sprites.len()
        + scene.surfaces.len()
        + scene.native_views.len();
    let ops = scene.len() - kept;
    assert_eq!(ops % 2, 0, "a layer's start and its end: {ops}");
    ops / 2
}

impl PlatformHeadlessRenderer for Recorder {
    fn render_scene_to_image(&mut self, scene: &Scene, size: Size<DevicePixels>) -> anyhow::Result<image::RgbaImage> {
        *self.last.lock().expect("the record") = drawn(scene);
        ORDERS.with(|o| *o.borrow_mut() = orders(scene));
        LAYERS.with(|l| l.set(layers(scene)));
        self.inner.render_scene_to_image(scene, size)
    }

    fn render_scene(&mut self, scene: &Scene, size: Size<DevicePixels>) -> anyhow::Result<()> {
        self.inner.render_scene(scene, size)
    }

    fn sprite_atlas(&self) -> Arc<dyn PlatformAtlas> {
        self.inner.sprite_atlas()
    }
}

/// `{:?}` of a primitive without its draw order (and a path's id).
fn painted_as(class: &str, debug: String) -> String {
    let mut s = debug;
    for field in ["order: ", "id: PathId("] {
        while let Some(at) = s.find(field) {
            let end = s[at..].find(", ").map_or(s.len(), |e| at + e + 2);
            s.replace_range(at..end, "");
        }
    }
    format!("{class} {s}")
}

fn shown(b: &Bounds<ScaledPixels>, m: &ContentMask<ScaledPixels>) -> [f32; 4] {
    let r = |b: &Bounds<ScaledPixels>| {
        let (x, y) = (b.origin.x.as_f32(), b.origin.y.as_f32());
        [x, y, x + b.size.width.as_f32(), y + b.size.height.as_f32()]
    };
    let (a, c) = (r(b), r(&m.bounds));
    [a[0].max(c[0]), a[1].max(c[1]), a[2].min(c[2]), a[3].min(c[3])]
}

fn drawn(scene: &Scene) -> Drawn {
    let mut out = Vec::new();
    for batch in scene.batches() {
        match batch {
            PrimitiveBatch::Shadows(r) => {
                out.extend(scene.shadows[r].iter().map(|p| (painted_as("shadow", format!("{p:?}")), shown(&p.bounds, &p.content_mask))))
            }
            PrimitiveBatch::Quads(r) => {
                out.extend(scene.quads[r].iter().map(|p| (painted_as("quad", format!("{p:?}")), shown(&p.bounds, &p.content_mask))))
            }
            // gpui-pre 0.3.15 keeps a painted path's fields private; its paint
            // (public) is what it appends for the renderer. Its bounds are the
            // path's own extent (0.3.12's `Path::bounds`), not the painted
            // one's antialiasing margin.
            PrimitiveBatch::Paths(r) => out.extend(scene.paths[r].iter().map(|p| {
                let (mut paints, mut curves, mut tiles) = (Vec::new(), Vec::new(), Vec::new());
                p.append_to(&mut paints, &mut curves, &mut tiles);
                let paint = paints.last().expect("a path's paint");
                (painted_as("path", format!("{p:?}")), shown(&paint.bounds, &paint.content_mask))
            })),
            PrimitiveBatch::Underlines(r) => out
                .extend(scene.underlines[r].iter().map(|p| (painted_as("underline", format!("{p:?}")), shown(&p.bounds, &p.content_mask)))),
            PrimitiveBatch::MonochromeSprites { range, .. } => out.extend(
                scene.monochrome_sprites[range].iter().map(|p| (painted_as("glyph", format!("{p:?}")), shown(&p.bounds, &p.content_mask))),
            ),
            PrimitiveBatch::SubpixelSprites { range, .. } => out.extend(
                scene.subpixel_sprites[range].iter().map(|p| (painted_as("subpixel", format!("{p:?}")), shown(&p.bounds, &p.content_mask))),
            ),
            PrimitiveBatch::PolychromeSprites { range, .. } => out.extend(
                scene.polychrome_sprites[range].iter().map(|p| (painted_as("image", format!("{p:?}")), shown(&p.bounds, &p.content_mask))),
            ),
            // A surface's content (a video frame) is not in the scene: a
            // picture with one would compare its place alone.
            PrimitiveBatch::Surfaces(r) => assert!(r.is_empty(), "a surface: its content can't be compared"),
            // A platform view (gpui-pre 0.3.15) shows through the scene: its
            // content isn't in it either.
            PrimitiveBatch::NativeViews(r) => assert!(r.is_empty(), "a native view: its content can't be compared"),
        }
    }
    out
}

/// Each primitive's draw order and clip (its content mask), in [`drawn`]'s
/// sequence (a path's order is private: `u32::MAX`). The clip tells a
/// block's own lines ([`covers`]).
fn orders(scene: &Scene) -> Vec<(u32, [f32; 4])> {
    let m = |m: &ContentMask<ScaledPixels>| shown(&m.bounds, m);
    let mut out = Vec::new();
    for batch in scene.batches() {
        match batch {
            PrimitiveBatch::Shadows(r) => out.extend(scene.shadows[r].iter().map(|p| (p.order, m(&p.content_mask)))),
            PrimitiveBatch::Quads(r) => out.extend(scene.quads[r].iter().map(|p| (p.order, m(&p.content_mask)))),
            PrimitiveBatch::Paths(r) => out.extend(scene.paths[r].iter().map(|_| (u32::MAX, [0.; 4]))),
            PrimitiveBatch::Underlines(r) => out.extend(scene.underlines[r].iter().map(|p| (p.order, m(&p.content_mask)))),
            PrimitiveBatch::MonochromeSprites { range, .. } => {
                out.extend(scene.monochrome_sprites[range].iter().map(|p| (p.order, m(&p.content_mask))))
            }
            PrimitiveBatch::SubpixelSprites { range, .. } => {
                out.extend(scene.subpixel_sprites[range].iter().map(|p| (p.order, m(&p.content_mask))))
            }
            PrimitiveBatch::PolychromeSprites { range, .. } => {
                out.extend(scene.polychrome_sprites[range].iter().map(|p| (p.order, m(&p.content_mask))))
            }
            PrimitiveBatch::Surfaces(r) => assert!(r.is_empty()),
            PrimitiveBatch::NativeViews(r) => assert!(r.is_empty()),
        }
    }
    out
}

/// A scene's picture: every primitive (sorted), and for every two whose
/// shown parts overlap, which the renderer draws first (across classes).
/// Identical primitives are told apart by their occurrence in the draw
/// order (`#k`): each has an identity of its own, so every overlapping
/// pair is kept, a repeated one's included.
#[derive(PartialEq, Debug, Clone)]
struct Picture {
    keys: Vec<String>,
    /// (lower key's index, higher's, the lower drawn first).
    pairs: Vec<(u32, u32, bool)>,
}

impl Picture {
    fn of(drawn: &Drawn) -> Picture {
        let mut seen: std::collections::HashMap<&str, u32> = std::collections::HashMap::new();
        let named: Vec<String> = drawn
            .iter()
            .map(|(k, _)| {
                let n = seen.entry(k.as_str()).or_default();
                *n += 1;
                format!("{k} #{}", *n - 1)
            })
            .collect();
        let mut keys = named.clone();
        keys.sort();
        let ids: Vec<u32> = named.iter().map(|k| keys.binary_search(k).expect("its key") as u32).collect();
        // Overlaps found cell by cell (32 device px); each cell's list is in
        // draw order.
        let mut cells: std::collections::HashMap<(i32, i32), Vec<usize>> = std::collections::HashMap::new();
        for (i, (_, r)) in drawn.iter().enumerate() {
            if r[2] - r[0] <= 0.01 || r[3] - r[1] <= 0.01 {
                continue;
            }
            for x in (r[0] / 32.).floor() as i32..=(r[2] / 32.).floor() as i32 {
                for y in (r[1] / 32.).floor() as i32..=(r[3] / 32.).floor() as i32 {
                    cells.entry((x, y)).or_default().push(i);
                }
            }
        }
        let over = |a: [f32; 4], b: [f32; 4]| a[0].max(b[0]) < a[2].min(b[2]) && a[1].max(b[1]) < a[3].min(b[3]);
        let mut pairs = std::collections::HashSet::new();
        for seq in cells.values() {
            for (n, &i) in seq.iter().enumerate() {
                for &j in &seq[n + 1..] {
                    let (a, b) = (ids[i], ids[j]);
                    if over(drawn[i].1, drawn[j].1) {
                        pairs.insert(if a < b { (a, b, true) } else { (b, a, false) });
                    }
                }
            }
        }
        let mut pairs: Vec<_> = pairs.into_iter().collect();
        pairs.sort_unstable();
        Picture { keys, pairs }
    }

    fn count(&self, class: &str) -> usize {
        // `class ` then its payload: "quad Quad { .. } #0".
        self.keys.iter().filter(|k| k.starts_with(class)).count()
    }

    /// DIAG: everything that differs from `other`, one a line.
    fn diff_all(&self, other: &Picture) -> String {
        let only = |a: &Vec<String>, b: &Vec<String>| a.iter().filter(|k| b.binary_search(k).is_err()).cloned().collect::<Vec<_>>();
        let pairs = |a: &Picture, b: &Picture| {
            a.pairs
                .iter()
                .filter(|p| b.pairs.binary_search(p).is_err())
                .map(|&(i, j, first)| format!("{} {} {}", a.keys[i as usize], if first { "under" } else { "over" }, a.keys[j as usize]))
                .collect::<Vec<_>>()
        };
        let mut out = format!(
            "{} and {} primitives, {} and {} overlapping pairs\n",
            self.keys.len(),
            other.keys.len(),
            self.pairs.len(),
            other.pairs.len()
        );
        for (what, v) in [
            ("ONLY-FIRST", only(&self.keys, &other.keys)),
            ("ONLY-SECOND", only(&other.keys, &self.keys)),
            ("PAIR-ONLY-FIRST", pairs(self, other)),
            ("PAIR-ONLY-SECOND", pairs(other, self)),
        ] {
            out += &format!("{what} {}\n", v.len());
            for k in v {
                out += &format!("{what} {k}\n");
            }
        }
        out
    }

    /// What differs from `other`, a few of each.
    fn diff(&self, other: &Picture) -> String {
        let only = |a: &Vec<String>, b: &Vec<String>| a.iter().filter(|k| b.binary_search(k).is_err()).take(3).cloned().collect::<Vec<_>>();
        let pairs = |a: &Picture, b: &Picture| {
            a.pairs
                .iter()
                .filter(|p| b.pairs.binary_search(p).is_err())
                .take(3)
                .map(|&(i, j, first)| format!("{} {} {}", a.keys[i as usize], if first { "under" } else { "over" }, a.keys[j as usize]))
                .collect::<Vec<_>>()
        };
        format!(
            "{} and {} primitives, {} and {} overlapping pairs; only the first {:?}; only the second {:?}; pairs only the first's {:?}; only the second's {:?}",
            self.keys.len(),
            other.keys.len(),
            self.pairs.len(),
            other.pairs.len(),
            only(&self.keys, &other.keys),
            only(&other.keys, &self.keys),
            pairs(self, other),
            pairs(other, self)
        )
    }
}

/// The app with real glyphs and the recorded real renderer.
fn app(last: Arc<Mutex<Drawn>>) -> HeadlessAppContext {
    let text = gpui_kit::platform::current_platform(true).text_system();
    HeadlessAppContext::with_platform(text, Arc::new(crate::glyph::Sprites), move || {
        let inner = gpui_kit::platform::current_headless_renderer()?.ok_or_else(|| anyhow::anyhow!("no headless renderer"))?;
        Ok(Some(Box::new(Recorder { inner, last: last.clone() }) as Box<dyn PlatformHeadlessRenderer>))
    })
}

/// Frames until the window asks for none, the clock on a little each.
fn settle(cx: &mut HeadlessAppContext, w: AnyWindowHandle, view: &Entity<AppView>) {
    for _ in 0..40 {
        let d = std::time::Duration::from_millis(50);
        cx.update(|cx| view.read(cx).fx.set_clock(view.read(cx).fx.tick() + d));
        cx.advance_clock(d);
        cx.run_until_parked();
        let ran = cx.update_window(w, |_, window, cx| window.simulate_next_frame(cx)).expect("the window");
        cx.run_until_parked();
        if ran == 0 {
            break;
        }
    }
}

/// The demo's window at `w` × `h`, Motion off, its page open.
fn open(cx: &mut HeadlessAppContext, w: f32, h: f32) -> (AnyWindowHandle, Entity<AppView>, Entity<pages::Page>) {
    let (window, view) = cx.update(|cx| {
        let bounds = Bounds { origin: Default::default(), size: size(px(w), px(h)) };
        let options = WindowOptions { window_bounds: Some(WindowBounds::Windowed(bounds)), ..Default::default() };
        crate::beat::open_window(options, cx, true, |window, cx| {
            cx.new(|cx| {
                OPENED.with(|o| o.set(Some(std::time::Instant::now())));
                let v = AppView::new(None, Some(crate::demo::events()), window, cx);
                v.fx.pin_clock();
                v
            })
        })
        .expect("a window")
    });
    cx.run_until_parked();
    settle(cx, window, &view);
    cx.update_window(window, |_, win, cx| view.update(cx, |v, cx| v.open_page(BLOCKS, win, cx))).expect("the window");
    cx.run_until_parked();
    settle(cx, window, &view);
    assert_eq!(cx.update(|cx| view.read(cx).model.tabs.view()), Some(Kind::Page), "the page on screen");
    let page = cx.update(|cx| view.read(cx).page.clone()).expect("its page");
    (window, view, page)
}

fn init(cx: &mut HeadlessAppContext) {
    cx.update(|cx| {
        gpui_kit::init(cx);
        Theme::change(ThemeMode::Dark, None, cx);
        crate::fonts::register(cx);
        let (theme, raw, _, _) = crate::theme::resolve_theme(None, None, None, None, None);
        let text = crate::theme::Panels::default().text_size;
        crate::theme::apply(crate::theme::Choice { theme, raw, accent: None, text }, cx);
        crate::app::bind_keys(cx);
        cx.set_global(crate::motion::Setting { level: Some(crate::motion::Level::Off), lock: None });
        crate::motion::Level::apply(cx);
    });
}

thread_local! {
    /// DIAG: when the last window was opened (the demo's sessions' `now`).
    static OPENED: std::cell::Cell<Option<std::time::Instant>> = const { std::cell::Cell::new(None) };
    static FAILS: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
}

/// DIAG: the wall clock as the rail reads it, and the time since the window opened.
fn clock() -> String {
    let now = crate::chrome::now_secs();
    let ahead = crate::chrome::WALL_AHEAD.with(std::cell::Cell::get);
    let since = OPENED.with(std::cell::Cell::get).map_or(-1., |t| t.elapsed().as_secs_f64());
    format!("wall {now} (second {} of its minute, {ahead} s ahead), {since:.3} s since the window opened", now.rem_euclid(60))
}

/// DIAG: a mismatch's evidence kept under a name of its own: both stills,
/// every difference, and the clocks.
fn keep(what: &str, first: &(Picture, image::RgbaImage), second: &(Picture, image::RgbaImage), apart: (usize, usize), when: &str) {
    let dir = std::env::var_os("SYNAPS_STILLS").map_or_else(|| std::env::temp_dir().join("page-stills"), PathBuf::from);
    let k = FAILS.with(|f| {
        f.set(f.get() + 1);
        f.get()
    });
    let dir = dir.join(format!("fail-{}-{k}-{what}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("the failure's directory");
    first.1.save(dir.join("first.png")).expect("a still");
    second.1.save(dir.join("second.png")).expect("a still");
    let text = format!("{what}\npixels apart {apart:?}\n{when}\n{}", first.0.diff_all(&second.0));
    std::fs::write(dir.join("diff.txt"), text).expect("the diff");
    eprintln!("STILLS-FAIL kept {}", dir.display());
}

/// The window's last frame: its picture and its pixels, the still saved.
fn shot(cx: &mut HeadlessAppContext, w: AnyWindowHandle, last: &Arc<Mutex<Drawn>>, name: &str) -> (Picture, image::RgbaImage) {
    let image = cx.capture_screenshot(w).expect("a still");
    let picture = Picture::of(&last.lock().expect("the record"));
    let dir = std::env::var_os("SYNAPS_STILLS").map_or_else(|| std::env::temp_dir().join("page-stills"), PathBuf::from);
    std::fs::create_dir_all(&dir).expect("the stills' directory");
    let path = dir.join(format!("{name}.png"));
    image.save(&path).expect("the still written");
    eprintln!("STILL {}", path.display());
    (picture, image)
}

/// Pixels that differ, and the most any channel of one does.
fn pixels_apart(a: &image::RgbaImage, b: &image::RgbaImage) -> (usize, u8) {
    assert_eq!(a.dimensions(), b.dimensions(), "the same size");
    a.pixels().zip(b.pixels()).fold((0, 0), |(n, most), (p, q)| {
        let d = p.0.iter().zip(q.0.iter()).map(|(x, y)| x.abs_diff(*y)).max().unwrap_or(0);
        (n + usize::from(d > 0), most.max(d))
    })
}

/// The page's ways (name, the chart layered, its text in one layer a
/// surface, a block's rows one text element): step C's first, step A's,
/// step C's rows with GPUI's line painter, step 2's, step 1b's.
const WAYS: [(&str, bool, bool, bool); 5] = [
    ("c", true, true, true),
    ("a", true, true, false),
    ("c-gpui", true, false, true),
    ("layered", true, false, false),
    ("quads", false, false, false),
];

/// In a drawn scene, for every two primitives that overlap where they
/// show, one `top` and the other a glyph `glyph` takes (by its index in
/// the scene), `pair` taking the two (the top's index, the glyph's): how
/// many draw the `top` one after the glyph (over it), and how many before
/// (under it).
fn over_glyphs(
    drawn: &Drawn,
    top: impl Fn(&str, [f32; 4]) -> bool,
    glyph: impl Fn(usize) -> bool,
    pair: impl Fn(usize, usize) -> bool,
) -> (usize, usize) {
    let glyph = |i: usize| (drawn[i].0.starts_with("glyph ") || drawn[i].0.starts_with("subpixel ")) && glyph(i);
    let mut cells: std::collections::HashMap<(i32, i32), Vec<usize>> = std::collections::HashMap::new();
    for (i, (k, r)) in drawn.iter().enumerate() {
        if r[2] - r[0] <= 0.01 || r[3] - r[1] <= 0.01 || !(glyph(i) || top(k, *r)) {
            continue;
        }
        for x in (r[0] / 32.).floor() as i32..=(r[2] / 32.).floor() as i32 {
            for y in (r[1] / 32.).floor() as i32..=(r[3] / 32.).floor() as i32 {
                cells.entry((x, y)).or_default().push(i);
            }
        }
    }
    let over = |a: [f32; 4], b: [f32; 4]| a[0].max(b[0]) < a[2].min(b[2]) && a[1].max(b[1]) < a[3].min(b[3]);
    let mut pairs = std::collections::HashSet::new();
    for seq in cells.values() {
        for (n, &i) in seq.iter().enumerate() {
            for &j in &seq[n + 1..] {
                let ((ki, ri), (kj, rj)) = (&drawn[i], &drawn[j]);
                if !over(*ri, *rj) {
                    continue;
                }
                // i is drawn before j (each cell's list is in draw order).
                if top(ki, *ri) && glyph(j) && pair(i, j) {
                    pairs.insert((i, j, false));
                } else if glyph(i) && top(kj, *rj) && pair(j, i) {
                    pairs.insert((j, i, true));
                }
            }
        }
    }
    let after = pairs.iter().filter(|p| p.2).count();
    (after, pairs.len() - after)
}

/// Each block's body fill on screen: (the block, its index in the scene,
/// where it shows). A block's own lines are clipped to its body, so their
/// clip is where its fill shows.
fn bodies(drawn: &Drawn) -> Vec<(usize, usize, [f32; 4])> {
    let fills: Vec<String> = (0..BLOCKS).map(|i| format!("Solid({:?})", fill_of(Surface::Block(i)))).collect();
    let mut out = Vec::new();
    for (n, (k, r)) in drawn.iter().enumerate() {
        if k.starts_with("quad ")
            && r[2] - r[0] > 50.
            && r[3] - r[1] > 4.
            && let Some(i) = fills.iter().position(|f| k.contains(f.as_str()))
        {
            out.push((i, n, *r));
        }
    }
    out
}

fn same_rect(a: [f32; 4], b: [f32; 4]) -> bool {
    a.iter().zip(b).all(|(x, y)| (x - y).abs() < 0.5)
}

/// What must cover a block's text, and does: its chart's quads (1 px
/// wide, its fill) over its rows; a grab's fill over its block's rows it
/// crosses; block 1's overlay over the text of any block it crosses. A
/// block's text is its lines' glyphs (clipped to its body: [`bodies`]);
/// the app's menu or palette over the page, and their text, are not the
/// page's, and a block's chart under a sibling's text (a narrow block's
/// chart past its edge, painted before the sibling) is not its own.
fn covers(drawn: &Drawn, name: &str, way: &str) -> [(usize, usize); 3] {
    let solid = |s: Surface| format!("Solid({:?})", fill_of(s));
    let blocks: Vec<String> = (0..BLOCKS).map(|i| solid(Surface::Block(i))).collect();
    let (grab, overlay) = (solid(Surface::Grab), solid(Surface::Overlay));
    let bodies = bodies(drawn);
    let mine = ORDERS.with(|o| o.borrow().clone());
    assert_eq!(mine.len(), drawn.len(), "{name} {way}: the orders are the picture's");
    // The block whose text glyph `i` is; the block whose chart quad `i` is;
    // the block a grab `i` is on.
    let text_of = |i: usize| bodies.iter().find(|(_, _, r)| same_rect(*r, mine[i].1)).map(|(b, _, _)| *b);
    let chart_of = |i: usize| blocks.iter().position(|b| drawn[i].0.contains(b.as_str()));
    let inside = |a: [f32; 4], b: [f32; 4]| a[0] >= b[0] - 0.5 && a[1] >= b[1] - 0.5 && a[2] <= b[2] + 0.5 && a[3] <= b[3] + 0.5;
    let grab_on = |i: usize| bodies.iter().find(|(_, _, r)| inside(drawn[i].1, *r)).map(|(b, _, _)| *b);
    let text = |i: usize| text_of(i).is_some();
    let chart = over_glyphs(
        drawn,
        |k, r| k.starts_with("quad ") && r[2] - r[0] < 4. && blocks.iter().any(|b| k.contains(b.as_str())),
        text,
        |q, g| chart_of(q) == text_of(g),
    );
    let grab = over_glyphs(drawn, |k, _| k.starts_with("quad ") && k.contains(grab.as_str()), text, |q, g| grab_on(q) == text_of(g));
    let overlay = over_glyphs(drawn, |k, _| k.starts_with("quad ") && k.contains(overlay.as_str()), text, |_, _| true);
    for (what, (over, under)) in [("a chart", chart), ("a grab", grab), ("the overlay", overlay)] {
        assert_eq!(under, 0, "{name} {way}: {what} under a block's glyphs it crosses ({over} over)");
    }
    assert!(chart.0 > 0, "{name} {way}: a chart over the text it crosses: {chart:?}");
    [chart, grab, overlay]
}

/// The page drawn its three ways ([`WAYS`]: each page view rendered each
/// way, and checked drawn so), then the frame after each (the app's view
/// rendered, the page reused): the same picture and pixels every way,
/// glyphs in it; and in each, what must cover a block's text over it
/// ([`covers`]); and GPUI's scene made with a layer a surface step A's way,
/// where step 2's has one a line ([`layers`]). The picture can't tell the
/// two apart: GPUI 0.3.15's bounds tree already gives a line overlapping
/// only its block's fill the fill's draw order (`bounds_tree.rs:205-220`: a
/// later glyph shares the order of an earlier quad it covers, drawn first
/// by kind), so step A changes how many layers (and bounds-tree inserts)
/// make the scene, not what it draws.
fn case(
    cx: &mut HeadlessAppContext,
    w: AnyWindowHandle,
    view: &Entity<AppView>,
    page: &Entity<pages::Page>,
    last: &Arc<Mutex<Drawn>>,
    name: &str,
) -> [(usize, usize); 3] {
    let (gate, grid, head, dock) =
        cx.update(|cx| (page.read(cx).gate.clone(), page.read(cx).grid.clone(), page.read(cx).head.clone(), page.read(cx).dock.clone()));
    let mut got = Vec::new();
    let mut cover = [(0, 0); 3];
    let mut census = Vec::new();
    for (way, layered, one, text) in WAYS {
        let (renders, layers, n) = (gate.renders(pages::Which::Grid), gate.chart_layers.get(), gate.samples.borrow().len());
        let (base, own, blocks) = (gate.base_layers.get(), gate.text_own_layer.get(), gate.block_texts.get());
        gate.layered.set(layered);
        gate.one_layer.set(one);
        gate.one_text.set(text);
        grid.update(cx, |_, cx| cx.notify());
        head.update(cx, |_, cx| cx.notify());
        dock.update(cx, |_, cx| cx.notify());
        cx.run_until_parked();
        settle(cx, w, view);
        // What is compared was drawn so: the grid rendered, its charts each
        // in a layer (one a block's chart: some on screen) or none, the
        // text in one layer a surface (none in its own) or in its own (none
        // in one), in a fresh frame of the port's.
        assert!(gate.renders(pages::Which::Grid) > renders, "{name} {way}: the grid rendered");
        let painted = gate.chart_layers.get() - layers;
        assert!(if layered { painted > 0 } else { painted == 0 }, "{name} {way}: {painted} chart layers painted");
        let (base, own) = (gate.base_layers.get() - base, gate.text_own_layer.get() - own);
        assert!(if one { base > 0 && own == 0 } else { base == 0 && own > 0 }, "{name} {way}: {base} one layers, {own} lines in their own");
        let blocks = gate.block_texts.get() - blocks;
        assert!(if text { blocks > 0 } else { blocks == 0 }, "{name} {way}: {blocks} blocks' rows laid out as one text element");
        assert!(gate.samples.borrow()[n..].iter().any(|s| s.rendered), "{name} {way}: the port's frame fresh");
        let fresh = shot(cx, w, last, &format!("page-{name}-{way}"));
        let fresh_at = clock();
        census.push(LAYERS.with(|l| l.get()));
        cover = covers(&last.lock().expect("the record"), name, way);
        // DIAG: PAGES_STILLS_WALL_JUMP=<case>-<way> puts the wall clock 61 s
        // ahead (a new minute) before that way's reused frame.
        if std::env::var("PAGES_STILLS_WALL_JUMP").is_ok_and(|j| j == format!("{name}-{way}")) {
            crate::chrome::WALL_AHEAD.with(|a| a.set(a.get() + 61));
            eprintln!("STILLS-JUMP {name} {way}: the wall clock 61 s ahead");
        }
        let n = gate.samples.borrow().len();
        view.update(cx, |_, cx| cx.notify());
        cx.run_until_parked();
        settle(cx, w, view);
        let s = gate.samples.borrow()[n..].to_vec();
        assert!(!s.is_empty() && s.iter().all(|s| !s.rendered), "{name} {way}: the next frame reused the page: {s:?}");
        let reused = shot(cx, w, last, &format!("page-{name}-{way}-reused"));
        let reused_at = clock();
        let (same, apart) = (reused.0 == fresh.0, pixels_apart(&reused.1, &fresh.1));
        eprintln!("STILLS-TIME {name} {way}: fresh at {fresh_at}; reused at {reused_at}; same picture {same}, pixels apart {apart:?}");
        if !same || apart != (0, 0) {
            keep(&format!("{name}-{way}-reused-vs-fresh"), &reused, &fresh, apart, &format!("fresh at {fresh_at}\nreused at {reused_at}"));
        }
        assert!(
            same,
            "{name} {way}: the reused frame's picture is the rendered one's: {}; pixels apart {apart:?}",
            reused.0.diff(&fresh.0)
        );
        assert_eq!(apart, (0, 0), "{name} {way}: the reused frame's pixels are the rendered one's");
        got.push(fresh);
    }
    let (a, ai) = &got[0];
    for ((p, pi), (way, _, _, _)) in got.iter().zip(WAYS).skip(1) {
        let (same, apart) = (a == p, pixels_apart(ai, pi));
        if !same || apart != (0, 0) {
            keep(&format!("{name}-c-vs-{way}"), &got[0], &(p.clone(), pi.clone()), apart, &format!("compared at {}", clock()));
        }
        assert!(same, "{name}: the same picture step C's way and {way}'s: {}; pixels apart {apart:?}", a.diff(p));
        assert_eq!(apart, (0, 0), "{name}: the same pixels step C's way and {way}'s");
    }
    // GPUI's scene's own census: step A's way has a layer a surface where
    // step 2's had one a line (303 lines, 27 surfaces), and step 2's a layer
    // a chart more than step 1b's.
    let (lines, surfaces) = (BLOCKS * (pages::ROWS + 1) + 12 + 3 + pages::TAIL, BLOCKS + 3);
    assert_eq!(census[0], census[1], "{name}: layers step C's way and step A's");
    assert_eq!(census[2], census[3], "{name}: layers step C's rows with GPUI's lines and step 2's way");
    assert_eq!(census[3] - census[1], lines - surfaces, "{name}: layers step 2's way {} and step A's {}", census[3], census[1]);
    assert_eq!(census[3] - census[4], BLOCKS, "{name}: layers step 2's way {} and step 1b's {}", census[3], census[4]);
    eprintln!(
        "PAGE-STILL {name}: {} primitives ({} quads, {} glyphs, {} other), {} overlapping pairs; over glyphs (over, under): chart {:?}, grab {:?}, overlay {:?}; pixels apart (0, 0) every way; the scene's layers (C, A, C with GPUI's lines, step 2, step 1b) {census:?}",
        a.keys.len(),
        a.count("quad"),
        a.count("glyph"),
        a.keys.len() - a.count("quad") - a.count("glyph"),
        a.pairs.len(),
        cover[0],
        cover[1],
        cover[2]
    );
    assert!(a.count("glyph") > 100, "{name}: the page's glyphs drawn");
    gate.layered.set(true);
    gate.one_layer.set(true);
    gate.one_text.set(true);
    grid.update(cx, |_, cx| cx.notify());
    head.update(cx, |_, cx| cx.notify());
    dock.update(cx, |_, cx| cx.notify());
    cx.run_until_parked();
    settle(cx, w, view);
    cover
}

/// Step A's painter beside GPUI's on lines it paints and lines it leaves
/// to GPUI ([`pages::LinesProbe`]: plain, with emoji, with marks the
/// shaper moves up or down, clipped by a narrower box, underlined, struck
/// through, on a background, centred, two lines, wrapped, and a line
/// outside any one layer): the same picture and pixels with the probe's one
/// layer on and off, each with its cases drawn as step C's one text
/// element ([`pages::BlockLines`]: all but the wrapped one) and as a text
/// element a row; its emoji drawn as images every way, the clipped
/// line's glyphs past its box left unpainted (as GPUI leaves them), and the
/// marks moved (so a glyph's own vertical offset is in the picture).
#[test]
fn step_a_lines_draw_what_gpuis_did() {
    let last = Arc::new(Mutex::new(Vec::new()));
    let mut cx = app(last.clone());
    init(&mut cx);
    let (w, probe) = cx.update(|cx| {
        let bounds = Bounds { origin: Default::default(), size: size(px(420.), px(760.)) };
        let options = WindowOptions { window_bounds: Some(WindowBounds::Windowed(bounds)), ..Default::default() };
        let w = cx.open_window(options, |window, cx| cx.new(|_| pages::LinesProbe::new(window))).expect("a window");
        let probe = w.update(cx, |_, _, cx| cx.entity()).expect("the probe");
        (AnyWindowHandle::from(w), probe)
    });
    cx.run_until_parked();
    let gate = cx.update(|cx| probe.read(cx).gate.clone());
    let moved = cx
        .update_window(w, |_, window, _| {
            let marks = SharedString::from(pages::MARKS);
            let run = Window::text_style(window).to_run(marks.len());
            let line = window.text_system().shape_line(marks, px(12.), &[run], None);
            line.runs.iter().flat_map(|r| &r.glyphs).filter(|g| g.position.y != px(0.)).count()
        })
        .expect("the window");
    assert!(moved > 0, "a mark the shaper moves up or down: {:?}", pages::MARKS);
    let mut got = Vec::new();
    for (one, text) in [(true, true), (true, false), (false, true), (false, false)] {
        let culled = gate.glyphs_culled.get();
        let (base, inl, blocks) = (gate.base_layers.get(), gate.text_in_layer.get(), gate.block_texts.get());
        gate.one_layer.set(one);
        gate.one_text.set(text);
        probe.update(&mut cx, |_, cx| cx.notify());
        cx.run_until_parked();
        for _ in 0..3 {
            cx.update_window(w, |_, window, cx| window.simulate_next_frame(cx)).expect("the window");
            cx.run_until_parked();
        }
        let s = shot(&mut cx, w, &last, &format!("lines-one-{one}-text-{text}"));
        let blocks = gate.block_texts.get() - blocks;
        assert!(if text { blocks > 0 } else { blocks == 0 }, "one layer {one}, one text {text}: {blocks} cases as one text element");
        let (base, inl) = (gate.base_layers.get() - base, gate.text_in_layer.get() - inl);
        assert!(if one { base > 0 && inl > 0 } else { base == 0 && inl == 0 }, "one layer {one}: {base} one layers, {inl} lines in one");
        let culled = gate.glyphs_culled.get() - culled;
        assert!(if one { culled > 0 } else { culled == 0 }, "one layer {one}: {culled} glyphs left unpainted past their clip");
        got.push(s);
    }
    let (a, ai) = &got[0];
    for (k, (b, bi)) in got.iter().enumerate().skip(1) {
        assert!(a == b, "the same picture every way ({k}): {}", a.diff(b));
        assert_eq!(pixels_apart(ai, bi), (0, 0), "the same pixels every way ({k})");
    }
    eprintln!(
        "PAGE-STILL lines: {moved} marks moved; {} primitives ({} glyphs, {} images, {} quads, {} underlines)",
        a.keys.len(),
        a.count("glyph"),
        a.count("image"),
        a.count("quad"),
        a.count("underline")
    );
    assert!(a.count("image") > 0 && a.count("glyph") > 50, "the emoji and the text drawn");
}

/// What [`covers`] counts is order: the same quad and glyph drawn the other
/// way round are counted under, and a quad that isn't one is not counted.
#[test]
fn over_glyphs_counts_the_order_both_ways() {
    let (q, g, other) = ("quad Q".to_string(), "glyph G".to_string(), "quad R".to_string());
    let at = [0., 0., 10., 10.];
    let is_q = |k: &str, _: [f32; 4]| k == "quad Q";
    let (any, both) = (|_: usize| true, |_: usize, _: usize| true);
    assert_eq!(over_glyphs(&vec![(g.clone(), at), (q.clone(), at)], is_q, any, both), (1, 0), "over");
    assert_eq!(over_glyphs(&vec![(q.clone(), at), (g.clone(), at)], is_q, any, both), (0, 1), "under");
    assert_eq!(over_glyphs(&vec![(q.clone(), at), (g.clone(), at)], is_q, |_| false, both), (0, 0), "not a glyph it takes");
    assert_eq!(over_glyphs(&vec![(q.clone(), at), (g.clone(), at)], is_q, any, |_, _| false), (0, 0), "not a pair it takes");
    assert_eq!(over_glyphs(&vec![(g.clone(), at), (other, at)], is_q, any, both), (0, 0), "not a top");
    assert_eq!(over_glyphs(&vec![(g, at), (q, [20., 20., 30., 30.])], is_q, any, both), (0, 0), "apart");
}

/// Repeated identical translucent primitives keep their order: two
/// sequences of the same primitives that overlap in a different order
/// are different pictures (a set of key pairs, as the picture was, made
/// them one).
#[test]
fn a_picture_keeps_the_order_of_repeated_primitives() {
    let (a, b) = ("quad A (translucent)".to_string(), "quad B (translucent)".to_string());
    let at = [0., 0., 10., 10.];
    let seq = |keys: [&String; 4]| -> Drawn { keys.iter().map(|k| ((*k).clone(), at)).collect() };
    let one = Picture::of(&seq([&a, &b, &a, &b]));
    let two = Picture::of(&seq([&b, &a, &b, &a]));
    assert_eq!(one.keys, two.keys, "the same primitives");
    assert_ne!(one, two, "drawn in another order");
    assert_eq!(Picture::of(&seq([&a, &b, &a, &b])), one, "the same sequence, the same picture");
}

/// A change to one block's chart is seen: in the picture and in the
/// pixels (what the cases compare can fail).
#[test]
fn a_change_to_one_block_is_seen() {
    let last = Arc::new(Mutex::new(Vec::new()));
    let mut cx = app(last.clone());
    init(&mut cx);
    let (w, view, page) = open(&mut cx, 1440., 900.);
    let before = shot(&mut cx, w, &last, "page-change-before");
    let block = cx.update(|cx| page.read(cx).blocks[0].clone());
    block.update(&mut cx, |b, cx| {
        b.value += 1;
        cx.notify();
    });
    cx.run_until_parked();
    settle(&mut cx, w, &view);
    let after = shot(&mut cx, w, &last, "page-change-after");
    assert!(before.0 != after.0, "the picture sees it");
    let (n, most) = pixels_apart(&before.1, &after.1);
    eprintln!("PAGE-STILL change: {}; pixels apart {n} (most {most})", before.0.diff(&after.0));
    assert!(n > 0, "the pixels see it");
}

/// The page its three ways ([`case`]), in each case: the page at 1440 ×
/// 900; block 1's overlay over block 2 (drawn over its text every way);
/// the grid scrolled; the dock's menu over it; the app's command palette
/// over it; the grid clipped in a 1000 × 700 window.
#[test]
fn a_layered_chart_draws_the_same_picture_and_pixels() {
    let last = Arc::new(Mutex::new(Vec::new()));
    let mut cx = app(last.clone());
    init(&mut cx);
    let (w, view, page) = open(&mut cx, 1440., 900.);
    let full = case(&mut cx, w, &view, &page, &last, "full");
    assert!(full[1].0 > 0, "full: a grab over its block's text: {:?}", full[1]);
    assert_eq!(full[2], (0, 0), "full: no overlay drawn");
    let b1 = cx.update(|cx| page.read(cx).blocks[1].clone());
    b1.update(&mut cx, |b, cx| {
        b.overlay = true;
        cx.notify();
    });
    cx.run_until_parked();
    settle(&mut cx, w, &view);
    let overlay = case(&mut cx, w, &view, &page, &last, "overlay");
    assert!(overlay[2].0 > 0, "overlay: block 1's overlay over block 2's text: {:?}", overlay[2]);
    b1.update(&mut cx, |b, cx| {
        b.overlay = false;
        cx.notify();
    });
    cx.run_until_parked();
    settle(&mut cx, w, &view);
    let grid = cx.update(|cx| page.read(cx).grid.clone());
    grid.update(&mut cx, |g, cx| {
        g.scroll.set_offset(point(px(0.), px(-150.)));
        cx.notify();
    });
    cx.run_until_parked();
    settle(&mut cx, w, &view);
    assert!(cx.update(|cx| grid.read(cx).scroll.offset().y) < px(-10.), "the grid scrolled");
    case(&mut cx, w, &view, &page, &last, "scrolled");
    let dock = cx.update(|cx| page.read(cx).dock.clone());
    dock.update(&mut cx, |d, cx| {
        d.menu = true;
        cx.notify();
    });
    cx.run_until_parked();
    settle(&mut cx, w, &view);
    case(&mut cx, w, &view, &page, &last, "menu");
    dock.update(&mut cx, |d, cx| {
        d.menu = false;
        cx.notify();
    });
    cx.update_window(w, |_, window, cx| view.update(cx, |v, cx| v.open_palette(crate::palette::Mode::Commands, window, cx)))
        .expect("the window");
    cx.run_until_parked();
    settle(&mut cx, w, &view);
    case(&mut cx, w, &view, &page, &last, "palette");
    let (n, nview, npage) = open(&mut cx, 1000., 700.);
    case(&mut cx, n, &nview, &npage, &last, "narrow");
}
