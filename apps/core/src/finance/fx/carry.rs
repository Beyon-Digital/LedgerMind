//! Functional carrying — an open item's functional basis is DERIVED,
//! never materialized:
//!
//! ```text
//! carry(item) = Σ conversions.item_carry_delta   (ISSUE +, SETTLE −, REVERT +)
//!             + Σ fx_revaluation_lines.adjustment where the run is POSTED
//! ```
//!
//! Both sides are append-only/versioned — a revaluation reversal drops its
//! lines out of carry automatically, and a reversed settlement restores it
//! via a REVERT leg. Nothing ever rewrites a posted row.
//!
//! Settlement clearing is proportional (`carry × allocated / open`) under
//! the locked HALF_EVEN policy; when the allocation clears the item's whole
//! open amount the ENTIRE remaining carry clears — the deterministic
//! residual absorption the handoff mandates (no dust, no last-cent item).

use rust_decimal::{Decimal, RoundingStrategy};
use sea_orm::DatabaseTransaction;
use uuid::Uuid;

use crate::finance::commands::uow::Invocation;
use crate::finance::context::values::{CurrencyCode, Money, RoundingMode};
use crate::finance::context::AccountingDate;

use super::digest;
use super::error::FxError;
use super::rows;
use super::types::*;

/// `MONEY_SCALE` — the 4dp stored scale (same constant the money type
/// rounds at).
const MONEY_SCALE: u32 = 4;

/// An open item's current functional carrying (transaction-currency
/// items only — the caller gates on `currency != functional`).
///
/// `RATE_REQUIRED` when the item carries no ISSUE conversion at all: a
/// non-functional open item with no bound issue rate was never priced —
/// settling or revaluing it must not guess.
pub async fn current(tx: &DatabaseTransaction, open_item_id: &Uuid) -> Result<Decimal, FxError> {
    let from_conversions = rows::item_carry_from_conversions(tx, open_item_id).await?;
    let from_reval = rows::item_revaluation_adjustments(tx, open_item_id).await?;
    let carry = from_conversions + from_reval;
    Ok(carry)
}

/// Whether the item carries an ISSUE conversion (was priced at issue).
pub async fn has_issue_conversion(
    tx: &DatabaseTransaction,
    open_item_id: &Uuid,
) -> Result<bool, FxError> {
    let conversions =
        rows::list_conversions_for_subject(tx, SubjectKind::OpenItem.as_str(), open_item_id)
            .await?;
    Ok(conversions
        .iter()
        .any(|c| c.purpose == ConversionPurpose::Issue))
}

/// Proportional clear: `carry × amount / open` rounded HALF_EVEN to 4dp.
/// `amount >= open` (a full close) clears the ENTIRE carry — the
/// deterministic residual absorption (never leaves dust).
///
/// The division runs before the multiply so the operand magnitudes stay
/// inside `Decimal`'s ~96-bit mantissa for every representable
/// carry/open pair; the ratio path is exact whenever `amount` divides
/// `open` finitely, and the final-close shortcut makes the terminal
/// leg's absorbed residual exact regardless.
pub fn proportional_clear(carry: Decimal, amount: Decimal, open: Decimal) -> Decimal {
    if amount >= open || open.is_zero() {
        return carry;
    }
    // ratio ≤ 1 in this branch — `amount < open` and both > 0.
    let ratio = amount.checked_div(open).unwrap_or(Decimal::ZERO);
    let exact = carry.checked_mul(ratio).unwrap_or(carry);
    exact.round_dp_with_strategy(MONEY_SCALE, RoundingStrategy::MidpointNearestEven)
}

/// Convert one transaction-currency amount to functional at the bound
/// rate — `Money::convert` already carries HALF_EVEN + the exact
/// residual (precision-and-rounding.md's conversion-record shape).
pub fn convert_at(
    amount: Decimal,
    transaction: &CurrencyCode,
    bound: &BoundRate,
) -> Result<crate::finance::context::values::CurrencyConversion, FxError> {
    let money = Money::new(amount, *transaction)
        .map_err(|e| FxError::forbidden(format!("amount:{e:?}")))?;
    money
        .convert(&bound.rate)
        .map_err(|e| FxError::forbidden(format!("convert:{e:?}")))
}

/// Write one conversion leg — append-only, deterministic id per
/// (command, slot).
#[allow(clippy::too_many_arguments)]
pub async fn record(
    tx: &DatabaseTransaction,
    inv: &Invocation,
    book_id: &Uuid,
    slot: &str,
    purpose: ConversionPurpose,
    bound: &BoundRate,
    source_amount: Decimal,
    source_currency: &CurrencyCode,
    conversion: &crate::finance::context::values::CurrencyConversion,
    item_carry_delta: Decimal,
    advance_delta: Decimal,
    recognized: Decimal,
    value_date: &AccountingDate,
    subject_kind: SubjectKind,
    subject_id: Uuid,
    journal_id: Option<Uuid>,
    detail: serde_json::Value,
) -> Result<Uuid, FxError> {
    let conversion_id = digest::conversion_identity(&inv.command_id, slot);
    rows::insert_conversion(
        tx,
        &Conversion {
            conversion_id,
            entity_id: inv.context.entity_id(),
            book_id: *book_id,
            purpose,
            rate_version_id: bound.rate_version_id,
            rate_id: bound.rate_id,
            direction: bound.direction,
            source_currency: source_currency.as_str().to_string(),
            source_amount,
            functional_currency: conversion.functional_currency.as_str().to_string(),
            functional_amount: conversion.functional_amount,
            item_carry_delta,
            advance_delta,
            recognized,
            rounding_mode: RoundingMode::HalfEven.as_str().to_string(),
            rounding_residual: conversion.rounding_residual,
            value_date: *value_date,
            subject_kind,
            subject_id,
            journal_id,
            command_id: inv.command_id,
            created_at: None,
            detail,
        },
    )
    .await?;
    Ok(conversion_id)
}

/// The ISSUE leg — records the bound conversion that established an open
/// item's functional carrying. Called by the wired document-issue path
/// (registration §4) and by tests composing the same steps. `subject` is
/// the open item id; the document id travels on `detail` for audit.
#[allow(clippy::too_many_arguments)]
pub async fn bind_issue(
    tx: &DatabaseTransaction,
    inv: &Invocation,
    book_id: &Uuid,
    bound: &BoundRate,
    document: &super::issue::DocumentConversion,
    open_item_id: &Uuid,
    header_id: &Uuid,
    accounting_date: &AccountingDate,
) -> Result<Uuid, FxError> {
    let source_currency = document.source_currency;
    record(
        tx,
        inv,
        book_id,
        "issue:0",
        ConversionPurpose::Issue,
        bound,
        document.source_gross,
        &source_currency,
        &document.gross_conversion,
        document.functional_gross,
        Decimal::ZERO,
        Decimal::ZERO,
        accounting_date,
        SubjectKind::OpenItem,
        *open_item_id,
        Some(document.journal_id),
        serde_json::json!({
            "header_id": header_id.to_string(),
            "line_legs": document.line_legs,
        }),
    )
    .await
}
