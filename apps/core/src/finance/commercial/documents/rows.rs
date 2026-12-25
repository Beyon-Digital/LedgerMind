//! Row access for the v2 document schema. Every SELECT casts non-text
//! columns `::text` and parses locally (the lane's serde-free +
//! transparent-decode convention); every bind carries an explicit cast.

use rust_decimal::Decimal;
use sea_orm::{ConnectionTrait, DatabaseTransaction};
use uuid::Uuid;

use crate::finance::context::AccountingDate;
use crate::finance::inventory::lock_trace::{self, LockEvent};

use super::error::DocumentError;
use super::rowutil as ru;
use super::types::*;

fn dec(row: &sea_orm::QueryResult, col: &str) -> Result<Decimal, DocumentError> {
    ru::req_str(row, col)?
        .parse()
        .map_err(|_| DocumentError::dependency(format!("{col}_decode")))
}

fn opt_dec(row: &sea_orm::QueryResult, col: &str) -> Result<Option<Decimal>, DocumentError> {
    ru::opt_str(row, col)?
        .map(|v| {
            v.parse()
                .map_err(|_| DocumentError::dependency(format!("{col}_decode")))
        })
        .transpose()
}

/// NUMERIC binds go in as exact decimal text (`::numeric` casts parse it).
fn money(v: &Decimal) -> sea_orm::Value {
    v.to_string().into()
}

fn dec_param(v: Option<Decimal>) -> sea_orm::Value {
    v.map(|d| d.to_string()).into()
}

fn opt_date(
    row: &sea_orm::QueryResult,
    col: &str,
) -> Result<Option<AccountingDate>, DocumentError> {
    ru::opt_str(row, col)?
        .map(|v| {
            AccountingDate::parse(&v)
                .map_err(|_| DocumentError::dependency(format!("{col}_decode")))
        })
        .transpose()
}

// ---------------------------------------------------------------------------
// series + counters
// ---------------------------------------------------------------------------

const SERIES_COLS: &str = "series_id::text, entity_id::text, document_kind, code, label, \
    prefix, fiscal_profile, numbering_scope, next_number_start::text, \
    requires_approval, is_active, tax_registration_id::text, row_version::text";

fn series_from(row: &sea_orm::QueryResult) -> Result<DocumentSeries, DocumentError> {
    Ok(DocumentSeries {
        series_id: ru::req_uuid(row, "series_id")?,
        entity_id: ru::req_uuid(row, "entity_id")?,
        kind: DocumentKind::parse(&ru::req_str(row, "document_kind")?)
            .ok_or_else(|| DocumentError::dependency("document_kind_decode"))?,
        code: ru::req_str(row, "code")?,
        label: ru::req_str(row, "label")?,
        prefix: ru::req_str(row, "prefix")?,
        fiscal_profile: FiscalProfile::parse(&ru::req_str(row, "fiscal_profile")?)
            .ok_or_else(|| DocumentError::dependency("fiscal_profile_decode"))?,
        numbering_scope: NumberingScope::parse(&ru::req_str(row, "numbering_scope")?)
            .ok_or_else(|| DocumentError::dependency("numbering_scope_decode"))?,
        next_number_start: ru::req_i64(row, "next_number_start")?,
        requires_approval: row
            .try_get::<bool>("", "requires_approval")
            .map_err(DocumentError::storage)?,
        is_active: row
            .try_get::<bool>("", "is_active")
            .map_err(DocumentError::storage)?,
        tax_registration_id: ru::opt_uuid(row, "tax_registration_id")?,
        row_version: ru::req_i64(row, "row_version")?,
    })
}

pub async fn get_series(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    series_id: &Uuid,
) -> Result<Option<DocumentSeries>, DocumentError> {
    let row = tx
        .query_one(ru::stmt(
            &format!(
                "SELECT {SERIES_COLS} FROM commercial_document_series \
                 WHERE series_id = $1::uuid AND entity_id = $2::uuid"
            ),
            vec![series_id.to_string().into(), entity_id.to_string().into()],
        ))
        .await
        .map_err(DocumentError::storage)?;
    row.map(|r| series_from(&r)).transpose()
}

/// The single active series for (entity, kind) — ambiguity is an error,
/// never a guess. A document of a known GST `registration` takes that
/// registration's own series, else the one that is nobody's.
pub async fn resolve_active_series(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    kind: DocumentKind,
    registration: Option<Uuid>,
) -> Result<DocumentSeries, DocumentError> {
    let rows = tx
        .query_all(ru::stmt(
            &format!(
                "SELECT {SERIES_COLS} FROM commercial_document_series \
                 WHERE entity_id = $1::uuid AND document_kind = $2::varchar \
                 AND is_active AND ($3::uuid IS NULL OR tax_registration_id IS NULL \
                                    OR tax_registration_id = $3::uuid) \
                 AND ($3::uuid IS NULL OR tax_registration_id IS NOT NULL \
                      OR NOT EXISTS (SELECT 1 FROM commercial_document_series own \
                                     WHERE own.entity_id = $1::uuid \
                                       AND own.document_kind = $2::varchar AND own.is_active \
                                       AND own.tax_registration_id = $3::uuid)) \
                 ORDER BY code LIMIT 2"
            ),
            vec![
                entity_id.to_string().into(),
                kind.as_str().into(),
                registration.map(|r| r.to_string()).into(),
            ],
        ))
        .await
        .map_err(DocumentError::storage)?;
    match rows.len() {
        1 => series_from(&rows[0]),
        0 => Err(DocumentError::feature_unavailable(&format!(
            "no_active_series:{}",
            kind.as_str()
        ))),
        _ => Err(DocumentError::forbidden(format!(
            "ambiguous_series:{}",
            kind.as_str()
        ))),
    }
}

/// Upsert by (entity, kind, code) — `series_id` derives deterministically.
/// An existing row updates policy fields; `series_id`, `entity_id`,
/// `document_kind`, `code` are its identity and cannot be re-pointed.
pub async fn upsert_series(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    spec: &SeriesUpsertSpec,
) -> Result<DocumentSeries, DocumentError> {
    let series_id = super::digest::series_identity(entity_id, spec.kind.as_str(), &spec.code);
    tx.execute(ru::stmt(
        "INSERT INTO commercial_document_series \
         (series_id, entity_id, document_kind, code, label, prefix, \
          fiscal_profile, numbering_scope, next_number_start, \
          requires_approval, is_active) \
         VALUES ($1::uuid, $2::uuid, $3::varchar, $4::varchar, $5::varchar, \
                 $6::varchar, $7::varchar, $8::varchar, $9, $10, $11) \
         ON CONFLICT (entity_id, document_kind, code) DO UPDATE SET \
           label = EXCLUDED.label, prefix = EXCLUDED.prefix, \
           fiscal_profile = EXCLUDED.fiscal_profile, \
           numbering_scope = EXCLUDED.numbering_scope, \
           next_number_start = EXCLUDED.next_number_start, \
           requires_approval = EXCLUDED.requires_approval, \
           is_active = EXCLUDED.is_active, \
           updated_at = NOW(), row_version = commercial_document_series.row_version + 1",
        vec![
            series_id.to_string().into(),
            entity_id.to_string().into(),
            spec.kind.as_str().into(),
            spec.code.clone().into(),
            spec.label.clone().into(),
            spec.prefix.clone().into(),
            spec.fiscal_profile.as_str().into(),
            spec.numbering_scope.as_str().into(),
            spec.next_number_start.into(),
            spec.requires_approval.into(),
            spec.is_active.into(),
        ],
    ))
    .await
    .map_err(DocumentError::storage)?;
    get_series(tx, entity_id, &series_id)
        .await?
        .ok_or_else(|| DocumentError::dependency("series_after_upsert"))
}

// ---------------------------------------------------------------------------
// headers
// ---------------------------------------------------------------------------

const HEADER_COLS: &str = "header_id::text, entity_id::text, document_kind, status, \
    party_id::text, book_id::text, series_id::text, document_number, \
    temporary_ref, fiscal_year_key, sequence_number::text, \
    accounting_date::text, issue_date::text, due_date::text, currency, \
    payment_terms_id::text, doc_discount_percent::text, \
    doc_discount_amount::text, original_header_id::text, \
    independent_credit_reason, corrected_by_header_id::text, \
    calc_version, policy_version, snapshot_digest, snapshot_object_key, \
    evidence_id::text, issued_command_id::text, issued_at, \
    issued_by_kind, issued_by_id::text, journal_id::text, \
    void_command_id::text, voided_at, void_journal_id::text, void_reason, \
    extended_total::text, discount_total::text, net_total::text, \
    tax_total::text, gross_total::text, rounding_residual::text, \
    memo, source_channel, detail::text, created_command_id::text, \
    created_by_kind, created_by_id::text, created_at, updated_at, \
    row_version::text";

fn header_from(row: &sea_orm::QueryResult) -> Result<DocumentHeader, DocumentError> {
    Ok(DocumentHeader {
        header_id: ru::req_uuid(row, "header_id")?,
        entity_id: ru::req_uuid(row, "entity_id")?,
        kind: DocumentKind::parse(&ru::req_str(row, "document_kind")?)
            .ok_or_else(|| DocumentError::dependency("document_kind_decode"))?,
        status: DocumentStatus::parse(&ru::req_str(row, "status")?)
            .ok_or_else(|| DocumentError::dependency("status_decode"))?,
        party_id: ru::opt_uuid(row, "party_id")?,
        book_id: ru::opt_uuid(row, "book_id")?,
        series_id: ru::opt_uuid(row, "series_id")?,
        document_number: ru::opt_str(row, "document_number")?,
        temporary_ref: ru::req_str(row, "temporary_ref")?,
        fiscal_year_key: ru::opt_str(row, "fiscal_year_key")?,
        sequence_number: ru::opt_i64(row, "sequence_number")?,
        accounting_date: opt_date(row, "accounting_date")?,
        issue_date: opt_date(row, "issue_date")?,
        due_date: opt_date(row, "due_date")?,
        currency: ru::req_str(row, "currency")?,
        payment_terms_id: ru::opt_uuid(row, "payment_terms_id")?,
        doc_discount_percent: opt_dec(row, "doc_discount_percent")?,
        doc_discount_amount: opt_dec(row, "doc_discount_amount")?,
        original_header_id: ru::opt_uuid(row, "original_header_id")?,
        independent_credit_reason: ru::opt_str(row, "independent_credit_reason")?,
        corrected_by_header_id: ru::opt_uuid(row, "corrected_by_header_id")?,
        calc_version: ru::opt_str(row, "calc_version")?,
        policy_version: ru::opt_str(row, "policy_version")?,
        snapshot_digest: ru::opt_str(row, "snapshot_digest")?,
        snapshot_object_key: ru::opt_str(row, "snapshot_object_key")?,
        evidence_id: ru::opt_uuid(row, "evidence_id")?,
        issued_command_id: ru::opt_uuid(row, "issued_command_id")?,
        issued_at: ru::ts(row, "issued_at"),
        issued_by_kind: ru::opt_str(row, "issued_by_kind")?,
        issued_by_id: ru::opt_uuid(row, "issued_by_id")?,
        journal_id: ru::opt_uuid(row, "journal_id")?,
        void_command_id: ru::opt_uuid(row, "void_command_id")?,
        voided_at: ru::ts(row, "voided_at"),
        void_journal_id: ru::opt_uuid(row, "void_journal_id")?,
        void_reason: ru::opt_str(row, "void_reason")?,
        extended_total: dec(row, "extended_total")?,
        discount_total: dec(row, "discount_total")?,
        net_total: dec(row, "net_total")?,
        tax_total: dec(row, "tax_total")?,
        gross_total: dec(row, "gross_total")?,
        rounding_residual: dec(row, "rounding_residual")?,
        memo: ru::req_str(row, "memo")?,
        source_channel: ru::req_str(row, "source_channel")?,
        detail: ru::opt_json(row, "detail")?.unwrap_or(serde_json::Value::Null),
        created_command_id: ru::req_uuid(row, "created_command_id")?,
        created_by_kind: ru::req_str(row, "created_by_kind")?,
        created_by_id: ru::req_uuid(row, "created_by_id")?,
        created_at: ru::ts(row, "created_at")
            .ok_or_else(|| DocumentError::dependency("created_at_missing"))?,
        updated_at: ru::ts(row, "updated_at")
            .ok_or_else(|| DocumentError::dependency("updated_at_missing"))?,
        row_version: ru::req_i64(row, "row_version")?,
    })
}

/// Locked `FOR UPDATE` — the draft/issue/correction lock point.
pub async fn get_header_for_update(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    header_id: &Uuid,
) -> Result<Option<DocumentHeader>, DocumentError> {
    let row = tx
        .query_one(ru::stmt(
            &format!(
                "SELECT {HEADER_COLS} FROM commercial_headers_v2 \
                 WHERE header_id = $1::uuid AND entity_id = $2::uuid \
                 FOR UPDATE"
            ),
            vec![header_id.to_string().into(), entity_id.to_string().into()],
        ))
        .await
        .map_err(DocumentError::storage)?;
    row.map(|r| header_from(&r)).transpose()
}

/// Unlocked read — previews and document reads.
pub async fn get_header(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    header_id: &Uuid,
) -> Result<Option<DocumentHeader>, DocumentError> {
    let row = tx
        .query_one(ru::stmt(
            &format!(
                "SELECT {HEADER_COLS} FROM commercial_headers_v2 \
                 WHERE header_id = $1::uuid AND entity_id = $2::uuid"
            ),
            vec![header_id.to_string().into(), entity_id.to_string().into()],
        ))
        .await
        .map_err(DocumentError::storage)?;
    row.map(|r| header_from(&r)).transpose()
}

#[allow(clippy::too_many_arguments)]
pub async fn insert_header_draft(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    header_id: &Uuid,
    spec: &DraftSpec,
    detail: &serde_json::Value,
    command_id: &Uuid,
    actor_kind: &str,
    actor_id: &Uuid,
) -> Result<(), DocumentError> {
    let temporary_ref = super::digest::temporary_ref(header_id);
    tx.execute(ru::stmt(
        "INSERT INTO commercial_headers_v2 \
         (header_id, entity_id, document_kind, status, party_id, book_id, \
          temporary_ref, series_id, due_date, currency, payment_terms_id, \
          doc_discount_percent, doc_discount_amount, \
          original_header_id, independent_credit_reason, \
          memo, source_channel, created_command_id, created_by_kind, \
          created_by_id, detail) \
         VALUES ($1::uuid, $2::uuid, $3::varchar, 'DRAFT', $4::uuid, \
                 $5::uuid, $6::varchar, $7::uuid, $8::date, $9::varchar, \
                 $10::uuid, $11::numeric, $12::numeric, \
                 $13::uuid, $14::varchar, $15::text, $16::varchar, \
                 $17::uuid, $18::varchar, $19::uuid, $20::jsonb)",
        vec![
            header_id.to_string().into(),
            entity_id.to_string().into(),
            spec.kind.as_str().into(),
            spec.party_id.to_string().into(),
            spec.book_id.to_string().into(),
            temporary_ref.into(),
            spec.series_id.map(|v| v.to_string()).into(),
            spec.due_date.as_ref().map(|d| d.to_db_string()).into(),
            spec.currency.clone().into(),
            spec.payment_terms_id.map(|v| v.to_string()).into(),
            spec.doc_discount_percent.clone().into(),
            spec.doc_discount_amount.clone().into(),
            spec.original_header_id.map(|v| v.to_string()).into(),
            spec.independent_credit_reason.clone().into(),
            spec.memo.clone().into(),
            spec.source_channel.clone().into(),
            command_id.to_string().into(),
            actor_kind.to_string().into(),
            actor_id.to_string().into(),
            detail.to_string().into(),
        ],
    ))
    .await
    .map_err(DocumentError::storage)?;
    Ok(())
}

/// Draft update — status stays DRAFT; the header guard bumps
/// `row_version` exactly once. Caller's optimistic check happens on the
/// `WHERE row_version =` compare below. `detail_patch` is merged into the
/// header's detail key by key (`detail || patch`), so keys the patch does not
/// name survive.
pub async fn update_draft_header(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    h: &DocumentHeader,
    expected_version: i64,
    detail_patch: &serde_json::Value,
) -> Result<(), DocumentError> {
    let res = tx
        .execute(ru::stmt(
            "UPDATE commercial_headers_v2 SET \
               party_id = $4::uuid, book_id = $5::uuid, \
               due_date = $6::date, currency = $7::varchar, \
               payment_terms_id = $8::uuid, \
               doc_discount_percent = $9::numeric, \
               doc_discount_amount = $10::numeric, \
               series_id = $13::uuid, \
               independent_credit_reason = $11::varchar, memo = $12::text, \
               detail = COALESCE(detail, '{}'::jsonb) || $14::jsonb, \
               updated_at = NOW(), row_version = row_version + 1 \
             WHERE header_id = $1::uuid AND entity_id = $2::uuid \
               AND status = 'DRAFT' AND row_version = $3",
            vec![
                h.header_id.to_string().into(),
                entity_id.to_string().into(),
                expected_version.into(),
                h.party_id.map(|v| v.to_string()).into(),
                h.book_id.map(|v| v.to_string()).into(),
                h.due_date.as_ref().map(|d| d.to_db_string()).into(),
                h.currency.clone().into(),
                h.payment_terms_id.map(|v| v.to_string()).into(),
                dec_param(h.doc_discount_percent),
                dec_param(h.doc_discount_amount),
                h.independent_credit_reason.clone().into(),
                h.memo.clone().into(),
                h.series_id.map(|v| v.to_string()).into(),
                detail_patch.to_string().into(),
            ],
        ))
        .await
        .map_err(DocumentError::storage)?;
    if res.rows_affected() == 0 {
        return Err(DocumentError::version_conflict("document", h.header_id));
    }
    Ok(())
}

/// The issue transition — every issued fact lands in one UPDATE under
/// the row lock (the guard enforces completeness).
#[allow(clippy::too_many_arguments)]
pub async fn mark_issued(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    header_id: &Uuid,
    expected_version: i64,
    series_id: &Uuid,
    document_number: &str,
    fiscal_year_key: &str,
    sequence_number: i64,
    accounting_date: &AccountingDate,
    issue_date: &AccountingDate,
    calc_version: &str,
    policy_version: &str,
    snapshot_digest: &str,
    snapshot_object_key: &str,
    evidence_id: &Uuid,
    issued_command_id: &Uuid,
    issued_by_kind: &str,
    issued_by_id: &Uuid,
    journal_id: Option<&Uuid>,
    totals: &super::calc::CalculatedDocument,
) -> Result<(), DocumentError> {
    let res = tx
        .execute(ru::stmt(
            "UPDATE commercial_headers_v2 SET \
               status = 'ISSUED', series_id = $4::uuid, \
               document_number = $5::varchar, fiscal_year_key = $6::varchar, \
               sequence_number = $7, accounting_date = $8::date, \
               issue_date = $9::date, calc_version = $10::varchar, \
               policy_version = $11::varchar, snapshot_digest = $12::text, \
               snapshot_object_key = $13::varchar, evidence_id = $14::uuid, \
               issued_command_id = $15::uuid, issued_at = NOW(), \
               issued_by_kind = $16::varchar, issued_by_id = $17::uuid, \
               journal_id = $18::uuid, \
               extended_total = $19::numeric, discount_total = $20::numeric, \
               net_total = $21::numeric, tax_total = $22::numeric, \
               gross_total = $23::numeric, rounding_residual = $24::numeric, \
               updated_at = NOW(), row_version = row_version + 1 \
             WHERE header_id = $1::uuid AND entity_id = $2::uuid \
               AND status = 'DRAFT' AND row_version = $3",
            vec![
                header_id.to_string().into(),
                entity_id.to_string().into(),
                expected_version.into(),
                series_id.to_string().into(),
                document_number.into(),
                fiscal_year_key.into(),
                sequence_number.into(),
                accounting_date.to_db_string().into(),
                issue_date.to_db_string().into(),
                calc_version.into(),
                policy_version.into(),
                snapshot_digest.into(),
                snapshot_object_key.into(),
                evidence_id.to_string().into(),
                issued_command_id.to_string().into(),
                issued_by_kind.into(),
                issued_by_id.to_string().into(),
                journal_id.map(|v| v.to_string()).into(),
                money(&totals.extended_total),
                money(&totals.discount_total),
                money(&totals.net_total),
                money(&totals.tax_total),
                money(&totals.gross_total),
                money(&totals.residual_net),
            ],
        ))
        .await
        .map_err(DocumentError::storage)?;
    if res.rows_affected() == 0 {
        return Err(DocumentError::version_conflict("document", header_id));
    }
    Ok(())
}

/// ISSUED→VOID — void stamps plus, for cancel-and-replace, the
/// write-once `corrected_by` pointer (the guard allows it in the same
/// write; VOID→VOID is not).
pub async fn mark_void(
    tx: &DatabaseTransaction,
    header_id: &Uuid,
    entity_id: &Uuid,
    void_command_id: &Uuid,
    void_journal_id: Option<&Uuid>,
    reason: &str,
    corrected_by: Option<&Uuid>,
) -> Result<(), DocumentError> {
    let res = tx
        .execute(ru::stmt(
            "UPDATE commercial_headers_v2 SET \
               status = 'VOID', void_command_id = $3::uuid, voided_at = NOW(), \
               void_journal_id = $4::uuid, void_reason = $5::varchar, \
               corrected_by_header_id = $6::uuid, \
               updated_at = NOW(), row_version = row_version + 1 \
             WHERE header_id = $1::uuid AND entity_id = $2::uuid \
               AND status = 'ISSUED'",
            vec![
                header_id.to_string().into(),
                entity_id.to_string().into(),
                void_command_id.to_string().into(),
                void_journal_id.map(|v| v.to_string()).into(),
                reason.into(),
                corrected_by.map(|v| v.to_string()).into(),
            ],
        ))
        .await
        .map_err(DocumentError::storage)?;
    if res.rows_affected() == 0 {
        return Err(DocumentError::version_conflict("document", header_id));
    }
    Ok(())
}

/// Discard — drafts only, hard delete (the one removal path).
pub async fn delete_draft(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    header_id: &Uuid,
    expected_version: i64,
) -> Result<(), DocumentError> {
    // Lines + line taxes first (no cascade — explicit ordering).
    let lines = list_lines(tx, header_id).await?;
    for line in &lines {
        tx.execute(ru::stmt(
            "DELETE FROM commercial_line_taxes WHERE line_id = $1::uuid",
            vec![line.line_id.to_string().into()],
        ))
        .await
        .map_err(DocumentError::storage)?;
        tx.execute(ru::stmt(
            "DELETE FROM commercial_lines_v2 WHERE line_id = $1::uuid",
            vec![line.line_id.to_string().into()],
        ))
        .await
        .map_err(DocumentError::storage)?;
    }
    let res = tx
        .execute(ru::stmt(
            "DELETE FROM commercial_headers_v2 \
             WHERE header_id = $1::uuid AND entity_id = $2::uuid \
               AND status = 'DRAFT' AND row_version = $3",
            vec![
                header_id.to_string().into(),
                entity_id.to_string().into(),
                expected_version.into(),
            ],
        ))
        .await
        .map_err(DocumentError::storage)?;
    if res.rows_affected() == 0 {
        return Err(DocumentError::version_conflict("document", header_id));
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// lines
// ---------------------------------------------------------------------------

const LINE_COLS: &str = "line_id::text, header_id::text, entity_id::text, ordinal::text, \
    description, catalog_item_id::text, account_id::text, quantity::text, \
    unit_price::text, discount_percent::text, extended::text, \
    line_discount::text, doc_discount_share::text, tax_base::text, \
    net_amount::text, tax_amount::text, gross_amount::text, tax_code, \
    tax_mode, uom_code, source_line_ref, dimension_set_id::text, \
    detail::text, tax_source, determined_tax_code, tax_reason, \
    tax_determination::text, row_version::text";

fn tax_source_from(
    row: &sea_orm::QueryResult,
    col: &str,
) -> Result<Option<TaxSource>, DocumentError> {
    ru::opt_str(row, col)?
        .map(|v| {
            TaxSource::parse(&v).ok_or_else(|| DocumentError::dependency(format!("{col}_decode")))
        })
        .transpose()
}

fn line_from(row: &sea_orm::QueryResult) -> Result<DocumentLine, DocumentError> {
    Ok(DocumentLine {
        line_id: ru::req_uuid(row, "line_id")?,
        header_id: ru::req_uuid(row, "header_id")?,
        entity_id: ru::req_uuid(row, "entity_id")?,
        ordinal: ru::req_i32(row, "ordinal")?,
        description: ru::req_str(row, "description")?,
        catalog_item_id: ru::opt_uuid(row, "catalog_item_id")?,
        account_id: ru::opt_uuid(row, "account_id")?,
        quantity: dec(row, "quantity")?,
        unit_price: dec(row, "unit_price")?,
        discount_percent: dec(row, "discount_percent")?,
        extended: dec(row, "extended")?,
        line_discount: dec(row, "line_discount")?,
        doc_discount_share: dec(row, "doc_discount_share")?,
        tax_base: dec(row, "tax_base")?,
        net_amount: dec(row, "net_amount")?,
        tax_amount: dec(row, "tax_amount")?,
        gross_amount: dec(row, "gross_amount")?,
        tax_code: ru::opt_str(row, "tax_code")?,
        tax_mode: match ru::opt_str(row, "tax_mode")?.as_deref() {
            None => None,
            Some("EXCLUSIVE") => Some(crate::tax::types::TaxMode::Exclusive),
            Some("INCLUSIVE") => Some(crate::tax::types::TaxMode::Inclusive),
            Some(_) => return Err(DocumentError::dependency("tax_mode_decode")),
        },
        uom_code: ru::opt_str(row, "uom_code")?,
        source_line_ref: ru::opt_str(row, "source_line_ref")?,
        dimension_set_id: ru::opt_uuid(row, "dimension_set_id")?,
        detail: ru::opt_json(row, "detail")?.unwrap_or(serde_json::Value::Null),
        tax_source: tax_source_from(row, "tax_source")?,
        determined_tax_code: ru::opt_str(row, "determined_tax_code")?,
        tax_reason: ru::opt_str(row, "tax_reason")?,
        tax_determination: ru::opt_json(row, "tax_determination")?,
        row_version: ru::req_i64(row, "row_version")?,
    })
}

pub async fn list_lines(
    tx: &DatabaseTransaction,
    header_id: &Uuid,
) -> Result<Vec<DocumentLine>, DocumentError> {
    let rows = tx
        .query_all(ru::stmt(
            &format!(
                "SELECT {LINE_COLS} FROM commercial_lines_v2 \
                 WHERE header_id = $1::uuid ORDER BY ordinal"
            ),
            vec![header_id.to_string().into()],
        ))
        .await
        .map_err(DocumentError::storage)?;
    rows.iter().map(line_from).collect()
}

/// Replace the draft's whole line set (delete + insert; the guard allows
/// both while the parent is DRAFT).
pub async fn replace_lines(
    tx: &DatabaseTransaction,
    header_id: &Uuid,
) -> Result<(), DocumentError> {
    let lines = list_lines(tx, header_id).await?;
    for line in &lines {
        tx.execute(ru::stmt(
            "DELETE FROM commercial_line_taxes WHERE line_id = $1::uuid",
            vec![line.line_id.to_string().into()],
        ))
        .await
        .map_err(DocumentError::storage)?;
        tx.execute(ru::stmt(
            "DELETE FROM commercial_lines_v2 WHERE line_id = $1::uuid",
            vec![line.line_id.to_string().into()],
        ))
        .await
        .map_err(DocumentError::storage)?;
    }
    Ok(())
}

/// Insert one line with its computed columns filled and its tax settled: the
/// tax code, source, determined code, reason and determination record come
/// from `settlement` (a line of a tenant with no determining registration is
/// `NOT_DETERMINED` with the caller's code, as before this phase).
#[allow(clippy::too_many_arguments)]
pub async fn insert_line(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    header_id: &Uuid,
    ordinal: i32,
    spec: &DraftLineSpec,
    settlement: &super::draft_tax::LineSettlement,
    calc: &super::calc::CalculatedLine,
    quantity: &Decimal,
    unit_price: &Decimal,
    discount_percent: &Decimal,
) -> Result<Uuid, DocumentError> {
    let line_id = super::digest::line_identity(header_id, ordinal);
    tx.execute(ru::stmt(
        "INSERT INTO commercial_lines_v2 \
         (line_id, header_id, entity_id, ordinal, description, \
          catalog_item_id, account_id, quantity, unit_price, \
          discount_percent, extended, line_discount, doc_discount_share, \
          tax_base, net_amount, tax_amount, gross_amount, tax_code, \
          tax_mode, uom_code, source_line_ref, dimension_set_id, detail, \
          tax_source, determined_tax_code, tax_reason, tax_determination) \
         VALUES ($1::uuid, $2::uuid, $3::uuid, $4, $5::text, $6::uuid, \
                 $7::uuid, $8::numeric, $9::numeric, $10::numeric, \
                 $11::numeric, $12::numeric, $13::numeric, $14::numeric, \
                 $15::numeric, $16::numeric, $17::numeric, $18::varchar, \
                 $19::varchar, $20::varchar, $21::varchar, $22::uuid, \
                 $23::jsonb, $24::varchar, $25::varchar, $26::text, $27::jsonb)",
        vec![
            line_id.to_string().into(),
            header_id.to_string().into(),
            entity_id.to_string().into(),
            ordinal.into(),
            spec.description.clone().into(),
            spec.catalog_item_id.map(|v| v.to_string()).into(),
            spec.account_id.map(|v| v.to_string()).into(),
            quantity.to_string().into(),
            unit_price.to_string().into(),
            discount_percent.to_string().into(),
            money(&calc.extended),
            money(&calc.line_discount),
            money(&calc.doc_discount_share),
            money(&calc.tax_base),
            money(&calc.net),
            money(&calc.tax),
            money(&calc.gross),
            settlement.settled.code.clone().into(),
            calc.tax_mode_applied
                .map(|m| match m {
                    crate::tax::types::TaxMode::Exclusive => "EXCLUSIVE",
                    crate::tax::types::TaxMode::Inclusive => "INCLUSIVE",
                })
                .into(),
            spec.uom_code.clone().into(),
            spec.source_line_ref.clone().into(),
            spec.dimension_set_id.map(|v| v.to_string()).into(),
            super::input_credit::line_detail(&spec.tax)
                .to_string()
                .into(),
            settlement.settled.source.as_str().into(),
            settlement.settled.determined_code.clone().into(),
            settlement.settled.reason.clone().into(),
            settlement.record.to_string().into(),
        ],
    ))
    .await
    .map_err(DocumentError::storage)?;
    Ok(line_id)
}

/// Rewrite a saved draft line's tax in place after its settlement changed
/// (requirement 3.9): the code, source, determined code, reason and record,
/// and the computed columns the new code changes. Allowed while the parent is
/// `DRAFT` (the line guard freezes an issued document's lines).
pub async fn update_line_tax(
    tx: &DatabaseTransaction,
    line_id: &Uuid,
    settlement: &super::draft_tax::LineSettlement,
    calc: &super::calc::CalculatedLine,
) -> Result<(), DocumentError> {
    tx.execute(ru::stmt(
        "UPDATE commercial_lines_v2 SET \
           tax_code = $2::varchar, tax_source = $3::varchar, \
           determined_tax_code = $4::varchar, tax_reason = $5::text, \
           tax_determination = $6::jsonb, tax_mode = $7::varchar, \
           tax_base = $8::numeric, net_amount = $9::numeric, \
           tax_amount = $10::numeric, gross_amount = $11::numeric, \
           row_version = row_version + 1 \
         WHERE line_id = $1::uuid",
        vec![
            line_id.to_string().into(),
            settlement.settled.code.clone().into(),
            settlement.settled.source.as_str().into(),
            settlement.settled.determined_code.clone().into(),
            settlement.settled.reason.clone().into(),
            settlement.record.to_string().into(),
            calc.tax_mode_applied
                .map(|m| match m {
                    crate::tax::types::TaxMode::Exclusive => "EXCLUSIVE",
                    crate::tax::types::TaxMode::Inclusive => "INCLUSIVE",
                })
                .into(),
            money(&calc.tax_base),
            money(&calc.net),
            money(&calc.tax),
            money(&calc.gross),
        ],
    ))
    .await
    .map_err(DocumentError::storage)?;
    Ok(())
}

/// The per-component tax snapshot for one line, stamped with the code's
/// identity and the line's provenance. `book_tax_amount` is the component's
/// tax in `book_currency` (the posted figure): the document-currency amount
/// itself for a functional-currency document.
#[allow(clippy::too_many_arguments)]
pub async fn insert_line_tax(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    header_id: &Uuid,
    line_id: &Uuid,
    component_ordinal: i32,
    tax_code: &str,
    component: &super::calc::TaxComponentCalc,
    direction: &str,
    stamp: &super::stamp::LineTaxStamp,
    book_tax_amount: &Decimal,
    book_currency: &str,
    charge_basis: super::calc::ChargeBasis,
) -> Result<(), DocumentError> {
    let id = super::digest::line_tax_identity(line_id, component_ordinal);
    let credit = stamp.credit.as_ref();
    tx.execute(ru::stmt(
        "INSERT INTO commercial_line_taxes \
         (line_tax_id, line_id, header_id, entity_id, component_ordinal, \
          tax_code, component_name, rate, account_number, tax_amount, \
          jurisdiction, registration_id, tax_code_id, pack_id, pack_version, \
          direction, supply, place_of_supply, hsn_sac, tax_category, \
          tax_source, book_tax_amount, book_currency, charge_basis, \
          offset_account_number, itc_eligibility, itc_blocked, itc_rule_key, \
          itc_reason, itc_unevaluated, itc_overridden, itc_override_reason) \
         VALUES ($1::uuid, $2::uuid, $3::uuid, $4::uuid, $5, $6::varchar, \
                 $7::varchar, $8::varchar, $9::varchar, $10::numeric, \
                 $11::varchar, $12::uuid, $13::uuid, $14::varchar, \
                 $15::varchar, $16::varchar, $17::varchar, $18::varchar, \
                 $19::varchar, $20::varchar, $21::varchar, $22::numeric, \
                 $23::varchar, $24::varchar, $25::varchar, $26::varchar, \
                 $27::boolean, $28::varchar, $29::varchar, $30::jsonb, \
                 $31::boolean, $32::varchar)",
        vec![
            id.to_string().into(),
            line_id.to_string().into(),
            header_id.to_string().into(),
            entity_id.to_string().into(),
            component_ordinal.into(),
            tax_code.into(),
            component.name.clone().into(),
            component.rate.clone().into(),
            component.account_number.clone().into(),
            money(&component.tax_amount),
            stamp.jurisdiction.clone().into(),
            stamp.registration_id.clone().into(),
            stamp.tax_code_id.clone().into(),
            stamp.pack_id.clone().into(),
            stamp.pack_version.clone().into(),
            direction.into(),
            stamp.supply.clone().into(),
            stamp.place_of_supply.clone().into(),
            stamp.hsn_sac.clone().into(),
            stamp.tax_category.clone().into(),
            stamp.tax_source.map(|s| s.as_str()).into(),
            money(book_tax_amount),
            book_currency.into(),
            charge_basis.as_str().into(),
            // Only a self-assessed component has an input side of its own.
            match charge_basis {
                super::calc::ChargeBasis::ReverseCharge => {
                    component.offset_account_number.clone().into()
                }
                super::calc::ChargeBasis::Supplier => Option::<String>::None.into(),
            },
            credit.map(|c| c.token()).into(),
            credit.map(|c| c.blocked).into(),
            credit.and_then(|c| c.rule_key.clone()).into(),
            credit.and_then(|c| c.reason.clone()).into(),
            credit
                .map(|c| serde_json::json!(c.unevaluated).to_string())
                .into(),
            credit.is_some_and(|c| c.overridden).into(),
            credit.and_then(|c| c.override_reason.clone()).into(),
        ],
    ))
    .await
    .map_err(DocumentError::storage)?;
    Ok(())
}

const LINE_TAX_COLS: &str = "line_tax_id::text, line_id::text, header_id::text, \
    entity_id::text, component_ordinal::text, tax_code, component_name, rate, \
    account_number, tax_amount::text, jurisdiction, registration_id::text, \
    tax_code_id::text, pack_id, pack_version, direction, supply, \
    place_of_supply, hsn_sac, tax_category, tax_source, \
    book_tax_amount::text, book_currency, charge_basis, offset_account_number, \
    itc_eligibility, itc_blocked, itc_rule_key, itc_reason, itc_overridden, \
    itc_override_reason";

fn line_tax_from(row: &sea_orm::QueryResult) -> Result<LineTax, DocumentError> {
    Ok(LineTax {
        line_tax_id: ru::req_uuid(row, "line_tax_id")?,
        line_id: ru::req_uuid(row, "line_id")?,
        header_id: ru::req_uuid(row, "header_id")?,
        entity_id: ru::req_uuid(row, "entity_id")?,
        component_ordinal: ru::req_i32(row, "component_ordinal")?,
        tax_code: ru::req_str(row, "tax_code")?,
        component_name: ru::req_str(row, "component_name")?,
        rate: ru::req_str(row, "rate")?,
        account_number: ru::req_str(row, "account_number")?,
        tax_amount: dec(row, "tax_amount")?,
        jurisdiction: ru::opt_str(row, "jurisdiction")?,
        registration_id: ru::opt_uuid(row, "registration_id")?,
        tax_code_id: ru::opt_uuid(row, "tax_code_id")?,
        pack_id: ru::opt_str(row, "pack_id")?,
        pack_version: ru::opt_str(row, "pack_version")?,
        direction: ru::opt_str(row, "direction")?,
        supply: ru::opt_str(row, "supply")?,
        place_of_supply: ru::opt_str(row, "place_of_supply")?,
        hsn_sac: ru::opt_str(row, "hsn_sac")?,
        tax_category: ru::opt_str(row, "tax_category")?,
        tax_source: tax_source_from(row, "tax_source")?,
        book_tax_amount: opt_dec(row, "book_tax_amount")?,
        book_currency: ru::opt_str(row, "book_currency")?,
        charge_basis: ru::req_str(row, "charge_basis")?,
        offset_account_number: ru::opt_str(row, "offset_account_number")?,
        itc_eligibility: ru::opt_str(row, "itc_eligibility")?,
        itc_blocked: row
            .try_get::<Option<bool>>("", "itc_blocked")
            .map_err(DocumentError::storage)?,
        itc_rule_key: ru::opt_str(row, "itc_rule_key")?,
        itc_reason: ru::opt_str(row, "itc_reason")?,
        itc_overridden: row
            .try_get::<bool>("", "itc_overridden")
            .map_err(DocumentError::storage)?,
        itc_override_reason: ru::opt_str(row, "itc_override_reason")?,
    })
}

/// The document's tax component rows, in line then component order.
pub async fn list_line_taxes(
    tx: &DatabaseTransaction,
    header_id: &Uuid,
) -> Result<Vec<LineTax>, DocumentError> {
    let rows = tx
        .query_all(ru::stmt(
            &format!(
                "SELECT {LINE_TAX_COLS} FROM commercial_line_taxes t \
                 WHERE header_id = $1::uuid \
                 ORDER BY (SELECT ordinal FROM commercial_lines_v2 l \
                           WHERE l.line_id = t.line_id), component_ordinal"
            ),
            vec![header_id.to_string().into()],
        ))
        .await
        .map_err(DocumentError::storage)?;
    rows.iter().map(line_tax_from).collect()
}

// ---------------------------------------------------------------------------
// counter (the transactional numbering mechanism, §10.4)
// ---------------------------------------------------------------------------

/// Allocate the next sequence under the counter's row lock inside this
/// transaction: ensure the row exists, then `UPDATE … RETURNING` — the
/// lock is held to commit/rollback, so a failed issue never consumes the
/// number. NEVER `MAX(number)+1`; never a PG sequence.
pub async fn allocate_number(
    tx: &DatabaseTransaction,
    series: &DocumentSeries,
    fiscal_year_key: &str,
    command_id: &Uuid,
) -> Result<(String, i64), DocumentError> {
    tx.execute(ru::stmt(
        "INSERT INTO commercial_series_counters \
         (series_id, fiscal_year_key, next_number, allocated_by) \
         VALUES ($1::uuid, $2::varchar, $3, $4::uuid) \
         ON CONFLICT (series_id, fiscal_year_key) DO NOTHING",
        vec![
            series.series_id.to_string().into(),
            fiscal_year_key.into(),
            series.next_number_start.into(),
            command_id.to_string().into(),
        ],
    ))
    .await
    .map_err(DocumentError::storage)?;
    let row = tx
        .query_one(ru::stmt(
            "UPDATE commercial_series_counters SET \
               next_number = next_number + 1, allocated_by = $3::uuid, \
               updated_at = NOW() \
             WHERE series_id = $1::uuid AND fiscal_year_key = $2::varchar \
             RETURNING (next_number - 1)::text AS allocated",
            vec![
                series.series_id.to_string().into(),
                fiscal_year_key.into(),
                command_id.to_string().into(),
            ],
        ))
        .await
        .map_err(DocumentError::storage)?
        .ok_or_else(|| DocumentError::dependency("counter_after_insert"))?;
    let seq = ru::req_i64(&row, "allocated")?;
    // Rendered number: prefix + digits (unpadded — the sequence value is
    // the invariant; prefix is presentation).
    let number = format!("{}{}", series.prefix, seq);
    Ok((number, seq))
}

// ---------------------------------------------------------------------------
// schedules / credits / fulfillments
// ---------------------------------------------------------------------------

#[allow(clippy::too_many_arguments)]
pub async fn insert_schedule(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    header_id: &Uuid,
    seq: i32,
    due_date: &AccountingDate,
    amount: &Decimal,
    early_discount_percent: Option<&Decimal>,
    early_discount_before: Option<&AccountingDate>,
) -> Result<Uuid, DocumentError> {
    let id = super::digest::schedule_identity(header_id, seq);
    tx.execute(ru::stmt(
        "INSERT INTO commercial_document_schedules \
         (schedule_id, entity_id, header_id, seq, due_date, amount, \
          early_discount_percent, early_discount_before) \
         VALUES ($1::uuid, $2::uuid, $3::uuid, $4, $5::date, $6::numeric, \
                 $7::numeric, $8::date)",
        vec![
            id.to_string().into(),
            entity_id.to_string().into(),
            header_id.to_string().into(),
            seq.into(),
            due_date.to_db_string().into(),
            money(amount),
            dec_param(early_discount_percent.copied()),
            early_discount_before.map(|d| d.to_db_string()).into(),
        ],
    ))
    .await
    .map_err(DocumentError::storage)?;
    Ok(id)
}

/// Void flips the document's still-open schedule rows to CANCELLED — a
/// voided document's original amount must not remain due for settlement.
/// SETTLED rows are history and stay (the trigger makes them terminal).
pub async fn cancel_schedules(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    header_id: &Uuid,
) -> Result<(), DocumentError> {
    tx.execute(ru::stmt(
        "UPDATE commercial_document_schedules \
         SET state = 'CANCELLED', row_version = row_version + 1, \
             updated_at = NOW() \
         WHERE header_id = $1::uuid AND entity_id = $2::uuid AND state = 'OPEN'",
        vec![header_id.to_string().into(), entity_id.to_string().into()],
    ))
    .await
    .map_err(DocumentError::storage)?;
    Ok(())
}

/// Persist the issued snapshot's canonical bytes — the header/evidence
/// locator (`source_object_key`) resolves to this row. `payload` is the
/// exact canonical JSON text (not JSONB — byte order is part of the
/// digest's contract).
#[allow(clippy::too_many_arguments)]
pub async fn insert_snapshot(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    header_id: &Uuid,
    document_kind: &str,
    document_number: &str,
    snapshot_digest: &str,
    object_key: &str,
    payload: &str,
    issued_command_id: &Uuid,
) -> Result<(), DocumentError> {
    tx.execute(ru::stmt(
        "INSERT INTO commercial_document_snapshots \
         (header_id, entity_id, document_kind, document_number, \
          snapshot_digest, object_key, payload, issued_command_id) \
         VALUES ($1::uuid, $2::uuid, $3::varchar, $4::varchar, \
                 $5::char(64), $6::varchar, $7::text, $8::uuid)",
        vec![
            header_id.to_string().into(),
            entity_id.to_string().into(),
            document_kind.into(),
            document_number.into(),
            snapshot_digest.into(),
            object_key.into(),
            payload.into(),
            issued_command_id.to_string().into(),
        ],
    ))
    .await
    .map_err(DocumentError::storage)?;
    Ok(())
}

#[allow(clippy::too_many_arguments)]
pub async fn insert_credit_link(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    credit_header_id: &Uuid,
    target_header_id: Option<&Uuid>,
    applied_amount: &Decimal,
    currency: &str,
    reason: Option<&str>,
    command_id: &Uuid,
) -> Result<Uuid, DocumentError> {
    let key = format!(
        "{credit_header_id}:{}",
        target_header_id
            .map(|v| v.to_string())
            .unwrap_or_else(|| "independent".into())
    );
    let credit_id = super::digest::credit_identity(&key);
    tx.execute(ru::stmt(
        "INSERT INTO commercial_document_credits \
         (credit_id, entity_id, credit_header_id, target_header_id, \
          applied_amount, currency, reason, command_id) \
         VALUES ($1::uuid, $2::uuid, $3::uuid, $4::uuid, $5::numeric, \
                 $6::varchar, $7::varchar, $8::uuid) \
         ON CONFLICT (credit_header_id, target_header_id) DO NOTHING",
        vec![
            credit_id.to_string().into(),
            entity_id.to_string().into(),
            credit_header_id.to_string().into(),
            target_header_id.map(|v| v.to_string()).into(),
            money(applied_amount),
            currency.into(),
            reason.into(),
            command_id.to_string().into(),
        ],
    ))
    .await
    .map_err(DocumentError::storage)?;
    Ok(credit_id)
}

pub async fn insert_fulfillment(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    header_id: &Uuid,
    quantity_ordered: &Decimal,
) -> Result<(), DocumentError> {
    let id = super::digest::fulfillment_identity(header_id);
    tx.execute(ru::stmt(
        "INSERT INTO commercial_document_fulfillments \
         (fulfillment_id, entity_id, header_id, state, quantity_ordered) \
         VALUES ($1::uuid, $2::uuid, $3::uuid, 'NOT_STARTED', $4::numeric) \
         ON CONFLICT (header_id) DO NOTHING",
        vec![
            id.to_string().into(),
            entity_id.to_string().into(),
            header_id.to_string().into(),
            quantity_ordered.to_string().into(),
        ],
    ))
    .await
    .map_err(DocumentError::storage)?;
    Ok(())
}

pub async fn get_fulfillment_for_update(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    header_id: &Uuid,
) -> Result<Option<DocumentFulfillment>, DocumentError> {
    // An invoice's fulfilment row is the first lock of every delivery against
    // that invoice, as the order header is for a sales order.
    lock_trace::note(LockEvent::Header {
        table: "commercial_document_fulfillments",
        id: *header_id,
    });
    let row = tx
        .query_one(ru::stmt(
            "SELECT fulfillment_id::text, entity_id::text, header_id::text, \
                    state, quantity_ordered::text, quantity_fulfilled::text, \
                    fulfilled_command_id::text, fulfilled_at, \
                    cancelled_command_id::text, cancelled_at, row_version::text \
             FROM commercial_document_fulfillments \
             WHERE header_id = $1::uuid AND entity_id = $2::uuid FOR UPDATE",
            vec![header_id.to_string().into(), entity_id.to_string().into()],
        ))
        .await
        .map_err(DocumentError::storage)?;
    row.map(|r| {
        Ok(DocumentFulfillment {
            fulfillment_id: ru::req_uuid(&r, "fulfillment_id")?,
            entity_id: ru::req_uuid(&r, "entity_id")?,
            header_id: ru::req_uuid(&r, "header_id")?,
            state: FulfillmentState::parse(&ru::req_str(&r, "state")?)
                .ok_or_else(|| DocumentError::dependency("fulfillment_state_decode"))?,
            quantity_ordered: dec(&r, "quantity_ordered")?,
            quantity_fulfilled: dec(&r, "quantity_fulfilled")?,
            fulfilled_command_id: ru::opt_uuid(&r, "fulfilled_command_id")?,
            fulfilled_at: ru::ts(&r, "fulfilled_at"),
            cancelled_command_id: ru::opt_uuid(&r, "cancelled_command_id")?,
            cancelled_at: ru::ts(&r, "cancelled_at"),
            row_version: ru::req_i64(&r, "row_version")?,
        })
    })
    .transpose()
}

/// Advance fulfillment — PARTIAL/FULFILLED writes quantity progress;
/// CANCELLED stamps the cancel fields. Terminal states are enforced by
/// the trigger; the optimistic version gates concurrency.
pub async fn update_fulfillment(
    tx: &DatabaseTransaction,
    f: &DocumentFulfillment,
    new_state: FulfillmentState,
    quantity_fulfilled: &Decimal,
    command_id: &Uuid,
) -> Result<(), DocumentError> {
    let res = match new_state {
        FulfillmentState::Cancelled => {
            tx.execute(ru::stmt(
                "UPDATE commercial_document_fulfillments SET \
                   state = 'CANCELLED', cancelled_command_id = $4::uuid, \
                   cancelled_at = NOW(), updated_at = NOW(), \
                   row_version = row_version + 1 \
                 WHERE fulfillment_id = $1::uuid AND entity_id = $2::uuid \
                   AND row_version = $3 \
                   AND state NOT IN ('FULFILLED', 'CANCELLED')",
                vec![
                    f.fulfillment_id.to_string().into(),
                    f.entity_id.to_string().into(),
                    f.row_version.into(),
                    command_id.to_string().into(),
                ],
            ))
            .await
        }
        _ => {
            tx.execute(ru::stmt(
                "UPDATE commercial_document_fulfillments SET \
                   state = $5::varchar, quantity_fulfilled = $6::numeric, \
                   fulfilled_command_id = $4::uuid, \
                   fulfilled_at = CASE WHEN $5::varchar = 'FULFILLED' \
                                      THEN NOW() ELSE fulfilled_at END, \
                   updated_at = NOW(), row_version = row_version + 1 \
                 WHERE fulfillment_id = $1::uuid AND entity_id = $2::uuid \
                   AND row_version = $3 \
                   AND state NOT IN ('FULFILLED', 'CANCELLED')",
                vec![
                    f.fulfillment_id.to_string().into(),
                    f.entity_id.to_string().into(),
                    f.row_version.into(),
                    command_id.to_string().into(),
                    new_state.as_str().into(),
                    quantity_fulfilled.to_string().into(),
                ],
            ))
            .await
        }
    }
    .map_err(DocumentError::storage)?;
    if res.rows_affected() == 0 {
        return Err(DocumentError::version_conflict(
            "fulfillment",
            f.fulfillment_id,
        ));
    }
    Ok(())
}

/// A party id that was merged into another resolves to the survivor, so a
/// stale id never starts a document on a merged-away record (spec party-item-data
/// 3.5). Nothing already stored is rewritten; only the id a NEW or edited draft
/// is given changes. A schema without `party_aliases` (a tenant that has not
/// applied the merge migration yet) leaves the id as it is.
pub async fn resolve_party_alias(
    tx: &DatabaseTransaction,
    party_id: Uuid,
) -> Result<Uuid, DocumentError> {
    let has = tx
        .query_one(ru::stmt(
            "SELECT to_regclass('party_aliases') IS NOT NULL AS has",
            vec![],
        ))
        .await?
        .map(|r| r.try_get::<bool>("", "has").unwrap_or(false))
        .unwrap_or(false);
    if !has {
        return Ok(party_id);
    }
    let row = tx
        .query_one(ru::stmt(
            "SELECT resolve_party($1::uuid)::text AS id",
            vec![party_id.to_string().into()],
        ))
        .await?;
    match row {
        Some(r) => Ok(ru::req_uuid(&r, "id")?),
        None => Ok(party_id),
    }
}

/// Whether this tenant has the sales-order tables (a tenant that applied only
/// the document lane has not).
pub async fn has_sales_orders(tx: &DatabaseTransaction) -> Result<bool, DocumentError> {
    Ok(tx
        .query_one(ru::stmt(
            "SELECT to_regclass('sales_order_lines') IS NOT NULL AS has",
            vec![],
        ))
        .await?
        .map(|r| r.try_get::<bool>("", "has").unwrap_or(false))
        .unwrap_or(false))
}

/// What the customer holds of each named sales-order line, delivered less
/// returned, with the rows locked in the order every sales command takes them:
/// per order (in id order) the order header `FOR UPDATE`, then that order's
/// named lines by `seq`. An invoice issue therefore queues behind a delivery or
/// return on the same order instead of deadlocking with it, and two invoices
/// for one order line issue one after the other. A line of another entity, or
/// an unknown one, is absent.
pub async fn lock_sales_lines_held(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    sales_line_ids: &[Uuid],
) -> Result<std::collections::HashMap<Uuid, Decimal>, DocumentError> {
    let ids: Vec<String> = sales_line_ids.iter().map(Uuid::to_string).collect();
    let orders = tx
        .query_all(ru::stmt(
            "SELECT DISTINCT sales_order_id::text AS id FROM sales_order_lines \
             WHERE entity_id = $1::uuid AND sales_line_id = ANY($2::uuid[]) ORDER BY id",
            vec![entity_id.to_string().into(), ids.clone().into()],
        ))
        .await?;
    let mut held = std::collections::HashMap::new();
    for order in &orders {
        let order_id = ru::req_uuid(order, "id")?;
        lock_trace::note(LockEvent::Header {
            table: "sales_orders",
            id: order_id,
        });
        tx.execute(ru::stmt(
            "SELECT 1 FROM sales_orders \
             WHERE entity_id = $1::uuid AND sales_order_id = $2::uuid FOR UPDATE",
            vec![entity_id.to_string().into(), order_id.to_string().into()],
        ))
        .await?;
        let lines = tx
            .query_all(ru::stmt(
                "SELECT sales_line_id::text AS id, seq::text AS seq, \
                        (delivered_qty - returned_qty)::text AS held \
                 FROM sales_order_lines \
                 WHERE entity_id = $1::uuid AND sales_order_id = $2::uuid \
                   AND sales_line_id = ANY($3::uuid[]) \
                 ORDER BY sales_order_lines.seq FOR UPDATE",
                vec![
                    entity_id.to_string().into(),
                    order_id.to_string().into(),
                    ids.clone().into(),
                ],
            ))
            .await?;
        for line in &lines {
            let id = ru::req_uuid(line, "id")?;
            lock_trace::note(LockEvent::Line {
                table: "sales_order_lines",
                id,
                seq: ru::req_i32(line, "seq")?,
            });
            let qty = ru::req_str(line, "held")?
                .parse()
                .map_err(|_| DocumentError::dependency("held_decode"))?;
            held.insert(id, qty);
        }
    }
    Ok(held)
}

/// Per `source_line_ref`, the quantity other ISSUED invoices bill. A draft
/// commits nothing, so it does not count here; it is checked when it issues.
pub async fn issued_quantities_by_ref(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    except_header_id: &Uuid,
    refs: &[String],
) -> Result<std::collections::HashMap<String, Decimal>, DocumentError> {
    let found = tx
        .query_all(ru::stmt(
            "SELECT l.source_line_ref AS source_line_ref, SUM(l.quantity)::text AS qty \
             FROM commercial_lines_v2 l \
             JOIN commercial_headers_v2 h ON h.header_id = l.header_id \
             WHERE l.entity_id = $1::uuid \
               AND l.source_line_ref LIKE 'sales-line:%' \
               AND l.source_line_ref = ANY($2::text[]) \
               AND h.document_kind = 'INVOICE' AND h.status = 'ISSUED' \
               AND h.header_id <> $3::uuid \
             GROUP BY l.source_line_ref",
            vec![
                entity_id.to_string().into(),
                refs.to_vec().into(),
                except_header_id.to_string().into(),
            ],
        ))
        .await?;
    found
        .iter()
        .map(|r| {
            let qty = ru::req_str(r, "qty")?
                .parse()
                .map_err(|_| DocumentError::dependency("qty_decode"))?;
            Ok((ru::req_str(r, "source_line_ref")?, qty))
        })
        .collect()
}
