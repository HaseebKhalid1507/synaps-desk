//! D2's trace family 3 (app-control DESIGN §6): lifecycle, through the
//! pinned relay and its CLI (`control_harness`), every attempt a separate
//! `synaps-desk` process. STOP, a grant ending (Off), a desk disconnect and
//! a relay reload are each injected at each point the desk's side has
//! between a call's arrival and its answer's write:
//!
//! - **queued:** the `desk.call` is in the lane's queue, not yet turned;
//! - **a read built, not written:** its turn made the sealed reply, which
//!   the control thread hasn't written;
//! - **committed:** the verb committed, its id then resent;
//! - **held:** the verb reserved and held by a gate that clears without
//!   the agent (§4.4: G2 `needs_you`, G4 `attaching`, G5 `pointer`, whose
//!   lease ends by itself), its CLI waiting (§3.5).
//!
//! Asserted, with each answer's exact code and exit: nothing is admitted
//! after STOP or the grant's end (§4.5's linearization point), and a
//! queued call those find is never run; committed stays committed, and a
//! resend is its receipt again; Dead marks only work never admitted; a
//! dropped read is never written. A disconnect or a reload ends no grant:
//! a call queued across one may still run, once, and its resend says so.
//! A held call is answered by STOP or Off in their turn, as its entry
//! then stands (Dead, `stopped` or `grant_ended`, with no outcome before),
//! and its resend says so again; a disconnect or a reload takes its
//! waiter with the connection and leaves it `cancelled: disconnected`, so
//! its resend is judged afresh and runs once. Either way it is never run
//! while held, nor once what held it clears or its lease ends.
//!
//! The rest of §6's points are elsewhere or later. Reservation, admission
//! and commit are one UI turn, so nothing lands between them (§4.5: every
//! admission lies wholly before or after STOP). The first frame and a save
//! finishing are the window's (`control_trace3_ui_tests`), and so are a
//! navigation's waits, first frame and landing (4a,
//! `control_trace3_nav_ui_tests`). The gates' own verdicts are the app's
//! (`control_route_ui_tests`): here the app's handler stands in, holding
//! as each case says.

mod control_harness;

#[cfg(unix)]
mod unix {
    use super::control_harness::relay::*;
    use cards_spec::control::RequestId;
    use synaps_client::control::table::Is;

    #[derive(Clone, Copy, Debug, PartialEq)]
    enum Inject {
        Stop,
        Off,
        Disconnect,
        Reload,
    }

    const ALL: [Inject; 4] = [Inject::Stop, Inject::Off, Inject::Disconnect, Inject::Reload];

    impl Inject {
        fn name(self) -> &'static str {
            match self {
                Inject::Stop => "stop",
                Inject::Off => "off",
                Inject::Disconnect => "disconnect",
                Inject::Reload => "reload",
            }
        }

        /// It ends the grant: STOP or Off.
        fn ends_grant(self) -> bool {
            matches!(self, Inject::Stop | Inject::Off)
        }
    }

    /// `i`, now. STOP and Off end the window's only grant, so the lane
    /// closes with its queue, as the app's does. A disconnect is the lane's
    /// connection ending (`Lane::sever`), and the thread dials again. A
    /// reload is the relay's process ended and started again. Either of
    /// those two is over once the lane has told the UI its connection
    /// ended.
    fn inject(i: Inject, ui: &mut Ui, ext: &mut Ext, r: &Run) {
        match i {
            Inject::Stop => {
                ui.stop();
                ui.hang_up();
            }
            Inject::Off => {
                ui.off();
                ui.hang_up();
            }
            Inject::Disconnect => {
                ui.lane().sever();
                closed(ui);
            }
            Inject::Reload => {
                ext.stop(&r.home);
                closed(ui);
                *ext = Ext::start(&r.home, &r.bins.0);
            }
        }
    }

    /// Until the lane tells the UI its connection ended, other messages
    /// turned meanwhile.
    fn closed(ui: &mut Ui) {
        within(Duration::from_secs(10), "the lane told the UI its connection ended", || {
            match ui.rx.recv_timeout(Duration::from_millis(5)) {
                Ok(m @ ToDesk::Closed { .. }) => {
                    ui.turn(m);
                    Some(())
                }
                Ok(m) => {
                    ui.turn(m);
                    None
                }
                Err(_) => None,
            }
        });
    }

    /// Back to a lane through the relay, Any on, a grant routed: after STOP
    /// or Off the user switches Any on again (a new grant), and the app
    /// dials a new lane.
    fn resume(i: Inject, ui: &mut Ui, r: &mut Run) -> GrantId {
        if i.ends_grant() {
            let g = ui.any();
            ui.dial(&r.home.sock());
            ui.boot = None;
            ui.ready();
            r.cli.routed(ui, g);
            return g;
        }
        if i == Inject::Disconnect {
            // The same relay: its boot again, on a new connection.
            ui.boot = None;
        }
        ui.ready();
        let g = ui.desk.grant(w1()).expect("Any is still on");
        r.cli.routed(ui, g);
        g
    }

    /// What a call cut off by `i` is answered: the relay's
    /// `unknown_outcome: desk_gone` when the desk's connection went with
    /// the call in flight; the CLI's own `timeout` when the relay went
    /// (§5.5: a connection lost after routing). Both say: resend the same
    /// id.
    fn cut_off(i: Inject) -> &'static str {
        match i {
            Inject::Reload => "timeout",
            _ => "unknown_outcome: desk_gone",
        }
    }

    /// A gate that holds a call (§4.4), as the app's handler says it.
    #[derive(Clone, Copy, Debug)]
    enum Gate {
        /// G2: a pane or a side that needs the user.
        NeedsYou,
        /// G4: the user's own attach in flight.
        Attaching,
        /// G5: the pointer's lease, which ends by itself.
        Pointer,
    }

    const GATES: [Gate; 3] = [Gate::NeedsYou, Gate::Attaching, Gate::Pointer];

    /// G5's lease: the desk runs the call again when it ends.
    const LEASE: Duration = Duration::from_millis(300);

    impl Gate {
        fn name(self) -> &'static str {
            match self {
                Gate::NeedsYou => "g2_needs_you",
                Gate::Attaching => "g4_attaching",
                Gate::Pointer => "g5_pointer",
            }
        }

        /// Its `busy` reason, and when it clears at the latest if the app
        /// knows: only G5's lease ends by itself.
        fn holds(self) -> (Why, Option<Duration>) {
            match self {
                Gate::NeedsYou => (Why::NeedsYou, None),
                Gate::Attaching => (Why::Attaching, None),
                Gate::Pointer => (Why::Pointer, Some(LEASE)),
            }
        }
    }

    /// What a held call's own attempt is answered when `i` comes: STOP and
    /// Off answer it in their turn, as its entry then stands (§4.5); a
    /// disconnect or a reload takes its waiter with the connection.
    fn held_answer(i: Inject) -> &'static str {
        match i {
            Inject::Stop => "cancelled: stopped",
            Inject::Off => "cancelled: grant_ended",
            Inject::Disconnect | Inject::Reload => cut_off(i),
        }
    }

    /// A held call's entry once `i` came, with no waiter left: Dead, with
    /// no outcome before (it never had one), or Cancelled and retryable
    /// (§3.6's table and "Waiters").
    fn held_entry(i: Inject) -> Is {
        match i {
            Inject::Stop => Is::Dead(Why::Stopped, None),
            Inject::Off => Is::Dead(Why::GrantEnded, None),
            Inject::Disconnect | Inject::Reload => Is::Cancelled(Why::Disconnected),
        }
    }

    /// Id `x`'s entry at the desk: its state and its waiters.
    fn entry(ui: &Ui, x: &str) -> Option<(Is, u8)> {
        ui.desk.table().get(&RequestId::parse(x).unwrap()).map(|e| (e.is, e.waiters))
    }

    /// Id `x`'s commits.
    fn commits(ui: &Ui, x: &str) -> usize {
        ui.win.committed.iter().filter(|i| *i == x).count()
    }

    pub(super) fn family3(ext_bin: &Path, cli_bin: &Path) -> Vec<String> {
        let home = Home::new();
        daemon(&home);
        let cli = Cli { bin: cli_bin.into(), sock: home.sock(), home: home.dir.clone() };
        let mut run = Run { home, bins: (ext_bin.into(), cli_bin.into()), cli, lines: Vec::new() };
        let mut ext = Ext::start(&run.home, &run.bins.0);
        let mut ui = Ui::start(&run.home.sock(), 3);
        ui.ready();
        let g = ui.any();
        run.cli.routed(&mut ui, g);
        let mut every = Vec::new();
        // Held calls were judged (the handler said "for now"), never
        // admitted: `ran` has them, `committed` must not while Dead.
        let mut held = Vec::new();

        for i in ALL {
            run.case(&format!("queued_then_{}", i.name()), |r| {
                let x = r.cli.mint();
                let args = split(&["--request-id", &x]);
                let c = r.cli.spawn(&args);
                let held = ui.next_call(Duration::from_secs(10));
                inject(i, &mut ui, &mut ext, r);
                if i.ends_grant() {
                    // The queue went with the lane: never turned.
                    drop(held);
                } else {
                    // The queue outlives the connection: the UI reaches the
                    // call, its reply going nowhere.
                    ui.turn(held);
                }
                answered(c).is(cut_off(i), "cut off in flight");
                resume(i, &mut ui, r);
                let a = r.cli.attempt(&mut ui, &args);
                if i.ends_grant() {
                    a.is("cancelled: grant_ended", "resent under the new grant");
                    assert!(!ui.win.ran.contains(&x), "never run");
                } else {
                    a.is("ok", "resent: it ran, once");
                    assert_eq!(a.out["replayed"], json!(true), "{}", a.out);
                    assert_eq!(ui.win.ran.iter().filter(|y| **y == x).count(), 1, "run once");
                }
                every.push(x);
            });

            run.case(&format!("read_built_then_{}", i.name()), |r| {
                let c = r.cli.spawn(&["state"]);
                let held = ui.next_call(Duration::from_secs(10));
                let reply = ui.desk.turn(Instant::now(), held, &mut ui.win).expect("a read's reply");
                assert!(reply.seal.is_some() && reply.outcome.is_ok(), "built, sealed: {reply:?}");
                let want = match i {
                    // The grant moved before the thread wrote it: refused at
                    // the write (§4.5), then the lane closes.
                    Inject::Stop => {
                        ui.desk.stop();
                        ui.lane().reply(reply);
                        ui.hang_up();
                        "not_allowed: stopped"
                    }
                    Inject::Off => {
                        ui.desk.disable(w1());
                        ui.lane().reply(reply);
                        ui.hang_up();
                        "not_allowed: grant_ended"
                    }
                    // Its connection went: the reply goes with it.
                    Inject::Disconnect | Inject::Reload => {
                        inject(i, &mut ui, &mut ext, r);
                        ui.lane().reply(reply);
                        cut_off(i)
                    }
                };
                let a = answered(c);
                a.is(want, "a read built, then cut off");
                assert!(a.out.get("result").is_none(), "never written: {}", a.out);
                resume(i, &mut ui, r);
            });

            run.case(&format!("committed_then_{}", i.name()), |r| {
                let x = r.cli.mint();
                let args = split(&["--request-id", &x]);
                let first = r.cli.attempt(&mut ui, &args);
                first.is("ok", "committed");
                inject(i, &mut ui, &mut ext, r);
                resume(i, &mut ui, r);
                let a = r.cli.attempt(&mut ui, &args);
                a.is("ok", "resent");
                assert_eq!(a.out["replayed"], json!(true), "{}", a.out);
                assert_eq!((&a.out["result"], &a.out["rev"]), (&first.out["result"], &first.out["rev"]), "its receipt again");
                assert_eq!(ui.win.ran.iter().filter(|y| **y == x).count(), 1, "run once");
                every.push(x);
            });

            for gate in GATES {
                run.case(&format!("held_by_{}_then_{}", gate.name(), i.name()), |r| {
                    let x = r.cli.mint();
                    let (rev, ran) = (ui.win.rev, ui.win.ran.len());
                    (ui.win.wait, ui.win.wait_on) = (true, Some(gate.holds()));
                    let c = r.cli.spawn(&split(&["--request-id", &x, "--wait", "20s"]));
                    let call = ui.next_call(Duration::from_secs(10));
                    ui.turn(call);
                    assert_eq!(entry(&ui, &x), Some((Is::Waiting, 1)), "{gate:?}: held, reserved, not run");
                    assert_eq!((ui.win.ran.len(), commits(&ui, &x)), (ran + 1, 0), "{gate:?}: judged once, for now");
                    // G5's wake is the lease's end; the others' the waiter's
                    // time, unless an event clears them first.
                    let wake = ui.desk.next_wake().expect("a wake").saturating_duration_since(Instant::now());
                    assert_eq!(wake <= LEASE, gate.holds().1.is_some(), "{gate:?}: its wake in {wake:?}");
                    inject(i, &mut ui, &mut ext, r);
                    answered(c).is(held_answer(i), "the held call's own attempt");
                    assert_eq!(entry(&ui, &x), Some((held_entry(i), 0)), "{gate:?}: its entry");
                    assert!(!ui.desk.waiting(), "{gate:?}: nothing held");
                    // What held it clears, as the app's event says it
                    // (`Ui::clear`: the desk poked), and G5's lease runs
                    // out: nothing judges it again, nothing runs it.
                    let judged = ui.win.ran.len();
                    ui.clear();
                    std::thread::sleep(LEASE + Duration::from_millis(50));
                    ui.waits();
                    assert_eq!(
                        (ui.win.ran.len(), ui.win.rev, commits(&ui, &x)),
                        (judged, rev, 0),
                        "{gate:?}: not judged again, nothing committed, the user's state as it was"
                    );
                    resume(i, &mut ui, r);
                    let a = r.cli.attempt(&mut ui, &split(&["--request-id", &x]));
                    if i.ends_grant() {
                        a.is(held_answer(i), "resent: Dead, again with its why");
                        assert!(a.out["error"]["detail"].is_null(), "no outcome before: {}", a.out);
                        assert_eq!((ui.win.ran.len(), ui.win.rev, commits(&ui, &x)), (judged, rev, 0), "{gate:?}: never run");
                    } else {
                        a.is("ok", "resent: judged afresh");
                        assert_eq!(a.out.get("replayed"), None, "run now: {}", a.out);
                        assert_eq!((ui.win.rev, commits(&ui, &x)), (rev + 1, 1), "{gate:?}: run once");
                    }
                    ui.win.wait_on = None;
                    held.push(x);
                });
            }
        }

        run.case("at_most_one_commit_and_dead_never_admitted", |_| {
            let mut seen = std::collections::BTreeSet::new();
            for id in &ui.win.committed {
                assert!(seen.insert(id.clone()), "{id} committed twice");
            }
            for x in &every {
                let id = RequestId::parse(x).expect("an id");
                if let Some(h) = ui.desk.table().held(&id)
                    && h.is == EntryState::Dead
                {
                    assert!(!ui.win.ran.contains(x), "{x}: Dead, though it was admitted");
                }
            }
            for x in &held {
                let id = RequestId::parse(x).expect("an id");
                if ui.desk.table().held(&id).is_some_and(|h| h.is == EntryState::Dead) {
                    assert!(!ui.win.committed.contains(x), "{x}: Dead, though it committed");
                }
            }
        });
        ext.stop(&run.home);
        ui.close();
        run.lines
    }
}

fn main() {
    #[cfg(unix)]
    let family: Option<control_harness::runner::Family> = Some(unix::family3);
    #[cfg(not(unix))]
    let family = None;
    control_harness::runner::main("control_family3", "family3", family);
}
