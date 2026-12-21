//! App control's turn budget, measured (D2's 8a; app-control DESIGN §5.3
//! "Budget": at most 1 ms typical and 4 ms worst per turn, on the 10k-item
//! fixture and on 9 panes × 500 tabs). Only with the `control-budget`
//! feature, which no build the app ships has: it switches Any on and the
//! verbs live with no hand at the palette (CI checks the release binary
//! has no `--control-budget` in it, as it does the smoke's preset).
//!
//! `synaps-desktop --control-budget [--samples N] [--warm N]
//! [--max-us N] [--slow-turn-us N] [--json PATH]` runs the desk on gpui's
//! real headless platform, in a release build: its dispatcher, its
//! main-thread queue, a window that lays out and never paints. A thread of
//! this process plays the relay on a real socket, and the window's own
//! pump takes every turn, woken by the lane. What is timed is each pump
//! turn that did something: the whole `update_in` around
//! `AppView::control_turn` (naming, the table's turn or wake, replay and
//! dispatch, landings, the replies handed to the lane, the settle) and the
//! effects gpui flushes at its end ([`start`], [`end`]). The socket's
//! waits, the lane's thread and the frames drawn between calls are not in
//! it.
//!
//! Each case is one kind of call on one fixture, sent one at a time, each
//! answered before the next, `--warm` of them first and not counted, then
//! `--samples`. A turn's sample is matched to its call by the lane's
//! frame id (each send its own): nothing is dropped, and a sample of
//! another outcome (a reservation's `rate_limited`, say) is its own case,
//! said and gated like the rest. Every call of a case must answer the
//! case's outcome ([`CASES`]; a `rate_limited` is sent again once its time
//! is up), the phase's first above all; at least 90 % of `--samples` must
//! pair with their turns; and the run must say exactly [`CASES`], none
//! missing and none besides but a case's `rate_limited` ([`exactly`]).
//! Else the run is an error (exit 2), naming the answer: a case can't
//! disappear and pass, nor a refusal hide in one.
//!
//! **The user, idle:** before the first call, the window draws a frame,
//! the pointer moves once outside it (no button held, no lease on any
//! region), and frames are drawn until nothing is under way (G4): the
//! fixture's split lands its flight. Headless, nothing draws a frame
//! unless asked, so without this the flight never lands and every call is
//! `busy: gesture`. Any's switch starts the watch knowing no button
//! (6b-3, `crate::buttons`): GPUI's headless platform names its
//! compositor `headless` whatever `DISPLAY` says, so the watch reads its
//! events as synthetic ones, and the move says all five released. No
//! X11 probe is asked, so none seeds G5's lease on every region: no case
//! measures one. Checked, or the run is an error.
//!
//! - **items:** two panes, as the user split them: the first holds the
//!   chat of 10k items or more (synthetic history) and is the agent's
//!   target; the second, empty, has the focus (G1 refuses an agent's call
//!   that touches the focused pane, rightly). `state`; `scroll.to` top and
//!   bottom of the first pane in turn, each checked to have moved its list
//!   there with the chat unchanged; a refusal (`pane.close` of a pane
//!   there isn't: `not_found`); the replay of a `scroll.to` checked to
//!   have committed; a `pane.split` of the first pane and the `pane.close`
//!   of the pane it made, in turn.
//! - **tabs:** then 9 panes × 500 tabs (the first pane still showing its
//!   10k items, checked; the focus where the user left it): `state` (cut
//!   to its 64 KiB, checked), `scroll.to`, a refusal, a replay. Each case
//!   says how full the audit's ring was when it began (reported, not a
//!   claim of the ring at its cap).
//! - **parked**, on each fixture (Shady #244 R3): the worst parked turn,
//!   the window's every waiting call judged again, dry, then one attempted
//!   for real (`run::parked`). Each call parks on the button the user
//!   holds, every button known, never on one not known (6b-3): checked.
//!
//! **Not measured here** (open under 8a): the control timer's work
//! (`control_timer`, `Desk::tick`, expiry), which runs in its own update
//! outside the pump; pump turns that took no call are counted and said,
//! never called timer samples. Nor an attach's landing, the replay table
//! at its cap, or the rest of a parked call's life: a look that judges
//! the parked calls unchanged and runs nothing (untimed: the turn returns
//! false), the sweep's later turns, one verdict changing among the rest,
//! a call arriving while the window's are all parked, a call woken by its
//! time.
//!
//! **Isolated:** before the app starts, the harness points `HOME` and the
//! XDG directories into its own temporary directory, and checks the
//! settings path (beside it the audit file) is in there: the audit's real
//! work (its lines serialised and handed to the file's thread, the file
//! written and rotated) runs on that copy, never the user's.
//!
//! The gate: every case's median (nearest rank) at most 1 ms, never one
//! pooled across cases; `--max-us` (the manual acceptance's, 4 ms) gates
//! every case's maximum too. p95, p99 and the maximum are said either way.
//! Exit 0 within the budget, 1 past it, naming the cases, 2 if the run
//! itself went wrong. `--slow-turn-us` spins in each timed turn: the
//! gate's own control, which must fail it.

/// The typical turn's budget, per case (§5.3).
pub(crate) const P50_US: f64 = 1_000.;

/// A timed turn: the lane's frame id of the call it took (none: a pump
/// turn that took no call), the parked calls it judged again, dry, before
/// anything else (Shady #244 R3), and its µs.
pub(crate) type Turn = (Option<u64>, usize, f64);

/// A case's numbers, in µs: nearest-rank percentiles of every sample.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Stats {
    pub(crate) n: usize,
    pub(crate) p50: f64,
    pub(crate) p95: f64,
    pub(crate) p99: f64,
    pub(crate) max: f64,
}

/// The `p`th percentile of sorted `s` by nearest rank: the smallest sample
/// at least `p` % of them are at or under.
pub(crate) fn rank(s: &[f64], p: f64) -> f64 {
    let k = ((p / 100.) * s.len() as f64).ceil() as usize;
    s[k.clamp(1, s.len()) - 1]
}

pub(crate) fn stats(samples: &[f64]) -> Option<Stats> {
    if samples.is_empty() {
        return None;
    }
    let mut s = samples.to_vec();
    s.sort_by(f64::total_cmp);
    Some(Stats { n: s.len(), p50: rank(&s, 50.), p95: rank(&s, 95.), p99: rank(&s, 99.), max: s[s.len() - 1] })
}

/// Why a case is past its budget: its median past [`P50_US`], or its
/// maximum past `max_us` when one is given.
pub(crate) fn over(s: &Stats, max_us: Option<f64>) -> Option<String> {
    if s.p50 > P50_US {
        return Some(format!("p50 {:.0} µs > {P50_US:.0}", s.p50));
    }
    match max_us {
        Some(m) if s.max > m => Some(format!("max {:.0} µs > {m:.0}", s.max)),
        _ => None,
    }
}

/// The cases a run must say, each with its calls' outcome: the items
/// fixture's seven (a split and the close of the pane it made are two) and
/// the tabs fixture's five, each with the worst parked turn (`parked`).
/// Every call of a case answers its outcome, or the run is an error (exit
/// 2).
pub(crate) const CASES: [(&str, &str, &str); 12] = [
    ("items", "state", "ok"),
    ("items", "scroll", "ok"),
    ("items", "refuse", "not_found"),
    ("items", "replay", "replayed"),
    ("items", "split", "ok"),
    ("items", "close", "ok"),
    ("items", "parked", "ok"),
    ("tabs", "state", "ok"),
    ("tabs", "scroll", "ok"),
    ("tabs", "refuse", "not_found"),
    ("tabs", "replay", "replayed"),
    ("tabs", "parked", "ok"),
];

/// The outcome every call of case `name` on `fixture` must answer.
pub(crate) fn want(fixture: &str, name: &str) -> Option<&'static str> {
    CASES.iter().find(|c| c.0 == fixture && c.1 == name).map(|c| c.2)
}

/// A reply's outcome: `ok`, `replayed`, or its refusal's code.
pub(crate) fn outcome(v: &serde_json::Value) -> String {
    if v["result"]["replayed"] == serde_json::json!(true) {
        "replayed".into()
    } else if v.get("result").is_some() {
        "ok".into()
    } else {
        v["error"]["code"].as_str().unwrap_or("?").into()
    }
}

/// A run's cases (fixture, name, outcome) against [`CASES`]: none missing,
/// and none besides them but a case's own `rate_limited` (the reservation
/// bucket's, sent again once its time is up).
pub(crate) fn exactly(got: &[(&str, &str, &str)]) -> Result<(), String> {
    let missing: Vec<_> = CASES.iter().filter(|c| !got.contains(c)).map(|c| format!("{} {} {}", c.0, c.1, c.2)).collect();
    let extra: Vec<_> = got
        .iter()
        .filter(|c| !CASES.contains(c) && !(c.2 == "rate_limited" && want(c.0, c.1).is_some()))
        .map(|c| format!("{} {} {}", c.0, c.1, c.2))
        .collect();
    if missing.is_empty() && extra.is_empty() {
        return Ok(());
    }
    Err(format!("the run's cases: missing {missing:?}, unexpected {extra:?}"))
}

/// A case's turns, paired with their calls ([`pair`]).
#[derive(Debug, Default, PartialEq)]
pub(crate) struct Paired {
    /// Each call's outcome and its turn's µs, in the turns' order.
    pub(crate) by: Vec<(String, f64)>,
    /// The µs of each pump turn that took no call: said, never a case.
    pub(crate) no_call: Vec<f64>,
}

/// Each turn's call's outcome, by the frame that brought it (`sends`:
/// each send's frame id and outcome), in the turns' order; a turn of no
/// call goes apart. A send with no turn was answered by the lane itself.
/// A turn of a frame not sent, or two of one, is an error.
pub(crate) fn pair(sends: &[(u64, String)], turns: Vec<Turn>) -> Result<Paired, String> {
    let of: std::collections::HashMap<u64, &String> = sends.iter().map(|(f, o)| (*f, o)).collect();
    let mut once = std::collections::HashSet::new();
    let mut out = Paired::default();
    for (id, _, us) in turns {
        let Some(f) = id else {
            out.no_call.push(us);
            continue;
        };
        let outcome = of.get(&f).ok_or_else(|| format!("a turn of frame {f}, which wasn't sent"))?;
        if !once.insert(f) {
            return Err(format!("two turns of frame {f}"));
        }
        out.by.push(((*outcome).clone(), us));
    }
    Ok(out)
}

#[cfg(feature = "control-budget")]
pub(crate) use run::{end, identity, made, main, mark, message, start};

/// DIAGNOSTIC: a span's end in the timed turn (no-op without the feature).
#[cfg(not(feature = "control-budget"))]
#[inline(always)]
pub(crate) fn mark(_: &'static str) {}

/// The harness itself: the `control-budget` feature's alone.
#[cfg(feature = "control-budget")]
mod run {
    use super::{P50_US, Paired, Stats, Turn, exactly, outcome, over, pair, stats, want};

    use std::cell::RefCell;
    use std::io::{BufRead as _, BufReader, Write as _};
    use std::os::unix::net::{UnixListener, UnixStream};
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::sync::mpsc;
    use std::sync::{Mutex, OnceLock};
    use std::time::{Duration, Instant};

    use cards_spec::control::frame::{Cmd, DaemonLife, DeskCall};
    use cards_spec::control::target::Target;
    use cards_spec::control::{BootTag, Clock, DeskId, GrantId, PaneId, RelayBoot, RequestId};
    use serde_json::{Value, json};
    use synaps_client::control::ToDesk;

    use crate::buttons::{Buttons, Known, Platform};
    use crate::control_lane::w1;

    /// The items fixture's chat: at least this many items.
    const ITEMS: usize = 10_000;
    /// The tabs fixture.
    const PANES: usize = 9;
    const TABS: usize = 500;
    /// Between two calls: under the lane's arrival bucket (40 a second) and
    /// its reads' (10 a second).
    const GAP: Duration = Duration::from_millis(30);
    const READ_GAP: Duration = Duration::from_millis(110);
    /// Every button known, none held: the watch, the user idle.
    const RELEASED: Known = Known { held: Buttons::NONE, unknown: Buttons::NONE };
    /// The worst parked turn (Shady #244 R3): a window's every waiting
    /// call parked, each judged again in the turn the user lets go.
    const PARKED: usize = cards_spec::control::WAITING_PER_WINDOW;
    /// Before each parked round: the reservation bucket (2 new ids a
    /// second) has room for its calls again.
    const PARKED_GAP: Duration = Duration::from_millis(4_500);

    /// Where the run keeps what the app would keep in the user's
    /// directories: each variable, its directory in the run's own.
    const ISOLATED: [(&str, &str); 5] = [
        ("HOME", "home"),
        ("XDG_CONFIG_HOME", "config"),
        ("XDG_DATA_HOME", "data"),
        ("XDG_CACHE_HOME", "cache"),
        ("XDG_STATE_HOME", "state"),
    ];

    /// The daemon this desk says it has: the harness's own, set only by it.
    static DAEMON: OnceLock<(DeskId, DaemonLife)> = OnceLock::new();
    /// `--slow-turn-us`: each timed turn spins this long at least.
    static SLOW_US: AtomicU64 = AtomicU64::new(0);
    /// `state`'s answers made on the lane's thread (#254 round 4: its
    /// export fitted and made JSON there as it takes the answer), µs each,
    /// in the order made. Said beside the turns, never gated.
    static MADE: Mutex<Vec<f64>> = Mutex::new(Vec::new());

    thread_local! {
        /// The call the turn under way took, if it took one, and the parked
        /// calls it judged again first.
        static LAST: RefCell<(Option<u64>, usize)> = const { RefCell::new((None, 0)) };
        static TURNS: RefCell<Vec<Turn>> = const { RefCell::new(Vec::new()) };
        /// DIAGNOSTIC: the marks of the turn under way.
        static MARKS: RefCell<Vec<(&'static str, Instant)>> = const { RefCell::new(Vec::new()) };
    }

    /// DIAGNOSTIC: a span of the turn under way ends here.
    pub(crate) fn mark(name: &'static str) {
        MARKS.with(|m| m.borrow_mut().push((name, Instant::now())));
    }

    /// Who this desk is, while the harness runs (`AppView::control_identity`).
    pub(crate) fn identity() -> Option<(DeskId, DaemonLife)> {
        DAEMON.get().cloned()
    }

    /// The pump, before a turn.
    pub(crate) fn start() -> Instant {
        MARKS.with(|m| m.borrow_mut().clear());
        Instant::now()
    }

    /// `control_turn`: the message it took, and the parked calls it judged
    /// again, dry, before it (none if nothing waits).
    pub(crate) fn message(m: Option<&ToDesk>, judged: usize) {
        let id = match m {
            Some(ToDesk::Call { id, .. }) => Some(*id),
            _ => None,
        };
        LAST.with(|l| *l.borrow_mut() = (id, judged));
    }

    /// The pump, after the turn it began at `t`: a turn that did something is
    /// a sample, `--slow-turn-us` spun into it first.
    pub(crate) fn end<E>(t: Instant, took: &Result<bool, E>) {
        let (id, judged) = LAST.with(|l| std::mem::take(&mut *l.borrow_mut()));
        if !matches!(took, Ok(true)) {
            return;
        }
        let slow = Duration::from_micros(SLOW_US.load(Ordering::Relaxed));
        while t.elapsed() < slow {
            std::hint::spin_loop();
        }
        let done = Instant::now();
        let us = t.elapsed().as_secs_f64() * 1e6;
        TURNS.with(|s| s.borrow_mut().push((id, judged, us)));
        let marks = MARKS.with(|m| std::mem::take(&mut *m.borrow_mut()));
        if let Some(f) = id {
            let mut at = t;
            let mut line = format!("SPANS frame={f} total={us:.1}");
            for (n, i) in marks.iter().chain(std::iter::once(&("effects", done))) {
                line.push_str(&format!(" {n}={:.1}", i.saturating_duration_since(at).as_secs_f64() * 1e6));
                at = *i;
            }
            eprintln!("{line}");
        }
    }

    /// The lane's thread: `state`'s answer made by `make`, timed.
    pub(crate) fn made(make: impl FnOnce() -> Value) -> Value {
        let t = Instant::now();
        let v = make();
        MADE.lock().expect("made").push(t.elapsed().as_secs_f64() * 1e6);
        v
    }

    fn take_made() -> Vec<f64> {
        std::mem::take(&mut *MADE.lock().expect("made"))
    }

    fn take() -> Vec<Turn> {
        TURNS.with(|s| std::mem::take(&mut *s.borrow_mut()))
    }

    struct Opts {
        samples: usize,
        warm: usize,
        /// The parked case's rounds: each one's calls are new ids, at the
        /// reservation bucket's 2 a second, so fewer than `samples`.
        parked: usize,
        max_us: Option<f64>,
        json: Option<PathBuf>,
    }

    fn opts(mut args: impl Iterator<Item = String>) -> Result<Opts, String> {
        let mut o = Opts { samples: 50, warm: 5, parked: 20, max_us: None, json: None };
        while let Some(a) = args.next() {
            let mut v = |name: &str| args.next().ok_or_else(|| format!("{name}: a value"));
            let n = |s: String, name: &str| s.parse::<u64>().map_err(|_| format!("{name}: a number"));
            match a.as_str() {
                "--samples" => o.samples = n(v("--samples")?, "--samples")?.max(1) as usize,
                "--warm" => o.warm = n(v("--warm")?, "--warm")? as usize,
                "--parked" => o.parked = n(v("--parked")?, "--parked")?.max(1) as usize,
                "--max-us" => o.max_us = Some(n(v("--max-us")?, "--max-us")? as f64),
                "--slow-turn-us" => SLOW_US.store(n(v("--slow-turn-us")?, "--slow-turn-us")?, Ordering::Relaxed),
                "--json" => o.json = Some(PathBuf::from(v("--json")?)),
                other => return Err(format!("{other}: unknown (--samples N --warm N --parked N --max-us N --slow-turn-us N --json PATH)")),
            }
        }
        Ok(o)
    }

    /// What the relay asks of the window, between calls (never in a timed
    /// turn): each answers on its channel.
    enum Ask {
        /// The timed turns so far, taken.
        Take(mpsc::Sender<Vec<Turn>>),
        /// Frames drawn until nothing is under way (G4), at most 8 ([`settle`]):
        /// what still is.
        Frames(mpsc::Sender<Option<&'static str>>),
        /// The tabs fixture made: the tabs in all, and the panes.
        Tabs(mpsc::Sender<(usize, usize)>),
        /// The audit ring's lines.
        Ring(mpsc::Sender<usize>),
        /// The user's button, outside the window: pressed (`true`) or let
        /// go; the buttons as the window's watch then knows them.
        Press(bool, mpsc::Sender<Known>),
        /// The calls parked on the desk, whether one is due a turn, and
        /// whether the window notes one held for buttons not known (6b-3).
        Parked(mpsc::Sender<(usize, bool, bool)>),
        /// The items pane's wire name (none until a turn settles the
        /// names), and whether it has the focus.
        Target(mpsc::Sender<(Option<String>, bool)>),
        /// The items pane's list: its top row, its rows, whether it
        /// follows its end; and its chat's items.
        Scroll(mpsc::Sender<(usize, usize, bool, usize)>),
    }

    pub(crate) fn main(args: impl Iterator<Item = String>) -> i32 {
        let o = match opts(args) {
            Ok(o) => o,
            Err(e) => {
                eprintln!("control-budget: {e}");
                return 64;
            }
        };
        let dir = std::env::temp_dir().join(format!("synaps-control-budget-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        if let Err(e) = std::fs::create_dir_all(&dir) {
            eprintln!("control-budget: {}: {e}", dir.display());
            return 2;
        }
        // Isolated (Shady #251 R251-03): the app's settings, the audit file
        // beside them, and whatever it keeps under HOME or the XDG
        // directories, all in `dir`, never the user's.
        for (k, sub) in ISOLATED {
            let d = dir.join(sub);
            if let Err(e) = std::fs::create_dir_all(&d) {
                eprintln!("control-budget: {}: {e}", d.display());
                return 2;
            }
            // SAFETY: main's first branch, before the process has a
            // second thread.
            unsafe { std::env::set_var(k, &d) };
        }
        let audit = match crate::theme::settings_path() {
            Some(p) if p.starts_with(&dir) => p.with_file_name(crate::control_lane::AUDIT_FILE),
            other => {
                eprintln!("control-budget: the settings path {other:?} isn't in {}", dir.display());
                return 2;
            }
        };
        let sock = dir.join("c.sock");
        let l = match UnixListener::bind(&sock) {
            Ok(l) => l,
            Err(e) => {
                eprintln!("control-budget: {}: {e}", sock.display());
                return 2;
            }
        };
        let life = DaemonLife { boot_id: "b-budget".into(), generation: 1, pid: 1 };
        let _ = DAEMON.set((DeskId::mint([9; 16]), life.clone()));
        let (ask, asked) = async_channel::unbounded::<Ask>();
        let (items_tx, items_rx) = mpsc::channel::<usize>();
        std::thread::spawn(move || {
            let code = match relay(&l, &life, &ask, &items_rx, &o, &audit) {
                Ok(code) => code,
                Err(e) => {
                    eprintln!("control-budget: {e}");
                    2
                }
            };
            let _ = std::fs::remove_dir_all(&dir);
            std::process::exit(code);
        });
        desk(sock, asked, items_tx);
        2
    }

    /// The desk: the window as the app builds it, motion Off, its first pane's
    /// chat the items fixture, verbs live and Any on, dialing `sock`; then
    /// what the relay asks.
    #[allow(
        clippy::field_reassign_with_default,
        reason = "no `..Default::default()`: cargo-mutants deletes its fields, past the judge's filters"
    )]
    fn desk(sock: PathBuf, asked: async_channel::Receiver<Ask>, items: mpsc::Sender<usize>) {
        use gpui_kit::component::{Theme, ThemeMode};
        use gpui_kit::{AppContext as _, Bounds, WindowBounds, WindowOptions, px, size};

        use crate::app::AppView;

        gpui_kit::platform::headless().with_assets(crate::glyph::Sprites).run(move |cx| {
            gpui_kit::init(cx);
            Theme::change(ThemeMode::Dark, None, cx);
            crate::fonts::register(cx);
            let (theme, raw, _, _) = crate::theme::resolve_theme(None, None, None, None, None);
            let text = crate::theme::Panels::default().text_size;
            crate::theme::apply(crate::theme::Choice { theme, raw, accent: None, text }, cx);
            crate::app::bind_keys(cx);
            cx.set_global(crate::motion::Setting { level: Some(crate::motion::Level::Off), lock: None });
            crate::motion::Level::apply(cx);
            let bounds = Bounds { origin: Default::default(), size: size(px(2400.), px(1400.)) };
            let mut options = WindowOptions::default();
            options.window_bounds = Some(WindowBounds::Windowed(bounds));
            let (w, view) =
                crate::beat::open_window(options, cx, true, |window, cx| cx.new(|cx| AppView::new(None, Some(Vec::new()), window, cx)))
                    .expect("a window");
            let n = view.update(cx, |v, _| {
                let live = v.panes.cur.live;
                v.model.local_session(live, "budget-items");
                v.reset_transcript();
                v.model.lives[live].transcript.apply_history(&synaps_client::synthetic::history(ITEMS, 21));
                v.sync_list();
                v.dash.launch.control_flag = Some(sock.display().to_string());
                v.app_settings.split = true;
                v.verbs_live = true;
                v.model.lives[live].transcript.len()
            });
            // The user's split, and the focus to its new, empty pane: the
            // items pane is the agent's to act on (G1 refuses the focused).
            let first = view.read(cx).panes.cur.id;
            let split = cx
                .update_window(w, |_, window, cx| {
                    view.update(cx, |v, cx| {
                        let made = v.split_into(first, Some(crate::split::Side::Right), None, window, cx).ok();
                        if let Some(p) = made {
                            v.focus_pane(p, crate::pane::KeysTo::Pane, cx);
                        }
                        made.map(|p| v.panes.focused == p)
                    })
                })
                .expect("the window");
            if split != Some(true) {
                eprintln!("control-budget: the items fixture's split and focus: {split:?}");
                std::process::exit(2);
            }
            let _ = items.send(n);
            let any = cx.update_window(w, |_, window, cx| view.update(cx, |v, cx| v.control_any(window, cx))).expect("the window");
            if let Err(e) = any {
                eprintln!("control-budget: Any: {e}");
                std::process::exit(2);
            }
            // The user idle, as a real one leaves the window before an
            // agent's first call. Headless, nothing draws a frame unless
            // asked (gpui's headless window drops `on_request_frame`): the
            // split's flight (`fly_split`) would never land, and G4 would
            // answer every call `busy: gesture`. So: a frame, drawing what
            // the pointer's watch needs; the pointer moved once, outside the
            // window (no button held, no lease on any region); then frames
            // until nothing is under way. Checked: the watch saw the move,
            // and G4 has nothing to say, or the run is an error.
            let idle = cx
                .update_window(w, |_, window, cx| {
                    window.draw(cx).clear(cx);
                    let at = gpui_kit::point(px(-8.), px(-8.));
                    let moved = gpui_kit::MouseMoveEvent { position: at, pressed_button: None, modifiers: gpui_kit::Modifiers::default() };
                    let _ = window.dispatch_event(gpui_kit::PlatformInput::MouseMove(moved), cx);
                    if view.read(cx).lane.pointer.is_none() {
                        return Err("the pointer's move never reached the window's watch".to_string());
                    }
                    // Any's switch started the watch knowing no button (6b-3:
                    // G4 says `gesture` until every one is known). Headless,
                    // the move says all five released; no X11 probe is asked,
                    // so no lease is seeded on every region (G5), which every
                    // case would measure.
                    let lane = &view.read(cx).lane;
                    if !lane.watching || lane.buttons != RELEASED {
                        return Err(format!(
                            "the lane's watch, after the move: watching {}, the buttons {:?}, not every one known and released",
                            lane.watching, lane.buttons
                        ));
                    }
                    if lane.watch.platform == Platform::X11 || lane.watch.seeded.is_some() {
                        return Err(format!(
                            "the watch reads {:?}, seeded {:?}: X11's probe would seed G5's lease on every region",
                            lane.watch.platform, lane.watch.seeded
                        ));
                    }
                    match settle(&view, window, cx) {
                        None => Ok(()),
                        Some(why) => Err(format!("still under way after 8 frames (busy: {why})")),
                    }
                })
                .expect("the window");
            if let Err(e) = idle {
                eprintln!("control-budget: the items fixture, idle: {e}");
                std::process::exit(2);
            }
            cx.spawn(async move |cx| {
                while let Ok(a) = asked.recv().await {
                    let _ = cx.update_window(w, |_, window, cx| match a {
                        Ask::Take(tx) => {
                            let _ = tx.send(take());
                        }
                        Ask::Frames(tx) => {
                            let _ = tx.send(settle(&view, window, cx));
                        }
                        Ask::Tabs(tx) => {
                            let made = view.update(cx, |v, cx| {
                                let sides = [crate::split::Side::Right, crate::split::Side::Down];
                                let mut k = 0;
                                while v.panes.len() < PANES && k < 4 * PANES {
                                    let ids: Vec<_> = v.panes.iter().map(|p| p.id).collect();
                                    let _ = ids.iter().any(|id| v.split_into(*id, Some(sides[k % 2]), None, window, cx).is_ok());
                                    k += 1;
                                }
                                for p in v.panes.iter().map(|p| p.id).collect::<Vec<_>>() {
                                    v.in_pane(p, |v| {
                                        let shown = v.model.tabs.current().and_then(|t| t.session.clone().map(|s| (s, t.label.clone())));
                                        for i in 0..TABS {
                                            v.model.tabs.open(
                                                &format!("20261121-{:06}-{:04x}", p.index(), i),
                                                "t",
                                                crate::tabs::Place::New,
                                            );
                                        }
                                        // The tab it showed, shown again (each pane's
                                        // chat stays on screen; the first's is the 10k).
                                        if let Some((s, label)) = shown {
                                            v.model.tabs.open(&s, &label, crate::tabs::Place::Current);
                                        }
                                    });
                                }
                                cx.notify();
                                (v.panes.iter().map(|p| v.tabs_of(p).iter().count()).sum::<usize>(), v.panes.len())
                            });
                            let _ = tx.send(made);
                        }
                        Ask::Ring(tx) => {
                            let _ = tx.send(view.read(cx).ctl.as_ref().map_or(0, |c| c.desk.audit().len()));
                        }
                        Ask::Press(down, tx) => {
                            let (position, modifiers, button) =
                                (gpui_kit::point(px(-8.), px(-8.)), gpui_kit::Modifiers::default(), gpui_kit::MouseButton::Left);
                            let ev = if down {
                                gpui_kit::PlatformInput::MouseDown(gpui_kit::MouseDownEvent {
                                    button,
                                    position,
                                    modifiers,
                                    click_count: 1,
                                    first_mouse: false,
                                })
                            } else {
                                gpui_kit::PlatformInput::MouseUp(gpui_kit::MouseUpEvent { button, position, modifiers, click_count: 1 })
                            };
                            let _ = window.dispatch_event(ev, cx);
                            let _ = tx.send(view.read(cx).lane.buttons);
                        }
                        Ask::Parked(tx) => {
                            let now = cx.background_executor().now();
                            let _ = tx.send(
                                view.read(cx)
                                    .ctl
                                    .as_ref()
                                    .map_or((0, false, false), |c| (c.desk.parked().count(), c.desk.due(now), c.note)),
                            );
                        }
                        Ask::Target(tx) => {
                            let v = view.read(cx);
                            let named = v.panes.get(first).and_then(|p| v.ctl_names.pane(p));
                            let name = named.and_then(|n| serde_json::to_value(n).ok()).and_then(|n| n.as_str().map(str::to_string));
                            let _ = tx.send((name, v.panes.focused == first));
                        }
                        Ask::Scroll(tx) => {
                            let v = view.read(cx);
                            let got = v.panes.get(first).map_or((0, 0, false, 0), |p| {
                                let l = &p.list;
                                (
                                    l.logical_scroll_top().item_ix,
                                    l.item_count(),
                                    l.is_following_tail(),
                                    v.model.lives[p.live].transcript.len(),
                                )
                            });
                            let _ = tx.send(got);
                        }
                    });
                }
            })
            .detach();
        });
    }

    /// Frames drawn until nothing is under way (G4), at most 8: what still
    /// is, as the wire says it.
    fn settle(view: &gpui_kit::Entity<crate::app::AppView>, window: &mut gpui_kit::Window, cx: &mut gpui_kit::App) -> Option<&'static str> {
        for _ in 0..8 {
            // Nothing under way: settled, nothing to say.
            view.update(cx, |v, cx| v.world(window, cx).under_way)?;
            window.draw(cx).clear(cx);
        }
        view.update(cx, |v, cx| v.world(window, cx).under_way).map(|why| why.wire())
    }

    /// The relay's end of the lane.
    struct Relay {
        r: BufReader<UnixStream>,
        w: UnixStream,
        grant: Option<GrantId>,
        frame: u64,
        minted: u64,
    }

    impl Relay {
        fn send(&mut self, v: &Value) -> Result<(), String> {
            self.w.write_all(format!("{v}\n").as_bytes()).map_err(|e| format!("to the desk: {e}"))
        }

        fn next(&mut self) -> Result<Value, String> {
            let mut line = String::new();
            match self.r.read_line(&mut line) {
                Ok(0) => Err("the desk closed the lane".into()),
                Ok(_) => serde_json::from_str(&line).map_err(|e| format!("{e}: {line:?}")),
                Err(e) => Err(format!("nothing from the desk: {e}")),
            }
        }

        /// The reply to frame `id`, summaries passed over.
        fn reply(&mut self, id: u64) -> Result<Value, String> {
            loop {
                let v = self.next()?;
                if v["id"] == json!(id) {
                    return Ok(v);
                }
                if v["method"] != "desk.summary" {
                    return Err(format!("from the desk, not a reply or a summary: {v}"));
                }
            }
        }

        /// `call` sent, its answer not waited for: its frame id.
        fn post(&mut self, call: &DeskCall) -> Result<u64, String> {
            self.frame += 1;
            let id = self.frame;
            self.send(&json!({ "id": id, "method": "desk.call", "params": call }))?;
            Ok(id)
        }

        /// The replies to `frames`, in their order, however they come;
        /// summaries passed over.
        fn replies(&mut self, frames: &[u64]) -> Result<Vec<Value>, String> {
            let mut got: Vec<Option<Value>> = vec![None; frames.len()];
            while got.iter().any(Option::is_none) {
                let v = self.next()?;
                match frames.iter().position(|f| v["id"] == json!(f)) {
                    Some(i) if got[i].is_none() => got[i] = Some(v),
                    _ if v["method"] == "desk.summary" => {}
                    _ => return Err(format!("from the desk, not a reply awaited or a summary: {v}")),
                }
            }
            Ok(got.into_iter().flatten().collect())
        }

        /// A fresh request id.
        fn mint(&mut self) -> RequestId {
            self.minted += 1;
            let mut r = [0u8; 16];
            r[..8].copy_from_slice(&self.minted.to_le_bytes());
            r[15] = 0xb7;
            RequestId::mint(Clock { boot: BootTag::parse("9c41d2e0").expect("a boot tag"), ms: 100 + self.minted }, r)
        }

        #[allow(
            clippy::field_reassign_with_default,
            reason = "no `..Target::default()`: cargo-mutants deletes its fields, past the judge's filters"
        )]
        fn call(&self, id: &RequestId, cmd: &str, args: Value, pane: Option<&str>) -> DeskCall {
            DeskCall {
                request_id: id.clone(),
                target: pane.map(|p| {
                    let mut t = Target::default();
                    t.pane = PaneId::parse(p);
                    t
                }),
                cmd: Cmd::parse(cmd).expect("a command"),
                args: args.as_object().cloned().unwrap_or_default(),
                if_rev: None,
                wait_ms: 0,
                deadline_ms: 30_000,
                window: w1(),
                grant: self.grant.expect("the grant, from the first summary"),
                peer_pid: None,
            }
        }

        /// `call` sent and answered, the answer; each send's frame id and
        /// outcome (`ok`, `replayed`, or the refusal's code), `tag` before it,
        /// in `sends`. A `rate_limited` is sent again once its time is up.
        fn ask(&mut self, call: &DeskCall, sends: &mut Vec<(u64, String)>, tag: &str) -> Result<Value, String> {
            loop {
                self.frame += 1;
                let id = self.frame;
                self.send(&json!({ "id": id, "method": "desk.call", "params": call }))?;
                let v = self.reply(id)?;
                let said = outcome(&v);
                sends.push((id, format!("{tag}{said}")));
                if said == "rate_limited" {
                    std::thread::sleep(Duration::from_millis(v["error"]["retry_ms"].as_u64().unwrap_or(500)));
                    continue;
                }
                return Ok(v);
            }
        }
    }

    /// The window's answer to `a`, asked between calls.
    fn window<T>(ask: &async_channel::Sender<Ask>, a: impl FnOnce(mpsc::Sender<T>) -> Ask) -> Result<T, String> {
        let (tx, rx) = mpsc::channel();
        ask.send_blocking(a(tx)).map_err(|_| "the window is gone".to_string())?;
        rx.recv_timeout(Duration::from_secs(120)).map_err(|e| format!("the window never answered: {e}"))
    }

    /// The window's frames until nothing is under way ([`settle`]); still
    /// something after 8, an error naming it.
    fn settled(ask: &async_channel::Sender<Ask>, what: &str) -> Result<(), String> {
        match window(ask, Ask::Frames)? {
            None => Ok(()),
            Some(why) => Err(format!("{what}: still under way after 8 frames (busy: {why})")),
        }
    }

    /// The worst parked turn (Shady #244 R3), `o.parked` times after one
    /// round not counted: its µs, each round's.
    ///
    /// The user presses a button, outside the window (G4: a gesture), and
    /// [`PARKED`] calls on `target` park, each a `scroll.to` that answers
    /// `busy: gesture` and has its wait, the window's every waiting call;
    /// the harness checks each parked and the desk quiet. The user lets go,
    /// and the pump's next turn judges each parked call again, dry (its
    /// plan and the gates, nothing run), finds them changed, and attempts
    /// one for real: it commits. That turn is the sample; the next ones,
    /// each one call fewer, aren't. Every call must answer `ok`, and
    /// exactly one turn after the release must have judged [`PARKED`]
    /// calls, or the run is an error. The calls park on the press alone
    /// (6b-3): the watch knows every button, left held, and the window
    /// notes none held for buttons not known; after the release, every
    /// one known and released. Checked.
    fn parked(relay: &mut Relay, ask: &async_channel::Sender<Ask>, o: &Opts, fixture: &str, target: &str) -> Result<Vec<f64>, String> {
        let mut us = Vec::new();
        for round in 0..=o.parked {
            let what = format!("{fixture} parked, round {round}");
            std::thread::sleep(PARKED_GAP);
            let pressed = window(ask, |tx| Ask::Press(true, tx))?;
            if pressed != (Known { held: Buttons::LEFT, unknown: Buttons::NONE }) {
                let _ = window(ask, |tx| Ask::Press(false, tx));
                return Err(format!("{what}: the watch after the press knows {pressed:?}, not left held and every button known"));
            }
            let mut frames = Vec::new();
            for k in 0..PARKED {
                let id = relay.mint();
                let to = if k % 2 == 0 { "top" } else { "bottom" };
                let mut call = relay.call(&id, "scroll.to", json!({ "_": [to] }), Some(target));
                call.wait_ms = 20_000;
                frames.push(relay.post(&call)?);
                // Parked, and the desk quiet (no parked call due a turn).
                let by = Instant::now() + Duration::from_secs(10);
                loop {
                    std::thread::sleep(GAP);
                    let (n, due, noted) = window(ask, Ask::Parked)?;
                    if noted {
                        let _ = window(ask, |tx| Ask::Press(false, tx));
                        return Err(format!("{what}: call {k} is held for buttons not known (the window's note), not for the press"));
                    }
                    if n == k + 1 && !due {
                        break;
                    }
                    if Instant::now() > by {
                        let _ = window(ask, |tx| Ask::Press(false, tx));
                        let said = relay.replies(&frames[k..]).map_or_else(|e| e, |v| v[0].to_string());
                        return Err(format!("{what}: call {k} never parked ({n} parked, due: {due}); it answered {said}"));
                    }
                }
            }
            let _ = window(ask, Ask::Take)?;
            let released = window(ask, |tx| Ask::Press(false, tx))?;
            if released != RELEASED {
                return Err(format!("{what}: the watch after the release knows {released:?}, not every button known and released"));
            }
            for (k, v) in relay.replies(&frames)?.iter().enumerate() {
                if outcome(v) != "ok" {
                    return Err(format!("{what}: parked call {k} answered {}, not ok: {v}", outcome(v)));
                }
            }
            let turns = window(ask, Ask::Take)?;
            let worst: Vec<f64> = turns.iter().filter(|t| t.0.is_none() && t.1 == PARKED).map(|t| t.2).collect();
            if worst.len() != 1 {
                return Err(format!("{what}: {} turns judged {PARKED} parked calls after the release, not 1: {turns:?}", worst.len()));
            }
            settled(ask, &what)?;
            if round > 0 {
                us.push(worst[0]);
            }
        }
        Ok(us)
    }

    /// One case's result.
    struct Case {
        fixture: &'static str,
        name: String,
        outcome: String,
        ring: usize,
        stats: Stats,
        /// `state`'s: its answers made on the lane's thread, off the
        /// window's turn (telemetry, not gated).
        lane: Option<Stats>,
    }

    fn relay(
        l: &UnixListener,
        life: &DaemonLife,
        ask: &async_channel::Sender<Ask>,
        items: &mpsc::Receiver<usize>,
        o: &Opts,
        audit: &std::path::Path,
    ) -> Result<i32, String> {
        let n_items = items.recv_timeout(Duration::from_secs(120)).map_err(|e| format!("the items fixture: {e}"))?;
        if n_items < ITEMS {
            return Err(format!("the items fixture has {n_items} items, under {ITEMS}"));
        }
        // The lane's dial, within a minute.
        l.set_nonblocking(true).map_err(|e| e.to_string())?;
        let by = Instant::now() + Duration::from_secs(60);
        let s = loop {
            match l.accept() {
                Ok((s, _)) => break s,
                Err(e) if e.kind() == std::io::ErrorKind::WouldBlock && Instant::now() < by => {
                    std::thread::sleep(Duration::from_millis(20))
                }
                Err(e) => return Err(format!("the lane never dialed: {e}")),
            }
        };
        s.set_nonblocking(false).map_err(|e| e.to_string())?;
        s.set_read_timeout(Some(Duration::from_secs(60))).map_err(|e| e.to_string())?;
        s.set_write_timeout(Some(Duration::from_secs(10))).map_err(|e| e.to_string())?;
        let r = BufReader::new(s.try_clone().map_err(|e| e.to_string())?);
        let mut relay = Relay { r, w: s, grant: None, frame: 100, minted: 0 };
        let hello = relay.next()?;
        if hello["method"] != "hello" {
            return Err(format!("not a hello: {hello}"));
        }
        let daemon = json!({ "pid": life.pid, "generation": life.generation, "boot_id": life.boot_id, "profile": null });
        relay.send(&json!({ "id": 0, "result": { "relay_boot": RelayBoot::mint([5; 16]), "features": [], "daemon": daemon } }))?;
        let dh = relay.next()?;
        if dh["method"] != "desk.hello" {
            return Err(format!("not a desk.hello: {dh}"));
        }
        relay.send(&json!({ "id": 1, "result": {} }))?;
        let first = relay.next()?;
        relay.grant =
            Some(serde_json::from_value(first["params"]["windows"][0]["grant"].clone()).map_err(|e| format!("w1's grant: {e}: {first}"))?);

        // One read, untimed: the names settle, and the items pane's is the
        // agent's target, not the focused pane.
        let id = relay.mint();
        relay.ask(&relay.call(&id, "state", json!({}), None), &mut Vec::new(), "")?;
        let (target, focused) = window(ask, Ask::Target)?;
        let Some(target) = target else {
            return Err("the items pane has no name after a turn".into());
        };
        if focused {
            return Err(format!("the items pane {target} has the focus: G1 would refuse every call on it"));
        }
        let target = target.as_str();
        // `scroll.to` moved the items pane's list `to`, its chat unchanged.
        let moved = |to: &str, what: &str| -> Result<(), String> {
            let (top, rows, following, chat) = window(ask, Ask::Scroll)?;
            let there = if to == "top" { top == 0 && !following } else { following || top + 100 >= rows };
            if !there || rows < 100 || chat != n_items {
                return Err(format!(
                    "{what}: scroll.to {to} left the list at row {top} of {rows} (following: {following}), the chat at {chat} items of {n_items}"
                ));
            }
            Ok(())
        };

        let mut cases: Vec<Case> = Vec::new();
        let mut no_call: Vec<f64> = Vec::new();
        for fixture in ["items", "tabs"] {
            if fixture == "tabs" {
                let (tabs, panes) = window(ask, Ask::Tabs)?;
                if panes != PANES || tabs < PANES * TABS {
                    return Err(format!("the tabs fixture: {panes} panes, {tabs} tabs"));
                }
                settled(ask, "the tabs fixture")?;
            }
            // A committed call to replay: checked committed, and done.
            let r = relay.mint();
            let replay = relay.call(&r, "scroll.to", json!({ "_": ["bottom"] }), Some(target));
            let v = relay.ask(&replay, &mut Vec::new(), "")?;
            if outcome(&v) != "ok" {
                return Err(format!("{fixture}: the replay's first call didn't commit: {v}"));
            }
            settled(ask, &format!("{fixture}: the replay's first call"))?;
            moved("bottom", &format!("{fixture}: the replay's first call"))?;
            let mut kinds = vec!["state", "scroll", "refuse", "replay"];
            if fixture == "items" {
                // Each split, then the close of the pane it made: two cases.
                kinds.push("split");
            }
            for kind in kinds {
                let ring = window(ask, Ask::Ring)?;
                let _ = window(ask, Ask::Take)?;
                let _ = take_made();
                let mut sends = Vec::new();
                for i in 0..o.warm + o.samples {
                    // Every call answers its case's outcome, the phase's
                    // first above all: else the run stops here, the answer
                    // said (a refusal's code and why).
                    let answered = |name: &str, v: &Value| -> Result<(), String> {
                        let want = want(fixture, name).ok_or_else(|| format!("{fixture} {name}: not a case"))?;
                        let got = outcome(v);
                        if got == want {
                            return Ok(());
                        }
                        let which = if i == 0 { "the phase's first call".to_string() } else { format!("call {i}") };
                        Err(format!("{fixture} {name}: {which} answered {got}, not {want}: {v}"))
                    };
                    std::thread::sleep(if kind == "state" { READ_GAP } else { GAP });
                    match kind {
                        "state" => {
                            let id = relay.mint();
                            let v = relay.ask(&relay.call(&id, "state", json!({}), None), &mut sends, "")?;
                            answered("state", &v)?;
                            if fixture == "tabs" && v["result"]["result"]["truncated"].is_null() {
                                return Err(format!("tabs: state not cut to its 64 KiB: {}", v["result"]["result"]["window"]));
                            }
                        }
                        "scroll" => {
                            let id = relay.mint();
                            let to = if i % 2 == 0 { "top" } else { "bottom" };
                            let v = relay.ask(&relay.call(&id, "scroll.to", json!({ "_": [to] }), Some(target)), &mut sends, "")?;
                            answered("scroll", &v)?;
                            settled(ask, &format!("{fixture} scroll {i}"))?;
                            moved(to, &format!("{fixture} scroll {i}"))?;
                        }
                        "refuse" => {
                            let id = relay.mint();
                            let v = relay.ask(&relay.call(&id, "pane.close", json!({ "_": ["p99"] }), None), &mut sends, "")?;
                            answered("refuse", &v)?;
                        }
                        "replay" => {
                            let v = relay.ask(&replay, &mut sends, "")?;
                            answered("replay", &v)?;
                        }
                        _ => {
                            let id = relay.mint();
                            let v = relay.ask(&relay.call(&id, "pane.split", json!({ "side": "right" }), Some(target)), &mut sends, "")?;
                            answered("split", &v)?;
                            let Some(p) = v["result"]["result"]["pane"].as_str().map(str::to_string) else {
                                return Err(format!("items: the split made no pane: {v}"));
                            };
                            settled(ask, &format!("items split {i}"))?;
                            let id = relay.mint();
                            let v = relay.ask(&relay.call(&id, "pane.close", json!({ "_": [p] }), None), &mut sends, "close:")?;
                            answered("close", &v)?;
                            settled(ask, &format!("items close {i}"))?;
                        }
                    }
                }
                let Paired { by, no_call: none } = pair(&sends, window(ask, Ask::Take)?)?;
                // Each made before its answer was written: all here. The
                // first `--warm` aren't counted, as the turns' aren't.
                // Each `state` call of the phase answered `ok`, its answer
                // made on the lane's thread before it was written: exactly
                // one each, the first `--warm` not counted, as the turns'
                // aren't (Shady #254 R3: a counted, nonempty set).
                let lane = take_made();
                let lane = if kind == "state" {
                    if lane.len() != o.warm + o.samples {
                        return Err(format!(
                            "{fixture} state: {} answers made on the lane's thread, of {} calls",
                            lane.len(),
                            o.warm + o.samples
                        ));
                    }
                    Some(stats(&lane[o.warm..]).ok_or_else(|| format!("{fixture} state: no answer made on the lane's thread"))?)
                } else {
                    None
                };
                no_call.extend(none);
                // Each name's first `--warm` turns, whatever their outcome,
                // aren't counted.
                let mut seen: std::collections::BTreeMap<(String, String), Vec<f64>> = Default::default();
                let mut warm: std::collections::HashMap<String, usize> = Default::default();
                for (outcome, us) in by {
                    let (name, outcome) = match outcome.strip_prefix("close:") {
                        Some(o) => ("close".to_string(), o.to_string()),
                        None => (kind.to_string(), outcome),
                    };
                    let k = warm.entry(name.clone()).or_default();
                    *k += 1;
                    if *k > o.warm {
                        seen.entry((name, outcome)).or_default().push(us);
                    }
                }
                let names: &[&str] = if kind == "split" { &["split", "close"] } else { &[kind] };
                for name in names {
                    let want = want(fixture, name).unwrap_or("?");
                    let n = seen.get(&(name.to_string(), want.to_string())).map_or(0, Vec::len);
                    if n * 10 < o.samples * 9 {
                        let got: Vec<_> = seen.iter().map(|(k, v)| format!("{} {} ×{}", k.0, k.1, v.len())).collect();
                        return Err(format!("{fixture} {name}: {n} turns answered {want}, of {}: {got:?}", o.samples));
                    }
                }
                for ((name, outcome), us) in seen {
                    let lane = lane.clone().filter(|_| name == "state" && outcome == "ok");
                    let stats = stats(&us).expect("a sample");
                    cases.push(Case { fixture, name, outcome, ring, stats, lane });
                }
            }
            let ring = window(ask, Ask::Ring)?;
            let us = parked(&mut relay, ask, o, fixture, target)?;
            let stats = stats(&us).expect("a sample");
            cases.push(Case { fixture, name: "parked".into(), outcome: "ok".into(), ring, stats, lane: None });
        }
        // Every case said, and none else (Shady #253's per-phase check, here).
        exactly(&cases.iter().map(|c| (c.fixture, c.name.as_str(), c.outcome.as_str())).collect::<Vec<_>>())?;
        // The audit's real work ran, on the run's own copy.
        let lines = |p: &std::path::Path| std::fs::read_to_string(p).map_or(0, |s| s.lines().count());
        let audit_lines = lines(audit) + lines(&audit.with_extension("jsonl.1"));
        if audit_lines == 0 {
            return Err(format!("the audit wrote nothing to {}", audit.display()));
        }

        let mut over_any = Vec::new();
        let mut out = Vec::new();
        eprintln!(
            "{:<6} {:<8} {:<12} {:>5} {:>6} {:>9} {:>9} {:>9} {:>9} {:>11} {:>11}",
            "fixture", "case", "outcome", "ring", "n", "p50 µs", "p95 µs", "p99 µs", "max µs", "lane p50 µs", "lane max µs"
        );
        for c in &cases {
            let s = &c.stats;
            let past = over(s, o.max_us);
            let lane = |f: fn(&Stats) -> f64| c.lane.as_ref().map_or("-".to_string(), |l| format!("{:.1}", f(l)));
            eprintln!(
                "{:<6} {:<8} {:<12} {:>5} {:>6} {:>9.1} {:>9.1} {:>9.1} {:>9.1} {:>11} {:>11}{}",
                c.fixture,
                c.name,
                c.outcome,
                c.ring,
                s.n,
                s.p50,
                s.p95,
                s.p99,
                s.max,
                lane(|l| l.p50),
                lane(|l| l.max),
                past.as_deref().map(|p| format!("  OVER: {p}")).unwrap_or_default()
            );
            if let Some(p) = &past {
                over_any.push(format!("{} {} {}: {p}", c.fixture, c.name, c.outcome));
            }
            let lane = c.lane.as_ref().map(|l| json!({ "n": l.n, "p50_us": l.p50, "p95_us": l.p95, "p99_us": l.p99, "max_us": l.max }));
            out.push(json!({
                "fixture": c.fixture, "case": c.name, "outcome": c.outcome, "ring": c.ring,
                "n": s.n, "p50_us": s.p50, "p95_us": s.p95, "p99_us": s.p99, "max_us": s.max, "over": past,
                "lane": lane,
            }));
        }
        let report = json!({
            "measures": "each control pump turn that took a call: the update_in around AppView::control_turn, effects flushed",
            "not_measured": ["the control timer's work (control_timer, Desk::tick, expiry)", "an attach's landing", "the replay table at its cap", "of a parked call's life, all but the worst turn: an unchanged look (untimed), the sweep's later turns, one verdict changing, a call arriving with the window's all parked, a wake by its time"],
            "pump_turns_without_a_call": { "n": no_call.len(), "note": "said, not gated, not timer work" },
            "lane": "state's answer made on the lane's thread as it takes it: StateRead::value alone (its export fitted to its room and made a JSON value), timed there, each case's after its warm-up, said, not gated; not queue residence, framing, the socket's write, the lane's total cost or the reply's latency",
            "isolated": { "audit": audit.display().to_string(), "audit_lines": audit_lines },
            "target": target,
            "budget": { "p50_us": P50_US, "max_us": o.max_us },
            "samples": o.samples, "warm": o.warm, "parked_rounds": o.parked, "parked_calls": PARKED,
            "slow_turn_us": SLOW_US.load(Ordering::Relaxed),
            "items": n_items, "panes": PANES, "tabs_per_pane": TABS,
            "cases": out, "over": over_any,
        });
        println!("{report}");
        if let Some(p) = &o.json {
            std::fs::write(p, format!("{report:#}\n")).map_err(|e| format!("{}: {e}", p.display()))?;
        }
        if over_any.is_empty() {
            eprintln!("control-budget: every case within its budget");
            Ok(0)
        } else {
            for p in &over_any {
                eprintln!("control-budget: OVER {p}");
            }
            Ok(1)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nearest_rank() {
        let s: Vec<f64> = (1..=100).map(f64::from).collect();
        assert_eq!((rank(&s, 50.), rank(&s, 95.), rank(&s, 99.), rank(&s, 100.)), (50., 95., 99., 100.));
        assert_eq!(rank(&[7.], 50.), 7.);
        assert_eq!(rank(&[1., 2.], 50.), 1.);
        assert_eq!(rank(&[1., 2., 3.], 50.), 2.);
        assert_eq!(rank(&[1., 2., 3.], 1.), 1.);
    }

    #[test]
    fn stats_sort_and_say_every_sample() {
        assert_eq!(stats(&[]), None);
        let s = stats(&[3., 1., 2., 10.]).unwrap();
        assert_eq!(s, Stats { n: 4, p50: 2., p95: 10., p99: 10., max: 10. });
    }

    #[test]
    fn the_gate_is_the_median_and_the_maximum_if_asked() {
        let s = |p50: f64, max: f64| Stats { n: 9, p50, p95: max, p99: max, max };
        assert_eq!(over(&s(1_000., 9_000.), None), None, "at the budget, the tail not gated");
        assert!(over(&s(1_000.5, 1_001.), None).is_some_and(|w| w.starts_with("p50")));
        assert_eq!(over(&s(900., 4_000.), Some(4_000.)), None);
        assert!(over(&s(900., 4_000.5), Some(4_000.)).is_some_and(|w| w.starts_with("max")));
    }

    #[test]
    fn a_reply_says_its_outcome() {
        assert_eq!(outcome(&serde_json::json!({ "id": 1, "result": { "rev": 3 } })), "ok");
        assert_eq!(outcome(&serde_json::json!({ "id": 1, "result": { "replayed": true } })), "replayed");
        assert_eq!(outcome(&serde_json::json!({ "id": 1, "result": { "replayed": false } })), "ok");
        assert_eq!(outcome(&serde_json::json!({ "id": 1, "error": { "code": "busy", "why": "gesture" } })), "busy");
        assert_eq!(outcome(&serde_json::json!({ "id": 1 })), "?");
    }

    #[test]
    fn each_case_has_its_outcome() {
        assert_eq!(want("items", "refuse"), Some("not_found"));
        assert_eq!(want("tabs", "replay"), Some("replayed"));
        assert_eq!(want("items", "close"), Some("ok"));
        assert_eq!(want("tabs", "split"), None, "no split on the tabs fixture");
        assert_eq!(want("items", "wake"), None);
        assert_eq!((want("items", "parked"), want("tabs", "parked")), (Some("ok"), Some("ok")), "the worst parked turn, each fixture");
    }

    #[test]
    fn a_run_says_exactly_its_cases() {
        let all: Vec<_> = CASES.to_vec();
        assert_eq!(exactly(&all), Ok(()));
        let mut limited = all.clone();
        limited.push(("items", "scroll", "rate_limited"));
        assert_eq!(exactly(&limited), Ok(()), "a case's rate_limited, sent again");
        let e = exactly(&all[1..]).unwrap_err();
        assert!(e.contains("missing [\"items state ok\"]") && e.contains("unexpected []"), "{e}");
        let mut busy = all.clone();
        busy.push(("items", "scroll", "busy"));
        assert!(exactly(&busy).unwrap_err().contains("unexpected [\"items scroll busy\"]"));
        let mut stray = all.clone();
        stray.push(("tabs", "split", "rate_limited"));
        assert!(exactly(&stray).unwrap_err().contains("tabs split rate_limited"), "no such case");
        let mut moved = all.clone();
        moved[3] = ("items", "replay", "ok");
        let e = exactly(&moved).unwrap_err();
        assert!(e.contains("items replay replayed") && e.contains("items replay ok"), "{e}");
        assert!(exactly(&[]).unwrap_err().contains("tabs replay replayed"));
    }

    #[test]
    fn samples_pair_with_their_frames() {
        let sends: Vec<(u64, String)> =
            [(1, "ok"), (2, "rate_limited"), (3, "ok"), (4, "close:not_found")].iter().map(|(f, o)| (*f, o.to_string())).collect();
        // Frame 2's answer was the lane's own: no turn.
        let p = pair(&sends, vec![(Some(1), 0, 1.), (None, 8, 9.), (Some(3), 2, 2.), (Some(4), 0, 3.)]).unwrap();
        assert_eq!(p.by, vec![("ok".into(), 1.), ("ok".into(), 2.), ("close:not_found".into(), 3.)]);
        assert_eq!(p.no_call, vec![9.]);
        assert!(pair(&sends, vec![(Some(7), 0, 1.)]).is_err(), "a turn of a frame not sent");
        assert!(pair(&sends, vec![(Some(1), 0, 1.), (Some(1), 0, 2.)]).is_err(), "two turns of one frame");
    }
}
