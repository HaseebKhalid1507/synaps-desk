//! Shift (spinners/NOTES.md, family 3): one block, shifting its weight.
//! A solid block walks the four quarters of its box over a faint bed: its
//! leading edge reaches, the trailing edge follows, it rests a beat.
//! Streaming is a caret working a line; queued the first quarter's
//! outline; reconnecting the block shuttling the middle row; needs you the
//! block held dead centre, four pips locking in from the corners. Its
//! ends stamp the outcome: the block fills its box in the outcome's colour
//! with the mark cut out of it, then wipes off it (cancelled: the block is
//! pressed flat into the dash).
//!
//! Stubbed (PR B's tests first): it draws and times as Lock; its body
//! lands in the next commit.

use std::time::Duration;

use gpui_kit::Hsla;

use crate::lock::Lock;
use crate::spinner::{Change, Family, Ink, Moving, Pat, Pen, SpinnerStyle};

pub(crate) struct Shift;

impl Family for Shift {
    fn style(&self) -> SpinnerStyle {
        SpinnerStyle::Shift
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
