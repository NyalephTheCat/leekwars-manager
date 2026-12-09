//! Fight reproduction routes: the official test fight a `fight.reproduce` plan ran, and its
//! comparison with the source (reads only; the plan itself goes through `/api/plans`).

use std::time::Duration;

use axum::Json;
use axum::Router;
use axum::extract::{Path, Query, State};
use axum::routing::get;
use manager_protocol as proto;
use serde::Deserialize;

use crate::AppState;
use crate::api::{ApiResult, dto};

/// Longest wait for the site to finish a test fight.
const MAX_WAIT_SECONDS: u64 = 60;

pub(crate) fn routes() -> Router<AppState> {
    Router::new().route("/api/reproductions/{id}", get(reproduction))
}

#[derive(Deserialize)]
struct WaitQuery {
    #[serde(default)]
    wait: u64,
}

async fn reproduction(
    State(s): State<AppState>,
    Path(id): Path<String>,
    Query(q): Query<WaitQuery>,
) -> ApiResult<proto::ReproductionResult> {
    let wait = Duration::from_secs(q.wait.min(MAX_WAIT_SECONDS));
    Ok(Json(dto(&s
        .manager
        .reproduction_result(&id, wait)
        .await?)?))
}
