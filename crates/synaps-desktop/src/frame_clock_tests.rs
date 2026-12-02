//! The instants a frame is drawn at, and the test's clocks that move them
//! (#130, #134).

use std::time::{Duration, Instant};

use crate::motion::{GLOW, Level, Motion, Wake};

fn ms(n: u64) -> Duration {
    Duration::from_millis(n)
}

/// #134: an App wake that fired a hair early (a coarse OS timer; in a
/// test, the executor's clock ahead of the motion clock) draws its frame
/// at its due, ahead of the clock. A frame after it that something else
/// woke (the layer's next beat, an event) before the clock caught up never
/// draws an earlier instant, so nothing it steps goes back: the Settings
/// glow that reached 0 at its due was painted at ⅓ again in the next frame,
/// 0.26 ms before it (CI's `[1, ⅔, ⅓, 0, ⅓, 0]`).
#[test]
fn a_frame_never_draws_an_instant_before_the_last_ones() {
    let t0 = Instant::now();
    let m = Motion::new(t0);
    let clock = t0 + ms(1000);
    m.pin_clock();
    m.set_clock(clock);
    let due = clock + Duration::from_micros(262);
    // The glow's last step is due then: from that instant on, 0.
    let since = due - GLOW;
    let frame = |woke: Option<(Instant, Wake)>| {
        m.set_woke(woke);
        let at = m.app_tick();
        m.begin_frame(Level::Full, false, at);
        (at, m.afterglow(Some(since)))
    };
    assert_eq!(frame(Some((due, Wake::App))), (due, 0.), "the app's wake, fired early: its due, the glow out");
    assert_eq!(frame(Some((clock + ms(31), Wake::Beat))), (due, 0.), "the layer's wake next, the clock behind: not before the last frame");
    assert_eq!(frame(None), (due, 0.), "an event's frame: nor this");
    m.set_clock(clock + ms(20));
    assert_eq!(frame(None), (clock + ms(20), 0.), "the clock past it: the clock");
}
