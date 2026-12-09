//! Daily automation: garden fights, tournament and battle royale registrations, routines.
//! The JSON shapes of `manager-core`'s `features::garden`, `features::tournament` and
//! `routine` values.

use std::fmt;

use serde::{Deserialize, Serialize};

/// Who fights in a garden fight.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum FightTarget {
    /// One leek (solo fight).
    Solo {
        /// Leek id.
        leek: u64,
    },
    /// Every leek of the farmer (farmer fight).
    Farmer,
    /// A team composition (team fight).
    Team {
        /// Composition id.
        composition: u64,
    },
}

impl FightTarget {
    /// `solo`, `farmer` or `team`.
    pub fn kind(&self) -> &'static str {
        match self {
            FightTarget::Solo { .. } => "solo",
            FightTarget::Farmer => "farmer",
            FightTarget::Team { .. } => "team",
        }
    }
}

/// How the opponent of each garden fight is chosen.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OpponentPolicy {
    /// The offered opponent with the lowest talent.
    #[default]
    Weakest,
    /// The first opponent the site offers.
    Suggested,
    /// The offered opponent with the highest talent.
    Strongest,
    /// The installed predictor's best odds.
    Predictor,
    /// The site's batch endpoints (LW+; by 5, 10 or 20).
    Batch,
    /// Any offered opponent, at random.
    Random,
}

impl OpponentPolicy {
    /// Every policy.
    pub const ALL: [OpponentPolicy; 6] = [
        OpponentPolicy::Weakest,
        OpponentPolicy::Suggested,
        OpponentPolicy::Strongest,
        OpponentPolicy::Random,
        OpponentPolicy::Predictor,
        OpponentPolicy::Batch,
    ];

    /// The JSON name.
    pub fn as_str(self) -> &'static str {
        match self {
            OpponentPolicy::Weakest => "weakest",
            OpponentPolicy::Suggested => "suggested",
            OpponentPolicy::Strongest => "strongest",
            OpponentPolicy::Predictor => "predictor",
            OpponentPolicy::Batch => "batch",
            OpponentPolicy::Random => "random",
        }
    }
}

impl fmt::Display for OpponentPolicy {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// How a plan of garden fights paces its fights.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Pacing {
    /// Each fight is generated before the next one starts.
    #[default]
    Wait,
    /// The next fight starts as soon as the site accepts it.
    Fast,
}

impl Pacing {
    /// Both pacings.
    pub const ALL: [Pacing; 2] = [Pacing::Wait, Pacing::Fast];

    /// The JSON name.
    pub fn as_str(self) -> &'static str {
        match self {
            Pacing::Wait => "wait",
            Pacing::Fast => "fast",
        }
    }
}

/// What registers to a tournament.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Entrant {
    /// A leek (solo tournament).
    Leek {
        /// Leek id.
        leek: u64,
    },
    /// The farmer (farmer tournament).
    Farmer,
    /// A team composition (team tournament).
    Team {
        /// Composition id.
        composition: u64,
    },
}

/// An opponent the garden offers.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Opponent {
    /// Leek, farmer or composition id.
    pub id: u64,
    /// Name.
    pub name: String,
    /// Level (total level for farmers and compositions).
    pub level: Option<u32>,
    /// Talent.
    pub talent: i64,
    /// Total power (compositions).
    pub power: Option<u64>,
    /// Leeks (farmers and compositions).
    pub leek_count: Option<u32>,
    /// The site's `fights` count for this opponent.
    pub fights: Option<u32>,
}

/// A team composition of the account.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CompositionDaily {
    /// Composition id.
    pub id: u64,
    /// Name.
    pub name: String,
    /// Team name.
    pub team_name: String,
    /// Team fights left today.
    pub fights: u32,
    /// Talent.
    pub talent: i64,
    /// Level.
    pub level: u32,
    /// Registered to the team tournament.
    pub tournament: bool,
}

/// A leek's registrations.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct LeekDaily {
    /// Leek id.
    pub id: u64,
    /// Name.
    pub name: String,
    /// Level.
    pub level: u16,
    /// Talent.
    pub talent: i32,
    /// Registered to the solo tournament.
    pub tournament: Option<bool>,
    /// Registered to the automatic battle royale.
    pub auto_br: Option<bool>,
}

/// An account's day: fights left and registrations.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DailyStatus {
    /// Account.
    pub account: String,
    /// Farmer id.
    pub farmer_id: u64,
    /// Garden fights left today (solo and farmer fights).
    pub fights: u32,
    /// Daily garden fights.
    pub max_fights: u32,
    /// Team fights left.
    pub team_fights: u32,
    /// Daily team fights.
    pub max_team_fights: u32,
    /// Battle royale fights left.
    pub br_fights: u32,
    /// Daily battle royale fights.
    pub max_br_fights: u32,
    /// Farmer fights are open.
    pub farmer_fights_enabled: bool,
    /// Team fights are open.
    pub team_fights_enabled: bool,
    /// The battle royale is open.
    pub br_enabled: bool,
    /// Tournaments are open.
    pub tournaments_enabled: bool,
    /// LW+ (batch fights).
    pub lwplus: bool,
    /// The farmer is registered to the farmer tournament.
    pub farmer_tournament: Option<bool>,
    /// Leeks.
    pub leeks: Vec<LeekDaily>,
    /// Team compositions.
    pub compositions: Vec<CompositionDaily>,
    /// Leeks flagged for re-optimisation, oldest first.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub reopt: Vec<ReoptLine>,
    /// What the possessions gained today over the manager's fight plans.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub loot_today: Vec<LootLine>,
    /// What today's fights dropped, from their reports.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub drops_today: Vec<LootLine>,
}

/// A leek flagged for re-optimisation (it levelled up, or got an item or a craft it could
/// use).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReoptLine {
    /// Leek id.
    pub leek: u64,
    /// Leek name.
    pub leek_name: String,
    /// Why.
    pub reason: String,
    /// Since when (Unix seconds).
    pub at: i64,
    /// What the last re-optimisation found (the flag stays open), if it ran.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
}

/// Items gained (or spent) by an account.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct LootLine {
    /// Account.
    pub account: String,
    /// Template.
    pub template: i32,
    /// Name.
    pub name: String,
    /// Copies (negative: spent).
    pub quantity: i64,
}

impl LootLine {
    /// `name +2 · other −1`.
    pub fn text(lines: &[LootLine]) -> String {
        lines
            .iter()
            .map(|l| format!("{} {:+}", l.name, l.quantity))
            .collect::<Vec<_>>()
            .join(" · ")
    }
}

/// Something new a leek could use.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Unlock {
    /// Account.
    pub account: String,
    /// Leek id.
    pub leek: u64,
    /// Leek name.
    pub leek_name: String,
    /// What.
    pub reason: String,
}

/// A leek that levelled up in a fight of a run.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct LevelUp {
    /// Account.
    pub account: String,
    /// Leek id.
    pub leek: u64,
    /// Leek name.
    pub name: String,
    /// Level before.
    pub from: u16,
    /// Level after.
    pub to: u16,
}

/// How a routine is run (body of `POST /api/routines/{name}/run`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct RunOptions {
    /// Compute the plans without storing or sending anything.
    #[serde(default)]
    pub dry_run: bool,
    /// Plan only what a pre-approval covers.
    #[serde(default)]
    pub unattended: bool,
    /// Ignore what already ran today.
    #[serde(default)]
    pub force: bool,
}

/// What became of an item of a routine step.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ItemState {
    /// Planned and run under a pre-approval.
    Executed,
    /// Run under a pre-approval; a call failed.
    Failed,
    /// Planned and waiting for confirmation.
    Pending,
    /// Dry run: covered by a pre-approval.
    WouldRun,
    /// Not covered by a pre-approval.
    NeedsApproval,
    /// Nothing to do.
    Nothing,
    /// Already done today.
    Done,
    /// Refused at planning.
    Refused,
    /// Something failed.
    Error,
    /// Fights harvested.
    Harvested,
}

impl ItemState {
    /// The JSON name.
    pub fn as_str(self) -> &'static str {
        match self {
            ItemState::Executed => "executed",
            ItemState::Failed => "failed",
            ItemState::Pending => "pending",
            ItemState::WouldRun => "would_run",
            ItemState::NeedsApproval => "needs_approval",
            ItemState::Nothing => "nothing",
            ItemState::Done => "done",
            ItemState::Refused => "refused",
            ItemState::Error => "error",
            ItemState::Harvested => "harvested",
        }
    }
}

/// One item of a step.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ItemReport {
    /// Key (step index and what it acts on).
    pub item: String,
    /// Account, if any.
    pub account: Option<String>,
    /// What it does.
    pub title: String,
    /// What became of it.
    pub state: ItemState,
    /// The plan, if one was made.
    pub plan_id: Option<String>,
    /// The pre-approval covering it.
    pub preapproval: Option<String>,
    /// Garden fights started (or that would start).
    pub fights: u32,
    /// Details.
    pub message: Option<String>,
}

/// One step of a run.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct StepReport {
    /// Index in the routine.
    pub index: usize,
    /// Action.
    pub action: String,
    /// Label.
    pub label: String,
    /// Its items.
    pub items: Vec<ItemReport>,
    /// What went wrong before any item.
    pub error: Option<String>,
    /// Garden steps: how each account's fights were shared out.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub distributions: Vec<Distribution>,
}

/// Fights of one kind for one fighter, in a [`Distribution`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Share {
    /// `solo`, `farmer` or `team`.
    pub kind: String,
    /// The leek, farmer or composition.
    pub name: String,
    /// Its level (leeks).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub level: Option<u16>,
    /// Fights to start.
    pub fights: u32,
}

/// How a garden step shares out one account's fights.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Distribution {
    /// Account.
    pub account: String,
    /// The behavior or the step's target.
    pub behavior: String,
    /// Solo and farmer fights left on the site.
    pub fights_left: u32,
    /// Of which kept unspent.
    pub keep: u32,
    /// Of which reserved for the battle royale and boss fights.
    #[serde(default)]
    pub reserved: u32,
    /// Fights per fighter.
    pub shares: Vec<Share>,
    /// How the shares were decided.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
}

impl Distribution {
    /// The shares in words: `solo Sprout 4 · farmer 5 · team Squad 2`.
    pub fn shares_text(&self) -> String {
        if self.shares.is_empty() {
            return "nothing to share".to_owned();
        }
        self.shares
            .iter()
            .map(|s| match s.level {
                Some(l) => format!("{} {} (L{l}) {}", s.kind, s.name, s.fights),
                None => format!("{} {} {}", s.kind, s.name, s.fights),
            })
            .collect::<Vec<_>>()
            .join(" · ")
    }
}

/// Counts of a run.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct RunTotals {
    /// Plans run.
    pub executed: usize,
    /// Plans that failed.
    pub failed: usize,
    /// Plans waiting for the user.
    pub pending: usize,
    /// Dry run: plans a pre-approval covers.
    pub would_run: usize,
    /// Items needing the user.
    pub needs_approval: usize,
    /// Items with nothing to do.
    pub nothing: usize,
    /// Items already done today.
    pub done: usize,
    /// Items refused at planning.
    pub refused: usize,
    /// Errors.
    pub errors: usize,
    /// Garden fights started (or that would start).
    pub fights: u32,
    /// Fights harvested.
    pub harvested: usize,
}

/// The report of a routine run.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct RoutineReport {
    /// Routine.
    pub routine: String,
    /// Day it ran for.
    pub day: String,
    /// Nothing was stored or sent.
    pub dry_run: bool,
    /// Only pre-approved plans were made.
    pub unattended: bool,
    /// Start (Unix seconds).
    pub started_at: i64,
    /// End (Unix seconds).
    pub finished_at: i64,
    /// Steps.
    pub steps: Vec<StepReport>,
    /// Counts.
    pub totals: RunTotals,
    /// Leeks that levelled up in the run's fights.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub level_ups: Vec<LevelUp>,
    /// What the possessions gained or lost over the run's fight plans.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub loot: Vec<LootLine>,
    /// What the run made usable, per leek (flagged for re-optimisation).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub unlocks: Vec<Unlock>,
}

/// A step as listed.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct StepInfo {
    /// Index.
    pub index: usize,
    /// Action.
    pub action: String,
    /// Label.
    pub label: String,
    /// Its options, in words.
    pub summary: String,
}

/// A past run, in short.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RunSummary {
    /// Day.
    pub day: String,
    /// Start.
    pub started_at: i64,
    /// End.
    pub finished_at: i64,
    /// Only pre-approved plans were made.
    pub unattended: bool,
    /// Counts.
    pub totals: RunTotals,
}

/// A routine of the config.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RoutineInfo {
    /// Name.
    pub name: String,
    /// What it is for.
    pub description: Option<String>,
    /// Steps.
    pub steps: Vec<StepInfo>,
    /// What is wrong with it.
    pub problems: Vec<String>,
    /// Its last runs, newest first.
    pub runs: Vec<RunSummary>,
}
