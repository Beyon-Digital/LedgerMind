//! One-step entries for money that has already moved (spec `standard-layout`
//! B3 and B4): categorising a bank statement line, and recording a paid
//! expense. Each is ONE command (one receipt, one transaction, one act grant)
//! that composes the existing domain handlers; nothing here writes a ledger
//! table.
//!
//! Which entry is made:
//!
//! * no tax code and no vendor (or money in without a tax code): one journal
//!   between the bank's ledger account and the chosen account;
//! * money out to a vendor, or any tax code: a bill (money out) or an invoice
//!   (money in) drafted and issued through the document kernel, then a payment
//!   recorded against it. Tax returns read document tax rows, so tax is never
//!   posted by a bare journal.
//!
//! What was bought (an item, or an HSN or SAC code) and a person's own answer on
//! credit travel on the bill's line, so its tax is claimed or sent to cost by
//! the rules of any other bill. The previews at the end of this file build the
//! same line and decide it with the same rules (spec `expense-credit`).
//!
//! Authority: the caller must hold every capability the separate steps need.
//! A bill is only made here when the bill flow would let this person approve
//! their own (the sole-approver waiver); otherwise `APPROVAL_REQUIRED
//! bill_needs_second_person`. A document series that requires approval refuses
//! the issue (`APPROVAL_REQUIRED series_requires_approval`).
//!
//! Money already in the books is never posted twice by categorising its
//! statement line: the line is matched to the recorded entry instead
//! (`categorized::recorded_candidates_sql`).
//! Amounts are only in the books' functional currency (`RATE_REQUIRED`
//! otherwise): the payment lane posts amounts as functional.

use rust_decimal::Decimal;
use sea_orm::{ConnectionTrait, DatabaseTransaction};
use serde_json::{json, Value};
use uuid::Uuid;

use crate::db::DbRegistry;
use crate::finance::authorization::{capability as cap, Principal, ResolvedExecutionContext};
use crate::finance::clock;
use crate::finance::commands::envelope::{CommandEnvelope, CommandTarget, PostingScope};
use crate::finance::commands::error::CommandError;
use crate::finance::commands::types::{BusinessId, NewEffect, OutcomeKind};
use crate::finance::commands::uow::{self, Execution, Invocation};
use crate::finance::commercial::documents::types::{
    DocumentKind, DraftLineSpec, DraftSpec, HeaderTaxIntent, IssueSpec, ItcOverrideSpec,
    LineTaxIntent, TaxChoiceSpec,
};
use crate::finance::commercial::documents::{
    calc::ChargeBasis, drafts, issue, posting, rows as doc_rows, unsaved,
};
use crate::finance::commercial::master_data::parties;
use crate::finance::commercial::master_data::types::{Party, PartyRoleKind};
use crate::finance::context::{self, AccountingDate};
use crate::finance::evidence::links;
use crate::finance::evidence::types::{LinkInput, LinkKind, TargetKind};
use crate::finance::payment_runs::confirm;
use crate::finance::reconciliation::service::types::{BankLineRow, SessionRow};
use crate::finance::reconciliation::service::{categorized, rows as recon_rows, sessions};
use crate::finance::settlements::payments;
use crate::finance::settlements::types::{PaymentChannel, PaymentKind, PaymentTarget, RecordSpec};
use crate::finance::workflow::approval;
use crate::finance::{payables, receivables};
use crate::render::format_money;
use crate::tax::itc::outcome_token;

pub use categorized::OP_CATEGORIZE;
/// `purchases.expense.record`.
pub const OP_EXPENSE: &str = "purchases.expense.record";

const BILL_INSTEAD: &str = "enter it as a bill instead";
const INVOICE_INSTEAD: &str = "enter it as an invoice instead";
const MAX_MEMO: usize = 255;
const MAX_REFERENCE: usize = 80;
/// What the documents say when the caller's tax choice differs from the
/// determined one.
const TAX_REASON: &str = "Chosen when recording money already paid or received";

/// What a person says about a purchase so that its tax can be claimed (spec
/// `expense-credit`): what was bought, as an item or an HSN or SAC code, and
/// their own answer in place of the rules'.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PurchaseFacts {
    pub catalog_item_id: Option<Uuid>,
    pub hsn_sac: Option<String>,
    pub itc_override: Option<ItcOverrideSpec>,
}

impl PurchaseFacts {
    fn is_empty(&self) -> bool {
        *self == PurchaseFacts::default()
    }

    /// Add what was stated to a payload or a result. What was not is left out,
    /// so the digest of every other request stays what it was.
    pub fn insert_into(&self, out: &mut Value) {
        if let Some(id) = self.catalog_item_id {
            out["catalog_item_id"] = json!(id.to_string());
        }
        if let Some(code) = &self.hsn_sac {
            out["hsn_sac"] = json!(code);
        }
        if let Some(stated) = &self.itc_override {
            out["itc_override"] = json!({
                "outcome": outcome_token(stated.outcome),
                "reason": stated.reason,
            });
        }
    }

    /// Whether a purchase may state these facts: an answer on credit needs a tax
    /// code, and an item is one of the workspace's in use.
    pub async fn check(
        &self,
        tx: &DatabaseTransaction,
        entity_id: Uuid,
        tax_code: Option<&str>,
    ) -> Result<(), CommandError> {
        if self.itc_override.is_some() && tax_code.is_none() {
            return Err(CommandError::forbidden("itc_override_needs_a_tax_code"));
        }
        let Some(item) = self.catalog_item_id else {
            return Ok(());
        };
        let found = tx
            .query_one(sea_orm::Statement::from_sql_and_values(
                sea_orm::DbBackend::Postgres,
                "SELECT 1 AS found FROM catalog_items \
                  WHERE entity_id = $1::uuid AND catalog_item_id = $2::uuid \
                    AND status = 'ACTIVE'",
                [entity_id.to_string().into(), item.to_string().into()],
            ))
            .await
            .map_err(CommandError::storage)?;
        if found.is_none() {
            return Err(CommandError::forbidden("item_not_active"));
        }
        Ok(())
    }

    /// Whether a recorded result was made with the same facts.
    fn recorded_in(&self, done: &Value) -> bool {
        let mut mine = json!({});
        self.insert_into(&mut mine);
        ["catalog_item_id", "hsn_sac", "itc_override"]
            .iter()
            .all(|key| done[*key] == mine[*key])
    }
}

/// `banking.line.categorize` input.
#[derive(Debug, Clone)]
pub struct CategorizeSpec {
    pub bank_line_id: Uuid,
    pub book_id: Uuid,
    /// Required unless `match_journal_id` is given.
    pub account_id: Option<Uuid>,
    pub party_id: Option<Uuid>,
    pub tax_code: Option<String>,
    pub purchase: PurchaseFacts,
    pub memo: String,
    /// Defaults to the line's value date, else its booking date.
    pub accounting_date: Option<AccountingDate>,
    /// Match the line to this entry already in the books; nothing is posted.
    pub match_journal_id: Option<Uuid>,
    /// Post although an entry for the same money is already recorded: the
    /// person says this is a separate payment.
    pub confirm_separate_entry: bool,
    /// The line is the bank making this exported payment
    /// (`payment_run_lines.line_id`): record the payment and match the line to
    /// it. No account, party or tax code is needed.
    pub payment_run_line_id: Option<Uuid>,
}

/// `purchases.expense.record` input.
#[derive(Debug, Clone)]
pub struct ExpenseSpec {
    pub book_id: Uuid,
    pub bank_account_id: Uuid,
    pub expense_date: AccountingDate,
    pub currency: String,
    /// What left the bank, tax included.
    pub amount: Decimal,
    pub account_id: Uuid,
    pub vendor_party_id: Option<Uuid>,
    pub tax_code: Option<String>,
    pub purchase: PurchaseFacts,
    pub reference: Option<String>,
    pub memo: String,
    pub evidence_id: Option<Uuid>,
}

/// One movement of money through a bank account.
struct Entry<'a> {
    money_in: bool,
    book_id: Uuid,
    funding_id: Uuid,
    amount: Decimal,
    currency: &'a str,
    date: AccountingDate,
    account_id: Uuid,
    party_id: Option<Uuid>,
    tax_code: Option<&'a str>,
    purchase: &'a PurchaseFacts,
    memo: &'a str,
    reference: Option<&'a str>,
    evidence_id: Option<Uuid>,
    channel: PaymentChannel,
}

struct Posted {
    /// The journal that moves the bank account.
    journal_id: Uuid,
    journal_number: i64,
    header_id: Option<Uuid>,
    payment_id: Option<Uuid>,
}

fn require(ctx: &ResolvedExecutionContext, capability: &str) -> Result<(), CommandError> {
    if !ctx.has_capability(capability) {
        return Err(CommandError::forbidden(format!("capability:{capability}")));
    }
    Ok(())
}

fn checked_memo(memo: &str) -> Result<&str, CommandError> {
    let memo = memo.trim();
    if memo.is_empty() {
        return Err(CommandError::forbidden("memo_required"));
    }
    if memo.chars().count() > MAX_MEMO {
        return Err(CommandError::forbidden("memo_too_long"));
    }
    Ok(memo)
}

async fn account_number(
    tx: &DatabaseTransaction,
    account_id: Uuid,
) -> Result<String, CommandError> {
    Ok(recon_rows::account_number(tx, account_id).await?)
}

async fn journal_number(tx: &DatabaseTransaction, journal_id: Uuid) -> Result<i64, CommandError> {
    let row = tx
        .query_one(sea_orm::Statement::from_sql_and_values(
            sea_orm::DbBackend::Postgres,
            "SELECT head_seq FROM book_journals WHERE id = $1::uuid",
            [journal_id.to_string().into()],
        ))
        .await
        .map_err(CommandError::storage)?
        .ok_or_else(|| CommandError::dependency("journal_missing"))?;
    row.try_get("", "head_seq").map_err(CommandError::storage)
}

/// What an entry would make, checked. Saving and previewing both start here, so
/// they refuse the same things.
struct Checked {
    party: Option<Party>,
    /// A bill or an invoice, not one journal.
    as_document: bool,
}

async fn check(
    tx: &DatabaseTransaction,
    ctx: &ResolvedExecutionContext,
    entry: &Entry<'_>,
) -> Result<Checked, CommandError> {
    if entry.amount <= Decimal::ZERO {
        return Err(CommandError::forbidden("amount_positive_required"));
    }
    if entry.account_id == entry.funding_id {
        return Err(CommandError::forbidden("account_is_the_bank_account"));
    }
    let profile = context::get_entity_profile(tx, ctx.entity_id())
        .await
        .map_err(CommandError::from)?
        .ok_or_else(|| CommandError::dependency("entity_profile_missing"))?;
    if profile.functional_currency.as_str() != entry.currency {
        return Err(CommandError::new(
            "RATE_REQUIRED",
            format!("foreign_currency_not_supported:{}", entry.currency),
            "record it as a document with an exchange rate",
        ));
    }
    let party = match entry.party_id {
        Some(id) => {
            let id = doc_rows::resolve_party_alias(tx, id).await?;
            let party = parties::get(tx, id)
                .await
                .map_err(|e| CommandError::dependency(format!("party_read:{}", e.reason())))?
                .filter(|p| p.entity_id == ctx.entity_id())
                .ok_or_else(|| CommandError::not_found("parties", id))?;
            Some(party)
        }
        None => None,
    };
    if entry.tax_code.is_some() && party.is_none() {
        return Err(CommandError::forbidden(if entry.money_in {
            "customer_required_for_tax"
        } else {
            "vendor_required_for_tax"
        }));
    }
    let as_document = entry.tax_code.is_some() || (!entry.money_in && party.is_some());
    // The money is recorded against a party that holds the role.
    if let (Some(party), true) = (&party, as_document) {
        let role = match entry.money_in {
            true => PartyRoleKind::Customer,
            false => PartyRoleKind::Vendor,
        };
        payments::require_party_role(tx, &ctx.entity_id(), &party.party_id, role).await?;
    }
    // Nothing stated about a purchase is dropped in silence.
    if !entry.purchase.is_empty() && (entry.money_in || !as_document) {
        return Err(CommandError::forbidden("purchase_facts_need_a_bill"));
    }
    entry
        .purchase
        .check(tx, ctx.entity_id(), entry.tax_code)
        .await?;
    Ok(Checked { party, as_document })
}

/// The only line of the document an entry makes.
fn document_line(entry: &Entry<'_>, memo: &str) -> DraftLineSpec {
    DraftLineSpec {
        catalog_item_id: entry.purchase.catalog_item_id,
        description: memo.to_string(),
        quantity: "1".to_string(),
        unit_price: format_money(&entry.amount),
        uom_code: None,
        discount_percent: None,
        tax_code: entry.tax_code.map(str::to_string),
        // The amount that moved includes the tax.
        tax_mode: entry
            .tax_code
            .map(|_| crate::tax::types::TaxMode::Inclusive),
        account_id: Some(entry.account_id),
        dimension_set_id: None,
        source_line_ref: None,
        tax: LineTaxIntent {
            choice: entry.tax_code.is_none().then_some(TaxChoiceSpec::NoTax),
            reason: Some(TAX_REASON.to_string()),
            carry: None,
            itc_override: entry.purchase.itc_override.clone(),
            hsn_sac: entry.purchase.hsn_sac.clone(),
            supplier_invoice: None,
        },
    }
}

fn document_kind(entry: &Entry<'_>) -> DocumentKind {
    if entry.money_in {
        DocumentKind::Invoice
    } else {
        DocumentKind::Bill
    }
}

/// The document must come to exactly the money that moved.
pub fn ensure_total(amount: Decimal, gross: Decimal) -> Result<(), CommandError> {
    if gross != amount {
        return Err(CommandError::forbidden(format!(
            "tax_code_changes_total:{}",
            format_money(&gross)
        )));
    }
    Ok(())
}

/// Post one entry inside the command's transaction.
async fn post(
    tx: &DatabaseTransaction,
    inv: &Invocation,
    entry: &Entry<'_>,
) -> Result<Posted, CommandError> {
    let ctx = &inv.context;
    let memo = checked_memo(entry.memo)?;
    let reference = entry.reference.map(str::trim).filter(|r| !r.is_empty());
    if reference.is_some_and(|r| r.chars().count() > MAX_REFERENCE) {
        return Err(CommandError::forbidden("reference_too_long"));
    }
    let Checked { party, as_document } = check(tx, ctx, entry).await?;
    if entry.evidence_id.is_some() {
        require(ctx, cap::EVIDENCE_MANAGE)?;
    }

    let posted = match (&party, as_document) {
        (Some(party), true) => {
            post_document(tx, inv, entry, party.party_id, memo, reference).await?
        }
        _ => {
            require(ctx, cap::JOURNAL_POST)?;
            let funding = account_number(tx, entry.funding_id).await?;
            let counterpart = account_number(tx, entry.account_id).await?;
            let (debit, credit) = if entry.money_in {
                (funding, counterpart)
            } else {
                (counterpart, funding)
            };
            let amount = format_money(&entry.amount);
            let zero = format_money(&Decimal::ZERO);
            let lines = vec![
                json!({"account_number": debit, "debit": amount, "credit": zero,
                       "currency": entry.currency}),
                json!({"account_number": credit, "debit": zero, "credit": amount,
                       "currency": entry.currency}),
            ];
            let mut description = memo.to_string();
            if let Some(party) = &party {
                description.push_str(&format!(" ({})", party.display_name));
            }
            if let Some(reference) = reference {
                description.push_str(&format!(" ref {reference}"));
            }
            let (journal_id, _) = posting::commit_journal(
                tx,
                inv,
                entry.book_id,
                &entry.date,
                &description,
                lines,
                "quick",
            )
            .await?;
            Posted {
                journal_id,
                journal_number: journal_number(tx, journal_id).await?,
                header_id: None,
                payment_id: None,
            }
        }
    };
    if let Some(evidence_id) = entry.evidence_id {
        links::append(
            tx,
            ctx,
            &LinkInput {
                evidence_id,
                link_kind: LinkKind::Supporting,
                target_kind: TargetKind::JournalEntry,
                target_id: posted.journal_id,
                effect_index: None,
                detail: json!({}),
            },
        )
        .await?;
    }
    Ok(posted)
}

/// `payables.bill.submit` binds an approval needing `bill:approve` from someone
/// other than the requester (`payables::bills::submit`). One person may do both
/// only under the sole-approver waiver, so that is the only time a bill is made
/// here in one step.
async fn require_own_bill_approval(ctx: &ResolvedExecutionContext) -> Result<(), CommandError> {
    let catalog =
        uow::ambient_catalog().ok_or_else(|| CommandError::dependency("catalog_unavailable"))?;
    let members = approval::load_entity_members(&catalog, ctx.entity_id()).await?;
    let approvers = approval::eligible_user_ids(
        &json!({"kind": "capability", "capability": cap::BILL_APPROVE}),
        &members,
    );
    let me = ctx.principal().id();
    match approval::sod_verdict(
        approval::SOD_REQUESTER_NEQ_APPROVER,
        Some(me),
        me,
        matches!(ctx.principal(), Principal::User(_)),
        &approvers,
        1,
        crate::config::solo_sod_waiver_enabled(),
    ) {
        approval::SodVerdict::Waived { eligible_count } => {
            uow::record_audit_note("sod_waiver", approval::sod_waiver_marker(eligible_count));
            Ok(())
        }
        approval::SodVerdict::Allowed => Ok(()),
        approval::SodVerdict::SelfApproval => Err(CommandError::new(
            "APPROVAL_REQUIRED",
            "bill_needs_second_person",
            BILL_INSTEAD,
        )),
    }
}

/// Draft and issue the bill or invoice, then record the money against it.
async fn post_document(
    tx: &DatabaseTransaction,
    inv: &Invocation,
    entry: &Entry<'_>,
    party_id: Uuid,
    memo: &str,
    reference: Option<&str>,
) -> Result<Posted, CommandError> {
    let ctx = &inv.context;
    let (kind, payment_kind, needed): (_, _, &[&str]) = if entry.money_in {
        (
            DocumentKind::Invoice,
            PaymentKind::Receipt,
            &[cap::INVOICE_DRAFT, cap::INVOICE_ISSUE, cap::PAYMENT_RECORD],
        )
    } else {
        (
            DocumentKind::Bill,
            PaymentKind::Payment,
            &[
                cap::BILL_DRAFT,
                cap::BILL_APPROVE,
                cap::BILL_POST,
                cap::PAYMENT_RECORD,
            ],
        )
    };
    for capability in needed {
        require(ctx, capability)?;
    }
    if !entry.money_in {
        require_own_bill_approval(ctx).await?;
    }
    // The draft's identity derives from the idempotency key, so give it one no
    // caller's own draft can share.
    let mut doc_inv = inv.clone();
    doc_inv.envelope.idempotency_key = format!("quick:{}", inv.command_id.simple());

    let draft = drafts::create_draft(
        tx,
        ctx,
        &doc_inv,
        &DraftSpec {
            kind,
            party_id,
            book_id: entry.book_id,
            series_id: None,
            currency: entry.currency.to_string(),
            payment_terms_id: None,
            due_date: Some(entry.date),
            original_header_id: None,
            independent_credit_reason: None,
            doc_discount_percent: None,
            doc_discount_amount: None,
            memo: memo.to_string(),
            source_channel: "API".to_string(),
            lines: vec![document_line(entry, memo)],
            tax: HeaderTaxIntent {
                tax_date: Some(entry.date),
                ..HeaderTaxIntent::default()
            },
        },
    )
    .await?;
    let issued = issue::issue_document(
        tx,
        ctx,
        &doc_inv,
        &IssueSpec {
            header_id: draft.header_id,
            expected_version: draft.row_version,
            series_id: None,
            book_id: Some(entry.book_id),
            accounting_date: entry.date,
            issue_date: None,
            approval_id: None,
            rate_version_id: None,
        },
    )
    .await
    .map_err(|e| {
        let next = if entry.money_in {
            INVOICE_INSTEAD
        } else {
            BILL_INSTEAD
        };
        match e.code() {
            "APPROVAL_REQUIRED" => CommandError::new("APPROVAL_REQUIRED", e.reason(), next),
            _ => e.into(),
        }
    })?;
    ensure_total(entry.amount, issued.gross_total)?;
    let entity_id = ctx.entity_id();
    let open_item_id = if entry.money_in {
        receivables::digest::open_item_identity(&entity_id, &draft.header_id)
    } else {
        payables::digest::open_item_identity(&entity_id, &draft.header_id)
    };
    let outcome = payments::record(
        tx,
        ctx,
        &doc_inv,
        payment_kind,
        &RecordSpec {
            // `reads/settlements/list_payments` shows what follows the second
            // colon as the reference.
            source_ref: format!(
                "quick:{}:{}",
                inv.command_id.simple(),
                reference.unwrap_or_default()
            ),
            amount: entry.amount,
            currency: entry.currency.to_string(),
            party_id,
            book_id: entry.book_id,
            funding_account_id: entry.funding_id,
            accounting_date: entry.date,
            channel: entry.channel,
            evidence_id: entry.evidence_id,
            provider_source: None,
            beneficiary_id: None,
            targets: vec![PaymentTarget {
                open_item_id,
                amount: entry.amount,
            }],
        },
    )
    .await?;
    let journal_id = outcome
        .journal_id
        .ok_or_else(|| CommandError::dependency("payment_journal_missing"))?;
    Ok(Posted {
        journal_id,
        journal_number: journal_number(tx, journal_id).await?,
        header_id: Some(draft.header_id),
        payment_id: Some(outcome.payment_id),
    })
}

fn envelope(
    ctx: &ResolvedExecutionContext,
    operation: &str,
    idempotency_key: &str,
    book_id: Uuid,
    payload: Value,
    target: CommandTarget,
    date: Option<AccountingDate>,
) -> CommandEnvelope {
    CommandEnvelope {
        command_type: operation.to_string(),
        contract_version: 1,
        idempotency_key: idempotency_key.to_string(),
        entity_id: ctx.entity_id(),
        book_id: Some(book_id),
        target: Some(target),
        payload,
        source_refs: vec![],
        correlation_id: ctx.correlation_id().map(str::to_string),
        causation_id: ctx.causation_id().map(str::to_string),
        approval_id: None,
        policy_revision: None,
        claim_id: None,
        posting: date.map(|accounting_date| PostingScope {
            accounting_date,
            book_ids: vec![book_id],
        }),
    }
}

fn outcome(
    result: Value,
    produced: &[(&str, &str, Uuid)],
    book_id: Uuid,
) -> (Value, Vec<BusinessId>, Vec<NewEffect>) {
    let bids = produced
        .iter()
        .map(|(kind, _, id)| BusinessId {
            kind: (*kind).to_string(),
            id: id.to_string(),
        })
        .collect();
    let effects = produced
        .iter()
        .map(|(kind, key, id)| NewEffect {
            effect_kind: (*kind).to_string(),
            effect_key: (*key).to_string(),
            target_book_id: Some(book_id),
            target: Some(id.to_string()),
            request_digest: None,
            outcome: OutcomeKind::Succeeded,
            result_ref: Some(id.to_string()),
        })
        .collect();
    (result, bids, effects)
}

fn produced(posted: &Posted) -> Vec<(&'static str, &'static str, Uuid)> {
    let mut out = vec![("BOOK_JOURNAL", "journal:0", posted.journal_id)];
    if let Some(id) = posted.header_id {
        out.push(("COMMERCIAL_DOCUMENT", "document:0", id));
    }
    if let Some(id) = posted.payment_id {
        out.push(("PAYMENT_RECORD", "payment:0", id));
    }
    out
}

fn text(id: Option<Uuid>) -> Value {
    id.map(|v| v.to_string()).into()
}

// ---------------------------------------------------------------------------
// banking.line.categorize
// ---------------------------------------------------------------------------

/// `banking.line.categorize` — post the entry that explains a bank line and
/// mark the line matched, at most once per line. Works with or without an open
/// reconciliation session; when the line is in one, the session records it as
/// adjusted. `bank:match`, plus what the entry itself needs (a journal:
/// `journal:post` and `journal:adjust`). With `match_journal_id` the line is
/// matched to an entry already recorded and nothing is posted (`bank:match`).
/// With `payment_run_line_id` the exported payment is recorded against its bills
/// and the line matched to it (`bank:match` and `payment:record`).
pub async fn categorize_line(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
    spec: CategorizeSpec,
) -> Result<Execution, CommandError> {
    require(ctx, cap::BANK_MATCH)?;
    let mut payload = json!({
        "bank_line_id": spec.bank_line_id.to_string(),
        "book_id": spec.book_id.to_string(),
        "account_id": text(spec.account_id),
        "party_id": text(spec.party_id),
        "tax_code": spec.tax_code,
        "memo": spec.memo,
        "accounting_date": spec.accounting_date.map(|d| d.to_db_string()),
        "match_journal_id": text(spec.match_journal_id),
        "confirm_separate_entry": spec.confirm_separate_entry,
    });
    // Only when given: the digest of every other request stays what it was.
    if let Some(id) = spec.payment_run_line_id {
        payload["payment_run_line_id"] = json!(id.to_string());
    }
    spec.purchase.insert_into(&mut payload);
    let env = envelope(
        ctx,
        OP_CATEGORIZE,
        idempotency_key,
        spec.book_id,
        payload,
        CommandTarget {
            resource_kind: "bank_statement_lines".to_string(),
            resource_id: spec.bank_line_id.to_string(),
            expected_version: None,
        },
        spec.accounting_date
            .filter(|_| spec.match_journal_id.is_none()),
    );
    uow::execute(registry, ctx, env, move |tx, inv| {
        Box::pin(async move {
            let (result, bids, effects) = categorize(tx, &inv, &spec).await?;
            Ok(uow::succeeded(result, bids, effects))
        })
    })
    .await
}

/// The day a line's money moved.
fn line_date(line: &BankLineRow) -> AccountingDate {
    AccountingDate::from_naive(line.value_date.unwrap_or(line.booking_date))
}

async fn categorize(
    tx: &DatabaseTransaction,
    inv: &Invocation,
    spec: &CategorizeSpec,
) -> Result<(Value, Vec<BusinessId>, Vec<NewEffect>), CommandError> {
    let entity_id = inv.context.entity_id();
    let missing = || CommandError::not_found("bank_statement_lines", spec.bank_line_id);
    let seen = recon_rows::fetch_bank_line(tx, entity_id, spec.bank_line_id, false)
        .await?
        .ok_or_else(missing)?;
    // Lock order of the session commands: session, then line, then account.
    let open = recon_rows::open_session_for_account(tx, entity_id, seen.bank_account_id).await?;
    if let Some(open) = &open {
        recon_rows::lock_session(tx, open.session_id).await?;
    }
    let line = recon_rows::fetch_bank_line(tx, entity_id, spec.bank_line_id, true)
        .await?
        .ok_or_else(missing)?;

    if line.recon_status != "QUEUED" {
        let Some((done, ..)) =
            categorized::receipt_for_line(tx, entity_id, line.bank_line_id).await?
        else {
            return Err(CommandError::forbidden(format!(
                "line_not_awaiting_review:{}",
                line.recon_status
            )));
        };
        let same = match (spec.payment_run_line_id, spec.match_journal_id) {
            (Some(paid), _) => done["payment_run_line_id"] == json!(paid.to_string()),
            (None, Some(journal)) => done["journal_id"] == json!(journal.to_string()),
            (None, None) => {
                done["account_id"] == text(spec.account_id)
                    && done["book_id"] == json!(spec.book_id.to_string())
                    && done["party_id"] == text(spec.party_id)
                    && done["tax_code"] == json!(spec.tax_code)
                    && spec.purchase.recorded_in(&done)
            }
        };
        if !same {
            return Err(CommandError::new(
                "IDEMPOTENCY_CONFLICT",
                "line_already_categorised_differently",
                "open the recorded entry",
            ));
        }
        return Ok((
            json!({
                "bank_line_id": line.bank_line_id.to_string(),
                "journal_id": done["journal_id"],
                "journal_number": done["journal_number"],
                "header_id": done["header_id"],
                "deduplicated": true,
            }),
            vec![],
            vec![],
        ));
    }

    // The account row is the mutex `recon.session.open` takes, so once held no
    // session can appear unseen.
    let account = recon_rows::lock_account(tx, entity_id, line.bank_account_id)
        .await?
        .ok_or_else(|| CommandError::not_found("bank_accounts", line.bank_account_id))?;
    let now_open =
        recon_rows::open_session_for_account(tx, entity_id, line.bank_account_id).await?;
    if now_open.as_ref().map(|s| s.session_id) != open.as_ref().map(|s| s.session_id) {
        return Err(CommandError::retryable("reconciliation_session_changed"));
    }
    // The open session holds the line when it is a member or inside its window.
    let session = match now_open {
        Some(s) => {
            let member = recon_rows::fetch_session_line(tx, s.session_id, line.bank_line_id)
                .await?
                .is_some();
            let in_window =
                s.window_start <= line.booking_date && line.booking_date <= s.window_end;
            (member || in_window).then_some(s)
        }
        None => None,
    };
    if let Some(session) = &session {
        if session.book_id != spec.book_id {
            return Err(CommandError::forbidden("session_book_mismatch"));
        }
        let (kind, id) = (
            inv.context.principal().kind_str().to_string(),
            inv.context.principal().id(),
        );
        sessions::attach_in_window(tx, session, Some(inv.command_id), Some(&kind), Some(id))
            .await?;
    }

    // Nothing is made on these two paths, so nothing could hold the facts.
    if (spec.payment_run_line_id.is_some() || spec.match_journal_id.is_some())
        && !spec.purchase.is_empty()
    {
        return Err(CommandError::forbidden("purchase_facts_need_a_bill"));
    }

    let funding_id = account.funding_account_id()?;
    // An entry for this money may already be in the books (an expense or a
    // payment recorded before the statement arrived).
    let functional = context::get_entity_profile(tx, entity_id)
        .await
        .map_err(CommandError::from)?
        .ok_or_else(|| CommandError::dependency("entity_profile_missing"))?
        .functional_currency;
    let comparable = functional.as_str() == line.currency;
    if let Some(run_line_id) = spec.payment_run_line_id {
        if spec.match_journal_id.is_some() {
            return Err(CommandError::forbidden("payment_or_entry_not_both"));
        }
        let date = spec.accounting_date.unwrap_or_else(|| line_date(&line));
        let booked =
            confirm::book(tx, inv, run_line_id, &line, spec.book_id, funding_id, date).await?;
        let memo = match spec.memo.trim() {
            "" => booked.memo.as_str(),
            memo => memo,
        };
        let explained = Explained {
            account_id: booked.account_id,
            memo: memo.chars().take(MAX_MEMO).collect(),
            date: date.naive(),
            posted: Posted {
                journal_id: booked.journal_id,
                journal_number: journal_number(tx, booked.journal_id).await?,
                header_id: None,
                payment_id: Some(booked.payment_id),
            },
            party_id: Some(booked.party_id),
            tax_code: None,
            purchase: PurchaseFacts::default(),
        };
        let mut result =
            explain(tx, inv, spec.book_id, &line, session.as_ref(), &explained).await?;
        result["payment_run_line_id"] = json!(run_line_id.to_string());
        let mut made = produced(&explained.posted);
        made.push(("BANK_LINE", "bank-line:0", line.bank_line_id));
        return Ok(outcome(result, &made, spec.book_id));
    }
    if let Some(wanted) = spec.match_journal_id {
        let recorded = match comparable {
            true => {
                categorized::recorded_for_line(tx, entity_id, funding_id, &line, Some(wanted))
                    .await?
            }
            false => None,
        }
        .ok_or_else(|| CommandError::forbidden("entry_cannot_be_matched"))?;
        if recorded.book_id != spec.book_id {
            return Err(CommandError::forbidden("book_mismatch"));
        }
        let memo = [spec.memo.trim(), recorded.description.trim()]
            .into_iter()
            .find(|m| !m.is_empty())
            .unwrap_or("Matched to a recorded entry")
            .chars()
            .take(MAX_MEMO)
            .collect::<String>();
        let explained = Explained {
            account_id: recorded.counterpart_account_id,
            memo,
            date: recorded.accounting_date,
            posted: Posted {
                journal_id: recorded.journal_id,
                journal_number: recorded.journal_number,
                header_id: None,
                payment_id: None,
            },
            party_id: None,
            tax_code: None,
            purchase: PurchaseFacts::default(),
        };
        let result = explain(tx, inv, spec.book_id, &line, session.as_ref(), &explained).await?;
        return Ok(outcome(
            result,
            &[("BANK_LINE", "bank-line:0", line.bank_line_id)],
            spec.book_id,
        ));
    }
    if comparable && !spec.confirm_separate_entry {
        if let Some(recorded) =
            categorized::recorded_for_line(tx, entity_id, funding_id, &line, None).await?
        {
            return Err(CommandError::new(
                "FORBIDDEN",
                format!("already_recorded:{}", recorded.journal_id),
                "match it to the recorded entry, or confirm it is a separate payment",
            ));
        }
        if let Some(paid) = confirm::expected(tx, entity_id, &line).await? {
            return Err(CommandError::new(
                "FORBIDDEN",
                format!("confirms_payment_run:{paid}"),
                "confirm the exported payment with it, or say it is a separate payment",
            ));
        }
        if confirm::salary_expected(tx, entity_id, &line).await? {
            return Err(CommandError::new(
                "FORBIDDEN",
                "confirms_salary_payment",
                "record the salary payment in payroll first, or say it is a separate payment",
            ));
        }
    }

    let account_id = spec
        .account_id
        .ok_or_else(|| CommandError::forbidden("account_required"))?;
    let date = spec.accounting_date.unwrap_or_else(|| line_date(&line));
    let posted = post(
        tx,
        inv,
        &Entry {
            money_in: line.direction == "CREDIT",
            book_id: spec.book_id,
            funding_id,
            amount: line.amount,
            currency: &line.currency,
            date,
            account_id,
            party_id: spec.party_id,
            tax_code: spec.tax_code.as_deref(),
            purchase: &spec.purchase,
            memo: &spec.memo,
            reference: None,
            evidence_id: None,
            channel: PaymentChannel::BankImport,
        },
    )
    .await?;
    // A journal explains a bank line the way a reconciliation adjustment does.
    if posted.header_id.is_none() {
        require(&inv.context, cap::JOURNAL_ADJUST)?;
    }
    let mut made = produced(&posted);
    made.push(("BANK_LINE", "bank-line:0", line.bank_line_id));
    let explained = Explained {
        account_id,
        memo: spec.memo.trim().to_string(),
        date: date.naive(),
        posted,
        party_id: spec.party_id,
        tax_code: spec.tax_code.clone(),
        purchase: spec.purchase.clone(),
    };
    let result = explain(tx, inv, spec.book_id, &line, session.as_ref(), &explained).await?;
    Ok(outcome(result, &made, spec.book_id))
}

/// The entry that explains a line, posted now or already in the books.
struct Explained {
    account_id: Uuid,
    memo: String,
    date: chrono::NaiveDate,
    posted: Posted,
    party_id: Option<Uuid>,
    tax_code: Option<String>,
    purchase: PurchaseFacts,
}

/// Mark the line matched, keep its open session consistent, and return the
/// command result (which a later session reads: `categorized`).
async fn explain(
    tx: &DatabaseTransaction,
    inv: &Invocation,
    book_id: Uuid,
    line: &BankLineRow,
    session: Option<&SessionRow>,
    by: &Explained,
) -> Result<Value, CommandError> {
    let entity_id = inv.context.entity_id();
    recon_rows::consume_bank_line(tx, entity_id, line.bank_line_id, line.row_version).await?;
    if let Some(session) = session {
        let done = categorized::Categorization {
            bank_line_id: line.bank_line_id,
            book_id,
            account_id: by.account_id,
            journal_id: by.posted.journal_id,
            journal_number: by.posted.journal_number,
            amount: line.amount,
            currency: line.currency.clone(),
            direction: line.direction.clone(),
            accounting_date: by.date,
            memo: by.memo.clone(),
            command_id: inv.command_id,
            principal_kind: inv.context.principal().kind_str().to_string(),
            principal_id: inv.context.principal().id(),
        };
        categorized::resolve_in_session(tx, session, &done).await?;
        sessions::checkpoint(
            tx,
            session.session_id,
            json!({"categorised_line": line.bank_line_id.to_string()}),
        )
        .await?;
    }
    let mut result = json!({
        "bank_line_id": line.bank_line_id.to_string(),
        "journal_id": by.posted.journal_id.to_string(),
        "journal_number": by.posted.journal_number,
        "header_id": text(by.posted.header_id),
        "payment_id": text(by.posted.payment_id),
        "deduplicated": false,
        "book_id": book_id.to_string(),
        "account_id": by.account_id.to_string(),
        "party_id": text(by.party_id),
        "tax_code": by.tax_code,
        "memo": by.memo,
        "accounting_date": by.date.to_string(),
    });
    by.purchase.insert_into(&mut result);
    Ok(result)
}

// ---------------------------------------------------------------------------
// purchases.expense.record
// ---------------------------------------------------------------------------

/// `purchases.expense.record` — record an expense already paid from a bank or
/// cash account. `payment:record`, plus what the entry itself needs.
pub async fn record_expense(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
    spec: ExpenseSpec,
) -> Result<Execution, CommandError> {
    require(ctx, cap::PAYMENT_RECORD)?;
    let mut payload = json!({
        "book_id": spec.book_id.to_string(),
        "bank_account_id": spec.bank_account_id.to_string(),
        "expense_date": spec.expense_date.to_db_string(),
        "currency": spec.currency,
        "amount": format_money(&spec.amount),
        "account_id": spec.account_id.to_string(),
        "vendor_party_id": text(spec.vendor_party_id),
        "tax_code": spec.tax_code,
        "reference": spec.reference,
        "memo": spec.memo,
        "evidence_id": text(spec.evidence_id),
    });
    spec.purchase.insert_into(&mut payload);
    let env = envelope(
        ctx,
        OP_EXPENSE,
        idempotency_key,
        spec.book_id,
        payload,
        CommandTarget {
            resource_kind: "bank_accounts".to_string(),
            resource_id: spec.bank_account_id.to_string(),
            expected_version: None,
        },
        Some(spec.expense_date),
    );
    uow::execute(registry, ctx, env, move |tx, inv| {
        Box::pin(async move {
            let entity_id = inv.context.entity_id();
            let account = recon_rows::lock_account(tx, entity_id, spec.bank_account_id)
                .await?
                .ok_or_else(|| CommandError::not_found("bank_accounts", spec.bank_account_id))?;
            if account.status != "ACTIVE" {
                return Err(CommandError::forbidden("bank_account_not_active"));
            }
            if account.currency != spec.currency {
                return Err(CommandError::forbidden(
                    "currency_differs_from_bank_account",
                ));
            }
            let posted = post(
                tx,
                &inv,
                &Entry {
                    money_in: false,
                    book_id: spec.book_id,
                    funding_id: account.funding_account_id()?,
                    amount: spec.amount,
                    currency: &spec.currency,
                    date: spec.expense_date,
                    account_id: spec.account_id,
                    party_id: spec.vendor_party_id,
                    tax_code: spec.tax_code.as_deref(),
                    purchase: &spec.purchase,
                    memo: &spec.memo,
                    reference: spec.reference.as_deref(),
                    evidence_id: spec.evidence_id,
                    channel: PaymentChannel::Manual,
                },
            )
            .await?;
            let result = json!({
                "journal_id": posted.journal_id.to_string(),
                "journal_number": posted.journal_number,
                "header_id": text(posted.header_id),
                "payment_id": text(posted.payment_id),
            });
            let (result, bids, effects) = outcome(result, &produced(&posted), spec.book_id);
            Ok(uow::succeeded(result, bids, effects))
        })
    })
    .await
}

// ---------------------------------------------------------------------------
// previews (spec `expense-credit`, requirement 3)
// ---------------------------------------------------------------------------

/// Stand in for the text and the accounts a preview does not need.
const UNWRITTEN: &str = "Not saved yet";
const NO_BANK: Uuid = Uuid::nil();
const NO_ACCOUNT: Uuid = Uuid::from_u128(1);

/// An expense being filled in.
#[derive(Debug, Clone)]
pub struct ExpensePreview {
    pub expense_date: AccountingDate,
    pub currency: String,
    pub amount: Decimal,
    pub vendor_party_id: Option<Uuid>,
    pub tax_code: Option<String>,
    pub purchase: PurchaseFacts,
}

/// A bank line being categorised.
#[derive(Debug, Clone)]
pub struct LinePreview {
    pub bank_line_id: Uuid,
    pub party_id: Option<Uuid>,
    pub tax_code: Option<String>,
    pub purchase: PurchaseFacts,
    pub accounting_date: Option<AccountingDate>,
}

/// What saving `entry` would make and, for a purchase, how much of its tax would
/// be claimed, how much would go to cost, and why. Reads only.
async fn preview(
    tx: &DatabaseTransaction,
    ctx: &ResolvedExecutionContext,
    entry: &Entry<'_>,
) -> Result<Value, CommandError> {
    let Checked { party, as_document } = check(tx, ctx, entry).await?;
    let zero = format_money(&Decimal::ZERO);
    let amount = format_money(&entry.amount);
    let Some(party) = party.filter(|_| as_document) else {
        return Ok(json!({
            "makes": "JOURNAL", "currency": entry.currency, "amount": amount, "net": amount,
            "tax_code": null, "tax": zero, "self_assessed": zero, "components": [],
            "claimed": zero, "to_cost": zero, "cost": amount,
            "input_credit": null, "why": "NO_TAX",
        }));
    };
    let kind = document_kind(entry);
    let spec = document_line(entry, entry.memo);
    let line = unsaved::line(tx, ctx, kind, party.party_id, &entry.date, &spec).await?;
    ensure_total(entry.amount, line.calc.gross)?;
    Ok(describe(kind, entry.currency, &entry.amount, line))
}

/// A line that is not saved, in the words of every preview of one: its tax, and
/// for a purchase how much is claimed, how much goes to cost, and why.
pub fn describe(
    kind: DocumentKind,
    currency: &str,
    amount: &Decimal,
    line: unsaved::UnsavedLine,
) -> Value {
    let mut out = json!({
        "makes": kind.as_str(),
        "currency": currency,
        "amount": format_money(amount),
        "net": format_money(&line.calc.net),
        "tax_code": line.calc.tax_code,
        // What the supplier charged, and what the business assesses on itself
        // under reverse charge. One of them is always zero.
        "tax": format_money(&line.calc.tax),
        "self_assessed": format_money(&line.calc.self_assessed),
        "reverse_charge": line.calc.charge_basis == ChargeBasis::ReverseCharge,
        "components": line.calc.components.iter().map(|c| json!({
            "name": c.name, "rate": c.rate, "tax_amount": format_money(&c.tax_amount),
        })).collect::<Vec<_>>(),
    });
    if kind == DocumentKind::Bill {
        out["claimed"] = json!(format_money(&line.split.claimed));
        out["to_cost"] = json!(format_money(&line.split.to_cost));
        out["cost"] = json!(format_money(&(line.calc.net + line.split.to_cost)));
        out["why"] = json!(line.split.why);
        out["input_credit"] = json!(line.credit.map(|c| c.to_json()));
    }
    out
}

/// `purchases/preview_expense`: what recording this expense would do.
pub async fn preview_expense(
    tx: &DatabaseTransaction,
    ctx: &ResolvedExecutionContext,
    spec: &ExpensePreview,
) -> Result<Value, CommandError> {
    require(ctx, cap::PAYMENT_RECORD)?;
    let entry = Entry {
        money_in: false,
        book_id: NO_BANK,
        funding_id: NO_BANK,
        amount: spec.amount,
        currency: &spec.currency,
        date: spec.expense_date,
        account_id: NO_ACCOUNT,
        party_id: spec.vendor_party_id,
        tax_code: spec.tax_code.as_deref(),
        purchase: &spec.purchase,
        memo: UNWRITTEN,
        reference: None,
        evidence_id: None,
        channel: PaymentChannel::Manual,
    };
    preview(tx, ctx, &entry).await
}

/// `banking/preview_line`: what categorising this line would do.
pub async fn preview_line(
    tx: &DatabaseTransaction,
    ctx: &ResolvedExecutionContext,
    spec: &LinePreview,
) -> Result<Value, CommandError> {
    require(ctx, cap::BANK_MATCH)?;
    let line = recon_rows::fetch_bank_line(tx, ctx.entity_id(), spec.bank_line_id, false)
        .await?
        .ok_or_else(|| CommandError::not_found("bank_statement_lines", spec.bank_line_id))?;
    if line.recon_status != "QUEUED" {
        return Err(CommandError::forbidden(format!(
            "line_not_awaiting_review:{}",
            line.recon_status
        )));
    }
    let entry = Entry {
        money_in: line.direction == "CREDIT",
        book_id: NO_BANK,
        funding_id: NO_BANK,
        amount: line.amount,
        currency: &line.currency,
        date: spec.accounting_date.unwrap_or_else(|| line_date(&line)),
        account_id: NO_ACCOUNT,
        party_id: spec.party_id,
        tax_code: spec.tax_code.as_deref(),
        purchase: &spec.purchase,
        memo: UNWRITTEN,
        reference: None,
        evidence_id: None,
        channel: PaymentChannel::BankImport,
    };
    let mut out = preview(tx, ctx, &entry).await?;
    out["bank_line_id"] = json!(line.bank_line_id.to_string());
    out["accounting_date"] = json!(entry.date.to_db_string());
    Ok(out)
}

/// The credit a bank rule's outcome leads to, whatever the amount: worked out on
/// a sum of 100 dated today. `{makes, why, input_credit}`, or `{problem}` when a
/// line filed by it would be refused.
pub async fn preview_rule(
    tx: &DatabaseTransaction,
    ctx: &ResolvedExecutionContext,
    party_id: Option<Uuid>,
    tax_code: Option<&str>,
    purchase: &PurchaseFacts,
) -> Result<Value, CommandError> {
    let profile = context::get_entity_profile(tx, ctx.entity_id())
        .await
        .map_err(CommandError::from)?
        .ok_or_else(|| CommandError::dependency("entity_profile_missing"))?;
    let entry = Entry {
        money_in: false,
        book_id: NO_BANK,
        funding_id: NO_BANK,
        amount: Decimal::ONE_HUNDRED,
        currency: profile.functional_currency.as_str(),
        date: AccountingDate::from_naive(clock::today(tx, &ctx.entity_id()).await?),
        account_id: NO_ACCOUNT,
        party_id,
        tax_code,
        purchase,
        memo: UNWRITTEN,
        reference: None,
        evidence_id: None,
        channel: PaymentChannel::BankImport,
    };
    match preview(tx, ctx, &entry).await {
        Ok(found) => Ok(json!({
            "makes": found["makes"], "why": found["why"], "input_credit": found["input_credit"],
        })),
        Err(e) if matches!(e.code(), "FORBIDDEN" | "RESOURCE_NOT_FOUND") => {
            Ok(json!({ "problem": e.reason() }))
        }
        Err(e) => Err(e),
    }
}
