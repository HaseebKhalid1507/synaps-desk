//! The view-state budget ([`super::ViewCache`]): a view reserved before it
//! is built and settled after; shared per version; room made off screen
//! first, then by downgrading highlighting, on screen too; refused past
//! that; a late preparation dropped; nine panes of an 8 MiB newline-dense
//! file within the cap.

use std::collections::HashSet;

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

/// What the cache charges is what its views hold.
fn books(c: &ViewCache) {
    assert_eq!(c.held(), c.keys().iter().map(|k| c.bytes_of(*k).unwrap()).sum::<usize>());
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
    assert_eq!(ViewCache::default().cap, FILE_VIEW_STATE_BYTES);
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

#[test]
fn the_rows_on_screen_are_highlighted_once_while_they_stay_in_the_window() {
    let text = rust(2000);
    let l = Layout::whole(&text);
    let mut c = ViewCache::with_cap(8 << 20);
    c.layout(key(1), l.bytes(), || l.clone()).unwrap();
    assert!(c.tones(key(1), 0..10, 0..210, |_, _| unreachable!()).is_none(), "not prepared: plain");
    assert!(c.pend(key(1), 1 << 20));
    c.ready(key(1), prepared(&text, &l));
    let made = std::cell::Cell::new(0);
    let tones = |c: &mut ViewCache, shown: Range<usize>| {
        let want = filetext::margin(shown.clone(), l.rows());
        c.tones(key(1), shown, want, |p, r| {
            made.set(made.get() + 1);
            filetext::highlight(p, &l, &text, r)
        })
    };
    let (r, t) = tones(&mut c, 0..40).unwrap();
    assert_eq!((r.clone(), t.len()), (0..240, 240));
    assert_eq!(t[0].first().map(|x| x.1), Some(crate::filetext::Tone::Keyword));
    tones(&mut c, 150..190).unwrap();
    assert_eq!(made.get(), 1, "inside the window: the same tones");
    let (r, _) = tones(&mut c, 230..270).unwrap();
    assert_eq!((r, made.get()), (30..470, 2), "past it: the window moves");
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
