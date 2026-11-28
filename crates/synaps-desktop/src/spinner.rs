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
}

/// The settings file's key (`settings.json`).
pub(crate) const SETTING: &str = "spinner";
/// A run's override (benches, evidence): `SYNAPS_DESK_SPINNER=phosphor`.
pub(crate) const ENV: &str = "SYNAPS_DESK_SPINNER";

impl SpinnerStyle {
    pub(crate) const ALL: [SpinnerStyle; 2] = [SpinnerStyle::Lock, SpinnerStyle::Phosphor];

    pub(crate) fn key(self) -> &'static str {
        match self {
            SpinnerStyle::Lock => "lock",
            SpinnerStyle::Phosphor => "phosphor",
        }
    }

    pub(crate) fn parse(s: &str) -> Option<SpinnerStyle> {
        SpinnerStyle::ALL.into_iter().find(|f| f.key().eq_ignore_ascii_case(s.trim()))
    }

    pub(crate) fn family(self) -> &'static dyn Family {
        match self {
            SpinnerStyle::Lock => &crate::lock::Lock,
            SpinnerStyle::Phosphor => &crate::lattice::Phosphor,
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

/// A state a family draws as its own form (the rest are the app's marks).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum Pat {
    /// Work going on (a call, a worker, a busy session).
    Run,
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
    /// It moves on the grid (the beat layer paints it).
    pub(crate) fn ambient(self) -> bool {
        matches!(self, Pat::Run | Pat::Stream | Pat::Reconnect)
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
        matches!(self, Show::Pat(Pat::Run | Pat::Stream))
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
    /// Device pixels a px.
    fn scale(&self) -> f32;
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
        let _ = self.window.paint_svg(b, path, None, TransformationMatrix::unit(), c, self.cx);
    }

    fn scale(&self) -> f32 {
        self.s
    }
}

/// A drawn primitive (tests: what a pose draws).
#[cfg(test)]
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Prim {
    Quad(f32, f32, f32, f32, Hsla),
    Sprite(SharedString, f32, f32, f32, Hsla),
}

#[cfg(test)]
impl Prim {
    pub(crate) fn color(&self) -> Hsla {
        match self {
            Prim::Quad(.., c) | Prim::Sprite(.., c) => *c,
        }
    }
}

/// A pen that keeps what it is given (tests: what a pose draws).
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

    fn dot(&mut self, x: f32, y: f32, s: f32, c: Hsla) {
        self.prims.push(Prim::Quad(x, y, s, s, c));
    }

    fn sprite(&mut self, path: SharedString, x: f32, y: f32, s: f32, c: Hsla) {
        self.prims.push(Prim::Sprite(path, x, y, s, c));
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

    fn see(&mut self, c: Hsla) {
        if !near(c, self.ground) {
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

    fn scale(&self) -> f32 {
        1.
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

    fn scale(&self) -> f32 {
        self.pen.scale()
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
    pub(crate) fn old_ink(&self) -> Ink {
        Ink { mark: self.old, ground: self.ground }
    }

    pub(crate) fn new_ink(&self) -> Ink {
        Ink { mark: self.new, ground: self.ground }
    }
}

/// A spinner family: its forms, its timing and its own changes.
pub(crate) trait Family: Sync {
    fn style(&self) -> SpinnerStyle;

    /// Which pose `pat` shows at `tick` (`None`: its still pose): equal
    /// keys draw alike.
    fn key(&self, pat: Pat, tick: Option<u32>) -> u32;

    /// The tick after `tick` on which `pat`'s pose next changes (`None`:
    /// it holds): the one timer goes there.
    fn next_change(&self, pat: Pat, tick: u32) -> Option<u32>;

    /// `pat`'s pose at `tick` (`None`: its still) in the `n` px box.
    fn pose(&self, pen: &mut dyn Pen, n: f32, pat: Pat, tick: Option<u32>, ink: Ink);

    /// Needs you: `ping` (0..1 of its one-shot over `sig`, linear; `None`:
    /// done), and its centre's breath (0: lit … 1: at 40 %).
    fn needs(&self, pen: &mut dyn Pen, n: f32, ping: Option<f32>, breath: f32, ink: Ink);

    /// A 16 px mark's frame (failed, cancelled, denied, limit) in `c`.
    fn frame16(&self, pen: &mut dyn Pen, c: Hsla);

    /// How long its own drawing of a change runs; `None`: not its own
    /// (the shared settle or cross-fade draws it).
    fn owns(&self, ch: &Change) -> Option<Duration>;

    /// Draws its own change `t` in (`t` < [`Family::owns`]).
    fn change(&self, pen: &mut dyn Pen, n: f32, ch: &Change, t: Duration) -> Moving;
}

// ── shared drawing ────────────────────────────────────────────────────

/// `ease` at `(t - delay) / dur`, clamped: 0 before, 1 after.
pub(crate) fn shot(t: Duration, delay: Duration, dur: Duration, e: &gpui_kit::base::motion::Easing) -> f32 {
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

/// A state at rest: a pattern's still pose (its pose at `tick`), or a mark.
pub(crate) fn still(pen: &mut dyn Pen, n: f32, s: Show, tick: Option<u32>, ink: Ink, tones: Tones) {
    match s {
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
    if let Some(ground) = frame
        && n >= LIFE
        && let Some(l) = o.frame()
    {
        family().frame16(pen, mix(ground, c, l * shot(t, lead, QUICK, &ease::OUT)));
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

/// The shared settle's lead (a change onto a mark no family draws itself).
const SETTLE_LEAD: Duration = ms(40);

/// A change `t` in at `level`: drawn on `pen`, and what moves it on;
/// `None`: it is over (draw the new state at rest). At Full a family
/// draws its own changes (`own`: the switch, [`crate::motion::Motion::turn_on_change`]);
/// the rest settle onto a mark (the old form going out over `quick`) or
/// cross-fade over `quick`. Reduced: every change is the `quick`
/// cross-fade. Off: none.
pub(crate) fn change(pen: &mut dyn Pen, n: f32, ch: &Change, t: Duration, level: Level, own: bool) -> Option<Moving> {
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
    match level {
        Level::Full if own && family().owns(ch).is_some() => "own",
        Level::Full if matches!(ch.to, Show::Mark(_)) => "settle",
        _ => "fade",
    }
}

/// A change's length at `level` (0: none): how long it draws frames
/// (tests: [`change`] says when it is over).
#[cfg(test)]
pub(crate) fn change_len(ch: &Change, level: Level, own: bool) -> Duration {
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
        canvas(|_, _, _| {}, move |b, _, window, cx| fam.pose(&mut WindowPen::new(window, cx, b.origin), n, pat, tick, ink))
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
    let (key, kind) = (style().key(), kind(&ch, level, own));
    let el = boxed(n, move || format!("spin-{key}-{kind} {:?} {:?}", ch.from, ch.to))
        .child(
            canvas(
                |_, _, _| {},
                move |b, _, window, cx| {
                    let _ = change(&mut WindowPen::new(window, cx, b.origin), n, &ch, t, level, own);
                },
            )
            .absolute()
            .inset_0(),
        )
        .child(div().absolute().size_0().debug_selector(move || format!("ink-{}", u8::from(lit))));
    Some((el, moving))
}

#[cfg(test)]
mod tests {
    use super::*;
    // gpui_kit's glob brings its own `test`; the builtin one here.
    use std::prelude::v1::test;

    fn ink() -> (Ink, Tones) {
        let (ground, mark) = (hsla(0.6, 0.2, 0.12, 1.), hsla(0.9, 0.8, 0.6, 1.));
        (
            Ink { mark, ground },
            Tones { ok: hsla(0.35, 0.7, 0.5, 1.), rest: hsla(0., 0., 0.5, 1.), err: hsla(0., 0.8, 0.5, 1.), tone: hsla(0., 0., 0.6, 1.) },
        )
    }

    /// The setting: Lock unless the run or the file says otherwise; a name
    /// it does not know is said and passed over.
    #[test]
    fn the_style_is_lock_unless_chosen() {
        assert_eq!(SpinnerStyle::default(), SpinnerStyle::Lock);
        assert_eq!(SpinnerStyle::resolve(None, None), (SpinnerStyle::Lock, vec![]));
        assert_eq!(SpinnerStyle::resolve(None, Some("phosphor")).0, SpinnerStyle::Phosphor);
        assert_eq!(SpinnerStyle::resolve(Some(" Lock "), Some("phosphor")).0, SpinnerStyle::Lock, "the run's wins");
        let (s, said) = SpinnerStyle::resolve(Some("trace"), Some("phosphor"));
        assert_eq!(s, SpinnerStyle::Phosphor, "PR B's names are not known yet: the file's");
        assert_eq!(said, vec![format!("{ENV} takes lock, phosphor: trace")]);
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
        for s in SpinnerStyle::ALL {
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

    /// A change is never a blank box (checked every 4 ms, every family,
    /// both sizes, every change the app makes, every level), and ends.
    #[test]
    fn a_box_is_never_blank_during_a_change() {
        let (ink, tones) = ink();
        let pats = [Pat::Run, Pat::Stream, Pat::Queued, Pat::Needs, Pat::Reconnect].map(Show::Pat);
        let marks = [Outcome::Done, Outcome::Failed, Outcome::Denied, Outcome::Cancelled, Outcome::Limit].map(Show::Mark);
        for s in SpinnerStyle::ALL {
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

    /// A change's kind (its selector, what draws it) is the family's own
    /// only where the family owns that change; else the shared settle onto
    /// a mark or the fade. Reduced: always the fade.
    #[test]
    fn a_changes_kind_is_its_familys_only_where_it_owns_one() {
        let (ink, tones) = ink();
        let ch = |from, to| Change { from, to, old: ink.mark, new: ink.mark, ground: ink.ground, tones, old_tick: None, new_tick: None };
        let (run, stream, done) = (Show::Pat(Pat::Run), Show::Pat(Pat::Stream), Show::Mark(Outcome::Done));
        set_style(SpinnerStyle::Lock);
        assert_eq!(kind(&ch(run, done), Level::Full, true), "own");
        assert_eq!(kind(&ch(run, done), Level::Full, false), "settle", "the switch off");
        assert_eq!(kind(&ch(run, stream), Level::Full, true), "fade", "Lock owns no turn between its forms");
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
        for s in SpinnerStyle::ALL {
            let f = s.family();
            assert!(
                f.owns(&ch(run, done)).is_some() && f.owns(&ch(Show::Pat(Pat::Stream), Show::Mark(Outcome::Failed))).is_some(),
                "{s:?}"
            );
            assert!(f.owns(&ch(q, run)).is_some(), "{s:?}: the start");
            assert!(f.owns(&ch(done, run)).is_none() && f.owns(&ch(q, done)).is_none(), "{s:?}");
        }
        assert_eq!(SpinnerStyle::Lock.family().owns(&ch(run, needs)), None, "Lock cross-fades the rest");
        assert_eq!(SpinnerStyle::Phosphor.family().owns(&ch(run, needs)), Some(ms(132)), "H2's turn, kept");
        assert_eq!(SpinnerStyle::Lock.family().owns(&ch(q, run)), Some(ms(260)));
        assert_eq!(SpinnerStyle::Lock.family().owns(&ch(run, Show::Mark(Outcome::Failed))), Some(ms(310)));
        assert_eq!(SpinnerStyle::Lock.family().owns(&ch(run, done)), Some(ms(140 + 400 + 480)));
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
        assert_eq!(SpinnerStyle::Lock.family().owns(&Change { tones: Tones::one(ink.mark), ..d }), Some(ms(140 + 200)));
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
