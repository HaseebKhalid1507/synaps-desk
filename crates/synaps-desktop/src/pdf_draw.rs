//! A PDF tab's pages, drawn (P3b-1c-2; `p3-pdf-spike.md` §9, the numbers
//! `pdf_view`'s): where its place puts them, each its raster, and the
//! input that moves it. Every move goes through its column's f64 route
//! (`Spot` to `Frame`, Shady #204): a wheel pans it (Fit too: it scrolls),
//! Ctrl/Cmd with a wheel or a pad's scroll zooms about the pointer, so does
//! a pinch; a double-click is Fit ↔ 100% about it. Its keys: `+`/`=` and
//! `-` a step, `0` Fit, `1` 100% (about the viewport's middle), the arrows
//! pan, Page Up/Down a page, Home and End the first and last. No ease: a
//! move is drawn where it lands.
//!
//! Its states (P3b-1c-3): a document that draws no pages is its info card,
//! its line saying why ([`card_words`]), with **Retry** where one can
//! change it. A broken page says so, with **Retry**, always in its part in
//! view: centred there on its blank page (R230-04), or at its foot over
//! the older raster it still holds (R230-01: kept, never hiding the
//! failure). What it can't show (`p3-pdf-spike.md` §4.4, [`note_words`]):
//! its document's own notes (XFA, `NeedAppearances`) a banner each under
//! its caption; a page's, one line at the foot of its part in view
//! ([`page_line`]): its raster's own, with the document-wide font ones
//! (bits 0–5) once any page has said them (R230-02).

use std::cell::Cell;
use std::rc::Rc;

use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::*;

use crate::app::{AppView, mono};
use crate::pdf_host::{Failure, PdfError};
use crate::pdf_proto::{self as proto, Code};
use crate::pdf_view::{self, Spot};
use crate::pdf_window::{Broke, Card, Place};
use crate::tabs::FileTab;
use crate::theme::{Metrics, Palette};
use crate::wirefiles::Doc;
use crate::zoom;

impl AppView {
    /// Tab `tab`'s PDF in this pane (`w` × `h`), its column made: its
    /// caption (its name, what it is, page N of M, and the zoom's readout:
    /// a click is Fit ↔ 100%), then its pages where its place puts them,
    /// each its raster (an older one stretched while one at its scale is on
    /// its way) or a blank page; past [`pdf_view::DRAWN_MAX`], the rest of
    /// those in view one strip. The rasters asked for are its pages in
    /// view's ([`crate::pdf_view::Column::rasters`]), within its share of
    /// [`crate::images::VIEWER_BYTES`]. `None`: no column yet.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn render_pdf(
        &mut self,
        tab: u64,
        f: &FileTab,
        d: &Doc,
        w: f32,
        h: f32,
        p: &Palette,
        m: &Metrics,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let cap_h = m.mono_line + 16.;
        // Its document's own notes, a banner each under its caption, each
        // one line; a page's are at its foot.
        let notes = self.file_views.pdfs.notes(tab).map_or(Vec::new(), |doc| note_words(doc, 0));
        let note_h = m.mono_line + 8.;
        let port = (w.max(1.), (h - cap_h - note_h * notes.len() as f32).max(1.));
        let Place { column: c, spot: at, settling, .. } = self.file_views.pdfs.place(tab, port)?;
        let fr = c.frame(port, at);
        // Its rasters asked for at its scale once it has settled (R228-03);
        // till then, those it holds, stretched.
        if !settling {
            let share = self.pdf_share();
            let plan = c.rasters(c.visible(fr, port), c.scale(port, at), window.scale_factor(), share);
            let paid = self.viewers_budget(cx);
            self.file_views.pdfs.want(tab, plan, share, &mut self.model.open_files.wire.store, &paid);
        }
        // A page's rectangle in the viewport: f32 only once the frame's
        // corner is off.
        let rect = |a: (f64, f64), b: (f64, f64)| {
            let ((x, y), (x2, y2)) = (fr.port(a), fr.port(b));
            div().absolute().left(px(x)).top(px(y)).w(px(x2 - x)).h(px(y2 - y))
        };
        let (one, rest) = c.drawn(fr, port);
        let mut pages: Vec<AnyElement> = one
            .map(|i| {
                let (l, t, pw, ph) = c.page(i);
                let page = rect((l, t), (l + pw, t + ph));
                // How far the page runs past each side of the viewport (left,
                // top, right, bottom): its part in view is the rest. What
                // it says of itself is drawn there (R230-01, R230-04).
                let past = {
                    let ((x, y), (x2, y2)) = (fr.port((l, t)), fr.port((l + pw, t + ph)));
                    ((-x).max(0.), (-y).max(0.), (x2 - port.0).max(0.), (y2 - port.1).max(0.))
                };
                let pdfs = &self.file_views.pdfs;
                let (raster, broke) = (pdfs.raster(tab, i), pdfs.broke(tab, i));
                let page = match (raster, broke) {
                    (Some(r), _) => {
                        // Its raster, an older one too, kept. At the foot of
                        // its part in view, its current ask's failure with
                        // Retry (R230-01) and what it can't show (R230-02).
                        let foot = broke.map(|b| {
                            let words = broke_words(b);
                            h_flex()
                                .h(px(note_h))
                                .px(px(8.))
                                .gap(px(12.))
                                .items_center()
                                .overflow_hidden()
                                // Its words give way, never its Retry.
                                .child(mono(words, m.meta, p.dim).flex_1().min_w(px(0.)).overflow_hidden().text_ellipsis())
                                .child(self.pdf_retry_button(tab, i + 1, p, m, cx))
                                .debug_selector(move || format!("pdf-broken {i} {words}"))
                        });
                        let line = page_line(pdfs.page_notes(tab, i)).map(|words| {
                            mono(words.clone(), m.meta, p.dim)
                                .h(px(note_h))
                                .px(px(8.))
                                .py(px(4.))
                                .whitespace_nowrap()
                                .overflow_hidden()
                                .text_ellipsis()
                                .debug_selector(move || format!("pdf-page-note {i} {words}"))
                        });
                        let page = page.overflow_hidden().child(img(r.image.clone()).object_fit(ObjectFit::Fill).size_full());
                        let page = if foot.is_some() || line.is_some() {
                            page.child(
                                v_flex()
                                    .absolute()
                                    .left(px(past.0))
                                    .right(px(past.2))
                                    .bottom(px(past.3))
                                    .bg(p.code)
                                    .border_t_1()
                                    .border_color(p.hair)
                                    .children(foot)
                                    .children(line),
                            )
                        } else {
                            page
                        };
                        page.debug_selector(move || format!("pdf-raster {i}"))
                    }
                    (None, Some(b)) => {
                        // Its words and Retry centred in its part in view.
                        let words = broke_words(b);
                        page.bg(p.well).overflow_hidden().child(
                            div()
                                .absolute()
                                .left(px(past.0))
                                .top(px(past.1))
                                .right(px(past.2))
                                .bottom(px(past.3))
                                .flex()
                                .flex_col()
                                .items_center()
                                .justify_center()
                                .gap(px(6.))
                                .overflow_hidden()
                                .child(mono(words, m.meta, p.dim).max_w_full().overflow_hidden().text_ellipsis())
                                .child(self.pdf_retry_button(tab, i + 1, p, m, cx))
                                .debug_selector(move || format!("pdf-broken {i} {words}")),
                        )
                    }
                    (None, None) => page.bg(p.well).debug_selector(move || format!("pdf-page {i}")),
                };
                page.into_any_element()
            })
            .collect();
        if let Some(r) = rest {
            let (top, (_, last, _, lh)) = (c.page(r.start).1, c.page(r.end - 1));
            pages.push(rect((0., top), (c.size().0, last + lh)).bg(p.well).debug_selector(|| "pdf-strip".into()).into_any_element());
        }
        let (zoom_words, page_words) = (pdf_view::zoom_words(&c.room(port), at), pdf_view::page_words(c.current(fr, port), c.pages()));
        let page_of = mono(page_words.clone(), m.meta, p.dim).flex_none().debug_selector(move || format!("pdf-page-of {page_words}"));
        let readout = mono(zoom_words.clone(), m.meta, p.dim)
            .id(("pdf-zoom", tab))
            .flex_none()
            .cursor_pointer()
            .debug_selector(move || format!("pdf-zoom {zoom_words}"))
            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                cx.stop_propagation();
                this.pdf_moved(tab, |pl| pl.column.toggle(pl.port, pl.spot, middle(pl.port)), cx);
            }));
        let caption = self.doc_caption(f, d, p, m).child(page_of).child(readout);
        let banners = notes.into_iter().enumerate().map(|(k, words)| {
            mono(words, m.meta, p.dim)
                .h(px(note_h))
                .flex_none()
                .w_full()
                .px(px(16.))
                .py(px(4.))
                .whitespace_nowrap()
                .overflow_hidden()
                .text_ellipsis()
                .border_b_1()
                .border_color(p.hair)
                .debug_selector(move || format!("pdf-note {k} {words}"))
        });
        let body = self.pdf_port(tab, cx).bg(p.canvas).children(pages);
        self.pdf_gone(Some(&mut *window), cx);
        Some(
            v_flex()
                .size_full()
                .bg(p.code)
                .debug_selector(|| "pdf-tab".into())
                .child(caption)
                .children(banners)
                .child(body)
                .into_any_element(),
        )
    }

    /// Tab `tab`'s PDF, drawing no pages: its info card, its line saying
    /// why ([`card_words`]), with Retry where one can change it. `None`:
    /// it has no view, or it draws its pages.
    pub(crate) fn render_pdf_card(
        &self,
        tab: u64,
        f: &FileTab,
        d: &Doc,
        p: &Palette,
        m: &Metrics,
        cx: &Context<Self>,
    ) -> Option<AnyElement> {
        let (why, retry) = card_words(&self.file_views.pdfs.card(tab)?);
        Some(self.doc_card(f, d, why, retry.then(|| self.pdf_retry_button(tab, 0, p, m, cx).into_any_element()), p, m))
    }

    /// Retry on tab `tab`'s PDF (`at`: its card's 0, a broken page's its
    /// number), as the caption's own words are pressed.
    fn pdf_retry_button(&self, tab: u64, at: usize, p: &Palette, m: &Metrics, cx: &Context<Self>) -> Stateful<Div> {
        mono("Retry", m.meta, p.ink)
            .id(("pdf-retry", at))
            .flex_none()
            .cursor_pointer()
            .debug_selector(move || format!("pdf-retry {at}"))
            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                cx.stop_propagation();
                this.pdf_retry(tab, cx);
            }))
    }

    /// Tab `tab`'s PDF tried again ([`crate::pdf_window::Pdfs::retry`]),
    /// and drawn again: what it lacks is asked for as it's drawn.
    pub(crate) fn pdf_retry(&mut self, tab: u64, cx: &mut Context<Self>) {
        self.file_views.pdfs.retry(tab, &mut self.model.open_files.wire.store);
        cx.notify();
    }

    /// The PDF's viewport, which takes its pointer: a wheel, a pinch, a
    /// double-click, each in the viewport's own px (from its origin as its
    /// last frame laid it out).
    fn pdf_port(&self, tab: u64, cx: &Context<Self>) -> Stateful<Div> {
        let origin = Rc::new(Cell::new((0f32, 0f32)));
        let o = origin.clone();
        let q = move |p: Point<Pixels>| {
            let o = origin.get();
            (f32::from(p.x) - o.0, f32::from(p.y) - o.1)
        };
        let (q2, q3) = (q.clone(), q.clone());
        div()
            .id(("pdf-port", tab))
            .flex_1()
            .min_h_0()
            .w_full()
            .relative()
            .overflow_hidden()
            .debug_selector(|| "pdf-port".into())
            .child(canvas(move |b, _, _| o.set((f32::from(b.origin.x), f32::from(b.origin.y))), |_, _, _, _| {}).absolute().size_full())
            .on_scroll(cx.listener(move |this, ev: &ScrollEvent, _, cx| {
                this.pdf_wheel(tab, ev, q(ev.position), cx);
                cx.stop_propagation();
            }))
            .on_pinch(cx.listener(move |this, ev: &PinchEvent, _, cx| {
                this.pdf_pinch(tab, ev, q2(ev.position), cx);
                cx.stop_propagation();
            }))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, ev: &MouseDownEvent, _, cx| {
                    if ev.click_count >= 2 {
                        this.pdf_moved(tab, |pl| pl.column.toggle(pl.port, pl.spot, q3(ev.position)), cx);
                    }
                }),
            )
    }

    /// A PDF viewer's share of the viewers' bytes ([`crate::images::VIEWER_BYTES`]),
    /// with every viewer on screen now.
    pub(crate) fn pdf_share(&self) -> u64 {
        (self.images.borrow().viewer_cap() / self.viewers_on_screen().max(1)) as u64
    }

    /// Tab `tab`'s PDF moved where `to` puts it from its place; drawn
    /// again if it moved. A new scale settles first ([`AppView::settle_zoom`],
    /// R228-03). Whether it moved.
    pub(crate) fn pdf_moved(&mut self, tab: u64, to: impl FnOnce(&Place) -> Spot, cx: &mut Context<Self>) -> bool {
        let Some(pl) = self.file_views.pdfs.place_mut(tab) else { return false };
        let spot = to(pl);
        if spot == pl.spot {
            return false;
        }
        let scaled = spot.scale != pl.spot.scale;
        pl.spot = spot;
        if scaled {
            pl.settling = true;
            self.settle_zoom(cx);
        }
        cx.notify();
        true
    }

    /// A wheel over tab `tab`'s PDF at `q` (its viewport's px): with Ctrl
    /// or Cmd it zooms about `q` (a notch a step, a pad's scroll at once,
    /// [`zoom::NOTCH_PX`] a step); else it pans (Shift: across).
    pub(crate) fn pdf_wheel(&mut self, tab: u64, ev: &ScrollEvent, q: (f32, f32), cx: &mut Context<Self>) {
        let m = &ev.modifiers;
        if m.control || m.platform {
            match ev.delta {
                ScrollDelta::Lines(l) => self.pdf_moved(tab, |pl| pl.column.step(pl.port, pl.spot, l.y / zoom::NOTCH_LINES, q), cx),
                d => {
                    let k = zoom::STEP.powf(f32::from(d.pixel_delta(px(1.)).y) / zoom::NOTCH_PX);
                    self.pdf_moved(tab, |pl| pl.column.scaled(pl.port, pl.spot, k, q), cx)
                }
            };
            return;
        }
        let d = ev.delta.pixel_delta(px(crate::scroll::LINE_PX));
        let (dx, dy) = (f32::from(d.x), f32::from(d.y));
        let d = if m.shift && dx == 0. { (dy, 0.) } else { (dx, dy) };
        self.pdf_moved(tab, |pl| pl.column.pan(pl.port, pl.spot, d), cx);
    }

    /// A pinch over tab `tab`'s PDF at `q`: the scale the gesture began at
    /// times its own since ([`zoom::Pinch::NATIVE`]), about the point under
    /// `q`. Its first event begins it.
    pub(crate) fn pdf_pinch(&mut self, tab: u64, ev: &PinchEvent, q: (f32, f32), cx: &mut Context<Self>) {
        let Some(pl) = self.file_views.pdfs.place_mut(tab) else { return };
        if ev.phase == TouchPhase::Started {
            pl.pinch = None;
        }
        if ev.delta != 0. {
            let (from, hand) = pl.pinch.unwrap_or((pl.column.scale(pl.port, pl.spot), 1.));
            let hand = zoom::Pinch::NATIVE.next(hand, ev.delta);
            pl.pinch = Some((from, hand));
            self.pdf_moved(tab, |pl| pl.column.zoom_to(pl.port, pl.spot, Some(from * hand), q), cx);
        }
        if ev.phase == TouchPhase::Ended
            && let Some(pl) = self.file_views.pdfs.place_mut(tab)
        {
            pl.pinch = None;
        }
    }

    /// A bare key for the PDF on screen (its zoom, its pan, its pages):
    /// whether it was one.
    pub(crate) fn pdf_key(&mut self, ks: &Keystroke, cx: &mut Context<Self>) -> bool {
        let m = &ks.modifiers;
        if m.control || m.alt || m.platform || m.function {
            return false;
        }
        let Some(tab) = self.model.tabs.visible().map(|t| t.id) else { return false };
        let Some(pl) = self.file_views.pdfs.place_mut(tab) else { return false };
        let (c, port, at) = (pl.column.clone(), pl.port, pl.spot);
        let (across, down) = (port.0 * zoom::KEY_PAN, port.1 * zoom::KEY_PAN);
        let now = c.current(c.frame(port, at), port);
        let last = c.pages().saturating_sub(1);
        let to = match (ks.key.as_str(), m.shift) {
            ("+" | "=", _) => c.step(port, at, 1., middle(port)),
            ("-", false) => c.step(port, at, -1., middle(port)),
            ("0", false) => c.zoom_to(port, at, None, middle(port)),
            ("1", false) => c.zoom_to(port, at, Some(1.), middle(port)),
            ("left", false) => c.pan(port, at, (across, 0.)),
            ("right", false) => c.pan(port, at, (-across, 0.)),
            ("up", false) => c.pan(port, at, (0., down)),
            ("down", false) => c.pan(port, at, (0., -down)),
            ("pageup", false) => c.to_page(port, at, now.saturating_sub(1)),
            ("pagedown", false) => c.to_page(port, at, (now + 1).min(last)),
            ("home", false) => c.to_page(port, at, 0),
            ("end", false) => c.to_page(port, at, last),
            _ => return false,
        };
        self.pdf_moved(tab, |_| to, cx);
        true
    }

    /// The window's PDF rasters let go of leave every window's atlas
    /// (`window`: the one being drawn, if one is).
    pub(crate) fn pdf_gone(&mut self, mut window: Option<&mut Window>, cx: &mut App) {
        // Each paid for till it's out of the atlas.
        for (i, _paid) in self.file_views.pdfs.take_gone() {
            cx.drop_image(i, window.as_deref_mut());
        }
    }
}

/// A viewport's middle: keys and the readout zoom about it.
fn middle(port: (f32, f32)) -> (f32, f32) {
    (port.0 / 2., port.1 / 2.)
}

/// A broken page's line.
pub(crate) const PAGE_FAILED: &str = "page couldn't be rendered";
/// A page's, or a document's, while rendering is paused (DESIGN §7.5 9).
pub(crate) const PAUSED: &str = "PDF rendering paused after repeated failures";

/// A broken page's words.
fn broke_words(b: Broke) -> &'static str {
    if b == Broke::Paused { PAUSED } else { PAGE_FAILED }
}

/// A page's one line at its foot (§4.4): what its flags `flags` say it
/// can't show, in their bits' order (`None`: nothing).
pub(crate) fn page_line(flags: u32) -> Option<String> {
    let words = note_words(0, flags);
    (!words.is_empty()).then(|| words.join(" · "))
}

/// A PDF's card's line, and whether a Retry can change it (a password
/// can't: no password entry in P3, `p3-pdf-spike.md` §7).
pub(crate) fn card_words(c: &Card) -> (String, bool) {
    let failed = |why: &str| (format!("This PDF couldn't be opened: {why}"), true);
    match c {
        Card::Opening => ("opening".into(), false),
        Card::NoStart => ("The PDF renderer couldn't start".into(), true),
        Card::Refused => ("This PDF couldn't be shown: its page sizes aren't ones the viewer takes".into(), false),
        Card::Failed(PdfError::Doc(Code::Password)) => ("This PDF is password-protected".into(), false),
        Card::Failed(PdfError::Paused) => (PAUSED.into(), true),
        Card::Failed(e) => failed(match e {
            PdfError::Doc(Code::Invalid) => "it isn't a PDF the viewer can read",
            PdfError::Doc(Code::Encryption) => "its encryption couldn't be read",
            PdfError::Doc(Code::EncryptionUnsupported) => "its encryption isn't supported",
            PdfError::Doc(Code::NoPages) => "it has no pages",
            PdfError::Doc(Code::TooManyPages) => "it has more pages than the viewer opens",
            PdfError::Doc(_) => "the renderer refused it",
            PdfError::PageSize(_) => "a page's size isn't one the viewer takes",
            PdfError::TooLarge => "it's larger than the viewer opens",
            PdfError::Helper { allocator: true, .. } => "the renderer ran out of memory",
            PdfError::Helper { failure: Failure::Deadline(_), .. } => "the renderer took too long",
            PdfError::Helper { .. } => "the renderer failed",
            PdfError::Disabled(_) => "the renderer couldn't be started safely",
            PdfError::Stranded => "the last renderer hasn't stopped yet",
            PdfError::NoBudget => "the renderers have no memory left for it now",
            PdfError::NoWork => "too many documents are being read at once",
            PdfError::Paused | PdfError::Closed => "it was closed",
        }),
    }
}

/// What a document's flags `doc` and its rasters' `pages` say it can't
/// show (§4.4), a line each: its own notes first, then its pages', in
/// their bits' order.
pub(crate) fn note_words(doc: u32, pages: u32) -> Vec<&'static str> {
    let docs: [(u32, &str); 2] = [
        (proto::D_XFA, "This is an XFA form: the desk shows the PDF's own pages, which may be a placeholder"),
        (proto::D_NEED_APPEARANCES, "This form asks viewers to draw its values: the desk draws only the ones it saved"),
    ];
    let page: [(u32, &str); 10] = [
        (proto::P_CJK_JAPAN1, "Some Japanese text can't be shown: no Japanese font found"),
        (proto::P_CJK_GB1, "Some Simplified Chinese text can't be shown: no Simplified Chinese font found"),
        (proto::P_CJK_CNS1, "Some Traditional Chinese text can't be shown: no Traditional Chinese font found"),
        (proto::P_CJK_KOREA1, "Some Korean text can't be shown: no Korean font found"),
        (proto::P_CID_UNRESOLVED, "Some text can't be shown: its font isn't in the PDF and its characters can't be matched"),
        (proto::P_FONT_FAILED, "Some text may be missing: a font in the PDF couldn't be read"),
        (proto::P_IMAGE_FAILED, "Some images may be missing: an image in the PDF couldn't be read"),
        (proto::P_ANNOT_NOT_DRAWN, "This form has filled-in values or notes the viewer can't draw"),
        (proto::P_ANNOT_UNRESOLVED, "A note's look couldn't be chosen: it may be drawn as another state"),
        (proto::P_FONT_SUBSTITUTED, "Some text uses a substitute font: characters may be missing or look different"),
    ];
    let on = |flags: u32| move |&(bit, words): &(u32, &'static str)| (flags & bit != 0).then_some(words);
    docs.iter().filter_map(on(doc)).chain(page.iter().filter_map(on(pages))).collect()
}
