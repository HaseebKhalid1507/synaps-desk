//! Usage's motion on the beat layer (Ledger animated,
//! `usage-animated/NOTES.md`): the page is drawn once at rest, exactly as
//! the static one; what moves is painted over that frame by the layer, on
//! the layer's own frames ([`crate::motion::Motion::paint_beats`] asks the
//! next frame of the layer alone), and only while it moves. The pane
//! records where things are as it paints (its bands, its growing charts,
//! its figures, its header's rule); a change it draws starts an effect, a
//! pure function of the motion clock from then on. Every colour is the
//! palette's: a role, or a role mixed on the canvas as an opacity paints
//! (no alpha is drawn).
//!
//! - **The sweep** (#1), on the first board drawn, Full: band after band
//!   on screen, each [`BAND_STAGGER`] behind the one above, a canvas
//!   curtain drawn back from the left over [`SWEEP`] (WRITE) behind a lit
//!   head on the band's rule; the band's charts grow as the front reaches
//!   them.
//! - **The regrow** (#3), on another range or host, Full: the charts on
//!   screen draw again from the left, [`ACROSS`] across; the words stay.
//! - **Printed** (#11), a band opened by hand, Full: its height has
//!   snapped (the fold's own pane draw); its body is printed from under
//!   its title by a cover drawn down, its charts growing [`PRINT_CHARTS`]
//!   in. Folded, its line is lit as it takes the body's place.
//! - **Lit** (#9): a read (or another range) that changed a figure lights
//!   it, in ink over a faint wash, decaying on the decay tick (τ 170 ms,
//!   45 at Reduced); a read ripples down the page. Its text is laid out
//!   once; each frame only its colour changes.
//! - **The comet** (#19), Full: while the store is read, four bands of the
//!   accent run the header's rule, a lap every [`LAP`]; it finishes its
//!   lap when the read lands.
//!
//! Reduced: no sweep, regrow, print or comet; the light on its short τ.
//! Off: nothing. A change of level holds what runs to the new one at once
//! ([`UsageFx::level_changed`]): Off is a cut, and nothing comes back.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use gpui_kit::*;

use crate::chart::{Area, Gate, Grow, Ink, Quad, Reveal};
use crate::motion::{Level, SWEEP_LEVELS, ease, mix};
use crate::usage::Band;

/// A band's sweep, and how far behind the band above each starts (the
/// tenth on with the ninth), after the board's draw.
pub(crate) const SWEEP: Duration = Duration::from_millis(440);
const BAND_STAGGER: Duration = Duration::from_millis(64);
const STAGGER_MOST: u32 = 8;
const SWEEP_IN: Duration = Duration::from_millis(50);
/// The head's four bands (px), and how long it takes to go out after its
/// band's sweep.
const HEAD_BAND: f32 = 16.;
const HEAD_OUT: Duration = Duration::from_millis(240);
/// The curtain's lip and a print's: the frame this much on the canvas.
const LIP: f32 = 0.55;
const PRINT_LIP: f32 = 0.9;
/// Another range: the charts' front, this long in, this long across.
const REGROW_IN: Duration = Duration::from_millis(40);
pub(crate) const ACROSS: Duration = Duration::from_millis(340);
/// A printed band's charts begin this long in.
const PRINT_CHARTS: Duration = Duration::from_millis(60);
/// A light: its τ at Full and Reduced, gone under [`LIGHT_GONE`]; its wash
/// (ink, or the warning's, on the canvas) at most this much, this far each
/// side of the figure; a read's ripple down the page.
const LIGHT_FULL: Duration = Duration::from_millis(170);
const LIGHT_REDUCED: Duration = Duration::from_millis(45);
const LIGHT_GONE: f32 = 0.03;
const WASH: f32 = 0.17;
const WASH_WARN: f32 = 0.24;
const WASH_PAD: f32 = 3.;
const RIPPLE_MS_PER_PX: f32 = 0.22;
const RIPPLE_MOST: Duration = Duration::from_millis(260);
/// A folded band's line is lit this long after the fold.
const LINE_IN: Duration = Duration::from_millis(20);
/// The comet: a lap, its bands (px), how far past the column a lap runs.
const LAP: Duration = Duration::from_millis(620);
const COMET_BAND: f32 = 20.;
const COMET_PAST: f32 = 80.;

/// A figure's place on the page: its band, the band folded or open, and
/// its order among the band's figures as they paint.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) struct FigKey {
    pub band: Band,
    pub shut: bool,
    pub ord: u16,
}

/// What the board the pane draws is, against the one it drew before.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Landed {
    /// The same board.
    Same,
    /// The first board drawn (none before): the arrival.
    Arrival,
    /// Another range or host.
    Regrow,
    /// A read of the same range and host.
    Refresh,
}

/// Tests: what one layer paint painted of Usage's (logged only when it
/// painted something).
#[cfg(test)]
#[derive(Clone, Debug, Default)]
pub(crate) struct FxPaint {
    pub at: Option<Instant>,
    /// A band's curtain: its left edge (px into the band).
    pub curtains: Vec<(Band, f32)>,
    /// A band of a sweep's head: its right edge (px into the band), its colour.
    pub heads: Vec<(Band, f32, Hsla)>,
    /// A curtain's lip: where, its colour.
    pub lips: Vec<(Band, f32, Hsla)>,
    /// A chart painted growing: its band, its least grown column and its
    /// left edge's growth (0..1).
    pub charts: Vec<(Band, f32, f32)>,
    /// A band printing: its cover's top (px into the band), its lip's colour.
    pub prints: Vec<(Band, f32, Hsla)>,
    /// A lit figure: its key, its text, its light (k), its wash, its text's colour.
    pub lights: Vec<(FigKey, SharedString, f32, Hsla, Hsla)>,
    /// A band of the refresh comet: its left (px along the column), width, colour.
    pub comet: Vec<(f32, f32, Hsla)>,
    /// Every cover's colour.
    pub covers: Vec<Hsla>,
}

#[cfg(test)]
impl FxPaint {
    fn is_empty(&self) -> bool {
        self.curtains.is_empty()
            && self.heads.is_empty()
            && self.charts.is_empty()
            && self.prints.is_empty()
            && self.lights.is_empty()
            && self.comet.is_empty()
    }
}

/// A band as the pane painted it: its box, its clip, and how far down its
/// title row ends (a print begins there).
#[derive(Clone, Copy)]
struct BandSite {
    band: Band,
    bounds: Bounds<Pixels>,
    mask: ContentMask<Pixels>,
    head: f32,
}

/// A chart whose columns grow, as painted: its plot, to paint it again at
/// any reveal.
struct ChartSite {
    band: Band,
    bounds: Bounds<Pixels>,
    mask: ContentMask<Pixels>,
    quads: Rc<dyn Fn(Area, Reveal) -> Vec<Quad>>,
    ink: Ink,
}

/// A figure as painted: its text and the style it was painted in.
struct FigSite {
    key: FigKey,
    text: SharedString,
    bounds: Bounds<Pixels>,
    mask: ContentMask<Pixels>,
    font: Font,
    size: Pixels,
    line: Pixels,
    color: Hsla,
    align: TextAlign,
}

/// The header's rule: its column's left and width, its y.
#[derive(Clone, Copy)]
struct RuleSite {
    x: f32,
    w: f32,
    y: f32,
    mask: ContentMask<Pixels>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Hot {
    Ink,
    Warn,
}

/// A figure lit: from when, its τ, in what; its text laid out (once).
struct Light {
    at: Instant,
    tau: Duration,
    hot: Hot,
    layout: Option<(SharedString, Arc<LineLayout>)>,
}

/// What the figures of the draw do as they paint: remember what they show,
/// or light what differs from it (a read: from `at`, its τ, rippling down
/// the page or not).
#[derive(Clone, Copy, Debug, PartialEq)]
enum Mode {
    Seed,
    Change { at: Instant, tau: Duration, ripple: bool },
}

/// Usage's effects and what they are painted over.
pub(crate) struct UsageFx {
    bands: RefCell<Vec<BandSite>>,
    charts: RefCell<Vec<ChartSite>>,
    figures: RefCell<Vec<FigSite>>,
    rule: Cell<Option<RuleSite>>,
    /// The next figure's order in each band, this draw.
    ords: RefCell<HashMap<(Band, bool), u16>>,
    /// What a figure showed when it was last drawn.
    seen: RefCell<HashMap<FigKey, SharedString>>,
    mode: Cell<Mode>,
    /// The accounts' own (a read or report of them landed: their figures
    /// only; the rest of the page as it is).
    accounts: Cell<Mode>,
    /// Bands folded since the last draw: their line lit as it paints (from
    /// when, its τ); and the draw's own.
    lines: RefCell<Vec<(Band, Instant, Duration)>>,
    lines_now: RefCell<Vec<(Band, Instant, Duration)>>,
    lights: RefCell<HashMap<FigKey, Light>>,
    /// The arrival: when, and the bands it sweeps in order (as first
    /// painted on screen).
    arrival: Cell<Option<Instant>>,
    order: RefCell<Option<Vec<Band>>>,
    regrow: Cell<Option<Instant>>,
    prints: RefCell<Vec<(Band, Instant)>>,
    /// The comet: when the read began, and when it landed.
    reading: Cell<Option<(Instant, Option<Instant>)>>,
    shown: Cell<bool>,
    /// Lit figures' layouts made (tests: one a figure, not a frame).
    pub(crate) layouts: Cell<u64>,
    /// Frames asked at the display's rate, and timers (tests, the bench).
    pub(crate) asked_frames: Cell<u64>,
    pub(crate) asked_ticks: Cell<u64>,
    #[cfg(test)]
    pub(crate) log: RefCell<Option<Vec<FxPaint>>>,
}

impl Default for UsageFx {
    fn default() -> Self {
        UsageFx {
            bands: RefCell::default(),
            charts: RefCell::default(),
            figures: RefCell::default(),
            rule: Cell::new(None),
            ords: RefCell::default(),
            seen: RefCell::default(),
            mode: Cell::new(Mode::Seed),
            accounts: Cell::new(Mode::Seed),
            lines: RefCell::default(),
            lines_now: RefCell::default(),
            lights: RefCell::default(),
            arrival: Cell::new(None),
            order: RefCell::default(),
            regrow: Cell::new(None),
            prints: RefCell::default(),
            reading: Cell::new(None),
            shown: Cell::new(false),
            layouts: Cell::new(0),
            asked_frames: Cell::new(0),
            asked_ticks: Cell::new(0),
            #[cfg(test)]
            log: RefCell::default(),
        }
    }
}

/// A light's τ at `level`.
fn light_tau(level: Level) -> Duration {
    if level == Level::Full { LIGHT_FULL } else { LIGHT_REDUCED }
}

/// A band's print: 150 ms and 0.42 ms a px of its body, 190 to 360 ms.
fn print_dur(body: f32) -> Duration {
    Duration::from_secs_f32((150. + body.max(0.) * 0.42).clamp(190., 360.) / 1e3)
}

fn digits(s: &str) -> bool {
    s.bytes().any(|b| b.is_ascii_digit())
}

impl UsageFx {
    /// The pane begins to draw: `landed` says what its board is against
    /// the last drawn; `loading`, the store is being read. Where things
    /// are is recorded again as it paints.
    pub(crate) fn pane_render(&self, landed: Landed, loading: bool, now: Instant, level: Level) {
        self.bands.borrow_mut().clear();
        self.charts.borrow_mut().clear();
        self.figures.borrow_mut().clear();
        self.rule.set(None);
        self.ords.borrow_mut().clear();
        let (full, on) = (level == Level::Full, level != Level::Off);
        let change = Mode::Change { at: now, tau: light_tau(level), ripple: full };
        self.mode.set(match landed {
            Landed::Same | Landed::Arrival => Mode::Seed,
            Landed::Regrow | Landed::Refresh if on => change,
            _ => Mode::Seed,
        });
        if full {
            match landed {
                Landed::Arrival => {
                    self.arrival.set(Some(now));
                    *self.order.borrow_mut() = None;
                    self.regrow.set(None);
                    self.prints.borrow_mut().clear();
                }
                Landed::Regrow => self.regrow.set(Some(now)),
                _ => {}
            }
        }
        self.accounts.set(Mode::Seed);
        *self.lines_now.borrow_mut() = std::mem::take(&mut *self.lines.borrow_mut());
        self.reading.set(match (self.reading.get(), full && loading) {
            (_, false) if !full => None,
            (None, true) => Some((now, None)),
            (Some((began, _)), true) => Some((began, None)),
            (Some((began, None)), false) => Some((began, Some(now))),
            (r, false) => r,
        });
    }

    /// A read or a report of the accounts landed since the pane last drew
    /// (at `now`): what differs of their figures is lit as a read's, on
    /// `level`'s τ (Off: nothing).
    pub(crate) fn accounts_landed(&self, now: Instant, level: Level) {
        if level != Level::Off {
            self.accounts.set(Mode::Change { at: now, tau: light_tau(level), ripple: level == Level::Full });
        }
    }

    /// Stills: where `band` was last painted (window px).
    #[cfg(all(test, feature = "stills"))]
    pub(crate) fn band_bounds(&self, band: Band) -> Option<Bounds<Pixels>> {
        self.bands.borrow().iter().find(|b| b.band == band).map(|b| b.bounds)
    }

    /// Stills: when the arrival's sweep of `band` begins (after the
    /// bands over it), once the arrival has painted.
    #[cfg(all(test, feature = "stills"))]
    pub(crate) fn sweep_start(&self, band: Band) -> Option<Instant> {
        let k = self.order().iter().position(|b| *b == band)?;
        Some(Self::sweep_at(self.arrival.get()?, k))
    }

    /// A band folded (`open`: opened) by hand: printed, or its line lit.
    pub(crate) fn folded(&self, band: Band, open: bool, now: Instant, level: Level) {
        if level == Level::Off {
            return;
        }
        self.prints.borrow_mut().retain(|p| p.0 != band);
        self.lines.borrow_mut().retain(|l| l.0 != band);
        if open {
            if level == Level::Full {
                self.prints.borrow_mut().push((band, now));
            }
        } else {
            self.lines.borrow_mut().push((band, now + LINE_IN, light_tau(level)));
        }
    }

    /// Usage is on screen (its pane drawn in this window).
    pub(crate) fn set_shown(&self, on: bool) {
        self.shown.set(on);
    }

    /// A band painted (`head`: its title row's bottom, px into it).
    pub(crate) fn band(&self, band: Band, bounds: Bounds<Pixels>, mask: ContentMask<Pixels>, head: f32) {
        self.bands.borrow_mut().push(BandSite { band, bounds, mask, head });
    }

    /// The header's rule painted: at `y`, under a column `x` and `w` px.
    pub(crate) fn rule(&self, x: f32, w: f32, y: f32, mask: ContentMask<Pixels>) {
        self.rule.set(Some(RuleSite { x, w, y, mask }));
    }

    /// A growing chart painted whole.
    pub(crate) fn chart(
        &self,
        band: Band,
        bounds: Bounds<Pixels>,
        mask: ContentMask<Pixels>,
        quads: Rc<dyn Fn(Area, Reveal) -> Vec<Quad>>,
        ink: Ink,
    ) {
        self.charts.borrow_mut().push(ChartSite { band, bounds, mask, quads, ink });
    }

    /// A figure painted: remembered, and lit if the draw says so.
    #[allow(clippy::too_many_arguments)]
    fn figure(
        &self,
        band: Band,
        shut: bool,
        text: SharedString,
        bounds: Bounds<Pixels>,
        mask: ContentMask<Pixels>,
        style: &TextStyle,
        rem: Pixels,
    ) {
        let ord = {
            let mut ords = self.ords.borrow_mut();
            let n = ords.entry((band, shut)).or_insert(0);
            *n += 1;
            *n - 1
        };
        let key = FigKey { band, shut, ord };
        let was = self.seen.borrow_mut().insert(key, text.clone());
        let mut lights = self.lights.borrow_mut();
        let mode = match (band, self.accounts.get()) {
            (Band::Accounts, m @ Mode::Change { .. }) => m,
            _ => self.mode.get(),
        };
        if let Mode::Change { at, tau, ripple } = mode
            && let Some(was) = was.filter(|w| *w != text)
        {
            let delay = if ripple {
                Duration::from_secs_f32(
                    (f32::from(bounds.top() - mask.bounds.top()) * RIPPLE_MS_PER_PX / 1e3).clamp(0., RIPPLE_MOST.as_secs_f32()),
                )
            } else {
                Duration::ZERO
            };
            let hot = if digits(&was) && !digits(&text) { Hot::Warn } else { Hot::Ink };
            lights.insert(key, Light { at: at + delay, tau, hot, layout: None });
        }
        if shut && let Some(&(_, at, tau)) = self.lines_now.borrow().iter().find(|l| l.0 == band) {
            lights.insert(key, Light { at, tau, hot: Hot::Ink, layout: None });
        }
        self.figures.borrow_mut().push(FigSite {
            key,
            text,
            bounds,
            mask,
            font: style.font(),
            size: style.font_size.to_pixels(rem),
            line: style.line_height_in_pixels(rem),
            color: style.color,
            align: style.text_align,
        });
    }

    /// The bands the arrival sweeps, in order: those on screen as it first
    /// paints.
    fn order(&self) -> Vec<Band> {
        let mut o = self.order.borrow_mut();
        o.get_or_insert_with(|| self.bands.borrow().iter().filter(|b| b.mask.bounds.intersects(&b.bounds)).map(|b| b.band).collect())
            .clone()
    }

    /// Band `k` of the arrival's sweep begins.
    fn sweep_at(arrival: Instant, k: usize) -> Instant {
        arrival + SWEEP_IN + BAND_STAGGER * (k as u32).min(STAGGER_MOST)
    }

    /// How a chart in `band`, at `bounds`, grows at `now`, if it still
    /// does: a print's, else another range's, else the arrival's.
    fn reveal(&self, band: Band, bounds: &Bounds<Pixels>, now: Instant) -> Option<Reveal> {
        let gate = if let Some(&(_, t)) = self.prints.borrow().iter().find(|p| p.0 == band) {
            Gate::Across { t0: t + PRINT_CHARTS, d: ACROSS }
        } else if let Some(t) = self.regrow.get() {
            Gate::Across { t0: t + REGROW_IN, d: ACROSS }
        } else {
            let a = self.arrival.get()?;
            let k = self.order().iter().position(|b| *b == band)?;
            let site = *self.bands.borrow().iter().find(|b| b.band == band)?;
            let w = f32::from(site.bounds.size.width).max(1.);
            Gate::Sweep {
                t0: Self::sweep_at(a, k),
                d: SWEEP,
                x0: f32::from(bounds.left() - site.bounds.left()) / w,
                xw: f32::from(bounds.size.width) / w,
            }
        };
        let r = Reveal { grow: Some(Grow { now, gate }) };
        (now < r.done_at()?).then_some(r)
    }

    /// What is still running, as of `now`: the rest forgotten.
    fn expire(&self, now: Instant) {
        if let Some(a) = self.arrival.get() {
            let n = self.order.borrow().as_ref().map_or(0, Vec::len);
            let end = Self::sweep_at(a, n.saturating_sub(1)) + SWEEP + HEAD_OUT.max(crate::chart::settle());
            if now >= end {
                self.arrival.set(None);
                *self.order.borrow_mut() = None;
            }
        }
        if self.regrow.get().is_some_and(|t| now >= t + REGROW_IN + ACROSS + crate::chart::settle()) {
            self.regrow.set(None);
        }
        let bands = self.bands.borrow();
        self.prints.borrow_mut().retain(|&(band, t)| {
            let body = bands.iter().find(|b| b.band == band).map_or(0., |b| f32::from(b.bounds.size.height) - b.head);
            now < t + print_dur(body).max(PRINT_CHARTS + ACROSS + crate::chart::settle())
        });
    }

    /// Tests: the arrival or another range still growing charts at `now`.
    #[cfg(test)]
    pub(crate) fn grows(&self, now: Instant) -> bool {
        self.expire(now);
        self.arrival.get().is_some() || self.regrow.get().is_some()
    }

    /// The motion level is now `level` (at `now`): what runs keeps to what
    /// it allows, before anything paints (NOTES: every change is a cut).
    /// Up to Full, nothing runs that Full forbids. Reduced and Off: the
    /// sweep, the regrow, prints and the comet end. Off: the lights too,
    /// and folded lines still to light, so nothing comes back with Full.
    /// Reduced: they go on its τ, and a light still to come (a read's
    /// ripple down the page) is lit at once.
    pub(crate) fn level_changed(&self, level: Level, now: Instant) {
        if level == Level::Full {
            return;
        }
        self.arrival.set(None);
        self.regrow.set(None);
        self.prints.borrow_mut().clear();
        self.reading.set(None);
        let (mut lights, mut lines) = (self.lights.borrow_mut(), self.lines.borrow_mut());
        if level == Level::Off {
            lights.clear();
            lines.clear();
            return;
        }
        for l in lights.values_mut() {
            l.at = l.at.min(now);
            l.tau = l.tau.min(LIGHT_REDUCED);
        }
        for l in lines.iter_mut() {
            l.2 = l.2.min(LIGHT_REDUCED);
        }
    }

    /// The layer's paint of Usage's effects at `now` (`tick`: the decay
    /// tick it is on, `next_tick` the one after), and when it next changes
    /// (`now` or earlier: the next frame; none: nothing runs). The layer
    /// paints only with motion on; Off let everything go as it came.
    pub(crate) fn paint(&self, window: &mut Window, cx: &mut App, now: Instant, tick: Instant, next_tick: Instant) -> Option<Instant> {
        if !self.shown.get() {
            return None;
        }
        self.expire(now);
        let p = crate::theme::palette(cx);
        let mut next: Option<Instant> = None;
        let mut want = |t: Instant| next = Some(next.map_or(t, |n: Instant| n.min(t)));
        #[cfg(test)]
        let mut log = FxPaint { at: Some(now), ..Default::default() };
        let quad = |window: &mut Window, b: Bounds<Pixels>, c: Hsla| window.paint_quad(fill(b, c));
        // The growing charts: their plot covered, painted at its reveal.
        for c in self.charts.borrow().iter() {
            if !c.mask.bounds.intersects(&c.bounds) {
                continue;
            }
            let Some(r) = self.reveal(c.band, &c.bounds, now) else { continue };
            want(now);
            window.with_content_mask(Some(c.mask), |window| {
                quad(window, c.bounds, p.canvas);
                crate::chart::paint_quads(window, &c.ink, (c.quads)(Area::of(c.bounds), r));
            });
            #[cfg(test)]
            {
                log.covers.push(p.canvas);
                log.charts.push((c.band, r.least(), r.at(0.)));
            }
        }
        // Printed bands: the cover drawn down from under the title.
        for &(band, t) in self.prints.borrow().iter() {
            let Some(b) = self.bands.borrow().iter().find(|b| b.band == band).copied() else { continue };
            // Off screen: nothing to print, no frame asked.
            if !b.mask.bounds.intersects(&b.bounds) {
                continue;
            }
            let h = f32::from(b.bounds.size.height);
            let dur = print_dur(h - b.head);
            let gone = now.saturating_duration_since(t);
            if gone >= dur {
                continue;
            }
            want(now);
            let y = b.head + (h - b.head) * ease::WRITE.sample(gone.as_secs_f32() / dur.as_secs_f32());
            let top = b.bounds.top() + px(y.round());
            let lip = mix(p.canvas, p.frame, PRINT_LIP);
            window.with_content_mask(Some(b.mask), |window| {
                quad(window, Bounds::from_corners(point(b.bounds.left(), top), b.bounds.bottom_right()), p.canvas);
                quad(window, Bounds::new(point(b.bounds.left(), top), size(b.bounds.size.width, px(1.))), lip);
            });
            #[cfg(test)]
            {
                log.covers.push(p.canvas);
                log.prints.push((band, y.round(), lip));
            }
        }
        // Lit figures: on the decay tick, a wash and the text in its light.
        {
            let figures = self.figures.borrow();
            let mut lights = self.lights.borrow_mut();
            lights.retain(|key, l| {
                let Some(f) = figures.iter().find(|f| f.key == *key) else { return false };
                // Out of sight (below the screen, scrolled off), it ages
                // unpainted and asks for nothing.
                let pad = px(WASH_PAD);
                let ground = Bounds::from_corners(f.bounds.origin - point(pad, px(0.)), f.bounds.bottom_right() + point(pad, px(0.)));
                let seen = f.mask.bounds.intersects(&ground);
                if now < l.at {
                    if seen {
                        want(l.at);
                    }
                    return true;
                }
                let k = (-tick.saturating_duration_since(l.at).as_secs_f32() / l.tau.as_secs_f32()).exp();
                if k < LIGHT_GONE {
                    return false;
                }
                if !seen {
                    return true;
                }
                want(next_tick);
                if l.layout.as_ref().is_none_or(|(t, _)| *t != f.text) {
                    let run = TextRun {
                        len: f.text.len(),
                        font: f.font.clone(),
                        color: f.color,
                        background_color: None,
                        underline: None,
                        strikethrough: None,
                    };
                    l.layout = Some((f.text.clone(), window.text_system().layout_line(&f.text, f.size, &[run], None)));
                    self.layouts.set(self.layouts.get() + 1);
                }
                let Some((_, layout)) = l.layout.as_ref() else { return false };
                let (hot, most) = match l.hot {
                    Hot::Ink => (p.ink, WASH),
                    Hot::Warn => (p.warn, WASH_WARN),
                };
                let wash = mix(p.canvas, hot, most * k);
                let color = mix(f.color, hot, k);
                window.with_content_mask(Some(f.mask), |window| {
                    quad(window, ground, wash);
                    glyphs(window, layout, f, color);
                });
                #[cfg(test)]
                {
                    log.covers.push(wash);
                    log.lights.push((*key, f.text.clone(), k, wash, color));
                }
                true
            });
        }
        // The arrival's sweep: each band on screen covered from its front
        // to its right, a lip at the front, the head on its rule.
        if let Some(a) = self.arrival.get() {
            let order = self.order();
            let bands = self.bands.borrow();
            for (k, band) in order.iter().enumerate() {
                let Some(b) = bands.iter().find(|b| b.band == *band) else { continue };
                let t = now.saturating_duration_since(Self::sweep_at(a, k));
                let before = now < Self::sweep_at(a, k);
                let out = t.saturating_sub(SWEEP);
                if out >= HEAD_OUT {
                    continue;
                }
                want(now);
                let w = f32::from(b.bounds.size.width);
                let x = if before { 0. } else { (w * ease::WRITE.sample(t.as_secs_f32() / SWEEP.as_secs_f32())).round() };
                let fade = 1. - out.as_secs_f32() / HEAD_OUT.as_secs_f32();
                let (o, rule) = (b.bounds.origin, b.bounds.top());
                window.with_content_mask(Some(b.mask), |window| {
                    if x < w {
                        quad(window, Bounds::from_corners(point(o.x + px(x), o.y), b.bounds.bottom_right()), p.canvas);
                        #[cfg(test)]
                        {
                            log.covers.push(p.canvas);
                            log.curtains.push((*band, x));
                        }
                        if !before && x > 0. {
                            let lip = mix(p.canvas, p.frame, LIP);
                            quad(window, Bounds::new(point(o.x + px(x), o.y), size(px(1.), b.bounds.size.height)), lip);
                            #[cfg(test)]
                            log.lips.push((*band, x, lip));
                        }
                    }
                    if before {
                        return;
                    }
                    for (i, level) in SWEEP_LEVELS.iter().enumerate() {
                        let right = (x - HEAD_BAND * i as f32).clamp(0., w);
                        let left = (x - HEAD_BAND * (i + 1) as f32).clamp(0., w);
                        if right <= left {
                            continue;
                        }
                        let c = mix(p.canvas, p.focus, level * fade);
                        quad(window, Bounds::new(point(o.x + px(left), rule - px(1.)), size(px(right - left), px(3.))), c);
                        #[cfg(test)]
                        log.heads.push((*band, right, c));
                    }
                });
            }
        }
        // The comet on the header's rule while the store is read; its lap
        // finished once the read lands.
        if let (Some((began, landed)), Some(r)) = (self.reading.get(), self.rule.get()) {
            let lap = LAP.as_secs_f32();
            let t = now.saturating_duration_since(began).as_secs_f32();
            let end = landed
                .map(|l| began + Duration::from_secs_f32((l.saturating_duration_since(began).as_secs_f32() / lap).ceil().max(1.) * lap));
            if end.is_some_and(|e| now >= e) {
                self.reading.set(None);
            } else {
                want(now);
                let head = (r.w + COMET_PAST) * ((t % lap) / lap);
                window.with_content_mask(Some(r.mask), |window| {
                    for (i, level) in SWEEP_LEVELS.iter().enumerate() {
                        let right = (head - COMET_BAND * i as f32).clamp(0., r.w);
                        let left = (head - COMET_BAND * (i + 1) as f32).clamp(0., r.w);
                        if right <= left {
                            continue;
                        }
                        let c = mix(p.canvas, p.focus, *level);
                        quad(window, Bounds::new(point(px(r.x + left), px(r.y - 1.)), size(px(right - left), px(3.))), c);
                        #[cfg(test)]
                        log.comet.push((left, right - left, c));
                    }
                });
            }
        }
        #[cfg(test)]
        if !log.is_empty()
            && let Some(l) = self.log.borrow_mut().as_mut()
        {
            l.push(log);
        }
        next
    }
}

/// `f`'s text from its layout, in `color`, where its element painted it.
fn glyphs(window: &mut Window, layout: &LineLayout, f: &FigSite, color: Hsla) {
    let x = match f.align {
        TextAlign::Left => f.bounds.left(),
        TextAlign::Center => f.bounds.left() + (f.bounds.size.width - layout.width) / 2.,
        TextAlign::Right => f.bounds.right() - layout.width,
    };
    let base = point(x, f.bounds.top() + (f.line - layout.ascent - layout.descent) / 2. + layout.ascent);
    for run in &layout.runs {
        for g in &run.glyphs {
            let _ = window.paint_glyph(point(base.x + g.position.x, base.y), run.font_id, g.id, layout.font_size, color);
        }
    }
}

/// A figure on the page (`text`, drawn by `el`): recorded where it paints,
/// in the style it paints in, so a change to it is lit.
pub(crate) fn lit(fx: &Rc<crate::motion::Motion>, band: Band, shut: bool, text: impl Into<SharedString>, el: Div) -> Div {
    let (fx, text) = (fx.clone(), text.into());
    el.relative().child(
        canvas(
            |_, _, _| {},
            move |b, _, window, _| {
                // The style it paints in, read (style_tests forbids setting
                // one with `.text_style()`).
                let style = Window::text_style(window);
                fx.usage.figure(band, shut, text.clone(), b, window.content_mask(), &style, window.rem_size());
            },
        )
        .absolute()
        .inset_0(),
    )
}
