//! Fight reproduction on leekwars.com: a fight (one of the site's, or a record of our
//! generator) becomes an official **test fight** with the same conditions, whose link can be
//! shared and whose log is compared with the source.
//!
//! A fight record maps onto the site's test scenario (facts from the service list and the
//! official client's editor test dialog):
//!
//! - every leek of the fight (summons excluded: the fight creates them) becomes a **test
//!   leek** (`test-leek/new`, `test-leek/update`) with the characteristics it fought with
//!   (components folded in: test leeks have none), its level, weapons and chips;
//! - the **scenario** (`test-scenario/new`, `test-scenario/update`) has the fight type and
//!   the fight's **seed**; the leeks join it (`test-scenario/add-leek`) in fight-entity order,
//!   each with an AI file of the account;
//! - the **map**: by default none is given, so the seed regenerates the fight's random map
//!   (obstacles and starting cells; checked after the run). Fixed maps, or `explicit_map`,
//!   use a **test map** (`test-map/new`, `test-map/update`) with the obstacles and each team's
//!   starting cells — exact cells, but the map generation's random draws are skipped, so the
//!   fight's later random events differ;
//! - `ai/test-scenario` runs it and answers the new fight's id.
//!
//! Every step is an account write (test leeks, a scenario, maybe a map are created on the
//! account), so it goes through a plan ([`crate::Request::FightReproduce`]). What a test
//! scenario cannot express (bosses, chests, turrets, war or chest-hunt fights, out-of-range
//! characteristics, unknown AIs…) makes the fight **not shareable**; what it expresses only
//! approximately is listed with the plan.

use std::collections::{BTreeMap, BTreeSet};
use std::time::Duration;

use leekwars_api::CachePolicy;
use leekwars_data::{EntityType, FightContext, FightType};
use leekwars_fightlog::{Action, Entity, FightData};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::error::{Error, Result};
use crate::manager::Manager;
use crate::plan::{Call, Change, Draft, HttpMethod, JsonFill, Param, ParamValue};
use crate::scope::Credential;

/// Where a fight comes from.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FightSource {
    /// A fight of the site, by id (`fight/get`).
    Fight(u64),
    /// A fight record (`fight/get` format, e.g. from our generator), as JSON text.
    Record(String),
}

impl FightSource {
    /// A fight id (`"12345"`, `"#12345"` or a fight URL) or else the path of a record file.
    pub fn parse(text: &str) -> std::result::Result<FightSource, String> {
        let trimmed = text.trim().trim_end_matches('/');
        let id = trimmed
            .rsplit('/')
            .next()
            .unwrap_or(trimmed)
            .trim_start_matches('#');
        if let Ok(id) = id.parse::<u64>() {
            return Ok(FightSource::Fight(id));
        }
        std::fs::read_to_string(text)
            .map(FightSource::Record)
            .map_err(|e| format!("`{text}` is neither a fight id nor a readable record: {e}"))
    }
}

/// Official page of a fight.
pub fn fight_url(id: u64) -> String {
    format!("https://leekwars.com/fight/{id}")
}

/// How much an [`Issue`] matters.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum IssueLevel {
    /// The reproduction may differ from the source here.
    Approximation,
    /// A test scenario cannot express this: the fight is not shareable.
    Blocking,
}

/// Something a test scenario cannot express, or expresses only approximately.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Issue {
    /// How much it matters.
    pub level: IssueLevel,
    /// What it is about (`map`, `seed`, a leek's name…).
    pub subject: String,
    /// In words.
    pub message: String,
}

/// The source fight, in short.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SourceSummary {
    /// Fight id (0 for records without one).
    pub id: u64,
    /// Fight type code.
    pub fight_type: i64,
    /// Fight type (`solo`, `farmer`…).
    pub fight_type_name: String,
    /// Context (`garden`, `test`…).
    pub context_name: String,
    /// Seed.
    pub seed: i64,
    /// Winning team (0: draw).
    pub winner: i64,
    /// Turns.
    pub duration: Option<i64>,
    /// Actions in the log.
    pub actions: usize,
}

/// A leek of the reproduction (a test leek on the account).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReproLeek {
    /// Its fight entity id in the source.
    pub entity: i32,
    /// Name.
    pub name: String,
    /// Team in the source (1, 2…).
    pub team: i32,
    /// Team in the scenario (0 or 1).
    pub scenario_team: u8,
    /// Farmer in the source.
    pub farmer: i64,
    /// The managed account owning it, if any.
    pub owner: Option<String>,
    /// Level.
    pub level: u16,
    /// What `test-leek/update` receives: characteristics, level, weapons and chips (item ids).
    pub data: Value,
    /// The AI file it plays with, on the account.
    pub ai: Option<String>,
    /// Where that AI comes from (`--ai`, `the leek's current AI`, `fallback`).
    pub ai_origin: String,
    /// Starting cell in the source.
    pub cell: Option<u32>,
}

/// The map of the reproduction.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct MapPlan {
    /// `seed` (regenerated from the seed) or `explicit` (a test map).
    pub mode: String,
    /// Obstacles of the source.
    pub obstacles: usize,
    /// What `test-map/update` receives (explicit maps).
    pub data: Option<Value>,
}

/// A fight turned into a test scenario: what will be created, what cannot be expressed, and
/// the calls (with the credential each needs).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Reproduction {
    /// Account the test fight runs on.
    pub account: String,
    /// The source.
    pub source: SourceSummary,
    /// Scenario type (0 solo, 1 farmer, 2 team, 3 battle royale).
    pub scenario_type: Option<i64>,
    /// Seed given to the scenario.
    pub seed: Option<i64>,
    /// The map.
    pub map: MapPlan,
    /// The test leeks, in fight-entity order.
    pub leeks: Vec<ReproLeek>,
    /// What differs or cannot be expressed.
    pub issues: Vec<Issue>,
    /// No blocking issue.
    pub shareable: bool,
    /// The calls (the plan's, once credentials are there).
    pub calls: Vec<Call>,
    /// Credentials missing for some calls (`needs a logged-in session…`).
    pub missing_credentials: Vec<String>,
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
    /// How the leeks differ (team, level, characteristics, weapons, chips), by entity id.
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

/// What a reproduction needs from the request.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ReproduceOptions {
    /// AI file (on the account) every leek plays with.
    pub ai: Option<String>,
    /// AI file for the leeks whose AI is unknown or not on the account (opponents).
    pub fallback_ai: Option<String>,
    /// Use an explicit test map (obstacles and starting cells) instead of the seed.
    pub explicit_map: bool,
}

/// Test leeks' characteristics accepted by the site (the editor's limits).
const LIMITS: [(&str, i32, i32); 12] = [
    ("life", 1, 100_000),
    ("strength", 0, 9999),
    ("wisdom", 0, 9999),
    ("agility", 0, 9999),
    ("resistance", 0, 9999),
    ("science", 0, 9999),
    ("magic", 0, 9999),
    ("frequency", 100, 9999),
    ("tp", 0, 1000),
    ("mp", 0, 100),
    ("cores", 1, 30),
    ("ram", 1, 40),
];

/// Weapons a test leek carries at most (the editor's limit).
const MAX_WEAPONS: usize = 4;

/// Highest level of a test leek.
const MAX_LEVEL: u16 = 301;

/// A record's fields the reproduction reads (the rest of `fight/get` is not needed, so
/// records of test fights and of our generator parse too).
struct Source {
    id: u64,
    fight_type: i64,
    context: i64,
    status: i64,
    seed: i64,
    winner: i64,
    duration: Option<i64>,
    data: FightData,
}

fn int(v: &Value, key: &str) -> Option<i64> {
    v.get(key).and_then(Value::as_i64)
}

fn parse_source(value: &Value) -> Result<Source> {
    let data = value
        .get("data")
        .cloned()
        .ok_or_else(|| Error::Refused("the record has no `data` (map, leeks, actions)".into()))?;
    let data: FightData = serde_json::from_value(data)
        .map_err(|e| Error::Refused(format!("the record's `data` does not parse: {e}")))?;
    Ok(Source {
        id: value.get("id").and_then(Value::as_u64).unwrap_or(0),
        fight_type: int(value, "type").unwrap_or(0),
        context: int(value, "context").unwrap_or(0),
        status: int(value, "status").unwrap_or(2),
        seed: int(value, "seed").unwrap_or(0),
        winner: int(value, "winner").unwrap_or(0),
        duration: value.get("report").and_then(|r| int(r, "duration")),
        data,
    })
}

fn code_name(constant: Option<&str>, prefix: &str, code: i64) -> String {
    constant
        .and_then(|c| c.strip_prefix(prefix))
        .map_or_else(|| code.to_string(), str::to_lowercase)
}

fn summary(s: &Source) -> SourceSummary {
    SourceSummary {
        id: s.id,
        fight_type: s.fight_type,
        fight_type_name: code_name(
            FightType::from(s.fight_type).constant_name(),
            "FIGHT_TYPE_",
            s.fight_type,
        ),
        context_name: code_name(
            FightContext::from(s.context).constant_name(),
            "FIGHT_CONTEXT_",
            s.context,
        ),
        seed: s.seed,
        winner: s.winner,
        duration: s.duration,
        actions: s.data.actions.len(),
    }
}

fn brief(s: &Source) -> FightBrief {
    FightBrief {
        id: s.id,
        seed: s.seed,
        winner: s.winner,
        duration: s.duration,
        actions: s.data.actions.len(),
    }
}

fn blocking(subject: impl Into<String>, message: impl Into<String>) -> Issue {
    Issue {
        level: IssueLevel::Blocking,
        subject: subject.into(),
        message: message.into(),
    }
}

fn approximation(subject: impl Into<String>, message: impl Into<String>) -> Issue {
    Issue {
        level: IssueLevel::Approximation,
        subject: subject.into(),
        message: message.into(),
    }
}

/// The test scenario type of a fight type, and how many leeks it takes (per team; in all for
/// battle royales).
fn scenario_type(fight_type: i64) -> Option<(i64, usize)> {
    match FightType::from(fight_type) {
        FightType::Solo => Some((0, 1)),
        FightType::Farmer => Some((1, 4)),
        FightType::Team => Some((2, 6)),
        FightType::BattleRoyale => Some((3, 10)),
        _ => None,
    }
}

/// What `test-leek/update` receives for an entity, and the issues its values raise.
fn leek_data(e: &Entity, issues: &mut Vec<Issue>) -> Value {
    let values = [
        e.life,
        e.strength,
        e.wisdom,
        e.agility,
        e.resistance,
        e.science,
        e.magic,
        e.frequency,
        e.tp,
        e.mp,
        e.cores,
        e.ram,
    ];
    let mut data = json!({"name": e.name, "level": e.level});
    for ((name, min, max), v) in LIMITS.iter().zip(values) {
        if v < *min || v > *max {
            issues.push(blocking(
                &e.name,
                format!("{name} {v} is outside what a test leek accepts ({min} to {max})"),
            ));
        }
        data[*name] = json!(v);
    }
    if e.level == 0 || e.level > MAX_LEVEL {
        issues.push(blocking(
            &e.name,
            format!("level {} is outside 1 to {MAX_LEVEL}", e.level),
        ));
    }
    let (weapons, chips): (Vec<u16>, Vec<u16>) = match &e.equipment {
        Some(eq) => (
            eq.weapons.iter().map(|w| w.raw()).collect(),
            eq.chips.iter().map(|c| c.raw()).collect(),
        ),
        None => (Vec::new(), Vec::new()),
    };
    if weapons.len() > MAX_WEAPONS {
        issues.push(blocking(
            &e.name,
            format!(
                "{} weapons; a test leek carries {MAX_WEAPONS} at most",
                weapons.len()
            ),
        ));
    }
    if chips.len() > usize::try_from(e.ram).unwrap_or(0) {
        issues.push(blocking(
            &e.name,
            format!("{} chips for {} RAM", chips.len(), e.ram),
        ));
    }
    data["weapons"] = json!(weapons);
    data["chips"] = json!(chips);
    data
}

/// The explicit test map of a fight: obstacles (size code 1 → a small obstacle, 2 → a 2×2
/// obstacle anchored on the cell; the cells a 2×2 covers are not listed) and each team's
/// starting cells in entity order.
fn map_data(data: &FightData, leeks: &[ReproLeek]) -> Value {
    let mut obstacles = serde_json::Map::new();
    for (cell, size) in data.map.obstacle_cells() {
        if size > 0 {
            obstacles.insert(cell.to_string(), json!(if size >= 2 { 2 } else { 1 }));
        }
    }
    let cells = |team: u8| -> Vec<u32> {
        leeks
            .iter()
            .filter(|l| l.scenario_team == team)
            .filter_map(|l| l.cell)
            .collect()
    };
    json!({"obstacles": obstacles, "team1": cells(0), "team2": cells(1)})
}

/// The leeks' AI resolution: which managed account owns each farmer, and the AI files.
struct Owners {
    /// Farmer id → (account, leek id → AI path).
    farmers: BTreeMap<i64, (String, BTreeMap<String, String>)>,
    /// Files of the target account's AI tree, and whether each compiles.
    files: BTreeMap<String, bool>,
}

async fn owners(m: &Manager, account: &str, farmers: &BTreeSet<i64>) -> Result<Owners> {
    let mut out = Owners {
        farmers: BTreeMap::new(),
        files: BTreeMap::new(),
    };
    let mut names = vec![account.to_lowercase()];
    names.extend(
        m.account_names()
            .into_iter()
            .filter(|n| !n.eq_ignore_ascii_case(account)),
    );
    for (i, name) in names.iter().enumerate() {
        if i > 0 && farmers.iter().all(|f| out.farmers.contains_key(f)) {
            break;
        }
        let read = async {
            let client = m.reader(name).await?;
            let farmer = client.farmer().await?;
            Ok::<_, Error>((client, farmer))
        };
        let (client, farmer) = match read.await {
            Ok(x) => x,
            // Another account that cannot be read only leaves its leeks' AIs unknown.
            Err(_) if i > 0 => continue,
            Err(e) => return Err(e),
        };
        let fid = i64::try_from(farmer.id).unwrap_or(-1);
        let needed = farmers.contains(&fid);
        if !needed && i > 0 {
            continue;
        }
        let tree = match farmer.ai_tree.clone() {
            Some(t) if !t.files.is_empty() || !t.folders.is_empty() => t,
            _ => client.ai_tree().await?,
        };
        if i == 0 {
            out.files = tree
                .files
                .iter()
                .map(|f| (f.path.clone(), f.valid))
                .collect();
        }
        if needed {
            let mut ais: BTreeMap<String, String> = farmer
                .leeks
                .values()
                .filter_map(|l| Some((l.id.to_string(), l.ai_path.clone()?)))
                .collect();
            ais.extend(tree.leek_ais.clone());
            ais.retain(|_, p| !p.is_empty());
            out.farmers.insert(fid, (name.clone(), ais));
        }
    }
    Ok(out)
}

/// The source's leek ids (as the site knows them), by fight entity id: `leeks1`/`leeks2`
/// list the leeks of each side; entities and summaries match by name and farmer.
fn site_leek_ids(record: &Value, entities: &[&Entity]) -> BTreeMap<i32, u64> {
    let mut out = BTreeMap::new();
    for side in ["leeks1", "leeks2"] {
        for l in record
            .get(side)
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            let (Some(id), Some(name)) = (
                l.get("id").and_then(Value::as_u64),
                l.get("name").and_then(Value::as_str),
            ) else {
                continue;
            };
            let farmer = l.get("farmer").and_then(Value::as_i64);
            if let Some(e) = entities
                .iter()
                .find(|e| e.name == name && farmer.is_none_or(|f| f == e.farmer))
            {
                out.insert(e.id, id);
            }
        }
    }
    out
}

impl Manager {
    async fn fight_value(&self, id: u64, finished_only_cached: bool) -> Result<Value> {
        let cache = (!self.is_read_only() && finished_only_cached)
            .then(|| self.paths().api_cache("public"));
        let policy = if cache.is_some() {
            CachePolicy::MaxAge(Duration::from_secs(7 * 24 * 3600))
        } else {
            CachePolicy::Bypass
        };
        let client = self.base_client().with_token(None, cache);
        let body = client.get_bytes(&format!("fight/get/{id}"), policy).await?;
        let value: Value = serde_json::from_slice(&body)
            .map_err(|e| Error::Refused(format!("fight {id}: not JSON: {e}")))?;
        Ok(value.get("fight").cloned().unwrap_or(value))
    }

    async fn source_value(&self, source: &FightSource) -> Result<Value> {
        match source {
            FightSource::Fight(id) => self.fight_value(*id, true).await,
            FightSource::Record(text) => {
                let v: Value = serde_json::from_str(text)
                    .map_err(|e| Error::Refused(format!("the record is not JSON: {e}")))?;
                Ok(v.get("fight").cloned().unwrap_or(v))
            }
        }
    }

    /// How a fight would be reproduced on `account` as an official test fight: the test
    /// leeks, scenario and map, what cannot be expressed, and the calls. Reads only (the
    /// fight, the accounts' leeks and AI tree); works without a session, listing the
    /// credentials missing.
    pub async fn reproduction(
        &self,
        account: &str,
        source: &FightSource,
        options: &ReproduceOptions,
    ) -> Result<Reproduction> {
        self.account(account)?;
        let record = self.source_value(source).await?;
        let src = parse_source(&record)?;
        let mut issues = Vec::new();
        if src.status != 2 {
            issues.push(blocking(
                "fight",
                format!("not finished (status {})", src.status),
            ));
        }
        let scenario = scenario_type(src.fight_type);
        let sum = summary(&src);
        if scenario.is_none() {
            issues.push(blocking(
                "fight type",
                format!(
                    "{} fights cannot be expressed as a test scenario",
                    sum.fight_type_name
                ),
            ));
        }
        let seed = (1..=i64::from(i32::MAX))
            .contains(&src.seed)
            .then_some(src.seed);
        if seed.is_none() {
            issues.push(blocking(
                "seed",
                format!(
                    "seed {} is outside what a test scenario takes (1 to {})",
                    src.seed,
                    i32::MAX
                ),
            ));
        }
        if FightContext::from(src.context) != FightContext::Test {
            issues.push(approximation(
                "context",
                format!(
                    "the test fight's context is `test` (source: `{}`): AIs reading the context \
                     see it, and the map's theme is the test one",
                    sum.context_name
                ),
            ));
        }
        // Entities: the leeks; summons are created by the fight itself.
        let mut entities: Vec<&Entity> = src.data.leeks.iter().filter(|e| !e.summon).collect();
        entities.sort_by_key(|e| e.id);
        for e in &entities {
            let kind = e.entity_type();
            if kind != EntityType::Leek {
                let what = match kind {
                    EntityType::Turret => "a turret (test turrets' characteristics cannot be set)",
                    EntityType::Chest => "a chest (test scenarios have none)",
                    EntityType::Mob => "a boss or mob (test scenarios have none)",
                    _ => "an entity a test scenario cannot hold",
                };
                issues.push(blocking(&e.name, format!("is {what}")));
            }
        }
        let leek_entities: Vec<&Entity> = entities
            .iter()
            .copied()
            .filter(|e| e.entity_type() == EntityType::Leek)
            .collect();
        let teams: BTreeSet<i32> = leek_entities.iter().map(|e| e.team).collect();
        let battle_royale = FightType::from(src.fight_type) == FightType::BattleRoyale;
        if !battle_royale && teams.iter().any(|t| !(1..=2).contains(t)) {
            issues.push(blocking(
                "teams",
                format!("teams {teams:?}: a test scenario has two"),
            ));
        }
        if let Some((_, limit)) = scenario {
            let too_many = if battle_royale {
                leek_entities.len() > limit
            } else {
                [1, 2]
                    .iter()
                    .any(|t| leek_entities.iter().filter(|e| e.team == *t).count() > limit)
            };
            if too_many {
                issues.push(blocking(
                    "teams",
                    format!(
                        "more leeks than a {} test scenario takes ({limit})",
                        sum.fight_type_name
                    ),
                ));
            }
        }
        if leek_entities.is_empty() {
            issues.push(blocking("teams", "no leek in the fight"));
        }
        // Who owns the leeks, and their AIs.
        let farmers: BTreeSet<i64> = if options.ai.is_some() {
            BTreeSet::new()
        } else {
            leek_entities.iter().map(|e| e.farmer).collect()
        };
        let owners = owners(self, account, &farmers).await?;
        let site_ids = site_leek_ids(&record, &leek_entities);
        let mut leeks = Vec::new();
        for e in &leek_entities {
            let data = leek_data(e, &mut issues);
            let owner = owners.farmers.get(&e.farmer);
            let current = owner.and_then(|(_, ais)| {
                site_ids
                    .get(&e.id)
                    .and_then(|id| ais.get(&id.to_string()))
                    .cloned()
            });
            let (ai, origin) = if let Some(ai) = &options.ai {
                (Some(ai.clone()), "--ai".to_owned())
            } else if let Some(path) = current.filter(|p| owners.files.contains_key(p)) {
                (Some(path), "the leek's current AI".to_owned())
            } else if let Some(fallback) = &options.fallback_ai {
                (Some(fallback.clone()), "fallback".to_owned())
            } else {
                (None, "unknown".to_owned())
            };
            match (&ai, origin.as_str()) {
                (None, _) => issues.push(blocking(
                    &e.name,
                    if owner.is_some() {
                        "its AI is not on the account: pass an AI (--ai or --fallback-ai)"
                    } else {
                        "its AI is not known (another farmer's, or a generated fight): pass \
                         --ai or --fallback-ai"
                    },
                )),
                (Some(path), "the leek's current AI") => issues.push(approximation(
                    &e.name,
                    format!(
                        "plays with its current AI `{path}`; a fight record does not say which \
                         AI it fought with"
                    ),
                )),
                (Some(path), "fallback") => issues.push(approximation(
                    &e.name,
                    format!("plays with `{path}` instead of its own AI"),
                )),
                _ => {}
            }
            if let Some(path) = &ai {
                match owners.files.get(path) {
                    None => issues.push(blocking(
                        &e.name,
                        format!("AI `{path}` is not a file of account `{account}`"),
                    )),
                    Some(false) => issues.push(approximation(
                        &e.name,
                        format!("AI `{path}` does not compile on the account"),
                    )),
                    Some(true) => {}
                }
            }
            let scenario_team = if battle_royale || e.team <= 1 { 0 } else { 1 };
            leeks.push(ReproLeek {
                entity: e.id,
                name: e.name.clone(),
                team: e.team,
                scenario_team,
                farmer: e.farmer,
                owner: owner.map(|(a, _)| a.clone()),
                level: e.level,
                data,
                ai,
                ai_origin: origin,
                cell: e.cell,
            });
        }
        if leek_entities.iter().any(|e| {
            e.equipment
                .as_ref()
                .is_some_and(|eq| !eq.components.is_empty())
        }) {
            issues.push(approximation(
                "components",
                "test leeks have no components: their characteristics are given with the \
                 components' included",
            ));
        }
        issues.push(approximation(
            "identity",
            "the leeks are test leeks of the account: AIs see other leek and farmer ids and \
             names, and no registers",
        ));
        let fixed_map = src.data.map.id.is_some_and(|id| id != 0) || src.data.map.pattern.is_some();
        let explicit = options.explicit_map || fixed_map;
        let map = MapPlan {
            mode: if explicit { "explicit" } else { "seed" }.to_owned(),
            obstacles: src
                .data
                .map
                .obstacle_cells()
                .filter(|(_, s)| *s > 0)
                .count(),
            data: explicit.then(|| map_data(&src.data, &leeks)),
        };
        if explicit {
            issues.push(approximation(
                "map",
                if fixed_map {
                    "a fixed map: given as a test map (obstacles and starting cells); the site \
                     skips the random map generation then, so later random events (critical \
                     hits…) differ from the source"
                } else {
                    "explicit test map: obstacles and starting cells are exact, but the random \
                     map generation is skipped, so later random events differ from the source"
                },
            ));
        } else {
            issues.push(approximation(
                "map",
                "no map given: the seed regenerates the source's random map (obstacles and \
                 starting cells), checked after the run",
            ));
        }
        let shareable = !issues.iter().any(|i| i.level == IssueLevel::Blocking);
        let mut r = Reproduction {
            account: account.to_lowercase(),
            source: sum,
            scenario_type: scenario.map(|(t, _)| t),
            seed,
            map,
            leeks,
            issues,
            shareable,
            calls: Vec::new(),
            missing_credentials: Vec::new(),
        };
        if r.shareable {
            let (calls, missing) = self.reproduction_calls(&r).await?;
            r.calls = calls;
            r.missing_credentials = missing;
        }
        Ok(r)
    }

    /// The calls of a reproduction, each with its credential (or the session, listed as
    /// missing when the account has none).
    async fn reproduction_calls(&self, r: &Reproduction) -> Result<(Vec<Call>, Vec<String>)> {
        let account = r.account.as_str();
        let mut creds: BTreeMap<&str, Credential> = BTreeMap::new();
        let mut missing: Vec<(String, Vec<&str>)> = Vec::new();
        let endpoints = [
            "test-leek/new",
            "test-leek/update",
            "test-map/new",
            "test-map/update",
            "test-scenario/new",
            "test-scenario/update",
            "test-scenario/add-leek",
            "ai/test-scenario",
        ];
        for endpoint in endpoints {
            match self.credential(account, endpoint).await {
                Ok((via, _)) => {
                    creds.insert(endpoint, via);
                }
                Err(Error::NeedsScope { needed, hint, .. }) => {
                    let key = format!("needs {needed}{hint}");
                    match missing.iter_mut().find(|(k, _)| *k == key) {
                        Some((_, list)) => list.push(endpoint),
                        None => missing.push((key, vec![endpoint])),
                    }
                    creds.insert(endpoint, Credential::Session);
                }
                Err(e) => return Err(e),
            }
        }
        let mut calls: Vec<Call> = Vec::new();
        let call = |endpoint: &str, params: Vec<Param>, note: String| Call {
            account: account.to_owned(),
            via: creds[endpoint],
            scope: crate::scope::scope_of(endpoint),
            method: HttpMethod::Post,
            endpoint: endpoint.to_owned(),
            params,
            note,
        };
        let text = |name: &str, v: String| Param {
            name: name.to_owned(),
            value: ParamValue::Text(v),
        };
        let from = |name: &str, call: usize, pointer: &str| Param {
            name: name.to_owned(),
            value: ParamValue::FromCall {
                call,
                pointer: pointer.to_owned(),
            },
        };
        let mut leek_calls = Vec::new();
        for l in &r.leeks {
            leek_calls.push(calls.len());
            calls.push(call(
                "test-leek/new",
                vec![text("name", l.name.clone())],
                format!("create test leek `{}`", l.name),
            ));
            let created = calls.len() - 1;
            calls.push(call(
                "test-leek/update",
                vec![from("id", created, "/id"), text("data", l.data.to_string())],
                format!(
                    "set `{}`: level {}, characteristics, {} weapons, {} chips",
                    l.name,
                    l.level,
                    l.data["weapons"].as_array().map_or(0, Vec::len),
                    l.data["chips"].as_array().map_or(0, Vec::len),
                ),
            ));
        }
        let label = if r.source.id > 0 {
            format!("Fight {}", r.source.id)
        } else {
            "Generated fight".to_owned()
        };
        let mut map_call = None;
        if let Some(data) = &r.map.data {
            map_call = Some(calls.len());
            calls.push(call(
                "test-map/new",
                vec![text("name", label.clone())],
                format!("create test map `{label}`"),
            ));
            calls.push(call(
                "test-map/update",
                vec![
                    from("id", calls.len() - 1, "/id"),
                    text("data", data.to_string()),
                ],
                format!(
                    "set its {} obstacles and the teams' starting cells",
                    r.map.obstacles
                ),
            ));
        }
        let scenario_call = calls.len();
        calls.push(call(
            "test-scenario/new",
            vec![text("name", label.clone())],
            format!("create test scenario `{label}`"),
        ));
        let mut data = json!({"type": r.scenario_type, "seed": r.seed});
        let data_param = match map_call {
            Some(m) => {
                data["map"] = Value::Null;
                Param {
                    name: "data".to_owned(),
                    value: ParamValue::Json {
                        value: data,
                        fills: vec![JsonFill {
                            at: "/map".to_owned(),
                            call: m,
                            pointer: "/id".to_owned(),
                        }],
                    },
                }
            }
            None => text("data", data.to_string()),
        };
        calls.push(call(
            "test-scenario/update",
            vec![from("id", scenario_call, "/id"), data_param],
            format!(
                "fight type {}, seed {}{}",
                r.source.fight_type_name,
                r.seed.unwrap_or(0),
                if map_call.is_some() {
                    ", the test map"
                } else {
                    ", map from the seed"
                }
            ),
        ));
        for (l, &created) in r.leeks.iter().zip(&leek_calls) {
            let ai = l.ai.clone().unwrap_or_default();
            calls.push(call(
                "test-scenario/add-leek",
                vec![
                    from("scenario_id", scenario_call, "/id"),
                    from("leek", created, "/id"),
                    text("team", l.scenario_team.to_string()),
                    text("ai", ai.clone()),
                ],
                format!(
                    "add `{}` to team {} with `{ai}`",
                    l.name,
                    l.scenario_team + 1
                ),
            ));
        }
        let tester = r
            .leeks
            .first()
            .and_then(|l| l.ai.clone())
            .unwrap_or_default();
        calls.push(call(
            "ai/test-scenario",
            vec![
                from("scenario_id", scenario_call, "/id"),
                text("ai_id", tester),
            ],
            "run the test fight (answers its id)".to_owned(),
        ));
        // Only the endpoints the calls use.
        let missing = missing
            .into_iter()
            .filter_map(|(what, mut list)| {
                list.retain(|e| calls.iter().any(|c| c.endpoint == *e));
                let verb = if list.len() == 1 { "needs" } else { "need" };
                let what = what.replacen("needs", verb, 1);
                (!list.is_empty())
                    .then(|| format!("account `{account}`: {} {what}", list.join(", ")))
            })
            .collect();
        Ok((calls, missing))
    }

    /// The official fight a reproduction plan created and, once the site has generated it,
    /// its comparison with the source. Waits up to `wait` for the fight to finish. Reads
    /// only.
    pub async fn reproduction_result(
        &self,
        plan_id: &str,
        wait: Duration,
    ) -> Result<ReproductionResult> {
        let plan = self.plan_by_id(plan_id)?;
        let crate::plan::Request::FightReproduce { source, .. } = &plan.request else {
            return Err(Error::Refused(format!(
                "plan `{plan_id}` is a `{}`, not a fight reproduction",
                plan.action
            )));
        };
        let outcome = self
            .store()
            .plan(plan_id)?
            .and_then(|row| row.result)
            .ok_or_else(|| {
                Error::Refused(format!(
                    "plan `{plan_id}` has not run (state {})",
                    plan.state
                ))
            })?;
        let fight_id = outcome
            .get("results")
            .and_then(Value::as_array)
            .and_then(|r| r.last())
            .and_then(|r| r.pointer("/response/fight"))
            .and_then(Value::as_u64)
            .ok_or_else(|| {
                Error::Refused(format!(
                    "plan `{plan_id}` did not run the test fight (state {})",
                    plan.state
                ))
            })?;
        let deadline = std::time::Instant::now() + wait;
        let fight = loop {
            let v = self.fight_value(fight_id, false).await?;
            let finished = int(&v, "status").is_some_and(|s| s == 2);
            if finished || std::time::Instant::now() >= deadline {
                break finished.then_some(v);
            }
            tokio::time::sleep(Duration::from_secs(2)).await;
        };
        let source_value = self.source_value(source).await?;
        let source_id = source_value.get("id").and_then(Value::as_u64).unwrap_or(0);
        let comparison = match &fight {
            Some(v) => Some(compare_values(&source_value, v)?),
            None => None,
        };
        Ok(ReproductionResult {
            plan_id: plan_id.to_owned(),
            source_id,
            fight_id,
            url: fight_url(fight_id),
            finished: fight.is_some(),
            comparison,
        })
    }

    /// Compares two fights (ids or records): winner, map, leeks and logs. Reads only.
    pub async fn compare_fights(
        &self,
        a: &FightSource,
        b: &FightSource,
    ) -> Result<FightComparison> {
        let a = self.source_value(a).await?;
        let b = self.source_value(b).await?;
        compare_values(&a, &b)
    }
}

fn compare_values(a: &Value, b: &Value) -> Result<FightComparison> {
    Ok(compare(&parse_source(a)?, &parse_source(b)?))
}

/// The turn an action index falls in (the last `NewTurn` before it).
fn turn_at(actions: &[Action], index: usize) -> i32 {
    actions[..index.min(actions.len())]
        .iter()
        .rev()
        .find_map(|a| match a {
            Action::NewTurn { turn } => Some(*turn),
            _ => None,
        })
        .unwrap_or(0)
}

fn compare(a: &Source, b: &Source) -> FightComparison {
    let mut map_differences = Vec::new();
    let oa: BTreeMap<u32, i32> = a.data.map.obstacle_cells().collect();
    let ob: BTreeMap<u32, i32> = b.data.map.obstacle_cells().collect();
    if oa != ob {
        let only_a = oa.keys().filter(|c| !ob.contains_key(c)).count();
        let only_b = ob.keys().filter(|c| !oa.contains_key(c)).count();
        map_differences.push(format!(
            "obstacles: {} vs {} ({only_a} only in the first, {only_b} only in the second)",
            oa.len(),
            ob.len()
        ));
    }
    let leeks = |s: &Source| -> BTreeMap<i32, Entity> {
        s.data
            .leeks
            .iter()
            .filter(|e| !e.summon)
            .map(|e| (e.id, e.clone()))
            .collect()
    };
    let (la, lb) = (leeks(a), leeks(b));
    let mut leek_differences = Vec::new();
    for (id, ea) in &la {
        let Some(eb) = lb.get(id) else {
            leek_differences.push(format!("entity {id} ({}) only in the first", ea.name));
            continue;
        };
        if ea.cell != eb.cell {
            map_differences.push(format!(
                "entity {id} ({}) starts on {:?} vs {:?}",
                ea.name, ea.cell, eb.cell
            ));
        }
        let mut what = Vec::new();
        if ea.team != eb.team {
            what.push(format!("team {} vs {}", ea.team, eb.team));
        }
        if ea.level != eb.level {
            what.push(format!("level {} vs {}", ea.level, eb.level));
        }
        if ea.stats() != eb.stats() {
            what.push("characteristics".to_owned());
        }
        let items = |e: &Entity| {
            e.equipment.as_ref().map(|q| {
                (
                    q.weapons.iter().map(|w| w.raw()).collect::<Vec<_>>(),
                    q.chips.iter().map(|c| c.raw()).collect::<Vec<_>>(),
                )
            })
        };
        let (ia, ib) = (items(ea), items(eb));
        if ia.as_ref().map(|i| &i.0) != ib.as_ref().map(|i| &i.0) {
            what.push("weapons".to_owned());
        }
        if ia.as_ref().map(|i| &i.1) != ib.as_ref().map(|i| &i.1) {
            what.push("chips".to_owned());
        }
        if !what.is_empty() {
            leek_differences.push(format!("entity {id} ({}): {}", ea.name, what.join(", ")));
        }
    }
    for (id, eb) in &lb {
        if !la.contains_key(id) {
            leek_differences.push(format!("entity {id} ({}) only in the second", eb.name));
        }
    }
    let (xa, xb) = (&a.data.actions, &b.data.actions);
    let common = xa.iter().zip(xb).take_while(|(x, y)| x == y).count();
    let identical = common == xa.len() && common == xb.len();
    let divergence = (!identical).then(|| Divergence {
        index: common,
        turn: turn_at(xa, common),
        a: xa.get(common).and_then(|x| serde_json::to_value(x).ok()),
        b: xb.get(common).and_then(|x| serde_json::to_value(x).ok()),
    });
    let same_winner = a.winner == b.winner;
    let same_map = map_differences.is_empty();
    let verdict = if identical && same_map && leek_differences.is_empty() {
        "exact: same map, leeks and log".to_owned()
    } else {
        let mut parts = vec![if same_winner {
            "same winner".to_owned()
        } else {
            format!("different winner ({} vs {})", a.winner, b.winner)
        }];
        if !same_map {
            parts.push("different map".to_owned());
        }
        if !leek_differences.is_empty() {
            parts.push(format!("{} leek difference(s)", leek_differences.len()));
        }
        match &divergence {
            Some(d) => parts.push(format!(
                "logs part at action {} (turn {}) after {common} identical actions",
                d.index, d.turn
            )),
            None => parts.push("identical logs".to_owned()),
        }
        parts.join("; ")
    };
    FightComparison {
        a: brief(a),
        b: brief(b),
        same_winner,
        same_map,
        map_differences,
        leek_differences,
        common_actions: common,
        identical,
        divergence,
        verdict,
    }
}

/// The plan of a reproduction: its calls, refused when the fight is not shareable or a
/// credential is missing.
pub(crate) async fn reproduce_draft(
    m: &Manager,
    account: &str,
    source: &FightSource,
    options: &ReproduceOptions,
) -> Result<Draft> {
    let r = m.reproduction(account, source, options).await?;
    if !r.shareable {
        let reasons: Vec<String> = r
            .issues
            .iter()
            .filter(|i| i.level == IssueLevel::Blocking)
            .map(|i| format!("{}: {}", i.subject, i.message))
            .collect();
        return Err(Error::Refused(format!(
            "not shareable as a test fight: {}",
            reasons.join("; ")
        )));
    }
    if !r.missing_credentials.is_empty() {
        // The typed error (with its hint) of the first endpoint lacking a credential.
        for c in &r.calls {
            m.credential(account, &c.endpoint).await?;
        }
    }
    let mut changes: Vec<Change> = r
        .leeks
        .iter()
        .map(|l| {
            Change::new(
                format!("{} · test leek `{}`", r.account, l.name),
                "-",
                format!(
                    "level {}, team {}, AI `{}`",
                    l.level,
                    l.scenario_team + 1,
                    l.ai.as_deref().unwrap_or("-")
                ),
            )
        })
        .collect();
    if r.map.data.is_some() {
        changes.push(Change::new(
            format!("{} · test map", r.account),
            "-",
            format!("{} obstacles", r.map.obstacles),
        ));
    }
    changes.push(Change::new(
        format!("{} · test scenario", r.account),
        "-",
        format!(
            "{} fight, seed {}, map {}",
            r.source.fight_type_name,
            r.seed.unwrap_or(0),
            r.map.mode
        ),
    ));
    changes.push(Change::new(
        format!("{} · test fight", r.account),
        "-",
        if r.source.id > 0 {
            format!("reproduction of fight {}", r.source.id)
        } else {
            "reproduction of the record".to_owned()
        },
    ));
    let warnings = r
        .issues
        .iter()
        .map(|i| format!("{}: {}", i.subject, i.message))
        .collect();
    let mut inputs = serde_json::to_value(&r).map_err(manager_store::StoreError::from)?;
    if let Some(o) = inputs.as_object_mut() {
        o.remove("calls");
    }
    Ok(Draft {
        inputs,
        calls: r.calls,
        changes,
        warnings,
        ..Draft::default()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn record(winner: i64, actions: Value) -> Value {
        json!({
            "id": 5, "type": 1, "context": 2, "status": 2, "seed": 42, "winner": winner,
            "report": {"duration": 3, "win": winner},
            "leeks1": [{"id": 101, "name": "A", "level": 10, "farmer": 7}],
            "leeks2": [{"id": 202, "name": "B", "level": 10, "farmer": 9}],
            "data": {
                "version": 1,
                "map": {"width": 18, "height": 18, "type": 1, "obstacles": {"10": 1, "40": 2}},
                "leeks": [
                    {"id": 0, "name": "A", "type": 0, "team": 1, "farmer": 7, "level": 10,
                     "summon": false, "cellPos": 100, "life": 500, "strength": 10, "wisdom": 0,
                     "agility": 0, "resistance": 0, "science": 0, "magic": 0,
                     "frequency": 100, "cores": 2, "ram": 6, "tp": 10, "mp": 3,
                     "equipment": {"weapons": [37], "chips": [1], "components": []}},
                    {"id": 1, "name": "B", "type": 0, "team": 2, "farmer": 9, "level": 10,
                     "summon": false, "cellPos": 300, "life": 400, "strength": 0, "wisdom": 0,
                     "agility": 0, "resistance": 0, "science": 0, "magic": 0,
                     "frequency": 100, "cores": 2, "ram": 6, "tp": 10, "mp": 3,
                     "equipment": {"weapons": [], "chips": [], "components": []}}
                ],
                "actions": actions,
                "dead": {}, "ops": {}
            }
        })
    }

    #[test]
    fn identical_fights_compare_exact() {
        let a = record(1, json!([[0], [6, 1], [7, 0], [8, 0, 10, 3]]));
        let c = compare_values(&a, &a).unwrap();
        assert!(c.identical && c.same_map && c.same_winner);
        assert_eq!(c.common_actions, 4);
        assert!(c.verdict.starts_with("exact"), "{}", c.verdict);
    }

    #[test]
    fn divergence_is_located_by_turn() {
        let a = record(
            1,
            json!([[0], [6, 1], [7, 0], [6, 2], [7, 1], [8, 1, 10, 3]]),
        );
        let mut b = record(2, json!([[0], [6, 1], [7, 0], [6, 2], [7, 0]]));
        b["data"]["map"]["obstacles"] = json!({"10": 1});
        let c = compare_values(&a, &b).unwrap();
        assert!(!c.identical && !c.same_winner && !c.same_map);
        assert_eq!(c.common_actions, 4);
        let d = c.divergence.unwrap();
        assert_eq!((d.index, d.turn), (4, 2));
        assert!(c.verdict.contains("different winner"), "{}", c.verdict);
    }

    #[test]
    fn leek_data_and_limits() {
        let r = record(1, json!([]));
        let src = parse_source(&r).unwrap();
        let mut issues = Vec::new();
        let d = leek_data(&src.data.leeks[0], &mut issues);
        assert!(issues.is_empty(), "{issues:?}");
        assert_eq!(d["weapons"], json!([37]));
        assert_eq!(d["chips"], json!([1]));
        assert_eq!(d["life"], 500);
        assert_eq!(d["level"], 10);
        let mut e = src.data.leeks[0].clone();
        e.frequency = 50;
        leek_data(&e, &mut issues);
        assert_eq!(issues.len(), 1);
        assert_eq!(issues[0].level, IssueLevel::Blocking);
    }

    #[test]
    fn explicit_map_lists_obstacles_and_cells() {
        let r = record(1, json!([]));
        let src = parse_source(&r).unwrap();
        let leeks: Vec<ReproLeek> = src
            .data
            .leeks
            .iter()
            .map(|e| ReproLeek {
                entity: e.id,
                name: e.name.clone(),
                team: e.team,
                scenario_team: u8::from(e.team == 2),
                farmer: e.farmer,
                owner: None,
                level: e.level,
                data: Value::Null,
                ai: None,
                ai_origin: String::new(),
                cell: e.cell,
            })
            .collect();
        assert_eq!(
            map_data(&src.data, &leeks),
            json!({"obstacles": {"10": 1, "40": 2}, "team1": [100], "team2": [300]})
        );
    }

    #[test]
    fn sources_parse() {
        assert_eq!(FightSource::parse("123").unwrap(), FightSource::Fight(123));
        assert_eq!(
            FightSource::parse("https://leekwars.com/fight/55/").unwrap(),
            FightSource::Fight(55)
        );
        assert_eq!(FightSource::parse("#9").unwrap(), FightSource::Fight(9));
        assert!(FightSource::parse("/nonexistent/record.json").is_err());
    }
}
