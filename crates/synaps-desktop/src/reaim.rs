//! app-control's re-aim (DESIGN v4.1 §4.4 "Re-aim, by presented
//! generation"; I7: no press activates a control in a region an agent
//! changed until the region is re-aimed).
//!
//! - **Unpointed.** Each region (each pane, the rail, the right panel) an
//!   agent change touches, landings included, takes the window's next
//!   generation and is unpointed ([`Aims::unpoint`]): the same regions,
//!   at the same moments, as the change mark (`crate::mark`). A later
//!   agent change unpoints it again.
//! - **Drawn.** A frame's paint records each unpointed region it draws:
//!   its generation, its rectangle, when, and whether anything in it still
//!   moves ([`record`]). GPUI draws and presents in one frame callback
//!   (F29), so input handled after that paint comes after that frame was
//!   presented. The first frame that shows a generation with nothing
//!   moving is kept: the frame re-aim keys on.
//! - **Re-aimed.** A pointer move inside a region re-aims it only if a
//!   recorded frame showed it at its current generation with nothing
//!   moving ([`Aims::moved`]). A move handled before that frame, a parked
//!   pointer, re-aims nothing.
//! - **A press** acts only in a re-aimed region, and at least
//!   [`JUST_MOVED`] after that frame; otherwise it does nothing and the
//!   window says `this moved just now` where it was pressed, until the
//!   next input ([`Aims::refuses`]). "In a region": until a frame draws
//!   it, inside where it was before the change or is after it (a press
//!   before the change's frame hits what the last frame drew); from then
//!   on, where frames drew it (where it was is another region's now). A
//!   region re-aimed [`JUST_MOVED`] ago, at the frame that still shows it
//!   where it is, is pointed again: it goes. A frame drawing it elsewhere
//!   since takes the aim back, the frame due to retire it included: it
//!   waits for a move at its next still frame, and that frame's 600 ms.
//! - **Dividers** are fenced with the panes beside them: a pane's region
//!   reaches over its 1 px lines, within the centre ([`fence`]).
//! - **Never unpointed:** the chip and STOP (the top bar is no region),
//!   and keys. A press already down stays bound to its target until
//!   release (F13): no agent change commits while one is held (G4).
//! - **Cost.** Nothing while no region is unpointed: no frame, no timer
//!   (timestamps, compared when input comes).

use std::cell::RefCell;
use std::rc::Rc;
use std::time::Instant;

use gpui_kit::{
    AnyElement, App, Bounds, Context, DispatchPhase, InteractiveElement as _, IntoElement as _, MouseDownEvent, MouseExitEvent,
    MouseMoveEvent, MouseUpEvent, ParentElement as _, Pixels, Styled, Window, canvas, div, px,
};

use crate::app::AppView;
use crate::buttons::Saw;
use crate::fonts::TextPx as _;
use crate::lease::JUST_MOVED;
use crate::mark::{MOST, Region};
use crate::split::Rect;

/// Before/after rectangles kept for a region changed again before a frame
/// drew it: the latest.
const RECTS_MAX: usize = 4;

/// What a frame draws of the unpointed regions: at most one per region.
pub(crate) type Shown = [Option<(Region, u64, Rect, bool)>; MOST];

/// Every region a layout draws, where re-aim fences it ([`fence`]).
pub(crate) type Fences = [Option<(Region, Rect)>; MOST];

fn inside(r: &Rect, p: (f32, f32)) -> bool {
    p.0 >= r.x && p.0 < r.x + r.w && p.1 >= r.y && p.1 < r.y + r.h
}

/// Region `r` as re-aim fences it on layout `l`: a side panel as drawn;
/// a pane reaching over the dividers beside it ([`crate::split::DIVIDER`]
/// each side: the 1 px line is no pane's, and a divider an agent moved
/// moved with its panes), never past the centre (the panes' extent: the
/// top bar, the chip and STOP, and the side panels stay outside).
pub(crate) fn fence(l: &crate::layout::Layout, window: (f32, f32, f32), r: Region) -> Option<(Rect, bool)> {
    let (rect, drawn) = crate::mark::region_at(l, window, r)?;
    Some((if matches!(r, Region::Pane(_)) { reach(rect, &l.panes) } else { rect }, drawn))
}

/// Pane rectangle `rect` grown by [`crate::split::DIVIDER`] each side,
/// within the extent of the drawn `panes`.
fn reach(rect: Rect, panes: &[crate::layout::Placed]) -> Rect {
    let d = crate::split::DIVIDER;
    let mut centre: Option<(f32, f32, f32, f32)> = None;
    for q in panes.iter().filter(|q| q.drawn) {
        let (x0, y0, x1, y1) = (q.rect.x, q.rect.y, q.rect.x + q.rect.w, q.rect.y + q.rect.h);
        centre = Some(centre.map_or((x0, y0, x1, y1), |c| (c.0.min(x0), c.1.min(y0), c.2.max(x1), c.3.max(y1))));
    }
    let Some((cx0, cy0, cx1, cy1)) = centre else { return rect };
    let (x0, y0) = ((rect.x - d).max(cx0), (rect.y - d).max(cy0));
    let (x1, y1) = ((rect.x + rect.w + d).min(cx1), (rect.y + rect.h + d).min(cy1));
    Rect { x: x0, y: y0, w: (x1 - x0).max(0.), h: (y1 - y0).max(0.) }
}

/// The pointer watch's phase: capture, which runs ahead of every
/// element's listeners, so none can stop a move, a press or a release
/// before re-aim and G5 see it (a block's hover action stops its release
/// in the bubble phase: `blocks.rs`).
fn ours(phase: DispatchPhase) -> bool {
    phase == DispatchPhase::Capture
}

/// Region `r` as layout `l` is about to draw it: drawn still (a frame
/// moving it is told by its paint, [`record`]); in the layout and not
/// drawn (a pane the fold hides: its aim waits for it); or not there at
/// all, a pane closed or a side the window doesn't draw (its aim goes:
/// where it was is another region's now, and nothing can re-aim what
/// isn't drawn).
fn seen(l: &crate::layout::Layout, window: (f32, f32, f32), r: Region) -> Seen {
    match fence(l, window, r) {
        Some((rect, true)) => Seen::Drawn(rect, false),
        Some((_, false)) => Seen::Hidden,
        None => Seen::Gone,
    }
}

/// A region an agent changed, not pointed again yet.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Aim {
    pub(crate) region: Region,
    /// Its generation: the window's next, at the change.
    pub(crate) generation: u64,
    /// Where it was before the change and is after it, until a frame
    /// draws it: from then on, what frames drew of it ([`Drawn`]).
    pub(crate) rects: Vec<Rect>,
    /// The frame a move re-aimed it at: presses act from [`JUST_MOVED`]
    /// after it.
    pub(crate) aimed: Option<Instant>,
}

/// What frames drew of an unpointed region.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Drawn {
    pub(crate) region: Region,
    pub(crate) generation: u64,
    pub(crate) rect: Rect,
    /// The first frame that drew it at `generation` with nothing in it moving;
    /// while it moves, the latest.
    pub(crate) at: Instant,
    pub(crate) moving: bool,
}

/// A region as a frame is about to draw it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Seen {
    /// Gone (a pane closed): its aim goes.
    Gone,
    /// There, not drawn (a pane the fold hides): kept, not recorded.
    Hidden,
    /// Drawn at this rectangle, moving or not.
    Drawn(Rect, bool),
}

/// A window's unpointed regions.
#[derive(Debug, Default)]
pub(crate) struct Aims {
    /// The window's last generation.
    generation: u64,
    unpointed: Vec<Aim>,
    /// Written by the frames' paint, read by the pointer's events: made
    /// at its first use, never with the window (§1.7: a desk that never
    /// enables allocates nothing for the lane).
    drawn: std::cell::OnceCell<Rc<RefCell<Vec<Drawn>>>>,
    /// The press refused last, where, until the next input.
    pub(crate) note: Option<(f32, f32)>,
    /// A press refused: its release is refused with it.
    up: bool,
    /// The regions as the last frame before an agent commit drew them,
    /// until the first frame after it compares ([`Aims::observe`]).
    check: Option<Fences>,
    /// Regions that frame found moved that no plan had listed: unpointed
    /// all the same (§4.4 "checked by observation"); the oracle's.
    #[cfg_attr(not(test), allow(dead_code, reason = "the oracle's: the tests read it"))]
    pub(crate) unplanned: Vec<Region>,
}

/// An [`Aims`]' record of where the frames drew each region, made the
/// first time it's asked for (a borrow of that field alone).
fn record_of(d: &std::cell::OnceCell<Rc<RefCell<Vec<Drawn>>>>) -> &Rc<RefCell<Vec<Drawn>>> {
    d.get_or_init(Rc::default)
}

impl Aims {
    /// An agent change to `r`, which was and is at `rects`: unpointed, at
    /// the window's next generation.
    pub(crate) fn unpoint(&mut self, r: Region, mut rects: Vec<Rect>) {
        self.generation += 1;
        if let Some(i) = self.unpointed.iter().position(|a| a.region == r) {
            // Changed again: where the last one put it may be what the
            // last frame drew.
            for old in self.unpointed.remove(i).rects {
                if rects.len() < RECTS_MAX && !rects.contains(&old) {
                    rects.push(old);
                }
            }
        }
        self.unpointed.push(Aim { region: r, generation: self.generation, rects, aimed: None });
        let mut drawn = record_of(&self.drawn).borrow_mut();
        drawn.retain(|d| d.region != r);
        drawn.reserve(self.unpointed.len());
    }

    /// The unpointed regions.
    #[cfg_attr(not(test), allow(dead_code, reason = "the tests' window on the aims"))]
    pub(crate) fn regions(&self) -> Vec<Region> {
        self.unpointed.iter().map(|a| a.region).collect()
    }

    /// Region `r`'s aim, if it is unpointed.
    #[cfg_attr(not(test), allow(dead_code, reason = "the tests' window on the aims"))]
    pub(crate) fn aim(&self, r: Region) -> Option<&Aim> {
        self.unpointed.iter().find(|a| a.region == r)
    }

    /// Nothing to record, check or say.
    pub(crate) fn is_empty(&self) -> bool {
        self.unpointed.is_empty() && self.note.is_none() && self.check.is_none()
    }

    /// An agent commit, the regions as the last frame drew them
    /// (`before`): the next frame compares (two commits before a frame:
    /// the first's, the last frame's).
    pub(crate) fn expect(&mut self, before: Fences) {
        self.check.get_or_insert(before);
    }

    /// The first frame after an agent commit, every region as it draws it
    /// (`now`): one whose bounds moved and that no change unpointed is
    /// unpointed now, where it was and is, and is `unplanned`.
    pub(crate) fn observe(&mut self, now: &Fences) {
        let Some(before) = self.check.take() else { return };
        for &(r, rect) in now.iter().flatten() {
            let was = before.iter().flatten().find(|b| b.0 == r).map(|b| b.1);
            if was == Some(rect) || self.unpointed.iter().any(|a| a.region == r) {
                continue;
            }
            self.unpoint(r, was.into_iter().chain([rect]).collect());
            self.unplanned.push(r);
        }
    }

    /// A frame at `now`, each unpointed region as it is about to draw it
    /// (`seen`): those pointed again ([`pointed_again`]) and those gone
    /// go; what it draws is what its paint records ([`record`]).
    pub(crate) fn frame(&mut self, now: Instant, seen: impl Fn(Region) -> Seen) -> Shown {
        let mut shown: Shown = [None; MOST];
        let mut slots = shown.iter_mut();
        let drawn = record_of(&self.drawn).borrow();
        self.unpointed.retain_mut(|a| {
            let is = seen(a.region);
            if pointed_again(&drawn, a, now, is) {
                return false;
            }
            match is {
                Seen::Gone => false,
                Seen::Drawn(rect, moving) => {
                    // Where it was and is: this frame draws it, and what
                    // it draws is all that is on screen of it from here.
                    a.rects.clear();
                    if let Some(slot) = slots.next() {
                        *slot = Some((a.region, a.generation, rect, moving));
                    }
                    true
                }
                Seen::Hidden => true,
            }
        });
        drop(drawn);
        let left = &self.unpointed;
        record_of(&self.drawn).borrow_mut().retain(|d| left.iter().any(|a| a.region == d.region));
        shown
    }

    /// The record the frames' paint writes.
    pub(crate) fn recorder(&self) -> Rc<RefCell<Vec<Drawn>>> {
        record_of(&self.drawn).clone()
    }

    /// The pointer moved to `p`: the unpointed region under it re-aims if
    /// a frame showed it at its generation with nothing moving.
    pub(crate) fn moved(&mut self, p: (f32, f32)) {
        self.note = None;
        let drawn = record_of(&self.drawn).borrow();
        for a in &mut self.unpointed {
            // Re-aimed at a still frame stays so; a frame since that drew
            // it elsewhere is another still frame to re-aim at.
            if let Some(d) = still(&drawn, a).filter(|d| inside(&d.rect, p) && a.aimed != Some(d.at)) {
                a.aimed = Some(d.at);
            }
        }
    }

    /// A press at `p`, at `now`: refused (true, and said there until the
    /// next input) in a region not re-aimed, or re-aimed less than
    /// [`JUST_MOVED`] after its frame.
    pub(crate) fn refuses(&mut self, p: (f32, f32), now: Instant) -> bool {
        let drawn = record_of(&self.drawn).borrow();
        let mut refused = false;
        self.unpointed.retain(|a| {
            let at = a.rects.iter().any(|r| inside(r, p)) || drawn.iter().any(|d| d.region == a.region && inside(&d.rect, p));
            // Its aim holds while the frame it was re-aimed at is the still
            // one: a frame drawing it elsewhere since takes it back.
            match a.aimed.filter(|&t| still(&drawn, a).is_some_and(|d| d.at == t)) {
                _ if !at => true,
                // Re-aimed long enough ago: pointed again.
                Some(t) if now >= t + JUST_MOVED => false,
                _ => {
                    refused = true;
                    true
                }
            }
        });
        self.note = refused.then_some(p);
        self.up = refused;
        refused
    }

    /// A release: refused if its press was (once).
    pub(crate) fn refuses_up(&mut self) -> bool {
        std::mem::take(&mut self.up)
    }
}

/// What the note says where a press was refused (§4.4).
pub(crate) const MOVED_JUST_NOW: &str = "this moved just now";

impl AppView {
    /// An agent change to region `r` (`was` and `is`: the layouts before
    /// and after it): its change mark (`crate::mark`), and it is unpointed,
    /// where it was and is drawn.
    pub(crate) fn agent_changed(&mut self, r: Region, was: &crate::layout::Layout, is: &crate::layout::Layout) {
        self.marks.mark(r);
        let window = (self.width, self.height, crate::chrome::top_h(self.top_short));
        let rects = [was, is].into_iter().filter_map(|l| fence(l, window, r)).filter(|x| x.1).map(|x| x.0).collect();
        self.aims.unpoint(r, rects);
    }

    /// Every region layout `l` draws, as re-aim fences it.
    pub(crate) fn fences(&self, l: &crate::layout::Layout) -> Fences {
        let window = (self.width, self.height, crate::chrome::top_h(self.top_short));
        let mut out: Fences = [None; MOST];
        let regions = l.panes.iter().filter(|q| q.drawn).map(|q| Region::Pane(q.id)).chain([Region::Rail, Region::Right]);
        let drawn = regions.filter_map(|r| fence(l, window, r).filter(|f| f.1).map(|f| (r, f.0)));
        for (slot, x) in out.iter_mut().zip(drawn) {
            *slot = Some(x);
        }
        out
    }

    /// This frame's re-aim, on its layout `l` (§4.4): each unpointed region
    /// as it draws it, recorded in paint; and the note where a press was
    /// refused. None, and nothing computed, when no region is unpointed.
    /// Nothing in a region an agent changed moves: its change is cut
    /// (`crate::cut`, R3-4); a frame that draws it at another rectangle
    /// moves it ([`record`]).
    pub(crate) fn aims_frame(&mut self, l: &crate::layout::Layout, cx: &mut Context<Self>) -> Option<AnyElement> {
        if self.aims.is_empty() {
            return None;
        }
        let window = (self.width, self.height, crate::chrome::top_h(self.top_short));
        let now = cx.background_executor().now();
        // The first frame after an agent commit: what moved unlisted.
        let all = self.fences(l);
        self.aims.observe(&all);
        let shown = self.aims.frame(now, |r| seen(l, window, r));
        let drawn = self.aims.recorder();
        let paint = move |_: Bounds<Pixels>, _: (), _: &mut Window, cx: &mut App| {
            record(&mut drawn.borrow_mut(), cx.background_executor().now(), &shown);
        };
        let p = crate::theme::palette(cx);
        let note = self.aims.note.map(|(x, y)| {
            div()
                .absolute()
                .left(px(x + 10.))
                .top(px(y + 12.))
                .px(px(6.))
                .py(px(2.))
                .bg(p.chrome)
                .border_1()
                .border_color(p.agent_mark)
                .text_color(p.ink)
                .text_px(12.)
                .debug_selector(|| "reaim-note".into())
                .child(MOVED_JUST_NOW)
        });
        Some(crate::views::over_panes(div().absolute().inset_0().child(canvas(|_, _, _| {}, paint).absolute().inset_0()).children(note)))
    }

    /// The window's pointer, as app-control watches it, wherever it is:
    /// an element that blocks the mouse to what is under it (a divider's
    /// handle, a find bar, a sticky band, a menu) hides it from the
    /// root's own listeners, which run only while the root's hitbox is
    /// hovered (gpui-pre 0.3.15 `elements/div.rs:152`). So the window's,
    /// registered by the root's first child as it paints: their capture
    /// phase runs right after the root's own listeners, ahead of every
    /// other element's. G4 and G5 (§4.4): where the pointer is and which
    /// buttons are held, as each move, press, release and leave says
    /// ([`crate::control::Lane::saw`], 6b-3; nothing drawn changes: no
    /// notify). Re-aim (I7): a move re-aims a region a frame showed still;
    /// a press in one not re-aimed reaches no target, nor does its
    /// release. Keys are never refused (a key clears the note:
    /// `intercept_keys`). `ready`: this frame asks for readiness, as its
    /// update ends ([`AppView::lane_ready`]): its listeners are the
    /// window's from then.
    pub(crate) fn pointer_watch(ready: Option<u64>, cx: &mut Context<Self>) -> AnyElement {
        let me = cx.weak_entity();
        let paint = move |_: Bounds<Pixels>, _: (), window: &mut Window, cx: &mut App| {
            if let Some(generation) = ready {
                let ready = me.clone();
                window.defer(cx, move |_, cx| {
                    let _ = ready.update(cx, |v, cx| v.lane_ready(generation, cx));
                });
            }
            let at = me.clone();
            window.on_mouse_event(move |ev: &MouseMoveEvent, phase, _, cx| {
                if ours(phase) {
                    let _ = at.update(cx, |v, cx| {
                        v.lane.saw(ev.position, Saw::Move(ev.pressed_button));
                        v.aim_moved(ev.position, cx);
                        // G5's lease moved, and nothing notifies: a call
                        // waiting on it looks again.
                        v.control_nudge();
                    });
                }
            });
            let down = me.clone();
            window.on_mouse_event(move |ev: &MouseDownEvent, phase, window, cx| {
                if ours(phase) {
                    let _ = down.update(cx, |v, cx| {
                        v.lane.saw(ev.position, Saw::Down(ev.button));
                        v.aim_press(ev.position, window, cx);
                        // A press known: a call held for the buttons not
                        // known is held for it now (the note goes).
                        v.control_nudge();
                    });
                }
            });
            let up = me.clone();
            window.on_mouse_event(move |ev: &MouseUpEvent, phase, _, cx| {
                if ours(phase) {
                    let _ = up.update(cx, |v, cx| {
                        v.lane.saw(ev.position, Saw::Up(ev.button));
                        // G4's press ended, and nothing notifies.
                        v.control_nudge();
                        if v.aims.refuses_up() {
                            cx.stop_propagation();
                        }
                    });
                }
            });
            let exit = me.clone();
            window.on_mouse_event(move |ev: &MouseExitEvent, phase, _, cx| {
                if ours(phase) {
                    let _ = exit.update(cx, |v, _| {
                        v.lane.saw(ev.position, Saw::Exit(ev.pressed_button));
                        v.control_nudge();
                    });
                }
            });
        };
        canvas(|_, _, _| {}, paint).absolute().size_0().into_any_element()
    }

    /// The pointer moved: the region under it re-aims if a frame showed
    /// it still; the note goes.
    pub(crate) fn aim_moved(&mut self, at: gpui_kit::Point<Pixels>, cx: &mut Context<Self>) {
        if self.aims.is_empty() {
            return;
        }
        let said = self.aims.note.is_some();
        self.aims.moved((f32::from(at.x), f32::from(at.y)));
        if said {
            cx.notify();
        }
    }

    /// A press: in a region not re-aimed, or under [`JUST_MOVED`] after
    /// its frame, it does nothing (no target sees it, no focus moves) and
    /// the note says why.
    pub(crate) fn aim_press(&mut self, at: gpui_kit::Point<Pixels>, window: &mut Window, cx: &mut Context<Self>) {
        if self.aims.is_empty() {
            return;
        }
        let said = self.aims.note.is_some();
        let now = cx.background_executor().now();
        if self.aims.refuses((f32::from(at.x), f32::from(at.y)), now) {
            window.prevent_default();
            cx.stop_propagation();
            cx.notify();
        } else if said {
            cx.notify();
        }
    }

    /// A key: the note goes (keys are never refused).
    pub(crate) fn aim_key(&mut self, cx: &mut Context<Self>) {
        if self.aims.note.take().is_some() {
            cx.notify();
        }
    }
}

/// The still frame that drew `a` at its generation, if one did.
fn still<'a>(drawn: &'a [Drawn], a: &Aim) -> Option<&'a Drawn> {
    drawn.iter().find(|d| d.region == a.region && d.generation == a.generation && !d.moving)
}

/// Whether the frame at `now`, drawing `a`'s region as `is`, points it
/// again: re-aimed at the frame that is still its still one, as a press
/// checks ([`Aims::refuses`]), [`JUST_MOVED`] ago, and not drawn elsewhere
/// by this frame. A frame since its aim that drew it elsewhere took the
/// aim back, and this one would ([`record`] moves it): it stays unpointed
/// past the old 600 ms, until a move at its next still frame.
fn pointed_again(drawn: &[Drawn], a: &Aim, now: Instant, is: Seen) -> bool {
    let Some(d) = a.aimed.and_then(|t| still(drawn, a).filter(|d| d.at == t)) else {
        return false;
    };
    let elsewhere = match is {
        Seen::Drawn(rect, _) => rect != d.rect,
        Seen::Hidden | Seen::Gone => false,
    };
    now >= d.at + JUST_MOVED && !elsewhere
}

/// A frame's paint at `now`: what it drew of each unpointed region
/// ([`Aims::frame`]). A generation's first still frame is kept; one that
/// draws it at another rectangle moves it (its next still frame counts).
pub(crate) fn record(drawn: &mut Vec<Drawn>, now: Instant, shown: &Shown) {
    for &(region, generation, rect, moving) in shown.iter().flatten() {
        match drawn.iter_mut().find(|d| d.region == region && d.generation == generation) {
            Some(d) if d.rect != rect => *d = Drawn { region, generation, rect, at: now, moving: true },
            // Still since a frame: that frame is the one.
            Some(d) if !d.moving => {}
            Some(d) => *d = Drawn { region, generation, rect, at: now, moving },
            None => {
                drawn.retain(|d| d.region != region);
                drawn.push(Drawn { region, generation, rect, at: now, moving });
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;
    use crate::pane::PaneId;

    const P: Region = Region::Pane(PaneId::nth(1));
    const R: Rect = Rect { x: 100., y: 50., w: 200., h: 100. };
    const IN: (f32, f32) = (150., 80.);

    fn painted(a: &mut Aims, now: Instant, seen: &[(Region, Seen)]) {
        let shown = a.frame(now, |r| seen.iter().find(|s| s.0 == r).map_or(Seen::Hidden, |s| s.1));
        record(&mut a.recorder().borrow_mut(), now, &shown);
    }

    #[test]
    fn a_press_in_a_changed_region_waits_for_a_move_after_its_frame_and_600_ms() {
        let t0 = Instant::now();
        let mut a = Aims::default();
        assert!(!a.refuses(IN, t0), "nothing unpointed: a press acts");
        a.unpoint(P, vec![R]);
        assert!(a.refuses(IN, t0 + Duration::from_secs(5)), "unpointed, parked: refused at any delay");
        assert_eq!(a.note, Some(IN), "said where it was pressed");
        assert!(!a.refuses((10., 10.), t0), "outside it: acts");
        assert_eq!(a.note, None, "the next input clears it");
        // A move before the change's frame re-aims nothing.
        a.moved(IN);
        let t1 = t0 + Duration::from_millis(100);
        painted(&mut a, t1, &[(P, Seen::Drawn(R, false))]);
        assert!(a.refuses(IN, t1 + JUST_MOVED), "moved before its frame");
        // After it: re-aimed, at that frame.
        a.moved(IN);
        assert_eq!(a.aim(P).and_then(|x| x.aimed), Some(t1), "re-aimed at its frame");
        assert!(a.refuses(IN, t1 + JUST_MOVED - Duration::from_millis(1)), "under 600 ms after its frame");
        assert!(!a.refuses(IN, t1 + JUST_MOVED), "600 ms after its frame: acts");
        assert!(a.aim(P).is_none(), "and it is pointed again");
    }

    #[test]
    fn only_a_still_frame_at_its_generation_re_aims_and_its_first_counts() {
        let t0 = Instant::now();
        let mut a = Aims::default();
        a.unpoint(P, vec![R]);
        painted(&mut a, t0, &[(P, Seen::Drawn(R, true))]);
        a.moved(IN);
        assert_eq!(a.aim(P).and_then(|x| x.aimed), None, "still moving: no re-aim");
        let t1 = t0 + Duration::from_millis(16);
        painted(&mut a, t1, &[(P, Seen::Drawn(R, false))]);
        let t2 = t1 + Duration::from_millis(16);
        painted(&mut a, t2, &[(P, Seen::Drawn(R, false))]);
        a.moved((10., 10.));
        assert_eq!(a.aim(P).and_then(|x| x.aimed), None, "a move outside it");
        a.moved(IN);
        assert_eq!(a.aim(P).and_then(|x| x.aimed), Some(t1), "the first still frame");
        // A later change unpoints it again: its frame is the next one.
        a.unpoint(P, vec![R]);
        assert_eq!(a.aim(P).and_then(|x| x.aimed), None, "unpointed again");
        a.moved(IN);
        assert_eq!(a.aim(P).and_then(|x| x.aimed), None, "the old frame shows the old generation");
        let t3 = t2 + Duration::from_millis(16);
        painted(&mut a, t3, &[(P, Seen::Drawn(R, false))]);
        a.moved(IN);
        assert_eq!(a.aim(P).and_then(|x| x.aimed), Some(t3));
    }

    /// A frame drawing it elsewhere takes its aim back for good: frames
    /// past the old aim's 600 ms, the pointer parked, keep it unpointed
    /// (a frame retires only an aim still valid: Shady's #234 review). It
    /// waits for a move at its next still frame, and that frame's 600 ms.
    #[test]
    fn a_frame_drawing_it_elsewhere_takes_its_aim_back() {
        let t0 = Instant::now();
        let r2 = Rect { x: 120., ..R };
        let mut a = Aims::default();
        a.unpoint(P, vec![R]);
        painted(&mut a, t0, &[(P, Seen::Drawn(R, false))]);
        a.moved(IN);
        assert_eq!(a.aim(P).and_then(|x| x.aimed), Some(t0));
        let t1 = t0 + Duration::from_millis(16);
        painted(&mut a, t1, &[(P, Seen::Drawn(r2, false))]);
        assert!(a.refuses(IN, t0 + JUST_MOVED * 2), "drawn elsewhere since its aim");
        // Its next still frame comes at the old aim's 600 ms, another after
        // it; the pointer parked.
        let t2 = t0 + JUST_MOVED;
        painted(&mut a, t2, &[(P, Seen::Drawn(r2, false))]);
        let t3 = t2 + Duration::from_millis(16);
        painted(&mut a, t3, &[(P, Seen::Drawn(r2, false))]);
        assert_eq!(a.aim(P).and_then(|x| x.aimed), Some(t0), "past the old 600 ms: unpointed, its old aim taken back");
        assert!(a.refuses(IN, t3), "past the old 600 ms, no move: refused");
        // A move at its next still frame: that frame's own 600 ms.
        a.moved(IN);
        assert_eq!(a.aim(P).and_then(|x| x.aimed), Some(t2), "its next still frame");
        assert!(a.refuses(IN, t2 + JUST_MOVED - Duration::from_millis(1)));
        assert!(!a.refuses(IN, t2 + JUST_MOVED));
    }

    /// The frame that would retire an aim, 600 ms after its frame, is the
    /// first to draw the region elsewhere: it takes the aim back as any
    /// frame before it would have, and retires nothing. Frames after it,
    /// the pointer parked, past the next still frame's 600 ms too, keep it.
    #[test]
    fn a_frame_at_600_ms_drawing_it_elsewhere_takes_its_aim_back_too() {
        let t0 = Instant::now();
        let r2 = Rect { x: 120., ..R };
        let mut a = Aims::default();
        a.unpoint(P, vec![R]);
        painted(&mut a, t0, &[(P, Seen::Drawn(R, false))]);
        a.moved(IN);
        let t1 = t0 + JUST_MOVED;
        painted(&mut a, t1, &[(P, Seen::Drawn(r2, false))]);
        assert_eq!(a.aim(P).and_then(|x| x.aimed), Some(t0), "kept: this frame drew it elsewhere");
        assert!(a.refuses(IN, t1), "refused where it is drawn now");
        let t2 = t1 + Duration::from_millis(16);
        painted(&mut a, t2, &[(P, Seen::Drawn(r2, false))]);
        painted(&mut a, t2 + JUST_MOVED, &[(P, Seen::Drawn(r2, false))]);
        assert_eq!(a.aim(P).and_then(|x| x.aimed), Some(t0), "no move at its next still frame: still unpointed");
        assert!(a.refuses(IN, t2 + JUST_MOVED), "and refused");
        a.moved(IN);
        assert_eq!(a.aim(P).and_then(|x| x.aimed), Some(t2), "re-aimed at its next still frame");
        assert!(!a.refuses(IN, t2 + JUST_MOVED), "600 ms after that frame: acts");
        assert!(a.aim(P).is_none(), "and it is pointed again");
    }

    /// A still aim is pointed again by the frame 600 ms after the frame it
    /// was re-aimed at, if that frame draws it where it was (moving or
    /// not, as `record` keeps a still frame) or doesn't draw it; a frame
    /// before then keeps it.
    #[test]
    fn a_frame_600_ms_after_a_still_aim_points_it_again() {
        let t0 = Instant::now();
        for (is, what) in
            [(Seen::Drawn(R, false), "drawn where it was"), (Seen::Drawn(R, true), "drawn there, moving"), (Seen::Hidden, "hidden")]
        {
            let mut a = Aims::default();
            a.unpoint(P, vec![R]);
            painted(&mut a, t0, &[(P, Seen::Drawn(R, false))]);
            a.moved(IN);
            painted(&mut a, t0 + JUST_MOVED - Duration::from_millis(1), &[(P, is)]);
            assert_eq!(a.aim(P).and_then(|x| x.aimed), Some(t0), "{what}: under 600 ms, kept");
            painted(&mut a, t0 + JUST_MOVED, &[(P, is)]);
            assert!(a.aim(P).is_none(), "{what}: 600 ms after its frame, pointed again");
        }
    }

    #[test]
    fn a_press_where_it_was_or_is_drawn_is_in_it_and_a_region_gone_goes() {
        let t0 = Instant::now();
        let before = Rect { x: 400., y: 50., w: 100., h: 100. };
        let moved = Rect { x: 600., y: 50., w: 100., h: 100. };
        let mut a = Aims::default();
        a.unpoint(P, vec![before, R]);
        assert!(a.refuses((450., 80.), t0), "where it was: the last frame drew it there");
        assert!(a.refuses(IN, t0), "where it is");
        painted(&mut a, t0, &[(P, Seen::Drawn(moved, false))]);
        assert!(a.refuses((650., 80.), t0), "where a frame drew it since");
        // Hidden: kept, unrecorded; gone: it goes.
        painted(&mut a, t0, &[(P, Seen::Hidden)]);
        assert!(a.aim(P).is_some(), "hidden: kept");
        painted(&mut a, t0, &[(P, Seen::Gone)]);
        assert!(a.regions().is_empty() && a.recorder().borrow().is_empty(), "gone: nothing left");
        assert!(!a.refuses(IN, t0));
    }

    /// Where it was is on screen only until a frame draws it where it is:
    /// from then on that place is another region's (the pane beside it
    /// that grew into it), never refused for this one.
    #[test]
    fn where_it_was_goes_once_a_frame_draws_it() {
        let t0 = Instant::now();
        let whole = Rect { x: 0., y: 50., w: 800., h: 400. };
        let half = Rect { x: 0., y: 50., w: 400., h: 400. };
        let mut a = Aims::default();
        a.unpoint(P, vec![whole, half]);
        assert!(a.refuses((600., 100.), t0), "before its frame: the last frame drew it there");
        painted(&mut a, t0, &[(P, Seen::Drawn(half, false))]);
        assert!(!a.refuses((600., 100.), t0), "after it: another region's place");
        assert!(a.refuses((200., 100.), t0), "where it is: still unpointed");
        // Hidden first: where it was and is stay until it is drawn.
        let mut a = Aims::default();
        a.unpoint(P, vec![whole, half]);
        painted(&mut a, t0, &[(P, Seen::Hidden)]);
        assert!(a.refuses((600., 100.), t0), "not drawn yet: kept");
    }

    /// A pane's fence reaches over the dividers beside it, never past the
    /// panes' extent; a side panel's is as drawn.
    #[test]
    fn a_panes_fence_reaches_over_its_dividers_within_the_centre() {
        use crate::layout::Placed;
        let d = crate::split::DIVIDER;
        let left = Rect { x: 300., y: 40., w: 400., h: 800. };
        let right = Rect { x: 701., y: 40., w: 399., h: 800. };
        let hidden = Rect { x: 0., y: 0., w: 2000., h: 2000. };
        let panes = [
            Placed { id: PaneId::nth(0), rect: left, drawn: true },
            Placed { id: PaneId::nth(1), rect: right, drawn: true },
            Placed { id: PaneId::nth(2), rect: hidden, drawn: false },
        ];
        let l0 = reach(left, &panes);
        assert_eq!(l0, Rect { x: 300., y: 40., w: 400. + d, h: 800. }, "over the divider, not past the centre");
        let r1 = reach(right, &panes);
        assert_eq!(r1, Rect { x: 701. - d, y: 40., w: 399. + d, h: 800. });
        assert!(inside(&l0, (700.5, 400.)) && inside(&r1, (700.5, 400.)), "the line is both panes'");
        assert!(!inside(&r1, (900., 39.5)) && !inside(&l0, (299.5, 400.)), "never the top bar or the rail");
        assert_eq!(reach(left, &[]), left, "no pane drawn: as it is");
        let off = reach(Rect { x: 1200., y: 900., w: 100., h: 100. }, &panes);
        assert_eq!((off.w, off.h), (0., 0.), "outside the centre: nothing");
    }

    /// §4.4, checked by observation: a region whose bounds differ between
    /// the last frame before an agent commit and the first after is
    /// unpointed even if no change listed it, and said (`unplanned`).
    #[test]
    fn a_region_moved_by_a_commit_that_listed_it_not_is_unpointed_all_the_same() {
        let rail = Rect { x: 0., y: 40., w: 240., h: 800. };
        let narrower = Rect { w: 200., ..rail };
        let mut before: Fences = [None; MOST];
        before[0] = Some((P, R));
        before[1] = Some((Region::Rail, rail));
        let mut a = Aims::default();
        a.observe(&before);
        assert!(a.regions().is_empty(), "no commit: nothing compared");
        a.unpoint(P, vec![R]);
        a.expect(before);
        let mut later = before;
        later[1] = Some((Region::Rail, rail));
        a.expect(later);
        assert!(!a.is_empty(), "a check waits for the next frame");
        let mut now: Fences = [None; MOST];
        now[0] = Some((P, Rect { x: 120., ..R }));
        now[1] = Some((Region::Rail, narrower));
        now[2] = Some((Region::Right, rail));
        a.observe(&now);
        assert_eq!(a.unplanned, vec![Region::Rail, Region::Right], "the rail moved and the right panel came, unlisted; P was listed");
        let r = a.aim(Region::Rail).expect("the rail unpointed");
        assert_eq!(r.rects, vec![rail, narrower], "where it was and is");
        assert!(a.aim(Region::Right).is_some_and(|x| x.rects == vec![rail]), "new: where it is");
        a.observe(&before);
        assert_eq!(a.unplanned.len(), 2, "one frame compares, once");
    }

    #[test]
    fn each_change_takes_the_next_generation_and_a_frame_records_only_its_own() {
        let mut a = Aims::default();
        a.unpoint(P, vec![R]);
        a.unpoint(Region::Rail, vec![R]);
        let (p, rail) = (a.aim(P).map(|x| x.generation), a.aim(Region::Rail).map(|x| x.generation));
        assert!(p.is_some() && rail > p, "{p:?} then {rail:?}");
        a.unpoint(P, vec![R]);
        assert!(a.aim(P).map(|x| x.generation) > rail, "again: the next");
        assert_eq!(a.regions(), vec![Region::Rail, P], "one aim each");
        let t0 = Instant::now();
        let shown = a.frame(t0, |r| if r == P { Seen::Drawn(R, false) } else { Seen::Hidden });
        let shown: Vec<_> = shown.iter().flatten().copied().collect();
        assert_eq!(shown, vec![(P, a.aim(P).expect("P").generation, R, false)], "what it draws, at its generation");
    }

    /// Half open: a region's right and bottom edges are its neighbour's.
    #[test]
    fn a_region_holds_its_left_and_top_edges_only() {
        let r = Rect { x: 100., y: 40., w: 10., h: 20. };
        assert!(inside(&r, (100., 40.)) && inside(&r, (109.5, 59.5)));
        assert!(!inside(&r, (110., 50.)) && !inside(&r, (105., 60.)), "the edges past it");
        assert!(!inside(&r, (99.9, 50.)) && !inside(&r, (105., 39.9)));
        assert!(!inside(&r, (105., 70.)), "below it, however far its top is from the origin");
    }

    /// A pane's region reaches over the divider beside it, one
    /// `split::DIVIDER` each side, within the panes' extent.
    #[test]
    fn a_panes_fence_reaches_over_its_dividers_within_the_panes() {
        use crate::layout::Placed;
        let top = Rect { x: 300., y: 50., w: 500., h: 400. };
        let bottom = Rect { x: 300., y: 451., w: 500., h: 449. };
        let panes = [Placed { id: PaneId::nth(1), rect: top, drawn: true }, Placed { id: PaneId::nth(2), rect: bottom, drawn: true }];
        let d = crate::split::DIVIDER;
        assert_eq!(reach(top, &panes), Rect { h: top.h + d, ..top }, "over the line below it, not past the panes");
        assert_eq!(reach(bottom, &panes), Rect { y: bottom.y - d, h: bottom.h + d, ..bottom }, "over the line above it");
        assert_eq!(reach(top, &[]), top, "no panes drawn: as it is");
    }

    /// Changed again before a frame: where the last change put it is kept
    /// too, once each, at most `RECTS_MAX`; another region's draws stay.
    #[test]
    fn a_change_again_keeps_where_the_last_put_it_once_and_others_draws() {
        let t0 = Instant::now();
        let q = Region::Rail;
        let at = |n: u8| Rect { x: f32::from(n) * 10., ..R };
        let mut a = Aims::default();
        a.unpoint(q, vec![R]);
        painted(&mut a, t0, &[(q, Seen::Drawn(R, false))]);
        a.unpoint(P, vec![at(1)]);
        a.unpoint(P, vec![at(2)]);
        assert_eq!(a.aim(P).map(|x| x.rects.clone()), Some(vec![at(2), at(1)]), "where it is and was");
        a.unpoint(P, vec![at(1)]);
        assert_eq!(a.aim(P).map(|x| x.rects.clone()), Some(vec![at(1), at(2)]), "each once");
        for n in 3..3 + RECTS_MAX as u8 {
            a.unpoint(P, vec![at(n)]);
        }
        assert_eq!(a.aim(P).map(|x| x.rects.len()), Some(RECTS_MAX), "at most RECTS_MAX");
        assert_eq!(a.recorder().borrow().iter().map(|d| d.region).collect::<Vec<_>>(), vec![q], "the rail's draw stays");
    }

    /// A refused press's release is refused with it, once (§4.4 "nor its
    /// release"); a press that acts lets its release through.
    #[test]
    fn a_refused_press_refuses_its_release_once() {
        let t0 = Instant::now();
        let mut a = Aims::default();
        a.unpoint(P, vec![R]);
        assert!(!a.refuses_up(), "no press refused: a release acts");
        assert!(a.refuses(IN, t0), "parked: refused");
        assert!(a.refuses_up(), "its release: refused");
        assert!(!a.refuses_up(), "once: the next release acts");
        assert!(!a.refuses((10., 10.), t0), "outside it: acts");
        assert!(!a.refuses_up(), "its release acts");
    }

    /// Nothing unpointed, nothing said, no check waiting: nothing to do.
    #[test]
    fn empty_is_nothing_unpointed_said_or_waiting() {
        let mut a = Aims::default();
        assert!(a.is_empty());
        a.unpoint(P, vec![R]);
        assert!(!a.is_empty(), "unpointed");
        painted(&mut a, Instant::now(), &[(P, Seen::Gone)]);
        assert!(a.is_empty(), "gone with its region");
        assert!(!a.refuses(IN, Instant::now()) && a.is_empty(), "a press, refused or not, leaves nothing");
        a.note = Some(IN);
        assert!(!a.is_empty(), "a note said");
        a.note = None;
        a.expect([None; MOST]);
        assert!(!a.is_empty(), "a check waiting for its frame");
        a.observe(&[None; MOST]);
        assert!(a.is_empty(), "checked");
    }

    /// The window's pointer watch runs in the capture phase only.
    #[test]
    fn the_pointer_watch_listens_as_events_go_down() {
        assert!(ours(DispatchPhase::Capture) && !ours(DispatchPhase::Bubble));
    }

    /// Each frame keeps what the frames drew of the regions still
    /// unpointed, and only of them ([`Aims::frame`]'s last step): a
    /// re-aimed region keeps its first still frame through the frames
    /// after it, so a press [`JUST_MOVED`] after that frame acts; a region
    /// gone leaves no record behind, beside one still unpointed.
    #[test]
    fn a_frame_keeps_the_record_of_the_regions_still_unpointed_and_only_theirs() {
        const Q: Region = Region::Pane(PaneId::nth(2));
        const S: Rect = Rect { x: 400., y: 50., w: 200., h: 100. };
        let kept = |a: &Aims| a.recorder().borrow().iter().map(|d| (d.region, d.at)).collect::<Vec<_>>();
        let t0 = Instant::now();
        let mut a = Aims::default();
        a.unpoint(P, vec![R]);
        painted(&mut a, t0, &[(P, Seen::Drawn(R, false))]);
        a.moved(IN);
        assert_eq!(a.aim(P).and_then(|x| x.aimed), Some(t0), "re-aimed at its frame");
        for k in 1..4 {
            painted(&mut a, t0 + Duration::from_millis(16 * k), &[(P, Seen::Drawn(R, false))]);
        }
        assert_eq!(kept(&a), vec![(P, t0)], "its first still frame, kept through the frames after it");
        assert!(!a.refuses(IN, t0 + JUST_MOVED), "JUST_MOVED after that frame: acts");
        assert!(a.aim(P).is_none(), "pointed again");
        // Two unpointed, and one of them gone: its record goes with it.
        let mut b = Aims::default();
        b.unpoint(P, vec![R]);
        b.unpoint(Q, vec![S]);
        painted(&mut b, t0, &[(P, Seen::Drawn(R, false)), (Q, Seen::Drawn(S, false))]);
        assert_eq!(kept(&b), vec![(P, t0), (Q, t0)]);
        let t1 = t0 + Duration::from_millis(16);
        painted(&mut b, t1, &[(P, Seen::Drawn(R, false)), (Q, Seen::Gone)]);
        assert_eq!(b.regions(), vec![P], "Q gone");
        assert_eq!(kept(&b), vec![(P, t0)], "Q's record gone with it, P's first still frame kept");
    }
}
