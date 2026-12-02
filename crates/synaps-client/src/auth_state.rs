//! `AuthState` (`synaps auth state`): what the daemon's auth broker
//! remembers about each stored account, read from memory only (no usage
//! request, no refresh). Asked on the control connection, never an
//! attached one.
//!
//! Serde mirrors of SynapsCLI `crates/agent-core/src/core/auth/auth_state.rs`
//! and the kinds it uses from `quota_policy.rs` (origin/dev `013d1c4`),
//! field for field: the same names, the same `skip_serializing_if`, the
//! same unknown-kind fallbacks (`identity`, failure and selection kinds
//! from a newer daemon read as `Unknown`, a cooldown reason as `Other`).
//! Unknown fields are ignored. A report carries labels, kinds and times
//! only: never token material, emails, account ids or identity hashes.
//!
//! It has no usage percentages: those are the broker's `/usage/snapshot`,
//! which the daemon socket does not serve.

use serde::{Deserialize, Serialize};

/// `AUTH_STATE_SCHEMA_VERSION`: the report's JSON shape this mirror reads.
pub const AUTH_STATE_SCHEMA_VERSION: u32 = 1;

/// Which accounts to report on, and whether to clear their state first.
/// The default asks for every provider's accounts and clears nothing.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct AuthStateQuery {
    /// Canonical provider id (`anthropic`); `None`: every provider with
    /// stored accounts.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provider: Option<String>,
    /// One account label (`default` for the bare slot).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub account: Option<String>,
    /// Drop the matched accounts' in-memory state before reporting.
    #[serde(default)]
    pub clear: bool,
}

/// One broker's in-memory account state.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AuthStateReport {
    pub schema_version: u32,
    /// Answered by the running daemon's broker.
    pub live: bool,
    /// `false`: the broker has served no request yet (no automatic
    /// selection, no limit report), so nothing is recorded.
    pub broker_active: bool,
    pub generated_at_ms: u64,
    /// The credential store the accounts were listed from (a path on the
    /// daemon's machine).
    pub store: String,
    pub accounts: Vec<AccountState>,
    /// The last automatic selection per provider and model, newest first.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub selections: Vec<SelectionState>,
    /// `provider:label` of every account whose state a `clear` dropped.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub cleared: Vec<String>,
}

/// How limits follow an account.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum IdentityKind {
    /// The slot records the provider account id.
    Stable,
    /// No account id recorded: the seat identity changes when the token
    /// rotates.
    Rotating,
    /// A kind this build does not know (a newer daemon's).
    #[serde(other)]
    Unknown,
}

impl IdentityKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Stable => "stable",
            Self::Rotating => "rotating",
            Self::Unknown => "unknown",
        }
    }
}

/// One stored account and what the broker remembers about it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AccountState {
    pub provider: String,
    pub label: String,
    pub identity: IdentityKind,
    /// Access-token expiry, epoch ms; `None` when unknown.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub access_expires_ms: Option<u64>,
    /// An active cooldown of the whole account (a reported provider limit).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cooldown: Option<CooldownState>,
    /// Active cooldowns of single models: the account still serves others.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub model_cooldowns: Vec<CooldownState>,
    /// The last usage read of this account (cache hits are not reads).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_usage: Option<ObservedOutcome>,
    /// When a usage read of this account last succeeded, epoch ms.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_usage_ok_ms: Option<u64>,
    /// The last token refresh exchange for this account in the daemon.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_refresh: Option<ObservedOutcome>,
    /// A refused token refresh the broker holds.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub refresh_hold: Option<RefreshHoldState>,
}

/// A held refused refresh (`refresh_rejected` / `refresh_action_required`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RefreshHoldState {
    pub failure: ObservationFailure,
    /// When the provider refused the refresh, epoch ms.
    pub refused_at_ms: u64,
    /// When one refresh is tried again unless the stored login changes
    /// first, epoch ms.
    pub until_ms: u64,
}

/// A reported provider limit.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CooldownState {
    pub until_ms: u64,
    pub reason: CooldownReason,
    /// The model the limit covers; `None`: the whole account.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
}

/// Why an account is cooling down, as a fixed kind. A reason this build
/// does not know reads as `Other`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", from = "String")]
#[non_exhaustive]
pub enum CooldownReason {
    AnthropicQuotaExhausted,
    CodexQuotaExhausted,
    ClientReport,
    Other,
}

impl CooldownReason {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::AnthropicQuotaExhausted => "anthropic_quota_exhausted",
            Self::CodexQuotaExhausted => "codex_quota_exhausted",
            Self::ClientReport => "client_report",
            Self::Other => "other",
        }
    }
}

impl From<String> for CooldownReason {
    fn from(reason: String) -> Self {
        match reason.as_str() {
            "anthropic_quota_exhausted" => Self::AnthropicQuotaExhausted,
            "codex_quota_exhausted" => Self::CodexQuotaExhausted,
            "client_report" => Self::ClientReport,
            _ => Self::Other,
        }
    }
}

/// One observation: when it happened and, if it failed, why.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ObservedOutcome {
    pub at_ms: u64,
    /// `None`: it succeeded.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub failure: Option<ObservationFailure>,
}

/// A failed observation: its kind, and the HTTP status and `Retry-After`
/// the provider sent, when there were any.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ObservationFailure {
    pub kind: AccountFailureKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub http_status: Option<u16>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub retry_after_s: Option<u64>,
}

/// `quota_policy::AccountFailureKind`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum AccountFailureKind {
    CoolingDown,
    Exhausted,
    ModelUnavailable,
    UsageRateLimited,
    UsageTimeout,
    UsageUpstream,
    UsageTransport,
    UsageMalformed,
    UsageUnauthorized,
    RefreshTransient,
    RefreshLockBusy,
    RefreshOther,
    RefreshRejected,
    RefreshActionRequired,
    CredentialMissing,
    CredentialStore,
    AuthError,
    Unsupported,
    QuotaUnknown,
    StaleSnapshot,
    WindowUnknown,
    ModelUnknown,
    NoLimitEvidence,
    Excluded,
    NotPresent,
    InvalidLabel,
    /// A kind this build does not know (a newer daemon's).
    #[serde(other)]
    Unknown,
}

impl AccountFailureKind {
    /// The wire name (`usage_rate_limited`).
    pub fn as_str(self) -> &'static str {
        match self {
            Self::CoolingDown => "cooling_down",
            Self::Exhausted => "exhausted",
            Self::ModelUnavailable => "model_unavailable",
            Self::UsageRateLimited => "usage_rate_limited",
            Self::UsageTimeout => "usage_timeout",
            Self::UsageUpstream => "usage_upstream",
            Self::UsageTransport => "usage_transport",
            Self::UsageMalformed => "usage_malformed",
            Self::UsageUnauthorized => "usage_unauthorized",
            Self::RefreshTransient => "refresh_transient",
            Self::RefreshLockBusy => "refresh_lock_busy",
            Self::RefreshOther => "refresh_other",
            Self::RefreshRejected => "refresh_rejected",
            Self::RefreshActionRequired => "refresh_action_required",
            Self::CredentialMissing => "credential_missing",
            Self::CredentialStore => "credential_store",
            Self::AuthError => "auth_error",
            Self::Unsupported => "unsupported",
            Self::QuotaUnknown => "quota_unknown",
            Self::StaleSnapshot => "stale_snapshot",
            Self::WindowUnknown => "window_unknown",
            Self::ModelUnknown => "model_unknown",
            Self::NoLimitEvidence => "no_limit_evidence",
            Self::Excluded => "excluded",
            Self::NotPresent => "not_present",
            Self::InvalidLabel => "invalid_label",
            Self::Unknown => "unknown",
        }
    }
}

/// The last automatic selection for one provider and model.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SelectionState {
    pub provider: String,
    /// `None`: any model.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    pub at_ms: u64,
    /// The chosen account (also set when its token could not be vended).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub chosen: Option<String>,
    /// Why no account was chosen.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub failure: Option<SelectionFailure>,
    /// Why the chosen account's token could not be vended.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub vend_failure: Option<ObservationFailure>,
}

/// A failed automatic selection.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SelectionFailure {
    pub kind: SelectionFailureKind,
    #[serde(default)]
    pub accounts: Vec<AccountFailure>,
    /// Earliest future cooldown end or exhausted-window reset, epoch ms.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub earliest_reset_ms: Option<u64>,
    /// For `usage_read_failed`: when held usage reads go to the network
    /// again, epoch ms.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub usage_read_retry_ms: Option<u64>,
}

/// `quota_policy::SelectionFailureKind`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum SelectionFailureKind {
    NoCredentials,
    UsageReadFailed,
    CredentialRejected,
    AllCoolingDown,
    QuotaUnknown,
    SeatChurn,
    RemoteNoCapacity,
    ActionRequired,
    CredentialStore,
    /// A kind this build does not know (a newer daemon's).
    #[serde(other)]
    Unknown,
}

impl SelectionFailureKind {
    /// The wire name (`usage_read_failed`).
    pub fn as_str(self) -> &'static str {
        match self {
            Self::NoCredentials => "no_credentials",
            Self::UsageReadFailed => "usage_read_failed",
            Self::CredentialRejected => "credential_rejected",
            Self::AllCoolingDown => "all_cooling_down",
            Self::QuotaUnknown => "quota_unknown",
            Self::SeatChurn => "seat_churn",
            Self::RemoteNoCapacity => "remote_no_capacity",
            Self::ActionRequired => "action_required",
            Self::CredentialStore => "credential_store",
            Self::Unknown => "unknown",
        }
    }
}

/// One account's part in a failed selection.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AccountFailure {
    /// Account label (`default` for the bare slot). Never an identity.
    pub account: String,
    pub kind: AccountFailureKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub http_status: Option<u16>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub retry_after_s: Option<u64>,
    /// Cooldown end or exhausted-window reset, epoch ms, when known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub until_ms: Option<u64>,
    /// The account is cooling down, whatever `kind` says.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub cooling_down: bool,
    /// The model the cooldown covers when it covers one model only.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cooldown_model: Option<String>,
}

/// An older daemon's reply to `AuthState`: the `Error` it answers any frame
/// it cannot decode (`daemon/conn.rs` `Read::Bad`: serde's unknown-variant
/// error behind "malformed frame: "), and nothing else. The same test as
/// SynapsCLI's `socket_transport::predates_auth_state`.
pub fn predates_auth_state(message: &str) -> bool {
    message.starts_with("malformed frame: unknown variant `auth_state`")
}
