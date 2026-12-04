//! The one drawn glyph set and the state table (design.md §4). Every state
//! and every affordance is drawn here, in one 10×10 box: quads (absolute
//! divs) for the silhouettes, and for the diagonals (the tick, the cross,
//! the chevrons) a stroked SVG sprite, rasterized into GPUI's sprite atlas
//! once per size and scale and then drawn as a tinted monochrome sprite,
//! batched with the text (a GPUI path would cost a full-window MSAA pass on
//! every frame it is on). Never a font character: the embedded fonts are
//! subsets, and Plex Mono's `✓` reads as `√` at 13 px. A glyph takes its
//! family's mark role on its ground, its word the family's text role
//! ([`ink`]).
//!
//! Every surface that shows a state reads this table (design.md §4.3): the
//! rail, the tabs, the composer foot, the tray, the worker blocks, the
//! hover card and the NEEDS YOU stub.

use std::borrow::Cow;
use std::fmt::Write;

use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use synaps_client::transcript::ToolStatus;

use crate::fonts::label;
use crate::rail::State;
use crate::subagents::Liveness;
use crate::theme::{Metrics, Palette};

/// Every drawing (design.md §4.1). Each one is unique, so a state reads by
/// its shape where two families share a colour (`run` and `warn` are one
/// colour in 7 themes).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum Glyph {
    Run,
    Workers,
    Needs,
    Unread,
    Idle,
    Parked,
    Opening,
    /// Waiting its turn (a worker started, not yet running): the spinner
    /// style's queued form.
    Queued,
    Locked,
    Gone,
    Cancelling,
    Cancelled,
    Limit,
    Ok,
    Failed,
    /// A closed fold; also [`GO`].
    Fold,
    FoldOpen,
    /// Close or cancel: `Failed` in an 8 px box.
    Close,
    /// Favourite this session (a row's reveal): a five-point star's
    /// outline, stroke 1, round joins.
    Star,
    /// A favourite (desktop only, never the daemon's pin): the star filled.
    Starred,
    /// The daemon pins it (kept loaded, never parked), on a favourite's
    /// row: a push pin side on (its cap, neck, flange and needle).
    Pinned,
    /// Open a worker's view (a spawn row's OPEN button): ↗, stroked.
    Open,
    /// A worker's live step under its spawn row: ↳, two quads.
    Elbow,
}

/// Open it (in a tab): the closed fold's chevron.
pub(crate) const GO: Glyph = Glyph::Fold;

/// One part of a drawing, in px from its box's top-left.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Part {
    /// A filled rectangle: x, y, w, h.
    Fill(f32, f32, f32, f32),
    /// A 1 px frame, its outer rectangle: x, y, w, h.
    Frame(f32, f32, f32, f32),
    /// A stroked polyline.
    Line(&'static [(f32, f32)]),
    /// A closed polyline (its last point its first), filled and stroked.
    Poly(&'static [(f32, f32)]),
}

/// The star's ten points (outer radius 4.4 about (5, 5.25), inner 2), top
/// first, clockwise; closed by the drawing.
const STAR: &[(f32, f32)] =
    &[(5., 0.85), (6.18, 3.63), (9.18, 3.89), (6.9, 5.87), (7.59, 8.81), (5., 7.25), (2.41, 8.81), (3.1, 5.87), (0.82, 3.89), (3.82, 3.63)];

impl Glyph {
    pub(crate) const ALL: [Glyph; 23] = [
        Glyph::Run,
        Glyph::Workers,
        Glyph::Needs,
        Glyph::Unread,
        Glyph::Idle,
        Glyph::Parked,
        Glyph::Opening,
        Glyph::Queued,
        Glyph::Locked,
        Glyph::Gone,
        Glyph::Cancelling,
        Glyph::Cancelled,
        Glyph::Limit,
        Glyph::Ok,
        Glyph::Failed,
        Glyph::Fold,
        Glyph::FoldOpen,
        Glyph::Close,
        Glyph::Star,
        Glyph::Starred,
        Glyph::Pinned,
        Glyph::Open,
        Glyph::Elbow,
    ];

    /// Its box: 10 px; `Close` 8.
    pub(crate) fn size(self) -> f32 {
        if self == Glyph::Close { 8. } else { 10. }
    }

    fn stroke(self) -> f32 {
        if matches!(self, Glyph::Close | Glyph::Star | Glyph::Starred) { 1. } else { 1.5 }
    }

    /// A stroked glyph's sprite: its SVG's asset path ([`Sprites`]).
    pub(crate) fn sprite(self) -> Option<&'static str> {
        Some(match self {
            Glyph::Ok => "glyph/ok.svg",
            Glyph::Failed => "glyph/failed.svg",
            Glyph::Fold => "glyph/fold.svg",
            Glyph::FoldOpen => "glyph/fold-open.svg",
            Glyph::Close => "glyph/close.svg",
            Glyph::Star => "glyph/star.svg",
            Glyph::Starred => "glyph/starred.svg",
            Glyph::Open => "glyph/open.svg",
            _ => return None,
        })
    }

    pub(crate) fn parts(self) -> &'static [Part] {
        use Part::{Fill, Frame, Line, Poly};
        match self {
            // The spinner style draws these ([`Glyph::styled`]).
            Glyph::Run | Glyph::Workers | Glyph::Needs | Glyph::Opening | Glyph::Queued => &[],
            Glyph::Unread => &[Fill(3., 3., 4., 4.)],
            Glyph::Idle => &[Frame(1., 1., 8., 8.)],
            Glyph::Parked => &[Fill(1., 7., 8., 2.)],
            Glyph::Locked => &[Frame(1., 1., 8., 8.), Fill(1., 4., 8., 2.)],
            Glyph::Gone => &[Fill(0., 0., 2., 2.), Fill(8., 0., 2., 2.), Fill(0., 8., 2., 2.), Fill(8., 8., 2., 2.)],
            Glyph::Cancelling => &[Fill(2., 1., 2., 8.), Fill(6., 1., 2., 8.)],
            Glyph::Cancelled => &[Fill(1., 4., 8., 2.)],
            Glyph::Limit => &[Fill(4., 1., 2., 5.), Fill(4., 8., 2., 2.)],
            Glyph::Ok => &[Line(&[(1.5, 5.5), (4., 8.), (8.5, 2.)])],
            Glyph::Failed => &[Line(&[(2., 2.), (8., 8.)]), Line(&[(8., 2.), (2., 8.)])],
            Glyph::Fold => &[Line(&[(3.5, 1.5), (7., 5.), (3.5, 8.5)])],
            Glyph::FoldOpen => &[Line(&[(1.5, 3.5), (5., 7.), (8.5, 3.5)])],
            Glyph::Close => &[Line(&[(1.6, 1.6), (6.4, 6.4)]), Line(&[(6.4, 1.6), (1.6, 6.4)])],
            Glyph::Star => &[Line(STAR_CLOSED)],
            Glyph::Starred => &[Poly(STAR_CLOSED)],
            Glyph::Pinned => &[Fill(3., 1., 4., 2.), Fill(4., 3., 2., 2.), Fill(2., 5., 6., 1.), Fill(4., 6., 2., 3.)],
            Glyph::Open => &[Line(&[(2., 8.), (8., 2.)]), Line(&[(3.5, 2.), (8., 2.), (8., 6.5)])],
            Glyph::Elbow => &[Fill(2., 1., 2., 6.), Fill(2., 6., 7., 2.)],
        }
    }
}

/// `g` in `mark` on `ground`: a styled glyph's still pose (its dimmed
/// levels mixed over `ground`), else [`draw`].
pub(crate) fn draw_on(g: Glyph, mark: Hsla, ground: Hsla) -> AnyElement {
    match g.styled() {
        Some(pat) => crate::spinner::still_el(
            10.,
            crate::spinner::Show::Pat(pat),
            crate::spinner::Ink { mark, ground },
            crate::spinner::Tones::one(mark),
        )
        .into_any_element(),
        None => draw(g, mark),
    }
}

/// `g` in `color`: its quads, or its sprite tinted. A styled glyph: its
/// still pose over no ground ([`draw_on`] mixes its levels over one).
pub(crate) fn draw(g: Glyph, color: Hsla) -> AnyElement {
    if g.styled().is_some() {
        return draw_on(g, color, Hsla { a: 0., ..color });
    }
    let s = px(g.size());
    if let Some(path) = g.sprite() {
        return svg().path(path).flex_none().size(s).text_color(color).into_any_element();
    }
    let mut el = div().relative().flex_none().size(s);
    for &part in g.parts() {
        el = match part {
            Part::Fill(x, y, w, h) => el.child(div().absolute().left(px(x)).top(px(y)).w(px(w)).h(px(h)).bg(color)),
            Part::Frame(x, y, w, h) => el.child(div().absolute().left(px(x)).top(px(y)).w(px(w)).h(px(h)).border_1().border_color(color)),
            // A stroked glyph is a sprite.
            Part::Line(_) | Part::Poly(_) => el,
        };
    }
    el.into_any_element()
}

/// [`STAR`] closed: the outline's polyline.
const STAR_CLOSED: &[(f32, f32)] = &{
    let mut out = [(0., 0.); 11];
    let mut i = 0;
    while i < 10 {
        out[i] = STAR[i];
        i += 1;
    }
    out[10] = STAR[0];
    out
};

/// A stroked glyph's SVG, written from its drawing: the box as the view
/// box, its lines as one path. Butt caps and miter joins, as a stroke's
/// defaults.
#[cfg(test)]
pub(crate) fn svg_of(g: Glyph) -> String {
    svg_cut(g, CUTS)
}

/// A stroked glyph's write-on is cut into this many sprites (each
/// rasterized once per size and scale, as the whole one is): `k` of them
/// draws its strokes, in order, to `k / CUTS` of their length.
pub(crate) const CUTS: u32 = 8;

/// [`svg_of`] drawn to `k / CUTS` of its strokes' length (motion.md §6.1:
/// the write-on; `Failed`'s two strokes one after the other).
pub(crate) fn svg_cut(g: Glyph, k: u32) -> String {
    let s = g.size();
    let seg = |a: (f32, f32), b: (f32, f32)| ((b.0 - a.0).powi(2) + (b.1 - a.1).powi(2)).sqrt();
    let lines = || g.parts().iter().filter_map(|p| if let Part::Line(pts) | Part::Poly(pts) = p { Some(*pts) } else { None });
    let poly = g.parts().iter().any(|p| matches!(p, Part::Poly(_)));
    // A closed outline (the stars) is closed once drawn whole, and joined
    // round: no corner to miter out of its box.
    let closed = |pts: &[(f32, f32)]| pts.len() > 2 && pts.first() == pts.last();
    let total: f32 = lines().map(|pts| pts.windows(2).map(|w| seg(w[0], w[1])).sum::<f32>()).sum();
    let mut left = total * k.min(CUTS) as f32 / CUTS as f32;
    let mut d = String::new();
    for pts in lines() {
        if left <= 1e-4 {
            break;
        }
        let _ = write!(d, "M{} {}", pts[0].0, pts[0].1);
        for (i, w) in pts.windows(2).enumerate() {
            let l = seg(w[0], w[1]);
            if left >= l - 1e-4 {
                if closed(pts) && i == pts.len() - 2 {
                    d.push('Z');
                } else {
                    let _ = write!(d, "L{} {}", w[1].0, w[1].1);
                }
                left -= l;
            } else {
                let t = left / l;
                let (x, y) = (w[0].0 + (w[1].0 - w[0].0) * t, w[0].1 + (w[1].1 - w[0].1) * t);
                let _ = write!(d, "L{} {}", (x * 100.).round() / 100., (y * 100.).round() / 100.);
                left = 0.;
                break;
            }
        }
    }
    let join = if lines().any(closed) { r#" stroke-linejoin="round""# } else { "" };
    let fill = if poly && k >= CUTS { "#000" } else { "none" };
    format!(
        r##"<svg xmlns="http://www.w3.org/2000/svg" width="{s}" height="{s}" viewBox="0 0 {s} {s}"><path d="{d}" fill="{fill}" stroke="#000" stroke-width="{}"{join}/></svg>"##,
        g.stroke()
    )
}

/// A cut sprite's path: `glyph/ok.svg` cut at `k` is `glyph/ok~k.svg`.
/// A static table: a write-on frame formats nothing.
fn cut_path(g: Glyph, k: u32) -> Option<&'static str> {
    const _: () = assert!(CUTS == 8, "one path per cut below");
    macro_rules! cuts {
        ($stem:literal) => {
            &[
                concat!($stem, "~1.svg"),
                concat!($stem, "~2.svg"),
                concat!($stem, "~3.svg"),
                concat!($stem, "~4.svg"),
                concat!($stem, "~5.svg"),
                concat!($stem, "~6.svg"),
                concat!($stem, "~7.svg"),
            ]
        };
    }
    let base = g.sprite()?;
    if k >= CUTS {
        return Some(base);
    }
    let table: &[&str; 7] = match g {
        Glyph::Ok => cuts!("glyph/ok"),
        Glyph::Failed => cuts!("glyph/failed"),
        Glyph::Fold => cuts!("glyph/fold"),
        Glyph::FoldOpen => cuts!("glyph/fold-open"),
        Glyph::Close => cuts!("glyph/close"),
        Glyph::Star => cuts!("glyph/star"),
        Glyph::Starred => cuts!("glyph/starred"),
        Glyph::Open => cuts!("glyph/open"),
        _ => return None,
    };
    table.get(k.checked_sub(1)? as usize).copied()
}

/// The glyph and cut a sprite path names.
fn parse_cut(path: &str) -> Option<(Glyph, u32)> {
    if let Some(g) = Glyph::ALL.into_iter().find(|g| g.sprite() == Some(path)) {
        return Some((g, CUTS));
    }
    let (stem, k) = path.strip_suffix(".svg")?.rsplit_once('~')?;
    let k: u32 = k.parse().ok().filter(|k| (1..CUTS).contains(k))?;
    let g = Glyph::ALL.into_iter().find(|g| g.sprite().is_some_and(|s| s.strip_suffix(".svg") == Some(stem)))?;
    Some((g, k))
}

/// `g` drawn to `p` (0..1) in `color` (motion.md §2.2 `draw_at`): strokes
/// cut at `p` of their length, quads at `p` of their width. 1: [`draw`].
pub(crate) fn draw_at(g: Glyph, p: f32, color: Hsla) -> AnyElement {
    if p >= 1. {
        return draw(g, color);
    }
    let s = px(g.size());
    if p <= 0. {
        return div().flex_none().size(s).into_any_element();
    }
    if g.sprite().is_some() {
        let k = ((p * CUTS as f32).ceil() as u32).clamp(1, CUTS);
        let path = cut_path(g, k).unwrap_or_default();
        return svg().path(SharedString::new_static(path)).flex_none().size(s).text_color(color).into_any_element();
    }
    let mut el = div().relative().flex_none().size(s);
    for &part in g.parts() {
        el = match part {
            Part::Fill(x, y, w, h) => el.child(div().absolute().left(px(x)).top(px(y)).w(px(w * p)).h(px(h)).bg(color)),
            Part::Frame(x, y, w, h) => {
                el.child(div().absolute().left(px(x)).top(px(y)).w(px(w * p)).h(px(h)).border_1().border_color(color))
            }
            Part::Line(_) | Part::Poly(_) => el,
        };
    }
    el.into_any_element()
}

impl Glyph {
    /// The spinner style draws it ([`crate::spinner`]): its form.
    pub(crate) fn styled(self) -> Option<crate::spinner::Pat> {
        use crate::spinner::Pat;
        Some(match self {
            Glyph::Run => Pat::Run,
            Glyph::Workers => Pat::Workers,
            Glyph::Opening => Pat::Reconnect,
            Glyph::Needs => Pat::Needs,
            Glyph::Queued => Pat::Queued,
            _ => return None,
        })
    }

    /// What it shows, as a family draws a change from or to it.
    pub(crate) fn show(self) -> Option<crate::spinner::Show> {
        use crate::spinner::{Outcome, Show};
        if let Some(p) = self.styled() {
            return Some(Show::Pat(p));
        }
        Some(Show::Mark(match self {
            Glyph::Ok => Outcome::Done,
            Glyph::Failed => Outcome::Failed,
            Glyph::Cancelled => Outcome::Cancelled,
            Glyph::Limit => Outcome::Limit,
            _ => return None,
        }))
    }
}

/// A site whose motion the beat layer paints ([`crate::motion::Beat`]) on
/// its own clock: its box, and where it was painted recorded for the
/// layer, which paints its whole drawing over the app's frame on every
/// paint (the frame draws nothing there: a form's in-between poses need no
/// erasing, whatever the row's hover fill under it).
pub(crate) fn on_beat_at(beat: crate::motion::Beat, fx: &std::rc::Rc<crate::motion::Motion>, clock: crate::forms::Clock) -> AnyElement {
    let (n, what) = match beat {
        crate::motion::Beat::Form(f) => (f.n, show_name(f.show)),
        crate::motion::Beat::Lane(l) => (0., format!("lane {:?}", l.show)),
    };
    let key = crate::spinner::style().key();
    let el = div().relative().flex_none().size(px(n)).debug_selector(move || format!("spin-{key}-{what}-beat"));
    let fx = fx.clone();
    el.child(
        canvas(
            |_, _, _| {},
            move |b, _, window, _| fx.site(crate::motion::Site { origin: b.origin, mask: window.content_mask(), beat, clock }),
        )
        .absolute()
        .inset_0(),
    )
    .into_any_element()
}

/// A state's name in selectors: a form's (`Run`), a mark's (`Done`).
fn show_name(s: crate::spinner::Show) -> String {
    match s {
        crate::spinner::Show::Pat(p) => format!("{p:?}"),
        crate::spinner::Show::Mark(o) => format!("{o:?}"),
    }
}

/// The window's Needs you's indicator clock (the top bar, the tray's stub).
pub(crate) const NEEDS_KEY: u64 = 0x5EED_0001;

/// A worker's indicator clock key, by its handle (`sa_7`): its chip, its
/// tab, its view's composer cell move alike.
pub(crate) fn worker_key(handle: &str) -> u64 {
    crate::motion::key(WORKER_KEYS, crate::rail::key_of(handle))
}

/// The space of [`worker_key`].
const WORKER_KEYS: u64 = 0x30E1 << 48;

/// A spinner state in a round 2 family (spinners/NOTES.md "Port spec
/// v2"), on its site's own clock (`key`: the same on every surface, never
/// its place). Full with a beat layer: recorded for the layer while it
/// moves or a change is on its way in, which the layer draws on the shared
/// grid (no app frame); once it is still, drawn in the app's frame.
/// Without a layer (or Reduced: the 120 ms cross-fade between stills; Off
/// and low power: still) the app's frame draws it, asking for the grid's
/// next tick (Reduced: display frames) only while it moves. Selected
/// `spin-{style}-{state}` (`-beat`: the layer's) and `ink-1` when it
/// draws something.
pub(crate) fn form(fx: &std::rc::Rc<crate::motion::Motion>, f: crate::forms::Form, key: u64) -> AnyElement {
    use crate::forms::render;
    let (clock, now, moving, lit) = form_now(fx, &f, key);
    let level = now.level;
    let fam = crate::spinner::family();
    #[cfg(test)]
    BUILT.with(|b| {
        if let Some(v) = b.borrow_mut().as_mut() {
            let asks = match (moving, fx.layered(), level) {
                (false, ..) => "none",
                (true, true, _) => "site",
                (true, false, crate::motion::Level::Full) => "tick",
                (true, false, _) => "frame",
            };
            v.push((key, asks));
        }
    });
    if moving && fx.layered() {
        return on_beat_at(crate::motion::Beat::Form(f), fx, clock);
    }
    if moving {
        if level == crate::motion::Level::Full { fx.want_next_tick() } else { fx.want_frame() }
    }
    let style = fam.style().key();
    let what = match crate::forms::active(&f, &now) {
        Some((kind, from)) => format!("{kind:?} {from:?} {:?}", f.show),
        None => show_name(f.show),
    };
    div()
        .relative()
        .flex_none()
        .size(px(f.n))
        .debug_selector(move || format!("spin-{style}-{what}"))
        .child(
            canvas(
                |_, _, _| {},
                move |b, _, window, cx| {
                    render(&mut crate::spinner::WindowPen::new(window, cx, b.origin), fam, &f, clock, &now);
                },
            )
            .absolute()
            .inset_0(),
        )
        .child(div().absolute().size_0().debug_selector(move || format!("ink-{}", u8::from(lit))))
        .into_any_element()
}

#[cfg(test)]
thread_local! {
    /// Tests, while one listens: each round 2 form built ([`form`]), by its
    /// key, and what it asked of the frame: `site` (the layer's), `tick`
    /// (the grid's next), `frame` (Reduced: display frames) or `none`.
    pub(crate) static BUILT: std::cell::RefCell<Option<Vec<(u64, &'static str)>>> = const { std::cell::RefCell::new(None) };
    /// Tests, while one listens: each edge light built ([`lane`]): down a
    /// row or along a tab, its state, and what it asked: `site` (the
    /// layer's), `tick` (the grid's next) or `none` (still, the frame's).
    pub(crate) static LANES: std::cell::RefCell<Option<Vec<LaneAsk>>> = const { std::cell::RefCell::new(None) };
}

/// An edge light built (tests: [`LANES`]): vertical, its state, its ask.
#[cfg(test)]
pub(crate) type LaneAsk = (bool, Option<crate::spinner::Show>, &'static str);

/// A round 2 form as the frame has it now: its clock, the instant and
/// level, whether it moves (the layer takes it, if the window has one at
/// Full: [`form_layered`]) and whether it draws anything.
fn form_now(fx: &crate::motion::Motion, f: &crate::forms::Form, key: u64) -> (crate::forms::Clock, crate::forms::Now, bool, bool) {
    let clock = crate::forms::Clock::of(key);
    let now = crate::forms::Now { at: fx.now(), epoch: fx.grid_epoch(), level: fx.spinner_level(), ambient: fx.grid_now().is_some() };
    let mut probe = crate::spinner::Probe::new(f.ink.ground);
    let moving = crate::forms::render(&mut probe, crate::spinner::family(), f, clock, &now);
    (clock, now, moving, probe.lit > 0)
}

/// Tests: a round 2 site on the layer as it draws now: the change it is in
/// (`Resolve Pat(Run) Mark(Done)`, as [`form`]'s selector names it), and
/// what it draws. `None`: not a round 2 site.
#[cfg(test)]
pub(crate) fn site_now(fx: &crate::motion::Motion, s: &crate::motion::Site) -> Option<(Option<String>, Vec<crate::spinner::Prim>)> {
    let crate::motion::Beat::Form(f) = s.beat else { return None };
    let now = crate::forms::Now { at: fx.now(), epoch: fx.grid_epoch(), level: fx.spinner_level(), ambient: true };
    let change = crate::forms::active(&f, &now).map(|(kind, from)| format!("{kind:?} {from:?} {:?}", f.show));
    let mut r = crate::spinner::Recorder::new(1.);
    crate::forms::render(&mut r, crate::spinner::family(), &f, s.clock, &now);
    Some((change, r.prims))
}

/// [`form`] goes to the beat layer: it moves, and the window has a layer
/// at Full (its frame records the site as it paints). Tests.
#[cfg(test)]
pub(crate) fn form_layered(fx: &crate::motion::Motion, f: &crate::forms::Form, key: u64) -> bool {
    form_now(fx, f, key).2 && fx.layered()
}

/// A 10 px state glyph as a round 2 form (the rail, the tabs, a chip, the
/// palette, the composer's cell): its form if the style draws it, else
/// none (the app's glyph). `since`: needs you came then; `turn`: a change
/// on its way in.
#[allow(clippy::too_many_arguments)]
pub(crate) fn form10(
    fx: &std::rc::Rc<crate::motion::Motion>,
    g: Glyph,
    mark: Hsla,
    ground: Hsla,
    surface: crate::forms::Surface,
    since: Option<std::time::Instant>,
    turn: Option<crate::forms::Turn>,
    key: u64,
) -> Option<AnyElement> {
    let show = g.show()?;
    let f = crate::forms::Form {
        n: 10.,
        show,
        ink: crate::spinner::Ink { mark, ground },
        tones: crate::spinner::Tones::one(mark),
        gk: surface.glow(ground),
        since,
        turn,
        hold: false,
    };
    Some(form(fx, f, key))
}

/// A rail row's or a tab's edge light (spinners/NOTES.md "Port spec v2"
/// §7), on the edge of its container (`relative`): the row's left
/// (`l.vertical`, down it), the tab's top. On the site's own clock (`key`:
/// its indicator's). While it moves (Full), the beat layer's (the frame
/// records the site, its length read as it paints); without a layer, the
/// app's frame, asking for the grid's next tick. Still, the frame's.
/// None where it draws nothing (a state with no light, or the row's own
/// bar there already). Selected `lane-{v|h}-{state}` (`-beat`: the
/// layer's).
pub(crate) fn lane(fx: &std::rc::Rc<crate::motion::Motion>, l: crate::forms::Lane, key: u64) -> Option<AnyElement> {
    let clock = crate::forms::Clock::of(key);
    let now = crate::forms::Now { at: fx.now(), epoch: fx.grid_epoch(), level: fx.spinner_level(), ambient: fx.grid_now().is_some() };
    let mut probe = crate::spinner::Probe::new(l.ink.ground);
    let moving = crate::forms::lane(&mut probe, &crate::forms::Lane { len: 100., ..l }, clock, &now);
    if !moving && probe.lit == 0 {
        return None;
    }
    let layered = moving && fx.layered();
    if moving && !layered {
        fx.want_next_tick();
    }
    #[cfg(test)]
    LANES.with(|b| {
        if let Some(v) = b.borrow_mut().as_mut() {
            v.push((
                l.vertical,
                l.show,
                if layered {
                    "site"
                } else if moving {
                    "tick"
                } else {
                    "none"
                },
            ));
        }
    });
    let what = format!(
        "lane-{}-{}{}",
        if l.vertical { "v" } else { "h" },
        l.show.map_or("none".into(), show_name),
        if layered { "-beat" } else { "" }
    );
    let el = if l.vertical {
        div().absolute().left_0().top_0().bottom_0().w(px(2.))
    } else {
        div().absolute().left_0().top_0().right_0().h(px(2.))
    };
    let fx = fx.clone();
    Some(
        el.debug_selector(move || what.clone())
            .child(
                canvas(
                    |_, _, _| {},
                    move |b, _, window, cx| {
                        let l = crate::forms::Lane { len: f32::from(if l.vertical { b.size.height } else { b.size.width }), ..l };
                        if layered {
                            fx.site(crate::motion::Site {
                                origin: b.origin,
                                mask: window.content_mask(),
                                beat: crate::motion::Beat::Lane(l),
                                clock,
                            });
                        } else {
                            crate::forms::lane(&mut crate::spinner::WindowPen::new(window, cx, b.origin), &l, clock, &now);
                        }
                    },
                )
                .absolute()
                .inset_0(),
            )
            .into_any_element(),
    )
}

/// What a session's state lights on its edge (§7): working (the model
/// can't say thinking from a tool for a row: a tool), workers, needs you;
/// none for the rest.
pub(crate) fn lane_show(st: State) -> Option<crate::spinner::Show> {
    use crate::spinner::{Pat, Show};
    match st {
        State::Running => Some(Show::Pat(Pat::Run)),
        State::Workers => Some(Show::Pat(Pat::Workers)),
        State::NeedsYou => Some(Show::Pat(Pat::Needs)),
        _ => None,
    }
}

/// A state's glyph changing (motion.md §6.1, §6.2) at `p` (0..1): to `Ok`
/// or `Failed` its strokes write on; to `Cancelled`, `Limit` or
/// `Cancelling` (not from `Cancelling`) its quads draw; else (or `fade`)
/// the old glyph's colour goes to the ground as the new one's comes from
/// it: a cross-fade by colour, as an opacity would paint it.
pub(crate) fn change(from: Option<(Glyph, Hsla)>, to: Glyph, mark: Hsla, ground: Hsla, p: f32, fade: bool) -> AnyElement {
    if p >= 1. {
        return draw_on(to, mark, ground);
    }
    if draws(from.map(|f| f.0), to) && !fade {
        return draw_at(to, p, mark);
    }
    let s = px(to.size().max(from.map_or(0., |(g, _)| g.size())));
    div()
        .relative()
        .flex_none()
        .size(s)
        .children(
            from.filter(|(g, _)| *g != to)
                .map(|(g, c)| div().absolute().inset_0().child(draw_on(g, crate::motion::mix(c, ground, p), ground))),
        )
        .child(div().absolute().inset_0().child(draw_on(to, crate::motion::mix(ground, mark, p), ground)))
        .into_any_element()
}

/// A change to `to` from `from` draws its strokes (or quads) on.
fn draws(from: Option<Glyph>, to: Glyph) -> bool {
    match to {
        Glyph::Ok | Glyph::Failed => true,
        Glyph::Cancelled | Glyph::Limit | Glyph::Cancelling => from != Some(Glyph::Cancelling),
        _ => false,
    }
}

/// [`change`] without the fade (polish.md P4, finish gate #17): to a mark
/// that draws, its strokes write on (`p`) over the glyph it replaces, which
/// goes to the ground meanwhile (`old`, 1 → 0; a spinner state as its
/// still). The box is never empty. Else [`change`]'s
/// cross-fade, on `p`.
pub(crate) fn change_over(from: Option<(Glyph, Hsla)>, to: Glyph, mark: Hsla, ground: Hsla, old: f32, p: f32) -> AnyElement {
    if !draws(from.map(|f| f.0), to) || (p >= 1. && old <= 0.) {
        return change(from, to, mark, ground, p, false);
    }
    let s = px(to.size().max(from.map_or(0., |(g, _)| g.size())));
    let centred = |el: AnyElement| div().absolute().inset_0().flex().items_center().justify_center().child(el);
    div()
        .relative()
        .flex_none()
        .size(s)
        .debug_selector(move || format!("write-on {old:.2} {p:.2}"))
        .children(from.filter(|(g, _)| old > 0. && *g != to).map(|(g, c)| centred(draw_on(g, crate::motion::mix(ground, c, old), ground))))
        .children((p > 0.).then(|| centred(draw_at(to, p, mark))))
        .into_any_element()
}

/// The fold chevron at `p` of its turn (0 `Fold` … 1 `FoldOpen`): its
/// points rotated about the box centre (the sprite drawn turned).
pub(crate) fn turn(p: f32, color: Hsla) -> AnyElement {
    if p <= 0. {
        return draw(Glyph::Fold, color);
    }
    if p >= 1. {
        return draw(Glyph::FoldOpen, color);
    }
    let path = Glyph::Fold.sprite().unwrap_or_default();
    svg()
        .path(path)
        .flex_none()
        .size(px(10.))
        .text_color(color)
        .with_transformation(Transformation::rotate(radians(p * std::f32::consts::FRAC_PI_2)))
        .into_any_element()
}

/// The app's assets: the stroked glyphs' SVGs, embedded (written from the
/// drawing table, so the two never disagree). Loaded only when the atlas
/// has no sprite of that size and scale yet.
pub(crate) struct Sprites;

impl AssetSource for Sprites {
    fn load(&self, path: &str) -> anyhow::Result<Option<Cow<'static, [u8]>>> {
        if path.starts_with("life/") {
            return Ok(life_svg(path).map(|s| Cow::Owned(s.into_bytes())));
        }
        if path.starts_with("spin/") {
            return Ok(crate::forms::svg(path).map(|s| Cow::Owned(s.into_bytes())));
        }
        if path.starts_with("lock/") {
            return Ok(crate::lock::svg(path).map(|s| Cow::Owned(s.into_bytes())));
        }
        if path.starts_with("dial/") {
            return Ok(crate::dial::svg(path).map(|s| Cow::Owned(s.into_bytes())));
        }
        if path == RESET {
            return Ok(Some(Cow::Borrowed(RESET_SVG.as_bytes())));
        }
        Ok(parse_cut(path).map(|(g, k)| Cow::Owned(svg_cut(g, k).into_bytes())))
    }

    fn list(&self, path: &str) -> anyhow::Result<Vec<SharedString>> {
        Ok(Glyph::ALL.into_iter().filter_map(Glyph::sprite).filter(|p| p.starts_with(path)).map(SharedString::from).collect())
    }
}

/// Settings' reset mark, ↺ (PLAN §1.6.1: the fonts carry none): an
/// anticlockwise open circle and its arrowhead, 12 px, stroked as the
/// glyphs are (1.25 px at 12), tinted by its text colour.
pub(crate) const RESET: &str = "mark/reset.svg";
const RESET_SVG: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" width="12" height="12" viewBox="0 0 24 24"><path d="M1 4v6h6M3.51 15a9 9 0 1 0 2.13-9.36L1 10" fill="none" stroke="#000" stroke-width="2.5" stroke-linecap="round" stroke-linejoin="round"/></svg>"##;

/// [`RESET`] in `color`.
pub(crate) fn reset_mark(color: Hsla) -> Svg {
    svg().path(RESET).flex_none().size(px(12.)).text_color(color)
}

/// A row's lead column (design.md §3): `m.lead` wide (12·r and the gap of
/// 8·r), its glyph centred in the first part, or nothing: the column stays,
/// so nothing shifts.
pub(crate) fn lead(g: Option<AnyElement>, m: &Metrics) -> Div {
    let col = m.lead - (8. * m.r).round();
    div().flex_none().w(px(m.lead)).flex().items_center().child(div().flex().flex_none().w(px(col)).justify_center().children(g))
}

/// The house mark (design.md §2): 2 px on its container's left edge, its
/// full height. An absolute child (the container is `relative`): it never
/// moves content.
pub(crate) fn bar(color: Hsla) -> Div {
    div().absolute().left_0().top_0().bottom_0().w(px(2.)).bg(color)
}

/// [`bar`] drawn to `p` of its length, top down (motion.md §6.1: a bar
/// draws; an un-draw is the same bar going back up). Paint only: an
/// absolute child's length.
pub(crate) fn bar_at(color: Hsla, p: f32) -> Div {
    if p >= 1. { bar(color) } else { div().absolute().left_0().top_0().w(px(2.)).h(relative(p.max(0.))).bg(color) }
}

/// A reveal button's glyph (design.md §5): its slot always kept, drawn
/// while `group` (its row) is hovered or `shown` (the row is selected), in
/// `rest`; in `on` while the pointer is on the button itself (`own`, the
/// button's group). A stroked glyph (a sprite): one element.
pub(crate) fn reveal(g: Glyph, group: &'static str, own: &'static str, shown: bool, rest: Hsla, on: Hsla) -> Div {
    let s = px(g.size());
    let mark = match g.sprite() {
        Some(path) => {
            svg().path(path).flex_none().size(s).text_color(rest).group_hover(own, move |st| st.text_color(on)).into_any_element()
        }
        None => draw(g, rest),
    };
    div().flex_none().size(s).when(!shown, |d| d.invisible().group_hover(group, |d| d.visible())).child(mark)
}

/// What a glyph and its word are painted in (design.md §4.4).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Family {
    Run,
    Warn,
    Err,
    Ok,
    Rest,
    Unread,
    /// Opening: the one state that is yours (the accent).
    Open,
    /// An agent card open (ASKED, D3): the accent's mark, as the open
    /// card's own dot ([`crate::ask`]).
    Ask,
    /// The composer foot's READY.
    Ready,
}

/// Where a glyph sits (design.md §4.4). `Run`: a run's surfaces (`tool`,
/// `tool_out`): its rows, worker blocks and the tray. `User`: the composer
/// foot. `Chrome`: the rail, the tabs, the top bar. `Card`: the NEEDS YOU
/// stub, the authorization card and the overlays (the hover card).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Ground {
    Canvas,
    Run,
    User,
    Chrome,
    Card,
}

/// A family's (text, mark) roles on a ground: the only place a state
/// becomes a colour. A family the table has no column for on a ground
/// (unread off the chrome; opening and ready off theirs) takes rest's.
/// Working's mark is the accent on every ground (spinners/NOTES.md v2 §6:
/// the 16 px forms' `acc` already; the rail, tabs and chips took the
/// theme's run colour, which the accent picker never reached), each the
/// accent's role floored on that ground; its word keeps the run colour.
pub(crate) fn ink(f: Family, g: Ground, p: &Palette) -> (Hsla, Hsla) {
    use Family as F;
    use Ground as G;
    match (g, f) {
        (G::Canvas, F::Ask) => (p.dim, p.focus),
        (G::Card, F::Ask) => (p.dim_k, p.focus_k),
        (G::Canvas, F::Run) => (p.run, p.you_mark),
        (G::Canvas, F::Warn) => (p.warn, p.warn_mark),
        (G::Canvas, F::Err) => (p.err, p.err),
        (G::Canvas, F::Ok) => (p.ok, p.ok),
        (G::Canvas, F::Ready) => (p.ready, p.ready),
        (G::Canvas, _) => (p.dim, p.dim),
        (G::Run, F::Run) => (p.run, p.you_mark_t),
        (G::Run, F::Warn) => (p.warn, p.warn_mark),
        (G::Run, F::Err) => (p.err, p.err),
        (G::Run, F::Ok) => (p.ok, p.ok),
        (G::Run, _) => (p.dim_t, p.dim_t),
        (G::User, F::Run) => (p.run, p.you_mark),
        (G::User, F::Warn) => (p.warn, p.warn_mark),
        (G::User, F::Err) => (p.err, p.err),
        (G::User, F::Ok) => (p.ok, p.ok),
        (G::User, F::Ready) => (p.ready, p.ready),
        // The word is the hint's ("opening…"); `you` is not floored on `user`.
        (G::User, F::Open | F::Ask) => (p.dim_u, p.you_mark),
        (G::User, _) => (p.dim_u, p.dim_u),
        (G::Chrome, F::Run) => (p.run_ch, p.you_bar),
        (G::Chrome, F::Warn) => (p.warn_ch, p.warn_mark_ch),
        (G::Chrome, F::Err) => (p.err_ch, p.err_mark_ch),
        (G::Chrome, F::Ok) => (p.ok_ch, p.ok_ch),
        (G::Chrome, F::Rest) => (p.dim_ch, p.rest_mark),
        (G::Chrome, F::Unread) => (p.unread_ch, p.unread_mark_ch),
        (G::Chrome, F::Open | F::Ask) => (p.open_ch, p.focus_ch),
        (G::Chrome, F::Ready) => (p.ready_ch, p.ready_mark_ch),
        (G::Card, F::Run) => (p.run_k, p.you_k),
        (G::Card, F::Warn) => (p.warn_k, p.warn_mark),
        (G::Card, F::Err) => (p.err_k, p.err_mark_k),
        (G::Card, F::Ok) => (p.ok_k, p.ok_k),
        (G::Card, _) => (p.dim_k, p.rest_mark_k),
    }
}

/// A session's state (the rail's [`State`]): its glyph (none when saved)
/// and its family (design.md §4.2). Its word is [`State::word`]; the
/// composer foot says READY for idle ([`foot`]).
pub(crate) fn session(st: State) -> (Option<Glyph>, Family) {
    match st {
        State::NeedsYou => (Some(Glyph::Needs), Family::Warn),
        State::Running => (Some(Glyph::Run), Family::Run),
        State::Asked => (Some(Glyph::Needs), Family::Ask),
        State::Workers => (Some(Glyph::Workers), Family::Run),
        State::Unread => (Some(Glyph::Unread), Family::Unread),
        State::Idle => (Some(Glyph::Idle), Family::Rest),
        State::Parked => (Some(Glyph::Parked), Family::Rest),
        State::Opening => (Some(Glyph::Opening), Family::Open),
        State::Locked => (Some(Glyph::Locked), Family::Rest),
        State::Saved => (None, Family::Rest),
    }
}

/// A session's glyph on `ground`, in a 10 px box (empty when it has none),
/// still.
pub(crate) fn session_mark(st: State, ground: Ground, p: &Palette) -> Div {
    let (g, f) = session(st);
    let (_, mark) = ink(f, ground, p);
    div().flex().flex_none().size(px(10.)).children(g.map(|g| draw_on(g, mark, ground.color(p))))
}

/// [`session_mark`] live, on `bg` (the row's or tab's fill): a running,
/// workers or opening glyph spins on the beat (polish.md P1).
pub(crate) fn session_live(st: State, ground: Ground, bg: Hsla, p: &Palette, fx: &std::rc::Rc<crate::motion::Motion>, key: u64) -> Div {
    let (g, f) = session(st);
    let (_, mark) = ink(f, ground, p);
    div().flex().flex_none().size(px(10.)).children(g.map(|g| spinning(fx, g, mark, bg, key)))
}

/// `g` as the grid has it: a spinner state is its form on its own clock
/// ([`form10`]); any other is drawn on `ground`.
pub(crate) fn spinning(fx: &std::rc::Rc<crate::motion::Motion>, g: Glyph, mark: Hsla, ground: Hsla, key: u64) -> AnyElement {
    spinning_on(fx, g, mark, ground, crate::forms::Surface::Chrome, key)
}

/// [`spinning`] on a surface (its glow's share).
pub(crate) fn spinning_on(
    fx: &std::rc::Rc<crate::motion::Motion>,
    g: Glyph,
    mark: Hsla,
    ground: Hsla,
    surface: crate::forms::Surface,
    key: u64,
) -> AnyElement {
    form10(fx, g, mark, ground, surface, None, None, key).unwrap_or_else(|| draw_on(g, mark, ground))
}

/// [`spinning_on`] at 16 px (Usage's Live now: a session's glyph, the
/// rail row's on its clock at the size of a card's).
pub(crate) fn spinning16(
    fx: &std::rc::Rc<crate::motion::Motion>,
    g: Glyph,
    mark: Hsla,
    ground: Hsla,
    surface: crate::forms::Surface,
    key: u64,
) -> AnyElement {
    let Some(show) = g.show() else {
        return div().flex().flex_none().size(px(LIFE)).items_center().justify_center().child(draw_on(g, mark, ground)).into_any_element();
    };
    let f = crate::forms::Form {
        n: LIFE,
        show,
        ink: crate::spinner::Ink { mark, ground },
        tones: crate::spinner::Tones::one(mark),
        gk: surface.glow(ground),
        since: None,
        turn: None,
        hold: false,
    };
    form(fx, f, key)
}

impl Ground {
    /// The ground's own colour.
    pub(crate) fn color(self, p: &Palette) -> Hsla {
        match self {
            Ground::Canvas | Ground::Run => p.canvas,
            Ground::User => p.user,
            Ground::Chrome => p.chrome,
            Ground::Card => p.card,
        }
    }
}

/// A session's word colour on `ground` (its state word and counts).
pub(crate) fn session_word(st: State, ground: Ground, p: &Palette) -> Hsla {
    ink(session(st).1, ground, p).0
}

/// The composer foot's state (design.md §8.11): the session's glyph, its
/// word (READY when idle; none while opening: the hint says it) and its
/// family, on the user ground.
pub(crate) fn foot(st: State) -> (Option<Glyph>, Option<&'static str>, Family) {
    match st {
        State::Idle => (Some(Glyph::Idle), Some(label::READY), Family::Ready),
        State::Opening => (Some(Glyph::Opening), None, Family::Open),
        _ => {
            let (g, f) = session(st);
            (g, st.word(), f)
        }
    }
}

/// A call's outcome (design.md §8.1): its glyph, its word (none when it
/// ended ok: the commonest outcome stays silent) and its family. `waiting`:
/// a prompt waits on it; `seen`: not attached, so a call that has not
/// ended is as last seen.
pub(crate) fn call(st: Option<ToolStatus>, waiting: bool, seen: bool) -> (Glyph, Option<&'static str>, Family) {
    match st {
        Some(ToolStatus::Done) => (Glyph::Ok, None, Family::Ok),
        // Cards D (cards4/proposal.md §2, §4): sentence-case Sans words; a
        // failed bash says its exit code instead (`turns::exit_code`).
        Some(ToolStatus::Failed) => (Glyph::Failed, Some("Failed"), Family::Err),
        Some(ToolStatus::Denied) => (Glyph::Failed, Some("Denied"), Family::Err),
        Some(ToolStatus::Cancelled) => (Glyph::Cancelled, Some("Cancelled"), Family::Warn),
        // The daemon stopped it at its output limit: neither ok nor failed;
        // its facts say so.
        Some(ToolStatus::Unknown) => (Glyph::Limit, Some("stopped at output limit"), Family::Warn),
        Some(ToolStatus::Queued) => (Glyph::Idle, Some("Queued"), Family::Rest),
        _ if waiting => (Glyph::Needs, Some("Waiting for you"), Family::Warn),
        _ if seen => (Glyph::Idle, Some("Last seen running"), Family::Rest),
        // Running says nothing: its orbit and its clock do.
        _ => (Glyph::Run, None, Family::Run),
    }
}

/// A worker's state as motion keys it: a re-attach's demoted start
/// (`demoted`, [`crate::subagents::View::demoted`]) is still running, so
/// neither the reconnect's demote nor its lift on the next page plays a
/// write-on (motion.md §8: a reconnect is history).
pub(crate) fn steady(l: Liveness, demoted: bool) -> Liveness {
    if demoted && l == Liveness::Started { Liveness::Running } else { l }
}

/// A worker's glyph, its word outside run surfaces (Display caps) and
/// inside them (Mono), and its family (design.md §4.2).
pub(crate) fn worker(l: Liveness) -> (Glyph, &'static str, &'static str, Family) {
    match l {
        Liveness::Started => (Glyph::Queued, label::STARTED, "started", Family::Rest),
        Liveness::Running => (Glyph::Run, label::RUNNING, "running", Family::Run),
        Liveness::Cancelling => (Glyph::Cancelling, label::CANCELLING, "cancelling", Family::Warn),
        Liveness::Done => (Glyph::Ok, label::COMPLETED, "completed", Family::Ok),
        Liveness::Failed => (Glyph::Failed, label::FAILED, "failed", Family::Err),
        Liveness::Cancelled => (Glyph::Cancelled, label::CANCELLED, "cancelled", Family::Warn),
        Liveness::TimedOut => (Glyph::Limit, label::TIMED_OUT, "timed out", Family::Warn),
        Liveness::LastSeen => (Glyph::Idle, label::LAST_SEEN, "last seen running", Family::Rest),
        Liveness::Gone => (Glyph::Gone, label::GONE, "gone", Family::Rest),
    }
}

/// A folded run's stacked tally bar (design.md §8.2): its tools, most used
/// first (`n` of each: its calls), in a bar `h` px tall. The first
/// `K = min(tools, h/4)` are drawn (the proportional part keeps at least
/// half the bar); each gets 2 px and its share of the rest,
/// `(h − 2K)·nᵢ / Σ_K n`, floored. The pixels flooring leaves go one each
/// to the largest fractional parts, ties in tally order (Hamilton's
/// method): every segment is within 1 px of its exact share, equal counts
/// within 1 px of each other, heights never grow down the tally, and the
/// tools not drawn take no one's colour. Yields (index, top, height), top
/// to bottom; nothing allocated (K ≤ h/4: a rank is K steps).
// Cards D folds a run without its bar (C5 bent); kept, with its tests,
// for the rail pass.
#[cfg_attr(not(test), allow(dead_code))]
pub(crate) fn tally_bar<'a, T>(tally: &'a [T], n: impl Fn(&T) -> usize + 'a, h: u32) -> impl Iterator<Item = (usize, u32, u32)> + 'a {
    let k = tally.len().min(h as usize / 4);
    let drawn = &tally[..k];
    // A tool in a tally was called at least once.
    let n = move |t: &T| n(t).max(1);
    let sum = drawn.iter().map(&n).sum::<usize>().max(1);
    let free = h as usize - 2 * k;
    // Its whole pixels and what flooring cut off (in 1/sum px).
    let share = move |t: &T| (free * n(t) / sum, free * n(t) % sum);
    let left = free - drawn.iter().map(|t| share(t).0).sum::<usize>();
    let mut top = 0;
    drawn.iter().enumerate().map(move |(i, t)| {
        let (whole, cut) = share(t);
        let ahead = drawn.iter().enumerate().filter(|&(j, u)| {
            let c = share(u).1;
            c > cut || (c == cut && j < i)
        });
        let s = 2 + (whole + usize::from(ahead.count() < left)) as u32;
        let seg = (i, top, s);
        top += s;
        seg
    })
}

// ── Cards D's life glyphs (cards4/proposal.md §4, §9) ─────────────────────

/// A call's or a worker's state in a card (cards4/proposal.md §4): one
/// 16 px stroked family, 1.5 px strokes, each its own sprite (rasterized
/// once per size and scale, batched with the text). The rail and the tabs
/// keep the braille family above.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum Life {
    /// A dotted ring, `dim`.
    Queued,
    /// Running: the lattice's running face, `acc` ([`crate::lattice`]).
    Run,
    /// Not attached: as last seen, the running still pose in `dim`.
    Seen,
    /// A tick, `dim` (lit `ok` as it lands live).
    Done,
    /// A cross on a 35 % `err` ring.
    Failed,
    /// A dash on a `dim` ring: stopped at the output limit.
    Limit,
    /// An `acc` dot in an `acc` ring at 55 %.
    Wait,
    /// A ring and a slash, `err`.
    Denied,
    /// A dash on a 45 % `dim` ring.
    Cancelled,
    /// Running, its output being written: the family's streaming form.
    Stream,
    /// Thinking (its own form).
    Think,
    /// A spawn call whose workers are live (its own form).
    Workers,
}

impl Life {
    pub(crate) const ALL: [Life; 12] = [
        Life::Queued,
        Life::Run,
        Life::Seen,
        Life::Done,
        Life::Failed,
        Life::Limit,
        Life::Wait,
        Life::Denied,
        Life::Cancelled,
        Life::Stream,
        Life::Think,
        Life::Workers,
    ];

    /// Its index: what [`crate::motion::Motion::change`] remembers.
    pub(crate) fn code(self) -> u64 {
        Life::ALL.iter().position(|l| *l == self).unwrap_or(0) as u64
    }

    pub(crate) fn of_code(c: u64) -> Option<Life> {
        Life::ALL.get(c as usize).copied()
    }

    /// Running or streaming: work going on.
    pub(crate) fn live(self) -> bool {
        matches!(self, Life::Run | Life::Stream | Life::Think | Life::Workers)
    }

    /// A code that was [`Life::live`].
    pub(crate) fn was_live(code: u64) -> bool {
        Life::of_code(code).is_some_and(Life::live)
    }

    /// Its form in the spinner style (the live and waiting states), or
    /// none (it lands on a stroked mark).
    pub(crate) fn pat(self) -> Option<crate::spinner::Pat> {
        use crate::spinner::Pat;
        Some(match self {
            Life::Queued => Pat::Queued,
            Life::Run | Life::Seen => Pat::Run,
            Life::Stream => Pat::Stream,
            Life::Think => Pat::Think,
            Life::Workers => Pat::Workers,
            Life::Wait => Pat::Needs,
            _ => return None,
        })
    }

    /// What it shows, as a family draws it (as last seen: the running
    /// still, in `dim`).
    pub(crate) fn show(self) -> crate::spinner::Show {
        use crate::spinner::{Outcome, Show};
        if let Some(p) = self.pat() {
            return Show::Pat(p);
        }
        Show::Mark(match self {
            Life::Failed => Outcome::Failed,
            Life::Denied => Outcome::Denied,
            Life::Cancelled => Outcome::Cancelled,
            Life::Limit => Outcome::Limit,
            _ => Outcome::Done,
        })
    }
}

/// The box every life glyph is drawn in.
pub(crate) const LIFE: f32 = crate::spinner::LIFE;
/// Its ring's radius and stroke.
const LIFE_R: f32 = 6.;
const LIFE_STROKE: f32 = 1.5;

/// A life glyph's mark (its strokes cut for the write-on, as [`CUTS`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Mark {
    Tick,
    Cross,
    Slash,
    Dash,
    Dot,
}

impl Mark {
    const ALL: [Mark; 5] = [Mark::Tick, Mark::Cross, Mark::Slash, Mark::Dash, Mark::Dot];

    /// An outcome's strokes (the part that writes on).
    fn of(o: crate::spinner::Outcome) -> Mark {
        use crate::spinner::Outcome;
        match o {
            Outcome::Done => Mark::Tick,
            Outcome::Failed => Mark::Cross,
            Outcome::Denied => Mark::Slash,
            Outcome::Cancelled | Outcome::Limit => Mark::Dash,
        }
    }

    fn stem(self) -> &'static str {
        match self {
            Mark::Tick => "life/tick",
            Mark::Cross => "life/cross",
            Mark::Slash => "life/slash",
            Mark::Dash => "life/dash",
            Mark::Dot => "life/dot",
        }
    }

    fn lines(self) -> &'static [&'static [(f32, f32)]] {
        match self {
            Mark::Tick => &[&[(4.5, 8.3), (7., 10.8), (11.5, 5.4)]],
            Mark::Cross => &[&[(5.6, 5.6), (10.4, 10.4)], &[(10.4, 5.6), (5.6, 10.4)]],
            // Ring to ring at 45°.
            Mark::Slash => &[&[(3.76, 12.24), (12.24, 3.76)]],
            Mark::Dash => &[&[(5., 8.), (11., 8.)]],
            Mark::Dot => &[],
        }
    }
}

/// The sprite paths, built once: `life/ring.svg`, each mark at each cut
/// (`life/tick~k.svg`, `k` 1..=[`LIFE_CUTS`]), and the ping's ring at each
/// half pixel of its radius (`life/ping~R.svg`, `R` 12..=22, in a 24 px
/// box). The running state is the lattice's quads (no arc sprites).
struct LifePaths {
    marks: Vec<Vec<SharedString>>,
    pings: Vec<SharedString>,
}

/// A life mark's write-on in cuts (indicators/proposal.md §6, the
/// write-on fix): 12 over `base` is one cut a frame at 60 Hz.
pub(crate) const LIFE_CUTS: u32 = 12;

static LIFE_PATHS: std::sync::LazyLock<LifePaths> = std::sync::LazyLock::new(|| LifePaths {
    marks: Mark::ALL.iter().map(|m| (1..=LIFE_CUTS).map(|k| SharedString::from(format!("{}~{k}.svg", m.stem()))).collect()).collect(),
    pings: (PING_FROM..=PING_TO).map(|r| SharedString::from(format!("life/ping~{r}.svg"))).collect(),
});

/// The ping's ring, in half pixels of its radius: 6 → 11 (§8 #7).
const PING_FROM: u32 = 12;
const PING_TO: u32 = 22;
const PING_BOX: f32 = 24.;

/// The round ring a 16 px mark sits in (Phosphor's frame).
pub(crate) const LIFE_RING: &str = "life/ring.svg";

/// A 16 px outcome's mark drawn to `p` (0..1 of its strokes, cut at
/// ⌈p · [`LIFE_CUTS`]⌉, as [`mark10`]: its first cut as soon as it starts,
/// as the mock strokes it; none at 0).
pub(crate) fn life_mark(o: crate::spinner::Outcome, p: f32) -> Option<SharedString> {
    mark_path(Mark::of(o), ((p.clamp(0., 1.) * LIFE_CUTS as f32).ceil() as u32).min(LIFE_CUTS))
}

/// A 10 px outcome's glyph drawn to `p` ([`draw_at`]): its strokes cut at
/// ⌈p · [`CUTS`]⌉, its quads at `p` of their width.
pub(crate) fn mark10(pen: &mut dyn crate::spinner::Pen, o: crate::spinner::Outcome, p: f32, c: Hsla) {
    use crate::spinner::Outcome;
    let g = match o {
        Outcome::Done => Glyph::Ok,
        Outcome::Failed | Outcome::Denied => Glyph::Failed,
        Outcome::Cancelled => Glyph::Cancelled,
        Outcome::Limit => Glyph::Limit,
    };
    if p <= 0. {
        return;
    }
    if g.sprite().is_some() {
        let k = ((p * CUTS as f32).ceil() as u32).clamp(1, CUTS);
        if let Some(path) = cut_path(g, k) {
            pen.sprite(SharedString::new_static(path), 0., 0., g.size(), c);
        }
        return;
    }
    for part in g.parts() {
        if let Part::Fill(x, y, w, h) = *part {
            pen.quad(x, y, w * p.min(1.), h, c);
        }
    }
}

fn mark_path(m: Mark, k: u32) -> Option<SharedString> {
    let i = Mark::ALL.iter().position(|x| *x == m)?;
    (k > 0).then(|| LIFE_PATHS.marks[i][(k.min(LIFE_CUTS) - 1) as usize].clone())
}

/// A life sprite's SVG, written from the table above.
fn life_svg(path: &str) -> Option<String> {
    let (s, w) = (LIFE, LIFE_STROKE);
    let head =
        |size: f32| format!(r#"<svg xmlns="http://www.w3.org/2000/svg" width="{size}" height="{size}" viewBox="0 0 {size} {size}">"#);
    let c = LIFE / 2.;
    let body = match path {
        LIFE_RING => format!(r##"<circle cx="{c}" cy="{c}" r="{LIFE_R}" fill="none" stroke="#000" stroke-width="{w}"/>"##),
        _ => {
            let (stem, k) = path.strip_suffix(".svg")?.rsplit_once('~')?;
            let k: u32 = k.parse().ok()?;
            match stem {
                "life/ping" if (PING_FROM..=PING_TO).contains(&k) => {
                    let c = PING_BOX / 2.;
                    return Some(format!(
                        r##"{}<circle cx="{c}" cy="{c}" r="{}" fill="none" stroke="#000" stroke-width="{w}"/></svg>"##,
                        head(PING_BOX),
                        k as f32 / 2.
                    ));
                }
                _ => {
                    let m = Mark::ALL.into_iter().find(|m| m.stem() == stem)?;
                    if !(1..=LIFE_CUTS).contains(&k) {
                        return None;
                    }
                    if m == Mark::Dot {
                        format!(r##"<circle cx="{c}" cy="{c}" r="{}" fill="#000"/>"##, 2.5 * k as f32 / LIFE_CUTS as f32)
                    } else {
                        format!(
                            r##"<path d="{}" fill="none" stroke="#000" stroke-width="{w}" stroke-linecap="round" stroke-linejoin="round"/>"##,
                            cut_lines(m.lines(), k)
                        )
                    }
                }
            }
        }
    };
    Some(format!("{}{body}</svg>", head(s)))
}

/// Polylines drawn to `k / LIFE_CUTS` of their whole length, in order: an SVG path.
fn cut_lines(lines: &[&[(f32, f32)]], k: u32) -> String {
    let seg = |a: (f32, f32), b: (f32, f32)| ((b.0 - a.0).powi(2) + (b.1 - a.1).powi(2)).sqrt();
    let total: f32 = lines.iter().map(|pts| pts.windows(2).map(|w| seg(w[0], w[1])).sum::<f32>()).sum();
    let mut left = total * k.min(LIFE_CUTS) as f32 / LIFE_CUTS as f32;
    let mut d = String::new();
    for pts in lines {
        if left <= 1e-4 {
            break;
        }
        let _ = write!(d, "M{} {}", pts[0].0, pts[0].1);
        for w in pts.windows(2) {
            let l = seg(w[0], w[1]);
            if left >= l - 1e-4 {
                let _ = write!(d, "L{} {}", w[1].0, w[1].1);
                left -= l;
            } else {
                let t = left / l;
                let _ = write!(d, "L{:.2} {:.2}", w[0].0 + (w[1].0 - w[0].0) * t, w[0].1 + (w[1].1 - w[0].1) * t);
                left = 0.;
                break;
            }
        }
    }
    d
}

/// What a life glyph is painted in (§4): its mark over its ground (a
/// mark's frame is its family's, at its outcome's strength).
pub(crate) type LifeInk = crate::spinner::Ink;

/// A life glyph's colours (§4): `dim`, `err` and `acc` on the card's ground.
pub(crate) fn life_ink(l: Life, ground: Hsla, p: &Palette) -> LifeInk {
    let mark = match l {
        Life::Queued | Life::Seen | Life::Done | Life::Limit | Life::Cancelled => p.dim_t,
        Life::Run | Life::Stream | Life::Think | Life::Workers | Life::Wait => p.acc,
        Life::Failed | Life::Denied => p.err,
    };
    LifeInk { mark, ground }
}

/// The marks' colours on a card (§4): a done tick lands `ok` and rests
/// `dim`.
fn life_tones(p: &Palette) -> crate::spinner::Tones {
    crate::spinner::Tones { ok: p.ok, rest: p.dim_t, err: p.err, tone: p.dim_t }
}

/// A life glyph at rest (§4): a form's still pose, or a mark in its frame.
pub(crate) fn life(l: Life, ink: LifeInk) -> Div {
    crate::spinner::still_el(LIFE, l.show(), ink, crate::spinner::Tones::one(ink.mark)).debug_selector(move || format!("life-{l:?}"))
}

/// A live 16 px form (a card's running or streaming call, the composer's
/// cell) on its own clock ([`form`]). Reduced, Off, low power: its still,
/// no frames.
pub(crate) fn live16(fx: &std::rc::Rc<crate::motion::Motion>, pat: crate::spinner::Pat, mark: Hsla, ground: Hsla, key: u64) -> AnyElement {
    let f = crate::forms::Form {
        n: LIFE,
        show: crate::spinner::Show::Pat(pat),
        ink: crate::spinner::Ink { mark, ground },
        tones: crate::spinner::Tones::one(mark),
        gk: crate::forms::Surface::Card.glow(ground),
        since: None,
        turn: None,
        hold: false,
    };
    form(fx, f, key)
}

/// The ping (§8 #7, #8): a ring going out from the glyph's centre, `p`
/// (0..1) of the way, r 6 → 11, its colour `0.7 → 0` of the way off the
/// ground. Absolute, centred on the 16 px box (it overflows it).
pub(crate) fn ping(p: f32, color: Hsla, ground: Hsla) -> Svg {
    let r = (PING_FROM as f32 + (PING_TO - PING_FROM) as f32 * p).round() as u32;
    let path = LIFE_PATHS.pings[(r.clamp(PING_FROM, PING_TO) - PING_FROM) as usize].clone();
    let off = (LIFE - PING_BOX) / 2.;
    svg().path(path).absolute().left(px(off)).top(px(off)).size(px(PING_BOX)).text_color(crate::motion::mix(ground, color, 0.7 * (1. - p)))
}

/// The state indicator (cards4/proposal.md §4, §8; spinners/NOTES.md):
/// **the one interface** card motion draws a call's or a worker's state
/// through. A row, a spawn row, a block, the agent rail and the composer's
/// cell hand it the state, the ground and the change; how each state looks
/// and moves lives in the spinner style ([`crate::spinner`]) alone, so the
/// family is swapped without touching the cards.
///
/// The live and waiting states are the family's forms on the indicator's
/// own clock (`key`), moving on the beat layer ([`form`]). A change while
/// watched (`change`: when, and from what, [`Life::code`]) is the shared
/// choreography's ([`crate::forms::render`]); Reduced: the cross-fade
/// between stills; Off, low power and history: at rest. Only a form that
/// moves or a change that plays asks for anything. `wait`: when a prompt
/// came to wait on it (needs you's pings).
pub(crate) fn indicator(
    fx: &std::rc::Rc<crate::motion::Motion>,
    l: Life,
    ground: Hsla,
    p: &Palette,
    change: Option<(std::time::Instant, u64)>,
    wait: Option<std::time::Instant>,
    key: u64,
) -> AnyElement {
    let ink = life_ink(l, ground, p);
    let from = change.and_then(|c| Life::of_code(c.1)).filter(|f| *f != l);
    // The form on its own clock, its change on the layer.
    let hold = l == Life::Seen;
    let f = crate::forms::Form {
        n: LIFE,
        show: l.show(),
        ink,
        tones: life_tones(p),
        gk: if hold { 0. } else { crate::forms::Surface::Card.glow(ground) },
        since: wait.filter(|_| l == Life::Wait),
        turn: from.zip(change).map(|(from, (at, _))| crate::forms::Turn { from: from.show(), old: life_ink(from, ground, p).mark, at }),
        hold,
    };
    let el = form(fx, f, key);
    div().relative().flex_none().size(px(LIFE)).debug_selector(move || format!("life-{l:?}")).child(el).into_any_element()
}

/// When the window's Needs you came while watched (its pings' record;
/// read with `on` false while it is away, so the next one is a change).
pub(crate) fn needs_since(fx: &crate::motion::Motion, on: bool) -> Option<std::time::Instant> {
    fx.chrome().change(crate::motion::Tag::Waiting, u64::MAX, u64::from(on), None).filter(|w| on && w.1 == 0).map(|w| w.0)
}

/// The window's Needs you at 10 px (the top bar, the tray's stub): the
/// crosshair, pinging from when it came (five, then still).
pub(crate) fn needs_live(
    fx: &std::rc::Rc<crate::motion::Motion>,
    mark: Hsla,
    ground: Hsla,
    surface: crate::forms::Surface,
    key: u64,
) -> AnyElement {
    form10(fx, Glyph::Needs, mark, ground, surface, needs_since(fx, true), None, key).unwrap_or_else(|| draw_on(Glyph::Needs, mark, ground))
}

/// A call's life glyph (§4) from its status: `waiting` on a prompt, `seen`
/// (not attached: a call not ended is as last seen).
pub(crate) fn life_of_call(st: Option<ToolStatus>, waiting: bool, seen: bool) -> Life {
    match st {
        Some(ToolStatus::Done) => Life::Done,
        Some(ToolStatus::Failed) => Life::Failed,
        Some(ToolStatus::Denied) => Life::Denied,
        Some(ToolStatus::Cancelled) => Life::Cancelled,
        Some(ToolStatus::Unknown) => Life::Limit,
        Some(ToolStatus::Queued) => Life::Queued,
        _ if waiting => Life::Wait,
        _ if seen => Life::Seen,
        _ => Life::Run,
    }
}

/// A worker's life glyph (§4, a spawn row and a chip).
pub(crate) fn life_of_worker(l: Liveness) -> Life {
    match l {
        Liveness::Started => Life::Queued,
        Liveness::Running => Life::Run,
        Liveness::Cancelling => Life::Run,
        Liveness::Done => Life::Done,
        Liveness::Failed => Life::Failed,
        Liveness::Cancelled => Life::Cancelled,
        Liveness::TimedOut => Life::Limit,
        Liveness::LastSeen | Liveness::Gone => Life::Seen,
    }
}

#[cfg(test)]
mod tests {
    use super::{Family, GO, Glyph, Part, Sprites, call, svg_of, tally_bar, worker};
    use crate::subagents::Liveness;
    use gpui_kit::AssetSource;
    use synaps_client::transcript::ToolStatus;

    /// NOTES v2 §6: working's mark is the accent on every ground (each the
    /// accent's role floored there), its word the run colour; needs you at
    /// 10 px stays `warn_mark`. A custom accent reaches the rail, the tabs
    /// and the chips (round 1 kept them on the theme's run colour).
    #[test]
    fn working_is_the_accent_on_every_ground() {
        use super::{Ground, ink};
        use crate::theme::{Palette, resolve};
        for (name, raw) in crate::palettes::THEMES.iter() {
            for accent in [None, Some(0x7cff4f), Some(0xff6b35), Some(0x1a2a6c)] {
                let p = Palette::of(&resolve(raw, accent).0);
                let want = [
                    (Ground::Canvas, p.you_mark),
                    (Ground::Run, p.you_mark_t),
                    (Ground::User, p.you_mark),
                    (Ground::Chrome, p.you_bar),
                    (Ground::Card, p.you_k),
                ];
                for (g, mark) in want {
                    assert_eq!(ink(Family::Run, g, &p).1, mark, "{name} {accent:?} {g:?}: working's mark, the accent's role there");
                }
                assert_eq!(ink(Family::Run, Ground::Chrome, &p).0, p.run_ch, "{name}: its word keeps the run colour");
                assert_eq!(ink(Family::Warn, Ground::Chrome, &p).1, p.warn_mark_ch, "{name}: needs you at 10 px, warn_mark");
            }
            // The accent picker reaches the rail, the tabs and the chips.
            let [a, b] = [0x7cff4f, 0xff6b35].map(|c| Palette::of(&resolve(raw, Some(c)).0));
            for g in [Ground::Chrome, Ground::Card, Ground::User] {
                assert_ne!(ink(Family::Run, g, &a).1, ink(Family::Run, g, &b).1, "{name} {g:?}: the accent moves it");
            }
        }
    }

    /// The edge light's ask (spinners v2 §7): a working light moves, so
    /// without the layer it asks for the grid's next tick (the app's
    /// frame draws its next pose), and on the layer nothing of the frame
    /// (the layer's paint arms the tick); a still one (needs you from
    /// before) asks nothing either way.
    #[test]
    fn a_moving_edge_light_without_the_layer_asks_the_next_tick() {
        use crate::forms::Lane;
        use crate::motion::{Level, Motion};
        use crate::spinner::{Ink, Pat, Show, TICK, Tones};
        use std::time::Duration;
        let t0 = std::time::Instant::now();
        let ink = Ink { mark: gpui_kit::hsla(0.6, 0.5, 0.6, 1.), ground: gpui_kit::hsla(0., 0., 0.1, 1.) };
        let lane = |show: Pat| Lane {
            len: 44.,
            vertical: true,
            show: Some(Show::Pat(show)),
            ink,
            lit: None,
            tones: Tones::one(ink.mark),
            since: None,
            turn: None,
        };
        for layer in [false, true] {
            for (pat, moves) in [(Pat::Run, true), (Pat::Stream, true), (Pat::Needs, false)] {
                let fx = std::rc::Rc::new(Motion::new(t0));
                if layer {
                    fx.set_layer();
                }
                let at = t0 + TICK * 40 + Duration::from_millis(3);
                fx.begin_frame(Level::Full, false, at);
                assert!(super::lane(&fx, lane(pat), 7).is_some(), "{pat:?}: lit");
                let want = (moves && !layer).then(|| t0 + TICK * 41);
                assert_eq!(fx.demand(), (false, want), "layer {layer}, {pat:?}");
            }
        }
    }

    /// The live and waiting glyphs are the spinner style's (spinners/NOTES):
    /// `Run` and `Workers` its running form, `Opening` its reconnecting one,
    /// `Needs` its needs-you form, `Queued` (a worker started) its queued
    /// one; the drawing table has no parts for them, and each draws a
    /// still pose of its own in each style.
    #[test]
    fn the_live_glyphs_are_the_spinner_styles() {
        use crate::spinner::{Ink, Pat, Recorder, SpinnerStyle};
        assert_eq!(Glyph::ALL.iter().filter(|g| g.styled().is_some()).count(), 5);
        assert_eq!(Glyph::Run.styled(), Some(Pat::Run));
        assert_eq!(Glyph::Workers.styled(), Some(Pat::Workers));
        assert_eq!(Glyph::Opening.styled(), Some(Pat::Reconnect));
        assert_eq!(Glyph::Queued.styled(), Some(Pat::Queued));
        let ink = Ink { mark: gpui_kit::hsla(0., 0., 1., 1.), ground: gpui_kit::hsla(0., 0., 0., 1.) };
        for s in SpinnerStyle::ALL {
            crate::spinner::set_style(s);
            let mut drawn = Vec::new();
            for g in [Glyph::Run, Glyph::Opening, Glyph::Needs, Glyph::Queued] {
                assert!(g.parts().is_empty(), "{g:?}: the style draws it");
                let mut r = Recorder::new(1.);
                crate::spinner::still(&mut r, 10., g.show().unwrap(), ink, crate::spinner::Tones::one(ink.mark));
                assert!(!r.prims.is_empty(), "{s:?} {g:?}");
                assert!(!drawn.contains(&r.prims), "{s:?} {g:?}: its own still");
                drawn.push(r.prims);
            }
        }
        crate::spinner::set_style(SpinnerStyle::default());
        assert_eq!(Glyph::Ok.show(), Some(crate::spinner::Show::Mark(crate::spinner::Outcome::Done)));
        assert_eq!(Glyph::Idle.show(), None);
    }

    /// Every cut's static path names its glyph and cut (Shady N7: the
    /// table stands in for a `format!` per write-on frame).
    #[test]
    fn every_cut_path_names_its_cut() {
        for g in Glyph::ALL.into_iter().filter(|g| g.sprite().is_some()) {
            for k in 1..=super::CUTS {
                let path = super::cut_path(g, k).expect("a sprite glyph's cut");
                assert_eq!(super::parse_cut(path), Some((g, k)), "{path}");
            }
        }
        assert_eq!(super::cut_path(Glyph::Run, 3), None, "quads are not cut");
    }

    /// The drawing table is injective (`GO` is `Fold` by design: one
    /// chevron; `Workers` is `Run`'s lattice by design, indicators/proposal.md
    /// §8: the session is busy either way) and every part stays inside its
    /// box, strokes with their half width.
    #[test]
    fn every_glyph_is_unique_and_inside_its_box() {
        for (i, a) in Glyph::ALL.iter().enumerate() {
            // The spinner style draws these (`the_live_glyphs_are_the_spinner_styles`).
            if a.styled().is_some() {
                continue;
            }
            for b in Glyph::ALL[i + 1..].iter().filter(|b| b.styled().is_none()) {
                assert_ne!(a.parts(), b.parts(), "{a:?} and {b:?} are drawn alike");
            }
            let (s, half) = (a.size(), a.stroke() / 2.);
            for part in a.parts() {
                match *part {
                    Part::Fill(x, y, w, h) | Part::Frame(x, y, w, h) => {
                        assert!(x >= 0. && y >= 0. && x + w <= s && y + h <= s && w > 0. && h > 0., "{a:?}: {part:?}");
                    }
                    Part::Line(pts) | Part::Poly(pts) => {
                        assert!(pts.len() >= 2, "{a:?}");
                        for &(x, y) in pts {
                            assert!(x - half >= 0. && y - half >= 0. && x + half <= s && y + half <= s, "{a:?}: ({x}, {y})");
                        }
                    }
                }
            }
            assert!(!a.parts().is_empty(), "{a:?}");
        }
        assert_eq!(GO, Glyph::Fold);
    }

    /// A glyph is quads or strokes, never both; every stroked glyph (and
    /// only those) is a sprite the app's assets serve, its SVG written from
    /// its drawing.
    #[test]
    fn every_stroked_glyph_is_a_sprite() {
        let mut paths = Vec::new();
        for g in Glyph::ALL {
            let lines = g.parts().iter().filter(|p| matches!(p, Part::Line(_) | Part::Poly(_))).count();
            assert!(lines == 0 || lines == g.parts().len(), "{g:?} mixes quads and strokes");
            assert_eq!(g.sprite().is_some(), lines > 0, "{g:?}");
            let Some(path) = g.sprite() else { continue };
            assert!(!paths.contains(&path), "{path}");
            paths.push(path);
            let svg = Sprites.load(path).unwrap().unwrap_or_else(|| panic!("{path} not served"));
            assert_eq!(&*svg, svg_of(g).as_bytes());
            assert_eq!(svg_of(g).matches('M').count(), lines, "{g:?}: one subpath per line");
        }
        assert_eq!(paths.len(), 8);
        assert_eq!(
            svg_of(Glyph::Ok),
            r##"<svg xmlns="http://www.w3.org/2000/svg" width="10" height="10" viewBox="0 0 10 10"><path d="M1.5 5.5L4 8L8.5 2" fill="none" stroke="#000" stroke-width="1.5"/></svg>"##
        );
        assert_eq!(
            svg_of(Glyph::Close),
            r##"<svg xmlns="http://www.w3.org/2000/svg" width="8" height="8" viewBox="0 0 8 8"><path d="M1.6 1.6L6.4 6.4M6.4 1.6L1.6 6.4" fill="none" stroke="#000" stroke-width="1"/></svg>"##
        );
        assert!(Sprites.load("glyph/nope.svg").unwrap().is_none());
        assert!(Sprites.load("").unwrap().is_none());
        assert_eq!(Sprites.list("glyph/").unwrap().len(), 8);
        // The stars: one closed outline, joined round; the favourite's filled.
        let star = svg_of(Glyph::Star);
        assert!(star.contains(r#"L3.82 3.63Z" fill="none""#) && star.contains(r#"stroke-linejoin="round""#), "{star}");
        assert!(svg_of(Glyph::Starred).contains(r##"Z" fill="#000""##), "{}", svg_of(Glyph::Starred));
        assert!(!svg_of(Glyph::Ok).contains("linejoin"));
    }

    /// A write-on's cuts: served for every stroked glyph, drawn to their
    /// share of its strokes' length (`Failed`: the first stroke, then the
    /// second), the last cut the whole sprite; nothing else parses.
    #[test]
    fn write_on_cuts_are_sprites_of_their_share() {
        use super::{CUTS, svg_cut};
        for g in Glyph::ALL.into_iter().filter(|g| g.sprite().is_some()) {
            let base = g.sprite().unwrap().trim_end_matches(".svg");
            for k in 1..CUTS {
                let path = format!("{base}~{k}.svg");
                let svg = Sprites.load(&path).unwrap().unwrap_or_else(|| panic!("{path}"));
                assert_eq!(&*svg, svg_cut(g, k).as_bytes());
            }
            assert_eq!(svg_cut(g, CUTS), svg_of(g));
            assert!(Sprites.load(&format!("{base}~0.svg")).unwrap().is_none());
            assert!(Sprites.load(&format!("{base}~{CUTS}.svg")).unwrap().is_none());
        }
        // Half of `Failed` is its first stroke, whole; a quarter, half of it.
        assert!(svg_cut(Glyph::Failed, CUTS / 2).contains(r#"d="M2 2L8 8""#), "{}", svg_cut(Glyph::Failed, 4));
        assert!(svg_cut(Glyph::Failed, CUTS / 4).contains(r#"d="M2 2L5 5""#), "{}", svg_cut(Glyph::Failed, 2));
    }

    /// A call's state: the glyph never drops, ok has no word, and the
    /// families are the TUI's (cancelled is warn, as its subagent card).
    #[test]
    fn calls_map_to_one_glyph_word_and_family() {
        use ToolStatus as S;
        let c = |st, waiting, seen| call(st, waiting, seen);
        // Cards D (cards4/proposal.md §2, §4, an intended change): the
        // words in sentence case, running silent (its orbit and clock say it).
        assert_eq!(c(Some(S::Done), false, false), (Glyph::Ok, None, Family::Ok));
        assert_eq!(c(Some(S::Failed), false, false), (Glyph::Failed, Some("Failed"), Family::Err));
        assert_eq!(c(Some(S::Denied), true, false), (Glyph::Failed, Some("Denied"), Family::Err), "ended: a prompt no longer waits on it");
        assert_eq!(c(Some(S::Cancelled), false, false), (Glyph::Cancelled, Some("Cancelled"), Family::Warn));
        assert_eq!(c(Some(S::Unknown), false, false), (Glyph::Limit, Some("stopped at output limit"), Family::Warn));
        assert_eq!(c(Some(S::Queued), false, false), (Glyph::Idle, Some("Queued"), Family::Rest));
        assert_eq!(c(Some(S::Running), true, false), (Glyph::Needs, Some("Waiting for you"), Family::Warn));
        assert_eq!(c(None, true, true), (Glyph::Needs, Some("Waiting for you"), Family::Warn));
        assert_eq!(c(Some(S::Running), false, true), (Glyph::Idle, Some("Last seen running"), Family::Rest));
        assert_eq!(c(Some(S::Streaming), false, false), (Glyph::Run, None, Family::Run));
        // One life glyph each (§4), a worker's too.
        use super::{Life, life_of_call, life_of_worker};
        let lives: Vec<Life> = [Some(S::Done), Some(S::Failed), Some(S::Denied), Some(S::Cancelled), Some(S::Unknown), Some(S::Queued)]
            .into_iter()
            .map(|s| life_of_call(s, false, false))
            .chain([
                life_of_call(Some(S::Running), true, false),
                life_of_call(Some(S::Running), false, true),
                life_of_call(Some(S::Running), false, false),
            ])
            .collect();
        assert_eq!(
            lives,
            [Life::Done, Life::Failed, Life::Denied, Life::Cancelled, Life::Limit, Life::Queued, Life::Wait, Life::Seen, Life::Run]
        );
        assert_eq!(life_of_worker(Liveness::Running), Life::Run);
        assert_eq!(life_of_worker(Liveness::Done), Life::Done);
        assert_eq!(life_of_worker(Liveness::Failed), Life::Failed);
    }

    /// A worker's states: one glyph each (started is the spinner style's
    /// queued form, as the cards' spawn row has it), one word in each
    /// register.
    #[test]
    fn workers_map_to_one_glyph_and_word() {
        use crate::subagents::Status as S;
        let all = [
            Liveness::Started,
            Liveness::Running,
            Liveness::Cancelling,
            Liveness::Done,
            Liveness::Failed,
            Liveness::Cancelled,
            Liveness::TimedOut,
            Liveness::LastSeen,
            Liveness::Gone,
        ];
        let glyphs: Vec<Glyph> = all.iter().map(|&l| worker(l).0).collect();
        for (i, g) in glyphs.iter().enumerate() {
            let same: Vec<Liveness> = all.iter().zip(&glyphs).filter(|(_, h)| *h == g).map(|(l, _)| *l).collect();
            assert!(same.len() == 1, "{:?} shares {g:?} with {same:?}", all[i]);
        }
        for l in all {
            let (_, display, mono, _) = worker(l);
            assert_eq!(
                display.replace("   ", "\u{0}").replace(' ', "").replace('\u{0}', " ").to_lowercase(),
                mono.replace(" running", ""),
                "{l:?}"
            );
        }
        assert_eq!(worker(Liveness::Done), (Glyph::Ok, "C O M P L E T E D", "completed", Family::Ok));
        assert_eq!(worker(Liveness::Started).0, Glyph::Queued);
        assert_eq!(worker(Liveness::Cancelled).3, Family::Warn);
        assert_eq!(Liveness::of(Some(S::Running), false, true), Liveness::LastSeen);
        assert_eq!(Liveness::of(Some(S::Cancelling), true, true), Liveness::Cancelling);
        assert_eq!(Liveness::of(Some(S::Done), false, true), Liveness::Done, "how it ended stays so");
        assert_eq!(Liveness::of(None, true, true), Liveness::Started);
        assert_eq!(Liveness::of(Some(S::Started), true, true), Liveness::Started, "a start only in the history is not running");
        assert_eq!(Liveness::of(Some(S::Running), true, false), Liveness::Gone, "its session knows it no more");
        assert_eq!(Liveness::of(Some(S::Running), true, true).cancelling(true), Liveness::Cancelling);
        assert_eq!(Liveness::of(Some(S::Done), true, true).cancelling(true), Liveness::Done, "ended: a cancel too late changes nothing");
        assert_eq!(Liveness::of(Some(S::Started), true, true).cancelling(true), Liveness::Cancelling, "a re-attach's start, cancelled");
        assert!(Liveness::Gone.ended() && !Liveness::LastSeen.ended() && !Liveness::Started.ended());
    }

    fn bar(n: &[usize], h: u32) -> Vec<(usize, u32, u32)> {
        tally_bar(n, |&n| n, h).collect()
    }

    fn heights(n: &[usize], h: u32) -> Vec<u32> {
        bar(n, h).iter().map(|s| s.2).collect()
    }

    /// The stacked bar: 2 px each and a share of the rest ∝ the tally, the
    /// pixels flooring leaves to the largest fractional parts; segments
    /// touch and fill the bar exactly.
    #[test]
    fn the_tally_bar_stacks_its_counts() {
        // 7 tools, 36 px: 30·3/7 = 12 r 6/7 twice, 30/7 = 4 r 2/7; the 2 px
        // left go to the two 6/7s: 2 + 13, 2 + 13, 2 + 4.
        assert_eq!(bar(&[3, 3, 1], 36), [(0, 0, 15), (1, 15, 15), (2, 30, 6)]);
        assert_eq!(bar(&[4], 36), [(0, 0, 36)]);
        // 32·39/40 = 31.2, 32/40 = 0.8: the pixel left to the 0.8.
        assert_eq!(bar(&[39, 1], 36), [(0, 0, 33), (1, 33, 3)]);
        // The open summary's bar ends over the 1 px cut: 29·3/7 = 12 r 3/7
        // twice, 29/7 = 4 r 1/7, one pixel left: the first 3/7 (tally order).
        assert_eq!(heights(&[3, 3, 1], 35), [15, 14, 6]);
        // The finish gate's cases: a dominant tool and many singletons, and
        // 13 names (MCP tools): 9 drawn, the dominant one the tallest.
        let mut one_and_17 = vec![10];
        one_and_17.extend([1; 17]);
        assert_eq!(heights(&one_and_17, 36), [12, 3, 3, 3, 3, 3, 3, 3, 3]);
        // 18·nᵢ/56 = 6.43 3.86 2.57 1.61 1.29 0.96 0.64 0.32 0.32: 5 px left,
        // to .96 .86 .64 .61 .57.
        assert_eq!(heights(&[20, 12, 8, 5, 4, 3, 2, 1, 1, 1, 1, 1, 1], 36), [8, 6, 5, 4, 3, 3, 3, 2, 2]);
        // Shady's: equal counts drawn alike, never under a tool used less.
        let mut two_and_13 = vec![4, 4];
        two_and_13.extend([1; 13]);
        assert_eq!(heights(&two_and_13, 36), [7, 7, 4, 3, 3, 3, 3, 3, 3]);
        // The top tool has 2 of 10 calls: 5 px of 36, not a third of the bar.
        assert_eq!(heights(&[2, 1, 1, 1, 1, 1, 1, 1, 1], 36), [5, 4, 4, 4, 4, 4, 4, 4, 3]);
        // More tools than slots: the first h/4 drawn, the rest take no one's colour.
        let many = bar(&[1; 30], 36);
        assert_eq!(many.len(), 9);
        assert!(many.iter().all(|s| s.2 == 4));
        assert!(bar(&[], 36).is_empty());
    }

    /// Over random tallies (sorted, as a summary's are) at every summary
    /// height the steps give: tally order, heights never growing down it,
    /// at least 2 px each, at most h/4 drawn, touching, filling the bar;
    /// each within 1 px of its exact share, equal counts within 1 px.
    #[test]
    fn the_tally_bar_keeps_the_tally_order() {
        let mut x = 0x9e37_79b9_7f4a_7c15u64;
        let mut rnd = move |below: u64| {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            x % below
        };
        for _ in 0..20_000 {
            let tools = 1 + rnd(24) as usize;
            let mut n: Vec<usize> = (0..tools).map(|_| 1 + (rnd(40) * rnd(40) / 40) as usize).collect();
            n.sort_by_key(|&c| std::cmp::Reverse(c));
            for h in [27, 35, 36, 49] {
                let segs = bar(&n, h);
                assert_eq!(segs.len(), n.len().min(h as usize / 4), "{n:?} in {h}");
                assert_eq!(segs.iter().map(|s| s.2).sum::<u32>(), h, "{n:?} in {h}");
                let mut top = 0;
                for (k, &(i, t, s)) in segs.iter().enumerate() {
                    assert_eq!((i, t), (k, top), "{n:?} in {h}: in order, touching");
                    assert!(s >= 2, "{n:?} in {h}: {segs:?}");
                    top += s;
                }
                for w in segs.windows(2) {
                    assert!(w[0].2 >= w[1].2, "{n:?} in {h}: {segs:?} inverts");
                }
                let k = segs.len();
                let (free, sum) = ((h as usize - 2 * k) as f64, n[..k].iter().sum::<usize>() as f64);
                for (&(i, _, s), &c) in segs.iter().zip(&n) {
                    let exact = 2. + free * c as f64 / sum;
                    assert!((s as f64 - exact).abs() < 1., "{n:?} in {h}: segment {i} is {s}, its share {exact:.2}");
                }
                for (a, sa) in segs.iter().enumerate() {
                    for sb in segs[a + 1..].iter().filter(|sb| n[sb.0] == n[a]) {
                        assert!(sa.2.abs_diff(sb.2) <= 1, "{n:?} in {h}: equal counts {segs:?}");
                    }
                }
            }
        }
    }
}
