//! Leek detail: characteristics, totals, equipment, the worn loadout, the account's saved
//! loadouts; applying a build, a restat or an AI each make a plan.

use leptos::prelude::*;
use leptos_router::hooks::use_params_map;
use manager_protocol::{ItemLine, LeekDetail, Request, SavedLoadoutLine};

use crate::api::Api;
use crate::components::{Ctx, show};

fn items(list: Vec<ItemLine>) -> impl IntoView {
    if list.is_empty() {
        return view! { <p class="muted">"none"</p> }.into_any();
    }
    view! {
        <ul class="items">
            {list
                .into_iter()
                .map(|i| {
                    view! {
                        <li>
                            {i.name}
                            <span class="muted">{format!(" #{}", i.inventory_id)}</span>
                        </li>
                    }
                })
                .collect_view()}
        </ul>
    }
    .into_any()
}

fn detail_view(d: LeekDetail) -> impl IntoView {
    view! {
        <p class="farmer">
            {format!(
                "level {} · talent {} · unspent capital {} · AI ",
                d.level,
                d.talent,
                d.capital,
            )}
            <code>{d.ai_path.clone().unwrap_or_else(|| "-".into())}</code>
        </p>
        <div class="grid two">
            <section class="card">
                <h2>"Characteristics"</h2>
                <table>
                    <thead>
                        <tr>
                            <th scope="col">"Stat"</th>
                            <th scope="col" class="num">"Base + capital"</th>
                            <th scope="col" class="num">"With components"</th>
                        </tr>
                    </thead>
                    <tbody>
                        {d
                            .stats
                            .into_iter()
                            .map(|s| {
                                let bonus = s.total - s.base;
                                view! {
                                    <tr>
                                        <th scope="row">{s.stat}</th>
                                        <td class="num">{s.base}</td>
                                        <td class="num">
                                            {s.total}
                                            {(bonus != 0)
                                                .then(|| {
                                                    view! {
                                                        <span class="muted">{format!(" ({bonus:+})")}</span>
                                                    }
                                                })}
                                        </td>
                                    </tr>
                                }
                            })
                            .collect_view()}
                    </tbody>
                </table>
                {(!d.residual.is_empty())
                    .then(|| {
                        view! {
                            <p class="notice">
                                "Not explained by the inferred capital: "
                                {d
                                    .residual
                                    .iter()
                                    .map(|r| format!("{} {:+}", r.stat, r.total))
                                    .collect::<Vec<_>>()
                                    .join(", ")}
                            </p>
                        }
                    })}
            </section>
            <section class="card">
                <h2>"Equipment"</h2>
                <h3>"Weapons"</h3>
                {items(d.weapons)}
                <h3>"Chips"</h3>
                {items(d.chips)}
                <h3>"Components"</h3>
                {d.components.iter().all(Option::is_none).then(|| view! { <p class="muted">"none"</p> })}
                <ol class="items">
                    {d
                        .components
                        .into_iter()
                        .map(|c| match c {
                            Some(c) => {
                                let stats = c.stats.map(|s| format!(" {s}")).unwrap_or_default();
                                view! {
                                    <li>
                                        {c.name}
                                        <span class="muted">
                                            {format!(" #{}{stats}", c.inventory_id)}
                                        </span>
                                    </li>
                                }
                                    .into_any()
                            }
                            None => view! { <li class="muted">"empty"</li> }.into_any(),
                        })
                        .collect_view()}
                </ol>
            </section>
        </div>
        {d
            .loadout
            .map(|l| {
                view! {
                    <details class="card">
                        <summary>"Worn loadout (lab-loadout format, capital inferred)"</summary>
                        <pre>{l}</pre>
                    </details>
                }
            })}
    }
}

fn saved_view(account: String, leek: u64, list: Vec<SavedLoadoutLine>) -> impl IntoView {
    let ctx = Ctx::get();
    if list.is_empty() {
        return view! { <p class="muted">"No saved loadout on this account."</p> }.into_any();
    }
    view! {
        <table>
            <thead>
                <tr>
                    <th scope="col">"Loadout"</th>
                    <th scope="col">"Weapons"</th>
                    <th scope="col">"Chips"</th>
                    <th scope="col">"Capital"</th>
                    <th scope="col">
                        <span class="sr-only">"Apply"</span>
                    </th>
                </tr>
            </thead>
            <tbody>
                {list
                    .into_iter()
                    .map(|l| {
                        let capital = l
                            .capital
                            .iter()
                            .filter(|(_, v)| **v > 0)
                            .map(|(k, v)| format!("{k} {v}"))
                            .collect::<Vec<_>>()
                            .join(", ");
                        let request = Request::LoadoutApply {
                            account: account.clone(),
                            leek,
                            build: l.build.clone(),
                            build_name: l.name.clone(),
                            evidence: None,
                        };
                        view! {
                            <tr>
                                <th scope="row">{l.name.clone()}</th>
                                <td>{l.weapons.join(", ")}</td>
                                <td>{l.chips.join(", ")}</td>
                                <td>{capital}</td>
                                <td>
                                    <button on:click=move |_| ctx.propose(request.clone())>
                                        "Plan applying it"
                                    </button>
                                </td>
                            </tr>
                        }
                    })
                    .collect_view()}
            </tbody>
        </table>
    }
    .into_any()
}

/// A leek in detail, with its write actions (each makes a plan).
#[component]
pub fn LeekPage() -> impl IntoView {
    let ctx = Ctx::get();
    let params = use_params_map();
    let account = move || params.read().get("account").unwrap_or_default();
    let leek = move || params.read().get("leek").unwrap_or_default();
    let detail = LocalResource::new(move || {
        let (a, l) = (account(), leek());
        async move { Api.leek(&a, &l).await }
    });
    let saved = LocalResource::new(move || {
        let a = account();
        async move { Api.loadouts(&a).await }
    });
    let leek_id = move || leek().parse::<u64>().unwrap_or(0);
    let build = RwSignal::new(String::new());
    let build_name = RwSignal::new("build".to_owned());
    let ai_path = RwSignal::new(String::new());
    let builds = move || ctx.status.with(|s| s.as_ref().is_some_and(|s| s.builds));
    view! {
        <div class="page-head">
            <h1>
                {move || {
                    detail
                        .get()
                        .and_then(Result::ok)
                        .map_or_else(|| format!("Leek {}", leek()), |d| d.name)
                }}
                <span class="muted">{move || format!(" · {}", account())}</span>
            </h1>
            <button on:click=move |_| {
                detail.refetch();
                saved.refetch();
            }>"Refresh"</button>
        </div>
        {show(detail, detail_view)}
        {move || {
            view! { <crate::pages::daily::LeekDailyCard account=account() leek=leek_id() /> }
        }}
        <section class="card">
            <h2>"Saved loadouts"</h2>
            {move || {
                let (a, l) = (account(), leek_id());
                show(saved, move |list| saved_view(a.clone(), l, list))
            }}
        </section>
        <section class="card">
            <h2>"Apply a build"</h2>
            <p class="muted">
                "Paste an official loadout export (JSON) or a lab-loadout build (TOML or JSON). The server validates it against the game rules and the account's items, then shows the plan."
            </p>
            <Show
                when=builds
                fallback=|| {
                    view! {
                        <p class="notice">"This server was built without the lab feature: builds cannot be applied."</p>
                    }
                }
            >
                <label class="field">
                    "Name "
                    <input
                        type="text"
                        prop:value=move || build_name.get()
                        on:input=move |ev| build_name.set(event_target_value(&ev))
                    />
                </label>
                <label class="field block">
                    "Build"
                    <textarea
                        rows="8"
                        spellcheck="false"
                        prop:value=move || build.get()
                        on:input=move |ev| build.set(event_target_value(&ev))
                    ></textarea>
                </label>
                <button
                    class="primary"
                    disabled=move || build.with(|b| b.trim().is_empty())
                    on:click=move |_| {
                        ctx.propose(Request::LoadoutApply {
                            account: account(),
                            leek: leek_id(),
                            build: build.get_untracked(),
                            build_name: build_name.get_untracked(),
                            evidence: None,
                        })
                    }
                >
                    "Plan applying it"
                </button>
            </Show>
        </section>
        <div class="grid two">
            <section class="card">
                <h2>"AI"</h2>
                <label class="field">
                    "AI file "
                    <input
                        type="text"
                        placeholder="folder/main.ls"
                        prop:value=move || ai_path.get()
                        on:input=move |ev| ai_path.set(event_target_value(&ev))
                    />
                </label>
                <button
                    disabled=move || ai_path.with(|p| p.trim().is_empty())
                    on:click=move |_| {
                        ctx.propose(Request::AiAssign {
                            account: account(),
                            leek: leek_id(),
                            ai_path: ai_path.get_untracked().trim().to_owned(),
                        })
                    }
                >
                    "Plan assigning it"
                </button>
            </section>
            <section class="card">
                <h2>"Restat"</h2>
                <p class="muted">
                    "All capital back, with a restat potion (the admin potion first)."
                </p>
                <button on:click=move |_| {
                    ctx.propose(Request::Restat {
                        account: account(),
                        leek: leek_id(),
                    })
                }>"Plan a restat"</button>
            </section>
        </div>
    }
}
