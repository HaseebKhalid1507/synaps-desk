//! The Usage page's ACCOUNTS block ([`crate::accounts`]): asked for while
//! the page is on screen, drawn in the Usage pane. A report landing
//! notifies that pane only: the model is not touched, so the rail is not
//! rebuilt and no transcript row is (GPUI draws the pane's ancestors, the
//! app's view among them, from their caches).

use std::sync::Arc;

use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::*;
use synaps_client::Event;

use crate::accounts::{Accounts, NONE, POLL, Shown, Table, Tone};
use crate::app::{AppView, display, mono};
use crate::tabs::Kind;
use crate::theme::Palette;

const PROVIDER: f32 = 110.;
const ACCOUNT: f32 = 110.;
const TOKEN: f32 = 150.;
const LEFT: f32 = 76.;

fn tone(t: Tone, p: &Palette) -> Hsla {
    match t {
        Tone::Plain => p.prose,
        Tone::Dim => p.dim,
        Tone::Warn => p.warn,
        Tone::Err => p.err,
    }
}

impl AppView {
    /// Usage came on screen or went (a tab, a fold, a split, the window
    /// shown or hidden): asked for as it comes, then every [`POLL`] while
    /// it stays; the timer goes as it leaves.
    pub(crate) fn accounts_follow(&mut self, cx: &mut Context<Self>) {
        let on = self.visible && self.visible_on_screen(Kind::Usage);
        match self.accounts.shown(on) {
            Shown::Opened => {
                self.accounts_ask(cx);
                self.accounts_poll = Some(cx.spawn(async move |this, cx| {
                    loop {
                        cx.background_executor().timer(POLL).await;
                        if this.update(cx, |v, cx| v.accounts_ask(cx)).is_err() {
                            return;
                        }
                    }
                }));
            }
            Shown::Hidden => self.accounts_poll = None,
            Shown::Same => {}
        }
    }

    /// One ask, if on screen and none is in flight; the daemon (or the
    /// synthetic transport) answers with an `AuthState` event.
    pub(crate) fn accounts_ask(&mut self, cx: &mut Context<Self>) {
        if !self.accounts.ask() {
            return;
        }
        let sent = match (&self.client, &self.synthetic_tx) {
            (Some(c), _) => c.auth_state(Accounts::query()).map_err(|e| e.to_string()),
            (None, Some(tx)) => tx.try_send(crate::demo::auth_state()).map_err(|e| e.to_string()),
            (None, None) => Err("offline".into()),
        };
        if let Err(e) = sent {
            self.accounts.not_sent(&e);
            self.accounts_drawn(cx);
        }
    }

    /// The connection came back: an ask lost with the old one is made again.
    pub(crate) fn accounts_reconnected(&mut self, cx: &mut Context<Self>) {
        self.accounts_ask(cx);
    }

    /// An `AuthState` reply (or its failure), from [`AppView::apply_batch`].
    pub(crate) fn accounts_event(&mut self, ev: Event, cx: &mut Context<Self>) {
        match ev {
            Event::AuthState { report, rejected } => {
                if self.accounts.landed(*report, rejected) {
                    self.accounts_read(cx);
                }
            }
            Event::AuthStateFailed(e) => self.accounts.failed(&e),
            _ => return,
        }
        self.accounts_drawn(cx);
    }

    /// The percent source reads the report just landed, off the UI thread.
    fn accounts_read(&mut self, cx: &mut Context<Self>) {
        let (Some(source), Some((report, _))) = (self.accounts.source.clone(), self.accounts.report.clone()) else { return };
        cx.spawn(async move |this, cx| {
            let got = cx.background_spawn(async move { source.read(&report) }).await;
            let _ = this.update(cx, |v, cx| {
                v.accounts.readings_landed(got);
                v.accounts_drawn(cx);
            });
        })
        .detach();
    }

    /// What the block shows changed: the Usage pane draws again, alone.
    fn accounts_drawn(&mut self, cx: &mut Context<Self>) {
        self.usage_pane.update(cx, |_, cx| cx.notify());
    }

    /// The block, `w` px wide.
    pub(crate) fn accounts_block(&self, w: f32, p: &Palette) -> AnyElement {
        let a = &self.accounts;
        #[cfg(test)]
        a.draws.set(a.draws.get() + 1);
        let mut out = v_flex().w(px(w)).pt(px(28.)).gap(px(8.)).debug_selector(|| "usage-accounts".into());
        out = out.child(
            h_flex().gap(px(16.)).items_baseline().child(display("A C C O U N T S", crate::fonts::size::D_M, p.header)).child(mono(
                "the daemon's auth broker, from memory",
                12.,
                p.dim,
            )),
        );
        if let Some(e) = &a.error {
            out = out.child(mono(e.clone(), 13., p.err).whitespace_normal());
        }
        match &a.table {
            Some(t) => out.child(table(t, p)).into_any_element(),
            None if a.error.is_none() => {
                out.child(mono(if a.asking { "Reading account state…" } else { NONE }, 13., p.dim)).into_any_element()
            }
            None => out.into_any_element(),
        }
    }
}

fn table(t: &Arc<Table>, p: &Palette) -> AnyElement {
    let lefts: Vec<String> =
        if t.windows.is_empty() { vec!["LEFT".into()] } else { t.windows.iter().map(|w| format!("LEFT {}", w.to_uppercase())).collect() };
    let mut head = h_flex()
        .h(px(24.))
        .gap(px(12.))
        .child(mono("PROVIDER", 12., p.dim).w(px(PROVIDER)).flex_none())
        .child(mono("ACCOUNT", 12., p.dim).w(px(ACCOUNT)).flex_none())
        .child(mono("TOKEN", 12., p.dim).w(px(TOKEN)).flex_none())
        .child(mono("COOLDOWN", 12., p.dim).flex_1().min_w_0())
        .child(mono("USAGE READ", 12., p.dim).flex_1().min_w_0());
    for l in &lefts {
        head = head.child(mono(l.clone(), 12., p.dim).w(px(LEFT)).flex_none().text_right());
    }
    let mut rows = v_flex().w_full().child(head);
    for r in &t.rows {
        let label = match r.identity {
            Some(kind) => format!("{} ({kind})", r.label),
            None => r.label.clone(),
        };
        let clip = |d: Div| d.flex_1().min_w_0().overflow_hidden().text_ellipsis();
        let mut row = h_flex()
            .h(px(26.))
            .gap(px(12.))
            .items_center()
            .border_t_1()
            .border_color(p.hair)
            .child(mono(r.provider.clone(), 13., p.prose).w(px(PROVIDER)).flex_none().overflow_hidden().text_ellipsis())
            .child(mono(label, 13., p.ink).w(px(ACCOUNT)).flex_none().overflow_hidden().text_ellipsis())
            .child(mono(r.token.text.clone(), 13., tone(r.token.tone, p)).w(px(TOKEN)).flex_none().overflow_hidden().text_ellipsis())
            .child(clip(mono(r.cooldown.text.clone(), 13., tone(r.cooldown.tone, p))))
            .child(clip(mono(r.read.text.clone(), 13., tone(r.read.tone, p))));
        for c in &r.left {
            row = row.child(mono(c.text.clone(), 13., tone(c.tone, p)).w(px(LEFT)).flex_none().text_right());
        }
        rows = rows.child(row);
    }
    let mut out = v_flex().w_full().gap(px(8.));
    for n in &t.notes {
        out = out.child(mono(n.clone(), 13., p.dim).whitespace_normal());
    }
    out = out.child(rows);
    if !t.picks.is_empty() {
        let mut picks = v_flex().w_full().mt(px(12.)).child(
            h_flex()
                .h(px(24.))
                .gap(px(12.))
                .child(mono("LAST AUTO PICK", 12., p.dim).w(px(PROVIDER + ACCOUNT + 12.)).flex_none())
                .child(mono("MODEL", 12., p.dim).flex_1().min_w_0())
                .child(mono("ACCOUNT", 12., p.dim).w(px(TOKEN)).flex_none())
                .child(mono("WHEN", 12., p.dim).w(px(LEFT + 24.)).flex_none().text_right()),
        );
        for k in &t.picks {
            picks = picks.child(
                h_flex()
                    .h(px(26.))
                    .gap(px(12.))
                    .items_center()
                    .border_t_1()
                    .border_color(p.hair)
                    .child(mono(k.provider.clone(), 13., p.prose).w(px(PROVIDER + ACCOUNT + 12.)).flex_none())
                    .child(mono(k.model.clone(), 13., p.prose).flex_1().min_w_0().overflow_hidden().text_ellipsis())
                    .child(mono(k.what.text.clone(), 13., tone(k.what.tone, p)).w(px(TOKEN)).flex_none().overflow_hidden().text_ellipsis())
                    .child(mono(k.age.clone(), 13., p.dim).w(px(LEFT + 24.)).flex_none().text_right()),
            );
        }
        out = out.child(picks);
    }
    if let Some(n) = &t.left_note {
        out = out.child(mono(n.clone(), 12., p.dim).whitespace_normal().mt(px(6.)));
    }
    out.into_any_element()
}
