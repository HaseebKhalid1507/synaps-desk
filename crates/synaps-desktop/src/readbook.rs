//! The read book (app-control DESIGN v4.1 §4.4, R4-1, D1): what the user
//! has read of each session. It holds `unread`, the sessions (and their
//! journals) whose turn ended or which got messages while off screen, and
//! `seen`, each held session's baseline as `(messages, busy)`. Its writers
//! are today's only ones, the model's: `saw_active` ([`ReadBook::saw`]),
//! "opened: read" ([`ReadBook::opened`]), the poll ([`ReadBook::polled`])
//! and the prune ([`ReadBook::prune`]).
//!
//! While the book is **held**, `saw` and `opened` do nothing: an agent's
//! departure from a chat (D2: every agent-origin UI turn, and the events
//! of a seq an agent attached or released) leaves its baseline where the
//! last poll put it, so the next poll marks anything newer unread. An
//! agent can make a chat look unread, never read. The poll and the prune
//! are never held. `AppView::agent` and `AppView::agent_events` (D2b) set
//! it.
//!
//! An agent's arrival is kept apart (D2b-2, `agent_shown`): a chat an
//! agent's attach brought on screen is no baseline of the user's until a
//! human selects its pane. `saw` skips it, and the poll judges it as if it
//! were off screen. The poll forgets it once it is off screen.

use std::collections::{HashMap, HashSet};

use synaps_client::protocol::SessionMeta;

/// Tests: the read book as family 2 compares it, the unread set and the
/// baselines, sorted ([`ReadBook::snapshot`]).
#[cfg(test)]
pub(crate) type Book = (Vec<String>, Vec<(String, (usize, bool))>);

#[derive(Debug, Default)]
pub(crate) struct ReadBook {
    /// Sessions (and their journals) whose turn ended, or which got new
    /// messages, while not on screen: UNREAD until opened.
    unread: HashSet<String>,
    /// What the user has seen of each held session, `(messages, busy)`:
    /// the last poll for one off screen; for the one on screen its
    /// transcript, which runs ahead of the poll (taken at every poll and
    /// when the user moves away). UNREAD is the next poll against this.
    seen: HashMap<String, (usize, bool)>,
    /// `saw` and `opened` do nothing (D2's agent-origin turns and seqs).
    held: bool,
    /// Sessions an agent brought on screen (§4.4 step 3, `agent_shown`):
    /// until a human selects their pane, `saw` skips them and the poll
    /// judges them as if they were off screen.
    agent_shown: HashSet<String>,
}

impl ReadBook {
    /// `id` (a session's, or its journal's) is UNREAD.
    pub(crate) fn is_unread(&self, id: &str) -> bool {
        self.unread.contains(id)
    }

    /// Whether the book is held.
    #[cfg_attr(not(test), allow(dead_code, reason = "app-control D2a: the lane's turns reach AppView::agent"))]
    pub(crate) fn held(&self) -> bool {
        self.held
    }

    /// Holds the book, or lets it go: around an agent-origin turn
    /// (`AppView::agent`) and an agent seq's events (`AppView::agent_events`).
    pub(crate) fn set_held(&mut self, held: bool) {
        self.held = held;
    }

    /// `saw_active`'s: the session on screen, `now` as its transcript has
    /// it, is the baseline UNREAD compares the next poll with. Held, or
    /// on screen by an agent's account only: nothing.
    pub(crate) fn saw(&mut self, id: &str, now: (usize, bool)) {
        if self.held || self.agent_shown.contains(id) {
            return;
        }
        match self.seen.get_mut(id) {
            Some(e) => *e = now,
            None => {
                self.seen.insert(id.to_string(), now);
            }
        }
    }

    /// Opened: read, the session and its journal. Held: nothing.
    pub(crate) fn opened(&mut self, id: &str, journal: &str) {
        if self.held {
            return;
        }
        self.unread.remove(id);
        self.unread.remove(journal);
    }

    /// The poll (never held). UNREAD: off screen (`on_screen` says not, or
    /// only an agent brought it on), a turn ended or messages came that the
    /// user has not seen (their own turns too, if they left them running).
    /// Not news: a session a TUI is attached to (it is on a screen there).
    /// Each listed session's baseline becomes the list's; one no longer
    /// listed loses its own. An agent-shown session off screen is forgotten.
    pub(crate) fn polled(&mut self, sessions: &[SessionMeta], on_screen: impl Fn(&str) -> bool) {
        for new in sessions {
            if on_screen(&new.id) && !self.agent_shown.contains(&new.id) {
                continue;
            }
            let elsewhere = new.roster.iter().any(|c| c.kind == "tui");
            if let Some(&(messages, busy)) = self.seen.get(&new.id)
                && !elsewhere
                && ((busy && !new.busy) || new.messages > messages)
            {
                self.unread.insert(new.id.clone());
                if !new.journal_id.is_empty() {
                    self.unread.insert(new.journal_id.clone());
                }
            }
            match self.seen.get_mut(&new.id) {
                Some(e) => *e = (new.messages, new.busy),
                None => {
                    self.seen.insert(new.id.clone(), (new.messages, new.busy));
                }
            }
        }
        self.seen.retain(|id, _| sessions.iter().any(|n| n.id == *id));
        self.agent_shown.retain(|id| on_screen(id));
    }

    /// The prune (never held): UNREAD marks of sessions in no list, as
    /// `listed` says.
    pub(crate) fn prune(&mut self, listed: impl Fn(&str) -> bool) {
        if self.unread.is_empty() {
            return;
        }
        self.unread.retain(|k| listed(k));
    }

    /// An agent's attach brought session `id` on screen (its landing).
    pub(crate) fn agent_show(&mut self, id: &str) {
        self.agent_shown.insert(id.to_string());
    }

    /// A human selected the pane showing session `id`: it is theirs again.
    pub(crate) fn human_selected(&mut self, id: &str) {
        self.agent_shown.remove(id);
    }

    /// Tests: session `id` is on screen by an agent's account only.
    #[cfg(test)]
    pub(crate) fn is_agent_shown(&self, id: &str) -> bool {
        self.agent_shown.contains(id)
    }

    /// Tests: `id` marked UNREAD.
    #[cfg(test)]
    pub(crate) fn mark(&mut self, id: &str) {
        self.unread.insert(id.to_string());
    }

    /// Tests: session `id`'s baseline.
    #[cfg(test)]
    pub(crate) fn seen_of(&self, id: &str) -> Option<(usize, bool)> {
        self.seen.get(id).copied()
    }

    /// Tests: the unread set and every baseline, sorted (family 2's
    /// "unchanged after every agent step").
    #[cfg(test)]
    pub(crate) fn snapshot(&self) -> Book {
        let mut unread: Vec<String> = self.unread.iter().cloned().collect();
        let mut seen: Vec<(String, (usize, bool))> = self.seen.iter().map(|(k, v)| (k.clone(), *v)).collect();
        unread.sort();
        seen.sort_by(|a, b| a.0.cmp(&b.0));
        (unread, seen)
    }

    /// Tests: no UNREAD mark.
    #[cfg(test)]
    pub(crate) fn no_unread(&self) -> bool {
        self.unread.is_empty()
    }
}

#[cfg(test)]
#[path = "readbook_tests.rs"]
mod tests;
