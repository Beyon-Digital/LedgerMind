//! Bill intake + approval lifecycle (handoff §11.2): received vendor
//! bills register against a vendor party with the vendor's own document
//! reference, enter the P10 approval lifecycle via typed commands, and
//! only an APPROVED bill may post.
//!
//! Approval binding — `payables.bill.submit` reconstructs the exact
//! `payables.bill.post` intent envelope (the bound resource is the
//! received DOCUMENT: `{commercial_document, header_id,
//! header.row_version}`) and requests a P10 approval over its payload
//! digest. `payables.bill.post` re-derives the identical digest inside
//! its UoW, verifies it (digest + source version + the beneficiary pin
//! the lane observes itself), and hands the same approval to the C02
//! issue kernel — which re-verifies and consumes it in the same
//! transaction as `mark_issued` + the issue journal (FIN-005).
//!
//! Duplicate detection: same vendor + same vendor reference never
//! registers twice silently. Identical declared facts dedupe onto the
//! existing bill; different facts park a required
//! `payables.duplicate_conflict` WorkItem — no second bill is created
//! until a reviewer overrides (`allow_ref_collision` writes the next
//! `ref_serial` slot flagged `OVERRIDDEN`). Fuzzy signals (same vendor +
//! same declared total/currency within a date window) flag `SUSPECT` and
//! raise a `payables.duplicate_review` WorkItem without blocking.

use sea_orm::DatabaseTransaction;
use uuid::Uuid;

use crate::finance::authorization::ResolvedExecutionContext;
use crate::finance::commands::envelope::{CommandEnvelope, CommandTarget};
use crate::finance::commands::uow::Invocation;
use crate::finance::commercial::documents::rows as doc_rows;
use crate::finance::commercial::documents::types::{DocumentKind, DocumentStatus, IssueSpec};
use crate::finance::commercial::documents::{drafts, issue, issue_tax};
use crate::finance::commercial::master_data::beneficiaries;
use crate::finance::commercial::master_data::parties;
use crate::finance::commercial::master_data::types::PartyRoleKind;
use crate::finance::workflow::types::{
    ApprovalState, ApprovalStepDecision, NewApproval, NewWorkItem, ObservedFacts,
};
use crate::finance::workflow::{approval, workitem};

use super::digest;
use super::error::PayableError;
use super::rows;
use super::types::*;

/// The command type the approval binds — posting a bill is exactly the
/// lane's `payables.bill.post` intent.
pub const OP_POST: &str = "payables.bill.post";

const WORKITEM_SOURCE_KIND: &str = "ap_bills";
const DUP_CONFLICT_ITEM_TYPE: &str = "payables.duplicate_conflict";
const DUP_REVIEW_ITEM_TYPE: &str = "payables.duplicate_review";
const APPROVAL_TTL_SECS: i64 = 7 * 24 * 3600;
/// Fuzzy duplicate window: same vendor + same declared total/currency
/// within ±N days of the vendor invoice date.
const DUP_WINDOW_DAYS: i32 = 7;

/// Channel vocabulary the intake accepts (mirrors `source_channel`).
pub const RECEIVED_CHANNELS: &[&str] = &["API", "EMAIL", "SCAN", "BATCH_IMPORT", "EDI", "PORTAL"];

// ---------------------------------------------------------------------------
// The bound post intent — submit and post construct the IDENTICAL
// envelope material so the payload digests match byte-for-byte.
// ---------------------------------------------------------------------------

/// The payload both sides of the binding construct for
/// `payables.bill.post`. `header_version` binds the document version —
/// the approval's real target (a draft edit invalidates the approval).
pub fn post_payload(
    bill_id: &Uuid,
    header_id: &Uuid,
    book_id: &Uuid,
    accounting_date: &crate::finance::context::AccountingDate,
    header_version: i64,
) -> serde_json::Value {
    serde_json::json!({
        "bill_id": bill_id.to_string(),
        "header_id": header_id.to_string(),
        "book_id": book_id.to_string(),
        "accounting_date": accounting_date.to_db_string(),
        "header_version": header_version,
    })
}

/// The would-be post envelope with `approval_id = None` — submit binds
/// its digest; post re-derives and verifies it. CommandTarget pins the
/// document resource (the thing the approval actually gates). The
/// idempotency key is not digest material — the binding holds across
/// retries by construction.
pub fn post_intent_envelope(
    ctx: &ResolvedExecutionContext,
    bill_id: &Uuid,
    header_id: &Uuid,
    book_id: &Uuid,
    accounting_date: &crate::finance::context::AccountingDate,
    header_version: i64,
) -> CommandEnvelope {
    CommandEnvelope {
        command_type: OP_POST.to_string(),
        contract_version: 1,
        idempotency_key: String::new(),
        entity_id: ctx.entity_id(),
        book_id: Some(*book_id),
        target: Some(CommandTarget {
            resource_kind: "commercial_document".to_string(),
            resource_id: header_id.to_string(),
            expected_version: Some(header_version),
        }),
        payload: post_payload(bill_id, header_id, book_id, accounting_date, header_version),
        source_refs: vec![],
        correlation_id: None,
        causation_id: None,
        approval_id: None,
        policy_revision: None,
        claim_id: None,
        posting: None,
    }
}

/// The digest the approval binds.
pub fn bound_post_digest(
    ctx: &ResolvedExecutionContext,
    bill: &Bill,
    header_version: i64,
    accounting_date: &crate::finance::context::AccountingDate,
    book_id: &Uuid,
) -> String {
    post_intent_envelope(
        ctx,
        &bill.bill_id,
        &bill.header_id,
        book_id,
        accounting_date,
        header_version,
    )
    .payload_digest()
}

// ---------------------------------------------------------------------------
// register
// ---------------------------------------------------------------------------

pub struct RegisterOutcome {
    /// `Some` when a bill row was created or deduped; `None` when the
    /// registration conflicted (the parked WorkItem carries the facts).
    pub bill: Option<Bill>,
    pub created: bool,
    /// The serial-0 bill this registration deduped/conflicted onto.
    pub duplicate_of_bill_id: Option<Uuid>,
    /// `true` when the same vendor+ref exists with different declared
    /// facts — recorded outcome, not a denial.
    pub duplicate_conflict: bool,
    /// WorkItem raised by this registration (conflict or fuzzy review).
    pub work_item_id: Option<Uuid>,
    /// The fuzzy-match candidate when flagged SUSPECT.
    pub suspect_of_bill_id: Option<Uuid>,
}

/// `payables.bill.register` — intake a received vendor bill.
pub async fn register(
    tx: &DatabaseTransaction,
    ctx: &ResolvedExecutionContext,
    inv: &Invocation,
    spec: &RegisterSpec,
) -> Result<RegisterOutcome, PayableError> {
    let entity_id = ctx.entity_id();
    let vendor_reference = spec.vendor_reference.trim().to_string();
    if vendor_reference.is_empty() || vendor_reference.len() > 127 {
        return Err(PayableError::forbidden("vendor_reference_invalid"));
    }
    let vendor_ref_norm = vendor_reference.to_uppercase();

    // The received document: a DRAFT commercial BILL. Locked so
    // register serializes against edits/issue on the same draft.
    let header = doc_rows::get_header_for_update(tx, &entity_id, &spec.header_id)
        .await
        .map_err(PayableError::from)?
        .ok_or_else(|| PayableError::not_found("commercial_headers_v2", spec.header_id))?;
    if header.kind != DocumentKind::Bill {
        return Err(PayableError::forbidden(format!(
            "document_kind_not_bill:{}",
            header.kind.as_str()
        )));
    }
    if header.status != DocumentStatus::Draft {
        return Err(PayableError::forbidden(format!(
            "document_not_draft:{}",
            header.status.as_str()
        )));
    }
    let party_id = header
        .party_id
        .ok_or_else(|| PayableError::forbidden("header_has_no_party"))?;
    let book_id = header
        .book_id
        .ok_or_else(|| PayableError::forbidden("header_has_no_book"))?;

    // The party must carry the VENDOR role — a received bill is
    // registered against a vendor, not any party.
    let roles = parties::live_roles(tx, party_id)
        .await
        .map_err(PayableError::from)?;
    if !roles.iter().any(|r| r.role == PartyRoleKind::Vendor) {
        return Err(PayableError::forbidden("party_not_vendor"));
    }

    // Payee pin — the beneficiary detail revision observed now is what
    // the post approval binds (bank-detail moves invalidate it).
    let beneficiary_revision = match spec.beneficiary_id {
        Some(bid) => {
            let beneficiary = beneficiaries::get(tx, bid)
                .await
                .map_err(PayableError::from)?
                .ok_or_else(|| PayableError::not_found("beneficiaries", bid))?;
            if beneficiary.entity_id != entity_id || beneficiary.party_id != party_id {
                return Err(PayableError::forbidden("beneficiary_party_mismatch"));
            }
            if beneficiary.status.as_str() != "ACTIVE" {
                return Err(PayableError::forbidden("beneficiary_not_active"));
            }
            Some(beneficiary.current_revision)
        }
        None => None,
    };

    // A line nobody has chosen a tax code for refuses the registration, so the
    // declared total captured below always includes the settled tax
    // (roadmap 5c, requirement 4.7).
    issue_tax::refuse_unresolved(tx, &spec.header_id)
        .await
        .map_err(|e| {
            if e.code() == crate::finance::context::error::FORBIDDEN {
                PayableError::forbidden(e.reason().to_string())
            } else {
                PayableError::from(e)
            }
        })?;

    // Declared intake facts for duplicate comparison — the draft's own
    // preview through the C02 calculator (never re-computed differently).
    let preview = drafts::preview(tx, ctx, &spec.header_id)
        .await
        .map_err(PayableError::from)?;
    // A supplier charges the tax or leaves it to the recipient, never both on
    // one bill (`india-tax-depth` requirement 4.4). The issue refuses the same
    // thing; refusing here tells the person before the bill is registered.
    if preview.mixes_charge_bases() {
        return Err(PayableError::forbidden("reverse_charge_mixed"));
    }

    let received_channel = match header.source_channel.as_str() {
        c if RECEIVED_CHANNELS.contains(&c) => c.to_string(),
        _ => "API".to_string(),
    };

    // First registration for (entity, party, ref_norm): serial 0.
    let bill_id = digest::bill_identity(&entity_id, &party_id, &vendor_ref_norm, 0);
    let mut bill = Bill {
        bill_id,
        entity_id,
        header_id: spec.header_id,
        party_id,
        book_id: Some(book_id),
        vendor_reference: vendor_reference.clone(),
        vendor_ref_norm: vendor_ref_norm.clone(),
        ref_serial: 0,
        vendor_invoice_date: spec.vendor_invoice_date,
        received_channel,
        evidence_id: spec.evidence_id,
        currency: header.currency.clone(),
        declared_total: preview.gross_total,
        beneficiary_id: spec.beneficiary_id,
        beneficiary_revision,
        lifecycle: BillLifecycle::Received,
        duplicate_state: DuplicateState::None,
        duplicate_work_item_id: None,
        duplicate_of_bill_id: None,
        approval_id: None,
        planned_accounting_date: None,
        request_nonce: 1,
        document_number: None,
        issue_journal_id: None,
        snapshot_digest: None,
        open_item_id: None,
        event_seq: 1,
        created_command_id: inv.command_id,
        created_at: None,
        updated_at: None,
        row_version: 1,
    };

    if rows::insert_bill(tx, &bill).await?.is_none() {
        // The (party, ref_norm, serial=0) or header natural key exists —
        // dedupe/conflict resolution under the locked anchor row.
        if let Some(header_bill) = rows::get_bill_by_header(tx, &entity_id, &spec.header_id).await?
        {
            // Same header already registered — replay converges.
            if header_bill.vendor_ref_norm != vendor_ref_norm {
                return Err(PayableError::idempotency_conflict(
                    "ap_bills",
                    header_bill.bill_id,
                ));
            }
            return Ok(RegisterOutcome {
                bill: Some(header_bill),
                created: false,
                duplicate_of_bill_id: None,
                duplicate_conflict: false,
                work_item_id: None,
                suspect_of_bill_id: None,
            });
        }
        let anchor = rows::get_bill_by_ref_for_update(tx, &entity_id, &party_id, &vendor_ref_norm)
            .await?
            .ok_or_else(|| PayableError::retryable("ref_anchor_race"))?;
        if !spec.allow_ref_collision
            && anchor.currency == bill.currency
            && anchor.declared_total == bill.declared_total
            && anchor.vendor_invoice_date == bill.vendor_invoice_date
        {
            // Identical declared facts — a true resubmission dedupes
            // onto the existing bill.
            let anchor_id = anchor.bill_id;
            return Ok(RegisterOutcome {
                bill: Some(anchor),
                created: false,
                duplicate_of_bill_id: Some(anchor_id),
                duplicate_conflict: false,
                work_item_id: None,
                suspect_of_bill_id: None,
            });
        }
        if !spec.allow_ref_collision {
            // Same vendor + same reference, different declared facts —
            // ambiguous: park a required conflict WorkItem; no bill is
            // created. The dedupe key converges repeats on one item.
            let (item, _deduped) = workitem::create(
                tx,
                ctx,
                &NewWorkItem {
                    item_type: DUP_CONFLICT_ITEM_TYPE.to_string(),
                    book_id: Some(book_id),
                    source_kind: Some(WORKITEM_SOURCE_KIND.to_string()),
                    source_id: Some(anchor.bill_id.to_string()),
                    source_version: Some(anchor.row_version),
                    title_key: "payables.duplicate_conflict".to_string(),
                    safe_parameters: serde_json::json!({
                        "existing_bill_id": anchor.bill_id.to_string(),
                        "existing_header_id": anchor.header_id.to_string(),
                        "vendor_reference": anchor.vendor_reference,
                        "attempted_header_id": spec.header_id.to_string(),
                        "attempted_declared_total": crate::render::format_money(&bill.declared_total),
                        "attempted_currency": bill.currency,
                        "attempted_vendor_invoice_date": spec.vendor_invoice_date.to_db_string(),
                        "party_id": party_id.to_string(),
                    }),
                    reason_code: Some("duplicate_vendor_ref".to_string()),
                    priority: 60,
                    due_at: None,
                    queue: "payables".to_string(),
                    available_actions: serde_json::json!([]),
                    blocked_reasons: serde_json::json!([]),
                    evidence_refs: serde_json::json!([]),
                    required: true,
                    dedupe_key: digest::duplicate_conflict_key(
                        &entity_id,
                        &party_id,
                        &vendor_ref_norm,
                    ),
                },
            )
            .await
            .map_err(PayableError::from)?;
            return Ok(RegisterOutcome {
                bill: None,
                created: false,
                duplicate_of_bill_id: Some(anchor.bill_id),
                duplicate_conflict: true,
                work_item_id: Some(item.work_item_id),
                suspect_of_bill_id: None,
            });
        }
        // Reviewer-driven override — the collision registers anyway at
        // the next serial, flagged OVERRIDDEN against the anchor.
        let group = rows::list_bills_by_ref(tx, &entity_id, &party_id, &vendor_ref_norm).await?;
        let serial = group.iter().map(|b| b.ref_serial).max().unwrap_or(0) + 1;
        bill.ref_serial = serial;
        bill.bill_id = digest::bill_identity(&entity_id, &party_id, &vendor_ref_norm, serial);
        bill.duplicate_state = DuplicateState::Overridden;
        bill.duplicate_of_bill_id = Some(anchor.bill_id);
        rows::insert_bill(tx, &bill)
            .await?
            .ok_or_else(|| PayableError::retryable("ref_serial_race"))?;
    }

    // REGISTERED event — event_seq 1 was reserved on insert.
    rows::insert_bill_event(
        tx,
        &entity_id,
        &bill.bill_id,
        1,
        BillEventKind::Registered,
        &serde_json::json!({
            "header_id": spec.header_id.to_string(),
            "party_id": party_id.to_string(),
            "vendor_reference": vendor_reference,
            "vendor_ref_norm": vendor_ref_norm,
            "ref_serial": bill.ref_serial,
            "vendor_invoice_date": spec.vendor_invoice_date.to_db_string(),
            "declared_total": crate::render::format_money(&bill.declared_total),
            "currency": bill.currency,
            "received_channel": bill.received_channel,
            "duplicate_state": bill.duplicate_state.as_str(),
            "duplicate_of_bill_id": bill.duplicate_of_bill_id.map(|b| b.to_string()),
        }),
        &inv.command_id,
        &digest::bill_event_identity(&inv.command_id, "registered"),
    )
    .await?;

    // Fuzzy duplicate scan — flagged SUSPECT + review WorkItem; the
    // registration proceeds (a fuzzy match may be a legitimate repeat
    // invoice from the vendor).
    let mut work_item_id = None;
    let mut suspect_of = None;
    if bill.duplicate_state != DuplicateState::Overridden {
        let candidates = rows::list_duplicate_candidates(
            tx,
            &entity_id,
            &party_id,
            &bill.currency,
            &bill.declared_total,
            &bill.vendor_invoice_date,
            DUP_WINDOW_DAYS,
            &bill.header_id,
        )
        .await?;
        if let Some(lookalike) = candidates.first() {
            let (item, _deduped) = workitem::create(
                tx,
                ctx,
                &NewWorkItem {
                    item_type: DUP_REVIEW_ITEM_TYPE.to_string(),
                    book_id: Some(book_id),
                    source_kind: Some(WORKITEM_SOURCE_KIND.to_string()),
                    source_id: Some(bill.bill_id.to_string()),
                    source_version: Some(bill.row_version),
                    title_key: "payables.duplicate_review".to_string(),
                    safe_parameters: serde_json::json!({
                        "bill_id": bill.bill_id.to_string(),
                        "suspect_of_bill_id": lookalike.bill_id.to_string(),
                        "vendor_reference": vendor_reference,
                        "lookalike_vendor_reference": lookalike.vendor_reference,
                        "declared_total": crate::render::format_money(&bill.declared_total),
                        "currency": bill.currency,
                        "vendor_invoice_date": spec.vendor_invoice_date.to_db_string(),
                        "lookalike_vendor_invoice_date": lookalike.vendor_invoice_date.to_db_string(),
                    }),
                    reason_code: Some("fuzzy_duplicate".to_string()),
                    priority: 40,
                    due_at: None,
                    queue: "payables".to_string(),
                    available_actions: serde_json::json!([]),
                    blocked_reasons: serde_json::json!([]),
                    evidence_refs: serde_json::json!([]),
                    required: false,
                    dedupe_key: digest::duplicate_review_key(&bill.bill_id),
                },
            )
            .await
            .map_err(PayableError::from)?;
            work_item_id = Some(item.work_item_id);
            suspect_of = Some(lookalike.bill_id);
            let mut seq = bill.event_seq;
            seq += 1;
            rows::insert_bill_event(
                tx,
                &entity_id,
                &bill.bill_id,
                seq,
                BillEventKind::DuplicateFlagged,
                &serde_json::json!({
                    "suspect_of_bill_id": lookalike.bill_id.to_string(),
                    "work_item_id": item.work_item_id.to_string(),
                }),
                &inv.command_id,
                &digest::bill_event_identity(&inv.command_id, "duplicate_flagged"),
            )
            .await?;
            let bill_update = rows::update_bill(
                tx,
                &bill,
                bill.lifecycle,
                DuplicateState::Suspect,
                work_item_id,
                suspect_of,
                None,
                None,
                bill.request_nonce,
                None,
                None,
                None,
                None,
                seq,
            )
            .await?;
            return Ok(RegisterOutcome {
                bill: Some(bill_update),
                created: true,
                duplicate_of_bill_id: suspect_of,
                duplicate_conflict: false,
                work_item_id,
                suspect_of_bill_id: suspect_of,
            });
        }
    }

    let dup_of = bill.duplicate_of_bill_id;
    Ok(RegisterOutcome {
        bill: Some(bill),
        created: true,
        duplicate_of_bill_id: dup_of,
        duplicate_conflict: false,
        work_item_id,
        suspect_of_bill_id: suspect_of,
    })
}

// ---------------------------------------------------------------------------
// submit — request the bound post approval
// ---------------------------------------------------------------------------

pub struct SubmitOutcome {
    pub bill: Bill,
    pub approval_id: Uuid,
    pub deduplicated: bool,
    pub work_item_id: Option<Uuid>,
}

/// `payables.bill.submit` — bind the intended post (the document +
/// accounting date) into a P10 approval. A rejected or expired approval
/// leaves the bill SUBMITTED-capable via `request_nonce` re-request;
/// submit re-asks deliberately when the last approval is terminal.
pub async fn submit(
    tx: &DatabaseTransaction,
    ctx: &ResolvedExecutionContext,
    inv: &Invocation,
    spec: &SubmitSpec,
) -> Result<SubmitOutcome, PayableError> {
    let entity_id = ctx.entity_id();
    let bill = rows::get_bill_for_update(tx, &entity_id, &spec.bill_id)
        .await?
        .ok_or_else(|| PayableError::not_found("ap_bills", spec.bill_id))?;

    // Re-submit from RECEIVED; re-request while still SUBMITTED after a
    // terminal approval (expire/reject/cancel-retry); a REJECTED intake
    // may be corrected and resubmitted — always a fresh request+nonce,
    // never a replay of the rejected approval.
    let re_request = matches!(
        bill.lifecycle,
        BillLifecycle::Submitted | BillLifecycle::Rejected
    );
    if bill.lifecycle != BillLifecycle::Received && !re_request {
        return Err(PayableError::forbidden(format!(
            "submit_requires_received:{}",
            bill.lifecycle.as_str()
        )));
    }

    let header = doc_rows::get_header(tx, &entity_id, &bill.header_id)
        .await
        .map_err(PayableError::from)?
        .ok_or_else(|| PayableError::dependency("bill_header_missing"))?;
    if header.status != DocumentStatus::Draft {
        return Err(PayableError::forbidden(format!(
            "document_not_draft:{}",
            header.status.as_str()
        )));
    }
    let book_id = bill
        .book_id
        .ok_or_else(|| PayableError::dependency("bill_book_missing"))?;

    // The bound intent — the would-be post envelope's digest. The
    // document row_version at request time is the pinned target.
    let bound_digest = bound_post_digest(
        ctx,
        &bill,
        header.row_version,
        &spec.accounting_date,
        &book_id,
    );

    // Re-request bumps the nonce only when the previous approval is
    // terminal; a live REQUESTED/APPROVED approval dedupes onto it.
    let prior_terminal = match bill.approval_id {
        Some(prior) => match approval::get(tx, &prior)
            .await
            .map_err(PayableError::from)?
        {
            Some(row) => matches!(
                row.state,
                ApprovalState::Rejected | ApprovalState::Expired | ApprovalState::Revoked
            ),
            None => false,
        },
        None => false,
    };
    let request_nonce = if re_request && prior_terminal {
        bill.request_nonce + 1
    } else {
        bill.request_nonce
    };

    let out = approval::request(
        tx,
        ctx,
        &NewApproval {
            operation: OP_POST.to_string(),
            contract_version: 1,
            bound_digest,
            source_kind: Some(WORKITEM_SOURCE_KIND.to_string()),
            source_id: Some(bill.bill_id.to_string()),
            source_version: Some(header.row_version),
            amount: Some(crate::render::format_money(&bill.declared_total)),
            currency: Some(bill.currency.clone()),
            beneficiary_id: bill.beneficiary_id,
            beneficiary_revision: bill.beneficiary_revision,
            policy_versions: serde_json::json!({}),
            approver_spec: serde_json::json!({
                "kind": "capability",
                "capability": "bill:approve",
                "quorum": 1,
                "sod": "requester_neq_approver",
            }),
            ttl_secs: Some(APPROVAL_TTL_SECS),
            impact_preview: serde_json::json!({
                "bill_id": bill.bill_id.to_string(),
                "header_id": bill.header_id.to_string(),
                "party_id": bill.party_id.to_string(),
                "vendor_reference": bill.vendor_reference,
                "declared_total": crate::render::format_money(&bill.declared_total),
                "currency": bill.currency,
                "planned_accounting_date": spec.accounting_date.to_db_string(),
            }),
            proposal_ref: None,
            request_nonce,
            create_work_item: true,
            book_id: Some(book_id),
        },
    )
    .await
    .map_err(PayableError::from)?;

    let seq = bill.event_seq + 1;
    rows::insert_bill_event(
        tx,
        &entity_id,
        &bill.bill_id,
        seq,
        BillEventKind::Submitted,
        &serde_json::json!({
            "approval_id": out.approval.approval_id.to_string(),
            "planned_accounting_date": spec.accounting_date.to_db_string(),
            "deduplicated": out.deduplicated,
            "request_nonce": request_nonce,
        }),
        &inv.command_id,
        &digest::bill_event_identity(&inv.command_id, "submitted"),
    )
    .await?;

    let updated = rows::update_bill(
        tx,
        &bill,
        BillLifecycle::Submitted,
        bill.duplicate_state,
        bill.duplicate_work_item_id,
        bill.duplicate_of_bill_id,
        Some(out.approval.approval_id),
        Some(spec.accounting_date),
        request_nonce,
        None,
        None,
        None,
        None,
        seq,
    )
    .await?;

    Ok(SubmitOutcome {
        bill: updated,
        approval_id: out.approval.approval_id,
        deduplicated: out.deduplicated,
        work_item_id: out.work_item_id,
    })
}

// ---------------------------------------------------------------------------
// decide — the approver's typed decision
// ---------------------------------------------------------------------------

pub enum DecideOutcome {
    /// The decision applied; the approval reached a terminal state.
    Applied {
        bill: Box<Bill>,
        approval_state: ApprovalState,
    },
    /// The approval had already expired — the expiry mark committed;
    /// the caller records a DENIED outcome so the mark persists.
    Expired,
}

/// `payables.bill.decide` — approve/reject with separation of duties
/// (the approver spec carries `requester_neq_approver`; a quorum/SoD
/// breach lands as `not_an_approver`/`self_approval`).
pub async fn decide(
    tx: &DatabaseTransaction,
    ctx: &ResolvedExecutionContext,
    inv: &Invocation,
    spec: &DecideSpec,
) -> Result<DecideOutcome, PayableError> {
    let entity_id = ctx.entity_id();
    let bill = rows::get_bill_for_update(tx, &entity_id, &spec.bill_id)
        .await?
        .ok_or_else(|| PayableError::not_found("ap_bills", spec.bill_id))?;
    if bill.lifecycle != BillLifecycle::Submitted {
        return Err(PayableError::forbidden(format!(
            "decide_requires_submitted:{}",
            bill.lifecycle.as_str()
        )));
    }
    let approval_id = bill
        .approval_id
        .ok_or_else(|| PayableError::dependency("bill_approval_missing"))?;
    let decision = ApprovalStepDecision::parse(&spec.decision)
        .ok_or_else(|| PayableError::forbidden("decision_invalid"))?;

    let out = approval::decide(tx, ctx, inv, &approval_id, decision, spec.reason.as_deref())
        .await
        .map_err(PayableError::from)?;

    match out {
        approval::DecideOutcome::Applied(approval_row) => {
            let (lifecycle, kind) = match approval_row.state {
                ApprovalState::Approved => (BillLifecycle::Approved, BillEventKind::Approved),
                ApprovalState::Rejected => (BillLifecycle::Rejected, BillEventKind::Rejected),
                // Quorum not yet met — record the step, stay SUBMITTED.
                ApprovalState::Requested => (BillLifecycle::Submitted, BillEventKind::Submitted),
                other => {
                    return Err(PayableError::dependency(format!(
                        "decide_state_unexpected:{}",
                        other.as_str()
                    )))
                }
            };
            let seq = bill.event_seq + 1;
            rows::insert_bill_event(
                tx,
                &entity_id,
                &bill.bill_id,
                seq,
                kind,
                &serde_json::json!({
                    "approval_id": approval_id.to_string(),
                    "decision": spec.decision,
                    "reason": spec.reason,
                    "approval_state": approval_row.state.as_str(),
                }),
                &inv.command_id,
                &digest::bill_event_identity(&inv.command_id, "decided"),
            )
            .await?;
            let updated = rows::update_bill(
                tx,
                &bill,
                lifecycle,
                bill.duplicate_state,
                bill.duplicate_work_item_id,
                bill.duplicate_of_bill_id,
                bill.approval_id,
                bill.planned_accounting_date,
                bill.request_nonce,
                None,
                None,
                None,
                None,
                seq,
            )
            .await?;
            Ok(DecideOutcome::Applied {
                bill: Box::new(updated),
                approval_state: approval_row.state,
            })
        }
        approval::DecideOutcome::Expired(_) => Ok(DecideOutcome::Expired),
    }
}

// ---------------------------------------------------------------------------
// post — issue the bound draft + open the payable item
// ---------------------------------------------------------------------------

pub struct PostOutcome {
    pub bill: Bill,
    pub open_item_id: Uuid,
    pub journal_id: Uuid,
    pub journal_number: Option<String>,
    pub document_number: String,
    pub snapshot_digest: String,
}

/// `payables.bill.post` — verify the bound approval (digest + document
/// version + beneficiary pin), issue the draft through C02 (which
/// re-verifies and consumes the approval), materialize the payable open
/// item, stamp the bill POSTED — all in one transaction.
pub async fn post(
    tx: &DatabaseTransaction,
    ctx: &ResolvedExecutionContext,
    inv: &Invocation,
    spec: &PostSpec,
) -> Result<PostOutcome, PayableError> {
    let entity_id = ctx.entity_id();
    let bill = rows::get_bill_for_update(tx, &entity_id, &spec.bill_id)
        .await?
        .ok_or_else(|| PayableError::not_found("ap_bills", spec.bill_id))?;
    if bill.lifecycle != BillLifecycle::Approved {
        return Err(PayableError::approval_required(format!(
            "post_requires_approved:{}",
            bill.lifecycle.as_str()
        )));
    }
    if spec.header_id != bill.header_id {
        return Err(PayableError::forbidden("header_mismatch"));
    }
    // A bill whose purchase-order match waits for a tolerance decision is not
    // posted: the match decides what the bill may relieve from goods received
    // not invoiced. The bill row is locked above and `procurement.match.apply`
    // takes the same lock first, so a match cannot appear between this check
    // and the post.
    if let Some(match_id) = rows::pending_match_for_bill(tx, &entity_id, &bill.bill_id).await? {
        return Err(PayableError::forbidden(format!("match_pending:{match_id}")));
    }
    let approval_id = bill
        .approval_id
        .ok_or_else(|| PayableError::dependency("bill_approval_missing"))?;
    let book_id = bill
        .book_id
        .ok_or_else(|| PayableError::dependency("bill_book_missing"))?;
    if spec.book_id != book_id {
        return Err(PayableError::forbidden("book_mismatch"));
    }
    let planned = bill
        .planned_accounting_date
        .ok_or_else(|| PayableError::dependency("planned_date_missing"))?;
    if planned != spec.accounting_date {
        return Err(PayableError::forbidden("accounting_date_mismatch"));
    }

    let header = doc_rows::get_header_for_update(tx, &entity_id, &bill.header_id)
        .await
        .map_err(PayableError::from)?
        .ok_or_else(|| PayableError::dependency("bill_header_missing"))?;
    if header.row_version != spec.expected_version {
        return Err(PayableError::version_conflict(
            "commercial_headers_v2",
            bill.header_id,
        ));
    }

    // 1. The lane's own binding check — the digest of this exact post
    //    intent plus the facts only the lane knows to observe: the
    //    beneficiary pin (a bank-detail move after approval →
    //    `beneficiary_moved`) and the header version.
    let bound_digest = bound_post_digest(
        ctx,
        &bill,
        header.row_version,
        &spec.accounting_date,
        &book_id,
    );
    let beneficiary_revision = match bill.beneficiary_id {
        Some(bid) => beneficiaries::current_revision(tx, bid)
            .await
            .map_err(PayableError::from)?,
        None => None,
    };
    approval::verify_binding(
        tx,
        ctx,
        inv,
        &approval_id,
        &bound_digest,
        &ObservedFacts {
            source_version: Some(header.row_version),
            beneficiary_revision,
        },
    )
    .await
    .map_err(PayableError::from)?;

    // 2. Issue the document — the kernel re-verifies the same digest,
    //    consumes the approval, posts the journal, writes the schedule
    //    (vendor terms anchored on the vendor invoice date).
    let issue_out = issue::issue_document(
        tx,
        ctx,
        inv,
        &IssueSpec {
            header_id: bill.header_id,
            expected_version: header.row_version,
            series_id: None,
            book_id: Some(book_id),
            accounting_date: spec.accounting_date,
            issue_date: Some(bill.vendor_invoice_date),
            approval_id: Some(approval_id),
            rate_version_id: None,
        },
    )
    .await
    .map_err(PayableError::from)?;

    // 3. The payable open item materializes in the same commit — the
    //    standalone call the controller's issue hook converges on. Its
    //    convergence also stamps the bill POSTED (the single place that
    //    writes the stamp, so the hook and lane paths stay identical).
    let refreshed = doc_rows::get_header(tx, &entity_id, &bill.header_id)
        .await
        .map_err(PayableError::from)?
        .ok_or_else(|| PayableError::dependency("issued_header_missing"))?;
    let materialized = super::materialize::materialize_header(tx, ctx, inv, &refreshed).await?;
    let open_item_id = materialized
        .open_item_id
        .ok_or_else(|| PayableError::dependency("open_item_not_materialized"))?;

    // 4. The converged bill carries the write-once post stamps.
    let journal_id = issue_out
        .journal_id
        .ok_or_else(|| PayableError::dependency("issue_journal_missing"))?;
    let posted = rows::get_bill_for_update(tx, &entity_id, &bill.bill_id)
        .await?
        .ok_or_else(|| PayableError::dependency("bill_missing"))?;
    if posted.lifecycle != BillLifecycle::Posted
        || posted.open_item_id != Some(open_item_id)
        || posted.issue_journal_id != Some(journal_id)
    {
        return Err(PayableError::dependency("bill_post_convergence"));
    }

    Ok(PostOutcome {
        bill: posted,
        open_item_id,
        journal_id,
        journal_number: issue_out.journal_number,
        document_number: issue_out.document_number,
        snapshot_digest: issue_out.snapshot_digest,
    })
}

// ---------------------------------------------------------------------------
// cancel + duplicate resolution
// ---------------------------------------------------------------------------

/// `payables.bill.cancel` — discard the intake before posting. The
/// pending approval revokes only when the canceller is its requester
/// (a different user's approval artifact is left to expire).
pub async fn cancel(
    tx: &DatabaseTransaction,
    ctx: &ResolvedExecutionContext,
    inv: &Invocation,
    spec: &CancelSpec,
) -> Result<Bill, PayableError> {
    let entity_id = ctx.entity_id();
    let bill = rows::get_bill_for_update(tx, &entity_id, &spec.bill_id)
        .await?
        .ok_or_else(|| PayableError::not_found("ap_bills", spec.bill_id))?;
    if !matches!(
        bill.lifecycle,
        BillLifecycle::Received | BillLifecycle::Submitted | BillLifecycle::Approved
    ) {
        return Err(PayableError::forbidden(format!(
            "cancel_requires_intake:{}",
            bill.lifecycle.as_str()
        )));
    }
    if let Some(approval_id) = bill.approval_id {
        let approval_row = approval::get(tx, &approval_id)
            .await
            .map_err(PayableError::from)?;
        if let Some(row) = approval_row {
            let requester = row
                .requester
                .get("id")
                .and_then(|v| v.as_str())
                .and_then(|s| Uuid::parse_str(s).ok());
            if matches!(
                row.state,
                ApprovalState::Requested | ApprovalState::Approved
            ) && requester == Some(ctx.principal().id())
            {
                approval::revoke(tx, ctx, inv, &approval_id, Some("bill cancelled"))
                    .await
                    .map_err(PayableError::from)?;
            }
        }
    }
    let seq = bill.event_seq + 1;
    rows::insert_bill_event(
        tx,
        &entity_id,
        &bill.bill_id,
        seq,
        BillEventKind::Cancelled,
        &serde_json::json!({ "reason": spec.reason }),
        &inv.command_id,
        &digest::bill_event_identity(&inv.command_id, "cancelled"),
    )
    .await?;
    rows::update_bill(
        tx,
        &bill,
        BillLifecycle::Cancelled,
        bill.duplicate_state,
        bill.duplicate_work_item_id,
        bill.duplicate_of_bill_id,
        bill.approval_id,
        bill.planned_accounting_date,
        bill.request_nonce,
        None,
        None,
        None,
        None,
        seq,
    )
    .await
}

/// `payables.bill.resolve_duplicate` — the reviewer's typed decision on
/// a suspect bill. CONFIRM terminalizes the bill (lifecycle DUPLICATE,
/// never postable) and resolves the lane's duplicate WorkItems;
/// LEGITIMATE clears the flag to OVERRIDDEN and resolves them.
pub async fn resolve_duplicate(
    tx: &DatabaseTransaction,
    ctx: &ResolvedExecutionContext,
    inv: &Invocation,
    spec: &ResolveDuplicateSpec,
) -> Result<Bill, PayableError> {
    let entity_id = ctx.entity_id();
    let bill = rows::get_bill_for_update(tx, &entity_id, &spec.bill_id)
        .await?
        .ok_or_else(|| PayableError::not_found("ap_bills", spec.bill_id))?;
    // Suspects are the open review cases; an OVERRIDDEN bill stays
    // reviewable — a reviewer may still CONFIRM it a duplicate (the
    // override was wrong) while LEGITIMATE is a no-op resolution.
    if !matches!(
        bill.duplicate_state,
        DuplicateState::Suspect | DuplicateState::Overridden
    ) {
        return Err(PayableError::forbidden(format!(
            "resolve_requires_suspect:{}",
            bill.duplicate_state.as_str()
        )));
    }
    let confirm = match spec.decision.as_str() {
        "CONFIRM" => true,
        "LEGITIMATE" => false,
        _ => return Err(PayableError::forbidden("decision_invalid")),
    };

    let (lifecycle, duplicate_state) = if confirm {
        (BillLifecycle::Duplicate, DuplicateState::Confirmed)
    } else {
        (bill.lifecycle, DuplicateState::Overridden)
    };
    // A confirmed duplicate on a SUBMITTED bill invalidates its pending
    // approval — revoke when the resolver is also the requester (the
    // post path is unreachable once the lifecycle leaves anyway).
    if confirm && bill.lifecycle == BillLifecycle::Submitted {
        if let Some(approval_id) = bill.approval_id {
            let approval_row = approval::get(tx, &approval_id)
                .await
                .map_err(PayableError::from)?;
            if let Some(row) = approval_row {
                let requester = row
                    .requester
                    .get("id")
                    .and_then(|v| v.as_str())
                    .and_then(|s| Uuid::parse_str(s).ok());
                if matches!(
                    row.state,
                    ApprovalState::Requested | ApprovalState::Approved
                ) && requester == Some(ctx.principal().id())
                {
                    approval::revoke(tx, ctx, inv, &approval_id, Some("duplicate confirmed"))
                        .await
                        .map_err(PayableError::from)?;
                }
            }
        }
    }

    let resolution = if confirm {
        "confirmed_duplicate"
    } else {
        "legitimate"
    };
    workitem::resolve_source_items(
        tx,
        WORKITEM_SOURCE_KIND,
        &bill.bill_id.to_string(),
        resolution,
        inv.command_id,
    )
    .await
    .map_err(PayableError::from)?;

    let seq = bill.event_seq + 1;
    rows::insert_bill_event(
        tx,
        &entity_id,
        &bill.bill_id,
        seq,
        BillEventKind::DuplicateResolved,
        &serde_json::json!({
            "decision": spec.decision,
            "reason": spec.reason,
            "duplicate_of_bill_id": bill.duplicate_of_bill_id.map(|b| b.to_string()),
        }),
        &inv.command_id,
        &digest::bill_event_identity(&inv.command_id, "duplicate_resolved"),
    )
    .await?;
    rows::update_bill(
        tx,
        &bill,
        lifecycle,
        duplicate_state,
        bill.duplicate_work_item_id,
        bill.duplicate_of_bill_id,
        bill.approval_id,
        bill.planned_accounting_date,
        bill.request_nonce,
        None,
        None,
        None,
        None,
        seq,
    )
    .await
}
