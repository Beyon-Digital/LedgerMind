//! Tenant-local row layer for the book-aware projections (§6.6):
//! `book_journals` (posted journal headers), `book_journal_lines` (the
//! exact lines), and `book_heads` (the transactional per-book head — a
//! commit-ordered watermark, never a sequence's max).
//!
//! Every row is written inside the command's UoW transaction and carries
//! deterministic identity: `book_journals.id` IS the `journal:0` effect
//! identity derived from the command identity, and each line's id is the
//! `journal-line:{ordinal}` derivation — replay names the same rows.

use sea_orm::{DatabaseTransaction, Statement};
use uuid::Uuid;

use crate::db::observe;
use crate::finance::context::AccountingDate;

use super::error::PostingError;

/// A posted journal header — posting identity is stable and independent of
/// any display document number (§6.6).
#[derive(Debug, Clone)]
pub struct BookJournal {
    /// Deterministic journal identity (`journal:0` effect derivation).
    pub id: Uuid,
    pub book_id: Uuid,
    pub entity_id: Uuid,
    /// The covering `OPEN` period the journal was gated through.
    pub fiscal_period_id: Uuid,
    /// Commit-ordered position in the book (`book_heads` watermark).
    pub head_seq: i64,
    pub accounting_date: AccountingDate,
    pub description: String,
    /// `events.event_id` of the appended ledger event (event-store lineage).
    pub source_event_id: Uuid,
    /// The `command_receipts` identity that produced this journal.
    pub command_id: Uuid,
    /// §6.7 lineage — the reversal lane owns the semantics.
    pub reversal_of: Option<Uuid>,
}

/// One posted line (§6.6): source event, journal, stable ordinal, account,
/// book, accounting date, transaction + functional amounts/currencies,
/// dimension set, tax snapshot, reversal relation (header-carried).
#[derive(Debug, Clone)]
pub struct BookJournalLine {
    /// Deterministic line identity (`journal-line:{ordinal}` derivation).
    pub id: Uuid,
    pub journal_id: Uuid,
    pub book_id: Uuid,
    pub ordinal: i32,
    pub account_id: Uuid,
    pub account_number: String,
    pub accounting_date: AccountingDate,
    pub debit_amount: String,
    pub credit_amount: String,
    /// Transaction currency (ISO code; = functional until E01).
    pub currency: String,
    pub functional_debit: String,
    pub functional_credit: String,
    /// Functional currency (ISO code).
    pub functional_currency: String,
    pub dimension_set_id: Option<Uuid>,
    /// The verbatim `tax` block the projection consumed, if any.
    pub tax_snapshot: Option<serde_json::Value>,
    pub source_event_id: Uuid,
}

/// The transactional per-book head — `head` counts committed journals in
/// lock order. A rolled-back post consumes no sequence (§6.6).
#[derive(Debug, Clone)]
pub struct BookHead {
    pub book_id: Uuid,
    pub head: i64,
    pub last_journal_id: Option<Uuid>,
}

fn row_text(row: &sea_orm::QueryResult, col: &str) -> Result<String, PostingError> {
    row.try_get::<String>("", col)
        .map_err(|e| PostingError::retryable(format!("row_decode:{col}:{e}")))
}

/// Advance the book's transactional head under its row lock and return the
/// journal's commit-ordered position. `INSERT … ON CONFLICT DO UPDATE`
/// serializes concurrent posters briefly on the head row — the documented
/// tail of the lock order (`book heads/balances`), taken after all other
/// business locks the handler holds.
pub async fn advance_book_head(
    tx: &DatabaseTransaction,
    book_id: Uuid,
    journal_id: Uuid,
) -> Result<i64, PostingError> {
    let row = observe::query_one(
        tx,
        Statement::from_sql_and_values(
            sea_orm::DatabaseBackend::Postgres,
            "INSERT INTO book_heads (book_id, head, last_journal_id) \
             VALUES ($1::uuid, 1, $2::uuid) \
             ON CONFLICT (book_id) DO UPDATE \
             SET head = book_heads.head + 1, \
                 last_journal_id = $2::uuid, \
                 updated_at = NOW() \
             RETURNING head::text AS head",
            [book_id.to_string().into(), journal_id.to_string().into()],
        ),
    )
    .await?
    .ok_or_else(|| PostingError::retryable("head_advance_readback"))?;
    row_text(&row, "head")?
        .parse::<i64>()
        .map_err(|_| PostingError::retryable("head_decode"))
}

/// The name of the partial unique index that makes a reversal happen at most
/// once (`book_journals (book_id, reversal_of) WHERE reversal_of IS NOT NULL`).
pub const REVERSAL_ONCE_INDEX: &str = "book_journals_reversal_once";

/// Map an insert failure: a second reversal of one journal loses at the index
/// and is reported as the same refusal the command's own pre-check gives; any
/// other failure stays a storage error.
fn insert_error(e: sea_orm::DbErr) -> PostingError {
    if e.to_string().contains(REVERSAL_ONCE_INDEX) {
        super::reverse::already_reversed()
    } else {
        PostingError::storage(e)
    }
}

/// Insert the posted journal header.
pub async fn insert_journal(tx: &DatabaseTransaction, j: &BookJournal) -> Result<(), PostingError> {
    observe::execute(
        tx,
        Statement::from_sql_and_values(
            sea_orm::DatabaseBackend::Postgres,
            "INSERT INTO book_journals \
             (id, book_id, entity_id, fiscal_period_id, head_seq, accounting_date, \
              description, source_event_id, command_id, reversal_of) \
             VALUES ($1::uuid, $2::uuid, $3::uuid, $4::uuid, $5, $6::date, \
                     $7, $8::uuid, $9::uuid, $10::uuid)",
            [
                j.id.to_string().into(),
                j.book_id.to_string().into(),
                j.entity_id.to_string().into(),
                j.fiscal_period_id.to_string().into(),
                j.head_seq.into(),
                j.accounting_date.to_db_string().into(),
                j.description.clone().into(),
                j.source_event_id.to_string().into(),
                j.command_id.to_string().into(),
                j.reversal_of.map(|u| u.to_string()).into(),
            ],
        ),
    )
    .await
    .map_err(insert_error)?;
    Ok(())
}

/// The journal that reverses `journal_id` in `book_id`, if one is posted.
pub async fn reversal_for(
    tx: &DatabaseTransaction,
    book_id: Uuid,
    journal_id: Uuid,
) -> Result<Option<Uuid>, PostingError> {
    let row = observe::query_one(
        tx,
        Statement::from_sql_and_values(
            sea_orm::DatabaseBackend::Postgres,
            "SELECT id::text FROM book_journals \
             WHERE book_id = $1::uuid AND reversal_of = $2::uuid",
            [book_id.to_string().into(), journal_id.to_string().into()],
        ),
    )
    .await?;
    row.map(|r| parse_uuid(&row_text(&r, "id")?)).transpose()
}

/// Whether `command_id` is a recorded `operation` command receipt. A journal a
/// person (or Copilot) posted with `journal.post` carries its own command's
/// receipt; a journal a sub-ledger module (document, expense, stock, asset,
/// revenue, FX, books batch) posts through the bridge carries a synthetic
/// command identity derived from the module's command, which has no receipt of
/// its own.
pub async fn command_receipt_exists(
    tx: &DatabaseTransaction,
    command_id: Uuid,
    operation: &str,
) -> Result<bool, PostingError> {
    let row = observe::query_one(
        tx,
        Statement::from_sql_and_values(
            sea_orm::DatabaseBackend::Postgres,
            "SELECT 1 AS found FROM command_receipts \
             WHERE command_id = $1::uuid AND operation = $2 LIMIT 1",
            [command_id.to_string().into(), operation.into()],
        ),
    )
    .await?;
    Ok(row.is_some())
}

/// Whether `journal_id` was posted in the same command as journals in other
/// books (`book_effect_sources` shares one command identity across a batch's
/// legs). Such a journal has secondary-book legs that a primary-only reversal
/// would leave standing.
pub async fn has_secondary_legs(
    tx: &DatabaseTransaction,
    journal_id: Uuid,
) -> Result<bool, PostingError> {
    let row = observe::query_one(
        tx,
        Statement::from_sql_and_values(
            sea_orm::DatabaseBackend::Postgres,
            "SELECT 1 AS found FROM book_effect_sources s \
             JOIN book_effect_sources o \
               ON o.command_id = s.command_id AND o.book_id <> s.book_id \
             WHERE s.journal_id = $1::uuid LIMIT 1",
            [journal_id.to_string().into()],
        ),
    )
    .await?;
    Ok(row.is_some())
}

/// The state of the period holding `date` in `book_id` (half-open
/// `start <= date < end`), without locking it.
pub async fn period_state_on(
    tx: &DatabaseTransaction,
    book_id: Uuid,
    date: AccountingDate,
) -> Result<Option<String>, PostingError> {
    let row = observe::query_one(
        tx,
        Statement::from_sql_and_values(
            sea_orm::DatabaseBackend::Postgres,
            "SELECT state FROM fiscal_periods \
             WHERE book_id = $1::uuid AND start_date <= $2::date AND end_date > $2::date \
             LIMIT 1",
            [book_id.to_string().into(), date.to_db_string().into()],
        ),
    )
    .await?;
    row.map(|r| row_text(&r, "state")).transpose()
}

/// Insert one posted journal line — the single-line specialization of
/// [`insert_journal_lines`] (the backfill lane's per-row caller keeps this
/// signature; the emitted statement is identical to a 1-row bulk chunk).
pub async fn insert_journal_line(
    tx: &DatabaseTransaction,
    l: &BookJournalLine,
) -> Result<(), PostingError> {
    insert_journal_lines(tx, std::slice::from_ref(l)).await
}

/// Insert posted journal lines in bounded multi-row `VALUES` statements —
/// same columns, same per-row cast positions, same written order (rows are
/// listed in plan order, so stored `ordinal`s line up exactly as the
/// per-line loop wrote them). Chunks are capped at `MAX_CHUNK` rows so a
/// statement never approaches the 65535-parameter protocol limit
/// (16 binds/row → ≤8000).
pub async fn insert_journal_lines(
    tx: &DatabaseTransaction,
    lines: &[BookJournalLine],
) -> Result<(), PostingError> {
    const COLS: usize = 16;
    const MAX_CHUNK: usize = 500;
    // Cast suffix per column, matching the historical single-row statement.
    const CASTS: [&str; COLS] = [
        "::uuid",
        "::uuid",
        "::uuid",
        "",
        "::uuid",
        "",
        "::date",
        "::numeric",
        "::numeric",
        "",
        "::numeric",
        "::numeric",
        "",
        "::uuid",
        "::jsonb",
        "::uuid",
    ];
    for chunk in lines.chunks(MAX_CHUNK) {
        let mut binds: Vec<sea_orm::Value> = Vec::with_capacity(chunk.len() * COLS);
        let mut tuples = String::with_capacity(chunk.len() * 120);
        for (i, l) in chunk.iter().enumerate() {
            tuples.push('(');
            for (c, cast) in CASTS.iter().enumerate() {
                if c > 0 {
                    tuples.push(',');
                }
                tuples.push('$');
                tuples.push_str(&(i * COLS + c + 1).to_string());
                tuples.push_str(cast);
            }
            tuples.push_str("),");
            binds.extend([
                l.id.to_string().into(),
                l.journal_id.to_string().into(),
                l.book_id.to_string().into(),
                l.ordinal.into(),
                l.account_id.to_string().into(),
                l.account_number.clone().into(),
                l.accounting_date.to_db_string().into(),
                l.debit_amount.clone().into(),
                l.credit_amount.clone().into(),
                l.currency.clone().into(),
                l.functional_debit.clone().into(),
                l.functional_credit.clone().into(),
                l.functional_currency.clone().into(),
                l.dimension_set_id.map(|u| u.to_string()).into(),
                match &l.tax_snapshot {
                    Some(v) => sea_orm::Value::Json(Some(Box::new(v.clone()))),
                    None => sea_orm::Value::Json(None),
                },
                l.source_event_id.to_string().into(),
            ]);
        }
        tuples.pop();
        observe::execute(
            tx,
            Statement::from_sql_and_values(
                sea_orm::DatabaseBackend::Postgres,
                format!(
                    "INSERT INTO book_journal_lines \
                     (id, journal_id, book_id, ordinal, account_id, account_number, \
                      accounting_date, debit_amount, credit_amount, currency, \
                      functional_debit, functional_credit, functional_currency, \
                      dimension_set_id, tax_snapshot, source_event_id) \
                     VALUES {tuples}"
                ),
                binds,
            ),
        )
        .await?;
    }
    Ok(())
}

/// The `events.event_id` the ledger append produced for `execution_id` —
/// read back inside the same transaction (the commit's own dedupe index).
pub async fn event_id_for_execution(
    tx: &DatabaseTransaction,
    execution_id: Uuid,
) -> Result<Option<Uuid>, PostingError> {
    let row = observe::query_one(
        tx,
        Statement::from_sql_and_values(
            sea_orm::DatabaseBackend::Postgres,
            "SELECT event_id::text FROM events WHERE metadata->>'execution_id' = $1",
            [execution_id.to_string().into()],
        ),
    )
    .await?;
    row.map(|r| {
        let raw = row_text(&r, "event_id")?;
        Uuid::parse_str(&raw).map_err(|_| PostingError::retryable("event_id_decode"))
    })
    .transpose()
}

/// Read one journal header.
pub async fn get_journal(
    tx: &DatabaseTransaction,
    id: Uuid,
) -> Result<Option<BookJournal>, PostingError> {
    let row = observe::query_one(
        tx,
        Statement::from_sql_and_values(
            sea_orm::DatabaseBackend::Postgres,
            "SELECT id::text, book_id::text, entity_id::text, fiscal_period_id::text, \
             head_seq::text, accounting_date::text, description, source_event_id::text, \
             command_id::text, reversal_of::text \
             FROM book_journals WHERE id = $1::uuid",
            [id.to_string().into()],
        ),
    )
    .await?;
    row.map(|r| row_to_journal(&r)).transpose()
}

/// Read a journal's lines in ordinal order.
pub async fn journal_lines(
    tx: &DatabaseTransaction,
    journal_id: Uuid,
) -> Result<Vec<BookJournalLine>, PostingError> {
    let rows = observe::query_all(
        tx,
        Statement::from_sql_and_values(
            sea_orm::DatabaseBackend::Postgres,
            "SELECT id::text, journal_id::text, book_id::text, ordinal, account_id::text, \
             account_number, accounting_date::text, debit_amount::text, credit_amount::text, \
             currency, functional_debit::text, functional_credit::text, \
             functional_currency, dimension_set_id::text, tax_snapshot, source_event_id::text \
             FROM book_journal_lines WHERE journal_id = $1::uuid ORDER BY ordinal",
            [journal_id.to_string().into()],
        ),
    )
    .await?;
    rows.iter().map(row_to_line).collect()
}

/// The current book head (`None` when nothing has posted).
pub async fn book_head(
    tx: &DatabaseTransaction,
    book_id: Uuid,
) -> Result<Option<BookHead>, PostingError> {
    let row = observe::query_one(
        tx,
        Statement::from_sql_and_values(
            sea_orm::DatabaseBackend::Postgres,
            "SELECT book_id::text, head::text, last_journal_id::text \
             FROM book_heads WHERE book_id = $1::uuid",
            [book_id.to_string().into()],
        ),
    )
    .await?;
    row.map(|r| {
        Ok(BookHead {
            book_id: parse_uuid(&row_text(&r, "book_id")?)?,
            head: row_text(&r, "head")?
                .parse::<i64>()
                .map_err(|_| PostingError::retryable("head_decode"))?,
            last_journal_id: r
                .try_get::<Option<String>>("", "last_journal_id")
                .map_err(|e| PostingError::retryable(format!("row_decode:{e}")))?
                .map(|s| parse_uuid(&s))
                .transpose()?,
        })
    })
    .transpose()
}

fn parse_uuid(s: &str) -> Result<Uuid, PostingError> {
    Uuid::parse_str(s).map_err(|_| PostingError::retryable("uuid_decode"))
}

fn row_to_journal(r: &sea_orm::QueryResult) -> Result<BookJournal, PostingError> {
    Ok(BookJournal {
        id: parse_uuid(&row_text(r, "id")?)?,
        book_id: parse_uuid(&row_text(r, "book_id")?)?,
        entity_id: parse_uuid(&row_text(r, "entity_id")?)?,
        fiscal_period_id: parse_uuid(&row_text(r, "fiscal_period_id")?)?,
        head_seq: row_text(r, "head_seq")?
            .parse::<i64>()
            .map_err(|_| PostingError::retryable("head_seq_decode"))?,
        accounting_date: AccountingDate::parse(&row_text(r, "accounting_date")?)
            .map_err(|e| PostingError::retryable(format!("date_decode:{}", e.reason())))?,
        description: row_text(r, "description")?,
        source_event_id: parse_uuid(&row_text(r, "source_event_id")?)?,
        command_id: parse_uuid(&row_text(r, "command_id")?)?,
        reversal_of: r
            .try_get::<Option<String>>("", "reversal_of")
            .map_err(|e| PostingError::retryable(format!("row_decode:{e}")))?
            .map(|s| parse_uuid(&s))
            .transpose()?,
    })
}

fn row_to_line(r: &sea_orm::QueryResult) -> Result<BookJournalLine, PostingError> {
    Ok(BookJournalLine {
        id: parse_uuid(&row_text(r, "id")?)?,
        journal_id: parse_uuid(&row_text(r, "journal_id")?)?,
        book_id: parse_uuid(&row_text(r, "book_id")?)?,
        ordinal: r
            .try_get::<i32>("", "ordinal")
            .map_err(|e| PostingError::retryable(format!("row_decode:{e}")))?,
        account_id: parse_uuid(&row_text(r, "account_id")?)?,
        account_number: row_text(r, "account_number")?,
        accounting_date: AccountingDate::parse(&row_text(r, "accounting_date")?)
            .map_err(|e| PostingError::retryable(format!("date_decode:{}", e.reason())))?,
        debit_amount: row_text(r, "debit_amount")?,
        credit_amount: row_text(r, "credit_amount")?,
        currency: row_text(r, "currency")?,
        functional_debit: row_text(r, "functional_debit")?,
        functional_credit: row_text(r, "functional_credit")?,
        functional_currency: row_text(r, "functional_currency")?,
        dimension_set_id: r
            .try_get::<Option<String>>("", "dimension_set_id")
            .map_err(|e| PostingError::retryable(format!("row_decode:{e}")))?
            .map(|s| parse_uuid(&s))
            .transpose()?,
        tax_snapshot: r
            .try_get::<Option<serde_json::Value>>("", "tax_snapshot")
            .map_err(|e| PostingError::retryable(format!("row_decode:{e}")))?,
        source_event_id: parse_uuid(&row_text(r, "source_event_id")?)?,
    })
}
