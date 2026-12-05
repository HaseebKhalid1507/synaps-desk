//! Usage's Live now band drawn (Ledger port spec §2 `live`): the sessions
//! not at rest on the daemon this window is attached to
//! ([`crate::usage_live`]), two across (one under 900 px), each with its
//! tape from the store; the attached host over them and the other hosts a
//! line each under them. No aside yet (its flags come later): the band's
//! instrument takes both columns.
//!
//! Its glyphs are the shared ones on each session's and worker's own clock
//! (the rail's keys): the beat layer moves them, never a timer here. Its
//! ages and countdowns are read at the draw; one timer asks the next draw
//! when the first of them changes ([`AppView::arm_usage_tick`]). Its tapes
//! are asked of the store when the band shows a session first, when its
//! turn ends, and at most every [`TAPE_EVERY`] while it sends more; one
//! missed (not in the store, or nothing in it yet) again on its backoff
//! ([`RETRY`] doubling to [`RETRY_MAX`]), one held [`TAPE_STALE`] again
//! (the store an ingest behind), and every one at REFRESH. A round is its
//! store's and Usage's hold's ([`TapeAsk`]): asked of another, it lands
//! nowhere.
//!
//! **Only while seen** ([`AppView::live_seen`]: the window shown, Usage a
//! pane's visible tab). Else no tape is asked and the timer is let go; a
//! round or a board landing late keeps what it brings and asks or arms
//! nothing (a board's and REFRESH's asks wait). Seen again (the window
//! shown, the tab or pane back), what is due is asked and the timer armed
//! (Shady #150 R2-01).
//!
//! **Drawn apart from the page.** The band's body is its own view
//! ([`LiveBand`]), cached, drawn by the window's root ([`port`], in
//! [`crate::beat::Shell`]) over the place the Usage pane keeps for it
//! ([`Place`]: the pane lays the body out there, unpainted, so the bands
//! under it stand where they will). The pane is not its parent: its tick
//! (an age, a countdown: at Full each second) draws Live alone, never the
//! page (B2a round 2: drawn in the pane, each second was the whole page,
//! 9 to 13 ms). The pane drawing draws it too (its place, its data).

use std::cell::Cell;
use std::hash::{Hash, Hasher};
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::app::{AppView, display, mono};
use crate::chart::{self, Area};
use crate::fonts::TextPx as _;
use crate::forms::Surface;
use crate::glyph::{self, Ground};
use crate::motion::Level;
use crate::rail::State;
use crate::tabs::Kind;
use crate::theme::Palette;
use crate::usage::{self, NONE, SessionFile, Tape};
use crate::usage_live::{self, Live, NOT_HERE, Session, Worker};
use crate::usage_view::{Lay, Parts};

/// A session that sent more since its tape was asked has it asked again
/// at most this often (a turn's end asks at once).
pub(crate) const TAPE_EVERY: Duration = Duration::from_secs(30);
/// A tape missed (not in the store yet, or nothing in it) is asked again
/// this long after, doubling each miss, to [`RETRY_MAX`].
pub(crate) const RETRY: Duration = Duration::from_secs(5);
pub(crate) const RETRY_MAX: Duration = Duration::from_secs(60);
/// A tape held this long is asked again, the session still (the store was
/// an ingest behind when it was asked).
pub(crate) const TAPE_STALE: Duration = Duration::from_secs(120);
/// A tape not had from the store, why.
const NO_STORE: &str = "the tape needs the store";
/// Columns apart, two across.
const GAP: f32 = 32.;
/// Where a session's lines start: past its 16 px glyph and 10 px.
const INSET: f32 = 26.;
/// A cache line's ticks: 30 at 2 px, 1 px apart.
const TICKS_W: f32 = 89.;
/// A session block narrower than this has its cache line's words under
/// its ticks: beside them, under 180 px would be left for them.
const STACK_W: f32 = 420.;
/// The space of the under-900 worker count's glyph clocks, by session.
const COUNT_KEYS: u64 = 0x11FE << 48;

/// What a round of tapes was asked under ([`AppView::tape_ask`]): its
/// round, its source (the store's epoch and the daemon's generation, as
/// #135's fences) and Usage's hold.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct TapeAsk {
    pub round: u64,
    source: (u64, u64),
    ticket: Option<u64>,
}

/// A live session's tape as held: what the store said (or why not), when
/// it was asked and the list's messages and busy for the session then;
/// the misses in a row (none, or nothing in it).
#[derive(Clone, Debug)]
pub(crate) struct Held {
    pub at: Instant,
    pub messages: usize,
    pub busy: bool,
    pub got: Option<Result<Arc<Tape>, String>>,
    pub misses: u32,
}

impl Held {
    /// What it holds is a miss: none had, or nothing in it.
    fn missed(&self) -> bool {
        match &self.got {
            Some(Ok(t)) => t.marks.is_empty(),
            Some(Err(_)) => true,
            None => false,
        }
    }

    /// When it is asked again, the session unchanged: a miss on its
    /// backoff; one had, when it is [`TAPE_STALE`]; one out, never.
    fn again(&self) -> Option<Instant> {
        self.got.as_ref()?;
        let wait = if self.missed() { RETRY.saturating_mul(1 << self.misses.saturating_sub(1).min(4)).min(RETRY_MAX) } else { TAPE_STALE };
        Some(self.at + wait)
    }
}

/// A moment's wall clock in unix ms. Live reads its two clocks as one
/// [`crate::warm::Moment`]: a test that holds it ([`crate::warm::freeze`])
/// holds both.
fn unix_ms(wall: SystemTime) -> i64 {
    wall.duration_since(UNIX_EPOCH).map_or(0, |d| d.as_millis() as i64)
}

impl AppView {
    /// The band's data, now.
    pub(crate) fn live_now(&self) -> Live {
        let m = &self.model;
        let mut out = Live::default();
        for s in m.sessions.iter().filter(|s| s.lifecycle != "ending") {
            let state = m.fact(s);
            if !matches!(state, State::NeedsYou | State::Running | State::Asked | State::Workers) {
                continue;
            }
            // The store attached to it, in any pane.
            let lid = m.lives.ids().into_iter().find(|&l| m.lives[l].is_active(&s.id));
            let store = lid.map(|l| &m.lives[l]);
            let (waiting, running) = (m.waiting(s), m.workers(s));
            let heard = store.map(|l| l.stats.subagents.live());
            let doing = match lid {
                Some(l) => match self.now_for(l) {
                    crate::agent_rail::Now::Idle => usage_live::listed_doing(state, waiting, running),
                    now => now.text(),
                },
                None => usage_live::listed_doing(state, waiting, running),
            };
            out.running += running;
            out.sessions.push(Session {
                id: s.id.clone(),
                journal: if s.journal_id.is_empty() { s.id.clone() } else { s.journal_id.clone() },
                key: crate::rail::key_of(&s.id),
                title: s.label(),
                state,
                count: match state {
                    State::Workers => Some(running),
                    State::NeedsYou if waiting > 1 => Some(waiting),
                    _ => None,
                },
                model: crate::named::short_model(&s.model),
                created: crate::named::parse_rfc3339(&s.created_at),
                spend: Some(m.cost(s)),
                fill: match store {
                    Some(l) => l.stats.context_ratio().ok_or("not measured yet"),
                    None => Err(NOT_HERE),
                },
                window: store.and_then(|l| l.stats.view.as_ref()).map(|v| v.context_window).filter(|w| *w > 0),
                doing,
                attached: lid.is_some(),
                workers: usage_live::workers(&s.workers.rows, heard.as_deref()),
                more: s.workers.more,
                running,
            });
        }
        out
    }

    /// The store attached to session `id`.
    fn live_store(&self, id: &str) -> Option<&crate::live::Live> {
        self.model.lives.on(id)
    }

    /// The cache query answers: the daemon lists it and has not refused it.
    fn cache_asked(&self) -> bool {
        self.model.cache_expiry && self.model.expiry_query
    }

    /// A session's cache line now.
    fn live_cache(&self, s: &Session, now: crate::warm::Moment, calm: bool) -> usage_live::Cache {
        let st = self.live_store(&s.id).map(|l| &l.stats);
        usage_live::cache(st.and_then(|s| s.expiry.as_ref()), st.and_then(|s| s.warm.as_ref()), self.cache_asked(), s.attached, now, calm)
    }

    /// What Usage's cached pane reads of Live now, as one number: when it
    /// changes, the pane draws again (the ages and countdowns move by
    /// [`AppView::arm_usage_tick`]).
    pub(crate) fn usage_live_key(&self, h: &mut impl Hasher) {
        let live = self.live_now();
        for s in &live.sessions {
            (&s.id, &s.journal, &s.title, s.state, s.count, &s.model, s.created, s.attached, &s.doing, s.more, s.running).hash(h);
            (s.spend.map(f64::to_bits), s.fill.map(f64::to_bits).ok(), s.window).hash(h);
            for w in &s.workers {
                (&w.handle, &w.agent, std::mem::discriminant(&w.life), &w.doing, format!("{:?}", w.age)).hash(h);
            }
            // Each answer by when it came and what it said (an age's read
            // moves with each draw: not hashed).
            if let Some(st) = self.live_store(&s.id).map(|l| &l.stats) {
                st.expiry.as_ref().map(|e| (e.at.began(), format!("{:?}", e.answer))).hash(h);
                st.warm
                    .as_ref()
                    .map(|w| (w.at.began(), &w.mode, w.pinned, w.pings, w.spent.to_bits(), w.next_ping, w.flight.is_some()))
                    .hash(h);
            }
        }
        (self.cache_asked(), live.running, self.live_host_of(&live)).hash(h);
    }

    /// The attached daemon's host, as the store names it: the host its
    /// live sessions' tapes are on.
    #[cfg(test)]
    pub(crate) fn live_host(&self) -> Option<String> {
        self.live_host_of(&self.live_now())
    }

    /// [`Self::live_host`] of `live`: only the tapes of the sessions it
    /// shows, this store's (Shady #150 R1 P2-2), the newest asked first;
    /// none, unknown.
    fn live_host_of(&self, live: &Live) -> Option<String> {
        let mut held: Vec<&Held> = live.sessions.iter().filter_map(|s| self.usage.tapes.get(&s.journal)).collect();
        held.sort_by_key(|h| std::cmp::Reverse(h.at));
        held.into_iter().find_map(|h| h.got.as_ref()?.as_ref().ok()?.host.clone())
    }

    /// Live now is seen: the window shown and Usage a pane's visible tab
    /// (minimised, behind another tab, folded out of sight or closed, it
    /// isn't).
    pub(crate) fn live_seen(&self) -> bool {
        self.visible && self.visible_on_screen(Kind::Usage)
    }

    /// Usage shows Live now: its tapes due asked, its next draw armed.
    /// Not seen: neither, and its timer let go.
    #[cfg_attr(test, track_caller)]
    pub(crate) fn usage_live_due(&mut self, cx: &mut Context<Self>) {
        if !self.live_seen() {
            self.usage_tick = None;
            return;
        }
        let live = self.live_now();
        self.ask_tapes(&live, cx);
        self.arm_usage_tick(&live, cx);
    }

    /// Each session's tape that is due ([`Held`]): never asked; its turn
    /// ended since (busy then, not now); it sent more and its tape is
    /// [`TAPE_EVERY`] old. One round at a time, on one connection; the old
    /// tape kept until the new lands. The demo's from its own store.
    fn ask_tapes(&mut self, live: &Live, cx: &mut Context<Self>) {
        if self.usage.tapes_out {
            return;
        }
        // REFRESH: every one; a board landed since (the store's ingest on):
        // each missed.
        let (all, caught_up) = (std::mem::take(&mut self.usage.tapes_again), std::mem::take(&mut self.usage.tapes_caught_up));
        let now = Instant::now();
        let due: Vec<(String, usize, bool)> = live
            .sessions
            .iter()
            .filter_map(|s| {
                let meta = self.model.sessions.iter().find(|m| m.id == s.id)?;
                let due = match self.usage.tapes.get(&s.journal) {
                    None => true,
                    Some(h) => {
                        all || h.got.is_none()
                            || (caught_up && h.missed())
                            || (h.busy && !meta.busy)
                            || (h.messages != meta.messages && now.saturating_duration_since(h.at) >= TAPE_EVERY)
                            || h.again().is_some_and(|t| now >= t)
                    }
                };
                due.then(|| (s.journal.clone(), meta.messages, meta.busy))
            })
            .collect();
        if due.is_empty() {
            return;
        }
        self.usage.tapes_asked += 1;
        for (j, messages, busy) in &due {
            let (got, misses) = self.usage.tapes.get(j).map_or((None, 0), |h| (h.got.clone(), h.misses));
            self.usage.tapes.insert(j.clone(), Held { at: now, messages: *messages, busy: *busy, got, misses });
        }
        let ids: Vec<String> = due.into_iter().map(|d| d.0).collect();
        let ask = self.tape_ask();
        if self.synthetic && !self.usage.loads_live() {
            let got = ids
                .into_iter()
                .map(|j| {
                    let got = crate::demo::session_file(&j)
                        .and_then(|v| serde_json::from_value::<SessionFile>(v).ok())
                        .map(|f| Arc::new(Tape::of(&f)))
                        .ok_or_else(|| "not in the store yet".to_string());
                    (j, got)
                })
                .collect();
            self.land_tapes(ask, got, cx);
            return;
        }
        let Some(ch) = self.dash.channel() else {
            let got = ids.into_iter().map(|j| (j, Err(NO_STORE.to_string()))).collect();
            return self.land_tapes(ask, got, cx);
        };
        self.usage.tapes_out = true;
        cx.spawn(async move |this, cx| {
            let got = cx
                .background_spawn(async move {
                    let by = Instant::now() + crate::dash::REQUEST;
                    let mut c = match ch.open(by) {
                        Ok(c) => c,
                        Err(e) => return ids.into_iter().map(|j| (j, Err(e.to_string()))).collect::<Vec<_>>(),
                    };
                    ids.into_iter()
                        .map(|j| {
                            let (m, p) = usage::tape_query(&j);
                            let got = c.call::<SessionFile>(m, &p).map(|f| Arc::new(Tape::of(&f))).map_err(|e| match e {
                                crate::dash::Fail::Refused(code, _) if code == "not_found" => "not in the store yet".to_string(),
                                crate::dash::Fail::Http(404, _) => "not in the store yet".to_string(),
                                e => e.to_string(),
                            });
                            (j, got)
                        })
                        .collect()
                })
                .await;
            let _ = this.update(cx, |v, cx| v.land_tapes(ask, got, cx));
        })
        .detach();
    }

    /// What a round of tapes is asked under: its round, the store (its
    /// epoch) and Usage's hold.
    pub(crate) fn tape_ask(&mut self) -> TapeAsk {
        self.usage.tape_rounds += 1;
        TapeAsk { round: self.usage.tape_rounds, source: (self.dash_epoch(), self.model.daemon_gen), ticket: self.usage_ticket() }
    }

    /// A round of tapes lands: only the last round made, asked of this
    /// store and daemon under Usage's hold now (Shady #150 R1 P2-2); else
    /// nowhere. A miss counts toward its backoff; one had clears it.
    pub(crate) fn land_tapes(&mut self, ask: TapeAsk, got: Vec<(String, Result<Arc<Tape>, String>)>, cx: &mut Context<Self>) {
        if ask.round != self.usage.tape_rounds {
            return;
        }
        self.usage.tapes_out = false;
        if ask.source != (self.dash_epoch(), self.model.daemon_gen) || ask.ticket.is_none() || ask.ticket != self.usage_ticket() {
            return;
        }
        for (j, got) in got {
            if let Some(h) = self.usage.tapes.get_mut(&j) {
                h.got = Some(got);
                h.misses = if h.missed() { h.misses.saturating_add(1) } else { 0 };
            }
        }
        // Its next ask on the band's timer.
        let live = self.live_now();
        self.arm_usage_tick(&live, cx);
        #[cfg(test)]
        crate::wakes::note(|| "Live now's tapes landed: Usage's pane told".into());
        let pane = self.usage_pane.clone();
        cx.defer(move |cx| pane.update(cx, |_, cx| cx.notify()));
    }

    /// Usage's next draw for Live now: when the first age or countdown it
    /// says changes ([`usage_live::next_change`]), on one timer, kept while
    /// it is due first (a frame asks again; the timer asks the next when it
    /// fires). Nothing counting, or Live not seen: none.
    #[cfg_attr(test, track_caller)]
    pub(crate) fn arm_usage_tick(&mut self, live: &Live, cx: &mut Context<Self>) {
        #[cfg(test)]
        let by = std::panic::Location::caller();
        if !self.live_seen() {
            self.usage_tick = None;
            return;
        }
        let calm = self.fx.level() != Level::Full;
        let wide = self.view_width[crate::views::pane_slot(Kind::Usage)] >= usage::Folds::NARROW;
        let moment = crate::warm::Moment::now();
        let asked = self.cache_asked();
        let caches: Vec<_> = live
            .sessions
            .iter()
            .map(|s| {
                let st = &self.live_store(&s.id).filter(|_| asked)?.stats;
                let left = st.expiry.as_ref().and_then(|e| e.warm_left(moment)).unwrap_or_default();
                Some((left, st.warm.as_ref().and_then(|w| w.ping_in(moment))))
            })
            .collect();
        // A tape asked again on its own (a miss's backoff, one stale); a
        // round out, at its landing.
        let tapes = live
            .sessions
            .iter()
            .filter(|_| !self.usage.tapes_out)
            .filter_map(|s| self.usage.tapes.get(&s.journal)?.again())
            .map(|t| t.saturating_duration_since(moment.mono))
            .min();
        let next = usage_live::next_change(live, &caches, unix_ms(moment.wall) / 1000, moment.mono, calm, wide);
        let Some(due) = next.into_iter().chain(tapes).min() else { return };
        // A little after it changes, and never sooner than a fifth of a
        // second: what it says moves by the second at most.
        let due = moment.mono + (due + Duration::from_millis(5)).max(Duration::from_millis(200));
        let kept = self.usage_tick.as_ref().is_some_and(|(at, _)| *at <= due && *at > moment.mono);
        #[cfg(test)]
        crate::wakes::note(|| {
            let what = if kept { "the armed draw kept" } else { "armed" };
            format!(
                "Live asked at {by}: {what}; this ask's draw in {:?} (its first age or countdown {next:?}, tape {tapes:?})",
                due - moment.mono
            )
        });
        if kept {
            return;
        }
        let task = cx.spawn(async move |this, cx| {
            // Always on the executor's clock (a test's moves only when
            // it is advanced).
            let left = due.saturating_duration_since(Instant::now()).max(Duration::from_millis(1));
            cx.background_executor().timer(left).await;
            let _ = this.update(cx, |v, cx| {
                v.usage_tick = None;
                #[cfg(test)]
                {
                    v.usage.tick_wakes += 1;
                }
                #[cfg(test)]
                crate::wakes::note(|| format!("Live now's tick (seen {})", v.live_seen()));
                if v.live_seen() {
                    // Live alone draws (its own view), never the page.
                    match v.usage_live.clone() {
                        Some(live) => live.update(cx, |_, cx| cx.notify()),
                        None => v.usage_pane.update(cx, |_, cx| cx.notify()),
                    }
                    v.usage_live_due(cx);
                }
            });
        });
        self.usage_tick = Some((due, task));
        #[cfg(test)]
        {
            self.usage.tick_arms += 1;
        }
    }

    /// The band's parts: the caption in the margin, the note, and the
    /// place its body is drawn at, apart ([`LiveBand`]): laid out here as
    /// it draws, unpainted, recording where ([`Place`]).
    pub(crate) fn live_parts(&self, lay: &Lay, p: &Palette) -> Parts {
        let caption = display(self.live_now().caption(), 12., p.dim).line_height(px(16.)).into_any_element();
        let note = "Sessions and workers come from the daemon this window is attached to; fill, doing and cache only for \
                    the ones attached here. The tapes and other hosts come from the store, an ingest behind.";
        let place = self.live_place.clone();
        place.lay.set(Some(*lay));
        place.laid.set(place.laid.get() + 1);
        let mut ghost = self.live_body(lay, p, true);
        ghost.style().visibility = Some(Visibility::Hidden);
        let body = div()
            .w_full()
            .relative()
            .child(ghost)
            .child(canvas(move |b, window, _| place.at.set(Some((b, window.content_mask()))), |_, _, _, _| {}).absolute().inset_0())
            .into_any_element();
        Parts { controls: Some(caption), note: Some(note.into()), body, aside: None }
    }

    /// The band's body: the attached host, the sessions, the other hosts.
    /// A `ghost` (the pane's, laid out unpainted) has the same boxes and
    /// none of what draws in them: no glyph, no plot, nothing said.
    pub(crate) fn live_body(&self, lay: &Lay, p: &Palette, ghost: bool) -> Div {
        #[cfg(test)]
        if !ghost {
            self.usage.said.borrow_mut().clear();
            self.usage.live_draws.set(self.usage.live_draws.get() + 1);
        }
        let live = self.live_now();
        let calm = self.fx.level() != Level::Full;
        let moment = crate::warm::Moment::now();
        let now_ms = unix_ms(moment.wall);
        let now = now_ms / 1000;
        let said = |s: String| {
            #[cfg(test)]
            if !ghost {
                self.usage.said.borrow_mut().push(s);
            }
            #[cfg(not(test))]
            let _ = s;
        };
        said(format!("caption={}", live.caption()));
        let host = self.live_host_of(&live);
        let mut body = v_flex().w_full();
        let sq = |h: &str, hollow: bool| {
            let c = p.series(usage::host_color(h, 0));
            if hollow { div().size(px(8.)).flex_none().border_1().border_color(c) } else { div().size(px(8.)).flex_none().bg(c) }
        };
        let attached = match &host {
            Some(h) => h_flex()
                .gap(px(8.))
                .items_center()
                .child(sq(h, false))
                .child(mono(h.clone(), 12.5, p.ink).line_height(px(20.)))
                .child(mono("attached", 12.5, p.dim).line_height(px(20.)))
                .debug_selector({
                    let h = h.clone();
                    move || format!("usage-live-host {h} attached")
                }),
            None => h_flex().child(mono("the daemon this window is attached to", 12.5, p.dim).line_height(px(20.))),
        };
        body = body.child(attached.min_h(px(26.)));
        let inner = lay.instrument(false);
        let across = if lay.narrow { 1 } else { 2 };
        let w = ((inner - GAP * (across - 1) as f32) / across as f32).floor();
        if live.sessions.is_empty() {
            body = body.child(
                mono("Nothing is running on this daemon.", 12.5, p.dim).line_height(px(20.)).py(px(10.)).border_t_1().border_color(p.line),
            );
        }
        let mut blocks = live.sessions.iter().map(|s| self.live_block(s, w, lay.narrow, now, moment, calm, ghost, &said, p)).peekable();
        while blocks.peek().is_some() {
            body = body.child(h_flex().w_full().items_start().gap(px(GAP)).children(blocks.by_ref().take(across)));
        }
        // The other hosts: a line each, from each one's own summary; the
        // attached one (known by its sessions' tapes) left out, and only
        // when it is known: unknown, every host's line (Shady #150 R1 P2-5).
        if let Some(b) = self.usage.board.as_ref() {
            for o in b.hosts_now.iter().filter(|x| host.as_deref() != Some(x.host.as_str())) {
                let (word, on) = o.line(now_ms);
                said(format!("other {}={word}", o.host));
                let host = o.host.clone();
                body = body.child(
                    h_flex()
                        .w_full()
                        .min_h(px(26.))
                        .gap(px(8.))
                        .items_center()
                        .border_t_1()
                        .border_color(p.line)
                        .child(sq(&o.host, !on))
                        .child(mono(o.host.clone(), 12.5, p.ink).line_height(px(20.)))
                        .child(mono(word, 12.5, p.dim).line_height(px(20.)))
                        .debug_selector(move || format!("usage-live-other {host}")),
                );
            }
        }
        body
    }

    /// One session: its glyph, title and word; line 2; what it is doing,
    /// its tape (wide); its cache line; its workers (wide: a row each;
    /// narrow: one line).
    #[allow(clippy::too_many_arguments)]
    fn live_block(
        &self,
        s: &Session,
        w: f32,
        narrow: bool,
        now: i64,
        moment: crate::warm::Moment,
        calm: bool,
        ghost: bool,
        said: &dyn Fn(String),
        p: &Palette,
    ) -> Div {
        let id = s.id.clone();
        let (g, fam) = glyph::session(s.state);
        let (word_c, mark_c) = glyph::ink(fam, Ground::Canvas, p);
        let g = g.filter(|_| !ghost).map(|g| glyph::spinning16(&self.fx, g, mark_c, p.canvas, Surface::Card, s.key));
        let word = s.state.word().unwrap_or_default();
        said(format!("word {id}={word}{}", s.count.map(|c| format!(" {c}")).unwrap_or_default()));
        let l1 =
            h_flex()
                .w_full()
                .min_h(px(22.))
                .gap(px(10.))
                .items_center()
                .child(div().flex_none().size(px(16.)).children(g).debug_selector({
                    let id = id.clone();
                    move || format!("usage-live-glyph {id}")
                }))
                .child(div().flex_1().min_w_0().overflow_hidden().text_ellipsis().whitespace_nowrap().child(
                    div().text_px(14.).line_height(px(20.)).font_weight(FontWeight::SEMIBOLD).text_color(p.ink).child(s.title.clone()),
                ))
                .child(
                    h_flex()
                        .flex_none()
                        .gap(px(5.))
                        .items_baseline()
                        .child(display(word, 12., word_c).line_height(px(16.)))
                        .when_some(s.count, |d, c| d.child(mono(c.to_string(), 12., word_c))),
                );
        let line =
            |t: String, c: Hsla| mono(t, 12.5, c).line_height(px(20.)).w_full().overflow_hidden().text_ellipsis().whitespace_nowrap();
        let l2 = s.line2(now, calm);
        said(format!("l2 {id}={l2}"));
        let mut out = v_flex()
            .w(px(w))
            .flex_none()
            .pt(px(10.))
            .pb(px(12.))
            .gap(px(3.))
            .border_t_1()
            .border_color(p.line)
            .child(l1)
            .child(div().pl(px(INSET)).child(line(l2, p.dim)));
        if !narrow {
            said(format!("doing {id}={}", s.doing));
            out = out.child(div().pl(px(INSET)).child(line(s.doing.clone(), p.prose)));
            out = out.child(self.live_tape(s, ghost, said, p));
        }
        // The cache line.
        let c = self.live_cache(s, moment, calm);
        said(format!("cache {id}={}{}", c.text, c.keep.as_ref().map(|k| format!("|{k}")).unwrap_or_default()));
        said(format!("ticks {id}={}", c.lit.map_or_else(|| NONE.to_string(), |n| n.to_string())));
        let tone = match c.tone {
            crate::warm::Tone::Warn => p.warn,
            crate::warm::Tone::Ink => p.ink,
            crate::warm::Tone::Dim => p.dim,
        };
        let (lit, hot) = (c.lit, c.hot);
        let ink = crate::usage_view::ink(p);
        // Its words wrap in the block (a reason in full, never past its
        // edge); a block too narrow for them beside the ticks has them under
        // (Shady #150 R1 P2-6).
        let words = |t: String, c: Hsla, sel: String| {
            mono(t, 12.5, c).line_height(px(20.)).whitespace_normal().min_w_0().max_w_full().debug_selector(move || sel)
        };
        let text = h_flex()
            .flex_1()
            .min_w_0()
            .flex_wrap()
            .gap_x(px(12.))
            .child(words(c.text.clone(), tone, format!("usage-live-cache-text {id}")))
            .when_some(c.keep.clone(), |d, k| d.child(words(k, p.dim, format!("usage-live-keep {id}"))));
        let head =
            h_flex().gap(px(10.)).items_start().flex_none().child(display("C A C H E", 12., p.dim).line_height(px(20.)).flex_none()).child(
                div()
                    .w(px(TICKS_W))
                    .h(px(8.))
                    .mt(px(6.))
                    .flex_none()
                    .when(!ghost, |d| d.child(chart::plot(move |a| chart::plot_expiry(a, lit, hot), ink, None))),
            );
        let row = if w < STACK_W {
            v_flex().pl(px(INSET)).gap(px(2.)).child(head).child(text.w_full())
        } else {
            h_flex().pl(px(INSET)).gap(px(10.)).items_start().child(head).child(text)
        };
        out = out.child(row.debug_selector({
            let id = id.clone();
            move || format!("usage-live-cache {id}")
        }));
        // Its workers.
        if s.workers.is_empty() && s.running == 0 && s.more == 0 {
            return out.debug_selector(move || format!("usage-live-session {id}"));
        }
        // Under 900 px, or no rows to list (an older daemon's count only,
        // at any width: Shady #150 R1 P3-2): one line.
        if narrow || (s.workers.is_empty() && s.more == 0) {
            let parts = usage_live::workers_line(&s.workers, s.more, s.running);
            said(format!("workers {id}={}", parts.iter().map(|x| x.0.as_str()).collect::<String>()));
            let alive = s.running > 0 || s.workers.iter().any(|w| !w.life.ended());
            let (g, fam) = if alive { glyph::session(State::Workers) } else { (Some(glyph::Glyph::Ok), glyph::Family::Ok) };
            let (_, mark) = glyph::ink(fam, Ground::Canvas, p);
            let g = g
                .filter(|_| !ghost)
                .map(|g| glyph::spinning_on(&self.fx, g, mark, p.canvas, Surface::Card, crate::motion::key(COUNT_KEYS, s.key)));
            let mut row = h_flex().pl(px(INSET)).gap(px(10.)).items_center().child(div().flex_none().size(px(10.)).children(g));
            let mut text = h_flex().min_w_0().overflow_hidden();
            for (t, bad) in parts {
                text = text.child(mono(t, 12.5, if bad { p.err } else { p.dim }).line_height(px(20.)).whitespace_nowrap());
            }
            row = row.child(text).debug_selector({
                let id = id.clone();
                move || format!("usage-live-workers {id}")
            });
            out = out.child(row);
        } else {
            let tape = self.usage.tapes.get(&s.journal).and_then(|h| h.got.as_ref()?.as_ref().ok().cloned());
            let mut list = v_flex().ml(px(INSET - 15.)).pl(px(15.)).mt(px(4.)).border_l_1().border_color(p.line);
            for wk in &s.workers {
                list = list.child(self.live_worker(&id, wk, tape.as_deref(), now, calm, ghost, said, p));
            }
            if s.more > 0 {
                list = list.child(line(format!("{} more", s.more), p.dim).h(px(24.)));
            }
            out = out.child(list);
        }
        out.debug_selector(move || format!("usage-live-session {id}"))
    }

    /// A worker's row: its glyph (10 px, its handle's clock), agent, what
    /// it is doing, its age and its spend.
    #[allow(clippy::too_many_arguments)]
    fn live_worker(
        &self,
        session: &str,
        wk: &Worker,
        tape: Option<&Tape>,
        now: i64,
        calm: bool,
        ghost: bool,
        said: &dyn Fn(String),
        p: &Palette,
    ) -> Div {
        let (g, _, _, fam) = glyph::worker(wk.life);
        let (_, mark) = glyph::ink(fam, Ground::Canvas, p);
        let age = match wk.life {
            crate::subagents::Liveness::Started => String::new(),
            _ => wk.age.secs(now, Instant::now()).map(|s| usage_live::dur(s, calm && wk.age.counting())).unwrap_or_else(|| NONE.into()),
        };
        let spend = tape.and_then(|t| t.spent(&wk.handle)).map(usage::money).unwrap_or_else(|| NONE.into());
        let doing = wk.doing.clone().unwrap_or_else(|| NONE.into());
        said(format!("worker {session} {} {}={doing}|{age}|{spend}", wk.handle, wk.agent));
        let handle = wk.handle.clone();
        h_flex()
            .h(px(24.))
            .w_full()
            .gap(px(10.))
            .items_center()
            .child(
                div()
                    .flex_none()
                    .size(px(10.))
                    .when(!ghost, |d| d.child(glyph::spinning_on(&self.fx, g, mark, p.canvas, Surface::Card, wk.key))),
            )
            .child(mono(wk.agent.clone(), 12.5, p.ink).w(px(80.)).flex_none().overflow_hidden().text_ellipsis().whitespace_nowrap())
            .child(mono(doing, 12.5, p.dim).flex_1().min_w_0().overflow_hidden().text_ellipsis().whitespace_nowrap())
            .child(mono(age, 12.5, p.dim).flex_none())
            .child(h_flex().w(px(56.)).flex_none().justify_end().child(mono(spend, 12.5, p.prose)))
            .debug_selector(move || format!("usage-live-worker {handle}"))
    }

    /// A session's tape (port spec §2 `tape`), or why there is none.
    fn live_tape(&self, s: &Session, ghost: bool, said: &dyn Fn(String), p: &Palette) -> Div {
        let id = s.id.clone();
        let held = self.usage.tapes.get(&s.journal).and_then(|h| h.got.clone());
        let out = div().pl(px(INSET)).mt(px(3.)).mb(px(2.));
        match held {
            Some(Ok(t)) if !t.marks.is_empty() => {
                said(format!("tape {id}={}", t.marks.len()));
                let window = s.window.unwrap_or(t.top()).max(1);
                let ink = crate::usage_view::ink(p);
                out.child(
                    div()
                        .w_full()
                        .h(px(chart::TAPE_H))
                        .when(!ghost, |d| d.child(chart::plot(move |a: Area| chart::plot_tape(a, &t.marks, window), ink, None)))
                        .debug_selector(move || format!("usage-live-tape {id}")),
                )
            }
            Some(Ok(_)) => out.child(mono("no requests in the store yet", 12., p.dim).line_height(px(16.))),
            Some(Err(why)) => out.child(mono(why, 12., p.dim).line_height(px(16.))),
            None => out.h(px(chart::TAPE_H)),
        }
    }

    /// Tests: what Live now drew, said.
    #[cfg(test)]
    pub(crate) fn live_said(&self) -> Vec<String> {
        self.usage.said.borrow().clone()
    }
}

// ── drawn apart: the place, the view, the root's port ────────────────────

/// The place the Usage pane keeps for Live now's body: where it was laid
/// out (and its clip), the band's layout, the pane's draws of it and the
/// one the view last drew for, and the body's height as the view last laid
/// it out.
#[derive(Default)]
pub(crate) struct Place {
    at: Cell<Option<(Bounds<Pixels>, ContentMask<Pixels>)>>,
    lay: Cell<Option<Lay>>,
    laid: Cell<u64>,
    drawn: Cell<u64>,
    natural: Cell<f32>,
}

impl Place {
    /// No place: Usage is not on screen.
    pub(crate) fn clear(&self) {
        self.at.set(None);
    }

    /// Laid out, and not wholly outside its clip (scrolled out of the
    /// page's view: kept, but drawn by nothing).
    pub(crate) fn shown(&self) -> bool {
        self.at.get().is_some_and(|(b, m)| b.intersects(&m.bounds))
    }
}

/// Live now's body, a view of its own: drawn by the window's root at the
/// Usage pane's [`Place`], again when notified (its tick) or when the pane
/// drew since.
pub(crate) struct LiveBand {
    app: WeakEntity<AppView>,
    place: Rc<Place>,
    /// Its draws (tests, the bench).
    pub(crate) renders: u64,
}

impl LiveBand {
    pub(crate) fn new(app: WeakEntity<AppView>, place: Rc<Place>) -> Self {
        LiveBand { app, place, renders: 0 }
    }
}

impl Render for LiveBand {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.renders += 1;
        #[cfg(all(test, feature = "measure"))]
        crate::measure::rendered(_window, crate::measure::What::Live);
        let me = cx.entity_id();
        let (Some(app), Some(lay)) = (self.app.upgrade(), self.place.lay.get()) else { return div().into_any_element() };
        let cx: &App = cx;
        let p = crate::theme::palette(cx);
        let a = app.read(cx);
        // What moves in it from here asks its own frames (`LIVE_PANE`);
        // its glyphs' sites are its own.
        a.fx.apart_begins(me);
        let body = a.live_body(&lay, &p, false);
        a.fx.in_pane(None);
        let (fx, place) = (a.fx.clone(), self.place.clone());
        div()
            .relative()
            .w_full()
            .child(body)
            .child(
                canvas(
                    move |b, _, _| place.natural.set(f32::from(b.size.height)),
                    move |_, _, window, _| {
                        if fx.pane_frame(crate::motion::LIVE_PANE) {
                            window.request_animation_frame();
                        }
                    },
                )
                .absolute()
                .inset_0(),
            )
            .into_any_element()
    }
}

/// Live now's body drawn by the window's root at its [`Place`], when the
/// place is in the page's view.
pub(crate) struct Port {
    live: Entity<LiveBand>,
    fx: Rc<crate::motion::Motion>,
}

pub(crate) fn port(live: &Entity<LiveBand>, fx: &Rc<crate::motion::Motion>) -> Port {
    Port { live: live.clone(), fx: fx.clone() }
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
        let place = self.live.read(cx).place.clone();
        let Some((b, mask)) = place.at.get().filter(|_| place.shown()) else {
            // Out of sight: no glyph of it for the layer to paint.
            self.fx.apart_gone();
            return None;
        };
        // The pane drew since it last did: drawn afresh (what it shows, or
        // where, changed). Else cached: drawn again only when notified (its
        // tick), or when its place or clip moves (GPUI's cache key).
        let fresh = place.drawn.replace(place.laid.get()) != place.laid.get();
        let view = AnyView::from(self.live.clone());
        let mut el = if fresh {
            view.into_any_element()
        } else {
            view.cached(StyleRefinement::default().w(b.size.width).h(b.size.height)).into_any_element()
        };
        window.with_content_mask(Some(mask), |window| el.prepaint_as_root(b.origin, b.size.into(), window, cx));
        // Its lines not as tall as the place the pane laid out (a
        // countdown's words wrapping otherwise since): the pane lays it out
        // again.
        if (place.natural.get() - f32::from(b.size.height)).abs() > 0.5
            && let Some(app) = self.live.read(cx).app.upgrade()
        {
            #[cfg(test)]
            crate::wakes::note(|| "Live now's height changed: Usage's pane told".into());
            let pane = app.read(cx).usage_pane.clone();
            cx.defer(move |cx| pane.update(cx, |_, cx| cx.notify()));
        }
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
            self.fx.painting_apart(true);
            window.with_content_mask(Some(*mask), |window| el.paint(window, cx));
            self.fx.painting_apart(false);
        }
    }
}
