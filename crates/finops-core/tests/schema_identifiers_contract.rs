use finops_core::{
    SCHEMA_NAME_PATTERN, SCHEMA_NAME_PATTERN_TEXT, assert_safe_schema_name, is_safe_schema_name,
};

const LEGACY_PATTERN: &str = r"^[a-z_][a-z0-9_]{0,62}$";

/// Validates: Requirements 3.13
#[test]
fn schema_name_pattern_is_the_unchanged_legacy_pattern() {
    assert_eq!(SCHEMA_NAME_PATTERN_TEXT, LEGACY_PATTERN);
    assert_eq!(SCHEMA_NAME_PATTERN.as_str(), LEGACY_PATTERN);
}

/// Validates: Requirements 3.13
#[test]
fn accepts_legacy_valid_schema_names_and_returns_them_unchanged() {
    let max_length_letter = "a".repeat(63);
    let max_length_mixed = format!("_{}", "a0_".repeat(20) + "a0");
    assert_eq!(max_length_mixed.len(), 63);

    let valid_names = [
        "a",
        "_",
        "tenant_seed",
        "tenant_0",
        "_tenant_123",
        max_length_letter.as_str(),
        max_length_mixed.as_str(),
    ];

    for name in valid_names {
        assert!(is_safe_schema_name(name), "expected valid name: {name:?}");

        let accepted = assert_safe_schema_name(name).expect("valid name must pass the gate");
        assert_eq!(accepted, name);
        assert!(
            std::ptr::eq(accepted, name),
            "the gate must return the original borrowed name"
        );
    }
}

/// Validates: Requirements 3.13
#[test]
fn rejects_invalid_and_boundary_schema_names() {
    let overlong = "a".repeat(64);
    let invalid_names = [
        "",
        "0tenant",
        "9",
        "Tenant",
        "tenant-1",
        "tenant.name",
        "tenant name",
        "tenant\tname",
        "tenant\nname",
        "tenant\rname",
        overlong.as_str(),
    ];

    for name in invalid_names {
        assert!(
            !is_safe_schema_name(name),
            "expected invalid name: {name:?}"
        );
        let error = assert_safe_schema_name(name).expect_err("invalid name must fail the gate");
        assert_eq!(error.name(), name);
    }
}

/// Validates: Requirements 3.13
#[test]
fn rejects_unicode_even_when_it_resembles_an_identifier() {
    let unicode_names = [
        "ténant",
        "租户",
        "тенант",
        "tenant＿seed", // full-width underscore
        "tenant\0seed",
        "tenant\u{200b}seed", // zero-width space
        "ｔenant",            // full-width Latin letter
    ];

    for name in unicode_names {
        assert!(
            !is_safe_schema_name(name),
            "expected Unicode rejection: {name:?}"
        );
        assert!(assert_safe_schema_name(name).is_err());
    }
}

/// Validates: Requirements 3.13
#[test]
fn rejects_injection_shaped_schema_names() {
    let injection_names = [
        r#"tenant";DROP SCHEMA public;--"#,
        "tenant'; DROP TABLE global_catalog.tenants; --",
        "tenant_seed,public",
        "tenant_seed public",
        "tenant_seed\nSET ROLE admin",
        "tenant_seed/*comment*/",
        "public.pg_catalog",
        r#""tenant_seed""#,
        "tenant_seed;SELECT_1",
        "tenant_seed\\x00",
        "tenant_seed)--",
        "tenant_seed$quoted$",
    ];

    for name in injection_names {
        assert!(
            !is_safe_schema_name(name),
            "injection-shaped input was accepted: {name:?}"
        );
        let error = assert_safe_schema_name(name)
            .expect_err("injection-shaped input must fail before SQL interpolation");
        assert_eq!(error.name(), name);
    }
}
