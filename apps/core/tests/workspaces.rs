use core_lib::workspaces::{schema_name, CreateWorkspace, Preferences};
use proptest::prelude::*;
use uuid::Uuid;

fn preferences() -> Preferences {
    Preferences {
        base_currency: "INR".into(),
        fiscal_year_start_month: 4,
        country: "IN".into(),
        business_type: "service".into(),
    }
}

#[test]
fn r3_1_validates_organization_and_accounting_defaults() {
    let mut request = CreateWorkspace {
        name: "Example".into(),
        preferences: preferences(),
    };
    assert!(request.validate().is_ok());
    request.preferences.base_currency = "ZZZ".into();
    assert!(request.validate().is_err());
    request.preferences = preferences();
    request.name = " ".into();
    assert!(request.validate().is_err());
    request.name = "Example".into();
    request.preferences.fiscal_year_start_month = 0;
    assert!(request.validate().is_err());
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(128))]
    /// Property 3: repeated workspace idempotency keys create at most one tenant/schema.
    /// Validates: Requirements R3.1, R3.2, R3.3.
    #[test]
    fn workspace_idempotency_is_stable_and_identity_scoped(owner in any::<u128>(), key in "[A-Za-z0-9_-]{1,64}") {
        let owner = Uuid::from_u128(owner);
        let id = core_lib::workspaces::provisioning_id(owner, &key);
        prop_assert_eq!(id, core_lib::workspaces::provisioning_id(owner, &key));
        prop_assert_ne!(id, core_lib::workspaces::provisioning_id(owner, &(key + "x")));
        prop_assert!(core_lib::identifiers::assert_safe_schema_name(&schema_name(id)).is_ok());
    }
}

#[tokio::test]
async fn r12_workspace_routes_require_authentication() {
    use axum::{
        body::Body,
        http::{Request, StatusCode},
    };
    use tower::ServiceExt;
    for (method, path, body) in [
        (
            "GET",
            "/auth/workspaces/00000000-0000-0000-0000-000000000001",
            "",
        ),
        (
            "POST",
            "/auth/workspaces",
            r#"{"name":"Example","preferences":{"base_currency":"INR","country":"IN","fiscal_year_start_month":4,"business_type":"service"}}"#,
        ),
        ("GET", "/api/v1/preferences", ""),
        ("POST", "/auth/invitations/token/accept", ""),
    ] {
        let response = core_lib::app_router()
            .oneshot(
                Request::builder()
                    .method(method)
                    .uri(path)
                    .header("content-type", "application/json")
                    .body(Body::from(body))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::UNAUTHORIZED, "{path}");
    }
}
