//! The issue-time posting adapter: builds the deterministic
//! `journal.post` plan from the shared calculator output and commits it
//! through the posting bridge (`crate::finance::posting::bridge::run`)
//! inside the issue transaction. No ledger table is touched directly —
//! the bridge owns accounts resolution, dimension checks, period
//! guards, and the `ledger::command::commit` call.

use std::collections::BTreeMap;

use rust_decimal::Decimal;
use sea_orm::{ConnectionTrait, DatabaseTransaction};
use serde_json::Value;
use uuid::Uuid;

use crate::finance::commands::envelope::{CommandEnvelope, PostingScope};
use crate::finance::commands::uow::Invocation;
use crate::finance::commercial::master_data::account_roles;
use crate::finance::commercial::master_data::types::AccountRole;
use crate::finance::posting;
use crate::render::format_money;

use super::calc::CalculatedDocument;
use super::error::DocumentError;
use super::rowutil as ru;
use super::types::*;

/// Resolve `chart_of_accounts.account_number` by id (the plan speaks in
/// account numbers — the bridge re-resolves them into account ids).
async fn account_number_of(
    tx: &DatabaseTransaction,
    account_id: &Uuid,
) -> Result<String, DocumentError> {
    let row = tx
        .query_one(ru::stmt(
            "SELECT account_number FROM chart_of_accounts WHERE id = $1::uuid",
            vec![account_id.to_string().into()],
        ))
        .await
        .map_err(DocumentError::storage)?;
    let row =
        row.ok_or_else(|| DocumentError::dependency(format!("account_missing:{account_id}")))?;
    ru::req_str(&row, "account_number")
}

/// A resolved role → account number (fail-closed on unmapped roles).
async fn role_account_number(
    tx: &DatabaseTransaction,
    book_id: &Uuid,
    role: AccountRole,
    currency: &str,
) -> Result<String, DocumentError> {
    let id = account_roles::resolve_account(tx, *book_id, role, Some(currency))
        .await
        .map_err(|e| DocumentError::dependency(format!("{}:{}", e.code(), e.reason())))?
        .ok_or_else(|| {
            DocumentError::dependency(format!("role_unmapped:{}:{}", role.as_str(), currency))
        })?;
    account_number_of(tx, &id).await
}

/// Resolve one line's target account: explicit `account_id` wins, else
/// the book's default role mapping for the document's side.
pub async fn resolve_line_account_number(
    tx: &DatabaseTransaction,
    book_id: &Uuid,
    line: &DocumentLine,
    side: DocumentSide,
    currency: &str,
) -> Result<String, DocumentError> {
    if let Some(id) = line.account_id {
        return account_number_of(tx, &id).await;
    }
    let role = match side {
        DocumentSide::Receivable => AccountRole::RevenueDefault,
        DocumentSide::Payable => AccountRole::ExpenseDefault,
    };
    role_account_number(tx, book_id, role, currency).await
}

/// The journal's counterpart-control account (AR_CONTROL for the
/// receivable side, AP_CONTROL for payable).
pub async fn control_account_number(
    tx: &DatabaseTransaction,
    book_id: &Uuid,
    side: DocumentSide,
    currency: &str,
) -> Result<String, DocumentError> {
    let role = match side {
        DocumentSide::Receivable => AccountRole::ArControl,
        DocumentSide::Payable => AccountRole::ApControl,
    };
    role_account_number(tx, book_id, role, currency).await
}

fn journal_line(account_number: &str, debit: &Decimal, credit: &Decimal) -> Value {
    serde_json::json!({
        "account_number": account_number,
        "debit": format_money(debit),
        "credit": format_money(credit),
    })
}

fn tax_line_meta(
    direction: &str,
    code: &str,
    component: &str,
    base_amount: &Decimal,
    line_seq: i32,
    jurisdiction: Option<&str>,
    registration_id: Option<&str>,
) -> Value {
    let mut meta = serde_json::json!({
        "code": code,
        "component": component,
        "direction": direction,
        "base_amount": format_money(base_amount),
        "line_seq": line_seq,
    });
    if let Some(j) = jurisdiction {
        meta["jurisdiction"] = j.into();
    }
    if let Some(r) = registration_id {
        meta["registration_id"] = r.into();
    }
    meta
}

/// Build the `journal.post` line set for a posting document.
///
/// Per-kind layout (§10.5):
/// - `INVOICE`: DR AR control (gross); CR per-account net (revenue);
///   CR per (line, component) tax on the component's account, OUTPUT meta.
/// - `CREDIT_NOTE`: mirror — CR AR control; DR revenue nets; DR tax
///   components (OUTPUT).
/// - `BILL`: DR per-account net (expense); DR per (line, component) tax,
///   INPUT meta; CR AP control (gross).
/// - `DEBIT_NOTE`: mirror — DR AP control; CR expense nets; CR tax
///   components (INPUT).
///
/// A zero tax/gross is still represented: a document with no tax
/// produces no tax lines; an all-zero gross produces a 0.0000 control
/// line (balanced, still a real journal).
pub async fn build_issue_plan(
    tx: &DatabaseTransaction,
    book_id: &Uuid,
    kind: DocumentKind,
    calc: &CalculatedDocument,
    lines: &[DocumentLine],
    currency: &str,
) -> Result<Vec<Value>, DocumentError> {
    debug_assert_eq!(calc.lines.len(), lines.len());
    let side = kind.side();
    let control = control_account_number(tx, book_id, side, currency).await?;
    let forward = matches!(kind, DocumentKind::Invoice | DocumentKind::Bill);
    let tax_direction = match side {
        DocumentSide::Receivable => "OUTPUT",
        DocumentSide::Payable => "INPUT",
    };
    let tax_fallback_role = match side {
        DocumentSide::Receivable => AccountRole::TaxPayable,
        DocumentSide::Payable => AccountRole::TaxReceivable,
    };

    // Net amounts grouped per (account, dimension set) — merging across
    // dimension sets would post dimensionless journals and lose the
    // reporting axis (revenue/expense side, sorted for determinism).
    let mut nets: BTreeMap<(String, Option<Uuid>), Decimal> = BTreeMap::new();
    for (cl, dl) in calc.lines.iter().zip(lines.iter()) {
        let account = resolve_line_account_number(tx, book_id, dl, side, currency).await?;
        let entry = nets
            .entry((account, dl.dimension_set_id))
            .or_insert(Decimal::ZERO);
        *entry += cl.net;
    }

    let mut plan: Vec<Value> = Vec::new();

    // Control side (single line at document gross).
    let (ctrl_dr, ctrl_cr) = if forward {
        match side {
            DocumentSide::Receivable => (calc.gross_total, Decimal::ZERO),
            DocumentSide::Payable => (Decimal::ZERO, calc.gross_total),
        }
    } else {
        match side {
            DocumentSide::Receivable => (Decimal::ZERO, calc.gross_total),
            DocumentSide::Payable => (calc.gross_total, Decimal::ZERO),
        }
    };
    plan.push(journal_line(&control, &ctrl_dr, &ctrl_cr));

    // Net-side lines grouped by (account, dimension set).
    for ((account, dimension_set_id), net) in &nets {
        let (dr, cr) = if forward {
            match side {
                DocumentSide::Receivable => (Decimal::ZERO, *net),
                DocumentSide::Payable => (*net, Decimal::ZERO),
            }
        } else {
            match side {
                DocumentSide::Receivable => (*net, Decimal::ZERO),
                DocumentSide::Payable => (Decimal::ZERO, *net),
            }
        };
        let mut line = journal_line(account, &dr, &cr);
        if let Some(dim) = dimension_set_id {
            line["dimension_set_id"] = dim.to_string().into();
        }
        plan.push(line);
    }

    // One tax line per (document line, component) — `line_seq` ties the
    // posting back to the taxed document line (projections persist it as
    // `taxed_line_seq`).
    for (cl, dl) in calc.lines.iter().zip(lines.iter()) {
        let tax_code = dl.tax_code.clone().unwrap_or_default();
        for comp in &cl.components {
            let account = if comp.account_number.is_empty() {
                role_account_number(tx, book_id, tax_fallback_role, currency).await?
            } else {
                comp.account_number.clone()
            };
            let (dr, cr) = if forward {
                match side {
                    DocumentSide::Receivable => (Decimal::ZERO, comp.tax_amount),
                    DocumentSide::Payable => (comp.tax_amount, Decimal::ZERO),
                }
            } else {
                match side {
                    DocumentSide::Receivable => (comp.tax_amount, Decimal::ZERO),
                    DocumentSide::Payable => (Decimal::ZERO, comp.tax_amount),
                }
            };
            let mut line = journal_line(&account, &dr, &cr);
            if let Some(dim) = dl.dimension_set_id {
                line["dimension_set_id"] = dim.to_string().into();
            }
            line["currency"] = currency.into();
            // `net` is the exclusive taxable base — for inclusive codes
            // `tax_base` still carries the tax-inclusive amount, which
            // would overstate the base on taxable-base reports.
            line["tax"] = tax_line_meta(
                tax_direction,
                &tax_code,
                &comp.name,
                &cl.net,
                dl.ordinal,
                None,
                None,
            );
            plan.push(line);
        }
    }
    Ok(plan)
}

/// Load the issued journal's lines to mirror them for a void — the
/// reversal replays the original posting with debit/credit swapped,
/// preserving every account/tax attribution.
pub async fn load_journal_mirror(
    tx: &DatabaseTransaction,
    journal_id: &Uuid,
) -> Result<Vec<Value>, DocumentError> {
    let rows = tx
        .query_all(ru::stmt(
            "SELECT account_number, debit_amount::text, credit_amount::text, \
                    currency::text, tax_snapshot::text \
             FROM book_journal_lines WHERE journal_id = $1::uuid \
             ORDER BY ordinal",
            vec![journal_id.to_string().into()],
        ))
        .await
        .map_err(DocumentError::storage)?;
    let mut out = Vec::with_capacity(rows.len());
    for r in &rows {
        let dr: Decimal = ru::req_str(r, "debit_amount")?
            .parse()
            .map_err(|_| DocumentError::dependency("mirror_debit_decode"))?;
        let cr: Decimal = ru::req_str(r, "credit_amount")?
            .parse()
            .map_err(|_| DocumentError::dependency("mirror_credit_decode"))?;
        let mut line = journal_line(&ru::req_str(r, "account_number")?, &cr, &dr);
        if let Some(cur) = ru::opt_str(r, "currency")? {
            line["currency"] = cur.into();
        }
        if let Some(tax) = ru::opt_json(r, "tax_snapshot")? {
            line["tax"] = tax;
        }
        out.push(line);
    }
    Ok(out)
}

/// Commit a `journal.post` through the posting bridge inside the caller's
/// transaction. The synthetic envelope carries this command's
/// `command_id` so journal/event ids derive deterministically from the
/// issuing/voiding command (replay names the same rows).
pub async fn commit_journal(
    tx: &DatabaseTransaction,
    inv: &Invocation,
    book_id: Uuid,
    accounting_date: &crate::finance::context::AccountingDate,
    description: &str,
    lines: Vec<Value>,
    journal_key: &str,
) -> Result<(Uuid, String), DocumentError> {
    let payload = serde_json::json!({
        "book_id": book_id.to_string(),
        "accounting_date": accounting_date.to_db_string(),
        "description": description,
        "lines": lines,
    });
    let envelope = CommandEnvelope {
        command_type: posting::JOURNAL_POST.to_string(),
        contract_version: 1,
        idempotency_key: format!("{}#{journal_key}", inv.envelope.idempotency_key),
        entity_id: inv.envelope.entity_id,
        book_id: Some(book_id),
        target: None,
        payload,
        source_refs: inv.envelope.source_refs.clone(),
        correlation_id: inv.envelope.correlation_id.clone(),
        causation_id: Some(inv.command_id.to_string()),
        approval_id: None,
        policy_revision: None,
        claim_id: None,
        posting: Some(PostingScope {
            accounting_date: *accounting_date,
            book_ids: vec![book_id],
        }),
    };
    let digest = envelope.payload_digest();
    // A document command can commit several journal legs in one
    // transaction (cancel_replace voids + reissues) — each leg gets its
    // own deterministic journal-command identity so every derived row
    // id (journal, lines, ledger event) stays collision-free while a
    // replay still names the same rows.
    let journal_command_id = crate::finance::commands::digest::command_identity(
        &inv.context.tenant_id(),
        posting::JOURNAL_POST,
        &envelope.idempotency_key,
        &digest,
    );
    let journal_inv = Invocation {
        context: inv.context.clone(),
        envelope,
        command_id: journal_command_id,
        payload_digest: digest,
        claim: None,
    };
    let outcome = posting::bridge::run(tx, journal_inv)
        .await
        .map_err(DocumentError::from)?;
    let journal_id = crate::finance::commands::digest::effect_identity(
        &journal_command_id,
        posting::BOOK_JOURNAL_EFFECT_KEY,
    );
    let journal_number = outcome
        .result
        .get("journal_number")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string();
    Ok((journal_id, journal_number))
}
