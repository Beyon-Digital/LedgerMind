//! Row access for the reconciliation tables plus the locked rows the
//! commit path reads (`bank_statement_lines`, `bank_accounts`,
//! `ar_open_items`, `ap_open_items`, `payment_records`). All statements
//! are raw SQL inside the caller's transaction — every non-text bind is
//! SQL-cast (`::uuid`/`::bigint`/`::numeric`/`::date`/`::jsonb`), every
//! typed column decodes through `::text`.

use chrono::{DateTime, NaiveDate, Utc};
use rust_decimal::Decimal;
use sea_orm::{ConnectionTrait, DatabaseTransaction};
use uuid::Uuid;

use super::error::ReconError;
use super::rowutil::*;
use super::types::*;

fn dec(s: Option<String>, what: &str) -> Result<Decimal, ReconError> {
    let s = s.ok_or_else(|| ReconError::dependency(format!("null:{what}")))?;
    s.parse()
        .map_err(|_| ReconError::dependency(format!("decode:{what}")))
}

fn date(s: Option<String>, what: &str) -> Result<NaiveDate, ReconError> {
    let s = s.ok_or_else(|| ReconError::dependency(format!("null:{what}")))?;
    s.parse()
        .map_err(|_| ReconError::dependency(format!("decode:{what}")))
}

fn decode_session(row: &sea_orm::QueryResult) -> Result<SessionRow, ReconError> {
    Ok(SessionRow {
        session_id: req_uuid(opt_str(row, "session_id")?, "session_id")?,
        entity_id: req_uuid(opt_str(row, "entity_id")?, "entity_id")?,
        bank_account_id: req_uuid(opt_str(row, "bank_account_id")?, "bank_account_id")?,
        book_id: req_uuid(opt_str(row, "book_id")?, "book_id")?,
        window_start: date(opt_str(row, "window_start")?, "window_start")?,
        window_end: date(opt_str(row, "window_end")?, "window_end")?,
        opening_balance: dec(opt_str(row, "opening_balance")?, "opening_balance")?,
        closing_balance: dec(opt_str(row, "closing_balance")?, "closing_balance")?,
        currency: req_str(row, "currency")?,
        statement_reference: opt_str(row, "statement_reference")?,
        status: SessionStatus::parse(&req_str(row, "status")?)
            .ok_or_else(|| ReconError::dependency("decode:session.status"))?,
        lines_total: req_i64(row, "lines_total")?,
        lines_resolved: req_i64(row, "lines_resolved")?,
        checkpoint: opt_json(opt_str(row, "checkpoint")?).unwrap_or_else(|| serde_json::json!({})),
        checkpoint_seq: req_i64(row, "checkpoint_seq")?,
        conclusion: opt_json(opt_str(row, "conclusion")?),
        opened_command_id: req_uuid(opt_str(row, "opened_command_id")?, "opened_command_id")?,
        closed_at: ts(row, "closed_at"),
        staled_line_id: opt_uuid(opt_str(row, "staled_line_id")?, "staled_line_id")?,
        row_version: req_i64(row, "row_version")?,
    })
}

const SESSION_SELECT: &str = "SELECT session_id::text, entity_id::text, bank_account_id::text,
       book_id::text, window_start::text, window_end::text, opening_balance::text,
       closing_balance::text, currency::text, statement_reference, status::text,
       lines_total, lines_resolved, checkpoint::text, checkpoint_seq, conclusion::text,
       opened_command_id::text, closed_at, staled_line_id::text, row_version
    FROM recon_sessions";

/// Fetch a session row (no lock).
pub async fn fetch_session(
    tx: &DatabaseTransaction,
    session_id: Uuid,
) -> Result<Option<SessionRow>, ReconError> {
    tx.query_one(stmt(
        &format!("{SESSION_SELECT} WHERE session_id = $1::uuid"),
        vec![session_id.to_string().into()],
    ))
    .await?
    .map(|r| decode_session(&r))
    .transpose()
}

/// Fetch a session row `FOR UPDATE` — the commit path's first lock.
pub async fn lock_session(
    tx: &DatabaseTransaction,
    session_id: Uuid,
) -> Result<Option<SessionRow>, ReconError> {
    tx.query_one(stmt(
        &format!("{SESSION_SELECT} WHERE session_id = $1::uuid FOR UPDATE"),
        vec![session_id.to_string().into()],
    ))
    .await?
    .map(|r| decode_session(&r))
    .transpose()
}

/// The currently-OPEN session on a bank account, if any (no lock — the
/// caller already holds the account lock when this must be authoritative).
pub async fn open_session_for_account(
    tx: &DatabaseTransaction,
    entity_id: Uuid,
    bank_account_id: Uuid,
) -> Result<Option<SessionRow>, ReconError> {
    tx.query_one(stmt(
        &format!(
            "{SESSION_SELECT} WHERE entity_id = $1::uuid AND bank_account_id = $2::uuid \
             AND status = 'OPEN'"
        ),
        vec![
            entity_id.to_string().into(),
            bank_account_id.to_string().into(),
        ],
    ))
    .await?
    .map(|r| decode_session(&r))
    .transpose()
}

/// A session that already covers an overlapping window for the same
/// account (closed or open) — used to audit reopen vs conflict.
pub async fn any_session_for_account(
    tx: &DatabaseTransaction,
    entity_id: Uuid,
    bank_account_id: Uuid,
) -> Result<Vec<SessionRow>, ReconError> {
    let rows = tx
        .query_all(stmt(
            &format!(
                "{SESSION_SELECT} WHERE entity_id = $1::uuid AND bank_account_id = $2::uuid \
                 ORDER BY window_start, window_end, opened_at"
            ),
            vec![
                entity_id.to_string().into(),
                bank_account_id.to_string().into(),
            ],
        ))
        .await?;
    rows.iter().map(decode_session).collect()
}

/// The locked bank account (posting routing fields).
#[derive(Debug, Clone)]
pub struct AccountRow {
    pub bank_account_id: Uuid,
    pub entity_id: Uuid,
    pub currency: String,
    pub status: String,
    pub posting_role: String,
    pub ledger_account_id: Option<Uuid>,
    pub clearing_account_id: Option<Uuid>,
    pub row_version: i64,
}

impl AccountRow {
    /// The chart account bank money sits on for journal purposes —
    /// LEDGER posts to the operating account; CLEARING settles through
    /// the clearing account.
    pub fn funding_account_id(&self) -> Result<Uuid, ReconError> {
        let id = if self.posting_role == "CLEARING" {
            self.clearing_account_id.or(self.ledger_account_id)
        } else {
            self.ledger_account_id.or(self.clearing_account_id)
        };
        id.ok_or_else(|| ReconError::feature_unavailable("bank_account:funding_account"))
    }
}

/// Lock the bank account row — the session-open mutex.
pub async fn lock_account(
    tx: &DatabaseTransaction,
    entity_id: Uuid,
    bank_account_id: Uuid,
) -> Result<Option<AccountRow>, ReconError> {
    tx.query_one(stmt(
        "SELECT bank_account_id::text, entity_id::text, currency::text, status::text, \
               posting_role::text, ledger_account_id::text, clearing_account_id::text, row_version \
         FROM bank_accounts \
         WHERE bank_account_id = $1::uuid AND entity_id = $2::uuid FOR UPDATE",
        vec![
            bank_account_id.to_string().into(),
            entity_id.to_string().into(),
        ],
    ))
    .await?
    .map(|r| -> Result<AccountRow, ReconError> {
        Ok(AccountRow {
            bank_account_id: req_uuid(opt_str(&r, "bank_account_id")?, "bank_account_id")?,
            entity_id: req_uuid(opt_str(&r, "entity_id")?, "entity_id")?,
            currency: req_str(&r, "currency")?,
            status: req_str(&r, "status")?,
            posting_role: req_str(&r, "posting_role")?,
            ledger_account_id: opt_uuid(opt_str(&r, "ledger_account_id")?, "ledger_account_id")?,
            clearing_account_id: opt_uuid(
                opt_str(&r, "clearing_account_id")?,
                "clearing_account_id",
            )?,
            row_version: req_i64(&r, "row_version")?,
        })
    })
    .transpose()
}

/// Insert the session row + its OPENED event. Returns the decoded row.
#[allow(clippy::too_many_arguments)]
pub async fn insert_session(
    tx: &DatabaseTransaction,
    session_id: Uuid,
    entity_id: Uuid,
    bank_account_id: Uuid,
    book_id: Uuid,
    window_start: NaiveDate,
    window_end: NaiveDate,
    opening_balance: Decimal,
    closing_balance: Decimal,
    currency: &str,
    statement_reference: Option<&str>,
    opened_command_id: Uuid,
    opened_by_kind: &str,
    opened_by_id: Uuid,
) -> Result<(), ReconError> {
    tx.execute(stmt(
        "INSERT INTO recon_sessions \
            (session_id, entity_id, bank_account_id, book_id, window_start, window_end, \
             opening_balance, closing_balance, currency, statement_reference, status, \
             opened_command_id, opened_by_kind, opened_by_id) \
         VALUES ($1::uuid,$2::uuid,$3::uuid,$4::uuid,$5::date,$6::date,$7::numeric,$8::numeric, \
                 $9,$10,'OPEN',$11::uuid,$12,$13::uuid)",
        vec![
            session_id.to_string().into(),
            entity_id.to_string().into(),
            bank_account_id.to_string().into(),
            book_id.to_string().into(),
            window_start.to_string().into(),
            window_end.to_string().into(),
            opening_balance.to_string().into(),
            closing_balance.to_string().into(),
            currency.into(),
            statement_reference.map(|s| s.to_string()).into(),
            opened_command_id.to_string().into(),
            opened_by_kind.into(),
            opened_by_id.to_string().into(),
        ],
    ))
    .await?;
    Ok(())
}

/// Attach a bank line to the session's membership snapshot.
#[allow(clippy::too_many_arguments)]
pub async fn attach_session_line(
    tx: &DatabaseTransaction,
    session_id: Uuid,
    entity_id: Uuid,
    bank_line_id: Uuid,
    amount: Decimal,
    direction: &str,
    currency: &str,
    booking_date: NaiveDate,
) -> Result<(), ReconError> {
    tx.execute(stmt(
        "INSERT INTO recon_session_lines \
            (session_id, bank_line_id, entity_id, amount, direction, currency, booking_date) \
         VALUES ($1::uuid,$2::uuid,$3::uuid,$4::numeric,$5,$6,$7::date) \
         ON CONFLICT (session_id, bank_line_id) DO NOTHING",
        vec![
            session_id.to_string().into(),
            bank_line_id.to_string().into(),
            entity_id.to_string().into(),
            amount.to_string().into(),
            direction.into(),
            currency.into(),
            booking_date.to_string().into(),
        ],
    ))
    .await?;
    Ok(())
}

fn decode_session_line(row: &sea_orm::QueryResult) -> Result<SessionLineRow, ReconError> {
    Ok(SessionLineRow {
        session_id: req_uuid(opt_str(row, "session_id")?, "session_id")?,
        bank_line_id: req_uuid(opt_str(row, "bank_line_id")?, "bank_line_id")?,
        entity_id: req_uuid(opt_str(row, "entity_id")?, "entity_id")?,
        amount: dec(opt_str(row, "amount")?, "amount")?,
        direction: req_str(row, "direction")?,
        currency: req_str(row, "currency")?,
        booking_date: date(opt_str(row, "booking_date")?, "booking_date")?,
        resolution: match req_str(row, "resolution")?.as_str() {
            "PENDING" => LineResolution::Pending,
            "COMMITTED" => LineResolution::Committed,
            "IGNORED" => LineResolution::Ignored,
            "PARKED" => LineResolution::Parked,
            "ADJUSTED" => LineResolution::Adjusted,
            other => return Err(ReconError::dependency(format!("decode:resolution:{other}"))),
        },
        match_id: opt_uuid(opt_str(row, "match_id")?, "match_id")?,
        adjustment_id: opt_uuid(opt_str(row, "adjustment_id")?, "adjustment_id")?,
        work_item_id: opt_uuid(opt_str(row, "work_item_id")?, "work_item_id")?,
        row_version: req_i64(row, "row_version")?,
    })
}

const SESSION_LINE_SELECT: &str = "SELECT session_id::text, bank_line_id::text, entity_id::text, \
       amount::text, direction::text, currency::text, booking_date::text, resolution::text, \
       match_id::text, adjustment_id::text, work_item_id::text, row_version \
    FROM recon_session_lines";

/// Fetch one session-line row.
pub async fn fetch_session_line(
    tx: &DatabaseTransaction,
    session_id: Uuid,
    bank_line_id: Uuid,
) -> Result<Option<SessionLineRow>, ReconError> {
    tx.query_one(stmt(
        &format!("{SESSION_LINE_SELECT} WHERE session_id = $1::uuid AND bank_line_id = $2::uuid"),
        vec![
            session_id.to_string().into(),
            bank_line_id.to_string().into(),
        ],
    ))
    .await?
    .map(|r| decode_session_line(&r))
    .transpose()
}

/// All lines attached to a session (deterministic order).
pub async fn fetch_session_lines(
    tx: &DatabaseTransaction,
    session_id: Uuid,
) -> Result<Vec<SessionLineRow>, ReconError> {
    let rows = tx
        .query_all(stmt(
            &format!("{SESSION_LINE_SELECT} WHERE session_id = $1::uuid ORDER BY bank_line_id"),
            vec![session_id.to_string().into()],
        ))
        .await?;
    rows.iter().map(decode_session_line).collect()
}

/// Counts by resolution state — the close-out gate and the checkpoint.
pub async fn session_line_counts(
    tx: &DatabaseTransaction,
    session_id: Uuid,
) -> Result<Vec<(String, i64)>, ReconError> {
    let rows = tx
        .query_all(stmt(
            "SELECT resolution::text AS resolution, COUNT(*)::text AS n \
             FROM recon_session_lines WHERE session_id = $1::uuid GROUP BY resolution \
             ORDER BY resolution",
            vec![session_id.to_string().into()],
        ))
        .await?;
    rows.iter()
        .map(|r| -> Result<(String, i64), ReconError> {
            Ok((
                req_str(r, "resolution")?,
                req_str(r, "n")?
                    .parse()
                    .map_err(|_| ReconError::dependency("decode:count"))?,
            ))
        })
        .collect()
}

/// Signed sum over the session's attached lines (account currency — the
/// balance-tie computation). DEBIT subtracts, CREDIT adds.
pub async fn session_signed_total(
    tx: &DatabaseTransaction,
    session_id: Uuid,
) -> Result<Decimal, ReconError> {
    let row = tx
        .query_one(stmt(
            "SELECT COALESCE(SUM(CASE WHEN direction = 'DEBIT' THEN -amount ELSE amount END), 0)::text AS v \
             FROM recon_session_lines WHERE session_id = $1::uuid",
            vec![session_id.to_string().into()],
        ))
        .await?;
    let row = row.ok_or_else(|| ReconError::dependency("session_signed_total"))?;
    dec(opt_str(&row, "v")?, "signed_total")
}

/// Mark a session line resolved (fenced on the expected resolution).
#[allow(clippy::too_many_arguments)]
pub async fn resolve_session_line(
    tx: &DatabaseTransaction,
    session_id: Uuid,
    bank_line_id: Uuid,
    expect: LineResolution,
    into: LineResolution,
    match_id: Option<Uuid>,
    adjustment_id: Option<Uuid>,
    work_item_id: Option<Uuid>,
    reason: Option<&str>,
    command_id: Uuid,
) -> Result<(), ReconError> {
    let res = tx
        .execute(stmt(
            "UPDATE recon_session_lines SET \
                resolution = $3, match_id = $4::uuid, adjustment_id = $5::uuid, \
                work_item_id = $6::uuid, resolution_reason = $7, \
                resolved_command_id = $8::uuid, resolved_at = NOW(), \
                row_version = row_version + 1 \
             WHERE session_id = $1::uuid AND bank_line_id = $2::uuid \
               AND resolution = $9",
            vec![
                session_id.to_string().into(),
                bank_line_id.to_string().into(),
                into.as_str().into(),
                match_id.map(|u| u.to_string()).into(),
                adjustment_id.map(|u| u.to_string()).into(),
                work_item_id.map(|u| u.to_string()).into(),
                reason.map(|r| r.to_string()).into(),
                command_id.to_string().into(),
                expect.as_str().into(),
            ],
        ))
        .await?;
    if res.rows_affected() == 0 {
        return Err(ReconError::version_conflict(
            "recon_session_lines",
            bank_line_id,
        ));
    }
    Ok(())
}

/// Return a committed session line to PENDING on match reversal — clears
/// the resolution stamps (the link columns revert to null via this path).
pub async fn release_session_line(
    tx: &DatabaseTransaction,
    session_id: Uuid,
    bank_line_id: Uuid,
    match_id: Uuid,
    command_id: Uuid,
) -> Result<(), ReconError> {
    // COMMITTED→PENDING carries the link clear — the guard allows the
    // edge; the link columns clear here because resolution_reason and the
    // resolved stamps belong to the undone resolution.
    let res = tx
        .execute(stmt(
            "UPDATE recon_session_lines SET \
                resolution = 'PENDING', match_id = NULL, \
                resolution_reason = NULL, resolved_command_id = $4::uuid, \
                row_version = row_version + 1 \
             WHERE session_id = $1::uuid AND bank_line_id = $2::uuid \
               AND resolution = 'COMMITTED' AND match_id = $3::uuid",
            vec![
                session_id.to_string().into(),
                bank_line_id.to_string().into(),
                match_id.to_string().into(),
                command_id.to_string().into(),
            ],
        ))
        .await?;
    if res.rows_affected() == 0 {
        return Err(ReconError::version_conflict(
            "recon_session_lines",
            bank_line_id,
        ));
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// Bank lines
// ---------------------------------------------------------------------------

fn decode_bank_line(row: &sea_orm::QueryResult) -> Result<BankLineRow, ReconError> {
    Ok(BankLineRow {
        bank_line_id: req_uuid(opt_str(row, "bank_line_id")?, "bank_line_id")?,
        import_id: req_uuid(opt_str(row, "import_id")?, "import_id")?,
        entity_id: req_uuid(opt_str(row, "entity_id")?, "entity_id")?,
        bank_account_id: req_uuid(opt_str(row, "bank_account_id")?, "bank_account_id")?,
        source_row_key: req_str(row, "source_row_key")?,
        provider_ref: opt_str(row, "provider_ref")?,
        booking_date: date(opt_str(row, "booking_date")?, "booking_date")?,
        value_date: date(opt_str(row, "value_date")?, "value_date").ok(),
        amount: dec(opt_str(row, "amount")?, "amount")?,
        currency: req_str(row, "currency")?,
        direction: req_str(row, "direction")?,
        description: opt_str(row, "description")?,
        reference: opt_str(row, "reference")?,
        payee: opt_str(row, "payee")?,
        ambiguous: row
            .try_get::<Option<bool>>("", "ambiguous")?
            .unwrap_or(false),
        recon_status: req_str(row, "recon_status")?,
        row_version: req_i64(row, "row_version")?,
    })
}

const BANK_LINE_SELECT: &str = "SELECT bank_line_id::text, import_id::text, entity_id::text, \
       bank_account_id::text, source_row_key, provider_ref, booking_date::text, value_date::text, \
       amount::text, currency::text, direction::text, description, reference, payee, \
       ambiguous, recon_status::text, row_version \
    FROM bank_statement_lines";

/// Fetch one bank line by id (optionally locked).
pub async fn fetch_bank_line(
    tx: &DatabaseTransaction,
    entity_id: Uuid,
    bank_line_id: Uuid,
    for_update: bool,
) -> Result<Option<BankLineRow>, ReconError> {
    let lock = if for_update { " FOR UPDATE" } else { "" };
    tx.query_one(stmt(
        &format!("{BANK_LINE_SELECT} WHERE entity_id = $1::uuid AND bank_line_id = $2::uuid{lock}"),
        vec![
            entity_id.to_string().into(),
            bank_line_id.to_string().into(),
        ],
    ))
    .await?
    .map(|r| decode_bank_line(&r))
    .transpose()
}

/// In-window committed bank lines for a session (attaches on open and
/// re-attaches on each command — lines landing in a live session's window
/// join its membership).
pub async fn in_window_lines(
    tx: &DatabaseTransaction,
    entity_id: Uuid,
    bank_account_id: Uuid,
    window_start: NaiveDate,
    window_end: NaiveDate,
) -> Result<Vec<BankLineRow>, ReconError> {
    let rows = tx
        .query_all(stmt(
            &format!(
                "{BANK_LINE_SELECT} WHERE entity_id = $1::uuid AND bank_account_id = $2::uuid \
                 AND booking_date BETWEEN $3::date AND $4::date ORDER BY bank_line_id"
            ),
            vec![
                entity_id.to_string().into(),
                bank_account_id.to_string().into(),
                window_start.to_string().into(),
                window_end.to_string().into(),
            ],
        ))
        .await?;
    rows.iter().map(decode_bank_line).collect()
}

/// The session's pending members joined to their live bank-line rows —
/// the left slice for candidate generation.
pub async fn pending_member_lines(
    tx: &DatabaseTransaction,
    session_id: Uuid,
) -> Result<Vec<BankLineRow>, ReconError> {
    let rows = tx
        .query_all(stmt(
            "SELECT bl.bank_line_id::text, bl.import_id::text, bl.entity_id::text, \
                    bl.bank_account_id::text, bl.source_row_key, bl.provider_ref, \
                    bl.booking_date::text, bl.value_date::text, bl.amount::text, \
                    bl.currency::text, bl.direction::text, bl.description, bl.reference, \
                    bl.payee, bl.ambiguous, bl.recon_status::text, bl.row_version \
             FROM bank_statement_lines bl \
             JOIN recon_session_lines sl ON sl.bank_line_id = bl.bank_line_id \
             WHERE sl.session_id = $1::uuid AND sl.resolution = 'PENDING' \
               AND bl.recon_status = 'QUEUED' ORDER BY bl.bank_line_id",
            vec![session_id.to_string().into()],
        ))
        .await?;
    rows.iter().map(decode_bank_line).collect()
}

/// Fenced consume: QUEUED → MATCHED under the caller's row lock.
/// Zero rows = the line moved (committed/re-matched concurrently).
/// `banking_line_guard` freezes `commit_command_id`/`committed_at` —
/// the consuming command's identity lives on `recon_match_lines` /
/// `recon_session_lines` instead.
pub async fn consume_bank_line(
    tx: &DatabaseTransaction,
    entity_id: Uuid,
    bank_line_id: Uuid,
    row_version: i64,
) -> Result<(), ReconError> {
    let res = tx
        .execute(stmt(
            "UPDATE bank_statement_lines SET \
                recon_status = 'MATCHED', row_version = row_version + 1 \
             WHERE entity_id = $1::uuid AND bank_line_id = $2::uuid \
               AND recon_status = 'QUEUED' AND row_version = $3::bigint",
            vec![
                entity_id.to_string().into(),
                bank_line_id.to_string().into(),
                row_version.to_string().into(),
            ],
        ))
        .await?;
    if res.rows_affected() == 0 {
        return Err(ReconError::version_conflict(
            "bank_statement_lines",
            bank_line_id,
        ));
    }
    Ok(())
}

/// Release a consumed line back to QUEUED (committed-match reversal).
pub async fn release_bank_line(
    tx: &DatabaseTransaction,
    entity_id: Uuid,
    bank_line_id: Uuid,
    row_version: i64,
) -> Result<(), ReconError> {
    let res = tx
        .execute(stmt(
            "UPDATE bank_statement_lines SET \
                recon_status = 'QUEUED', row_version = row_version + 1 \
             WHERE entity_id = $1::uuid AND bank_line_id = $2::uuid \
               AND recon_status = 'MATCHED' AND row_version = $3::bigint",
            vec![
                entity_id.to_string().into(),
                bank_line_id.to_string().into(),
                row_version.to_string().into(),
            ],
        ))
        .await?;
    if res.rows_affected() == 0 {
        return Err(ReconError::version_conflict(
            "bank_statement_lines",
            bank_line_id,
        ));
    }
    Ok(())
}

/// Fenced transition: QUEUED → IGNORED | EXCLUDED (line.ignore/park).
pub async fn resolve_bank_line(
    tx: &DatabaseTransaction,
    entity_id: Uuid,
    bank_line_id: Uuid,
    row_version: i64,
    into: &str,
) -> Result<(), ReconError> {
    if into != "IGNORED" && into != "EXCLUDED" {
        return Err(ReconError::forbidden("bank_line_disposition:invalid"));
    }
    let res = tx
        .execute(stmt(
            "UPDATE bank_statement_lines SET recon_status = $4, row_version = row_version + 1 \
             WHERE entity_id = $1::uuid AND bank_line_id = $2::uuid \
               AND recon_status = 'QUEUED' AND row_version = $3::bigint",
            vec![
                entity_id.to_string().into(),
                bank_line_id.to_string().into(),
                row_version.to_string().into(),
                into.into(),
            ],
        ))
        .await?;
    if res.rows_affected() == 0 {
        return Err(ReconError::version_conflict(
            "bank_statement_lines",
            bank_line_id,
        ));
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// Open items (right slice)
// ---------------------------------------------------------------------------

const OPEN_ITEM_COLS: &str = "open_item_id::text, entity_id::text, party_id::text, book_id::text, \
       document_number, currency::text, original_amount::text, open_amount::text, \
       posted_date::text, due_date::text, lifecycle::text, row_version";

fn decode_open_item(row: &sea_orm::QueryResult, ar_side: bool) -> Result<OpenItemRow, ReconError> {
    Ok(OpenItemRow {
        ar_side,
        open_item_id: req_uuid(opt_str(row, "open_item_id")?, "open_item_id")?,
        entity_id: req_uuid(opt_str(row, "entity_id")?, "entity_id")?,
        party_id: req_uuid(opt_str(row, "party_id")?, "party_id")?,
        book_id: req_uuid(opt_str(row, "book_id")?, "book_id")?,
        document_number: req_str(row, "document_number")?,
        currency: req_str(row, "currency")?,
        original_amount: dec(opt_str(row, "original_amount")?, "original_amount")?,
        open_amount: dec(opt_str(row, "open_amount")?, "open_amount")?,
        posted_date: date(opt_str(row, "posted_date")?, "posted_date")?,
        due_date: date(opt_str(row, "due_date")?, "due_date")?,
        lifecycle: req_str(row, "lifecycle")?,
        row_version: req_i64(row, "row_version")?,
    })
}

/// Live open items on the session's book — the match right side.
/// Bounded by currencies + a due-date horizon around the window.
#[allow(clippy::too_many_arguments)]
pub async fn open_items(
    tx: &DatabaseTransaction,
    entity_id: Uuid,
    book_id: Uuid,
    currencies: &[String],
    horizon_start: NaiveDate,
    horizon_end: NaiveDate,
    limit: i64,
) -> Result<(Vec<OpenItemRow>, bool), ReconError> {
    let mut out = Vec::new();
    let mut truncated = false;
    for table in ["ar_open_items", "ap_open_items"] {
        let currency_list = currencies
            .iter()
            .map(|c| format!("'{}'", c.replace('\'', "''")))
            .collect::<Vec<_>>()
            .join(",");
        let rows = tx
            .query_all(stmt(
                &format!(
                    "SELECT {OPEN_ITEM_COLS} FROM {table} \
                     WHERE entity_id = $1::uuid AND book_id = $2::uuid \
                       AND lifecycle = 'OPEN' AND open_amount > 0 \
                       AND currency IN ({currency_list}) \
                       AND due_date BETWEEN $3::date AND $4::date \
                     ORDER BY open_item_id LIMIT $5::bigint"
                ),
                vec![
                    entity_id.to_string().into(),
                    book_id.to_string().into(),
                    horizon_start.to_string().into(),
                    horizon_end.to_string().into(),
                    (limit + 1).into(),
                ],
            ))
            .await?;
        let ar_side = table == "ar_open_items";
        for (i, r) in rows.iter().enumerate() {
            if i as i64 >= limit {
                truncated = true;
                break;
            }
            out.push(decode_open_item(r, ar_side)?);
        }
    }
    Ok((out, truncated))
}

/// Lock a single open item FOR UPDATE.
pub async fn lock_open_item(
    tx: &DatabaseTransaction,
    entity_id: Uuid,
    ar_side: bool,
    open_item_id: Uuid,
) -> Result<Option<OpenItemRow>, ReconError> {
    let table = if ar_side {
        "ar_open_items"
    } else {
        "ap_open_items"
    };
    tx.query_one(stmt(
        &format!(
            "SELECT {OPEN_ITEM_COLS} FROM {table} \
             WHERE entity_id = $1::uuid AND open_item_id = $2::uuid FOR UPDATE"
        ),
        vec![
            entity_id.to_string().into(),
            open_item_id.to_string().into(),
        ],
    ))
    .await?
    .map(|r| decode_open_item(&r, ar_side))
    .transpose()
}

// ---------------------------------------------------------------------------
// Payment records (link-match right side)
// ---------------------------------------------------------------------------

const PAYMENT_COLS: &str = "payment_id::text, entity_id::text, kind::text, direction::text, \
       party_id::text, book_id::text, currency::text, amount::text, accounting_date::text, \
       lifecycle::text, row_version";

fn decode_payment(row: &sea_orm::QueryResult) -> Result<PaymentRow, ReconError> {
    Ok(PaymentRow {
        payment_id: req_uuid(opt_str(row, "payment_id")?, "payment_id")?,
        entity_id: req_uuid(opt_str(row, "entity_id")?, "entity_id")?,
        kind: req_str(row, "kind")?,
        direction: req_str(row, "direction")?,
        party_id: req_uuid(opt_str(row, "party_id")?, "party_id")?,
        book_id: req_uuid(opt_str(row, "book_id")?, "book_id")?,
        currency: req_str(row, "currency")?,
        amount: dec(opt_str(row, "amount")?, "amount")?,
        accounting_date: date(opt_str(row, "accounting_date")?, "accounting_date")?,
        lifecycle: req_str(row, "lifecycle")?,
        row_version: req_i64(row, "row_version")?,
    })
}

/// Live payment records available as link targets — unlinked payments
/// with nonzero unapplied or fully allocated but not yet linked to a
/// committed bank line. Bounded by currencies + accounting-date horizon.
#[allow(clippy::too_many_arguments)]
pub async fn linkable_payments(
    tx: &DatabaseTransaction,
    entity_id: Uuid,
    book_id: Uuid,
    currencies: &[String],
    horizon_start: NaiveDate,
    horizon_end: NaiveDate,
    limit: i64,
) -> Result<(Vec<PaymentRow>, bool), ReconError> {
    let currency_list = currencies
        .iter()
        .map(|c| format!("'{}'", c.replace('\'', "''")))
        .collect::<Vec<_>>()
        .join(",");
    let rows = tx
        .query_all(stmt(
            &format!(
                "SELECT p.payment_id::text, p.entity_id::text, p.kind::text, p.direction::text, \
                        p.party_id::text, p.book_id::text, p.currency::text, p.amount::text, \
                        p.accounting_date::text, p.lifecycle::text, p.row_version \
                 FROM payment_records p \
                 WHERE p.entity_id = $1::uuid AND p.book_id = $2::uuid \
                   AND p.lifecycle = 'RECORDED' \
                   AND p.currency IN ({currency_list}) \
                   AND p.accounting_date BETWEEN $3::date AND $4::date \
                   AND NOT EXISTS (SELECT 1 FROM recon_matches m \
                        WHERE m.linked_payment_id = p.payment_id AND m.state = 'COMMITTED') \
                   AND NOT EXISTS (SELECT 1 FROM command_receipts c \
                        WHERE c.operation = 'banking.line.categorize' AND c.state = 'SUCCEEDED' \
                          AND c.entity_id = p.entity_id \
                          AND c.result->>'journal_id' = p.journal_id::text) \
                 ORDER BY p.payment_id LIMIT $5::bigint"
            ),
            vec![
                entity_id.to_string().into(),
                book_id.to_string().into(),
                horizon_start.to_string().into(),
                horizon_end.to_string().into(),
                (limit + 1).into(),
            ],
        ))
        .await?;
    let mut out = Vec::new();
    let mut truncated = false;
    for (i, r) in rows.iter().enumerate() {
        if i as i64 >= limit {
            truncated = true;
            break;
        }
        out.push(decode_payment(r)?);
    }
    Ok((out, truncated))
}

/// Resolve a chart account's `account_number` (tenant-schema scoped).
pub async fn account_number(
    tx: &DatabaseTransaction,
    account_id: Uuid,
) -> Result<String, ReconError> {
    let row = tx
        .query_one(stmt(
            "SELECT account_number FROM chart_of_accounts WHERE id = $1::uuid",
            vec![account_id.to_string().into()],
        ))
        .await?;
    let row = row.ok_or_else(|| ReconError::not_found("chart_of_accounts", account_id))?;
    Ok(req_str(&row, "account_number")?)
}

/// Lock a payment record FOR UPDATE.
pub async fn lock_payment(
    tx: &DatabaseTransaction,
    entity_id: Uuid,
    payment_id: Uuid,
) -> Result<Option<PaymentRow>, ReconError> {
    tx.query_one(stmt(
        &format!(
            "SELECT {PAYMENT_COLS} FROM payment_records \
             WHERE entity_id = $1::uuid AND payment_id = $2::uuid FOR UPDATE"
        ),
        vec![entity_id.to_string().into(), payment_id.to_string().into()],
    ))
    .await?
    .map(|r| decode_payment(&r))
    .transpose()
}

// ---------------------------------------------------------------------------
// Matches
// ---------------------------------------------------------------------------

fn decode_match(row: &sea_orm::QueryResult) -> Result<MatchRow, ReconError> {
    Ok(MatchRow {
        match_id: req_uuid(opt_str(row, "match_id")?, "match_id")?,
        entity_id: req_uuid(opt_str(row, "entity_id")?, "entity_id")?,
        session_id: req_uuid(opt_str(row, "session_id")?, "session_id")?,
        candidate_id: req_str(row, "candidate_id")?,
        rule: req_str(row, "rule")?,
        policy_id: req_str(row, "policy_id")?,
        policy_version: req_str(row, "policy_version")?,
        policy: opt_json(opt_str(row, "policy")?)
            .ok_or_else(|| ReconError::dependency("decode:match.policy"))?,
        allocations: opt_json(opt_str(row, "allocations")?)
            .ok_or_else(|| ReconError::dependency("decode:match.allocations"))?,
        difference: dec(opt_str(row, "difference")?, "difference")?,
        state: MatchState::parse(&req_str(row, "state")?)
            .ok_or_else(|| ReconError::dependency("decode:match.state"))?,
        produced: opt_json(opt_str(row, "produced")?),
        linked_payment_id: opt_uuid(opt_str(row, "linked_payment_id")?, "linked_payment_id")?,
        committed_command_id: opt_uuid(
            opt_str(row, "committed_command_id")?,
            "committed_command_id",
        )?,
        reversed_at: ts(row, "reversed_at"),
        row_version: req_i64(row, "row_version")?,
    })
}

const MATCH_SELECT: &str =
    "SELECT match_id::text, entity_id::text, session_id::text, candidate_id, \
       rule::text, policy_id, policy_version, policy::text, allocations::text, \
       difference::text, state::text, produced::text, linked_payment_id::text, \
       committed_command_id::text, reversed_at, row_version \
    FROM recon_matches";

/// Fetch a match row by id.
pub async fn fetch_match(
    tx: &DatabaseTransaction,
    match_id: Uuid,
) -> Result<Option<MatchRow>, ReconError> {
    tx.query_one(stmt(
        &format!("{MATCH_SELECT} WHERE match_id = $1::uuid"),
        vec![match_id.to_string().into()],
    ))
    .await?
    .map(|r| decode_match(&r))
    .transpose()
}

/// Lock a match row FOR UPDATE.
pub async fn lock_match(
    tx: &DatabaseTransaction,
    match_id: Uuid,
) -> Result<Option<MatchRow>, ReconError> {
    tx.query_one(stmt(
        &format!("{MATCH_SELECT} WHERE match_id = $1::uuid FOR UPDATE"),
        vec![match_id.to_string().into()],
    ))
    .await?
    .map(|r| decode_match(&r))
    .transpose()
}

/// Matches of a session in the given states (empty filter = all).
pub async fn session_matches(
    tx: &DatabaseTransaction,
    session_id: Uuid,
    states: &[&str],
) -> Result<Vec<MatchRow>, ReconError> {
    let filter = if states.is_empty() {
        String::new()
    } else {
        let list = states
            .iter()
            .map(|s| format!("'{}'", s.replace('\'', "''")))
            .collect::<Vec<_>>()
            .join(",");
        format!(" AND state IN ({list})")
    };
    let rows = tx
        .query_all(stmt(
            &format!("{MATCH_SELECT} WHERE session_id = $1::uuid{filter} ORDER BY match_id"),
            vec![session_id.to_string().into()],
        ))
        .await?;
    rows.iter().map(decode_match).collect()
}

/// Matches of a session in the given states, keyset-paged ascending on
/// `match_id` (`after` is the exclusive lower bound). The public-read
/// variant of `session_matches` — bounded, so a candidate-heavy session
/// page stays truthful instead of truncating silently.
pub async fn session_matches_page(
    tx: &DatabaseTransaction,
    session_id: Uuid,
    states: &[&str],
    after: Option<Uuid>,
    limit: i64,
) -> Result<Vec<MatchRow>, ReconError> {
    let filter = if states.is_empty() {
        String::new()
    } else {
        let list = states
            .iter()
            .map(|s| format!("'{}'", s.replace('\'', "''")))
            .collect::<Vec<_>>()
            .join(",");
        format!(" AND state IN ({list})")
    };
    let keyset = match after {
        Some(a) => format!(" AND match_id > '{a}'::uuid"),
        None => String::new(),
    };
    let rows = tx
        .query_all(stmt(
            &format!(
                "{MATCH_SELECT} WHERE session_id = $1::uuid{filter}{keyset} \
                 ORDER BY match_id LIMIT $2::bigint"
            ),
            vec![session_id.to_string().into(), limit.to_string().into()],
        ))
        .await?;
    rows.iter().map(decode_match).collect()
}

/// Persist a proposal (match + left-line membership + PROPOSED event).
/// `ON CONFLICT DO NOTHING` on (session_id, candidate_id) — regenerating
/// an identical candidate is a no-op.
#[allow(clippy::too_many_arguments)]
pub async fn insert_match(
    tx: &DatabaseTransaction,
    match_id: Uuid,
    entity_id: Uuid,
    session_id: Uuid,
    candidate_id: &str,
    rule: &str,
    policy_id: &str,
    policy_version: &str,
    policy: &serde_json::Value,
    allocations: &serde_json::Value,
    difference: Decimal,
    left_line_ids: &[Uuid],
    command_id: Uuid,
    principal_kind: &str,
    principal_id: Uuid,
) -> Result<bool, ReconError> {
    let res = tx
        .execute(stmt(
            "INSERT INTO recon_matches \
                (match_id, entity_id, session_id, candidate_id, rule, policy_id, policy_version, \
                 policy, allocations, difference, state, generated_command_id, \
                 generated_by_kind, generated_by_id) \
             VALUES ($1::uuid,$2::uuid,$3::uuid,$4,$5,$6,$7,$8::jsonb,$9::jsonb,$10::numeric, \
                     'PROPOSED',$11::uuid,$12,$13::uuid) \
             ON CONFLICT (session_id, candidate_id) DO NOTHING",
            vec![
                match_id.to_string().into(),
                entity_id.to_string().into(),
                session_id.to_string().into(),
                candidate_id.into(),
                rule.into(),
                policy_id.into(),
                policy_version.into(),
                policy.to_string().into(),
                allocations.to_string().into(),
                difference.to_string().into(),
                command_id.to_string().into(),
                principal_kind.into(),
                principal_id.to_string().into(),
            ],
        ))
        .await?;
    if res.rows_affected() == 0 {
        return Ok(false);
    }
    for line_id in left_line_ids {
        tx.execute(stmt(
            "INSERT INTO recon_match_lines (match_id, bank_line_id, entity_id) \
             VALUES ($1::uuid,$2::uuid,$3::uuid)",
            vec![
                match_id.to_string().into(),
                line_id.to_string().into(),
                entity_id.to_string().into(),
            ],
        ))
        .await?;
    }
    append_match_event(
        tx,
        match_id,
        session_id,
        entity_id,
        MatchEventKind::Proposed,
        &serde_json::json!({
            "candidate_id": candidate_id,
            "rule": rule,
            "policy_id": policy_id,
            "policy_version": policy_version,
        }),
        Some(command_id),
        Some(principal_kind),
        Some(principal_id),
    )
    .await?;
    Ok(true)
}

/// The left-membership line ids of a match (canonical order).
pub async fn match_left_lines(
    tx: &DatabaseTransaction,
    match_id: Uuid,
) -> Result<Vec<Uuid>, ReconError> {
    let rows = tx
        .query_all(stmt(
            "SELECT bank_line_id::text AS v FROM recon_match_lines \
             WHERE match_id = $1::uuid ORDER BY bank_line_id",
            vec![match_id.to_string().into()],
        ))
        .await?;
    rows.iter()
        .map(|r| req_uuid(opt_str(r, "v")?, "bank_line_id"))
        .collect()
}

/// Confirm edge — fenced on state/row_version.
#[allow(clippy::too_many_arguments)]
pub async fn confirm_match(
    tx: &DatabaseTransaction,
    match_id: Uuid,
    expect_state: MatchState,
    expect_version: i64,
    command_id: Uuid,
    principal_kind: &str,
    principal_id: Uuid,
) -> Result<(), ReconError> {
    let res = tx
        .execute(stmt(
            "UPDATE recon_matches SET \
                state = 'CONFIRMED', confirmed_command_id = $2::uuid, \
                confirmed_by_kind = $3, confirmed_by_id = $4::uuid, confirmed_at = NOW(), \
                updated_at = NOW(), row_version = row_version + 1 \
             WHERE match_id = $1::uuid AND state = $5 AND row_version = $6::bigint",
            vec![
                match_id.to_string().into(),
                command_id.to_string().into(),
                principal_kind.into(),
                principal_id.to_string().into(),
                expect_state.as_str().into(),
                expect_version.to_string().into(),
            ],
        ))
        .await?;
    if res.rows_affected() == 0 {
        return Err(ReconError::version_conflict("recon_matches", match_id));
    }
    Ok(())
}

/// Reject edge — free pre-commit.
#[allow(clippy::too_many_arguments)]
pub async fn reject_match(
    tx: &DatabaseTransaction,
    match_id: Uuid,
    expect_version: i64,
    reason: Option<&str>,
    command_id: Uuid,
    principal_kind: &str,
    principal_id: Uuid,
) -> Result<(), ReconError> {
    let res = tx
        .execute(stmt(
            "UPDATE recon_matches SET \
                state = 'REJECTED', rejected_command_id = $2::uuid, \
                rejected_by_kind = $3, rejected_by_id = $4::uuid, rejected_at = NOW(), \
                rejection_reason = $5, updated_at = NOW(), row_version = row_version + 1 \
             WHERE match_id = $1::uuid AND state IN ('PROPOSED','CONFIRMED') \
               AND row_version = $6::bigint",
            vec![
                match_id.to_string().into(),
                command_id.to_string().into(),
                principal_kind.into(),
                principal_id.to_string().into(),
                reason.map(|r| r.to_string()).into(),
                expect_version.to_string().into(),
            ],
        ))
        .await?;
    if res.rows_affected() == 0 {
        return Err(ReconError::version_conflict("recon_matches", match_id));
    }
    Ok(())
}

/// Commit edge — stamps the produced output + optional link.
#[allow(clippy::too_many_arguments)]
pub async fn commit_match_row(
    tx: &DatabaseTransaction,
    match_id: Uuid,
    expect_version: i64,
    produced: &serde_json::Value,
    linked_payment_id: Option<Uuid>,
    command_id: Uuid,
    principal_kind: &str,
    principal_id: Uuid,
) -> Result<(), ReconError> {
    let res = tx
        .execute(stmt(
            "UPDATE recon_matches SET \
                state = 'COMMITTED', produced = $2::jsonb, linked_payment_id = $3::uuid, \
                committed_command_id = $4::uuid, committed_by_kind = $5, \
                committed_by_id = $6::uuid, committed_at = NOW(), \
                updated_at = NOW(), row_version = row_version + 1 \
             WHERE match_id = $1::uuid AND state = 'CONFIRMED' AND row_version = $7::bigint",
            vec![
                match_id.to_string().into(),
                produced.to_string().into(),
                linked_payment_id.map(|u| u.to_string()).into(),
                command_id.to_string().into(),
                principal_kind.into(),
                principal_id.to_string().into(),
                expect_version.to_string().into(),
            ],
        ))
        .await?;
    if res.rows_affected() == 0 {
        return Err(ReconError::version_conflict("recon_matches", match_id));
    }
    Ok(())
}

/// Reverse edge — COMMITTED → REVERSED.
#[allow(clippy::too_many_arguments)]
pub async fn reverse_match_row(
    tx: &DatabaseTransaction,
    match_id: Uuid,
    expect_version: i64,
    command_id: Uuid,
    principal_kind: &str,
    principal_id: Uuid,
) -> Result<(), ReconError> {
    let res = tx
        .execute(stmt(
            "UPDATE recon_matches SET \
                state = 'REVERSED', reversed_command_id = $2::uuid, \
                reversed_by_kind = $3, reversed_by_id = $4::uuid, reversed_at = NOW(), \
                updated_at = NOW(), row_version = row_version + 1 \
             WHERE match_id = $1::uuid AND state = 'COMMITTED' AND row_version = $5::bigint",
            vec![
                match_id.to_string().into(),
                command_id.to_string().into(),
                principal_kind.into(),
                principal_id.to_string().into(),
                expect_version.to_string().into(),
            ],
        ))
        .await?;
    if res.rows_affected() == 0 {
        return Err(ReconError::version_conflict("recon_matches", match_id));
    }
    Ok(())
}

/// Supersede live proposals sharing any of the consumed bank lines —
/// superseding is facts-forward (PROPOSED/CONFIRMED → SUPERSEDED).
/// Returns the superseded match ids for the event trail.
pub async fn supersede_overlapping(
    tx: &DatabaseTransaction,
    session_id: Uuid,
    exclude_match_id: Uuid,
    consumed_line_ids: &[Uuid],
) -> Result<Vec<Uuid>, ReconError> {
    if consumed_line_ids.is_empty() {
        return Ok(vec![]);
    }
    let line_list = consumed_line_ids
        .iter()
        .map(|u| format!("'{u}'::uuid"))
        .collect::<Vec<_>>()
        .join(",");
    let rows = tx
        .query_all(stmt(
            &format!(
                "UPDATE recon_matches m SET state = 'SUPERSEDED', updated_at = NOW(), \
                    row_version = row_version + 1 \
                 FROM recon_match_lines ml \
                 WHERE ml.match_id = m.match_id AND ml.bank_line_id IN ({line_list}) \
                   AND m.session_id = $1::uuid AND m.match_id <> $2::uuid \
                   AND m.state IN ('PROPOSED','CONFIRMED') \
                 RETURNING m.match_id::text AS v"
            ),
            vec![
                session_id.to_string().into(),
                exclude_match_id.to_string().into(),
            ],
        ))
        .await?;
    let mut out = Vec::new();
    for r in &rows {
        out.push(req_uuid(opt_str(r, "v")?, "match_id")?);
    }
    Ok(out)
}

/// Is the payment already explaining a statement line: a committed link, or a
/// categorisation that posted or matched its journal?
pub async fn committed_link_exists(
    tx: &DatabaseTransaction,
    payment_id: Uuid,
) -> Result<bool, ReconError> {
    let row = tx
        .query_one(stmt(
            "SELECT 1 AS v FROM recon_matches \
             WHERE linked_payment_id = $1::uuid AND state = 'COMMITTED' \
             UNION ALL \
             SELECT 1 FROM payment_records p \
             JOIN command_receipts c ON c.operation = 'banking.line.categorize' \
              AND c.state = 'SUCCEEDED' AND c.entity_id = p.entity_id \
              AND c.result->>'journal_id' = p.journal_id::text \
             WHERE p.payment_id = $1::uuid \
             LIMIT 1",
            vec![payment_id.to_string().into()],
        ))
        .await?;
    Ok(row.is_some())
}

// ---------------------------------------------------------------------------
// Adjustments
// ---------------------------------------------------------------------------

/// Persist an adjustment claim row (journal stamps land after
/// `commit_journal` returns).
#[allow(clippy::too_many_arguments)]
pub async fn insert_adjustment(
    tx: &DatabaseTransaction,
    adjustment_id: Uuid,
    entity_id: Uuid,
    session_id: Uuid,
    bank_line_id: Uuid,
    book_id: Uuid,
    classification: &str,
    counterpart_account_id: Uuid,
    counterpart_account_number: &str,
    amount: Decimal,
    currency: &str,
    direction: &str,
    accounting_date: NaiveDate,
    reason: &str,
    evidence_id: Option<Uuid>,
    approval_id: Option<Uuid>,
    created_command_id: Uuid,
    created_by_kind: &str,
    created_by_id: Uuid,
) -> Result<bool, ReconError> {
    let res = tx
        .execute(stmt(
            "INSERT INTO recon_adjustments \
                (adjustment_id, entity_id, session_id, bank_line_id, book_id, classification, \
                 counterpart_account_id, counterpart_account_number, amount, currency, direction, \
                 accounting_date, reason, evidence_id, approval_id, created_command_id, \
                 created_by_kind, created_by_id) \
             VALUES ($1::uuid,$2::uuid,$3::uuid,$4::uuid,$5::uuid,$6,$7::uuid,$8,$9::numeric,$10, \
                     $11,$12::date,$13,$14::uuid,$15::uuid,$16::uuid,$17,$18::uuid) \
             ON CONFLICT (entity_id, bank_line_id, classification) DO NOTHING",
            vec![
                adjustment_id.to_string().into(),
                entity_id.to_string().into(),
                session_id.to_string().into(),
                bank_line_id.to_string().into(),
                book_id.to_string().into(),
                classification.into(),
                counterpart_account_id.to_string().into(),
                counterpart_account_number.into(),
                amount.to_string().into(),
                currency.into(),
                direction.into(),
                accounting_date.to_string().into(),
                reason.into(),
                evidence_id.map(|u| u.to_string()).into(),
                approval_id.map(|u| u.to_string()).into(),
                created_command_id.to_string().into(),
                created_by_kind.into(),
                created_by_id.to_string().into(),
            ],
        ))
        .await?;
    Ok(res.rows_affected() > 0)
}

/// Fetch an adjustment row by id.
pub async fn fetch_adjustment(
    tx: &DatabaseTransaction,
    adjustment_id: Uuid,
) -> Result<Option<AdjustmentRow>, ReconError> {
    tx.query_one(stmt(
        "SELECT adjustment_id::text, entity_id::text, session_id::text, bank_line_id::text, \
               book_id::text, classification::text, counterpart_account_id::text, \
               counterpart_account_number, amount::text, currency::text, direction::text, \
               accounting_date::text, reason, evidence_id::text, approval_id::text, \
               journal_id::text, journal_number, row_version \
         FROM recon_adjustments WHERE adjustment_id = $1::uuid",
        vec![adjustment_id.to_string().into()],
    ))
    .await?
    .map(|r| decode_adjustment(&r))
    .transpose()
}

/// Fetch an adjustment by its dedupe identity.
pub async fn fetch_adjustment_by_key(
    tx: &DatabaseTransaction,
    entity_id: Uuid,
    bank_line_id: Uuid,
    classification: &str,
) -> Result<Option<AdjustmentRow>, ReconError> {
    tx.query_one(stmt(
        "SELECT adjustment_id::text, entity_id::text, session_id::text, bank_line_id::text, \
               book_id::text, classification::text, counterpart_account_id::text, \
               counterpart_account_number, amount::text, currency::text, direction::text, \
               accounting_date::text, reason, evidence_id::text, approval_id::text, \
               journal_id::text, journal_number, row_version \
         FROM recon_adjustments \
         WHERE entity_id = $1::uuid AND bank_line_id = $2::uuid AND classification = $3",
        vec![
            entity_id.to_string().into(),
            bank_line_id.to_string().into(),
            classification.into(),
        ],
    ))
    .await?
    .map(|r| decode_adjustment(&r))
    .transpose()
}

fn decode_adjustment(row: &sea_orm::QueryResult) -> Result<AdjustmentRow, ReconError> {
    Ok(AdjustmentRow {
        adjustment_id: req_uuid(opt_str(row, "adjustment_id")?, "adjustment_id")?,
        entity_id: req_uuid(opt_str(row, "entity_id")?, "entity_id")?,
        session_id: req_uuid(opt_str(row, "session_id")?, "session_id")?,
        bank_line_id: req_uuid(opt_str(row, "bank_line_id")?, "bank_line_id")?,
        book_id: req_uuid(opt_str(row, "book_id")?, "book_id")?,
        classification: req_str(row, "classification")?,
        counterpart_account_id: req_uuid(
            opt_str(row, "counterpart_account_id")?,
            "counterpart_account_id",
        )?,
        counterpart_account_number: req_str(row, "counterpart_account_number")?,
        amount: dec(opt_str(row, "amount")?, "amount")?,
        currency: req_str(row, "currency")?,
        direction: req_str(row, "direction")?,
        accounting_date: date(opt_str(row, "accounting_date")?, "accounting_date")?,
        reason: req_str(row, "reason")?,
        evidence_id: opt_uuid(opt_str(row, "evidence_id")?, "evidence_id")?,
        approval_id: opt_uuid(opt_str(row, "approval_id")?, "approval_id")?,
        journal_id: opt_uuid(opt_str(row, "journal_id")?, "journal_id")?,
        journal_number: opt_str(row, "journal_number")?,
        row_version: req_i64(row, "row_version")?,
    })
}

/// Stamp the produced journal onto the adjustment (write-once under the
/// guard — journal_id was null at insert).
pub async fn stamp_adjustment_journal(
    tx: &DatabaseTransaction,
    adjustment_id: Uuid,
    journal_id: Uuid,
    journal_number: &str,
) -> Result<(), ReconError> {
    let res = tx
        .execute(stmt(
            "UPDATE recon_adjustments SET journal_id = $2::uuid, journal_number = $3, \
                row_version = row_version + 1 \
             WHERE adjustment_id = $1::uuid AND journal_id IS NULL",
            vec![
                adjustment_id.to_string().into(),
                journal_id.to_string().into(),
                journal_number.into(),
            ],
        ))
        .await?;
    if res.rows_affected() == 0 {
        return Err(ReconError::version_conflict(
            "recon_adjustments",
            adjustment_id,
        ));
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// Session bookkeeping (checkpoint / close / staleness)
// ---------------------------------------------------------------------------

/// Advance the session's resumable checkpoint — lines_resolved recounts
/// from the membership surface so the counter can never drift from the
/// rows it summarizes.
#[allow(clippy::too_many_arguments)]
pub async fn advance_checkpoint(
    tx: &DatabaseTransaction,
    session_id: Uuid,
    expect_version: i64,
    detail: serde_json::Value,
) -> Result<i64, ReconError> {
    // Subquery counts (not a join) so a zero-line session still updates —
    // empty membership is a valid state at open.
    let row = tx
        .query_one(stmt(
            "UPDATE recon_sessions s SET \
                lines_total = (SELECT COUNT(*) FROM recon_session_lines \
                               WHERE session_id = $1::uuid), \
                lines_resolved = (SELECT COUNT(*) FROM recon_session_lines \
                                  WHERE session_id = $1::uuid AND resolution <> 'PENDING'), \
                checkpoint_seq = s.checkpoint_seq + 1, \
                checkpoint = $3::jsonb, updated_at = NOW(), \
                row_version = s.row_version + 1 \
             WHERE s.session_id = $1::uuid AND s.row_version = $2::bigint \
             RETURNING s.checkpoint_seq AS seq",
            vec![
                session_id.to_string().into(),
                expect_version.to_string().into(),
                detail.to_string().into(),
            ],
        ))
        .await?;
    match row {
        Some(r) => Ok(req_i64(&r, "seq")?),
        None => Err(ReconError::version_conflict("recon_sessions", session_id)),
    }
}

/// Finalize a session CLOSED with its conclusion (fenced).
#[allow(clippy::too_many_arguments)]
pub async fn close_session(
    tx: &DatabaseTransaction,
    session_id: Uuid,
    expect_version: i64,
    conclusion: &serde_json::Value,
    command_id: Uuid,
    principal_kind: &str,
    principal_id: Uuid,
) -> Result<(), ReconError> {
    let res = tx
        .execute(stmt(
            "UPDATE recon_sessions SET \
                status = 'CLOSED', conclusion = $3::jsonb, \
                closed_command_id = $4::uuid, closed_by_kind = $5, \
                closed_by_id = $6::uuid, closed_at = NOW(), \
                updated_at = NOW(), row_version = row_version + 1 \
             WHERE session_id = $1::uuid AND status = 'OPEN' AND row_version = $2::bigint",
            vec![
                session_id.to_string().into(),
                expect_version.to_string().into(),
                conclusion.to_string().into(),
                command_id.to_string().into(),
                principal_kind.into(),
                principal_id.to_string().into(),
            ],
        ))
        .await?;
    if res.rows_affected() == 0 {
        return Err(ReconError::version_conflict("recon_sessions", session_id));
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// Audit spines
// ---------------------------------------------------------------------------

/// Append a session event — the seq is the next integer on the session's
/// spine (the writer always holds the session lock).
#[allow(clippy::too_many_arguments)]
pub async fn append_session_event(
    tx: &DatabaseTransaction,
    session_id: Uuid,
    entity_id: Uuid,
    kind: SessionEventKind,
    detail: &serde_json::Value,
    command_id: Option<Uuid>,
    principal_kind: Option<&str>,
    principal_id: Option<Uuid>,
) -> Result<i64, ReconError> {
    let row = tx
        .query_one(stmt(
            "SELECT COALESCE(MAX(seq), 0) + 1 AS seq FROM recon_session_events \
             WHERE session_id = $1::uuid",
            vec![session_id.to_string().into()],
        ))
        .await?;
    let seq = req_i64(&row.ok_or_else(|| ReconError::dependency("seq"))?, "seq")?;
    let event_id = super::digest::session_event_identity(&session_id, seq);
    tx.execute(stmt(
        "INSERT INTO recon_session_events \
            (session_event_id, session_id, entity_id, seq, kind, detail, \
             command_id, principal_kind, principal_id) \
         VALUES ($1::uuid,$2::uuid,$3::uuid,$4::bigint,$5,$6::jsonb,$7::uuid,$8,$9::uuid)",
        vec![
            event_id.to_string().into(),
            session_id.to_string().into(),
            entity_id.to_string().into(),
            seq.to_string().into(),
            kind.as_str().into(),
            detail.to_string().into(),
            command_id.map(|u| u.to_string()).into(),
            principal_kind.map(|s| s.to_string()).into(),
            principal_id.map(|u| u.to_string()).into(),
        ],
    ))
    .await?;
    Ok(seq)
}

/// Append a match event — the seq is the next integer on the match's
/// spine (the writer always holds the match lock).
#[allow(clippy::too_many_arguments)]
pub async fn append_match_event(
    tx: &DatabaseTransaction,
    match_id: Uuid,
    session_id: Uuid,
    entity_id: Uuid,
    kind: MatchEventKind,
    detail: &serde_json::Value,
    command_id: Option<Uuid>,
    principal_kind: Option<&str>,
    principal_id: Option<Uuid>,
) -> Result<i64, ReconError> {
    let row = tx
        .query_one(stmt(
            "SELECT COALESCE(MAX(seq), 0) + 1 AS seq FROM recon_match_events \
             WHERE match_id = $1::uuid",
            vec![match_id.to_string().into()],
        ))
        .await?;
    let seq = req_i64(&row.ok_or_else(|| ReconError::dependency("seq"))?, "seq")?;
    let event_id = super::digest::match_event_identity(&match_id, seq);
    tx.execute(stmt(
        "INSERT INTO recon_match_events \
            (match_event_id, match_id, session_id, entity_id, seq, kind, detail, \
             command_id, principal_kind, principal_id) \
         VALUES ($1::uuid,$2::uuid,$3::uuid,$4::uuid,$5::bigint,$6,$7::jsonb,$8::uuid,$9,$10::uuid)",
        vec![
            event_id.to_string().into(),
            match_id.to_string().into(),
            session_id.to_string().into(),
            entity_id.to_string().into(),
            seq.to_string().into(),
            kind.as_str().into(),
            detail.to_string().into(),
            command_id.map(|u| u.to_string()).into(),
            principal_kind.map(|s| s.to_string()).into(),
            principal_id.map(|u| u.to_string()).into(),
        ],
    ))
    .await?;
    Ok(seq)
}

/// Read helper: session events (chronological).
pub async fn session_events(
    tx: &DatabaseTransaction,
    session_id: Uuid,
) -> Result<Vec<serde_json::Value>, ReconError> {
    let rows = tx
        .query_all(stmt(
            "SELECT seq, kind::text, detail::text, command_id::text, principal_kind, \
                    principal_id::text, created_at \
             FROM recon_session_events WHERE session_id = $1::uuid ORDER BY seq",
            vec![session_id.to_string().into()],
        ))
        .await?;
    rows.iter()
        .map(|r| -> Result<serde_json::Value, ReconError> {
            Ok(serde_json::json!({
                "seq": req_i64(r, "seq")?,
                "kind": req_str(r, "kind")?,
                "detail": opt_json(opt_str(r, "detail")?),
                "command_id": opt_str(r, "command_id")?,
                "principal_kind": opt_str(r, "principal_kind")?,
                "principal_id": opt_str(r, "principal_id")?,
                "created_at": ts(r, "created_at").map(|t: DateTime<Utc>| t.to_rfc3339()),
            }))
        })
        .collect()
}

/// Read helper: match events (chronological).
pub async fn match_events(
    tx: &DatabaseTransaction,
    match_id: Uuid,
) -> Result<Vec<serde_json::Value>, ReconError> {
    let rows = tx
        .query_all(stmt(
            "SELECT seq, kind::text, detail::text, command_id::text, principal_kind, \
                    principal_id::text, created_at \
             FROM recon_match_events WHERE match_id = $1::uuid ORDER BY seq",
            vec![match_id.to_string().into()],
        ))
        .await?;
    rows.iter()
        .map(|r| -> Result<serde_json::Value, ReconError> {
            Ok(serde_json::json!({
                "seq": req_i64(r, "seq")?,
                "kind": req_str(r, "kind")?,
                "detail": opt_json(opt_str(r, "detail")?),
                "command_id": opt_str(r, "command_id")?,
                "principal_kind": opt_str(r, "principal_kind")?,
                "principal_id": opt_str(r, "principal_id")?,
                "created_at": ts(r, "created_at").map(|t: DateTime<Utc>| t.to_rfc3339()),
            }))
        })
        .collect()
}
