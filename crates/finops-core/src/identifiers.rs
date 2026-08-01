//! SQL-safe PostgreSQL schema identifier validation.
//!
//! Schema names are interpolated in the small set of PostgreSQL statements
//! whose identifiers cannot be bound as parameters. This module is the single
//! gate for those identifiers and intentionally accepts only a conservative,
//! quoting-free ASCII subset.

use std::error::Error;
use std::fmt;
use std::sync::LazyLock;

use regex::Regex;

/// The Legacy schema-name grammar, preserved unchanged.
pub const SCHEMA_NAME_PATTERN_TEXT: &str = r"^[a-z_][a-z0-9_]{0,62}$";

/// Compiled PostgreSQL-safe schema-name grammar.
pub static SCHEMA_NAME_PATTERN: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(SCHEMA_NAME_PATTERN_TEXT).expect("schema-name pattern must be valid")
});

/// Error returned when a schema identifier is unsafe to interpolate into SQL.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UnsafeSchemaName {
    name: String,
}

impl UnsafeSchemaName {
    /// Returns the rejected schema name unchanged.
    #[must_use]
    pub fn name(&self) -> &str {
        &self.name
    }
}

impl fmt::Display for UnsafeSchemaName {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "Unsafe schema name: {:?}", self.name)
    }
}

impl Error for UnsafeSchemaName {}

/// Returns `true` exactly when `name` matches
/// `^[a-z_][a-z0-9_]{0,62}$`.
///
/// Every accepted character is one ASCII byte, so the 63-character bound is
/// also PostgreSQL's 63-byte identifier limit. Uppercase letters, Unicode,
/// quoting characters, separators, whitespace, and punctuation are rejected.
#[must_use]
pub fn is_safe_schema_name(name: &str) -> bool {
    SCHEMA_NAME_PATTERN.is_match(name)
}

/// Returns `name` unchanged when it is safe to interpolate as a bare schema
/// identifier, or [`UnsafeSchemaName`] otherwise.
///
/// Callers must use this function before a schema name reaches an interpolated
/// `CREATE SCHEMA`, `CREATE DATABASE`, or `SET LOCAL search_path` statement.
pub fn assert_safe_schema_name(name: &str) -> Result<&str, UnsafeSchemaName> {
    if is_safe_schema_name(name) {
        Ok(name)
    } else {
        Err(UnsafeSchemaName {
            name: name.to_owned(),
        })
    }
}
