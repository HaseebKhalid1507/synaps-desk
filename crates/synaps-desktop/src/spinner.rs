//! The spinner style (spinners/NOTES.md): every animated state indicator
//! in the app, at both sizes, is drawn by one family, chosen like the
//! accent. This module is the one seam: the sites (the rail, the tabs, the
//! chips, the cards, the blocks, the agent rail, the composer's cell, the
//! top bar, the NEEDS YOU stub, the palette) reach it through
//! [`crate::glyph`] and [`crate::motion`] and never name a family, so a
//! style swap touches no site.
//!
//! A family ([`Family`]) draws with opaque quads on device pixels and
//! pre-cut sprites ([`Pen`]), never a GPUI path (a path costs a
//! full-window MSAA pass on every frame it is on). It says which pose each
//! state shows at each tick of the shared quarter-beat grid ([`TICK`]),
//! phase-locked app-wide, and when that pose next changes: the beat layer
//! wakes only then, and paints the pose with no app frame. Reduced, Off,
//! low power and history: each state's still pose, no tick at all.
//!
//! **Adding a family** (Trace, Shift, Signal): a file with a unit struct
//! implementing [`Family`], one variant in [`SpinnerStyle`] and its arm in
//! [`SpinnerStyle::key`] and [`SpinnerStyle::family`]. Nothing else moves:
//! the grid, the layer, the shared changes and the sites are the family's
//! callers, not the other way round.

use std::cell::Cell;
use std::time::Duration;

use gpui_kit::*;

use crate::motion::{BASE, BEAT, GLOW, Level, QUICK, ease, mix};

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
    /// A reticle: four corner brackets ratchet a quarter turn round a pip,
    /// pinching in, then hold ([`crate::lock`]).
    #[default]
    Lock,
    /// The lattice, evolved: a diagonal front of light crosses the 3×3
    /// grid and decays behind it ([`crate::lattice`]).
    Phosphor,
    /// A comet runs the edge of the idle square, stretching round the
    /// corners and closing up ([`crate::trace`]).
    Trace,
    /// One solid block walks the four quarters of its box, its leading
    /// edge reaching, the trailing edge following ([`crate::shift`]).
    Shift,
    /// A level meter: a wave runs through capped bars ([`crate::signal`]).
    Signal,
}

/// The settings file's key (`settings.json`).
pub(crate) const SETTING: &str = "spinner";
/// A run's override (benches, evidence): `SYNAPS_DESK_SPINNER=phosphor`.
pub(crate) const ENV: &str = "SYNAPS_DESK_SPINNER";

impl SpinnerStyle {
    /// The mock's order: the default first, then the page's.
    pub(crate) const ALL: [SpinnerStyle; 5] =
        [SpinnerStyle::Lock, SpinnerStyle::Phosphor, SpinnerStyle::Trace, SpinnerStyle::Shift, SpinnerStyle::Signal];

    pub(crate) fn key(self) -> &'static str {
        match self {
            SpinnerStyle::Lock => "lock",
            SpinnerStyle::Phosphor => "phosphor",
            SpinnerStyle::Trace => "trace",
            SpinnerStyle::Shift => "shift",
            SpinnerStyle::Signal => "signal",
        }
    }

    pub(crate) fn parse(s: &str) -> Option<SpinnerStyle> {
        SpinnerStyle::ALL.into_iter().find(|f| f.key().eq_ignore_ascii_case(s.trim()))
    }

    pub(crate) fn family(self) -> &'static dyn Family {
        match self {
            SpinnerStyle::Lock => &crate::lock::Lock,
            SpinnerStyle::Phosphor => &crate::lattice::Phosphor,
            SpinnerStyle::Trace => &crate::trace::Trace,
            SpinnerStyle::Shift => &crate::shift::Shift,
            SpinnerStyle::Signal => &crate::signal::Signal,
        }
    }

    /// [`ENV`] for a run, else the saved choice, else Lock. A name it does
    /// not know is said (and the next source taken).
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
    static STYLE: Cell<SpinnerStyle> = const { Cell::new(SpinnerStyle::Lock) };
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
    #[cfg(test)]
    if let Some(f) = SPY.with(std::cell::Cell::get) {
        return f;
    }
    style().family()
}

#[cfg(test)]
thread_local! {
    /// Tests: a family in the style's place ([`family`]).
    pub(crate) static SPY: std::cell::Cell<Option<&'static dyn Family>> = const { std::cell::Cell::new(None) };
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

    /// It moves on the grid (the beat layer paints it) in a round 1 family.
    pub(crate) fn ambient(self) -> bool {
        matches!(self, Pat::Run | Pat::Think | Pat::Workers | Pat::Stream | Pat::Reconnect)
    }

    /// Round 1's form for it: thinking and workers were running.
    pub(crate) fn legacy(self) -> Pat {
        match self {
            Pat::Think | Pat::Workers => Pat::Run,
            p => p,
        }
    }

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

impl Show {
    /// Running or streaming: work going on.
    pub(crate) fn live(self) -> bool {
        matches!(self, Show::Pat(Pat::Run | Pat::Think | Pat::Workers | Pat::Stream))
    }
}

/// A form's colours: its mark over its ground (a dimmed level is
/// `mix(ground, mark, level)`, opaque).
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Ink {
    pub(crate) mark: Hsla,
    pub(crate) ground: Hsla,
}

impl Ink {
    /// `level` (0..1) of the mark over the ground.
    pub(crate) fn at(self, level: f32) -> Hsla {
        mix(self.ground, self.mark, level)
    }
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
    /// A dot: its origin and its size each on device pixels (every dot one
    /// solid square, at 1.25× or 1.5× too).
    fn dot(&mut self, x: f32, y: f32, s: f32, c: Hsla);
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
    /// `f` drawn clipped to the rect (`x`, `y`, `w`, `h`) of the box (Shift's
    /// stamp wiping its mark across).
    fn clip(&mut self, x: f32, y: f32, w: f32, h: f32, f: &mut dyn FnMut(&mut dyn Pen));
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

    fn dot(&mut self, x: f32, y: f32, s: f32, c: Hsla) {
        let d = self.snap(s).max(1. / self.s);
        let (x0, y0) = (self.snap(self.x + x), self.snap(self.y + y));
        self.window.paint_quad(fill(Bounds::new(point(px(x0), px(y0)), size(px(d), px(d))), c));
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

    fn clip(&mut self, x: f32, y: f32, w: f32, h: f32, f: &mut dyn FnMut(&mut dyn Pen)) {
        let (x0, y0) = (self.snap(self.x + x), self.snap(self.y + y));
        let (x1, y1) = (self.snap(self.x + x + w).max(x0), self.snap(self.y + y + h).max(y0));
        let bounds = Bounds::new(point(px(x0), px(y0)), size(px(x1 - x0), px(y1 - y0)));
        let (cx, ox, oy, s) = (self.cx, self.x, self.y, self.s);
        self.window.with_content_mask(Some(ContentMask { bounds }), |window| f(&mut WindowPen { window, cx, x: ox, y: oy, s }));
    }
}

/// A drawn primitive: what a pose draws (tests, and a [`Lap`]'s poses).
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Prim {
    Quad(f32, f32, f32, f32, Hsla),
    Sprite(SharedString, f32, f32, f32, Hsla),
    /// A sprite at a place ([`Pen::sprite_at`]): its path, its square.
    At(SharedString, f32, Place, Hsla),
    /// What follows, to [`Prim::Unclip`], clipped to this rect.
    Clip(f32, f32, f32, f32),
    Unclip,
}

#[cfg(test)]
impl Prim {
    pub(crate) fn color(&self) -> Hsla {
        match self {
            Prim::Quad(.., c) | Prim::Sprite(.., c) | Prim::At(.., c) => *c,
            Prim::Clip(..) | Prim::Unclip => Hsla::default(),
        }
    }
}

/// A pen that keeps what it is given (tests: what a pose draws; a
/// [`Lap`]'s poses).
pub(crate) struct Recorder {
    pub(crate) prims: Vec<Prim>,
    pub(crate) s: f32,
}

impl Recorder {
    pub(crate) fn new(s: f32) -> Recorder {
        Recorder { prims: Vec::new(), s }
    }
}

impl Pen for Recorder {
    fn quad(&mut self, x: f32, y: f32, w: f32, h: f32, c: Hsla) {
        self.prims.push(Prim::Quad(x, y, w, h, c));
    }

    fn dot(&mut self, x: f32, y: f32, s: f32, c: Hsla) {
        self.prims.push(Prim::Quad(x, y, s, s, c));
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

    fn clip(&mut self, x: f32, y: f32, w: f32, h: f32, f: &mut dyn FnMut(&mut dyn Pen)) {
        self.prims.push(Prim::Clip(x, y, w, h));
        f(self);
        self.prims.push(Prim::Unclip);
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

    fn dot(&mut self, _: f32, _: f32, s: f32, c: Hsla) {
        if s > 0. {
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

    /// What an empty clip holds never shows.
    fn clip(&mut self, _: f32, _: f32, w: f32, h: f32, f: &mut dyn FnMut(&mut dyn Pen)) {
        if w > 0. && h > 0. {
            f(self);
        }
    }
}

/// A pen drawing `k` (0..1) of everything toward the ground: one side of
/// a cross-fade (an opacity, as it would paint on the opaque ground).
pub(crate) struct Faded<'a> {
    pub(crate) pen: &'a mut dyn Pen,
    pub(crate) ground: Hsla,
    pub(crate) k: f32,
}

impl Pen for Faded<'_> {
    fn quad(&mut self, x: f32, y: f32, w: f32, h: f32, c: Hsla) {
        if self.k > 0.004 {
            self.pen.quad(x, y, w, h, mix(self.ground, c, self.k));
        }
    }

    fn dot(&mut self, x: f32, y: f32, s: f32, c: Hsla) {
        if self.k > 0.004 {
            self.pen.dot(x, y, s, mix(self.ground, c, self.k));
        }
    }

    fn sprite(&mut self, path: SharedString, x: f32, y: f32, s: f32, c: Hsla) {
        if self.k > 0.004 {
            self.pen.sprite(path, x, y, s, mix(self.ground, c, self.k));
        }
    }

    fn sprite_at(&mut self, path: SharedString, s: f32, at: Place, c: Hsla) {
        if self.k > 0.004 {
            self.pen.sprite_at(path, s, at, Hsla { a: c.a * self.k, ..c });
        }
    }

    fn scale(&self) -> f32 {
        self.pen.scale()
    }

    fn clip(&mut self, x: f32, y: f32, w: f32, h: f32, f: &mut dyn FnMut(&mut dyn Pen)) {
        let (ground, k) = (self.ground, self.k);
        self.pen.clip(x, y, w, h, &mut |pen| f(&mut Faded { pen, ground, k }));
    }
}

// ── a family ──────────────────────────────────────────────────────────

/// What moves a change on: the display (spatial motion), or the 30 Hz
/// tick (only a colour cooling is left).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Moving {
    Frame,
    Decay,
}

/// A change of an indicator's state, as a family draws it: from what to
/// what, in which colours, and the ticks each pattern showed (`None`: its
/// still pose).
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Change {
    pub(crate) from: Show,
    pub(crate) to: Show,
    /// The old state's mark colour and the new one's.
    pub(crate) old: Hsla,
    pub(crate) new: Hsla,
    pub(crate) ground: Hsla,
    pub(crate) tones: Tones,
    pub(crate) old_tick: Option<u32>,
    pub(crate) new_tick: Option<u32>,
}

impl Change {
    /// As a round 1 family reads it: thinking and workers, at either end,
    /// are running (they have no form of their own there: [`Pat::legacy`];
    /// Shady #127 P2-2). A change is round 1's alone: a round 2 family
    /// draws its changes through [`crate::forms`], with every state.
    pub(crate) fn legacy(self) -> Change {
        let read = |s: Show| match s {
            Show::Pat(p) => Show::Pat(p.legacy()),
            mark => mark,
        };
        Change { from: read(self.from), to: read(self.to), ..self }
    }

    pub(crate) fn old_ink(&self) -> Ink {
        Ink { mark: self.old, ground: self.ground }
    }

    pub(crate) fn new_ink(&self) -> Ink {
        Ink { mark: self.new, ground: self.ground }
    }
}

/// A spinner family: its forms, its timing and its own changes.
///
/// Two shapes while round 2 lands (NOTES "Port spec v2" §9): a round 2
/// family ([`Family::v2`]) draws each form as a pure function of its
/// state and its own clock ([`Family::draw`]) and leaves its changes to
/// the shared choreography ([`crate::forms`]); a round 1 family says its
/// poses on the shared grid ([`Family::key`] … [`Family::change`]).
pub(crate) trait Family: Sync {
    fn style(&self) -> SpinnerStyle;

    /// Round 2: forms on each indicator's own clock.
    fn v2(&self) -> bool {
        false
    }

    /// Round 2: `pat`'s form at `at` (its clock's τ; none: its still) in
    /// the `n` px box, through the choreography's pen.
    fn draw(&self, _fx: &mut crate::forms::Fx<'_>, _pat: Pat, _at: &crate::forms::At, _ink: Ink) {}

    /// Which pose `pat` shows at `tick` (`None`: its still pose): equal
    /// keys draw alike.
    fn key(&self, _pat: Pat, _tick: Option<u32>) -> u32 {
        0
    }

    /// The tick after `tick` on which `pat`'s pose next changes (`None`:
    /// it holds): the one timer goes there.
    fn next_change(&self, _pat: Pat, _tick: u32) -> Option<u32> {
        None
    }

    /// `pat`'s pose at `tick` (`None`: its still) in the `n` px box.
    fn pose(&self, _pen: &mut dyn Pen, _n: f32, _pat: Pat, _tick: Option<u32>, _ink: Ink) {}

    /// Needs you: `ping` (0..1 of its one-shot over `sig`, linear; `None`:
    /// done), and its centre's breath (0: lit … 1: at 40 %).
    fn needs(&self, _pen: &mut dyn Pen, _n: f32, _ping: Option<f32>, _breath: f32, _ink: Ink) {}

    /// A 16 px mark's frame (failed, cancelled, denied, limit) in `c`.
    fn frame16(&self, pen: &mut dyn Pen, c: Hsla);

    /// How long its own drawing of a change runs; `None`: not its own
    /// (the shared settle or cross-fade draws it).
    fn owns(&self, _ch: &Change) -> Option<Duration> {
        None
    }

    /// Draws its own change `t` in (`t` < [`Family::owns`]).
    fn change(&self, _pen: &mut dyn Pen, _n: f32, _ch: &Change, _t: Duration) -> Moving {
        Moving::Frame
    }
}

// ── shared drawing ────────────────────────────────────────────────────

#[cfg(test)]
thread_local! {
    /// While a test listens: where each [`shot`] asked of a change starts
    /// and ends (where its drawing may turn on or off).
    pub(crate) static SEAMS: std::cell::RefCell<Option<Vec<Duration>>> = const { std::cell::RefCell::new(None) };
}

/// `ease` at `(t - delay) / dur`, clamped: 0 before, 1 after.
pub(crate) fn shot(t: Duration, delay: Duration, dur: Duration, e: &gpui_kit::base::motion::Easing) -> f32 {
    #[cfg(test)]
    SEAMS.with(|s| {
        if let Some(v) = s.borrow_mut().as_mut() {
            v.extend([delay, delay + dur]);
        }
    });
    if t <= delay {
        return 0.;
    }
    if dur.is_zero() {
        return 1.;
    }
    e.sample(((t - delay).as_secs_f32() / dur.as_secs_f32()).clamp(0., 1.))
}

pub(crate) const fn ms(n: u64) -> Duration {
    Duration::from_millis(n)
}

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
/// `n` px box: a round 2 family's on the grid's own clock (lockstep), a
/// round 1 family's pose.
pub(crate) fn pose_of(fam: &dyn Family, pen: &mut dyn Pen, n: f32, pat: Pat, tick: Option<u32>, ink: Ink) {
    if !fam.v2() {
        return fam.pose(pen, n, pat, tick, ink);
    }
    let clock = crate::forms::Clock::LOCKSTEP;
    let t = tick.map(|t| clock.tau(f64::from(t) * crate::forms::TICK_MS));
    fam.draw(&mut crate::forms::Fx::new(pen, n, 1.), pat, &crate::forms::At::of(clock, t, None), ink);
}

/// A state at rest: a pattern's still pose (its pose at `tick`), or a mark.
pub(crate) fn still(pen: &mut dyn Pen, n: f32, s: Show, tick: Option<u32>, ink: Ink, tones: Tones) {
    match s {
        Show::Pat(p) if family().v2() => pose_of(family(), pen, n, p, None, ink),
        Show::Pat(Pat::Needs) => family().needs(pen, n, None, 0., ink),
        Show::Pat(p) => family().pose(pen, n, p, tick.filter(|_| p.ambient()), ink),
        Show::Mark(o) => mark_still(pen, n, o, tones, ink.ground),
    }
}

/// The settle every family shares once its own form is out of the way:
/// the frame comes up over `quick` (`frame`: on its ground; none: the
/// family draws its own), the mark writes on over `base` from `lead`
/// (linear), and a done tick lands lit `ok` and cools to its rest from
/// `lead` + 400 ms over `glow`.
pub(crate) fn settle(pen: &mut dyn Pen, n: f32, o: Outcome, t: Duration, lead: Duration, frame: Option<Hsla>, tones: Tones) {
    let hot = if o == Outcome::Done { 1. - shot(t, lead + ms(400), GLOW, &ease::OUT) } else { 0. };
    let c = tones.of(o, hot);
    // Nothing at 0.4 % or less (as the mock's ring): a frame quad in the
    // ground's colour would show on a hovered row.
    if let Some(ground) = frame
        && n >= LIFE
        && let Some(l) = o.frame().map(|l| l * shot(t, lead, QUICK, &ease::OUT)).filter(|l| *l > 0.004)
    {
        family().frame16(pen, mix(ground, c, l));
    }
    mark(pen, n, o, shot(t, lead, BASE, &ease::LINEAR), c);
}

/// How long a settle onto `o` from `lead` runs: its write-on, and a done
/// tick's cooling (none where it rests in its lit colour, as on a chip).
pub(crate) fn settle_len(o: Outcome, lead: Duration, tones: Tones) -> Duration {
    if o == Outcome::Done && !near(tones.ok, tones.rest) { lead + ms(400) + GLOW } else { lead + BASE }
}

/// What a settle from `lead` still moves: its strokes (the display), or
/// only a done tick cooling (the 30 Hz tick).
pub(crate) fn settle_moving(t: Duration, lead: Duration) -> Moving {
    if t >= lead + BASE { Moving::Decay } else { Moving::Frame }
}

/// The mock's painter at 1× (`G.q`, `G.frame`), for the families drawn in
/// whole px (Trace, Shift, Signal): a quad's edges rounded to the px (it
/// is at least 1), `level` of its colour over the ground, nothing at
/// 0.4 % or less (nor where it has no size).
pub(crate) struct Px<'a> {
    pub(crate) pen: &'a mut dyn Pen,
    pub(crate) ink: Ink,
}

impl Px<'_> {
    /// `level` of the mark.
    pub(crate) fn q(&mut self, x: f32, y: f32, w: f32, h: f32, level: f32) {
        self.qc(x, y, w, h, level, self.ink.mark);
    }

    /// `level` of `c`.
    pub(crate) fn qc(&mut self, x: f32, y: f32, w: f32, h: f32, level: f32, c: Hsla) {
        if level <= 0.004 || w <= 0. || h <= 0. {
            return;
        }
        let (x0, y0) = (round(x as f64) as f32, round(y as f64) as f32);
        let r = |v: f32| round(v as f64) as f32;
        self.pen.quad(x0, y0, (r(x + w) - x0).max(1.), (r(y + h) - y0).max(1.), mix(self.ink.ground, c, level));
    }

    /// A `t` px frame round (`x`, `y`, `w`, `h`): four quads.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn frame(&mut self, x: f32, y: f32, w: f32, h: f32, t: f32, level: f32, c: Hsla) {
        if level <= 0.004 {
            return;
        }
        self.qc(x, y, w, t, level, c);
        self.qc(x, y + h - t, w, t, level, c);
        self.qc(x, y + t, t, h - 2. * t, level, c);
        self.qc(x + w - t, y + t, t, h - 2. * t, level, c);
    }
}

/// The nearest whole number, a half up (the mock's `Math.round`; not
/// `(v + 0.5).floor()`, which rounds 0.49999999999999994 up).
pub(crate) fn round(v: f64) -> f64 {
    let f = v.floor();
    if v - f >= 0.5 { f + 1. } else { f }
}

/// A tick's time on the grid, in ms (what the mock's clock reads).
pub(crate) fn tick_ms(tick: u32) -> f64 {
    tick as f64 * TICK.as_secs_f64() * 1e3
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

/// A looping form's poses on the grid, read once from its family: for
/// each tick of its lap, which pose it shows (an id: equal ids draw alike,
/// at both sizes) and how many ticks until that changes (`0`: never).
pub(crate) struct Lap {
    id: Vec<u32>,
    next: Vec<u32>,
}

impl Lap {
    /// `pat`'s `len`-tick lap in `fam`, at 16 and 10 px.
    pub(crate) fn of(fam: &dyn Family, pat: Pat, len: u32) -> Lap {
        let ink = Ink { mark: hsla(0., 0., 1., 1.), ground: hsla(0., 0., 0., 1.) };
        let poses: Vec<[Vec<Prim>; 2]> = (0..len)
            .map(|t| {
                [LIFE, 10.].map(|n| {
                    let mut r = Recorder::new(1.);
                    fam.pose(&mut r, n, pat, Some(t), ink);
                    r.prims
                })
            })
            .collect();
        let len = len as usize;
        let mut id = vec![0; len];
        for t in 1..len {
            id[t] = id[t - 1] + u32::from(poses[t] != poses[t - 1]);
        }
        // The lap's last pose is its first again: one pose across the seam.
        if len > 1 && poses[len - 1] == poses[0] {
            let last = id[len - 1];
            id.iter_mut().filter(|x| **x == last).for_each(|x| *x = 0);
        }
        let next = (0..len).map(|t| (1..=len).find(|d| poses[(t + d) % len] != poses[t]).map_or(0, |d| d as u32)).collect();
        Lap { id, next }
    }

    pub(crate) fn key(&self, tick: u32) -> u32 {
        self.id[tick as usize % self.id.len()]
    }

    pub(crate) fn next_change(&self, tick: u32) -> Option<u32> {
        let d = self.next[tick as usize % self.next.len()];
        (d > 0).then(|| tick + d)
    }
}

/// The shared settle's lead (a change onto a mark no family draws itself).
const SETTLE_LEAD: Duration = ms(40);

/// A change `t` in at `level`: drawn on `pen`, and what moves it on;
/// `None`: it is over (draw the new state at rest). At Full a family
/// draws its own changes (`own`: the switch, [`crate::motion::Motion::turn_on_change`]);
/// the rest settle onto a mark (the old form going out over `quick`) or
/// cross-fade over `quick`. Reduced: every change is the `quick`
/// cross-fade. Off: none. Thinking and workers are read as running, at
/// both ends ([`Change::legacy`]), here and in [`kind`] and [`owns`].
pub(crate) fn change(pen: &mut dyn Pen, n: f32, ch: &Change, t: Duration, level: Level, own: bool) -> Option<Moving> {
    let ch = &ch.legacy();
    if ch.from == ch.to {
        return None;
    }
    let fam = family();
    match level {
        Level::Off => None,
        Level::Reduced => cross_fade(pen, n, ch, t),
        Level::Full => {
            if own && let Some(len) = fam.owns(ch) {
                return (t < len).then(|| fam.change(pen, n, ch, t));
            }
            let Show::Mark(o) = ch.to else { return cross_fade(pen, n, ch, t) };
            if t >= settle_len(o, SETTLE_LEAD, ch.tones) {
                return None;
            }
            let k = 1. - shot(t, Duration::ZERO, QUICK, &ease::OUT);
            still(&mut Faded { pen: &mut *pen, ground: ch.ground, k }, n, ch.from, ch.old_tick, ch.old_ink(), ch.tones);
            settle(pen, n, o, t, SETTLE_LEAD, Some(ch.ground), ch.tones);
            Some(settle_moving(t, SETTLE_LEAD))
        }
    }
}

/// The `quick` cross-fade: the old state to the ground as the new comes
/// from it, by colour.
fn cross_fade(pen: &mut dyn Pen, n: f32, ch: &Change, t: Duration) -> Option<Moving> {
    if t >= QUICK {
        return None;
    }
    let p = shot(t, Duration::ZERO, QUICK, &ease::INOUT);
    still(&mut Faded { pen: &mut *pen, ground: ch.ground, k: 1. - p }, n, ch.from, ch.old_tick, ch.old_ink(), ch.tones);
    still(&mut Faded { pen: &mut *pen, ground: ch.ground, k: p }, n, ch.to, ch.new_tick, ch.new_ink(), ch.tones);
    Some(Moving::Frame)
}

/// Which drawing a change gets at `level`: the family's `own`, the shared
/// `settle` onto a mark, or the `fade`.
pub(crate) fn kind(ch: &Change, level: Level, own: bool) -> &'static str {
    let ch = &ch.legacy();
    match level {
        Level::Full if own && family().owns(ch).is_some() => "own",
        Level::Full if matches!(ch.to, Show::Mark(_)) => "settle",
        _ => "fade",
    }
}

/// Whether the family in force draws `ch` itself, and for how long.
pub(crate) fn owns(ch: &Change) -> Option<Duration> {
    family().owns(&ch.legacy())
}

/// A change's length at `level` (0: none): how long it draws frames
/// (tests: [`change`] says when it is over).
#[cfg(test)]
pub(crate) fn change_len(ch: &Change, level: Level, own: bool) -> Duration {
    let ch = &ch.legacy();
    if ch.from == ch.to {
        return Duration::ZERO;
    }
    match level {
        Level::Off => Duration::ZERO,
        Level::Reduced => QUICK,
        Level::Full => match (own.then(|| family().owns(ch)).flatten(), ch.to) {
            (Some(len), _) => len,
            (None, Show::Mark(o)) => settle_len(o, SETTLE_LEAD, ch.tones),
            (None, Show::Pat(_)) => QUICK,
        },
    }
}

// ── the beat layer's part ─────────────────────────────────────────────

/// What the beat layer paints for a site at `tick`: `pat`'s whole pose
/// (the app's frame drew only the box), and the tick it next changes on.
pub(crate) fn layer(pen: &mut dyn Pen, n: f32, pat: Pat, tick: u32, ink: Ink) -> Option<u32> {
    let fam = family();
    fam.pose(pen, n, pat, Some(tick), ink);
    fam.next_change(pat, tick)
}

/// A breath's strength `step` beats in (0: lit … 1: at 40 %): 19 beats
/// a cycle, [`crate::motion::BREATHS`] of them, then lit.
pub(crate) fn breath_of(step: u32) -> f32 {
    let n = crate::motion::BREATH_BEATS;
    if step >= n * crate::motion::BREATHS {
        return 0.;
    }
    1. - ((2 * (step % n)) as f32 / n as f32 - 1.).abs()
}

// ── elements (the app's frame) ────────────────────────────────────────

/// The `n` px box a family paints in, selected `spin-{style}-{what}`.
fn boxed(n: f32, sel: impl FnOnce() -> String + 'static) -> Div {
    div().relative().flex_none().size(px(n)).debug_selector(sel)
}

/// `pat`'s pose at `tick` (`None`: its still) as an element.
pub(crate) fn pose_el(n: f32, pat: Pat, tick: Option<u32>, mark: Hsla, ground: Hsla) -> Div {
    let fam = family();
    let ink = Ink { mark, ground };
    boxed(n, move || format!("spin-{}-{pat:?}-{}", fam.style().key(), fam.key(pat, tick))).child(
        canvas(|_, _, _| {}, move |b, _, window, cx| pose_of(fam, &mut WindowPen::new(window, cx, b.origin), n, pat, tick, ink))
            .absolute()
            .inset_0(),
    )
}

/// `style`'s running form at rest, as an element (Settings' choices: a
/// still, so the page asks for no frames), mixed on the ground it is
/// painted on: the text colour it inherits, which its choice sets to its
/// fill at rest, hovered and pressed (Shady #121 P2), read at paint.
pub(crate) fn preview_el(style: SpinnerStyle, n: f32, mark: Hsla) -> Div {
    let fam = style.family();
    boxed(n, move || format!("spin-{}-preview", style.key())).child(
        canvas(
            |_, _, _| {},
            move |b, _, window, cx| {
                // A read of the colour (`style_tests` keeps `.text_style()`,
                // the setter, to `fonts`).
                let ink = Ink { mark, ground: Window::text_style(window).color };
                pose_of(fam, &mut WindowPen::new(window, cx, b.origin), n, Pat::Run, None, ink)
            },
        )
        .absolute()
        .inset_0(),
    )
}

/// Needs you as an element: its ping `ping` in (linear), its breath `step`
/// beats in (`None`: neither: still).
pub(crate) fn needs_el(n: f32, ping: Option<f32>, step: Option<u32>, mark: Hsla, ground: Hsla) -> Div {
    let fam = family();
    let ink = Ink { mark, ground };
    let breath = step.map_or(0., breath_of);
    let what = match (ping, step) {
        (Some(_), _) => "ping",
        (None, Some(_)) => "breath",
        _ => "0",
    };
    boxed(n, move || format!("spin-{}-Needs-{what}", fam.style().key())).child(
        canvas(|_, _, _| {}, move |b, _, window, cx| fam.needs(&mut WindowPen::new(window, cx, b.origin), n, ping, breath, ink))
            .absolute()
            .inset_0(),
    )
}

/// A state at rest as an element (a 16 px mark in its frame).
pub(crate) fn still_el(n: f32, s: Show, ink: Ink, tones: Tones) -> Div {
    let key = style().key();
    boxed(n, move || format!("spin-{key}-{s:?}")).child(
        canvas(|_, _, _| {}, move |b, _, window, cx| still(&mut WindowPen::new(window, cx, b.origin), n, s, None, ink, tones))
            .absolute()
            .inset_0(),
    )
}

/// A change `t` in as an element, and what moves it on (`None`: over),
/// selected `spin-{style}-{kind} {from} {to}` ([`kind`]) and `ink-1` (it
/// draws something: never a blank box) or `ink-0`.
pub(crate) fn change_el(n: f32, ch: Change, t: Duration, level: Level, own: bool) -> Option<(Div, Moving)> {
    let mut probe = Probe::new(ch.ground);
    let moving = change(&mut probe, n, &ch, t, level, own)?;
    let lit = probe.lit > 0;
    let (key, kind, read) = (style().key(), kind(&ch, level, own), ch.legacy());
    let el = boxed(n, move || format!("spin-{key}-{kind} {:?} {:?}", read.from, read.to))
        .child(
            canvas(
                |_, _, _| {},
                move |b, _, window, cx| {
                    let _ = change(&mut WindowPen::new(window, cx, b.origin), n, &ch, t, level, own);
                    #[cfg(test)]
                    log_change(n, ch, t, level, own);
                },
            )
            .absolute()
            .inset_0(),
        )
        .child(div().absolute().size_0().debug_selector(move || format!("ink-{}", u8::from(lit))));
    Some((el, moving))
}

#[cfg(test)]
thread_local! {
    /// Tests, when on (`Some`): each change an element painted
    /// ([`Painted`]).
    pub(crate) static CHANGES: std::cell::RefCell<Option<Vec<Painted>>> = const { std::cell::RefCell::new(None) };
}

/// Tests: a change an element painted: what it was handed, and what it
/// drew (on a recorder at 1x).
#[cfg(test)]
#[derive(Clone, Debug)]
pub(crate) struct Painted {
    pub(crate) n: f32,
    pub(crate) ch: Change,
    pub(crate) t: Duration,
    pub(crate) level: Level,
    pub(crate) own: bool,
    pub(crate) prims: Vec<Prim>,
    pub(crate) moving: Option<Moving>,
}

#[cfg(test)]
fn log_change(n: f32, ch: Change, t: Duration, level: Level, own: bool) {
    CHANGES.with(|l| {
        if let Some(l) = l.borrow_mut().as_mut() {
            let mut r = Recorder::new(1.);
            let moving = change(&mut r, n, &ch, t, level, own);
            l.push(Painted { n, ch, t, level, own, prims: r.prims, moving });
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    // gpui_kit's glob brings its own `test`; the builtin one here.
    use std::prelude::v1::test;

    /// The round 1 families (round 2's are `forms_tests`).
    const LEGACY: [SpinnerStyle; 4] = [SpinnerStyle::Phosphor, SpinnerStyle::Trace, SpinnerStyle::Shift, SpinnerStyle::Signal];

    fn ink() -> (Ink, Tones) {
        let (ground, mark) = (hsla(0.6, 0.2, 0.12, 1.), hsla(0.9, 0.8, 0.6, 1.));
        (
            Ink { mark, ground },
            Tones { ok: hsla(0.35, 0.7, 0.5, 1.), rest: hsla(0., 0., 0.5, 1.), err: hsla(0., 0.8, 0.5, 1.), tone: hsla(0., 0., 0.6, 1.) },
        )
    }

    /// Shady #127 P2-2: a round 1 family has no thinking or workers form
    /// (round 2's; they were running), at either end of a change: one from
    /// (or into) either is the change from (into) running, in every round 1
    /// family, at both sizes, at Full (its own and the shared) and Reduced,
    /// from several ticks: the same kind and length, every frame alike from
    /// the first; thinking or workers to running is no change; and whether
    /// the family draws it itself is asked as of running.
    #[test]
    fn a_round_1_change_reads_thinking_and_workers_as_running() {
        let (ink, tones) = ink();
        let marks = [Outcome::Done, Outcome::Failed, Outcome::Denied, Outcome::Cancelled, Outcome::Limit].map(Show::Mark);
        for s in [SpinnerStyle::Signal, SpinnerStyle::Shift, SpinnerStyle::Phosphor, SpinnerStyle::Trace] {
            set_style(s);
            for n in [10., LIFE] {
                for alias in [Pat::Think, Pat::Workers] {
                    for tick in [None, Some(3), Some(17), Some(41)] {
                        let ch = |from, to| Change {
                            from,
                            to,
                            old: ink.mark,
                            new: ink.mark,
                            ground: ink.ground,
                            tones,
                            old_tick: tick,
                            new_tick: tick.map(|t| t + 5),
                        };
                        let (a, r) = (Show::Pat(alias), Show::Pat(Pat::Run));
                        let mut pairs: Vec<(Change, Change)> = marks.iter().map(|&m| (ch(a, m), ch(r, m))).collect();
                        for p in [Pat::Queued, Pat::Needs, Pat::Stream, Pat::Reconnect].map(Show::Pat) {
                            pairs.push((ch(a, p), ch(r, p)));
                            pairs.push((ch(p, a), ch(p, r)));
                        }
                        for (x, y) in pairs {
                            assert_eq!(owns(&x), owns(&y), "{s:?} {n} {:?} to {:?}: its own, as running's", x.from, x.to);
                            for (level, own) in [(Level::Full, true), (Level::Full, false), (Level::Reduced, true)] {
                                let what = format!("{s:?} {n} {:?} to {:?} (tick {tick:?}) {level:?} own {own}", x.from, x.to);
                                assert_eq!(kind(&x, level, own), kind(&y, level, own), "{what}: its kind");
                                let len = change_len(&y, level, own);
                                assert_eq!(change_len(&x, level, own), len, "{what}: its length");
                                let mut t = Duration::ZERO;
                                while t <= len + ms(20) {
                                    let (mut p, mut q) = (Recorder::new(1.), Recorder::new(1.));
                                    let (mx, my) = (change(&mut p, n, &x, t, level, own), change(&mut q, n, &y, t, level, own));
                                    assert_eq!((mx, &p.prims), (my, &q.prims), "{what}: {t:?} in");
                                    t += ms(7);
                                }
                            }
                        }
                        for (from, to) in [(a, r), (r, a)] {
                            let c = ch(from, to);
                            let none = change(&mut Recorder::new(1.), n, &c, Duration::ZERO, Level::Full, true);
                            assert_eq!(
                                (none, change_len(&c, Level::Full, true)),
                                (None, Duration::ZERO),
                                "{s:?} {n} {from:?} to {to:?}: no change"
                            );
                        }
                    }
                }
            }
        }
        set_style(SpinnerStyle::Lock);
    }

    thread_local! {
        /// What [`Spy`] was handed.
        static HANDED: std::cell::RefCell<Vec<Change>> = const { std::cell::RefCell::new(Vec::new()) };
    }

    /// A round 1 family that draws every change itself and keeps each one
    /// it is handed.
    struct Spy;

    impl Family for Spy {
        fn style(&self) -> SpinnerStyle {
            SpinnerStyle::Shift
        }

        fn frame16(&self, _: &mut dyn Pen, _: Hsla) {}

        fn owns(&self, ch: &Change) -> Option<Duration> {
            HANDED.with(|h| h.borrow_mut().push(*ch));
            Some(ms(100))
        }

        fn change(&self, _: &mut dyn Pen, _: f32, ch: &Change, _: Duration) -> Moving {
            HANDED.with(|h| h.borrow_mut().push(*ch));
            Moving::Frame
        }
    }

    static SPY_FAMILY: Spy = Spy;

    /// Shady #127 P2-2, the seam's promise: a round 1 family is never handed
    /// thinking or workers in a change, at either end, by any way in (its
    /// drawing, which kind, whether it owns it, its length, its element):
    /// it needn't know round 2's states (PR D's families: the same).
    #[test]
    fn a_round_1_family_is_never_handed_thinking_or_workers() {
        SPY.with(|s| s.set(Some(&SPY_FAMILY)));
        let (ink, tones) = ink();
        let alias = |s: Show| matches!(s, Show::Pat(Pat::Think | Pat::Workers));
        for a in [Pat::Think, Pat::Workers].map(Show::Pat) {
            for other in [Show::Mark(Outcome::Done), Show::Mark(Outcome::Cancelled), Show::Pat(Pat::Queued), Show::Pat(Pat::Needs)] {
                for (from, to) in [(a, other), (other, a)] {
                    let ch =
                        Change { from, to, old: ink.mark, new: ink.mark, ground: ink.ground, tones, old_tick: Some(9), new_tick: Some(12) };
                    let ways: [(&str, &dyn Fn()); 5] = [
                        ("change", &|| {
                            let _ = change(&mut Recorder::new(1.), LIFE, &ch, ms(10), Level::Full, true);
                        }),
                        ("kind", &|| {
                            let _ = kind(&ch, Level::Full, true);
                        }),
                        ("owns", &|| {
                            let _ = owns(&ch);
                        }),
                        ("change_len", &|| {
                            let _ = change_len(&ch, Level::Full, true);
                        }),
                        ("change_el", &|| {
                            let _ = change_el(LIFE, ch, ms(10), Level::Full, true);
                        }),
                    ];
                    for (way, go) in ways {
                        HANDED.with(|h| h.borrow_mut().clear());
                        go();
                        let seen = HANDED.with(|h| h.borrow().clone());
                        assert!(!seen.is_empty(), "{way}: {from:?} to {to:?} reaches the family");
                        for c in seen {
                            assert!(!alias(c.from) && !alias(c.to), "{way}: {from:?} to {to:?} handed as {:?} to {:?}", c.from, c.to);
                        }
                    }
                }
            }
        }
        SPY.with(|s| s.set(None));
    }

    /// The setting: Lock unless the run or the file says otherwise; a name
    /// it does not know is said and passed over.
    #[test]
    fn the_style_is_lock_unless_chosen() {
        assert_eq!(SpinnerStyle::default(), SpinnerStyle::Lock);
        assert_eq!(SpinnerStyle::resolve(None, None), (SpinnerStyle::Lock, vec![]));
        assert_eq!(SpinnerStyle::resolve(None, Some("phosphor")).0, SpinnerStyle::Phosphor);
        assert_eq!(SpinnerStyle::resolve(Some(" Lock "), Some("phosphor")).0, SpinnerStyle::Lock, "the run's wins");
        assert_eq!(SpinnerStyle::resolve(Some("trace"), Some("phosphor")).0, SpinnerStyle::Trace);
        assert_eq!(SpinnerStyle::resolve(None, Some("Shift")).0, SpinnerStyle::Shift);
        assert_eq!(SpinnerStyle::resolve(None, Some("signal")).0, SpinnerStyle::Signal);
        let (s, said) = SpinnerStyle::resolve(Some("comet"), Some("trace"));
        assert_eq!(s, SpinnerStyle::Trace, "a name it doesn't know: the file's");
        assert_eq!(said, vec![format!("{ENV} takes lock, phosphor, trace, shift, signal: comet")]);
        let (s, said) = SpinnerStyle::resolve(None, Some("comet"));
        assert_eq!((s, said.len()), (SpinnerStyle::Lock, 1));
        for s in SpinnerStyle::ALL {
            assert_eq!(SpinnerStyle::parse(s.key()), Some(s));
            assert_eq!(s.family().style(), s, "each style is its own family");
        }
        assert_eq!(style(), SpinnerStyle::Lock, "a thread starts on the default");
        set_style(SpinnerStyle::Phosphor);
        assert_eq!(family().style(), SpinnerStyle::Phosphor);
        set_style(SpinnerStyle::Lock);
    }

    /// The grid: a quarter beat, four to a beat, so the beat and the shared
    /// second stay on it.
    #[test]
    fn the_grid_is_the_quarter_beat() {
        assert_eq!(TICK, Duration::from_micros(31_250));
        assert_eq!(TICK * PER_BEAT, BEAT);
        assert_eq!(TICK * 32, Duration::from_secs(1));
    }

    /// Every family, every pattern: the pose is a function of the tick, it
    /// holds from one change to the next, and differs at each one. A
    /// pattern that is not ambient never changes.
    #[test]
    fn a_pose_changes_only_where_its_family_says() {
        for s in LEGACY {
            let f = s.family();
            for pat in [Pat::Run, Pat::Stream, Pat::Reconnect, Pat::Queued, Pat::Needs] {
                if !pat.ambient() {
                    assert_eq!(f.next_change(pat, 7), None, "{s:?} {pat:?} holds");
                    continue;
                }
                let mut t = 0;
                while t < 400 {
                    let next = f.next_change(pat, t);
                    assert!(next.is_some(), "{s:?} {pat:?} moves");
                    let next = next.unwrap_or_default();
                    assert!(next > t, "{s:?} {pat:?} {t}");
                    for u in t + 1..next {
                        assert_eq!(f.key(pat, Some(u)), f.key(pat, Some(t)), "{s:?} {pat:?}: held from {t} to {next}");
                    }
                    assert_ne!(f.key(pat, Some(next)), f.key(pat, Some(t)), "{s:?} {pat:?}: {t} → {next}");
                    t = next;
                }
            }
        }
    }

    /// What prims show: their quads filled in order on a quarter-px grid
    /// (8 px round the box, clips cutting them), then their sprites in
    /// order. Two poses that draw the same pixels in another order show
    /// alike.
    fn shown(prims: &[Prim], n: f32) -> (Vec<Option<[u32; 4]>>, Vec<Prim>) {
        let side = ((n + 16.) * 4.) as i32;
        let cell = |v: f32| (((v + 8.) * 4.).round() as i32).clamp(0, side);
        let mut grid = vec![None; (side * side) as usize];
        let (mut clips, mut sprites) = (Vec::<[i32; 4]>::new(), Vec::new());
        for p in prims {
            match p {
                Prim::Quad(x, y, w, h, c) => {
                    let (mut x0, mut y0, mut x1, mut y1) = (cell(*x), cell(*y), cell(x + w), cell(y + h));
                    for r in &clips {
                        (x0, y0, x1, y1) = (x0.max(r[0]), y0.max(r[1]), x1.min(r[2]), y1.min(r[3]));
                    }
                    for yy in y0..y1 {
                        for xx in x0..x1 {
                            grid[(yy * side + xx) as usize] = Some([c.h, c.s, c.l, c.a].map(f32::to_bits));
                        }
                    }
                }
                Prim::Clip(x, y, w, h) => clips.push([cell(*x), cell(*y), cell(x + w), cell(y + h)]),
                Prim::Unclip => {
                    clips.pop();
                }
                Prim::Sprite(..) | Prim::At(..) => sprites.push(p.clone()),
            }
        }
        (grid, sprites)
    }

    /// Equal keys draw alike, and a key changes wherever the pose does (at
    /// 16 or 10 px, in its own colours), over two laps of every family's
    /// ambient forms: the layer's one timer and its repaints are the
    /// poses'.
    #[test]
    fn equal_keys_draw_alike() {
        let (ink, _) = ink();
        let pose = |f: &dyn Family, pat, t| {
            [LIFE, 10.].map(|n| {
                let mut r = Recorder::new(1.);
                f.pose(&mut r, n, pat, Some(t), ink);
                shown(&r.prims, n)
            })
        };
        for s in LEGACY {
            let f = s.family();
            for pat in [Pat::Run, Pat::Stream, Pat::Reconnect] {
                let (mut keys, mut poses) = (Vec::new(), Vec::new());
                for t in 0..640 {
                    keys.push(f.key(pat, Some(t)));
                    poses.push(pose(f, pat, t));
                }
                for t in 1..640 {
                    assert_eq!(keys[t] == keys[t - 1], poses[t] == poses[t - 1], "{s:?} {pat:?}: tick {t}");
                }
                // Across the run: any two ticks of a key draw alike.
                for t in 0..640 {
                    let first = keys.iter().position(|k| *k == keys[t]).unwrap();
                    assert_eq!(poses[first], poses[t], "{s:?} {pat:?}: key {} at {first} and {t}", keys[t]);
                }
            }
        }
    }

    /// A change is never a blank box (checked every 4 ms, every family,
    /// both sizes, every change the app makes, every level), and ends.
    #[test]
    fn a_box_is_never_blank_during_a_change() {
        let (ink, tones) = ink();
        let pats = [Pat::Run, Pat::Stream, Pat::Queued, Pat::Needs, Pat::Reconnect].map(Show::Pat);
        let marks = [Outcome::Done, Outcome::Failed, Outcome::Denied, Outcome::Cancelled, Outcome::Limit].map(Show::Mark);
        for s in LEGACY {
            set_style(s);
            for n in [16., 10.] {
                for from in pats.iter().chain(&marks) {
                    for to in pats.iter().chain(&marks) {
                        let ch = Change {
                            from: *from,
                            to: *to,
                            old: ink.mark,
                            new: ink.mark,
                            ground: ink.ground,
                            tones,
                            old_tick: Some(5),
                            new_tick: Some(9),
                        };
                        for level in Level::ALL {
                            let len = change_len(&ch, level, true);
                            let mut t = Duration::ZERO;
                            while t < len + ms(8) {
                                let mut p = Probe::new(ink.ground);
                                let moving = change(&mut p, n, &ch, t, level, true);
                                assert_eq!(moving.is_some(), t < len, "{s:?} {n} {from:?} → {to:?} {level:?} at {t:?} of {len:?}");
                                if moving.is_some() {
                                    assert!(p.lit > 0, "{s:?} {n} {from:?} → {to:?} {level:?}: blank at {t:?}");
                                }
                                t += ms(4);
                            }
                        }
                    }
                }
            }
        }
        set_style(SpinnerStyle::Lock);
    }

    /// Signal's cancellation hands its floor to the dash at 150 ms (Shady
    /// #121 P3: neither drew at exactly 150 ms, and the 4 ms sweep steps
    /// over it): drawn at it, and a microsecond either side, from both
    /// live sources at both sizes.
    #[test]
    fn signal_cancelled_is_drawn_at_its_handoff() {
        let (ink, tones) = ink();
        set_style(SpinnerStyle::Signal);
        for n in [16., 10.] {
            for from in [Pat::Run, Pat::Stream] {
                let ch = Change {
                    from: Show::Pat(from),
                    to: Show::Mark(Outcome::Cancelled),
                    old: ink.mark,
                    new: ink.mark,
                    ground: ink.ground,
                    tones,
                    old_tick: Some(5),
                    new_tick: Some(9),
                };
                for t in [ms(150) - Duration::from_micros(1), ms(150), ms(150) + Duration::from_micros(1)] {
                    let mut p = Probe::new(ink.ground);
                    let moving = change(&mut p, n, &ch, t, Level::Full, true);
                    assert!(moving.is_some() && p.lit > 0, "{n} {from:?} → cancelled: blank at {t:?}");
                }
            }
        }
        set_style(SpinnerStyle::Lock);
    }

    /// A change is never a blank box at its seams either: where each ease
    /// it asks starts and ends (every [`shot`], read off the 4 ms sweep),
    /// at it and a microsecond either side; every family, both sizes,
    /// every change the app makes, every level.
    #[test]
    fn a_box_is_never_blank_at_a_changes_seams() {
        let (ink, tones) = ink();
        let pats = [Pat::Run, Pat::Stream, Pat::Queued, Pat::Needs, Pat::Reconnect].map(Show::Pat);
        let marks = [Outcome::Done, Outcome::Failed, Outcome::Denied, Outcome::Cancelled, Outcome::Limit].map(Show::Mark);
        let us = Duration::from_micros(1);
        let mut blank = Vec::new();
        for s in LEGACY {
            set_style(s);
            for n in [16., 10.] {
                for from in pats.iter().chain(&marks) {
                    for to in pats.iter().chain(&marks) {
                        let ch = Change {
                            from: *from,
                            to: *to,
                            old: ink.mark,
                            new: ink.mark,
                            ground: ink.ground,
                            tones,
                            old_tick: Some(5),
                            new_tick: Some(9),
                        };
                        for level in Level::ALL {
                            let len = change_len(&ch, level, true);
                            SEAMS.with(|s| *s.borrow_mut() = Some(Vec::new()));
                            let mut t = Duration::ZERO;
                            while t < len {
                                let _ = change(&mut Probe::new(ink.ground), n, &ch, t, level, true);
                                t += ms(4);
                            }
                            let mut seams = SEAMS.with(|s| s.borrow_mut().take()).unwrap_or_default();
                            seams.sort();
                            seams.dedup();
                            for at in seams.iter().flat_map(|&x| [x.checked_sub(us), Some(x), Some(x + us)]).flatten().filter(|&x| x < len)
                            {
                                let mut p = Probe::new(ink.ground);
                                if change(&mut p, n, &ch, at, level, true).is_some() && p.lit == 0 {
                                    blank.push(format!("{s:?} {n} {from:?} → {to:?} {level:?}: blank at {at:?}"));
                                }
                            }
                        }
                    }
                }
            }
        }
        set_style(SpinnerStyle::Lock);
        assert!(blank.is_empty(), "{} blank:\n{}", blank.len(), blank.join("\n"));
    }

    /// What a pose lights: the cells off the ground (beyond 2/255 of it),
    /// and its sprites (path, place, size and the clips round them).
    fn lit(prims: &[Prim], n: f32, ground: Hsla) -> (Vec<bool>, Vec<String>) {
        let (grid, _) = shown(prims, n);
        let g = Rgba::from(ground);
        let off = |c: &[u32; 4]| {
            let c = Rgba::from(Hsla { h: f32::from_bits(c[0]), s: f32::from_bits(c[1]), l: f32::from_bits(c[2]), a: f32::from_bits(c[3]) });
            [(c.r, g.r), (c.g, g.g), (c.b, g.b)].iter().any(|(a, b)| (a - b).abs() > 2. / 255.)
        };
        let mut clips = Vec::new();
        let mut sprites = Vec::new();
        for p in prims {
            match p {
                Prim::Clip(..) => clips.push(format!("{p:?}")),
                Prim::Unclip => {
                    clips.pop();
                }
                Prim::Sprite(path, x, y, s, _) => sprites.push(format!("{path} {x} {y} {s} {clips:?}")),
                Prim::At(path, s, at, _) => sprites.push(format!("{path} {s} {at:?} {clips:?}")),
                Prim::Quad(..) => {}
            }
        }
        (grid.iter().map(|c| c.as_ref().is_some_and(off)).collect(), sprites)
    }

    /// Once a family's own change says only a colour is left to cool
    /// ([`Moving::Decay`], the 30 Hz tick), nothing more is drawn in or
    /// moves: what it lights only fades (checked every 4 ms to its end,
    /// every family, both sizes, each change it owns). A shape still moving
    /// on the tick would step at 30 Hz.
    #[test]
    fn a_change_on_the_tick_only_fades() {
        let (ink, tones) = ink();
        let pats = [Pat::Run, Pat::Stream, Pat::Queued, Pat::Needs, Pat::Reconnect].map(Show::Pat);
        let marks = [Outcome::Done, Outcome::Failed, Outcome::Denied, Outcome::Cancelled, Outcome::Limit].map(Show::Mark);
        for s in LEGACY {
            set_style(s);
            for n in [16., 10.] {
                for from in &pats {
                    for to in pats.iter().chain(&marks) {
                        let ch = Change {
                            from: *from,
                            to: *to,
                            old: ink.mark,
                            new: ink.mark,
                            ground: ink.ground,
                            tones,
                            old_tick: Some(5),
                            new_tick: Some(9),
                        };
                        let Some(len) = s.family().owns(&ch) else { continue };
                        let mut was: Option<(Vec<bool>, Vec<String>)> = None;
                        let mut t = Duration::ZERO;
                        while t < len {
                            let mut r = Recorder::new(1.);
                            let moving = s.family().change(&mut r, n, &ch, t);
                            let now = lit(&r.prims, n, ink.ground);
                            if let Some((cells, sprites)) = &was {
                                let grew = now.0.iter().zip(cells).filter(|(a, b)| **a && !**b).count();
                                assert_eq!(grew, 0, "{s:?} {n} {from:?} → {to:?}: {grew} cells lit after the tick took over, at {t:?}");
                                assert!(
                                    now.1.iter().all(|x| sprites.contains(x)),
                                    "{s:?} {n} {from:?} → {to:?}: a sprite moved or came at {t:?}"
                                );
                            }
                            if moving == Moving::Decay || was.is_some() {
                                was = Some(now);
                            }
                            t += ms(4);
                        }
                    }
                }
            }
        }
        set_style(SpinnerStyle::Lock);
    }

    /// A change's kind (its selector, what draws it) is the family's own
    /// only where the family owns that change; else the shared settle onto
    /// a mark or the fade. Reduced: always the fade.
    #[test]
    fn a_changes_kind_is_its_familys_only_where_it_owns_one() {
        let (ink, tones) = ink();
        let ch = |from, to| Change { from, to, old: ink.mark, new: ink.mark, ground: ink.ground, tones, old_tick: None, new_tick: None };
        let (run, stream, done) = (Show::Pat(Pat::Run), Show::Pat(Pat::Stream), Show::Mark(Outcome::Done));
        set_style(SpinnerStyle::Trace);
        assert_eq!(kind(&ch(run, done), Level::Full, true), "own");
        assert_eq!(kind(&ch(run, done), Level::Full, false), "settle", "the switch off");
        assert_eq!(kind(&ch(run, stream), Level::Full, true), "fade", "Trace owns no turn between its forms");
        assert_eq!(kind(&ch(run, done), Level::Reduced, true), "fade");
        set_style(SpinnerStyle::Phosphor);
        assert_eq!(kind(&ch(run, stream), Level::Full, true), "own", "Phosphor's turn");
        set_style(SpinnerStyle::Lock);
    }

    /// Which changes a family draws itself (the mock's `transKind`): a
    /// live state onto a mark, and queued starting, at Full with the turn
    /// on; Phosphor's turn between its patterns too. Reduced: the `quick`
    /// cross-fade; Off: nothing.
    #[test]
    fn a_family_owns_its_start_and_its_ends() {
        let (ink, tones) = ink();
        let ch = |from, to| Change { from, to, old: ink.mark, new: ink.mark, ground: ink.ground, tones, old_tick: None, new_tick: None };
        let run = Show::Pat(Pat::Run);
        let q = Show::Pat(Pat::Queued);
        let needs = Show::Pat(Pat::Needs);
        let done = Show::Mark(Outcome::Done);
        for s in LEGACY {
            let f = s.family();
            assert!(
                f.owns(&ch(run, done)).is_some() && f.owns(&ch(Show::Pat(Pat::Stream), Show::Mark(Outcome::Failed))).is_some(),
                "{s:?}"
            );
            assert!(f.owns(&ch(q, run)).is_some(), "{s:?}: the start");
            assert!(f.owns(&ch(done, run)).is_none() && f.owns(&ch(q, done)).is_none(), "{s:?}");
        }
        assert_eq!(SpinnerStyle::Trace.family().owns(&ch(run, needs)), None, "Trace cross-fades the rest");
        assert_eq!(SpinnerStyle::Phosphor.family().owns(&ch(run, needs)), Some(ms(132)), "H2's turn, kept");
        assert_eq!(SpinnerStyle::Trace.family().owns(&ch(q, run)), Some(ms(220)));
        assert_eq!(SpinnerStyle::Phosphor.family().owns(&ch(q, run)), Some(ms(250)));
        assert_eq!(SpinnerStyle::Phosphor.family().owns(&ch(run, Show::Mark(Outcome::Cancelled))), Some(ms(40 + 200)));
        let d = ch(run, done);
        assert_eq!(change_len(&d, Level::Reduced, true), QUICK);
        assert_eq!(change_len(&d, Level::Off, true), Duration::ZERO);
        assert_eq!(change_len(&d, Level::Full, false), ms(40 + 400 + 480), "the switch off: the shared settle");
        assert_eq!(
            change_len(&Change { tones: Tones::one(ink.mark), ..d }, Level::Full, false),
            ms(40 + 200),
            "a tick that rests lit: no cooling"
        );
        assert_eq!(SpinnerStyle::Lock.family().owns(&d), None, "round 2: the shared choreography draws every change");
    }

    /// A done tick cools on the 30 Hz tick once it is written: no
    /// display-rate frames for a colour.
    #[test]
    fn a_settle_cools_on_the_tick() {
        assert_eq!(settle_moving(ms(100), ms(40)), Moving::Frame);
        assert_eq!(settle_moving(ms(240), ms(40)), Moving::Decay);
        let (ink, tones) = ink();
        let ch = Change {
            from: Show::Pat(Pat::Queued),
            to: Show::Mark(Outcome::Done),
            old: ink.mark,
            new: ink.mark,
            ground: ink.ground,
            tones,
            old_tick: None,
            new_tick: None,
        };
        let mut p = Probe::new(ink.ground);
        assert_eq!(change(&mut p, 16., &ch, ms(500), Level::Full, true), Some(Moving::Decay));
        assert_eq!(change(&mut p, 16., &ch, ms(100), Level::Full, true), Some(Moving::Frame));
    }

    /// The breath: three cycles of 19 beats, then lit.
    #[test]
    fn the_breath_is_three_cycles() {
        assert_eq!(breath_of(0), 0.);
        assert!((breath_of(9) - 0.947).abs() < 0.01);
        assert_eq!(breath_of(19), 0.);
        assert!(breath_of(19 * 3 - 1) > 0.);
        assert_eq!(breath_of(19 * 3), 0.);
        assert_eq!(breath_of(500), 0.);
    }
}
