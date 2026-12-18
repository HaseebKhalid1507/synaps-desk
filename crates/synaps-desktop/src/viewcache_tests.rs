//! The view-state budget ([`super::ViewCache`]): a view reserved before it
//! is built and settled after; shared per version; room made off screen
//! first, then by downgrading highlighting, on screen too; refused past
//! that; a late preparation dropped; nine panes of an 8 MiB newline-dense
//! file within the cap.

use std::collections::HashSet;
use std::ops::Range;

use super::*;
use crate::filetext::{self, Layout, Prepared};

fn key(n: u64) -> ViewKey {
    ViewKey { source: SourceId::of(n), raw: false }
}

fn rust(lines: usize) -> String {
    (0..lines).map(|i| format!("fn f{i}() {{}} // {i}\n")).collect()
}

fn prepared(text: &str, l: &Layout) -> Prepared {
    filetext::prepare("/w/a.rs", text, l, &|| false)
}

/// What the cache charges is what its views, its extras and its pins hold.
fn books(c: &ViewCache) {
    let building: usize = c.building.values().map(|b| b.reserved).sum();
    assert_eq!(c.held(), c.keys().iter().map(|k| c.bytes_of(*k).unwrap()).sum::<usize>() + c.extra_bytes() + c.pinned() + building);
    assert!(c.held() <= c.cap);
}

#[test]
fn a_view_is_reserved_built_once_and_shared() {
    let mut c = ViewCache::with_cap(1 << 20);
    let text = "a\nb\nc";
    let mut built = 0;
    let a = c.layout(key(1), Layout::estimate(text.len()), || {
        built += 1;
        Layout::whole(text)
    });
    let b = c.layout(key(1), Layout::estimate(text.len()), || {
        built += 1;
        Layout::whole(text)
    });
    assert_eq!(built, 1, "one version, one layout, whatever shows it");
    assert!(Arc::ptr_eq(&a.unwrap(), &b.unwrap()));
    assert_eq!(c.len(), 1);
    // Raw is another view of the same source.
    assert!(c.layout(ViewKey { raw: true, ..key(1) }, 64, || Layout::whole(text)).is_some());
    assert_eq!(c.len(), 2);
    books(&c);
    assert!(c.peak() >= c.held());
    // The language index's resident bytes out of the window's budget.
    assert_eq!(ViewCache::default().cap, FILE_VIEW_STATE_BYTES - filetext::INDEX_BYTES);
}

#[test]
fn off_screen_views_go_first_least_recently_used() {
    let text = "x\n".repeat(64 * 100);
    let one = std::mem::size_of::<Entry>() + Layout::estimate(text.len());
    let mut c = ViewCache::with_cap(4 * one);
    for n in 1..=3 {
        c.layout(key(n), Layout::estimate(text.len()), || Layout::whole(&text)).unwrap();
    }
    // Room for three views and not a fourth's reservation.
    c.cap = c.held() + one - 1;
    c.layout(key(1), 0, || unreachable!());
    c.set_shown(HashSet::from([key(2)]));
    // Room for a fourth: 3 is off screen and least recently used.
    c.layout(key(4), Layout::estimate(text.len()), || Layout::whole(&text)).unwrap();
    assert_eq!(c.keys(), [key(1), key(2), key(4)]);
    books(&c);
    // On screen, all of them, and none highlighted: refused, none evicted.
    c.set_shown(HashSet::from([key(1), key(2), key(4)]));
    assert!(c.layout(key(5), Layout::estimate(text.len()), || Layout::whole(&text)).is_none());
    assert_eq!((c.keys(), c.refused), (vec![key(1), key(2), key(4)], 1));
    books(&c);
}

#[test]
fn highlighting_is_kept_until_room_downgrades_it_on_screen_too() {
    let text = rust(600);
    let l = Layout::whole(&text);
    let p = prepared(&text, &l);
    let lay = std::mem::size_of::<Entry>() + l.bytes();
    // Room for two layouts and one preparation.
    let mut c = ViewCache::with_cap(2 * lay + p.bytes() + 64);
    for n in [1, 2] {
        c.layout(key(n), l.bytes(), || l.clone()).unwrap();
    }
    c.set_shown(HashSet::from([key(1), key(2)]));
    // A preparation not asked for is dropped.
    assert!(!c.ready(key(1), p.clone()));
    assert!(c.pend(key(1), p.bytes()));
    assert!(matches!(c.hl(key(1)), Some(Hl::Pending)));
    assert_eq!(c.bytes_of(key(1)), Some(lay + p.bytes()), "its estimate reserved while it runs");
    books(&c);
    assert!(c.ready(key(1), p.clone()));
    assert!(matches!(c.hl(key(1)), Some(Hl::Ready(_))));
    books(&c);
    // The second's preparation: room from the first's, on screen or not.
    assert!(c.pend(key(2), p.bytes()));
    assert!(c.ready(key(2), p.clone()));
    assert!(matches!(c.hl(key(1)), Some(Hl::Plain)), "downgraded: plain");
    assert!(matches!(c.hl(key(2)), Some(Hl::Ready(_))));
    books(&c);
    // A late landing for a view let go of: dropped.
    c.retain(|k| *k != key(2));
    assert!(!c.ready(key(2), p.clone()));
    assert_eq!(c.keys(), [key(1)]);
    books(&c);
    // A preparation with no language: plain, nothing held.
    c.layout(key(3), l.bytes(), || l.clone()).unwrap();
    assert!(c.pend(key(3), 64));
    let none = filetext::prepare("/w/a.txt", &text, &l, &|| false);
    assert!(c.ready(key(3), none));
    assert!(matches!(c.hl(key(3)), Some(Hl::Plain)));
    assert!(!c.pend(key(3), 64));
    assert!(matches!(c.hl(key(3)), Some(Hl::Plain)), "asked again only once let go");
    books(&c);
}

/// A job's tones of the rows around those on screen: held as the view's
/// window (charged), replaced by the next (its room the old one's); a
/// late job's (from a preparation the view no longer has, or for a view
/// let go of) dropped.
#[test]
fn a_window_of_tones_is_held_until_the_next_lands() {
    let text = rust(2000);
    let l = Layout::whole(&text);
    let lay = std::mem::size_of::<Entry>() + l.bytes();
    let mut c = ViewCache::with_cap(8 << 20);
    c.layout(key(1), l.bytes(), || l.clone()).unwrap();
    assert!(c.prepared(key(1)).is_none() && c.window(key(1), 7).is_none(), "not prepared: no tones");
    assert!(c.pend(key(1), 1 << 20));
    c.ready(key(1), prepared(&text, &l));
    let p = c.prepared(key(1)).unwrap();
    let make = |want: Range<usize>| filetext::highlight(&p, &l, &text, want);
    let want = filetext::margin(0..40, l.rows());
    assert_eq!(want, 0..240);
    let tones = make(want.clone());
    let first = tones_bytes(&tones);
    assert!(c.store_tones(key(1), 7, &p, want, tones));
    let (r, t) = c.window(key(1), 7).unwrap();
    assert_eq!((r.clone(), t.len()), (0..240, 240));
    assert_eq!(t[0].first().map(|x| x.1), Some(crate::filetext::Tone::Keyword));
    assert_eq!(c.bytes_of(key(1)), Some(lay + p.bytes() + first));
    assert!(covers(&r, &(150..190)) && covers(&r, &(0..240)) && !covers(&r, &(230..270)) && !covers(&(10..240), &(0..5)));
    books(&c);
    // Past it: the next window, its room the old one's.
    let next = filetext::margin(230..270, l.rows());
    assert_eq!(next, 30..470);
    let tones = make(next.clone());
    let second = tones_bytes(&tones);
    assert!(c.store_tones(key(1), 7, &p, next, tones));
    assert_eq!(c.window(key(1), 7).unwrap().0, 30..470);
    assert_eq!(c.bytes_of(key(1)), Some(lay + p.bytes() + second));
    books(&c);
    // From a preparation it no longer has, or for a view let go of: dropped.
    let other = Arc::new(prepared(&text, &l));
    assert!(!c.store_tones(key(1), 7, &other, 0..10, make(0..10)));
    assert_eq!(c.window(key(1), 7).unwrap().0, 30..470);
    assert!(Arc::ptr_eq(&c.held_layout(key(1)).unwrap(), &c.layout(key(1), 0, || unreachable!()).unwrap()));
    c.retain(|_| false);
    assert!(!c.store_tones(key(1), 7, &p, 0..10, make(0..10)));
    assert!(c.held_layout(key(1)).is_none());
    assert_eq!(c.held(), 0);
}

/// Tones with no room but what their own view's highlighting holds (or
/// not even then): refused, the view plain (no job asks again), nothing
/// charged.
#[test]
fn tones_with_no_room_are_refused_and_the_view_is_plain() {
    let text = rust(600);
    let l = Layout::whole(&text);
    let lay = std::mem::size_of::<Entry>() + l.bytes();
    let pb = prepared(&text, &l).bytes();
    for rows in [0..10, 0..240] {
        let mut c = ViewCache::with_cap(lay + pb + 64);
        c.layout(key(1), l.bytes(), || l.clone()).unwrap();
        c.set_shown(HashSet::from([key(1)]));
        assert!(c.pend(key(1), pb));
        assert!(c.ready(key(1), prepared(&text, &l)));
        let p = c.prepared(key(1)).unwrap();
        let tones = filetext::highlight(&p, &l, &text, rows.clone());
        let tb = tones_bytes(&tones);
        assert!(tb > 64 && (tb <= pb + 64) == (rows.end == 10), "{rows:?}: {tb} B of {pb}");
        assert!(!c.store_tones(key(1), 7, &p, rows.clone(), tones));
        assert!(matches!(c.hl(key(1)), Some(Hl::Plain)));
        assert_eq!((c.held(), c.refused, c.window(key(1), 7).is_none()), (lay, 1, true), "{rows:?}");
        books(&c);
    }
}

/// Room for a view's tones is made from the others' highlighting first,
/// its own last.
#[test]
fn room_for_tones_is_made_from_the_others_first() {
    let text = rust(600);
    let l = Layout::whole(&text);
    let lay = std::mem::size_of::<Entry>() + l.bytes();
    let p0 = prepared(&text, &l);
    let (pb, tb) = (p0.bytes(), tones_bytes(&filetext::highlight(&p0, &l, &text, 0..240)));
    // Room for the tones only once the other's highlighting goes.
    let mut c = ViewCache::with_cap(2 * lay + 2 * pb + tb - 1);
    for n in [1, 2] {
        c.layout(key(n), l.bytes(), || l.clone()).unwrap();
    }
    c.set_shown(HashSet::from([key(1), key(2)]));
    for n in [2, 1] {
        assert!(c.pend(key(n), pb));
        assert!(c.ready(key(n), prepared(&text, &l)));
    }
    let p = c.prepared(key(1)).unwrap();
    let tones = filetext::highlight(&p, &l, &text, 0..240);
    assert!(c.store_tones(key(1), 7, &p, 0..240, tones));
    assert!(matches!(c.hl(key(2)), Some(Hl::Plain)), "the other's let go");
    assert!(matches!(c.hl(key(1)), Some(Hl::Ready(_))) && c.window(key(1), 7).is_some());
    books(&c);
}

/// A preparation landing with no room for it: refused, plain, its
/// reservation given back.
#[test]
fn a_preparation_landing_with_no_room_is_refused() {
    let text = rust(600);
    let l = Layout::whole(&text);
    let lay = std::mem::size_of::<Entry>() + l.bytes();
    // Room for its reservation, and then for an empty view's entry.
    let slack = std::mem::size_of::<Entry>().next_multiple_of(64);
    let mut c = ViewCache::with_cap(lay + slack);
    c.layout(key(1), l.bytes(), || l.clone()).unwrap();
    c.set_shown(HashSet::from([key(1)]));
    assert!(c.pend(key(1), slack));
    assert_eq!(c.held(), lay + slack);
    assert!(c.ready(key(1), prepared(&text, &l)));
    assert!(matches!(c.hl(key(1)), Some(Hl::Plain)));
    assert_eq!((c.held(), c.refused), (lay, 1));
    // A view plain while its job was pending: its reservation given back.
    c.layout(key(2), 0, || Layout::whole("")).unwrap();
    let mut c = ViewCache::with_cap(1 << 20);
    c.layout(key(1), l.bytes(), || l.clone()).unwrap();
    assert!(c.pend(key(1), 1000));
    c.plain(key(1));
    assert_eq!(c.bytes_of(key(1)), Some(lay), "given back");
    books(&c);
}

/// What a window's tones hold is what [`tones_bytes`] says (the heap's
/// own count).
#[test]
fn tones_hold_what_they_are_charged() {
    crate::heap::mine();
    // Perl's grammar (no other test's: its regexes' caches this thread's
    // alone).
    let text = rust(600);
    let l = Layout::whole(&text);
    let p = filetext::prepare("/w/a.pl", &text, &l, &|| false);
    // The process's one-time tables (a scope's tone) made first: a test
    // run alone (nextest) makes them here.
    drop(filetext::highlight(&p, &l, &text, 0..600));
    for want in [0..0, 0..1, 0..240, 100..600] {
        let before = crate::heap::here();
        let tones = filetext::highlight(&p, &l, &text, want.clone());
        let held = (crate::heap::here() - before) as usize;
        assert_eq!(tones_bytes(&tones), WINDOW_SLOT + std::mem::size_of_val(&tones) + held, "{want:?}");
    }
}

/// Each tab showing a view keeps a window of its own (two panes far apart
/// in one version both stay covered: nothing more to ask, R178-02), each
/// charged; a closed tab's goes, given back; plain, none.
#[test]
fn each_tab_keeps_its_own_window_until_it_closes() {
    let text = rust(3000);
    let l = Layout::whole(&text);
    let mut c = ViewCache::with_cap(64 << 20);
    c.layout(key(1), l.bytes(), || l.clone()).unwrap();
    assert!(c.pend(key(1), 1 << 20));
    assert!(c.ready(key(1), prepared(&text, &l)));
    let lay = c.held();
    let p = c.prepared(key(1)).unwrap();
    let (top, far) = (0..250, 1800..2250);
    let (a, b) = (filetext::highlight(&p, &l, &text, top.clone()), filetext::highlight(&p, &l, &text, far.clone()));
    let (ab, bb) = (tones_bytes(&a), tones_bytes(&b));
    assert!(c.store_tones(key(1), 1, &p, top.clone(), a));
    assert!(c.store_tones(key(1), 2, &p, far.clone(), b));
    // Both held, each its own tab's.
    assert_eq!(c.window(key(1), 1).unwrap().0, top);
    assert_eq!(c.window(key(1), 2).unwrap().0, far);
    assert!(c.window(key(1), 3).is_none());
    assert_eq!(c.held(), lay + ab + bb);
    assert!(covers(&c.window(key(1), 1).unwrap().0, &(10..60)) && covers(&c.window(key(1), 2).unwrap().0, &(1900..1950)));
    books(&c);
    // Tab 2 closed: its window given back; tab 1's stays.
    c.keep_tabs(|t| t != 2);
    assert!(c.window(key(1), 2).is_none() && c.window(key(1), 1).is_some());
    assert_eq!(c.held(), lay + ab);
    books(&c);
    // Plain: no window at all.
    c.plain(key(1));
    assert!(c.window(key(1), 1).is_none());
    books(&c);
}

/// §7.1's gate: nine panes of an 8 MiB newline-dense file share one
/// view, within [`FILE_VIEW_STATE_BYTES`] (the index: 512 KiB).
#[test]
fn nine_panes_of_an_8_mib_newline_file_hold_one_view_within_the_cap() {
    let text = "\n".repeat(8 << 20);
    let mut c = ViewCache::default();
    let mut built = 0;
    for _pane in 0..9 {
        c.layout(key(1), Layout::estimate(text.len()), || {
            built += 1;
            Layout::whole(&text)
        })
        .unwrap();
    }
    c.set_shown(HashSet::from([key(1)]));
    eprintln!("VIEWSTATE nine panes of 8 MiB of newlines: {} B held, {} B at peak (cap {})", c.held(), c.peak(), FILE_VIEW_STATE_BYTES);
    assert_eq!(built, 1);
    assert!(c.peak() <= (512 << 10) + 4096, "{}", c.peak());
    books(&c);
}

/// §9.1: a preparation's estimate is reserved before its job is queued;
/// with no room for it (nothing to evict or downgrade), it's refused and
/// the view is plain: nothing queued, nothing reserved.
#[test]
fn a_preparation_with_no_room_is_refused_before_it_runs() {
    let text = rust(300);
    let l = Layout::whole(&text);
    let lay = std::mem::size_of::<Entry>() + l.bytes();
    let mut c = ViewCache::with_cap(lay + 100);
    c.layout(key(1), l.bytes(), || l.clone()).unwrap();
    c.set_shown(HashSet::from([key(1)]));
    assert!(!c.pend(key(1), 101), "no room");
    assert!(matches!(c.hl(key(1)), Some(Hl::Plain)));
    assert_eq!((c.held(), c.refused), (lay, 1), "nothing reserved");
    assert!(!c.ready(key(1), prepared(&text, &l)), "a late landing: dropped");
    books(&c);
    // Room for it: reserved, then settled to what it holds.
    let mut c = ViewCache::with_cap(8 << 20);
    c.layout(key(1), l.bytes(), || l.clone()).unwrap();
    let est = Prepared::estimate(l.lines(), l.run_count());
    assert!(c.pend(key(1), est));
    assert_eq!(c.held(), lay + est);
    let p = prepared(&text, &l);
    let bytes = p.bytes();
    assert!(bytes <= est, "the estimate is never below it");
    assert!(c.ready(key(1), p));
    assert_eq!(c.held(), lay + bytes);
    books(&c);
}

/// A row's tones are its window's, by its place in the window; a row
/// outside it has none (drawn plain until the next window lands).
#[test]
fn a_rows_tones_are_its_windows() {
    let t = |n: usize| vec![(0..n, crate::filetext::Tone::Keyword)];
    let window: (Range<usize>, Tones) = (100..103, Arc::new(vec![t(1), t(2), t(3)]));
    assert_eq!(row_tones(Some(&window), 100), &t(1)[..]);
    assert_eq!(row_tones(Some(&window), 102), &t(3)[..]);
    assert!(row_tones(Some(&window), 99).is_empty() && row_tones(Some(&window), 103).is_empty() && row_tones(None, 100).is_empty());
}

/// R178-01: a view plain for want of room says so (its caption: refused,
/// or downgraded to make room for another); one plain by what it is
/// (another reason: no language, over the cap) doesn't.
#[test]
fn a_view_plain_for_want_of_room_says_so() {
    let text = rust(600);
    let l = Layout::whole(&text);
    let lay = std::mem::size_of::<Entry>() + l.bytes();
    let pb = prepared(&text, &l).bytes();
    // Its preparation refused: no room.
    let mut c = ViewCache::with_cap(lay + pb / 2);
    c.layout(key(1), l.bytes(), || l.clone()).unwrap();
    assert!(!c.pend(key(1), pb));
    assert!(matches!(c.hl(key(1)), Some(Hl::Plain)) && c.no_room(key(1)));
    // Plain by what it is: not for room.
    let mut c = ViewCache::with_cap(4 * (lay + pb));
    c.layout(key(2), l.bytes(), || l.clone()).unwrap();
    c.plain(key(2));
    assert!(!c.no_room(key(2)));
    // Downgraded to make room for another's: it says so; the other doesn't.
    let mut c = ViewCache::with_cap(2 * lay + pb + pb / 2);
    for k in [key(3), key(4)] {
        c.layout(k, l.bytes(), || l.clone()).unwrap();
    }
    c.set_shown(HashSet::from([key(3), key(4)]));
    assert!(c.pend(key(3), pb) && c.ready(key(3), prepared(&text, &l)));
    assert!(c.pend(key(4), pb), "room made from 3's");
    assert!(c.no_room(key(3)) && !c.no_room(key(4)));
    // Its tones refused: it says so.
    let mut c = ViewCache::with_cap(lay + pb + 64);
    c.layout(key(5), l.bytes(), || l.clone()).unwrap();
    c.set_shown(HashSet::from([key(5)]));
    assert!(c.pend(key(5), pb) && c.ready(key(5), prepared(&text, &l)));
    let p = c.prepared(key(5)).unwrap();
    let tones = filetext::highlight(&p, &l, &text, 0..240);
    assert!(!c.store_tones(key(5), 1, &p, 0..240, tones));
    assert!(c.no_room(key(5)));
    books(&c);
}

/// Off-screen views go strictly least recently used first: eight, used in
/// a shuffled order, then a new one each time evicts the next in it.
#[test]
fn evictions_follow_the_order_views_were_last_used() {
    let text = "x\n".repeat(64 * 10);
    let one = std::mem::size_of::<Entry>() + Layout::estimate(text.len());
    let mut c = ViewCache::with_cap(64 * one);
    for n in 1..=8 {
        c.layout(key(n), Layout::estimate(text.len()), || Layout::whole(&text)).unwrap();
    }
    let order = [5, 2, 8, 1, 7, 3, 6, 4];
    for n in order {
        c.layout(key(n), 0, || unreachable!());
    }
    c.cap = c.held() + one - 1;
    for (k, gone) in order.iter().enumerate() {
        let fresh = 100 + k as u64;
        c.layout(key(fresh), Layout::estimate(text.len()), || Layout::whole(&text)).unwrap();
        assert!(!c.keys().contains(&key(*gone)), "{gone} next: {:?}", c.keys());
        assert_eq!(c.keys().len(), 8);
    }
    books(&c);
}

/// R178-10: a preparation that declined its version (a line too long):
/// plain, too complex (its caption says so), never no room; a version
/// plain by what it is (no language) is neither; one highlighted, neither.
#[test]
fn a_declined_preparation_is_plain_and_too_complex() {
    let mut c = ViewCache::with_cap(8 << 20);
    let cases = [
        ("/w/a.rs", format!("// {}\n", "x".repeat(filetext::HL_LINE_MAX)), true),
        ("/w/a.txt", "plain\n".to_string(), false),
        ("/w/a.rs", "fn a() {}\n".to_string(), false),
    ];
    for (n, (path, text, declined)) in cases.into_iter().enumerate() {
        let k = key(n as u64 + 1);
        let l = Layout::whole(&text);
        c.layout(k, Layout::estimate(text.len()), || l.clone()).unwrap();
        let p = filetext::prepare(path, &text, &l, &|| false);
        assert_eq!(p.declined(), declined, "{path}");
        assert!(c.pend(k, Prepared::estimate(l.lines(), l.run_count())));
        assert!(c.ready(k, p));
        assert_eq!((c.too_complex(k), c.no_room(k)), (declined, false), "{path}");
        assert_eq!(matches!(c.hl(k), Some(Hl::Plain)), n < 2, "{path}");
        books(&c);
    }
    assert!(!c.too_complex(key(9)), "none held");
}

// ── P1c: what's made beside the views (a Changes body, a diff) ──────────

fn whole(n: u64) -> Whole {
    Whole { source: SourceId::of(n), bytes: (0, 10), numbered: false }
}

fn diff_of(n: u64) -> Extra {
    Extra::Diff(whole(n), whole(n + 1))
}

fn a_diff() -> Got {
    Got::Diff(Arc::new(crate::diff::Diff { hunks: vec![crate::diff::Hunk { old: 0..1, new: 0..2 }], block: false }))
}

/// An extra is asked for once, its estimate reserved (with its slot);
/// pending until its job lands; settled at what it holds; a second landing
/// (a late job's) changes nothing.
#[test]
fn an_extra_is_reserved_once_and_settled_when_it_lands() {
    let mut c = ViewCache::with_cap(1 << 20);
    let x = diff_of(1);
    assert!(c.extra(x).is_none() && !c.pending(x));
    assert!(c.ask(x, 1000));
    assert_eq!(c.held(), EXTRA_SLOT + 1000);
    assert!(!c.ask(x, 1000), "held: not asked again");
    assert_eq!(c.held(), EXTRA_SLOT + 1000);
    assert!(matches!(c.extra(x), Some(Got::Pending)) && c.pending(x));
    assert!(c.got(x, a_diff(), 300));
    assert_eq!((c.held(), c.extras()), (EXTRA_SLOT + 300, 1));
    assert!(matches!(c.extra(x), Some(Got::Diff(d)) if d.hunks.len() == 1));
    assert!(!c.pending(x));
    assert!(!c.got(x, a_diff(), 300), "landed already");
    assert_eq!(c.held(), EXTRA_SLOT + 300);
    assert!(c.peak() >= EXTRA_SLOT + 1000);
    // Made without a job (a projection's change): kept at once.
    let y = diff_of(5);
    assert!(c.put(y, a_diff(), 200));
    assert!(matches!(c.peek(y), Some(Got::Diff(_))));
    assert_eq!(c.held(), 2 * EXTRA_SLOT + 500);
}

/// A late job lands on nothing: what it was for was let go of meanwhile
/// (no tab draws it), its reservation with it.
#[test]
fn a_late_extra_lands_on_nothing() {
    let mut c = ViewCache::with_cap(1 << 20);
    let (x, y) = (diff_of(1), diff_of(3));
    assert!(c.ask(x, 1000) && c.ask(y, 500));
    assert_eq!(c.retain_extras(|k| *k == y), 1);
    assert_eq!((c.held(), c.extras()), (EXTRA_SLOT + 500, 1));
    assert!(!c.got(x, a_diff(), 300), "dropped");
    assert_eq!((c.held(), c.extras()), (EXTRA_SLOT + 500, 1));
    assert!(c.extra(x).is_none() && c.peek(x).is_none());
    assert_eq!(c.retain_extras(|_| false), 1);
    assert_eq!((c.held(), c.extras()), (0, 0));
}

/// Room for an extra: off-screen views and extras first, least recently
/// used; then on-screen highlighting; then on-screen extras, each said
/// (no room) and not asked again while it's held. One over the whole
/// budget is refused before anything is let go of.
#[test]
fn room_for_an_extra_is_made_off_screen_first_then_on_screen_said() {
    let unit = EXTRA_SLOT + 1000;
    let mut c = ViewCache::with_cap(3 * unit);
    let (a, b, d) = (diff_of(1), diff_of(3), diff_of(5));
    assert!(c.ask(a, 1000) && c.ask(b, 1000) && c.ask(d, 1000));
    assert_eq!(c.held(), 3 * unit);
    // `a` on screen, then `b` used: `d` is the least recently used off it.
    c.set_shown_extras(HashSet::from([a]));
    c.extra(b);
    assert!(c.ask(diff_of(7), 1000));
    assert!(c.peek(d).is_none() && c.peek(b).is_some() && c.peek(a).is_some(), "the least recently used off screen went");
    assert!(c.ask(diff_of(9), 1000));
    assert!(c.peek(b).is_none() && c.peek(a).is_some());
    // Only on-screen ones left (and the two asked): `a` said no room, and
    // not asked again.
    c.set_shown_extras(HashSet::from([a, diff_of(7), diff_of(9)]));
    assert!(c.ask(diff_of(11), 1000));
    assert!(matches!(c.peek(a), Some(Got::NoRoom)), "{:?}", c.peek(a));
    assert!(!c.ask(a, 1000));
    assert!(c.held() <= c.cap);
    // Over the whole budget: refused, nothing else let go of.
    let before = (c.held(), c.extras());
    assert!(!c.ask(diff_of(13), 3 * unit));
    assert!(matches!(c.peek(diff_of(13)), Some(Got::NoRoom)) || c.peek(diff_of(13)).is_none());
    assert!(c.peek(diff_of(7)).is_some() && c.peek(diff_of(9)).is_some() && c.peek(diff_of(11)).is_some());
    assert!(c.held() <= before.0 + EXTRA_SLOT && c.extras() <= before.1 + 1);
}

/// Views and extras are one budget: whichever was used longest ago goes
/// first.
#[test]
fn views_and_extras_go_in_the_order_they_were_used() {
    let text = "x\n".repeat(64 * 100);
    let one = std::mem::size_of::<Entry>() + Layout::estimate(text.len());
    // What a view holds once built (less than it reserves).
    let mut m = ViewCache::with_cap(1 << 30);
    m.layout(key(1), Layout::estimate(text.len()), || Layout::whole(&text)).unwrap();
    let built = m.bytes_of(key(1)).unwrap();
    assert!(built < one);
    let unit = EXTRA_SLOT + 1000;
    // Room for a view, the extra, and one more view's reservation.
    let mut c = ViewCache::with_cap(built + unit + one);
    let x = diff_of(1);
    c.layout(key(1), Layout::estimate(text.len()), || Layout::whole(&text)).unwrap();
    assert!(c.ask(x, 1000));
    c.layout(key(2), Layout::estimate(text.len()), || Layout::whole(&text)).unwrap();
    // A third view: the oldest (view 1) goes, not the extra.
    c.layout(key(3), Layout::estimate(text.len()), || Layout::whole(&text)).unwrap();
    assert_eq!(c.keys().len(), 2);
    assert!(c.peek(x).is_some() && c.bytes_of(key(1)).is_none());
    // The views used since: the extra goes next.
    c.layout(key(2), Layout::estimate(text.len()), || unreachable!());
    c.layout(key(3), Layout::estimate(text.len()), || unreachable!());
    c.layout(key(4), Layout::estimate(text.len()), || Layout::whole(&text)).unwrap();
    assert!(c.peek(x).is_none(), "the extra was used longest ago");
    assert!(c.held() <= c.cap);
}

/// A job the work budget refused: its extra is said (no room), holding
/// only its slot; one not pending is left as it is.
#[test]
fn an_extra_whose_job_was_refused_says_no_room() {
    let mut c = ViewCache::with_cap(1 << 20);
    let x = diff_of(1);
    assert!(c.ask(x, 1000));
    c.no_room_extra(x);
    assert!(matches!(c.peek(x), Some(Got::NoRoom)));
    assert_eq!((c.held(), c.refused), (EXTRA_SLOT, 1));
    c.no_room_extra(x);
    c.no_room_extra(diff_of(3));
    assert_eq!((c.held(), c.refused, c.extras()), (EXTRA_SLOT, 1, 1));
    // Landing with no room: said, its reservation given back.
    let mut c = ViewCache::with_cap(EXTRA_SLOT + 1000);
    assert!(c.ask(x, 1000));
    assert!(!c.got(x, a_diff(), 5000));
    assert!(matches!(c.peek(x), Some(Got::NoRoom)));
    assert_eq!((c.held(), c.refused), (EXTRA_SLOT, 1));
}

/// An extra's sources: a diff's two, a body's input and the version it
/// followed (if any).
#[test]
fn an_extras_sources_are_what_its_made_from() {
    let s = |x: Extra| x.sources().collect::<Vec<_>>();
    let id = SourceId::of;
    assert_eq!(s(diff_of(1)), [id(1), id(2)]);
    assert_eq!(s(Extra::Body { input: id(7), prev: None, path: 0 }), [id(7)]);
    assert_eq!(s(Extra::Body { input: id(7), prev: Some(whole(3)), path: 0 }), [id(7), id(3)]);
    assert_eq!(FileJob::Make(diff_of(1)).view(), None);
    assert_eq!(FileJob::Prepare(key(1)).view(), Some(key(1)));
}

/// Each touch of an extra (asked, looked at) is its latest use; a refused
/// ask is counted; what a landed extra holds is given back whole when it
/// goes.
#[test]
fn an_extras_uses_refusals_and_bytes_are_kept_exactly() {
    let mut c = ViewCache::with_cap(1 << 20);
    let (a, b) = (diff_of(1), diff_of(3));
    assert!(c.ask(a, 100) && c.ask(b, 100));
    assert!(c.extras[&b].used > c.extras[&a].used, "asked later");
    c.extra(a);
    assert!(c.extras[&a].used > c.extras[&b].used, "looked at since");
    assert!(c.got(a, a_diff(), 300));
    assert_eq!(c.extras[&a].bytes, EXTRA_SLOT + 300);
    assert_eq!(c.retain_extras(|k| *k == b), 1);
    assert_eq!(c.held(), EXTRA_SLOT + 100, "all `a` held given back");
    assert_eq!(c.refused, 0);
    assert!(!c.ask(diff_of(5), 2 << 20));
    assert_eq!(c.refused, 1);
}

/// An extra said to have no room holds only its slot, and room is never
/// made by letting it go (it would be asked again): a new ask with no
/// other room is refused too.
#[test]
fn an_extra_said_no_room_keeps_its_slot() {
    let unit = EXTRA_SLOT + 1000;
    let mut c = ViewCache::with_cap(EXTRA_SLOT + unit - 1);
    let (a, b) = (diff_of(1), diff_of(3));
    assert!(!c.ask(a, 1 << 20));
    assert!(matches!(c.peek(a), Some(Got::NoRoom)));
    assert_eq!(c.held(), EXTRA_SLOT);
    assert!(!c.ask(b, 1000), "no room but `a`'s slot");
    assert!(matches!(c.peek(a), Some(Got::NoRoom)) && matches!(c.peek(b), Some(Got::NoRoom)));
    assert_eq!(c.held(), 2 * EXTRA_SLOT);
}

/// One extra let go of by its key: only it, and what it held given back;
/// one not held, nothing.
#[test]
fn an_extra_forgotten_is_only_it() {
    let mut c = ViewCache::with_cap(1 << 20);
    let (a, b) = (diff_of(1), diff_of(3));
    assert!(c.ask(a, 100) && c.ask(b, 200));
    c.forget(a);
    assert_eq!((c.extras(), c.held()), (1, EXTRA_SLOT + 200));
    assert!(c.peek(a).is_none() && c.peek(b).is_some());
    c.forget(a);
    assert_eq!((c.extras(), c.held()), (1, EXTRA_SLOT + 200));
}

// ── P1d: rendered views and their pins ───────────────────────────────────

/// A rendered view (P1d) is charged to its version's entry by tab: held
/// while it's rendered, given back when it's let go or its tab closes,
/// kept when its highlighting goes plain; none without a view to charge.
#[test]
fn a_rendered_view_is_charged_by_tab_and_goes_with_it() {
    let text = rust(60);
    let l = Layout::whole(&text);
    let mut c = ViewCache::with_cap(1 << 20);
    assert!(!c.render(key(1), 7, 100), "no view of it held");
    c.layout(key(1), l.bytes(), || l.clone()).unwrap();
    let lay = c.bytes_of(key(1)).unwrap();
    assert!(c.render(key(1), 7, 1000) && c.render(key(1), 8, 2000));
    assert!(c.rendered(key(1), 7) && c.rendered(key(1), 8) && !c.rendered(key(1), 9));
    assert_eq!(c.bytes_of(key(1)), Some(lay + 3000));
    books(&c);
    // Again for the same tab: its new estimate, not both.
    assert!(c.render(key(1), 7, 500));
    assert_eq!(c.bytes_of(key(1)), Some(lay + 2500));
    c.plain(key(1));
    assert_eq!(c.bytes_of(key(1)), Some(lay + 2500), "plain keeps what it renders");
    books(&c);
    c.unrender(key(1), 7);
    assert!(!c.rendered(key(1), 7));
    c.keep_tabs(|t| t != 8);
    assert!(!c.rendered(key(1), 8));
    assert_eq!(c.bytes_of(key(1)), Some(lay), "the tabs' views given back");
    books(&c);
}

/// Room on screen is made from rendered views first (Rendered → Source),
/// then from highlighting (§9.1); one that can't be made is refused.
#[test]
fn room_is_made_from_rendered_views_before_highlighting() {
    let text = rust(600);
    let l = Layout::whole(&text);
    let p = prepared(&text, &l);
    let lay = std::mem::size_of::<Entry>() + l.bytes();
    let mut c = ViewCache::with_cap(2 * lay + p.bytes() + 4096);
    c.layout(key(1), l.bytes(), || l.clone()).unwrap();
    assert!(c.pend(key(1), p.bytes()) && c.ready(key(1), p.clone()));
    assert!(c.render(key(1), 7, 4160));
    c.set_shown(HashSet::from([key(1), key(2)]));
    // A second view on screen: room from the rendered view, not the tones.
    c.layout(key(2), l.bytes(), || l.clone()).unwrap();
    assert!(!c.rendered(key(1), 7), "Rendered → Source first");
    assert!(matches!(c.hl(key(1)), Some(Hl::Ready(_))), "its highlighting kept");
    books(&c);
    // A plain view with a rendered view and no tones gives that up too.
    let mut c = ViewCache::with_cap(2 * lay + lay / 2);
    c.layout(key(1), l.bytes(), || l.clone()).unwrap();
    assert!(c.render(key(1), 7, lay) && matches!(c.hl(key(1)), Some(Hl::Unasked)));
    c.set_shown(HashSet::from([key(1), key(2)]));
    c.layout(key(2), l.bytes(), || l.clone()).expect("room from the rendered view");
    assert!(!c.rendered(key(1), 7));
    books(&c);
    // More than there is: refused, counted.
    let refused = c.refused;
    assert!(!c.render(key(2), 8, 1 << 30));
    assert_eq!(c.refused, refused + 1);
    assert!(!c.rendered(key(2), 8));
    books(&c);
}

/// A rendered view let go while its parse may run (R179-01) is pinned: its
/// charge kept, held apart from its version's entry (never evicted, never
/// let go with its tab) until the parse lands and it's unpinned.
#[test]
fn a_view_let_go_while_it_parses_stays_charged_until_unpinned() {
    let text = rust(60);
    let l = Layout::whole(&text);
    let mut c = ViewCache::with_cap(1 << 20);
    c.layout(key(1), l.bytes(), || l.clone()).unwrap();
    let lay = c.bytes_of(key(1)).unwrap();
    assert!(c.render(key(1), 7, 3000));
    let held = c.held();
    let pin = c.pin(key(1), 7);
    assert_eq!((pin, c.held(), c.bytes_of(key(1))), (3000, held, Some(lay)), "moved, not freed");
    assert!(!c.rendered(key(1), 7));
    books(&c);
    // Its tab closed, its version evicted: still charged.
    c.keep_tabs(|_| false);
    assert_eq!(c.retain(|_| false), 1);
    assert_eq!(c.held(), 3000);
    books(&c);
    // A view not rendered pins nothing.
    assert_eq!(c.pin(key(2), 7), 0);
    c.unpin(pin);
    assert_eq!(c.held(), 0);
    books(&c);
    // Room is never made from it: a view that needs it is refused.
    let mut c = ViewCache::with_cap(lay + 3000);
    c.layout(key(1), l.bytes(), || l.clone()).unwrap();
    assert!(c.render(key(1), 7, 3000));
    let pin = c.pin(key(1), 7);
    assert!(c.layout(key(2), l.bytes(), || l.clone()).is_some(), "room from the view, not the pin");
    assert!(c.bytes_of(key(1)).is_none() && c.held() == lay + 3000);
    c.set_shown(HashSet::from([key(2), key(3)]));
    assert!(c.layout(key(3), l.bytes(), || l.clone()).is_none(), "{} held", c.held());
    c.unpin(pin);
    books(&c);
}

/// A pinned charge goes back on its entry as its parse lands, evictable
/// as any rendered view's again; its entry gone meanwhile, it is given
/// back (R179-R2-01).
#[test]
fn a_pinned_charge_goes_back_on_its_entry_or_is_given_back() {
    let text = rust(60);
    let l = Layout::whole(&text);
    let mut c = ViewCache::with_cap(1 << 20);
    c.layout(key(1), l.bytes(), || l.clone()).unwrap();
    let lay = c.bytes_of(key(1)).unwrap();
    assert!(c.render(key(1), 7, 3000));
    let pin = c.pin(key(1), 7);
    assert!(c.unpin_into(key(1), 7, pin));
    assert!(c.rendered(key(1), 7));
    assert_eq!((c.pinned(), c.bytes_of(key(1)), c.held()), (0, Some(lay + 3000), lay + 3000));
    books(&c);
    // Its entry gone meanwhile: given back.
    let pin = c.pin(key(1), 7);
    assert_eq!(c.retain(|_| false), 1);
    assert!(!c.unpin_into(key(1), 7, pin));
    assert_eq!((c.held(), c.pinned()), (0, 0));
    books(&c);
}

// ── Rebase onto #180: one ledger, one ladder ─────────────────────────────

/// One ledger for views, extras and pins, and one ladder for room on
/// screen (Shady #179/#180, the rebase): a rendered view gives its room
/// first (Rendered → Source), then highlighting (→ plain), then, none of
/// those left, an extra on screen is said no room (P1c's last tier, not
/// skipped). A pin is never reached by any of it, and what's held is the
/// entries', the extras' and the pins' at every step.
#[test]
fn room_on_screen_goes_rendered_then_highlighting_then_extras_pins_untouched() {
    let text = rust(600);
    let l = Layout::whole(&text);
    let p = prepared(&text, &l);
    let mut c = ViewCache::with_cap(64 << 20);
    // A view let go while it parses: its charge pinned, its entry gone.
    c.layout(key(3), l.bytes(), || l.clone()).unwrap();
    assert!(c.render(key(3), 9, 5000));
    assert_eq!(c.pin(key(3), 9), 5000);
    assert_eq!(c.retain(|k| *k != key(3)), 1);
    // On screen: a rendered view (used longest ago), a highlighted one,
    // and an extra.
    c.layout(key(1), l.bytes(), || l.clone()).unwrap();
    assert!(c.render(key(1), 7, 4000));
    c.layout(key(2), l.bytes(), || l.clone()).unwrap();
    assert!(c.pend(key(2), p.bytes()) && c.ready(key(2), p.clone()));
    let x = diff_of(20);
    assert!(c.ask(x, 3000) && c.got(x, a_diff(), 3000));
    c.set_shown(HashSet::from([key(1), key(2)]));
    let mut shown = HashSet::from([x]);
    c.set_shown_extras(shown.clone());
    books(&c);
    c.set_cap(c.held());
    let full = |c: &ViewCache| c.cap - c.held();
    // 1. Room for one: the rendered view's, its tones kept.
    let y1 = diff_of(30);
    assert!(c.ask(y1, 4000 - EXTRA_SLOT));
    assert!(!c.rendered(key(1), 7), "Rendered → Source first");
    assert!(matches!(c.hl(key(2)), Some(Hl::Ready(_))), "highlighting kept");
    assert!(matches!(c.peek(x), Some(Got::Diff(_))), "the extra kept");
    assert_eq!(c.pinned(), 5000);
    books(&c);
    shown.insert(y1);
    c.set_shown_extras(shown.clone());
    // 2. Room for another: no rendered view left, highlighting goes plain.
    let y2 = diff_of(40);
    assert!(c.ask(y2, full(&c) + 1));
    assert!(matches!(c.hl(key(2)), Some(Hl::Plain)) && c.no_room(key(2)), "then highlighting");
    assert!(matches!(c.peek(x), Some(Got::Diff(_))), "the extra still kept");
    assert_eq!(c.pinned(), 5000);
    books(&c);
    shown.insert(y2);
    c.set_shown_extras(shown);
    // 3. Room again: none of those left, the extra on screen used longest
    // ago is said no room (not refused for want of a view to downgrade).
    let y3 = diff_of(50);
    let need = (full(&c) + 1).saturating_sub(EXTRA_SLOT);
    assert!(c.ask(y3, need), "on to the extras on screen");
    assert!(matches!(c.peek(x), Some(Got::NoRoom)), "{:?}", c.peek(x));
    assert!(c.peek(y1).is_some() && c.peek(y2).is_some() && c.keys() == vec![key(1), key(2)]);
    assert_eq!(c.pinned(), 5000, "the pin never reached");
    books(&c);
    // The pin given back: all of it accounted for.
    c.unpin(5000);
    books(&c);
}

/// Shady #205 R205-01: a retained output's layout is never built where
/// it's asked for. Asked, its view is reserved (its estimate) and its job
/// is the caller's to queue; asked again, it's pending; landed, it's held
/// at what it holds, its reservation settled; landing again, or once no
/// tab asks for it (its version let go of, its tab closed), it's dropped.
/// Refused for room (its view's, or its job's work), it's said, and asked
/// for again only once no tab shows it.
#[test]
fn a_cold_layout_is_reserved_built_elsewhere_and_lands_only_while_asked() {
    let text = format!("{}\n", "x".repeat(filetext::LINE_DRAW_MAX + 1)).repeat(40);
    let est = Layout::estimate_parted(text.len());
    let slot = std::mem::size_of::<Entry>();
    let mut c = ViewCache::with_cap(1 << 20);
    assert!(matches!(c.cold(key(1), est), Cold::Asked));
    assert_eq!((c.held(), c.len(), c.building(key(1)), c.unbuilt(key(1))), (slot + est, 0, true, Some(false)));
    books(&c);
    assert!(matches!(c.cold(key(1), est), Cold::Pending), "asked once");
    assert_eq!(c.held(), slot + est);
    let l = Layout::whole_parted(&text);
    let (rows, bytes) = (l.rows(), slot + l.bytes());
    assert!(bytes < slot + est, "settled to what it holds");
    assert!(c.built(key(1), l));
    assert_eq!((c.held(), c.bytes_of(key(1)), c.unbuilt(key(1)), c.building(key(1))), (bytes, Some(bytes), None, false));
    books(&c);
    let Cold::Held(held) = c.cold(key(1), est) else { panic!("held") };
    assert_eq!(held.rows(), rows);
    // Found: used now (the least recently used off screen go first).
    assert!(matches!(c.cold(key(4), est), Cold::Asked));
    assert!(c.built(key(4), Layout::whole_parted(&text)));
    let used = |c: &ViewCache, k: u64| c.entries[&key(k)].used;
    assert!(used(&c, 4) > used(&c, 1));
    assert!(matches!(c.cold(key(1), est), Cold::Held(_)));
    assert!(used(&c, 1) > used(&c, 4), "found: used");
    assert_eq!(c.retain(|k| *k != key(4)), 1);
    assert!(!c.built(key(1), Layout::whole_parted(&text)), "landed again: dropped");
    assert_eq!((c.held(), c.len()), (bytes, 1));

    // Late: its version let go of while it was built.
    assert!(matches!(c.cold(key(2), est), Cold::Asked));
    assert_eq!(c.retain_building(|k| *k != key(2), |_| true), 1);
    assert_eq!(c.held(), bytes, "its reservation with it");
    assert!(!c.built(key(2), Layout::whole_parted(&text)), "late: it lands on nothing");
    assert_eq!((c.held(), c.len(), c.unbuilt(key(2))), (bytes, 1, None));

    // Its job refused for work: said, its reservation given back, never
    // asked again while it's shown...
    assert!(matches!(c.cold(key(3), est), Cold::Asked));
    let refused = c.refused;
    c.no_room_to_build(key(3));
    c.no_room_to_build(key(3));
    assert_eq!((c.held(), c.unbuilt(key(3)), c.building(key(3)), c.refused), (bytes, Some(true), false, refused + 1));
    assert!(matches!(c.cold(key(3), est), Cold::NoRoom), "said, not asked again");
    assert!(!c.built(key(3), Layout::whole_parted(&text)), "refused: nothing of it lands");
    assert_eq!(c.retain_building(|_| true, |_| true), 0);
    // ...and once no tab shows it, asked for again; a pending one off
    // screen stays (its tab still holds it).
    assert_eq!(c.retain_building(|_| true, |_| false), 1);
    assert!(matches!(c.cold(key(3), est), Cold::Asked));
    assert_eq!(c.retain_building(|_| true, |_| false), 0);
    assert_eq!(c.held(), bytes + slot + est);
    books(&c);

    // No room for its view: said, nothing reserved; just room: asked.
    let mut small = ViewCache::with_cap(slot + est - 1);
    assert!(matches!(small.cold(key(1), est), Cold::NoRoom));
    assert_eq!((small.held(), small.unbuilt(key(1)), small.refused), (0, Some(true), 1));
    let mut exact = ViewCache::with_cap(slot + est);
    assert!(matches!(exact.cold(key(1), est), Cold::Asked));
    assert_eq!(exact.held(), exact.cap);
}
