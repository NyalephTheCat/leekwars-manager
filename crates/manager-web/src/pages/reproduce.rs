//! Fight reproduction on leekwars.com: the "Reproduce" button of a fight (a plan, through the
//! plan overlay), its options, and the official fights the confirmed reproductions ran.

use leptos::prelude::*;
use leptos::task::spawn_local;
use manager_protocol::{
    ApiError, FightComparison, FightSource, Plan, PlanState, ReproductionResult, Request, routes,
};

use crate::api::Api;
use crate::components::{Ctx, ErrorBox, Loading, show};
use crate::format;

/// The reproduction options the page's buttons use.
#[derive(Clone, Copy, Debug)]
pub struct ReproduceSettings {
    /// AI file for the leeks whose AI is unknown or not on the account (empty: none).
    pub fallback_ai: RwSignal<String>,
    /// An explicit test map instead of the seed's.
    pub explicit_map: RwSignal<bool>,
}

impl ReproduceSettings {
    /// Empty options.
    pub fn new() -> Self {
        ReproduceSettings {
            fallback_ai: RwSignal::new(String::new()),
            explicit_map: RwSignal::new(false),
        }
    }

    fn request(self, account: String, fight: u64) -> Request {
        let fallback = self.fallback_ai.get_untracked();
        Request::FightReproduce {
            account,
            source: FightSource::Fight(fight),
            ai: None,
            fallback_ai: (!fallback.trim().is_empty()).then(|| fallback.trim().to_owned()),
            explicit_map: self.explicit_map.get_untracked(),
        }
    }
}

impl Default for ReproduceSettings {
    fn default() -> Self {
        Self::new()
    }
}

/// The button proposing the reproduction plan of a fight.
pub fn reproduce_button(settings: ReproduceSettings, account: String, fight: u64) -> impl IntoView {
    let ctx = Ctx::get();
    view! {
        <button
            title="Plan an official test fight with the same leeks, builds, seed and map"
            on:click=move |_| ctx.propose(settings.request(account.clone(), fight))
        >
            "Reproduce"
        </button>
    }
}

fn comparison_view(c: FightComparison) -> impl IntoView {
    let divergence = c.divergence.clone().map(|d| {
        let show = |v: &Option<serde_json::Value>| {
            v.as_ref()
                .map_or_else(|| "(end of log)".to_owned(), |v| v.to_string())
        };
        format!(
            "First difference: action {} (turn {}): {} vs {}",
            d.index,
            d.turn,
            show(&d.a),
            show(&d.b)
        )
    });
    view! {
        <p>
            <strong>{c.verdict.clone()}</strong>
        </p>
        <ul>
            {c
                .map_differences
                .iter()
                .chain(&c.leek_differences)
                .map(|d| view! { <li>{d.clone()}</li> })
                .collect_view()}
            {divergence.map(|d| view! { <li>{d}</li> })}
        </ul>
    }
}

fn result_view(r: ReproductionResult) -> impl IntoView {
    view! {
        <div role="status">
            <p>
                "Official fight: "
                <a href=r.url.clone() target="_blank" rel="noopener noreferrer">
                    {r.url.clone()}
                </a>
            </p>
            {match r.comparison {
                Some(c) => comparison_view(c).into_any(),
                None => {
                    view! { <p class="muted">"The site has not finished it yet: look again."</p> }
                        .into_any()
                }
            }}
        </div>
    }
}

fn source_label(p: &Plan) -> String {
    match &p.request {
        Request::FightReproduce {
            source: FightSource::Fight(id),
            ..
        } => format!("fight #{id}"),
        _ => "a record".to_owned(),
    }
}

fn reproduction_row(p: Plan) -> impl IntoView {
    let result = RwSignal::new(None::<Result<ReproductionResult, ApiError>>);
    let busy = RwSignal::new(false);
    let id = p.id.clone();
    let look = move |_| {
        busy.set(true);
        let id = id.clone();
        spawn_local(async move {
            result.set(Some(Api.get(&routes::reproduction(&id, 30)).await));
            busy.set(false);
        });
    };
    view! {
        <li>
            {format!(
                "{} · {} · {} · ",
                format::datetime(p.created_at),
                source_label(&p),
                p.accounts.join(", "),
            )}
            <code>{p.id.clone()}</code>
            " "
            <button disabled=move || busy.get() on:click=look>
                "Official fight and comparison"
            </button>
            {move || match result.get() {
                None if busy.get() => view! { <Loading /> }.into_any(),
                None => view! { <span></span> }.into_any(),
                Some(Ok(r)) => result_view(r).into_any(),
                Some(Err(error)) => view! { <ErrorBox error /> }.into_any(),
            }}
        </li>
    }
}

fn reproductions_view(plans: Vec<Plan>) -> impl IntoView {
    let done: Vec<Plan> = plans
        .into_iter()
        .filter(|p| p.action == "fight.reproduce" && p.state == PlanState::Executed)
        .collect();
    if done.is_empty() {
        return view! { <p class="muted">"No reproduction has run yet."</p> }.into_any();
    }
    view! { <ul>{done.into_iter().map(reproduction_row).collect_view()}</ul> }.into_any()
}

/// The reproduction options and the reproductions that ran.
#[component]
pub fn ReproductionCard(
    /// The options the page's buttons use.
    settings: ReproduceSettings,
) -> impl IntoView {
    let plans = LocalResource::new(|| async { Api.plans(true).await });
    view! {
        <section class="card">
            <h2>"Reproduce on leekwars.com"</h2>
            <p class="muted">
                "A fight's \"Reproduce\" button plans an official test fight on the selected account: a test leek per leek (characteristics, weapons and chips of the fight), a test scenario with the fight's type and seed, and the run. It is an account write (test leeks and a scenario are created): review the plan, then confirm it. The test endpoints need a logged-in session."
            </p>
            <label class="field">
                "AI for leeks whose AI is unknown (opponents) "
                <input
                    type="text"
                    placeholder="verdant/verdant.ls"
                    prop:value=move || settings.fallback_ai.get()
                    on:input=move |ev| settings.fallback_ai.set(event_target_value(&ev))
                />
            </label>
            <label class="field">
                <input
                    type="checkbox"
                    prop:checked=move || settings.explicit_map.get()
                    on:change=move |ev| settings.explicit_map.set(event_target_checked(&ev))
                />
                " Explicit test map (exact cells; later random events differ)"
            </label>
            <h3>"Reproductions that ran"</h3>
            {show(plans, reproductions_view)}
        </section>
    }
}
