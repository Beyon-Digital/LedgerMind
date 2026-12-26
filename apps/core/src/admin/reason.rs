//! Why an operator made a change. Optional on the routes that existed before it
//! (an older console sends none), and written to the audit row when given.

use axum::{
    body::Bytes,
    extract::{FromRequest, Request},
};
use serde::Deserialize;
use serde_json::Value as JsonValue;

use super::{error::AdminError, validate};

/// A cleaned reason: absent or blank is `None`; at most 500 characters.
pub fn clean(raw: Option<&str>) -> Result<Option<String>, AdminError> {
    match raw.map(str::trim).filter(|text| !text.is_empty()) {
        None => Ok(None),
        Some(text) => validate::require_reason(text).map(Some),
    }
}

/// `payload` with the reason added, for the audit row.
pub fn noted(mut payload: JsonValue, reason: &Option<String>) -> JsonValue {
    if let (Some(object), Some(reason)) = (payload.as_object_mut(), reason) {
        object.insert("reason".to_string(), JsonValue::String(reason.clone()));
    }
    payload
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Body {
    #[serde(default)]
    reason: Option<String>,
}

/// The body of a change that takes nothing but a reason: `{"reason": "..."}`,
/// or no body at all.
pub struct OptionalReason(pub Option<String>);

impl<S: Send + Sync> FromRequest<S> for OptionalReason {
    type Rejection = AdminError;

    async fn from_request(request: Request, state: &S) -> Result<Self, Self::Rejection> {
        let body = Bytes::from_request(request, state)
            .await
            .map_err(|rejection| AdminError::Invalid(rejection.to_string()))?;
        parse(&body).map(OptionalReason)
    }
}

fn parse(body: &[u8]) -> Result<Option<String>, AdminError> {
    if body.iter().all(u8::is_ascii_whitespace) {
        return Ok(None);
    }
    // `null` is how some clients send "no body".
    let body: Option<Body> =
        serde_json::from_slice(body).map_err(|error| AdminError::Invalid(error.to_string()))?;
    clean(body.and_then(|body| body.reason).as_deref())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_reason_is_optional_bounded_and_noted() {
        assert_eq!(parse(b"").unwrap(), None);
        assert_eq!(parse(b"{}").unwrap(), None);
        assert_eq!(parse(b"null").unwrap(), None);
        assert_eq!(parse(br#"{"reason":"  "}"#).unwrap(), None);
        assert_eq!(
            parse(br#"{"reason":" typo "}"#).unwrap().as_deref(),
            Some("typo")
        );
        assert!(parse(br#"{"why":"typo"}"#).is_err());
        assert!(parse(b"nonsense").is_err());
        assert!(clean(Some(&"x".repeat(501))).is_err());
        assert_eq!(
            noted(json!({"a": 1}), &Some("typo".into())),
            json!({"a": 1, "reason": "typo"})
        );
        assert_eq!(noted(json!({"a": 1}), &None), json!({"a": 1}));
    }
}
