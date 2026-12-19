//! The read book's tests (app-control DESIGN v4.1 §4.4, R4-1, D1): the
//! poll and the prune as the model had them, and the hold: held, `saw`
//! and `opened` do nothing; the poll and the prune go on.

use serde_json::{Value, json};

use super::*;

fn list(v: Value) -> Vec<SessionMeta> {
    serde_json::from_value(v).expect("sessions")
}

/// `s` (journal `j`) with this many messages, busy or not, a TUI on it or
/// not; and `b`, at rest.
fn polled(busy: bool, messages: usize, tui: bool) -> Vec<SessionMeta> {
    let roster = if tui { json!([{"id": 1, "kind": "tui", "name": "tui"}]) } else { json!([]) };
    list(json!([
        {"id": "s", "journal_id": "j", "lifecycle": "live", "busy": busy, "messages": messages, "roster": roster},
        {"id": "b", "lifecycle": "live"},
    ]))
}

const OFF: fn(&str) -> bool = |_| false;

#[test]
fn the_poll_marks_what_moved_off_screen() {
    let mut book = ReadBook::default();
    book.polled(&polled(false, 2, false), OFF);
    assert!(!book.is_unread("s"), "a first sighting is no news");
    book.polled(&polled(false, 2, false), OFF);
    assert!(!book.is_unread("s"), "nothing moved");
    book.polled(&polled(false, 3, false), OFF);
    assert!(book.is_unread("s") && book.is_unread("j"), "a message came: the session and its journal");
    assert!(!book.is_unread("b") && !book.is_unread(""), "b at rest; no empty journal marked");

    let mut book = ReadBook::default();
    book.polled(&polled(true, 3, false), OFF);
    book.polled(&polled(false, 3, false), OFF);
    assert!(book.is_unread("s"), "a turn ended");
    let mut book = ReadBook::default();
    book.polled(&polled(false, 3, false), OFF);
    book.polled(&polled(true, 3, false), OFF);
    assert!(!book.is_unread("s"), "a turn started: not yet");

    // On screen, or on a TUI's: never marked; the baseline still moves.
    let mut book = ReadBook::default();
    book.polled(&polled(false, 2, false), OFF);
    book.polled(&polled(false, 5, false), |id| id == "s");
    assert!(!book.is_unread("s"), "on screen");
    book.polled(&polled(false, 5, true), OFF);
    assert!(!book.is_unread("s"), "on screen until now: its baseline is its transcript's, not the poll's");
    book.polled(&polled(false, 6, true), OFF);
    assert!(!book.is_unread("s"), "a TUI shows it: read there");
    book.polled(&polled(false, 6, false), OFF);
    assert!(!book.is_unread("s"), "the TUI's messages were its baseline");

    // A session that leaves the list loses its baseline.
    let mut book = ReadBook::default();
    book.polled(&polled(false, 2, false), OFF);
    book.polled(&list(json!([{"id": "b", "lifecycle": "live"}])), OFF);
    book.polled(&polled(false, 9, false), OFF);
    assert!(!book.is_unread("s"), "back in the list: a first sighting");
}

#[test]
fn saw_is_the_baseline_and_opened_reads() {
    let mut book = ReadBook::default();
    book.polled(&polled(true, 2, false), OFF);
    book.saw("s", (5, false));
    book.polled(&polled(false, 5, false), OFF);
    assert!(!book.is_unread("s"), "seen on screen as its transcript had it");
    book.polled(&polled(false, 6, false), OFF);
    assert!(book.is_unread("s") && book.is_unread("j"));
    book.opened("s", "j");
    assert!(!book.is_unread("s") && !book.is_unread("j"), "opened: read, with its journal");
    // A first `saw` makes a baseline.
    let mut book = ReadBook::default();
    book.saw("s", (6, false));
    book.polled(&polled(false, 7, false), OFF);
    assert!(book.is_unread("s"));
}

/// R4-1: held, a departure's `saw` and an open's `opened` write nothing:
/// the baseline stays the last poll's, so the next poll marks what's
/// newer; a mark stays. The poll and the prune go on.
#[test]
fn held_the_book_keeps_its_baseline_and_its_marks() {
    let mut book = ReadBook::default();
    assert!(!book.held(), "never held unless set");
    book.polled(&polled(true, 2, false), OFF);
    book.set_held(true);
    assert!(book.held());
    book.saw("s", (5, false));
    book.set_held(false);
    book.polled(&polled(false, 5, false), OFF);
    assert!(book.is_unread("s"), "held, the departure wrote no baseline: the turn's end is news");

    book.set_held(true);
    book.opened("s", "j");
    assert!(book.is_unread("s") && book.is_unread("j"), "held, opening it read nothing");
    // Held, the poll still marks and the prune still prunes.
    book.polled(&polled(false, 6, false), OFF);
    book.mark("gone");
    book.prune(|id| id != "gone");
    assert!(!book.is_unread("gone") && book.is_unread("s"), "the prune, held");
    book.set_held(false);
    assert!(!book.held());
    book.opened("s", "j");
    assert!(!book.is_unread("s") && !book.is_unread("j"), "let go, opened: read");
}

#[test]
fn the_prune_keeps_what_is_listed() {
    let mut book = ReadBook::default();
    book.prune(|_| false);
    assert!(book.no_unread());
    book.mark("a");
    book.mark("b");
    book.prune(|id| id == "a");
    assert!(book.is_unread("a") && !book.is_unread("b"));
    book.prune(|_| false);
    assert!(book.no_unread());
}

/// `agent_shown` (§4.4 step 3): a chat an agent brought on screen is no
/// baseline of the user's: `saw` skips it, and the poll judges it as if
/// it were off screen. A human selecting it, or it leaving the screen,
/// ends that; then it is on screen as ever.
#[test]
fn agent_shown_is_judged_off_screen_until_a_human_selects_it() {
    const ON: fn(&str) -> bool = |id| id == "s";
    let mut book = ReadBook::default();
    book.polled(&polled(false, 2, false), OFF);
    book.agent_show("s");
    book.saw("s", (9, false));
    assert_eq!(book.seen_of("s"), Some((2, false)), "saw skips it: the last poll's baseline stands");
    book.polled(&polled(false, 3, false), ON);
    assert!(book.is_unread("s") && book.is_unread("j"), "on screen, by the agent's account: judged as off screen");
    assert_eq!(book.seen_of("s"), Some((3, false)), "and its baseline is the poll's");
    book.polled(&polled(false, 4, false), ON);
    assert!(book.is_agent_shown("s"), "still on screen: still the agent's");

    book.human_selected("s");
    assert!(!book.is_agent_shown("s"));
    book.saw("s", (5, false));
    assert_eq!(book.seen_of("s"), Some((5, false)), "the user's again: saw is its baseline");
    let mut book = ReadBook::default();
    book.polled(&polled(false, 2, false), OFF);
    book.agent_show("s");
    book.polled(&polled(false, 2, false), OFF);
    assert!(!book.is_agent_shown("s"), "off screen: forgotten at the poll");
    book.polled(&polled(false, 3, false), ON);
    assert!(!book.is_unread("s"), "then on screen as ever: no news");
    let mut book = ReadBook::default();
    book.polled(&polled(false, 2, false), OFF);
    book.agent_show("s");
    book.agent_show("b");
    book.human_selected("b");
    assert!(book.is_agent_shown("s") && !book.is_agent_shown("b"), "one session's selection is its own");
}
