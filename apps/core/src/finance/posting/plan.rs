//! The `journal.post` payload surface: the caller-facing [`JournalPosting`]
//! input, its canonical JSON form (the bytes the receipt's payload digest
//! binds), and the validated [`PostingPlan`] the handler executes (§6.6).
//!
//! Validation is exact — amounts parse through [`Money`] (scale ≤4,
//! magnitude < 1e24, never float), every line resolves to exactly one
//! non-negative side in the book's functional currency, and the totals must
//! balance exactly. A plan that fails validation rejects *before* any
//! write.

use rust_decimal::Decimal;
use uuid::Uuid;

use crate::finance::authorization::{ClaimBinding, ResolvedExecutionContext};
use crate::finance::commands::{digest, SourceRef};
use crate::finance::context::{AccountingDate, CurrencyCode, Money};

use super::error::PostingError;

/// Bound on the journal description stored on the header.
pub const MAX_DESCRIPTION_LEN: usize = 2000;
/// Bound on `account_number` (the chart's `VARCHAR(31)` column).
pub const MAX_ACCOUNT_NUMBER_LEN: usize = 31;
/// Bound on journal line count — a `journal.post` is one bounded batch.
pub const MAX_LINES: usize = 500;

/// One posting line as the caller supplies it: amounts are Monetary_Strings
/// rendered at ≤4 fractional digits; `currency` defaults to the book's
/// functional currency when absent.
#[derive(Debug, Clone)]
pub struct PostingLine {
    pub account_number: String,
    pub debit: String,
    pub credit: String,
    pub currency: Option<String>,
    pub dimension_set_id: Option<Uuid>,
    /// Verbatim `tax` object forwarded into the event payload AND landed
    /// on the line's `book_journal_lines.tax_snapshot` — the canonical
    /// tax attribution the tax report reads. When present it must be an
    /// object with a non-empty `code`.
    pub tax: Option<serde_json::Value>,
}

/// The caller-facing input for [`super::service::post_journal`].
#[derive(Debug, Clone)]
pub struct JournalPosting {
    /// The command's idempotency key — same UI retry = same key.
    pub idempotency_key: String,
    /// Target book; `None` resolves through the context's bound book.
    pub book_id: Option<Uuid>,
    pub accounting_date: AccountingDate,
    pub description: String,
    pub lines: Vec<PostingLine>,
    pub source_refs: Vec<SourceRef>,
    pub correlation_id: Option<String>,
    pub causation_id: Option<String>,
    /// P05 claim the execution consumes (`None` = non-claim operation).
    pub claim_id: Option<Uuid>,
}

impl JournalPosting {
    /// The canonical payload carried on the envelope — the bytes the
    /// receipt's digest binds. UUIDs render as strings so decode is a pure
    /// round-trip.
    pub fn to_payload(&self, book_id: Uuid) -> serde_json::Value {
        serde_json::json!({
            "book_id": book_id.to_string(),
            "accounting_date": self.accounting_date.to_db_string(),
            "description": self.description,
            "lines": self.lines.iter().map(|l| {
                let mut line = serde_json::json!({
                    "account_number": l.account_number,
                    "debit": l.debit,
                    "credit": l.credit,
                });
                if let Some(c) = &l.currency {
                    line["currency"] = serde_json::json!(c);
                }
                if let Some(d) = &l.dimension_set_id {
                    line["dimension_set_id"] = serde_json::json!(d.to_string());
                }
                if let Some(t) = &l.tax {
                    line["tax"] = t.clone();
                }
                line
            }).collect::<Vec<_>>(),
        })
    }

    /// The claim binding the caller mints before submitting (LM-PAR-02):
    /// `journal.post` is claim-required by server policy, so the caller
    /// mints against the exact `(action, payload_digest, book, command)`
    /// the envelope will carry. The digest here is byte-identical to
    /// `CommandEnvelope::payload_digest()` for the envelope
    /// `post_journal` builds — target/approval/policy are all `None` on
    /// that envelope, `source_refs` render as `{kind,id,version}`.
    pub fn claim_binding(&self, ctx: &ResolvedExecutionContext, book_id: Uuid) -> ClaimBinding {
        let source_refs = serde_json::Value::Array(
            self.source_refs
                .iter()
                .map(|r| {
                    serde_json::json!({
                        "kind": r.kind,
                        "id": r.id,
                        "version": r.version,
                    })
                })
                .collect(),
        );
        let payload = self.to_payload(book_id);
        let payload_digest = digest::payload_digest(&digest::PayloadView {
            command_type: super::service::JOURNAL_POST,
            contract_version: 1,
            entity_id: &ctx.entity_id(),
            book_id: Some(&book_id),
            target: None,
            source_refs: &source_refs,
            approval_id: None,
            policy_revision: None,
            payload: &payload,
        });
        let mut binding = ClaimBinding::new(super::service::JOURNAL_POST, payload_digest.clone());
        binding.book_id = Some(book_id);
        binding.command_id = Some(digest::command_identity(
            &ctx.tenant_id(),
            super::service::JOURNAL_POST,
            &self.idempotency_key,
            &payload_digest,
        ));
        binding
    }
}

/// One validated plan line — parsed amounts, resolved currency.
#[derive(Debug, Clone)]
pub struct PlanLine {
    /// Position inside the journal — the stored `ordinal`.
    pub ordinal: usize,
    pub account_number: String,
    pub debit: Money,
    pub credit: Money,
    pub currency: CurrencyCode,
    pub dimension_set_id: Option<Uuid>,
    pub tax: Option<serde_json::Value>,
}

/// A fully validated posting (§6.6) — decode output carries no raw strings.
#[derive(Debug, Clone)]
pub struct PostingPlan {
    pub book_id: Uuid,
    pub accounting_date: AccountingDate,
    pub description: String,
    pub lines: Vec<PlanLine>,
    /// Exact totals — the balance proof (equal by construction).
    pub total_debits: Decimal,
    pub total_credits: Decimal,
}

fn get_str<'a>(obj: &'a serde_json::Map<String, serde_json::Value>, key: &str) -> Option<&'a str> {
    obj.get(key).and_then(|v| v.as_str())
}

/// Decode + validate the envelope payload into a [`PostingPlan`].
///
/// `functional` is the entity's functional currency: a line's explicit
/// `currency` must equal it (a different well-formed code requires
/// conversion provenance — `RATE_REQUIRED`, gated until E01).
pub fn decode(
    payload: &serde_json::Value,
    functional: &CurrencyCode,
) -> Result<PostingPlan, PostingError> {
    let obj = payload
        .as_object()
        .ok_or_else(|| PostingError::unbalanced("payload_not_object"))?;

    let book_id = Uuid::parse_str(get_str(obj, "book_id").unwrap_or(""))
        .map_err(|_| PostingError::unbalanced("book_id_malformed"))?;

    let accounting_date = AccountingDate::parse(get_str(obj, "accounting_date").unwrap_or(""))
        .map_err(|_| PostingError::unbalanced("accounting_date_malformed"))?;

    let description = get_str(obj, "description").unwrap_or("").to_string();
    if description.len() > MAX_DESCRIPTION_LEN {
        return Err(PostingError::unbalanced("description_bound"));
    }

    let raw_lines = obj
        .get("lines")
        .and_then(|v| v.as_array())
        .ok_or_else(|| PostingError::unbalanced("lines_not_array"))?;
    if raw_lines.is_empty() || raw_lines.len() > MAX_LINES {
        return Err(PostingError::unbalanced("lines_bound"));
    }

    let mut lines = Vec::with_capacity(raw_lines.len());
    let mut total_debits = Decimal::ZERO;
    let mut total_credits = Decimal::ZERO;
    for (ordinal, raw) in raw_lines.iter().enumerate() {
        let line = raw
            .as_object()
            .ok_or_else(|| PostingError::unbalanced(format!("line:{ordinal}:not_object")))?;

        let account_number = get_str(line, "account_number")
            .unwrap_or("")
            .trim()
            .to_string();
        if account_number.is_empty() || account_number.len() > MAX_ACCOUNT_NUMBER_LEN {
            return Err(PostingError::unbalanced(format!(
                "line:{ordinal}:account_number_bound"
            )));
        }

        // Line currency: explicit or functional default. Malformed →
        // INVALID_CURRENCY; well-formed ≠ functional → RATE_REQUIRED.
        let currency = match get_str(line, "currency") {
            Some(raw) => {
                let code = CurrencyCode::parse(raw).map_err(|e| {
                    PostingError::invalid_currency(format!("line:{ordinal}:{}", e.reason()))
                })?;
                if code != *functional {
                    return Err(PostingError::rate_required(format!(
                        "line:{ordinal}:currency_mismatch:{}",
                        code.as_str()
                    )));
                }
                code
            }
            None => *functional,
        };

        let debit = Money::parse(get_str(line, "debit").unwrap_or("0"), currency)
            .map_err(PostingError::from)?;
        let credit = Money::parse(get_str(line, "credit").unwrap_or("0"), currency)
            .map_err(PostingError::from)?;
        if debit.is_negative() || credit.is_negative() {
            return Err(PostingError::unbalanced(format!(
                "line:{ordinal}:negative_amount"
            )));
        }
        if !debit.is_zero() && !credit.is_zero() {
            return Err(PostingError::unbalanced(format!(
                "line:{ordinal}:both_sides_nonzero"
            )));
        }

        let dimension_set_id = match get_str(line, "dimension_set_id") {
            Some(raw) => Some(Uuid::parse_str(raw).map_err(|_| {
                PostingError::unbalanced(format!("line:{ordinal}:dimension_set_malformed"))
            })?),
            None => None,
        };

        let tax = match line.get("tax") {
            Some(t) if !t.is_null() => {
                if !t.is_object() {
                    return Err(PostingError::unbalanced(format!(
                        "line:{ordinal}:tax_shape"
                    )));
                }
                match t.get("code").and_then(|c| c.as_str()) {
                    Some(code) if !code.trim().is_empty() => {}
                    _ => {
                        return Err(PostingError::unbalanced(format!(
                            "line:{ordinal}:tax_code_required"
                        )))
                    }
                }
                Some(t.clone())
            }
            _ => None,
        };

        total_debits = total_debits
            .checked_add(debit.amount())
            .ok_or_else(|| PostingError::unbalanced("totals_overflow"))?;
        total_credits = total_credits
            .checked_add(credit.amount())
            .ok_or_else(|| PostingError::unbalanced("totals_overflow"))?;

        lines.push(PlanLine {
            ordinal,
            account_number,
            debit,
            credit,
            currency,
            dimension_set_id,
            tax,
        });
    }

    if total_debits != total_credits {
        return Err(PostingError::unbalanced(format!(
            "posting_unbalanced:{total_debits}:{total_credits}"
        )));
    }

    Ok(PostingPlan {
        book_id,
        accounting_date,
        description,
        lines,
        total_debits,
        total_credits,
    })
}
