//! The registry's tests (app-control DESIGN v4.1 §3.1, §6 D1): D2's
//! commands and nothing else; each agent version within its Spec; the
//! effects' algebra; every row an instance of its Spec, its chords parsed
//! and unclashed; labels as the palette shows them; the key tables the
//! rest of the desk reads are the registry's; every key bound for a
//! registry row is its chord, in its context, and no other; and
//! `fixtures/commands.json`, the golden listing.

use super::*;
use crate::app::{TabKey, pane_keys, panel_keys, tab_keys};

/// D2's eight verbs and three reads, in the order §3.3 and §3.4 give them.
const D2: [&str; 11] = [
    "session.open",
    "tab.show",
    "tab.close",
    "pane.split",
    "pane.close",
    "panel.set",
    "view.open",
    "scroll.to",
    "state",
    "commands",
    "log",
];

fn every_row() -> impl Iterator<Item = (&'static Spec, &'static Row)> {
    SPECS.iter().flat_map(|s| s.rows.iter().map(move |r| (s, r)))
}

fn parse(chord: &'static str) -> gpui_kit::Keystroke {
    gpui_kit::Keystroke::parse(chord).unwrap_or_else(|e| panic!("{chord}: {e:?}"))
}

/// DESIGN §3.3's forms: the `<…>` argument each command takes by place,
/// and whether it is required (Shady #212 P3: `tab.show <tab>`, which its
/// flags stand in for, is positional but not required). Every other
/// argument is a flag, and no flag is required.
#[test]
fn each_commands_positional_argument_is_designs() {
    let want: [(&str, &str, bool); 6] = [
        ("session.open", "chat", true),
        ("tab.show", "tab", false),
        ("tab.close", "tab", true),
        ("pane.close", "pane", true),
        ("view.open", "view", true),
        ("scroll.to", "to", true),
    ];
    for s in SPECS.iter() {
        let got: Vec<(&str, bool)> = s.args.iter().filter(|a| a.positional).map(|a| (a.name, a.required)).collect();
        let theirs: Vec<(&str, bool)> = want.iter().filter(|w| w.0 == s.id).map(|w| (w.1, w.2)).collect();
        assert_eq!(got, theirs, "{}: its positional arguments", s.id);
        assert!(s.args.iter().filter(|a| !a.positional).all(|a| !a.required), "{}: a flag is never required", s.id);
    }
}

#[test]
fn the_registry_is_d2s_commands() {
    let ids: Vec<&str> = SPECS.iter().map(|s| s.id).collect();
    assert_eq!(ids, D2);
    for s in &SPECS {
        let (noun, verb) = s.id.split_once('.').unwrap_or((s.id, "x"));
        assert!(!noun.is_empty() && !verb.contains('.'), "{}: noun.verb, or a read's one word", s.id);
        assert!(s.id.chars().all(|c| c.is_ascii_lowercase() || c == '.'), "{}", s.id);
        assert!(!s.title.is_empty() && !s.summary.is_empty(), "{}", s.id);
        let mut names: Vec<&str> = s.args.iter().map(|a| a.name).collect();
        names.sort_unstable();
        names.dedup();
        assert_eq!(names.len(), s.args.len(), "{}: an arg twice", s.id);
    }
}

#[test]
fn each_agent_version_stays_within_its_spec() {
    for s in &SPECS {
        let agent = s.agent.unwrap_or_else(|| panic!("{}: every D2 command has the agent's version", s.id));
        assert!(agent.effects.within(s.effects), "{}: {:?} beyond {:?}", s.id, agent.effects.names(), s.effects.names());
        assert!(!s.effects.has(Effects::USER_ONLY), "{}: the user's only, with an agent version", s.id);
        assert!(!agent.how.is_empty(), "{}", s.id);
        let read = ["state", "commands", "log"].contains(&s.id);
        if read {
            assert_eq!(s.effects, Effects::READ, "{}: a read only reads", s.id);
            assert!(s.rows.is_empty(), "{}: no user row", s.id);
        } else {
            assert!(!s.effects.has(Effects::READ), "{}: a verb isn't a read", s.id);
        }
    }
    // §3.3's own words: the split's, the panel's and scroll's, exactly.
    let of = |id: &str| SPECS.iter().find(|s| s.id == id).expect("listed").effects;
    assert_eq!(of("pane.split"), Effects::LAYOUT.and(Effects::ADD).and(Effects::PERSIST));
    assert_eq!(of("panel.set"), Effects::LAYOUT.and(Effects::PERSIST));
    assert_eq!(of("scroll.to"), Effects::SCROLL);
}

#[test]
fn effects_combine_contain_and_name() {
    let (s, a, r) = (Effects::SHOW, Effects::ADD, Effects::REMOVE);
    let sa = s.and(a);
    assert_eq!(s.and(s), s, "a flag twice is once");
    assert!(sa.has(s) && sa.has(a) && sa.has(sa));
    assert!(!sa.has(r) && !s.has(sa));
    assert!(s.within(sa) && sa.within(sa));
    assert!(!sa.within(s) && !r.within(sa));
    assert_eq!(sa.names(), ["SHOW", "ADD"]);
    assert_eq!(Effects::ATTACH.and(Effects::READ).and(Effects::USER_ONLY).names(), ["READ", "DAEMON(attach)", "USER_ONLY"]);
    let all = Effects::NAMES.iter().fold(Effects::READ, |e, (f, _)| e.and(*f));
    assert_eq!(all.names().len(), 10, "each flag its own bit");
}

/// The labels the palette showed before the registry (main `99973a98`'s
/// literals), and the rest of every registry chord's.
#[test]
fn labels_are_as_the_palette_shows_them() {
    for (chord, mac, want) in [
        ("ctrl-\\", false, "Ctrl+\\"),
        ("cmd-\\", true, "⌘\\"),
        ("ctrl-shift-\\", false, "Ctrl+Shift+\\"),
        ("cmd-shift-\\", true, "⌘⇧\\"),
        ("ctrl-|", false, "Ctrl+|"),
        ("ctrl-b", false, "Ctrl+B"),
        ("cmd-b", true, "⌘B"),
        ("ctrl-alt-b", false, "Ctrl+Alt+B"),
        ("cmd-alt-b", true, "⌘⌥B"),
        ("ctrl-,", false, "Ctrl+,"),
        ("cmd-,", true, "⌘,"),
        ("ctrl-shift-u", false, "Ctrl+Shift+U"),
        ("cmd-shift-u", true, "⌘⇧U"),
        ("ctrl-alt-u", false, "Ctrl+Alt+U"),
        ("ctrl-w", false, "Ctrl+W"),
        ("cmd-w", true, "⌘W"),
        ("ctrl-1", false, "Ctrl+1"),
        ("cmd-8", true, "⌘8"),
        ("ctrl-tab", false, "Ctrl+Tab"),
        ("ctrl-tab", true, "⌃Tab"),
        ("ctrl-shift-tab", true, "⌃⇧Tab"),
        ("ctrl-pagedown", false, "Ctrl+PageDown"),
        ("cmd-pageup", true, "⌘PageUp"),
        ("cmd-}", true, "⌘}"),
        ("cmd-shift-[", true, "⌘⇧["),
        ("ctrl--", false, "Ctrl+-"),
        ("cmd--", true, "⌘-"),
        ("alt-x", true, "⌥X"),
        ("shift-f6", false, "Shift+F6"),
        ("f6", false, "F6"),
    ] {
        assert_eq!(label(chord, mac), want, "{chord} (mac {mac})");
    }
}

#[test]
fn every_row_is_an_instance_of_its_spec_and_its_chords_parse_once() {
    for (s, r) in every_row() {
        for (name, _) in r.args {
            assert!(s.args.iter().any(|a| a.name == *name), "{}: {}'s arg {name} isn't one of its Spec's", s.id, r.title);
        }
        assert!(!r.title.is_empty());
        for os in Os::ALL {
            for c in r.keys.on(os) {
                parse(c);
                assert!(!label(c, os == Os::Mac).is_empty());
            }
        }
        // Keys bind an action; an action is bound by keys.
        assert_eq!(r.action.is_some(), !r.keys.on(Os::Linux).is_empty(), "{}", r.title);
    }
    for s in &SPECS {
        assert_eq!(s.palette(), s.rows.iter().any(|r| r.app.is_some()), "{}", s.id);
    }
    assert!(SPECS.iter().any(Spec::palette) && SPECS.iter().any(|s| !s.palette()));
    // No chord twice in one context, on any OS; no action or palette act
    // twice.
    let rows: Vec<&Row> = every_row().map(|(_, r)| r).collect();
    for os in Os::ALL {
        let mut seen: Vec<(gpui_kit::Keystroke, Option<&str>)> = Vec::new();
        for r in &rows {
            for c in r.keys.on(os) {
                let k = (parse(c), r.keys.context);
                assert!(!seen.contains(&k), "{c} twice ({os:?})");
                seen.push(k);
            }
        }
    }
    for (i, r) in rows.iter().enumerate() {
        assert!(r.action.is_none() || !rows[..i].iter().any(|o| o.action == r.action), "{:?} twice", r.action);
        assert!(r.app.is_none() || !rows[..i].iter().any(|o| o.app == r.app), "{:?} twice", r.app);
    }
}

/// The key tables the rest of the desk reads (its bindings, the repeat
/// filter, the clash tests) give the registry's chords for its rows.
#[test]
fn the_key_tables_are_the_registrys() {
    for (os, mac) in [(Os::Linux, false), (Os::Mac, true)] {
        let first = |r: &Row| r.keys.on(os)[0];
        assert_eq!(panel_keys(mac), (first(&TOGGLE_RAIL), first(&TOGGLE_RIGHT)), "{os:?}");
        let (settings, usage, alt) = crate::views::view_keys(mac, !mac);
        assert_eq!((settings, usage), (first(&SETTINGS), first(&USAGE)), "{os:?}");
        assert_eq!(alt, USAGE.keys.on(os).get(1).copied(), "{os:?}");
        let tabs = tab_keys(mac);
        let of = |what: TabKey| -> Vec<&str> { tabs.iter().filter(|(_, w)| *w == what).map(|(k, _)| *k).collect() };
        assert_eq!(of(TabKey::Close), CLOSE_TAB.keys.on(os), "{os:?}");
        assert_eq!(of(TabKey::Next), NEXT_TAB.keys.on(os), "{os:?}");
        assert_eq!(of(TabKey::Prev), PREV_TAB.keys.on(os), "{os:?}");
        assert_eq!(of(TabKey::Last), LAST_TAB.keys.on(os), "{os:?}");
        for (n, row) in TAB_NTH.iter().enumerate() {
            assert_eq!(of(TabKey::Nth(n)), row.keys.on(os), "{os:?} tab {n}");
        }
        let panes = pane_keys(mac);
        let split = |what: crate::app::PaneKey| -> Vec<&str> { panes.iter().filter(|(_, w)| *w == what).map(|(k, _)| *k).collect() };
        assert_eq!(split(crate::app::PaneKey::Split), SPLIT_RIGHT.keys.on(os), "{os:?}");
        assert_eq!(split(crate::app::PaneKey::SplitDown), SPLIT_DOWN.keys.on(os), "{os:?}");
    }
    // Windows reads Linux's tables but for Usage's Ctrl+Alt+U (AltGr).
    assert_eq!(crate::views::view_keys(false, false).2, USAGE.keys.on(Os::Windows).get(1).copied());
    for r in every_row().map(|(_, r)| r).filter(|r| r.title != USAGE.title) {
        assert_eq!(r.keys.on(Os::Windows), r.keys.on(Os::Linux), "{}", r.title);
    }
}

/// Drift (§3.1): every key bound to a registry row's action is one of its
/// chords on this OS, in its context, and each of its chords is bound.
#[gpui_kit::test]
fn every_key_bound_for_a_registry_row_is_its_chord(cx: &mut gpui_kit::TestAppContext) {
    cx.update(|cx| {
        gpui_kit::init(cx);
        crate::app::bind_keys(cx);
        let keymap = cx.key_bindings();
        let keymap = keymap.borrow();
        let mut checked = 0;
        for (_, r) in every_row() {
            let Some(action) = r.action else { continue };
            let name = format!("synaps_desktop::{action}");
            let bound: Vec<(gpui_kit::Keystroke, Option<String>)> = keymap
                .bindings()
                .filter(|b| b.action().name() == name)
                .map(|b| {
                    assert_eq!(b.keystrokes().len(), 1, "{name}: one keystroke");
                    (b.keystrokes()[0].inner().clone(), b.predicate().map(|p| p.to_string()))
                })
                .collect();
            let want: Vec<(gpui_kit::Keystroke, Option<String>)> =
                r.keys.on(Os::here()).iter().map(|c| (parse(c), r.keys.context.map(str::to_string))).collect();
            assert_eq!(bound.len(), want.len(), "{name}: bound {bound:?}, the registry's {want:?}");
            for w in &want {
                assert!(bound.contains(w), "{name}: {w:?} not bound ({bound:?})");
            }
            checked += 1;
        }
        assert_eq!(checked, 18, "every keyed row: 2 splits, 2 panels, 2 views, close, next, previous, 8 tabs, last");
    });
}

/// `fixtures/commands.json`: the registry's listing, compared as JSON.
#[test]
fn the_listing_is_the_golden_one() {
    let golden: Value = serde_json::from_str(include_str!("../fixtures/commands.json")).expect("the golden listing");
    let now = listing();
    assert!(
        now == golden,
        "the listing changed; if that's meant, this is the new fixtures/commands.json:\n{}",
        serde_json::to_string_pretty(&now).unwrap_or_default()
    );
}
