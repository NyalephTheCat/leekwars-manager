//! The forge: altering a component with alteration items. The plan always carries the
//! server's preview (success and break odds); the alteration is never sent without it.

use std::collections::BTreeMap;

use leekwars_api::CachePolicy;
use leekwars_data::AlterationId;
use serde_json::{Value, json};

use crate::error::{Error, Result};
use crate::manager::Manager;
use crate::plan::{Call, Change, Draft, HttpMethod};

/// Alterations one attempt may use (`too_many_alterations` above).
pub const MAX_ALTERATIONS: u32 = 8;

fn percent(v: Option<&Value>) -> String {
    match v.and_then(Value::as_f64) {
        // The site gives probabilities in [0, 1].
        Some(p) if p <= 1.0 => format!("{:.1} %", p * 100.0),
        Some(p) => format!("{p:.1} %"),
        None => "?".to_owned(),
    }
}

pub(crate) async fn alter_draft(
    m: &Manager,
    account: &str,
    component: u64,
    alterations: &[(u16, u32)],
) -> Result<Draft> {
    let mut merged: BTreeMap<u16, u32> = BTreeMap::new();
    for &(id, n) in alterations {
        *merged.entry(id).or_insert(0) += n;
    }
    let alterations = &merged;
    let total: u32 = alterations.values().sum();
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
    let mut changes = Vec::new();
    let mut owned_by_alteration = BTreeMap::new();
    for (&id, &count) in alterations {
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
        changes.push(Change::new(
            format!("{account} · {}", alteration.name),
            owned,
            owned - count,
        ));
    }
    let recipe: serde_json::Map<String, Value> = alterations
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
    if preview.get("fits").and_then(Value::as_bool) == Some(false) {
        return Err(Error::Refused(format!(
            "the alterations do not fit on {name} (preview: {preview})"
        )));
    }
    let success = percent(preview.get("probability"));
    let breaks = percent(preview.get("break_probability"));
    let subject = match &worn_by {
        Some(leek) => format!("{name} #{component} (worn by {leek})"),
        None => format!("{name} #{component}"),
    };
    changes.insert(
        0,
        Change::new(format!("{subject} · success"), "-", &success),
    );
    changes.insert(1, Change::new(format!("{subject} · breaks"), "-", &breaks));
    if let Some(rolls) = preview.get("rolls").and_then(Value::as_object) {
        for (stat, roll) in rolls {
            let points = roll.get("points").unwrap_or(roll);
            changes.push(Change::new(
                format!("{subject} · {stat} if it succeeds"),
                stats
                    .as_ref()
                    .and_then(|s| s.get(stat))
                    .map_or_else(|| "0".to_owned(), ToString::to_string),
                format!("+{points}"),
            ));
        }
    }
    let mut warnings = Vec::new();
    if preview.get("probability").and_then(Value::as_f64) == Some(0.0) {
        warnings.push("0 % success: the items would be spent for nothing".into());
    }
    if preview
        .get("break_probability")
        .and_then(Value::as_f64)
        .is_some_and(|p| p >= 0.5)
    {
        warnings.push(format!("the component breaks with probability {breaks}"));
    }
    Ok(Draft {
        inputs: json!({
            "component": {"id": component, "template": template, "stats": stats},
            "owned": owned_by_alteration,
            "preview": preview,
        }),
        calls: vec![Call::new(
            account,
            via,
            scope,
            HttpMethod::Post,
            "component/alter",
            &[
                ("component_id", component.to_string()),
                ("alterations", recipe),
            ],
            format!("alter {subject} ({success} success, {breaks} break)"),
        )],
        changes,
        warnings,
        cost: Default::default(),
    })
}
