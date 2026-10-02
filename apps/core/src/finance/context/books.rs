//! `books` — named journals/ledger contexts per entity (handoff §5.2).
//!
//! Invariants enforced here and at the database level:
//! - **exactly one ACTIVE PRIMARY book per entity** — pre-checked, then
//!   guaranteed by the partial unique index
//!   `UNIQUE(entity_id) WHERE kind='PRIMARY' AND lifecycle='ACTIVE'`; a
//!   racing concurrent activation surfaces as `RETRYABLE_CONFLICT` from the
//!   unique-violation translation, never a duplicate.
//! - **SECONDARY books stay disabled** (ADR-0009, gate E02): creating one
//!   fails with `FEATURE_UNAVAILABLE` until the pack is enabled.
//! - activation requires the entity's [`lock_calendar_guard`] row so a book
//!   cannot go live mid calendar rewrite — same serialization the fiscal
//!   calendar uses (§5.4: "edits serialize on a book/calendar guard row").

use sea_orm::{ConnectionTrait, DatabaseTransaction, Statement};
use uuid::Uuid;

use super::calendar::lock_calendar_guard;
use super::entity;
use super::error::ContextError;

/// Book kind — PRIMARY is always allowed; SECONDARY is gated off (ADR-0009).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BookKind {
    Primary,
    Secondary,
}

impl BookKind {
    pub fn as_str(&self) -> &'static str {
        match self {
            BookKind::Primary => "PRIMARY",
            BookKind::Secondary => "SECONDARY",
        }
    }

    fn parse(s: &str) -> Result<BookKind, ContextError> {
        match s {
            "PRIMARY" => Ok(BookKind::Primary),
            "SECONDARY" => Ok(BookKind::Secondary),
            _ => Err(ContextError::retryable("book_kind_decode")),
        }
    }
}

/// Book lifecycle — DRAFT until activated; ARCHIVED is terminal.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BookLifecycle {
    Draft,
    Active,
    Archived,
}

impl BookLifecycle {
    pub fn as_str(&self) -> &'static str {
        match self {
            BookLifecycle::Draft => "DRAFT",
            BookLifecycle::Active => "ACTIVE",
            BookLifecycle::Archived => "ARCHIVED",
        }
    }

    fn parse(s: &str) -> Result<BookLifecycle, ContextError> {
        match s {
            "DRAFT" => Ok(BookLifecycle::Draft),
            "ACTIVE" => Ok(BookLifecycle::Active),
            "ARCHIVED" => Ok(BookLifecycle::Archived),
            _ => Err(ContextError::retryable("book_lifecycle_decode")),
        }
    }
}

/// A book row.
#[derive(Debug, Clone, PartialEq)]
pub struct Book {
    pub id: Uuid,
    pub entity_id: Uuid,
    pub code: String,
    pub name: String,
    pub kind: BookKind,
    pub lifecycle: BookLifecycle,
    pub version: i32,
}

/// Input for [`create_book`].
#[derive(Debug, Clone)]
pub struct NewBook {
    pub entity_id: Uuid,
    /// Stable business code, unique within the entity (e.g. "GL").
    pub code: String,
    pub name: String,
    pub kind: BookKind,
}

/// Create a book in `DRAFT`. SECONDARY books are rejected with
/// `FEATURE_UNAVAILABLE` (`SECONDARY_BOOKS_DISABLED_UNTIL_E02`).
/// `UNIQUE(entity_id, code)` keeps codes stable per entity.
pub async fn create_book(tx: &DatabaseTransaction, input: &NewBook) -> Result<Book, ContextError> {
    if input.kind == BookKind::Secondary {
        return Err(ContextError::secondary_books_disabled());
    }
    if input.code.trim().is_empty() {
        return Err(ContextError::retryable("book_code_empty"));
    }
    tx.execute(Statement::from_sql_and_values(
        sea_orm::DatabaseBackend::Postgres,
        "INSERT INTO books (entity_id, code, name, kind, lifecycle) \
         VALUES ($1::uuid, $2, $3, $4, 'DRAFT')",
        [
            input.entity_id.to_string().into(),
            input.code.clone().into(),
            input.name.clone().into(),
            input.kind.as_str().into(),
        ],
    ))
    .await?;
    get_book_by_code(tx, input.entity_id, &input.code)
        .await?
        .ok_or_else(|| ContextError::retryable("book_insert_readback"))
}

/// Fetch a book by id.
pub async fn get_book(tx: &DatabaseTransaction, id: Uuid) -> Result<Option<Book>, ContextError> {
    let row = tx
        .query_one(Statement::from_sql_and_values(
            sea_orm::DatabaseBackend::Postgres,
            "SELECT id::text, entity_id::text, code, name, kind, lifecycle, version \
             FROM books WHERE id = $1::uuid",
            [id.to_string().into()],
        ))
        .await?;
    row.map(|r| row_to_book(&r)).transpose()
}

/// Fetch a book by `(entity_id, code)`.
pub async fn get_book_by_code(
    tx: &DatabaseTransaction,
    entity_id: Uuid,
    code: &str,
) -> Result<Option<Book>, ContextError> {
    let row = tx
        .query_one(Statement::from_sql_and_values(
            sea_orm::DatabaseBackend::Postgres,
            "SELECT id::text, entity_id::text, code, name, kind, lifecycle, version \
             FROM books WHERE entity_id = $1::uuid AND code = $2",
            [entity_id.to_string().into(), code.into()],
        ))
        .await?;
    row.map(|r| row_to_book(&r)).transpose()
}

/// Activate a DRAFT book.
///
/// Serialization (§5.4): the entity's book/calendar guard row is taken
/// `FOR UPDATE` first, so activation cannot interleave with a calendar
/// rewrite or a competing activation; the existence pre-check then
/// `primary_already_active` early, and the partial unique index
/// `books_one_active_primary` turns any remaining race into
/// `RETRYABLE_CONFLICT` at commit time.
pub async fn activate_book(
    tx: &DatabaseTransaction,
    entity_id: Uuid,
    book_id: Uuid,
    expected_version: i32,
) -> Result<Book, ContextError> {
    lock_calendar_guard(tx, book_id).await?;
    let book = get_book(tx, book_id)
        .await?
        .ok_or_else(|| ContextError::not_found("books", book_id))?;
    if book.entity_id != entity_id {
        return Err(ContextError::not_found("books", book_id));
    }
    if book.version != expected_version {
        return Err(ContextError::version_conflict(
            "books",
            book_id,
            expected_version as i64,
        ));
    }
    if book.lifecycle != BookLifecycle::Draft {
        return Err(ContextError::illegal_transition(
            book.lifecycle.as_str(),
            "ACTIVE",
        ));
    }
    if book.kind == BookKind::Secondary {
        return Err(ContextError::secondary_books_disabled());
    }

    // Pre-check: the unique index is the real guarantee, but report the
    // domain reason (PRIMARY_ALREADY_ACTIVE) instead of a bare conflict when
    // the active primary is already visible to this transaction.
    let active: Option<Uuid> = active_primary_book(tx, entity_id).await?;
    if let Some(other) = active {
        if other != book_id {
            return Err(ContextError::primary_already_active(other));
        }
    }

    // UPDATE ... RETURNING surfaces unique-index violation as DbErr here,
    // which From<DbErr> maps to RETRYABLE_CONFLICT (the racing-insert case).
    tx.execute(Statement::from_sql_and_values(
        sea_orm::DatabaseBackend::Postgres,
        "UPDATE books SET lifecycle = 'ACTIVE', version = version + 1, \
         updated_at = NOW() WHERE id = $1::uuid AND lifecycle = 'DRAFT'",
        [book_id.to_string().into()],
    ))
    .await?;

    get_book(tx, book_id)
        .await?
        .ok_or_else(|| ContextError::not_found("books", book_id))
}

/// The entity's ACTIVE PRIMARY book id, if any.
pub async fn active_primary_book(
    tx: &DatabaseTransaction,
    entity_id: Uuid,
) -> Result<Option<Uuid>, ContextError> {
    let row = tx
        .query_one(Statement::from_sql_and_values(
            sea_orm::DatabaseBackend::Postgres,
            "SELECT id::text FROM books \
             WHERE entity_id = $1::uuid AND kind = 'PRIMARY' AND lifecycle = 'ACTIVE'",
            [entity_id.to_string().into()],
        ))
        .await?;
    match row {
        Some(r) => {
            let id: String = r.try_get("", "id").map_err(ContextError::from)?;
            Uuid::parse_str(&id)
                .map(Some)
                .map_err(|_| ContextError::retryable("book_id_decode"))
        }
        None => Ok(None),
    }
}

/// Provision the entity's primary book end-to-end: create (DRAFT),
/// activate (guard-serialized), point the profile's `primary_book_id`.
/// Called by the provisioning protocol (§5.5) inside one transaction.
pub async fn provision_primary_book(
    tx: &DatabaseTransaction,
    entity_id: Uuid,
    code: &str,
    name: &str,
) -> Result<Book, ContextError> {
    let profile = entity::get_entity_profile(tx, entity_id)
        .await?
        .ok_or_else(|| ContextError::not_found("legal_entity_profile", entity_id))?;
    if let Some(existing) = profile.primary_book_id {
        // Idempotent retry: the provisioning step already ran.
        return get_book(tx, existing)
            .await?
            .ok_or_else(|| ContextError::not_found("books", existing));
    }
    let book = create_book(
        tx,
        &NewBook {
            entity_id,
            code: code.to_string(),
            name: name.to_string(),
            kind: BookKind::Primary,
        },
    )
    .await?;
    let book = activate_book(tx, entity_id, book.id, book.version).await?;
    entity::set_primary_book(tx, entity_id, book.id, profile.version).await?;
    Ok(book)
}

fn row_to_book(row: &sea_orm::QueryResult) -> Result<Book, ContextError> {
    let id: String = row.try_get("", "id").map_err(ContextError::from)?;
    let entity_id: String = row.try_get("", "entity_id").map_err(ContextError::from)?;
    let kind: String = row.try_get("", "kind").map_err(ContextError::from)?;
    let lifecycle: String = row.try_get("", "lifecycle").map_err(ContextError::from)?;
    Ok(Book {
        id: Uuid::parse_str(&id).map_err(|_| ContextError::retryable("book_id_decode"))?,
        entity_id: Uuid::parse_str(&entity_id)
            .map_err(|_| ContextError::retryable("entity_id_decode"))?,
        code: row.try_get("", "code").map_err(ContextError::from)?,
        name: row.try_get("", "name").map_err(ContextError::from)?,
        kind: BookKind::parse(&kind)?,
        lifecycle: BookLifecycle::parse(&lifecycle)?,
        version: row.try_get("", "version").map_err(ContextError::from)?,
    })
}
