//! The forge: altering a component with alteration items. The plan always carries the
//! server's preview (success and break odds); the alteration is never sent without it, and
//! is refused when the break probability is above the configured cap
//! (`[forge] max_break_percent`).

use std::collections::BTreeMap;

use leekwars_api::CachePolicy;
use leekwars_data::AlterationId;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::error::{Error, Result};
use crate::manager::Manager;
use crate::plan::{Call, Change, Draft, HttpMethod};
use crate::scope::{Credential, Scope};

/// Alterations one attempt may use (`too_many_alterations` above).
pub const MAX_ALTERATIONS: u32 = 8;

/// A component instance of an account (free or worn).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ComponentLine {
    /// Inventory id of the instance.
    pub inventory_id: u64,
    /// Item template.
    pub template: i32,
    /// Name.
    pub name: String,
    /// Alteration deltas already on it.
    pub stats: Option<Value>,
    /// The leek wearing it, if any.
    pub worn_by: Option<String>,
}

/// An alteration of the game data, and the items of it the account owns.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AlterationLine {
    /// Alteration id (what [`crate::Request::ForgeAlter`] takes).
    pub id: u16,
    /// Item template of the alteration item.
    pub item: i32,
    /// Name.
    pub name: String,
    /// Characteristic it alters.
    pub stat: String,
    /// Items owned.
    pub owned: u32,
}

/// What the forge page needs: the components and the alteration items of an account.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ForgeCatalog {
    /// Account.
    pub account: String,
    /// Component instances, free and worn.
    pub components: Vec<ComponentLine>,
    /// Every alteration of the game data, with the items owned.
    pub alterations: Vec<AlterationLine>,
    /// Alterations per attempt at most.
    pub max_alterations: u32,
    /// The configured break cap (percent).
    pub max_break_percent: u32,
}

/// A characteristic an alteration may roll.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Roll {
    /// Characteristic.
    pub stat: String,
    /// Delta on the component now.
    pub current: String,
    /// Points gained if it succeeds.
    pub points: String,
}

/// The server's preview of an alteration (`component/alteration-preview`, a read).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ForgePreview {
    /// Account.
    pub account: String,
    /// Inventory id of the component instance.
    pub component: u64,
    /// Its template.
    pub template: i32,
    /// Its name.
    pub name: String,
    /// The leek wearing it, if any.
    pub worn_by: Option<String>,
    /// The recipe (alteration id, count), merged and sorted.
    pub alterations: Vec<(u16, u32)>,
    /// Whether the alterations fit on the component.
    pub fits: bool,
    /// Success probability (0 to 1).
    pub success: Option<f64>,
    /// Break probability (0 to 1).
    pub breaks: Option<f64>,
    /// What may be gained.
    pub rolls: Vec<Roll>,
    /// The configured break cap (percent).
    pub max_break_percent: u32,
    /// Why it cannot be planned (does not fit, over the break cap), if so.
    pub blocked: Option<String>,
    /// The server's answer, as received.
    pub raw: Value,
}

fn percent(v: Option<&Value>) -> String {
    match v.and_then(Value::as_f64) {
        // The site gives probabilities in [0, 1].
        Some(p) if p <= 1.0 => format!("{:.1} %", p * 100.0),
        Some(p) => format!("{p:.1} %"),
        None => "?".to_owned(),
    }
}

/// A probability as the site gives it (0 to 1; some answers in percent).
fn probability(v: Option<&Value>) -> Option<f64> {
    v.and_then(Value::as_f64)
        .map(|p| if p > 1.0 { p / 100.0 } else { p })
}

struct Prepared {
    alterations: BTreeMap<u16, u32>,
    template: i32,
    stats: Option<Value>,
    worn_by: Option<String>,
    name: String,
    owned: BTreeMap<u16, u32>,
    item_changes: Vec<Change>,
    recipe: String,
    via: Credential,
    scope: Scope,
    preview: Value,
}

impl Prepared {
    fn subject(&self, component: u64) -> String {
        match &self.worn_by {
            Some(leek) => format!("{} #{component} (worn by {leek})", self.name),
            None => format!("{} #{component}", self.name),
        }
    }

    fn rolls(&self) -> Vec<Roll> {
        self.preview
            .get("rolls")
            .and_then(Value::as_object)
            .into_iter()
            .flatten()
            .map(|(stat, roll)| Roll {
                stat: stat.clone(),
                current: self
                    .stats
                    .as_ref()
                    .and_then(|s| s.get(stat))
                    .map_or_else(|| "0".to_owned(), ToString::to_string),
                points: roll.get("points").unwrap_or(roll).to_string(),
            })
            .collect()
    }

    /// Why it cannot be planned, if so.
    fn blocked(&self, cap: u32) -> Option<String> {
        if self.preview.get("fits").and_then(Value::as_bool) == Some(false) {
            return Some(format!("the alterations do not fit on {}", self.name));
        }
        match probability(self.preview.get("break_probability")) {
            Some(p) if p * 100.0 > f64::from(cap) => Some(format!(
                "the component breaks with probability {}, above the cap of {cap} % ([forge] max_break_percent)",
                percent(Some(&json!(p)))
            )),
            _ => None,
        }
    }
}

async fn prepare(
    m: &Manager,
    account: &str,
    component: u64,
    alterations: &[(u16, u32)],
) -> Result<Prepared> {
    let mut merged: BTreeMap<u16, u32> = BTreeMap::new();
    for &(id, n) in alterations {
        *merged.entry(id).or_insert(0) += n;
    }
    merged.retain(|_, n| *n > 0);
    let total: u32 = merged.values().sum();
    if total == 0 {
        return Err(Error::Refused("no alteration given".into()));
    }
    if total > MAX_ALTERATIONS {
        return Err(Error::Refused(format!(
            "{total} alterations: at most {MAX_ALTERATIONS} per attempt"
        )));
    }
    let game = m.game_data().await?;
    let reader = m.reader(account).await?;
    let farmer = reader.farmer().await?;
    // The component instance: free, or worn by a leek.
    let mut instance = farmer
        .components
        .iter()
        .find(|c| c.id == component)
        .map(|c| (c.template, c.other.get("stats").cloned(), None));
    if instance.is_none() {
        for leek in farmer.leeks.values() {
            let pl = reader.leek_private(leek.id, CachePolicy::Bypass).await?;
            if let Some(c) = pl.components.iter().flatten().find(|c| c.id == component) {
                instance = Some((c.template, c.other.get("stats").cloned(), Some(pl.name)));
                break;
            }
        }
    }
    let (template, stats, worn_by) = instance.ok_or_else(|| {
        Error::Refused(format!(
            "account `{account}` has no component instance {component}"
        ))
    })?;
    let name = Manager::item_name(&game, template);
    let mut item_changes = Vec::new();
    let mut owned_by_alteration = BTreeMap::new();
    for (&id, &count) in &merged {
        let alteration = game
            .alterations
            .get(AlterationId::new(id))
            .ok_or_else(|| Error::Refused(format!("no alteration {id} in the game data")))?;
        let item = i32::from(alteration.item.raw());
        let owned: u32 = farmer
            .alterations
            .iter()
            .filter(|a| a.template == item)
            .map(|a| a.quantity)
            .sum();
        if owned < count {
            return Err(Error::Refused(format!(
                "{count} × {} needed, {owned} owned",
                alteration.name
            )));
        }
        owned_by_alteration.insert(id, owned);
        item_changes.push(Change::new(
            format!("{account} · {}", alteration.name),
            owned,
            owned - count,
        ));
    }
    let recipe: serde_json::Map<String, Value> = merged
        .iter()
        .map(|(id, n)| (id.to_string(), json!(n)))
        .collect();
    let recipe = Value::Object(recipe).to_string();
    let (via, scope) = m.credential(account, "component/alter").await?;
    let client = m.client_for(account, via).await?;
    let preview: Value = client
        .post_form(
            "component/alteration-preview",
            &[
                ("component_id", component.to_string().as_str()),
                ("alterations", recipe.as_str()),
            ],
        )
        .await?;
    Ok(Prepared {
        alterations: merged,
        template,
        stats,
        worn_by,
        name,
        owned: owned_by_alteration,
        item_changes,
        recipe,
        via,
        scope,
        preview,
    })
}

impl Manager {
    /// The components (free and worn) and alteration items of an account, for the forge.
    pub async fn forge_catalog(&self, account: &str) -> Result<ForgeCatalog> {
        let game = self.game_data().await?;
        let reader = self.reader(account).await?;
        let farmer = reader.farmer().await?;
        let mut components: Vec<ComponentLine> = farmer
            .components
            .iter()
            .map(|c| ComponentLine {
                inventory_id: c.id,
                template: c.template,
                name: Manager::item_name(&game, c.template),
                stats: c.other.get("stats").filter(|s| !s.is_null()).cloned(),
                worn_by: None,
            })
            .collect();
        for leek in farmer.leeks.values() {
            let pl = reader.leek_private(leek.id, CachePolicy::Bypass).await?;
            components.extend(pl.components.iter().flatten().map(|c| ComponentLine {
                inventory_id: c.id,
                template: c.template,
                name: Manager::item_name(&game, c.template),
                stats: c.other.get("stats").filter(|s| !s.is_null()).cloned(),
                worn_by: Some(pl.name.clone()),
            }));
        }
        let alterations = game
            .alterations
            .iter()
            .map(|a| {
                let item = i32::from(a.item.raw());
                AlterationLine {
                    id: a.id.raw(),
                    item,
                    name: a.name.clone(),
                    stat: a.stat.api_name().to_owned(),
                    owned: farmer
                        .alterations
                        .iter()
                        .filter(|o| o.template == item)
                        .map(|o| o.quantity)
                        .sum(),
                }
            })
            .collect();
        Ok(ForgeCatalog {
            account: account.to_owned(),
            components,
            alterations,
            max_alterations: MAX_ALTERATIONS,
            max_break_percent: self.config().forge.max_break_percent,
        })
    }

    /// The server's preview of an alteration (success and break odds, rolls) and whether it
    /// can be planned. A read: nothing is altered.
    pub async fn forge_preview(
        &self,
        account: &str,
        component: u64,
        alterations: &[(u16, u32)],
    ) -> Result<ForgePreview> {
        let cap = self.config().forge.max_break_percent;
        let p = prepare(self, account, component, alterations).await?;
        Ok(ForgePreview {
            account: account.to_owned(),
            component,
            template: p.template,
            name: p.name.clone(),
            worn_by: p.worn_by.clone(),
            alterations: p.alterations.iter().map(|(&a, &n)| (a, n)).collect(),
            fits: p.preview.get("fits").and_then(Value::as_bool) != Some(false),
            success: probability(p.preview.get("probability")),
            breaks: probability(p.preview.get("break_probability")),
            rolls: p.rolls(),
            max_break_percent: cap,
            blocked: p.blocked(cap),
            raw: p.preview.clone(),
        })
    }
}

pub(crate) async fn alter_draft(
    m: &Manager,
    account: &str,
    component: u64,
    alterations: &[(u16, u32)],
) -> Result<Draft> {
    let p = prepare(m, account, component, alterations).await?;
    if let Some(why) = p.blocked(m.config().forge.max_break_percent) {
        return Err(Error::Refused(format!("{why} (preview: {})", p.preview)));
    }
    let success = percent(p.preview.get("probability"));
    let breaks = percent(p.preview.get("break_probability"));
    let subject = p.subject(component);
    let mut changes = vec![
        Change::new(format!("{subject} · success"), "-", &success),
        Change::new(format!("{subject} · breaks"), "-", &breaks),
    ];
    changes.extend(p.item_changes.iter().cloned());
    for roll in p.rolls() {
        changes.push(Change::new(
            format!("{subject} · {} if it succeeds", roll.stat),
            roll.current,
            format!("+{}", roll.points),
        ));
    }
    let mut warnings = Vec::new();
    if p.preview.get("probability").and_then(Value::as_f64) == Some(0.0) {
        warnings.push("0 % success: the items would be spent for nothing".into());
    }
    if probability(p.preview.get("break_probability")).is_some_and(|b| b >= 0.5) {
        warnings.push(format!("the component breaks with probability {breaks}"));
    }
    Ok(Draft {
        inputs: json!({
            "component": {"id": component, "template": p.template, "stats": p.stats},
            "owned": p.owned,
            "preview": p.preview,
        }),
        calls: vec![Call::new(
            account,
            p.via,
            p.scope,
            HttpMethod::Post,
            "component/alter",
            &[
                ("component_id", component.to_string()),
                ("alterations", p.recipe.clone()),
            ],
            format!("alter {subject} ({success} success, {breaks} break)"),
        )],
        changes,
        warnings,
        cost: Default::default(),
    })
}
