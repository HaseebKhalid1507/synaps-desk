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

use crate::accounts::{Accounts, KeyRow, NONE, POLL, Pick, Row, Shown, Table, Tone};
use crate::app::{AppView, mono};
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
                if let Some(generation) = self.accounts.landed(*report, rejected)
                    && self.accounts.read_due(cx.background_executor().now())
                {
                    self.accounts_read(generation, cx);
                }
            }
            Event::AuthStateFailed(e) => self.accounts.failed(&e),
            _ => return,
        }
        self.accounts_drawn(cx);
    }

    /// The percent source reads the report just landed (`generation`), off
    /// the UI thread, asking nothing more once the page goes; what it reads
    /// lands only if no report or connection came since.
    fn accounts_read(&mut self, generation: u64, cx: &mut Context<Self>) {
        let (Some(source), Some((report, _))) = (self.accounts.source.clone(), self.accounts.report.clone()) else {
            self.accounts.reading = false;
            return;
        };
        let live = self.accounts.live.clone();
        cx.spawn(async move |this, cx| {
            let got = cx.background_spawn(async move { source.read(&report, &live) }).await;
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
        #[cfg(test)]
        crate::wakes::note(|| "accounts: Usage's pane told".into());
        self.usage_pane.update(cx, |_, cx| cx.notify());
    }

    /// The block, `w` px wide.
    pub(crate) fn accounts_block(&self, w: f32, p: &Palette) -> AnyElement {
        let a = &self.accounts;
        #[cfg(test)]
        a.draws.set(a.draws.get() + 1);
        let mut out = v_flex().w(px(w)).gap(px(8.)).debug_selector(|| "usage-accounts".into());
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

/// A login's square on Usage's folded line.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Square {
    /// A window is known.
    Ok,
    /// Cooling down.
    Warn,
    /// Nothing known (drawn hollow).
    Unknown,
}

/// A login's folded line: who, then what is tightest.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct FoldedLine {
    pub square: Square,
    pub who: String,
    pub what: String,
    pub tone: Tone,
}

/// Under this much left (%) a window is low (`warn`).
pub(crate) const LOW: f64 = 20.;

/// Accounts folded (port spec §2): a line a login with its cooldown, or its
/// tightest known window (`14 % left of 7d opus`), or a dash and why.
pub(crate) fn folded(t: &Table) -> Vec<FoldedLine> {
    t.rows
        .iter()
        .map(|r| {
            let who = format!("{} {}", r.provider, r.label);
            if r.cooldown.tone == Tone::Warn {
                return FoldedLine { square: Square::Warn, who, what: format!("cooling: {}", r.cooldown.text), tone: Tone::Warn };
            }
            match &r.tight {
                Some((l, w)) => FoldedLine {
                    square: Square::Ok,
                    who,
                    what: format!("{l:.0} % left of {w}"),
                    tone: if *l <= LOW { Tone::Warn } else { Tone::Plain },
                },
                None => {
                    let why = r.left.iter().find(|c| !c.text.is_empty()).map_or_else(|| NONE.to_string(), |c| c.text.clone());
                    FoldedLine { square: Square::Unknown, who, what: why, tone: Tone::Dim }
                }
            }
        })
        .collect()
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
/// A provider with no quota's cells (`key <row> <column>`).
pub(crate) const KEY_COLUMNS: [&str; 3] = ["name", "kind", "quota"];
const KEY_HEADS: [&str; 3] = ["OTHER PROVIDER", "SIGNED IN BY", "QUOTA"];
/// What a provider with no quota says.
pub(crate) const NO_QUOTA: &str = "connected, no quota data";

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

/// A provider with no quota's texts, by [`KEY_COLUMNS`].
pub(crate) fn key_texts(k: &KeyRow) -> [String; 3] {
    [k.name.clone(), k.kind.to_string(), NO_QUOTA.to_string()]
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

/// The block's table, `w` px wide: a table when its columns fit
/// ([`table_text`]), else a stack of lines per account and per pick.
/// Every cell wraps: a long reason (a held refresh, a failed read, a
/// cooldown, a pick not vended) is read whole at any width.
fn table(t: &Arc<Table>, w: f32, p: &Palette) -> AnyElement {
    let lefts: Vec<String> =
        if t.windows.is_empty() { vec!["LEFT".into()] } else { t.windows.iter().map(|w| format!("LEFT {}", w.to_uppercase())).collect() };
    let fit = table_text(w, lefts.len());
    let mut out = v_flex().w_full().gap(px(8.));
    for n in &t.notes {
        out = out.child(mono(n.clone(), 13., p.dim).whitespace_normal());
    }
    let colors = |r: &Row| [p.prose, p.ink, tone(r.token.tone, p), tone(r.cooldown.tone, p), tone(r.read.tone, p)];
    let mut rows = v_flex().w_full();
    match fit {
        Some(room) => {
            let cols = SHARES.map(|s| (s * room).floor());
            let mut top = h_flex().items_start().gap(px(GAP)).pb(px(4.));
            for (h, c) in HEADS.iter().zip(cols) {
                top = top.child(head(h, p).w(px(c)).flex_none());
            }
            for l in &lefts {
                top = top.child(head(l, p).w(px(LEFT)).flex_none().text_right());
            }
            rows = rows.child(top);
            for (i, r) in t.rows.iter().enumerate() {
                let mut row = rule(h_flex().items_start().gap(px(GAP)).py(px(4.)), p);
                for (k, ((s, color), c)) in row_texts(r).into_iter().zip(colors(r)).zip(cols).enumerate() {
                    row = row.child(text(s, color).w(px(c)).flex_none().debug_selector(move || format!("acct {i} {}", COLUMNS[k])));
                }
                for (j, c) in r.left.iter().enumerate() {
                    row = row.child(
                        text(c.text.clone(), tone(c.tone, p))
                            .w(px(LEFT))
                            .flex_none()
                            .text_right()
                            .debug_selector(move || format!("acct {i} left {j}")),
                    );
                }
                rows = rows.child(row);
            }
        }
        None => {
            for (i, r) in t.rows.iter().enumerate() {
                let [provider, label, rest @ ..] = row_texts(r);
                let [c0, c1, rest_colors @ ..] = colors(r);
                let mut card = rule(v_flex().w_full().gap(px(2.)).py(px(6.)), p).child(
                    h_flex()
                        .w_full()
                        .items_start()
                        .gap(px(GAP))
                        .child(text(provider, c0).w(px(PROVIDER)).flex_none().debug_selector(move || format!("acct {i} provider")))
                        .child(text(label, c1).flex_1().min_w_0().debug_selector(move || format!("acct {i} account"))),
                );
                for (k, (s, color)) in rest.into_iter().zip(rest_colors).enumerate() {
                    card = card.child(line(HEADS[k + 2], text(s, color).debug_selector(move || format!("acct {i} {}", COLUMNS[k + 2])), p));
                }
                for (j, (c, l)) in r.left.iter().zip(&lefts).enumerate() {
                    card =
                        card.child(line(l, text(c.text.clone(), tone(c.tone, p)).debug_selector(move || format!("acct {i} left {j}")), p));
                }
                rows = rows.child(card);
            }
        }
    }
    out = out.child(rows);
    if !t.keys.is_empty() {
        let mut keys = v_flex().w_full().mt(px(12.));
        let colors = [p.prose, p.dim, p.dim];
        match fit {
            Some(_) => {
                let room = w - 2. * GAP;
                let widths = PICK_SHARES.map(|s| (s * room).floor());
                let mut top = h_flex().items_start().gap(px(GAP)).pb(px(4.));
                for (h, c) in KEY_HEADS.iter().zip(widths) {
                    top = top.child(head(h, p).w(px(c)).flex_none());
                }
                keys = keys.child(top);
                for (i, k) in t.keys.iter().enumerate() {
                    let mut row = rule(h_flex().items_start().gap(px(GAP)).py(px(4.)), p);
                    for (n, ((s, color), c)) in key_texts(k).into_iter().zip(colors).zip(widths).enumerate() {
                        row = row.child(text(s, color).w(px(c)).flex_none().debug_selector(move || format!("key {i} {}", KEY_COLUMNS[n])));
                    }
                    keys = keys.child(row);
                }
            }
            None => {
                keys = keys.child(head(KEY_HEADS[0], p).pb(px(4.)));
                for (i, k) in t.keys.iter().enumerate() {
                    let [name, kind, quota] = key_texts(k);
                    keys = keys.child(
                        rule(v_flex().w_full().gap(px(2.)).py(px(6.)), p)
                            .child(text(name, colors[0]).debug_selector(move || format!("key {i} name")))
                            .child(line(KEY_HEADS[1], text(kind, colors[1]).debug_selector(move || format!("key {i} kind")), p))
                            .child(line(KEY_HEADS[2], text(quota, colors[2]).debug_selector(move || format!("key {i} quota")), p)),
                    );
                }
            }
        }
        out = out.child(keys);
    }
    if !t.picks.is_empty() {
        let mut picks = v_flex().w_full().mt(px(12.));
        let colors = |k: &Pick| [p.prose, p.prose, tone(k.what.tone, p), p.dim];
        match fit {
            Some(_) => {
                let room = w - WHEN - 3. * GAP;
                let cols = PICK_SHARES.map(|s| (s * room).floor());
                let widths = [cols[0], cols[1], cols[2], WHEN];
                let mut top = h_flex().items_start().gap(px(GAP)).pb(px(4.));
                for (k, (h, c)) in PICK_HEADS.iter().zip(widths).enumerate() {
                    top = top.child(head(h, p).w(px(c)).flex_none().when(k == 3, |d| d.text_right()));
                }
                picks = picks.child(top);
                for (i, k) in t.picks.iter().enumerate() {
                    let mut row = rule(h_flex().items_start().gap(px(GAP)).py(px(4.)), p);
                    for (n, ((s, color), c)) in pick_texts(k).into_iter().zip(colors(k)).zip(widths).enumerate() {
                        row = row.child(
                            text(s, color)
                                .w(px(c))
                                .flex_none()
                                .when(n == 3, |d| d.text_right())
                                .debug_selector(move || format!("pick {i} {}", PICK_COLUMNS[n])),
                        );
                    }
                    picks = picks.child(row);
                }
            }
            None => {
                picks = picks.child(head(PICK_HEADS[0], p).pb(px(4.)));
                for (i, k) in t.picks.iter().enumerate() {
                    let [provider, model, what, when] = pick_texts(k);
                    let [c0, c1, c2, c3] = colors(k);
                    picks = picks.child(
                        rule(v_flex().w_full().gap(px(2.)).py(px(6.)), p)
                            .child(
                                h_flex()
                                    .w_full()
                                    .items_start()
                                    .gap(px(GAP))
                                    .child(
                                        text(provider, c0).w(px(PROVIDER)).flex_none().debug_selector(move || format!("pick {i} provider")),
                                    )
                                    .child(text(model, c1).flex_1().min_w_0().debug_selector(move || format!("pick {i} model"))),
                            )
                            .child(line(PICK_HEADS[2], text(what, c2).debug_selector(move || format!("pick {i} what")), p))
                            .child(line(PICK_HEADS[3], text(when, c3).debug_selector(move || format!("pick {i} when")), p)),
                    );
                }
            }
        }
        out = out.child(picks);
    }
    if let Some(n) = &t.left_note {
        out = out.child(mono(n.clone(), 12., p.dim).whitespace_normal().mt(px(6.)));
    }
    out.into_any_element()
}
