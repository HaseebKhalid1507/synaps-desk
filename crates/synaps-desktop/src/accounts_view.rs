//! The Usage page's ACCOUNTS block ([`crate::accounts`]): asked for while
//! the page is on screen, drawn in the Usage pane. A report landing
//! notifies that pane only: the model is not touched, so the rail is not
//! rebuilt and no transcript row is (GPUI draws the pane's ancestors, the
//! app's view among them, from their caches).

use std::sync::Arc;

use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use synaps_client::Event;

use crate::accounts::{Accounts, NONE, POLL, Pick, Row, Shown, Table, Tone};
use crate::app::{AppView, display, mono};
use crate::fonts::{self, TextPx as _};
use crate::tabs::Kind;
use crate::theme::Palette;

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

    /// The connection came back: an ask lost with the old one is made
    /// again; a source's read of the old one's report is dropped.
    pub(crate) fn accounts_reconnected(&mut self, cx: &mut Context<Self>) {
        self.accounts.connected();
        self.accounts_ask(cx);
    }

    /// An `AuthState` reply (or its failure), from [`AppView::apply_batch`].
    pub(crate) fn accounts_event(&mut self, ev: Event, cx: &mut Context<Self>) {
        match ev {
            Event::AuthState { report, rejected } => {
                if let Some(generation) = self.accounts.landed(*report, rejected) {
                    self.accounts_read(generation, cx);
                }
            }
            Event::AuthStateFailed(e) => self.accounts.failed(&e),
            _ => return,
        }
        self.accounts_drawn(cx);
    }

    /// The percent source reads the report just landed (`generation`), off
    /// the UI thread; what it reads lands only if no report or connection
    /// came since.
    fn accounts_read(&mut self, generation: u64, cx: &mut Context<Self>) {
        let (Some(source), Some((report, _))) = (self.accounts.source.clone(), self.accounts.report.clone()) else { return };
        cx.spawn(async move |this, cx| {
            let got = cx.background_spawn(async move { source.read(&report) }).await;
            let _ = this.update(cx, |v, cx| {
                if v.accounts.readings_landed(generation, got) {
                    v.accounts_drawn(cx);
                }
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
            Some(t) => out.child(table(t, w, p)).into_any_element(),
            None if a.error.is_none() => {
                out.child(mono(if a.asking { "Reading account state…" } else { NONE }, 13., p.dim)).into_any_element()
            }
            None => out.into_any_element(),
        }
    }
}

/// Every cell's line: its text wraps (nothing is cut), so a row is as tall
/// as its tallest cell.
pub(crate) const LINE: f32 = 18.;
const GAP: f32 = 12.;
/// A LEFT column (`100 %`, `—`).
const LEFT: f32 = 64.;
/// A picks table's WHEN column.
const WHEN: f32 = 88.;
/// A stacked account's line label (`USAGE READ`, `LEFT 7D SONNET`).
const LABEL: f32 = 104.;
/// A stacked account's provider, beside its account.
#[allow(dead_code)]
const PROVIDER: f32 = 112.;
/// The least the text columns share for a table (each at least 64 px):
/// under it (a narrow pane, a split) each account is a stack of lines.
const TABLE_TEXT: f32 = 440.;
/// The account table's text columns, by [`COLUMNS`]: their shares of what
/// the LEFT columns leave.
const SHARES: [f32; 5] = [0.15, 0.17, 0.21, 0.20, 0.27];
/// The picks table's, by [`PICK_COLUMNS`] but WHEN.
const PICK_SHARES: [f32; 3] = [0.24, 0.30, 0.46];

/// An account's cells (`acct <row> <column>`, then `acct <row> left <n>`).
pub(crate) const COLUMNS: [&str; 5] = ["provider", "account", "token", "cooldown", "read"];
const HEADS: [&str; 5] = ["PROVIDER", "ACCOUNT", "TOKEN", "COOLDOWN", "USAGE READ"];
/// A pick's cells (`pick <row> <column>`).
pub(crate) const PICK_COLUMNS: [&str; 4] = ["provider", "model", "what", "when"];
const PICK_HEADS: [&str; 4] = ["LAST AUTO PICK", "MODEL", "ACCOUNT", "WHEN"];

/// What the text columns of a table `w` px wide with `lefts` LEFT columns
/// share; `None`: too little for a table.
pub(crate) fn table_text(w: f32, lefts: usize) -> Option<f32> {
    let text = w - lefts as f32 * LEFT - (4 + lefts) as f32 * GAP;
    (text >= TABLE_TEXT).then_some(text)
}

/// An account's texts, by [`COLUMNS`].
pub(crate) fn row_texts(r: &Row) -> [String; 5] {
    let label = match r.identity {
        Some(kind) => format!("{} ({kind})", r.label),
        None => r.label.clone(),
    };
    [r.provider.clone(), label, r.token.text.clone(), r.cooldown.text.clone(), r.read.text.clone()]
}

/// A pick's texts, by [`PICK_COLUMNS`].
pub(crate) fn pick_texts(k: &Pick) -> [String; 4] {
    [k.provider.clone(), k.model.clone(), k.what.text.clone(), k.age.clone()]
}

/// A cell: mono 13 on [`LINE`], wrapping.
fn text(s: String, color: Hsla) -> Div {
    div().font_family(fonts::MONO).text_px(13.).line_height(px(LINE)).text_color(color).whitespace_normal().child(s)
}

fn head(s: &str, p: &Palette) -> Div {
    mono(s.to_string(), 12., p.dim).line_height(px(LINE)).whitespace_normal()
}

/// A stacked line: its label, then `value`.
fn line(label: &str, value: Div, p: &Palette) -> Div {
    h_flex().w_full().items_start().gap(px(GAP)).child(head(label, p).w(px(LABEL)).flex_none()).child(value.flex_1().min_w_0())
}

fn rule(d: Div, p: &Palette) -> Div {
    d.border_t_1().border_color(p.hair)
}

/// TESTS-FIRST STUB: main's fixed columns, single lines cut with `…`
/// (the cells named for the tests).
fn table(t: &Arc<Table>, _: f32, p: &Palette) -> AnyElement {
    const PROVIDER: f32 = 110.;
    const ACCOUNT: f32 = 110.;
    const TOKEN: f32 = 150.;
    const LEFT: f32 = 76.;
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
    for (i, r) in t.rows.iter().enumerate() {
        let [provider, label, token, cooldown, read] = row_texts(r);
        let clip = |d: Div| d.flex_1().min_w_0().overflow_hidden().text_ellipsis();
        let mut row = h_flex()
            .h(px(26.))
            .gap(px(12.))
            .items_center()
            .border_t_1()
            .border_color(p.hair)
            .child(
                mono(provider, 13., p.prose)
                    .w(px(PROVIDER))
                    .flex_none()
                    .overflow_hidden()
                    .text_ellipsis()
                    .debug_selector(move || format!("acct {i} provider")),
            )
            .child(
                mono(label, 13., p.ink)
                    .w(px(ACCOUNT))
                    .flex_none()
                    .overflow_hidden()
                    .text_ellipsis()
                    .debug_selector(move || format!("acct {i} account")),
            )
            .child(
                mono(token, 13., tone(r.token.tone, p))
                    .w(px(TOKEN))
                    .flex_none()
                    .overflow_hidden()
                    .text_ellipsis()
                    .debug_selector(move || format!("acct {i} token")),
            )
            .child(clip(mono(cooldown, 13., tone(r.cooldown.tone, p))).debug_selector(move || format!("acct {i} cooldown")))
            .child(clip(mono(read, 13., tone(r.read.tone, p))).debug_selector(move || format!("acct {i} read")));
        for (j, c) in r.left.iter().enumerate() {
            row = row.child(
                mono(c.text.clone(), 13., tone(c.tone, p))
                    .w(px(LEFT))
                    .flex_none()
                    .text_right()
                    .debug_selector(move || format!("acct {i} left {j}")),
            );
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
        for (i, k) in t.picks.iter().enumerate() {
            let [provider, model, what, when] = pick_texts(k);
            picks = picks.child(
                h_flex()
                    .h(px(26.))
                    .gap(px(12.))
                    .items_center()
                    .border_t_1()
                    .border_color(p.hair)
                    .child(
                        mono(provider, 13., p.prose)
                            .w(px(PROVIDER + ACCOUNT + 12.))
                            .flex_none()
                            .debug_selector(move || format!("pick {i} provider")),
                    )
                    .child(
                        mono(model, 13., p.prose)
                            .flex_1()
                            .min_w_0()
                            .overflow_hidden()
                            .text_ellipsis()
                            .debug_selector(move || format!("pick {i} model")),
                    )
                    .child(
                        mono(what, 13., tone(k.what.tone, p))
                            .w(px(TOKEN))
                            .flex_none()
                            .overflow_hidden()
                            .text_ellipsis()
                            .debug_selector(move || format!("pick {i} what")),
                    )
                    .child(
                        mono(when, 13., p.dim).w(px(LEFT + 24.)).flex_none().text_right().debug_selector(move || format!("pick {i} when")),
                    ),
            );
        }
        out = out.child(picks);
    }
    if let Some(n) = &t.left_note {
        out = out.child(mono(n.clone(), 12., p.dim).whitespace_normal().mt(px(6.)));
    }
    let _ = (text, line, rule, SHARES, PICK_SHARES, PICK_HEADS, HEADS, WHEN, LABEL, GAP);
    out.into_any_element()
}
