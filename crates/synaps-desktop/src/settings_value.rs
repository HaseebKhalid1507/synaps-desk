//! Typed values: normalise, then validate per scope, then encode
//! (settings-overhaul PLAN v3.2 §2.6). PR 8 brings the Daemon side; the
//! Session side and Make default come with PR 10.
//!
//! **Daemon** (synaps-dash's `POST /api/config`):
//! 1. **Normalise** the pick or the typed text: trimmed; empty is the key
//!    unset, and so are `auto` where the dash has no `auto` (`cache_ttl`,
//!    `context_window`) and, for `compaction_model`, `match` on 0.13.0 and
//!    later (unset is `match`) or `default` before it. The two on/off keys
//!    the dash takes as booleans go as `true` / `false`.
//! 2. **Validate** with the dash's own rules: [`settings::check`], unchanged,
//!    on what was typed. An unset needs none.
//! 3. **Encode**: the dash's JSON string, or `null` for the key unset.
//!
//! One scope's validator is never another's.

use crate::settings;

/// A daemon value, normalised.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Daemon {
    /// The key unset: the line removed, the default in force.
    Unset,
    /// What the dash is sent, as it writes it.
    Value(String),
}

/// Step 1 for daemon key `key` on a daemon of `version`.
pub(crate) fn daemon_normalise(key: &str, input: &str, version: &str) -> Daemon {
    let new = crate::settings_effect::from_0_13(version) == Some(true);
    match (key, input.trim()) {
        ("compaction_model", "match") if new => Daemon::Unset,
        ("compaction_model", "default") if !new => Daemon::Unset,
        // Empty, `auto` and the booleans as [`settings::to_dash`] maps them.
        _ => settings::to_dash(key, input).map_or(Daemon::Unset, Daemon::Value),
    }
}

/// Step 2: the dash's refusal of what was typed, in its words, or none.
pub(crate) fn daemon_check(key: &str, input: &str, v: &Daemon) -> Option<String> {
    match v {
        Daemon::Unset => None,
        Daemon::Value(_) => settings::check(key, input),
    }
}

/// Step 3: the body's value (`None`: `null`).
pub(crate) fn daemon_encode(v: Daemon) -> Option<String> {
    match v {
        Daemon::Unset => None,
        Daemon::Value(s) => Some(s),
    }
}

/// The three steps: what to post for `input`, or the refusal.
pub(crate) fn daemon(key: &str, input: &str, version: &str) -> Result<Option<String>, String> {
    let v = daemon_normalise(key, input, version);
    match daemon_check(key, input, &v) {
        Some(why) => Err(why),
        None => Ok(daemon_encode(v)),
    }
}

/// The exact line daemon key `key` holding `raw` writes (PLAN §1.6.2), and
/// whether it is a removal (the key unset: the line struck through, "removes
/// the line"). Booleans read as the dash writes them (`false`).
pub(crate) fn daemon_line(key: &str, raw: Option<&str>) -> (String, bool) {
    match raw.map(str::trim).filter(|v| !v.is_empty()) {
        Some(v) => (format!("{key} = {v}"), false),
        None => (format!("{key} = {}", settings::shown(key, None)), true),
    }
}

/// What a removal's line says beside it.
pub(crate) const REMOVES: &str = "removes the line";

#[cfg(test)]
mod tests {
    use super::*;

    const NEW: &str = "0.13.0";
    const OLD: &str = "0.12.4";

    #[test]
    fn unset_words_by_key_and_version() {
        assert_eq!(daemon("cache_ttl", "auto", NEW), Ok(None), "auto: the key unset");
        assert_eq!(daemon("context_window", " auto ", OLD), Ok(None));
        assert_eq!(daemon("cache_ttl", "", NEW), Ok(None), "empty unsets");
        assert_eq!(daemon("compaction_model", "match", NEW), Ok(None), "0.13.0: match is unset");
        assert_eq!(daemon("compaction_model", "default", OLD), Ok(None), "before: default is");
        assert_eq!(daemon("compaction_model", "default", ""), Ok(None), "unknown: as before");
        for (word, v) in [("match", OLD), ("match", ""), ("default", NEW), ("auto", NEW), ("provider-small", NEW)] {
            assert_eq!(
                daemon("compaction_model", word, v),
                Err(format!("compaction_model: expected provider/model, got {word:?}")),
                "{word} on {v:?}: the dash's refusal"
            );
        }
        assert_eq!(daemon("compaction_model", "anthropic/claude-haiku-5-5", NEW), Ok(Some("anthropic/claude-haiku-5-5".into())));
    }

    #[test]
    fn booleans_and_numbers_as_the_dash_takes_them() {
        assert_eq!(daemon("progressive_tool_disclosure", "off", NEW), Ok(Some("false".into())));
        assert_eq!(daemon("events.auto_turn", "on", NEW), Ok(Some("true".into())));
        assert_eq!(daemon("startup.quick_start", "on", NEW), Ok(Some("on".into())), "not a boolean to the dash");
        assert_eq!(daemon("bash_timeout", "120", NEW), Ok(Some("120".into())));
        assert_eq!(daemon("bash_timeout", "99999", NEW), Err("bash_timeout: expected 1 to 3600, got 99999".into()));
        assert_eq!(daemon("thinking", "auto", NEW).map_err(|_| ()), Err(()), "auto is no unset for thinking");
    }

    #[test]
    fn lines_as_written() {
        assert_eq!(daemon_line("cache_ttl", Some("hybrid")), ("cache_ttl = hybrid".into(), false));
        assert_eq!(daemon_line("progressive_tool_disclosure", Some("false")), ("progressive_tool_disclosure = false".into(), false));
        assert_eq!(daemon_line("cache_ttl", None), ("cache_ttl = auto".into(), true), "a removal");
        assert_eq!(daemon_line("api_retries", Some("  ")), ("api_retries = default".into(), true));
    }

    #[test]
    fn every_default_is_a_dash_key_and_takes_its_own_check() {
        for (key, v, at) in &settings::DEFAULTS {
            assert!(settings::is_config(key), "{key}: a key synaps-dash writes");
            assert!(!at.is_empty(), "{key}: its provenance");
            if !matches!(*key, "cache_ttl" | "context_window") {
                assert_eq!(settings::check(key, v), None, "{key} = {v}: a value the dash takes");
            }
        }
        assert_eq!(settings::baseline("model", NEW), settings::Baseline::Unknown);
        assert_eq!(settings::baseline("compaction_model", NEW), settings::Baseline::Unset("match"));
        assert_eq!(settings::baseline("compaction_model", OLD), settings::Baseline::Unknown);
        assert_eq!(settings::default_words("bash_timeout", settings::baseline("bash_timeout", NEW)), "default 30 s");
        assert_eq!(settings::default_words("cache_ttl", settings::baseline("cache_ttl", OLD)), "default auto (unset)");
        assert_eq!(settings::default_words("max_tool_output", settings::baseline("max_tool_output", NEW)), "default 30000 bytes");
    }
}
