//! The `POST /graphql` authentication layer.
//!
//! # The layer resolves, it does not reject
//!
//! Requirement 6.7: this layer injects `Option<TenantContext>` into the request
//! extensions and admits the request to the GraphQL executor **regardless of
//! the authentication outcome**. Requirement 6.8 is the consequence and the
//! reason: an absent, malformed, expired, or invalid bearer must produce
//! `HTTP 200` carrying a GraphQL error whose `extensions.code` is
//! `UNAUTHENTICATED`, and `HTTP 401` under no circumstance. A `401` cannot be
//! emitted here because no code path in this module produces one — the denial
//! is the `None` in the extension, and the code that names it is the
//! `TenantCtx` guard (task 4.3).
//!
//! That is not a stylistic preference. `apps/web` reads GraphQL denials out of
//! the response *body*; a transport-level `401` would be invisible to it as a
//! GraphQL error and would break the frozen contract, so the perimeter must not
//! short-circuit. The Legacy service reached the same place by swallowing its
//! `HTTPException` inside `get_graphql_context`; here there is nothing to
//! swallow.
//!
//! # A missing secret is the server's fault, not the client's
//!
//! Requirement 6.6: [`AuthError::SecretMissing`] means `JWT_SIGNING_SECRET` is
//! unset or empty, so **no** token could be verified — including a perfectly
//! valid one. Reporting that as an authentication failure would blame the
//! caller for a deployment mistake and, worse, would be indistinguishable from
//! a genuinely bad credential: every request would read `UNAUTHENTICATED` and
//! the misconfiguration would look like a fleet-wide credential problem. It is
//! therefore surfaced as `500` with a body that is not GraphQL-shaped
//! ([`SECRET_MISSING_BODY`]).
//!
//! This is a deliberate divergence from the Legacy service, which raised its
//! misconfiguration as an `HTTPException(500)` and then caught it under the same
//! blanket `except HTTPException` that swallowed bad credentials — collapsing
//! the two cases into `tenant_context = None`. Requirement 6.6 separates them.
//!
//! # Where the layer is, and is not, applied
//!
//! Applied to `POST /graphql` alone (see [`crate::app::build_router`]):
//!
//! - `/health` is the only authentication bypass (Requirement 1.2) and stays a
//!   bypass in the strongest sense — the layer never runs on it, so a missing
//!   signing secret cannot turn a liveness probe into a `500`.
//! - `/ws/chat` authenticates **per envelope** from the envelope's
//!   `authentication_token` and reads no `Authorization` header for that
//!   purpose (Requirement 6.16). Layering header authentication onto the
//!   upgrade would introduce exactly the header dependence that requirement
//!   forbids.

use axum::{
    extract::Request,
    http::{HeaderMap, StatusCode, header},
    middleware::Next,
    response::{IntoResponse, Response},
};
use finops_core::{AuthError, TenantContext, resolve_tenant_context};

/// The only credential scheme consulted, matched case-insensitively.
///
/// Case-insensitive because the Legacy service compared
/// `header.lower().startswith("bearer ")`, and because RFC 7235 makes the
/// scheme token case-insensitive.
pub const BEARER_SCHEME: &str = "Bearer";

/// Body returned when `JWT_SIGNING_SECRET` is absent.
///
/// Deliberately not GraphQL-shaped: it carries neither `data` nor `errors`, and
/// it names no error code. A client that pattern-matches on `UNAUTHENTICATED`
/// finds nothing here, which is the point — this is a server fault and must not
/// be mistakable for a credential verdict.
pub const SECRET_MISSING_BODY: &str =
    r#"{"status":"error","detail":"JWT signing secret is not configured"}"#;

/// What consulting a request's `Authorization` header established.
///
/// Two variants, not five: every authentication *verdict* — absent header,
/// wrong scheme, bad signature, expired token, malformed claims, and the BOLA
/// `ContextViolation` — collapses into [`Self::Admitted`], because the request
/// is admitted either way and the GraphQL guards own the naming of the denial.
/// Only a server misconfiguration is a different kind of thing, so only it gets
/// its own variant.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Admission {
    /// The request proceeds, carrying the resolved context or its absence.
    Admitted(Option<TenantContext>),
    /// `JWT_SIGNING_SECRET` is unset or empty: no token can be verified.
    Misconfigured,
}

impl Admission {
    /// Returns whether this outcome admits the request to the executor.
    #[must_use]
    pub fn admits(&self) -> bool {
        matches!(self, Self::Admitted(_))
    }
}

/// Resolves the tenant context a request's headers establish.
///
/// Separated from the middleware so the classification is testable without a
/// router, a body, or a response. Note what is *not* here: no branch returns a
/// status, so no reading of this function can produce a `401`.
#[must_use]
pub fn admit(headers: &HeaderMap) -> Admission {
    let Some(token) = bearer_token(headers) else {
        // No credential offered is not an error at this layer; it is simply an
        // unauthenticated request, which the guards will name.
        return Admission::Admitted(None);
    };

    match resolve_tenant_context(token) {
        Ok(context) => Admission::Admitted(Some(context)),
        // The one outcome that is about the server rather than the token.
        Err(AuthError::SecretMissing) => Admission::Misconfigured,
        // Expired, InvalidSignature, MalformedClaims, and ContextViolation all
        // land here. The Legacy service swallowed each of them identically, and
        // collapsing them is what keeps a bad token off the 401 path.
        Err(_) => Admission::Admitted(None),
    }
}

/// Extracts the bearer token, or reports that none was offered.
///
/// Reproduces the Legacy parse exactly: the scheme is matched
/// case-insensitively and **must** be followed by a space, the token is
/// trimmed, and an empty token counts as no credential rather than as a bad
/// one — so `Authorization: Bearer ` behaves like an absent header.
fn bearer_token(headers: &HeaderMap) -> Option<&str> {
    let value = headers.get(header::AUTHORIZATION)?.to_str().ok()?;
    let (scheme, token) = value.split_once(' ')?;
    if !scheme.eq_ignore_ascii_case(BEARER_SCHEME) {
        return None;
    }

    let token = token.trim();
    (!token.is_empty()).then_some(token)
}

/// The Axum middleware installed on `POST /graphql`.
///
/// Always inserts an `Option<TenantContext>` extension before calling the next
/// service, so a downstream extractor never has to distinguish "the layer did
/// not run" from "the request is unauthenticated" — the extension is present on
/// every admitted request.
pub async fn inject_tenant_context(mut request: Request, next: Next) -> Response {
    match admit(request.headers()) {
        Admission::Admitted(context) => {
            request.extensions_mut().insert(context);
            next.run(request).await
        }
        Admission::Misconfigured => secret_missing_response(),
    }
}

/// Renders the misconfiguration as a server error.
fn secret_missing_response() -> Response {
    (
        StatusCode::INTERNAL_SERVER_ERROR,
        [(header::CONTENT_TYPE, "application/json")],
        SECRET_MISSING_BODY,
    )
        .into_response()
}

#[cfg(test)]
mod tests {
    use serde_json::Value;

    use super::*;

    fn headers(authorization: &str) -> HeaderMap {
        let mut headers = HeaderMap::new();
        headers.insert(
            header::AUTHORIZATION,
            authorization
                .parse()
                .expect("the test header value is ASCII"),
        );
        headers
    }

    /// An absent header needs no secret and no token: it is decided before any
    /// environment is read, so this test is independent of process state.
    #[test]
    fn an_absent_header_admits_without_a_context() {
        assert_eq!(
            admit(&HeaderMap::new()),
            Admission::Admitted(None),
            "an unauthenticated request is admitted, not rejected"
        );
    }

    #[test]
    fn a_non_bearer_credential_offers_no_token() {
        for value in [
            "Basic dXNlcjpwYXNz",
            "bearer",
            "Bearer",
            "Bearer ",
            "Bearer    ",
            "Token abc",
            "",
        ] {
            assert_eq!(
                bearer_token(&headers(value)),
                None,
                "{value:?} must not be read as a bearer token"
            );
        }
    }

    /// The scheme is case-insensitive but the separating space is mandatory,
    /// exactly as the Legacy `header.lower().startswith("bearer ")` parse was.
    #[test]
    fn the_scheme_is_case_insensitive_and_the_token_is_trimmed() {
        for value in ["Bearer abc", "bearer abc", "BEARER abc", "BeArEr   abc  "] {
            assert_eq!(
                bearer_token(&headers(value)),
                Some("abc"),
                "{value:?}"
            );
        }
    }

    #[test]
    fn the_secret_missing_body_is_not_shaped_like_a_graphql_response() {
        let parsed: Value = serde_json::from_str(SECRET_MISSING_BODY).expect("the body is JSON");

        assert!(parsed.get("data").is_none());
        assert!(parsed.get("errors").is_none());
        assert_eq!(parsed["status"], "error");
        assert!(
            !SECRET_MISSING_BODY.contains("UNAUTHENTICATED"),
            "a server fault must not name a credential verdict"
        );
    }

    /// The detail is the core error's own wording, so the transport cannot drift
    /// from the classification it is reporting.
    #[test]
    fn the_secret_missing_detail_is_the_core_errors_wording() {
        let parsed: Value = serde_json::from_str(SECRET_MISSING_BODY).expect("the body is JSON");

        assert_eq!(parsed["detail"], AuthError::SecretMissing.to_string());
    }

    #[test]
    fn only_the_misconfiguration_refuses_admission() {
        assert!(Admission::Admitted(None).admits());
        assert!(
            Admission::Admitted(Some(TenantContext {
                user_id: "user-1".to_owned(),
                tenant_id: "tenant-a".to_owned(),
                schema_name: "schema_a".to_owned(),
                scopes: vec!["ledger:read".to_owned()],
            }))
            .admits()
        );
        assert!(!Admission::Misconfigured.admits());
    }
}
