//! API errors: the core's errors as HTTP statuses and [`ApiError`] bodies (never a token:
//! the core's errors hold none).

use axum::Json;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use manager_core::Error as CoreError;
use manager_protocol::{ApiError, ErrorKind};

/// An error answer.
#[derive(Debug)]
pub(crate) struct Failure {
    status: StatusCode,
    body: ApiError,
}

impl Failure {
    pub(crate) fn new(status: StatusCode, kind: ErrorKind, message: impl Into<String>) -> Self {
        Failure {
            status,
            body: ApiError {
                kind,
                message: message.into(),
            },
        }
    }

    pub(crate) fn bad_request(message: impl Into<String>) -> Self {
        Failure::new(StatusCode::BAD_REQUEST, ErrorKind::BadRequest, message)
    }

    pub(crate) fn not_found(message: impl Into<String>) -> Self {
        Failure::new(StatusCode::NOT_FOUND, ErrorKind::NotFound, message)
    }

    pub(crate) fn internal(message: impl Into<String>) -> Self {
        Failure::new(
            StatusCode::INTERNAL_SERVER_ERROR,
            ErrorKind::Internal,
            message,
        )
    }

    pub(crate) fn unauthorized(message: impl Into<String>) -> Self {
        Failure::new(StatusCode::UNAUTHORIZED, ErrorKind::Unauthorized, message)
    }
}

impl From<CoreError> for Failure {
    fn from(e: CoreError) -> Self {
        let (status, kind) = match &e {
            CoreError::UnknownAccount(_)
            | CoreError::UnknownLeek { .. }
            | CoreError::UnknownPlan(_) => (StatusCode::NOT_FOUND, ErrorKind::NotFound),
            CoreError::ReadOnly(_) => (StatusCode::FORBIDDEN, ErrorKind::ReadOnly),
            CoreError::PlanExpired(_)
            | CoreError::PlanNotPending { .. }
            | CoreError::PlanStale { .. } => (StatusCode::CONFLICT, ErrorKind::Conflict),
            CoreError::TwoFactorRequired => (
                StatusCode::UNPROCESSABLE_ENTITY,
                ErrorKind::TwoFactorRequired,
            ),
            CoreError::Refused(_)
            | CoreError::NeedsScope { .. }
            | CoreError::NoKey(_)
            | CoreError::NoSession(_)
            | CoreError::Build(_)
            | CoreError::FeatureDisabled { .. }
            | CoreError::Config(_) => (StatusCode::UNPROCESSABLE_ENTITY, ErrorKind::Refused),
            CoreError::Api(_) => (StatusCode::BAD_GATEWAY, ErrorKind::Upstream),
            _ => (StatusCode::INTERNAL_SERVER_ERROR, ErrorKind::Internal),
        };
        Failure::new(status, kind, e.to_string())
    }
}

impl IntoResponse for Failure {
    fn into_response(self) -> Response {
        (self.status, Json(self.body)).into_response()
    }
}
