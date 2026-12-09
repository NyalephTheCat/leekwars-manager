//! Fights: the selected account's recent fights, and the harvest of every account's finished
//! fights into the local corpus.

use leptos::prelude::*;
use leptos::task::spawn_local;
use manager_protocol::{ApiError, FightLine, HarvestReport, HarvestRequest};

use crate::api::Api;
use crate::components::{AccountPicker, Ctx, ErrorBox, Loading, show};
use crate::format;
use crate::pages::reproduce::{ReproduceSettings, ReproductionCard, reproduce_button};

fn fights_view(
    list: Vec<FightLine>,
    settings: ReproduceSettings,
    account: String,
) -> impl IntoView {
    if list.is_empty() {
        return view! { <p class="muted">"No recent fight."</p> }.into_any();
    }
    view! {
        <table>
            <thead>
                <tr>
                    <th scope="col">"When (UTC)"</th>
                    <th scope="col">"Type"</th>
                    <th scope="col">"Context"</th>
                    <th scope="col">"Result"</th>
                    <th scope="col">"Sides"</th>
                    <th scope="col">"Fight"</th>
                    <th scope="col">"Share"</th>
                </tr>
            </thead>
            <tbody>
                {list
                    .into_iter()
                    .map(|f| {
                        let result = if f.finished {
                            f.result.clone().unwrap_or_else(|| "-".into())
                        } else {
                            "in progress".into()
                        };
                        view! {
                            <tr>
                                <td>{format::datetime(f.date)}</td>
                                <td>{format::words(&f.kind_name)}</td>
                                <td>{format::words(&f.context_name)}</td>
                                <td class=format!("result {result}")>{result.clone()}</td>
                                <td>
                                    {format!(
                                        "{} vs {}",
                                        f.team1.join(", "),
                                        f.team2.join(", "),
                                    )}
                                </td>
                                <td>
                                    <a
                                        href=format!("https://leekwars.com/fight/{}", f.id)
                                        target="_blank"
                                        rel="noopener noreferrer"
                                    >
                                        {format!("#{}", f.id)}
                                    </a>
                                </td>
                                <td>
                                    {f
                                        .finished
                                        .then(|| reproduce_button(settings, account.clone(), f.id))}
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

fn harvest_view(r: HarvestReport) -> impl IntoView {
    view! {
        <div role="status">
            <p>
                {format!(
                    "{}: {} missing ({} queued by earlier runs), {} added, {} left for later, {} failed",
                    r.dir,
                    r.missing,
                    r.queued,
                    r.added,
                    r.left,
                    r.failed.len(),
                )}
            </p>
            <ul>
                {r
                    .accounts
                    .into_iter()
                    .map(|a| {
                        view! {
                            <li>{format!("{}: {} finished fights, {} new", a.account, a.seen, a.new)}</li>
                        }
                    })
                    .collect_view()}
            </ul>
        </div>
    }
}

/// Recent fights and the harvest.
#[component]
pub fn FightsPage() -> impl IntoView {
    let ctx = Ctx::get();
    let settings = ReproduceSettings::new();
    let limit = RwSignal::new(30usize);
    let fights = LocalResource::new(move || {
        let (account, limit) = (ctx.account.get(), limit.get());
        async move { Api.fights(&account, limit).await }
    });
    let corpus = ctx
        .status
        .with_untracked(|s| s.as_ref().is_some_and(|s| s.fights_dir));
    let report = RwSignal::new(None::<Result<HarvestReport, ApiError>>);
    let busy = RwSignal::new(false);
    let harvest = move |_| {
        busy.set(true);
        spawn_local(async move {
            let request = HarvestRequest {
                accounts: Vec::new(),
                limit: 500,
            };
            report.set(Some(Api.harvest(&request).await));
            busy.set(false);
        });
    };
    view! {
        <div class="page-head">
            <h1>"Fights"</h1>
            <AccountPicker />
        </div>
        <section class="card">
            <div class="card-head">
                <h2>"Recent fights"</h2>
                <label class="field">
                    "Show "
                    <select on:change=move |ev| limit.set(event_target_value(&ev).parse().unwrap_or(30))>
                        <option value="30">"30"</option>
                        <option value="100">"100"</option>
                    </select>
                </label>
            </div>
            {show(
                fights,
                move |list| fights_view(list, settings, ctx.account.get_untracked()),
            )}
        </section>
        <ReproductionCard settings />
        <section class="card">
            <h2>"Harvest"</h2>
            <p class="muted">
                "Adds every account's finished fights missing from the fight corpus (reads only on the site; in read-only mode it only counts)."
            </p>
            <button disabled=move || busy.get() || !corpus on:click=harvest>
                "Harvest every account"
            </button>
            {(!corpus)
                .then(|| {
                    view! {
                        <p class="notice">
                            "No corpus configured: set " <code>"[workspace] fights_dir"</code> "."
                        </p>
                    }
                })}
            {move || match report.get() {
                None if busy.get() => view! { <Loading /> }.into_any(),
                None => view! { <span></span> }.into_any(),
                Some(Ok(r)) => harvest_view(r).into_any(),
                Some(Err(error)) => view! { <ErrorBox error /> }.into_any(),
            }}
        </section>
    }
}
