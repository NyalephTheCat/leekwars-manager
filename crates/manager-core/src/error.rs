use manager_store::{KeyScope, PlanState, StoreError};

use crate::scope::Scope;

/// What can go wrong in the manager. No variant ever contains a token.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum Error {
    /// The site answered with an error or could not be reached.
    #[error(transparent)]
    Api(#[from] leekwars_api::ApiError),
    /// Local state failed.
    #[error(transparent)]
    Store(#[from] StoreError),
    /// No such account (no token variable and no config table).
    #[error("unknown account `{0}`")]
    UnknownAccount(String),
    /// The account has no API key.
    #[error("account `{0}` has no API key (set LEEKWARS_TOKEN_{upper})", upper = .0.to_uppercase())]
    NoKey(String),
    /// No such leek on the account.
    #[error("account `{account}` has no leek `{leek}`")]
    UnknownLeek {
        /// Account.
        account: String,
        /// Leek id or name asked for.
        leek: String,
    },
    /// Writes are disabled (`--read-only` or `read_only = true`).
    #[error("read-only mode: {0} is a write")]
    ReadOnly(String),
    /// No such plan.
    #[error("no plan `{0}`")]
    UnknownPlan(String),
    /// The plan expired before confirmation.
    #[error("plan `{0}` expired; plan again")]
    PlanExpired(String),
    /// The plan is not pending (executed, failed, stale, discarded…).
    #[error("plan `{id}` is {state}, not pending: plans execute at most once")]
    PlanNotPending {
        /// Plan id.
        id: String,
        /// Its state.
        state: PlanState,
    },
    /// Recomputed at confirmation, the plan's inputs differ: the account changed.
    #[error(
        "plan `{id}` is stale: the account changed since it was computed (hash {planned} → {now}); nothing was sent, plan again"
    )]
    PlanStale {
        /// Plan id.
        id: String,
        /// Hash at planning.
        planned: String,
        /// Hash now.
        now: String,
    },
    /// The action cannot be done as asked (rules, means, missing items…).
    #[error("refused: {0}")]
    Refused(String),
    /// An endpoint needs more than the account's credentials allow.
    #[error("account `{account}`: {endpoint} needs {needed}; the API key is `{key}`{hint}")]
    NeedsScope {
        /// Account.
        account: String,
        /// Endpoint.
        endpoint: String,
        /// Scope it needs.
        needed: Scope,
        /// The key's tier.
        key: KeyScope,
        /// How to get there.
        hint: String,
    },
    /// No usable session for a session-scope action.
    #[error(
        "account `{0}`: no session (opt in with `session = true` in its config, then `lw session login --account {0}`)"
    )]
    NoSession(String),
    /// Session login needs the two-factor code.
    #[error("two-factor code required")]
    TwoFactorRequired,
    /// The credential store (OS keyring) failed.
    #[error("credential store: {0}")]
    Secrets(String),
    /// A build file could not be read or understood.
    #[error("build: {0}")]
    Build(String),
    /// A feature this build was compiled without.
    #[error("{what} needs the `{feature}` cargo feature")]
    FeatureDisabled {
        /// What was asked.
        what: String,
        /// The feature.
        feature: &'static str,
    },
    /// A local file could not be read or written.
    #[error("{path}: {message}")]
    Io {
        /// The path.
        path: String,
        /// What happened.
        message: String,
    },
    /// Something the workspace config must provide is missing.
    #[error("config: {0}")]
    Config(String),
}

/// Result of the manager.
pub type Result<T, E = Error> = std::result::Result<T, E>;
