//! The right panel's LIVE section: the output's speed while a model call
//! streams ([`crate::pace`]), the turn's time to first token and tokens,
//! the context against the model's window and what it holds
//! ([`crate::contents`]), and the session's totals. Every number is the
//! daemon's or measured here from its events; an estimate says `≈`.
//!
//! **Drawn apart from the app.** The section is its own view
//! ([`RailStats`]), cached, drawn by the window's root ([`port`], in
//! [`crate::beat::Shell`]) over the place the app's right panel keeps for
//! it ([`AppView::live_slot`]: its height, and where the panel laid it out,
//! its clip with it). The app is not its parent, so it draws again for
//! itself without the app: no render of the transcript, the rail or the
//! panel's other sections. GPUI marks a notified view's ancestors in the
//! dispatch tree dirty; the root is the section's only one, and the app's
//! cached frame is replayed under it, as for a beat
//! ([`crate::beat::BeatLayer`]).
//!
//! **When it draws.** On what it shows changing but the live rate ([`Key`]:
//! the store and its numbers' generations, the panel's look, the folds),
//! checked as the app is told of a change (an observer, before the frame:
//! the same frame), and on its own tick, [`TICK`] (4 Hz), only while a
//! call streams and the section is in the panel's view
//! ([`crate::pace::Pace::live`], [`Slot::shown`]): scrolled out of it, it
//! neither ticks nor draws; back in it, the frame that shows it starts the
//! tick. A stream's deltas never draw it. At rest it has no timer.
//! Nothing in it animates: a number steps, at every motion level.
//!
//! **The pointer.** The section takes it only on its rows that act (its
//! fold, its breakdown's, its tooltips), all inside its padding: over the
//! rest the pointer is over the panel under it, so the panel's hover, its
//! wheel and its scrollbar (whose strip lies under the section's right
//! edge) work there as anywhere in the panel.

use std::cell::Cell;
use std::rc::Rc;
use std::time::{Duration, Instant};

use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::app::{AppView, display, mono, section};
use crate::contents::{Breakdown, Part};
use crate::fonts::{label, size};
use crate::glyph;
use crate::live::LiveId;
use crate::pace::Latest;
use crate::stats::{Stats, compact};
use crate::theme::{self, Palette};

/// The live numbers' tick.
pub(crate) const TICK: Duration = Duration::from_millis(250);

// ── the layout: fixed lines, so the app knows the height ─────────────────

const PAD_T: f32 = 24.;
const PAD_B: f32 = 26.;
const PAD_X: f32 = 24.;
const LINE: f32 = 16.;
const HERO: f32 = 40.;
const KV: f32 = 40.;
const BAR: f32 = 4.;
const STACK: f32 = 8.;
const ROW: f32 = 20.;

/// The user's folds: the section, and its breakdown. In memory only.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Ui {
    pub(crate) open: bool,
    pub(crate) parts: bool,
}

impl Default for Ui {
    fn default() -> Self {
        Ui { open: true, parts: false }
    }
}

/// One line of the section.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Line {
    Head,
    /// Folded: the one line.
    Summary,
    Hero,
    Facts,
    TurnHead,
    TurnKv,
    CtxHead,
    Bar,
    Toggle,
    Stack,
    /// The breakdown's row `i`.
    Part(usize),
    /// The tool result `i` of the biggest, under its row.
    Top(usize),
    Note,
    SessionHead,
    SessionKv,
    SessionKv2,
}

/// The section's lines, each with its top margin and height.
pub(crate) fn plan(ui: Ui, window: bool, parts: Option<&Breakdown>) -> Vec<(Line, f32, f32)> {
    if !ui.open {
        return vec![(Line::Head, 0., LINE), (Line::Summary, 10., LINE)];
    }
    let mut v = vec![
        (Line::Head, 0., LINE),
        (Line::Hero, 18., HERO),
        (Line::Facts, 16., KV),
        (Line::TurnHead, 22., LINE),
        (Line::TurnKv, 12., KV),
        (Line::CtxHead, 22., LINE),
    ];
    if window {
        v.push((Line::Bar, 10., BAR));
    }
    v.push((Line::Toggle, 10., LINE));
    if let Some(b) = parts.filter(|_| ui.parts) {
        v.push((Line::Stack, 10., STACK));
        for (i, r) in b.rows.iter().enumerate() {
            v.push((Line::Part(i), if i == 0 { 10. } else { 0. }, ROW));
            if r.part == Part::ToolResults {
                v.extend((0..b.top.len()).map(|j| (Line::Top(j), 0., ROW)));
            }
        }
        v.push((Line::Note, 6., LINE));
    }
    v.extend([(Line::SessionHead, 22., LINE), (Line::SessionKv, 12., KV), (Line::SessionKv2, 14., KV)]);
    v
}

/// The section's height for `plan`.
pub(crate) fn height(plan: &[(Line, f32, f32)]) -> f32 {
    PAD_T + PAD_B + plan.iter().map(|(_, mt, h)| mt + h).sum::<f32>()
}

/// The model's window is known (the daemon sent its size).
pub(crate) fn window_known(s: &Stats) -> bool {
    s.view.as_ref().is_some_and(|v| v.context_window > 0)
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
/// COST is the daemon's whole spend: the keep-warm pings' in it.
pub(crate) const COST_NOTE: &str = "cost incl. keep-warm";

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

/// The context bar's fill: its share, full at most (a share past the
/// window says how far in its text).
pub(crate) fn fill(ratio: Option<f64>) -> f32 {
    ratio.unwrap_or(0.).clamp(0., 1.) as f32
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

/// What the section shows, as text: made per draw from the store, `now`.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Shown {
    pub(crate) state: State,
    /// The output rate, its note (`≈ live`, `≈ stream`, `last call`), and
    /// whether it is the estimate.
    pub(crate) speed: String,
    pub(crate) speed_note: &'static str,
    pub(crate) speed_est: bool,
    pub(crate) ttft: String,
    pub(crate) avg: String,
    /// The average's key.
    pub(crate) avg_label: &'static str,
    pub(crate) calls: String,
    /// The turn running (`THIS TURN`) or the last.
    pub(crate) turn_label: &'static str,
    /// The turn's figures' scope, beside its label.
    pub(crate) turn_note: &'static str,
    /// In, out, cache read, cache write; out may be `≈` (a call streaming).
    pub(crate) turn: [String; 4],
    /// `88.2k / 200k · 44.1%`, or why not.
    pub(crate) ctx: String,
    pub(crate) ratio: Option<f64>,
    pub(crate) session: [String; 5],
    /// The session's figures' note, beside its label.
    pub(crate) session_note: &'static str,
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
        // Streaming: the call's own estimate (none in its first half
        // second; an unbounded call's is the stream's, said so); else the
        // last call's real rate, or none to be had.
        let (speed, speed_note, speed_est) = match (live, p.latest) {
            (true, _) if p.call_unbounded() => (rate(p.rate(now)), "≈ stream", true),
            (true, _) => (rate(p.rate(now)), "≈ live", true),
            (false, Latest::Timed(r)) => (rate(Some(r)), "last call", false),
            (false, Latest::Untimed) => (rate(None), "last call", false),
            (false, Latest::Unbounded) => (rate(None), "no call boundaries", false),
            (false, Latest::None) => (rate(None), "no call timed yet", false),
        };
        let turn = p.turn().filter(|t| t.whole);
        let ttft = match (waiting, turn.and_then(|t| t.ttft)) {
            (true, _) => "…".into(),
            (false, Some(t)) => secs(t),
            (false, None) => DASH.into(),
        };
        let avg = turn.and_then(|t| t.avg()).map_or_else(|| DASH.into(), avg);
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
        let ctx = match (s.context, window) {
            (Some(c), Some(w)) => format!("{} / {} · {:.1}%", compact(c), compact(w), ratio.unwrap_or(0.) * 100.),
            (Some(c), None) => format!("{} · no window size", compact(c)),
            (None, Some(w)) => format!("— / {} · not measured", compact(w)),
            (None, None) => "not measured · no window size".into(),
        };
        let t = s.tokens;
        let session = [
            t.map_or_else(|| DASH.into(), |t| compact(t.input + t.output + t.cache_read + t.cache_creation)),
            s.cost.map_or_else(|| DASH.into(), |c| format!("${c:.2}")),
            t.and_then(|t| t.cache_hit()).map_or_else(|| DASH.into(), |h| format!("{:.1}%", h * 100.)),
            s.contents.requests.to_string(),
            s.contents.tool_calls.to_string(),
        ];
        let lead = if speed_est { format!("≈{} tok/s", speed.trim()) } else { format!("{} tok/s", speed.trim()) };
        // Whose rate, as the hero says it (`live`, `last call`, ...): a
        // call ended long ago never reads as the current one's. Whole in
        // the panel at its narrowest: the first token's time is the open
        // section's, the context's share the panel's CONTEXT figure.
        let summary = format!("{lead} {}", speed_note.trim_start_matches("≈ "));
        let session_note = if s.keepwarm_cost().is_some() { COST_NOTE } else { "" };
        Shown {
            state,
            speed,
            speed_note,
            speed_est,
            ttft,
            avg,
            avg_label,
            calls,
            turn_label,
            turn_note,
            turn,
            ctx,
            ratio,
            session,
            session_note,
            summary,
        }
    }
}

/// A part's colour: the theme's own roles.
fn part_color(part: Part, p: &Palette) -> Hsla {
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

/// The context gauge's colour (the TUI's `context_bar_color`, as the
/// panel's CONTEXT gauge).
fn gauge(ratio: Option<f64>, p: &Palette) -> Hsla {
    match ratio.unwrap_or(0.) {
        r if r < 0.5 => p.focus_ch,
        r if r < 0.75 => p.run_mark_ch,
        _ => p.err_mark_ch,
    }
}

// ── the place the app keeps, and the root's port ─────────────────────────

/// The section's place in the app's right panel: where it was laid out
/// (and its clip), and whose numbers, as the app's last frame drew them.
#[derive(Default)]
pub(crate) struct Slot {
    at: Cell<Option<(Bounds<Pixels>, ContentMask<Pixels>)>>,
    of: Cell<Option<(LiveId, bool)>>,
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
}

impl AppView {
    /// The section's place in the right panel, for store `live` (`faded`:
    /// its numbers as last seen): as tall as its lines, and recording where
    /// it was laid out as it is ([`Slot`]).
    pub(crate) fn live_slot(&self, live: LiveId, faded: bool) -> AnyElement {
        let s = &self.model.lives[live].stats;
        let parts = (self.stats_ui.open && self.stats_ui.parts).then(|| s.breakdown());
        let h = height(&plan(self.stats_ui, window_known(s), parts.as_deref()));
        self.stats_slot.of.set(Some((live, faded)));
        let slot = self.stats_slot.clone();
        div()
            .debug_selector(|| "right-live-slot".into())
            .w_full()
            .h(px(h))
            .flex_none()
            .child(canvas(move |b, window, _| slot.at.set(Some((b, window.content_mask()))), |_, _, _, _| {}).size_full())
            .into_any_element()
    }

    /// What the section shows changed (but the live rate), and whether
    /// its numbers move on their own now (its tick runs).
    pub(crate) fn live_key(&self, cx: &App) -> (Key, bool) {
        let live = self.panes.cur.live;
        let l = &self.model.lives[live];
        let detached = l.stats.detached && l.active.is_none();
        let faded = detached || self.opening();
        let key = Key { live, gens: (l.stats.rev, l.stats.pace.rev), faded, ui: self.stats_ui, p: theme::palette(cx) };
        // Ticking only where the last frame showed it (a folded panel, a
        // view's tab, scrolled out of the panel's view: nothing to tick for).
        (key, self.stats_slot.shown() && !faded && l.stats.pace.live(self.fx.clock()))
    }

    /// The section's fold, or its breakdown's.
    pub(crate) fn toggle_live(&mut self, parts: bool, cx: &mut Context<Self>) {
        if parts {
            self.stats_ui.parts = !self.stats_ui.parts;
        } else {
            self.stats_ui.open = !self.stats_ui.open;
        }
        cx.notify();
    }
}

/// What the section draws from, but the clock.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Key {
    live: LiveId,
    gens: (u64, u64),
    faded: bool,
    ui: Ui,
    p: Palette,
}

/// The section, drawn by the window's root at the app's [`Slot`], when it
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
    _watch: Subscription,
    /// Renders and ticks so far (tests, the bench).
    pub(crate) renders: u64,
    pub(crate) ticks: u64,
    /// Nanoseconds in its renders (the bench).
    pub(crate) render_ns: u64,
}

impl RailStats {
    /// The section of `app`'s window, at `slot`: it watches the app for
    /// what it shows changing.
    pub(crate) fn new(app: &Entity<AppView>, slot: Rc<Slot>, cx: &mut Context<Self>) -> Self {
        let watch = cx.observe(app, |this, app, cx| {
            let (key, live) = app.read(cx).live_key(cx);
            this.sync(key, live, cx);
        });
        RailStats { app: app.downgrade(), slot, key: None, tick: None, _watch: watch, renders: 0, ticks: 0, render_ns: 0 }
    }

    /// The app changed: draw again if what is shown did, and tick while
    /// the numbers move on their own.
    fn sync(&mut self, key: Key, live: bool, cx: &mut Context<Self>) {
        if self.key != Some(key) {
            self.key = Some(key);
            cx.notify();
        }
        if live && self.tick.is_none() {
            self.start(cx);
        }
    }

    /// Its tick, if its numbers move and none runs.
    fn arm(&mut self, cx: &mut Context<Self>) {
        if self.tick.is_none() && self.moving(cx) {
            self.start(cx);
        }
    }

    fn start(&mut self, cx: &mut Context<Self>) {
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
                        cx.notify();
                        s.moving(cx)
                    })
                    .unwrap_or(false);
                if !go {
                    break;
                }
            }
            let _ = this.update(cx, |s, _| s.tick = None);
        }));
    }

    /// Its numbers move on their own: in the panel's view, of a store whose
    /// pace is live.
    fn moving(&self, cx: &App) -> bool {
        let Some(app) = self.app.upgrade() else { return false };
        let a = app.read(cx);
        self.slot.shown()
            && self
                .slot
                .of
                .get()
                .is_some_and(|(live, faded)| !faded && a.model.lives.get(live).is_some_and(|l| l.stats.pace.live(a.fx.clock())))
    }

    /// Tests: its tick runs.
    #[cfg(test)]
    pub(crate) fn ticking(&self) -> bool {
        self.tick.is_some()
    }

    fn toggle(&mut self, parts: bool, cx: &mut Context<Self>) {
        let _ = self.app.update(cx, |a, cx| a.toggle_live(parts, cx));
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

/// A section's caption, right of its label: dim, cut short where the
/// panel is narrow (the label whole).
pub(crate) fn caption(note: &'static str, sel: &'static str, p: &Palette) -> Div {
    mono(note, size::META, p.dim_ch).ml(px(12.)).min_w_0().overflow_hidden().text_ellipsis().debug_selector(move || format!("{sel} {note}"))
}

/// A key and its value, as the panel's other sections draw them.
fn kv(key: &'static str, value: String, color: Hsla, sel: &'static str, p: &Palette) -> Div {
    v_flex()
        .flex_1()
        .min_w_0()
        .h(px(KV))
        .gap(px(KV - 2. * LINE))
        .overflow_hidden()
        .child(display(key, size::D_S, p.dim_ch).debug_selector(move || format!("{sel}-key {key}")))
        .child({
            let shown = value.clone();
            mono(value, 13., color).debug_selector(move || format!("{sel} {shown}"))
        })
}

impl RailStats {
    fn draw(&self, cx: &Context<Self>) -> AnyElement {
        let Some(app) = self.app.upgrade() else { return div().into_any_element() };
        let Some((live, faded)) = self.slot.of.get() else { return div().into_any_element() };
        let a = app.read(cx);
        let Some(l) = a.model.lives.get(live) else { return div().into_any_element() };
        let s = &l.stats;
        let ui = a.stats_ui;
        let now = a.fx.clock();
        let full = theme::palette(cx);
        let p = if faded { full.faded() } else { full };
        let p = &p;
        let shown = Shown::of(s, now, faded);
        let parts = (ui.open && ui.parts).then(|| s.breakdown());
        let lines = plan(ui, window_known(s), parts.as_deref());
        let mut col = v_flex()
            .id("right-live")
            .debug_selector(|| "right-live".into())
            .size_full()
            .px(px(PAD_X))
            .pt(px(PAD_T))
            .border_b_1()
            .border_color(full.hair)
            .line_height(px(LINE))
            .overflow_hidden();
        // No hitbox of its own: the pointer over it is over the panel under
        // it (the panel's hover, its wheel, its scrollbar's strip, which
        // lies under the section's right edge); only its rows that act take
        // it, inside its padding.
        for (line, mt, h) in lines {
            let row = h_flex().w_full().flex_none().mt(px(mt)).h(px(h)).items_center();
            col = col.child(self.line(line, row, &shown, parts.as_deref(), ui, p, cx));
        }
        col.into_any_element()
    }

    #[allow(clippy::too_many_arguments)]
    fn line(&self, line: Line, row: Div, sh: &Shown, parts: Option<&Breakdown>, ui: Ui, p: &Palette, cx: &Context<Self>) -> AnyElement {
        match line {
            Line::Head => {
                let word = sh.state.word();
                let color = match sh.state {
                    State::Streaming => p.run_ch,
                    State::Waiting => p.prose_ch,
                    _ => p.dim_ch,
                };
                row.id("right-live-head")
                    .debug_selector(|| "live-head".into())
                    .cursor_pointer()
                    .gap(px(10.))
                    .child(section(label::LIVE, p))
                    .child(div().flex_1())
                    .child(mono(word, size::META, color).debug_selector(move || format!("live-state {word}")))
                    .child(
                        div()
                            .size(px(16.))
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(glyph::turn(if ui.open { 1. } else { 0. }, p.dim_ch)),
                    )
                    .on_click(cx.listener(|this, _, _, cx| this.toggle(false, cx)))
                    .into_any_element()
            }
            Line::Summary => {
                let t = sh.summary.clone();
                row.child(
                    mono(sh.summary.clone(), size::META, p.prose_ch)
                        .debug_selector(move || format!("live-summary {t}"))
                        .overflow_hidden()
                        .text_ellipsis(),
                )
                .into_any_element()
            }
            Line::Hero => {
                let v = sh.speed.clone();
                let color = if sh.speed_est { p.run_ch } else { p.ink };
                row.items_end()
                    .child(
                        mono(sh.speed.clone(), 32., color).line_height(px(34.)).debug_selector(move || format!("live-speed {}", v.trim())),
                    )
                    .child(mono("tok/s", size::META, p.dim_ch).ml(px(6.)).pb(px(5.)))
                    .child(div().flex_1())
                    .child(v_flex().items_end().gap(px(5.)).pb(px(3.)).child(display(label::OUTPUT, size::D_S, p.dim_ch)).child(mono(
                        sh.speed_note,
                        size::META,
                        if sh.speed_est { p.run_ch } else { p.dim_ch },
                    )))
                    .into_any_element()
            }
            Line::Facts => row
                .items_start()
                .child(kv(label::TTFT, sh.ttft.clone(), p.ink, "live-ttft", p))
                .child(kv(sh.avg_label, sh.avg.clone(), p.ink, "live-avg", p))
                .child(kv(label::CALLS, sh.calls.clone(), p.ink, "live-calls", p))
                .into_any_element(),
            Line::TurnHead => row
                .child(display(sh.turn_label, size::D_S, p.prose_ch).flex_none())
                .child(div().flex_1())
                .when(!sh.turn_note.is_empty(), |r| {
                    let note = sh.turn_note;
                    r.child(caption(note, "live-turn-note", p))
                })
                .into_any_element(),
            Line::TurnKv => {
                let [i, o, r, w] = sh.turn.clone();
                row.items_start()
                    .child(kv(label::IN, i, p.ink, "live-turn-in", p))
                    .child(kv(label::OUT, o, p.ink, "live-turn-out", p))
                    .child(kv(label::CACHE, r, p.ink, "live-turn-cache", p))
                    .child(kv(label::WRITE, w, p.ink, "live-turn-write", p))
                    .into_any_element()
            }
            Line::CtxHead => {
                let t = sh.ctx.clone();
                row.child(display(label::CONTEXT, size::D_S, p.prose_ch))
                    .child(div().flex_1())
                    .child(mono(sh.ctx.clone(), size::META, p.dim_ch).debug_selector(move || format!("live-ctx {t}")))
                    .into_any_element()
            }
            Line::Bar => row
                .bg(p.edge)
                .debug_selector(|| "live-bar".into())
                .child(div().h_full().w(relative(fill(sh.ratio))).bg(gauge(sh.ratio, p)).debug_selector(|| "live-bar-fill".into()))
                .into_any_element(),
            Line::Toggle => row
                .id("right-live-parts")
                .debug_selector(|| "live-parts-toggle".into())
                .cursor_pointer()
                .gap(px(8.))
                .child(
                    div().size(px(10.)).flex().items_center().justify_center().child(glyph::turn(if ui.parts { 1. } else { 0. }, p.dim_ch)),
                )
                .child(mono("What it holds", size::META, p.prose_ch))
                .child(div().flex_1())
                .child(mono("≈ estimated", size::META, p.dim_ch))
                .on_click(cx.listener(|this, _, _, cx| this.toggle(true, cx)))
                .into_any_element(),
            Line::Stack => {
                let mut bar = row.bg(p.edge);
                for r in parts.map(|b| b.rows.as_slice()).unwrap_or_default() {
                    bar = bar.child(div().h_full().w(relative(r.share as f32)).bg(part_color(r.part, p)));
                }
                bar.into_any_element()
            }
            Line::Part(i) => {
                let Some(b) = parts else { return row.into_any_element() };
                let r = &b.rows[i];
                let name = r.part.name(b.system_known);
                let (tok, pct) = (format!("≈{:>6}", compact(r.tokens)), format!("{:>5.1}%", r.share * 100.));
                let sel = format!("live-part {name} {} {}", tok.trim_start_matches('≈').trim(), pct.trim());
                row.gap(px(8.))
                    .debug_selector(move || sel.clone())
                    .child(div().size(px(8.)).flex_none().bg(part_color(r.part, p)))
                    .child(mono(name, size::META, p.prose_ch).flex_1().min_w_0().overflow_hidden().text_ellipsis())
                    .child(mono(tok, size::META, p.ink).flex_none())
                    .child(mono(pct, size::META, p.dim_ch).flex_none())
                    .into_any_element()
            }
            Line::Top(j) => {
                let Some(t) = parts.and_then(|b| b.top.get(j)) else { return row.into_any_element() };
                let tok = format!("≈{:>6}", compact(t.tokens));
                let sel = format!("live-top {} {}", t.label, tok.trim_start_matches('≈').trim());
                row.gap(px(8.))
                    .pl(px(16.))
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
            Line::SessionHead => row
                .child(display(label::SESSION, size::D_S, p.prose_ch).flex_none())
                .child(div().flex_1())
                .when(!sh.session_note.is_empty(), |r| {
                    let note = sh.session_note;
                    r.child(caption(note, "live-session-note", p))
                })
                .into_any_element(),
            Line::SessionKv => {
                let [t, c, h, _, _] = sh.session.clone();
                row.items_start()
                    .child(kv(label::TOKENS, t, p.ink, "live-session-tokens", p))
                    .child(kv(label::COST, c, p.cost_ch, "live-session-cost", p))
                    .child(kv(label::CACHE_HIT, h, p.ink, "live-session-hit", p))
                    .into_any_element()
            }
            Line::SessionKv2 => {
                let [_, _, _, r, t] = sh.session.clone();
                row.items_start()
                    .child(kv(label::REQUESTS, r, p.ink, "live-session-requests", p).id("live-requests").tooltip(|window, cx| {
                        crate::overlay::tip(
                            "Model calls in this conversation's history: its assistant messages, since its last compaction",
                            window,
                            cx,
                        )
                    }))
                    .child(kv(label::TOOLS, t, p.ink, "live-session-tools", p).id("live-tools").tooltip(|window, cx| {
                        crate::overlay::tip("Tool calls in this conversation's history, since its last compaction", window, cx)
                    }))
                    .child(div().flex_1())
                    .into_any_element()
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::{BAR, LINE, Line, PAD_B, PAD_T, ROW, STACK, Ui, avg, fill, height, plan, rate, secs};
    use crate::contents::breakdown;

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

    /// The bar fills to its share, and no further: a share past the window
    /// is a full bar (its text says how far past).
    #[test]
    fn the_bar_fills_no_further_than_full() {
        assert_eq!([fill(None), fill(Some(0.25)), fill(Some(1.0)), fill(Some(2.0))], [0., 0.25, 1., 1.]);
    }

    /// The height is its lines': the app keeps it, the view fills it.
    #[test]
    fn the_plan_is_the_height() {
        let closed = plan(Ui { open: false, parts: false }, true, None);
        assert_eq!(height(&closed), PAD_T + PAD_B + LINE * 2. + 10.);
        let open = plan(Ui::default(), true, None);
        let no_window = plan(Ui::default(), false, None);
        assert_eq!(height(&open) - height(&no_window), 10. + BAR, "no window size: no bar");
        let mut c = crate::contents::Contents::default();
        c.reset(&[
            json!({"role": "user", "content": "hi"}),
            json!({"role": "assistant", "content": [{"type": "tool_use", "id": "t", "name": "read", "input": {"path": "a"}}]}),
            json!({"role": "user", "content": [{"type": "tool_result", "tool_use_id": "t", "content": "x".repeat(99)}]}),
        ]);
        let b = breakdown(&c, Some(100), Some(1000));
        let parts = plan(Ui { open: true, parts: true }, true, Some(&b));
        let rows = b.rows.len() + b.top.len();
        assert_eq!(height(&parts) - height(&open), 10. + STACK + 10. + ROW * rows as f32 + 6. + LINE);
        assert!(parts.contains(&(Line::Top(0), 0., ROW)));
        // Folded with its breakdown open: folded.
        assert_eq!(plan(Ui { open: false, parts: true }, true, Some(&b)), closed);
    }
}
