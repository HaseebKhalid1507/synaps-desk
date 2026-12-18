//! Receipts: what a lineage has seen and decided of each call's result,
//! so each is consumed once (`retained-output.md` §4–§5). A receipt is one
//! 64-byte record per call; past the caps the oldest positioned one with
//! no entry is retired, fail-closed, behind one of two fences:
//!
//! - **the history frontier**, a `tool_result` position: a History form
//!   with no receipt before it is never admitted automatically;
//! - **the Live fence**, an envelope `seq`: a Live form with no receipt at
//!   or below it is never admitted automatically. Live forms have no
//!   history position until their round is checkpointed, so the frontier
//!   can't fence their replay (Shady r2, RDO-02 A).
//!
//! A receipt without a position is never retired. When none can be made,
//! the form is **declined** and fenced; what has no receipt is never
//! admitted. A replace proves the prefix it folded unchanged by its digest
//! (the history mirror's own FNV-1a), or rebases and admits nothing.

use std::collections::BTreeMap;
use std::hash::{Hash, Hasher};

use serde_json::Value;

use super::{ATTACH_ELIGIBLE, ENTRY_COST, RECEIPTS_MAX, RECEIPTS_WINDOW_MAX};
use crate::history::{FNV_OFFSET, feed};

/// A lineage, as the caller names it (the desk: its index's generation).
pub type LineageId = u64;

/// The smallest capacity a lineage's receipts keep once they have one.
pub const INDEX_FLOOR: usize = 16;
/// [`INDEX_FLOOR`] receipts' bytes: the per-index part of the bound.
pub const INDEX_FLOOR_BYTES: usize = INDEX_FLOOR * std::mem::size_of::<Receipt>();

/// The lane a result came by.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Form {
    Live,
    History,
    /// A small final, copied from its row on a click (T9).
    Row,
}

impl Form {
    fn ix(self) -> usize {
        self as usize
    }
}

/// Where a form was seen.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum At {
    /// A live `ToolResult`, with its envelope's `seq` (`None`: not usable).
    Live { seq: Option<u64> },
    /// A history `tool_result`, at its position.
    History(Pos),
    /// A click on a row (explicit: no fence applies).
    Row,
}

impl At {
    fn form(self) -> Form {
        match self {
            At::Live { .. } => Form::Live,
            At::History(_) => Form::History,
            At::Row => Form::Row,
        }
    }
}

/// A `tool_result` block's place in a lineage's history: its message's
/// index, its block's index.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Pos {
    pub msg: u32,
    pub block: u16,
}

impl Pos {
    /// The position after this one.
    fn next(self) -> Pos {
        match self.block.checked_add(1) {
            Some(block) => Pos { msg: self.msg, block },
            None => Pos { msg: self.msg.saturating_add(1), block: 0 },
        }
    }

    /// The position of `messages`'s end.
    pub fn end(messages: &[Value]) -> Pos {
        Pos { msg: u32::try_from(messages.len()).unwrap_or(NONE_MSG), block: 0 }
    }
}

/// A form's state in its receipt.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[repr(u8)]
pub enum State {
    Unseen = 0,
    /// Seen, nothing to retain: short enough for its row, or not eligible.
    Short,
    /// Seen, not attempted: an eligible Live came first (T3).
    Blocked,
    /// First seen in a rebasing replace (T11).
    Rebased,
    /// Offered to the ledger, its answer not yet settled.
    Attempting,
    Admitted,
    Refused,
    Evicted,
}

impl State {
    fn from_u8(n: u8) -> State {
        match n {
            1 => State::Short,
            2 => State::Blocked,
            3 => State::Rebased,
            4 => State::Attempting,
            5 => State::Admitted,
            6 => State::Refused,
            7 => State::Evicted,
            _ => State::Unseen,
        }
    }

    /// An eligible form that went to the ledger, whatever it answered.
    fn tried(self) -> bool {
        matches!(self, State::Attempting | State::Admitted | State::Refused | State::Evicted)
    }
}

/// Why a form isn't attempted.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Why {
    /// Seen before with the same fingerprint (T1, T5).
    Duplicate,
    /// Seen before with another fingerprint (T2): the first stays.
    Conflict,
    /// No receipt, and before the history frontier.
    BehindFrontier,
    /// No receipt, and at or below the Live fence.
    BehindFence,
    /// No receipt could be made (T10): fenced.
    Declined,
    /// A Live form with no usable `seq`: not captured automatically.
    NoSeq,
    /// Short enough for its row, or not eligible.
    NotEligible,
    /// History after an eligible Live (T3).
    Blocked,
    /// A row's copy when the call already has a retained form.
    Kept,
}

/// What to do with a form.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Decision {
    /// Offer it to the ledger, then [`Window::settle`].
    Attempt,
    Skip(Why),
}

/// What a replace proved.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Proof {
    /// Its first `from` messages are the ones folded: fold the rest as an
    /// append (and [`Window::append`] them).
    Extension { from: usize },
    /// Not proven: positions reassigned, the frontier at its end, nothing
    /// in it admitted.
    Rebased,
}

const NONE_MSG: u32 = u32::MAX;
const CHOSEN_MASK: u8 = 0b11;
const CONFLICT: u8 = 1 << 2;
const ENTRY: u8 = 1 << 3;
/// The fingerprint a form gets when it's first seen in a rebase.
const REBASED_FP: u64 = 1;

/// One call's receipt: 64 bytes, its layout fixed (`retained-output.md` §4).
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Receipt {
    /// A 128-bit hash of the call's `tool_use_id`.
    call: [u64; 2],
    /// A fingerprint per form ([`fingerprint`]), 0 for unseen.
    seen: [u64; 3],
    /// Live's envelope `seq` + 1; 0: none.
    seq: u64,
    /// History position: its message (`NONE_MSG`: none) and block.
    msg: u32,
    block: u16,
    /// A [`State`] per form.
    state: [u8; 3],
    /// The chosen form + 1 (0: none), [`CONFLICT`], [`ENTRY`].
    flags: u8,
}

const _: () = assert!(std::mem::size_of::<Receipt>() == 64);

impl Receipt {
    fn new(call: [u64; 2]) -> Self {
        Receipt { call, seen: [0; 3], seq: 0, msg: NONE_MSG, block: 0, state: [0; 3], flags: 0 }
    }

    fn pos(&self) -> Option<Pos> {
        (self.msg != NONE_MSG).then_some(Pos { msg: self.msg, block: self.block })
    }

    fn set_pos(&mut self, p: Pos) {
        (self.msg, self.block) = (p.msg, p.block);
    }

    pub fn state(&self, form: Form) -> State {
        State::from_u8(self.state[form.ix()])
    }

    fn set_state(&mut self, form: Form, s: State) {
        self.state[form.ix()] = s as u8;
    }

    /// The form its entry shows, if it has one.
    pub fn chosen(&self) -> Option<Form> {
        match self.flags & CHOSEN_MASK {
            1 => Some(Form::Live),
            2 => Some(Form::History),
            3 => Some(Form::Row),
            _ => None,
        }
    }

    fn set_chosen(&mut self, form: Option<Form>) {
        let bits = form.map_or(0, |f| f.ix() as u8 + 1);
        self.flags = (self.flags & !CHOSEN_MASK) | bits;
    }

    /// The daemon sent two different results for one of its forms (T2).
    pub fn conflict(&self) -> bool {
        self.flags & CONFLICT != 0
    }

    fn has_entry(&self) -> bool {
        self.flags & ENTRY != 0
    }

    /// Whether a cap may retire it: it has a position, no entry, and no
    /// answer pending.
    fn retirable(&self) -> bool {
        self.pos().is_some() && !self.has_entry() && !self.state.contains(&(State::Attempting as u8))
    }
}

/// A 128-bit hash of a `tool_use_id`: two SipHash-1-3 runs apart.
fn call_key(call: &str) -> [u64; 2] {
    let half = |salt: u8| {
        let mut h = std::hash::DefaultHasher::new();
        salt.hash(&mut h);
        call.hash(&mut h);
        h.finish()
    };
    [half(0), half(1)]
}

/// A form's fingerprint: its length and its first and last 4 KiB, never 0.
/// Bounded work per call per fold; a collision reads as a duplicate.
pub fn fingerprint(text: &str) -> u64 {
    const EDGE: usize = 4 << 10;
    let b = text.as_bytes();
    let mut h = std::hash::DefaultHasher::new();
    b.len().hash(&mut h);
    b[..b.len().min(EDGE)].hash(&mut h);
    b[b.len().saturating_sub(EDGE)..].hash(&mut h);
    h.finish().max(2)
}

/// Every `tool_result` in `messages`, with its position and its id. A
/// position past `u32`/`u16` isn't one.
pub fn tool_results(messages: &[Value]) -> impl Iterator<Item = (Pos, &str)> {
    messages.iter().enumerate().filter(|(_, m)| m["role"] == "user").flat_map(|(mi, m)| {
        m["content"].as_array().into_iter().flatten().enumerate().filter_map(move |(bi, b)| {
            if b["type"] != "tool_result" {
                return None;
            }
            let pos = Pos { msg: u32::try_from(mi).ok().filter(|&n| n != NONE_MSG)?, block: u16::try_from(bi).ok()? };
            Some((pos, b["tool_use_id"].as_str()?))
        })
    })
}

/// One lineage's receipts, its fences and its prefix proof.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Index {
    /// Sorted by `call`.
    receipts: Vec<Receipt>,
    frontier: Pos,
    fence: Option<u64>,
    folded: usize,
    digest: u64,
    retirable: usize,
}

impl Default for Index {
    fn default() -> Self {
        Index { receipts: Vec::new(), frontier: Pos::default(), fence: None, folded: 0, digest: FNV_OFFSET, retirable: 0 }
    }
}

impl Index {
    pub fn len(&self) -> usize {
        self.receipts.len()
    }

    pub fn is_empty(&self) -> bool {
        self.receipts.is_empty()
    }

    pub fn frontier(&self) -> Pos {
        self.frontier
    }

    pub fn fence(&self) -> Option<u64> {
        self.fence
    }

    /// Receipts a cap may retire.
    pub fn retirable(&self) -> usize {
        self.retirable
    }

    /// The bytes its receipts' container holds.
    pub fn bytes(&self) -> usize {
        self.receipts.capacity() * std::mem::size_of::<Receipt>()
    }

    /// `call`'s receipt.
    pub fn receipt(&self, call: &str) -> Option<&Receipt> {
        self.find(call_key(call)).map(|i| &self.receipts[i])
    }

    fn find(&self, key: [u64; 2]) -> Option<usize> {
        self.receipts.binary_search_by(|r| r.call.cmp(&key)).ok()
    }

    /// Change receipt `i`, keeping the retirable count.
    fn update(&mut self, i: usize, f: impl FnOnce(&mut Receipt)) {
        let before = self.receipts[i].retirable();
        f(&mut self.receipts[i]);
        let after = self.receipts[i].retirable();
        self.retirable = self.retirable + usize::from(after) - usize::from(before);
    }

    fn insert(&mut self, r: Receipt) -> usize {
        let at = self.receipts.binary_search_by(|x| x.call.cmp(&r.call)).unwrap_err();
        if self.receipts.len() == self.receipts.capacity() {
            let cap = self.receipts.capacity();
            let want = (cap * 2).clamp(INDEX_FLOOR, RECEIPTS_MAX);
            self.receipts.reserve_exact(want - cap);
        }
        self.receipts.insert(at, r);
        self.retirable += usize::from(r.retirable());
        at
    }

    fn fence_at(&mut self, seq: u64) {
        self.fence = Some(self.fence.map_or(seq, |f| f.max(seq)));
    }

    /// Retire the retirable receipt with the smallest position, moving the
    /// fences past it. `false`: none is retirable.
    fn retire_one(&mut self) -> bool {
        let Some(i) = (0..self.receipts.len()).filter(|&i| self.receipts[i].retirable()).min_by_key(|&i| self.receipts[i].pos()) else {
            return false;
        };
        let r = self.receipts.remove(i);
        self.retirable -= 1;
        if let Some(p) = r.pos() {
            self.frontier = self.frontier.max(p.next());
        }
        if r.seq != 0 {
            self.fence_at(r.seq - 1);
        }
        self.shrink();
        true
    }

    /// Keep the capacity at most twice the count, or the floor.
    fn shrink(&mut self) {
        let len = self.receipts.len();
        if self.receipts.capacity() > (2 * len).max(INDEX_FLOOR) {
            self.receipts.shrink_to(len.next_power_of_two().max(INDEX_FLOOR));
        }
    }

    /// A form seen again, or first seen, on `call`'s receipt `i`.
    fn again(&mut self, i: usize, at: At, fp: u64, eligible: bool) -> Decision {
        let form = at.form();
        let r = self.receipts[i];
        // A position or a `seq` the receipt didn't have: its first arrival.
        match at {
            At::History(p) if r.pos().is_none() => self.update(i, |r| r.set_pos(p)),
            At::Live { seq: Some(s) } if r.seq == 0 => self.update(i, |r| r.seq = s.saturating_add(1)),
            _ => {}
        }
        let seen = r.seen[form.ix()];
        if seen != 0 && !(form == Form::Row && r.state(Form::Row) == State::Refused) {
            if seen == fp {
                return Decision::Skip(Why::Duplicate);
            }
            self.update(i, |r| r.flags |= CONFLICT);
            return Decision::Skip(Why::Conflict);
        }
        let (state, decision) = if !eligible {
            (State::Short, Decision::Skip(Why::NotEligible))
        } else {
            match form {
                // An eligible Live always gets its own first attempt (T4).
                Form::Live => (State::Attempting, Decision::Attempt),
                Form::History if r.state(Form::Live).tried() => (State::Blocked, Decision::Skip(Why::Blocked)),
                Form::History => (State::Attempting, Decision::Attempt),
                Form::Row if r.chosen().is_some_and(|c| c != Form::Row) => (State::Short, Decision::Skip(Why::Kept)),
                Form::Row => (State::Attempting, Decision::Attempt),
            }
        };
        self.update(i, |r| {
            r.seen[form.ix()] = fp;
            r.set_state(form, state);
        });
        decision
    }
}

/// A window's receipts: every lineage's index, under one count.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Window {
    indexes: BTreeMap<LineageId, Index>,
    total: usize,
    /// The daemon life the Live fences belong to.
    life: u64,
}

impl Window {
    pub fn new(life: u64) -> Self {
        Window { indexes: BTreeMap::new(), total: 0, life }
    }

    pub fn index(&self, lineage: LineageId) -> Option<&Index> {
        self.indexes.get(&lineage)
    }

    /// Receipts held, all lineages.
    pub fn total(&self) -> usize {
        self.total
    }

    /// The bytes every index's receipts hold, containers included.
    pub fn bytes(&self) -> usize {
        self.indexes.values().map(Index::bytes).sum()
    }

    /// The daemon life events now come from. Another one clears every Live
    /// fence: its actors' `seq` starts over and its rings are empty.
    pub fn set_life(&mut self, life: u64) {
        if life != self.life {
            self.life = life;
            for ix in self.indexes.values_mut() {
                ix.fence = None;
            }
        }
    }

    /// `lineage`'s index closed: its receipts go with it.
    pub fn close(&mut self, lineage: LineageId) {
        if let Some(ix) = self.indexes.remove(&lineage) {
            self.total -= ix.len();
        }
    }

    /// A form of `call` seen in `lineage` (`fp` its [`fingerprint`];
    /// `eligible`: longer than its row keeps, text, not a read snapshot).
    pub fn observe(&mut self, lineage: LineageId, call: &str, at: At, fp: u64, eligible: bool) -> Decision {
        let key = call_key(call);
        let fp = fp.max(2);
        let ix = self.indexes.entry(lineage).or_default();
        if let Some(i) = ix.find(key) {
            return ix.again(i, at, fp, eligible);
        }
        match at {
            At::History(p) if p < ix.frontier => return Decision::Skip(Why::BehindFrontier),
            At::Live { seq: None } => return Decision::Skip(Why::NoSeq),
            At::Live { seq: Some(s) } if ix.fence.is_some_and(|f| s <= f) => return Decision::Skip(Why::BehindFence),
            _ => {}
        }
        if !eligible {
            return Decision::Skip(Why::NotEligible);
        }
        if !self.make_room(lineage) {
            let ix = self.indexes.get_mut(&lineage).expect("made");
            match at {
                At::History(p) => ix.frontier = ix.frontier.max(p.next()),
                At::Live { seq: Some(s) } => ix.fence_at(s),
                _ => {}
            }
            return Decision::Skip(Why::Declined);
        }
        let ix = self.indexes.get_mut(&lineage).expect("made");
        let i = ix.insert(Receipt::new(key));
        self.total += 1;
        ix.again(i, at, fp, eligible)
    }

    /// Room for one more receipt in `lineage`: retire within it at its cap,
    /// then, at the window's, from the lineage with the most retirable.
    fn make_room(&mut self, lineage: LineageId) -> bool {
        let ix = self.indexes.get_mut(&lineage).expect("made");
        if ix.len() >= RECEIPTS_MAX {
            if !ix.retire_one() {
                return false;
            }
            self.total -= 1;
        }
        if self.total >= RECEIPTS_WINDOW_MAX {
            let victim = self
                .indexes
                .iter()
                .filter(|(_, ix)| ix.retirable > 0)
                .max_by_key(|(id, ix)| (ix.retirable, std::cmp::Reverse(**id)))
                .map(|(id, _)| *id);
            let Some(v) = victim else { return false };
            self.indexes.get_mut(&v).expect("present").retire_one();
            self.total -= 1;
        }
        true
    }

    /// The ledger's answer for an [`Decision::Attempt`]. Admitted: `form`
    /// is chosen, and the form it replaces (T4, T9) is returned for the
    /// caller to let go.
    pub fn settle(&mut self, lineage: LineageId, call: &str, form: Form, admitted: bool) -> Option<Form> {
        let ix = self.indexes.get_mut(&lineage)?;
        let i = ix.find(call_key(call))?;
        let before = ix.receipts[i].chosen();
        ix.update(i, |r| {
            r.set_state(form, if admitted { State::Admitted } else { State::Refused });
            if admitted {
                r.set_chosen(Some(form));
                r.flags |= ENTRY;
            }
        });
        before.filter(|&b| admitted && b != form)
    }

    /// `call`'s entry was evicted (or let go): never retried (T5).
    pub fn evicted(&mut self, lineage: LineageId, call: &str) {
        let Some(ix) = self.indexes.get_mut(&lineage) else { return };
        let Some(i) = ix.find(call_key(call)) else { return };
        ix.update(i, |r| {
            if let Some(c) = r.chosen() {
                r.set_state(c, State::Evicted);
            }
            r.set_chosen(None);
            r.flags &= !ENTRY;
        });
    }

    /// Messages appended to what `lineage` folded: the proof follows them.
    pub fn append(&mut self, lineage: LineageId, messages: &[Value]) {
        let ix = self.indexes.entry(lineage).or_default();
        ix.digest = feed(ix.digest, messages);
        ix.folded += messages.len();
    }

    /// A replace of `lineage`'s history: an extension when its first
    /// `folded` messages hash as the ones folded, else a rebase.
    pub fn replace(&mut self, lineage: LineageId, messages: &[Value]) -> Proof {
        let ix = self.indexes.entry(lineage).or_default();
        if messages.len() >= ix.folded && feed(FNV_OFFSET, &messages[..ix.folded]) == ix.digest {
            return Proof::Extension { from: ix.folded };
        }
        let mut found = vec![false; ix.len()];
        for (p, id) in tool_results(messages) {
            if let Some(i) = ix.find(call_key(id)) {
                found[i] = true;
                ix.update(i, |r| {
                    r.set_pos(p);
                    if r.state(Form::History) == State::Unseen {
                        r.seen[Form::History.ix()] = REBASED_FP;
                        r.set_state(Form::History, State::Rebased);
                    }
                });
            }
        }
        // A positioned receipt whose call is gone goes first; one that never
        // had a position keeps none (its call is still in flight).
        for (i, kept) in found.into_iter().enumerate() {
            if !kept && ix.receipts[i].pos().is_some() {
                ix.update(i, |r| r.set_pos(Pos::default()));
            }
        }
        ix.frontier = Pos::end(messages);
        ix.digest = feed(FNV_OFFSET, messages);
        ix.folded = messages.len();
        Proof::Rebased
    }

    /// A first fold of `lineage` (a first attach, a new lineage, a reopened
    /// session): of the eligible results `newest_first` (position, kept
    /// bytes), the newest [`ATTACH_ELIGIBLE`] at most whose costs fit
    /// `room`. The frontier starts at the oldest one kept; fold forward
    /// from it. Returns the frontier.
    pub fn first_fold(
        &mut self,
        lineage: LineageId,
        messages: &[Value],
        newest_first: impl IntoIterator<Item = (Pos, usize)>,
        room: usize,
    ) -> Pos {
        let mut frontier = Pos::end(messages);
        let mut left = room;
        for (p, kept) in newest_first.into_iter().take(ATTACH_ELIGIBLE) {
            let Some(rest) = left.checked_sub(kept.saturating_add(ENTRY_COST)) else { break };
            left = rest;
            frontier = p;
        }
        let ix = self.indexes.entry(lineage).or_default();
        ix.frontier = ix.frontier.max(frontier);
        ix.digest = feed(FNV_OFFSET, messages);
        ix.folded = messages.len();
        ix.frontier
    }
}

#[cfg(test)]
#[path = "receipts_tests.rs"]
mod tests;
