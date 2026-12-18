//! HTML file tabs in the window ([`crate::filehtml`], DESIGN §7.2 option
//! A, slice 3; §7.4): a complete HTML file opens Rendered through P0's
//! Markdown path only, and switches to Source and back; over a cap of its
//! tree, its conversion or P0's it shows its Source, saying which; its job
//! runs off the UI thread, each phase reserved before it runs, its turn
//! held throughout; no room at any phase, or a tab that stops wanting it
//! between phases, gives back everything once its memory is dropped; HTML,
//! Markdown and another holder's jobs keep the aggregate within the
//! budget; the closed path (no kit HTML anywhere; Shady's #184 reproducers
//! through the real route); and the mode chosen is the next HTML file's.

use gpui_kit::{Entity, TestAppContext};
use serde_json::json;

use super::answer_tests::has;
use super::filemd_ui_tests::{click, demo, done, frame, mode, read, rendered, show, until, words, wrote};
use super::settle;
use crate::app::AppView;
use crate::filehtml;
use crate::filemd::NotRendered;
use crate::html_md::{self, HTML_MD_MAX, Refused};
use crate::html_tree::{self, HTML_NODES_MAX, Over};
use crate::md_prepass::RENDER_MAX;
use crate::tabs::FileMode;
use crate::work::{FILE_WORK_BYTES, Work};

const PAGE: &str = "<!doctype html><html><head><title>t</title><style>p { color: red }</style></head><body>\n\
<h1>Title</h1>\n<p>Some <b>bold</b> text and <a href=\"https://example.com/a\">a link</a>.</p>\n\
<ul><li>one</li><li>two</li></ul>\n<script>alert(1)</script>\n</body></html>\n";

/// `html` as P0 is handed it: its Markdown, as the converter writes it.
fn md_of(html: &str) -> String {
    html_md::convert(&html_tree::parse(html)).expect("written")
}

fn page_md() -> String {
    md_of(PAGE)
}

/// The work budget: held, the most held, and whether a job runs.
fn work(cx: &mut TestAppContext, view: &Entity<AppView>) -> (usize, usize, bool) {
    view.read_with(cx, |v, _| (v.model.open_files.wire.work.held(), v.model.open_files.wire.work.peak(), v.files_busy()))
}

/// A complete HTML file opens Rendered: its view is handed its Markdown
/// (P0's route: no tag, no script, no style), drawn, no Source rows.
/// Source shows its lines and lets the view go; Rendered makes it again.
#[gpui_kit::test]
fn an_html_file_opens_rendered_through_p0_and_switches_to_source(cx: &mut TestAppContext) {
    let (w, view, _e) = demo(cx);
    let raw = wrote(cx, &view, "docs/page.html", "p1", PAGE);
    let tab = show(cx, w, &view, &raw, false);
    assert_eq!(mode(cx, &view, tab), FileMode::Rendered, "an HTML file opens Rendered (D10)");
    done(cx, w, &view);
    let (source, text) = rendered(cx, &view, tab).expect("its view");
    assert_eq!(source, page_md(), "handed its Markdown");
    assert!(text.contains("Title") && text.contains("bold") && text.contains("a link"), "{text:?}");
    assert!(!text.contains('<') && !text.contains("alert") && !text.contains("color") && !text.contains("**"), "{text:?}");
    assert!(has(cx, w, format!("file-md {tab}")) && !has(cx, w, "file-line 1".into()), "its view, no Source rows");
    assert!(has(cx, w, "file-mode on Rendered".into()) && has(cx, w, "file-open Open in browser…".into()));
    let (shows, _, lines) = words(cx, &view);
    assert_eq!(shows, FileMode::Rendered);
    assert!(lines.is_empty(), "{lines:?}");
    click(cx, w, "file-mode Source");
    assert!(has(cx, w, "file-text 1".into()) && !has(cx, w, format!("file-md {tab}")), "its lines");
    assert!(rendered(cx, &view, tab).is_none(), "its view let go");
    click(cx, w, "file-mode Rendered");
    done(cx, w, &view);
    assert_eq!(rendered(cx, &view, tab).map(|r| r.0), Some(page_md()), "made again");
    assert_eq!(view.read_with(cx, |v, _| v.file_views.md.started), 2, "its second job");
    assert_eq!(work(cx, &view).0, 0, "nothing held");
}

/// Over a cap of its tree, its conversion or P0's, or not a whole file:
/// its Source, saying which, nothing held, and not tried again.
#[gpui_kit::test]
fn an_html_file_it_cannot_render_shows_its_source_and_says_which_cap(cx: &mut TestAppContext) {
    let cases: Vec<(&str, String, String)> = vec![
        ("nodes", "<p>x</p>\n".repeat(HTML_NODES_MAX), filehtml::words(Refused::Over(Over::Nodes))),
        ("depth", format!("{}x\n", "<div>".repeat(200)), filehtml::words(Refused::Over(Over::Depth))),
        ("long", format!("<pre>{}</pre>\n", "x\n".repeat(HTML_MD_MAX / 2 + 1)), filehtml::words(Refused::Long)),
        ("P0's depth", format!("{}x\n", "<blockquote>".repeat(100)), "too complex to render safely; showing the source".into()),
        ("large", format!("<p>{}</p>\n", "x".repeat(RENDER_MAX)), NotRendered::Large.words()),
    ];
    let (w, view, _e) = demo(cx);
    for (i, (case, text, want)) in cases.iter().enumerate() {
        let raw = wrote(cx, &view, &format!("docs/{i}.html"), &format!("c{i}"), text);
        let tab = show(cx, w, &view, &raw, true);
        done(cx, w, &view);
        let (shows, _, lines) = words(cx, &view);
        assert_eq!((mode(cx, &view, tab), shows), (FileMode::Rendered, FileMode::Source), "{case}");
        assert!(lines.contains(want), "{case}: {lines:?}");
        assert!(has(cx, w, "file-text 1".into()) && rendered(cx, &view, tab).is_none(), "{case}");
        assert_eq!(work(cx, &view).0, 0, "{case}: nothing held");
        let started = view.read_with(cx, |v, _| v.file_views.md.started);
        settle(cx, w, 8);
        assert_eq!(view.read_with(cx, |v, _| v.file_views.md.started), started, "{case}: tried once");
    }
    // A read's lines: only part of the file.
    let part = read(
        cx,
        w,
        &view,
        "docs/part.html",
        "toolu_h1",
        json!({"offset": 2, "limit": 2}),
        "3\t<p>three</p>\n4\t<p>four</p>\n\n... (6 more lines)",
    );
    let tab = show(cx, w, &view, &part, true);
    done(cx, w, &view);
    assert!(words(cx, &view).2.contains(&NotRendered::Partial.words()));
    assert!(rendered(cx, &view, tab).is_none());
    // A whole read renders its lines, as a document.
    let whole = read(cx, w, &view, "docs/whole.html", "toolu_h2", json!({}), "1\t<h2>Whole</h2>\n2\t<p>read</p>\n");
    let tab = show(cx, w, &view, &whole, true);
    done(cx, w, &view);
    assert_eq!(rendered(cx, &view, tab).map(|r| r.0), Some(md_of("<h2>Whole</h2>\n<p>read</p>\n")));
}

/// Never parsed on the UI thread: its tree and conversion are a job off
/// it, then its assessment and plan, and its view has parsed nothing in
/// the frame that hands it its Markdown.
#[gpui_kit::test]
fn an_html_files_job_runs_off_the_ui_thread(cx: &mut TestAppContext) {
    let (w, view, _e) = demo(cx);
    let raw = wrote(cx, &view, "docs/page.html", "p1", PAGE);
    crate::wakes::start();
    let tab = show(cx, w, &view, &raw, false);
    done(cx, w, &view);
    let notes = crate::wakes::take();
    let md = page_md();
    for want in [
        format!("html file {tab} written off the frame, {} bytes", PAGE.len()),
        format!("html file {tab} written: {} bytes of Markdown, {} B kept", md.len(), filehtml::kept(md.len())),
        format!("markdown file view {tab} handed {} bytes, parsed 0 in the frame", md.len()),
    ] {
        assert!(notes.contains(&want), "{want}: {notes:?}");
    }
    assert!(notes.iter().any(|n| n.starts_with(&format!("markdown file plan {tab} made in"))), "{notes:?}");
}

/// The job's turn and reservation through its phases, a task at a time:
/// its tree and conversion's whole reservation; once its tree has died,
/// only its Markdown's; its assessment's, admitted as that lands; its
/// plan's, until its view's parse lands; then nothing, the turn given
/// back. Never two at once, never past the budget.
#[gpui_kit::test]
fn each_phase_is_reserved_before_it_runs_and_the_turn_held_throughout(cx: &mut TestAppContext) {
    let (w, view, _e) = demo(cx);
    let raw = wrote(cx, &view, "docs/page.html", "p1", PAGE);
    let tab = until(cx, &view, &raw, "converting");
    let md = page_md().len();
    let mut seen: Vec<(Option<&'static str>, Option<&'static str>, usize)> = Vec::new();
    for _ in 0..400 {
        let (state, phase) = view.read_with(cx, |v, _| (v.md_state(tab), v.md_phase(tab)));
        let (held, peak, busy) = work(cx, &view);
        assert!(peak <= FILE_WORK_BYTES);
        assert_eq!(busy, state != Some("ready"), "its turn held until its view's parse lands ({state:?})");
        if seen.last() != Some(&(state, phase, held)) {
            seen.push((state, phase, held));
        }
        if state == Some("ready") {
            break;
        }
        if !cx.executor().tick() {
            frame(cx, w, &view);
        }
    }
    let at = |p: &str, held: Option<usize>| seen.iter().position(|&(_, q, h)| q == Some(p) && held.is_none_or(|n| n == h));
    let one = at("convert", Some(filehtml::scratch(PAGE.len(), false))).unwrap_or_else(|| panic!("the tree and conversion's: {seen:?}"));
    let kept = at("convert", Some(filehtml::kept(md))).unwrap_or_else(|| panic!("its tree dead, its Markdown's: {seen:?}"));
    let two = at("assess", Some(filehtml::assessment(md))).unwrap_or_else(|| panic!("its assessment's: {seen:?}"));
    let three = at("plan", None).unwrap_or_else(|| panic!("its plan's: {seen:?}"));
    let parse = at("parse", None).unwrap_or_else(|| panic!("its view's parse: {seen:?}"));
    assert!(one < kept && kept < two && two < three && three < parse, "in order: {seen:?}");
    let plan = seen[three].2;
    assert!(plan > filehtml::assessment(md), "its plan's, more than its assessment's: {seen:?}");
    assert!(seen[three..=parse].iter().all(|&(_, _, h)| h == plan), "held until its parse lands: {seen:?}");
    assert_eq!(seen.last(), Some(&(Some("ready"), None, 0)), "then nothing");
    assert_eq!(rendered(cx, &view, tab).map(|r| r.0), Some(page_md()));
}

/// No room at each phase: its Source, saying so, and nothing it held still
/// held (another holder takes the room as the phase before lands).
#[gpui_kit::test]
fn no_room_at_any_phase_shows_the_source_and_holds_nothing(cx: &mut TestAppContext) {
    // The first: never started.
    let (w, view, _e) = demo(cx);
    view.update(cx, |v, _| v.model.open_files.wire.work = Work::with_cap(filehtml::scratch(PAGE.len(), false) - 1));
    let raw = wrote(cx, &view, "docs/page.html", "p1", PAGE);
    show(cx, w, &view, &raw, false);
    done(cx, w, &view);
    assert!(words(cx, &view).2.contains(&NotRendered::NoRoom.words()));
    assert_eq!(view.read_with(cx, |v, _| v.file_views.md.started), 0, "never started");
    assert_eq!(work(cx, &view).0, 0);
    // The assessment: the room taken once its tree has died; the plan's:
    // taken while it's assessed (its plan's is more than its
    // assessment's).
    let md = page_md().len();
    let cases = [("assessment", "converting", filehtml::kept(md)), ("plan", "planning", filehtml::assessment(md))];
    for (case, state, held) in cases {
        let (w, view, _e) = demo(cx);
        let raw = wrote(cx, &view, "docs/page.html", "p1", PAGE);
        let tab = until(cx, &view, &raw, state);
        for _ in 0..100 {
            if work(cx, &view).0 == held {
                break;
            }
            assert!(cx.executor().tick(), "{case}: never {held} B held");
        }
        assert_eq!(view.read_with(cx, |v, _| v.md_state(tab)), Some(state), "{case}: not landed yet");
        let crowd = view.update(cx, |v, _| {
            let work = &mut v.model.open_files.wire.work;
            work.reserve(FILE_WORK_BYTES - work.held()).expect("the rest")
        });
        done(cx, w, &view);
        assert!(words(cx, &view).2.contains(&NotRendered::NoRoom.words()), "{case}: {:?}", words(cx, &view).2);
        assert!(rendered(cx, &view, tab).is_none(), "{case}");
        let (held, peak, busy) = work(cx, &view);
        assert_eq!((held, busy), (crowd.bytes(), false), "{case}: only the other holder's");
        assert!(peak <= FILE_WORK_BYTES, "{case}");
        view.update(cx, |v, _| v.model.open_files.wire.work.release(crowd));
        assert_eq!(work(cx, &view).0, 0, "{case}");
    }
}

/// A tab that stops wanting its job (closed, or switched to Source) while
/// a phase runs, or after it ran and before it landed: the job keeps its
/// turn and its reservation until its phase lands, on nothing; then all is
/// given back, no view made. And between handoffs: a phase landed, the
/// next not yet run.
#[gpui_kit::test]
fn a_cancel_at_any_phase_lands_on_nothing_and_gives_everything_back(cx: &mut TestAppContext) {
    let md = page_md().len();
    let cases = [
        ("closed as it converts", "converting", filehtml::scratch(PAGE.len(), false), true),
        ("Source after its tree died", "converting", filehtml::kept(md), false),
        ("closed as it's assessed", "planning", filehtml::assessment(md), true),
        ("Source as it parses", "parsing", 0, false),
    ];
    for (case, state, held, close) in cases {
        let (w, view, _e) = demo(cx);
        let raw = wrote(cx, &view, "docs/page.html", "p1", PAGE);
        let tab = until(cx, &view, &raw, state);
        for _ in 0..100 {
            if held == 0 || work(cx, &view).0 == held {
                break;
            }
            assert!(cx.executor().tick(), "{case}: never {held} B held");
        }
        assert_eq!(view.read_with(cx, |v, _| v.md_state(tab)), Some(state), "{case}");
        view.update(cx, |v, cx| {
            if close {
                let ix = v.model.tabs.iter().position(|t| t.id == tab).expect("its tab");
                v.model.tabs.close(ix);
            } else {
                v.file_mode(tab, FileMode::Source);
            }
            cx.notify();
        });
        frame(cx, w, &view);
        let (now, _, busy) = work(cx, &view);
        assert!(busy && now > 0, "{case}: its turn and reservation kept until it lands ({now} B)");
        done(cx, w, &view);
        assert_eq!(work(cx, &view).0, 0, "{case}: all given back");
        assert!(rendered(cx, &view, tab).is_none(), "{case}: no view");
        assert!(view.read_with(cx, |v, _| v.model.open_files.views.balanced()), "{case}");
    }
}

/// Two HTML files and a Markdown file in three panes, and another holder
/// beside them: one job at a time, the budget never past its cap at any
/// task; with the holder's room taken, an HTML file's first phase is
/// refused (its Source says so) while the Markdown file's fits and
/// renders; the holder gone, the next version renders.
#[gpui_kit::test]
fn html_and_markdown_jobs_take_turns_and_the_aggregate_holds(cx: &mut TestAppContext) {
    use super::fileview_ui_tests::{open_in, panes, roomy};
    for crowd in [0, 30 << 20] {
        let (w, view, _e) = roomy(cx);
        let a = wrote(cx, &view, "docs/a.html", "a1", PAGE);
        let b = wrote(cx, &view, "docs/b.html", "b1", &PAGE.replace("Title", "Other"));
        let m = wrote(cx, &view, "docs/c.md", "c1", super::filemd_ui_tests::GUIDE);
        let other = view.update(cx, |v, _| (crowd > 0).then(|| v.model.open_files.wire.work.reserve(crowd).expect("fits")));
        let ids = panes(cx, w, &view, 3);
        let tabs = [open_in(cx, &view, ids[0], &a, 1), open_in(cx, &view, ids[1], &b, 1), open_in(cx, &view, ids[2], &m, 1)];
        for _ in 0..4000 {
            let (held, peak, _) = work(cx, &view);
            assert!(held <= FILE_WORK_BYTES && peak <= FILE_WORK_BYTES, "{crowd}: {held} B, {peak} B at most");
            let states: Vec<_> = view.read_with(cx, |v, _| tabs.iter().map(|t| v.md_state(*t)).collect());
            if !cx.executor().tick() {
                let rest = view.read_with(cx, |v, _| v.model.open_files.wire.work.queued() == 0 && !v.files_busy());
                if rest && states.iter().all(|s| matches!(s, Some("ready" | "no room"))) {
                    break;
                }
                frame(cx, w, &view);
            }
        }
        let states: Vec<_> = view.read_with(cx, |v, _| tabs.iter().map(|t| v.md_state(*t)).collect());
        let (held, peak, busy) = work(cx, &view);
        if crowd == 0 {
            assert_eq!(states, [Some("ready"); 3], "all three rendered");
            assert_eq!((held, busy), (0, false));
        } else {
            assert_eq!(states, [Some("no room"), Some("no room"), Some("ready")], "the HTML files' first phase refused; the Markdown fits");
            assert_eq!((held, busy), (crowd, false), "only the other holder's");
            assert!(filehtml::scratch(PAGE.len(), false) + crowd > FILE_WORK_BYTES);
        }
        assert!(peak <= FILE_WORK_BYTES, "{crowd}: {peak} B at most");
        if let Some(j) = other {
            view.update(cx, |v, _| v.model.open_files.wire.work.release(j));
            wrote(cx, &view, "docs/a.html", "a2", "<h3>Again</h3>\n");
            settle(cx, w, 8);
            done(cx, w, &view);
            assert_eq!(rendered(cx, &view, tabs[0]).map(|r| r.0), Some(md_of("<h3>Again</h3>\n")), "its next version rendered");
            assert_eq!(work(cx, &view).0, 0);
        }
    }
}

/// R195-02: a Markdown tab waiting for its turn while an HTML pane keeps
/// being written (each version heard as its job runs, which then lands on
/// nothing), whichever pane is drawn first: each new version waits behind
/// it, so it starts as the HTML job in hand lands, none ahead of it, and
/// renders while the writes go on; the HTML file's last version renders.
#[gpui_kit::test]
fn a_waiting_markdown_tab_starts_while_an_html_pane_keeps_changing(cx: &mut TestAppContext) {
    use super::fileview_ui_tests::{open_in, panes, roomy};
    const WRITES: usize = 8;
    let page = |n: usize| PAGE.replace("Title", &format!("Title {n}"));
    for first in [0, 1] {
        let (w, view, _e) = roomy(cx);
        let html = wrote(cx, &view, "docs/live.html", "h0", &page(0));
        let md = wrote(cx, &view, "docs/still.md", "m0", super::filemd_ui_tests::GUIDE);
        let ids = panes(cx, w, &view, 2);
        let h = open_in(cx, &view, ids[first], &html, 1);
        for _ in 0..400 {
            if view.read_with(cx, |v, _| v.md_phase(h)).is_some() {
                break;
            }
            if !cx.executor().tick() {
                frame(cx, w, &view);
            }
        }
        assert!(view.read_with(cx, |v, _| v.md_phase(h)).is_some(), "{first}: its job runs");
        let m = open_in(cx, &view, ids[1 - first], &md, 1);
        frame(cx, w, &view);
        assert_eq!(view.read_with(cx, |v, _| v.md_phase(m)), None, "{first}: it waits");
        let from = view.read_with(cx, |v, _| v.file_views.md.started);
        let (mut writes, mut written_at, mut ahead) = (0, None, None);
        for _ in 0..8000 {
            let (s, hp, phase, state) = view.read_with(cx, |v, _| (v.file_views.md.started, v.md_phase(h), v.md_phase(m), v.md_state(m)));
            if ahead.is_none() && phase.is_some() {
                ahead = Some(s - from - 1);
            }
            // Each HTML job in hand: its file written again.
            if hp.is_some() && written_at != Some(s) && writes < WRITES {
                writes += 1;
                written_at = Some(s);
                wrote(cx, &view, "docs/live.html", &format!("h{writes}"), &page(writes));
                continue;
            }
            if writes == WRITES && state == Some("ready") {
                break;
            }
            if !cx.executor().tick() {
                frame(cx, w, &view);
            }
        }
        let ahead = ahead.expect("it started");
        assert_eq!(ahead, 0, "{first}: {ahead} HTML jobs started ahead of it");
        assert_eq!(writes, WRITES, "{first}: the HTML pane went on changing");
        done(cx, w, &view);
        assert_eq!(view.read_with(cx, |v, _| v.md_state(m)), Some("ready"), "{first}");
        assert_eq!(rendered(cx, &view, h).map(|r| r.0), Some(md_of(&page(WRITES))), "{first}: its last version");
        assert_eq!(work(cx, &view).0, 0, "{first}");
    }
}

/// R195-02: two Markdown tabs waiting behind an HTML file's job, in the
/// order they asked, whichever pane is drawn first; the first written
/// again while it waits keeps its place (its new version in it): it
/// starts first, with its new version, then the other.
#[gpui_kit::test]
fn a_waiting_tabs_new_version_keeps_its_place(cx: &mut TestAppContext) {
    use super::filemd_ui_tests::GUIDE;
    use super::fileview_ui_tests::{open_in, panes, roomy};
    for (pa, pb) in [(1, 2), (2, 1)] {
        let (w, view, _e) = roomy(cx);
        let html = wrote(cx, &view, "docs/first.html", "h0", PAGE);
        let ma = wrote(cx, &view, "docs/a.md", "a0", GUIDE);
        let mb = wrote(cx, &view, "docs/b.md", "b0", GUIDE);
        let ids = panes(cx, w, &view, 3);
        let h = open_in(cx, &view, ids[0], &html, 1);
        for _ in 0..400 {
            if view.read_with(cx, |v, _| v.md_phase(h)).is_some() {
                break;
            }
            if !cx.executor().tick() {
                frame(cx, w, &view);
            }
        }
        assert!(view.read_with(cx, |v, _| v.md_phase(h)).is_some(), "{pa}: its job runs");
        let a = open_in(cx, &view, ids[pa], &ma, 1);
        frame(cx, w, &view);
        let b = open_in(cx, &view, ids[pb], &mb, 1);
        frame(cx, w, &view);
        let next = "# A again\n\nWritten while it waited.\n";
        wrote(cx, &view, "docs/a.md", "a1", next);
        frame(cx, w, &view);
        assert_eq!(view.read_with(cx, |v, _| (v.md_phase(a), v.md_phase(b))), (None, None), "{pa}: both wait");
        let from = view.read_with(cx, |v, _| v.file_views.md.started);
        let mut first = None;
        for _ in 0..4000 {
            let (sa, sb) = view.read_with(cx, |v, _| (v.md_phase(a), v.md_phase(b)));
            if sa.is_some() || sb.is_some() {
                first = Some(if sa.is_some() { a } else { b });
                break;
            }
            if !cx.executor().tick() {
                frame(cx, w, &view);
            }
        }
        assert_eq!(first, Some(a), "{pa}: the first to ask starts first");
        done(cx, w, &view);
        assert_eq!(rendered(cx, &view, a).map(|r| r.0).as_deref(), Some(next), "{pa}: its new version");
        assert_eq!(rendered(cx, &view, b).map(|r| r.0).as_deref(), Some(GUIDE), "{pa}: then the other");
        let started = view.read_with(cx, |v, _| v.file_views.md.started) - from;
        assert_eq!(started, 2, "{pa}: one job each, the first's for its new version");
        assert_eq!(work(cx, &view).0, 0, "{pa}");
    }
}

/// The closed path (DESIGN §7.2, A's gates): no source of the desk's names
/// the kit's HTML path.
#[test]
fn the_desk_never_names_the_kits_html_path() {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let names = [concat!("TextViewState", "::html"), concat!("TextView", "::html"), concat!("base", "::html"), concat!("text", "::html")];
    let mut seen = 0;
    for e in std::fs::read_dir(&dir).expect("the sources").flatten() {
        let p = e.path();
        if p.extension().is_none_or(|x| x != "rs") {
            continue;
        }
        seen += 1;
        let text = std::fs::read_to_string(&p).expect("a source");
        for n in names {
            assert!(!text.contains(n), "{} names {n}", p.display());
        }
        for line in text.lines().filter(|l| l.trim_start().starts_with("use gpui_kit")) {
            assert!(!line.contains("html"), "{}: {line}", p.display());
        }
    }
    assert!(seen > 100, "{seen} sources");
}

/// The closed path, through the real route: each of Shady's #184
/// reproducers (B1–B3, S1, the rest) opened Rendered, P0's plan, the kit's
/// Markdown view, its layout: the desk alive, every job ended, the budgets
/// balanced and never past their caps; each rendered, or its Source saying
/// why.
#[gpui_kit::test]
fn shadys_reproducers_open_rendered_through_the_real_route(cx: &mut TestAppContext) {
    let (w, view, _e) = demo(cx);
    for (i, (name, text)) in html_tree::tests::reproducers(2_000).into_iter().enumerate() {
        let raw = wrote(cx, &view, &format!("docs/r{i}.html"), &format!("r{i}"), &text);
        let tab = show(cx, w, &view, &raw, true);
        done(cx, w, &view);
        let (held, peak, busy) = work(cx, &view);
        assert_eq!((held, busy), (0, false), "{name}");
        assert!(peak <= FILE_WORK_BYTES, "{name}: {peak} B");
        let views = view
            .read_with(cx, |v, _| (v.model.open_files.views.balanced(), v.model.open_files.views.held() <= v.model.open_files.views.cap()));
        assert_eq!(views, (true, true), "{name}");
        let (shows, _, lines) = words(cx, &view);
        match view.read_with(cx, |v, _| v.md_state(tab)) {
            Some("ready") => assert_eq!(shows, FileMode::Rendered, "{name}"),
            None => assert!(shows == FileMode::Source && lines.iter().any(|l| l.contains("showing the source")), "{name}: {lines:?}"),
            s => panic!("{name}: {s:?}"),
        }
    }
    // Alive: it still draws, and renders the next.
    let raw = wrote(cx, &view, "docs/after.html", "after", PAGE);
    let tab = show(cx, w, &view, &raw, true);
    done(cx, w, &view);
    assert_eq!(rendered(cx, &view, tab).map(|r| r.0), Some(page_md()));
}

/// D10, per type: the mode chosen for an HTML file is the next HTML
/// file's, and not a Markdown file's (nor the other way round).
#[gpui_kit::test]
fn the_mode_chosen_for_an_html_file_is_the_next_ones_not_markdowns(cx: &mut TestAppContext) {
    let (w, view, _e) = demo(cx);
    let a = wrote(cx, &view, "docs/a.html", "a1", "<p>a</p>\n");
    let b = wrote(cx, &view, "docs/b.htm", "b1", "<p>b</p>\n");
    let m = wrote(cx, &view, "docs/m.md", "m1", "# M\n");
    let n = wrote(cx, &view, "docs/n.md", "n1", "# N\n");
    let ta = show(cx, w, &view, &a, false);
    assert_eq!(mode(cx, &view, ta), FileMode::Rendered);
    click(cx, w, "file-mode Source");
    let tb = show(cx, w, &view, &b, true);
    assert_eq!(mode(cx, &view, tb), FileMode::Source, "the HTML file's choice");
    let tm = show(cx, w, &view, &m, true);
    assert_eq!(mode(cx, &view, tm), FileMode::Rendered, "not the Markdown file's");
    click(cx, w, "file-mode Source");
    click(cx, w, "file-mode Rendered");
    let tn = show(cx, w, &view, &n, true);
    assert_eq!(mode(cx, &view, tn), FileMode::Rendered);
    let tb2 = show(cx, w, &view, &b, true);
    assert_eq!(mode(cx, &view, tb2), FileMode::Source, "still the HTML file's");
}
