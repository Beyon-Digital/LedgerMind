//! Bank-line commit (handoff §12.1/§12.3): staged `PARSED` rows commit
//! to `bank_statement_lines` as a batch inside one command.
//!
//! Dedupe is a CLAIM, never a content guess: each line carries the
//! deterministic `source_row_key` (provider-ref rows dedupe across
//! files, file rows dedupe per import source) — `INSERT ... ON CONFLICT
//! (entity_id, source_row_key) DO NOTHING` is the at-least-once fence;
//! a re-commit replays every row as `deduplicated` and writes nothing
//! twice.
//!
//! Ambiguous equal-value rows are PRESERVED: when a fresh line's
//! `line_fingerprint` (date+amount+currency+direction per account)
//! collides with an already-committed line under a DIFFERENT
//! `source_row_key`, every line in the fingerprint group is flagged
//! `ambiguous` and a `bank.line.ambiguous` WorkItem lists all colliding
//! line ids — both rows stay until a human adjudicates. No global
//! amount/date dedupe deletes anything.
//!
//! Commit NEVER posts a journal — bank lines land `recon_status =
//! 'QUEUED'` for the reconciliation stage (K02/K03); matching and
//! posting are not this lane's work.

use sea_orm::{ConnectionTrait, DatabaseTransaction};
use serde_json::json;
use uuid::Uuid;

use super::digest;
use super::error::BankingError;
use super::imports;
use super::rowutil::{self, opt_str, opt_uuid, req_i64, req_str, req_uuid};
use super::types::{BankImportRow, StagedRow};
use crate::finance::commands::uow::Invocation;
use crate::finance::workflow::types::NewWorkItem;
use crate::finance::workflow::workitem;

const ROW_COLS: &str = "staged_row_id::text, import_id::text, row_index::text, \
     source_row_key, provider_ref, line_fingerprint, booking_date::text, \
     value_date::text, amount::text, currency, direction, description, \
     reference, payee, raw::text, status, parse_error, bank_line_id::text";

fn staged_of(r: &sea_orm::QueryResult) -> Result<StagedRow, BankingError> {
    Ok(StagedRow {
        staged_row_id: req_uuid(opt_str(r, "staged_row_id")?, "staged_row_id")?,
        import_id: req_uuid(opt_str(r, "import_id")?, "import_id")?,
        row_index: req_i64(r, "row_index")?,
        source_row_key: req_str(r, "source_row_key")?,
        provider_ref: opt_str(r, "provider_ref")?,
        line_fingerprint: opt_str(r, "line_fingerprint")?,
        booking_date: opt_str(r, "booking_date")?,
        value_date: opt_str(r, "value_date")?,
        amount: opt_str(r, "amount")?,
        currency: opt_str(r, "currency")?,
        direction: opt_str(r, "direction")?,
        description: opt_str(r, "description")?,
        reference: opt_str(r, "reference")?,
        payee: opt_str(r, "payee")?,
        raw: super::rowutil::opt_json(opt_str(r, "raw")?).unwrap_or(json!({})),
        status: req_str(r, "status")?,
        parse_error: opt_str(r, "parse_error")?,
        bank_line_id: opt_uuid(opt_str(r, "bank_line_id")?, "bank_line_id")?,
    })
}

/// Every staged row of an import, in source order.
async fn staged_rows(
    tx: &DatabaseTransaction,
    import_id: Uuid,
) -> Result<Vec<StagedRow>, BankingError> {
    let rows = tx
        .query_all(rowutil::stmt(
            &format!(
                "SELECT {ROW_COLS} FROM bank_import_rows \
                 WHERE import_id = $1::uuid ORDER BY row_index"
            ),
            vec![import_id.to_string().into()],
        ))
        .await
        .map_err(BankingError::storage)?;
    rows.iter().map(staged_of).collect()
}

/// Line ids already committed under a fingerprint (excluding `not`).
async fn fingerprint_group(
    tx: &DatabaseTransaction,
    entity_id: Uuid,
    bank_account_id: Uuid,
    fingerprint: &str,
    not: Uuid,
) -> Result<Vec<Uuid>, BankingError> {
    let rows = tx
        .query_all(rowutil::stmt(
            "SELECT bank_line_id::text AS id FROM bank_statement_lines \
             WHERE entity_id = $1::uuid AND bank_account_id = $2::uuid \
               AND line_fingerprint = $3 AND bank_line_id <> $4::uuid",
            vec![
                entity_id.to_string().into(),
                bank_account_id.to_string().into(),
                fingerprint.into(),
                not.to_string().into(),
            ],
        ))
        .await
        .map_err(BankingError::storage)?;
    rows.iter()
        .map(|r| req_uuid(opt_str(r, "id")?, "id"))
        .collect()
}

/// Flag every line in the fingerprint group ambiguous (one-way flag —
/// the guard forbids un-flagging; K02 owns adjudication).
async fn flag_ambiguous_group(
    tx: &DatabaseTransaction,
    entity_id: Uuid,
    bank_account_id: Uuid,
    fingerprint: &str,
) -> Result<Vec<Uuid>, BankingError> {
    let rows = tx
        .query_all(rowutil::stmt(
            "UPDATE bank_statement_lines SET ambiguous = TRUE, \
             row_version = row_version + 1 \
             WHERE entity_id = $1::uuid AND bank_account_id = $2::uuid \
               AND line_fingerprint = $3 \
             RETURNING bank_line_id::text AS id",
            vec![
                entity_id.to_string().into(),
                bank_account_id.to_string().into(),
                fingerprint.into(),
            ],
        ))
        .await
        .map_err(BankingError::storage)?;
    rows.iter()
        .map(|r| req_uuid(opt_str(r, "id")?, "id"))
        .collect()
}

/// The `bank.line.ambiguous` WorkItem — deduped on
/// `bank-ambiguous:{account}:{fingerprint}`; a growing group bumps
/// `source_version`, reopening the item in place with the full
/// membership list.
async fn ambiguous_workitem(
    tx: &DatabaseTransaction,
    inv: &Invocation,
    import: &BankImportRow,
    fingerprint: &str,
    line_ids: &[Uuid],
) -> Result<(), BankingError> {
    let dedupe_key = format!("bank-ambiguous:{}:{}", import.bank_account_id, fingerprint);
    workitem::create(
        tx,
        &inv.context,
        &NewWorkItem {
            item_type: "bank.line.ambiguous".to_string(),
            book_id: None,
            source_kind: Some("bank_import".to_string()),
            source_id: Some(import.import_id.to_string()),
            source_version: Some(line_ids.len() as i64),
            title_key: "workitem.bank.line.ambiguous".to_string(),
            safe_parameters: json!({
                "import_id": import.import_id.to_string(),
                "bank_account_id": import.bank_account_id.to_string(),
                "line_fingerprint": fingerprint,
                // WorkItem JSON is bounded — cap the shown membership,
                // keep the true total alongside it.
                "line_ids": line_ids
                    .iter()
                    .take(WORKITEM_LINE_ID_CAP)
                    .map(|u| u.to_string())
                    .collect::<Vec<_>>(),
                "line_count": line_ids.len() as i64,
            }),
            reason_code: Some("ambiguous_equal_value_rows".to_string()),
            priority: 0,
            due_at: None,
            queue: "banking".to_string(),
            available_actions: json!(["acknowledge", "resolve", "escalate"]),
            blocked_reasons: json!([]),
            evidence_refs: json!([]),
            required: false,
            dedupe_key,
        },
    )
    .await
    .map_err(BankingError::from)?;
    Ok(())
}

/// The `bank.line.provider_ref_conflict` WorkItem — a `source_row_key`
/// already claimed under a DIFFERENT fingerprint means the provider
/// corrected a previously committed transaction (same reference, new
/// values). The corrected row stays staged + flagged for review rather
/// than silently folding into the earlier line. Deduped on
/// `bank-conflict:{account}:{source_row_key}`.
async fn conflict_workitem(
    tx: &DatabaseTransaction,
    inv: &Invocation,
    import: &BankImportRow,
    row: &StagedRow,
    existing_line_id: Uuid,
    existing_fingerprint: Option<&str>,
) -> Result<(), BankingError> {
    let dedupe_key = format!(
        "bank-conflict:{}:{}",
        import.bank_account_id, row.source_row_key
    );
    workitem::create(
        tx,
        &inv.context,
        &NewWorkItem {
            item_type: "bank.line.provider_ref_conflict".to_string(),
            book_id: None,
            source_kind: Some("bank_import".to_string()),
            source_id: Some(import.import_id.to_string()),
            source_version: Some(row.row_index),
            title_key: "workitem.bank.line.provider_ref_conflict".to_string(),
            safe_parameters: json!({
                "import_id": import.import_id.to_string(),
                "bank_account_id": import.bank_account_id.to_string(),
                "staged_row_id": row.staged_row_id.to_string(),
                "existing_line_id": existing_line_id.to_string(),
                "staged_fingerprint": row.line_fingerprint,
                "existing_fingerprint": existing_fingerprint,
            }),
            reason_code: Some("provider_ref_value_conflict".to_string()),
            priority: 0,
            due_at: None,
            queue: "banking".to_string(),
            available_actions: json!(["acknowledge", "resolve", "escalate"]),
            blocked_reasons: json!([]),
            evidence_refs: json!([]),
            required: false,
            dedupe_key,
        },
    )
    .await
    .map_err(BankingError::from)?;
    Ok(())
}

/// `bank.import.commit` — commit every staged PARSED row of the import
/// as a bank line. Returns `(committed, deduplicated, ambiguous_lines,
/// line_ids)` for the receipt result.
pub async fn commit(
    tx: &DatabaseTransaction,
    inv: &Invocation,
    import_id: Uuid,
) -> Result<(BankImportRow, CommitStats), BankingError> {
    let import = imports::get_import_for_update(tx, import_id)
        .await?
        .ok_or_else(|| BankingError::not_found("bank_import", import_id))?;
    if import.entity_id != inv.envelope.entity_id {
        return Err(BankingError::not_found("bank_import", import_id));
    }
    if import.status == "STAGED" {
        // Parse must run first — a commit without staged rows would
        // silently produce nothing.
        return Err(BankingError::forbidden("import_not_parsed"));
    }

    let rows = staged_rows(tx, import_id).await?;
    let mut stats = CommitStats::default();

    for row in &rows {
        match row.status.as_str() {
            "PARSED" => {}
            // A re-commit replays already-finalized rows as dedupe —
            // nothing is written twice.
            "COMMITTED" | "DUPLICATE" => {
                stats.deduplicated += 1;
                if let Some(id) = row.bank_line_id {
                    stats.line_ids.push(id);
                }
                continue;
            }
            _ => continue,
        }
        let line_id = digest::bank_line_id(&import.entity_id, &row.source_row_key);
        // The dedupe claim: same source identity never inserts twice.
        let inserted = tx
            .query_one(rowutil::stmt(
                "INSERT INTO bank_statement_lines \
                 (bank_line_id, import_id, staged_row_id, entity_id, \
                  bank_account_id, source_row_key, provider_ref, \
                  line_fingerprint, booking_date, value_date, amount, \
                  currency, direction, description, reference, payee, raw, \
                  commit_command_id) \
                 VALUES ($1::uuid, $2::uuid, $3::uuid, $4::uuid, $5::uuid, $6, $7, \
                         $8, $9::date, $10::date, $11::numeric, $12, $13, $14, \
                         $15, $16, $17::jsonb, $18::uuid) \
                 ON CONFLICT (entity_id, source_row_key) DO NOTHING \
                 RETURNING bank_line_id::text",
                vec![
                    line_id.to_string().into(),
                    import_id.to_string().into(),
                    row.staged_row_id.to_string().into(),
                    import.entity_id.to_string().into(),
                    import.bank_account_id.to_string().into(),
                    row.source_row_key.clone().into(),
                    row.provider_ref.clone().into(),
                    row.line_fingerprint.clone().into(),
                    row.booking_date.clone().into(),
                    row.value_date.clone().into(),
                    row.amount.clone().into(),
                    row.currency.clone().into(),
                    row.direction.clone().into(),
                    row.description.clone().into(),
                    row.reference.clone().into(),
                    row.payee.clone().into(),
                    row.raw.to_string().into(),
                    inv.command_id.to_string().into(),
                ],
            ))
            .await
            .map_err(BankingError::storage)?;

        match inserted {
            Some(_) => {
                stats.committed += 1;
                stats.line_ids.push(line_id);
                // Equal-value collision across provenance — preserve both
                // rows, flag the whole group, raise the review WorkItem.
                let fp = row
                    .line_fingerprint
                    .clone()
                    .ok_or_else(|| BankingError::dependency("fingerprint_missing"))?;
                let peers =
                    fingerprint_group(tx, import.entity_id, import.bank_account_id, &fp, line_id)
                        .await?;
                if !peers.is_empty() {
                    let group =
                        flag_ambiguous_group(tx, import.entity_id, import.bank_account_id, &fp)
                            .await?;
                    ambiguous_workitem(tx, inv, &import, &fp, &group).await?;
                    stats.ambiguous += group.len() as i64;
                }
                mark_row(tx, row.staged_row_id, "COMMITTED", Some(line_id)).await?;
            }
            None => {
                // Claimed by an earlier import/commit — this row is a
                // duplicate provenance-wise; keep it visible.
                let existing = line_for_key(tx, import.entity_id, &row.source_row_key).await?;
                let existing_id = existing.as_ref().map(|(id, _)| *id);
                mark_row(tx, row.staged_row_id, "DUPLICATE", existing_id).await?;
                stats.deduplicated += 1;
                if let Some((id, existing_fp)) = existing {
                    stats.line_ids.push(id);
                    // Same claim key under different values — a
                    // provider-side correction. Route it to review
                    // instead of silently dropping the changed row.
                    if existing_fp.as_deref() != row.line_fingerprint.as_deref() {
                        conflict_workitem(tx, inv, &import, row, id, existing_fp.as_deref())
                            .await?;
                    }
                }
            }
        }
    }

    imports::source_workitems(tx, inv, &import, &rows).await?;

    stats.malformed = rows.iter().filter(|r| r.status == "MALFORMED").count() as i64;
    stats.parsed = rows.iter().filter(|r| r.status != "MALFORMED").count() as i64;

    tx.execute(rowutil::stmt(
        "UPDATE bank_imports SET \
           status = 'COMMITTED', committed_command_id = $2::uuid, \
           committed_at = COALESCE(committed_at, NOW()), updated_at = NOW(), \
           row_version = row_version + 1 \
         WHERE import_id = $1::uuid",
        vec![
            import_id.to_string().into(),
            inv.command_id.to_string().into(),
        ],
    ))
    .await
    .map_err(BankingError::storage)?;

    let out = imports::get_import(tx, import_id)
        .await?
        .ok_or_else(|| BankingError::dependency("import_committed_vanished"))?;
    Ok((out, stats))
}

#[derive(Debug, Default)]
pub struct CommitStats {
    pub committed: i64,
    pub deduplicated: i64,
    pub ambiguous: i64,
    pub malformed: i64,
    pub parsed: i64,
    pub line_ids: Vec<Uuid>,
}

async fn mark_row(
    tx: &DatabaseTransaction,
    staged_row_id: Uuid,
    status: &str,
    line_id: Option<Uuid>,
) -> Result<(), BankingError> {
    tx.execute(rowutil::stmt(
        "UPDATE bank_import_rows SET status = $2, bank_line_id = $3::uuid, \
         row_version = row_version + 1 WHERE staged_row_id = $1::uuid",
        vec![
            staged_row_id.to_string().into(),
            status.into(),
            line_id.map(|u| u.to_string()).into(),
        ],
    ))
    .await
    .map_err(BankingError::storage)?;
    Ok(())
}

async fn line_for_key(
    tx: &DatabaseTransaction,
    entity_id: Uuid,
    source_row_key: &str,
) -> Result<Option<(Uuid, Option<String>)>, BankingError> {
    let row = tx
        .query_one(rowutil::stmt(
            "SELECT bank_line_id::text AS id, line_fingerprint \
             FROM bank_statement_lines \
             WHERE entity_id = $1::uuid AND source_row_key = $2",
            vec![entity_id.to_string().into(), source_row_key.into()],
        ))
        .await
        .map_err(BankingError::storage)?;
    row.map(|r| {
        Ok((
            req_uuid(opt_str(&r, "id")?, "id")?,
            opt_str(&r, "line_fingerprint")?,
        ))
    })
    .transpose()
}

/// How many member ids an ambiguity WorkItem carries — the JSON
/// payload is bounded, so large groups show a truncated list plus the
/// true count.
const WORKITEM_LINE_ID_CAP: usize = 128;
