use std::alloc::{GlobalAlloc, Layout};
use std::hint::black_box;

use super::*;

const K: usize = 1 << 10;

fn layout(n: usize) -> Layout {
    Layout::from_size_align(n, 8).unwrap()
}

/// A pipe for the refusal marker: (read end, write end).
fn pipe() -> (i32, i32) {
    let mut fds = [0; 2];
    // SAFETY: a two-int array.
    assert_eq!(unsafe { libc::pipe2(fds.as_mut_ptr(), libc::O_NONBLOCK | libc::O_CLOEXEC) }, 0);
    (fds[0], fds[1])
}

fn read_all(fd: i32) -> Vec<u8> {
    let mut b = vec![0u8; 4096];
    // SAFETY: reading into a buffer of its length.
    let n = unsafe { libc::read(fd, b.as_mut_ptr().cast(), b.len()) };
    b.truncate(n.max(0) as usize);
    b
}

#[test]
fn off_it_counts_nothing() {
    let a = Counting::new(-1);
    a.set_cap(1);
    unsafe {
        let p = black_box(a.alloc(black_box(layout(64 * K))));
        assert!(!p.is_null(), "no cap before start");
        let p = black_box(a.realloc(p, layout(64 * K), 128 * K));
        assert!(!p.is_null());
        a.dealloc(p, layout(128 * K));
        let z = black_box(a.alloc_zeroed(black_box(layout(64 * K))));
        assert!(!z.is_null());
        a.dealloc(z, layout(64 * K));
    }
    assert_eq!((a.now(), a.peak(), a.refused()), (0, 0, 0));
}

/// The spike's self-test (p3-pdf-spike.md §3.1), against an instance:
/// the cap, a refusal charges nothing, a refused realloc keeps the old
/// block, shrink credits, overflow is refused, and back to zero.
#[test]
fn the_cap_refuses_early_and_the_books_balance() {
    let (r, w) = pipe();
    let a = Counting::new(w);
    a.start();
    a.set_cap(1024 * K);
    unsafe {
        let p = black_box(a.alloc(black_box(layout(512 * K))));
        assert!(!p.is_null(), "512 KiB under a 1 MiB cap");
        assert_eq!(a.now(), 512 * K, "charged exactly");
        let x = black_box(a.alloc(black_box(layout(768 * K))));
        assert!(x.is_null(), "768 KiB more is refused");
        assert_eq!(a.now(), 512 * K, "a refusal charges nothing");
        assert_eq!(a.refused(), 1);
        assert_eq!(read_all(r), b"pdf-helper: heap cap refused 786432\n", "the first refusal's marker");
        let z = black_box(a.alloc_zeroed(black_box(layout(768 * K))));
        assert!(z.is_null(), "zeroed too");
        assert_eq!(a.refused(), 2);
        assert!(read_all(r).is_empty(), "one marker only");

        p.write(7);
        let q = black_box(a.realloc(p, layout(512 * K), black_box(600 * K)));
        assert!(q.is_null(), "512 -> 600 KiB: old + new would pass the cap");
        assert_eq!(*p, 7, "the old block survives a refused realloc");
        assert_eq!(a.now(), 512 * K);
        let c = black_box(a.realloc(p, layout(512 * K), black_box(256 * K)));
        assert!(!c.is_null() && *c == 7, "shrink succeeds");
        assert_eq!(a.now(), 256 * K, "and credits the difference");
        assert_eq!(a.peak(), 768 * K, "the shrink held both for a moment");
        let g = black_box(a.realloc(c, layout(256 * K), black_box(512 * K)));
        assert!(!g.is_null() && *g == 7, "grows within the cap");
        assert_eq!(a.now(), 512 * K);
        a.dealloc(g, layout(512 * K));
        assert_eq!(a.now(), 0, "back to zero");

        let z = black_box(a.alloc_zeroed(black_box(layout(64 * K))));
        assert!(!z.is_null() && *z == 0 && *z.add(64 * K - 1) == 0);
        assert_eq!(a.now(), 64 * K);
        a.dealloc(z, layout(64 * K));
    }
    assert_eq!(a.now(), 0);
    // SAFETY: closing the test's own pipe.
    unsafe {
        libc::close(r);
        libc::close(w);
    }
}

#[test]
fn overflow_is_refused_not_wrapped() {
    let a = Counting::new(-1);
    a.start();
    assert!(a.charge(usize::MAX - 10));
    assert!(!a.charge(black_box(100)), "no cap, but the sum overflows");
    assert_eq!(a.now(), usize::MAX - 10);
    assert_eq!(a.refused(), 1);
    a.credit(usize::MAX - 10);
    assert_eq!(a.now(), 0);
}

#[test]
fn the_cap_is_inclusive_and_zero_means_none() {
    let a = Counting::new(-1);
    a.start();
    a.set_cap(100);
    assert!(a.charge(100), "exactly the cap");
    assert!(!a.charge(1));
    a.credit(100);
    a.set_cap(0);
    assert!(a.charge(1 << 40), "0: no cap");
    assert_eq!(a.peak(), 1 << 40);
}

/// Blocks std allocated before counting started are freed uncharged: the
/// credit saturates, it never wraps.
#[test]
fn a_block_from_before_the_start_credits_saturating() {
    let a = Counting::new(-1);
    unsafe {
        let early = black_box(a.alloc(black_box(layout(64 * K))));
        a.start();
        let p = black_box(a.alloc(black_box(layout(K))));
        a.dealloc(early, layout(64 * K));
        assert_eq!(a.now(), 0, "saturated, not wrapped");
        a.dealloc(p, layout(K));
        assert_eq!(a.now(), 0);
    }
}

#[test]
fn a_failed_system_allocation_is_credited_back() {
    let a = Counting::new(-1);
    a.start();
    unsafe {
        // More than the address space: the system refuses, the count is undone.
        let p = black_box(a.alloc(black_box(Layout::from_size_align(isize::MAX as usize - 4096, 8).unwrap())));
        assert!(p.is_null());
        assert_eq!(a.now(), 0);
        assert_eq!(a.refused(), 0, "not the cap's refusal");
        let q = black_box(a.alloc_zeroed(black_box(Layout::from_size_align(isize::MAX as usize - 4096, 8).unwrap())));
        assert!(q.is_null());
        assert_eq!(a.now(), 0);
        let b = black_box(a.alloc(black_box(layout(K))));
        let c = black_box(a.realloc(b, layout(K), black_box(isize::MAX as usize - 4096)));
        assert!(c.is_null());
        assert_eq!(a.now(), K, "the old block is still charged");
        a.dealloc(b, layout(K));
        assert_eq!(a.now(), 0);
    }
}
