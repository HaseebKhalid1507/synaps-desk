//! The provenance probe (app-control DESIGN v4.1 §4.6 "Tests", Shady #238
//! B2): an export's string comes from its declared source only. Built
//! only by CI's compile-fail step (`--features provenance-probe`), which
//! wants, at each line ending `// want <codes>`, an error of one of those
//! codes, and no other error; never in a build. It sits beside `state`'s
//! own builder, a child of `control_state`, so it sees every export type,
//! every factory and every source the builder does.

use super::{TabOut, Text};

/// A raw `String` as a `Text`, and as an export's field.
pub(super) fn raw(s: String, t: TabOut) -> (Text, TabOut) {
    let text = Text(s.clone()); // want E0423|E0603
    (text, TabOut { label: s, ..t }) // want E0308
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
