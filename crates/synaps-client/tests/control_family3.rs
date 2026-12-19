//! D2's trace family 3 (app-control DESIGN §6): lifecycle, through the
//! pinned relay and its CLI (`control_harness`), every attempt a separate
//! `synaps-desk` process. STOP, a grant ending (Off), a desk disconnect and
//! a relay reload are each injected at each point the desk's side has
//! between a call's arrival and its answer's write:
//!
//! - **queued:** the `desk.call` is in the lane's queue, not yet turned;
//! - **a read built, not written:** its turn made the sealed reply, which
//!   the control thread hasn't written;
//! - **committed:** the verb committed, its id then resent.
//!
//! Asserted, with each answer's exact code and exit: nothing is admitted
//! after STOP or the grant's end (§4.5's linearization point), and a
//! queued call those find is never run; committed stays committed, and a
//! resend is its receipt again; Dead marks only work never admitted; a
//! dropped read is never written. A disconnect or a reload ends no grant:
//! a call queued across one may still run, once, and its resend says so.
//!
//! The rest of §6's points are elsewhere or later. Reservation, admission
//! and commit are one UI turn, so nothing lands between them (§4.5: every
//! admission lies wholly before or after STOP). The first frame and a save
//! finishing are the window's (`control_trace3_ui_tests`). Waiting comes
//! with D2b's G4 waits, and the landing with D2b-2's `session.open`.

mod control_harness;

#[cfg(unix)]
mod unix {
    use super::control_harness::relay::*;
    use cards_spec::control::RequestId;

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
                ui.desk.disable(w1());
                ui.publish();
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

    /// The process's answer once it ends, the desk taking no turns: the UI
    /// is in the middle of the case.
    fn answer(mut c: Child) -> Attempt {
        let status = within(Duration::from_secs(20), "synaps-desk ended", || c.try_wait().unwrap());
        let mut s = String::new();
        c.stdout.take().unwrap().read_to_string(&mut s).unwrap();
        let out = serde_json::from_str(s.trim()).unwrap_or_else(|e| panic!("not JSON ({e}): {s:?}"));
        Attempt { exit: status.code().expect("an exit"), out }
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
                answer(c).is(cut_off(i), "cut off in flight");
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
                let a = answer(c);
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
