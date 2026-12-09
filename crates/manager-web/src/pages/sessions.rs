//! Sessions: which accounts are logged in for session-only actions; log in (the password
//! goes to the local server only, the session token to the OS keyring) and out.

use leptos::prelude::*;
use leptos::task::spawn_local;
use manager_protocol::{AccountInfo, ApiError, ErrorKind, LoginRequest, SessionStatus};

use crate::api::Api;
use crate::components::{Badge, Ctx, ErrorBox};

fn state_badge(s: &SessionStatus) -> impl IntoView {
    let (class, text) = match (s.stored, s.valid) {
        (false, _) => ("muted", "no session".to_owned()),
        (true, Some(true)) => (
            "ok",
            format!("valid ({})", s.farmer.clone().unwrap_or_default()),
        ),
        (true, Some(false)) => ("warn", "rejected by the site: log in again".to_owned()),
        (true, None) => ("muted", "stored".to_owned()),
    };
    view! { <Badge class=class text=text /> }
}

#[component]
fn SessionRow(info: AccountInfo) -> impl IntoView {
    let ctx = Ctx::get();
    let account = info.name.clone();
    let status = RwSignal::new(None::<Result<SessionStatus, ApiError>>);
    let login = RwSignal::new(info.login.clone().unwrap_or_default());
    let password = RwSignal::new(String::new());
    let code = RwSignal::new(String::new());
    let needs_code = RwSignal::new(false);
    let busy = RwSignal::new(false);
    let check_account = account.clone();
    let check = move || {
        let account = check_account.clone();
        spawn_local(async move {
            status.set(Some(Api.session(&account).await));
        });
    };
    if info.session_opt_in {
        check();
    }
    let login_account = account.clone();
    let submit = move |ev: leptos::ev::SubmitEvent| {
        ev.prevent_default();
        let account = login_account.clone();
        let request = LoginRequest {
            login: Some(login.get_untracked()).filter(|l| !l.is_empty()),
            password: password.get_untracked(),
            code: Some(code.get_untracked()).filter(|c| !c.is_empty()),
        };
        busy.set(true);
        spawn_local(async move {
            let result = Api.login(&account, &request).await;
            // The password leaves the page's state whatever happened.
            password.set(String::new());
            if matches!(&result, Err(e) if e.kind == ErrorKind::TwoFactorRequired) {
                needs_code.set(true);
            } else {
                code.set(String::new());
                needs_code.set(false);
            }
            status.set(Some(result));
            busy.set(false);
        });
    };
    let logout_account = account.clone();
    let logout = move |_| {
        let account = logout_account.clone();
        busy.set(true);
        spawn_local(async move {
            status.set(Some(Api.logout(&account).await));
            busy.set(false);
        });
    };
    let writable = move || !ctx.read_only();
    view! {
        <section class="card">
            <div class="card-head">
                <h2>{account.clone()}</h2>
                {if info.session_opt_in {
                    view! { <Badge class="ok" text="opted in" /> }.into_any()
                } else {
                    view! { <Badge class="muted" text="not opted in" /> }.into_any()
                }}
            </div>
            {if !info.session_opt_in {
                view! {
                    <p class="muted">
                        "Session-only actions (crystal purchases, git clone and checkout) need "
                        <code>"session = true"</code>
                        " under "
                        <code>{format!("[accounts.{}]", info.name)}</code>
                        " in the config."
                    </p>
                }
                    .into_any()
            } else {
                view! {
                    <p>
                        {move || match status.get() {
                            None => view! { <span class="muted">"checking…"</span> }.into_any(),
                            Some(Ok(s)) => state_badge(&s).into_any(),
                            Some(Err(error)) => view! { <ErrorBox error /> }.into_any(),
                        }}
                    </p>
                    <Show when=writable>
                        <form class="login" on:submit=submit.clone()>
                            <label class="field">
                                "Login "
                                <input
                                    type="text"
                                    autocomplete="username"
                                    prop:value=move || login.get()
                                    on:input=move |ev| login.set(event_target_value(&ev))
                                />
                            </label>
                            <label class="field">
                                "Password "
                                <input
                                    type="password"
                                    autocomplete="current-password"
                                    prop:value=move || password.get()
                                    on:input=move |ev| password.set(event_target_value(&ev))
                                />
                            </label>
                            <Show when=move || needs_code.get()>
                                <label class="field">
                                    "Two-factor code "
                                    <input
                                        type="text"
                                        inputmode="numeric"
                                        autocomplete="one-time-code"
                                        prop:value=move || code.get()
                                        on:input=move |ev| code.set(event_target_value(&ev))
                                    />
                                </label>
                            </Show>
                            <button
                                type="submit"
                                class="primary"
                                disabled=move || busy.get() || password.with(String::is_empty)
                            >
                                "Log in"
                            </button>
                            <button type="button" disabled=move || busy.get() on:click=logout.clone()>
                                "Log out"
                            </button>
                        </form>
                    </Show>
                }
                    .into_any()
            }}
        </section>
    }
}

/// Every account's session.
#[component]
pub fn SessionsPage() -> impl IntoView {
    let ctx = Ctx::get();
    let accounts = ctx
        .status
        .with_untracked(|s| s.as_ref().map(|s| s.accounts.clone()).unwrap_or_default());
    view! {
        <div class="page-head">
            <h1>"Sessions"</h1>
        </div>
        <p class="muted">
            "The password is sent to this local server only, which hands it to Leek Wars once (farmer/login-token) and forgets it; the session token goes to the OS keyring and never reaches this page."
        </p>
        <div class="grid">
            {accounts.into_iter().map(|info| view! { <SessionRow info /> }).collect_view()}
        </div>
    }
}
