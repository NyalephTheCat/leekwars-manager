//! Tournament and battle royale registrations.
//!
//! Facts (service list, official client): `leek/register-tournament` (`leek_id`),
//! `farmer/register-tournament` (no parameter; the farmer needs two leeks) and
//! `team/register-tournament` (`composition_id`), with their `unregister-` twins, need a
//! `player` key; a leek's state is `tournament.registered` of `leek/get-private`, the
//! farmer's `tournament.registered` of `farmer/get-from-token`, the compositions' the
//! `tournaments.compositions` list of `garden/get`. The automatic battle royale
//! (`leek/register-auto-br`, `leek/unregister-auto-br`, `leek_id`) is session-only, open
//! from level 20 when the farmer has the battle royale (`br_enabled`); a leek's state is
//! `auto_br` of `leek/get-private`.

use std::collections::BTreeSet;

use leekwars_api::CachePolicy;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::garden::flag;
use crate::error::{Error, Result};
use crate::manager::Manager;
use crate::plan::{Call, Change, Draft, HttpMethod};

/// Minimum level for the battle royale.
pub const BR_MIN_LEVEL: u16 = 20;

/// What registers to a tournament.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Entrant {
    /// A leek (solo tournament).
    Leek {
        /// Leek id.
        leek: u64,
    },
    /// The farmer (farmer tournament).
    Farmer,
    /// A team composition (team tournament).
    Team {
        /// Composition id.
        composition: u64,
    },
}

fn state_word(registered: bool) -> &'static str {
    if registered {
        "registered"
    } else {
        "not registered"
    }
}

/// The plan of tournament (un)registrations: one call per entrant not yet in the wanted
/// state, none when everything already is.
pub(crate) async fn tournament_draft(
    m: &Manager,
    account: &str,
    entrants: &[Entrant],
    register: bool,
) -> Result<Draft> {
    if entrants.is_empty() {
        return Err(Error::Refused("no entrant".into()));
    }
    let client = m.reader(account).await?;
    let farmer = client.farmer().await?;
    if register && flag(&farmer, "tournaments_enabled") == Some(false) {
        return Err(Error::Refused(format!(
            "tournaments are not open to `{account}` yet"
        )));
    }
    let garden = m.garden(&client).await?;
    let prefix = if register { "register" } else { "unregister" };
    let mut inputs = serde_json::Map::new();
    let mut calls = Vec::new();
    let mut changes = Vec::new();
    let entrants: BTreeSet<Entrant> = entrants.iter().copied().collect();
    for entrant in entrants {
        let (key, subject, registered, endpoint, params) = match entrant {
            Entrant::Leek { leek } => {
                let l = farmer
                    .leeks
                    .values()
                    .find(|l| l.id == leek)
                    .ok_or_else(|| Error::UnknownLeek {
                        account: account.to_owned(),
                        leek: leek.to_string(),
                    })?;
                let private: Value = client
                    .get(&format!("leek/get-private/{leek}"), CachePolicy::Bypass)
                    .await?;
                let registered = private
                    .pointer("/tournament/registered")
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
                (
                    format!("leek {leek}"),
                    format!("leek {}", l.name),
                    registered,
                    format!("leek/{prefix}-tournament"),
                    vec![("leek_id", leek.to_string())],
                )
            }
            Entrant::Farmer => {
                if register && farmer.leeks.len() < 2 {
                    return Err(Error::Refused(
                        "the farmer tournament needs at least 2 leeks".into(),
                    ));
                }
                let registered = farmer
                    .other
                    .get("tournament")
                    .and_then(|t| t.get("registered"))
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
                (
                    "farmer".to_owned(),
                    format!("farmer {}", farmer.name),
                    registered,
                    format!("farmer/{prefix}-tournament"),
                    Vec::new(),
                )
            }
            Entrant::Team { composition } => {
                let c = garden
                    .my_compositions
                    .iter()
                    .find(|c| c.id == composition)
                    .ok_or_else(|| {
                        Error::Refused(format!(
                            "composition {composition} is not one of `{account}`'s"
                        ))
                    })?;
                (
                    format!("composition {composition}"),
                    format!("composition {}", c.name),
                    garden.tournaments.compositions.contains(&composition),
                    format!("team/{prefix}-tournament"),
                    vec![("composition_id", composition.to_string())],
                )
            }
        };
        inputs.insert(key, json!(registered));
        if registered == register {
            continue;
        }
        let (via, scope) = m.credential(account, &endpoint).await?;
        calls.push(Call::new(
            account,
            via,
            scope,
            HttpMethod::Post,
            &endpoint,
            &params,
            format!(
                "{prefix} {subject} {} the tournaments",
                if register { "to" } else { "from" }
            ),
        ));
        changes.push(Change::new(
            format!("{account} · {subject} · tournament"),
            state_word(registered),
            state_word(register),
        ));
    }
    Ok(Draft {
        inputs: Value::Object(inputs),
        calls,
        changes,
        ..Draft::default()
    })
}

/// The plan of automatic battle royale (un)registrations (session only).
pub(crate) async fn br_draft(
    m: &Manager,
    account: &str,
    leeks: &[u64],
    register: bool,
) -> Result<Draft> {
    if leeks.is_empty() {
        return Err(Error::Refused("no leek".into()));
    }
    let client = m.reader(account).await?;
    let farmer = client.farmer().await?;
    if register && flag(&farmer, "br_enabled") == Some(false) {
        return Err(Error::Refused(format!(
            "the battle royale is not open to `{account}` yet"
        )));
    }
    let prefix = if register { "register" } else { "unregister" };
    let endpoint = format!("leek/{prefix}-auto-br");
    let mut inputs = serde_json::Map::new();
    let mut calls = Vec::new();
    let mut changes = Vec::new();
    let leeks: BTreeSet<u64> = leeks.iter().copied().collect();
    for leek in leeks {
        let l = farmer
            .leeks
            .values()
            .find(|l| l.id == leek)
            .ok_or_else(|| Error::UnknownLeek {
                account: account.to_owned(),
                leek: leek.to_string(),
            })?;
        if register && l.level < BR_MIN_LEVEL {
            return Err(Error::Refused(format!(
                "leek {} is level {}: the battle royale starts at level {BR_MIN_LEVEL}",
                l.name, l.level
            )));
        }
        let private: Value = client
            .get(&format!("leek/get-private/{leek}"), CachePolicy::Bypass)
            .await?;
        let registered = private
            .get("auto_br")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        inputs.insert(format!("leek {leek}"), json!(registered));
        if registered == register {
            continue;
        }
        let (via, scope) = m.credential(account, &endpoint).await?;
        calls.push(Call::new(
            account,
            via,
            scope,
            HttpMethod::Post,
            &endpoint,
            &[("leek_id", leek.to_string())],
            format!(
                "{prefix} leek {} {} the automatic battle royale",
                l.name,
                if register { "to" } else { "from" }
            ),
        ));
        changes.push(Change::new(
            format!("{account} · leek {} · battle royale", l.name),
            state_word(registered),
            state_word(register),
        ));
    }
    Ok(Draft {
        inputs: Value::Object(inputs),
        calls,
        changes,
        ..Draft::default()
    })
}
