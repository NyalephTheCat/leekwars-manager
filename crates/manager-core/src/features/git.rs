//! Session-only git operations on the accounts' AI folders: clone, checkout, status.

use serde_json::{Value, json};

use super::folder_path;
use crate::error::{Error, Result};
use crate::manager::Manager;
use crate::plan::{Call, Change, Draft, HttpMethod};

fn has_credentials(url: &str) -> bool {
    let rest = url.split_once("://").map_or(url, |(_, r)| r);
    let authority = rest.split('/').next().unwrap_or("");
    authority.contains('@')
}

pub(crate) async fn clone_draft(
    m: &Manager,
    account: &str,
    url: &str,
    folder: &str,
) -> Result<Draft> {
    if !url.starts_with("https://") {
        return Err(Error::Refused(format!(
            "`{url}` is not an https URL (the site clones over https)"
        )));
    }
    if has_credentials(url) {
        return Err(Error::Refused(
            "the URL holds credentials; plans and logs keep URLs, so clone public URLs only".into(),
        ));
    }
    let folder = folder_path(folder);
    if folder.is_empty() {
        return Err(Error::Refused("no folder given".into()));
    }
    let tree = m.reader(account).await?.ai_tree().await?;
    if tree.folders.iter().any(|f| f == &folder) {
        return Err(Error::Refused(format!(
            "account `{account}` already has a folder `{folder}`"
        )));
    }
    let (via, scope) = m.credential(account, "git/clone").await?;
    Ok(Draft {
        inputs: json!({"folder": folder, "exists": false}),
        calls: vec![Call::new(
            account,
            via,
            scope,
            HttpMethod::Post,
            "git/clone",
            &[("url", url.to_owned()), ("folder", folder.clone())],
            format!("clone {url} into `{folder}`"),
        )],
        changes: vec![Change::new(format!("{account} · {folder}"), "-", url)],
        ..Draft::default()
    })
}

fn names(v: Option<&Value>) -> Vec<String> {
    v.and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|b| {
            b.as_str()
                .or_else(|| b.get("name").and_then(Value::as_str))
                .map(str::to_owned)
        })
        .collect()
}

pub(crate) async fn checkout_draft(
    m: &Manager,
    account: &str,
    folder: &str,
    branch: &str,
) -> Result<Draft> {
    let folder = folder_path(folder);
    let (via, scope) = m.credential(account, "git/checkout").await?;
    let (read_via, _) = m.credential(account, "git/branches").await?;
    let branches: Value = m
        .client_for(account, read_via)
        .await?
        .post_form("git/branches", &[("folder", folder.as_str())])
        .await?;
    let current = branches
        .get("current")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_owned();
    let local = names(branches.get("branches"));
    let remote = names(branches.get("remote_branches"));
    let known = local
        .iter()
        .chain(&remote)
        .any(|b| b == branch || b.rsplit_once('/').is_some_and(|(_, name)| name == branch));
    if !known {
        return Err(Error::Refused(format!(
            "`{folder}` has no branch `{branch}` (local: {local:?}, remote: {remote:?})"
        )));
    }
    let mut draft = Draft {
        inputs: json!({"current": current, "branches": local, "remote_branches": remote}),
        ..Draft::default()
    };
    if current == branch {
        draft.warnings.push(format!(
            "`{folder}` is already on `{branch}`: nothing to do"
        ));
        return Ok(draft);
    }
    draft.calls.push(Call::new(
        account,
        via,
        scope,
        HttpMethod::Post,
        "git/checkout",
        &[("folder", folder.clone()), ("branch", branch.to_owned())],
        format!("check out `{branch}` in `{folder}`"),
    ));
    draft.changes.push(Change::new(
        format!("{account} · {folder} · branch"),
        current,
        branch,
    ));
    Ok(draft)
}

impl Manager {
    /// `git/status` of a folder (session only; a read).
    pub async fn git_status(&self, account: &str, folder: &str) -> Result<Value> {
        let folder = folder_path(folder);
        let (via, _) = self.credential(account, "git/status").await?;
        Ok(self
            .client_for(account, via)
            .await?
            .post_form("git/status", &[("folder", folder.as_str())])
            .await?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spots_credentials_in_urls() {
        assert!(has_credentials(
            "https://x-access-token:abc@github.com/o/r.git"
        ));
        assert!(!has_credentials("https://github.com/o/r.git"));
        assert!(has_credentials("git@github.com:o/r.git"));
    }
}
