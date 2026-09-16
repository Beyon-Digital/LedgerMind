//! SQL-safe schema-identifier validation (the single injection gate).
//!
//! Port of `finops_api.db.identifiers`. Every schema name that reaches a
//! `CREATE SCHEMA`, a `search_path`, or any other interpolated SQL site MUST
//! first pass through [`assert_safe_schema_name`]. The check is pure and
//! side-effect-free against the PostgreSQL identifier grammar restricted to a
//! conservative, quoting-free, injection-proof subset.
//!
//! Accepted grammar: `^[a-z_][a-z0-9_]{0,62}$`
//!
//! - The first character is a lowercase ASCII letter or underscore.
//! - The remaining 0..=62 characters are lowercase ASCII letters, digits, or
//!   underscores, capping total length at 63 characters.
//! - Because every accepted character is a single ASCII byte, the 63-character
//!   cap is also the 63-byte PostgreSQL identifier limit (`NAMEDATALEN - 1`).
//!
//! Names containing quotes, semicolons, whitespace, dots, uppercase letters,
//! non-ASCII bytes, or anything longer than 63 bytes are rejected. Such a name
//! can never need quoting and carries no SQL-injection vector.

/// Return `true` iff `name` is a SQL-safe PostgreSQL schema identifier.
///
/// Total over all inputs: any string failing the grammar — including the empty
/// string — yields `false` rather than panicking (Requirement 6.5).
pub fn is_safe_schema_name(name: &str) -> bool {
    let bytes = name.as_bytes();
    if bytes.is_empty() || bytes.len() > 63 {
        return false;
    }
    let first = bytes[0];
    if !(first.is_ascii_lowercase() || first == b'_') {
        return false;
    }
    bytes[1..]
        .iter()
        .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || *b == b'_')
}

/// Error returned when a schema name fails the safety grammar.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UnsafeSchemaName(pub String);

impl fmt::Display for UnsafeSchemaName {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Unsafe schema name: '{}'", self.0)
    }
}

impl std::error::Error for UnsafeSchemaName {}

/// Return `name` when it is SQL-safe, otherwise return an error naming it.
///
/// This is the only sanctioned way a schema name reaches an interpolation site.
pub fn assert_safe_schema_name(name: &str) -> Result<&str, UnsafeSchemaName> {
    if is_safe_schema_name(name) {
        Ok(name)
    } else {
        Err(UnsafeSchemaName(name.to_string()))
    }
}

use std::fmt;

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    // >=100 iterations per the spec's property-test convention; no deadline so
    // slow CI boxes never flake.
    fn config() -> ProptestConfig {
        ProptestConfig::with_cases(256)
    }

    /// Reference implementation of the grammar written independently (naive
    /// char-class walk) so the optimized version must agree with it.
    fn reference_is_safe(name: &str) -> bool {
        let chars: Vec<char> = name.chars().collect();
        if chars.is_empty() || chars.len() > 63 {
            return false;
        }
        let ok_first = chars[0].is_ascii_lowercase() || chars[0] == '_';
        let ok_rest = chars[1..]
            .iter()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || *c == '_');
        ok_first && ok_rest && name.is_ascii()
    }

    // Property 2: predicate/grammar agreement over arbitrary strings.
    // Validates: Requirements 6.5
    proptest! {
        #![proptest_config(config())]

        #[test]
        fn predicate_agrees_with_reference_grammar(name in ".*") {
            prop_assert_eq!(is_safe_schema_name(&name), reference_is_safe(&name));
        }

        #[test]
        fn assert_agrees_with_predicate(name in ".*") {
            match assert_safe_schema_name(&name) {
                Ok(same) => { prop_assert_eq!(same, name.as_str()); prop_assert!(is_safe_schema_name(&name)); }
                Err(UnsafeSchemaName(reported)) => {
                    prop_assert_eq!(&reported, &name);
                    prop_assert!(!is_safe_schema_name(&name));
                }
            }
        }
    }

    #[test]
    fn accepts_grammar_boundary_examples() {
        let exactly_63 = format!("a{}", "0".repeat(62));
        assert_eq!(exactly_63.len(), 63);
        for good in ["a", "_", "tenant_abc123", exactly_63.as_str()] {
            assert!(is_safe_schema_name(good), "{good} should be safe");
            assert_eq!(assert_safe_schema_name(good).unwrap(), good);
        }
    }

    /// Property 2: adversarial characters are always rejected.
    /// Validates: Requirements 6.5
    #[test]
    fn adversarial_characters_are_always_rejected() {
        let mut adversarial: Vec<String> = Vec::new();
        for c in [
            '"', '\'', ';', '-', ' ', '\t', '\n', '.', '$', '(', ')', '\\',
            '/', '*', '%', '\0', 'é', '中',
        ] {
            adversarial.push(format!("a{c}b"));
            adversarial.push(c.to_string());
            adversarial.push(format!("{c}ab"));
        }
        adversarial.push(String::new());
        for name in adversarial {
            assert!(!is_safe_schema_name(&name), "{name:?} must be rejected");
            assert!(assert_safe_schema_name(&name).is_err());
        }
    }

    #[test]
    fn names_over_sixty_three_bytes_are_rejected() {
        let too_long = "a".repeat(64);
        assert_eq!(too_long.len(), 64);
        assert!(!is_safe_schema_name(&too_long));
        assert!(assert_safe_schema_name(&too_long).is_err());

        // Multi-byte characters count against the byte cap even though the
        // grammar rejects them anyway on class grounds.
        let multibyte_over_cap = "é".repeat(40);
        assert_eq!(multibyte_over_cap.len(), 80);
        assert!(!is_safe_schema_name(&multibyte_over_cap));
    }

    #[test]
    fn uppercase_is_rejected() {
        assert!(!is_safe_schema_name("Tenant"));
        assert!(!is_safe_schema_name("TENANT"));
        assert!(!is_safe_schema_name("tenantA"));
    }
}
