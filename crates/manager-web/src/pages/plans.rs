//! Plans: pending plans in full (calls, diff, risks; confirm or discard), every plan, and the
//! local history.

use leptos::prelude::*;
use manager_protocol::{LogEntry, Plan};

use crate::api::Api;
use crate::components::{Badge, PlanCard, now, show};
use crate::format;

fn history_view(log: Vec<LogEntry>) -> impl IntoView {
    if log.is_empty() {
        return view! { <p class="muted">"Nothing yet."</p> }.into_any();
    }
    view! {
        <table>
            <thead>
                <tr>
                    <th scope="col">"When (UTC)"</th>
                    <th scope="col">"Event"</th>
                    <th scope="col">"Action"</th>
                    <th scope="col">"Plan"</th>
                    <th scope="col">"Accounts"</th>
                    <th scope="col" class="num">"Spent"</th>
                </tr>
            </thead>
            <tbody>
                {log
                    .into_iter()
                    .map(|e| {
                        let spent = match (e.habs, e.crystals) {
                            (0, 0) => String::new(),
                            (h, 0) => format!("{} habs", format::thousands(h)),
                            (0, c) => format!("{} crystals", format::thousands(c)),
                            (h, c) => {
                                format!(
                                    "{} habs, {} crystals",
                                    format::thousands(h),
                                    format::thousands(c),
                                )
                            }
                        };
                        view! {
                            <tr>
                                <td>{format::datetime(e.at)}</td>
                                <td>
                                    <Badge class=format!("event-{}", e.event) text=e.event.clone() />
                                </td>
                                <td>{e.action}</td>
                                <td>
                                    <code>{e.plan_id.unwrap_or_default()}</code>
                                </td>
                                <td>{e.accounts.join(", ")}</td>
                                <td class="num">{spent}</td>
                            </tr>
                        }
                    })
                    .collect_view()}
            </tbody>
        </table>
    }
    .into_any()
}

fn all_view(plans: Vec<Plan>, open: RwSignal<Option<String>>) -> impl IntoView {
    if plans.is_empty() {
        return view! { <p class="muted">"No plan stored."</p> }.into_any();
    }
    let now = now();
    view! {
        <table>
            <thead>
                <tr>
                    <th scope="col">"Plan"</th>
                    <th scope="col">"State"</th>
                    <th scope="col">"What"</th>
                    <th scope="col">"Accounts"</th>
                    <th scope="col">"Created"</th>
                </tr>
            </thead>
            <tbody>
                {plans
                    .into_iter()
                    .map(|p| {
                        let id = p.id.clone();
                        let shown = id.clone();
                        let title = if p.title.is_empty() { p.action.clone() } else { p.title.clone() };
                        view! {
                            <tr>
                                <td>
                                    <button
                                        class="link"
                                        aria-expanded=move || {
                                            (open.get().as_deref() == Some(shown.as_str())).to_string()
                                        }
                                        on:click=move |_| {
                                            let id = id.clone();
                                            open.update(|o| {
                                                *o = if o.as_deref() == Some(id.as_str()) { None } else { Some(id) };
                                            });
                                        }
                                    >
                                        <code>{p.id.clone()}</code>
                                    </button>
                                </td>
                                <td>
                                    <Badge class=format!("state-{}", p.state.as_str()) text=p.state.to_string() />
                                </td>
                                <td>{title}</td>
                                <td>{p.accounts.join(", ")}</td>
                                <td>{format::relative(p.created_at, now)}</td>
                            </tr>
                        }
                    })
                    .collect_view()}
            </tbody>
        </table>
    }
    .into_any()
}

/// Pending plans, every plan, the history.
#[component]
pub fn PlansPage() -> impl IntoView {
    let pending = LocalResource::new(move || Api.plans(false));
    let all = LocalResource::new(move || Api.plans(true));
    let history = LocalResource::new(move || Api.history(100));
    let open = RwSignal::new(None::<String>);
    let refresh = move || {
        pending.refetch();
        all.refetch();
        history.refetch();
    };
    let on_change = Callback::new(move |()| refresh());
    view! {
        <div class="page-head">
            <h1>"Plans"</h1>
            <button on:click=move |_| refresh()>"Refresh"</button>
        </div>
        <section aria-label="Pending plans">
            <h2>"Pending"</h2>
            {show(
                pending,
                move |plans| {
                    if plans.is_empty() {
                        return view! {
                            <p class="muted">
                                "No pending plan. Pages that change an account create one; it waits here for 15 minutes."
                            </p>
                        }
                            .into_any();
                    }
                    plans
                        .into_iter()
                        .map(|plan| view! { <PlanCard plan on_change /> })
                        .collect_view()
                        .into_any()
                },
            )}
        </section>
        <section class="card" aria-label="Every plan">
            <h2>"Every plan"</h2>
            {show(all, move |plans| all_view(plans, open))}
            {move || {
                open.get()
                    .map(|id| {
                        let plan = LocalResource::new(move || {
                            let id = id.clone();
                            async move { Api.plan(&id).await }
                        });
                        view! {
                            <div class="detail">
                                {show(plan, move |plan| view! { <PlanCard plan on_change /> })}
                            </div>
                        }
                    })
            }}
        </section>
        <section class="card" aria-label="History">
            <h2>"History"</h2>
            {show(history, history_view)}
        </section>
    }
}
