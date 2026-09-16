//! GraphQL perimeter guards — port of `TenantContextRequired` +
//! `ScopeRequired` composed into one ordered check chain.
//!
//! Order mirrors the reference implementation exactly (both Strawberry
//! permission classes run ahead of any resolver body):
//!
//! 1. No resolved tenant context ⇒ `UNAUTHENTICATED`
//!    `"Missing authorization: no tenant context was resolved"`.
//! 2. `tenantId` argument ≠ context tenant ⇒ `FORBIDDEN`
//!    `"Authorization failure: tenantId does not match the authenticated
//!    tenant context"` (BOLA boundary).
//! 3. Any missing required scope ⇒ `FORBIDDEN`
//!    `"Authorization failure: required scope is not granted"` (deny-by-default
//!    RBAC).
//!
//! The shared guard instance carries no mutable per-request state; everything
//! is derived from the request-scoped [`super::PerimeterContext`] data, so the
//! guard is correct under concurrent execution.

use async_graphql::{Context, Guard, Result};
use async_graphql::ErrorExtensions;
use std::sync::Arc;

/// Verbatim reference error messages (golden-pinned).
pub const MSG_UNAUTHENTICATED: &str = "Missing authorization: no tenant context was resolved";
pub const MSG_TENANT_MISMATCH: &str =
    "Authorization failure: tenantId does not match the authenticated tenant context";
pub const MSG_SCOPE_DENIED: &str = "Authorization failure: required scope is not granted";

fn coded_error(message: &'static str, code: &'static str) -> async_graphql::Error {
    async_graphql::Error::new(message).extend_with(|_, extensions: &mut async_graphql::ErrorExtensionValues| {
        extensions.set("code", code);
    })
}

/// Per-operation required-scope table (Requirement 4.3) — deny-by-default.
pub const REQUIRED_SCOPES: &[(&str, &[&str])] = &[
    ("getAccountBalances", &["ledger:read"]),
    ("getTransactionLedger", &["ledger:read"]),
    ("getPrivateDocumentUrl", &["ledger:read"]),
    ("bookManualJournalEntry", &["ledger:write"]),
    ("overrideAiReconciliation", &["invoice:approve"]),
];

/// Composite perimeter guard enforcing auth → BOLA → RBAC in order.
///
/// Constructed per-field with the field's own `tenant_id` argument (the
/// async-graphql guard expression receives resolver arguments), so no
/// request-scoped mutable state is shared.
#[derive(Clone)]
pub struct PerimeterGuard {
    required_scopes: Arc<Vec<String>>,
    /// The operation's `tenantId` argument, if supplied.
    requested_tenant_id: Option<String>,
}

impl PerimeterGuard {
    pub fn new(required_scopes: &[&str], tenant_id: Option<async_graphql::ID>) -> Self {
        Self {
            required_scopes: Arc::new(
                required_scopes.iter().map(|s| (*s).to_string()).collect(),
            ),
            requested_tenant_id: tenant_id.map(|id| id.0),
        }
    }
}

impl Guard for PerimeterGuard {
    async fn check(&self, ctx: &Context<'_>) -> Result<()> {
        let perimeter = ctx
            .data::<crate::graphql::PerimeterContext>()
            .map_err(|_| coded_error(MSG_UNAUTHENTICATED, "UNAUTHENTICATED"))?;

        // Step 1: authentication happened at HTTP edge; absence ⇒ UNAUTHENTICATED.
        let Some(tenant) = perimeter.tenant_context.as_ref() else {
            return Err(coded_error(MSG_UNAUTHENTICATED, "UNAUTHENTICATED"));
        };

        // Step 2: BOLA — the operation's tenantId argument must equal the
        // resolved context's tenant_id (compared as strings so the ID scalar
        // and the context compare faithfully).
        if let Some(requested) = self.requested_tenant_id.as_deref() {
            if !requested.is_empty() && requested != tenant.tenant_id {
                return Err(coded_error(MSG_TENANT_MISMATCH, "FORBIDDEN"));
            }
        }

        // Step 3: deny-by-default scope enforcement.
        for required in self.required_scopes.iter() {
            if !tenant.scopes.iter().any(|granted| granted == required) {
                return Err(coded_error(MSG_SCOPE_DENIED, "FORBIDDEN"));
            }
        }

        Ok(())
    }
}
