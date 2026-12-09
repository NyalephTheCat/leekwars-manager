//! What each endpoint needs, and which credential a call uses.
//!
//! The site's service list (`service/get-all`) gives every endpoint a scope: `base` (public)
//! < `player` < `account`, or `session`. An API key reaches the scopes up to the tier it was
//! created with ([`KeyScope`]); `session` endpoints need a logged-in session. The table below
//! holds the scopes of the endpoints the manager writes to (from the service list; the live
//! smoke test checks it against the site).

use std::fmt;

use manager_store::KeyScope;
use serde::{Deserialize, Serialize};

/// The scope an endpoint needs.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Scope {
    /// Public.
    Base,
    /// A `player` key or better.
    Player,
    /// An `account` key.
    Account,
    /// A logged-in session only.
    Session,
}

impl Scope {
    /// Parses the service list's name.
    pub fn parse(name: &str) -> Option<Scope> {
        match name {
            "base" => Some(Scope::Base),
            "player" => Some(Scope::Player),
            "account" => Some(Scope::Account),
            "session" => Some(Scope::Session),
            _ => None,
        }
    }

    /// Whether a key of this tier reaches the scope.
    pub fn allows_key(self, key: KeyScope) -> bool {
        match self {
            Scope::Base => true,
            Scope::Player => key >= KeyScope::Player,
            Scope::Account => key >= KeyScope::Account,
            Scope::Session => false,
        }
    }
}

impl fmt::Display for Scope {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Scope::Base => "no credential",
            Scope::Player => "a `player` key",
            Scope::Account => "an `account` key",
            Scope::Session => "a logged-in session",
        })
    }
}

/// Endpoints the manager calls with side effects (or as session reads), and their scope.
pub const ENDPOINT_SCOPES: &[(&str, Scope)] = &[
    ("git/pull", Scope::Player),
    ("leek/set-ai", Scope::Player),
    ("loadout/create", Scope::Player),
    ("loadout/apply", Scope::Player),
    ("component/alteration-preview", Scope::Player),
    ("component/alter", Scope::Player),
    ("leek/use-potion", Scope::Account),
    ("market/buy-habs-quantity", Scope::Account),
    ("item/craft", Scope::Account),
    ("item/retrieve", Scope::Account),
    ("leek/spend-capital", Scope::Account),
    ("market/buy-crystals-quantity", Scope::Session),
    ("git/clone", Scope::Session),
    ("git/checkout", Scope::Session),
    ("git/branches", Scope::Session),
    ("git/status", Scope::Session),
    ("git/repos", Scope::Session),
    ("test-leek/new", Scope::Session),
    ("test-leek/update", Scope::Session),
    ("test-map/new", Scope::Session),
    ("test-map/update", Scope::Session),
    ("test-scenario/new", Scope::Session),
    ("test-scenario/update", Scope::Session),
    ("test-scenario/add-leek", Scope::Session),
    ("ai/test-scenario", Scope::Player),
    ("garden/start-solo-fight", Scope::Player),
    ("garden/start-farmer-fight", Scope::Player),
    ("garden/start-team-fight", Scope::Player),
    ("garden/start-solo-fight-batch", Scope::Player),
    ("garden/start-farmer-fight-batch", Scope::Player),
    ("garden/start-team-fight-batch", Scope::Player),
    ("garden/start-boss-fight", Scope::Player),
    ("garden/start-boss-fight-batch", Scope::Player),
    ("leek/register-tournament", Scope::Player),
    ("leek/unregister-tournament", Scope::Player),
    ("farmer/register-tournament", Scope::Player),
    ("farmer/unregister-tournament", Scope::Player),
    ("team/register-tournament", Scope::Player),
    ("team/unregister-tournament", Scope::Player),
    ("leek/register-auto-br", Scope::Session),
    ("leek/unregister-auto-br", Scope::Session),
];

/// The scope of an endpoint (`"market/buy-habs-quantity"`); unknown endpoints count as
/// session-only, the safest assumption.
pub fn scope_of(endpoint: &str) -> Scope {
    ENDPOINT_SCOPES
        .iter()
        .find(|(e, _)| *e == endpoint)
        .map_or(Scope::Session, |&(_, s)| s)
}

/// The credential a call is sent with.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Credential {
    /// The account's API key.
    Key,
    /// The account's logged-in session.
    Session,
}

impl fmt::Display for Credential {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Credential::Key => "key",
            Credential::Session => "session",
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tiers() {
        assert!(Scope::Player.allows_key(KeyScope::Player));
        assert!(!Scope::Account.allows_key(KeyScope::Player));
        assert!(Scope::Account.allows_key(KeyScope::Account));
        assert!(!Scope::Session.allows_key(KeyScope::Account));
        assert_eq!(scope_of("market/buy-habs-quantity"), Scope::Account);
        assert_eq!(scope_of("git/clone"), Scope::Session);
        assert_eq!(scope_of("something/new"), Scope::Session);
    }
}
