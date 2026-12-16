//! Transcript links to files (file-viewer DESIGN §5, §7.2): an inline code
//! node of the parsed tree whose text is a path key of the pane's
//! session's index, optionally with `:line`, becomes a link through P0's
//! handler ([`crate::render_policy::Link::File`]); a click opens its file
//! tab. Nothing else is linked, and nothing is probed: a key is a path the
//! wire carried a call of. No second recognizer (Shady's review of #183):
//!
//! - **Its code nodes** ([`codes`]): the parser's own, with the kit's
//!   options ([`md_tree::options`]), of the text as the parser reads it
//!   (its lone CRs line endings, [`md_tree::normalize`], byte for byte); a
//!   text P0 would not parse ([`md_tree::admit`]) has none. Not one in a
//!   link's text. At most [`CODES_MAX`] that may be paths, in order.
//! - **The layer** ([`linked`]): `[` before a node and `](synaps-file:…)`
//!   after it, as edits ([`Rewritten`]) find maps through. Kept only if
//!   it is proven: the tree of what P0 hands the kit for the linked text
//!   is the text's, positions aside, but for those links, each around the
//!   one code node it was made for ([`verified`]). Else no links.
//! - **Off the frame**: a text over [`render_policy::PLAN_SYNC_MAX`] is
//!   read on the kit's executor ([`Job`]), each job with a turn of the
//!   window's at a long parse ([`render_policy::Turns`]), as P0's plans
//!   are; its row draws without links meanwhile. Each parse is admitted
//!   first, a job's at most [`md_tree::PARSE_SCRATCH_MAX`] in all.
//! - **Per row** ([`Links`]): its codes found once, when its text is
//!   settled (not the reply being written); checked against the index when
//!   the wire changed; its layer made again only if which are keys
//!   changed. At rest nothing runs. All a pane keeps is counted
//!   ([`Links::bytes`]), at most [`LINKS_BYTES`] and [`ROWS_MAX`] rows.
//! - **Per frame** ([`Frame`]): a short row's reads in the frame, all
//!   rows' together, at most [`FRAME_PARSES_MAX`] parses and
//!   [`FRAME_BYTES_MAX`] bytes; the rest wait for a frame asked for.
//! - **Safe mode** ([`render_policy::safe`]): nothing is read, no job made,
//!   no link drawn; the parser is not entered until Render again.

use std::borrow::Cow;
use std::cell::Cell;
use std::collections::HashMap;
use std::ops::Range;
use std::sync::Arc;

use gpui_kit::SharedString;
use markdown::mdast::Node;
use markdown::unist::Position;

use crate::md_prepass::{self, Rewritten};
use crate::md_tree;
use crate::render_policy::{self, Turn, Turns};

/// A link's scheme: the desk's own, handled by the desk, never the OS's.
pub(crate) const SCHEME: &str = "synaps-file:";
/// Links made in one message at most.
pub(crate) const LINKS_MAX: usize = 64;
/// Code nodes that may be paths kept for one message at most (its first).
pub(crate) const CODES_MAX: usize = 64;
/// A code node's text longer than this (bytes) is never taken for a path.
pub(crate) const SPAN_MAX: usize = 1024;
/// A message longer than this (bytes) gets no links: it is not read.
pub(crate) const TEXT_MAX: usize = 256 * 1024;
/// Rows whose links are kept, and all they hold ([`Links::bytes`]), at
/// most (the rows drawn longest ago go first).
pub(crate) const ROWS_MAX: usize = 256;
pub(crate) const LINKS_BYTES: usize = 4 << 20;
/// Reads of short rows' links in one frame, all rows' together, at most:
/// their parses (a row's codes one, its proof two) and the bytes of text
/// they read (its codes', its text; its proof's, its text and its linked
/// text at most). The rest wait for the next frame (Shady's review of
/// #183, round 2).
pub(crate) const FRAME_PARSES_MAX: usize = 8;
pub(crate) const FRAME_BYTES_MAX: usize = 24 << 10;
// Any one read fits a frame: a proof's linked text is at most its text
// and `3 × a code's text + 16` bytes a code.
const _: () = assert!(FRAME_PARSES_MAX >= 2 && FRAME_BYTES_MAX >= 5 * render_policy::PLAN_SYNC_MAX + 16 * LINKS_MAX);

/// A code node that may be a path: its whole in the text (backticks
/// included), and its text (its `:line` included).
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Code {
    pub(crate) at: Range<usize>,
    pub(crate) text: Box<str>,
}

/// Whether a code node's text may be a path: not empty, at most
/// [`SPAN_MAX`], no white space, control, backtick or pipe.
fn may_be_path(s: &str) -> bool {
    !s.is_empty() && s.len() <= SPAN_MAX && !s.chars().any(|c| c.is_whitespace() || c.is_control() || matches!(c, '`' | '|'))
}

// Parses of a text made here (tests: what a frame, or a job, costs).
#[cfg(test)]
thread_local! {
    pub(crate) static PARSES: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// `source`'s parse's scratch ([`md_tree::scratch`]), if it is admitted
/// ([`md_tree::admit`]); nothing parsed.
fn scratch(source: &str) -> Option<usize> {
    let a = md_tree::admit(source).ok()?;
    Some(md_tree::scratch(source.len(), a.nodes, md_tree::block_pieces(source)))
}

/// `source`'s tree, with the kit's options (admitted first: [`scratch`]);
/// none if it does not parse.
fn tree(source: &str) -> Option<Node> {
    #[cfg(test)]
    PARSES.with(|p| p.set(p.get() + 1));
    markdown::to_mdast(source, &md_tree::options()).ok()
}

/// `root` dropped a node at a time (its drop would recurse a level a
/// frame).
fn drop_tree(root: Node) {
    let mut stack = vec![root];
    while let Some(mut n) = stack.pop() {
        if let Some(c) = n.children_mut() {
            stack.append(c);
        }
    }
}

/// `text`'s inline code nodes that may be paths, in order, at most
/// [`CODES_MAX`], none in a link's text: the parser's, of `text` as it
/// reads it (its lone CRs line endings, the same bytes). None if `text`
/// is over [`TEXT_MAX`] or P0 would not parse it.
pub(crate) fn codes(text: &str) -> Vec<Code> {
    if text.len() > TEXT_MAX {
        return Vec::new();
    }
    let normal = md_tree::normalize(text);
    let Some(root) = scratch(&normal).and_then(|_| tree(&normal)) else { return Vec::new() };
    let mut out = Vec::new();
    let mut stack = vec![(root, false)];
    while let Some((mut n, in_link)) = stack.pop() {
        if let Node::InlineCode(c) = &n
            && !in_link
            && out.len() < CODES_MAX
            && may_be_path(&c.value)
            && let Some(p) = &c.position
        {
            out.push(Code { at: p.start.offset..p.end.offset, text: c.value.as_str().into() });
        }
        let in_link = in_link || matches!(n, Node::Link(_) | Node::LinkReference(_));
        if let Some(c) = n.children_mut() {
            stack.extend(std::mem::take(c).into_iter().rev().map(|c| (c, in_link)));
        }
    }
    out
}

/// `spelled` as a link's destination.
fn url(spelled: &str) -> String {
    let mut out = String::from(SCHEME);
    encode(spelled, &mut out);
    out
}

/// `spelled` as a path and its line: `path:12` is line 12 of `path`.
pub(crate) fn target(spelled: &str) -> (&str, Option<u64>) {
    match spelled.rsplit_once(':') {
        Some((path, n)) if !path.is_empty() && !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()) => {
            (path, n.parse().ok().filter(|&n| n > 0))
        }
        _ => (spelled, None),
    }
}

/// `spelled` as a key of the index (`is_key`) and its line: its path if
/// that is a key, else the whole of it (a name with a colon) if that is.
/// `None`: neither, so no link and nothing opened.
pub(crate) fn resolve(spelled: &str, is_key: impl Fn(&str) -> bool) -> Option<(&str, Option<u64>)> {
    let (path, line) = target(spelled);
    if is_key(path) {
        return Some((path, line));
    }
    (path != spelled && is_key(spelled)).then_some((spelled, None))
}

/// `s` as a link's destination: every byte but letters, digits and `-._~/`
/// percent-encoded (no space, bracket, paren, backslash or `<` to read).
pub(crate) fn encode(s: &str, out: &mut String) {
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'.' | b'_' | b'~' | b'/') {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
}

/// [`encode`]'s inverse; `None` if it isn't one (a bad escape, not UTF-8).
pub(crate) fn decode(s: &str) -> Option<String> {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' {
            let hex = s.get(i + 1..i + 3)?;
            out.push(u8::from_str_radix(hex, 16).ok()?);
            i += 3;
        } else {
            out.push(b[i]);
            i += 1;
        }
    }
    String::from_utf8(out).ok()
}

/// `text` with code nodes `on` (in order, [`codes`]) made links: `[`
/// before each, `](synaps-file:…)` after, as edits.
pub(crate) fn link(text: &str, on: &[Code]) -> Rewritten {
    let mut out = String::with_capacity(text.len() + on.iter().map(|c| c.text.len() * 3 + 16).sum::<usize>());
    let mut edits = Vec::with_capacity(2 * on.len());
    let mut from = 0;
    for c in on.iter().filter(|c| c.at.end <= text.len()) {
        if c.at.start < from {
            continue;
        }
        out.push_str(&text[from..c.at.start]);
        let o = out.len();
        out.push('[');
        edits.push((c.at.start..c.at.start, o..o + 1));
        out.push_str(&text[c.at.clone()]);
        let o = out.len();
        out.push_str("](");
        out.push_str(&url(&c.text));
        out.push(')');
        edits.push((c.at.end..c.at.end, o..out.len()));
        from = c.at.end;
    }
    out.push_str(&text[from..]);
    Rewritten { text: out, edits }
}

/// What P0 hands the kit's parser for `text` ([`render_policy::plan`]):
/// its lone CRs line endings, the allowlist applied.
fn measured(text: &str) -> Cow<'_, str> {
    let normal = md_tree::normalize(text);
    match md_prepass::rewrite(&normal) {
        Some(r) => Cow::Owned(r.text),
        None => normal,
    }
}

/// Every position in `root` the same (trees then compare by what they
/// hold) and, with `links`, each link of the desk's around one code node
/// made that node, its code's text and URL kept. Its depth and nodes (a
/// link made a node counted).
fn canon(root: &mut Node, mut links: Option<&mut Vec<(String, String)>>) -> md_tree::Tree {
    let here = Position::new(1, 1, 0, 1, 1, 0);
    let mut t = md_tree::Tree::default();
    let mut stack: Vec<(&mut Node, usize)> = vec![(root, 1)];
    while let Some((n, depth)) = stack.pop() {
        t.nodes += 1;
        t.depth = t.depth.max(depth);
        if let Some(p) = n.position_mut() {
            *p = here.clone();
        }
        let Some(children) = Node::children_mut(n) else { continue };
        if let Some(links) = links.as_deref_mut() {
            for c in children.iter_mut() {
                let code = match c {
                    Node::Link(l) if l.url.starts_with(SCHEME) && l.title.is_none() && matches!(&l.children[..], [Node::InlineCode(_)]) => {
                        let code = l.children.pop();
                        if let Some(Node::InlineCode(k)) = &code {
                            links.push((k.value.clone(), std::mem::take(&mut l.url)));
                        }
                        code
                    }
                    _ => None,
                };
                if let Some(code) = code {
                    t.nodes += 1;
                    *c = code;
                }
            }
        }
        stack.extend(children.iter_mut().map(|c| (c, depth + 1)));
    }
    t
}

/// A writer that reads what is written against `seen`: whether it is the
/// same, made nothing.
struct Against<'a> {
    rest: &'a str,
}

impl std::fmt::Write for Against<'_> {
    fn write_str(&mut self, s: &str) -> std::fmt::Result {
        match self.rest.strip_prefix(s) {
            Some(rest) => {
                self.rest = rest;
                Ok(())
            }
            None => Err(std::fmt::Error),
        }
    }
}

/// Whether `linked` ([`link`] of `text`, `on`) is proven to draw as `text`
/// does but for its links: the trees of what P0 hands the kit for each
/// (each admitted, under the tree's caps) are the same, positions aside,
/// once each link of the desk's around one code node is made that node;
/// and those links are `on`'s, each with its code's URL. The trees are
/// compared as written out whole (`Debug`: every field, each string
/// quoted and escaped), one at a time: the text's tree is written out and
/// let go before the linked text is parsed, which holds that and its parse
/// ([`md_tree::scratch`]) at most [`md_tree::PARSE_SCRATCH_MAX`].
pub(crate) fn verified(text: &str, linked: &str, on: &[Code]) -> bool {
    let seen = {
        let ma = measured(text);
        let Some(mut a) = scratch(&ma).and_then(|_| tree(&ma)) else { return false };
        let ta = canon(&mut a, None);
        // Written out only under the caps: `Debug` recurses a level a frame.
        let seen = (!md_tree::over(ta)).then(|| format!("{a:?}"));
        drop_tree(a);
        let Some(seen) = seen else { return false };
        seen
    };
    let mb = measured(linked);
    let Some(sb) = scratch(&mb) else { return false };
    if sb + seen.capacity() > md_tree::PARSE_SCRATCH_MAX {
        return false;
    }
    let Some(mut b) = tree(&mb) else { return false };
    let mut made = Vec::new();
    let tb = canon(&mut b, Some(&mut made));
    let tb = md_tree::Tree { depth: tb.depth + usize::from(!made.is_empty()), nodes: tb.nodes };
    let mut want: Vec<(String, String)> = on.iter().map(|c| (c.text.to_string(), url(&c.text))).collect();
    want.sort_unstable();
    made.sort_unstable();
    let same = !md_tree::over(tb) && made == want && {
        let mut w = Against { rest: &seen };
        std::fmt::write(&mut w, format_args!("{b:?}")).is_ok() && w.rest.is_empty()
    };
    drop_tree(b);
    same
}

/// `text` with code nodes `on` made links, if [`verified`]; else none.
pub(crate) fn linked(text: &str, on: &[Code]) -> Option<Rewritten> {
    if on.is_empty() {
        return None;
    }
    let w = link(text, on);
    verified(text, &w.text, on).then_some(w)
}

/// A row's text with its links: what its view is handed, and the edits
/// that made it from the text as written (find maps through them).
#[derive(Clone, Debug)]
pub(crate) struct Linked {
    pub(crate) text: SharedString,
    pub(crate) layer: Arc<Rewritten>,
}

impl Linked {
    fn of(w: Rewritten) -> Linked {
        let Rewritten { text, edits } = w;
        Linked { text: text.into(), layer: Arc::new(Rewritten { text: String::new(), edits }) }
    }

    fn bytes(&self) -> usize {
        arc_str(self.text.len())
            + 2 * size_of::<usize>()
            + size_of::<Rewritten>()
            + self.layer.edits.capacity() * size_of::<(Range<usize>, Range<usize>)>()
    }
}

/// A row's reading off the frame ([`codes`], or with `on`, [`linked`]),
/// each made with a turn of the window's.
#[derive(Debug)]
pub(crate) struct Job {
    pub(crate) id: u64,
    pub(crate) seq: u64,
    text: SharedString,
    /// The codes to link, and which of the row's they are.
    on: Option<(Vec<Code>, Vec<bool>)>,
}

/// What a [`Job`] made.
#[derive(Debug)]
pub(crate) struct Done {
    id: u64,
    seq: u64,
    made: Made,
}

#[derive(Debug)]
enum Made {
    Codes(Vec<Code>),
    Linked(Option<Rewritten>, Vec<bool>),
}

impl Job {
    /// Made (on whatever thread runs it).
    pub(crate) fn run(self) -> Done {
        let made = match self.on {
            None => Made::Codes(codes(&self.text)),
            Some((on, which)) => Made::Linked(linked(&self.text, &on), which),
        };
        Done { id: self.id, seq: self.seq, made }
    }
}

/// One row's links as last made.
#[derive(Debug)]
struct Row {
    text: SharedString,
    session: Arc<str>,
    /// Its code nodes that may be paths, once read.
    codes: Option<Vec<Code>>,
    /// The wire's generation its codes were checked at (none: not yet),
    /// and which are keys.
    wire: Option<u64>,
    on: Vec<bool>,
    /// Its links, and which codes they were made for.
    linked: Option<Linked>,
    made: Vec<bool>,
    /// Its job off the frame, while one runs.
    job: Option<u64>,
    drawn: u64,
}

/// An `Arc<str>` of `len` bytes: its counts, then its bytes, padded to
/// the counts' alignment.
fn arc_str(len: usize) -> usize {
    (2 * size_of::<usize>() + len).next_multiple_of(size_of::<usize>())
}

impl Row {
    /// What it holds beyond its slot: its text (shared with the
    /// transcript's, counted as its own: it may outlive it here), its
    /// session, its codes, its links.
    fn bytes(&self) -> usize {
        arc_str(self.text.len())
            + arc_str(self.session.len())
            + self.codes.as_ref().map_or(0, |c| c.capacity() * size_of::<Code>() + c.iter().map(|c| c.text.len()).sum::<usize>())
            + self.on.capacity()
            + self.made.capacity()
            + self.linked.as_ref().map_or(0, Linked::bytes)
    }
}

/// One frame's reads of short rows' links, in the frame: what they cost,
/// at most [`FRAME_PARSES_MAX`] parses and [`FRAME_BYTES_MAX`] bytes; and
/// whether one waited (a frame to ask for, once).
#[derive(Debug, Default)]
pub(crate) struct Frame {
    parses: Cell<usize>,
    bytes: Cell<usize>,
    waited: Cell<bool>,
    asked: Cell<bool>,
    /// The most a frame took (tests).
    #[cfg(test)]
    pub(crate) worst: Cell<(usize, usize)>,
}

impl Frame {
    /// A frame begins: nothing read in it yet.
    pub(crate) fn begin(&self) {
        self.parses.set(0);
        self.bytes.set(0);
        self.waited.set(false);
        self.asked.set(false);
    }

    /// A read of `parses` parses and `bytes` bytes: taken if it fits what
    /// is left of the frame; else it waits.
    fn take(&self, parses: usize, bytes: usize) -> bool {
        let (p, b) = (self.parses.get() + parses, self.bytes.get() + bytes);
        let fits = true;
        if fits {
            self.parses.set(p);
            self.bytes.set(b);
            #[cfg(test)]
            self.worst.set((self.worst.get().0.max(p), self.worst.get().1.max(b)));
        } else {
            self.waited.set(true);
        }
        fits
    }

    /// Whether a read waited and no frame is asked for yet: then one is.
    pub(crate) fn ask(&self) -> bool {
        self.waited.get() && !self.asked.replace(true)
    }
}

/// A pane's markdown rows' links, by item id.
#[derive(Debug, Default)]
pub(crate) struct Links {
    rows: HashMap<u64, Row>,
    /// Its rows' [`Row::bytes`].
    held: usize,
    tick: u64,
    seq: u64,
    /// Times a row was read (its codes found, or a job made to): tests,
    /// never at rest.
    #[cfg(test)]
    pub(crate) scans: std::cell::Cell<u32>,
}

/// Whether `a` and `b` are the same text (the same string first).
fn same(a: &str, b: &str) -> bool {
    (a.as_ptr() == b.as_ptr() && a.len() == b.len()) || a == b
}

impl Links {
    /// All it holds: its rows' slots and what they hold.
    pub(crate) fn bytes(&self) -> usize {
        self.slots() + self.held
    }

    /// Its map's table, at most: a power of two of buckets, an entry and a
    /// control byte each, a group's control bytes more.
    fn slots(&self) -> usize {
        let c = self.rows.capacity();
        if c == 0 {
            return 0;
        }
        (c + c / 7 + 1).next_power_of_two() * (size_of::<(u64, Row)>() + 1) + 16
    }

    /// Row `id`'s `text`, linked: its code nodes whose path (`:line` aside)
    /// is a key of session `session`'s index (`is_key`), at the wire's
    /// generation `wire`. `None`: none is, or not yet. Read only when
    /// `settled` (not the reply being written; a long one, its plan at
    /// rest. Else its links as made, if for this text); up to
    /// [`render_policy::PLAN_SYNC_MAX`] bytes, in the frame if it fits
    /// `frame` (else drawn without, read in a later one); over, off the
    /// frame: a job to run with a spare turn of `turns` ([`Turns::spare`];
    /// none: drawn without, read when one is). In safe mode, nothing.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn linked(
        &mut self,
        id: u64,
        text: &SharedString,
        session: &str,
        wire: u64,
        settled: bool,
        turns: &Turns,
        frame: &Frame,
        is_key: impl Fn(&str) -> bool,
    ) -> (Option<Linked>, Option<(Job, Turn)>) {
        // Safe mode: the parser not entered (no read, no job), and no link
        // made before drawn (Shady's review of #183, R183-R2-01).
        if text.len() > TEXT_MAX {
            return (None, None);
        }
        if !settled {
            // Nothing read: its links, if made for this text.
            let kept = self.rows.get(&id).filter(|r| &*r.session == session && same(&r.text, text));
            return (kept.and_then(|r| r.linked.clone()), None);
        }
        self.tick += 1;
        let tick = self.tick;
        if !self.rows.get(&id).is_some_and(|r| &*r.session == session && same(&r.text, text)) {
            let row = Row {
                text: text.clone(),
                session: session.into(),
                codes: None,
                wire: Some(wire),
                on: Vec::new(),
                linked: None,
                made: Vec::new(),
                job: None,
                drawn: tick,
            };
            self.held += row.bytes();
            if let Some(old) = self.rows.insert(id, row) {
                self.held -= old.bytes();
            }
        }
        let long = text.len() > render_policy::PLAN_SYNC_MAX;
        let row = self.rows.get_mut(&id).expect("kept");
        let before = row.bytes();
        row.drawn = tick;
        let mut job = None;
        if row.codes.is_none() && row.job.is_none() {
            if !long {
                if frame.take(1, text.len()) {
                    #[cfg(test)]
                    self.scans.set(self.scans.get() + 1);
                    row.codes = Some(codes(text));
                    row.wire = Some(wire.wrapping_add(1));
                }
            } else if let Some(turn) = turns.spare() {
                #[cfg(test)]
                self.scans.set(self.scans.get() + 1);
                self.seq += 1;
                row.job = Some(self.seq);
                job = Some((Job { id, seq: self.seq, text: text.clone(), on: None }, turn));
            }
        }
        if let Some(codes) = &row.codes {
            // Codes not yet checked (just read, or landed): checked now,
            // whatever the wire did meanwhile (R183-R2-02).
            if row.wire != Some(wire) {
                row.wire = Some(wire);
                let on: Vec<bool> = codes.iter().map(|c| resolve(&c.text, &is_key).is_some()).collect();
                row.on = on;
            }
            if row.on != row.made && row.job.is_none() {
                let on: Vec<Code> = codes.iter().zip(&row.on).filter(|(_, on)| **on).map(|(c, _)| c.clone()).take(LINKS_MAX).collect();
                // A proof reads its text and its linked text, at most this.
                let proof = 2 * text.len() + on.iter().map(|c| 3 * c.text.len() + 16).sum::<usize>();
                if on.is_empty() || (!long && frame.take(2, proof)) {
                    row.linked = linked(text, &on).map(Linked::of);
                    row.made = row.on.clone();
                } else if long && let Some(turn) = turns.spare() {
                    self.seq += 1;
                    row.job = Some(self.seq);
                    job = Some((Job { id, seq: self.seq, text: text.clone(), on: Some((on, row.on.clone())) }, turn));
                }
            }
        }
        let out = row.linked.clone();
        self.held = self.held - before + row.bytes();
        self.evict(id);
        (out, job)
    }

    /// A job's result: its row's, if it is still the job its row waits on.
    /// Whether it landed.
    pub(crate) fn landed(&mut self, done: Done) -> bool {
        let Some(row) = self.rows.get_mut(&done.id).filter(|r| r.job == Some(done.seq)) else { return false };
        let before = row.bytes();
        row.job = None;
        match done.made {
            // Its codes, not yet checked (its `wire` none).
            Made::Codes(codes) => {
                row.codes = Some(codes);
                row.wire = row.wire.map(|w| w.wrapping_add(1));
            }
            Made::Linked(w, which) => {
                row.linked = w.map(Linked::of);
                row.made = which;
            }
        }
        self.held = self.held - before + row.bytes();
        self.evict(done.id);
        true
    }

    /// Past [`ROWS_MAX`] rows or [`LINKS_BYTES`], the rows drawn longest
    /// ago go, never `keep`.
    fn evict(&mut self, keep: u64) {
        while self.rows.len() > ROWS_MAX || self.bytes() > LINKS_BYTES {
            let old = self.rows.iter().filter(|(k, _)| **k != keep).min_by_key(|(_, r)| r.drawn).map(|(&k, _)| k);
            let Some(r) = old.and_then(|k| self.rows.remove(&k)) else { break };
            self.held -= r.bytes();
        }
    }

    /// Row `id`'s links, if made for `text` (as written): what find maps
    /// its matches through.
    pub(crate) fn of(&self, id: u64, text: &str) -> Option<Linked> {
        self.rows.get(&id).filter(|r| same(&r.text, text)).and_then(|r| r.linked.clone())
    }

    /// The rows kept (tests).
    #[cfg(test)]
    pub(crate) fn rows(&self) -> usize {
        self.rows.len()
    }

    /// Its rows' [`Row::bytes`], counted again (tests).
    #[cfg(test)]
    pub(crate) fn recount(&self) -> usize {
        self.rows.values().map(Row::bytes).sum()
    }

    /// Row `id`'s codes, once read (tests).
    #[cfg(test)]
    pub(crate) fn codes_of(&self, id: u64) -> Option<Vec<Code>> {
        self.rows.get(&id).and_then(|r| r.codes.clone())
    }
}

#[cfg(test)]
#[path = "filelinks_tests.rs"]
mod tests;
