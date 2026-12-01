//! The spinner style (spinners/NOTES.md "Port spec v2"): every animated
//! state indicator in the app, at both sizes, is drawn by one family,
//! chosen like the accent (Lock, Phosphor, Trace). This module is the one
//! seam: the sites (the rail, the tabs, the chips, the cards, the blocks,
//! the agent rail, the composer's cell, the top bar, the NEEDS YOU stub,
//! the palette) reach it through [`crate::glyph`] and [`crate::motion`]
//! and never name a family, so a style swap touches no site.
//!
//! A family ([`Family`]) draws with quads on device pixels and pre-cut
//! sprites ([`Pen`]), never a GPUI path (a path costs a full-window MSAA
//! pass on every frame it is on): each form a pure function of the state
//! and the indicator's own clock on the shared quarter-beat grid
//! ([`TICK`]). The beat layer paints a form while it moves, with no app
//! frame; Reduced, Off, low power and history: each state's still.
//!
//! **Adding a family**: a file with a unit struct implementing [`Family`],
//! one variant in [`SpinnerStyle`] and its arm in [`SpinnerStyle::key`]
//! and [`SpinnerStyle::family`]. Nothing else moves: the clock, the layer,
//! the shared changes and the sites are the family's callers.

use std::cell::Cell;
use std::time::Duration;

use gpui_kit::*;

use crate::motion::{BEAT, mix};

/// The quarter beat (31.25 ms, 32 Hz): the grid every family steps on,
/// phase-locked to the beat ([`BEAT`] is [`PER_BEAT`] of them).
pub(crate) const TICK: Duration = Duration::from_nanos(BEAT.as_nanos() as u64 / PER_BEAT as u64);
/// Ticks a beat.
pub(crate) const PER_BEAT: u32 = 4;
/// The 16 px box (cards, blocks, the agent rail, the composer's cell);
/// anything smaller is the 10 px one (the rail, tabs, chips, top bar, palette).
pub(crate) const LIFE: f32 = 16.;

// ── the setting ───────────────────────────────────────────────────────

/// The spinner style: which family draws every indicator.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub(crate) enum SpinnerStyle {
    /// A reticle: its brackets turn, hunt, frame and close to a crosshair
    /// ([`crate::lock`]).
    Lock,
    /// An LED matrix: nine cells that fade, never step ([`crate::phosphor`]).
    /// The default: an unset setting's (a saved one stays the user's).
    #[default]
    Phosphor,
    /// Light on a square track ([`crate::trace`]).
    Trace,
}

/// The settings file's key (`settings.json`).
pub(crate) const SETTING: &str = "spinner";
/// A run's override (benches, evidence): `SYNAPS_DESK_SPINNER=phosphor`.
pub(crate) const ENV: &str = "SYNAPS_DESK_SPINNER";

impl SpinnerStyle {
    /// The default first, then the mock's order.
    pub(crate) const ALL: [SpinnerStyle; 3] = [SpinnerStyle::Phosphor, SpinnerStyle::Lock, SpinnerStyle::Trace];

    /// The families round 2 retired (NOTES v2: one motion each, no way to
    /// say seven states apart): a saved one is the default (not a pick of
    /// Lock).
    pub(crate) const RETIRED: [&str; 2] = ["shift", "signal"];

    pub(crate) fn key(self) -> &'static str {
        match self {
            SpinnerStyle::Lock => "lock",
            SpinnerStyle::Phosphor => "phosphor",
            SpinnerStyle::Trace => "trace",
        }
    }

    /// Its key's style; a retired one's is the default.
    pub(crate) fn parse(s: &str) -> Option<SpinnerStyle> {
        let s = s.trim();
        if SpinnerStyle::RETIRED.iter().any(|r| r.eq_ignore_ascii_case(s)) {
            return Some(SpinnerStyle::default());
        }
        SpinnerStyle::ALL.into_iter().find(|f| f.key().eq_ignore_ascii_case(s))
    }

    pub(crate) fn family(self) -> &'static dyn Family {
        match self {
            SpinnerStyle::Lock => &crate::lock::Lock,
            SpinnerStyle::Phosphor => &crate::phosphor::Phosphor,
            SpinnerStyle::Trace => &crate::trace::Trace,
        }
    }

    /// [`ENV`] for a run, else the saved choice, else the default, Phosphor
    /// (nothing saved: no key, as a reset leaves it, `null` or `""`). A name
    /// it does not know is said (and the next source taken); a retired one
    /// is the default, unsaid (it was a choice, not a typo).
    pub(crate) fn resolve(env: Option<&str>, saved: Option<&str>) -> (SpinnerStyle, Vec<String>) {
        let mut said = Vec::new();
        for (from, v) in [(ENV, env), ("settings.json's spinner", saved)] {
            let Some(v) = v else { continue };
            match SpinnerStyle::parse(v) {
                Some(s) => return (s, said),
                None => said.push(format!("{from} takes {}: {v}", SpinnerStyle::ALL.map(SpinnerStyle::key).join(", "))),
            }
        }
        (SpinnerStyle::default(), said)
    }
}

thread_local! {
    /// The style in force on the UI thread (every paint is on it; a test's
    /// window is its test's thread, so each test has its own).
    static STYLE: Cell<SpinnerStyle> = const { Cell::new(SpinnerStyle::Phosphor) };
    /// The style is the run's ([`ENV`]): Settings shows it, read-only.
    static PINNED: Cell<bool> = const { Cell::new(false) };
}

/// What pinned it, in Settings' words (its locked row).
pub(crate) const PIN: &str = "set by $SYNAPS_DESK_SPINNER";

/// The run's [`ENV`] chose the style.
pub(crate) fn pinned() -> bool {
    PINNED.with(Cell::get)
}

pub(crate) fn set_pinned(on: bool) {
    PINNED.with(|c| c.set(on));
}

/// The style in force.
pub(crate) fn style() -> SpinnerStyle {
    STYLE.with(Cell::get)
}

/// Sets it (at start; a settings row then refreshes the windows: cached
/// views don't see it change).
pub(crate) fn set_style(s: SpinnerStyle) {
    STYLE.with(|c| c.set(s));
}

/// The family in force.
pub(crate) fn family() -> &'static dyn Family {
    style().family()
}

// ── what an indicator shows ───────────────────────────────────────────

/// A state a family draws as its own form (the rest are the app's marks):
/// round 2's seven (NOTES "Port spec v2" §3), each a different kind of
/// motion and a different still.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum Pat {
    /// Work going on: a tool (a call, a busy session; where the app can't
    /// say what it is doing, this).
    Run,
    /// Thinking (a turn's reasoning, before its first call or word).
    Think,
    /// Workers running under it (a spawn call, a session with workers).
    Workers,
    /// A call's output (or the answer) being written: 16 px only (a
    /// streaming session on the rail shows running).
    Stream,
    /// Waiting its turn.
    Queued,
    /// Needs you (and asked: its colour is the accent's).
    Needs,
    /// On its way (opening, reconnecting).
    Reconnect,
}

impl Pat {
    /// Every form, in the spec's order.
    #[cfg(test)]
    pub(crate) const ALL: [Pat; 7] = [Pat::Queued, Pat::Think, Pat::Stream, Pat::Run, Pat::Workers, Pat::Needs, Pat::Reconnect];

    /// Work going on (a v2 form that goes out through the work's own
    /// changes: resolve, break, wind).
    pub(crate) fn work(self) -> bool {
        matches!(self, Pat::Run | Pat::Think | Pat::Stream | Pat::Workers)
    }
}

/// How a call or a worker ended: the app's marks (every family keeps
/// them; only the way in and, at 16 px, the frame change).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum Outcome {
    Done,
    Failed,
    Denied,
    Cancelled,
    Limit,
}

impl Outcome {
    /// Its 16 px frame's strength (none: the done tick has no frame).
    pub(crate) fn frame(self) -> Option<f32> {
        match self {
            Outcome::Done => None,
            Outcome::Failed => Some(0.35),
            Outcome::Cancelled => Some(0.45),
            Outcome::Denied | Outcome::Limit => Some(1.),
        }
    }
}

/// What an indicator shows: a family's form or a mark.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum Show {
    Pat(Pat),
    Mark(Outcome),
}

/// A form's colours: its mark over its ground.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Ink {
    pub(crate) mark: Hsla,
    pub(crate) ground: Hsla,
}

/// The marks' colours on a surface: a done tick lands `ok` and cools to
/// `rest`; failed and denied are `err`; cancelled and limit `tone`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Tones {
    pub(crate) ok: Hsla,
    pub(crate) rest: Hsla,
    pub(crate) err: Hsla,
    pub(crate) tone: Hsla,
}

impl Tones {
    /// One colour for every mark (a 10 px site passes the new state's).
    pub(crate) fn one(c: Hsla) -> Tones {
        Tones { ok: c, rest: c, err: c, tone: c }
    }

    /// `o`'s mark colour, a done tick `hot` (1: lit `ok` … 0: at rest).
    pub(crate) fn of(self, o: Outcome, hot: f32) -> Hsla {
        match o {
            Outcome::Done => mix(self.rest, self.ok, hot),
            Outcome::Failed | Outcome::Denied => self.err,
            Outcome::Cancelled | Outcome::Limit => self.tone,
        }
    }
}

// ── the pen ───────────────────────────────────────────────────────────

/// What a family draws with, in px from its box's top-left.
pub(crate) trait Pen {
    /// An opaque quad, its edges on device pixels (two that meet share an
    /// edge, at any scale).
    fn quad(&mut self, x: f32, y: f32, w: f32, h: f32, c: Hsla);
    /// A sprite (an asset path) filling the `s` px square at (`x`, `y`),
    /// tinted `c`.
    fn sprite(&mut self, path: SharedString, x: f32, y: f32, s: f32, c: Hsla);
    /// A sprite (an asset path) drawn in the `s` px square centred on
    /// `at`, turned and scaled about that centre by the matrix: it is
    /// rasterized once at `s` (one atlas tile, whatever the turn, the
    /// scale or the place), tinted `c`, its alpha `c`'s (round 2's pen,
    /// NOTES v2 §2).
    fn sprite_at(&mut self, path: SharedString, s: f32, at: Place, c: Hsla);
    /// Device pixels a px.
    fn scale(&self) -> f32;
}

/// Where [`Pen::sprite_at`] puts a sprite: its centre (px from the box,
/// any fraction), its turn (radians, clockwise) and its scale.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Place {
    pub(crate) cx: f32,
    pub(crate) cy: f32,
    pub(crate) rot: f32,
    pub(crate) sc: f32,
}

/// A pen on the window: `paint_quad` and `paint_svg`, at `origin`.
pub(crate) struct WindowPen<'a> {
    window: &'a mut Window,
    cx: &'a App,
    x: f32,
    y: f32,
    s: f32,
}

impl<'a> WindowPen<'a> {
    pub(crate) fn new(window: &'a mut Window, cx: &'a App, origin: Point<Pixels>) -> Self {
        let s = window.scale_factor();
        WindowPen { window, cx, x: f32::from(origin.x), y: f32::from(origin.y), s }
    }

    fn snap(&self, v: f32) -> f32 {
        (v * self.s).round() / self.s
    }
}

#[cfg(test)]
thread_local! {
    static PROBE: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Tests: GPUI shows a test only its frame's quads, so with the probe on
/// ([`probe_sprites`]) each sprite also paints its tile's bounds as a quad
/// of its colour, just before it: the scene then says where it went, under
/// what clip, and over or under what (a round 2 form is mostly sprites).
#[cfg(test)]
pub(crate) fn probe_sprites(on: bool) {
    PROBE.with(|p| p.set(on));
}

#[cfg(test)]
fn probe_sprite(window: &mut Window, b: Bounds<Pixels>, c: Hsla) {
    if PROBE.with(std::cell::Cell::get) {
        window.paint_quad(fill(b, c));
    }
}

#[cfg(not(test))]
fn probe_sprite(_: &mut Window, _: Bounds<Pixels>, _: Hsla) {}

impl Pen for WindowPen<'_> {
    fn quad(&mut self, x: f32, y: f32, w: f32, h: f32, c: Hsla) {
        let (x0, y0) = (self.snap(self.x + x), self.snap(self.y + y));
        let one = 1. / self.s;
        let (x1, y1) = (self.snap(self.x + x + w).max(x0 + one), self.snap(self.y + y + h).max(y0 + one));
        self.window.paint_quad(fill(Bounds::new(point(px(x0), px(y0)), size(px(x1 - x0), px(y1 - y0))), c));
    }

    fn sprite(&mut self, path: SharedString, x: f32, y: f32, s: f32, c: Hsla) {
        let b = Bounds::new(point(px(self.x + x), px(self.y + y)), size(px(s), px(s)));
        probe_sprite(self.window, b, c);
        let _ = self.window.paint_svg(b, path, None, TransformationMatrix::unit(), c, self.cx);
    }

    /// The tile at `s` px, its bounds on device pixels round the centre's
    /// pixel; the matrix (about that centre, in device pixels) turns and
    /// scales it and moves it the rest of the way, so it lands at any
    /// fraction of a pixel.
    fn sprite_at(&mut self, path: SharedString, s: f32, at: Place, c: Hsla) {
        let k = self.s;
        let (cx, cy) = (self.x + at.cx, self.y + at.cy);
        let (sx, sy) = (self.snap(cx - s / 2.), self.snap(cy - s / 2.));
        let b = Bounds::new(point(px(sx), px(sy)), size(px(s), px(s)));
        let centre = point(ScaledPixels((sx + s / 2.) * k), ScaledPixels((sy + s / 2.) * k));
        let rest = point(ScaledPixels((cx - sx - s / 2.) * k), ScaledPixels((cy - sy - s / 2.) * k));
        let m = TransformationMatrix::unit()
            .translate(point(centre.x + rest.x, centre.y + rest.y))
            .rotate(radians(at.rot))
            .scale(size(at.sc, at.sc))
            .translate(point(ScaledPixels(-centre.x.0), ScaledPixels(-centre.y.0)));
        probe_sprite(self.window, b, c);
        let _ = self.window.paint_svg(b, path, None, m, c, self.cx);
    }

    fn scale(&self) -> f32 {
        self.s
    }
}

/// A drawn primitive (tests: what a form draws).
#[cfg(test)]
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Prim {
    Quad(f32, f32, f32, f32, Hsla),
    Sprite(SharedString, f32, f32, f32, Hsla),
    /// A sprite at a place ([`Pen::sprite_at`]): its path, its square.
    At(SharedString, f32, Place, Hsla),
}

#[cfg(test)]
impl Prim {
    pub(crate) fn color(&self) -> Hsla {
        match self {
            Prim::Quad(.., c) | Prim::Sprite(.., c) | Prim::At(.., c) => *c,
        }
    }
}

/// A pen that keeps what it is given (tests: what a form draws).
#[cfg(test)]
pub(crate) struct Recorder {
    pub(crate) prims: Vec<Prim>,
    pub(crate) s: f32,
}

#[cfg(test)]
impl Recorder {
    pub(crate) fn new(s: f32) -> Recorder {
        Recorder { prims: Vec::new(), s }
    }
}

#[cfg(test)]
impl Pen for Recorder {
    fn quad(&mut self, x: f32, y: f32, w: f32, h: f32, c: Hsla) {
        self.prims.push(Prim::Quad(x, y, w, h, c));
    }

    fn sprite(&mut self, path: SharedString, x: f32, y: f32, s: f32, c: Hsla) {
        self.prims.push(Prim::Sprite(path, x, y, s, c));
    }

    fn sprite_at(&mut self, path: SharedString, s: f32, at: Place, c: Hsla) {
        self.prims.push(Prim::At(path, s, at, c));
    }

    fn scale(&self) -> f32 {
        self.s
    }
}

/// A pen that only counts what would show (off the ground): whether a
/// frame of a change draws anything.
pub(crate) struct Probe {
    ground: Hsla,
    pub(crate) lit: usize,
}

impl Probe {
    pub(crate) fn new(ground: Hsla) -> Probe {
        Probe { ground, lit: 0 }
    }

    /// Seen: off the ground and not see-through (round 2 draws with
    /// alpha; the pen's floor is 1.2 %).
    fn see(&mut self, c: Hsla) {
        if c.a >= 0.012 && !near(Hsla { a: 1., ..c }, self.ground) {
            self.lit += 1;
        }
    }
}

/// Two colours a hair apart (under 1 % on every channel).
pub(crate) fn near(a: Hsla, b: Hsla) -> bool {
    let (a, b) = (Rgba::from(a), Rgba::from(b));
    [(a.r, b.r), (a.g, b.g), (a.b, b.b), (a.a, b.a)].iter().all(|(x, y)| (x - y).abs() < 0.01)
}

impl Pen for Probe {
    fn quad(&mut self, _: f32, _: f32, w: f32, h: f32, c: Hsla) {
        if w > 0. && h > 0. {
            self.see(c);
        }
    }

    fn sprite(&mut self, _: SharedString, _: f32, _: f32, _: f32, c: Hsla) {
        self.see(c);
    }

    fn sprite_at(&mut self, _: SharedString, _: f32, at: Place, c: Hsla) {
        if at.sc > 0. {
            self.see(c);
        }
    }

    fn scale(&self) -> f32 {
        1.
    }
}

// ── a family ──────────────────────────────────────────────────────────

/// A spinner family: its forms (NOTES "Port spec v2"). Each draws every
/// form as a pure function of its state and its indicator's own clock
/// ([`Family::draw`]); the clock, the surfaces' glow and every change are
/// the shared choreography's ([`crate::forms`]).
pub(crate) trait Family: Sync {
    fn style(&self) -> SpinnerStyle;

    /// `pat`'s form at `at` (its clock's τ; none: its still) in the `n` px
    /// box, through the choreography's pen.
    fn draw(&self, fx: &mut crate::forms::Fx<'_>, pat: Pat, at: &crate::forms::At, ink: Ink);

    /// A 16 px mark's frame (failed, cancelled, denied, limit) in `c`.
    fn frame16(&self, pen: &mut dyn Pen, c: Hsla);

    /// Its choice's preview in Settings, at rest: its running still,
    /// whose structural stroke is drawn whole (it reads on the choice's
    /// ground at `theme::MARK`, as painted: Shady #128 P2).
    fn preview(&self, fx: &mut crate::forms::Fx<'_>, ink: Ink) {
        self.draw(fx, Pat::Run, &crate::forms::At::still(crate::forms::Clock::LOCKSTEP), ink);
    }
}

// ── shared drawing ────────────────────────────────────────────────────

/// An outcome's mark drawn to `p` (0..1 of its strokes) in `c`: at 16 px
/// its sprite cut ([`crate::glyph::life_mark`]), at 10 px the rail's
/// glyph's ([`crate::glyph::mark10`]).
pub(crate) fn mark(pen: &mut dyn Pen, n: f32, o: Outcome, p: f32, c: Hsla) {
    if n >= LIFE {
        if let Some(path) = crate::glyph::life_mark(o, p) {
            pen.sprite(path, 0., 0., LIFE, c);
        }
    } else {
        crate::glyph::mark10(pen, o, p, c);
    }
}

/// A mark at rest: at 16 px in its frame (the family's), then the mark.
pub(crate) fn mark_still(pen: &mut dyn Pen, n: f32, o: Outcome, tones: Tones, ground: Hsla) {
    let c = tones.of(o, 0.);
    if n >= LIFE
        && let Some(l) = o.frame()
    {
        family().frame16(pen, mix(ground, c, l));
    }
    mark(pen, n, o, 1., c);
}

/// `pat`'s form in `fam` at `tick` of the grid (`None`: its still) in the
/// `n` px box, on the grid's own clock (lockstep).
pub(crate) fn pose_of(fam: &dyn Family, pen: &mut dyn Pen, n: f32, pat: Pat, tick: Option<u32>, ink: Ink) {
    let clock = crate::forms::Clock::LOCKSTEP;
    let t = tick.map(|t| clock.tau(f64::from(t) * crate::forms::TICK_MS));
    fam.draw(&mut crate::forms::Fx::new(pen, n, 1.), pat, &crate::forms::At::of(clock, t, None), ink);
}

/// `style`'s preview (Settings' choices, [`Family::preview`]) in the `n`
/// px box.
pub(crate) fn preview_pose(style: SpinnerStyle, pen: &mut dyn Pen, n: f32, ink: Ink) {
    style.family().preview(&mut crate::forms::Fx::new(pen, n, 1.), ink);
}

/// A state at rest: a form's still, or a mark.
pub(crate) fn still(pen: &mut dyn Pen, n: f32, s: Show, ink: Ink, tones: Tones) {
    match s {
        Show::Pat(p) => pose_of(family(), pen, n, p, None, ink),
        Show::Mark(o) => mark_still(pen, n, o, tones, ink.ground),
    }
}

/// The nearest whole number, a half up (the mock's `Math.round`; not
/// `(v + 0.5).floor()`, which rounds 0.49999999999999994 up).
pub(crate) fn round(v: f64) -> f64 {
    let f = v.floor();
    if v - f >= 0.5 { f + 1. } else { f }
}

/// `e` at `x`, clamped to 0..1 first (the mock's `bez` reads 0 below and
/// 1 above).
pub(crate) fn ease_at(e: &gpui_kit::base::motion::Easing, x: f64) -> f64 {
    if x <= 0. {
        0.
    } else if x >= 1. {
        1.
    } else {
        e.sample(x as f32) as f64
    }
}

// ── the beat layer's part ─────────────────────────────────────────────

// ── elements (the app's frame) ────────────────────────────────────────

/// The `n` px box a family paints in, selected `spin-{style}-{what}`.
fn boxed(n: f32, sel: impl FnOnce() -> String + 'static) -> Div {
    div().relative().flex_none().size(px(n)).debug_selector(sel)
}

/// `style`'s preview ([`preview_pose`]), as an element (Settings'
/// choices: a still, so the page asks for no frames), mixed on the ground it is
/// painted on: the text colour it inherits, which its choice sets to its
/// fill at rest, hovered and pressed (Shady #121 P2), read at paint.
pub(crate) fn preview_el(style: SpinnerStyle, n: f32, mark: Hsla) -> Div {
    boxed(n, move || format!("spin-{}-preview", style.key())).child(
        canvas(
            |_, _, _| {},
            move |b, _, window, cx| {
                // A read of the colour (`style_tests` keeps `.text_style()`,
                // the setter, to `fonts`).
                let ink = Ink { mark, ground: Window::text_style(window).color };
                preview_pose(style, &mut WindowPen::new(window, cx, b.origin), n, ink)
            },
        )
        .absolute()
        .inset_0(),
    )
}

/// A state at rest as an element (a 16 px mark in its frame).
pub(crate) fn still_el(n: f32, s: Show, ink: Ink, tones: Tones) -> Div {
    let key = style().key();
    boxed(n, move || format!("spin-{key}-{s:?}")).child(
        canvas(|_, _, _| {}, move |b, _, window, cx| still(&mut WindowPen::new(window, cx, b.origin), n, s, ink, tones))
            .absolute()
            .inset_0(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    // gpui_kit's glob brings its own `test`; the builtin one here.
    use std::prelude::v1::test;

    /// The setting: Phosphor unless the run or the file says otherwise (a
    /// saved `lock` stays Lock); a name it does not know is said and passed
    /// over, to the default.
    #[test]
    fn the_style_is_phosphor_unless_chosen() {
        assert_eq!(SpinnerStyle::default(), SpinnerStyle::Phosphor);
        assert_eq!(SpinnerStyle::ALL[0], SpinnerStyle::default(), "the default first");
        assert_eq!(SpinnerStyle::resolve(None, None), (SpinnerStyle::Phosphor, vec![]), "nothing saved");
        assert_eq!(SpinnerStyle::resolve(None, Some("lock")), (SpinnerStyle::Lock, vec![]), "a saved lock stays Lock");
        assert_eq!(SpinnerStyle::resolve(Some("lock"), None).0, SpinnerStyle::Lock, "a run's lock");
        assert_eq!(SpinnerStyle::resolve(None, Some("phosphor")).0, SpinnerStyle::Phosphor);
        assert_eq!(SpinnerStyle::resolve(Some(" Lock "), Some("phosphor")).0, SpinnerStyle::Lock, "the run's wins");
        assert_eq!(SpinnerStyle::resolve(Some("trace"), Some("phosphor")).0, SpinnerStyle::Trace);
        assert_eq!(SpinnerStyle::resolve(None, Some("Shift")), (SpinnerStyle::Phosphor, vec![]), "retired: the default");
        assert_eq!(SpinnerStyle::resolve(None, Some("signal")), (SpinnerStyle::Phosphor, vec![]), "retired: the default");
        let (s, said) = SpinnerStyle::resolve(Some("comet"), Some("trace"));
        assert_eq!(s, SpinnerStyle::Trace, "a name it doesn't know: the file's");
        assert_eq!(said, vec![format!("{ENV} takes phosphor, lock, trace: comet")]);
        let (s, said) = SpinnerStyle::resolve(None, Some("comet"));
        assert_eq!((s, said.len()), (SpinnerStyle::Phosphor, 1));
        for s in SpinnerStyle::ALL {
            assert_eq!(SpinnerStyle::parse(s.key()), Some(s));
            assert_eq!(s.family().style(), s, "each style is its own family");
        }
        assert_eq!(style(), SpinnerStyle::Phosphor, "a thread starts on the default");
        set_style(SpinnerStyle::Lock);
        assert_eq!(family().style(), SpinnerStyle::Lock);
        set_style(SpinnerStyle::default());
    }

    /// What the next launch reads (`main.rs`: [`crate::theme::load_str`],
    /// then [`SpinnerStyle::resolve`]): no file, no key (a reset takes it
    /// out), `null` and `""` are unset, the default, and so is a retired
    /// `shift` or `signal`; a saved `lock`, written while Lock was the
    /// default, stays Lock.
    #[test]
    fn an_unset_spinner_launches_phosphor_and_a_saved_lock_stays() {
        let home = crate::theme::test_home::own("spinner-default");
        let path = &home.0;
        let launch = || SpinnerStyle::resolve(None, crate::theme::load_str(path, SETTING).as_deref()).0;
        assert_eq!(launch(), SpinnerStyle::Phosphor, "no file");
        std::fs::create_dir_all(path.parent().expect("its folder")).expect("its folder made");
        for (file, want) in [
            ("{}", SpinnerStyle::Phosphor),
            (r#"{"spinner": null}"#, SpinnerStyle::Phosphor),
            (r#"{"spinner": ""}"#, SpinnerStyle::Phosphor),
            (r#"{"spinner": "shift"}"#, SpinnerStyle::Phosphor),
            (r#"{"spinner": "signal"}"#, SpinnerStyle::Phosphor),
            (r#"{"spinner": "lock"}"#, SpinnerStyle::Lock),
            (r#"{"spinner": "phosphor"}"#, SpinnerStyle::Phosphor),
            (r#"{"spinner": "trace"}"#, SpinnerStyle::Trace),
        ] {
            std::fs::write(path, file).expect("written");
            assert_eq!(launch(), want, "{file}");
        }
    }

    /// The grid: a quarter beat, four to a beat, so the beat and the shared
    /// second stay on it.
    #[test]
    fn the_grid_is_the_quarter_beat() {
        assert_eq!(TICK, Duration::from_micros(31_250));
        assert_eq!(TICK * PER_BEAT, BEAT);
        assert_eq!(TICK * 32, Duration::from_secs(1));
    }
}
