//! The PDF helper's counting allocator (file-viewer `p3-pdf-spike.md`
//! §3.1): the desk's global allocator, a pass-through until the helper
//! branch turns counting on. Accounting with an early refusal, not a
//! ceiling: it sees requested Rust allocations only, not mappings, stacks
//! or the system allocator's overhead (`RLIMIT_AS` is the Linux ceiling).
//!
//! Counting starts at the top of the helper branch, so the few blocks std
//! allocated before it are never charged; their frees are credited
//! saturating, which can only undercount by those bytes.

use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering::Relaxed};

use crate::pdf_proto::ALLOC_MARKER;

pub(crate) struct Counting {
    on: AtomicBool,
    cur: AtomicUsize,
    peak: AtomicUsize,
    /// 0: no cap.
    cap: AtomicUsize,
    refused: AtomicUsize,
    /// Where the first refusal's marker goes (stderr); -1: nowhere.
    marker_fd: i32,
}

/// The desk's allocator. In the test binary it isn't the global allocator
/// (the heap tests' counting one is), so its cap has no effect there.
#[cfg_attr(not(test), global_allocator)]
pub(crate) static GLOBAL: Counting = Counting::new(2);

impl Counting {
    pub(crate) const fn new(marker_fd: i32) -> Self {
        Counting {
            on: AtomicBool::new(false),
            cur: AtomicUsize::new(0),
            peak: AtomicUsize::new(0),
            cap: AtomicUsize::new(0),
            refused: AtomicUsize::new(0),
            marker_fd,
        }
    }

    /// Counting on: the helper branch, first thing. The desk never calls it.
    pub(crate) fn start(&self) {
        self.on.store(true, Relaxed);
    }

    pub(crate) fn set_cap(&self, bytes: usize) {
        self.cap.store(bytes, Relaxed);
    }

    #[cfg(test)]
    pub(crate) fn now(&self) -> usize {
        self.cur.load(Relaxed)
    }

    #[cfg(test)]
    pub(crate) fn peak(&self) -> usize {
        self.peak.load(Relaxed)
    }

    #[cfg(test)]
    pub(crate) fn refused(&self) -> usize {
        self.refused.load(Relaxed)
    }

    /// Charge `by` bytes; false, with nothing charged, past the cap or on
    /// overflow.
    fn charge(&self, by: usize) -> bool {
        let cap = self.cap.load(Relaxed);
        let mut cur = self.cur.load(Relaxed);
        loop {
            let next = match cur.checked_add(by) {
                Some(n) if cap == 0 || n <= cap => n,
                _ => {
                    self.refuse(by);
                    return false;
                }
            };
            match self.cur.compare_exchange_weak(cur, next, Relaxed, Relaxed) {
                Ok(_) => {
                    self.peak.fetch_max(next, Relaxed);
                    return true;
                }
                Err(now) => cur = now,
            }
        }
    }

    fn credit(&self, by: usize) {
        let _ = self.cur.try_update(Relaxed, Relaxed, |c| Some(c.saturating_sub(by)));
    }

    /// The first refusal leaves a marker, written with no allocation.
    fn refuse(&self, by: usize) {
        if self.refused.fetch_add(1, Relaxed) != 0 || self.marker_fd < 0 {
            return;
        }
        let mut b = [0u8; 64];
        b[..ALLOC_MARKER.len()].copy_from_slice(ALLOC_MARKER);
        let mut n = ALLOC_MARKER.len();
        let mut digits = [0u8; 20];
        let mut k = 0;
        let mut v = by;
        loop {
            digits[k] = b'0' + (v % 10) as u8;
            k += 1;
            v /= 10;
            if v == 0 {
                break;
            }
        }
        while k > 0 {
            k -= 1;
            b[n] = digits[k];
            n += 1;
        }
        b[n] = b'\n';
        // SAFETY: a stack buffer of n + 1 initialised bytes.
        #[cfg(unix)]
        unsafe {
            libc::write(self.marker_fd, b.as_ptr().cast(), n + 1)
        };
    }
}

// SAFETY: every block comes from `System` with the caller's layout; the
// counts are bookkeeping only.
//
// Each method is out of line (G7): this is the whole desk's allocator, and
// thin LTO inlined it, counting and all, into every allocation and free in
// every crate the desk links: 4.2 MB of the 10.5 MB the feature added to
// the release desk. Now a call per allocation, as without LTO; render time
// on the G6 set unchanged (#243).
unsafe impl GlobalAlloc for Counting {
    #[inline(never)]
    unsafe fn alloc(&self, l: Layout) -> *mut u8 {
        if !self.on.load(Relaxed) {
            return unsafe { System.alloc(l) };
        }
        if !self.charge(l.size()) {
            return std::ptr::null_mut();
        }
        let p = unsafe { System.alloc(l) };
        if p.is_null() {
            self.credit(l.size());
        }
        p
    }

    #[inline(never)]
    unsafe fn alloc_zeroed(&self, l: Layout) -> *mut u8 {
        if !self.on.load(Relaxed) {
            return unsafe { System.alloc_zeroed(l) };
        }
        if !self.charge(l.size()) {
            return std::ptr::null_mut();
        }
        let p = unsafe { System.alloc_zeroed(l) };
        if p.is_null() {
            self.credit(l.size());
        }
        p
    }

    #[inline(never)]
    unsafe fn dealloc(&self, p: *mut u8, l: Layout) {
        unsafe { System.dealloc(p, l) };
        if self.on.load(Relaxed) {
            self.credit(l.size());
        }
    }

    /// The new block is charged whole while the old one still exists (a
    /// moving realloc holds both), and the old one credited after.
    #[inline(never)]
    unsafe fn realloc(&self, p: *mut u8, l: Layout, n: usize) -> *mut u8 {
        if !self.on.load(Relaxed) {
            return unsafe { System.realloc(p, l, n) };
        }
        if !self.charge(n) {
            return std::ptr::null_mut();
        }
        let q = unsafe { System.realloc(p, l, n) };
        if q.is_null() {
            self.credit(n);
        } else {
            self.credit(l.size());
        }
        q
    }
}

#[cfg(test)]
#[path = "pdf_alloc_tests.rs"]
mod tests;
