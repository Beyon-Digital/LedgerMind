//! The command surface of `finance::commercial::documents` — every write
//! is a command through `uow::execute` (receipt + effects + audit + outbox
//! in the same tx). Posting-adjacent commands declare `envelope.posting`
//! so the UoW takes period guards in contract order before the handler.

use sea_orm::DatabaseTransaction;
use uuid::Uuid;

use crate::db::DbRegistry;
use crate::finance::authorization::{capability, ResolvedExecutionContext};
use crate::finance::commands::envelope::{CommandEnvelope, CommandTarget, PostingScope};
use crate::finance::commands::types::{BusinessId, NewEffect, OutcomeKind};
use crate::finance::commands::uow;
use crate::finance::commands::uow::Execution;
use crate::finance::sales::service as sales_service;

use super::corrections;
use super::drafts;
use super::error::DocumentError;
use super::issue;
use super::rows;
use super::types::*;

/// Command-type vocabulary (the `command_type` on receipts).
pub const OP_SERIES_UPSERT: &str = "commercial.document_series.upsert";
pub const OP_DRAFT: &str = "commercial.document.draft";
pub const OP_UPDATE: &str = "commercial.document.update";
pub const OP_DISCARD: &str = "commercial.document.discard";
pub const OP_ISSUE: &str = "commercial.document.issue";
pub const OP_VOID: &str = "commercial.document.void";
pub const OP_CORRECT: &str = "commercial.document.correct";
pub const OP_CANCEL_REPLACE: &str = "commercial.document.cancel_replace";
pub const OP_FULFILL: &str = "commercial.document.fulfill";

/// Document commands take no document_kind — the draft row's kind picks
/// the capability set. Receivable-side ops gate on the invoice
/// vocabulary; payable-side on the bill vocabulary (documented in
/// contract-impact).
const EFFECT_DOCUMENT: &str = "COMMERCIAL_DOCUMENT";
#[allow(dead_code)]
const EFFECT_SCHEDULE: &str = "COMMERCIAL_SCHEDULE";
const EFFECT_FULFILLMENT: &str = "COMMERCIAL_FULFILLMENT";
const EFFECT_CREDIT: &str = "COMMERCIAL_CREDIT_LINK";

fn require(ctx: &ResolvedExecutionContext, cap: &str) -> Result<(), DocumentError> {
    if !ctx.has_capability(cap) {
        return Err(DocumentError::forbidden(format!("capability:{cap}")));
    }
    Ok(())
}

fn draft_capability(kind: DocumentKind) -> &'static str {
    match kind.side() {
        DocumentSide::Receivable => capability::INVOICE_DRAFT,
        DocumentSide::Payable => capability::BILL_DRAFT,
    }
}

fn issue_capability(kind: DocumentKind) -> &'static str {
    match kind.side() {
        DocumentSide::Receivable => capability::INVOICE_ISSUE,
        DocumentSide::Payable => capability::BILL_POST,
    }
}

/// Corrections + voids gate on the correction vocabulary (receivable) /
/// bill-approve (payable) — there is no dedicated void capability in v1.
fn correction_capability(kind: DocumentKind) -> &'static str {
    match kind.side() {
        DocumentSide::Receivable => capability::INVOICE_CORRECT,
        DocumentSide::Payable => capability::BILL_APPROVE,
    }
}

/// The outer gate only proves *either* side's vocabulary; a header's kind
/// is immutable once drafted, so a pre-read inside the command tx pins the
/// capability check to the actual document — same pattern as the draft
/// path's `require(&inv.context, draft_capability(header.kind))`.
async fn require_kind_capability(
    tx: &DatabaseTransaction,
    inv: &uow::Invocation,
    header_id: Uuid,
    capability_for: fn(DocumentKind) -> &'static str,
) -> Result<(), DocumentError> {
    let kind = rows::get_header(tx, &inv.context.entity_id(), &header_id)
        .await?
        .ok_or_else(|| DocumentError::not_found("document", header_id))?
        .kind;
    require(&inv.context, capability_for(kind))
}

fn envelope(
    ctx: &ResolvedExecutionContext,
    operation: &str,
    idempotency_key: &str,
    payload: serde_json::Value,
    target: Option<CommandTarget>,
    posting: Option<PostingScope>,
    approval_id: Option<Uuid>,
) -> CommandEnvelope {
    CommandEnvelope {
        command_type: operation.to_string(),
        contract_version: 1,
        idempotency_key: idempotency_key.to_string(),
        entity_id: ctx.entity_id(),
        book_id: ctx.book_id(),
        target,
        payload,
        source_refs: vec![],
        correlation_id: ctx.correlation_id().map(str::to_string),
        causation_id: ctx.causation_id().map(str::to_string),
        approval_id,
        policy_revision: None,
        claim_id: None,
        posting,
    }
}

fn effect(kind: &str, key: String, book: Option<Uuid>, result_ref: Option<String>) -> NewEffect {
    NewEffect {
        effect_kind: kind.to_string(),
        effect_key: key,
        target_book_id: book,
        target: result_ref.clone(),
        request_digest: None,
        outcome: OutcomeKind::Succeeded,
        result_ref,
    }
}

fn bid(kind: &str, id: impl std::fmt::Display) -> BusinessId {
    BusinessId {
        kind: kind.to_string(),
        id: id.to_string(),
    }
}

fn posting_scope(
    date: crate::finance::context::AccountingDate,
    book: Option<Uuid>,
) -> Option<PostingScope> {
    book.map(|b| PostingScope {
        accounting_date: date,
        book_ids: vec![b],
    })
}

/// The book a posting-adjacent command declares on the envelope: an
/// explicit spec book wins; otherwise the target header's own book — a
/// `None` spec must not skip the period lock for the book the document
/// actually posts to. Resolves with a short tenant read before the UoW
/// claims the command (header `book_id` is immutable once drafted, so
/// the pre-read can't go stale).
async fn scope_book(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    header_id: Option<Uuid>,
    declared: Option<Uuid>,
) -> Result<Option<Uuid>, DocumentError> {
    if declared.is_some() {
        return Ok(declared);
    }
    let Some(id) = header_id else {
        return Ok(None);
    };
    let entity_id = ctx.entity_id();
    let target = crate::finance::authorization::resolve::open_routing_target(registry, ctx.route())
        .await
        .map_err(DocumentError::from)?;
    crate::db::routing::with_tenant_connection(registry, target, move |tx| {
        Box::pin(async move {
            let header = rows::get_header(tx, &entity_id, &id).await?;
            Ok(header.and_then(|h| h.book_id))
        })
    })
    .await
}

// ---------------------------------------------------------------------------
// series
// ---------------------------------------------------------------------------

/// `commercial.document_series.upsert` — `policy:manage`.
pub async fn upsert_series(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
    spec: SeriesUpsertSpec,
) -> Result<Execution, DocumentError> {
    require(ctx, capability::POLICY_MANAGE)?;
    let echo = serde_json::json!({
        "document_kind": spec.kind.as_str(),
        "code": spec.code,
        "label": spec.label,
        "prefix": spec.prefix,
        "fiscal_profile": spec.fiscal_profile.as_str(),
        "numbering_scope": spec.numbering_scope.as_str(),
        "next_number_start": spec.next_number_start,
        "requires_approval": spec.requires_approval,
        "is_active": spec.is_active,
    });
    let env = envelope(
        ctx,
        OP_SERIES_UPSERT,
        idempotency_key,
        echo,
        None,
        None,
        None,
    );
    uow::execute(registry, ctx, env, move |tx, inv| {
        Box::pin(async move {
            let series = rows::upsert_series(tx, &inv.context.entity_id(), &spec)
                .await
                .map_err(DocumentError::into_command)?;
            Ok(uow::succeeded(
                serde_json::json!({"series_id": series.series_id.to_string()}),
                vec![bid("DOCUMENT_SERIES", series.series_id)],
                vec![effect(
                    EFFECT_DOCUMENT,
                    "series:0".into(),
                    None,
                    Some(series.series_id.to_string()),
                )],
            ))
        })
    })
    .await
    .map_err(DocumentError::from)
}

// ---------------------------------------------------------------------------
// draft lifecycle
// ---------------------------------------------------------------------------

fn draft_payload(spec: &DraftSpec) -> serde_json::Value {
    let mut payload = serde_json::json!({
        "document_kind": spec.kind.as_str(),
        "party_id": spec.party_id.to_string(),
        "book_id": spec.book_id.to_string(),
        "series_id": spec.series_id.map(|v| v.to_string()),
        "currency": spec.currency,
        "payment_terms_id": spec.payment_terms_id.map(|v| v.to_string()),
        "due_date": spec.due_date.map(|d| d.to_db_string()),
        "original_header_id": spec.original_header_id.map(|v| v.to_string()),
        "independent_credit_reason": spec.independent_credit_reason,
        "doc_discount_percent": spec.doc_discount_percent,
        "doc_discount_amount": spec.doc_discount_amount,
        "memo": spec.memo,
        "source_channel": spec.source_channel,
        "lines": spec.lines.iter().map(|l| {
            let mut line = serde_json::json!({
                "catalog_item_id": l.catalog_item_id.map(|v| v.to_string()),
                "description": l.description,
                "quantity": l.quantity,
                "unit_price": l.unit_price,
                "uom_code": l.uom_code,
                "discount_percent": l.discount_percent,
                "tax_code": l.tax_code,
                "tax_mode": l.tax_mode.map(|m| match m {
                    crate::tax::types::TaxMode::Exclusive => "EXCLUSIVE",
                    crate::tax::types::TaxMode::Inclusive => "INCLUSIVE",
                }),
                "account_id": l.account_id.map(|v| v.to_string()),
                "dimension_set_id": l.dimension_set_id.map(|v| v.to_string()),
                "source_line_ref": l.source_line_ref,
            });
            insert_line_tax_intent(&mut line, &l.tax);
            line
        }).collect::<Vec<_>>(),
    });
    // The tax fields join the payload only when stated, so the idempotency
    // digest of every request that does not use them is unchanged.
    if let Some(date) = &spec.tax.tax_date {
        payload["tax_date"] = serde_json::json!(date.to_db_string());
    }
    if let Some(place) = &spec.tax.place_of_supply {
        payload["place_of_supply"] =
            serde_json::json!({ "value": place.value, "reason": place.reason });
    }
    if let Some(id) = &spec.tax.registration {
        payload["tax_registration_id"] = serde_json::json!(id);
    }
    if spec.tax.inputs.is_stated() {
        payload["tax_inputs"] = tax_inputs_payload(&spec.tax.inputs);
    }
    payload
}

/// The stated keys of a draft's `tax_inputs`, `null` where one is removed.
fn tax_inputs_payload(inputs: &TaxInputsSpec) -> serde_json::Value {
    let mut out = serde_json::json!({});
    if let Some(stated) = &inputs.reverse_charge {
        out["reverse_charge"] = match stated {
            Some(r) => serde_json::json!({ "value": r.value, "reason": r.reason }),
            None => serde_json::Value::Null,
        };
    }
    if let Some(stated) = &inputs.withholding {
        out["withholding"] = match stated {
            Some(WithholdingSpec::Section {
                section,
                catch_up_base,
            }) => serde_json::json!({ "section": section, "catch_up_base": catch_up_base }),
            Some(WithholdingSpec::None { reason }) => {
                serde_json::json!({ "none_reason": reason })
            }
            None => serde_json::Value::Null,
        };
    }
    if let Some(stated) = &inputs.collection {
        out["collection"] = match stated {
            Some(section) => serde_json::json!({ "section": section }),
            None => serde_json::Value::Null,
        };
    }
    out
}

/// Add a line's tax choice and reason to its payload entry when stated.
fn insert_line_tax_intent(line: &mut serde_json::Value, tax: &LineTaxIntent) {
    if let Some(choice) = tax.choice {
        line["tax_choice"] = serde_json::json!(choice.as_str());
    }
    if let Some(reason) = &tax.reason {
        line["tax_reason"] = serde_json::json!(reason);
    }
    if let Some(stated) = &tax.itc_override {
        line["itc_override"] = serde_json::json!({
            "outcome": crate::tax::itc::outcome_token(stated.outcome),
            "reason": stated.reason,
        });
    }
    if let Some(code) = &tax.hsn_sac {
        line["hsn_sac"] = serde_json::json!(code);
    }
}

/// `commercial.document.draft`.
pub async fn draft_document(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
    spec: DraftSpec,
) -> Result<Execution, DocumentError> {
    require(ctx, draft_capability(spec.kind))?;
    let env = envelope(
        ctx,
        OP_DRAFT,
        idempotency_key,
        draft_payload(&spec),
        None,
        None,
        None,
    );
    uow::execute(registry, ctx, env, move |tx, inv| {
        Box::pin(async move {
            let header = drafts::create_draft(tx, &inv.context, &inv, &spec)
                .await
                .map_err(DocumentError::into_command)?;
            Ok(uow::succeeded(
                serde_json::json!({
                    "header_id": header.header_id.to_string(),
                    "temporary_ref": header.temporary_ref,
                    "status": header.status.as_str(),
                    "row_version": header.row_version,
                }),
                vec![bid("COMMERCIAL_DOCUMENT", header.header_id)],
                vec![effect(
                    EFFECT_DOCUMENT,
                    "document:0".into(),
                    header.book_id,
                    Some(header.header_id.to_string()),
                )],
            ))
        })
    })
    .await
    .map_err(DocumentError::from)
}

/// `commercial.document.update` — the capability follows the draft's
/// stored kind (resolved inside the handler via the loaded row).
pub async fn update_document(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
    spec: UpdateDraftSpec,
) -> Result<Execution, DocumentError> {
    // Capability is checked inside the handler once the kind is known —
    // the cheap outer gate covers both side vocabularies.
    if !ctx.has_capability(capability::INVOICE_DRAFT) && !ctx.has_capability(capability::BILL_DRAFT)
    {
        return Err(DocumentError::forbidden("capability:document:draft"));
    }
    let echo = serde_json::json!({
        "header_id": spec.header_id.to_string(),
        "expected_version": spec.expected_version,
    });
    let env = envelope(ctx, OP_UPDATE, idempotency_key, echo, None, None, None);
    uow::execute(registry, ctx, env, move |tx, inv| {
        Box::pin(async move {
            let header = drafts::update_draft(tx, &inv.context, &spec)
                .await
                .map_err(DocumentError::into_command)?;
            require(&inv.context, draft_capability(header.kind))
                .map_err(DocumentError::into_command)?;
            Ok(uow::succeeded(
                serde_json::json!({
                    "header_id": header.header_id.to_string(),
                    "row_version": header.row_version,
                }),
                vec![bid("COMMERCIAL_DOCUMENT", header.header_id)],
                vec![effect(
                    EFFECT_DOCUMENT,
                    "document:0".into(),
                    header.book_id,
                    Some(header.header_id.to_string()),
                )],
            ))
        })
    })
    .await
    .map_err(DocumentError::from)
}

/// `commercial.document.discard` — drafts only.
pub async fn discard_document(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
    spec: DiscardSpec,
) -> Result<Execution, DocumentError> {
    if !ctx.has_capability(capability::INVOICE_DRAFT) && !ctx.has_capability(capability::BILL_DRAFT)
    {
        return Err(DocumentError::forbidden("capability:document:draft"));
    }
    let echo = serde_json::json!({
        "header_id": spec.header_id.to_string(),
        "expected_version": spec.expected_version,
    });
    let env = envelope(ctx, OP_DISCARD, idempotency_key, echo, None, None, None);
    uow::execute(registry, ctx, env, move |tx, inv| {
        Box::pin(async move {
            drafts::discard_draft(tx, &inv.context, &spec)
                .await
                .map_err(DocumentError::into_command)?;
            Ok(uow::succeeded(
                serde_json::json!({"discarded": spec.header_id.to_string()}),
                vec![bid("COMMERCIAL_DOCUMENT", spec.header_id)],
                vec![],
            ))
        })
    })
    .await
    .map_err(DocumentError::from)
}

// ---------------------------------------------------------------------------
// issue
// ---------------------------------------------------------------------------

/// `commercial.document.issue` — `invoice:issue` / `bill:post` by side.
pub async fn issue_document(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
    spec: IssueSpec,
) -> Result<Execution, DocumentError> {
    if !ctx.has_capability(capability::INVOICE_ISSUE) && !ctx.has_capability(capability::BILL_POST)
    {
        return Err(DocumentError::forbidden("capability:document:issue"));
    }
    let echo = serde_json::json!({
        "header_id": spec.header_id.to_string(),
        "expected_version": spec.expected_version,
        "series_id": spec.series_id.map(|v| v.to_string()),
        "book_id": spec.book_id.map(|v| v.to_string()),
        "accounting_date": spec.accounting_date.to_db_string(),
        "issue_date": spec.issue_date.map(|d| d.to_db_string()),
    });
    let env = envelope(
        ctx,
        OP_ISSUE,
        idempotency_key,
        echo,
        Some(CommandTarget {
            resource_kind: "commercial_document".into(),
            resource_id: spec.header_id.to_string(),
            expected_version: Some(spec.expected_version),
        }),
        posting_scope(
            spec.accounting_date,
            scope_book(registry, ctx, Some(spec.header_id), spec.book_id).await?,
        ),
        spec.approval_id,
    );
    uow::execute(registry, ctx, env, move |tx, inv| {
        Box::pin(async move {
            require_kind_capability(tx, &inv, spec.header_id, issue_capability)
                .await
                .map_err(DocumentError::into_command)?;
            let outcome = issue::issue_document(tx, &inv.context, &inv, &spec)
                .await
                .map_err(DocumentError::into_command)?;
            let mut effects = vec![effect(
                EFFECT_DOCUMENT,
                "document:0".into(),
                spec.book_id,
                Some(outcome.header_id.to_string()),
            )];
            if let Some(jid) = outcome.journal_id {
                effects.push(effect(
                    "BOOK_JOURNAL",
                    "journal:0".into(),
                    spec.book_id,
                    Some(jid.to_string()),
                ));
            }
            Ok(uow::succeeded(
                serde_json::json!({
                    "header_id": outcome.header_id.to_string(),
                    "document_number": outcome.document_number,
                    "sequence_number": outcome.sequence_number,
                    "series_id": outcome.series_id.to_string(),
                    "fiscal_year_key": outcome.fiscal_year_key,
                    "journal_id": outcome.journal_id.map(|v| v.to_string()),
                    "journal_number": outcome.journal_number,
                    "evidence_id": outcome.evidence_id.to_string(),
                    "snapshot_digest": outcome.snapshot_digest,
                    "calc_version": outcome.calc_version,
                    "policy_version": outcome.policy_version,
                    "net_total": outcome.net_total.to_string(),
                    "tax_total": outcome.tax_total.to_string(),
                    "gross_total": outcome.gross_total.to_string(),
                }),
                vec![
                    bid("COMMERCIAL_DOCUMENT", outcome.header_id),
                    bid("DOCUMENT_SERIES", outcome.series_id),
                ],
                effects,
            ))
        })
    })
    .await
    .map_err(DocumentError::from)
}

// ---------------------------------------------------------------------------
// corrections
// ---------------------------------------------------------------------------

/// `commercial.document.void`.
pub async fn void_document(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
    spec: VoidSpec,
) -> Result<Execution, DocumentError> {
    if !ctx.has_capability(capability::INVOICE_CORRECT)
        && !ctx.has_capability(capability::BILL_APPROVE)
    {
        return Err(DocumentError::forbidden("capability:document:void"));
    }
    let echo = serde_json::json!({
        "header_id": spec.header_id.to_string(),
        "expected_version": spec.expected_version,
        "reason": spec.reason,
        "accounting_date": spec.accounting_date.to_db_string(),
        "book_id": spec.book_id.map(|v| v.to_string()),
    });
    let env = envelope(
        ctx,
        OP_VOID,
        idempotency_key,
        echo,
        Some(CommandTarget {
            resource_kind: "commercial_document".into(),
            resource_id: spec.header_id.to_string(),
            expected_version: Some(spec.expected_version),
        }),
        posting_scope(
            spec.accounting_date,
            scope_book(registry, ctx, Some(spec.header_id), spec.book_id).await?,
        ),
        spec.approval_id,
    );
    uow::execute(registry, ctx, env, move |tx, inv| {
        Box::pin(async move {
            require_kind_capability(tx, &inv, spec.header_id, correction_capability)
                .await
                .map_err(DocumentError::into_command)?;
            let outcome = corrections::void_document(tx, &inv.context, &inv, &spec, None)
                .await
                .map_err(DocumentError::into_command)?;
            let mut effects = vec![effect(
                EFFECT_DOCUMENT,
                "document:0".into(),
                spec.book_id,
                Some(outcome.header_id.to_string()),
            )];
            if let Some(jid) = outcome.void_journal_id {
                effects.push(effect(
                    "BOOK_JOURNAL",
                    "void-journal:0".into(),
                    spec.book_id,
                    Some(jid.to_string()),
                ));
            }
            Ok(uow::succeeded(
                serde_json::json!({
                    "header_id": outcome.header_id.to_string(),
                    "status": "VOID",
                    "void_journal_id": outcome.void_journal_id.map(|v| v.to_string()),
                    "void_journal_number": outcome.void_journal_number,
                }),
                vec![bid("COMMERCIAL_DOCUMENT", outcome.header_id)],
                effects,
            ))
        })
    })
    .await
    .map_err(DocumentError::from)
}

/// `commercial.document.correct` — draft + issue of the correction
/// document in ONE command (§10.4).
pub async fn correct_document(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
    spec: CorrectSpec,
) -> Result<Execution, DocumentError> {
    if !ctx.has_capability(capability::INVOICE_CORRECT)
        && !ctx.has_capability(capability::BILL_APPROVE)
    {
        return Err(DocumentError::forbidden("capability:document:correct"));
    }
    let echo = serde_json::json!({
        "original_header_id": spec.original_header_id.map(|v| v.to_string()),
        "expected_original_version": spec.expected_original_version,
        "series_id": spec.series_id.map(|v| v.to_string()),
        "reason": spec.reason,
        "accounting_date": spec.accounting_date.to_db_string(),
        "issue_date": spec.issue_date.map(|d| d.to_db_string()),
        "party_id": spec.party_id.map(|v| v.to_string()),
        "book_id": spec.book_id.map(|v| v.to_string()),
        "currency": spec.currency,
        "correction_kind": spec.correction_kind.map(|k| k.as_str()),
        "lines": spec.lines.as_ref().map(|ls| ls.iter().map(|l| {
            let mut line = serde_json::json!({
                "description": l.description,
                "quantity": l.quantity,
                "unit_price": l.unit_price,
                "tax_code": l.tax_code,
            });
            insert_line_tax_intent(&mut line, &l.tax);
            line
        }).collect::<Vec<_>>()),
    });
    let env = envelope(
        ctx,
        OP_CORRECT,
        idempotency_key,
        echo,
        spec.original_header_id.map(|id| CommandTarget {
            resource_kind: "commercial_document".into(),
            resource_id: id.to_string(),
            expected_version: spec.expected_original_version,
        }),
        posting_scope(
            spec.accounting_date,
            scope_book(registry, ctx, spec.original_header_id, spec.book_id).await?,
        ),
        spec.approval_id,
    );
    uow::execute(registry, ctx, env, move |tx, inv| {
        Box::pin(async move {
            if let Some(original_id) = spec.original_header_id {
                require_kind_capability(tx, &inv, original_id, correction_capability)
                    .await
                    .map_err(DocumentError::into_command)?;
            } else if let Some(kind) = spec.correction_kind {
                require(&inv.context, correction_capability(kind))
                    .map_err(DocumentError::into_command)?;
            }
            let draft = corrections::create_correction_draft(tx, &inv.context, &inv, &spec)
                .await
                .map_err(DocumentError::into_command)?;
            let issued = issue::issue_document(
                tx,
                &inv.context,
                &inv,
                &IssueSpec {
                    header_id: draft.header_id,
                    expected_version: draft.row_version,
                    series_id: spec.series_id,
                    book_id: draft.book_id,
                    accounting_date: spec.accounting_date,
                    issue_date: spec.issue_date,
                    approval_id: spec.approval_id,
                    rate_version_id: None,
                },
            )
            .await
            .map_err(DocumentError::into_command)?;
            let mut effects = vec![effect(
                EFFECT_DOCUMENT,
                "document:0".into(),
                draft.book_id,
                Some(draft.header_id.to_string()),
            )];
            if let Some(jid) = issued.journal_id {
                effects.push(effect(
                    "BOOK_JOURNAL",
                    "journal:0".into(),
                    draft.book_id,
                    Some(jid.to_string()),
                ));
            }
            if issued.credit_link_created {
                effects.push(effect(
                    EFFECT_CREDIT,
                    "credit-link:0".into(),
                    None,
                    Some(draft.header_id.to_string()),
                ));
            }
            Ok(uow::succeeded(
                serde_json::json!({
                    "correction_header_id": draft.header_id.to_string(),
                    "document_number": issued.document_number,
                    "journal_id": issued.journal_id.map(|v| v.to_string()),
                    "original_header_id": spec.original_header_id.map(|v| v.to_string()),
                }),
                vec![bid("COMMERCIAL_DOCUMENT", draft.header_id)],
                effects,
            ))
        })
    })
    .await
    .map_err(DocumentError::from)
}

/// `commercial.document.cancel_replace` — void + replacement issue in
/// ONE command.
pub async fn cancel_replace(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
    spec: CancelReplaceSpec,
) -> Result<Execution, DocumentError> {
    if !ctx.has_capability(capability::INVOICE_CORRECT)
        && !ctx.has_capability(capability::BILL_APPROVE)
    {
        return Err(DocumentError::forbidden(
            "capability:document:cancel_replace",
        ));
    }
    let echo = serde_json::json!({
        "original_document_id": spec.original_document_id.to_string(),
        "expected_original_version": spec.expected_original_version,
        "void_reason": spec.void_reason,
        "accounting_date": spec.accounting_date.to_db_string(),
        "book_id": spec.book_id.map(|v| v.to_string()),
    });
    let env = envelope(
        ctx,
        OP_CANCEL_REPLACE,
        idempotency_key,
        echo,
        Some(CommandTarget {
            resource_kind: "commercial_document".into(),
            resource_id: spec.original_document_id.to_string(),
            expected_version: Some(spec.expected_original_version),
        }),
        posting_scope(
            spec.accounting_date,
            scope_book(registry, ctx, Some(spec.original_document_id), spec.book_id).await?,
        ),
        spec.approval_id,
    );
    uow::execute(registry, ctx, env, move |tx, inv| {
        Box::pin(async move {
            require_kind_capability(tx, &inv, spec.original_document_id, correction_capability)
                .await
                .map_err(DocumentError::into_command)?;
            // The replacement is a fresh *original-kind* issue —
            // correction authority alone must not mint a new invoice/bill.
            require_kind_capability(tx, &inv, spec.original_document_id, issue_capability)
                .await
                .map_err(DocumentError::into_command)?;
            let outcome = corrections::cancel_replace(tx, &inv.context, &inv, &spec)
                .await
                .map_err(DocumentError::into_command)?;
            Ok(uow::succeeded(
                serde_json::json!({
                    "voided_header_id": outcome.voided.header_id.to_string(),
                    "void_journal_id": outcome.voided.void_journal_id.map(|v| v.to_string()),
                    "replacement_header_id": outcome.replacement.header_id.to_string(),
                    "replacement_document_number": outcome.replacement_issue.document_number,
                    "replacement_journal_id": outcome.replacement_issue.journal_id.map(|v| v.to_string()),
                }),
                vec![
                    bid("COMMERCIAL_DOCUMENT", outcome.voided.header_id),
                    bid("COMMERCIAL_DOCUMENT", outcome.replacement.header_id),
                ],
                vec![
                    effect(
                        EFFECT_DOCUMENT,
                        "document:voided".into(),
                        spec.book_id,
                        Some(outcome.voided.header_id.to_string()),
                    ),
                    effect(
                        EFFECT_DOCUMENT,
                        "document:replacement".into(),
                        spec.book_id,
                        Some(outcome.replacement.header_id.to_string()),
                    ),
                ],
            ))
        })
    })
    .await
    .map_err(DocumentError::from)
}

/// `commercial.document.fulfill`. For an invoice with stock-linked lines the
/// call delivers stock, so it declares the posting scope of the invoice's book
/// and the delivery date (a closed period refuses it) and, in the command, needs
/// a capability that may post an inventory issue besides the draft one. For any
/// other document it is the plain state write, with no posting scope.
pub async fn fulfill_document(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
    spec: FulfillSpec,
) -> Result<Execution, DocumentError> {
    if !ctx.has_capability(capability::INVOICE_DRAFT) && !ctx.has_capability(capability::BILL_DRAFT)
    {
        return Err(DocumentError::forbidden("capability:document:fulfill"));
    }
    let mut echo = serde_json::json!({
        "header_id": spec.header_id.to_string(),
        "expected_fulfillment_version": spec.expected_fulfillment_version,
        "state": spec.state.as_str(),
        "quantity_fulfilled": spec.quantity_fulfilled.to_string(),
    });
    let mut posting = None;
    if !spec.lines.is_empty() {
        let date = spec
            .delivery_date
            .ok_or_else(|| DocumentError::forbidden("delivery_date_required"))?;
        posting = posting_scope(
            date,
            scope_book(registry, ctx, Some(spec.header_id), spec.book_id).await?,
        );
        echo["lines"] = spec
            .lines
            .iter()
            .map(|l| {
                serde_json::json!({
                    "line_id": l.line_id.to_string(),
                    "qty": l.qty.to_string(),
                })
            })
            .collect::<Vec<_>>()
            .into();
        echo["warehouse_id"] = spec.warehouse_id.map(|v| v.to_string()).into();
        echo["location_id"] = spec.location_id.map(|v| v.to_string()).into();
        echo["delivery_date"] = date.to_db_string().into();
        echo["book_id"] = spec.book_id.map(|v| v.to_string()).into();
    }
    let env = envelope(ctx, OP_FULFILL, idempotency_key, echo, None, posting, None);
    uow::execute(registry, ctx, env, move |tx, inv| {
        Box::pin(async move {
            require_kind_capability(tx, &inv, spec.header_id, draft_capability)
                .await
                .map_err(DocumentError::into_command)?;
            let out = drafts::fulfill(tx, &inv.context, &inv, &spec)
                .await
                .map_err(DocumentError::into_command)?;
            let f = out.fulfillment;
            let mut result = serde_json::json!({
                "fulfillment_id": f.fulfillment_id.to_string(),
                "state": f.state.as_str(),
                "quantity_fulfilled": f.quantity_fulfilled.to_string(),
                "row_version": f.row_version,
            });
            let mut bids = vec![bid("COMMERCIAL_FULFILLMENT", f.fulfillment_id)];
            let mut effects = vec![effect(
                EFFECT_FULFILLMENT,
                "fulfillment:0".into(),
                None,
                Some(f.fulfillment_id.to_string()),
            )];
            if let Some(delivery) = &out.delivery {
                result["delivery"] = sales_service::delivery_json(&delivery.delivery);
                result["lines"] = delivery
                    .lines
                    .iter()
                    .map(sales_service::delivery_line_json)
                    .collect::<Vec<_>>()
                    .into();
                result["journals"] = sales_service::journals_json(&delivery.journals).into();
                let (delivery_bids, delivery_effects) = sales_service::delivery_effects(delivery);
                bids.extend(delivery_bids);
                effects.extend(delivery_effects);
            }
            Ok(uow::succeeded(result, bids, effects))
        })
    })
    .await
    .map_err(DocumentError::from)
}

#[cfg(test)]
mod payload_tests;
