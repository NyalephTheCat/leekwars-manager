//! Accounts and leeks: farmer summaries, a leek's characteristics, capital and equipment.

use leekwars_api::{CachePolicy, Equipped};
use leekwars_data::Stat;
use manager_store::AccountRow;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::error::Result;
use crate::manager::Manager;

/// A leek in an account summary.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct LeekSummary {
    /// Leek id.
    pub id: u64,
    /// Name.
    pub name: String,
    /// Level.
    pub level: u16,
    /// Unspent capital.
    pub capital: u32,
    /// Talent.
    pub talent: i32,
    /// AI path.
    pub ai_path: Option<String>,
}

/// A farmer at a glance.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AccountSummary {
    /// Account name.
    pub name: String,
    /// Farmer id.
    pub farmer_id: u64,
    /// Farmer name.
    pub farmer_name: String,
    /// Habs.
    pub habs: u64,
    /// Crystals.
    pub crystals: u64,
    /// Leeks, by id.
    pub leeks: Vec<LeekSummary>,
}

/// An equipped item.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ItemLine {
    /// Template.
    pub template: i32,
    /// Name.
    pub name: String,
    /// Inventory id of the copy.
    pub inventory_id: u64,
    /// Alteration deltas (components).
    pub stats: Option<Value>,
}

/// A characteristic.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct StatLine {
    /// Name (`life`, `strength`…).
    pub stat: String,
    /// Base and capital.
    pub base: i64,
    /// With the components.
    pub total: i64,
}

/// A leek in detail.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct LeekDetail {
    /// Account.
    pub account: String,
    /// Leek id.
    pub id: u64,
    /// Name.
    pub name: String,
    /// Level.
    pub level: u16,
    /// Unspent capital.
    pub capital: u32,
    /// Talent.
    pub talent: i32,
    /// AI path.
    pub ai_path: Option<String>,
    /// Characteristics.
    pub stats: Vec<StatLine>,
    /// Weapons.
    pub weapons: Vec<ItemLine>,
    /// Chips.
    pub chips: Vec<ItemLine>,
    /// Components by slot.
    pub components: Vec<Option<ItemLine>>,
    /// The worn loadout in lab-loadout's TOML format, capital inferred (feature `lab`).
    pub loadout: Option<String>,
    /// Characteristics the inferred capital does not explain (feature `lab`; empty when
    /// exact).
    pub residual: Vec<StatLine>,
}

impl Manager {
    /// An account's farmer and leeks (refreshes the local accounts index unless read-only).
    pub async fn account_summary(&self, account: &str) -> Result<AccountSummary> {
        let name = self.account(account)?.name.clone();
        let farmer = self.reader(&name).await?.farmer().await?;
        let mut leeks: Vec<LeekSummary> = farmer
            .leeks
            .values()
            .map(|l| LeekSummary {
                id: l.id,
                name: l.name.clone(),
                level: l.level,
                capital: l.capital,
                talent: l.talent,
                ai_path: l.ai_path.clone(),
            })
            .collect();
        leeks.sort_by_key(|l| l.id);
        if !self.is_read_only() {
            self.store().upsert_account(&AccountRow {
                name: name.clone(),
                farmer_id: Some(farmer.id),
                farmer_name: Some(farmer.name.clone()),
                leeks: leeks.len() as u32,
                updated_at: self.now(),
            })?;
        }
        Ok(AccountSummary {
            name,
            farmer_id: farmer.id,
            farmer_name: farmer.name,
            habs: farmer.habs,
            crystals: farmer.crystals,
            leeks,
        })
    }

    /// A leek in detail: characteristics, capital, equipment (and its loadout, with `lab`).
    pub async fn leek_detail(&self, account: &str, leek: &str) -> Result<LeekDetail> {
        let found = self.find_leek(account, leek).await?;
        let game = self.game_data().await?;
        let pl = self
            .reader(account)
            .await?
            .leek_private(found.id, CachePolicy::Bypass)
            .await?;
        let line = |e: &Equipped| ItemLine {
            template: e.template,
            name: Manager::item_name(&game, e.template),
            inventory_id: e.id,
            stats: e.other.get("stats").filter(|s| !s.is_null()).cloned(),
        };
        let stats = Stat::ALL
            .iter()
            .map(|&s| StatLine {
                stat: s.api_name().to_owned(),
                base: pl.stat(s).unwrap_or(0),
                total: pl.total(s).or(pl.stat(s)).unwrap_or(0),
            })
            .collect();
        #[allow(unused_mut)]
        let mut detail = LeekDetail {
            account: account.to_owned(),
            id: pl.id,
            name: pl.name.clone(),
            level: pl.level,
            capital: pl.capital,
            talent: pl.talent,
            ai_path: pl.ai_path().map(str::to_owned),
            stats,
            weapons: pl.weapons.iter().map(line).collect(),
            chips: pl.chips.iter().map(line).collect(),
            components: pl.components.iter().map(|c| c.as_ref().map(line)).collect(),
            loadout: None,
            residual: Vec::new(),
        };
        #[cfg(feature = "lab")]
        {
            let items = self.items().await?;
            let imported =
                lab_loadout::import::from_leek(&pl.to_value(), &items, &pl.name.replace(' ', "-"))
                    .map_err(|e| crate::Error::Build(e.to_string()))?;
            detail.loadout = Some(imported.loadout.to_toml());
            detail.residual = Stat::ALL
                .iter()
                .filter(|&&s| imported.residual[s] != 0)
                .map(|&s| StatLine {
                    stat: s.api_name().to_owned(),
                    base: 0,
                    total: i64::from(imported.residual[s]),
                })
                .collect();
        }
        Ok(detail)
    }
}
