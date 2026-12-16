//! Shim: tabs.rs's file tab, copied out by sync.sh.
use std::sync::Arc;

use crate::wirefiles::{Lineage, PathKey};

/// How a file tab shows its version (DESIGN §6; Rendered comes later).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum FileMode {
    /// Its lines, with their numbers in the file and its gaps.
    #[default]
    Source,
    /// The text the wire carried, as it came.
    Raw,
    /// Every call on its path, as the desk saw them (§7.6).
    Changes,
}

/// What a file tab shows (DESIGN §6): a path of a session's history, by
/// its lineage and key. It holds no content and no source, not even a
/// handle: its version is found on the wire when it is drawn (the
/// window's [`crate::wirefiles::Wire`], [`crate::fileview`]), so tabs keep
/// nothing past the ledger's caps (the [`ImageTab`] rule, Shady #155
/// R2-02). It follows its path's newest version.
#[derive(Clone)]
pub struct FileTab {
    pub lineage: Lineage,
    pub key: PathKey,
    /// As the call spelled it: the tab's name and the path it says.
    pub raw: Arc<str>,
    pub mode: FileMode,
    /// Opened in a tab of its own (a middle or Ctrl/Cmd click): a left
    /// click's file never takes its place.
    pub own: bool,
    /// The line it opens at (a range read's first), until it's shown.
    pub anchor: Option<u64>,
    /// Its lines selected (whole lines, first and last): the tab's while
    /// it's open; not what the tab is (never compared).
    pub sel: Option<(u64, u64)>,
}

impl FileTab {
    /// The same file: its lineage and its path.
    pub fn same(&self, o: &FileTab) -> bool {
        (&self.lineage, &self.key) == (&o.lineage, &o.key)
    }
}

impl PartialEq for FileTab {
    fn eq(&self, o: &Self) -> bool {
        (&self.lineage, &self.key, &self.raw, self.mode, self.own) == (&o.lineage, &o.key, &o.raw, o.mode, o.own)
    }
}

impl Eq for FileTab {}
