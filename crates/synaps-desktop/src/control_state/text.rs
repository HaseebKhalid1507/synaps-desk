//! The export's one string (app-control DESIGN v4.1 §4.6): provenance is
//! a type. A [`Text`] is made here only, each from a declared source and
//! capped: its field is this module's, so nothing else, `state`'s own
//! builder included, can make one from a raw `String`. CI's provenance
//! probe (`probe.rs`, `--features provenance-probe`) proves that the
//! compiler refuses it.

use cards_spec::control::{LABEL_MAX, PATH_MAX};
use serde::Serialize;

/// A string in an export: only these make one.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(transparent)]
pub(crate) struct Text(String);

impl Text {
    fn capped(s: &str, max: usize) -> Text {
        Text(s[..s.floor_char_boundary(max)].to_string())
    }

    /// A chat's id (daemon data).
    pub(super) fn chat(s: &str) -> Option<Text> {
        cards_spec::control::target::Chat::parse(s).map(|_| Text(s.to_string()))
    }

    /// A tab's or a chat's label, name, title or worker (daemon data).
    pub(super) fn label(s: &str) -> Text {
        Text::capped(s, LABEL_MAX)
    }

    /// A daemon-host path (`DaemonPath`: the daemon's, as the wire carried it).
    pub(super) fn path(s: &str) -> Text {
        Text::capped(s, PATH_MAX)
    }

    /// A theme's name: the app's own word.
    pub(super) fn word(s: &str) -> Text {
        Text::capped(s, 64)
    }

    /// Tests: a string past every cap, to fill `state`'s room.
    #[cfg(test)]
    pub(super) fn unchecked(s: String) -> Text {
        Text(s)
    }
}

#[cfg(test)]
mod tests {
    use cards_spec::control::LABEL_MAX;

    use super::Text;

    /// Capped on a character's boundary; a chat is the wire's or nothing.
    #[test]
    fn texts_are_capped_and_named() {
        assert_eq!(Text::capped("ééé", 5).0, "éé");
        assert_eq!(Text::capped("ééé", 4).0, "éé");
        assert_eq!(Text::capped("ééé", 3).0, "é");
        assert_eq!(Text::capped("abc", 9).0, "abc");
        assert_eq!(Text::label(&"x".repeat(LABEL_MAX + 5)).0.len(), LABEL_MAX);
        assert_eq!(Text::path(&"p".repeat(cards_spec::control::PATH_MAX + 5)).0.len(), cards_spec::control::PATH_MAX);
        assert_eq!(Text::word(&"w".repeat(70)).0.len(), 64);
        assert_eq!(Text::chat("20261101-000000-0001"), Some(Text("20261101-000000-0001".into())));
        assert_eq!(Text::chat("a b"), None);
    }
}
