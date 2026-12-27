//! HC04 meta surface — capability discovery, command-outcome recovery
//! (disconnect-safe idempotent lookup), catalog-level provisioning, and the
//! requester-scoped identity directory.
//!
//! Everything here is hand-written: provisioning is catalog-level (no entity
//! context exists yet), and outcomes/capabilities are meta operations rather
//! than domain commands.
#![allow(clippy::all)]

use axum::extract::{Path, State};
use axum::http::HeaderMap;
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::Router;
use serde_json::{json, Value};
use uuid::Uuid;

use crate::api::v2::wire::ApiErr;
use crate::api::v2::{activity, autonomy, inbox, needs_you, ops, payroll, specs, suite, tax, wire};
use crate::errors::AuthError;
use crate::finance::authorization;
use crate::finance::commands::{authority, uow};
use crate::finance::identity;
use crate::AppState;

/// Whether a command also asks for the tax write scope, beside its capability.
fn needs_tax_write(op: &str) -> bool {
    op.starts_with("tax.return.")
        || op.starts_with("tax.filing.")
        || op.starts_with("tax.gst.")
        || op == crate::tax::profile::service::SAVE_OPERATION
}

/// The capabilities an operation's handler asks for beside its authority row,
/// which grants on any one of its own.
fn also_needs(op: &str) -> &'static [&'static str] {
    use crate::tax::returns::settle;
    if op == settle::SETTLE_OPERATION || op == settle::REVERSE_OPERATION {
        &["entity:manage"]
    } else if op.starts_with("payroll.salary.") || op.starts_with("payroll.liability.") {
        &["payroll:read"]
    } else if op == crate::finance::payroll::pay::OP_CREATE_RUN {
        &["payment:prepare"]
    } else {
        &[]
    }
}

/// Whether an operation is available to the caller, and if not, why. Reason
/// precedence: internal worker op, missing capability, missing scope, then the
/// vault key (only for the operations that seal or open bank details). Pure, so
/// it is property-tested.
fn availability(
    op: &str,
    internal: bool,
    missing_capability: bool,
    missing_scope: bool,
    vault: crate::finance::vault::VaultReadiness,
) -> (bool, Option<&'static str>) {
    let reason = if internal {
        Some("internal_worker_operation")
    } else if missing_capability {
        Some("missing_capability")
    } else if missing_scope {
        Some("missing_scope")
    } else if crate::finance::vault::needs_key(op) {
        vault.reason()
    } else {
        None
    };
    (reason.is_none(), reason)
}

fn capability_row(
    op: &'static str,
    ctx: &authorization::types::ResolvedExecutionContext,
    internal: bool,
    vault: crate::finance::vault::VaultReadiness,
) -> Value {
    let pol = authority::policy_for(op);
    let mut caps: Vec<&str> = pol.map(|p| p.capabilities.to_vec()).unwrap_or_default();
    caps.extend(also_needs(op));
    let missing: Vec<&str> = caps
        .iter()
        .copied()
        .filter(|c| !ctx.has_capability(c))
        .collect();
    let tax_scope = needs_tax_write(op);
    let missing_tax_scope = tax_scope && !ctx.has_scope("tax:write");
    let (available, reason) =
        availability(op, internal, !missing.is_empty(), missing_tax_scope, vault);
    json!({
        "operation": op,
        "contract_version": pol.map(|p| p.contract_version).unwrap_or(1),
        "required_capabilities": caps,
        "required_scopes": if tax_scope {
            vec!["tax:write"]
        } else {
            vec![]
        },
        "claim_required": pol.map(|p| p.claim_required).unwrap_or(false),
        "approval_bound": pol.map(|p| p.approval_bound).unwrap_or(false),
        "internal": internal,
        "available": available,
        "unavailable_reason": reason,
        "missing_capabilities": missing,
    })
}

/// GET /api/v2/finance/capabilities — truthful per-op maturity for the caller's
/// resolved scope (never fabricated PASS: missing caps surface `unavailable_reason`).
async fn capabilities(State(state): State<AppState>, headers: HeaderMap) -> Response {
    let (_registry, ctx) = match wire::resolve(&state, &headers).await {
        Ok(v) => v,
        Err(e) => return e.into_response(),
    };
    let vault = crate::finance::vault::readiness();
    let mut operations: Vec<Value> = ops::OPS
        .iter()
        .chain(tax::OPS.iter())
        .chain(payroll::OPS.iter())
        .chain(activity::OPS.iter())
        .chain(needs_you::OPS.iter())
        .chain(autonomy::OPS.iter())
        .chain(inbox::OPS.iter())
        .chain(suite::OPS.iter())
        .map(|op| capability_row(op, &ctx, false, vault))
        .collect();
    operations.extend(
        ops::INTERNAL
            .iter()
            .chain(suite::INTERNAL.iter())
            .map(|op| capability_row(op, &ctx, true, vault)),
    );
    let reads: Vec<Value> = ops::READS
        .iter()
        .chain(tax::READS.iter())
        .chain(payroll::READS.iter())
        .chain(activity::READS.iter())
        .chain(needs_you::READS.iter())
        .chain(autonomy::READS.iter())
        .chain(inbox::READS.iter())
        .chain(suite::READS.iter())
        .chain(suite::members::READS.iter())
        .chain(suite::onboarding::READS.iter())
        .chain(suite::documents_out::READS.iter())
        .chain(suite::reporting::READS.iter())
        .chain(suite::purchase_credit::READS.iter())
        .map(|(dom, name, route)| {
            json!({
                "domain": dom,
                "name": name,
                "route": route,
                "mounted": true,
            })
        })
        .collect();
    let mut inventory: Vec<Value> = ops::INVENTORY
        .iter()
        .map(|(op, dom, state, route, reason)| {
            json!({
                "operation": op,
                "domain": dom,
                "state": state,
                "mounted": *state != "internal",
                "route": if route.is_empty() { Value::Null } else { json!(route) },
                "unavailable_reason": if reason.is_empty() { Value::Null } else { json!(reason) },
            })
        })
        .collect();
    inventory.push(json!({
        "operation": crate::tax::profile::service::SAVE_OPERATION,
        "domain": "tax",
        "state": "draft_configuration",
        "mounted": true,
        "route": "/api/v2/finance/commands/tax.profile.save",
        "unavailable_reason": Value::Null,
    }));
    for op in tax::CONFIGURATION_OPS {
        inventory.push(json!({
            "operation": op,
            "domain": op.split('.').next().unwrap_or("tax"),
            "state": "implemented",
            "mounted": true,
            "route": format!("/api/v2/finance/commands/{op}"),
            "unavailable_reason": Value::Null,
        }));
    }
    inventory.push(json!({"operation":crate::tax::gst::SAVE_OPERATION,"domain":"tax","state":"draft_working_papers","mounted":true,"route":"/api/v2/finance/commands/tax.gst.draft.save","unavailable_reason":Value::Null}));
    for op in activity::OPS
        .iter()
        .chain(needs_you::OPS.iter())
        .chain(autonomy::OPS.iter())
        .chain(inbox::OPS.iter())
    {
        // The agent commands belong to the copilot domain; the rest to their own.
        let domain = match op.split('.').next() {
            Some("agent") | None => "copilot",
            Some(domain) => domain,
        };
        inventory.push(json!({
            "operation": op,
            "domain": domain,
            "state": "implemented",
            "mounted": true,
            "route": format!("/api/v2/finance/commands/{op}"),
            "unavailable_reason": Value::Null,
        }));
    }
    for op in suite::OPS {
        let domain = op.split('.').next().unwrap_or("suite");
        let reason = if crate::finance::vault::needs_key(op) {
            vault.reason()
        } else {
            None
        };
        inventory.push(json!({
            "operation": op,
            "domain": domain,
            "state": "implemented",
            "mounted": true,
            "route": format!("/api/v2/finance/commands/{op}"),
            "unavailable_reason": reason,
        }));
    }
    wire::ok_json(json!({
        "scope": {
            "tenant_id": wire::uuid_json(&ctx.tenant_id()),
            "organization_id": wire::uuid_json(&ctx.organization_id()),
            "entity_id": wire::uuid_json(&ctx.entity_id()),
            "membership_id": wire::uuid_json(&ctx.membership_id()),
            "role": ctx.role(),
            "book_id": wire::opt_uuid_json(&ctx.book_id()),
            "granted_capabilities": ctx.capabilities(),
        },
        "operations": operations,
        "reads": reads,
        "inventory": inventory,
    }))
}

fn outcome_body(op: &str, out: &uow::ResolvedOutcome) -> Value {
    json!({
        "found": true,
        "operation": op,
        "receipt": wire::receipt_json(&out.receipt),
        "effects": wire::effects_json(&out.effects),
    })
}

/// GET /api/v2/finance/outcomes/{operation}/{idempotency_key} — command-result
/// recovery after a timed-out response; NEVER issue a new key.
async fn outcome_by_key(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path((operation, key)): Path<(String, String)>,
) -> Response {
    let (registry, ctx) = match wire::resolve(&state, &headers).await {
        Ok(v) => v,
        Err(e) => return e.into_response(),
    };
    match uow::resolve_outcome(&registry, &ctx, &operation, &key).await {
        Ok(Some(out)) => wire::ok_json(outcome_body(&operation, &out)),
        Ok(None) => wire::ok_json(json!({
            "found": false,
            "operation": operation,
            "idempotency_key": key,
            "status": "unknown_or_ambiguous",
        })),
        Err(e) => ApiErr::from(e).into_response(),
    }
}

/// GET /api/v2/finance/outcomes/by-id/{command_id} — recovery by command id.
async fn outcome_by_id(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(command_id): Path<Uuid>,
) -> Response {
    let (registry, ctx) = match wire::resolve(&state, &headers).await {
        Ok(v) => v,
        Err(e) => return e.into_response(),
    };
    match uow::resolve_by_command_id(&registry, &ctx, command_id).await {
        Ok(Some(out)) => wire::ok_json(outcome_body(out.receipt.operation.as_str(), &out)),
        Ok(None) => wire::ok_json(json!({
            "found": false,
            "command_id": wire::uuid_json(&command_id),
            "status": "unknown_or_ambiguous",
        })),
        Err(e) => ApiErr::from(e).into_response(),
    }
}

// --- catalog-level provisioning + identity directory -------------------------

/// Catalog identity, authenticated before any tenant membership exists.
/// Canonical tokens are verified against the configured issuer directly;
/// financial routes still resolve tenant membership through `wire::resolve`.
/// Dev/local sessions retain their existing claim-mapping guard.
async fn requester(
    state: &AppState,
    headers: &HeaderMap,
) -> Result<(std::sync::Arc<crate::db::DbRegistry>, Uuid, String), ApiErr> {
    let registry = state
        .registry
        .clone()
        .ok_or_else(|| ApiErr::dependency("registry_not_configured"))?;
    let (subject, issuer) =
        if let (None, Some(verifier)) = (state.local.as_deref(), state.auth_verifier.as_ref()) {
            let token = crate::api::bearer_token(headers)
                .ok_or_else(|| ApiErr::from(AuthError::Unauthorized("missing bearer token")))?;
            let user = verifier
                .verify(&token)
                .await
                .map_err(|_| ApiErr::from(AuthError::Unauthorized("invalid or expired token")))?;
            crate::auth::ensure_not_revoked(&registry, &user)
                .await
                .map_err(ApiErr::from)?;
            (
                user.central_identity_id().to_string(),
                verifier.issuer().to_string(),
            )
        } else {
            let tenant = crate::api::tenant_context(state, headers)
                .await
                .map_err(ApiErr::from)?;
            let issuer = state
                .local
                .as_deref()
                .map(|local| local.issuer.clone())
                .unwrap_or_else(|| "rest".to_string());
            (tenant.user_id, issuer)
        };
    let user_id = Uuid::parse_str(&subject).map_err(|_| {
        ApiErr::new(
            "FORBIDDEN",
            "principal_not_catalog_uuid",
            "sign in with a catalog-bound identity",
        )
    })?;
    // No workspace is named here, so no membership query says it.
    crate::auth::ensure_account_active(&registry, user_id)
        .await
        .map_err(ApiErr::from)?;
    Ok((registry, user_id, issuer))
}

fn provisioning_op_json(op: &identity::ProvisioningOperation) -> Value {
    json!({
        "id": wire::uuid_json(&op.id),
        "operation": op.operation,
        "state": op.state.as_str(),
        "completed_steps": op.completed_steps,
        "result_organization_id": wire::opt_uuid_json(&op.result_organization_id),
        "result_entity_id": wire::opt_uuid_json(&op.result_entity_id),
        "result_tenant_id": wire::opt_uuid_json(&op.result_tenant_id),
        "failure_code": op.failure_code,
        "failure_detail": op.failure_detail,
        "created_at": wire::dt_json(&op.created_at),
        "completed_at": wire::opt_dt_json(&op.completed_at),
    })
}

/// POST /api/v2/finance/identity/organizations
/// `{idempotency_key, payload:{name}}` → ProvisioningOperation.
async fn create_organization(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: axum::body::Bytes,
) -> Response {
    let (registry, user_id, issuer) = match requester(&state, &headers).await {
        Ok(v) => v,
        Err(e) => return e.into_response(),
    };
    let (key, payload) = match wire::envelope_body(&body) {
        Ok(v) => v,
        Err(e) => return e.into_response(),
    };
    let name = match wire::string_field(&payload, "name") {
        Ok(v) => v,
        Err(e) => return e.into_response(),
    };
    match identity::create_organization(&registry, user_id, &issuer, &key, &name).await {
        Ok(op) => wire::ok_json(provisioning_op_json(&op)),
        Err(e) => ApiErr::from(e).into_response(),
    }
}

/// POST /api/v2/finance/identity/provision-company
/// `{idempotency_key, payload:{organization, entity_display_name, preferences, accounting_timezone, country_pack_version?}}`.
async fn provision_company(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: axum::body::Bytes,
) -> Response {
    let (registry, user_id, issuer) = match requester(&state, &headers).await {
        Ok(v) => v,
        Err(e) => return e.into_response(),
    };
    // A hosted company is a Cloud workspace: same entitlement gate as
    // `POST /auth/workspaces`. A local runtime is never gated.
    if state.local.is_none() {
        if let Some(refusal) =
            crate::workspaces::http::require_cloud_entitlement(&registry, user_id).await
        {
            return refusal;
        }
    }
    let (key, payload) = match wire::envelope_body(&body) {
        Ok(v) => v,
        Err(e) => return e.into_response(),
    };
    let req = (|| -> Result<identity::ProvisionCompanyRequest, ApiErr> {
        Ok(identity::ProvisionCompanyRequest {
            organization: specs::decode_organizationtarget_v(
                payload
                    .get("organization")
                    .ok_or_else(|| ApiErr::invalid_field("organization", "required"))?,
            )?,
            entity_display_name: wire::string_field(&payload, "entity_display_name")?,
            preferences: specs::decode_preferences_v(
                payload
                    .get("preferences")
                    .ok_or_else(|| ApiErr::invalid_field("preferences", "required"))?,
            )?,
            accounting_timezone: wire::string_field(&payload, "accounting_timezone")?,
            country_pack_version: wire::opt_string_field(&payload, "country_pack_version")?,
        })
    })();
    let req = match req {
        Ok(v) => v,
        Err(e) => return e.into_response(),
    };
    match identity::provision_company(&registry, user_id, &issuer, &key, &req).await {
        Ok(op) => wire::ok_json(provisioning_op_json(&op)),
        Err(e) => ApiErr::from(e).into_response(),
    }
}

/// GET /api/v2/finance/identity/provisioning/{operation_id}
async fn provisioning_status(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(operation_id): Path<Uuid>,
) -> Response {
    let (registry, user_id, _issuer) = match requester(&state, &headers).await {
        Ok(v) => v,
        Err(e) => return e.into_response(),
    };
    match identity::operation(&registry, user_id, operation_id).await {
        Ok(op) => wire::ok_json(provisioning_op_json(&op)),
        Err(e) => ApiErr::from(e).into_response(),
    }
}

/// POST /api/v2/finance/identity/provisioning/{operation_id}/resume
async fn provisioning_resume(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(operation_id): Path<Uuid>,
) -> Response {
    let (registry, user_id, _issuer) = match requester(&state, &headers).await {
        Ok(v) => v,
        Err(e) => return e.into_response(),
    };
    match identity::resume_operation(&registry, user_id, operation_id).await {
        Ok(op) => wire::ok_json(provisioning_op_json(&op)),
        Err(e) => ApiErr::from(e).into_response(),
    }
}

fn entity_json(e: &identity::LegalEntity) -> Value {
    json!({
        "entity_id": wire::uuid_json(&e.entity_id),
        "organization_id": wire::uuid_json(&e.organization_id),
        "tenant_id": wire::uuid_json(&e.tenant_id),
        "display_name": e.display_name,
        "status": e.status.as_str(),
        "provisioning_operation_id": wire::opt_uuid_json(&e.provisioning_operation_id),
        "config_version": e.config_version,
        "version": e.version,
    })
}

/// GET /api/v2/finance/identity/entities — requester-scoped directory.
async fn entities(State(state): State<AppState>, headers: HeaderMap) -> Response {
    let (registry, user_id, _issuer) = match requester(&state, &headers).await {
        Ok(v) => v,
        Err(e) => return e.into_response(),
    };
    match identity::entities_for_user(&registry, user_id).await {
        Ok(list) => {
            wire::ok_json(json!({ "items": list.iter().map(entity_json).collect::<Vec<_>>() }))
        }
        Err(e) => ApiErr::from(e).into_response(),
    }
}

/// GET /api/v2/finance/identity/entity — the resolved entity for the
/// authenticated selection (header `x-entity-id` or the tenant's default).
async fn entity_self(State(state): State<AppState>, headers: HeaderMap) -> Response {
    let (registry, ctx) = match wire::resolve(&state, &headers).await {
        Ok(v) => v,
        Err(e) => return e.into_response(),
    };
    match identity::entity(&registry, ctx.entity_id()).await {
        Ok(e) => wire::ok_json(entity_json(&e)),
        Err(e) => ApiErr::from(e).into_response(),
    }
}

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/api/v2/finance/capabilities", get(capabilities))
        .route(
            "/api/v2/finance/outcomes/by-id/{command_id}",
            get(outcome_by_id),
        )
        .route(
            "/api/v2/finance/outcomes/{operation}/{idempotency_key}",
            get(outcome_by_key),
        )
        .route(
            "/api/v2/finance/identity/organizations",
            post(create_organization),
        )
        .route(
            "/api/v2/finance/identity/provision-company",
            post(provision_company),
        )
        .route(
            "/api/v2/finance/identity/provisioning/{operation_id}",
            get(provisioning_status),
        )
        .route(
            "/api/v2/finance/identity/provisioning/{operation_id}/resume",
            post(provisioning_resume),
        )
        .route("/api/v2/finance/identity/entities", get(entities))
        .route("/api/v2/finance/identity/entity", get(entity_self))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::finance::vault::{VaultReadiness, STORE_OPERATION};
    use proptest::prelude::*;

    fn arb_vault() -> impl Strategy<Value = VaultReadiness> {
        prop_oneof![
            Just(VaultReadiness::Ready),
            Just(VaultReadiness::NotConfigured),
            Just(VaultReadiness::KeyInvalid),
        ]
    }

    // Property 8: capability availability. An operation is available exactly
    // when it is not internal, nothing is missing, and (for the bank-detail
    // store only) the vault is ready; the reason is present exactly when it is
    // unavailable and follows the documented precedence.
    // Validates: Requirements 5.4
    proptest! {
        #![proptest_config(ProptestConfig { cases: 256, failure_persistence: None, ..ProptestConfig::default() })]
        #[test]
        fn availability_follows_the_precedence(
            internal in any::<bool>(),
            missing_cap in any::<bool>(),
            missing_scope in any::<bool>(),
            store in any::<bool>(),
            vault in arb_vault(),
        ) {
            let op = if store { STORE_OPERATION } else { "journal.post" };
            let (available, reason) = availability(op, internal, missing_cap, missing_scope, vault);
            let vault_blocks = store && vault != VaultReadiness::Ready;
            prop_assert_eq!(available, !internal && !missing_cap && !missing_scope && !vault_blocks);
            prop_assert_eq!(reason.is_some(), !available);
            let expected = if internal {
                Some("internal_worker_operation")
            } else if missing_cap {
                Some("missing_capability")
            } else if missing_scope {
                Some("missing_scope")
            } else if vault_blocks {
                vault.reason()
            } else {
                None
            };
            prop_assert_eq!(reason, expected);
        }
    }

    #[test]
    fn the_vault_only_affects_the_bank_detail_store() {
        for vault in [VaultReadiness::NotConfigured, VaultReadiness::KeyInvalid] {
            assert!(availability("journal.post", false, false, false, vault).0);
            assert!(!availability(STORE_OPERATION, false, false, false, vault).0);
        }
        assert_eq!(
            availability(
                STORE_OPERATION,
                false,
                false,
                false,
                VaultReadiness::NotConfigured
            )
            .1,
            Some("vault_not_configured")
        );
        assert_eq!(
            availability(
                STORE_OPERATION,
                false,
                false,
                false,
                VaultReadiness::KeyInvalid
            )
            .1,
            Some("vault_key_invalid")
        );
    }
}
