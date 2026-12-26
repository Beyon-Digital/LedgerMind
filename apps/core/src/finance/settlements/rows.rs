//! Row layer — typed reads/writes over the five settlements tables. All
//! non-text columns travel through `::text` casts (the sibling lanes'
//! rowutil convention: NUMERIC/UUID/DATE round-trip as strings, parsed
//! locally). Every write is deterministic — ids come from `digest`, the
//! engine stamps timestamps.

use rust_decimal::Decimal;
use sea_orm::{ConnectionTrait, DatabaseTransaction};
use uuid::Uuid;

use super::digest;
use super::error::SettlementError;
use super::rowutil as ru;
use super::types::*;
use crate::render::format_money;

const PAYMENT_COLUMNS: &str = "payment_id::text AS payment_id, \
     entity_id::text AS entity_id, kind, direction, party_id::text AS party_id, \
     book_id::text AS book_id, currency, amount::text AS amount, \
     accounting_date::text AS accounting_date, funding_account_id::text AS funding_account_id, \
     source_ref, channel, provider, provider_event_id, \
     evidence_id::text AS evidence_id, settlement_side, \
     settlement_id::text AS settlement_id, \
     beneficiary_id::text AS beneficiary_id, beneficiary_revision::text AS beneficiary_revision, \
     linked_payment_id::text AS linked_payment_id, intent_id::text AS intent_id, \
     (SELECT h.paid_by FROM payment_intents h \
       WHERE h.intent_id = payment_records.intent_id) AS paid_by, \
     (SELECT h.paid_reference FROM payment_intents h \
       WHERE h.intent_id = payment_records.intent_id) AS paid_reference, \
     journal_id::text AS journal_id, unapplied_amount::text AS unapplied_amount, \
     lifecycle, event_seq::text AS event_seq, \
     created_command_id::text AS created_command_id, \
     created_at, updated_at, row_version::text AS row_version";

const INTENT_COLUMNS: &str = "intent_id::text AS intent_id, \
     entity_id::text AS entity_id, party_id::text AS party_id, \
     book_id::text AS book_id, currency, \
     beneficiary_id::text AS beneficiary_id, beneficiary_revision::text AS beneficiary_revision, \
     funding_account_id::text AS funding_account_id, \
     value_date::text AS value_date, connector, paid_by, paid_reference, \
     targets::text AS targets, \
     total::text AS total, intent_digest, \
     approval_id::text AS approval_id, effect_id::text AS effect_id, \
     payment_id::text AS payment_id, lifecycle, event_seq::text AS event_seq, \
     created_command_id::text AS created_command_id, \
     created_at, updated_at, row_version::text AS row_version";

const SOURCE_COLUMNS: &str = "entity_id::text AS entity_id, provider, \
     source_event_id, material_digest, payment_id::text AS payment_id, \
     claimed_command_id::text AS claimed_command_id, created_at";

// ---------------------------------------------------------------------------
// decoders
// ---------------------------------------------------------------------------

fn decode_payment(row: &sea_orm::QueryResult) -> Result<PaymentRecord, SettlementError> {
    let kind = match ru::req_str(row, "kind")?.as_str() {
        "RECEIPT" => PaymentKind::Receipt,
        "PAYMENT" => PaymentKind::Payment,
        "REFUND" => PaymentKind::Refund,
        "CHARGEBACK" => PaymentKind::Chargeback,
        k => return Err(SettlementError::dependency(format!("kind_decode:{k}"))),
    };
    let direction = match ru::req_str(row, "direction")?.as_str() {
        "IN" => PaymentDirection::In,
        "OUT" => PaymentDirection::Out,
        d => return Err(SettlementError::dependency(format!("direction_decode:{d}"))),
    };
    let channel = match ru::req_str(row, "channel")?.as_str() {
        "MANUAL" => PaymentChannel::Manual,
        "API" => PaymentChannel::Api,
        "BANK_IMPORT" => PaymentChannel::BankImport,
        "PROVIDER" => PaymentChannel::Provider,
        "EDI" => PaymentChannel::Edi,
        "PORTAL" => PaymentChannel::Portal,
        "SANDBOX" => PaymentChannel::Sandbox,
        c => return Err(SettlementError::dependency(format!("channel_decode:{c}"))),
    };
    let side = match ru::req_str(row, "settlement_side")?.as_str() {
        "AR" => SettlementSide::Ar,
        "AP" => SettlementSide::Ap,
        s => return Err(SettlementError::dependency(format!("side_decode:{s}"))),
    };
    let lifecycle = match ru::req_str(row, "lifecycle")?.as_str() {
        "RECORDED" => PaymentLifecycle::Recorded,
        "REVERSED" => PaymentLifecycle::Reversed,
        l => return Err(SettlementError::dependency(format!("lifecycle_decode:{l}"))),
    };
    let amount: Decimal = ru::req_str(row, "amount")?
        .parse()
        .map_err(|_| SettlementError::dependency("amount_decode"))?;
    let unapplied: Decimal = ru::req_str(row, "unapplied_amount")?
        .parse()
        .map_err(|_| SettlementError::dependency("unapplied_decode"))?;
    Ok(PaymentRecord {
        payment_id: ru::req_uuid(row, "payment_id")?,
        entity_id: ru::req_uuid(row, "entity_id")?,
        kind,
        direction,
        party_id: ru::req_uuid(row, "party_id")?,
        book_id: ru::req_uuid(row, "book_id")?,
        currency: ru::req_str(row, "currency")?,
        amount,
        accounting_date: crate::finance::context::AccountingDate::parse(&ru::req_str(
            row,
            "accounting_date",
        )?)
        .map_err(SettlementError::from)?,
        funding_account_id: ru::req_uuid(row, "funding_account_id")?,
        source_ref: ru::req_str(row, "source_ref")?,
        channel,
        provider: ru::opt_str(row, "provider")?,
        provider_event_id: ru::opt_str(row, "provider_event_id")?,
        evidence_id: ru::opt_uuid(row, "evidence_id")?,
        settlement_side: side,
        settlement_id: ru::req_uuid(row, "settlement_id")?,
        beneficiary_id: ru::opt_uuid(row, "beneficiary_id")?,
        beneficiary_revision: ru::opt_i64(row, "beneficiary_revision")?,
        linked_payment_id: ru::opt_uuid(row, "linked_payment_id")?,
        intent_id: ru::opt_uuid(row, "intent_id")?,
        paid_by: ru::opt_str(row, "paid_by")?,
        paid_reference: ru::opt_str(row, "paid_reference")?,
        journal_id: ru::opt_uuid(row, "journal_id")?,
        unapplied_amount: unapplied,
        lifecycle,
        event_seq: ru::req_str(row, "event_seq")?
            .parse()
            .map_err(|_| SettlementError::dependency("event_seq_decode"))?,
        created_command_id: ru::req_uuid(row, "created_command_id")?,
        created_at: ru::ts(row, "created_at")
            .ok_or_else(|| SettlementError::dependency("created_at_decode"))?,
        updated_at: ru::ts(row, "updated_at")
            .ok_or_else(|| SettlementError::dependency("updated_at_decode"))?,
        row_version: ru::req_str(row, "row_version")?
            .parse()
            .map_err(|_| SettlementError::dependency("row_version_decode"))?,
    })
}

fn decode_intent(row: &sea_orm::QueryResult) -> Result<PaymentIntent, SettlementError> {
    let connector = match ru::req_str(row, "connector")?.as_str() {
        "LIVE" => IntentConnector::Live,
        "SANDBOX" => IntentConnector::Sandbox,
        c => return Err(SettlementError::dependency(format!("connector_decode:{c}"))),
    };
    let lifecycle = match ru::req_str(row, "lifecycle")?.as_str() {
        "PREPARED" => IntentLifecycle::Prepared,
        "APPROVED" => IntentLifecycle::Approved,
        "REJECTED" => IntentLifecycle::Rejected,
        "RELEASED_SANDBOX" => IntentLifecycle::ReleasedSandbox,
        "RELEASE_DISABLED" => IntentLifecycle::ReleaseDisabled,
        "CANCELLED" => IntentLifecycle::Cancelled,
        "RELEASED_TO_FILE" => IntentLifecycle::ReleasedToFile,
        "PAID" => IntentLifecycle::Paid,
        "FILE_RETURNED" => IntentLifecycle::FileReturned,
        l => return Err(SettlementError::dependency(format!("lifecycle_decode:{l}"))),
    };
    let total: Decimal = ru::req_str(row, "total")?
        .parse()
        .map_err(|_| SettlementError::dependency("total_decode"))?;
    Ok(PaymentIntent {
        intent_id: ru::req_uuid(row, "intent_id")?,
        entity_id: ru::req_uuid(row, "entity_id")?,
        party_id: ru::req_uuid(row, "party_id")?,
        book_id: ru::req_uuid(row, "book_id")?,
        currency: ru::req_str(row, "currency")?,
        beneficiary_id: ru::opt_uuid(row, "beneficiary_id")?,
        beneficiary_revision: ru::opt_i64(row, "beneficiary_revision")?,
        funding_account_id: ru::req_uuid(row, "funding_account_id")?,
        value_date: crate::finance::context::AccountingDate::parse(&ru::req_str(
            row,
            "value_date",
        )?)
        .map_err(SettlementError::from)?,
        connector,
        paid_by: ru::opt_str(row, "paid_by")?
            .map(|name| {
                PaidBy::ALL
                    .into_iter()
                    .find(|one| one.as_str() == name)
                    .ok_or_else(|| SettlementError::dependency(format!("paid_by_decode:{name}")))
            })
            .transpose()?,
        paid_reference: ru::opt_str(row, "paid_reference")?,
        targets: ru::opt_json(row, "targets")?.unwrap_or(serde_json::Value::Null),
        total,
        intent_digest: ru::req_str(row, "intent_digest")?,
        approval_id: ru::opt_uuid(row, "approval_id")?,
        effect_id: ru::opt_uuid(row, "effect_id")?,
        payment_id: ru::opt_uuid(row, "payment_id")?,
        lifecycle,
        event_seq: ru::req_str(row, "event_seq")?
            .parse()
            .map_err(|_| SettlementError::dependency("event_seq_decode"))?,
        created_command_id: ru::req_uuid(row, "created_command_id")?,
        created_at: ru::ts(row, "created_at")
            .ok_or_else(|| SettlementError::dependency("created_at_decode"))?,
        updated_at: ru::ts(row, "updated_at")
            .ok_or_else(|| SettlementError::dependency("updated_at_decode"))?,
        row_version: ru::req_str(row, "row_version")?
            .parse()
            .map_err(|_| SettlementError::dependency("row_version_decode"))?,
    })
}

// ---------------------------------------------------------------------------
// payment_records
// ---------------------------------------------------------------------------

/// Insert a booked money event — `Ok(None)` when (entity, kind,
/// source_ref) is already claimed (idempotency replay path).
pub async fn insert_payment(
    tx: &DatabaseTransaction,
    p: &PaymentRecord,
) -> Result<Option<PaymentRecord>, SettlementError> {
    let row = tx
        .query_one(ru::stmt(
            &format!(
                "INSERT INTO payment_records \
                 (payment_id, entity_id, kind, direction, party_id, book_id, \
                  currency, amount, accounting_date, funding_account_id, \
                  source_ref, channel, provider, provider_event_id, evidence_id, \
                  settlement_side, settlement_id, beneficiary_id, beneficiary_revision, \
                  linked_payment_id, intent_id, journal_id, unapplied_amount, \
                  lifecycle, event_seq, created_command_id) \
                 VALUES ($1::uuid,$2::uuid,$3,$4,$5::uuid,$6::uuid,$7,$8::numeric,\
                  $9::date,$10::uuid,$11,$12,$13,$14,$15::uuid,$16,$17::uuid,\
                  $18::uuid,$19::bigint,$20::uuid,$21::uuid,$22::uuid,$23::numeric,\
                  $24,$25::bigint,$26::uuid) \
                 ON CONFLICT (entity_id, kind, source_ref) DO NOTHING \
                 RETURNING {PAYMENT_COLUMNS}"
            ),
            vec![
                p.payment_id.to_string().into(),
                p.entity_id.to_string().into(),
                p.kind.as_str().into(),
                p.direction.as_str().into(),
                p.party_id.to_string().into(),
                p.book_id.to_string().into(),
                p.currency.clone().into(),
                format_money(&p.amount).into(),
                p.accounting_date.to_db_string().into(),
                p.funding_account_id.to_string().into(),
                p.source_ref.clone().into(),
                p.channel.as_str().into(),
                p.provider.clone().into(),
                p.provider_event_id.clone().into(),
                p.evidence_id.map(|e| e.to_string()).into(),
                p.settlement_side.as_str().into(),
                p.settlement_id.to_string().into(),
                p.beneficiary_id.map(|b| b.to_string()).into(),
                p.beneficiary_revision.map(|r| r.to_string()).into(),
                p.linked_payment_id.map(|l| l.to_string()).into(),
                p.intent_id.map(|i| i.to_string()).into(),
                p.journal_id.map(|j| j.to_string()).into(),
                format_money(&p.unapplied_amount).into(),
                p.lifecycle.as_str().into(),
                p.event_seq.to_string().into(),
                p.created_command_id.to_string().into(),
            ],
        ))
        .await
        .map_err(SettlementError::storage)?;
    row.map(|r| decode_payment(&r)).transpose()
}

/// Read a payment row, or `None`.
pub async fn get_payment(
    tx: &DatabaseTransaction,
    payment_id: &Uuid,
) -> Result<Option<PaymentRecord>, SettlementError> {
    let row = tx
        .query_one(ru::stmt(
            &format!("SELECT {PAYMENT_COLUMNS} FROM payment_records WHERE payment_id = $1::uuid"),
            vec![payment_id.to_string().into()],
        ))
        .await
        .map_err(SettlementError::storage)?;
    row.map(|r| decode_payment(&r)).transpose()
}

/// Read a payment row under `FOR UPDATE` — the serialized gateway for the
/// record's own mutations (unapplied apply, refund/chargeback linkage).
pub async fn get_payment_for_update(
    tx: &DatabaseTransaction,
    payment_id: &Uuid,
) -> Result<Option<PaymentRecord>, SettlementError> {
    let row = tx
        .query_one(ru::stmt(
            &format!(
                "SELECT {PAYMENT_COLUMNS} FROM payment_records \
                 WHERE payment_id = $1::uuid FOR UPDATE"
            ),
            vec![payment_id.to_string().into()],
        ))
        .await
        .map_err(SettlementError::storage)?;
    row.map(|r| decode_payment(&r)).transpose()
}

/// The payment funding a settlement — the refund/reverse path resolves
/// its money record from the deterministic settlement id.
pub async fn get_payment_by_settlement(
    tx: &DatabaseTransaction,
    settlement_id: &Uuid,
) -> Result<Option<PaymentRecord>, SettlementError> {
    let row = tx
        .query_one(ru::stmt(
            &format!(
                "SELECT {PAYMENT_COLUMNS} FROM payment_records \
                 WHERE settlement_id = $1::uuid AND kind IN ('RECEIPT','PAYMENT') \
                 ORDER BY created_at LIMIT 1"
            ),
            vec![settlement_id.to_string().into()],
        ))
        .await
        .map_err(SettlementError::storage)?;
    row.map(|r| decode_payment(&r)).transpose()
}

/// Re-derive the stored unapplied figure from the settlement residual
/// (never incremented — always stamped from the row).
pub async fn update_payment_unapplied(
    tx: &DatabaseTransaction,
    p: &PaymentRecord,
    unapplied: &Decimal,
) -> Result<PaymentRecord, SettlementError> {
    let row = tx
        .query_one(ru::stmt(
            &format!(
                "UPDATE payment_records SET unapplied_amount = $3::numeric, \
                 event_seq = event_seq + $4::bigint, updated_at = NOW(), \
                 row_version = row_version + 1 \
                 WHERE payment_id = $1::uuid AND row_version = $2::bigint \
                 RETURNING {PAYMENT_COLUMNS}"
            ),
            vec![
                p.payment_id.to_string().into(),
                p.row_version.to_string().into(),
                format_money(unapplied).into(),
                1i64.to_string().into(),
            ],
        ))
        .await
        .map_err(SettlementError::storage)?;
    row.map(|r| decode_payment(&r))
        .transpose()?
        .ok_or_else(|| SettlementError::version_conflict("payment_records", p.payment_id))
}

// ---------------------------------------------------------------------------
// payment_events
// ---------------------------------------------------------------------------

/// Append one event to a payment's narrative. The seq is taken by
/// bumping `event_seq` on the row itself — a stale in-memory record can
/// never collide with an earlier append in the same transaction.
pub async fn append_payment_event(
    tx: &DatabaseTransaction,
    p: &PaymentRecord,
    kind: PaymentEventKind,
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
            digest::payment_event_identity(command_id, kind.as_str())
                .to_string()
                .into(),
            p.entity_id.to_string().into(),
            p.payment_id.to_string().into(),
            seq.to_string().into(),
            kind.as_str().into(),
            detail.to_string().into(),
            command_id.to_string().into(),
        ],
    ))
    .await
    .map_err(SettlementError::storage)?;
    Ok(())
}

// ---------------------------------------------------------------------------
// payment_source_events — the provider-identity claim
// ---------------------------------------------------------------------------

/// Claim an external source identity for a payment. `Ok(None)` when the
/// (entity, provider, source_event_id) slot is already claimed — the
/// caller re-reads and compares `material_digest`.
pub async fn claim_source_event(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    provider: &str,
    source_event_id: &str,
    material_digest: &str,
    payment_id: &Uuid,
    command_id: &Uuid,
) -> Result<Option<PaymentSourceEvent>, SettlementError> {
    let row = tx
        .query_one(ru::stmt(
            &format!(
                "INSERT INTO payment_source_events \
                 (entity_id, provider, source_event_id, material_digest, \
                  payment_id, claimed_command_id) \
                 VALUES ($1::uuid,$2,$3,$4,$5::uuid,$6::uuid) \
                 ON CONFLICT (entity_id, provider, source_event_id) DO NOTHING \
                 RETURNING {SOURCE_COLUMNS}"
            ),
            vec![
                entity_id.to_string().into(),
                provider.into(),
                source_event_id.into(),
                material_digest.into(),
                payment_id.to_string().into(),
                command_id.to_string().into(),
            ],
        ))
        .await
        .map_err(SettlementError::storage)?;
    row.map(|r| decode_source(&r)).transpose()
}

fn decode_source(row: &sea_orm::QueryResult) -> Result<PaymentSourceEvent, SettlementError> {
    Ok(PaymentSourceEvent {
        entity_id: ru::req_uuid(row, "entity_id")?,
        provider: ru::req_str(row, "provider")?,
        source_event_id: ru::req_str(row, "source_event_id")?,
        material_digest: ru::req_str(row, "material_digest")?,
        payment_id: ru::req_uuid(row, "payment_id")?,
        claimed_command_id: ru::req_uuid(row, "claimed_command_id")?,
        created_at: ru::ts(row, "created_at")
            .ok_or_else(|| SettlementError::dependency("created_at_decode"))?,
    })
}

/// Read an existing claim.
pub async fn get_source_event(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    provider: &str,
    source_event_id: &str,
) -> Result<Option<PaymentSourceEvent>, SettlementError> {
    let row = tx
        .query_one(ru::stmt(
            &format!(
                "SELECT {SOURCE_COLUMNS} FROM payment_source_events \
                 WHERE entity_id = $1::uuid AND provider = $2 AND source_event_id = $3"
            ),
            vec![
                entity_id.to_string().into(),
                provider.into(),
                source_event_id.into(),
            ],
        ))
        .await
        .map_err(SettlementError::storage)?;
    row.map(|r| decode_source(&r)).transpose()
}

// ---------------------------------------------------------------------------
// payment_intents
// ---------------------------------------------------------------------------

/// Insert a prepared intent — `Ok(None)` on replay.
pub async fn insert_intent(
    tx: &DatabaseTransaction,
    i: &PaymentIntent,
) -> Result<Option<PaymentIntent>, SettlementError> {
    let row = tx
        .query_one(ru::stmt(
            &format!(
                "INSERT INTO payment_intents \
                 (intent_id, entity_id, party_id, book_id, currency, \
                  beneficiary_id, beneficiary_revision, funding_account_id, \
                  value_date, connector, targets, total, intent_digest, \
                  approval_id, lifecycle, event_seq, created_command_id, \
                  paid_by, paid_reference) \
                 VALUES ($1::uuid,$2::uuid,$3::uuid,$4::uuid,$5,$6::uuid,\
                  $7::bigint,$8::uuid,$9::date,$10,$11::jsonb,$12::numeric,\
                  $13,$14::uuid,$15,$16::bigint,$17::uuid,$18,$19) \
                 ON CONFLICT (intent_id) DO NOTHING \
                 RETURNING {INTENT_COLUMNS}"
            ),
            vec![
                i.intent_id.to_string().into(),
                i.entity_id.to_string().into(),
                i.party_id.to_string().into(),
                i.book_id.to_string().into(),
                i.currency.clone().into(),
                i.beneficiary_id.map(|b| b.to_string()).into(),
                i.beneficiary_revision.map(|r| r.to_string()).into(),
                i.funding_account_id.to_string().into(),
                i.value_date.to_db_string().into(),
                i.connector.as_str().into(),
                i.targets.to_string().into(),
                format_money(&i.total).into(),
                i.intent_digest.clone().into(),
                i.approval_id.map(|a| a.to_string()).into(),
                i.lifecycle.as_str().into(),
                i.event_seq.to_string().into(),
                i.created_command_id.to_string().into(),
                i.paid_by.map(|p| p.as_str().to_string()).into(),
                i.paid_reference.clone().into(),
            ],
        ))
        .await
        .map_err(SettlementError::storage)?;
    row.map(|r| decode_intent(&r)).transpose()
}

pub async fn get_intent(
    tx: &DatabaseTransaction,
    intent_id: &Uuid,
) -> Result<Option<PaymentIntent>, SettlementError> {
    let row = tx
        .query_one(ru::stmt(
            &format!("SELECT {INTENT_COLUMNS} FROM payment_intents WHERE intent_id = $1::uuid"),
            vec![intent_id.to_string().into()],
        ))
        .await
        .map_err(SettlementError::storage)?;
    row.map(|r| decode_intent(&r)).transpose()
}

/// Read an intent under `FOR UPDATE` — approve/release serialize on it.
pub async fn get_intent_for_update(
    tx: &DatabaseTransaction,
    intent_id: &Uuid,
) -> Result<Option<PaymentIntent>, SettlementError> {
    let row = tx
        .query_one(ru::stmt(
            &format!(
                "SELECT {INTENT_COLUMNS} FROM payment_intents \
                 WHERE intent_id = $1::uuid FOR UPDATE"
            ),
            vec![intent_id.to_string().into()],
        ))
        .await
        .map_err(SettlementError::storage)?;
    row.map(|r| decode_intent(&r)).transpose()
}

/// How many intents already bind this digest — the request_nonce for a
/// re-prepare (a rejected/expired sibling must not dedupe onto the same
/// approval row).
pub async fn count_intents_by_digest(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    intent_digest: &str,
) -> Result<i64, SettlementError> {
    let row = tx
        .query_one(ru::stmt(
            "SELECT COUNT(*)::text AS v FROM payment_intents \
             WHERE entity_id = $1::uuid AND intent_digest = $2",
            vec![entity_id.to_string().into(), intent_digest.into()],
        ))
        .await
        .map_err(SettlementError::storage)?;
    let n: i64 = row
        .and_then(|r| r.try_get::<Option<String>>("", "v").ok().flatten())
        .and_then(|s| s.parse().ok())
        .unwrap_or(0);
    Ok(n)
}

/// Move the intent lifecycle forward (APPROVED / REJECTED / RELEASED_* /
/// CANCELLED), optionally stamping approval/effect/payment ids.
pub async fn update_intent_state(
    tx: &DatabaseTransaction,
    i: &PaymentIntent,
    lifecycle: IntentLifecycle,
    approval_id: Option<Uuid>,
    effect_id: Option<Uuid>,
    payment_id: Option<Uuid>,
) -> Result<PaymentIntent, SettlementError> {
    let row = tx
        .query_one(ru::stmt(
            &format!(
                "UPDATE payment_intents SET lifecycle = $3, \
                 approval_id = COALESCE(approval_id, $4::uuid), \
                 effect_id = COALESCE(effect_id, $5::uuid), \
                 payment_id = COALESCE(payment_id, $6::uuid), \
                 event_seq = event_seq + $7::bigint, updated_at = NOW(), \
                 row_version = row_version + 1 \
                 WHERE intent_id = $1::uuid AND row_version = $2::bigint \
                 RETURNING {INTENT_COLUMNS}"
            ),
            vec![
                i.intent_id.to_string().into(),
                i.row_version.to_string().into(),
                lifecycle.as_str().into(),
                approval_id.map(|a| a.to_string()).into(),
                effect_id.map(|e| e.to_string()).into(),
                payment_id.map(|p| p.to_string()).into(),
                1i64.to_string().into(),
            ],
        ))
        .await
        .map_err(SettlementError::storage)?;
    row.map(|r| decode_intent(&r))
        .transpose()?
        .ok_or_else(|| SettlementError::version_conflict("payment_intents", i.intent_id))
}

/// Add the reference of a payment made by hand that had none.
pub async fn set_paid_reference(
    tx: &DatabaseTransaction,
    i: &PaymentIntent,
    reference: &str,
) -> Result<PaymentIntent, SettlementError> {
    let row = tx
        .query_one(ru::stmt(
            &format!(
                "UPDATE payment_intents SET paid_reference = $3, updated_at = NOW(), \
                 row_version = row_version + 1 \
                 WHERE intent_id = $1::uuid AND row_version = $2::bigint \
                   AND paid_reference IS NULL \
                 RETURNING {INTENT_COLUMNS}"
            ),
            vec![
                i.intent_id.to_string().into(),
                i.row_version.to_string().into(),
                reference.into(),
            ],
        ))
        .await
        .map_err(SettlementError::storage)?;
    row.map(|r| decode_intent(&r))
        .transpose()?
        .ok_or_else(|| SettlementError::version_conflict("payment_intents", i.intent_id))
}

/// Append one event to an intent's narrative.
pub async fn append_intent_event(
    tx: &DatabaseTransaction,
    i: &PaymentIntent,
    kind: IntentEventKind,
    detail: &serde_json::Value,
    command_id: &Uuid,
) -> Result<(), SettlementError> {
    let bumped = tx
        .query_one(ru::stmt(
            "UPDATE payment_intents SET event_seq = event_seq + 1, updated_at = NOW(), \
             row_version = row_version + 1 \
             WHERE intent_id = $1::uuid RETURNING event_seq::text AS event_seq",
            vec![i.intent_id.to_string().into()],
        ))
        .await
        .map_err(SettlementError::storage)?
        .ok_or_else(|| SettlementError::not_found("payment_intents", i.intent_id))?;
    let seq: i64 = ru::req_str(&bumped, "event_seq")?
        .parse()
        .map_err(|_| SettlementError::dependency("event_seq_decode"))?;
    tx.execute(ru::stmt(
        "INSERT INTO payment_intent_events \
         (event_id, entity_id, intent_id, seq, kind, detail, command_id) \
         VALUES ($1::uuid,$2::uuid,$3::uuid,$4::bigint,$5,$6::jsonb,$7::uuid)",
        vec![
            digest::intent_event_identity(command_id, &i.intent_id, kind.as_str())
                .to_string()
                .into(),
            i.entity_id.to_string().into(),
            i.intent_id.to_string().into(),
            seq.to_string().into(),
            kind.as_str().into(),
            detail.to_string().into(),
            command_id.to_string().into(),
        ],
    ))
    .await
    .map_err(SettlementError::storage)?;
    Ok(())
}
