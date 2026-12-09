//! AI sync: each account's AI folder against the local working tree, and one pull plan for
//! every account.

use leptos::prelude::*;
use manager_protocol::{AiStatus, Request};

use crate::api::Api;
use crate::components::{Badge, Ctx, now, show};
use crate::format;

fn files(label: &'static str, mark: &'static str, list: Vec<String>) -> impl IntoView {
    (!list.is_empty()).then(|| {
        view! {
            <details>
                <summary>{format!("{} {label}", list.len())}</summary>
                <ul class="files">
                    {list
                        .into_iter()
                        .map(|f| view! { <li><code>{format!("{mark} {f}")}</code></li> })
                        .collect_view()}
                </ul>
            </details>
        }
    })
}

fn status_view(list: Vec<AiStatus>) -> impl IntoView {
    let now = now();
    view! {
        <table>
            <thead>
                <tr>
                    <th scope="col">"Account"</th>
                    <th scope="col">"State"</th>
                    <th scope="col" class="num">"Same"</th>
                    <th scope="col">"Differences"</th>
                    <th scope="col">"Last pull"</th>
                </tr>
            </thead>
            <tbody>
                {list
                    .into_iter()
                    .map(|s| {
                        let sync = s.in_sync();
                        view! {
                            <tr>
                                <th scope="row">{s.account.clone()}</th>
                                <td>
                                    {if sync {
                                        view! { <Badge class="ok" text="in sync" /> }.into_any()
                                    } else {
                                        view! { <Badge class="warn" text="differs" /> }.into_any()
                                    }}
                                </td>
                                <td class="num">{s.same}</td>
                                <td>
                                    {files("differ", "~", s.differs)}
                                    {files("only in the local tree", "+", s.only_local)}
                                    {files("only on the account", "-", s.only_remote)}
                                </td>
                                <td>
                                    {s
                                        .last_deploy
                                        .map_or_else(
                                            || "-".to_owned(),
                                            |t| format::relative(t, now),
                                        )}
                                </td>
                            </tr>
                        }
                    })
                    .collect_view()}
            </tbody>
        </table>
    }
}

/// AI sync status and the pull plan.
#[component]
pub fn AiPage() -> impl IntoView {
    let ctx = Ctx::get();
    let configured = ctx.status.with_untracked(|s| {
        s.as_ref()
            .map(|s| (s.ai_folder.clone().unwrap_or_default(), s.ai_dir))
            .unwrap_or_default()
    });
    let folder = RwSignal::new(configured.0);
    let has_tree = configured.1;
    let compared = RwSignal::new(None::<String>);
    let rebase = RwSignal::new(false);
    let status = LocalResource::new(move || {
        let folder = compared.get();
        async move {
            match folder {
                Some(f) => Api.ai_status(&f).await.map(Some),
                None => Ok(None),
            }
        }
    });
    view! {
        <div class="page-head">
            <h1>"AI sync"</h1>
        </div>
        <section class="card">
            <p class="muted">
                "The AI is deployed through the site's git client: each account has a clone of the repository in a folder, and a pull plan updates every account at once."
            </p>
            <label class="field">
                "Folder on the accounts "
                <input
                    type="text"
                    prop:value=move || folder.get()
                    on:input=move |ev| folder.set(event_target_value(&ev))
                />
            </label>
            <div class="actions">
                <button
                    disabled=move || !has_tree || folder.with(String::is_empty)
                    title=if has_tree { "" } else { "set [workspace] ai_dir in the config" }
                    on:click=move |_| compared.set(Some(folder.get_untracked()))
                >
                    "Compare with the local tree"
                </button>
                <label class="check">
                    <input
                        type="checkbox"
                        prop:checked=move || rebase.get()
                        on:change=move |ev| rebase.set(event_target_checked(&ev))
                    />
                    " rebase"
                </label>
                <button
                    class="primary"
                    disabled=move || folder.with(String::is_empty)
                    on:click=move |_| {
                        ctx.propose(Request::AiPull {
                            accounts: ctx.accounts(),
                            folder: folder.get_untracked(),
                            rebase: rebase.get_untracked(),
                        })
                    }
                >
                    "Plan a pull on every account"
                </button>
            </div>
            {(!has_tree)
                .then(|| {
                    view! {
                        <p class="notice">
                            "No local tree configured: set " <code>"[workspace] ai_dir"</code>
                            " to compare files."
                        </p>
                    }
                })}
        </section>
        {show(
            status,
            |s| match s {
                Some(list) => status_view(list).into_any(),
                None => view! { <span></span> }.into_any(),
            },
        )}
    }
}
