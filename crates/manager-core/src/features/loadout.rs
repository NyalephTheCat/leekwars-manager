//! Loadouts: applying a build to a leek (equipment and capital, with a restat potion when
//! capital must be taken back) and restats.
//!
//! Builds are validated by lab-loadout's rules (feature `lab`): this crate holds no game rule
//! of its own.

use leekwars_api::CachePolicy;
use leekwars_data::Stat;
use serde_json::json;

use super::inventory::restat_potions;
use crate::error::{Error, Result};
use crate::manager::Manager;
use crate::plan::{Call, Change, Cost, Draft, HttpMethod};

pub(crate) async fn restat_draft(m: &Manager, account: &str, leek: u64) -> Result<Draft> {
    let game = m.game_data().await?;
    let client = m.reader(account).await?;
    let farmer = client.farmer().await?;
    let pl = client.leek_private(leek, CachePolicy::Bypass).await?;
    let total = leekwars_data::rules::total_capital(pl.level).unwrap_or(0);
    let spent = total.saturating_sub(pl.capital);
    if spent == 0 {
        return Err(Error::Refused(format!(
            "leek {} has spent no capital: nothing to take back",
            pl.name
        )));
    }
    let (normal, admin) = restat_potions(&game);
    // The admin potion first (it is not sold), then the normal one.
    let potion = admin
        .iter()
        .chain(&normal)
        .find_map(|t| farmer.potions.iter().find(|p| p.template == *t))
        .ok_or_else(|| {
            Error::Refused("no restat potion owned (buy one: `lw market buy`)".into())
        })?;
    let (via, scope) = m.credential(account, "leek/use-potion").await?;
    let potion_name = Manager::item_name(&game, potion.template);
    Ok(Draft {
        inputs: json!({
            "leek": {"id": pl.id, "level": pl.level, "capital": pl.capital,
                     "stats": leekwars_data::Stat::ALL.iter().map(|&s| pl.stat(s)).collect::<Vec<_>>()},
            "potion": {"id": potion.id, "template": potion.template, "quantity": potion.quantity},
        }),
        calls: vec![Call::new(
            account,
            via,
            scope,
            HttpMethod::Post,
            "leek/use-potion",
            &[
                ("leek_id", pl.id.to_string()),
                ("potion_id", potion.id.to_string()),
            ],
            format!("use {potion_name} on leek {}", pl.name),
        )],
        changes: vec![
            Change::new(
                format!("leek {} · unspent capital", pl.name),
                pl.capital,
                total,
            ),
            Change::new(
                format!("{account} · {potion_name}"),
                potion.quantity,
                potion.quantity - 1,
            ),
        ],
        warnings: vec![format!(
            "every characteristic of {} goes back to its base value",
            pl.name
        )],
        cost: Cost {
            potions: 1,
            ..Cost::default()
        },
    })
}

/// Points of `stat` that `capital` buys on top of `bought` points already bought, and the
/// capital it takes (the site's price tiers; what cannot buy a whole step stays unspent).
pub(crate) fn capital_purchase(stat: Stat, bought: u32, capital: u32) -> (u32, u32) {
    let tiers = leekwars_data::rules::tiers(stat);
    let (mut points, mut spent) = (0u32, 0u32);
    loop {
        let at = bought + points;
        let Some(t) = tiers.iter().rev().find(|t| t.from <= at).or(tiers.first()) else {
            break;
        };
        if capital - spent < t.capital {
            break;
        }
        points += t.points;
        spent += t.capital;
    }
    (points, spent)
}

/// The plan spending a leek's unspent capital on one characteristic (`leek/spend-capital`,
/// an `account` key); nothing to do when the capital buys nothing.
pub(crate) async fn capital_draft(
    m: &Manager,
    account: &str,
    leek: u64,
    stat: &str,
) -> Result<Draft> {
    let stat: Stat = stat
        .parse()
        .map_err(|_| Error::Refused(format!("unknown characteristic `{stat}`")))?;
    let client = m.reader(account).await?;
    let pl = client.leek_private(leek, CachePolicy::Bypass).await?;
    let base = leekwars_data::rules::base_stats(pl.level)
        .map(|b| i64::from(b[stat]))
        .unwrap_or(0);
    let now = pl.stat(stat).unwrap_or(base);
    let bought = u32::try_from(now - base).unwrap_or(0);
    let (points, spent) = capital_purchase(stat, bought, pl.capital);
    let inputs = json!({"leek": {"id": pl.id, "level": pl.level, "capital": pl.capital},
                        "stat": stat.api_name(), "value": now});
    if points == 0 {
        return Ok(Draft {
            inputs,
            ..Draft::default()
        });
    }
    let (via, scope) = m.credential(account, "leek/spend-capital").await?;
    let characteristics = json!({ stat.api_name(): points }).to_string();
    Ok(Draft {
        inputs,
        calls: vec![Call::new(
            account,
            via,
            scope,
            HttpMethod::Post,
            "leek/spend-capital",
            &[
                ("leek_id", pl.id.to_string()),
                ("characteristics", characteristics),
            ],
            format!(
                "spend {spent} capital of leek {} on {points} {}",
                pl.name,
                stat.api_name()
            ),
        )],
        changes: vec![
            Change::new(
                format!("leek {} · {}", pl.name, stat.api_name()),
                now,
                now + i64::from(points),
            ),
            Change::new(
                format!("leek {} · unspent capital", pl.name),
                pl.capital,
                pl.capital - spent,
            ),
        ],
        warnings: Vec::new(),
        cost: Cost::default(),
    })
}

#[cfg(not(feature = "lab"))]
pub(crate) async fn apply_draft(
    _m: &Manager,
    _account: &str,
    _leek: u64,
    _build: &str,
    _name: &str,
) -> Result<Draft> {
    Err(Error::FeatureDisabled {
        what: "applying a build".into(),
        feature: "lab",
    })
}

#[cfg(feature = "lab")]
pub(crate) use with_lab::apply_draft;

#[cfg(feature = "lab")]
mod with_lab {
    use std::collections::BTreeMap;

    use lab_loadout::avail::{self, Inventory, LeekChange, Prices};
    use lab_loadout::{Items, Kind, Loadout, LoadoutFile, Policy, import, validate};
    use leekwars_api::{CachePolicy, Farmer};
    use leekwars_data::Stat;
    use serde_json::{Value, json};
    use sha2::{Digest, Sha256};

    use super::restat_potions;
    use crate::error::{Error, Result};
    use crate::manager::Manager;
    use crate::plan::{Call, Change, Cost, Draft, HttpMethod, Param, ParamValue, hex};

    /// Parses a build: the official loadout format (JSON with `"type": "leek-wars-loadout"`,
    /// no level: the leek's) or lab-loadout's TOML/JSON (its level must be the leek's).
    pub(crate) fn parse_build(
        text: &str,
        level: u16,
        items: &Items,
        warnings: &mut Vec<String>,
    ) -> Result<Loadout> {
        if text.trim_start().starts_with('{')
            && let Ok(v) = serde_json::from_str::<Value>(text)
            && import::is_official(&v)
        {
            return import::from_official(&v, level, items)
                .map_err(|e| Error::Build(e.to_string()));
        }
        let file = LoadoutFile::parse(text).map_err(|e| Error::Build(e.to_string()))?;
        let mut loadout = file
            .resolve(items)
            .map_err(|e| Error::Build(e.to_string()))?;
        if loadout.level != level {
            warnings.push(format!(
                "the build is for level {}, the leek is level {level}: checked at {level}",
                loadout.level
            ));
            loadout.level = level;
        }
        Ok(loadout)
    }

    fn inventory(farmer: &Farmer) -> Inventory {
        let mut items = BTreeMap::new();
        for (_, i) in farmer.inventory() {
            *items.entry(i.template).or_insert(0) += i.quantity;
        }
        Inventory {
            habs: farmer.habs,
            crystals: farmer.crystals,
            items,
        }
    }

    fn components_json(l: &Loadout) -> String {
        let list: Vec<Value> = l
            .components
            .iter()
            .enumerate()
            .map(|(index, c)| {
                let stats = if c.delta.is_empty() {
                    Value::Null
                } else {
                    c.delta
                        .iter()
                        .map(|(s, v)| (s.api_name().to_owned(), json!(v)))
                        .collect::<serde_json::Map<_, _>>()
                        .into()
                };
                json!({"index": index, "template": c.item, "stats": stats})
            })
            .collect();
        Value::Array(list).to_string()
    }

    fn capital_json(l: &Loadout) -> String {
        let map: serde_json::Map<String, Value> = l
            .capital
            .iter()
            .filter(|(_, c)| **c > 0)
            .map(|(s, c)| (s.api_name().to_owned(), json!(c)))
            .collect();
        Value::Object(map).to_string()
    }

    fn changes(
        leek: &str,
        current: &Loadout,
        target: &Loadout,
        items: &Items,
        out: &mut Vec<Change>,
    ) {
        for stat in Stat::ALL {
            let before = current.capital.get(&stat).copied().unwrap_or(0);
            let after = target.capital.get(&stat).copied().unwrap_or(0);
            if before != after {
                out.push(Change::new(
                    format!("leek {leek} · {} capital", stat.api_name()),
                    before,
                    after,
                ));
            }
        }
        let mut diff = |kind: Kind, label: &str, before: &[i32], after: &[i32]| {
            for id in before.iter().filter(|i| !after.contains(i)) {
                out.push(Change::new(
                    format!("leek {leek} · {label}"),
                    items.name(kind, *id),
                    "-",
                ));
            }
            for id in after.iter().filter(|i| !before.contains(i)) {
                out.push(Change::new(
                    format!("leek {leek} · {label}"),
                    "-",
                    items.name(kind, *id),
                ));
            }
        };
        diff(Kind::Weapon, "weapon", &current.weapons, &target.weapons);
        diff(Kind::Chip, "chip", &current.chips, &target.chips);
        let slots = current.components.len().max(target.components.len());
        for slot in 0..slots {
            let a = current.components.get(slot);
            let b = target.components.get(slot);
            if a != b {
                let show = |c: Option<&lab_loadout::ComponentSlot>| {
                    c.map_or_else(
                        || "-".to_owned(),
                        |c| {
                            let mut s = items.name(Kind::Component, c.item);
                            if !c.delta.is_empty() {
                                s.push_str(&format!(" {:?}", c.delta));
                            }
                            s
                        },
                    )
                };
                out.push(Change::new(
                    format!("leek {leek} · component slot {slot}"),
                    show(a),
                    show(b),
                ));
            }
        }
    }

    pub(crate) async fn apply_draft(
        m: &Manager,
        account: &str,
        leek: u64,
        build: &str,
        build_name: &str,
    ) -> Result<Draft> {
        let items = m.items().await?;
        let game = m.game_data().await?;
        let client = m.reader(account).await?;
        let pl = client.leek_private(leek, CachePolicy::Bypass).await?;
        let mut warnings = Vec::new();
        let imported = import::from_leek(&pl.to_value(), &items, &format!("leek {}", pl.id))
            .map_err(|e| Error::Build(e.to_string()))?;
        if !imported.exact() {
            warnings.push(format!(
                "the worn capital is inferred and leaves {} unexplained",
                import::describe_residual(&imported.residual)
            ));
        }
        let current = imported.loadout;
        let mut target = parse_build(build, pl.level, &items, &mut warnings)?;
        target.name = build_name.to_owned();
        let validation = validate(
            &target,
            &items,
            &Policy {
                obtainable_only: true,
            },
        );
        let errors: Vec<String> = validation.errors().map(ToString::to_string).collect();
        if !errors.is_empty() {
            return Err(Error::Refused(format!(
                "the build breaks the game rules: {}",
                errors.join("; ")
            )));
        }
        warnings.extend(validation.warnings().map(ToString::to_string));
        let farmer = client.farmer().await?;
        let inventory = inventory(&farmer);
        let change = LeekChange {
            name: pl.name.clone(),
            current: current.clone(),
            target: target.clone(),
        };
        let prices = Prices {
            craft: false,
            buy: false,
            ..Prices::default()
        };
        let check =
            avail::check_account(&items, &inventory, std::slice::from_ref(&change), &prices);
        if !check.feasible {
            return Err(Error::Refused(format!(
                "the account cannot equip it: {}",
                check.problems.join("; ")
            )));
        }
        let restat = change.needs_restat();
        let (normal, admin) = restat_potions(&game);
        let potions: BTreeMap<i32, u32> = farmer
            .potions
            .iter()
            .filter(|p| normal.contains(&p.template) || admin.contains(&p.template))
            .map(|p| (p.template, p.quantity))
            .collect();
        let target_items: Vec<i32> = avail::equipment(&target).collect();
        let stock: BTreeMap<i32, u32> = target_items
            .iter()
            .map(|t| (*t, inventory.count(*t)))
            .collect();
        let inputs = json!({
            "leek": {
                "id": pl.id, "level": pl.level, "capital": pl.capital,
                "stats": Stat::ALL.iter().map(|&s| pl.stat(s)).collect::<Vec<_>>(),
                "weapons": pl.weapons.iter().map(|e| [i64::from(e.template), e.id as i64]).collect::<Vec<_>>(),
                "chips": pl.chips.iter().map(|e| [i64::from(e.template), e.id as i64]).collect::<Vec<_>>(),
                "components": pl.components.iter().map(|c| c.as_ref().map(|e|
                    json!([e.template, e.id, e.other.get("stats")]))).collect::<Vec<_>>(),
            },
            "potions": potions,
            "stock": stock,
            "build": hex(&Sha256::digest(build.as_bytes())),
        });
        let mut draft = Draft {
            inputs,
            warnings,
            ..Draft::default()
        };
        if current.with_items_of(&target) == target && current.capital == target.capital {
            draft.warnings.push(format!(
                "leek {} already wears this build: nothing to do",
                pl.name
            ));
            return Ok(draft);
        }
        changes(&pl.name, &current, &target, &items, &mut draft.changes);
        if restat {
            let admin_left: u32 = admin.iter().filter_map(|t| potions.get(t)).sum();
            let normal_left: u32 = normal.iter().filter_map(|t| potions.get(t)).sum();
            draft.changes.push(Change::new(
                format!("{account} · restat potions (admin, normal)"),
                format!("{admin_left}, {normal_left}"),
                if admin_left > 0 {
                    format!("{}, {normal_left}", admin_left - 1)
                } else {
                    format!("{admin_left}, {}", normal_left.saturating_sub(1))
                },
            ));
            draft.cost = Cost {
                potions: 1,
                ..Cost::default()
            };
        }
        let name = format!("lw {build_name}");
        let weapons: Vec<i32> = target.weapons.clone();
        let (via, scope) = m.credential(account, "loadout/create").await?;
        draft.calls.push(Call::new(
            account,
            via,
            scope,
            HttpMethod::Post,
            "loadout/create",
            &[
                ("name", name.clone()),
                ("icon", String::new()),
                ("weapons", json!(weapons).to_string()),
                ("chips", json!(target.chips).to_string()),
                ("components", components_json(&target)),
                ("stats", capital_json(&target)),
            ],
            format!("save the build as loadout `{name}`"),
        ));
        let (via, scope) = m.credential(account, "loadout/apply").await?;
        let mut apply = Call::new(
            account,
            via,
            scope,
            HttpMethod::Post,
            "loadout/apply",
            &[
                ("leek_id", pl.id.to_string()),
                ("use_restat", restat.to_string()),
            ],
            if restat {
                format!("apply it to leek {} with a restat potion", pl.name)
            } else {
                format!("apply it to leek {}", pl.name)
            },
        );
        apply.params.insert(
            0,
            Param {
                name: "set_id".into(),
                value: ParamValue::FromCall {
                    call: 0,
                    pointer: "/set/id".into(),
                },
            },
        );
        draft.calls.push(apply);
        Ok(draft)
    }
}

#[cfg(test)]
mod capital_tests {
    use super::*;

    #[test]
    fn capital_buys_from_the_current_tier() {
        // Life: 4 per capital up to 1000 bought, then 3.
        assert_eq!(capital_purchase(Stat::Life, 0, 5), (20, 5));
        assert_eq!(capital_purchase(Stat::Life, 996, 3), (10, 3));
        // Strength: 2 per capital up to 200, then 1; nothing left over.
        assert_eq!(capital_purchase(Stat::Strength, 198, 3), (4, 3));
        // TP: 30 capital a point at first; 29 buys nothing.
        assert_eq!(capital_purchase(Stat::Tp, 0, 29), (0, 0));
    }
}
