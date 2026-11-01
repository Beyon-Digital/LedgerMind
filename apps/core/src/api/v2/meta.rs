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
use crate::api::v2::{ops, specs, tax, wire};
use crate::auth::TenantContext;
use crate::finance::authorization;
use crate::finance::commands::{authority, uow};
use crate::finance::identity;
use crate::AppState;

fn capability_row(
    op: &'static str,
    ctx: &authorization::types::ResolvedExecutionContext,
    internal: bool,
) -> Value {
    let pol = authority::policy_for(op);
    let caps: Vec<&str> = pol.map(|p| p.capabilities.to_vec()).unwrap_or_default();
    let missing: Vec<&str> = caps
        .iter()
        .copied()
        .filter(|c| !ctx.has_capability(c))
        .collect();
    let missing_tax_scope = matches!(
        op,
        crate::tax::profile::service::SAVE_OPERATION | crate::tax::gst::SAVE_OPERATION
    ) && !ctx.has_scope("tax:write");
    let available = !internal && missing.is_empty() && !missing_tax_scope;
    json!({
        "operation": op,
        "contract_version": pol.map(|p| p.contract_version).unwrap_or(1),
        "required_capabilities": caps,
        "required_scopes": if matches!(op, crate::tax::profile::service::SAVE_OPERATION | crate::tax::gst::SAVE_OPERATION) {
            vec!["tax:write"]
        } else {
            vec![]
        },
        "claim_required": pol.map(|p| p.claim_required).unwrap_or(false),
        "approval_bound": pol.map(|p| p.approval_bound).unwrap_or(false),
        "internal": internal,
        "available": available,
        "unavailable_reason": if internal {
            Some("internal_worker_operation")
        } else if !missing.is_empty() {
            Some("missing_capability")
        } else if missing_tax_scope {
            Some("missing_scope")
        } else {
            None
        },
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
    let mut operations: Vec<Value> = ops::OPS
        .iter()
        .chain(tax::OPS.iter())
        .map(|op| capability_row(op, &ctx, false))
        .collect();
    operations.extend(
        ops::INTERNAL
            .iter()
            .map(|op| capability_row(op, &ctx, true)),
    );
    let reads: Vec<Value> = ops::READS
        .iter()
        .chain(tax::READS.iter())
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
    inventory.push(json!({"operation":crate::tax::gst::SAVE_OPERATION,"domain":"tax","state":"draft_working_papers","mounted":true,"route":"/api/v2/finance/commands/tax.gst.draft.save","unavailable_reason":Value::Null}));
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

/// Principal + tenant from the JWT alone — provisioning endpoints must work
/// before any entity exists, so they cannot go through `resolve_rest`.
async fn requester(
    state: &AppState,
    headers: &HeaderMap,
) -> Result<(std::sync::Arc<crate::db::DbRegistry>, TenantContext, Uuid), ApiErr> {
    let registry = state
        .registry
        .clone()
        .ok_or_else(|| ApiErr::dependency("registry_not_configured"))?;
    let tenant = crate::api::tenant_context(state, headers)
        .await
        .map_err(ApiErr::from)?;
    let user_id = Uuid::parse_str(&tenant.user_id).map_err(|_| {
        ApiErr::new(
            "FORBIDDEN",
            "principal_not_catalog_uuid",
            "sign in with a catalog-bound identity",
        )
    })?;
    Ok((registry, tenant, user_id))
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
    let (registry, _tenant, user_id) = match requester(&state, &headers).await {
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
    match identity::create_organization(&registry, user_id, "rest", &key, &name).await {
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
    let (registry, _tenant, user_id) = match requester(&state, &headers).await {
        Ok(v) => v,
        Err(e) => return e.into_response(),
    };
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
    match identity::provision_company(&registry, user_id, "rest", &key, &req).await {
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
    let (registry, _tenant, user_id) = match requester(&state, &headers).await {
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
    let (registry, _tenant, user_id) = match requester(&state, &headers).await {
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
    let (registry, _tenant, user_id) = match requester(&state, &headers).await {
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
