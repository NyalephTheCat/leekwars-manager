//! Inventory and market (read): every inventory list of the farmer, potions and alteration
//! items included, and the copies worn by the leeks.

use std::collections::BTreeMap;

use leekwars_api::{CachePolicy, Farmer};
use leekwars_data::GameData;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::error::Result;
use crate::manager::Manager;

/// Effect code of a restat potion.
const EFFECT_RESTAT: u16 = 1;

/// One stack of the inventory.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Stack {
    /// Inventory list (`weapons`, `potions`, `alterations`…).
    pub list: String,
    /// Inventory id.
    pub inventory_id: u64,
    /// Template.
    pub template: i32,
    /// Name.
    pub name: String,
    /// Copies.
    pub quantity: u32,
    /// Alteration deltas (components).
    pub stats: Option<Value>,
}

/// An account's inventory.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct InventoryReport {
    /// Account.
    pub account: String,
    /// Habs.
    pub habs: u64,
    /// Crystals.
    pub crystals: u64,
    /// Free stacks (not equipped).
    pub stacks: Vec<Stack>,
    /// Copies worn by the leeks, by template (when asked for).
    pub equipped: BTreeMap<i32, u32>,
    /// Restat potions bought or crafted (`potion_restat`).
    pub restat_potions: u32,
    /// Admin restat potions (`potion_restat_admin`, used first).
    pub admin_restat_potions: u32,
    /// Alteration items (vitamins, alloys, boosters), all kinds together.
    pub alteration_items: u32,
}

impl InventoryReport {
    /// Free copies by template.
    pub fn free(&self) -> BTreeMap<i32, u32> {
        let mut out = BTreeMap::new();
        for s in &self.stacks {
            *out.entry(s.template).or_insert(0) += s.quantity;
        }
        out
    }

    /// Copies owned (free and worn) of a template.
    pub fn owned(&self, template: i32) -> u32 {
        self.free().get(&template).copied().unwrap_or(0)
            + self.equipped.get(&template).copied().unwrap_or(0)
    }

    /// The inventory in lab-loadout's format (`{"habs", "crystals", "items": {"<id>": n}}`,
    /// free copies of every list).
    pub fn to_lab_json(&self) -> Value {
        let items: serde_json::Map<String, Value> = self
            .free()
            .into_iter()
            .map(|(t, n)| (t.to_string(), json!(n)))
            .collect();
        json!({"habs": self.habs, "crystals": self.crystals, "items": items})
    }
}

/// Restat potion templates of the game data: (normal, admin).
pub(crate) fn restat_potions(game: &GameData) -> (Vec<i32>, Vec<i32>) {
    let mut normal = Vec::new();
    let mut admin = Vec::new();
    for p in game.potions.iter() {
        if p.effects.iter().any(|e| e.kind == EFFECT_RESTAT) {
            let id = i32::from(p.id.raw());
            if p.name.contains("admin") {
                admin.push(id);
            } else {
                normal.push(id);
            }
        }
    }
    (normal, admin)
}

pub(crate) fn stacks(farmer: &Farmer, game: &GameData) -> Vec<Stack> {
    farmer
        .inventory()
        .map(|(list, i)| Stack {
            list: list.to_owned(),
            inventory_id: i.id,
            template: i.template,
            name: Manager::item_name(game, i.template),
            quantity: i.quantity,
            stats: i.other.get("stats").filter(|s| !s.is_null()).cloned(),
        })
        .collect()
}

/// A line of the market.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct MarketLine {
    /// Item template.
    pub id: i32,
    /// Name.
    pub name: String,
    /// Type code.
    pub kind: u8,
    /// Level.
    pub level: u16,
    /// Price in habs, if sold for habs.
    pub habs: Option<u64>,
    /// Price in crystals, if sold for crystals.
    pub crystals: Option<u64>,
    /// Free copies the account owns.
    pub owned: u32,
}

impl Manager {
    /// An account's inventory: every free stack (weapons, chips, potions, hats, pomps,
    /// resources, components, alterations, schemes, fight packs) and, with `equipped`, the
    /// copies its leeks wear (one more request per leek).
    pub async fn inventory(&self, account: &str, equipped: bool) -> Result<InventoryReport> {
        let game = self.game_data().await?;
        let client = self.reader(account).await?;
        let farmer = client.farmer().await?;
        let stacks = stacks(&farmer, &game);
        let mut worn = BTreeMap::new();
        if equipped {
            for id in farmer.leeks.values().map(|l| l.id) {
                let pl = client.leek_private(id, CachePolicy::Bypass).await?;
                let templates = pl
                    .weapons
                    .iter()
                    .chain(&pl.chips)
                    .chain(pl.components.iter().flatten())
                    .map(|e| e.template);
                for t in templates {
                    *worn.entry(t).or_insert(0) += 1;
                }
            }
        }
        let (normal, admin) = restat_potions(&game);
        let count = |templates: &[i32]| -> u32 {
            stacks
                .iter()
                .filter(|s| s.list == "potions" && templates.contains(&s.template))
                .map(|s| s.quantity)
                .sum()
        };
        Ok(InventoryReport {
            account: account.to_owned(),
            habs: farmer.habs,
            crystals: farmer.crystals,
            restat_potions: count(&normal),
            admin_restat_potions: count(&admin),
            alteration_items: stacks
                .iter()
                .filter(|s| s.list == "alterations")
                .map(|s| s.quantity)
                .sum(),
            stacks,
            equipped: worn,
        })
    }

    /// The market's catalogue with prices and the account's free copies (`filter`: part of
    /// the item name).
    pub async fn market(&self, account: &str, filter: Option<&str>) -> Result<Vec<MarketLine>> {
        let client = self.reader(account).await?;
        let farmer = client.farmer().await?;
        let mut owned: BTreeMap<i32, u32> = BTreeMap::new();
        for (_, i) in farmer.inventory() {
            *owned.entry(i.template).or_insert(0) += i.quantity;
        }
        let mut lines: Vec<MarketLine> = client
            .market_items(CachePolicy::Bypass)
            .await?
            .into_iter()
            .filter(|i| filter.is_none_or(|f| i.name.contains(f)))
            .map(|i| MarketLine {
                id: i.id,
                owned: owned.get(&i.id).copied().unwrap_or(0),
                habs: i.price.filter(|_| i.buyable),
                crystals: i.crystals.filter(|&c| i.buyable_crystals && c > 0),
                name: i.name,
                kind: i.kind,
                level: i.level,
            })
            .collect();
        lines.sort_by_key(|l| l.id);
        Ok(lines)
    }
}

impl Manager {
    /// An item template by id or name (`"49"`, `"potion_restat"`).
    pub async fn item_id(&self, item: &str) -> Result<i32> {
        if let Ok(id) = item.parse::<i32>() {
            return Ok(id);
        }
        let game = self.game_data().await?;
        game.items
            .by_name(item)
            .map(|i| i32::from(i.id.raw()))
            .ok_or_else(|| crate::Error::Refused(format!("no item named `{item}`")))
    }
}
