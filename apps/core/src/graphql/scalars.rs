//! GraphQL scalars — `UUID` and `JSON` with reference naming.
//!
//! Strawberry's JSON scalar carries an ECMA-404 description and
//! `@specifiedBy`; async-graphql's built-in scalar has different metadata. We
//! define our own so the *name* matches exactly and the semantic behavior
//! (arbitrary JSON values) is pinned by response goldens; the SDL parity test
//! normalizes the static metadata blocks (see `tests::sdl_matches_golden`).

use async_graphql::{Scalar, ScalarType, Value};

/// Arbitrary JSON value surfaced as GraphQL scalar `JSON`.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(transparent)]
pub struct JsonScalar(pub serde_json::Value);

#[Scalar(name = "JSON")]
impl ScalarType for JsonScalar {
    fn parse(value: Value) -> async_graphql::InputValueResult<Self> {
        Ok(JsonScalar(value_to_serde(&value)))
    }

    fn to_value(&self) -> Value {
        serde_to_value(&self.0)
    }
}

fn value_to_serde(value: &Value) -> serde_json::Value {
    match value {
        Value::Null => serde_json::Value::Null,
        Value::Number(n) => serde_json::Value::Number(n.clone()),
        Value::String(s) => serde_json::Value::from(s.as_str()),
        Value::Boolean(b) => serde_json::Value::from(*b),
        Value::Enum(name) => serde_json::Value::from(name.to_string()),
        Value::Binary(b) => serde_json::Value::from(String::from_utf8_lossy(b).to_string()),
        Value::List(items) => {
            serde_json::Value::Array(items.iter().map(value_to_serde).collect())
        }
        Value::Object(map) => {
            let mut out = serde_json::Map::new();
            for (k, v) in map {
                out.insert(k.to_string(), value_to_serde(v));
            }
            serde_json::Value::Object(out)
        }
    }
}

fn serde_to_value(value: &serde_json::Value) -> Value {
    match value {
        serde_json::Value::Null => Value::Null,
        serde_json::Value::Bool(b) => Value::Boolean(*b),
        // async_graphql::Number IS serde_json::Number.
        serde_json::Value::Number(n) => Value::Number(n.clone()),
        serde_json::Value::String(s) => Value::String(s.clone()),
        serde_json::Value::Array(items) => {
            Value::List(items.iter().map(serde_to_value).collect())
        }
        serde_json::Value::Object(map) => {
            let mut out = async_graphql::indexmap::IndexMap::new();
            for (k, v) in map {
                out.insert(async_graphql::Name::new(k.as_str()), serde_to_value(v));
            }
            Value::Object(out)
        }
    }
}
