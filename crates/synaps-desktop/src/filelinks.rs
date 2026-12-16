//! Transcript links to files (file-viewer DESIGN §5, §7.2): an inline code
//! span whose text is a path key of the pane's session's index, optionally
//! with `:line`, becomes a link through P0's handler
//! ([`crate::render_policy::Link::File`]); a click opens its file tab. Nothing
//! else is linked, and nothing is probed: a key is a path the wire carried
//! a call of.
//!
//! - **Spans** ([`spans`]): backticks paired as the parser pairs them,
//!   outside fenced code, indented lines and reference definitions; a span
//!   is taken only if its line (and its table cell) pairs it whatever the
//!   lines around it are, and never inside link text or an autolink, so a
//!   link never moves another span's backticks. A doubtful span (after a
//!   fence that may be in a list or a quote, say) is left as it is, never
//!   made a link of something else.
//! - **The layer** ([`link`]): `[` before a span and `](synaps-file:…)` after
//!   it, as edits ([`Rewritten`]), so find maps through it as it maps
//!   through the allowlist's. The parser is handed the linked text, and P0
//!   plans and measures it as any text.
//! - **Per row** ([`Links`]): its spans found when its text changes, checked
//!   against the index when the wire changed, its layer made again only
//!   if which spans are keys changed. At rest nothing runs.

use std::collections::HashMap;
use std::ops::Range;
use std::sync::Arc;

use gpui_kit::SharedString;

use crate::md_prepass::Rewritten;

/// A link's scheme: the desk's own, handled by the desk, never the OS's.
pub(crate) const SCHEME: &str = "synaps-file:";
/// Links made in one message at most.
pub(crate) const LINKS_MAX: usize = 64;
/// A code span longer than this (bytes) is never taken for a path.
pub(crate) const SPAN_MAX: usize = 1024;
/// A message longer than this (bytes) gets no links: its spans aren't
/// looked for.
pub(crate) const TEXT_MAX: usize = 256 * 1024;
/// Rows whose links are kept, and their linked texts' bytes, at most (the
/// rows drawn longest ago go first).
pub(crate) const ROWS_MAX: usize = 256;
pub(crate) const LINKED_BYTES: usize = 4 << 20;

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
    // Red: none found yet.
    if !text.is_empty() {
        return out;
    }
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
    if !doubt && fence.is_none() && ifence.is_none() {
        block(text, &lines, &mut out);
    }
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

/// `text` with its spans that are keys (`on`, a span each) made links: `[`
/// before each, `](synaps-file:…)` after, at most [`LINKS_MAX`]. `None`:
/// none is.
pub(crate) fn link(text: &str, spans: &[Span], on: &[bool]) -> Option<Rewritten> {
    if !on.contains(&true) {
        return None;
    }
    let mut out = String::with_capacity(text.len() + 64);
    let mut edits = Vec::new();
    let mut from = 0;
    for (s, _) in spans.iter().zip(on).filter(|(_, on)| **on).take(LINKS_MAX) {
        out.push_str(&text[from..s.at.start]);
        let o = out.len();
        out.push('[');
        edits.push((s.at.start..s.at.start, o..o + 1));
        out.push_str(&text[s.at.clone()]);
        let o = out.len();
        out.push_str("](");
        out.push_str(SCHEME);
        encode(&text[s.path.clone()], &mut out);
        out.push(')');
        edits.push((s.at.end..s.at.end, o..out.len()));
        from = s.at.end;
    }
    out.push_str(&text[from..]);
    Some(Rewritten { text: out, edits })
}

/// A row's text with its links: what its view is handed, and the edits
/// that made it from the text as written (find maps through them).
#[derive(Clone, Debug)]
pub(crate) struct Linked {
    pub(crate) text: SharedString,
    pub(crate) layer: Arc<Rewritten>,
}

/// One row's links as last made.
#[derive(Debug)]
struct Row {
    text: SharedString,
    session: Arc<str>,
    /// The wire's generation its spans were checked at.
    wire: u64,
    spans: Vec<Span>,
    on: Vec<bool>,
    linked: Option<Linked>,
    drawn: u64,
}

/// A pane's markdown rows' links, by item id.
#[derive(Debug, Default)]
pub(crate) struct Links {
    rows: HashMap<u64, Row>,
    /// The linked texts' bytes.
    bytes: usize,
    tick: u64,
    /// Times a row's spans were looked for (tests: never at rest).
    #[cfg(test)]
    pub(crate) scans: std::cell::Cell<u32>,
}

/// Whether `a` and `b` are the same text (the same string first).
fn same(a: &str, b: &str) -> bool {
    (a.as_ptr() == b.as_ptr() && a.len() == b.len()) || a == b
}

impl Links {
    /// Row `id`'s `text`, linked: its spans whose path (`:line` aside) is a
    /// key of session `session`'s index (`is_key`), at the wire's
    /// generation `wire`. `None`: none is.
    pub(crate) fn linked(
        &mut self,
        id: u64,
        text: &SharedString,
        session: &str,
        wire: u64,
        is_key: impl Fn(&str) -> bool,
    ) -> Option<Linked> {
        let text_str: &str = text;
        self.tick += 1;
        let tick = self.tick;
        let fresh = !self.rows.get(&id).is_some_and(|r| &*r.session == session && same(&r.text, text));
        if fresh {
            #[cfg(test)]
            self.scans.set(self.scans.get() + 1);
            let row = Row {
                text: text.clone(),
                session: session.into(),
                wire: wire.wrapping_add(1),
                spans: spans(text_str),
                on: Vec::new(),
                linked: None,
                drawn: tick,
            };
            if let Some(old) = self.rows.insert(id, row) {
                self.bytes -= old.linked.map_or(0, |l| l.text.len());
            }
        }
        let row = self.rows.get_mut(&id).expect("kept");
        row.drawn = tick;
        if row.wire != wire {
            row.wire = wire;
            let on: Vec<bool> = row.spans.iter().map(|s| resolve(&text_str[s.path.clone()], &is_key).is_some()).collect();
            if on != row.on || fresh {
                self.bytes -= row.linked.as_ref().map_or(0, |l| l.text.len());
                row.linked = link(text_str, &row.spans, &on).map(|w| {
                    let Rewritten { text, edits } = w;
                    Linked { text: text.into(), layer: Arc::new(Rewritten { text: String::new(), edits }) }
                });
                self.bytes += row.linked.as_ref().map_or(0, |l| l.text.len());
                row.on = on;
            }
        }
        let out = row.linked.clone();
        while self.rows.len() > ROWS_MAX || self.bytes > LINKED_BYTES {
            let old = self.rows.iter().filter(|(k, _)| **k != id).min_by_key(|(_, r)| r.drawn).map(|(&k, _)| k);
            let Some(r) = old.and_then(|k| self.rows.remove(&k)) else { break };
            self.bytes -= r.linked.map_or(0, |l| l.text.len());
        }
        out
    }

    /// Row `id`'s links, if made for `text` (as written): what find maps
    /// its matches through.
    pub(crate) fn of(&self, id: u64, text: &str) -> Option<Linked> {
        self.rows.get(&id).filter(|r| same(&r.text, text)).and_then(|r| r.linked.clone())
    }
}

#[cfg(test)]
#[path = "filelinks_tests.rs"]
mod tests;
