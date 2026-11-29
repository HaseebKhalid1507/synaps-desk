//! Trace (spinners/NOTES.md, family 2): a signal runs the square. The
//! idle glyph is a hollow square; running, a comet of light runs its edge
//! on a hairline track, its head easing ahead of its tail so it stretches
//! round the corners and closes up. Streaming is the square as a page, a
//! line typing; queued its four corners, not drawn yet; reconnecting two
//! halves of a broken link chasing each other; needs you the square
//! closed and lit round a breathing pip, its ping the square going out
//! once. Its ends close the square (or cut the comet) under the mark, in a
//! square hairline frame at 16 px.
//!
//! Stubbed (PR B's tests first): it draws and times as Lock; its body
//! lands in the next commit.

use std::time::Duration;

use gpui_kit::Hsla;

use crate::lock::Lock;
use crate::spinner::{Change, Family, Ink, Moving, Pat, Pen, SpinnerStyle};

pub(crate) struct Trace;

impl Family for Trace {
    fn style(&self) -> SpinnerStyle {
        SpinnerStyle::Trace
    }

    fn key(&self, pat: Pat, tick: Option<u32>) -> u32 {
        Lock.key(pat, tick)
    }

    fn next_change(&self, pat: Pat, tick: u32) -> Option<u32> {
        Lock.next_change(pat, tick)
    }

    fn pose(&self, pen: &mut dyn Pen, n: f32, pat: Pat, tick: Option<u32>, ink: Ink) {
        Lock.pose(pen, n, pat, tick, ink)
    }

    fn needs(&self, pen: &mut dyn Pen, n: f32, ping: Option<f32>, breath: f32, ink: Ink) {
        Lock.needs(pen, n, ping, breath, ink)
    }

    fn frame16(&self, pen: &mut dyn Pen, c: Hsla) {
        Lock.frame16(pen, c)
    }

    fn owns(&self, ch: &Change) -> Option<Duration> {
        Lock.owns(ch)
    }

    fn change(&self, pen: &mut dyn Pen, n: f32, ch: &Change, t: Duration) -> Moving {
        Lock.change(pen, n, ch, t)
    }
}
