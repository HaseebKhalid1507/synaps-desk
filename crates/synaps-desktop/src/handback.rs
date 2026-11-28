//! Handing back (synaps-cards `docs/blocks.md` v1.3 §3.2, §3.3, §3.6,
//! §3.7, §5.2; §8.2's D8 row, its second half: D8b): a held draft's edit,
//! or a restore, sent as a user message, and what became of it.
//!
//! - **Sending** takes the card path exactly (§3.7): a `Steer` while the
//!   session is busy, a `Submit` when idle, on the block's own attachment
//!   (`client.on(seq)`), behind the card's gate ([`Model::card_gate`]: the
//!   input gate, no compaction, no gap). The notices that ride typed text
//!   ride it too (§3.5): line 1, line 2, then the desires' lines, built at
//!   the moment it goes ([`crate::desires::Desires::ride`]); one whose
//!   marks aren't written yet goes once they are.
//! - **Delivery** is B4's block memo (`cards_spec::memo::block`), one per
//!   session beside its card memo ([`crate::deliver::Memos`]), fed the
//!   same events, views and clock. Its entry is the edit's body (lines 1
//!   and 2), its binding (id, tag, base) as sent. A `Refused` names no
//!   text: it is the memo's whose oldest sending entry is older
//!   (`oldest_sending`, §3.7 "Two memos, one session").
//! - **What a view shows the memo** ([`DeskEdits`]): the session's genuine
//!   user rows whose body is an edit of the incarnation, in order (the
//!   rows the transcript draws, as the card memo reads the fold the rows
//!   draw), and whether the incarnation is live on the board (bound).
//!   Nothing is copied: each read walks the rows again.
//! - **Application** is the board's (§3.7): each hand-back's outcome, per
//!   key, drawn on its row ([`outcome_words`]). "In the chat" never means
//!   "applied".
//! - **A send is a transaction** ([`Staged`]): the memo's transition runs
//!   on a copy of the session's memo; it is committed once the connection
//!   took the message, and dropped if it didn't, so a message that never
//!   left moves nothing (no entry sending that isn't on the wire, none
//!   retired or evicted by one that never went). Each send's clock is
//!   strictly after the last ([`HandBacks::clock`]): the memo's order is
//!   the wire's.
//! - **A refusal is its own input's** ([`HandBacks::refused`]): the
//!   window's wire order (`Live`'s inputs in flight) names the refused
//!   input, a hand-back's by its text, and only that entry hears it. The
//!   memo refuses its oldest sending entry; when that isn't the refused
//!   one (an entry that timed out to checking), nothing is refused here
//!   and the clock and views settle it, never another message.
//! - **A follow** ([`HandBacks::follow`]): a session that follows to a new
//!   id (the same conversation) takes its memo along, beside any the new
//!   id keeps. B4's memos don't merge, so a session may keep more than
//!   one: each hears the session's events and views. Nothing is left under
//!   the old id for a draft to be settled against.
//! - **One memo** (§3.7: the rules are a session's): however many memos
//!   a session keeps, they act as one. Each entry has an id
//!   ([`EntryId`]), the desk's, kept through a follow; the block's lines,
//!   the dock, Retry, Resend and Discard name it, never its text, which two
//!   memos may each keep. A hand-back goes into the memo that keeps its
//!   incarnation's entries; one flight an incarnation holds across them
//!   all; its covering retires, and the same edit replaces, in every one
//!   (B4's own rule, run on each); and the cap is the session's: fewer
//!   than 32 entries that must stay (recoverable, not replaced or covered
//!   by it) for a hand-back to go, the oldest settled ones going past 32
//!   entries in all (retired first, then in the chat), never a
//!   recoverable one. A follow that brings more than 32 recoverable keeps
//!   them all, and takes no hand-back until fewer must stay; what of them
//!   settles goes as it does (an event, a view), down to 32.
//!   A refusal is the entry's whose memo's oldest sending it is (of two,
//!   the older).
//! - **A sent draft is its entry's** ([`HandBacks::pin`]): the draft a
//!   hand-back went from names its entry by id, and draws, settles and
//!   says its delivery by that entry alone, never another of its text
//!   (a twin a follow brought may be retired, or anywhere else). While it
//!   draws (until the board holds it), its entry never goes, by any
//!   path: the desk names the entries its sent drafts own, and they stay
//!   until those drafts go. Not for the session's cap (the trim passes
//!   them); not for B4's own cap in a memo, which a hand-back meets in the
//!   memo it goes into and in B4's reading of it in each other
//!   ([`Part::room`]: the oldest settled entry that isn't pinned goes
//!   first instead, B4's order, and with none the hand-back waits,
//!   [`DRAWN_FULL`]); not as the same edit again, which waits too
//!   ([`DRAWN_SAME`]). Admission asks the same, so the button says it.
//!   A Discard is the user's, no eviction: nothing offers one on an entry
//!   in the chat, and one in flight offers it only in the dock, once its
//!   block ended, which ends its draft too.
//! - **Bounded** (§1.8): a session keeps 32 entries (more only while
//!   more than 32 are recoverable, through a follow, or while a sent
//!   draft owns one, never past
//!   [`SESSIONS_MAX`] memos of 32), each at most [`ENTRY_MAX_BYTES`]; the
//!   desk keeps [`SESSIONS_MAX`] memos in all (a follow moves them, never
//!   adds one), a memo going once it is empty, and a session's taken-in
//!   list with its last ([`HandBacks::drop_session`]: one owner for both
//!   maps). A hand-back on another session past that is refused
//!   ([`SESSIONS_FULL`]) while every memo kept has an entry that can't go
//!   (one not in the chat or retired); else a memo with none goes.

use std::collections::HashMap;
use std::time::{Duration, Instant};

use cards_spec::block::message::{self, Edit, Summary, Trailer};
use cards_spec::block::{Ref, Tag};
use cards_spec::board::{Code, EditResult, Key, keys};
use cards_spec::memo::block::{self as bm, ENTRY_MAX_BYTES, Memo, Refusal};
use cards_spec::memo::{Event as Heard, Resend, State};
use synaps_client::Transcript;
use synaps_client::blocks::Drawn;
use synaps_client::transcript::ItemKind;

/// Sessions whose hand-backs the desk keeps (§1.8).
pub(crate) const SESSIONS_MAX: usize = 16;

/// A hand-back on a 17th session while the 16 kept each have one out.
pub(crate) const SESSIONS_FULL: &str = "hand-backs out in 16 sessions · resend or discard one";

/// A hand-back that went into a compaction's successor (§5.2): its row.
pub(crate) const COMPACTED_AWAY: &str = "delivered · its block was compacted away";

/// An edit of this incarnation is out (§3.7): the block takes no new hold.
pub(crate) const SENDING: &str = "Sending…";

/// A hand-back that needs B4 to evict for room in a memo whose settled
/// entries the sent drafts own, all of them, waits until the board holds
/// one ([`Part::room`]).
pub(crate) const DRAWN_FULL: &str = "32 edits kept · waiting for the board to read what's in the chat";

/// The same edit as one a sent draft owns waits until the board holds it
/// ([`Part::room`]).
pub(crate) const DRAWN_SAME: &str = "this edit is in the chat · waiting for the board to read it";

/// Whether `body`'s line 1 starts as an edit of `id`'s does (§3.3),
/// read without allocating (cards-spec's own check is private).
fn names(body: &str, id: &Ref) -> bool {
    let Some(rest) = body.strip_prefix("[block ") else { return false };
    let rest = match id {
        Ref::Block(b) => rest.strip_prefix(b.as_str()),
        Ref::Card(c) => rest.strip_prefix("card:").and_then(|r| r.strip_prefix(c.as_str())),
    };
    rest.is_some_and(|r| r.starts_with(" edited r"))
}

/// Whether user text `text` is an edit message (§3.3): its body, all of
/// it the grammar. A row draws it as a hand-back.
pub(crate) fn is_edit(text: &str) -> bool {
    let body = message::split(text).0;
    body.starts_with("[block ") && message::parse(body).is_some()
}

/// What the session holds, for the memo (§3.7): its rows' edits, then
/// each this desk's the engine took in that no row shows yet ([`Taken`]),
/// and the board they were drawn from.
pub(crate) struct DeskEdits<'a> {
    t: &'a Transcript,
    drawn: Option<&'a Drawn>,
    taken: &'a [Taken],
}

impl<'a> DeskEdits<'a> {
    pub(crate) fn of(t: &'a Transcript, drawn: Option<&'a Drawn>) -> Self {
        DeskEdits { t, drawn, taken: &[] }
    }

    fn with(mut self, taken: Option<&'a Vec<Taken>>) -> Self {
        self.taken = taken.map_or(&[], Vec::as_slice);
        self
    }
}

/// Whether one of `t`'s rows is user text whose body is `body`.
pub(crate) fn shows(t: &Transcript, body: &str) -> bool {
    t.items().iter().any(|i| i.kind == ItemKind::User && !i.is_note() && message::split(&i.text).0 == body)
}

/// Whether `body` is an edit of incarnation `of` of `id`.
fn edits(body: &str, id: &Ref, of: &Tag) -> bool {
    names(body, id) && message::parse(body).is_some_and(|e| e.id == *id && e.of == *of)
}

impl bm::Edits for DeskEdits<'_> {
    fn each(&self, id: &Ref, of: &Tag, each: &mut dyn FnMut(&str)) {
        for it in self.t.items().iter().filter(|i| i.kind == ItemKind::User && !i.is_note()) {
            let body = message::split(&it.text).0;
            if edits(body, id, of) {
                each(body);
            }
        }
        for k in self.taken.iter().filter(|k| edits(&k.body, id, of)) {
            each(&k.body);
        }
    }

    fn live(&self, id: &Ref, of: &Tag) -> bool {
        let Some(d) = self.drawn else { return false };
        match &d.board {
            Some(st) => st.block(id).is_some_and(|b| b.tag == *of),
            None => crate::lease::find_any(d, crate::blocks::row_id(id))
                .and_then(|(s, _)| s.bound.as_ref().map(|b| b.tag))
                .is_some_and(|t| t == *of),
        }
    }
}

/// An edit to send: its attachment, how, the message whole (body and
/// notices), and its body (what the memo and the echo match).
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct EditOut {
    pub(crate) seq: u64,
    pub(crate) busy: bool,
    pub(crate) text: String,
    pub(crate) body: String,
}

/// Line 1 of an edit, owned: what [`Summary`] borrows.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Line1 {
    pub(crate) title: Option<String>,
    pub(crate) back_to: Option<u32>,
    pub(crate) pieces: Vec<String>,
}

impl Line1 {
    pub(crate) fn summary(&self) -> Summary<'_> {
        Summary { title: self.title.as_deref(), back_to: self.back_to, pieces: self.pieces.iter().map(String::as_str).collect() }
    }
}

/// A refusal's words (the block's note).
pub(crate) fn refusal(r: &Refusal) -> String {
    match r {
        Refusal::Gone => "the block changed · nothing was sent".into(),
        Refusal::InFlight => SENDING.into(),
        Refusal::Full => bm::FULL.into(),
        Refusal::Edit(e) => e.to_string(),
    }
}

/// A hand-back of this desk's the engine took in (`SteeringDelivered`, or
/// a compaction's restored steer), until a history settles it, as the card
/// memo's (`crate::deliver`'s "Taken in"): the engine drains a steer into
/// its history with no row for it until that history lands, and the slot's
/// clearing comes first. Read on top of the rows, it is in the chat; the
/// first settled view after its turn ended that doesn't show it, it isn't.
#[derive(Debug)]
pub(crate) struct Taken {
    body: String,
    /// An `Idle` or an attach came since it was taken in.
    ended: bool,
}

/// A hand-back entry's identity (module docs, "One memo"): the desk's,
/// unique, given as its entry is made and kept while it is, a follow
/// included. Ids grow as entries are made: the lower, the older. A control
/// or an action names its entry by it, never by its text (two of a
/// session's memos may each keep the same text).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(crate) struct EntryId(pub(crate) u64);

/// One of a session's memos (module docs, "A follow"): B4's memo, and its
/// entries' ids, in its order.
#[derive(Clone, Debug, Default)]
struct Part {
    memo: Memo,
    ids: Vec<EntryId>,
}

impl Part {
    fn each(&self) -> impl Iterator<Item = (EntryId, &bm::Entry)> {
        self.ids.iter().copied().zip(self.memo.entries())
    }

    fn at(&self, id: EntryId) -> Option<usize> {
        self.ids.iter().position(|&i| i == id)
    }

    fn entry(&self, id: EntryId) -> Option<&bm::Entry> {
        self.memo.entries().get(self.at(id)?)
    }

    /// Its texts and ids, before B4 changes its list.
    fn keyed(&self) -> Vec<(String, EntryId)> {
        self.each().map(|(id, e)| (e.text.clone(), id)).collect()
    }

    /// Its ids again after B4 changed its list (`before`, [`Part::keyed`]):
    /// a kept entry keeps its own (a memo's texts are unique), and one
    /// made, `new`.
    fn rekey(&mut self, before: &[(String, EntryId)], new: Option<EntryId>) {
        let n = self.memo.entries().len();
        self.ids = (self.memo.entries().iter().enumerate())
            .map(|(i, e)| match new {
                // B4 pushes the one it makes last (the same edit again too).
                Some(id) if i + 1 == n => id,
                _ => before.iter().find(|(t, _)| *t == e.text).map(|k| k.1).expect("an entry B4 kept"),
            })
            .collect();
    }

    /// Room in it for B4's hand-back of `edit` that spares the entries
    /// the sent drafts own (`pins`; module docs, "A sent draft is its
    /// entry's"): the entry to evict first, if one must, or why there is
    /// none. B4 replaces the same edit, and past its cap evicts its oldest
    /// settled entry once it has retired what the edit covers. The same
    /// edit as a pinned entry waits for its draft ([`DRAWN_SAME`]). A
    /// pinned entry B4 would evict is spared: the oldest settled one that
    /// isn't, in B4's order (retired ones, then those in the chat), goes
    /// first instead, so B4 evicts nothing; with none, the memo has no room
    /// ([`DRAWN_FULL`]). B4's reading on a copy: admission asks it too.
    fn room(
        &self,
        edit: &Edit,
        summary: &Summary<'_>,
        edits: &DeskEdits<'_>,
        now: Instant,
        pins: &[EntryId],
    ) -> Result<Option<EntryId>, &'static str> {
        let Ok(body) = message::build(edit, summary) else { return Ok(None) };
        if self.each().any(|(id, e)| e.text == body && pins.contains(&id)) {
            return Err(DRAWN_SAME);
        }
        if self.memo.entries().iter().filter(|e| e.text != body).count() < bm::CAP {
            return Ok(None);
        }
        let mut m = self.memo.clone();
        if m.hand_back(edit, summary, &Trailer::default(), edits, now).is_err() {
            return Ok(None);
        }
        // A memo's texts are unique: B4's copy names each kept entry by it.
        let kept = |t: &str| m.entries().iter().any(|e| e.text == t);
        if !self.each().any(|(id, e)| e.text != body && !kept(&e.text) && pins.contains(&id)) {
            return Ok(None);
        }
        let id = |t: &str| self.each().find(|(_, e)| e.text == t).map(|(id, _)| id);
        let free = |f: fn(&bm::Entry) -> bool| {
            m.entries().iter().filter(|e| e.text != body && f(e)).filter_map(|e| id(&e.text)).find(|i| !pins.contains(i))
        };
        free(|e| e.retired.is_some()).or_else(|| free(|e| e.state == State::InChat)).map(Some).ok_or(DRAWN_FULL)
    }

    /// B4's hand-back of `edit` on it, sparing the entries the sent drafts
    /// own (`pins`, [`Part::room`]): the message. Its new entry is `id`.
    #[allow(clippy::too_many_arguments)]
    fn hand_back(
        &mut self,
        edit: &Edit,
        summary: &Summary<'_>,
        trailer: &Trailer,
        edits: &DeskEdits<'_>,
        now: Instant,
        id: EntryId,
        pins: &[EntryId],
    ) -> Result<String, String> {
        if let Some(first) = self.room(edit, summary, edits, now, pins)? {
            self.forget(first);
        }
        let before = self.keyed();
        let text = self.memo.hand_back(edit, summary, trailer, edits, now).map_err(|r| refusal(&r))?;
        self.rekey(&before, Some(id));
        Ok(text)
    }

    /// What this desk's accepted hand-back of `edit` makes of it as another
    /// of the session's memos (module docs, "One memo"): what it covers
    /// retired here, the same edit gone, no entry added. B4's own reading,
    /// its hand-back's entry forgotten again: nothing is sent. It spares
    /// the entries the sent drafts own (`pins`, [`Part::room`]), or the
    /// hand-back waits (why).
    fn covered(
        &mut self,
        edit: &Edit,
        summary: &Summary<'_>,
        edits: &DeskEdits<'_>,
        now: Instant,
        pins: &[EntryId],
    ) -> Result<(), &'static str> {
        if let Some(first) = self.room(edit, summary, edits, now, pins)? {
            self.forget(first);
        }
        let before = self.keyed();
        let Ok(text) = self.memo.hand_back(edit, summary, &Trailer::default(), edits, now) else { return Ok(()) };
        self.memo.forget(&text);
        self.rekey(&before, None);
        Ok(())
    }

    /// Entry `id` goes (Discard, or evicted).
    fn forget(&mut self, id: EntryId) -> bool {
        let Some(i) = self.at(id) else { return false };
        let text = self.memo.entries()[i].text.clone();
        let gone = self.memo.forget(&text).is_some();
        self.ids.remove(i);
        gone
    }
}

/// A session's memos past its cap (module docs, "One memo"): its oldest
/// settled entries go, whichever memo keeps them, retired ones first, then
/// those in the chat, until it keeps `cap`; never a recoverable one, nor
/// one a sent draft owns (`pins`). A memo left empty goes. Whether any
/// went.
fn trim(parts: &mut Vec<Part>, cap: usize, pins: &[EntryId]) -> bool {
    let mut any = false;
    while parts.iter().map(|p| p.ids.len()).sum::<usize>() > cap {
        let oldest = |f: &dyn Fn(&bm::Entry) -> bool| {
            parts
                .iter()
                .enumerate()
                .flat_map(|(k, p)| p.each().filter(|(id, e)| f(e) && !pins.contains(id)).map(move |(id, _)| (id, k)))
                .min()
        };
        let Some((id, k)) = oldest(&|e| e.retired.is_some()).or_else(|| oldest(&|e| e.state == State::InChat)) else { break };
        parts[k].forget(id);
        any = true;
    }
    parts.retain(|p| !p.ids.is_empty());
    any
}

/// The desk's block memos, by session (module docs).
#[derive(Debug, Default)]
pub(crate) struct HandBacks {
    /// By session, its memos: its own first, then each one a session that
    /// followed into it brought (module docs, "A follow"). At most
    /// [`SESSIONS_MAX`] memos in all.
    by: HashMap<String, Vec<Part>>,
    /// By session, its hand-backs taken in (≤ `bm::CAP` each).
    taken: HashMap<String, Vec<Taken>>,
    /// Bumped whenever an entry changes: blocks and rows drawn from one
    /// are measured again.
    changes: u64,
    /// The clock of the last send committed ([`HandBacks::clock`]).
    last_sent: Option<Instant>,
    /// The next entry's id.
    next: u64,
    /// The entries a sent draft owns while it draws ([`HandBacks::pin`]):
    /// never evicted. The desk's on-wire drafts' (≤ their cap), and any
    /// sent since it last named them.
    pins: Vec<EntryId>,
}

/// A send staged on a copy of its session's memos (module docs): the text
/// to hand the connection, and the memos as they are once that went.
#[derive(Debug)]
pub(crate) struct Staged {
    session: String,
    /// All of the session's memos (a new hand-back retires and evicts
    /// across them).
    parts: Vec<Part>,
    /// A new hand-back's entry.
    made: Option<EntryId>,
    text: String,
    at: Instant,
}

impl Staged {
    /// The message to send: the body, the notices riding it.
    pub(crate) fn text(&self) -> &str {
        &self.text
    }

    /// A new hand-back's entry.
    pub(crate) fn made(&self) -> Option<EntryId> {
        self.made
    }
}

/// What staging a Resend came to.
#[derive(Debug)]
pub(crate) enum Staging {
    /// Send this.
    Send(Staged),
    /// The view isn't settled: the entry checks (this memo, committed
    /// now), and nothing is sent.
    Checking(Staged),
    /// The gate doesn't hold: nothing is sent.
    No,
}

impl HandBacks {
    pub(crate) fn changes(&self) -> u64 {
        self.changes
    }

    fn memos(&self) -> impl Iterator<Item = &Memo> {
        self.by.values().flatten().map(|p| &p.memo)
    }

    fn of(&self, session: &str) -> &[Part] {
        self.by.get(session).map_or(&[], Vec::as_slice)
    }

    /// Whether any entry waits on the clock (an echo, a settled view).
    pub(crate) fn timed(&self) -> bool {
        self.memos().flat_map(Memo::entries).any(|e| matches!(e.state, State::Sending | State::Checking))
    }

    /// What they keep (bytes): each entry at its ceiling with its id, and
    /// the maps'.
    pub(crate) fn bytes(&self) -> usize {
        self.by.capacity() * std::mem::size_of::<(String, Vec<Part>)>()
            + self
                .by
                .iter()
                .map(|(s, v)| {
                    s.capacity()
                        + v.capacity() * std::mem::size_of::<Part>()
                        + v.iter()
                            .map(|p| p.memo.entries().len() * ENTRY_MAX_BYTES + p.ids.capacity() * std::mem::size_of::<EntryId>())
                            .sum::<usize>()
                })
                .sum::<usize>()
            + self.pins.capacity() * std::mem::size_of::<EntryId>()
            + self.taken.capacity() * std::mem::size_of::<(String, Vec<Taken>)>()
            + self
                .taken
                .iter()
                .map(|(s, v)| {
                    s.capacity() + v.capacity() * std::mem::size_of::<Taken>() + v.iter().map(|k| k.body.capacity()).sum::<usize>()
                })
                .sum::<usize>()
    }

    /// The memos kept, every session's.
    pub(crate) fn len(&self) -> usize {
        self.by.values().map(Vec::len).sum()
    }

    /// `f` on each of `session`'s memos; one left empty goes, and the
    /// session with its last ([`HandBacks::drop_session`]). `f` moves
    /// entries, never adds or drops one: the ids stand.
    fn each(&mut self, session: &str, mut f: impl FnMut(&mut Memo)) {
        let Some(v) = self.by.get_mut(session) else { return };
        for p in v.iter_mut() {
            let was = p.memo.entries().to_vec();
            f(&mut p.memo);
            debug_assert_eq!(p.memo.entries().len(), p.ids.len(), "an event adds or drops no entry");
            if p.memo.entries() != was.as_slice() {
                self.changes += 1;
            }
        }
        v.retain(|p| !p.ids.is_empty());
        if v.is_empty() {
            self.drop_session(session);
        }
    }

    /// `session`'s memos go, and what it had taken in with them: the one
    /// way a session leaves (module docs), so neither map outlives the
    /// other.
    fn drop_session(&mut self, session: &str) {
        self.by.remove(session);
        self.taken.remove(session);
    }

    /// `session` past its cap gives back what settled (module docs, "One
    /// memo"): as an event or a view settles its entries (the clock never
    /// does: it checks, and a check ends recoverable), not only at a
    /// follow or a send.
    fn squeeze(&mut self, session: &str) {
        let Some(v) = self.by.get_mut(session) else { return };
        if !trim(v, bm::CAP, &self.pins) {
            return;
        }
        self.changes += 1;
        if v.is_empty() {
            self.drop_session(session);
        }
    }

    /// Entry `id` went with a sent draft, which draws until the board
    /// holds it (module docs, "A sent draft is its entry's"): it stays
    /// until the desk no longer names it ([`HandBacks::pinned`]).
    pub(crate) fn pin(&mut self, id: EntryId) {
        if !self.pins.contains(&id) {
            self.pins.push(id);
        }
    }

    /// The entries the desk's sent drafts own now, all of them: any other
    /// is free to go, and each session past its cap gives back what
    /// settled.
    pub(crate) fn pinned(&mut self, ids: Vec<EntryId>) {
        if ids == self.pins {
            return;
        }
        let freed = self.pins.iter().any(|p| !ids.contains(p));
        self.pins = ids;
        if freed {
            let over: Vec<String> =
                self.by.iter().filter(|(_, v)| v.iter().map(|p| p.ids.len()).sum::<usize>() > bm::CAP).map(|(s, _)| s.clone()).collect();
            for s in over {
                self.squeeze(&s);
            }
        }
    }

    /// The sessions each map keeps (tests: the two agree).
    #[cfg(test)]
    pub(crate) fn sessions(&self) -> (Vec<&str>, Vec<&str>) {
        let mut by: Vec<&str> = self.by.keys().map(String::as_str).collect();
        let mut taken: Vec<&str> = self.taken.keys().map(String::as_str).collect();
        by.sort_unstable();
        taken.sort_unstable();
        (by, taken)
    }

    /// The clock for a send at `now`: strictly after the last committed,
    /// so the memo's oldest sending entry is the wire's oldest (two sends
    /// in one tick of a coarse clock are still told apart).
    pub(crate) fn clock(&self, now: Instant) -> Instant {
        self.last_sent.map_or(now, |l| now.max(l + Duration::from_nanos(1)))
    }

    /// Which of `session`'s memos a hand-back of incarnation `of` of `id`
    /// goes into: the one that keeps its entries (the newest, if two came
    /// together in a follow), else its own; `None`: it has none yet. Where
    /// it goes is storage: its admission, what it covers and what it evicts
    /// are the session's (module docs, "One memo").
    fn slot_for(&self, session: &str, id: &Ref, of: Tag) -> Option<usize> {
        let v = self.of(session);
        v.iter().rposition(|p| p.memo.entries().iter().any(|e| e.id == *id && e.of == of)).or((!v.is_empty()).then_some(0))
    }

    /// Where entry `id` of `session` is: its memo, its place there.
    fn place(&self, session: &str, id: EntryId) -> Option<(usize, usize)> {
        self.of(session).iter().enumerate().find_map(|(k, p)| p.at(id).map(|i| (k, i)))
    }

    /// Whether another of `session`'s memos than `slot` has an edit of
    /// incarnation `of` of `id` in flight: one flight an incarnation (§3.7),
    /// whichever memo keeps it.
    fn flies_elsewhere(&self, session: &str, slot: Option<usize>, id: &Ref, of: Tag) -> bool {
        self.of(session).iter().enumerate().any(|(i, p)| Some(i) != slot && p.memo.in_flight(id, &of).is_some())
    }

    /// The staged send went (the connection took it), or the memos moved
    /// with nothing sent (a Resend that checks): they are the session's
    /// now. A new session's takes the room [`HandBacks::room`] makes.
    pub(crate) fn commit(&mut self, st: Staged) {
        let Staged { session, mut parts, made, at, .. } = st;
        if !self.by.contains_key(&session) && self.room(&session).is_err() {
            // Checked as it was staged, on this thread: nothing came between.
            log::warn!(target: "synaps_desktop::handback", "a hand-back's memo had no room as it was committed");
        }
        self.last_sent = Some(self.last_sent.map_or(at, |l| l.max(at)));
        if let Some(EntryId(n)) = made {
            self.next = self.next.max(n + 1);
        }
        parts.retain(|p| !p.ids.is_empty());
        self.changes += 1;
        if parts.is_empty() {
            self.drop_session(&session);
        } else {
            self.by.insert(session, parts);
        }
    }

    /// A hand-back of `edit` on `session`, `trailer` riding it, staged
    /// ([`Staged`]): the message to send, or why not (nothing changes). It
    /// goes into one memo ([`HandBacks::slot_for`]); every other of the
    /// session's has its covered entries retired and the same edit
    /// replaced, as B4 does in its own; past the session's cap its oldest
    /// settled entries go (module docs, "One memo").
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn stage_hand_back(
        &self,
        session: &str,
        edit: &Edit,
        l1: &Line1,
        trailer: &Trailer,
        t: &Transcript,
        drawn: Option<&Drawn>,
        now: Instant,
    ) -> Result<Staged, String> {
        self.may_hand_back(session, edit, l1, t, drawn)?;
        let summary = l1.summary();
        let edits = self.edits(session, t, drawn);
        let mut parts = self.of(session).to_vec();
        let k = self.slot_for(session, &edit.id, edit.of).unwrap_or_else(|| {
            parts.push(Part::default());
            parts.len() - 1
        });
        let made = EntryId(self.next);
        let text = parts[k].hand_back(edit, &summary, trailer, &edits, now, made, &self.pins)?;
        for (i, p) in parts.iter_mut().enumerate() {
            if i != k {
                p.covered(edit, &summary, &edits, now, &self.pins)?;
            }
        }
        trim(&mut parts, bm::CAP, &self.pins);
        Ok(Staged { session: session.to_string(), parts, made: Some(made), text, at: now })
    }

    /// A Retry of hand-back entry `id` (not sent), staged.
    pub(crate) fn stage_retry(
        &self,
        session: &str,
        id: EntryId,
        trailer: &Trailer,
        t: &Transcript,
        drawn: Option<&Drawn>,
        now: Instant,
    ) -> Option<Staged> {
        if !self.may_retry(session, id, t, drawn) {
            return None;
        }
        let (k, i) = self.place(session, id)?;
        let mut parts = self.of(session).to_vec();
        let body = parts[k].memo.entries()[i].text.clone();
        let text = parts[k].memo.retry(&body, trailer, &self.edits(session, t, drawn), now)?;
        Some(Staged { session: session.to_string(), parts, made: None, text, at: now })
    }

    /// A Resend of hand-back entry `id` (not confirmed) against the view as
    /// it is, staged.
    pub(crate) fn stage_resend(
        &self,
        session: &str,
        id: EntryId,
        trailer: &Trailer,
        t: &Transcript,
        drawn: Option<&Drawn>,
        now: Instant,
    ) -> Staging {
        let Some((k, i)) = self.place(session, id) else { return Staging::No };
        let e = &self.of(session)[k].memo.entries()[i];
        if self.flies_elsewhere(session, Some(k), &e.id, e.of) {
            return Staging::No;
        }
        let body = e.text.clone();
        let mut parts = self.of(session).to_vec();
        let edits = self.edits(session, t, drawn);
        let view = bm::View { edits: &edits, settled: crate::deliver::settled(t), queued: t.queued_message(), streaming: t.busy() };
        let r = parts[k].memo.resend(&body, trailer, &view, now);
        let staged = |text| Staged { session: session.to_string(), parts, made: None, text, at: now };
        match r {
            Resend::Send(text) => Staging::Send(staged(text)),
            Resend::Checking => Staging::Checking(staged(String::new())),
            Resend::No => Staging::No,
        }
    }

    /// The daemon refused the input this desk sent as `wire` on `session`
    /// (module docs): its entry is not sent, if its memo's oldest sending
    /// entry is it (of two memos whose oldest each is, the older's); else
    /// nothing changes. Whether it was refused here.
    pub(crate) fn refused(&mut self, session: &str, wire: &str, reason: &str, now: Instant) -> bool {
        let body = message::split(wire).0;
        let hit = |p: &Part| {
            let mut c = p.memo.clone();
            c.on(Heard::Refused { reason }, now);
            let i = p.memo.entries().iter().zip(c.entries()).position(|(a, b)| a != b)?;
            (p.memo.entries()[i].text == body).then(|| (p.memo.oldest_sending(), c))
        };
        let Some((k, c)) = self
            .of(session)
            .iter()
            .enumerate()
            .filter_map(|(k, p)| hit(p).map(|(at, c)| (at, k, c)))
            .min_by_key(|x| (x.0, x.1))
            .map(|x| (x.1, x.2))
        else {
            log::info!(target: "synaps_desktop::handback", "a refused hand-back isn't its memo's oldest sending: nothing refused here");
            return false;
        };
        if let Some(v) = self.by.get_mut(session) {
            v[k].memo = c;
        }
        self.changes += 1;
        true
    }

    /// Session `from` followed to a new id `to`, the same conversation (a
    /// follow, a merge: [`crate::drafts::Drafts::follow`]): its memos are
    /// `to`'s, as an attach finds them (its history is the daemon's word
    /// now), beside any `to` keeps (B4's memos don't merge), each entry
    /// with its id, so what it had out settles on `to`'s view and events,
    /// its draft with it. The session's rules hold across them all (module
    /// docs, "One memo"): past its cap, its oldest settled entries go,
    /// never a recoverable one. No memo is added: the count stays.
    pub(crate) fn follow(&mut self, from: &str, to: &str, now: Instant) {
        if from == to {
            return;
        }
        let Some(mut came) = self.by.remove(from) else { return };
        self.taken.remove(from);
        for p in &mut came {
            p.memo.on(Heard::Attached, now);
        }
        let v = self.by.entry(to.to_string()).or_default();
        v.extend(came);
        trim(v, bm::CAP, &self.pins);
        log::info!(
            target: "synaps_desktop::handback",
            "hand-backs followed {from} to {to}: {} memos, {} entries there",
            v.len(),
            v.iter().map(|p| p.ids.len()).sum::<usize>()
        );
        self.changes += 1;
    }

    /// A session event (a `Refused` is [`HandBacks::refused`]'s: it names
    /// no text, and the window's wire order does), heard by each of its
    /// memos. An attach ends what was taken in (its history is the
    /// daemon's word now); an `Idle`, the turn that took each in.
    pub(crate) fn on(&mut self, session: &str, ev: Heard<'_>, now: Instant) {
        if let Heard::Refused { .. } = ev {
            return;
        }
        match ev {
            Heard::Attached => {
                self.taken.remove(session);
            }
            Heard::Idle => self.taken.get_mut(session).into_iter().flatten().for_each(|k| k.ended = true),
            _ => {}
        }
        self.each(session, |m| m.on(ev, now));
        if let Heard::Delivered { text } = ev {
            let body = message::split(text).0;
            if self.entries(session).iter().any(|(_, e)| e.text == body && e.state == State::InChat) {
                let v = self.taken.entry(session.to_string()).or_default();
                if let Some(k) = v.iter_mut().find(|k| k.body == body) {
                    k.ended = false;
                } else if v.len() < bm::CAP {
                    v.push(Taken { body: body.to_string(), ended: false });
                }
            }
        }
        self.squeeze(session);
    }

    pub(crate) fn tick(&mut self, now: Instant) {
        let ids: Vec<String> = self.by.keys().cloned().collect();
        for s in ids {
            self.each(&s, |m| m.tick(now));
        }
    }

    /// `session`'s transcript as it stands (its board `drawn`): each entry
    /// of each of its memos follows it.
    pub(crate) fn observe(&mut self, session: &str, t: &Transcript, drawn: Option<&Drawn>, now: Instant) {
        if !self.by.contains_key(session) {
            return;
        }
        let settled = crate::deliver::settled(t);
        // What a settled view settles: one its rows show is there; one
        // whose turn ended that they don't, the turn's end lost.
        if settled && let Some(v) = self.taken.get_mut(session) {
            v.retain(|k| !k.ended && !shows(t, &k.body));
            if v.is_empty() {
                self.taken.remove(session);
            }
        }
        let Self { by, taken, changes, .. } = self;
        let edits = DeskEdits::of(t, drawn).with(taken.get(session));
        let view = bm::View { edits: &edits, settled, queued: t.queued_message(), streaming: t.busy() };
        for p in by.get_mut(session).into_iter().flatten() {
            let before = p.memo.entries().to_vec();
            p.memo.observe(&view, now);
            if p.memo.entries() != before.as_slice() {
                *changes += 1;
            }
        }
        self.squeeze(session);
    }

    /// `session`'s view, for a send: its rows and what was taken in.
    pub(crate) fn edits<'a>(&'a self, session: &str, t: &'a Transcript, drawn: Option<&'a Drawn>) -> DeskEdits<'a> {
        DeskEdits::of(t, drawn).with(self.taken.get(session))
    }

    /// Room for a memo of `session`: it has one, there are fewer than
    /// [`SESSIONS_MAX`] memos, or one with nothing that can't go goes (and
    /// its session's taken-in list with its last: [`HandBacks::drop_session`]).
    fn room(&mut self, session: &str) -> Result<(), String> {
        self.may_room(session)?;
        if self.by.contains_key(session) || self.len() < SESSIONS_MAX {
            return Ok(());
        }
        if let Some((s, i)) = self.spare() {
            if let Some(v) = self.by.get_mut(&s) {
                v.remove(i);
            }
            if self.by.get(&s).is_some_and(Vec::is_empty) {
                self.drop_session(&s);
            }
        }
        Ok(())
    }

    /// Whether [`HandBacks::room`] would make room for `session`.
    fn may_room(&self, session: &str) -> Result<(), String> {
        if self.by.contains_key(session) || self.len() < SESSIONS_MAX || self.spare().is_some() {
            return Ok(());
        }
        Err(SESSIONS_FULL.into())
    }

    /// A kept memo with nothing that can't go: its session, its place.
    fn spare(&self) -> Option<(String, usize)> {
        self.by.iter().find_map(|(s, v)| {
            v.iter()
                .position(|p| !p.memo.entries().iter().any(bm::Entry::recoverable) && !p.ids.iter().any(|i| self.pins.contains(i)))
                .map(|i| (s.clone(), i))
        })
    }

    /// The session's room for a hand-back of `edit` (module docs, "One
    /// memo"): fewer than [`bm::CAP`] of its entries must stay once it is
    /// accepted, whichever memo keeps each (recoverable ones, but for the
    /// same edit, which it replaces, and those it covers, which it
    /// retires). At the cap, what it covers is B4's own reading, on copies.
    fn session_room(&self, session: &str, edit: &Edit, summary: &Summary<'_>, edits: &DeskEdits<'_>) -> Result<(), String> {
        let body = message::build(edit, summary).map_err(|e| e.to_string())?;
        let stay = |m: &Memo| m.entries().iter().filter(|e| e.recoverable() && e.text != body).count();
        let parts = self.of(session);
        if parts.iter().map(|p| stay(&p.memo)).sum::<usize>() < bm::CAP {
            return Ok(());
        }
        let now = Instant::now();
        let after = |p: &Part| {
            let mut m = p.memo.clone();
            let _ = m.hand_back(edit, summary, &Trailer::default(), edits, now);
            stay(&m)
        };
        if parts.iter().map(after).sum::<usize>() < bm::CAP { Ok(()) } else { Err(bm::FULL.into()) }
    }

    /// Whether `edit` may be handed back on `session` now (`t` and `drawn`
    /// its view): exactly what [`HandBacks::stage_hand_back`] admits. The
    /// memo it goes into says, then no other of the session's may have an
    /// edit of the incarnation in flight, and the session has room.
    pub(crate) fn may_hand_back(
        &self,
        session: &str,
        edit: &Edit,
        l1: &Line1,
        t: &Transcript,
        drawn: Option<&Drawn>,
    ) -> Result<(), String> {
        self.may_room(session)?;
        let empty = Memo::default();
        let edits = self.edits(session, t, drawn);
        let slot = self.slot_for(session, &edit.id, edit.of);
        let m = slot.and_then(|i| self.of(session).get(i)).map_or(&empty, |p| &p.memo);
        m.may_hand_back(edit, &l1.summary(), &edits).map_err(|r| refusal(&r))?;
        if self.flies_elsewhere(session, slot, &edit.id, edit.of) {
            return Err(SENDING.into());
        }
        self.session_room(session, edit, &l1.summary(), &edits)?;
        // Each memo's room that spares the sent drafts' entries, as staging
        // meets it there.
        let now = Instant::now();
        for p in self.of(session) {
            p.room(edit, &l1.summary(), &edits, now, &self.pins)?;
        }
        Ok(())
    }

    /// A hand-back of `edit` on `session`, `trailer` riding it, staged and
    /// committed at once (tests: a connection that took it).
    #[cfg(test)]
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn hand_back(
        &mut self,
        session: &str,
        edit: &Edit,
        l1: &Line1,
        trailer: &Trailer,
        t: &Transcript,
        drawn: Option<&Drawn>,
        now: Instant,
    ) -> Result<String, String> {
        let st = self.stage_hand_back(session, edit, l1, trailer, t, drawn, self.clock(now))?;
        let text = st.text.clone();
        self.commit(st);
        Ok(text)
    }

    /// Whether Retry shows on entry `id`: its memo's say, and no other of
    /// the session's has an edit of its incarnation in flight.
    pub(crate) fn may_retry(&self, session: &str, id: EntryId, t: &Transcript, drawn: Option<&Drawn>) -> bool {
        let Some((k, i)) = self.place(session, id) else { return false };
        let m = &self.of(session)[k].memo;
        let e = &m.entries()[i];
        m.may_retry(&e.text, &self.edits(session, t, drawn)) && !self.flies_elsewhere(session, Some(k), &e.id, e.of)
    }

    /// Whether Resend shows on entry `id`, as [`HandBacks::may_retry`].
    pub(crate) fn may_resend(&self, session: &str, id: EntryId, t: &Transcript, drawn: Option<&Drawn>) -> bool {
        let Some((k, i)) = self.place(session, id) else { return false };
        let m = &self.of(session)[k].memo;
        let e = &m.entries()[i];
        m.may_resend(&e.text, &self.edits(session, t, drawn)) && !self.flies_elsewhere(session, Some(k), &e.id, e.of)
    }

    /// Discard (§3.7, `Memo::forget`): entry `id` goes, nothing else.
    pub(crate) fn forget(&mut self, session: &str, id: EntryId) -> bool {
        let Some((k, _)) = self.place(session, id) else { return false };
        let Some(v) = self.by.get_mut(session) else { return false };
        let gone = v[k].forget(id);
        self.changes += 1;
        v.retain(|p| !p.ids.is_empty());
        if v.is_empty() {
            self.drop_session(session);
        }
        gone
    }

    /// This desk's entries of incarnation `of` of `id` on `session`, oldest
    /// first, whichever memo keeps each.
    pub(crate) fn of_incarnation<'a>(&'a self, session: &str, id: &Ref, of: Tag) -> Vec<(EntryId, &'a bm::Entry)> {
        let mut v: Vec<(EntryId, &bm::Entry)> =
            self.of(session).iter().flat_map(Part::each).filter(|(_, e)| e.id == *id && e.of == of).collect();
        v.sort_unstable_by_key(|x| x.0);
        v
    }

    /// This desk's newest entry of incarnation `of` of `id` (tests).
    #[cfg(test)]
    pub(crate) fn latest(&self, session: &str, id: &Ref, of: Tag) -> Option<&bm::Entry> {
        self.of_incarnation(session, id, of).last().map(|x| x.1)
    }

    /// `session`'s entries, oldest first, whichever memo keeps each.
    pub(crate) fn entries<'a>(&'a self, session: &str) -> Vec<(EntryId, &'a bm::Entry)> {
        let mut v: Vec<(EntryId, &bm::Entry)> = self.of(session).iter().flat_map(Part::each).collect();
        v.sort_unstable_by_key(|x| x.0);
        v
    }

    /// Entry `id` of `session`.
    pub(crate) fn entry(&self, session: &str, id: EntryId) -> Option<&bm::Entry> {
        self.of(session).iter().find_map(|p| p.entry(id))
    }

    /// The edit of the incarnation in flight, if any (§3.7), whichever of
    /// the session's memos keeps it.
    pub(crate) fn in_flight(&self, session: &str, id: &Ref, of: Tag) -> Option<&bm::Entry> {
        self.of(session).iter().find_map(|p| p.memo.in_flight(id, &of))
    }

    /// An entry of hand-back `body` on `session`, read across its memos:
    /// one in flight, else one that can still be acted on, else the newest
    /// (tests; the desk names an entry by its id: [`HandBacks::entry`]).
    #[cfg(test)]
    pub(crate) fn get(&self, session: &str, body: &str) -> Option<&bm::Entry> {
        let body = message::split(body).0;
        self.entries(session)
            .into_iter()
            .filter(|(_, e)| e.text == body)
            .max_by_key(|(id, e)| (e.in_flight(), e.recoverable(), *id))
            .map(|x| x.1)
    }

    /// Whether entry `id` is in flight, whichever session keeps it (a sent
    /// draft whose own session's memos don't have it is no proof it went).
    pub(crate) fn flies(&self, id: EntryId) -> bool {
        self.by.values().flatten().any(|p| p.entry(id).is_some_and(bm::Entry::in_flight))
    }

    /// The id of the entry [`HandBacks::get`] picks (tests).
    #[cfg(test)]
    pub(crate) fn id_of(&self, session: &str, body: &str) -> Option<EntryId> {
        let body = message::split(body).0;
        self.entries(session)
            .into_iter()
            .filter(|(_, e)| e.text == body)
            .max_by_key(|(id, e)| (e.in_flight(), e.recoverable(), *id))
            .map(|x| x.0)
    }
}

/// The delivery word for entry `e` (§3.7: the cards' states), and its
/// cause under it.
pub(crate) fn words(e: &bm::Entry) -> (&'static str, Option<String>) {
    if let Some(r) = e.retired {
        return (
            match r {
                bm::Retired::Here => "covered by your later hand-back",
                bm::Retired::Elsewhere => "covered by a later edit in the chat",
            },
            None,
        );
    }
    let word = match e.state {
        State::Sending => "sending…",
        State::Queued => "queued · the agent reads it at its next step",
        State::Held => "held · it goes in after the agent's next turn",
        State::Checking => "checking…",
        State::InChat => "in the chat",
        State::Unconfirmed => "hand-back not confirmed",
        State::NotSent => "hand-back not sent",
    };
    (word, e.cause.as_ref().map(cards_spec::memo::Cause::line))
}

/// Why key `k` didn't apply (`c`), for a row.
fn why(k: &Key, c: Code) -> Option<String> {
    let item = match k {
        Key::Item(p) | Key::Set(p) => p.item().unwrap_or(p.head()).to_string(),
        Key::Order(p) => p.head().to_string(),
    };
    Some(match c {
        Code::Applied | Code::Unchanged | Code::Overwritten => return None,
        Code::AlreadyRan => format!("{item} already ran"),
        Code::NotThere => format!("{item} is gone"),
        Code::Collided => "an added step collided · add it again".into(),
        Code::Full => "the plan was full".into(),
        Code::NotProposal => "the diff was no longer a proposal".into(),
        Code::TooBig => "too big for the block".into(),
    })
}

/// What a hand-back's row says it did (§3.7): `applied 3 of 4 · deploy
/// already ran`, `· 1 overwritten by the agent` after; or why it applied
/// nothing. `compacted`: its block's generation was compacted away
/// (§5.2: the queued message moved to the successor, where its id names
/// no block).
#[cfg(test)]
pub(crate) fn outcome_words(o: &cards_spec::board::EditOutcome, edit: Option<&Edit>, compacted: bool) -> String {
    words_of(o.result, &o.codes, edit, compacted)
}

/// [`outcome_words`] of an outcome's result and codes (one a re-fold
/// found, kept without its place).
pub(crate) fn words_of(result: EditResult, codes: &[Code], edit: Option<&Edit>, compacted: bool) -> String {
    match result {
        EditResult::Rewritten => return "not applied: the block was rewritten".into(),
        EditResult::Gone if compacted => return COMPACTED_AWAY.into(),
        EditResult::Gone => return "not applied: the block is gone".into(),
        EditResult::Revisions => return "not applied: replace the block or use a new id".into(),
        EditResult::Applied => {}
    }
    let n = codes.len();
    let applied = codes.iter().filter(|c| matches!(c, Code::Applied | Code::Unchanged | Code::Overwritten)).count();
    let over = codes.iter().filter(|c| **c == Code::Overwritten).count();
    let mut out = if applied == n { "applied".to_string() } else { format!("applied {applied} of {n}") };
    if let Some(e) = edit {
        let mut said: Vec<String> = Vec::new();
        for (k, c) in keys(e).iter().zip(codes) {
            if let Some(w) = why(k, *c).filter(|w| !said.contains(w)) {
                out.push_str(" · ");
                out.push_str(&w);
                said.push(w);
            }
        }
    }
    if over > 0 {
        out.push_str(&format!(" · {over} overwritten by the agent"));
    }
    out
}

#[cfg(test)]
#[path = "handback_tests.rs"]
mod tests;
