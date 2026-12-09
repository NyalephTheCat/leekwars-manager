//! Application core of the Leek Wars account manager (unofficial).
//!
//! The single place for the manager's logic: the CLI (`lw`), the local web app
//! (`manager-server`), and later the TUI and the desktop shell, call a [`Manager`] and render
//! what it returns.
//!
//! - **Accounts**: discovered from `LEEKWARS_TOKEN_<NAME>` variables and the config; API keys
//!   stay inside the manager (never serialised, logged or returned).
//! - **Account writes** go through [`Manager::plan`] → [`Manager::confirm`] (or
//!   [`Manager::submit`], which confirms at once what a pre-approval covers): a plan lists the
//!   exact calls and the changes, is hashed over the state it was computed from, expires
//!   after 15 minutes, runs at most once, and is recomputed and hash-checked before running.
//!   Read-only mode disables every write, local or remote.
//! - **Features**: accounts and leeks ([`features::leeks`]), loadouts and restats
//!   ([`Request::LoadoutApply`], [`Request::Restat`]; build rules from lab-loadout with the
//!   `lab` feature), AI sync ([`features::ai`]), inventory and market ([`features::inventory`],
//!   [`Request::MarketBuy`]), the forge ([`Request::ForgeAlter`]), fight harvest
//!   ([`features::fights`]), sessions and session-only git ([`features::session`],
//!   [`Request::GitClone`], [`Request::GitCheckout`]).
//! - **Credentials per call** ([`scope`]): an API key reaches the endpoints up to its tier
//!   (`player`, `account`); `session` endpoints use a logged-in session kept in the OS
//!   keyring ([`secrets`]).
//!
//! Unofficial: not affiliated with Leek Wars.

mod accounts;
pub mod clock;
mod error;
pub mod features;
mod manager;
pub mod plan;
pub mod scope;
pub mod secrets;

pub use accounts::AccountInfo;
pub use error::{Error, Result};
pub use features::ai::{AiHealth, AiStatus, LeekAi};
pub use features::fights::{AccountHarvest, FightLine, HarvestReport};
pub use features::forge::{AlterationLine, ComponentLine, ForgeCatalog, ForgePreview, Roll};
pub use features::inventory::{InventoryReport, MarketLine, Stack};
pub use features::leeks::{
    AccountSummary, ItemLine, LeekDetail, LeekSummary, SavedLoadoutLine, StatLine,
};
pub use features::session::SessionStatus;
pub use manager::{Manager, ManagerBuilder, Submitted};
pub use plan::{Call, Change, Cost, Currency, Outcome, Plan, Request, Risk, RiskLevel};

/// Whether builds can be applied (compiled with the `lab` feature).
pub const LAB: bool = cfg!(feature = "lab");

pub use leekwars_api::Token;
pub use manager_store::{Config, KeyScope, LogEntry, Paths, PlanState, PreApproval};
pub use zeroize::Zeroizing;
