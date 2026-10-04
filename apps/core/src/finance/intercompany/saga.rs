//! Saga mechanics shared by commands and the inbox transport: the intent
//! digest both planes hash, the outbox payload vocabulary, the journal-plan
//! build (role resolution + functional conversion through E01's bound
//! rates), and the compensation mirror.
//!
//! Every cross-plane value is derived ONLY from material both sides agree
//! on — `correlation_id`, the two entity/tenant ids, the transaction
//! currency/amount/date, and the two `SideTreatment`s. A counterpart never
//! learns the origin's chart — roles re-resolve on each side's own book.

use rust_decimal::Decimal;
use sea_orm::{ConnectionTrait, DatabaseTransaction};
use serde_json::json;
use uuid::Uuid;

use crate::finance::commands::digest::{canonical_json, sha256_hex};
use crate::finance::context::{CurrencyCode, Money};
use crate::finance::fx;
use crate::render::format_money;

use super::error::IcError;
use super::rowutil as ru;
use super::types::*;

// ---------------------------------------------------------------------------
// The intent digest — identical bytes on both planes.
// ---------------------------------------------------------------------------

pub(crate) fn treatment_json(t: &SideTreatment) -> serde_json::Value {
    json!({
        "debit_role": t.debit_role,
        "credit_role": t.credit_role,
        "rate_version_id": t.rate_version_id.map(|u| u.to_string()),
    })
}

/// The intent's canonical material — hashed identically on both planes so
/// a replayed delivery provably names the same operation, and the bound
/// counterpart approval covers exactly this intent.
pub fn intent_material(origin_entity: &Uuid, spec: &PrepareSpec) -> serde_json::Value {
    json!({
        "contract_version": CONTRACT_V1,
        "correlation_id": spec.correlation_id,
        "operation_kind": OperationKind::Transfer.as_str(),
        "origin_entity_id": origin_entity.to_string(),
        "counterpart_entity_id": spec.counterpart_entity_id.to_string(),
        "transaction_currency": spec.transaction_currency,
        "transaction_amount": format_money(&spec.transaction_amount),
        "accounting_date": spec.accounting_date.to_db_string(),
        "side_a": treatment_json(&spec.side_a),
        "side_b": treatment_json(&spec.side_b),
    })
}

/// `SHA-256` of the canonical intent material — the `intent_digest`
/// recorded on both rows and bound into the counterpart approval.
pub fn intent_digest_of(origin_entity: &Uuid, spec: &PrepareSpec) -> String {
    sha256_hex(&format!(
        "ledgermind/finance/intercompany/intent/v1\0{}",
        canonical_json(&intent_material(origin_entity, spec))
    ))
}

/// Re-hash an inbox-carried intent (fields decoded from the delivery
/// payload) and compare against the stored digest — tamper detection on
/// the receiving plane.
pub fn payload_intent_digest(payload: &serde_json::Value) -> Result<String, IcError> {
    Ok(sha256_hex(&format!(
        "ledgermind/finance/intercompany/intent/v1\0{}",
        canonical_json(&payload["intent"])
    )))
}

// ---------------------------------------------------------------------------
// Validation shared by prepare and the intent handler.
// ---------------------------------------------------------------------------

/// Vocabulary + intra-side structure checks, done identically on both
/// planes before any state write.
pub fn check_intent_material(origin_entity: &Uuid, spec: &PrepareSpec) -> Result<(), IcError> {
    if spec.correlation_id.is_empty() || spec.correlation_id.len() > 64 {
        return Err(IcError::forbidden("correlation_id_bound"));
    }
    if spec.counterpart_entity_id == *origin_entity {
        return Err(IcError::forbidden("counterpart_is_origin"));
    }
    CurrencyCode::parse(&spec.transaction_currency)
        .map_err(|e| IcError::forbidden(format!("transaction_currency:{}", e.reason())))?;
    if spec.transaction_amount <= Decimal::ZERO || spec.transaction_amount.scale() > 4 {
        return Err(IcError::forbidden("transaction_amount_bound"));
    }
    // The TRANSFER spine: the origin carries the receivable (due-from
    // debit), the counterpart carries the payable (due-to credit). A
    // caller asking for different role legs is building a different
    // operation — not this contract.
    if spec.side_a.debit_role != role::DUE_FROM {
        return Err(IcError::forbidden("side_a_debit_role_not_due_from"));
    }
    if spec.side_b.credit_role != role::DUE_TO {
        return Err(IcError::forbidden("side_b_credit_role_not_due_to"));
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// Event payloads — the durable vocabulary between planes.
// ---------------------------------------------------------------------------

/// Event `event_key` (and the inbox `external_event_id` on the receiver) —
/// the same string on both planes.
pub fn event_key(event: &str, correlation_id: &str) -> String {
    format!("{event}:{correlation_id}")
}

/// `origin` = the saga origin (always entity A) + `counterpart` = the
/// RECEIVER of this event (what `IcTransport` routes on). On A's row the
/// recorded counterpart is B; on B's row it is A — either way,
/// `row.counterpart_*` IS the receiver. The extra `origin_tenant` is
/// caller-supplied because the row does not store its own tenant.
fn skeleton(
    row: &IcOperation,
    event: &str,
    origin_entity: &Uuid,
    origin_tenant: &Uuid,
) -> serde_json::Value {
    json!({
        "event": event,
        "contract_version": CONTRACT_V1,
        "correlation_id": row.correlation_id,
        "operation_kind": row.operation_kind.as_str(),
        "intent_digest": row.intent_digest,
        "origin": { "entity_id": origin_entity.to_string(), "tenant_id": origin_tenant.to_string() },
        "counterpart": {
            "entity_id": row.counterpart_entity_id.to_string(),
            "tenant_id": row.counterpart_tenant_id.to_string(),
        },
    })
}

/// `ic.intent.v1` — the origin's committed intent carrying the full shared
/// material so the counterpart can build its own row + bound approval.
pub fn intent_payload(
    row: &IcOperation,
    origin_entity: &Uuid,
    origin_tenant: &Uuid,
    spec: &PrepareSpec,
) -> serde_json::Value {
    let mut p = skeleton(row, event::INTENT, origin_entity, origin_tenant);
    p["intent"] = intent_material(origin_entity, spec);
    p["origin"]["prepared_by"] = json!(row.prepared_by.to_string());
    p
}

/// `ic.committed.v1` — B→A: the counterpart's committed side.
pub fn committed_payload(
    row: &IcOperation,
    journal_id: &Uuid,
    journal_number: &str,
    functional_amount: &Decimal,
    functional_currency: &str,
    command_id: &Uuid,
) -> serde_json::Value {
    let mut p = skeleton(
        row,
        event::COMMITTED,
        &row.counterpart_entity_id, // B's counterpart IS the origin A
        &row.counterpart_tenant_id,
    );
    p["committed"] = json!({
        "journal_id": journal_id.to_string(),
        "journal_number": journal_number,
        "functional_amount": format_money(functional_amount),
        "functional_currency": functional_currency,
        "command_id": command_id.to_string(),
    });
    p
}

/// `ic.rejected.v1` — B→A: the counterpart's decided rejection.
pub fn rejected_payload(row: &IcOperation, approval_id: &Uuid, reason: &str) -> serde_json::Value {
    let mut p = skeleton(
        row,
        event::REJECTED,
        &row.counterpart_entity_id,
        &row.counterpart_tenant_id,
    );
    p["rejection"] = json!({
        "approval_id": approval_id.to_string(),
        "reason": reason,
    });
    p
}

/// `ic.reconciled.v1` — A→B: the group reconciled durably.
pub fn reconciled_payload(
    row: &IcOperation,
    origin_tenant: &Uuid,
    counterpart_journal: &Uuid,
) -> serde_json::Value {
    let mut p = skeleton(row, event::RECONCILED, &row.entity_id, origin_tenant);
    p["reconciliation"] = json!({
        "counterpart_journal_id": counterpart_journal.to_string(),
    });
    p
}

/// `ic.compensated.v1` — A→B: the unwind fact.
pub fn compensated_payload(
    row: &IcOperation,
    origin_tenant: &Uuid,
    compensation_journal: &Uuid,
) -> serde_json::Value {
    let mut p = skeleton(row, event::COMPENSATED, &row.entity_id, origin_tenant);
    p["compensation"] = json!({
        "journal_id": compensation_journal.to_string(),
    });
    p
}

// ---------------------------------------------------------------------------
// Journal plans — resolve roles on THIS side's book + functional conversion.
// ---------------------------------------------------------------------------

/// What building one side's journal legs discovered — the functional
/// amount, the conversion provenance (None = identity pair), and the two
/// journal lines.
pub struct SidePlan {
    pub lines: Vec<serde_json::Value>,
    /// Functional-currency amount the legs carry.
    pub functional_amount: Decimal,
    /// `detail.conversion` material — populated when the transaction
    /// currency differs from this side's functional currency.
    pub conversion: Option<serde_json::Value>,
}

/// Build the two journal legs for one side of a TRANSFER:
/// `Dr <debit_role>` / `Cr <credit_role>` in this side's FUNCTIONAL
/// currency. Roles resolve through `account_role_mappings` on this side's
/// book; a transaction currency ≠ functional goes through E01's bound
/// rate (`RATE_REQUIRED`, never a 1:1 fallback).
#[allow(clippy::too_many_arguments)]
pub async fn side_plan(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    book_id: &Uuid,
    functional: &CurrencyCode,
    transaction_currency: &CurrencyCode,
    transaction_amount: &Decimal,
    accounting_date: &crate::finance::context::AccountingDate,
    treatment: &SideTreatment,
) -> Result<SidePlan, IcError> {
    let debit_account = fx::rows::resolve_role_account(
        tx,
        book_id,
        &treatment.debit_role,
        Some(functional.as_str()),
    )
    .await?
    .ok_or_else(|| IcError::feature_unavailable(&treatment.debit_role))?;
    let credit_account = fx::rows::resolve_role_account(
        tx,
        book_id,
        &treatment.credit_role,
        Some(functional.as_str()),
    )
    .await?
    .ok_or_else(|| IcError::feature_unavailable(&treatment.credit_role))?;

    let (functional_amount, conversion) = if transaction_currency == functional {
        (*transaction_amount, None)
    } else {
        let bound = fx::rates::require_bound(
            tx,
            entity_id,
            transaction_currency,
            functional,
            treatment.rate_version_id,
            accounting_date,
        )
        .await?;
        let money =
            Money::new(*transaction_amount, *transaction_currency).map_err(IcError::from)?;
        let conv = money.convert(&bound.rate).map_err(IcError::from)?;
        (
            conv.functional_amount,
            Some(json!({
                "rate_version_id": bound.rate_version_id.to_string(),
                "rate_id": bound.rate_id.to_string(),
                "rate": bound.rate.value().to_string(),
                "direction": match bound.direction {
                    crate::finance::context::values::ConversionDirection::BaseToQuote => {
                        "BASE_TO_QUOTE"
                    }
                    crate::finance::context::values::ConversionDirection::QuoteToBase => {
                        "QUOTE_TO_BASE"
                    }
                },
                "source_amount": format_money(&conv.source_amount),
                "source_currency": conv.source_currency.as_str(),
                "functional_currency": conv.functional_currency.as_str(),
                "rounding_residual": conv.rounding_residual.to_string(),
                "value_date": bound.value_date.to_db_string(),
            })),
        )
    };

    let debit_number = fx::rows::account_number_of(tx, &debit_account)
        .await?
        .ok_or_else(|| IcError::dependency("debit_account_decode"))?;
    let credit_number = fx::rows::account_number_of(tx, &credit_account)
        .await?
        .ok_or_else(|| IcError::dependency("credit_account_decode"))?;
    let amount = format_money(&functional_amount);
    Ok(SidePlan {
        lines: vec![
            json!({
                "account_number": debit_number,
                "debit": amount,
                "credit": "0.0000",
                "currency": functional.as_str(),
            }),
            json!({
                "account_number": credit_number,
                "debit": "0.0000",
                "credit": amount,
                "currency": functional.as_str(),
            }),
        ],
        functional_amount,
        conversion,
    })
}

/// The mirror legs a compensation posts — every committed line with its
/// debit/credit swapped (a NEW accounting effect, never a delete).
pub async fn mirror_plan(
    tx: &DatabaseTransaction,
    journal_id: &Uuid,
) -> Result<Vec<serde_json::Value>, IcError> {
    crate::finance::commercial::documents::posting::load_journal_mirror(tx, journal_id)
        .await
        .map_err(IcError::from)
}

/// Catalog lookup — counterpart entity + its tenant must exist, be
/// ACTIVE, and live in the same organization (intercompany = intra-group;
/// a cross-organization link is a receivable, not this contract).
/// Returns the counterpart's tenant id.
pub async fn counterpart_tenant(
    registry: &crate::db::registry::DbRegistry,
    entity_id: &Uuid,
    counterpart_entity_id: &Uuid,
) -> Result<Uuid, IcError> {
    let row = registry
        .catalog
        .query_one(ru::stmt(
            "SELECT a.organization_id::text AS a_org, a.status::text AS a_status, \
                    b.organization_id::text AS b_org, b.status::text AS b_status, \
                    b.tenant_id::text AS b_tenant \
             FROM global_catalog.legal_entity_directory a \
             CROSS JOIN global_catalog.legal_entity_directory b \
             WHERE a.entity_id = $1::uuid AND b.entity_id = $2::uuid",
            vec![
                entity_id.to_string().into(),
                counterpart_entity_id.to_string().into(),
            ],
        ))
        .await
        .map_err(IcError::storage)?
        .ok_or_else(|| IcError::not_found("legal_entity_directory", counterpart_entity_id))?;
    let a_org: String = ru::req_str(&row, "a_org")?;
    let b_org: String = ru::req_str(&row, "b_org")?;
    if a_org != b_org {
        return Err(IcError::forbidden("counterpart_cross_organization"));
    }
    if ru::req_str(&row, "b_status")? != "ACTIVE" {
        return Err(IcError::forbidden("counterpart_not_active"));
    }
    let tenant: Uuid = ru::req_str(&row, "b_tenant")?
        .parse()
        .map_err(|_| IcError::dependency("counterpart_tenant_decode"))?;
    Ok(tenant)
}
