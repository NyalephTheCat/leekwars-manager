//! AI sync: pulling the git-cloned AI folder on accounts, comparing the accounts' files with
//! a local working tree, assigning AIs to leeks.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use serde_json::json;

use super::folder_path;
use crate::error::{Error, Result};
use crate::manager::Manager;
use crate::plan::{Call, Change, Draft, HttpMethod};

/// How the files of an account's AI folder compare with the local working tree.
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

/// The health of an account's AI deployment, from its AI tree (no file is read).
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

fn local_files(root: &Path) -> Result<BTreeMap<String, PathBuf>> {
    fn walk(dir: &Path, prefix: &str, out: &mut BTreeMap<String, PathBuf>) -> Result<()> {
        let io = |e: std::io::Error| Error::Io {
            path: dir.display().to_string(),
            message: e.to_string(),
        };
        let mut entries: Vec<_> = std::fs::read_dir(dir)
            .map_err(io)?
            .collect::<Result<_, _>>()
            .map_err(io)?;
        entries.sort_by_key(|e| e.file_name());
        for entry in entries {
            let name = entry.file_name().to_string_lossy().into_owned();
            if name.starts_with('.') {
                continue;
            }
            let rel = if prefix.is_empty() {
                name.clone()
            } else {
                format!("{prefix}/{name}")
            };
            let path = entry.path();
            if path.is_dir() {
                walk(&path, &rel, out)?;
            } else {
                out.insert(rel, path);
            }
        }
        Ok(())
    }
    let mut out = BTreeMap::new();
    walk(root, "", &mut out)?;
    Ok(out)
}

fn normalise(code: &str) -> String {
    code.replace("\r\n", "\n")
}

impl Manager {
    /// The health of an account's AI deployment: the folder is there, its files compile on
    /// the site, every leek runs an AI from it. Reads the farmer and its AI tree only.
    pub async fn ai_health(&self, account: &str, folder: &str) -> Result<AiHealth> {
        let folder = folder_path(folder);
        let client = self.reader(account).await?;
        let farmer = client.farmer().await?;
        let tree = match farmer.ai_tree.clone() {
            Some(t) if !t.files.is_empty() || !t.folders.is_empty() => t,
            _ => client.ai_tree().await?,
        };
        let prefix = format!("{folder}/");
        let in_folder: Vec<_> = tree
            .files
            .iter()
            .filter(|f| f.path.starts_with(&prefix))
            .collect();
        let mut leeks: Vec<LeekAi> = farmer
            .leeks
            .values()
            .map(|l| {
                let ai_path = tree
                    .leek_ais
                    .get(&l.id.to_string())
                    .cloned()
                    .or_else(|| l.ai_path.clone())
                    .filter(|p| !p.is_empty());
                LeekAi {
                    leek: l.id,
                    name: l.name.clone(),
                    in_folder: ai_path.as_deref().is_some_and(|p| p.starts_with(&prefix)),
                    ai_path,
                }
            })
            .collect();
        leeks.sort_by_key(|l| l.leek);
        let last_deploy = self
            .store()
            .last_deploys()?
            .into_iter()
            .find(|d| d.account == account && d.folder == folder)
            .map(|d| d.at);
        Ok(AiHealth {
            account: account.to_owned(),
            present: tree.folders.iter().any(|f| f == &folder),
            files: in_folder.len(),
            invalid: in_folder
                .iter()
                .filter(|f| !f.valid)
                .map(|f| f.path.clone())
                .collect(),
            leeks,
            last_deploy,
            folder,
        })
    }

    /// Compares the AI folder of each account with a local working tree (hidden files and
    /// directories such as `.git` are ignored). Reads only.
    pub async fn ai_status(
        &self,
        accounts: &[String],
        folder: &str,
        local_dir: &Path,
    ) -> Result<Vec<AiStatus>> {
        let folder = folder_path(folder);
        let local = local_files(local_dir)?;
        let deploys = self.store().last_deploys()?;
        let mut out = Vec::new();
        for account in accounts {
            let client = self.reader(account).await?;
            let tree = client.ai_tree().await?;
            let prefix = format!("{folder}/");
            let remote: BTreeSet<String> = tree
                .files
                .iter()
                .filter_map(|f| f.path.strip_prefix(&prefix).map(str::to_owned))
                .collect();
            let mut status = AiStatus {
                account: account.clone(),
                folder: folder.clone(),
                last_deploy: deploys
                    .iter()
                    .find(|d| &d.account == account && d.folder == folder)
                    .map(|d| d.at),
                ..AiStatus::default()
            };
            let common: Vec<String> = remote
                .iter()
                .filter(|p| local.contains_key(*p))
                .map(|p| format!("{prefix}{p}"))
                .collect();
            let mut codes = BTreeMap::new();
            for chunk in common.chunks(50) {
                let mut pending: Vec<String> = chunk.to_vec();
                // The server may leave paths for another call (size limit).
                for _ in 0..10 {
                    if pending.is_empty() {
                        break;
                    }
                    let refs: Vec<&str> = pending.iter().map(String::as_str).collect();
                    let read = client.ai_read_many(&refs).await?;
                    for f in read.files {
                        codes.insert(f.path, f.code);
                    }
                    pending = read
                        .remaining
                        .iter()
                        .filter_map(|v| v.as_str().map(str::to_owned))
                        .collect();
                }
            }
            for (rel, path) in &local {
                if !remote.contains(rel) {
                    status.only_local.push(rel.clone());
                    continue;
                }
                let text = std::fs::read_to_string(path).map_err(|e| Error::Io {
                    path: path.display().to_string(),
                    message: e.to_string(),
                })?;
                match codes.get(&format!("{prefix}{rel}")) {
                    Some(code) if normalise(code) == normalise(&text) => status.same += 1,
                    _ => status.differs.push(rel.clone()),
                }
            }
            status.only_remote = remote
                .iter()
                .filter(|p| !local.contains_key(*p))
                .cloned()
                .collect();
            out.push(status);
        }
        Ok(out)
    }
}

pub(crate) async fn pull_draft(
    m: &Manager,
    accounts: &[String],
    folder: &str,
    rebase: bool,
) -> Result<Draft> {
    let folder = folder_path(folder);
    if folder.is_empty() {
        return Err(Error::Refused("no folder given".into()));
    }
    let mut accounts: Vec<String> = accounts.iter().map(|a| a.to_lowercase()).collect();
    accounts.sort();
    accounts.dedup();
    if accounts.is_empty() {
        return Err(Error::Refused("no account given".into()));
    }
    let mut draft = Draft::default();
    let mut inputs = serde_json::Map::new();
    for account in &accounts {
        let tree = m.reader(account).await?.ai_tree().await?;
        if !tree.folders.iter().any(|f| f == &folder) {
            return Err(Error::Refused(format!(
                "account `{account}` has no folder `{folder}`"
            )));
        }
        let prefix = format!("{folder}/");
        let files: Vec<_> = tree
            .files
            .iter()
            .filter(|f| f.path.starts_with(&prefix))
            .map(|f| json!([f.path, f.mtime, f.valid]))
            .collect();
        let (via, scope) = m.credential(account, "git/pull").await?;
        draft.calls.push(Call::new(
            account,
            via,
            scope,
            HttpMethod::Post,
            "git/pull",
            &[("folder", folder.clone()), ("rebase", rebase.to_string())],
            format!("pull the remote of `{folder}`"),
        ));
        draft.changes.push(Change::new(
            format!("{account} · {folder}"),
            format!("{} files", files.len()),
            "pulled from its remote",
        ));
        inputs.insert(account.clone(), json!({ "files": files }));
    }
    draft.inputs = serde_json::Value::Object(inputs);
    Ok(draft)
}

pub(crate) async fn assign_draft(
    m: &Manager,
    account: &str,
    leek: u64,
    ai_path: &str,
) -> Result<Draft> {
    let client = m.reader(account).await?;
    let farmer = client.farmer().await?;
    let name = farmer
        .leeks
        .get(&leek.to_string())
        .map(|l| l.name.clone())
        .ok_or_else(|| Error::UnknownLeek {
            account: account.to_owned(),
            leek: leek.to_string(),
        })?;
    let tree = client.ai_tree().await?;
    let path = ai_path.trim_start_matches('/');
    let file =
        tree.files.iter().find(|f| f.path == path).ok_or_else(|| {
            Error::Refused(format!("account `{account}` has no AI file `{path}`"))
        })?;
    let current = tree.leek_ais.get(&leek.to_string()).cloned();
    let mut draft = Draft {
        inputs: json!({
            "leek": leek,
            "current": current,
            "file": [file.path, file.mtime, file.valid],
        }),
        ..Draft::default()
    };
    if !file.valid {
        draft
            .warnings
            .push(format!("`{path}` does not compile on the site"));
    }
    if current.as_deref() == Some(path) {
        draft
            .warnings
            .push(format!("leek {name} already uses `{path}`: nothing to do"));
        return Ok(draft);
    }
    let (via, scope) = m.credential(account, "leek/set-ai").await?;
    draft.calls.push(Call::new(
        account,
        via,
        scope,
        HttpMethod::Post,
        "leek/set-ai",
        &[("leek_id", leek.to_string()), ("ai_path", path.to_owned())],
        format!("give leek {name} the AI `{path}`"),
    ));
    draft.changes.push(Change::new(
        format!("leek {name} · AI"),
        current.as_deref().unwrap_or("-"),
        path,
    ));
    Ok(draft)
}
