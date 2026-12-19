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
//! - **Its last change** (§8, D9): a tab whose newest version is another
//!   text than the one it last showed keeps that change, from what to
//!   what, until the next one or Mark seen ([`OpenFiles::seen`]): no
//!   baseline for its lifetime, never one across a replaced lineage.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use serde_json::Value;
use synaps_client::history::{HistoryUpdate, PrefixProof};
use synaps_client::protocol::{Attached, LlmEvent, SessionEvent, StreamEvent};

use crate::tabs::{FileTab, Target};
use crate::viewcache::ViewCache;
use crate::wirefiles::{Attempt, Content, Doc, FileView, Held as Payload, Lineage, PathKey, Sighting, SourceId, Version, Wire};

/// Go To's FILES rows at most (§5): the newest sightings first, one row a
/// path. Every row is a query's to match, none drawn past the palette's
/// cap ([`crate::palette::SHOWN_MAX`]).
pub(crate) const GOTO_FILES_MAX: usize = 2048;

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
    /// The file it was of: another (a tab given another path) keeps
    /// nothing of this one's.
    of: (Lineage, Target),
    source: Option<SourceId>,
    shown: bool,
    version: Option<Version>,
    /// Its last change (its lineage current), until the next or Mark seen.
    change: Option<Change>,
}

/// A tab's last change: the version it showed, and the one after it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Change {
    pub(crate) from: Version,
    pub(crate) to: Version,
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
    /// Its last change, if not yet seen (its lineage current).
    pub(crate) change: Option<Change>,
    /// A change of it is under way (heard live, no result yet: §8.1).
    pub(crate) changing: bool,
    /// Its path's walk (its lineage current; else empty): Changes lists
    /// its entries.
    pub(crate) walk: Arc<FileView>,
    /// A document's tab: the document (its lineage current, and held).
    pub(crate) doc: Option<Doc>,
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
    /// Go To's FILES as last made, and the [`OpenFiles::wire_gen`] it was
    /// ([`OpenFiles::goto_files`]).
    goto: std::cell::RefCell<Option<(u64, Arc<[Sighting]>)>>,
    /// Times Go To's FILES was made (tests: never in a frame the wire
    /// didn't change).
    #[cfg(test)]
    pub(crate) goto_made: std::cell::Cell<u32>,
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
            goto: Default::default(),
            #[cfg(test)]
            goto_made: Default::default(),
        }
    }
}

/// A conversation's id, from its header.
fn header_id(header: &Value) -> Option<String> {
    header.get("id").and_then(Value::as_str).map(str::to_string)
}

impl OpenFiles {
    /// `session`'s lineage now, if its history was folded here.
    pub(crate) fn lineage(&self, session: &str) -> Option<Lineage> {
        let s = self.sessions.get(session)?;
        Some(Lineage { endpoint: self.endpoint.clone(), session: session.into(), history_gen: s.lineage_gen })
    }

    /// Whether `raw` (as session `session`'s calls would spell it) is a
    /// path of its index: a transcript link's test (§5, §7.2). Nothing is
    /// probed: a key is a path the wire carried a call of.
    pub(crate) fn is_key(&self, session: &str, raw: &str) -> bool {
        let (Some(lineage), Some(cwd)) = (self.lineage(session), self.cwd(session)) else { return false };
        self.wire.has(&lineage, &PathKey::new(&cwd, raw))
    }

    /// Go To's FILES (§5): every path key of the sessions folded here, one
    /// row a path (its newest sighting, whichever session), newest first,
    /// at most [`GOTO_FILES_MAX`]. Made only when asked (the palette open)
    /// and the wire changed since it was last made: never in a frame
    /// that changed nothing.
    pub(crate) fn goto_files(&self) -> Arc<[Sighting]> {
        if let Some((g, rows)) = &*self.goto.borrow()
            && *g == self.wire_gen
        {
            return rows.clone();
        }
        let mut all = self.wire.sightings();
        all.sort_by(|a, b| b.when.cmp(&a.when).then_with(|| a.key.cmp(&b.key)));
        let mut seen = HashSet::new();
        all.retain(|s| seen.insert(s.key.clone()));
        all.truncate(GOTO_FILES_MAX);
        let rows: Arc<[Sighting]> = all.into();
        *self.goto.borrow_mut() = Some((self.wire_gen, rows.clone()));
        #[cfg(test)]
        self.goto_made.set(self.goto_made.get() + 1);
        rows
    }

    /// `session`'s folder, if its history was folded here.
    pub(crate) fn cwd(&self, session: &str) -> Option<Arc<str>> {
        self.sessions.get(session).map(|s| s.cwd.clone())
    }

    /// A new lineage for `session` (its conversation is another, or it's new).
    fn renew(&mut self, session: &str, cwd: Arc<str>) -> Lineage {
        self.gens += 1;
        let conversation = self.conversations.get(session).cloned();
        self.sessions.insert(session.into(), Session { lineage_gen: self.gens, cwd, conversation });
        self.lineage(session).expect("made")
    }

    /// `session`'s lineage for a history that is its conversation now: the
    /// same while the conversation is (its folder `cwd`), else a new one.
    fn lineage_for(&mut self, session: &str, cwd: Option<Arc<str>>) -> Lineage {
        let now = self.conversations.get(session).cloned();
        match self.sessions.get(session) {
            Some(s) if s.conversation == now => {
                let cwd = cwd.unwrap_or_else(|| s.cwd.clone());
                self.sessions.get_mut(session).expect("present").cwd = cwd;
                self.lineage(session).expect("present")
            }
            Some(s) => {
                let cwd = cwd.unwrap_or_else(|| s.cwd.clone());
                self.renew(session, cwd)
            }
            None => self.renew(session, cwd.unwrap_or_default()),
        }
    }

    /// An attach: its snapshot is the session's whole history (and the
    /// turn in flight), folded anew.
    pub(crate) fn attached(&mut self, a: &mut Attached) {
        let session = a.meta.id.clone();
        if let Some(id) = header_id(&a.conversation.header) {
            self.conversations.insert(session.as_str().into(), id);
        }
        let cwd = a.meta.cwd.clone().map(Arc::from);
        let lineage = self.lineage_for(&session, cwd);
        self.wire.attach(&lineage, a);
        self.wire_gen += 1;
    }

    /// A live event of `session`'s: a tool's (its call, what was heard of
    /// it, its result), a response reset, the daemon's word that it
    /// dropped events (its calls open then may have lost their live
    /// results: `retained-output.md` T8); the rest isn't the files'.
    pub(crate) fn event(&mut self, session: &str, ev: &SessionEvent, ts: &str, seq: Option<u64>) {
        if let SessionEvent::Conversation { digest } = ev
            && let Some(id) = header_id(&digest.header)
        {
            self.conversations.insert(session.into(), id);
            return;
        }
        if let SessionEvent::SystemNotice { text } = ev
            && synaps_client::protocol::stream_lagged(text)
        {
            if let Some(lineage) = self.lineage(session) {
                self.wire.lagged(&lineage);
            }
            return;
        }
        let SessionEvent::Stream { event: StreamEvent::Llm(llm) } = ev else { return };
        let files = matches!(
            llm,
            LlmEvent::ToolUse { .. }
                | LlmEvent::ToolQueued { .. }
                | LlmEvent::ToolStarted { .. }
                | LlmEvent::ToolResult { .. }
                | LlmEvent::ResponseStart
                | LlmEvent::ResponseReset
        );
        let Some(lineage) = self.lineage(session).filter(|_| files) else { return };
        let cwd = self.sessions[session].cwd.clone();
        self.wire.event(&lineage, &cwd, ev, ts, seq);
        self.wire_gen += 1;
    }

    /// A history update of `session`'s: an append folds what wasn't
    /// folded (one with a gap folds nothing: a resync's replace follows);
    /// a replace folds the whole history anew, in a new lineage if the
    /// conversation is another.
    ///
    /// A text document's source is taken out of `update` for its job
    /// (R187-01): whatever reads it reads it first.
    ///
    /// `proof` is the client's reader's of this very update, cloned out
    /// before the transcript took from it: the retained outputs' index
    /// compares it, never the messages (`retained-output.md` §4 rule 5).
    pub(crate) fn history(&mut self, session: &str, update: &mut HistoryUpdate, proof: Option<&PrefixProof>) {
        match update {
            HistoryUpdate::Append { base_len, messages } => {
                let Some(lineage) = self.lineage(session) else { return };
                let Some(folded) = self.wire.folded(&lineage) else { return };
                let Some(from) = (folded as usize).checked_sub(*base_len).filter(|&k| k <= messages.len()) else { return };
                if from == messages.len() {
                    return;
                }
                let cwd = self.sessions[session].cwd.clone();
                self.wire.fold(&lineage, &cwd, &mut messages[from..], proof);
            }
            HistoryUpdate::Replace { messages } => {
                let lineage = self.lineage_for(session, None);
                let cwd = self.sessions[session].cwd.clone();
                self.wire.replace(&lineage, &cwd, messages, proof);
            }
            // A kind of update this desk doesn't know: nothing folded.
            _ => return,
        }
        self.wire_gen += 1;
    }

    /// The sessions listed (the daemon's live ones): the others' files go,
    /// unless a store holds them (`held`).
    pub(crate) fn listed(&mut self, listed: &HashSet<&str>, held: &HashSet<&str>) {
        let gone: Vec<Arc<str>> = self.sessions.keys().filter(|s| !listed.contains(&***s) && !held.contains(&***s)).cloned().collect();
        for s in gone {
            self.wire.closed(&self.endpoint, &s);
            self.sessions.remove(&s);
            self.wire_gen += 1;
        }
    }

    /// Where `lineage` is now.
    pub(crate) fn now(&self, lineage: &Lineage) -> Now {
        match self.sessions.get(&lineage.session) {
            None => Now::Closed,
            Some(s) if s.lineage_gen != lineage.history_gen => Now::Replaced,
            Some(_) => Now::Current,
        }
    }

    /// `key`'s versions in `lineage` (its walk: versions, attempts,
    /// calls), found again only if the wire changed.
    pub(crate) fn walk(&mut self, lineage: &Lineage, key: &PathKey) -> Arc<FileView> {
        self.versions(lineage, key)
    }

    /// `key`'s versions in `lineage`, found again only if the wire changed.
    fn versions(&mut self, lineage: &Lineage, key: &PathKey) -> Arc<FileView> {
        let k = (lineage.clone(), key.clone());
        if let Some((g, v)) = self.looked.get(&k)
            && *g == self.wire_gen
        {
            return v.clone();
        }
        let v = Arc::new(self.wire.view_key(lineage, key));
        self.looked.insert(k, (self.wire_gen, v.clone()));
        v
    }

    /// What file tab `tab` (showing `file`; `shown`: on screen) shows, and
    /// the source it shows held for it.
    pub(crate) fn look(&mut self, tab: u64, file: &FileTab, shown: bool) -> Look {
        // A tab given another file: what it showed of the last one (to show
        // when its lineage is replaced, to mark a change from) isn't this
        // one's.
        if let Some(h) = self.held.get_mut(&tab)
            && (h.of.0 != file.lineage || h.of.1 != file.target)
        {
            (h.of, h.version, h.change) = ((file.lineage.clone(), file.target.clone()), None, None);
        }
        let now = self.now(&file.lineage);
        let mut look =
            Look { now, version: None, attempt: None, versions: 0, change: None, changing: false, walk: Arc::default(), doc: None };
        if now == Now::Current {
            match &file.target {
                Target::Path(key) => {
                    let fv = self.versions(&file.lineage, key);
                    look.versions = fv.versions.len();
                    look.version = fv.newest().cloned();
                    look.changing = fv.changing;
                    if look.version.is_none() {
                        look.attempt = fv.attempts.last().cloned();
                    }
                    look.walk = fv;
                }
                // A document (P2b): found by its key, never by a path; a
                // text one's version is its text, any other has none (a
                // PDF never reaches a text view).
                Target::Doc(key) => {
                    look.doc = self.wire.doc(&file.lineage, key);
                    look.version = look.doc.as_ref().and_then(crate::wirefiles::doc_version);
                    look.versions = usize::from(look.version.is_some());
                }
                // A message's text (a plain-text row's Open in viewer): the
                // snapshot kept for it.
                Target::Text(key) => {
                    look.version = self.wire.text_version(&file.lineage, key);
                    look.versions = usize::from(look.version.is_some());
                }
                // A call's retained output (`retained-output.md` §9): its
                // entry's copy, by its call, while it's kept; else none,
                // and its tab says why.
                Target::Output(key) => {
                    look.version = self.wire.output_version(&file.lineage, key);
                    look.versions = usize::from(look.version.is_some());
                }
            }
        } else if now == Now::Replaced {
            look.version = self.held.get(&tab).and_then(|h| h.version.clone());
        }
        // What the ledger let go of is gone, whatever showed it.
        if let Some(v) = look.version.as_mut()
            && let Content::Kept(id) = v.content
            && !self.wire.store.contains(id)
        {
            v.content = Content::Gone;
        }
        // What it shows: its version's text, else a result not recognized
        // (Raw shows it), else a valid PDF's source (`p3b-source.md` §3:
        // its viewer's, never evicted while it's on screen).
        let source = match (look.version.as_ref().map(|v| v.content), &look.attempt) {
            (Some(Content::Kept(id)), _) => Some(id),
            (None, Some((_, Attempt::Unrecognized(Payload::Kept(id) | Payload::Excerpt(id, _))))) => Some(*id),
            _ => look.doc.as_ref().and_then(|d| d.pdf?.source()).filter(|&id| self.wire.store.token(id).is_some()),
        };
        self.hold(tab, file, source, shown, look.version.clone().filter(|_| now == Now::Current));
        look.change = self.held.get(&tab).and_then(|h| h.change.clone()).filter(|_| now == Now::Current);
        look
    }

    /// Tab `tab`'s last change seen (Mark seen): its marks go.
    pub(crate) fn seen(&mut self, tab: u64) {
        if let Some(h) = self.held.get_mut(&tab) {
            h.change = None;
        }
    }

    /// Tab `tab` holds `source` (`shown`: on screen), its version kept to
    /// show when its lineage is replaced.
    fn hold(&mut self, tab: u64, file: &FileTab, source: Option<SourceId>, shown: bool, version: Option<Version>) {
        let store = &mut self.wire.store;
        let of = (file.lineage.clone(), file.target.clone());
        let h = self.held.entry(tab).or_insert(Held { of, source: None, shown: false, version: None, change: None });
        if h.source != source {
            if let Some(old) = h.source {
                store.close(old, h.shown);
            }
            if let Some(new) = source {
                store.open(new, shown);
            }
            (h.source, h.shown) = (source, shown);
        } else if h.shown != shown {
            if let Some(id) = h.source {
                store.show(id, shown);
            }
            h.shown = shown;
        }
        // Another text than it last showed (another call made it, and it
        // has text): its last change, from that to this. A retained
        // output's versions are one result's forms (History, then Live),
        // never a file's edits: none (Shady #205 R205-02).
        if matches!(file.target, Target::Output(_)) {
            h.change = None;
        } else if let (Some(old), Some(new)) = (&h.version, &version) {
            let drawn = matches!(new.content, Content::Kept(_) | Content::Empty);
            if old.chain != new.chain {
                // An earlier version again (a projection withdrawn: its
                // step's order unproved, §3.5): no change of the file, none
                // marked.
                if old.chain.starts_with(&new.chain) {
                    h.change = None;
                } else if old.content != new.content && drawn {
                    h.change = Some(Change { from: old.clone(), to: new.clone() });
                }
            } else if old.content != new.content {
                // The same calls, another text: history corrected one of
                // them (Shady #180 R180-04). Its change is to what it draws
                // now; with none, unless the text is the same, one from
                // what it drew.
                let same = match (old.content, new.content) {
                    (Content::Kept(a), Content::Kept(b)) => store.get(a).zip(store.get(b)).is_some_and(|(a, b)| a == b),
                    _ => false,
                };
                match h.change.as_mut() {
                    Some(c) => c.to = new.clone(),
                    _ if drawn && !same => h.change = Some(Change { from: old.clone(), to: new.clone() }),
                    _ => {}
                }
            }
        }
        // Nothing current shown: no change of it (a late diff lands on
        // nothing, P1 acceptance 4).
        match version {
            Some(v) => h.version = Some(v),
            None => h.change = None,
        }
    }

    /// A frame's file tabs (ids, and whether each is on screen) and the
    /// sessions on screen: what a tab no longer open held is let go, what
    /// one off screen held may go.
    pub(crate) fn frame(&mut self, tabs: &[(u64, bool)], sessions: &HashSet<Arc<str>>) -> bool {
        let open: HashMap<u64, bool> = tabs.iter().copied().collect();
        let gone: Vec<u64> = self.held.keys().filter(|t| !open.contains_key(t)).copied().collect();
        let closed = !gone.is_empty();
        for t in gone {
            let h = self.held.remove(&t).expect("present");
            if let Some(id) = h.source {
                self.wire.store.close(id, h.shown);
            }
        }
        for (t, shown) in open {
            if let Some(h) = self.held.get_mut(&t)
                && h.shown != shown
            {
                if let Some(id) = h.source {
                    self.wire.store.show(id, shown);
                }
                h.shown = shown;
            }
        }
        if *sessions != self.shown_sessions {
            for s in self.shown_sessions.difference(sessions) {
                self.wire.store.set_shown(&self.endpoint, s, false);
            }
            for s in sessions.difference(&self.shown_sessions) {
                self.wire.store.set_shown(&self.endpoint, s, true);
            }
            self.shown_sessions = sessions.clone();
        }
        // An output a closed tab let go of leaves its entry and receipt
        // (R203-03).
        self.wire.sweep_outputs();
        // Views no tab holds go (a closed tab's, a version no longer
        // shown: §9.1's after-close), and those of sources let go of.
        let store = &self.wire.store;
        let held: HashSet<SourceId> = self.held.values().filter_map(|h| h.source).collect();
        let views = self.views.retain(|k| store.contains(k.source) && held.contains(&k.source));
        // Layouts asked for of versions no tab holds go (a late job lands
        // on nothing); one refused that no tab shows is asked for again
        // when one does (R205-01).
        let shown: HashSet<SourceId> = self.held.values().filter(|h| h.shown).filter_map(|h| h.source).collect();
        self.views.retain_building(|k| store.contains(k.source) && held.contains(&k.source), |k| shown.contains(&k.source));
        // Paths' versions of lineages no longer here go.
        let sessions = &self.sessions;
        self.looked.retain(|(l, _), _| sessions.get(&l.session).is_some_and(|s| s.lineage_gen == l.history_gen));
        closed || views > 0
    }

    /// The file tabs holding a valid PDF's source (its viewer's): each
    /// tab, the source, and whether it's on screen.
    #[cfg_attr(not(all(feature = "pdf", target_os = "linux")), allow(dead_code))]
    pub(crate) fn pdf_tabs(&self) -> Vec<(u64, SourceId, bool)> {
        let mut t: Vec<_> = self.held.iter().filter_map(|(t, h)| Some((*t, self.pdf_source(*t)?, h.shown))).collect();
        t.sort_unstable_by_key(|(t, ..)| *t);
        t
    }

    /// Tab `tab`'s valid PDF's source, if it holds one.
    #[cfg_attr(not(all(feature = "pdf", target_os = "linux")), allow(dead_code))]
    pub(crate) fn pdf_source(&self, tab: u64) -> Option<SourceId> {
        self.held.get(&tab)?.source.filter(|&id| self.wire.store.token(id).is_some())
    }

    /// Paths' versions found and kept (tests).
    #[cfg(test)]
    pub(crate) fn looked(&self) -> usize {
        self.looked.len()
    }

    /// Tabs holding a source (tests).
    #[cfg(test)]
    pub(crate) fn holds(&self) -> usize {
        self.held.values().filter(|h| h.source.is_some()).count()
    }
}

#[cfg(test)]
#[path = "openfiles_tests.rs"]
mod tests;
