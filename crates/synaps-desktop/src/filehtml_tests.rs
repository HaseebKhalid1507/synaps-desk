//! An HTML file's job off the window ([`super`]): which paths are HTML;
//! its phases' reservations, each within the work budget at the caps; and
//! release as ownership (Shady's conditions for slice 3): each phase's
//! memory within its reservation, the reservation exchanged at each
//! handoff and given back only once what it covers is dropped, on
//! whatever thread drops it, whether the job renders, is refused at a
//! phase, finds no room at a phase or is cancelled between phases.

use std::sync::Arc;
use std::thread;

use synaps_client::transcript::reads::{ReadLines, Span};

use super::*;
use crate::filemd::{Assess, Assessed, Landed, Made};
use crate::heap;
use crate::md_tree::PARSE_SCRATCH_MAX;
use crate::tabs::FileMode;
use crate::work::{FILE_WORK_BYTES, Work};

#[test]
fn html_is_known_by_its_extension() {
    for p in ["/w/index.html", "docs/a.htm", "C:\\w\\PAGE.HTML", "x.HtM"] {
        assert!(html(p), "{p}");
    }
    for p in ["/w/a.md", "/w/html", "/w/.html", "/w/a.html.txt", "/w/a.xhtml", "/w/a.shtml", "/w/a.html/", "README"] {
        assert!(!html(p), "{p}");
    }
    assert_eq!(filemd::mode_for("/w/a.html", None), FileMode::Rendered, "D10: Rendered");
    assert_eq!(filemd::mode_for("/w/a.htm", Some(FileMode::Source)), FileMode::Source, "the mode last chosen");
    assert!(filemd::rendered("/w/a.html") && filemd::rendered("/w/a.md") && !filemd::rendered("/w/a.rs"));
}

/// The phases at the caps, each alone within the window's work budget
/// (DESIGN §7.2 *The handoff*): the tree and conversion at once, a read's
/// document with them; the Markdown kept and its assessment; what its
/// plan is handed (the Markdown, or its rewrite, ≤ 2·M) and its parse.
#[test]
fn each_phase_fits_the_work_budget_at_the_caps() {
    let one = html_tree::reserve(RENDER_MAX) + html_md::reserve();
    assert_eq!(scratch(RENDER_MAX, false), one);
    assert_eq!(scratch(RENDER_MAX, true), one + RENDER_MAX + ALLOC, "a read's document");
    assert_eq!(scratch(RENDER_MAX + 1, true), scratch(RENDER_MAX, true), "a file over the cap is refused unread");
    assert_eq!(scratch(100, false), html_tree::reserve(100) + html_md::reserve());
    assert_eq!(kept(10), 10 + 16 + ALLOC);
    assert_eq!(assessment(HTML_MD_MAX), kept(HTML_MD_MAX) + filemd::assess_scratch(HTML_MD_MAX));
    #[cfg(target_pointer_width = "64")]
    assert_eq!(one, 55_535_831, "DESIGN §7.2: 44,467,623 + 11,068,208");
    let phases = [
        ("tree and conversion", scratch(RENDER_MAX, true)),
        ("assessment", assessment(HTML_MD_MAX)),
        ("parse", PARSE_SCRATCH_MAX + 2 * HTML_MD_MAX),
    ];
    for (phase, bytes) in phases {
        assert!(bytes <= FILE_WORK_BYTES, "{phase}: {bytes} B");
    }
}

/// Where a job ended.
#[derive(Debug, PartialEq, Eq)]
enum End {
    /// Its tree or its conversion refused it (phase 1).
    Html(Refused),
    /// No room at phase k.
    NoRoom(u8),
    /// P0 refused it (its assessment or its plan).
    P0,
    /// Handed to its view: the source's bytes.
    Render(usize),
    /// Phase k landed for a tab that no longer waits.
    Cancelled(u8),
}

/// `f` on a thread of its own charged to `account`, and its strict peak
/// there; the thread itself made and joined uncounted.
fn off<T: Send + 'static>(account: usize, f: impl FnOnce() -> T + Send + 'static) -> (T, usize) {
    let was = heap::charging(0);
    let out = thread::spawn(move || {
        heap::charging(account);
        heap::rise_strict(f)
    })
    .join()
    .expect("the phase");
    heap::charging(was);
    (out.0, out.1.max(0) as usize)
}

/// One job, its phases as the window runs them: each off this thread on
/// one of its own (charged to `account`), the handoffs here, as the UI
/// thread makes them (`filemd`'s `md_converted`, `md_assessed`,
/// `md_landed`). `cancel`: phase k lands for a tab that no longer waits.
/// `crowd`: before phase k's handoff, another holder takes all the room.
/// Each phase's peak is within what it reserved.
fn job(w: &mut Work<u32>, account: usize, text: &Arc<str>, lines: Option<ReadLines>, cancel: Option<u8>, crowd: Option<u8>) -> End {
    let Some(guard) = w.guard(scratch(text.len(), lines.is_some())) else { return End::NoRoom(1) };
    let reserved = guard.bytes();
    let one = Convert { text: text.clone(), lines, guard };
    let (converted, peak) = off(account, move || one.run());
    assert!(peak <= reserved, "the tree and conversion: {peak} B of {reserved}");
    if cancel == Some(1) {
        drop(converted);
        return End::Cancelled(1);
    }
    let (md, mut guard) = match converted {
        Converted::Refused(r) => return End::Html(r),
        Converted::Markdown { text, guard } => (text, guard),
    };
    assert_eq!(guard.bytes(), kept(md.len()), "only what's kept");
    let crowded = (crowd == Some(2)).then(|| w.reserve(FILE_WORK_BYTES - w.held()).expect("the rest"));
    if !guard.exchange(assessment(md.len())) {
        drop(md);
        drop(guard);
        w.release(crowded.expect("crowded out"));
        return End::NoRoom(2);
    }
    let reserved = guard.bytes();
    let two = Landed { made: Assess { text: md, lines: None, safe: false }, guard };
    let (landed, peak) = off(account, move || {
        let Landed { made, guard } = two;
        Landed { made: made.run(), guard }
    });
    assert!(peak <= reserved, "the assessment: {peak} B of {reserved}");
    if cancel == Some(2) {
        drop(landed);
        return End::Cancelled(2);
    }
    let Landed { made, mut guard } = landed;
    let (plan, parse) = match made {
        Assessed::Refused(_) => {
            drop(guard);
            return End::P0;
        }
        Assessed::Plan { job, parse } => (job, parse),
    };
    let crowded = (crowd == Some(3)).then(|| w.reserve(FILE_WORK_BYTES - w.held()).expect("the rest"));
    if !guard.exchange(plan.scratch(parse)) {
        drop(plan);
        drop(guard);
        w.release(crowded.expect("crowded out"));
        return End::NoRoom(3);
    }
    let reserved = guard.bytes();
    let three = Landed { made: plan, guard };
    let (landed, peak) = off(account, move || {
        let Landed { made, guard } = three;
        Landed { made: made.run(), guard }
    });
    assert!(peak <= reserved, "the plan: {peak} B of {reserved}");
    if cancel == Some(3) {
        drop(landed);
        return End::Cancelled(3);
    }
    let Landed { made, guard } = landed;
    match made {
        Made::Refused(_) => {
            drop(guard);
            End::P0
        }
        Made::Render { source, .. } => {
            let n = source.len();
            drop(source);
            drop(guard);
            End::Render(n)
        }
    }
}

/// A read's result of `text`'s lines, and its lines.
fn read(text: &str) -> (String, ReadLines) {
    let result: String = text.lines().zip(1u64..).map(|(l, n)| format!("{n}\t{l}\n")).collect();
    let count = text.lines().count() as u64;
    let span = Span { first: 1, count, bytes: 0..result.len() };
    (result, ReadLines { spans: vec![span], total: Some(count), gap: None, stopped: false, cut: false })
}

const ARTICLE: &str = "<!doctype html><html><head><title>t</title><style>p { color: red }</style></head><body>\n\
<h1>Title</h1>\n<p>Some <b>bold</b> and <a href=\"https://example.com/a\">a link</a>, <code>code</code>.</p>\n\
<ul><li>one</li><li>two <i>it</i></li></ul>\n<pre><code class=\"language-rust\">fn f() {}\n</code></pre>\n\
<table><tr><th>a</th><th>b</th></tr><tr><td>1</td><td><code>x|y</code></td></tr></table>\n\
<script>alert(1)</script><img src=\"data:image/png;base64,AAAA\" alt=\"pic\"></body></html>\n";

/// A page: its name, its text, a read's lines, and where its job should
/// end (none: anywhere but no room).
type Page = (String, Arc<str>, Option<ReadLines>, Option<End>);

/// The pages, as the job meets them.
fn pages() -> Vec<Page> {
    let prose: String = (0..2000).map(|i| format!("<p>{}</p>\n", format!("words and more words {i} ").repeat(8))).collect();
    let table: String = format!(
        "<table><tr><th>a</th><th>b</th></tr>{}</table>",
        (0..400).map(|i| format!("<tr><td>{i}</td><td><code>c|{i}</code></td></tr>")).collect::<String>()
    );
    let (result, lines) = read(ARTICLE);
    let mut out = vec![
        ("an article".to_string(), Arc::from(ARTICLE), None, None),
        ("an article read".into(), Arc::from(result.as_str()), Some(lines), None),
        ("prose".into(), Arc::from(prose.as_str()), None, None),
        ("a table".into(), Arc::from(table.as_str()), None, None),
        (
            "over the bound".into(),
            Arc::from(format!("<pre>{}</pre>", "x".repeat(HTML_MD_MAX + 1)).as_str()),
            None,
            Some(End::Html(Refused::Long)),
        ),
        ("over the nodes".into(), Arc::from("<p>x</p>".repeat(HTML_NODES_MAX).as_str()), None, Some(End::Html(Refused::Over(Over::Nodes)))),
        ("a NUL".into(), Arc::from("<p>a\u{0}b</p>"), None, Some(End::Html(Refused::Over(Over::Nul)))),
        ("too deep for P0".into(), Arc::from(format!("{}x", "<blockquote>".repeat(100)).as_str()), None, Some(End::P0)),
    ];
    for (name, page) in html_tree::tests::reproducers(20_000) {
        out.push((name, Arc::from(page.as_str()), None, None));
    }
    out
}

/// Every page's job, and each cancelled after each phase, or crowded out
/// before a phase's handoff: each phase's peak within its reservation;
/// after every change to the budget, the job's heap no more than the
/// budget holds (a phase's memory dropped before its guard, on whatever
/// thread); at the end nothing held, nothing left.
#[test]
fn each_phase_holds_its_memory_within_its_reservation_and_gives_it_back_after() {
    let account = heap::mine();
    // Its inputs made uncounted, and what a first parse and conversion
    // make once (the atom set's table).
    let was = heap::charging(0);
    let pages = pages();
    let mut w0: Work<u32> = Work::default();
    let _ = job(&mut w0, 0, &pages[0].1, None, None, None);
    let mut runs = Vec::new();
    for (name, text, lines, want) in &pages {
        runs.push((name.clone(), text.clone(), lines.clone(), None, None, want.as_ref()));
    }
    let article = &pages[0];
    for k in 1..=3 {
        runs.push((format!("cancelled after phase {k}"), article.1.clone(), None, Some(k), None, None));
    }
    for k in 2..=3 {
        runs.push((format!("crowded out before phase {k}"), article.1.clone(), None, None, Some(k), None));
    }
    let mut ends = Vec::with_capacity(runs.len());
    heap::charging(was);
    for (name, text, lines, cancel, crowd, want) in runs {
        let mut w: Work<u32> = Work::default();
        w.watch(account, 64);
        let base = heap::held_by(account);
        let end = job(&mut w, account, &text, lines, cancel, crowd);
        let (held, left) = (w.held(), heap::held_by(account) - base);
        let seen = w.seen();
        assert!(!seen.is_empty(), "{name}: watched");
        for (i, &(heap, held)) in seen.iter().enumerate() {
            assert!(heap - base <= held as isize, "{name}: change {i}: {} B live, {held} B held: {seen:?}", heap - base);
        }
        assert_eq!((held, left), (0, 0), "{name}: all given back, nothing left ({end:?})");
        assert!(w.peak() <= FILE_WORK_BYTES, "{name}");
        match (cancel, crowd, want) {
            (Some(k), _, _) => assert_eq!(end, End::Cancelled(k), "{name}"),
            (_, Some(k), _) => assert_eq!(end, End::NoRoom(k), "{name}"),
            (_, _, Some(want)) => assert_eq!(&end, want, "{name}"),
            _ => assert!(!matches!(end, End::NoRoom(_)), "{name}: {end:?}"),
        }
        ends.push(format!("{name}: {end:?}, peak {} B", w.peak()));
    }
    eprintln!("{}", ends.join("\n"));
    for name in ["an article", "an article read", "prose", "a table"] {
        assert!(ends.iter().any(|e| e.starts_with(&format!("{name}: Render("))), "{name} rendered: {ends:?}");
    }
}

/// No room for the first phase: nothing starts, nothing is held.
#[test]
fn no_room_for_the_tree_starts_nothing() {
    let text: Arc<str> = Arc::from(ARTICLE);
    let mut w: Work<u32> = Work::with_cap(scratch(text.len(), false) - 1);
    assert_eq!(job(&mut w, 0, &text, None, None, None), End::NoRoom(1));
    assert_eq!((w.held(), w.peak(), w.refused), (0, 0, 1));
    let mut w: Work<u32> = Work::with_cap(scratch(text.len(), false));
    assert!(matches!(job(&mut w, 0, &text, None, None, None), End::Render(_)), "at the cap: it fits");
    assert_eq!(w.held(), 0);
}

/// A refusal on the worker gives the reservation back there, as its tree
/// is dropped: before the job lands anywhere.
#[test]
fn a_refused_tree_gives_its_reservation_back_on_its_thread() {
    let text: Arc<str> = Arc::from("<p>x</p>".repeat(HTML_NODES_MAX).as_str());
    let mut w: Work<u32> = Work::default();
    let guard = w.guard(scratch(text.len(), false)).expect("fits");
    let one = Convert { text, lines: None, guard };
    let (converted, held) = {
        let w = &w;
        thread::scope(|s| s.spawn(move || (one.run(), w.held())).join().expect("the phase"))
    };
    assert!(matches!(converted, Converted::Refused(Refused::Over(Over::Nodes))), "{converted:?}");
    assert_eq!((held, w.held()), (0, 0), "given back on the worker");
}

/// The Markdown written is kept alone into the next phase: the tree and
/// the converter's scratch given back as they die, on the worker.
#[test]
fn a_tree_written_keeps_only_its_markdown() {
    let text: Arc<str> = Arc::from(ARTICLE);
    let mut w: Work<u32> = Work::default();
    let guard = w.guard(scratch(text.len(), false)).expect("fits");
    let Converted::Markdown { text: md, guard } = (Convert { text: text.clone(), lines: None, guard }).run() else { panic!("written") };
    assert_eq!(*md, *html_md::convert(&html_tree::parse(&text)).expect("written"));
    assert_eq!((guard.bytes(), w.held()), (kept(md.len()), kept(md.len())));
    assert!(!md.contains("alert") && !md.contains("color") && md.contains("# Title"), "{md}");
    drop(md);
    drop(guard);
    assert_eq!(w.held(), 0);
}

/// The witness itself: a guard dropped before what it covers is seen (the
/// job's heap over what the budget holds at that change); dropped after,
/// it isn't.
#[test]
fn the_witness_sees_a_guard_dropped_before_its_memory() {
    let account = heap::mine();
    for early in [true, false] {
        let mut w: Work<u32> = Work::default();
        w.watch(account, 8);
        let base = heap::held_by(account);
        let guard = w.guard(4096).expect("fits");
        let (_, _) = off(account, move || {
            let memory = vec![1u8; 4000];
            if early {
                drop(guard);
                drop(memory);
            } else {
                drop(memory);
                drop(guard);
            }
        });
        let over = w.seen().iter().any(|&(heap, held)| heap - base > held as isize);
        assert_eq!(over, early, "dropped early: {early}");
    }
}
