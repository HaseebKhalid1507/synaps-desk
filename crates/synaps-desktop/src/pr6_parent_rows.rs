//! SCAFFOLD (PR 6 parent red, Shady #118 B5): the names PR 6's tests read
//! from `settings_rows`, over main's own representation, for the parent
//! suite (`pr6_parent_tests.rs`). Tests only; nothing here is behaviour.

use std::collections::HashMap;
use std::sync::Arc;

/// PR 6's cuts (`settings_rows.rs`): a value shown, a value held.
pub(crate) const SHOWN_MAX: usize = 256;
pub(crate) const REFERENCE_MAX: usize = 256;

/// PR 6's `Reference::of`, made as main makes its reference: whole.
pub(crate) struct Reference;

impl Reference {
    pub(crate) fn of(path: &str, values: Result<&HashMap<String, String>, &str>) -> crate::settings::Reference {
        crate::settings::Reference { path: path.into(), values: values.map(|m| Arc::new(m.clone())).map_err(String::from) }
    }
}
