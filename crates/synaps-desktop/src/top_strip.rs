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
//!   walk, a card, a prompt) clears it. The first row has head room under
//!   it ([`AppView::head_room`]), so the transcript's start reads clear of
//!   it at the list's top; rows past the first never move for it.
//! - **What.** Two lines, each one line high whatever its content
//!   ([`strip_h`]). Line 1 has the life glyph, the title, the kind and
//!   `rN`, and a status's state word. Line 2 has a status's text, its
//!   detail and its meter, or a note's text. Both ellipsize.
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
//! - **Motion.** Placement, not motion: it asks for no frame. Its values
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

/// The hover actions it offers (module docs).
pub(crate) const STRIP_ACTS: [(Hover, &str); 2] = [(Hover::Pin, "unpin"), (Hover::Dismiss, "×")];

impl AppView {
    /// The block on top of board `d` if it draws as store `live`'s strip:
    /// it isn't unpinned on this desk (`p`), nor dismissed (then it draws
    /// at its anchor, its tombstone).
    pub(crate) fn strip_of<'a>(&self, live: LiveId, d: &'a Drawn) -> Option<&'a Shown> {
        let s = d.top.as_ref()?;
        let conv = self.conversation(live);
        let pinned = matches!(self.block_desires().placed(&conv, &s.block), cards_spec::board::Place::Top(_));
        (pinned && self.look_in(live, d, s) == crate::rail_wishes::Look::Full).then_some(s)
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
        let s = self.strip_shown()?;
        let (p, m, lay) = (theme::palette(cx), theme::metrics(cx), self.panes.cur.layout);
        let g = Geo::of(&m);
        let h = strip_h(&m);
        let (id, tag) = (row_id(&s.block.id), s.block.tag);
        let pane = self.panes.cur.id;
        let streaming = self.model.lives[self.panes.cur.live].shown().busy();
        let b0 = &s.block;
        let (life, word) = life_of(&b0.body, streaming);
        // The row's glow keys: unpinned, it glows on as its row.
        let glow = |field: u64, v: u64, c: Hsla| self.fx.glow(motion::key(GLOW_KEYS, id ^ field.rotate_left(13)), v, c);
        let title_c = glow(1, bound_value(&s, |_| s.bound.as_ref().map(|b| b.title.clone())), p.prose_t);
        let word_c = glow(2, bound_value(&s, |b| life_of(b, true).1), word_color(life, &p));
        let fit = crate::blocks::Fit::of(lay.column);
        let rev = if b0.pending { "pending".to_string() } else { format!("{} · r{}", b0.body.kind().as_str(), b0.rev) };
        let line = |d: Div| d.h(px(g.line)).w_full().gap(px(g.gap)).items_center().whitespace_nowrap().overflow_hidden();
        let cut = |d: Div| d.min_w_0().flex_shrink(1.).overflow_hidden().text_ellipsis();
        // Its hover actions, over line 1's end; the lease's note there
        // instead while it says something (as a header's).
        let says = self.block_says(id, &g, p.card_d, &p, &m);
        let hovered = self.panes.cur.lease.head.filter(|h| h.0 == id).map(|h| h.1);
        let acts = hovered.filter(|_| says.is_none() && self.block_desires().wired()).map(|since| {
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
            .child(div().flex_none().child(glyph::indicator(
                &self.fx,
                life,
                p.card_d,
                &p,
                self.fx.col(pane).change(motion::Tag::Outcome, id, life.code(), None),
                None,
            )))
            .child(
                cut(div())
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(title_c)
                    .debug_selector(move || format!("top-strip-title {id}"))
                    .child(title_of(&s)),
            )
            .child(div().flex_1().min_w(px(8.)))
            .when(fit.rev, |d| {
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
            .when_some(word.filter(|_| fit.word), |d, w| d.child(div().flex_none().text_px(m.meta).text_color(word_c).child(w)))
            .children(says)
            .children(acts);
        let second = match &b0.body {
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
