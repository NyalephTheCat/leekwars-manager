//! Re-optimisation flags: leeks whose build should be optimised again (they levelled up, or
//! the account got an item or a craft they could use), and the hook of the planner that
//! does it (`loadout.optimize`).
//!
//! The planner is the lab's (`lab-loadout`'s per-leek re-optimisation). It is plugged in
//! through [`LeekOptimizer`] so the manager does not depend on its API while it is written:
//! without one installed, `loadout.optimize` reports "planner not available yet" and keeps
//! the flags.

use std::fmt;

use manager_store::ReoptFlag;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::error::Result;
use crate::manager::Manager;

/// What a planner gets to re-optimise one leek.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ReoptContext {
    /// Account.
    pub account: String,
    /// Leek id.
    pub leek: u64,
    /// Leek name.
    pub leek_name: String,
    /// Why (the open flags' reasons).
    pub reasons: Vec<String>,
    /// The leek as its owner sees it (`leek/get-private`).
    pub leek_private: Value,
    /// The account's inventory in lab-loadout's format (`{"habs", "crystals", "items"}`).
    pub inventory: Value,
}

/// A build the planner proposes.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Reoptimized {
    /// Its name (shown in the plan).
    pub build_name: String,
    /// The build file's text (lab-loadout TOML or JSON, or an official loadout JSON), as
    /// `loadout.apply` takes it.
    pub build: String,
}

/// Plugs a per-leek build planner (the lab's) into `loadout.optimize`.
pub trait LeekOptimizer: Send + Sync + fmt::Debug {
    /// Name shown in reports.
    fn name(&self) -> &str;
    /// A better build for the leek, `None` when its build is already the best, or why it
    /// could not tell.
    fn reoptimize(&self, ctx: &ReoptContext) -> std::result::Result<Option<Reoptimized>, String>;
}

/// The message when no planner is installed.
pub const PLANNER_MISSING: &str = "planner not available yet (lab-loadout's per-leek re-optimisation is not wired in): the flag is kept";

impl Manager {
    /// The open re-optimisation flags (of one account, or every account), oldest first.
    pub fn reopt_flags(&self, account: Option<&str>) -> Result<Vec<ReoptFlag>> {
        Ok(self.store().reopt_flags(account)?)
    }

    /// Clears a leek's open re-optimisation flags (its build was optimised again, or the
    /// user decided it is fine). Returns how many were open.
    pub fn clear_reopt(&self, account: &str, leek: u64) -> Result<usize> {
        self.ensure_writable("clearing a re-optimisation flag")?;
        Ok(self.store().clear_reopt(account, leek, self.now())?)
    }

    /// Raises a re-optimisation flag (kept once per leek and reason; level-ups widen the
    /// open one). Returns whether something changed.
    pub(crate) fn flag_reopt(
        &self,
        account: &str,
        leek: u64,
        leek_name: &str,
        reason: String,
        levels: Option<(u16, u16)>,
    ) -> Result<bool> {
        if self.is_read_only() {
            return Ok(false);
        }
        Ok(self.store().flag_reopt(&ReoptFlag {
            seq: 0,
            account: account.to_owned(),
            leek,
            leek_name: leek_name.to_owned(),
            reason,
            from_level: levels.map(|l| l.0),
            to_level: levels.map(|l| l.1),
            at: self.now(),
            cleared_at: None,
        })?)
    }
}
