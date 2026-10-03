//! Consistent-snapshot machinery (handoff §11.2/§17.4/§781): multi-SELECT
//! reports run under one recorded snapshot so dependent reads never mix
//! snapshots, and the captured `pg_snapshot` vector rides inside keyset
//! cursors so later pages replay under the same recorded cutoff — a
//! backdated posting can never create contradictory figures between
//! pages.
//!
//! Mechanics: inside the tenant transaction the lane issues `SET
//! TRANSACTION ISOLATION LEVEL REPEATABLE READ, READ ONLY` before the
//! first query (SET/utility statements do not acquire a snapshot), then
//! captures `clock_timestamp()`, `txid_current()` and
//! `txid_current_snapshot()` with the first SELECT — that is the recorded
//! cutoff. Every subsequent statement additionally binds the snapshot's
//! xmin/xmax/xip visibility test directly, so a page replayed in a later
//! transaction under the same token reads the identical committed rows
//! (immutable event facts plus each mutable row's snapshot-time version).

use sea_orm::{ConnectionTrait, DatabaseTransaction};
use serde_json::json;

use super::error::SmeReportError;
use super::rowutil as ru;
use super::types::{ReadCutoff, SnapshotToken};

/// Pins `REPEATABLE READ, READ ONLY` on the surrounding transaction —
/// must run before the transaction's first SELECT (utility statements
/// such as the wrapper's `SET LOCAL search_path` do not count).
pub async fn pin_read_snapshot(tx: &DatabaseTransaction) -> Result<(), SmeReportError> {
    tx.execute_unprepared("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ, READ ONLY")
        .await
        .map_err(SmeReportError::storage)
        .map(|_| ())
}

/// Captures the recorded cutoff — the transaction snapshot must already
/// exist (the binding check's first SELECT acquired it); the first
/// SELECT here merely reads it back via `txid_current_snapshot()`.
pub async fn begin_snapshot(
    tx: &DatabaseTransaction,
    accounting_cutoff: &str,
) -> Result<ReadCutoff, SmeReportError> {
    // First SELECT acquires the transaction snapshot; pg_current_snapshot
    // then reports the xmin:xmax:xip vector all later pages bind to.
    let row = tx
        .query_one(ru::stmt(
            "SELECT clock_timestamp()::text AS read_at, txid_current()::text AS txid, \
             txid_current_snapshot()::text AS snap",
            vec![],
        ))
        .await
        .map_err(SmeReportError::storage)?
        .ok_or_else(|| SmeReportError::dependency("snapshot_cutoff_missing"))?;
    let read_at = ru::req_str(&row, "read_at")?;
    let snap = ru::req_str(&row, "snap")?;
    if SnapshotToken::parse(&snap).is_none() {
        return Err(SmeReportError::dependency("snapshot_cutoff_decode"));
    }
    let _ = ru::req_str(&row, "txid")?;
    Ok(ReadCutoff {
        spec_version: super::types::REPORT_VERSION,
        accounting_cutoff: accounting_cutoff.to_string(),
        read_at,
        snapshot: snap,
    })
}

/// A `ReadCutoff` minted outside a snapshot transaction — used only for
/// report shapes that read under a caller-supplied snapshot token where
/// no fresh capture exists (the cutoff still names the accounting
/// boundary and the replayed snapshot vector).
pub fn cutoff_for_token(token: &SnapshotToken, accounting_cutoff: &str) -> ReadCutoff {
    ReadCutoff {
        spec_version: super::types::REPORT_VERSION,
        accounting_cutoff: accounting_cutoff.to_string(),
        read_at: crate::render::format_utc_isoformat(chrono::Utc::now()),
        snapshot: token.render(),
    }
}

/// The SQL visibility bound for one aliased table under a recorded
/// snapshot. A row version is part of the snapshot iff its creator
/// committed before the snapshot's `xmax` horizon and was not in-flight
/// (`xip`), and the row was not already superseded/deleted by a
/// transaction inside the snapshot:
///
/// ```sql
/// -- append-only tables (deletable = false):
/// ({a}.xmin::text)::bigint < $xmax
///   AND NOT ({a}.xmin::text)::bigint = ANY($xips::bigint[])
///   AND NOT EXISTS (
///     SELECT 1 FROM <table> n
///     WHERE n.<pk> = {a}.<pk>
///       AND (n.xmin::text)::bigint < $xmax
///       AND NOT (n.xmin::text)::bigint = ANY($xips::bigint[])
///       AND ((n.xmin::text)::bigint > ({a}.xmin::text)::bigint
///            OR ((n.xmin::text)::bigint = ({a}.xmin::text)::bigint
///                AND (n.xmax::text)::bigint = 0
///                AND ({a}.xmax::text)::bigint <> 0)))
///
/// -- deletable tables (deletable = true):
/// ({a}.xmin::text)::bigint < $xmax
///   AND NOT ({a}.xmin::text)::bigint = ANY($xips::bigint[])
///   AND (({a}.xmax::text)::bigint = 0
///        OR ({a}.xmax::text)::bigint = ({a}.xmin::text)::bigint
///        OR ({a}.xmax::text)::bigint >= $xmax
///        OR ({a}.xmax::text)::bigint = ANY($xips::bigint[]))
/// ```
///
/// `$xips` binds a comma-joined text token (`string_to_array` splits it
/// — `NULLIF(''…)` keeps the empty snapshot's xip list a real empty
/// array, never NULL).
///
/// The xmin arm is the same everywhere: the row version's inserting
/// transaction must have committed before the snapshot's `xmax` horizon
/// and not be in-flight (`xip`). Supersession/deletion differs:
///
/// * `deletable = false` — append-only finance tables (open items,
///   settlement sources, allocation events, journals/lines,
///   payment_records, corrections, chart): nothing hard-deletes, so an
///   `xmax` stamp is a **lock mark** (`SELECT … FOR UPDATE`, same-tx
///   insert+update) or a supersede — and `t_infomask` isn't readable
///   from SQL, so the bound discriminates instead by *existence*: a
///   newer version of the same primary key that is itself visible at
///   the snapshot means this version was already superseded then. No
///   newer visible version ⇒ still the head ⇒ keep it, whatever
///   `xmax` says. Same-xmin ties (one tx inserted then marked/updated)
///   resolve through `xmax`: the marked version dies only if an
///   unmarked sibling exists.
/// * `deletable = true` — tables with real `DELETE` paths
///   (`commercial_headers_v2`, `account_role_mappings`): a committed
///   `xmax` below the horizon that isn't in-flight is a genuine
///   pre-capture delete (or supersede — same verdict). A lock-marked
///   live row is indistinguishable from that delete via system columns,
///   so the bound errs conservative: it drops the row, never invents
///   one. Post-snapshot deletes stay readable through the
///   `xmax >= $xmax`/`xmax ∈ xips` arms.
///
/// Returns the fragment with `$xmax`/`$xips` placeholders; the caller
/// pushes the bound values into its parameter list (see
/// [`push_visibility_params`]). `table`/`pk` are literal identifiers
/// the caller already chose (never user input).
pub fn visibility_bound(
    alias: &str,
    xmax_idx: usize,
    xip_idx: usize,
    table: &str,
    pk: &str,
    deletable: bool,
) -> String {
    let xips = format!(
        "COALESCE(string_to_array(NULLIF(${xip}, ''), ',')::bigint[], '{{}}'::bigint[])",
        xip = xip_idx
    );
    let xmin_bound = format!(
        "({alias}.xmin::text)::bigint < ${xmax} \
         AND NOT ({alias}.xmin::text)::bigint = ANY({xips})",
        alias = alias,
        xmax = xmax_idx,
        xips = xips,
    );
    if deletable {
        return format!(
            "({xmin} \
             AND (({alias}.xmax::text)::bigint = 0 \
                  OR ({alias}.xmax::text)::bigint = ({alias}.xmin::text)::bigint \
                  OR ({alias}.xmax::text)::bigint >= ${xmax} \
                  OR ({alias}.xmax::text)::bigint = ANY({xips})))",
            xmin = xmin_bound,
            alias = alias,
            xmax = xmax_idx,
            xips = xips,
        );
    }
    format!(
        "({xmin} \
         AND NOT EXISTS ( \
           SELECT 1 FROM {table} n \
           WHERE n.{pk} = {alias}.{pk} \
             AND (n.xmin::text)::bigint < ${xmax} \
             AND NOT (n.xmin::text)::bigint = ANY({xips}) \
             AND ((n.xmin::text)::bigint > ({alias}.xmin::text)::bigint \
                  OR ((n.xmin::text)::bigint = ({alias}.xmin::text)::bigint \
                      AND (n.xmax::text)::bigint = 0 \
                      AND ({alias}.xmax::text)::bigint <> 0)) \
         ))",
        xmin = xmin_bound,
        table = table,
        pk = pk,
        alias = alias,
        xmax = xmax_idx,
        xips = xips,
    )
}

/// Pushes `xmax` (i64) + `xips` (comma-joined text) parameters for
/// `visibility_bound` fragments — call once per statement using it.
pub fn push_visibility_params(params: &mut Vec<sea_orm::Value>, token: &SnapshotToken) {
    params.push(token.xmax.into());
    params.push(
        token
            .xips
            .iter()
            .map(|x| x.to_string())
            .collect::<Vec<_>>()
            .join(",")
            .into(),
    );
}

// ---------------------------------------------------------------------------
// mutable-header reads — current version + append-only existence proof
// ---------------------------------------------------------------------------
//
// `ar_/ap_open_items`, `ar_/ap_settlement_sources` and `payment_records`
// are never DELETEd, but they ARE UPDATEd (allocated totals, lifecycle,
// dispute fields — never the columns reports read: every report column
// on these tables is insert-immutable). A later transaction cannot
// resurrect a superseded version — its `xmin` filter would drop the
// updated row outright (exactly the failure `visibility_bound` produced
// on replay: a payment between pages vanished the item).
//
// So mutable tables replay differently: read the *currently* visible
// version (immutable facts are version-independent) and require an
// append-only WITNESS proving the row already existed at the captured
// snapshot — its issue journal or an allocation event touching it,
// each bound by [`visibility_bound`]. A post-snapshot-created row
// (even a backdated one) has no snapshot-visible witness and stays
// excluded; a snapshot-era row updated or lock-marked afterwards still
// proves out and contributes identical facts.
//
// Rows with no surviving witness are excluded conservatively — the
// report degrades to a gap, never invents facts.

/// `EXISTS` over `book_journals` bound to the snapshot — the witness a
/// mutable row was materialized before the cutoff. `journal_expr` is
/// the SQL expression naming the candidate journal id
/// (`i.issue_journal_id`, `s.journal_id`, …) and `entity_expr` the
/// outer row's entity column for the entity cross-check.
pub fn journal_proof(
    journal_expr: &str,
    entity_expr: &str,
    xmax_idx: usize,
    xip_idx: usize,
) -> String {
    format!(
        "EXISTS (SELECT 1 FROM book_journals jp \
         WHERE jp.id = {journal_expr} AND jp.entity_id = {entity_expr} AND {vis})",
        journal_expr = journal_expr,
        entity_expr = entity_expr,
        vis = visibility_bound("jp", xmax_idx, xip_idx, "book_journals", "id", false),
    )
}

/// `EXISTS` over an append-only event table bound to the snapshot —
/// secondary witness for rows whose journal link can be NULL (unapplied
/// cash before its first money journal, journal-less consume rows).
pub fn event_proof(
    table: &str,
    link_col: &str,
    link_expr: &str,
    entity_expr: &str,
    xmax_idx: usize,
    xip_idx: usize,
) -> String {
    format!(
        "EXISTS (SELECT 1 FROM {table} pe \
         WHERE pe.{link_col} = {link_expr} AND pe.entity_id = {entity_expr} AND {vis})",
        table = table,
        link_col = link_col,
        link_expr = link_expr,
        entity_expr = entity_expr,
        vis = visibility_bound("pe", xmax_idx, xip_idx, table, "allocation_id", false),
    )
}

/// `EXISTS` proving a row's CREATION transaction committed: a
/// `command_effects` row for the row's `created_command_id`. Effects
/// are appended in the same commit as the business writes (handoff
/// §6.4 step 10 — "effects + receipt + audit, same tx ... nothing is
/// partial"), the table is insert-only, and the row carries no
/// `entity_id` (command ids are globally unique). This is the witness
/// for rows whose materialization may lag their linked journal: a
/// credit-note settlement created lazily on first apply has
/// `created_command_id` = the apply command, not the earlier issue
/// command — so it is snapshot-visible exactly when its creation
/// command is.
pub fn creation_effect_proof(created_col: &str, xmax_idx: usize, xip_idx: usize) -> String {
    format!(
        "EXISTS (SELECT 1 FROM command_effects ce \
         WHERE ce.command_id = {created_col} AND {vis})",
        created_col = created_col,
        vis = visibility_bound(
            "ce",
            xmax_idx,
            xip_idx,
            "command_effects",
            "effect_id",
            false
        ),
    )
}

/// `EXISTS` proving a settlement through one of its money rows: a
/// `payment_records` row that itself carries a snapshot-visible journal.
pub fn settlement_payment_proof(
    settlement_expr: &str,
    entity_expr: &str,
    xmax_idx: usize,
    xip_idx: usize,
) -> String {
    format!(
        "EXISTS (SELECT 1 FROM payment_records ps \
         JOIN book_journals pj ON pj.id = ps.journal_id AND pj.entity_id = ps.entity_id \
         WHERE ps.settlement_id = {settlement_expr} AND ps.entity_id = {entity_expr} \
           AND {vis})",
        settlement_expr = settlement_expr,
        entity_expr = entity_expr,
        vis = visibility_bound("pj", xmax_idx, xip_idx, "book_journals", "id", false),
    )
}

/// JSON rendering of a read cutoff for report payloads.
pub fn cutoff_json(cutoff: &ReadCutoff) -> serde_json::Value {
    json!({
        "spec_version": cutoff.spec_version,
        "accounting_cutoff": cutoff.accounting_cutoff,
        "read_at": cutoff.read_at,
        "snapshot": cutoff.snapshot,
    })
}

/// The entity guard every report SELECT shares — reads never escape the
/// resolved tenant's entity.
pub fn entity_guard(alias: &str, idx: usize) -> String {
    format!("{alias}.entity_id = ${idx}::uuid", alias = alias, idx = idx)
}
