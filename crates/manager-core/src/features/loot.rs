//! Loot: what fights bring (dropped items, per fight from the reports; the inventory's
//! change over a routine run), what it unlocks (a new weapon, chip or component, or a craft
//! the resources now allow) and the leeks that could use it.
//!
//! Facts: a fight's report (`fight/get`) gives each leek its `resources` (template →
//! quantity: resources, sometimes potions or other items) and its `level` after the fight.
//! `farmer/get-from-token` lists the free copies of every inventory list (weapons, chips,
//! components, resources, schemes, potions…); worn copies are only in each leek's
//! `leek/get-private` (weapons, chips, components). Crafting (`item/craft`, `scheme_id`) needs
//! the scheme item and the ingredients of the game data's `schemes` (a 3×3 grid of
//! `[template, quantity]`); the scheme itself is not consumed.

use std::collections::BTreeMap;

use leekwars_api::CachePolicy;
use leekwars_data::{GameData, ItemId, ItemKind};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::error::Result;
use crate::manager::Manager;

/// How deep crafting recurses into ingredients that must be crafted too.
const CRAFT_DEPTH: u32 = 3;

/// A leek as loot sees it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct LootLeek {
    /// Leek id.
    pub id: u64,
    /// Name.
    pub name: String,
    /// Level.
    pub level: u16,
}

/// An account's possessions at a time: copies owned (free and worn) by template.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Possessions {
    /// Copies by template.
    pub owned: BTreeMap<i32, u32>,
    /// The leeks.
    pub leeks: Vec<LootLeek>,
}

/// Items gained (or spent) by an account.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct LootLine {
    /// Account.
    pub account: String,
    /// Template.
    pub template: i32,
    /// Name.
    pub name: String,
    /// Copies (negative: spent).
    pub quantity: i64,
}

/// Something new a leek could use.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Unlock {
    /// Account.
    pub account: String,
    /// Leek id.
    pub leek: u64,
    /// Leek name.
    pub leek_name: String,
    /// What (`new item magnum`, `craft of X now possible`).
    pub reason: String,
}

/// The change from `before` to `after`, by template (zero changes left out).
pub fn diff(before: &BTreeMap<i32, u32>, after: &BTreeMap<i32, u32>) -> BTreeMap<i32, i64> {
    let mut out = BTreeMap::new();
    for t in before.keys().chain(after.keys()) {
        let d = i64::from(after.get(t).copied().unwrap_or(0))
            - i64::from(before.get(t).copied().unwrap_or(0));
        if d != 0 {
            out.insert(*t, d);
        }
    }
    out
}

fn item(game: &GameData, template: i32) -> Option<&leekwars_data::Item> {
    u16::try_from(template)
        .ok()
        .and_then(|t| game.items.get(ItemId::new(t)))
}

/// Whether a template is equipment (weapon, chip, component).
fn equipment(game: &GameData, template: i32) -> bool {
    item(game, template).is_some_and(|i| {
        matches!(
            i.kind,
            ItemKind::Weapon | ItemKind::Chip | ItemKind::Component
        )
    })
}

/// Takes one copy of `template` from `stock`, crafting it (recursively, ingredients first)
/// when there is none; `stock` is unchanged on failure.
fn acquire(game: &GameData, stock: &mut BTreeMap<i32, u32>, template: i32, depth: u32) -> bool {
    if let Some(q) = stock.get_mut(&template).filter(|q| **q > 0) {
        *q -= 1;
        return true;
    }
    if depth > CRAFT_DEPTH {
        return false;
    }
    for scheme in game
        .schemes
        .iter()
        .filter(|s| i32::from(s.result.raw()) == template)
    {
        let id = scheme.id.raw().to_string();
        let owns_scheme = game
            .items
            .iter()
            .filter(|i| i.kind == ItemKind::Scheme && i.params == id)
            .any(|i| stock.get(&i32::from(i.id.raw())).is_some_and(|&q| q > 0));
        if !owns_scheme {
            continue;
        }
        let mut trial = stock.clone();
        let ok = scheme.grid.iter().flatten().all(|g| {
            (0..g.quantity).all(|_| acquire(game, &mut trial, i32::from(g.item.raw()), depth + 1))
        });
        if ok {
            *trial.entry(template).or_insert(0) += scheme.quantity.max(1) - 1;
            *stock = trial;
            return true;
        }
    }
    false
}

/// Whether one copy of `template` could be crafted from `owned` (it is not owned).
pub fn craftable(game: &GameData, owned: &BTreeMap<i32, u32>, template: i32) -> bool {
    let mut stock = owned.clone();
    stock.remove(&template);
    acquire(game, &mut stock, template, 0)
}

/// What became usable between `before` and `after`: an equipment template the account did
/// not have, or a craft of one it has not that is now possible; each for the leeks of a high
/// enough level.
pub fn unlocks(
    game: &GameData,
    account: &str,
    before: &Possessions,
    after: &Possessions,
) -> Vec<Unlock> {
    let mut found: Vec<(i32, String)> = Vec::new();
    let has = |p: &Possessions, t: i32| p.owned.get(&t).is_some_and(|&q| q > 0);
    for (&t, &q) in &after.owned {
        if q > 0 && !has(before, t) && equipment(game, t) {
            found.push((t, format!("new item {}", Manager::item_name(game, t))));
        }
    }
    // Crafts: only worth checking when something was gained.
    if after
        .owned
        .iter()
        .any(|(t, &q)| q > before.owned.get(t).copied().unwrap_or(0))
    {
        let mut results: Vec<i32> = game
            .schemes
            .iter()
            .map(|s| i32::from(s.result.raw()))
            .filter(|&t| equipment(game, t) && !has(after, t))
            .collect();
        results.sort_unstable();
        results.dedup();
        for t in results {
            if craftable(game, &after.owned, t) && !craftable(game, &before.owned, t) {
                found.push((
                    t,
                    format!("craft of {} now possible", Manager::item_name(game, t)),
                ));
            }
        }
    }
    let mut out = Vec::new();
    for (t, reason) in found {
        let level = item(game, t).map_or(0, |i| i.level);
        for l in after.leeks.iter().filter(|l| l.level >= level) {
            out.push(Unlock {
                account: account.to_owned(),
                leek: l.id,
                leek_name: l.name.clone(),
                reason: reason.clone(),
            });
        }
    }
    out
}

/// What a fight's report says of the account's leeks: their level after it, and the items
/// they dropped (template → quantity), for the leeks among `ours`.
pub fn from_report(fight: &Value, ours: &[u64]) -> (BTreeMap<u64, u16>, BTreeMap<i32, i64>) {
    let mut levels = BTreeMap::new();
    let mut drops = BTreeMap::new();
    let Some(report) = fight.get("report") else {
        return (levels, drops);
    };
    for key in ["leeks1", "leeks2", "leeks"] {
        for l in report
            .get(key)
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            let Some(id) = l.get("id").and_then(Value::as_u64) else {
                continue;
            };
            if !ours.contains(&id) {
                continue;
            }
            if let Some(level) = l
                .get("level")
                .and_then(Value::as_u64)
                .and_then(|x| u16::try_from(x).ok())
            {
                levels.insert(id, level);
            }
            for (t, q) in l
                .get("resources")
                .and_then(Value::as_object)
                .into_iter()
                .flatten()
            {
                if let (Ok(t), Some(q)) = (t.parse::<i32>(), q.as_i64()) {
                    *drops.entry(t).or_insert(0) += q;
                }
            }
        }
    }
    (levels, drops)
}

impl Manager {
    /// The loot of a fight plan: the account's possessions after it compared with `before`,
    /// recorded (`plan:<id>`), and what that made usable (new equipment, possible crafts) for
    /// the leeks that could use it, which are flagged for re-optimisation.
    pub(crate) async fn plan_loot(
        &self,
        plan: &str,
        account: &str,
        before: &Possessions,
    ) -> (Vec<LootLine>, Vec<Unlock>) {
        let (Ok(game), Ok(after)) = (self.game_data().await, self.possessions(account).await)
        else {
            return (Vec::new(), Vec::new());
        };
        let changes = diff(&before.owned, &after.owned);
        let rows: Vec<manager_store::LootRow> = changes
            .iter()
            .map(|(&template, &quantity)| manager_store::LootRow {
                account: account.to_owned(),
                source: format!("plan:{plan}"),
                template,
                quantity,
                at: self.now(),
            })
            .collect();
        if !rows.is_empty() {
            let _ = self.store().add_loot(&rows);
        }
        let loot = changes
            .into_iter()
            .map(|(template, quantity)| LootLine {
                account: account.to_owned(),
                template,
                name: Manager::item_name(&game, template),
                quantity,
            })
            .collect();
        let found = unlocks(&game, account, before, &after);
        for u in &found {
            let _ = self.flag_reopt(account, u.leek, &u.leek_name, u.reason.clone(), None);
        }
        (loot, found)
    }

    /// An account's possessions now (`farmer/get-from-token` and each leek's
    /// `leek/get-private` for the worn copies).
    pub async fn possessions(&self, account: &str) -> Result<Possessions> {
        let client = self.reader(account).await?;
        let farmer = client.farmer().await?;
        let mut owned: BTreeMap<i32, u32> = BTreeMap::new();
        for (_, i) in farmer.inventory() {
            *owned.entry(i.template).or_insert(0) += i.quantity;
        }
        let mut leeks = Vec::new();
        for l in farmer.leeks.values() {
            let pl = client.leek_private(l.id, CachePolicy::Bypass).await?;
            for e in pl
                .weapons
                .iter()
                .chain(&pl.chips)
                .chain(pl.components.iter().flatten())
            {
                *owned.entry(e.template).or_insert(0) += 1;
            }
            leeks.push(LootLeek {
                id: l.id,
                name: l.name.clone(),
                level: pl.level.max(l.level),
            });
        }
        leeks.sort_by_key(|l| l.id);
        Ok(Possessions { owned, leeks })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn diffs_and_reads_reports() {
        let before = BTreeMap::from([(1, 2), (2, 1)]);
        let after = BTreeMap::from([(1, 5), (3, 1)]);
        assert_eq!(
            diff(&before, &after),
            BTreeMap::from([(1, 3), (2, -1), (3, 1)])
        );
        let fight = json!({"report": {"leeks1": [
            {"id": 7, "level": 12, "resources": {"206": 2, "181": 1}},
            {"id": 8, "level": 30, "resources": {"206": 1}}
        ], "leeks2": [{"id": -1, "mob": true}]}});
        let (levels, drops) = from_report(&fight, &[7]);
        assert_eq!(levels, BTreeMap::from([(7, 12)]));
        assert_eq!(drops, BTreeMap::from([(206, 2), (181, 1)]));
        assert!(from_report(&json!({}), &[7]).0.is_empty());
    }

    /// The test game data with a scheme: core (290, level 41) from 2 × resource 9001 and
    /// 1 × resource 9002, with the scheme item 9003.
    fn game() -> GameData {
        let mut v: Value =
            serde_json::from_str(include_str!("../../tests/fixtures/game-data.json")).unwrap();
        let resource = |id: u32, name: &str, kind: u32, params: &str| {
            json!({"buyable": false, "buyable_crystals": false, "crystals": 0, "id": id,
                   "level": 1, "market": false, "name": name, "params": params, "price": null,
                   "public": true, "rarity": 0, "sellable": true, "singleton": false,
                   "trophy": null, "type": kind})
        };
        let items = &mut v["data"]["items"];
        items["9001"] = resource(9001, "res_a", 7, "");
        items["9002"] = resource(9002, "res_b", 7, "");
        items["9003"] = resource(9003, "scheme_core", 9, "1");
        v["data"]["schemes"]["1"] = json!({"comment": "core", "id": 1,
            "items": [[9001, 2], null, [9002, 1], null, null, null, null, null, null],
            "quantity": 1, "result": 290});
        GameData::from_json(&serde_json::to_vec(&v).unwrap()).unwrap()
    }

    #[test]
    fn finds_new_items_and_crafts() {
        let game = game();
        let leeks = vec![
            LootLeek {
                id: 1,
                name: "Low".into(),
                level: 20,
            },
            LootLeek {
                id: 2,
                name: "High".into(),
                level: 300,
            },
        ];
        let p = |owned: &[(i32, u32)]| Possessions {
            owned: owned.iter().copied().collect(),
            leeks: leeks.clone(),
        };
        let before = p(&[(9003, 1), (9001, 1), (9002, 1)]);
        assert!(!craftable(&game, &before.owned, 290));
        // One more resource: the core (level 41) can be crafted, by the level-300 leek only.
        let after = p(&[(9003, 1), (9001, 2), (9002, 1)]);
        assert!(craftable(&game, &after.owned, 290));
        let u = unlocks(&game, "a", &before, &after);
        assert_eq!(u.len(), 1, "{u:?}");
        assert_eq!(
            (u[0].leek, u[0].reason.as_str()),
            (2, "craft of core now possible")
        );
        // Without the scheme, no craft.
        assert!(!craftable(&game, &p(&[(9001, 5), (9002, 5)]).owned, 290));
        // A dropped weapon (katana, level 257) is new for the level-300 leek.
        let dropped = p(&[(9003, 1), (9001, 1), (9002, 1), (107, 1)]);
        let u = unlocks(&game, "a", &before, &dropped);
        assert_eq!(u.len(), 1);
        assert!(u[0].reason.starts_with("new item"), "{u:?}");
        // Nothing new: nothing unlocked.
        assert!(unlocks(&game, "a", &after, &after).is_empty());
    }
}
