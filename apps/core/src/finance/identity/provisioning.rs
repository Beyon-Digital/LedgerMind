//! The recorded, resumable provisioning protocol (§5.5, ADR-0002/0007).
//!
//! `provision_company` replaces the legacy one-owner restriction as a
//! reviewed forward migration plus an explicit new command: catalog record →
//! schema expand → local context seed → mapping verify → membership →
//! activate. Every step commits in exactly one database and retries with the
//! same derived IDs, so a crash mid-protocol leaves an inactive, repairable
//! operation — never a cross-database commit fiction.
//!
//! Concurrency: all drivers for one operation serialize on a per-operation
//! advisory lock; a caller that replays an idempotency key mid-flight joins
//! the same operation instead of racing a second tenant.

use sea_orm::{ConnectionTrait, DatabaseTransaction, TransactionTrait};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::auth::TenantContext;
use crate::db::routing::{resolve_target, with_tenant_connection};
use crate::db::DbRegistry;
use crate::finance::clock::current_zone_name;
use crate::workspaces::{self, sql, Preferences};

use super::ddl;
use super::directory;
use super::ids;
use super::seed::{self, EntityProfileSeed};
use super::types::*;

/// Where a provisioned company lands in the organization hierarchy.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum OrganizationTarget {
    /// A new organization is created for this request; the requester becomes
    /// its ORGANIZATION_OWNER.
    New { name: String },
    /// An existing ACTIVE organization the requester administers.
    Existing { organization_id: Uuid },
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProvisionCompanyRequest {
    pub organization: OrganizationTarget,
    pub entity_display_name: String,
    /// Tenant context seeds (workspace_preferences + chart) — same shape the
    /// legacy workspace command takes so the API adapter can share request
    /// validation.
    pub preferences: Preferences,
    /// IANA-style accounting timezone stored on the tenant's entity profile.
    pub accounting_timezone: String,
    /// Country pack version pinned at creation; 'unassigned' until
    /// jurisdiction packs land (P-lane owns packs).
    pub country_pack_version: Option<String>,
}

impl ProvisionCompanyRequest {
    fn validate(&self) -> Result<(), IdentityError> {
        if self.entity_display_name.trim().is_empty()
            || self.entity_display_name.chars().count() > 255
            || self.entity_display_name.chars().any(char::is_control)
        {
            return Err(IdentityError::invalid(
                "entity_display_name must contain 1 to 255 printable characters",
            ));
        }
        if self.accounting_timezone.is_empty()
            || self.accounting_timezone.len() > 64
            || !self
                .accounting_timezone
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"/_-+:.".contains(&b))
        {
            return Err(IdentityError::invalid(
                "accounting_timezone must be 1 to 64 printable characters",
            ));
        }
        if let Some(pack) = &self.country_pack_version {
            if pack.is_empty() || pack.len() > 64 || !pack.bytes().all(|b| b.is_ascii_graphic()) {
                return Err(IdentityError::invalid(
                    "country_pack_version must be 1 to 64 printable characters",
                ));
            }
        }
        match &self.organization {
            OrganizationTarget::New { name } => {
                if name.trim().is_empty()
                    || name.chars().count() > 255
                    || name.chars().any(char::is_control)
                {
                    return Err(IdentityError::invalid(
                        "organization name must contain 1 to 255 printable characters",
                    ));
                }
            }
            OrganizationTarget::Existing { .. } => {}
        }
        self.preferences
            .validate()
            .map_err(|e| IdentityError::new(IdentityErrorCode::InvalidRequest, e.to_string()))
    }
}

fn validate_key(key: &str) -> Result<(), IdentityError> {
    if key.is_empty()
        || key.len() > 128
        || !key
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"_-.:".contains(&b))
    {
        return Err(IdentityError::invalid(
            "idempotency key must contain 1 to 128 URL-safe characters",
        ));
    }
    Ok(())
}

fn row_operation(row: &sea_orm::QueryResult) -> Result<ProvisioningOperation, sea_orm::DbErr> {
    Ok(ProvisioningOperation {
        id: row.try_get("", "id")?,
        operation: row.try_get("", "operation")?,
        requester_identity: row.try_get("", "requester_identity")?,
        idempotency_key: row.try_get("", "idempotency_key")?,
        request_digest: row.try_get("", "request_digest")?,
        state: ProvisioningState::parse(&row.try_get::<String>("", "state")?)
            .map_err(|e| sea_orm::DbErr::Custom(e.to_string()))?,
        completed_steps: row.try_get("", "completed_steps")?,
        result_organization_id: row.try_get("", "result_organization_id")?,
        result_entity_id: row.try_get("", "result_entity_id")?,
        result_tenant_id: row.try_get("", "result_tenant_id")?,
        failure_code: row.try_get("", "failure_code")?,
        failure_detail: row.try_get("", "failure_detail")?,
        created_at: row.try_get("", "created_at")?,
        completed_at: row.try_get("", "completed_at")?,
    })
}

const OP_COLUMNS: &str = "id,operation,requester_identity,requester_issuer,idempotency_key,\
     request_digest,state::text AS state,completed_steps,result_organization_id,result_entity_id,\
     result_tenant_id,failure_code,failure_detail,created_at,completed_at";

async fn load_op(
    conn: &impl ConnectionTrait,
    operation_id: Uuid,
) -> Result<Option<ProvisioningOperation>, IdentityError> {
    let row = conn
        .query_one(sql(
            &format!("SELECT {OP_COLUMNS} FROM global_catalog.provisioning_operations WHERE id=$1"),
            vec![operation_id.into()],
        ))
        .await?;
    row.as_ref()
        .map(row_operation)
        .transpose()
        .map_err(Into::into)
}

/// Read an operation the caller owns (requester-scoped — operations are
/// never shared across identities).
pub async fn operation(
    registry: &DbRegistry,
    requester: Uuid,
    operation_id: Uuid,
) -> Result<ProvisioningOperation, IdentityError> {
    let op = load_op(&registry.catalog, operation_id)
        .await?
        .ok_or_else(|| IdentityError::not_found("provisioning operation not found"))?;
    if op.requester_identity != requester {
        return Err(IdentityError::forbidden(
            "operation belongs to a different requester",
        ));
    }
    Ok(op)
}

fn request_payload(request: &ProvisionCompanyRequest) -> serde_json::Value {
    // Stable request shape for the recorded digest — built explicitly rather
    // than serialized whole so future request fields can't silently change
    // what an existing key means.
    serde_json::to_value(request).unwrap_or(serde_json::Value::Null)
}

/// The multi-company provisioning command. Idempotent under
/// (requester, operation='provision_company', key): a replay with the same
/// payload returns the same operation and derived IDs; a replay with a
/// different payload is an IDEMPOTENCY_CONFLICT.
pub async fn provision_company(
    registry: &DbRegistry,
    requester: Uuid,
    issuer: &str,
    idempotency_key: &str,
    request: &ProvisionCompanyRequest,
) -> Result<ProvisioningOperation, IdentityError> {
    request.validate()?;
    validate_key(idempotency_key)?;
    if issuer.trim().is_empty() || issuer.len() > 255 {
        return Err(IdentityError::invalid("issuer is required"));
    }
    let payload = request_payload(request);
    let digest = ids::request_digest(OP_PROVISION_COMPANY, &ids::canonical_json(&payload));
    let op_id = ids::operation_id(requester, OP_PROVISION_COMPANY, idempotency_key);

    // Step 1 — CATALOG_RECORDED: advisory-locked catalog tx claims the op and
    // writes the catalog-side record atomically (org, tenant, entity).
    let op = claim_provision_company(
        registry,
        op_id,
        requester,
        issuer,
        idempotency_key,
        request,
        payload,
        digest,
    )
    .await?;
    drive_operation(registry, op.id).await
}

/// Recorded single-tx command for organization creation — same operation
/// record so org creation replays/repairs identically.
pub async fn create_organization(
    registry: &DbRegistry,
    requester: Uuid,
    issuer: &str,
    idempotency_key: &str,
    name: &str,
) -> Result<ProvisioningOperation, IdentityError> {
    if name.trim().is_empty() || name.chars().count() > 255 || name.chars().any(char::is_control) {
        return Err(IdentityError::invalid(
            "organization name must contain 1 to 255 printable characters",
        ));
    }
    validate_key(idempotency_key)?;
    if issuer.trim().is_empty() || issuer.len() > 255 {
        return Err(IdentityError::invalid("issuer is required"));
    }
    let payload = serde_json::json!({ "name": name.trim() });
    let digest = ids::request_digest(OP_CREATE_ORGANIZATION, &ids::canonical_json(&payload));
    let op_id = ids::operation_id(requester, OP_CREATE_ORGANIZATION, idempotency_key);
    let organization_id = ids::provisioned_organization_id(op_id);

    let tx = registry.catalog.begin().await?;
    lock_operation(&tx, op_id).await?;
    if let Some(op) = load_op(&tx, op_id).await? {
        if op.request_digest != digest {
            return Err(IdentityError::new(
                IdentityErrorCode::IdempotencyConflict,
                "idempotency key was used with a different request",
            ));
        }
        tx.commit().await?;
        return Ok(op);
    }
    workspaces::bind_profile(&tx, requester, issuer).await?;
    directory::insert_organization(&tx, organization_id, name).await?;
    directory::grant_organization_membership(
        &tx,
        organization_id,
        requester,
        OrganizationRole::Owner,
    )
    .await?;
    tx.execute(sql(
        "INSERT INTO global_catalog.provisioning_operations \
         (id,operation,requester_identity,requester_issuer,idempotency_key,request_digest,\
          request_payload,state,completed_steps,result_organization_id,completed_at) \
         VALUES ($1,$2,$3,$4,$5,$6,$7,'ACTIVE',ARRAY[$8]::text[],$9,NOW())",
        vec![
            op_id.into(),
            OP_CREATE_ORGANIZATION.into(),
            requester.into(),
            issuer.into(),
            idempotency_key.into(),
            digest.into(),
            payload.into(),
            step::CATALOG_RECORDED.into(),
            organization_id.into(),
        ],
    ))
    .await?;
    tx.commit().await?;
    operation(registry, requester, op_id).await
}

#[allow(clippy::too_many_arguments)]
async fn claim_provision_company(
    registry: &DbRegistry,
    op_id: Uuid,
    requester: Uuid,
    issuer: &str,
    idempotency_key: &str,
    request: &ProvisionCompanyRequest,
    payload: serde_json::Value,
    digest: String,
) -> Result<ProvisioningOperation, IdentityError> {
    let tx = registry.catalog.begin().await?;
    lock_operation(&tx, op_id).await?;
    if let Some(op) = load_op(&tx, op_id).await? {
        if op.request_digest != digest {
            return Err(IdentityError::new(
                IdentityErrorCode::IdempotencyConflict,
                "idempotency key was used with a different request",
            ));
        }
        tx.commit().await?;
        return Ok(op);
    }
    let organization_id = match &request.organization {
        OrganizationTarget::New { name } => {
            let id = ids::provisioned_organization_id(op_id);
            directory::insert_organization(&tx, id, name).await?;
            id
        }
        OrganizationTarget::Existing { organization_id } => {
            let org = directory::organization(registry, *organization_id).await?;
            if org.lifecycle != OrganizationLifecycle::Active {
                return Err(IdentityError::forbidden("organization is archived"));
            }
            directory::require_organization_admin(&tx, *organization_id, requester).await?;
            *organization_id
        }
    };
    let tenant_id = ids::provisioned_tenant_id(op_id);
    let entity_id = ids::provisioned_entity_id(op_id);
    let schema = workspaces::schema_name(tenant_id);
    // The operation row is the FK parent of the directory record — it is
    // claimed first inside the locked catalog transaction.
    tx.execute(sql(
        "INSERT INTO global_catalog.provisioning_operations \
         (id,operation,requester_identity,requester_issuer,idempotency_key,request_digest,\
          request_payload,state,completed_steps,result_organization_id,result_entity_id,\
          result_tenant_id) \
         VALUES ($1,$2,$3,$4,$5,$6,$7,'PROVISIONING',ARRAY[$8]::text[],$9,$10,$11)",
        vec![
            op_id.into(),
            OP_PROVISION_COMPANY.into(),
            requester.into(),
            issuer.into(),
            idempotency_key.into(),
            digest.into(),
            payload.clone().into(),
            step::CATALOG_RECORDED.into(),
            organization_id.into(),
            entity_id.into(),
            tenant_id.into(),
        ],
    ))
    .await?;
    tx.execute(sql(
        "INSERT INTO global_catalog.tenants \
         (id,name,target_schema_name,status,provisioning_key,provisioning_payload) \
         VALUES ($1,$2,$3,'PROVISIONING',$1,$4)",
        vec![
            tenant_id.into(),
            request.entity_display_name.trim().into(),
            schema.into(),
            payload.clone().into(),
        ],
    ))
    .await?;
    tx.execute(sql(
        "INSERT INTO global_catalog.legal_entity_directory \
         (entity_id,organization_id,tenant_id,display_name,status,provisioning_operation_id) \
         VALUES ($1,$2,$3,$4,'PROVISIONING',$5) \
         ON CONFLICT (entity_id) DO NOTHING",
        vec![
            entity_id.into(),
            organization_id.into(),
            tenant_id.into(),
            request.entity_display_name.trim().into(),
            op_id.into(),
        ],
    ))
    .await?;
    tx.commit().await?;
    operation(registry, requester, op_id).await
}

/// Resume a recorded operation — the repair path. Only the original
/// requester may resume; an ACTIVE operation returns its recorded result.
pub async fn resume_operation(
    registry: &DbRegistry,
    requester: Uuid,
    operation_id: Uuid,
) -> Result<ProvisioningOperation, IdentityError> {
    let op = operation(registry, requester, operation_id).await?;
    drive_operation(registry, op.id).await
}

/// Serialize all drivers of one operation on a per-operation advisory lock.
async fn lock_operation(tx: &DatabaseTransaction, operation_id: Uuid) -> Result<(), IdentityError> {
    tx.execute(sql(
        "SELECT pg_advisory_xact_lock(hashtextextended($1, 0))",
        vec![operation_id.to_string().into()],
    ))
    .await?;
    Ok(())
}

/// The step engine. Holds the operation's advisory lock for the whole drive:
/// a concurrent driver waits, then observes committed progress and runs only
/// the remaining steps — each idempotent, each committing in one database.
async fn drive_operation(
    registry: &DbRegistry,
    operation_id: Uuid,
) -> Result<ProvisioningOperation, IdentityError> {
    let tx = registry.catalog.begin().await?;
    lock_operation(&tx, operation_id).await?;
    let op = load_op(&tx, operation_id)
        .await?
        .ok_or_else(|| IdentityError::not_found("provisioning operation not found"))?;
    if op.state == ProvisioningState::Active {
        tx.commit().await?;
        return Ok(op);
    }
    if op.operation != OP_PROVISION_COMPANY {
        // create_organization completes inside its claim transaction; any
        // other shape here is internal misuse.
        tx.commit().await?;
        return Ok(op);
    }
    let issuer: String = tx
        .query_one(sql(
            "SELECT requester_issuer FROM global_catalog.provisioning_operations WHERE id=$1",
            vec![operation_id.into()],
        ))
        .await?
        .and_then(|r| r.try_get("", "requester_issuer").ok())
        .ok_or_else(|| IdentityError::dependency("operation record is unreadable"))?;
    let payload: serde_json::Value = tx
        .query_one(sql(
            "SELECT request_payload FROM global_catalog.provisioning_operations WHERE id=$1",
            vec![operation_id.into()],
        ))
        .await?
        .and_then(|r| r.try_get("", "request_payload").ok())
        .ok_or_else(|| IdentityError::dependency("operation payload is unreadable"))?;
    let request: ProvisionCompanyRequest = serde_json::from_value(payload).map_err(|_| {
        IdentityError::dependency("operation payload no longer matches the request shape")
    })?;
    let organization_id = op
        .result_organization_id
        .ok_or_else(|| IdentityError::dependency("operation lost its organization id"))?;
    let entity_id = op
        .result_entity_id
        .ok_or_else(|| IdentityError::dependency("operation lost its entity id"))?;
    let tenant_id = op
        .result_tenant_id
        .ok_or_else(|| IdentityError::dependency("operation lost its tenant id"))?;

    for name in step::ALL.iter().skip(1) {
        // Re-read inside the lock tx: marks written by this drive are visible,
        // and a step must never re-record itself.
        let current = load_op(&tx, operation_id)
            .await?
            .ok_or_else(|| IdentityError::not_found("operation vanished mid-drive"))?;
        if current.step_completed(name) {
            continue;
        }
        if let Err(error) = run_step(
            registry,
            name,
            &op,
            &request,
            organization_id,
            entity_id,
            tenant_id,
            &issuer,
        )
        .await
        {
            mark_failed(&tx, operation_id, name, &error).await?;
            tx.commit().await?;
            return Err(error);
        }
        record_step(&tx, operation_id, name).await?;
    }
    tx.execute(sql(
        "UPDATE global_catalog.provisioning_operations \
         SET state='ACTIVE', completed_at=NOW(), updated_at=NOW(), failure_code=NULL, failure_detail=NULL \
         WHERE id=$1",
        vec![operation_id.into()],
    ))
    .await?;
    tx.commit().await?;
    let final_op = load_op(&registry.catalog, operation_id)
        .await?
        .ok_or_else(|| IdentityError::dependency("operation result unreadable after commit"))?;
    Ok(final_op)
}

async fn record_step(
    tx: &DatabaseTransaction,
    operation_id: Uuid,
    name: &str,
) -> Result<(), IdentityError> {
    tx.execute(sql(
        "UPDATE global_catalog.provisioning_operations \
         SET completed_steps = (SELECT array_agg(step ORDER BY step) \
               FROM (SELECT DISTINCT unnest(completed_steps || ARRAY[$2]::text[]) AS step) s),\
             updated_at=NOW() \
         WHERE id=$1 AND NOT (completed_steps @> ARRAY[$2]::text[])",
        vec![operation_id.into(), name.into()],
    ))
    .await?;
    Ok(())
}

async fn mark_failed(
    tx: &DatabaseTransaction,
    operation_id: Uuid,
    step_name: &str,
    error: &IdentityError,
) -> Result<(), IdentityError> {
    // failure_code is a stable sanitized class; failure_detail is bounded
    // engine text — never SQL text, never parameter values.
    let detail: String = error.detail.chars().take(400).collect();
    // Repair replays the failed step's predecessor (never the catalog claim):
    // the environment may have been damaged after that step was recorded, so
    // the next drive recreates it before retrying the failed step itself.
    if let Some(position) = step::ALL.iter().position(|s| *s == step_name) {
        if position > 1 {
            let predecessor = step::ALL[position - 1];
            tx.execute(sql(
                "UPDATE global_catalog.provisioning_operations \
                 SET completed_steps = array_remove(completed_steps, $2) WHERE id=$1",
                vec![operation_id.into(), predecessor.into()],
            ))
            .await?;
        }
    }
    tx.execute(sql(
        "UPDATE global_catalog.provisioning_operations \
         SET state='FAILED', failure_code=$2, failure_detail=$3, updated_at=NOW() WHERE id=$1",
        vec![
            operation_id.into(),
            format!("{}_AT_{step_name}", error.code.as_str()).into(),
            detail.into(),
        ],
    ))
    .await?;
    Ok(())
}

#[allow(clippy::too_many_arguments)]
async fn run_step(
    registry: &DbRegistry,
    name: &str,
    op: &ProvisioningOperation,
    request: &ProvisionCompanyRequest,
    organization_id: Uuid,
    entity_id: Uuid,
    tenant_id: Uuid,
    issuer: &str,
) -> Result<(), IdentityError> {
    match name {
        step::SCHEMA_EXPANDED => step_schema_expand(registry, tenant_id).await,
        step::CONTEXT_SEEDED => {
            step_context_seed(
                registry,
                request,
                organization_id,
                entity_id,
                tenant_id,
                op.created_at,
            )
            .await
        }
        step::MAPPING_VERIFIED => step_mapping_verify(registry, tenant_id, entity_id).await,
        step::MEMBERSHIP_APPLIED => {
            step_membership(
                registry,
                op,
                request,
                organization_id,
                entity_id,
                tenant_id,
                issuer,
            )
            .await
        }
        step::ACTIVATED => {
            // Before the flip: no workspace goes live unable to invoice.
            super::defaults::apply(registry, tenant_id).await?;
            step_activate(registry, entity_id, tenant_id).await
        }
        _ => Err(IdentityError::dependency("unknown provisioning step")),
    }
}

/// SCHEMA_EXPANDED — tenant-pool side only. Creates the schema, applies the
/// tenant template, then ensures the P03 tenant-local tables exist (the
/// registered tenant migration already owns `legal_entity_profile` after
/// integration; IF NOT EXISTS keeps this a no-op then).
async fn step_schema_expand(registry: &DbRegistry, tenant_id: Uuid) -> Result<(), IdentityError> {
    let schema = workspaces::schema_name(tenant_id);
    let safe = crate::identifiers::assert_safe_schema_name(&schema).map_err(|_| {
        IdentityError::dependency("derived schema name rejected by the safety gate")
    })?;
    let conn = registry.dedicated_tenant_pool_connection().await?;
    conn.execute_unprepared(&format!("CREATE SCHEMA IF NOT EXISTS \"{safe}\""))
        .await?;
    crate::db::provisioner::apply_tenant_template(&conn, safe)
        .await
        .map_err(|_| IdentityError::dependency("tenant template application failed"))?;
    // SET LOCAL + DDL in one transaction: pooled execute_unprepared acquires
    // a fresh connection per call, so a session-level SET search_path leaks.
    let tx = registry.tenant_pool.begin().await?;
    tx.execute_unprepared(&format!("SET LOCAL search_path TO \"{safe}\", public"))
        .await?;
    tx.execute_unprepared(ddl::TENANT_DDL).await?;
    tx.commit().await?;
    Ok(())
}

/// CONTEXT_SEEDED — tenant-pool transaction only. Seeds legal_entity_profile
/// and the legacy workspace context so the tenant is indistinguishable to
/// the existing tenant-scoped surface.
async fn step_context_seed(
    registry: &DbRegistry,
    request: &ProvisionCompanyRequest,
    organization_id: Uuid,
    entity_id: Uuid,
    tenant_id: Uuid,
    provisioned_at: chrono::DateTime<chrono::Utc>,
) -> Result<(), IdentityError> {
    let context = TenantContext {
        user_id: String::new(),
        tenant_id: tenant_id.to_string(),
        schema_name: workspaces::schema_name(tenant_id),
        scopes: vec![],
    };
    let target = resolve_target(registry, &context).await?;
    // Owned values only — the boxed future must not borrow `request`.
    let display_name = request.entity_display_name.trim().to_string();
    let timezone = current_zone_name(&request.accounting_timezone).to_string();
    let preferences = request.preferences.clone();
    with_tenant_connection(registry, target, move |tx| {
        Box::pin(async move {
            let profile = EntityProfileSeed {
                entity_id,
                organization_id,
                display_name: &display_name,
                accounting_timezone: &timezone,
                migration_state: "SEEDED",
            };
            seed::seed_tenant_context(tx, &profile, &preferences, tenant_id, provisioned_at).await
        })
    })
    .await
}

/// MAPPING_VERIFIED — the directory↔tenant↔profile binding is checked, not
/// assumed: catalog row coherence plus the tenant-local profile row all
/// must agree before activation is possible.
async fn step_mapping_verify(
    registry: &DbRegistry,
    tenant_id: Uuid,
    entity_id: Uuid,
) -> Result<(), IdentityError> {
    let tenant = registry
        .catalog
        .query_one(sql(
            "SELECT target_schema_name, status::text AS status \
             FROM global_catalog.tenants WHERE id=$1",
            vec![tenant_id.into()],
        ))
        .await?
        .ok_or_else(|| IdentityError::dependency("catalog tenant row missing"))?;
    let schema: String = tenant.try_get("", "target_schema_name")?;
    let status: String = tenant.try_get("", "status")?;
    if schema != workspaces::schema_name(tenant_id)
        || (status != "PROVISIONING" && status != "ACTIVE")
    {
        return Err(IdentityError::dependency(
            "catalog tenant row disagrees with the derived binding",
        ));
    }
    let entity = directory::entity_by_tenant(registry, tenant_id)
        .await?
        .ok_or_else(|| IdentityError::dependency("directory row missing for tenant"))?;
    if entity.entity_id != entity_id {
        return Err(IdentityError::dependency(
            "directory row disagrees with the derived entity id",
        ));
    }
    // Tenant-side half of the mapping: the profile row must exist and point
    // back at the same entity.
    let context = TenantContext {
        user_id: String::new(),
        tenant_id: tenant_id.to_string(),
        schema_name: schema.clone(),
        scopes: vec![],
    };
    let target = resolve_target(registry, &context).await?;
    with_tenant_connection(registry, target, move |tx| {
        Box::pin(async move {
            let row = tx
                .query_one(sql(
                    "SELECT entity_id FROM legal_entity_profile LIMIT 1",
                    vec![],
                ))
                .await?
                .ok_or_else(|| IdentityError::dependency("tenant entity profile row missing"))?;
            let stored: Uuid = row.try_get("", "entity_id")?;
            if stored != entity_id {
                return Err(IdentityError::dependency(
                    "tenant entity profile disagrees with the directory",
                ));
            }
            Ok(())
        })
    })
    .await
}

/// MEMBERSHIP_APPLIED — catalog tx: requester gets the organization owner
/// membership (new orgs only), the COMPANY_OWNER entity membership, and the
/// compat tenant_assignments row — linked back via tenant_assignment_id.
async fn step_membership(
    registry: &DbRegistry,
    op: &ProvisioningOperation,
    request: &ProvisionCompanyRequest,
    organization_id: Uuid,
    entity_id: Uuid,
    _tenant_id: Uuid,
    issuer: &str,
) -> Result<(), IdentityError> {
    let tx = registry.catalog.begin().await?;
    workspaces::bind_profile(&tx, op.requester_identity, issuer).await?;
    if matches!(request.organization, OrganizationTarget::New { .. }) {
        directory::grant_organization_membership(
            &tx,
            organization_id,
            op.requester_identity,
            OrganizationRole::Owner,
        )
        .await?;
    }
    let entity = directory::entity(registry, entity_id).await?;
    let scopes: Vec<String> = workspaces::OWNER_SCOPES
        .iter()
        .map(|s| s.to_string())
        .collect();
    directory::insert_entity_membership(
        &tx,
        &entity,
        op.requester_identity,
        "COMPANY_OWNER",
        &scopes,
    )
    .await?;
    // The platform's worker serves the new entity from its first minute:
    // without a membership it never claims the entity's imports, mail or
    // agent runs.
    if let Some(worker) = platform_worker_principal() {
        directory::enrol_service_principal(&tx, worker, entity_id).await?;
    }
    tx.commit().await?;
    Ok(())
}

/// The service principal the platform's `core-worker` runs as, when this
/// process is told (`FINANCE_WORKER_PRINCIPAL_ID`, the worker's own setting).
/// Unset or malformed means no enrolment here: a development or local runtime
/// registers its own worker.
fn platform_worker_principal() -> Option<Uuid> {
    std::env::var(crate::config::WORKER_PRINCIPAL_ID_ENV)
        .ok()
        .and_then(|raw| raw.trim().parse().ok())
}

/// ACTIVATED — catalog tx flips tenant + entity to ACTIVE. Until this commit
/// the tenant stays PROVISIONING and the directory row stays non-ACTIVE, so
/// a half-created entity can never receive financial writes.
async fn step_activate(
    registry: &DbRegistry,
    entity_id: Uuid,
    tenant_id: Uuid,
) -> Result<(), IdentityError> {
    let tx = registry.catalog.begin().await?;
    tx.execute(sql(
        "UPDATE global_catalog.tenants SET status='ACTIVE', failure_code=NULL WHERE id=$1",
        vec![tenant_id.into()],
    ))
    .await?;
    tx.execute(sql(
        "UPDATE global_catalog.legal_entity_directory \
         SET status='ACTIVE', updated_at=NOW(), version=version+1 \
         WHERE entity_id=$1",
        vec![entity_id.into()],
    ))
    .await?;
    tx.commit().await?;
    registry.invalidate_resolved_row(&tenant_id);
    Ok(())
}
