//! Markdown before its parser (file-viewer DESIGN §7.2, D13), with no
//! parser: one pass over the bytes a block at a time, no recursion, and no
//! allocation but the answer's.
//!
//! - **[`assess`]**, the complexity pre-pass: a cheap early-out, not the
//!   bound. A source it refuses opens as text without being parsed (deep
//!   markup costs the parser time quadratic in its depth); what it passes,
//!   `md_tree::check` parses and measures, and that is the bound (Shady's
//!   review of #176: a model of the parser always has gaps). It counts
//!   lines, container depth in tree levels (a block quote or footnote
//!   definition one, a list item two: its list and itself, and two more
//!   each two columns of indentation before any of them), and bracket and
//!   emphasis-delimiter nesting per block, a delimiter run of n characters
//!   as n levels (`![` `**`×n `x` `**`×n `](y)` nests 2n deep: upstream
//!   #280's shape). Two measures, each with its cap:
//!   - **depth**, [`RENDER_DEPTH_MAX`]: the nesting as the parser would see
//!     it, closers closing (code spans and escapes skipped, flanking as
//!     CommonMark says). Close to the tree, but a model of the parser.
//!   - **bound**, [`NEST_MAX`]: what no pairing can nest deeper than, by a
//!     model of what opens and closes. Nothing is skipped (code spans and
//!     escapes count), and the nesting at a place is at most what opened
//!     before it and can close after it, per kind, summed. All it takes
//!     from CommonMark is what no pairing reads otherwise: a delimiter run
//!     followed by whitespace opens nothing, one preceded by whitespace
//!     closes nothing, `_` between letters or digits does neither, and `]`
//!     closes a link only before `(` unless the text has a definition
//!     (`]:`). It is loose on a long block: a paragraph of more than about
//!     70 bold and italic pairs, or a table of more than about 100 bold
//!     cells, is over it, and shows as text.
//! - **[`rewrite`]**, the raw-HTML allowlist (D13). Raw HTML is off in the
//!   desk's Markdown, so a tag shows as the text it is. A few that agents
//!   write become their Markdown: `<br>` a hard break, `<kbd>x</kbd>` code,
//!   `<b>`/`<strong>` and `<i>`/`<em>` emphasis, `<summary>x</summary>` a
//!   bold line, and `<details>`, `<u>`, `<sub>` and `<sup>` go, their text
//!   kept. A pair is on one line; one without its other half stays as
//!   written. Nothing else is touched: code (fenced, indented, spans),
//!   escaped tags, and every other tag stay as written. Unsure, it leaves the tag:
//!   showing `<br>` is the safe way to be wrong.
//!
//! No dependency on the rest of the desk: the fuzz target
//! (`fuzz/markdown/`) builds this file as it is.

use std::collections::HashMap;
use std::ops::Range;

/// The largest Markdown source rendered (bytes).
pub const RENDER_MAX: usize = 1 << 20;
/// The most nodes the tree may have, by an upper estimate.
pub const RENDER_NODES_MAX: usize = 50_000;
/// The early-out's depth, by the parser's model ([`Assessment::depth`]):
/// over it, refused unparsed. The tree's own cap is `md_tree`'s.
pub const RENDER_DEPTH_MAX: usize = 64;
/// The early-out's depth, by the bound ([`Assessment::bound`], in
/// delimiters: a `**` run nests half as deep): over it, refused unparsed.
pub const NEST_MAX: usize = 112;

/// The most the parser's emphasis resolver may walk ([`Assessment::walk`]):
/// a block of 2,000 close-only runs. Each run that can close walks back
/// over the runs before it in its block for an opener (markdown 1.0.0
/// `attention::resolve`, no lower bound), so a paragraph of close-only
/// runs at the node cap (`a* ` × 24,999) is 312 million steps, about 0.6 s
/// a parse (Shady's review of #176, round 3, P2-R3-1). At the cap, a few
/// ms.
pub const WALK_MAX: usize = 2_000 * 2_000;

/// Why a source is shown as text.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refusal {
    /// Over [`RENDER_MAX`] bytes.
    Large(usize),
    /// Over [`RENDER_NODES_MAX`] nodes (the estimate).
    Nodes(usize),
    /// Over [`RENDER_DEPTH_MAX`] ([`Assessment::depth`]) or [`NEST_MAX`]
    /// ([`Assessment::bound`]).
    Deep { depth: usize, bound: usize },
    /// Over [`WALK_MAX`] ([`Assessment::walk`]).
    Walk(usize),
    /// The parse's tree, measured (`md_tree::check`), over a cap: its
    /// levels and nodes.
    Tree { depth: usize, nodes: usize },
    /// An append's parse, as the kit makes it from its last block
    /// (`md_tree::Stream::append`), measured, over a cap: its levels, and
    /// the nodes of the document it is part of.
    Streamed { depth: usize, nodes: usize },
    /// What its parse would hold at once (`md_tree::scratch`, estimated
    /// before it parses) over `md_tree::PARSE_SCRATCH_MAX`: the estimate.
    Scratch(usize),
    /// HTML: over `html_prepass::ATTRS_MAX` attributes on a tag (or merged
    /// into `html` or `body`), or a tag held open over
    /// `html_prepass::PENDING_MAX`'s bound on them.
    Attrs(usize),
    /// HTML: over `html_prepass::FORMATTING_MAX` formatting elements
    /// unclosed at once.
    Formatting(usize),
}

/// What [`assess`] counted.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Assessment {
    pub lines: usize,
    /// The tree's nodes, an upper estimate.
    pub nodes: usize,
    /// Its depth, as the parser would nest it.
    pub depth: usize,
    /// Its depth, an upper bound.
    pub bound: usize,
    /// The emphasis resolver's walk, an upper bound: in each block, the
    /// tries of its runs that may close (a try a marker: each try but the
    /// last matches one at least) times its runs (of `*`, `_`, `~`, each
    /// once: what a try walks back over), summed.
    pub walk: usize,
}

/// What is added to a block's nesting for the nodes round it: the root, a
/// paragraph or heading, a table's row and cell, a text leaf.
const FRAME: usize = 4;

/// The parse's tree for `text`, estimated; `Err` if it is over a cap.
pub fn assess(text: &str) -> Result<Assessment, Refusal> {
    if text.len() > RENDER_MAX {
        return Err(Refusal::Large(text.len()));
    }
    let a = count(text.as_bytes());
    if a.nodes > RENDER_NODES_MAX {
        return Err(Refusal::Nodes(a.nodes));
    }
    if a.depth > RENDER_DEPTH_MAX || a.bound > NEST_MAX {
        return Err(Refusal::Deep { depth: a.depth, bound: a.bound });
    }
    if a.walk > WALK_MAX {
        return Err(Refusal::Walk(a.walk));
    }
    Ok(a)
}

/// [`assess`]'s counts, whatever they come to.
pub fn count(b: &[u8]) -> Assessment {
    let mut a = Assessment::default();
    let defs = b.windows(2).any(|w| w == b"]:");
    let mut containers = 0;
    // The deepest inline nesting of a block: (model, bound).
    let mut inline = (0, 0);
    // The block being read: where it starts, and whether its lines are a
    // fence's (the model skips them; the bound does not).
    let mut block: Option<(usize, bool)> = None;
    // A fence at the top level (at column 0: one indented may be in a list
    // item, and end with it): its lines are code, for both measures (it
    // ends only at its closing fence). One in a container: for the model.
    let mut top: Option<(u8, usize)> = None;
    let mut nested: Option<(u8, usize)> = None;
    let close = |block: &mut Option<(usize, bool)>, to: usize, inline: &mut (usize, usize), walk: &mut usize| {
        if let Some((s, code)) = block.take() {
            let bytes = &b[s..to];
            let model = if code { 0 } else { modelled(bytes) };
            *inline = max2(*inline, (model, bounded(bytes, defs)));
            *walk = walk.saturating_add(walked(bytes));
        }
    };
    let mut at = 0;
    loop {
        let end = memchr(b'\n', &b[at..]).map_or(b.len(), |i| at + i);
        let line = &b[at..end];
        a.lines += 1;
        let p = prefix(line);
        a.nodes += 2 + p.levels;
        containers = containers.max(p.levels);
        let content = &line[p.end..];
        if let Some(f) = top {
            if p.markers == 0 && p.indent <= 3 && closes(content, f) {
                top = None;
            }
        } else if p.markers == 0
            && p.indent == 0
            && let Some(f) = fence(content).filter(|f| info_ok(content, *f))
        {
            close(&mut block, at, &mut inline, &mut a.walk);
            top = Some(f);
        } else {
            let start = starts(line);
            if blank(line) || start.is_some() {
                close(&mut block, at, &mut inline, &mut a.walk);
            }
            if let Some(f) = nested {
                if closes(content, f) {
                    nested = None;
                }
            } else if let Some(f) = fence(content).filter(|f| info_ok(content, *f)) {
                nested = Some(f);
            }
            if !blank(line) && block.is_none() {
                block = Some((at, nested.is_some()));
            }
            // A heading, a fence line: a block of one line.
            if matches!(start, Some(Start::Heading | Start::Fence)) {
                close(&mut block, end, &mut inline, &mut a.walk);
            }
        }
        if end == b.len() {
            break;
        }
        at = end + 1;
    }
    close(&mut block, b.len(), &mut inline, &mut a.walk);
    a.nodes += specials(b);
    a.depth = containers + inline.0 + FRAME;
    a.bound = containers + inline.1 + FRAME;
    a
}

/// A backtick fence's info string has no backtick, and a math fence's
/// meta no `$` (else the line is no fence).
fn info_ok(content: &[u8], (c, n): (u8, usize)) -> bool {
    let lead = content.iter().take_while(|&&x| x == b' ').count();
    !matches!(c, b'`' | b'$') || memchr(c, &content[lead + n..]).is_none()
}

/// A line that starts a block wherever it is, ending any paragraph before
/// it: what no inline content goes across ([`starts`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Start {
    /// A bullet list item, or one numbered 1, with content.
    Item,
    /// An ATX heading (one line).
    Heading,
    /// A code fence (backticks or tildes).
    Fence,
}

/// Whether `line` starts a block that interrupts any paragraph, by its
/// prefix as CommonMark reads it: at most 3 columns before its first
/// marker, at most 4 after a `>` (more is indented code, which interrupts
/// nothing). Unsure, `None`: blocks are only ever made bigger.
fn starts(line: &[u8]) -> Option<Start> {
    let mut i = 0;
    let mut limit = 3;
    loop {
        let mut cols = 0;
        while let Some(&c) = line.get(i) {
            match c {
                b' ' => cols += 1,
                b'\t' => cols += 4,
                _ => break,
            }
            i += 1;
        }
        if cols > limit {
            return None;
        }
        let rest = &line[i..];
        let gap = |k: usize| matches!(rest.get(k), Some(b' ' | b'\t'));
        if rest.first() == Some(&b'>') {
            i += 1;
            limit = 4;
            continue;
        }
        let marker = match rest {
            [b'-' | b'+' | b'*', ..] if gap(1) => Some(1),
            [b'1', b'.' | b')', ..] if gap(2) => Some(2),
            _ => None,
        };
        if let Some(n) = marker {
            return (!blank(&rest[n..])).then_some(Start::Item);
        }
        let hashes = rest.iter().take_while(|&&c| c == b'#').count();
        if (1..=6).contains(&hashes) && matches!(rest.get(hashes), None | Some(b' ' | b'\t' | b'\r')) {
            return Some(Start::Heading);
        }
        return fence(rest).filter(|f| f.0 != b'$' && info_ok(rest, *f)).map(|_| Start::Fence);
    }
}

fn max2(a: (usize, usize), b: (usize, usize)) -> (usize, usize) {
    (a.0.max(b.0), a.1.max(b.1))
}

/// A line of only spaces and tabs (`\r` too): no inline content goes across it.
fn blank(line: &[u8]) -> bool {
    line.iter().all(|c| matches!(c, b' ' | b'\t' | b'\r'))
}

fn memchr(c: u8, b: &[u8]) -> Option<usize> {
    b.iter().position(|&x| x == c)
}

/// A line's container prefix: its markers (`>`, a list item's, a footnote
/// definition's) and the columns of whitespace among them.
#[derive(Debug, Default, PartialEq, Eq)]
struct Prefix {
    markers: usize,
    indent: usize,
    /// Where its content starts.
    end: usize,
    /// It has a list marker.
    list: bool,
    /// The tree levels its containers make, at most: a block quote or a
    /// footnote definition one; a list item two (its list and itself), and
    /// two more each two columns before it (a list it is nested in).
    levels: usize,
}

fn prefix(line: &[u8]) -> Prefix {
    let mut p = Prefix::default();
    let mut i = 0;
    loop {
        let mut cols = 0;
        while let Some(&c) = line.get(i) {
            match c {
                b' ' => cols += 1,
                b'\t' => cols += 4,
                _ => break,
            }
            i += 1;
        }
        p.indent += cols;
        let rest = &line[i..];
        let gap = |k: usize| matches!(rest.get(k), None | Some(b' ' | b'\t' | b'\r'));
        let n = if rest.first() == Some(&b'>') {
            p.levels += cols / 2 * 2;
            1
        } else if matches!(rest.first(), Some(b'-' | b'+' | b'*')) && gap(1) {
            p.list = true;
            p.levels += 1 + cols / 2 * 2;
            1
        } else if let Some(d) = rest.iter().take(10).position(|c| !c.is_ascii_digit()).filter(|&d| (1..=9).contains(&d))
            && matches!(rest.get(d), Some(b'.' | b')'))
            && gap(d + 1)
        {
            p.list = true;
            p.levels += 1 + cols / 2 * 2;
            d + 1
        } else if rest.starts_with(b"[^")
            && let Some(close) = memchr(b']', rest)
            && rest.get(close + 1) == Some(&b':')
        {
            p.levels += cols / 2 * 2;
            close + 2
        } else {
            p.end = i;
            return p;
        };
        p.markers += 1;
        p.levels += 1;
        i += n;
    }
}

/// The bytes that can start inline nodes, each counted for the node and
/// the text after it.
fn specials(b: &[u8]) -> usize {
    let mut n = 0;
    let mut prev = 0u8;
    for (k, &c) in b.iter().enumerate() {
        n += match c {
            // A delimiter run, counted once; a bracket; an autolink's `<`;
            // a literal's `@` or scheme `:`; a table cell's `|`.
            b'*' | b'_' | b'~' | b'`' | b'$' if c != prev => 2,
            b'[' | b']' | b'<' | b'@' | b':' | b'|' | b'!' | b'&' | b'\\' => 2,
            // A `www.` literal: a link and its text.
            b'w' if prev != b'w' && b[k..].starts_with(b"www.") => 2,
            _ => 0,
        };
        prev = c;
    }
    n
}

/// [`Assessment::walk`] for a block: the markers of its runs that may close
/// (by [`units`]: not after whitespace, not `_` between letters or digits)
/// times its runs.
fn walked(b: &[u8]) -> usize {
    let tries: usize = units(b, false).iter().filter(|u| u.kind < 3 && u.closes).map(|u| u.len).sum();
    tries.saturating_mul(runs(b))
}

/// A block's delimiter runs: each run of `*`, `_` or `~` once, whatever
/// its length (the emphasis resolver's sequences, and more: escaped and
/// code-span runs too).
fn runs(b: &[u8]) -> usize {
    let mut prev = 0u8;
    let mut n = 0;
    for &c in b {
        if matches!(c, b'*' | b'_' | b'~') && c != prev {
            n += 1;
        }
        prev = c;
    }
    n
}

/// The kinds of inline nesting: `*`, `_`, `~`, brackets.
fn kind(c: u8) -> Option<usize> {
    match c {
        b'*' => Some(0),
        b'_' => Some(1),
        b'~' => Some(2),
        b'[' | b']' => Some(3),
        _ => None,
    }
}

/// The upper bound: per kind, the most that can be open at a place, that
/// is what opened before it and can close after it, summed over kinds at
/// each place. Nothing is skipped (code, escapes): each counts. What it
/// takes from CommonMark is only what nothing reads otherwise: a delimiter
/// run followed by whitespace opens nothing and one preceded by whitespace
/// closes nothing; `_` between two letters or digits does neither; and a
/// `]` closes a link or an image only before `(`, unless a definition
/// (`]:`) is somewhere in the text.
fn bounded(b: &[u8], defs: bool) -> usize {
    let runs = units(b, defs);
    let mut closers = [0usize; 4];
    for u in &runs {
        if u.closes {
            closers[u.kind] += u.len;
        }
    }
    let mut opened = [0usize; 4];
    let mut best = 0;
    for u in &runs {
        let k = u.kind;
        if u.closes {
            closers[k] -= u.len;
        }
        let others: usize = (0..4).filter(|&j| j != k).map(|j| opened[j].min(closers[j])).sum();
        // Inside the run: `j` of its bytes opened, the rest still to close.
        let (ob, ca, n) = (opened[k], closers[k], u.len);
        let at = |j: usize| (ob + if u.opens { j } else { 0 }).min(ca + if u.closes { n - j } else { 0 });
        let mid = (ca + n).saturating_sub(ob) / 2;
        // `at` rises then falls, by one a byte: its top is at `mid`.
        let own = [0, n, mid.min(n)].into_iter().map(at).max().unwrap_or(0);
        best = best.max(others + own);
        if u.opens {
            opened[k] += n;
        }
    }
    best
}

/// A run of one delimiter byte, or one bracket ([`bounded`]).
struct Unit {
    kind: usize,
    len: usize,
    opens: bool,
    closes: bool,
}

/// [`bounded`]'s units, in order.
fn units(b: &[u8], defs: bool) -> Vec<Unit> {
    let ws = |x: Option<&u8>| x.is_none_or(|x| x.is_ascii_whitespace());
    let mut out = Vec::new();
    let mut i = 0;
    while i < b.len() {
        let c = b[i];
        let Some(kind) = kind(c) else {
            i += 1;
            continue;
        };
        if kind == 3 {
            let closes = c == b']' && (defs || b.get(i + 1) == Some(&b'('));
            out.push(Unit { kind, len: 1, opens: c == b'[', closes });
            i += 1;
            continue;
        }
        let s = i;
        while b.get(i) == Some(&c) {
            i += 1;
        }
        let (before, after) = (s.checked_sub(1).map(|j| &b[j]), b.get(i));
        let alnum = |x: Option<&u8>| x.is_some_and(u8::is_ascii_alphanumeric);
        if c == b'_' && alnum(before) && alnum(after) {
            continue;
        }
        out.push(Unit { kind, len: i - s, opens: !ws(after), closes: !ws(before) });
    }
    out
}

fn is_ws(c: Option<char>) -> bool {
    c.is_none_or(char::is_whitespace)
}

fn is_punct(c: Option<char>) -> bool {
    c.is_some_and(|c| c.is_ascii_punctuation() || (!c.is_ascii() && !c.is_alphanumeric() && !c.is_whitespace()))
}

/// The nesting as the parser would build it: code spans and escaped bytes
/// skipped, a delimiter run opening and closing as its flanking allows, a
/// closer closing what is open of its kind, a `]` the last bracket.
fn modelled(b: &[u8]) -> usize {
    let code = code_spans(b);
    let mut open = [0usize; 4];
    let mut best = 0;
    let mut i = 0;
    let mut span = code.iter().peekable();
    while i < b.len() {
        if let Some(r) = span.peek()
            && r.start <= i
        {
            if i < r.end {
                i = r.end;
            }
            span.next();
            continue;
        }
        let c = b[i];
        if c == b'\\' {
            i += 2;
            continue;
        }
        match c {
            b'[' => open[3] += 1,
            b']' => open[3] = open[3].saturating_sub(1),
            b'*' | b'_' | b'~' => {
                let k = kind(c).unwrap_or(0);
                let mut n = 1;
                while b.get(i + n) == Some(&c) {
                    n += 1;
                }
                let before = prev_char(b, i);
                let after = next_char(b, i + n);
                let left = !is_ws(after) && (!is_punct(after) || is_ws(before) || is_punct(before));
                let right = !is_ws(before) && (!is_punct(before) || is_ws(after) || is_punct(after));
                let (opens, closes) =
                    if c == b'_' { (left && (!right || is_punct(before)), right && (!left || is_punct(after))) } else { (left, right) };
                if closes {
                    let m = n.min(open[k]);
                    open[k] -= m;
                    n -= m;
                }
                if opens {
                    open[k] += n;
                }
                i += n.max(1);
                while b.get(i) == Some(&c) {
                    i += 1;
                }
                best = best.max(open.iter().sum());
                continue;
            }
            _ => {}
        }
        best = best.max(open.iter().sum());
        i += 1;
    }
    best
}

/// The character before byte `i` (a UTF-8 boundary or not).
fn prev_char(b: &[u8], i: usize) -> Option<char> {
    let mut s = i;
    while s > 0 {
        s -= 1;
        if let Ok(t) = std::str::from_utf8(&b[s..i]) {
            return t.chars().next_back();
        }
        if i - s >= 4 {
            return Some('\u{FFFD}');
        }
    }
    None
}

/// The character at byte `i`.
fn next_char(b: &[u8], i: usize) -> Option<char> {
    let end = b.len().min(i + 4);
    (i + 1..=end).find_map(|e| std::str::from_utf8(&b[i..e]).ok()).and_then(|s| s.chars().next())
}

/// A block's code spans (byte ranges, backticks included), as CommonMark
/// matches them: a run of n backticks opens a span that the next run of n
/// closes; a run with no match is text. A backslash escapes a backtick
/// only outside a span: a run's first backtick after an odd number of
/// backslashes is text, the rest of the run may open; inside a span a
/// backslash is itself (`` `\` `` is a whole span).
fn code_spans(b: &[u8]) -> Vec<Range<usize>> {
    let mut runs: Vec<Range<usize>> = Vec::new();
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'`' {
            let s = i;
            while b.get(i) == Some(&b'`') {
                i += 1;
            }
            runs.push(s..i);
            continue;
        }
        i += 1;
    }
    // Each length's runs, in order.
    let mut by_len: HashMap<usize, Vec<usize>> = HashMap::new();
    for (k, r) in runs.iter().enumerate() {
        by_len.entry(r.len()).or_default().push(k);
    }
    // The first run after run `k` of length `n`.
    let next = |k: usize, n: usize| {
        let v = by_len.get(&n)?;
        v.get(v.partition_point(|&j| j <= k)).copied()
    };
    let mut out = Vec::new();
    let mut k = 0;
    while k < runs.len() {
        let r = runs[k].clone();
        let slashes = b[..r.start].iter().rev().take_while(|&&c| c == b'\\').count();
        let start = r.start + slashes % 2;
        match next(k, r.end - start).filter(|_| start < r.end) {
            Some(j) => {
                out.push(start..runs[j].end);
                k = j + 1;
            }
            None => k += 1,
        }
    }
    out
}

// ── the allowlist (D13) ─────────────────────────────────────────────────

/// `text` with its allowlisted tags made Markdown, and where each change is
/// (to map a range of `text` into it: [`Rewritten::map`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Rewritten {
    pub text: String,
    /// Each change: its bytes in `text`, and in the rewritten text.
    pub edits: Vec<(Range<usize>, Range<usize>)>,
}

impl Rewritten {
    /// `r`, a range of the source, in the rewritten text: a bound inside a
    /// change goes to that change's start or end.
    pub fn map(&self, r: Range<usize>) -> Range<usize> {
        self.point(r.start, false)..self.point(r.end, true).max(self.point(r.start, false))
    }

    /// Source byte `x` in the rewritten text: a range's start (`end`
    /// false) takes a change that starts at `x`, its end does not.
    fn point(&self, x: usize, end: bool) -> usize {
        let k = self.edits.partition_point(|(s, _)| if end { s.start < x } else { s.start <= x });
        let Some((s, o)) = k.checked_sub(1).map(|k| &self.edits[k]) else { return x };
        if x >= s.end {
            // After it: shifted by all it and the changes before it did.
            x + o.end - s.end
        } else if end {
            o.end
        } else {
            o.start
        }
    }
}

/// A tag the allowlist knows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Tag {
    Br,
    Kbd,
    Bold,
    Italic,
    Plain,
    Details,
    Summary,
}

/// A tag found in a line: its bytes, what it is, whether it closes.
#[derive(Clone, Debug)]
struct Found {
    at: Range<usize>,
    tag: Tag,
    close: bool,
}

/// Parse an allowlisted tag at `b[0] == b'<'`: its length, what it is,
/// whether it closes. Names are matched without case; no attribute is
/// taken but `open` on `<details>`.
fn tag_at(b: &[u8]) -> Option<(usize, Tag, bool)> {
    let close = b.get(1) == Some(&b'/');
    let s = 1 + usize::from(close);
    let name_len = b[s..].iter().take(8).position(|c| !c.is_ascii_alphabetic())?;
    let name = b[s..s + name_len].to_ascii_lowercase();
    let tag = match name.as_slice() {
        b"br" => Tag::Br,
        b"kbd" => Tag::Kbd,
        b"b" | b"strong" => Tag::Bold,
        b"i" | b"em" => Tag::Italic,
        b"u" | b"sub" | b"sup" => Tag::Plain,
        b"details" => Tag::Details,
        b"summary" => Tag::Summary,
        _ => return None,
    };
    let mut i = s + name_len;
    let rest = |i: usize| &b[i..];
    if !close && tag == Tag::Details {
        let mut j = i;
        while b.get(j) == Some(&b' ') {
            j += 1;
        }
        if j > i && rest(j).len() >= 4 && rest(j)[..4].eq_ignore_ascii_case(b"open") {
            i = j + 4;
        }
    }
    while b.get(i) == Some(&b' ') {
        i += 1;
    }
    if tag == Tag::Br && !close && b.get(i) == Some(&b'/') {
        i += 1;
    }
    (b.get(i) == Some(&b'>') && (!close || tag != Tag::Br)).then_some((i + 1, tag, close))
}

/// A line opens or closes a fence (``` ``` ```, `~~~`, or math's `$$`)
/// after its container prefix: its byte and length.
fn fence(content: &[u8]) -> Option<(u8, usize)> {
    let mut i = 0;
    while i < 3 && content.get(i) == Some(&b' ') {
        i += 1;
    }
    let c = *content.get(i)?;
    if !matches!(c, b'`' | b'~' | b'$') {
        return None;
    }
    let n = content[i..].iter().take_while(|&&x| x == c).count();
    (n >= if c == b'$' { 2 } else { 3 }).then_some((c, n))
}

/// A line that is a fence's closing one: only its byte, at least `n`.
fn closes(content: &[u8], (c, n): (u8, usize)) -> bool {
    let t = content.iter().skip_while(|&&x| x == b' ').copied().collect::<Vec<_>>();
    let run = t.iter().take_while(|&&x| x == c).count();
    run >= n && t[run..].iter().all(|x| matches!(x, b' ' | b'\t' | b'\r'))
}

/// `text` with the allowlist applied; `None` if nothing changes (no tag of
/// it outside code). Linear in the text.
pub fn rewrite(text: &str) -> Option<Rewritten> {
    let b = text.as_bytes();
    memchr(b'<', b)?;
    let mut edits: Vec<(Range<usize>, Vec<u8>)> = Vec::new();
    let mut fenced: Option<(u8, usize)> = None;
    // The lines of the current block: (start, end).
    let mut block: Vec<(usize, usize)> = Vec::new();
    let mut at = 0;
    loop {
        let end = memchr(b'\n', &b[at..]).map_or(b.len(), |i| at + i);
        let line = &b[at..end];
        let p = prefix(line);
        let content = &line[p.end..];
        if let Some(f) = fenced {
            if closes(content, f) {
                fenced = None;
            }
        } else if let Some(f) = fence(content) {
            flush(b, &block, &mut edits);
            block.clear();
            fenced = Some(f);
        } else if blank(line) {
            flush(b, &block, &mut edits);
            block.clear();
        } else {
            block.push((at, end));
        }
        if end == b.len() {
            break;
        }
        at = end + 1;
    }
    flush(b, &block, &mut edits);
    if edits.is_empty() {
        return None;
    }
    let mut out = String::with_capacity(text.len());
    let mut map = Vec::with_capacity(edits.len());
    let mut last = 0;
    for (r, with) in edits {
        out.push_str(&text[last..r.start]);
        let s = out.len();
        // Every replacement is ASCII.
        out.push_str(std::str::from_utf8(&with).unwrap_or_default());
        map.push((r.clone(), s..out.len()));
        last = r.end;
    }
    out.push_str(&text[last..]);
    Some(Rewritten { text: out, edits: map })
}

/// The edits of one block (its lines, none fenced): its code spans skipped,
/// each line's tags paired on that line.
fn flush(b: &[u8], block: &[(usize, usize)], edits: &mut Vec<(Range<usize>, Vec<u8>)>) {
    let (Some(first), Some(last)) = (block.first(), block.last()) else { return };
    let (s, e) = (first.0, last.1);
    if memchr(b'<', &b[s..e]).is_none() {
        return;
    }
    let code: Vec<Range<usize>> = code_spans(&b[s..e]).into_iter().map(|r| r.start + s..r.end + s).collect();
    let mut code = code.iter().peekable();
    for (n, &(ls, le)) in block.iter().enumerate() {
        let line = &b[ls..le];
        let p = prefix(line);
        // Indented code, or text that may be (a list's continuation four
        // columns in): left as it is.
        if p.markers == 0 && p.indent >= 4 {
            continue;
        }
        let heading = line[p.end..].first() == Some(&b'#');
        let table = memchr(b'|', line).is_some();
        let next_blank = n + 1 == block.len();
        let mut found: Vec<Found> = Vec::new();
        let mut i = ls + p.end;
        while i < le {
            while code.peek().is_some_and(|r| r.end <= i) {
                code.next();
            }
            if let Some(r) = code.peek()
                && r.start <= i
            {
                i = r.end;
                continue;
            }
            match b[i] {
                b'\\' => i += 2,
                b'<' => {
                    // Not an angle-bracketed link destination.
                    let dest = i >= 2 && &b[i - 2..i] == b"](";
                    match tag_at(&b[i..le]).filter(|_| !dest) {
                        Some((len, tag, close)) => {
                            found.push(Found { at: i..i + len, tag, close });
                            i += len;
                        }
                        None => i += 1,
                    }
                }
                _ => i += 1,
            }
        }
        line_edits(b, &found, ls + p.end, le, heading || table, next_blank, edits);
    }
}

/// One line's tags (`found`, in order) as edits. `flat`: a heading or a
/// table row, where a break can't go (a `<br>` is a space). `last`: the
/// block's last line (a break at its end would show a `\`).
fn line_edits(b: &[u8], found: &[Found], start: usize, end: usize, flat: bool, last: bool, edits: &mut Vec<(Range<usize>, Vec<u8>)>) {
    // Pairs, by a stack: an opener and the closer of its kind next on top.
    let mut pair: Vec<Option<usize>> = vec![None; found.len()];
    let mut stack: Vec<usize> = Vec::new();
    for (k, f) in found.iter().enumerate() {
        if matches!(f.tag, Tag::Br | Tag::Details) {
            continue;
        }
        if !f.close {
            stack.push(k);
        } else if let Some(&o) = stack.last()
            && found[o].tag == f.tag
        {
            stack.pop();
            pair[o] = Some(k);
            pair[k] = Some(o);
        }
    }
    let ws = |c: u8| matches!(c, b' ' | b'\t' | b'\r');
    let mut k = 0;
    while k < found.len() {
        let f = &found[k];
        if f.tag == Tag::Br {
            // A run of breaks (whitespace between them) is one break.
            let mut j = k + 1;
            let mut to = f.at.end;
            while let Some(g) = found.get(j)
                && g.tag == Tag::Br
                && b[to..g.at.start].iter().all(|&c| ws(c))
            {
                to = g.at.end;
                j += 1;
            }
            let lead = b[to..end].iter().take_while(|&&c| ws(c)).count();
            let rest = &b[to + lead..end];
            let first = b[start..f.at.start].iter().all(|&c| ws(c));
            let with: &[u8] = if flat {
                b" "
            } else if first || (rest.is_empty() && last) {
                // Nothing before it on its line, or nothing after it in its
                // block: no break to make.
                b""
            } else if rest.is_empty() {
                // At the line's end: its line ending is the break.
                b"\\"
            } else {
                b"\\\n"
            };
            edits.push((f.at.start..to + lead, with.to_vec()));
            // The rest on a line of its own: escaped where it would start
            // a block.
            if with.ends_with(b"\n") && starts_block(rest) {
                let mark = to + lead + block_mark(rest);
                edits.push((mark..mark, b"\\".to_vec()));
            }
            k = j;
            continue;
        }
        let with: Vec<u8> = match (f.tag, pair[k]) {
            (Tag::Details | Tag::Summary, None) => Vec::new(),
            // Unpaired: what it says, as written.
            (_, None) => {
                k += 1;
                continue;
            }
            (tag, Some(o)) => {
                let (open, close) = if f.close { (&found[o], f) } else { (f, &found[o]) };
                let inner = &b[open.at.end..close.at.start];
                let tight = !inner.is_empty() && !ws(inner[0]) && !ws(inner[inner.len() - 1]);
                match tag {
                    Tag::Bold | Tag::Summary if tight => b"**".to_vec(),
                    Tag::Italic if tight => b"*".to_vec(),
                    Tag::Kbd if tight && memchr(b'`', inner).is_none() && memchr(b'<', inner).is_none() => b"`".to_vec(),
                    _ => Vec::new(),
                }
            }
        };
        // A summary that ends its line, a line after it: a line of its own.
        let own_line = f.tag == Tag::Summary && f.close && !with.is_empty() && !last && b[f.at.end..end].iter().all(|&c| ws(c));
        edits.push((f.at.clone(), if own_line { [with, b"\\".to_vec()].concat() } else { with }));
        k += 1;
    }
}

/// The rest of a line, put on a line of its own, would start a block: a
/// list item, a heading, a quote, a fence, a setext underline, a table's
/// delimiter row.
fn starts_block(rest: &[u8]) -> bool {
    let gap = |k: usize| matches!(rest.get(k), None | Some(b' ' | b'\t'));
    match rest.first() {
        Some(b'-' | b'+' | b'*') if gap(1) => true,
        Some(b'#' | b'>' | b'=' | b'|') => true,
        Some(b'`' | b'~') => rest.iter().take_while(|&&c| c == rest[0]).count() >= 3,
        Some(b'-') => rest.iter().all(|c| matches!(c, b'-' | b' ' | b'\t')),
        Some(c) if c.is_ascii_digit() => block_mark(rest) > 0,
        _ => false,
    }
}

/// Where in `rest` ([`starts_block`]) its escape goes: before an ordered
/// list's `.` or `)`, else before its first byte.
fn block_mark(rest: &[u8]) -> usize {
    let d = rest.iter().take(10).take_while(|c| c.is_ascii_digit()).count();
    if (1..=9).contains(&d) && matches!(rest.get(d), Some(b'.' | b')')) && matches!(rest.get(d + 1), None | Some(b' ' | b'\t')) {
        return d;
    }
    0
}

#[cfg(test)]
#[path = "md_prepass_tests.rs"]
mod tests;
