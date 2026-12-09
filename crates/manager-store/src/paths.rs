use std::path::{Path, PathBuf};

use crate::StoreError;

/// Where the manager keeps its files.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Paths {
    /// The TOML configuration.
    pub config_file: PathBuf,
    /// Data directory (database, API cache).
    pub data_dir: PathBuf,
}

impl Paths {
    /// Everything under one directory: `<root>/config.toml`, `<root>/data/`.
    pub fn under(root: impl AsRef<Path>) -> Self {
        let root = root.as_ref();
        Paths {
            config_file: root.join("config.toml"),
            data_dir: root.join("data"),
        }
    }

    /// The user's directories: `LW_MANAGER_HOME` if set (then [`Paths::under`] it);
    /// otherwise `$XDG_CONFIG_HOME/leekwars-manager/config.toml` (default `~/.config`) and
    /// `$XDG_DATA_HOME/leekwars-manager/` (default `~/.local/share`); on Windows
    /// `%APPDATA%\leekwars-manager\`.
    pub fn for_user() -> Result<Self, StoreError> {
        let var = |name: &str| std::env::var_os(name).filter(|v| !v.is_empty());
        if let Some(root) = var("LW_MANAGER_HOME") {
            return Ok(Paths::under(PathBuf::from(root)));
        }
        if cfg!(windows)
            && let Some(appdata) = var("APPDATA")
        {
            return Ok(Paths::under(
                PathBuf::from(appdata).join("leekwars-manager"),
            ));
        }
        let home = var("HOME").map(PathBuf::from);
        let config = var("XDG_CONFIG_HOME")
            .map(PathBuf::from)
            .or_else(|| home.as_ref().map(|h| h.join(".config")))
            .ok_or(StoreError::NoHome)?;
        let data = var("XDG_DATA_HOME")
            .map(PathBuf::from)
            .or_else(|| home.as_ref().map(|h| h.join(".local/share")))
            .ok_or(StoreError::NoHome)?;
        Ok(Paths {
            config_file: config.join("leekwars-manager").join("config.toml"),
            data_dir: data.join("leekwars-manager"),
        })
    }

    /// The SQLite database.
    pub fn db_file(&self) -> PathBuf {
        self.data_dir.join("manager.sqlite")
    }

    /// The API response cache of one account (`public` for unauthenticated data).
    pub fn api_cache(&self, account: &str) -> PathBuf {
        self.data_dir.join("cache").join("api").join(account)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn layout_under_a_root() {
        let p = Paths::under("/x");
        assert_eq!(p.config_file, PathBuf::from("/x/config.toml"));
        assert_eq!(p.db_file(), PathBuf::from("/x/data/manager.sqlite"));
        assert_eq!(p.api_cache("a"), PathBuf::from("/x/data/cache/api/a"));
    }
}
