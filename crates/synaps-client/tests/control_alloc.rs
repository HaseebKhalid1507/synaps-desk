//! App control's resources on the desk (§1.7, §6 family 5), as the
//! allocator counts them (bytes requested): the control state of a desk
//! never switched on holds nothing; the replay table at its cap of 2,112
//! entries fits its 640 KiB, each holding the largest receipt (D2a-4's:
//! ids, `already_open` and an attach pending); and expiry gives all of it
//! back. Counted per thread, so the harness's own allocations never count.

use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;
use std::sync::Arc;
use std::time::Instant;

use cards_spec::control::frame::DaemonLife;
use cards_spec::control::{BootTag, Clock, DeskId, ENTRIES_MAX, ENTRY_MS, GrantId, Op, PaneId, RequestId, TabId, Target, WindowId};
use serde_json::Map;
use synaps_client::control::audit::Audit;
use synaps_client::control::table::{Arrival, Attach, Ids, Is, Receipt, Table};
use synaps_client::control::{Desk, Fences};

thread_local! {
    /// Bytes this thread holds: other threads (the harness's) never count.
    static MINE: Cell<isize> = const { Cell::new(0) };
}

fn count(n: isize) {
    let _ = MINE.try_with(|m| m.set(m.get() + n));
}

struct Counting;

// SAFETY: each call is the system allocator's, as asked; the count is a
// side note.
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, l: Layout) -> *mut u8 {
        // SAFETY: as the caller of `alloc` promises.
        let p = unsafe { System.alloc(l) };
        if !p.is_null() {
            count(l.size() as isize);
        }
        p
    }

    unsafe fn alloc_zeroed(&self, l: Layout) -> *mut u8 {
        // SAFETY: as the caller of `alloc_zeroed` promises.
        let p = unsafe { System.alloc_zeroed(l) };
        if !p.is_null() {
            count(l.size() as isize);
        }
        p
    }

    unsafe fn dealloc(&self, p: *mut u8, l: Layout) {
        // SAFETY: as the caller of `dealloc` promises.
        unsafe { System.dealloc(p, l) };
        count(-(l.size() as isize));
    }

    unsafe fn realloc(&self, p: *mut u8, l: Layout, new: usize) -> *mut u8 {
        // SAFETY: as the caller of `realloc` promises.
        let q = unsafe { System.realloc(p, l, new) };
        if !q.is_null() {
            count(new as isize - l.size() as isize);
        }
        q
    }
}

#[global_allocator]
static ALLOC: Counting = Counting;

fn live() -> usize {
    MINE.with(|m| m.get()).max(0) as usize
}

/// The table filled to its cap with entries as the door makes them, each
/// Committed with the largest receipt, then expired: what it held at the
/// cap.
fn cycle(before: usize) -> usize {
    let w1 = WindowId::new(1).unwrap();
    let g = GrantId::mint([1; 8]);
    let op = Op::of("pane.split", &Map::new(), None, &Target::default());
    let id = RequestId::mint(Clock { boot: BootTag::parse("9c41d2e0").unwrap(), ms: 5_000 }, [0xff; 16]);
    let mut t = Table::new();
    assert_eq!(t.arrive(0, &id, op, w1, g, Some(g), 5_000), Arrival::Run);
    let both = Ids::new(PaneId::new(u64::MAX), TabId::new(u64::MAX));
    let r = Receipt { rev: u64::MAX, target: both, ids: both, already_open: true, attach: Attach::Pending(u64::MAX) };
    t.settle(&id, Is::Committed(r));
    let e = *t.get(&id).unwrap();
    t.fill(ENTRIES_MAX - 1, e);
    assert_eq!(t.len(), ENTRIES_MAX);
    let held = live().saturating_sub(before);
    t.expire(ENTRY_MS);
    assert!(t.is_empty(), "every entry expired by H + 2 minutes");
    held
}

#[test]
fn the_desks_control_state_is_nothing_until_used_and_bounded_at_its_cap() {
    // Once through first: whatever the code under test sets up once and
    // keeps (a lazy static) is the process's, not the table's.
    let _ = cycle(live());
    // Never switched on: the table, the ring and the desk's state hold
    // nothing on the heap.
    let fences = Arc::new(Fences::new());
    let life = DaemonLife { boot_id: String::new(), generation: 1, pid: 1 };
    let base = Instant::now();
    let me = DeskId::mint([1; 16]);
    let before = live();
    let table = Table::new();
    let audit = Audit::new();
    let desk = Desk::new(me, life, fences.clone(), base);
    let held = (desk.any(), desk.table().len(), desk.audit().len(), table.len(), audit.len());
    assert_eq!(live(), before, "never enabled: no allocation");
    assert_eq!(held, (false, 0, 0, 0, 0));
    drop((table, audit, desk));

    // The table at its cap, then expired: all of it back.
    let before = live();
    let held = cycle(before);
    assert!(held <= 640 * 1024, "{held} B");
    assert_eq!(live(), before, "expired: all of it back");
    // Printed last: a captured line is an allocation of its own.
    println!("replay table at its cap of {ENTRIES_MAX}: {held} B requested");
}
