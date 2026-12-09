//! Routes of the daily automation: an account's day (fights left, registrations), the
//! garden's opponents, routines (list, past runs, dry-run preview, run). Garden fights and
//! registrations themselves are plans (`POST /api/plans`).

use axum::Json;
use axum::Router;
use axum::extract::{Path, Query, State};
use axum::routing::{get, post};
use manager_core::FightTarget;
use manager_core::routine::RunOptions;
use manager_protocol as proto;
use serde::Deserialize;

use crate::AppState;
use crate::api::{ApiResult, dto};
use crate::error::Failure;

pub(crate) fn routes() -> Router<AppState> {
    Router::new()
        .route("/api/accounts/{account}/daily", get(daily))
        .route("/api/accounts/{account}/opponents", get(opponents))
        .route(
            "/api/accounts/{account}/leeks/{leek}/optimize",
            post(optimize),
        )
        .route(proto::routes::ROUTINES, get(routines))
        .route("/api/routines/runs", get(runs))
        .route("/api/routines/{name}/run", post(run))
}

async fn daily(
    State(s): State<AppState>,
    Path(account): Path<String>,
) -> ApiResult<proto::DailyStatus> {
    Ok(Json(dto(&s.manager.daily_status(&account).await?)?))
}

#[derive(Deserialize)]
struct OpponentsQuery {
    kind: String,
    id: Option<u64>,
}

async fn opponents(
    State(s): State<AppState>,
    Path(account): Path<String>,
    Query(q): Query<OpponentsQuery>,
) -> ApiResult<Vec<proto::Opponent>> {
    let target = match (q.kind.as_str(), q.id) {
        ("solo", Some(leek)) => FightTarget::Solo { leek },
        ("farmer", _) => FightTarget::Farmer,
        ("team", Some(composition)) => FightTarget::Team { composition },
        _ => {
            return Err(Failure::bad_request(
                "kind: solo (with a leek id), farmer, or team (with a composition id)",
            ));
        }
    };
    Ok(Json(dto(&s
        .manager
        .garden_opponents(&account, &target)
        .await?)?))
}

/// Re-optimises a leek with the installed planner (fights on this machine: minutes) and
/// plans what it finds, as `lw loadout optimize`.
async fn optimize(
    State(s): State<AppState>,
    Path((account, leek)): Path<(String, u64)>,
    Json(body): Json<proto::OptimizeRequest>,
) -> ApiResult<proto::Optimization> {
    let tier = body
        .tier
        .as_deref()
        .map(str::parse::<manager_core::OptimizeTier>)
        .transpose()
        .map_err(Failure::bad_request)?;
    Ok(Json(dto(&s
        .manager
        .optimize_leek(&account, leek, tier, body.dry_run)
        .await?)?))
}

async fn routines(State(s): State<AppState>) -> ApiResult<Vec<proto::RoutineInfo>> {
    Ok(Json(dto(&s.manager.routines()?)?))
}

#[derive(Deserialize)]
struct RunsQuery {
    routine: Option<String>,
    limit: Option<u32>,
}

async fn runs(
    State(s): State<AppState>,
    Query(q): Query<RunsQuery>,
) -> ApiResult<Vec<proto::RoutineReport>> {
    let limit = q.limit.unwrap_or(10).min(100);
    Ok(Json(dto(&s
        .manager
        .routine_runs(q.routine.as_deref(), limit)?)?))
}

/// Runs a routine (or previews it with `dry_run`). Plans a pre-approval does not cover stay
/// pending for the Plans page, as with `lw routine run`.
async fn run(
    State(s): State<AppState>,
    Path(name): Path<String>,
    Json(options): Json<proto::RunOptions>,
) -> ApiResult<proto::RoutineReport> {
    let options: RunOptions = dto(&options)?;
    Ok(Json(dto(&s.manager.run_routine(&name, options).await?)?))
}
