//! Find's search ([`super`]): the query's toggles, matches on character
//! boundaries, the bound, a title counted once, the incremental search of
//! an entry that grew, the steps round the ends, and the bar's count.

use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use gpui_kit::SharedString;

use super::{
    Budget, Ended, Entry, Found, Hit, Hits, MAX_QUERY, Matcher, Opts, Query, Slot, compile, search_again, search_entry, status, still_valid,
};

static NO: AtomicBool = AtomicBool::new(false);

/// A search's whole budget, never cancelled.
fn go() -> Budget<'static> {
    Budget::new(&NO)
}

fn q(text: &str, o: Opts) -> Arc<Matcher> {
    match compile(text, o) {
        Query::Ok(m) => m,
        other => panic!("{text:?}: {other:?}"),
    }
}

fn all(m: &Matcher, t: &str) -> Vec<(usize, usize)> {
    let mut out = Vec::new();
    m.find_all(t, 0, &mut out, usize::MAX, &go());
    out.iter().map(|r| (r.start as usize, r.end as usize)).collect()
}

const PLAIN: Opts = Opts { case: false, word: false, regex: false };
const CASE: Opts = Opts { case: true, word: false, regex: false };
const WORD: Opts = Opts { case: false, word: true, regex: false };
const REGEX: Opts = Opts { case: false, word: false, regex: true };

fn entry(id: u64, fields: &[(Slot, &str)]) -> Entry {
    Entry { id, fields: fields.iter().map(|(s, t)| (*s, SharedString::from(t.to_string()))).collect(), skip: None }
}

#[test]
fn nothing_typed_searches_nothing_and_a_bad_regex_says_why_in_a_line() {
    assert!(matches!(compile("", PLAIN), Query::Empty));
    assert!(matches!(compile("", REGEX), Query::Empty));
    let Query::Bad(why) = compile("zebra(fish", REGEX) else { panic!("an unclosed group compiles") };
    assert!(!why.is_empty() && !why.contains('\n') && why.len() < 80, "{why:?}");
    assert!(why.contains("unclosed"), "{why:?}");
    // The same text, literal, is just text.
    assert_eq!(all(&q("zebra(fish", PLAIN), "a zebra(fish b"), vec![(2, 12)]);
    assert_eq!(all(&q(".*", PLAIN), "a.*b ab"), vec![(1, 3)]);
}

#[test]
fn case_is_ignored_unless_asked() {
    let t = "Zebrafish zebrafish ZEBRAFISH zebrafishes";
    assert_eq!(all(&q("zebrafish", PLAIN), t).len(), 4);
    assert_eq!(all(&q("zebrafish", CASE), t), vec![(10, 19), (30, 39)]);
    assert_eq!(all(&q("ZEBRA", CASE), t), vec![(20, 25)]);
}

#[test]
fn whole_word_skips_a_match_inside_a_word_and_finds_the_next() {
    let t = "foofoo foo_bar foo, (foo) xfoo foo";
    assert_eq!(all(&q("foo", WORD), t), vec![(15, 18), (21, 24), (31, 34)]);
    // A match a letter touches only on one side is no word either.
    assert_eq!(all(&q("foo", WORD), "foox foo"), vec![(5, 8)]);
    // Letters past ASCII are letters.
    assert_eq!(all(&q("na", WORD), "naïve na"), vec![(7, 9)]);
    // With regex: the same rule over each match.
    assert_eq!(all(&q("f.o", Opts { word: true, ..REGEX }), "foo xfoo fao"), vec![(0, 3), (9, 12)]);
}

#[test]
fn a_regex_anchors_lines_and_never_matches_nothing() {
    assert_eq!(all(&q("^ab", REGEX), "ab\nxab\nab"), vec![(0, 2), (7, 9)]);
    assert_eq!(all(&q("x*", REGEX), "axxb x"), vec![(1, 3), (5, 6)]);
    assert_eq!(all(&q("\\d+", REGEX), "a1 22 333"), vec![(1, 2), (3, 5), (6, 9)]);
}

#[test]
fn matches_land_on_character_boundaries() {
    let t = "héllo wörld WÖRLD ö";
    for (s, e) in all(&q("ö", PLAIN), t) {
        assert!(t.is_char_boundary(s) && t.is_char_boundary(e), "{s}..{e}");
        assert_eq!(t[s..e].to_lowercase(), "ö");
    }
    assert_eq!(all(&q("ö", PLAIN), t).len(), 3);
    // An empty match past a wide character steps a whole character.
    assert_eq!(all(&q("(?:)", REGEX), "öö"), vec![]);
}

#[test]
fn the_search_stops_at_its_room() {
    let m = q("a", PLAIN);
    let mut out = Vec::new();
    assert_eq!(m.find_all("aaaa", 0, &mut out, 2, &go()), Ended::Filled);
    assert_eq!(out.len(), 2);
    let e = entry(1, &[(Slot::Title, "aaa"), (Slot::Out, "aaa")]);
    let mut hits = Vec::new();
    assert_eq!(search_entry(&m, &e, &mut hits, 4, &go()), Ended::Filled);
    assert_eq!(hits.len(), 4);
    assert_eq!(hits[3], Hit { field: 1, range: 0..1 });
    let mut hits = Vec::new();
    assert_eq!(search_entry(&m, &e, &mut hits, 7, &go()), Ended::Done);
    assert_eq!(hits.len(), 6);
}

#[test]
fn a_title_the_input_holds_is_counted_once() {
    let mut e =
        entry(1, &[(Slot::Title, "cargo test -p relay"), (Slot::Input, "{\"command\":\"cargo test -p relay\"}"), (Slot::Out, "ok")]);
    e.skip = Some((1, 12..31));
    let mut hits = Vec::new();
    search_entry(&q("cargo", PLAIN), &e, &mut hits, usize::MAX, &go());
    assert_eq!(hits, vec![Hit { field: 0, range: 0..5 }]);
    let mut hits = Vec::new();
    search_entry(&q("command", PLAIN), &e, &mut hits, usize::MAX, &go());
    assert_eq!(hits, vec![Hit { field: 1, range: 2..9 }]);
}

#[test]
fn an_entry_that_grew_is_searched_from_its_last_line_and_finds_what_a_whole_search_finds() {
    let m = q("delta", PLAIN);
    let old = entry(7, &[(Slot::Body, "alpha delta\ngamma de")]);
    let new = entry(7, &[(Slot::Body, "alpha delta\ngamma delta delta\nepsilon delta")]);
    let mut was = Vec::new();
    search_entry(&m, &old, &mut was, usize::MAX, &go());
    assert_eq!(was.len(), 1);
    let (mut again, mut whole) = (Vec::new(), Vec::new());
    let (full, read) = search_again(&m, &old, &was, &new, &mut again, usize::MAX, &go());
    search_entry(&m, &new, &mut whole, usize::MAX, &go());
    assert_eq!(full, Ended::Done);
    assert_eq!(again, whole);
    assert_eq!(again.len(), 4);
    // Read from the old last line's start: not the first line again.
    assert_eq!(read, new.fields[0].1.len() - "alpha delta\n".len());
}

#[test]
fn a_word_the_stream_cut_is_judged_again_whole() {
    let m = q("foo", WORD);
    let old = entry(1, &[(Slot::Body, "x foo")]);
    let new = entry(1, &[(Slot::Body, "x foobar")]);
    let mut was = Vec::new();
    search_entry(&m, &old, &mut was, usize::MAX, &go());
    assert_eq!(was.len(), 1);
    let mut again = Vec::new();
    search_again(&m, &old, &was, &new, &mut again, usize::MAX, &go());
    assert!(again.is_empty(), "{again:?}");
}

#[test]
fn a_regex_entry_that_grew_is_searched_whole() {
    let m = q("a\\s+b", REGEX);
    let old = entry(1, &[(Slot::Body, "x\ny a")]);
    let new = entry(1, &[(Slot::Body, "x\ny a\nb")]);
    let mut was = Vec::new();
    search_entry(&m, &old, &mut was, usize::MAX, &go());
    let mut again = Vec::new();
    let (_, read) = search_again(&m, &old, &was, &new, &mut again, usize::MAX, &go());
    assert_eq!(read, new.fields[0].1.len());
    assert_eq!(again, vec![Hit { field: 0, range: 4..7 }]);
}

#[test]
fn the_same_strings_keep_their_matches_unread() {
    let m = q("o", PLAIN);
    let (title, out) = ("foo", "a body long enough to be kept on the heap: bob");
    let old = entry(1, &[(Slot::Title, title), (Slot::Out, out)]);
    let new = Entry { id: 1, fields: old.fields.clone(), skip: None };
    assert!(old.same(&new));
    // Equal long text in another allocation is not the same string (it is
    // not read to know); a short one, kept inline, is known by its text.
    assert!(!old.same(&entry(1, &[(Slot::Title, title), (Slot::Out, out)])));
    let short = |t: &str| entry(1, &[(Slot::Title, title), (Slot::Out, t)]);
    assert!(short("bob").same(&short("bob")));
    assert!(!short("bob").same(&short("bib")));
    let mut was = Vec::new();
    search_entry(&m, &old, &mut was, usize::MAX, &go());
    let mut again = Vec::new();
    let (_, read) = search_again(&m, &old, &was, &new, &mut again, usize::MAX, &go());
    assert_eq!((read, again), (0, was));
}

fn hits(per: &[usize]) -> Hits {
    let mut h = Hits {
        per: per.iter().map(|&n| Found::Done((0..n as u32).map(|k| Hit { field: 0, range: k * 4..k * 4 + 2 }).collect())).collect(),
        ..Default::default()
    };
    h.recount();
    h
}

#[test]
fn steps_go_round_both_ways_over_entries_with_none() {
    let h = hits(&[0, 2, 0, 1, 0]);
    assert_eq!(h.total, 3);
    assert_eq!(h.first_from(0, 0), Some((1, 0)));
    assert_eq!(h.step((1, 0), true, false), Some((1, 1)));
    assert_eq!(h.step((1, 1), true, false), Some((3, 0)));
    assert_eq!(h.step((3, 0), true, false), Some((1, 0)), "round the end");
    assert_eq!(h.step((1, 0), true, true), Some((3, 0)), "round the start");
    assert_eq!(h.step((3, 0), true, true), Some((1, 1)));
    assert_eq!([(1, 0), (1, 1), (3, 0)].map(|at| h.ordinal(at)), [0, 1, 2]);
    // From a place no hit is at (its hit went): the next is the one there.
    assert_eq!(h.step((1, 1), false, false), Some((1, 1)));
    assert_eq!(h.step((1, 1), false, true), Some((1, 0)));
    assert_eq!(h.step((2, 0), false, true), Some((1, 1)));
    assert_eq!(hits(&[0, 0]).step((0, 0), false, false), None);
    // One entry's matches go round to its own first and last.
    let one = hits(&[0, 2]);
    assert_eq!(one.step((1, 1), true, false), Some((1, 0)));
    assert_eq!(one.step((1, 0), true, true), Some((1, 1)));
}

#[test]
fn a_mark_is_found_again_by_its_place_in_its_entry() {
    let h = hits(&[3]);
    let corpus = vec![Arc::new(entry(9, &[(Slot::Body, "aa  aa  aa")]))];
    let m = h.mark(&corpus, (0, 2)).expect("a mark");
    assert_eq!((m.id, m.field, m.start), (9, 0, 8));
    assert_eq!(h.locate(0, m), Ok((0, 2)));
    assert_eq!(h.locate(0, super::Mark { start: 5, ..m }), Err((0, 2)));
}

#[test]
fn the_count_reads_as_the_bar_says_it() {
    let ok = compile("x", PLAIN);
    assert_eq!(status(&ok, 17, false, false, Some(2), false).as_ref(), "3 of 17");
    assert_eq!(status(&ok, 17, false, false, None, false).as_ref(), "? of 17");
    assert_eq!(status(&ok, 10_000, true, false, Some(0), false).as_ref(), "1 of 10000+");
    assert_eq!(status(&ok, 0, false, false, None, false).as_ref(), "No results");
    assert_eq!(status(&ok, 0, false, false, None, true).as_ref(), "Searching…");
    // Its time out: with nothing found, it says it stopped; with some, the
    // count is a bound.
    assert_eq!(status(&ok, 0, true, true, None, false).as_ref(), "No results · stopped early");
    assert_eq!(status(&ok, 37, true, true, Some(0), false).as_ref(), "1 of 37+");
    assert_eq!(status(&ok, 0, true, true, None, true).as_ref(), "Searching…");
    assert_eq!(status(&compile("(", REGEX), 0, false, false, None, false).as_ref(), "Invalid regex");
    assert_eq!(status(&compile("", PLAIN), 0, false, false, None, false).as_ref(), "");
}

/// A changed entry shows only the matches it still has until it is
/// searched again: a grown field keeps those before its old last line (the
/// last one may have run on: `foo` is `foobar` now); a replaced field, or a
/// regex's changed field, none.
#[test]
fn a_changed_entry_keeps_only_the_matches_it_still_has() {
    let m = q("foo", WORD);
    let old = entry(1, &[(Slot::Body, "foo one\nthe word foo"), (Slot::Out, "foo")]);
    let mut was = Vec::new();
    search_entry(&m, &old, &mut was, usize::MAX, &go());
    assert_eq!(was.len(), 3);
    // The out field the same (short: known by its text), all of its matches.
    let grown = entry(1, &[(Slot::Body, "foo one\nthe word foobar"), (Slot::Out, "foo")]);
    assert_eq!(still_valid(&m, &old, &was, &grown), vec![was[0].clone(), was[2].clone()]);
    let replaced = entry(1, &[(Slot::Body, "bar one\nthe word bar")]);
    assert!(still_valid(&m, &old, &was, &replaced).is_empty());
    let r = q("fo+", REGEX);
    let mut was = Vec::new();
    search_entry(&r, &old, &mut was, usize::MAX, &go());
    let grown = entry(1, &[(Slot::Body, "foo one\nthe word foobar")]);
    assert!(still_valid(&r, &old, &was, &grown).is_empty(), "a regex may cross a line end: none kept");
}

/// A query past [`MAX_QUERY`] is refused, said as such.
#[test]
fn a_query_past_the_bound_is_refused() {
    assert!(matches!(compile(&"a".repeat(MAX_QUERY + 1), PLAIN), Query::Long));
    assert!(matches!(compile(&"(".repeat(MAX_QUERY + 1), REGEX), Query::Long), "before it is parsed");
    assert!(matches!(compile(&"a".repeat(MAX_QUERY), PLAIN), Query::Ok(_)));
    assert_eq!(status(&Query::Long, 0, false, false, None, false).as_ref(), "Query too long");
    assert_eq!(status(&Query::Compiling, 0, false, false, None, true).as_ref(), "Searching…");
}

/// A cancelled search stops at its next try; one whose time is up stops
/// there too (`Spent`); a search in time ends.
#[test]
fn a_search_stops_at_a_cancel_or_its_time() {
    let stop = AtomicBool::new(true);
    let mut out = Vec::new();
    assert_eq!(q("a", PLAIN).find_all("aaaa", 0, &mut out, usize::MAX, &Budget::new(&stop)), Ended::Cancelled);
    assert!(out.is_empty());
    let late = Budget::until(&NO, std::time::Instant::now());
    assert_eq!(q("a", PLAIN).find_all("aaaa", 0, &mut out, usize::MAX, &late), Ended::Spent);
    assert!(out.is_empty());
    let e = entry(1, &[(Slot::Body, "aaaa")]);
    let mut hits = Vec::new();
    assert_eq!(search_entry(&q("a", PLAIN), &e, &mut hits, usize::MAX, &late), Ended::Spent);
    assert_eq!(search_entry(&q("a", PLAIN), &e, &mut hits, usize::MAX, &go()), Ended::Done);
    assert_eq!(hits.len(), 4);
}

// Round 4 (Shady #157 R3): what a search says of how much it covered.

/// A call titled `title`, its input holding the title (its matches there
/// the title's, counted once), its output `out`.
fn call(title: &str, out: &str) -> Entry {
    let input = format!("{{\"command\":\"{title}\"}}");
    let mut e = entry(1, &[(Slot::Title, title), (Slot::Input, &input), (Slot::Out, out)]);
    e.skip = Some((1, 12..12 + title.len() as u32));
    e
}

/// R3-P2-01: the input's copies of the title's matches are not counted,
/// and take no room. With room 2, `echo qq`'s title match and its
/// output's first; two title matches passed over in the input, the room
/// of 3 reaches the output too.
#[test]
fn matches_not_counted_take_no_room() {
    let m = q("qq", PLAIN);
    let mut hits = Vec::new();
    assert_eq!(search_entry(&m, &call("echo qq", "qq out qq"), &mut hits, 2, &go()), Ended::Filled);
    assert_eq!(hits, vec![Hit { field: 0, range: 5..7 }, Hit { field: 2, range: 0..2 }]);
    let e = call("echo qq qq", "qq out qq");
    let mut hits = Vec::new();
    assert_eq!(search_entry(&m, &e, &mut hits, 3, &go()), Ended::Filled);
    assert_eq!(hits, vec![Hit { field: 0, range: 5..7 }, Hit { field: 0, range: 8..10 }, Hit { field: 2, range: 0..2 }]);
    let mut hits = Vec::new();
    assert_eq!(search_entry(&m, &e, &mut hits, 5, &go()), Ended::Done);
    assert_eq!(hits.len(), 4);
}

/// R3-P2-02: a field kept whole (the same string) whose matches the room
/// cuts is not all searched: filled, not done. Its title and input
/// changed (the same length: the input's title where it was), its output
/// the same string, nine matches: room for five.
#[test]
fn a_kept_field_the_room_cuts_is_filled_not_done() {
    let m = q("qq", PLAIN);
    let old = call("echo done", "qqqqqqqqqqqqqqqqqq");
    let mut was = Vec::new();
    assert_eq!(search_entry(&m, &old, &mut was, usize::MAX, &go()), Ended::Done);
    assert_eq!(was.len(), 9);
    let mut new = call("echo more", "");
    new.fields[2].1 = old.fields[2].1.clone();
    assert_eq!(new.skip, old.skip);
    let mut out = Vec::new();
    let (end, _) = search_again(&m, &old, &was, &new, &mut out, 5, &go());
    assert_eq!((end, out.as_slice()), (Ended::Filled, &was[..5]));
    let mut out = Vec::new();
    let (end, read) = search_again(&m, &old, &was, &new, &mut out, 9, &go());
    assert_eq!((end, out.as_slice()), (Ended::Done, &was[..]), "room for all nine: done");
    assert_eq!(read, new.fields[0].1.len() + new.fields[1].1.len(), "the output not read");
}

/// Whatever the room, a search that says it filled it holds that many
/// matches, the first of all of them, and one that says it is done holds
/// all of them: searched whole, and again from what it was (the same; an
/// append to its output; its title and input changed, its output kept).
#[test]
fn a_search_says_filled_only_when_full_and_done_only_when_whole() {
    let m = q("qq", PLAIN);
    let old = call("echo qq", "qq out qq\nqq on");
    let mut was = Vec::new();
    search_entry(&m, &old, &mut was, usize::MAX, &go());
    let with_out = |title: &str, out: SharedString| {
        let mut e = call(title, "");
        e.fields[2].1 = out;
        e
    };
    let news = [
        Entry { id: 1, fields: old.fields.clone(), skip: old.skip.clone() },
        with_out("echo qq", format!("{}, qq\nand qq", old.fields[2].1).into()),
        with_out("echo zz", old.fields[2].1.clone()),
        call("echo qq qq", "qq out qq\nqq on"),
    ];
    for (k, new) in news.iter().enumerate() {
        let mut whole = Vec::new();
        assert_eq!(search_entry(&m, new, &mut whole, usize::MAX, &go()), Ended::Done);
        for room in 1..=whole.len() + 1 {
            let mut a = Vec::new();
            let ea = search_entry(&m, new, &mut a, room, &go());
            let mut b = Vec::new();
            let (eb, _) = search_again(&m, &old, &was, new, &mut b, room, &go());
            for (how, end, out) in [("whole", ea, &a), ("again", eb, &b)] {
                match end {
                    Ended::Filled => assert_eq!(Some(&out[..]), whole.get(..room), "{k} {how}, room {room}: filled, the first {room}"),
                    Ended::Done => assert_eq!(out, &whole, "{k} {how}, room {room}: done, all of them"),
                    other => panic!("{k} {how}, room {room}: {other:?}"),
                }
            }
        }
    }
}
