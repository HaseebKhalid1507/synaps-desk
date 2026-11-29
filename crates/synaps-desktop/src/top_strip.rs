//! The top strip (synaps-cards `docs/blocks.md` v1.3 §6.4, §8.2's D9 row,
//! with B7's `blocks/2`): the one block the agent put `at:"top"`, a note
//! or a status, drawn as a fixed two-line strip over the list in the
//! sticky layer ([`crate::sticky`]). It is a layer, so it reflows nothing:
//! the rows under it keep their places and scroll under it, as they do
//! under the inline band.
//!
//! - **Where.** Across the column, from the list's top. The labels pinned
//!   inline (F8) pin under it; hanging ones keep the gutter beside it.
//!   [`AppView::sticky_inset`] counts it, so a row brought into view (the
//!   walk, a card, a prompt) clears it. The list has head room under it
//!   while it draws, a row of the list's own over the transcript's first
//!   ([`AppView::sync_inset`]), so the transcript's start reads clear of it
//!   at the list's top. No row of the transcript's changes height for it.
//!   Scrolled into the transcript, its coming and going moves nothing on
//!   screen (the list's scroll anchor keeps the rows still). At the very
//!   top, the transcript slides clear of it over ~150 ms on the app's
//!   easing, and back as it goes; at once in Reduced and Off. As it goes,
//!   the view's top anywhere inside its head room is the very top: the
//!   rows slide up to the list's top (never a frame's jump: no step over
//!   half of what is left or a device pixel, whichever is more; a device
//!   pixel or less left, at any scale, is nothing to slide); at its
//!   bottom edge or below it, no row on screen moves.
//! - **What.** Two lines, each one line high whatever its content
//!   ([`strip_h`]). Line 1 has the life glyph, the title, the kind and
//!   `rN`, and a status's state word. Line 2 has a status's text, its
//!   detail and its meter, or a note's text. Both ellipsize.
//! - **Its past** (D7's walk, §3.6) draws in it: the revision in view, its
//!   label in place of `rN`, `loading r1…` until the re-fold scratch has
//!   it, never the live block under a past label. An earlier incarnation
//!   of a kind it doesn't draw (a plan, a file, a diff, behind
//!   `— replaced —`) draws as its kind and label on line 1 and its
//!   one-line summary on line 2, as a folded rail section does
//!   ([`crate::agent_rail::summary`]), with `open`: `o` draws it whole at
//!   its anchor's row, whatever folds the block, view only, until the
//!   view closes (`o` again, `]` to the latest, Esc), and it is back on
//!   top. Its fold there is the view's own ([`AppView::open_fold`]); the
//!   block's is as it was. `R` restores none of another incarnation.
//! - **Look.** The cards-D language (§6.1): square, borderless, read by
//!   its `card_d` fill. The accent spine marks it as living, and a 1 px
//!   `hair` rule sits under it, as under the band, so a block scrolled up
//!   against it doesn't merge with it.
//! - **The pointer.** It takes the pointer but not the wheel, as the inline
//!   band does: nothing hidden under it is clicked or hovered, and the
//!   wheel still scrolls the list. Hovering it shows `unpin · ×` over line
//!   1's end. Each is a painted target, as a header's hover actions are.
//! - **Keys.** The walk reaches it first, in reading order. `p` unpins it,
//!   `x` dismisses it, `u` shows it again (from its tombstone). `e` says
//!   where it's edited: in the transcript, once `p` puts it there.
//! - **Unpinned or dismissed.** `p` is local, a pin of this desk's
//!   presentation ([`crate::presentation`]): the block then draws as a
//!   transcript block at its `Place::Top` anchor's row, and `p` again pins
//!   it back. Dismissed, it draws as its tombstone there, as any block does
//!   ([`AppView::pinned_in`]). Either way the board still holds the strip
//!   for it: unpinning is presentation, never a move.
//! - **The cap of 1** is the board's (B7): a second put on top draws at its
//!   call, marked `op skipped`, and a move there is skipped and logged.
//! - **Motion.** Placement: at rest it asks for no frame (its head room's
//!   slide, at the very top, ends). Its values
//!   glow once when bound, as the row's do (the same keys). Its glyph beats
//!   on the beat layer, which the band's cover leaves it
//!   ([`crate::sticky::Layer`]).

use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use synaps_client::blocks::{Body, Drawn, Shown};

use crate::app::AppView;
use crate::blocks::{GLOW_KEYS, Geo, bound_value, life_of, row_id, title_of, word_color};
use crate::fonts::{self, TextPx as _};
use crate::glyph;
use crate::live::LiveId;
use crate::motion;
use crate::theme::{self, Metrics};
use crate::walk::{At, Hover};

/// The strip's lines: two, whatever it holds.
pub(crate) const STRIP_LINES: usize = 2;

/// Its padding above and below its lines.
fn pad_y(m: &Metrics) -> f32 {
    (6. * m.r).round()
}

/// The strip's height at metrics `m`: its two lines and their padding
/// (the rule under it is 1 px more).
pub(crate) fn strip_h(m: &Metrics) -> f32 {
    Geo::of(m).line * STRIP_LINES as f32 + 2. * pad_y(m)
}

/// Under this, px, the view is at an edge, and a remainder of the head
/// room is nothing to slide: a device pixel at the window's `scale` (the
/// layout draws on device pixels), at any scale.
fn edge(scale: f32) -> f32 {
    1. / scale.max(0.5)
}

/// The list's head room under the strip (module docs): a row of the
/// list's own at its top while the strip draws ([`crate::turns::HEAD`]).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct Inset {
    /// The list it is of ([`crate::pane::Pane::list_gen`]): on another
    /// (a tab, a pane, a reset), what it is there, placed at once.
    pub list: u64,
    /// Its height this frame.
    pub h: f32,
    /// Its slide at the very top: from, to, since.
    pub slide: Option<(f32, f32, std::time::Instant)>,
}

/// The kinds the strip draws (B7 puts only these on top); a past
/// revision of another (an earlier incarnation's) draws as its kind and
/// summary (module docs).
pub(crate) fn draws(b: &Body) -> bool {
    matches!(b, Body::Note(_) | Body::Status(_))
}

/// The hover actions it offers (module docs).
pub(crate) const STRIP_ACTS: [(Hover, &str); 2] = [(Hover::Pin, "unpin"), (Hover::Dismiss, "×")];

impl AppView {
    /// The list's head room under the strip, before the list's layout
    /// (module docs): the strip's height and its rule while one draws, a
    /// row of the list's own over the transcript's first. It comes and goes
    /// with the strip: scrolled into the transcript, at once, under the
    /// scroll anchor (GPUI's splice keeps the rows under the view still);
    /// at the very top (as it goes, the view's top anywhere inside it),
    /// sliding the transcript ([`motion::RAPID`] on [`motion::ease::OUT`],
    /// spatial: at once in Reduced and Off), its row gone at its slide's
    /// end.
    pub(crate) fn sync_inset(&mut self, m: &Metrics) {
        use crate::turns::{HEAD, head_rows};
        use gpui_kit::ListOffset;
        let want = self.strip_shown().map(|_| strip_h(m) + 1.);
        let edge = edge(self.scale);
        let now = self.fx.now();
        let fx = &self.fx;
        let k = |since| fx.shot(Some(since), std::time::Duration::ZERO, motion::RAPID, &motion::ease::OUT, motion::Kind::Spatial);
        let pane = &mut self.panes.cur;
        let list = pane.list_gen;
        let has = head_rows(&pane.disp) == 1;
        let was = pane.inset.h;
        // Another list (a tab, a pane, a reset): as it is there, at once.
        let fresh = pane.inset.list != list;
        let mut i = if fresh { Inset { list, h: if has { want.unwrap_or(0.) } else { 0. }, slide: None } } else { pane.inset };
        let step = |i: &mut Inset| {
            if let Some((from, to, since)) = i.slide {
                let k = k(since);
                i.h = if k >= 1. { to } else { from + (to - from) * k };
                if k >= 1. {
                    i.slide = None;
                }
            }
        };
        step(&mut i);
        let following = pane.list.is_following_tail();
        // The view's top, px into the list; at the very top, or following a
        // tail that fits (drawn from the list's top: a long one's top is
        // out of view, where its slide shows nothing).
        let at = -f32::from(pane.list.scroll_px_offset_for_scrollbar().y);
        let top = !fresh && (following || at <= edge);
        match (has, want) {
            (false, Some(to)) => {
                pane.disp.insert(0, HEAD);
                pane.list.splice(0..0, 1);
                if top && !following {
                    // GPUI's splice moved the view's anchor past it: on it,
                    // so the transcript slides under it as it opens.
                    pane.list.scroll_to(ListOffset { item_ix: 0, offset_in_item: px(0.) });
                }
                i.h = if top { 0. } else { to };
                i.slide = top.then_some((0., to, now));
            }
            (true, None) if !i.slide.is_some_and(|s| s.1 == 0.) => {
                // What of it shows, from the view's top: the view's top
                // inside it is the very top, however little shows (the
                // ruling, Shady #119 R2.3; under [`edge`] there's nothing
                // to draw of a slide); it closes from there, the view on
                // its top (where it is on screen). At its bottom edge or
                // below, it goes at once under the anchor: no row moves.
                let shows = if following { i.h } else { (i.h - at).max(0.) };
                if !fresh && shows > edge {
                    if !following && at > 0. {
                        pane.list.scroll_to(ListOffset { item_ix: 0, offset_in_item: px(0.) });
                    }
                    (i.h, i.slide) = (shows, Some((shows, 0., now)));
                } else {
                    (i.h, i.slide) = (0., None);
                }
            }
            // Back mid-slide: on from where it is; a new text size: at once.
            (true, Some(to)) if i.slide.map_or(i.h, |s| s.1) != to => match i.slide {
                Some(_) => i.slide = Some((i.h, to, now)),
                None => i.h = to,
            },
            _ => {}
        }
        step(&mut i);
        if head_rows(&pane.disp) == 1 && want.is_none() && i.slide.is_none() {
            // Closed: its row goes (the view, on it, comes to the
            // transcript's first row: where it already is).
            pane.disp.remove(0);
            pane.list.splice(0..1, 0);
            i.h = 0.;
        } else if has && i.h != was {
            pane.list.remeasure_items(0..1);
        }
        pane.inset = i;
    }

    /// The block on top of board `d` if it draws as store `live`'s strip:
    /// it isn't unpinned on this desk (`p`), nor dismissed (then it draws
    /// at its anchor, its tombstone), nor opened by the walk of the pane
    /// acted on (`o`: its past revision of another kind, at its anchor).
    pub(crate) fn strip_of<'a>(&self, live: LiveId, d: &'a Drawn) -> Option<&'a Shown> {
        let s = d.top.as_ref()?;
        let conv = self.conversation(live);
        let pinned = matches!(self.block_desires().placed(&conv, &s.block), cards_spec::board::Place::Top(_));
        let row = row_id(&s.block.id);
        let opened = live == self.panes.cur.live
            && self.panes.cur.walk.walk.as_ref().is_some_and(|w| w.open && w.rev.is_some() && w.at == At::Block(row));
        (pinned && !opened && self.look_in(live, d, s) == crate::rail_wishes::Look::Full).then_some(s)
    }

    /// The pane acted on's strip, on the board its rows draw: its own
    /// session's transcript (a worker's view has none).
    pub(crate) fn strip_shown(&self) -> Option<Shown> {
        let live = self.panes.cur.live;
        let l = &self.model.lives[live];
        let board = l.shown().has_blocks() && l.watch.focused().is_none();
        let d = l.transcript.drawn().filter(|_| board)?;
        self.strip_of(live, d).cloned()
    }

    /// The strip's block if it is row `row`.
    pub(crate) fn strip_at(&self, row: u64) -> Option<Shown> {
        self.strip_shown().filter(|s| row_id(&s.block.id) == row)
    }

    /// The strip over the list of the pane acted on, in the sticky layer's
    /// box: its element, and how much of the list it covers (its height and
    /// its rule). `None`: no strip draws.
    pub(crate) fn top_strip(&self, cx: &mut Context<Self>) -> Option<(AnyElement, f32)> {
        let live = self.strip_shown()?;
        let (p, m, lay) = (theme::palette(cx), theme::metrics(cx), self.panes.cur.layout);
        let g = Geo::of(&m);
        let h = strip_h(&m);
        let (id, tag) = (row_id(&live.block.id), live.block.tag);
        let pane = self.panes.cur.id;
        // A past revision in the walk's view (D7, §3.6) draws here, as in its
        // row: its body from the re-fold scratch once there, its label in
        // place of `rN`; until then (or if it can't be had) line 1 says so
        // and line 2 is empty. Never the live block under a past label, and
        // `R` restores what this draws ([`AppView::restore`] reads the same).
        let past = self.walk_past(id);
        let wait = past.as_ref().and_then(|v| v.wait());
        let s = past.as_ref().and_then(|v| v.ready().cloned()).unwrap_or_else(|| live.clone());
        let streaming = past.is_none() && self.model.lives[self.panes.cur.live].shown().busy();
        let b0 = &s.block;
        // An earlier incarnation's kind the strip doesn't draw: its kind,
        // its label and its one-line summary (the rail's folded line), and
        // `open` (`o`) to see it whole at its anchor's row.
        let other = past.is_some() && wait.is_none() && !draws(&b0.body);
        let (life, word) = life_of(&b0.body, streaming);
        // The row's glow keys: unpinned, it glows on as its row; a past
        // revision has its own (stepping never glows).
        let gid = id ^ self.past_salt(id);
        let glow = |field: u64, v: u64, c: Hsla| self.fx.glow(motion::key(GLOW_KEYS, gid ^ field.rotate_left(13)), v, c);
        let title_c = glow(1, bound_value(&s, |_| s.bound.as_ref().map(|b| b.title.clone())), p.prose_t);
        let word_c = glow(2, bound_value(&s, |b| life_of(b, true).1), word_color(life, &p));
        let fit = crate::blocks::Fit::of(lay.column);
        let rev = match &past {
            Some(v) if other => format!("{} · {}", b0.body.kind().as_str(), v.head()),
            Some(v) => v.head(),
            None if b0.pending => "pending".to_string(),
            None => format!("{} · r{}", b0.body.kind().as_str(), b0.rev),
        };
        let line = |d: Div| d.h(px(g.line)).w_full().gap(px(g.gap)).items_center().whitespace_nowrap().overflow_hidden();
        let cut = |d: Div| d.min_w_0().flex_shrink(1.).overflow_hidden().text_ellipsis();
        // Its hover actions, over line 1's end; the lease's note there
        // instead while it says something (as a header's).
        let says = self.block_says(id, &g, p.card_d, &p, &m);
        let hovered = self.panes.cur.lease.head.filter(|h| h.0 == id).map(|h| h.1);
        let acts = hovered.filter(|_| says.is_none() && past.is_none() && self.block_desires().wired()).map(|since| {
            self.hover_actions(id, since, &STRIP_ACTS, p.card_d, &p, |act, el| {
                let press =
                    crate::lease::Press { at: crate::lease::Target { row: id, tag }, act: crate::lease::Act::Hover(act), group: None };
                el.on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, _: &MouseDownEvent, _, cx| {
                        cx.stop_propagation();
                        this.block_down(pane, press, cx);
                    }),
                )
                .on_mouse_up(
                    MouseButton::Left,
                    cx.listener(move |this, _: &MouseUpEvent, window, cx| {
                        cx.stop_propagation();
                        this.in_pane(pane, |this| this.hover_up(id, act, window, cx));
                    }),
                )
            })
        });
        let first = line(h_flex())
            .relative()
            .font_family(fonts::SANS)
            .text_px(m.label)
            .debug_selector(move || format!("top-strip-head {id}"))
            .when(wait.is_none(), |d| {
                d.child(div().flex_none().child(glyph::indicator(
                    &self.fx,
                    life,
                    p.card_d,
                    &p,
                    self.fx.col(pane).change(motion::Tag::Outcome, gid, life.code(), None),
                    None,
                )))
            })
            .child(match &wait {
                // `loading r1…`, `r1 unavailable · why`: in its title's place.
                Some(w) => {
                    let t = format!("top-strip-past-wait {id} {w}");
                    cut(div()).text_color(p.dim_t).debug_selector(move || t.clone()).child(w.clone())
                }
                None => cut(div())
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(title_c)
                    .debug_selector(move || format!("top-strip-title {id}"))
                    .child(title_of(&s)),
            })
            .child(div().flex_1().min_w(px(8.)))
            // A past revision's label always: it says what the strip draws.
            .when(fit.rev || past.is_some(), |d| {
                let t = format!("top-strip-rev {id} {rev}");
                d.child(
                    div()
                        .flex_none()
                        .font_family(fonts::MONO)
                        .text_px(m.meta)
                        .text_color(p.dim_t)
                        .debug_selector(move || t.clone())
                        .child(rev.clone()),
                )
            })
            .when_some(word.filter(|_| fit.word && wait.is_none()), |d, w| {
                d.child(div().flex_none().text_px(m.meta).text_color(word_c).child(w))
            })
            .children(says)
            .children(acts);
        let second = match &b0.body {
            // Waiting for its past revision: nothing of the live one.
            _ if wait.is_some() => line(h_flex()),
            _ if other => {
                let t = crate::agent_rail::summary(&s);
                let said = format!("top-strip-summary {id} {t}");
                let press = crate::lease::Press {
                    at: crate::lease::Target { row: id, tag },
                    act: crate::lease::Act::Hover(Hover::Open),
                    group: None,
                };
                let (ink, hot) = (p.dim_t, p.prose_t);
                let open = div()
                    .id(("top-strip-open", id))
                    .flex_none()
                    .cursor_pointer()
                    .text_color(ink)
                    .hover(move |st| st.text_color(hot))
                    .debug_selector(move || format!("top-strip-open {id}"))
                    .child("open")
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, _: &MouseDownEvent, _, cx| {
                            cx.stop_propagation();
                            this.block_down(pane, press, cx);
                        }),
                    )
                    .on_mouse_up(
                        MouseButton::Left,
                        cx.listener(move |this, _: &MouseUpEvent, window, cx| {
                            cx.stop_propagation();
                            this.in_pane(pane, |this| this.hover_up(id, Hover::Open, window, cx));
                        }),
                    );
                line(h_flex())
                    .font_family(fonts::MONO)
                    .text_px(m.meta)
                    .child(cut(div()).text_color(p.dim_t).debug_selector(move || said.clone()).child(t))
                    .child(div().flex_1().min_w(px(8.)))
                    .child(open)
            }
            Body::Status(st) => {
                let text_c = glow(3, bound_value(&s, |b| if let Body::Status(x) = b { Some(x.text.clone()) } else { None }), p.prose_t);
                let detail_c = glow(4, bound_value(&s, |b| if let Body::Status(x) = b { Some(x.detail.clone()) } else { None }), p.dim_t);
                let meter = st.progress.map(|pr| {
                    let k = if pr.of == 0 { 0. } else { (pr.n as f32 / pr.of as f32).clamp(0., 1.) };
                    let w = (72. * m.r).round();
                    let fill =
                        glow(5, bound_value(&s, |b| if let Body::Status(x) = b { x.progress.map(|q| (q.n, q.of)) } else { None }), p.acc);
                    h_flex()
                        .flex_none()
                        .gap(px(6.))
                        .items_center()
                        .child(div().w(px(w)).h(px(3.)).bg(p.well_d).child(div().h_full().w(px((w * k).round())).bg(fill)))
                        .child(div().font_family(fonts::MONO).text_px(m.meta).text_color(p.dim_t).child(format!("{}/{}", pr.n, pr.of)))
                });
                let said = format!("top-strip-text {id} {}", st.text);
                line(h_flex())
                    .font_family(fonts::SANS)
                    .child(
                        cut(div())
                            .text_px(m.label)
                            .text_color(text_c)
                            .debug_selector(move || said.clone())
                            .child(crate::ask::shown(&st.text, cards_spec::Lines::Single)),
                    )
                    .children(st.detail.as_deref().filter(|d| !d.is_empty()).map(|d| {
                        cut(div())
                            .flex_shrink(4.)
                            .text_px(m.meta)
                            .text_color(detail_c)
                            .child(crate::ask::shown(d, cards_spec::Lines::Single))
                    }))
                    .child(div().flex_1())
                    .children(meter)
            }
            Body::Note(n) => {
                let text_c = glow(6, bound_value(&s, |b| if let Body::Note(x) = b { Some(x.text.clone()) } else { None }), p.prose_t);
                let said = format!("top-strip-text {id} {}", n.text);
                line(h_flex()).font_family(fonts::SANS).child(
                    cut(div())
                        .text_px(m.label)
                        .text_color(text_c)
                        .debug_selector(move || said.clone())
                        .child(crate::ask::shown(&n.text, cards_spec::Lines::Single)),
                )
            }
            // The board puts nothing else on top (B7).
            _ => line(h_flex()),
        }
        .debug_selector(move || format!("top-strip-body {id}"));
        let el = div()
            .absolute()
            .top_0()
            .left(px(lay.left))
            .w(px(lay.column))
            .h(px(h + 1.))
            .debug_selector(move || format!("top-strip {id}"))
            .child(
                v_flex()
                    .id(("top-strip", id))
                    .relative()
                    .w_full()
                    .h(px(h))
                    .py(px(pad_y(&m)))
                    .pl(px(g.spine + g.pad))
                    .pr(px(g.pad))
                    .bg(p.card_d)
                    // It hides live rows: nothing under it is clicked or
                    // hovered; the wheel still scrolls the list.
                    .block_mouse_except_scroll()
                    // The spine: the agent can still change it.
                    .child(
                        div()
                            .absolute()
                            .left_0()
                            .top_0()
                            .bottom_0()
                            .w(px(g.spine))
                            .bg(p.acc)
                            .debug_selector(move || format!("top-strip-spine {id}")),
                    )
                    .child(first)
                    .child(second)
                    .children(self.walk_ring(At::Block(id), tag, None, &p))
                    .on_hover(cx.listener(move |this, over: &bool, _, cx| this.head_hover(pane, id, *over, cx))),
            )
            .child(div().w_full().h(px(1.)).bg(p.hair).debug_selector(move || format!("top-strip-rule {id}")));
        Some((el.into_any_element(), h + 1.))
    }
}

#[cfg(test)]
mod tests {
    // Not `super::*`: that brings in gpui's `test` attribute through `gpui_kit::*`.
    use super::{Geo, strip_h};
    use crate::theme::Metrics;

    /// Fixed: two lines and their padding, at every text step.
    #[test]
    fn the_strip_is_two_lines_high_at_every_text_step() {
        for step in crate::theme::TEXT_STEPS {
            let m = Metrics::at(step);
            let g = Geo::of(&m);
            assert_eq!(strip_h(&m), 2. * g.line + 2. * (6. * m.r).round(), "{step}");
            assert!(strip_h(&m) <= 2. * g.head, "{step}: under two headers");
        }
    }
}
