//! Local state of the Leek Wars account manager (unofficial).
//!
//! - [`Paths`]: where the config, the database and the API cache live (the user's config and
//!   data directories, or one root directory for tests and portable setups);
//! - [`Config`]: the TOML configuration (accounts, workspace paths, API settings,
//!   pre-approved actions);
//! - [`Store`]: the SQLite database: the accounts index, plans, the local log of everything
//!   executed and the AI deployments.
//!
//! Nothing here holds a secret: API tokens stay in the environment (or the `.env` file the
//! config points at) and session tokens in the OS keyring; neither is ever written by this
//! crate.
//!
//! Synchronous on purpose (D-016): the database is local and small; async callers hold the
//! store for the duration of one short query.

mod config;
mod db;
mod paths;

pub use config::{
    AccountConfig, All, ApiConfig, Config, DailyConfig, EngineMode, FightCount, ForgeConfig,
    KeepFor, KeyScope, OptimizeConfig, OptimizeTier, PoolSource, Portion, PreApproval, Routine,
    RoutineStep, WorkspaceConfig,
};
pub use db::{
    AccountRow, DeployRow, LogEntry, LootRow, PlanRow, PlanState, QueuedFight, ReoptFlag,
    RoutineEvent, RoutineRunRow, Store,
};
pub use paths::Paths;

use std::path::PathBuf;

/// What can go wrong with local state.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum StoreError {
    /// A file could not be read or written.
    #[error("{path}: {source}")]
    Io {
        /// The file.
        path: PathBuf,
        /// Cause.
        source: std::io::Error,
    },
    /// The configuration is not valid TOML or has unknown keys.
    #[error("config {path}: {message}")]
    Config {
        /// The file.
        path: PathBuf,
        /// What is wrong.
        message: String,
    },
    /// The database failed.
    #[error("database: {0}")]
    Db(#[from] rusqlite::Error),
    /// A stored JSON value is invalid.
    #[error("stored JSON: {0}")]
    Json(#[from] serde_json::Error),
    /// No usable home directory to put the config and data in.
    #[error("no home directory: set HOME or LW_MANAGER_HOME")]
    NoHome,
}
