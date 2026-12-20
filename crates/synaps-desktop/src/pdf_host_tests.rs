use std::io::Write;
use std::sync::mpsc;
use std::time::{Duration, Instant};

use super::*;
use crate::pdf_test_roles::{self as roles, config};

fn sup_with(cfg: Config) -> Supervisor {
    let strand = cfg.strand_after;
    Supervisor::new(cfg, Wake::new().unwrap(), Reaper::new(strand), Budget::new(1 << 40), Budget::new(1 << 40))
}

fn sup(role: &str) -> Supervisor {
    sup_with(config(role))
}

fn doc(id: u32, bytes: Vec<u8>) -> DocBytes {
    DocBytes { doc: id, gen_: 1, bytes: bytes.into() }
}

fn failure<T: std::fmt::Debug>(r: Result<T, PdfError>) -> Failure {
    match r {
        Err(PdfError::Helper { failure, .. }) => failure,
        other => panic!("not a helper failure: {other:?}"),
    }
}

fn wait_for(what: &str, limit: Duration, mut f: impl FnMut() -> bool) {
    let until = Instant::now() + limit;
    while !f() {
        assert!(Instant::now() < until, "timed out waiting for {what}");
        std::thread::sleep(Duration::from_millis(5));
    }
}

fn gone(pid: u32) -> bool {
    // Reaped (no entry) or a zombie nobody waits on yet.
    match std::fs::read_to_string(format!("/proc/{pid}/stat")) {
        Err(_) => true,
        Ok(s) => s.rsplit(')').next().and_then(|r| r.split_whitespace().next()) == Some("Z"),
    }
}

// ---- pure parts ----------------------------------------------------------------------------

fn hello_ok() -> HelloReply {
    HelloReply {
        version: 1,
        engine: 1,
        landlock_abi: 0,
        caps: proto::CAP_SECCOMP | proto::CAP_NPROC | proto::CAP_NO_NEW_PRIVS,
        fonts: 0,
        reserved: [0; 3],
        compat: proto::COMPAT,
        filter: 77,
    }
}

#[test]
fn hello_is_accepted_only_by_the_whole_matrix() {
    let a = Accept { mandatory: proto::CAP_SECCOMP | proto::CAP_NPROC | proto::CAP_NO_NEW_PRIVS, fonts: 0, filter: 77 };
    assert_eq!(accept_hello(&hello_ok(), &a), Ok(()));
    let row = |f: &dyn Fn(&mut HelloReply), a: &Accept| {
        let mut h = hello_ok();
        f(&mut h);
        accept_hello(&h, a)
    };
    assert_eq!(row(&|h| h.version = 2, &a), Err("version 2".into()));
    assert_eq!(row(&|h| h.engine = 0, &a), Err("engine 0".into()));
    assert_eq!(row(&|h| h.compat ^= 1, &a), Err("compat".into()));
    assert_eq!(row(&|h| h.caps |= 1 << 6, &a), Err("unknown caps 0x40".into()));
    assert_eq!(row(&|h| h.caps |= 1 << 31, &a), Err("unknown caps 0x80000000".into()));
    assert_eq!(row(&|h| h.caps &= !proto::CAP_NPROC, &a), Err("missing caps 0x20".into()));
    assert_eq!(row(&|h| h.caps &= !proto::CAP_NO_NEW_PRIVS, &a), Err("missing caps 0x8".into()));
    assert!(row(&|h| h.caps &= !proto::CAP_SECCOMP, &a).unwrap_err().starts_with("missing caps"));
    assert!(row(&|h| h.landlock_abi = 4, &a).unwrap_err().starts_with("Landlock ABI 4"), "an ABI with no Landlock cap");
    assert!(row(&|h| h.caps |= proto::CAP_LANDLOCK_FS, &a).unwrap_err().starts_with("Landlock ABI 0"), "a Landlock cap with no ABI");
    assert_eq!(row(&|h| (h.caps, h.landlock_abi) = (h.caps | proto::CAP_LANDLOCK_FS, 6), &a), Ok(()));
    assert_eq!(row(&|h| h.filter = 78, &a), Err("seccomp filter".into()));
    assert_eq!(row(&|h| h.filter = 0, &a), Err("seccomp filter".into()));
    assert_eq!(row(&|h| h.fonts = 1, &a), Err("fonts 0x1, supplied 0".into()));
    assert_eq!(row(&|h| h.reserved = [0, 0, 1], &a), Err("reserved bytes".into()));
    // Nothing mandatory: what it claims must still be consistent.
    let none = Accept { mandatory: 0, fonts: 0, filter: 77 };
    assert_eq!(row(&|h| (h.caps, h.filter) = (0, 0), &none), Ok(()));
    assert_eq!(row(&|h| (h.caps, h.filter) = (0, 77), &none), Err("seccomp filter".into()), "a filter it doesn't claim");
    assert_eq!(row(&|h| h.filter = 0, &Accept { filter: 0, ..none }), Err("seccomp filter".into()), "claimed with no program to match");
    // Fonts: exactly the entries supplied.
    let fonts = |n, m| accept_hello(&HelloReply { fonts: m, ..hello_ok() }, &Accept { fonts: n, ..a });
    assert_eq!(fonts(2, 0b11), Ok(()));
    assert_eq!(fonts(4, 0b1111), Ok(()));
    assert!(fonts(2, 0b01).is_err(), "one didn't map");
    assert!(fonts(2, 0b111).is_err(), "one it wasn't given");
}

/// §4.6, R239-02: the faces a Hello refused for its fonts row alone
/// didn't map: each supplied entry whose bit is clear.
#[test]
fn a_hello_refused_for_its_fonts_alone_names_the_faces_unmapped() {
    let a = Accept { mandatory: proto::CAP_SECCOMP | proto::CAP_NPROC | proto::CAP_NO_NEW_PRIVS, fonts: 3, filter: 77 };
    let un = |m| unmapped(&HelloReply { fonts: m, ..hello_ok() }, &a);
    assert_eq!(un(0b111), 0, "every one mapped: accepted");
    assert_eq!(un(0b101), 0b010);
    assert_eq!(un(0b011), 0b100);
    assert_eq!(un(0b000), 0b111);
    assert_eq!(unmapped(&hello_ok(), &Accept { fonts: 0, ..a }), 0, "none supplied");
}

/// A Hello wrong in another row too drops no face: that row's refusal
/// stands, as any other Hello's.
#[test]
fn a_hello_wrong_in_another_row_drops_no_face() {
    let a = Accept { mandatory: proto::CAP_SECCOMP | proto::CAP_NPROC | proto::CAP_NO_NEW_PRIVS, fonts: 2, filter: 77 };
    let rows: [fn(&mut HelloReply); 7] = [
        |h| h.version = 2,
        |h| h.engine = 0,
        |h| h.compat ^= 1,
        |h| h.caps |= 1 << 6,
        |h| h.caps &= !proto::CAP_NPROC,
        |h| h.filter = 78,
        |h| h.reserved = [0, 0, 1],
    ];
    for (k, wrong) in rows.iter().enumerate() {
        let mut h = HelloReply { fonts: 0b01, ..hello_ok() };
        wrong(&mut h);
        assert!(accept_hello(&HelloReply { fonts: 0b11, ..h }, &a).is_err(), "row {k}: wrong, its faces mapped or not");
        assert_eq!(unmapped(&h, &a), 0, "row {k}");
    }
}

/// Nor does one claiming a face it wasn't given.
#[test]
fn a_hello_claiming_a_face_not_supplied_drops_none() {
    let a = Accept { mandatory: proto::CAP_SECCOMP | proto::CAP_NPROC | proto::CAP_NO_NEW_PRIVS, fonts: 2, filter: 77 };
    assert_eq!(unmapped(&HelloReply { fonts: 0b101, ..hello_ok() }, &a), 0);
    assert_eq!(unmapped(&HelloReply { fonts: 0b100, ..hello_ok() }, &a), 0);
    assert_eq!(unmapped(&HelloReply { fonts: 0b1, ..hello_ok() }, &Accept { fonts: 0, ..a }), 0);
}

#[test]
fn proc_text_is_read_as_the_kernel_writes_it() {
    let status = "Name:\tsynaps-desktop\nVmPeak:\t  184320 kB\nVmSize:\t  122880 kB\nVmHWM:\t   10240 kB\nThreads:\t1\nNoNewPrivs:\t1\nSeccomp:\t2\nSeccomp_filters:\t1\n";
    assert_eq!(
        parse_status(status),
        ProcStatus {
            vm_size_kb: 122_880,
            vm_peak_kb: 184_320,
            vm_hwm_kb: 10_240,
            no_new_privs: 1,
            seccomp: 2,
            seccomp_filters: 1,
            threads: 1
        }
    );
    assert_eq!(parse_status("garbage\nVmSize:\tx kB\n"), ProcStatus::default());
    let limits = "Limit                     Soft Limit           Hard Limit           Units     \n\
                  Max cpu time              300                  300                  seconds   \n\
                  Max file size             0                    0                    bytes     \n\
                  Max processes             0                    0                    processes \n\
                  Max open files            16                   16                   files     \n\
                  Max address space         551550976            551550976            bytes     \n\
                  Max core file size        unlimited            unlimited            bytes     \n";
    assert_eq!(limit(limits, "Max cpu time"), Some(300));
    assert_eq!(limit(limits, "Max file size"), Some(0));
    assert_eq!(limit(limits, "Max processes"), Some(0));
    assert_eq!(limit(limits, "Max open files"), Some(16));
    assert_eq!(limit(limits, "Max address space"), Some(551_550_976));
    assert_eq!(limit(limits, "Max core file size"), None, "unlimited");
    assert_eq!(limit(limits, "Max locked memory"), None, "absent");
    assert_eq!(limit(limits, "Max"), None, "a prefix isn't a name");
}

#[test]
fn budgets_charge_and_release() {
    let b = Budget::new(100);
    let mut c = b.take(60).unwrap();
    assert_eq!((b.used(), c.bytes()), (60, 60));
    assert!(b.take(41).is_none());
    let d = b.take(40).unwrap();
    assert_eq!(b.used(), 100);
    c.shrink(10);
    assert_eq!((b.used(), c.bytes()), (50, 10));
    c.shrink(20);
    assert_eq!(c.bytes(), 10, "shrink never grows");
    drop(d);
    assert_eq!(b.used(), 10);
    drop(c);
    assert_eq!(b.used(), 0);
    assert!(Budget::new(u64::MAX).take(u64::MAX).is_some());
    let big = Budget::new(u64::MAX);
    let _a = big.take(u64::MAX - 1).unwrap();
    assert!(big.take(2).is_none(), "overflow is refused");
}

#[test]
fn boxes_share_a_bucket_by_their_long_side() {
    assert_eq!(bucket(1, 1), 1);
    assert_eq!(bucket(100, 50), 128);
    assert_eq!(bucket(50, 128), 128);
    assert_eq!(bucket(129, 1), 256);
    assert_eq!(bucket(4096, 4096), 4096);
}

/// A process whose exit is withheld until the test lets it go.
struct Withheld {
    exit: Arc<AtomicBool>,
    kills: Arc<std::sync::atomic::AtomicUsize>,
}

impl Exit for Withheld {
    fn look(&mut self) -> Look {
        if self.exit.load(Ordering::SeqCst) { Look::Exited } else { Look::Running }
    }
    fn kill_group(&self) {
        self.kills.fetch_add(1, Ordering::SeqCst);
    }
    fn reap(&mut self) -> String {
        "exit 0".into()
    }
}

fn withheld() -> (Box<Withheld>, Arc<AtomicBool>, Arc<std::sync::atomic::AtomicUsize>) {
    let exit = Arc::new(AtomicBool::new(false));
    let kills = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    (Box::new(Withheld { exit: exit.clone(), kills: kills.clone() }), exit, kills)
}

/// The reaper's seam (`Reaper::hold`): every exit it adopts is withheld
/// while the hold is set.
struct Held {
    inner: Box<dyn Exit>,
    hold: Arc<AtomicBool>,
}

impl Exit for Held {
    fn look(&mut self) -> Look {
        if self.hold.load(Ordering::SeqCst) { Look::Running } else { self.inner.look() }
    }
    fn kill_group(&self) {
        self.inner.kill_group();
    }
    fn reap(&mut self) -> String {
        self.inner.reap()
    }
}

pub(super) fn held(exit: Box<dyn Exit>, hold: &Arc<AtomicBool>) -> Box<dyn Exit> {
    Box::new(Held { inner: exit, hold: hold.clone() })
}

/// An exit that takes its time going away.
struct SlowToDrop;

impl Exit for SlowToDrop {
    fn look(&mut self) -> Look {
        Look::Exited
    }
    fn kill_group(&self) {}
    fn reap(&mut self) -> String {
        "exit 0".into()
    }
}

impl Drop for SlowToDrop {
    fn drop(&mut self) {
        std::thread::sleep(Duration::from_millis(300));
    }
}

/// The charges go back before the slot reads Free: whoever sees the slot
/// free sees its budget released, however long the rest takes to go (a
/// page's deadline test saw a free slot still charged on a loaded runner).
#[test]
fn a_free_slot_is_never_still_charged() {
    let reaper = Reaper::new(Duration::from_secs(5));
    let budget = Budget::new(1000);
    let slot = Slot::new();
    reaper.adopt(1, Box::new(SlowToDrop), slot.clone(), vec![budget.take(600).unwrap()]);
    let t = Instant::now();
    while slot.phase() != SlotPhase::Free {
        assert!(t.elapsed() < Duration::from_secs(5), "never freed");
        std::hint::spin_loop();
    }
    assert_eq!(budget.used(), 0, "free but still charged");
}

/// §4.5: a helper whose exit isn't observed keeps its slot and charges,
/// is Stranded after `strand_after`, and frees both once the exit is seen.
#[test]
fn a_withheld_exit_keeps_the_slot_and_its_charges() {
    let reaper = Reaper::new(Duration::from_millis(150));
    let budget = Budget::new(1000);
    let slot = Slot::new();
    let (w, exit, kills) = withheld();
    reaper.adopt(9, w, slot.clone(), vec![budget.take(600).unwrap(), budget.take(100).unwrap()]);
    assert_eq!(slot.phase(), SlotPhase::Dying);
    assert_eq!(budget.used(), 700, "charged while dying");
    std::thread::sleep(Duration::from_millis(60));
    assert_eq!(slot.phase(), SlotPhase::Dying);
    wait_for("stranded", Duration::from_secs(2), || slot.phase() == SlotPhase::Stranded);
    assert_eq!(budget.used(), 700, "still charged when stranded");
    assert_eq!(reaper.exit_of(9), None);
    assert_eq!(kills.load(Ordering::SeqCst), 0, "no second kill before the exit");
    exit.store(true, Ordering::SeqCst);
    // Backed off to at most a second between looks.
    wait_for("freed", Duration::from_secs(3), || slot.phase() == SlotPhase::Free);
    assert_eq!(budget.used(), 0);
    assert_eq!(reaper.exit_of(9).as_deref(), Some("exit 0"));
    assert_eq!(kills.load(Ordering::SeqCst), 1, "the group killed once more after the exit");
    assert_eq!(reaper.pending(), 0);
}

/// Nothing spawns around a stranded helper; once its exit is seen, the
/// window's next request spawns again.
#[test]
fn nothing_spawns_around_a_stranded_helper() {
    let mut s = sup("helper");
    let (w, exit, _) = withheld();
    s.reaper.adopt(1, w, s.slot.clone(), vec![s.helpers.take(1).unwrap()]);
    let t = Instant::now();
    assert_eq!(s.open(&doc(1, roles::letter())), Err(PdfError::Stranded));
    assert!(t.elapsed() < Duration::from_secs(3), "bounded: {:?}", t.elapsed());
    assert_eq!((s.spawns, s.helper.is_none()), (0, true));
    assert_eq!(s.slot(), SlotPhase::Stranded);
    exit.store(true, Ordering::SeqCst);
    wait_for("freed", Duration::from_secs(3), || s.slot() == SlotPhase::Free);
    assert!(s.open(&doc(2, roles::letter())).is_ok());
    assert_eq!(s.spawns, 1);
    s.shutdown();
}

// ---- against a misbehaving helper (§4.5's witnesses, G5) -----------------------------------

#[test]
fn a_well_behaved_fake_serves_and_quits() {
    let mut s = sup("fake:ok");
    let info = s.open(&doc(1, vec![1; 10])).unwrap();
    assert_eq!(info, DocInfo { flags: 0, sizes: vec![(612.0, 792.0)] });
    let r = s.render(&doc(1, vec![1; 10]), 0, 1.0, 100, 100).unwrap();
    assert_eq!((r.w, r.h, r.rgba.len(), r.charge.bytes()), (2, 2, 16, 16));
    assert_eq!(s.rasters.used(), 16, "the raster keeps its reservation, shrunk to its size");
    drop(r);
    assert_eq!(s.rasters.used(), 0);
    s.close(1, 1);
    let pid = s.helper().unwrap().pid();
    assert_eq!(s.helpers.used(), s.cfg.charge_bytes());
    s.retire();
    assert_eq!(s.slot(), SlotPhase::Free, "exit observed within Quit's deadline");
    assert_eq!(s.helpers.used(), 0);
    assert!(gone(pid));
    assert!(s.failures.is_empty());
}

fn fails_with(case: &str, bytes: usize, render: bool) -> (Failure, Duration, Supervisor) {
    let mut s = sup(case);
    let d = doc(1, vec![7; bytes]);
    let t = Instant::now();
    let f = if render {
        s.open(&d).unwrap();
        let t = Instant::now();
        (failure(s.render(&d, 0, 1.0, 64, 64)), t)
    } else {
        (failure(s.open(&d)), t)
    };
    let took = f.1.elapsed();
    assert!(s.helper.is_none());
    wait_for("the reaper", Duration::from_secs(3), || s.slot() == SlotPhase::Free);
    (f.0, took, s)
}

#[test]
fn no_hello_is_a_hello_deadline() {
    let mut cfg = config("fake:no_hello");
    cfg.hello_time = Duration::from_millis(400);
    let mut s = sup_with(cfg);
    let t = Instant::now();
    assert_eq!(failure(s.open(&doc(1, vec![1]))), Failure::Deadline(Phase::Hello));
    assert!(t.elapsed() >= Duration::from_millis(400) && t.elapsed() < Duration::from_secs(2), "{:?}", t.elapsed());
    assert_eq!(s.failures.len(), 1, "a spawn that fails counts toward the cap");
}

#[test]
fn a_helper_that_exits_after_hello_is_gone() {
    // Gone at Hello when it exits before the parent's /proc checks, at the
    // Open when after: a helper failure either way, never a disabled renderer.
    let (f, took, _) = fails_with("fake:exit_after_hello", 10, false);
    assert!(matches!(f, Failure::Gone(Phase::Hello | Phase::Write | Phase::Read)), "{f:?}");
    assert!(took < Duration::from_secs(1), "{took:?}");
}

#[test]
fn a_helper_that_stops_reading_hits_the_write_deadline() {
    // 8 MiB can't fit the pipe: the parent's writes block, the deadline holds.
    let (f, took, _) = fails_with("fake:stop_reading", 8 << 20, false);
    assert_eq!(f, Failure::Deadline(Phase::Write));
    assert!(took >= Duration::from_millis(1500) && took < Duration::from_millis(2500), "{took:?}");
}

#[test]
fn a_helper_that_never_replies_hits_the_read_deadline() {
    let (f, took, _) = fails_with("fake:never_reply", 3 << 20, false);
    assert_eq!(f, Failure::Deadline(Phase::Read));
    assert!(took >= Duration::from_millis(1500) && took < Duration::from_millis(2500), "{took:?}");
}

#[test]
fn pixels_cut_short_hit_the_read_deadline() {
    let (f, _, _) = fails_with("fake:pixels_short", 10, true);
    assert_eq!(f, Failure::Deadline(Phase::Read));
}

#[test]
fn violations_are_caught_before_any_payload_is_read() {
    for (case, render, what) in [
        ("fake:unknown_kind", false, "not allowed"),
        ("fake:len_4gib", false, "outside"),
        ("fake:stale_req", false, "for ("),
        ("fake:doc_zero_pages", false, "outside"),
        ("fake:extra_doc", false, "unsolicited"),
        ("fake:pixels_zero_wide", true, "outside"),
        ("fake:pixels_wide", true, "outside the 64x64 box"),
    ] {
        let (f, took, s) = fails_with(case, 10, render);
        match f {
            Failure::Violation(v) => assert!(v.contains(what), "{case}: {v}"),
            f => panic!("{case}: {f:?}"),
        }
        assert!(took < Duration::from_millis(500), "{case}: {took:?}");
        assert_eq!(s.failures.len(), 1, "{case}: counted");
    }
}

#[test]
fn a_bad_page_size_refuses_the_document_and_keeps_the_helper() {
    let mut s = sup("fake:nan_size");
    assert_eq!(s.open(&doc(1, vec![1])), Err(PdfError::PageSize(0)));
    let h = s.helper().expect("kept").id();
    assert!(s.helper().unwrap().open.is_empty(), "closed in the helper again");
    assert_eq!(s.open(&doc(1, vec![1])), Err(PdfError::PageSize(0)), "cached");
    assert_eq!(s.helper().unwrap().id(), h);
    assert_eq!((s.spawns, s.failures.len()), (1, 0));
    s.shutdown();
}

#[test]
fn stderr_is_drained_and_kept_to_its_cap() {
    let mut s = sup("fake:stderr_flood");
    let d = doc(1, vec![1]);
    s.open(&d).unwrap();
    s.render(&d, 0, 1.0, 10, 10).unwrap();
    s.close(1, 1);
    let (kept, total) = s.helper().unwrap().stderr_seen();
    assert_eq!(kept, STDERR_KEEP);
    assert!(total >= 3 * (16 << 20) - (64 << 10), "{total}");
    s.shutdown();
}

#[test]
fn quit_is_one_deadline_then_the_kill() {
    let mut s = sup("fake:ignore_quit");
    s.open(&doc(1, vec![1])).unwrap();
    let pid = s.helper().unwrap().pid();
    let t = Instant::now();
    s.retire();
    assert!(t.elapsed() < Duration::from_millis(450), "{:?}", t.elapsed());
    assert_eq!(s.failures.len(), 1, "an overrun counts");
    wait_for("the reaper", Duration::from_secs(3), || s.slot() == SlotPhase::Free);
    assert!(gone(pid));
    assert!(s.reaper.exit_of(s.last_ended.unwrap()).unwrap().starts_with("signal 9"));
}

fn grandchild(s: &mut Supervisor) -> i32 {
    s.helper.as_mut().unwrap().drain_stderr();
    let kept = String::from_utf8_lossy(&s.helper().unwrap().stderr_kept).into_owned();
    kept.lines().find_map(|l| l.strip_prefix("grandchild ")?.parse().ok()).expect("its pid")
}

/// The witness for why the real helper can't create processes (§4.5): the
/// group kill gets a plain grandchild, not one that left with `setsid`.
#[test]
fn the_group_kill_reaches_a_grandchild_but_not_one_that_left() {
    let mut s = sup("fake:grandchild");
    s.open(&doc(1, vec![1])).unwrap();
    let plain = grandchild(&mut s);
    s.shutdown();
    wait_for("the reaper", Duration::from_secs(3), || s.slot() == SlotPhase::Free);
    wait_for("the grandchild", Duration::from_secs(3), || gone(plain as u32));

    let mut s = sup("fake:setsid");
    s.open(&doc(1, vec![1])).unwrap();
    let left = grandchild(&mut s);
    s.shutdown();
    wait_for("the reaper", Duration::from_secs(3), || s.slot() == SlotPhase::Free);
    std::thread::sleep(Duration::from_millis(200));
    let alive = !gone(left as u32);
    // SAFETY: cleaning up the escaped test process.
    unsafe { libc::kill(left, libc::SIGKILL) };
    assert!(alive, "setsid escapes the group kill: why fork is denied");
}

/// §4.6: each row wrong in turn. No Open follows (the fake exits 42 if one
/// does), the renderer stays disabled until an explicit retry.
#[test]
fn a_hello_wrong_in_any_row_disables_the_renderer() {
    let mandatory = proto::CAP_SECCOMP | proto::CAP_NO_NEW_PRIVS;
    for (case, mandatory, why) in [
        ("fake:h_version", 0, "version 2"),
        ("fake:h_engine", 0, "engine 2"),
        ("fake:h_build", 0, "compat"),
        ("fake:h_unknown_cap", 0, "unknown caps"),
        ("fake:h_landlock_abi", 0, "Landlock ABI 3"),
        ("fake:h_landlock_cap", 0, "Landlock ABI 0"),
        ("fake:h_filter", 0, "seccomp filter"),
        ("fake:h_filter_unclaimed", 0, "seccomp filter"),
        ("fake:h_fonts", 0, "fonts"),
        ("fake:h_reserved", 0, "reserved"),
        ("fake:h_missing", mandatory, "missing caps"),
        // Its Hello is right; /proc says otherwise.
        ("fake:h_claims_seccomp", mandatory, "NoNewPrivs"),
    ] {
        let mut cfg = config(case);
        cfg.mandatory = mandatory;
        let mut s = sup_with(cfg);
        match s.open(&doc(1, vec![1])) {
            Err(PdfError::Disabled(w)) => assert!(w.starts_with(why), "{case}: {w}"),
            other => panic!("{case}: {other:?}"),
        }
        let id = s.last_ended.unwrap();
        wait_for("the reaper", Duration::from_secs(3), || s.reaper.exit_of(id).is_some());
        assert_eq!(s.reaper.exit_of(id).as_deref(), Some("signal 9"), "{case}: killed, never sent a request");
        assert!(matches!(s.open(&doc(2, vec![1])), Err(PdfError::Disabled(_))), "{case}");
        assert_eq!(s.spawns, 1, "{case}: no second spawn until a retry");
        s.retry(2, 1);
        assert!(matches!(s.open(&doc(2, vec![1])), Err(PdfError::Disabled(_))), "{case}");
        assert_eq!(s.spawns, 2, "{case}: a retry tries again");
    }
}

#[test]
fn failures_are_cached_and_three_in_a_minute_pause_the_window() {
    let mut cfg = config("fake:never_reply");
    cfg.open_time = Duration::from_millis(200);
    let mut s = sup_with(cfg);
    for id in 1..=3 {
        assert_eq!(failure(s.open(&doc(id, vec![1]))), Failure::Deadline(Phase::Read));
    }
    assert_eq!(s.spawns, 3);
    let t = Instant::now();
    assert_eq!(failure(s.open(&doc(1, vec![1]))), Failure::Deadline(Phase::Read), "cached");
    assert!(t.elapsed() < Duration::from_millis(50));
    assert_eq!(s.open(&doc(4, vec![1])), Err(PdfError::Paused));
    assert_eq!(s.spawns, 3, "neither spawned");
    s.retry(1, 1);
    assert_eq!(failure(s.open(&doc(1, vec![1]))), Failure::Deadline(Phase::Read), "a retry runs it again");
    assert_eq!(s.spawns, 4);
}

#[test]
fn a_cancel_ends_the_operation_and_isn_t_counted() {
    let (helpers, rasters) = (Budget::new(1 << 40), Budget::new(1 << 40));
    let reaper = Reaper::new(Duration::from_millis(300));
    let svc = Service::start(config("fake:never_reply"), Duration::from_secs(60), reaper.clone(), helpers.clone(), rasters).unwrap();
    let (tx, rx) = mpsc::channel();
    svc.send(Job::Open(doc(1, vec![1]), tx));
    std::thread::sleep(Duration::from_millis(300));
    let t = Instant::now();
    svc.cancel();
    let r = rx.recv_timeout(Duration::from_secs(1)).expect("told at once");
    assert!(t.elapsed() < Duration::from_millis(200), "{:?}", t.elapsed());
    assert_eq!(failure(r), Failure::Cancelled);
    let (tx, rx) = mpsc::channel();
    svc.send(Job::Status(tx));
    let st = rx.recv().unwrap();
    assert_eq!(st.spawns, 1);
    wait_for("the reaper", Duration::from_secs(3), || helpers.used() == 0);
    // Not cached, not counted: the same document runs again.
    let (tx, rx) = mpsc::channel();
    svc.send(Job::Open(doc(1, vec![1]), tx));
    std::thread::sleep(Duration::from_millis(100));
    svc.cancel();
    assert_eq!(failure(rx.recv_timeout(Duration::from_secs(2)).unwrap()), Failure::Cancelled);
}

#[test]
fn closing_the_window_ends_its_helper() {
    let (helpers, rasters) = (Budget::new(1 << 40), Budget::new(1 << 40));
    let reaper = Reaper::new(Duration::from_millis(300));
    // A queued Open that did run would be told within its deadline.
    let mut cfg = config("fake:never_reply");
    cfg.open_time = Duration::from_millis(200);
    let svc = Service::start(cfg, Duration::from_secs(60), reaper.clone(), helpers.clone(), rasters).unwrap();
    let (tx, rx) = mpsc::channel();
    svc.send(Job::Open(doc(1, vec![1]), tx.clone()));
    svc.send(Job::Open(doc(2, vec![1]), tx));
    // The first Open in flight, within its deadline.
    wait_for("one helper, charged", Duration::from_secs(2), || helpers.used() == config("x").charge_bytes());
    let t = Instant::now();
    drop(svc);
    assert!(t.elapsed() < Duration::from_millis(50), "the UI never waits");
    assert_eq!(failure(rx.recv_timeout(Duration::from_secs(1)).unwrap()), Failure::Cancelled);
    assert!(rx.recv_timeout(Duration::from_secs(1)).is_err(), "the queued Open never ran");
    wait_for("the reaper", Duration::from_secs(3), || helpers.used() == 0);
}

#[test]
fn an_idle_helper_retires_and_comes_back() {
    let (helpers, rasters) = (Budget::new(1 << 40), Budget::new(1 << 40));
    let svc = Service::start(config("fake:ok"), Duration::from_millis(200), Reaper::new(Duration::from_secs(2)), helpers.clone(), rasters)
        .unwrap();
    let status = || {
        let (tx, rx) = mpsc::channel();
        svc.send(Job::Status(tx));
        rx.recv().unwrap()
    };
    let (tx, rx) = mpsc::channel();
    svc.send(Job::Open(doc(1, vec![1]), tx));
    rx.recv().unwrap().unwrap();
    assert!(status().helper.is_some());
    std::thread::sleep(Duration::from_millis(500));
    let st = status();
    assert!(st.helper.is_none(), "retired with the document still shown");
    assert_eq!((st.slot, helpers.used()), (SlotPhase::Free, 0));
    let (tx, rx) = mpsc::channel();
    svc.send(Job::Render { doc: doc(1, vec![1]), page: 0, scale: 1.0, box_w: 10, box_h: 10, reply: tx, charge: None });
    rx.recv().unwrap().unwrap();
    assert_eq!(status().spawns, 2, "respawned and reopened for the page");
}

// A helper's start (G7): timed from the spawn to its Hello accepted, so a
// Hello that comes late is in it; reported by the status; gone again when
// the next spawn fails.
#[test]
fn a_helpers_start_is_timed_from_its_spawn_to_hello_accepted() {
    let mut s = sup("fake:slow_hello");
    assert_eq!(s.status().start, None, "nothing spawned");
    s.open(&doc(1, vec![1])).unwrap();
    let start = s.status().start.expect("the start, once spawned");
    assert!(start >= roles::SLOW_HELLO, "{start:?}: the Hello's wait is in it");
    assert!(start < s.cfg.hello_time, "{start:?}: within Hello's deadline");
    // The next spawn's Hello is refused: no start.
    s.retire();
    s.cfg.env = vec![(roles::ROLE.into(), "fake:h_version".into())];
    assert!(matches!(s.open(&doc(2, vec![1])), Err(PdfError::Disabled(_))));
    assert_eq!(s.status().start, None, "the last spawn failed");
}

#[test]
fn a_quick_helpers_start_is_its_own() {
    let mut s = sup("fake:ok");
    s.open(&doc(1, vec![1])).unwrap();
    let first = s.status().start.expect("spawned");
    assert!(first > Duration::ZERO && first < s.cfg.hello_time, "{first:?}");
    // Served from the same helper: still that start.
    s.render(&doc(1, vec![1]), 0, 1.0, 10, 10).unwrap();
    assert_eq!(s.status().start, Some(first));
}

// ---- the real helper: pdf_helper's code, locked down -----------------------------------------

#[test]
fn the_real_helper_is_accepted_locked_down_and_renders() {
    let mut s = sup("helper");
    let d = doc(1, roles::letter());
    let info = s.open(&d).unwrap();
    assert_eq!(info.sizes, vec![(612.0, 792.0), (792.0, 612.0), (300.0, 300.0)]);
    let h = s.helper().unwrap();
    let st = proc_status(h.pid()).unwrap();
    assert_eq!((st.no_new_privs, st.seccomp, st.threads), (1, 2, 1));
    assert_eq!(h.as_limit, st.vm_size_kb * 1024 + s.cfg.helper_bytes + s.cfg.as_headroom, "VmSize at Hello + bytes + headroom");
    let lim = std::fs::read_to_string(format!("/proc/{}/limits", h.pid())).unwrap();
    assert_eq!(limit(&lim, "Max address space"), Some(h.as_limit));
    assert_eq!(limit(&lim, "Max processes"), Some(0));
    for (page, (w, hh)) in [(0, (612, 792)), (1, (792, 612)), (2, (300, 300))] {
        let r = s.render(&d, page, 1.0, 1024, 1024).unwrap();
        assert_eq!((r.w, r.h), (w, hh), "page {page}");
        let px = |x: usize, y: usize| &r.rgba[4 * (y * r.w as usize + x)..4 * (y * r.w as usize + x) + 4];
        assert_eq!(px(5, 5), [255, 255, 255, 255], "white paper");
        let blue = px(70, r.h as usize - 70);
        assert!(blue[2] > 200 && blue[0] < 50, "the blue square: {blue:?}");
        assert_eq!(r.flags, 0);
    }
    // Fitted into a smaller box, never past it.
    let r = s.render(&d, 0, 4.0, 100, 1024).unwrap();
    assert!(r.w <= 100 && r.h <= 1024 && r.w >= 99, "{}x{}", r.w, r.h);
    assert_eq!(s.render(&d, 3, 1.0, 100, 100).unwrap_err(), PdfError::Doc(Code::NoSuchPage));
    assert_eq!(s.render(&d, 0, f32::NAN, 100, 100).unwrap_err(), PdfError::Doc(Code::BadRequest));
    let pid = s.helper().unwrap().pid();
    s.shutdown();
    wait_for("the reaper", Duration::from_secs(3), || s.slot() == SlotPhase::Free);
    assert!(gone(pid), "reaped: no leaked process");
    assert_eq!(s.failures.len(), 0, "a shutdown isn't a failure");
}

/// Two documents open at most, and only the parent closes them: three
/// documents in turn never drift.
#[test]
fn the_parent_closes_documents_and_its_view_never_drifts() {
    let mut s = sup("helper");
    let docs: Vec<DocBytes> = (1..=3).map(|i| doc(i, roles::pages(&vec![(200.0, 200.0); i as usize]))).collect();
    for round in 0..3 {
        for d in &docs {
            let r = s.render(d, d.doc - 1, 1.0, 256, 256).unwrap_or_else(|e| panic!("round {round} doc {}: {e:?}", d.doc));
            assert_eq!((r.w, r.h), (200, 200));
            let h = s.helper().unwrap();
            assert!(h.open.len() <= 2);
            assert_eq!(h.open.last(), Some(&(d.doc, 1)));
        }
    }
    assert_eq!(s.spawns, 1);
    // A new generation replaces the old one in the helper.
    let g2 = DocBytes { doc: 1, gen_: 2, bytes: roles::pages(&[(100.0, 100.0); 5]).into() };
    assert_eq!(s.open(&g2).unwrap().sizes.len(), 5);
    assert!(!s.helper().unwrap().open.contains(&(1, 1)));
    s.shutdown();
}

#[test]
fn a_document_the_engine_refuses_is_cached_and_the_helper_kept() {
    let mut s = sup("helper");
    let bad = doc(1, b"%PDF-1.7\nnot really\n".to_vec());
    let e = s.open(&bad).unwrap_err();
    assert!(matches!(e, PdfError::Doc(Code::Invalid | Code::NoPages)), "{e:?}");
    let req = s.helper().unwrap().req;
    assert_eq!(s.render(&bad, 0, 1.0, 10, 10).unwrap_err(), e, "cached");
    assert_eq!(s.helper().unwrap().req, req, "no request for a cached failure");
    assert_eq!(s.open(&doc(2, Vec::new())), Err(PdfError::Doc(Code::Invalid)), "empty is refused before the helper");
    assert_eq!(s.open(&doc(3, roles::pages(&[(20_000.0, 10.0)]))), Err(PdfError::PageSize(0)));
    assert!(s.open(&doc(4, roles::letter())).is_ok());
    assert_eq!((s.spawns, s.failures.len()), (1, 0));
    s.shutdown();
}

#[test]
fn a_missing_cjk_font_is_flagged_not_silent() {
    let mut s = sup("helper");
    let d = doc(1, roles::japanese());
    s.open(&d).unwrap();
    let r = s.render(&d, 0, 1.0, 512, 512).unwrap();
    assert_ne!(r.flags & proto::P_CJK_JAPAN1, 0, "flags {:#x}", r.flags);
    assert_eq!(r.flags & proto::P_FONT_SUBSTITUTED, 0, "no face was supplied");
    s.shutdown();
}

/// §6.2: the faces chosen are passed at spawn. Hello names them, the
/// helper maps and closes them, and it's accepted: the matrix's fonts row
/// (every entry mapped), then `/proc`'s descriptors (the three pipes
/// alone). The non-embedded Japanese page draws with the supplied face:
/// no `cjk_japan1`, `font_substituted` said, and ink where its text is,
/// which it hasn't without the face.
#[test]
fn the_chosen_faces_are_passed_at_spawn_and_draw_the_text() {
    let fonts = Arc::new(pdf_fonts::Fc::of(&[&pdf_fonts::fixture("cjk-sans.ttc")], |fc| pdf_fonts::choose(fc)).unwrap());
    assert_eq!(fonts.entries().len(), 2, "the JP face for Japan1, the KR face for the rest");
    let draw = |faces: Faces| {
        let mut cfg = config("helper");
        cfg.faces = faces;
        let mut s = sup_with(cfg);
        let d = doc(1, roles::japanese());
        s.open(&d).unwrap();
        let r = s.render(&d, 0, 1.0, 612, 792).unwrap();
        assert_eq!((s.spawns, s.failures.len()), (1, 0), "accepted at once");
        s.shutdown();
        (r.flags, r.rgba.chunks(4).filter(|p| p[1] < 128).count())
    };
    let (with, ink) = draw(Faces::Given(fonts.clone()));
    let (without, none) = draw(Faces::None);
    assert_eq!(with & proto::P_CJK_JAPAN1, 0, "flags {with:#x}");
    assert_ne!(with & proto::P_FONT_SUBSTITUTED, 0, "flags {with:#x}");
    assert_ne!(without & proto::P_CJK_JAPAN1, 0, "flags {without:#x}");
    assert!(ink > none + 200, "the text drawn: {ink} dark pixels, {none} without the face");
}

/// A face whose file changed since it was chosen isn't passed (§6.2): the
/// helper still starts, never refused for a mapping it couldn't make, and
/// the page says its collection is missing.
#[test]
fn a_face_changed_since_it_was_chosen_is_not_passed_and_the_helper_starts() {
    let p = std::env::temp_dir().join(format!("synaps-pdf-host-{}-face.ttc", std::process::id()));
    std::fs::copy(pdf_fonts::fixture("cjk-sans.ttc"), &p).unwrap();
    let fonts = Arc::new(pdf_fonts::Fc::of(&[&p], |fc| pdf_fonts::choose(fc)).unwrap());
    assert_eq!(fonts.entries().len(), 2);
    std::fs::OpenOptions::new().append(true).open(&p).unwrap().write_all(b"x").unwrap();
    let mut cfg = config("helper");
    cfg.faces = Faces::Given(fonts);
    let mut s = sup_with(cfg);
    let d = doc(1, roles::japanese());
    s.open(&d).unwrap();
    let r = s.render(&d, 0, 1.0, 512, 512).unwrap();
    assert_eq!((s.spawns, s.failures.len()), (1, 0), "accepted at once");
    assert_ne!(r.flags & proto::P_CJK_JAPAN1, 0, "flags {:#x}", r.flags);
    s.shutdown();
    let _ = std::fs::remove_file(p);
}

/// §4.6, R239-02: a face that didn't map refuses Hello, fail closed: the
/// renderer disabled with the reason and no Open sent, until an explicit
/// retry. The face is dropped: the retry's spawn leaves it out, so it's
/// accepted, and the face that mapped still draws. Here the KR face's
/// entry names a length its file isn't, so the helper maps the JP face
/// alone.
#[test]
fn a_face_that_didnt_map_is_dropped_for_the_retrys_spawn() {
    let fonts = pdf_fonts::Fc::of(&[&pdf_fonts::fixture("cjk-sans.ttc")], |fc| pdf_fonts::choose(fc)).unwrap().misstated(1);
    let (jp, kr) = (fonts.entries()[0], fonts.entries()[1]);
    assert_eq!((jp.colls, kr.colls), (0b0001, 0b1110));
    let mut cfg = config("helper");
    cfg.faces = Faces::Given(Arc::new(fonts));
    let mut s = sup_with(cfg);
    let d = doc(1, roles::japanese());
    let refused = Err(PdfError::Disabled("fonts 0x1, supplied 2".into()));
    assert_eq!(s.open(&d).map(drop), refused);
    assert_eq!(s.dropped, [kr], "the face that didn't map");
    assert_eq!(s.open(&d).map(drop), refused, "fail closed until a retry");
    assert_eq!(s.spawns, 1);
    s.retry(1, 1);
    s.open(&d).unwrap();
    assert_eq!((s.spawns, &s.dropped[..]), (2, &[kr][..]), "accepted without it");
    let r = s.render(&d, 0, 1.0, 612, 792).unwrap();
    assert_eq!(r.flags & proto::P_CJK_JAPAN1, 0, "the JP face, still passed, draws: {:#x}", r.flags);
    s.shutdown();
}

/// R239-02: a Hello refused for another row drops no face, though it
/// mapped none: the refusal is that row's.
#[test]
fn a_hello_refused_otherwise_drops_no_face() {
    let fonts = pdf_fonts::Fc::of(&[&pdf_fonts::fixture("cjk-sans.ttc")], |fc| pdf_fonts::choose(fc)).unwrap();
    assert_eq!(fonts.entries().len(), 2);
    let mut cfg = config("fake:h_version");
    cfg.faces = Faces::Given(Arc::new(fonts));
    let mut s = sup_with(cfg);
    assert_eq!(s.open(&doc(1, vec![1])).map(drop), Err(PdfError::Disabled("version 2".into())));
    assert!(s.dropped.is_empty(), "{:?}", s.dropped);
}

/// Which faces a helper is passed: none; the process's, the one choice;
/// or those given.
#[test]
fn a_configs_faces_are_none_the_processs_or_those_given() {
    assert!(Faces::None.get().is_none());
    assert!(Arc::ptr_eq(&Faces::System.get().unwrap(), &pdf_fonts::system()));
    let given = Arc::new(Fonts::default());
    assert!(Arc::ptr_eq(&Faces::Given(given.clone()).get().unwrap(), &given));
}

#[test]
fn a_page_that_never_finishes_hits_its_deadline_and_is_cached() {
    let mut s = sup("helper");
    let d = doc(1, roles::laughs());
    s.open(&d).unwrap();
    let t = Instant::now();
    assert_eq!(failure(s.render(&d, 0, 1.0, 256, 256)), Failure::Deadline(Phase::Read));
    assert!(t.elapsed() < Duration::from_millis(2500), "{:?}", t.elapsed());
    // The reservation went to the reaper with the helper (the withheld-exit
    // test shows it held); it is released once the exit is seen.
    wait_for("the reaper", Duration::from_secs(3), || s.slot() == SlotPhase::Free);
    assert_eq!(s.rasters.used(), 0);
    let t = Instant::now();
    assert_eq!(failure(s.render(&d, 0, 1.0, 256, 256)), Failure::Deadline(Phase::Read), "cached");
    assert!(t.elapsed() < Duration::from_millis(50));
    assert!(s.open(&doc(2, roles::letter())).is_ok());
    assert_eq!(s.spawns, 2);
    s.shutdown();
}

#[test]
fn cpu_recycling_replaces_the_helper_between_requests() {
    let mut cfg = config("helper");
    cfg.cpu_recycle = Duration::ZERO;
    let mut s = sup_with(cfg);
    let d = doc(1, roles::letter());
    for page in 0..3 {
        assert!(s.render(&d, page, 1.0, 128, 128).is_ok());
        assert!(s.helper.is_none(), "quit after each request");
    }
    assert_eq!((s.spawns, s.recycles), (3, 3));
    assert!(s.failures.is_empty(), "a recycle isn't a failure");
    assert_eq!(s.slot(), SlotPhase::Free);
}

/// Parent loss (§4.5): the helper dies with the thread that spawned it.
#[test]
fn the_helper_dies_with_its_spawning_thread() {
    let pid = std::thread::spawn(|| {
        let mut s = sup("helper");
        s.open(&doc(1, roles::letter())).unwrap();
        let pid = s.helper().unwrap().pid();
        // Neither quit nor killed: only PDEATHSIG ends it.
        std::mem::forget(s);
        pid
    })
    .join()
    .unwrap();
    wait_for("PDEATHSIG", Duration::from_secs(2), || gone(pid));
    let mut st = 0;
    // SAFETY: reaping our own child.
    let r = unsafe { libc::waitpid(pid as i32, &mut st, 0) };
    assert_eq!(r, pid as i32);
    assert!(libc::WIFSIGNALED(st) && libc::WTERMSIG(st) == libc::SIGKILL);
}

#[test]
fn exited_sees_an_unreaped_child_and_leaves_it_unreaped() {
    let mut child = std::process::Command::new("true").spawn().unwrap();
    let pid = child.id();
    wait_for("exit", Duration::from_secs(5), || exited(pid));
    assert!(exited(pid), "still exited: not reaped by the check");
    assert!(exited_within(pid, Duration::ZERO), "already exited: no wait");
    assert!(child.wait().unwrap().success());
    let mut live = std::process::Command::new("sleep").arg("5").spawn().unwrap();
    assert!(!exited(live.id()));
    let t = Instant::now();
    assert!(!exited_within(live.id(), Duration::from_millis(100)));
    assert!(t.elapsed() >= Duration::from_millis(100) && t.elapsed() < Duration::from_secs(2), "bounded: {:?}", t.elapsed());
    let mut short = std::process::Command::new("sleep").arg("0.1").spawn().unwrap();
    assert!(exited_within(short.id(), Duration::from_secs(3)), "seen when it exits within the look");
    short.wait().unwrap();
    live.kill().unwrap();
    live.wait().unwrap();
}

// ---- the shipped numbers, and the parts the scripted helpers don't reach ---------------------

/// §2's settings, as shipped.
#[test]
fn the_shipped_settings_are_section_2s() {
    let c = Config::linux();
    assert_eq!((c.helper_bytes, c.as_headroom, c.as_backstop), (384 << 20, 64 << 20, 1 << 30));
    assert_eq!(c.charge_bytes(), 448 << 20, "a helper's charge: its heap and the headroom");
    assert_eq!((c.cpu_limit_s, c.cpu_recycle), (300, Duration::from_secs(240)));
    assert_eq!(
        [c.hello_time, c.open_time, c.page_time, c.close_time, c.quit_time, c.strand_after],
        [1000, 2000, 5000, 1000, 250, 2000].map(Duration::from_millis)
    );
    assert_eq!((c.respawns, c.respawn_window), (3, Duration::from_secs(60)));
    assert_eq!((c.ask, c.mandatory), (0b110, 0b11_1000), "seccomp and NPROC asked; NNP, seccomp and NPROC required");
    assert!(matches!(c.faces, Faces::System), "the process's faces passed (§6.2)");
    let (helpers, rasters) = budgets();
    assert_eq!((helpers.cap, rasters.cap), (4 * (448 << 20), 256 << 20), "four helpers; 256 MiB of rasters");
}

/// Two dying at once, each looked at on its own schedule: one not yet due
/// is passed over, and never holds up the other.
#[test]
fn the_reaper_keeps_each_on_its_own_schedule() {
    let reaper = Reaper::new(Duration::from_secs(5));
    let budget = Budget::new(1000);
    let (a, b) = (Slot::new(), Slot::new());
    let (wa, ea, _) = withheld();
    reaper.adopt(1, wa, a.clone(), vec![budget.take(100).unwrap()]);
    // Its looks back off: 0, 20, 60, 140, 300, 620 ms, then 1.26 s.
    std::thread::sleep(Duration::from_millis(700));
    let (wb, eb, _) = withheld();
    eb.store(true, Ordering::SeqCst);
    let t = Instant::now();
    reaper.adopt(2, wb, b.clone(), vec![budget.take(200).unwrap()]);
    wait_for("the second", Duration::from_secs(3), || b.phase() == SlotPhase::Free);
    assert!(t.elapsed() < Duration::from_millis(400), "not held up by the first: {:?}", t.elapsed());
    assert_eq!((a.phase(), budget.used()), (SlotPhase::Dying, 100));
    ea.store(true, Ordering::SeqCst);
    wait_for("the first", Duration::from_secs(3), || a.phase() == SlotPhase::Free);
    assert_eq!((budget.used(), reaper.pending()), (0, 0));
}

/// The exits seen are kept for attribution, the last 64.
#[test]
fn the_reaper_remembers_the_last_64_exits() {
    let reaper = Reaper::new(Duration::from_secs(5));
    for id in 1..=70 {
        let slot = Slot::new();
        let (w, exit, _) = withheld();
        exit.store(true, Ordering::SeqCst);
        reaper.adopt(id, w, slot.clone(), Vec::new());
        wait_for("freed", Duration::from_secs(2), || slot.phase() == SlotPhase::Free);
    }
    assert_eq!(reaper.exit_of(6), None);
    assert_eq!(reaper.exit_of(7).as_deref(), Some("exit 0"));
    assert_eq!(reaper.exit_of(70).as_deref(), Some("exit 0"));
}

/// The reaper's view of an exit (its code or its signal), and its group
/// kill, which reaches what a helper left behind in its group.
#[test]
fn a_child_s_exit_is_described_and_its_group_killed() {
    use std::io::BufRead;
    use std::os::unix::process::CommandExt;
    use std::process::{Command, Stdio};
    fn seen(mut e: ChildExit) -> String {
        let until = Instant::now() + Duration::from_secs(3);
        loop {
            if e.look() == Look::Exited {
                return e.reap();
            }
            assert!(Instant::now() < until, "no exit");
            std::thread::sleep(Duration::from_millis(5));
        }
    }
    let child = Command::new("sh").args(["-c", "exit 3"]).spawn().unwrap();
    assert_eq!(seen(ChildExit { pgid: child.id() as i32, child }), "exit 3");
    let child = Command::new("sleep").arg("30").spawn().unwrap();
    // SAFETY: a signal to our own child.
    unsafe { libc::kill(child.id() as i32, libc::SIGKILL) };
    assert_eq!(seen(ChildExit { pgid: child.id() as i32, child }), "signal 9");

    let mut child = Command::new("sh").args(["-c", "sleep 30 & echo $!; wait"]).process_group(0).stdout(Stdio::piped()).spawn().unwrap();
    let mut line = String::new();
    std::io::BufReader::new(child.stdout.take().unwrap()).read_line(&mut line).unwrap();
    let left: u32 = line.trim().parse().unwrap();
    let e = ChildExit { pgid: child.id() as i32, child };
    e.kill_group();
    wait_for("the one left in the group", Duration::from_secs(3), || gone(left));
    assert_eq!(seen(e), "signal 9");
    // No group, no signal: a 0 would be this process's own group.
    kill_group(0);
}

/// A cleared cancel is gone, its bytes and all (more than one read's
/// worth); a close is never cleared.
#[test]
fn a_cleared_cancel_is_gone_and_a_close_stays() {
    let w = Wake::new().unwrap();
    let readable = || {
        let mut f = [pollfd(w.r, libc::POLLIN)];
        // SAFETY: one valid pollfd, no wait.
        unsafe { libc::poll(f.as_mut_ptr(), 1, 0) == 1 }
    };
    for _ in 0..100 {
        w.cancel();
    }
    assert!(w.cancelled() && readable());
    w.clear();
    assert!(!w.cancelled());
    assert!(!readable(), "drained");
    w.close();
    w.clear();
    assert!(w.closing() && w.cancelled(), "a close outlives a clear");
}

/// A wake closes its pipe when it goes.
#[test]
fn a_wake_closes_its_pipe() {
    let fds = || std::fs::read_dir("/proc/self/fd").unwrap().count();
    let before = fds();
    for _ in 0..600 {
        drop(Wake::new().unwrap());
    }
    // Other tests open and close descriptors meanwhile: 600 leaked pipes
    // would be 1,200.
    assert!(fds() < before + 300, "{before} → {}", fds());
}

/// CPU as the kernel counts it, user and system together.
#[test]
fn cpu_time_is_user_and_system() {
    use std::io::Read;
    fn rusage() -> Duration {
        // SAFETY: getrusage into a zeroed struct.
        let u = unsafe {
            let mut u: libc::rusage = std::mem::zeroed();
            libc::getrusage(libc::RUSAGE_SELF, &mut u);
            u
        };
        let tv = |t: libc::timeval| Duration::new(t.tv_sec as u64, t.tv_usec as u32 * 1000);
        tv(u.ru_utime) + tv(u.ru_stime)
    }
    // Some of each: a spin, and reads the kernel does the work of.
    let t = Instant::now();
    let mut x = 0u64;
    while t.elapsed() < Duration::from_millis(150) {
        x = x.wrapping_add(std::hint::black_box(1));
    }
    assert!(std::hint::black_box(x) > 0);
    let mut z = std::fs::File::open("/dev/zero").unwrap();
    let mut buf = vec![0u8; 1 << 20];
    for _ in 0..300 {
        z.read_exact(&mut buf).unwrap();
    }
    let lo = rusage();
    let got = cpu_time(std::process::id()).unwrap();
    let hi = rusage();
    // /proc counts in clock ticks, rounded down.
    let tick = Duration::from_millis(30);
    assert!(got + tick >= lo && got <= hi + tick, "{lo:?} ≤ {got:?} ≤ {hi:?}");
}

/// A spawn waits for the window's last helper to be seen gone, then goes.
#[test]
fn a_spawn_waits_for_the_last_helper_to_go() {
    let mut s = sup("fake:ok");
    s.slot.set(SlotPhase::Dying);
    let slot = s.slot.clone();
    let freer = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(150));
        slot.set(SlotPhase::Free);
    });
    let t = Instant::now();
    assert!(s.open(&doc(1, vec![1])).is_ok());
    assert!(t.elapsed() >= Duration::from_millis(140), "{:?}", t.elapsed());
    freer.join().unwrap();
    s.shutdown();
}

/// …but not forever: a slot that never frees is given up on after
/// `strand_after` and a second.
#[test]
fn a_slot_that_never_frees_is_given_up_on() {
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let mut cfg = config("fake:ok");
        cfg.strand_after = Duration::from_millis(100);
        let mut s = sup_with(cfg);
        s.slot.set(SlotPhase::Dying);
        let t = Instant::now();
        let r = s.open(&doc(1, vec![1]));
        let _ = tx.send((r, t.elapsed(), s.spawns));
    });
    let (r, took, spawns) = rx.recv_timeout(Duration::from_secs(5)).expect("given up on");
    assert_eq!((r, spawns), (Err(PdfError::Stranded), 0));
    assert!(took >= Duration::from_millis(1100), "{took:?}");
}

/// A helper's id is this process's pid and the app's count of spawns.
#[test]
fn helpers_are_numbered_per_process() {
    let mut s = sup("fake:ok");
    let pid = u64::from(std::process::id());
    s.open(&doc(1, vec![1])).unwrap();
    let a = s.helper().unwrap().id();
    s.retire();
    s.open(&doc(1, vec![1])).unwrap();
    let b = s.helper().unwrap().id();
    assert_eq!([a >> 32, b >> 32], [pid, pid]);
    assert!(b & 0xffff_ffff > a & 0xffff_ffff && a & 0xffff_ffff > 0, "{a:#x} then {b:#x}");
    s.shutdown();
}

/// Failures older than the window no longer count toward the pause.
#[test]
fn the_respawn_window_moves_on() {
    let mut cfg = config("fake:never_reply");
    cfg.open_time = Duration::from_millis(100);
    cfg.respawn_window = Duration::from_millis(600);
    let mut s = sup_with(cfg);
    for id in 1..=3 {
        assert_eq!(failure(s.open(&doc(id, vec![1]))), Failure::Deadline(Phase::Read));
    }
    assert_eq!(s.open(&doc(4, vec![1])), Err(PdfError::Paused));
    std::thread::sleep(Duration::from_millis(700));
    assert_eq!(failure(s.open(&doc(4, vec![1]))), Failure::Deadline(Phase::Read), "the window moved on");
    assert_eq!(s.spawns, 4);
}

/// A page's reservation is its box, 4 bytes a pixel, before anything is sent.
#[test]
fn a_raster_is_reserved_at_its_box() {
    let d = doc(1, vec![1]);
    for (cap, ok) in [(4 * 100 * 50 - 1, false), (4 * 100 * 50, true)] {
        let cfg = config("fake:ok");
        let strand = cfg.strand_after;
        let mut s = Supervisor::new(cfg, Wake::new().unwrap(), Reaper::new(strand), Budget::new(1 << 40), Budget::new(cap));
        s.open(&d).unwrap();
        let r = s.render(&d, 0, 1.0, 100, 50);
        assert_eq!(r.is_ok(), ok, "{cap}: {r:?}");
        if !ok {
            assert_eq!(r.unwrap_err(), PdfError::NoBudget);
        }
        s.shutdown();
    }
}

/// A document past one chunk goes over whole and in order.
#[test]
fn a_document_goes_over_in_chunks_in_order() {
    let mut s = sup("fake:pattern");
    let d = doc(1, roles::pattern(2 * proto::CHUNK + 1000));
    assert!(s.open(&d).is_ok());
    s.shutdown();
}

/// A helper that dies after its allocator refused says so on stderr; the
/// parent attributes the death to it, and to nothing else. Which label
/// the stop gets is the clock's: EOF, or on a loaded machine the Open
/// deadline, checked before the read that would see EOF (R199-01). The
/// attribution doesn't depend on it; either way the answer is bounded
/// and the helper is reaped.
#[test]
fn an_allocator_refusal_is_told_from_another_death() {
    for (case, allocator) in [("fake:alloc_marker", true), ("fake:abort", false)] {
        let cfg = config(case);
        let bound = cfg.hello_time + cfg.open_time + Duration::from_secs(1);
        let mut s = sup_with(cfg);
        let t = Instant::now();
        match s.open(&doc(1, vec![1])) {
            Err(PdfError::Helper { failure: Failure::Gone(Phase::Read) | Failure::Deadline(Phase::Read), allocator: a }) => {
                assert_eq!(a, allocator, "{case}")
            }
            other => panic!("{case}: {other:?}"),
        }
        assert!(t.elapsed() < bound, "{case}: {:?}", t.elapsed());
        let id = s.last_ended.unwrap();
        wait_for("the reaper", Duration::from_secs(10), || s.slot() == SlotPhase::Free);
        assert!(s.reaper.exit_of(id).is_some(), "{case}: its exit seen");
    }
}

/// A reply while the parent is still writing the request is a violation.
#[test]
fn a_reply_before_the_request_is_written_is_a_violation() {
    let mut s = sup("fake:early_reply");
    let f = failure(s.open(&doc(1, roles::pattern(2 * proto::CHUNK))));
    assert_eq!(f, Failure::Violation("a reply before the request was written".into()));
}

/// A document is at most `DOC_MAX` bytes; one byte more is refused before
/// any helper is spawned.
#[test]
fn a_document_past_doc_max_is_refused_unsent() {
    let mut s = sup("fake:ok");
    assert_eq!(s.open(&doc(1, vec![0; proto::DOC_MAX as usize + 1])), Err(PdfError::TooLarge));
    assert_eq!(s.spawns, 0);
    assert!(s.open(&doc(2, vec![0; proto::DOC_MAX as usize])).is_ok(), "exactly DOC_MAX goes over");
    s.shutdown();
}

// ---- Shady round 1 (R199-01–03, N199-01) ------------------------------------------------------

/// R199-01: stderr that never stops doesn't hold the parent past the
/// operation's deadline, with no reply or with one already written.
#[test]
fn stderr_that_never_stops_still_meets_the_deadline() {
    for (case, replied) in [("fake:stderr_forever", false), ("fake:reply_then_stderr_forever", true)] {
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            let mut cfg = config(case);
            cfg.open_time = Duration::from_millis(300);
            let mut s = sup_with(cfg);
            // The helper up first: what's timed is the Open, not a spawn
            // and its Hello (slow on a loaded machine, under their own
            // deadline).
            s.ensure_helper().unwrap();
            let t = Instant::now();
            let r = s.open(&doc(1, vec![1]));
            let _ = tx.send((r, t.elapsed()));
            s.shutdown();
        });
        let (r, took) = rx.recv_timeout(Duration::from_secs(5)).unwrap_or_else(|_| panic!("{case}: never told"));
        assert!(took < Duration::from_millis(1000), "{case}: {took:?}");
        match r {
            Ok(_) => assert!(replied, "{case}: accepted with no reply"),
            Err(e) => {
                // Its stderr is no allocator's marker.
                assert!(matches!(e, PdfError::Helper { allocator: false, .. }), "{case}: {e:?}");
                assert_eq!(failure(Err::<(), _>(e)), Failure::Deadline(Phase::Read), "{case}");
            }
        }
    }
}

/// R199-01: a cancel lands while stderr is being drained.
#[test]
fn a_cancel_lands_while_stderr_never_stops() {
    let (helpers, rasters) = (Budget::new(1 << 40), Budget::new(1 << 40));
    let svc = Service::start(config("fake:stderr_forever"), Duration::from_secs(60), Reaper::new(Duration::from_secs(2)), helpers, rasters)
        .unwrap();
    let (tx, rx) = mpsc::channel();
    svc.send(Job::Open(doc(1, vec![1]), tx));
    std::thread::sleep(Duration::from_millis(300));
    let t = Instant::now();
    svc.cancel();
    let r = rx.recv_timeout(Duration::from_secs(3)).expect("told");
    assert!(t.elapsed() < Duration::from_millis(500), "{:?}", t.elapsed());
    assert_eq!(failure(r), Failure::Cancelled);
}

/// R199-02: work queued before a deadline, a violation or a cancel fails
/// with it, at once: never run, never on a replacement helper. Work sent
/// after it runs.
#[test]
fn queued_work_fails_with_the_failure_before_it() {
    for (case, cancel) in [("fake:never_reply", false), ("fake:unknown_kind", false), ("fake:never_reply", true)] {
        let mut cfg = config(case);
        cfg.open_time = Duration::from_millis(300);
        let svc = service(cfg, Reaper::new(Duration::from_secs(2)));
        let status = || status(&svc);
        let (tx, rx) = mpsc::channel();
        let (rtx, rrx) = mpsc::channel();
        svc.send(Job::Open(doc(1, vec![1]), tx.clone()));
        svc.send(Job::Open(doc(2, vec![1]), tx.clone()));
        svc.send(Job::Render { doc: doc(3, vec![1]), page: 0, scale: 1.0, box_w: 10, box_h: 10, reply: rtx, charge: None });
        if cancel {
            std::thread::sleep(Duration::from_millis(100));
            svc.cancel();
        }
        let first = rx.recv_timeout(Duration::from_secs(3)).unwrap().unwrap_err();
        assert!(matches!(first, PdfError::Helper { .. }), "{case}: {first:?}");
        let t = Instant::now();
        let second = rx.recv_timeout(Duration::from_secs(3)).unwrap().map(drop);
        let third = rrx.recv_timeout(Duration::from_secs(3)).unwrap().map(drop);
        assert!(t.elapsed() < Duration::from_millis(100), "{case}: queued work ran: {:?}", t.elapsed());
        assert_eq!(second, Err(first.clone()), "{case}");
        assert_eq!(third, Err(first), "{case}");
        assert_eq!(status().spawns, 1, "{case}: no replacement for queued work");
        let (tx, rx) = mpsc::channel();
        svc.send(Job::Open(doc(4, vec![1]), tx));
        let _ = rx.recv_timeout(Duration::from_secs(3)).unwrap();
        assert_eq!(status().spawns, 2, "{case}: new work runs");
    }
}

fn service(cfg: Config, reaper: Arc<Reaper>) -> Service {
    Service::start(cfg, Duration::from_secs(60), reaper, Budget::new(1 << 40), Budget::new(1 << 40)).unwrap()
}

fn status(svc: &Service) -> Status {
    let (tx, rx) = mpsc::channel();
    svc.send(Job::Status(tx));
    rx.recv().unwrap()
}

/// R199-02, round 2: a helper that fails on a control request is a
/// boundary too. The work queued behind it fails with that failure, unrun
/// and on no replacement; work sent after it runs.
fn a_control_failure_fails_the_work_queued_behind_it(case: &str, control: impl FnOnce(&Service), want: Failure) {
    let mut cfg = config(case);
    cfg.close_time = Duration::from_millis(300);
    cfg.quit_time = Duration::from_millis(300);
    let svc = service(cfg, Reaper::new(Duration::from_secs(2)));
    let (tx, rx) = mpsc::channel();
    svc.send(Job::Open(doc(1, vec![1]), tx.clone()));
    rx.recv_timeout(Duration::from_secs(5)).unwrap().expect("opened");
    let want = PdfError::Helper { failure: want, allocator: false };
    control(&svc);
    let (rtx, rrx) = mpsc::channel();
    svc.send(Job::Open(doc(2, vec![1]), tx.clone()));
    svc.send(Job::Render { doc: doc(2, vec![1]), page: 0, scale: 1.0, box_w: 10, box_h: 10, reply: rtx, charge: None });
    let second = rx.recv_timeout(Duration::from_secs(3)).unwrap().map(drop);
    let t = Instant::now();
    let third = rrx.recv_timeout(Duration::from_secs(3)).unwrap().map(drop);
    assert!(t.elapsed() < Duration::from_millis(100), "{case}: queued work ran: {:?}", t.elapsed());
    assert_eq!(second, Err(want.clone()), "{case}");
    assert_eq!(third, Err(want), "{case}");
    assert_eq!(status(&svc).spawns, 1, "{case}: no replacement for queued work");
    svc.send(Job::Open(doc(3, vec![1]), tx));
    rx.recv_timeout(Duration::from_secs(5)).unwrap().expect("new work runs");
    assert_eq!(status(&svc).spawns, 2, "{case}");
}

/// A Close that times out.
#[test]
fn a_close_failure_fails_the_work_queued_behind_it() {
    // Posted to the mailbox (`p3b-source.md` §6), as the viewer does.
    let close = |svc: &Service| {
        let mut r = svc.reach((1, 1));
        r.sent();
        r.close();
    };
    a_control_failure_fails_the_work_queued_behind_it("fake:close_never", close, Failure::Deadline(Phase::Read));
}

/// A Quit that overruns (retirement, CPU recycling and `Job::Retire`).
#[test]
fn a_quit_overrun_fails_the_work_queued_behind_it() {
    a_control_failure_fails_the_work_queued_behind_it("fake:ignore_quit", |svc| svc.send(Job::Retire), Failure::Deadline(Phase::Quit));
}

/// R199-02, round 2: a remembered failure is an answer, not a new failure.
/// Asking again for a document that failed gets its failure back, and
/// fails nothing queued behind it.
#[test]
fn a_remembered_failure_fails_only_its_own_document() {
    let mut cfg = config("fake:hang_doc_1");
    cfg.open_time = Duration::from_millis(300);
    let svc = service(cfg, Reaper::new(Duration::from_secs(2)));
    let (tx, rx) = mpsc::channel();
    svc.send(Job::Open(doc(1, vec![1]), tx.clone()));
    let fresh = rx.recv_timeout(Duration::from_secs(3)).unwrap().unwrap_err();
    assert_eq!(fresh, PdfError::Helper { failure: Failure::Deadline(Phase::Read), allocator: false });
    let (rtx, rrx) = mpsc::channel();
    svc.send(Job::Render { doc: doc(1, vec![1]), page: 0, scale: 1.0, box_w: 10, box_h: 10, reply: rtx, charge: None });
    svc.send(Job::Open(doc(1, vec![1]), tx.clone()));
    svc.send(Job::Open(doc(2, vec![1]), tx));
    assert_eq!(rrx.recv_timeout(Duration::from_secs(3)).unwrap().map(drop), Err(fresh.clone()), "remembered");
    assert_eq!(rx.recv_timeout(Duration::from_secs(3)).unwrap(), Err(fresh), "remembered");
    assert_eq!(
        rx.recv_timeout(Duration::from_secs(5)).unwrap(),
        Ok(DocInfo { flags: 0, sizes: vec![(612.0, 792.0)] }),
        "new work behind a remembered failure runs"
    );
    assert_eq!(status(&svc).spawns, 2);
}

/// R199-02's witness with the exit withheld: the queue's boundary doesn't
/// wait for the reaper, and new work does, spawning nothing around a
/// helper whose exit hasn't been seen.
#[test]
fn queued_work_fails_while_the_exit_is_withheld() {
    let reaper = Reaper::new(Duration::from_secs(5));
    reaper.hold.store(true, Ordering::SeqCst);
    let mut cfg = config("fake:never_reply");
    cfg.open_time = Duration::from_millis(300);
    // Room for the reaper's backoff once the exit is let go (its looks
    // are 640 ms apart by then): new work waits, it isn't Stranded.
    cfg.strand_after = Duration::from_secs(3);
    let svc = service(cfg, reaper.clone());
    let (tx, rx) = mpsc::channel();
    let (rtx, rrx) = mpsc::channel();
    svc.send(Job::Open(doc(1, vec![1]), tx.clone()));
    svc.send(Job::Open(doc(2, vec![1]), tx.clone()));
    svc.send(Job::Render { doc: doc(3, vec![1]), page: 0, scale: 1.0, box_w: 10, box_h: 10, reply: rtx, charge: None });
    let first = rx.recv_timeout(Duration::from_secs(3)).unwrap().unwrap_err();
    assert_eq!(first, PdfError::Helper { failure: Failure::Deadline(Phase::Read), allocator: false });
    let t = Instant::now();
    assert_eq!(rx.recv_timeout(Duration::from_secs(3)).unwrap().map(drop), Err(first.clone()));
    assert_eq!(rrx.recv_timeout(Duration::from_secs(3)).unwrap().map(drop), Err(first.clone()));
    assert!(t.elapsed() < Duration::from_millis(100), "queued work waited: {:?}", t.elapsed());
    let st = status(&svc);
    assert_eq!((st.slot, st.spawns, reaper.pending()), (SlotPhase::Dying, 1, 1), "its exit still withheld");
    svc.send(Job::Open(doc(4, vec![1]), tx));
    std::thread::sleep(Duration::from_millis(300));
    assert!(rx.try_recv().is_err(), "new work waits for the exit");
    reaper.hold.store(false, Ordering::SeqCst);
    assert_eq!(rx.recv_timeout(Duration::from_secs(5)).unwrap().map(drop), Err(first), "and then runs");
    assert_eq!(status(&svc).spawns, 2);
}

/// R199-02, round 3: a rejected Hello (§4.6) is a failed spawn and the
/// queue's boundary, once, with its reason, whether a row of the matrix
/// or `/proc` rejected it. The latch it leaves is an answer: returned
/// again, it counts and ends nothing. And it is no document's failure:
/// nothing is remembered, so after a retry the same document tries again.
#[test]
fn a_rejected_hello_is_a_boundary_once() {
    let mandatory = proto::CAP_SECCOMP | proto::CAP_NO_NEW_PRIVS;
    for (case, mandatory, why) in [("fake:h_version", 0, "version 2"), ("fake:h_claims_seccomp", mandatory, "NoNewPrivs")] {
        let mut cfg = config(case);
        cfg.mandatory = mandatory;
        let mut s = sup_with(cfg);
        let before = s.wake.epoch();
        let e = s.open(&doc(1, vec![1])).unwrap_err();
        assert!(matches!(&e, PdfError::Disabled(w) if w.starts_with(why)), "{case}: {e:?}");
        assert_eq!(s.wake.epoch(), before + 1, "{case}: a boundary");
        assert_eq!(s.wake.stale(before), Some(e.clone()), "{case}: with its reason");
        assert_eq!(s.failures.len(), 1, "{case}: a failed spawn");
        assert!(s.failed.is_empty(), "{case}: no document's failure");
        for id in 1..=2 {
            assert_eq!(s.open(&doc(id, vec![1])), Err(e.clone()), "{case}");
            assert_eq!(s.render(&doc(id, vec![1]), 0, 1.0, 10, 10).map(drop), Err(e.clone()), "{case}");
        }
        assert_eq!((s.wake.epoch(), s.failures.len(), s.spawns), (before + 1, 1, 1), "{case}: the latch ends and counts nothing");
        assert!(s.failed.is_empty(), "{case}");
        s.retry(1, 1);
        assert_eq!(s.open(&doc(1, vec![1])), Err(e), "{case}: tried again");
        assert_eq!((s.wake.epoch(), s.failures.len(), s.spawns), (before + 2, 1, 2), "{case}: and rejected again");
    }
}

/// R199-02, round 3: Open and Render queued before a rejected Hello fail
/// with its reason, unrun, even with a Retry between: a Retry lifts the
/// latch, not the boundary. Work sent after the Retry runs, once the
/// rejected helper's exit is seen.
#[test]
fn work_queued_before_a_rejected_hello_stays_failed_across_a_retry() {
    let reaper = Reaper::new(Duration::from_secs(5));
    reaper.hold.store(true, Ordering::SeqCst);
    let mut cfg = config("fake:h_version");
    cfg.strand_after = Duration::from_secs(3);
    let svc = service(cfg, reaper.clone());
    let (tx, rx) = mpsc::channel();
    let (rtx, rrx) = mpsc::channel();
    // The Retry is the mailbox's (`p3b-source.md` §6): posted once the
    // failure is in, while the supervisor is held with work queued behind
    // it, and applied before that work's stale check.
    let (go, wait) = mpsc::channel();
    let (held, there) = mpsc::channel();
    svc.send(Job::Open(doc(1, vec![1]), tx.clone()));
    svc.send(Job::Open(doc(2, vec![1]), tx.clone()));
    svc.send(Job::Hold { held, go: wait });
    svc.send(Job::Open(doc(2, vec![1]), tx.clone()));
    svc.send(Job::Render { doc: doc(3, vec![1]), page: 0, scale: 1.0, box_w: 10, box_h: 10, reply: rtx, charge: None });
    let first = rx.recv_timeout(Duration::from_secs(5)).unwrap().unwrap_err();
    assert!(matches!(&first, PdfError::Disabled(w) if w.starts_with("version 2")), "{first:?}");
    assert_eq!(rx.recv_timeout(Duration::from_secs(5)).unwrap(), Err(first.clone()), "queued before the Retry");
    there.recv_timeout(Duration::from_secs(5)).expect("held");
    svc.reach((2, 1)).retry();
    go.send(()).unwrap();
    let t = Instant::now();
    assert_eq!(rx.recv_timeout(Duration::from_secs(5)).unwrap(), Err(first.clone()), "queued after the Retry");
    assert_eq!(rrx.recv_timeout(Duration::from_secs(5)).unwrap().map(drop), Err(first.clone()), "queued after the Retry");
    assert!(t.elapsed() < Duration::from_millis(100), "queued work ran: {:?}", t.elapsed());
    let st = status(&svc);
    assert_eq!((st.slot, st.spawns, reaper.pending()), (SlotPhase::Dying, 1, 1), "one spawn; its exit still withheld");
    svc.send(Job::Open(doc(4, vec![1]), tx));
    std::thread::sleep(Duration::from_millis(300));
    assert!(rx.try_recv().is_err(), "new work waits for the exit");
    reaper.hold.store(false, Ordering::SeqCst);
    assert_eq!(rx.recv_timeout(Duration::from_secs(5)).unwrap(), Err(first), "and then runs: rejected again");
    assert_eq!(status(&svc).spawns, 2);
}

/// Shady #199 round 3 (before P3b wires cancel): a cancel that lands
/// while Quit waits is the user's stop, not a renderer crash. Quit ends at
/// once as `Cancelled`, not `Deadline(Quit)`, the helper goes the Failed
/// way (killed, reaped), and it is never counted: more of them than the
/// respawn cap pause nothing. `note_failure` sets no boundary for it
/// either (a cancel sets its own when it is asked for).
#[test]
fn a_cancel_during_quit_is_cancelled_and_never_counted() {
    let mut cfg = config("fake:ignore_quit");
    cfg.quit_time = Duration::from_secs(5);
    let mut s = sup_with(cfg);
    for n in 1..=s.cfg.respawns + 1 {
        assert!(s.open(&doc(n as u32, vec![1])).is_ok(), "round {n}: not paused");
        let pid = s.helper().unwrap().pid();
        let epoch = s.wake.epoch();
        let wake = s.wake.clone();
        // The clock before the canceller: its 150 ms are all inside it.
        let t = Instant::now();
        let canceller = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(150));
            wake.cancel();
        });
        let quit = s.helper.take().unwrap().quit(&s.cfg, &s.wake, &s.reaper, &s.slot);
        let took = t.elapsed();
        canceller.join().unwrap();
        assert_eq!(quit, Err(PdfError::Helper { failure: Failure::Cancelled, allocator: false }), "round {n}");
        assert!(took >= Duration::from_millis(150) && took < Duration::from_secs(2), "round {n}: ended by the cancel: {took:?}");
        // And through `retire`, the way idle retirement and `Job::Retire` go.
        s.wake.clear();
        assert!(s.open(&doc(100 + n as u32, vec![1])).is_ok(), "round {n}: not paused");
        let wake = s.wake.clone();
        // The clock before the canceller: its 150 ms are all inside it.
        let t = Instant::now();
        let canceller = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(150));
            wake.cancel();
        });
        s.retire();
        let took = t.elapsed();
        canceller.join().unwrap();
        assert!(took < Duration::from_secs(2), "round {n}: retire ended by the cancel: {took:?}");
        assert!(s.failures.is_empty(), "round {n}: a cancel is never counted");
        assert_eq!(s.wake.epoch(), epoch, "round {n}: and sets no boundary here");
        let id = s.last_ended.unwrap();
        wait_for("the reaper", Duration::from_secs(5), || s.slot() == SlotPhase::Free);
        assert_eq!(s.reaper.exit_of(id).as_deref(), Some("signal 9"), "round {n}: killed, the Failed way");
        assert!(gone(pid), "round {n}");
        s.wake.clear();
    }
}

/// A helper that died before its Quit didn't quit: `Q` can't be written,
/// and its exit is a failure (counted, and a boundary), not a graceful end.
#[test]
fn a_helper_dead_before_its_quit_is_a_failure() {
    let mut s = sup("fake:exit_after_open");
    s.open(&doc(1, vec![1])).unwrap();
    let h = s.helper().unwrap();
    let (pid, id, fd) = (h.pid(), h.id(), h.stdin_fd());
    // Its exit, only now: the Open answered and everything past its reply
    // looked at. (It exited unasked before: its exit raced the parent's
    // look past the reply, which found the pipe's end, Gone.)
    assert!(!exited(pid), "it waits to be told");
    // SAFETY: one byte to our own pipe.
    assert_eq!(unsafe { libc::write(fd, b"!".as_ptr().cast(), 1) }, 1);
    wait_for("its exit", Duration::from_secs(3), || exited(pid));
    let epoch = s.wake.epoch();
    s.retire();
    let seen = (s.spawns, s.recycles, s.last_ended == Some(id), s.reaper.exit_of(id), s.slot());
    assert_eq!(s.failures.len(), 1, "counted: (spawns, recycles, ended, exit, slot) {seen:?}");
    assert!(matches!(s.wake.stale(epoch), Some(PdfError::Helper { .. })), "a boundary");
    wait_for("the reaper", Duration::from_secs(3), || s.slot() == SlotPhase::Free);
}

/// Nor when its pipe still has a reader: a descriptor a fork on another
/// thread inherited between this helper's pipes and their close here
/// (until that fork's exec) keeps `Q`'s write from failing. Its exit,
/// seen before `Q`, is what says it didn't quit.
#[test]
fn a_helper_dead_before_its_quit_is_a_failure_though_its_pipe_has_a_reader() {
    let mut s = sup("fake:exit_after_open");
    s.open(&doc(1, vec![1])).unwrap();
    let h = s.helper().unwrap();
    let (pid, fd) = (h.pid(), h.stdin_fd());
    // Its stdin's read end, held here as a stray fork's would be.
    let stray = std::fs::File::open(format!("/proc/{pid}/fd/0")).unwrap();
    // SAFETY: one byte to our own pipe.
    assert_eq!(unsafe { libc::write(fd, b"!".as_ptr().cast(), 1) }, 1);
    wait_for("its exit", Duration::from_secs(3), || exited(pid));
    s.retire();
    assert_eq!(s.failures.len(), 1, "counted");
    drop(stray);
}

/// A leader reaped elsewhere (ECHILD), for the `Exit` seam: what was done
/// to it is logged, nothing is.
struct Elsewhere(Arc<Mutex<Vec<&'static str>>>);

impl Exit for Elsewhere {
    fn look(&mut self) -> Look {
        Look::Gone
    }
    fn kill_group(&self) {
        self.0.lock().unwrap().push("killed");
    }
    fn reap(&mut self) -> String {
        self.0.lock().unwrap().push("reaped");
        String::new()
    }
}

/// R199-03, round 2: Quit honours a leader reaped elsewhere (ECHILD). It
/// is never signalled, and its slot and charge are released at once.
#[test]
fn quit_never_signals_a_leader_reaped_elsewhere() {
    let mut s = sup("fake:ignore_quit");
    s.open(&doc(1, vec![1])).unwrap();
    let log = Arc::new(Mutex::new(Vec::new()));
    let mut real = std::mem::replace(&mut s.helper.as_mut().unwrap().exit, Box::new(Elsewhere(log.clone())));
    let t = Instant::now();
    s.retire();
    let took = t.elapsed();
    real.kill_group();
    wait_for("the real helper", Duration::from_secs(3), || real.look() == Look::Exited);
    real.reap();
    assert!(log.lock().unwrap().is_empty(), "neither signalled nor reaped: {:?}", log.lock().unwrap());
    assert!(took < Duration::from_millis(100), "released at once: {took:?}");
    assert_eq!((s.slot(), s.helpers.used(), s.reaper.pending()), (SlotPhase::Free, 0, 0));
    assert!(s.failures.is_empty(), "its exit was seen: not a failure");
}

/// R199-03, round 2: nor does the Failed path signal it; the reaper
/// records it gone.
#[test]
fn the_failed_path_never_signals_a_leader_reaped_elsewhere() {
    let mut cfg = config("fake:never_reply");
    cfg.open_time = Duration::from_millis(200);
    let mut s = sup_with(cfg);
    s.ensure_helper().unwrap();
    let log = Arc::new(Mutex::new(Vec::new()));
    let mut real = std::mem::replace(&mut s.helper.as_mut().unwrap().exit, Box::new(Elsewhere(log.clone())));
    let id = s.helper().unwrap().id();
    assert_eq!(failure(s.open(&doc(1, vec![1]))), Failure::Deadline(Phase::Read));
    real.kill_group();
    wait_for("the real helper", Duration::from_secs(3), || real.look() == Look::Exited);
    real.reap();
    wait_for("the reaper", Duration::from_secs(3), || s.slot() == SlotPhase::Free);
    assert!(log.lock().unwrap().is_empty(), "neither signalled nor reaped: {:?}", log.lock().unwrap());
    assert_eq!(s.reaper.exit_of(id).as_deref(), Some("gone"));
}

/// The reaper looks at an exit when it is due, not whenever another
/// arrives: a waiting entry keeps its backoff (§4.5).
#[test]
fn the_reaper_looks_at_an_exit_only_when_it_is_due() {
    use std::sync::atomic::AtomicUsize;
    struct Counted(Arc<AtomicUsize>);
    impl Exit for Counted {
        fn look(&mut self) -> Look {
            self.0.fetch_add(1, Ordering::SeqCst);
            Look::Running
        }
        fn kill_group(&self) {}
        fn reap(&mut self) -> String {
            String::new()
        }
    }
    struct Done;
    impl Exit for Done {
        fn look(&mut self) -> Look {
            Look::Exited
        }
        fn kill_group(&self) {}
        fn reap(&mut self) -> String {
            "exit 0".into()
        }
    }
    let reaper = Reaper::new(Duration::from_secs(60));
    let looks = Arc::new(AtomicUsize::new(0));
    reaper.adopt(1, Box::new(Counted(looks.clone())), Slot::new(), Vec::new());
    // Looks at 0, 20, 60, 140, 300 and 620 ms: the next is 640 ms later.
    wait_for("six looks", Duration::from_secs(3), || looks.load(Ordering::SeqCst) >= 6);
    let before = looks.load(Ordering::SeqCst);
    for i in 0..20 {
        let slot = Slot::new();
        reaper.adopt(100 + i, Box::new(Done), slot.clone(), Vec::new());
        wait_for("the other", Duration::from_secs(1), || slot.phase() == SlotPhase::Free);
    }
    let extra = looks.load(Ordering::SeqCst) - before;
    assert!(extra <= 1, "{extra} looks at an entry that wasn't due");
}

fn thread_cpu() -> Duration {
    let mut ts = libc::timespec { tv_sec: 0, tv_nsec: 0 };
    // SAFETY: a valid timespec for this thread's clock.
    unsafe { libc::clock_gettime(libc::CLOCK_THREAD_CPUTIME_ID, &mut ts) };
    Duration::new(ts.tv_sec as u64, ts.tv_nsec as u32)
}

/// A wait sleeps in poll. It doesn't spin on a descriptor it isn't
/// waiting for (stdin once written, a stderr at EOF), nor on wake bytes
/// left from earlier; a signal only restarts it.
#[test]
fn a_wait_sleeps_and_a_signal_only_restarts_it() {
    extern "C" fn nothing(_: libc::c_int) {}
    // SAFETY: installing a handler that does nothing, without SA_RESTART:
    // poll returns EINTR.
    unsafe {
        let mut sa: libc::sigaction = std::mem::zeroed();
        sa.sa_sigaction = nothing as *const () as usize;
        libc::sigaction(libc::SIGUSR1, &sa, std::ptr::null_mut());
    }
    for case in ["fake:never_reply", "fake:never_reply_quiet"] {
        let mut cfg = config(case);
        cfg.open_time = Duration::from_millis(600);
        let mut s = sup_with(cfg);
        s.ensure_helper().unwrap();
        // More than one turn's drain, with no cancel set.
        let junk = [0u8; 1100];
        // SAFETY: a buffer of its length to our own pipe.
        assert_eq!(unsafe { libc::write(s.wake.w, junk.as_ptr().cast(), junk.len()) }, 1100);
        // SAFETY: this thread's own handle.
        let me = unsafe { libc::pthread_self() };
        let stop = Arc::new(AtomicBool::new(false));
        let pinger = {
            let stop = stop.clone();
            std::thread::spawn(move || {
                while !stop.load(Ordering::SeqCst) {
                    std::thread::sleep(Duration::from_millis(20));
                    // SAFETY: a signal with a no-op handler to a live thread
                    // (it joins this one before it ends).
                    unsafe { libc::pthread_kill(me, libc::SIGUSR1) };
                }
            })
        };
        let cpu = thread_cpu();
        let r = s.open(&doc(1, vec![1]));
        let used = thread_cpu() - cpu;
        stop.store(true, Ordering::SeqCst);
        pinger.join().unwrap();
        s.shutdown();
        assert_eq!(failure(r), Failure::Deadline(Phase::Read), "{case}: a signal only restarts the wait");
        assert!(used < Duration::from_millis(200), "{case}: {used:?} of CPU in a 600 ms wait");
    }
}

/// Admission under an inherited seccomp filter that denies `close_range`:
/// `Seccomp 2` with more than one filter is a helper's (admission needs at
/// least one: the count corroborates, it isn't exact), and the fallback
/// marks every inherited descriptor close-on-exec, so the helper still
/// has only its three pipes.
#[test]
fn a_helper_with_an_inherited_filter_and_no_close_range_is_accepted() {
    std::thread::spawn(|| {
        // Whatever filters the test runs under already (a container's).
        let ambient = parse_status(&std::fs::read_to_string("/proc/thread-self/status").unwrap()).seccomp_filters;
        // SAFETY: an inheritable descriptor, closed below.
        let leak = unsafe { libc::open(c"/dev/null".as_ptr(), libc::O_RDONLY) };
        assert!(leak > 2);
        let nr = libc::SYS_close_range as u32;
        let prog = [
            libc::sock_filter { code: 0x20, jt: 0, jf: 0, k: 0 },
            libc::sock_filter { code: 0x15, jt: 0, jf: 1, k: nr },
            libc::sock_filter { code: 0x06, jt: 0, jf: 0, k: 0x0005_0000 | libc::ENOSYS as u32 },
            libc::sock_filter { code: 0x06, jt: 0, jf: 0, k: 0x7fff_0000 },
        ];
        let fprog = libc::sock_fprog { len: prog.len() as u16, filter: prog.as_ptr().cast_mut() };
        // SAFETY: this thread only (no TSYNC): no-new-privs, then the filter,
        // which the kernel copies.
        unsafe {
            assert_eq!(libc::prctl(libc::PR_SET_NO_NEW_PRIVS, 1, 0, 0, 0), 0);
            assert_eq!(libc::prctl(libc::PR_SET_SECCOMP, libc::SECCOMP_MODE_FILTER, &fprog as *const libc::sock_fprog as usize, 0, 0), 0);
        }
        // SAFETY: close_range on a range with nothing in it.
        let r = unsafe { libc::syscall(libc::SYS_close_range, 4000u32, 4000u32, 0u32) };
        assert_eq!((r, io::Error::last_os_error().raw_os_error()), (-1, Some(libc::ENOSYS)));
        let mut s = sup("helper");
        let r = s.open(&doc(1, roles::letter()));
        let st = s.helper().map(|h| proc_status(h.pid()).unwrap());
        s.shutdown();
        // SAFETY: ours, opened above.
        unsafe { libc::close(leak) };
        assert!(r.is_ok(), "{r:?}");
        let st = st.unwrap();
        assert_eq!((st.seccomp, st.seccomp_filters), (2, ambient + 2), "the inherited filter and its own");
    })
    .join()
    .unwrap();
}

/// R199-03: the group is killed while its leader is still unreaped, never
/// after: a reaped leader's number may already be another process's.
#[test]
fn the_group_is_killed_before_its_leader_is_reaped() {
    struct Recorded(Arc<Mutex<Vec<&'static str>>>);
    impl Exit for Recorded {
        fn look(&mut self) -> Look {
            self.0.lock().unwrap().push("seen");
            Look::Exited
        }
        fn kill_group(&self) {
            self.0.lock().unwrap().push("killed");
        }
        fn reap(&mut self) -> String {
            self.0.lock().unwrap().push("reaped");
            "exit 0".into()
        }
    }
    let log = Arc::new(Mutex::new(Vec::new()));
    let reaper = Reaper::new(Duration::from_secs(5));
    let slot = Slot::new();
    reaper.adopt(1, Box::new(Recorded(log.clone())), slot.clone(), Vec::new());
    wait_for("freed", Duration::from_secs(2), || slot.phase() == SlotPhase::Free);
    let log = log.lock().unwrap().clone();
    let at = |what| log.iter().position(|&e| e == what);
    assert!(at("killed").is_some() && at("killed") < at("reaped"), "{log:?}");
    assert_eq!(log, ["seen", "killed", "reaped"]);

    // Reaped elsewhere (ECHILD): its number is not signalled.
    struct Gone(Arc<Mutex<Vec<&'static str>>>);
    impl Exit for Gone {
        fn look(&mut self) -> Look {
            Look::Gone
        }
        fn kill_group(&self) {
            self.0.lock().unwrap().push("killed");
        }
        fn reap(&mut self) -> String {
            self.0.lock().unwrap().push("reaped");
            String::new()
        }
    }
    let log = Arc::new(Mutex::new(Vec::new()));
    let slot = Slot::new();
    reaper.adopt(2, Box::new(Gone(log.clone())), slot.clone(), Vec::new());
    wait_for("freed", Duration::from_secs(2), || slot.phase() == SlotPhase::Free);
    assert!(log.lock().unwrap().is_empty(), "neither signalled nor reaped");
    assert_eq!(reaper.exit_of(2).as_deref(), Some("gone"));

    // The real thing: a leader seen exited stays unreaped until reaped.
    let mut e = ChildExit { pgid: 0, child: std::process::Command::new("true").spawn().unwrap() };
    wait_for("exited", Duration::from_secs(3), || e.look() == Look::Exited);
    assert_eq!(e.look(), Look::Exited, "looking doesn't reap");
    assert_eq!(e.reap(), "exit 0");
    // Reaped: ECHILD is Gone, never Running.
    assert_eq!(e.look(), Look::Gone);
}

/// N199-01: helper ids are unique across windows, for the app-wide exits.
#[test]
fn helper_ids_are_unique_across_windows() {
    let (mut a, mut b) = (sup("fake:ok"), sup("fake:ok"));
    a.open(&doc(1, vec![1])).unwrap();
    b.open(&doc(1, vec![1])).unwrap();
    let (ia, ib) = (a.helper().unwrap().id(), b.helper().unwrap().id());
    assert_ne!(ia, ib);
    assert_eq!((ia >> 32, ib >> 32), (u64::from(std::process::id()), u64::from(std::process::id())));
    a.shutdown();
    b.shutdown();
}

/// R199-01, deterministically: the parent's end of the helper's stderr is
/// swapped for /dev/zero, which never runs dry (a drain that reads until
/// EAGAIN never returns), then a page is asked for. The operation must
/// still end with its reply, at its deadline, or at a cancel.
fn under_a_stderr_that_never_runs_dry(case: &'static str) -> (Result<(), PdfError>, Duration) {
    let (started, go) = mpsc::channel();
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let mut s = sup("helper");
        let d = doc(1, if case == "reply" { roles::letter() } else { roles::laughs() });
        s.open(&d).unwrap();
        let zero = std::os::fd::OwnedFd::from(std::fs::File::open("/dev/zero").unwrap());
        s.helper.as_mut().expect("a helper").stderr = Some(std::process::ChildStderr::from(zero));
        let _ = started.send(s.wake.clone());
        let t = Instant::now();
        let r = s.render(&d, 0, 1.0, 64, 64).map(|_| ());
        let _ = tx.send((r, t.elapsed()));
        s.shutdown();
    });
    let wake = go.recv_timeout(Duration::from_secs(10)).expect("opened");
    if case == "cancel" {
        std::thread::sleep(Duration::from_millis(200));
        wake.cancel();
    }
    rx.recv_timeout(Duration::from_secs(5)).unwrap_or_else(|_| panic!("{case}: held by the drain"))
}

#[test]
fn a_reply_is_not_held_by_a_stderr_that_never_runs_dry() {
    let (r, took) = under_a_stderr_that_never_runs_dry("reply");
    assert!(r.is_ok(), "{r:?}");
    assert!(took < Duration::from_millis(1500), "{took:?}");
}

#[test]
fn the_deadline_is_met_under_a_stderr_that_never_runs_dry() {
    let (r, took) = under_a_stderr_that_never_runs_dry("deadline");
    assert_eq!(failure(r), Failure::Deadline(Phase::Read));
    assert!(took < Duration::from_millis(2000), "page_time 1500 ms: {took:?}");
}

#[test]
fn a_cancel_lands_under_a_stderr_that_never_runs_dry() {
    let (r, took) = under_a_stderr_that_never_runs_dry("cancel");
    assert_eq!(failure(r), Failure::Cancelled);
    assert!(took < Duration::from_millis(700), "cancelled at 200 ms: {took:?}");
}

/// R199-01: the wake pipe's drain is bounded too.
#[test]
fn the_wake_drain_is_bounded() {
    use std::os::fd::IntoRawFd;
    let mut w = Wake::new().unwrap();
    let zero = std::fs::File::open("/dev/zero").unwrap().into_raw_fd();
    let old = std::mem::replace(&mut Arc::get_mut(&mut w).unwrap().r, zero);
    // SAFETY: the pipe's read end, ours and no longer referenced.
    unsafe { libc::close(old) };
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        w.drain();
        let _ = tx.send(());
    });
    rx.recv_timeout(Duration::from_secs(2)).expect("the drain returned");
}

// ---- P3b-1b slice 3a: a wire PDF's Open, streamed (`p3b-source.md` §5) ----

use std::sync::Weak;

/// Standard padded base64.
fn b64(bytes: &[u8]) -> String {
    const A: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for c in bytes.chunks(3) {
        let v = (u32::from(c[0]) << 16) | (u32::from(*c.get(1).unwrap_or(&0)) << 8) | u32::from(*c.get(2).unwrap_or(&0));
        for k in 0..4 {
            out.push(if k <= c.len() { A[((v >> (18 - 6 * k)) & 63) as usize] as char } else { '=' });
        }
    }
    out
}

/// A wire PDF of `text`, its checked length `len`: lent, its source
/// watched through a `Weak`.
fn wire_as(id: u32, text: String, len: u32) -> (DocBytes, Weak<String>) {
    let (src, weak) = Lend::detached(text);
    (DocBytes { doc: id, gen_: 1, bytes: DocSource::Wire { src, len } }, weak)
}

fn wire(id: u32, bytes: &[u8]) -> (DocBytes, Weak<String>) {
    wire_as(id, b64(bytes), bytes.len() as u32)
}

/// `sup_with(cfg)`, its stream buffers reserved from a budget of `cap`.
fn sup_work(cfg: Config, cap: usize) -> (Supervisor, Reserve) {
    let mut s = sup_with(cfg);
    let work = Reserve::own(cap);
    s.set_work(work.clone());
    (s, work)
}

/// §5: the `pattern` fake sees exactly the decoded bytes, in order, in
/// chunk frames of at most `CHUNK`, for lengths around the chunk edges.
/// One buffer, at most a chunk, is reserved from the window's work budget
/// and given back; the source goes with its job.
#[test]
fn a_wire_pdf_streams_its_decoded_bytes_in_order_through_one_buffer() {
    for len in [1, 2, 3, 4, 5, proto::CHUNK - 1, proto::CHUNK, proto::CHUNK + 1, 2 * proto::CHUNK + 2] {
        let (mut s, work) = sup_work(config("fake:pattern"), FILE_WORK_BYTES);
        let w = work.witness();
        let (d, weak) = wire(1, &roles::pattern(len));
        let info = s.open(&d).unwrap_or_else(|e| panic!("{len}: {e:?}"));
        assert_eq!(info.sizes.len(), 1, "{len}");
        assert_eq!(w.peak(), len.min(proto::CHUNK), "{len}: one buffer, at most a chunk");
        assert_eq!(w.held(), 0, "{len}: its guard back");
        assert_eq!(s.doc_infos(), [(1, 1)]);
        drop(d);
        assert!(weak.upgrade().is_none(), "{len}: its source let go with its job");
        s.shutdown();
    }
}

/// §5: short writes and `EAGAIN` keep the frame's place in the one buffer.
/// A one-page pipe read a byte at a time, across a chunk's edge.
#[test]
fn a_wire_pdf_streams_through_short_writes() {
    let mut cfg = config("fake:pattern_slow");
    cfg.open_time = Duration::from_secs(60);
    let (mut s, work) = sup_work(cfg, FILE_WORK_BYTES);
    for (id, len) in [(1, 3 * 4096 + 7), (2, proto::CHUNK + 4099)] {
        let (d, _) = wire(id, &roles::pattern(len));
        s.open(&d).unwrap_or_else(|e| panic!("{len}: {e:?}"));
        assert_eq!(work.witness().held(), 0);
    }
    assert_eq!(s.spawns, 1);
    s.shutdown();
}

/// §5: a source that doesn't stream as exactly its checked length (a
/// claimed length one off either way, interior padding, a space) is a
/// mismatch: the helper, holding half an Open, is ended; the failure is
/// remembered; the guard and the source go.
#[test]
fn a_wire_pdf_that_doesnt_stream_as_its_length_is_a_mismatch() {
    let p = roles::pattern(proto::CHUNK + 6);
    let n = p.len() as u32;
    let spaced = {
        let mut t = b64(&p);
        t.replace_range(40..41, " ");
        t
    };
    let cases = [
        ("one longer", b64(&p), n + 1),
        ("one shorter", b64(&p), n - 1),
        ("interior padding", [b64(&p[..3]), "QQ==".into(), b64(&p[..3])].concat(), 7),
        ("a space", spaced, n),
    ];
    for (case, text, len) in cases {
        let (mut s, work) = sup_work(config("fake:pattern"), FILE_WORK_BYTES);
        let (d, weak) = wire_as(1, text, len);
        assert_eq!(failure(s.open(&d)), Failure::Mismatch, "{case}");
        assert!(s.helper().is_none(), "{case}: ended");
        assert_eq!(s.spawns, 1, "{case}");
        assert_eq!(failure(s.open(&d)), Failure::Mismatch, "{case}: remembered");
        assert_eq!(s.spawns, 1, "{case}: not tried again");
        assert_eq!(work.witness().held(), 0, "{case}: its guard back");
        drop(d);
        assert!(weak.upgrade().is_none(), "{case}");
        s.shutdown();
    }
}

/// §5: the stream buffer's guard is refused before anything is spawned or
/// written (`NoWork`, not remembered); a document whose bytes are whole
/// needs none; with room, the same Open goes.
#[test]
fn the_stream_buffer_is_refused_before_anything_is_written() {
    let (mut s, work) = sup_work(config("fake:pattern"), 100);
    let (d, _) = wire(1, &roles::pattern(1000));
    assert_eq!(s.open(&d), Err(PdfError::NoWork));
    assert_eq!((s.spawns, work.witness().held()), (0, 0), "nothing spawned or held");
    s.open(&doc(2, roles::pattern(1000))).expect("bytes whole need no buffer");
    let (small, _) = wire(3, &roles::pattern(100));
    s.open(&small).expect("a buffer that fits");
    s.set_work(Reserve::own(FILE_WORK_BYTES));
    s.open(&d).expect("not remembered: with room, it goes");
    s.shutdown();
}

/// Shady #214 (R214-01): a document the helper has open needs no stream
/// buffer. With its window's work budget all taken, its Open and Render
/// still answer from the helper, touching the LRU, streaming nothing. A
/// new document, another generation, one the helper closed and one after
/// the helper retired are each refused `NoWork` before the helper is
/// touched: no request, no spawn, its open set as it was.
#[test]
fn a_document_the_helper_has_open_needs_no_stream_buffer() {
    let (mut s, work) = sup_work(config("fake:ok"), FILE_WORK_BYTES);
    let w = work.witness();
    let (a, _) = wire(1, &roles::pattern(1000));
    let (b, _) = wire(2, &roles::pattern(1000));
    s.open(&a).unwrap();
    s.open(&b).unwrap();
    let open = |s: &Supervisor| s.helper().map(|h| h.open.clone()).unwrap_or_default();
    let reqs = |s: &Supervisor| s.helper().map_or(0, |h| h.req);
    assert_eq!((open(&s), w.held()), (vec![(1, 1), (2, 1)], 0));
    let all = work.guard(FILE_WORK_BYTES).expect("the whole budget");
    // Open needs no exchange; Render needs its own.
    let r0 = reqs(&s);
    assert_eq!(s.open(&a).map(|i| i.sizes.len()), Ok(1), "a cached Open");
    assert_eq!((open(&s), reqs(&s)), (vec![(2, 1), (1, 1)], r0), "touched; nothing sent");
    assert!(s.render(&b, 0, 1.0, 10, 10).is_ok(), "a cached Render");
    assert_eq!((open(&s), reqs(&s)), (vec![(1, 1), (2, 1)], r0 + 1), "touched; the Render alone");
    assert_eq!((w.held(), w.peak()), (FILE_WORK_BYTES, FILE_WORK_BYTES), "no buffer reserved");
    let still = |s: &Supervisor, case: &str, set: Vec<(u32, u32)>, r: u32| {
        assert_eq!((open(s), s.doc_infos(), reqs(s), s.spawns), (set.clone(), set, r, 1), "{case}: untouched");
    };
    let (c, _) = wire(3, &roles::pattern(1000));
    assert_eq!(s.open(&c), Err(PdfError::NoWork), "a new document");
    assert_eq!(s.render(&c, 0, 1.0, 10, 10).err(), Some(PdfError::NoWork), "a new document's Render");
    still(&s, "new", vec![(1, 1), (2, 1)], r0 + 1);
    let (mut a2, _) = wire(1, &roles::pattern(1000));
    a2.gen_ = 2;
    assert_eq!(s.open(&a2), Err(PdfError::NoWork), "another generation");
    assert_eq!(s.render(&a2, 0, 1.0, 10, 10).err(), Some(PdfError::NoWork), "another generation's Render");
    still(&s, "generation", vec![(1, 1), (2, 1)], r0 + 1);
    s.close(2, 1);
    let r1 = reqs(&s);
    assert_eq!(s.open(&b), Err(PdfError::NoWork), "closed in the helper");
    assert_eq!(s.render(&b, 0, 1.0, 10, 10).err(), Some(PdfError::NoWork), "closed in the helper: its Render");
    still(&s, "closed", vec![(1, 1)], r1);
    s.retire();
    assert_eq!(s.open(&a), Err(PdfError::NoWork), "the helper retired");
    assert_eq!(s.render(&a, 0, 1.0, 10, 10).err(), Some(PdfError::NoWork), "the helper retired: its Render");
    assert_eq!((s.helper().is_none(), s.doc_infos(), s.spawns), (true, vec![], 1), "nothing spawned");
    drop(all);
    assert_eq!(w.held(), 0, "the budget back");
    // Never remembered: with room, each goes.
    for d in [&a, &b, &c, &a2] {
        assert!(s.render(d, 0, 1.0, 10, 10).is_ok(), "doc {} gen {}", d.doc, d.gen_);
    }
    assert_eq!(w.held(), 0);
    s.shutdown();
}

/// §5: one deadline for the whole Open, set before the first pull and
/// never reset by one; a cancel between pulls ends it too.
#[test]
fn a_wire_open_has_one_deadline_and_a_cancel_between_its_pulls() {
    let p = roles::pattern(6 * proto::CHUNK);
    // A chunk every 300 ms: six of them take longer than the deadline.
    let mut cfg = config("fake:pattern_drip");
    cfg.open_time = Duration::from_millis(1000);
    let (mut s, work) = sup_work(cfg, FILE_WORK_BYTES);
    // Its helper up first, so the clock is the Open's alone.
    s.open(&doc(2, roles::pattern(1))).expect("a small one");
    let (d, _) = wire(1, &p);
    let t = Instant::now();
    assert!(matches!(failure(s.open(&d)), Failure::Deadline(_)), "never reset by a pull");
    let took = t.elapsed();
    assert!(took >= Duration::from_millis(1000) && took < Duration::from_millis(1700), "one deadline: {took:?}");
    assert_eq!(work.witness().held(), 0);
    // A cancel, mid-stream.
    let mut cfg = config("fake:pattern_drip");
    cfg.open_time = Duration::from_secs(30);
    let (mut s, work) = sup_work(cfg, FILE_WORK_BYTES);
    s.open(&doc(2, roles::pattern(1))).expect("a small one");
    let wake = s.wake.clone();
    let t = Instant::now();
    let canceller = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(700));
        wake.cancel();
    });
    assert_eq!(failure(s.open(&d)), Failure::Cancelled);
    assert!(t.elapsed() < Duration::from_secs(3), "{:?}", t.elapsed());
    canceller.join().unwrap();
    assert_eq!(work.witness().held(), 0);
}

/// §6, Shady round 4: `DocInfo`'s keys are the helper-open set after an
/// explicit Close, the LRU past `DOCS_OPEN`, a generation replacing one, a
/// failure, retirement (idle's path), CPU retirement and shutdown; each
/// is reopened after and answers; failure records outlive every one.
#[test]
fn doc_infos_are_the_helper_open_set_on_every_path() {
    let open_set = |s: &Supervisor| {
        let mut o = s.helper().map(|h| h.open.clone()).unwrap_or_default();
        o.sort_unstable();
        o
    };
    let mut s = sup("fake:ok");
    let kept = |s: &Supervisor, doc| s.failed.contains_key(&FailKey { doc, gen_: 1, page: None });
    // A failure record: past DOC_MAX, the helper untouched.
    assert_eq!(s.open(&wire_as(9, "AAAA".into(), proto::DOC_MAX + 1).0), Err(PdfError::TooLarge));
    for id in 1..=3 {
        s.open(&doc(id, vec![1])).unwrap();
        assert_eq!(s.doc_infos(), open_set(&s), "LRU at {id}");
    }
    assert_eq!(s.doc_infos(), [(2, 1), (3, 1)], "the LRU's Close");
    s.close(3, 1);
    assert_eq!((s.doc_infos(), open_set(&s)), (vec![(2, 1)], vec![(2, 1)]), "Close");
    s.open(&DocBytes { doc: 2, gen_: 2, bytes: vec![1].into() }).unwrap();
    assert_eq!((s.doc_infos(), open_set(&s)), (vec![(2, 2)], vec![(2, 2)]), "a generation");
    s.retire();
    assert!(s.doc_infos().is_empty() && s.helper().is_none(), "retired");
    assert_eq!(s.open(&doc(1, vec![1])).unwrap().sizes, [(612.0, 792.0)], "reopened");
    assert_eq!(s.doc_infos(), open_set(&s));
    // A failure (the helper ended): a mismatch.
    let (bad, _) = wire_as(5, b64(&[1, 2, 3]), 4);
    assert_eq!(failure(s.open(&bad)), Failure::Mismatch);
    assert!(s.doc_infos().is_empty() && s.helper().is_none(), "failed");
    s.open(&doc(1, vec![1])).unwrap();
    assert_eq!(s.doc_infos(), [(1, 1)]);
    s.shutdown();
    assert!(s.doc_infos().is_empty(), "shut down");
    assert!(kept(&s, 9) && kept(&s, 5), "failure records outlive DocInfo");
    // CPU retirement, after every operation.
    let mut cfg = config("fake:ok");
    cfg.cpu_recycle = Duration::ZERO;
    let mut s = sup_with(cfg);
    for round in 1..=2 {
        assert_eq!(s.open(&doc(1, vec![1])).unwrap().sizes.len(), 1, "round {round}");
        assert!(s.doc_infos().is_empty() && s.helper().is_none(), "round {round}: recycled");
        assert_eq!(s.recycles, round);
    }
}
