//! #102's counting allocator (`card_memory.rs`'s first), shared by the
//! tests that read the heap: each block is charged to an account, the
//! account of the thread that allocated it ([`mine`]; [`charging`] moves
//! a thread to another), and taken off that account wherever it is freed
//! ([`held`], [`held_by`]); and [`here`], what this thread allocated less
//! what it freed, whoever's. Each test binary uses what it reads.
//!
//! Only a thread that measures pays for it: one with an account of its own
//! ([`mine`], [`charging`]). Nothing is counted for any other thread, and
//! on a 64-bit target its blocks of alignment 8 or less are the system's
//! own, with no room before them ([`bare`]), so a whole test binary on this
//! allocator runs at about the system allocator's speed. A thread's [`here`]
//! counts from its first [`mine`]; account 0 holds nothing.
//!
//! A test may set aside, from [`made`], the reallocations whose call
//! stacks it names ([`set_aside`]): ones whose size the wall clock
//! decides, counted apart ([`aside`]). It names them by their frames'
//! function names, as `std::backtrace` writes them ([`frames`]): a debug
//! test build's, pinned to its dependencies' versions. Frames missing or
//! renamed (another version, a build without debug info) name nothing,
//! and the block is [`made`]'s.
#![allow(dead_code)]

use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;
use std::sync::atomic::{AtomicIsize, AtomicUsize, Ordering};

pub struct Counting;

/// The accounts: the bytes each holds. 0: the threads that took none,
/// never counted (no thread contends for it).
static HELD: [AtomicIsize; 64] = [const { AtomicIsize::new(0) }; 64];
static NEXT: AtomicUsize = AtomicUsize::new(1);

thread_local! {
    static ACCOUNT: Cell<usize> = const { Cell::new(0) };
    static HERE: Cell<isize> = const { Cell::new(0) };
    /// The most [`HERE`] was since [`rise`] began.
    static PEAK: Cell<isize> = const { Cell::new(0) };
    /// [`rise_strict`]: [`HERE`] counts each block allocated as a system
    /// allocator holds it ([`cost`]), and a block moved by a reallocation
    /// as its old and new at once.
    static STRICT: Cell<bool> = const { Cell::new(false) };
    /// [`made`]: the blocks this thread allocated while it measured, and
    /// their bytes, whatever was freed since.
    static MADE: Cell<(u64, u64)> = const { Cell::new((0, 0)) };
    /// [`set_aside`]: what names a reallocation set aside, by its call
    /// stack; [`aside`]: the blocks set aside, and their bytes.
    static ASIDE_IF: Cell<Option<Names>> = const { Cell::new(None) };
    static ASIDE: Cell<(u64, u64)> = const { Cell::new((0, 0)) };
}

/// What [`set_aside`] asks of a reallocation's call stack: whether its
/// frames ([`frames`], innermost first) are the ones it names.
pub type Names = fn(&[&str]) -> bool;

/// The least a reallocation [`set_aside`] reads the stack of: one smaller
/// is [`made`]'s without a look. (A frame histogram of gpui's, the one
/// set aside, starts at 16 KiB and grows at least twofold.)
pub const ASIDE_FROM: usize = 32 << 10;

/// One more block of `size` made on this thread, if it measures ([`made`]).
fn made_one(size: usize) {
    if ACCOUNT.get() != 0 {
        let (n, b) = MADE.get();
        MADE.set((n + 1, b + size as u64));
    }
}

/// One more block of `size` reallocated on this thread, if it measures:
/// [`made`]'s, or [`aside`]'s if its call stack is what [`set_aside`]
/// names.
fn remade_one(size: usize) {
    if ACCOUNT.get() != 0
        && size >= ASIDE_FROM
        && let Some(f) = ASIDE_IF.get()
        && looks(f)
    {
        let (n, b) = ASIDE.get();
        ASIDE.set((n + 1, b + size as u64));
        return;
    }
    made_one(size);
}

/// Whether `f` names this thread's call stack ([`frames`]). Read with the
/// thread's account off: what reading it allocates is no one's, and never
/// looked at again.
fn looks(f: Names) -> bool {
    let account = ACCOUNT.replace(0);
    let trace = std::backtrace::Backtrace::force_capture().to_string();
    let named = f(&frames(&trace));
    ACCOUNT.set(account);
    named
}

/// A call stack's functions, innermost first, as `std::backtrace` writes
/// them: each symbol's numbered line (`N: name`, an inlined one numbered
/// too), not where it is (`at file:line`). A frame without a symbol is
/// `<unknown>`.
pub fn frames(trace: &str) -> Vec<&str> {
    trace
        .lines()
        .filter_map(|l| {
            let (n, name) = l.trim_start().split_once(": ")?;
            (!n.is_empty() && n.bytes().all(|b| b.is_ascii_digit())).then_some(name)
        })
        .collect()
}

/// A block's account word with this bit: allocated strictly ([`STRICT`]).
const STRICT_BIT: usize = 1 << (usize::BITS - 1);

/// A block of `size` bytes as a system allocator holds it, at most: its
/// header and its rounding to 16 (glibc: an 8-byte header, 16-byte
/// granularity, 32 bytes at least; Windows' heaps alike), and from 128 KiB
/// its own pages (glibc maps one that large).
pub fn cost(size: usize) -> usize {
    if size >= 128 << 10 { (size + 16).next_multiple_of(4096) } else { (size + 16).next_multiple_of(16).max(32) }
}

/// What a block of `size` adds to [`HERE`]: [`cost`] if allocated strictly.
fn counted(size: usize, strict: bool) -> isize {
    (if strict { cost(size) } else { size }) as isize
}

/// A block of `l` and its account before it: the block's alignment (a
/// word at least) of room, the account at its start. None: too big.
pub fn outer(l: Layout) -> Option<(Layout, usize)> {
    let room = l.align().max(std::mem::size_of::<usize>());
    Some((Layout::from_size_align(l.size().checked_add(room)?, room).ok()?, room))
}

/// Whether blocks are split by their address ([`bare`]): 64-bit targets,
/// whose system blocks are 16-aligned (checked, [`opened`]).
const SPLIT: bool = cfg!(target_pointer_width = "64");

/// A block allocated on a thread that doesn't measure, of alignment 8 or
/// less, is bare: `l` asked of the system at 16, 16 bytes at least (its
/// fast path), and nothing before it. One with its account before it
/// starts 8 bytes past the system's 16-aligned block, so a block is bare
/// exactly when its address is a multiple of 16 ([`is_bare`]). None: too
/// big.
fn bare(l: Layout) -> Option<Layout> {
    Layout::from_size_align(l.size().max(16), 16).ok()
}

fn is_bare(p: *mut u8, l: Layout) -> bool {
    SPLIT && l.align() <= 8 && (p as usize).is_multiple_of(16)
}

/// `l`'s block: bare on a thread that doesn't measure ([`bare`]), else with
/// its account before it. `get` is the system's allocation.
unsafe fn open(l: Layout, get: impl FnOnce(Layout) -> *mut u8) -> *mut u8 {
    if SPLIT && l.align() <= 8 && ACCOUNT.get() == 0 {
        return bare(l).map_or(std::ptr::null_mut(), get);
    }
    let Some((o, room)) = outer(l) else { return std::ptr::null_mut() };
    unsafe { opened(get(o), l, room) }
}

/// `l`'s block at `base` (null: none), charged to this thread's account.
unsafe fn opened(base: *mut u8, l: Layout, room: usize) -> *mut u8 {
    if base.is_null() {
        return base;
    }
    // A block with its account must never read as bare: the system's
    // blocks are 16-aligned on every 64-bit target this builds for. If one
    // isn't, stop rather than free a block with the wrong layout later.
    if SPLIT && l.align() <= 8 && !(base as usize).is_multiple_of(16) {
        std::process::abort();
    }
    let account = ACCOUNT.get();
    let strict = account != 0 && STRICT.get();
    unsafe { (base as *mut usize).write(if strict { account | STRICT_BIT } else { account }) };
    if account != 0 {
        HELD[account].fetch_add(l.size() as isize, Ordering::Relaxed);
        HERE.set(HERE.get() + counted(l.size(), strict));
        PEAK.set(PEAK.get().max(HERE.get()));
    }
    made_one(l.size());
    if account != 0 {
        sites::made(account, unsafe { base.add(room) } as usize, l.size());
    }
    unsafe { base.add(room) }
}

/// `n` bytes allocated (less: freed) on this thread, for [`here`]: counted
/// only while it measures.
fn here_moves(n: isize) {
    if ACCOUNT.get() != 0 {
        HERE.set(HERE.get() + n);
        PEAK.set(PEAK.get().max(HERE.get()));
    }
}

unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, l: Layout) -> *mut u8 {
        unsafe { open(l, |o| System.alloc(o)) }
    }
    unsafe fn alloc_zeroed(&self, l: Layout) -> *mut u8 {
        unsafe { open(l, |o| System.alloc_zeroed(o)) }
    }
    unsafe fn dealloc(&self, p: *mut u8, l: Layout) {
        if is_bare(p, l) {
            here_moves(-(l.size() as isize));
            let b = bare(l).expect("a bare block's layout");
            return unsafe { System.dealloc(p, b) };
        }
        let (o, room) = outer(l).expect("a block allocated");
        let base = unsafe { p.sub(room) };
        let word = unsafe { (base as *const usize).read() };
        let account = word & !STRICT_BIT;
        if account != 0 {
            HELD[account].fetch_sub(l.size() as isize, Ordering::Relaxed);
            sites::freed(account, p as usize);
        }
        here_moves(-counted(l.size(), word & STRICT_BIT != 0));
        unsafe { System.dealloc(base, o) };
    }
    unsafe fn realloc(&self, p: *mut u8, l: Layout, size: usize) -> *mut u8 {
        // A bare block stays bare, at 16 (the system keeps its alignment).
        if is_bare(p, l) {
            let (Some(b), Some(grown)) = (bare(l), Layout::from_size_align(size, l.align()).ok().and_then(bare)) else {
                return std::ptr::null_mut();
            };
            let q = unsafe { System.realloc(p, b, grown.size()) };
            if !q.is_null() {
                here_moves(size as isize - l.size() as isize);
                remade_one(size);
            }
            return q;
        }
        let (o, room) = outer(l).expect("a block allocated");
        // The block it grows to, room added, must be a layout too: if not,
        // none, and `p` is left as it was.
        let Some((grown, _)) = Layout::from_size_align(size, l.align()).ok().and_then(outer) else {
            return std::ptr::null_mut();
        };
        let base = unsafe { p.sub(room) };
        let word = unsafe { (base as *const usize).read() };
        let account = word & !STRICT_BIT;
        let q = unsafe { System.realloc(base, o, grown.size()) };
        if q.is_null() {
            return q;
        }
        // Moved, it must still never read as bare ([`opened`]).
        if SPLIT && l.align() <= 8 && !(q as usize).is_multiple_of(16) {
            std::process::abort();
        }
        remade_one(size);
        // The block's account is the one it was allocated on, moved with it.
        if account != 0 {
            HELD[account].fetch_add(size as isize - l.size() as isize, Ordering::Relaxed);
            sites::freed(account, p as usize);
            sites::made(account, unsafe { q.add(room) } as usize, size);
        }
        if word & STRICT_BIT != 0 {
            // Strictly: copied, the new block before the old is freed.
            here_moves(counted(size, true));
            here_moves(-counted(l.size(), true));
        } else {
            here_moves(size as isize - l.size() as isize);
        }
        unsafe { q.add(room) }
    }
}

#[global_allocator]
pub static COUNTING: Counting = Counting;

/// This thread's own account, from now on (a test's first line).
pub fn mine() -> usize {
    let n = NEXT.fetch_add(1, Ordering::Relaxed);
    assert!(n < HELD.len(), "more tests than accounts");
    ACCOUNT.set(n);
    n
}

/// The bytes this thread's account holds: what it allocated (since
/// [`mine`]) and is not freed, wherever it is freed.
pub fn held() -> isize {
    HELD[ACCOUNT.get()].load(Ordering::Relaxed)
}

/// The bytes this thread allocated less those it freed, whoever's, while
/// it measured (since its first [`mine`]).
pub fn here() -> isize {
    HERE.get()
}

/// What `f` returned, and the most this thread's [`here`] rose above where
/// it was while `f` ran: the largest it held at once (it must measure:
/// [`mine`]).
pub fn rise<T>(f: impl FnOnce() -> T) -> (T, isize) {
    let base = HERE.get();
    PEAK.set(base);
    let out = f();
    (out, PEAK.get() - base)
}

/// [`rise`], counted strictly: each block allocated as the system holds
/// it ([`cost`]), and each reallocation as a copy (its old block and its
/// new at once). The peak a reservation must cover, metadata and moves
/// included.
pub fn rise_strict<T>(f: impl FnOnce() -> T) -> (T, isize) {
    let was = STRICT.replace(true);
    let out = rise(f);
    STRICT.set(was);
    out
}

/// The blocks this thread allocated while it measured (since its first
/// [`mine`]), each reallocation one more, and their bytes (a
/// reallocation's: its new size), whatever was freed since: not a balance,
/// a count of the allocator's work.
pub fn made() -> (u64, u64) {
    MADE.get()
}

/// From now on, a reallocation on this thread of [`ASIDE_FROM`] or more
/// whose call stack `f` names ([`frames`]) is set aside: counted in
/// [`aside`], not in [`made`]. Only for blocks whose size and moment the
/// wall clock decides, never the run: `f` names them by the functions
/// that make them, never by their size alone.
pub fn set_aside(f: Names) {
    ASIDE_IF.set(Some(f));
}

/// The reallocations set aside on this thread ([`set_aside`]), and their
/// bytes (each its new size), as [`made`] would have counted them.
pub fn aside() -> (u64, u64) {
    ASIDE.get()
}

/// The bytes account `a` holds.
pub fn held_by(a: usize) -> isize {
    HELD[a].load(Ordering::Relaxed)
}

/// From now on this thread's blocks are charged to account `a` (one
/// [`mine`] gave): the account it charged before.
pub fn charging(a: usize) -> usize {
    ACCOUNT.replace(a)
}

/// DIAGNOSTIC (never for merge): each block of the watched account, by the
/// call stack that made it; per measurement, the old blocks freed and the
/// new ones still held, by that stack.
pub mod sites {
    use std::cell::Cell;
    use std::collections::HashMap;
    use std::ffi::c_void;
    use std::sync::Mutex;
    use std::sync::atomic::{AtomicBool, AtomicU32, AtomicUsize, Ordering};

    pub static ON: AtomicBool = AtomicBool::new(false);
    pub static MEASURING: AtomicBool = AtomicBool::new(false);
    pub static WATCH: AtomicUsize = AtomicUsize::new(0);
    pub static EPOCH: AtomicU32 = AtomicU32::new(0);
    thread_local! {
        static BUSY: Cell<bool> = const { Cell::new(false) };
    }

    #[derive(Default)]
    pub struct State {
        live: HashMap<usize, (u32, u32, usize)>,
        ids: HashMap<Vec<usize>, u32>,
        pub stacks: Vec<Vec<usize>>,
        pub old_freed: HashMap<u32, (i64, i64)>,
        pub new_net: HashMap<u32, (i64, i64)>,
    }
    pub static STATE: Mutex<Option<State>> = Mutex::new(None);

    #[repr(C)]
    struct Ctx {
        _p: [u8; 0],
    }
    unsafe extern "C" {
        fn _Unwind_Backtrace(f: extern "C" fn(*mut Ctx, *mut c_void) -> i32, a: *mut c_void) -> i32;
        fn _Unwind_GetIP(c: *mut Ctx) -> usize;
    }
    const DEPTH: usize = 48;
    extern "C" fn step(c: *mut Ctx, a: *mut c_void) -> i32 {
        let st = unsafe { &mut *(a as *mut ([usize; DEPTH], usize)) };
        st.0[st.1] = unsafe { _Unwind_GetIP(c) };
        st.1 += 1;
        if st.1 < DEPTH { 0 } else { 5 }
    }

    fn with(f: impl FnOnce(&mut State)) {
        if BUSY.with(|b| b.replace(true)) {
            return;
        }
        let account = super::ACCOUNT.replace(0);
        if let Ok(mut g) = STATE.lock() {
            f(g.get_or_insert_with(Default::default));
        }
        super::ACCOUNT.set(account);
        BUSY.with(|b| b.set(false));
    }

    pub fn made(account: usize, p: usize, size: usize) {
        if !ON.load(Ordering::Relaxed) || account != WATCH.load(Ordering::Relaxed) || BUSY.with(Cell::get) {
            return;
        }
        let mut st = ([0usize; DEPTH], 0usize);
        unsafe { _Unwind_Backtrace(step, &mut st as *mut _ as *mut c_void) };
        with(|s| {
            let ips = st.0[..st.1].to_vec();
            let id = match s.ids.get(&ips) {
                Some(id) => *id,
                None => {
                    let id = s.stacks.len() as u32;
                    s.stacks.push(ips.clone());
                    s.ids.insert(ips, id);
                    id
                }
            };
            let ep = EPOCH.load(Ordering::Relaxed);
            s.live.insert(p, (id, ep, size));
            if MEASURING.load(Ordering::Relaxed) {
                let e = s.new_net.entry(id).or_default();
                e.0 += 1;
                e.1 += size as i64;
            }
        });
    }

    pub fn freed(account: usize, p: usize) {
        if !ON.load(Ordering::Relaxed) || account != WATCH.load(Ordering::Relaxed) {
            return;
        }
        with(|s| {
            if let Some((id, ep, size)) = s.live.remove(&p)
                && MEASURING.load(Ordering::Relaxed)
            {
                let (m, k) = if ep < EPOCH.load(Ordering::Relaxed) { (&mut s.old_freed, 1) } else { (&mut s.new_net, -1) };
                let e = m.entry(id).or_default();
                e.0 += k;
                e.1 += k * size as i64;
            }
        });
    }

    /// The measurement's tables, taken (the account off while it runs).
    pub fn take() -> (HashMap<u32, (i64, i64)>, HashMap<u32, (i64, i64)>, Vec<Vec<usize>>) {
        let mut out = Default::default();
        with(|s| out = (std::mem::take(&mut s.old_freed), std::mem::take(&mut s.new_net), s.stacks.clone()));
        out
    }
}
