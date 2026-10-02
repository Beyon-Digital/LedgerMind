//! Account-role mappings — the ONLY attach point for financial
//! semantics (§25 C01: no account-name heuristics — e.g. never infer
//! AR/AP control accounts from names; the mapping row is explicit).

use sea_orm::{ConnectionTrait, DatabaseTransaction};
use uuid::Uuid;

use super::digest;
use super::error::MasterDataError;
use super::rowutil;
use super::types::{AccountRole, AccountRoleMapping, AccountRoleSpec};
use crate::finance::commands::uow::Invocation;

fn mapping_from_row(row: sea_orm::QueryResult) -> Result<AccountRoleMapping, MasterDataError> {
    Ok(AccountRoleMapping {
        account_role_mapping_id: rowutil::req_uuid(
            rowutil::opt_str(&row, "account_role_mapping_id")?,
            "account_role_mapping_id",
        )?,
        entity_id: rowutil::req_uuid(rowutil::opt_str(&row, "entity_id")?, "entity_id")?,
        book_id: rowutil::req_uuid(rowutil::opt_str(&row, "book_id")?, "book_id")?,
        account_role: AccountRole::parse(&rowutil::req_str(&row, "account_role")?)
            .ok_or_else(|| MasterDataError::dependency("account_role_decode"))?,
        account_id: rowutil::req_uuid(rowutil::opt_str(&row, "account_id")?, "account_id")?,
        currency: rowutil::opt_str(&row, "currency")?,
        priority: rowutil::req_i32(&row, "priority")?,
        created_at: rowutil::ts(&row, "created_at")
            .ok_or_else(|| MasterDataError::dependency("created_at_missing"))?,
        updated_at: rowutil::ts(&row, "updated_at")
            .ok_or_else(|| MasterDataError::dependency("updated_at_missing"))?,
        row_version: rowutil::req_i64(&row, "row_version")?,
    })
}

const MAPPING_SELECT: &str =
    "SELECT account_role_mapping_id::text, entity_id::text, book_id::text, account_role, \
     account_id::text, currency, priority::text, created_at, updated_at, \
     row_version::text FROM account_role_mappings";

/// Resolve the account bound to a role for (book, currency). An
/// exact-currency row wins; else the NULL-currency default row;
/// `priority` then `account_id` break residual ties deterministically.
/// `None` = unconfigured — callers fail closed (an unmapped role is
/// never silently approximated).
pub async fn resolve_account(
    tx: &DatabaseTransaction,
    book_id: Uuid,
    account_role: AccountRole,
    currency: Option<&str>,
) -> Result<Option<Uuid>, MasterDataError> {
    let row = tx
        .query_one(rowutil::stmt(
            "SELECT account_id::text FROM account_role_mappings \
             WHERE book_id = $1::uuid AND account_role = $2 \
               AND (currency = $3 OR currency IS NULL) \
             ORDER BY (currency IS NULL), priority, account_id \
             LIMIT 1",
            vec![
                book_id.to_string().into(),
                account_role.as_str().into(),
                currency.map(|c| c.to_uppercase()).into(),
            ],
        ))
        .await?;
    row.map(|r| rowutil::req_uuid(rowutil::opt_str(&r, "account_id")?, "account_id"))
        .transpose()
}

/// `commercial.account_role.map` — upsert the (book, role, currency) →
/// account binding. The book + account must exist inside this entity;
/// a currency must be ISO-supported when present.
pub async fn upsert(
    tx: &DatabaseTransaction,
    inv: &Invocation,
    spec: &AccountRoleSpec,
) -> Result<AccountRoleMapping, MasterDataError> {
    let entity_id = inv.context.entity_id();
    let book = crate::finance::context::books::get_book(tx, spec.book_id).await?;
    match book {
        Some(b) if b.entity_id == entity_id => {}
        _ => {
            return Err(MasterDataError::not_found("books", spec.book_id));
        }
    }
    // The account must exist and be active (chart_of_accounts is
    // tenant-local — entity isolation lands on the book FK above).
    let account = tx
        .query_one(rowutil::stmt(
            "SELECT is_active::text AS is_active FROM chart_of_accounts WHERE id = $1::uuid",
            vec![spec.account_id.to_string().into()],
        ))
        .await?;
    match account {
        Some(r) => {
            let active = rowutil::opt_str(&r, "is_active")?
                .map(|s| s == "true" || s == "t")
                .unwrap_or(false);
            if !active {
                return Err(MasterDataError::forbidden("account_inactive"));
            }
        }
        None => {
            return Err(MasterDataError::not_found(
                "chart_of_accounts",
                spec.account_id,
            ))
        }
    }
    if let Some(c) = &spec.currency {
        let currency = crate::finance::context::values::CurrencyCode::parse(c)
            .map_err(|_| MasterDataError::forbidden("invalid_currency_code"))?;
        currency
            .metadata()
            .map_err(|_| MasterDataError::feature_unavailable(&format!("currency:{c}")))?;
    }

    let mapping_id = digest::account_role_identity(
        &spec.book_id,
        spec.account_role.as_str(),
        spec.currency.as_deref(),
    );
    let currency_key = spec.currency.as_deref().map(|c| c.to_uppercase());
    // Update-then-guarded-insert: `IS NOT DISTINCT FROM` treats NULL
    // currency as the wildcard row (its uniqueness lives behind the
    // partial index, which has no ON CONFLICT target), so both branches
    // share one upsert path.
    tx.execute(rowutil::stmt(
        "UPDATE account_role_mappings SET account_id = $5::uuid, \
         priority = COALESCE($7, priority), updated_at = NOW(), \
         row_version = row_version + 1 \
         WHERE book_id = $3::uuid AND account_role = $4 \
           AND currency IS NOT DISTINCT FROM $6",
        vec![
            mapping_id.to_string().into(),
            entity_id.to_string().into(),
            spec.book_id.to_string().into(),
            spec.account_role.as_str().into(),
            spec.account_id.to_string().into(),
            currency_key.clone().into(),
            spec.priority.into(),
        ],
    ))
    .await?;
    tx.execute(rowutil::stmt(
        "INSERT INTO account_role_mappings (account_role_mapping_id, entity_id, book_id, \
         account_role, account_id, currency, priority) \
         SELECT $1::uuid, $2::uuid, $3::uuid, $4, $5::uuid, $6, COALESCE($7, 100) \
         WHERE NOT EXISTS ( \
            SELECT 1 FROM account_role_mappings \
            WHERE book_id = $3::uuid AND account_role = $4 \
              AND currency IS NOT DISTINCT FROM $6 \
         )",
        vec![
            mapping_id.to_string().into(),
            entity_id.to_string().into(),
            spec.book_id.to_string().into(),
            spec.account_role.as_str().into(),
            spec.account_id.to_string().into(),
            currency_key.into(),
            spec.priority.into(),
        ],
    ))
    .await?;
    get_by_key(
        tx,
        spec.book_id,
        spec.account_role,
        spec.currency.as_deref(),
    )
    .await?
    .ok_or_else(|| MasterDataError::dependency("account_role_mapping_readback"))
}

/// Fetch the mapping under its business key.
pub async fn get_by_key(
    tx: &DatabaseTransaction,
    book_id: Uuid,
    account_role: AccountRole,
    currency: Option<&str>,
) -> Result<Option<AccountRoleMapping>, MasterDataError> {
    tx.query_one(rowutil::stmt(
        &format!(
            "{MAPPING_SELECT} WHERE book_id = $1::uuid AND account_role = $2 \
             AND currency IS NOT DISTINCT FROM $3"
        ),
        vec![
            book_id.to_string().into(),
            account_role.as_str().into(),
            currency.map(|c| c.to_uppercase()).into(),
        ],
    ))
    .await?
    .map(mapping_from_row)
    .transpose()
}
