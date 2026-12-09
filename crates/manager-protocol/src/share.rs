//! Fight reproduction on leekwars.com: where a fight comes from, the official test fight a
//! reproduction plan ran, and the comparison of two fights (the shapes of `manager-core`'s
//! `features::share`).

use serde::{Deserialize, Serialize};
use serde_json::Value;

/// Where a fight comes from.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FightSource {
    /// A fight of the site, by id.
    Fight(u64),
    /// A fight record (`fight/get` format), as JSON text.
    Record(String),
}

/// One side of a [`FightComparison`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct FightBrief {
    /// Fight id (0 for records without one).
    pub id: u64,
    /// Seed.
    pub seed: i64,
    /// Winning team (0: draw).
    pub winner: i64,
    /// Turns.
    pub duration: Option<i64>,
    /// Actions in the log.
    pub actions: usize,
}

/// Where two fight logs part.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Divergence {
    /// Index of the first differing action.
    pub index: usize,
    /// Turn it happens in.
    pub turn: i32,
    /// The action on the first side (none: its log ended).
    pub a: Option<Value>,
    /// The action on the second side.
    pub b: Option<Value>,
}

/// Two fights compared: winner, map, leeks and logs.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct FightComparison {
    /// First fight.
    pub a: FightBrief,
    /// Second fight.
    pub b: FightBrief,
    /// Same winning team.
    pub same_winner: bool,
    /// Same obstacles and starting cells.
    pub same_map: bool,
    /// How the maps differ.
    pub map_differences: Vec<String>,
    /// How the leeks differ, by entity id.
    pub leek_differences: Vec<String>,
    /// Identical leading actions.
    pub common_actions: usize,
    /// Same log, action for action.
    pub identical: bool,
    /// The first differing action, if any.
    pub divergence: Option<Divergence>,
    /// In words.
    pub verdict: String,
}

/// A reproduction that ran: the official fight and how it compares with the source.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReproductionResult {
    /// The plan that ran it.
    pub plan_id: String,
    /// The source fight's id (0 for records without one).
    pub source_id: u64,
    /// The official test fight.
    pub fight_id: u64,
    /// Its page.
    pub url: String,
    /// Whether the site has finished generating it.
    pub finished: bool,
    /// The comparison with the source, once finished.
    pub comparison: Option<FightComparison>,
}
