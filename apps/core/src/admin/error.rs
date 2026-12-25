//! Error envelope for the admin API: `{"error":{"code","message"}}`. A
//! refusal a console must act on ([`AdminError::Refused`]) has its own code
//! and adds `details`.

use axum::{
    http::StatusCode,
    response::{IntoResponse, Response},
    Json,
};

use super::crypto::SecretsError;

#[derive(Debug)]
pub enum AdminError {
    /// 401 `UNAUTHENTICATED` — missing or invalid bearer token.
    Unauthenticated(&'static str),
    /// 403 `FORBIDDEN` — authenticated but not a platform administrator.
    Forbidden(&'static str),
    /// 404 `NOT_FOUND`.
    NotFound(String),
    /// 422 `INVALID` — malformed input, unknown fields, failed validation.
    Invalid(String),
    /// 409 `CONFLICT` — the request conflicts with current state.
    Conflict(String),
    /// 502 `UPSTREAM` — an outbound provider call failed; the message is a
    /// sanitised reason (never the key or the raw upstream body).
    Upstream(String),
    /// 504 `UPSTREAM_TIMEOUT` — an outbound provider call timed out.
    UpstreamTimeout(String),
    /// 503 `DEPENDENCY_UNAVAILABLE` — a workspace database did not answer in
    /// time; the request may be retried.
    Unavailable(String),
    /// A named refusal with its own code and machine-readable `details`, for
    /// the cases a console has to tell apart (a price change that needs
    /// confirming, a retired model).
    Refused {
        status: StatusCode,
        code: &'static str,
        message: String,
        details: serde_json::Value,
    },
    /// 500 `INTERNAL_ERROR` — detail is logged, never returned.
    Internal(String),
}

impl AdminError {
    pub fn invalid(message: impl Into<String>) -> Self {
        AdminError::Invalid(message.into())
    }

    pub fn conflict(message: impl Into<String>) -> Self {
        AdminError::Conflict(message.into())
    }

    pub fn not_found(message: impl Into<String>) -> Self {
        AdminError::NotFound(message.into())
    }

    /// 409 with the given code and details.
    pub fn refused_conflict(
        code: &'static str,
        message: impl Into<String>,
        details: serde_json::Value,
    ) -> Self {
        AdminError::Refused {
            status: StatusCode::CONFLICT,
            code,
            message: message.into(),
            details,
        }
    }

    /// 422 with the given code and details.
    pub fn refused_invalid(
        code: &'static str,
        message: impl Into<String>,
        details: serde_json::Value,
    ) -> Self {
        AdminError::Refused {
            status: StatusCode::UNPROCESSABLE_ENTITY,
            code,
            message: message.into(),
            details,
        }
    }

    fn parts(&self) -> (StatusCode, &'static str, String) {
        match self {
            AdminError::Unauthenticated(m) => (
                StatusCode::UNAUTHORIZED,
                "UNAUTHENTICATED",
                (*m).to_string(),
            ),
            AdminError::Forbidden(m) => (StatusCode::FORBIDDEN, "FORBIDDEN", (*m).to_string()),
            AdminError::NotFound(m) => (StatusCode::NOT_FOUND, "NOT_FOUND", m.clone()),
            AdminError::Invalid(m) => (StatusCode::UNPROCESSABLE_ENTITY, "INVALID", m.clone()),
            AdminError::Conflict(m) => (StatusCode::CONFLICT, "CONFLICT", m.clone()),
            AdminError::Upstream(m) => (StatusCode::BAD_GATEWAY, "UPSTREAM", m.clone()),
            AdminError::UpstreamTimeout(m) => {
                (StatusCode::GATEWAY_TIMEOUT, "UPSTREAM_TIMEOUT", m.clone())
            }
            AdminError::Unavailable(m) => (
                StatusCode::SERVICE_UNAVAILABLE,
                "DEPENDENCY_UNAVAILABLE",
                m.clone(),
            ),
            AdminError::Refused {
                status,
                code,
                message,
                ..
            } => (*status, *code, message.clone()),
            AdminError::Internal(_) => (
                StatusCode::INTERNAL_SERVER_ERROR,
                "INTERNAL_ERROR",
                "internal error".to_string(),
            ),
        }
    }
}

impl std::fmt::Display for AdminError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let (_, code, message) = self.parts();
        write!(f, "{code}: {message}")
    }
}

impl std::error::Error for AdminError {}

impl IntoResponse for AdminError {
    fn into_response(self) -> Response {
        if let AdminError::Internal(detail) = &self {
            // The detail never reaches the client; it also never contains
            // request secrets (only driver/config text).
            tracing::error!(detail = %detail, "admin api internal error");
        }
        let (status, code, message) = self.parts();
        let mut error = serde_json::json!({ "code": code, "message": message });
        if let AdminError::Refused { details, .. } = self {
            error["details"] = details;
        }
        (status, Json(serde_json::json!({ "error": error }))).into_response()
    }
}

impl From<sea_orm::DbErr> for AdminError {
    fn from(error: sea_orm::DbErr) -> Self {
        let message = error.to_string();
        if message.contains("duplicate key value") {
            AdminError::Conflict("conflicts with an existing record".to_string())
        } else {
            AdminError::Internal(message)
        }
    }
}

impl From<crate::errors::PersistenceError> for AdminError {
    fn from(error: crate::errors::PersistenceError) -> Self {
        AdminError::Internal(error.to_string())
    }
}

impl From<SecretsError> for AdminError {
    fn from(error: SecretsError) -> Self {
        match error {
            SecretsError::NotConfigured => AdminError::Invalid(
                "secret storage not configured (ADMIN_SECRETS_KEY is not set)".to_string(),
            ),
            SecretsError::BadKey(reason) => AdminError::Invalid(format!(
                "secret storage not configured (ADMIN_SECRETS_KEY is invalid: {reason})"
            )),
            SecretsError::Seal => AdminError::Internal("secret encryption failed".to_string()),
            SecretsError::Open => AdminError::Internal(
                "stored secret could not be decrypted (wrong ADMIN_SECRETS_KEY or tampered row)"
                    .to_string(),
            ),
        }
    }
}
