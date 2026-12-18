//! The output ledger (`retained-output.md` §7, O1a's evidence 8): its
//! budget measured, refusals without eviction, eviction among outputs
//! only, held versions charged, tokens never reused, the desk cut.

use super::*;
use crate::retained::receipts::Receipt;
use crate::transcript::framing::Framing;

/// A live final at the 256 KiB ceiling: 262,144 B and its 55-byte marker.
const CEILING: usize = 262_144 + 55;
/// The default final: 30,000 B and its 58-byte marker.
const DEFAULT: usize = 30_000 + 58;

fn admitted(a: Admit) -> (Token, Vec<Token>) {
    match a {
        Admit::Admitted { token, evicted } => (token, evicted),
        Admit::Refused => panic!("refused"),
    }
}

#[test]
fn the_ceiling_holds_31_finals_and_the_default_269() {
    let mut l = OutputLedger::default();
    for i in 0..31 {
        let (t, ev) = admitted(l.admit(1, CEILING, usize::MAX));
        assert_eq!((t, ev.len()), (i, 0));
    }
    // The 32nd evicts the oldest: 31 is what the budget holds.
    let (_, ev) = admitted(l.admit(1, CEILING, usize::MAX));
    assert_eq!((ev, l.len()), (vec![0], 31));
    assert!(l.used() <= OUTPUT_BYTES);
    let ceiling = l.len();
    // The default size, over two lineages (256 entries each).
    let mut l = OutputLedger::default();
    // Bounded, so a ledger that never evicts fails here rather than hangs.
    let mut n = 0;
    for _ in 0..1_000 {
        match l.admit(n % 2, DEFAULT, usize::MAX) {
            Admit::Admitted { evicted, .. } if evicted.is_empty() => n += 1,
            _ => break,
        }
    }
    assert_eq!(n, 269);
    eprintln!("measured: {ceiling} ceiling finals ({CEILING} B), {n} default finals ({DEFAULT} B) in {OUTPUT_BYTES} B");
}

#[test]
fn a_refusal_evicts_and_copies_nothing() {
    let mut l = OutputLedger::default();
    let mut tokens = Vec::new();
    for _ in 0..8 {
        let (t, _) = admitted(l.admit(1, OUTPUT_PAYLOAD_MAX - ENTRY_COST, usize::MAX));
        tokens.push(t);
    }
    // Every one held: shown, borrowed, or open in a tab while its row is there.
    for (i, &t) in tokens.iter().enumerate() {
        l.hold(t, [Hold::Shown, Hold::Job, Hold::Tab][i % 3]);
    }
    let before = l.clone();
    assert_eq!(l.admit(2, 10, usize::MAX), Admit::Refused);
    assert_eq!(l.churn().refused, before.churn().refused + 1);
    let mut after = l.clone();
    after.churn = before.churn;
    assert_eq!(after, before, "nothing evicted, nothing charged");
    // Too big for a payload, or more than the window has: refused.
    assert_eq!(l.admit(2, OUTPUT_PAYLOAD_MAX + 1, usize::MAX), Admit::Refused);
    let mut l = OutputLedger::default();
    assert_eq!(l.admit(1, 100, 100 + ENTRY_COST - 1), Admit::Refused);
    assert_eq!(l.admit(1, 100, 100 + ENTRY_COST), Admit::Admitted { token: 0, evicted: vec![] });
}

#[test]
fn an_output_evicts_only_outputs_oldest_first_and_never_what_is_held() {
    let mut l = OutputLedger::default();
    let size = OUTPUT_BYTES / 4 - ENTRY_COST;
    let size = size.min(OUTPUT_PAYLOAD_MAX);
    let mut t = Vec::new();
    for _ in 0..100 {
        match l.admit(1, size, usize::MAX) {
            Admit::Admitted { token, evicted } if evicted.is_empty() => t.push(token),
            _ => break,
        }
    }
    assert_eq!(t.len(), 7);
    // 0 on screen, 1 borrowed, 2 in a tab with its row, 3 in a tab
    // without it (an orphan tab: evictable, as a file's is).
    l.hold(t[1], Hold::Shown);
    l.hold(t[2], Hold::Job);
    l.hold(t[3], Hold::Tab);
    l.hold(t[4], Hold::Tab);
    l.set_row(t[4], false);
    let (_, ev) = admitted(l.admit(2, size, usize::MAX));
    // t[0] went to the loop's last admission; 1–3 are held, so the oldest
    // evictable is t[4], its tab's row gone.
    assert_eq!(ev, vec![t[4]]);
    let (_, ev) = admitted(l.admit(2, size, usize::MAX));
    assert_eq!(ev, vec![t[5]]);
    assert!(l.lands(t[1]) && l.lands(t[2]) && l.lands(t[3]));
}

#[test]
fn the_whole_ledger_must_have_room_too() {
    let mut l = OutputLedger::default();
    let (a, _) = admitted(l.admit(1, 10_000, usize::MAX));
    let (b, _) = admitted(l.admit(1, 10_000, usize::MAX));
    // The window has 5,000 B free: one output goes to make room.
    let (_, ev) = admitted(l.admit(1, 10_000, 5_000));
    assert_eq!(ev, vec![a]);
    // Free nothing, and nothing evictable: refused.
    l.hold(b, Hold::Job);
    l.hold(2, Hold::Job);
    assert_eq!(l.admit(1, 1, 0), Admit::Refused);
    assert!(l.lands(b) && l.lands(2));
}

#[test]
fn a_lineage_past_its_cap_evicts_its_own_oldest() {
    let mut l = OutputLedger::default();
    for _ in 0..OUTPUTS_MAX {
        admitted(l.admit(1, 10, usize::MAX));
    }
    admitted(l.admit(2, 10, usize::MAX));
    assert_eq!(l.entries(1), OUTPUTS_MAX);
    let (_, ev) = admitted(l.admit(1, 10, usize::MAX));
    assert_eq!((ev, l.entries(1), l.entries(2)), (vec![0], OUTPUTS_MAX, 1));
    // At its cap with the budget full too: its own oldest makes the room,
    // and nothing else goes.
    let mut l = OutputLedger::default();
    let size = OUTPUT_BYTES / OUTPUTS_MAX - ENTRY_COST;
    let first: Vec<_> = (0..OUTPUTS_MAX).map(|_| admitted(l.admit(1, size, usize::MAX)).0).collect();
    assert_eq!(l.used(), OUTPUT_BYTES);
    let (_, ev) = admitted(l.admit(1, size, usize::MAX));
    assert_eq!((ev, l.used()), (vec![first[0]], OUTPUT_BYTES));
    // Its own all held: refused, though others could go.
    let mut l = OutputLedger::default();
    for t in 0..OUTPUTS_MAX as u64 {
        admitted(l.admit(1, 10, usize::MAX));
        l.hold(t, Hold::Shown);
    }
    admitted(l.admit(2, 10, usize::MAX));
    assert_eq!(l.admit(1, 10, usize::MAX), Admit::Refused);
}

#[test]
fn an_old_version_stays_charged_while_held_and_tokens_are_never_reused() {
    let mut l = OutputLedger::default();
    let (old, _) = admitted(l.admit(1, 1_000, usize::MAX));
    l.hold(old, Hold::Job);
    l.hold(old, Hold::Tab);
    let (new, _) = admitted(l.admit(1, 2_000, usize::MAX));
    // T4's swap: the old one's entry lets it go; the job and the tab hold it.
    l.release(old);
    assert_eq!(l.entries(1), 1);
    assert_eq!(l.used(), 3_000 + 2 * ENTRY_COST);
    assert!(!l.version(old).unwrap().current);
    l.unhold(old, Hold::Job);
    assert!(l.lands(old));
    l.unhold(old, Hold::Tab);
    assert!(!l.lands(old), "the last holder let go");
    assert_eq!(l.used(), 2_000 + ENTRY_COST);
    // Held on screen only: still charged after its entry lets it go.
    let (shown, _) = admitted(l.admit(1, 10, usize::MAX));
    l.hold(shown, Hold::Shown);
    l.release(shown);
    assert!(l.lands(shown) && !l.is_empty());
    l.unhold(shown, Hold::Shown);
    assert!(!l.lands(shown));
    // Released again, or unheld again: nothing.
    l.release(old);
    l.unhold(old, Hold::Tab);
    assert_eq!(l.used(), 2_000 + ENTRY_COST);
    // A release with nothing holding it frees it at once.
    l.release(new);
    assert!(l.is_empty() && l.used() == 0 && l.entries(1) == 0);
    // A late job's token never lands on a later version (T7).
    let (next, _) = admitted(l.admit(1, 5, usize::MAX));
    assert!(next > new && !l.lands(old) && !l.lands(new));
}

#[test]
fn the_desk_cut_keeps_whole_lines_and_its_actual_count() {
    assert_eq!(desk_cut(""), 0);
    let small = "a\nb\n".repeat(10);
    assert_eq!(desk_cut(&small), small.len());
    let exact = "x".repeat(OUTPUT_PAYLOAD_MAX);
    assert_eq!(desk_cut(&exact), OUTPUT_PAYLOAD_MAX);
    // Lines: up to the last LF within the cap.
    let lines = "0123456789abcde\n".repeat(OUTPUT_PAYLOAD_MAX / 16 + 10);
    let k = desk_cut(&lines);
    assert!(k <= OUTPUT_PAYLOAD_MAX && lines[..k].ends_with('\n') && k > OUTPUT_PAYLOAD_MAX - 16);
    assert_eq!(k, OUTPUT_PAYLOAD_MAX);
    let shifted = format!("_{lines}");
    assert_eq!(desk_cut(&shifted), OUTPUT_PAYLOAD_MAX - 15);
    // One long first line: the last char boundary within the cap.
    let wide = format!("a{}", "é".repeat(OUTPUT_PAYLOAD_MAX));
    let k = desk_cut(&wide);
    assert_eq!(k, OUTPUT_PAYLOAD_MAX - 1);
    assert!(wide.is_char_boundary(k));
    let even = "é".repeat(OUTPUT_PAYLOAD_MAX);
    assert_eq!(desk_cut(&even), OUTPUT_PAYLOAD_MAX);
}

#[test]
fn entry_cost_covers_the_layout() {
    // Per retained version: its ledger record (twice, for a B-tree's
    // half-full nodes), its label and id at their caps, its parsed framing,
    // and O1b's entry record (key, label and id boxes, sizes: 128 B).
    let ledger = 2 * std::mem::size_of::<(Token, Version)>();
    let layout = ledger + crate::retained::LABEL_MAX + crate::retained::CALL_ID_MAX + std::mem::size_of::<Framing>() + 128;
    eprintln!(
        "entry layout: {layout} B of {ENTRY_COST} (ledger {ledger}, framing {}, receipt {} kept apart)",
        std::mem::size_of::<Framing>(),
        std::mem::size_of::<Receipt>()
    );
    assert!(layout <= ENTRY_COST, "{layout}");
}
