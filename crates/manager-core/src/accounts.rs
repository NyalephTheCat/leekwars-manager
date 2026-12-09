//! Accounts: discovered from `LEEKWARS_TOKEN_<NAME>` variables (process environment, then the
//! config's `.env` file) and the config's `[accounts.<name>]` tables.

use std::collections::BTreeMap;
use std::path::Path;

use leekwars_api::Token;
use manager_store::{Config, KeyScope};
use serde::{Deserialize, Serialize};

use crate::error::{Error, Result};

const PREFIX: &str = "LEEKWARS_TOKEN_";

/// An account and its credentials. Never serialised, never sent to a front-end.
#[derive(Clone, Debug)]
pub(crate) struct Account {
    pub name: String,
    pub key: Option<Token>,
    pub key_scope: KeyScope,
    pub session_opt_in: bool,
    pub login: Option<String>,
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

impl Account {
    pub(crate) fn info(&self) -> AccountInfo {
        AccountInfo {
            name: self.name.clone(),
            has_key: self.key.is_some(),
            key_scope: self.key_scope,
            session_opt_in: self.session_opt_in,
            login: self.login.clone(),
        }
    }
}

/// Reads `LEEKWARS_TOKEN*` entries of a `.env` file (other entries are ignored and not kept).
pub(crate) fn read_env_file(path: &Path) -> Result<BTreeMap<String, String>> {
    let iter = dotenvy::from_path_iter(path).map_err(|e| Error::Io {
        path: path.display().to_string(),
        message: e.to_string(),
    })?;
    let mut vars = BTreeMap::new();
    for item in iter {
        // The error of a malformed line may quote it: report only that the file is invalid.
        let (key, value) = item.map_err(|_| Error::Io {
            path: path.display().to_string(),
            message: "malformed line".to_owned(),
        })?;
        if key.starts_with("LEEKWARS_TOKEN") {
            vars.insert(key, value);
        }
    }
    Ok(vars)
}

/// The accounts: every config table and every `LEEKWARS_TOKEN_<NAME>` variable (`vars`),
/// plus explicit tokens (tests, embedding).
pub(crate) fn discover(
    config: &Config,
    vars: &BTreeMap<String, String>,
    explicit: &BTreeMap<String, Token>,
) -> BTreeMap<String, Account> {
    let mut names: Vec<String> = config.accounts.keys().cloned().collect();
    names.extend(
        vars.keys()
            .filter_map(|k| k.strip_prefix(PREFIX))
            .filter(|s| !s.is_empty())
            .map(str::to_lowercase),
    );
    names.extend(explicit.keys().cloned());
    names.sort();
    names.dedup();
    names
        .into_iter()
        .map(|name| {
            let cfg = config.account(&name);
            let var = cfg
                .token_var
                .clone()
                .unwrap_or_else(|| format!("{PREFIX}{}", name.to_uppercase()));
            let key = explicit.get(&name).cloned().or_else(|| {
                vars.get(&var)
                    .map(|v| v.trim())
                    .filter(|v| !v.is_empty())
                    .map(Token::new)
            });
            let account = Account {
                key,
                key_scope: config.key_scope(&name),
                session_opt_in: cfg.session,
                login: cfg.login,
                name: name.clone(),
            };
            (name, account)
        })
        .collect()
}

/// `LEEKWARS_TOKEN*` variables of the process environment.
pub(crate) fn process_vars() -> BTreeMap<String, String> {
    std::env::vars()
        .filter(|(k, _)| k.starts_with("LEEKWARS_TOKEN"))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn discovers_from_vars_and_config() {
        let config = Config::parse(
            r#"
            [api]
            key_scope = "account"
            [accounts.alpha]
            session = true
            [accounts.beta]
            token_var = "BETA_KEY"
            key_scope = "player"
            "#,
        )
        .unwrap();
        let vars: BTreeMap<String, String> = [
            ("LEEKWARS_TOKEN_ALPHA", "a"),
            ("LEEKWARS_TOKEN_GAMMA", " "),
            ("BETA_KEY", "b"),
        ]
        .into_iter()
        .map(|(k, v)| (k.to_owned(), v.to_owned()))
        .collect();
        let accounts = discover(&config, &vars, &BTreeMap::new());
        let names: Vec<_> = accounts.keys().cloned().collect();
        assert_eq!(names, ["alpha", "beta", "gamma"]);
        assert!(accounts["alpha"].key.is_some());
        assert!(accounts["alpha"].session_opt_in);
        assert_eq!(accounts["alpha"].key_scope, KeyScope::Account);
        assert!(accounts["beta"].key.is_some());
        assert_eq!(accounts["beta"].key_scope, KeyScope::Player);
        assert!(accounts["gamma"].key.is_none());
        assert!(!format!("{:?}", accounts["alpha"]).contains("\"a\""));
    }

    #[test]
    fn reads_only_token_entries_of_an_env_file() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(".env");
        std::fs::write(&path, "OTHER=x\nLEEKWARS_TOKEN_ONE=\"t1\"\n").unwrap();
        let vars = read_env_file(&path).unwrap();
        assert_eq!(vars.len(), 1);
        assert_eq!(vars["LEEKWARS_TOKEN_ONE"], "t1");
    }
}
