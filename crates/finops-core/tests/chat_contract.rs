use std::collections::BTreeMap;

use finops_core::{
    BRIDGE_ROUTING_KEY, BRIDGE_SCOPE, ChatEnvelope, DM_ROUTING_KEY, DM_SCOPE, EnvelopeError,
};
use serde_json::{Value, json};

/// Validates: Requirements 2.12, 2.13
#[test]
fn complete_envelope_round_trips_with_the_frozen_field_names() {
    let raw = json!({
        "action": "publish_message",
        "scope": "bridge",
        "authentication_token": "test-token",
        "routing": {"tenant_id": "tenant-a"},
        "payload": {"message_body": "hello bridge"},
        "ignored": "legacy model ignores unknown members"
    });

    let envelope = ChatEnvelope::from_raw(&raw).expect("object must decode");
    assert_eq!(envelope.action, "publish_message");
    assert_eq!(envelope.scope, BRIDGE_SCOPE);
    assert_eq!(envelope.authentication_token, "test-token");
    assert_eq!(
        envelope.routing,
        BTreeMap::from([("tenant_id".to_owned(), json!("tenant-a"))])
    );
    assert_eq!(
        envelope.payload,
        BTreeMap::from([("message_body".to_owned(), json!("hello bridge"))])
    );

    let encoded = serde_json::to_string(&envelope).expect("envelope must serialize");
    assert_eq!(
        encoded,
        r#"{"action":"publish_message","scope":"bridge","authentication_token":"test-token","routing":{"tenant_id":"tenant-a"},"payload":{"message_body":"hello bridge"}}"#
    );
    assert_eq!(
        serde_json::from_str::<ChatEnvelope>(&encoded).expect("envelope must deserialize"),
        envelope
    );
}

/// Validates: Requirement 2.13
#[test]
fn absent_or_non_mapping_routing_and_payload_normalize_to_empty_maps() {
    let cases = [
        json!({}),
        json!({"routing": null, "payload": null}),
        json!({"routing": ["tenant-a"], "payload": "message"}),
        json!({"routing": 42, "payload": true}),
    ];

    for raw in cases {
        let envelope = ChatEnvelope::from_raw(&raw).expect("object must decode");
        assert!(envelope.routing.is_empty(), "raw={raw}");
        assert!(envelope.payload.is_empty(), "raw={raw}");
    }

    let through_serde: ChatEnvelope = serde_json::from_value(json!({
        "action": "send",
        "scope": "dm",
        "authentication_token": "token",
        "routing": false,
        "payload": 7
    }))
    .expect("serde deserialization must use from_raw normalization");
    assert!(through_serde.routing.is_empty());
    assert!(through_serde.payload.is_empty());
}

/// Validates: Requirement 2.12
#[test]
fn text_members_apply_the_legacy_string_coercion() {
    let envelope = ChatEnvelope::from_raw(&json!({
        "action": [1, "two", null, true],
        "scope": 7,
        "authentication_token": {"enabled": false}
    }))
    .expect("object must decode");

    assert_eq!(envelope.action, "[1, 'two', None, True]");
    assert_eq!(envelope.scope, "7");
    assert_eq!(envelope.authentication_token, "{'enabled': False}");

    let missing = ChatEnvelope::from_raw(&json!({})).expect("object must decode");
    assert_eq!(missing.action, "");
    assert_eq!(missing.scope, "");
    assert_eq!(missing.authentication_token, "");

    let explicit_null = ChatEnvelope::from_raw(&json!({
        "action": null,
        "scope": false,
        "authentication_token": 1.5
    }))
    .expect("object must decode");
    assert_eq!(explicit_null.action, "None");
    assert_eq!(explicit_null.scope, "False");
    assert_eq!(explicit_null.authentication_token, "1.5");
}

/// Validates: Requirements 2.12, 2.13
#[test]
fn a_non_object_reports_the_legacy_error_without_partially_decoding() {
    let cases = [
        (Value::Null, "NoneType"),
        (json!(true), "bool"),
        (json!(42), "int"),
        (json!(1.5), "float"),
        (json!("text"), "str"),
        (json!([]), "list"),
    ];

    for (raw, actual_type) in cases {
        let expected = EnvelopeError::ExpectedMapping { actual_type };
        assert_eq!(ChatEnvelope::from_raw(&raw), Err(expected));
        assert_eq!(
            expected.to_string(),
            format!("ChatEnvelope.from_raw expected a mapping, got {actual_type}")
        );
    }

    let serde_error = serde_json::from_str::<ChatEnvelope>("[]")
        .expect_err("non-object JSON must not deserialize");
    assert!(
        serde_error
            .to_string()
            .contains("ChatEnvelope.from_raw expected a mapping, got list")
    );
}

/// Validates: Requirements 2.12, 2.13
#[test]
fn routing_helpers_select_only_the_scope_required_member_and_preserve_its_type() {
    let bridge = ChatEnvelope::from_raw(&json!({
        "scope": BRIDGE_SCOPE,
        "routing": {
            BRIDGE_ROUTING_KEY: 101,
            DM_ROUTING_KEY: "not-selected"
        }
    }))
    .expect("bridge envelope must decode");
    assert_eq!(bridge.routing_key(), Some(BRIDGE_ROUTING_KEY));
    assert_eq!(bridge.routing_value(), Some(&json!(101)));

    let dm = ChatEnvelope::from_raw(&json!({
        "scope": DM_SCOPE,
        "routing": {
            BRIDGE_ROUTING_KEY: "not-selected",
            DM_ROUTING_KEY: "user-b"
        }
    }))
    .expect("dm envelope must decode");
    assert_eq!(dm.routing_key(), Some(DM_ROUTING_KEY));
    assert_eq!(dm.routing_value(), Some(&json!("user-b")));

    let unsupported = ChatEnvelope::from_raw(&json!({
        "scope": "channel",
        "routing": {"channel_id": "general"}
    }))
    .expect("unsupported scope remains a model value for the hub to reject");
    assert_eq!(unsupported.routing_key(), None);
    assert_eq!(unsupported.routing_value(), None);

    let missing = ChatEnvelope::from_raw(&json!({"scope": DM_SCOPE}))
        .expect("missing routing normalizes instead of rejecting");
    assert_eq!(missing.routing_key(), Some(DM_ROUTING_KEY));
    assert_eq!(missing.routing_value(), None);
}
