//! Post-activation verification (handoff §7.8).
//!
//! Non-destructive by construction: every write probe runs inside a
//! SAVEPOINT that is rolled back — the probe really executes the write
//! path (the DB evaluates the fence + column constraints for real) and
//! then unwinds it, so the evidence is "the engine actually refused /
//! accepted" rather than "a flag says so".
//!
//! Battery:
//! * `lane_canonical` — profile ACTIVE + primary book resolves.
//! * `fence_retired` — the fence row is RETIRED.
//! * `legacy_projection_denied` — a real `projected_ledger_entries`
//!   insert inside a savepoint must raise `migration_write_retired`.
//! * `legacy_event_denied` — an `events` insert without the canonical
//!   runtime stamp must raise the same.
//! * `canonical_write_rehearsal` — a canonical-stamped events insert +
//!   a book head advance + journal + line inside a savepoint must
//!   SUCCEED (proof the canonical lane is open), then roll back.
//! * `report_agreement` — totals/book-head re-computed fresh.
//! * `receipt_recovery` — the activation command's receipt resolves.
//! * `worker_progress` — no stale leases on the jobs queue.
//! * `inbox_quarantine_drained` — RECEIVED inbox rows from the window
//!   still hold (or process normally now) — informational.

use sea_orm::{ConnectionTrait, DatabaseTransaction};
use uuid::Uuid;

use super::digest;
use super::error::MigrationError;
use super::rowutil::{opt_str, req_i64, req_str, req_uuid, stmt};
use super::types::{MigrationOperation, PostcheckReportRow};
use crate::finance::commands::uow::Invocation;

struct Check {
    name: &'static str,
    passed: bool,
    detail: serde_json::Value,
}

pub struct PostcheckOutcome {
    pub report: PostcheckReportRow,
    pub passed: bool,
}

/// Run the post-activation battery inside the command tx.
pub async fn run(
    tx: &DatabaseTransaction,
    inv: &Invocation,
    op: &MigrationOperation,
) -> Result<PostcheckOutcome, MigrationError> {
    let mut checks: Vec<Check> = Vec::new();

    // 1. Canonical lane is live.
    let profile = crate::finance::context::entity::get_entity_profile(tx, op.entity_id)
        .await
        .map_err(MigrationError::from)?;
    let lane_ok = matches!(&profile, Some(p) if p.migration_state == "ACTIVE")
        && matches!(&profile, Some(p) if p.primary_book_id.is_some());
    checks.push(Check {
        name: "lane_canonical",
        passed: lane_ok,
        detail: serde_json::json!({
            "migration_state": profile.as_ref().map(|p| p.migration_state.clone()),
            "primary_book_id": profile
                .as_ref()
                .and_then(|p| p.primary_book_id.map(|b| b.to_string())),
        }),
    });

    // 2. Fence is retired (not lifted — retired means canonical won).
    let fence = super::fence::current(tx, op.entity_id).await?;
    checks.push(Check {
        name: "fence_retired",
        passed: fence.as_ref().map(|f| f.mode.as_str()) == Some("RETIRED"),
        detail: serde_json::json!({
            "mode": fence.as_ref().map(|f| f.mode.clone()),
            "fence_epoch": fence.as_ref().map(|f| f.fence_epoch),
        }),
    });

    // 3. Retired-route negative test — a legacy projection write MUST
    //    raise at the DB boundary. SAVEPOINT-scoped: nothing persists.
    let legacy_denied = savepoint_probe(
        tx,
        "hc08_legacy_projection_denied",
        "INSERT INTO projected_ledger_entries \
           (id, source_event_id, journal_entry_id, account_id, \
            debit_amount, credit_amount, description, posted_at) \
         SELECT '00000000-0000-0000-0000-0000000000ff'::uuid, \
                e.event_id, e.event_id, c.id, \
                '1.0000', '0.0000', 'hc08 probe', NOW() \
         FROM events e CROSS JOIN chart_of_accounts c LIMIT 1",
        "migration_write_retired",
    )
    .await?;
    checks.push(Check {
        name: "legacy_projection_denied",
        passed: legacy_denied.0,
        detail: legacy_denied.1,
    });

    // 4. Retired legacy event write — an events row WITHOUT the
    //    canonical runtime stamp must be refused by the trigger.
    let legacy_event_denied = savepoint_probe(
        tx,
        "hc08_legacy_event_denied",
        "INSERT INTO events \
           (event_id, aggregate_type, aggregate_id, version, event_type, \
            data, metadata) \
         VALUES ('00000000-0000-0000-0000-0000000000ee'::uuid, 'hc08_probe', \
                 '00000000-0000-0000-0000-0000000000ef'::uuid, 1, \
                 'HC08_PROBE', '{}'::jsonb, \
                 '{\"runtime\":\"legacy\"}'::jsonb)",
        "migration_write_retired",
    )
    .await?;
    checks.push(Check {
        name: "legacy_event_denied",
        passed: legacy_event_denied.0,
        detail: legacy_event_denied.1,
    });

    // 5. Canonical write rehearsal — a canonical-stamped events row and a
    //    book head advance MUST succeed (inside the savepoint; rolled
    //    back after). Proves the canonical path is actually open.
    let canonical_ok = rehearsal_probe(tx, op).await?;
    checks.push(Check {
        name: "canonical_write_rehearsal",
        passed: canonical_ok.0,
        detail: canonical_ok.1,
    });

    // 6. Report agreement — the parity's financial core still holds
    //    post-activation: exact per-account totals + head consistency.
    let (mismatched, compared) = super::verify::account_totals_exact(tx, op.operation_id).await?;
    let head = super::verify::book_head(tx, op).await?;
    let journals = super::verify::count_book_journals(tx, op).await?;
    checks.push(Check {
        name: "report_agreement",
        passed: mismatched.is_empty() && head == journals,
        detail: serde_json::json!({
            "mismatched_accounts": mismatched,
            "accounts_compared": compared,
            "book_head": head,
            "book_journals": journals,
        }),
    });

    // 7. Receipt recovery — the activation command's receipt resolves
    //    (old receipts survive route retirement).
    let receipt_ok = match op.activated_command_id {
        Some(cmd) => {
            let row = tx
                .query_one(stmt(
                    "SELECT COUNT(*)::text AS n FROM command_receipts \
                     WHERE command_id = $1::uuid",
                    vec![cmd.to_string().into()],
                ))
                .await
                .map_err(MigrationError::storage)?
                .ok_or_else(|| MigrationError::dependency("receipt_probe"))?;
            req_i64(&row, "n")? == 1
        }
        None => false,
    };
    checks.push(Check {
        name: "receipt_recovery",
        passed: receipt_ok,
        detail: serde_json::json!({"activated_command_id": op.activated_command_id.map(|c| c.to_string())}),
    });

    // 8. Worker progress — no stale LEASED rows; live QUEUED work is
    //    expected post-reopen and is reported, not failed.
    let row = tx
        .query_one(stmt(
            "SELECT COUNT(*) FILTER (WHERE state = 'LEASED' AND lease_expiry <= NOW())::text AS stale, \
               COUNT(*) FILTER (WHERE state = 'QUEUED')::text AS queued \
             FROM jobs",
            vec![],
        ))
        .await
        .map_err(MigrationError::storage)?
        .ok_or_else(|| MigrationError::dependency("worker_progress"))?;
    checks.push(Check {
        name: "worker_progress",
        passed: req_i64(&row, "stale")? == 0,
        detail: serde_json::json!({
            "stale_leases": req_i64(&row, "stale")?,
            "queued_jobs": req_i64(&row, "queued")?,
        }),
    });

    // 9. Quarantined inbox — RECEIVED/PROCESSING rows still durable.
    let inbox_pending = if super::ddl::table_exists(tx, "inbox_messages").await? {
        let row = tx
            .query_one(stmt(
                "SELECT COUNT(*)::text AS n FROM inbox_messages \
                 WHERE state IN ('RECEIVED','PROCESSING')",
                vec![],
            ))
            .await
            .map_err(MigrationError::storage)?
            .ok_or_else(|| MigrationError::dependency("inbox_probe"))?;
        req_i64(&row, "n")?
    } else {
        0
    };
    checks.push(Check {
        name: "inbox_quarantine_durable",
        passed: true, // informational — pending quarantine rows are expected
        detail: serde_json::json!({"pending_inbox": inbox_pending}),
    });

    let passed = checks.iter().all(|c| c.passed);
    let checks_json = serde_json::Value::Array(
        checks
            .iter()
            .map(|c| {
                serde_json::json!({
                    "check": c.name,
                    "state": if c.passed { "PASS" } else { "FAIL" },
                    "detail": c.detail,
                })
            })
            .collect(),
    );

    let seq = next_report_seq(tx, op.operation_id).await?;
    let report_id = digest::postcheck_report_identity(&op.operation_id, seq);
    let evidence_id = super::verify::record_report_evidence(
        tx,
        &inv.context,
        inv.command_id,
        op,
        "MIGRATION_POSTCHECK",
        &format!("postcheck/{}/{}", op.operation_id, seq),
        &checks_json,
        serde_json::json!({
            "operation_id": op.operation_id.to_string(),
            "seq": seq,
            "state": if passed { "PASS" } else { "FAIL" },
        }),
    )
    .await?;

    let report = PostcheckReportRow {
        report_id,
        operation_id: op.operation_id,
        seq,
        state: if passed { "PASS" } else { "FAIL" }.to_string(),
        checks: checks_json,
        evidence_id: Some(evidence_id),
        command_id: inv.command_id,
    };
    tx.execute(stmt(
        "INSERT INTO migration_postcheck_reports \
           (report_id, operation_id, seq, state, checks, evidence_id, command_id) \
         VALUES ($1::uuid,$2::uuid,$3,$4,$5::jsonb,$6::uuid,$7::uuid)",
        vec![
            report.report_id.to_string().into(),
            report.operation_id.to_string().into(),
            report.seq.into(),
            report.state.clone().into(),
            sea_orm::Value::Json(Some(Box::new(report.checks.clone()))),
            report.evidence_id.map(|e| e.to_string()).into(),
            report.command_id.to_string().into(),
        ],
    ))
    .await
    .map_err(MigrationError::storage)?;

    Ok(PostcheckOutcome { report, passed })
}

/// Run `probe` inside a savepoint and require it to FAIL with a message
/// containing `want_fragment` — the negative-test shape (write refused
/// by the fence). Returns (passed, detail).
async fn savepoint_probe(
    tx: &DatabaseTransaction,
    name: &str,
    probe: &str,
    want_fragment: &str,
) -> Result<(bool, serde_json::Value), MigrationError> {
    tx.execute_unprepared(&format!("SAVEPOINT {name}"))
        .await
        .map_err(MigrationError::storage)?;
    let result = tx.execute_unprepared(probe).await;
    // Always release the savepoint back to a clean tx state.
    tx.execute_unprepared(&format!("ROLLBACK TO SAVEPOINT {name}"))
        .await
        .map_err(MigrationError::storage)?;
    tx.execute_unprepared(&format!("RELEASE SAVEPOINT {name}"))
        .await
        .map_err(MigrationError::storage)?;
    match result {
        Err(e) => {
            let msg = e.to_string();
            let hit = msg.contains(want_fragment);
            Ok((
                hit,
                serde_json::json!({
                    "write_attempted": true,
                    "refused": true,
                    "expected_fragment": want_fragment,
                    "error_tail": msg.chars().rev().take(160).collect::<String>().chars().rev().collect::<String>(),
                }),
            ))
        }
        Ok(res) => Ok((
            false,
            serde_json::json!({
                "write_attempted": true,
                "refused": false,
                "rows_affected": res.rows_affected(),
                "expected_fragment": want_fragment,
            }),
        )),
    }
}

/// The positive rehearsal — a canonical-stamped write that advances the
/// book head plus one journal and one line inside a single savepoint;
/// success means the canonical lane is genuinely open. Rolled back
/// after.
async fn rehearsal_probe(
    tx: &DatabaseTransaction,
    op: &MigrationOperation,
) -> Result<(bool, serde_json::Value), MigrationError> {
    let Some(book_id) = op.book_id else {
        return Ok((
            false,
            serde_json::json!({"rehearsal": "skipped", "reason": "no_book"}),
        ));
    };
    tx.execute_unprepared("SAVEPOINT hc08_rehearsal")
        .await
        .map_err(MigrationError::storage)?;
    let inner = async {
        // A canonical-stamped event must pass the retired fence.
        let event_id = Uuid::new_v4();
        tx.execute_unprepared(&format!(
            "INSERT INTO events \
               (event_id, aggregate_type, aggregate_id, version, event_type, \
                data, metadata) \
             VALUES ('{event_id}'::uuid, 'hc08_rehearsal', \
                     '{eid}'::uuid, 1, 'HC08_REHEARSAL', '{{}}'::jsonb, \
                     '{{\"runtime\":\"canonical\"}}'::jsonb)",
            eid = op.entity_id
        ))
        .await?;
        // Advance the book head + write a journal + one line — the same
        // surfaces the posting kernel owns.
        let journal_id = Uuid::new_v4();
        tx.execute_unprepared(&format!(
            "INSERT INTO book_heads (book_id, head, last_journal_id) \
             VALUES ('{book_id}'::uuid, \
                     (SELECT COALESCE(head,0)+1 FROM book_heads WHERE book_id = '{book_id}'::uuid), \
                     '{journal_id}'::uuid) \
             ON CONFLICT (book_id) DO UPDATE SET \
               head = book_heads.head + 1, last_journal_id = EXCLUDED.last_journal_id",
        ))
        .await?;
        // Any open period for the book; the journal is rolled back anyway.
        let period = tx
            .query_one(stmt(
                "SELECT id::text AS id FROM fiscal_periods WHERE book_id = $1::uuid \
                 ORDER BY start_date LIMIT 1",
                vec![book_id.to_string().into()],
            ))
            .await?
            .ok_or_else(|| MigrationError::dependency("rehearsal_period"))?;
        let period_id = req_uuid(opt_str(&period, "id")?, "period_id")?;
        let account = tx
            .query_one(stmt(
                "SELECT id::text AS id, account_number FROM chart_of_accounts LIMIT 1",
                vec![],
            ))
            .await?
            .ok_or_else(|| MigrationError::dependency("rehearsal_account"))?;
        let account_id = req_uuid(opt_str(&account, "id")?, "account_id")?;
        let account_number = req_str(&account, "account_number")?;
        tx.execute_unprepared(&format!(
            "INSERT INTO book_journals \
               (id, book_id, entity_id, fiscal_period_id, head_seq, \
                accounting_date, description, source_event_id, command_id) \
             SELECT '{journal_id}'::uuid, '{book_id}'::uuid, '{eid}'::uuid, \
                    '{period_id}'::uuid, head, CURRENT_DATE, 'hc08 rehearsal', \
                    '{event_id}'::uuid, '{cid}'::uuid \
             FROM book_heads WHERE book_id = '{book_id}'::uuid",
            eid = op.entity_id,
            cid = Uuid::nil(),
        ))
        .await?;
        tx.execute_unprepared(&format!(
            "INSERT INTO book_journal_lines \
               (id, journal_id, book_id, ordinal, account_id, account_number, \
                accounting_date, debit_amount, credit_amount, currency, \
                functional_debit, functional_credit, functional_currency, \
                source_event_id) \
             VALUES ('{lid}'::uuid, '{journal_id}'::uuid, '{book_id}'::uuid, 0, \
                     '{account_id}'::uuid, '{account_number}', CURRENT_DATE, \
                     '0.0000', '1.0000', 'XXX', '0.0000', '1.0000', 'XXX', \
                     '{event_id}'::uuid)",
            lid = Uuid::new_v4(),
        ))
        .await?;
        // Read-back: the rehearsal journal is visible inside the tx.
        let row = tx
            .query_one(stmt(
                "SELECT COUNT(*)::text AS n FROM book_journals WHERE id = $1::uuid",
                vec![journal_id.to_string().into()],
            ))
            .await?
            .ok_or_else(|| MigrationError::dependency("rehearsal_readback"))?;
        if req_i64(&row, "n")? != 1 {
            return Err(MigrationError::dependency("rehearsal_readback_mismatch"));
        }
        Ok::<_, MigrationError>(serde_json::json!({
            "canonical_event_inserted": true,
            "book_head_advanced": true,
            "rehearsal_journal_id": journal_id.to_string(),
        }))
    }
    .await;
    // Always unwind — the rehearsal must leave zero footprint.
    let rollback = tx
        .execute_unprepared("ROLLBACK TO SAVEPOINT hc08_rehearsal")
        .await;
    let _ = tx
        .execute_unprepared("RELEASE SAVEPOINT hc08_rehearsal")
        .await;
    rollback.map_err(MigrationError::storage)?;
    match inner {
        Ok(detail) => Ok((true, detail)),
        Err(e) => Ok((
            false,
            serde_json::json!({
                "rehearsal": "failed",
                "error": e.reason(),
            }),
        )),
    }
}

async fn next_report_seq(tx: &DatabaseTransaction, op: Uuid) -> Result<i64, MigrationError> {
    let row = tx
        .query_one(stmt(
            "SELECT (COALESCE(MAX(seq), 0) + 1)::text AS s FROM migration_postcheck_reports \
             WHERE operation_id = $1::uuid",
            vec![op.to_string().into()],
        ))
        .await
        .map_err(MigrationError::storage)?
        .ok_or_else(|| MigrationError::dependency("postcheck_seq"))?;
    req_i64(&row, "s")
}

/// Latest postcheck report for `op`.
pub async fn latest_report(
    tx: &DatabaseTransaction,
    op: Uuid,
) -> Result<Option<PostcheckReportRow>, MigrationError> {
    let row = tx
        .query_one(stmt(
            "SELECT report_id::text AS report_id, operation_id::text AS operation_id, \
               seq::text AS seq, state, checks::text AS checks, \
               evidence_id::text AS evidence_id, command_id::text AS command_id \
             FROM migration_postcheck_reports WHERE operation_id = $1::uuid \
             ORDER BY migration_postcheck_reports.seq DESC LIMIT 1",
            vec![op.to_string().into()],
        ))
        .await
        .map_err(MigrationError::storage)?;
    row.map(|r| -> Result<PostcheckReportRow, MigrationError> {
        Ok(PostcheckReportRow {
            report_id: super::rowutil::req_uuid(opt_str(&r, "report_id")?, "report_id")?,
            operation_id: super::rowutil::req_uuid(opt_str(&r, "operation_id")?, "operation_id")?,
            seq: req_i64(&r, "seq")?,
            state: req_str(&r, "state")?,
            checks: super::rowutil::req_json(&r, "checks")?,
            evidence_id: super::rowutil::opt_uuid(opt_str(&r, "evidence_id")?, "evidence_id")?,
            command_id: super::rowutil::req_uuid(opt_str(&r, "command_id")?, "command_id")?,
        })
    })
    .transpose()
}
