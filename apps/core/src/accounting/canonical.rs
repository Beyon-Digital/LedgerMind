//! Canonical lane probe + read adapters for the accounting surface (HC03,
//! reduced HC11).
//!
//! Once a tenant profile is canonical-native (`legal_entity_profile
//! .migration_state` = `'SEEDED'` on provisioned tenants, `'ACTIVE'` once the
//! legacy-import pipeline finishes on migrated tenants) the legacy projection
//! surface is retired on that tenant: the
//! canonical runtime projects into book-scoped tables (`book_journals`,
//! `book_journal_lines`, `book_heads`) and `chart_of_accounts` remains the
//! canonical account master (the name predates Finance OS — the posting
//! bridge resolves accounts from it). This module holds the activation
//! probe plus the canonical read fragments so no report falls back to
//! `projected_ledger_entries`, the `current_balance` cache, or
//! `tax_postings` behind the reader's back.
//!
//! The write-side adapter (`post_wire_journal`) retired with the legacy
//! perimeter (RM-01/RM-11): the copilot gate now routes journal writes
//! through `finance::copilot::act_gate`, which resolves claims itself.

use uuid::Uuid;

use sea_orm::{ConnectionTrait, DatabaseTransaction, Statement};

use crate::finance::context;

/// Which projection surface a tenant's ledger reads/writes live on.
#[derive(Debug, Clone, Copy)]
pub enum LaneScope {
    /// Pre-activation: the legacy engine still owns the tenant's writes
    /// and legacy projections are the balance truth. Not a fallback — the
    /// tenant has not migrated.
    Legacy,
    /// Activated: the canonical runtime owns writes; reports read the
    /// book-scoped projections only. `book_id = None` means the profile
    /// activated but no ACTIVE PRIMARY book exists yet — the canonical
    /// read surface is then *empty* (never a legacy fallback).
    Canonical {
        entity_id: Uuid,
        book_id: Option<Uuid>,
    },
}

impl LaneScope {
    /// The ACTIVE PRIMARY book, or a nil UUID when the activated tenant has
    /// none — canonical selects then match no rows (empty canonical truth
    /// is the correct answer, not legacy data).
    pub fn canonical_book(&self) -> Uuid {
        match self {
            LaneScope::Legacy => Uuid::nil(),
            LaneScope::Canonical { book_id, .. } => book_id.unwrap_or_else(Uuid::nil),
        }
    }
}

/// Probe the tenant's lane inside an already tenant-scoped transaction.
/// Single-entity tenant schemas carry at most one profile row.
///
/// `'SEEDED'` counts as canonical: the provisioning pipeline
/// (`CONTEXT_SEEDED`) stamps freshly-provisioned tenants `SEEDED` and only
/// the catalog status flips at `ACTIVATED` — `migration_state='ACTIVE'` is
/// reached solely by the legacy-import pipeline (SEEDED → MAPPED →
/// EXPANDED → VERIFIED → ACTIVE). SEEDED tenants write book-scoped journals
/// from day one, so probing only `'ACTIVE'` reads the empty legacy lane and
/// every report/grounding snapshot comes back $0 (the copilot "no data"
/// bug). Mid-import states (MAPPED..VERIFIED) stay Legacy — their legacy
/// projections remain the read truth until activation verifies the import.
pub async fn scope(tx: &DatabaseTransaction) -> Result<LaneScope, sea_orm::DbErr> {
    let row = tx
        .query_one(Statement::from_string(
            sea_orm::DatabaseBackend::Postgres,
            "SELECT entity_id::text AS entity_id FROM legal_entity_profile \
             WHERE migration_state IN ('SEEDED', 'ACTIVE') \
             ORDER BY entity_id LIMIT 1"
                .to_string(),
        ))
        .await?;
    let Some(row) = row else {
        return Ok(LaneScope::Legacy);
    };
    let entity_id = Uuid::parse_str(&row.try_get::<String>("", "entity_id")?)
        .map_err(|e| sea_orm::DbErr::Custom(format!("entity_id decode: {e}")))?;
    let book_id = context::books::active_primary_book(tx, entity_id)
        .await
        .map_err(|e| sea_orm::DbErr::Custom(format!("primary book: {e}")))?;
    Ok(LaneScope::Canonical { entity_id, book_id })
}

/// How the statements count on a lane, in the words a report file prints. Kept
/// beside the SQL it describes.
pub fn statement_basis(lane: &LaneScope) -> &'static str {
    match lane {
        LaneScope::Legacy => "By posting time, in the currency of each entry",
        LaneScope::Canonical { .. } => "By accounting date, in the books' currency",
    }
}

/// `current_balance` column expression for the canonical lane: the sum of
/// the account's posted lines on the primary book, in the functional currency
/// like every other figure of a statement. `account_alias` is the
/// chart alias in the outer query (or bare `chart_of_accounts`); the
/// interpolated pieces are a UUID literal and a fixed alias — never user
/// input.
pub fn balance_expr(book_id: Uuid, account_alias: &str) -> String {
    format!(
        "(SELECT COALESCE(SUM(l.functional_debit - l.functional_credit), 0.0000) \
         FROM book_journal_lines l \
         WHERE l.account_id = {account_alias}.id AND l.book_id = '{book_id}')"
    )
}

/// `FROM`-fragment replacement for `projected_ledger_entries e` on the
/// canonical lane: book-scoped journal lines joined to their header for
/// the description the legacy table denormalized. Column shape is
/// compatible: `e.id`, `e.posted_at`, `e.debit_amount`, `e.credit_amount`,
/// `e.account_id`, `e.source_event_id`, `e.journal_id` (= legacy
/// `journal_entry_id`), and `j.description` (SELECT lists must name it —
/// `e.description` does not exist on the canonical shape).
pub fn ledger_from(book_id: Uuid) -> String {
    format!(
        "book_journal_lines e JOIN book_journals j \
         ON j.id = e.journal_id AND e.book_id = '{book_id}'"
    )
}
