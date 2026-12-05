//! The edit guard on Settings' kit inputs (settings-overhaul PLAN §3.6
//! Part 5). Each input's text is capped (the kit's validator refuses an
//! edit past it before it is recorded), and its undo history is charged
//! from the kit's own edit events and kept within a byte budget: past the
//! budget the input's history is cleared on the same input, its text,
//! caret, selection and scroll kept ([`AppView::reset_field`]), the window
//! drawn each side of it ([`AppView::reset_drawn`]). The kit offers no other
//! bound but a depth of 1,000 steps. An IME's composition is charged as it
//! is marked, preedit by preedit, as the kit keeps it
//! ([`AppView::field_marked`]). One that would pass the budget is refused on
//! the same input ([`AppView::refuse_composition`]).
//!
//! No reset replaces the input: the platform's input handler keeps the
//! input the last frame gave it until the next frame is drawn, and may call
//! it again before then, with no key dispatched between (Windows sends a
//! composition's result and the next composition string in one message,
//! gpui-pre-windows 0.3.12 events.rs:739–764, each through the handler it
//! keeps, 1469–1476). Only closing a field replaces its input (Shady #116
//! R2-B1, R3-B1).

use gpui_kit::component::input::{Input, InputEditsEvent, InputEvent, InputState};
use gpui_kit::{
    App, AppContext as _, Context, Entity, EntityInputHandler as _, Focusable as _, ParentElement as _, Styled as _, Subscription,
    WeakEntity, Window,
};

use crate::app::AppView;

/// The two short fields' caps and budgets (PLAN §3.6 Part 5's table).
pub(crate) const VALUE_CAP: usize = 4096;
pub(crate) const VALUE_BUDGET: u32 = 65_536;
pub(crate) const FIND_CAP: usize = 256;
pub(crate) const FIND_BUDGET: u32 = 16_384;

/// Under an input whose history was cleared at its budget, once.
pub(crate) const CLEARED: &str = "Undo history cleared to keep memory in bounds.";

/// Under an input whose composition was refused at its budget.
pub(crate) const COMPOSED: &str = "Composition too long to keep: taken out, and the undo history cleared. Type it in parts.";

/// An edit that replaced something, or one of several in its batch, may
/// add a `Change` and its cursor records to a step.
const STEP: u32 = 512;

/// One input's cap, budget and charge. No heap of its own.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct EditGuard {
    cap: u32,
    budget: u32,
    charge: u32,
    /// Its history was cleared to keep within the budget: the note shows.
    pub(crate) cleared: bool,
    /// A paste would have passed the cap and was refused: the note shows.
    pub(crate) refused: bool,
    /// A composition would have passed the budget and was refused: the
    /// note shows ([`AppView::refuse_composition`]).
    pub(crate) composed: bool,
    /// The text's length as last seen (bytes), and, in a composition, a
    /// hash of the text and its marked range then ([`Self::marked`]).
    seen_len: u32,
    seen_hash: u64,
    /// A composition was under way then.
    composing: bool,
    /// Tests: the resets so far ([`Self::rebuilt`]).
    #[cfg(test)]
    pub(crate) resets: u32,
}

const _: () = assert!(std::mem::size_of::<EditGuard>() <= 64);

/// What a paste does ([`EditGuard::paste`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Pasted {
    /// The kit pastes it.
    Go,
    /// The text would pass the cap: nothing applies.
    Refuse,
    /// Its charge would pass the budget: the field is reset first, so
    /// the paste itself stays undoable.
    RebuildFirst,
}

impl EditGuard {
    pub(crate) const fn new(cap: usize, budget: u32) -> EditGuard {
        EditGuard {
            cap: cap as u32,
            budget,
            charge: 0,
            cleared: false,
            refused: false,
            composed: false,
            seen_len: 0,
            seen_hash: 0,
            composing: false,
            #[cfg(test)]
            resets: 0,
        }
    }

    pub(crate) fn value() -> EditGuard {
        EditGuard::new(VALUE_CAP, VALUE_BUDGET)
    }

    pub(crate) fn find() -> EditGuard {
        EditGuard::new(FIND_CAP, FIND_BUDGET)
    }

    pub(crate) fn cap(&self) -> usize {
        self.cap as usize
    }

    #[cfg(test)]
    pub(crate) fn charge(&self) -> u32 {
        self.charge
    }

    /// One edit's charge: twice what it replaced and inserted (the kit
    /// keeps both, and either buffer can be twice its length), and
    /// [`STEP`] when it replaced something or was one of `several`.
    pub(crate) fn charge_of(replaced: usize, inserted: usize, several: bool) -> u32 {
        let text = 2 * (replaced + inserted);
        (text as u32).saturating_add(if replaced > 0 || several { STEP } else { 0 })
    }

    /// An edit event's charge added: whether the budget is passed (the
    /// field is to be reset). An undo or a redo is charged too: the
    /// event doesn't mark them, so the charge only ever overcounts.
    /// The text is `len` bytes after it. A composition's commit is one:
    /// its preedits were charged as they came ([`Self::marked`]).
    pub(crate) fn edits(&mut self, ev: &InputEditsEvent, len: usize) -> bool {
        let several = ev.edits().len() > 1;
        for (e, _) in ev.edits() {
            let replaced = e.old_end_byte.saturating_sub(e.start_byte);
            let inserted = e.new_end_byte.saturating_sub(e.start_byte);
            self.charge = self.charge.saturating_add(Self::charge_of(replaced, inserted, several));
        }
        (self.seen_len, self.composing) = (len as u32, false);
        self.charge > self.budget
    }

    /// The input notified with its text `len` bytes long and, in a
    /// composition, `marked` bytes of it marked, `look` a hash of the text
    /// and its marked range. The kit sends no edit event for a preedit,
    /// but keeps each one in the composition's transaction until it ends:
    /// the text it took out and the text it marked (gpui-base 0.9.1
    /// `replace_and_mark_text_in_range`, state.rs:4892–5033, through
    /// `push_history`, 3359–3404, into `UndoManager::record_transaction`,
    /// undo_manager.rs:100–118; one with nothing changed is not kept). Each
    /// is charged so, twice and a step for its records, as an edit is; a
    /// cancel too (an empty preedit, with no event either). Its first also
    /// keeps the whole text the composition began on, until a commit or a
    /// set value lets it go, not a cancel (`ime_original_text`, state.rs:
    /// 4961–4962, let go at 1685 and 1292): charged twice too. Whether the
    /// budget is passed.
    pub(crate) fn marked(&mut self, len: usize, marked: Option<(usize, u64)>) -> bool {
        let before = self.seen_len as usize;
        self.seen_len = len as u32;
        let (mark, look) = match marked {
            None if !self.composing => return false,
            None => (0, 0),
            Some((_, look)) if self.composing && look == self.seen_hash => return false,
            Some(m) => m,
        };
        let began = if self.composing { 0 } else { 2 * before as u32 };
        (self.seen_hash, self.composing) = (look, marked.is_some());
        let took = (before + mark).saturating_sub(len);
        self.charge = self.charge.saturating_add(Self::charge_of(took, mark, true)).saturating_add(began);
        self.charge > self.budget
    }

    /// A paste of `text` bytes over `selected` bytes, the field `after` it
    /// as its cap counts it: within the cap, and within the budget, which
    /// counts the bytes.
    pub(crate) fn paste(&self, after: usize, selected: usize, text: usize) -> Pasted {
        if after > self.cap() {
            Pasted::Refuse
        } else if self.charge.saturating_add(Self::charge_of(selected, text, false)) > self.budget {
            Pasted::RebuildFirst
        } else {
            Pasted::Go
        }
    }

    /// The input's history was cleared, its text kept: nothing charged,
    /// and no composition on it.
    pub(crate) fn rebuilt(&mut self) {
        self.charge = 0;
        self.cleared = true;
        self.composing = false;
        #[cfg(test)]
        {
            self.resets += 1;
        }
    }

    /// A composition refused, the input set back to its text before it,
    /// `len` bytes, its history cleared: nothing charged, nothing marked.
    pub(crate) fn composition_refused(&mut self, len: usize) {
        self.rebuilt();
        (self.composed, self.seen_len) = (true, len as u32);
    }

    /// A fresh input (opened, or retired empty).
    pub(crate) fn fresh(&mut self) {
        *self = EditGuard::new(self.cap(), self.budget);
    }
}

/// A hash of text `v` and its marked range (`EditGuard::marked`'s `look`).
fn look(v: &str, marked: &std::ops::Range<usize>) -> u64 {
    use std::hash::{Hash as _, Hasher as _};
    let mut h = std::hash::DefaultHasher::new();
    (v, marked).hash(&mut h);
    h.finish()
}

/// Text `v`'s byte offset at UTF-16 offset `at` (the kit's IME ranges).
fn utf16_byte(v: &str, at: usize) -> usize {
    let mut u = 0;
    for (b, c) in v.char_indices() {
        if u >= at {
            return b;
        }
        u += c.len_utf16();
    }
    v.len()
}

/// Which of Settings' two short fields.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Field {
    /// The shared value field (`settings_input`).
    Value,
    /// The find box (`settings_find`).
    Find,
}

impl Field {
    /// How the field's cap counts its text, its validator's and a paste's
    /// alike: the find, its words' bytes (the filter words have a room of
    /// their own, `settings_find::words_len`); the value, its bytes.
    pub(crate) fn measure(self) -> fn(&str) -> usize {
        match self {
            Field::Find => crate::settings_find::words_len,
            Field::Value => str::len,
        }
    }

    /// `text` pasted over `selected` of `value`: the field after it, as
    /// its cap counts it (Shady #124 R2-P3-1). The find's text is built
    /// to be measured unless its bytes pass the cap and the filter words'
    /// whole room, which no measure brings back.
    pub(crate) fn pasted(self, value: &str, selected: std::ops::Range<usize>, text: &str) -> usize {
        let bytes = value.len() - selected.len().min(value.len()) + text.len();
        if self == Field::Value || bytes > FIND_CAP + crate::settings_find::FILTER_ROOM {
            return bytes;
        }
        match (value.get(..selected.start), value.get(selected.end..)) {
            (Some(before), Some(after)) => self.measure()(&[before, text, after].concat()),
            _ => bytes,
        }
    }
}

/// The fields' inputs just replaced, drawn once more, hidden and unfocused,
/// then dropped with the frame. The kit's window state keeps the input
/// that last drew focused until that input draws unfocused
/// (`gpui-component 0.9.1 src/input/state.rs:371–394`,
/// `sync_focused_input_registry`). A field closed with its focus (Enter,
/// Esc, the tab's close) never draws again, so without this frame its
/// input, text and history would stay held.
pub(crate) fn render_retired(retired: &mut [Option<Entity<InputState>>; 2]) -> Vec<gpui_kit::Div> {
    retired
        .iter_mut()
        .filter_map(Option::take)
        .map(|old| gpui_kit::div().absolute().size_0().overflow_hidden().child(Input::new(&old).appearance(false)))
        .collect()
}

impl AppView {
    pub(crate) fn field_input(&self, f: Field) -> &Entity<InputState> {
        match f {
            Field::Value => &self.settings_input,
            Field::Find => &self.settings_find,
        }
    }

    pub(crate) fn field_guard(&mut self, f: Field) -> &mut EditGuard {
        match f {
            Field::Value => &mut self.settings_input_guard,
            Field::Find => &mut self.settings_find_guard,
        }
    }

    /// A new entity for field `f` holding `text` (capped by the kit's
    /// validator), its caret at the end and its start in view, and its
    /// subscriptions; the old one goes, with its history and its buffers.
    /// For a field opened or closed only: a reset keeps its input
    /// ([`Self::reset_field`]). Its focus, if it had it, goes to the root.
    pub(crate) fn new_field(&mut self, f: Field, text: &str, window: &mut Window, cx: &mut Context<Self>) {
        let cap = self.field_guard(f).cap();
        let old = self.field_input(f).clone();
        let focused = old.read(cx).focus_handle(cx).is_focused(window);
        let placeholder = (f == Field::Find).then_some("find a setting");
        // The find counts its words' bytes, the filter words aside.
        let len = f.measure();
        let input = cx.new(|cx| {
            let mut s = InputState::new(window, cx).validate(move |t, _| len(t) <= cap);
            if let Some(p) = placeholder {
                s = s.placeholder(p);
            }
            s.set_value(text.to_string(), window, cx);
            s
        });
        let subs = Self::field_subs(f, &input, window, cx);
        self.settings_accepted[f as usize] = text.to_string();
        match f {
            Field::Value => (self.settings_input, self.settings_input_subs) = (input, subs),
            Field::Find => (self.settings_find, self.settings_find_subs) = (input, subs),
        }
        // Not left on an input that is gone.
        if focused {
            window.focus(&self.focus, cx);
        }
        // The old input goes through one more frame (see `render_retired`).
        // Of two replaced before a frame, only the first was ever drawn, so
        // only it can be held: the second is dropped now.
        let slot = &mut self.settings_retired[f as usize];
        if slot.is_none() {
            *slot = Some(old);
        }
        cx.notify();
    }

    /// Tests: a fresh input for field `f` in its place, holding its text,
    /// focused if it was; what the old one held past it is what its history
    /// held (PLAN §4's measure).
    #[cfg(test)]
    pub(crate) fn replace_field(&mut self, f: Field, window: &mut Window, cx: &mut Context<Self>) {
        let (text, focused) = {
            let o = self.field_input(f).read(cx);
            (o.value().to_string(), o.focus_handle(cx).is_focused(window))
        };
        self.new_field(f, &text, window, cx);
        if focused {
            self.field_input(f).clone().update(cx, |s, cx| s.focus(window, cx));
        }
    }

    /// Field `f`'s subscriptions: its events, its edits charged, and its
    /// compositions charged as they are marked.
    pub(crate) fn field_subs(f: Field, input: &Entity<InputState>, window: &mut Window, cx: &mut Context<Self>) -> [Subscription; 3] {
        let events = match f {
            Field::Find => cx.subscribe_in(input, window, |this: &mut Self, input, ev: &InputEvent, _window, cx| {
                if let InputEvent::Change = ev {
                    let text = input.read(cx).value().to_string();
                    if std::mem::take(&mut this.esc_commit) {
                        this.settings_find_kept(text, cx);
                    } else {
                        this.settings_find(text, cx);
                    }
                }
            }),
            Field::Value => cx.subscribe_in(input, window, |this: &mut Self, _input, ev: &InputEvent, window, cx| match ev {
                InputEvent::PressEnter { .. } if !this.enter_is_the_picks() => {
                    this.settings_commit(cx);
                    window.focus(&this.focus, cx);
                    this.retire_value_field(window, cx);
                }
                // Clicked away: the edit is left as it was.
                InputEvent::Blur => {
                    let was = this.settings.editing.take();
                    if was.is_some() {
                        this.views_changed(cx);
                    }
                    this.retire_value_field(window, cx);
                }
                _ => {}
            }),
        };
        let edits = cx.subscribe_in(input, window, move |this: &mut Self, input, ev: &InputEditsEvent, window, cx| {
            let len = input.read(cx).text().len();
            if this.field_guard(f).edits(ev, len) {
                Self::reset_soon(f, None, window, cx);
            }
        });
        let marked = cx.observe_in(input, window, move |this: &mut Self, input, window, cx| {
            if this.field_marked(f, &input, window, cx) {
                Self::reset_soon(f, None, window, cx);
            }
        });
        [events, edits, marked]
    }

    /// Field `f`'s input notified: a composition's preedit charged as the
    /// kit keeps it ([`EditGuard::marked`]); whether the budget is passed.
    /// Out of a composition, its text is what a composition refused goes
    /// back to ([`Self::refuse_composition`]), kept when it changed.
    fn field_marked(&mut self, f: Field, input: &Entity<InputState>, window: &mut Window, cx: &mut Context<Self>) -> bool {
        // A field replaced since: its old input is not this field's.
        if self.field_input(f) != input {
            return false;
        }
        let marked = input.update(cx, |s, cx| s.marked_text_range(window, cx));
        let s = input.read(cx);
        let len = s.text().len();
        if marked.is_none() && s.text() != &self.settings_accepted[f as usize] {
            self.settings_accepted[f as usize] = s.value().to_string();
        }
        let composition = marked.map(|m| {
            let v = s.value();
            let bytes = utf16_byte(&v, m.end) - utf16_byte(&v, m.start);
            (bytes, look(&v, &m))
        });
        self.field_guard(f).marked(len, composition)
    }

    /// Field `f`'s reset ([`Self::reset_drawn`]), and then `paste` made on
    /// it, deferred out of the handler that asked (the input's own, or a
    /// paste's). Deferred, it still runs before the update that asked
    /// returns (gpui-pre 0.3.12 `App::flush_effects` runs each
    /// `Effect::Defer` as it comes, app.rs:2162–2164), so before the
    /// platform's next call; and out of every view's update, so the window
    /// can be drawn.
    fn reset_soon(f: Field, paste: Option<String>, window: &mut Window, cx: &mut Context<Self>) {
        let (view, handle) = (cx.weak_entity(), window.window_handle());
        cx.defer(move |cx| {
            handle.update(cx, |_, window, cx| Self::reset_drawn(&view, f, paste, window, cx)).ok();
        });
    }

    /// Field `f` reset ([`Self::reset_field`]) with the window drawn each
    /// side of it, so the reset changes no view (Shady #116 R4-B1). The
    /// kit applies a scroll set on an input over its caret follow at the
    /// next layout, and lets it go only at paint (gpui-base 0.9.1
    /// element.rs:1057–1059, 3744; `set_scroll_offset`, state.rs:3547–3549;
    /// `set_value`'s own, 1412–1419). Drawn first, the edit that passed the
    /// budget (if one did) is laid out and its caret followed, so the scroll
    /// the reset sets back is the view the edit gave. Drawn after, that
    /// scroll is applied and let go, so the next edit's caret follow (the
    /// platform's next call's, or `paste`, made on the reset field as the
    /// kit makes one, one atomic edit over the selection kept) is measured
    /// on its own layout, as an ordinary edit's is. Both are frames GPUI
    /// would draw: one key's dispatch draws a window that needs it first
    /// (gpui-pre 0.3.12 window.rs:6293–6296), and each is presented only if
    /// it is still the last when the platform asks.
    fn reset_drawn(view: &WeakEntity<Self>, f: Field, paste: Option<String>, window: &mut Window, cx: &mut App) {
        window.draw(cx).clear(cx);
        if view.update(cx, |this, cx| this.reset_field(f, window, cx)).is_err() {
            return;
        }
        window.draw(cx).clear(cx);
        if let Some(text) = paste {
            view.update(cx, |this, cx| this.field_input(f).clone().update(cx, |s, cx| s.replace(text, window, cx))).ok();
        }
    }

    /// Field `f` at its budget: its history cleared on the same input, its
    /// text, caret, selection and scroll kept; mid composition, the
    /// composition refused instead ([`Self::refuse_composition`]). The kit's
    /// `set_value` clears the history (gpui-base 0.9.1 state.rs:1281–1303:
    /// `UndoManager::clear`, undo_manager.rs:332–339, its pending
    /// composition too, and `ime_original_text`) and puts the caret at the
    /// end and the start in view; the caret and selection are set back after
    /// it, and the scroll as the last frame drew it ([`Self::reset_drawn`]).
    /// `UndoManager::clear` empties the two stacks with `Vec::clear`, which
    /// keeps their slots: each keeps the most it has held since the input
    /// was made (at most 1,024 for the kit's depth of 1,000), until the
    /// field closes (Shady #116 R4-B2; PR body, interpretation 7).
    pub(crate) fn reset_field(&mut self, f: Field, window: &mut Window, cx: &mut Context<Self>) {
        let input = self.field_input(f).clone();
        if let Some(m16) = input.update(cx, |s, cx| s.marked_text_range(window, cx)) {
            self.refuse_composition(f, m16, window, cx);
            return;
        }
        let text = input.update(cx, |s, cx| {
            let (text, sel, reversed, scroll) = (s.value().to_string(), s.selected_range(), s.is_selection_reversed(), s.scroll_offset());
            s.set_value(text.clone(), window, cx);
            s.set_selected_range_with_direction(sel, reversed, cx);
            s.set_scroll_offset(scroll, cx);
            text
        });
        let g = self.field_guard(f);
        g.rebuilt();
        g.seen_len = text.len() as u32;
        self.settings_accepted[f as usize] = text;
        self.views_changed(cx);
    }

    /// The composition under way on field `f` (marked over `m16`, UTF-16)
    /// refused at the budget, on the same input (see the module's note; an
    /// input put in its place would miss the next preedit or the commit,
    /// Shady #116 R2-B1; gpui-pre 0.3.12 window.rs:5633–5655). The input
    /// goes back to its text before the composition, which ends it and
    /// clears the kit's history, its pending composition too (gpui-base
    /// 0.9.1 `set_value`, state.rs; `UndoManager::clear`, undo_manager.rs:
    /// 332–336), and its note says why. Its caret goes where the composition
    /// began, and is in view: the kit's `set_value` puts the start in view
    /// over any caret follow at the next frame, and the caret's move after
    /// it puts the caret in view in its place, measured on the input's last
    /// layout, right at that offset since the text before it is the same
    /// (`move_to`, movement.rs:62–95, through `scroll_to_with_padding`).
    /// The platform's next preedit starts a composition there, its history
    /// empty.
    fn refuse_composition(&mut self, f: Field, m16: std::ops::Range<usize>, window: &mut Window, cx: &mut Context<Self>) {
        let input = self.field_input(f).clone();
        let back = self.settings_accepted[f as usize].clone();
        let mut at = utf16_byte(&input.read(cx).value(), m16.start);
        at = at.min(back.len());
        while !back.is_char_boundary(at) {
            at -= 1;
        }
        input.update(cx, |s, cx| {
            s.set_value(back.clone(), window, cx);
            s.set_selected_range(at..at, cx);
        });
        self.field_guard(f).composition_refused(back.len());
        self.views_changed(cx);
    }

    /// The value field closed (a commit, Esc, a blur, the tab's close): an
    /// empty one in its place, deferred out of its own handlers.
    pub(crate) fn retire_value_field(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        cx.defer_in(window, |this, window, cx| {
            if this.settings.editing.is_none() {
                this.new_field(Field::Value, "", window, cx);
                this.settings_input_guard.fresh();
            }
        });
    }

    /// The Settings tab is gone: both fields replaced by empty ones (their
    /// text, history and buffers go with the old entities), unless they
    /// are fresh already. A Settings tab in any pane keeps them (a split's
    /// other pane may show it while this one has the focus).
    pub(crate) fn settings_tab_closed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.open_in_a_pane(crate::tabs::Kind::Settings) {
            return;
        }
        for f in [Field::Value, Field::Find] {
            let g = *self.field_guard(f);
            let used = g != EditGuard::new(g.cap(), self.field_budget(f)) || !self.field_input(f).read(cx).value().is_empty();
            if used {
                self.settings.editing = None;
                self.new_field(f, "", window, cx);
                self.field_guard(f).fresh();
            }
        }
        self.settings_find(String::new(), cx);
    }

    fn field_budget(&self, f: Field) -> u32 {
        match f {
            Field::Value => VALUE_BUDGET,
            Field::Find => FIND_BUDGET,
        }
    }

    /// A paste into field `f`, before the kit's (capture phase): refused
    /// whole past the cap; past the budget, the field reset first and the
    /// paste then made on it.
    pub(crate) fn field_paste(&mut self, f: Field, window: &mut Window, cx: &mut Context<Self>) {
        let Some(text) = cx.read_from_clipboard().and_then(|c| c.text()) else { return };
        // A single-line input drops the newlines.
        let text: String = text.chars().filter(|c| !matches!(c, '\n' | '\r')).collect();
        // Its cap as its validator counts it (the find's filter words have
        // their own room); its budget, the bytes.
        let (after, sel) = {
            let s = self.field_input(f).read(cx);
            (f.pasted(&s.value(), s.selected_range(), &text), s.selected_range().len())
        };
        match self.field_guard(f).paste(after, sel, text.len()) {
            Pasted::Go => {}
            Pasted::Refuse => {
                self.field_guard(f).refused = true;
                cx.stop_propagation();
                self.views_changed(cx);
            }
            Pasted::RebuildFirst => {
                // Reset on the same input, then the paste made on it, its
                // caret followed on the pasted text's layout (Shady #116 B2,
                // R4-B1; see `reset_drawn`).
                cx.stop_propagation();
                Self::reset_soon(f, Some(text), window, cx);
            }
        }
    }

    /// The line under field `f`: a paste refused, or its history cleared.
    pub(crate) fn field_note(&self, f: Field) -> Option<String> {
        let g = match f {
            Field::Value => &self.settings_input_guard,
            Field::Find => &self.settings_find_guard,
        };
        if g.refused {
            Some(format!("Not pasted: this field takes at most {} bytes.", crate::usage::thousands(g.cap() as u64)))
        } else if g.composed {
            Some(COMPOSED.to_string())
        } else {
            g.cleared.then(|| CLEARED.to_string())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The charge of each kind of edit, and each budget at its cap.
    #[test]
    fn an_edits_charge_is_its_text_twice_and_its_step() {
        assert_eq!(EditGuard::charge_of(0, 1, false), 2, "a lone insertion: no step (a typing run's)");
        assert_eq!(EditGuard::charge_of(4096, 4096, false), 16_896, "a replacement at the value field's cap");
        assert_eq!(EditGuard::charge_of(256, 256, false), 1_536, "and at the find field's");
        assert_eq!(EditGuard::charge_of(10, 0, false), 532, "a deletion");
        assert_eq!(2 * EditGuard::charge_of(0, 1, true), 1_028, "a batch of two insertions");
        for (mut g, at_cap, fits) in [(EditGuard::value(), 16_896, 3), (EditGuard::find(), 1_536, 10)] {
            let budget = if g.cap() == VALUE_CAP { VALUE_BUDGET } else { FIND_BUDGET };
            assert!(fits * at_cap <= budget, "{fits} replacements at the cap fit");
            assert!((fits + 1) * at_cap > budget, "one more passes");
            let full = g.cap();
            assert_eq!(g.paste(full, full, full), Pasted::Go, "a whole replacement");
            assert_eq!(g.paste(full + 1, 0, 1), Pasted::Refuse, "one byte past the cap");
            assert_eq!(g.paste(full, 0, 1), Pasted::Go, "at the cap");
            for _ in 0..fits {
                g.charge += at_cap;
            }
            assert_eq!(g.paste(full, full, full), Pasted::RebuildFirst, "past the budget: rebuilt first");
            g.rebuilt();
            assert_eq!((g.charge(), g.cleared), (0, true));
            g.fresh();
            assert_eq!((g.charge(), g.cleared, g.refused), (0, false, false));
        }
    }
}
