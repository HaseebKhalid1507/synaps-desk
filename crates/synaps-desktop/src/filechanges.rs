//! A file tab's Changes (DESIGN §7.6) and its last change's marks (§8,
//! D9), on screen. What they are is [`crate::changes`] and
//! [`crate::diff`] (no GPUI); what each holds is view state in the
//! window's [`ViewCache`] ([`Extra`]), made by a job of the window's work
//! budget, one at a time, off the UI thread.
//!
//! - **Changes:** the heading, then every call on the path as the desk saw
//!   it, a line each; the body of each entry on screen, asked for when it
//!   is (never for one off screen), drawn when made.
//! - **Marks:** a tab's last change (another text than it showed) marked
//!   on its rows: from the edit for a projection on what it showed (no
//!   diff runs), else the bounded diff. A wash eases out over [`WASH`]
//!   (static when motion is reduced or off); the marks stay until the next
//!   change or Mark seen. A caption chip steps to the next change; the
//!   view never scrolls by itself, and holds its top line where a change
//!   moved it. The earlier version not kept: no marks, and it says so.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use gpui_kit::component::h_flex;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::app::{AppView, mono};
use crate::changes::{self, Body, Made, Mark};
use crate::diff::{self, Diff, Side};
use crate::filetext;
use crate::fileview::{CHANGING, FileWords};
use crate::fonts::{self, TextPx as _};
use crate::openfiles::{Change, Look, Now};
use crate::tabs::{FileMode, FileTab};
use crate::theme::{Metrics, Palette};
use crate::viewcache::{Extra, FileJob, Got, ViewCache, ViewKey};
use crate::wirefiles::{self, Content, Entry, FileView, PathKey, SourceStore, Whole};
use crate::work::Job;

/// A change's wash eases out over this (through motion).
pub(crate) const WASH: Duration = Duration::from_millis(1200);

/// What a queued job makes beside its key.
#[derive(Clone, Debug)]
pub(crate) enum Making {
    /// An entry's body: its tool, its input's whole length (an excerpt's
    /// more than kept), and the path (a multi_edit's ops for it).
    Body { tool: &'static str, len: usize, cwd: Arc<str>, key: PathKey },
    /// A diff (its key says what of).
    Diff,
}

/// A tab's marks this frame (its Source rows read them).
#[derive(Clone, Debug, Default)]
pub(crate) struct MarksNow {
    /// Its last change's diff, made.
    pub(crate) diff: Option<Arc<Diff>>,
    /// Its key: what the wash is of.
    pub(crate) of: Option<Extra>,
    /// The source the change was from (its top line maps from it).
    pub(crate) from: Option<wirefiles::SourceId>,
    /// Its diff is on its way.
    pub(crate) pending: bool,
}

/// Changes' and marks' state that isn't the tabs' (GPUI's).
#[derive(Default)]
pub(crate) struct ChangesViews {
    /// Each tab's Changes scroll.
    scroll: HashMap<u64, UniformListScrollHandle>,
    /// What each queued job makes.
    pub(crate) making: HashMap<Extra, Making>,
    /// The bodies each tab asked for, kept while it's open and their
    /// entries are its path's (let go of for room, off screen first).
    bodies: HashMap<u64, HashSet<Extra>>,
    /// Each tab's marks' diff (its last change's, Source).
    marking: HashMap<u64, Extra>,
    /// The extras drawn this frame (let go of last, §9.1).
    drawn: HashSet<Extra>,
    /// Each tab's marks this frame.
    now: HashMap<u64, MarksNow>,
    /// Each tab's wash: of which change, since when.
    washes: HashMap<u64, (Extra, Instant)>,
    /// Each tab's top row as last drawn, and in which view.
    tops: HashMap<u64, (ViewKey, usize)>,
    /// Jobs started making something (tests).
    pub(crate) made: u64,
}

impl ChangesViews {
    /// A frame's file tabs: what no open tab draws (and what's made of
    /// sources let go of) goes; what's on screen goes last.
    pub(crate) fn frame(&mut self, tabs: &[(u64, bool)], views: &mut ViewCache, store: &SourceStore) {
        let open = |t: &u64| tabs.iter().any(|(id, _)| id == t);
        self.bodies.retain(|t, _| open(t));
        self.marking.retain(|t, _| open(t));
        self.scroll.retain(|t, _| open(t));
        self.now.retain(|t, _| open(t));
        self.washes.retain(|t, _| open(t));
        self.tops.retain(|t, _| open(t));
        let used: HashSet<Extra> = self.bodies.values().flatten().chain(self.marking.values()).copied().collect();
        views.retain_extras(|x| used.contains(x) && x.sources().all(|s| store.contains(s)));
        views.set_shown_extras(std::mem::take(&mut self.drawn));
    }

    /// Tab `tab` is drawn afresh: its marks are found again (none, unless
    /// it shows them this frame).
    pub(crate) fn begin(&mut self, tab: u64) {
        self.marking.remove(&tab);
    }

    /// Tab `tab`'s marks are found again.
    pub(crate) fn unmark(&mut self, tab: u64) {
        self.now.remove(&tab);
    }

    /// Tab `tab` marks its rows with diff `x` this frame.
    fn marks_with(&mut self, tab: u64, x: Extra) {
        self.marking.insert(tab, x);
        self.drawn.insert(x);
    }

    /// Tab `tab` draws body `x` this frame (asked for, or held).
    fn draws(&mut self, tab: u64, x: Extra) {
        self.bodies.entry(tab).or_default().insert(x);
        self.drawn.insert(x);
    }

    /// Tab `tab`'s bodies: only those of its path's entries (`keys`).
    fn bodies_of(&mut self, tab: u64, keys: &HashSet<Extra>) {
        if let Some(b) = self.bodies.get_mut(&tab) {
            b.retain(|x| keys.contains(x));
        }
    }

    /// Tab `tab`'s marks this frame.
    pub(crate) fn marks(&self, tab: u64) -> Option<&MarksNow> {
        self.now.get(&tab)
    }

    /// Tab `tab`'s top row as last drawn.
    pub(crate) fn top(&self, tab: u64) -> Option<usize> {
        self.tops.get(&tab).map(|t| t.1)
    }

    /// Tab `tab` was moved to row `row` (its view the same).
    pub(crate) fn moved(&mut self, tab: u64, row: usize) {
        if let Some(t) = self.tops.get_mut(&tab) {
            t.1 = row;
        }
    }
}

/// `w`'s side of `parts` (its source's).
fn side<'a>(w: &Whole, parts: &'a [Arc<str>]) -> Side<'a> {
    let text = parts.first().and_then(|t| t.get(w.bytes.0..w.bytes.1)).unwrap_or("");
    if w.numbered { Side::numbered(text) } else { Side::whole(text) }
}

/// A tab's last change's words when it can't be marked (§8): `changed at
/// 14:05 (no highlight: …)`.
pub(crate) fn unmarked(c: &Change, why: &str, clock: wirefiles::Clock<'_>) -> String {
    let at = c.to.at.as_deref().and_then(clock).map(|t| format!(" at {t}")).unwrap_or_default();
    format!("changed{at} (no highlight: {why})")
}

/// Why a change has no marks: its earlier version isn't kept.
pub(crate) const EARLIER_NOT_KEPT: &str = "the earlier version isn't kept";
/// Why a change has no marks: a version of it is only part of the file.
pub(crate) const ONLY_PART: &str = "only part of a version is here";
/// Why a change has no marks: no room for its diff.
pub(crate) const NO_ROOM_FOR_MARKS: &str = "no room for it with the other open files";
/// Changes' line for an entry whose body has no room.
pub(crate) const BODY_NO_ROOM: &str = "not shown: no room for it with the other open files";
/// Changes' line for an entry whose body is on its way.
pub(crate) const BODY_WAIT: &str = "…";

/// What a Changes row shows.
#[derive(Clone, Debug)]
enum Below {
    /// None: a read, an attempt.
    Nothing,
    Rows(Arc<Body>),
    Note(SharedString),
}

/// A tab's Changes as rows: each entry's line, then its body's rows (or
/// a line saying why there are none).
#[derive(Clone)]
pub(crate) struct ChangesRows {
    entries: Arc<FileView>,
    heads: Vec<SharedString>,
    below: Vec<Below>,
    /// Where each entry's rows are.
    starts: changes::Starts,
}

impl ChangesRows {
    fn new(entries: Arc<FileView>, heads: Vec<SharedString>, below: Vec<Below>) -> Self {
        let starts = changes::Starts::new(below.iter().map(|b| match b {
            Below::Nothing => 0,
            Below::Rows(body) => body.rows.len(),
            Below::Note(_) => 1,
        }));
        ChangesRows { entries, heads, below, starts }
    }

    /// Row `ix`: its entry, and its row in it (0: the entry's line).
    fn at(&self, ix: usize) -> Option<(usize, usize)> {
        self.starts.at(ix)
    }

    /// Row `ix` as text (tests: what it says, its mark as a sign).
    #[cfg(test)]
    pub(crate) fn text(&self, ix: usize) -> Option<String> {
        let (k, i) = self.at(ix)?;
        if i == 0 {
            return Some(self.heads[k].to_string());
        }
        Some(match &self.below[k] {
            Below::Rows(b) => {
                let r = &b.rows[i - 1];
                let sign = match r.mark {
                    Mark::Same => "  ",
                    Mark::Gone => "− ",
                    Mark::Added => "+ ",
                    Mark::Note => "· ",
                };
                format!("{sign}{}", r.text)
            }
            Below::Note(n) => format!("· {n}"),
            Below::Nothing => String::new(),
        })
    }

    pub(crate) fn len(&self) -> usize {
        self.starts.rows()
    }

    fn row(&self, ix: usize, row_h: f32, size: f32, meta: f32, p: &[Hsla; 8]) -> AnyElement {
        let [ink, dim, ok, err, add_bg, del_bg, chrome, fg] = *p;
        let base = h_flex().h(px(row_h)).w_full().flex_none().whitespace_nowrap().overflow_hidden();
        let Some((k, i)) = self.at(ix) else { return base.into_any_element() };
        if i == 0 {
            let head = self.heads[k].clone();
            let ink = if self.entries.entries.get(k).is_some_and(|e| e.tool == "read") { dim } else { ink };
            return base
                .px(px(16.))
                .bg(chrome)
                .debug_selector(move || format!("changes-entry {k}"))
                .child(mono(head, meta, ink).min_w_0().overflow_hidden().text_ellipsis())
                .into_any_element();
        }
        // Controls, bidi marks and tabs drawn visibly, a cut line's rest
        // counted (the source view's way).
        let (sign, sign_ink, bg, d) = match &self.below[k] {
            Below::Rows(b) => {
                let r = &b.rows[i - 1];
                match r.mark {
                    Mark::Same => (" ", dim, None, r.drawn()),
                    Mark::Gone => ("−", err, Some(del_bg), r.drawn()),
                    Mark::Added => ("+", ok, Some(add_bg), r.drawn()),
                    Mark::Note => ("", dim, None, r.drawn()),
                }
            }
            Below::Note(n) => ("", dim, None, filetext::styled(n, &[])),
            Below::Nothing => return base.into_any_element(),
        };
        let note = sign.is_empty();
        base.when_some(bg, |b, bg| b.bg(bg))
            .debug_selector(move || format!("changes-line {k} {i}"))
            .child(
                div()
                    .w(px(32.))
                    .flex_none()
                    .flex()
                    .justify_center()
                    .text_color(sign_ink)
                    .font_family(fonts::MONO)
                    .text_px(size)
                    .child(sign),
            )
            .child(if note {
                mono(d.text, meta, dim).flex_none().into_any_element()
            } else {
                div().flex_none().font_family(fonts::MONO).text_px(size).text_color(fg).child(d.text).into_any_element()
            })
            .into_any_element()
    }
}

impl AppView {
    /// Ask for `x` to be made (its view state `estimate`, its work
    /// `scratch`), unless it's held: its job queued (the frame's pump
    /// starts it).
    fn ask_make(&mut self, x: Extra, estimate: usize, scratch: usize, making: Making) {
        let of = &mut self.model.open_files;
        if of.views.ask(x, estimate) {
            of.wire.work.queue(FileJob::Make(x), scratch);
            self.file_views.changes.making.insert(x, making);
        }
    }

    /// Start making `x` (its work `budget` reserved): its sources
    /// borrowed until it lands. `false`: nothing to make it from (its
    /// reservation given back).
    pub(crate) fn start_make(&mut self, x: Extra, budget: Job, cx: &Context<Self>) -> bool {
        let of = &mut self.model.open_files;
        let sources: Vec<wirefiles::SourceId> = x.sources().collect();
        // No longer asked for, or its text let go of since: its
        // reservations given back.
        let making = self.file_views.changes.making.remove(&x);
        let Some((making, parts)) = making.and_then(|m| Some((m, of.wire.store.borrow_all(&sources)?))) else {
            of.wire.work.done(&FileJob::Make(x), budget);
            of.views.forget(x);
            return false;
        };
        let stop = Arc::new(AtomicBool::new(false));
        let fv = &mut self.file_views;
        fv.running = Some((FileJob::Make(x), stop.clone()));
        fv.changes.made += 1;
        cx.spawn(async move |this, cx| {
            let got = cx
                .background_spawn(async move {
                    let stop = || stop.load(Ordering::Relaxed);
                    let deadline = Instant::now() + diff::DIFF_DEADLINE;
                    let got = match (x, making) {
                        (Extra::Diff(a, b), _) => diff::diff(side(&a, &parts[0]), side(&b, &parts[1]), deadline, &stop).map(|d| {
                            let n = d.bytes();
                            (Got::Diff(Arc::new(d)), n)
                        }),
                        (Extra::Body { prev, .. }, Making::Body { tool, len, cwd, key }) => {
                            let input = &parts[0];
                            let first = input.first().map_or("", |t| &**t);
                            let made = match tool {
                                "edit" => Made::Edit { old: first, new: input.get(1).map_or("", |t| &**t) },
                                "write" => Made::Write { content: first, len, prev: prev.map(|w| side(&w, &parts[1])) },
                                "multi_edit" => Made::Ops { json: first, cwd: &cwd, key: &key },
                                _ => Made::Shell { command: first, len },
                            };
                            changes::body(made, deadline, &stop).map(|b| {
                                let n = b.bytes();
                                (Got::Body(Arc::new(b)), n)
                            })
                        }
                        (Extra::Body { .. }, Making::Diff) => None,
                    };
                    drop(parts);
                    got
                })
                .await;
            let _ = this.update(cx, |v, cx| {
                let of = &mut v.model.open_files;
                for s in &sources {
                    of.wire.store.give_back(*s);
                }
                of.wire.work.done(&FileJob::Make(x), budget);
                // Kept if still asked for (a late one's dropped).
                if let Some((got, bytes)) = got {
                    of.views.got(x, got, bytes);
                }
                v.file_views.running = None;
                v.file_pump(cx);
                // The burst's last job (Markdown's too): a trim.
                if !v.files_busy() {
                    v.decode_ended(cx);
                }
                cx.notify();
            });
        })
        .detach();
        true
    }

    /// Tab `tab`'s last change's marks (Source), asked for if need be:
    /// what its rows draw, and its words when it can't be marked.
    pub(crate) fn file_marks(&mut self, tab: u64, look: &Look, clock: wirefiles::Clock<'_>) -> Option<String> {
        let c = look.change.as_ref()?;
        let store = &self.model.open_files.wire.store;
        let from = c.from.whole().filter(|w| store.contains(w.source));
        let kept = matches!(c.from.content, wirefiles::Content::Kept(id) if store.contains(id));
        let Some(from) = from else { return Some(unmarked(c, if kept { ONLY_PART } else { EARLIER_NOT_KEPT }, clock)) };
        let Some(to) = c.to.whole() else { return Some(unmarked(c, ONLY_PART, clock)) };
        let x = Extra::Diff(from, to);
        let views = &mut self.model.open_files.views;
        // A projection on the very text it showed: its change is its
        // edit's (§8). (Only a projection has its edit's region; the calls
        // it's from aren't proof of the text, Shady #180 R180-04b.)
        let edit = c.to.edit.as_ref().filter(|(on, _)| *on == from).map(|(_, h)| h.clone());
        let mut now = MarksNow { of: Some(x), from: Some(from.source), ..Default::default() };
        match views.extra(x) {
            Some(Got::Diff(d)) => now.diff = Some(d),
            Some(Got::Pending) => now.pending = true,
            Some(Got::NoRoom) => {
                self.file_views.changes.marks_with(tab, x);
                return Some(unmarked(c, NO_ROOM_FOR_MARKS, clock));
            }
            Some(Got::Body(_)) => {}
            None => match edit {
                Some(h) => {
                    let d = Diff { hunks: vec![h], block: false };
                    let n = d.bytes();
                    if views.put(x, Got::Diff(Arc::new(d)), n)
                        && let Some(Got::Diff(d)) = views.extra(x)
                    {
                        now.diff = Some(d);
                    }
                }
                None => {
                    let (est, scratch) = diff::asks(from.len(), to.len());
                    now.pending = true;
                    self.ask_make(x, est, scratch, Making::Diff);
                    if matches!(self.model.open_files.views.extra(x), Some(Got::NoRoom)) {
                        now.pending = false;
                    }
                }
            },
        }
        self.file_views.changes.marks_with(tab, x);
        self.file_views.changes.now.insert(tab, now);
        None
    }

    /// Tab `tab`'s wash (1 → 0 over [`WASH`], eased out) for its change
    /// `x`: begun when its marks are first drawn; 0 when motion is reduced
    /// or off (the marks static).
    pub(crate) fn wash(&mut self, tab: u64, x: Extra) -> f32 {
        let fx = self.fx.clone();
        if fx.level() != crate::motion::Level::Full {
            return 0.;
        }
        let since = match self.file_views.changes.washes.get(&tab) {
            Some((was, at)) if *was == x => *at,
            _ => {
                let at = fx.now();
                self.file_views.changes.washes.insert(tab, (x, at));
                at
            }
        };
        1. - fx.shot(Some(since), Duration::ZERO, WASH, &crate::motion::ease::OUT, crate::motion::Kind::Decay)
    }

    /// Tab `tab`'s top row is `top` in view `key` (drawn): where it moves
    /// to if its view just changed to its last change's (its top line
    /// mapped through the change), else `top`.
    pub(crate) fn hold_top(&mut self, tab: u64, key: ViewKey, top: usize) -> Option<usize> {
        let ch = &mut self.file_views.changes;
        let now = ch.now.get(&tab).cloned().unwrap_or_default();
        match ch.tops.get(&tab).copied() {
            Some((was, old)) if was != key && Some(was.source) == now.from => {
                if let Some(d) = &now.diff {
                    let to = d.map_line(old as u32) as usize;
                    ch.tops.insert(tab, (key, to));
                    return Some(to);
                }
                // Its diff on its way: hold the old place until it lands.
                if !now.pending {
                    ch.tops.insert(tab, (key, top));
                }
                None
            }
            _ => {
                ch.tops.insert(tab, (key, top));
                None
            }
        }
    }

    /// File tab `tab`'s view steps to its next change (the caption's chip).
    pub(crate) fn step_mark(&mut self, tab: u64) {
        let Some(scroll) = self.file_views.scroll.get(&tab).cloned() else { return };
        // At its end (a change below can't come to the top): the first again.
        let top = if scroll.is_scrolled_to_end() == Some(true) { usize::MAX } else { self.file_views.changes.top(tab).unwrap_or(0) };
        if let Some(row) = self.next_mark(tab, top) {
            scroll.scroll_to_item_strict(row, ScrollStrategy::Top);
            self.file_views.changes.moved(tab, row);
        }
    }

    /// A FILES row's file (§5): Source if it has content, else Changes.
    pub(crate) fn open_listed(&mut self, session: &str, raw: &str, own: bool, cx: &mut Context<Self>) -> bool {
        let Some((mut tab, label)) = self.file_tab_for(session, raw, own, None) else { return false };
        let Some(key) = tab.path().cloned() else { return false };
        let walk = self.model.open_files.walk(&tab.lineage, &key);
        if !walk.newest().is_some_and(|v| matches!(v.content, Content::Kept(_) | Content::Empty)) {
            tab.mode = FileMode::Changes;
        }
        if self.model.tabs.open_file(tab, &label) {
            self.model.rail_gen += 1;
            self.reconcile(None);
        }
        cx.notify();
        true
    }

    /// What a tab in Changes says: the heading (§7.6), how many calls, a
    /// change under way; its lineage gone, that.
    pub(crate) fn changes_words(&mut self, look: &Look) -> FileWords {
        let mut lines = vec![crate::changes::HEADING.to_string()];
        match look.now {
            Now::Closed => lines.push(wirefiles::EVICTED.into()),
            Now::Replaced => lines.push(wirefiles::NOT_KEPT_HISTORY.into()),
            Now::Current if look.walk.entries.is_empty() => lines.push(wirefiles::NOT_ON_WIRE.into()),
            Now::Current => {}
        }
        let n = look.walk.entries.len();
        let mut says = match n {
            0 => String::new(),
            1 => "1 call".into(),
            n => format!("{} calls", filetext::grouped(n as u64)),
        };
        if look.changing {
            says = if says.is_empty() { CHANGING.into() } else { format!("{says} · {CHANGING}") };
        }
        let raw_ok = look.version.as_ref().is_some_and(|v| matches!(v.content, Content::Kept(_)));
        FileWords {
            says,
            lines,
            body: None,
            raw_ok,
            marks: None,
            walk: Some(look.walk.clone()),
            shows: FileMode::Changes,
            open: None,
            card: None,
        }
    }

    /// A tab's caption chip for its last change's marks (`d`): how many,
    /// a click to the next; and Mark seen.
    pub(crate) fn marks_chip(&self, tab: u64, d: &Diff, p: &Palette, m: &Metrics, cx: &Context<Self>) -> Div {
        let words = d.says();
        h_flex()
            .flex_none()
            .gap(px(10.))
            .child(
                mono(words, m.meta, p.ok_o).id("file-next-change").cursor_pointer().debug_selector(|| "file-next-change".into()).on_click(
                    cx.listener(move |this, _: &ClickEvent, _, cx| {
                        cx.stop_propagation();
                        this.step_mark(tab);
                        cx.notify();
                    }),
                ),
            )
            .child(
                mono("Mark seen", m.meta, p.dim).id("file-mark-seen").cursor_pointer().debug_selector(|| "file-mark-seen".into()).on_click(
                    cx.listener(move |this, _: &ClickEvent, _, cx| {
                        cx.stop_propagation();
                        this.mark_seen(tab);
                        cx.notify();
                    }),
                ),
            )
    }

    /// Mark seen: tab `tab`'s marks go.
    pub(crate) fn mark_seen(&mut self, tab: u64) {
        self.model.open_files.seen(tab);
        self.file_views.changes.now.remove(&tab);
        self.file_views.changes.washes.remove(&tab);
    }

    /// The row of tab `tab`'s next change below `top` (the first again
    /// past the last).
    pub(crate) fn next_mark(&self, tab: u64, top: usize) -> Option<usize> {
        self.file_views.changes.now.get(&tab)?.diff.as_ref()?.next(top)
    }

    /// Tab `tab`'s Changes as rows (`walk`: its path's), its bodies on
    /// screen asked for (`shown`: the rows on screen; none: all, tests).
    pub(crate) fn changes_rows(
        &mut self,
        tab: u64,
        f: &FileTab,
        walk: Arc<FileView>,
        shown: Option<std::ops::Range<usize>>,
        clock: wirefiles::Clock<'_>,
    ) -> ChangesRows {
        let cwd = self.model.open_files.cwd(&f.lineage.session).unwrap_or_default();
        let heads: Vec<SharedString> = walk.entries.iter().map(|e| changes::header(e, clock).into()).collect();
        // First what's held, to know where each entry's rows are.
        // A document's tab has no path, and no calls on one.
        let path = f.path().cloned();
        let keys: Vec<Option<Extra>> = walk.entries.iter().map(|e| path.as_ref().and_then(|k| self.body_key(e, k))).collect();
        // Bodies of entries no longer its path's (its lineage replaced, their
        // text let go of) go at the frame's end.
        self.file_views.changes.bodies_of(tab, &keys.iter().flatten().copied().collect());
        let below = |v: &mut Self| -> Vec<Below> {
            let store = &v.model.open_files.wire.store;
            walk.entries
                .iter()
                .zip(&keys)
                .map(|(e, x)| {
                    if let Some(line) = changes::input_line(e, |id| store.contains(id)) {
                        return Below::Note(line.into());
                    }
                    match x.and_then(|x| v.model.open_files.views.peek(x)) {
                        _ if x.is_none() => Below::Nothing,
                        Some(Got::Body(b)) => Below::Rows(b),
                        Some(Got::NoRoom) => Below::Note(BODY_NO_ROOM.into()),
                        // Asked for (or not yet: it is when on screen).
                        _ => Below::Note(BODY_WAIT.into()),
                    }
                })
                .collect()
        };
        let rows = ChangesRows::new(walk.clone(), heads.clone(), below(self));
        // The entries on screen: their bodies asked for, drawn.
        let on: Vec<usize> = match shown {
            Some(r) => rows.starts.on(r).collect(),
            None => (0..walk.entries.len()).collect(),
        };
        let mut asked = false;
        for k in on {
            let (e, Some(x), Some(key)) = (&walk.entries[k], keys[k], path.clone()) else { continue };
            self.file_views.changes.draws(tab, x);
            if self.model.open_files.views.extra(x).is_some() {
                continue;
            }
            let store = &self.model.open_files.wire.store;
            let input = e.input.id().and_then(|id| store.get(id)).map_or(0, |p| p.iter().map(|t| t.len()).sum::<usize>());
            let prev = e.prev.filter(|w| store.contains(w.source)).map_or(0, |w| w.len());
            let (est, scratch) = changes::asks(e.tool, input, prev);
            let making = Making::Body { tool: e.tool, len: e.input.whole_len(input), cwd: cwd.clone(), key };
            self.ask_make(x, est, scratch, making);
            asked = true;
        }
        if asked {
            let below = below(self);
            ChangesRows::new(walk, heads, below)
        } else {
            rows
        }
    }

    /// Entry `e`'s body's key, if it has one to make (its input kept).
    fn body_key(&self, e: &Entry, key: &PathKey) -> Option<Extra> {
        let store = &self.model.open_files.wire.store;
        changes::body_key(e, key, |id| store.contains(id))
    }

    /// The visible tab's Changes as text, its bodies as made (nothing
    /// asked for; tests).
    #[cfg(test)]
    pub(crate) fn changes_text(&mut self) -> Vec<String> {
        let Some(t) = self.model.tabs.visible().cloned() else { return Vec::new() };
        let Some(f) = t.file else { return Vec::new() };
        let Some(key) = f.path().cloned() else { return Vec::new() };
        let walk = self.model.open_files.walk(&f.lineage, &key);
        let rows = self.changes_rows(t.id, &f, walk, Some(0..0), &crate::fileview::clock);
        (0..rows.len()).filter_map(|ix| rows.text(ix)).collect()
    }

    /// Tab `tab`'s Changes (`room`: its width and height): its entries and
    /// the bodies of those on screen.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn render_changes(
        &mut self,
        tab: u64,
        f: &FileTab,
        walk: Arc<FileView>,
        room: (f32, f32),
        p: &Palette,
        m: &Metrics,
        cx: &Context<Self>,
    ) -> AnyElement {
        let row_h = m.mono_line;
        let scroll = self.file_views.changes.scroll.entry(tab).or_default().clone();
        // The rows on screen, from the scroll (a wheel draws the view
        // again: those it shows are asked for then).
        let top = crate::fileview::top_row(&scroll, row_h);
        let shown = top..top + changes::rows_in(room.1, row_h);
        let rows = self.changes_rows(tab, f, walk, Some(shown.clone()), &crate::fileview::clock);
        self.file_pump(cx);
        let n = rows.len();
        let colors = [p.ink, p.dim, p.ok_o, p.err_o, p.add_bg, p.del_bg, p.chrome, p.code_fg];
        let (size, meta) = (m.mono, m.meta);
        uniform_list(("file-changes", tab), n, move |range, _, _| {
            range.map(|ix| rows.row(ix, row_h, size, meta, &colors)).collect::<Vec<_>>()
        })
        .track_scroll(&scroll)
        .flex_1()
        .w(px(room.0))
        .debug_selector(move || format!("file-changes {tab}"))
        .into_any_element()
    }
}
