//! Fight records: harvesting the accounts' fights (read-only on the site) into a corpus
//! directory (`YYYY-MM.jsonl.zst` + `sets/`, the private data layout).

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use leekwars_api::CachePolicy;
use leekwars_data::{FightContext, FightType};
use leekwars_fightlog::corpus::Corpus;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::error::{Error, Result};
use crate::manager::Manager;

/// The corpus set harvested fights are added to.
pub const SET: &str = "mine";

/// Fights written to the corpus at a time (each write rewrites the month's file).
pub const HARVEST_CHUNK: usize = 500;

/// Failed fetches after which a queued fight is given up.
pub const MAX_FETCH_ATTEMPTS: u32 = 5;

/// What a harvest found per account.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AccountHarvest {
    /// Account.
    pub account: String,
    /// Finished fights in its histories (farmer and leeks).
    pub seen: usize,
    /// Of those, not in the corpus yet.
    pub new: usize,
    /// Its previous harvest (Unix seconds), if any.
    #[serde(default)]
    pub last_run: Option<i64>,
}

/// The outcome of a harvest.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct HarvestReport {
    /// Corpus directory.
    pub dir: PathBuf,
    /// Per account.
    pub accounts: Vec<AccountHarvest>,
    /// Fights missing from the corpus (all accounts, earlier runs' queue included).
    pub missing: usize,
    /// Of those, queued by earlier runs and no longer in the histories' window.
    #[serde(default)]
    pub queued: usize,
    /// Fights fetched and added (0 in read-only mode).
    pub added: usize,
    /// Fights left for a later run (over the limit).
    pub left: usize,
    /// Fights that could not be fetched.
    pub failed: Vec<u64>,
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
    /// Fight type (`solo`, `farmer`, `team`, `battle_royale`…; the code when unknown).
    pub kind_name: String,
    /// Context code.
    pub context: i32,
    /// Context (`garden`, `test`, `challenge`, `tournament`…; the code when unknown).
    pub context_name: String,
    /// Whether it is over.
    pub finished: bool,
    /// The result for the account (`win`, `defeat`, `draw`), when the site gives it.
    pub result: Option<String>,
    /// Names on the first side.
    pub team1: Vec<String>,
    /// Names on the second side.
    pub team2: Vec<String>,
}

/// The name of a LeekScript constant without its prefix, lower case (`FIGHT_TYPE_SOLO` → `solo`).
fn code_name(constant: Option<&str>, prefix: &str, code: i32) -> String {
    constant
        .and_then(|c| c.strip_prefix(prefix))
        .map_or_else(|| code.to_string(), str::to_lowercase)
}

fn side_names(fight: &serde_json::Map<String, Value>, side: u8) -> Vec<String> {
    ["leeks", "farmers"]
        .iter()
        .find_map(|k| fight.get(&format!("{k}{side}")).and_then(Value::as_array))
        .into_iter()
        .flatten()
        .filter_map(|e| e.get("name").and_then(Value::as_str).map(str::to_owned))
        .collect()
}

fn io(path: &Path) -> impl FnOnce(leekwars_fightlog::corpus::CorpusError) -> Error + '_ {
    move |e| Error::Io {
        path: path.display().to_string(),
        message: e.to_string(),
    }
}

/// Every fight id of every set of a corpus.
fn known_ids(corpus: &Corpus) -> Result<BTreeSet<u64>> {
    let sets = corpus.dir().join("sets");
    let mut ids = BTreeSet::new();
    let entries = match std::fs::read_dir(&sets) {
        Ok(e) => e,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(ids),
        Err(e) => {
            return Err(Error::Io {
                path: sets.display().to_string(),
                message: e.to_string(),
            });
        }
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.extension().is_some_and(|e| e == "ids")
            && let Some(name) = path.file_stem().and_then(|s| s.to_str())
        {
            ids.extend(corpus.set(name).map_err(io(&path))?);
        }
    }
    Ok(ids)
}

impl Manager {
    /// The account's recent fights (the farmer's history), newest first, at most `limit`.
    pub async fn recent_fights(&self, account: &str, limit: usize) -> Result<Vec<FightLine>> {
        let farmer = self.reader(account).await?.farmer().await?;
        let mut fights: Vec<FightLine> = farmer
            .fight_history
            .iter()
            .map(|f| FightLine {
                id: f.id,
                date: f.date,
                kind: f.kind,
                kind_name: code_name(
                    FightType::from(i64::from(f.kind)).constant_name(),
                    "FIGHT_TYPE_",
                    f.kind,
                ),
                context: f.context,
                context_name: code_name(
                    FightContext::from(i64::from(f.context)).constant_name(),
                    "FIGHT_CONTEXT_",
                    f.context,
                ),
                finished: f.is_finished(),
                result: f
                    .other
                    .get("result")
                    .and_then(Value::as_str)
                    .map(str::to_owned),
                team1: side_names(&f.other, 1),
                team2: side_names(&f.other, 2),
            })
            .collect();
        fights.sort_by_key(|f| std::cmp::Reverse((f.date, f.id)));
        fights.truncate(limit);
        Ok(fights)
    }

    /// Harvests the finished fights of the accounts' farmer and leek histories that the
    /// corpus does not have (any set), and adds every harvested id to the `mine` set.
    ///
    /// Incremental: the missing ids are queued in the local store, so fights beyond
    /// `limit` (or that failed to download) are fetched by a later run even after they leave
    /// the site's history window; records are written in chunks of [`HARVEST_CHUNK`] so an
    /// interrupted run keeps what it fetched. Reads only on the site; in read-only mode
    /// nothing is fetched or written and the report gives the counts.
    pub async fn harvest_fights(
        &self,
        accounts: &[String],
        dir: Option<&Path>,
        limit: usize,
    ) -> Result<HarvestReport> {
        self.harvest(accounts, dir, limit, self.is_read_only())
            .await
    }

    /// [`Manager::harvest_fights`], counting only when `count_only` (dry runs).
    pub(crate) async fn harvest(
        &self,
        accounts: &[String],
        dir: Option<&Path>,
        limit: usize,
        count_only: bool,
    ) -> Result<HarvestReport> {
        let dir = dir
            .map(Path::to_path_buf)
            .or_else(|| self.config().workspace.fights_dir.clone())
            .ok_or_else(|| {
                Error::Config("no fight corpus: pass --dir or set [workspace] fights_dir".into())
            })?;
        let corpus = Corpus::new(&dir);
        let known = known_ids(&corpus)?;
        let mut report = HarvestReport {
            dir: dir.clone(),
            accounts: Vec::new(),
            missing: 0,
            queued: 0,
            added: 0,
            left: 0,
            failed: Vec::new(),
        };
        let mut mine = BTreeSet::new();
        // Missing fight → the account whose history listed it.
        let mut missing: BTreeMap<u64, String> = BTreeMap::new();
        let mut fetcher = None;
        let mut seen_counts = Vec::new();
        for account in accounts {
            let client = self.reader(account).await?;
            let farmer = client.farmer().await?;
            let mut ids = BTreeSet::new();
            let history = client
                .farmer_history(farmer.id, CachePolicy::Bypass)
                .await?;
            ids.extend(history.iter().filter(|f| f.is_finished()).map(|f| f.id));
            for leek in farmer.leeks.values() {
                let history = client.leek_history(leek.id, CachePolicy::Bypass).await?;
                ids.extend(history.iter().filter(|f| f.is_finished()).map(|f| f.id));
            }
            let new: Vec<u64> = ids.difference(&known).copied().collect();
            report.accounts.push(AccountHarvest {
                account: account.clone(),
                seen: ids.len(),
                new: new.len(),
                last_run: self.store().last_harvest(account)?,
            });
            seen_counts.push((account.clone(), ids.len()));
            for id in new {
                missing.entry(id).or_insert_with(|| account.clone());
            }
            mine.extend(ids);
            fetcher.get_or_insert(client);
        }
        // What earlier runs left: still wanted unless the corpus got it meanwhile.
        let queue = self.store().queued_fights()?;
        let attempts: BTreeMap<u64, u32> = queue.iter().map(|q| (q.fight_id, q.attempts)).collect();
        let mut in_corpus_now = Vec::new();
        for q in queue {
            if known.contains(&q.fight_id) {
                in_corpus_now.push(q.fight_id);
            } else if let std::collections::btree_map::Entry::Vacant(slot) =
                missing.entry(q.fight_id)
            {
                report.queued += 1;
                slot.insert(q.account);
            }
        }
        report.missing = missing.len();
        if count_only {
            report.left = missing.len();
            return Ok(report);
        }
        {
            let store = self.store();
            store.dequeue_fights(&in_corpus_now)?;
            let entries: Vec<(u64, String)> =
                missing.iter().map(|(id, a)| (*id, a.clone())).collect();
            store.queue_fights(&entries, self.now())?;
        }
        let client = match fetcher {
            Some(c) => c,
            None => self.base_client().clone(),
        };
        let ids: Vec<u64> = missing.keys().copied().take(limit).collect();
        let mut done = 0;
        for chunk in ids.chunks(HARVEST_CHUNK) {
            let mut records: Vec<Value> = Vec::new();
            let mut given_up = Vec::new();
            for &id in chunk {
                // The verbatim body: the corpus keeps records exactly as received.
                let fetched = match client
                    .get_bytes(&format!("fight/get/{id}"), CachePolicy::Bypass)
                    .await
                {
                    Ok(body) => serde_json::from_slice::<Value>(&body)
                        .map_err(|e| e.to_string())
                        .and_then(|v| {
                            // Only finished fights are final; the corpus files them by date.
                            match v.get("status").and_then(Value::as_i64) {
                                Some(s) if s != 2 => Err("not finished".to_owned()),
                                _ if v.get("date").and_then(Value::as_i64).is_none() => {
                                    Err("no date".to_owned())
                                }
                                _ => Ok(v),
                            }
                        }),
                    Err(e) => Err(e.to_string()),
                };
                match fetched {
                    Ok(v) => records.push(v),
                    Err(e) => {
                        report.failed.push(id);
                        self.store().fight_fetch_failed(id, &e)?;
                        if attempts.get(&id).copied().unwrap_or(0) + 1 >= MAX_FETCH_ATTEMPTS {
                            given_up.push(id);
                        }
                    }
                }
            }
            let fetched: Vec<u64> = records
                .iter()
                .filter_map(|r| r.get("id").and_then(Value::as_u64))
                .collect();
            let stats = corpus.add(records).map_err(io(&dir))?;
            report.added += stats.added + stats.replaced;
            corpus
                .add_to_set(SET, fetched.iter().copied())
                .map_err(io(&dir))?;
            let store = self.store();
            store.dequeue_fights(&fetched)?;
            store.dequeue_fights(&given_up)?;
            done += fetched.len() + given_up.len();
        }
        report.left = missing.len().saturating_sub(done);
        // Every id of the histories already in the corpus goes to the set too.
        let in_corpus: Vec<u64> = mine.into_iter().filter(|id| known.contains(id)).collect();
        corpus.add_to_set(SET, in_corpus).map_err(io(&dir))?;
        let now = self.now();
        for (account, seen) in seen_counts {
            self.store().record_harvest(&account, now, seen)?;
        }
        Ok(report)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn names_codes_and_sides() {
        let solo = FightType::from(0i64).constant_name();
        assert_eq!(code_name(solo, "FIGHT_TYPE_", 0), "solo");
        assert_eq!(code_name(None, "FIGHT_TYPE_", 42), "42");
        let fight = json!({"leeks1": [{"name": "A"}, {"name": "B"}], "farmers2": [{"name": "C"}]});
        let map = fight.as_object().unwrap();
        assert_eq!(side_names(map, 1), ["A", "B"]);
        assert_eq!(side_names(map, 2), ["C"]);
    }
}
