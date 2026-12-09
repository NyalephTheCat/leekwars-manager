//! The JSON API: one handler per route of [`manager_protocol::routes`], each a call on the
//! [`Manager`](manager_core::Manager) whose value is sent as the protocol type of the same
//! shape.

use axum::Json;
use axum::Router;
use axum::extract::{Path, Query, State};
use axum::routing::{get, post};
use manager_core::Zeroizing;
use manager_protocol as proto;
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::AppState;
use crate::error::Failure;
use crate::security;

pub(crate) type ApiResult<T> = Result<Json<T>, Failure>;

/// A core value as the protocol type of the same shape (they are checked to match).
pub(crate) fn dto<A: Serialize, B: DeserializeOwned>(value: &A) -> Result<B, Failure> {
    serde_json::to_value(value)
        .and_then(serde_json::from_value)
        .map_err(|e| Failure::internal(format!("protocol mismatch: {e}")))
}

/// The routes (paths from [`manager_protocol::routes`]).
pub(crate) fn routes() -> Router<AppState> {
    Router::new()
        .route(proto::routes::EXCHANGE, post(exchange))
        .route(proto::routes::STATUS, get(status))
        .route(proto::routes::DASHBOARD, get(dashboard))
        .route("/api/accounts/{account}/summary", get(summary))
        .route("/api/accounts/{account}/leeks/{leek}", get(leek))
        .route("/api/accounts/{account}/loadouts", get(loadouts))
        .route("/api/accounts/{account}/inventory", get(inventory))
        .route("/api/accounts/{account}/market", get(market))
        .route("/api/accounts/{account}/forge", get(forge))
        .route("/api/accounts/{account}/forge/preview", post(forge_preview))
        .route("/api/accounts/{account}/fights", get(fights))
        .route("/api/accounts/{account}/session", get(session_status))
        .route("/api/accounts/{account}/session/login", post(session_login))
        .route(
            "/api/accounts/{account}/session/logout",
            post(session_logout),
        )
        .route(proto::routes::AI_STATUS, get(ai_status))
        .route(proto::routes::HARVEST, post(harvest))
        .route(proto::routes::PLANS, get(plans).post(create_plan))
        .route("/api/plans/{id}", get(plan))
        .route("/api/plans/{id}/confirm", post(confirm))
        .route("/api/plans/{id}/discard", post(discard))
        .route(proto::routes::HISTORY, get(history))
        .merge(crate::daily::routes())
        .merge(crate::share::routes())
}

/// Exchanges the one-time launch token for the API key (once per server run).
async fn exchange(
    State(s): State<AppState>,
    Json(body): Json<proto::ExchangeRequest>,
) -> ApiResult<proto::ExchangeResponse> {
    let key = s.keys.exchange(&body.token).ok_or_else(|| {
        Failure::unauthorized(
            "this launch link is invalid or was already used: restart `lw serve` for a new one",
        )
    })?;
    security::remove_launch_file(&s);
    Ok(Json(proto::ExchangeResponse { key }))
}

async fn status(State(s): State<AppState>) -> ApiResult<proto::ServerStatus> {
    let m = &s.manager;
    let c = m.config();
    Ok(Json(proto::ServerStatus {
        version: env!("CARGO_PKG_VERSION").to_owned(),
        read_only: m.is_read_only(),
        builds: manager_core::LAB,
        accounts: dto(&m.accounts())?,
        ai_folder: c.workspace.ai_folder.clone(),
        ai_dir: c.workspace.ai_dir.is_some(),
        fights_dir: c.workspace.fights_dir.is_some(),
        max_break_percent: c.forge.max_break_percent,
        now: m.now(),
    }))
}

/// Every account: summary and AI health; an account that fails shows its error.
async fn dashboard(State(s): State<AppState>) -> ApiResult<proto::Dashboard> {
    let m = &s.manager;
    let folder = m.config().workspace.ai_folder.clone();
    let mut accounts = Vec::new();
    for info in m.accounts() {
        let mut entry = proto::DashboardAccount {
            info: dto(&info)?,
            summary: None,
            health: None,
            error: None,
        };
        if !info.has_key && !info.session_opt_in {
            entry.error = Some("no API key".into());
            accounts.push(entry);
            continue;
        }
        match m.account_summary(&info.name).await {
            Ok(summary) => entry.summary = Some(dto(&summary)?),
            Err(e) => entry.error = Some(e.to_string()),
        }
        if let (Some(folder), None) = (&folder, &entry.error) {
            match m.ai_health(&info.name, folder).await {
                Ok(health) => entry.health = Some(dto(&health)?),
                Err(e) => entry.error = Some(e.to_string()),
            }
        }
        accounts.push(entry);
    }
    Ok(Json(proto::Dashboard {
        read_only: m.is_read_only(),
        ai_folder: folder,
        accounts,
    }))
}

async fn summary(
    State(s): State<AppState>,
    Path(account): Path<String>,
) -> ApiResult<proto::AccountSummary> {
    Ok(Json(dto(&s.manager.account_summary(&account).await?)?))
}

async fn leek(
    State(s): State<AppState>,
    Path((account, leek)): Path<(String, String)>,
) -> ApiResult<proto::LeekDetail> {
    Ok(Json(dto(&s.manager.leek_detail(&account, &leek).await?)?))
}

async fn loadouts(
    State(s): State<AppState>,
    Path(account): Path<String>,
) -> ApiResult<Vec<proto::SavedLoadoutLine>> {
    Ok(Json(dto(&s.manager.saved_loadouts(&account).await?)?))
}

#[derive(Deserialize)]
struct InventoryQuery {
    #[serde(default)]
    equipped: bool,
}

async fn inventory(
    State(s): State<AppState>,
    Path(account): Path<String>,
    Query(q): Query<InventoryQuery>,
) -> ApiResult<proto::InventoryReport> {
    Ok(Json(dto(&s
        .manager
        .inventory(&account, q.equipped)
        .await?)?))
}

#[derive(Deserialize)]
struct MarketQuery {
    search: Option<String>,
}

async fn market(
    State(s): State<AppState>,
    Path(account): Path<String>,
    Query(q): Query<MarketQuery>,
) -> ApiResult<Vec<proto::MarketLine>> {
    let search = q.search.filter(|s| !s.is_empty());
    Ok(Json(dto(&s
        .manager
        .market(&account, search.as_deref())
        .await?)?))
}

async fn forge(
    State(s): State<AppState>,
    Path(account): Path<String>,
) -> ApiResult<proto::ForgeCatalog> {
    Ok(Json(dto(&s.manager.forge_catalog(&account).await?)?))
}

async fn forge_preview(
    State(s): State<AppState>,
    Path(account): Path<String>,
    Json(body): Json<proto::ForgePreviewRequest>,
) -> ApiResult<proto::ForgePreview> {
    let preview = s
        .manager
        .forge_preview(&account, body.component, &body.alterations)
        .await?;
    Ok(Json(dto(&preview)?))
}

#[derive(Deserialize)]
struct LimitQuery {
    limit: Option<usize>,
}

async fn fights(
    State(s): State<AppState>,
    Path(account): Path<String>,
    Query(q): Query<LimitQuery>,
) -> ApiResult<Vec<proto::FightLine>> {
    let limit = q.limit.unwrap_or(30).min(500);
    Ok(Json(dto(&s
        .manager
        .recent_fights(&account, limit)
        .await?)?))
}

async fn session_status(
    State(s): State<AppState>,
    Path(account): Path<String>,
) -> ApiResult<proto::SessionStatus> {
    Ok(Json(dto(&s.manager.session_status(&account).await?)?))
}

/// The login body as the server reads it: the password (and code) zeroized when dropped.
#[derive(Deserialize)]
struct Login {
    #[serde(default)]
    login: Option<String>,
    password: Zeroizing<String>,
    #[serde(default)]
    code: Option<Zeroizing<String>>,
}

async fn session_login(
    State(s): State<AppState>,
    Path(account): Path<String>,
    Json(body): Json<Login>,
) -> ApiResult<proto::SessionStatus> {
    if body.password.is_empty() {
        return Err(Failure::bad_request("no password"));
    }
    let code = body
        .code
        .as_ref()
        .map(|c| c.as_str())
        .filter(|c| !c.is_empty());
    let status = s
        .manager
        .session_login(&account, body.login.as_deref(), body.password.clone(), code)
        .await?;
    Ok(Json(dto(&status)?))
}

async fn session_logout(
    State(s): State<AppState>,
    Path(account): Path<String>,
) -> ApiResult<proto::SessionStatus> {
    Ok(Json(dto(&s.manager.session_logout(&account).await?)?))
}

#[derive(Deserialize)]
struct FolderQuery {
    folder: Option<String>,
}

/// The accounts' AI folder against the configured local tree (`[workspace] ai_dir`; the
/// browser cannot choose another directory).
async fn ai_status(
    State(s): State<AppState>,
    Query(q): Query<FolderQuery>,
) -> ApiResult<Vec<proto::AiStatus>> {
    let m = &s.manager;
    let workspace = &m.config().workspace;
    let folder = q
        .folder
        .filter(|f| !f.is_empty())
        .or_else(|| workspace.ai_folder.clone())
        .ok_or_else(|| Failure::bad_request("no folder: set [workspace] ai_folder"))?;
    let dir = workspace.ai_dir.clone().ok_or_else(|| {
        Failure::from(manager_core::Error::Config(
            "no local tree: set [workspace] ai_dir".into(),
        ))
    })?;
    let status = m.ai_status(&m.account_names(), &folder, &dir).await?;
    Ok(Json(dto(&status)?))
}

/// Harvests fights into the configured corpus (a local write; counts only when read-only).
async fn harvest(
    State(s): State<AppState>,
    Json(body): Json<proto::HarvestRequest>,
) -> ApiResult<proto::HarvestReport> {
    let m = &s.manager;
    let accounts = if body.accounts.is_empty() {
        m.account_names()
    } else {
        body.accounts.iter().map(|a| a.to_lowercase()).collect()
    };
    let report = m
        .harvest_fights(&accounts, None, body.limit.min(5000))
        .await?;
    Ok(Json(dto(&report)?))
}

#[derive(Deserialize)]
struct PlansQuery {
    #[serde(default)]
    all: bool,
}

async fn plans(
    State(s): State<AppState>,
    Query(q): Query<PlansQuery>,
) -> ApiResult<Vec<proto::Plan>> {
    Ok(Json(dto(&s.manager.plans(q.all)?)?))
}

/// Plans a request (stored as pending; a dry run when read-only). A pre-approval may run it
/// at once, as with `lw`.
async fn create_plan(
    State(s): State<AppState>,
    Json(request): Json<proto::Request>,
) -> ApiResult<proto::Submitted> {
    let request: manager_core::Request = dto(&request)?;
    Ok(Json(dto(&s.manager.submit(request).await?)?))
}

async fn plan(State(s): State<AppState>, Path(id): Path<String>) -> ApiResult<proto::Plan> {
    Ok(Json(dto(&s.manager.plan_by_id(&id)?)?))
}

async fn confirm(State(s): State<AppState>, Path(id): Path<String>) -> ApiResult<proto::Outcome> {
    Ok(Json(dto(&s.manager.confirm(&id).await?)?))
}

async fn discard(State(s): State<AppState>, Path(id): Path<String>) -> ApiResult<Value> {
    s.manager.discard(&id)?;
    Ok(Json(json!({})))
}

async fn history(
    State(s): State<AppState>,
    Query(q): Query<LimitQuery>,
) -> ApiResult<Vec<proto::LogEntry>> {
    let limit = q.limit.unwrap_or(50).min(1000) as u32;
    Ok(Json(dto(&s.manager.history(limit)?)?))
}
