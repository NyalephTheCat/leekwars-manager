//! The API's paths. The server routes these patterns; front-ends build URLs with the
//! functions (path segments percent-encoded).
//!
//! | Method | Path | Body → answer |
//! |---|---|---|
//! | `POST` | `/api/auth/exchange` | [`crate::ExchangeRequest`] → [`crate::ExchangeResponse`] (no key) |
//! | `GET` | `/api/status` | [`crate::ServerStatus`] |
//! | `GET` | `/api/dashboard` | [`crate::Dashboard`] |
//! | `GET` | `/api/accounts/{account}/summary` | [`crate::AccountSummary`] |
//! | `GET` | `/api/accounts/{account}/leeks/{leek}` | [`crate::LeekDetail`] |
//! | `GET` | `/api/accounts/{account}/loadouts` | `Vec<`[`crate::SavedLoadoutLine`]`>` |
//! | `GET` | `/api/accounts/{account}/inventory?equipped=` | [`crate::InventoryReport`] |
//! | `GET` | `/api/accounts/{account}/market?search=` | `Vec<`[`crate::MarketLine`]`>` |
//! | `GET` | `/api/accounts/{account}/forge` | [`crate::ForgeCatalog`] |
//! | `POST` | `/api/accounts/{account}/forge/preview` | [`crate::ForgePreviewRequest`] → [`crate::ForgePreview`] |
//! | `GET` | `/api/accounts/{account}/fights?limit=` | `Vec<`[`crate::FightLine`]`>` |
//! | `GET` | `/api/accounts/{account}/session` | [`crate::SessionStatus`] |
//! | `POST` | `/api/accounts/{account}/session/login` | [`crate::LoginRequest`] → [`crate::SessionStatus`] |
//! | `POST` | `/api/accounts/{account}/session/logout` | → [`crate::SessionStatus`] |
//! | `GET` | `/api/ai/status?folder=` | `Vec<`[`crate::AiStatus`]`>` (the configured local tree) |
//! | `POST` | `/api/fights/harvest` | [`crate::HarvestRequest`] → [`crate::HarvestReport`] |
//! | `POST` | `/api/plans` | [`crate::Request`] → [`crate::Submitted`] |
//! | `GET` | `/api/plans?all=` | `Vec<`[`crate::Plan`]`>` |
//! | `GET` | `/api/plans/{id}` | [`crate::Plan`] |
//! | `POST` | `/api/plans/{id}/confirm` | → [`crate::Outcome`] |
//! | `POST` | `/api/plans/{id}/discard` | → `{}` |
//! | `GET` | `/api/history?limit=` | `Vec<`[`crate::LogEntry`]`>` |

/// Root of the API.
pub const API: &str = "/api";
/// Launch-token exchange.
pub const EXCHANGE: &str = "/api/auth/exchange";
/// Server status.
pub const STATUS: &str = "/api/status";
/// Dashboard.
pub const DASHBOARD: &str = "/api/dashboard";
/// Plans (list, create).
pub const PLANS: &str = "/api/plans";
/// The local log.
pub const HISTORY: &str = "/api/history";
/// AI sync status.
pub const AI_STATUS: &str = "/api/ai/status";
/// Fight harvest.
pub const HARVEST: &str = "/api/fights/harvest";

/// Percent-encodes a path segment or query value (everything but unreserved characters).
pub fn encode(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for b in text.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'.' | b'_' | b'~') {
            out.push(char::from(b));
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

fn account(name: &str, rest: &str) -> String {
    format!("/api/accounts/{}{rest}", encode(name))
}

/// `/api/accounts/{account}/summary`.
pub fn summary(name: &str) -> String {
    account(name, "/summary")
}

/// `/api/accounts/{account}/leeks/{leek}`.
pub fn leek(name: &str, leek: u64) -> String {
    account(name, &format!("/leeks/{leek}"))
}

/// `/api/accounts/{account}/loadouts`.
pub fn loadouts(name: &str) -> String {
    account(name, "/loadouts")
}

/// `/api/accounts/{account}/inventory?equipped=`.
pub fn inventory(name: &str, equipped: bool) -> String {
    account(name, &format!("/inventory?equipped={equipped}"))
}

/// `/api/accounts/{account}/market?search=`.
pub fn market(name: &str, search: Option<&str>) -> String {
    match search.filter(|s| !s.is_empty()) {
        Some(s) => account(name, &format!("/market?search={}", encode(s))),
        None => account(name, "/market"),
    }
}

/// `/api/accounts/{account}/forge`.
pub fn forge(name: &str) -> String {
    account(name, "/forge")
}

/// `/api/accounts/{account}/forge/preview`.
pub fn forge_preview(name: &str) -> String {
    account(name, "/forge/preview")
}

/// `/api/accounts/{account}/fights?limit=`.
pub fn fights(name: &str, limit: usize) -> String {
    account(name, &format!("/fights?limit={limit}"))
}

/// `/api/accounts/{account}/session`.
pub fn session(name: &str) -> String {
    account(name, "/session")
}

/// `/api/accounts/{account}/session/login`.
pub fn session_login(name: &str) -> String {
    account(name, "/session/login")
}

/// `/api/accounts/{account}/session/logout`.
pub fn session_logout(name: &str) -> String {
    account(name, "/session/logout")
}

/// `/api/ai/status?folder=`.
pub fn ai_status(folder: Option<&str>) -> String {
    match folder.filter(|f| !f.is_empty()) {
        Some(f) => format!("{AI_STATUS}?folder={}", encode(f)),
        None => AI_STATUS.to_owned(),
    }
}

/// `/api/plans?all=`.
pub fn plans(all: bool) -> String {
    format!("{PLANS}?all={all}")
}

/// `/api/plans/{id}`.
pub fn plan(id: &str) -> String {
    format!("{PLANS}/{}", encode(id))
}

/// `/api/plans/{id}/confirm`.
pub fn confirm(id: &str) -> String {
    format!("{PLANS}/{}/confirm", encode(id))
}

/// `/api/plans/{id}/discard`.
pub fn discard(id: &str) -> String {
    format!("{PLANS}/{}/discard", encode(id))
}

/// `/api/history?limit=`.
pub fn history(limit: u32) -> String {
    format!("{HISTORY}?limit={limit}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builds_encoded_paths() {
        assert_eq!(summary("main"), "/api/accounts/main/summary");
        assert_eq!(leek("a b", 12), "/api/accounts/a%20b/leeks/12");
        assert_eq!(
            market("main", Some("potion restat")),
            "/api/accounts/main/market?search=potion%20restat"
        );
        assert_eq!(market("main", Some("")), "/api/accounts/main/market");
        assert_eq!(confirm("3fa2c1d0"), "/api/plans/3fa2c1d0/confirm");
        assert_eq!(ai_status(Some("my/ai")), "/api/ai/status?folder=my%2Fai");
        assert_eq!(encode("é&/"), "%C3%A9%26%2F");
    }
}
