//! Backfill phase (§18.1.4) — resumable bounded batches over the retained
//! `events` stream, projected through the SAME deterministic mapping P07's
//! bridge uses (book journal + lines per `BOOK_JOURNAL_ENTRY`, one
//! `book_heads` tick per journal), committed as leased P08 jobs driving
//! `uow::execute` commands.
//!
//! Crash-safety rests on three properties, all provable in the container
//! suite:
//!
//! * **Deterministic identities** — `journal_id`, line ids, and the map
//!   row derive from the source `event_id`, never from the batch, the
//!   command, or the clock. A re-run names the same rows.
//! * **Claim-then-project in one transaction** — the `migration_event_map`
//!   insert is the durable claim; book rows write only for the winning
//!   claim, in the same commit. A killed batch rolls everything back;
//!   the map row is the resume checkpoint.
//! * **Epoch-scoped job keys, seq-scoped command keys** — a `resume`
//!   mints fresh claimable jobs while the command key
//!   `migration:{op}:batch:{seq}` stays stable, so a re-claimed job
//!   replays the identical receipt rather than re-processing.
//!
//! `needs_review` rows surface as work items — Tasks — with the verbatim
//! source event id; NOTHING is invented from missing payload detail.

use sea_orm::ConnectionTrait;
use sea_orm::DatabaseTransaction;
use uuid::Uuid;

use super::digest;
use super::error::MigrationError;
use super::expand;
use super::operation;
use super::replay;
use super::rowutil::{self, opt_json, opt_str, req_i64, req_str, req_uuid, ts};
use super::types::{Disposition, MigrationOperation, SourceEventRow};
use crate::finance::commands::uow::Invocation;
use crate::finance::context::entity;
use crate::finance::context::values::AccountingDate;
use crate::finance::jobs::{self, NewJob};
use crate::finance::posting::rows;
use crate::finance::posting::rows::{BookJournal, BookJournalLine};
use crate::finance::workflow::types::NewWorkItem;
use crate::finance::workflow::workitem;

/// What one committed batch recorded.
pub struct BatchOutcome {
    pub batch_seq: i64,
    /// Rows scanned in this batch (already-classified rows still count).
    pub scanned: i64,
    pub mapped: i64,
    pub accounted: i64,
    pub unsupported: i64,
    pub needs_review: i64,
    /// True when no `events.id` remained past the cursor — the drain
    /// signal; the operation transitions to BACKFILLED.
    pub drained: bool,
    pub next_job_id: Option<Uuid>,
    /// New state label for the operation after this batch.
    pub state: &'static str,
}

/// One classified event — the disposition plus the material a MAPPED
/// projection needs (already resolved inside the same tx). `pub(crate)`
/// so preflight's dry-run reads the identical decisions the batch will
/// later commit — one transform, not two.
pub(crate) struct Classification {
    pub disposition: Disposition,
    pub journal_id: Option<Uuid>,
    /// Safe detail persisted on `migration_event_map.detail` —
    /// machine tokens only, never copied business text.
    pub detail: serde_json::Value,
    /// Present only when disposition == MAPPED.
    projection: Option<ResolvedJournal>,
}

struct ResolvedLine {
    account_id: Uuid,
    account_number: String,
    debit: String,
    credit: String,
    tax: Option<serde_json::Value>,
}

struct ResolvedJournal {
    accounting_date: AccountingDate,
    fiscal_period_id: Uuid,
    description: String,
    lines: Vec<ResolvedLine>,
}

/// Fetch the next committed-order page of retained events after `cursor`.
async fn fetch_batch(
    tx: &DatabaseTransaction,
    cursor: i64,
    limit: i64,
) -> Result<Vec<SourceEventRow>, MigrationError> {
    let rows = tx
        .query_all(rowutil::stmt(
            "SELECT id::text AS id, event_id::text AS event_id, aggregate_type, \
               aggregate_id::text AS aggregate_id, version::text AS version, \
               event_type, data::text AS data, metadata::text AS metadata, created_at \
             FROM events WHERE id > $1 ORDER BY id LIMIT $2",
            vec![cursor.into(), limit.into()],
        ))
        .await
        .map_err(MigrationError::storage)?;
    rows.iter()
        .map(|r| {
            Ok(SourceEventRow {
                id: req_i64(r, "id")?,
                event_id: req_uuid(opt_str(r, "event_id")?, "event_id")?,
                aggregate_type: req_str(r, "aggregate_type")?,
                aggregate_id: req_uuid(opt_str(r, "aggregate_id")?, "aggregate_id")?,
                version: r
                    .try_get::<String>("", "version")
                    .ok()
                    .and_then(|s| s.parse().ok())
                    .unwrap_or(0),
                event_type: req_str(r, "event_type")?,
                data: opt_json(opt_str(r, "data")?).unwrap_or(serde_json::Value::Null),
                metadata: opt_json(opt_str(r, "metadata")?).unwrap_or(serde_json::Value::Null),
                created_at: ts(r, "created_at"),
            })
        })
        .collect()
}

/// Insert the durable classification claim. `true` = this batch won the
/// claim (and owes the projection); `false` = a prior committed batch
/// already classified this event — the resume checkpoint.
async fn claim_classification(
    tx: &DatabaseTransaction,
    operation_id: Uuid,
    event_id: Uuid,
    disposition: Disposition,
    journal_id: Option<Uuid>,
    detail: &serde_json::Value,
) -> Result<bool, MigrationError> {
    let row = tx
        .query_one(rowutil::stmt(
            "INSERT INTO migration_event_map \
               (source_event_id, operation_id, disposition, journal_id, detail) \
             VALUES ($1::uuid, $2::uuid, $3, $4::uuid, $5::jsonb) \
             ON CONFLICT (source_event_id) DO NOTHING RETURNING source_event_id::text AS id",
            vec![
                event_id.to_string().into(),
                operation_id.to_string().into(),
                disposition.as_str().into(),
                journal_id.map(|j| j.to_string()).into(),
                sea_orm::Value::Json(Some(Box::new(detail.clone()))),
            ],
        ))
        .await
        .map_err(MigrationError::storage)?;
    Ok(row.is_some())
}

/// Resolve one retained event into a disposition. Pure reads — all
/// writes happen under `claim_classification` so the claim and the
/// projection stay atomic. `book_id: None` is the preflight dry-run
/// form (pre-expand): period binding is deferred, every other check
/// (value_date, lines, account resolution, amount shape) still runs
/// verbatim.
pub(crate) async fn classify(
    tx: &DatabaseTransaction,
    book_id: Option<Uuid>,
    event: &SourceEventRow,
) -> Result<Classification, MigrationError> {
    let journal_id = digest::journal_identity(&event.event_id);
    match event.event_type.as_str() {
        "ACCOUNT_UPSERT" => {
            // The account upsert's effect already lives in
            // chart_of_accounts — nothing to re-post; classify with the
            // resolved account as proof.
            let account = event.data.get("account_number").and_then(|v| v.as_str());
            match account {
                Some(number) => {
                    let id = account_id_by_number(tx, number).await?;
                    Ok(Classification {
                        disposition: Disposition::Accounted,
                        journal_id: None,
                        detail: serde_json::json!({
                            "reason": "account_upsert",
                            "account_number": number,
                            "account_id": id.map(|u| u.to_string()),
                        }),
                        projection: None,
                    })
                }
                None => Ok(needs_review("account_upsert_missing_number")),
            }
        }
        "BOOK_JOURNAL_ENTRY" => classify_journal(tx, book_id, event, journal_id).await,
        // Unknown legacy event type — preserved verbatim, classified
        // explicitly. Never silently dropped (§18.2).
        other => Ok(Classification {
            disposition: Disposition::Unsupported,
            journal_id: None,
            detail: serde_json::json!({"reason": "unsupported_type", "event_type": other}),
            projection: None,
        }),
    }
}

fn needs_review(reason: &str) -> Classification {
    Classification {
        disposition: Disposition::NeedsReview,
        journal_id: None,
        detail: serde_json::json!({"reason": reason}),
        projection: None,
    }
}

fn account_missing(number: &str) -> Classification {
    Classification {
        disposition: Disposition::NeedsReview,
        journal_id: None,
        detail: serde_json::json!({"reason": "account_unresolved", "account_number": number}),
        projection: None,
    }
}

/// A retained `BOOK_JOURNAL_ENTRY` → the P07 bridge's book projection.
/// Every check that fails maps to NEEDS_REVIEW — the operator never
/// fabricates detail a header-only row does not carry.
async fn classify_journal(
    tx: &DatabaseTransaction,
    book_id: Option<Uuid>,
    event: &SourceEventRow,
    journal_id: Uuid,
) -> Result<Classification, MigrationError> {
    let value_date = event.data.get("value_date").and_then(|v| v.as_str());
    let Some(value_date) = value_date else {
        return Ok(needs_review("value_date_missing"));
    };
    let accounting_date = match AccountingDate::parse(value_date) {
        Ok(d) => d,
        Err(_) => return Ok(needs_review("value_date_invalid")),
    };
    let period_id = match book_id {
        Some(book_id) => match expand::covering_period(tx, book_id, &accounting_date).await? {
            Some(p) => p,
            None => return Ok(needs_review("no_covering_period")),
        },
        // Dry-run before book expansion: the period bind is deferred to
        // the real batch; the journal keeps its deterministic identity.
        None => Uuid::nil(),
    };
    let Some(lines) = event.data.get("lines").and_then(|v| v.as_array()) else {
        // Header-only journal rows — §18.2: never fabricate the detail.
        return Ok(needs_review("no_lines"));
    };
    if lines.is_empty() {
        return Ok(needs_review("empty_lines"));
    }
    let mut resolved: Vec<ResolvedLine> = Vec::with_capacity(lines.len());
    for line in lines {
        let number = line
            .get("account_number")
            .and_then(|v| v.as_str())
            .unwrap_or("");
        if number.is_empty() {
            return Ok(needs_review("line_account_number_missing"));
        }
        let Some(account_id) = account_id_by_number(tx, number).await? else {
            return Ok(account_missing(number));
        };
        let debit = amount_field(line, "debit_amount");
        let credit = amount_field(line, "credit_amount");
        let (Some(debit), Some(credit)) = (debit, credit) else {
            return Ok(needs_review("line_amount_missing"));
        };
        let Some(debit_norm) = normalize_amount(&debit) else {
            return Ok(needs_review("line_amount_invalid"));
        };
        let Some(credit_norm) = normalize_amount(&credit) else {
            return Ok(needs_review("line_amount_invalid"));
        };
        let d_neg = debit_norm.starts_with('-');
        let c_neg = credit_norm.starts_with('-');
        if d_neg || c_neg {
            return Ok(needs_review("line_amount_negative"));
        }
        let d_pos = !is_zero(&debit_norm);
        let c_pos = !is_zero(&credit_norm);
        if d_pos && c_pos {
            return Ok(needs_review("line_amount_both_sides"));
        }
        if !d_pos && !c_pos {
            return Ok(needs_review("line_amount_zero"));
        }
        let tax = line.get("tax").cloned().filter(|t| !t.is_null());
        resolved.push(ResolvedLine {
            account_id,
            account_number: number.to_string(),
            debit: debit_norm,
            credit: credit_norm,
            tax,
        });
    }
    let description = event
        .data
        .get("description")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();
    Ok(Classification {
        disposition: Disposition::Mapped,
        journal_id: Some(journal_id),
        detail: serde_json::json!({"lines": resolved.len()}),
        projection: Some(ResolvedJournal {
            accounting_date,
            fiscal_period_id: period_id,
            description,
            lines: resolved,
        }),
    })
}

/// The legacy payload may carry amounts as strings (`"100.0000"`) or
/// JSON numbers — normalize both to the string the column binds.
fn amount_field(line: &serde_json::Value, key: &str) -> Option<String> {
    match line.get(key) {
        Some(serde_json::Value::String(s)) => Some(s.clone()),
        Some(serde_json::Value::Number(n)) => Some(n.to_string()),
        _ => None,
    }
}

/// Validate a decimal literal without floats: optional sign, digits,
/// one optional decimal point. Returns the verbatim string on success —
/// the value stored is the value history wrote.
fn normalize_amount(raw: &str) -> Option<String> {
    let body = raw.trim();
    if body.is_empty() || body.len() > 40 {
        return None;
    }
    let unsigned = body
        .strip_prefix('-')
        .or_else(|| body.strip_prefix('+'))
        .unwrap_or(body);
    if unsigned.is_empty() {
        return None;
    }
    let mut dot_seen = false;
    for ch in unsigned.chars() {
        if ch == '.' {
            if dot_seen {
                return None;
            }
            dot_seen = true;
        } else if !ch.is_ascii_digit() {
            return None;
        }
    }
    if unsigned.starts_with('.') || unsigned.ends_with('.') {
        return None;
    }
    Some(if body.starts_with('-') {
        format!("-{unsigned}")
    } else {
        unsigned.to_string()
    })
}

/// Whole + fraction both zero — "0", "0.0", "-0", "0.0000".
fn is_zero(amount: &str) -> bool {
    amount
        .trim_start_matches('-')
        .trim_start_matches('+')
        .chars()
        .all(|c| c == '0' || c == '.')
}

/// `chart_of_accounts` id by account_number — the bridge's resolution
/// rule (legacy schema: account_number UNIQUE).
async fn account_id_by_number(
    tx: &DatabaseTransaction,
    account_number: &str,
) -> Result<Option<Uuid>, MigrationError> {
    let row = tx
        .query_one(rowutil::stmt(
            "SELECT id::text AS id FROM chart_of_accounts WHERE account_number = $1",
            vec![account_number.into()],
        ))
        .await
        .map_err(MigrationError::storage)?;
    match row {
        Some(r) => Ok(Some(req_uuid(opt_str(&r, "id")?, "account_id")?)),
        None => Ok(None),
    }
}

/// Write the book projection for a MAPPED classification — identical
/// derivation to `posting::bridge`: `book_heads` advance, one
/// `book_journals` header, `book_journal_lines` rows in ordinal order.
/// `command_id` on the header is the batch command's own identity —
/// the receipt lineage is real, not staged.
async fn project_journal(
    tx: &DatabaseTransaction,
    op: &MigrationOperation,
    event: &SourceEventRow,
    classification: &Classification,
    command_id: Uuid,
    functional_currency: &str,
) -> Result<(), MigrationError> {
    let Some(resolved) = &classification.projection else {
        return Ok(());
    };
    let journal_id = classification
        .journal_id
        .ok_or_else(|| MigrationError::dependency("journal_id_unset"))?;
    let book_id = op
        .book_id
        .ok_or_else(|| MigrationError::dependency("operation_book_unset"))?;
    let head_seq = rows::advance_book_head(tx, book_id, journal_id)
        .await
        .map_err(MigrationError::from)?;
    rows::insert_journal(
        tx,
        &BookJournal {
            id: journal_id,
            book_id,
            entity_id: op.entity_id,
            fiscal_period_id: resolved.fiscal_period_id,
            head_seq,
            accounting_date: resolved.accounting_date,
            description: resolved.description.clone(),
            source_event_id: event.event_id,
            command_id,
            reversal_of: None,
        },
    )
    .await
    .map_err(MigrationError::from)?;
    for (index, line) in resolved.lines.iter().enumerate() {
        let ordinal =
            i32::try_from(index).map_err(|_| MigrationError::dependency("ordinal_overflow"))?;
        rows::insert_journal_line(
            tx,
            &BookJournalLine {
                id: digest::line_identity(&event.event_id, ordinal),
                journal_id,
                book_id,
                ordinal,
                account_id: line.account_id,
                account_number: line.account_number.clone(),
                accounting_date: resolved.accounting_date,
                debit_amount: line.debit.clone(),
                credit_amount: line.credit.clone(),
                currency: functional_currency.to_string(),
                functional_debit: line.debit.clone(),
                functional_credit: line.credit.clone(),
                functional_currency: functional_currency.to_string(),
                dimension_set_id: None,
                tax_snapshot: line.tax.clone(),
                source_event_id: event.event_id,
            },
        )
        .await
        .map_err(MigrationError::from)?;
    }
    Ok(())
}

/// The `migration.backfill.batch` handler — one bounded page, committed
/// atomically with its map claims, counter updates, and next-job enqueue.
pub async fn run_batch(
    tx: &DatabaseTransaction,
    inv: &Invocation,
) -> Result<BatchOutcome, MigrationError> {
    let ctx = &inv.context;
    let operation_id = inv
        .envelope
        .payload
        .get("operation_id")
        .and_then(|v| v.as_str())
        .and_then(|s| Uuid::parse_str(s).ok())
        .ok_or_else(|| MigrationError::forbidden("operation_id_missing"))?;
    let batch_seq = inv
        .envelope
        .payload
        .get("batch_seq")
        .and_then(|v| v.as_i64())
        .ok_or_else(|| MigrationError::forbidden("batch_seq_missing"))?;
    let mut op = operation::get_for_update(tx, operation_id)
        .await?
        .ok_or_else(|| MigrationError::not_found("migration_operation", operation_id))?;
    replay::require_replay(ctx, &op)?;
    if batch_seq != op.batches_completed + 1 {
        return Err(MigrationError::forbidden(format!(
            "batch_seq_stale:{batch_seq}:want:{}",
            op.batches_completed + 1
        )));
    }
    match op.state {
        super::types::OperationState::Expanded | super::types::OperationState::Backfilling => {}
        super::types::OperationState::RolledBack => {
            return Err(MigrationError::feature_unavailable("migration_rolled_back"));
        }
        other => {
            return Err(MigrationError::forbidden(format!(
                "operation_state:{}",
                other.as_str()
            )));
        }
    }
    // The replay lane is the one lawful writer under a QUIESCED fence —
    // the bypass is transaction-local (set_config is_local=true) so it
    // dies with this UoW and can never leak into a live session.
    super::fence::set_replay_bypass(tx).await?;
    let book_id = op
        .book_id
        .ok_or_else(|| MigrationError::dependency("operation_book_unset"))?;
    let profile = entity::get_entity_profile(tx, op.entity_id)
        .await
        .map_err(MigrationError::from)?
        .ok_or_else(|| MigrationError::not_found("legal_entity_profile", op.entity_id))?;
    let functional_currency = profile.functional_currency.as_str().to_string();

    let events = fetch_batch(tx, op.source_cursor, i64::from(op.batch_size)).await?;
    let mut scanned = 0i64;
    let mut mapped = 0i64;
    let mut accounted = 0i64;
    let mut unsupported = 0i64;
    let mut review = 0i64;
    for event in &events {
        scanned += 1;
        let classification = classify(tx, Some(book_id), event).await?;
        let won = claim_classification(
            tx,
            op.operation_id,
            event.event_id,
            classification.disposition,
            classification.journal_id,
            &classification.detail,
        )
        .await?;
        if !won {
            continue;
        }
        match classification.disposition {
            Disposition::Mapped => {
                project_journal(
                    tx,
                    &op,
                    event,
                    &classification,
                    inv.command_id,
                    &functional_currency,
                )
                .await?;
                mapped += 1;
            }
            Disposition::Accounted => accounted += 1,
            Disposition::Unsupported => unsupported += 1,
            Disposition::NeedsReview => {
                review += 1;
                surface_review(tx, ctx, &op, event, &classification.detail).await?;
            }
        }
    }
    let new_cursor = events
        .iter()
        .map(|e| e.id)
        .max()
        .unwrap_or(op.source_cursor);
    let remaining = events_remaining(tx, new_cursor).await?;
    let drained = remaining == 0;
    if op.state == super::types::OperationState::Expanded {
        op = operation::transition(
            tx,
            op.operation_id,
            &[super::types::OperationState::Expanded],
            super::types::OperationState::Backfilling,
            "",
            vec![],
        )
        .await?;
    }
    tx.execute(rowutil::stmt(
        "UPDATE migration_operations SET \
           source_cursor = $2, batches_completed = $3, \
           processed_count = processed_count + $4, mapped_count = mapped_count + $5, \
           accounted_count = accounted_count + $6, unsupported_count = unsupported_count + $7, \
           needs_review_count = needs_review_count + $8, \
           version = version + 1, updated_at = NOW() \
         WHERE operation_id = $1::uuid",
        vec![
            op.operation_id.to_string().into(),
            new_cursor.into(),
            batch_seq.into(),
            scanned.into(),
            mapped.into(),
            accounted.into(),
            unsupported.into(),
            review.into(),
        ],
    ))
    .await
    .map_err(MigrationError::storage)?;

    let mut next_job_id = None;
    if drained {
        operation::transition(
            tx,
            op.operation_id,
            &[super::types::OperationState::Backfilling],
            super::types::OperationState::Backfilled,
            "",
            vec![],
        )
        .await?;
        operation::record_step(tx, op.operation_id, "drained").await?;
    } else {
        // Chain the next batch job INSIDE the same commit — an atomic
        // chain edge: if this batch commits, its successor is claimable;
        // if it dies, no job exists to orphan.
        let next_seq = batch_seq + 1;
        let outcome = jobs::queue::enqueue(
            tx,
            &ctx.tenant_id(),
            &NewJob {
                handler: digest::BACKFILL_JOB_HANDLER.to_string(),
                handler_version: 1,
                dedupe_key: digest::batch_job_dedupe_key(
                    &op.operation_id,
                    op.driver_epoch,
                    next_seq,
                ),
                input: serde_json::json!({
                    "operation_id": op.operation_id.to_string(),
                    "batch_seq": next_seq,
                }),
                entity_id: op.entity_id,
                book_id: op.book_id,
                command_id: Some(inv.command_id),
                effect_id: None,
                due_at: None,
                max_attempts: 3,
                correlation_id: ctx.correlation_id().map(|s| s.to_string()),
                causation_id: Some(inv.command_id.to_string()),
            },
        )
        .await
        .map_err(MigrationError::from)?;
        next_job_id = Some(outcome.job_id);
    }
    Ok(BatchOutcome {
        batch_seq,
        scanned,
        mapped,
        accounted,
        unsupported,
        needs_review: review,
        drained,
        next_job_id,
        state: if drained { "BACKFILLED" } else { "BACKFILLING" },
    })
}

/// Count events still past the cursor — the drain check.
async fn events_remaining(tx: &DatabaseTransaction, cursor: i64) -> Result<i64, MigrationError> {
    let row = tx
        .query_one(rowutil::stmt(
            "SELECT COUNT(*)::text AS n FROM events WHERE id > $1",
            vec![cursor.into()],
        ))
        .await
        .map_err(MigrationError::storage)?
        .ok_or_else(|| MigrationError::dependency("events_remaining"))?;
    req_i64(&row, "n")
}

/// A needs_review event becomes a durable work item (the Tasks surface)
/// — dedupe-keyed on the source event id, so replays never duplicate.
async fn surface_review(
    tx: &DatabaseTransaction,
    ctx: &crate::finance::authorization::types::ResolvedExecutionContext,
    op: &MigrationOperation,
    event: &SourceEventRow,
    detail: &serde_json::Value,
) -> Result<(), MigrationError> {
    workitem::create(
        tx,
        ctx,
        &NewWorkItem {
            item_type: "MIGRATION_REVIEW".to_string(),
            book_id: op.book_id,
            source_kind: Some("migration_event_map".to_string()),
            source_id: Some(event.event_id.to_string()),
            source_version: Some(1),
            title_key: "workitem.migration.needs_review".to_string(),
            safe_parameters: serde_json::json!({
                "event_id": event.event_id.to_string(),
                "operation_id": op.operation_id.to_string(),
                "reason": detail.get("reason").cloned().unwrap_or(serde_json::Value::Null),
            }),
            reason_code: Some("NEEDS_REVIEW".to_string()),
            priority: 50,
            due_at: None,
            queue: "migration".to_string(),
            available_actions: serde_json::json!([]),
            blocked_reasons: serde_json::json!([]),
            evidence_refs: serde_json::json!([]),
            required: true,
            dedupe_key: digest::review_work_item_key(&event.event_id),
        },
    )
    .await
    .map_err(MigrationError::from)?;
    Ok(())
}
