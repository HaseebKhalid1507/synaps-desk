//! The export's one string (app-control DESIGN v4.1 §4.6): provenance is
//! a type. A [`Text`] is made here only, and only from a declared source
//! as the window holds it (Shady #238 B2): a tab of a pane's strip
//! ([`TabRef`]: its chat, label, worker, file path), a chat of the
//! daemon's list ([`Listed`]: its id, name, title, cwd), the theme in
//! force (the app's own word). Each source is a borrow minted here from
//! the window's own model, and its field is this module's: nothing
//! outside makes one from anything else, a tab or a chat it built itself
//! included. No factory takes a string. So `state`'s builder can't make a
//! `Text` of a draft, a secret, a query or any desk-local string, through
//! a factory or around one. CI's provenance probe (`probe.rs`,
//! `--features provenance-probe`) proves that the compiler refuses each
//! route.

use cards_spec::control::{LABEL_MAX, PATH_MAX};
use gpui_kit::App;
use serde::Serialize;
use synaps_client::SessionMeta;

use crate::app::AppView;
use crate::pane::Pane;
use crate::tabs::{Tab, Tabs};

/// A string in an export: only these make one.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(transparent)]
pub(crate) struct Text(String);

/// A tab in an open pane's strip, as the window holds it (daemon data).
#[derive(Clone, Copy)]
pub(super) struct TabRef<'a>(&'a Tab);

/// An open pane's strip, as the window holds it: each of its tabs read
/// only when asked for by its place (app-control D2's 8a: `state` reads
/// only those its room could keep).
#[derive(Clone, Copy)]
pub(super) struct Strip<'a>(&'a Tabs);

impl<'a> Strip<'a> {
    /// Pane `p`'s, of window `v`.
    pub(super) fn of(v: &'a AppView, p: &'a Pane) -> Strip<'a> {
        Strip(v.tabs_of(p))
    }

    pub(super) fn len(self) -> usize {
        self.0.len()
    }

    /// Where its current tab is (the one the composer types for).
    pub(super) fn current(self) -> Option<usize> {
        self.0.current_index()
    }

    /// Its tab at place `i`, in its order.
    pub(super) fn tab(self, i: usize) -> Option<TabRef<'a>> {
        self.0.get(i).map(TabRef)
    }
}

impl std::ops::Deref for TabRef<'_> {
    type Target = Tab;

    fn deref(&self) -> &Tab {
        self.0
    }
}

/// A chat in the daemon's list, as the window holds it (daemon data).
#[derive(Clone, Copy)]
pub(super) struct Listed<'a>(&'a SessionMeta);

impl<'a> Listed<'a> {
    /// The daemon's chat list, in its order.
    pub(super) fn all(v: &'a AppView) -> Vec<Listed<'a>> {
        v.model.sessions.iter().map(Listed).collect()
    }

    /// Tests: a list of the test's own.
    #[cfg(test)]
    pub(super) fn unchecked(s: &'a SessionMeta) -> Listed<'a> {
        Listed(s)
    }
}

impl std::ops::Deref for Listed<'_> {
    type Target = SessionMeta;

    fn deref(&self) -> &SessionMeta {
        self.0
    }
}

impl Text {
    fn capped(s: &str, max: usize) -> Text {
        Text(s[..s.floor_char_boundary(max)].to_string())
    }

    /// A chat's id, if the wire can name it.
    fn chat(s: &str) -> Option<Text> {
        cards_spec::control::target::Chat::parse(s).map(|_| Text(s.to_string()))
    }

    /// The chat tab `t` shows.
    pub(super) fn tab_chat(t: TabRef<'_>) -> Option<Text> {
        t.0.session.as_deref().and_then(Text::chat)
    }

    /// Tab `t`'s label: its chat's name or title, its file's, its view's.
    pub(super) fn tab_label(t: TabRef<'_>) -> Text {
        Text::capped(&t.0.label, LABEL_MAX)
    }

    /// The worker tab `t` watches: its name.
    pub(super) fn tab_worker(t: TabRef<'_>) -> Option<Text> {
        t.0.worker.as_ref().map(|w| Text::capped(&w.name, LABEL_MAX))
    }

    /// File tab `t`'s path (`DaemonPath`: the daemon host's, as the wire
    /// carried it); a document's tab has none.
    pub(super) fn tab_path(t: TabRef<'_>) -> Option<Text> {
        t.0.file.as_ref().and_then(|f| f.path()).map(|k| Text::capped(k.as_str(), PATH_MAX))
    }

    /// Listed chat `s`'s id, if the wire can name it.
    pub(super) fn listed_chat(s: Listed<'_>) -> Option<Text> {
        Text::chat(&s.0.id)
    }

    /// Listed chat `s`'s name.
    pub(super) fn listed_name(s: Listed<'_>) -> Option<Text> {
        s.0.name.as_deref().map(|n| Text::capped(n, LABEL_MAX))
    }

    /// Listed chat `s`'s title.
    pub(super) fn listed_title(s: Listed<'_>) -> Option<Text> {
        s.0.title.as_deref().map(|n| Text::capped(n, LABEL_MAX))
    }

    /// Listed chat `s`'s cwd (`DaemonPath`).
    pub(super) fn listed_cwd(s: Listed<'_>) -> Option<Text> {
        s.0.cwd.as_deref().map(|c| Text::capped(c, PATH_MAX))
    }

    /// The theme in force: its name, the app's own word.
    pub(super) fn theme(cx: &App) -> Text {
        Text::capped(&cx.global::<crate::theme::Scheme>().choice.theme, 64)
    }

    /// The heap it holds, bytes: its string's room.
    pub(super) fn heap(&self) -> usize {
        self.0.capacity()
    }

    /// Tests: a string past every cap, to fill `state`'s room.
    #[cfg(test)]
    pub(super) fn unchecked(s: String) -> Text {
        Text(s)
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use cards_spec::control::{LABEL_MAX, PATH_MAX};
    use serde_json::{Value, json};
    use synaps_client::SessionMeta;

    use super::{Listed, TabRef, Text};
    use crate::tabs::{FileMode, FileTab, Kind, Tab, Target, WorkerRef};
    use crate::wirefiles::{Lineage, PathKey};

    const CHAT: &str = "20261101-000000-0001";

    fn said(t: Option<Text>) -> Value {
        serde_json::to_value(t).unwrap()
    }

    /// A tab as a strip holds one: `session`, `label`, a worker, a file.
    fn tab(session: Option<&str>, label: String, worker: Option<String>, path: Option<&str>) -> Tab {
        let file = path.map(|p| FileTab {
            lineage: Lineage { endpoint: "e".into(), session: CHAT.into(), history_gen: 0 },
            target: Target::Path(PathKey::new("/w", p)),
            raw: Arc::from(p),
            mode: FileMode::Source,
            own: false,
            anchor: None,
            col: None,
            sel: None,
        });
        Tab {
            id: 7,
            kind: if path.is_some() { Kind::File } else { Kind::Session },
            session: session.map(str::to_string),
            label,
            journal: None,
            cwd: None,
            worker: worker.map(|n| WorkerRef::new(CHAT, "w1", &n)),
            image: None,
            file,
            watching: None,
        }
    }

    /// Capped on a character's boundary.
    #[test]
    fn texts_are_capped_on_a_characters_boundary() {
        assert_eq!(Text::capped("ééé", 5).0, "éé");
        assert_eq!(Text::capped("ééé", 4).0, "éé");
        assert_eq!(Text::capped("ééé", 3).0, "é");
        assert_eq!(Text::capped("abc", 9).0, "abc");
    }

    /// Each of a tab's routes says the tab's own string, capped; a chat
    /// is the wire's or nothing; what a tab hasn't, none.
    #[test]
    fn a_tab_says_its_own_chat_label_worker_and_path() {
        let long = "l".repeat(LABEL_MAX + 5);
        let t = tab(Some(CHAT), long.clone(), Some("w".repeat(LABEL_MAX + 1)), Some("/w/src/a.rs"));
        let r = TabRef(&t);
        assert_eq!(said(Text::tab_chat(r)), json!(CHAT));
        assert_eq!(said(Some(Text::tab_label(r))), json!(long[..LABEL_MAX]));
        assert_eq!(said(Text::tab_worker(r)), json!("w".repeat(LABEL_MAX)));
        assert_eq!(said(Text::tab_path(r)), json!("/w/src/a.rs"));
        let deep = format!("/{}", "p".repeat(PATH_MAX + 5));
        let t = tab(Some("a b"), "x".into(), None, Some(&deep));
        let r = TabRef(&t);
        assert_eq!((said(Text::tab_chat(r)), said(Text::tab_worker(r))), (Value::Null, Value::Null), "no chat the wire names, no worker");
        assert_eq!(Text::tab_path(r).map(|p| p.0.len()), Some(PATH_MAX));
        let t = tab(None, "Settings".into(), None, None);
        assert_eq!((said(Text::tab_chat(TabRef(&t))), said(Text::tab_path(TabRef(&t)))), (Value::Null, Value::Null), "a view's");
    }

    /// Each of a listed chat's routes says the list's own string, capped.
    #[test]
    fn a_listed_chat_says_its_own_id_name_title_and_cwd() {
        let s = SessionMeta {
            id: CHAT.into(),
            name: Some("n".repeat(LABEL_MAX + 1)),
            title: Some("A title".into()),
            cwd: Some(format!("/{}", "c".repeat(PATH_MAX))),
            ..Default::default()
        };
        let l = Listed::unchecked(&s);
        assert_eq!(said(Text::listed_chat(l)), json!(CHAT));
        assert_eq!(said(Text::listed_name(l)), json!("n".repeat(LABEL_MAX)));
        assert_eq!(said(Text::listed_title(l)), json!("A title"));
        assert_eq!(Text::listed_cwd(l).map(|c| c.0.len()), Some(PATH_MAX));
        let bare = SessionMeta { id: "not a chat".into(), ..Default::default() };
        let l = Listed::unchecked(&bare);
        assert_eq!([Text::listed_chat(l), Text::listed_name(l), Text::listed_title(l), Text::listed_cwd(l)], [None, None, None, None]);
    }
}
