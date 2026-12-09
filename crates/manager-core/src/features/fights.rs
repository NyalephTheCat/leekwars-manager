//! Fight records: harvesting the accounts' fights (read-only on the site) into a corpus
//! directory (`YYYY-MM.jsonl.zst` + `sets/`, the private data layout).

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use leekwars_api::CachePolicy;
use leekwars_fightlog::corpus::Corpus;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::error::{Error, Result};
use crate::manager::Manager;

/// The corpus set harvested fights are added to.
pub const SET: &str = "mine";

/// What a harvest found per account.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AccountHarvest {
    /// Account.
    pub account: String,
    /// Finished fights in its histories (farmer and leeks).
    pub seen: usize,
    /// Of those, not in the corpus yet.
    pub new: usize,
}

/// The outcome of a harvest.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct HarvestReport {
    /// Corpus directory.
    pub dir: PathBuf,
    /// Per account.
    pub accounts: Vec<AccountHarvest>,
    /// Fights missing from the corpus (all accounts).
    pub missing: usize,
    /// Fights fetched and added (0 in read-only mode).
    pub added: usize,
    /// Fights left for a later run (over the limit).
    pub left: usize,
    /// Fights that could not be fetched.
    pub failed: Vec<u64>,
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
    /// Harvests the finished fights of the accounts' farmer and leek histories that the
    /// corpus does not have (any set), at most `limit` per run, and adds every harvested id
    /// to the `mine` set. Reads only on the site; in read-only mode nothing is fetched or
    /// written and the report gives the counts.
    pub async fn harvest_fights(
        &self,
        accounts: &[String],
        dir: Option<&Path>,
        limit: usize,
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
            added: 0,
            left: 0,
            failed: Vec::new(),
        };
        let mut mine = BTreeSet::new();
        let mut missing = BTreeSet::new();
        let mut fetcher = None;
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
            let new: BTreeSet<u64> = ids.difference(&known).copied().collect();
            report.accounts.push(AccountHarvest {
                account: account.clone(),
                seen: ids.len(),
                new: new.len(),
            });
            mine.extend(ids);
            missing.extend(new);
            fetcher.get_or_insert(client);
        }
        report.missing = missing.len();
        if self.is_read_only() {
            report.left = missing.len();
            return Ok(report);
        }
        let Some(client) = fetcher else {
            return Ok(report);
        };
        let mut records: Vec<Value> = Vec::new();
        for &id in missing.iter().take(limit) {
            // The verbatim body: the corpus keeps records exactly as received.
            match client
                .get_bytes(&format!("fight/get/{id}"), CachePolicy::Bypass)
                .await
            {
                Ok(body) => match serde_json::from_slice::<Value>(&body) {
                    Ok(v) => records.push(v),
                    Err(_) => report.failed.push(id),
                },
                Err(_) => report.failed.push(id),
            }
        }
        report.left = missing.len().saturating_sub(limit);
        let fetched: BTreeSet<u64> = records
            .iter()
            .filter_map(|r| r.get("id").and_then(Value::as_u64))
            .collect();
        let stats = corpus.add(records).map_err(io(&dir))?;
        report.added = stats.added + stats.replaced;
        // Only ids whose record is in the corpus go to the set.
        let in_corpus: Vec<u64> = mine
            .into_iter()
            .filter(|id| known.contains(id) || fetched.contains(id))
            .collect();
        corpus.add_to_set(SET, in_corpus).map_err(io(&dir))?;
        Ok(report)
    }
}
