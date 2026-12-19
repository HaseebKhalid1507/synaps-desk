//! Receipts' state machine (`retained-output.md` §4–§5, O1a's evidence
//! 3–7): transitions, the caps reached incrementally and past them, both
//! fences, replace proofs, first folds, and the memory bound.

use std::collections::BTreeMap;

use serde_json::{Value, json};

use super::*;
use crate::history::{Hashed, PrefixProof, messages_hash};
use crate::retained::ledger::{Admit, Hold, OutputLedger, Token};
use crate::retained::{OUTPUT_BYTES, RECEIPT_BYTES_MAX};

const L: LineageId = 1;

fn result(id: &str, text: &str) -> Value {
    json!({"role": "user", "content": [{"type": "tool_result", "tool_use_id": id, "content": text}]})
}

fn call(i: usize) -> String {
    format!("toolu_{i:05}")
}

fn pos(msg: u32) -> At {
    At::History(Pos { msg, block: 0 })
}

/// A fold driver: receipts, the ledger and what each token is, as the
/// desk's `Wire` will run them (O1b).
#[derive(Default)]
struct Desk {
    window: Option<Window>,
    ledger: OutputLedger,
    owner: BTreeMap<Token, (LineageId, String)>,
    /// Per lineage, the history it has folded.
    history: BTreeMap<LineageId, Vec<Value>>,
    copies: u64,
}

impl Desk {
    fn new() -> Self {
        Desk { window: Some(Window::new(1)), ..Default::default() }
    }

    fn w(&mut self) -> &mut Window {
        self.window.as_mut().expect("window")
    }

    /// Offer one form; on an attempt, the ledger admits `kept` (a copy) or
    /// refuses, and the receipts hear it.
    fn offer(&mut self, lineage: LineageId, id: &str, at: At, text: &str, kept: usize) -> Decision {
        let eligible = text.len() > 16;
        let d = self.w().observe(lineage, id, at, fingerprint(text), eligible);
        if d == Decision::Attempt {
            match self.ledger.admit(lineage, kept, usize::MAX) {
                Admit::Admitted { token, evicted } => {
                    self.copies += 1;
                    for t in evicted {
                        let (l, c) = self.owner.remove(&t).expect("owned");
                        self.w().evicted(l, &c);
                    }
                    self.owner.insert(token, (lineage, id.to_string()));
                    let form = match at {
                        At::Live { .. } => Form::Live,
                        At::History(_) => Form::History,
                        At::Row => Form::Row,
                    };
                    if self.w().settle(lineage, id, form, true).is_some() {
                        let t = self.owner.iter().find(|(t, (l, c))| **t != token && *l == lineage && c == id).map(|(t, _)| *t);
                        if let Some(t) = t {
                            self.owner.remove(&t);
                            self.ledger.release(t);
                        }
                    }
                }
                Admit::Refused => {
                    let form = match at {
                        At::Live { .. } => Form::Live,
                        At::History(_) => Form::History,
                        At::Row => Form::Row,
                    };
                    self.w().settle(lineage, id, form, false);
                }
            }
        }
        check(self.window.as_ref().expect("window"));
        d
    }

    /// Fold `messages` appended to `lineage`'s history: each result
    /// offered as History at its position, then the index takes the
    /// reader's proof of the append (its prefix's hash, its end's).
    fn append(&mut self, lineage: LineageId, messages: Vec<Value>, kept: impl Fn(&str) -> usize) {
        let held = self.history.get(&lineage).cloned().unwrap_or_default();
        let base = held.len();
        self.offer_from(lineage, base, &messages, kept);
        let mut all = held.clone();
        all.extend(messages.iter().cloned());
        let proof = PrefixProof { len: all.len(), onto: messages_hash(&held), hash: messages_hash(&all), prefixes: None };
        self.w().append(lineage, base, messages.len(), Some(&proof));
        self.history.insert(lineage, all);
    }

    /// Each result of `messages`, the history's from `base` on, offered as
    /// History at its position.
    fn offer_from(&mut self, lineage: LineageId, base: usize, messages: &[Value], kept: impl Fn(&str) -> usize) {
        for (p, id) in tool_results(messages) {
            let p = Pos { msg: p.msg + base as u32, block: p.block };
            let text = messages[(p.msg as usize) - base]["content"][p.block as usize]["content"].as_str().unwrap().to_string();
            self.offer(lineage, id, At::History(p), &text, kept(id));
        }
    }

    /// A replace of `lineage`'s history with `messages`, with the reader's
    /// proof of it, folded per what it proved.
    fn replace(&mut self, lineage: LineageId, messages: Vec<Value>, kept: impl Fn(&str) -> usize) -> Proof {
        let proof = Hashed::of(&messages).proof();
        let proved = self.w().replace(lineage, &messages, Some(&proof));
        if let Proof::Extension { from } = proved {
            self.offer_from(lineage, from, &messages[from..], kept);
        }
        self.history.insert(lineage, messages);
        proved
    }

    /// Every result in `lineage`'s history offered again, as a careless
    /// refold would: none may be attempted.
    fn refold_all(&mut self, lineage: LineageId) -> Vec<Decision> {
        let h = self.history[&lineage].clone();
        tool_results(&h)
            .map(|(p, id)| {
                let text = h[p.msg as usize]["content"][p.block as usize]["content"].as_str().unwrap().to_string();
                self.offer(lineage, id, At::History(p), &text, 1)
            })
            .collect()
    }
}

/// What every window keeps true: each index's retirable count, the
/// window's total, sorted unique receipts, capacities within their bound,
/// and `bytes` the containers' exact size.
fn check(w: &Window) {
    let mut total = 0;
    for (l, ix) in &w.indexes {
        assert_eq!(ix.retirable(), ix.receipts.iter().filter(|r| r.retirable()).count(), "lineage {l}: retirable");
        assert!(ix.receipts.windows(2).all(|p| p[0].call < p[1].call), "lineage {l}: sorted, unique");
        assert!(
            ix.receipts.capacity() <= (2 * ix.len()).max(INDEX_FLOOR) && ix.receipts.capacity() <= RECEIPTS_MAX,
            "lineage {l}: capacity"
        );
        assert_eq!(ix.bytes(), ix.receipts.capacity() * 64);
        assert_eq!(ix.is_empty(), ix.receipts.is_empty());
        total += ix.len();
    }
    assert_eq!(w.total(), total);
    assert_eq!(w.bytes(), w.indexes.values().map(|ix| ix.receipts.capacity() * 64).sum::<usize>());
}

fn big(i: usize) -> String {
    format!("result {i}: {}", "x".repeat(40))
}

#[test]
fn a_receipt_is_64_bytes() {
    assert_eq!(std::mem::size_of::<Receipt>(), 64);
    assert_eq!(std::mem::align_of::<Receipt>(), 8);
    assert_eq!((INDEX_FLOOR_BYTES, RECEIPT_BYTES_MAX), (1 << 10, 1 << 20));
}

#[test]
fn a_receipt_keeps_its_first_position_and_seq_and_its_states() {
    let mut d = Desk::new();
    assert!(d.w().index(L).is_none());
    // Between an attempt and its answer: Attempting, and not retirable.
    assert_eq!(d.w().observe(L, "a", pos(3), fingerprint(&big(1)), true), Decision::Attempt);
    let ix = d.w().index(L).unwrap();
    assert_eq!((ix.receipt("a").unwrap().state(Form::History), ix.retirable(), ix.is_empty()), (State::Attempting, 0, false));
    d.w().settle(L, "a", Form::History, false);
    assert_eq!(d.w().index(L).unwrap().retirable(), 1);
    // Seen again elsewhere: its first position stays.
    assert_eq!(d.offer(L, "a", pos(7), &big(1), 10), Decision::Skip(Why::Duplicate));
    assert_eq!(d.w().index(L).unwrap().receipt("a").unwrap().pos(), Some(Pos { msg: 3, block: 0 }));
    // A Live replayed under another seq: its first seq stays.
    assert_eq!(d.offer(L, "b", At::Live { seq: Some(5) }, &big(2), 10), Decision::Attempt);
    assert_eq!(d.offer(L, "b", At::Live { seq: Some(9) }, &big(2), 10), Decision::Skip(Why::Duplicate));
    let r = *d.w().index(L).unwrap().receipt("b").unwrap();
    assert_eq!((r.seq, r.conflict(), r.chosen()), (6, false, Some(Form::Live)));
    // A refusal after a choice hands nothing back to let go.
    assert_eq!(d.w().observe(L, "c", pos(9), fingerprint(&big(3)), true), Decision::Attempt);
    assert_eq!(d.w().settle(L, "c", Form::History, true), None);
    assert_eq!(d.w().observe(L, "c", At::Live { seq: Some(11) }, fingerprint(&big(4)), true), Decision::Attempt);
    assert_eq!(d.w().settle(L, "c", Form::Live, false), None);
    assert_eq!(d.w().index(L).unwrap().receipt("c").unwrap().chosen(), Some(Form::History));
    assert_eq!(d.w().settle(L, "nobody", Form::Live, true), None);
    check(d.w());
}

#[test]
fn a_lineages_receipts_grow_by_doubling_and_shrink_as_they_retire() {
    let mut w = Window::new(1);
    let fp = fingerprint(&big(0));
    let mut caps = Vec::new();
    for i in 0..RECEIPTS_MAX {
        assert_eq!(w.observe(L, &call(i), pos(i as u32), fp, true), Decision::Attempt);
        w.settle(L, &call(i), Form::History, false);
        if [1, 16, 17, 32, 33, 64, 65, 512, 513, RECEIPTS_MAX].contains(&(i + 1)) {
            caps.push((i + 1, w.index(L).unwrap().receipts.capacity()));
        }
    }
    assert_eq!(caps, [(1, 16), (16, 16), (17, 32), (32, 32), (33, 64), (64, 64), (65, 128), (512, 512), (513, 1024), (1024, 1024)]);
    assert_eq!(w.bytes(), RECEIPTS_MAX * 64);
    // Retiring one at a time: the capacity halves once it's past twice
    // the count, never below the floor.
    let ix = w.indexes.get_mut(&L).unwrap();
    let mut seen = Vec::new();
    // Bounded: a retirement that removes nothing must fail here, not hang.
    for _ in 0..=RECEIPTS_MAX {
        if !ix.retire_one() {
            break;
        }
        let (len, cap) = (ix.len(), ix.receipts.capacity());
        if [513, 512, 511, 256, 255, 9, 8, 0].contains(&len) {
            seen.push((len, cap));
        }
    }
    assert_eq!(seen, [(513, 1024), (512, 1024), (511, 512), (256, 512), (255, 256), (9, 16), (8, 16), (0, 16)]);
    assert_eq!((ix.retirable(), ix.frontier()), (0, Pos { msg: RECEIPTS_MAX as u32 - 1, block: 1 }));
}

#[test]
fn an_eligible_live_blocks_history_and_is_never_downgraded() {
    // T3: Live first, admitted; History seen, recorded, never admitted.
    let mut d = Desk::new();
    assert_eq!(d.offer(L, "a", At::Live { seq: Some(7) }, &big(1), 100), Decision::Attempt);
    assert_eq!(d.offer(L, "a", pos(3), &big(2), 100), Decision::Skip(Why::Blocked));
    let r = *d.w().index(L).unwrap().receipt("a").unwrap();
    assert_eq!((r.chosen(), r.state(Form::History)), (Some(Form::Live), State::Blocked));
    // A refused Live stays so: History doesn't go around it.
    let mut d = Desk::new();
    assert_eq!(d.w().observe(L, "b", At::Live { seq: Some(1) }, fingerprint(&big(1)), true), Decision::Attempt);
    d.w().settle(L, "b", Form::Live, false);
    assert_eq!(d.offer(L, "b", pos(1), &big(2), 10), Decision::Skip(Why::Blocked));
}

#[test]
fn a_short_live_never_blocks_history() {
    // T6: a cancel phrase on Live, the partial output on History.
    let mut d = Desk::new();
    assert_eq!(d.offer(L, "a", At::Live { seq: Some(1) }, "Canceled by user", 10), Decision::Skip(Why::NotEligible));
    assert!(d.w().index(L).unwrap().receipt("a").is_none(), "a short form makes no receipt");
    assert_eq!(d.offer(L, "a", pos(1), &big(1), 10), Decision::Attempt);
    assert_eq!(d.w().index(L).unwrap().receipt("a").unwrap().chosen(), Some(Form::History));
    // The other order: History first, then a short Live changes nothing.
    assert_eq!(d.offer(L, "b", pos(2), &big(2), 10), Decision::Attempt);
    assert_eq!(d.offer(L, "b", At::Live { seq: Some(9) }, "Canceled by user", 10), Decision::Skip(Why::NotEligible));
    let r = *d.w().index(L).unwrap().receipt("b").unwrap();
    assert_eq!((r.chosen(), r.state(Form::Live)), (Some(Form::History), State::Short));
}

#[test]
fn history_then_live_upgrades_once_and_a_refused_history_does_not_block_live() {
    // T4: the attach folds History, then the ring's replay brings Live.
    let mut d = Desk::new();
    assert_eq!(d.offer(L, "a", pos(1), &big(1), 100), Decision::Attempt);
    let before = d.ledger.used();
    d.ledger.hold(0, Hold::Job);
    assert_eq!(d.offer(L, "a", At::Live { seq: Some(4) }, &big(2), 200), Decision::Attempt);
    assert_eq!(d.w().index(L).unwrap().receipt("a").unwrap().chosen(), Some(Form::Live));
    // The old History is let go, but a job holds it: still charged.
    assert!(d.ledger.lands(0) && !d.ledger.version(0).unwrap().current);
    assert_eq!(d.ledger.used(), before + 200 + crate::retained::ENTRY_COST);
    d.ledger.unhold(0, Hold::Job);
    assert!(!d.ledger.lands(0));
    // Seen again: nothing (T1).
    assert_eq!(d.offer(L, "a", At::Live { seq: Some(4) }, &big(2), 200), Decision::Skip(Why::Duplicate));
    assert_eq!(d.offer(L, "a", pos(1), &big(1), 100), Decision::Skip(Why::Duplicate));
    // A refused History: Live still gets its own first attempt.
    assert_eq!(d.w().observe(L, "b", pos(2), fingerprint(&big(3)), true), Decision::Attempt);
    d.w().settle(L, "b", Form::History, false);
    assert_eq!(d.offer(L, "b", At::Live { seq: Some(5) }, &big(4), 10), Decision::Attempt);
}

#[test]
fn a_conflict_is_marked_once_and_never_attempted() {
    // T2.
    let mut d = Desk::new();
    assert_eq!(d.offer(L, "a", At::Live { seq: Some(1) }, &big(1), 10), Decision::Attempt);
    let copies = d.copies;
    for _ in 0..3 {
        assert_eq!(d.offer(L, "a", At::Live { seq: Some(1) }, &big(2), 10), Decision::Skip(Why::Conflict));
    }
    let r = *d.w().index(L).unwrap().receipt("a").unwrap();
    assert!(r.conflict());
    assert_eq!((d.copies, r.chosen()), (copies, Some(Form::Live)));
}

#[test]
fn an_evicted_output_is_never_retried() {
    // T5: evicted, then a replay and a refold: nothing.
    let mut d = Desk::new();
    assert_eq!(d.offer(L, "a", pos(1), &big(1), 10), Decision::Attempt);
    d.w().evicted(L, "a");
    assert_eq!(d.offer(L, "a", pos(1), &big(1), 10), Decision::Skip(Why::Duplicate));
    assert_eq!(d.offer(L, "a", At::Live { seq: Some(3) }, &big(9), 10), Decision::Attempt, "Live is another form's first attempt");
    let r = *d.w().index(L).unwrap().receipt("a").unwrap();
    assert_eq!(r.state(Form::History), State::Evicted);
}

#[test]
fn a_row_copy_is_explicit_and_an_eligible_form_replaces_it() {
    // T9.
    let mut d = Desk::new();
    assert_eq!(d.offer(L, "a", At::Row, &big(1), 30), Decision::Attempt);
    assert_eq!(d.w().index(L).unwrap().receipt("a").unwrap().chosen(), Some(Form::Row));
    assert_eq!(d.offer(L, "a", pos(1), &big(2), 50), Decision::Attempt);
    assert_eq!(d.w().index(L).unwrap().receipt("a").unwrap().chosen(), Some(Form::History));
    assert_eq!(d.offer(L, "a", At::Row, &big(1), 30), Decision::Skip(Why::Duplicate));
    // A refused click: only another click tries again.
    assert_eq!(d.w().observe(L, "b", At::Row, fingerprint(&big(3)), true), Decision::Attempt);
    d.w().settle(L, "b", Form::Row, false);
    assert_eq!(d.w().observe(L, "b", At::Row, fingerprint(&big(3)), true), Decision::Attempt);
    // A click on a call whose History is kept: nothing to copy.
    assert_eq!(d.offer(L, "c", pos(2), &big(4), 50), Decision::Attempt);
    assert_eq!(d.offer(L, "c", At::Row, &big(5), 30), Decision::Skip(Why::Kept));
    assert_eq!(d.w().index(L).unwrap().receipt("c").unwrap().chosen(), Some(Form::History));
}

/// 1,500 distinct calls, one fold each, into an empty index: admissions,
/// refusals (pinned outputs fill the budget) and evictions, past
/// `RECEIPTS_MAX`; then identical replacements and refolds change nothing.
#[test]
fn receipts_past_the_cap_incrementally_then_identical_folds_change_nothing() {
    let mut d = Desk::new();
    let n = 1_500;
    let kept = |id: &str| 180_000 + id[6..].parse::<usize>().unwrap();
    for i in 0..n {
        d.append(L, vec![result(&call(i), &big(i))], kept);
        // Pin every 20th admitted one in a tab with its row: never evicted.
        if i % 20 == 0
            && let Some((&t, _)) = d.owner.iter().find(|(_, (_, c))| *c == call(i))
        {
            d.ledger.hold(t, Hold::Tab);
        }
    }
    let churn = d.ledger.churn();
    assert!(churn.admitted > 0 && churn.refused > 0 && churn.evicted > 0, "{churn:?}");
    let ix = d.w().index(L).unwrap().clone();
    assert_eq!(ix.len(), RECEIPTS_MAX);
    assert!(ix.frontier() > Pos::default(), "retirement moved the frontier");
    // A retired call never comes back.
    assert!(ix.receipt(&call(1)).is_none());
    assert_eq!(d.offer(L, &call(1), pos(1), &big(1), 1), Decision::Skip(Why::BehindFrontier));
    // Identical full replacements and an empty append: proven, nothing new.
    let (window, copies) = (d.window.clone(), d.copies);
    let all = d.history[&L].clone();
    for _ in 0..3 {
        assert_eq!(d.replace(L, all.clone(), kept), Proof::Extension { from: n });
    }
    d.append(L, Vec::new(), kept);
    // A careless refold of everything: none attempted.
    assert!(d.refold_all(L).iter().all(|x| matches!(x, Decision::Skip(Why::Duplicate | Why::BehindFrontier | Why::Blocked))));
    assert_eq!((d.window.clone(), d.copies, d.ledger.churn()), (window, copies, churn));
}

#[test]
fn a_declined_final_replayed_before_its_checkpoint_is_fenced() {
    let mut d = Desk::new();
    // 1,024 live finals, their rounds not yet in the history: no positions.
    for i in 0..RECEIPTS_MAX {
        assert_eq!(d.offer(L, &call(i), At::Live { seq: Some(i as u64) }, &big(i), 10), Decision::Attempt);
        d.w().evicted(L, &call(i));
    }
    let ix = d.w().index(L).unwrap();
    assert_eq!((ix.len(), ix.retirable()), (RECEIPTS_MAX, 0), "no position: never retired");
    // The next is declined and fenced at its seq.
    let next = call(5_000);
    assert_eq!(d.offer(L, &next, At::Live { seq: Some(5_000) }, &big(1), 10), Decision::Skip(Why::Declined));
    assert_eq!(d.w().index(L).unwrap().fence(), Some(5_000));
    // Its replay before the checkpoint (a re-attach's ring): nothing.
    let (window, churn) = (d.window.clone(), d.ledger.churn());
    for _ in 0..3 {
        assert_eq!(d.offer(L, &next, At::Live { seq: Some(5_000) }, &big(1), 10), Decision::Skip(Why::BehindFence));
    }
    assert_eq!((d.window.clone(), d.ledger.churn()), (window, churn));
    // The checkpoint folds every round: positions come, receipts retire,
    // and the declined call's History gets its one attempt.
    let mut msgs: Vec<Value> = (0..RECEIPTS_MAX).map(|i| result(&call(i), &big(i + 100_000))).collect();
    msgs.push(result(&next, &big(7)));
    d.append(L, msgs, |_| 10);
    let r = *d.w().index(L).unwrap().receipt(&next).expect("History got a receipt");
    assert_eq!((r.chosen(), r.state(Form::Live)), (Some(Form::History), State::Unseen));
    // A retired positioned receipt's seq fences its replay too.
    assert!(d.w().index(L).unwrap().receipt(&call(0)).is_none(), "retired");
    assert_eq!(d.offer(L, &call(0), At::Live { seq: Some(0) }, &big(0), 10), Decision::Skip(Why::BehindFence));
    // A new daemon life: its seqs start over, the fence goes.
    d.w().set_life(2);
    assert_eq!(d.w().index(L).unwrap().fence(), None);
    assert_eq!(d.offer(L, "fresh", At::Live { seq: Some(0) }, &big(3), 10), Decision::Attempt);
}

#[test]
fn retiring_a_positioned_receipt_fences_its_live_seq_and_its_position() {
    let mut d = Desk::new();
    assert_eq!(d.offer(L, "a", At::Live { seq: Some(3) }, &big(1), 10), Decision::Attempt);
    assert_eq!(d.offer(L, "a", pos(0), &big(2), 10), Decision::Skip(Why::Blocked));
    d.w().evicted(L, "a");
    let ix = d.w().indexes.get_mut(&L).unwrap();
    assert!(ix.retire_one());
    assert_eq!((ix.fence(), ix.frontier()), (Some(3), Pos { msg: 0, block: 1 }));
    d.w().total -= 1;
    assert_eq!(d.offer(L, "a", At::Live { seq: Some(3) }, &big(1), 10), Decision::Skip(Why::BehindFence));
    assert_eq!(d.offer(L, "a", pos(0), &big(2), 10), Decision::Skip(Why::BehindFrontier));
    assert_eq!(d.offer(L, "b", At::Live { seq: Some(4) }, &big(3), 10), Decision::Attempt, "past the fence: new");
}

#[test]
fn a_live_final_without_a_usable_seq_is_not_captured() {
    let mut d = Desk::new();
    assert_eq!(d.offer(L, "a", At::Live { seq: None }, &big(1), 10), Decision::Skip(Why::NoSeq));
    assert_eq!(d.offer(L, "a", pos(1), &big(1), 10), Decision::Attempt, "its History is attempted");
}

/// Life 1's live finals, with high seqs, then a restart; old receipts
/// retire under life 2's pressure. None of their seqs fences life 2's own
/// low ones (Shady, R201-01).
#[test]
fn a_new_life_keeps_no_old_seq_so_a_later_retirement_brings_back_no_old_fence() {
    let mut d = Desk::new();
    let old = |i: usize| 1_000_000 + i as u64;
    for i in 0..4 {
        assert_eq!(d.offer(L, &call(i), At::Live { seq: Some(old(i)) }, &big(i), 10), Decision::Attempt);
        d.w().evicted(L, &call(i));
    }
    // Calls 1 to 3 checkpointed in life 1.
    for i in 1..4 {
        assert_eq!(d.offer(L, &call(i), pos(i as u32), &big(i), 10), Decision::Skip(Why::Blocked));
    }
    let seqs = |d: &Desk| (0..4).map(|i| d.window.as_ref().unwrap().index(L).unwrap().receipt(&call(i)).unwrap().seq).collect::<Vec<_>>();
    d.w().set_life(1);
    assert_eq!(seqs(&d), (0..4).map(|i| old(i) + 1).collect::<Vec<_>>(), "a reconnect within a life keeps them");
    d.w().set_life(2);
    // What was seen and decided stays: a replay is still a duplicate.
    let r = *d.w().index(L).unwrap().receipt(&call(1)).unwrap();
    assert_eq!((r.state(Form::Live), r.state(Form::History), r.pos()), (State::Evicted, State::Blocked, Some(Pos { msg: 1, block: 0 })));
    assert_eq!(d.offer(L, &call(1), pos(1), &big(1), 10), Decision::Skip(Why::Duplicate));
    // Call 0 is checkpointed only in life 2, at the smallest position: the
    // first to retire.
    assert_eq!(d.offer(L, &call(0), pos(0), &big(0), 10), Decision::Skip(Why::Blocked));
    assert_eq!(d.w().index(L).unwrap().retirable(), 4);
    // Life 2's finals, from seq 0, fill the lineage; past its cap each
    // retires an old receipt, and the next fresh low seq is still new.
    let mut seq = 0;
    for _ in 4..RECEIPTS_MAX {
        assert_eq!(d.offer(L, &format!("life2-{seq}"), At::Live { seq: Some(seq) }, &big(5), 10), Decision::Attempt);
        seq += 1;
    }
    let admitted = d.ledger.churn().admitted;
    for gone in 0..4 {
        assert_eq!(d.offer(L, &format!("life2-{seq}"), At::Live { seq: Some(seq) }, &big(5), 10), Decision::Attempt, "seq {seq}");
        seq += 1;
        let ix = d.w().index(L).unwrap();
        assert!(ix.receipt(&call(gone)).is_none(), "call {gone} retired");
        assert_eq!(ix.fence(), None, "no seq of life 1 fences life 2");
    }
    assert_eq!(d.ledger.churn().admitted, admitted + 4);
}

/// A declined Live, then its History makes the call's receipt, then the
/// same Live replayed: the receipt is the call's, not a pass for its Live
/// (Shady, R201-02). Above the fence, History → Live still upgrades (T4).
#[test]
fn a_declined_live_stays_fenced_when_its_history_makes_the_receipt() {
    let mut d = Desk::new();
    for i in 0..RECEIPTS_MAX {
        assert_eq!(d.offer(L, &call(i), At::Live { seq: Some(i as u64) }, &big(i), 10), Decision::Attempt);
        d.w().evicted(L, &call(i));
    }
    let next = call(5_000);
    assert_eq!(d.offer(L, &next, At::Live { seq: Some(5_000) }, &big(1), 10), Decision::Skip(Why::Declined));
    // The checkpoint: positions come, a receipt retires, and the declined
    // call's History gets its own first attempt.
    let mut msgs: Vec<Value> = (0..RECEIPTS_MAX).map(|i| result(&call(i), &big(i + 100_000))).collect();
    msgs.push(result(&next, &big(7)));
    d.append(L, msgs, |_| 10);
    let r = *d.w().index(L).unwrap().receipt(&next).expect("History made the receipt");
    assert_eq!((r.chosen(), r.state(Form::Live)), (Some(Form::History), State::Unseen));
    assert_eq!(d.w().index(L).unwrap().fence(), Some(5_000));
    // Its Live replayed (a re-attach's ring): behind the fence, every time.
    let (copies, churn) = (d.copies, d.ledger.churn());
    assert_eq!(d.offer(L, &next, At::Live { seq: Some(5_000) }, &big(1), 10), Decision::Skip(Why::BehindFence));
    let window = d.window.clone();
    for _ in 0..2 {
        assert_eq!(d.offer(L, &next, At::Live { seq: Some(5_000) }, &big(1), 10), Decision::Skip(Why::BehindFence));
    }
    assert_eq!((d.window.clone(), d.copies, d.ledger.churn()), (window, copies, churn));
    let r = *d.w().index(L).unwrap().receipt(&next).unwrap();
    assert_eq!((r.chosen(), r.state(Form::Live)), (Some(Form::History), State::Unseen));
    // Another call, History first, then its Live above the fence: upgraded.
    d.append(L, vec![result("up", &big(8))], |_| 10);
    assert_eq!(d.w().index(L).unwrap().receipt("up").unwrap().chosen(), Some(Form::History));
    let (copies, admitted) = (d.copies, d.ledger.churn().admitted);
    assert_eq!(d.offer(L, "up", At::Live { seq: Some(5_001) }, &big(9), 20), Decision::Attempt);
    assert_eq!(d.w().index(L).unwrap().receipt("up").unwrap().chosen(), Some(Form::Live));
    assert_eq!((d.copies, d.ledger.churn().admitted), (copies + 1, admitted + 1));
    assert_eq!(d.offer(L, "up", At::Live { seq: Some(5_001) }, &big(9), 20), Decision::Skip(Why::Duplicate));
}

/// No usable seq, no automatic Live capture, whichever form made the
/// receipt (Shady, R201-02); its first usable seq is its first attempt.
#[test]
fn a_live_with_no_usable_seq_is_not_captured_whoever_made_the_receipt() {
    let mut d = Desk::new();
    assert_eq!(d.offer(L, "a", pos(1), &big(1), 10), Decision::Attempt);
    assert_eq!(d.offer(L, "b", At::Row, &big(2), 10), Decision::Attempt);
    let (window, copies, churn) = (d.window.clone(), d.copies, d.ledger.churn());
    for _ in 0..2 {
        for id in ["a", "b"] {
            assert_eq!(d.offer(L, id, At::Live { seq: None }, &big(3), 20), Decision::Skip(Why::NoSeq), "{id}");
        }
    }
    assert_eq!((d.window.clone(), d.copies, d.ledger.churn()), (window, copies, churn));
    assert_eq!(d.offer(L, "a", At::Live { seq: Some(3) }, &big(3), 20), Decision::Attempt);
    assert_eq!(d.w().index(L).unwrap().receipt("a").unwrap().chosen(), Some(Form::Live));
}

/// A declined Live and a declined History, then a click makes each call's
/// receipt: a click is explicit, and opens neither fence to a later
/// automatic form (Shady, R201-02, the frontier's side too).
#[test]
fn a_clicked_receipt_opens_neither_fence_to_a_declined_form() {
    let mut d = Desk::new();
    for i in 0..RECEIPTS_MAX {
        assert_eq!(d.offer(L, &call(i), At::Live { seq: Some(i as u64) }, &big(i), 10), Decision::Attempt);
        d.w().evicted(L, &call(i));
    }
    assert_eq!(d.offer(L, "live", At::Live { seq: Some(5_000) }, &big(1), 10), Decision::Skip(Why::Declined));
    assert_eq!(d.offer(L, "hist", pos(9_000), &big(2), 10), Decision::Skip(Why::Declined));
    let ix = d.w().index(L).unwrap();
    assert_eq!((ix.fence(), ix.frontier()), (Some(5_000), Pos { msg: 9_000, block: 1 }));
    // Two finals checkpointed past the frontier: room for two clicks.
    for i in 0..2 {
        assert_eq!(d.offer(L, &call(i), pos(9_001 + i as u32), &big(i), 10), Decision::Skip(Why::Blocked));
    }
    for id in ["live", "hist"] {
        assert_eq!(d.offer(L, id, At::Row, &big(3), 10), Decision::Attempt, "{id}");
        assert_eq!(d.w().index(L).unwrap().receipt(id).unwrap().chosen(), Some(Form::Row));
    }
    let (copies, churn) = (d.copies, d.ledger.churn());
    for _ in 0..2 {
        assert_eq!(d.offer(L, "live", At::Live { seq: Some(5_000) }, &big(1), 10), Decision::Skip(Why::BehindFence));
        assert_eq!(d.offer(L, "hist", pos(9_000), &big(2), 10), Decision::Skip(Why::BehindFrontier));
    }
    assert_eq!((d.copies, d.ledger.churn()), (copies, churn));
    for id in ["live", "hist"] {
        let r = *d.w().index(L).unwrap().receipt(id).unwrap();
        assert_eq!((r.chosen(), r.state(Form::Live), r.state(Form::History)), (Some(Form::Row), State::Unseen, State::Unseen), "{id}");
    }
    // The position it learned stands, so its receipt can retire.
    assert_eq!(d.w().index(L).unwrap().receipt("hist").unwrap().pos(), Some(Pos { msg: 9_000, block: 0 }));
}

#[test]
fn a_replace_proves_its_prefix_or_rebases_and_admits_nothing() {
    let mut d = Desk::new();
    let msgs: Vec<Value> = (0..10).map(|i| result(&call(i), &big(i))).collect();
    d.append(L, msgs.clone(), |_| 10);
    // Proven: the same prefix and two more; only those are attempted.
    let mut ext = msgs.clone();
    ext.extend((10..12).map(|i| result(&call(i), &big(i))));
    let copies = d.copies;
    assert_eq!(d.replace(L, ext.clone(), |_| 10), Proof::Extension { from: 10 });
    assert_eq!(d.copies, copies + 2);
    // Retire call 1 by hand (as a cap would): the frontier passes it.
    {
        let ix = d.w().indexes.get_mut(&L).unwrap();
        let i = ix.find(call_key(&call(1))).unwrap();
        ix.update(i, |r| r.flags &= !ENTRY);
        for _ in 0..12 {
            if ix.receipt(&call(1)).is_some() {
                assert!(ix.retire_one());
            }
        }
        assert!(ix.receipt(&call(1)).is_none());
    }
    d.w().total = d.w().indexes[&L].len();
    // Same length, unprovable: call 2 removed, retired call 1 at a later
    // position, a new call 50.
    let mut same = ext.clone();
    same[2] = result(&call(50), &big(50));
    same[11] = result(&call(1), &big(1));
    let copies = d.copies;
    assert_eq!(d.replace(L, same.clone(), |_| 10), Proof::Rebased);
    assert_eq!(d.copies, copies, "a rebasing fold admits nothing");
    let ix = d.w().index(L).unwrap();
    assert_eq!(ix.frontier(), Pos::end(&same));
    assert_eq!(ix.receipt(&call(3)).unwrap().state(Form::History), State::Admitted);
    assert_eq!(ix.receipt(&call(3)).unwrap().pos(), Some(Pos { msg: 3, block: 0 }));
    assert_eq!(ix.receipt(&call(2)).unwrap().pos(), Some(Pos::default()), "gone: first to retire");
    assert!(d.refold_all(L).iter().all(|x| *x != Decision::Attempt));
    assert_eq!(d.copies, copies);
    // A Live-only receipt first seen in a rebase: its History is Rebased.
    assert_eq!(d.offer(L, "live", At::Live { seq: Some(1) }, &big(70), 10), Decision::Attempt);
    let mut with_live = same[1..].to_vec();
    with_live.push(result("live", &big(71)));
    assert_eq!(d.replace(L, with_live, |_| 10), Proof::Rebased);
    assert_eq!(d.w().index(L).unwrap().receipt("live").unwrap().state(Form::History), State::Rebased);
    let copies = d.copies;
    // Shorter: rebased.
    assert_eq!(d.replace(L, same[..5].to_vec(), |_| 10), Proof::Rebased);
    assert_eq!(d.copies, copies);
    // An append after a rebase is attempted as usual.
    d.append(L, vec![result(&call(60), &big(60))], |_| 10);
    assert_eq!(d.copies, copies + 1);
}

#[test]
fn window_pressure_past_its_cap_retires_where_it_can_or_declines() {
    let mut w = Window::new(1);
    let fp = fingerprint(&big(0));
    // Lineage 1: every receipt holds an entry. Lineages 2–8: positioned,
    // no entries, 1,024 each but 2's half pinned by entries.
    for i in 0..RECEIPTS_MAX {
        assert_eq!(w.observe(1, &call(i), pos(i as u32), fp, true), Decision::Attempt);
        w.settle(1, &call(i), Form::History, true);
    }
    for l in 2..=8 {
        for i in 0..RECEIPTS_MAX {
            assert_eq!(w.observe(l, &call(i), pos(i as u32), fp, true), Decision::Attempt);
            w.settle(l, &call(i), Form::History, l == 2 && i % 2 == 0 || l == 8 && i < 1000);
        }
    }
    assert_eq!(w.total(), RECEIPTS_WINDOW_MAX);
    // A ninth lineage's first receipt: the victim is the one with the most
    // retirable (3, the first of 3–7), never 1 (none retirable).
    assert_eq!(w.observe(9, "new", pos(0), fp, true), Decision::Attempt);
    assert_eq!(w.index(3).unwrap().len(), RECEIPTS_MAX - 1);
    assert_eq!(w.index(3).unwrap().frontier(), Pos { msg: 0, block: 1 });
    assert_eq!((w.index(1).unwrap().len(), w.total()), (RECEIPTS_MAX, RECEIPTS_WINDOW_MAX));
    // Lineage 1 at its own cap with nothing retirable: declined, fenced.
    assert_eq!(w.observe(1, "more", pos(5_000), fp, true), Decision::Skip(Why::Declined));
    assert_eq!(w.index(1).unwrap().frontier(), Pos { msg: 5_000, block: 1 });
    assert_eq!(w.observe(1, "more", pos(5_000), fp, true), Decision::Skip(Why::BehindFrontier));
    assert_eq!((w.index(1).unwrap().retirable(), w.index(4).unwrap().retirable()), (0, RECEIPTS_MAX));
    check(&w);
    // Nothing retirable anywhere: declined.
    let mut w = Window::new(1);
    for l in 1..=8 {
        for i in 0..RECEIPTS_MAX {
            w.observe(l, &call(i), At::Live { seq: Some(i as u64) }, fp, true);
            w.settle(l, &call(i), Form::Live, false);
        }
    }
    assert_eq!(w.observe(9, "x", At::Live { seq: Some(77) }, fp, true), Decision::Skip(Why::Declined));
    assert_eq!(w.index(9).unwrap().fence(), Some(77));
    assert_eq!(w.total(), RECEIPTS_WINDOW_MAX);
    check(&w);
}

#[test]
fn receipts_memory_stays_inside_its_bound() {
    let mut w = Window::new(1);
    let fp = fingerprint(&big(0));
    // Fill, retire across lineages, refill: capacities never run away.
    for round in 0..3u32 {
        for l in 0..12u64 {
            for i in 0..1_100u32 {
                let p = Pos { msg: round * 2_000 + i, block: 0 };
                w.observe(l, &format!("{round}-{l}-{i}"), At::History(p), fp, true);
                w.settle(l, &format!("{round}-{l}-{i}"), Form::History, false);
            }
        }
        check(&w);
        let bound = RECEIPT_BYTES_MAX + INDEX_FLOOR_BYTES * 12;
        assert!(w.total() <= RECEIPTS_WINDOW_MAX);
        assert!(w.bytes() <= bound, "{} > {bound}", w.bytes());
        for l in 0..12u64 {
            let ix = w.index(l).unwrap();
            assert!(ix.receipts.capacity() <= (2 * ix.len()).max(INDEX_FLOOR), "lineage {l}");
            assert!(ix.receipts.capacity() <= RECEIPTS_MAX);
        }
    }
    assert_eq!(RECEIPT_BYTES_MAX, 1 << 20);
    eprintln!("receipts: {} held, {} bytes, bound {}", w.total(), w.bytes(), RECEIPT_BYTES_MAX + INDEX_FLOOR_BYTES * 12);
}

#[test]
fn a_first_fold_keeps_the_newest_and_ages_follow_call_order() {
    let mut d = Desk::new();
    let n = 1_500;
    let msgs: Vec<Value> = (0..n).map(|i| result(&call(i), &big(i))).collect();
    // Every result eligible, 262,199 B kept: 31 fit the budget.
    let kept = 262_199;
    let newest_first = (0..n).rev().map(|i| (Pos { msg: i as u32, block: 0 }, kept));
    let frontier = d.w().first_fold(L, &msgs, newest_first, OUTPUT_BYTES, Some(&Hashed::of(&msgs).proof()));
    assert_eq!(frontier, Pos { msg: (n - 31) as u32, block: 0 });
    // Fold forward from the frontier.
    for (p, id) in tool_results(&msgs) {
        d.offer(L, id, At::History(p), &big(p.msg as usize), kept);
    }
    let held: Vec<usize> = d.owner.values().map(|(_, c)| c[6..].parse().unwrap()).collect();
    assert_eq!(held, ((n - 31)..n).collect::<Vec<_>>(), "the newest 31, tokens in call order");
    assert_eq!(d.ledger.churn().evicted, 0, "none evicted for an older one");
    // At most `ATTACH_ELIGIBLE` considered, however much room.
    let mut w = Window::new(1);
    let f = w.first_fold(L, &msgs, (0..n).rev().map(|i| (Pos { msg: i as u32, block: 0 }, 1)), usize::MAX, None);
    assert_eq!(f, Pos { msg: (n - ATTACH_ELIGIBLE) as u32, block: 0 });
    // A later admission evicts the oldest first.
    d.offer(L, "later", pos(n as u32), &big(1), kept);
    let oldest = d.owner.values().map(|(_, c)| c.clone()).filter(|c| c.starts_with("toolu_")).min().unwrap();
    assert_eq!(oldest, call(n - 30));
}

#[test]
fn closing_an_index_ends_its_receipts_and_a_reopen_starts_fresh() {
    let mut d = Desk::new();
    assert_eq!(d.offer(L, "a", pos(1), &big(1), 10), Decision::Attempt);
    d.w().close(L);
    assert_eq!(d.w().total(), 0);
    // The reopened session's fresh fold copies afresh: a new version,
    // charged on its own; the old one is never adopted.
    assert_eq!(d.offer(L, "a", pos(1), &big(1), 10), Decision::Attempt);
    assert_eq!(d.ledger.len(), 2);
}

/// The index state a fold may change: receipts, fences, the proof.
fn state(w: &Window) -> Option<Index> {
    w.index(L).cloned()
}

/// An append's proof as the reader makes it: `held`'s hash, then the
/// whole's.
fn appended(held: &[Value], more: &[Value]) -> PrefixProof {
    let mut all = held.to_vec();
    all.extend(more.iter().cloned());
    PrefixProof { len: all.len(), onto: messages_hash(held), hash: messages_hash(&all), prefixes: None }
}

/// The proof is compared, never worked out: proven, an append takes its
/// end, a replace that keeps the prefix is an extension, a consumed one
/// changes nothing; none of it hashes a message (RDO-01/r3).
#[test]
fn proofs_are_compared_and_nothing_is_hashed_here() {
    let msgs: Vec<Value> = (0..6).map(|i| result(&call(i), &big(i))).collect();
    let (head, tail) = msgs.split_at(4);
    let mut grown = msgs.clone();
    grown.push(result(&call(6), &big(6)));
    let (first, more, whole, extended) =
        (Hashed::of(head).proof(), appended(head, tail), Hashed::of(&msgs).proof(), Hashed::of(&grown).proof());
    let (h4, h6, h7) = (messages_hash(head), messages_hash(&msgs), messages_hash(&grown));
    let before = crate::history::hashed_here();
    let mut w = Window::new(1);
    w.first_fold(L, head, std::iter::empty(), OUTPUT_BYTES, Some(&first));
    assert_eq!(w.index(L).unwrap().digest(), Some(h4));
    w.append(L, 4, 2, Some(&more));
    assert_eq!((w.index(L).unwrap().folded(), w.index(L).unwrap().digest()), (6, Some(h6)));
    // Consumed: the same history replaced again, any number of times.
    let kept = state(&w);
    for _ in 0..3 {
        assert_eq!(w.replace(L, &msgs, Some(&whole)), Proof::Extension { from: 6 });
        assert_eq!(state(&w), kept, "a consumed replace changes nothing");
    }
    assert_eq!(w.replace(L, &grown, Some(&extended)), Proof::Extension { from: 6 });
    assert_eq!((w.index(L).unwrap().folded(), w.index(L).unwrap().digest()), (7, Some(h7)));
    assert_eq!(crate::history::hashed_here(), before, "the index hashed nothing");
}

/// No proof, or one that doesn't fit, proves nothing: the index is
/// unproven and its next replace rebases (admitting nothing), whatever it
/// holds, until a rebase with a whole history's proof proves it again.
#[test]
fn a_missing_or_mismatched_handoff_leaves_the_index_unproven_and_its_next_replace_rebases() {
    let msgs: Vec<Value> = (0..6).map(|i| result(&call(i), &big(i))).collect();
    let (head, tail) = msgs.split_at(4);
    let whole = Hashed::of(&msgs).proof();
    let other: Vec<Value> = (0..6).map(|i| result(&call(i + 100), &big(i))).collect();
    let good = appended(head, tail);
    let unproven = |w: &Window| w.index(L).unwrap().digest().is_none();
    // Appends: none, fed onto another prefix, ending elsewhere, part of an
    // update (from another index than the one folded), onto an unproven one.
    let appends: [(&str, usize, Option<PrefixProof>); 5] = [
        ("none", 4, None),
        ("another prefix", 4, Some(PrefixProof { onto: messages_hash(&head[..3]), ..good.clone() })),
        ("another end", 4, Some(PrefixProof { len: 7, ..good.clone() })),
        ("a whole history's", 4, Some(whole.clone())),
        ("part of its update", 5, Some(good.clone())),
    ];
    for (what, at, proof) in appends {
        let mut d = Desk::new();
        d.w().first_fold(L, head, std::iter::empty(), OUTPUT_BYTES, Some(&Hashed::of(head).proof()));
        d.w().append(L, at, 6 - at, proof.as_ref());
        assert!(unproven(d.w()), "{what}");
        assert_eq!(d.w().index(L).unwrap().folded(), 6, "{what}");
        // Its next replace, the very history it holds: rebased, nothing new.
        let copies = d.copies;
        assert_eq!(d.replace(L, msgs.clone(), |_| 10), Proof::Rebased, "{what}");
        assert_eq!(d.copies, copies, "{what}: a rebase admits nothing");
        // A rebase with a whole history's proof proves it again.
        assert_eq!(d.w().index(L).unwrap().digest(), Some(messages_hash(&msgs)), "{what}");
        assert!(matches!(d.replace(L, msgs.clone(), |_| 10), Proof::Extension { from: 6 }), "{what}");
    }
    // Replaces: a proof of another length, an append's, boundaries cut
    // short, boundaries of other messages' — all rebase; one not of these
    // messages' whole history leaves the index unproven.
    let replaces: [(&str, PrefixProof, bool); 4] = [
        ("another length", Hashed::of(&msgs[..5]).proof(), false),
        ("an append's", good.clone(), false),
        ("its boundaries cut short", PrefixProof { prefixes: whole.prefixes.as_ref().map(|b| b[..6].into()), ..whole.clone() }, false),
        ("other messages' (a rewritten prefix)", Hashed::of(&other).proof(), true),
    ];
    for (what, proof, proven) in replaces {
        let mut w = Window::new(1);
        w.first_fold(L, &msgs, std::iter::empty(), OUTPUT_BYTES, Some(&whole));
        assert_eq!(w.replace(L, &msgs, Some(&proof)), Proof::Rebased, "{what}");
        assert_eq!(w.index(L).unwrap().digest().is_some(), proven, "{what}");
        assert_eq!(w.replace(L, &msgs, None), Proof::Rebased, "{what}: none");
        assert!(unproven(&w), "{what}: none");
    }
    // A first fold with an append's proof, or another length's: unproven.
    for proof in [good, Hashed::of(head).proof()] {
        let mut w = Window::new(1);
        w.first_fold(L, &msgs, std::iter::empty(), OUTPUT_BYTES, Some(&proof));
        assert!(unproven(&w));
        assert_eq!(w.replace(L, &msgs, Some(&whole)), Proof::Rebased);
    }
}

/// The daemon life its Live fences belong to: as set, the same again
/// changing nothing; none heard yet, 0.
#[test]
fn the_window_says_its_daemon_life() {
    let mut w = Window::new(3);
    assert_eq!(w.life(), 3);
    w.set_life(7);
    assert_eq!(w.life(), 7);
    w.set_life(7);
    assert_eq!(w.life(), 7);
    assert_eq!(Window::default().life(), 0);
}

/// A first fold reads `tool_results` from the end (R203-04): the same
/// results, in reverse, whatever else the messages hold.
#[test]
fn tool_results_read_from_either_end() {
    let msgs = vec![
        json!({"role": "user", "content": [
            {"type": "tool_result", "tool_use_id": "a", "content": "x"},
            {"type": "text", "text": "t"},
            {"type": "tool_result", "tool_use_id": "b", "content": "y"}]}),
        json!({"role": "assistant", "content": [{"type": "tool_result", "tool_use_id": "no", "content": "z"}]}),
        json!({"role": "user", "content": "plain"}),
        json!({"role": "user", "content": [{"type": "tool_result", "tool_use_id": "c", "content": "w"}]}),
    ];
    let forward: Vec<(Pos, &str)> = tool_results(&msgs).collect();
    let mut back: Vec<(Pos, &str)> = tool_results(&msgs).rev().collect();
    back.reverse();
    assert_eq!(back, forward);
    assert_eq!(forward, [(Pos { msg: 0, block: 0 }, "a"), (Pos { msg: 0, block: 2 }, "b"), (Pos { msg: 3, block: 0 }, "c")]);
}

/// [`Window::proven`] (P3b-1b, Shady R211-02), each conjunct on its own:
/// a whole proof (its boundaries there) of exactly this history's length,
/// onto a proven index whose folded prefix it proves. A query: it changes
/// no index, and hashes nothing.
#[test]
fn proven_takes_a_whole_proof_of_this_length_onto_a_proven_index_of_its_prefix() {
    let msgs: Vec<Value> = (0..6).map(|i| result(&call(i), &big(i))).collect();
    let mut grown = msgs.clone();
    grown.push(result(&call(6), &big(6)));
    let other: Vec<Value> = (0..7).map(|i| result(&call(i + 100), &big(i))).collect();
    let (whole, extended, elsewhere) = (Hashed::of(&msgs).proof(), Hashed::of(&grown).proof(), Hashed::of(&other).proof());
    let mut w = Window::new(1);
    w.first_fold(L, &msgs, std::iter::empty(), OUTPUT_BYTES, Some(&whole));
    let kept = state(&w);
    let onto = PrefixProof { onto: messages_hash(&msgs[..1]), ..extended.clone() };
    let before = crate::history::hashed_here();
    // Unchanged, and extended: the folded prefix.
    assert_eq!(w.proven(L, 6, Some(&whole)), Some(6));
    assert_eq!(w.proven(L, 7, Some(&extended)), Some(6));
    // Whole and of this prefix, but of another length than the history's.
    assert_eq!(w.proven(L, 8, Some(&extended)), None, "a longer history");
    assert_eq!(w.proven(L, 6, Some(&extended)), None, "a shorter history");
    // Of this length, but not whole: no boundaries, or fed onto another.
    assert_eq!(w.proven(L, 7, Some(&PrefixProof { prefixes: None, ..extended.clone() })), None, "no boundaries");
    assert_eq!(w.proven(L, 7, Some(&onto)), None, "onto another");
    // Whole, of this length, onto a proven index: another prefix.
    assert_eq!(w.proven(L, 7, Some(&elsewhere)), None, "another prefix");
    // None, and no index.
    assert_eq!(w.proven(L, 6, None), None);
    assert_eq!(w.proven(L + 1, 6, Some(&whole)), None);
    assert_eq!(state(&w), kept, "a query changes nothing");
    assert_eq!(crate::history::hashed_here(), before, "nor hashes");
    // An unproven index, whose (empty) prefix any whole proof matches.
    let mut u = Window::new(1);
    u.first_fold(L, &[], std::iter::empty(), OUTPUT_BYTES, None);
    assert_eq!(u.index(L).map(|ix| (ix.folded(), ix.digest())), Some((0, None)), "unproven, empty");
    assert_eq!(u.proven(L, 6, Some(&whole)), None, "unproven");
    // Unproven, having folded these: still nothing.
    let mut v = Window::new(1);
    v.first_fold(L, &msgs, std::iter::empty(), OUTPUT_BYTES, None);
    assert_eq!(v.proven(L, 7, Some(&extended)), None);
    // `replace` asks the same: each case rebases, never extends; the valid
    // one extends.
    let fresh = || {
        let mut w = Window::new(1);
        w.first_fold(L, &msgs, std::iter::empty(), OUTPUT_BYTES, Some(&whole));
        w
    };
    assert_eq!(fresh().replace(L, &grown, Some(&whole)), Proof::Rebased, "another length");
    assert_eq!(fresh().replace(L, &other, Some(&elsewhere)), Proof::Rebased, "another prefix");
    assert_eq!(fresh().replace(L, &grown, Some(&PrefixProof { prefixes: None, ..extended.clone() })), Proof::Rebased, "no boundaries");
    assert_eq!(u.replace(L, &msgs, Some(&whole)), Proof::Rebased, "unproven");
    assert_eq!(fresh().replace(L, &grown, Some(&extended)), Proof::Extension { from: 6 });
}
