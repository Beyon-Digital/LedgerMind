//! Tenant-scoped contacts service — CUSTOMER/VENDOR reference data backing
//! the commercial-documents domain (invoices/bills).
//!
//! Contacts are reference rows, not event-sourced aggregates: writes go
//! straight through `db::routing` inside the acting tenant's scoped
//! transaction, the same pattern the tax-pack seed path uses for
//! `chart_of_accounts`. `commercial_documents.contact_id` FKs here, so rows
//! deactivate (`is_active=false`) instead of hard-deleting once documents
//! reference them.

use sea_orm::{DbBackend, Statement};
use uuid::Uuid;

use crate::accounting::service::scoped;
use crate::accounting::{AccountingError, JournalValidationError};
use crate::auth::TenantContext;
use crate::db::DbRegistry;

/// A contact row in the acting tenant's scope.
#[derive(Debug, Clone, serde::Serialize)]
pub struct Contact {
    pub id: String,
    pub kind: String,
    pub name: String,
    pub email: Option<String>,
    pub phone: Option<String>,
    pub notes: String,
    pub is_active: bool,
}

/// Create payload for `POST /api/v1/contacts`.
#[derive(Debug, serde::Deserialize)]
pub struct ContactSpec {
    pub kind: String,
    pub name: String,
    #[serde(default)]
    pub email: Option<String>,
    #[serde(default)]
    pub phone: Option<String>,
    #[serde(default)]
    pub notes: Option<String>,
}

/// Update payload for `PATCH /api/v1/contacts/{id}` — absent fields are left
/// untouched (`COALESCE` semantics); present-but-null clears nullable fields
/// the same way, so the only way to clear email/phone today is an empty
/// string (matching the spec's free-form semantics).
#[derive(Debug, serde::Deserialize)]
pub struct ContactPatch {
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub email: Option<String>,
    #[serde(default)]
    pub phone: Option<String>,
    #[serde(default)]
    pub notes: Option<String>,
    #[serde(default)]
    pub is_active: Option<bool>,
}

fn validation(field: &str, message: impl Into<String>) -> AccountingError {
    AccountingError::Validation(JournalValidationError {
        field: field.to_string(),
        message: message.into(),
    })
}

fn normalize_kind(kind: &str) -> Result<String, AccountingError> {
    let k = kind.trim().to_uppercase();
    match k.as_str() {
        "CUSTOMER" | "VENDOR" => Ok(k),
        _ => Err(validation("kind", "kind must be CUSTOMER or VENDOR")),
    }
}

fn normalize_name(name: &str) -> Result<String, AccountingError> {
    let n = name.trim().to_string();
    if n.is_empty() {
        return Err(validation("name", "name must not be empty"));
    }
    if n.chars().count() > 255 {
        return Err(validation("name", "name must be at most 255 characters"));
    }
    Ok(n)
}

fn check_len(value: &Option<String>, field: &str, max: usize) -> Result<(), AccountingError> {
    if let Some(v) = value {
        if v.chars().count() > max {
            return Err(validation(
                field,
                format!("{field} must be at most {max} characters"),
            ));
        }
    }
    Ok(())
}

fn map_row(row: &sea_orm::QueryResult) -> Result<Contact, AccountingError> {
    Ok(Contact {
        id: row.try_get("", "id").map_err(AccountingError::storage)?,
        kind: row.try_get("", "kind").map_err(AccountingError::storage)?,
        name: row.try_get("", "name").map_err(AccountingError::storage)?,
        email: row.try_get("", "email").map_err(AccountingError::storage)?,
        phone: row.try_get("", "phone").map_err(AccountingError::storage)?,
        notes: row.try_get("", "notes").map_err(AccountingError::storage)?,
        is_active: row
            .try_get("", "is_active")
            .map_err(AccountingError::storage)?,
    })
}

const CONTACT_COLUMNS: &str = "id::text AS id, kind, name, email, phone, notes, is_active";

/// Contacts in the acting tenant's scope, optionally filtered by kind
/// (`CUSTOMER`|`VENDOR`), ordered by the `(kind, name, id)` index.
pub async fn list_contacts(
    registry: &DbRegistry,
    ctx: &TenantContext,
    kind: Option<String>,
) -> Result<Vec<Contact>, AccountingError> {
    let kind = match kind {
        Some(k) => Some(normalize_kind(&k)?),
        None => None,
    };
    scoped(registry, ctx, move |tx| {
        Box::pin(async move {
            let statement = match &kind {
                Some(k) => Statement::from_sql_and_values(
                    DbBackend::Postgres,
                    format!(
                        "SELECT {CONTACT_COLUMNS} FROM contacts \
                         WHERE kind = $1::varchar ORDER BY kind ASC, name ASC, id ASC"
                    ),
                    [k.clone().into()],
                ),
                None => Statement::from_string(
                    DbBackend::Postgres,
                    format!(
                        "SELECT {CONTACT_COLUMNS} FROM contacts \
                         ORDER BY kind ASC, name ASC, id ASC"
                    ),
                ),
            };
            let rows = crate::db::observe::query_all(tx, statement)
                .await
                .map_err(AccountingError::storage)?;
            rows.iter().map(map_row).collect()
        })
    })
    .await
}

/// One contact by id; `None` when absent (or foreign — schema scoping makes
/// cross-tenant rows unreachable, so `None` never leaks existence).
pub async fn get_contact(
    registry: &DbRegistry,
    ctx: &TenantContext,
    id: Uuid,
) -> Result<Option<Contact>, AccountingError> {
    scoped(registry, ctx, move |tx| {
        Box::pin(async move {
            let row = crate::db::observe::query_one(
                tx,
                Statement::from_sql_and_values(
                    DbBackend::Postgres,
                    format!("SELECT {CONTACT_COLUMNS} FROM contacts WHERE id = $1::uuid"),
                    [id.into()],
                ),
            )
            .await
            .map_err(AccountingError::storage)?;
            row.map(|r| map_row(&r)).transpose()
        })
    })
    .await
}

/// Insert a contact; returns the stored row.
pub async fn create_contact(
    registry: &DbRegistry,
    ctx: &TenantContext,
    spec: &ContactSpec,
) -> Result<Contact, AccountingError> {
    let kind = normalize_kind(&spec.kind)?;
    let name = normalize_name(&spec.name)?;
    check_len(&spec.email, "email", 255)?;
    check_len(&spec.phone, "phone", 63)?;
    let email = spec.email.clone();
    let phone = spec.phone.clone();
    let notes = spec.notes.clone().unwrap_or_default();
    scoped(registry, ctx, move |tx| {
        Box::pin(async move {
            let row = crate::db::observe::query_one(
                tx,
                Statement::from_sql_and_values(
                    DbBackend::Postgres,
                    format!(
                        "INSERT INTO contacts (kind, name, email, phone, notes) \
                         VALUES ($1::varchar, $2::varchar, $3::varchar, $4::varchar, $5::text) \
                         RETURNING {CONTACT_COLUMNS}"
                    ),
                    [
                        kind.into(),
                        name.into(),
                        email.into(),
                        phone.into(),
                        notes.into(),
                    ],
                ),
            )
            .await
            .map_err(AccountingError::storage)?;
            let row = row.ok_or_else(|| {
                AccountingError::Persistence(crate::errors::PersistenceError::Storage(
                    "contacts INSERT returned no row".to_string(),
                ))
            })?;
            map_row(&row)
        })
    })
    .await
}

/// Patch a contact; `None` when the id is absent in the acting tenant's
/// scope (maps to 404 at the REST layer).
pub async fn update_contact(
    registry: &DbRegistry,
    ctx: &TenantContext,
    id: Uuid,
    patch: &ContactPatch,
) -> Result<Option<Contact>, AccountingError> {
    if let Some(name) = &patch.name {
        normalize_name(name)?;
    }
    check_len(&patch.email, "email", 255)?;
    check_len(&patch.phone, "phone", 63)?;
    let name = patch.name.clone().map(|n| n.trim().to_string());
    let email = patch.email.clone();
    let phone = patch.phone.clone();
    let notes = patch.notes.clone();
    let is_active = patch.is_active;
    scoped(registry, ctx, move |tx| {
        Box::pin(async move {
            let row = crate::db::observe::query_one(
                tx,
                Statement::from_sql_and_values(
                    DbBackend::Postgres,
                    format!(
                        "UPDATE contacts SET \
                           name = COALESCE($2::varchar, name), \
                           email = COALESCE($3::varchar, email), \
                           phone = COALESCE($4::varchar, phone), \
                           notes = COALESCE($5::text, notes), \
                           is_active = COALESCE($6::boolean, is_active), \
                           updated_at = NOW() \
                         WHERE id = $1::uuid \
                         RETURNING {CONTACT_COLUMNS}"
                    ),
                    [
                        id.into(),
                        name.into(),
                        email.into(),
                        phone.into(),
                        notes.into(),
                        is_active.into(),
                    ],
                ),
            )
            .await
            .map_err(AccountingError::storage)?;
            row.map(|r| map_row(&r)).transpose()
        })
    })
    .await
}
