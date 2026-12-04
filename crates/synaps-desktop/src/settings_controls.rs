//! Settings' controls (settings-overhaul PLAN v3.2 §1.6.3, §3.3; PR 6):
//! the segmented choice, the wrapping segments an open row offers in place
//! of today's dropdown, the value button that opens a row, and the
//! borderless field. GPUI; [`crate::settings_view`] places them in rows.
//! Each is drawn on [`ground`] in the theme's control roles (`ctl_*`).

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

/// Where the pointer is on a control.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Under {
    Rest,
    Hover,
    Press,
}

impl Under {
    #[cfg(test)]
    pub(crate) const ALL: [Under; 3] = [Under::Rest, Under::Hover, Under::Press];
}

/// A control's ground: `raised` selected (`on`) or hovered, `press_ch`
/// pressed, else `well`: `code`, or `tool_out` where the ink does not
/// read on `code` (paper's dark island, where these were its prose on
/// near-black, Shady #121 P2). What is drawn on them (`ink` selected,
/// `ctl_fg`, `ctl_dim`, the accent's `ctl_mark`) reads on all three.
pub(crate) fn ground(p: &Palette, on: bool, u: Under) -> Hsla {
    match (on, u) {
        (_, Under::Press) => p.press_ch,
        (true, _) | (false, Under::Hover) => p.raised,
        (false, Under::Rest) => p.well,
    }
}

/// `c` as `#rrggbb`: a label's selector says what it is drawn in (the
/// tests read it there).
pub(crate) fn hex(c: Hsla) -> String {
    let c = Rgba::from(c);
    let b = |v: f32| (v * 255.).round() as u32;
    crate::theme::to_hex((b(c.r) << 16) | (b(c.g) << 8) | b(c.b))
}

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
        // In its column, or its row's body under 640: a segment that
        // doesn't fit is cut, its label with `…`.
        let mut seg = h_flex()
            .relative()
            .max_w_full()
            .h(px(28.))
            .bg(ground(p, false, Under::Rest))
            .debug_selector(|| format!("choice {id} = {}", current.unwrap_or("none")))
            .child({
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
                (true, true) => p.ctl_dim,
                (true, false) => p.ink,
                _ => p.ctl_dim,
            };
            let v = o.clone();
            seg = seg.child(
                div()
                    .id((id, i))
                    .debug_selector(|| format!("choice {id} {o}"))
                    .relative()
                    .min_w_0()
                    .h_full()
                    .px(px(12.))
                    .flex()
                    .items_center()
                    .child(place)
                    // Selected (design.md §5): `raised` and a 2 px you bar on top.
                    .when(on, |d| {
                        d.bg(ground(p, true, Under::Rest))
                            .when(bar.is_none(), |d| d.child(div().absolute().top_0().left_0().right_0().h(px(2.)).bg(p.you_bar)))
                    })
                    .cursor_pointer()
                    .when(!on, |d| d.hover(|d| d.bg(ground(p, false, Under::Hover))))
                    // Pressed (fluid.md §3.9): state, in the frame the
                    // pointer goes down.
                    .active(|d| d.bg(ground(p, on, Under::Press)))
                    .child(
                        mono(o.clone(), 13., color)
                            .min_w_0()
                            .overflow_hidden()
                            .text_ellipsis()
                            .debug_selector(|| format!("label {id} {o} {}", hex(color))),
                    )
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
        let fg = if sending { p.ctl_dim } else { crate::motion::mix(p.ctl_fg, p.ink, k) };
        h_flex()
            .id(("value-button", slot.row.ix as usize + 256 * slot.row.scope as usize))
            // The dropdown's replacement, under its name: it opens the row's
            // wrapping segments.
            .debug_selector(move || format!("dropdown {id}"))
            .max_w_full()
            .h(px(28.))
            .px(px(10.))
            .gap(px(8.))
            .bg(ground(p, false, Under::Rest))
            .items_center()
            .cursor_pointer()
            .hover(|d| d.bg(ground(p, false, Under::Hover)))
            .child(mono(shown, 13., fg).min_w_0().overflow_hidden().text_ellipsis().debug_selector(move || format!("choice {id} = {said}")))
            .child(mono("▾", 12., p.ctl_dim).flex_none().debug_selector(move || format!("fg {id} {} {}", hex(fg), hex(p.ctl_dim))))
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
        let mut wrap = h_flex().flex_wrap().gap(px(4.)).justify_end().max_w(px(CONTROL + 120.)).min_w_0();
        for (i, o) in opts.iter().enumerate() {
            let on = current == Some(o.as_ref());
            let v = o.clone();
            let fg = if on { p.ink } else { p.ctl_fg };
            wrap = wrap.child(
                div()
                    .id((id, 100 + i))
                    .debug_selector(|| format!("option {id} {o}"))
                    .relative()
                    .h(px(28.))
                    .px(px(12.))
                    .flex()
                    .items_center()
                    .bg(ground(p, on, Under::Rest))
                    .when(on, |d| d.child(div().absolute().top_0().left_0().right_0().h(px(2.)).bg(p.you_bar)))
                    .cursor_pointer()
                    .when(!on, |d| d.hover(|d| d.bg(ground(p, false, Under::Hover))))
                    .active(|d| d.bg(ground(p, on, Under::Press)))
                    .child(mono(o.clone(), 13., fg).debug_selector(|| format!("label {id} {o} {}", hex(fg))))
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
    /// A preview's faint strokes are mixed on the ground it is painted on,
    /// read at paint from the choice's text colour, which each state sets
    /// to its fill (the style that paints the fill says it, hovered and
    /// pressed too: no frame of its own).
    pub(crate) fn spinner_options(&self, current: &str, p: &Palette, cx: &ViewCx) -> AnyElement {
        let mut wrap = h_flex().flex_wrap().gap(px(4.)).justify_end().max_w(px(CONTROL + 120.));
        for (i, s) in crate::spinner::SpinnerStyle::ALL.into_iter().enumerate() {
            let on = current == s.key();
            let fg = if on { p.ink } else { p.ctl_fg };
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
                    .bg(ground(p, on, Under::Rest))
                    .text_color(ground(p, on, Under::Rest))
                    .when(on, |d| d.child(div().absolute().top_0().left_0().right_0().h(px(2.)).bg(p.you_bar)))
                    .cursor_pointer()
                    .when(!on, |d| d.hover(|d| d.bg(ground(p, false, Under::Hover)).text_color(ground(p, false, Under::Hover))))
                    .active(|d| d.bg(ground(p, on, Under::Press)).text_color(ground(p, on, Under::Press)))
                    .child(crate::spinner::preview_el(s, crate::spinner::LIFE, p.ctl_mark))
                    .child(mono(s.key(), 13., fg).debug_selector(move || format!("label spinner {} {}", s.key(), hex(fg))))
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
            Edit::Accent => "field-accent".into(),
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
            let color = if sending { p.ctl_dim } else { crate::motion::mix(p.ctl_fg, p.ink, k) };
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
            .max_w_full()
            .h(px(28.))
            .px(px(10.))
            .gap(px(8.))
            .items_center()
            .bg(ground(p, false, Under::Rest))
            .when(editing, |d| d.child(div().absolute().left_0().right_0().bottom_0().h(px(2.)).bg(p.focus)))
            // Where it is laid out, for Exact colour…'s reveal.
            .when(editing, |d| {
                let app = cx.weak();
                d.child(
                    canvas(
                        move |b, _, cx| {
                            if let Some(app) = app.upgrade()
                                && let Some(v) = app.read(cx).settings.view.borrow().as_ref()
                            {
                                v.field_at.set(Some(b));
                            }
                        },
                        |_, _, _, _| {},
                    )
                    .absolute()
                    .inset_0(),
                )
            })
            .when(!editing && !long, |d| d.cursor_text())
            .child(body)
            .when(!unit.is_empty(), |d| d.child(mono(unit, 12., p.ctl_dim)))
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

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::spinner::{Ink, LIFE, Prim, Recorder, SpinnerStyle, near};
    use crate::theme::{MARK, PRESETS, TEXT, contrast, resolve};
    use std::prelude::v1::test;

    fn rgb(c: Hsla) -> u32 {
        let c = Rgba::from(c);
        let b = |v: f32| (v * 255.).round() as u32;
        (b(c.r) << 16) | (b(c.g) << 8) | b(c.b)
    }

    /// No accent, the presets, and a few at the edges: black, white, a
    /// mid grey, a dark blue.
    pub(crate) fn accents() -> Vec<Option<u32>> {
        std::iter::once(None).chain(PRESETS.iter().map(|p| Some(p.1))).chain([0x000000, 0xffffff, 0x777777, 0x1a2a6c].map(Some)).collect()
    }

    /// `c` painted on `g` at its own alpha: what shows there.
    pub(crate) fn shows(c: Hsla, g: Hsla) -> Hsla {
        crate::motion::mix(g, Hsla { a: 1., ..c }, c.a)
    }

    /// A spinner style's preview on `g` as Settings paints it
    /// ([`crate::spinner::preview_pose`]): its strokes in its mark's
    /// colour, each as it shows on `g` (its own alpha over the ground, not
    /// the mark it is a share of: Shady #128 P2), and every colour it
    /// draws (not its glow).
    pub(crate) fn preview(s: SpinnerStyle, mark: Hsla, g: Hsla) -> (Vec<Hsla>, Vec<Hsla>) {
        let mut rec = Recorder::new(1.);
        crate::spinner::preview_pose(s, &mut rec, LIFE, Ink { mark, ground: g });
        let all: Vec<Hsla> = rec.prims.iter().filter(|x| matches!(x, Prim::Quad(..) | Prim::Sprite(..))).map(Prim::color).collect();
        let strokes = all.iter().filter(|c| near(Hsla { a: mark.a, ..**c }, mark)).map(|c| shows(*c, g)).collect();
        (strokes, all)
    }

    /// The stroke of `strokes` that reads best on `g` (none: `g`).
    pub(crate) fn brightest(strokes: &[Hsla], g: Hsla) -> Hsla {
        let r = |c: &Hsla| contrast(rgb(*c), rgb(g));
        strokes.iter().copied().max_by(|a, b| r(a).total_cmp(&r(b))).unwrap_or(g)
    }

    /// A theme file (`parse_theme_file`, over the default) whose prose
    /// reads on its canvas but not on its code, nor its muted text: what
    /// tells a control's own roles from the canvas's (in every built-in
    /// theme the prose reads on the controls' grounds already, and
    /// `ctl_fg` is the prose).
    pub(crate) fn user_theme() -> crate::palettes::Raw {
        crate::theme::parse_theme_file("message_bg = #0b0d14\ncode_bg = #3a3f4b\nclaude_text = #7d8290\nmuted = #6a7080\n")
    }

    /// What of Settings' controls does not read in `name` with `accent`
    /// ([`the_settings_controls_read_in_every_theme`]).
    fn unreadable(name: &str, raw: &crate::palettes::Raw, accent: Option<u32>, bad: &mut Vec<String>) {
        let p = Palette::of(&resolve(raw, accent).0);
        let texts = [
            ("ink", p.ink),
            ("ctl_fg", p.ctl_fg),
            ("ctl_dim", p.ctl_dim),
            ("glow 1/4", crate::motion::mix(p.ctl_fg, p.ink, 0.25)),
            ("glow 1/2", crate::motion::mix(p.ctl_fg, p.ink, 0.5)),
            ("glow 3/4", crate::motion::mix(p.ctl_fg, p.ink, 0.75)),
        ];
        for on in [false, true] {
            for u in Under::ALL {
                let g = ground(&p, on, u);
                let mut check = |what: String, c: Hsla, floor: f64| {
                    let r = contrast(rgb(c), rgb(g));
                    if r < floor {
                        bad.push(format!("{name} {accent:06x?} on {on} {u:?}: {what} {r:.2}:1 on {}", hex(g)));
                    }
                };
                for (what, c) in texts {
                    check(what.into(), c, TEXT);
                }
                if on {
                    check("you_bar".into(), p.you_bar, MARK);
                }
                // Each style's structural stroke, as it shows: its
                // brightest (Lock's and Trace's drawn whole, Phosphor's
                // head cell) at MARK. Its faint cells, tails and glow are
                // not held to it.
                for s in SpinnerStyle::ALL {
                    let (strokes, _) = preview(s, p.ctl_mark, g);
                    check(format!("{s:?}'s brightest stroke, as painted"), brightest(&strokes, g), MARK);
                }
            }
        }
    }

    /// Settings' controls read on each ground they are drawn on (Shady
    /// #121 P2: paper's choices were its prose on its dark code island,
    /// 1.18:1), in every built-in theme with every preset accent and a few
    /// at the edges: a label (the selected one's ink, the others',
    /// a value's afterglow on its way to the ink, the dim one) at
    /// `TEXT`, the selected one's bar and each spinner style's preview
    /// (its brightest stroke in the accent's mark, as it shows on the
    /// ground: Shady #128 P2) at `MARK`; at rest, hovered and pressed,
    /// selected or not.
    #[test]
    fn the_settings_controls_read_in_every_theme() {
        let mut bad = Vec::new();
        for (name, raw) in crate::palettes::THEMES.iter() {
            for accent in accents() {
                unreadable(name, raw, accent, &mut bad);
            }
        }
        assert!(bad.is_empty(), "{} unreadable:\n{}", bad.len(), bad.iter().take(40).cloned().collect::<Vec<_>>().join("\n"));
    }

    /// Shady #128 P2's example: the default theme with ARASAKA's red,
    /// Phosphor's choice at rest on `#171920`. The mock's running still
    /// lights its brightest cell at 0.71, which shows there as `#ab152b`,
    /// 2.40:1; the opaque red it is a share of reads 3.82:1, but is not
    /// painted. Read off the quads Settings paints, each at its own alpha
    /// over the fill, worked out here (not through [`preview`]).
    #[test]
    fn phosphors_preview_reads_as_painted() {
        let raw = crate::theme::builtin("default").expect("a built-in").1;
        let p = Palette::of(&resolve(&raw, Some(0xe8132f)).0);
        let g = ground(&p, false, Under::Rest);
        assert_eq!((hex(g), hex(p.ctl_mark)), ("#171920".to_string(), "#e8132f".to_string()), "the example's ground and mark");
        let mut rec = Recorder::new(1.);
        crate::spinner::preview_pose(SpinnerStyle::Phosphor, &mut rec, LIFE, Ink { mark: p.ctl_mark, ground: g });
        let (m, f) = (Rgba::from(p.ctl_mark), Rgba::from(g));
        let cells: Vec<(f32, String, f64)> = rec
            .prims
            .iter()
            .filter_map(|x| match x {
                Prim::Quad(.., c) => Some(Rgba::from(*c)),
                _ => None,
            })
            .filter(|c| (c.r - m.r).abs() < 0.01 && (c.g - m.g).abs() < 0.01 && (c.b - m.b).abs() < 0.01)
            .map(|c| {
                let o = |v: f32, u: f32| ((u + (v - u) * c.a) * 255.).round() as u32;
                let shown = (o(c.r, f.r) << 16) | (o(c.g, f.g) << 8) | o(c.b, f.b);
                (c.a, crate::theme::to_hex(shown), contrast(shown, rgb(g)))
            })
            .collect();
        assert_eq!(cells.len(), 9, "its nine cells: {cells:?}");
        let best = cells.iter().map(|c| c.2).fold(0., f64::max);
        assert!(
            best >= MARK,
            "Phosphor's preview on #171920: its brightest cell shows {best:.2}:1, under {MARK}; as painted (alpha, shows, ratio): {cells:?}"
        );
    }

    /// And in a theme of the user's: one whose prose and muted text read
    /// on its canvas, not on its code ([`user_theme`]). Round 2's
    /// mutations: the controls' labels in `prose`, or `ctl_fg` floored on
    /// the canvas alone, passed every built-in theme.
    #[test]
    fn a_user_themes_controls_read_too() {
        let raw = user_theme();
        let r = resolve(&raw, None).0;
        assert!(contrast(r.prose, r.code) < TEXT && contrast(r.prose, r.canvas) >= TEXT, "its prose reads on its canvas, not on its code");
        assert_eq!(r.well, r.code, "its ink reads on its code: the controls are on it");
        let mut bad = Vec::new();
        for accent in accents() {
            unreadable("a theme file", &raw, accent, &mut bad);
        }
        assert!(bad.is_empty(), "{} unreadable:\n{}", bad.len(), bad.iter().take(40).cloned().collect::<Vec<_>>().join("\n"));
    }
}
