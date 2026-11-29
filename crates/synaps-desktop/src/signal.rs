//! Signal (spinners/NOTES.md, family 4): a level meter. Bars on a
//! baseline, each a body at two thirds under a full 2 px cap: a wave runs
//! through them while it works, they scroll like output while it writes,
//! and they climb like signal strength while it connects. Queued is the
//! meter at its floor; needs you every bar up and held, rising one after
//! another as it pings, its caps breathing after. Its ends drop the level
//! under the mark (a failure spikes first; cancelled falls to the floor,
//! and the floor is the dash), in the app's round ring at 16 px.
//!
//! Stubbed (PR B's tests first): it draws and times as Lock; its body
//! lands in the next commit.

use std::time::Duration;

use gpui_kit::Hsla;

use crate::lock::Lock;
use crate::spinner::{Change, Family, Ink, Moving, Pat, Pen, SpinnerStyle};

pub(crate) struct Signal;

impl Family for Signal {
    fn style(&self) -> SpinnerStyle {
        SpinnerStyle::Signal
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
