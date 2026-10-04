//! Row layer for the corrections lane — `settlement_corrections` (the
//! append-only correction registry), raw-kind payment events for the C06
//! vocabulary (`REVERSED`, `CORRECTED`), the lifecycle stamp C05 reserved
//! (`RECORDED → REVERSED`), and the linked-money-event read.

use rust_decimal::Decimal;
use sea_orm::{ConnectionTrait, DatabaseTransaction};
use uuid::Uuid;

use crate::finance::settlements::digest;
use crate::finance::settlements::error::SettlementError;
use crate::finance::settlements::rowutil as ru;
use crate::finance::settlements::types::PaymentRecord;

/// `settlement_corrections` row — the appended correction fact linking
/// an original money event to its reversal/correction, or a voided
/// note's settlement unwind.
#[derive(Debug, Clone)]
pub struct CorrectionRow {
    /// Deterministic id — `corrections:{command_id}`.
    pub correction_id: Uuid,
    pub entity_id: Uuid,
    /// `REVERSAL` | `CORRECTION` | `UNWIND`.
    pub kind: String,
    /// Original payment (REVERSED/CORRECTED) — null for note unwinds.
    pub original_payment_id: Option<Uuid>,
    /// Corrected replacement (CORRECTION only).
    pub corrected_payment_id: Option<Uuid>,
    /// Settlement the correction touched.
    pub settlement_id: Option<Uuid>,
    /// Non-payment subject (e.g. the note header ref for UNWIND).
    pub subject_ref: Option<String>,
    /// Compensating money journal (mirror), when one posted.
    pub journal_id: Option<Uuid>,
    /// Money the correction moved back to funding.
    pub amount_moved: Decimal,
    pub currency: String,
    pub reason: String,
    pub evidence_id: Option<Uuid>,
    pub command_id: Uuid,
}

/// `settlement_corrections.correction_id` — one correction per command.
pub fn correction_identity(command_id: &Uuid) -> Uuid {
    digest::payment_event_identity(command_id, "correction")
}

/// Mark a payment record `REVERSED` and stamp its spendable balance 0 —
/// the only `lifecycle` edge `st_payment_guard` permits beyond RECORDED.
/// CAS on `row_version` like every write in this lane.
pub async fn mark_payment_reversed(
    tx: &DatabaseTransaction,
    p: &PaymentRecord,
) -> Result<PaymentRecord, SettlementError> {
    let row = tx
        .query_one(ru::stmt(
            "UPDATE payment_records SET lifecycle = 'REVERSED', \
             unapplied_amount = 0, updated_at = NOW(), \
             row_version = row_version + 1 \
             WHERE payment_id = $1::uuid AND row_version = $2::bigint \
             RETURNING payment_id",
            vec![
                p.payment_id.to_string().into(),
                p.row_version.to_string().into(),
            ],
        ))
        .await
        .map_err(SettlementError::storage)?;
    if row.is_none() {
        return Err(SettlementError::version_conflict(
            "payment_records",
            p.payment_id,
        ));
    }
    let mut next = p.clone();
    next.lifecycle = crate::finance::settlements::types::PaymentLifecycle::Reversed;
    next.unapplied_amount = Decimal::ZERO;
    next.row_version += 1;
    Ok(next)
}

/// Append a payment event whose kind lives in the C06 vocabulary
/// (`REVERSED`, `CORRECTED`) — `settlements::rows::append_payment_event` types
/// its kind by `PaymentEventKind`, which is C05's frozen enum; the event
/// identity is `payment_event_identity(command_id, "{kind}:{slot}")` so a
/// command appending two C06 kinds never collides.
pub async fn append_event(
    tx: &DatabaseTransaction,
    p: &PaymentRecord,
    kind: &str,
    slot: &str,
    detail: &serde_json::Value,
    command_id: &Uuid,
) -> Result<(), SettlementError> {
    let bumped = tx
        .query_one(ru::stmt(
            "UPDATE payment_records SET event_seq = event_seq + 1, updated_at = NOW(), \
             row_version = row_version + 1 \
             WHERE payment_id = $1::uuid RETURNING event_seq::text AS event_seq",
            vec![p.payment_id.to_string().into()],
        ))
        .await
        .map_err(SettlementError::storage)?
        .ok_or_else(|| SettlementError::not_found("payment_records", p.payment_id))?;
    let seq: i64 = ru::req_str(&bumped, "event_seq")?
        .parse()
        .map_err(|_| SettlementError::dependency("event_seq_decode"))?;
    tx.execute(ru::stmt(
        "INSERT INTO payment_events \
         (event_id, entity_id, payment_id, seq, kind, detail, command_id) \
         VALUES ($1::uuid,$2::uuid,$3::uuid,$4::bigint,$5,$6::jsonb,$7::uuid)",
        vec![
            digest::payment_event_identity(command_id, &format!("{kind}:{slot}"))
                .to_string()
                .into(),
            p.entity_id.to_string().into(),
            p.payment_id.to_string().into(),
            seq.to_string().into(),
            kind.into(),
            detail.to_string().into(),
            command_id.to_string().into(),
        ],
    ))
    .await
    .map_err(SettlementError::storage)?;
    Ok(())
}

/// The REFUND/CHARGEBACK money events linked to an original — the parts
/// of a payment's declared total already consumed by money-out facts.
pub async fn linked_money_events(
    tx: &DatabaseTransaction,
    original_payment_id: &Uuid,
) -> Result<Vec<(Uuid, String, Decimal)>, SettlementError> {
    let rows = tx
        .query_all(ru::stmt(
            "SELECT payment_id, kind, amount::text AS amount FROM payment_records \
             WHERE linked_payment_id = $1::uuid ORDER BY created_at",
            vec![original_payment_id.to_string().into()],
        ))
        .await
        .map_err(SettlementError::storage)?;
    let mut out = Vec::with_capacity(rows.len());
    for r in &rows {
        let amount = Decimal::from_str_exact(&ru::req_str(r, "amount")?)
            .map_err(|_| SettlementError::dependency("amount_decode"))?;
        out.push((
            ru::req_uuid(r, "payment_id")?,
            ru::req_str(r, "kind")?,
            amount,
        ));
    }
    Ok(out)
}

/// Append the `settlement_corrections` registry row — the id is
/// deterministic per command so a replay never writes a second fact.
pub async fn insert_correction(
    tx: &DatabaseTransaction,
    row: &CorrectionRow,
) -> Result<(), SettlementError> {
    tx.execute(ru::stmt(
        "INSERT INTO settlement_corrections \
         (correction_id, entity_id, kind, original_payment_id, \
          corrected_payment_id, settlement_id, subject_ref, journal_id, \
          amount_moved, currency, reason, evidence_id, command_id) \
         VALUES ($1::uuid,$2::uuid,$3,$4::uuid,$5::uuid,$6::uuid,$7, \
          $8::uuid,$9::numeric,$10,$11,$12::uuid,$13::uuid) \
         ON CONFLICT (correction_id) DO NOTHING",
        vec![
            row.correction_id.to_string().into(),
            row.entity_id.to_string().into(),
            row.kind.clone().into(),
            row.original_payment_id.map(|u| u.to_string()).into(),
            row.corrected_payment_id.map(|u| u.to_string()).into(),
            row.settlement_id.map(|u| u.to_string()).into(),
            row.subject_ref.clone().into(),
            row.journal_id.map(|u| u.to_string()).into(),
            crate::render::format_money(&row.amount_moved).into(),
            row.currency.clone().into(),
            row.reason.clone().into(),
            row.evidence_id.map(|u| u.to_string()).into(),
            row.command_id.to_string().into(),
        ],
    ))
    .await
    .map_err(SettlementError::storage)?;
    Ok(())
}
