//! Source-plane snapshot reads — the ADR-07 boundary made concrete.
//!
//! `read_source` opens ONE short read transaction on a member's own plane
//! (catalog-derived routing, never the caller's tenant) and takes:
//!   * `book_heads.head` twice — before and after the data read. A moved
//!     watermark inside the snapshot window means the source was writing;
//!     the row is disclosed `STALE`, never silently trusted.
//!   * the pinned `books` row (kind/lifecycle/currency/policy_version/
//!     version),
//!   * every `book_journals` + `book_journal_lines` in the observed
//!     prefix (`head_seq <= head`) at or before the cutoff,
//!   * the plane's `ic_operations` rows (matched later against other
//!     members' planes by `correlation_id`).
//!
//! Reads never write and never mix planes — different databases provide
//! NO globally atomic snapshot, so the manifest records exactly what was
//! observed (watermark + versions + observed_at) per source.

use sea_orm::{ConnectionTrait, DatabaseTransaction};
use uuid::Uuid;

use crate::finance::context::AccountingDate;

use super::error::ConsError;
use super::rowutil as ru;
use super::types::ConsMember;

/// One source book's observed prefix — everything the run needs to
/// translate the member without touching its plane again.
#[derive(Debug)]
pub struct SourceSnapshot {
    /// `book_heads.head` observed before the data read.
    pub head_before: i64,
    /// `book_heads.head` observed after — differ ⇒ the source was writing
    /// during the snapshot (STALE).
    pub head_after: i64,
    pub book_kind: String,
    pub book_lifecycle: String,
    pub book_version: i32,
    pub book_currency: String,
    pub book_policy_version: Option<String>,
    /// `legal_entity_profile.version` on the source plane.
    pub entity_config_version: i32,
    /// Functional currency — `books.currency` with the entity profile's
    /// functional fallback (mirrors the E02 backfill semantics).
    pub functional_currency: String,
    pub journals: Vec<SourceJournal>,
    /// This plane's `ic_operations` rows (both recorded sides live on
    /// their own plane's copy).
    pub ic_operations: Vec<IcRow>,
    /// The member book's due-role account bindings — `(account_role,
    /// account_id, account_number)` for INTERCOMPANY_DUE_FROM /
    /// INTERCOMPANY_DUE_TO — so elimination amounts resolve
    /// authoritatively, never positionally.
    pub ic_accounts: Vec<(String, Uuid, String)>,
}

/// A posted source journal inside the observed prefix.
#[derive(Debug)]
pub struct SourceJournal {
    pub journal_id: Uuid,
    pub head_seq: i64,
    pub accounting_date: AccountingDate,
    pub description: String,
    pub source_event_id: Uuid,
    pub command_id: Uuid,
    pub lines: Vec<SourceLine>,
}

/// One posted line of a source journal (functional amounts).
#[derive(Debug)]
pub struct SourceLine {
    pub line_id: Uuid,
    pub ordinal: i32,
    pub account_number: String,
    pub debit: rust_decimal::Decimal,
    pub credit: rust_decimal::Decimal,
    pub functional_currency: String,
}

/// The `ic_operations` row shape a matcher needs — the E05 saga identity
/// plus committed/compensation journal linkage.
#[derive(Debug)]
pub struct IcRow {
    pub operation_id: Uuid,
    pub entity_id: Uuid,
    pub correlation_id: String,
    pub recorded_side: String,
    pub counterpart_entity_id: Uuid,
    pub state: String,
    pub committed_journal_id: Option<Uuid>,
    pub compensation_journal_id: Option<Uuid>,
    pub book_id: Uuid,
}

async fn read_head(tx: &DatabaseTransaction, book_id: &Uuid) -> Result<i64, ConsError> {
    let row = tx
        .query_one(ru::stmt(
            "SELECT head::text AS head FROM book_heads WHERE book_id = $1::uuid",
            vec![book_id.to_string().into()],
        ))
        .await
        .map_err(ConsError::storage)?;
    match row {
        Some(r) => ru::req_str(&r, "head")?
            .parse()
            .map_err(|_| ConsError::dependency("head_decode")),
        None => Ok(0),
    }
}

/// Read a member's source plane inside one transaction. The caller has
/// already re-validated the recorded grant; this function only reads.
pub async fn read_source(
    tx: &DatabaseTransaction,
    member: &ConsMember,
    cutoff: &AccountingDate,
) -> Result<SourceSnapshot, ConsError> {
    let head_before = read_head(tx, &member.source_book_id).await?;

    let book = tx
        .query_one(ru::stmt(
            "SELECT kind::text AS kind, lifecycle::text AS lifecycle, \
                    version::text AS version, currency::text AS currency, \
                    policy_version, entity_id::text AS entity_id \
             FROM books WHERE id = $1::uuid",
            vec![member.source_book_id.to_string().into()],
        ))
        .await
        .map_err(ConsError::storage)?
        .ok_or_else(|| ConsError::not_found("books", member.source_book_id))?;
    let book_entity: Uuid = ru::req_uuid(&book, "entity_id")?;
    if book_entity != member.source_entity_id {
        // A book that belongs to another entity is a fabricated binding —
        // the member row names a source book the entity does not own.
        return Err(ConsError::forbidden("source_book_entity_mismatch"));
    }
    let profile = tx
        .query_one(ru::stmt(
            "SELECT functional_currency::text AS fc, version::text AS version \
             FROM legal_entity_profile WHERE entity_id = $1::uuid",
            vec![member.source_entity_id.to_string().into()],
        ))
        .await
        .map_err(ConsError::storage)?
        .ok_or_else(|| ConsError::not_found("legal_entity_profile", member.source_entity_id))?;
    let functional = ru::opt_str(&book, "currency")?
        .unwrap_or_else(|| ru::req_str(&profile, "fc").unwrap_or_default());
    let entity_config_version: i32 = ru::req_str(&profile, "version")?
        .parse()
        .map_err(|_| ConsError::dependency("entity_version_decode"))?;

    // The observed prefix: head-bounded + cutoff-bounded. Journals beyond
    // the watermark or after the cutoff are simply not part of THIS run's
    // declared input (the manifest records both bounds).
    let journals = tx
        .query_all(ru::stmt(
            "SELECT id::text AS id, head_seq::text AS head_seq, \
                    accounting_date::text AS accounting_date, description, \
                    source_event_id::text AS source_event_id, \
                    command_id::text AS command_id \
             FROM book_journals \
             WHERE book_id = $1::uuid AND head_seq <= $2 \
               AND accounting_date <= $3::date \
             ORDER BY book_journals.head_seq",
            vec![
                member.source_book_id.to_string().into(),
                head_before.into(),
                cutoff.to_db_string().into(),
            ],
        ))
        .await
        .map_err(ConsError::storage)?;
    let mut out = Vec::with_capacity(journals.len());
    for j in &journals {
        let journal_id = ru::req_uuid(j, "id")?;
        let lines = tx
            .query_all(ru::stmt(
                "SELECT id::text AS id, ordinal::text AS ordinal, account_number, \
                        functional_debit::text AS functional_debit, \
                        functional_credit::text AS functional_credit, \
                        functional_currency::text AS functional_currency \
                 FROM book_journal_lines WHERE journal_id = $1::uuid \
                 ORDER BY book_journal_lines.ordinal",
                vec![journal_id.to_string().into()],
            ))
            .await
            .map_err(ConsError::storage)?;
        let mut out_lines = Vec::with_capacity(lines.len());
        for l in &lines {
            out_lines.push(SourceLine {
                line_id: ru::req_uuid(l, "id")?,
                ordinal: ru::req_str(l, "ordinal")?
                    .parse()
                    .map_err(|_| ConsError::dependency("ordinal_decode"))?,
                account_number: ru::req_str(l, "account_number")?,
                debit: ru::req_dec(l, "functional_debit")?,
                credit: ru::req_dec(l, "functional_credit")?,
                functional_currency: ru::req_str(l, "functional_currency")?,
            });
        }
        out.push(SourceJournal {
            journal_id,
            head_seq: ru::req_str(j, "head_seq")?
                .parse()
                .map_err(|_| ConsError::dependency("head_seq_decode"))?,
            accounting_date: ru::req_date(j, "accounting_date")?,
            description: ru::req_str(j, "description")?,
            source_event_id: ru::req_uuid(j, "source_event_id")?,
            command_id: ru::req_uuid(j, "command_id")?,
            lines: out_lines,
        });
    }

    // The IC spine may not exist on a plane the E05 migration has not
    // reached — `to_regclass` keeps that a zero-row fact, not a fault.
    let ic = if table_exists(tx, "ic_operations").await? {
        tx.query_all(ru::stmt(
            "SELECT operation_id::text AS operation_id, entity_id::text AS entity_id, \
                    correlation_id, recorded_side::text AS recorded_side, \
                    counterpart_entity_id::text AS counterpart_entity_id, \
                    state::text AS state, \
                    committed_journal_id::text AS committed_journal_id, \
                    compensation_journal_id::text AS compensation_journal_id, \
                    book_id::text AS book_id \
             FROM ic_operations WHERE entity_id = $1::uuid",
            vec![member.source_entity_id.to_string().into()],
        ))
        .await
        .map_err(ConsError::storage)?
    } else {
        Vec::new()
    };
    let mut ic_ops = Vec::with_capacity(ic.len());
    for r in &ic {
        ic_ops.push(IcRow {
            operation_id: ru::req_uuid(r, "operation_id")?,
            entity_id: ru::req_uuid(r, "entity_id")?,
            correlation_id: ru::req_str(r, "correlation_id")?,
            recorded_side: ru::req_str(r, "recorded_side")?,
            counterpart_entity_id: ru::req_uuid(r, "counterpart_entity_id")?,
            state: ru::req_str(r, "state")?,
            committed_journal_id: ru::opt_uuid(r, "committed_journal_id")?,
            compensation_journal_id: ru::opt_uuid(r, "compensation_journal_id")?,
            book_id: ru::req_uuid(r, "book_id")?,
        });
    }

    let ic_accounts = if table_exists(tx, "account_role_mappings").await? {
        tx.query_all(ru::stmt(
            "SELECT m.account_role::text AS account_role, \
                    m.account_id::text AS account_id, \
                    c.account_number \
             FROM account_role_mappings m \
             JOIN chart_of_accounts c ON c.id = m.account_id \
             WHERE m.book_id = $1::uuid \
               AND m.account_role IN ('INTERCOMPANY_DUE_FROM','INTERCOMPANY_DUE_TO')",
            vec![member.source_book_id.to_string().into()],
        ))
        .await
        .map_err(ConsError::storage)?
    } else {
        Vec::new()
    };
    let mut due_accounts = Vec::with_capacity(ic_accounts.len());
    for r in &ic_accounts {
        due_accounts.push((
            ru::req_str(r, "account_role")?,
            ru::req_uuid(r, "account_id")?,
            ru::req_str(r, "account_number")?,
        ));
    }

    let head_after = read_head(tx, &member.source_book_id).await?;
    Ok(SourceSnapshot {
        head_before,
        head_after,
        book_kind: ru::req_str(&book, "kind")?,
        book_lifecycle: ru::req_str(&book, "lifecycle")?,
        book_version: ru::req_str(&book, "version")?
            .parse()
            .map_err(|_| ConsError::dependency("book_version_decode"))?,
        book_currency: ru::opt_str(&book, "currency")?.unwrap_or_default(),
        book_policy_version: ru::opt_str(&book, "policy_version")?,
        entity_config_version,
        functional_currency: functional,
        journals: out,
        ic_operations: ic_ops,
        ic_accounts: due_accounts,
    })
}

/// The pre-write freshness sweep: re-read each source's `book_heads.head`
/// right before the run commits. Any movement since the snapshot marks
/// the source STALE — disclosed, never silently trusted.
pub async fn current_head(tx: &DatabaseTransaction, book_id: &Uuid) -> Result<i64, ConsError> {
    read_head(tx, book_id).await
}

/// `true` when `name` resolves as a relation in the caller's search_path —
/// lets a snapshot treat a not-yet-migrated table as an empty set.
pub async fn table_exists(tx: &DatabaseTransaction, name: &str) -> Result<bool, ConsError> {
    let row = tx
        .query_one(ru::stmt(
            "SELECT to_regclass($1)::text AS r",
            vec![name.to_string().into()],
        ))
        .await
        .map_err(ConsError::storage)?;
    Ok(row
        .and_then(|r| ru::opt_str(&r, "r").ok().flatten())
        .is_some())
}
