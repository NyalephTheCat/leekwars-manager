//! Shared pieces: loading and error states, the account picker, plan cards and the overlay a
//! new plan opens in.

use leptos::prelude::*;
use leptos::task::spawn_local;
use manager_protocol::{
    ApiError, Call, ErrorKind, OptimizeRequest, Outcome, Plan, PlanState, Request, Risk,
    ServerStatus, Submitted,
};

use crate::api::Api;
use crate::format;

/// What every page shares: the server's status, the selected account, the plan overlay.
#[derive(Clone, Copy, Debug)]
pub struct Ctx {
    /// The server's status (accounts, read-only…), loaded at start.
    pub status: RwSignal<Option<ServerStatus>>,
    /// The account the per-account pages show.
    pub account: RwSignal<String>,
    /// The plan being proposed, if any.
    pub proposal: RwSignal<Option<Proposal>>,
}

impl Ctx {
    /// The context provided by the app.
    pub fn get() -> Ctx {
        expect_context()
    }

    /// Whether writes are disabled (plans are dry runs).
    pub fn read_only(self) -> bool {
        self.status
            .with(|s| s.as_ref().is_some_and(|s| s.read_only))
    }

    /// Names of the accounts with an API key.
    pub fn accounts(self) -> Vec<String> {
        self.status.with(|s| {
            s.as_ref()
                .map(|s| {
                    s.accounts
                        .iter()
                        .filter(|a| a.has_key)
                        .map(|a| a.name.clone())
                        .collect()
                })
                .unwrap_or_default()
        })
    }

    /// Plans a request and shows it in the overlay.
    pub fn propose(self, request: Request) {
        self.proposal.set(Some(Proposal::Planning));
        let proposal = self.proposal;
        spawn_local(async move {
            let result = Api.submit(&request).await;
            proposal.set(Some(Proposal::Ready(Box::new(result))));
        });
    }

    /// Re-optimises a leek on the server (fights: minutes) and shows the plan it makes, or
    /// why there is none.
    pub fn optimise(self, account: String, leek: u64) {
        self.proposal.set(Some(Proposal::Planning));
        let proposal = self.proposal;
        spawn_local(async move {
            let result = Api
                .optimize(&account, leek, &OptimizeRequest::default())
                .await
                .and_then(|o| {
                    o.submitted.ok_or(ApiError {
                        kind: ErrorKind::Refused,
                        message: format!("{}: {}", o.leek_name, o.message),
                    })
                });
            proposal.set(Some(Proposal::Ready(Box::new(result))));
        });
    }
}

/// A plan being computed, or its result.
#[derive(Clone, Debug, PartialEq)]
pub enum Proposal {
    /// Waiting for the server.
    Planning,
    /// The plan (or why it was refused).
    Ready(Box<Result<Submitted, ApiError>>),
}

/// The browser's clock (Unix seconds).
pub fn now() -> i64 {
    (js_sys::Date::now() / 1000.0) as i64
}

/// A loading line.
#[component]
pub fn Loading() -> impl IntoView {
    view! { <p class="loading" role="status" aria-live="polite">"Loading…"</p> }
}

/// An error box.
#[component]
pub fn ErrorBox(
    /// The error.
    error: ApiError,
) -> impl IntoView {
    let title = match error.kind {
        ErrorKind::Refused => "Refused",
        ErrorKind::ReadOnly => "Read-only",
        ErrorKind::Conflict => "Not possible now",
        ErrorKind::NotFound => "Not found",
        ErrorKind::Unauthorized => "Not connected",
        ErrorKind::TwoFactorRequired => "Two-factor code needed",
        ErrorKind::Upstream => "Leek Wars did not answer as expected",
        ErrorKind::Forbidden | ErrorKind::BadRequest => "Bad request",
        ErrorKind::Internal => "Error",
    };
    view! {
        <div class="error" role="alert">
            <strong>{title}</strong>
            " "
            <span>{error.message}</span>
        </div>
    }
}

/// A resource's value, its loading state or its error.
pub fn show<T, V>(
    resource: LocalResource<Result<T, ApiError>>,
    render: impl Fn(T) -> V + Send + Sync + 'static,
) -> impl IntoView
where
    T: Clone + 'static,
    V: IntoView + 'static,
{
    move || match resource.get() {
        None => view! { <Loading /> }.into_any(),
        Some(Err(error)) => view! { <ErrorBox error /> }.into_any(),
        Some(Ok(value)) => render(value).into_any(),
    }
}

/// The account selector of the per-account pages.
#[component]
pub fn AccountPicker() -> impl IntoView {
    let ctx = Ctx::get();
    view! {
        <label class="picker">
            "Account "
            <select
                prop:value=move || ctx.account.get()
                on:change=move |ev| ctx.account.set(event_target_value(&ev))
            >
                {move || {
                    ctx.accounts()
                        .into_iter()
                        .map(|name| {
                            let selected = ctx.account.get_untracked() == name;
                            view! {
                                <option value=name.clone() selected=selected>
                                    {name.clone()}
                                </option>
                            }
                        })
                        .collect_view()
                }}
            </select>
        </label>
    }
}

/// A badge.
#[component]
pub fn Badge(
    /// Extra classes (`ok`, `warn`, `state-pending`…).
    #[prop(into)]
    class: String,
    /// Text.
    #[prop(into)]
    text: String,
) -> impl IntoView {
    view! { <span class=format!("badge {class}")>{text}</span> }
}

fn risk_view(risk: Risk) -> impl IntoView {
    let level = risk.level.as_str();
    view! {
        <li class=format!("risk {level}")>
            <span class="badge">{level}</span>
            " "
            {risk.message}
            {risk
                .probability
                .map(|p| {
                    view! {
                        " "
                        <meter min="0" max="1" value=p.to_string() title=format::percent(p)></meter>
                    }
                })}
        </li>
    }
}

fn call_view(call: Call) -> impl IntoView {
    view! {
        <li>
            <code class="endpoint">{format!("{} {}", call.method, call.endpoint)}</code>
            " "
            <span class="badge">{format!("{} · {}", call.account, call.via)}</span>
            <span class="muted">{format!(" scope {:?}", call.scope).to_lowercase()}</span>
            <ul class="params">
                {call
                    .params
                    .into_iter()
                    .map(|p| {
                        view! {
                            <li>
                                <code>{p.name}</code>
                                " = "
                                <code class="value">{p.value.to_string()}</code>
                            </li>
                        }
                    })
                    .collect_view()}
            </ul>
            <p class="note">{call.note}</p>
        </li>
    }
}

fn plan_body(p: Plan) -> impl IntoView {
    let now = now();
    let title = if p.title.is_empty() {
        p.action.clone()
    } else {
        p.title.clone()
    };
    let expiry = if p.saved && p.state == PlanState::Pending {
        format!(
            "expires {} ({})",
            format::datetime(p.expires_at),
            format::relative(p.expires_at, now)
        )
    } else {
        format!("created {}", format::datetime(p.created_at))
    };
    let cost = (p.cost.habs > 0 || p.cost.crystals > 0 || p.cost.potions > 0).then(|| {
        format!(
            "{} habs · {} crystals · {} restat potions",
            format::thousands(p.cost.habs),
            format::thousands(p.cost.crystals),
            p.cost.potions
        )
    });
    let hash = p.input_hash.clone();
    let short = hash.chars().take(16).collect::<String>();
    view! {
        <header class="plan-head">
            <h3>{title}</h3>
            <Badge class=format!("state-{}", p.state.as_str()) text=p.state.to_string() />
        </header>
        <p class="meta">
            <span>"plan " <code>{p.id.clone()}</code></span>
            " · "
            <span>{p.action.clone()}</span>
            " · "
            <span>{p.accounts.join(", ")}</span>
            " · "
            <span>{expiry}</span>
        </p>
        {(!p.saved)
            .then(|| {
                view! {
                    <p class="notice">
                        "Read-only dry run: not saved, cannot be confirmed."
                    </p>
                }
            })}
        {p
            .preapproval
            .clone()
            .map(|name| {
                view! {
                    <p class="notice">{format!("Covered by the pre-approval `{name}`.")}</p>
                }
            })}
        {(!p.risks.is_empty())
            .then(|| {
                view! {
                    <h4>"Risks"</h4>
                    <ul class="risks">
                        {p.risks.clone().into_iter().map(risk_view).collect_view()}
                    </ul>
                }
            })}
        {(!p.warnings.is_empty())
            .then(|| {
                view! {
                    <h4>"Warnings"</h4>
                    <ul class="warnings">
                        {p.warnings.clone().into_iter().map(|w| view! { <li>{w}</li> }).collect_view()}
                    </ul>
                }
            })}
        <h4>{format!("Calls ({})", p.calls.len())}</h4>
        {if p.calls.is_empty() {
            view! { <p class="muted">"Nothing to send."</p> }.into_any()
        } else {
            view! {
                <ol class="calls">
                    {p
                        .calls
                        .clone()
                        .into_iter()
                        .map(call_view)
                        .collect_view()}
                </ol>
            }
                .into_any()
        }}
        {(!p.changes.is_empty())
            .then(|| {
                view! {
                    <h4>"Changes"</h4>
                    <table class="diff">
                        <thead>
                            <tr>
                                <th scope="col">"What"</th>
                                <th scope="col">"Before"</th>
                                <th scope="col">"After"</th>
                            </tr>
                        </thead>
                        <tbody>
                            {p
                                .changes
                                .clone()
                                .into_iter()
                                .map(|c| {
                                    view! {
                                        <tr>
                                            <td>{c.subject}</td>
                                            <td class="before">{c.before}</td>
                                            <td class="after">{c.after}</td>
                                        </tr>
                                    }
                                })
                                .collect_view()}
                        </tbody>
                    </table>
                }
            })}
        {cost.map(|c| view! { <p><strong>"Cost: "</strong> {c}</p> })}
        <p class="muted hash" title=hash>
            "input hash " <code>{short}</code>
        </p>
    }
}

fn outcome_view(o: Outcome) -> impl IntoView {
    view! {
        <div class=format!("outcome state-{}", o.state.as_str()) role="status">
            <strong>{format!("Plan {}", o.state)}</strong>
            {o.preapproval.map(|p| format!(" (pre-approved: {p})"))}
            <ol>
                {o
                    .results
                    .into_iter()
                    .map(|r| {
                        let text = match r.error {
                            None => format!("call {}: ok", r.call + 1),
                            Some(e) => format!("call {}: failed: {e}", r.call + 1),
                        };
                        view! { <li class:failed=!r.ok>{text}</li> }
                    })
                    .collect_view()}
            </ol>
        </div>
    }
}

/// A plan in full (calls, diff, risks, expiry, hash) with its confirm and discard buttons.
/// Confirming takes two presses: the first arms the button.
#[component]
pub fn PlanCard(
    /// The plan.
    plan: Plan,
    /// Its outcome, if it already ran (a pre-approval).
    #[prop(optional)]
    outcome: Option<Outcome>,
    /// Called after a confirmation or a discard.
    #[prop(optional)]
    on_change: Option<Callback<()>>,
) -> impl IntoView {
    let ctx = Ctx::get();
    let plan = RwSignal::new(plan);
    let outcome = RwSignal::new(outcome);
    let error = RwSignal::new(None::<ApiError>);
    let busy = RwSignal::new(false);
    let armed = RwSignal::new(false);
    let changed = move || {
        if let Some(cb) = on_change {
            cb.run(());
        }
    };
    let confirm = move |_| {
        if !armed.get_untracked() {
            armed.set(true);
            return;
        }
        armed.set(false);
        busy.set(true);
        error.set(None);
        let id = plan.with_untracked(|p| p.id.clone());
        spawn_local(async move {
            match Api.confirm(&id).await {
                Ok(o) => outcome.set(Some(o)),
                Err(e) => error.set(Some(e)),
            }
            if let Ok(p) = Api.plan(&id).await {
                plan.set(p);
            }
            busy.set(false);
            changed();
        });
    };
    let discard = move |_| {
        busy.set(true);
        error.set(None);
        let id = plan.with_untracked(|p| p.id.clone());
        spawn_local(async move {
            if let Err(e) = Api.discard(&id).await {
                error.set(Some(e));
            }
            if let Ok(p) = Api.plan(&id).await {
                plan.set(p);
            }
            busy.set(false);
            changed();
        });
    };
    let actionable =
        move || plan.with(|p| p.confirmable(now()) && !p.calls.is_empty()) && !ctx.read_only();
    view! {
        <article class="plan">
            {move || plan_body(plan.get())}
            <Show when=actionable>
                <div class="actions">
                    <button
                        class="primary"
                        class:armed=move || armed.get()
                        disabled=move || busy.get()
                        on:click=confirm
                        on:blur=move |_| armed.set(false)
                    >
                        {move || {
                            if armed.get() {
                                format!(
                                    "Send {} call(s) now",
                                    plan.with(|p| p.calls.len()),
                                )
                            } else {
                                "Confirm…".to_owned()
                            }
                        }}
                    </button>
                    <button disabled=move || busy.get() on:click=discard>
                        "Discard"
                    </button>
                    <span class="muted">
                        {move || if armed.get() { "Press again to execute." } else { "" }}
                    </span>
                </div>
            </Show>
            {move || outcome.get().map(outcome_view)}
            {move || error.get().map(|error| view! { <ErrorBox error /> })}
        </article>
    }
}

/// The overlay showing a plan just computed.
#[component]
pub fn ProposalOverlay() -> impl IntoView {
    let ctx = Ctx::get();
    let close = move |_| ctx.proposal.set(None);
    move || {
        ctx.proposal.get().map(|proposal| {
            let body = match proposal {
                Proposal::Planning => view! { <Loading /> }.into_any(),
                Proposal::Ready(result) => match *result {
                    Ok(s) => {
                        let outcome = s.outcome;
                        match outcome {
                            Some(outcome) => view! { <PlanCard plan=s.plan outcome /> }.into_any(),
                            None => view! { <PlanCard plan=s.plan /> }.into_any(),
                        }
                    }
                    Err(error) => view! { <ErrorBox error /> }.into_any(),
                },
            };
            view! {
                <div class="overlay">
                    <div class="panel" role="dialog" aria-modal="true" aria-label="Plan">
                        <div class="panel-bar">
                            <h2>"Plan"</h2>
                            <button on:click=close autofocus=true>
                                "Close (Esc)"
                            </button>
                        </div>
                        {body}
                        <p class="muted">
                            "Pending plans stay on the Plans page until they expire."
                        </p>
                    </div>
                </div>
            }
        })
    }
}
