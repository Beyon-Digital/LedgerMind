//! Keeping reconciliation sessions consistent with `banking.line.categorize`.
//!
//! A line can be categorised with or without a session over it. The command
//! receipt is the durable fact of the categorisation (append-only, one
//! non-deduplicated success per line), so a session opened later can resolve
//! the line it attaches instead of leaving it `PENDING` forever (a `MATCHED`
//! line can no longer be matched, ignored or adjusted, so the session could
//! never close).

use chrono::NaiveDate;
use rust_decimal::Decimal;
use sea_orm::{ConnectionTrait, DatabaseTransaction};
use uuid::Uuid;

use super::digest as svc_digest;
use super::error::ReconError;
use super::rows;
use super::rowutil::{opt_str, req_str, stmt};
use super::types::*;

/// The command type whose receipts record a categorised line.
pub const OP_CATEGORIZE: &str = "banking.line.categorize";

/// How many days either side of a line's booking date an already posted entry
/// counts as the same money.
pub const RECORDED_WINDOW_DAYS: i32 = 7;

/// The journals that already move `funding` by `signed` (money in positive)
/// within [`RECORDED_WINDOW_DAYS`] of `date` and that no statement line of
/// `account` explains yet: not by a categorisation, a session adjustment or a
/// committed match. Each argument is a SQL expression (a placeholder or an
/// outer column). `review_queue` and `banking.line.categorize` both select from
/// this, so what the queue offers is what the command refuses to post again.
pub(crate) fn recorded_candidates_sql(
    entity: &str,
    account: &str,
    funding: &str,
    signed: &str,
    date: &str,
) -> String {
    format!(
        "SELECT j.id, j.head_seq, j.accounting_date, j.description, j.book_id \
           FROM book_journals j \
           JOIN books k ON k.id = j.book_id AND k.kind = 'PRIMARY' \
          WHERE j.entity_id = {entity} \
            AND j.accounting_date BETWEEN {date} - {RECORDED_WINDOW_DAYS} \
                                      AND {date} + {RECORDED_WINDOW_DAYS} \
            AND (SELECT SUM(jl.debit_amount - jl.credit_amount) FROM book_journal_lines jl \
                  WHERE jl.journal_id = j.id AND jl.account_id = {funding}) = {signed} \
            AND j.reversal_of IS NULL \
            AND NOT EXISTS (SELECT 1 FROM book_journals v WHERE v.reversal_of = j.id) \
            AND NOT EXISTS (SELECT 1 FROM payment_records p \
                             WHERE p.journal_id = j.id AND p.lifecycle = 'REVERSED') \
            AND NOT EXISTS (SELECT 1 FROM command_receipts c \
                              JOIN bank_statement_lines s \
                                ON s.bank_line_id = (c.result->>'bank_line_id')::uuid \
                             WHERE c.operation = '{OP_CATEGORIZE}' AND c.state = 'SUCCEEDED' \
                               AND c.entity_id = j.entity_id \
                               AND c.result->>'journal_id' = j.id::text \
                               AND s.bank_account_id = {account}) \
            AND NOT EXISTS (SELECT 1 FROM recon_adjustments x \
                              JOIN bank_statement_lines s ON s.bank_line_id = x.bank_line_id \
                             WHERE x.journal_id = j.id AND s.bank_account_id = {account}) \
            AND NOT EXISTS (SELECT 1 FROM recon_matches m \
                              JOIN recon_match_lines ml ON ml.match_id = m.match_id \
                              JOIN bank_statement_lines s ON s.bank_line_id = ml.bank_line_id \
                             WHERE m.entity_id = j.entity_id AND m.state = 'COMMITTED' \
                               AND s.bank_account_id = {account} \
                               AND (m.linked_payment_id IN (SELECT p.payment_id \
                                      FROM payment_records p WHERE p.journal_id = j.id) \
                                    OR m.produced->'payments' @> jsonb_build_array( \
                                         jsonb_build_object('journal_id', j.id::text))))"
    )
}

/// An entry already in the books that a statement line can be matched to.
#[derive(Debug, Clone)]
pub struct Recorded {
    pub journal_id: Uuid,
    pub journal_number: i64,
    pub accounting_date: NaiveDate,
    pub description: String,
    pub book_id: Uuid,
    /// The largest line of the entry off the bank account.
    pub counterpart_account_id: Uuid,
}

/// The recorded entries `line` could be, nearest date first. `wanted` narrows
/// to one journal.
pub(crate) async fn recorded_for_line(
    tx: &DatabaseTransaction,
    entity_id: Uuid,
    funding_id: Uuid,
    line: &BankLineRow,
    wanted: Option<Uuid>,
) -> Result<Option<Recorded>, ReconError> {
    let signed = if line.direction == "CREDIT" {
        line.amount
    } else {
        -line.amount
    };
    let candidates = recorded_candidates_sql(
        "$1::uuid",
        "$2::uuid",
        "$3::uuid",
        "$4::numeric",
        "$5::date",
    );
    let sql = format!(
        "SELECT c.id::text AS journal_id, c.head_seq::text AS head_seq, \
                c.accounting_date::text AS accounting_date, c.description, \
                c.book_id::text AS book_id, \
                (SELECT l.account_id::text FROM book_journal_lines l \
                  WHERE l.journal_id = c.id AND l.account_id <> $3::uuid \
                  ORDER BY l.debit_amount + l.credit_amount DESC, l.ordinal LIMIT 1) AS counterpart \
           FROM ({candidates}) c \
          WHERE ($6::text IS NULL OR c.id = $6::uuid) \
          ORDER BY abs(c.accounting_date - $5::date), c.head_seq LIMIT 1"
    );
    let row = tx
        .query_one(stmt(
            &sql,
            vec![
                entity_id.to_string().into(),
                line.bank_account_id.to_string().into(),
                funding_id.to_string().into(),
                signed.to_string().into(),
                line.booking_date.to_string().into(),
                wanted.map(|w| w.to_string()).into(),
            ],
        ))
        .await?;
    let Some(row) = row else { return Ok(None) };
    let bad = |field: &str| ReconError::dependency(format!("decode:recorded:{field}"));
    let uuid = |field: &str| -> Result<Uuid, ReconError> {
        req_str(&row, field)?.parse().map_err(|_| bad(field))
    };
    Ok(Some(Recorded {
        journal_id: uuid("journal_id")?,
        journal_number: req_str(&row, "head_seq")?
            .parse()
            .map_err(|_| bad("head_seq"))?,
        accounting_date: req_str(&row, "accounting_date")?
            .parse()
            .map_err(|_| bad("accounting_date"))?,
        description: opt_str(&row, "description")?.unwrap_or_default(),
        book_id: uuid("book_id")?,
        counterpart_account_id: uuid("counterpart")?,
    }))
}

/// The classification a categorised line is recorded under on a session.
const CLASSIFICATION: &str = "OTHER";

/// What a session needs to know about a categorised line.
#[derive(Debug, Clone)]
pub struct Categorization {
    pub bank_line_id: Uuid,
    pub book_id: Uuid,
    pub account_id: Uuid,
    pub journal_id: Uuid,
    pub journal_number: i64,
    pub amount: Decimal,
    pub currency: String,
    pub direction: String,
    pub accounting_date: NaiveDate,
    pub memo: String,
    pub command_id: Uuid,
    pub principal_kind: String,
    pub principal_id: Uuid,
}

/// The recorded outcome of the categorisation of `bank_line_id`, if any: the
/// receipt's result JSON and who ran it.
pub async fn receipt_for_line(
    tx: &DatabaseTransaction,
    entity_id: Uuid,
    bank_line_id: Uuid,
) -> Result<Option<(serde_json::Value, Uuid, String, Uuid)>, ReconError> {
    let row = tx
        .query_one(stmt(
            "SELECT command_id::text AS command_id, principal_kind::text AS principal_kind, \
                    principal_id::text AS principal_id, result::text AS result \
             FROM command_receipts \
             WHERE operation = $1 AND entity_id = $2::uuid AND state = 'SUCCEEDED' \
               AND result->>'bank_line_id' = $3 AND result->>'deduplicated' = 'false' \
             ORDER BY created_at, command_id LIMIT 1",
            vec![
                OP_CATEGORIZE.into(),
                entity_id.to_string().into(),
                bank_line_id.to_string().into(),
            ],
        ))
        .await?;
    let Some(row) = row else { return Ok(None) };
    let bad = |field: &str| ReconError::dependency(format!("decode:categorisation:{field}"));
    let result = opt_str(&row, "result")?
        .and_then(|s| serde_json::from_str(&s).ok())
        .ok_or_else(|| bad("result"))?;
    let command_id = req_str(&row, "command_id")?
        .parse()
        .map_err(|_| bad("command_id"))?;
    let principal_id = req_str(&row, "principal_id")?
        .parse()
        .map_err(|_| bad("principal_id"))?;
    Ok(Some((
        result,
        command_id,
        req_str(&row, "principal_kind")?,
        principal_id,
    )))
}

/// Rebuild the session-facing facts from a receipt.
pub(crate) async fn for_line(
    tx: &DatabaseTransaction,
    entity_id: Uuid,
    line: &BankLineRow,
) -> Result<Option<Categorization>, ReconError> {
    let Some((result, command_id, principal_kind, principal_id)) =
        receipt_for_line(tx, entity_id, line.bank_line_id).await?
    else {
        return Ok(None);
    };
    let bad = |field: &str| ReconError::dependency(format!("decode:categorisation:{field}"));
    let text = |field: &str| result[field].as_str().ok_or_else(|| bad(field));
    let uuid = |field: &str| text(field)?.parse::<Uuid>().map_err(|_| bad(field));
    Ok(Some(Categorization {
        bank_line_id: line.bank_line_id,
        book_id: uuid("book_id")?,
        account_id: uuid("account_id")?,
        journal_id: uuid("journal_id")?,
        journal_number: result["journal_number"]
            .as_i64()
            .ok_or_else(|| bad("journal_number"))?,
        amount: line.amount,
        currency: line.currency.clone(),
        direction: line.direction.clone(),
        accounting_date: text("accounting_date")?
            .parse()
            .map_err(|_| bad("accounting_date"))?,
        memo: text("memo")?.to_string(),
        command_id,
        principal_kind,
        principal_id,
    }))
}

/// Resolve a `PENDING` session member as `ADJUSTED` by the categorisation:
/// one adjustment record naming the entry, live proposals on the line
/// superseded, and the session's audit event. The caller advances the
/// checkpoint.
pub(crate) async fn resolve_in_session(
    tx: &DatabaseTransaction,
    session: &SessionRow,
    done: &Categorization,
) -> Result<(), ReconError> {
    let adjustment_id =
        svc_digest::adjustment_identity(&session.entity_id, &done.bank_line_id, CLASSIFICATION);
    let account_number = rows::account_number(tx, done.account_id).await?;
    let reason: String = done.memo.chars().take(255).collect();
    let inserted = rows::insert_adjustment(
        tx,
        adjustment_id,
        session.entity_id,
        session.session_id,
        done.bank_line_id,
        done.book_id,
        CLASSIFICATION,
        done.account_id,
        &account_number,
        done.amount,
        &done.currency,
        &done.direction,
        done.accounting_date,
        &reason,
        None,
        None,
        done.command_id,
        &done.principal_kind,
        done.principal_id,
    )
    .await?;
    if inserted {
        rows::stamp_adjustment_journal(
            tx,
            adjustment_id,
            done.journal_id,
            &done.journal_number.to_string(),
        )
        .await?;
    }
    rows::resolve_session_line(
        tx,
        session.session_id,
        done.bank_line_id,
        LineResolution::Pending,
        LineResolution::Adjusted,
        None,
        Some(adjustment_id),
        None,
        Some(&reason),
        done.command_id,
    )
    .await?;
    let superseded =
        rows::supersede_overlapping(tx, session.session_id, Uuid::nil(), &[done.bank_line_id])
            .await?;
    for match_id in &superseded {
        rows::append_match_event(
            tx,
            *match_id,
            session.session_id,
            session.entity_id,
            MatchEventKind::Superseded,
            &serde_json::json!({"by_categorisation_of": done.bank_line_id.to_string()}),
            Some(done.command_id),
            Some(&done.principal_kind),
            Some(done.principal_id),
        )
        .await?;
    }
    rows::append_session_event(
        tx,
        session.session_id,
        session.entity_id,
        SessionEventKind::Adjusted,
        &serde_json::json!({
            "bank_line_id": done.bank_line_id.to_string(),
            "adjustment_id": adjustment_id.to_string(),
            "classification": CLASSIFICATION,
            "journal_id": done.journal_id.to_string(),
        }),
        Some(done.command_id),
        Some(&done.principal_kind),
        Some(done.principal_id),
    )
    .await?;
    Ok(())
}
