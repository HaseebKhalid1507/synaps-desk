//! A window's open files (DESIGN §3, §6, §9): what the wire carried of
//! each attached session's files, fed as its transcript is, and what each
//! file tab shows of it. No GPUI ([`crate::fileview`] draws it).
//!
//! - **Fed** by the model with the transcript's own inputs: an attach (its
//!   history and replay), a live tool event, a history update. A session's
//!   history is one [`Lineage`] until its conversation is another (a
//!   compaction, `/clear`, `/resume`: its header's id); an update that
//!   rewrites the same conversation (retention, a resync) is folded anew
//!   in the same lineage.
//! - **A tab** ([`OpenFiles::look`]) follows its path's newest version
//!   while its lineage is the session's. It holds no source: this window
//!   holds the source of what each tab shows ([`SourceStore::open`]), on
//!   screen or not, so the ledger never evicts what's drawn and keeps an
//!   open tab's orphan last. Its lineage replaced, it shows the version it
//!   last showed, if still kept, as an older snapshot; its session closed,
//!   nothing ([`EVICTED`]).
//! - **Views** of each version are found again only when the wire changed
//!   ([`OpenFiles::wire_gen`]).
#![allow(dead_code, unused_variables, unused_imports, unused_mut, reason = "red: P1b's stubs")]

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use serde_json::Value;
use synaps_client::history::HistoryUpdate;
use synaps_client::protocol::{Attached, LlmEvent, SessionEvent, StreamEvent};

use crate::tabs::FileTab;
use crate::viewcache::ViewCache;
use crate::wirefiles::{Attempt, Content, FileView, Held as Payload, Lineage, PathKey, SourceId, Version, Wire};

/// The endpoint every lineage of a window has: a window is one daemon's.
const ENDPOINT: &str = "daemon";

/// A session as its files are folded: its lineage's generation, its
/// folder, and its conversation (the header's id) when it was made.
#[derive(Clone, Debug)]
struct Session {
    lineage_gen: u64,
    cwd: Arc<str>,
    conversation: Option<String>,
}

/// A tab's hold on the source it shows, and the version it last showed.
#[derive(Clone, Debug)]
struct Held {
    source: Option<SourceId>,
    shown: bool,
    version: Option<Version>,
}

/// Where a tab's lineage is now.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Now {
    /// The session's history is still this lineage.
    Current,
    /// Its conversation was replaced (a compaction, `/clear`, `/resume`).
    Replaced,
    /// Its session closed (or never was folded in this window).
    Closed,
}

/// What a file tab shows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Look {
    pub(crate) now: Now,
    /// The version drawn: its path's newest, or (replaced) the last shown.
    pub(crate) version: Option<Version>,
    /// No version: the newest call that made none (a failed read, a
    /// binary file, a result not recognized).
    pub(crate) attempt: Option<(Arc<str>, Attempt)>,
    /// Versions of its path in its lineage.
    pub(crate) versions: usize,
}

#[derive(Debug)]
pub(crate) struct OpenFiles {
    pub(crate) wire: Wire,
    pub(crate) views: ViewCache,
    endpoint: Arc<str>,
    sessions: HashMap<Arc<str>, Session>,
    /// The last generation given (window-wide: a lineage never comes back).
    gens: u64,
    /// Each session's conversation as last heard (an attach's header, a
    /// `Conversation` digest).
    conversations: HashMap<Arc<str>, String>,
    /// Bumped by every change of what the wire holds.
    pub(crate) wire_gen: u64,
    /// Paths' versions as last found, and the [`OpenFiles::wire_gen`] they were.
    looked: HashMap<(Lineage, PathKey), (u64, Arc<FileView>)>,
    /// What each file tab (by id) holds and last showed.
    held: HashMap<u64, Held>,
    /// The sessions shown in a pane (their rows are live).
    shown_sessions: HashSet<Arc<str>>,
}

impl Default for OpenFiles {
    fn default() -> Self {
        OpenFiles {
            wire: Wire::default(),
            views: ViewCache::default(),
            endpoint: ENDPOINT.into(),
            sessions: HashMap::new(),
            gens: 0,
            conversations: HashMap::new(),
            wire_gen: 0,
            looked: HashMap::new(),
            held: HashMap::new(),
            shown_sessions: HashSet::new(),
        }
    }
}

/// A conversation's id, from its header.
fn header_id(header: &Value) -> Option<String> {
    todo!()
}

impl OpenFiles {
    /// `session`'s lineage now, if its history was folded here.
    pub(crate) fn lineage(&self, session: &str) -> Option<Lineage> {
        todo!()
    }

    /// `session`'s folder, if its history was folded here.
    pub(crate) fn cwd(&self, session: &str) -> Option<Arc<str>> {
        todo!()
    }

    /// A new lineage for `session` (its conversation is another, or it's new).
    fn renew(&mut self, session: &str, cwd: Arc<str>) -> Lineage {
        todo!()
    }

    /// `session`'s lineage for a history that is its conversation now: the
    /// same while the conversation is (its folder `cwd`), else a new one.
    fn lineage_for(&mut self, session: &str, cwd: Option<Arc<str>>) -> Lineage {
        todo!()
    }

    /// An attach: its snapshot is the session's whole history (and the
    /// turn in flight), folded anew.
    pub(crate) fn attached(&mut self, a: &Attached) {}

    /// A live event of `session`'s: a tool's (its call, what was heard of
    /// it, its result), a response reset; the rest isn't the files'.
    pub(crate) fn event(&mut self, session: &str, ev: &SessionEvent, ts: &str) {}

    /// A history update of `session`'s: an append folds what wasn't
    /// folded (one with a gap folds nothing: a resync's replace follows);
    /// a replace folds the whole history anew, in a new lineage if the
    /// conversation is another.
    pub(crate) fn history(&mut self, session: &str, update: &HistoryUpdate) {}

    /// The sessions listed (the daemon's live ones): the others' files go,
    /// unless a store holds them (`held`).
    pub(crate) fn listed(&mut self, listed: &HashSet<&str>, held: &HashSet<&str>) {}

    /// Where `lineage` is now.
    pub(crate) fn now(&self, lineage: &Lineage) -> Now {
        todo!()
    }

    /// `key`'s versions in `lineage`, found again only if the wire changed.
    fn versions(&mut self, lineage: &Lineage, key: &PathKey) -> Arc<FileView> {
        todo!()
    }

    /// What file tab `tab` (showing `file`; `shown`: on screen) shows, and
    /// the source it shows held for it.
    pub(crate) fn look(&mut self, tab: u64, file: &FileTab, shown: bool) -> Look {
        todo!()
    }

    /// Tab `tab` holds `source` (`shown`: on screen), its version kept to
    /// show when its lineage is replaced.
    fn hold(&mut self, tab: u64, source: Option<SourceId>, shown: bool, version: Option<Version>) {
        todo!()
    }

    /// A frame's file tabs (ids, and whether each is on screen) and the
    /// sessions on screen: what a tab no longer open held is let go, what
    /// one off screen held may go.
    pub(crate) fn frame(&mut self, tabs: &[(u64, bool)], sessions: &HashSet<Arc<str>>) {}

    /// Paths' versions found and kept (tests).
    #[cfg(test)]
    pub(crate) fn looked(&self) -> usize {
        todo!()
    }

    /// Tabs holding a source (tests).
    #[cfg(test)]
    pub(crate) fn holds(&self) -> usize {
        todo!()
    }
}

#[cfg(test)]
#[path = "openfiles_tests.rs"]
mod tests;
