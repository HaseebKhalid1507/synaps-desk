//! The two lists' rows, as the lane gives them (§7.2): an index row, and a
//! deleted row. Each keeps every field as it came, for the views; the
//! reader reads only what its rules need.

use serde_json::Value;

/// A row of `pages.index`: one page folder.
#[derive(Clone, Debug, PartialEq)]
pub struct IndexRow {
    pub id: String,
    /// `None`: an unsupported folder whose records name no incarnation
    /// (§1.4). Matched to nothing (rule 4).
    pub inc: Option<String>,
    /// `live`, `unsupported` or `damaged`.
    pub state: String,
    /// `None` for a row that isn't live.
    pub rev: Option<u64>,
    pub raw: Value,
}

impl IndexRow {
    pub fn parse(v: &Value) -> Result<IndexRow, String> {
        let _ = v;
        Err("not built".into())
    }
}

/// A row of `pages.gone`: one deletion record.
#[derive(Clone, Debug, PartialEq)]
pub struct GoneRow {
    pub id: String,
    pub inc: String,
    pub at_ms: u64,
    pub raw: Value,
}

impl GoneRow {
    pub fn parse(v: &Value) -> Result<GoneRow, String> {
        let _ = v;
        Err("not built".into())
    }

    /// Its place in the list, newest first: `(at_ms, inc)`.
    pub fn key(&self) -> (u64, &str) {
        (self.at_ms, &self.inc)
    }
}
