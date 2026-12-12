//! The image viewer's zoom (Haseeb 2026-12-12: "i want to be able to zoom
//! images"): one image tab's zoom and pan, as numbers. The viewer
//! ([`crate::images`]) draws it and takes its input; this is std alone, so
//! its tests build on their own (`rustc --edition 2024 --test zoom.rs`).
//!
//! An image `img` (its pixels) is drawn in a viewport `port` (logical px) at
//! a scale (logical px an image px: 1 is 100%), the image point `centre` at
//! the viewport's middle. **Fit** is a mode, not a scale: the whole image
//! inside the viewport less its padding, never scaled up, at whatever size
//! the pane is. Scales run from Fit's or [`FLOOR`] (the smaller) to [`MAX`];
//! on an axis the image is bigger than the viewport, it covers it (it can't
//! be dragged away); on one it is not, it is centred.

use std::time::{Duration, Instant};

/// The most it is scaled up: 16× its pixels.
pub(crate) const MAX: f32 = 16.;
/// The least it is scaled to, unless Fit is less: 10%.
pub(crate) const FLOOR: f32 = 0.1;
/// A notch's or a key's step, each way.
pub(crate) const STEP: f32 = 1.25;
/// A wheel's notch in lines: 3 on Linux and Windows (X11's valuator
/// increment, Wayland's `value120`, `WHEEL_DELTA`:
/// [`crate::scroll::WHEEL_QUANTUM`]), 1 on macOS (AppKit's line deltas).
pub(crate) const NOTCH_LINES: f32 = if cfg!(target_os = "macos") { 1. } else { 3. };
/// A precise device's (a pad's) Ctrl/Cmd+scroll this long zooms a step:
/// a notch's 3 lines of 20 px.
pub(crate) const NOTCH_PX: f32 = 60.;
/// An arrow key pans this share of the viewport.
pub(crate) const KEY_PAN: f32 = 0.125;
/// A step's ease (a key, a notch, a double-click, the readout), on
/// `motion::ease::OUT`; a pinch and a drag follow the hand, no ease.
pub(crate) const EASE: Duration = Duration::from_millis(140);
/// A scale this long unchanged has settled: its decode box moves then
/// (one decode for a run of notches, none a frame).
pub(crate) const SETTLE: Duration = Duration::from_millis(200);

/// How a platform's pinch events carry the gesture's own scale (1 as it
/// begins: [`View::pinched`]). GPUI's X11 and Wayland backends send each
/// event's change in it (`new − last`). AppKit's magnification is the
/// event's own factor less 1 (Apple's example sizes by `magnification + 1`
/// an event; GPUI passes it through), and so is Windows' (Direct
/// Manipulation): `new / last − 1` (Shady #174 R2-P2-02).
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Pinch {
    Sum,
    Ratio,
}

impl Pinch {
    /// This platform's.
    pub(crate) const NATIVE: Pinch = Pinch::of(std::env::consts::OS);

    /// Platform `os`'s ([`std::env::consts::OS`]'s names).
    pub(crate) const fn of(os: &str) -> Pinch {
        match os.as_bytes() {
            b"macos" | b"windows" => Pinch::Ratio,
            _ => Pinch::Sum,
        }
    }

    /// The gesture's scale `was`, after an event's `d`.
    pub(crate) fn next(self, was: f32, d: f32) -> f32 {
        match self {
            Pinch::Sum => was + d,
            Pinch::Ratio => was * (1. + d),
        }
    }
}

/// Where an image tab's zoom rests: a scale (`None`: Fit) and the image
/// point at the viewport's middle (image px; Fit's is the image's middle).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Zoom {
    pub scale: Option<f32>,
    pub centre: (f32, f32),
}

impl Zoom {
    pub(crate) const FIT: Zoom = Zoom { scale: None, centre: (0., 0.) };

    pub(crate) fn is_fit(&self) -> bool {
        self.scale.is_none()
    }
}

/// Where an image is drawn: its top-left in the viewport (logical px) and
/// its scale.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Placed {
    pub origin: (f32, f32),
    pub scale: f32,
}

impl Placed {
    /// The image point (image px) drawn under viewport point `q`.
    pub(crate) fn at(&self, q: (f32, f32)) -> (f32, f32) {
        ((q.0 - self.origin.0) / self.scale, (q.1 - self.origin.1) / self.scale)
    }
}

/// Where one image is drawn: its size (image px), the viewport's (logical
/// px), and Fit's scale there (the viewer's own, its padding's:
/// [`crate::images::fit_scale`], each way's least before any rounding; at
/// rest at Fit it is drawn [`crate::images::fit`]'s whole pixels of it,
/// under a pixel off each way).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Room {
    pub img: (f32, f32),
    pub port: (f32, f32),
    pub fit: f32,
}

impl Room {
    /// The least scale here: Fit's, or [`FLOOR`] if that is less.
    pub(crate) fn floor(&self) -> f32 {
        self.fit.min(FLOOR)
    }

    /// `z`'s scale here (Fit's at Fit), held in range.
    pub(crate) fn scale(&self, z: Zoom) -> f32 {
        z.scale.map_or(self.fit, |s| s.clamp(self.floor(), MAX))
    }

    /// The centre `c` at scale `s` held in bounds: on each axis the image
    /// is bigger than the viewport its edges stay outside it; on one it is
    /// not, it is centred.
    pub(crate) fn clamp(&self, s: f32, c: (f32, f32)) -> (f32, f32) {
        (axis(c.0, s, self.img.0, self.port.0), axis(c.1, s, self.img.1, self.port.1))
    }

    /// Where `z` draws the image here.
    pub(crate) fn place(&self, z: Zoom) -> Placed {
        let s = self.scale(z);
        let c = match z.scale {
            None => (self.img.0 / 2., self.img.1 / 2.),
            Some(_) => self.clamp(s, z.centre),
        };
        Placed { origin: (self.port.0 / 2. - c.0 * s, self.port.1 / 2. - c.1 * s), scale: s }
    }

    /// What is drawn at `p` as a zoom (a scale, not Fit), its centre as
    /// drawn (not held in bounds).
    pub(crate) fn unplace(&self, p: Placed) -> Zoom {
        let s = p.scale.max(f32::MIN_POSITIVE);
        Zoom { scale: Some(p.scale), centre: ((self.port.0 / 2. - p.origin.0) / s, (self.port.1 / 2. - p.origin.1) / s) }
    }

    /// The image point (image px) under viewport point `q` as `z` draws it.
    #[cfg(test)]
    pub(crate) fn at(&self, z: Zoom, q: (f32, f32)) -> (f32, f32) {
        self.place(z).at(q)
    }

    /// `z` at scale `to` (`None`: Fit), the image point under viewport point
    /// `q` kept under it as far as the bounds let it (input goes by
    /// [`View::zoom_to`], from where it is drawn).
    #[cfg(test)]
    pub(crate) fn zoom_to(&self, z: Zoom, to: Option<f32>, q: (f32, f32)) -> Zoom {
        self.keep(self.at(z, q), to, q)
    }

    /// At scale `to` (`None`: Fit), image point `p` under viewport point
    /// `q`, as far as the bounds let it.
    pub(crate) fn keep(&self, p: (f32, f32), to: Option<f32>, q: (f32, f32)) -> Zoom {
        let Some(s) = to.map(|s| s.clamp(self.floor(), MAX)) else { return Zoom::FIT };
        let c = (p.0 - (q.0 - self.port.0 / 2.) / s, p.1 - (q.1 - self.port.1 / 2.) / s);
        Zoom { scale: Some(s), centre: self.clamp(s, c) }
    }

    /// Scale `s` stepped `n` notches ([`STEP`] each; in for `n` > 0), held
    /// in range and stopping at the first of Fit and 100% it passes on the
    /// way (`None`: Fit).
    pub(crate) fn stepped(&self, s: f32, n: f32) -> Option<f32> {
        let to = (s * STEP.powf(n)).clamp(self.floor(), MAX);
        let passed = |m: f32| if to > s { m > s && m <= to } else { m < s && m >= to };
        let stop = [self.fit, 1.].into_iter().filter(|&m| passed(m)).min_by(|a, b| (a - s).abs().total_cmp(&(b - s).abs()));
        let to = stop.unwrap_or(to);
        (to != self.fit).then_some(to)
    }

    /// `z` with the image moved `d` (logical px) in the viewport, held in
    /// bounds. Fit stays.
    pub(crate) fn pan(&self, z: Zoom, d: (f32, f32)) -> Zoom {
        let Some(s) = z.scale else { return z };
        let s = s.clamp(self.floor(), MAX);
        let c = self.clamp(s, z.centre);
        Zoom { scale: Some(s), centre: self.clamp(s, (c.0 - d.0 / s, c.1 - d.1 / s)) }
    }

    /// The image is bigger than the viewport on an axis at `z` (it pans).
    pub(crate) fn pans(&self, z: Zoom) -> bool {
        let s = self.scale(z);
        z.scale.is_some() && (self.img.0 * s > self.port.0 || self.img.1 * s > self.port.1)
    }

    /// The middle of the viewport (keys and the readout zoom about it).
    pub(crate) fn middle(&self) -> (f32, f32) {
        (self.port.0 / 2., self.port.1 / 2.)
    }

    /// The readout: `Fit · 63%`, `125%`.
    pub(crate) fn words(&self, z: Zoom) -> String {
        let pct = (self.scale(z) * 100.).round();
        if z.is_fit() { format!("Fit · {pct}%") } else { format!("{pct}%") }
    }
}

/// One axis's centre at scale `s`: the image (`img` px) covers the viewport
/// (`port` px) if it is bigger, else is centred.
fn axis(c: f32, s: f32, img: f32, port: f32) -> f32 {
    let half = port / (2. * s);
    if img * s <= port { img / 2. } else { c.clamp(half, img - half) }
}

/// `a` and `b` mixed at `t` (0: `a`, 1: `b`): their origins and scales
/// together, so any point both draw in one place stays there all the way
/// (the cursor's under a zoom about it).
pub(crate) fn mix(a: Placed, b: Placed, t: f32) -> Placed {
    let l = |x: f32, y: f32| x + (y - x) * t;
    Placed { origin: (l(a.origin.0, b.origin.0), l(a.origin.1, b.origin.1)), scale: l(a.scale, b.scale) }
}

/// One image tab's zoom as its viewer keeps it ([`crate::tabs::ImageTab`]):
/// where it rests, where it eases from, the decode box it draws with, and
/// what the last frame drew. Kept with the tab while it is open (its tab
/// switched away and back, moved to another pane); a tab opened again
/// starts at Fit.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct View {
    /// Where input put it.
    pub zoom: Zoom,
    /// Easing there (a step: a key, a notch, a double-click): from where it
    /// was drawn, since then.
    pub from: Option<(Placed, Instant)>,
    /// Its scale moved and has not settled: its decode box holds.
    pub settling: bool,
    /// The box it is decoded for (device px), as last asked.
    pub held: Option<(u32, u32)>,
    /// What the last frame drew: where, in what room (none: its size not
    /// known yet, nothing zooms).
    pub drawn: Placed,
    pub room: Option<Room>,
    /// A left drag under way: the pointer's last place (window px).
    pub grab: Option<(f32, f32)>,
    /// A pinch under way: the scale it began at, and the gesture's own
    /// scale since (1 as it began).
    pub pinch: Option<(f32, f32)>,
}

impl View {
    /// Where it is drawn now: at rest, where it rests; easing, where the
    /// last frame drew it, as it drew it (input goes on from what the hand
    /// sees). An ease from a centred Fit to a scale held at an edge passes
    /// places no rest has, a margin over the image as it grows: held in
    /// bounds again, the point read there is another (Shady #174 R2-P2-01).
    pub(crate) fn shown(&self, room: &Room) -> Placed {
        if self.from.is_some() { self.drawn } else { room.place(self.zoom) }
    }

    /// At scale `to` (`None`: Fit), the image point drawn under viewport
    /// point `q` now kept under it, as far as the bounds let it: only where
    /// it goes is held in them.
    pub(crate) fn zoom_to(&self, room: &Room, to: Option<f32>, q: (f32, f32)) -> Zoom {
        room.keep(self.shown(room).at(q), to, q)
    }

    /// `n` notches ([`Room::stepped`]) about viewport point `q` (a key, a
    /// wheel's notch): the scale from where input put it (notches add up
    /// while one eases), about the point drawn under `q` now (the one the
    /// pointer is on, Shady #174 P2-02).
    pub(crate) fn step(&self, room: &Room, n: f32, q: (f32, f32)) -> Zoom {
        self.zoom_to(room, room.stepped(room.scale(self.zoom), n), q)
    }

    /// Fit ↔ 100% (a double-click, the readout): from Fit (or on the way
    /// there) 100% about the point drawn under `q` now, else Fit.
    pub(crate) fn toggle(&self, room: &Room, q: (f32, f32)) -> Zoom {
        if self.zoom.is_fit() { self.zoom_to(room, Some(1.), q) } else { Zoom::FIT }
    }

    /// The scale drawn now times `k` (a pad's Ctrl+scroll: no stop at Fit
    /// or 100%) about viewport point `q`.
    pub(crate) fn scaled(&self, room: &Room, k: f32, q: (f32, f32)) -> Zoom {
        self.zoom_to(room, Some(self.shown(room).scale * k), q)
    }

    /// The image moved `d` (logical px) from where it is drawn now (a
    /// drag, a pad's scroll), held in bounds. Fit at rest stays.
    pub(crate) fn panned(&self, room: &Room, d: (f32, f32)) -> Zoom {
        if self.from.is_none() {
            return room.pan(self.zoom, d);
        }
        let s = self.drawn.scale.clamp(room.floor(), MAX);
        let c = room.unplace(self.drawn).centre;
        Zoom { scale: Some(s), centre: room.clamp(s, (c.0 - d.0 / s, c.1 - d.1 / s)) }
    }

    /// A pinch's event (`d`, as `how` carries it) about `q`: the scale the
    /// gesture began at times its own since, about the point drawn under
    /// `q`. However many events it takes, the hand's scale is the zoom's:
    /// back where it began, back to the scale it began at (Shady #174
    /// P2-01). Its first event begins it.
    pub(crate) fn pinched(&mut self, room: &Room, how: Pinch, d: f32, q: (f32, f32)) -> Zoom {
        let (from, hand) = self.pinch.unwrap_or((self.shown(room).scale, 1.));
        let hand = how.next(hand, d);
        self.pinch = Some((from, hand));
        self.zoom_to(room, Some(from * hand), q)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A 2000×1000 image in an 800×600 viewport, Fit 0.3 (as the viewer's
    /// padding would make it): drawn at (100, 150), 600×300.
    fn room() -> Room {
        Room { img: (2000., 1000.), port: (800., 600.), fit: 0.3 }
    }

    fn near(a: (f32, f32), b: (f32, f32)) -> bool {
        (a.0 - b.0).abs() < 1e-3 && (a.1 - b.1).abs() < 1e-3
    }

    /// At rest at `z`.
    fn rest(z: Zoom) -> View {
        View { zoom: z, ..View::default() }
    }

    /// The image point under viewport point `q` where `p` draws it.
    fn under(p: Placed, q: (f32, f32)) -> (f32, f32) {
        ((q.0 - p.origin.0) / p.scale, (q.1 - p.origin.1) / p.scale)
    }

    #[test]
    fn a_zoom_keeps_the_point_under_the_cursor() {
        let r = room();
        // Points of the image whose zoom about them needs no clamping.
        for q in [(400., 300.), (300., 260.), (520., 330.), (250., 320.)] {
            let fit = Zoom::FIT;
            let to = r.zoom_to(fit, Some(1.), q);
            assert!(near(r.at(fit, q), r.at(to, q)), "Fit → 100% about {q:?}: {:?} → {:?}", r.at(fit, q), r.at(to, q));
            assert_eq!(to.scale, Some(1.));
            // Steps in and out about it, within bounds.
            let mut z = to;
            for n in [1., 1., -1., 2., -1.] {
                let p = r.at(z, q);
                z = rest(z).step(&r, n, q);
                assert!(near(r.at(z, q), p), "a step of {n} about {q:?}: {p:?} → {:?}", r.at(z, q));
            }
            let p = r.at(z, q);
            let pinched = rest(z).scaled(&r, 1.37, q);
            assert!(near(r.at(pinched, q), p), "a pinch about {q:?}");
            assert!((r.scale(pinched) - r.scale(z) * 1.37).abs() < 1e-4);
        }
        // About a point near an edge: the image's edge stays at the
        // viewport's (it can't come away), the rest as near as it can.
        let z = r.zoom_to(Zoom::FIT, Some(1.), (110., 160.));
        assert_eq!(r.place(z).origin, (0., 0.), "its top-left corner at the viewport's");
    }

    #[test]
    fn scales_are_held_in_range() {
        let r = room();
        assert_eq!(r.scale(rest(Zoom::FIT).scaled(&r, 1000., r.middle())), MAX, "at most 16×");
        assert_eq!(r.scale(r.zoom_to(Zoom::FIT, Some(0.001), r.middle())), FLOOR, "at least 10% (Fit is more)");
        // Fit less than 10%: Fit is the floor.
        let big = Room { img: (8000., 8000.), port: (500., 500.), fit: 0.05 };
        assert_eq!(big.floor(), 0.05);
        assert_eq!(big.scale(big.zoom_to(Zoom::FIT, Some(0.001), big.middle())), 0.05);
        assert_eq!(big.stepped(0.05, -1.), None, "out from Fit at the floor: Fit");
        assert_eq!(r.stepped(MAX, 1.), Some(MAX), "in at the top: the top");
        // A scale held anywhere else (a resize moved Fit) draws in range.
        assert_eq!(r.scale(Zoom { scale: Some(99.), centre: (0., 0.) }), MAX);
        assert_eq!(r.scale(Zoom { scale: Some(0.), centre: (0., 0.) }), FLOOR);
    }

    #[test]
    fn a_pan_stays_in_bounds_and_a_small_image_centred() {
        let r = room();
        let z = r.zoom_to(Zoom::FIT, Some(1.), r.middle());
        for d in [(1e6, 0.), (-1e6, 0.), (0., 1e6), (0., -1e6), (1e6, -1e6)] {
            let p = r.place(r.pan(z, d));
            assert!(p.origin.0 <= 0. && p.origin.0 + 2000. >= 800., "covers across: {p:?}");
            assert!(p.origin.1 <= 0. && p.origin.1 + 1000. >= 600., "covers down: {p:?}");
        }
        let left = r.place(r.pan(z, (1e6, 0.)));
        assert_eq!(left.origin.0, 0., "dragged right as far as it goes: its left edge at the viewport's");
        let right = r.place(r.pan(z, (-1e6, 0.)));
        assert_eq!(right.origin.0, 800. - 2000., "its right edge at the viewport's");
        // A pan moves it by the drag, 1:1, at any scale.
        for s in [1., 2.5] {
            let z = r.zoom_to(Zoom::FIT, Some(s), r.middle());
            let moved = r.place(r.pan(z, (30., -20.)));
            let was = r.place(z);
            assert!(near(moved.origin, (was.origin.0 + 30., was.origin.1 - 20.)), "at {s}: {was:?} → {moved:?}");
        }
        // At 0.5 it is 1000×500: wider than 800, not taller than 600.
        let half = r.zoom_to(Zoom::FIT, Some(0.5), (0., 0.));
        let p = r.place(r.pan(half, (0., 1e6)));
        assert_eq!(p.origin.1, (600. - 500.) / 2., "centred down");
        assert!(r.pans(half), "it pans across");
        let small = r.zoom_to(Zoom::FIT, Some(0.35), (0., 0.));
        assert!(!r.pans(small));
        assert_eq!(r.place(r.pan(small, (500., 500.))), r.place(small), "smaller than the viewport: it stays centred");
        assert_eq!(r.pan(Zoom::FIT, (40., 40.)), Zoom::FIT, "Fit doesn't pan");
        assert!(!r.pans(Zoom::FIT));
        // Exactly the viewport's size: it doesn't pan; a pixel more, it does.
        assert!(!r.pans(r.zoom_to(Zoom::FIT, Some(0.4), r.middle())), "800 across in 800");
        assert!(r.pans(r.zoom_to(Zoom::FIT, Some(0.4005), r.middle())));
        let tall = Room { img: (500., 2000.), port: (800., 600.), fit: 0.27 };
        assert!(tall.pans(tall.zoom_to(Zoom::FIT, Some(1.), tall.middle())), "taller than its pane: it pans down");
        assert!(!tall.pans(tall.zoom_to(Zoom::FIT, Some(0.3), tall.middle())), "600 down in 600");
        let fit = r.place(Zoom::FIT);
        assert_eq!(fit.origin, ((800. - 600.) / 2., (600. - 300.) / 2.), "Fit centred");
    }

    #[test]
    fn steps_stop_at_fit_and_100() {
        let r = Room { img: (2000., 1000.), port: (1300., 700.), fit: 0.63 };
        let mut s = r.fit;
        let mut seen = Vec::new();
        for _ in 0..3 {
            s = r.stepped(s, 1.).expect("a scale");
            seen.push(s);
        }
        assert!((seen[0] - 0.7875).abs() < 1e-5 && (seen[1] - 0.984_375).abs() < 1e-5, "{seen:?}");
        assert_eq!(seen[2], 1., "100% on the way: it stops there");
        assert!((r.stepped(1., 1.).unwrap() - 1.25).abs() < 1e-6, "then on");
        assert!((r.stepped(1., -1.).unwrap() - 0.8).abs() < 1e-6);
        assert!((r.stepped(0.8, -1.).unwrap() - 0.64).abs() < 1e-6);
        assert_eq!(r.stepped(0.64, -1.), None, "Fit on the way: Fit");
        assert!((r.stepped(0.63, -1.).unwrap() - 0.504).abs() < 1e-6, "out from Fit: under it");
        assert_eq!(r.stepped(0.504, 1.), None, "back in: Fit");
        assert_eq!(r.stepped(0.9, 3.), Some(1.), "the first stop passed, however far");
        // Down past both: 100% first; up past both: Fit first.
        let low = Room { fit: 0.8, ..r };
        assert_eq!(low.stepped(1.2, -4.), Some(1.), "down from 120%: 100% before Fit");
        assert_eq!(low.stepped(0.5, 4.), None, "up from 50%: Fit before 100%");
        assert_eq!(low.stepped(1., 0.), Some(1.), "no step: where it was");
        assert!((r.stepped(2., 0.5).unwrap() - 2. * 1.25f32.sqrt()).abs() < 1e-5, "a part of a notch");
        // A small image's Fit is 100%: out from it, under; back, Fit.
        let small = Room { img: (300., 200.), port: (800., 600.), fit: 1. };
        assert_eq!(small.stepped(0.8, 1.), None);
        assert_eq!(small.stepped(1., 1.), Some(1.25));
        assert_eq!(small.words(Zoom::FIT), "Fit · 100%");
    }

    #[test]
    fn fit_and_100_toggle() {
        let r = room();
        let q = (220., 380.);
        let full = rest(Zoom::FIT).toggle(&r, q);
        assert_eq!(full.scale, Some(1.));
        assert!(near(r.at(full, q), r.at(Zoom::FIT, q)), "about the click");
        assert_eq!(rest(full).toggle(&r, q), Zoom::FIT);
        assert_eq!(rest(r.zoom_to(Zoom::FIT, Some(4.), q)).toggle(&r, q), Zoom::FIT, "any scale: back to Fit");
        assert_eq!(r.words(Zoom::FIT), "Fit · 30%");
        assert_eq!(r.words(full), "100%");
        assert_eq!(r.words(r.zoom_to(Zoom::FIT, Some(1.25), q)), "125%");
    }

    #[test]
    fn an_easing_keeps_its_anchor_all_the_way() {
        let r = room();
        let q = (300., 260.);
        let (a, b) = (Zoom::FIT, r.zoom_to(Zoom::FIT, Some(2.), q));
        let (pa, pb) = (r.place(a), r.place(b));
        assert_eq!(mix(pa, pb, 0.), pa);
        assert_eq!(mix(pa, pb, 1.), pb);
        let p = r.at(a, q);
        for t in [0.1, 0.25, 0.5, 0.9] {
            let m = mix(pa, pb, t);
            let under = ((q.0 - m.origin.0) / m.scale, (q.1 - m.origin.1) / m.scale);
            assert!(near(under, p), "at {t}: {under:?} for {p:?}");
            assert!(m.scale > pa.scale && m.scale < pb.scale);
        }
        // Where it is drawn, as a zoom: the same place.
        let m = mix(pa, pb, 0.4);
        let z = r.unplace(m);
        let back = r.place(z);
        assert!(near(back.origin, m.origin) && (back.scale - m.scale).abs() < 1e-6, "{m:?} → {z:?} → {back:?}");
    }

    #[test]
    fn a_gesture_goes_on_from_where_it_is_drawn() {
        let r = room();
        let z = r.zoom_to(Zoom::FIT, Some(2.), (300., 260.));
        let at_rest = View { zoom: z, ..View::default() };
        assert_eq!(at_rest.shown(&r), r.place(z), "at rest: where it rests");
        let drawn = mix(r.place(Zoom::FIT), r.place(z), 0.5);
        let easing = View { zoom: z, from: Some((r.place(Zoom::FIT), Instant::now())), drawn, ..View::default() };
        assert_eq!(easing.shown(&r), drawn, "easing: where it is drawn");
    }

    #[test]
    fn a_resize_keeps_the_middle_and_fit() {
        let r = room();
        let z = r.zoom_to(Zoom::FIT, Some(2.), (600., 200.));
        let mid = r.at(z, r.middle());
        let wider = Room { port: (1000., 700.), fit: 0.4, ..r };
        assert!(near(wider.at(z, wider.middle()), mid), "the point in the middle stays there");
        assert_eq!(wider.scale(z), 2.);
        let fit = wider.place(Zoom::FIT);
        assert_eq!((fit.scale, fit.origin), (0.4, ((1000. - 800.) / 2., (700. - 400.) / 2.)), "Fit is the new pane's");
        // Narrowed so the middle would show past the edge: held in bounds.
        let z = r.pan(r.zoom_to(Zoom::FIT, Some(1.), r.middle()), (-1e6, 0.));
        let wide = Room { port: (1600., 600.), ..r };
        let p = wide.place(z);
        assert_eq!(p.origin.0 + 2000., 1600., "its right edge at the viewport's");
    }

    #[test]
    fn a_step_while_one_eases_keeps_the_point_drawn_under_the_pointer() {
        // Shady #174 P2-02: at 100%, a notch in about x 300; half way
        // there, the pointer at x 600, a notch again.
        let r = room();
        let one = r.zoom_to(Zoom::FIT, Some(1.), r.middle());
        let first = rest(one).step(&r, 1., (300., 300.));
        let drawn = mix(r.place(one), r.place(first), 0.5);
        let v = View { zoom: first, from: Some((r.place(one), Instant::now())), drawn, ..View::default() };
        let q = (600., 300.);
        let p = under(drawn, q);
        let second = v.step(&r, 1., q);
        assert!((r.scale(second) - 1.5625).abs() < 1e-6, "notches add up from where input put it: {second:?}");
        for t in [0., 0.25, 0.5, 0.75, 1.] {
            let m = mix(drawn, r.place(second), t);
            assert!(near(under(m, q), p), "at {t}: {:?} for {p:?}, the point drawn under it", under(m, q));
        }
        // On its way to Fit, a double-click: 100% about the point drawn
        // under it, not Fit's.
        let to_fit = View {
            zoom: Zoom::FIT,
            from: Some((r.place(second), Instant::now())),
            drawn: mix(r.place(second), r.place(Zoom::FIT), 0.5),
            ..v
        };
        let q = (500., 320.);
        let back = to_fit.toggle(&r, q);
        assert_eq!(back.scale, Some(1.));
        assert!(near(r.at(back, q), under(to_fit.drawn, q)), "{:?} for {:?}", r.at(back, q), under(to_fit.drawn, q));
        // At rest, the point under it is where it rests.
        assert_eq!(rest(one).step(&r, 1., q), r.zoom_to(one, Some(1.25), q));
        assert_eq!(rest(Zoom::FIT).toggle(&r, q), r.zoom_to(Zoom::FIT, Some(1.), q));
    }

    /// A gesture's own scales `hand` (from 1) as `how`'s events carry them.
    fn events(how: Pinch, hand: &[f32]) -> Vec<f32> {
        let mut last = 1.;
        hand.iter()
            .map(|&h| {
                let d = match how {
                    Pinch::Sum => h - last,
                    Pinch::Ratio => h / last - 1.,
                };
                last = h;
                d
            })
            .collect()
    }

    #[test]
    fn a_pinch_follows_its_gesture_however_its_events_come() {
        // Shady #174 P2-01: X11's and Wayland's events (the change in the
        // gesture's own scale) and Windows' (its ratio, less 1).
        let r = room();
        let q = (420., 310.);
        for how in [Pinch::Sum, Pinch::Ratio] {
            let from = |s: f32| rest(r.zoom_to(Zoom::FIT, Some(s), r.middle()));
            let pinch = |mut v: View, hand: &[f32]| {
                for d in events(how, hand) {
                    v.zoom = v.pinched(&r, how, d, q);
                }
                v.pinch = None;
                v
            };
            let one = from(1.);
            let once = pinch(one, &[1.5]);
            let twice = pinch(one, &[1.25, 1.5]);
            assert!((r.scale(once.zoom) - 1.5).abs() < 1e-5, "{how:?}: {:?}", once.zoom);
            assert!((r.scale(twice.zoom) - 1.5).abs() < 1e-5, "{how:?}: in two events, the same: {:?}", twice.zoom);
            assert!(near(r.at(twice.zoom, q), r.at(one.zoom, q)), "{how:?}: about the hand");
            let back = pinch(one, &[1.25, 1.5, 1.25, 1.]);
            assert!((r.scale(back.zoom) - 1.).abs() < 1e-5, "{how:?}: out and back, where it began: {:?}", back.zoom);
            assert!(near(r.at(back.zoom, q), r.at(one.zoom, q)), "{how:?}: the point under the hand too");
            // Past the most and back: where it began.
            let eight = from(8.);
            let over = pinch(eight, &[1.5, 3., 1.5, 1.]);
            assert!((r.scale(over.zoom) - 8.).abs() < 1e-4, "{how:?}: {:?}", over.zoom);
            // A new gesture: its own 1 at the scale it begins at.
            let again = pinch(once, &[1.25, 1.5]);
            assert!((r.scale(again.zoom) - 2.25).abs() < 1e-4, "{how:?}: {:?}", again.zoom);
        }
    }

    fn nearly(a: (f32, f32), b: (f32, f32)) -> bool {
        (a.0 - b.0).abs() < 1e-2 && (a.1 - b.1).abs() < 1e-2
    }

    #[test]
    fn an_ease_from_fit_keeps_the_point_drawn_over_its_margin() {
        // Shady #174 R2-P2-01: a 2000×2000 image in an 800×632 viewport
        // (Fit 0.3, at (100, 16)), a double-click at (110, 316) to 100%
        // (held at the edge: (0, −684)); half way there (0.65 at (50, −334),
        // a margin no rest has), a notch in about the same point. Held in
        // bounds before it was read, the point under the pointer was
        // (169.23, 1000), not (92.31, 1000): the notch moved it 96 px.
        let r = Room { img: (2000., 2000.), port: (800., 632.), fit: 0.3 };
        let q = (110., 316.);
        let fit = r.place(Zoom::FIT);
        assert_eq!(fit, Placed { origin: (100., 16.), scale: 0.3 });
        let one = rest(Zoom::FIT).toggle(&r, q);
        assert!(nearly(r.place(one).origin, (0., -684.)) && one.scale == Some(1.), "held at the edge: {one:?}");
        let drawn = mix(fit, r.place(one), 0.5);
        assert!(nearly(drawn.origin, (50., -334.)) && (drawn.scale - 0.65).abs() < 1e-6, "{drawn:?}");
        let v = View { zoom: one, from: Some((fit, Instant::now())), drawn, ..View::default() };
        let p = under(drawn, q);
        assert!(nearly(p, (1200. / 13., 1000.)), "{p:?}");
        let notch = v.step(&r, 1., q);
        assert_eq!(notch.scale, Some(1.25));
        let to = r.place(notch);
        assert!(nearly(to.origin, (-70. / 13., -934.)), "the point drawn under it kept: {:?}", to.origin);
        for t in [0., 0.25, 0.5, 0.75, 1.] {
            assert!(nearly(under(mix(drawn, to, t), q), p), "at {t}: {:?} for {p:?}", under(mix(drawn, to, t), q));
        }
        // Drawn there on its way back to Fit: a double-click, a pad's
        // Ctrl+scroll and a pinch keep the point drawn under them; a drag
        // moves it from where it is drawn.
        let back = View { zoom: Zoom::FIT, from: Some((r.place(one), Instant::now())), ..v };
        let q = (300., 316.);
        let p = under(drawn, q);
        let full = back.toggle(&r, q);
        assert_eq!(full.scale, Some(1.));
        assert!(nearly(r.at(full, q), p), "a double-click: {:?} for {p:?}", r.at(full, q));
        let pad = back.scaled(&r, 1.25, q);
        assert!((r.scale(pad) - 0.8125).abs() < 1e-6 && nearly(r.at(pad, q), p), "a pad: {:?} for {p:?}", r.at(pad, q));
        let pinch = { back }.pinched(&r, Pinch::Sum, 0.25, q);
        assert!((r.scale(pinch) - 0.8125).abs() < 1e-6 && nearly(r.at(pinch, q), p), "a pinch: {:?} for {p:?}", r.at(pinch, q));
        let dragged = r.place(back.panned(&r, (-80., 30.)));
        assert!(nearly(dragged.origin, (-30., -304.)) && dragged.scale == drawn.scale, "a drag: {dragged:?}");
    }

    #[test]
    fn a_platform_s_pinch_is_read_as_it_sends_it() {
        // Shady #174 R2-P2-02: AppKit's magnification is an event's factor
        // less 1 (Apple's own example sizes by `magnification + 1` each
        // event), as Windows' is; X11's and Wayland's, the change in the
        // gesture's scale.
        assert_eq!(Pinch::of("macos"), Pinch::Ratio);
        assert_eq!(Pinch::of("windows"), Pinch::Ratio);
        assert_eq!(Pinch::of("linux"), Pinch::Sum);
        assert_eq!(Pinch::of("freebsd"), Pinch::Sum);
        assert_eq!(Pinch::NATIVE, Pinch::of(std::env::consts::OS));
        // His sequence at 100%: factors 1.25, 1.2, 5/6 and 0.8 (their
        // product 1), the gesture 1 → 1.25 → 1.5 → 1.25 → 1. Summed it
        // ended at 108.33%.
        let r = room();
        let q = r.middle();
        let mut v = rest(r.zoom_to(Zoom::FIT, Some(1.), q));
        let mut seen = vec![];
        for d in [0.25, 0.2, -1. / 6., -0.2] {
            v.zoom = v.pinched(&r, Pinch::of("macos"), d, q);
            seen.push(r.scale(v.zoom));
        }
        let want = [1.25, 1.5, 1.25, 1.];
        assert!(seen.iter().zip(want).all(|(s, w)| (s - w).abs() < 1e-5), "{seen:?} for {want:?}");
    }
}
