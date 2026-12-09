//! Accounts dashboard: every account's farmer, habs, crystals and leeks (level, talent,
//! unspent capital, AI), and the health of the AI deployment.

use leptos::prelude::*;
use leptos_router::components::A;
use manager_protocol::{AiHealth, Dashboard, DashboardAccount};

use crate::api::Api;
use crate::components::{Badge, now, show};
use crate::format;

fn health_view(h: AiHealth) -> impl IntoView {
    let mut problems = Vec::new();
    if !h.present {
        problems.push(format!("no folder `{}`", h.folder));
    }
    if !h.invalid.is_empty() {
        problems.push(format!("{} file(s) do not compile", h.invalid.len()));
    }
    let outside: Vec<String> = h
        .leeks
        .iter()
        .filter(|l| !l.in_folder)
        .map(|l| l.name.clone())
        .collect();
    if !outside.is_empty() {
        problems.push(format!("not on `{}`: {}", h.folder, outside.join(", ")));
    }
    let deploy = h.last_deploy.map_or_else(
        || "no pull recorded".to_owned(),
        |t| format!("last pull {}", format::relative(t, now())),
    );
    let (class, text) = if problems.is_empty() {
        ("ok", "AI healthy".to_owned())
    } else {
        ("warn", "AI needs attention".to_owned())
    };
    view! {
        <div class="health">
            <Badge class=class text=text />
            <span class="muted">{format!(" {} · {} files · {deploy}", h.folder, h.files)}</span>
            <ul class="problems">
                {problems.into_iter().map(|p| view! { <li>{p}</li> }).collect_view()}
            </ul>
        </div>
    }
}

fn account_card(a: DashboardAccount) -> impl IntoView {
    let name = a.info.name.clone();
    let folder = a.health.as_ref().map(|h| format!("{}/", h.folder));
    let summary = a.summary.clone();
    view! {
        <section class="card account" aria-label=format!("account {name}")>
            <header class="card-head">
                <h2>{name.clone()}</h2>
                <span class="muted">
                    {format!(
                        "key: {} · session: {}",
                        if a.info.has_key { a.info.key_scope.to_string() } else { "none".into() },
                        if a.info.session_opt_in { "opted in" } else { "off" },
                    )}
                </span>
            </header>
            {a.error.map(|e| view! { <p class="error" role="alert">{e}</p> })}
            {summary
                .map(|s| {
                    let account = name.clone();
                    let folder = folder.clone();
                    view! {
                        <p class="farmer">
                            <strong>{s.farmer_name.clone()}</strong>
                            <span class="muted">{format!(" #{}", s.farmer_id)}</span>
                            " · "
                            <span title="habs">{format!("{} habs", format::thousands(s.habs))}</span>
                            " · "
                            <span title="crystals">
                                {format!("{} crystals", format::thousands(s.crystals))}
                            </span>
                        </p>
                        <table class="leeks">
                            <thead>
                                <tr>
                                    <th scope="col">"Leek"</th>
                                    <th scope="col" class="num">"Level"</th>
                                    <th scope="col" class="num">"Talent"</th>
                                    <th scope="col" class="num">"Unspent"</th>
                                    <th scope="col">"AI"</th>
                                </tr>
                            </thead>
                            <tbody>
                                {s
                                    .leeks
                                    .into_iter()
                                    .map(|l| {
                                        let href = format!("/leek/{}/{}", account, l.id);
                                        let ai = l.ai_path.clone().unwrap_or_else(|| "-".into());
                                        let off = folder
                                            .as_ref()
                                            .is_some_and(|f| !ai.starts_with(f.as_str()));
                                        view! {
                                            <tr>
                                                <td>
                                                    <A href=href>{l.name}</A>
                                                </td>
                                                <td class="num">{l.level}</td>
                                                <td class="num">{l.talent}</td>
                                                <td class="num" class:attention={l.capital > 0}>
                                                    {l.capital}
                                                </td>
                                                <td>
                                                    <code class:attention=off>{ai}</code>
                                                </td>
                                            </tr>
                                        }
                                    })
                                    .collect_view()}
                            </tbody>
                        </table>
                    }
                })}
            {a.health.map(health_view)}
            <crate::pages::daily::AccountDaily account=name.clone() />
        </section>
    }
}

fn dashboard_view(d: Dashboard) -> impl IntoView {
    let leeks: usize = d
        .accounts
        .iter()
        .filter_map(|a| a.summary.as_ref())
        .map(|s| s.leeks.len())
        .sum();
    let habs: u64 = d
        .accounts
        .iter()
        .filter_map(|a| a.summary.as_ref())
        .map(|s| s.habs)
        .sum();
    let healthy = d
        .accounts
        .iter()
        .filter(|a| a.health.as_ref().is_some_and(AiHealth::healthy))
        .count();
    let total = d.accounts.len();
    let folder = d.ai_folder.clone();
    if total == 0 {
        return view! {
            <div class="empty" role="status">
                <p>"No account found."</p>
                <p class="muted">
                    "Accounts come from " <code>"LEEKWARS_TOKEN_<NAME>"</code>
                    " variables (the server's environment, or the " <code>"env_file"</code>
                    " named in " <code>"~/.config/leekwars-manager/config.toml"</code>
                    ") and the config's " <code>"[accounts.<name>]"</code>
                    " tables. Fix the config, then restart " <code>"lw serve"</code> "."
                </p>
            </div>
        }
        .into_any();
    }
    view! {
        <p class="totals">
            {format!("{total} accounts · {leeks} leeks · {} habs", format::thousands(habs))}
            {folder.map(|f| format!(" · AI `{f}` healthy on {healthy}/{total}"))}
        </p>
        <div class="grid">{d.accounts.into_iter().map(account_card).collect_view()}</div>
    }
    .into_any()
}

/// The accounts dashboard.
#[component]
pub fn Dashboard() -> impl IntoView {
    let data = LocalResource::new(move || Api.dashboard());
    view! {
        <div class="page-head">
            <h1>"Accounts"</h1>
            <button on:click=move |_| data.refetch()>"Refresh"</button>
        </div>
        {show(data, dashboard_view)}
    }
}
