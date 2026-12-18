//! The output ledger: every retained output's version, admitted before its
//! copy is made, under [`OUTPUT_BYTES`] inside the window's ledger
//! (`retained-output.md` §7). An output's admission evicts only outputs,
//! oldest first, and only ones nothing holds; when they can't make room in
//! both budgets it's refused and evicts nothing. A version a job or a tab
//! still holds stays charged after its entry lets it go (T4's upgrade, a
//! clear), until the last holder does. Tokens are never reused, so a late
//! job's result lands on nothing (T7).

use std::collections::BTreeMap;

use super::receipts::LineageId;
use super::{ENTRY_COST, OUTPUT_BYTES, OUTPUT_PAYLOAD_MAX, OUTPUTS_MAX};

/// One retained version's name, from one window-wide counter. Its order is
/// its admission order, so the oldest go first.
pub type Token = u64;

/// What holds a version on screen or in use.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Hold {
    /// Drawn this frame.
    Shown,
    /// Borrowed by a job (an index, a sanitising pass).
    Job,
    /// Open in a tab.
    Tab,
}

/// One retained version.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Version {
    pub lineage: LineageId,
    /// Its kept bytes plus [`ENTRY_COST`].
    pub charged: usize,
    pub shown: u32,
    pub jobs: u32,
    pub tabs: u32,
    /// Its call's row is there.
    pub row: bool,
    /// It's its call's entry; else an old version kept while it's held.
    pub current: bool,
}

impl Version {
    fn held(&self) -> bool {
        self.shown > 0 || self.jobs > 0 || self.tabs > 0
    }

    /// The window ledger's rule (`Source::class`): never what's on screen,
    /// what a job borrows, or what's open in a tab while its row is there.
    fn evictable(&self) -> bool {
        self.shown == 0 && self.jobs == 0 && !(self.row && self.tabs > 0)
    }
}

/// An admission's answer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Admit {
    /// Admitted as `token`; `evicted` went to make room (their entries are
    /// the caller's to mark, [`super::receipts::Window::evicted`]).
    Admitted { token: Token, evicted: Vec<Token> },
    /// No room: nothing was evicted, and nothing may be copied.
    Refused,
}

/// How many admissions, refusals and evictions it made: a cache that
/// thrashes shows here before it shows in bytes.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Churn {
    pub admitted: u64,
    pub refused: u64,
    pub evicted: u64,
}

/// A window's retained outputs.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct OutputLedger {
    versions: BTreeMap<Token, Version>,
    used: usize,
    next: Token,
    /// Current versions (entries) per lineage.
    entries: BTreeMap<LineageId, usize>,
    churn: Churn,
}

impl OutputLedger {
    /// Bytes charged: every version's kept bytes and entry cost.
    pub fn used(&self) -> usize {
        self.used
    }

    pub fn churn(&self) -> Churn {
        self.churn
    }

    pub fn version(&self, token: Token) -> Option<&Version> {
        self.versions.get(&token)
    }

    /// Whether `token` is still retained: a late job's result lands only
    /// then (T7).
    pub fn lands(&self, token: Token) -> bool {
        self.versions.contains_key(&token)
    }

    /// `lineage`'s entries.
    pub fn entries(&self, lineage: LineageId) -> usize {
        self.entries.get(&lineage).copied().unwrap_or(0)
    }

    /// Versions retained, old ones included.
    pub fn len(&self) -> usize {
        self.versions.len()
    }

    pub fn is_empty(&self) -> bool {
        self.versions.is_empty()
    }

    /// Admit `kept` bytes (already the desk's cut, [`desk_cut`]) as a new
    /// entry of `lineage`, `whole_free` being what the window's ledger has
    /// free. Evicts only evictable outputs, oldest first, and only when
    /// they make room in both; else refused, evicting nothing.
    pub fn admit(&mut self, lineage: LineageId, kept: usize, whole_free: usize) -> Admit {
        let Some(plan) = self.plan(lineage, kept, whole_free) else {
            self.churn.refused += 1;
            return Admit::Refused;
        };
        for &t in &plan {
            self.drop_version(t);
            self.churn.evicted += 1;
        }
        let token = self.next;
        self.next += 1;
        let charged = kept + ENTRY_COST;
        let v = Version { lineage, charged, shown: 0, jobs: 0, tabs: 0, row: true, current: true };
        self.versions.insert(token, v);
        self.used += charged;
        *self.entries.entry(lineage).or_default() += 1;
        self.churn.admitted += 1;
        Admit::Admitted { token, evicted: plan }
    }

    /// What [`Self::admit`] would evict, or `None`: refused.
    fn plan(&self, lineage: LineageId, kept: usize, whole_free: usize) -> Option<Vec<Token>> {
        if kept > OUTPUT_PAYLOAD_MAX {
            return None;
        }
        let need = kept + ENTRY_COST;
        let mut plan = Vec::new();
        let mut freed = 0;
        // Past its lineage's cap, its own oldest evictable entry goes.
        if self.entries(lineage) >= OUTPUTS_MAX {
            let (&t, v) = self.versions.iter().find(|(_, v)| v.lineage == lineage && v.current && v.evictable())?;
            plan.push(t);
            freed += v.charged;
        }
        let mut candidates = self.versions.iter().filter(|(t, v)| v.evictable() && !plan.contains(*t)).collect::<Vec<_>>().into_iter();
        while self.used - freed + need > OUTPUT_BYTES || whole_free.saturating_add(freed) < need {
            let (&t, v) = candidates.next()?;
            plan.push(t);
            freed += v.charged;
        }
        Some(plan)
    }

    fn drop_version(&mut self, token: Token) {
        let Some(v) = self.versions.remove(&token) else { return };
        self.used -= v.charged;
        if v.current {
            self.uncount(v.lineage);
        }
    }

    fn uncount(&mut self, lineage: LineageId) {
        if let Some(n) = self.entries.get_mut(&lineage) {
            *n -= 1;
            if *n == 0 {
                self.entries.remove(&lineage);
            }
        }
    }

    /// Its entry let `token` go (an upgrade replaced it, a clear): it stays
    /// charged while anything holds it, then goes.
    pub fn release(&mut self, token: Token) {
        let Some(v) = self.versions.get_mut(&token) else { return };
        if !v.current {
            return;
        }
        v.current = false;
        let (lineage, held) = (v.lineage, v.held());
        self.uncount(lineage);
        if !held {
            self.drop_version(token);
        }
    }

    pub fn hold(&mut self, token: Token, hold: Hold) {
        if let Some(v) = self.versions.get_mut(&token) {
            *count(v, hold) += 1;
        }
    }

    /// One hold of `token` let go: an old version nothing holds goes.
    pub fn unhold(&mut self, token: Token, hold: Hold) {
        let Some(v) = self.versions.get_mut(&token) else { return };
        let n = count(v, hold);
        *n = n.saturating_sub(1);
        if !v.current && !v.held() {
            self.drop_version(token);
        }
    }

    /// Its call's row came or went.
    pub fn set_row(&mut self, token: Token, row: bool) {
        if let Some(v) = self.versions.get_mut(&token) {
            v.row = row;
        }
    }
}

fn count(v: &mut Version, hold: Hold) -> &mut u32 {
    match hold {
        Hold::Shown => &mut v.shown,
        Hold::Job => &mut v.jobs,
        Hold::Tab => &mut v.tabs,
    }
}

/// How much of `text` an output keeps (§3's desk cut): all of it up to
/// [`OUTPUT_PAYLOAD_MAX`]; past it, the head up to its last LF within the
/// cap, or, when the first line is longer, up to the last char boundary
/// within it. Never empty when `text` isn't. Applied after the framing is
/// parsed, so it never removes framing unread.
pub fn desk_cut(text: &str) -> usize {
    if text.len() <= OUTPUT_PAYLOAD_MAX {
        return text.len();
    }
    match text.as_bytes()[..OUTPUT_PAYLOAD_MAX].iter().rposition(|&b| b == b'\n') {
        Some(nl) => nl + 1,
        None => (0..=OUTPUT_PAYLOAD_MAX).rev().find(|&i| text.is_char_boundary(i)).unwrap_or(0),
    }
}

#[cfg(test)]
#[path = "ledger_tests.rs"]
mod tests;
