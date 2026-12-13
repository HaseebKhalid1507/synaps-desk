//! The top bar's clock as a view of its own ([`crate::clock`] is its
//! maths): the one timer the desk runs at rest, by design.
//!
//! The top bar is the app's view, which is cached: a frame of the app is
//! its render, layout, prepaint and paint, and the clock's second must not
//! be one. So the bar only keeps the clock's place ([`AppView::clock_place`],
//! as wide and as tall as its text: the same face at the same size), and
//! the window's root draws the clock's view there ([`port`]) after the
//! app, as it draws the right panel's LIVE section
//! ([`crate::rail_stats::port`]). The app is not the clock's parent: a
//! tick notifies the clock alone, the root draws, the app's frame is
//! replayed from its cache and only the clock renders.
//!
//! **Ticking.** One timer, to the wall clock's next whole second
//! (`HH:MM:SS`) or minute (`HH:MM`), armed again as it fires: never a
//! fixed interval that drifts off the boundary. Its text and its wait
//! come from one reading of the time ([`Clock::sync`]). It runs only
//! while the clock is on, GPUI reports the window visible and the top bar
//! keeps its place in sight (a narrow bar drops the clock:
//! [`crate::fit::fit_top`]). Off, it has none. GPUI's visibility is the
//! platform's: minimised is hidden on every platform; a window wholly
//! covered is hidden where the platform says so (macOS's occlusion
//! state, X11's fully obscured, which compositing window managers seldom
//! report, Wayland's suspended state where the compositor sends it) and
//! visible on Windows, which has no such notification. Shown again, it
//! reads the time at once and arms the next. A tick that finds the same
//! text (a timer that fired early) draws nothing and waits for the
//! boundary again.

use std::cell::Cell;
use std::rc::Rc;
use std::time::{SystemTime, UNIX_EPOCH};

use chrono::Timelike as _;
use gpui_kit::*;

use crate::accounts_model::Zone;
use crate::app::{AppView, mono};
use crate::clock::{self, Mode, Wall};
use crate::fonts::size;

/// The clock's setting, the app's (one for every window): Settings ›
/// Look › Clock, the settings file's `clock`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Setting(pub(crate) Mode);

impl Global for Setting {}

/// The mode in force: the setting's, else `HH:MM:SS`.
pub(crate) fn mode(cx: &App) -> Mode {
    cx.try_global::<Setting>().map_or_else(Mode::default, |s| s.0)
}

/// The wall time at epoch ms `ms` in `zone`: chrono's reading of the zone
/// and its shifts; the milliseconds into the second are the same in every
/// zone (their offsets are whole seconds).
pub(crate) fn wall_at(zone: Zone, ms: u64) -> Wall {
    let t = zone.wall(ms);
    Wall { h: t.hour(), m: t.minute(), s: t.second(), ms: (ms % 1000) as u32 }
}

/// Where the clock reads the time: the system's clock, in a zone (the
/// system's: [`Zone::Local`]). Tests pin a wall time that moves with the
/// executor's clock, the one its timer runs on.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Source {
    pub(crate) zone: Zone,
    /// Tests: this epoch ms at this instant of the executor's clock.
    #[cfg(test)]
    pub(crate) pinned: Option<(u64, std::time::Instant)>,
}

/// Tests: the wall time a test's clock starts at, 2026-12-12 17:43:07.250
/// UTC (Haseeb's ask), read in UTC ([`Zone::Fixed`]), whatever the runner's zone.
#[cfg(test)]
pub(crate) const TEST_EPOCH_MS: u64 = 1_797_097_387_250;

impl Source {
    /// The run's: the system's clock and zone; a test's, its pinned wall
    /// time ([`TEST_EPOCH_MS`] from now on the executor's clock) in UTC.
    fn of_run(cx: &App) -> Source {
        #[cfg(test)]
        return Source { zone: Zone::Fixed(0), pinned: Some((TEST_EPOCH_MS, cx.background_executor().now())) };
        #[cfg(not(test))]
        {
            let _ = cx;
            Source { zone: Zone::Local }
        }
    }

    /// The epoch ms now.
    fn now_ms(&self, cx: &App) -> u64 {
        #[cfg(test)]
        if let Some((ms, at)) = self.pinned {
            return ms + cx.background_executor().now().saturating_duration_since(at).as_millis() as u64;
        }
        let _ = cx;
        SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_millis() as u64)
    }

    /// The local wall time now.
    pub(crate) fn wall(&self, cx: &App) -> Wall {
        wall_at(self.zone, self.now_ms(cx))
    }
}

// ── the place the top bar keeps ──────────────────────────────────────────

/// The clock's place in the top bar, where the app's last frame laid it
/// out (and its clip): none while the bar draws no clock.
#[derive(Default)]
pub(crate) struct Slot {
    at: Cell<Option<(Bounds<Pixels>, ContentMask<Pixels>)>>,
}

impl Slot {
    /// An app frame starts: no place until its top bar lays one out.
    pub(crate) fn clear(&self) {
        self.at.set(None);
    }

    /// Laid out, and not wholly outside its clip.
    pub(crate) fn shown(&self) -> bool {
        self.at.get().is_some_and(|(b, m)| b.intersects(&m.bounds))
    }

    /// Tests: where it was laid out.
    #[cfg(test)]
    pub(crate) fn bounds(&self) -> Option<Bounds<Pixels>> {
        self.at.get().map(|(b, _)| b)
    }
}

impl AppView {
    /// The clock's place at the top bar's right end, for `chars`
    /// characters: their own box (the clock's face and size, drawn by
    /// nobody), recording where it is laid out ([`Slot`]).
    pub(crate) fn clock_place(&self, chars: usize) -> AnyElement {
        let slot = self.clock_slot.clone();
        mono("0".repeat(chars), size::META, transparent_black())
            .invisible()
            .relative()
            .flex_none()
            .debug_selector(|| "top-clock".into())
            .child(canvas(move |b, window, _| slot.at.set(Some((b, window.content_mask()))), |_, _, _, _| {}).absolute().inset_0())
            .into_any_element()
    }
}

/// The clock, drawn by the window's root at the top bar's [`Slot`].
pub(crate) struct Port {
    clock: Entity<Clock>,
    slot: Rc<Slot>,
}

pub(crate) fn port(clock: &Entity<Clock>, slot: &Rc<Slot>) -> Port {
    Port { clock: clock.clone(), slot: slot.clone() }
}

impl Element for Port {
    type RequestLayoutState = ();
    type PrepaintState = Option<(AnyElement, ContentMask<Pixels>)>;

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, ()) {
        let style = Style { position: Position::Absolute, ..Style::default() };
        (window.request_layout(style, None, cx), ())
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) -> Self::PrepaintState {
        let shown = self.slot.shown();
        // In sight or not this frame: its timer follows (dropped from a
        // narrow bar, it stops; back, it reads the time and runs again).
        if !self.clock.update(cx, |c, cx| c.seen(shown, cx)) {
            return None;
        }
        let (b, mask) = self.slot.at.get()?;
        // Not cached: a few glyphs, drawn with the palette of the frame the
        // app draws (a theme's cross-fade, a drain) at no cost a frame.
        let mut el = AnyView::from(self.clock.clone()).into_any_element();
        window.with_content_mask(Some(mask), |window| {
            el.prepaint_as_root(b.origin, b.size.into(), window, cx);
        });
        Some((el, mask))
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut (),
        state: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        if let Some((el, mask)) = state {
            window.with_content_mask(Some(*mask), |window| el.paint(window, cx));
        }
    }
}

// ── the view ─────────────────────────────────────────────────────────────

pub(crate) struct Clock {
    mode: Mode,
    /// What it reads, as of its last tick (or its last time back in sight).
    text: SharedString,
    pub(crate) source: Source,
    /// The window's frames are shown (GPUI's visibility).
    visible: bool,
    /// The top bar kept its place in sight at the last draw.
    shown: bool,
    /// Its one timer, to the next boundary.
    tick: Option<Task<()>>,
    _subs: [Subscription; 2],
    /// Its timer's wakes and its renders (tests, the timing run).
    pub(crate) ticks: u64,
    pub(crate) renders: u64,
    /// Tests: when its timer fires, on the executor's clock.
    #[cfg(test)]
    pub(crate) due: Option<std::time::Instant>,
    /// Tests: what its next readings of the time are (epoch ms), before
    /// its source's again: time that moves between two readings, as the
    /// test executor's never does.
    #[cfg(test)]
    pub(crate) script: std::collections::VecDeque<u64>,
}

impl Clock {
    /// The window's clock: it follows the setting and the window's
    /// visibility.
    pub(crate) fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let subs = [
            cx.observe_window_visibility(window, |c, v, _, cx| c.visibility(v.is_visible(), cx)),
            cx.observe_global::<Setting>(|c, cx| c.restart(cx)),
        ];
        let mut c = Clock {
            mode: mode(cx),
            text: SharedString::default(),
            source: Source::of_run(cx),
            visible: window.is_visible(),
            shown: false,
            tick: None,
            _subs: subs,
            ticks: 0,
            renders: 0,
            #[cfg(test)]
            due: None,
            #[cfg(test)]
            script: Default::default(),
        };
        c.sync(cx);
        c
    }

    /// One reading of the wall time (a test's scripted one first).
    fn now(&mut self, cx: &App) -> Wall {
        #[cfg(test)]
        if let Some(ms) = self.script.pop_front() {
            return wall_at(self.source.zone, ms);
        }
        self.source.wall(cx)
    }

    /// Reads the time once, and from that one reading takes both its text
    /// and, if it runs with no timer, its timer's wait: to the boundary
    /// after that reading. Two readings could fall either side of a
    /// boundary, the text from the first and from the second a whole
    /// unit's wait: a minute or a second missed (Shady #177 P2-1). The
    /// time between the reading and the timer's start only moves its tick
    /// past the boundary, never before it. Whether its text changed.
    fn sync(&mut self, cx: &mut Context<Self>) -> bool {
        let now = self.now(cx);
        let t: SharedString = clock::text(self.mode, now).unwrap_or_default().into();
        let changed = t != self.text;
        self.text = t;
        if self.tick.is_none()
            && self.runs()
            && let Some(wait) = clock::wait(self.mode, now)
        {
            self.arm(wait, cx);
        }
        changed
    }

    /// It ticks: on, its window shown, its place in sight.
    fn runs(&self) -> bool {
        self.mode != Mode::Off && self.visible && self.shown
    }

    /// Its timer, `wait` on: there, the time read again, and the next.
    fn arm(&mut self, wait: std::time::Duration, cx: &mut Context<Self>) {
        #[cfg(test)]
        {
            self.due = Some(cx.background_executor().now() + wait);
        }
        let timer = cx.background_executor().timer(wait);
        self.tick = Some(cx.spawn(async move |this, cx| {
            timer.await;
            let _ = this.update(cx, |c, cx| {
                c.tick = None;
                c.ticks += 1;
                if c.sync(cx) {
                    cx.notify();
                }
            });
        }));
    }

    fn stop(&mut self) {
        self.tick = None;
        #[cfg(test)]
        {
            self.due = None;
        }
    }

    /// The root's port at a draw: the top bar's place `shown` or not.
    /// Whether to draw the clock there (off, the bar keeps no place).
    fn seen(&mut self, shown: bool, cx: &mut Context<Self>) -> bool {
        let back = shown && !self.shown;
        self.shown = shown;
        if back {
            // Back in sight: the time moved on while it was not; it reads
            // it, and runs again from that reading.
            self.sync(cx);
        } else if !self.runs() {
            self.stop();
        }
        shown
    }

    /// The window shown or hidden: hidden, no timer; shown, the time now
    /// and the next tick.
    fn visibility(&mut self, visible: bool, cx: &mut Context<Self>) {
        self.visible = visible;
        if !visible {
            self.stop();
            return;
        }
        if self.sync(cx) {
            cx.notify();
        }
    }

    /// The setting changed: the new mode's text and timer (none, off).
    fn restart(&mut self, cx: &mut Context<Self>) {
        let m = mode(cx);
        if m == self.mode {
            return;
        }
        self.mode = m;
        self.stop();
        self.sync(cx);
        cx.notify();
    }

    /// Tests: what it reads.
    #[cfg(test)]
    pub(crate) fn text(&self) -> SharedString {
        self.text.clone()
    }

    /// Tests: its timer is armed.
    #[cfg(test)]
    pub(crate) fn ticking(&self) -> bool {
        self.tick.is_some()
    }
}

impl Render for Clock {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.renders += 1;
        // As the connection text: mono, `dim_ch`, the same size and weight.
        let (text, c) = (self.text.clone(), crate::theme::palette(cx).dim_ch);
        mono(text.clone(), size::META, c).debug_selector(move || format!("top-clock-text {text} {}", crate::settings_controls::hex(c)))
    }
}

#[cfg(test)]
mod tests {
    // Not `super::*`: GPUI's `test` attribute would shadow the standard one.
    use super::{Mode, TEST_EPOCH_MS, Zone, wall_at};
    use crate::clock::{text, wait};

    /// IANA's rules for two zones' 2026 shifts, as `accounts_model_tests`
    /// has them: New York's hour (spring 07:00 UTC Mar 8, autumn 06:00 UTC
    /// Nov 1) and Lord Howe's half hour (autumn 15:00 UTC Apr 4, spring
    /// 15:30 UTC Oct 3).
    const NEW_YORK: Zone = Zone::Rules(&[(i64::MIN, -18_000), (1_772_953_200_000, -14_400), (1_793_512_800_000, -18_000)]);
    const LORD_HOWE: Zone = Zone::Rules(&[(i64::MIN, 39_600), (1_775_314_800_000, 37_800), (1_791_041_400_000, 39_600)]);

    /// The clock's ticks from epoch ms `from`, `n` of them, as its timer
    /// takes them: each wait from the wall time where the last landed.
    /// Each: where it landed (epoch ms) and what the clock read there.
    fn ticks(zone: Zone, mode: Mode, from: u64, n: usize) -> Vec<(u64, String)> {
        let mut t = from;
        (0..n)
            .map(|_| {
                t += wait(mode, wall_at(zone, t)).expect("a wait").as_millis() as u64;
                (t, text(mode, wall_at(zone, t)).expect("a text"))
            })
            .collect()
    }

    fn texts(v: &[(u64, String)]) -> Vec<&str> {
        v.iter().map(|(_, t)| t.as_str()).collect()
    }

    /// Through New York's autumn shift (02:00 EDT is 01:00 EST): the second
    /// after 01:59:59 reads 01:00:00, each tick on a whole second of UTC
    /// and of the wall clock alike; and through its spring one (02:00 EST
    /// is 03:00 EDT), 01:59:59 then 03:00:00.
    #[test]
    fn an_hours_shift_reads_as_the_wall_clock_on_the_second() {
        let autumn = ticks(NEW_YORK, Mode::Seconds, 1_793_512_797_400, 4);
        assert_eq!(texts(&autumn), ["01:59:58", "01:59:59", "01:00:00", "01:00:01"]);
        assert_eq!(autumn.iter().map(|(t, _)| t % 1000).collect::<Vec<_>>(), [0; 4], "on whole seconds");
        assert_eq!(autumn[2].0, 1_793_512_800_000, "the shift's own instant");
        let spring = ticks(NEW_YORK, Mode::Seconds, 1_772_953_198_100, 3);
        assert_eq!(texts(&spring), ["01:59:59", "03:00:00", "03:00:01"]);
        // HH:MM over the autumn shift: 01:59, then 01:00 (the hour again).
        let minutes = ticks(NEW_YORK, Mode::Minutes, 1_793_512_730_000, 3);
        assert_eq!(texts(&minutes), ["01:59", "01:00", "01:01"]);
        assert!(minutes.iter().all(|(t, _)| t % 60_000 == 0), "on whole minutes: {minutes:?}");
    }

    /// Lord Howe's half-hour shifts: the minute stays on the minute (an
    /// offset of whole minutes moves no boundary), 01:59 then 01:30 in
    /// autumn, 01:59 then 02:30 in spring.
    #[test]
    fn a_half_hour_shift_keeps_the_minute_on_the_minute() {
        let autumn = ticks(LORD_HOWE, Mode::Minutes, 1_775_314_710_000, 3);
        assert_eq!(texts(&autumn), ["01:59", "01:30", "01:31"]);
        let spring = ticks(LORD_HOWE, Mode::Minutes, 1_791_041_310_000, 3);
        assert_eq!(texts(&spring), ["01:59", "02:30", "02:31"]);
        assert!(autumn.iter().chain(&spring).all(|(t, _)| t % 60_000 == 0), "on whole minutes");
        let secs = ticks(LORD_HOWE, Mode::Seconds, 1_791_041_398_999, 3);
        assert_eq!(texts(&secs), ["01:59:59", "02:30:00", "02:30:01"]);
    }

    /// Any zone's offset (Nepal's 5:45), and midnight: the clock reads
    /// the zone's wall time; HH:MM's wait is to that zone's whole minute.
    #[test]
    fn a_zone_and_midnight() {
        let nepal = Zone::Fixed(5 * 3600 + 45 * 60);
        let w = wall_at(nepal, TEST_EPOCH_MS);
        assert_eq!(text(Mode::Seconds, w).as_deref(), Some("23:28:07"));
        assert_eq!(wait(Mode::Minutes, w).map(|d| d.as_millis()), Some(52_750));
        let at = ticks(nepal, Mode::Seconds, TEST_EPOCH_MS + 1_911_000, 3);
        assert_eq!(texts(&at), ["23:59:59", "00:00:00", "00:00:01"]);
    }

    /// The system's zone is chrono's `Local`: the clock reads what
    /// chrono's local time formats, at instants across a year.
    #[test]
    fn the_local_zone_is_chronos() {
        use chrono::TimeZone as _;
        for ms in [TEST_EPOCH_MS, 1_772_953_200_000, 1_793_512_800_000, 1_782_000_000_123] {
            let want = chrono::Local.timestamp_millis_opt(ms as i64).single().expect("a local time").format("%H:%M:%S").to_string();
            assert_eq!(text(Mode::Seconds, wall_at(Zone::Local, ms)), Some(want), "{ms}");
            assert_eq!(wall_at(Zone::Local, ms).ms, (ms % 1000) as u32);
        }
    }
}
