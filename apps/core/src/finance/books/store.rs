//! Row IO for the secondary-books lane — `book` profiles (the E02
//! `currency`/`policy_version` columns), treatment maps + rules, the
//! append-only `book_effect_sources` provenance spine, and
//! `book_initializations` evidence rows.
//!
//! Every read/write here runs inside the caller's tenant transaction — the
//! command kernel owns the boundary; these functions only ever see an
//! in-flight `DatabaseTransaction`.

use std::collections::BTreeMap;

use sea_orm::{ConnectionTrait, DatabaseTransaction, Statement};
use uuid::Uuid;

use crate::finance::context::{self, AccountingDate, FiscalPeriod, PeriodState};
use crate::finance::context::{BookKind, BookLifecycle, CurrencyCode};

use super::error::BooksError;
use super::types::{BookProfile, MapStatus, Treatment, TreatmentMap, TreatmentRule};

fn uuid_param(id: &Uuid) -> sea_orm::Value {
    id.to_string().into()
}

fn parse_uuid(s: &str) -> Result<Uuid, BooksError> {
    Uuid::parse_str(s).map_err(|_| BooksError::retryable("uuid_decode"))
}

fn get_uuid(row: &sea_orm::QueryResult, col: &str) -> Result<Uuid, BooksError> {
    let s: String = row
        .try_get("", col)
        .map_err(|e| BooksError::retryable(format!("uuid_decode:{e}")))?;
    parse_uuid(&s)
}

// ---------------------------------------------------------------------------
// Book profiles — `books` + the E02 `currency`/`policy_version` columns.
// ---------------------------------------------------------------------------

/// Read a book with its E02 attributes. `currency`/`policy_version` are
/// `None` on pre-E02 PRIMARY rows (callers fall back to the entity's
/// functional currency).
pub async fn book_profile(
    tx: &DatabaseTransaction,
    book_id: Uuid,
) -> Result<Option<BookProfile>, BooksError> {
    let row = tx
        .query_one(Statement::from_sql_and_values(
            sea_orm::DatabaseBackend::Postgres,
            "SELECT id::text, entity_id::text, code, name, kind, lifecycle, \
             version, currency, policy_version \
             FROM books WHERE id = $1::uuid",
            [uuid_param(&book_id)],
        ))
        .await?;
    row.map(|r| row_to_profile(&r)).transpose()
}

/// Insert a SECONDARY book in `DRAFT` with its declared currency and
/// policy version. `UNIQUE(entity_id, code)` keeps codes stable.
pub async fn create_secondary(
    tx: &DatabaseTransaction,
    book_id: Uuid,
    entity_id: Uuid,
    code: &str,
    name: &str,
    currency: &CurrencyCode,
    policy_version: &str,
) -> Result<(), BooksError> {
    tx.execute(Statement::from_sql_and_values(
        sea_orm::DatabaseBackend::Postgres,
        "INSERT INTO books (id, entity_id, code, name, kind, lifecycle, \
         currency, policy_version) \
         VALUES ($1::uuid, $2::uuid, $3, $4, 'SECONDARY', 'DRAFT', $5, $6)",
        [
            uuid_param(&book_id),
            uuid_param(&entity_id),
            code.into(),
            name.into(),
            currency.as_str().into(),
            policy_version.into(),
        ],
    ))
    .await?;
    Ok(())
}

/// Flip a DRAFT SECONDARY book to `ACTIVE` — serialized on the book's
/// calendar guard (the same serialization `context::activate_book` uses),
/// so activation cannot interleave with a calendar rewrite.
pub async fn activate_secondary(
    tx: &DatabaseTransaction,
    entity_id: Uuid,
    book_id: Uuid,
    expected_version: i32,
) -> Result<BookProfile, BooksError> {
    context::lock_calendar_guard(tx, book_id).await?;
    let book = book_profile(tx, book_id)
        .await?
        .ok_or_else(|| BooksError::not_found("books", book_id))?;
    if book.entity_id != entity_id {
        return Err(BooksError::not_found("books", book_id));
    }
    if book.version != expected_version {
        return Err(BooksError::version_conflict("books", book_id));
    }
    if book.kind != BookKind::Secondary {
        return Err(BooksError::forbidden("activate_not_secondary"));
    }
    if book.lifecycle != BookLifecycle::Draft {
        return Err(BooksError::forbidden(format!(
            "book_lifecycle:{}",
            book.lifecycle.as_str()
        )));
    }
    tx.execute(Statement::from_sql_and_values(
        sea_orm::DatabaseBackend::Postgres,
        "UPDATE books SET lifecycle = 'ACTIVE', version = version + 1, \
         updated_at = NOW() WHERE id = $1::uuid AND lifecycle = 'DRAFT' \
         AND kind = 'SECONDARY'",
        [uuid_param(&book_id)],
    ))
    .await?;
    book_profile(tx, book_id)
        .await?
        .ok_or_else(|| BooksError::not_found("books", book_id))
}

// ---------------------------------------------------------------------------
// Treatment maps + rules.
// ---------------------------------------------------------------------------

/// Insert one immutable treatment-map version (`DRAFT`).
#[allow(clippy::too_many_arguments)]
pub async fn insert_map(
    tx: &DatabaseTransaction,
    map_id: Uuid,
    entity_id: Uuid,
    source_kind: &str,
    version: i32,
    name: &str,
    description: &str,
    created_command_id: Uuid,
    created_by_kind: &str,
    created_by_id: Uuid,
) -> Result<(), BooksError> {
    tx.execute(Statement::from_sql_and_values(
        sea_orm::DatabaseBackend::Postgres,
        "INSERT INTO book_treatment_maps \
         (treatment_map_id, entity_id, source_kind, version, status, name, \
         description, created_command_id, created_by_kind, created_by_id) \
         VALUES ($1::uuid, $2::uuid, $3, $4, 'DRAFT', $5, $6, $7::uuid, $8, $9::uuid)",
        [
            uuid_param(&map_id),
            uuid_param(&entity_id),
            source_kind.into(),
            version.into(),
            name.into(),
            description.into(),
            uuid_param(&created_command_id),
            created_by_kind.into(),
            uuid_param(&created_by_id),
        ],
    ))
    .await?;
    Ok(())
}

/// Insert one treatment rule under a map.
pub async fn insert_rule(
    tx: &DatabaseTransaction,
    rule_id: Uuid,
    map_id: Uuid,
    book_id: Uuid,
    ordinal: i32,
    treatment: Treatment,
    account_map: &BTreeMap<String, String>,
) -> Result<(), BooksError> {
    tx.execute(Statement::from_sql_and_values(
        sea_orm::DatabaseBackend::Postgres,
        "INSERT INTO book_treatment_rules \
         (rule_id, treatment_map_id, book_id, ordinal, treatment, account_map) \
         VALUES ($1::uuid, $2::uuid, $3::uuid, $4, $5, $6::jsonb)",
        [
            uuid_param(&rule_id),
            uuid_param(&map_id),
            uuid_param(&book_id),
            ordinal.into(),
            treatment.as_str().into(),
            serde_json::to_value(account_map)
                .map_err(|e| BooksError::retryable(format!("account_map_encode:{e}")))?
                .into(),
        ],
    ))
    .await?;
    Ok(())
}

/// Fetch a treatment map by id.
pub async fn get_map(
    tx: &DatabaseTransaction,
    map_id: Uuid,
) -> Result<Option<TreatmentMap>, BooksError> {
    let row = tx
        .query_one(Statement::from_sql_and_values(
            sea_orm::DatabaseBackend::Postgres,
            "SELECT treatment_map_id::text, entity_id::text, source_kind, \
             version, status, name, description, row_version \
             FROM book_treatment_maps WHERE treatment_map_id = $1::uuid",
            [uuid_param(&map_id)],
        ))
        .await?;
    row.map(|r| row_to_map(&r)).transpose()
}

/// Fetch a map `FOR UPDATE` (activation/retirement serialization).
pub async fn get_map_for_update(
    tx: &DatabaseTransaction,
    map_id: Uuid,
) -> Result<Option<TreatmentMap>, BooksError> {
    let row = tx
        .query_one(Statement::from_sql_and_values(
            sea_orm::DatabaseBackend::Postgres,
            "SELECT treatment_map_id::text, entity_id::text, source_kind, \
             version, status, name, description, row_version \
             FROM book_treatment_maps WHERE treatment_map_id = $1::uuid \
             FOR UPDATE",
            [uuid_param(&map_id)],
        ))
        .await?;
    row.map(|r| row_to_map(&r)).transpose()
}

/// The entity's ACTIVE map for a source kind (at most one — the partial
/// unique index guarantees it).
pub async fn active_map_for(
    tx: &DatabaseTransaction,
    entity_id: Uuid,
    source_kind: &str,
) -> Result<Option<TreatmentMap>, BooksError> {
    let row = tx
        .query_one(Statement::from_sql_and_values(
            sea_orm::DatabaseBackend::Postgres,
            "SELECT treatment_map_id::text, entity_id::text, source_kind, \
             version, status, name, description, row_version \
             FROM book_treatment_maps \
             WHERE entity_id = $1::uuid AND source_kind = $2 AND status = 'ACTIVE'",
            [uuid_param(&entity_id), source_kind.into()],
        ))
        .await?;
    row.map(|r| row_to_map(&r)).transpose()
}

/// Activate a DRAFT map and retire the currently-ACTIVE map for the same
/// (entity, source_kind) — one `UPDATE` pair inside the caller's
/// transaction, both steps guarded by the row trigger.
pub async fn activate_map(
    tx: &DatabaseTransaction,
    map: &TreatmentMap,
) -> Result<Option<Uuid>, BooksError> {
    // Retire the incumbent first — the partial unique index on ACTIVE
    // (entity, source_kind) forbids two live maps, so the retire must land
    // before the activate in the same transaction.
    let prior = active_map_for(tx, map.entity_id, &map.source_kind).await?;
    let retired = match prior {
        Some(p) if p.treatment_map_id != map.treatment_map_id => {
            tx.execute(Statement::from_sql_and_values(
                sea_orm::DatabaseBackend::Postgres,
                "UPDATE book_treatment_maps SET status = 'RETIRED', \
                 row_version = row_version + 1, updated_at = NOW() \
                 WHERE treatment_map_id = $1::uuid AND status = 'ACTIVE'",
                [uuid_param(&p.treatment_map_id)],
            ))
            .await?;
            Some(p.treatment_map_id)
        }
        _ => None,
    };
    tx.execute(Statement::from_sql_and_values(
        sea_orm::DatabaseBackend::Postgres,
        "UPDATE book_treatment_maps SET status = 'ACTIVE', \
         row_version = row_version + 1, updated_at = NOW() \
         WHERE treatment_map_id = $1::uuid AND status = 'DRAFT'",
        [uuid_param(&map.treatment_map_id)],
    ))
    .await?;
    Ok(retired)
}

/// Load a map's rules (all of its books), sorted by `book_id` — the same
/// order the UoW's `FOR SHARE` period guards take.
pub async fn rules_for(
    tx: &DatabaseTransaction,
    map_id: Uuid,
) -> Result<Vec<TreatmentRule>, BooksError> {
    let rows = tx
        .query_all(Statement::from_sql_and_values(
            sea_orm::DatabaseBackend::Postgres,
            "SELECT rule_id::text, treatment_map_id::text, book_id::text, \
             ordinal, treatment, account_map::text AS account_map \
             FROM book_treatment_rules WHERE treatment_map_id = $1::uuid \
             ORDER BY book_id, ordinal",
            [uuid_param(&map_id)],
        ))
        .await?;
    rows.iter().map(row_to_rule).collect()
}

fn row_to_map(row: &sea_orm::QueryResult) -> Result<TreatmentMap, BooksError> {
    let status: String = row
        .try_get("", "status")
        .map_err(|e| BooksError::retryable(format!("map_decode:{e}")))?;
    Ok(TreatmentMap {
        treatment_map_id: get_uuid(row, "treatment_map_id")?,
        entity_id: get_uuid(row, "entity_id")?,
        source_kind: row
            .try_get("", "source_kind")
            .map_err(|e| BooksError::retryable(format!("map_decode:{e}")))?,
        version: row
            .try_get("", "version")
            .map_err(|e| BooksError::retryable(format!("map_decode:{e}")))?,
        status: MapStatus::parse(&status)
            .ok_or_else(|| BooksError::retryable("map_status_decode"))?,
        name: row
            .try_get("", "name")
            .map_err(|e| BooksError::retryable(format!("map_decode:{e}")))?,
        description: row
            .try_get("", "description")
            .map_err(|e| BooksError::retryable(format!("map_decode:{e}")))?,
        row_version: row
            .try_get("", "row_version")
            .map_err(|e| BooksError::retryable(format!("map_decode:{e}")))?,
    })
}

fn row_to_rule(row: &sea_orm::QueryResult) -> Result<TreatmentRule, BooksError> {
    let treatment: String = row
        .try_get("", "treatment")
        .map_err(|e| BooksError::retryable(format!("rule_decode:{e}")))?;
    let raw_map: String = row
        .try_get("", "account_map")
        .map_err(|e| BooksError::retryable(format!("rule_decode:{e}")))?;
    let account_map: BTreeMap<String, String> = serde_json::from_str(&raw_map)
        .map_err(|e| BooksError::retryable(format!("account_map_decode:{e}")))?;
    Ok(TreatmentRule {
        rule_id: get_uuid(row, "rule_id")?,
        treatment_map_id: get_uuid(row, "treatment_map_id")?,
        book_id: get_uuid(row, "book_id")?,
        ordinal: row
            .try_get("", "ordinal")
            .map_err(|e| BooksError::retryable(format!("rule_decode:{e}")))?,
        treatment: Treatment::parse(&treatment)
            .ok_or_else(|| BooksError::retryable("treatment_decode"))?,
        account_map,
    })
}

// ---------------------------------------------------------------------------
// Effect provenance — append-only.
// ---------------------------------------------------------------------------

/// Link a produced journal to its business source + treatment-map version
/// (+ bound FX rate when the leg converted). Written for every journal the
/// lane produces — primary legs included.
#[allow(clippy::too_many_arguments)]
pub async fn insert_effect_source(
    tx: &DatabaseTransaction,
    journal_id: Uuid,
    book_id: Uuid,
    entity_id: Uuid,
    source_kind: &str,
    source_id: &str,
    treatment_map_id: Option<Uuid>,
    treatment_map_version: Option<i32>,
    rule_id: Option<Uuid>,
    rate_version_id: Option<Uuid>,
    rate_id: Option<Uuid>,
    command_id: Uuid,
) -> Result<(), BooksError> {
    tx.execute(Statement::from_sql_and_values(
        sea_orm::DatabaseBackend::Postgres,
        "INSERT INTO book_effect_sources \
         (journal_id, book_id, entity_id, source_kind, source_id, \
         treatment_map_id, treatment_map_version, rule_id, \
         rate_version_id, rate_id, command_id) \
         VALUES ($1::uuid, $2::uuid, $3::uuid, $4, $5, $6::uuid, $7, \
         $8::uuid, $9::uuid, $10::uuid, $11::uuid)",
        [
            uuid_param(&journal_id),
            uuid_param(&book_id),
            uuid_param(&entity_id),
            source_kind.into(),
            source_id.into(),
            treatment_map_id.map(|u| u.to_string()).into(),
            treatment_map_version.into(),
            rule_id.map(|u| u.to_string()).into(),
            rate_version_id.map(|u| u.to_string()).into(),
            rate_id.map(|u| u.to_string()).into(),
            uuid_param(&command_id),
        ],
    ))
    .await?;
    Ok(())
}

// ---------------------------------------------------------------------------
// Book initializations.
// ---------------------------------------------------------------------------

/// Record the applied initialization — the declared opening evidence the
/// book activated under.
#[allow(clippy::too_many_arguments)]
pub async fn insert_initialization(
    tx: &DatabaseTransaction,
    initialization_id: Uuid,
    entity_id: Uuid,
    book_id: Uuid,
    procedure: &str,
    procedure_version: &str,
    manifest_digest: &str,
    source_ref: &str,
    approval_id: Uuid,
    journal_id: Option<Uuid>,
    command_id: Uuid,
) -> Result<(), BooksError> {
    tx.execute(Statement::from_sql_and_values(
        sea_orm::DatabaseBackend::Postgres,
        "INSERT INTO book_initializations \
         (initialization_id, entity_id, book_id, procedure, \
         procedure_version, manifest_digest, source_ref, approval_id, \
         status, journal_id, created_command_id) \
         VALUES ($1::uuid, $2::uuid, $3::uuid, $4, $5, $6, $7, $8::uuid, \
         'APPLIED', $9::uuid, $10::uuid)",
        [
            uuid_param(&initialization_id),
            uuid_param(&entity_id),
            uuid_param(&book_id),
            procedure.into(),
            procedure_version.into(),
            manifest_digest.into(),
            source_ref.into(),
            uuid_param(&approval_id),
            journal_id.map(|u| u.to_string()).into(),
            uuid_param(&command_id),
        ],
    ))
    .await?;
    Ok(())
}

/// Whether a book already has an applied initialization.
pub async fn has_initialization(
    tx: &DatabaseTransaction,
    book_id: Uuid,
) -> Result<bool, BooksError> {
    let row = tx
        .query_one(Statement::from_sql_and_values(
            sea_orm::DatabaseBackend::Postgres,
            "SELECT initialization_id::text AS id FROM book_initializations \
             WHERE book_id = $1::uuid",
            [uuid_param(&book_id)],
        ))
        .await?;
    Ok(row.is_some())
}

// ---------------------------------------------------------------------------
// Covering-period evaluation — per book.
// ---------------------------------------------------------------------------

/// Evaluate the covering period for `book_id` inside `periods` (the rows
/// `context::period_guard_for` already returned under `FOR SHARE`) — the
/// book's own period must exist and accept posting (`OPEN` only).
pub fn evaluate_covering(
    periods: &[FiscalPeriod],
    book_id: Uuid,
    date: &AccountingDate,
) -> Result<FiscalPeriod, BooksError> {
    let period = periods
        .iter()
        .find(|p| p.book_id == book_id)
        .ok_or_else(|| {
            BooksError::period_closed(format!(
                "no_covering_period:{book_id}:{}",
                date.to_db_string()
            ))
        })?;
    if period.state != PeriodState::Open {
        return Err(
            context::ContextError::period_not_open(period.id, period.state.as_str()).into(),
        );
    }
    Ok(period.clone())
}

fn row_to_profile(row: &sea_orm::QueryResult) -> Result<BookProfile, BooksError> {
    let kind: String = row
        .try_get("", "kind")
        .map_err(|e| BooksError::retryable(format!("book_decode:{e}")))?;
    let lifecycle: String = row
        .try_get("", "lifecycle")
        .map_err(|e| BooksError::retryable(format!("book_decode:{e}")))?;
    let currency: Option<String> = row
        .try_get("", "currency")
        .map_err(|e| BooksError::retryable(format!("book_decode:{e}")))?;
    Ok(BookProfile {
        id: get_uuid(row, "id")?,
        entity_id: get_uuid(row, "entity_id")?,
        code: row
            .try_get("", "code")
            .map_err(|e| BooksError::retryable(format!("book_decode:{e}")))?,
        name: row
            .try_get("", "name")
            .map_err(|e| BooksError::retryable(format!("book_decode:{e}")))?,
        kind: match kind.as_str() {
            "PRIMARY" => BookKind::Primary,
            "SECONDARY" => BookKind::Secondary,
            _ => return Err(BooksError::retryable("book_kind_decode")),
        },
        lifecycle: match lifecycle.as_str() {
            "DRAFT" => BookLifecycle::Draft,
            "ACTIVE" => BookLifecycle::Active,
            "ARCHIVED" => BookLifecycle::Archived,
            _ => return Err(BooksError::retryable("book_lifecycle_decode")),
        },
        version: row
            .try_get("", "version")
            .map_err(|e| BooksError::retryable(format!("book_decode:{e}")))?,
        currency: currency
            .as_deref()
            .map(CurrencyCode::parse)
            .transpose()
            .map_err(|e| BooksError::invalid_currency(format!("book_currency:{:?}", e)))?,
        policy_version: row
            .try_get("", "policy_version")
            .map_err(|e| BooksError::retryable(format!("book_decode:{e}")))?,
    })
}
