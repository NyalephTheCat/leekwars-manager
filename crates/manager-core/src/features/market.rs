//! Market purchases: habs (an `account` key) or crystals (session only).

use leekwars_api::CachePolicy;
use serde_json::json;

use crate::error::{Error, Result};
use crate::manager::Manager;
use crate::plan::{Call, Change, Cost, Currency, Draft, HttpMethod};

pub(crate) async fn buy_draft(
    m: &Manager,
    account: &str,
    item: i32,
    quantity: u32,
    currency: Currency,
) -> Result<Draft> {
    if quantity == 0 {
        return Err(Error::Refused("quantity 0".into()));
    }
    let client = m.reader(account).await?;
    let farmer = client.farmer().await?;
    let listing = client
        .market_items(CachePolicy::Bypass)
        .await?
        .into_iter()
        .find(|i| i.id == item)
        .ok_or_else(|| Error::Refused(format!("item {item} is not on the market")))?;
    let (price, balance, endpoint, unit) = match currency {
        Currency::Habs if listing.buyable => (
            listing.price.unwrap_or(0),
            farmer.habs,
            "market/buy-habs-quantity",
            "habs",
        ),
        Currency::Crystals if listing.buyable_crystals => (
            listing.crystals.unwrap_or(0),
            farmer.crystals,
            "market/buy-crystals-quantity",
            "crystals",
        ),
        _ => {
            return Err(Error::Refused(format!(
                "{} is not sold for {currency:?}",
                listing.name
            )));
        }
    };
    let total = price.saturating_mul(u64::from(quantity));
    if total > balance {
        return Err(Error::Refused(format!(
            "{quantity} × {} costs {total} {unit}; the account has {balance}",
            listing.name
        )));
    }
    let owned: u32 = farmer
        .inventory()
        .filter(|(_, i)| i.template == item)
        .map(|(_, i)| i.quantity)
        .sum();
    let (via, scope) = m.credential(account, endpoint).await?;
    let cost = match currency {
        Currency::Habs => Cost {
            habs: total,
            ..Cost::default()
        },
        Currency::Crystals => Cost {
            crystals: total,
            ..Cost::default()
        },
    };
    Ok(Draft {
        inputs: json!({"balance": balance, "price": price, "owned": owned}),
        calls: vec![Call::new(
            account,
            via,
            scope,
            HttpMethod::Post,
            endpoint,
            &[
                ("item_id", item.to_string()),
                ("quantity", quantity.to_string()),
            ],
            format!("buy {quantity} × {} for {total} {unit}", listing.name),
        )],
        changes: vec![
            Change::new(format!("{account} · {unit}"), balance, balance - total),
            Change::new(
                format!("{account} · {}", listing.name),
                owned,
                owned + quantity,
            ),
        ],
        warnings: Vec::new(),
        cost,
    })
}
