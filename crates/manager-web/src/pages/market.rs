//! Inventory and market: every inventory list (potions and alteration items included),
//! market prices, and purchases as plans.

use std::collections::BTreeMap;

use leptos::prelude::*;
use manager_protocol::{Currency, InventoryReport, MarketLine, Request, Stack};

use crate::api::Api;
use crate::components::{AccountPicker, Ctx, show};
use crate::format;

fn inventory_view(inv: InventoryReport) -> impl IntoView {
    let mut lists: BTreeMap<String, Vec<Stack>> = BTreeMap::new();
    for s in inv.stacks.clone() {
        lists.entry(s.list.clone()).or_default().push(s);
    }
    let equipped = inv.equipped.clone();
    view! {
        <p class="farmer">
            {format!(
                "{} habs · {} crystals · restat potions {} (admin {}) · alteration items {}",
                format::thousands(inv.habs),
                format::thousands(inv.crystals),
                inv.restat_potions,
                inv.admin_restat_potions,
                inv.alteration_items,
            )}
        </p>
        {lists
            .into_iter()
            .map(|(list, stacks)| {
                let count: u32 = stacks.iter().map(|s| s.quantity).sum();
                let equipped = equipped.clone();
                view! {
                    <details class="list">
                        <summary>{format!("{} ({count})", format::words(&list))}</summary>
                        <table>
                            <tbody>
                                {stacks
                                    .into_iter()
                                    .map(|s| {
                                        let worn = equipped.get(&s.template).copied().unwrap_or(0);
                                        view! {
                                            <tr>
                                                <td class="num">{s.quantity}</td>
                                                <td>
                                                    {s.name}
                                                    <span class="muted">{format!(" [{}]", s.template)}</span>
                                                </td>
                                                <td class="muted">
                                                    {(worn > 0).then(|| format!("+{worn} worn"))}
                                                    {s.stats.map(|v| v.to_string())}
                                                </td>
                                            </tr>
                                        }
                                    })
                                    .collect_view()}
                            </tbody>
                        </table>
                    </details>
                }
            })
            .collect_view()}
    }
}

#[component]
fn BuyRow(account: String, line: MarketLine) -> impl IntoView {
    let ctx = Ctx::get();
    let quantity = RwSignal::new(1u32);
    let habs = line.habs;
    let crystals = line.crystals;
    let currency = RwSignal::new(if habs.is_some() {
        Currency::Habs
    } else {
        Currency::Crystals
    });
    let item = line.id;
    let price = |p: Option<u64>| p.map(format::thousands).unwrap_or_else(|| "-".into());
    let buyable = habs.is_some() || crystals.is_some();
    view! {
        <tr>
            <td class="num">{line.id}</td>
            <th scope="row">{line.name.clone()}</th>
            <td class="num">{line.level}</td>
            <td class="num">{price(habs)}</td>
            <td class="num">{price(crystals)}</td>
            <td class="num">{line.owned}</td>
            <td class="buy">
                {buyable
                    .then(|| {
                        let account = account.clone();
                        view! {
                            <input
                                type="number"
                                min="1"
                                max="1000"
                                aria-label=format!("copies of {}", line.name)
                                prop:value=move || quantity.get().to_string()
                                on:input=move |ev| {
                                    quantity.set(event_target_value(&ev).parse().unwrap_or(1).max(1))
                                }
                            />
                            <select
                                aria-label="currency"
                                on:change=move |ev| {
                                    currency.set(if event_target_value(&ev) == "crystals" { Currency::Crystals } else { Currency::Habs })
                                }
                            >
                                {habs.map(|_| view! { <option value="habs">"habs"</option> })}
                                {crystals.map(|_| view! { <option value="crystals">"crystals"</option> })}
                            </select>
                            <button on:click=move |_| {
                                ctx.propose(Request::MarketBuy {
                                    account: account.clone(),
                                    item,
                                    quantity: quantity.get_untracked(),
                                    currency: currency.get_untracked(),
                                })
                            }>"Plan purchase"</button>
                        }
                    })}
            </td>
        </tr>
    }
}

fn market_view(account: String, lines: Vec<MarketLine>) -> impl IntoView {
    if lines.is_empty() {
        return view! { <p class="muted">"No item matches."</p> }.into_any();
    }
    view! {
        <table class="market">
            <thead>
                <tr>
                    <th scope="col" class="num">"Id"</th>
                    <th scope="col">"Item"</th>
                    <th scope="col" class="num">"Level"</th>
                    <th scope="col" class="num">"Habs"</th>
                    <th scope="col" class="num">"Crystals"</th>
                    <th scope="col" class="num">"Owned"</th>
                    <th scope="col">"Buy"</th>
                </tr>
            </thead>
            <tbody>
                {lines
                    .into_iter()
                    .map(|line| view! { <BuyRow account=account.clone() line /> })
                    .collect_view()}
            </tbody>
        </table>
    }
    .into_any()
}

/// Inventory and market of the selected account.
#[component]
pub fn MarketPage() -> impl IntoView {
    let ctx = Ctx::get();
    let equipped = RwSignal::new(false);
    let search = RwSignal::new(String::new());
    let query = RwSignal::new(String::new());
    let inventory = LocalResource::new(move || {
        let (account, equipped) = (ctx.account.get(), equipped.get());
        async move { Api.inventory(&account, equipped).await }
    });
    let market = LocalResource::new(move || {
        let (account, query) = (ctx.account.get(), query.get());
        async move { Api.market(&account, &query).await }
    });
    view! {
        <div class="page-head">
            <h1>"Inventory & market"</h1>
            <AccountPicker />
        </div>
        <section class="card">
            <div class="card-head">
                <h2>"Inventory"</h2>
                <label class="check">
                    <input
                        type="checkbox"
                        prop:checked=move || equipped.get()
                        on:change=move |ev| equipped.set(event_target_checked(&ev))
                    />
                    " count worn copies (one request per leek)"
                </label>
            </div>
            {show(inventory, inventory_view)}
        </section>
        <section class="card">
            <div class="card-head">
                <h2>"Market"</h2>
                <form
                    class="search"
                    role="search"
                    on:submit=move |ev| {
                        ev.prevent_default();
                        query.set(search.get_untracked());
                    }
                >
                    <input
                        type="search"
                        placeholder="item name"
                        aria-label="search the market"
                        prop:value=move || search.get()
                        on:input=move |ev| search.set(event_target_value(&ev))
                    />
                    <button type="submit">"Search"</button>
                </form>
            </div>
            {move || {
                let account = ctx.account.get();
                show(market, move |lines| market_view(account.clone(), lines))
            }}
        </section>
    }
}
