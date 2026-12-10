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
//! - **Daily automation**: garden fights ([`Request::GardenFight`], opponents chosen at
//!   execution by an [`OpponentPolicy`]; a level-up stops a leek's fights and flags it for
//!   re-optimisation), boss fights ([`Request::GardenBoss`], started only when the
//!   estimated odds — a [`BossPredictor`] or the account's recorded boss fights — are high
//!   enough), loot and what it unlocks ([`features::loot`]), the re-optimisation of flagged
//!   leeks ([`features::reopt`]: the lab's per-leek planner, its answer a plan with its
//!   evidence), tournament and battle royale registrations
//!   ([`Request::TournamentRegister`], [`Request::BrRegister`]), what is left today
//!   ([`Manager::daily_status`]), and [`routine`]s from the config run through plans under
//!   the pre-approvals.
//! - **Fight reproduction** ([`features::share`]): a fight as an official test fight
//!   ([`Request::FightReproduce`]: test leeks, scenario with the seed, the run), what cannot be
//!   expressed, the official link and the comparison with the source.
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
pub mod routine;
pub mod scope;
pub mod secrets;

pub use accounts::AccountInfo;
pub use error::{Error, Result};
pub use features::ai::{AiHealth, AiStatus, LeekAi};
#[cfg(feature = "lab")]
pub use features::boss::SimBossPredictor;
pub use features::boss::{
    Boss, BossChoice, BossEstimate, BossLeek, BossOptions, BossPredictor, BossRecord,
};
pub use features::fights::{AccountHarvest, FightLine, HarvestReport};
pub use features::forge::{AlterationLine, ComponentLine, ForgeCatalog, ForgePreview, Roll};
pub use features::garden::{
    CompositionDaily, DailyStatus, FightTarget, LeekDaily, Opponent, OpponentPolicy,
    OpponentPredictor, Pacing, ReoptLine,
};
pub use features::inventory::{InventoryReport, MarketLine, Stack};
pub use features::leeks::{
    AccountSummary, ItemLine, LeekDetail, LeekSummary, SavedLoadoutLine, StatLine,
};
pub use features::loot::{LootLine, Possessions, Unlock};
#[cfg(feature = "lab")]
pub use features::optimize::LabOptimizer;
pub use features::reopt::{
    AiCode, Evidence, FightContext, LeekOptimizer, Optimization, ProposalLine, ProposedChange,
    ReoptContext, Reoptimized, TypeEvidence,
};
pub use features::session::SessionStatus;
pub use features::share::{
    FightComparison, FightSource, Issue, IssueLevel, ReproduceOptions, Reproduction,
    ReproductionResult,
};
pub use features::tournament::Entrant;
pub use manager::{Manager, ManagerBuilder, Submitted};
pub use plan::{Call, Change, Cost, Currency, Outcome, Plan, Request, Risk, RiskLevel};

/// Whether builds can be applied (compiled with the `lab` feature).
pub const LAB: bool = cfg!(feature = "lab");

pub use leekwars_api::Token;
pub use manager_store::{
    Config, KeyScope, LogEntry, OptimizeConfig, OptimizeTier, Paths, PlanState, PreApproval,
    ReoptFlag,
};
pub use zeroize::Zeroizing;
