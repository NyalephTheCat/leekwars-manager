use std::collections::BTreeMap;
use std::fmt;
use std::path::{Path, PathBuf};
use std::str::FromStr;

use serde::{Deserialize, Serialize};

use crate::StoreError;

/// The tier an API key was created with. The site's endpoints each need one of
/// `base` < `player` < `account`, or a logged-in `session` (which no key reaches).
#[derive(
    Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize,
)]
#[serde(rename_all = "lowercase")]
pub enum KeyScope {
    /// Public endpoints only.
    Base,
    /// Reads and the player's own actions (equipment, AIs, loadouts, git pull, forge).
    #[default]
    Player,
    /// Also the account's assets (market purchases with habs, potions, crafting, capital).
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

impl FromStr for KeyScope {
    type Err = String;
    fn from_str(s: &str) -> Result<Self, String> {
        match s {
            "base" => Ok(KeyScope::Base),
            "player" => Ok(KeyScope::Player),
            "account" => Ok(KeyScope::Account),
            other => Err(format!(
                "unknown key scope `{other}` (base, player, account)"
            )),
        }
    }
}

/// API settings.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct ApiConfig {
    /// API root (tests point it at a local mock server).
    pub base_url: String,
    /// Minimum spacing between requests, across all accounts (default 200 ms: 5 per second).
    pub min_interval_ms: u64,
    /// Default tier of the accounts' API keys (each account may override it).
    pub key_scope: KeyScope,
}

impl Default for ApiConfig {
    fn default() -> Self {
        ApiConfig {
            base_url: "https://leekwars.com/api/".to_owned(),
            min_interval_ms: 200,
            key_scope: KeyScope::Player,
        }
    }
}

/// One account's settings. Accounts are also discovered from `LEEKWARS_TOKEN_<NAME>`
/// variables; this table only adds options.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct AccountConfig {
    /// Tier of this account's API key (default: `[api] key_scope`).
    pub key_scope: Option<KeyScope>,
    /// Opt-in to session-only actions through a logged-in session (`lw session login`).
    pub session: bool,
    /// Login name used by `lw session login` (not a secret; the password is never stored).
    pub login: Option<String>,
    /// Name of the token variable when it is not `LEEKWARS_TOKEN_<NAME>`.
    pub token_var: Option<String>,
}

/// Local paths the features work with.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct WorkspaceConfig {
    /// Fight corpus directory (`YYYY-MM.jsonl.zst` + `sets/`), e.g.
    /// `leekwars-private/data/fights`.
    pub fights_dir: Option<PathBuf>,
    /// Local working tree of the deployed AI (compared with the accounts' files).
    pub ai_dir: Option<PathBuf>,
    /// Folder of that AI on the accounts (a git clone on the site).
    pub ai_folder: Option<String>,
}

/// Forge settings.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct ForgeConfig {
    /// Highest break probability (percent, 0 to 100) an alteration may be planned with;
    /// above it the plan is refused (default 25).
    pub max_break_percent: u32,
}

impl Default for ForgeConfig {
    fn default() -> Self {
        ForgeConfig {
            max_break_percent: 2,
        }
    }
}

/// An action that runs without a separate confirmation, within a scope and limits.
/// Anything outside falls back to plan → confirm.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PreApproval {
    /// A label shown in the log.
    pub name: String,
    /// Action type (`ai.pull`, `ai.assign`, `loadout.apply`, `market.buy`, …).
    pub action: String,
    /// Accounts it covers (`"*"`: all).
    #[serde(default)]
    pub accounts: Vec<String>,
    /// Leeks it covers (ids; empty: any leek of the accounts).
    #[serde(default)]
    pub leeks: Vec<u64>,
    /// Executions of this action allowed per 24 hours (all accounts together).
    #[serde(default)]
    pub max_per_day: Option<u32>,
    /// Habs one plan may spend.
    #[serde(default)]
    pub max_habs: Option<u64>,
    /// Crystals one plan may spend.
    #[serde(default)]
    pub max_crystals: Option<u64>,
    /// Restat potions one plan may use.
    #[serde(default)]
    pub max_potions: Option<u32>,
}

impl PreApproval {
    /// Whether the pre-approval covers an account.
    pub fn covers_account(&self, account: &str) -> bool {
        self.accounts.iter().any(|a| a == "*" || a == account)
    }
}

/// The configuration file (`config.toml`).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Config {
    /// Disable every write, local or remote.
    pub read_only: bool,
    /// A `.env` file holding `LEEKWARS_TOKEN_<NAME>` variables (read, never written).
    pub env_file: Option<PathBuf>,
    /// API settings.
    pub api: ApiConfig,
    /// Workspace paths.
    pub workspace: WorkspaceConfig,
    /// Forge settings.
    pub forge: ForgeConfig,
    /// Per-account settings, by account name (lower case).
    pub accounts: BTreeMap<String, AccountConfig>,
    /// Pre-approved actions.
    pub preapproved: Vec<PreApproval>,
}

impl Config {
    /// Reads the config; a missing file gives the defaults.
    pub fn load(path: &Path) -> Result<Self, StoreError> {
        let text = match std::fs::read_to_string(path) {
            Ok(text) => text,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Config::default()),
            Err(source) => {
                return Err(StoreError::Io {
                    path: path.to_owned(),
                    source,
                });
            }
        };
        Config::parse(&text).map_err(|message| StoreError::Config {
            path: path.to_owned(),
            message,
        })
    }

    /// Parses config text.
    pub fn parse(text: &str) -> Result<Self, String> {
        toml::from_str(text).map_err(|e| e.to_string())
    }

    /// Writes the config (creating its directory).
    pub fn save(&self, path: &Path) -> Result<(), StoreError> {
        let io = |source| StoreError::Io {
            path: path.to_owned(),
            source,
        };
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir).map_err(io)?;
        }
        let text = toml::to_string_pretty(self).map_err(|e| StoreError::Config {
            path: path.to_owned(),
            message: e.to_string(),
        })?;
        std::fs::write(path, text).map_err(io)
    }

    /// An account's settings (defaults when it has no table).
    pub fn account(&self, name: &str) -> AccountConfig {
        self.accounts.get(name).cloned().unwrap_or_default()
    }

    /// Tier of an account's API key.
    pub fn key_scope(&self, name: &str) -> KeyScope {
        self.account(name).key_scope.unwrap_or(self.api.key_scope)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_a_full_config() {
        let c = Config::parse(
            r#"
            read_only = true
            env_file = "/x/.env"
            [api]
            key_scope = "account"
            [workspace]
            fights_dir = "/p/data/fights"
            ai_folder = "verdant"
            [forge]
            max_break_percent = 10
            [accounts.main]
            session = true
            login = "MyLogin"
            [accounts.alt]
            key_scope = "player"
            [[preapproved]]
            name = "deploy"
            action = "ai.pull"
            accounts = ["*"]
            max_per_day = 10
            "#,
        )
        .unwrap();
        assert!(c.read_only);
        assert_eq!(c.key_scope("main"), KeyScope::Account);
        assert_eq!(c.key_scope("alt"), KeyScope::Player);
        assert!(c.account("main").session);
        assert!(c.preapproved[0].covers_account("heaven"));
        assert_eq!(c.api.min_interval_ms, 200);
        assert_eq!(c.forge.max_break_percent, 10);
        assert_eq!(Config::default().forge.max_break_percent, 2);
    }

    #[test]
    fn rejects_unknown_keys() {
        assert!(Config::parse("readonly = true").is_err());
    }

    #[test]
    fn round_trips() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("c/config.toml");
        assert_eq!(Config::load(&path).unwrap(), Config::default());
        let mut c = Config::default();
        c.accounts.insert("a".into(), AccountConfig::default());
        c.save(&path).unwrap();
        assert_eq!(Config::load(&path).unwrap(), c);
    }
}
