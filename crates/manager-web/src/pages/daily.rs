//! Garden and registrations on the account cards and the leek page: fights left, the
//! garden's opponents, and plans for garden fights, tournament and battle royale
//! registrations (every write is a plan, shown in the overlay).

use leptos::prelude::*;
use leptos::task::spawn_local;
use manager_protocol::{
    ApiError, DailyStatus, Entrant, FightTarget, LootLine, Opponent, OpponentPolicy, Optimization,
    OptimizeRequest, Pacing, Request, RoutineInfo, RoutineReport, RunOptions, routes,
};

use crate::api::Api;
use crate::components::{Badge, Ctx, ErrorBox, Loading};

impl Api {
    /// An account's day: fights left and registrations.
    pub async fn daily(self, account: &str) -> Result<DailyStatus, ApiError> {
        self.get(&routes::daily(account)).await
    }

    /// The opponents the garden offers now.
    pub async fn opponents(
        self,
        account: &str,
        target: &FightTarget,
    ) -> Result<Vec<Opponent>, ApiError> {
        self.get(&routes::opponents(account, target)).await
    }

    /// Re-optimises a leek (fights on the server: minutes) and plans what it finds.
    pub async fn optimize(
        self,
        account: &str,
        leek: u64,
        request: &OptimizeRequest,
    ) -> Result<Optimization, ApiError> {
        self.post(&routes::optimize(account, leek), request).await
    }

    /// The routines of the config.
    pub async fn routines(self) -> Result<Vec<RoutineInfo>, ApiError> {
        self.get(routes::ROUTINES).await
    }

    /// Runs (or previews) a routine.
    pub async fn run_routine(
        self,
        name: &str,
        options: &RunOptions,
    ) -> Result<RoutineReport, ApiError> {
        self.post(&routes::routine_run(name), options).await
    }

    /// Past runs.
    pub async fn routine_runs(
        self,
        routine: Option<&str>,
        limit: u32,
    ) -> Result<Vec<RoutineReport>, ApiError> {
        self.get(&routes::routine_runs(routine, limit)).await
    }
}

/// `yes`, `no` or `?`.
pub fn yes_no(v: Option<bool>) -> &'static str {
    match v {
        Some(true) => "yes",
        Some(false) => "no",
        None => "?",
    }
}

/// The opponent policy picker.
#[component]
pub fn PolicyPicker(
    /// The chosen policy.
    policy: RwSignal<OpponentPolicy>,
) -> impl IntoView {
    view! {
        <label class="field">
            "Opponents "
            <select on:change=move |ev| {
                let v = event_target_value(&ev);
                if let Some(p) = OpponentPolicy::ALL.into_iter().find(|p| p.as_str() == v) {
                    policy.set(p);
                }
            }>
                {OpponentPolicy::ALL
                    .into_iter()
                    .map(|p| {
                        view! {
                            <option value=p.as_str() selected=move || policy.get() == p>
                                {p.as_str()}
                            </option>
                        }
                    })
                    .collect_view()}
            </select>
        </label>
    }
}

/// The pacing picker: wait for each fight's result before the next, or not.
#[component]
pub fn PacingPicker(
    /// The chosen pacing.
    pacing: RwSignal<Pacing>,
) -> impl IntoView {
    view! {
        <label class="field" title="wait: each fight is generated (result, level-ups) before the next starts">
            "Pacing "
            <select on:change=move |ev| {
                let v = event_target_value(&ev);
                if let Some(p) = Pacing::ALL.into_iter().find(|p| p.as_str() == v) {
                    pacing.set(p);
                }
            }>
                {Pacing::ALL
                    .into_iter()
                    .map(|p| {
                        view! {
                            <option value=p.as_str() selected=move || pacing.get() == p>
                                {p.as_str()}
                            </option>
                        }
                    })
                    .collect_view()}
            </select>
        </label>
    }
}

/// The number of fights to plan.
#[component]
pub fn CountInput(
    /// The count.
    count: RwSignal<u32>,
) -> impl IntoView {
    view! {
        <label class="field">
            "Fights "
            <input
                type="number"
                min="1"
                max="200"
                prop:value=move || count.get().to_string()
                on:input=move |ev| count.set(event_target_value(&ev).parse().unwrap_or(1).max(1))
            />
        </label>
    }
}

fn register_button(
    ctx: Ctx,
    account: String,
    entrant: Entrant,
    registered: Option<bool>,
) -> impl IntoView {
    let register = registered != Some(true);
    let label = if register {
        "Plan registering"
    } else {
        "Plan unregistering"
    };
    view! {
        <button on:click=move |_| {
            let entrants = vec![entrant];
            let account = account.clone();
            ctx.propose(if register {
                Request::TournamentRegister { account, entrants }
            } else {
                Request::TournamentUnregister { account, entrants }
            })
        }>{label}</button>
    }
}

fn counters(d: &DailyStatus) -> String {
    format!(
        "garden fights {}/{} · team fights {}/{} · battle royale {}/{}{}",
        d.fights,
        d.max_fights,
        d.team_fights,
        d.max_team_fights,
        d.br_fights,
        d.max_br_fights,
        if d.lwplus { " · LW+" } else { "" }
    )
}

fn account_daily_view(ctx: Ctx, d: DailyStatus) -> impl IntoView {
    let account = d.account.clone();
    let count = RwSignal::new(d.fights.clamp(1, 10));
    let policy = RwSignal::new(OpponentPolicy::default());
    let pacing = RwSignal::new(Pacing::default());
    let buy_account = account.clone();
    let everything: Vec<Entrant> = d
        .leeks
        .iter()
        .filter(|l| l.tournament != Some(true))
        .map(|l| Entrant::Leek { leek: l.id })
        .chain((d.leeks.len() >= 2 && d.farmer_tournament != Some(true)).then_some(Entrant::Farmer))
        .chain(
            d.compositions
                .iter()
                .filter(|c| !c.tournament)
                .map(|c| Entrant::Team { composition: c.id }),
        )
        .collect();
    let all_account = account.clone();
    let farmer_account = account.clone();
    let reopt = d.reopt.clone();
    let reopt_account = account.clone();
    let loot_today = d.loot_today.clone();
    let drops_today = d.drops_today.clone();
    view! {
        <p class="muted">{counters(&d)}</p>
        {(!reopt.is_empty())
            .then(|| {
                view! {
                    <p>
                        "To re-optimise (a "<code>"loadout.optimize"</code>
                        " step does it; \"Optimise\" runs the lab's planner now: minutes):"
                    </p>
                    <ul>
                        {reopt
                            .into_iter()
                            .map(|f| {
                                let account = reopt_account.clone();
                                let leek = f.leek;
                                view! {
                                    <li>
                                        {format!("{}: {}", f.leek_name, f.reason)}
                                        {f
                                            .note
                                            .map(|n| {
                                                view! { <span class="muted">{format!(" · {n}")}</span> }
                                            })}
                                        " "
                                        <button
                                            title="Fights in the types it plays against opponents near its level, then a plan to confirm"
                                            on:click=move |_| ctx.optimise(account.clone(), leek)
                                        >
                                            "Optimise"
                                        </button>
                                    </li>
                                }
                            })
                            .collect_view()}
                    </ul>
                }
            })}
        {(!loot_today.is_empty())
            .then(|| {
                view! {
                    <p class="muted">{format!("Loot today: {}", LootLine::text(&loot_today))}</p>
                }
            })}
        {(!drops_today.is_empty())
            .then(|| {
                view! {
                    <p class="muted">
                        {format!("Of which fight drops: {}", LootLine::text(&drops_today))}
                    </p>
                }
            })}
        <div class="actions">
            <CountInput count />
            <PolicyPicker policy />
            <PacingPicker pacing />
            <button
                disabled=!d.farmer_fights_enabled || d.fights == 0
                on:click=move |_| {
                    ctx.propose(Request::GardenFight {
                        account: farmer_account.clone(),
                        target: FightTarget::Farmer,
                        count: count.get_untracked(),
                        policy: policy.get_untracked(),
                        pacing: pacing.get_untracked(),
                        stop_on_level_up: true,
                    })
                }
            >
                "Plan farmer fights"
            </button>
            <button
                title="The 50-fight pack for habs (an account key): a plan shows the price"
                on:click=move |_| {
                    ctx.propose(Request::GardenBuyFights {
                        account: buy_account.clone(),
                    })
                }
            >
                "Buy a fight pack…"
            </button>
        </div>
        <table>
            <thead>
                <tr>
                    <th scope="col">"Entrant"</th>
                    <th scope="col">"Tournament"</th>
                    <th scope="col">"Battle royale"</th>
                    <th scope="col">"Fights"</th>
                    <th scope="col"></th>
                </tr>
            </thead>
            <tbody>
                <tr>
                    <td>"farmer"</td>
                    <td>{yes_no(d.farmer_tournament)}</td>
                    <td>"-"</td>
                    <td class="num">{d.fights}</td>
                    <td>
                        {register_button(ctx, account.clone(), Entrant::Farmer, d.farmer_tournament)}
                    </td>
                </tr>
                {d
                    .leeks
                    .iter()
                    .map(|l| {
                        view! {
                            <tr>
                                <td>{format!("leek {} (L{})", l.name, l.level)}</td>
                                <td>{yes_no(l.tournament)}</td>
                                <td>{yes_no(l.auto_br)}</td>
                                <td class="num">"-"</td>
                                <td>
                                    {register_button(
                                        ctx,
                                        account.clone(),
                                        Entrant::Leek { leek: l.id },
                                        l.tournament,
                                    )}
                                </td>
                            </tr>
                        }
                    })
                    .collect_view()}
                {d
                    .compositions
                    .iter()
                    .map(|c| {
                        let team_account = account.clone();
                        let composition = c.id;
                        let fights = c.fights;
                        view! {
                            <tr>
                                <td>{format!("team {} ({})", c.name, c.team_name)}</td>
                                <td>{yes_no(Some(c.tournament))}</td>
                                <td>"-"</td>
                                <td class="num">{c.fights}</td>
                                <td>
                                    {register_button(
                                        ctx,
                                        account.clone(),
                                        Entrant::Team { composition },
                                        Some(c.tournament),
                                    )}
                                    " "
                                    <button
                                        disabled=!d.team_fights_enabled || fights == 0
                                        on:click=move |_| {
                                            ctx.propose(Request::GardenFight {
                                                account: team_account.clone(),
                                                target: FightTarget::Team { composition },
                                                count: count.get_untracked().min(fights).max(1),
                                                policy: policy.get_untracked(),
                                                pacing: pacing.get_untracked(),
                        stop_on_level_up: true,
                                            })
                                        }
                                    >
                                        "Plan team fights"
                                    </button>
                                </td>
                            </tr>
                        }
                    })
                    .collect_view()}
            </tbody>
        </table>
        <button
            disabled=everything.is_empty()
            on:click=move |_| {
                ctx.propose(Request::TournamentRegister {
                    account: all_account.clone(),
                    entrants: everything.clone(),
                })
            }
        >
            "Plan registering everything to the tournaments"
        </button>
    }
}

/// Garden and registrations of an account (loaded on demand: it reads every leek).
#[component]
pub fn AccountDaily(
    /// Account.
    account: String,
) -> impl IntoView {
    let ctx = Ctx::get();
    let data = RwSignal::new(None::<Result<DailyStatus, ApiError>>);
    let busy = RwSignal::new(false);
    let load = move |account: String| {
        busy.set(true);
        spawn_local(async move {
            data.set(Some(Api.daily(&account).await));
            busy.set(false);
        });
    };
    let first = account.clone();
    view! {
        <details class="daily" on:toggle=move |_| {
            if data.get_untracked().is_none() && !busy.get_untracked() {
                load(first.clone());
            }
        }>
            <summary>"Garden & tournaments"</summary>
            {move || match data.get() {
                None => view! { <Loading /> }.into_any(),
                Some(Err(error)) => view! { <ErrorBox error /> }.into_any(),
                Some(Ok(d)) => account_daily_view(ctx, d).into_any(),
            }}
            <button disabled=move || busy.get() on:click=move |_| load(account.clone())>
                "Reload"
            </button>
        </details>
    }
}

fn opponents_view(list: Vec<Opponent>) -> impl IntoView {
    if list.is_empty() {
        return view! { <p class="muted">"No opponent offered."</p> }.into_any();
    }
    view! {
        <table>
            <thead>
                <tr>
                    <th scope="col">"Opponent"</th>
                    <th scope="col" class="num">"Level"</th>
                    <th scope="col" class="num">"Talent"</th>
                </tr>
            </thead>
            <tbody>
                {list
                    .into_iter()
                    .map(|o| {
                        view! {
                            <tr>
                                <td>{o.name}</td>
                                <td class="num">{o.level.map_or("-".to_owned(), |l| l.to_string())}</td>
                                <td class="num">{o.talent}</td>
                            </tr>
                        }
                    })
                    .collect_view()}
            </tbody>
        </table>
    }
    .into_any()
}

/// A leek's garden fights and registrations.
#[component]
pub fn LeekDailyCard(
    /// Account.
    account: String,
    /// Leek id.
    leek: u64,
) -> impl IntoView {
    let ctx = Ctx::get();
    let status = LocalResource::new({
        let account = account.clone();
        move || {
            let account = account.clone();
            async move { Api.daily(&account).await }
        }
    });
    let count = RwSignal::new(1u32);
    let policy = RwSignal::new(OpponentPolicy::default());
    let pacing = RwSignal::new(Pacing::default());
    let opponents = RwSignal::new(None::<Result<Vec<Opponent>, ApiError>>);
    let target = FightTarget::Solo { leek };
    let opponents_account = account.clone();
    let fight_account = account.clone();
    let body = move || {
        let account = account.clone();
        match status.get() {
            None => view! { <Loading /> }.into_any(),
            Some(Err(error)) => view! { <ErrorBox error /> }.into_any(),
            Some(Ok(d)) => {
                let Some(l) = d.leeks.iter().find(|l| l.id == leek).cloned() else {
                    return view! { <p class="muted">"Leek not found on the account."</p> }
                        .into_any();
                };
                let br_account = account.clone();
                let auto_br = l.auto_br == Some(true);
                view! {
                    <p class="muted">{counters(&d)}</p>
                    <p>
                        "Tournament: "
                        <Badge
                            class=if l.tournament == Some(true) { "ok" } else { "warn" }
                            text=yes_no(l.tournament)
                        />
                        " "
                        {register_button(ctx, account.clone(), Entrant::Leek { leek }, l.tournament)}
                    </p>
                    <p>
                        "Battle royale: "
                        <Badge class=if auto_br { "ok" } else { "warn" } text=yes_no(l.auto_br) />
                        " "
                        <button
                            disabled=!d.br_enabled || (l.level < 20 && !auto_br)
                            title="session only"
                            on:click=move |_| {
                                let account = br_account.clone();
                                let leeks = vec![leek];
                                ctx.propose(if auto_br {
                                    Request::BrUnregister { account, leeks }
                                } else {
                                    Request::BrRegister { account, leeks }
                                })
                            }
                        >
                            {if auto_br { "Plan unregistering" } else { "Plan registering" }}
                        </button>
                    </p>
                }
                    .into_any()
            }
        }
    };
    view! {
        <section class="card">
            <div class="card-head">
                <h2>"Garden & tournaments"</h2>
                <button on:click=move |_| status.refetch()>"Reload"</button>
            </div>
            {body}
            <div class="actions">
                <CountInput count />
                <PolicyPicker policy />
                <PacingPicker pacing />
                <button
                    class="primary"
                    on:click=move |_| {
                        ctx.propose(Request::GardenFight {
                            account: fight_account.clone(),
                            target,
                            count: count.get_untracked(),
                            policy: policy.get_untracked(),
                            pacing: pacing.get_untracked(),
                        stop_on_level_up: true,
                        })
                    }
                >
                    "Plan solo fights"
                </button>
                <button on:click=move |_| {
                    let account = opponents_account.clone();
                    opponents.set(None);
                    spawn_local(async move {
                        opponents.set(Some(Api.opponents(&account, &target).await));
                    });
                }>"Show the opponents offered now"</button>
            </div>
            <p class="muted">
                "Each fight's opponent is chosen when it starts (the garden offers new opponents after every fight)."
            </p>
            {move || match opponents.get() {
                None => view! { <span></span> }.into_any(),
                Some(Err(error)) => view! { <ErrorBox error /> }.into_any(),
                Some(Ok(list)) => opponents_view(list).into_any(),
            }}
        </section>
    }
}
