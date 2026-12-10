//! Boss fights: the bosses, an estimate of the odds of beating one with a set of leeks, the
//! choice of boss and participants, and boss fights as plans.
//!
//! Facts (service list, official client, `boss/get-all`, fight records):
//!
//! - `GET boss/get-all` (`base`) lists the bosses: `id`, `name`, `level` (Nasu Samurai 1,
//!   level 100; Fennel King 2, level 200; Evil Pumpkin 3, level 300; the Fennel & Pumpkin
//!   event boss 1023, level 300).
//! - `POST garden/start-boss-fight` (`boss_id`, `participants`: a JSON array of the account's
//!   leek ids; `player`) starts a fight of those leeks against the boss and its mobs. The
//!   official client sends the farmer's own leeks of its squad (at most 8 leeks in a squad;
//!   squads with other farmers are websocket-only). `-batch` (`count`) is LW+ only.
//! - A boss fight costs **one garden fight** (the `fights` counter solo and farmer fights
//!   share) per farmer, whatever the number of leeks; the client disables bosses at 0 fights.
//!   No boss counter, cooldown or level requirement was found.
//! - A boss fight's record has type 4 and `boss_name`; the report gives each leek's `level`,
//!   experience and `resources` (dropped items, template → quantity). No loot table is
//!   published: the drops seen are resources of the boss's theme (Nasu: flower, wrench,
//!   eggplant flesh, topaz, habs boxes…; Fennel: sliced fennel; Pumpkin: seeds, lantern).
//!
//! The mobs' AIs and items are the server's and unpublished: a boss fight cannot be simulated
//! exactly. `leekwars-boss` (generator) plays new ones with mob AIs rebuilt from real records
//! (boss mechanics as recorded, fighters approximated): [`SimBossPredictor`] (feature `lab`)
//! gives odds from those simulations. Without a [`BossPredictor`] the odds come from the
//! built-in [`dominance_estimate`] over the account's own recorded boss fights.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

use leekwars_api::CachePolicy;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::error::{Error, Result};
use crate::manager::Manager;
use crate::plan::{Call, Change, Cost, Draft, HttpMethod};

/// Most leeks a boss fight takes (a squad's size).
pub const MAX_PARTICIPANTS: usize = 8;

/// The default lowest estimated probability of winning a boss fight is started with.
pub const DEFAULT_MIN_WIN: f64 = 0.8;

/// A boss (`boss/get-all`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Boss {
    /// Boss id (`boss_id`).
    pub id: u64,
    /// Name (`nasu_samurai`, …).
    pub name: String,
    /// Level.
    pub level: u16,
}

impl Boss {
    /// How much a win is worth, for choosing between bosses: no loot table is published, and
    /// the deeper bosses drop the rarer resources, so the boss's level in hundreds.
    pub fn value(&self) -> f64 {
        f64::from(self.level.max(100)) / 100.0
    }

    /// Whether `key` names the boss (id or name, any case).
    pub fn named(&self, key: &str) -> bool {
        key == self.id.to_string() || key.eq_ignore_ascii_case(&self.name)
    }
}

/// A leek that can take part in a boss fight.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct BossLeek {
    /// Leek id.
    pub id: u64,
    /// Name.
    pub name: String,
    /// Level.
    pub level: u16,
}

/// A recorded boss fight, as evidence for the estimate.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct BossRecord {
    /// Fight id.
    pub fight: u64,
    /// Boss name.
    pub boss: String,
    /// The levels of the players' side.
    pub levels: Vec<u16>,
    /// The players won.
    pub won: bool,
}

/// The odds of beating a boss with a set of leeks.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct BossEstimate {
    /// Probability of winning (0 to 1).
    pub probability: f64,
    /// Where it comes from (`history` or the predictor's name).
    pub method: String,
    /// The evidence, in words.
    pub evidence: String,
}

/// Plugs a boss fight predictor (e.g. a lab simulation with mob AIs) into boss fights.
pub trait BossPredictor: Send + Sync + fmt::Debug {
    /// Name shown in plans.
    fn name(&self) -> &str;
    /// Probability (0 to 1) that `participants` beat `boss`; `None` when it cannot tell (the
    /// built-in estimate is used then).
    fn win_probability(&self, account: &str, boss: &Boss, participants: &[BossLeek])
    -> Option<f64>;
}

/// Levels from the highest.
fn sorted(levels: &[u16]) -> Vec<u16> {
    let mut l = levels.to_vec();
    l.sort_unstable_by(|a, b| b.cmp(a));
    l
}

/// Whether a side is at most as strong as another by levels: no more leeks, and, both sorted
/// from the highest, each level at most the other's.
pub fn weaker_or_equal(a: &[u16], b: &[u16]) -> bool {
    let (a, b) = (sorted(a), sorted(b));
    a.len() <= b.len() && a.iter().zip(&b).all(|(x, y)| x <= y)
}

/// The built-in estimate: among the recorded fights against `boss`, the **wins of sides at
/// most as strong** as `levels` (they would be won again) and the **losses of sides at least
/// as strong** (they would be lost again), with Laplace's rule: (wins + 1) / (wins +
/// losses + 2). Without evidence it is 1/2; it takes three such wins without a loss to reach 0.8.
/// Levels stand for strength: builds and AIs are assumed to be the account's own, which is
/// why only the account's fights count.
pub fn dominance_estimate(records: &[BossRecord], boss: &str, levels: &[u16]) -> BossEstimate {
    let mut wins = 0u32;
    let mut losses = 0u32;
    let mut seen = BTreeSet::new();
    for r in records.iter().filter(|r| r.boss == boss) {
        if !seen.insert(r.fight) {
            continue;
        }
        if r.won && weaker_or_equal(&r.levels, levels) {
            wins += 1;
        } else if !r.won && weaker_or_equal(levels, &r.levels) {
            losses += 1;
        }
    }
    let p = f64::from(wins + 1) / f64::from(wins + losses + 2);
    BossEstimate {
        probability: p,
        method: "history".into(),
        evidence: if wins + losses == 0 {
            "no recorded fight of the account to compare with".into()
        } else {
            format!(
                "{wins} win{} by sides at most as strong, {losses} loss{} by sides at least as strong",
                if wins == 1 { "" } else { "s" },
                if losses == 1 { "" } else { "es" }
            )
        },
    }
}

/// A boss and the participants chosen to fight it, with the odds.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct BossChoice {
    /// The boss.
    pub boss: Boss,
    /// The leeks.
    pub participants: Vec<BossLeek>,
    /// The odds.
    pub estimate: BossEstimate,
    /// Expected value of a fight: probability × the boss's [`Boss::value`].
    pub expected: f64,
}

/// For each boss, the participant set (non-empty subsets of `leeks`, at most
/// [`MAX_PARTICIPANTS`]) with the best odds (ties: more leeks, they all gain experience);
/// sorted by expected value, best first.
pub fn best_per_boss(
    bosses: &[Boss],
    leeks: &[BossLeek],
    estimate: impl Fn(&Boss, &[BossLeek]) -> BossEstimate,
) -> Vec<BossChoice> {
    let mut leeks: Vec<BossLeek> = leeks.to_vec();
    // The strongest leeks first; at most 8 are considered (2^8 − 1 sets).
    leeks.sort_by(|a, b| b.level.cmp(&a.level).then(a.id.cmp(&b.id)));
    leeks.truncate(MAX_PARTICIPANTS);
    let n = leeks.len();
    let mut out = Vec::new();
    for boss in bosses {
        let mut best: Option<BossChoice> = None;
        for mask in 1u32..(1 << n) {
            let set: Vec<BossLeek> = (0..n)
                .filter(|i| mask & (1 << i) != 0)
                .map(|i| leeks[i].clone())
                .collect();
            let e = estimate(boss, &set);
            let better = best.as_ref().is_none_or(|b| {
                e.probability > b.estimate.probability + 1e-9
                    || ((e.probability - b.estimate.probability).abs() <= 1e-9
                        && set.len() > b.participants.len())
            });
            if better {
                best = Some(BossChoice {
                    expected: e.probability * boss.value(),
                    boss: boss.clone(),
                    participants: set,
                    estimate: e,
                });
            }
        }
        out.extend(best);
    }
    out.sort_by(|a, b| b.expected.total_cmp(&a.expected));
    out
}

/// What an account could do against the bosses: the best choice per boss.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct BossOptions {
    /// Account.
    pub account: String,
    /// Garden fights left (a boss fight costs one).
    pub fights_left: u32,
    /// The leeks considered.
    pub leeks: Vec<BossLeek>,
    /// Recorded boss fights of the account used as evidence.
    pub records: usize,
    /// The best choice per boss, best expected value first.
    pub choices: Vec<BossChoice>,
}

/// The boss fights of a fight record's players' side, if the record is one and the account's
/// farmer took part.
pub(crate) fn record_of(v: &Value, farmer: u64) -> Option<BossRecord> {
    if v.get("type").and_then(Value::as_i64) != Some(4) {
        return None;
    }
    let ours = match v.get("farmers1") {
        Some(Value::Object(m)) => m.keys().any(|k| k == &farmer.to_string()),
        Some(Value::Array(a)) => a.iter().any(|f| {
            f.as_u64() == Some(farmer) || f.get("id").and_then(Value::as_u64) == Some(farmer)
        }),
        _ => false,
    } || v.get("starter").and_then(Value::as_u64) == Some(farmer);
    if !ours {
        return None;
    }
    let winner = v.get("winner").and_then(Value::as_i64)?;
    if v.get("status")
        .and_then(Value::as_i64)
        .is_some_and(|s| s < 1)
    {
        return None;
    }
    let levels: Vec<u16> = v
        .get("leeks1")?
        .as_array()?
        .iter()
        .filter_map(|l| l.get("level").and_then(Value::as_u64))
        .filter_map(|l| u16::try_from(l).ok())
        .collect();
    Some(BossRecord {
        fight: v.get("id")?.as_u64()?,
        boss: v.get("boss_name")?.as_str()?.to_owned(),
        levels,
        won: winner == 1,
    })
}

impl Manager {
    /// The bosses (`boss/get-all`).
    pub async fn bosses(&self) -> Result<Vec<Boss>> {
        #[derive(Deserialize)]
        struct R {
            bosses: Vec<Boss>,
        }
        let r: R = self
            .base_client()
            .get("boss/get-all", CachePolicy::Bypass)
            .await?;
        Ok(r.bosses)
    }

    /// The boss fights of the fight corpus (`[workspace] fights_dir`), read once.
    fn corpus_boss_fights(&self) -> &[Value] {
        self.boss_corpus().get_or_init(|| {
            let Some(dir) = &self.config().workspace.fights_dir else {
                return Vec::new();
            };
            if !dir.exists() {
                return Vec::new();
            }
            let corpus = leekwars_fightlog::corpus::Corpus::new(dir);
            match corpus.raw_records() {
                Ok(records) => records
                    .flatten()
                    .filter(|v| v.get("type").and_then(Value::as_i64) == Some(4))
                    .map(|mut v| {
                        // Only what the estimate reads.
                        if let Value::Object(map) = &mut v {
                            map.retain(|k, _| {
                                matches!(
                                    k.as_str(),
                                    "id" | "type"
                                        | "winner"
                                        | "status"
                                        | "boss_name"
                                        | "farmers1"
                                        | "starter"
                                        | "leeks1"
                                )
                            });
                        }
                        v
                    })
                    .collect(),
                Err(_) => Vec::new(),
            }
        })
    }

    /// The account's recorded boss fights: the fight corpus (`[workspace] fights_dir`, fights
    /// the account's farmer took part in) and the boss fights the manager ran.
    pub(crate) fn boss_records(&self, account: &str, farmer: u64) -> Result<Vec<BossRecord>> {
        let mut out = Vec::new();
        out.extend(
            self.corpus_boss_fights()
                .iter()
                .filter_map(|v| record_of(v, farmer)),
        );
        for row in self
            .store()
            .plans_run_since("garden.boss", 0)
            .unwrap_or_default()
        {
            if !row.accounts.iter().any(|a| a == account) {
                continue;
            }
            let boss = row
                .body
                .pointer("/inputs/boss/name")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_owned();
            let levels: Vec<u16> = row
                .body
                .pointer("/inputs/levels")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .filter_map(|l| l.as_u64().and_then(|l| u16::try_from(l).ok()))
                .collect();
            for r in row
                .result
                .as_ref()
                .and_then(|r| r.get("results"))
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
            {
                let (Some(fight), Some(winner)) = (
                    r.pointer("/response/fight").and_then(Value::as_u64),
                    r.pointer("/response/generated/winner")
                        .and_then(Value::as_i64),
                ) else {
                    continue;
                };
                if winner >= 0 && !boss.is_empty() {
                    out.push(BossRecord {
                        fight,
                        boss: boss.clone(),
                        levels: levels.clone(),
                        won: winner == 1,
                    });
                }
            }
        }
        Ok(out)
    }

    /// The odds of `participants` against `boss`: the installed [`BossPredictor`]'s, else the
    /// built-in [`dominance_estimate`].
    pub(crate) fn boss_estimate(
        &self,
        account: &str,
        records: &[BossRecord],
        boss: &Boss,
        participants: &[BossLeek],
    ) -> BossEstimate {
        if let Some(p) = self.boss_predictor()
            && let Some(prob) = p.win_probability(account, boss, participants)
        {
            return BossEstimate {
                probability: prob.clamp(0.0, 1.0),
                method: p.name().to_owned(),
                evidence: format!("predictor `{}`", p.name()),
            };
        }
        let levels: Vec<u16> = participants.iter().map(|l| l.level).collect();
        dominance_estimate(records, &boss.name, &levels)
    }

    /// What an account could do against the bosses (reads only): for each boss (all, or
    /// those `bosses` names), the best set of its leeks (all, or those `leeks` names) and the
    /// odds.
    pub async fn boss_options(
        &self,
        account: &str,
        leeks: &[String],
        bosses: &[String],
    ) -> Result<BossOptions> {
        self.boss_options_excluding(account, leeks, bosses, &[])
            .await
    }

    /// [`Manager::boss_options`] leaving some leeks out.
    pub(crate) async fn boss_options_excluding(
        &self,
        account: &str,
        leeks: &[String],
        bosses: &[String],
        exclude: &[u64],
    ) -> Result<BossOptions> {
        let client = self.reader(account).await?;
        let farmer = client.farmer().await?;
        let garden = self.garden(&client).await?;
        let all = self.bosses().await?;
        let wanted: Vec<Boss> = all
            .into_iter()
            .filter(|b| bosses.is_empty() || bosses.iter().any(|k| b.named(k)))
            .collect();
        let mut candidates: Vec<BossLeek> = farmer
            .leeks
            .values()
            .filter(|l| !exclude.contains(&l.id))
            .filter(|l| {
                leeks.is_empty()
                    || leeks.iter().any(|k| {
                        k == "*" || *k == l.id.to_string() || k.eq_ignore_ascii_case(&l.name)
                    })
            })
            .map(|l| BossLeek {
                id: l.id,
                name: l.name.clone(),
                level: l.level,
            })
            .collect();
        candidates.sort_by_key(|l| l.id);
        let records = self.boss_records(account, farmer.id)?;
        let choices = best_per_boss(&wanted, &candidates, |b, set| {
            self.boss_estimate(account, &records, b, set)
        });
        Ok(BossOptions {
            account: account.to_owned(),
            fights_left: u32::try_from(garden.fights.max(0)).unwrap_or(0),
            leeks: candidates,
            records: records.len(),
            choices,
        })
    }
}

/// The plan of boss fights: `count` calls of `garden/start-boss-fight`, refused when the
/// estimated odds are below `min_win`.
pub(crate) async fn boss_draft(
    m: &Manager,
    account: &str,
    boss: u64,
    participants: &[u64],
    count: u32,
    min_win: f64,
) -> Result<Draft> {
    if count == 0 {
        return Err(Error::Refused("0 fights".into()));
    }
    let unique: BTreeSet<u64> = participants.iter().copied().collect();
    if unique.is_empty() || unique.len() != participants.len() {
        return Err(Error::Refused(
            "give each participant once, at least one".into(),
        ));
    }
    if unique.len() > MAX_PARTICIPANTS {
        return Err(Error::Refused(format!(
            "a boss fight takes at most {MAX_PARTICIPANTS} leeks"
        )));
    }
    let client = m.reader(account).await?;
    let farmer = client.farmer().await?;
    let garden = m.garden(&client).await?;
    let b = m
        .bosses()
        .await?
        .into_iter()
        .find(|b| b.id == boss)
        .ok_or_else(|| Error::Refused(format!("no boss {boss}")))?;
    let mut leeks = Vec::new();
    for id in participants {
        let l = farmer
            .leeks
            .values()
            .find(|l| l.id == *id)
            .ok_or_else(|| Error::UnknownLeek {
                account: account.to_owned(),
                leek: id.to_string(),
            })?;
        leeks.push(BossLeek {
            id: l.id,
            name: l.name.clone(),
            level: l.level,
        });
    }
    let available = u32::try_from(garden.fights.max(0)).unwrap_or(0);
    if count > available {
        return Err(Error::Refused(format!(
            "{count} boss fights asked; a boss fight costs a garden fight and `{account}` has {available} left today"
        )));
    }
    let records = m.boss_records(account, farmer.id)?;
    let estimate = m.boss_estimate(account, &records, &b, &leeks);
    if estimate.probability + 1e-9 < min_win {
        return Err(Error::Refused(format!(
            "{} with {}: estimated {:.0} % to win ({}: {}), below the {:.0} % asked",
            b.name,
            names(&leeks),
            estimate.probability * 100.0,
            estimate.method,
            estimate.evidence,
            min_win * 100.0
        )));
    }
    let (via, scope) = m.credential(account, "garden/start-boss-fight").await?;
    let ids = serde_json::to_string(participants).unwrap_or_else(|_| "[]".into());
    let calls = (0..count)
        .map(|i| {
            Call::new(
                account,
                via,
                scope,
                HttpMethod::Post,
                "garden/start-boss-fight",
                &[("boss_id", boss.to_string()), ("participants", ids.clone())],
                format!(
                    "start a fight against {} with {} ({} of {count})",
                    b.name,
                    names(&leeks),
                    i + 1
                ),
            )
        })
        .collect();
    let per_mille = (estimate.probability * 1000.0).round() / 1000.0;
    Ok(Draft {
        inputs: json!({
            "fights_left": available,
            "boss": b,
            "participants": participants,
            "levels": leeks.iter().map(|l| l.level).collect::<Vec<_>>(),
            "estimate": {"probability": per_mille, "method": estimate.method,
                         "evidence": estimate.evidence},
        }),
        calls,
        changes: vec![Change::new(
            format!("{account} · garden fights"),
            available,
            available - count,
        )],
        warnings: vec![format!(
            "estimated {:.0} % to win ({}: {})",
            estimate.probability * 100.0,
            estimate.method,
            estimate.evidence
        )],
        cost: Cost {
            fights: count,
            ..Cost::default()
        },
    })
}

fn names(leeks: &[BossLeek]) -> String {
    leeks
        .iter()
        .map(|l| format!("{} (L{})", l.name, l.level))
        .collect::<Vec<_>>()
        .join(", ")
}

/// Fight ids of a farmer's recent history (to find a boss fight the start did not name).
pub(crate) fn history_ids(farmer: &leekwars_api::Farmer) -> BTreeMap<u64, i32> {
    farmer
        .fight_history
        .iter()
        .map(|f| (f.id, f.kind))
        .collect()
}

/// A [`BossPredictor`] backed by simulation: the participants' builds against the boss's mobs
/// (`leekwars-boss`'s arenas and mob AIs, rebuilt from real records), one AI driving every
/// leek, over a fixed set of seeds; results are cached by boss and participants.
///
/// The mob AIs are a model (their turn-by-turn agreement with real mobs is measured by the
/// generator's `boss-check`), so the probability is an estimate, not a replay.
#[cfg(feature = "lab")]
pub struct SimBossPredictor {
    data: lab_arena::GameData,
    ai: lab_arena::LoadedAi,
    builds: BTreeMap<u64, lab_arena::suite::Build>,
    fights: usize,
    threads: usize,
    cache: std::sync::Mutex<BTreeMap<(String, Vec<u64>), f64>>,
}

#[cfg(feature = "lab")]
impl fmt::Debug for SimBossPredictor {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SimBossPredictor")
            .field("ai", &self.ai.label())
            .field("leeks", &self.builds.len())
            .field("fights", &self.fights)
            .finish_non_exhaustive()
    }
}

#[cfg(feature = "lab")]
impl SimBossPredictor {
    /// A predictor playing `fights` fights per query (on `threads` workers, 0: all CPUs) with
    /// `ai`, the leeks' builds given by leek id.
    pub fn new(
        data: lab_arena::GameData,
        ai: lab_arena::LoadedAi,
        builds: BTreeMap<u64, lab_arena::suite::Build>,
        fights: usize,
        threads: usize,
    ) -> Self {
        SimBossPredictor {
            data,
            ai,
            builds,
            fights: fights.max(1),
            threads,
            cache: std::sync::Mutex::new(BTreeMap::new()),
        }
    }
}

#[cfg(feature = "lab")]
impl BossPredictor for SimBossPredictor {
    fn name(&self) -> &str {
        "simulation"
    }

    fn win_probability(
        &self,
        _account: &str,
        boss: &Boss,
        participants: &[BossLeek],
    ) -> Option<f64> {
        if participants.is_empty() || participants.len() > MAX_PARTICIPANTS {
            return None;
        }
        let key = (
            boss.name.clone(),
            participants.iter().map(|l| l.id).collect::<Vec<_>>(),
        );
        if let Some(&p) = self.cache.lock().ok()?.get(&key) {
            return Some(p);
        }
        let party: Vec<lab_arena::suite::Build> = participants
            .iter()
            .map(|l| {
                self.builds.get(&l.id).map(|b| lab_arena::suite::Build {
                    name: l.name.clone(),
                    ..b.clone()
                })
            })
            .collect::<Option<_>>()?;
        let mut eval = lab_loadout::boss::BossEval::new(
            &self.data.catalog,
            self.ai.clone(),
            &lab_arena::Mode::Interpreter,
            self.threads,
            leekwars_batch::Cancel::new(),
        )
        .ok()?;
        let seeds = lab_loadout::boss::seeds(1, 0, self.fights);
        let score = eval.score(&boss.name, &party, &seeds).ok()??;
        let p = score.rate();
        self.cache.lock().ok()?.insert(key, p);
        Some(p)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rec(fight: u64, boss: &str, levels: &[u16], won: bool) -> BossRecord {
        BossRecord {
            fight,
            boss: boss.into(),
            levels: levels.to_vec(),
            won,
        }
    }

    fn leek(id: u64, level: u16) -> BossLeek {
        BossLeek {
            id,
            name: format!("L{id}"),
            level,
        }
    }

    #[test]
    fn compares_sides_by_levels() {
        assert!(weaker_or_equal(&[100], &[150, 20]));
        assert!(weaker_or_equal(&[100, 90], &[90, 100]));
        assert!(!weaker_or_equal(&[100, 90], &[200]));
        assert!(!weaker_or_equal(&[201], &[200, 200]));
    }

    #[test]
    fn estimates_from_dominated_fights() {
        let none = dominance_estimate(&[], "nasu_samurai", &[300]);
        assert!((none.probability - 0.5).abs() < 1e-9);
        let records = [
            rec(1, "nasu_samurai", &[250], true),
            rec(2, "nasu_samurai", &[260, 100], true),
            rec(3, "nasu_samurai", &[280], true),
            // A stronger side won: says nothing about a weaker one.
            rec(4, "nasu_samurai", &[301, 301], true),
            // A weaker side lost: says nothing about a stronger one.
            rec(5, "nasu_samurai", &[100], false),
            rec(6, "fennel_king", &[301, 301, 301, 301], false),
            rec(1, "nasu_samurai", &[250], true),
        ];
        let e = dominance_estimate(&records, "nasu_samurai", &[290, 120]);
        assert!((e.probability - 0.8).abs() < 1e-9, "{e:?}");
        assert!(e.evidence.starts_with("3 wins"));
        let f = dominance_estimate(&records, "fennel_king", &[301, 301]);
        assert!((f.probability - 1.0 / 3.0).abs() < 1e-9);
    }

    #[test]
    fn chooses_the_best_set_per_boss() {
        let bosses = [
            Boss {
                id: 1,
                name: "nasu_samurai".into(),
                level: 100,
            },
            Boss {
                id: 2,
                name: "fennel_king".into(),
                level: 200,
            },
        ];
        let records = [
            rec(1, "nasu_samurai", &[200], true),
            rec(2, "nasu_samurai", &[200], true),
            rec(3, "nasu_samurai", &[200], true),
            rec(4, "fennel_king", &[301, 301, 301], false),
        ];
        let leeks = [leek(1, 250), leek(2, 150)];
        let choices = best_per_boss(&bosses, &leeks, |b, set| {
            let levels: Vec<u16> = set.iter().map(|l| l.level).collect();
            dominance_estimate(&records, &b.name, &levels)
        });
        assert_eq!(choices.len(), 2);
        // Nasu: 0.8 with either set containing the level-250 leek; both leeks (more xp).
        assert_eq!(choices[0].boss.id, 1);
        assert_eq!(choices[0].participants.len(), 2);
        assert!((choices[0].estimate.probability - 0.8).abs() < 1e-9);
        // Fennel: one loss by a stronger side, 1/3.
        assert!((choices[1].estimate.probability - 1.0 / 3.0).abs() < 1e-9);
    }

    #[test]
    fn reads_records() {
        let v = json!({"id": 9, "type": 4, "winner": 1, "status": 2, "boss_name": "nasu_samurai",
            "farmers1": {"77": {}}, "leeks1": [{"level": 120}, {"level": 99}]});
        let r = record_of(&v, 77).unwrap();
        assert_eq!((r.fight, r.won, r.levels.clone()), (9, true, vec![120, 99]));
        assert!(record_of(&v, 78).is_none());
        assert!(record_of(&json!({"type": 1}), 77).is_none());
    }
}
