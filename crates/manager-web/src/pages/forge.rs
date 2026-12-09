//! Forge: pick a component and a recipe, read the server's odds, plan the alteration (refused
//! above the configured break cap).

use std::collections::BTreeMap;

use leptos::prelude::*;
use leptos::task::spawn_local;
use manager_protocol::{ApiError, ForgeCatalog, ForgePreview, ForgePreviewRequest, Request};

use crate::api::Api;
use crate::components::{AccountPicker, Ctx, ErrorBox, Loading, show};
use crate::format;

fn preview_view(p: ForgePreview) -> impl IntoView {
    let odds = |label: &'static str, v: Option<f64>, danger: bool| {
        v.map(|v| {
            view! {
                <p class="odds" class:attention=danger>
                    <strong>{label}</strong>
                    " "
                    {format::percent(v)}
                    " "
                    <meter min="0" max="1" value=v.to_string()></meter>
                </p>
            }
        })
    };
    let cap = f64::from(p.max_break_percent) / 100.0;
    let danger = p.breaks.is_some_and(|b| b > cap);
    view! {
        <div class="preview" role="status">
            <h3>
                {p.name.clone()}
                <span class="muted">
                    {format!(" #{}", p.component)}
                    {p.worn_by.clone().map(|l| format!(" (worn by {l})"))}
                </span>
            </h3>
            {(!p.fits).then(|| view! { <p class="error">"The alterations do not fit."</p> })}
            {odds("Success", p.success, false)}
            {odds("Breaks", p.breaks, danger)}
            <p class="muted">{format!("Break cap: {} %", p.max_break_percent)}</p>
            {(!p.rolls.is_empty())
                .then(|| {
                    view! {
                        <table>
                            <thead>
                                <tr>
                                    <th scope="col">"If it succeeds"</th>
                                    <th scope="col" class="num">"Now"</th>
                                    <th scope="col" class="num">"Gain"</th>
                                </tr>
                            </thead>
                            <tbody>
                                {p
                                    .rolls
                                    .clone()
                                    .into_iter()
                                    .map(|r| {
                                        view! {
                                            <tr>
                                                <th scope="row">{r.stat}</th>
                                                <td class="num">{r.current}</td>
                                                <td class="num">{format!("+{}", r.points)}</td>
                                            </tr>
                                        }
                                    })
                                    .collect_view()}
                            </tbody>
                        </table>
                    }
                })}
            {p.blocked.clone().map(|why| view! { <p class="error" role="alert">{format!("Blocked: {why}")}</p> })}
        </div>
    }
}

#[component]
fn Workbench(catalog: ForgeCatalog) -> impl IntoView {
    let ctx = Ctx::get();
    let account = catalog.account.clone();
    let component = RwSignal::new(catalog.components.first().map(|c| c.inventory_id));
    let counts = RwSignal::new(BTreeMap::<u16, u32>::new());
    let preview = RwSignal::new(None::<Result<ForgePreview, ApiError>>);
    let busy = RwSignal::new(false);
    let max = catalog.max_alterations;
    let total = move || counts.with(|c| c.values().sum::<u32>());
    let recipe = move || {
        counts.with(|c| {
            c.iter()
                .filter(|(_, n)| **n > 0)
                .map(|(&a, &n)| (a, n))
                .collect::<Vec<_>>()
        })
    };
    // A preview counts only for the component and recipe it was made for.
    let current = move || {
        preview.with(|p| match p {
            Some(Ok(p)) => Some(component.get() == Some(p.component) && recipe() == p.alterations),
            _ => None,
        })
    };
    let can_plan = move || {
        current() == Some(true)
            && preview.with(|p| matches!(p, Some(Ok(p)) if p.blocked.is_none() && p.fits))
    };
    let preview_account = account.clone();
    let ask_preview = move |_| {
        let Some(component) = component.get_untracked() else {
            return;
        };
        let request = ForgePreviewRequest {
            component,
            alterations: recipe(),
        };
        let account = preview_account.clone();
        busy.set(true);
        spawn_local(async move {
            preview.set(Some(Api.forge_preview(&account, &request).await));
            busy.set(false);
        });
    };
    let owned: Vec<_> = catalog
        .alterations
        .iter()
        .filter(|a| a.owned > 0)
        .cloned()
        .collect();
    view! {
        <section class="card">
            <h2>"Component"</h2>
            {if catalog.components.is_empty() {
                view! { <p class="muted">"No component on this account."</p> }.into_any()
            } else {
                view! {
                    <select
                        aria-label="component"
                        on:change=move |ev| component.set(event_target_value(&ev).parse().ok())
                    >
                        {catalog
                            .components
                            .iter()
                            .map(|c| {
                                let label = format!(
                                    "{} #{}{}{}",
                                    c.name,
                                    c.inventory_id,
                                    c.worn_by.as_ref().map(|l| format!(" (worn by {l})")).unwrap_or_default(),
                                    c.stats.as_ref().map(|s| format!(" {s}")).unwrap_or_default(),
                                );
                                view! { <option value=c.inventory_id.to_string()>{label}</option> }
                            })
                            .collect_view()}
                    </select>
                }
                    .into_any()
            }}
        </section>
        <section class="card">
            <h2>{move || format!("Recipe ({} / {max})", total())}</h2>
            {if owned.is_empty() {
                view! { <p class="muted">"No alteration item on this account."</p> }.into_any()
            } else {
                view! {
                    <table>
                        <thead>
                            <tr>
                                <th scope="col">"Alteration"</th>
                                <th scope="col">"Characteristic"</th>
                                <th scope="col" class="num">"Owned"</th>
                                <th scope="col" class="num">"Use"</th>
                            </tr>
                        </thead>
                        <tbody>
                            {owned
                                .into_iter()
                                .map(|a| {
                                    let id = a.id;
                                    view! {
                                        <tr>
                                            <th scope="row">{format::words(&a.name)}</th>
                                            <td>{a.stat.clone()}</td>
                                            <td class="num">{a.owned}</td>
                                            <td class="num">
                                                <input
                                                    type="number"
                                                    min="0"
                                                    max=a.owned.min(max).to_string()
                                                    aria-label=format!("{} to use", a.name)
                                                    prop:value=move || {
                                                        counts.with(|c| c.get(&id).copied().unwrap_or(0)).to_string()
                                                    }
                                                    on:input=move |ev| {
                                                        let n = event_target_value(&ev).parse::<u32>().unwrap_or(0).min(a.owned);
                                                        counts.update(|c| {
                                                            c.insert(id, n);
                                                        });
                                                    }
                                                />
                                            </td>
                                        </tr>
                                    }
                                })
                                .collect_view()}
                        </tbody>
                    </table>
                }
                    .into_any()
            }}
            <div class="actions">
                <button
                    disabled=move || { busy.get() || total() == 0 || total() > max || component.get().is_none() }
                    on:click=ask_preview
                >
                    "Preview odds"
                </button>
                <button
                    class="primary"
                    disabled=move || !can_plan()
                    on:click=move |_| {
                        if let Some(component) = component.get_untracked() {
                            ctx.propose(Request::ForgeAlter {
                                account: account.clone(),
                                component,
                                alterations: recipe(),
                            });
                        }
                    }
                >
                    "Plan the alteration"
                </button>
                {move || (total() > max).then(|| view! { <span class="error">{format!("at most {max} per attempt")}</span> })}
                {move || {
                    (current() == Some(false))
                        .then(|| view! { <span class="muted">"The recipe changed: preview again."</span> })
                }}
            </div>
            {move || match preview.get() {
                None if busy.get() => view! { <Loading /> }.into_any(),
                None => view! { <span></span> }.into_any(),
                Some(Ok(p)) => preview_view(p).into_any(),
                Some(Err(error)) => view! { <ErrorBox error /> }.into_any(),
            }}
        </section>
    }
}

/// The forge of the selected account.
#[component]
pub fn ForgePage() -> impl IntoView {
    let ctx = Ctx::get();
    let catalog = LocalResource::new(move || {
        let account = ctx.account.get();
        async move { Api.forge(&account).await }
    });
    view! {
        <div class="page-head">
            <h1>"Forge"</h1>
            <AccountPicker />
        </div>
        <p class="muted">
            "The odds come from the server's preview. An alteration whose break probability is above the configured cap ("
            <code>"[forge] max_break_percent"</code>
            ") cannot be planned."
        </p>
        {show(catalog, |catalog| view! { <Workbench catalog /> })}
    }
}
