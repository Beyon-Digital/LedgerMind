//! §7.6 operator approval — bound to exact inputs.
//!
//! `migration.approve` records the operator's consent for THIS operation
//! against the live coordinates at approval time: source watermark +
//! stream digest, the PASS parity report, the applied schema head, the
//! build identity, and the op's book. `migration.activate` re-derives
//! `cutover_intent_digest` from live state — any drift invalidates the
//! approval and marks the operation FAILED (changed input invalidates
//! approval, never a silent proceed).
//!
//! The workflow approval (`approval_id` in the payload) is additionally
//! verified + consumed inside this same UoW — the consent is a real
//! governed approval, not a string flag.

use sea_orm::{ConnectionTrait, DatabaseTransaction};
use uuid::Uuid;

use super::digest;
use super::error::MigrationError;
use super::operation;
use super::rowutil::{opt_str, req_i64, req_str, stmt};
use super::types::{ApprovalRow, MigrationOperation};
use crate::finance::commands::uow::Invocation;
use crate::finance::workflow::approval;
use crate::finance::workflow::types::ObservedFacts;

/// The build identifier bound into the approval — the running binary's
/// package version (no git sha is stamped in this build).
pub const BUILD_ID: &str = env!("CARGO_PKG_VERSION");

pub struct ApproveOutcome {
    pub approval_row: ApprovalRow,
}

/// Read + verify + consume the workflow approval and record the bound
/// consent row, then move the op to APPROVED_FOR_CUTOVER.
pub async fn approve(
    tx: &DatabaseTransaction,
    inv: &Invocation,
    op: &MigrationOperation,
    approval_id: Uuid,
) -> Result<ApproveOutcome, MigrationError> {
    if op.state != super::types::OperationState::Verified {
        return Err(MigrationError::forbidden(format!(
            "operation_state:{}",
            op.state.as_str()
        )));
    }
    // The parity gate: latest report must be PASS.
    let parity = super::verify::latest_report(tx, op.operation_id)
        .await?
        .ok_or_else(|| MigrationError::forbidden("parity_report_absent"))?;
    if parity.state != "PASS" {
        return Err(MigrationError::forbidden("parity_report_not_pass"));
    }

    // Bind the governed approval — it must cover THIS approve command's
    // intent material (operation + book), verified and consumed inside
    // the same UoW so consent can't be replayed.
    let ctx = &inv.context;
    let bound = digest::approve_intent_digest(
        &op.entity_id,
        &op.operation_id,
        inv.envelope.book_id.as_ref(),
    );
    let workflow_approval = approval::verify_binding(
        tx,
        ctx,
        inv,
        &approval_id,
        &bound,
        &ObservedFacts {
            source_version: Some(op.version),
            beneficiary_revision: None,
        },
    )
    .await
    .map_err(MigrationError::from)?;

    // Freeze the binding coordinates.
    let watermark = super::verify::current_watermark(tx).await?;
    let events = super::verify::source_stream(tx, watermark).await?;
    let source_digest = digest::event_stream_digest(&events);
    if watermark != op.source_high_water {
        return Err(MigrationError::forbidden(format!(
            "source_watermark_drift:{}:{}",
            op.source_high_water, watermark
        )));
    }
    if Some(source_digest.clone()) != op.plan_source_digest {
        return Err(MigrationError::forbidden("source_digest_drift"));
    }
    let schema_head = current_schema_head(tx).await?;
    let bound_digest = digest::cutover_intent_digest(
        &op.entity_id,
        &op.operation_id,
        op.book_id.as_ref(),
        watermark,
        &source_digest,
        &parity.report_id,
        schema_head.as_deref().unwrap_or(""),
        BUILD_ID,
    );

    let seq = next_approval_seq(tx, op.operation_id).await?;
    let approval_row = ApprovalRow {
        approval_row_id: digest::approval_identity(&op.operation_id, seq),
        operation_id: op.operation_id,
        seq,
        approval_id,
        bound_digest,
        source_high_water: watermark,
        source_digest,
        parity_report_id: parity.report_id,
        schema_head,
        build_id: BUILD_ID.to_string(),
        command_id: inv.command_id,
    };
    tx.execute(stmt(
        "INSERT INTO migration_approvals \
           (approval_row_id, operation_id, seq, approval_id, bound_digest, \
            source_high_water, source_digest, parity_report_id, schema_head, \
            build_id, op_version, command_id) \
         VALUES ($1::uuid,$2::uuid,$3,$4::uuid,$5,$6,$7,$8::uuid,$9,$10,$11,$12::uuid)",
        vec![
            approval_row.approval_row_id.to_string().into(),
            approval_row.operation_id.to_string().into(),
            approval_row.seq.into(),
            approval_row.approval_id.to_string().into(),
            approval_row.bound_digest.clone().into(),
            approval_row.source_high_water.into(),
            approval_row.source_digest.clone().into(),
            approval_row.parity_report_id.to_string().into(),
            approval_row.schema_head.clone().into(),
            approval_row.build_id.clone().into(),
            op.version.into(),
            approval_row.command_id.to_string().into(),
        ],
    ))
    .await
    .map_err(MigrationError::storage)?;

    operation::transition(
        tx,
        op.operation_id,
        &[super::types::OperationState::Verified],
        super::types::OperationState::ApprovedForCutover,
        "",
        vec![],
    )
    .await?;
    operation::record_step(tx, op.operation_id, &format!("approve:{seq}")).await?;
    approval::consume_binding(tx, ctx, inv, &workflow_approval)
        .await
        .map_err(MigrationError::from)?;
    Ok(ApproveOutcome { approval_row })
}

/// The recorded binding the activate path re-verifies (latest row).
pub async fn latest_approval(
    tx: &DatabaseTransaction,
    op: Uuid,
) -> Result<Option<ApprovalRow>, MigrationError> {
    let row = tx
        .query_one(stmt(
            "SELECT approval_row_id::text AS approval_row_id, \
               operation_id::text AS operation_id, seq::text AS seq, \
               approval_id::text AS approval_id, bound_digest, \
               source_high_water::text AS source_high_water, source_digest, \
               parity_report_id::text AS parity_report_id, schema_head, build_id, \
               command_id::text AS command_id \
             FROM migration_approvals WHERE operation_id = $1::uuid \
             ORDER BY migration_approvals.seq DESC LIMIT 1",
            vec![op.to_string().into()],
        ))
        .await
        .map_err(MigrationError::storage)?;
    row.map(|r| -> Result<ApprovalRow, MigrationError> {
        Ok(ApprovalRow {
            approval_row_id: req_uuid_str(&r, "approval_row_id")?,
            operation_id: req_uuid_str(&r, "operation_id")?,
            seq: req_i64(&r, "seq")?,
            approval_id: req_uuid_str(&r, "approval_id")?,
            bound_digest: req_str(&r, "bound_digest")?,
            source_high_water: req_i64(&r, "source_high_water")?,
            source_digest: req_str(&r, "source_digest")?,
            parity_report_id: req_uuid_str(&r, "parity_report_id")?,
            schema_head: opt_str(&r, "schema_head")?,
            build_id: req_str(&r, "build_id")?,
            command_id: req_uuid_str(&r, "command_id")?,
        })
    })
    .transpose()
}

fn req_uuid_str(r: &sea_orm::QueryResult, col: &str) -> Result<Uuid, MigrationError> {
    super::rowutil::req_uuid(opt_str(r, col)?, col)
}

/// Re-derive the live cutover digest and compare it to the recorded
/// binding. Drift = changed input = invalidated approval → the caller
/// marks the op FAILED.
pub async fn binding_still_valid(
    tx: &DatabaseTransaction,
    op: &MigrationOperation,
    approval: &ApprovalRow,
) -> Result<bool, MigrationError> {
    let watermark = super::verify::current_watermark(tx).await?;
    let events = super::verify::source_stream(tx, watermark).await?;
    let source_digest = digest::event_stream_digest(&events);
    let parity = match super::verify::latest_report(tx, op.operation_id).await? {
        Some(p) => p,
        None => return Ok(false),
    };
    let schema_head = current_schema_head(tx).await?;
    let live = digest::cutover_intent_digest(
        &op.entity_id,
        &op.operation_id,
        op.book_id.as_ref(),
        watermark,
        &source_digest,
        &parity.report_id,
        schema_head.as_deref().unwrap_or(""),
        BUILD_ID,
    );
    Ok(live == approval.bound_digest
        && watermark == approval.source_high_water
        && source_digest == approval.source_digest
        && parity.report_id == approval.parity_report_id
        && parity.state == "PASS")
}

/// Latest applied `seaql_migrations` version in this tenant schema.
async fn current_schema_head(tx: &DatabaseTransaction) -> Result<Option<String>, MigrationError> {
    if !super::ddl::table_exists(tx, "seaql_migrations").await? {
        return Ok(None);
    }
    let row = tx
        .query_one(stmt(
            "SELECT version FROM seaql_migrations ORDER BY version DESC LIMIT 1",
            vec![],
        ))
        .await
        .map_err(MigrationError::storage)?;
    match row {
        Some(r) => opt_str(&r, "version"),
        None => Ok(None),
    }
}

async fn next_approval_seq(tx: &DatabaseTransaction, op: Uuid) -> Result<i64, MigrationError> {
    let row = tx
        .query_one(stmt(
            "SELECT (COALESCE(MAX(seq), 0) + 1)::text AS s FROM migration_approvals \
             WHERE operation_id = $1::uuid",
            vec![op.to_string().into()],
        ))
        .await
        .map_err(MigrationError::storage)?
        .ok_or_else(|| MigrationError::dependency("approval_seq"))?;
    req_i64(&row, "s")
}
