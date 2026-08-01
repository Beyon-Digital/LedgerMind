//! The two custom scalars the frozen SDL declares: `JSON` and `UUID`.
//!
//! # Why these are hand-written rather than borrowed from the library
//!
//! async-graphql ships both scalars already — `Json<serde_json::Value>` and, behind
//! its `uuid` feature, `uuid::Uuid`. Neither is used here, and the reason is the
//! contract rather than taste.
//!
//! The captured Legacy SDL (`apps/api/corpus/schema.graphql`) declares exactly:
//!
//! ```graphql
//! """
//! The `JSON` scalar type represents JSON values as specified by [ECMA-404](…).
//! """
//! scalar JSON
//!
//! scalar UUID
//! ```
//!
//! The library's `Json<T>` carries the description *"A scalar that can represent
//! any JSON value."*, and its `uuid::Uuid` carries a four-paragraph description
//! plus `@specifiedBy(url: …)`. Adopting either would put text in the Unified
//! backend's SDL that the Legacy service never emitted, and the SDL is the thing
//! Requirement 2.3 freezes. Declaring the scalars here is what lets the
//! description be Strawberry's exact wording for `JSON` and *absent* for `UUID`.
//!
//! There is a second, quieter reason for [`JsonScalar`]: the library's `Json<T>`
//! renders its **input** form as a JSON *string* (`InputType::to_value` calls
//! `serde_json::to_string`), so a `JSON`-typed argument default would print as
//! `"{\"a\":1}"` rather than as JSON. [`JsonScalar`] round-trips through
//! `ConstValue` in both directions instead.

use async_graphql::{InputValueError, InputValueResult, Scalar, ScalarType, Value};

/// A GraphQL `JSON` value, carried as a `serde_json::Value`.
///
/// The inner value is public because the only thing this newtype adds is the
/// scalar declaration: every consumer wants the `serde_json::Value` itself.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct JsonScalar(pub serde_json::Value);

#[Scalar(name = "JSON")]
/// The `JSON` scalar type represents JSON values as specified by [ECMA-404](https://ecma-international.org/wp-content/uploads/ECMA-404_2nd_edition_december_2017.pdf).
impl ScalarType for JsonScalar {
    fn parse(value: Value) -> InputValueResult<Self> {
        // Accepts every JSON shape, including a bare scalar and an explicit
        // null, because Strawberry's JSON scalar did: it is a pass-through.
        Ok(Self(value.into_json().map_err(InputValueError::custom)?))
    }

    fn to_value(&self) -> Value {
        // A value that cannot be represented as a GraphQL const value (a JSON
        // object with a non-string key cannot arise from serde_json, so this is
        // unreachable in practice) becomes `null` rather than a fabricated
        // stand-in.
        Value::from_json(self.0.clone()).unwrap_or(Value::Null)
    }
}

impl From<serde_json::Value> for JsonScalar {
    fn from(value: serde_json::Value) -> Self {
        Self(value)
    }
}

/// A GraphQL `UUID`, carried as a `uuid::Uuid`.
///
/// Deliberately undocumented at the GraphQL level: the frozen SDL declares
/// `scalar UUID` with **no** description block, and a doc comment on the
/// `ScalarType` impl below would introduce one.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct UuidScalar(pub uuid::Uuid);

#[Scalar(name = "UUID")]
impl ScalarType for UuidScalar {
    fn parse(value: Value) -> InputValueResult<Self> {
        match value {
            Value::String(text) => Ok(Self(uuid::Uuid::parse_str(&text)?)),
            other => Err(InputValueError::expected_type(other)),
        }
    }

    fn to_value(&self) -> Value {
        Value::String(self.0.to_string())
    }
}

impl From<uuid::Uuid> for UuidScalar {
    fn from(value: uuid::Uuid) -> Self {
        Self(value)
    }
}

impl From<UuidScalar> for uuid::Uuid {
    fn from(value: UuidScalar) -> Self {
        value.0
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn a_json_value_round_trips_through_the_scalar() {
        let value = json!({"b": 1, "a": ["x", null, true]});
        let parsed = JsonScalar::parse(Value::from_json(value.clone()).expect("valid const value"))
            .expect("a JSON object parses");

        assert_eq!(parsed.0, value);
        assert_eq!(
            parsed.to_value(),
            Value::from_json(value).expect("valid const value")
        );
    }

    /// An explicit `null` is a JSON value, not a parse failure: the Legacy
    /// scalar passed it through and `payload: JSON = null` depends on it.
    #[test]
    fn an_explicit_null_parses_as_a_json_null() {
        assert_eq!(
            JsonScalar::parse(Value::Null).expect("null parses").0,
            serde_json::Value::Null
        );
        assert_eq!(JsonScalar::default().to_value(), Value::Null);
    }

    #[test]
    fn a_uuid_parses_from_its_string_form_only() {
        let uuid = uuid::Uuid::parse_str("2b1a9e4c-0000-4000-8000-000000000001").expect("a UUID");

        assert_eq!(
            UuidScalar::parse(Value::String(uuid.to_string())).expect("a UUID string parses"),
            UuidScalar(uuid)
        );
        assert_eq!(UuidScalar(uuid).to_value(), Value::String(uuid.to_string()));
        assert!(UuidScalar::parse(Value::String("not-a-uuid".to_owned())).is_err());
        assert!(UuidScalar::parse(Value::Number(1.into())).is_err());
    }
}
