//! Payment terms — the per-entity code table document lanes resolve
//! (§10.1 minimum models). Keyed by (entity, code); a re-upsert under
//! the same code with different material bumps `row_version`.

use sea_orm::{ConnectionTrait, DatabaseTransaction};
use uuid::Uuid;

use super::digest;
use super::error::MasterDataError;
use super::rowutil;
use super::types::{PaymentTerms, TermsSpec};
use crate::finance::commands::uow::Invocation;

fn terms_from_row(row: sea_orm::QueryResult) -> Result<PaymentTerms, MasterDataError> {
    Ok(PaymentTerms {
        payment_terms_id: rowutil::req_uuid(
            rowutil::opt_str(&row, "payment_terms_id")?,
            "payment_terms_id",
        )?,
        entity_id: rowutil::req_uuid(rowutil::opt_str(&row, "entity_id")?, "entity_id")?,
        code: rowutil::req_str(&row, "code")?,
        label: rowutil::req_str(&row, "label")?,
        due_days: rowutil::req_i32(&row, "due_days")?,
        discount_percent: rowutil::opt_str(&row, "discount_percent")?,
        discount_days: rowutil::opt_i64(&row, "discount_days")?.map(|v| v as i32),
        created_at: rowutil::ts(&row, "created_at")
            .ok_or_else(|| MasterDataError::dependency("created_at_missing"))?,
        updated_at: rowutil::ts(&row, "updated_at")
            .ok_or_else(|| MasterDataError::dependency("updated_at_missing"))?,
        row_version: rowutil::req_i64(&row, "row_version")?,
    })
}

const TERMS_SELECT: &str =
    "SELECT payment_terms_id::text, entity_id::text, code, label, due_days::text, \
     discount_percent::text, discount_days::text, created_at, updated_at, \
     row_version::text FROM payment_terms";

/// Fetch payment terms by (entity, code).
pub async fn get(
    tx: &DatabaseTransaction,
    entity_id: Uuid,
    code: &str,
) -> Result<Option<PaymentTerms>, MasterDataError> {
    tx.query_one(rowutil::stmt(
        &format!("{TERMS_SELECT} WHERE entity_id = $1::uuid AND code = $2"),
        vec![entity_id.to_string().into(), code.into()],
    ))
    .await?
    .map(terms_from_row)
    .transpose()
}

/// `commercial.terms.upsert` — code-keyed upsert in the command tx.
pub async fn upsert(
    tx: &DatabaseTransaction,
    inv: &Invocation,
    spec: &TermsSpec,
) -> Result<PaymentTerms, MasterDataError> {
    if spec.code.trim().is_empty()
        || spec.code.len() > 31
        || spec.label.trim().is_empty()
        || spec.label.len() > 127
        || spec.due_days < 0
        || spec.discount_days.is_some_and(|d| d < 0)
        || (spec.discount_days.is_some() && spec.discount_percent.is_none())
    {
        return Err(MasterDataError::forbidden("invalid_payment_terms"));
    }
    let entity_id = inv.context.entity_id();
    let terms_id = digest::payment_terms_identity(&entity_id, &spec.code);
    tx.execute(rowutil::stmt(
        "INSERT INTO payment_terms (payment_terms_id, entity_id, code, label, due_days, \
         discount_percent, discount_days) \
         VALUES ($1::uuid, $2::uuid, $3, $4, $5, $6::numeric, $7) \
         ON CONFLICT (entity_id, code) DO UPDATE SET \
            label = EXCLUDED.label, due_days = EXCLUDED.due_days, \
            discount_percent = EXCLUDED.discount_percent, \
            discount_days = EXCLUDED.discount_days, updated_at = NOW(), \
            row_version = payment_terms.row_version + 1",
        vec![
            terms_id.to_string().into(),
            entity_id.to_string().into(),
            spec.code.clone().into(),
            spec.label.clone().into(),
            spec.due_days.into(),
            spec.discount_percent.clone().into(),
            spec.discount_days.into(),
        ],
    ))
    .await?;
    get(tx, entity_id, &spec.code)
        .await?
        .ok_or_else(|| MasterDataError::dependency("payment_terms_readback"))
}
