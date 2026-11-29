//! `settings_rows`' own tests (settings-overhaul PLAN v3.2, PR 6): the
//! inventory's rows, their reasons and order, and the sticky crumb's
//! placement.

use super::*;
use crate::dash::ConfigSnapshot;

/// A snapshot exposing the 22 keys synaps-dash writes, each with a value.
fn snapshot() -> ConfigSnapshot {
    let mut c = ConfigSnapshot { path: "~/.synaps-cli/config".into(), writable: true, ..Default::default() };
    for (_, keys) in settings::CONFIG_GROUPS {
        for k in keys {
            c.values.insert((*k).to_string(), Some("1".into()));
        }
    }
    c
}

/// What the rows read, the rest empty.
fn sources<'a>(config: Option<&'a ConfigSnapshot>, gate: Result<(), &'a str>, session: Option<&'a SessionSource>) -> Sources<'a> {
    Sources {
        facts: std::array::from_fn(|i| {
            (["Daemon", "Where", "Version", "Process", "Profile", "Protocol", "Socket", "synaps-dash", "Telemetry sources"][i], "—".into())
        }),
        app: std::array::from_fn(|_| (String::from("on"), None)),
        session,
        config,
        gate,
        version: "0.13.0",
        reference: None,
        sending: &|_| None,
        lines: Default::default(),
    }
}

/// The rows as the list shows them with no query, More unfolded: each row
/// item's state.
fn listed(inv: &Inventory) -> Vec<&RowState> {
    let mut r = Results::default();
    r.of(inv, &mut Search::default(), true, |_| None);
    r.items.iter().filter_map(|e| if let Item::Row(i) = e.item { Some(&inv.rows[usize::from(i)]) } else { None }).collect()
}

fn built(src: &Sources) -> Inventory {
    let mut inv = Inventory::default();
    inv.build(src);
    inv
}

/// Every one of the TUI's 89 keys is one daemon row, listed once, in
/// Daemon config (the 22 synaps-dash writes) or More daemon config (the
/// other 67), whether or not a session is open: a session's rows are its
/// own (`session:thinking` is not `daemon:thinking`). Red on main: a
/// session's keys go under its rows, and eight keys aren't shown.
#[test]
fn every_tui_key_is_one_daemon_row() {
    let (c, s) = (snapshot(), SessionSource::default());
    for session in [None, Some(&s)] {
        let inv = built(&sources(Some(&c), Ok(()), session));
        let rows = listed(&inv);
        for (ix, d) in settings::ALL.iter().enumerate() {
            let daemon: Vec<_> = rows.iter().filter(|r| r.id.scope == Scope::Daemon && r.key == d.key).collect();
            assert_eq!(daemon.len(), 1, "{}: one daemon row (a session open: {})", d.key, session.is_some());
            assert_eq!(daemon[0].id, RowId::new(Scope::Daemon, ix as u8), "{}: its id", d.key);
            let section = if writable_key(d.key) { Section::Config } else { Section::More };
            assert_eq!(daemon[0].section, section, "{}: its section", d.key);
            assert_eq!(daemon[0].cat, Some(d.cat), "{}: under its TUI category", d.key);
        }
        assert_eq!(rows.iter().filter(|r| r.id.scope == Scope::Daemon).count(), 89, "89 daemon rows");
        assert_eq!(rows.iter().filter(|r| r.id.scope == Scope::Session).count(), 11, "and 11 of the session's");
        assert_eq!(rows.iter().filter(|r| r.section == Section::Config).count(), 22);
        assert_eq!(rows.iter().filter(|r| r.section == Section::More).count(), 67);
    }
}

/// `theme` and the six terminal-only rows say they are the terminal's;
/// `reasoning_type` says it is derived; each is read-only, with its full
/// reason. Red on main: none of the eight is shown.
#[test]
fn terminal_only_and_derived_rows_say_why() {
    let c = snapshot();
    let inv = built(&sources(Some(&c), Ok(()), None));
    let rows = listed(&inv);
    let row = |key: &str| *rows.iter().find(|r| r.id.scope == Scope::Daemon && r.key == key).unwrap_or_else(|| panic!("{key}: a row"));
    for key in settings::TERMINAL_ONLY.iter().copied().chain(["theme"]) {
        let r = row(key);
        assert_eq!(r.lock, Some(Lock::TerminalOnly), "{key}");
        assert!(!r.writable(), "{key}: read-only");
        assert_eq!(r.lock.map(Lock::short), Some("terminal only"), "{key}: its short reason");
        assert!(r.lock.expect("locked").full(key, None).contains("terminal UI's own"), "{key}: its full reason");
    }
    let r = row(settings::DERIVED);
    assert_eq!((r.lock, r.lock.map(Lock::short)), (Some(Lock::Derived), Some("derived")));
    assert!(r.lock.expect("locked").full(r.key, None).contains("derived from the model's capabilities"));
    // The rest of More daemon config: synaps-dash doesn't write them.
    let tui = rows.iter().filter(|r| r.section == Section::More && r.lock == Some(Lock::TuiOnly)).count();
    assert_eq!(tui, 67 - 8, "every other read-only row: TUI only");
    assert!(Lock::TuiOnly.full("process_scopes", None).contains("synaps-dash doesn't write process_scopes"));
}

/// The gate closed: every one of the 22 is locked with the gate's own
/// sentence, one shared copy of it, and none can be written. Red on main:
/// a row carries no reason (only the group's line does).
#[test]
fn remote_gate_locks_every_daemon_row_with_its_reason() {
    let c = snapshot();
    let why = "the daemon is not provably on this machine: pid 7 is not in this machine's registry";
    let inv = built(&sources(Some(&c), Err(why), None));
    assert_eq!(inv.gate.as_deref(), Some(why), "the gate's sentence, once");
    let rows = listed(&inv);
    let config: Vec<_> = rows.iter().filter(|r| r.section == Section::Config).collect();
    assert_eq!(config.len(), 22);
    for r in config {
        assert_eq!(r.lock, Some(Lock::Gate), "{}: locked by the gate", r.key);
        assert!(!r.writable(), "{}: read-only", r.key);
        let full = r.lock.expect("locked").full(r.key, inv.gate.as_deref());
        assert!(full.starts_with(why) && full.contains("/settings"), "{}: {full}", r.key);
    }
    assert!(rows.iter().filter(|r| r.id.scope == Scope::Daemon).all(|r| !r.writable()), "no daemon row writes");
    // The gate open, the same rows write.
    let inv = built(&sources(Some(&c), Ok(()), None));
    assert!(listed(&inv).iter().filter(|r| r.section == Section::Config).all(|r| r.writable()));
    assert_eq!(inv.gate, None);
}

/// In each TUI category, the rows synaps-dash writes come first, in the
/// TUI's order, then the read-only ones, in the TUI's order, with a session
/// open or not. Red on main: a session's keys leave their category.
#[test]
fn writable_rows_lead_each_category() {
    let (c, s) = (snapshot(), SessionSource::default());
    for session in [None, Some(&s)] {
        let inv = built(&sources(Some(&c), Ok(()), session));
        let rows = listed(&inv);
        for cat in CATS {
            let keys: Vec<&str> = rows.iter().filter(|r| r.id.scope == Scope::Daemon && r.cat == Some(cat)).map(|r| r.key).collect();
            let writable: Vec<&str> =
                settings::CONFIG_GROUPS.iter().filter(|(c, _)| *c == cat).flat_map(|(_, k)| k.iter().copied()).collect();
            let read_only: Vec<&str> = settings::ALL.iter().filter(|d| d.cat == cat && !writable_key(d.key)).map(|d| d.key).collect();
            let want: Vec<&str> = writable.iter().chain(&read_only).copied().collect();
            assert_eq!(keys, want, "{cat:?}: its writable rows, then its read-only ones (a session open: {})", session.is_some());
        }
    }
}

// ── place_head ─────────────────────────────────────────────────────────

const H: f32 = 36.;

/// Items `0..n` laid out from `y0` each `h` tall (heads too), as the list
/// laid them out: `at(i)` when on screen (`0..view` px), else `None`.
fn laid(y0: f32, h: f32, n: usize, view: f32) -> impl Fn(usize) -> Option<f32> {
    move |i| {
        let y = y0 + i as f32 * h;
        (i < n && y + h > 0. && y < view).then_some(y)
    }
}

/// An empty list pins nothing.
#[test]
fn place_head_on_an_empty_list() {
    assert_eq!(place_head(&[], 0, |_| None, 0., H), None);
    assert_eq!(place_head(&[], 5, |_| Some(0.), 0., H), None, "no head at all");
}

/// The first head, at the list's top: it shows itself, nothing pinned;
/// scrolled past it by a pixel, it is pinned at the top.
#[test]
fn place_head_first_head() {
    let heads = [0, 5, 10];
    assert_eq!(place_head(&heads, 0, laid(0., 56., 20, 800.), 0., H), None, "at its place: not pinned");
    assert_eq!(place_head(&heads, 0, laid(-1., 56., 20, 800.), 0., H), Some(Pin { item: 0, y: 0. }), "a pixel up: pinned");
    assert_eq!(place_head(&heads, 3, laid(-3. * 56. - 10., 56., 20, 800.), 0., H), Some(Pin { item: 0, y: 0. }), "its rows under it");
}

/// The next head pushes the pinned one up by exactly the overlap, then out.
#[test]
fn place_head_pushed_by_the_next_head() {
    let heads = [0, 5];
    // Item 5 at 20 px: the crumb of item 0 is pushed up by 16.
    let at = |y5: f32| move |i: usize| Some(y5 + (i as f32 - 5.) * 56.);
    assert_eq!(place_head(&heads, 4, at(20.), 0., H), Some(Pin { item: 0, y: 20. - H }));
    assert_eq!(place_head(&heads, 4, at(H), 0., H), Some(Pin { item: 0, y: 0. }), "touching it: not yet moved");
    assert_eq!(place_head(&heads, 4, at(0.5), 0., H), Some(Pin { item: 0, y: 0.5 - H }));
    // The next head at the top: it shows itself.
    assert_eq!(place_head(&heads, 5, at(0.), 0., H), None, "the next head in its place");
    assert_eq!(place_head(&heads, 5, at(-1.), 0., H), Some(Pin { item: 5, y: 0. }), "then pinned in turn");
}

/// A jump far down the list (the index, the scrollbar): the last head
/// above the new top is pinned, though the list never laid it out.
#[test]
fn place_head_after_a_fast_jump() {
    let heads = [0, 10, 40, 60];
    let at = |i: usize| (50..=60).contains(&i).then_some((i as f32 - 50.) * 56. - 8.);
    assert_eq!(place_head(&heads, 50, at, 0., H), Some(Pin { item: 40, y: 0. }), "the head above the top");
    // Jumped to just above head 60: it pushes.
    let at = |i: usize| (59..=61).contains(&i).then_some((i as f32 - 60.) * 56. + 10.);
    assert_eq!(place_head(&heads, 59, at, 0., H), Some(Pin { item: 40, y: 10. - H }));
}

/// An open row grows: the next head moves down by as much, and the crumb
/// follows it; shrinking back, it comes up again.
#[test]
fn place_head_when_an_open_row_changes_height() {
    let heads = [0, 3];
    let with = |open: f32| {
        move |i: usize| {
            Some(match i {
                0 => -100.,
                1 => -64.,
                2 => -8.,
                3 => -8. + open,
                _ => -8. + open + (i as f32 - 3.) * 56.,
            })
        }
    };
    assert_eq!(place_head(&heads, 2, with(30.), 0., H), Some(Pin { item: 0, y: 22. - H }), "closed: pushed");
    assert_eq!(place_head(&heads, 2, with(200.), 0., H), Some(Pin { item: 0, y: 0. }), "open: the next head far below");
    assert_eq!(place_head(&heads, 2, with(30.), 0., H), Some(Pin { item: 0, y: 22. - H }), "closed again");
}

/// A filter: fewer heads, the top reset; the pin is the new list's.
#[test]
fn place_head_after_a_filter() {
    let all = [0, 12, 30, 60];
    assert_eq!(place_head(&all, 40, |i| (i >= 38).then_some((i as f32 - 40.) * 56. - 5.), 0., H), Some(Pin { item: 30, y: 0. }));
    // Found: three rows under one head, the list at its top.
    let found = [0];
    assert_eq!(place_head(&found, 0, laid(0., 56., 4, 800.), 0., H), None, "the head shows itself");
    assert_eq!(place_head(&found, 1, laid(-60., 56., 4, 800.), 0., H), Some(Pin { item: 0, y: 0. }));
    // Nothing found: no item, no pin.
    assert_eq!(place_head(&[], 0, |_| None, 0., H), None);
}

/// A resize: the same top, the rows reflowed (taller, narrower): the pin
/// is placed from the new layout, the same head.
#[test]
fn place_head_after_a_resize() {
    let heads = [0, 6];
    let wide = |i: usize| Some((i as f32 - 5.) * 56. + 30.);
    let narrow = |i: usize| Some((i as f32 - 5.) * 84. + 30.);
    assert_eq!(place_head(&heads, 5, wide, 0., H), Some(Pin { item: 0, y: 0. }), "wide: head 6 at 86");
    assert_eq!(place_head(&heads, 5, narrow, 0., H), Some(Pin { item: 0, y: 0. }), "narrow: head 6 at 114");
    let short = |i: usize| Some((i as f32 - 5.) * 56. - 40.);
    assert_eq!(place_head(&heads, 5, short, 0., H), Some(Pin { item: 0, y: 16. - H }), "rows shorter: head 6 at 16 pushes");
    // A pin lower than 0 (a list under a band): the same rule from there.
    assert_eq!(place_head(&heads, 5, wide, 12., H), Some(Pin { item: 0, y: 12. }));
}
