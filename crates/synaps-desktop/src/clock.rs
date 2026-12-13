//! The top bar's clock (Haseeb 2026-12-12: "Top bar should also tell the
//! time", "down to the second"): this machine's local time, `HH:MM:SS` or
//! `HH:MM`, 24-hour as the message times are ([`crate::times`]), or off.
//!
//! This file is the clock's maths alone, std only: the text a wall time
//! reads as, and how long until that text next changes, to the wall
//! clock's next whole second or minute (a sleep to the boundary, never a
//! drifting interval). The local time itself is chrono's
//! ([`crate::accounts_model::Zone`]): its zone and its clock shifts. The
//! view that ticks and draws it is [`crate::clock_view`].

use std::time::Duration;

/// The settings file's key (`settings.json`): `"off"`, `"HH:MM"` or
/// `"HH:MM:SS"`.
pub(crate) const SETTING: &str = "clock";

/// What the clock shows. `HH:MM:SS` unless chosen otherwise.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Mode {
    /// Nothing: no text, no room in the bar, no timer.
    Off,
    /// `HH:MM`, once a minute on the minute.
    Minutes,
    /// `HH:MM:SS`, once a second on the second.
    #[default]
    Seconds,
}

impl Mode {
    /// Settings' order: Off, HH:MM, HH:MM:SS.
    pub(crate) const ALL: [Mode; 3] = [Mode::Off, Mode::Minutes, Mode::Seconds];

    /// Its word in the settings file and on its segment.
    pub(crate) fn key(self) -> &'static str {
        match self {
            Mode::Off => "off",
            Mode::Minutes => "HH:MM",
            Mode::Seconds => "HH:MM:SS",
        }
    }

    /// A saved word (any case, spaces round it allowed).
    pub(crate) fn parse(s: &str) -> Option<Mode> {
        let s = s.trim();
        Mode::ALL.into_iter().find(|m| m.key().eq_ignore_ascii_case(s))
    }

    /// Its text's characters: the room the top bar keeps for it (mono, so
    /// each digit is one cell and the width never moves). None when off.
    pub(crate) fn chars(self) -> usize {
        match self {
            Mode::Off => 0,
            Mode::Minutes => 5,
            Mode::Seconds => 8,
        }
    }
}

/// A local wall time: its hour, minute and second, and the milliseconds
/// into that second.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Wall {
    pub(crate) h: u32,
    pub(crate) m: u32,
    pub(crate) s: u32,
    pub(crate) ms: u32,
}

/// What the clock reads at `w`: none when off.
pub(crate) fn text(mode: Mode, w: Wall) -> Option<String> {
    match mode {
        Mode::Off => None,
        Mode::Minutes => Some(format!("{:02}:{:02}", w.h, w.m)),
        Mode::Seconds => Some(format!("{:02}:{:02}:{:02}", w.h, w.m, w.s)),
    }
}

/// How long from `w` until the clock's text changes: to the wall clock's
/// next whole second (`HH:MM:SS`) or minute (`HH:MM`). Exactly on one, the
/// next (its text is already this one's). None when off: no timer at all.
pub(crate) fn wait(mode: Mode, w: Wall) -> Option<Duration> {
    let ms = u64::from(w.ms.min(999));
    let left = match mode {
        Mode::Off => return None,
        Mode::Seconds => 1000 - ms,
        Mode::Minutes => 60_000 - u64::from(w.s.min(59)) * 1000 - ms,
    };
    Some(Duration::from_millis(left))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(h: u32, m: u32, s: u32, ms: u32) -> Wall {
        Wall { h, m, s, ms }
    }

    /// Off, HH:MM, HH:MM:SS: their words (as saved and on the segments),
    /// read back in any case, and the room each takes; HH:MM:SS unless
    /// chosen.
    #[test]
    fn the_modes_words_and_room() {
        assert_eq!(Mode::ALL.map(Mode::key), ["off", "HH:MM", "HH:MM:SS"]);
        assert_eq!(Mode::ALL.map(Mode::chars), [0, 5, 8]);
        assert_eq!(Mode::default(), Mode::Seconds);
        for m in Mode::ALL {
            assert_eq!(Mode::parse(m.key()), Some(m));
            assert_eq!(Mode::parse(&m.key().to_lowercase()), Some(m));
            assert_eq!(Mode::parse(&format!(" {} ", m.key().to_uppercase())), Some(m));
        }
        for bad in ["", "on", "seconds", "HH", "HH:MM:SS:MS", "12h"] {
            assert_eq!(Mode::parse(bad), None, "{bad:?}");
        }
    }

    /// 24-hour, two digits each, as the message times: what each mode reads.
    #[test]
    fn the_text_is_24_hour_and_padded() {
        let cases = [
            (at(0, 0, 0, 0), "00:00:00", "00:00"),
            (at(9, 5, 7, 999), "09:05:07", "09:05"),
            (at(12, 30, 0, 1), "12:30:00", "12:30"),
            (at(13, 4, 59, 500), "13:04:59", "13:04"),
            (at(23, 59, 59, 999), "23:59:59", "23:59"),
        ];
        for (w, secs, mins) in cases {
            assert_eq!(text(Mode::Seconds, w).as_deref(), Some(secs));
            assert_eq!(text(Mode::Minutes, w).as_deref(), Some(mins));
            assert_eq!(text(Mode::Off, w), None);
            assert_eq!(text(Mode::Seconds, w).map(|t| t.len()), Some(Mode::Seconds.chars()));
            assert_eq!(text(Mode::Minutes, w).map(|t| t.len()), Some(Mode::Minutes.chars()));
        }
    }

    /// HH:MM:SS sleeps to the next whole second; on one, a whole second.
    #[test]
    fn seconds_wait_for_the_next_whole_second() {
        let ms = |w| wait(Mode::Seconds, w).map(|d| d.as_millis());
        assert_eq!(ms(at(17, 43, 7, 0)), Some(1000));
        assert_eq!(ms(at(17, 43, 7, 1)), Some(999));
        assert_eq!(ms(at(17, 43, 7, 250)), Some(750));
        assert_eq!(ms(at(17, 43, 7, 999)), Some(1));
        // The second itself doesn't move it.
        assert_eq!(ms(at(17, 43, 59, 250)), Some(750));
        // Past a second's milliseconds (none should come): the next one.
        assert_eq!(ms(at(17, 43, 7, 1500)), Some(1));
    }

    /// HH:MM sleeps to the next whole minute; on one, a whole minute.
    #[test]
    fn minutes_wait_for_the_next_whole_minute() {
        let ms = |w| wait(Mode::Minutes, w).map(|d| d.as_millis());
        assert_eq!(ms(at(17, 43, 0, 0)), Some(60_000));
        assert_eq!(ms(at(17, 43, 0, 1)), Some(59_999));
        assert_eq!(ms(at(17, 43, 7, 250)), Some(52_750));
        assert_eq!(ms(at(17, 43, 30, 0)), Some(30_000));
        assert_eq!(ms(at(17, 43, 59, 999)), Some(1));
        // A leap second's 60 is the minute's last.
        assert_eq!(ms(at(23, 59, 60, 500)), Some(500));
    }

    /// Off: no wait, so no timer.
    #[test]
    fn off_has_no_timer() {
        for w in [at(0, 0, 0, 0), at(17, 43, 7, 250), at(23, 59, 59, 999)] {
            assert_eq!(wait(Mode::Off, w), None);
        }
    }

    /// Every millisecond of a minute: the wait lands on the boundary
    /// exactly (never short of it, never past it), and is never nothing.
    #[test]
    fn every_wait_lands_on_a_boundary() {
        for t in 0..60_000u32 {
            let w = at(10, 20, t / 1000, t % 1000);
            for (mode, period) in [(Mode::Seconds, 1000), (Mode::Minutes, 60_000)] {
                let d = wait(mode, w).expect("a wait").as_millis() as u32;
                assert!((1..=period).contains(&d), "{mode:?} at {t}: {d}");
                assert_eq!((t + d) % period, 0, "{mode:?} at {t}: {d} ms on is no boundary");
            }
        }
    }
}
