//! What only the API has: the server's status, the dashboard, request bodies, the
//! authentication exchange and errors.

use std::fmt;

use serde::{Deserialize, Serialize};

use crate::model::{AccountInfo, AccountSummary, AiHealth};

/// Header carrying the per-process API key on every `/api` call (except the exchange).
pub const KEY_HEADER: &str = "x-lw-key";

/// Fragment parameter of the launch URL holding the one-time launch token
/// (`http://127.0.0.1:<port>/#launch=<token>`). A fragment is never sent to a server.
pub const LAUNCH_FRAGMENT: &str = "launch";

/// What the server runs with.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ServerStatus {
    /// Version of the server.
    pub version: String,
    /// Whether every write is disabled (plans are dry runs, confirmations refused).
    pub read_only: bool,
    /// Whether builds can be applied (the `lab` feature).
    pub builds: bool,
    /// The accounts (no secret).
    pub accounts: Vec<AccountInfo>,
    /// The deployed AI folder (`[workspace] ai_folder`).
    pub ai_folder: Option<String>,
    /// Whether a local AI tree is configured (`[workspace] ai_dir`).
    pub ai_dir: bool,
    /// Whether a fight corpus is configured (`[workspace] fights_dir`).
    pub fights_dir: bool,
    /// The forge's break cap (percent).
    pub max_break_percent: u32,
    /// Server time (Unix seconds), to show plan expiry.
    pub now: i64,
}

/// One account on the dashboard. A failing account does not fail the dashboard.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DashboardAccount {
    /// The account.
    pub info: AccountInfo,
    /// Farmer, habs, crystals, leeks.
    pub summary: Option<AccountSummary>,
    /// AI deployment health (when a folder is configured).
    pub health: Option<AiHealth>,
    /// What went wrong reading it, if anything.
    pub error: Option<String>,
}

/// Every account at a glance.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Dashboard {
    /// Whether every write is disabled.
    pub read_only: bool,
    /// The deployed AI folder, if configured.
    pub ai_folder: Option<String>,
    /// The accounts, in name order.
    pub accounts: Vec<DashboardAccount>,
}

/// Body of the launch-token exchange.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExchangeRequest {
    /// The one-time launch token from the launch URL's fragment.
    pub token: String,
}

impl fmt::Debug for ExchangeRequest {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("ExchangeRequest { token: <redacted> }")
    }
}

/// Answer of the launch-token exchange: the per-process API key, sent once.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExchangeResponse {
    /// The key to send in [`KEY_HEADER`].
    pub key: String,
}

impl fmt::Debug for ExchangeResponse {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("ExchangeResponse { key: <redacted> }")
    }
}

/// Session login: sent to the local server only, which forwards it to the site once and keeps
/// the session token in the OS keyring. The password is never stored or returned.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LoginRequest {
    /// Login name (default: the account's configured `login`).
    #[serde(default)]
    pub login: Option<String>,
    /// Password.
    pub password: String,
    /// Two-factor code, for accounts with 2FA (asked after a first attempt).
    #[serde(default)]
    pub code: Option<String>,
}

impl fmt::Debug for LoginRequest {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("LoginRequest")
            .field("login", &self.login)
            .field("password", &"<redacted>")
            .field("code", &self.code.as_ref().map(|_| "<redacted>"))
            .finish()
    }
}

/// Body of a forge preview.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ForgePreviewRequest {
    /// Inventory id of the component instance.
    pub component: u64,
    /// (alteration id, count).
    pub alterations: Vec<(u16, u32)>,
}

/// Body of a fight harvest (into the configured corpus).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct HarvestRequest {
    /// Accounts (empty: every account with a key).
    #[serde(default)]
    pub accounts: Vec<String>,
    /// Fights fetched at most.
    pub limit: usize,
}

/// Kind of an API error.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ErrorKind {
    /// The request is malformed.
    BadRequest,
    /// No or wrong API key, or a used launch token.
    Unauthorized,
    /// Refused by the server's checks (Host, Origin, cross-site request).
    Forbidden,
    /// No such account, leek or plan.
    NotFound,
    /// The plan is not pending, expired or stale.
    Conflict,
    /// The action cannot be done as asked (rules, means, credentials, odds…).
    Refused,
    /// Writes are disabled.
    ReadOnly,
    /// A session login needs the two-factor code.
    TwoFactorRequired,
    /// The site answered with an error or could not be reached.
    Upstream,
    /// Something failed locally.
    Internal,
}

/// An API error (never holds a credential).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ApiError {
    /// Kind.
    pub kind: ErrorKind,
    /// In words.
    pub message: String,
}

impl fmt::Display for ApiError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for ApiError {}
