//! The provenance probe (app-control DESIGN v4.1 §4.6 "Tests", Shady #238
//! B2): an export's string comes from its declared source only. Built
//! only by CI's compile-fail step (`--features provenance-probe`), which
//! wants, at each line ending `// want <codes>`, an error of one of those
//! codes, and no other error; never in a build. It sits beside `state`'s
//! own builder, a child of `control_state`, so it sees every export type,
//! every factory and every source the builder does.

use gpui_kit::App;

use super::text::{Listed, TabRef};
use super::{TabOut, Text};
use crate::app::AppView;

/// A raw `String` as a `Text`, and as an export's field.
pub(super) fn raw(s: String, t: TabOut) -> (Text, TabOut) {
    let text = Text(s.clone()); // want E0423|E0603
    (text, TabOut { label: s, ..t }) // want E0308
}

/// Desk surfaces (§4.6's "never" rows: the composer's draft, the secret
/// input) through each factory: every one takes its source, no string.
pub(super) fn surfaces(v: &AppView, cx: &App) -> Vec<Option<Text>> {
    let draft = v.panes.cur.composer.read(cx).value();
    let secret = v.panes.cur.secret_input.read(cx).value();
    vec![
        Text::tab_chat(draft),        // want E0308
        Some(Text::tab_label(draft)), // want E0308
        Text::tab_worker(secret),     // want E0308
        Text::tab_path(draft),        // want E0308
        Text::listed_chat(draft),     // want E0308
        Text::listed_name(secret),    // want E0308
        Text::listed_title(draft),    // want E0308
        Text::listed_cwd(draft),      // want E0308
        Some(Text::theme(&draft)),    // want E0308
    ]
}

/// A source of the builder's own, made of desk text: a tab, a chat.
pub(super) fn forged(v: &AppView, cx: &App) -> (Text, Option<Text>) {
    let draft = v.panes.cur.composer.read(cx).value().to_string();
    let mut tab = v.model.tabs.iter().next().expect("a tab").clone();
    tab.label = draft.clone();
    let chat = synaps_client::SessionMeta { name: Some(draft), ..Default::default() };
    let label = Text::tab_label(TabRef(&tab)); // want E0423|E0603
    (label, Text::listed_name(Listed(&chat))) // want E0423|E0603
}

/// The string routes: gone, private, or the tests' only.
pub(super) fn strings(s: &str) -> [Option<Text>; 6] {
    [
        Some(Text::label(s)),            // want E0599
        Some(Text::path(s)),             // want E0599
        Some(Text::word(s)),             // want E0599
        Text::chat(s),                   // want E0624
        Some(Text::capped(s, 64)),       // want E0624
        Some(Text::unchecked(s.into())), // want E0599
    ]
}
