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
        build: proto::BUILD,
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
    assert_eq!(row(&|h| h.build ^= 1, &a), Err("build".into()));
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
    fn try_exit(&mut self) -> Option<String> {
        self.exit.load(Ordering::SeqCst).then(|| "exit 0".into())
    }
    fn kill_group(&self) {
        self.kills.fetch_add(1, Ordering::SeqCst);
    }
}

fn withheld() -> (Box<Withheld>, Arc<AtomicBool>, Arc<std::sync::atomic::AtomicUsize>) {
    let exit = Arc::new(AtomicBool::new(false));
    let kills = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    (Box::new(Withheld { exit: exit.clone(), kills: kills.clone() }), exit, kills)
}

/// An exit that takes its time going away.
struct SlowToDrop;

impl Exit for SlowToDrop {
    fn try_exit(&mut self) -> Option<String> {
        Some("exit 0".into())
    }
    fn kill_group(&self) {}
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
        ("fake:h_build", 0, "build"),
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
    let svc = Service::start(config("fake:never_reply"), Duration::from_secs(60), reaper.clone(), helpers.clone(), rasters).unwrap();
    let (tx, rx) = mpsc::channel();
    svc.send(Job::Open(doc(1, vec![1]), tx.clone()));
    svc.send(Job::Open(doc(2, vec![1]), tx));
    std::thread::sleep(Duration::from_millis(300));
    assert_eq!(helpers.used(), config("x").charge_bytes(), "one helper, charged");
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
    svc.send(Job::Render { doc: doc(1, vec![1]), page: 0, scale: 1.0, box_w: 10, box_h: 10, reply: tx });
    rx.recv().unwrap().unwrap();
    assert_eq!(status().spawns, 2, "respawned and reopened for the page");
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
