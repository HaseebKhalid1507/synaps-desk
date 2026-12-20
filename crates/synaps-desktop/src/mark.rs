//! app-control's change mark (DESIGN v4.1 §4.4 "The change mark (D-C)"):
//! a cut is easy to miss, so each region an agent change touches (each
//! pane, the rail, the right panel; a landing's pane too) carries a static
//! mark for [`MARK_FOR`]:
//! - **Look.** Four corner brackets inside the region ([`brackets`]):
//!   [`THICK`] px thick, [`ARM`] px arms (a quarter of the side on a side
//!   under four arms), inset [`INSET`] px. Unlike any focus ring or
//!   selection, so it never reads as focus moving. Painted over the
//!   region's content, under the menus, the popups, the palette and the
//!   chip (`crate::beat::z::OVER`).
//! - **Colour.** The theme role `agent_mark`: the theme's agent colour,
//!   floored to 3:1 on the canvas and the chrome; never the user's accent.
//! - **Duration.** Counted from the first frame that draws the region
//!   after the change ([`Marks::frame`]); another change to the region
//!   restarts it. It ends as a cut: one frame shows it, the next doesn't.
//!   One timer per window, for the earliest end ([`Marks::due`]), and none
//!   while no mark exists.
//! - **Inert.** Paint-only quads: no hitbox, id, cursor, tooltip or
//!   listener. Showing or ending one bumps no generation and moves
//!   nothing, so it is the same at every motion level (Full, Reduced, Off).
//! - **Cost.** At most [`MOST`] (9 panes, 2 sides); nothing when no agent
//!   has changed anything. A frame allocates nothing of its own: the
//!   frame's layout is the one render computed, the marks change in
//!   place in room kept when a region is marked, and the brackets are
//!   drawn from a fixed array.

use std::time::{Duration, Instant};

use gpui_kit::{AnyElement, App, Bounds, Context, Pixels, Styled, Task, Window, canvas, fill, point, px, size};

use crate::app::AppView;
use crate::control::policy::{self, RAIL, RIGHT};
use crate::pane::PaneId;
use crate::split::Rect;

/// The most marks: one per pane, one per side.
pub(crate) const MOST: usize = crate::pane::PANES_MAX + 2;

/// How long a mark is drawn, from its first frame.
pub(crate) const MARK_FOR: Duration = Duration::from_secs(1);
/// A bracket's thickness, px.
pub(crate) const THICK: f32 = 2.;
/// A bracket's arm, px; a quarter of the side on a side under four arms.
pub(crate) const ARM: f32 = 12.;
/// The brackets' inset from the region's edge, px.
pub(crate) const INSET: f32 = 2.;

/// A region a change can mark (§3.2).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Region {
    Pane(PaneId),
    Rail,
    Right,
}

/// A window's change marks.
#[derive(Default)]
pub(crate) struct Marks {
    /// Marked, not drawn yet: each starts at the first frame drawing it.
    armed: Vec<Region>,
    /// Drawn, each until its end.
    live: Vec<(Region, Instant)>,
    /// The window's one timer, for the earliest end: a frame then.
    timer: Option<(Instant, Task<()>)>,
    /// Tests: the mark compiled out (family 2's pointer cases run with
    /// it painted and without, to the same outcomes and bounds).
    #[cfg(test)]
    pub(crate) compiled_out: bool,
}

impl Marks {
    /// An agent change to `r`: marked from the next frame that draws it,
    /// restarted if it was marked already.
    pub(crate) fn mark(&mut self, r: Region) {
        self.live.retain(|(x, _)| *x != r);
        if !self.armed.contains(&r) {
            self.armed.push(r);
        }
        // Room for each armed one to start: a frame never grows `live`.
        self.live.reserve(self.armed.len());
    }

    /// A frame at `now`: the marks ended by then go, and those armed that
    /// it draws (`drawn`: `None`, the region is gone) start. Marks of a
    /// region gone go with it.
    pub(crate) fn frame(&mut self, now: Instant, drawn: impl Fn(Region) -> Option<bool>) {
        self.live.retain(|(r, end)| *end > now && drawn(*r).is_some());
        let live = &mut self.live;
        self.armed.retain(|&r| match drawn(r) {
            Some(true) => {
                live.push((r, now + MARK_FOR));
                false
            }
            Some(false) => true,
            None => false,
        });
    }

    /// What this frame draws marked.
    pub(crate) fn shown(&self) -> impl Iterator<Item = Region> + '_ {
        self.live.iter().map(|(r, _)| *r)
    }

    /// When the earliest drawn mark ends: the window's one timer.
    pub(crate) fn due(&self) -> Option<Instant> {
        self.live.iter().map(|(_, end)| *end).min()
    }

    /// No mark, drawn or armed.
    pub(crate) fn is_empty(&self) -> bool {
        self.armed.is_empty() && self.live.is_empty()
    }
}

impl AppView {
    /// This frame's change marks, on its layout `l`: those ended go, those
    /// armed whose region this frame draws start, the timer follows the
    /// earliest end, and what is left is drawn over the panes
    /// (`crate::beat::z::OVER`: under the menus, the popups, the palette
    /// and the chip) as paint-only quads. None, and nothing computed, when
    /// no mark exists.
    pub(crate) fn marks_frame(&mut self, l: &crate::layout::Layout, cx: &mut Context<Self>) -> Option<AnyElement> {
        #[cfg(test)]
        if self.marks.compiled_out {
            return None;
        }
        if self.marks.is_empty() {
            return None;
        }
        let window = (self.width, self.height, crate::chrome::top_h(self.top_short));
        let at = |r: Region| region_at(l, window, r);
        let now = cx.background_executor().now();
        self.marks.frame(now, |r| at(r).map(|a| a.1));
        let due = self.marks.due();
        if self.marks.timer.as_ref().map(|t| t.0) != due {
            self.marks.timer = due.map(|end| {
                let wait = end.saturating_duration_since(now);
                (
                    end,
                    cx.spawn(async move |this, cx| {
                        cx.background_executor().timer(wait).await;
                        let _ = this.update(cx, |_, cx| cx.notify());
                    }),
                )
            });
        }
        let mut rects: [Option<Rect>; MOST] = [None; MOST];
        for (slot, (r, _)) in rects.iter_mut().zip(self.marks.shown().filter_map(at)) {
            *slot = Some(r);
        }
        if rects.iter().all(Option::is_none) {
            return None;
        }
        let ink = crate::theme::palette(cx).agent_mark;
        let paint = move |_: Bounds<Pixels>, _: (), window: &mut Window, _: &mut App| {
            for r in rects.iter().flatten() {
                for (x, y, w, h) in brackets(r.x, r.y, r.w, r.h) {
                    window.paint_quad(fill(Bounds::new(point(px(x), px(y)), size(px(w), px(h))), ink));
                }
            }
        };
        Some(crate::views::over_panes(canvas(|_, _, _| {}, paint).absolute().inset_0()))
    }
}

/// Region `r`'s rectangle in layout `l` of a window `(width, height,
/// top bar)`, and whether a frame of it draws the region; none: gone.
pub(crate) fn region_at(l: &crate::layout::Layout, window: (f32, f32, f32), r: Region) -> Option<(Rect, bool)> {
    match r {
        Region::Pane(id) => l.panes.iter().find(|q| q.id == id).map(|q| (q.rect, q.drawn)),
        Region::Rail => policy::side_rect(l, RAIL, window).map(|r| (r, true)),
        Region::Right => policy::side_rect(l, RIGHT, window).map(|r| (r, true)),
    }
}

/// The four corner brackets inside the rectangle `(x, y, w, h)`: eight
/// quads `(x, y, w, h)`, a horizontal and a vertical arm per corner.
pub(crate) fn brackets(x: f32, y: f32, w: f32, h: f32) -> [(f32, f32, f32, f32); 8] {
    let arm = |side: f32| (side / 4.).min(ARM);
    let (aw, ah, t, i) = (arm(w), arm(h), THICK, INSET);
    let (l, r, top, bot) = (x + i, x + w - i, y + i, y + h - i);
    [
        (l, top, aw, t),
        (l, top, t, ah),
        (r - aw, top, aw, t),
        (r - t, top, t, ah),
        (l, bot - t, aw, t),
        (l, bot - ah, t, ah),
        (r - aw, bot - t, aw, t),
        (r - t, bot - ah, t, ah),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_frame_grows_nothing_and_the_most_are_drawn() {
        let t0 = Instant::now();
        let mut m = Marks::default();
        let all: Vec<Region> =
            (0..crate::pane::PANES_MAX as u8).map(|i| Region::Pane(PaneId::nth(i))).chain([Region::Rail, Region::Right]).collect();
        assert_eq!(all.len(), MOST);
        for &r in &all {
            m.mark(r);
        }
        let room = (m.armed.capacity(), m.live.capacity());
        assert!(room.1 >= MOST, "room kept when marked: {room:?}");
        // Half drawn, then the rest, then one marked again: in place.
        m.frame(t0, |r| Some(matches!(r, Region::Pane(p) if p.index() % 2 == 0)));
        m.frame(t0, |_| Some(true));
        assert_eq!((m.armed.capacity(), m.live.capacity()), room, "no frame grew either");
        assert_eq!(m.shown().count(), MOST, "every region drawn marked");
        m.mark(Region::Rail);
        m.frame(t0, |_| Some(true));
        assert_eq!(m.shown().count(), MOST);
        assert_eq!((m.armed.capacity(), m.live.capacity()), room, "marked again: in place");
    }

    #[test]
    fn a_mark_lasts_a_second_from_its_first_frame_and_restarts() {
        let t0 = Instant::now();
        let p = Region::Pane(PaneId::nth(1));
        let mut m = Marks::default();
        assert!(m.is_empty() && m.due().is_none(), "none, no timer");
        m.mark(p);
        m.frame(t0, |_| Some(false));
        assert_eq!((m.shown().count(), m.due()), (0, None), "not drawn yet: not started");
        let t1 = t0 + Duration::from_millis(300);
        m.frame(t1, |_| Some(true));
        assert_eq!((m.shown().collect::<Vec<_>>(), m.due()), (vec![p], Some(t1 + MARK_FOR)), "from its first frame");
        m.frame(t1 + MARK_FOR - Duration::from_millis(1), |_| Some(true));
        assert_eq!(m.shown().count(), 1, "still drawn");
        m.frame(t1 + MARK_FOR, |_| Some(true));
        assert!(m.is_empty() && m.due().is_none(), "ended as a cut, and no timer");
        m.mark(p);
        m.frame(t1, |_| Some(true));
        let t2 = t1 + Duration::from_millis(500);
        m.mark(p);
        m.frame(t2, |_| Some(true));
        assert_eq!((m.shown().count(), m.due()), (1, Some(t2 + MARK_FOR)), "another change restarts it, once");
        m.frame(t2, |r| (r != p).then_some(true));
        assert!(m.is_empty(), "a region gone takes its mark");
        m.mark(Region::Rail);
        m.frame(t2, |_| None);
        assert!(m.is_empty(), "armed for a region gone: dropped");
    }

    #[test]
    fn the_brackets_sit_in_the_corners() {
        let q = brackets(10., 20., 200., 100.);
        assert_eq!(q[0], (12., 22., ARM, THICK), "top left, across");
        assert_eq!(q[1], (12., 22., THICK, ARM), "top left, down");
        assert_eq!(q[2], (208. - ARM, 22., ARM, THICK), "top right, across");
        assert_eq!(q[3], (206., 22., THICK, ARM), "top right, down");
        assert_eq!(q[4], (12., 116., ARM, THICK), "bottom left, across");
        assert_eq!(q[5], (12., 118. - ARM, THICK, ARM), "bottom left, up");
        assert_eq!(q[6], (208. - ARM, 116., ARM, THICK), "bottom right, across");
        assert_eq!(q[7], (206., 118. - ARM, THICK, ARM), "bottom right, up");
        let small = brackets(0., 0., 40., 47.);
        assert_eq!((small[0].2, small[1].3), (10., 47. / 4.), "a quarter of a side under 48 px");
        assert_eq!(brackets(0., 0., 48., 48.)[0].2, ARM, "48 px: the full arm");
    }

    /// `agent_mark` reads at 3:1 on the canvas and the chrome in every
    /// theme and accent, and is never the user's accent (`focus`).
    #[test]
    fn agent_mark_is_floored_and_never_the_accent() {
        use crate::theme::{MARK, contrast, resolve};
        for (name, raw) in crate::palettes::THEMES {
            for accent in [None, Some(0xe8132f), Some(0x2d7bff), Some(0x35f2ff)] {
                let (r, _) = resolve(&raw, accent);
                for (ground, what) in [(r.canvas, "canvas"), (r.chrome, "chrome")] {
                    assert!(contrast(r.agent_mark, ground) >= MARK - 1e-9, "{name} {accent:?}: agent_mark on the {what}");
                }
                if accent.is_some() {
                    assert_ne!(r.agent_mark, r.focus, "{name} {accent:?}: agent_mark is not the accent");
                }
            }
        }
    }
}
