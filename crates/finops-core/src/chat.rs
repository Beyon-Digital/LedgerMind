//! Framework-independent `/ws/chat` envelope contract.
//!
//! This module intentionally parses only the envelope shape. Authentication,
//! scope validation, and routing rejection belong to the realtime hub. In
//! particular, absent or malformed `routing` and `payload` members normalize to
//! empty maps so the hub remains the single owner of rejection behavior.

use std::collections::BTreeMap;
use std::error::Error;
use std::fmt;

use serde::{Deserialize, Deserializer, Serialize};
use serde_json::{Map, Value};

/// Bridge messages route by `routing.tenant_id`.
pub const BRIDGE_SCOPE: &str = "bridge";
/// Direct messages route by `routing.recipient_user_id`.
pub const DM_SCOPE: &str = "dm";
/// Required routing member for a bridge envelope.
pub const BRIDGE_ROUTING_KEY: &str = "tenant_id";
/// Required routing member for a direct-message envelope.
pub const DM_ROUTING_KEY: &str = "recipient_user_id";

/// Failure to decode a raw JSON value as a chat envelope.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EnvelopeError {
    /// `ChatEnvelope::from_raw` received a JSON value other than an object.
    ExpectedMapping { actual_type: &'static str },
}

impl fmt::Display for EnvelopeError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::ExpectedMapping { actual_type } => write!(
                formatter,
                "ChatEnvelope.from_raw expected a mapping, got {actual_type}"
            ),
        }
    }
}

impl Error for EnvelopeError {}

/// The frozen five-member message wrapper consumed by `/ws/chat`.
///
/// `BTreeMap` gives callers a deterministic plain-map representation while
/// retaining arbitrary JSON values in routing and payload members.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ChatEnvelope {
    pub action: String,
    pub scope: String,
    pub authentication_token: String,
    pub routing: BTreeMap<String, Value>,
    pub payload: BTreeMap<String, Value>,
}

impl ChatEnvelope {
    /// Builds an envelope from a decoded JSON value.
    ///
    /// This is a direct port of the Legacy model: the input itself must be a
    /// mapping; missing text members become empty strings; present non-string
    /// text members use Python-compatible `str` coercion; and missing or
    /// non-mapping `routing`/`payload` members become empty maps.
    pub fn from_raw(raw: &Value) -> Result<Self, EnvelopeError> {
        let object = raw.as_object().ok_or(EnvelopeError::ExpectedMapping {
            actual_type: legacy_type_name(raw),
        })?;

        Ok(Self {
            action: text_member(object, "action"),
            scope: text_member(object, "scope"),
            authentication_token: text_member(object, "authentication_token"),
            routing: map_member(object, "routing"),
            payload: map_member(object, "payload"),
        })
    }

    /// Returns the routing member required by this envelope's scope.
    #[must_use]
    pub fn routing_key(&self) -> Option<&'static str> {
        match self.scope.as_str() {
            BRIDGE_SCOPE => Some(BRIDGE_ROUTING_KEY),
            DM_SCOPE => Some(DM_ROUTING_KEY),
            _ => None,
        }
    }

    /// Returns the scope-required routing value without coercing its JSON type.
    #[must_use]
    pub fn routing_value(&self) -> Option<&Value> {
        self.routing_key().and_then(|key| self.routing.get(key))
    }
}

impl<'de> Deserialize<'de> for ChatEnvelope {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        let raw = Value::deserialize(deserializer)?;
        Self::from_raw(&raw).map_err(serde::de::Error::custom)
    }
}

fn text_member(object: &Map<String, Value>, key: &str) -> String {
    object
        .get(key)
        .map_or_else(String::new, legacy_string_coercion)
}

fn map_member(object: &Map<String, Value>, key: &str) -> BTreeMap<String, Value> {
    object
        .get(key)
        .and_then(Value::as_object)
        .map(|mapping| {
            mapping
                .iter()
                .map(|(key, value)| (key.clone(), value.clone()))
                .collect()
        })
        .unwrap_or_default()
}

fn legacy_type_name(value: &Value) -> &'static str {
    match value {
        Value::Null => "NoneType",
        Value::Bool(_) => "bool",
        Value::Number(number) if number.is_i64() || number.is_u64() => "int",
        Value::Number(_) => "float",
        Value::String(_) => "str",
        Value::Array(_) => "list",
        Value::Object(_) => "dict",
    }
}

fn legacy_string_coercion(value: &Value) -> String {
    match value {
        Value::String(value) => value.clone(),
        _ => legacy_repr(value),
    }
}

fn legacy_repr(value: &Value) -> String {
    match value {
        Value::Null => "None".to_owned(),
        Value::Bool(true) => "True".to_owned(),
        Value::Bool(false) => "False".to_owned(),
        Value::Number(value) => value.to_string(),
        Value::String(value) => python_string_repr(value),
        Value::Array(values) => {
            let members = values
                .iter()
                .map(legacy_repr)
                .collect::<Vec<_>>()
                .join(", ");
            format!("[{members}]")
        }
        Value::Object(values) => {
            let members = values
                .iter()
                .map(|(key, value)| format!("{}: {}", python_string_repr(key), legacy_repr(value)))
                .collect::<Vec<_>>()
                .join(", ");
            format!("{{{members}}}")
        }
    }
}

fn python_string_repr(value: &str) -> String {
    let quote = if value.contains('\'') && !value.contains('"') {
        '"'
    } else {
        '\''
    };
    let mut rendered = String::with_capacity(value.len() + 2);
    rendered.push(quote);
    for character in value.chars() {
        match character {
            '\\' => rendered.push_str("\\\\"),
            '\n' => rendered.push_str("\\n"),
            '\r' => rendered.push_str("\\r"),
            '\t' => rendered.push_str("\\t"),
            '\u{0008}' => rendered.push_str("\\x08"),
            '\u{000C}' => rendered.push_str("\\x0c"),
            character if character == quote => {
                rendered.push('\\');
                rendered.push(character);
            }
            character if character.is_control() && u32::from(character) <= 0xff => {
                use std::fmt::Write as _;
                write!(rendered, "\\x{:02x}", u32::from(character))
                    .expect("writing to a String cannot fail");
            }
            character if character.is_control() && u32::from(character) <= 0xffff => {
                use std::fmt::Write as _;
                write!(rendered, "\\u{:04x}", u32::from(character))
                    .expect("writing to a String cannot fail");
            }
            character if character.is_control() => {
                use std::fmt::Write as _;
                write!(rendered, "\\U{:08x}", u32::from(character))
                    .expect("writing to a String cannot fail");
            }
            character => rendered.push(character),
        }
    }
    rendered.push(quote);
    rendered
}
