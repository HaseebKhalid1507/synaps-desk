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
        let id = text(v, "id")?;
        let inc = match v.get("inc") {
            None | Some(Value::Null) => None,
            Some(Value::String(s)) if !s.is_empty() => Some(s.clone()),
            Some(i) => return Err(format!("{id}: an inc that isn't one ({i})")),
        };
        let state = text(v, "state")?;
        if !matches!(state.as_str(), "live" | "unsupported" | "damaged") {
            return Err(format!("{id}: no state {state}"));
        }
        let rev = v.get("rev").and_then(Value::as_u64);
        if state == "live" && (inc.is_none() || rev.is_none()) {
            return Err(format!("{id}: live, with no inc or no rev"));
        }
        Ok(IndexRow { id, inc, state, rev, raw: v.clone() })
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
        let id = text(v, "id")?;
        let inc = text(v, "inc")?;
        let at_ms = v.get("at_ms").and_then(Value::as_u64).ok_or_else(|| format!("{id}: no at_ms"))?;
        Ok(GoneRow { id, inc, at_ms, raw: v.clone() })
    }

    /// Its place in the list, newest first: `(at_ms, inc)`.
    pub fn key(&self) -> (u64, &str) {
        (self.at_ms, &self.inc)
    }
}

/// A field that must be a string, not empty.
fn text(v: &Value, k: &str) -> Result<String, String> {
    match v.get(k) {
        Some(Value::String(s)) if !s.is_empty() => Ok(s.clone()),
        other => Err(format!("with no {k} ({})", other.unwrap_or(&Value::Null))),
    }
}
