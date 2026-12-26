//! While an intent is in an exported file its bills are spoken for: the bank
//! may already be paying them. Every path that lowers or ends what is owed on a
//! bill asks here first, after locking the bill (requirement 3.1).
//!
//! The answers are plain reasons so the payables, documents and settlements
//! lanes can each raise them as their own refusal.

use rust_decimal::Decimal;
use sea_orm::{ConnectionTrait, DatabaseTransaction, DbBackend, DbErr, QueryResult, Statement};
use uuid::Uuid;

fn stmt(sql: &str, params: Vec<sea_orm::Value>) -> Statement {
    Statement::from_sql_and_values(DbBackend::Postgres, sql, params)
}

fn text(row: &QueryResult, column: &str) -> Result<Option<String>, DbErr> {
    row.try_get::<Option<String>>("", column)
}

/// The open run (`DRAFT` or `EXPORTED`) an intent is in.
pub async fn open_run_of(
    tx: &DatabaseTransaction,
    intent_id: Uuid,
) -> Result<Option<String>, DbErr> {
    tx.query_one(stmt(
        "SELECT run_id::text AS run_id FROM payment_run_lines \
         WHERE intent_id = $1::uuid AND state IN ('INCLUDED','IN_FILE') LIMIT 1",
        vec![intent_id.to_string().into()],
    ))
    .await?
    .map(|row| row.try_get("", "run_id"))
    .transpose()
}

/// How much of a bill is in exported files, and one of those runs.
pub async fn in_file(
    tx: &DatabaseTransaction,
    entity_id: Uuid,
    open_item_id: Uuid,
) -> Result<(Decimal, Option<String>), DbErr> {
    let row = tx
        .query_one(stmt(
            "SELECT COALESCE(SUM((t->>'amount')::numeric), 0)::text AS held, \
                    MIN(l.run_id::text) AS run_id \
               FROM payment_intents i \
               CROSS JOIN LATERAL jsonb_array_elements(i.targets) t \
               LEFT JOIN payment_run_lines l ON l.intent_id = i.intent_id AND l.state = 'IN_FILE' \
              WHERE i.entity_id = $1::uuid AND i.lifecycle = 'RELEASED_TO_FILE' \
                AND i.targets @> jsonb_build_array(jsonb_build_object('open_item_id', $2::text)) \
                AND t->>'open_item_id' = $2::text",
            vec![
                entity_id.to_string().into(),
                open_item_id.to_string().into(),
            ],
        ))
        .await?
        .ok_or_else(|| DbErr::RecordNotFound("in_file".into()))?;
    let held = text(&row, "held")?
        .and_then(|h| h.parse().ok())
        .ok_or_else(|| DbErr::Type("held".into()))?;
    Ok((held, text(&row, "run_id")?))
}

/// Why `amount` of a bill with `open_amount` outstanding may not be cleared,
/// written off or closed now; `None` when it may. The caller holds the bill's
/// row lock, which exporting takes too.
pub async fn clearing_blocked(
    tx: &DatabaseTransaction,
    entity_id: Uuid,
    open_item_id: Uuid,
    amount: Decimal,
    open_amount: Decimal,
) -> Result<Option<String>, DbErr> {
    let (held, run_id) = in_file(tx, entity_id, open_item_id).await?;
    Ok((held > Decimal::ZERO && amount > open_amount - held)
        .then(|| format!("in_payment_file:{}", run_id.unwrap_or_default())))
}

/// Why the bill a document raised may not be voided now. Locks the bill.
pub async fn void_blocked(
    tx: &DatabaseTransaction,
    entity_id: Uuid,
    header_id: Uuid,
) -> Result<Option<String>, DbErr> {
    let bills = tx
        .query_all(stmt(
            "SELECT open_item_id::text AS id FROM ap_open_items \
             WHERE entity_id = $1::uuid AND origin_header_id = $2::uuid \
             ORDER BY open_item_id FOR UPDATE",
            vec![entity_id.to_string().into(), header_id.to_string().into()],
        ))
        .await?;
    for bill in &bills {
        let id: String = bill.try_get("", "id")?;
        let id = Uuid::parse_str(&id).map_err(|e| DbErr::Type(e.to_string()))?;
        let (held, run_id) = in_file(tx, entity_id, id).await?;
        if held > Decimal::ZERO {
            return Ok(Some(format!(
                "in_payment_file:{}",
                run_id.unwrap_or_default()
            )));
        }
    }
    Ok(None)
}
