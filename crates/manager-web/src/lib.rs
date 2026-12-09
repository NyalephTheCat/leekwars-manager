//! Web frontend of the Leek Wars account manager (unofficial).
//!
//! A Leptos client-side app served by `manager-server` on 127.0.0.1. It holds no logic of
//! its own: every page reads the API ([`api::Api`]) and every account write is a plan the
//! server computes, shown in full (calls, diff, risks, expiry, hash) and confirmed or
//! discarded here. It never sees a credential.
//!
//! Pages: accounts dashboard, leek detail, plans and history, AI sync, inventory and market,
//! forge, fights, sessions, routines (with garden and registration controls on the account
//! cards and the leek page). Keyboard: `1`–`8` switch pages, `t` toggles the theme, `Esc`
//! closes the plan overlay.
//!
//! Built for `wasm32-unknown-unknown` (see `just web`); it also compiles natively so the
//! workspace's checks and the pure helpers' tests run everywhere.
//!
//! Unofficial: not affiliated with Leek Wars.

pub mod api;
pub mod components;
pub mod format;
pub mod pages;

use leptos::ev;
use leptos::prelude::*;
use leptos::task::spawn_local;
use leptos_router::components::{A, Route, Router, Routes};
use leptos_router::hooks::use_navigate;
use leptos_router::{NavigateOptions, path};
use manager_protocol::ApiError;

use crate::api::Api;
use crate::components::{Ctx, ErrorBox, Loading, ProposalOverlay};

/// Entry point in the browser.
#[wasm_bindgen::prelude::wasm_bindgen(start)]
pub fn start() {
    leptos::mount::mount_to_body(App);
}

/// The pages of the navigation bar, with their keyboard shortcut.
const PAGES: [(&str, &str, &str); 8] = [
    ("/", "Accounts", "1"),
    ("/plans", "Plans", "2"),
    ("/ai", "AI sync", "3"),
    ("/market", "Inventory & market", "4"),
    ("/forge", "Forge", "5"),
    ("/fights", "Fights", "6"),
    ("/sessions", "Sessions", "7"),
    ("/routines", "Routines", "8"),
];

#[derive(Clone, Debug, PartialEq)]
enum Connection {
    Connecting,
    Ready,
    Lost(ApiError),
}

const THEME_STORAGE: &str = "lw-theme";

fn current_theme() -> String {
    web_sys::window()
        .and_then(|w| w.document())
        .and_then(|d| d.document_element())
        .and_then(|e| e.get_attribute("data-theme"))
        .unwrap_or_else(|| {
            let dark = web_sys::window()
                .and_then(|w| w.match_media("(prefers-color-scheme: dark)").ok().flatten())
                .is_some_and(|m| m.matches());
            if dark { "dark" } else { "light" }.to_owned()
        })
}

fn toggle_theme() {
    let next = if current_theme() == "dark" {
        "light"
    } else {
        "dark"
    };
    if let Some(root) = web_sys::window()
        .and_then(|w| w.document())
        .and_then(|d| d.document_element())
    {
        let _ = root.set_attribute("data-theme", next);
    }
    if let Some(storage) = web_sys::window().and_then(|w| w.local_storage().ok().flatten()) {
        let _ = storage.set_item(THEME_STORAGE, next);
    }
}

fn typing_in_a_field(ev: &web_sys::KeyboardEvent) -> bool {
    use wasm_bindgen::JsCast;
    ev.target()
        .and_then(|t| t.dyn_into::<web_sys::Element>().ok())
        .is_some_and(|e| {
            matches!(e.tag_name().as_str(), "INPUT" | "TEXTAREA" | "SELECT")
                || e.get_attribute("contenteditable").is_some()
        })
}

/// Keyboard shortcuts (inside the router: they navigate).
#[component]
fn Shortcuts() -> impl IntoView {
    let ctx = Ctx::get();
    let navigate = use_navigate();
    let handle = window_event_listener(ev::keydown, move |ev| {
        if ev.key() == "Escape" {
            ctx.proposal.set(None);
            return;
        }
        if ev.ctrl_key() || ev.alt_key() || ev.meta_key() || typing_in_a_field(&ev) {
            return;
        }
        let key = ev.key();
        if key == "t" {
            toggle_theme();
        } else if let Some((href, _, _)) = PAGES.iter().find(|(_, _, k)| *k == key) {
            navigate(href, NavigateOptions::default());
        }
    });
    on_cleanup(move || handle.remove());
}

/// The application.
#[component]
pub fn App() -> impl IntoView {
    let ctx = Ctx {
        status: RwSignal::new(None),
        account: RwSignal::new(String::new()),
        proposal: RwSignal::new(None),
    };
    provide_context(ctx);
    let connection = RwSignal::new(Connection::Connecting);
    Api::on_unauthorized(move |message| {
        connection.set(Connection::Lost(ApiError {
            kind: manager_protocol::ErrorKind::Unauthorized,
            message,
        }));
    });
    spawn_local(async move {
        match Api.connect().await {
            Ok(status) => {
                let first = status
                    .accounts
                    .iter()
                    .find(|a| a.has_key)
                    .map(|a| a.name.clone())
                    .unwrap_or_default();
                ctx.account.set(first);
                ctx.status.set(Some(status));
                connection.set(Connection::Ready);
            }
            Err(e) => connection.set(Connection::Lost(e)),
        }
    });
    let ready = move || connection.get() == Connection::Ready;
    view! {
        <Router>
            <a class="skip" href="#main">
                "Skip to content"
            </a>
            <header class="top">
                <span class="brand">"leekwars-manager"</span>
                <nav aria-label="Pages">
                    {PAGES
                        .iter()
                        .map(|(href, label, key)| {
                            view! {
                                <A href=*href attr:aria-keyshortcuts=*key attr:title=format!("{label} ({key})")>
                                    {*label}
                                </A>
                            }
                        })
                        .collect_view()}
                </nav>
                <span class="spacer"></span>
                {move || {
                    ctx.read_only()
                        .then(|| {
                            view! {
                                <span class="badge read-only" title="Plans are dry runs; nothing can be confirmed">
                                    "read-only"
                                </span>
                            }
                        })
                }}
                <button class="theme" on:click=move |_| toggle_theme() title="Toggle theme (t)">
                    "Theme"
                </button>
            </header>
            <main id="main" tabindex="-1">
                {move || match connection.get() {
                    Connection::Connecting => view! { <Loading /> }.into_any(),
                    Connection::Lost(error) => {
                        view! {
                            <section class="card">
                                <h1>"Not connected"</h1>
                                <ErrorBox error />
                                <p>
                                    "Each run of " <code>"lw serve"</code>
                                    " prints a one-time link; open it to connect this tab. Links work once, and a restart of the server ends every connection."
                                </p>
                            </section>
                        }
                            .into_any()
                    }
                    Connection::Ready => view! { <span></span> }.into_any(),
                }}
                <Show when=ready>
                    <Shortcuts />
                    <Routes fallback=|| view! { <p>"No such page."</p> }>
                        <Route path=path!("/") view=pages::dashboard::Dashboard />
                        <Route path=path!("/leek/:account/:leek") view=pages::leek::LeekPage />
                        <Route path=path!("/plans") view=pages::plans::PlansPage />
                        <Route path=path!("/ai") view=pages::ai::AiPage />
                        <Route path=path!("/market") view=pages::market::MarketPage />
                        <Route path=path!("/forge") view=pages::forge::ForgePage />
                        <Route path=path!("/fights") view=pages::fights::FightsPage />
                        <Route path=path!("/sessions") view=pages::sessions::SessionsPage />
                        <Route path=path!("/routines") view=pages::routines::RoutinesPage />
                    </Routes>
                    <ProposalOverlay />
                </Show>
            </main>
        </Router>
    }
}
