//! The provenance probe (app-control DESIGN v4.1 §4.6 "Tests"): an export
//! type can't take a raw `String`. Built only by CI's compile-fail step
//! (`--features provenance-probe`), which wants exactly these two errors
//! and nothing else; never in a build. It sits beside `state`'s own
//! builder, a child of `control_state`, so it sees every export type.

use super::{TabOut, Text};

/// error[E0423]: `Text`'s field is `text`'s own, even here.
pub(super) fn a_text_from_a_raw_string(s: String) -> Text {
    Text(s)
}

/// error[E0308]: a `String` where an export's `Text` goes.
pub(super) fn an_export_field_from_a_raw_string(s: String, t: TabOut) -> TabOut {
    TabOut { label: s, ..t }
}
