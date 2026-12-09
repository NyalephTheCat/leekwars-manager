//! Talking to the manager: a [`Transport`] moves requests (HTTP `fetch` in the browser;
//! a desktop shell can install one over its own IPC), and [`Api`] gives the typed calls of
//! [`manager_protocol::routes`].
//!
//! The API key lives here (and in the tab's `localStorage`, scoped to this origin); it is
//! obtained once by exchanging the launch token of the launch URL's fragment.

use std::cell::RefCell;
use std::future::Future;
use std::pin::Pin;
use std::rc::Rc;

use manager_protocol::{self as proto, ApiError, ErrorKind, routes};
use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::Value;

/// A boxed future (the browser's futures are not `Send`).
pub type LocalFuture<T> = Pin<Box<dyn Future<Output = T>>>;

/// An answer: HTTP status and body.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Reply {
    /// Status code.
    pub status: u16,
    /// Body text.
    pub body: String,
}

/// Moves one API request to the manager and back.
pub trait Transport {
    /// Sends `method path` with a JSON body and the API key; the error is a transport
    /// failure (no answer), not an HTTP error status.
    fn send(
        &self,
        method: &'static str,
        path: &str,
        body: Option<String>,
        key: Option<String>,
    ) -> LocalFuture<Result<Reply, String>>;
}

/// The browser's `fetch`, same origin.
#[derive(Clone, Copy, Debug, Default)]
pub struct HttpTransport;

impl Transport for HttpTransport {
    fn send(
        &self,
        method: &'static str,
        path: &str,
        body: Option<String>,
        key: Option<String>,
    ) -> LocalFuture<Result<Reply, String>> {
        let path = path.to_owned();
        Box::pin(async move { fetch(method, &path, body, key).await })
    }
}

fn js_error(e: wasm_bindgen::JsValue) -> String {
    e.as_string().unwrap_or_else(|| format!("{e:?}"))
}

async fn fetch(
    method: &str,
    path: &str,
    body: Option<String>,
    key: Option<String>,
) -> Result<Reply, String> {
    use wasm_bindgen::JsCast;
    let window = web_sys::window().ok_or("no window")?;
    let init = web_sys::RequestInit::new();
    init.set_method(method);
    init.set_credentials(web_sys::RequestCredentials::SameOrigin);
    let headers = web_sys::Headers::new().map_err(js_error)?;
    headers
        .set("accept", "application/json")
        .map_err(js_error)?;
    if let Some(key) = key {
        headers.set(proto::KEY_HEADER, &key).map_err(js_error)?;
    }
    if let Some(body) = body {
        headers
            .set("content-type", "application/json")
            .map_err(js_error)?;
        init.set_body(&wasm_bindgen::JsValue::from_str(&body));
    }
    init.set_headers(&headers);
    let request = web_sys::Request::new_with_str_and_init(path, &init).map_err(js_error)?;
    let answer = wasm_bindgen_futures::JsFuture::from(window.fetch_with_request(&request))
        .await
        .map_err(js_error)?;
    let response: web_sys::Response = answer.dyn_into().map_err(js_error)?;
    let text = wasm_bindgen_futures::JsFuture::from(response.text().map_err(js_error)?)
        .await
        .map_err(js_error)?;
    Ok(Reply {
        status: response.status(),
        body: text.as_string().unwrap_or_default(),
    })
}

/// What to do when the server refuses the key.
type UnauthorizedHandler = Rc<dyn Fn(String)>;

thread_local! {
    static TRANSPORT: RefCell<Rc<dyn Transport>> = RefCell::new(Rc::new(HttpTransport));
    static KEY: RefCell<Option<String>> = const { RefCell::new(None) };
    static ON_UNAUTHORIZED: RefCell<Option<UnauthorizedHandler>> = const { RefCell::new(None) };
}

const KEY_STORAGE: &str = "lw-key";

fn storage() -> Option<web_sys::Storage> {
    web_sys::window()?.local_storage().ok()?
}

/// Typed calls to the manager's API. A handle: copy it anywhere.
#[derive(Clone, Copy, Debug, Default)]
pub struct Api;

impl Api {
    /// Uses another transport (e.g. a desktop shell's IPC).
    pub fn install(transport: Rc<dyn Transport>) {
        TRANSPORT.with(|t| *t.borrow_mut() = transport);
    }

    /// Called with a message when the server refuses the key (server restarted, link
    /// opened elsewhere).
    pub fn on_unauthorized(callback: impl Fn(String) + 'static) {
        ON_UNAUTHORIZED.with(|c| *c.borrow_mut() = Some(Rc::new(callback)));
    }

    fn key() -> Option<String> {
        KEY.with(|k| k.borrow().clone())
    }

    fn set_key(key: Option<String>) {
        if let Some(s) = storage() {
            let _ = match &key {
                Some(k) => s.set_item(KEY_STORAGE, k),
                None => s.remove_item(KEY_STORAGE),
            };
        }
        KEY.with(|k| *k.borrow_mut() = key);
    }

    /// Connects: exchanges the launch token of the URL fragment if there is one (then
    /// removes it from the address bar), else reuses the key kept by this origin; then
    /// reads the server's status.
    pub async fn connect(self) -> Result<proto::ServerStatus, ApiError> {
        if let Some(token) = launch_token() {
            forget_fragment();
            let answer: proto::ExchangeResponse = self
                .call(
                    "POST",
                    routes::EXCHANGE,
                    Some(&proto::ExchangeRequest { token }),
                )
                .await?;
            Api::set_key(Some(answer.key));
        } else if Api::key().is_none() {
            let stored = storage().and_then(|s| s.get_item(KEY_STORAGE).ok().flatten());
            match stored {
                Some(k) => KEY.with(|key| *key.borrow_mut() = Some(k)),
                None => {
                    return Err(ApiError {
                        kind: ErrorKind::Unauthorized,
                        message: "not connected: open the one-time link `lw serve` printed".into(),
                    });
                }
            }
        }
        self.get(routes::STATUS).await
    }

    async fn call<B: Serialize, T: DeserializeOwned>(
        self,
        method: &'static str,
        path: &str,
        body: Option<&B>,
    ) -> Result<T, ApiError> {
        let body = body
            .map(serde_json::to_string)
            .transpose()
            .map_err(|e| internal(e.to_string()))?;
        let transport = TRANSPORT.with(|t| Rc::clone(&t.borrow()));
        let reply = transport
            .send(method, path, body, Api::key())
            .await
            .map_err(|e| ApiError {
                kind: ErrorKind::Upstream,
                message: format!(
                    "the manager's server does not answer ({e}): is `lw serve` running?"
                ),
            })?;
        decode(&reply).inspect_err(|e| {
            if e.kind == ErrorKind::Unauthorized && path != routes::EXCHANGE {
                Api::set_key(None);
                let callback = ON_UNAUTHORIZED.with(|c| c.borrow().clone());
                if let Some(cb) = callback {
                    cb(e.message.clone());
                }
            }
        })
    }

    /// `GET path`.
    pub async fn get<T: DeserializeOwned>(self, path: &str) -> Result<T, ApiError> {
        self.call::<(), T>("GET", path, None).await
    }

    /// `POST path` with a JSON body.
    pub async fn post<B: Serialize, T: DeserializeOwned>(
        self,
        path: &str,
        body: &B,
    ) -> Result<T, ApiError> {
        self.call("POST", path, Some(body)).await
    }

    /// The server's status.
    pub async fn status(self) -> Result<proto::ServerStatus, ApiError> {
        self.get(routes::STATUS).await
    }

    /// Every account at a glance.
    pub async fn dashboard(self) -> Result<proto::Dashboard, ApiError> {
        self.get(routes::DASHBOARD).await
    }

    /// A leek in detail.
    pub async fn leek(self, account: &str, leek: &str) -> Result<proto::LeekDetail, ApiError> {
        self.get(&format!(
            "/api/accounts/{}/leeks/{}",
            routes::encode(account),
            routes::encode(leek)
        ))
        .await
    }

    /// The loadouts saved on an account.
    pub async fn loadouts(self, account: &str) -> Result<Vec<proto::SavedLoadoutLine>, ApiError> {
        self.get(&routes::loadouts(account)).await
    }

    /// An account's inventory.
    pub async fn inventory(
        self,
        account: &str,
        equipped: bool,
    ) -> Result<proto::InventoryReport, ApiError> {
        self.get(&routes::inventory(account, equipped)).await
    }

    /// The market.
    pub async fn market(
        self,
        account: &str,
        search: &str,
    ) -> Result<Vec<proto::MarketLine>, ApiError> {
        self.get(&routes::market(account, Some(search))).await
    }

    /// The forge's components and alteration items.
    pub async fn forge(self, account: &str) -> Result<proto::ForgeCatalog, ApiError> {
        self.get(&routes::forge(account)).await
    }

    /// The server's preview of an alteration.
    pub async fn forge_preview(
        self,
        account: &str,
        request: &proto::ForgePreviewRequest,
    ) -> Result<proto::ForgePreview, ApiError> {
        self.post(&routes::forge_preview(account), request).await
    }

    /// Recent fights.
    pub async fn fights(
        self,
        account: &str,
        limit: usize,
    ) -> Result<Vec<proto::FightLine>, ApiError> {
        self.get(&routes::fights(account, limit)).await
    }

    /// Harvests fights into the configured corpus.
    pub async fn harvest(
        self,
        request: &proto::HarvestRequest,
    ) -> Result<proto::HarvestReport, ApiError> {
        self.post(routes::HARVEST, request).await
    }

    /// An account's session.
    pub async fn session(self, account: &str) -> Result<proto::SessionStatus, ApiError> {
        self.get(&routes::session(account)).await
    }

    /// Logs an account in (the password goes to the local server only).
    pub async fn login(
        self,
        account: &str,
        request: &proto::LoginRequest,
    ) -> Result<proto::SessionStatus, ApiError> {
        self.post(&routes::session_login(account), request).await
    }

    /// Logs an account out.
    pub async fn logout(self, account: &str) -> Result<proto::SessionStatus, ApiError> {
        self.post(&routes::session_logout(account), &Value::Null)
            .await
    }

    /// The accounts' AI folder against the configured local tree.
    pub async fn ai_status(self, folder: &str) -> Result<Vec<proto::AiStatus>, ApiError> {
        self.get(&routes::ai_status(Some(folder))).await
    }

    /// Plans (pending, or all).
    pub async fn plans(self, all: bool) -> Result<Vec<proto::Plan>, ApiError> {
        self.get(&routes::plans(all)).await
    }

    /// One plan.
    pub async fn plan(self, id: &str) -> Result<proto::Plan, ApiError> {
        self.get(&routes::plan(id)).await
    }

    /// Plans a request.
    pub async fn submit(self, request: &proto::Request) -> Result<proto::Submitted, ApiError> {
        self.post(routes::PLANS, request).await
    }

    /// Confirms a plan.
    pub async fn confirm(self, id: &str) -> Result<proto::Outcome, ApiError> {
        self.post(&routes::confirm(id), &Value::Null).await
    }

    /// Discards a plan.
    pub async fn discard(self, id: &str) -> Result<Value, ApiError> {
        self.post(&routes::discard(id), &Value::Null).await
    }

    /// The local log.
    pub async fn history(self, limit: u32) -> Result<Vec<proto::LogEntry>, ApiError> {
        self.get(&routes::history(limit)).await
    }
}

fn internal(message: String) -> ApiError {
    ApiError {
        kind: ErrorKind::Internal,
        message,
    }
}

/// An answer as a value or an [`ApiError`].
pub fn decode<T: DeserializeOwned>(reply: &Reply) -> Result<T, ApiError> {
    if (200..300).contains(&reply.status) {
        serde_json::from_str(&reply.body)
            .map_err(|e| internal(format!("unexpected answer from the server: {e}")))
    } else {
        Err(
            serde_json::from_str::<ApiError>(&reply.body).unwrap_or_else(|_| ApiError {
                kind: if reply.status == 401 {
                    ErrorKind::Unauthorized
                } else {
                    ErrorKind::Internal
                },
                message: format!("HTTP {}", reply.status),
            }),
        )
    }
}

/// The launch token in a URL fragment (`#launch=<token>`).
pub fn token_in_fragment(hash: &str) -> Option<String> {
    hash.trim_start_matches('#')
        .split('&')
        .filter_map(|pair| pair.split_once('='))
        .find(|(k, _)| *k == proto::LAUNCH_FRAGMENT)
        .map(|(_, v)| v.to_owned())
        .filter(|v| !v.is_empty())
}

fn launch_token() -> Option<String> {
    let hash = web_sys::window()?.location().hash().ok()?;
    token_in_fragment(&hash)
}

/// Removes the fragment from the address bar and the history entry.
fn forget_fragment() {
    if let Some(window) = web_sys::window() {
        let path = window.location().pathname().unwrap_or_else(|_| "/".into());
        if let Ok(history) = window.history() {
            let _ = history.replace_state_with_url(&wasm_bindgen::JsValue::NULL, "", Some(&path));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_launch_token() {
        assert_eq!(token_in_fragment("#launch=abc"), Some("abc".into()));
        assert_eq!(token_in_fragment("#x=1&launch=abc"), Some("abc".into()));
        assert_eq!(token_in_fragment("#launch="), None);
        assert_eq!(token_in_fragment(""), None);
    }

    #[test]
    fn decodes_answers_and_errors() {
        let ok: Value = decode(&Reply {
            status: 200,
            body: "{\"a\":1}".into(),
        })
        .unwrap();
        assert_eq!(ok["a"], 1);
        let e = decode::<Value>(&Reply {
            status: 409,
            body: "{\"kind\":\"conflict\",\"message\":\"stale\"}".into(),
        })
        .unwrap_err();
        assert_eq!(e.kind, ErrorKind::Conflict);
        let e = decode::<Value>(&Reply {
            status: 401,
            body: "nope".into(),
        })
        .unwrap_err();
        assert_eq!(e.kind, ErrorKind::Unauthorized);
    }
}
