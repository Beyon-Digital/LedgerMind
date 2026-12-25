//! Claim lifecycle handlers — register → submit → decide → post →
//! (void | sync), mirroring `payables::bills` while swapping the intake
//! axis: the claim owns its line/receipt set and builds the bound BILL
//! drafts inside submit (the employee payable draft and, when
//! company-paid lines exist, the corporate-card draft to the card
//! program party).
//!
//! The linearization point is the P10 approval bound at submit over the
//! exact `expenses.claim.post` intent — post verifies it (digest +
//! bound source version + beneficiary pin) and issues the drafts; the
//! C02 issue hook materializes the `ap_open_items` payable(s) inside
//! the same transaction.

use std::collections::BTreeSet;

use chrono::Utc;
use rust_decimal::Decimal;
use sea_orm::DatabaseTransaction;
use uuid::Uuid;

use crate::finance::authorization::ResolvedExecutionContext;
use crate::finance::commands::envelope::{CommandEnvelope, CommandTarget};
use crate::finance::commands::uow::Invocation;
use crate::finance::commercial::documents::corrections;
use crate::finance::commercial::documents::determine::TaxCarry;
use crate::finance::commercial::documents::digest as doc_digest;
use crate::finance::commercial::documents::draft_tax::{HeaderTax, TaxDoc};
use crate::finance::commercial::documents::drafts;
use crate::finance::commercial::documents::input_credit;
use crate::finance::commercial::documents::issue;
use crate::finance::commercial::documents::rows as doc_rows;
use crate::finance::commercial::documents::types::{
    DocumentHeader, DocumentKind, DocumentStatus, DraftLineSpec, DraftSpec, IssueSpec,
    LineTaxIntent, SupplierInvoice,
};
use crate::finance::commercial::documents::unsaved;
use crate::finance::commercial::master_data::types::{PartyRoleKind, PartyStatus};
use crate::finance::commercial::master_data::{beneficiaries, parties};
use crate::finance::context::AccountingDate;
use crate::finance::quick_entry::{describe, ensure_total, PurchaseFacts};
use crate::finance::workflow::types::{
    ApprovalState, ApprovalStepDecision, NewApproval, NewWorkItem, ObservedFacts, PolicyInput,
};
use crate::finance::workflow::{approval, policy as p10_policy, workitem};
use crate::tax::returns::registrations;
use crate::tax::types::TaxMode;

use super::digest;
use super::error::ExpenseError;
use super::policy as profile;
use super::rows;
use super::types::*;

pub const OP_POST: &str = "expenses.claim.post";

const WORKITEM_SOURCE_KIND: &str = "expense_claim";
const APPROVAL_TTL_SECS: i64 = 7 * 86_400;
const DOC_SOURCE_CHANNEL: &str = "API";

// ---------------------------------------------------------------------------
// The bound post intent — submit and post construct the IDENTICAL
// envelope material so the payload digests match byte-for-byte.
// ---------------------------------------------------------------------------

/// The payload both sides of the binding construct for
/// `expenses.claim.post`. `expected_version` pins the claim's
/// submitted-state version — the approval's bound `source_version` pins
/// the document draft's.
pub fn post_payload(
    claim_id: &Uuid,
    book_id: &Uuid,
    accounting_date: &AccountingDate,
    expected_version: i64,
) -> serde_json::Value {
    serde_json::json!({
        "claim_id": claim_id.to_string(),
        "book_id": book_id.to_string(),
        "accounting_date": accounting_date.to_db_string(),
        "expected_version": expected_version,
    })
}

/// The would-be post envelope with `approval_id = None` — submit binds
/// its digest; post re-derives and verifies it. CommandTarget pins the
/// claim resource.
pub fn post_intent_envelope(
    ctx: &ResolvedExecutionContext,
    claim_id: &Uuid,
    book_id: &Uuid,
    accounting_date: &AccountingDate,
    claim_version: i64,
) -> CommandEnvelope {
    CommandEnvelope {
        command_type: OP_POST.to_string(),
        contract_version: 1,
        idempotency_key: String::new(),
        entity_id: ctx.entity_id(),
        book_id: Some(*book_id),
        target: Some(CommandTarget {
            resource_kind: WORKITEM_SOURCE_KIND.to_string(),
            resource_id: claim_id.to_string(),
            expected_version: Some(claim_version),
        }),
        payload: post_payload(claim_id, book_id, accounting_date, claim_version),
        source_refs: vec![],
        correlation_id: None,
        causation_id: None,
        approval_id: None,
        policy_revision: None,
        claim_id: None,
        posting: None,
    }
}

/// The digest the approval binds — the `header_version` is the bound
/// draft's row_version (stable from submit through post), exactly the
/// version `spec.expected_version` restates at post time.
pub fn bound_post_digest(
    ctx: &ResolvedExecutionContext,
    claim_id: &Uuid,
    book_id: &Uuid,
    accounting_date: &AccountingDate,
    header_version: i64,
) -> String {
    post_intent_envelope(ctx, claim_id, book_id, accounting_date, header_version).payload_digest()
}

// ---------------------------------------------------------------------------
// small helpers
// ---------------------------------------------------------------------------

fn parse_money(raw: &str, field: &str) -> Result<Decimal, ExpenseError> {
    raw.parse::<Decimal>()
        .map_err(|_| ExpenseError::forbidden(format!("{field}_malformed")))
}

fn doc_line(claim_reference: &str, line: &ClaimLine) -> DraftLineSpec {
    DraftLineSpec {
        catalog_item_id: line.purchase.catalog_item_id,
        description: format!("{}: {}", line.category, line.description),
        quantity: "1.00000000".to_string(),
        unit_price: crate::render::format_money(&line.amount),
        uom_code: None,
        discount_percent: None,
        tax_code: line.tax_code.clone(),
        // The amount on a receipt includes its tax.
        tax_mode: line.tax_code.as_ref().map(|_| TaxMode::Inclusive),
        account_id: line.account_id,
        dimension_set_id: None,
        source_line_ref: Some(line.line_id.to_string()),
        // A claim line is source-attested: its code (or none) is what the
        // claim says, never determined against the employee or the card
        // provider (requirement 2.11.4).
        tax: LineTaxIntent {
            carry: Some(TaxCarry::Attested {
                label: format!("From expense claim {claim_reference}"),
            }),
            itc_override: line.purchase.itc_override.clone(),
            hsn_sac: line.purchase.hsn_sac.clone(),
            supplier_invoice: line.supplier_invoice.clone(),
            ..Default::default()
        },
    }
}

/// The employee-payable draft spec — a BILL to the employee party whose
/// lines are the personal-paid claim lines.
fn employee_draft(claim: &ExpenseClaim, lines: &[ClaimLine]) -> DraftSpec {
    DraftSpec {
        kind: DocumentKind::Bill,
        party_id: claim.employee_party_id,
        book_id: claim.book_id,
        series_id: None,
        currency: claim.currency.clone(),
        payment_terms_id: None,
        due_date: None,
        original_header_id: None,
        independent_credit_reason: None,
        doc_discount_percent: None,
        doc_discount_amount: None,
        memo: format!(
            "Expense claim {} ({})",
            claim.claim_reference, claim.claim_id
        ),
        source_channel: DOC_SOURCE_CHANNEL.to_string(),
        lines: lines
            .iter()
            .map(|l| doc_line(&claim.claim_reference, l))
            .collect(),
        tax: Default::default(),
    }
}

/// The card-program draft spec — a BILL to the card provider party whose
/// lines are the company-paid claim lines.
fn card_draft(claim: &ExpenseClaim, lines: &[ClaimLine], card_party: Uuid) -> DraftSpec {
    let mut spec = employee_draft(claim, lines);
    spec.party_id = card_party;
    spec.memo = format!(
        "Corporate-card claim {} ({})",
        claim.claim_reference, claim.claim_id
    );
    spec
}

/// A bill made of a claim owes exactly what was claimed: that is what the
/// approver sees and what is reimbursed.
fn ensure_claimed(claimed: &Decimal, gross: Decimal) -> Result<(), ExpenseError> {
    ensure_total(*claimed, gross).map_err(|e| ExpenseError::forbidden(e.reason()))
}

/// The gross of a draft's lines.
async fn draft_gross(
    tx: &DatabaseTransaction,
    header: &DocumentHeader,
) -> Result<Decimal, ExpenseError> {
    let lines = doc_rows::list_lines(tx, &header.header_id)
        .await
        .map_err(ExpenseError::from)?;
    Ok(lines.iter().map(|l| l.gross_amount).sum())
}

/// Refuse now what the bill would refuse later, naming the line.
async fn check_purchase(
    tx: &DatabaseTransaction,
    entity_id: Uuid,
    purchase: &PurchaseFacts,
    tax_code: Option<&str>,
    ordinal: i32,
) -> Result<(), ExpenseError> {
    input_credit::check_code(purchase.catalog_item_id, purchase.hsn_sac.as_deref())
        .map_err(|why| ExpenseError::forbidden(format!("{why}:{ordinal}")))?;
    purchase.check(tx, entity_id, tax_code).await.map_err(|e| {
        ExpenseError::new(
            e.code(),
            format!("{}:{ordinal}", e.reason()),
            e.next_action(),
        )
    })
}

/// The supplier's invoice of a line, in the form it is kept: a GSTIN of another
/// business, on a day no later than the claim's.
async fn check_supplier(
    tx: &DatabaseTransaction,
    stated: Option<&SupplierInvoice>,
    report_date: &AccountingDate,
    ordinal: i32,
) -> Result<Option<SupplierInvoice>, ExpenseError> {
    let Some(stated) = stated else {
        return Ok(None);
    };
    let refused = |why: &str| ExpenseError::forbidden(format!("{why}:{ordinal}"));
    let invoice = stated.checked(report_date.naive()).map_err(refused)?;
    let own = registrations(tx)
        .await
        .map_err(|e| ExpenseError::new(e.code(), e.reason(), e.next_action()))?;
    if own.iter().any(|r| r.gstin == invoice.gstin) {
        return Err(refused("supplier_gstin_is_your_own"));
    }
    Ok(Some(invoice))
}

/// A claim's line as its bill would issue it, or why it could not.
async fn as_issued(
    tx: &DatabaseTransaction,
    ctx: &ResolvedExecutionContext,
    party_id: Uuid,
    date: &AccountingDate,
    line: &ClaimLine,
) -> Result<unsaved::UnsavedLine, ExpenseError> {
    let spec = doc_line("", line);
    let made = unsaved::line(tx, ctx, DocumentKind::Bill, party_id, date, &spec)
        .await
        .map_err(|e| ExpenseError::new(e.code(), e.reason(), e.next_action()))?;
    ensure_claimed(&line.amount, made.calc.gross)?;
    Ok(made)
}

/// An error about a line on its own, said of the line it is in its claim.
fn at_line(e: ExpenseError, ordinal: i32) -> ExpenseError {
    match e.reason().strip_suffix(":1") {
        Some(why) => ExpenseError::new(e.code(), format!("{why}:{ordinal}"), e.next_action()),
        None => e,
    }
}

/// What a line would claim and send to cost once its claim posts, worked out by
/// the line builder, the settlement and the credit rule the bill itself uses.
pub async fn preview_line(
    tx: &DatabaseTransaction,
    ctx: &ResolvedExecutionContext,
    spec: &LinePreviewSpec,
) -> Result<serde_json::Value, ExpenseError> {
    if spec.amount <= Decimal::ZERO {
        return Err(ExpenseError::forbidden("line_amount_positive_required"));
    }
    let entity_id = ctx.entity_id();
    let party = parties::get(tx, spec.party_id)
        .await
        .map_err(ExpenseError::from)?
        .filter(|p| p.entity_id == entity_id)
        .ok_or_else(|| ExpenseError::not_found("parties", spec.party_id))?;
    check_purchase(tx, entity_id, &spec.purchase, spec.tax_code.as_deref(), 1).await?;
    let stated = spec.supplier_invoice.as_ref();
    let supplier_invoice = check_supplier(tx, stated, &spec.report_date, 1).await?;
    let line = ClaimLine {
        line_id: Uuid::nil(),
        entity_id,
        claim_id: Uuid::nil(),
        ordinal: 1,
        description: String::new(),
        expense_date: spec.report_date,
        category: String::new(),
        paid_by: PaidBy::Personal,
        amount: spec.amount,
        quantity: None,
        rate_id: None,
        account_id: None,
        tax_code: spec.tax_code.clone(),
        purchase: spec.purchase.clone(),
        supplier_invoice,
        row_version: 1,
    };
    let made = as_issued(tx, ctx, party.party_id, &spec.report_date, &line).await?;
    Ok(describe(
        DocumentKind::Bill,
        &spec.currency,
        &spec.amount,
        made,
    ))
}

/// A bound draft's deterministic header id — claim-derived so a
/// re-submit after REJECT/deny (a fresh submit key) rebinds the same
/// draft instead of orphaning it.
pub fn bound_header_identity(entity_id: &Uuid, claim_id: &Uuid, slot: &str) -> Uuid {
    doc_digest::document_identity(
        entity_id,
        DocumentKind::Bill.as_str(),
        &digest::bound_draft_key(claim_id, slot),
    )
}

/// Get-or-create a bound BILL draft under its claim-derived identity.
/// A stored header id on the claim rebinds only while the draft is
/// still DRAFT — a stored issued header means the post already ran (a
/// binding violation, never a silent re-issue).
async fn bound_draft_get_or_create(
    tx: &DatabaseTransaction,
    ctx: &ResolvedExecutionContext,
    inv: &Invocation,
    stored: Option<Uuid>,
    identity: Uuid,
    spec: &DraftSpec,
) -> Result<DocumentHeader, ExpenseError> {
    let entity_id = ctx.entity_id();
    if let Some(hid) = stored {
        if let Some(h) = doc_rows::get_header(tx, &entity_id, &hid)
            .await
            .map_err(ExpenseError::from)?
        {
            if h.status != DocumentStatus::Draft {
                return Err(ExpenseError::forbidden("bound_draft_replay_after_issue"));
            }
            return Ok(h);
        }
    }
    if let Some(existing) = doc_rows::get_header(tx, &entity_id, &identity)
        .await
        .map_err(ExpenseError::from)?
    {
        if existing.status != DocumentStatus::Draft {
            return Err(ExpenseError::forbidden("bound_draft_replay_after_issue"));
        }
        return Ok(existing);
    }
    if spec.lines.is_empty() {
        return Err(ExpenseError::forbidden("bound_draft_requires_lines"));
    }
    let header_tax = HeaderTax::default();
    doc_rows::insert_header_draft(
        tx,
        &entity_id,
        &identity,
        spec,
        &header_tax.detail(),
        &inv.command_id,
        ctx.principal().kind_str(),
        &ctx.principal().id(),
    )
    .await
    .map_err(ExpenseError::from)?;
    drafts::write_lines(
        tx,
        ctx,
        &TaxDoc {
            header_id: identity,
            kind: spec.kind,
            party_id: Some(spec.party_id),
            original_header_id: None,
            series_id: spec.series_id,
            tax: &header_tax,
        },
        &spec.lines,
    )
    .await
    .map_err(ExpenseError::from)?;
    doc_rows::get_header(tx, &entity_id, &identity)
        .await
        .map_err(ExpenseError::from)?
        .ok_or_else(|| ExpenseError::dependency("bound_draft_after_insert"))
}

// ---------------------------------------------------------------------------
// register — intake the report + lines + receipts
// ---------------------------------------------------------------------------

pub struct RegisterOutcome {
    /// `Some` when a claim row was created or deduped; `None` when the
    /// registration conflicted (the parked WorkItem carries the facts).
    pub claim: Option<ExpenseClaim>,
    pub created: bool,
    /// The serial-0 claim this registration deduped/conflicted onto.
    pub duplicate_of_claim_id: Option<Uuid>,
    /// `true` when the same employee+ref exists with different declared
    /// facts — recorded outcome, not a denial.
    pub ref_conflict: bool,
    /// WorkItem raised by this registration (ref conflict or review).
    pub work_item_id: Option<Uuid>,
    /// Claims this claim's receipts also appear on / fuzzy-match hit.
    pub suspect_of_claim_ids: Vec<Uuid>,
}

/// `expenses.claim.register` — intake an expense report: validated
/// employee/payee + card parties, computed totals (rated lines resolve
/// the entity's ACTIVE policy profile against the line date), dedupe on
/// (employee, reference), and cross-claim receipt duplicate detection —
/// a shared checksum or receipt number flags SUSPECT and raises a review
/// WorkItem (never an auto-merge).
pub async fn register(
    tx: &DatabaseTransaction,
    ctx: &ResolvedExecutionContext,
    inv: &Invocation,
    spec: &RegisterSpec,
) -> Result<RegisterOutcome, ExpenseError> {
    let entity_id = ctx.entity_id();
    let claim_reference = spec.claim_reference.trim().to_string();
    if claim_reference.is_empty() || claim_reference.len() > MAX_REFERENCE_LEN {
        return Err(ExpenseError::forbidden("claim_reference_invalid"));
    }
    let claim_ref_norm = claim_reference.to_uppercase();
    if spec.lines.is_empty() {
        return Err(ExpenseError::forbidden("claim_requires_lines"));
    }
    if spec.lines.len() > MAX_LINES || spec.receipts.len() > MAX_RECEIPTS {
        return Err(ExpenseError::forbidden("claim_too_large"));
    }
    let currency =
        crate::finance::context::CurrencyCode::parse(&spec.currency).map_err(ExpenseError::from)?;
    let currency = currency.to_string();
    if !RECEIVED_CHANNELS.contains(&spec.received_channel.as_str()) {
        return Err(ExpenseError::forbidden("received_channel_invalid"));
    }

    // The employee must be a real party carrying the PAYEE role — the
    // claim's payable settles to it through the reimbursement path.
    let employee = parties::get(tx, spec.employee_party_id)
        .await
        .map_err(ExpenseError::from)?
        .ok_or_else(|| ExpenseError::not_found("parties", spec.employee_party_id))?;
    if employee.entity_id != entity_id {
        return Err(ExpenseError::forbidden("employee_entity_mismatch"));
    }
    if employee.status != PartyStatus::Active {
        return Err(ExpenseError::forbidden("employee_not_active"));
    }
    let roles = parties::live_roles(tx, spec.employee_party_id)
        .await
        .map_err(ExpenseError::from)?;
    if !roles.iter().any(|r| r.role == PartyRoleKind::Payee) {
        return Err(ExpenseError::forbidden("employee_not_payee"));
    }

    let has_card_lines = spec.lines.iter().any(|l| l.paid_by == PaidBy::CompanyCard);
    let card_party_id = match spec.card_party_id {
        Some(pid) => {
            if !has_card_lines {
                return Err(ExpenseError::forbidden("card_party_without_card_lines"));
            }
            // The card program party is a VENDOR — the card payable
            // settles like any supplier statement.
            let roles = parties::live_roles(tx, pid)
                .await
                .map_err(ExpenseError::from)?;
            if !roles.iter().any(|r| r.role == PartyRoleKind::Vendor) {
                return Err(ExpenseError::forbidden("card_party_not_vendor"));
            }
            Some(pid)
        }
        None => {
            if has_card_lines {
                return Err(ExpenseError::forbidden("card_lines_require_card_party"));
            }
            None
        }
    };

    // Payee pin — the beneficiary detail revision observed now is what
    // the post approval binds (bank-detail moves invalidate it).
    let beneficiary_revision = match spec.beneficiary_id {
        Some(bid) => {
            let beneficiary = beneficiaries::get(tx, bid)
                .await
                .map_err(ExpenseError::from)?
                .ok_or_else(|| ExpenseError::not_found("beneficiaries", bid))?;
            if beneficiary.entity_id != entity_id || beneficiary.party_id != spec.employee_party_id
            {
                return Err(ExpenseError::forbidden("beneficiary_party_mismatch"));
            }
            if beneficiary.status.as_str() != "ACTIVE" {
                return Err(ExpenseError::forbidden("beneficiary_not_active"));
            }
            Some(beneficiary.current_revision)
        }
        None => None,
    };

    // Resolve rated lines through the entity's ACTIVE profile — mileage/
    // per-diem amounts are configuration-derived, never caller-fabricated.
    let mut lines: Vec<ClaimLine> = Vec::with_capacity(spec.lines.len());
    let mut personal_total = Decimal::ZERO;
    let mut card_total = Decimal::ZERO;
    let mut mileage_total = Decimal::ZERO;
    for (i, ls) in spec.lines.iter().enumerate() {
        let ordinal = i as i32 + 1;
        if ls.description.trim().is_empty() {
            return Err(ExpenseError::forbidden("line_description_required"));
        }
        if ls.category.trim().is_empty() {
            return Err(ExpenseError::forbidden("line_category_required"));
        }
        let (amount, rate_id) = match ls.rate_kind {
            Some(kind) => {
                let qty_raw = ls
                    .quantity
                    .as_deref()
                    .ok_or_else(|| ExpenseError::forbidden("rated_line_requires_quantity"))?;
                let qty = parse_money(qty_raw, "quantity")?;
                if qty <= Decimal::ZERO {
                    return Err(ExpenseError::forbidden("quantity_positive_required"));
                }
                let rate = profile::resolve_active_rate(
                    tx,
                    &entity_id,
                    kind,
                    Some(ls.category.as_str()),
                    &ls.expense_date,
                )
                .await?
                .ok_or_else(|| {
                    ExpenseError::forbidden(format!(
                        "rate_not_configured:{}:{}:{}",
                        kind.as_str(),
                        ls.category,
                        ls.expense_date.to_db_string()
                    ))
                })?;
                if rate.currency != currency {
                    return Err(ExpenseError::forbidden(format!(
                        "rate_currency_mismatch:{}_vs_{}",
                        rate.currency, currency
                    )));
                }
                let computed = qty * rate.rate;
                if let Some(declared) = &ls.amount {
                    let declared = parse_money(declared, "amount")?;
                    if declared != computed {
                        return Err(ExpenseError::forbidden(format!(
                            "rated_amount_mismatch:declared:{}_computed:{}",
                            declared, computed
                        )));
                    }
                }
                mileage_total += computed;
                (computed, Some(rate.rate_id))
            }
            None => {
                let raw = ls
                    .amount
                    .as_deref()
                    .ok_or_else(|| ExpenseError::forbidden("line_amount_required"))?;
                let amount = parse_money(raw, "amount")?;
                (amount, None)
            }
        };
        if amount <= Decimal::ZERO {
            return Err(ExpenseError::forbidden("line_amount_positive_required"));
        }
        check_purchase(tx, entity_id, &ls.purchase, ls.tax_code.as_deref(), ordinal).await?;
        let stated = ls.supplier_invoice.as_ref();
        let supplier_invoice = check_supplier(tx, stated, &spec.report_date, ordinal).await?;
        match ls.paid_by {
            PaidBy::Personal => personal_total += amount,
            PaidBy::CompanyCard => card_total += amount,
        }
        lines.push(ClaimLine {
            line_id: digest::line_identity(&Uuid::nil(), ordinal), // rebound below
            entity_id,
            claim_id: Uuid::nil(), // rebound below
            ordinal,
            description: ls.description.trim().to_string(),
            expense_date: ls.expense_date,
            category: ls.category.trim().to_string(),
            paid_by: ls.paid_by,
            amount,
            quantity: ls
                .quantity
                .as_deref()
                .map(|q| parse_money(q, "quantity"))
                .transpose()?,
            rate_id,
            account_id: ls.account_id,
            tax_code: ls.tax_code.clone(),
            purchase: ls.purchase.clone(),
            supplier_invoice,
            row_version: 1,
        });
    }
    // A registered line cannot be edited, so an answer its bill could not use is
    // refused now.
    for line in lines.iter().filter(|l| l.purchase.itc_override.is_some()) {
        as_issued(tx, ctx, spec.employee_party_id, &spec.report_date, line)
            .await
            .map_err(|e| at_line(e, line.ordinal))?;
    }
    // An answer on credit is a person's, with a reason, from the start.
    let stated: Vec<DraftLineSpec> = lines
        .iter()
        .map(|l| doc_line(&claim_reference, l))
        .collect();
    input_credit::check_overrides(
        &inv.command_id,
        DocumentKind::Bill,
        &stated,
        ctx.principal().kind_str(),
    )
    .map_err(|e| ExpenseError::new(e.code(), e.reason(), e.next_action()))?;

    // Dedupe on (employee, ref_norm): identical facts → dedupe onto the
    // anchor; different facts → a required conflict WorkItem, no row. A
    // terminal anchor (cancelled/confirmed-duplicate) never absorbs new
    // registrations — the fresh claim takes the next ref_serial.
    let anchor = rows::ref_anchor(tx, &entity_id, &spec.employee_party_id, &claim_ref_norm).await?;
    if let Some(anchor) = anchor.as_ref().filter(|a| {
        !matches!(
            a.lifecycle,
            ClaimLifecycle::Cancelled | ClaimLifecycle::Duplicate
        )
    }) {
        let identical = anchor.currency == currency
            && anchor.report_date == spec.report_date
            && anchor.personal_total == personal_total
            && anchor.card_total == card_total
            && anchor.line_count == spec.lines.len() as i32;
        if identical {
            return Ok(RegisterOutcome {
                claim: Some(anchor.clone()),
                created: false,
                duplicate_of_claim_id: Some(anchor.claim_id),
                ref_conflict: false,
                work_item_id: None,
                suspect_of_claim_ids: vec![],
            });
        }
        let item = workitem::create(
            tx,
            ctx,
            &NewWorkItem {
                item_type: "expenses.claim_ref_conflict".to_string(),
                book_id: Some(spec.book_id),
                source_kind: Some(WORKITEM_SOURCE_KIND.to_string()),
                source_id: Some(anchor.claim_id.to_string()),
                source_version: Some(anchor.row_version),
                title_key: "workitem.expenses.claim_ref_conflict".to_string(),
                safe_parameters: serde_json::json!({
                    "claim_reference": claim_reference,
                    "employee_party_id": spec.employee_party_id.to_string(),
                    "existing_claim_id": anchor.claim_id.to_string(),
                    "declared_total": crate::render::format_money(&(personal_total + card_total)),
                    "currency": currency,
                }),
                reason_code: Some("duplicate_reference".to_string()),
                priority: 50,
                due_at: None,
                queue: "expenses".to_string(),
                available_actions: serde_json::json!(["confirm_duplicate", "reassign_reference"]),
                blocked_reasons: serde_json::json!([]),
                evidence_refs: serde_json::json!([]),
                required: true,
                dedupe_key: digest::ref_conflict_key(
                    &entity_id,
                    &spec.employee_party_id,
                    &claim_ref_norm,
                ),
            },
        )
        .await
        .map_err(ExpenseError::from)?;
        return Ok(RegisterOutcome {
            claim: None,
            created: false,
            duplicate_of_claim_id: Some(anchor.claim_id),
            ref_conflict: true,
            work_item_id: Some(item.0.work_item_id),
            suspect_of_claim_ids: vec![],
        });
    }

    let ref_serial = if anchor.is_some() {
        rows::next_ref_serial(tx, &entity_id, &spec.employee_party_id, &claim_ref_norm).await?
    } else {
        0
    };
    let claim_id = digest::claim_identity(
        &entity_id,
        &spec.employee_party_id,
        &claim_ref_norm,
        ref_serial,
    );

    let mut claim = ExpenseClaim {
        claim_id,
        entity_id,
        employee_party_id: spec.employee_party_id,
        book_id: spec.book_id,
        claim_reference: claim_reference.clone(),
        claim_ref_norm: claim_ref_norm.clone(),
        ref_serial,
        report_date: spec.report_date,
        received_channel: spec.received_channel.clone(),
        currency: currency.clone(),
        card_party_id,
        beneficiary_id: spec.beneficiary_id,
        beneficiary_revision,
        memo: spec.memo.clone(),
        line_count: spec.lines.len() as i32,
        personal_total,
        card_total,
        mileage_total,
        policy_set_name: None,
        policy_decision_id: None,
        policy_outcome: None,
        policy_revision: None,
        lifecycle: ClaimLifecycle::Draft,
        duplicate_state: DuplicateState::None,
        duplicate_work_item_id: None,
        duplicate_of_claim_id: None,
        approval_id: None,
        planned_accounting_date: None,
        request_nonce: 1,
        employee_header_id: None,
        card_header_id: None,
        employee_document_number: None,
        card_document_number: None,
        employee_journal_id: None,
        card_journal_id: None,
        employee_open_item_id: None,
        card_open_item_id: None,
        reimbursed_total: Decimal::ZERO,
        reimbursement_state: ReimbursementState::None,
        reimbursed_at: None,
        event_seq: 0,
        created_command_id: inv.command_id,
        created_at: None,
        row_version: 1,
    };

    // Rebind line identities onto the claim id, then persist the set.
    for l in lines.iter_mut() {
        l.claim_id = claim.claim_id;
        l.line_id = digest::line_identity(&claim.claim_id, l.ordinal);
    }
    claim = match rows::insert_claim(tx, &claim).await? {
        Some(c) => c,
        // A racing identical registration already committed this exact
        // claim — converge on it as a dedupe (same deterministic id).
        None => {
            let existing = rows::get_claim(tx, &entity_id, &claim_id)
                .await?
                .ok_or_else(|| ExpenseError::dependency("claim_after_insert"))?;
            return Ok(RegisterOutcome {
                claim: Some(existing.clone()),
                created: false,
                duplicate_of_claim_id: Some(existing.claim_id),
                ref_conflict: false,
                work_item_id: None,
                suspect_of_claim_ids: vec![],
            });
        }
    };
    for line in &lines {
        rows::insert_line(tx, line).await?;
    }

    // Receipts — media link + detection axes; line_ordinal resolves onto
    // the persisted line ids.
    for rs in &spec.receipts {
        if rs.checksum_sha256.is_none()
            && rs.receipt_number.is_none()
            && rs.media_object_id.is_none()
            && rs.evidence_id.is_none()
        {
            return Err(ExpenseError::forbidden("receipt_requires_identity"));
        }
        let line_id = match rs.line_ordinal {
            Some(ord) => Some(
                lines
                    .iter()
                    .find(|l| l.ordinal == ord)
                    .ok_or_else(|| ExpenseError::forbidden("receipt_line_ordinal_invalid"))?
                    .line_id,
            ),
            None => None,
        };
        let checksum = rs
            .checksum_sha256
            .as_deref()
            .map(|c| c.trim().to_lowercase());
        if let Some(c) = &checksum {
            if c.len() != 64 || !c.chars().all(|ch| ch.is_ascii_hexdigit()) {
                return Err(ExpenseError::forbidden("checksum_malformed"));
            }
        }
        let receipt_number = rs.receipt_number.as_deref().map(|n| n.trim().to_string());
        if let Some(n) = &receipt_number {
            if n.is_empty() || n.len() > MAX_REFERENCE_LEN {
                return Err(ExpenseError::forbidden("receipt_number_invalid"));
            }
        }
        rows::insert_receipt(
            tx,
            &ClaimReceipt {
                receipt_id: digest::receipt_identity(
                    &claim.claim_id,
                    receipt_number.as_deref().unwrap_or(""),
                    checksum.as_deref().unwrap_or(""),
                ),
                entity_id,
                claim_id: claim.claim_id,
                line_id,
                evidence_id: rs.evidence_id,
                media_object_id: rs.media_object_id,
                checksum_sha256: checksum,
                receipt_number,
                issued_date: rs.issued_date,
                amount: rs
                    .amount
                    .as_deref()
                    .map(|a| parse_money(a, "receipt_amount"))
                    .transpose()?,
                created_at: None,
            },
        )
        .await?;
    }

    // The intake duplicate axes — fuzzy same-employee same-day same-total
    // claims, plus the normative receipt-collision probe (same checksum or
    // same vendor receipt number on another live claim). Either flags the
    // claim SUSPECT behind a review WorkItem; never a merge.
    let mut suspects: BTreeSet<Uuid> = BTreeSet::new();
    for other in rows::fuzzy_candidates(
        tx,
        &entity_id,
        &spec.employee_party_id,
        &spec.report_date.to_db_string(),
        &(personal_total + card_total),
        &claim.claim_id,
    )
    .await?
    {
        suspects.insert(other.claim_id);
    }
    for (other_claim_id, _, _) in rows::receipt_duplicates(tx, &entity_id, &claim.claim_id).await? {
        suspects.insert(other_claim_id);
    }
    let mut work_item_id = None;
    if !suspects.is_empty() {
        let other_ids: Vec<String> = suspects.iter().map(|u| u.to_string()).collect();
        let item = workitem::create(
            tx,
            ctx,
            &NewWorkItem {
                item_type: "expenses.receipt_duplicate".to_string(),
                book_id: Some(spec.book_id),
                source_kind: Some(WORKITEM_SOURCE_KIND.to_string()),
                source_id: Some(claim.claim_id.to_string()),
                source_version: Some(claim.row_version),
                title_key: "workitem.expenses.receipt_duplicate".to_string(),
                safe_parameters: serde_json::json!({
                    "claim_id": claim.claim_id.to_string(),
                    "claim_reference": claim_reference,
                    "other_claim_ids": other_ids,
                }),
                reason_code: Some("duplicate_receipt".to_string()),
                priority: 60,
                due_at: None,
                queue: "expenses".to_string(),
                available_actions: serde_json::json!(["confirm_duplicate", "mark_legitimate"]),
                blocked_reasons: serde_json::json!(["duplicate_review_pending"]),
                evidence_refs: serde_json::json!([]),
                required: true,
                dedupe_key: digest::receipt_review_key(&claim.claim_id),
            },
        )
        .await
        .map_err(ExpenseError::from)?;
        work_item_id = Some(item.0.work_item_id);

        let seq = claim.event_seq + 1;
        rows::insert_claim_event(
            tx,
            &entity_id,
            &claim.claim_id,
            seq,
            ClaimEventKind::DuplicateFlagged,
            &serde_json::json!({
                "suspect_of_claim_ids": other_ids,
                "work_item_id": item.0.work_item_id.to_string(),
            }),
            &inv.command_id,
            &digest::claim_event_identity(&inv.command_id, "duplicate-flagged"),
        )
        .await?;
        claim = rows::update_claim(
            tx,
            &claim,
            claim.lifecycle,
            DuplicateState::Suspect,
            work_item_id,
            claim.duplicate_of_claim_id,
            claim.approval_id,
            claim.planned_accounting_date,
            claim.request_nonce,
            claim.policy_set_name.clone(),
            claim.policy_decision_id,
            claim.policy_outcome.clone(),
            claim.policy_revision.clone(),
            claim.employee_header_id,
            claim.card_header_id,
            None,
            None,
            None,
            None,
            None,
            None,
            claim.reimbursed_total,
            claim.reimbursement_state,
            claim.reimbursed_at,
            seq,
        )
        .await?;
    }

    let seq = claim.event_seq + 1;
    rows::insert_claim_event(
        tx,
        &entity_id,
        &claim.claim_id,
        seq,
        ClaimEventKind::Registered,
        &serde_json::json!({
            "claim_reference": claim_reference,
            "line_count": claim.line_count,
            "personal_total": crate::render::format_money(&claim.personal_total),
            "card_total": crate::render::format_money(&claim.card_total),
            "mileage_total": crate::render::format_money(&claim.mileage_total),
        }),
        &inv.command_id,
        &digest::claim_event_identity(&inv.command_id, "registered"),
    )
    .await?;
    claim = rows::update_claim(
        tx,
        &claim,
        claim.lifecycle,
        claim.duplicate_state,
        claim.duplicate_work_item_id,
        claim.duplicate_of_claim_id,
        claim.approval_id,
        claim.planned_accounting_date,
        claim.request_nonce,
        claim.policy_set_name.clone(),
        claim.policy_decision_id,
        claim.policy_outcome.clone(),
        claim.policy_revision.clone(),
        claim.employee_header_id,
        claim.card_header_id,
        None,
        None,
        None,
        None,
        None,
        None,
        claim.reimbursed_total,
        claim.reimbursement_state,
        claim.reimbursed_at,
        seq,
    )
    .await?;

    Ok(RegisterOutcome {
        claim: Some(claim),
        created: true,
        duplicate_of_claim_id: None,
        ref_conflict: false,
        work_item_id,
        suspect_of_claim_ids: suspects.into_iter().collect(),
    })
}

// ---------------------------------------------------------------------------
// submit — policy evaluation + draft construction + bound approval
// ---------------------------------------------------------------------------

pub enum SubmitOutcome {
    /// The claim is bound and SUBMITTED.
    Submitted {
        claim: Box<ExpenseClaim>,
        approval_id: Uuid,
        deduplicated: bool,
        work_item_id: Option<Uuid>,
        policy_decision_id: Uuid,
        policy_outcome: String,
    },
    /// The policy set denied the post intent — the decision row and the
    /// claim's policy stamps commit (evidence), the claim stays DRAFT and
    /// the caller records a DENIED outcome.
    PolicyDenied {
        claim: Box<ExpenseClaim>,
        policy_decision_id: Uuid,
        policy_revision: Option<String>,
    },
}

/// `expenses.claim.submit` — evaluate the named P10 policy set over the
/// claim facts, build the would-be BILL drafts (employee payable +
/// corporate-card bill to the card program party when card-paid lines
/// exist), and bind the exact post intent into a P10 approval with the
/// approver's WorkItem. DENY keeps the claim DRAFT behind the recorded
/// decision; ALLOW/REQUIRE_APPROVAL move it SUBMITTED.
pub async fn submit(
    tx: &DatabaseTransaction,
    ctx: &ResolvedExecutionContext,
    inv: &Invocation,
    spec: &SubmitSpec,
) -> Result<SubmitOutcome, ExpenseError> {
    let entity_id = ctx.entity_id();
    let claim = rows::get_claim_for_update(tx, &entity_id, &spec.claim_id)
        .await?
        .ok_or_else(|| ExpenseError::not_found("expense_claims", spec.claim_id))?;
    let re_request = matches!(
        claim.lifecycle,
        ClaimLifecycle::Submitted | ClaimLifecycle::Rejected
    );
    if claim.lifecycle != ClaimLifecycle::Draft && !re_request {
        return Err(ExpenseError::forbidden(format!(
            "submit_requires_draft:{}",
            claim.lifecycle.as_str()
        )));
    }
    // A claim parked on a confirmed-duplicate review can't be submitted.
    if claim.duplicate_state == DuplicateState::Confirmed {
        return Err(ExpenseError::forbidden("claim_is_confirmed_duplicate"));
    }

    let lines = rows::list_lines(tx, &claim.claim_id).await?;
    if lines.is_empty() {
        return Err(ExpenseError::dependency("claim_lines_missing"));
    }
    let receipts = rows::list_receipts(tx, &claim.claim_id).await?;
    let personal_lines: Vec<&ClaimLine> = lines
        .iter()
        .filter(|l| l.paid_by == PaidBy::Personal)
        .collect();
    let card_lines: Vec<&ClaimLine> = lines
        .iter()
        .filter(|l| l.paid_by == PaidBy::CompanyCard)
        .collect();
    if card_lines.is_empty() != (claim.card_total == Decimal::ZERO) {
        return Err(ExpenseError::dependency("claim_card_total_mismatch"));
    }

    // 1. The bound drafts — claim-derived identities so a re-submit
    //    after REJECT/deny reuses them; the primary draft's row_version
    //    is the bound source_version (stable submit→post).
    let personal_owned: Vec<ClaimLine> = personal_lines.iter().map(|l| (*l).clone()).collect();
    let card_owned: Vec<ClaimLine> = card_lines.iter().map(|l| (*l).clone()).collect();
    let employee_header = if !personal_owned.is_empty() {
        Some(
            bound_draft_get_or_create(
                tx,
                ctx,
                inv,
                claim.employee_header_id,
                bound_header_identity(&entity_id, &claim.claim_id, "employee"),
                &employee_draft(&claim, &personal_owned),
            )
            .await?,
        )
    } else {
        None
    };
    let card_header = if !card_owned.is_empty() {
        Some(
            bound_draft_get_or_create(
                tx,
                ctx,
                inv,
                claim.card_header_id,
                bound_header_identity(&entity_id, &claim.claim_id, "card"),
                &card_draft(
                    &claim,
                    &card_owned,
                    claim
                        .card_party_id
                        .ok_or_else(|| ExpenseError::dependency("card_party_missing"))?,
                ),
            )
            .await?,
        )
    } else {
        None
    };
    for (header, claimed) in [
        (&employee_header, &claim.personal_total),
        (&card_header, &claim.card_total),
    ] {
        if let Some(header) = header {
            ensure_claimed(claimed, draft_gross(tx, header).await?)?;
        }
    }
    let employee_header_id = employee_header.as_ref().map(|h| h.header_id);
    let card_header_id = card_header.as_ref().map(|h| h.header_id);
    let bound_header_version = employee_header
        .as_ref()
        .or(card_header.as_ref())
        .ok_or_else(|| ExpenseError::dependency("bound_draft_missing"))?
        .row_version;

    // The bound intent — the would-be post envelope's digest.
    let bound_digest = bound_post_digest(
        ctx,
        &claim.claim_id,
        &claim.book_id,
        &spec.accounting_date,
        bound_header_version,
    );

    // 2. Policy evaluation — the recorded P10 decision over the declared
    //    claim facts (command_type = the bound post intent).
    let facts = serde_json::json!({
        "amount": crate::render::format_money(&(claim.personal_total + claim.card_total)),
        "currency": claim.currency,
        "personal_total": crate::render::format_money(&claim.personal_total),
        "card_total": crate::render::format_money(&claim.card_total),
        "mileage_total": crate::render::format_money(&claim.mileage_total),
        "line_count": claim.line_count,
        "receipt_count": receipts.len(),
        "duplicate_state": claim.duplicate_state.as_str(),
        "beneficiary_id": claim.beneficiary_id.map(|b| b.to_string()),
        "employee_party_id": claim.employee_party_id.to_string(),
        "card_party_id": claim.card_party_id.map(|p| p.to_string()),
        "claim_reference": claim.claim_reference,
    });
    let (decision, verdict) = p10_policy::evaluate_and_record_defaulting(
        tx,
        ctx,
        &spec.policy_set_name,
        &PolicyInput {
            command_type: OP_POST.to_string(),
            contract_version: 1,
            book_id: Some(claim.book_id),
            target: Some(serde_json::json!({
                "resource_kind": WORKITEM_SOURCE_KIND,
                "resource_id": claim.claim_id.to_string(),
                "expected_version": bound_header_version,
            })),
            payload_digest: bound_digest.clone(),
            facts,
        },
        Some(inv.command_id),
    )
    .await
    .map_err(ExpenseError::from)?;

    if verdict.outcome == crate::finance::workflow::types::PolicyEffect::Deny {
        // Recorded denial: the decision row + the claim's policy stamps
        // commit as evidence; the claim stays DRAFT and never reaches a
        // bound approval.
        let seq = claim.event_seq + 1;
        rows::insert_claim_event(
            tx,
            &entity_id,
            &claim.claim_id,
            seq,
            ClaimEventKind::PolicyDenied,
            &serde_json::json!({
                "policy_decision_id": decision.decision_id.to_string(),
                "policy_revision": decision.policy_revision.clone(),
                "matched_rules": verdict.matched_rules.clone(),
            }),
            &inv.command_id,
            &digest::claim_event_identity(&inv.command_id, "policy-denied"),
        )
        .await?;
        let claim = rows::update_claim(
            tx,
            &claim,
            claim.lifecycle,
            claim.duplicate_state,
            claim.duplicate_work_item_id,
            claim.duplicate_of_claim_id,
            claim.approval_id,
            claim.planned_accounting_date,
            claim.request_nonce,
            Some(spec.policy_set_name.clone()),
            Some(decision.decision_id),
            Some(verdict.outcome.as_str().to_string()),
            Some(decision.policy_revision.clone()),
            employee_header_id,
            card_header_id,
            None,
            None,
            None,
            None,
            None,
            None,
            claim.reimbursed_total,
            claim.reimbursement_state,
            claim.reimbursed_at,
            seq,
        )
        .await?;
        return Ok(SubmitOutcome::PolicyDenied {
            claim: Box::new(claim),
            policy_decision_id: decision.decision_id,
            policy_revision: Some(decision.policy_revision),
        });
    }

    // 3. The bound approval — approver spec comes from the verdict's
    //    merged REQUIRE_APPROVAL requirements when the policy raised any;
    //    otherwise the lane default (capability bill:approve + SoD).
    let approver_spec = verdict.approval_requirements.clone().unwrap_or_else(|| {
        serde_json::json!({
            "kind": "capability",
            "capability": "bill:approve",
            "quorum": 1,
            "sod": "requester_neq_approver",
        })
    });

    // Re-request bumps the nonce only when the previous approval is
    // terminal; a live REQUESTED/APPROVED approval dedupes onto it.
    let prior_terminal = match claim.approval_id {
        Some(prior) => match approval::get(tx, &prior)
            .await
            .map_err(ExpenseError::from)?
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
        claim.request_nonce + 1
    } else {
        claim.request_nonce
    };

    let out = approval::request(
        tx,
        ctx,
        &NewApproval {
            operation: OP_POST.to_string(),
            contract_version: 1,
            bound_digest,
            source_kind: Some(WORKITEM_SOURCE_KIND.to_string()),
            source_id: Some(claim.claim_id.to_string()),
            source_version: Some(bound_header_version),
            amount: Some(crate::render::format_money(
                &(claim.personal_total + claim.card_total),
            )),
            currency: Some(claim.currency.clone()),
            beneficiary_id: claim.beneficiary_id,
            beneficiary_revision: claim.beneficiary_revision,
            policy_versions: serde_json::json!({
                "expense_policy_set": spec.policy_set_name,
                "expense_policy_revision": decision.policy_revision.clone(),
                "policy_decision_id": decision.decision_id.to_string(),
            }),
            approver_spec,
            ttl_secs: Some(APPROVAL_TTL_SECS),
            impact_preview: serde_json::json!({
                "claim_id": claim.claim_id.to_string(),
                "claim_reference": claim.claim_reference,
                "employee_party_id": claim.employee_party_id.to_string(),
                "card_party_id": claim.card_party_id.map(|p| p.to_string()),
                "personal_total": crate::render::format_money(&claim.personal_total),
                "card_total": crate::render::format_money(&claim.card_total),
                "mileage_total": crate::render::format_money(&claim.mileage_total),
                "currency": claim.currency,
                "line_count": claim.line_count,
                "policy_outcome": verdict.outcome.as_str(),
                "planned_accounting_date": spec.accounting_date.to_db_string(),
            }),
            proposal_ref: None,
            request_nonce,
            create_work_item: true,
            book_id: Some(claim.book_id),
        },
    )
    .await
    .map_err(ExpenseError::from)?;

    let seq = claim.event_seq + 1;
    rows::insert_claim_event(
        tx,
        &entity_id,
        &claim.claim_id,
        seq,
        ClaimEventKind::Submitted,
        &serde_json::json!({
            "approval_id": out.approval.approval_id.to_string(),
            "planned_accounting_date": spec.accounting_date.to_db_string(),
            "deduplicated": out.deduplicated,
            "request_nonce": request_nonce,
            "policy_decision_id": decision.decision_id.to_string(),
            "policy_outcome": verdict.outcome.as_str(),
            "employee_header_id": employee_header_id.map(|h| h.to_string()),
            "card_header_id": card_header_id.map(|h| h.to_string()),
        }),
        &inv.command_id,
        &digest::claim_event_identity(&inv.command_id, "submitted"),
    )
    .await?;

    let updated = rows::update_claim(
        tx,
        &claim,
        ClaimLifecycle::Submitted,
        claim.duplicate_state,
        claim.duplicate_work_item_id,
        claim.duplicate_of_claim_id,
        Some(out.approval.approval_id),
        Some(spec.accounting_date),
        request_nonce,
        Some(spec.policy_set_name.clone()),
        Some(decision.decision_id),
        Some(verdict.outcome.as_str().to_string()),
        Some(decision.policy_revision),
        employee_header_id,
        card_header_id,
        None,
        None,
        None,
        None,
        None,
        None,
        claim.reimbursed_total,
        claim.reimbursement_state,
        claim.reimbursed_at,
        seq,
    )
    .await?;

    Ok(SubmitOutcome::Submitted {
        claim: Box::new(updated),
        approval_id: out.approval.approval_id,
        deduplicated: out.deduplicated,
        work_item_id: out.work_item_id,
        policy_decision_id: decision.decision_id,
        policy_outcome: verdict.outcome.as_str().to_string(),
    })
}

// ---------------------------------------------------------------------------
// decide — the approver's typed decision
// ---------------------------------------------------------------------------

pub enum DecideOutcome {
    /// The decision applied; the approval reached a terminal state.
    Applied {
        claim: Box<ExpenseClaim>,
        approval_state: ApprovalState,
    },
    /// The approval had already expired — the expiry mark committed;
    /// the caller records a DENIED outcome so the mark persists.
    Expired,
}

/// `expenses.claim.decide` — approve/reject with separation of duties
/// (the approver spec carries `requester_neq_approver`; a quorum/SoD
/// breach lands as `not_an_approver`/`self_approval`). REJECT moves the
/// claim REJECTED — terminal for that intent (a corrected re-claim is a
/// fresh registration, never a resurrection of the rejected one on
/// replay).
pub async fn decide(
    tx: &DatabaseTransaction,
    ctx: &ResolvedExecutionContext,
    inv: &Invocation,
    spec: &DecideSpec,
) -> Result<DecideOutcome, ExpenseError> {
    let entity_id = ctx.entity_id();
    let claim = rows::get_claim_for_update(tx, &entity_id, &spec.claim_id)
        .await?
        .ok_or_else(|| ExpenseError::not_found("expense_claims", spec.claim_id))?;
    if claim.lifecycle != ClaimLifecycle::Submitted {
        return Err(ExpenseError::forbidden(format!(
            "decide_requires_submitted:{}",
            claim.lifecycle.as_str()
        )));
    }
    let approval_id = claim
        .approval_id
        .ok_or_else(|| ExpenseError::dependency("claim_approval_missing"))?;
    let decision = ApprovalStepDecision::parse(&spec.decision)
        .ok_or_else(|| ExpenseError::forbidden("decision_invalid"))?;

    let out = approval::decide(tx, ctx, inv, &approval_id, decision, spec.reason.as_deref())
        .await
        .map_err(ExpenseError::from)?;

    match out {
        approval::DecideOutcome::Applied(approval_row) => {
            let (lifecycle, kind) = match approval_row.state {
                ApprovalState::Approved => (ClaimLifecycle::Approved, ClaimEventKind::Approved),
                ApprovalState::Rejected => (ClaimLifecycle::Rejected, ClaimEventKind::Rejected),
                // Quorum not yet met — record the step, stay SUBMITTED.
                ApprovalState::Requested => (ClaimLifecycle::Submitted, ClaimEventKind::Submitted),
                other => {
                    return Err(ExpenseError::dependency(format!(
                        "decide_state_unexpected:{}",
                        other.as_str()
                    )))
                }
            };
            let seq = claim.event_seq + 1;
            rows::insert_claim_event(
                tx,
                &entity_id,
                &claim.claim_id,
                seq,
                kind,
                &serde_json::json!({
                    "approval_id": approval_id.to_string(),
                    "decision": spec.decision,
                    "reason": spec.reason,
                    "approval_state": approval_row.state.as_str(),
                }),
                &inv.command_id,
                &digest::claim_event_identity(&inv.command_id, "decided"),
            )
            .await?;
            let updated = rows::update_claim(
                tx,
                &claim,
                lifecycle,
                claim.duplicate_state,
                claim.duplicate_work_item_id,
                claim.duplicate_of_claim_id,
                claim.approval_id,
                claim.planned_accounting_date,
                claim.request_nonce,
                claim.policy_set_name.clone(),
                claim.policy_decision_id,
                claim.policy_outcome.clone(),
                claim.policy_revision.clone(),
                claim.employee_header_id,
                claim.card_header_id,
                None,
                None,
                None,
                None,
                None,
                None,
                claim.reimbursed_total,
                claim.reimbursement_state,
                claim.reimbursed_at,
                seq,
            )
            .await?;
            Ok(DecideOutcome::Applied {
                claim: Box::new(updated),
                approval_state: approval_row.state,
            })
        }
        approval::DecideOutcome::Expired(_) => Ok(DecideOutcome::Expired),
    }
}

// ---------------------------------------------------------------------------
// post — issue the bound drafts; the open items materialize via the hook
// ---------------------------------------------------------------------------

pub struct PostOutcome {
    pub claim: ExpenseClaim,
    pub employee_open_item_id: Option<Uuid>,
    pub card_open_item_id: Option<Uuid>,
    pub employee_document_number: Option<String>,
    pub card_document_number: Option<String>,
    pub employee_journal_id: Option<Uuid>,
    pub card_journal_id: Option<Uuid>,
    pub clearing_id: Option<Uuid>,
}

/// `expenses.claim.post` — verify the bound approval (digest + draft
/// version + beneficiary pin), issue the drafts through C02 (which
/// re-verifies and consumes the approval, posts the journals, and
/// materializes the `ap_open_items` payable(s) via the issue hook),
/// stamp the claim POSTED and open the corporate-card clearing — all in
/// one transaction. One approved claim ⇒ exactly one employee payable.
pub async fn post(
    tx: &DatabaseTransaction,
    ctx: &ResolvedExecutionContext,
    inv: &Invocation,
    spec: &PostSpec,
) -> Result<PostOutcome, ExpenseError> {
    let entity_id = ctx.entity_id();
    let claim = rows::get_claim_for_update(tx, &entity_id, &spec.claim_id)
        .await?
        .ok_or_else(|| ExpenseError::not_found("expense_claims", spec.claim_id))?;
    if claim.lifecycle != ClaimLifecycle::Approved {
        return Err(ExpenseError::approval_required(format!(
            "post_requires_approved:{}",
            claim.lifecycle.as_str()
        )));
    }
    if spec.book_id != claim.book_id {
        return Err(ExpenseError::forbidden("book_mismatch"));
    }
    let planned = claim
        .planned_accounting_date
        .ok_or_else(|| ExpenseError::dependency("planned_date_missing"))?;
    if planned != spec.accounting_date {
        return Err(ExpenseError::forbidden("accounting_date_mismatch"));
    }
    // A suspect claim waits for the reviewer — the duplicate axis gates
    // the post, never silently accepts.
    if claim.duplicate_state == DuplicateState::Suspect {
        return Err(ExpenseError::forbidden("duplicate_review_pending"));
    }
    if claim.duplicate_state == DuplicateState::Confirmed {
        return Err(ExpenseError::forbidden("claim_is_confirmed_duplicate"));
    }
    let approval_id = claim
        .approval_id
        .ok_or_else(|| ExpenseError::dependency("claim_approval_missing"))?;

    // 1. The lane's own binding check — the post digest plus the facts
    //    only the lane knows to observe: the beneficiary pin (a
    //    bank-detail move after approval → `beneficiary_moved`) and the
    //    bound draft's version.
    // The digest the approval bound re-pins the bound draft's version
    // (stable since submit — a draft edit stalls the post).
    let bound_digest = bound_post_digest(
        ctx,
        &claim.claim_id,
        &claim.book_id,
        &spec.accounting_date,
        spec.expected_version,
    );
    let bound_header_id = claim
        .employee_header_id
        .or(claim.card_header_id)
        .ok_or_else(|| ExpenseError::dependency("bound_header_missing"))?;
    let bound_header = doc_rows::get_header_for_update(tx, &entity_id, &bound_header_id)
        .await
        .map_err(ExpenseError::from)?
        .ok_or_else(|| ExpenseError::dependency("bound_header_missing"))?;
    if bound_header.row_version != spec.expected_version {
        return Err(ExpenseError::version_conflict(
            "commercial_headers_v2",
            bound_header.header_id,
        ));
    }
    let beneficiary_revision = match claim.beneficiary_id {
        Some(bid) => beneficiaries::current_revision(tx, bid)
            .await
            .map_err(ExpenseError::from)?,
        None => None,
    };
    approval::verify_binding(
        tx,
        ctx,
        inv,
        &approval_id,
        &bound_digest,
        &ObservedFacts {
            source_version: Some(bound_header.row_version),
            beneficiary_revision,
        },
    )
    .await
    .map_err(ExpenseError::from)?;

    // 2. Issue the employee bill — the approval is verified+consumed
    //    inside `issue_document`; the issue hook materializes the
    //    payable open item in the same commit. The FIRST issue consumes
    //    the bound approval (a card-only claim's card issue takes it).
    let mut approval_pending = Some(approval_id);
    let mut employee_open_item_id = None;
    let mut employee_document_number = None;
    let mut employee_journal_id = None;
    if let Some(header_id) = claim.employee_header_id {
        let header = doc_rows::get_header_for_update(tx, &entity_id, &header_id)
            .await
            .map_err(ExpenseError::from)?
            .ok_or_else(|| ExpenseError::dependency("employee_header_missing"))?;
        let out = issue::issue_document(
            tx,
            ctx,
            inv,
            &IssueSpec {
                header_id,
                expected_version: header.row_version,
                series_id: None,
                book_id: Some(claim.book_id),
                accounting_date: spec.accounting_date,
                issue_date: Some(claim.report_date),
                approval_id: approval_pending.take(),
                rate_version_id: None,
            },
        )
        .await
        .map_err(ExpenseError::from)?;
        ensure_claimed(&claim.personal_total, out.gross_total)?;
        employee_open_item_id = Some(crate::finance::payables::digest::open_item_identity(
            &entity_id, &header_id,
        ));
        employee_document_number = Some(out.document_number);
        employee_journal_id = out.journal_id;
    }

    // 3. Issue the card bill to the card program party — company-paid
    //    lines never reimburse the employee. The card issue runs under
    //    a derived command slot: a second `on_document_issued` in the
    //    same command would collide on the MATERIALIZED event identity
    //    `digest(command_id, "materialize")` — the slot keeps both
    //    payables' event ledgers distinct inside the single commit.
    //    When this is the claim's only document the approval is still
    //    pending and consumed here; otherwise None (already consumed).
    let mut card_open_item_id = None;
    let mut card_document_number = None;
    let mut card_journal_id = None;
    if let Some(header_id) = claim.card_header_id {
        let header = doc_rows::get_header_for_update(tx, &entity_id, &header_id)
            .await
            .map_err(ExpenseError::from)?
            .ok_or_else(|| ExpenseError::dependency("card_header_missing"))?;
        let mut card_inv = inv.clone();
        card_inv.command_id = digest::command_slot(&inv.command_id, "card-issue");
        let out = issue::issue_document(
            tx,
            ctx,
            &card_inv,
            &IssueSpec {
                header_id,
                expected_version: header.row_version,
                series_id: None,
                book_id: Some(claim.book_id),
                accounting_date: spec.accounting_date,
                issue_date: Some(claim.report_date),
                approval_id: approval_pending.take(),
                rate_version_id: None,
            },
        )
        .await
        .map_err(ExpenseError::from)?;
        ensure_claimed(&claim.card_total, out.gross_total)?;
        card_open_item_id = Some(crate::finance::payables::digest::open_item_identity(
            &entity_id, &header_id,
        ));
        card_document_number = Some(out.document_number);
        card_journal_id = out.journal_id;
    }

    // 4. The card clearing record — the company-paid total is now an
    //    open payable to the card program party, OUTSTANDING until the
    //    statement payment settles it.
    let clearing_id = if let (Some(item_id), Some(journal), Some(header), Some(party)) = (
        card_open_item_id,
        card_journal_id,
        claim.card_header_id,
        claim.card_party_id,
    ) {
        let clearing = rows::insert_clearing(
            tx,
            &CardClearing {
                clearing_id: digest::clearing_identity(&claim.claim_id),
                entity_id,
                claim_id: claim.claim_id,
                card_party_id: party,
                card_header_id: header,
                card_open_item_id: item_id,
                card_journal_id: journal,
                amount: claim.card_total,
                currency: claim.currency.clone(),
                state: ClearingState::Outstanding,
                cleared_payment_id: None,
                cleared_command_id: None,
                cleared_at: None,
                created_command_id: inv.command_id,
                created_at: None,
                row_version: 1,
            },
        )
        .await?;
        Some(clearing.clearing_id)
    } else {
        None
    };

    // 5. The claim carries the write-once post stamps.
    let seq = claim.event_seq + 1;
    rows::insert_claim_event(
        tx,
        &entity_id,
        &claim.claim_id,
        seq,
        ClaimEventKind::Posted,
        &serde_json::json!({
            "employee_document_number": employee_document_number,
            "card_document_number": card_document_number,
            "employee_open_item_id": employee_open_item_id.map(|u| u.to_string()),
            "card_open_item_id": card_open_item_id.map(|u| u.to_string()),
            "clearing_id": clearing_id.map(|u| u.to_string()),
        }),
        &inv.command_id,
        &digest::claim_event_identity(&inv.command_id, "posted"),
    )
    .await?;
    let updated = rows::update_claim(
        tx,
        &claim,
        ClaimLifecycle::Posted,
        claim.duplicate_state,
        claim.duplicate_work_item_id,
        claim.duplicate_of_claim_id,
        claim.approval_id,
        claim.planned_accounting_date,
        claim.request_nonce,
        claim.policy_set_name.clone(),
        claim.policy_decision_id,
        claim.policy_outcome.clone(),
        claim.policy_revision.clone(),
        claim.employee_header_id,
        claim.card_header_id,
        employee_document_number.clone(),
        card_document_number.clone(),
        employee_journal_id,
        card_journal_id,
        employee_open_item_id,
        card_open_item_id,
        claim.reimbursed_total,
        claim.reimbursement_state,
        claim.reimbursed_at,
        seq,
    )
    .await?;

    Ok(PostOutcome {
        claim: updated,
        employee_open_item_id,
        card_open_item_id,
        employee_document_number,
        card_document_number,
        employee_journal_id,
        card_journal_id,
        clearing_id,
    })
}

// ---------------------------------------------------------------------------
// cancel — intake withdrawal
// ---------------------------------------------------------------------------

/// `expenses.claim.cancel` — DRAFT/SUBMITTED/APPROVED claims withdraw;
/// a live approval revokes when the canceller is also the requester.
/// POSTED claims correct through `expenses.claim.void`, never cancel.
pub async fn cancel(
    tx: &DatabaseTransaction,
    ctx: &ResolvedExecutionContext,
    inv: &Invocation,
    spec: &CancelSpec,
) -> Result<ExpenseClaim, ExpenseError> {
    let entity_id = ctx.entity_id();
    let claim = rows::get_claim_for_update(tx, &entity_id, &spec.claim_id)
        .await?
        .ok_or_else(|| ExpenseError::not_found("expense_claims", spec.claim_id))?;
    if !matches!(
        claim.lifecycle,
        ClaimLifecycle::Draft
            | ClaimLifecycle::Submitted
            | ClaimLifecycle::Approved
            | ClaimLifecycle::Rejected
    ) {
        return Err(ExpenseError::forbidden(format!(
            "cancel_requires_intake:{}",
            claim.lifecycle.as_str()
        )));
    }
    if let Some(approval_id) = claim.approval_id {
        let approval_row = approval::get(tx, &approval_id)
            .await
            .map_err(ExpenseError::from)?;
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
                approval::revoke(tx, ctx, inv, &approval_id, Some("claim cancelled"))
                    .await
                    .map_err(ExpenseError::from)?;
            }
        }
    }
    let seq = claim.event_seq + 1;
    rows::insert_claim_event(
        tx,
        &entity_id,
        &claim.claim_id,
        seq,
        ClaimEventKind::Cancelled,
        &serde_json::json!({ "reason": spec.reason }),
        &inv.command_id,
        &digest::claim_event_identity(&inv.command_id, "cancelled"),
    )
    .await?;
    rows::update_claim(
        tx,
        &claim,
        ClaimLifecycle::Cancelled,
        claim.duplicate_state,
        claim.duplicate_work_item_id,
        claim.duplicate_of_claim_id,
        claim.approval_id,
        claim.planned_accounting_date,
        claim.request_nonce,
        claim.policy_set_name.clone(),
        claim.policy_decision_id,
        claim.policy_outcome.clone(),
        claim.policy_revision.clone(),
        claim.employee_header_id,
        claim.card_header_id,
        None,
        None,
        None,
        None,
        None,
        None,
        claim.reimbursed_total,
        claim.reimbursement_state,
        claim.reimbursed_at,
        seq,
    )
    .await
}

// ---------------------------------------------------------------------------
// resolve_duplicate — the reviewer's verdict on the flagged claim
// ---------------------------------------------------------------------------

/// `expenses.claim.resolve_duplicate` — CONFIRMED terminalizes the claim
/// (lifecycle DUPLICATE, never postable) and resolves the lane's
/// duplicate WorkItems; OVERRIDDEN clears the flag and resolves them.
pub async fn resolve_duplicate(
    tx: &DatabaseTransaction,
    ctx: &ResolvedExecutionContext,
    inv: &Invocation,
    spec: &ResolveDuplicateSpec,
) -> Result<ExpenseClaim, ExpenseError> {
    let entity_id = ctx.entity_id();
    let claim = rows::get_claim_for_update(tx, &entity_id, &spec.claim_id)
        .await?
        .ok_or_else(|| ExpenseError::not_found("expense_claims", spec.claim_id))?;
    if !matches!(
        claim.duplicate_state,
        DuplicateState::Suspect | DuplicateState::Overridden
    ) {
        return Err(ExpenseError::forbidden(format!(
            "resolve_requires_suspect:{}",
            claim.duplicate_state.as_str()
        )));
    }
    let confirm = match spec.resolution.as_str() {
        "CONFIRMED" => true,
        "OVERRIDDEN" => false,
        _ => return Err(ExpenseError::forbidden("resolution_invalid")),
    };

    let (lifecycle, duplicate_state) = if confirm {
        (ClaimLifecycle::Duplicate, DuplicateState::Confirmed)
    } else {
        (claim.lifecycle, DuplicateState::Overridden)
    };
    // A confirmed duplicate on a SUBMITTED claim invalidates its pending
    // approval — revoke when the resolver is also the requester.
    if confirm && claim.lifecycle == ClaimLifecycle::Submitted {
        if let Some(approval_id) = claim.approval_id {
            let approval_row = approval::get(tx, &approval_id)
                .await
                .map_err(ExpenseError::from)?;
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
                        .map_err(ExpenseError::from)?;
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
        &claim.claim_id.to_string(),
        resolution,
        inv.command_id,
    )
    .await
    .map_err(ExpenseError::from)?;

    let seq = claim.event_seq + 1;
    rows::insert_claim_event(
        tx,
        &entity_id,
        &claim.claim_id,
        seq,
        ClaimEventKind::DuplicateResolved,
        &serde_json::json!({
            "resolution": resolution,
            "reason": spec.reason,
        }),
        &inv.command_id,
        &digest::claim_event_identity(&inv.command_id, "duplicate-resolved"),
    )
    .await?;
    rows::update_claim(
        tx,
        &claim,
        lifecycle,
        duplicate_state,
        claim.duplicate_work_item_id,
        claim.duplicate_of_claim_id,
        claim.approval_id,
        claim.planned_accounting_date,
        claim.request_nonce,
        claim.policy_set_name.clone(),
        claim.policy_decision_id,
        claim.policy_outcome.clone(),
        claim.policy_revision.clone(),
        claim.employee_header_id,
        claim.card_header_id,
        None,
        None,
        None,
        None,
        None,
        None,
        claim.reimbursed_total,
        claim.reimbursement_state,
        claim.reimbursed_at,
        seq,
    )
    .await
}

// ---------------------------------------------------------------------------
// void — the correction lifecycle for a posted claim
// ---------------------------------------------------------------------------

pub struct VoidOutcome {
    pub claim: ExpenseClaim,
    pub employee_void_journal_id: Option<Uuid>,
    pub card_void_journal_id: Option<Uuid>,
}

/// `expenses.claim.void` — voids both issued documents (the mirrored
/// reversal journals post in this transaction) and closes the payable
/// open items through `payables::close`'s VOID_ABSORB path; the card
/// clearing absorbs with them. Only a fully-unsettled claim voids — a
/// claim the company already reimbursed never reverses out from under
/// the payment.
pub async fn void(
    tx: &DatabaseTransaction,
    ctx: &ResolvedExecutionContext,
    inv: &Invocation,
    spec: &VoidSpec,
) -> Result<VoidOutcome, ExpenseError> {
    let entity_id = ctx.entity_id();
    let claim = rows::get_claim_for_update(tx, &entity_id, &spec.claim_id)
        .await?
        .ok_or_else(|| ExpenseError::not_found("expense_claims", spec.claim_id))?;
    if claim.lifecycle != ClaimLifecycle::Posted {
        return Err(ExpenseError::forbidden(format!(
            "void_requires_posted:{}",
            claim.lifecycle.as_str()
        )));
    }
    if spec.reason.trim().is_empty() {
        return Err(ExpenseError::forbidden("void_requires_reason"));
    }
    if spec.book_id != claim.book_id {
        return Err(ExpenseError::forbidden("book_mismatch"));
    }

    // Both payables must be completely unsettled — any allocation means
    // money already moved and voiding would strand the employee payable.
    for item_id in [claim.employee_open_item_id, claim.card_open_item_id]
        .into_iter()
        .flatten()
    {
        let item = crate::finance::payables::rows::get_open_item(tx, &entity_id, &item_id)
            .await
            .map_err(ExpenseError::from)?
            .ok_or_else(|| ExpenseError::dependency("open_item_missing"))?;
        if item.open_amount != item.original_amount || item.allocated_total != Decimal::ZERO {
            return Err(ExpenseError::forbidden("claim_has_allocations"));
        }
    }

    // Void each issued document — mirror journal + mark VOID + cancel
    // the schedule — then absorb each open item (VOID_ABSORB).
    let mut employee_void_journal_id = None;
    if let Some(header_id) = claim.employee_header_id {
        let header = doc_rows::get_header_for_update(tx, &entity_id, &header_id)
            .await
            .map_err(ExpenseError::from)?
            .ok_or_else(|| ExpenseError::dependency("employee_header_missing"))?;
        let out = corrections::void_document(
            tx,
            ctx,
            inv,
            &crate::finance::commercial::documents::types::VoidSpec {
                header_id,
                expected_version: header.row_version,
                reason: spec.reason.clone(),
                accounting_date: spec.accounting_date,
                book_id: Some(claim.book_id),
                approval_id: None,
            },
            None,
        )
        .await
        .map_err(ExpenseError::from)?;
        employee_void_journal_id = out.void_journal_id;
        crate::finance::payables::lifecycle::close(
            tx,
            ctx,
            inv,
            &crate::finance::payables::types::CloseSpec {
                open_item_id: claim.employee_open_item_id.unwrap(),
                reason: spec.reason.clone(),
            },
        )
        .await
        .map_err(ExpenseError::from)?;
    }
    let mut card_void_journal_id = None;
    if let Some(header_id) = claim.card_header_id {
        let header = doc_rows::get_header_for_update(tx, &entity_id, &header_id)
            .await
            .map_err(ExpenseError::from)?
            .ok_or_else(|| ExpenseError::dependency("card_header_missing"))?;
        // Same derived-slot discipline as post: the second void + absorb
        // in this command needs its own command_id namespace or the
        // payables event identities collide.
        let mut card_inv = inv.clone();
        card_inv.command_id = digest::command_slot(&inv.command_id, "card-void");
        let out = corrections::void_document(
            tx,
            ctx,
            &card_inv,
            &crate::finance::commercial::documents::types::VoidSpec {
                header_id,
                expected_version: header.row_version,
                reason: spec.reason.clone(),
                accounting_date: spec.accounting_date,
                book_id: Some(claim.book_id),
                approval_id: None,
            },
            None,
        )
        .await
        .map_err(ExpenseError::from)?;
        card_void_journal_id = out.void_journal_id;
        crate::finance::payables::lifecycle::close(
            tx,
            ctx,
            &card_inv,
            &crate::finance::payables::types::CloseSpec {
                open_item_id: claim.card_open_item_id.unwrap(),
                reason: spec.reason.clone(),
            },
        )
        .await
        .map_err(ExpenseError::from)?;

        // The clearing absorbs alongside the card payable.
        if let Some(clearing) = rows::clearing_for_claim(tx, &claim.claim_id).await? {
            rows::update_clearing(
                tx,
                &clearing,
                ClearingState::Absorbed,
                None,
                Some(inv.command_id),
                Some(Utc::now()),
            )
            .await?;
        }
    }

    let seq = claim.event_seq + 1;
    rows::insert_claim_event(
        tx,
        &entity_id,
        &claim.claim_id,
        seq,
        ClaimEventKind::Voided,
        &serde_json::json!({
            "reason": spec.reason,
            "employee_void_journal_id": employee_void_journal_id.map(|u| u.to_string()),
            "card_void_journal_id": card_void_journal_id.map(|u| u.to_string()),
        }),
        &inv.command_id,
        &digest::claim_event_identity(&inv.command_id, "voided"),
    )
    .await?;
    let updated = rows::update_claim(
        tx,
        &claim,
        ClaimLifecycle::Voided,
        claim.duplicate_state,
        claim.duplicate_work_item_id,
        claim.duplicate_of_claim_id,
        claim.approval_id,
        claim.planned_accounting_date,
        claim.request_nonce,
        claim.policy_set_name.clone(),
        claim.policy_decision_id,
        claim.policy_outcome.clone(),
        claim.policy_revision.clone(),
        claim.employee_header_id,
        claim.card_header_id,
        claim.employee_document_number.clone(),
        claim.card_document_number.clone(),
        claim.employee_journal_id,
        claim.card_journal_id,
        claim.employee_open_item_id,
        claim.card_open_item_id,
        claim.reimbursed_total,
        claim.reimbursement_state,
        claim.reimbursed_at,
        seq,
    )
    .await?;

    Ok(VoidOutcome {
        claim: updated,
        employee_void_journal_id,
        card_void_journal_id,
    })
}

// ---------------------------------------------------------------------------
// sync — converge the reimbursement axis from the employee open item
// ---------------------------------------------------------------------------

/// `expenses.claim.sync` — reads the claim's employee open item and
/// stamps the converged reimbursement fields (allocated → NONE/PARTIAL/
/// FULL). Idempotent: a no-change sync writes nothing.
pub async fn sync(
    tx: &DatabaseTransaction,
    _ctx: &ResolvedExecutionContext,
    inv: &Invocation,
    spec: &SyncSpec,
) -> Result<ExpenseClaim, ExpenseError> {
    let entity_id = _ctx.entity_id();
    let claim = rows::get_claim_for_update(tx, &entity_id, &spec.claim_id)
        .await?
        .ok_or_else(|| ExpenseError::not_found("expense_claims", spec.claim_id))?;
    if !matches!(
        claim.lifecycle,
        ClaimLifecycle::Posted | ClaimLifecycle::Voided
    ) {
        return Err(ExpenseError::forbidden(format!(
            "sync_requires_posted:{}",
            claim.lifecycle.as_str()
        )));
    }
    if claim.lifecycle == ClaimLifecycle::Voided {
        return Ok(claim);
    }
    let item_id = claim
        .employee_open_item_id
        .ok_or_else(|| ExpenseError::dependency("employee_item_missing"))?;
    let item = crate::finance::payables::rows::get_open_item(tx, &entity_id, &item_id)
        .await
        .map_err(ExpenseError::from)?
        .ok_or_else(|| ExpenseError::dependency("open_item_missing"))?;

    let state = if item.allocated_total == Decimal::ZERO {
        ReimbursementState::None
    } else if item.allocated_total >= item.original_amount {
        ReimbursementState::Full
    } else {
        ReimbursementState::Partial
    };
    if state == claim.reimbursement_state && item.allocated_total == claim.reimbursed_total {
        return Ok(claim);
    }
    let seq = claim.event_seq + 1;
    rows::insert_claim_event(
        tx,
        &entity_id,
        &claim.claim_id,
        seq,
        ClaimEventKind::ReimbursementSynced,
        &serde_json::json!({
            "reimbursed_total": crate::render::format_money(&item.allocated_total),
            "state": state.as_str(),
            "open_item_id": item_id.to_string(),
        }),
        &inv.command_id,
        &digest::claim_event_identity(&inv.command_id, "reimbursement-synced"),
    )
    .await?;
    rows::update_claim(
        tx,
        &claim,
        claim.lifecycle,
        claim.duplicate_state,
        claim.duplicate_work_item_id,
        claim.duplicate_of_claim_id,
        claim.approval_id,
        claim.planned_accounting_date,
        claim.request_nonce,
        claim.policy_set_name.clone(),
        claim.policy_decision_id,
        claim.policy_outcome.clone(),
        claim.policy_revision.clone(),
        claim.employee_header_id,
        claim.card_header_id,
        claim.employee_document_number.clone(),
        claim.card_document_number.clone(),
        claim.employee_journal_id,
        claim.card_journal_id,
        claim.employee_open_item_id,
        claim.card_open_item_id,
        item.allocated_total,
        state,
        Some(Utc::now()),
        seq,
    )
    .await
}
