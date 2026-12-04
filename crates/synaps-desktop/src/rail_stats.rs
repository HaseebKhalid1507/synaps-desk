//! The right panel's NOW and CONTEXT sections, in the panel's Statement
//! layout: the output's speed while a model call streams ([`crate::pace`])
//! on the speedometer ([`crate::dial`]) with its odometer and the first
//! token's time as its trip readout, the turn's average and tokens, then
//! the context against the model's window and what it holds
//! ([`crate::contents`]). Every number is the daemon's or measured here
//! from its events; an estimate has a dim `≈`; unknown is `—`.
//!
//! **Statement** ([`statement`]): no boxes. A section is its title (and at
//! its right its one number), then keys on the left and values on the
//! right, every value in mono; from 380 px of panel the rows run in two
//! columns. The panel's other sections (Prompt cache, Session, Files) are
//! the app's ([`crate::chrome`]), on the same helpers. Each fact is drawn
//! once in the panel.
//!
//! **Drawn apart from the app.** The sections are their own view
//! ([`RailStats`]), cached, drawn by the window's root ([`port`], in
//! [`crate::beat::Shell`]) over the place the app's right panel keeps for
//! them ([`AppView::live_slot`]: its height, and where the panel laid it
//! out, its clip with it). The app is not its parent, so it draws again
//! for itself without the app: no render of the transcript, the rail or
//! the panel's other sections. GPUI marks a notified view's ancestors in
//! the dispatch tree dirty; the root is the view's only one, and the app's
//! cached frame is replayed under it, as for a beat
//! ([`crate::beat::BeatLayer`]).
//!
//! **When it draws.** On what it shows changing but the live rate ([`Key`]:
//! the store and its numbers' generations, the panel's look and width,
//! the folds, whether the beat layer runs), checked as the app is told of
//! a change (an observer, before the frame: the same frame), and on its own
//! tick, [`TICK`] (4 Hz), only while a call streams and the view is in the
//! panel's sight ([`crate::pace::Pace::live`], [`Slot::shown`]): scrolled
//! out of it, it neither ticks nor draws; back in it, the frame that shows
//! it starts the tick. A stream's deltas never draw it. Gone still in a
//! turn, once more at the needle's hold's end ([`crate::pace::Pace::hold_end`]:
//! idle revs then). At rest it has no timer. Its numbers step. The dial's needle eases at Full on the beat
//! layer, only while it moves ([`crate::dial::Site`]); Reduced and Off: it
//! steps with the tick.
//!
//! **The pointer.** The view takes it only on its rows that act (its
//! folds, its breakdown's, its tooltips), all inside its padding: over the
//! rest the pointer is over the panel under it, so the panel's hover, its
//! wheel and its scrollbar (whose strip lies under the view's right
//! edge) work there as anywhere in the panel.

use std::cell::Cell;
use std::rc::Rc;
use std::time::{Duration, Instant};

use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::app::{AppView, display, mono, section};
use crate::contents::{Breakdown, Part};
use crate::dial::{self, Drive, Geo};
use crate::fonts::{label, size};
use crate::glyph;
use crate::live::LiveId;
use crate::pace::Latest;
use crate::stats::{Stats, compact};
use crate::theme::{self, Palette};

/// The live numbers' tick.
pub(crate) const TICK: Duration = Duration::from_millis(250);

// ── the layout: fixed lines, so the app knows the height ─────────────────

/// A section's top and bottom padding.
pub(crate) const PAD_T: f32 = 18.;
pub(crate) const PAD_B: f32 = 18.;
/// A section's title line.
const LINE: f32 = 16.;
/// A key and its value.
pub(crate) const ROW: f32 = 22.;
/// CONTEXT's hero: its share at 28 px, its count and window beside it.
const HERO: f32 = 36.;
const HERO_PX: f32 = 28.;
const TOGGLE: f32 = 24.;
const PART: f32 = 20.;
/// A context at least this full is hot (the TUI's `context_bar_color`).
pub(crate) const HOT: f64 = 0.75;

/// The user's folds: NOW, CONTEXT, and the context's breakdown. In memory
/// only.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Ui {
    pub(crate) open: bool,
    pub(crate) ctx: bool,
    pub(crate) parts: bool,
}

impl Default for Ui {
    fn default() -> Self {
        Ui { open: true, ctx: true, parts: false }
    }
}

/// One line of the view.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Line {
    /// NOW's title: its state word, or folded its one number.
    Head,
    /// Folded, its one number and whose, under the title (too wide beside it).
    Summary,
    Dial,
    /// The turn's average, the ghost's square before its key.
    Avg,
    TurnHead,
    /// A running turn's figures' scope, under its title.
    TurnScope,
    /// The turn's tokens' line `i` (two a line in two columns).
    Turn(usize),
    /// Between the sections: the rule.
    Rule,
    /// CONTEXT's title; folded, its share beside it.
    CtxHead,
    /// The share at 28 px; the count over the window.
    Hero,
    /// The grid ([`crate::meter`]), its rail, ticks and numerals.
    Meter,
    Toggle,
    /// The breakdown's row `i`.
    Part(usize),
    /// The tool result `i` of the biggest, under its row.
    Top(usize),
    Note,
}

/// What the lines hang on besides the folds: what is said and how wide
/// it can be.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct Fit {
    /// A turn runs: its figures' scope under THIS TURN.
    pub(crate) scope: bool,
    /// Folded, NOW's rate and whose take their own line.
    pub(crate) summary_below: bool,
}

impl Fit {
    /// For `sh` in a panel `w` px wide, NOW's title `title` px wide (as
    /// drawn: [`now_w`]). Each holds while its words do (a rate's digits
    /// never move a line: it is measured at its widest).
    pub(crate) fn of(sh: &Shown, w: f32, title: f32) -> Fit {
        let room = w - 2. * statement::pad(w);
        let note = sh.speed_note.trim_start_matches("≈ ");
        let widest = if matches!(note, NONE_TIMED | NO_BOUNDS) { format!("{DASH} tok/s {note}") } else { format!("≈00000 tok/s {note}") };
        let beside = title + statement::KEY_GAP + statement::value_w(&widest, summary_size(w));
        Fit { scope: !sh.turn_note.is_empty(), summary_below: beside > room }
    }
}

/// NOW's title as drawn (the app measures it each frame, once: its cache
/// holds it), else as reckoned.
pub(crate) fn now_w(a: &AppView) -> f32 {
    let key = (crate::fonts::label::NOW, size::D_S.to_bits());
    a.widths.borrow().get(&key).copied().unwrap_or_else(|| statement::key_w(crate::fonts::label::NOW))
}

/// The folded summary's size: a note's under 280 px, a value's from 280.
pub(crate) fn summary_size(w: f32) -> f32 {
    if w < 280. { size::META } else { statement::VALUE }
}

/// The view's lines for a panel `w` px wide, each with its top margin and
/// height: NOW, then CONTEXT (its hero, the meter, the breakdown's toggle
/// and, open, the breakdown: the meter is its stack).
pub(crate) fn plan(ui: Ui, parts: Option<&Breakdown>, w: f32, fit: Fit) -> Vec<(Line, f32, f32)> {
    let mut v = vec![(Line::Head, 0., LINE)];
    if !ui.open && fit.summary_below {
        v.push((Line::Summary, 4., LINE));
    }
    if ui.open {
        v.extend([(Line::Dial, 12., Geo::of(w).h), (Line::Avg, 10., ROW), (Line::TurnHead, 14., LINE)]);
        if fit.scope {
            v.push((Line::TurnScope, 0., LINE));
        }
        let lines = 4usize.div_ceil(statement::cols(w));
        v.extend((0..lines).map(|i| (Line::Turn(i), if i == 0 { 6. } else { 0. }, ROW)));
    }
    v.extend([(Line::Rule, PAD_B, 1.), (Line::CtxHead, PAD_T, LINE)]);
    if !ui.ctx {
        return v;
    }
    v.extend([(Line::Hero, 8., HERO), (Line::Meter, 12., meter_grid(w).h), (Line::Toggle, 6., TOGGLE)]);
    if let Some(b) = parts.filter(|_| ui.parts) {
        for (i, r) in b.rows.iter().enumerate() {
            v.push((Line::Part(i), if i == 0 { 8. } else { 0. }, PART));
            if r.part == Part::ToolResults {
                v.extend((0..b.top.len()).map(|j| (Line::Top(j), 0., PART)));
            }
        }
        v.push((Line::Note, 6., LINE));
    }
    v
}

/// The meter's grid in a panel `w` px wide: its padding's width.
pub(crate) fn meter_grid(w: f32) -> crate::meter::Grid {
    crate::meter::Grid::of(w - 2. * statement::pad(w))
}

/// The view's height for `plan`.
pub(crate) fn height(plan: &[(Line, f32, f32)]) -> f32 {
    PAD_T + PAD_B + plan.iter().map(|(_, mt, h)| mt + h).sum::<f32>()
}

// ── Statement: the panel's sections' parts ──────────────────────────────

/// The panel's Statement layout, shared with the app's sections
/// ([`crate::chrome`]): padding by width, the column rule, a section's
/// title line, a key and its value, the rows in columns, a note.
pub(crate) mod statement {
    use gpui_kit::component::{h_flex, v_flex};
    use gpui_kit::*;

    use super::ROW;
    use crate::app::{display, mono};
    use crate::fonts::size;
    use crate::theme::Palette;

    /// Between two columns of rows; between a key and its value at least.
    pub(crate) const COL_GAP: f32 = 28.;
    pub(crate) const KEY_GAP: f32 = 12.;
    /// A value's size, a note's.
    pub(crate) const VALUE: f32 = 13.;

    /// The panel's padding: 16 px under 280, 20 from 280, 24 from 380.
    pub(crate) fn pad(w: f32) -> f32 {
        if w < 280. {
            16.
        } else if w < 380. {
            20.
        } else {
            24.
        }
    }

    /// Rows a line: two from 380 px.
    pub(crate) fn cols(w: f32) -> usize {
        if w >= 380. { 2 } else { 1 }
    }

    /// A display key's width, at most (the tracked caps at 12 px, measured
    /// in the embedded face: at most 6 px a character).
    pub(crate) fn key_w(key: &str) -> f32 {
        6. * key.chars().count() as f32
    }

    /// A mono value's width (0.6 em a character).
    pub(crate) fn value_w(value: &str, size: f32) -> f32 {
        0.6 * size * value.chars().count() as f32
    }

    /// The columns `rows` (key, value) take in a panel `w` px wide: two
    /// from 380 px when every row fits its column, else one (the guard:
    /// a row never runs into its neighbour).
    pub(crate) fn fit(w: f32, rows: &[(&str, &str)]) -> usize {
        let col = (w - 2. * pad(w) - COL_GAP) / 2.;
        let fits = rows.iter().all(|(k, v)| key_w(k) + KEY_GAP + value_w(v, VALUE) <= col);
        if cols(w) == 2 && fits { 2 } else { 1 }
    }

    /// A section's title line: its title, and at its right its one number
    /// (`lead`, mono, in its colour) or what it holds.
    pub(crate) fn head(title: &'static str, lead: Option<Div>, p: &Palette) -> Div {
        h_flex()
            .w_full()
            .h(px(16.))
            .items_center()
            .child(display(title, size::D_S, p.header).flex_none().debug_selector(move || format!("title {title}")))
            .child(spacer())
            .children(lead)
    }

    /// A value as drawn: mono, an estimate's `≈` dim before it.
    pub(crate) fn value(v: impl Into<SharedString>, size: f32, color: Hsla, p: &Palette) -> Div {
        let v: SharedString = v.into();
        match v.strip_prefix('≈') {
            Some(rest) => h_flex().flex_none().child(mono("≈", size, p.dim_ch)).child(mono(rest.to_string(), size, color)),
            None => h_flex().flex_none().child(mono(v, size, color)),
        }
    }

    /// Between a key and its value: what is left, [`KEY_GAP`] at least.
    pub(crate) fn spacer() -> Div {
        div().flex_1().min_w(px(KEY_GAP))
    }

    /// A key on the left and its value on the right, 22 px; `sel` names
    /// both (`{sel}-key KEY`, `{sel} VALUE`) and the fact ([`super::facts`]).
    pub(crate) fn row(key: &'static str, v: impl Into<SharedString>, color: Hsla, sel: &'static str, p: &Palette) -> Div {
        let v: SharedString = v.into();
        super::facts::drawn(sel, Some(key), &v);
        let shown = v.clone();
        h_flex()
            .w_full()
            .h(px(ROW))
            .items_center()
            .child(display(key, size::D_S, p.dim_ch).flex_none().debug_selector(move || format!("{sel}-key {key}")))
            .child(spacer())
            .child(value(v, VALUE, color, p).debug_selector(move || format!("{sel} {shown}")))
    }

    /// `rows` in `cols` columns, filled down then across (as the mock's
    /// CSS columns): `ceil(n / cols)` lines.
    pub(crate) fn columns(rows: Vec<Div>, cols: usize) -> Div {
        let per = rows.len().div_ceil(cols.max(1)).max(1);
        let mut line = h_flex().w_full().items_start().gap(px(COL_GAP));
        let mut it = rows.into_iter();
        for _ in 0..cols.max(1) {
            line = line.child(v_flex().flex_1().min_w_0().children(it.by_ref().take(per)));
        }
        line
    }

    /// A note: mono 12, dim; it wraps.
    pub(crate) fn note(text: impl Into<SharedString>, color: Hsla) -> Div {
        mono(text, size::META, color).whitespace_normal()
    }
}

/// Tests: the facts the panel drew, by section, each section's as its
/// last draw drew them (its name, and its key's and its value's debug
/// selectors): no fact twice, none cut or run into its key.
pub(crate) mod facts {
    /// A fact drawn: its name, its key's selector (none: a section's
    /// lead), its value's.
    #[cfg(test)]
    #[derive(Clone, Debug, PartialEq)]
    pub(crate) struct Fact {
        pub(crate) name: &'static str,
        pub(crate) key: Option<String>,
        pub(crate) value: String,
    }

    #[cfg(test)]
    thread_local! {
        static DRAWN: std::cell::RefCell<std::collections::BTreeMap<&'static str, Vec<Fact>>> = Default::default();
        static NOW: std::cell::Cell<&'static str> = const { std::cell::Cell::new("") };
    }

    /// A section starts drawing: its facts so far are gone.
    pub(crate) fn begin(_section: &'static str) {
        #[cfg(test)]
        {
            NOW.with(|n| n.set(_section));
            DRAWN.with(|d| d.borrow_mut().insert(_section, Vec::new()));
        }
    }

    /// Fact `name` drawn in the section drawing: its key `key` (none: a
    /// lead), its value `value`, as their selectors name them.
    pub(crate) fn drawn(_name: &'static str, _key: Option<&str>, _value: &str) {
        #[cfg(test)]
        {
            let s = NOW.with(|n| n.get());
            let f = Fact { name: _name, key: _key.map(|k| format!("{_name}-key {k}")), value: format!("{_name} {_value}") };
            DRAWN.with(|d| d.borrow_mut().entry(s).or_default().push(f));
        }
    }

    /// Every fact drawn, with its section.
    #[cfg(test)]
    pub(crate) fn all() -> Vec<(&'static str, Fact)> {
        DRAWN.with(|d| d.borrow().iter().flat_map(|(s, v)| v.iter().map(move |f| (*s, f.clone()))).collect())
    }
}

// ── what it shows, as text ───────────────────────────────────────────────

/// The section's state word.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum State {
    Streaming,
    Waiting,
    Running,
    Idle,
    /// Detached or a cached tab: the numbers as last seen.
    Seen,
}

impl State {
    fn word(self) -> &'static str {
        match self {
            State::Streaming => "streaming",
            State::Waiting => "waiting",
            State::Running => "running",
            State::Idle => "idle",
            State::Seen => "last seen",
        }
    }
}

const DASH: &str = "—";
/// A running turn's figures' scope: its ended calls', and the open call's
/// estimate in OUT.
const ENDED: &str = "ended calls";
const ENDED_OPEN: &str = "ended calls + ≈ open";
/// Whose rate the odometer reads (`≈`: an estimate, drawn before it).
const LIVE: &str = "≈ live";
const STREAM: &str = "≈ stream";
const LAST: &str = "last call";
const NO_BOUNDS: &str = "no call boundaries";
const NONE_TIMED: &str = "no call timed yet";
/// Every one, as the odometer's caption says it.
#[cfg(test)]
pub(crate) const SPEED_NOTES: [&str; 5] = [LIVE, STREAM, LAST, NO_BOUNDS, NONE_TIMED];
/// The context's words' qualifications.
const NOT_MEASURED: &str = "not measured";
const NO_WINDOW: &str = "no window size";
/// The session's spend is the daemon's whole spend: the keep-warm pings'
/// in it. Said once, under it.
pub(crate) const COST_NOTE: &str = "spend incl. keep-warm";

/// A rate in a fixed width (five characters: no jitter as it moves). One
/// that would round past five places says its bound, `>99k`: never a
/// capped figure.
pub(crate) fn rate(r: Option<f64>) -> String {
    match r {
        Some(r) if r >= MAX_RATE => format!("{:>5}", OVER),
        Some(r) if r >= 999.95 => format!("{r:>5.0}"),
        Some(r) => format!("{r:>5.1}"),
        None => format!("{DASH:>5}"),
    }
}

/// The first rate past the hero's five places, and what it reads.
const MAX_RATE: f64 = 99_999.5;
const OVER: &str = ">99k";

/// A turn's average rate (its bound past the hero's).
pub(crate) fn avg(a: f64) -> String {
    if a >= MAX_RATE { format!("{OVER} tok/s") } else { format!("{a:.1} tok/s") }
}

/// Seconds, as a latency: `0.84 s`, `12.3 s`, `125 s`.
pub(crate) fn secs(s: f64) -> String {
    if s < 10. {
        format!("{s:.2} s")
    } else if s < 100. {
        format!("{s:.1} s")
    } else {
        format!("{s:.0} s")
    }
}

/// `1 call`, `2 calls`; `—` unknown.
pub(crate) fn calls_note(calls: &str) -> String {
    match calls {
        "1" => "1 call".into(),
        DASH => DASH.into(),
        n => format!("{n} calls"),
    }
}

/// What the section shows, as text: made per draw from the store, `now`.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Shown {
    pub(crate) state: State,
    /// The output rate, its note (`≈ live`, `≈ stream`, `last call`), and
    /// whether it is the estimate.
    pub(crate) speed: String,
    pub(crate) speed_note: &'static str,
    pub(crate) speed_est: bool,
    /// What the dial's needle reads ([`dial::Needle`]).
    pub(crate) needle: dial::Needle,
    pub(crate) ttft: String,
    pub(crate) avg: String,
    /// The average, for the dial's ghost.
    pub(crate) avg_v: Option<f64>,
    /// The average's key.
    pub(crate) avg_label: &'static str,
    pub(crate) calls: String,
    /// The turn running (`THIS TURN`) or the last.
    pub(crate) turn_label: &'static str,
    /// The turn's figures' scope (said under THIS TURN while it runs).
    pub(crate) turn_note: &'static str,
    /// In, out, cache read, cache write; out may be `≈` (a call streaming).
    pub(crate) turn: [String; 4],
    /// `88.2k of 200k tokens`, or why not: as one line, and in its parts
    /// (the count, and why not more).
    pub(crate) ctx: String,
    /// The hero's count (or `not measured`), and under it the window
    /// (`of 200k tokens`) or why there is no share.
    pub(crate) ctx_n: String,
    pub(crate) ctx_of: String,
    pub(crate) ratio: Option<f64>,
    pub(crate) summary: String,
}

impl Shown {
    /// Every number of the turn shown is that turn's, every number of a
    /// call that call's: none is borrowed from one before. A turn not seen
    /// whole ([`crate::pace::Turn::whole`]) has none.
    pub(crate) fn of(s: &Stats, now: Instant, seen: bool) -> Self {
        let p = &s.pace;
        let live = !seen && p.streaming(now);
        let waiting = !seen && p.waiting();
        let state = if seen {
            State::Seen
        } else if live {
            State::Streaming
        } else if waiting {
            State::Waiting
        } else if p.running() {
            State::Running
        } else {
            State::Idle
        };
        // The odometer reads what the needle does (Shady #145 R2 P2-1): a
        // streaming call's own estimate once it has one (an unbounded
        // call's is the stream's, said so); else (its first half second, a
        // stream resuming: the needle holding or idling) the last call's
        // real rate, or why none.
        let rated = if live { p.rate(now) } else { None };
        let (speed, speed_note, speed_est) = match (rated, p.latest) {
            (Some(r), _) if p.call_unbounded() => (rate(Some(r)), STREAM, true),
            (Some(r), _) => (rate(Some(r)), LIVE, true),
            (None, Latest::Timed(r)) => (rate(Some(r)), LAST, false),
            (None, Latest::Untimed) => (rate(None), LAST, false),
            (None, Latest::Unbounded) => (rate(None), NO_BOUNDS, false),
            (None, Latest::None) => (rate(None), NONE_TIMED, false),
        };
        let turn = p.turn().filter(|t| t.whole);
        let ttft = match (waiting, turn.and_then(|t| t.ttft)) {
            (true, _) => "…".into(),
            (false, Some(t)) => secs(t),
            (false, None) => DASH.into(),
        };
        let avg_v = turn.and_then(|t| t.avg());
        let avg = avg_v.map_or_else(|| DASH.into(), avg);
        // The responses the turn began, the open one with them: told only
        // where each began with its `ResponseStart` (none unbounded), and
        // one at least.
        let calls = turn.filter(|t| !t.unbounded).map(|t| t.begun).filter(|&n| n > 0);
        let calls = calls.map_or_else(|| DASH.into(), |n| n.to_string());
        let turn_label = if p.running() { label::THIS_TURN } else { label::LAST_TURN };
        let streaming_out = (!seen).then(|| p.call_out()).flatten().filter(|_| p.running());
        // A running turn's prompt figures and average are its ended calls'
        // (the open call's come with its `Usage`), said so; OUT holds the
        // open call's estimate too, when it has one.
        let (avg_label, turn_note) = match (p.running(), streaming_out.is_some_and(|n| n > 0)) {
            (false, _) => (label::TURN_AVG, ""),
            (true, false) => (label::ENDED_AVG, ENDED),
            (true, true) => (label::ENDED_AVG, ENDED_OPEN),
        };
        let turn = match turn {
            Some(t) => {
                // Output not said by a `Usage` (the call streaming, calls that
                // ended without one) is the estimate; their prompts unknown.
                // Nothing said and nothing estimated is not a known zero, nor
                // is a turn no call of which said its `Usage` (so far).
                let est = streaming_out.unwrap_or(0) + t.unreported_out();
                let said = t.calls > 0;
                let out = match (est > 0 || t.unreported > 0, t.used.output + est) {
                    (true, 0) => DASH.into(),
                    (true, n) => format!("≈{}", compact(n)),
                    (false, n) if said => compact(n),
                    (false, _) => DASH.into(),
                };
                let known = |n: u64| if t.unreported > 0 || !said { DASH.into() } else { compact(n) };
                [known(t.used.input), out, known(t.used.cache_read), known(t.used.cache_write)]
            }
            None => std::array::from_fn(|_| DASH.into()),
        };
        let window = s.view.as_ref().map(|v| v.context_window).filter(|&w| w > 0);
        let ratio = s.context_ratio();
        // As the measure stands: no call's prompt measured (none seen, or
        // none told apart), not "no call".
        let (ctx_count, ctx_why) = match (s.context, window) {
            (Some(c), Some(w)) => (format!("{} of {} tokens", compact(c), compact(w)), None),
            (Some(c), None) => (format!("{} tokens", compact(c)), Some(NO_WINDOW)),
            (None, Some(w)) => (format!("{DASH} of {} tokens", compact(w)), Some(NOT_MEASURED)),
            (None, None) => (NOT_MEASURED.into(), Some(NO_WINDOW)),
        };
        let ctx = match ctx_why {
            Some(why) => format!("{ctx_count} · {why}"),
            None => ctx_count,
        };
        let (ctx_n, ctx_of) = match (s.context, window) {
            (Some(c), Some(w)) => (compact(c), format!("of {} tokens", compact(w))),
            (Some(c), None) => (compact(c), format!("tokens · {NO_WINDOW}")),
            (None, Some(w)) => (NOT_MEASURED.into(), format!("of {} tokens", compact(w))),
            (None, None) => (NOT_MEASURED.into(), NO_WINDOW.into()),
        };
        let lead = if speed_est { format!("≈{} tok/s", speed.trim()) } else { format!("{} tok/s", speed.trim()) };
        // Whose rate, as the dial says it (`live`, `last call`, ...): a
        // call ended long ago never reads as the current one's.
        let summary = format!("{lead} {}", speed_note.trim_start_matches("≈ "));
        Shown {
            state,
            speed,
            speed_note,
            speed_est,
            needle: needle(p, rated, seen, now),
            ttft,
            avg,
            avg_v,
            avg_label,
            calls,
            turn_label,
            turn_note,
            turn,
            ctx,
            ctx_n,
            ctx_of,
            ratio,
            summary,
        }
    }
}

/// What the needle reads at `now` ([`dial::Needle`]): a streaming call's
/// live rate (`rated`, the odometer's too); in a turn with none (a tool's
/// run, the wait for the next call, a pause, a call's first half second),
/// the last held [`crate::pace::HOLD`], then idle revs; no turn, or as
/// last seen: off.
fn needle(p: &crate::pace::Pace, rated: Option<f64>, seen: bool, now: Instant) -> dial::Needle {
    if seen || !p.running() {
        dial::Needle::Off
    } else if let Some(r) = rated {
        dial::Needle::Live(r)
    } else if let Some(r) = p.held(now) {
        dial::Needle::Held(r)
    } else {
        dial::Needle::Idle
    }
}

/// Folded NOW's one line: the rate, and whose.
fn summary(sh: &Shown, w: f32, p: &Palette) -> Div {
    let t = sh.summary.clone();
    mono(sh.summary.clone(), summary_size(w), p.prose_ch).flex_none().debug_selector(move || format!("live-summary {t}"))
}

/// A part's colour: the theme's own roles.
pub(crate) fn part_color(part: Part, p: &Palette) -> Hsla {
    match part {
        Part::System => p.s1,
        Part::Rest => p.rest_mark,
        Part::Compaction => p.unread_mark_ch,
        Part::User => p.you_bar,
        Part::Assistant => p.s2,
        Part::Thinking => p.s3,
        Part::ToolCalls => p.s4,
        Part::ToolResults => p.s5,
        Part::Images => p.warn_mark_ch,
    }
}

// ── the place the app keeps, and the root's port ─────────────────────────

/// The view's place in the app's right panel: where it was laid out
/// (and its clip), and whose numbers, as the app's last frame drew them.
#[derive(Default)]
pub(crate) struct Slot {
    at: Cell<Option<(Bounds<Pixels>, ContentMask<Pixels>)>>,
    of: Cell<Option<(LiveId, bool, f32)>>,
    /// The height the app's last frame kept for it.
    held: Cell<f32>,
}

impl Slot {
    /// An app frame starts: no place until its panel lays one out.
    pub(crate) fn clear(&self) {
        self.at.set(None);
        self.of.set(None);
    }

    /// In the panel's view: laid out, and not wholly outside its clip
    /// (scrolled out of it, under a folding panel's edge). A place laid out
    /// out of sight is kept (the panel scrolls by it) but draws and ticks
    /// nothing.
    pub(crate) fn shown(&self) -> bool {
        self.at.get().is_some_and(|(b, m)| b.intersects(&m.bounds))
    }

    /// Tests: where it was laid out.
    #[cfg(test)]
    pub(crate) fn bounds(&self) -> Option<Bounds<Pixels>> {
        self.at.get().map(|(b, _)| b)
    }

    /// Tests: whose numbers, faded or not, how wide, as the app's last
    /// frame laid it out.
    #[cfg(test)]
    pub(crate) fn of(&self) -> Option<(LiveId, bool, f32)> {
        self.of.get()
    }
}

/// The instant the section reads store `s` at ([`crate::pace::Pace::at`]):
/// what it shows that moves on time alone (the stream gone still, the live
/// rate) is read there, never at the wall clock, by the app's place for
/// it, its draw and its timer alike. The clock's only where no live event
/// was heard since an attach: nothing it shows moves on time then.
pub(crate) fn seen_at(s: &Stats, a: &AppView) -> Instant {
    s.pace.at().unwrap_or_else(|| a.fx.clock())
}

impl AppView {
    /// The view's place in the right panel, `w` px wide, for store `live`
    /// (`faded`: its numbers as last seen): as tall as its lines, and
    /// recording where it was laid out as it is ([`Slot`]).
    pub(crate) fn live_slot(&self, live: LiveId, faded: bool, w: f32) -> AnyElement {
        let h = self.live_height(live, faded, w);
        self.stats_slot.of.set(Some((live, faded, w)));
        self.stats_slot.held.set(h);
        let slot = self.stats_slot.clone();
        div()
            .debug_selector(|| "right-live-slot".into())
            .w_full()
            .h(px(h))
            .flex_none()
            .child(canvas(move |b, window, _| slot.at.set(Some((b, window.content_mask()))), |_, _, _, _| {}).size_full())
            .into_any_element()
    }

    /// The view's height for store `live` in a panel `w` px wide: its
    /// lines' as the store says them at its instant ([`seen_at`]).
    pub(crate) fn live_height(&self, live: LiveId, faded: bool, w: f32) -> f32 {
        let s = &self.model.lives[live].stats;
        let parts = (self.stats_ui.ctx && self.stats_ui.parts).then(|| s.breakdown());
        let fit = Fit::of(&Shown::of(s, seen_at(s, self), faded), w, now_w(self));
        height(&plan(self.stats_ui, parts.as_deref(), w, fit))
    }

    /// What the section shows changed (but the live rate), and whether
    /// its numbers move on their own now (its tick runs). Its instant
    /// past a hold's end (whoever took it there) is a change.
    pub(crate) fn live_key(&self, cx: &App) -> (Key, bool) {
        let live = self.panes.cur.live;
        let l = &self.model.lives[live];
        let detached = l.stats.detached && l.active.is_none();
        let faded = detached || self.opening();
        let key = Key {
            live,
            gens: (l.stats.rev, l.stats.pace.rev),
            faded,
            ui: self.stats_ui,
            p: theme::palette(cx),
            layered: self.fx.layered(),
            holds: !faded && l.stats.pace.hold_end().is_some(),
            plate: !faded && plate_end(&l.stats, seen_at(&l.stats, self)).is_some(),
        };
        // Ticking only where the last frame showed it (a folded panel, a
        // view's tab, scrolled out of the panel's view: nothing to tick for).
        (key, self.stats_slot.shown() && !faded && l.stats.pace.live_at())
    }

    /// The app lays the section's place out this frame: the section takes
    /// the clock with it ([`crate::pace::Pace::settle`]), the app's place
    /// and the section's draw reading that instant.
    fn settle_live(&mut self) {
        let now = self.fx.clock();
        let live = self.panes.cur.live;
        if let Some(l) = self.model.lives.get_mut(live) {
            l.stats.pace.settle(now);
        }
    }

    /// NOW's fold, or the context's breakdown's.
    pub(crate) fn toggle_live(&mut self, parts: bool, cx: &mut Context<Self>) {
        if parts {
            self.stats_ui.parts = !self.stats_ui.parts;
        } else {
            self.stats_ui.open = !self.stats_ui.open;
        }
        cx.notify();
    }

    /// CONTEXT's fold.
    pub(crate) fn toggle_ctx(&mut self, cx: &mut Context<Self>) {
        self.stats_ui.ctx = !self.stats_ui.ctx;
        cx.notify();
    }
}

/// What the section draws from, but the clock (save whether the needle
/// holds at the section's instant).
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Key {
    live: LiveId,
    gens: (u64, u64),
    faded: bool,
    ui: Ui,
    p: Palette,
    /// The needle is the beat layer's (else the view draws it).
    layered: bool,
    /// The needle holds at the section's instant ([`crate::pace::Pace::hold_end`]):
    /// the app taking the clock past the hold's end before its timer's
    /// turn draws the needle off it (Shady #145 R3), else none would.
    holds: bool,
    /// The unit plate says a new peak at the section's instant: its end
    /// is a change, as a hold's.
    plate: bool,
}

/// When the unit plate's `PEAK n` ends, if it shows at `at` (a new peak
/// of the store's model, under [`dial::PLATE`] old): the section's one
/// draw then, as at a hold's end.
fn plate_end(s: &Stats, at: Instant) -> Option<Instant> {
    let (_, t) = dial::new_peak(&s.view.as_ref()?.model, at)?;
    Some(t + dial::PLATE).filter(|end| at < *end)
}

/// The view, drawn by the window's root at the app's [`Slot`], when it
/// is in the panel's view.
pub(crate) struct Port {
    stats: Entity<RailStats>,
    slot: Rc<Slot>,
}

pub(crate) fn port(view: &Entity<RailStats>, slot: &Rc<Slot>) -> Port {
    Port { stats: view.clone(), slot: slot.clone() }
}

impl IntoElement for Port {
    type Element = Self;

    fn into_element(self) -> Self {
        self
    }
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
        if !self.slot.shown() {
            // Out of sight: no needle for the layer to paint.
            self.stats.update(cx, |s, cx| s.unseen(cx));
            return None;
        }
        let (b, mask) = self.slot.at.get()?;
        // In sight this frame (scrolled back into the panel's view, say):
        // its tick runs if its numbers move, with no event to start it.
        self.stats.update(cx, |s, cx| s.arm(cx));
        // Cached: drawn again only when notified, or when its place or
        // clip moves (both are in GPUI's cache key).
        let mut el =
            AnyView::from(self.stats.clone()).cached(StyleRefinement::default().w(b.size.width).h(b.size.height)).into_any_element();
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

pub(crate) struct RailStats {
    app: WeakEntity<AppView>,
    slot: Rc<Slot>,
    key: Option<Key>,
    tick: Option<Task<()>>,
    /// Its one draw at the needle's hold's end ([`crate::pace::Pace::hold_end`]),
    /// and the reading and the end it is for ([`Hold`]).
    hold: Option<(Hold, Task<()>)>,
    _watch: Subscription,
    /// Renders and ticks so far (tests, the bench).
    pub(crate) renders: u64,
    pub(crate) ticks: u64,
    /// Nanoseconds in its renders (the bench).
    pub(crate) render_ns: u64,
    /// The dial's moving parts ([`crate::dial::Drive`]), and its scale's top
    /// with the model and the measured call it was made for: recomputed
    /// when a call ends, only raised while one streams.
    drive: Drive,
    top: Option<(f64, Option<String>, u64)>,
    /// The meter as last drawn, and what moves in it since the context
    /// changed (from what, how, when): the layer's until it ends.
    fill: Option<crate::meter::Fill>,
    moving: Option<(crate::meter::Fill, crate::meter::Move, Instant)>,
    /// The odometer as last drawn (its number, whose rate), and its roll.
    odo: Option<(dial::Odo, &'static str)>,
    roll: Option<dial::Roll>,
    /// Whose reading the needle last showed: the store, its session, and
    /// whether as last seen ([`Reading`]).
    reading: Option<Reading>,
    /// Tests: called at each [`Step`] of its tick.
    #[cfg(test)]
    pub(crate) step: Option<Rc<dyn Fn(Step)>>,
    /// Tests: its draws whose lines were not as tall as the app's place
    /// for them: (theirs, the place's).
    #[cfg(test)]
    pub(crate) misfits: Vec<(f32, f32)>,
}

/// Tests: a point of its tick a test acts at (the clock moved on there,
/// as a display frame may come a while after a tick).
#[cfg(test)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Step {
    /// The app told of (its instant taken), its frame not yet laid out.
    Seen,
    /// Its height checked, its timer not yet decided.
    Fitted,
    /// The tick done, its draw not yet painted.
    Ticked,
    /// Its timer at a hold's end fired.
    Hold,
}

impl RailStats {
    /// The section of `app`'s window, at `slot`: it watches the app for
    /// what it shows changing.
    pub(crate) fn new(app: &Entity<AppView>, slot: Rc<Slot>, cx: &mut Context<Self>) -> Self {
        let watch = cx.observe(app, |this, app, cx| {
            // Told before its frame: the app lays out after this.
            app.update(cx, |a, _| a.settle_live());
            #[cfg(test)]
            this.stepped(Step::Seen);
            let (key, live) = app.read(cx).live_key(cx);
            this.sync(key, live, cx);
        });
        RailStats {
            app: app.downgrade(),
            slot,
            key: None,
            tick: None,
            hold: None,
            _watch: watch,
            renders: 0,
            ticks: 0,
            render_ns: 0,
            drive: Drive::rest(&dial::Reading::off(), Instant::now(), false),
            top: None,
            fill: None,
            moving: None,
            odo: None,
            roll: None,
            reading: None,
            #[cfg(test)]
            step: None,
            #[cfg(test)]
            misfits: Vec::new(),
        }
    }

    /// The app changed: draw again if what is shown did (its instant past
    /// a hold's end, say), and tick while the numbers move on their own;
    /// else its draw at a hold's end only for the reading that holds now
    /// (a turn ended, or the hold over: none).
    fn sync(&mut self, key: Key, live: bool, cx: &mut Context<Self>) {
        if self.key != Some(key) {
            self.key = Some(key);
            cx.notify();
        }
        if live && self.tick.is_none() {
            self.start(cx);
        } else {
            self.arm_hold(cx);
        }
    }

    /// Its tick, if its numbers move and none runs; else its draw at the
    /// hold's end, if the needle holds.
    fn arm(&mut self, cx: &mut Context<Self>) {
        if self.tick.is_none() && self.moving(cx) {
            self.start(cx);
        } else {
            self.arm_hold(cx);
        }
    }

    /// The needle holds the last live rate (its store's turn running, no
    /// call streaming, in the panel's view): one draw at the hold's end,
    /// the needle to idle revs, and no timer after it. Never with the
    /// tick (it arms this as it ends). The draw is the reading's on screen
    /// and its end's (Shady #145 R2 P2-3): one armed for another (another
    /// store or session, a turn over, a detach, out of sight, another
    /// end) goes, and the one wanted now is armed.
    fn arm_hold(&mut self, cx: &mut Context<Self>) {
        if self.tick.is_some() {
            return;
        }
        let due = self.hold_due(cx);
        if self.hold.as_ref().map(|(h, _)| h) == due.as_ref() {
            return;
        }
        self.hold = None;
        let (Some(h), Some(app)) = (due, self.app.upgrade()) else { return };
        let wait = h.end.saturating_duration_since(app.read(cx).fx.clock());
        let armed = h.clone();
        let task = cx.spawn(async move |this, cx| {
            cx.background_executor().timer(wait).await;
            let _ = this.update(cx, |s, cx| {
                s.hold = None;
                #[cfg(test)]
                s.stepped(Step::Hold);
                // Still what it was armed for: its draw (else nothing of
                // another reading's is drawn on its clock).
                if s.hold_due(cx).as_ref() == Some(&armed) {
                    s.settle(cx);
                    cx.notify();
                }
                // Its clock short of the end: the rest; another's: its own.
                s.arm_hold(cx);
            });
        });
        self.hold = Some((h, task));
    }

    /// The draw at a hold's end wanted now: the reading the panel shows
    /// (in its view, live), if its needle holds at the section's instant,
    /// or its unit plate says a new peak (the first end of the two).
    fn hold_due(&self, cx: &App) -> Option<Hold> {
        let (live, faded, _) = self.slot.of.get().filter(|(_, faded, _)| !faded && self.slot.shown())?;
        let app = self.app.upgrade()?;
        let a = app.read(cx);
        let s = &a.model.lives.get(live)?.stats;
        // The first of the needle's hold's end and the peak plate's.
        let end = [s.pace.hold_end(), plate_end(s, seen_at(s, a))].into_iter().flatten().min()?;
        Some(Hold { reading: Reading { live, session: s.session.clone(), faded }, end })
    }

    fn start(&mut self, cx: &mut Context<Self>) {
        // A stream again: the tick draws the needle on.
        self.hold = None;
        self.tick = Some(cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(TICK).await;
                // Out of the panel's view: it stops, drawing nothing; in
                // it, it draws (the last time as its call goes still).
                let go = this
                    .update(cx, |s, cx| {
                        if !s.slot.shown() {
                            return false;
                        }
                        s.ticks += 1;
                        s.settle(cx);
                        #[cfg(test)]
                        s.stepped(Step::Fitted);
                        cx.notify();
                        let go = s.moving(cx);
                        #[cfg(test)]
                        s.stepped(Step::Ticked);
                        go
                    })
                    .unwrap_or(false);
                if !go {
                    break;
                }
            }
            let _ = this.update(cx, |s, cx| {
                s.tick = None;
                s.arm_hold(cx);
            });
        }));
    }

    /// The tick takes the clock, once ([`crate::pace::Pace::settle`]): its
    /// draw, its timer's decision and the app's place read that instant,
    /// none the wall clock, so a frame painted later draws what was
    /// measured. Its lines' height moved at it (a stream gone still:
    /// folded, its rate and whose may take a line under NOW's title): the
    /// app lays its place out again, this frame, once (its frame keeps the
    /// new height). A tick that moves no line draws no app frame. The app
    /// is no parent of the view: a draw of the view alone never resizes it.
    fn settle(&mut self, cx: &mut Context<Self>) {
        let Some(app) = self.app.upgrade() else { return };
        let Some((live, faded, w)) = self.slot.of.get() else { return };
        let held = self.slot.held.get();
        app.update(cx, |a, cx| {
            let now = a.fx.clock();
            let Some(l) = a.model.lives.get_mut(live) else { return };
            l.stats.pace.settle(now);
            if a.live_height(live, faded, w) != held {
                cx.notify();
            }
        });
        // It draws at this instant: what the app's next change is told
        // apart from (a hold it drew over is no change then).
        self.key = Some(app.read(cx).live_key(cx).0);
    }

    /// Its numbers move on their own: in the panel's view, of a store whose
    /// pace is live at its instant.
    fn moving(&self, cx: &App) -> bool {
        let Some(app) = self.app.upgrade() else { return false };
        let a = app.read(cx);
        self.slot.shown()
            && self.slot.of.get().is_some_and(|(live, faded, _)| !faded && a.model.lives.get(live).is_some_and(|l| l.stats.pace.live_at()))
    }

    #[cfg(test)]
    fn stepped(&self, at: Step) {
        if let Some(f) = self.step.clone() {
            f(at);
        }
    }

    /// Tests: its tick runs.
    #[cfg(test)]
    pub(crate) fn ticking(&self) -> bool {
        self.tick.is_some()
    }

    /// Tests: its draw at the hold's end is due.
    #[cfg(test)]
    pub(crate) fn holding(&self) -> bool {
        self.hold.is_some()
    }

    /// Tests: the hold's end its draw is due at.
    #[cfg(test)]
    pub(crate) fn hold_at(&self) -> Option<Instant> {
        self.hold.as_ref().map(|(h, _)| h.end)
    }

    fn toggle(&mut self, parts: bool, cx: &mut Context<Self>) {
        let _ = self.app.update(cx, |a, cx| a.toggle_live(parts, cx));
    }

    fn toggle_ctx(&mut self, cx: &mut Context<Self>) {
        let _ = self.app.update(cx, |a, cx| a.toggle_ctx(cx));
    }

    /// Out of the panel's sight: the layer has no needle to paint, and
    /// no draw is due at a hold's end (back in sight, it is armed again).
    fn unseen(&mut self, cx: &mut Context<Self>) {
        self.hold = None;
        if let Some(a) = self.app.upgrade() {
            let fx = &a.read(cx).fx;
            fx.dial.set(None);
            fx.meter.set(None);
        }
    }

    /// Tests: the needle as it stands.
    #[cfg(test)]
    pub(crate) fn chase(&self) -> dial::Chase {
        self.drive.chase
    }

    /// Tests: the dial's moving parts as they stand.
    #[cfg(test)]
    pub(crate) fn drive(&self) -> Drive {
        self.drive
    }

    /// Tests: the odometer's roll as last drawn, and its number and source.
    #[cfg(test)]
    pub(crate) fn roll(&self) -> Option<dial::Roll> {
        self.roll
    }

    #[cfg(test)]
    pub(crate) fn odo(&self) -> Option<(dial::Odo, &'static str)> {
        self.odo
    }

    /// Tests: the meter as last drawn, and whether something in it moves.
    #[cfg(test)]
    pub(crate) fn meter_fill(&self) -> (Option<crate::meter::Fill>, bool) {
        (self.fill, self.moving.is_some())
    }

    /// Tests: the dial's scale top as last drawn.
    #[cfg(test)]
    pub(crate) fn top(&self) -> Option<f64> {
        self.top.as_ref().map(|t| t.0)
    }
}

impl Render for RailStats {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let at = Instant::now();
        self.renders += 1;
        let el = self.draw(cx);
        self.render_ns += at.elapsed().as_nanos() as u64;
        el
    }
}

/// Whose reading the dial shows: a store's session, live or as last seen.
#[derive(Clone, Debug, PartialEq)]
struct Reading {
    live: LiveId,
    session: Option<String>,
    faded: bool,
}

/// What a draw at a hold's end is for: the reading, and its hold's end.
#[derive(Clone, Debug, PartialEq)]
struct Hold {
    reading: Reading,
    end: Instant,
}

/// The trip readout's width: `TTFT 125 s` at 12, with its padding (the
/// odometer's is the dial's: [`Geo::odo`]).
const TRIP_W: f32 = 96.;

impl RailStats {
    fn draw(&mut self, cx: &Context<Self>) -> AnyElement {
        let Some(app) = self.app.upgrade() else { return div().into_any_element() };
        let Some((live, faded, w)) = self.slot.of.get() else { return div().into_any_element() };
        let a = app.read(cx);
        // Drawn again: the needle (and the meter's moving cells) are the
        // layer's only if this draw says so.
        a.fx.dial.set(None);
        a.fx.meter.set(None);
        let Some(l) = a.model.lives.get(live) else { return div().into_any_element() };
        let s = &l.stats;
        let ui = a.stats_ui;
        // What it says at its instant; the needle moves on the clock.
        let (at, now) = (seen_at(s, a), a.fx.clock());
        let full = theme::palette(cx);
        let p = if faded { full.faded() } else { full };
        let p = &p;
        let shown = Shown::of(s, at, faded);
        let parts = (ui.ctx && ui.parts).then(|| s.breakdown());
        let fit = Fit::of(&shown, w, now_w(a));
        let lines = plan(ui, parts.as_deref(), w, fit);
        #[cfg(test)]
        if (height(&lines) - self.slot.held.get()).abs() > 0.5 {
            self.misfits.push((height(&lines), self.slot.held.get()));
        }
        let pad = statement::pad(w);
        facts::begin("live");
        // Another session's reading, or a live one after the last seen:
        // the needle is there at once (no motion replayed from another
        // reading); the same reading going on, or going still, eases. Its
        // owner and its needle move together, NOW open or folded (Shady
        // #145 R2 P2-2): a fold never keeps one reading's needle for the
        // next.
        let reading = Reading { live, session: s.session.clone(), faded };
        let fresh = self.reading.as_ref().is_none_or(|r| r.live != live || r.session != reading.session || (r.faded && !faded));
        self.reading = Some(reading);
        let (top, scale, peak) = self.aim(&shown, s, w, now, a.fx.layered(), fresh);
        // A new peak: the unit plate says it a while, at the section's instant.
        let plate = (!faded).then(|| s.view.as_ref().and_then(|v| dial::plate(&v.model, at))).flatten();
        // The odometer rolls, one whole line, when whose rate it reads
        // changes and its number with it (Full only, the same reading).
        let odo = (dial::Odo::of(&shown.speed, shown.speed_est), shown.speed_note.trim_start_matches("≈ "));
        self.roll = match (self.odo, self.roll) {
            _ if fresh || faded || !a.fx.layered() => None,
            (Some((was, src)), _) if src != odo.1 && was.text() != odo.0.text() => Some(dial::Roll { from: was, to: odo.0, at: now }),
            (_, Some(r)) if now < r.at + dial::ROLL => Some(dial::Roll { to: odo.0, ..r }),
            _ => None,
        };
        self.odo = Some(odo);
        let roll = self.roll;
        let gauge = ui.open.then(|| {
            let fx = a.fx.clone();
            self.gauge(&shown, (top, scale, peak), fx, p, (w, now, plate, roll))
        });
        // The meter: in a turn at full, its moving cells the layer's.
        let on = self.drive.bake(now).on;
        let meter = ui.ctx.then(|| self.meter(s, (fresh || faded, a.fx.clone()), p, (w, now, on)));
        if !ui.ctx {
            (self.fill, self.moving) = (None, None);
        }
        let mut col = v_flex()
            .id("right-live")
            .debug_selector(|| "right-live".into())
            .size_full()
            .px(px(pad))
            .pt(px(PAD_T))
            .line_height(px(LINE))
            .overflow_hidden();
        // No hitbox of its own: the pointer over it is over the panel under
        // it (the panel's hover, its wheel, its scrollbar's strip, which
        // lies under the view's right edge); only its rows that act take
        // it, inside its padding.
        let (mut gauge, mut meter) = (gauge, meter);
        for (line, mt, h) in lines {
            let row = h_flex().w_full().flex_none().mt(px(mt)).h(px(h)).items_center();
            let el = match line {
                Line::Dial => row.justify_center().children(gauge.take()).into_any_element(),
                Line::Meter => row.children(meter.take()).into_any_element(),
                Line::Hero => self.hero(row, &shown, w, p, on),
                _ => self.line(line, row, &shown, parts.as_deref(), (ui, fit), (w, pad), p, &full, cx),
            };
            col = col.child(el);
        }
        col.into_any_element()
    }

    /// The meter for `s`, `w` px of panel, at its level (`on`: a turn's):
    /// its cells as the context stands; what moved since the last draw
    /// (a print, a drain) the beat layer's until it ends (a `still` draw,
    /// a new reading's or Reduced and Off: none moves). Its numerals:
    /// the window's 0, ¼, ½, ¾ and whole, if known.
    fn meter(
        &mut self,
        s: &Stats,
        (still, fx): (bool, Rc<crate::motion::Motion>),
        p: &Palette,
        (w, now, on): (f32, Instant, bool),
    ) -> AnyElement {
        use crate::meter::{Fill, Look, Move, Site};
        let window = s.view.as_ref().map(|v| v.context_window).filter(|&w| w > 0);
        let fill = Fill::of(s.context, window, &s.breakdown(), s.context_before);
        let layered = fx.layered();
        if still || !layered {
            self.moving = None;
        } else if let Some(was) = self.fill.filter(|f| *f != fill) {
            match Move::of(&was, &fill) {
                Some(m) => self.moving = Some((was, m, now)),
                // The same count, a new split: what moves goes on.
                None if (was.lit, was.est) == (fill.lit, fill.est) => {}
                None => self.moving = None,
            }
        }
        // Over: the frame holds it all.
        if self.moving.is_some_and(|(_, m, at)| now >= at + m.dur) {
            self.moving = None;
        }
        self.fill = Some(fill);
        let (g, look, moving) = (meter_grid(w), Look::of(p, on), self.moving);
        let lit = fill.lit;
        let face = canvas(
            |_, _, _| {},
            move |b, _, window, cx| {
                let pen = &mut crate::spinner::WindowPen::new(window, cx, b.origin);
                crate::meter::face(pen, &g, &look, &fill, moving.as_ref().map(|(a, m, _)| (a, m)));
                if let Some((from, mv, at)) = moving {
                    fx.meter.set(Some(Site { origin: b.origin, mask: window.content_mask(), grid: g, look, from, to: fill, mv, at }));
                }
            },
        )
        .absolute()
        .top_0()
        .left_0()
        .size_full();
        let mut d =
            div().relative().w(px(g.span)).h(px(g.h)).flex_none().debug_selector(move || format!("context-meter {lit}")).child(face);
        if let Some(win) = window {
            for i in 0..=4u64 {
                let t = crate::meter::short(win * i / 4);
                let sel = format!("context-numeral {t}");
                let x = g.x(i as f32 / 4.);
                let n = div().absolute().top(px(g.label_y() - 8.)).h(px(16.)).flex().items_center();
                let n = match i {
                    0 => n.left_0(),
                    4 => n.right_0(),
                    _ => n.left(px(x - 30.)).w(px(60.)).justify_center(),
                };
                d = d.child(n.debug_selector(move || sel.clone()).child(mono(t, size::META, p.dim_ch)));
            }
        }
        d.into_any_element()
    }

    /// CONTEXT's hero for `sh`, `w` px of panel, at its level (`on`): the
    /// share at 28 px (red from 75 %, `—` with none), the count over the
    /// window (under 280 px without its unit).
    fn hero(&self, row: Div, sh: &Shown, w: f32, p: &Palette, on: bool) -> AnyElement {
        let hot = sh.ratio.is_some_and(|r| r >= HOT);
        let lit = if on { p.ink } else { p.prose_ch };
        let pct = match sh.ratio {
            Some(r) => {
                let shown = format!("{:.1}", r * 100.);
                facts::drawn("context-pct", None, &shown);
                mono(format!("{shown}%"), HERO_PX, if hot { p.err_ch } else { lit }).debug_selector(move || format!("context-pct {shown}"))
            }
            None => {
                facts::drawn("context-pct", None, DASH);
                mono(DASH, HERO_PX, p.dim_ch).debug_selector(|| "context-pct —".into())
            }
        };
        let of = if w < 280. { sh.ctx_of.trim_end_matches(" tokens").to_string() } else { sh.ctx_of.clone() };
        facts::drawn("context-count", None, &sh.ctx_n);
        let (n, o) = (sh.ctx_n.clone(), of.clone());
        let tip = sh.ctx.clone();
        row.id("context-hero")
            .debug_selector(|| "context-hero".into())
            .items_end()
            .gap(px(12.))
            .child(div().h(px(32.)).flex().items_center().flex_none().child(pct))
            .child(statement::spacer())
            .child(
                v_flex()
                    .flex_none()
                    .items_end()
                    .pb(px(2.))
                    .child(
                        mono(
                            sh.ctx_n.clone(),
                            statement::VALUE,
                            if sh.ratio.is_some() || sh.ctx_n != NOT_MEASURED { lit } else { p.dim_ch },
                        )
                        .debug_selector(move || format!("context-count {n}")),
                    )
                    .child(mono(of, size::META, p.dim_ch).debug_selector(move || format!("context-of {o}"))),
            )
            .tooltip(move |window, cx| crate::overlay::tip(format!("Context: {tip}"), window, cx))
            .into_any_element()
    }

    /// The needle for `sh`, `w` px of panel, drawn or not: its scale's top
    /// (the model's peak's, raised past a live rate), and the needle aimed
    /// on it (eased by the beat layer at Full, else at its target; a
    /// `fresh` reading, there at once). The scale and the model's peak.
    fn aim(&mut self, sh: &Shown, s: &Stats, w: f32, now: Instant, layered: bool, fresh: bool) -> (f64, dial::Scale, Option<f64>) {
        let model = s.view.as_ref().map(|v| v.model.clone());
        let peak = model.as_deref().and_then(|m| dial::peak(m, now));
        let rev = s.pace.confirmed_rev;
        let mut top = match &self.top {
            Some((t, m, r)) if *m == model && *r == rev => *t,
            _ => dial::top_of(peak),
        };
        if let Some(r) = sh.needle.rate().filter(|r| *r > top) {
            top = dial::top_for(r);
        }
        self.top = Some((top, model.clone(), rev));
        let scale = dial::scale(top, Geo::of(w).narrow());
        // The turn running: whether a call of it has ended, its start
        // heard live (the self-test's); a live rate over the model's
        // peak (the red's pulse, the lamp); a new peak's instant.
        let turn = s.pace.turn().filter(|_| s.pace.running());
        let r = dial::Reading {
            needle: sh.needle,
            to: sh.needle.frac(&scale),
            top,
            ended: turn.is_some_and(|t| t.ended() > 0),
            start: turn.and_then(|t| t.started_at()),
            red: matches!(sh.needle, dial::Needle::Live(v) if peak.is_some_and(|p| v >= p)),
            flash: model.as_deref().and_then(|m| dial::new_peak(m, now)).map(|(_, at)| at),
            // The flutter's: the latest quarter second off the window.
            spread: s.pace.at().and_then(|t| s.pace.spread(t)).unwrap_or(0.),
        };
        // Reduced, Off: no motion (still), the tell-tale's high and the
        // turn's light kept.
        if fresh {
            self.drive = Drive::rest(&r, now, !layered);
        } else {
            self.drive.aim(&r, now, !layered);
        }
        (top, scale, peak)
    }

    /// The dial for `sh`, `w` px of panel, its moving parts as
    /// [`Self::aim`]ed on `scale` at `now`: the face, the numerals, the
    /// unit plate (`PEAK n` a while after a new `plate`), the odometer
    /// (its digits the layer's while they `roll`) and the trip readout. In
    /// a turn, at its in-turn brightness throughout.
    fn gauge(
        &self,
        sh: &Shown,
        (top, scale, peak): (f64, dial::Scale, Option<f64>),
        fx: Rc<crate::motion::Motion>,
        p: &Palette,
        (w, now, plate, roll): (f32, Instant, Option<f64>, Option<dial::Roll>),
    ) -> AnyElement {
        let g = Geo::of(w);
        let layered = fx.layered();
        let look = dial::Look::of(p);
        let layer = dial::Layer { roll, ..dial::Layer::of(g, self.drive, look, &scale, peak, now) };
        let on = layer.bake.on;
        let (cx0, _) = g.centre();
        // The odometer's digits: the live rate in the accent; the last
        // call's in ink while the turn runs (a call's first half second
        // too: as the needle reads), dim once it is done.
        let digits = (p.acc, if on { p.ink } else { p.dim_ch }, p.dim_ch);
        let face = {
            let scale = scale.clone();
            let ghost = sh.avg_v;
            canvas(
                |_, _, _| {},
                move |b, _, window, cx| {
                    let pen = &mut crate::spinner::WindowPen::new(window, cx, b.origin);
                    dial::face(pen, &g, &scale, peak, ghost, &look, &layer.bake)
                },
            )
            .absolute()
            .top_0()
            .left_0()
            .size_full()
        };
        // Over the numerals: what moves, or where the layer paints it.
        let needle = canvas(
            |_, _, _| {},
            move |b, _, window, cx| {
                if layered {
                    fx.dial.set(Some(dial::Site { origin: b.origin, mask: window.content_mask(), layer, digits }));
                } else {
                    layer.still(&mut crate::spinner::WindowPen::new(window, cx, b.origin), now);
                }
            },
        )
        .absolute()
        .top_0()
        .left_0()
        .size_full();
        let at = |x: f32, y: f32, w: f32, h: f32| {
            div().absolute().left(px(x - w / 2.)).top(px(y - h / 2.)).w(px(w)).h(px(h)).flex().items_center().justify_center()
        };
        let mut d =
            div().relative().flex_none().w(px(g.w)).h(px(g.h)).debug_selector(move || format!("live-dial top {top} r {}", g.r)).child(face);
        for (f, t) in &scale.labels {
            let (x, y) = g.at(*f, g.numeral_r());
            let t = t.clone();
            let sel = format!("dial-numeral {t}");
            let numeral = if on { p.ink } else { p.dim_ch };
            d = d.child(at(x, y, 32., 16.).debug_selector(move || sel.clone()).child(mono(t, g.numeral_px(), numeral)));
        }
        let (ux, uy) = g.unit_at();
        let (unit, color) = match plate {
            Some(v) => (format!("PEAK {v:.1}"), p.err_ch),
            None => (scale.unit_text(), p.dim_ch),
        };
        let usel = format!("{} {unit}", if plate.is_some() { "dial-peak" } else { "dial-unit" });
        d = d.child(at(ux, uy, 120., 16.).debug_selector(move || usel.clone()).child(mono(unit, size::META, color)));
        // The odometer: its digits to the plate's right, an estimate's `≈`
        // at its left; rolling, both the layer's.
        let shown = roll.is_none();
        let color = if sh.speed_est { digits.0 } else { digits.1 };
        let v = sh.speed.trim().to_string();
        facts::drawn("live-speed", None, &v);
        let note = sh.speed_note;
        let (ow, oh, opx) = g.odo();
        d = d.child(
            at(cx0, g.odo_y(), ow, oh)
                .id("live-odometer")
                .bg(p.raised)
                .px(px(6.))
                .justify_end()
                .when(sh.speed_est && shown, |d| {
                    d.justify_between().child(mono("≈", size::META, p.dim_ch).debug_selector(|| "live-speed-est".into()))
                })
                .debug_selector(move || format!("live-speed {v}"))
                .when(shown, |d| d.child(mono(sh.speed.clone(), opx, color)))
                .tooltip(move |window, cx| crate::overlay::tip(format!("Output speed, tokens a second: {note}"), window, cx)),
        );
        // Under it, whose rate it reads (its `≈` is the odometer's): the
        // live call's in the accent.
        let scope = note.trim_start_matches("≈ ");
        facts::drawn("odometer-scope", None, scope);
        d = d.child(
            at(cx0, g.cap_y() + dial::CAP_H / 2., dial::CAP_W, dial::CAP_H)
                .child(mono(scope, size::META, color).flex_none().debug_selector(move || format!("odometer-scope {scope}"))),
        );
        let ttft = sh.ttft.clone();
        facts::drawn("live-ttft", None, &ttft);
        d = d.child(
            at(cx0, g.trip_y() + dial::TRIP_H / 2., TRIP_W, dial::TRIP_H)
                .bg(p.raised)
                .gap(px(6.))
                .debug_selector(move || format!("live-ttft {ttft}"))
                .child(display(label::TTFT, size::D_S, p.dim_ch))
                .child(mono(sh.ttft.clone(), size::META, p.prose_ch)),
        );
        d.child(needle).into_any_element()
    }

    #[allow(clippy::too_many_arguments)]
    fn line(
        &self,
        line: Line,
        row: Div,
        sh: &Shown,
        parts: Option<&Breakdown>,
        (ui, fit): (Ui, Fit),
        (w, pad): (f32, f32),
        p: &Palette,
        full: &Palette,
        cx: &Context<Self>,
    ) -> AnyElement {
        match line {
            Line::Head => {
                let r = row
                    .id("right-live-head")
                    .debug_selector(|| "live-head".into())
                    .cursor_pointer()
                    .child(section(label::NOW, p).flex_none())
                    .child(statement::spacer());
                let r = if fit.summary_below && !ui.open {
                    r
                } else if ui.open {
                    let word = sh.state.word();
                    let color = match sh.state {
                        State::Streaming => p.acc,
                        State::Waiting | State::Running => p.prose_ch,
                        _ => p.dim_ch,
                    };
                    r.child(mono(word, size::META, color).flex_none().debug_selector(move || format!("live-state {word}")))
                } else {
                    // Folded: its one number, and whose.
                    r.child(summary(sh, w, p))
                };
                r.on_click(cx.listener(|this, _, _, cx| this.toggle(false, cx))).into_any_element()
            }
            // Too wide beside the title: under it, on the value's side.
            Line::Summary => row.justify_end().child(summary(sh, w, p)).into_any_element(),
            Line::Dial | Line::Hero | Line::Meter => row.into_any_element(),
            Line::Avg => {
                let (key, v) = (sh.avg_label, sh.avg.clone());
                facts::drawn("live-avg", Some(key), &v);
                row.child(
                    h_flex()
                        .flex_none()
                        .gap(px(7.))
                        .items_center()
                        .child(div().size(px(7.)).border_1().border_color(p.prose_ch))
                        .child(display(key, size::D_S, p.dim_ch).debug_selector(move || format!("live-avg-key {key}"))),
                )
                .child(statement::spacer())
                .child({
                    let shown = v.clone();
                    statement::value(v, statement::VALUE, p.prose_ch, p).debug_selector(move || format!("live-avg {shown}"))
                })
                .into_any_element()
            }
            Line::TurnHead => {
                let calls = sh.calls.clone();
                facts::drawn("live-calls", None, &calls);
                let r =
                    row.id("live-turn").child(display(sh.turn_label, size::D_S, p.prose_ch).flex_none()).child(statement::spacer()).child(
                        mono(calls_note(&calls), size::META, p.dim_ch).flex_none().debug_selector(move || format!("live-calls {calls}")),
                    );
                r.into_any_element()
            }
            // A running turn's figures' scope, said under its title.
            Line::TurnScope => {
                let note = sh.turn_note;
                facts::drawn("live-turn-scope", None, note);
                row.id("live-turn-scope")
                    .child(mono(note, size::META, p.dim_ch).flex_none().debug_selector(move || format!("live-turn-scope {note}")))
                    .tooltip(move |window, cx| crate::overlay::tip(format!("This turn's figures: its {note}"), window, cx))
                    .into_any_element()
            }
            Line::Turn(i) => {
                const KEYS: [&str; 4] = [label::IN, label::OUT, label::CACHE, label::WRITE];
                const SELS: [&str; 4] = ["live-turn-in", "live-turn-out", "live-turn-cache", "live-turn-write"];
                let cols = statement::cols(w);
                let per = 4usize.div_ceil(cols);
                let mut r = row.gap(px(statement::COL_GAP));
                for c in 0..cols {
                    let k = c * per + i;
                    if k < 4 {
                        r = r.child(div().flex_1().min_w_0().child(statement::row(KEYS[k], sh.turn[k].clone(), p.prose_ch, SELS[k], p)));
                    }
                }
                r.into_any_element()
            }
            // Edge to edge, between NOW and CONTEXT.
            Line::Rule => row.ml(px(-pad)).w(px(w)).bg(full.hair).into_any_element(),
            Line::CtxHead => {
                // Open, the share is the hero's; folded, beside the title.
                let lead = (!ui.ctx).then(|| match sh.ratio {
                    Some(r) => {
                        let shown = format!("{:.1}", r * 100.);
                        facts::drawn("context-pct", None, &shown);
                        let hot = r >= HOT;
                        mono(format!("{shown}%"), statement::VALUE, if hot { p.err_ch } else { p.ink })
                            .debug_selector(move || format!("context-pct {shown}"))
                    }
                    None => {
                        facts::drawn("context-pct", None, DASH);
                        mono(DASH, statement::VALUE, p.dim_ch).debug_selector(|| "context-pct —".into())
                    }
                });
                row.id("right-context-head")
                    .debug_selector(|| "context-head".into())
                    .cursor_pointer()
                    .child(section(label::CONTEXT, p).flex_none())
                    .child(statement::spacer())
                    .children(lead.map(|l| l.flex_none()))
                    .on_click(cx.listener(|this, _, _, cx| this.toggle_ctx(cx)))
                    .into_any_element()
            }
            Line::Toggle => row
                .id("right-live-parts")
                .debug_selector(|| "live-parts-toggle".into())
                .cursor_pointer()
                .gap(px(10.))
                .child(
                    div().size(px(10.)).flex().items_center().justify_center().child(glyph::turn(if ui.parts { 1. } else { 0. }, p.dim_ch)),
                )
                .child(mono("What it holds", statement::VALUE, p.prose_ch))
                .on_click(cx.listener(|this, _, _, cx| this.toggle(true, cx)))
                .into_any_element(),
            Line::Part(i) => {
                let Some(b) = parts else { return row.into_any_element() };
                let r = &b.rows[i];
                let name = r.part.name(b.system_known);
                let (tok, pct) = (format!("≈{:>6}", compact(r.tokens)), format!("{:>5.1}%", r.share * 100.));
                let sel = format!("live-part {name} {} {}", tok.trim_start_matches('≈').trim(), pct.trim());
                // Under 280 px the share column goes; the name is whole.
                let share = statement::pad(w) > 16.;
                row.gap(px(8.))
                    .debug_selector(move || sel.clone())
                    .child(div().size(px(6.)).flex_none().bg(part_color(r.part, p)))
                    .child(mono(name, size::META, p.prose_ch).flex_1().min_w_0().overflow_hidden().text_ellipsis())
                    .child(mono(tok, size::META, p.ink).flex_none())
                    .when(share, |d| d.child(mono(pct, size::META, p.dim_ch).flex_none()))
                    .into_any_element()
            }
            Line::Top(j) => {
                let Some(t) = parts.and_then(|b| b.top.get(j)) else { return row.into_any_element() };
                let tok = format!("≈{:>6}", compact(t.tokens));
                let sel = format!("live-top {} {}", t.label, tok.trim_start_matches('≈').trim());
                row.gap(px(8.))
                    .pl(px(14.))
                    .debug_selector(move || sel.clone())
                    .child(mono(t.label.to_string(), size::META, p.dim_ch).flex_1().min_w_0().overflow_hidden().text_ellipsis())
                    .child(mono(tok, size::META, p.dim_ch).flex_none())
                    .into_any_element()
            }
            Line::Note => {
                let (total, unpaired) = (parts.and_then(|b| b.total), parts.and_then(|b| b.unpaired));
                let note = match (total, unpaired) {
                    (Some(t), _) => format!("≈ text ÷ 4 · last measured {}", compact(t)),
                    (None, Some(_)) => "≈ text ÷ 4 · history now".into(),
                    (None, None) => "≈ text ÷ 4 · not measured".into(),
                };
                const EST: &str = "Estimated: each part's text in bytes ÷ 4 (the daemon's own estimate), an image by its pixels.";
                let why = match (total, unpaired) {
                    (Some(t), _) => format!(
                        "{EST} What the history and the system prompt held when the last measured model call ({}: a call that ended with its own usage) opened, scaled to it; what they don't cover is its last row: the tool definitions (and the system prompt, if the daemon didn't send it) and the estimates' error.",
                        compact(t)
                    ),
                    (None, Some(t)) => format!(
                        "{EST} The history now, not scaled: the last measured model call's prompt ({}) was measured before this window had the history it held. The next measured call scales them.",
                        compact(t)
                    ),
                    (None, None) => format!(
                        "{EST} No model call's prompt measured yet to scale them to (a call's own usage, told apart from a worker's)."
                    ),
                };
                let sel = format!("live-note {note}");
                row.id("live-parts-note")
                    .debug_selector(move || sel.clone())
                    .child(mono(note, size::META, p.dim_ch).overflow_hidden().text_ellipsis())
                    .tooltip(move |window, cx| crate::overlay::tip(why.clone(), window, cx))
                    .into_any_element()
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::{
        DASH, ENDED_OPEN, Fit, HERO, HERO_PX, LAST, LINE, LIVE, Line, NO_BOUNDS, NO_WINDOW, NONE_TIMED, NOT_MEASURED, PAD_B, PAD_T, PART,
        ROW, SPEED_NOTES, STREAM, Shown, State, TOGGLE, Ui, avg, calls_note, height, meter_grid, plan, rate, secs, statement,
    };
    use crate::contents::breakdown;
    use crate::dial::{self, Geo};
    use crate::fonts::size;
    use crate::stats::compact;

    #[test]
    fn rates_hold_their_width() {
        for r in [0.4, 9.99, 84.25, 999.9, 999.96, 1234.56, 99_999., 5e9] {
            assert_eq!(rate(Some(r)).chars().count(), 5, "{r}: {:?}", rate(Some(r)));
        }
        assert_eq!(rate(None).chars().count(), 5);
        assert_eq!((rate(Some(84.25)), rate(Some(999.96))), (" 84.2".into(), " 1000".into()));
        assert_eq!((secs(0.842), secs(12.34), secs(125.)), ("0.84 s".into(), "12.3 s".into(), "125 s".into()));
    }

    /// Past its five places a rate says its bound, never a capped figure
    /// (Shady #129 R6-B): up to 99,999.4 the figure, rounded; from 99,999.5
    /// (which would round to six places) `>99k`, whatever it is.
    #[test]
    fn a_rate_past_its_box_says_its_bound() {
        assert_eq!((rate(Some(99_998.6)), rate(Some(99_999.4))), ("99999".into(), "99999".into()));
        for r in [99_999.5, 100_000., 200_000., 5e9] {
            assert_eq!(rate(Some(r)), " >99k", "{r}");
        }
        assert_eq!((avg(99_999.4), avg(200_000.)), ("99999.4 tok/s".into(), ">99k tok/s".into()));
    }

    #[test]
    fn calls_is_a_note() {
        assert_eq!([calls_note("1"), calls_note("2"), calls_note("—")], ["1 call".to_string(), "2 calls".into(), "—".into()]);
    }

    /// The height is its lines', at each width: the app keeps it, the view
    /// fills it. NOW's dial is the width's; its turn rows two a line from
    /// 380 px; NOW folded is its title; CONTEXT folded too.
    #[test]
    fn the_plan_is_the_height() {
        for w in [240., 320., 420.] {
            let open = plan(Ui::default(), None, w, Fit::default());
            let turn = if w >= 380. { 2. } else { 4. } * ROW;
            let ctx = 8. + HERO + 12. + meter_grid(w).h + 6. + TOGGLE;
            let want = LINE + 12. + Geo::of(w).h + 10. + ROW + 14. + LINE + 6. + turn + PAD_B + 1. + PAD_T + LINE + ctx;
            assert_eq!(height(&open), PAD_T + PAD_B + want, "{w}");
            let now_shut = plan(Ui { open: false, ..Ui::default() }, None, w, Fit::default());
            assert_eq!(height(&open) - height(&now_shut), 12. + Geo::of(w).h + 10. + ROW + 14. + LINE + 6. + turn, "{w}");
            let both = plan(Ui { open: false, ctx: false, parts: true }, None, w, Fit::default());
            assert_eq!(height(&both), PAD_T + PAD_B + LINE + PAD_B + 1. + PAD_T + LINE, "{w}: two titles");
            // NOW, then CONTEXT: the dial over the meter (main's order,
            // Haseeb 12-04 04:06), the hero over the meter.
            let at = |l: Line| open.iter().position(|(x, ..)| *x == l).unwrap();
            assert!(at(Line::Head) < at(Line::Dial) && at(Line::Dial) < at(Line::Rule) && at(Line::Rule) < at(Line::CtxHead));
            assert!(at(Line::CtxHead) < at(Line::Hero) && at(Line::Hero) + 1 == at(Line::Meter) && at(Line::Meter) + 1 == at(Line::Toggle));
            // What is said and how wide: a running turn's scope a line under
            // THIS TURN; the folded summary a line under the title.
            let all = Fit { scope: true, summary_below: true };
            let scoped = plan(Ui::default(), None, w, Fit { scope: true, ..Fit::default() });
            assert_eq!(height(&scoped) - height(&open), LINE, "{w}: the turn's scope");
            let i = scoped.iter().position(|(l, ..)| *l == Line::TurnScope).expect("scoped");
            assert_eq!((scoped[i - 1].0, scoped[i + 1].0), (Line::TurnHead, Line::Turn(0)), "{w}: under THIS TURN");
            assert_eq!(
                height(&plan(Ui::default(), None, w, Fit { summary_below: true, ..Fit::default() })),
                height(&open),
                "open: no summary"
            );
            let below = plan(Ui { open: false, ..Ui::default() }, None, w, Fit { summary_below: true, ..Fit::default() });
            assert_eq!(height(&below) - height(&now_shut), 4. + LINE, "{w}: the summary under the title");
            assert_eq!(below[1].0, Line::Summary);
            let shut_all = plan(Ui { open: false, ctx: false, parts: false }, None, w, all);
            assert_eq!(height(&shut_all) - height(&both), 4. + LINE, "{w}: folded: no scope");
        }
        let mut c = crate::contents::Contents::default();
        c.reset(&[
            json!({"role": "user", "content": "hi"}),
            json!({"role": "assistant", "content": [{"type": "tool_use", "id": "t", "name": "read", "input": {"path": "a"}}]}),
            json!({"role": "user", "content": [{"type": "tool_result", "tool_use_id": "t", "content": "x".repeat(99)}]}),
        ]);
        let b = breakdown(&c, Some(100), Some(1000));
        let open = plan(Ui::default(), None, 320., Fit::default());
        let parts = plan(Ui { parts: true, ..Ui::default() }, Some(&b), 320., Fit::default());
        let rows = b.rows.len() + b.top.len();
        assert_eq!(height(&parts) - height(&open), 8. + PART * rows as f32 + 6. + LINE, "no stack bar: the meter is it");
        assert!(parts.contains(&(Line::Top(0), 0., PART)));
        // CONTEXT folded with its breakdown open: folded.
        let shut = plan(Ui { open: true, ctx: false, parts: true }, Some(&b), 320., Fit::default());
        assert!(!shut.iter().any(|(l, ..)| matches!(l, Line::Hero | Line::Meter | Line::Toggle | Line::Part(_))));
    }

    /// The hero fits at every width: the share at 28 px (to `1000.0%`, a
    /// prompt past the window) or `—`, 12 apart from the count (13 px)
    /// over the window (12 px; under 280 px without its unit), whatever
    /// is said.
    #[test]
    fn the_hero_fits_at_every_width() {
        for w in [240., 279., 280., 320., 420.] {
            let room = w - 2. * statement::pad(w);
            let cut = |t: &str| if w < 280. { t.trim_end_matches(" tokens").to_string() } else { t.to_string() };
            for (pct, n, of) in [
                ("1000.0%", "999.9k", "of 2.00M tokens"),
                ("100.0%", "200k", "of 200k tokens"),
                (DASH, NOT_MEASURED, "of 200k tokens"),
                (DASH, "153.8k", "tokens · no window size"),
                (DASH, NOT_MEASURED, NO_WINDOW),
            ] {
                let right = statement::value_w(n, statement::VALUE).max(statement::value_w(&cut(of), size::META));
                let need = statement::value_w(pct, HERO_PX) + 12. + right;
                assert!(need <= room, "{w}: {pct} {n} / {of}: {need} of {room}");
            }
        }
    }

    /// What takes a line of its own, by width: the folded summary beside
    /// NOW while its widest fits (the rate at five places: its digits never
    /// move a line), under it for the rateless notes at 240 and 280 px;
    /// a running turn's scope always. The odometer's caption takes every note whole.
    /// NOW's title in the embedded display face at 12 px (its advances).
    const NOW_W: f32 = 28.96;

    #[test]
    fn what_takes_a_line_by_width() {
        let shown = |note: &'static str, ctx: (Option<u64>, Option<u64>), running: bool| {
            let (ctx_n, ctx_of) = match ctx {
                (Some(c), Some(w)) => (compact(c), format!("of {} tokens", compact(w))),
                (Some(c), None) => (compact(c), format!("tokens · {NO_WINDOW}")),
                (None, Some(w)) => (NOT_MEASURED.to_string(), format!("of {} tokens", compact(w))),
                (None, None) => (NOT_MEASURED.to_string(), NO_WINDOW.to_string()),
            };
            Shown {
                state: State::Idle,
                speed: rate(None),
                speed_note: note,
                speed_est: false,
                needle: dial::Needle::Off,
                ttft: DASH.into(),
                avg: DASH.into(),
                avg_v: None,
                avg_label: crate::fonts::label::TURN_AVG,
                calls: DASH.into(),
                turn_label: crate::fonts::label::LAST_TURN,
                turn_note: if running { ENDED_OPEN } else { "" },
                turn: std::array::from_fn(|_| DASH.into()),
                ctx: String::new(),
                ctx_n,
                ctx_of,
                ratio: None,
                summary: String::new(),
            }
        };
        // Beside NOW (29 px, 12 apart): 208 px of room at 240 (12 px
        // mono), 247 at 279, 240 at 280 (13 px), 280 at 320.
        for (w, bounds, timed) in
            [(240., true, true), (279., false, false), (280., true, false), (320., false, false), (420., false, false)]
        {
            for note in [LIVE, STREAM, LAST] {
                assert!(!Fit::of(&shown(note, (None, None), false), w, NOW_W).summary_below, "{w} {note}: beside");
            }
            assert_eq!(Fit::of(&shown(NO_BOUNDS, (None, None), false), w, NOW_W).summary_below, bounds, "{w} {NO_BOUNDS}");
            assert_eq!(Fit::of(&shown(NONE_TIMED, (None, None), false), w, NOW_W).summary_below, timed, "{w} {NONE_TIMED}");
        }
        for w in [240., 420.] {
            assert!(
                Fit::of(&shown(LAST, (None, None), true), w, NOW_W).scope && !Fit::of(&shown(LAST, (None, None), false), w, NOW_W).scope
            );
        }
        for note in SPEED_NOTES {
            let scope = note.trim_start_matches("≈ ");
            assert!(statement::value_w(scope, size::META) <= dial::CAP_W, "{scope}: whole under the odometer");
        }
    }

    /// Padding and columns by width (NOTES §1): 16 / 20 / 24 px, two
    /// columns of rows from 380 px, and the guard: a row too wide for its
    /// column puts its group in one.
    #[test]
    fn statement_reflows_at_three_widths() {
        assert_eq!([statement::pad(240.), statement::pad(320.), statement::pad(420.)], [16., 20., 24.]);
        assert_eq!([statement::cols(240.), statement::cols(379.), statement::cols(380.), statement::cols(420.)], [1, 1, 2, 2]);
        let short = [(crate::fonts::label::KEEP_WARM, "auto"), (crate::fonts::label::PINGS, "9")];
        assert_eq!([statement::fit(320., &short), statement::fit(420., &short)], [1, 2]);
        let long = [(crate::fonts::label::KEEP_WARM, "auto · pinned"), (crate::fonts::label::PINGS, "9")];
        assert_eq!(statement::fit(420., &long), 1, "a row wider than its column: one column");
        // The dial fits inside the padding at each width.
        for w in [240., 320., 420., 520.] {
            assert!(Geo::of(w).w <= w - 2. * statement::pad(w), "{w}: the dial {:?}", Geo::of(w));
        }
    }
}
