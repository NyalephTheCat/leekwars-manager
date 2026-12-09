//! The garden: fights left per account, opponents, and garden fights as plans.
//!
//! Facts (service list, official client): `garden/get` gives the farmer's fights left today
//! (`fights`, shared by solo and farmer fights), team fights per composition, the battle
//! royale counter and what is registered to the tournaments; `garden/get-leek-opponents/<leek>`,
//! `garden/get-farmer-opponents` and `garden/get-composition-opponents/<composition>` give the
//! opponents the site offers (a fight's target must be one of them, and they change with
//! every fight); `garden/start-{solo,farmer,team}-fight` start one fight against a target;
//! the `-batch` variants let the site choose the opponents and are reserved to LW+ farmers
//! (batches of 5, 10 or 20). All of them need a `player` key.

use std::fmt;
use std::str::FromStr;

use leekwars_api::CachePolicy;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::error::{Error, Result};
use crate::manager::Manager;
use crate::plan::{Call, Change, Cost, Draft, HttpMethod, Outcome, Param, ParamValue, Plan};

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

    fn opponents_path(&self) -> String {
        match self {
            FightTarget::Solo { leek } => format!("garden/get-leek-opponents/{leek}"),
            FightTarget::Farmer => "garden/get-farmer-opponents".to_owned(),
            FightTarget::Team { composition } => {
                format!("garden/get-composition-opponents/{composition}")
            }
        }
    }
}

/// How the opponent of each garden fight is chosen.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OpponentPolicy {
    /// The offered opponent with the lowest talent (then power, then level).
    #[default]
    Weakest,
    /// The first opponent the site offers.
    Suggested,
    /// The offered opponent with the highest talent.
    Strongest,
    /// The opponent the installed [`OpponentPredictor`] gives the best odds against
    /// (the weakest when it has no opinion).
    Predictor,
    /// The site's batch endpoints choose the opponents (LW+ farmers; 5, 10 or 20 per batch).
    Batch,
}

impl OpponentPolicy {
    /// Every policy.
    pub const ALL: [OpponentPolicy; 5] = [
        OpponentPolicy::Weakest,
        OpponentPolicy::Suggested,
        OpponentPolicy::Strongest,
        OpponentPolicy::Predictor,
        OpponentPolicy::Batch,
    ];

    /// The name in configs and requests.
    pub fn as_str(self) -> &'static str {
        match self {
            OpponentPolicy::Weakest => "weakest",
            OpponentPolicy::Suggested => "suggested",
            OpponentPolicy::Strongest => "strongest",
            OpponentPolicy::Predictor => "predictor",
            OpponentPolicy::Batch => "batch",
        }
    }
}

impl fmt::Display for OpponentPolicy {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for OpponentPolicy {
    type Err = String;
    fn from_str(s: &str) -> Result<Self, String> {
        OpponentPolicy::ALL
            .into_iter()
            .find(|p| p.as_str() == s)
            .ok_or_else(|| {
                format!("unknown opponent policy `{s}` (weakest, suggested, strongest, predictor, batch)")
            })
    }
}

/// An opponent the garden offers.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Opponent {
    /// Leek, farmer or composition id.
    pub id: u64,
    /// Name.
    pub name: String,
    /// Level (a farmer's or a composition's total level when there is no level).
    pub level: Option<u32>,
    /// Talent.
    pub talent: i64,
    /// Total power (compositions).
    pub power: Option<u64>,
    /// Leeks (farmers and compositions).
    pub leek_count: Option<u32>,
    /// The site's `fights` count for this opponent, when given.
    pub fights: Option<u32>,
}

impl Opponent {
    fn from_value(v: &Value) -> Option<Opponent> {
        let num = |key: &str| {
            v.get(key).and_then(|x| {
                x.as_u64()
                    .or_else(|| x.as_str().and_then(|s| s.parse().ok()))
            })
        };
        Some(Opponent {
            id: v.get("id")?.as_u64()?,
            name: v
                .get("name")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_owned(),
            level: num("level")
                .or_else(|| num("total_level"))
                .and_then(|l| u32::try_from(l).ok()),
            talent: v.get("talent").and_then(Value::as_i64).unwrap_or(0),
            power: num("total_power"),
            leek_count: num("leek_count").and_then(|l| u32::try_from(l).ok()),
            fights: num("fights").and_then(|l| u32::try_from(l).ok()),
        })
    }
}

/// Plugs a fight predictor (e.g. the lab's) into the `predictor` opponent policy.
pub trait OpponentPredictor: Send + Sync + fmt::Debug {
    /// Name shown in outcomes.
    fn name(&self) -> &str;
    /// Probability (0 to 1) that the account's side beats `opponent`; `None` when it cannot
    /// tell.
    fn win_probability(
        &self,
        account: &str,
        target: &FightTarget,
        opponent: &Opponent,
    ) -> Option<f64>;
}

/// Chooses an opponent by a policy; `None` when there is none (or for `batch`, where the
/// site chooses).
pub fn choose(
    policy: OpponentPolicy,
    opponents: &[Opponent],
    odds: impl Fn(&Opponent) -> Option<f64>,
) -> Option<&Opponent> {
    let weakest = || {
        opponents
            .iter()
            .min_by_key(|o| (o.talent, o.power.unwrap_or(0), o.level.unwrap_or(0), o.id))
    };
    match policy {
        OpponentPolicy::Suggested => opponents.first(),
        OpponentPolicy::Weakest => weakest(),
        OpponentPolicy::Strongest => opponents
            .iter()
            .max_by_key(|o| (o.talent, o.power.unwrap_or(0), o.level.unwrap_or(0))),
        OpponentPolicy::Predictor => opponents
            .iter()
            .filter_map(|o| odds(o).map(|p| (o, p)))
            .max_by(|a, b| a.1.total_cmp(&b.1))
            .map(|(o, _)| o)
            .or_else(weakest),
        OpponentPolicy::Batch => None,
    }
}

/// A team composition of the account, for the garden.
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
    /// Registered to the team tournament (from `garden/get`'s `tournaments`).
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
    /// Team fights left (farmer counter).
    pub team_fights: u32,
    /// Daily team fights.
    pub max_team_fights: u32,
    /// Battle royale fights left.
    pub br_fights: u32,
    /// Daily battle royale fights.
    pub max_br_fights: u32,
    /// Farmer fights are open to the account.
    pub farmer_fights_enabled: bool,
    /// Team fights are open to the account.
    pub team_fights_enabled: bool,
    /// The battle royale is open to the account.
    pub br_enabled: bool,
    /// Tournaments are open to the account.
    pub tournaments_enabled: bool,
    /// LW+ (batch fights).
    pub lwplus: bool,
    /// The farmer is registered to the farmer tournament.
    pub farmer_tournament: Option<bool>,
    /// Leeks.
    pub leeks: Vec<LeekDaily>,
    /// Team compositions.
    pub compositions: Vec<CompositionDaily>,
}

/// `garden/get`, as far as the manager reads it.
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub(crate) struct Garden {
    pub fights: i64,
    pub max_fights: i64,
    pub team_fights: i64,
    pub max_team_fights: i64,
    pub battle_royale_fights: i64,
    pub max_battle_royale_fights: i64,
    pub farmer_enabled: bool,
    pub team_enabled: bool,
    pub battle_royale_enabled: bool,
    pub my_compositions: Vec<GardenComposition>,
    pub tournaments: GardenTournaments,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub(crate) struct GardenComposition {
    pub id: u64,
    pub name: String,
    pub team_name: String,
    pub fights: i64,
    pub talent: i64,
    pub level: i64,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub(crate) struct GardenTournaments {
    pub farmer: bool,
    pub leeks: Vec<u64>,
    pub compositions: Vec<u64>,
}

#[derive(Deserialize)]
struct GardenResponse {
    garden: Garden,
}

fn left(n: i64) -> u32 {
    u32::try_from(n.max(0)).unwrap_or(u32::MAX)
}

pub(crate) fn flag(farmer: &leekwars_api::Farmer, key: &str) -> Option<bool> {
    farmer.other.get(key).and_then(Value::as_bool)
}

/// Fights a plan's executed calls started (a batch call counts its `count`).
pub fn fights_started(plan: &Plan, outcome: &Outcome) -> u32 {
    outcome
        .results
        .iter()
        .filter(|r| r.ok)
        .filter_map(|r| plan.calls.get(r.call))
        .filter(|c| c.endpoint.starts_with("garden/start-"))
        .map(|c| {
            c.params
                .iter()
                .find(|p| p.name == "count")
                .and_then(|p| match &p.value {
                    ParamValue::Text(t) => t.parse().ok(),
                    _ => None,
                })
                .unwrap_or(1)
        })
        .sum()
}

/// Splits `count` fights into site batches (20, 10, 5); `None` if it is not a multiple of 5.
fn batches(count: u32) -> Option<Vec<u32>> {
    if count == 0 || !count.is_multiple_of(5) {
        return None;
    }
    let mut out = Vec::new();
    let mut rest = count;
    for size in [20, 10, 5] {
        while rest >= size {
            out.push(size);
            rest -= size;
        }
    }
    Some(out)
}

impl Manager {
    /// `garden/get` of an account.
    pub(crate) async fn garden(&self, client: &leekwars_api::Client) -> Result<Garden> {
        let r: GardenResponse = client.get("garden/get", CachePolicy::Bypass).await?;
        Ok(r.garden)
    }

    /// The opponents the garden offers now (reads only; they change with every fight).
    pub async fn garden_opponents(
        &self,
        account: &str,
        target: &FightTarget,
    ) -> Result<Vec<Opponent>> {
        let client = self.reader(account).await?;
        let body: Value = client
            .get(&target.opponents_path(), CachePolicy::Bypass)
            .await?;
        Ok(body
            .get("opponents")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(Opponent::from_value)
            .collect())
    }

    /// Chooses the opponent of the next fight (at execution).
    pub(crate) async fn choose_opponent(
        &self,
        account: &str,
        target: &FightTarget,
        policy: OpponentPolicy,
    ) -> Result<Opponent> {
        let opponents = self.garden_opponents(account, target).await?;
        let predictor = self.predictor();
        choose(policy, &opponents, |o| {
            predictor
                .as_ref()
                .and_then(|p| p.win_probability(account, target, o))
        })
        .cloned()
        .ok_or_else(|| Error::Refused(format!("the garden offers no {} opponent", target.kind())))
    }

    /// An account's day: fights left (garden, team, battle royale) and what is registered
    /// to the tournaments and the battle royale. Reads `farmer/get-from-token`, `garden/get`
    /// and each leek's `leek/get-private`.
    pub async fn daily_status(&self, account: &str) -> Result<DailyStatus> {
        let client = self.reader(account).await?;
        let farmer = client.farmer().await?;
        let garden = self.garden(&client).await?;
        let mut leeks = Vec::new();
        for leek in farmer.leeks.values() {
            let private: Value = client
                .get(
                    &format!("leek/get-private/{}", leek.id),
                    CachePolicy::Bypass,
                )
                .await?;
            leeks.push(LeekDaily {
                id: leek.id,
                name: leek.name.clone(),
                level: leek.level,
                talent: leek.talent,
                tournament: private
                    .pointer("/tournament/registered")
                    .and_then(Value::as_bool),
                auto_br: private.get("auto_br").and_then(Value::as_bool),
            });
        }
        leeks.sort_by_key(|l| l.id);
        Ok(DailyStatus {
            account: account.to_owned(),
            farmer_id: farmer.id,
            fights: left(garden.fights),
            max_fights: left(garden.max_fights),
            team_fights: left(garden.team_fights),
            max_team_fights: left(garden.max_team_fights),
            br_fights: left(garden.battle_royale_fights),
            max_br_fights: left(garden.max_battle_royale_fights),
            farmer_fights_enabled: garden.farmer_enabled,
            team_fights_enabled: garden.team_enabled,
            br_enabled: garden.battle_royale_enabled && flag(&farmer, "br_enabled") != Some(false),
            tournaments_enabled: flag(&farmer, "tournaments_enabled") != Some(false),
            lwplus: flag(&farmer, "lwplus") == Some(true),
            farmer_tournament: farmer
                .other
                .get("tournament")
                .and_then(|t| t.get("registered"))
                .and_then(Value::as_bool),
            compositions: garden
                .my_compositions
                .iter()
                .map(|c| CompositionDaily {
                    id: c.id,
                    name: c.name.clone(),
                    team_name: c.team_name.clone(),
                    fights: left(c.fights),
                    talent: c.talent,
                    level: left(c.level),
                    tournament: garden.tournaments.compositions.contains(&c.id),
                })
                .collect(),
            leeks,
        })
    }

    /// Garden fights an account started in plans run since a time.
    pub(crate) fn fights_started_since(&self, account: &str, since: i64) -> Result<u32> {
        let rows = self.store().plans_run_since("garden.fight", since)?;
        let mut total = 0;
        for row in rows {
            if !row.accounts.iter().any(|a| a == account) {
                continue;
            }
            let (Ok(plan), Some(Ok(outcome))) = (
                Plan::deserialize(&row.body),
                row.result.as_ref().map(Outcome::deserialize),
            ) else {
                continue;
            };
            total += fights_started(&plan, &outcome);
        }
        Ok(total)
    }
}

/// The plan of garden fights: one call per fight (the opponent chosen at execution), or the
/// site's batches.
pub(crate) async fn fight_draft(
    m: &Manager,
    account: &str,
    target: &FightTarget,
    count: u32,
    policy: OpponentPolicy,
) -> Result<Draft> {
    if count == 0 {
        return Err(Error::Refused("0 fights".into()));
    }
    let client = m.reader(account).await?;
    let farmer = client.farmer().await?;
    let garden = m.garden(&client).await?;
    let (available, who, mut params, endpoint) = match target {
        FightTarget::Solo { leek } => {
            let l = farmer
                .leeks
                .values()
                .find(|l| l.id == *leek)
                .ok_or_else(|| Error::UnknownLeek {
                    account: account.to_owned(),
                    leek: leek.to_string(),
                })?;
            (
                left(garden.fights),
                format!("leek {}", l.name),
                vec![("leek_id", leek.to_string())],
                "garden/start-solo-fight",
            )
        }
        FightTarget::Farmer => {
            if !garden.farmer_enabled {
                return Err(Error::Refused(format!(
                    "farmer fights are not open to `{account}`"
                )));
            }
            (
                left(garden.fights),
                format!("farmer {}", farmer.name),
                Vec::new(),
                "garden/start-farmer-fight",
            )
        }
        FightTarget::Team { composition } => {
            if !garden.team_enabled {
                return Err(Error::Refused(format!(
                    "team fights are not open to `{account}`"
                )));
            }
            let c = garden
                .my_compositions
                .iter()
                .find(|c| c.id == *composition)
                .ok_or_else(|| {
                    Error::Refused(format!(
                        "composition {composition} is not one of `{account}`'s"
                    ))
                })?;
            (
                left(c.fights),
                format!("composition {}", c.name),
                vec![("composition_id", composition.to_string())],
                "garden/start-team-fight",
            )
        }
    };
    if count > available {
        return Err(Error::Refused(format!(
            "{count} {} fights asked; `{account}` has {available} left today",
            target.kind()
        )));
    }
    let mut calls = Vec::new();
    let mut warnings = Vec::new();
    if policy == OpponentPolicy::Batch {
        if flag(&farmer, "lwplus") != Some(true) {
            return Err(Error::Refused(
                "batch fights are reserved to LW+ farmers: choose another opponent policy".into(),
            ));
        }
        let sizes = batches(count).ok_or_else(|| {
            Error::Refused("batch fights go by 5, 10 or 20: ask a multiple of 5".into())
        })?;
        let endpoint = format!("{endpoint}-batch");
        let (via, scope) = m.credential(account, &endpoint).await?;
        for size in sizes {
            let mut p = params.clone();
            p.push(("count", size.to_string()));
            calls.push(Call::new(
                account,
                via,
                scope,
                HttpMethod::Post,
                &endpoint,
                &p,
                format!(
                    "start {size} {} fights for {who} (the site picks the opponents)",
                    target.kind()
                ),
            ));
        }
    } else {
        if policy == OpponentPolicy::Predictor {
            match m.predictor() {
                Some(p) => {
                    warnings.push(format!("opponents chosen by the predictor `{}`", p.name()))
                }
                None => {
                    return Err(Error::Refused(
                        "no fight predictor is installed: choose another opponent policy".into(),
                    ));
                }
            }
        }
        let (via, scope) = m.credential(account, endpoint).await?;
        params.push(("target_id", String::new()));
        for i in 0..count {
            let mut call = Call::new(
                account,
                via,
                scope,
                HttpMethod::Post,
                endpoint,
                &params,
                format!(
                    "start a {} fight for {who} ({} of {count}) against the {} opponent offered then",
                    target.kind(),
                    i + 1,
                    policy
                ),
            );
            if let Some(last) = call.params.last_mut() {
                *last = Param {
                    name: "target_id".into(),
                    value: ParamValue::Opponent {
                        target: *target,
                        policy,
                    },
                };
            }
            calls.push(call);
        }
    }
    Ok(Draft {
        inputs: json!({"fights_left": available, "target": target}),
        calls,
        changes: vec![Change::new(
            match target {
                FightTarget::Team { .. } => format!("{account} · {who} · team fights"),
                _ => format!("{account} · garden fights"),
            },
            available,
            available - count,
        )],
        warnings,
        cost: Cost {
            fights: count,
            ..Cost::default()
        },
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn o(id: u64, talent: i64, level: u32) -> Opponent {
        Opponent {
            id,
            name: format!("o{id}"),
            level: Some(level),
            talent,
            power: None,
            leek_count: None,
            fights: None,
        }
    }

    #[test]
    fn policies_choose() {
        let list = [o(1, 300, 50), o(2, 100, 60), o(3, 100, 40), o(4, 900, 50)];
        let none = |_: &Opponent| None;
        assert_eq!(
            choose(OpponentPolicy::Suggested, &list, none).unwrap().id,
            1
        );
        assert_eq!(choose(OpponentPolicy::Weakest, &list, none).unwrap().id, 3);
        assert_eq!(
            choose(OpponentPolicy::Strongest, &list, none).unwrap().id,
            4
        );
        // Without opinions the predictor falls back on the weakest.
        assert_eq!(
            choose(OpponentPolicy::Predictor, &list, none).unwrap().id,
            3
        );
        let odds = |o: &Opponent| Some(if o.id == 4 { 0.9 } else { 0.4 });
        assert_eq!(
            choose(OpponentPolicy::Predictor, &list, odds).unwrap().id,
            4
        );
        assert!(choose(OpponentPolicy::Batch, &list, none).is_none());
        assert!(choose(OpponentPolicy::Weakest, &[], none).is_none());
    }

    #[test]
    fn parses_opponents_and_policies() {
        let v = json!({"id": 5, "name": "C", "talent": 3000, "total_level": 1806,
                       "total_power": "154216389720", "leek_count": 6});
        let c = Opponent::from_value(&v).unwrap();
        assert_eq!(c.level, Some(1806));
        assert_eq!(c.power, Some(154_216_389_720));
        assert_eq!(c.leek_count, Some(6));
        assert!(Opponent::from_value(&json!({"name": "no id"})).is_none());
        assert_eq!("batch".parse::<OpponentPolicy>(), Ok(OpponentPolicy::Batch));
        assert!("best".parse::<OpponentPolicy>().is_err());
        let t = FightTarget::Team { composition: 9 };
        assert_eq!(
            serde_json::to_value(t).unwrap(),
            json!({"kind": "team", "composition": 9})
        );
    }

    #[test]
    fn splits_batches() {
        assert_eq!(batches(35), Some(vec![20, 10, 5]));
        assert_eq!(batches(40), Some(vec![20, 20]));
        assert_eq!(batches(7), None);
        assert_eq!(batches(0), None);
    }
}
