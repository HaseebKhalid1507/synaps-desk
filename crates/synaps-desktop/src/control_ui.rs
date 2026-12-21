//! App control's chrome (D2a-2): the chip (§4.5), the Off/Any row with
//! its disclosure (§4.2), and STOP's key.
//!
//! - **The chip** sits in the top bar's reserved slot, after the brand,
//!   whenever this window has Any: `◇ ANY CALLER · STOP`, a narrow
//!   window's `■ STOP`. It never goes while Any is on. Its colours are the
//!   theme's, floored for contrast in every theme: ANY CALLER in
//!   `warn_ch` on `raised`, STOP the filled warning button (`warn_fill`,
//!   its label `chrome`). Square, no outline. A call lights it: the
//!   diamond fills while the call runs and for 20 s after, and the label
//!   brightens toward the ink and settles back (the motion system's
//!   decay: Reduced ends it at once, Off never animates; the diamond
//!   still says it). A read adds a dot for 10 s. The label and STOP never
//!   change, and nothing in the chip moves.
//! - **The row** is the palette's: Ctrl+K, Agent control…, opens Off and
//!   Any in place, under the whole truth of what Any allows (Shady's
//!   words), the host the proven daemon's. Picking Any is the only way
//!   on; it is never saved.
//! - **STOP**: the chip's STOP, Ctrl+Alt+Q (Cmd+Alt+Q), caught at the
//!   window's root before any focused element, and the palette's row.

use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::app::{AppView, display, mono};
use crate::buttons::Platform;
use crate::control_lane::{LIT, w1};
use crate::fit::{CHIP_DOT, CHIP_GAP, CHIP_MARK, CHIP_PAD, CHIP_SQUARE};
use crate::fonts::TextPx as _;
use crate::fonts::{label, size};
use crate::palette::{Act, Entry, Group};
use crate::theme::Palette;

/// The chip's height in the top bar.
pub(crate) const CHIP_H: f32 = 24.;

/// STOP's key (§4.5): Ctrl+Alt+Q, Cmd+Alt+Q on macOS.
pub(crate) fn stop_key(mac: bool) -> &'static str {
    if mac { "cmd-alt-q" } else { "ctrl-alt-q" }
}

/// STOP's key as the palette shows it.
pub(crate) fn stop_label(mac: bool) -> &'static str {
    if mac { "⌘⌥Q" } else { "Ctrl+Alt+Q" }
}

/// The row's words (§4.2), Shady's, for the daemon's host `host`: the
/// heading, then the whole truth.
pub(crate) fn disclosure(host: &str) -> (String, String) {
    (
        format!("Allow any caller on {host} to control this window."),
        format!(
            "Any agent, worker or program using your {host} account, including other chats and callers through its \
             forwards, can rearrange the unfocused parts of this window and read its layout, chat and tab names, and \
             control activity. This is not limited to this chat. Drafts and secret inputs are never exposed. Callers \
             can't type, send, answer prompts, halt chats or move your focus. Changes they make are kept like your own. \
             This lasts until you press STOP, switch it off, or close this window. It is not remembered."
        ),
    )
}

/// What STOP stops (§4.2: the row says so).
pub(crate) fn stop_scope() -> String {
    format!("STOP ({}) stops this window, not other desks.", stop_label(cfg!(target_os = "macos")))
}

/// The lane's note's words (6b-3), on `platform`: `asks`, X11's probe may
/// still say the buttons.
pub(crate) fn note_words(platform: Platform, asks: bool) -> &'static str {
    match platform {
        // Shady's words (plan-6b3 review): moves say nothing there, a
        // leave says all.
        Platform::Wayland => "Waiting for pointer state — release buttons, then move the pointer out of this window and back.",
        Platform::X11 if asks => "Waiting for pointer state — release buttons and hold the pointer still a moment.",
        Platform::X11 => "Waiting for pointer state — this window can't read the pointer's buttons. STOP ends control.",
        Platform::Mac | Platform::Synthetic => "Waiting for pointer state — release buttons, then move the pointer.",
    }
}

/// How far a lit label goes toward the ink, at its peak.
const LIT_INK: f32 = 0.5;

/// ANY CALLER's colour, `k` (1: just lit, 0: at rest) of the way lit.
pub(crate) fn lit_ink(p: &Palette, k: f32) -> Hsla {
    crate::motion::mix(p.warn_ch, p.ink, LIT_INK * k)
}

/// The lane's words in the row: the warning's colour when there's none.
fn lane_ink(p: &Palette, words: &str) -> Hsla {
    if words.starts_with("no control lane") { p.warn_k } else { p.dim_k }
}

/// The diamond's corners in its box at `o`: top, right, bottom, left,
/// 1 px in from each side.
fn diamond_points(o: Point<Pixels>) -> [Point<Pixels>; 4] {
    let (s, m) = (CHIP_MARK, CHIP_MARK / 2.);
    [(m, 1.), (s - 1., m), (m, s - 1.), (1., m)].map(|(x, y)| point(o.x + px(x), o.y + px(y)))
}

/// The chip's diamond: its outline at rest, filled while lit (the glyph
/// family's 10 px box, 1.5 px stroke).
fn diamond(color: Hsla, filled: bool) -> impl IntoElement {
    canvas(
        |_, _, _| {},
        move |b, _, window, _| {
            let [top, right, bottom, left] = diamond_points(b.origin);
            let mut path = if filled { PathBuilder::fill() } else { PathBuilder::stroke(px(1.5)) };
            path.move_to(top);
            path.line_to(right);
            path.line_to(bottom);
            path.line_to(left);
            path.close();
            if let Ok(path) = path.build() {
                window.paint_path(path, color);
            }
        },
    )
    .flex_none()
    .size(px(CHIP_MARK))
}

impl AppView {
    /// The chip (§4.5), while this window has Any; `short`: `■ STOP`.
    pub(crate) fn render_chip(&self, p: &Palette, short: bool, cx: &Context<Self>) -> Option<Div> {
        let c = self.ctl.as_ref().filter(|c| c.desk.grant(w1()).is_some())?;
        let now = cx.background_executor().now();
        let (lit, dot) = (c.lit_at(now), c.dot_at(now));
        let host = c.host.clone();
        let stop = h_flex()
            .id("control-stop")
            .debug_selector(|| "control-stop".into())
            .h_full()
            .flex_none()
            .px(px(CHIP_PAD))
            .gap(px(CHIP_GAP))
            .items_center()
            .cursor_pointer()
            .bg(p.warn_fill)
            .hover(|d| d.bg(p.warn_hi))
            .active(|d| d.bg(p.warn_press))
            .when(short, |d| d.child(div().flex_none().size(px(CHIP_SQUARE)).bg(p.chrome)))
            .child(display(label::STOP, size::D_S, p.chrome))
            .tooltip(|window, cx| crate::overlay::tip_key("Stop agent control of this window", &crate::app::ControlStop, window, cx))
            .on_click(cx.listener(|this, _, _, cx| {
                cx.stop_propagation();
                this.control_stop(cx);
            }));
        let chip = h_flex().id("control-chip-box").h(px(CHIP_H)).flex_none().items_center().debug_selector(|| "control-chip".into());
        if short {
            return Some(div().flex_none().child(chip.child(stop)));
        }
        let ink = self.chip_ink(p);
        let tip: SharedString = format!("Any caller on {host} can control this window. Click for agent control; STOP ends it.").into();
        let any = h_flex()
            .id("control-any")
            .debug_selector(|| "control-any".into())
            .h_full()
            .flex_none()
            .px(px(CHIP_PAD))
            .gap(px(CHIP_GAP))
            .items_center()
            .cursor_pointer()
            .bg(p.raised)
            .child(div().flex_none().when(lit, |d| d.debug_selector(|| "control-lit".into())).child(diamond(p.warn_mark_ch, lit)))
            .child(display(label::ANY_CALLER, size::D_S, ink))
            // The read's dot: its room is always kept.
            .child(div().flex_none().size(px(CHIP_DOT)).when(dot, |d| d.bg(p.warn_mark_ch).debug_selector(|| "control-dot".into())))
            .child(mono("·", size::META, p.dim_ch))
            .tooltip(move |window, cx| crate::overlay::tip(tip.clone(), window, cx))
            .on_click(cx.listener(|this, _, window, cx| {
                cx.stop_propagation();
                this.open_control_door(window, cx);
            }));
        Some(div().flex_none().child(chip.child(any).child(stop)))
    }

    /// The lane's note (6b-3), while a call is held for the pointer's
    /// buttons not known alone ([`crate::control_lane::Ctl::note`]): what it
    /// waits for and what the user can do, the platform's way
    /// ([`note_words`]). The window's own: the wire says `busy: gesture`, as
    /// for a press. Under the top bar, over the panes; STOP stays in reach.
    pub(crate) fn control_note(&self, p: &Palette) -> Option<AnyElement> {
        self.ctl.as_ref().filter(|c| c.note)?;
        let w = &self.lane.watch;
        let words = note_words(w.platform, self.lane.may_ask());
        let top = crate::chrome::top_h(self.top_short) + 6.;
        Some(
            div()
                .absolute()
                .left(px(CHIP_PAD))
                .top(px(top))
                .px(px(6.))
                .py(px(2.))
                .bg(p.raised)
                .border_1()
                .border_color(p.warn_mark_ch)
                .text_color(p.ink)
                .text_px(12.)
                .debug_selector(|| "control-note".into())
                .child(words)
                .into_any_element(),
        )
    }

    /// ANY CALLER's colour now: toward the ink while a call is lit, settling
    /// back over the motion system's decay once [`LIT`] has passed (Full:
    /// eased over [`crate::motion::GLOW`]; Reduced: at once; Off: never
    /// brightened, the diamond alone says it).
    pub(crate) fn chip_ink(&self, p: &Palette) -> Hsla {
        lit_ink(p, self.fx.decay(self.ctl.as_ref().and_then(|c| c.lit), LIT, crate::motion::GLOW))
    }

    /// The chip's or a key's way to the row: Ctrl+K, Agent control….
    pub(crate) fn open_control_door(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.open_palette(crate::palette::Mode::Commands, window, cx);
        self.control_door(window, cx);
    }

    /// The row (§4.2), in the palette in place of its commands: Off and
    /// Any, the current one selected, the disclosure above them.
    pub(crate) fn control_door(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let host = self.control_host();
        let on = self.control_on();
        let mut off = Entry::new(Group::Control, Act::Control(false), "Off");
        off.meta = "nobody can control this window".into();
        let mut any = Entry::new(Group::Control, Act::Control(true), format!("Any caller on {host}"));
        any.meta = "until STOP, Off or this window closes · not remembered".into();
        any.rank = 1;
        any.off = if on { None } else { self.control_off_why().map(SharedString::from) };
        let mark = |e: &mut Entry| e.meta = format!("{} · current", e.meta).into();
        if on {
            mark(&mut any)
        } else {
            mark(&mut off)
        }
        if let Some(pal) = self.palette.as_mut() {
            pal.open_sub(vec![off, any], &Act::Control(on));
        }
        self.palette_input.update(cx, |s, cx| s.set_value("", window, cx));
        cx.notify();
    }

    /// The daemon's host as the row names it.
    pub(crate) fn control_host(&self) -> SharedString {
        self.ctl.as_ref().map_or_else(crate::control_lane::daemon_host, |c| c.host.clone())
    }

    /// A pick in the row: Any on, or Off.
    pub(crate) fn control_pick(&mut self, any: bool, window: &mut Window, cx: &mut Context<Self>) {
        if any == self.control_on() {
            return;
        }
        if any {
            if let Err(why) = self.control_any(window, cx) {
                self.panes.cur.watch_note = Some(why.into());
            }
        } else {
            self.control_off(cx);
        }
        cx.notify();
    }

    /// The row's disclosure, while the palette shows it: what Any allows,
    /// what STOP stops, where the lane is, and (on) the last calls.
    pub(crate) fn render_control_disclosure(&self, p: &Palette) -> Option<Div> {
        let pal = self.palette.as_ref()?;
        if !pal.sub.as_ref().is_some_and(|rows| rows.iter().any(|e| e.group == Group::Control)) {
            return None;
        }
        let host = self.control_host();
        let (head, body) = disclosure(&host);
        let words = self.ctl.as_ref().map(|c| c.words()).filter(|w| !w.is_empty());
        let recent: Vec<SharedString> = self.ctl.as_ref().map_or_else(Vec::new, |c| {
            let log = c.desk.audit().log(w1(), 4, None);
            log["entries"]
                .as_array()
                .map(|a| {
                    a.iter()
                        .map(|l| {
                            let pid = l["caller"].as_str().and_then(|c| c.rsplit_once("pid ")).map(|(_, p)| format!(" · pid {p}"));
                            format!(
                                "{}  {}{}",
                                l["cmd"].as_str().unwrap_or("?"),
                                l["outcome"].as_str().unwrap_or("?"),
                                pid.unwrap_or_default()
                            )
                            .into()
                        })
                        .collect()
                })
                .unwrap_or_default()
        });
        Some(
            v_flex()
                .debug_selector(|| "control-disclosure".into())
                .mx(px(16.))
                .mb(px(12.))
                .gap(px(6.))
                .child(div().font_family(crate::fonts::SANS).text_px(13.).font_weight(FontWeight::SEMIBOLD).text_color(p.ink).child(head))
                .child(div().font_family(crate::fonts::SANS).text_px(12.5).line_height(px(18.)).text_color(p.prose_k).child(body))
                .child(div().font_family(crate::fonts::SANS).text_px(12.5).line_height(px(18.)).text_color(p.prose_k).child(stop_scope()))
                .when_some(words, |d, w| {
                    d.child(div().debug_selector(|| "control-lane-words".into()).child(mono(w.clone(), size::META, lane_ink(p, &w))))
                })
                .when(!recent.is_empty(), |d| {
                    d.child(
                        v_flex()
                            .debug_selector(|| "control-recent".into())
                            .pt(px(4.))
                            .child(mono("recent calls · caller not authenticated", size::META, p.dim_k))
                            .children(recent.into_iter().map(|r| mono(r, size::META, p.prose_k))),
                    )
                }),
        )
    }
}

#[cfg(test)]
mod tests {
    use gpui_kit::{Hsla, point, px};

    use crate::theme::{MARK, Palette, TEXT, luminance_hsla, resolve};

    fn con(a: Hsla, b: Hsla) -> f64 {
        let (x, y) = (f64::from(luminance_hsla(a)), f64::from(luminance_hsla(b)));
        (x.max(y) + 0.05) / (x.min(y) + 0.05)
    }

    /// STOP's key in the palette's words; the diamond's corners; the
    /// label's lit colour from rest to its peak; the lane's words warn
    /// only when there's no lane.
    #[test]
    fn the_chips_parts() {
        assert_eq!((super::stop_label(false), super::stop_label(true)), ("Ctrl+Alt+Q", "⌘⌥Q"));
        assert_eq!((super::stop_key(false), super::stop_key(true)), ("ctrl-alt-q", "cmd-alt-q"));
        let o = point(px(100.), px(200.));
        assert_eq!(
            super::diamond_points(o),
            [point(px(105.), px(201.)), point(px(109.), px(205.)), point(px(105.), px(209.)), point(px(101.), px(205.))]
        );
        let (name, raw) = crate::palettes::THEMES[0];
        let p = Palette::of(&resolve(&raw, None).0);
        assert_eq!(super::lit_ink(&p, 0.), crate::motion::mix(p.warn_ch, p.ink, 0.), "{name}");
        assert_eq!(super::lit_ink(&p, 1.), crate::motion::mix(p.warn_ch, p.ink, 0.5));
        assert_eq!(super::lit_ink(&p, 0.5), crate::motion::mix(p.warn_ch, p.ink, 0.25));
        assert_eq!(super::lane_ink(&p, "no control lane on bella"), p.warn_k);
        assert_eq!(super::lane_ink(&p, "connected to the control lane on bella"), p.dim_k);
    }

    /// The chip reads in every theme and with any accent: its words at
    /// text contrast on what they sit on (ANY CALLER at rest and at its lit
    /// peak, STOP at rest, hovered and pressed), its marks at mark
    /// contrast, and STOP's block stands off the top bar. Square and
    /// unoutlined, its colours are the theme's alone.
    #[test]
    fn the_chip_reads_in_every_theme() {
        let mut worst = (f64::MAX, f64::MAX, f64::MAX, "");
        for (name, raw) in crate::palettes::THEMES {
            for accent in [None, Some(0xe8132f), Some(0xf4b400), Some(0x2d7bff), Some(0x35f2ff)] {
                let p = Palette::of(&resolve(&raw, accent).0);
                let lit = crate::motion::mix(p.warn_ch, p.ink, 0.5);
                for (what, fg, bg, floor) in [
                    ("ANY CALLER", p.warn_ch, p.raised, TEXT),
                    ("ANY CALLER, lit", lit, p.raised, TEXT),
                    ("the separator", p.dim_ch, p.raised, TEXT),
                    ("STOP", p.chrome, p.warn_fill, TEXT),
                    ("STOP, hovered", p.chrome, p.warn_hi, TEXT),
                    ("STOP, pressed", p.chrome, p.warn_press, TEXT),
                    ("the diamond and the dot", p.warn_mark_ch, p.raised, MARK),
                ] {
                    let c = con(fg, bg);
                    assert!(c >= floor - 0.01, "{name} {accent:?}: {what} at {c:.2}");
                }
                let (lit_c, stop_c, any_c) = (con(lit, p.raised), con(p.warn_fill, p.chrome), con(p.warn_ch, p.raised));
                assert!(stop_c >= MARK - 0.01, "{name} {accent:?}: STOP's block off the bar at {stop_c:.2}");
                if lit_c < worst.0 {
                    worst = (lit_c, stop_c.min(worst.1), any_c.min(worst.2), name);
                }
                worst.1 = worst.1.min(stop_c);
                worst.2 = worst.2.min(any_c);
            }
        }
        eprintln!("chip contrast, worst: lit {:.2} ({}), STOP's block {:.2}, ANY CALLER {:.2}", worst.0, worst.3, worst.1, worst.2);
    }
}
