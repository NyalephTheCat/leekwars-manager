//! What the core returns: accounts, leeks, inventory, market, forge, AI sync, fights, plans,
//! outcomes and the local log. Field names and encodings match `manager-core`'s JSON.

use std::collections::BTreeMap;
use std::fmt;

use serde::{Deserialize, Serialize};
use serde_json::Value;

/// The tier an API key was created with.
#[derive(
    Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize,
)]
#[serde(rename_all = "lowercase")]
pub enum KeyScope {
    /// Public endpoints only.
    Base,
    /// Reads and the player's own actions.
    #[default]
    Player,
    /// Also the account's assets (habs purchases, potions, crafting).
    Account,
}

impl fmt::Display for KeyScope {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            KeyScope::Base => "base",
            KeyScope::Player => "player",
            KeyScope::Account => "account",
        })
    }
}

/// What a front-end may know about an account (no secret).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AccountInfo {
    /// Account name.
    pub name: String,
    /// Whether an API key is available.
    pub has_key: bool,
    /// Tier of the key.
    pub key_scope: KeyScope,
    /// Whether session-only actions are enabled for it.
    pub session_opt_in: bool,
    /// Login name for sessions, if configured.
    pub login: Option<String>,
}

/// A leek in an account summary.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct LeekSummary {
    /// Leek id.
    pub id: u64,
    /// Name.
    pub name: String,
    /// Level.
    pub level: u16,
    /// Unspent capital.
    pub capital: u32,
    /// Talent.
    pub talent: i32,
    /// AI path.
    pub ai_path: Option<String>,
}

/// A farmer at a glance.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AccountSummary {
    /// Account name.
    pub name: String,
    /// Farmer id.
    pub farmer_id: u64,
    /// Farmer name.
    pub farmer_name: String,
    /// Habs.
    pub habs: u64,
    /// Crystals.
    pub crystals: u64,
    /// Leeks, by id.
    pub leeks: Vec<LeekSummary>,
}

/// An equipped item.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ItemLine {
    /// Template.
    pub template: i32,
    /// Name.
    pub name: String,
    /// Inventory id of the copy.
    pub inventory_id: u64,
    /// Alteration deltas (components).
    pub stats: Option<Value>,
}

/// A characteristic.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct StatLine {
    /// Name (`life`, `strength`…).
    pub stat: String,
    /// Base and capital.
    pub base: i64,
    /// With the components.
    pub total: i64,
}

/// A leek in detail.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct LeekDetail {
    /// Account.
    pub account: String,
    /// Leek id.
    pub id: u64,
    /// Name.
    pub name: String,
    /// Level.
    pub level: u16,
    /// Unspent capital.
    pub capital: u32,
    /// Talent.
    pub talent: i32,
    /// AI path.
    pub ai_path: Option<String>,
    /// Characteristics.
    pub stats: Vec<StatLine>,
    /// Weapons.
    pub weapons: Vec<ItemLine>,
    /// Chips.
    pub chips: Vec<ItemLine>,
    /// Components by slot.
    pub components: Vec<Option<ItemLine>>,
    /// The worn loadout in lab-loadout's TOML format, capital inferred.
    pub loadout: Option<String>,
    /// Characteristics the inferred capital does not explain.
    pub residual: Vec<StatLine>,
}

/// A loadout saved on an account.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SavedLoadoutLine {
    /// Set id.
    pub id: u64,
    /// Name.
    pub name: String,
    /// Weapon names.
    pub weapons: Vec<String>,
    /// Chip names.
    pub chips: Vec<String>,
    /// Component names, by slot.
    pub components: Vec<String>,
    /// Capital per characteristic.
    pub capital: BTreeMap<String, u32>,
    /// The loadout as a build (official loadout format), for [`Request::LoadoutApply`].
    pub build: String,
}

/// One stack of the inventory.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Stack {
    /// Inventory list (`weapons`, `potions`, `alterations`…).
    pub list: String,
    /// Inventory id.
    pub inventory_id: u64,
    /// Template.
    pub template: i32,
    /// Name.
    pub name: String,
    /// Copies.
    pub quantity: u32,
    /// Alteration deltas (components).
    pub stats: Option<Value>,
}

/// An account's inventory.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct InventoryReport {
    /// Account.
    pub account: String,
    /// Habs.
    pub habs: u64,
    /// Crystals.
    pub crystals: u64,
    /// Free stacks (not equipped).
    pub stacks: Vec<Stack>,
    /// Copies worn by the leeks, by template (when asked for).
    pub equipped: BTreeMap<i32, u32>,
    /// Restat potions.
    pub restat_potions: u32,
    /// Admin restat potions (used first).
    pub admin_restat_potions: u32,
    /// Alteration items, all kinds together.
    pub alteration_items: u32,
}

/// A line of the market.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct MarketLine {
    /// Item template.
    pub id: i32,
    /// Name.
    pub name: String,
    /// Type code.
    pub kind: u8,
    /// Level.
    pub level: u16,
    /// Price in habs, if sold for habs.
    pub habs: Option<u64>,
    /// Price in crystals, if sold for crystals.
    pub crystals: Option<u64>,
    /// Free copies the account owns.
    pub owned: u32,
}

/// A component instance of an account (free or worn).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ComponentLine {
    /// Inventory id of the instance.
    pub inventory_id: u64,
    /// Item template.
    pub template: i32,
    /// Name.
    pub name: String,
    /// Alteration deltas already on it.
    pub stats: Option<Value>,
    /// The leek wearing it, if any.
    pub worn_by: Option<String>,
}

/// An alteration of the game data, and the items of it the account owns.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AlterationLine {
    /// Alteration id (what [`Request::ForgeAlter`] takes).
    pub id: u16,
    /// Item template of the alteration item.
    pub item: i32,
    /// Name.
    pub name: String,
    /// Characteristic it alters.
    pub stat: String,
    /// Items owned.
    pub owned: u32,
}

/// The components and alteration items of an account, for the forge.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ForgeCatalog {
    /// Account.
    pub account: String,
    /// Component instances, free and worn.
    pub components: Vec<ComponentLine>,
    /// Every alteration, with the items owned.
    pub alterations: Vec<AlterationLine>,
    /// Alterations per attempt at most.
    pub max_alterations: u32,
    /// The configured break cap (percent).
    pub max_break_percent: u32,
}

/// A characteristic an alteration may roll.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Roll {
    /// Characteristic.
    pub stat: String,
    /// Delta on the component now.
    pub current: String,
    /// Points gained if it succeeds.
    pub points: String,
}

/// The server's preview of an alteration.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ForgePreview {
    /// Account.
    pub account: String,
    /// Inventory id of the component instance.
    pub component: u64,
    /// Its template.
    pub template: i32,
    /// Its name.
    pub name: String,
    /// The leek wearing it, if any.
    pub worn_by: Option<String>,
    /// The recipe (alteration id, count), merged and sorted.
    pub alterations: Vec<(u16, u32)>,
    /// Whether the alterations fit on the component.
    pub fits: bool,
    /// Success probability (0 to 1).
    pub success: Option<f64>,
    /// Break probability (0 to 1).
    pub breaks: Option<f64>,
    /// What may be gained.
    pub rolls: Vec<Roll>,
    /// The configured break cap (percent).
    pub max_break_percent: u32,
    /// Why it cannot be planned, if so.
    pub blocked: Option<String>,
    /// The server's answer, as received.
    pub raw: Value,
}

/// How an account's AI folder compares with the local working tree.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct AiStatus {
    /// Account.
    pub account: String,
    /// Folder on the account.
    pub folder: String,
    /// Files identical on both sides.
    pub same: usize,
    /// Files whose content differs.
    pub differs: Vec<String>,
    /// Files only in the local tree.
    pub only_local: Vec<String>,
    /// Files only on the account.
    pub only_remote: Vec<String>,
    /// Last pull recorded by the manager (Unix seconds).
    pub last_deploy: Option<i64>,
}

impl AiStatus {
    /// Whether the account's folder matches the local tree exactly.
    pub fn in_sync(&self) -> bool {
        self.differs.is_empty() && self.only_local.is_empty() && self.only_remote.is_empty()
    }
}

/// The AI a leek runs.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct LeekAi {
    /// Leek id.
    pub leek: u64,
    /// Leek name.
    pub name: String,
    /// AI path, if any.
    pub ai_path: Option<String>,
    /// Whether the AI is in the deployed folder.
    pub in_folder: bool,
}

/// The health of an account's AI deployment.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AiHealth {
    /// Account.
    pub account: String,
    /// Deployed folder.
    pub folder: String,
    /// Whether the account has the folder.
    pub present: bool,
    /// Files in the folder.
    pub files: usize,
    /// Files of the folder that do not compile on the site.
    pub invalid: Vec<String>,
    /// The AI of each leek.
    pub leeks: Vec<LeekAi>,
    /// Last pull recorded by the manager (Unix seconds).
    pub last_deploy: Option<i64>,
}

impl AiHealth {
    /// The folder is there, compiles, and every leek runs an AI from it.
    pub fn healthy(&self) -> bool {
        self.present && self.invalid.is_empty() && self.leeks.iter().all(|l| l.in_folder)
    }
}

/// A fight of an account's recent history.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct FightLine {
    /// Fight id.
    pub id: u64,
    /// Start time (Unix seconds).
    pub date: i64,
    /// Fight type code.
    pub kind: i32,
    /// Fight type (`solo`, `farmer`, `team`, `battle_royale`…).
    pub kind_name: String,
    /// Context code.
    pub context: i32,
    /// Context (`garden`, `test`, `challenge`, `tournament`…).
    pub context_name: String,
    /// Whether it is over.
    pub finished: bool,
    /// The result for the account (`win`, `defeat`, `draw`), when given.
    pub result: Option<String>,
    /// Names on the first side.
    pub team1: Vec<String>,
    /// Names on the second side.
    pub team2: Vec<String>,
}

/// What a harvest found for one account.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AccountHarvest {
    /// Account.
    pub account: String,
    /// Finished fights in its histories.
    pub seen: usize,
    /// Of those, not in the corpus yet.
    pub new: usize,
    /// Its previous harvest (Unix seconds).
    #[serde(default)]
    pub last_run: Option<i64>,
}

/// The outcome of a fight harvest.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct HarvestReport {
    /// Corpus directory.
    pub dir: String,
    /// Per account.
    pub accounts: Vec<AccountHarvest>,
    /// Fights missing from the corpus (earlier runs' queue included).
    pub missing: usize,
    /// Of those, queued by earlier runs.
    #[serde(default)]
    pub queued: usize,
    /// Fights fetched and added (0 in read-only mode).
    pub added: usize,
    /// Fights left for a later run.
    pub left: usize,
    /// Fights that could not be fetched.
    pub failed: Vec<u64>,
}

/// The session state of an account.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SessionStatus {
    /// Account.
    pub account: String,
    /// Opted in (`session = true`).
    pub opted_in: bool,
    /// A session token is stored (in the OS keyring of the machine running the server).
    pub stored: bool,
    /// The site accepts it (checked when stored).
    pub valid: Option<bool>,
    /// Farmer name of the session.
    pub farmer: Option<String>,
}

/// Lifecycle of a plan.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PlanState {
    /// Waiting for confirmation.
    Pending,
    /// Its calls are being sent.
    Executing,
    /// Every call succeeded.
    Executed,
    /// A call failed; the calls after it were not sent. Never retried.
    Failed,
    /// Recomputed at confirmation with a different input hash: nothing was sent.
    Stale,
    /// Not confirmed in time.
    Expired,
    /// Discarded by the user.
    Discarded,
}

impl PlanState {
    /// The JSON name.
    pub fn as_str(self) -> &'static str {
        match self {
            PlanState::Pending => "pending",
            PlanState::Executing => "executing",
            PlanState::Executed => "executed",
            PlanState::Failed => "failed",
            PlanState::Stale => "stale",
            PlanState::Expired => "expired",
            PlanState::Discarded => "discarded",
        }
    }
}

impl fmt::Display for PlanState {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// The scope an endpoint needs.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Scope {
    /// Public.
    Base,
    /// A `player` key or better.
    Player,
    /// An `account` key.
    Account,
    /// A logged-in session only.
    Session,
}

/// The credential a call is sent with.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Credential {
    /// The account's API key.
    Key,
    /// The account's logged-in session.
    Session,
}

impl fmt::Display for Credential {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Credential::Key => "key",
            Credential::Session => "session",
        })
    }
}

/// HTTP method of a call.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "UPPERCASE")]
pub enum HttpMethod {
    /// `POST`.
    Post,
    /// `PUT`.
    Put,
    /// `DELETE`.
    Delete,
}

impl fmt::Display for HttpMethod {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            HttpMethod::Post => "POST",
            HttpMethod::Put => "PUT",
            HttpMethod::Delete => "DELETE",
        })
    }
}

/// A parameter's value.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ParamValue {
    /// A literal.
    Text(String),
    /// A value of an earlier call's answer (JSON pointer).
    FromCall {
        /// Index of the earlier call.
        call: usize,
        /// JSON pointer into its answer.
        pointer: String,
    },
    /// A garden opponent chosen at execution by a policy.
    Opponent {
        /// Who fights.
        target: crate::daily::FightTarget,
        /// How the opponent is chosen.
        policy: crate::daily::OpponentPolicy,
    },
    /// A JSON text built from `value` with values of earlier calls' answers put in.
    Json {
        /// The JSON value, sent as text.
        value: Value,
        /// What to put in, and where.
        fills: Vec<JsonFill>,
    },
}

/// A value of an earlier call's answer put into a [`ParamValue::Json`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct JsonFill {
    /// JSON pointer into the parameter's value (`/map`).
    pub at: String,
    /// Index of the earlier call.
    pub call: usize,
    /// JSON pointer into its answer.
    pub pointer: String,
}

impl fmt::Display for ParamValue {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ParamValue::Text(t) => f.write_str(t),
            ParamValue::FromCall { call, pointer } => write!(f, "<call {} {pointer}>", call + 1),
            ParamValue::Opponent { policy, .. } => write!(f, "<opponent: {policy}>"),
            ParamValue::Json { value, fills } => {
                let mut shown = value.clone();
                for fill in fills {
                    if let Some(slot) = shown.pointer_mut(&fill.at) {
                        *slot = Value::String(format!("<call {} {}>", fill.call + 1, fill.pointer));
                    }
                }
                write!(f, "{shown}")
            }
        }
    }
}

/// A form parameter.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Param {
    /// Name.
    pub name: String,
    /// Value.
    pub value: ParamValue,
}

/// One API call of a plan.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Call {
    /// Account it is sent for.
    pub account: String,
    /// Credential used.
    pub via: Credential,
    /// Scope the endpoint needs.
    pub scope: Scope,
    /// Method.
    pub method: HttpMethod,
    /// Endpoint (`"git/pull"`).
    pub endpoint: String,
    /// Form parameters, in order.
    pub params: Vec<Param>,
    /// What it does, in words.
    pub note: String,
}

/// A change a plan causes.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Change {
    /// What changes.
    pub subject: String,
    /// Before (`"-"` when it did not exist).
    pub before: String,
    /// After (`"-"` when it is removed).
    pub after: String,
}

/// What a plan spends.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Cost {
    /// Habs.
    pub habs: u64,
    /// Crystals.
    pub crystals: u64,
    /// Restat potions.
    pub potions: u32,
    /// Garden fights started.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub fights: u32,
}

fn is_zero(n: &u32) -> bool {
    *n == 0
}

/// How much a [`Risk`] matters.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum RiskLevel {
    /// Worth knowing.
    Info,
    /// Spends something or may fail.
    Caution,
    /// Likely to lose something.
    Danger,
}

impl RiskLevel {
    /// The JSON name.
    pub fn as_str(self) -> &'static str {
        match self {
            RiskLevel::Info => "info",
            RiskLevel::Caution => "caution",
            RiskLevel::Danger => "danger",
        }
    }
}

/// Something to weigh before confirming a plan.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Risk {
    /// How much it matters.
    pub level: RiskLevel,
    /// Kind (`spend`, `restat`, `success`, `break`, `session`, `nothing`).
    pub kind: String,
    /// In words.
    pub message: String,
    /// The probability, for odds (0 to 1).
    pub probability: Option<f64>,
}

/// Currency of a market purchase.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Currency {
    /// Habs (an `account` key).
    Habs,
    /// Crystals (session only).
    Crystals,
}

/// A re-optimisation proposal's result in one fight type.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct TypeEvidence {
    /// The fight type (`solo`, `farmer`, `team`).
    pub kind: String,
    /// `screening` or `validation` (fresh seeds).
    pub phase: String,
    /// Elo gain against the worn build.
    pub elo: f64,
    /// Lower end of its 95 % interval.
    pub low: f64,
    /// Upper end.
    pub high: f64,
    /// Observations.
    pub pairs: u64,
    /// The sequential test's verdict, when it decided.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub verdict: Option<String>,
}

/// Why a re-optimisation proposes a change: the simulated fights behind it.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Evidence {
    /// The planner.
    pub planner: String,
    /// The proposal (`spend:life`, `restat:magic`…).
    pub proposal: String,
    /// Its tier (`spend`, `purchases`, `restat`, `forge`).
    pub tier: String,
    /// Validated on fresh seeds: stronger in some fight type, weaker in none.
    pub validated: bool,
    /// Results by fight type.
    pub results: Vec<TypeEvidence>,
    /// Fights played for the whole answer.
    pub fights: u64,
    /// Seconds it took.
    pub seconds: u64,
    /// Where the opponents came from.
    pub pools: Vec<String>,
    /// Things to know.
    pub notes: Vec<String>,
}

/// An account write, as a front-end asks for it. Planning it gives a [`Plan`].
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "action")]
pub enum Request {
    /// `git/pull` the AI folder on accounts.
    #[serde(rename = "ai.pull")]
    AiPull {
        /// Accounts.
        accounts: Vec<String>,
        /// Folder on the accounts.
        folder: String,
        /// Rebase instead of merge.
        #[serde(default)]
        rebase: bool,
    },
    /// Set a leek's AI.
    #[serde(rename = "ai.assign")]
    AiAssign {
        /// Account.
        account: String,
        /// Leek id.
        leek: u64,
        /// Path of the AI file.
        ai_path: String,
    },
    /// Apply a build (equipment and capital) to a leek.
    #[serde(rename = "loadout.apply")]
    LoadoutApply {
        /// Account.
        account: String,
        /// Leek id.
        leek: u64,
        /// The build's text (official loadout JSON, or lab-loadout TOML/JSON).
        build: String,
        /// The build's name.
        build_name: String,
        /// Why (a re-optimisation's fights), shown in the plan's risks.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        evidence: Option<Evidence>,
    },
    /// Use a restat potion on a leek.
    #[serde(rename = "leek.restat")]
    Restat {
        /// Account.
        account: String,
        /// Leek id.
        leek: u64,
    },
    /// Buy items on the market.
    #[serde(rename = "market.buy")]
    MarketBuy {
        /// Account.
        account: String,
        /// Item template.
        item: i32,
        /// Copies.
        quantity: u32,
        /// Currency.
        currency: Currency,
    },
    /// Alter a component at the forge.
    #[serde(rename = "forge.alter")]
    ForgeAlter {
        /// Account.
        account: String,
        /// Inventory id of the component instance.
        component: u64,
        /// (alteration id, count), one entry per id.
        alterations: Vec<(u16, u32)>,
    },
    /// Clone a git repository into a new AI folder (session only).
    #[serde(rename = "git.clone")]
    GitClone {
        /// Account.
        account: String,
        /// Repository URL (without credentials).
        url: String,
        /// New folder.
        folder: String,
    },
    /// Check out a branch in an AI folder (session only).
    #[serde(rename = "git.checkout")]
    GitCheckout {
        /// Account.
        account: String,
        /// Folder.
        folder: String,
        /// Branch.
        branch: String,
    },
    /// Start garden fights; each opponent is chosen at execution by the policy.
    #[serde(rename = "garden.fight")]
    GardenFight {
        /// Account.
        account: String,
        /// Who fights.
        target: crate::daily::FightTarget,
        /// Fights.
        count: u32,
        /// How opponents are chosen.
        #[serde(default)]
        policy: crate::daily::OpponentPolicy,
        /// Whether each fight is generated before the next starts.
        #[serde(default)]
        pacing: crate::daily::Pacing,
        /// With `wait` pacing: stop when one of the account's leeks in a fight levels up.
        #[serde(default = "yes")]
        stop_on_level_up: bool,
    },
    /// Start boss fights with some of the account's leeks (one garden fight each).
    #[serde(rename = "garden.boss")]
    GardenBoss {
        /// Account.
        account: String,
        /// Boss id.
        boss: u64,
        /// The leeks (ids).
        participants: Vec<u64>,
        /// Fights.
        count: u32,
        /// Lowest estimated probability of winning, in per mille.
        #[serde(default = "default_min_win")]
        min_win: u32,
        /// Whether each fight is generated before the next starts.
        #[serde(default)]
        pacing: crate::daily::Pacing,
        /// With `wait` pacing: stop when a participant levels up.
        #[serde(default = "yes")]
        stop_on_level_up: bool,
    },
    /// Buy the 50-fight pack with habs and turn it into garden fights.
    #[serde(rename = "garden.buy_fights")]
    GardenBuyFights {
        /// Account.
        account: String,
    },
    /// Spend a leek's unspent capital on one characteristic.
    #[serde(rename = "leek.capital")]
    LeekCapital {
        /// Account.
        account: String,
        /// Leek id.
        leek: u64,
        /// Characteristic (`life`, `strength`, …).
        stat: String,
        /// Why (a re-optimisation's fights), shown in the plan's risks.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        evidence: Option<Evidence>,
    },
    /// Register to the next tournaments.
    #[serde(rename = "tournament.register")]
    TournamentRegister {
        /// Account.
        account: String,
        /// What to register.
        entrants: Vec<crate::daily::Entrant>,
    },
    /// Unregister from the tournaments.
    #[serde(rename = "tournament.unregister")]
    TournamentUnregister {
        /// Account.
        account: String,
        /// What to unregister.
        entrants: Vec<crate::daily::Entrant>,
    },
    /// Register leeks to the automatic battle royale (session only).
    #[serde(rename = "br.register")]
    BrRegister {
        /// Account.
        account: String,
        /// Leek ids.
        leeks: Vec<u64>,
    },
    /// Unregister leeks from the automatic battle royale (session only).
    #[serde(rename = "br.unregister")]
    BrUnregister {
        /// Account.
        account: String,
        /// Leek ids.
        leeks: Vec<u64>,
    },
    /// Reproduce a fight as an official test fight (session for the test endpoints).
    #[serde(rename = "fight.reproduce")]
    FightReproduce {
        /// Account the test fight runs on.
        account: String,
        /// The fight: a site fight id, or a record's JSON text.
        source: crate::share::FightSource,
        /// AI file (on the account) every leek plays with.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        ai: Option<String>,
        /// AI file for the leeks whose AI is unknown or not on the account.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        fallback_ai: Option<String>,
        /// An explicit test map (obstacles and starting cells) instead of the seed's.
        #[serde(default)]
        explicit_map: bool,
    },
}

fn yes() -> bool {
    true
}

fn default_min_win() -> u32 {
    800
}

impl Request {
    /// Action type (`ai.pull`, `loadout.apply`, …).
    pub fn action(&self) -> &'static str {
        match self {
            Request::AiPull { .. } => "ai.pull",
            Request::AiAssign { .. } => "ai.assign",
            Request::LoadoutApply { .. } => "loadout.apply",
            Request::Restat { .. } => "leek.restat",
            Request::MarketBuy { .. } => "market.buy",
            Request::ForgeAlter { .. } => "forge.alter",
            Request::GitClone { .. } => "git.clone",
            Request::GitCheckout { .. } => "git.checkout",
            Request::FightReproduce { .. } => "fight.reproduce",
            Request::GardenFight { .. } => "garden.fight",
            Request::GardenBoss { .. } => "garden.boss",
            Request::GardenBuyFights { .. } => "garden.buy_fights",
            Request::LeekCapital { .. } => "leek.capital",
            Request::TournamentRegister { .. } => "tournament.register",
            Request::TournamentUnregister { .. } => "tournament.unregister",
            Request::BrRegister { .. } => "br.register",
            Request::BrUnregister { .. } => "br.unregister",
        }
    }
}

/// A computed plan: the exact calls, the changes (diff), the risks, the hash of what it was
/// computed from and its expiry.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Plan {
    /// Id (to confirm it; `dry-…` for a read-only dry run).
    pub id: String,
    /// What it does, in one line.
    #[serde(default)]
    pub title: String,
    /// The request.
    pub request: Request,
    /// Action type.
    pub action: String,
    /// Accounts it touches.
    pub accounts: Vec<String>,
    /// Creation time (Unix seconds).
    pub created_at: i64,
    /// Expiry time (Unix seconds).
    pub expires_at: i64,
    /// SHA-256 of the request, the inputs and the calls.
    pub input_hash: String,
    /// The account state it was computed from.
    pub inputs: Value,
    /// The calls, in order.
    pub calls: Vec<Call>,
    /// The changes.
    pub changes: Vec<Change>,
    /// Things to know.
    pub warnings: Vec<String>,
    /// What it spends.
    pub cost: Cost,
    /// What to weigh before confirming it.
    #[serde(default)]
    pub risks: Vec<Risk>,
    /// State.
    pub state: PlanState,
    /// Whether it is stored (false for a read-only dry run, which cannot be confirmed).
    pub saved: bool,
    /// The pre-approval covering it, if any.
    pub preapproval: Option<String>,
}

impl Plan {
    /// Whether it can still be confirmed at `now` (Unix seconds): stored, pending, not
    /// expired, with calls to send. The server decides; this only drives the buttons.
    pub fn confirmable(&self, now: i64) -> bool {
        self.saved && self.state == PlanState::Pending && now <= self.expires_at
    }
}

/// The result of one call.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct CallResult {
    /// Index of the call.
    pub call: usize,
    /// Whether it succeeded.
    pub ok: bool,
    /// The answer (secrets removed).
    pub response: Value,
    /// The error, if it failed.
    pub error: Option<String>,
}

/// What a confirmation did.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Outcome {
    /// Plan id.
    pub plan_id: String,
    /// Final state (executed or failed).
    pub state: PlanState,
    /// Results of the calls sent.
    pub results: Vec<CallResult>,
    /// Pre-approval it ran under, if not confirmed by hand.
    pub preapproval: Option<String>,
    /// Why the plan stopped before its last call without a failure (a leek levelled up).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stopped: Option<String>,
    /// Fight plans: what the account's possessions gained or lost while it ran.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub loot: Vec<crate::daily::LootLine>,
    /// Fight plans: what that made usable, per leek.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub unlocks: Vec<crate::daily::Unlock>,
}

/// A computed plan, and its outcome when a pre-approval let it run at once.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Submitted {
    /// The plan.
    pub plan: Plan,
    /// What it did, if it ran under a pre-approval.
    pub outcome: Option<Outcome>,
}

/// One proposal a re-optimisation played.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ProposalLine {
    /// What it is.
    pub label: String,
    /// Its tier.
    pub tier: String,
    /// Weighted Elo gain of its latest results.
    pub score: f64,
    /// Whether it was validated.
    pub validated: bool,
}

/// A change a re-optimisation proposes.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ProposedChange {
    /// A build to apply (`loadout.apply`).
    Build {
        /// Its name.
        build_name: String,
        /// The build file's text.
        build: String,
    },
    /// Only the unspent capital, on one characteristic (`leek.capital`).
    Capital {
        /// The characteristic.
        stat: String,
    },
    /// Something to do by hand (purchases first, a forge plan).
    Manual {
        /// What to do.
        what: String,
    },
}

/// A re-optimisation's answer for one leek.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Reoptimized {
    /// The change to make; `None` when nothing beats the worn build.
    pub change: Option<ProposedChange>,
    /// The fights behind the answer.
    pub evidence: Evidence,
    /// Every proposal played.
    #[serde(default)]
    pub proposals: Vec<ProposalLine>,
}

/// What re-optimising one leek did (`POST /api/accounts/{account}/leeks/{leek}/optimize`).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Optimization {
    /// Account.
    pub account: String,
    /// Leek id.
    pub leek: u64,
    /// Leek name.
    pub leek_name: String,
    /// The open flags' reasons.
    pub reasons: Vec<String>,
    /// The planner's answer.
    pub answer: Reoptimized,
    /// The plan made of it, if any.
    pub submitted: Option<Submitted>,
    /// What became of it, in words.
    pub message: String,
}

/// Options of a re-optimisation asked from a front-end.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct OptimizeRequest {
    /// Highest tier (`spend`, `purchases`, `restat`, `forge`); default: the config's.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tier: Option<String>,
    /// Show the plan without storing it.
    #[serde(default)]
    pub dry_run: bool,
}

/// An entry of the local log.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct LogEntry {
    /// Sequence number.
    pub seq: i64,
    /// Time (Unix seconds).
    pub at: i64,
    /// Plan concerned.
    pub plan_id: Option<String>,
    /// Action type.
    pub action: String,
    /// Accounts concerned.
    pub accounts: Vec<String>,
    /// What happened (`planned`, `executed`, `failed`, `stale`, `expired`, `discarded`…).
    pub event: String,
    /// Details (never secrets).
    pub detail: Value,
    /// Habs spent.
    pub habs: u64,
    /// Crystals spent.
    pub crystals: u64,
}
