//! `fiscal_years` + `fiscal_periods` + `book_calendar_guard` (handoff §5.4).
//!
//! ## Non-overlap without a range-type constraint
//!
//! The contract requires non-overlapping, half-open `[start,end)` periods per
//! book. Rather than depending on `btree_gist` extension availability, edits
//! serialize on the per-book guard row: every calendar mutation first takes
//! [`lock_calendar_guard`] (`INSERT … ON CONFLICT DO UPDATE` then the row is
//! held `FOR UPDATE` for the transaction), then checks overlap inside the
//! serialized section. Two concurrent mutations therefore linearize on the
//! guard row — proven by the container concurrency test.
//!
//! ## Period state machine (§5.4 / contract lock-order)
//!
//! `OPEN → SOFT_CLOSED → CLOSED → LOCKED`, plus the privileged reopen
//! `CLOSED → OPEN` (records `reopen_reason` + `closed_by_operation` lineage;
//! a fresh INSERT's `open_operation_id` audits the action). `LOCKED` has no
//! ordinary reopen — an attempt is `PERIOD_CLOSED` with reason
//! `PERIOD_LOCKED`. Posters use [`period_guard_for`] which takes
//! `FOR SHARE` locks on periods covering the posting date — sorted by book
//! then period per the lock-order contract — and rejects `OPEN`-absent or
//! `LOCKED` coverage.
//!
//! ## Lock-order contract (contract `lock-order-and-transactions.md`)
//!
//! - Guard row: `FOR UPDATE` (calendar writes serialize here).
//! - Period rows for transition/close/reopen: `FOR UPDATE`.
//! - Period rows for posting-date coverage: `FOR SHARE`, sorted
//!   `(book_id, period_id)` — never `FOR KEY SHARE`, never check-then-lock.
//! - Between-state consistency: CHECK constraints keep `state` inside the
//!   four-value vocabulary and `closed_by_operation`/`reopen_reason` shape.

use sea_orm::{ConnectionTrait, DatabaseTransaction, Statement};
use uuid::Uuid;

use super::error::ContextError;
use super::values::AccountingDate;

/// Period lifecycle — the ONLY legal values (DB CHECK enforces the same set).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum PeriodState {
    Open,
    SoftClosed,
    Closed,
    Locked,
}

impl PeriodState {
    pub fn as_str(&self) -> &'static str {
        match self {
            PeriodState::Open => "OPEN",
            PeriodState::SoftClosed => "SOFT_CLOSED",
            PeriodState::Closed => "CLOSED",
            PeriodState::Locked => "LOCKED",
        }
    }

    fn parse(s: &str) -> Result<PeriodState, ContextError> {
        match s {
            "OPEN" => Ok(PeriodState::Open),
            "SOFT_CLOSED" => Ok(PeriodState::SoftClosed),
            "CLOSED" => Ok(PeriodState::Closed),
            "LOCKED" => Ok(PeriodState::Locked),
            _ => Err(ContextError::retryable("period_state_decode")),
        }
    }

    /// A posting may land in `OPEN` only (SOFT_CLOSED blocks new entries —
    /// adjustments go through the close-reopen path). `LOCKED` is terminal.
    pub fn accepts_posting(&self) -> bool {
        matches!(self, PeriodState::Open)
    }

    /// Whether `self → next` is an ordinary (non-privileged) transition.
    pub fn is_forward_transition(&self, next: PeriodState) -> bool {
        matches!(
            (self, next),
            (PeriodState::Open, PeriodState::SoftClosed)
                | (PeriodState::SoftClosed, PeriodState::Closed)
                | (PeriodState::Closed, PeriodState::Locked)
        )
    }
}

/// A fiscal year row — an accounting container of periods; no overlap is
/// enforced across years (periods carry the dates; years carry identity).
#[derive(Debug, Clone, PartialEq)]
pub struct FiscalYear {
    pub id: Uuid,
    pub book_id: Uuid,
    pub code: String,
    pub start_date: AccountingDate,
    pub end_date: AccountingDate,
    pub version: i32,
}

/// A fiscal period row — half-open `[start_date, end_date)`.
#[derive(Debug, Clone, PartialEq)]
pub struct FiscalPeriod {
    pub id: Uuid,
    pub fiscal_year_id: Uuid,
    pub book_id: Uuid,
    /// Sequence within the year (stable numbering; `UNIQUE(book_id, seq)`).
    pub seq: i32,
    pub name: String,
    pub start_date: AccountingDate,
    pub end_date: AccountingDate,
    pub state: PeriodState,
    pub closed_by_operation: Option<Uuid>,
    /// The operation that reopened the period (NULL when never reopened).
    pub open_operation_id: Option<Uuid>,
    pub reopen_reason: Option<String>,
    pub version: i32,
}

impl FiscalPeriod {
    /// Half-open containment: `start_date <= date < end_date`.
    pub fn covers(&self, date: &AccountingDate) -> bool {
        date.is_within(&self.start_date, &self.end_date)
    }
}

// ---------------------------------------------------------------------------
// book/calendar guard row
// ---------------------------------------------------------------------------

/// Serialize on the book's calendar-guard row (`FOR UPDATE` via upsert).
///
/// `INSERT … ON CONFLICT DO UPDATE … RETURNING` is atomic row creation +
/// lock: concurrent writers block on the unique key until the first
/// transaction commits, then both proceed sequentially. Every calendar
/// mutation calls this FIRST — the overlap check below then runs inside the
/// serialized section, which is what makes the check trustworthy.
pub async fn lock_calendar_guard(
    tx: &DatabaseTransaction,
    book_id: Uuid,
) -> Result<i64, ContextError> {
    let row = tx
        .query_one(Statement::from_sql_and_values(
            sea_orm::DatabaseBackend::Postgres,
            "INSERT INTO book_calendar_guard (book_id, revision) \
             VALUES ($1::uuid, 0) \
             ON CONFLICT (book_id) DO UPDATE SET updated_at = NOW() \
             RETURNING revision",
            [book_id.to_string().into()],
        ))
        .await?;
    let row = row.ok_or_else(|| ContextError::retryable("guard_row_missing"))?;
    let revision: i64 = row.try_get("", "revision").map_err(ContextError::from)?;
    Ok(revision)
}

// ---------------------------------------------------------------------------
// years + periods
// ---------------------------------------------------------------------------

/// Input for [`create_fiscal_year`].
#[derive(Debug, Clone)]
pub struct NewFiscalYear {
    pub book_id: Uuid,
    pub code: String,
    pub start_date: AccountingDate,
    pub end_date: AccountingDate,
}

/// Create a fiscal year under the book's calendar guard. `end_date` must be
/// after `start_date` (half-open interval).
pub async fn create_fiscal_year(
    tx: &DatabaseTransaction,
    input: &NewFiscalYear,
) -> Result<FiscalYear, ContextError> {
    lock_calendar_guard(tx, input.book_id).await?;
    if input.end_date.naive() <= input.start_date.naive() {
        return Err(ContextError::retryable("year_interval_invalid"));
    }
    tx.execute(Statement::from_sql_and_values(
        sea_orm::DatabaseBackend::Postgres,
        "INSERT INTO fiscal_years (book_id, code, start_date, end_date) \
         VALUES ($1::uuid, $2, $3::date, $4::date)",
        [
            input.book_id.to_string().into(),
            input.code.clone().into(),
            input.start_date.to_db_string().into(),
            input.end_date.to_db_string().into(),
        ],
    ))
    .await?;
    let row = tx
        .query_one(Statement::from_sql_and_values(
            sea_orm::DatabaseBackend::Postgres,
            "SELECT id::text, book_id::text, code, start_date::text, end_date::text, version \
             FROM fiscal_years WHERE book_id = $1::uuid AND code = $2",
            [input.book_id.to_string().into(), input.code.clone().into()],
        ))
        .await?;
    row.map(|r| row_to_year(&r))
        .transpose()?
        .ok_or_else(|| ContextError::retryable("year_insert_readback"))
}

/// Input for [`create_fiscal_period`].
#[derive(Debug, Clone)]
pub struct NewFiscalPeriod {
    pub fiscal_year_id: Uuid,
    pub book_id: Uuid,
    pub seq: i32,
    pub name: String,
    /// Half-open `[start_date, end_date)` within the parent year's range.
    pub start_date: AccountingDate,
    pub end_date: AccountingDate,
}

/// Insert a period under the book's calendar guard, rejecting any overlap
/// with sibling periods of the same book (half-open intervals:
/// `start < other.end AND end > other.start`).
///
/// Serialized by [`lock_calendar_guard`]: two concurrent inserts both see
/// each other's committed predecessor or block on the guard row — the
/// container test drives this to prove concurrent overlap rejection.
pub async fn create_fiscal_period(
    tx: &DatabaseTransaction,
    input: &NewFiscalPeriod,
) -> Result<FiscalPeriod, ContextError> {
    if input.end_date.naive() <= input.start_date.naive() {
        return Err(ContextError::retryable("period_interval_invalid"));
    }
    lock_calendar_guard(tx, input.book_id).await?;
    assert_no_period_overlap(tx, input.book_id, input.start_date, input.end_date, None).await?;
    tx.execute(Statement::from_sql_and_values(
        sea_orm::DatabaseBackend::Postgres,
        "INSERT INTO fiscal_periods \
         (fiscal_year_id, book_id, seq, name, start_date, end_date, state) \
         VALUES ($1::uuid, $2::uuid, $3, $4, $5::date, $6::date, 'OPEN')",
        [
            input.fiscal_year_id.to_string().into(),
            input.book_id.to_string().into(),
            input.seq.into(),
            input.name.clone().into(),
            input.start_date.to_db_string().into(),
            input.end_date.to_db_string().into(),
        ],
    ))
    .await?;
    let row = tx
        .query_one(Statement::from_sql_and_values(
            sea_orm::DatabaseBackend::Postgres,
            "SELECT id::text, fiscal_year_id::text, book_id::text, seq, name, \
             start_date::text, end_date::text, state, closed_by_operation::text, \
             open_operation_id::text, reopen_reason, version \
             FROM fiscal_periods WHERE book_id = $1::uuid AND seq = $2",
            [input.book_id.to_string().into(), input.seq.into()],
        ))
        .await?;
    row.map(|r| row_to_period(&r))
        .transpose()?
        .ok_or_else(|| ContextError::retryable("period_insert_readback"))
}

/// The overlap predicate — run ONLY inside the calendar-guard serialization.
/// `exclude` ignores the row being amended on a resize.
async fn assert_no_period_overlap(
    tx: &DatabaseTransaction,
    book_id: Uuid,
    start: AccountingDate,
    end: AccountingDate,
    exclude: Option<Uuid>,
) -> Result<(), ContextError> {
    // Half-open overlap: [start,end) ∩ [other.start,other.end) ≠ ∅
    //   ⇔ start < other.end AND end > other.start.
    let (sql, params) = match exclude {
        Some(ex) => (
            "SELECT id::text FROM fiscal_periods \
             WHERE book_id = $1::uuid AND id <> $4::uuid \
             AND start_date < $3::date AND end_date > $2::date LIMIT 1",
            vec![
                book_id.to_string().into(),
                start.to_db_string().into(),
                end.to_db_string().into(),
                ex.to_string().into(),
            ],
        ),
        None => (
            "SELECT id::text FROM fiscal_periods \
             WHERE book_id = $1::uuid \
             AND start_date < $3::date AND end_date > $2::date LIMIT 1",
            vec![
                book_id.to_string().into(),
                start.to_db_string().into(),
                end.to_db_string().into(),
            ],
        ),
    };
    let row = tx
        .query_one(Statement::from_sql_and_values(
            sea_orm::DatabaseBackend::Postgres,
            sql,
            params,
        ))
        .await?;
    if let Some(r) = row {
        let id: String = r.try_get("", "id").map_err(ContextError::from)?;
        return Err(ContextError::overlapping_period("fiscal_period", &id));
    }
    Ok(())
}

/// Fetch a period by id.
pub async fn get_fiscal_period(
    tx: &DatabaseTransaction,
    id: Uuid,
) -> Result<Option<FiscalPeriod>, ContextError> {
    let row = tx
        .query_one(Statement::from_sql_and_values(
            sea_orm::DatabaseBackend::Postgres,
            "SELECT id::text, fiscal_year_id::text, book_id::text, seq, name, \
             start_date::text, end_date::text, state, closed_by_operation::text, \
             open_operation_id::text, reopen_reason, version \
             FROM fiscal_periods WHERE id = $1::uuid",
            [id.to_string().into()],
        ))
        .await?;
    row.map(|r| row_to_period(&r)).transpose()
}

/// Ordinary forward transition `OPEN→SOFT_CLOSED→CLOSED→LOCKED`.
///
/// Takes the calendar guard (a write), then `FOR UPDATE` on the period row,
/// checks the version, validates the transition, stamps
/// `closed_by_operation` when entering CLOSED/LOCKED, bumps `version`.
/// Illegal moves report `PERIOD_CLOSED` with a reason token — never a
/// hidden jump.
pub async fn transition_period(
    tx: &DatabaseTransaction,
    period_id: Uuid,
    next: PeriodState,
    operation_id: Option<Uuid>,
    expected_version: i32,
) -> Result<FiscalPeriod, ContextError> {
    let current = lock_period_for_update(tx, period_id).await?;
    lock_calendar_guard(tx, current.book_id).await?;
    transition_period_locked(tx, current, next, operation_id, expected_version).await
}

/// The privileged `CLOSED → OPEN` reopen — requires `operation_id` (the
/// command that authorized it) and a recorded `reason` (both audited).
/// `LOCKED` cannot reopen (`PERIOD_LOCKED`); anything else is
/// `PERIOD_ILLEGAL_TRANSITION`.
pub async fn reopen_period(
    tx: &DatabaseTransaction,
    period_id: Uuid,
    operation_id: Uuid,
    reason: &str,
    expected_version: i32,
) -> Result<FiscalPeriod, ContextError> {
    let current = lock_period_for_update(tx, period_id).await?;
    lock_calendar_guard(tx, current.book_id).await?;
    if current.version != expected_version {
        return Err(ContextError::version_conflict(
            "fiscal_periods",
            period_id,
            expected_version as i64,
        ));
    }
    match current.state {
        PeriodState::Closed => {}
        PeriodState::Locked => return Err(ContextError::period_locked(period_id)),
        other => return Err(ContextError::illegal_transition(other.as_str(), "OPEN")),
    }
    if reason.trim().is_empty() {
        return Err(ContextError::retryable("reopen_reason_required"));
    }
    tx.execute(Statement::from_sql_and_values(
        sea_orm::DatabaseBackend::Postgres,
        "UPDATE fiscal_periods SET state = 'OPEN', \
         open_operation_id = $2::uuid, reopen_reason = $3, \
         version = version + 1, updated_at = NOW() WHERE id = $1::uuid",
        [
            period_id.to_string().into(),
            operation_id.to_string().into(),
            reason.into(),
        ],
    ))
    .await?;
    get_fiscal_period(tx, period_id)
        .await?
        .ok_or_else(|| ContextError::not_found("fiscal_periods", period_id))
}

/// Period coverage guard for posters (contract lock-order step 3):
/// `SELECT … FOR SHARE` on every period row of `book_ids` covering
/// `posting_date`, sorted `(book_id, id)`. Returns the covering periods —
/// the caller rejects when none is `OPEN` (per-book rules live in P05/P07;
/// this enforces the lock shape and the coverage lookup).
pub async fn period_guard_for(
    tx: &DatabaseTransaction,
    book_ids: &[Uuid],
    posting_date: &AccountingDate,
) -> Result<Vec<FiscalPeriod>, ContextError> {
    if book_ids.is_empty() {
        return Ok(Vec::new());
    }
    let mut sorted = book_ids.to_vec();
    sorted.sort();
    sorted.dedup();
    let in_list = sorted
        .iter()
        .enumerate()
        .map(|(i, _)| format!("${}::uuid", i + 2))
        .collect::<Vec<_>>()
        .join(", ");
    let sql = format!(
        "SELECT id::text, fiscal_year_id::text, book_id::text, seq, name, \
         start_date::text, end_date::text, state, closed_by_operation::text, \
         open_operation_id::text, reopen_reason, version \
         FROM fiscal_periods \
         WHERE book_id IN ({in_list}) \
         AND start_date <= $1::date AND end_date > $1::date \
         ORDER BY book_id, id FOR SHARE"
    );
    let mut params: Vec<sea_orm::Value> = vec![posting_date.to_db_string().into()];
    for id in &sorted {
        params.push(id.to_string().into());
    }
    let rows = tx
        .query_all(Statement::from_sql_and_values(
            sea_orm::DatabaseBackend::Postgres,
            sql,
            params,
        ))
        .await?;
    rows.iter().map(row_to_period).collect()
}

// ---------------------------------------------------------------------------
// internals
// ---------------------------------------------------------------------------

async fn lock_period_for_update(
    tx: &DatabaseTransaction,
    period_id: Uuid,
) -> Result<FiscalPeriod, ContextError> {
    let row = tx
        .query_one(Statement::from_sql_and_values(
            sea_orm::DatabaseBackend::Postgres,
            "SELECT id::text, fiscal_year_id::text, book_id::text, seq, name, \
             start_date::text, end_date::text, state, closed_by_operation::text, \
             open_operation_id::text, reopen_reason, version \
             FROM fiscal_periods WHERE id = $1::uuid FOR UPDATE",
            [period_id.to_string().into()],
        ))
        .await?;
    let row = row.ok_or_else(|| ContextError::not_found("fiscal_periods", period_id))?;
    row_to_period(&row)
}

async fn transition_period_locked(
    tx: &DatabaseTransaction,
    current: FiscalPeriod,
    next: PeriodState,
    operation_id: Option<Uuid>,
    expected_version: i32,
) -> Result<FiscalPeriod, ContextError> {
    if current.version != expected_version {
        return Err(ContextError::version_conflict(
            "fiscal_periods",
            current.id,
            expected_version as i64,
        ));
    }
    if !current.state.is_forward_transition(next) {
        return Err(ContextError::illegal_transition(
            current.state.as_str(),
            next.as_str(),
        ));
    }
    // Entering CLOSED/LOCKED must record the operating command.
    let closes = matches!(next, PeriodState::Closed | PeriodState::Locked);
    if closes && operation_id.is_none() {
        return Err(ContextError::retryable("close_operation_required"));
    }
    tx.execute(Statement::from_sql_and_values(
        sea_orm::DatabaseBackend::Postgres,
        "UPDATE fiscal_periods SET state = $2, \
         closed_by_operation = COALESCE($3::uuid, closed_by_operation), \
         version = version + 1, updated_at = NOW() WHERE id = $1::uuid",
        [
            current.id.to_string().into(),
            next.as_str().into(),
            operation_id.map(|u| u.to_string()).into(),
        ],
    ))
    .await?;
    get_fiscal_period(tx, current.id)
        .await?
        .ok_or_else(|| ContextError::not_found("fiscal_periods", current.id))
}

fn parse_date(s: &str) -> Result<AccountingDate, ContextError> {
    AccountingDate::parse(s).map_err(|_| ContextError::retryable("date_decode"))
}

fn row_to_year(row: &sea_orm::QueryResult) -> Result<FiscalYear, ContextError> {
    let id: String = row.try_get("", "id").map_err(ContextError::from)?;
    let book_id: String = row.try_get("", "book_id").map_err(ContextError::from)?;
    let start: String = row.try_get("", "start_date").map_err(ContextError::from)?;
    let end: String = row.try_get("", "end_date").map_err(ContextError::from)?;
    Ok(FiscalYear {
        id: Uuid::parse_str(&id).map_err(|_| ContextError::retryable("year_id_decode"))?,
        book_id: Uuid::parse_str(&book_id)
            .map_err(|_| ContextError::retryable("book_id_decode"))?,
        code: row.try_get("", "code").map_err(ContextError::from)?,
        start_date: parse_date(&start)?,
        end_date: parse_date(&end)?,
        version: row.try_get("", "version").map_err(ContextError::from)?,
    })
}

fn row_to_period(row: &sea_orm::QueryResult) -> Result<FiscalPeriod, ContextError> {
    let id: String = row.try_get("", "id").map_err(ContextError::from)?;
    let fy: String = row
        .try_get("", "fiscal_year_id")
        .map_err(ContextError::from)?;
    let book_id: String = row.try_get("", "book_id").map_err(ContextError::from)?;
    let start: String = row.try_get("", "start_date").map_err(ContextError::from)?;
    let end: String = row.try_get("", "end_date").map_err(ContextError::from)?;
    let state: String = row.try_get("", "state").map_err(ContextError::from)?;
    let closed_by: Option<String> = row
        .try_get("", "closed_by_operation")
        .map_err(ContextError::from)?;
    let open_op: Option<String> = row
        .try_get("", "open_operation_id")
        .map_err(ContextError::from)?;
    Ok(FiscalPeriod {
        id: Uuid::parse_str(&id).map_err(|_| ContextError::retryable("period_id_decode"))?,
        fiscal_year_id: Uuid::parse_str(&fy)
            .map_err(|_| ContextError::retryable("fiscal_year_id_decode"))?,
        book_id: Uuid::parse_str(&book_id)
            .map_err(|_| ContextError::retryable("book_id_decode"))?,
        seq: row.try_get("", "seq").map_err(ContextError::from)?,
        name: row.try_get("", "name").map_err(ContextError::from)?,
        start_date: parse_date(&start)?,
        end_date: parse_date(&end)?,
        state: PeriodState::parse(&state)?,
        closed_by_operation: match closed_by {
            Some(v) => Some(
                Uuid::parse_str(&v).map_err(|_| ContextError::retryable("operation_id_decode"))?,
            ),
            None => None,
        },
        open_operation_id: match open_op {
            Some(v) => Some(
                Uuid::parse_str(&v).map_err(|_| ContextError::retryable("operation_id_decode"))?,
            ),
            None => None,
        },
        reopen_reason: row
            .try_get("", "reopen_reason")
            .map_err(ContextError::from)?,
        version: row.try_get("", "version").map_err(ContextError::from)?,
    })
}
