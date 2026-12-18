//! Files on the wire (DESIGN §3, §9; P1a): the ledger, identity, versions
//! and their honest lines, and the P1 acceptance cases that hold without
//! UI (1, 2, 3, 4, 5's retained sources, 8).

use serde_json::{Value, json};
use synaps_client::protocol::{SessionEvent, decode_event};

use super::*;

const CWD: &str = "/w";

fn lineage(session: &str, history_gen: u64) -> Lineage {
    Lineage { endpoint: "unix:/run/synaps/daemon.sock".into(), session: session.into(), history_gen }
}

fn at(m: u32) -> String {
    format!("2026-12-12T14:{m:02}:00Z")
}

/// The time as a line shows it: UTC here, local in the desk.
fn clock(at: &str) -> Option<String> {
    at.get(11..16).map(str::to_string)
}

fn calls(m: u32, blocks: Value) -> Value {
    json!({"role": "assistant", "content": blocks, "_synaps_at": at(m)})
}

fn results(m: u32, blocks: Value) -> Value {
    json!({"role": "user", "content": blocks, "_synaps_at": at(m)})
}

fn call(id: &str, name: &str, input: Value) -> Value {
    json!({"type": "tool_use", "id": id, "name": name, "input": input})
}

fn ok(id: &str, content: &str) -> Value {
    json!({"type": "tool_result", "tool_use_id": id, "content": content})
}

fn write(path: &str, content: &str) -> Value {
    json!({"path": path, "content": content})
}

fn edit(path: &str, old: &str, new: &str) -> Value {
    json!({"path": path, "old_string": old, "new_string": new})
}

fn read(path: &str) -> Value {
    json!({"path": path})
}

/// A read's result: `lines` numbered from 1, then `more` not shown.
fn lines(lines: &[impl AsRef<str>], more: usize) -> String {
    let mut s: String = lines.iter().enumerate().map(|(i, l)| format!("{}\t{}\n", i + 1, l.as_ref())).collect();
    if more > 0 {
        s.push_str(&format!("\n... ({more} more lines)"));
    }
    s
}

fn ev(v: Value) -> SessionEvent {
    decode_event(&json!({"ev": "stream", "event": v})).unwrap()
}

fn live(wire: &mut Wire, l: &Lineage, v: Value) {
    wire.event(l, CWD, &ev(v), &at(30), None);
}

fn text(wire: &Wire, v: &Version) -> String {
    match v.content {
        Content::Kept(id) => wire.store.get(id).unwrap().concat(),
        other => panic!("not kept: {other:?}"),
    }
}

fn caption_of(v: &Version) -> String {
    caption(v, &clock)
}

fn stale_of(v: &Version) -> Option<String> {
    stale_line(v, &clock)
}

/// One session's wire with `history`.
fn wired(history: &[Value]) -> (Wire, Lineage) {
    let l = lineage("s1", 0);
    let mut wire = Wire::default();
    wire.history(&l, CWD, history);
    (wire, l)
}

// ── the ledger ────────────────────────────────────────────────────────

#[test]
fn the_constants_are_the_contract() {
    assert_eq!((FILE_SOURCE_BYTES, FILE_KEEP_BYTES, FILE_PAYLOAD_MAX, PATHS_MAX), (32 << 20, 16 << 20, 8 << 20, 4096));
    let s = SourceStore::default();
    assert_eq!((s.budget, s.keep, s.payload_max), (FILE_SOURCE_BYTES, FILE_KEEP_BYTES, FILE_PAYLOAD_MAX));
    const { assert!(FILE_KEEP_BYTES < FILE_SOURCE_BYTES && FILE_PAYLOAD_MAX <= FILE_KEEP_BYTES) };
}

#[test]
fn admission_answers_before_anything_is_copied() {
    let mut s = SourceStore::with_caps(100, 50, 40);
    // Over the payload cap: text that excerpts keeps its start; the rest
    // is refused.
    assert_eq!(s.admit(60, Prov::ReadResult), Admission::Excerpt(40));
    assert_eq!(s.used(), 40, "reserved at once");
    assert_eq!(s.admit(41, Prov::EditStrings), Admission::Refuse(Refused::OverMax));
    assert_eq!(s.admit(41, Prov::MultiEditOps), Admission::Refuse(Refused::OverMax));
    assert_eq!(s.admit(41, Prov::Projection), Admission::Refuse(Refused::OverMax));
    assert_eq!(s.admit(40, Prov::Projection), Admission::Keep);
    assert_eq!(s.used(), 80);
    // No room beside what is reserved, and nothing to evict.
    assert_eq!(s.admit(21, Prov::WriteContent), Admission::Refuse(Refused::NoRoom));
    assert_eq!(s.admit(20, Prov::WriteContent), Admission::Keep);
    assert_eq!((s.used(), s.peak()), (100, 100));
    // A batch settles: what was reserved and not held is let go.
    s.settle();
    assert_eq!(s.used(), 0);
}

/// A store with one source in each eviction class, oldest first within
/// each: returns them by class.
fn classes() -> (SourceStore, Vec<SourceId>) {
    let shown = lineage("shown", 0);
    let cached = lineage("cached", 0);
    let mut s = SourceStore::with_caps(1000, 1000, 100);
    s.set_shown(&shown.endpoint, &shown.session, true);
    let hold = |s: &mut SourceStore, owner: &Lineage| {
        assert_eq!(s.admit(10, Prov::ReadResult), Admission::Keep);
        s.hold(vec!["0123456789".into()], owner)
    };
    // Made newest-class first, so age never orders across classes.
    let shown_old = hold(&mut s, &shown);
    let shown_new = hold(&mut s, &shown);
    let cached_row = hold(&mut s, &cached);
    let orphan_bg = hold(&mut s, &cached);
    s.open(orphan_bg, false);
    s.drop_row(orphan_bg);
    let orphan = hold(&mut s, &cached);
    s.open(orphan, false);
    s.close(orphan, false);
    s.drop_row(orphan);
    // Never: on screen, borrowed, a row's payload open in a tab.
    let on_screen = hold(&mut s, &cached);
    s.open(on_screen, true);
    s.drop_row(on_screen);
    let borrowed = hold(&mut s, &cached);
    s.borrow(borrowed).unwrap();
    let open_row = hold(&mut s, &shown);
    s.open(open_row, false);
    s.settle();
    (s, vec![orphan, orphan_bg, cached_row, shown_old, shown_new, on_screen, borrowed, open_row])
}

#[test]
fn eviction_follows_its_order_and_never_takes_what_is_on_screen() {
    let (mut s, ids) = classes();
    assert_eq!(s.used(), 80);
    s.budget = 80;
    let mut gone = Vec::new();
    for _ in 0..5 {
        assert_eq!(s.admit(10, Prov::ReadResult), Admission::Keep);
        let next = s.hold(vec!["0123456789".into()], &lineage("cached", 0));
        s.settle();
        gone.push(ids.iter().copied().find(|id| !s.contains(*id) && !gone.contains(id)).unwrap());
        // What came in is a cached row now: open it so it isn't next.
        s.open(next, false);
        let _ = gone.len();
        for id in &gone {
            assert!(!s.contains(*id));
        }
        let still: Vec<_> = ids.iter().filter(|id| s.contains(**id)).copied().collect();
        assert_eq!(still.len(), ids.len() - gone.len());
    }
    assert_eq!(gone, ids[..5].to_vec(), "orphans, orphans in background tabs, cached rows, then the shown session's oldest first");
    // Only on-screen, borrowed and open rows are left: no room is made.
    assert_eq!(s.admit(10, Prov::ReadResult), Admission::Refuse(Refused::NoRoom));
    for id in &ids[5..] {
        assert!(s.contains(*id));
    }
}

#[test]
fn a_refusal_evicts_nothing() {
    let (mut s, ids) = classes();
    s.budget = 80;
    // The evictable bytes (50) can't make room for 60.
    assert_eq!(s.admit(60, Prov::ReadResult), Admission::Refuse(Refused::NoRoom));
    assert!(ids.iter().all(|id| s.contains(*id)));
    assert_eq!(s.used(), 80);
    // Exactly what eviction can make is made.
    assert_eq!(s.admit(50, Prov::ReadResult), Admission::Keep);
    assert_eq!(ids.iter().filter(|id| s.contains(**id)).count(), 3);
}

#[test]
fn orphans_stay_within_the_keep_cap_and_a_late_job_brings_nothing_back() {
    let owner = lineage("s1", 0);
    let mut s = SourceStore::with_caps(1000, 25, 100);
    let mut ids = Vec::new();
    for _ in 0..4 {
        assert_eq!(s.admit(10, Prov::ReadResult), Admission::Keep);
        let id = s.hold(vec!["0123456789".into()], &owner);
        s.open(id, false);
        s.close(id, false);
        ids.push(id);
    }
    // A row's payload never opened goes with its row.
    assert_eq!(s.admit(10, Prov::ReadResult), Admission::Keep);
    let plain = s.hold(vec!["0123456789".into()], &owner);
    let job = s.borrow(ids[3]).unwrap();
    s.settle();
    s.drop_rows(&owner, &HashSet::new());
    assert!(!s.contains(plain));
    // Opened this run: orphans, the oldest let go past 25 bytes; the
    // borrowed one is charged until its job lets go.
    assert_eq!(ids.iter().map(|id| s.contains(*id)).collect::<Vec<_>>(), vec![false, false, true, true]);
    assert_eq!(s.orphans(), 20);
    s.give_back(ids[3]);
    assert_eq!(&*job[0], "0123456789");
    drop(job);
    s.evict(ids[3]);
    // A late job's return finds nothing and makes nothing.
    s.give_back(ids[3]);
    assert!(!s.contains(ids[3]) && s.get(ids[3]).is_none());
    assert_eq!(s.orphans(), 10);
}

#[test]
fn closing_one_lineage_lets_go_of_its_rows_only() {
    let (a, b) = (lineage("a", 0), lineage("b", 0));
    let mut s = SourceStore::with_caps(1000, 10, 100);
    let hold = |s: &mut SourceStore, owner: &Lineage| {
        assert_eq!(s.admit(10, Prov::ReadResult), Admission::Keep);
        s.hold(vec!["0123456789".into()], owner)
    };
    let (mine, theirs) = (hold(&mut s, &a), hold(&mut s, &b));
    // An orphan of b's, opened this run: kept, exactly at the keep cap.
    let orphan = hold(&mut s, &b);
    s.open(orphan, false);
    s.close(orphan, false);
    s.drop_row(orphan);
    s.settle();
    assert_eq!(s.orphans(), 10);
    assert!(s.contains(orphan), "at the cap is within it");
    s.drop_rows(&a, &HashSet::new());
    assert!(!s.contains(mine));
    assert!(s.contains(theirs) && s.contains(orphan));
    assert_eq!(s.used(), 20);
}

#[test]
fn a_job_letting_go_keeps_what_another_holder_has() {
    let owner = lineage("s1", 0);
    let mut s = SourceStore::with_caps(1000, 1000, 100);
    let hold = |s: &mut SourceStore| {
        assert_eq!(s.admit(10, Prov::ReadResult), Admission::Keep);
        let id = s.hold(vec!["0123456789".into()], &owner);
        s.borrow(id).unwrap();
        id
    };
    // A row still holds it; a tab has it; opened this run; another job.
    let row = hold(&mut s);
    let tab = hold(&mut s);
    s.open(tab, false);
    s.drop_row(tab);
    let opened = hold(&mut s);
    s.open(opened, false);
    s.close(opened, false);
    s.drop_row(opened);
    let two = hold(&mut s);
    s.borrow(two).unwrap();
    s.drop_row(two);
    s.settle();
    for id in [row, tab, opened, two] {
        s.give_back(id);
    }
    assert!([row, tab, opened, two].iter().all(|id| s.contains(*id)));
    // The second job lets go: nothing else holds it.
    s.give_back(two);
    assert!(!s.contains(two));
}

#[test]
fn an_edits_strings_not_kept_are_said_and_never_replayed() {
    let l = lineage("s1", 0);
    let mut wire = Wire { store: SourceStore::with_caps(100, 50, 20), ..Wire::default() };
    let history = [
        calls(1, json!([call("w1", "write", write("/w/a", "x\n"))])),
        results(2, json!([ok("w1", "ok")])),
        calls(3, json!([call("e1", "edit", edit("/w/a", "x", &"y".repeat(30)))])),
        results(4, json!([ok("e1", "ok")])),
    ];
    wire.history(&l, CWD, &history);
    let f = wire.files.values().next().unwrap();
    assert_eq!(f.input("e1"), Some(Held::Refused(Refused::OverMax, 31)));
    assert!(matches!(f.input("w1"), Some(Held::Kept(_))));
    assert_eq!(f.input("nope"), None);
    let view = wire.view(&l, "/w/a");
    assert_eq!(view.versions.len(), 1, "no replay without its strings");
    assert_eq!(stale_of(&view.versions[0]).as_deref(), Some("older snapshot (14:02) · edited at 14:04"));
}

#[test]
fn a_payload_over_the_budget_is_said_on_its_row() {
    let big = lines(&vec!["x".repeat(99); 120], 0);
    let l = lineage("s1", 0);
    let mut wire = Wire { store: SourceStore::with_caps(300, 200, 200), ..Wire::default() };
    wire.history(&l, CWD, &[calls(1, json!([call("r1", "read", read("/w/big.txt"))])), results(2, json!([ok("r1", &big)]))]);
    // On screen: never evicted to make room.
    let pin = wire.open(&l, "/w/big.txt", true).unwrap();
    let history = [calls(3, json!([call("w1", "write", write("/w/big.txt", &"y".repeat(300)))])), results(4, json!([ok("w1", "ok")]))];
    wire.history(&l, CWD, &history);
    assert!(wire.store.contains(pin.source.unwrap()));
    let view = wire.view(&l, "/w/big.txt");
    // The read: an excerpt within the payload cap, its whole lines only.
    let r = &view.versions[0];
    assert_eq!((r.kind, r.completeness, r.len), (Kind::ReadSnapshot, Completeness::Excerpt, big.len()));
    let kept = text(&wire, r);
    assert!(kept.len() <= 200 && kept.ends_with('\n'));
    assert_eq!(r.lines.as_ref().unwrap().shown(), kept.matches('\n').count() as u64);
    // The write: refused (a write's content excerpts, but there's no room
    // for its 200 beside the read's).
    let w = &view.versions[1];
    assert_eq!(w.content, Content::NotKept(Refused::NoRoom, 300));
    assert_eq!(content_line(w).as_deref(), Some("not kept: too large with the other open files"));
    assert!(!w.seeds);
    assert_eq!(
        content_line(&Version { content: Content::NotKept(Refused::OverMax, 9 << 20), ..w.clone() }).as_deref(),
        Some("not kept: over 8 MiB")
    );
    assert!(wire.store.used() <= 300);
}

// ── identity ──────────────────────────────────────────────────────────

#[test]
fn path_keys_merge_only_what_is_surely_one_file() {
    let k = |cwd: &str, raw: &str| PathKey::new(cwd, raw).as_str().to_string();
    // POSIX: `.` and repeated separators go; `..` stays; `~` is opaque.
    assert_eq!(k("/w", "src/./a.rs"), "/w/src/a.rs");
    assert_eq!(k("/w/", "src//a.rs"), "/w/src/a.rs");
    assert_eq!(k("/x", "/w/src/a.rs"), "/w/src/a.rs");
    assert_eq!(k("/w", "./src/a.rs/"), "/w/src/a.rs");
    assert_eq!(k("/w", "src/../a.rs"), "/w/src/../a.rs");
    assert_ne!(k("/w", "src/../a.rs"), k("/w", "a.rs"));
    assert_eq!(k("/w", "~/a.rs"), "~/a.rs");
    assert_eq!(k("/w", "~bob/./a.rs"), "~bob/a.rs");
    assert_ne!(k("/home/me", "~/a.rs"), k("/home/me", "/home/me/a.rs"));
    // Case is kept.
    assert_ne!(k("/w", "A.rs"), k("/w", "a.rs"));
    // Windows, from the cwd's form: both separators; drive and UNC.
    assert_eq!(k(r"C:\w", r"src\.\a.rs"), r"C:\w\src\a.rs");
    assert_eq!(k(r"C:\w", "src/a.rs"), r"C:\w\src\a.rs");
    assert_eq!(k(r"C:\w", r"D:\x\\y"), r"D:\x\y");
    assert_eq!(k(r"\\srv\share", r"a\b"), r"\\srv\share\a\b");
    assert_eq!(k(r"C:\w", r"\\srv\share\.\a"), r"\\srv\share\a");
    assert_ne!(k(r"C:\w", "a.rs"), k(r"c:\w", "a.rs"));
    // Unsure: apart from every normal key, and from each other.
    for (cwd, raw) in [(r"C:\w", r"D:x"), (r"C:\w", r"\x"), (r"C:\w", r"\\?\C:\w\a"), ("", "a.rs"), ("relative", "a.rs")] {
        assert!(k(cwd, raw).starts_with('?'), "{cwd} {raw}: {}", k(cwd, raw));
    }
    assert_eq!(k("", "/w/a.rs"), "/w/a.rs");
    assert_ne!(k("", "a.rs"), k("/w", "a.rs"));
}

#[test]
fn spellings_of_one_path_are_one_file() {
    let history = [
        calls(1, json!([call("w1", "write", write("/w/src/a.rs", "one\n"))])),
        results(2, json!([ok("w1", "ok")])),
        calls(3, json!([call("r1", "read", read("src/./a.rs"))])),
        results(4, json!([ok("r1", "1\tone\n")])),
        calls(5, json!([call("r2", "read", read("src/../src/a.rs"))])),
        results(6, json!([ok("r2", "1\tone\n")])),
    ];
    let (mut wire, l) = wired(&history);
    assert_eq!(wire.view(&l, "/w/src/a.rs").versions.len(), 2);
    assert_eq!(wire.view(&l, "src//a.rs").versions.len(), 2);
    assert_eq!(wire.view(&l, "src/../src/a.rs").versions.len(), 1);
    assert_eq!(wire.files.values().next().unwrap().path_count(), 2);
}

#[test]
fn past_paths_max_the_index_forgets_and_learns_again() {
    let mut blocks = Vec::new();
    let mut res = Vec::new();
    for i in 0..=PATHS_MAX {
        blocks.push(call(&format!("w{i}"), "write", write(&format!("/w/f{i}"), "x")));
        res.push(ok(&format!("w{i}"), "ok"));
    }
    let (mut wire, l) = wired(&[calls(1, Value::Array(blocks)), results(2, Value::Array(res))]);
    let f = wire.files.values().next().unwrap();
    assert_eq!((f.forgot, f.path_count(), f.call_count()), (1, 1, 1));
    // The forgotten calls' payloads went with them; the newest is kept.
    assert_eq!(wire.store.used(), 1);
    assert!(wire.view(&l, "/w/f0").versions.is_empty());
    assert_eq!(wire.view(&l, &format!("/w/f{PATHS_MAX}")).versions.len(), 1);
}

// ── versions (§3.5) ───────────────────────────────────────────────────

#[test]
fn a_write_then_its_read_are_both_latest() {
    let history = [
        calls(1, json!([call("w1", "write", write("/w/a.rs", "one\ntwo\n"))])),
        results(2, json!([ok("w1", "Wrote 8 bytes")])),
        calls(3, json!([call("r1", "read", read("/w/a.rs"))])),
        results(4, json!([ok("r1", &lines(&["one", "two"], 0))])),
    ];
    let (mut wire, l) = wired(&history);
    let view = wire.view(&l, "/w/a.rs");
    let [w, r] = view.versions.as_slice() else { panic!("{view:?}") };
    assert_eq!((w.kind, w.completeness, &w.status, w.seeds), (Kind::WritePayload, Completeness::Complete, &Status::Latest, true));
    assert_eq!((text(&wire, w), w.len, r.len), ("one\ntwo\n".to_string(), 8, 12));
    assert_eq!(caption_of(w), "write payload · reported successful · 14:02");
    assert_eq!((r.kind, r.completeness, &r.status), (Kind::ReadSnapshot, Completeness::Complete, &Status::Latest));
    assert_eq!(caption_of(r), "read snapshot · 2 lines · 14:04");
    assert_eq!(view.newest(), Some(r));
    assert_eq!((stale_of(w), content_line(r)), (None, None));
}

#[test]
fn an_edit_on_a_complete_write_is_replayed_once() {
    let history = [
        calls(1, json!([call("w1", "write", write("/w/a.rs", "fn a() {}\nfn b() {}\n"))])),
        results(2, json!([ok("w1", "ok")])),
        calls(3, json!([call("e1", "edit", edit("/w/a.rs", "fn b() {}", "fn b() {\n    1\n}"))])),
        results(5, json!([ok("e1", "ok")])),
        calls(6, json!([call("e2", "edit", edit("/w/a.rs", "1", "2"))])),
        results(7, json!([ok("e2", "ok")])),
    ];
    let (mut wire, l) = wired(&history);
    let view = wire.view(&l, "/w/a.rs");
    let [w, p1, p2] = view.versions.as_slice() else { panic!("{view:?}") };
    assert_eq!(stale_of(w).as_deref(), Some("older snapshot (14:02) · edited at 14:05"));
    assert_eq!((p1.kind, p1.chain.len()), (Kind::EditProjection, 2));
    assert_eq!(text(&wire, p1), "fn a() {}\nfn b() {\n    1\n}\n");
    assert_eq!(text(&wire, p2), "fn a() {}\nfn b() {\n    2\n}\n");
    assert_eq!((&p2.status, p2.seeds), (&Status::Latest, true));
    assert_eq!(caption_of(p2), "reconstructed from tool inputs · disk state unverified · 14:07");
    // Viewing again makes no second projection: the ledger holds each once.
    let used = wire.store.used();
    let again = wire.view(&l, "/w/a.rs");
    assert_eq!((again, wire.store.used()), (view, used));
}

/// Shady #175 P3: a projection's one build copy is work (§9.1): reserved
/// from the window's work budget before it's made and given back after;
/// with no room there, refused for room (said, and asked again later),
/// never made outside the budget.
#[test]
fn a_projections_build_copy_is_reserved_from_the_work_budget() {
    let history = [
        calls(1, json!([call("w1", "write", write("/w/a.rs", "fn a() {}\n"))])),
        results(2, json!([ok("w1", "ok")])),
        calls(3, json!([call("e1", "edit", edit("/w/a.rs", "a", "bb"))])),
        results(5, json!([ok("e1", "ok")])),
    ];
    let len = "fn bb() {}\n".len();
    let (mut wire, l) = wired(&history);
    wire.work = crate::work::Work::with_cap(len - 1);
    let v = wire.view(&l, "/w/a.rs");
    let p = v.newest().unwrap();
    assert_eq!((p.kind, p.content), (Kind::EditProjection, Content::NotKept(Refused::NoRoom, len)));
    assert_eq!(content_line(p).as_deref(), Some("not kept: too large with the other open files"));
    assert_eq!((wire.work.held(), wire.work.peak(), wire.work.refused), (0, 0, 1));
    // Room: made, its copy reserved while it was made, nothing held after.
    wire.work = crate::work::Work::with_cap(len);
    let v = wire.view(&l, "/w/a.rs");
    let p = v.newest().unwrap();
    assert_eq!(text(&wire, p), "fn bb() {}\n");
    assert_eq!((wire.work.held(), wire.work.peak()), (0, len));
}

#[test]
fn an_edit_that_doesnt_match_once_marks_it_stale() {
    for old in ["x", "absent", ""] {
        let history = [
            calls(1, json!([call("w1", "write", write("/w/a", "x\nx\n"))])),
            results(2, json!([ok("w1", "ok")])),
            calls(3, json!([call("e1", "edit", edit("/w/a", old, "y"))])),
            results(5, json!([ok("e1", "ok")])),
        ];
        let (mut wire, l) = wired(&history);
        let view = wire.view(&l, "/w/a");
        assert_eq!(view.versions.len(), 1, "{old:?}: no projection");
        assert_eq!(
            stale_of(&view.versions[0]).as_deref(),
            Some("older snapshot (14:02) · this edit doesn't match the version shown: the file changed in a way the desk didn't see")
        );
    }
}

#[test]
fn an_edit_on_a_read_snapshot_never_patches_it() {
    // A partial read (head and trailer) and a complete one: no replay.
    for result in [lines(&["fn a() {}", "fn b() {}"], 40), lines(&["fn a() {}", "fn b() {}"], 0)] {
        let history = [
            calls(1, json!([call("r1", "read", read("/w/a.rs"))])),
            results(2, json!([ok("r1", &result)])),
            calls(3, json!([call("e1", "edit", edit("/w/a.rs", "fn b() {}", "fn c() {}"))])),
            results(5, json!([ok("e1", "ok")])),
        ];
        let (mut wire, l) = wired(&history);
        let view = wire.view(&l, "/w/a.rs");
        let [r] = view.versions.as_slice() else { panic!("{view:?}") };
        assert_eq!(text(&wire, r), result, "unpatched");
        assert_eq!(stale_of(r).as_deref(), Some("older snapshot (14:02) · edited at 14:05"));
    }
}

#[test]
fn an_edit_crossing_a_gap_never_patches_either_side() {
    let full: String = (1..=600).map(|i| format!("{i}\tline {i}\n")).collect();
    let head: String = full.lines().take(100).map(|l| format!("{l}\n")).collect();
    let tail: String = full.lines().skip(550).map(|l| format!("{l}\n")).collect();
    let virtualised = format!(
        "{head}[... file lines 101-550 omitted ...]\n{tail}\n[Output virtualised: {} bytes; file lines 101-550 are omitted above. Read /w/a with offset=100 limit=450 to see them.]",
        full.len()
    );
    let history = [
        calls(1, json!([call("r1", "read", read("/w/a"))])),
        results(2, json!([ok("r1", &virtualised)])),
        calls(3, json!([call("e1", "edit", edit("/w/a", "line 100\nline 101", "x"))])),
        results(5, json!([ok("e1", "ok")])),
    ];
    let (mut wire, l) = wired(&history);
    let view = wire.view(&l, "/w/a");
    let [r] = view.versions.as_slice() else { panic!("{view:?}") };
    assert_eq!((r.completeness, text(&wire, r) == virtualised), (Completeness::Partial, true));
    assert_eq!(caption_of(r), "lines 1–100, 551–600 of 600 · read snapshot · 14:02");
    assert_eq!(content_line(r).as_deref(), Some("lines 101–550 weren't sent: the read sent its head and tail"));
    assert!(matches!(r.status, Status::Stale(Stale::Changed { by: Cause::Edit, .. })));
}

#[test]
fn outcomes_that_change_nothing_and_those_that_may_have() {
    let history = [
        calls(1, json!([call("w1", "write", write("/w/a", "base\n"))])),
        results(2, json!([ok("w1", "ok")])),
        // A built-in write's or edit's error: the target wasn't replaced.
        calls(3, json!([call("w2", "write", write("/w/a", "other\n")), call("e1", "edit", edit("/w/a", "zzz", "y"))])),
        results(
            4,
            json!([
                ok("w2", "Tool execution failed: Permission denied (os error 13)"),
                ok("e1", "Tool execution failed: old_string not found in '/w/a'.")
            ]),
        ),
        // Denied, blocked, a parse error: nothing ran.
        calls(
            5,
            json!([
                call("w3", "write", write("/w/a", "x")),
                call("w4", "write", write("/w/a", "x")),
                call("m1", "multi_edit", json!({"edits": [{"path": "/w/a", "op": "append", "text": "z"}]}))
            ]),
        ),
        results(
            6,
            json!([ok("w3", "Tool call denied: by the user"), ok("w4", "Tool call blocked by extension: policy"), {"type": "tool_result", "tool_use_id": "m1", "content": "Tool execution failed: invalid params", "is_error": true}]),
        ),
    ];
    let (mut wire, l) = wired(&history);
    let view = wire.view(&l, "/w/a");
    let [w] = view.versions.as_slice() else { panic!("{view:?}") };
    assert_eq!((&w.status, w.seeds), (&Status::Latest, true));
    let attempts: Vec<&Attempt> = view.attempts.iter().map(|(_, a)| a).collect();
    assert_eq!(attempts, vec![&Attempt::Unchanged, &Attempt::Unchanged, &Attempt::NotRun, &Attempt::NotRun, &Attempt::NotRun]);
    assert!(attempts.iter().all(|a| attempt_line(a, "/w/a").is_none()));
    // Still a seed: the next edit replays.
    let more = [calls(7, json!([call("e2", "edit", edit("/w/a", "base", "next"))])), results(8, json!([ok("e2", "ok")]))];
    wire.history(&l, CWD, &more);
    let view = wire.view(&l, "/w/a");
    assert_eq!(text(&wire, view.newest().unwrap()), "next\n");
}

#[test]
fn a_cancelled_or_unclassified_change_may_or_may_not_have_landed() {
    for (result, words) in [
        ("Canceled by user", "edit at 14:04 may or may not have landed"),
        ("Canceled (Synaps restarted). It may have changed files before it stopped.", "edit at 14:04 may or may not have landed"),
        // Unclassified (a hook's words; the daemon says it of bash).
        ("partial\n[output truncated at 262144]", "edit at 14:04 may or may not have landed"),
    ] {
        let history = [
            calls(1, json!([call("w1", "write", write("/w/a", "base\n"))])),
            results(2, json!([ok("w1", "ok")])),
            calls(3, json!([call("e1", "edit", edit("/w/a", "base", "x"))])),
            results(4, json!([ok("e1", result)])),
        ];
        let (mut wire, l) = wired(&history);
        let view = wire.view(&l, "/w/a");
        let [w] = view.versions.as_slice() else { panic!("{view:?}") };
        assert_eq!(stale_of(w), Some(format!("older snapshot (14:02) · {words}")), "{result}");
        assert!(!w.latest());
    }
}

#[test]
fn a_shell_write_of_the_path_makes_it_stale_whatever_its_outcome() {
    for result in ["", "Tool execution failed: exit status 1"] {
        let history = [
            calls(1, json!([call("r1", "read", read("/w/a.rs"))])),
            results(2, json!([ok("r1", "1\tx\n")])),
            calls(4, json!([call("b1", "bash", json!({"command": "sed -i 's/x/y/' a.rs && echo done > /w/log"}))])),
            results(5, json!([ok("b1", result)])),
        ];
        let (mut wire, l) = wired(&history);
        let view = wire.view(&l, "/w/a.rs");
        assert_eq!(stale_of(&view.versions[0]).as_deref(), Some("older snapshot (14:02) · changed after it by bash: sed -i … at 14:05"));
        // Its other target is stale too; a path it didn't name isn't.
        assert!(wire.view(&l, "/w/log").versions.is_empty());
    }
    // A denied command ran nothing.
    let history = [
        calls(1, json!([call("r1", "read", read("/w/a.rs"))])),
        results(2, json!([ok("r1", "1\tx\n")])),
        calls(4, json!([call("b1", "bash", json!({"command": "rm a.rs"}))])),
        results(5, json!([ok("b1", "Tool call denied: by the user")])),
    ];
    let (mut wire, l) = wired(&history);
    assert_eq!(wire.view(&l, "/w/a.rs").versions[0].status, Status::Latest);
}

// ── P1 acceptance 8 (R2-02): a failed multi_edit ──────────────────────

#[test]
fn a_failed_multi_edit_leaves_every_path_it_names_stale_and_seeding_nothing() {
    // Two targets: the first published, the second failed to finalize, the
    // first's restore failed. Rollback reports aren't parsed: any error.
    let ops = json!({"edits": [{"path": "/w/a", "op": "append", "text": "A"}, {"path": "b", "op": "append", "text": "B"}]});
    let history = [
        calls(1, json!([call("w1", "write", write("/w/a", "a\n")), call("w2", "write", write("/w/b", "b\n"))])),
        results(2, json!([ok("w1", "ok"), ok("w2", "ok")])),
        calls(3, json!([call("m1", "multi_edit", ops)])),
        results(
            5,
            json!([ok(
                "m1",
                "Tool execution failed: commit failed: /w/b: rename: Permission denied; rollback of /w/a failed: Permission denied"
            )]),
        ),
        // An edit after it: no replay from the old snapshot.
        calls(6, json!([call("e1", "edit", edit("/w/a", "a", "z"))])),
        results(7, json!([ok("e1", "ok")])),
    ];
    let (mut wire, l) = wired(&history);
    for path in ["/w/a", "/w/b"] {
        let view = wire.view(&l, path);
        let w = &view.versions[0];
        assert_eq!(view.versions.len(), 1, "{path}: no projection");
        assert_eq!(text(&wire, w), format!("{}\n", &path[3..]), "still visible");
        assert_eq!(
            stale_of(w).as_deref(),
            Some("older snapshot (14:02) · multi_edit at 14:05 may have changed it before the operation failed"),
            "{path}"
        );
    }
    // A fresh successful read starts a new latest.
    let more = [calls(8, json!([call("r1", "read", read("/w/a"))])), results(9, json!([ok("r1", "1\tz\n")]))];
    wire.history(&l, CWD, &more);
    let view = wire.view(&l, "/w/a");
    assert_eq!((view.versions.len(), &view.newest().unwrap().status), (2, &Status::Latest));
    assert!(!view.versions[0].latest());
    // Companion: a successful multi_edit is a change too (its ops in Changes).
    let history = [
        calls(1, json!([call("w1", "write", write("/w/a", "a\n"))])),
        results(2, json!([ok("w1", "ok")])),
        calls(3, json!([call("m1", "multi_edit", json!({"edits": [{"path": "/w/a", "op": "append", "text": "A"}]}))])),
        results(5, json!([ok("m1", "ok")])),
    ];
    let (mut wire, l) = wired(&history);
    assert_eq!(
        stale_of(&wire.view(&l, "/w/a").versions[0]).as_deref(),
        Some("older snapshot (14:02) · changed after it by multi_edit at 14:05")
    );
}

// ── P1 acceptance 2: order within a step ──────────────────────────────

fn one_step() -> [Value; 4] {
    [
        calls(1, json!([call("w0", "write", write("/w/a", "base\n"))])),
        results(2, json!([ok("w0", "ok")])),
        calls(
            3,
            json!([
                call("x", "edit", edit("/w/a", "base", "one")),
                call("y", "edit", edit("/w/a", "one", "two")),
                call("r", "read", read("/w/a"))
            ]),
        ),
        results(4, json!([ok("x", "ok"), ok("y", "ok"), ok("r", "1\ttwo\n")])),
    ]
}

#[test]
fn two_changes_in_one_step_unwatched_end_stale() {
    let (mut wire, l) = wired(&one_step());
    let view = wire.view(&l, "/w/a");
    // No projection; the step's read is kept, never latest.
    let [w, r] = view.versions.as_slice() else { panic!("{view:?}") };
    assert_eq!((w.kind, r.kind), (Kind::WritePayload, Kind::ReadSnapshot));
    let words = "2 changes in one step; the order they ran in isn't known";
    assert_eq!(stale_of(w), Some(format!("older snapshot (14:02) · {words}")));
    assert_eq!(stale_of(r), Some(format!("older snapshot (14:04) · {words}")));
    assert!(!r.seeds && !w.seeds);
}

#[test]
fn two_touches_need_an_order_as_three_do() {
    // A change and a read; two changes and no read: unwatched, stale.
    for step in [
        json!([call("x", "edit", edit("/w/a", "base", "one")), call("r", "read", read("/w/a"))]),
        json!([call("x", "edit", edit("/w/a", "base", "one")), call("y", "write", write("/w/a", "two\n"))]),
    ] {
        let history = [
            calls(1, json!([call("w0", "write", write("/w/a", "base\n"))])),
            results(2, json!([ok("w0", "ok")])),
            calls(3, step),
            results(4, json!([ok("x", "ok"), ok("y", "ok"), ok("r", "1\tone\n")])),
        ];
        let (mut wire, l) = wired(&history);
        let view = wire.view(&l, "/w/a");
        assert_eq!(view.versions.len(), 2, "{view:?}");
        assert!(view.versions.iter().all(|v| !v.latest()), "{view:?}");
    }
}

#[test]
fn a_single_touch_per_step_is_latest_without_evidence() {
    // A reopened session: one change, or one read, per step.
    let history = [
        calls(1, json!([call("w0", "write", write("/w/a", "base\n")), call("w1", "write", write("/w/b", "b\n"))])),
        results(2, json!([ok("w0", "ok"), ok("w1", "ok")])),
        calls(3, json!([call("r", "read", read("/w/a")), call("r2", "read", read("/w/a"))])),
        results(4, json!([ok("r", "1\tbase\n"), ok("r2", "1\tbase\n")])),
    ];
    let (mut wire, l) = wired(&history);
    assert!(wire.view(&l, "/w/a").versions.iter().all(Version::latest));
    assert!(wire.view(&l, "/w/b").versions.iter().all(Version::latest));
}

/// `one_step` heard live: x leads its lane (no start), y and r queued.
fn heard(wire: &mut Wire, l: &Lineage, order: &[(&str, &str)]) {
    live(wire, l, json!({"kind": "llm", "llm": "response_start"}));
    for (id, input) in [("x", edit("/w/a", "base", "one")), ("y", edit("/w/a", "one", "two")), ("r", read("/w/a"))] {
        let name = if id == "r" { "read" } else { "edit" };
        live(wire, l, json!({"kind": "llm", "llm": "tool_use", "tool_name": name, "tool_id": id, "input": input}));
    }
    for (what, id) in order {
        let v = match *what {
            "result" => json!({"kind": "llm", "llm": "tool_result", "tool_id": id, "result": "ok"}),
            kind => json!({"kind": "llm", "llm": kind, "tool_id": id}),
        };
        live(wire, l, v);
    }
}

#[test]
fn order_proved_live_is_the_order_applied() {
    let l = lineage("s1", 0);
    let mut wire = Wire::default();
    let [w0, r0, c, r] = one_step();
    wire.history(&l, CWD, &[w0, r0]);
    heard(
        &mut wire,
        &l,
        &[
            ("tool_queued", "y"),
            ("tool_queued", "r"),
            ("result", "x"),
            ("tool_started", "y"),
            ("result", "y"),
            ("tool_started", "r"),
            ("result", "r"),
        ],
    );
    wire.history(&l, CWD, &[c, r]);
    let view = wire.view(&l, "/w/a");
    let kinds: Vec<Kind> = view.versions.iter().map(|v| v.kind).collect();
    assert_eq!(kinds, vec![Kind::WritePayload, Kind::EditProjection, Kind::EditProjection, Kind::ReadSnapshot]);
    assert_eq!(text(&wire, &view.versions[2]), "two\n");
    assert!(view.versions[2].latest() && view.versions[3].latest());
    assert!(!view.versions[1].latest());
}

#[test]
fn order_unproved_live_is_stale() {
    for order in [
        // y started before x's result: they overlapped.
        vec![("tool_started", "y"), ("result", "x"), ("result", "y"), ("tool_started", "r"), ("result", "r")],
        // Two leaders: neither is proved to follow the other.
        vec![("result", "x"), ("result", "y"), ("tool_started", "r"), ("result", "r")],
        // r never heard to start.
        vec![("result", "x"), ("tool_started", "y"), ("result", "y"), ("result", "r")],
    ] {
        let l = lineage("s1", 0);
        let mut wire = Wire::default();
        let [w0, r0, c, r] = one_step();
        wire.history(&l, CWD, &[w0, r0]);
        heard(&mut wire, &l, &order);
        wire.history(&l, CWD, &[c, r]);
        let view = wire.view(&l, "/w/a");
        assert!(view.versions.iter().all(|v| matches!(v.status, Status::Stale(Stale::Order { changes: 2 }))), "{order:?}: {view:?}");
    }
}

#[test]
fn a_proved_order_against_model_order_is_applied_as_it_ran() {
    // y (model second) ran first: its edit doesn't match the base, which
    // is evidence of what the desk didn't see.
    let l = lineage("s1", 0);
    let mut wire = Wire::default();
    let [w0, r0, c, r] = one_step();
    wire.history(&l, CWD, &[w0, r0]);
    heard(&mut wire, &l, &[("result", "y"), ("tool_started", "x"), ("result", "x"), ("tool_started", "r"), ("result", "r")]);
    wire.history(&l, CWD, &[c, r]);
    let view = wire.view(&l, "/w/a");
    assert!(matches!(view.versions[0].status, Status::Stale(Stale::Mismatch { .. })), "{view:?}");
    assert!(view.newest().unwrap().latest());
}

// ── P1 acceptance 3: lines, stubs, consumed once ──────────────────────

#[test]
fn a_read_says_lines_not_bytes() {
    let history = [calls(1, json!([call("r1", "read", read("/w/a"))])), results(2, json!([ok("r1", "1\tone\n2\ttwo\n")]))];
    let (mut wire, l) = wired(&history);
    let r = wire.view(&l, "/w/a").versions[0].clone();
    assert_eq!(caption_of(&r), "read snapshot · 2 lines · 14:02");
    assert!(LINES_NOT_BYTES.contains("CRLF") && LINES_NOT_BYTES.contains("final newline"));
    // Never a seed: a read is lines, and an edit is bytes.
    assert!(!r.seeds);
}

#[test]
fn a_stub_shows_its_read_as_that_read_showed_it() {
    let history = [
        calls(1, json!([call("r1", "read", json!({"path": "/w/a", "limit": 2}))])),
        results(2, json!([ok("r1", &lines(&["one", "two"], 3))])),
        calls(6, json!([call("r2", "read", json!({"path": "/w/a", "limit": 2}))])),
        results(
            7,
            json!([ok(
                "r2",
                &format!("{}r1{}", synaps_client::transcript::reads::UNCHANGED.0, synaps_client::transcript::reads::UNCHANGED.1)
            )]),
        ),
    ];
    let (mut wire, l) = wired(&history);
    let view = wire.view(&l, "/w/a");
    let [first, stub] = view.versions.as_slice() else { panic!("{view:?}") };
    // Partial stays partial, its own time kept, confirmed at the stub's.
    assert_eq!((stub.completeness, stub.content), (Completeness::Partial, first.content));
    assert_eq!(caption_of(stub), "lines 1–2 of 5 · read snapshot · 14:02 · confirmed 14:07 (as that read showed it)");
    assert_eq!(content_line(stub).as_deref(), Some("only lines 1–2 were read (of 5)"));
    assert_eq!(stub.chain.len(), 2);
}

#[test]
fn a_stub_whose_read_is_gone_is_gone_never_a_guess() {
    let stub = format!("{}toolu_elsewhere{}", synaps_client::transcript::reads::UNCHANGED.0, synaps_client::transcript::reads::UNCHANGED.1);
    let history = [
        // Another file's read with that id is no match: it is by call.
        calls(1, json!([call("r0", "read", read("/w/a"))])),
        results(2, json!([ok("r0", "1\tone\n")])),
        calls(3, json!([call("r1", "read", read("/w/a"))])),
        results(4, json!([ok("r1", &stub)])),
        calls(5, json!([call("r2", "read", read("/w/a"))])),
        results(6, json!([ok("r2", synaps_client::transcript::reads::DROPPED_STUB)])),
    ];
    let (mut wire, l) = wired(&history);
    let view = wire.view(&l, "/w/a");
    let [_, gone] = view.versions.as_slice() else { panic!("{view:?}") };
    assert_eq!(gone.content, Content::Lost);
    assert_eq!(content_line(gone).as_deref(), Some(NOT_KEPT_HISTORY));
    assert_eq!(view.attempts.last().map(|(_, a)| a), Some(&Attempt::Dropped));
    assert_eq!(attempt_line(&Attempt::Dropped, "/w/a").as_deref(), Some(NOT_KEPT_HISTORY));
}

#[test]
fn live_and_history_hold_one_copy() {
    let l = lineage("s1", 0);
    let mut wire = Wire::default();
    let content = "x".repeat(1000);
    live(&mut wire, &l, json!({"kind": "llm", "llm": "response_start"}));
    live(&mut wire, &l, json!({"kind": "llm", "llm": "tool_use", "tool_name": "write", "tool_id": "w1", "input": write("/w/a", &content)}));
    live(&mut wire, &l, json!({"kind": "llm", "llm": "tool_result", "tool_id": "w1", "result": "ok"}));
    assert_eq!(wire.store.used(), 1000);
    // Its live result decides its outcome: a version before the history.
    assert_eq!(wire.view(&l, "/w/a").versions.len(), 1);
    let history = [calls(1, json!([call("w1", "write", write("/w/a", &content))])), results(2, json!([ok("w1", "ok")]))];
    wire.history(&l, CWD, &history);
    assert_eq!(wire.store.used(), 1000, "one copy");
    assert_eq!(wire.view(&l, "/w/a").versions.len(), 1);
    // A hook rewrote it: the history's input replaces the live one's.
    live(&mut wire, &l, json!({"kind": "llm", "llm": "response_start"}));
    live(
        &mut wire,
        &l,
        json!({"kind": "llm", "llm": "tool_use", "tool_name": "write", "tool_id": "w2", "input": write("/w/a", "as sent")}),
    );
    let history = [calls(3, json!([call("w2", "write", write("/w/a", "as hooked"))])), results(4, json!([ok("w2", "ok")]))];
    wire.history(&l, CWD, &history);
    let view = wire.view(&l, "/w/a");
    let chains: Vec<&str> = view.versions.iter().map(|v| &*v.chain[0]).collect();
    assert_eq!(chains, vec!["w1", "w2"]);
    assert_eq!(text(&wire, &view.versions[1]), "as hooked");
    assert_eq!(wire.store.used(), 1000 + "as hooked".len(), "the replaced input let go");
}

/// An attach: `history`, then `replay` (stream events of the turn in flight).
fn attached(history: &[Value], replay: &[Value]) -> synaps_client::protocol::Attached {
    let replay: Vec<Value> = replay
        .iter()
        .enumerate()
        .map(|(k, e)| json!({"session_id": "s1", "seq": 100 + k, "ts": at(30), "event": {"ev": "stream", "event": e}}))
        .collect();
    let a = json!({
        "type": "attached", "client": 2,
        "meta": {"id": "s1", "name": null, "model": "m", "cwd": CWD, "created_at": at(0), "lifecycle": "live", "clients": 0, "input_owner": null, "busy": true, "journal_id": "s1"},
        "view": {},
        "conversation": {"header": {"id": "s1"}, "api_messages": history, "messages_len": history.len(), "tokens": {"input": 0, "output": 0, "cache_read": 0, "cache_creation": 0}, "cost": 0.0, "pending_events_len": 0},
        "streaming": true,
        "replay": replay,
    });
    let synaps_client::protocol::DaemonFrame::Attached(a) = synaps_client::protocol::decode_frame(&a.to_string()).unwrap() else {
        panic!()
    };
    *a
}

#[test]
fn an_attach_and_its_replay_consume_each_call_once() {
    let w1 = write("/w/a", &"a".repeat(100));
    let history = [
        calls(1, json!([call("w1", "write", w1.clone()), call("r1", "read", read("/w/b"))])),
        results(2, json!([ok("w1", "ok"), ok("r1", "1\tb\n")])),
    ];
    // The turn in flight, again: w1 and r1 (already in the history) and w2.
    let replay = [
        json!({"kind": "llm", "llm": "tool_use", "tool_name": "write", "tool_id": "w1", "input": w1}),
        json!({"kind": "llm", "llm": "tool_use", "tool_name": "read", "tool_id": "r1", "input": read("/w/b")}),
        json!({"kind": "llm", "llm": "tool_result", "tool_id": "w1", "result": "ok"}),
        // Its live preview never replaces the history's content.
        json!({"kind": "llm", "llm": "tool_result", "tool_id": "r1", "result": "1\tb"}),
        json!({"kind": "llm", "llm": "response_start"}),
        json!({"kind": "llm", "llm": "tool_use", "tool_name": "write", "tool_id": "w2", "input": write("/w/a", &"b".repeat(10))}),
    ];
    let l = lineage("s1", 0);
    let mut wire = Wire::default();
    let a = attached(&history, &replay);
    wire.attach(&l, &mut a.clone());
    assert_eq!(wire.store.used(), 114, "w1 once, r1's text once, w2 once");
    let r = wire.view(&l, "/w/b").versions[0].clone();
    assert_eq!((text(&wire, &r), &r.status), ("1\tb\n".to_string(), &Status::Latest));
    // A reload: the same snapshot folds anew, nothing twice.
    wire.attach(&l, &mut a.clone());
    assert_eq!(wire.store.used(), 114);
    assert_eq!(wire.files.values().next().unwrap().call_count(), 3);
    // w2's result, then its history copy: one call.
    live(&mut wire, &l, json!({"kind": "llm", "llm": "tool_result", "tool_id": "w2", "result": "ok"}));
    wire.history(&l, CWD, &[calls(3, json!([call("w2", "write", write("/w/a", &"b".repeat(10)))])), results(4, json!([ok("w2", "ok")]))]);
    assert_eq!(wire.store.used(), 114);
    let view = wire.view(&l, "/w/a");
    assert_eq!(view.versions.len(), 2);
    assert!(view.newest().unwrap().latest() && !view.versions[0].latest());
}

#[test]
fn a_version_id_names_its_kind_calls_spans_status_and_content() {
    let history = [
        calls(
            1,
            json!([
                call("w1", "write", write("/w/a", "x\n")),
                call("w2", "write", write("/w/b", "x\n")),
                call("w3", "write", write("/w/c", "y\n"))
            ]),
        ),
        results(2, json!([ok("w1", "ok"), ok("w2", "ok"), ok("w3", "ok")])),
    ];
    let (mut wire, l) = wired(&history);
    let a = wire.view(&l, "/w/a").versions[0].clone();
    let c = wire.view(&l, "/w/c").versions[0].clone();
    let b = wire.view(&l, "/w/b").versions[0].clone();
    assert_eq!(a.id(&wire.store), wire.view(&l, "/w/a").versions[0].id(&wire.store), "stable");
    // The same bytes from another call are another version.
    assert_ne!(a.id(&wire.store), b.id(&wire.store));
    let ids: Vec<u64> = [
        Version { status: Status::Stale(Stale::Order { changes: 2 }), ..a.clone() },
        Version { kind: Kind::ReadSnapshot, ..a.clone() },
        Version { completeness: Completeness::Excerpt, ..a.clone() },
        Version { confirmed: Some(at(9).into()), ..a.clone() },
        Version { content: Content::Gone, ..a.clone() },
        Version { content: Content::Lost, ..a.clone() },
        Version { content: Content::Empty, ..a.clone() },
        Version { content: Content::NotKept(Refused::NoRoom, 2), ..a.clone() },
        Version { lines: Some(ReadLines { spans: Vec::new(), total: Some(1), gap: None, stopped: false, cut: false }), ..a.clone() },
        Version { lines: Some(ReadLines { spans: Vec::new(), total: Some(2), gap: None, stopped: false, cut: false }), ..a.clone() },
    ]
    .iter()
    .map(|v| v.id(&wire.store))
    .collect();
    let mut all = ids.clone();
    all.push(a.id(&wire.store));
    all.sort_unstable();
    all.dedup();
    assert_eq!(all.len(), ids.len() + 1, "each differs");
    // Its content's bytes count, not where they are.
    assert_eq!(Version { content: b.content, ..a.clone() }.id(&wire.store), a.id(&wire.store));
    assert_ne!(Version { content: c.content, ..a.clone() }.id(&wire.store), a.id(&wire.store));
}

#[test]
fn a_tab_off_screen_can_be_evicted_and_on_screen_cannot() {
    let owner = lineage("s1", 0);
    let mut s = SourceStore::with_caps(20, 20, 20);
    assert_eq!(s.admit(10, Prov::ReadResult), Admission::Keep);
    let id = s.hold(vec!["0123456789".into()], &owner);
    s.open(id, false);
    s.drop_row(id);
    s.show(id, true);
    s.settle();
    assert_eq!(s.admit(20, Prov::ReadResult), Admission::Refuse(Refused::NoRoom));
    s.show(id, false);
    s.show(id, false);
    assert_eq!(s.admit(20, Prov::ReadResult), Admission::Keep);
    assert!(!s.contains(id));
}

#[test]
fn an_empty_file_is_a_complete_snapshot_of_nothing() {
    let history = [calls(1, json!([call("r1", "read", read("/w/e"))])), results(2, json!([ok("r1", "")]))];
    let (mut wire, l) = wired(&history);
    let v = wire.view(&l, "/w/e").versions[0].clone();
    assert_eq!((v.content, v.completeness, v.len), (Content::Empty, Completeness::Complete, 0));
    assert_eq!(caption_of(&v), "read snapshot · empty file · 14:02");
    assert_eq!(content_line(&v), None);
}

#[test]
fn a_stub_of_a_stale_read_is_latest_as_of_the_stub() {
    let stub = format!("{}r1{}", synaps_client::transcript::reads::UNCHANGED.0, synaps_client::transcript::reads::UNCHANGED.1);
    let history = [
        calls(1, json!([call("r1", "read", read("/w/a"))])),
        results(2, json!([ok("r1", "1\tx\n")])),
        calls(3, json!([call("b1", "bash", json!({"command": "touch /w/a"}))])),
        results(4, json!([ok("b1", "")])),
        calls(5, json!([call("r2", "read", read("/w/a"))])),
        results(6, json!([ok("r2", &stub)])),
    ];
    let (mut wire, l) = wired(&history);
    let view = wire.view(&l, "/w/a");
    let [r1, r2] = view.versions.as_slice() else { panic!("{view:?}") };
    assert!(matches!(r1.status, Status::Stale(Stale::Changed { by: Cause::Shell("bash", "touch"), .. })));
    assert_eq!((&r2.status, r2.content), (&Status::Latest, r1.content));
}

#[test]
fn a_projection_is_measured_and_said_when_not_kept() {
    // Kept: its length is the edit's arithmetic, and its bytes.
    let history = [
        calls(1, json!([call("w1", "write", write("/w/a", "aaaabbbb"))])),
        results(2, json!([ok("w1", "ok")])),
        calls(3, json!([call("e1", "edit", edit("/w/a", "bbbb", "cc"))])),
        results(4, json!([ok("e1", "ok")])),
    ];
    let (mut wire, l) = wired(&history);
    let view = wire.view(&l, "/w/a");
    assert_eq!((view.versions[0].len, view.versions[1].len), (8, 6));
    // Evicted, it is made again when viewed: the same text, a new source.
    let Content::Kept(first) = view.versions[1].content else { panic!() };
    wire.store.evict(first);
    let again = wire.view(&l, "/w/a").versions[1].clone();
    assert!(matches!(again.content, Content::Kept(id) if id != first));
    assert_eq!(text(&wire, &again), "aaaacc");
    // Over the payload cap: refused, said, and seeding nothing.
    let l = lineage("s1", 0);
    let mut wire = Wire { store: SourceStore::with_caps(1000, 500, 10), ..Wire::default() };
    let history = [
        calls(1, json!([call("w1", "write", write("/w/a", "aaaabbbc"))])),
        results(2, json!([ok("w1", "ok")])),
        calls(3, json!([call("e1", "edit", edit("/w/a", "c", "cccc"))])),
        results(4, json!([ok("e1", "ok")])),
        calls(5, json!([call("e2", "edit", edit("/w/a", "aaaa", "d"))])),
        results(6, json!([ok("e2", "ok")])),
    ];
    wire.history(&l, CWD, &history);
    let view = wire.view(&l, "/w/a");
    assert_eq!(view.versions.len(), 2, "{view:?}");
    let p = &view.versions[1];
    assert_eq!((p.content, p.len, p.seeds), (Content::NotKept(Refused::OverMax, 11), 11, false));
    assert_eq!(content_line(p).as_deref(), Some("not kept: over 8 MiB"));
    // A cap at its length keeps it.
    let mut wire = Wire { store: SourceStore::with_caps(1000, 500, 10), ..Wire::default() };
    wire.history(&l, CWD, &history[..2]);
    wire.history(&l, CWD, &[calls(3, json!([call("e1", "edit", edit("/w/a", "c", "ccc"))])), results(4, json!([ok("e1", "ok")]))]);
    let p = wire.view(&l, "/w/a").versions[1].clone();
    assert_eq!(text(&wire, &p), "aaaabbbccc");
}

#[test]
fn queued_calls_all_started_prove_their_order_too() {
    let l = lineage("s1", 0);
    let mut wire = Wire::default();
    let [w0, r0, c, r] = one_step();
    wire.history(&l, CWD, &[w0, r0]);
    heard(
        &mut wire,
        &l,
        &[("tool_started", "x"), ("result", "x"), ("tool_started", "y"), ("result", "y"), ("tool_started", "r"), ("result", "r")],
    );
    wire.history(&l, CWD, &[c, r]);
    assert!(wire.view(&l, "/w/a").newest().unwrap().latest());
}

#[test]
fn a_closed_tab_lets_its_row_be_evicted() {
    let history = [calls(1, json!([call("w1", "write", write("/w/a", "0123456789"))])), results(2, json!([ok("w1", "ok")]))];
    let l = lineage("s1", 0);
    let mut wire = Wire { store: SourceStore::with_caps(15, 15, 15), ..Wire::default() };
    wire.history(&l, CWD, &history);
    let pin = wire.open(&l, "/w/a", false).unwrap();
    assert_eq!(wire.store.admit(10, Prov::ReadResult), Admission::Refuse(Refused::NoRoom), "a row open in a tab stays");
    wire.close_tab(&pin);
    assert_eq!(wire.store.admit(10, Prov::ReadResult), Admission::Keep);
    assert!(!wire.store.contains(pin.source.unwrap()));
}

#[test]
fn a_read_of_no_lines_or_one_says_so() {
    let history = [
        calls(1, json!([call("r1", "read", json!({"path": "/w/a", "limit": 0})), call("r2", "read", json!({"path": "/w/b", "limit": 1}))])),
        results(2, json!([ok("r1", "\n... (3 more lines)"), ok("r2", "1\tx\n\n... (2 more lines)")])),
    ];
    let (mut wire, l) = wired(&history);
    let none = wire.view(&l, "/w/a").versions[0].clone();
    assert_eq!((caption_of(&none), content_line(&none).as_deref()), ("read snapshot · 14:02".into(), Some("no lines were read (of 3)")));
    let one = wire.view(&l, "/w/b").versions[0].clone();
    assert_eq!(
        (caption_of(&one), content_line(&one).as_deref()),
        ("lines 1 of 3 · read snapshot · 14:02".into(), Some("only line 1 was read (of 3)"))
    );
    // A one-line gap: an enormous line both cuts fell in.
    let big = format!("1\t{}", "a".repeat(9000));
    let v = format!(
        "{}\n[... file lines 1-1 omitted ...]\n{}\n\n[Output virtualised: {} bytes; file lines 1-1 are omitted above. Read /w/c with offset=0 limit=1 to see them.]",
        &big[..4000],
        &big[7000..],
        big.len() + 1
    );
    let history = [calls(1, json!([call("r3", "read", read("/w/c"))])), results(2, json!([ok("r3", &v)]))];
    let (mut wire, l) = wired(&history);
    let c = wire.view(&l, "/w/c").versions[0].clone();
    assert_eq!(content_line(&c).as_deref(), Some("line 1 wasn't sent: the read sent its head and tail"));
}

#[test]
fn sizes_and_counts_read_as_the_house_writes_them() {
    assert_eq!([0, 512, 1023, 1024, 832 << 10, (1 << 20) - 1].map(size), ["0 B", "512 B", "1023 B", "1 KiB", "832 KiB", "1023 KiB"]);
    assert_eq!([1 << 20, 8 << 20, (12 << 20) + (1 << 19), (1 << 20) + 1].map(size), ["1 MiB", "8 MiB", "12.5 MiB", "1.0 MiB"]);
    assert_eq!([0, 7, 999, 1000, 1204, 12345, 1234567].map(grouped), ["0", "7", "999", "1,000", "1,204", "12,345", "1,234,567"]);
    let body: Vec<String> = (1..=1204).map(|i| i.to_string()).collect();
    let history = [calls(1, json!([call("r1", "read", read("/w/a"))])), results(2, json!([ok("r1", &lines(&body, 0))]))];
    let (mut wire, l) = wired(&history);
    assert_eq!(caption_of(&wire.view(&l, "/w/a").versions[0]), "read snapshot · 1,204 lines · 14:02");
    let history = [
        calls(1, json!([call("r1", "read", json!({"path": "/w/a", "limit": 1000}))])),
        results(2, json!([ok("r1", &lines(&body[..1000], 204))])),
    ];
    let (mut wire, l) = wired(&history);
    let v = wire.view(&l, "/w/a").versions[0].clone();
    assert_eq!(caption_of(&v), "lines 1–1,000 of 1,204 · read snapshot · 14:02");
    assert_eq!(content_line(&v).as_deref(), Some("only lines 1–1,000 were read (of 1,204)"));
}

// ── P1 acceptance 1: no claim about the disk ──────────────────────────

#[test]
fn no_caption_or_line_claims_the_disk() {
    let mut words = Vec::new();
    let mut every = |wire: &mut Wire, l: &Lineage, path: &str| {
        let view = wire.view(l, path);
        for v in &view.versions {
            words.push(caption_of(v));
            words.extend(stale_of(v));
            words.extend(content_line(v));
        }
        for (_, a) in &view.attempts {
            words.extend(attempt_line(a, path));
        }
    };
    let (mut wire, l) = wired(&one_step());
    every(&mut wire, &l, "/w/a");
    let history = [
        calls(1, json!([call("w1", "write", write("/w/a", "a\n"))])),
        results(2, json!([ok("w1", "ok")])),
        calls(3, json!([call("e1", "edit", edit("/w/a", "a", "b"))])),
        results(4, json!([ok("e1", "ok")])),
        calls(5, json!([call("r1", "read", read("/w/doc.pdf")), call("r2", "read", read("/w/x")), call("r3", "read", read("/w/y"))])),
        results(
            6,
            json!([
                ok(
                    "r1",
                    "Tool execution failed: File '/w/doc.pdf' appears to be binary (not valid UTF-8). Use `bash` with `xxd` or `file` to inspect binary files. Image files (png/jpg/gif/webp) are returned as images automatically."
                ),
                ok("r2", "Tool execution failed: No such file or directory (os error 2)"),
                ok("r3", "hooked: not a read")
            ]),
        ),
    ];
    let (mut wire, l) = wired(&history);
    for p in ["/w/a", "/w/doc.pdf", "/w/x", "/w/y"] {
        every(&mut wire, &l, p);
    }
    words.extend([NOT_ON_WIRE, EVICTED, UNRECOGNIZED, LINES_NOT_BYTES].map(String::from));
    assert!(words.contains(&"a read of this file sends no bytes: Synaps reads text and images. It opens here when it's attached, or (when available) from this machine.".to_string()), "{words:#?}");
    assert!(words.contains(&"the agent's read failed: No such file or directory (os error 2)".to_string()));
    assert!(words.contains(&UNRECOGNIZED.to_string()));
    for w in &words {
        let lower = w.to_lowercase();
        assert!(
            !lower.contains("current") && !lower.contains("on disk") && !lower.contains("disk contents") && !lower.contains("now "),
            "{w}"
        );
    }
    assert_eq!(
        attempt_line(&Attempt::Binary, "/w/a.txt").as_deref(),
        Some("a read of this file sends no bytes: Synaps reads text and images.")
    );
}

// ── P1 acceptance 4: replaced, closed, evicted ────────────────────────

#[test]
fn replaced_closed_or_evicted_leaves_no_current_state_claim() {
    let history = [calls(1, json!([call("w1", "write", write("/w/a", "a\n"))])), results(2, json!([ok("w1", "ok")]))];
    let (mut wire, l) = wired(&history);
    let pin = wire.open(&l, "/w/a", true).unwrap();
    assert_eq!(wire.pin_state(&pin), PinState::Latest);
    // A later change elsewhere in the lineage: stale.
    wire.history(&l, CWD, &[calls(3, json!([call("b1", "bash", json!({"command": "rm /w/a"}))])), results(4, json!([ok("b1", "")]))]);
    assert!(matches!(wire.pin_state(&pin), PinState::Stale(Stale::Changed { by: Cause::Shell("bash", "rm"), .. })));
    // The history replaced (clear, resume, compaction): a new generation.
    let next = lineage("s1", 1);
    wire.history(&next, CWD, &history);
    assert_eq!(wire.pin_state(&pin), PinState::Replaced);
    // The tab's text stays its own (an orphan), and claims nothing.
    assert!(wire.store.contains(pin.source.unwrap()));
    // Closed.
    let pin2 = wire.open(&next, "/w/a", false).unwrap();
    wire.closed(&next.endpoint, &next.session);
    assert_eq!(wire.pin_state(&pin2), PinState::Closed);
    // Evicted: its text let go of.
    let (mut wire, l) = wired(&history);
    let pin = wire.open(&l, "/w/a", false).unwrap();
    wire.close_tab(&pin);
    wire.store.evict(pin.source.unwrap());
    assert_eq!(wire.pin_state(&pin), PinState::Gone);
    assert_eq!(content_line(&wire.view(&l, "/w/a").versions[0]).as_deref(), Some(EVICTED));
}

/// A prompt (the user's message): stamped before its round's calls ran.
fn prompt(m: u32) -> Value {
    json!({"role": "user", "content": "go", "_synaps_at": at(m)})
}

#[test]
fn another_session_on_the_endpoint_marks_it_stale() {
    let mut wire = Wire::default();
    let (a, b, c) = (lineage("a", 0), lineage("b", 0), lineage("c", 0));
    let other = Lineage { endpoint: "unix:/elsewhere.sock".into(), ..lineage("d", 0) };
    // C's write ran by 14:00; A's read, after 14:01.
    wire.history(&c, CWD, &[prompt(0), calls(0, json!([call("w0", "write", write("a", "y"))])), results(0, json!([ok("w0", "ok")]))]);
    wire.history(&a, CWD, &[prompt(1), calls(2, json!([call("r1", "read", read("/w/a"))])), results(2, json!([ok("r1", "1\tx\n")]))]);
    // Another endpoint's change, a read in another session, and changes
    // that never ran: nothing.
    wire.history(
        &other,
        CWD,
        &[prompt(3), calls(3, json!([call("w1", "write", write("/w/a", "y"))])), results(4, json!([ok("w1", "ok")]))],
    );
    let b_history = [
        prompt(3),
        calls(3, json!([call("r9", "read", read("/w/a"))])),
        results(4, json!([ok("r9", "1\tx\n")])),
        calls(5, json!([call("w3", "write", write("a", "y")), call("w4", "write", write("a", "y"))])),
        results(
            6,
            json!([
                ok("w3", "Tool call not executed: the turn's tool budget is spent"),
                ok("w4", "Tool execution failed: Permission denied")
            ]),
        ),
    ];
    wire.history(&b, CWD, &b_history);
    assert_eq!(wire.view(&a, "/w/a").versions[0].status, Status::Latest);
    wire.history(&b, CWD, &[calls(7, json!([call("w2", "write", write("./a", "z"))])), results(8, json!([ok("w2", "ok")]))]);
    let v = wire.view(&a, "/w/a").versions[0].clone();
    assert_eq!(stale_of(&v).as_deref(), Some("older snapshot (14:02) · changed in another session at 14:08"));
    assert!(!v.seeds);
}

/// Shady's R175-02: A writes, B changes the file, A edits it. A's write
/// can't seed the edit's replay: the file it was is not the file the edit
/// ran on. Asked between, or after A's edit but before B was heard, the
/// same.
#[test]
fn another_sessions_change_between_a_base_and_an_edit_stops_the_replay() {
    let (a, b) = (lineage("a", 0), lineage("b", 0));
    let a_write = [prompt(0), calls(1, json!([call("w1", "write", write("/w/a", "foo\n"))])), results(2, json!([ok("w1", "ok")]))];
    let b_write =
        [prompt(3), calls(3, json!([call("wb", "write", write("/w/a", "foo\nexternal\n"))])), results(4, json!([ok("wb", "ok")]))];
    let b_failed = [
        prompt(3),
        calls(3, json!([call("mb", "multi_edit", json!({"edits": [{"path": "/w/a", "op": "append", "text": "B"}]}))])),
        results(4, json!([ok("mb", "Tool execution failed: commit failed: /w/a: rename: Permission denied")])),
    ];
    let a_edit = [calls(5, json!([call("e1", "edit", edit("/w/a", "foo", "bar"))])), results(6, json!([ok("e1", "ok")]))];
    let only_a_stale = |v: &FileView, why: &str| {
        assert_eq!(v.versions.len(), 1, "{why}: {v:?}");
        let w = &v.versions[0];
        assert_eq!(
            (w.kind, &w.status, w.seeds),
            (Kind::WritePayload, &Status::Stale(Stale::Elsewhere { at: Some(at(4).into()) }), false),
            "{why}"
        );
        assert_eq!(stale_of(w).as_deref(), Some("older snapshot (14:02) · changed in another session at 14:04"), "{why}");
    };
    for (b_history, between) in [(&b_write, false), (&b_write, true), (&b_failed, false), (&b_failed, true)] {
        let mut wire = Wire::default();
        wire.history(&a, CWD, &a_write);
        wire.history(&b, CWD, b_history);
        if between {
            let v = wire.view(&a, "/w/a");
            assert!(!v.versions[0].seeds && v.versions[0].status != Status::Latest, "stale before the edit, seeding nothing");
        }
        wire.history(&a, CWD, &a_edit);
        let used = wire.store.used();
        only_a_stale(&wire.view(&a, "/w/a"), &format!("between {between}"));
        assert_eq!(wire.store.used(), used, "no projection made");
    }
    // A projection made before B was heard is not one once it is.
    let mut wire = Wire::default();
    wire.history(&a, CWD, &a_write);
    wire.history(&a, CWD, &a_edit);
    let v = wire.view(&a, "/w/a");
    assert_eq!((v.versions[1].kind, &v.versions[1].status), (Kind::EditProjection, &Status::Latest));
    wire.history(&b, CWD, &b_write);
    only_a_stale(&wire.view(&a, "/w/a"), "heard after");
}

#[test]
fn a_fresh_write_or_read_after_another_sessions_change_is_latest_again() {
    let (a, b) = (lineage("a", 0), lineage("b", 0));
    let mut wire = Wire::default();
    wire.history(
        &a,
        CWD,
        &[prompt(0), calls(1, json!([call("w1", "write", write("/w/a", "foo\n"))])), results(2, json!([ok("w1", "ok")]))],
    );
    wire.history(
        &b,
        CWD,
        &[prompt(3), calls(3, json!([call("wb", "write", write("/w/a", "foo\nexternal\n"))])), results(4, json!([ok("wb", "ok")]))],
    );
    let a_after = [
        calls(5, json!([call("e1", "edit", edit("/w/a", "foo", "bar"))])),
        results(6, json!([ok("e1", "ok")])),
        calls(7, json!([call("w2", "write", write("/w/a", "foo\nexternal\n"))])),
        results(8, json!([ok("w2", "ok")])),
        calls(9, json!([call("e2", "edit", edit("/w/a", "foo", "bar"))])),
        results(10, json!([ok("e2", "ok")])),
    ];
    wire.history(&a, CWD, &a_after);
    let v = wire.view(&a, "/w/a");
    let kinds: Vec<(Kind, bool)> = v.versions.iter().map(|v| (v.kind, v.latest())).collect();
    assert_eq!(kinds, vec![(Kind::WritePayload, false), (Kind::WritePayload, false), (Kind::EditProjection, true)]);
    let p = v.newest().unwrap();
    assert_eq!((text(&wire, p), p.seeds, &p.chain), ("bar\nexternal\n".to_string(), true, &vec![Arc::from("w2"), Arc::from("e2")]));
    wire.history(&a, CWD, &[calls(11, json!([call("r3", "read", read("/w/a"))])), results(12, json!([ok("r3", "1\tbar\n2\texternal\n")]))]);
    let v = wire.view(&a, "/w/a");
    assert_eq!((v.newest().unwrap().kind, v.newest().unwrap().latest()), (Kind::ReadSnapshot, true));
}

/// The same with B gone before A's later calls are heard (R178-03): B's
/// change, kept, still stops the edit's replay from A's old write; A's
/// fresh write after is latest again.
#[test]
fn a_fresh_write_after_a_gone_sessions_change_is_latest_again() {
    let (a, b) = (lineage("a", 0), lineage("b", 0));
    let mut wire = Wire::default();
    wire.history(
        &a,
        CWD,
        &[prompt(0), calls(1, json!([call("w1", "write", write("/w/a", "foo\n"))])), results(2, json!([ok("w1", "ok")]))],
    );
    wire.history(
        &b,
        CWD,
        &[prompt(3), calls(3, json!([call("wb", "write", write("/w/a", "foo\nexternal\n"))])), results(4, json!([ok("wb", "ok")]))],
    );
    wire.closed(&b.endpoint, &b.session);
    let a_after = [
        calls(5, json!([call("e1", "edit", edit("/w/a", "foo", "bar"))])),
        results(6, json!([ok("e1", "ok")])),
        calls(7, json!([call("w2", "write", write("/w/a", "foo\nexternal\n"))])),
        results(8, json!([ok("w2", "ok")])),
    ];
    wire.history(&a, CWD, &a_after);
    let v = wire.view(&a, "/w/a");
    let kinds: Vec<(Kind, bool)> = v.versions.iter().map(|v| (v.kind, v.latest())).collect();
    assert_eq!(kinds, vec![(Kind::WritePayload, false), (Kind::WritePayload, true)], "no projection of e1 over w1");
    assert!(matches!(v.versions[0].status, Status::Stale(Stale::Elsewhere { .. })));
    assert_eq!(text(&wire, v.newest().unwrap()), "foo\nexternal\n");
}

/// A call ran after the last stamp before its message, by its result's
/// stamp (the CLI stamps a round's messages together, after they ran). B's
/// change is before A's version only when B's result is stamped before A's
/// round began, after it only when B's round began after A's result; else
/// neither is proved, and A's version is stale and seeds nothing.
#[test]
fn another_sessions_change_is_ordered_only_by_what_the_stamps_prove() {
    let (a, b) = (lineage("a", 0), lineage("b", 0));
    let a_read = |p: u32, c: u32| [prompt(p), calls(c, json!([call("r1", "read", read("/w/a"))])), results(c, json!([ok("r1", "1\tx\n")]))];
    let b_write =
        |p: u32, c: u32| [prompt(p), calls(c, json!([call("wb", "write", write("/w/a", "y"))])), results(c, json!([ok("wb", "ok")]))];
    let status = |a_history: &[Value], b_history: &[Value]| {
        let mut wire = Wire::default();
        wire.history(&a, CWD, a_history);
        wire.history(&b, CWD, b_history);
        wire.view(&a, "/w/a").versions[0].status.clone()
    };
    let elsewhere = |m: u32| Status::Stale(Stale::Elsewhere { at: Some(at(m).into()) });
    // B's result at 14:01, A's round from 14:02: before it.
    assert_eq!(status(&a_read(2, 3), &b_write(0, 1)), Status::Latest);
    // A round of two reads of it: from the earlier start to the later end.
    let two = |first: u32| {
        [
            prompt(2),
            calls(3, json!([call("r1", "read", read("/w/a"))])),
            results(first, json!([ok("r1", "1\tx\n")])),
            calls(5, json!([call("r2", "read", read("/w/a")), call("r3", "read", read("/w/a"))])),
            results(6, json!([ok("r2", "1\tx\n"), ok("r3", "1\tx\n")])),
        ]
    };
    assert_eq!(status(&two(4), &b_write(0, 1)), Status::Latest);
    let mut wire = Wire::default();
    wire.history(&a, CWD, &two(4));
    wire.history(&b, CWD, &b_write(5, 7));
    assert!(wire.view(&a, "/w/a").versions.iter().all(|v| v.status == elsewhere(7)), "after the first, not proved after the two");
    // B's round from 14:02, A's result at 14:01: after it.
    assert_eq!(status(&a_read(0, 1), &b_write(2, 3)), elsewhere(3));
    // The same minute, or overlapping rounds: not proved either way.
    assert_eq!(status(&a_read(1, 1), &b_write(1, 1)), elsewhere(1));
    // B's result stamped in the second A's round began: not proved before.
    assert_eq!(status(&a_read(2, 3), &b_write(1, 2)), elsewhere(2));
    assert_eq!(status(&a_read(1, 3), &b_write(2, 4)), elsewhere(4));
    assert_eq!(status(&a_read(2, 4), &b_write(1, 3)), elsewhere(3));
    // A round with nothing stamped before it, or stamped later than it ran
    // (a history out of order): its start is unknown.
    let unstamped = [calls(3, json!([call("r1", "read", read("/w/a"))])), results(3, json!([ok("r1", "1\tx\n")]))];
    assert_eq!(status(&unstamped, &b_write(0, 1)), elsewhere(1));
    let backwards = [prompt(9), calls(3, json!([call("r1", "read", read("/w/a"))])), results(3, json!([ok("r1", "1\tx\n")]))];
    assert_eq!(status(&backwards, &b_write(0, 1)), elsewhere(1));
    // B's change with no time at all: never proved before anything.
    let legacy = [
        json!({"role": "assistant", "content": [call("wb", "write", write("/w/a", "y"))]}),
        json!({"role": "user", "content": [ok("wb", "ok")]}),
    ];
    let mut wire = Wire::default();
    wire.history(&a, CWD, &a_read(2, 3));
    wire.history(&b, CWD, &legacy);
    let v = wire.view(&a, "/w/a").versions[0].clone();
    assert_eq!(v.status, Status::Stale(Stale::Elsewhere { at: None }));
    assert_eq!(stale_of(&v).as_deref(), Some("older snapshot (14:03) · changed in another session"));
    // After A's edit: its projection is made, then stale.
    let a_edit = [
        prompt(0),
        calls(1, json!([call("w1", "write", write("/w/a", "foo\n"))])),
        results(1, json!([ok("w1", "ok")])),
        calls(2, json!([call("e1", "edit", edit("/w/a", "foo", "bar"))])),
        results(2, json!([ok("e1", "ok")])),
    ];
    let mut wire = Wire::default();
    wire.history(&a, CWD, &a_edit);
    wire.history(&b, CWD, &b_write(5, 6));
    let v = wire.view(&a, "/w/a");
    let p = v.newest().unwrap();
    assert_eq!((p.kind, &p.status, p.seeds), (Kind::EditProjection, &elsewhere(6), false));
    assert_eq!(text(&wire, p), "bar\n");
    // A live call: its time (14:30 here) is its forwarding's, no start;
    // once its history lands, the stamp before it is (14:02, after B's).
    let mut wire = Wire::default();
    wire.history(&b, CWD, &b_write(0, 1));
    wire.history(&a, CWD, &[prompt(2)]);
    live(&mut wire, &a, json!({"kind": "llm", "llm": "tool_use", "tool_name": "write", "tool_id": "w9", "input": write("/w/a", "live\n")}));
    live(&mut wire, &a, json!({"kind": "llm", "llm": "tool_result", "tool_id": "w9", "result": "ok"}));
    assert_eq!(wire.view(&a, "/w/a").versions[0].status, elsewhere(1));
    wire.history(&a, CWD, &[calls(31, json!([call("w9", "write", write("/w/a", "live\n"))])), results(31, json!([ok("w9", "ok")]))]);
    assert_eq!(wire.view(&a, "/w/a").versions[0].status, Status::Latest);
}

/// Shady's R175-02, round 2: a live event's time is when A's session actor
/// forwarded it, which can be after the call ran. A writes at 14:01, B
/// changes the file (its result at 14:04), and A's write is forwarded at
/// 14:05 (or replayed by an attach at 14:30); A's round is stamped at 14:07
/// (a slow tool kept it open), then A edits. A's write is never proved
/// after B's change: before its history, after it, and after the edit, it
/// is stale and nothing replays through it.
#[test]
fn a_live_events_time_never_proves_its_call_ran_after_another_sessions_change() {
    let (a, b) = (lineage("a", 0), lineage("b", 0));
    let b_write =
        [prompt(3), calls(4, json!([call("wb", "write", write("/w/a", "foo\nexternal\n"))])), results(4, json!([ok("wb", "ok")]))];
    let forwarded = [
        json!({"kind": "llm", "llm": "tool_use", "tool_name": "write", "tool_id": "wa", "input": write("/w/a", "foo\n")}),
        json!({"kind": "llm", "llm": "tool_result", "tool_id": "wa", "result": "ok"}),
    ];
    let landed = [calls(7, json!([call("wa", "write", write("/w/a", "foo\n"))])), results(7, json!([ok("wa", "ok")]))];
    let a_edit = [calls(8, json!([call("ea", "edit", edit("/w/a", "foo", "bar"))])), results(9, json!([ok("ea", "ok")]))];
    let only_the_write_stale = |wire: &mut Wire, why: &str| {
        let v = wire.view(&a, "/w/a");
        assert_eq!(v.versions.len(), 1, "{why}: no replay through B's change: {v:?}");
        let w = &v.versions[0];
        let b_at = Status::Stale(Stale::Elsewhere { at: Some(at(4).into()) });
        assert_eq!((w.kind, &w.status, w.seeds), (Kind::WritePayload, &b_at, false), "{why}");
    };
    for attach in [false, true] {
        let mut wire = Wire::default();
        wire.history(&b, CWD, &b_write);
        if attach {
            wire.attach(&a, &mut attached(&[prompt(0)], &forwarded));
        } else {
            wire.history(&a, CWD, &[prompt(0)]);
            for e in &forwarded {
                wire.event(&a, CWD, &ev(e.clone()), &at(5), None);
            }
        }
        only_the_write_stale(&mut wire, &format!("attach {attach}: live"));
        wire.history(&a, CWD, &landed);
        only_the_write_stale(&mut wire, &format!("attach {attach}: its history"));
        wire.history(&a, CWD, &a_edit);
        let used = wire.store.used();
        only_the_write_stale(&mut wire, &format!("attach {attach}: the edit"));
        assert_eq!(wire.store.used(), used, "no projection made");
    }
}

/// The history's copy of a live call: its times replace the live ones,
/// whatever they were (none kept, a known one or none).
#[test]
fn a_calls_history_copy_replaces_its_live_times() {
    let l = lineage("a", 0);
    let mut wire = Wire::default();
    wire.history(&l, CWD, &[prompt(0)]);
    let f = wire.files.get_mut(&l.session_key()).unwrap();
    let cases = [(Some(at(2)), Some(at(3))), (None, None), (Some(at(2)), None), (None, Some(at(3)))];
    for (k, (since, at_)) in cases.into_iter().enumerate() {
        let id: Arc<str> = format!("w{k}").into();
        let live = capture::FileCall {
            call: id.clone(),
            op: FileOp::Write,
            paths: vec!["/w/a".into()],
            input: Input::None,
            step: capture::LIVE_STEP,
            place: 0,
            at: Some(at(5).into()),
            since: Some(at(5).into()),
            replaces: false,
        };
        f.take(FileEvent::Call(live), &mut wire.store);
        let (since, at_): (Option<Arc<str>>, Option<Arc<str>>) = (since.map(Into::into), at_.map(Into::into));
        f.take(FileEvent::Again { call: id.clone(), step: 1, place: 0, at: at_.clone(), since: since.clone() }, &mut wire.store);
        let c = &f.calls[&id];
        assert_eq!((&c.since, &c.at, c.step), (&since, &at_, 1));
    }
}

/// The ledger's books: what it says it holds is what its sources hold, and
/// nothing outside it holds a source's text but a job it charged.
fn audit(s: &SourceStore) {
    assert_eq!(s.held, s.sources.values().map(|x| x.bytes).sum::<usize>(), "held");
    for (id, x) in &s.sources {
        match &x.body {
            Body::Text(parts) => {
                assert_eq!(x.bytes, parts.iter().map(|p| p.len()).sum::<usize>(), "{id:?}'s bytes");
                for p in parts.iter() {
                    assert!(Arc::strong_count(p) <= 1 + x.jobs as usize, "{id:?}: held outside the ledger");
                }
            }
            Body::Pdf(b) => assert_eq!(x.bytes, b.capacity() + PDF_ENTRY_COST, "{id:?}'s bytes"),
        }
    }
}

/// The ids of `call`'s input in `l`'s index.
fn input_id(wire: &Wire, l: &Lineage, call: &str) -> SourceId {
    wire.files[&l.session_key()].input(call).and_then(Held::id).unwrap()
}

/// Shady's R175-03: a projection reads its base and its edit's strings;
/// they stay charged and are never evicted to make room for it.
#[test]
fn a_projection_never_evicts_what_it_reads() {
    let l = lineage("s1", 0);
    let base = format!("{}{}", "X".repeat(11), "a".repeat(29));
    let history = [
        calls(1, json!([call("w1", "write", write("/w/a", &base))])),
        results(2, json!([ok("w1", "ok")])),
        calls(3, json!([call("w2", "write", write("/w/b", &"b".repeat(38)))])),
        results(4, json!([ok("w2", "ok")])),
        calls(5, json!([call("e1", "edit", edit("/w/a", &"X".repeat(11), &"Y".repeat(11)))])),
        results(6, json!([ok("e1", "ok")])),
    ];
    // 100 bytes held of 100: only the other write (38) could go, too few.
    let mut wire = Wire { store: SourceStore::with_caps(100, 50, 40), ..Wire::default() };
    wire.history(&l, CWD, &history);
    let ids = [input_id(&wire, &l, "w1"), input_id(&wire, &l, "e1"), input_id(&wire, &l, "w2")];
    assert_eq!(wire.store.used(), 100);
    let v = wire.view(&l, "/w/a");
    assert_eq!(v.versions[1].content, Content::NotKept(Refused::NoRoom, 40));
    assert_eq!(content_line(&v.versions[1]).as_deref(), Some("not kept: too large with the other open files"));
    assert!(ids.iter().all(|&id| wire.store.contains(id)), "nothing evicted for a refusal");
    assert_eq!((wire.store.used(), wire.store.peak()), (100, 100));
    audit(&wire.store);
    // With room from the other write, it goes; the base and edit stay.
    let mut wire = Wire { store: SourceStore::with_caps(110, 50, 40), ..Wire::default() };
    wire.history(&l, CWD, &history);
    let v = wire.view(&l, "/w/a");
    assert_eq!(text(&wire, &v.versions[1]), format!("{}{}", "Y".repeat(11), "a".repeat(29)));
    assert_eq!([0, 1, 2].map(|i| wire.store.contains(ids[i])), [true, true, false]);
    assert!(wire.store.peak() <= 110);
    audit(&wire.store);
    // Refused for room is asked again: once a tab lets go, it is made.
    let mut wire = Wire { store: SourceStore::with_caps(102, 50, 40), ..Wire::default() };
    wire.history(&l, CWD, &history);
    let pin = wire.open(&l, "/w/b", true).unwrap();
    assert_eq!(wire.view(&l, "/w/a").versions[1].content, Content::NotKept(Refused::NoRoom, 40));
    wire.close_tab(&pin);
    let v = wire.view(&l, "/w/a");
    assert!(matches!(v.versions[1].content, Content::Kept(_)) && v.versions[1].seeds);
    audit(&wire.store);
}

/// A projection over the payload cap is refused for good: it says so
/// even once what it was made from is gone.
#[test]
fn a_projection_over_the_cap_stays_refused() {
    let l = lineage("s1", 0);
    let history = [
        calls(1, json!([call("w1", "write", write("/w/a", &format!("XX{}", "a".repeat(28))))])),
        results(2, json!([ok("w1", "ok")])),
        calls(3, json!([call("e1", "edit", edit("/w/a", "XX", &"Y".repeat(22)))])),
        results(4, json!([ok("e1", "ok")])),
    ];
    let mut wire = Wire { store: SourceStore::with_caps(100, 50, 40), ..Wire::default() };
    wire.history(&l, CWD, &history);
    assert_eq!(wire.view(&l, "/w/a").versions[1].content, Content::NotKept(Refused::OverMax, 50));
    wire.store.drop_row(input_id(&wire, &l, "w1"));
    let v = wire.view(&l, "/w/a");
    assert_eq!((v.versions[0].content, v.versions[1].content), (Content::Gone, Content::NotKept(Refused::OverMax, 50)));
}

#[test]
fn a_lease_keeps_its_sources_charged_until_its_job_ends() {
    let o = lineage("s1", 0);
    let mut s = SourceStore::with_caps(100, 50, 60);
    let held = |s: &mut SourceStore, c: &str| {
        assert_eq!(s.admit(40, Prov::WriteContent), Admission::Keep);
        s.hold(vec![c.repeat(40).into()], &o)
    };
    let (a, b) = (held(&mut s, "a"), held(&mut s, "b"));
    s.settle();
    let got = s.lease(&[a], |s, parts| {
        assert_eq!(&*parts[0][0], "a".repeat(40));
        assert_eq!(Arc::strong_count(&parts[0][0]), 2, "the job's clone, charged");
        // Room is made from what isn't leased: b, though a is older.
        assert_eq!(s.admit(30, Prov::Projection), Admission::Keep);
        assert!(s.contains(a) && !s.contains(b));
        // Only the lease is left to evict: refused, nothing evicted.
        assert_eq!(s.admit(60, Prov::Projection), Admission::Refuse(Refused::NoRoom));
        assert!(s.contains(a));
        audit(s);
        7
    });
    assert_eq!(got, Some(7));
    s.settle();
    assert_eq!((s.sources[&a].jobs, Arc::strong_count(&s.get(a).unwrap()[0])), (0, 1), "given back, its clone dropped");
    // A lease of a source no longer kept is none, and borrows nothing.
    assert_eq!(s.lease(&[a, SourceId(99)], |_, _| ()), None);
    assert_eq!(s.sources[&a].jobs, 0);
    // An orphan nothing else keeps goes when its lease ends.
    s.drop_row(a);
    assert!(!s.contains(a));
    let c = held(&mut s, "c");
    s.settle();
    s.lease(&[c], |s, _| {
        s.drop_row(c);
        assert!(s.contains(c), "leased: kept");
    });
    assert!(!s.contains(c), "let go with its lease");
    assert_eq!(s.used(), 0);
}

/// Shady's R175-04: an orphan that leaves the screen is evictable again,
/// so the orphans are trimmed back under the keep cap then. While on
/// screen they may hold more (never evicted); admission still caps the
/// whole.
#[test]
fn hiding_orphans_trims_them_back_under_the_keep_cap() {
    let o = lineage("s1", 0);
    let mut s = SourceStore::with_caps(100, 25, 40);
    let mut ids = Vec::new();
    for c in ["a", "b"] {
        assert_eq!(s.admit(20, Prov::WriteContent), Admission::Keep);
        ids.push(s.hold(vec![c.repeat(20).into()], &o));
    }
    s.settle();
    for &id in &ids {
        assert!(s.open(id, true));
        s.drop_row(id);
    }
    assert_eq!(s.orphans(), 40, "on screen: kept past the cap");
    // The whole is still capped: 40 held, 40 more admitted, 21 more not.
    assert_eq!(s.admit(40, Prov::WriteContent), Admission::Keep);
    assert_eq!(s.admit(21, Prov::WriteContent), Admission::Refuse(Refused::NoRoom));
    s.settle();
    s.show(ids[0], false);
    assert_eq!((s.orphans(), s.contains(ids[0]), s.contains(ids[1])), (20, false, true), "the hidden one goes");
    s.show(ids[1], false);
    assert_eq!((s.orphans(), s.contains(ids[1])), (20, true), "within the cap: kept");
    // Back on screen and off again: within the cap, nothing goes.
    s.show(ids[1], true);
    s.show(ids[1], false);
    assert!(s.contains(ids[1]));
    audit(&s);
}

#[test]
fn a_late_job_cannot_bring_old_content_back() {
    let history = [calls(1, json!([call("w1", "write", write("/w/a", "old\n"))])), results(2, json!([ok("w1", "ok")]))];
    let (mut wire, l) = wired(&history);
    let id = wire.view(&l, "/w/a").versions[0].content;
    let Content::Kept(id) = id else { panic!() };
    let job = wire.store.borrow(id).unwrap();
    // Replaced while the job runs: its bytes stay charged, unowned.
    wire.history(&lineage("s1", 1), CWD, &[]);
    assert!(wire.store.contains(id));
    wire.store.give_back(id);
    assert!(!wire.store.contains(id), "let go once the job is");
    drop(job);
    wire.store.give_back(id);
    assert!(wire.store.get(id).is_none());
    assert!(wire.view(&lineage("s1", 1), "/w/a").versions.is_empty());
    assert_eq!(wire.store.used(), 0);
}

// ── measured (P1a's numbers) ──────────────────────────────────────────

/// R175-03, measured: a projection made under pressure holds no byte the
/// ledger doesn't charge. Its heap rises by the ledger's rise and the one
/// copy the projection is built in (§9's work, let go before it returns);
/// the bytes it evicts for room are freed, not just uncounted.
#[test]
fn a_projection_under_pressure_holds_only_what_the_ledger_charges() {
    crate::heap::mine();
    let mib = 1usize << 20;
    let l = lineage("s1", 0);
    let base = format!("{}{}", "X".repeat(11), "a".repeat(mib - 11));
    let history = [
        calls(1, json!([call("w1", "write", write("/w/a", &base))])),
        results(2, json!([ok("w1", "ok")])),
        calls(3, json!([call("w2", "write", write("/w/b", &"b".repeat(mib)))])),
        results(4, json!([ok("w2", "ok")])),
        calls(5, json!([call("e1", "edit", edit("/w/a", &"X".repeat(11), &"Y".repeat(11)))])),
        results(6, json!([ok("e1", "ok")])),
    ];
    let mut wire = Wire { store: SourceStore::with_caps(5 * mib / 2, mib, 2 * mib), ..Wire::default() };
    wire.history(&l, CWD, &history);
    let (base_id, other_id) = (input_id(&wire, &l, "w1"), input_id(&wire, &l, "w2"));
    let used = wire.store.used();
    let before = crate::heap::here();
    let (v, rise) = crate::heap::rise(|| wire.view(&l, "/w/a"));
    let held = crate::heap::here() - before;
    let p = v.newest().unwrap();
    assert_eq!((p.kind, p.len, p.seeds), (Kind::EditProjection, mib, true));
    assert!(wire.store.contains(base_id) && !wire.store.contains(other_id), "room from the other write only");
    let charged = wire.store.peak().saturating_sub(used) as isize;
    eprintln!(
        "PROJECT under pressure: ledger {used} -> {} bytes (cap {}), its rise {charged}; heap peak rise {rise} (the projection's one build copy: {}), held after {held}",
        wire.store.used(),
        5 * mib / 2,
        p.len
    );
    let slack = 128 << 10;
    assert!(rise <= charged + p.len as isize + slack, "heap rose {rise}: bytes held the ledger doesn't charge");
    assert!(held <= (wire.store.used() as isize - used as isize) + slack, "held {held}");
    audit(&wire.store);
}

#[test]
fn the_ledger_holds_its_caps() {
    crate::heap::mine();
    // 48 reads of 1 MiB of distinct files, then one of 20 MiB: the
    // window's sources never pass FILE_SOURCE_BYTES, and the heap holds
    // what the ledger says (plus the history itself, made before).
    let mib = lines(&vec!["x".repeat(1018); 1024], 0);
    let big = lines(&vec!["y".repeat(1018); 20 * 1024], 0);
    let mut history = Vec::new();
    for i in 0..48 {
        history.push(calls(1, json!([call(&format!("r{i}"), "read", read(&format!("/w/f{i}")))])));
        history.push(results(2, json!([ok(&format!("r{i}"), &mib)])));
    }
    history.push(calls(3, json!([call("big", "read", read("/w/big"))])));
    history.push(results(4, json!([ok("big", &big)])));
    let l = lineage("s1", 0);
    let mut wire = Wire::default();
    let before = crate::heap::here();
    let ((), rise) = crate::heap::rise(|| wire.fold(&l, CWD, &mut history, None));
    let held = crate::heap::here() - before;
    let used = wire.store.used();
    assert!(used <= FILE_SOURCE_BYTES && wire.store.peak() <= FILE_SOURCE_BYTES, "{used}");
    // The big read: an excerpt of FILE_PAYLOAD_MAX, the oldest let go.
    let v = wire.view(&l, "/w/big").versions[0].clone();
    assert_eq!((v.completeness, v.len), (Completeness::Excerpt, big.len()));
    assert!(wire.view(&l, "/w/f0").versions[0].content == Content::Gone);
    assert_eq!(wire.view(&l, "/w/f47").versions[0].completeness, Completeness::Complete);
    let mib_f = |n: isize| n as f64 / f64::from(1 << 20);
    eprintln!(
        "LEDGER sources {:.2} MiB (cap {} MiB), peak {:.2} MiB; heap held {:.2} MiB, peak rise {:.2} MiB over {:.1} MiB of payloads",
        mib_f(used as isize),
        FILE_SOURCE_BYTES >> 20,
        mib_f(wire.store.peak() as isize),
        mib_f(held),
        mib_f(rise),
        mib_f((48 * mib.len() + big.len()) as isize)
    );
    // Within a MiB of the ledger: indexes and metadata only.
    assert!(held < (used + (1 << 20)) as isize && rise < (FILE_SOURCE_BYTES + (2 << 20)) as isize, "held {held} rise {rise}");
}

/// What sessions gone changed is kept by path, a session's changes of one
/// path one span; never the viewer's own; past [`GONE_MAX`] spans, an
/// endpoint's are one wall over every path on it, the others' untouched.
#[test]
fn changes_by_sessions_gone_are_kept_bounded() {
    let (e, f) = (Arc::<str>::from("e"), Arc::<str>::from("f"));
    let (s, u) = (Arc::<str>::from("s"), Arc::<str>::from("u"));
    let t = |from: i64, to: i64| Theirs { ran: Ran { from: Some(from), to: Some(to) }, at: None };
    let key = |n: usize| PathKey::new("/w", &format!("/w/{n}"));
    let mut g = Gone::default();
    g.add(&e, &u, &key(0), t(10, 20));
    g.add(&e, &u, &key(0), t(30, 40));
    g.add(&f, &u, &key(0), t(5, 6));
    let spans: Vec<Ran> = g.of(&e, &s, &key(0)).map(|t| t.ran).collect();
    assert_eq!(spans, [Ran { from: Some(10), to: Some(40) }], "one span from the first start to the last end");
    assert_eq!(g.of(&e, &u, &key(0)).count(), 0, "never the viewer's own");
    assert_eq!(g.of(&e, &s, &key(1)).count(), 0, "another path: nothing");
    // An unknown start is unknown merged.
    g.add(&e, &u, &key(0), Theirs { ran: Ran { from: None, to: Some(41) }, at: None });
    assert_eq!(g.of(&e, &s, &key(0)).next().unwrap().ran, Ran { from: None, to: Some(41) });
    // Past the cap: e's spans one wall, over every path; f's kept.
    // (f's span one of them.)
    for n in 1..GONE_MAX - 1 {
        g.add(&e, &u, &key(n), t(50, 60));
    }
    assert_eq!(g.spans, GONE_MAX);
    assert!(g.walls.is_empty());
    g.add(&e, &s, &key(GONE_MAX), t(70, 80));
    assert_eq!((g.spans, g.walls.len()), (1, 1), "only f's span left apart");
    let wall: Vec<Ran> = g.of(&e, &s, &key(GONE_MAX + 5)).map(|t| t.ran).collect();
    assert_eq!(wall, [Ran { from: None, to: Some(80) }], "every path on e, the viewer's own sessions' too");
    assert_eq!(g.of(&f, &s, &key(0)).count(), 1);
    // Another change on e: into its wall.
    g.add(&e, &u, &key(3), t(90, 95));
    assert_eq!((g.spans, g.walls[&e].ran.to), (1, Some(95)));
}

/// Two of a session's changes merged into one span keep the time of the
/// one that ended later (the first's on a tie; whichever has one).
#[test]
fn a_merged_span_keeps_the_later_changes_time() {
    let t = |to: i64, at: Option<&str>| Theirs { ran: Ran { from: Some(to - 1), to: Some(to) }, at: at.map(Arc::from) };
    let at = |x: &Theirs| x.at.as_deref().map(str::to_string);
    assert_eq!(at(&t(10, Some("10")).merge(&t(20, Some("20")))), Some("20".into()), "the other ended later");
    assert_eq!(at(&t(20, Some("20")).merge(&t(10, Some("10")))), Some("20".into()), "this one did");
    assert_eq!(at(&t(20, Some("a")).merge(&t(20, Some("b")))), Some("a".into()), "a tie: this one's");
    assert_eq!(at(&t(20, None).merge(&t(10, Some("10")))), Some("10".into()), "the only time");
    let open = Theirs { ran: Ran { from: Some(1), to: None }, at: Some(Arc::from("o")) };
    assert_eq!(at(&open.merge(&t(10, Some("10")))), Some("o".into()), "an end unknown: this one's");
}

// ── P1c: Changes' entries, live changes, a projection's region ────────

/// Every call on a path, once, in the order the desk saw them: its tool,
/// time, outcome, where it was heard, what it carried (§7.6).
#[test]
fn changes_list_every_call_on_the_path_once_in_order() {
    let ops = json!({"edits": [{"path": "/w/a", "op": "append", "text": "A"}]});
    let history = [
        calls(1, json!([call("w1", "write", write("/w/a", "one\n"))])),
        results(2, json!([ok("w1", "ok")])),
        calls(3, json!([call("r1", "read", read("/w/a"))])),
        results(4, json!([ok("r1", "1\tone\n")])),
        calls(5, json!([call("e1", "edit", edit("/w/a", "one", "two"))])),
        results(6, json!([ok("e1", "ok")])),
        calls(7, json!([call("m1", "multi_edit", ops)])),
        results(8, json!([ok("m1", "Tool execution failed: could not finalize")])),
        calls(9, json!([call("b1", "bash", json!({"command": "sed -i 's/a/b/' /w/a"}))])),
        results(10, json!([ok("b1", "")])),
        calls(11, json!([call("d1", "edit", edit("/w/a", "x", "y"))])),
        results(12, json!([ok("d1", "Tool call denied: by the user")])),
        calls(13, json!([call("c1", "write", write("/w/a", "z\n"))])),
        results(14, json!([ok("c1", "Canceled by user")])),
    ];
    let (mut wire, l) = wired(&history);
    let view = wire.view(&l, "/w/a");
    let got: Vec<(&str, &str, Outcome, Option<String>)> =
        view.entries.iter().map(|e| (&*e.call, e.tool, e.outcome.clone(), e.at.as_deref().and_then(clock))).collect();
    let t = |m: u32| Some(format!("14:{m:02}"));
    assert_eq!(
        got,
        vec![
            ("w1", "write", Outcome::Done, t(2)),
            ("r1", "read", Outcome::Done, t(4)),
            ("e1", "edit", Outcome::Done, t(6)),
            ("m1", "multi_edit", Outcome::Failed("could not finalize".into()), t(8)),
            ("b1", "bash", Outcome::Done, t(10)),
            ("d1", "edit", Outcome::NotRun, t(12)),
            ("c1", "write", Outcome::Unsure, t(14)),
        ]
    );
    let by = |id: &str| view.entries.iter().find(|e| &*e.call == id).unwrap();
    assert_eq!(by("b1").verb, "sed -i");
    assert!(matches!(by("r1").read, Some(ReadView::Lines(_))));
    assert!(view.entries.iter().all(|e| !e.live && e.order.is_none()));
    // What each carried is the ledger's: the edit's strings, the write's
    // content, the ops, the command.
    for id in ["w1", "e1", "m1", "b1"] {
        let Held::Kept(src) = by(id).input else { panic!("{id}: {:?}", by(id).input) };
        assert!(wire.store.contains(src));
    }
    let Held::Kept(cmd) = by("b1").input else { panic!() };
    assert_eq!(wire.store.get(cmd).unwrap().concat(), "sed -i 's/a/b/' /w/a");
}

/// Live, then its history: one entry, heard live until the history's
/// result replaces the live one's; nothing new held.
#[test]
fn a_calls_entry_is_one_whether_heard_live_or_read_from_history() {
    let l = lineage("s1", 0);
    let mut wire = Wire::default();
    live(&mut wire, &l, json!({"kind": "llm", "llm": "response_start"}));
    live(&mut wire, &l, json!({"kind": "llm", "llm": "tool_use", "tool_name": "write", "tool_id": "w1", "input": write("/w/a", "x\n")}));
    let view = wire.view(&l, "/w/a");
    assert_eq!(view.entries.iter().map(|e| (&*e.call, e.outcome.clone())).collect::<Vec<_>>(), vec![("w1", Outcome::Running)]);
    live(&mut wire, &l, json!({"kind": "llm", "llm": "tool_result", "tool_id": "w1", "result": "ok"}));
    let view = wire.view(&l, "/w/a");
    assert_eq!((view.entries.len(), view.entries[0].live, view.entries[0].outcome.clone()), (1, true, Outcome::Done));
    let used = wire.store.used();
    wire.history(&l, CWD, &[calls(1, json!([call("w1", "write", write("/w/a", "x\n"))])), results(2, json!([ok("w1", "ok")]))]);
    let view = wire.view(&l, "/w/a");
    assert_eq!((view.entries.len(), view.entries[0].live), (1, false));
    assert_eq!(wire.store.used(), used, "one copy");
}

/// A write's entry names the version it followed while that is the latest
/// and whole (a write, a projection, a complete read), never one an
/// unseen change made stale.
#[test]
fn a_writes_entry_names_the_version_it_followed() {
    let history = [
        calls(1, json!([call("w1", "write", write("/w/a", "one\ntwo\n"))])),
        results(2, json!([ok("w1", "ok")])),
        calls(3, json!([call("e1", "edit", edit("/w/a", "one", "1"))])),
        results(4, json!([ok("e1", "ok")])),
        calls(5, json!([call("w2", "write", write("/w/a", "1\n2\n"))])),
        results(6, json!([ok("w2", "ok")])),
        calls(7, json!([call("r1", "read", read("/w/a"))])),
        results(8, json!([ok("r1", "1\t1\n2\t2\n")])),
        calls(9, json!([call("w3", "write", write("/w/a", "x\n"))])),
        results(10, json!([ok("w3", "ok")])),
        calls(11, json!([call("b1", "bash", json!({"command": "echo y > /w/a"}))])),
        results(12, json!([ok("b1", "")])),
        calls(13, json!([call("w4", "write", write("/w/a", "z\n"))])),
        results(14, json!([ok("w4", "ok")])),
    ];
    let (mut wire, l) = wired(&history);
    let view = wire.view(&l, "/w/a");
    let by = |id: &str| view.entries.iter().find(|e| &*e.call == id).unwrap().prev;
    let source = |k: usize| match view.versions[k].content {
        Content::Kept(id) => id,
        c => panic!("{c:?}"),
    };
    assert_eq!(by("w1"), None, "nothing before it");
    // After the edit's projection: the projection's whole text.
    assert_eq!(view.versions[1].kind, Kind::EditProjection);
    assert_eq!(by("w2"), Some(Whole { source: source(1), bytes: (0, 6), numbered: false }));
    // After a complete read: its numbered lines.
    let r = &view.versions[3];
    assert_eq!(r.kind, Kind::ReadSnapshot);
    let span = &r.lines.as_ref().unwrap().spans[0];
    assert_eq!(by("w3"), Some(Whole { source: source(3), bytes: (span.bytes.start, span.bytes.end), numbered: true }));
    // After a shell's write: none (the desk didn't see what it made).
    assert_eq!(by("w4"), None);
}

/// Two touches in one step: their order note, proved by what was heard
/// or not.
#[test]
fn a_steps_order_note_says_whether_it_was_proved() {
    let (mut wire, l) = wired(&one_step());
    let view = wire.view(&l, "/w/a");
    let notes = |v: &FileView| v.entries.iter().map(|e| (e.call.to_string(), e.order)).collect::<Vec<_>>();
    let unknown = Some(Order::Unknown { changes: 2 });
    assert_eq!(notes(&view), [("w0".into(), None), ("x".into(), unknown), ("y".into(), unknown), ("r".into(), unknown)]);
    let l = lineage("s1", 0);
    let mut wire = Wire::default();
    let [w0, r0, c, r] = one_step();
    wire.history(&l, CWD, &[w0, r0]);
    heard(&mut wire, &l, &[("result", "x"), ("tool_started", "y"), ("result", "y"), ("tool_started", "r"), ("result", "r")]);
    wire.history(&l, CWD, &[c, r]);
    let proved = Some(Order::Proved);
    assert_eq!(notes(&wire.view(&l, "/w/a")), [("w0".into(), None), ("x".into(), proved), ("y".into(), proved), ("r".into(), proved)]);
}

/// A change of the path heard live and not yet answered: the agent is
/// changing it (§8.1), until its result; a read in flight isn't a change,
/// nor is a call the history holds with no result.
#[test]
fn a_change_heard_live_and_unanswered_is_under_way() {
    let l = lineage("s1", 0);
    let mut wire = Wire::default();
    live(&mut wire, &l, json!({"kind": "llm", "llm": "response_start"}));
    live(&mut wire, &l, json!({"kind": "llm", "llm": "tool_use", "tool_name": "read", "tool_id": "r1", "input": read("/w/a")}));
    assert!(!wire.view(&l, "/w/a").changing, "a read changes nothing");
    live(&mut wire, &l, json!({"kind": "llm", "llm": "tool_use", "tool_name": "edit", "tool_id": "e1", "input": edit("/w/a", "a", "b")}));
    let view = wire.view(&l, "/w/a");
    assert!(view.changing);
    assert!(view.versions.is_empty(), "content moves only after a result");
    live(&mut wire, &l, json!({"kind": "llm", "llm": "tool_result", "tool_id": "e1", "result": "ok"}));
    assert!(!wire.view(&l, "/w/a").changing);
    // A shell command naming it, the same.
    live(&mut wire, &l, json!({"kind": "llm", "llm": "tool_use", "tool_name": "bash", "tool_id": "b1", "input": {"command": "rm /w/a"}}));
    assert!(wire.view(&l, "/w/a").changing);
    // In the history with no result (an attach after the turn died): not.
    let (mut wire, l) = wired(&[calls(1, json!([call("e2", "edit", edit("/w/a", "a", "b"))]))]);
    assert!(!wire.view(&l, "/w/a").changing);
}

/// A projection knows the lines its edit changed (no diff runs for it),
/// in its own numbers; the write it replays has none.
#[test]
fn a_projection_knows_the_lines_its_edit_changed() {
    let history = [
        calls(1, json!([call("w1", "write", write("/w/a", "a\nb\nc\nd\n"))])),
        results(2, json!([ok("w1", "ok")])),
        calls(3, json!([call("e1", "edit", edit("/w/a", "b\nc\n", "B\nnew\nC\n"))])),
        results(4, json!([ok("e1", "ok")])),
    ];
    let (mut wire, l) = wired(&history);
    let view = wire.view(&l, "/w/a");
    assert_eq!(view.versions[0].edit, None);
    assert_eq!(view.versions[1].edit.clone().map(|e| e.1), Some(Hunk { old: 1..3, new: 1..4 }));
    assert_eq!(text(&wire, &view.versions[1]), "a\nB\nnew\nC\nd\n");
}

/// A shell command that touched a file is admitted as any payload (an
/// excerpt over the cap, refused for room); one that touched none holds
/// nothing.
#[test]
fn a_shell_command_is_admitted_only_when_it_touched_a_file() {
    let history = [calls(1, json!([call("b1", "bash", json!({"command": "ls -la"}))])), results(2, json!([ok("b1", "")]))];
    let (wire, _) = wired(&history);
    assert_eq!(wire.store.used(), 0);
    let long = format!("echo {} > /w/a", "x".repeat(100));
    let l = lineage("s1", 0);
    let mut wire = Wire { store: SourceStore::with_caps(1000, 500, 40), ..Wire::default() };
    wire.history(&l, CWD, &[calls(1, json!([call("b2", "bash", json!({"command": long}))])), results(2, json!([ok("b2", "")]))]);
    let e = wire.view(&l, "/w/a").entries.remove(0);
    let Held::Excerpt(id, len) = e.input else { panic!("{:?}", e.input) };
    assert_eq!((len, wire.store.get(id).unwrap().concat().len() <= 40), (long.len(), true));
}

/// What a payload's hold says of its text: its source if it holds one;
/// its whole length (an excerpt's, else what it holds). A version's whole
/// text's length.
#[test]
fn a_holds_source_and_whole_length() {
    let id = SourceId::of;
    assert_eq!([Held::Kept(id(1)).id(), Held::Excerpt(id(2), 9).id()], [Some(id(1)), Some(id(2))]);
    assert_eq!([Held::None.id(), Held::Refused(Refused::NoRoom, 9).id()], [None, None]);
    assert_eq!(Held::Excerpt(id(2), 99).whole_len(5), 99);
    assert_eq!([Held::Kept(id(1)).whole_len(5), Held::None.whole_len(5), Held::Refused(Refused::OverMax, 9).whole_len(5)], [5, 5, 5]);
    assert_eq!(Whole { source: id(1), bytes: (3, 10), numbered: true }.len(), 7);
}

// ── Shady round 1 (#180) ─────────────────────────────────────────────

/// Shady R180-02: an edit's projection is its input's. History correcting
/// the edit (the same call, another input: a hook rewrote it) projects it
/// anew on the same base, never the projection its live input made; that
/// one is let go.
#[test]
fn an_edit_corrected_by_history_is_projected_from_its_new_input() {
    let (mut wire, l) = wired(&[calls(1, json!([call("w1", "write", write("/w/a", "a\n"))])), results(2, json!([ok("w1", "ok")]))]);
    live(&mut wire, &l, json!({"kind": "llm", "llm": "response_start"}));
    live(&mut wire, &l, json!({"kind": "llm", "llm": "tool_use", "tool_name": "edit", "tool_id": "e1", "input": edit("/w/a", "a", "b")}));
    live(&mut wire, &l, json!({"kind": "llm", "llm": "tool_result", "tool_id": "e1", "result": "ok"}));
    let view = wire.view(&l, "/w/a");
    assert_eq!(text(&wire, view.newest().unwrap()), "b\n", "drawn: its projection made");
    wire.history(&l, CWD, &[calls(3, json!([call("e1", "edit", edit("/w/a", "a", "c"))])), results(4, json!([ok("e1", "ok")]))]);
    let view = wire.view(&l, "/w/a");
    let p = view.newest().unwrap();
    assert_eq!((p.kind, text(&wire, p)), (Kind::EditProjection, "c\n".to_string()));
    assert_eq!(p.edit.clone().map(|e| e.1), Some(crate::diff::Hunk { old: 0..1, new: 0..1 }));
    audit(&wire.store);
    assert_eq!(wire.store.used(), "a\n".len() + "ac".len() + "c\n".len(), "the live input's projection let go");
    // Asked again: the same one.
    assert_eq!(wire.view(&l, "/w/a"), view);
}

/// Shady R180-03 (§3.5 3, 5): a read after a write is the newest version,
/// so the edit after it isn't replayed on the write (the read may disprove
/// it): the read stays, edited (stale), and there's no projection. A
/// differing read, a partial one and one confirmed by a stub alike; a
/// write after them seeds again.
#[test]
fn a_read_after_a_write_ends_the_writes_replay() {
    let (a, b) = synaps_client::transcript::reads::UNCHANGED;
    let reads = [
        ("differing", json!({"path": "/w/a"}), lines(&["new", "x"], 0)),
        ("partial", json!({"path": "/w/a", "limit": 1}), lines(&["old"], 1)),
        ("confirmed", json!({"path": "/w/a"}), format!("{a}r0{b}")),
    ];
    for (name, input, result) in reads {
        let (mut wire, l) = wired(&[
            calls(1, json!([call("r0", "read", read("/w/a"))])),
            results(2, json!([ok("r0", &lines(&["old", "x"], 0))])),
            calls(3, json!([call("w1", "write", write("/w/a", "old\nx\n"))])),
            results(4, json!([ok("w1", "ok")])),
            calls(5, json!([call("r1", "read", input)])),
            results(6, json!([ok("r1", &result)])),
            calls(7, json!([call("e1", "edit", edit("/w/a", "x", "y"))])),
            results(8, json!([ok("e1", "ok")])),
        ]);
        let view = wire.view(&l, "/w/a");
        assert!(view.versions.iter().all(|v| v.kind != Kind::EditProjection), "{name}: {view:?}");
        let newest = view.versions.last().unwrap();
        assert_eq!((newest.kind, newest.chain[0].as_ref()), (Kind::ReadSnapshot, if name == "confirmed" { "r0" } else { "r1" }), "{name}");
        assert_eq!(stale_of(newest).map(|s| s.ends_with("edited at 14:08")), Some(true), "{name}: {:?}", stale_of(newest));
        // A write after them seeds again.
        wire.history(
            &l,
            CWD,
            &[
                calls(9, json!([call("w2", "write", write("/w/a", "z\n"))])),
                results(10, json!([ok("w2", "ok")])),
                calls(11, json!([call("e2", "edit", edit("/w/a", "z", "q"))])),
                results(12, json!([ok("e2", "ok")])),
            ],
        );
        let view = wire.view(&l, "/w/a");
        let p = view.newest().unwrap();
        assert_eq!((p.kind, &p.status, text(&wire, p)), (Kind::EditProjection, &Status::Latest, "q\n".to_string()), "{name}");
    }
}

/// Round 1's mutants: a call let go of lets go of the projections made
/// from its sources only: another path's stays the same one.
#[test]
fn letting_a_call_go_keeps_the_projections_not_made_from_it() {
    let (mut wire, l) = wired(&[
        calls(1, json!([call("w1", "write", write("/w/a", "a\n"))])),
        results(2, json!([ok("w1", "ok")])),
        calls(3, json!([call("e1", "edit", edit("/w/a", "a", "b"))])),
        results(4, json!([ok("e1", "ok")])),
    ]);
    let before = wire.view(&l, "/w/a");
    assert_eq!(before.newest().map(|v| v.kind), Some(Kind::EditProjection));
    live(&mut wire, &l, json!({"kind": "llm", "llm": "response_start"}));
    live(&mut wire, &l, json!({"kind": "llm", "llm": "tool_use", "tool_name": "write", "tool_id": "w2", "input": write("/w/b", "one")}));
    // History's copy of w2, another input: the live one's let go.
    wire.history(&l, CWD, &[calls(5, json!([call("w2", "write", write("/w/b", "two"))])), results(6, json!([ok("w2", "ok")]))]);
    assert_eq!(wire.view(&l, "/w/a"), before, "a's projection the same one");
    audit(&wire.store);
}

// ── Shady round 2 (#180) ─────────────────────────────────────────────

/// Shady R180-01b: a path matched in place ([`PathKey::is`]) is its key
/// exactly: every spelling here against every key here, the same as
/// normalizing it and comparing.
#[test]
fn a_path_matched_in_place_is_its_key() {
    let spelled = [
        ("/w", "a"),
        ("/w", "a/b"),
        ("/w", "a//b/"),
        ("/w", "./a/./b"),
        ("/w/a", "b"),
        ("/w", "/w/a/b"),
        ("/w", "a/../b"),
        ("/w", ""),
        ("/w/", "."),
        ("/", "w"),
        ("/w", "/"),
        ("/w", "ab"),
        ("/w", "a/bc"),
        ("/w", r"a\b"),
        ("/w", "~"),
        ("/w", "~/a"),
        ("/w", "~bob/a"),
        ("/w", "~bob"),
        ("", "/w/a"),
        ("", "a"),
        ("relative", "a"),
        ("/w", "?a"),
        ("", "?a"),
        (r"C:\w", "a"),
        (r"C:\w", r"a\b"),
        (r"C:\w", "a/b"),
        (r"C:\w", r"a\\.\b\"),
        (r"C:\", r"w\a"),
        (r"C:\w", r"C:\w\a"),
        (r"C:\w", r"D:\w\a"),
        (r"c:\w", "a"),
        (r"\\srv\share", "a"),
        (r"C:\w", r"\\srv\share\a"),
        (r"C:\w", "//srv/share/a"),
        (r"C:\w", r"D:a"),
        (r"C:\w", r"\a"),
        (r"C:\w", r"\\?\C:\w\a"),
        (r"\\?\C:\w", "a"),
        ("C:w", "a"),
    ];
    for (cwd, raw) in spelled {
        let k = PathKey::new(cwd, raw);
        for (kc, kr) in spelled {
            let other = PathKey::new(kc, kr);
            assert_eq!(other.is(cwd, raw), other == k, "{raw:?} in {cwd:?} against {}", other.as_str());
        }
    }
}

// ── messages' texts kept for tabs (a plain-text row's Open in viewer) ──

/// A message's text kept for its tab: its row's own string, shared (no
/// copy), charged to the ledger; its key's again: the same, nothing more;
/// a `message text` version, never a file's.
#[test]
fn a_message_text_is_kept_once_shared_and_charged() {
    let (mut wire, l) = wired(&[]);
    let text: Arc<str> = Arc::from("one\ntwo\n");
    let key = TextKey::of(None, 7, &text);
    assert_eq!((key.row, key.len), (7, 8));
    assert_eq!(key, TextKey::of(None, 7, "one\ntwo\n"), "its text's, not its string's");
    assert_ne!(key, TextKey::of(None, 7, "one\ntwO\n"), "another text");
    assert_ne!(key, TextKey::of(None, 8, "one\ntwo\n"), "another row");
    // A worker's view's row of the same id and text: its own (R192-02).
    let theirs = TextKey::of(Some(3), 7, "one\ntwo\n");
    assert_ne!(key, theirs, "a worker's row");
    assert_ne!(theirs, TextKey::of(Some(4), 7, "one\ntwo\n"), "another view's");
    // Another payload admitted, not yet held: its reservation stays its own.
    assert_eq!(wire.store.admit(10, Prov::ReadResult), Admission::Keep);
    let before = wire.store.used();
    assert!(wire.keep_text(&l, key, text.clone(), Some("2026-12-12T14:00:00Z".into())));
    assert_eq!(wire.store.used(), before + 8);
    let v = wire.text_version(&l, &key).expect("kept");
    assert_eq!((v.kind, v.completeness, v.status.clone(), v.len), (Kind::Message, Completeness::Complete, Status::Latest, 8));
    let Content::Kept(id) = v.content else { panic!("{:?}", v.content) };
    assert!(Arc::ptr_eq(&wire.store.get(id).unwrap()[0], &text), "shared, not copied");
    assert_eq!(caption_of(&v), "message text · 14:00", "its message's time");
    assert_eq!(crate::opener::wire(&v), Err(crate::opener::Refused::NotTheFile), "no file to open outside");
    // Again: nothing more held, the same source.
    assert!(wire.keep_text(&l, key, text.clone(), None));
    assert_eq!(wire.store.used(), before + 8);
    assert_eq!(wire.text_version(&l, &key).map(|v| v.content), Some(Content::Kept(id)));
    // The worker's row of that id, that text: kept apart, a version of its
    // own; the session's as it was.
    assert!(wire.keep_text(&l, theirs, text.clone(), None));
    let w = wire.text_version(&l, &theirs).expect("kept");
    assert!(matches!(w.content, Content::Kept(other) if other != id), "{:?}", w.content);
    assert_ne!(w.chain, v.chain);
    assert_eq!(wire.text_version(&l, &key).map(|v| v.content), Some(Content::Kept(id)));
    // Another lineage's index: none.
    assert!(!wire.keep_text(&lineage("s2", 0), key, text, None));
    assert_eq!(wire.text_version(&lineage("s2", 0), &key), None);
}

/// Over [`FILE_PAYLOAD_MAX`] (a cap on what's copied): whole, shared, all
/// of it charged; no room beside what's on screen: not kept, said, and
/// asked again next time.
#[test]
fn a_message_text_is_kept_whole_whatever_its_length_and_one_with_no_room_is_said() {
    let l = lineage("s1", 0);
    let mut wire = Wire { store: SourceStore::with_caps(100, 50, 20), ..Wire::default() };
    wire.history(&l, CWD, &[]);
    let long: Arc<str> = Arc::from("0123456789\n0123456789\n0123456789\n");
    let key = TextKey::of(None, 1, &long);
    assert!(wire.keep_text(&l, key, long.clone(), None));
    let v = wire.text_version(&l, &key).unwrap();
    assert_eq!((v.completeness, v.len, text(&wire, &v)), (Completeness::Complete, 33, long.to_string()), "all of it");
    let Content::Kept(id) = v.content else { panic!("{:?}", v.content) };
    assert!(Arc::ptr_eq(&wire.store.get(id).unwrap()[0], &long), "shared");
    assert_eq!(wire.store.used(), 33, "charged whole");
    // Let go of by the ledger (room made for another): gone; kept again
    // once opened again.
    assert!(wire.store.admit_shared(90));
    assert_eq!(wire.text_version(&l, &key).map(|v| v.content), Some(Content::Gone));
    wire.store.settle();
    assert!(wire.keep_text(&l, key, long.clone(), None));
    assert!(matches!(wire.text_version(&l, &key).map(|v| v.content), Some(Content::Kept(_))));
    // No room beside what's on screen: not kept, said; asked again (and
    // kept) once there's room.
    let mut wire = Wire { store: SourceStore::with_caps(100, 50, 20), ..Wire::default() };
    wire.history(&l, CWD, &[]);
    let big = wire.store.hold(vec![Arc::from("x".repeat(90))], &l);
    assert!(wire.store.open(big, true));
    let other: Arc<str> = Arc::from("a".repeat(15));
    let k2 = TextKey::of(None, 2, &other);
    assert!(wire.keep_text(&l, k2, other.clone(), None));
    assert_eq!(wire.text_version(&l, &k2).map(|v| v.content), Some(Content::NotKept(Refused::NoRoom, 15)));
    wire.store.close(big, true);
    wire.store.drop_row(big);
    assert!(wire.keep_text(&l, k2, other, None));
    assert!(matches!(wire.text_version(&l, &k2).map(|v| v.content), Some(Content::Kept(_))));
}

/// At most [`TEXTS_MAX`] a lineage: the one kept longest goes, its bytes
/// with it. A history replaced in the same lineage carries them (each
/// still kept, not admitted again); another lineage doesn't.
#[test]
fn texts_kept_are_capped_and_carried_through_their_lineages_replace() {
    let (mut wire, l) = wired(&[]);
    let texts: Vec<Arc<str>> = (0..=TEXTS_MAX).map(|i| Arc::from(format!("text {i}"))).collect();
    let keys: Vec<TextKey> = texts.iter().enumerate().map(|(i, t)| TextKey::of(None, i as u64, t)).collect();
    for (k, t) in keys.iter().zip(&texts) {
        assert!(wire.keep_text(&l, *k, t.clone(), None));
    }
    assert_eq!(wire.text_version(&l, &keys[0]), None, "the oldest went");
    let held: usize = texts[1..].iter().map(|t| t.len()).sum();
    assert_eq!(wire.store.used(), held, "its bytes too");
    for k in &keys[1..] {
        assert!(matches!(wire.text_version(&l, k).map(|v| v.content), Some(Content::Kept(_))));
    }
    // Its history replaced, the same lineage: carried, nothing admitted.
    wire.replace(&l, CWD, &mut [], None);
    assert_eq!(wire.store.used(), held);
    let Some(Content::Kept(id)) = wire.text_version(&l, &keys[1]).map(|v| v.content) else { panic!("carried") };
    assert!(wire.store.contains(id));
    // Another lineage: none of them.
    let next = lineage("s1", 1);
    wire.replace(&next, CWD, &mut [], None);
    assert_eq!(wire.text_version(&next, &keys[1]), None);
}

/// Retained output's index (O1b-1) lives as its lineage does: an attach
/// sets the daemon life first and folds it proven by the reader's proof; a
/// same-lineage attach carries it; an append takes its proof at the length
/// the index folded; another lineage (by a replace's reopen, by a fold's
/// new index) and a session closed each close it.
#[test]
fn the_retained_index_lives_and_ends_with_its_lineage() {
    use synaps_client::history::{Hashed, messages_hash};
    let history = vec![json!({"role": "user", "content": "hi"}), json!({"role": "assistant", "content": "yo"})];
    let l = lineage("s1", 1);
    let mut wire = Wire::default();
    let mut a = attached(&history, &[]);
    a.daemon.pid = 7;
    a.hashed = Some(Hashed::of(&history));
    wire.attach(&l, &mut a.clone());
    assert_eq!(wire.retained.life(), life_of(&a.daemon));
    let ix = wire.retained.index(1).expect("its index");
    assert_eq!((ix.folded(), ix.digest()), (2, Some(messages_hash(&history))));
    // Another daemon life, the same lineage: the life first, the index carried.
    let mut b = a.clone();
    b.daemon.pid = 8;
    assert_ne!(life_of(&b.daemon), life_of(&a.daemon));
    wire.attach(&l, &mut b);
    assert_eq!(wire.retained.life(), life_of(&b.daemon));
    assert_eq!(wire.retained.index(1).unwrap().digest(), Some(messages_hash(&history)));
    // An append, its proof fed onto what the index folded.
    let more = vec![json!({"role": "user", "content": "more"})];
    let mut all = history.clone();
    all.extend(more.iter().cloned());
    let mut proof = Hashed::of(&all).proof();
    (proof.onto, proof.prefixes) = (messages_hash(&history), None);
    wire.fold(&l, CWD, &mut more.clone(), Some(&proof));
    let ix = wire.retained.index(1).unwrap();
    assert_eq!((ix.folded(), ix.digest()), (3, Some(messages_hash(&all))));
    // Another lineage by a replace (its reopen): the old index closed.
    let two = lineage("s1", 2);
    wire.replace(&two, CWD, &mut all.clone(), Some(&Hashed::of(&all).proof()));
    assert!(wire.retained.index(1).is_none());
    assert_eq!(wire.retained.index(2).unwrap().digest(), Some(messages_hash(&all)));
    // Another lineage by a fold (its new index): closed too.
    let three = lineage("s1", 3);
    wire.fold(&three, CWD, &mut [], None);
    assert!(wire.retained.index(2).is_none());
    assert!(wire.retained.index(3).is_some());
    // Its session closed: its index with it.
    wire.closed(&three.endpoint, &three.session);
    assert!(wire.retained.index(3).is_none());
}

/// §7's class order: the class comes first, then, within each class,
/// retained outputs before files, oldest first.
#[test]
fn outputs_go_first_within_a_class_and_classes_first() {
    let mut store = SourceStore::default();
    let (shown, cached) = (lineage("shown", 1), lineage("cached", 2));
    store.set_shown(&shown.endpoint, &shown.session, true);
    let text = |n: usize| -> Arc<str> { "x".repeat(n).into() };
    let file = |store: &mut SourceStore, owner: &Lineage| {
        assert!(store.admit_shared(10));
        store.hold(vec![text(10)], owner)
    };
    let output = |store: &mut SourceStore, owner: &Lineage| {
        assert!(store.admit_output(20));
        store.hold_output(text(10), 20, owner)
    };
    // Oldest first: a shown session's file, its output; a cached session's
    // file; then two orphans not in a tab, the file older than the output.
    let f3 = file(&mut store, &shown);
    let o3 = output(&mut store, &shown);
    let f2 = file(&mut store, &cached);
    let f0 = file(&mut store, &cached);
    let o0 = output(&mut store, &cached);
    for id in [f0, o0] {
        store.open(id, false);
        store.close(id, false);
        store.drop_row(id);
    }
    let mut order = Vec::new();
    while let Some(id) = store.victim(|_| true) {
        store.evict(id);
        order.push(id);
    }
    assert_eq!(order, [o0, f0, f2, o3, f3]);
    assert_eq!((store.used(), store.outputs()), (0, 0));
}

/// An output's admission evicts only outputs, oldest first, and only ones
/// nothing holds; when they can't make room in both `OUTPUT_BYTES` and
/// the whole ledger it's refused and evicts nothing. Pinned, orphaned and
/// borrowed outputs stay charged under the one sub-budget.
#[test]
fn an_output_evicts_only_outputs_and_a_refusal_evicts_nothing() {
    use synaps_client::retained::{ENTRY_COST, OUTPUT_BYTES};
    const MIB: usize = 1 << 20;
    let owner = lineage("s1", 1);
    let mut store = SourceStore::default();
    assert!(store.admit_shared(4 * MIB));
    let file = store.hold(vec!["f".repeat(4 * MIB).into()], &owner);
    let kept = MIB - ENTRY_COST;
    let text: Arc<str> = "o".repeat(kept).into();
    let outs: Vec<SourceId> = (0..8)
        .map(|_| {
            assert!(store.admit_output(MIB));
            store.hold_output(text.clone(), MIB, &owner)
        })
        .collect();
    assert_eq!(store.outputs(), OUTPUT_BYTES);
    // Full: the next evicts the oldest output, never the file.
    assert!(store.admit_output(MIB));
    let newer = store.hold_output(text.clone(), MIB, &owner);
    assert!(!store.contains(outs[0]) && store.contains(file));
    assert_eq!(store.outputs(), OUTPUT_BYTES);
    // Pinned (on screen), borrowed (a job), orphaned (its row gone, open
    // in a background tab): each still charged under the sub-budget.
    store.open(outs[1], true);
    store.borrow(outs[2]);
    store.open(outs[3], false);
    store.drop_row(outs[3]);
    assert_eq!(store.outputs(), OUTPUT_BYTES);
    for &id in outs[4..].iter().chain([&newer]) {
        store.open(id, true);
    }
    // The orphan in a background tab is evictable, as a file's is.
    assert!(store.admit_output(MIB));
    let last = store.hold_output(text.clone(), MIB, &owner);
    assert!(!store.contains(outs[3]));
    store.open(last, true);
    // None evictable now: refused.
    let before = (store.used(), store.outputs());
    assert!(!store.admit_output(MIB), "nothing evictable");
    assert_eq!((store.used(), store.outputs()), before, "a refusal evicts nothing");
    assert!(store.contains(file));
    // The whole ledger binds too: room among outputs, none in the whole.
    let mut small = SourceStore::with_caps(4 * MIB + MIB / 2, 4 * MIB, 8 * MIB);
    assert!(small.admit_shared(4 * MIB));
    let f = small.hold(vec!["f".repeat(4 * MIB).into()], &owner);
    assert!(small.admit_output(MIB / 4));
    let o = small.hold_output("o".repeat(MIB / 4 - ENTRY_COST).into(), MIB / 4, &owner);
    assert!(!small.admit_output(MIB), "the evictable outputs can't make the whole's room");
    assert!(small.contains(o) && small.contains(f));
}

// ── retained output through Wire (O1b-2, WIP) ─────────────────────────

fn bash_call(id: &str) -> Value {
    json!({"role": "assistant", "content": [{"type": "tool_use", "id": id, "name": "bash", "input": {"command": "x"}}]})
}

fn bash_result(id: &str, text: &str) -> Value {
    json!({"role": "user", "content": [{"type": "tool_result", "tool_use_id": id, "content": text}]})
}

/// A result past a row's preview.
fn long(n: usize) -> String {
    format!("output line {n}\n").repeat(600)
}

/// `n` calls and their long results.
fn calls_history(ids: std::ops::Range<usize>) -> Vec<Value> {
    ids.flat_map(|i| [bash_call(&format!("c{i}")), bash_result(&format!("c{i}"), &long(i))]).collect()
}

/// An attach of `history`, its replay `replay` (each event's `seq` from
/// 100), proven by the reader's proof.
fn attach_proven(wire: &mut Wire, l: &Lineage, history: &[Value], replay: &[Value]) {
    let mut a = attached(history, replay);
    a.hashed = Some(synaps_client::history::Hashed::of(history));
    wire.attach(l, &mut a);
}

/// T1, T5: an attach's history results are captured once; the same
/// history again (a reconnect, a resync) admits, copies and evicts
/// nothing and leaves the index, its outputs and the ledger as they were.
#[test]
fn a_consumed_history_changes_nothing_through_wire() {
    use synaps_client::retained::ENTRY_COST;
    let l = lineage("s1", 1);
    let mut wire = Wire::default();
    let h = calls_history(0..4);
    attach_proven(&mut wire, &l, &h, &[]);
    assert_eq!(wire.churn, Churn { admitted: 4, refused: 0, evicted: 0 });
    let o = wire.output(&l, "c2").expect("retained").clone();
    assert_eq!((o.form, o.received, o.kept), (Form::History, long(2).len(), long(2).len()));
    assert_eq!(wire.store.outputs(), (0..4).map(|i| long(i).len() + ENTRY_COST).sum::<usize>());
    let (index, outputs, used) = (wire.retained.index(1).cloned(), wire.outputs.clone(), wire.store.used());
    for _ in 0..3 {
        attach_proven(&mut wire, &l, &h, &[]);
        wire.replace(&l, CWD, &mut h.clone(), Some(&synaps_client::history::Hashed::of(&h).proof()));
    }
    assert_eq!(wire.churn, Churn { admitted: 4, refused: 0, evicted: 0 }, "nothing admitted, copied or evicted");
    assert_eq!((wire.retained.index(1).cloned(), wire.outputs.clone(), wire.store.used()), (index, outputs, used));
}

/// T3: a live final retained, then its History: seen, never admitted.
/// T4: a History retained, then its call's Live final from the ring's
/// replay: one atomic upgrade, the Live admitted while the History is
/// still held and charged, which goes once nothing holds it.
#[test]
fn live_and_history_take_turns_once_each() {
    let l = lineage("s1", 1);
    let mut wire = Wire::default();
    attach_proven(&mut wire, &l, &[], &[]);
    let live = json!({"kind": "llm", "llm": "tool_result", "tool_id": "c0", "result": long(0)});
    wire.event(&l, CWD, &ev(live), &at(1), Some(7));
    assert_eq!(wire.output(&l, "c0").map(|o| o.form), Some(Form::Live));
    let h = calls_history(0..1);
    wire.history(&l, CWD, &h);
    assert_eq!(wire.output(&l, "c0").map(|o| o.form), Some(Form::Live), "T3: History never replaces Live");
    assert_eq!(wire.churn.admitted, 1);

    // T4, by a new lineage's attach: History first, then the ring's Live.
    let two = lineage("s1", 2);
    let replay = [json!({"kind": "llm", "llm": "tool_result", "tool_id": "c5", "result": long(50)})];
    let h = calls_history(5..6);
    attach_proven(&mut wire, &two, &h, &[]);
    let history = wire.output(&two, "c5").expect("its History").source;
    wire.store.open(history, false);
    let before = wire.store.outputs();
    attach_proven(&mut wire, &two, &h, &replay);
    let up = wire.output(&two, "c5").expect("upgraded").clone();
    assert_eq!(up.form, Form::Live);
    assert_ne!(up.source, history, "a new version, never the old token");
    assert!(wire.store.contains(history), "the History, held by its tab, stays charged");
    assert_eq!(wire.store.outputs(), before + long(50).len() + synaps_client::retained::ENTRY_COST);
}

/// T11: a rebasing replace admits nothing, not even a new call's first
/// arrival; a read is never retained.
#[test]
fn a_rebase_admits_nothing_and_a_read_is_never_retained() {
    let l = lineage("s1", 1);
    let mut wire = Wire::default();
    let h = calls_history(0..2);
    attach_proven(&mut wire, &l, &h, &[]);
    let mut rewritten = calls_history(10..12);
    rewritten.insert(0, json!({"role": "user", "content": "another start"}));
    let churn = wire.churn;
    wire.replace(&l, CWD, &mut rewritten.clone(), Some(&synaps_client::history::Hashed::of(&rewritten).proof()));
    assert_eq!(wire.churn, churn, "a rebase admits nothing");
    assert!(wire.output(&l, "c10").is_none());
    // A long read result: its Open is the file's.
    let reads = [calls(1, json!([call("r1", "read", read("/w/b"))])), results(2, json!([ok("r1", &long(1))]))];
    let mut more = rewritten.clone();
    more.extend(reads.iter().cloned());
    wire.history(&l, CWD, &more[rewritten.len()..]);
    assert!(wire.output(&l, "r1").is_none());
}

/// T6: a cancelled call's Live is the phrase alone, short enough for its
/// row: seen, never blocking its History, which is retained as the
/// model's copy. T7: a late job lands only on the version it was given.
#[test]
fn a_cancelled_calls_history_is_retained_and_late_jobs_land_on_nothing() {
    let l = lineage("s1", 1);
    let mut wire = Wire::default();
    attach_proven(&mut wire, &l, &[], &[]);
    wire.event(
        &l,
        CWD,
        &ev(json!({"kind": "llm", "llm": "tool_result", "tool_id": "c0", "result": "Cancelled by the user."})),
        &at(1),
        Some(3),
    );
    assert!(wire.output(&l, "c0").is_none(), "the phrase: its row holds it");
    let partial = format!("{}\n\n[Cancelled by the user before the tool finished; the output above is partial.]", long(0));
    let h = [bash_call("c0"), bash_result("c0", &partial)];
    wire.history(&l, CWD, &h);
    let o = wire.output(&l, "c0").expect("its History").clone();
    assert_eq!(o.form, Form::History);
    assert!(wire.lands(&l, "c0", o.source));
    // Evicted (a full sub-budget of newer outputs): the old version lands
    // on nothing, and nothing brings it back (T5).
    let big = "x".repeat(synaps_client::retained::OUTPUT_PAYLOAD_MAX - synaps_client::retained::ENTRY_COST);
    for i in 1..=8 {
        let id = format!("n{i}");
        wire.event(&l, CWD, &ev(json!({"kind": "llm", "llm": "tool_result", "tool_id": id, "result": big})), &at(2), Some(10 + i));
    }
    assert!(!wire.lands(&l, "c0", o.source));
    let churn = wire.churn;
    wire.history(&l, CWD, &h);
    assert_eq!(wire.churn, churn, "an evicted output is never retried");
    // A closed lineage's versions land on nothing.
    let n1 = wire.output(&l, "n8").expect("kept").source;
    wire.closed(&l.endpoint, &l.session);
    assert!(!wire.lands(&l, "n8", n1));
}

/// §7's measurement (Shady's gate): four sessions, 64 outputs each at the
/// live ceiling (262,144 B and its 55-byte marker), beside a 24 MiB file
/// set; every session's history replaced five times with eight outputs
/// pinned in tabs. Bytes stay inside the ledger and its sub-budget, and
/// after the first pass the churn counters don't move: a resync of
/// history this desk has consumed admits, copies and evicts nothing.
#[test]
fn four_sessions_at_the_ceiling_churn_nothing_after_the_first_pass() {
    use synaps_client::history::Hashed;
    use synaps_client::retained::OUTPUT_BYTES;
    let ceiling = format!("{}\n\n[preview truncated — 262144 of 300000 bytes shown]", "y".repeat(262_144));
    let mut wire = Wire::default();
    // The file set: 24 MiB of row payloads of a fifth session.
    let files = lineage("files", 99);
    for _ in 0..24 {
        assert!(wire.store.admit_shared(1 << 20));
        wire.store.hold(vec!["f".repeat(1 << 20).into()], &files);
    }
    let sessions: Vec<(Lineage, Vec<Value>)> = (0..4u64)
        .map(|s| {
            let h: Vec<Value> = (0..64)
                .flat_map(|i| {
                    let id = format!("s{s}c{i}");
                    [bash_call(&id), bash_result(&id, &format!("{i}{ceiling}"))]
                })
                .collect();
            (lineage(&format!("s{s}"), s + 1), h)
        })
        .collect();
    let a = |wire: &mut Wire, l: &Lineage, h: &[Value]| {
        let mut snap = attached(h, &[]);
        snap.hashed = Some(Hashed::of(h));
        wire.attach(l, &mut snap);
    };
    for (l, h) in &sessions {
        a(&mut wire, l, h);
    }
    let (first, work) = (wire.churn, wire.capture_work);
    eprintln!(
        "MEASURE first pass: {first:?}, {work:?}, outputs {} B of {OUTPUT_BYTES}, ledger {} B, peak {} B",
        wire.store.outputs(),
        wire.store.used(),
        wire.store.peak()
    );
    assert!(wire.store.outputs() <= OUTPUT_BYTES);
    assert!(wire.store.used() <= FILE_SOURCE_BYTES);
    assert!(first.admitted > 0);
    // Eight pinned in tabs, then five replaces of every history.
    let pinned: Vec<SourceId> = wire.outputs.values().flat_map(|e| e.values().map(|o| o.source)).take(8).collect();
    for &id in &pinned {
        wire.store.open(id, false);
    }
    for _ in 0..5 {
        for (l, h) in &sessions {
            wire.replace(l, CWD, &mut h.clone(), Some(&Hashed::of(h).proof()));
        }
    }
    eprintln!("MEASURE after 5 replaces × 4 sessions: {:?}, {:?}, peak {} B", wire.churn, wire.capture_work, wire.store.peak());
    assert_eq!(wire.churn, first, "no admission, copy or eviction after the first pass");
    // Each admission its one copy (the newest 31 of each: ids 33-63, two
    // digits before the ceiling); no scratch (strings); nothing after.
    assert_eq!(work.copied, first.admitted * (ceiling.len() as u64 + 2));
    assert_eq!((work.scratch, wire.capture_work), (0, work));
    assert!(wire.store.peak() <= FILE_SOURCE_BYTES);
    for &id in &pinned {
        assert!(wire.store.contains(id), "pinned outputs stay");
    }
}

/// What one retained output costs beside its text, measured against
/// `ENTRY_COST` (§7): its entry (twice, for a map's load; its outcome and
/// what was heard of it live in it, O1b-3b's), its ledger record (twice), its id at its
/// cap, its label at its cap (O1b-3's), and the shared text's header.
#[test]
fn entry_cost_covers_the_real_entry() {
    use synaps_client::retained::{CALL_ID_MAX, ENTRY_COST, LABEL_MAX};
    let entry = 2 * std::mem::size_of::<(Arc<str>, Output)>();
    let record = 2 * std::mem::size_of::<(SourceId, Source)>();
    let arcs = 2 * 2 * std::mem::size_of::<usize>();
    let layout = entry + record + CALL_ID_MAX + LABEL_MAX + arcs + std::mem::size_of::<Box<[Arc<str>]>>() + std::mem::size_of::<Arc<str>>();
    eprintln!("MEASURE entry: {layout} B of {ENTRY_COST} (entry {entry}, record {record}, Output {})", std::mem::size_of::<Output>());
    assert!(layout <= ENTRY_COST, "{layout}");
}

/// An output's admission evicts as many outputs as both bounds need, and
/// no more: past `OUTPUT_BYTES` (sixteen half-MiB outputs, one 1 MiB
/// more: two go), and past the whole ledger (two outputs beside a file
/// near the whole: both go).
#[test]
fn an_output_evicts_as_many_as_both_bounds_need() {
    use synaps_client::retained::OUTPUT_BYTES;
    const MIB: usize = 1 << 20;
    let owner = lineage("s1", 1);
    let mut store = SourceStore::default();
    let half: Arc<str> = "h".repeat(MIB / 2).into();
    let mut outs = Vec::new();
    for _ in 0..16 {
        let used = store.used();
        assert!(store.admit_output(MIB / 2));
        assert_eq!(store.used(), used + MIB / 2, "reserved until it's held");
        outs.push(store.hold_output(half.clone(), MIB / 2, &owner));
    }
    assert_eq!(store.outputs(), OUTPUT_BYTES);
    assert!(store.admit_output(MIB));
    store.hold_output("o".repeat(MIB).into(), MIB, &owner);
    assert_eq!(outs.iter().filter(|&&id| !store.contains(id)).count(), 2, "the two oldest");
    assert!(!store.contains(outs[0]) && !store.contains(outs[1]) && store.contains(outs[2]));
    assert_eq!(store.outputs(), OUTPUT_BYTES);
    // The whole ledger: a 4 MiB file and two outputs in 4.5 MiB.
    let mut small = SourceStore::with_caps(4 * MIB + MIB / 2, 4 * MIB, 8 * MIB);
    assert!(small.admit_shared(4 * MIB));
    let f = small.hold(vec!["f".repeat(4 * MIB).into()], &owner);
    let two: Vec<SourceId> = (0..2)
        .map(|_| {
            assert!(small.admit_output(MIB / 5));
            small.hold_output("t".repeat(MIB / 5).into(), MIB / 5, &owner)
        })
        .collect();
    assert!(small.admit_output(2 * MIB / 5));
    small.hold_output("u".repeat(2 * MIB / 5).into(), 2 * MIB / 5, &owner);
    assert!(two.iter().all(|&id| !small.contains(id)), "both went");
    assert!(small.contains(f));
    assert!(small.used() <= 4 * MIB + MIB / 2);
}

/// A live final of `n` bytes for call `id`, its envelope's `seq`.
fn live_final(wire: &mut Wire, l: &Lineage, id: &str, text: &str, seq: u64) {
    wire.event(l, CWD, &ev(json!({"kind": "llm", "llm": "tool_result", "tool_id": id, "result": text})), &at(1), Some(seq));
}

/// Eligible means longer than a row keeps: `PREVIEW_MAX` bytes exactly is
/// its row's whole. A result of text parts is text; one with an image
/// isn't.
#[test]
fn eligible_is_longer_than_a_row_and_text() {
    use synaps_client::transcript::PREVIEW_MAX;
    let l = lineage("s1", 1);
    let mut wire = Wire::default();
    attach_proven(&mut wire, &l, &[], &[]);
    live_final(&mut wire, &l, "edge", &"e".repeat(PREVIEW_MAX), 1);
    live_final(&mut wire, &l, "past", &"p".repeat(PREVIEW_MAX + 1), 2);
    assert!(wire.output(&l, "edge").is_none());
    assert!(wire.output(&l, "past").is_some());
    let parts = json!([{"type": "text", "text": long(1)}, {"type": "text", "text": long(2)}]);
    let image = json!([{"type": "text", "text": long(3)}, {"type": "image", "source": {"type": "base64", "media_type": "image/png", "data": "aGk="}}]);
    let h = [
        bash_call("parts"),
        json!({"role": "user", "content": [{"type": "tool_result", "tool_use_id": "parts", "content": parts}]}),
        bash_call("image"),
        json!({"role": "user", "content": [{"type": "tool_result", "tool_use_id": "image", "content": image}]}),
    ];
    wire.history(&l, CWD, &h);
    let o = wire.output(&l, "parts").expect("text parts are text").clone();
    assert_eq!(o.received, long(1).len() + 1 + long(2).len());
    assert!(wire.output(&l, "image").is_none(), "rich blocks aren't");
}

/// Past `OUTPUTS_MAX` in a lineage, its oldest evictable entry goes (a
/// pinned oldest stays); with none evictable, the next is refused and
/// evicts nothing.
#[test]
fn a_lineage_past_its_cap_lets_its_oldest_evictable_entry_go() {
    use synaps_client::retained::OUTPUTS_MAX;
    let l = lineage("s1", 1);
    let mut wire = Wire::default();
    attach_proven(&mut wire, &l, &[], &[]);
    let text = long(0);
    for i in 0..OUTPUTS_MAX {
        live_final(&mut wire, &l, &format!("c{i}"), &text, i as u64 + 1);
    }
    let first = wire.output(&l, "c0").unwrap().source;
    wire.store.open(first, true);
    let churn = wire.churn;
    live_final(&mut wire, &l, "more", &text, 1_000);
    assert!(wire.output(&l, "more").is_some());
    assert!(wire.output(&l, "c0").is_some(), "the pinned oldest stays");
    assert!(wire.output(&l, "c1").is_none(), "the oldest evictable went");
    assert_eq!(wire.outputs[&l.retained_id()].len(), OUTPUTS_MAX);
    assert_eq!(wire.churn, Churn { admitted: churn.admitted + 1, refused: 0, evicted: churn.evicted + 1 });
    // Every entry pinned: refused, nothing evicted.
    let all: Vec<SourceId> = wire.outputs[&l.retained_id()].values().map(|o| o.source).collect();
    for id in all {
        wire.store.open(id, true);
    }
    let (used, churn) = (wire.store.used(), wire.churn);
    live_final(&mut wire, &l, "refused", &text, 1_001);
    assert!(wire.output(&l, "refused").is_none());
    assert_eq!(wire.churn, Churn { refused: churn.refused + 1, ..churn });
    assert_eq!(wire.store.used(), used);
}

/// A first fold's room is what the output sub-budget can make: a file
/// held on screen takes none of it.
#[test]
fn a_first_folds_room_is_the_output_sub_budget() {
    let l = lineage("s1", 1);
    let mut wire = Wire::default();
    assert!(wire.store.admit_shared(4 << 20));
    let file = wire.store.hold(vec!["f".repeat(4 << 20).into()], &lineage("other", 9));
    wire.store.open(file, true);
    let ceiling = "z".repeat(262_144);
    let h: Vec<Value> =
        (0..40).flat_map(|i| [bash_call(&format!("c{i}")), bash_result(&format!("c{i}"), &format!("{i}{ceiling}"))]).collect();
    attach_proven(&mut wire, &l, &h, &[]);
    assert_eq!(wire.churn.admitted, 31, "the newest 31, as with no file");
}

// ── capture's seams (Shady's #203 review: R203-01–04, T2, T10) ─────────

const MIB: usize = 1 << 20;

/// A user message with `id`'s result as text parts.
fn parts_result(id: &str, parts: &[&str]) -> Value {
    let content: Vec<Value> = parts.iter().map(|t| json!({"type": "text", "text": t})).collect();
    json!({"role": "user", "content": [{"type": "tool_result", "tool_use_id": id, "content": content}]})
}

/// `id`'s live final `text`, at envelope `seq`.
fn final_of(wire: &mut Wire, l: &Lineage, id: &str, text: &str, seq: Option<u64>) {
    wire.event(l, CWD, &ev(json!({"kind": "llm", "llm": "tool_result", "tool_id": id, "result": text})), &at(1), seq);
}

/// `n` live finals of `len` bytes (calls `{tag}{i}`, from `seq` on), each
/// retained and pinned by a tab.
fn pinned_finals(wire: &mut Wire, l: &Lineage, tag: &str, n: usize, len: usize, seq: u64) -> Vec<SourceId> {
    (0..n)
        .map(|i| {
            let id = format!("{tag}{i}");
            final_of(wire, l, &id, &"p".repeat(len), Some(seq + i as u64));
            let s = wire.output(l, &id).expect("kept").source;
            assert!(wire.store.open(s, false));
            s
        })
        .collect()
}

/// R203-01: a result in text parts is read where it lies, never joined to
/// be judged. Its first capture copies what it keeps, once; seen again,
/// in conflict (T2) or refused for room, it copies nothing; past
/// `OUTPUT_PAYLOAD_MAX`, only its desk cut, and its framing's tail
/// assembled (at most `FRAMING_SCAN_MAX`). `capture_work` counts payload
/// bytes copied, not JSON hashed.
#[test]
fn text_parts_copy_only_what_is_admitted() {
    use synaps_client::retained::{ENTRY_COST, OUTPUT_PAYLOAD_MAX};
    use synaps_client::transcript::framing::FRAMING_SCAN_MAX;
    let l = lineage("s1", 1);
    let mut wire = Wire::default();
    attach_proven(&mut wire, &l, &[], &[]);
    // Kept whole: one copy, assembled once (it spans its parts); its
    // framing's tail is its last part's own.
    let (a, b) = (long(1), long(2));
    wire.history(&l, CWD, &[bash_call("m1"), parts_result("m1", &[&a, &b])]);
    let joined = format!("{a}\n{b}");
    let o = wire.output(&l, "m1").expect("retained").clone();
    assert_eq!((o.form, o.received, o.kept), (Form::History, joined.len(), joined.len()));
    assert_eq!(&*wire.store.get(o.source).unwrap()[0], joined.as_str());
    let n = joined.len() as u64;
    assert_eq!(wire.capture_work, CaptureWork { copied: n, scratch: n, scratch_max: n, candidates: 0 });

    // Again, then another text twice (T2): nothing copied.
    let (work, churn) = (wire.capture_work, wire.churn);
    wire.history(&l, CWD, &[parts_result("m1", &[&a, &b])]);
    wire.history(&l, CWD, &[parts_result("m1", &[&a, "changed"])]);
    wire.history(&l, CWD, &[parts_result("m1", &[&a, "changed again"])]);
    assert_eq!((wire.capture_work, wire.churn), (work, churn), "a duplicate or a conflict copies nothing");
    assert!(wire.retained.index(1).unwrap().receipt("m1").unwrap().conflict());

    // No room: seven pinned finals and the pinned first beside them.
    assert!(wire.store.open(o.source, false));
    pinned_finals(&mut wire, &l, "p", 7, MIB - ENTRY_COST, 10);
    let big = "z".repeat(520_000);
    let (work, churn) = (wire.capture_work, wire.churn);
    wire.history(&l, CWD, &[bash_call("r1"), parts_result("r1", &[&big, &big])]);
    assert!(wire.output(&l, "r1").is_none());
    assert_eq!(wire.churn, Churn { refused: churn.refused + 1, ..churn });
    assert_eq!(wire.capture_work, work, "refused: nothing copied");

    // Past the cap: its desk cut, straight from the part that holds it.
    let mut wire = Wire::default();
    attach_proven(&mut wire, &l, &[], &[]);
    let head = "a line of the first part\n".repeat(OUTPUT_PAYLOAD_MAX / 25 + 1000);
    wire.history(&l, CWD, &[bash_call("o1"), parts_result("o1", &[&head, "tail"])]);
    let o = wire.output(&l, "o1").expect("retained").clone();
    assert_eq!(o.received, head.len() + 5);
    assert!(o.kept <= OUTPUT_PAYLOAD_MAX && o.kept < o.received);
    let tail = FRAMING_SCAN_MAX as u64;
    assert_eq!(wire.capture_work, CaptureWork { copied: o.kept as u64, scratch: tail, scratch_max: tail, candidates: 0 });
}

/// R203-04 (§4 rule 2): a first fold reads from the history's end and
/// stops at the newest `ATTACH_ELIGIBLE` eligible results. A long prefix
/// of eligible results (half in text parts) before the same tail changes
/// neither what's selected nor the work: none of it is read as a
/// candidate or copied. In the message the frontier lands in, a result
/// before it is behind it: fingerprinted, never copied.
#[test]
fn a_first_fold_reads_only_the_newest_candidates() {
    use synaps_client::retained::ATTACH_ELIGIBLE;
    let fold = |h: &[Value]| {
        let l = lineage("s1", 1);
        let mut wire = Wire::default();
        attach_proven(&mut wire, &l, h, &[]);
        let mut kept: Vec<String> = wire.outputs[&1].keys().map(|k| k.to_string()).collect();
        kept.sort();
        (kept, wire.retained.index(1).unwrap().frontier(), wire.churn, wire.capture_work)
    };
    let tail = calls_history(1000..1000 + ATTACH_ELIGIBLE);
    let mut prefixed: Vec<Value> = (0..200)
        .flat_map(|i| {
            let id = format!("old{i}");
            let result = if i % 2 == 0 { bash_result(&id, &long(i)) } else { parts_result(&id, &[&long(i), &long(i + 1)]) };
            [bash_call(&id), result]
        })
        .collect();
    prefixed.extend(tail.iter().cloned());
    let (kept, frontier, churn, work) = fold(&tail);
    assert_eq!(kept.len(), ATTACH_ELIGIBLE);
    assert_eq!(frontier, Pos { msg: 1, block: 0 });
    assert_eq!(work.candidates, ATTACH_ELIGIBLE as u64);
    assert_eq!(work.scratch, 0);
    let (kept2, frontier2, churn2, work2) = fold(&prefixed);
    assert_eq!(kept2, kept, "the same newest, selected");
    assert_eq!(frontier2, Pos { msg: 401, block: 0 }, "at the same call");
    assert_eq!((churn2, work2), (churn, work), "the prefix: not a candidate, nothing copied");

    // The frontier mid-message: the result before it there is behind it.
    let x = json!({"type": "tool_result", "tool_use_id": "x", "content": [{"type": "text", "text": long(7)}, {"type": "text", "text": long(8)}]});
    let mut mid = vec![
        calls(1, json!([call("x", "bash", json!({"command": "x"})), call("t0", "bash", json!({"command": "x"}))])),
        results(2, json!([x, ok("t0", &long(0))])),
    ];
    mid.extend(calls_history(1..ATTACH_ELIGIBLE));
    let (kept3, frontier3, _, work3) = fold(&mid);
    assert_eq!(frontier3, Pos { msg: 1, block: 1 });
    assert!(kept3.len() == ATTACH_ELIGIBLE && !kept3.contains(&"x".to_string()));
    let copied = long(0).len() + (1..ATTACH_ELIGIBLE).map(|i| long(i).len()).sum::<usize>();
    assert_eq!(work3, CaptureWork { copied: copied as u64, scratch: 0, scratch_max: 0, candidates: ATTACH_ELIGIBLE as u64 });
}

/// R203-02 (T4 under pressure): Live is admitted with its History still
/// held and charged, the History never a victim that pays for it. With
/// no other victim and no room for both, Live is refused, History stays
/// chosen and held, and the refusal isn't retried; with another victim,
/// that one goes, both are charged at once, and History is let go once
/// nothing holds it. The sub-budget and the whole ledger each bind;
/// History unpinned, pinned by a tab, borrowed by a job.
#[test]
fn an_upgrade_never_evicts_its_own_history() {
    use synaps_client::retained::ENTRY_COST;
    use synaps_client::retained::receipts::State;
    let h_text = "h".repeat(MIB - ENTRY_COST); // 1 MiB charged
    let l_text = "l".repeat(MIB - ENTRY_COST + 1); // 1 MiB + 1
    for whole in [false, true] {
        for hold in ["none", "tab", "job"] {
            for other in [false, true] {
                let case = format!("whole ledger {whole}, held by {hold}, another victim {other}");
                let l = lineage("s1", 1);
                let mut wire = Wire::default();
                if whole {
                    wire.store = SourceStore::with_caps(if other { 3 * MIB } else { 2 * MIB }, FILE_KEEP_BYTES, FILE_PAYLOAD_MAX);
                }
                attach_proven(&mut wire, &l, &[], &[]);
                if !whole {
                    pinned_finals(&mut wire, &l, "p", if other { 5 } else { 6 }, MIB - ENTRY_COST, 1);
                }
                wire.history(&l, CWD, &[bash_call("x"), bash_result("x", &h_text)]);
                let history = wire.output(&l, "x").expect("its History").source;
                match hold {
                    "tab" => assert!(wire.store.open(history, false)),
                    "job" => assert!(wire.store.borrow(history).is_some()),
                    _ => {}
                }
                // Another victim, newer than the History: oldest first
                // would take the History.
                let y = other.then(|| {
                    final_of(&mut wire, &l, "y", &"y".repeat(MIB - ENTRY_COST), Some(50));
                    wire.output(&l, "y").expect("kept").source
                });
                let (churn, used) = (wire.churn, wire.store.used());
                final_of(&mut wire, &l, "x", &l_text, Some(100));
                if let Some(y) = y {
                    assert_eq!(wire.output(&l, "x").map(|o| o.form), Some(Form::Live), "{case}");
                    assert!(!wire.store.contains(y), "{case}: the other victim went");
                    assert_eq!(
                        wire.churn,
                        Churn { admitted: churn.admitted + 1, refused: churn.refused, evicted: churn.evicted + 1 },
                        "{case}"
                    );
                    assert_eq!(wire.store.peak(), used + 1, "{case}: both charged at once");
                    assert_eq!(wire.store.contains(history), hold != "none", "{case}: let go once nothing holds it");
                } else {
                    assert_eq!(wire.output(&l, "x").map(|o| (o.form, o.source)), Some((Form::History, history)), "{case}");
                    assert!(wire.store.contains(history), "{case}");
                    let state = wire.retained.index(1).unwrap().receipt("x").unwrap().state(Form::Live);
                    assert_eq!(state, State::Refused, "{case}");
                    assert_eq!(wire.churn, Churn { refused: churn.refused + 1, ..churn }, "{case}");
                    assert_eq!(wire.store.used(), used, "{case}: nothing evicted");
                    let (churn, work) = (wire.churn, wire.capture_work);
                    final_of(&mut wire, &l, "x", &l_text, Some(100));
                    assert_eq!((wire.churn, wire.capture_work), (churn, work), "{case}: a refusal isn't retried");
                }
            }
        }
    }
}

/// R203-03: the ledger's own admission (a text kept for a tab, a file a
/// fold takes) evicting an output reconciles its entry and receipt at
/// once: the receipt is retirable, and the next output at `OUTPUTS_MAX`
/// takes the slot it freed: no second eviction, no false refusal.
#[test]
fn a_file_or_text_eviction_frees_its_entry_before_the_next_output() {
    use synaps_client::retained::receipts::State;
    use synaps_client::retained::{ENTRY_COST, OUTPUTS_MAX};
    const SMALL: usize = 4097;
    const E: usize = 20_000;
    const SLACK: usize = 70_000;
    const TEXT: usize = 80_000;
    for pinned in [true, false] {
        for by_fold in [false, true] {
            let case = format!("pinned {pinned}, by a fold {by_fold}");
            let l = lineage("s1", 1);
            let used = (OUTPUTS_MAX - 1) * (SMALL + ENTRY_COST) + E + ENTRY_COST;
            let mut wire = Wire { store: SourceStore::with_caps(used + SLACK, FILE_KEEP_BYTES, FILE_PAYLOAD_MAX), ..Wire::default() };
            attach_proven(&mut wire, &l, &[], &[]);
            // The evictable one oldest, then OUTPUTS_MAX - 1 small ones.
            let mut h = vec![bash_call("e"), bash_result("e", &"e".repeat(E))];
            for i in 0..OUTPUTS_MAX - 1 {
                let id = format!("s{i}");
                h.extend([bash_call(&id), bash_result(&id, &"s".repeat(SMALL))]);
            }
            wire.history(&l, CWD, &h);
            assert_eq!((wire.outputs[&1].len(), wire.store.used()), (OUTPUTS_MAX, used), "{case}");
            let e = wire.output(&l, "e").unwrap().source;
            if pinned {
                for i in 0..OUTPUTS_MAX - 1 {
                    let s = wire.output(&l, &format!("s{i}")).unwrap().source;
                    assert!(wire.store.open(s, false));
                }
            }
            let churn = wire.churn;
            let text = "t".repeat(TEXT);
            if by_fold {
                // A file written, and a new result, in one fold.
                wire.history(
                    &l,
                    CWD,
                    &[
                        calls(1, json!([call("w1", "write", write("/w/a.txt", &text))])),
                        results(2, json!([ok("w1", "ok")])),
                        bash_call("n"),
                        bash_result("n", &"n".repeat(SMALL)),
                    ],
                );
            } else {
                assert!(wire.keep_text(&l, TextKey::of(None, 1, &text), text.as_str().into(), None));
                assert!(!wire.store.contains(e), "{case}");
                let ix = wire.retained.index(1).unwrap();
                assert_eq!((ix.retirable(), ix.receipt("e").unwrap().state(Form::History)), (1, State::Evicted), "{case}: at once");
                assert_eq!(wire.churn, Churn { evicted: churn.evicted + 1, ..churn }, "{case}");
                assert_eq!(wire.outputs[&1].len(), OUTPUTS_MAX - 1, "{case}");
                final_of(&mut wire, &l, "n", &"n".repeat(SMALL), Some(1));
            }
            assert!(!wire.store.contains(e), "{case}");
            assert!(wire.output(&l, "n").is_some(), "{case}: the freed slot, taken");
            assert_eq!(wire.churn, Churn { admitted: churn.admitted + 1, refused: churn.refused, evicted: churn.evicted + 1 }, "{case}");
            assert_eq!(wire.outputs[&1].len(), OUTPUTS_MAX, "{case}");
            assert_eq!(wire.retained.index(1).unwrap().retirable(), 1, "{case}");
        }
    }
}

/// T2 through Wire: a form seen again with another fingerprint is a
/// conflict, marked: the first stays chosen with its source and bytes,
/// and no repeat admits, copies or evicts. History in text parts, and
/// Live.
#[test]
fn a_conflict_through_wire_keeps_the_first() {
    let l = lineage("s1", 1);
    let mut wire = Wire::default();
    attach_proven(&mut wire, &l, &[], &[]);
    let (a, b) = (long(1), long(2));
    wire.history(&l, CWD, &[bash_call("h"), parts_result("h", &[&a, &b])]);
    final_of(&mut wire, &l, "v", &long(3), Some(5));
    let kept = |w: &Wire| (w.output(&l, "h").cloned(), w.output(&l, "v").cloned(), w.store.used(), w.churn, w.capture_work);
    let before = kept(&wire);
    assert!(before.0.is_some() && before.1.is_some());
    for round in 0..3u64 {
        wire.history(&l, CWD, &[parts_result("h", &[&a, &format!("{b} {round}")])]);
        final_of(&mut wire, &l, "v", &format!("{} {round}", long(3)), Some(6 + round));
        let ix = wire.retained.index(1).unwrap();
        assert!(ix.receipt("h").unwrap().conflict() && ix.receipt("v").unwrap().conflict());
        assert_eq!(kept(&wire), before, "round {round}: nothing admitted, copied or evicted");
    }
}

/// T10 through Wire: at `RECEIPTS_MAX` with none retirable (Live finals
/// have no position), a new Live is declined: nothing admitted, copied
/// or evicted; the fence moves to its `seq`, and its replay is behind it,
/// as one with no `seq` is never captured. The checkpoint's History (its
/// positions make the old receipts retirable) gets a receipt and its own
/// attempt; the declined Live's replay stays behind the fence; the next
/// `seq` is past it.
#[test]
fn a_declined_live_is_fenced_through_wire() {
    use synaps_client::retained::RECEIPTS_MAX;
    let l = lineage("s1", 1);
    let mut wire = Wire::default();
    attach_proven(&mut wire, &l, &[], &[]);
    let text = |i: usize| format!("{i:>5}{}", "f".repeat(4100));
    for i in 0..RECEIPTS_MAX {
        final_of(&mut wire, &l, &format!("f{i}"), &text(i), Some(1 + i as u64));
    }
    let ix = wire.retained.index(1).unwrap();
    assert_eq!((ix.len(), ix.retirable()), (RECEIPTS_MAX, 0));
    let s = 5000;
    let still = |w: &Wire| (w.churn, w.capture_work, w.store.used(), w.outputs.clone());
    let before = still(&wire);
    final_of(&mut wire, &l, "new", &long(1), Some(s));
    let ix = wire.retained.index(1).unwrap();
    assert!(ix.receipt("new").is_none(), "declined: no receipt");
    assert_eq!(ix.fence(), Some(s));
    assert!(still(&wire) == before, "declined: nothing admitted, copied or evicted");
    // Its replay: behind the fence. With no `seq`: never captured.
    final_of(&mut wire, &l, "new", &long(1), Some(s));
    final_of(&mut wire, &l, "noseq", &long(2), None);
    assert!(still(&wire) == before);
    assert!(wire.retained.index(1).unwrap().receipt("noseq").is_none());
    // The checkpoint: every call's History.
    let h: Vec<Value> = (0..RECEIPTS_MAX)
        .map(|i| (format!("f{i}"), text(i)))
        .chain([("new".to_string(), long(1))])
        .flat_map(|(id, t)| [bash_call(&id), bash_result(&id, &t)])
        .collect();
    let churn = wire.churn;
    wire.history(&l, CWD, &h);
    assert_eq!(wire.output(&l, "new").map(|o| o.form), Some(Form::History), "its History: its own attempt");
    assert_eq!(wire.churn.admitted, churn.admitted + 1, "the others' History: seen, never admitted (T3)");
    // The declined Live's replay: still behind its fence (§4 rule 1).
    let before = still(&wire);
    final_of(&mut wire, &l, "new", &long(1), Some(s));
    assert!(still(&wire) == before);
    assert_eq!(wire.output(&l, "new").map(|o| o.form), Some(Form::History));
    // The next `seq`: past the fence.
    final_of(&mut wire, &l, "next", &long(4), Some(s + 1));
    assert_eq!(wire.output(&l, "next").map(|o| o.form), Some(Form::Live));
}

/// T3 through Wire, its other half: a refused Live, or an evicted one,
/// stays so: its History is seen and recorded (blocked), never admitted
/// around it, whatever room there is then.
#[test]
fn a_refused_or_evicted_live_keeps_its_history_out() {
    use synaps_client::retained::ENTRY_COST;
    use synaps_client::retained::receipts::State;
    let l = lineage("s1", 1);
    let mut wire = Wire::default();
    attach_proven(&mut wire, &l, &[], &[]);
    let states = |w: &Wire, call: &str| {
        let r = w.retained.index(1).unwrap().receipt(call).unwrap();
        (r.state(Form::Live), r.state(Form::History))
    };
    // Refused: the sub-budget full of pinned finals.
    let pins = pinned_finals(&mut wire, &l, "p", 8, MIB - ENTRY_COST, 1);
    final_of(&mut wire, &l, "r", &long(1), Some(20));
    assert!(wire.output(&l, "r").is_none());
    // Room again (the tabs closed), then its History.
    for s in pins {
        wire.store.close(s, false);
    }
    let churn = wire.churn;
    wire.history(&l, CWD, &[bash_call("r"), bash_result("r", &long(1))]);
    assert!(wire.output(&l, "r").is_none(), "History doesn't go around a refused Live");
    assert_eq!(states(&wire, "r"), (State::Refused, State::Blocked));
    assert_eq!(wire.churn, churn);
    // Evicted: retained, then eight newer finals take the sub-budget.
    final_of(&mut wire, &l, "e", &long(2), Some(30));
    assert!(wire.output(&l, "e").is_some());
    let big = "x".repeat(MIB - ENTRY_COST);
    for i in 0..8u64 {
        final_of(&mut wire, &l, &format!("n{i}"), &big, Some(40 + i));
    }
    assert!(wire.output(&l, "e").is_none(), "evicted");
    let churn = wire.churn;
    wire.history(&l, CWD, &[bash_call("e"), bash_result("e", &long(2))]);
    assert!(wire.output(&l, "e").is_none(), "nor around an evicted one");
    assert_eq!(states(&wire, "e"), (State::Evicted, State::Blocked));
    assert_eq!(wire.churn, churn);
}

// ── capture's scratch in the work budget (Shady's #203 round 2: R203-05) ─

/// A background job running, holding `bytes` of the window's work budget.
fn running_job(wire: &mut Wire, n: u64, bytes: usize) -> (FileJob, Job) {
    wire.work.queue(FileJob::Doc(n), bytes);
    let Some(Ok(running)) = wire.work.next() else { panic!("the job starts") };
    running
}

/// A result's three text parts, `len` bytes joined: its prefix spans
/// them, and its framing's tail spans the last two.
fn three_parts(len: usize) -> [String; 3] {
    ["a".repeat(600_000), "b".repeat(len - 600_000 - 100 - 2), "c".repeat(100)]
}

/// R203-05: what a capture assembles across text parts (its kept prefix,
/// its framing's tail: never both at once, so the larger) is scratch,
/// reserved in the window's work budget before anything's copied or
/// evicted. A background job holding all but one byte of it: refused
/// cleanly (settled refused, never retried; nothing reserved, copied or
/// evicted: the victim admission would take survives). Room for exactly
/// it: admitted, its victim evicted, the reservation given back. A
/// string (one piece) takes none, whatever the job holds.
#[test]
fn a_captures_scratch_is_reserved_before_it_copies_or_evicts() {
    use crate::work::FILE_WORK_BYTES;
    use synaps_client::retained::ENTRY_COST;
    use synaps_client::retained::receipts::State;
    use synaps_client::transcript::framing::FRAMING_SCAN_MAX;
    let l = lineage("s1", 1);
    let mut wire = Wire::default();
    attach_proven(&mut wire, &l, &[], &[]);
    // The output sub-budget full of victims: eight unpinned finals.
    let victims: Vec<SourceId> = (0..8u64)
        .map(|i| {
            let id = format!("v{i}");
            final_of(&mut wire, &l, &id, &"v".repeat(MIB - ENTRY_COST), Some(10 + i));
            wire.output(&l, &id).expect("kept").source
        })
        .collect();
    let j = MIB - ENTRY_COST; // its charge 1 MiB: one victim pays
    let [a, b, c] = three_parts(j);
    let result = |id: &str| [bash_call(id), parts_result(id, &[&a, &b, &c])];

    // All but one byte of its scratch held by a job: refused cleanly.
    let busy = FILE_WORK_BYTES - j + 1;
    let (key, job) = running_job(&mut wire, 1, busy);
    let (churn, work, used, refused) = (wire.churn, wire.capture_work, wire.store.used(), wire.work.refused);
    wire.history(&l, CWD, &result("m"));
    assert!(wire.output(&l, "m").is_none(), "no room for its scratch");
    let state = wire.retained.index(1).unwrap().receipt("m").unwrap().state(Form::History);
    assert_eq!(state, State::Refused);
    assert_eq!(wire.churn, Churn { refused: churn.refused + 1, ..churn });
    assert_eq!(wire.capture_work, work, "nothing copied or assembled");
    assert_eq!(wire.store.used(), used, "nothing evicted");
    assert!(victims.iter().all(|&v| wire.store.contains(v)), "the victim admission would take survives");
    assert_eq!((wire.work.held(), wire.work.peak(), wire.work.refused), (busy, busy, refused + 1));
    // Seen again: not retried, nothing asked of the budget.
    wire.history(&l, CWD, &[parts_result("m", &[&a, &b, &c])]);
    assert!(wire.output(&l, "m").is_none());
    assert_eq!((wire.churn.refused, wire.capture_work, wire.store.used()), (churn.refused + 1, work, used));
    assert_eq!((wire.work.held(), wire.work.peak(), wire.work.refused), (busy, busy, refused + 1));
    wire.work.done(&key, job);

    // Exactly its scratch free: admitted, its one victim evicted; the
    // prefix and the tail reserved as the larger, never their sum, and
    // given back.
    let busy = FILE_WORK_BYTES - j;
    let (key, job) = running_job(&mut wire, 2, busy);
    let (churn, work) = (wire.churn, wire.capture_work);
    wire.history(&l, CWD, &result("n"));
    let o = wire.output(&l, "n").expect("retained").clone();
    assert_eq!((o.form, o.received, o.kept), (Form::History, j, j));
    assert_eq!(wire.churn, Churn { admitted: churn.admitted + 1, refused: churn.refused, evicted: churn.evicted + 1 });
    assert!(!wire.store.contains(victims[0]) && victims[1..].iter().all(|&v| wire.store.contains(v)));
    let scratch = (j + FRAMING_SCAN_MAX) as u64;
    assert_eq!(
        wire.capture_work,
        CaptureWork { copied: work.copied + j as u64, scratch: work.scratch + scratch, scratch_max: j as u64, ..work }
    );
    assert_eq!((wire.work.held(), wire.work.peak(), wire.work.refused), (busy, FILE_WORK_BYTES, refused + 1));
    wire.work.done(&key, job);

    // A string takes none: the whole budget held, its History and a Live
    // final are admitted.
    let (key, job) = running_job(&mut wire, 3, FILE_WORK_BYTES);
    let (churn, work) = (wire.churn, wire.capture_work);
    wire.history(&l, CWD, &[bash_call("s"), bash_result("s", &long(5))]);
    final_of(&mut wire, &l, "f", &long(6), Some(100));
    assert_eq!(wire.output(&l, "s").map(|o| o.form), Some(Form::History));
    assert_eq!(wire.output(&l, "f").map(|o| o.form), Some(Form::Live));
    assert_eq!(wire.churn.admitted, churn.admitted + 2);
    assert_eq!((wire.capture_work.scratch, wire.capture_work.scratch_max), (work.scratch, work.scratch_max));
    assert_eq!((wire.work.held(), wire.work.peak(), wire.work.refused), (FILE_WORK_BYTES, FILE_WORK_BYTES, refused + 1));
    wire.work.done(&key, job);
    assert_eq!(wire.work.held(), 0, "at rest, nothing held");
}

/// R203-05: a capture refused by the ledger (the sub-budget full of
/// pinned finals) after its scratch was reserved gives that back: what
/// it reserved shows only as the budget's peak. Its prefix spans its two
/// parts; its tail is its last part's own, so its scratch is the prefix.
#[test]
fn a_capture_refused_for_room_gives_its_scratch_back() {
    use synaps_client::retained::ENTRY_COST;
    let l = lineage("s1", 1);
    let mut wire = Wire::default();
    attach_proven(&mut wire, &l, &[], &[]);
    pinned_finals(&mut wire, &l, "p", 8, MIB - ENTRY_COST, 1);
    let j = MIB - ENTRY_COST;
    let (a, b) = ("a".repeat(600_000), "b".repeat(j - 600_001));
    let (churn, work, used) = (wire.churn, wire.capture_work, wire.store.used());
    wire.history(&l, CWD, &[bash_call("m"), parts_result("m", &[&a, &b])]);
    assert!(wire.output(&l, "m").is_none());
    assert_eq!(wire.churn, Churn { refused: churn.refused + 1, ..churn });
    assert_eq!((wire.capture_work, wire.store.used()), (work, used), "nothing copied or evicted");
    assert_eq!((wire.work.held(), wire.work.peak(), wire.work.refused), (0, j, 0), "reserved first, given back");
    // Seen again: not retried.
    wire.history(&l, CWD, &[parts_result("m", &[&a, &b])]);
    assert_eq!((wire.churn.refused, wire.capture_work, wire.store.used()), (churn.refused + 1, work, used));
    assert_eq!((wire.work.held(), wire.work.peak(), wire.work.refused), (0, j, 0));
}

/// R203-05: a prefix one part holds takes no scratch; a framing tail
/// across parts takes its `FRAMING_SCAN_MAX` bytes, reserved all the
/// same: one byte short, refused with nothing copied; exactly enough,
/// admitted and given back.
#[test]
fn a_tail_only_scratch_is_reserved_too() {
    use crate::work::FILE_WORK_BYTES;
    use synaps_client::retained::OUTPUT_PAYLOAD_MAX;
    use synaps_client::transcript::framing::FRAMING_SCAN_MAX;
    let l = lineage("s1", 1);
    let mut wire = Wire::default();
    attach_proven(&mut wire, &l, &[], &[]);
    let head = "x".repeat(OUTPUT_PAYLOAD_MAX + 10_000);
    let result = |id: &str| [bash_call(id), parts_result(id, &[&head, "tail"])];
    let (key, job) = running_job(&mut wire, 1, FILE_WORK_BYTES - FRAMING_SCAN_MAX + 1);
    let (churn, work, used) = (wire.churn, wire.capture_work, wire.store.used());
    wire.history(&l, CWD, &result("t1"));
    assert!(wire.output(&l, "t1").is_none());
    assert_eq!((wire.churn, wire.capture_work, wire.store.used()), (Churn { refused: churn.refused + 1, ..churn }, work, used));
    assert_eq!(wire.work.refused, 1);
    wire.work.done(&key, job);
    let busy = FILE_WORK_BYTES - FRAMING_SCAN_MAX;
    let (key, job) = running_job(&mut wire, 2, busy);
    wire.history(&l, CWD, &result("t2"));
    let o = wire.output(&l, "t2").expect("retained").clone();
    assert_eq!((o.kept, o.received), (OUTPUT_PAYLOAD_MAX, head.len() + 5));
    let tail = FRAMING_SCAN_MAX as u64;
    assert_eq!(wire.capture_work, CaptureWork { copied: OUTPUT_PAYLOAD_MAX as u64, scratch: tail, scratch_max: tail, ..work });
    assert_eq!((wire.work.held(), wire.work.peak(), wire.work.refused), (busy, FILE_WORK_BYTES, 1));
    wire.work.done(&key, job);
}

/// R203-05, an upgrade: a Live refused for its scratch leaves the chosen
/// History as it was (chosen, held, charged, its source the same), and
/// isn't retried. A live final arrives as a string, one piece, so these
/// parts are capture's own seam: no event carries them.
#[test]
fn a_live_refused_for_its_scratch_keeps_the_history() {
    use crate::work::FILE_WORK_BYTES;
    use synaps_client::retained::receipts::State;
    let l = lineage("s1", 1);
    let mut wire = Wire::default();
    attach_proven(&mut wire, &l, &[], &[]);
    wire.history(&l, CWD, &[bash_call("x"), bash_result("x", &"h".repeat(200_000))]);
    let history = wire.output(&l, "x").expect("its History").source;
    let content = json!([{"type": "text", "text": "a".repeat(150_000)}, {"type": "text", "text": "b".repeat(150_000)}]);
    let text = ResultText::of(&content).expect("text");
    let busy = FILE_WORK_BYTES - text.len() + 1;
    let (key, job) = running_job(&mut wire, 1, busy);
    let (churn, work, used) = (wire.churn, wire.capture_work, wire.store.used());
    for _ in 0..2 {
        wire.capture(&l, "x", At::Live { seq: Some(100) }, text, true, false);
        assert_eq!(wire.output(&l, "x").map(|o| (o.form, o.source)), Some((Form::History, history)));
        assert!(wire.store.contains(history));
        let state = wire.retained.index(1).unwrap().receipt("x").unwrap().state(Form::Live);
        assert_eq!(state, State::Refused);
        assert_eq!(wire.churn, Churn { refused: churn.refused + 1, ..churn }, "refused once, not retried");
        assert_eq!((wire.capture_work, wire.store.used()), (work, used));
        assert_eq!((wire.work.held(), wire.work.peak(), wire.work.refused), (busy, busy, 1));
    }
    wire.work.done(&key, job);
}

// ── a retained output's tab (O1b-3a: §6, §8, §9, T9) ────────────────────

/// §6: a retained output's caption says only what's known, part by part:
/// its source, its extent as its framing says it (exact counts where a
/// cut is said), the command's own stop, this desk's cut, and what its
/// receipt adds (T4's refused upgrade, T2's conflict). Never "complete".
#[test]
fn an_outputs_caption_says_only_what_is_known() {
    use synaps_client::transcript::framing::{Cut, Extent, HeadTail, Scope};
    let o = |form, extent, stopped, received, kept| Output {
        source: SourceId(1),
        form,
        framing: Framing { extent, stopped },
        received,
        kept,
        outcome: Ended::OK,
        heard: Heard::Unknown,
    };
    let cut = |kept, of, scope| Extent::Cut(Cut { kept, of, scope });
    let head_tail = |spill_cap| Extent::HeadTail(HeadTail { of: 1_204_113, lines: 2412, omitted: 81..=2300, spill_cap });
    let spill = "the model's copy · head and tail · lines 81–2,300 of 2,412 partly or wholly omitted · the daemon recorded a spill file; not read by this desk";
    let cases = [
        (
            o(Form::Live, cut(30_000, 1_204_113, Scope::AfterHook), None, 30_058, 30_058),
            (false, false),
            "final result as the daemon reported it · first 30,000 of 1,204,113 bytes".to_string(),
        ),
        (o(Form::History, head_tail(None), None, 40_000, 40_000), (false, false), spill.to_string()),
        (
            o(Form::History, head_tail(Some(16_777_216)), None, 40_000, 40_000),
            (false, false),
            format!("{spill} · it recorded keeping the first 16,777,216 bytes in it"),
        ),
        (
            o(Form::History, cut(30_000, 30_058, Scope::HistoryCutInput), None, 30_100, 30_100),
            (false, false),
            "the model's copy · first 30,000 bytes · original extent unknown".to_string(),
        ),
        (
            o(Form::History, Extent::Unknown, None, 30_000, 30_000),
            (false, false),
            "the model's copy · 30,000 bytes retained · original extent unknown".to_string(),
        ),
        (
            o(Form::Live, cut(262_144, 1_048_636, Scope::Preview), None, 262_199, 262_199),
            (false, false),
            "final result as the daemon reported it · first 262,144 of 1,048,636 bytes the daemon previewed · the output may have been longer"
                .to_string(),
        ),
        (
            o(Form::History, cut(65_536, 70_000, Scope::Journal), None, 65_600, 65_600),
            (false, false),
            "the model's copy · first 65,536 bytes of what the journal got".to_string(),
        ),
        (
            o(Form::Live, Extent::NoneRecognised, Some(30_000), 49_152, 49_152),
            (false, false),
            "final result as the daemon reported it · 48 KiB · the command was stopped at its output limit (30,000 bytes)".to_string(),
        ),
        (
            o(Form::History, Extent::Unknown, None, 2_000_000, 1_048_402),
            (false, false),
            "the model's copy · 1,048,402 bytes retained · original extent unknown · this desk kept the first 1,048,402 bytes".to_string(),
        ),
        (
            o(Form::Row, Extent::NoneRecognised, None, 3_000, 3_000),
            (false, false),
            "the call's whole result, as its row holds it · 2 KiB".to_string(),
        ),
        (
            o(Form::History, Extent::Unknown, None, 9_000, 9_000),
            (true, false),
            format!("the model's copy · 9,000 bytes retained · original extent unknown · {OUTPUT_CONFLICT}"),
        ),
        (
            o(Form::History, Extent::Unknown, None, 9_000, 9_000),
            (true, true),
            format!("the model's copy · 9,000 bytes retained · original extent unknown · {OUTPUT_UPGRADE_REFUSED} · {OUTPUT_CONFLICT}"),
        ),
    ];
    for (out, (conflict, upgrade), says) in cases {
        assert_eq!(output_caption(&out, conflict, upgrade), says);
        assert!(!says.contains("complete") && !says.contains("full output"));
    }
}

/// §6 (O1b-3b): how its call ended, after its source, in its row's words:
/// a cancel's with its output until then (§6's own example), a failure, a
/// denial, a cancel's words alone; the command stopped at its limit once,
/// its framing's words if it has them; nothing when no marker was
/// recognized (`ToolOutcome::Ok`, the classifier's default: no success
/// claimed).
#[test]
fn an_outputs_caption_says_how_its_call_ended() {
    use synaps_client::transcript::framing::Extent;
    let o = |form, extent, stopped, received, of, alone| Output {
        source: SourceId(1),
        form,
        framing: Framing { extent, stopped },
        received,
        kept: received,
        outcome: Ended { of, alone },
        heard: Heard::Unknown,
    };
    let live = "final result as the daemon reported it";
    let cases = [
        (
            o(Form::History, Extent::Unknown, None, 30_000, ToolOutcome::Cancelled, false),
            "the model's copy · cancelled · its output until then · 30,000 bytes retained · original extent unknown".to_string(),
        ),
        (o(Form::Live, Extent::NoneRecognised, None, 49_152, ToolOutcome::Failed, false), format!("{live} · failed · 48 KiB")),
        (o(Form::Live, Extent::NoneRecognised, None, 49_152, ToolOutcome::Denied, false), format!("{live} · denied · 48 KiB")),
        (
            o(Form::Row, Extent::NoneRecognised, None, 16, ToolOutcome::Cancelled, true),
            "the call's whole result, as its row holds it · cancelled · 16 B".to_string(),
        ),
        (
            o(Form::Live, Extent::NoneRecognised, Some(30_000), 49_152, ToolOutcome::Unknown, false),
            format!("{live} · 48 KiB · the command was stopped at its output limit (30,000 bytes)"),
        ),
        (
            o(Form::Live, Extent::NoneRecognised, None, 49_152, ToolOutcome::Unknown, false),
            format!("{live} · stopped at output limit · 48 KiB"),
        ),
        (o(Form::Live, Extent::NoneRecognised, None, 49_152, ToolOutcome::Ok, false), format!("{live} · 48 KiB")),
    ];
    for (out, says) in cases {
        assert_eq!(output_caption(&out, false, false), says);
    }
}

/// O1b-3b (§3, §8): what its call's text says of how it ended is kept on
/// its entry, read at capture from its two ends (`is_error` as its block
/// or its row says): a History marked an error, a Live cancelled with its
/// output, a small final's row that failed, a cancel's words alone.
#[test]
fn an_entry_keeps_how_its_call_ended() {
    let l = lineage("s1", 1);
    let mut wire = Wire::default();
    attach_proven(&mut wire, &l, &[], &[]);
    let error = json!({"role": "user", "content": [{"type": "tool_result", "tool_use_id": "e", "content": long(1), "is_error": true}]});
    wire.history(&l, CWD, &[bash_call("e"), error, bash_call("h"), bash_result("h", &long(2))]);
    final_of(
        &mut wire,
        &l,
        "c",
        &format!("{}\n\n[Canceled by user before the tool finished; the output above is partial.]", long(3)),
        Some(100),
    );
    assert!(wire.open_row(&l, "f", "a short failure", true));
    assert!(wire.open_row(&l, "b", "Canceled by user", false));
    let of = |wire: &Wire, call: &str| wire.output(&l, call).map(|o| (o.form, o.outcome));
    let ended = |of, alone| Ended { of, alone };
    assert_eq!(of(&wire, "e"), Some((Form::History, ended(ToolOutcome::Failed, false))));
    assert_eq!(of(&wire, "h"), Some((Form::History, Ended::OK)));
    assert_eq!(of(&wire, "c"), Some((Form::Live, ended(ToolOutcome::Cancelled, false))));
    assert_eq!(of(&wire, "f"), Some((Form::Row, ended(ToolOutcome::Failed, false))));
    assert_eq!(of(&wire, "b"), Some((Form::Row, ended(ToolOutcome::Cancelled, true))));
    assert!(wire.output_words(&l, "c").0.contains(&format!(" · {CANCELLED_OUTPUT} · ")));
}

/// O1b-3b (§6, §8, T3, T4, T8): a retained output's info card, from its
/// entry and its receipt: its source (Live's with its tooltip); History's,
/// what became of its live result, only as far as was heard (heard start
/// and none came, with a connection gap if one came while it was open;
/// short for its row; refused; never heard live: nothing); how its call
/// ended; its extent; the history note's own numbers, scoped; and the
/// bytes received and kept. Never "complete", "full" or "lost".
#[test]
fn an_outputs_card_says_what_is_known() {
    use synaps_client::retained::receipts::State;
    use synaps_client::transcript::framing::{Cut, Extent, Scope};
    let l = lineage("s1", 1);
    let mut wire = Wire::default();
    attach_proven(&mut wire, &l, &[], &[]);
    let started = |wire: &mut Wire, id: &str| live(wire, &l, json!({"kind": "llm", "llm": "tool_started", "tool_id": id}));
    // Live: its tooltip; nothing of a live result.
    final_of(&mut wire, &l, "v", &long(1), Some(100));
    let n = grouped(long(1).len() as u64);
    let card = wire.output_card(&l, "v").expect("kept");
    assert_eq!(card.tip, Some(LIVE_TIP));
    assert_eq!(
        card.facts,
        vec![
            ("Source", "final result as the daemon reported it".to_string()),
            ("Outcome", OUTCOME_UNRECOGNIZED.into()),
            ("Extent", size(long(1).len())),
            ("Received", format!("{n} bytes")),
            ("Kept", format!("all {n} bytes")),
        ]
    );
    // History: "g" open at a gap; "n" started after it; "q" short live
    // (T3), and "r" as long as its row keeps, no longer; "h" never heard
    // live.
    started(&mut wire, "g");
    started(&mut wire, "q");
    started(&mut wire, "r");
    final_of(&mut wire, &l, "q", "short", Some(101));
    final_of(&mut wire, &l, "r", &"r".repeat(PREVIEW_MAX), Some(102));
    wire.lagged(&l);
    started(&mut wire, "n");
    let calls = ["g", "n", "q", "r", "h"];
    let messages: Vec<Value> = calls.iter().flat_map(|c| [bash_call(c), bash_result(c, &long(2))]).collect();
    wire.history(&l, CWD, &messages);
    let said = |wire: &Wire, call: &str| {
        let card = wire.output_card(&l, call).expect("kept");
        assert_eq!(card.tip, None, "{call}");
        card.facts.into_iter().find(|(k, _)| *k == "Live result").map(|(_, f)| f)
    };
    assert_eq!(said(&wire, "g"), Some(format!("{LIVE_UNAVAILABLE} · {LIVE_GAP}")));
    assert_eq!(said(&wire, "n"), Some(LIVE_UNAVAILABLE.into()), "started after the gap");
    assert_eq!(said(&wire, "q"), Some(LIVE_SHORT.into()));
    assert_eq!(said(&wire, "r"), Some(LIVE_SHORT.into()), "its row's whole: short");
    assert_eq!(said(&wire, "h"), None, "never heard live: nothing claimed");
    assert_eq!(wire.heard.len(), 0, "each let go when its History came");
    // Refused beside its History (T4), cancelled with its output, cut by
    // the history's cut and by this desk.
    let o = Output {
        source: SourceId(1),
        form: Form::History,
        framing: Framing { extent: Extent::Cut(Cut { kept: 30_000, of: 30_058, scope: Scope::HistoryCutInput }), stopped: None },
        received: 2_000_000,
        kept: 1_048_402,
        outcome: Ended { of: ToolOutcome::Cancelled, alone: false },
        heard: Heard::Gap,
    };
    let card = output_card(&o, Some(State::Refused));
    assert_eq!(
        (card.facts, card.tip),
        (
            vec![
                ("Source", "the model's copy".to_string()),
                ("Live result", OUTPUT_UPGRADE_REFUSED.into()),
                ("Outcome", CANCELLED_OUTPUT.into()),
                ("Extent", "first 30,000 bytes · original extent unknown".into()),
                (
                    "Note",
                    "the daemon's history note: kept 30,000 of 30,058 bytes of the text it was given, which may already have been cut"
                        .into()
                ),
                ("Received", "2,000,000 bytes".into()),
                ("Kept", "the first 1,048,402 bytes: this desk's cut".into()),
            ],
            None
        )
    );
    // Another cut than the history's: no history note.
    let after_hook = Framing { extent: Extent::Cut(Cut { kept: 30_000, of: 1_204_113, scope: Scope::AfterHook }), stopped: None };
    let facts = output_card(&Output { form: Form::Live, framing: after_hook, ..o.clone() }, None).facts;
    assert!(facts.iter().all(|(k, _)| *k != "Note" && *k != "Live result"), "{facts:?}");
    assert!(facts.contains(&("Extent", "first 30,000 of 1,204,113 bytes".to_string())));
    // A row's: nothing of a live result; failed, denied, stopped.
    for (of, words) in [(ToolOutcome::Failed, "failed"), (ToolOutcome::Denied, "denied"), (ToolOutcome::Unknown, "stopped at output limit")]
    {
        let o = Output { form: Form::Row, outcome: Ended { of, alone: false }, ..o.clone() };
        let facts = output_card(&o, Some(State::Admitted)).facts;
        assert_eq!(facts.iter().find(|(k, _)| *k == "Outcome").map(|(_, f)| f.as_str()), Some(words));
        assert!(facts.iter().all(|(k, f)| *k != "Live result" && !f.contains("complete") && !f.contains("full") && !f.contains("lost")));
    }
    assert!(wire.output_card(&l, "never").is_none(), "not kept: its tab says why");
}

/// `ToolOutcome::Ok` is the bounded text classifier's default when it
/// recognizes no marker (no failure, denial, cancel or output-limit stop),
/// not a verified success (#207's review): the card says just that, in
/// these words, and neither it nor the caption reads as success, in any
/// form.
#[test]
fn an_unrecognized_outcome_never_reads_as_success() {
    use synaps_client::transcript::framing::Extent;
    let o = Output {
        source: SourceId(1),
        form: Form::Live,
        framing: Framing { extent: Extent::NoneRecognised, stopped: None },
        received: 49_152,
        kept: 49_152,
        outcome: Ended::OK,
        heard: Heard::Unknown,
    };
    let success = ["ok", "okay", "success", "successful", "succeeded", "complete", "completed", "exit", "exited"];
    for form in [Form::Live, Form::History, Form::Row] {
        let o = Output { form, ..o.clone() };
        let facts = output_card(&o, None).facts;
        let said = facts.iter().find(|(k, _)| *k == "Outcome").map(|(_, f)| f.as_str());
        assert_eq!(said, Some("no failure, denial, cancel or output-limit stop recognized"), "{form:?}");
        let caption = output_caption(&o, false, false);
        for text in facts.iter().map(|(_, f)| f.as_str()).chain([caption.as_str()]) {
            let mut words = text.split(|c: char| !c.is_alphanumeric()).map(str::to_lowercase);
            assert!(words.all(|w| !success.contains(&w.as_str())), "{form:?} reads as success: {text:?}");
        }
    }
}

/// The heard table (§5, §6) tracks at most `HEARD_CALLS_MAX` calls,
/// window-wide, the oldest let go first, never an id too long to retain;
/// its memory measured against its bound. A closed lineage's go with it.
#[test]
fn the_heard_table_is_bounded() {
    let (a, b) = (lineage("s1", 1), lineage("s2", 2));
    let mut wire = Wire::default();
    attach_proven(&mut wire, &a, &[], &[]);
    attach_proven(&mut wire, &b, &[], &[]);
    let started = |wire: &mut Wire, l: &Lineage, id: &str| live(wire, l, json!({"kind": "llm", "llm": "tool_started", "tool_id": id}));
    started(&mut wire, &a, "first");
    started(&mut wire, &a, "first");
    started(&mut wire, &a, &"x".repeat(CALL_ID_MAX + 1));
    assert_eq!(wire.heard.len(), 1, "once each, never an id too long to retain");
    for i in 0..200 {
        started(&mut wire, if i % 3 == 0 { &a } else { &b }, &format!("{i:0>128}"));
    }
    assert_eq!(wire.heard.len(), HEARD_CALLS_MAX);
    let bytes = wire.heard.bytes();
    eprintln!("MEASURE heard: {bytes} B for {HEARD_CALLS_MAX} calls");
    assert!((HEARD_CALLS_MAX * CALL_ID_MAX..=12 << 10).contains(&bytes), "{bytes}");
    // The first went: its History says nothing of its live result.
    wire.lagged(&a);
    wire.history(&a, CWD, &[bash_call("first"), bash_result("first", &long(1))]);
    let live_result = wire.output_card(&a, "first").expect("kept").facts.into_iter().find(|(k, _)| *k == "Live result");
    assert_eq!(live_result, None);
    // A lineage's index closed: its calls go, and only its.
    wire.close_retained(a.retained_id());
    let others = (200 - HEARD_CALLS_MAX..200).filter(|i| i % 3 != 0).count();
    assert_eq!((wire.heard.len(), others), (43, 43));
}

/// §6: why a call's retained output isn't kept, as its receipt says: a
/// read's never is one; evicted, refused, first seen rebased (T11); else
/// nothing more is claimed.
#[test]
fn an_outputs_state_is_its_receipts() {
    let mut w = receipts::Window::default();
    let live = At::Live { seq: Some(5) };
    // Refused; evicted; a Live attempting when a rebase first saw its History.
    for (call, admitted) in [("r", false), ("e", true), ("b", false)] {
        assert_eq!(w.observe(1, call, live, 7, true), Decision::Attempt);
        if call != "b" {
            w.settle(1, call, Form::Live, admitted);
        }
    }
    w.evicted(1, "e");
    let _ = w.replace(1, &[bash_call("b"), bash_result("b", "x")], None);
    let r = |c: &str| w.index(1).and_then(|ix| ix.receipt(c));
    assert_eq!(output_state(r("r"), false), OUTPUT_REFUSED);
    assert_eq!(output_state(r("e"), false), OUTPUT_EVICTED);
    assert_eq!(output_state(r("b"), false), OUTPUT_REBASED);
    assert_eq!(output_state(None, false), OUTPUT_NOT_KEPT);
    assert_eq!(output_state(r("r"), true), OUTPUT_READ, "a read's: never one");
    assert_eq!(output_state(None, true), OUTPUT_READ);
}

/// §6, §9 through `Wire`: kept, a retained output's tab's version is its
/// copy (no file's: no external open) and its caption; History kept beside
/// a refused Live says so (T4), and a second result (T2). Not kept, why:
/// refused, evicted, a read's, or nothing known.
#[test]
fn an_outputs_tab_says_what_it_is_or_why_it_isnt_kept() {
    use synaps_client::retained::ENTRY_COST;
    let l = lineage("s1", 1);
    let mut wire = Wire::default();
    attach_proven(&mut wire, &l, &[], &[]);
    let key = |c: &str| OutputKey { call: c.into() };
    wire.history(&l, CWD, &[bash_call("k"), bash_result("k", &long(1))]);
    let o = wire.output(&l, "k").expect("kept").clone();
    let v = wire.output_version(&l, &key("k")).expect("its version");
    assert_eq!((v.kind, v.content, v.len, v.completeness), (Kind::Output, Content::Kept(o.source), o.kept, Completeness::Complete));
    assert_eq!((v.status.clone(), v.chain.clone()), (Status::Latest, vec![Arc::<str>::from("k")]));
    assert_eq!(crate::opener::wire(&v), Err(crate::opener::Refused::NotTheFile), "no file: no external open");
    let says = format!("the model's copy · {} bytes retained · original extent unknown", grouped(long(1).len() as u64));
    assert_eq!(wire.output_words(&l, "k"), (says.clone(), None));

    // Refused: the sub-budget's rest pinned.
    assert!(wire.store.open(o.source, false));
    let pins = pinned_finals(&mut wire, &l, "p", 7, MIB - ENTRY_COST, 1);
    wire.history(&l, CWD, &[bash_call("r"), bash_result("r", &"r".repeat(MIB - ENTRY_COST))]);
    assert!(wire.output_version(&l, &key("r")).is_none());
    assert_eq!(wire.output_words(&l, "r"), (String::new(), Some(OUTPUT_REFUSED)));
    // Its Live refused beside its History (T4), then another History (T2).
    final_of(&mut wire, &l, "k", &"l".repeat(MIB - ENTRY_COST), Some(50));
    assert_eq!(wire.output(&l, "k").map(|o| o.form), Some(Form::History));
    assert_eq!(wire.output_words(&l, "k"), (format!("{says} · {OUTPUT_UPGRADE_REFUSED}"), None));
    wire.history(&l, CWD, &[bash_result("k", &long(2))]);
    assert_eq!(wire.output_words(&l, "k"), (format!("{says} · {OUTPUT_UPGRADE_REFUSED} · {OUTPUT_CONFLICT}"), None));

    // Evicted: the tabs closed, newer finals take the sub-budget.
    for s in pins {
        wire.store.close(s, false);
    }
    wire.store.close(o.source, false);
    wire.history(&l, CWD, &[bash_call("e"), bash_result("e", &long(3))]);
    assert!(wire.output(&l, "e").is_some());
    let big = "x".repeat(MIB - ENTRY_COST);
    for i in 0..8u64 {
        final_of(&mut wire, &l, &format!("n{i}"), &big, Some(60 + i));
    }
    assert!(wire.output_version(&l, &key("e")).is_none());
    assert_eq!(wire.output_words(&l, "e"), (String::new(), Some(OUTPUT_EVICTED)));

    // A read's: its Open is the file's. A call never seen: nothing known.
    wire.history(&l, CWD, &[calls(1, json!([call("r1", "read", read("/w/b"))])), results(2, json!([ok("r1", &long(4))]))]);
    assert_eq!(wire.output_words(&l, "r1"), (String::new(), Some(OUTPUT_READ)));
    assert_eq!(wire.output_words(&l, "never"), (String::new(), Some(OUTPUT_NOT_KEPT)));
    assert!(wire.output_version(&lineage("s2", 2), &key("k")).is_none(), "another lineage: none");
}

/// T9 (§8): a small final (its row holds all of it) is copied on a click,
/// once, as a `Row` form charged under output accounting; clicked again,
/// nothing more. Refused, only another click tries again. A call with a
/// retained form copies nothing (its tab shows that); a read's is never
/// one; no index, nothing.
#[test]
fn a_small_final_is_copied_on_a_click() {
    use synaps_client::retained::ENTRY_COST;
    let l = lineage("s1", 1);
    let mut wire = Wire::default();
    assert!(!wire.open_row(&l, "s", "small", false), "no index");
    attach_proven(&mut wire, &l, &[], &[]);
    let small = "a short line\n".repeat(20);
    wire.history(&l, CWD, &[bash_call("s"), bash_result("s", &small)]);
    assert!(wire.output(&l, "s").is_none(), "short: never captured by itself");
    let (churn, outputs) = (wire.churn, wire.store.outputs());
    assert!(wire.open_row(&l, "s", &small, false));
    let o = wire.output(&l, "s").expect("copied").clone();
    assert_eq!((o.form, o.received, o.kept), (Form::Row, small.len(), small.len()));
    assert_eq!(&*wire.store.get(o.source).unwrap()[0], small.as_str());
    assert_eq!(wire.churn, Churn { admitted: churn.admitted + 1, ..churn });
    assert_eq!(wire.store.outputs(), outputs + small.len() + ENTRY_COST, "charged as an output");
    assert_eq!(wire.output_words(&l, "s"), (format!("the call's whole result, as its row holds it · {}", size(small.len())), None));
    // Again: nothing.
    let (churn, work) = (wire.churn, wire.capture_work);
    assert!(wire.open_row(&l, "s", &small, false));
    assert_eq!((wire.churn, wire.capture_work, wire.output(&l, "s").map(|o| o.source)), (churn, work, Some(o.source)));
    // A call with a retained form: that one, nothing copied.
    wire.history(&l, CWD, &[bash_call("k"), bash_result("k", &long(1))]);
    let kept = wire.output(&l, "k").map(|o| (o.form, o.source));
    let churn = wire.churn;
    assert!(wire.open_row(&l, "k", "its row's preview", false));
    assert_eq!((wire.output(&l, "k").map(|o| (o.form, o.source)), wire.churn), (kept, churn));
    // A read's: never one.
    wire.history(&l, CWD, &[calls(1, json!([call("r1", "read", read("/w/b"))])), results(2, json!([ok("r1", "short")]))]);
    assert!(wire.open_row(&l, "r1", "short", false));
    assert!(wire.output(&l, "r1").is_none());
    assert_eq!(wire.churn, churn);

    // Refused (the sub-budget pinned full), then tried by the next click.
    let mut wire = Wire::default();
    attach_proven(&mut wire, &l, &[], &[]);
    let pins = pinned_finals(&mut wire, &l, "p", 8, MIB - ENTRY_COST, 1);
    wire.history(&l, CWD, &[bash_call("t"), bash_result("t", &small)]);
    let churn = wire.churn;
    assert!(wire.open_row(&l, "t", &small, false));
    assert!(wire.output(&l, "t").is_none());
    assert_eq!(wire.churn, Churn { refused: churn.refused + 1, ..churn });
    assert_eq!(wire.output_words(&l, "t"), (String::new(), Some(OUTPUT_REFUSED)));
    wire.store.close(pins[0], false);
    assert!(wire.open_row(&l, "t", &small, false));
    assert_eq!(wire.output(&l, "t").map(|o| o.form), Some(Form::Row), "another click: tried again");
}
