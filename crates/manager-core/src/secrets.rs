//! Where session tokens are kept: the OS keyring, never a file.

use std::collections::BTreeMap;
use std::sync::Mutex;

/// A store of per-account session tokens.
pub trait SecretStore: Send + Sync + std::fmt::Debug {
    /// The session token of an account, if stored.
    fn get(&self, account: &str) -> Result<Option<String>, String>;
    /// Stores an account's session token.
    fn set(&self, account: &str, secret: &str) -> Result<(), String>;
    /// Forgets an account's session token (no error if absent).
    fn delete(&self, account: &str) -> Result<(), String>;
}

/// The OS keyring (Secret Service on Linux, Keychain on macOS, Credential Manager on
/// Windows): service `leekwars-manager`, user `session:<account>`.
#[derive(Clone, Copy, Debug, Default)]
pub struct KeyringStore;

impl KeyringStore {
    /// Keyring service name.
    pub const SERVICE: &str = "leekwars-manager";

    fn entry(account: &str) -> Result<keyring::Entry, String> {
        keyring::Entry::new(Self::SERVICE, &format!("session:{account}")).map_err(|e| e.to_string())
    }
}

impl SecretStore for KeyringStore {
    fn get(&self, account: &str) -> Result<Option<String>, String> {
        match Self::entry(account)?.get_password() {
            Ok(secret) => Ok(Some(secret)),
            Err(keyring::Error::NoEntry) => Ok(None),
            Err(e) => Err(e.to_string()),
        }
    }

    fn set(&self, account: &str, secret: &str) -> Result<(), String> {
        Self::entry(account)?
            .set_password(secret)
            .map_err(|e| e.to_string())
    }

    fn delete(&self, account: &str) -> Result<(), String> {
        match Self::entry(account)?.delete_credential() {
            Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
            Err(e) => Err(e.to_string()),
        }
    }
}

/// An in-memory store (tests, and runs that must not touch the keyring).
#[derive(Debug, Default)]
pub struct MemoryStore(Mutex<BTreeMap<String, String>>);

impl SecretStore for MemoryStore {
    fn get(&self, account: &str) -> Result<Option<String>, String> {
        Ok(self
            .0
            .lock()
            .map_err(|e| e.to_string())?
            .get(account)
            .cloned())
    }

    fn set(&self, account: &str, secret: &str) -> Result<(), String> {
        self.0
            .lock()
            .map_err(|e| e.to_string())?
            .insert(account.to_owned(), secret.to_owned());
        Ok(())
    }

    fn delete(&self, account: &str) -> Result<(), String> {
        self.0.lock().map_err(|e| e.to_string())?.remove(account);
        Ok(())
    }
}
