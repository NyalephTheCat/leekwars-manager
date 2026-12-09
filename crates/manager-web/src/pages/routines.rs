//! Routines: the config's routines (steps, problems, last runs), a dry-run preview, a run,
//! and the reports of past runs. A run plans every item; what a pre-approval covers runs at
//! once, the rest waits on the Plans page.

use leptos::prelude::*;
use leptos::task::spawn_local;
use manager_protocol::{
    ApiError, ItemState, LootLine, RoutineInfo, RoutineReport, RunOptions, RunTotals,
};

use crate::api::Api;
use crate::components::{Badge, Ctx, ErrorBox, Loading, show};
use crate::format;

fn state_class(state: ItemState) -> &'static str {
    match state {
        ItemState::Executed | ItemState::Harvested | ItemState::WouldRun => "ok",
        ItemState::Nothing | ItemState::Done => "",
        ItemState::Pending | ItemState::NeedsApproval | ItemState::Refused => "warn",
        ItemState::Failed | ItemState::Error => "danger",
    }
}

/// The counts of a run, in words.
pub fn totals_text(t: &RunTotals) -> String {
    let mut parts = Vec::new();
    for (n, what) in [
        (t.executed, "ran"),
        (t.failed, "failed"),
        (t.pending, "to confirm"),
        (t.would_run, "would run"),
        (t.needs_approval, "need approval"),
        (t.nothing, "nothing to do"),
        (t.done, "done today"),
        (t.refused, "refused"),
        (t.errors, "errors"),
    ] {
        if n > 0 {
            parts.push(format!("{n} {what}"));
        }
    }
    if t.fights > 0 {
        parts.push(format!("{} garden fights", t.fights));
    }
    if t.harvested > 0 {
        parts.push(format!("{} fights harvested", t.harvested));
    }
    if parts.is_empty() {
        "nothing".to_owned()
    } else {
        parts.join(" · ")
    }
}

fn report_view(r: RoutineReport) -> impl IntoView {
    let mode = match (r.dry_run, r.unattended) {
        (true, _) => "dry run: nothing stored or sent",
        (false, true) => "unattended: pre-approved plans only",
        _ => "run",
    };
    let mut extras: Vec<String> = r
        .level_ups
        .iter()
        .map(|u| {
            format!(
                "level-up: {} · {} {} → {} (flagged for re-optimisation)",
                u.account, u.name, u.from, u.to
            )
        })
        .collect();
    let mut accounts: Vec<String> = r.loot.iter().map(|l| l.account.clone()).collect();
    accounts.dedup();
    for a in accounts {
        let lines: Vec<LootLine> = r.loot.iter().filter(|l| l.account == a).cloned().collect();
        extras.push(format!("loot: {a} · {}", LootLine::text(&lines)));
    }
    extras.extend(r.unlocks.iter().map(|u| {
        format!(
            "unlocked: {} · {}: {} (flagged for re-optimisation)",
            u.account, u.leek_name, u.reason
        )
    }));
    view! {
        <article class="report" role="status">
            <h3>{format!("{} · {} ", r.routine, r.day)} <Badge class="" text=mode /></h3>
            {(!extras.is_empty())
                .then(|| {
                    view! {
                        <ul>{extras.into_iter().map(|e| view! { <li>{e}</li> }).collect_view()}</ul>
                    }
                })}
            <p class="muted">
                {format!(
                    "{} · {}",
                    format::datetime(r.started_at),
                    totals_text(&r.totals),
                )}
            </p>
            <table>
                <thead>
                    <tr>
                        <th scope="col">"Step"</th>
                        <th scope="col">"Item"</th>
                        <th scope="col">"Account"</th>
                        <th scope="col">"State"</th>
                        <th scope="col">"Plan"</th>
                        <th scope="col">"Details"</th>
                    </tr>
                </thead>
                <tbody>
                    {r
                        .steps
                        .into_iter()
                        .flat_map(|s| {
                            let label = s.label.clone();
                            let shares = s.distributions.iter().map(|d| {
                                let label = label.clone();
                                view! {
                                    <tr>
                                        <td>{label}</td>
                                        <td>
                                            {format!(
                                                "{} · {} fights left{}{}",
                                                d.behavior,
                                                d.fights_left,
                                                if d.keep > 0 { format!(", {} kept", d.keep) } else { String::new() },
                                                if d.reserved > 0 { format!(", {} reserved", d.reserved) } else { String::new() },
                                            )}
                                        </td>
                                        <td>{d.account.clone()}</td>
                                        <td><Badge class="" text="shares" /></td>
                                        <td></td>
                                        <td class="muted">
                                            {d.shares_text()}
                                            {d.note.clone().map(|n| format!(" ({n})"))}
                                        </td>
                                    </tr>
                                }
                                    .into_any()
                            }).collect::<Vec<_>>();
                            let error = s.error.clone().map(|e| {
                                view! {
                                    <tr>
                                        <td>{label.clone()}</td>
                                        <td colspan="5" class="error">{e}</td>
                                    </tr>
                                }
                                    .into_any()
                            });
                            error
                                .into_iter()
                                .chain(shares)
                                .chain(
                                    s.items
                                        .into_iter()
                                        .map(move |i| {
                                            view! {
                                                <tr>
                                                    <td>{label.clone()}</td>
                                                    <td>{i.title}</td>
                                                    <td>{i.account.unwrap_or_default()}</td>
                                                    <td>
                                                        <Badge
                                                            class=state_class(i.state)
                                                            text=format::words(i.state.as_str())
                                                        />
                                                    </td>
                                                    <td>
                                                        {i.plan_id.map(|p| view! { <code>{p}</code> })}
                                                        {i
                                                            .preapproval
                                                            .map(|p| format!(" (pre-approved: {p})"))}
                                                    </td>
                                                    <td class="muted">{i.message.unwrap_or_default()}</td>
                                                </tr>
                                            }
                                                .into_any()
                                        }),
                                )
                                .collect::<Vec<_>>()
                        })
                        .collect_view()}
                </tbody>
            </table>
        </article>
    }
}

fn routine_card(
    ctx: Ctx,
    r: RoutineInfo,
    report: RwSignal<Option<Result<RoutineReport, ApiError>>>,
    busy: RwSignal<bool>,
    done: Callback<()>,
) -> impl IntoView {
    let armed = RwSignal::new(false);
    let runnable = r.problems.is_empty();
    let start = move |name: String, dry_run: bool| {
        busy.set(true);
        report.set(None);
        spawn_local(async move {
            let options = RunOptions {
                dry_run,
                ..RunOptions::default()
            };
            report.set(Some(Api.run_routine(&name, &options).await));
            busy.set(false);
            done.run(());
        });
    };
    let preview_name = r.name.clone();
    let run_name = r.name.clone();
    view! {
        <section class="card">
            <div class="card-head">
                <h2>{r.name.clone()}</h2>
                <span class="muted">{r.description.clone().unwrap_or_default()}</span>
            </div>
            {(!r.problems.is_empty())
                .then(|| {
                    view! {
                        <div class="error" role="alert">
                            <strong>"Not runnable: "</strong>
                            {r.problems.join("; ")}
                        </div>
                    }
                })}
            <ol class="steps">
                {r
                    .steps
                    .iter()
                    .map(|s| {
                        view! {
                            <li>
                                <strong>{s.label.clone()}</strong>
                                <span class="muted">{format!(" · {}", s.summary)}</span>
                            </li>
                        }
                    })
                    .collect_view()}
            </ol>
            <p class="muted">
                {match r.runs.first() {
                    Some(run) => {
                        format!(
                            "last run {} ({}): {}",
                            run.day,
                            if run.unattended { "unattended" } else { "by hand" },
                            totals_text(&run.totals),
                        )
                    }
                    None => "never run".to_owned(),
                }}
            </p>
            <div class="actions">
                <button
                    disabled=move || busy.get() || !runnable
                    on:click=move |_| start(preview_name.clone(), true)
                >
                    "Preview (dry run)"
                </button>
                <button
                    class="primary"
                    class:armed=move || armed.get()
                    disabled=move || busy.get() || !runnable || ctx.read_only()
                    on:click=move |_| {
                        if armed.get_untracked() {
                            armed.set(false);
                            start(run_name.clone(), false);
                        } else {
                            armed.set(true);
                        }
                    }
                    on:blur=move |_| armed.set(false)
                >
                    {move || if armed.get() { "Run it now" } else { "Run…" }}
                </button>
                <span class="muted">
                    {move || {
                        if armed.get() {
                            "Press again: pre-approved plans run, the others wait on the Plans page."
                        } else {
                            ""
                        }
                    }}
                </span>
            </div>
        </section>
    }
}

/// The routines.
#[component]
pub fn RoutinesPage() -> impl IntoView {
    let ctx = Ctx::get();
    let list = LocalResource::new(|| Api.routines());
    let runs = LocalResource::new(|| Api.routine_runs(None, 10));
    let report = RwSignal::new(None::<Result<RoutineReport, ApiError>>);
    let busy = RwSignal::new(false);
    let done = Callback::new(move |()| {
        list.refetch();
        runs.refetch();
    });
    view! {
        <div class="page-head">
            <h1>"Routines"</h1>
            <button on:click=move |_| done.run(())>"Refresh"</button>
        </div>
        <p class="muted">
            "Routines come from the config's " <code>"[[routine]]"</code>
            " tables. Each step is planned; a plan a " <code>"[[preapproved]]"</code>
            " entry covers runs at once, any other waits on the Plans page. A routine runs once a day: a second run skips what is done. Schedule one with "
            <code>"lw routine install-timer <name> --at 08:00"</code> "."
        </p>
        <p class="muted">
            "Garden steps share out each account's fights by " <code>"behavior"</code>
            " (solo, farmer, solo_balanced, balanced, equalize, todolist) or by "
            <code>"target"</code>
            "; the preview lists, per account, the fights each leek, the farmer and each composition would get."
        </p>
        {show(
            list,
            move |routines: Vec<RoutineInfo>| {
                if routines.is_empty() {
                    return view! {
                        <p class="empty">"No routine in the config."</p>
                    }
                        .into_any();
                }
                routines
                    .into_iter()
                    .map(|r| routine_card(ctx, r, report, busy, done))
                    .collect_view()
                    .into_any()
            },
        )}
        {move || match report.get() {
            None if busy.get() => view! { <Loading /> }.into_any(),
            None => view! { <span></span> }.into_any(),
            Some(Ok(r)) => view! { <section class="card">{report_view(r)}</section> }.into_any(),
            Some(Err(error)) => view! { <ErrorBox error /> }.into_any(),
        }}
        <section class="card">
            <h2>"Recent runs"</h2>
            {show(
                runs,
                |list: Vec<RoutineReport>| {
                    if list.is_empty() {
                        return view! { <p class="muted">"No run recorded."</p> }.into_any();
                    }
                    list.into_iter()
                        .map(|r| view! { <details><summary>{format!("{} · {} · {}", r.routine, r.day, totals_text(&r.totals))}</summary>{report_view(r)}</details> })
                        .collect_view()
                        .into_any()
                },
            )}
        </section>
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn totals_in_words() {
        let t = RunTotals {
            executed: 2,
            pending: 1,
            fights: 30,
            ..RunTotals::default()
        };
        assert_eq!(totals_text(&t), "2 ran · 1 to confirm · 30 garden fights");
        assert_eq!(totals_text(&RunTotals::default()), "nothing");
    }
}
