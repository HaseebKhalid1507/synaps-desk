//! Settings' controls (settings-overhaul PLAN v3.2 §1.6.3, §3.3; PR 6):
//! the segmented choice, the wrapping segments an open row offers in place
//! of today's dropdown, the value button that opens a row, and the
//! borderless field. GPUI; [`crate::settings_view`] places them in rows.

use gpui_kit::component::input::{Input, Paste};
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::app::{AppView, mono};
use crate::fonts::TextPx as _;
use crate::settings_editor::Field;
use crate::settings_rows::{RowId, Slot};
use crate::settings_view::{CONTROL, Edit, Pick, SEG_AT, SEG_W, SEG_X};
use crate::theme::Palette;
use crate::views::ViewCx;

impl AppView {
    /// A choice of up to four, as segments on `code` (no outline): the
    /// selected one `raised`, its 2 px `you_bar` springing to a newly
    /// selected segment (`snap`, motion.md §6.8) from the segments' places
    /// last frame. `sending`: a value on its way, shown dim.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn segmented(
        &self,
        id: &'static str,
        what: Pick,
        opts: &[SharedString],
        selected: Option<&str>,
        sending: Option<&str>,
        p: &Palette,
        cx: &ViewCx,
    ) -> AnyElement {
        let current = sending.or(selected);
        let sel = opts.iter().position(|o| current == Some(o.as_ref()));
        let fx = &self.fx;
        // Each in a key space of its own (motion.md §2.2).
        let h = crate::app::tkey(id, 900);
        let (base, bar_x, bar_w, at) = (h, crate::motion::key(SEG_X, h), crate::motion::key(SEG_W, h), crate::motion::key(SEG_AT, h));
        let places = self.seg_places.borrow();
        let origin = places.get(&at).map(|p| p.0);
        let place = |i: usize| places.get(&crate::app::tkey(id, i)).zip(origin).map(|(&(x, w), o)| (x - o, w));
        let moved = sel.and_then(|s| fx.changed(base, s as u64)).is_some_and(|(_, at)| at == fx.now());
        let mut bar = None;
        if let Some((x, w)) = sel.and_then(place) {
            if moved && let (Some(x0), Some(w0)) = (fx.spring_at(bar_x), fx.spring_at(bar_w)) {
                fx.spring_jump(bar_x, x0, x, crate::motion::SNAP_RESPONSE);
                fx.spring_jump(bar_w, w0, w, crate::motion::SNAP_RESPONSE);
            }
            let ((bx, mx), (bw, mw)) =
                (fx.spring_held(bar_x, x, crate::motion::SNAP_RESPONSE), fx.spring_held(bar_w, w, crate::motion::SNAP_RESPONSE));
            if mx || mw {
                bar = Some((bx, bw));
            }
        }
        drop(places);
        let sink = self.seg_places.clone();
        let mut seg =
            h_flex().relative().h(px(28.)).bg(p.code).debug_selector(|| format!("choice {id} = {}", current.unwrap_or("none"))).child({
                let sink = sink.clone();
                canvas(
                    move |b, _, _| {
                        sink.borrow_mut().insert(at, (f32::from(b.origin.x), f32::from(b.size.width)));
                    },
                    |_, _, _, _| {},
                )
                .absolute()
                .inset_0()
            });
        for (i, o) in opts.iter().enumerate() {
            let on = current == Some(o.as_ref());
            let sink = sink.clone();
            let key = crate::app::tkey(id, i);
            // Where it is, for the bar's next move.
            let place = canvas(
                move |b, _, _| {
                    sink.borrow_mut().insert(key, (f32::from(b.origin.x), f32::from(b.size.width)));
                },
                |_, _, _, _| {},
            )
            .absolute()
            .inset_0();
            let color = match (on, sending.is_some()) {
                (true, true) => p.dim,
                (true, false) => p.ink,
                _ => p.dim,
            };
            let v = o.clone();
            seg = seg.child(
                div()
                    .id((id, i))
                    .debug_selector(|| format!("choice {id} {o}"))
                    .relative()
                    .h_full()
                    .px(px(12.))
                    .flex()
                    .items_center()
                    .child(place)
                    // Selected (design.md §5): `raised` and a 2 px you bar on top.
                    .when(on, |d| {
                        d.bg(p.raised).when(bar.is_none(), |d| d.child(div().absolute().top_0().left_0().right_0().h(px(2.)).bg(p.you_bar)))
                    })
                    .cursor_pointer()
                    .when(!on, |d| d.hover(|d| d.bg(p.raised)))
                    // Pressed (fluid.md §3.9): state, in the frame the
                    // pointer goes down.
                    .active(|d| d.bg(p.press_ch))
                    .child(mono(o.clone(), 13., color))
                    .on_click(cx.listener(move |this, _, _, cx| this.settings_pick(what, &v, cx))),
            );
        }
        // Over the segments: their fills (the new one's `raised`, a
        // hover's) never cover it on its way.
        seg.children(bar.map(|(x, w)| div().absolute().top_0().left(px(x)).w(px(w)).h(px(2.)).bg(p.you_bar))).into_any_element()
    }

    /// More than four choices, closed: the value in mono 13 and `▾`, a
    /// button that opens its row (`value-button <id>`; the value at
    /// `choice <id> = <value>`). Glows as its row's value lands.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn value_button(
        &self,
        id: &'static str,
        slot: Slot,
        shown: SharedString,
        k: f32,
        sending: bool,
        p: &Palette,
        cx: &ViewCx,
    ) -> AnyElement {
        let said = shown.clone();
        h_flex()
            .id(("value-button", slot.row.ix as usize + 256 * slot.row.scope as usize))
            // The dropdown's replacement, under its name: it opens the row's
            // wrapping segments.
            .debug_selector(move || format!("dropdown {id}"))
            .h(px(28.))
            .px(px(10.))
            .gap(px(8.))
            .bg(p.code)
            .items_center()
            .cursor_pointer()
            .hover(|d| d.bg(p.raised))
            .child(
                mono(shown, 13., if sending { p.dim } else { crate::motion::mix(p.prose, p.ink, k) })
                    .debug_selector(move || format!("choice {id} = {said}")),
            )
            .child(mono("▾", 12., p.dim))
            .on_click(cx.listener(move |this, _, _, cx| this.settings_open(slot, cx)))
            .into_any_element()
    }

    /// An open row's choices (up to 9), wrapping: the current one `raised`
    /// with its 2 px `you_bar`, each at `option <id> <choice>`. A pick
    /// applies and closes the row, as today's dropdown closed.
    pub(crate) fn wrapping(
        &self,
        id: &'static str,
        what: Pick,
        opts: &[SharedString],
        current: Option<&str>,
        p: &Palette,
        cx: &ViewCx,
    ) -> AnyElement {
        let mut wrap = h_flex().flex_wrap().gap(px(4.)).justify_end().max_w(px(CONTROL + 120.));
        for (i, o) in opts.iter().enumerate() {
            let on = current == Some(o.as_ref());
            let v = o.clone();
            wrap = wrap.child(
                div()
                    .id((id, 100 + i))
                    .debug_selector(|| format!("option {id} {o}"))
                    .relative()
                    .h(px(28.))
                    .px(px(12.))
                    .flex()
                    .items_center()
                    .bg(if on { p.raised } else { p.code })
                    .when(on, |d| d.child(div().absolute().top_0().left_0().right_0().h(px(2.)).bg(p.you_bar)))
                    .cursor_pointer()
                    .when(!on, |d| d.hover(|d| d.bg(p.raised)))
                    .active(|d| d.bg(p.press_ch))
                    .child(mono(o.clone(), 13., if on { p.ink } else { p.prose }))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.settings_close();
                        this.settings_pick(what, &v, cx);
                    })),
            );
        }
        wrap.into_any_element()
    }

    /// The spinner style's choices, its row open: each family's running
    /// form at rest (16 px, a still: the page asks for no frames) and its
    /// name, wrapping as [`Self::wrapping`]'s (`option spinner <name>`).
    pub(crate) fn spinner_options(&self, current: &str, p: &Palette, cx: &ViewCx) -> AnyElement {
        let mut wrap = h_flex().flex_wrap().gap(px(4.)).justify_end().max_w(px(CONTROL + 120.));
        for (i, s) in crate::spinner::SpinnerStyle::ALL.into_iter().enumerate() {
            let on = current == s.key();
            let ground = if on { p.raised } else { p.code };
            wrap = wrap.child(
                div()
                    .id(("spinner", 100 + i))
                    .debug_selector(move || format!("option spinner {}", s.key()))
                    .relative()
                    .h(px(28.))
                    .px(px(10.))
                    .gap(px(8.))
                    .flex()
                    .items_center()
                    .bg(ground)
                    .when(on, |d| d.child(div().absolute().top_0().left_0().right_0().h(px(2.)).bg(p.you_bar)))
                    .cursor_pointer()
                    .when(!on, |d| d.hover(|d| d.bg(p.raised)))
                    .active(|d| d.bg(p.press_ch))
                    .child(crate::spinner::preview_el(s, crate::spinner::LIFE, p.acc, ground))
                    .child(mono(s.key(), 13., if on { p.ink } else { p.prose }))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.settings_close();
                        this.settings_pick(Pick::Spinner, s.key(), cx);
                    })),
            );
        }
        wrap.into_any_element()
    }

    /// A number or text field on `code`, no border: its value; click to
    /// edit (Enter saves, Esc leaves it), a 2 px `focus` underline while
    /// editing. A value longer than the field takes says so and isn't
    /// opened. `row`: whose afterglow it shows; `len`: the value's length
    /// (`value` is the row's, cut at 256 B).
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn field(
        &self,
        e: Edit,
        row: RowId,
        value: SharedString,
        len: usize,
        unit: &'static str,
        sending: bool,
        p: &Palette,
        cx: &ViewCx,
    ) -> AnyElement {
        let editing = self.settings.editing == Some(e);
        let id: SharedString = match e {
            Edit::Config(k) => format!("field-{k}").into(),
            Edit::DaemonLabel => "field-daemon-label".into(),
            Edit::DashUrl => "field-dash-url".into(),
        };
        // Longer than the field takes: its length, and where to edit it.
        let long = !editing && len > crate::settings_editor::VALUE_CAP;
        let value: SharedString = match long {
            true => format!("{} bytes: longer than this app edits; use /settings in the TUI", crate::usage::thousands(len as u64)).into(),
            false => value,
        };
        let body = if editing {
            div()
                .flex_1()
                .min_w_0()
                .font_family(crate::fonts::MONO)
                .text_px(13.)
                .capture_action(cx.listener(|this, _: &Paste, window, cx| this.field_paste(Field::Value, window, cx)))
                .child(Input::new(&self.settings_input).appearance(false))
                .into_any_element()
        } else {
            let k = self.saved_glow(row, &value, sending);
            #[cfg(test)]
            if let Some(log) = self.fx.glow_log.borrow_mut().as_mut() {
                log.push((id.clone(), k));
            }
            let color = if sending { p.dim } else { crate::motion::mix(p.prose, p.ink, k) };
            let said = (id.clone(), value.clone());
            mono(value, 13., color)
                .flex_1()
                .min_w_0()
                .overflow_hidden()
                .text_ellipsis()
                .debug_selector(move || format!("{} = {}", said.0, said.1))
                .into_any_element()
        };
        let boxed = h_flex()
            .debug_selector(|| id.to_string())
            .id(id)
            .relative()
            .w(px(CONTROL))
            .h(px(28.))
            .px(px(10.))
            .gap(px(8.))
            .items_center()
            .bg(p.code)
            .when(editing, |d| d.child(div().absolute().left_0().right_0().bottom_0().h(px(2.)).bg(p.focus)))
            .when(!editing && !long, |d| d.cursor_text())
            .child(body)
            .when(!unit.is_empty(), |d| d.child(mono(unit, 12., p.dim)))
            .on_click(cx.listener(move |this, _, window, cx| {
                if this.settings.editing != Some(e) {
                    this.settings_edit(e, window, cx);
                }
            }));
        // Under the open field: a paste refused, or its history cleared.
        match self.field_note(Field::Value).filter(|_| editing) {
            Some(n) => v_flex()
                .items_end()
                .gap(px(4.))
                .child(h_flex().child(boxed))
                .child(mono(n.clone(), 12., p.dim).debug_selector(move || format!("field-note {n}")))
                .into_any_element(),
            None => boxed.into_any_element(),
        }
    }
}
