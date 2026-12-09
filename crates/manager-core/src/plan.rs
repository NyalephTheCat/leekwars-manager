//! Plans: what an account write will do, computed before it is done.
//!
//! Every account write is a [`Request`]. Planning it reads the accounts it touches and
//! produces a [`Plan`]: the exact API [`Call`]s, the [`Change`]s they cause, the [`Cost`], and
//! the hash of everything the plan was computed from. Confirming recomputes the plan and only
//! sends the calls when the hash is unchanged (see [`crate::Manager::confirm`]).

use std::fmt;

use manager_store::PlanState;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};

use crate::features::garden::{FightTarget, OpponentPolicy, Pacing};
use crate::features::reopt::Evidence;
use crate::features::share::FightSource;
use crate::features::tournament::Entrant;
use crate::scope::{Credential, Scope};

/// How long a plan can wait for its confirmation.
pub const PLAN_TTL_SECONDS: i64 = 15 * 60;

/// Currency of a market purchase.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Currency {
    /// Habs (`market/buy-habs-quantity`, an `account` key).
    Habs,
    /// Crystals (`market/buy-crystals-quantity`, session only).
    Crystals,
}

/// An account write, as asked by a front-end. Stored in the plan so that confirmation
/// recomputes exactly the same request (a build file's text is kept, not its path).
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
    /// Apply a build (equipment and capital) to a leek, with a restat potion if capital must
    /// be taken back.
    #[serde(rename = "loadout.apply")]
    LoadoutApply {
        /// Account.
        account: String,
        /// Leek id.
        leek: u64,
        /// The build file's text (official loadout JSON, or lab-loadout TOML/JSON).
        build: String,
        /// The build's name.
        build_name: String,
        /// Why (a re-optimisation's fights), shown in the plan's risks.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        evidence: Option<Evidence>,
    },
    /// Use a restat potion on a leek (all its capital back; the admin potion first).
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
        /// (alteration id of the game data's `alterations`, count), one entry per id.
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
    /// Reproduce a fight as an official test fight (test leeks, scenario, maybe a test map,
    /// then `ai/test-scenario`).
    #[serde(rename = "fight.reproduce")]
    FightReproduce {
        /// Account the test fight runs on.
        account: String,
        /// The fight: a site fight id, or a record's JSON text.
        source: FightSource,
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
    /// Start garden fights; each opponent is chosen at execution by the policy (the
    /// garden's opponents change with every fight).
    #[serde(rename = "garden.fight")]
    GardenFight {
        /// Account.
        account: String,
        /// Who fights: a leek (solo), the farmer, or a team composition.
        target: FightTarget,
        /// Fights.
        count: u32,
        /// How opponents are chosen.
        #[serde(default)]
        policy: OpponentPolicy,
        /// Whether each fight is generated before the next starts.
        #[serde(default)]
        pacing: Pacing,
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
        /// The leeks (ids, the account's).
        participants: Vec<u64>,
        /// Fights.
        count: u32,
        /// Lowest estimated probability of winning, in per mille (refused below).
        #[serde(default = "default_min_win")]
        min_win: u32,
        /// Whether each fight is generated before the next starts.
        #[serde(default)]
        pacing: Pacing,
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
    /// Register leeks, the farmer or team compositions to the next tournaments.
    #[serde(rename = "tournament.register")]
    TournamentRegister {
        /// Account.
        account: String,
        /// What to register.
        entrants: Vec<Entrant>,
    },
    /// Unregister leeks, the farmer or team compositions from the tournaments.
    #[serde(rename = "tournament.unregister")]
    TournamentUnregister {
        /// Account.
        account: String,
        /// What to unregister.
        entrants: Vec<Entrant>,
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
}

fn yes() -> bool {
    true
}

fn default_min_win() -> u32 {
    800
}

impl Request {
    /// Action type (`ai.pull`, `loadout.apply`, …): what pre-approvals name.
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

    /// Accounts it touches.
    pub fn accounts(&self) -> Vec<String> {
        match self {
            Request::AiPull { accounts, .. } => accounts.clone(),
            Request::AiAssign { account, .. }
            | Request::LoadoutApply { account, .. }
            | Request::Restat { account, .. }
            | Request::MarketBuy { account, .. }
            | Request::ForgeAlter { account, .. }
            | Request::GitClone { account, .. }
            | Request::GitCheckout { account, .. }
            | Request::FightReproduce { account, .. }
            | Request::GardenFight { account, .. }
            | Request::GardenBoss { account, .. }
            | Request::GardenBuyFights { account }
            | Request::LeekCapital { account, .. }
            | Request::TournamentRegister { account, .. }
            | Request::TournamentUnregister { account, .. }
            | Request::BrRegister { account, .. }
            | Request::BrUnregister { account, .. } => vec![account.clone()],
        }
    }

    /// Leeks it touches.
    pub fn leeks(&self) -> Vec<u64> {
        match self {
            Request::AiAssign { leek, .. }
            | Request::LoadoutApply { leek, .. }
            | Request::Restat { leek, .. }
            | Request::LeekCapital { leek, .. } => vec![*leek],
            Request::GardenFight {
                target: FightTarget::Solo { leek },
                ..
            } => vec![*leek],
            Request::TournamentRegister { entrants, .. }
            | Request::TournamentUnregister { entrants, .. } => entrants
                .iter()
                .filter_map(|e| match e {
                    Entrant::Leek { leek } => Some(*leek),
                    _ => None,
                })
                .collect(),
            Request::BrRegister { leeks, .. } | Request::BrUnregister { leeks, .. } => {
                leeks.clone()
            }
            Request::GardenBoss { participants, .. } => participants.clone(),
            _ => Vec::new(),
        }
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

impl From<HttpMethod> for leekwars_api::Method {
    fn from(m: HttpMethod) -> Self {
        match m {
            HttpMethod::Post => leekwars_api::Method::Post,
            HttpMethod::Put => leekwars_api::Method::Put,
            HttpMethod::Delete => leekwars_api::Method::Delete,
        }
    }
}

/// A parameter's value.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ParamValue {
    /// A literal.
    Text(String),
    /// A value of an earlier call's answer (JSON pointer), e.g. the set id `loadout/create`
    /// returns, which `loadout/apply` takes.
    FromCall {
        /// Index of the earlier call.
        call: usize,
        /// JSON pointer into its answer.
        pointer: String,
    },
    /// A JSON text built from `value` with values of earlier calls' answers put in (the test
    /// map id `test-map/new` returns, inside the scenario data `test-scenario/update` takes).
    Json {
        /// The JSON value, sent as text.
        value: Value,
        /// What to put in, and where.
        fills: Vec<JsonFill>,
    },
    /// A garden opponent chosen at execution, just before the call, from the opponents the
    /// site offers then (they change with every fight).
    Opponent {
        /// Who fights.
        target: FightTarget,
        /// How the opponent is chosen.
        policy: OpponentPolicy,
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

impl ParamValue {
    /// The text of a [`ParamValue::Json`] with each fill taken from the answers so far;
    /// `None` names the fill that has no value.
    pub(crate) fn json_text(
        value: &Value,
        fills: &[JsonFill],
        answer: impl Fn(usize, &str) -> Option<Value>,
    ) -> Result<String, String> {
        let mut out = value.clone();
        for f in fills {
            let v = answer(f.call, &f.pointer).ok_or_else(|| {
                format!("no `{}` in the answer of call {}", f.pointer, f.call + 1)
            })?;
            let slot = out
                .pointer_mut(&f.at)
                .ok_or_else(|| format!("no `{}` in the parameter", f.at))?;
            *slot = v;
        }
        Ok(out.to_string())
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

impl Call {
    /// A call with literal parameters.
    pub fn new(
        account: &str,
        via: Credential,
        scope: Scope,
        method: HttpMethod,
        endpoint: &str,
        params: &[(&str, String)],
        note: impl Into<String>,
    ) -> Self {
        Call {
            account: account.to_owned(),
            via,
            scope,
            method,
            endpoint: endpoint.to_owned(),
            params: params
                .iter()
                .map(|(n, v)| Param {
                    name: (*n).to_owned(),
                    value: ParamValue::Text(v.clone()),
                })
                .collect(),
            note: note.into(),
        }
    }
}

impl fmt::Display for Call {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{:?} {} ", self.method, self.endpoint)?;
        for p in &self.params {
            match &p.value {
                ParamValue::Text(t) => write!(f, "{}={} ", p.name, t)?,
                ParamValue::FromCall { call, pointer } => {
                    write!(f, "{}=<call {} {}> ", p.name, call + 1, pointer)?
                }
                ParamValue::Json { value, fills } => {
                    let mut shown = value.clone();
                    for fill in fills {
                        if let Some(slot) = shown.pointer_mut(&fill.at) {
                            *slot =
                                Value::String(format!("<call {} {}>", fill.call + 1, fill.pointer));
                        }
                    }
                    write!(f, "{}={shown} ", p.name)?
                }
                ParamValue::Opponent { policy, .. } => {
                    write!(f, "{}=<opponent: {policy}> ", p.name)?
                }
            }
        }
        write!(f, "[{} · {}]", self.account, self.via)
    }
}

/// A change a plan causes.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Change {
    /// What changes (`"leek MyLeek · strength capital"`).
    pub subject: String,
    /// Before (`"-"` when it did not exist).
    pub before: String,
    /// After (`"-"` when it is removed).
    pub after: String,
}

impl Change {
    /// A change.
    pub fn new(subject: impl Into<String>, before: impl ToString, after: impl ToString) -> Self {
        Change {
            subject: subject.into(),
            before: before.to_string(),
            after: after.to_string(),
        }
    }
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
    /// Garden fights started (of the account's daily fights).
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

/// Something to weigh before confirming a plan (what it spends, forge odds, the credential
/// it uses). Derived from the plan; not part of its hash.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Risk {
    /// How much it matters.
    pub level: RiskLevel,
    /// Kind (`spend`, `restat`, `success`, `break`, `session`, `nothing`, `win`, `fights`;
    /// re-optimisations: `validated`, `unvalidated`, `elo`, `simulation`, `note`).
    pub kind: String,
    /// In words.
    pub message: String,
    /// The probability, for odds (0 to 1).
    pub probability: Option<f64>,
}

impl Risk {
    fn new(level: RiskLevel, kind: &str, message: impl Into<String>) -> Self {
        Risk {
            level,
            kind: kind.to_owned(),
            message: message.into(),
            probability: None,
        }
    }
}

/// A computed plan.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Plan {
    /// Id (to confirm it).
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
    /// Expiry time.
    pub expires_at: i64,
    /// SHA-256 of the request, the inputs and the calls.
    pub input_hash: String,
    /// The account state it was computed from.
    pub inputs: Value,
    /// The calls, in order.
    pub calls: Vec<Call>,
    /// The changes.
    pub changes: Vec<Change>,
    /// Things to know (allowed but probably not intended, odds…).
    pub warnings: Vec<String>,
    /// What it spends.
    pub cost: Cost,
    /// What to weigh before confirming it.
    #[serde(default)]
    pub risks: Vec<Risk>,
    /// State.
    pub state: PlanState,
    /// Whether it is stored (false in read-only mode: a dry run).
    pub saved: bool,
    /// The pre-approval covering it, if any.
    pub preapproval: Option<String>,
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
    /// Results of the calls sent (the calls after a failure are not sent).
    pub results: Vec<CallResult>,
    /// Pre-approval it ran under, if not confirmed by hand.
    pub preapproval: Option<String>,
    /// Why the plan stopped before its last call without a failure (garden fights: a leek
    /// levelled up).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stopped: Option<String>,
    /// Fight plans: what the account's possessions gained or lost while it ran (the fights'
    /// drops).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub loot: Vec<crate::features::loot::LootLine>,
    /// Fight plans: what that made usable, per leek (flagged for re-optimisation).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub unlocks: Vec<crate::features::loot::Unlock>,
}

/// What a computation of a request produced (before it becomes a [`Plan`]).
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Draft {
    pub inputs: Value,
    pub calls: Vec<Call>,
    pub changes: Vec<Change>,
    pub warnings: Vec<String>,
    pub cost: Cost,
}

/// A plan's title: what it does, in one line.
pub(crate) fn title(request: &Request, draft: &Draft) -> String {
    let capitalised = |s: &str| {
        let mut chars = s.chars();
        chars.next().map_or_else(String::new, |c| {
            c.to_uppercase().chain(chars).collect::<String>()
        })
    };
    match request {
        Request::AiPull {
            accounts, folder, ..
        } => format!(
            "Pull `{folder}` on {} account{}",
            accounts.len(),
            if accounts.len() == 1 { "" } else { "s" }
        ),
        _ if draft.calls.is_empty() => format!("{}: nothing to do", request.action()),
        Request::GardenFight { target, count, .. } => format!(
            "Start {count} {} garden fight{}",
            target.kind(),
            if *count == 1 { "" } else { "s" }
        ),
        Request::GardenBoss { count, .. } => format!(
            "Start {count} boss fight{} against {}",
            if *count == 1 { "" } else { "s" },
            draft
                .inputs
                .pointer("/boss/name")
                .and_then(Value::as_str)
                .unwrap_or("the boss")
        ),
        Request::TournamentRegister { .. }
        | Request::TournamentUnregister { .. }
        | Request::BrRegister { .. }
        | Request::BrUnregister { .. } => {
            let verb = if matches!(
                request,
                Request::TournamentRegister { .. } | Request::BrRegister { .. }
            ) {
                "Register"
            } else {
                "Unregister"
            };
            let what = if request.action().starts_with("br.") {
                "the battle royale"
            } else {
                "tournaments"
            };
            format!(
                "{verb} {} entr{} {} {what}",
                draft.calls.len(),
                if draft.calls.len() == 1 { "y" } else { "ies" },
                if verb == "Register" { "to" } else { "from" }
            )
        }
        Request::FightReproduce { source, .. } => format!(
            "Reproduce {} on leekwars.com ({} calls)",
            match source {
                FightSource::Fight(id) => format!("fight {id}"),
                FightSource::Record(_) => "a fight record".to_owned(),
            },
            draft.calls.len()
        ),
        Request::LoadoutApply { build_name, .. } => format!(
            "Apply build `{build_name}`{}",
            draft
                .calls
                .last()
                .and_then(|c| c.note.strip_prefix("apply it"))
                .unwrap_or("")
        ),
        _ => capitalised(&draft.calls[0].note),
    }
}

fn odds(p: f64) -> String {
    format!("{:.1} %", p * 100.0)
}

/// A re-optimisation's evidence: validated or not, then each fight type's Elo gain.
fn evidence_risks(e: &Evidence, out: &mut Vec<Risk>) {
    let what = format!("`{}` ({} tier, {})", e.proposal, e.tier, e.planner);
    out.push(if e.validated {
        Risk::new(
            RiskLevel::Info,
            "validated",
            format!("{what} validated on fresh seeds: stronger in some fight type, weaker in none"),
        )
    } else {
        Risk::new(
            RiskLevel::Caution,
            "unvalidated",
            format!(
                "{what} not validated: {}",
                if e.results.iter().any(|r| r.phase == "validation") {
                    "the validation did not confirm it"
                } else {
                    "screening only"
                }
            ),
        )
    });
    for r in &e.results {
        out.push(Risk::new(RiskLevel::Info, "elo", r.to_string()));
    }
    out.push(Risk::new(
        RiskLevel::Info,
        "simulation",
        format!(
            "{} simulated fights in {} s; opponents: {}",
            e.fights,
            e.seconds,
            if e.pools.is_empty() {
                "-".to_owned()
            } else {
                e.pools.join("; ")
            }
        ),
    ));
    for n in &e.notes {
        out.push(Risk::new(RiskLevel::Info, "note", n.clone()));
    }
}

/// What to weigh before confirming: costs, forge odds, session use.
pub(crate) fn risks(request: &Request, draft: &Draft) -> Vec<Risk> {
    let mut out = Vec::new();
    if draft.calls.is_empty() {
        out.push(Risk::new(RiskLevel::Info, "nothing", "nothing to send"));
    }
    let cost = draft.cost;
    if cost.habs > 0 {
        out.push(Risk::new(
            RiskLevel::Caution,
            "spend",
            format!("spends {} habs", cost.habs),
        ));
    }
    if cost.crystals > 0 {
        out.push(Risk::new(
            RiskLevel::Caution,
            "spend",
            format!("spends {} crystals", cost.crystals),
        ));
    }
    if cost.potions > 0 {
        out.push(Risk::new(
            RiskLevel::Caution,
            "restat",
            format!(
                "uses {} restat potion{}",
                cost.potions,
                if cost.potions == 1 { "" } else { "s" }
            ),
        ));
    }
    if cost.fights > 0 {
        let policy = draft
            .calls
            .iter()
            .flat_map(|c| &c.params)
            .find_map(|p| match &p.value {
                ParamValue::Opponent { policy, .. } => Some(policy.to_string()),
                _ => None,
            });
        out.push(Risk::new(
            RiskLevel::Info,
            "fights",
            match policy {
                Some(policy) => format!(
                    "uses {} of the account's garden fights; each opponent is chosen when the fight starts ({policy})",
                    cost.fights
                ),
                None => format!(
                    "uses {} of the account's garden fights; the site picks the opponents",
                    cost.fights
                ),
            },
        ));
    }
    if let Request::GardenBoss { min_win, .. } = request
        && let Some(p) = draft
            .inputs
            .pointer("/estimate/probability")
            .and_then(Value::as_f64)
    {
        let method = draft
            .inputs
            .pointer("/estimate/method")
            .and_then(Value::as_str)
            .unwrap_or("?");
        let evidence = draft
            .inputs
            .pointer("/estimate/evidence")
            .and_then(Value::as_str)
            .unwrap_or("");
        out.push(Risk {
            probability: Some(p),
            ..Risk::new(
                if p < 0.5 {
                    RiskLevel::Caution
                } else {
                    RiskLevel::Info
                },
                "win",
                format!(
                    "estimated {} to win each fight ({method}: {evidence}; at least {:.0} % asked); a loss still costs the garden fight",
                    odds(p),
                    f64::from(*min_win) / 10.0
                ),
            )
        });
    }
    if let Request::ForgeAlter { .. } = request {
        let preview = draft.inputs.get("preview");
        let p = |key: &str| {
            preview
                .and_then(|v| v.get(key))
                .and_then(Value::as_f64)
                .map(|p| if p > 1.0 { p / 100.0 } else { p })
        };
        if let Some(success) = p("probability") {
            let level = if success < 0.5 {
                RiskLevel::Caution
            } else {
                RiskLevel::Info
            };
            out.push(Risk {
                probability: Some(success),
                ..Risk::new(
                    level,
                    "success",
                    format!("succeeds with probability {}", odds(success)),
                )
            });
        }
        if let Some(breaks) = p("break_probability") {
            let level = if breaks >= 0.5 {
                RiskLevel::Danger
            } else if breaks > 0.0 {
                RiskLevel::Caution
            } else {
                RiskLevel::Info
            };
            out.push(Risk {
                probability: Some(breaks),
                ..Risk::new(
                    level,
                    "break",
                    format!("the component breaks with probability {}", odds(breaks)),
                )
            });
        }
    }
    if let Request::LoadoutApply {
        evidence: Some(e), ..
    }
    | Request::LeekCapital {
        evidence: Some(e), ..
    } = request
    {
        evidence_risks(e, &mut out);
    }
    let mut session: Vec<&str> = draft
        .calls
        .iter()
        .filter(|c| c.via == Credential::Session)
        .map(|c| c.account.as_str())
        .collect();
    session.dedup();
    for account in session {
        out.push(Risk::new(
            RiskLevel::Info,
            "session",
            format!("uses the logged-in session of `{account}`"),
        ));
    }
    out
}

/// JSON with object keys sorted at every level (independent of map implementations).
pub(crate) fn canonical(value: &Value) -> String {
    fn write(v: &Value, out: &mut String) {
        match v {
            Value::Object(map) => {
                let mut keys: Vec<&String> = map.keys().collect();
                keys.sort();
                out.push('{');
                for (i, k) in keys.into_iter().enumerate() {
                    if i > 0 {
                        out.push(',');
                    }
                    out.push_str(&Value::String(k.clone()).to_string());
                    out.push(':');
                    write(&map[k], out);
                }
                out.push('}');
            }
            Value::Array(items) => {
                out.push('[');
                for (i, item) in items.iter().enumerate() {
                    if i > 0 {
                        out.push(',');
                    }
                    write(item, out);
                }
                out.push(']');
            }
            other => out.push_str(&other.to_string()),
        }
    }
    let mut out = String::new();
    write(value, &mut out);
    out
}

/// The plan hash: SHA-256 of the canonical request, inputs and calls.
pub(crate) fn input_hash(request: &Request, draft: &Draft) -> String {
    let value = serde_json::json!({
        "request": request,
        "inputs": draft.inputs,
        "calls": draft.calls,
    });
    hex(&Sha256::digest(canonical(&value).as_bytes()))
}

pub(crate) fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// Removes anything that looks like a credential from an answer before it is logged.
pub(crate) fn redact(value: &mut Value) {
    match value {
        Value::Object(map) => {
            for key in ["token", "password", "session"] {
                if map.contains_key(key) {
                    map.insert(key.to_owned(), Value::String("<redacted>".to_owned()));
                }
            }
            map.values_mut().for_each(redact);
        }
        Value::Array(items) => items.iter_mut().for_each(redact),
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn canonical_sorts_keys() {
        let a = json!({"b": 1, "a": {"d": [1, {"z": 0, "y": 1}], "c": "x"}});
        assert_eq!(
            canonical(&a),
            r#"{"a":{"c":"x","d":[1,{"y":1,"z":0}]},"b":1}"#
        );
    }

    #[test]
    fn hash_depends_on_inputs() {
        let r = Request::Restat {
            account: "a".into(),
            leek: 1,
        };
        let mut d = Draft {
            inputs: json!({"capital": 0}),
            ..Draft::default()
        };
        let h1 = input_hash(&r, &d);
        assert_eq!(h1, input_hash(&r, &d.clone()));
        d.inputs = json!({"capital": 1});
        assert_ne!(h1, input_hash(&r, &d));
    }

    #[test]
    fn requests_round_trip() {
        let r = Request::ForgeAlter {
            account: "a".into(),
            component: 5,
            alterations: [(3u16, 2u32)].into_iter().collect(),
        };
        let v = serde_json::to_value(&r).unwrap();
        assert_eq!(v["action"], "forge.alter");
        let text = serde_json::to_string(&r).unwrap();
        assert_eq!(serde_json::from_str::<Request>(&text).unwrap(), r);
    }

    #[test]
    fn titles_and_risks() {
        let r = Request::MarketBuy {
            account: "a".into(),
            item: 49,
            quantity: 2,
            currency: Currency::Habs,
        };
        let d = Draft {
            calls: vec![Call::new(
                "a",
                Credential::Key,
                Scope::Account,
                HttpMethod::Post,
                "market/buy-habs-quantity",
                &[],
                "buy 2 × potion for 10 habs",
            )],
            cost: Cost {
                habs: 10,
                ..Cost::default()
            },
            ..Draft::default()
        };
        assert_eq!(title(&r, &d), "Buy 2 × potion for 10 habs");
        let found = risks(&r, &d);
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].kind, "spend");
        let f = Request::ForgeAlter {
            account: "a".into(),
            component: 1,
            alterations: vec![(1, 1)],
        };
        let d = Draft {
            inputs: json!({"preview": {"probability": 0.25, "break_probability": 0.6}}),
            calls: d.calls,
            ..Draft::default()
        };
        let found = risks(&f, &d);
        let breaks = found.iter().find(|r| r.kind == "break").unwrap();
        assert_eq!(breaks.level, RiskLevel::Danger);
        assert_eq!(breaks.probability, Some(0.6));
        assert!(
            found
                .iter()
                .any(|r| r.kind == "success" && r.level == RiskLevel::Caution)
        );
    }

    #[test]
    fn redacts() {
        let mut v = json!({"a": [{"token": "s"}], "farmer": {"password": "p", "x": 1}});
        redact(&mut v);
        assert!(!v.to_string().contains("\"s\""));
        assert!(!v.to_string().contains("\"p\""));
        assert_eq!(v["farmer"]["x"], 1);
    }
}
