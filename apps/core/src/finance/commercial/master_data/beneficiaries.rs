//! Beneficiary details — restricted field storage and the protected
//! revision lifecycle (§10.1, §19.2, §25 C01).
//!
//! Security contract:
//!  * `account_display` is the masked account sealed behind `secret_ref`, read
//!    from the vault row of the same entity. What the caller states is only
//!    compared with it; an unmasked value is rejected before anything is read.
//!  * `secret_ref` is a vault reference (`finance::vault`); the raw material
//!    lives behind it.
//!  * Every change appends a `beneficiary_revisions` link and bumps
//!    `current_revision` exactly once (guard trigger) — the chain is the
//!    audit of record, and the revision is what payment approvals bind.
//!
//! Invalidation surface (§25): a bank-detail change emits through
//! workflow — pending approvals bound to the beneficiary keep their rows
//! (never edited here) but become un-consumable: `approval::verify_binding`
//! fail-closes `APPROVAL_STALE beneficiary_moved` at claim because the
//! recorded `beneficiary_revision` no longer matches. Inside the same
//! UoW the approver WorkItems are resolved (`beneficiary_moved`) and a
//! `payment.reapproval_required` attention item is created per approval.

use sea_orm::{ConnectionTrait, DatabaseTransaction};
use uuid::Uuid;

use super::digest;
use super::error::MasterDataError;
use super::rowutil;
use super::types::{
    BeneficiaryDetail, BeneficiaryRevision, BeneficiaryRevisionSpec, BeneficiarySpec,
    BeneficiaryStatus,
};
use crate::finance::commands::uow::Invocation;
use crate::finance::evidence::{links, LinkInput, LinkKind, TargetKind};
use crate::finance::vault;
use crate::finance::workflow::types::NewWorkItem;
use crate::finance::workflow::workitem;

// ---------------------------------------------------------------------------
// Reads
// ---------------------------------------------------------------------------

fn detail_from_row(row: sea_orm::QueryResult) -> Result<BeneficiaryDetail, MasterDataError> {
    Ok(BeneficiaryDetail {
        beneficiary_id: rowutil::req_uuid(
            rowutil::opt_str(&row, "beneficiary_id")?,
            "beneficiary_id",
        )?,
        entity_id: rowutil::req_uuid(rowutil::opt_str(&row, "entity_id")?, "entity_id")?,
        party_id: rowutil::req_uuid(rowutil::opt_str(&row, "party_id")?, "party_id")?,
        label: rowutil::req_str(&row, "label")?,
        currency: rowutil::req_str(&row, "currency")?,
        account_display: rowutil::req_str(&row, "account_display")?,
        secret_ref: rowutil::req_str(&row, "secret_ref")?,
        detail_hash: rowutil::req_str(&row, "detail_hash")?,
        status: BeneficiaryStatus::parse(&rowutil::req_str(&row, "status")?)
            .ok_or_else(|| MasterDataError::dependency("beneficiary_status_decode"))?,
        current_revision: rowutil::req_i64(&row, "current_revision")?,
        created_at: rowutil::ts(&row, "created_at")
            .ok_or_else(|| MasterDataError::dependency("created_at_missing"))?,
        updated_at: rowutil::ts(&row, "updated_at")
            .ok_or_else(|| MasterDataError::dependency("updated_at_missing"))?,
        row_version: rowutil::req_i64(&row, "row_version")?,
    })
}

const DETAIL_SELECT: &str =
    "SELECT beneficiary_id::text, entity_id::text, party_id::text, label, currency, \
     account_display, secret_ref, detail_hash, status, current_revision::text, \
     created_at, updated_at, row_version::text FROM beneficiary_details";

/// Fetch a beneficiary by id.
pub async fn get(
    tx: &DatabaseTransaction,
    beneficiary_id: Uuid,
) -> Result<Option<BeneficiaryDetail>, MasterDataError> {
    tx.query_one(rowutil::stmt(
        &format!("{DETAIL_SELECT} WHERE beneficiary_id = $1::uuid"),
        vec![beneficiary_id.to_string().into()],
    ))
    .await?
    .map(detail_from_row)
    .transpose()
}

async fn get_for_update(
    tx: &DatabaseTransaction,
    beneficiary_id: Uuid,
) -> Result<Option<BeneficiaryDetail>, MasterDataError> {
    tx.query_one(rowutil::stmt(
        &format!("{DETAIL_SELECT} WHERE beneficiary_id = $1::uuid FOR UPDATE"),
        vec![beneficiary_id.to_string().into()],
    ))
    .await?
    .map(detail_from_row)
    .transpose()
}

/// Fetch a payee and keep it from changing until the transaction ends: money is
/// about to move on what it says.
pub async fn get_for_share(
    tx: &DatabaseTransaction,
    beneficiary_id: Uuid,
) -> Result<Option<BeneficiaryDetail>, MasterDataError> {
    tx.query_one(rowutil::stmt(
        &format!("{DETAIL_SELECT} WHERE beneficiary_id = $1::uuid FOR SHARE"),
        vec![beneficiary_id.to_string().into()],
    ))
    .await?
    .map(detail_from_row)
    .transpose()
}

/// Fetch a beneficiary by (party, label) — the business key.
pub async fn get_by_label(
    tx: &DatabaseTransaction,
    party_id: Uuid,
    label: &str,
) -> Result<Option<BeneficiaryDetail>, MasterDataError> {
    tx.query_one(rowutil::stmt(
        &format!("{DETAIL_SELECT} WHERE party_id = $1::uuid AND label = $2"),
        vec![party_id.to_string().into(), label.into()],
    ))
    .await?
    .map(detail_from_row)
    .transpose()
}

/// The live `current_revision` for a beneficiary — the observed-facts
/// reader payment/settlement lanes (C05+) call to supply
/// `ObservedFacts::beneficiary_revision` before `verify_binding`.
pub async fn current_revision(
    tx: &DatabaseTransaction,
    beneficiary_id: Uuid,
) -> Result<Option<i64>, MasterDataError> {
    let row = tx
        .query_one(rowutil::stmt(
            "SELECT current_revision::text AS current_revision FROM beneficiary_details \
             WHERE beneficiary_id = $1::uuid",
            vec![beneficiary_id.to_string().into()],
        ))
        .await?;
    row.map(|r| rowutil::req_i64(&r, "current_revision"))
        .transpose()
}

/// The append-only revision chain for a beneficiary (ascending).
pub async fn revision_chain(
    tx: &DatabaseTransaction,
    beneficiary_id: Uuid,
) -> Result<Vec<BeneficiaryRevision>, MasterDataError> {
    let rows = tx
        .query_all(rowutil::stmt(
            "SELECT beneficiary_revision_id::text, entity_id::text, beneficiary_id::text, \
             revision::text, changed_fields::text, previous_detail_hash, detail_hash, reason, \
             evidence_id::text, approvals_invalidated::text, command_id::text, actor_kind, \
             actor_id::text, created_at \
             FROM beneficiary_revisions WHERE beneficiary_id = $1::uuid \
             ORDER BY revision",
            vec![beneficiary_id.to_string().into()],
        ))
        .await?;
    rows.iter()
        .map(|r| {
            Ok(BeneficiaryRevision {
                beneficiary_revision_id: rowutil::req_uuid(
                    rowutil::opt_str(r, "beneficiary_revision_id")?,
                    "beneficiary_revision_id",
                )?,
                entity_id: rowutil::req_uuid(rowutil::opt_str(r, "entity_id")?, "entity_id")?,
                beneficiary_id: rowutil::req_uuid(
                    rowutil::opt_str(r, "beneficiary_id")?,
                    "beneficiary_id",
                )?,
                revision: rowutil::req_i64(r, "revision")?,
                changed_fields: rowutil::opt_str(r, "changed_fields")?
                    .map(|s| {
                        s.trim_matches(|c| c == '{' || c == '}')
                            .split(',')
                            .filter(|x| !x.is_empty())
                            .map(|x| x.to_string())
                            .collect()
                    })
                    .unwrap_or_default(),
                previous_detail_hash: rowutil::opt_str(r, "previous_detail_hash")?,
                detail_hash: rowutil::req_str(r, "detail_hash")?,
                reason: rowutil::opt_str(r, "reason")?,
                evidence_id: rowutil::opt_uuid(rowutil::opt_str(r, "evidence_id")?, "evidence_id")?,
                approvals_invalidated: rowutil::req_i32(r, "approvals_invalidated")?,
                command_id: rowutil::req_uuid(rowutil::opt_str(r, "command_id")?, "command_id")?,
                actor_kind: rowutil::req_str(r, "actor_kind")?,
                actor_id: rowutil::req_uuid(rowutil::opt_str(r, "actor_id")?, "actor_id")?,
                created_at: rowutil::ts(r, "created_at")
                    .ok_or_else(|| MasterDataError::dependency("created_at_missing"))?,
            })
        })
        .collect()
}

// ---------------------------------------------------------------------------
// Writes
// ---------------------------------------------------------------------------

fn validate_protected_fields(
    account_display: &str,
    secret_ref: &str,
) -> Result<(), MasterDataError> {
    // The contract is enforced at the boundary: display carries masking
    // ('*') and the secret slot carries an opaque reference — a caller
    // trying to stash raw bank material fails here.
    if account_display.trim().is_empty() || account_display.len() > 63 {
        return Err(MasterDataError::forbidden("invalid_account_display"));
    }
    if !account_display.contains('*') {
        return Err(MasterDataError::forbidden("unmasked_account_detail"));
    }
    if secret_ref.trim().is_empty() || secret_ref.len() > 255 {
        return Err(MasterDataError::forbidden("invalid_secret_ref"));
    }
    Ok(())
}

/// The masked account sealed behind `secret_ref` for this entity. Refused when
/// nothing is, or when `stated` is another account.
async fn sealed_display(
    tx: &DatabaseTransaction,
    entity_id: Uuid,
    secret_ref: &str,
    stated: Option<&str>,
) -> Result<String, MasterDataError> {
    let sealed = vault::sealed_display(tx, entity_id, secret_ref)
        .await?
        .ok_or_else(|| MasterDataError::forbidden(vault::NOT_IN_VAULT))?;
    if stated.is_some_and(|stated| stated != sealed) {
        return Err(MasterDataError::forbidden(vault::ACCOUNT_MISMATCH));
    }
    Ok(sealed)
}

fn validate_label(label: &str) -> Result<(), MasterDataError> {
    if label.trim().is_empty() || label.len() > 127 {
        return Err(MasterDataError::forbidden("invalid_beneficiary_label"));
    }
    Ok(())
}

async fn record_change_evidence(
    tx: &DatabaseTransaction,
    inv: &Invocation,
    evidence_id: Uuid,
) -> Result<(), MasterDataError> {
    // Caller-supplied evidence (e.g. a signed change form) is linked to
    // this command's receipt — provenance for the revision chain.
    links::append(
        tx,
        &inv.context,
        &LinkInput {
            evidence_id,
            link_kind: LinkKind::Supporting,
            target_kind: TargetKind::CommandReceipt,
            target_id: inv.command_id,
            effect_index: None,
            detail: serde_json::json!({"module": "commercial.master_data"}),
        },
    )
    .await?;
    Ok(())
}

/// `commercial.beneficiary.register` — write the protected detail row +
/// the initial revision link in one transaction.
pub async fn register(
    tx: &DatabaseTransaction,
    inv: &Invocation,
    spec: &BeneficiarySpec,
) -> Result<(BeneficiaryDetail, BeneficiaryRevision, bool), MasterDataError> {
    validate_label(&spec.label)?;
    validate_protected_fields(&spec.account_display, &spec.secret_ref)?;
    // Currency must be ISO-shaped AND in the reviewed supported table.
    let currency = crate::finance::context::values::CurrencyCode::parse(&spec.currency)
        .map_err(|_| MasterDataError::forbidden("invalid_currency_code"))?;
    currency.metadata().map_err(|_| {
        MasterDataError::feature_unavailable(&format!("currency:{}", spec.currency))
    })?;

    let entity_id = inv.context.entity_id();
    let account_display =
        sealed_display(tx, entity_id, &spec.secret_ref, Some(&spec.account_display)).await?;
    if let Some(existing) = get_by_label(tx, spec.party_id, &spec.label).await? {
        // Deterministic business key (party,label): identical material is
        // an idempotent adopt; different material under the key conflicts.
        let expect = digest::detail_hash(
            &spec.currency.to_uppercase(),
            &account_display,
            &spec.secret_ref,
        );
        if existing.entity_id == entity_id
            && existing.currency == spec.currency.to_uppercase()
            && existing.account_display == account_display
            && existing.secret_ref == spec.secret_ref
            && existing.detail_hash == expect
        {
            let chain = revision_chain(tx, existing.beneficiary_id).await?;
            let rev = chain
                .into_iter()
                .next()
                .ok_or_else(|| MasterDataError::dependency("revision_chain_empty"))?;
            return Ok((existing, rev, true));
        }
        return Err(MasterDataError::idempotency_conflict(
            "beneficiary_label",
            format!("{}:{}", spec.party_id, spec.label),
        ));
    }

    let beneficiary_id = digest::beneficiary_identity(&entity_id, &spec.party_id, &spec.label);
    let detail_hash = digest::detail_hash(
        &spec.currency.to_uppercase(),
        &account_display,
        &spec.secret_ref,
    );
    let revision_id = digest::revision_identity(&beneficiary_id, 1);

    tx.execute(rowutil::stmt(
        "INSERT INTO beneficiary_details (beneficiary_id, entity_id, party_id, label, currency, \
         account_display, secret_ref, detail_hash, status, current_revision) \
         VALUES ($1::uuid, $2::uuid, $3::uuid, $4, $5, $6, $7, $8, 'ACTIVE', 1)",
        vec![
            beneficiary_id.to_string().into(),
            entity_id.to_string().into(),
            spec.party_id.to_string().into(),
            spec.label.clone().into(),
            spec.currency.to_uppercase().into(),
            account_display.into(),
            spec.secret_ref.clone().into(),
            detail_hash.clone().into(),
        ],
    ))
    .await?;

    tx.execute(rowutil::stmt(
        "INSERT INTO beneficiary_revisions (beneficiary_revision_id, entity_id, beneficiary_id, \
         revision, changed_fields, previous_detail_hash, detail_hash, reason, evidence_id, \
         approvals_invalidated, command_id, actor_kind, actor_id) \
         VALUES ($1::uuid, $2::uuid, $3::uuid, 1, $4, NULL, $5, $6, $7::uuid, 0, $8::uuid, $9, $10::uuid)",
        vec![
            revision_id.to_string().into(),
            entity_id.to_string().into(),
            beneficiary_id.to_string().into(),
            vec!["register".to_string()].into(),
            detail_hash.into(),
            Option::<String>::None.into(),
            spec.evidence_id.map(|e| e.to_string()).into(),
            inv.command_id.to_string().into(),
            inv.context.principal().kind_str().to_string().into(),
            inv.context.principal().id().to_string().into(),
        ],
    ))
    .await?;

    if let Some(evidence_id) = spec.evidence_id {
        record_change_evidence(tx, inv, evidence_id).await?;
    }

    let detail = get(tx, beneficiary_id)
        .await?
        .ok_or_else(|| MasterDataError::dependency("beneficiary_insert_readback"))?;
    let revision = revision_chain(tx, beneficiary_id)
        .await?
        .into_iter()
        .next()
        .ok_or_else(|| MasterDataError::dependency("revision_chain_empty"))?;
    Ok((detail, revision, false))
}

/// The outcome of `beneficiaries::revise`.
pub struct ReviseOutcome {
    pub detail: BeneficiaryDetail,
    /// `None` when the spec carried no material change (no-op).
    pub revision: Option<BeneficiaryRevision>,
    /// Pending approvals bound to this beneficiary whose recorded
    /// `beneficiary_revision` predates the new one — resolved +
    /// reapproval-flagged through workflow.
    pub invalidated_approval_ids: Vec<Uuid>,
    /// The new `payment.reapproval_required` WorkItem ids.
    pub reapproval_work_item_ids: Vec<Uuid>,
}

/// Pending approvals bound to a beneficiary whose recorded
/// `beneficiary_revision` is behind the new one — the invalidation set.
/// `IS DISTINCT FROM` is deliberate: a NULL bound revision never matched
/// the moved one anyway, and bound revisions are always < new.
async fn pending_bound_approvals(
    tx: &DatabaseTransaction,
    entity_id: Uuid,
    beneficiary_id: Uuid,
    new_revision: i64,
) -> Result<Vec<(Uuid, Uuid)>, MasterDataError> {
    let rows = tx
        .query_all(rowutil::stmt(
            "SELECT approval_id::text, COALESCE(evidence_id::text, '') AS evidence_id \
             FROM approvals \
             WHERE entity_id = $1::uuid AND beneficiary_id = $2::uuid \
               AND state IN ('REQUESTED', 'APPROVED') \
               AND consumed_command_id IS NULL \
               AND beneficiary_revision IS DISTINCT FROM $3 \
             ORDER BY approval_id",
            vec![
                entity_id.to_string().into(),
                beneficiary_id.to_string().into(),
                new_revision.into(),
            ],
        ))
        .await?;
    rows.iter()
        .map(|r| {
            let approval_id =
                rowutil::req_uuid(rowutil::opt_str(r, "approval_id")?, "approval_id")?;
            let evidence_id = rowutil::opt_str(r, "evidence_id")?
                .filter(|s| !s.is_empty())
                .map(|s| s.parse::<Uuid>())
                .transpose()
                .map_err(|_| MasterDataError::dependency("approval_evidence_id_decode"))?
                .unwrap_or_default();
            Ok((approval_id, evidence_id))
        })
        .collect()
}

/// `commercial.beneficiary.revise` — append the next revision link and
/// bump `current_revision` under the row lock, then emit the approval
/// invalidation through workflow (approver WorkItems resolved
/// `beneficiary_moved`, `payment.reapproval_required` items created —
/// approval rows are never edited here).
pub async fn revise(
    tx: &DatabaseTransaction,
    inv: &Invocation,
    spec: &BeneficiaryRevisionSpec,
) -> Result<ReviseOutcome, MasterDataError> {
    let current = get_for_update(tx, spec.beneficiary_id)
        .await?
        .ok_or_else(|| MasterDataError::not_found("beneficiary_details", spec.beneficiary_id))?;
    if current.entity_id != inv.context.entity_id() {
        return Err(MasterDataError::not_found(
            "beneficiary_details",
            spec.beneficiary_id,
        ));
    }
    if current.status == BeneficiaryStatus::Retired {
        return Err(MasterDataError::forbidden("beneficiary_retired"));
    }
    if current.current_revision != spec.expected_revision {
        return Err(MasterDataError::version_conflict(
            "beneficiary_details",
            spec.beneficiary_id,
        ));
    }
    if let Some(l) = &spec.label {
        validate_label(l)?;
    }
    if let Some(d) = &spec.account_display {
        validate_protected_fields(d, spec.secret_ref.as_deref().unwrap_or(&current.secret_ref))?;
    } else if let Some(s) = &spec.secret_ref {
        validate_protected_fields(&current.account_display, s)?;
    }
    if let Some(c) = &spec.currency {
        let currency = crate::finance::context::values::CurrencyCode::parse(c)
            .map_err(|_| MasterDataError::forbidden("invalid_currency_code"))?;
        currency
            .metadata()
            .map_err(|_| MasterDataError::feature_unavailable(&format!("currency:{c}")))?;
    }
    if spec.status == Some(BeneficiaryStatus::Active)
        && current.status == BeneficiaryStatus::Retired
    {
        return Err(MasterDataError::forbidden(
            "beneficiary_reactivation_forbidden",
        ));
    }

    // Material set after the change.
    let new_label = spec.label.clone().unwrap_or_else(|| current.label.clone());
    let new_currency = spec
        .currency
        .clone()
        .unwrap_or_else(|| current.currency.clone())
        .to_uppercase();
    let new_secret = spec
        .secret_ref
        .clone()
        .unwrap_or_else(|| current.secret_ref.clone());
    let new_display = if spec.secret_ref.is_some() || spec.account_display.is_some() {
        let entity_id = inv.context.entity_id();
        sealed_display(tx, entity_id, &new_secret, spec.account_display.as_deref()).await?
    } else {
        current.account_display.clone()
    };
    let new_status = spec.status.unwrap_or(current.status);
    let new_hash = digest::detail_hash(&new_currency, &new_display, &new_secret);

    let mut changed_fields: Vec<String> = Vec::new();
    if new_label != current.label {
        changed_fields.push("label".to_string());
    }
    if new_currency != current.currency {
        changed_fields.push("currency".to_string());
    }
    if new_display != current.account_display {
        changed_fields.push("account_display".to_string());
    }
    if new_secret != current.secret_ref {
        changed_fields.push("secret_ref".to_string());
    }
    if new_status != current.status {
        changed_fields.push("status".to_string());
    }
    if spec.evidence_id.is_some() {
        changed_fields.push("evidence".to_string());
    }
    if changed_fields.is_empty() {
        return Ok(ReviseOutcome {
            detail: current,
            revision: None,
            invalidated_approval_ids: vec![],
            reapproval_work_item_ids: vec![],
        });
    }

    let new_revision = current.current_revision + 1;
    let revision_id = digest::revision_identity(&spec.beneficiary_id, new_revision);
    let entity_id = inv.context.entity_id();

    // The invalidation set — computed before the write lands (bounded by
    // bound state; the row lock serializes concurrent revisions).
    let pending = if new_secret != current.secret_ref
        || new_display != current.account_display
        || new_status == BeneficiaryStatus::Retired
    {
        pending_bound_approvals(tx, entity_id, spec.beneficiary_id, new_revision).await?
    } else {
        vec![]
    };

    // Emit the invalidation through workflow: resolve the approver-queue
    // WorkItems (beneficiary_moved) + create one payment.reapproval_required
    // attention item per pending approval. Approval rows are never edited.
    let mut reapproval_work_item_ids = Vec::new();
    for (approval_id, approval_evidence) in &pending {
        workitem::resolve_source_items(
            tx,
            super::types::SOURCE_APPROVALS,
            &approval_id.to_string(),
            super::types::RESOLUTION_BENEFICIARY_MOVED,
            inv.command_id,
        )
        .await?;

        let mut evidence_refs = Vec::new();
        if let Some(e) = spec.evidence_id {
            evidence_refs.push(e.to_string());
        }
        if !approval_evidence.is_nil() {
            evidence_refs.push(approval_evidence.to_string());
        }

        let (item, _deduped) = workitem::create(
            tx,
            &inv.context,
            &NewWorkItem {
                item_type: super::types::WORK_ITEM_PAYMENT_REAPPROVAL.to_string(),
                book_id: inv.context.book_id(),
                source_kind: Some(super::types::SOURCE_BENEFICIARY_REVISIONS.to_string()),
                source_id: Some(revision_id.to_string()),
                source_version: Some(new_revision),
                title_key: "workflow.workitem.payment_reapproval".to_string(),
                safe_parameters: serde_json::json!({
                    "approval_id": approval_id.to_string(),
                    "beneficiary_id": spec.beneficiary_id.to_string(),
                    "party_id": current.party_id.to_string(),
                    "beneficiary_revision": new_revision,
                }),
                reason_code: Some("beneficiary_moved".to_string()),
                priority: 100,
                due_at: None,
                queue: super::types::QUEUE_PAYMENTS.to_string(),
                available_actions: serde_json::json!(["review"]),
                blocked_reasons: serde_json::json!([]),
                evidence_refs: serde_json::json!(evidence_refs),
                required: true,
                dedupe_key: digest::reapproval_work_item_key(approval_id, new_revision),
            },
        )
        .await?;
        reapproval_work_item_ids.push(item.work_item_id);
    }

    // The append-only revision link — approvals_invalidated records what
    // the emission touched in the same UoW.
    tx.execute(rowutil::stmt(
        "INSERT INTO beneficiary_revisions (beneficiary_revision_id, entity_id, beneficiary_id, \
         revision, changed_fields, previous_detail_hash, detail_hash, reason, evidence_id, \
         approvals_invalidated, command_id, actor_kind, actor_id) \
         VALUES ($1::uuid, $2::uuid, $3::uuid, $4, $5, $6, $7, $8, $9::uuid, $10, $11::uuid, $12, $13::uuid)",
        vec![
            revision_id.to_string().into(),
            entity_id.to_string().into(),
            spec.beneficiary_id.to_string().into(),
            new_revision.into(),
            changed_fields.clone().into(),
            current.detail_hash.clone().into(),
            new_hash.clone().into(),
            spec.reason.clone().into(),
            spec.evidence_id.map(|e| e.to_string()).into(),
            (pending.len() as i32).into(),
            inv.command_id.to_string().into(),
            inv.context.principal().kind_str().to_string().into(),
            inv.context.principal().id().to_string().into(),
        ],
    ))
    .await?;

    // The guarded write — current_revision + row_version step exactly +1.
    tx.execute(rowutil::stmt(
        "UPDATE beneficiary_details SET label = $3, currency = $4, account_display = $5, \
         secret_ref = $6, detail_hash = $7, status = $8, current_revision = $9, \
         updated_at = NOW(), row_version = row_version + 1 \
         WHERE beneficiary_id = $1::uuid AND entity_id = $2::uuid",
        vec![
            spec.beneficiary_id.to_string().into(),
            entity_id.to_string().into(),
            new_label.clone().into(),
            new_currency.clone().into(),
            new_display.clone().into(),
            new_secret.clone().into(),
            new_hash.into(),
            new_status.as_str().into(),
            new_revision.into(),
        ],
    ))
    .await?;

    if let Some(evidence_id) = spec.evidence_id {
        record_change_evidence(tx, inv, evidence_id).await?;
    }

    let detail = get(tx, spec.beneficiary_id)
        .await?
        .ok_or_else(|| MasterDataError::dependency("beneficiary_update_readback"))?;
    let revision = revision_chain(tx, spec.beneficiary_id)
        .await?
        .into_iter()
        .find(|r| r.revision == new_revision);
    Ok(ReviseOutcome {
        detail,
        revision,
        invalidated_approval_ids: pending.iter().map(|(a, _)| *a).collect(),
        reapproval_work_item_ids,
    })
}
