//! The Usage page's ACCOUNTS band ([`crate::accounts`], take 4b of the
//! Accounts overhaul: Bricks under a resets strip): asked for while the
//! page is on screen, drawn in the Usage pane. A report landing notifies
//! that pane only: the model is not touched, so the rail is not rebuilt
//! and no transcript row is (GPUI draws the pane's ancestors, the app's
//! view among them, from their caches). Everything drawn was built with
//! the table ([`crate::accounts_model`]); the strip's labels are placed
//! once per table and width. Pointing at a login (on the strip or in the
//! band) is one draw of the pane: nothing animates, nothing ticks between
//! the minute's reports. A draw of the pane builds its elements (that
//! allocates); it rebuilds no table, lays out no strip and starts no
//! timer. Every mark is a quad or a text run in theme roles; no corner is
//! rounded.

use std::sync::Arc;

use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use synaps_client::Event;

use crate::accounts::{AccountKey, Accounts, NONE, POLL, Shown, Table, Tone};
use crate::accounts_model::{self as model, BRICKS, IN_FULL, Line, Login, MINI_BRICKS, MarkTone, Pace, Resets, Square, Win};
use crate::app::{AppView, display, mono};
use crate::tabs::Kind;
use crate::theme::Palette;
use crate::usage::{self, Band};
use crate::usage_fx::lit;
use crate::views::ViewCx;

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
    pub(crate) fn accounts_drawn(&mut self, cx: &mut Context<Self>) {
        #[cfg(test)]
        crate::wakes::note(|| "accounts: Usage's pane told".into());
        self.usage_pane.update(cx, |_, cx| cx.notify());
    }

    /// The pointer came to a login's mark or block, or left `from`: the
    /// login lit, one draw of the pane and nothing on the layer.
    fn accounts_point(&mut self, to: Option<AccountKey>, from: &AccountKey, cx: &mut Context<Self>) {
        if to.is_none() && self.accounts.lit.as_ref() != Some(from) {
            return;
        }
        if self.accounts.point(to) {
            self.accounts_drawn(cx);
        }
    }

    /// A login's name, or a mark of a login folded to a line: opened, or
    /// folded to its line.
    fn accounts_toggle(&mut self, key: AccountKey, open: bool, cx: &mut Context<Self>) {
        self.accounts.toggle(&key, open);
        self.accounts_drawn(cx);
    }

    /// The band's margin under its title: how many logins and keys, what
    /// needs attention, and (open, over [`IN_FULL`] logins) OPEN ALL.
    pub(crate) fn accounts_controls(&self, shut: bool, narrow: bool, p: &Palette, cx: &ViewCx) -> Option<AnyElement> {
        let t = self.accounts.table.as_ref()?;
        let plural = |n: usize, one: &str, many: &str| format!("{n}   {}", usage::tracked(if n == 1 { one } else { many }));
        // Keys not read (the broker down) are not none.
        let keys = if t.keys_read { plural(t.keys.len(), "key", "keys") } else { format!("{NONE}   {}", usage::tracked("keys")) };
        let count = format!("{}   ·   {keys}", plural(t.logins.len(), "login", "logins"));
        let mut out =
            if narrow { h_flex().flex_wrap().gap_x(px(16.)).gap_y(px(8.)).items_center() } else { v_flex().gap(px(12.)).items_start() };
        let said = format!("acct-count {count}");
        out = out.child(cap(count, p.dim).debug_selector(move || said.clone()));
        for x in &t.tally {
            let text = match x.n {
                Some(n) => format!("{n}   {}", usage::tracked(x.text)),
                None => usage::tracked(x.text),
            };
            let said = format!("acct-tally {}", x.text);
            let mut words = h_flex();
            for (k, word) in text.split("   ").enumerate() {
                let said = format!("acct-tally-word {} {k}", x.text);
                words = words.child(cap(word.to_string(), tone(x.tone, p)).debug_selector(move || said.clone()));
            }
            // In the margin, its words wrap between them, never past it (at
            // 1100 px it is 168 px: `1 ON COURSE TO RUN OUT` is 197).
            out = out.child(
                h_flex()
                    .when(!narrow, |d| d.w_full())
                    .items_start()
                    .child(square_of(x.tone, p).mt(px(4.)).mr(px(8.)))
                    .child(words.flex_1().min_w_0().flex_wrap().gap_x(px(WORD_GAP)))
                    .debug_selector(move || said.clone()),
            );
        }
        if !shut && t.logins.len() > IN_FULL && !t.down {
            let label = if self.accounts.all { "F O L D   T H E   Q U I E T" } else { "O P E N   A L L" };
            out = out.child(
                div()
                    .id("acct-open-all")
                    .tab_index(0)
                    .role(Role::Button)
                    .aria_label(usage::untracked(label))
                    .border_b_2()
                    .border_color(gpui_kit::transparent_black())
                    .focus_visible(|s| s.border_color(p.focus))
                    .h(px(28.))
                    .px(px(10.))
                    .flex_none()
                    .flex()
                    .items_center()
                    .bg(p.raised)
                    .cursor_pointer()
                    .child(display(label, 12., p.prose))
                    .debug_selector(move || format!("acct-open-all {label}"))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.accounts.open_all();
                        this.accounts_drawn(cx);
                    })),
            );
        }
        Some(out.into_any_element())
    }

    /// The band's body, `w` px wide in a pane `pane` px wide (`narrow`:
    /// under 900): open, the legend, the strip, the logins in full then
    /// as lines, the picks and keys, where the windows came from; `shut`,
    /// the strip over every login as a line.
    pub(crate) fn accounts_block(&self, w: f32, pane: f32, narrow: bool, shut: bool, p: &Palette, cx: &ViewCx) -> AnyElement {
        let a = &self.accounts;
        #[cfg(test)]
        a.draws.set(a.draws.get() + 1);
        let id = if shut { "usage-accounts-folded" } else { "usage-accounts" };
        let mut out = v_flex().w(px(w)).debug_selector(move || id.into());
        if let Some(e) = &a.error {
            out = out.child(
                mono(e.clone(), 12.5, p.err).line_height(px(20.)).whitespace_normal().debug_selector(|| "usage-accounts-failed".into()),
            );
        }
        let Some(t) = a.table.clone() else {
            if a.error.is_none() {
                out = out.child(mono(if a.asking { "Reading account state…" } else { NONE }, 12.5, p.dim).line_height(px(20.)));
            }
            return out.into_any_element();
        };
        if a.error.is_some() {
            out = out.child(mono("as last read:", 12., p.dim).line_height(px(16.)).mb(px(8.)));
        }
        for n in &t.notes {
            out = out.child(mono(n.clone(), 12., p.dim).line_height(px(16.)).whitespace_normal().mb(px(4.)));
        }
        let (full, lines) = if shut { (Vec::new(), (0..t.logins.len()).collect()) } else { model::split(&t.logins, &a.open, a.all) };
        let pointed = a.lit.clone();
        let g = Geo { w, beside: pane >= STRIP_BESIDE, narrow };
        if !full.is_empty() {
            out = out.child(legend(!t.strip.is_empty(), p));
        }
        if !t.strip.is_empty() {
            let folded: Vec<bool> = (0..t.logins.len()).map(|i| !shut && lines.contains(&i) && t.logins[i].drawable).collect();
            out = out.child(self.strip(&t, &g, pointed.as_ref(), &folded, p, cx));
        }
        let mut logins = v_flex().w_full();
        for (k, &i) in full.iter().enumerate() {
            logins = logins.child(self.login_block(&t, i, k == 0, &g, shut, pointed.as_ref(), p, cx));
        }
        out = out.child(logins);
        let mut rest = v_flex().w_full();
        for (k, &i) in lines.iter().enumerate() {
            rest = rest.child(self.login_line(&t, i, k == 0 && full.is_empty(), &g, shut, pointed.as_ref(), p, cx));
        }
        out = out.child(rest);
        if shut {
            if !t.keys.is_empty() {
                let n = t.keys.len();
                out = out.child(
                    h_flex()
                        .items_center()
                        .min_h(px(30.))
                        .pt(px(6.))
                        .border_t_1()
                        .border_color(rule_color(p))
                        .child(hollow(p).mr(px(8.)))
                        .child(mono(format!("{n} API {} · connected, no quota to read", if n == 1 { "key" } else { "keys" }), 12., p.dim))
                        .debug_selector(|| "acct-keys-line".into()),
                );
            }
            return out.into_any_element();
        }
        out = out.child(foot(&t, &g, p));
        if !t.source.is_empty() || t.left_note.is_some() {
            let mut notes = v_flex().mt(px(12.)).gap(px(2.));
            for c in &t.source {
                notes = notes.child(mono(c.text.clone(), 12., tone(c.tone, p)).line_height(px(16.)).whitespace_normal());
            }
            if let Some(n) = &t.left_note {
                notes = notes.child(mono(n.clone(), 12., p.dim).line_height(px(16.)).whitespace_normal());
            }
            out = out.child(notes);
        }
        out.into_any_element()
    }

    /// The resets strip: a row a clock, NOW at its left edge, each login's
    /// reset a square on it with its name. Pointing at a square lights its
    /// login; a square of a login folded to a line (`folded`) opens it.
    fn strip(&self, t: &Arc<Table>, g: &Geo, pointed: Option<&AccountKey>, folded: &[bool], p: &Palette, cx: &ViewCx) -> AnyElement {
        let axis = if g.beside { g.w - STRIP_HEAD - STRIP_GAP } else { g.w };
        let now_label = |row: &model::Row| format!("N O W  {}", row.now);
        let settled = self.accounts.settled(t, axis, || t.strip.first().map_or(0., |r| display_w(cx, &now_label(r), 12.)));
        let mut out =
            v_flex().w_full().mb(px(16.)).pb(px(2.)).border_b_1().border_color(rule_color(p)).debug_selector(|| "acct-strip".into());
        for (r, (row, laid)) in t.strip.iter().zip(settled.iter()).enumerate() {
            let (places, levels) = (&laid.places, &laid.levels);
            let mut head = if g.beside {
                v_flex().w(px(STRIP_HEAD)).flex_none().gap(px(2.)).pt(px(2.))
            } else {
                h_flex().flex_wrap().items_baseline().gap_x(px(12.)).pb(px(2.))
            };
            head = head.child(cap(usage::tracked(row.title), p.dim)).child(axis_text(row.first.clone(), p.dim));
            if let Some(of) = &row.of {
                head = head.child(axis_text(of.clone(), p.dim));
            }
            let h = 26. + 16. * f32::from(*levels);
            let mut ax = div().relative().w(px(axis)).h(px(h)).flex_none();
            // The clock: its ticks and their labels, NOW, the base rule.
            for (tk, &shown) in row.ticks.iter().zip(&laid.ticks) {
                let x = (tk.x * axis).round();
                let tall = if shown { 6. } else { 3. };
                ax = ax.child(div().absolute().left(px(x)).top(px(19. - tall)).w(px(1.)).h(px(tall)).bg(p.frame));
                if shown {
                    let (lw, said) = (text_w(&tk.label), format!("acct-tick {r} {}", tk.label));
                    ax = ax.child(
                        axis_text(tk.label.clone(), p.dim)
                            .absolute()
                            .left(px((x - lw / 2.).round()))
                            .top_0()
                            .debug_selector(move || said.clone()),
                    );
                }
            }
            ax = ax
                .child(
                    display(now_label(row), 12., p.ink)
                        .line_height(px(16.))
                        .absolute()
                        .left(px(model::NOW_AT))
                        .top_0()
                        .debug_selector(move || format!("acct-now {r}")),
                )
                .child(div().absolute().left_0().top(px(19.)).w(px(axis)).h(px(1.)).bg(p.line))
                .child(div().absolute().left_0().top(px(2.)).w(px(1.)).h(px(h - 2.)).bg(p.ink));
            for (k, (m, place)) in row.marks.iter().zip(places).enumerate() {
                let x = (m.x * axis).round();
                let l = &t.logins[m.login];
                let on = pointed == Some(&l.key);
                let dot = match m.tone {
                    MarkTone::Lit => div().bg(p.s1),
                    MarkTone::Warn => div().bg(p.warn_mark),
                    MarkTone::Err => div().bg(p.err),
                    MarkTone::Hollow => div().bg(p.canvas).border_1().border_color(p.frame),
                };
                let color = if pointed.is_some() {
                    if on { p.ink } else { p.dim }
                } else if m.tone == MarkTone::Hollow {
                    p.dim
                } else {
                    p.prose
                };
                let (key, open) = (l.key.clone(), folded[m.login]);
                let hover = |id: (&'static str, usize)| {
                    let (k1, k2, k3) = (key.clone(), key.clone(), key.clone());
                    div()
                        .id(id)
                        .cursor_pointer()
                        .on_hover(cx.listener(move |this, hovered: &bool, _, cx| {
                            this.accounts_point(hovered.then(|| k1.clone()), &k2, cx);
                        }))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            if open {
                                this.accounts_toggle(k3.clone(), false, cx);
                            }
                        }))
                };
                let n = r * 1000 + k;
                let said = format!("acct-mark {r} {k} {}", m.text);
                ax = ax.child(
                    hover(("acct-mark", n))
                        .tab_index(0)
                        .role(Role::Button)
                        .aria_label(m.aria.clone())
                        .absolute()
                        .left(px(x - 3.))
                        .top(px(17.))
                        .size(px(6.))
                        .child(dot.size_full())
                        .debug_selector(move || said.clone()),
                );
                let lw = text_w(&m.text);
                match place {
                    Some(pl) => {
                        let lv = f32::from(pl.level) * 16.;
                        ax = ax.child(div().absolute().left(px(x)).top(px(23.)).w(px(1.)).h(px(16. + lv)).bg(if on {
                            p.ink
                        } else {
                            p.frame
                        }));
                        let left = if pl.flip { x - 6. - lw } else { x + 7. };
                        ax = ax.child(
                            hover(("acct-mark-label", n))
                                .absolute()
                                .left(px(left))
                                .top(px(25. + lv))
                                .child(axis_text(m.text.clone(), color))
                                .debug_selector(move || format!("acct-mark-label {r} {k}")),
                        );
                    }
                    // A mark that fits nowhere: its square alone, its label
                    // over the strip while its login is lit.
                    None if on => {
                        ax = ax.child(
                            div()
                                .absolute()
                                .left(px((x - 4.).min(axis - lw - 8.).max(0.)))
                                .top(px(25.))
                                .px(px(4.))
                                .bg(p.canvas)
                                .border_1()
                                .border_color(p.line)
                                .child(axis_text(m.text.clone(), p.ink)),
                        );
                    }
                    None => {}
                }
            }
            let ax = ax.debug_selector(move || format!("acct-axis {r}"));
            let line =
                if g.beside { h_flex().items_start().gap(px(STRIP_GAP)).child(head).child(ax) } else { v_flex().child(head).child(ax) };
            let said = format!("acct-strip {}", row.title);
            out = out.child(line.pt(px(2.)).pb(px(8.)).debug_selector(move || said.clone()));
        }
        out.into_any_element()
    }

    /// A login in full: its name and what is known of it in the margin,
    /// its windows across, its lines under them.
    #[allow(clippy::too_many_arguments)]
    fn login_block(
        &self,
        t: &Table,
        i: usize,
        first: bool,
        g: &Geo,
        shut: bool,
        pointed: Option<&AccountKey>,
        p: &Palette,
        cx: &ViewCx,
    ) -> AnyElement {
        let l = &t.logins[i];
        let on = pointed == Some(&l.key);
        let who = self.acct_who(l, true, true, p, cx);
        let mut head = if g.narrow {
            h_flex().flex_wrap().items_baseline().gap_x(px(12.)).child(who)
        } else {
            v_flex().w(px(WHO)).flex_none().gap(px(2.)).child(who)
        };
        if g.narrow {
            let meta: Vec<String> = l.meta.iter().map(|c| c.text.clone()).collect();
            head = head.child(axis_text(meta.join(" · "), p.dim));
        } else {
            let mut m = v_flex().pl(px(16.));
            for c in &l.meta {
                m = m.child(axis_text(c.text.clone(), if c.tone == Tone::Err { p.err } else { p.dim }).whitespace_normal());
            }
            head = head.child(m);
        }
        // The window columns of the logins in full, so a window is on the
        // same axis down the page; a login without one leaves its gap
        // (under 900 px, up to two across and no gaps).
        let area = if g.narrow { g.w } else { g.w - WHO - WHO_GAP };
        let mut wins = Vec::new();
        if g.narrow {
            for win in &l.wins {
                wins.push(Some(win));
            }
        } else {
            for c in &t.columns {
                if let Some(win) = l.wins.iter().find(|w| &w.label == c) {
                    wins.push(Some(win));
                } else if t.logins.iter().enumerate().any(|(j, o)| j != i && o.wins.iter().any(|w| &w.label == c)) {
                    wins.push(None);
                }
            }
            while wins.last().is_some_and(Option::is_none) {
                wins.pop();
            }
        }
        // As many across as keep a column readable ([`MIN_COL`]): under it,
        // fewer rows of them, down to one.
        let fit = (((area + COL_GAP) / (MIN_COL + COL_GAP)).floor() as usize).max(1);
        let across = (if g.narrow { 2 } else { wins.len() }).min(fit).max(1);
        let col = ((area - COL_GAP * (across as f32 - 1.)) / across as f32).floor();
        let col = if g.narrow { col } else { col.min(COL) };
        let mut grid = v_flex().gap(px(12.));
        for chunk in wins.chunks(across) {
            let mut row = h_flex().items_start().gap(px(COL_GAP));
            for w in chunk {
                row = row.child(match w {
                    Some(w) => self.window(l, w, col, shut, p).into_any_element(),
                    None => div().w(px(col)).flex_none().into_any_element(),
                });
            }
            grid = grid.child(row);
        }
        let mut body = v_flex().gap(px(6.)).child(grid);
        if !l.lines.is_empty() {
            let mut lines = v_flex().gap(px(2.));
            for x in &l.lines {
                lines = lines.child(line(x, p));
            }
            body = body.child(lines);
        }
        if let Some(c) = &l.credits {
            let said = format!("acct-credits {}={c}", l.who());
            body = body.child(axis_text(c.clone(), p.dim).debug_selector(move || said.clone()));
        }
        let inner = if g.narrow {
            v_flex().gap(px(10.)).child(head).child(body)
        } else {
            h_flex().items_start().gap(px(WHO_GAP)).child(head).child(body.flex_1().min_w_0())
        };
        let (k1, k2) = (l.key.clone(), l.key.clone());
        let said = format!("acct-login {i} {}", l.who());
        div()
            .id(("acct-login", i))
            .relative()
            .w_full()
            .pt(px(if first { 2. } else { 14. }))
            .pb(px(16.))
            .when(!first, |d| d.border_t_1().border_color(rule_color(p)))
            .on_hover(cx.listener(move |this, hovered: &bool, _, cx| this.accounts_point(hovered.then(|| k1.clone()), &k2, cx)))
            .when(on, |d| d.child(lit_bar(p)))
            .child(inner)
            .debug_selector(move || said.clone())
            .into_any_element()
    }

    /// A login's name: its square, provider and label; a button that
    /// folds it to a line or opens it (`drawable`: it has windows to show).
    fn acct_who(&self, l: &Login, open: bool, drawable: bool, p: &Palette, cx: &ViewCx) -> AnyElement {
        let key = l.key.clone();
        let mut label = l.key.label.clone();
        if let Some(kind) = l.identity {
            label = format!("{label} ({kind})");
        }
        let said = format!("acct-who {}", l.who());
        let row = h_flex()
            .id(SharedString::from(said.clone()))
            .debug_selector(move || said.clone())
            .items_center()
            .child(square(l.square, p).mr(px(8.)))
            .child(mono(l.key.provider.clone(), 12.5, p.dim).line_height(px(20.)))
            .child(mono(label, 12.5, p.ink).line_height(px(20.)).ml(px(7.5)));
        if !drawable {
            return row.into_any_element();
        }
        row.tab_index(0)
            .role(Role::Button)
            .aria_label(l.who())
            .aria_expanded(open)
            .cursor_pointer()
            .on_click(cx.listener(move |this, _, _, cx| this.accounts_toggle(key.clone(), open, cx)))
            .into_any_element()
    }

    /// One window: label, figure and `left`; its track, its time and now;
    /// when it resets; its pace.
    fn window(&self, l: &Login, w: &Win, col: f32, shut: bool, p: &Palette) -> Div {
        let color = figure_color(w, p);
        let words = |d: Div, text: &str| {
            let said = format!("acct-text {} {}={text}", l.who(), w.label);
            d.debug_selector(move || said.clone())
        };
        let fig = words(display(w.figure.clone(), 22., color).line_height(px(26.)), &w.figure);
        let fig = lit(&self.fx, Band::Accounts, shut, w.figure.clone(), fig);
        let fig = h_flex().items_baseline().ml_auto().child(fig).when(w.left.is_some(), |d| d.child(axis_text("%", color).ml(px(1.))));
        let said = format!("acct-fig {} {}={}", l.who(), w.label, w.figure);
        let (label, why) = (usage::tracked(&w.label), w.why.clone().unwrap_or_else(|| "left".into()));
        // A long label beside a figure and its why: the why under them, in
        // the column, never past it.
        let head = h_flex()
            .flex_wrap()
            .min_h(px(26.))
            .mb(px(4.))
            .items_baseline()
            .gap_x(px(6.))
            .child(words(cap(label.clone(), p.dim), &label))
            .child(fig.debug_selector(move || said.clone()))
            .child(words(axis_text(why.clone(), p.dim), &why));
        let mut meter = v_flex().relative().w(px(col)).child(track(w, BRICKS, col, 16., 2., p)).child(rail(w, col, p));
        if let (Some(e), false) = (w.elapsed, w.due) {
            meter = meter.child(now_tick((e * col).round(), p));
        }
        let pw = &w.words;
        let key = usage::tracked(pw.key);
        // What it comes to wraps between its words in the column.
        let pace = h_flex()
            .flex_wrap()
            .items_baseline()
            .min_h(px(16.))
            .when(!pw.key.is_empty(), |d| d.child(words(cap(key.clone(), tone(pw.tone, p)), &key).mr(px(7.))))
            .when(!pw.what.is_empty(), |d| d.child(words(axis_text(pw.what.clone(), p.dim).whitespace_normal().min_w_0(), &pw.what)));
        let said = format!("acct-win {} {}", l.who(), w.label);
        v_flex()
            .w(px(col))
            .flex_none()
            .child(head)
            .child(meter)
            .child(div().mt(px(8.)).min_h(px(16.)).child(resets(l, w, p)))
            .child(pace)
            .debug_selector(move || said.clone())
    }

    /// A login folded to a line: its name, a small track a window, then
    /// the one thing to know.
    #[allow(clippy::too_many_arguments)]
    fn login_line(
        &self,
        t: &Table,
        i: usize,
        first: bool,
        g: &Geo,
        shut: bool,
        pointed: Option<&AccountKey>,
        p: &Palette,
        cx: &ViewCx,
    ) -> AnyElement {
        let l = &t.logins[i];
        let on = pointed == Some(&l.key);
        let who = self.acct_who(l, false, l.drawable && !shut, p, cx);
        // A window a row, each with when it resets (Haseeb: in its row,
        // never only on the strip), the labels as wide as the widest.
        let label_w = t.columns.iter().map(|c| text_w(&usage::tracked(c))).fold(0., f32::max).min(g.w * 0.3);
        let mut minis = v_flex().gap(px(2.));
        for w in &l.wins {
            let color = figure_color(w, p);
            let value = if w.left.is_some() { format!("{}%", w.figure) } else { NONE.to_string() };
            let v = axis_text(value.clone(), color).min_w(px(34.)).text_right();
            let v = lit(&self.fx, Band::Accounts, shut, value, v);
            // A dash says why, as in full (unless its reset already says it:
            // `reset unknown · stale`).
            let why = w.why.as_ref().filter(|y| !matches!(&w.resets, Resets::Unknown(r) if r == *y)).map(|y| {
                let said = format!("acct-why {} {}={y}", l.who(), w.label);
                axis_text(y.clone(), p.dim).debug_selector(move || said.clone())
            });
            minis = minis.child(
                h_flex()
                    .flex_wrap()
                    .items_center()
                    .gap_x(px(8.))
                    .child(cap(usage::tracked(&w.label), p.dim).min_w(px(label_w)))
                    .child(track(w, MINI_BRICKS, 64., 8., 1., p))
                    .child(v)
                    .children(why)
                    .child(resets(l, w, p).ml(px(4.))),
            );
        }
        let said = format!("acct-tail {}", l.who());
        let tail = axis_text(l.tail.text.clone(), tone(l.tail.tone, p)).whitespace_normal().debug_selector(move || said.clone());
        let row = if g.narrow {
            v_flex().gap(px(2.)).child(who).when(!l.wins.is_empty(), |d| d.child(minis)).child(tail)
        } else if l.wins.is_empty() {
            h_flex().items_center().gap(px(WHO_GAP)).child(div().w(px(WHO)).flex_none().child(who)).child(tail.flex_1().min_w_0())
        } else {
            h_flex()
                .items_center()
                .gap(px(WHO_GAP))
                .child(div().w(px(WHO)).flex_none().child(who))
                .child(minis.flex_none().max_w(px(g.w * 0.62)))
                // Its own width, wrapped in it: a long why never runs back
                // over the windows.
                .child(tail.flex_1().min_w_0().text_right())
        };
        let (k1, k2) = (l.key.clone(), l.key.clone());
        let said = format!("usage-account-line {i} {}", l.tail.text);
        div()
            .id(("acct-line", i))
            .relative()
            .w_full()
            .min_h(px(30.))
            .py(px(if g.narrow { 6. } else { 3. }))
            .flex()
            .items_center()
            .when(!first, |d| d.border_t_1().border_color(rule_color(p)))
            .on_hover(cx.listener(move |this, hovered: &bool, _, cx| this.accounts_point(hovered.then(|| k1.clone()), &k2, cx)))
            .when(on, |d| d.child(lit_bar(p)))
            .child(row.w_full())
            .debug_selector(move || said.clone())
            .into_any_element()
    }
}

/// When a window resets, in its row, never blank: `resets in 2h 14m`
/// (ink) `· Fri 13:51`; else `reset not given`, `reset due · not read
/// since` or `reset unknown · stale`, dim.
fn resets(l: &Login, w: &Win, p: &Palette) -> Div {
    let said = format!("acct-reset {} {}={}", l.who(), w.label, w.resets.text());
    let (lead, rest) = w.resets.pieces();
    let piece = |text: String, color: Hsla| {
        let said = format!("acct-text {} {}={text}", l.who(), w.label);
        axis_text(text, color).debug_selector(move || said.clone())
    };
    let ink = if matches!(w.resets, Resets::At { .. }) { p.ink } else { p.dim };
    // A space's advance between them, as on one line.
    h_flex()
        .flex_wrap()
        .gap_x(px(model::LABEL_ADVANCE))
        .child(piece(lead, ink))
        .children(rest.map(|r| piece(r, p.dim)))
        .debug_selector(move || said.clone())
}

/// Between two tracked words: three of the display face's spaces at 12 px.
const WORD_GAP: f32 = 8.6;

/// The strip's heading column, and its gap, beside the clock from this
/// pane width (under it, over the clock: the labels keep the width).
const STRIP_BESIDE: f32 = 1480.;
const STRIP_HEAD: f32 = 176.;
const STRIP_GAP: f32 = 24.;
/// A login's margin and its gap.
const WHO: f32 = 176.;
const WHO_GAP: f32 = 24.;
/// A window's column at most, and the gap between columns.
const COL: f32 = 300.;
/// A window's column at least: its widest words that never wrap (`resets
/// in under 1m`, a label beside its figure) with room.
const MIN_COL: f32 = 180.;
const COL_GAP: f32 = 28.;

/// Where the band is drawn.
struct Geo {
    /// Its width.
    w: f32,
    /// The strip's heading beside its clock.
    beside: bool,
    /// Under 900 px: one column.
    narrow: bool,
}

fn tone(t: Tone, p: &Palette) -> Hsla {
    match t {
        Tone::Plain => p.ink,
        Tone::Dim => p.dim,
        Tone::Warn => p.warn,
        Tone::Err => p.err,
        Tone::Ok => p.ok,
    }
}

/// A window's figure: ink, `warn` low, `err` at its limit, dim due or
/// unknown.
fn figure_color(w: &Win, p: &Palette) -> Hsla {
    if w.left.is_none() { p.dim } else { tone(w.tone, p) }
}

/// The page's rule between rows: `line` at 62 % on the canvas.
fn rule_color(p: &Palette) -> Hsla {
    crate::theme::mix_hsla(p.canvas, p.line, 0.62)
}

/// 600 12/16 display: a label, tracked by the caller.
fn cap(text: impl Into<SharedString>, color: Hsla) -> Div {
    display(text, 12., color).line_height(px(16.))
}

/// 400 12/16 mono: the band's words.
fn axis_text(text: impl Into<SharedString>, color: Hsla) -> Div {
    mono(text, 12., color).line_height(px(16.))
}

/// A label's width in the mono face (no shaping: a character an advance).
fn text_w(s: &str) -> f32 {
    s.chars().count() as f32 * model::LABEL_ADVANCE
}

/// Words' width in the display face at `size` (its advances).
fn display_w(cx: &App, s: &str, size: f32) -> f32 {
    let ts = cx.text_system();
    let id = ts.resolve_font(&Font { weight: FontWeight::SEMIBOLD, ..font(crate::fonts::DISPLAY) });
    s.chars().map(|c| ts.advance(id, px(size), c).map_or(size * 0.6, |a| f32::from(a.width))).sum()
}

fn hollow(p: &Palette) -> Div {
    div().size(px(8.)).flex_none().border_2().border_color(p.frame)
}

/// A login's square.
fn square(s: Square, p: &Palette) -> Div {
    match s {
        Square::Ok => div().size(px(8.)).flex_none().bg(p.ok),
        Square::Warn => div().size(px(8.)).flex_none().bg(p.warn_mark),
        Square::Hollow => hollow(p),
    }
}

/// A count's square, by its tone.
fn square_of(t: Tone, p: &Palette) -> Div {
    match t {
        Tone::Warn => div().size(px(8.)).flex_none().bg(p.warn_mark),
        Tone::Err => div().size(px(8.)).flex_none().bg(p.err),
        Tone::Ok => div().size(px(8.)).flex_none().bg(p.ok),
        Tone::Plain | Tone::Dim => hollow(p),
    }
}

/// The lit login: a `focus` bar and a `hover` gutter at its left edge (a
/// fill would put spent bricks at 1.25:1 on `hover`).
fn lit_bar(p: &Palette) -> AnyElement {
    div()
        .absolute()
        .left(px(-15.))
        .top_0()
        .bottom_0()
        .w(px(7.))
        .child(div().absolute().left_0().top_0().bottom_0().w(px(3.)).bg(p.focus))
        .child(div().absolute().left(px(3.)).top_0().bottom_0().w(px(4.)).bg(p.hover))
        .debug_selector(|| "acct-lit".into())
        .into_any_element()
}

/// A track of `n` bricks, `w` × `h` px, `gap` apart: spent from the left
/// (`line`), what is left lit after it (the boundary brick split to the
/// point); `warn_mark` low, `err` at its limit. Unknown: a hollow frame,
/// never 0, never full.
fn track(win: &Win, n: usize, w: f32, h: f32, gap: f32, p: &Palette) -> Div {
    let Some(used) = win.used else {
        return div().w(px(w)).h(px(h)).flex_none().border_1().border_color(p.frame);
    };
    let lit = match win.tone {
        Tone::Warn => p.warn_mark,
        Tone::Err => p.err,
        _ => p.s1,
    };
    let u = used / 100.;
    let mut row = h_flex().w(px(w)).h(px(h)).flex_none().gap(px(gap));
    for i in 0..n {
        let (a, b) = (i as f64 / n as f64, (i + 1) as f64 / n as f64);
        let brick = div().flex_1().h_full();
        row = row.child(if b <= u + 1e-9 {
            brick.bg(p.line)
        } else if a >= u - 1e-9 {
            brick.bg(lit)
        } else {
            let part = ((b - u) * n as f64) as f32;
            brick.relative().bg(p.line).child(div().absolute().right_0().top_0().bottom_0().w(relative(part)).min_w(px(2.)).bg(lit))
        });
    }
    row
}

/// Under a track, the window's time: elapsed (`frame` on `line`), a tick
/// a day (a week) or an hour, and the stretch it would be dry.
fn rail(win: &Win, w: f32, p: &Palette) -> Div {
    let Some(e) = win.elapsed else {
        return div().h(px(3.)).mt(px(3.));
    };
    let mut r = div()
        .relative()
        .w(px(w))
        .h(px(3.))
        .mt(px(3.))
        .bg(p.line)
        .child(div().absolute().left_0().top_0().h(px(3.)).w(px((e * w).round())).bg(p.frame));
    for i in 1..win.parts {
        let x = (i as f32 / win.parts as f32 * w).round();
        r = r.child(div().absolute().left(px(x)).top_0().w(px(1.)).h(px(7.)).bg(p.frame));
    }
    if let Pace::Out { x, .. } = win.pace {
        let x = (x * w).round();
        r = r.child(div().absolute().left(px(x)).top_0().w(px((w - x).max(0.))).h(px(3.)).bg(p.warn_mark));
    }
    r
}

/// Now, through the track and its rail: ink with a pixel of canvas each
/// side (ink on a lit brick is under 1.5:1 on most themes).
fn now_tick(x: f32, p: &Palette) -> Div {
    div()
        .absolute()
        .left(px(x - 1.))
        .top(px(-4.))
        .w(px(3.))
        .h(px(31.))
        .bg(p.canvas)
        .child(div().absolute().left(px(1.)).top_0().w(px(1.)).h(px(31.)).bg(p.ink))
}

/// A line under a login: its square, what, and more in dim.
fn line(x: &Line, p: &Palette) -> Div {
    let c = tone(x.tone, p);
    let sq = match x.tone {
        Tone::Err => p.err,
        _ => p.warn_mark,
    };
    h_flex()
        .flex_wrap()
        .items_center()
        .child(div().size(px(8.)).flex_none().bg(sq).mr(px(6.)))
        .child(axis_text(x.text.clone(), c))
        .when(!x.more.is_empty(), |d| d.child(axis_text(format!(" · {}", x.more), p.dim)))
}

/// The keys under the band's figures: what each mark means.
fn legend(strip: bool, p: &Palette) -> Div {
    let key = |mark: Div, text: &str| h_flex().items_center().child(mark.flex_none().mr(px(6.))).child(axis_text(text.to_string(), p.dim));
    let mut out = h_flex()
        .flex_wrap()
        .gap_x(px(20.))
        .gap_y(px(4.))
        .mb(px(12.))
        .child(key(div().w(px(10.)).h(px(8.)).bg(p.s1), "left"))
        .child(key(div().w(px(10.)).h(px(8.)).bg(p.line), "spent"))
        .child(key(div().w(px(1.)).h(px(12.)).bg(p.ink), "now, on the way to the reset"))
        .child(key(div().w(px(10.)).h(px(3.)).bg(p.warn_mark), "dry before it resets"));
    if strip {
        out = out
            .child(key(div().size(px(6.)).bg(p.s1), "a reset"))
            .child(key(div().size(px(6.)).bg(p.warn_mark), "runs out before it"))
            .child(key(div().size(px(6.)).bg(p.err), "at its limit until it"));
    }
    out.debug_selector(|| "acct-legend".into())
}

/// Under the logins: the last automatic picks, the providers with no
/// quota.
fn foot(t: &Table, g: &Geo, p: &Palette) -> AnyElement {
    if t.picks.is_empty() && t.keys.is_empty() {
        return div().into_any_element();
    }
    let both = !t.picks.is_empty() && !t.keys.is_empty() && !g.narrow;
    let (left, right) = if both {
        let l = ((g.w - 48.) * 1.2 / 2.2).floor();
        (l, g.w - 48. - l)
    } else {
        (g.w, g.w)
    };
    let mut picks = v_flex().w(px(left)).flex_none();
    if !t.picks.is_empty() {
        picks = picks.child(cap("L A S T   A U T O   P I C K", p.dim).mb(px(6.)));
        for (i, k) in t.picks.iter().enumerate() {
            let said = format!("acct-pick-what {i}");
            let what = match k.what.tone {
                Tone::Plain => h_flex()
                    .child(axis_text(format!("{} ", k.provider), p.dim).debug_selector(move || format!("acct-pick-provider {i}")))
                    .child(axis_text(k.what.text.clone(), p.ink).debug_selector(move || said.clone())),
                // A failed pick's words wrap in their own width (a text's least
                // width is its whole line unless told), never over its age.
                _ => h_flex()
                    .child(axis_text(k.what.text.clone(), p.warn).whitespace_normal().min_w_0().debug_selector(move || said.clone())),
            };
            let model =
                axis_text(k.model.clone(), p.dim).overflow_hidden().text_ellipsis().debug_selector(move || format!("acct-pick-model {i}"));
            let age = axis_text(k.age.clone(), p.dim).flex_none().debug_selector(move || format!("acct-pick-age {i}"));
            // Too narrow for whose it was beside its model and age (at 320
            // px that is 63 px, and `anthropic` is 72): it goes under them.
            let row = if left < PICK_STACK {
                v_flex()
                    .child(h_flex().min_h(px(20.)).items_center().gap(px(12.)).child(model.flex_1().min_w_0()).child(age))
                    .child(what.w_full())
            } else {
                h_flex()
                    .min_h(px(20.))
                    .items_center()
                    .gap(px(12.))
                    .child(model.w(px(150.)).flex_none())
                    .child(what.flex_1().min_w_0())
                    .child(age)
            };
            picks = picks.child(row.debug_selector(move || format!("acct-pick {i}")));
        }
    }
    let mut keys = v_flex().w(px(right)).flex_none();
    if !t.keys.is_empty() {
        keys = keys.child(cap("A P I   K E Y S", p.dim).mb(px(6.)));
        let mut names = h_flex().flex_wrap().gap_x(px(18.)).gap_y(px(2.));
        for (i, k) in t.keys.iter().enumerate() {
            names = names.child(
                h_flex()
                    .items_center()
                    .child(hollow(p).mr(px(8.)))
                    .child(axis_text(k.name.clone(), p.ink))
                    .debug_selector(move || format!("acct-key {i}")),
            );
        }
        keys = keys.child(names).child(axis_text(format!("connected · {NO_QUOTA}"), p.dim).whitespace_normal().mt(px(4.)));
    }
    let row = if g.narrow || !both { v_flex().gap(px(16.)) } else { h_flex().items_start().gap(px(48.)) };
    row.mt(px(16.))
        .pt(px(16.))
        .border_t_1()
        .border_color(rule_color(p))
        .when(!t.picks.is_empty(), |d| d.child(picks))
        .when(!t.keys.is_empty(), |d| d.child(keys))
        .into_any_element()
}

/// Under this, a last pick's model and age are one line and whose it was
/// the next. Beside them it needs the model's 150 px, two gaps of 12, an
/// age (`1h 04m ago`, 73) and `openai-codex default` (146).
const PICK_STACK: f32 = 420.;

/// What a provider with no quota says.
pub(crate) const NO_QUOTA: &str = "no quota to read: these providers have no usage endpoint";
