//! D2's trace family 1 (app-control DESIGN §6): retry and routing, through
//! the pinned relay and its CLI, every attempt a separate `synaps-desk`
//! process (`control_harness`: the relay, the daemon, the desk and the
//! CLI, as the families play them).
//!
//! Every case asserts §3.6's exact code, in the CLI's JSON and as its exit
//! (`Code::exit`), and at most one commit per id; the run ends by checking
//! that over every id the desks ran.
//!
//! **The waits** (§3.5, G4): a call the desk holds while something under
//! way clears (`Win::wait`) gives the traces Shady #233 left open: a join
//! while Waiting; `cancelled: disconnected`, then a retry that runs once;
//! two waiters, one disconnecting (the other's attempt lives) and one out
//! of time (`in_progress`, then the true outcome).
//!
//! **Older than H on this boot** needs a boot clock older than H. CI runs
//! the family again in a time namespace with the boot clock 2 h on, and
//! `DESK_TRACE_REQUIRE_EXPIRY=1`: there the case must run, not be skipped.

mod control_harness;

#[cfg(unix)]
mod unix {
    use super::control_harness::relay::*;
    use cards_spec::control::RequestId;
    use synaps_client::control::table::Is;

    /// Id `x`'s entry at the desk: its state and its waiters.
    fn entry(ui: &Ui, x: &str) -> Option<(Is, u8)> {
        ui.desk.table().get(&RequestId::parse(x).unwrap()).map(|e| (e.is, e.waiters))
    }

    /// The desk's turns until id `x`'s entry is `want`.
    fn until_entry(ui: &mut Ui, x: &str, want: (Is, u8), what: &str) {
        let by = Instant::now() + Duration::from_secs(10);
        while entry(ui, x) != Some(want) {
            assert!(Instant::now() < by, "{what}: {x} is {:?}", entry(ui, x));
            ui.pump(Duration::from_millis(10));
        }
    }

    /// Id `x`'s commits.
    fn commits(ui: &Ui, x: &str) -> usize {
        ui.win.committed.iter().filter(|i| *i == x).count()
    }

    pub(super) fn family1(ext_bin: &Path, cli_bin: &Path) -> Vec<String> {
        let home = Home::new();
        daemon(&home);
        let cli = Cli { bin: cli_bin.into(), sock: home.sock(), home: home.dir.clone() };
        let mut run = Run { home, bins: (ext_bin.into(), cli_bin.into()), cli, lines: Vec::new() };
        // Before the relay starts: its stand-in removes the socket path.
        run.case("harness_bounds", |r| harness_bounds(&r.home));
        let mut ext = Ext::start(&run.home, &run.bins.0);
        let mut ui = Ui::start(&run.home.sock(), 1);
        ui.ready();
        let g = ui.any();
        run.cli.routed(&mut ui, g);
        let mut ids = BTreeMap::new();

        run.case("lost_reply", |r| {
            let x = r.cli.mint();
            let args = split(&["--request-id", &x]);
            let mut c = r.cli.spawn(&args);
            let held = ui.next_call(Duration::from_secs(10));
            // The reply's reader goes before the UI reaches the call.
            c.kill();
            ui.turn(held);
            assert_eq!(ui.win.committed, std::slice::from_ref(&x), "committed, its reply lost");
            let a = r.cli.attempt(&mut ui, &args);
            a.is("ok", "the resend");
            assert_eq!(
                (a.out["replayed"].clone(), a.out["result"].clone(), a.out["rev"].clone()),
                (json!(true), json!({ "pane": "p2" }), json!(1))
            );
            assert_eq!(ui.win.ran, std::slice::from_ref(&x), "run once");
            ids.insert("lost", x);
        });

        run.case("conflict", |r| {
            let x = ids["lost"].clone();
            let other_op: [&str; 6] = ["--request-id", &x, "pane", "split", "--side", "left"];
            r.cli.attempt(&mut ui, &other_op).is("conflict", "another op (the desk's table)");
            r.cli.attempt(&mut ui, &split(&["--request-id", &x, "--window", "w2"])).is("conflict", "another window (the relay's log)");
            r.cli.attempt(&mut ui, &split(&["--request-id", &x, "--pane", "p1"])).is("conflict", "a target given (the desk's op)");
            assert_eq!(ui.win.ran.len(), 1, "nothing more ran");
        });

        run.case("cancelled_deadline_then_once", |r| {
            let x = r.cli.mint();
            let c = r.cli.spawn(&split(&["--request-id", &x, "--timeout", "300ms"]));
            let held = ui.next_call(Duration::from_secs(10));
            let ToDesk::Call { at, call, .. } = &held else { unreachable!() };
            assert_eq!(call.deadline_ms, 300);
            // The UI reaches it past its deadline, within the CLI's 2 s grace.
            ui.busy_until(*at + Duration::from_millis(400));
            ui.turn(held);
            ended(&mut ui, c).is("cancelled: deadline", "reached late");
            assert!(!ui.win.ran.contains(&x), "it never ran");
            let a = r.cli.attempt(&mut ui, &split(&["--request-id", &x]));
            a.is("ok", "resent");
            assert_eq!(a.out.get("replayed"), None, "run now, not replayed");
            r.cli.attempt(&mut ui, &split(&["--request-id", &x])).is("ok", "again: replayed");
            assert_eq!(ui.win.ran.iter().filter(|i| **i == x).count(), 1, "run once");
            ids.insert("deadline", x);
        });

        run.case("timeout_then_once", |r| {
            let x = r.cli.mint();
            let c = r.cli.spawn(&split(&["--request-id", &x, "--timeout", "300ms"]));
            let held = ui.next_call(Duration::from_secs(10));
            // The UI stays away past the CLI's grace: it answers `timeout`,
            // and the relay withdraws the waiter.
            ended(&mut ui, c).is("timeout", "no reply by the deadline and its grace");
            ui.turn(held);
            assert!(!ui.win.ran.contains(&x), "reached after its deadline: never run");
            let a = r.cli.attempt(&mut ui, &split(&["--request-id", &x]));
            a.is("ok", "resent");
            assert_eq!(a.out.get("replayed"), None);
            assert_eq!(ui.win.ran.iter().filter(|i| **i == x).count(), 1, "run once");
        });

        run.case("join_while_waiting", |r| {
            let x = r.cli.mint();
            ui.win.wait = true;
            let a = r.cli.spawn(&split(&["--request-id", &x, "--wait", "20s"]));
            let first = ui.next_call(Duration::from_secs(10));
            ui.turn(first);
            assert_eq!(entry(&ui, &x), Some((Is::Waiting, 1)), "held: reserved, not run");
            let b = r.cli.spawn(&split(&["--request-id", &x, "--wait", "20s"]));
            let second = ui.next_call(Duration::from_secs(10));
            ui.turn(second);
            assert_eq!(entry(&ui, &x), Some((Is::Waiting, 2)), "the second CLI joined it");
            ui.clear();
            let (a, b) = (ended(&mut ui, a), answered(b));
            a.is("ok", "the first waiter");
            b.is("ok", "the joined waiter: the same outcome");
            assert_eq!((a.out["result"].clone(), b.out.get("replayed")), (b.out["result"].clone(), None), "one outcome");
            assert_eq!(ui.win.ran.iter().filter(|i| **i == x).count(), 2, "refused for now once, then run once");
            assert_eq!(commits(&ui, &x), 1);
        });

        run.case("cancelled_disconnected_then_once", |r| {
            let x = r.cli.mint();
            ui.win.wait = true;
            let mut c = r.cli.spawn(&split(&["--request-id", &x, "--wait", "20s"]));
            let held = ui.next_call(Duration::from_secs(10));
            ui.turn(held);
            // Its CLI closes: the relay withdraws its waiter (desk.cancel),
            // the last one.
            c.kill();
            until_entry(&mut ui, &x, (Is::Cancelled(Why::Disconnected), 0), "the last waiter withdrawn");
            assert!(!ui.desk.waiting(), "nothing held");
            ui.win.wait = false;
            let a = r.cli.attempt(&mut ui, &split(&["--request-id", &x]));
            a.is("ok", "resent: judged afresh");
            assert_eq!(a.out.get("replayed"), None, "run now");
            assert_eq!(commits(&ui, &x), 1, "run once");
        });

        run.case("two_waiters_one_disconnects", |r| {
            let x = r.cli.mint();
            ui.win.wait = true;
            let mut a = r.cli.spawn(&split(&["--request-id", &x, "--wait", "20s"]));
            let first = ui.next_call(Duration::from_secs(10));
            ui.turn(first);
            let b = r.cli.spawn(&split(&["--request-id", &x, "--wait", "20s"]));
            let second = ui.next_call(Duration::from_secs(10));
            ui.turn(second);
            assert_eq!(entry(&ui, &x), Some((Is::Waiting, 2)));
            a.kill();
            until_entry(&mut ui, &x, (Is::Waiting, 1), "one waiter withdrawn, the entry still Waiting");
            ui.clear();
            ended(&mut ui, b).is("ok", "the other's attempt lived");
            assert_eq!(commits(&ui, &x), 1);
        });

        run.case("two_waiters_one_out_of_time", |r| {
            let x = r.cli.mint();
            ui.win.wait = true;
            let a = r.cli.spawn(&split(&["--request-id", &x, "--wait", "20s", "--timeout", "1s"]));
            let first = ui.next_call(Duration::from_secs(10));
            ui.turn(first);
            let b = r.cli.spawn(&split(&["--request-id", &x, "--wait", "20s"]));
            let second = ui.next_call(Duration::from_secs(10));
            ui.turn(second);
            ended(&mut ui, a).is("in_progress", "its deadline passed while the other still waits");
            assert_eq!(entry(&ui, &x), Some((Is::Waiting, 1)), "the attempt lives");
            assert_eq!(commits(&ui, &x), 0, "nothing ran for it");
            ui.clear();
            ended(&mut ui, b).is("ok", "the other waiter");
            let again = r.cli.attempt(&mut ui, &split(&["--request-id", &x]));
            again.is("ok", "the first one's retry: the true outcome");
            assert_eq!(again.out["replayed"], json!(true));
            assert_eq!(commits(&ui, &x), 1);
        });

        run.case("r3_1_refused_stop_new_grant", |r| {
            let refused = [
                (Fault::with(Code::Busy, Why::NeedsYou), "busy: needs_you"),
                (Fault::plain(Code::Stale), "stale"),
                (Fault::plain(Code::NotFound), "not_found"),
            ];
            let mut xs = Vec::new();
            for (f, said) in refused {
                let x = r.cli.mint();
                ui.win.refuse.insert(x.clone(), Failure::new(f, "refused, as the case says"));
                r.cli.attempt(&mut ui, &split(&["--request-id", &x])).is(said, "reserved, then refused");
                xs.push((x, said));
            }
            ui.stop();
            // §3.6's birth rule: an id minted while the window is Off.
            let born_off = r.cli.mint();
            let g = ui.any();
            r.cli.routed(&mut ui, g);
            let ran = ui.win.ran.len();
            for (x, said) in &xs {
                let a = r.cli.attempt(&mut ui, &split(&["--request-id", x]));
                a.is("cancelled: stopped", "the same id under the new grant");
                assert_eq!(a.out["error"]["detail"]["outcome"], json!(said), "{}", a.out);
            }
            r.cli.attempt(&mut ui, &split(&["--request-id", &born_off])).is("not_allowed: id_predates_grant", "minted while Off");
            assert_eq!(ui.win.ran.len(), ran, "none ran again");
            for (x, _) in &xs {
                assert!(!ui.win.committed.contains(x), "never committed");
            }
            assert!(!ui.win.ran.contains(&born_off));
        });

        run.case("ids", |r| {
            let x = r.cli.mint();
            let parts: Vec<&str> = x.splitn(4, '-').collect();
            let (boot_tag, ms, rand) = (parts[1], parts[2].parse::<u64>().unwrap(), parts[3]);
            let other: String = boot_tag.chars().map(|c| if c == '0' { '1' } else { '0' }).collect();
            let table = ui.desk.table().len();
            let cases = [
                (format!("r1-{other}-{ms}-{rand}"), "unknown_outcome: expired", "another boot"),
                (format!("r1-{boot_tag}-{}-{rand}", ms + 3_600_000), "bad_request", "from the future"),
                (format!("r1-{boot_tag}-{ms}-{}", &rand[..15]), "bad_request", "a random part under 64 bits"),
            ];
            for (id, said, what) in &cases {
                r.cli.attempt(&mut ui, &split(&["--request-id", id])).is(said, what);
            }
            // Older than H, on this boot: only once this host has been up
            // that long (CI's runner is fresh).
            match ms.checked_sub(HORIZON_MS + 60_000) {
                Some(old) => {
                    r.cli
                        .attempt(&mut ui, &split(&["--request-id", &format!("r1-{boot_tag}-{old}-{rand}")]))
                        .is("unknown_outcome: expired", "older than H");
                    println!("    older than H: checked");
                }
                None => {
                    assert!(
                        std::env::var_os("DESK_TRACE_REQUIRE_EXPIRY").is_none(),
                        "older than H: required here, but the boot clock is {} s old, under H + 1 min",
                        ms / 1_000
                    );
                    println!("    older than H: not checked (this host booted {} s ago, under H + 1 min)", ms / 1_000)
                }
            }
            assert_eq!(ui.desk.table().len(), table, "none reached the desk's table");
        });

        let unsent = run.cli.mint();
        run.case("reload_one_desk_holds_it", |r| {
            // One more, sent with `--desk` before the reload: its resend
            // names the same desk (the same op), and only that desk is asked.
            let mine = short(ui.me);
            let xd = r.cli.mint();
            r.cli.attempt(&mut ui, &split(&["--request-id", &xd, "--desk", &mine])).is("ok", "with --desk");
            ext.stop(&r.home);
            ext = Ext::start(&r.home, &r.bins.0);
            ui.ready();
            let a = r.cli.attempt(&mut ui, &split(&["--request-id", &ids["lost"]]));
            a.is("ok", "asked of the desk (desk.seen), routed there again");
            assert_eq!(a.out["replayed"], json!(true));
            let a = r.cli.attempt(&mut ui, &split(&["--request-id", &xd, "--desk", &mine]));
            a.is("ok", "with --desk: asked of that desk alone, routed there again");
            assert_eq!(a.out["replayed"], json!(true));
            for x in [&ids["lost"], &xd] {
                assert_eq!(ui.win.ran.iter().filter(|i| *i == x).count(), 1, "{x} run once");
            }
        });

        run.case("reload_no_desk_holds_it", |r| {
            r.cli
                .attempt(&mut ui, &split(&["--request-id", &unsent]))
                .is("unknown_outcome: relay_restarted", "minted before the reload, never sent");
            assert!(!ui.win.ran.contains(&unsent));
        });

        run.case("reload_several_desks", |r| {
            let p = Played::dial(&r.home.sock(), 0xab);
            let x = ids["deadline"].clone();
            let (mine, theirs) = (short(ui.me), short(p.id));
            r.cli.attempt(&mut ui, &split(&["--request-id", &x])).is("unknown_outcome: several_desks", "two desks say they hold it");
            // The relay's advice, `--desk`: the relay asks that desk alone
            // and routes there, but `--desk` is part of the target as given,
            // so of the op, and this id went first without one: the desk
            // answers `conflict` (an open question on the PR).
            let a = r.cli.attempt(&mut ui, &split(&["--request-id", &x, "--desk", &mine]));
            a.is("conflict", "--desk, where the first attempt named none");
            assert!(a.desk_named(), "the desk's answer: {}", a.out);
            // Routed there, it is pinned there: resent as first sent, it is
            // the desk's receipt; naming the other desk is the relay's
            // `conflict`.
            let a = r.cli.attempt(&mut ui, &split(&["--request-id", &x]));
            a.is("ok", "resent as first sent: the pinned desk's receipt");
            assert_eq!(a.out["replayed"], json!(true));
            let a = r.cli.attempt(&mut ui, &split(&["--request-id", &x, "--desk", &theirs]));
            a.is("conflict", "pinned: another desk named");
            assert_eq!(ui.win.ran.iter().filter(|i| **i == x).count(), 1);
            drop(p);
        });

        let mut first = Some(ui);
        let mut committed: Vec<String> = Vec::new();
        let mut ui = Ui::start(&run.home.sock(), 2);
        run.case("desk_gone_then_restarted", |r| {
            let gone = first.take().unwrap();
            let gone_me = gone.me;
            let ran = gone.win.ran.clone();
            committed.extend(gone.win.committed.iter().cloned());
            gone.close();
            let by = Instant::now() + Duration::from_secs(10);
            loop {
                let a = r.cli.attempt(&mut ui, &split(&["--request-id", &ids["lost"]]));
                if a.said() == "unknown_outcome: desk_gone" {
                    a.is("unknown_outcome: desk_gone", "its desk left");
                    break;
                }
                assert!(Instant::now() < by, "the relay never saw {gone_me} leave: {}", a.out);
            }
            // Another desk process (a restart is a new desk), Any on.
            let before = r.cli.mint();
            ui.ready();
            let g = ui.any();
            r.cli.routed(&mut ui, g);
            r.cli.attempt(&mut ui, &split(&["--request-id", &ids["lost"]])).is("unknown_outcome: desk_gone", "pinned to the old one");
            r.cli.attempt(&mut ui, &split(&["--request-id", &before])).is("not_allowed: id_predates_grant", "minted before the new grant");
            assert!(ui.win.ran.is_empty(), "nothing ran on the new desk");
            assert!(!ran.contains(&before));
        });

        run.case("rate_limited_before_reservation", |r| {
            ext.stop(&r.home);
            ext = Ext::start(&r.home, &r.bins.0);
            ui.ready();
            let g = ui.any();
            r.cli.routed(&mut ui, g);
            ui.win.busy = true;
            // Faster than the relay's 20, then 4 a second.
            let burst: Vec<Proc> = (0..40).map(|_| r.cli.spawn(&split(&[]))).collect();
            let attempts: Vec<Attempt> = burst.into_iter().map(|c| ended(&mut ui, c)).collect();
            let relay = attempts.iter().find(|a| a.said() == "rate_limited" && !a.desk_named()).expect("the relay's rate refused one");
            relay.is("rate_limited", "the relay's rate");
            let at_relay = relay.rid();
            // Then one at a time: the relay refills at 4 a second, the
            // desk's bucket at 2, so the desk refuses one.
            let by = Instant::now() + Duration::from_secs(20);
            let at_desk = loop {
                let a = r.cli.attempt(&mut ui, &split(&[]));
                if a.said() == "rate_limited" && a.desk_named() {
                    break a.rid();
                }
                assert!(Instant::now() < by, "the desk's bucket never refused one");
            };
            ui.stop();
            let g = ui.any();
            r.cli.routed(&mut ui, g);
            r.cli
                .attempt(&mut ui, &split(&["--request-id", &at_relay]))
                .is("not_allowed: id_predates_grant", "never logged: born before the new grant");
            // Logged under the old grant: the desk makes it Dead, once its
            // bucket lets a new id in.
            let by = Instant::now() + Duration::from_secs(10);
            loop {
                let a = r.cli.attempt(&mut ui, &split(&["--request-id", &at_desk]));
                if a.said() != "rate_limited" {
                    a.is("cancelled: grant_ended", "pinned to the grant STOP ended");
                    break;
                }
                assert!(Instant::now() < by, "the desk's bucket never refilled");
            }
            assert!(!ui.win.ran.contains(&at_relay) && !ui.win.ran.contains(&at_desk), "neither ever ran");
            ui.win.busy = false;
        });

        run.case("overloaded_before_reservation", |r| {
            let held: Vec<UnixStream> = (0..cards_spec::control::CLI_CONNS_MAX).map(|_| idle(&r.home.sock())).collect();
            let x = r.cli.mint();
            r.cli.attempt(&mut ui, &split(&["--request-id", &x])).is("overloaded", "a CLI connection past the relay's 64");
            drop(held);
            ui.stop();
            let g = ui.any();
            r.cli.routed(&mut ui, g);
            r.cli
                .attempt(&mut ui, &split(&["--request-id", &x]))
                .is("not_allowed: id_predates_grant", "never routed: born before the new grant");
            assert!(!ui.win.ran.contains(&x));
        });

        run.case("at_most_one_commit_per_id", |_| {
            let mut seen = std::collections::BTreeSet::new();
            for id in committed.iter().chain(&ui.win.committed) {
                assert!(seen.insert(id.clone()), "{id} committed twice");
            }
        });
        ext.stop(&run.home);
        ui.close();
        run.lines
    }
}

fn main() {
    #[cfg(unix)]
    let family: Option<control_harness::runner::Family> = Some(unix::family1);
    #[cfg(not(unix))]
    let family = None;
    control_harness::runner::main("control_family1", "family1", family);
}
