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

use std::borrow::Cow;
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
    // Red (the old behaviour): the recognizer's spans.
    if !text.is_empty() {
        return spans(text).into_iter().take(CODES_MAX).map(|s| Code { at: s.at, text: text[s.path].into() }).collect();
    }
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

/// A code span that may be a path's: its whole (backticks included), and
/// its text as spelled (its `:line` included).
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Span {
    pub(crate) at: Range<usize>,
    pub(crate) path: Range<usize>,
}

/// The code spans of Markdown `text` that may be paths ([`Span`]), in
/// order. Each is one the parser reads as a code span whatever the lines
/// around it are:
///
/// - on its line, and in its table cell if its line has a pipe, its runs
///   pair as found, with no run before it left open (an open run may close
///   on a later line, around it);
/// - every line before it in its block is closed: no run, bracket,
///   parenthesis or `<` left open, no escaped backtick or `$` (so none
///   carries into its line however the parser joins them);
/// - outside fences, indented lines and definitions. A fence at column 0
///   is followed to its close; a fence that may be in a list or a quote
///   (after a marker, an indent) is not: nothing is taken past it until a
///   block starts at column 0 after a blank line with no fence since, and
///   nothing at all past one that may be top-level.
///
/// A doubtful span is left as it is, never made a link.
pub(crate) fn spans(text: &str) -> Vec<Span> {
    let mut out = Vec::new();
    if text.len() > TEXT_MAX {
        return out;
    }
    // A fence opened at column 0, unmarked: followed to its close.
    let mut fence: Option<(u8, usize)> = None;
    // The list item at column 0 the lines since are certainly in, nothing
    // nested in it: its content's indent (columns). And a fence in it.
    let mut item: Option<(usize, u8)> = None;
    let mut ifence: Option<(usize, u8, usize)> = None;
    // Past a fence that may be in a container: nothing taken.
    let mut doubt = false;
    let mut blank_before = true;
    // The block's lines, each with whether its own spans may be taken.
    let mut lines: Vec<(Range<usize>, bool)> = Vec::new();
    // The line after a definition's may be its destination.
    let mut defined = false;
    let mut at = 0;
    for line in text.split_inclusive('\n') {
        let start = at;
        at += line.len();
        let body = line.trim_end_matches(['\n', '\r']);
        let blank = body.trim_matches([' ', '\t']).is_empty();
        let lead = body.len() - body.trim_start_matches(' ').len();
        let ws = body.len() - body.trim_start_matches([' ', '\t']).len();
        let cols = columns(&body[..ws]);
        if let Some((c, n)) = fence {
            // Its close is a line of its own: no marker, at most 3 spaces in.
            if lead <= 3 && closes(&body[lead..], c, n) {
                fence = None;
            }
            blank_before = blank;
            continue;
        }
        if let Some((k, c, n)) = ifence {
            if blank || cols >= k {
                // Its close: the item's indent, at most 3 columns more.
                if !blank && cols - k <= 3 && closes(&body[ws..], c, n) {
                    ifence = None;
                }
                blank_before = blank;
                continue;
            }
            // Less indented: the item ended, and its fence.
            (ifence, item) = (None, None);
        }
        if doubt {
            // A block at column 0 after a blank line: every list and quote
            // ended, so any fence in one did; none opened since.
            if !(blank_before && !blank && lead == 0 && inner(body) == body) {
                if fence_like(body) {
                    break;
                }
                blank_before = blank;
                continue;
            }
            (doubt, item) = (false, None);
        }
        let after_blank = blank_before;
        blank_before = blank;
        let marker = if lead == 0 { item_marker(body) } else { None };
        if let Some((k, kind, sure, _, _)) = marker {
            // A bullet, a 1, a block's start or its list's next: an item.
            item = (sure || after_blank || item.is_some_and(|i| i.1 == kind)).then_some((k, kind));
        } else if !blank && (item.is_some_and(|(k, _)| cols < k) || inner(body) != body) {
            item = None;
        }
        if fence_like(body) {
            if let Some(opened) = opens(body) {
                // At column 0, unmarked: top-level, followed to its close.
                block(text, &lines, &mut out);
                lines.clear();
                fence = Some(opened);
                defined = false;
                continue;
            }
            block(text, &lines, &mut out);
            lines.clear();
            defined = false;
            // In the item: on its marker's line, or at its indent (at most
            // 3 columns more), unmarked. Followed to its close.
            let in_item = match (item, marker) {
                (Some((k, _)), Some((_, _, _, sp, content))) if sp <= 4 => opens(content).map(|o| (k, o)),
                (Some((k, _)), None) if cols >= k && cols - k <= 3 && inner(body) == body => opens(&body[ws..]).map(|o| (k, o)),
                _ => None,
            };
            if let Some((k, (c, n))) = in_item {
                ifence = Some((k, c, n));
                continue;
            }
            // 1 to 3 spaces in, unmarked: it may be top-level, its close
            // anywhere after. Else in a list or a quote, or indented code.
            if (1..=3).contains(&lead) && opens(&body[lead..]).is_some() {
                break;
            }
            doubt = true;
            continue;
        }
        if blank {
            block(text, &lines, &mut out);
            lines.clear();
            defined = false;
            continue;
        }
        let rest = inner(body);
        let indented = indent(rest) >= 4;
        let rest = rest.trim_start_matches(' ');
        // An indented line or a definition's (and the next): in its block
        // (it may go on a paragraph), its own spans left be.
        let def = definition(rest);
        lines.push((start..start + body.len(), !indented && !def && !defined));
        defined = def;
    }
    // (Past a fence or a doubt the block was ended there: none left.)
    block(text, &lines, &mut out);
    out
}

/// The columns `line`'s indent takes.
fn indent(line: &str) -> usize {
    columns(&line[..line.len() - line.trim_start_matches([' ', '\t']).len()])
}

/// The columns `ws` (spaces and tabs) takes, tabs to the next multiple of 4.
fn columns(ws: &str) -> usize {
    ws.bytes().fold(0, |c, b| if b == b'\t' { c + 4 - c % 4 } else { c + 1 })
}

/// A list item's marker at column 0 of `body` (not an empty item's, not a
/// thematic break's): its content's indent, its kind (the bullet, or the
/// ordered one's delimiter), whether it is surely an item (a bullet, or a
/// `1`), the spaces after it, and its content.
fn item_marker(body: &str) -> Option<(usize, u8, bool, usize, &str)> {
    let digits = body.bytes().take_while(u8::is_ascii_digit).count();
    let kind = *body.as_bytes().get(digits)?;
    let (w, sure) = match kind {
        b'.' | b')' if (1..=9).contains(&digits) => (digits + 1, body[..digits].trim_start_matches('0') == "1"),
        b'-' | b'*' | b'+' if digits == 0 => (1, true),
        _ => return None,
    };
    let after = &body[w..];
    let content = after.trim_start_matches(' ');
    let sp = after.len() - content.len();
    if sp == 0 || content.is_empty() || content.starts_with('\t') || thematic(body) {
        return None;
    }
    Some((if sp > 4 { w + 1 } else { w + sp }, kind, sure, sp, content))
}

/// Whether `body` is a thematic break (three or more `-`, `*` or `_`, and
/// spaces or tabs between).
fn thematic(body: &str) -> bool {
    let t = body.trim_matches([' ', '\t']);
    let Some(c) = t.bytes().next().filter(|c| matches!(c, b'-' | b'*' | b'_')) else { return false };
    t.bytes().all(|b| b == c || b == b' ' || b == b'\t') && t.bytes().filter(|&b| b == c).count() >= 3
}

/// `body` past its containers' markers (block quotes, list items): what a
/// fence or an indent is read in. Never past 4 spaces (code).
fn inner(body: &str) -> &str {
    let mut s = body;
    loop {
        let t = s.trim_start_matches(' ');
        if s.len() - t.len() >= 4 {
            return s;
        }
        if let Some(r) = t.strip_prefix('>') {
            s = r.strip_prefix(' ').unwrap_or(r);
            continue;
        }
        let digits = t.bytes().take_while(u8::is_ascii_digit).count();
        let marker = match t.as_bytes().get(digits) {
            Some(b'.' | b')') if (1..=9).contains(&digits) => digits + 1,
            Some(b'-' | b'*' | b'+') if digits == 0 => 1,
            _ => return s,
        };
        match t[marker..].strip_prefix(' ') {
            Some(r) => s = r,
            None => return s,
        }
    }
}

/// Whether `body` may be a fence's line anywhere: past any indent and any
/// markers (however deep), a fence's opening or close.
fn fence_like(body: &str) -> bool {
    let mut t = body;
    loop {
        t = t.trim_start_matches([' ', '\t']);
        if let Some(r) = t.strip_prefix('>') {
            t = r;
            continue;
        }
        let digits = t.bytes().take_while(u8::is_ascii_digit).count();
        let marker = match t.as_bytes().get(digits) {
            Some(b'.' | b')') if digits > 0 => digits + 1,
            Some(b'-' | b'*' | b'+') if digits == 0 => 1,
            _ => break,
        };
        match t.as_bytes().get(marker) {
            Some(b' ' | b'\t') | None => t = &t[marker..],
            _ => break,
        }
    }
    opens(t).is_some()
}

/// A fence's opening (its char and length), if `rest` is one: code's
/// (three backticks or tildes) or math's (two dollars).
fn opens(rest: &str) -> Option<(u8, usize)> {
    let c = *rest.as_bytes().first().filter(|c| matches!(**c, b'`' | b'~' | b'$'))?;
    let n = rest.bytes().take_while(|&b| b == c).count();
    // A backtick (or dollar) fence's info has none (else it's inline).
    (n >= if c == b'$' { 2 } else { 3 } && !(c != b'~' && rest[n..].contains(c as char))).then_some((c, n))
}

/// Whether `rest` closes a fence of `n` `c`s.
fn closes(rest: &str, c: u8, n: usize) -> bool {
    let k = rest.bytes().take_while(|&b| b == c).count();
    k >= n && rest[k..].trim_matches([' ', '\t']).is_empty()
}

/// A link reference definition's line (`[label]: …`): its spans left be.
fn definition(rest: &str) -> bool {
    rest.starts_with('[') && rest.contains("]:")
}

/// The spans of a block (`lines`, consecutive): on each line, while every
/// line before it is closed, those its line's pairing (and its cell's)
/// finds with no run open before them.
fn block(text: &str, lines: &[(Range<usize>, bool)], out: &mut Vec<Span>) {
    let mut tabled = false;
    for (i, (line, take)) in lines.iter().enumerate() {
        let p = pairs(text, line.clone());
        // A line that starts with a backtick is never a table's row, one
        // that starts with a link may be: its first span is left be if a
        // line may make it one (its head's delimiter row below, or a
        // table's row before it in its block).
        let body = &text[line.clone()];
        let first = line.start + (body.len() - inner(body).trim_start_matches(' ').len());
        tabled |= i > 0 && table_row(&text[lines[i - 1].0.clone()]);
        // And the parser reads the line after one that starts with a
        // backtick otherwise than after a link (an indented line is code
        // after the one, its paragraph's after the other): only a line
        // read alike after both may follow it.
        let next = text[line.end..].split_inclusive('\n').nth(1).map(|l| l.trim_end_matches(['\n', '\r']));
        let lead = tabled || !next.is_none_or(read_alike);
        if *take && !p.escaped {
            let cells = cells(text, line);
            for (r, n, c) in &p.spans {
                let open_before = |q: &Paired| q.open.iter().any(|&o| o < r.start);
                if *c != b'`' || open_before(&p) || (lead && r.start == first) {
                    continue;
                }
                if let Some(cells) = &cells {
                    let Some(cell) = cells.iter().find(|c| c.start <= r.start && r.end <= c.end) else { continue };
                    let q = pairs(text, cell.clone());
                    if !q.spans.iter().any(|(s, _, _)| s == r) || open_before(&q) {
                        continue;
                    }
                }
                if let Some(s) = span(text, line, r.clone(), *n) {
                    out.push(s);
                }
            }
        }
        if !closed(&text[line.clone()], &p) {
            return;
        }
    }
}

/// Whether `line`, after a line that starts with a span, is read alike
/// whether that span is a link or not: blank, prose at column 0, or a
/// block that starts there whatever is before it (a bullet's or a `1`'s
/// item, a quote, a heading). Never with a pipe (a table's row).
fn read_alike(line: &str) -> bool {
    let t = line.trim_matches([' ', '\t']);
    let heading = || {
        let n = line.bytes().take_while(|&b| b == b'#').count();
        (1..=6).contains(&n) && matches!(line.as_bytes().get(n), None | Some(b' ' | b'\t'))
    };
    t.is_empty()
        || (!line.contains('|')
            && (line.starts_with(|c: char| c.is_ascii_alphabetic())
                || item_marker(line).is_some_and(|m| m.2)
                || line.starts_with('>')
                || heading()))
}

/// Whether `line` may be a table's row or its delimiter row: a pipe, or
/// only dashes, colons and spaces.
fn table_row(line: &str) -> bool {
    let t = inner(line).trim_matches([' ', '\t']);
    t.contains('|') || (t.contains('-') && t.bytes().all(|b| matches!(b, b'-' | b':' | b' ' | b'\t')))
}

/// Whether nothing on `line` (paired as `p`) may carry into the next.
fn closed(line: &str, p: &Paired) -> bool {
    p.open.is_empty()
        && !p.escaped
        && depth(line, b'[', b']') == 0
        && depth(line, b'(', b')') == 0
        && line.rfind('<').is_none_or(|lt| line.rfind('>').is_some_and(|gt| gt > lt))
}

/// How many `open`s `s` leaves unclosed (a backslash's next byte aside).
fn depth(s: &str, open: u8, close: u8) -> usize {
    let (mut d, mut escaped) = (0usize, false);
    for b in s.bytes() {
        match b {
            _ if escaped => escaped = false,
            b'\\' => escaped = true,
            b if b == open => d += 1,
            b if b == close => d = d.saturating_sub(1),
            _ => {}
        }
    }
    d
}

/// `line`'s table cells (split at each unescaped `|`), if it has a pipe:
/// a table's cells are read apart, so a span is taken only if its cell
/// pairs it too.
fn cells(text: &str, line: &Range<usize>) -> Option<Vec<Range<usize>>> {
    let b = &text.as_bytes()[line.clone()];
    if !b.contains(&b'|') {
        return None;
    }
    let mut out = Vec::new();
    let (mut from, mut i) = (0, 0);
    while i < b.len() {
        match b[i] {
            b'\\' => i += 2,
            b'|' => {
                out.push(line.start + from..line.start + i);
                from = i + 1;
                i += 1;
            }
            _ => i += 1,
        }
    }
    out.push(line.start + from..line.end);
    Some(out)
}

/// A line's pairing ([`pairs`]).
struct Paired {
    /// Code spans and inline math: whole range, runs' length and char.
    spans: Vec<(Range<usize>, usize, u8)>,
    /// Runs nothing closed (they may close on a later line).
    open: Vec<usize>,
    /// A backtick or `$` escaped: read otherwise in a span than out of one.
    escaped: bool,
}

/// The code spans and inline math of `text[r]`, as the parser pairs their
/// runs: an unescaped run of backticks (or `$`) opens, the next run of
/// its char and length closes, else it is text. Linear but for a lookup a
/// run.
fn pairs(text: &str, r: Range<usize>) -> Paired {
    let b = &text.as_bytes()[r.clone()];
    let mut runs: Vec<(usize, usize, u8)> = Vec::new();
    let mut escaped = false;
    let mut i = 0;
    while i < b.len() {
        match b[i] {
            b'\\' => {
                escaped |= matches!(b.get(i + 1), Some(b'`' | b'$'));
                i += 2;
            }
            c @ (b'`' | b'$') => {
                let n = b[i..].iter().take_while(|&&x| x == c).count();
                runs.push((i, n, c));
                i += n;
            }
            _ => i += 1,
        }
    }
    let mut by_kind: HashMap<(usize, u8), Vec<usize>> = HashMap::new();
    for (k, &(_, n, c)) in runs.iter().enumerate() {
        by_kind.entry((n, c)).or_default().push(k);
    }
    let (mut spans, mut open) = (Vec::new(), Vec::new());
    let mut k = 0;
    while k < runs.len() {
        let (s, n, c) = runs[k];
        let same = &by_kind[&(n, c)];
        match same.get(same.partition_point(|&x| x <= k)) {
            Some(&e) => {
                let (es, en, _) = runs[e];
                spans.push((r.start + s..r.start + es + en, n, c));
                k = e + 1;
            }
            None => {
                open.push(r.start + s);
                k += 1;
            }
        }
    }
    Paired { spans, open, escaped }
}

/// The span `r` (runs of `n`) on `line`, if its text may be a path and
/// it is in no link text or autolink.
fn span(text: &str, line: &Range<usize>, r: Range<usize>, n: usize) -> Option<Span> {
    let before = &text[line.start..r.start];
    // An image's `!`, a link's text or a reference's label before it.
    if before.ends_with(['!', ']']) {
        return None;
    }
    if depth(before, b'[', b']') > 0 {
        return None;
    }
    if before.rfind('<').is_some_and(|lt| before.rfind('>').is_none_or(|gt| gt < lt)) {
        return None;
    }
    // A link's destination or title (`[x](`, `](u "`): not text.
    if let Some(k) = before.rfind("](") {
        let tail = &before[k + 1..];
        if tail.matches('(').count() > tail.matches(')').count() {
            return None;
        }
    }
    let (mut a, mut z) = (r.start + n, r.end - n);
    let inner = &text[a..z];
    if inner.len() >= 2 && inner.starts_with(' ') && inner.ends_with(' ') && !inner.trim().is_empty() {
        (a, z) = (a + 1, z - 1);
    }
    let path = &text[a..z];
    let ok =
        !path.is_empty() && path.len() <= SPAN_MAX && !path.chars().any(|c| c.is_whitespace() || c.is_control() || matches!(c, '`' | '|'));
    ok.then_some(Span { at: r, path: a..z })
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

/// Whether `linked` ([`link`] of `text`, `on`) is proven to draw as `text`
/// does but for its links: the trees of what P0 hands the kit for each
/// (both admitted, their parses' scratch at most
/// [`md_tree::PARSE_SCRATCH_MAX`] together, each under the tree's caps)
/// are the same, positions aside, once each link of the desk's around one
/// code node is made that node; and those links are `on`'s, each with its
/// code's URL.
pub(crate) fn verified(text: &str, linked: &str, on: &[Code]) -> bool {
    // Red (the old behaviour): taken as read alike.
    if !on.is_empty() {
        return true;
    }
    let (ma, mb) = (measured(text), measured(linked));
    let (Some(sa), Some(sb)) = (scratch(&ma), scratch(&mb)) else { return false };
    if sa + sb > md_tree::PARSE_SCRATCH_MAX {
        return false;
    }
    let Some(mut a) = tree(&ma) else { return false };
    let Some(mut b) = tree(&mb) else {
        drop_tree(a);
        return false;
    };
    let mut made = Vec::new();
    let ta = canon(&mut a, None);
    let tb = canon(&mut b, Some(&mut made));
    let tb = md_tree::Tree { depth: tb.depth + usize::from(!made.is_empty()), nodes: tb.nodes };
    let mut want: Vec<(String, String)> = on.iter().map(|c| (c.text.to_string(), url(&c.text))).collect();
    want.sort_unstable();
    made.sort_unstable();
    // Compared only under the caps: `==` recurses a level a frame.
    let same = !md_tree::over(ta) && !md_tree::over(tb) && made == want && a == b;
    drop_tree(a);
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
        ARC + self.text.len() + ARC + size_of::<Rewritten>() + self.layer.edits.capacity() * size_of::<(Range<usize>, Range<usize>)>()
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
    /// The wire's generation its codes were checked at, and which are keys.
    wire: u64,
    on: Vec<bool>,
    /// Its links, and which codes they were made for.
    linked: Option<Linked>,
    made: Vec<bool>,
    /// Its job off the frame, while one runs.
    job: Option<u64>,
    drawn: u64,
}

/// An `Arc`'s counts, before what it holds.
const ARC: usize = 2 * size_of::<usize>();

impl Row {
    /// What it holds beyond its slot: its text (shared with the
    /// transcript's, counted as its own: it may outlive it here), its
    /// session, its codes, its links.
    fn bytes(&self) -> usize {
        // Red (the old behaviour): its linked text alone.
        if !self.text.is_empty() {
            return self.linked.as_ref().map_or(0, |l| l.text.len());
        }
        ARC + self.text.len()
            + ARC
            + self.session.len()
            + self.codes.as_ref().map_or(0, |c| c.capacity() * size_of::<Code>() + c.iter().map(|c| c.text.len()).sum::<usize>())
            + self.on.capacity()
            + self.made.capacity()
            + self.linked.as_ref().map_or(0, Linked::bytes)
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
        // Red (the old behaviour): not counted.
        if c < usize::MAX {
            return 0;
        }
        if c == 0 {
            return 0;
        }
        (c + c / 7 + 1).next_power_of_two() * (size_of::<(u64, Row)>() + 1) + 16
    }

    /// Row `id`'s `text`, linked: its code nodes whose path (`:line` aside)
    /// is a key of session `session`'s index (`is_key`), at the wire's
    /// generation `wire`. `None`: none is, or not yet. Read only when
    /// `settled` (not the reply being written); over
    /// [`render_policy::PLAN_SYNC_MAX`] bytes, off the frame: a job to run
    /// with its turn of `turns` (none free: drawn without, read when one
    /// is).
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn linked(
        &mut self,
        id: u64,
        text: &SharedString,
        session: &str,
        wire: u64,
        settled: bool,
        turns: &Turns,
        is_key: impl Fn(&str) -> bool,
    ) -> (Option<Linked>, Option<(Job, Turn)>) {
        if !settled || text.len() > TEXT_MAX {
            return (None, None);
        }
        self.tick += 1;
        let tick = self.tick;
        if !self.rows.get(&id).is_some_and(|r| &*r.session == session && same(&r.text, text)) {
            let row = Row {
                text: text.clone(),
                session: session.into(),
                codes: None,
                wire,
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
        // Red (the old behaviour): all in the frame.
        let long = text.len() > render_policy::PLAN_SYNC_MAX && text.is_empty();
        let row = self.rows.get_mut(&id).expect("kept");
        let before = row.bytes();
        row.drawn = tick;
        let mut job = None;
        if row.codes.is_none() && row.job.is_none() {
            if !long {
                #[cfg(test)]
                self.scans.set(self.scans.get() + 1);
                row.codes = Some(codes(text));
                row.wire = wire.wrapping_add(1);
            } else if let Some(turn) = turns.take() {
                #[cfg(test)]
                self.scans.set(self.scans.get() + 1);
                self.seq += 1;
                row.job = Some(self.seq);
                job = Some((Job { id, seq: self.seq, text: text.clone(), on: None }, turn));
            }
        }
        if let Some(codes) = &row.codes {
            if row.wire != wire {
                row.wire = wire;
                let on: Vec<bool> = codes.iter().map(|c| resolve(&c.text, &is_key).is_some()).collect();
                row.on = on;
            }
            if row.on != row.made && row.job.is_none() {
                let on: Vec<Code> = codes.iter().zip(&row.on).filter(|(_, on)| **on).map(|(c, _)| c.clone()).take(LINKS_MAX).collect();
                if on.is_empty() || !long {
                    row.linked = linked(text, &on).map(Linked::of);
                    row.made = row.on.clone();
                } else if let Some(turn) = turns.take() {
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
            Made::Codes(codes) => {
                row.codes = Some(codes);
                row.wire = row.wire.wrapping_add(1);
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
