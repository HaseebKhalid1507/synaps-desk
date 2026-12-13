//! Settings PR 8 (settings-overhaul PLAN v3.2 §4 "PR 8"; §1.3, §1.6,
//! §2.3): a row's binding as it says it (its default, `set · same as the
//! default`), its reset (↺) and what that runs, the open row's exact write
//! line, and the head's counts and Changed chip.

use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::app::{AppView, mono};
use crate::settings::{self, Baseline};
use crate::settings_find as find;
use crate::settings_rows::{Bound, Changes, Lock, RowId, RowState, Scope, Section};
use crate::settings_saved::{AppKey, AppValue};
use crate::settings_value::{REMOVES, daemon_line};
use crate::theme::{self, Palette};
use crate::views::ViewCx;

/// A row's hover group: its ↺ shows while the pointer is on it.
pub(crate) const ROW_GROUP: &str = "settings-row";

/// A row's reset (PLAN §2.3, §1.6.1): it runs, or it can't now (why).
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Reset {
    Run,
    Off(String),
}

/// App key `k`'s default, in the meta's words (it never pretends).
fn app_default(k: AppKey) -> Option<String> {
    Some(match k {
        AppKey::Theme => "default follows the Synaps config".into(),
        AppKey::Accent => "default the theme's".into(),
        AppKey::TextSize => format!("default {}", theme::DEFAULT_TEXT),
        AppKey::Motion => "default follows the OS".into(),
        AppKey::Spinner => format!("default {}", crate::spinner::SpinnerStyle::default().key()),
        AppKey::Clock => format!("default {}", crate::clock::Mode::default().key()),
        AppKey::Notify | AppKey::Split | AppKey::Remember => "default on".into(),
        AppKey::Rail | AppKey::Right => "default shown".into(),
        AppKey::DaemonLabel | AppKey::DashUrl => "default none".into(),
        AppKey::UsageRange => format!("default {}", crate::usage::Range::default().label()),
        AppKey::UsageHost => "default all".into(),
        AppKey::PickersSource => return None,
    })
}

/// A daemon row's raw value as read here ([`AppView::daemon_raw`]): the
/// value as held, and its whole length.
struct Raw {
    value: String,
    whole: usize,
}

impl Raw {
    /// Held to its start (the local file's past 256 B): what the line says
    /// of it, `a preview: the first 252 of 334 bytes`.
    fn cut(&self) -> Option<String> {
        let kept = self.value.strip_suffix('…').map_or(self.value.len(), str::len);
        (self.whole > self.value.len()).then(|| {
            let n = |b: usize| crate::usage::thousands(b as u64);
            format!("a preview: the first {} of {} bytes", n(kept), n(self.whole))
        })
    }
}

/// The level the OS asks for now, as the app knows it
/// ([`crate::motion::os_reduces`]).
fn os_level(cx: &App) -> crate::motion::Level {
    if crate::motion::os_reduces(cx) { crate::motion::Level::Reduced } else { crate::motion::Level::Full }
}

impl AppView {
    /// App key `k` holds its default's value here (set or not).
    fn app_is_default(&self, k: AppKey, cx: &App) -> bool {
        let s = &self.app_settings;
        match k {
            // As bound: under Ctrl K's picker, what it opened on.
            AppKey::Theme => self.bound_look(cx).0 == self.config_theme.as_ref(),
            AppKey::Accent | AppKey::PickersSource => false,
            AppKey::TextSize => self.panels.text_size == theme::DEFAULT_TEXT,
            AppKey::Motion => cx.try_global::<crate::motion::Setting>().and_then(|s| s.level) == Some(os_level(cx)),
            AppKey::Spinner => crate::spinner::style() == crate::spinner::SpinnerStyle::default(),
            AppKey::Clock => crate::clock_view::mode(cx) == crate::clock::Mode::default(),
            AppKey::Notify => !s.quiet,
            AppKey::Split => s.split_chosen,
            AppKey::Remember => self.recall.on(),
            AppKey::Rail => !self.panels.rail_collapsed,
            AppKey::Right => !self.panels.right_collapsed,
            AppKey::DaemonLabel => s.daemon_label.is_none(),
            AppKey::DashUrl => s.dash_url.is_none(),
            AppKey::UsageRange => s.usage_range == crate::usage::Range::default(),
            AppKey::UsageHost => s.usage_host.is_none(),
        }
    }

    /// A daemon row's raw value as read here, from the source its row was
    /// built from (Shady #124 P2-4): a CONFIG row's dash, if it exposes the
    /// key, else the local file's; none, the key unset there. With it, the
    /// value's whole length: the local file's is held to 256 B (its start
    /// and `…`), so a longer one is not all here (Shady #124 P2-5).
    fn daemon_raw(&self, r: &RowState) -> Option<Raw> {
        if r.section == Section::Config
            && let Some(c) = self.shown_config().filter(|c| c.exposes(r.key))
        {
            return c.value(r.key).map(|v| Raw { value: v.to_string(), whole: v.len() });
        }
        let b = self.settings.view.borrow();
        let (v, n) = b.as_ref()?.reference.as_ref()?.get(r.key)?;
        Some(Raw { value: v.to_string(), whole: n as usize })
    }

    /// Row `r`'s default, as its meta says it (PLAN §1.6.1, §2.3): `default
    /// 3`, `default auto (unset)`, `default unknown`; a row set explicitly
    /// to its default's value, `set · same as the default`. None: a row
    /// with none here (Session's come with PR 10).
    pub(crate) fn default_said(&self, r: &RowState, cx: &App) -> Option<String> {
        match r.id.scope {
            Scope::App => {
                let k = AppKey::ALL.get(usize::from(r.id.ix)).copied()?;
                let words = app_default(k)?;
                Some(if r.changed() && self.app_is_default(k, cx) { settings::SAME_AS_DEFAULT.into() } else { words })
            }
            Scope::Daemon if r.bound == Bound::Unknown => Some(settings::default_words(r.key, Baseline::Unknown)),
            Scope::Daemon => {
                let b = settings::baseline(r.key, self.daemon_version());
                let same = r.changed() && {
                    let raw = self.daemon_raw(r);
                    let shown = settings::shown(r.key, raw.as_ref().map(|r| r.value.as_str()));
                    matches!(b, Baseline::Is(v) | Baseline::Unset(v) if v == shown)
                };
                Some(if same { settings::SAME_AS_DEFAULT.into() } else { settings::default_words(r.key, b) })
            }
            _ => None,
        }
    }

    /// Why row `r` can't be changed here, in its lock's words (the gate's
    /// own sentence for a closed gate).
    fn lock_why(&self, key: &str, l: Lock) -> String {
        match l {
            Lock::Gate => self.config_gate().err().unwrap_or_else(|| l.full(key, None)),
            _ => l.full(key, None),
        }
    }

    /// Row `r`'s reset, if §2.3 gives it one: a row set explicitly (never an
    /// unknown one, never a session's). It can't run while the row is
    /// read-only here (the gate closed, a pin, a key the dash doesn't write).
    pub(crate) fn reset_of(&self, r: &RowState) -> Option<Reset> {
        if !r.changed() {
            return None;
        }
        Some(match r.lock {
            Some(l) => Reset::Off(self.lock_why(r.key, l)),
            None if r.section == Section::More => Reset::Off(Lock::TuiOnly.full(r.key, None)),
            None if r.id.scope == Scope::App && AppKey::ALL.get(usize::from(r.id.ix)) == Some(&AppKey::PickersSource) => {
                Reset::Off(Lock::FileOnly.full(r.key, None))
            }
            None => Reset::Run,
        })
    }

    /// Row `id`'s ↺: its key unset (PLAN §2.3). App: `null` written, the
    /// default in force now (a theme that follows the config again, motion
    /// the OS's); a rail row's fold only, never its width. Daemon: `POST
    /// {"key": k, "value": null}`, the line removed.
    pub(crate) fn settings_reset(&mut self, id: RowId, cx: &mut Context<Self>) {
        let row = self.settings.view.borrow().as_ref().and_then(|v| v.inv.row(id).cloned());
        let Some(r) = row else { return };
        if self.reset_of(&r) != Some(Reset::Run) {
            return;
        }
        match r.id.scope {
            Scope::Daemon => self.config_write(r.key, None, cx),
            Scope::App => {
                if let Some(&k) = AppKey::ALL.get(usize::from(id.ix)) {
                    self.reset_app(k, cx);
                }
            }
            _ => return,
        }
        self.views_changed(cx);
    }

    fn reset_app(&mut self, k: AppKey, cx: &mut Context<Self>) {
        let null = |v: &mut Self, cx: &mut Context<Self>| v.save_app(k, AppValue::Null, cx);
        match k {
            AppKey::Theme => self.follow_config(cx),
            AppKey::Accent => self.set_accent(None, cx),
            AppKey::TextSize => {
                self.set_text_size(theme::DEFAULT_TEXT, cx);
                self.panels_reset(k, cx);
            }
            AppKey::Motion => {
                crate::motion::Level::follow_os(cx);
                null(self, cx);
            }
            AppKey::Spinner => {
                if !crate::spinner::pinned() {
                    crate::spinner::set_style(crate::spinner::SpinnerStyle::default());
                }
                null(self, cx);
                cx.refresh_windows();
            }
            AppKey::Clock => {
                // Every window's clock and top bar follow the global.
                cx.set_global(crate::clock_view::Setting(crate::clock::Mode::default()));
                null(self, cx);
            }
            AppKey::Notify => {
                self.app_settings.quiet = false;
                null(self, cx);
            }
            AppKey::Split => {
                self.app_settings.split_chosen = true;
                null(self, cx);
            }
            AppKey::Remember => {
                self.set_recall(true, cx);
                null(self, cx);
            }
            AppKey::Rail | AppKey::Right => {
                let rail = k == AppKey::Rail;
                if if rail { self.panels.rail_collapsed } else { self.panels.right_collapsed } {
                    self.toggle_panel(rail, cx);
                }
                self.panels_reset(k, cx);
            }
            AppKey::DaemonLabel => {
                self.app_settings.daemon_label = None;
                null(self, cx);
            }
            AppKey::DashUrl => {
                self.app_settings.dash_url = None;
                null(self, cx);
                self.dash_refind(cx);
            }
            AppKey::UsageRange => {
                self.app_settings.usage_range = crate::usage::Range::default();
                null(self, cx);
            }
            AppKey::UsageHost => {
                self.app_settings.usage_host = None;
                null(self, cx);
            }
            AppKey::PickersSource => {}
        }
    }

    /// Row `r`'s ↺ (PLAN §1.6.1): shown on hover and on the open row;
    /// enabled, or `dim` with the reason it can't run now. None: no reset.
    pub(crate) fn reset_el(&self, r: &RowState, open: bool, p: &Palette, cx: &ViewCx) -> Option<AnyElement> {
        let op = self.reset_of(r)?;
        let (key, id) = (r.key, r.id);
        // Hidden by its colour, not drawn with opacity (design.md §5).
        let mark = |c: Hsla| {
            let at_rest = if open { c } else { transparent_black() };
            crate::glyph::reset_mark(at_rest).group_hover(ROW_GROUP, move |s| s.text_color(c))
        };
        let shown = |d: Stateful<Div>| d.flex_none();
        Some(match op {
            Reset::Run => shown(div().id(SharedString::from(format!("reset-{key}"))))
                .debug_selector(move || format!("reset {key}"))
                .cursor_pointer()
                .child(mark(p.prose))
                .on_click(cx.listener(move |this, _, _, cx| this.settings_reset(id, cx)))
                .into_any_element(),
            Reset::Off(why) => shown(div().id(SharedString::from(format!("reset-off-{key}"))))
                .debug_selector(move || format!("reset-off {key} = {why}"))
                .child(mark(p.dim))
                .into_any_element(),
        })
    }

    /// The open row's exact write line (PLAN §1.6.2, Ledger): what its value
    /// writes and where, and what its reset writes; a removal struck through
    /// ("removes the line"); a read-only daemon row's line as read, with the
    /// reason. [Copy line] copies the line.
    pub(crate) fn write_block(&self, r: &RowState, p: &Palette, cx: &ViewCx) -> Option<AnyElement> {
        let key = r.key;
        let label = |w: &'static str| mono(w, 12., p.dim).w(px(56.)).flex_none();
        let code = |what: &'static str, line: String, struck: bool| {
            let said = line.clone();
            div()
                .flex_none()
                .max_w_full()
                .px(px(4.))
                .bg(p.code)
                .debug_selector(move || format!("{what} {key} = {said}"))
                .child(mono(line, 12., p.code_fg).whitespace_normal().when(struck, |d| d.line_through()))
        };
        let removes =
            |what: &'static str| mono(REMOVES, 12., p.dim).flex_none().debug_selector(move || format!("{what} {key} = {REMOVES}"));
        let copy = |line: String| {
            div()
                .id(SharedString::from(format!("copy-line-{key}")))
                .debug_selector(move || format!("copy-line {key}"))
                .flex_none()
                .cursor_pointer()
                .child(mono("Copy line", 12., p.you))
                .on_click(move |_, _, cx: &mut App| cx.write_to_clipboard(ClipboardItem::new_string(line.clone())))
        };
        let to = |text: String| {
            let said = text.clone();
            mono(format!("to {text}"), 12., p.dim)
                .whitespace_normal()
                .min_w_0()
                .flex_1()
                .debug_selector(move || format!("write-to {key} = {said}"))
        };
        let line_row = || h_flex().w_full().min_w_0().flex_wrap().gap_x(px(8.)).gap_y(px(2.)).items_start();
        let mut out = v_flex().w_full().min_w_0().gap(px(4.)).pt(px(4.));
        match r.id.scope {
            Scope::App => {
                let k = AppKey::ALL.get(usize::from(r.id.ix)).copied()?;
                if k == AppKey::PickersSource {
                    return None;
                }
                let value = self.app_held(k, cx)?;
                let line = format!("\"{}\": {}", k.key(), value.canonical());
                let path = theme::settings_path().map(|p| crate::named::home_short(&p.to_string_lossy())).unwrap_or_default();
                out = out.child(line_row().child(label("writes")).child(code("write-line", line.clone(), false)).child(copy(line)));
                out = out.child(h_flex().w_full().min_w_0().child(div().w(px(64.)).flex_none()).child(to(path)));
                if self.reset_of(r).is_some() {
                    // The keys the reset writes: the row's own, never a width.
                    let line = format!("\"{}\": null", k.key());
                    out = out.child(line_row().child(label("reset")).child(code("reset-line", line, false)));
                }
            }
            Scope::Daemon => {
                let raw = self.daemon_raw(r);
                let (line, removal) = daemon_line(key, raw.as_ref().map(|r| r.value.as_str()));
                match (r.lock, r.section) {
                    (None, Section::Config) => {
                        // Where the dash writes: its `writePath`, else the file it read.
                        let c = self.shown_config()?;
                        let path =
                            [&c.write_path, &c.path].into_iter().find(|p| !p.is_empty()).cloned().unwrap_or_else(|| "its config".into());
                        let mut first = line_row().child(label("writes")).child(code("write-line", line.clone(), removal));
                        if removal {
                            first = first.child(removes("write-removes"));
                        }
                        out = out.child(first.child(copy(line.clone())));
                        out = out.child(
                            h_flex()
                                .w_full()
                                .min_w_0()
                                .child(div().w(px(64.)).flex_none())
                                .child(to(format!("{path} through synaps-dash"))),
                        );
                        if self.reset_of(r) == Some(Reset::Run) {
                            out = out.child(
                                line_row().child(label("reset")).child(code("reset-line", line, true)).child(removes("reset-removes")),
                            );
                        }
                    }
                    (lock, _) if r.bound == Bound::Set => {
                        let why = lock.map_or_else(|| Lock::TuiOnly.full(key, None), |l| self.lock_why(key, l));
                        let said = why.clone();
                        let first = line_row().child(label("reads")).child(code("read-line", line.clone(), false));
                        // Past 256 B only its start is here: a preview, said
                        // so, never copied as the line.
                        let first = match raw.as_ref().and_then(Raw::cut) {
                            Some(cut) => {
                                let said = cut.clone();
                                first.child(mono(cut, 12., p.dim).flex_none().debug_selector(move || format!("read-cut {key} = {said}")))
                            }
                            None => first.child(copy(line)),
                        };
                        out = out.child(first);
                        out = out.child(
                            h_flex().w_full().min_w_0().child(div().w(px(64.)).flex_none()).child(
                                mono(why, 12., p.dim)
                                    .whitespace_normal()
                                    .min_w_0()
                                    .flex_1()
                                    .debug_selector(move || format!("write-why {key} = {said}")),
                            ),
                        );
                    }
                    _ => return None,
                }
            }
            _ => return None,
        }
        Some(out.into_any_element())
    }

    /// The find's text set (a link, the chip), as typed there.
    pub(crate) fn settings_set_find(&mut self, text: String, window: &mut Window, cx: &mut Context<Self>) {
        self.settings_find.update(cx, |s, cx| s.set_value(text.clone(), window, cx));
        self.settings_find(text, cx);
    }

    /// The inventory's changes, as last built.
    pub(crate) fn settings_changes(&self) -> Changes {
        self.settings.view.borrow().as_ref().map(|v| v.inv.changes).unwrap_or_default()
    }

    /// The summary's links and notes (PLAN §1.3): `7 changed` (the Changed
    /// filter), `1 waits for next launch` (the Waiting filter, observed
    /// waits only), the rows that can't be read here, and `last saved`.
    pub(crate) fn summary_links(&self, p: &Palette, cx: &ViewCx) -> Vec<AnyElement> {
        let c = self.settings_changes();
        let sep = || mono("·", 12., p.dim).flex_none().into_any_element();
        let link = |id: &'static str, said: String, shown: String, query: &'static str| {
            div()
                .id(id)
                .debug_selector(move || format!("{id} = {said}"))
                .flex_none()
                .cursor_pointer()
                .child(mono(shown, 12., p.dim))
                .hover(|d| d.text_color(p.ink))
                .on_click(cx.listener(move |this, _, window, cx| this.settings_set_find(query.into(), window, cx)))
                .into_any_element()
        };
        let mut out =
            vec![sep(), link("settings-changed-link", format!("{} changed", c.changed), format!("{} changed", c.changed), find::CHANGED)];
        if c.waiting > 0 {
            let words = format!("{} {}", c.waiting, if c.waiting == 1 { "waits" } else { "wait" });
            out.extend([sep(), link("settings-waiting-link", words.clone(), format!("{words} for next launch"), find::WAITING)]);
        }
        if c.unread > 0 {
            let said = format!("{} rows can't be read here", c.unread);
            let s = said.clone();
            out.extend([
                sep(),
                mono(said, 12., p.dim).flex_none().debug_selector(move || format!("settings-unread = {s}")).into_any_element(),
            ]);
        }
        if let Some(at) = self.last_saved_ms() {
            let said = format!("last saved {}", crate::settings_saved::when(at, crate::settings_saved::now_ms()));
            let s = said.clone();
            out.extend([
                sep(),
                mono(said, 12., p.dim).flex_none().debug_selector(move || format!("settings-last-saved = {s}")).into_any_element(),
            ]);
        }
        out
    }

    /// The `■ Changed 7` toggle chip right of the find (PLAN §1.3): it adds
    /// `@changed` to the query, or takes it away; lit while the query holds
    /// it. In a narrow block (`compact`) its square and count alone: the
    /// field keeps its room to type.
    pub(crate) fn changed_chip(&self, compact: bool, p: &Palette, cx: &ViewCx) -> AnyElement {
        let n = self.settings_changes().changed;
        let on = self.settings.view.borrow().as_ref().is_some_and(|v| v.search.query().filter().changed);
        let chip = h_flex()
            .id("settings-changed-chip")
            .debug_selector(move || format!("settings-changed-chip = Changed {n}"))
            .h(px(28.))
            .px(px(8.))
            .gap(px(6.))
            .items_center()
            .cursor_pointer()
            .bg(crate::settings_controls::ground(p, on, crate::settings_controls::Under::Rest))
            .hover(|d| d.bg(crate::settings_controls::ground(p, on, crate::settings_controls::Under::Hover)))
            .child(div().size(px(6.)).flex_none().bg(if on { p.you_mark } else { p.dim }))
            .when(!compact, |d| d.child(mono("Changed", 12., if on { p.ink } else { p.ctl_fg })))
            .child(mono(n.to_string(), 12., p.dim))
            .on_click(cx.listener(move |this, _, window, cx| {
                // The field's own text (not the part of it searched), the
                // filter's word on or off at its end; that word has its own
                // room past the words' 256 bytes (Shady #124 P3-1).
                let typed = this.settings_find.read(cx).value().to_string();
                let text = find::with_word(&typed, find::CHANGED, !on);
                this.settings_set_find(text, window, cx);
            }));
        let lit = div().when(on, |d| d.debug_selector(|| "settings-changed-chip on".into())).child(chip);
        div().flex_none().debug_selector(|| "settings-changed-chip".into()).child(lit).into_any_element()
    }

    /// A 6 px `you_mark` square, for a scope or a tree entry with changed
    /// rows (PLAN §1.3, §1.4), at `sel`.
    pub(crate) fn changed_mark(sel: String, p: &Palette) -> Div {
        div().size(px(6.)).flex_none().bg(p.you_mark).debug_selector(move || sel)
    }
}
