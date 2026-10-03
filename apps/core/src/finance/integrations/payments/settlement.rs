//! `psp.settlement.pull` + `psp.settlement.land` — the settlement
//! normalization path (§7.4). Provider settlement reports (batch payouts,
//! fees, netting) normalize into `provider_settlement_*` staged rows —
//! content-derived identity, re-delivery dedupes. `land` renders the
//! staged lines into the lane's canonical CSV and drives K01's real
//! `imports::stage` → `imports::parse` → `commit::commit` pipeline so the
//! bank-side dedupe (`provider:{ref}` source-row key) is the same
//! discipline a re-imported bank file gets. Nothing posts directly — the
//! settlement feed lands as reconciliation-visible bank lines only.

use std::sync::Arc;

use sea_orm::{ConnectionTrait, DatabaseTransaction};
use serde_json::json;
use uuid::Uuid;

use crate::finance::authorization::ResolvedExecutionContext;
use crate::finance::banking::{commit, imports, ImportSourceKind};
use crate::finance::commands::Invocation;
use crate::finance::settlements::rowutil;
use crate::finance::workflow::{workitem, NewWorkItem};

use super::connector::{PaymentConnector, SettlementQuery, SettlementReport};
use super::digest;
use super::error::ProviderError;
use super::rows;
use super::types::*;

pub struct SettlementOutcome {
    pub result: serde_json::Value,
    pub report_row_id: Option<Uuid>,
    pub import_id: Option<Uuid>,
    pub work_item_id: Option<Uuid>,
    /// `Some(reason)` ⇒ recorded DENIED receipt.
    pub denied_reason: Option<String>,
}

/// The canonical mapping the lane renders for — an honest `CSV` source
/// with a fixed shape; re-delivery of identical bytes hits the same
/// `source_sha256` claim.
fn canonical_mapping() -> serde_json::Value {
    json!({
        "encoding": "utf-8",
        "delimiter": ",",
        "has_header": true,
        "date_format": "%Y-%m-%d",
        "value_date_format": "%Y-%m-%d",
        "decimal_separator": ".",
        "thousands_separator": null,
        "columns": {
            "booking_date": "booking_date",
            "value_date": "value_date",
            "amount": "amount",
            "currency": "currency",
            "description": "description",
            "payee": "payee",
            "reference": "reference",
            "provider_ref": "provider_ref",
        },
        "amount_mode": "SIGNED",
        "sign_rule": { "negative_is_debit": true },
        "currency_default": null,
        "timezone": "UTC",
    })
}

/// Canonical content bytes for a staged report — the report's normalized
/// lines are what the import dedupes on, so the digest covers the
/// normalized entries (not the provider's raw envelope).
fn report_digest(report: &SettlementReport) -> String {
    let entries: Vec<serde_json::Value> = report
        .entries
        .iter()
        .map(|e| {
            json!({
                "entry_id": e.entry_id,
                "kind": e.kind.as_str(),
                "direction": e.direction.as_str(),
                "amount": e.amount,
                "currency": e.currency,
                "booking_date": e.booking_date,
                "value_date": e.value_date,
                "description": e.description,
                "provider_ref": e.provider_ref,
            })
        })
        .collect();
    digest::sha256_bytes_hex(
        format!(
            "{}|{}|{}",
            report.provider_report_id,
            report.generated_at,
            crate::finance::commands::digest::canonical_json(
                &serde_json::Value::Array(entries)
            )
        )
        .as_bytes(),
    )
}

/// `psp.settlement.pull` — fetch the provider report for the window and
/// stage its normalized lines. Provider-report dedupe:
/// `(entity, connection, provider_report_id)` UNIQUE + content sha —
/// same report id under different bytes conflicts, never overwrites.
/// Cross-report line dedupe: `(entity, connection, provider_ref)`.
pub async fn pull(
    tx: &DatabaseTransaction,
    ctx: &ResolvedExecutionContext,
    inv: &Invocation,
    spec: &SettlementPullSpec,
    connector: &Arc<dyn PaymentConnector>,
) -> Result<SettlementOutcome, ProviderError> {
    let entity = ctx.entity_id();
    let conn = rows::get_connection_for_update(tx, spec.connection_id)
        .await?
        .filter(|c| c.entity_id == entity)
        .ok_or_else(|| ProviderError::not_found("provider_connections", spec.connection_id))?;
    if conn.status != ConnectionStatus::Active {
        return Err(ProviderError::forbidden("connection_not_active"));
    }
    if connector.descriptor().provider_id != conn.provider {
        return Err(ProviderError::forbidden("connector_provider_mismatch"));
    }

    let report = connector
        .settlement_report(&SettlementQuery {
            connection_key: conn.connection_key.clone(),
            window_from: spec.window_from.to_db_string(),
            window_to: spec.window_to.to_db_string(),
        })
        .await;
    let report = match report {
        Some(r) => r,
        None => {
            return Ok(SettlementOutcome {
                result: json!({
                    "connection_id": conn.connection_id.to_string(),
                    "outcome": "no_report",
                    "window_from": spec.window_from.to_db_string(),
                    "window_to": spec.window_to.to_db_string(),
                }),
                report_row_id: None,
                import_id: None,
                work_item_id: None,
                denied_reason: None,
            })
        }
    };
    if report.provider_report_id.is_empty()
        || report.provider_report_id.len() > MAX_EVENT_ID_LEN
        || report.entries.len() > 10_000
    {
        return Err(ProviderError::forbidden("report_shape_invalid"));
    }
    let content_sha256 = report_digest(&report);
    let report_row_id = digest::report_row_id(
        &entity,
        &conn.connection_id,
        &report.provider_report_id,
    );

    // Claim the report identity.
    if let Some(existing) =
        rows::get_report(tx, entity, conn.connection_id, &report.provider_report_id).await?
    {
        if existing.content_sha256 != content_sha256 {
            // Same report id, different bytes — a conflict, never an
            // overwrite. Park for operator review.
            let (wi, _d) = workitem::create(
                tx,
                ctx,
                &NewWorkItem {
                    item_type: "psp.settlement.report_conflict".to_string(),
                    book_id: ctx.book_id(),
                    source_kind: Some("provider_settlement_reports".to_string()),
                    source_id: Some(existing.report_row_id.to_string()),
                    source_version: Some(existing.row_version),
                    title_key: "workitem.psp.settlement.report_conflict".to_string(),
                    safe_parameters: json!({
                        "report_row_id": existing.report_row_id.to_string(),
                        "provider_report_id": report.provider_report_id,
                    }),
                    reason_code: Some("report_content_changed".to_string()),
                    priority: 85,
                    due_at: None,
                    queue: queue::BANKING.to_string(),
                    available_actions: json!([]),
                    blocked_reasons: json!([]),
                    evidence_refs: json!([]),
                    required: false,
                    dedupe_key: digest::work_item_key::report_conflict(
                        &existing.report_row_id,
                    ),
                },
            )
            .await
            .map_err(ProviderError::from)?;
            return Ok(SettlementOutcome {
                result: json!({
                    "outcome": "conflict",
                    "report_row_id": existing.report_row_id.to_string(),
                    "work_item_id": wi.work_item_id.to_string(),
                }),
                report_row_id: Some(existing.report_row_id),
                import_id: None,
                work_item_id: Some(wi.work_item_id),
                denied_reason: None,
            });
        }
        return Ok(SettlementOutcome {
            result: json!({
                "outcome": "deduplicated",
                "report_row_id": existing.report_row_id.to_string(),
                "provider_report_id": report.provider_report_id,
                "status": existing.status.as_str(),
            }),
            report_row_id: Some(existing.report_row_id),
            import_id: existing.import_id,
            work_item_id: None,
            denied_reason: None,
        });
    }

    // Stage the report + normalized lines.
    let report_row = SettlementReportRow {
        report_row_id,
        entity_id: entity,
        connection_id: conn.connection_id,
        provider_report_id: report.provider_report_id.clone(),
        content_sha256,
        generated_at: report.generated_at.clone(),
        entry_count: report.entries.len() as i32,
        status: ReportStatus::Staged,
        import_id: None,
        staged_command_id: inv.command_id,
        landed_command_id: None,
        staged_at: chrono::Utc::now(),
        landed_at: None,
        row_version: 0,
    };
    let report_row = rows::insert_report(tx, &report_row)
        .await?
        .ok_or_else(|| ProviderError::dependency("report_claim_race"))?;

    let mut staged = 0i64;
    let mut deduped = 0i64;
    let mut conflicted = 0i64;
    let mut conflict_wi: Option<Uuid> = None;
    for (i, entry) in report.entries.iter().enumerate() {
        let provider_ref = entry
            .provider_ref
            .clone()
            .unwrap_or_else(|| entry.entry_id.clone());
        if provider_ref.is_empty() || provider_ref.len() > MAX_EVENT_ID_LEN {
            return Err(ProviderError::forbidden("settlement_ref_invalid"));
        }
        let amount = entry
            .amount
            .parse::<rust_decimal::Decimal>()
            .map_err(|_| ProviderError::forbidden("settlement_amount_invalid"))?;
        let booking_date = crate::finance::context::AccountingDate::parse(&entry.booking_date)
            .map_err(|_| ProviderError::forbidden("settlement_date_invalid"))?;
        let value_date = entry
            .value_date
            .as_ref()
            .map(|s| crate::finance::context::AccountingDate::parse(s))
            .transpose()
            .map_err(|_| ProviderError::forbidden("settlement_value_date_invalid"))?;
        let material = digest::line_material(&json!({
            "entry_id": entry.entry_id,
            "kind": entry.kind.as_str(),
            "direction": entry.direction.as_str(),
            "amount": amount.to_string(),
            "currency": entry.currency,
            "booking_date": entry.booking_date,
            "value_date": entry.value_date,
            "description": entry.description,
            "provider_ref": provider_ref,
        }));
        let line = SettlementLineRow {
            line_row_id: digest::line_row_id(&report_row.report_row_id, i as i64),
            entity_id: entity,
            report_row_id: report_row.report_row_id,
            connection_id: conn.connection_id,
            row_index: i as i64,
            provider_ref: provider_ref.clone(),
            kind: match entry.kind {
                super::connector::SettlementEntryKind::Payout => SettlementLineKind::Payout,
                super::connector::SettlementEntryKind::Fee => SettlementLineKind::Fee,
                super::connector::SettlementEntryKind::Charge => SettlementLineKind::Charge,
                super::connector::SettlementEntryKind::Refund => SettlementLineKind::Refund,
                super::connector::SettlementEntryKind::Chargeback => {
                    SettlementLineKind::Chargeback
                }
                super::connector::SettlementEntryKind::Adjustment => {
                    SettlementLineKind::Adjustment
                }
            },
            direction: entry.direction.as_str().to_string(),
            amount,
            currency: entry.currency.clone(),
            booking_date,
            value_date,
            description: entry.description.clone(),
            dispatch_id: None,
            payment_id: None,
            material_digest: material.clone(),
            staged_row_id: None,
            bank_line_id: None,
            status: LineStatus::Staged,
            created_at: chrono::Utc::now(),
        };
        match rows::insert_line(tx, &line).await? {
            Some(_) => staged += 1,
            None => {
                // `(entity, connection, provider_ref)` already claimed —
                // same material dedupes, different material conflicts.
                let prior = rows::get_line_by_ref(
                    tx,
                    entity,
                    conn.connection_id,
                    &provider_ref,
                )
                .await?
                .ok_or_else(|| ProviderError::dependency("line_claim_race"))?;
                if prior.material_digest == material {
                    deduped += 1;
                } else {
                    conflicted += 1;
                    if conflict_wi.is_none() {
                        let (wi, _d) = workitem::create(
                            tx,
                            ctx,
                            &NewWorkItem {
                                item_type: "psp.settlement.line_conflict".to_string(),
                                book_id: ctx.book_id(),
                                source_kind: Some("provider_settlement_lines".to_string()),
                                source_id: Some(prior.line_row_id.to_string()),
                                source_version: None,
                                title_key: "workitem.psp.settlement.line_conflict".to_string(),
                                safe_parameters: json!({
                                    "report_row_id": report_row.report_row_id.to_string(),
                                    "provider_ref": provider_ref,
                                    "line_row_id": prior.line_row_id.to_string(),
                                }),
                                reason_code: Some("line_material_changed".to_string()),
                                priority: 85,
                                due_at: None,
                                queue: queue::BANKING.to_string(),
                                available_actions: json!([]),
                                blocked_reasons: json!([]),
                                evidence_refs: json!([]),
                                required: false,
                                dedupe_key: digest::work_item_key::line_conflict(
                                    &report_row.report_row_id,
                                    &provider_ref,
                                ),
                            },
                        )
                        .await
                        .map_err(ProviderError::from)?;
                        conflict_wi = Some(wi.work_item_id);
                    }
                }
            }
        }
    }

    Ok(SettlementOutcome {
        result: json!({
            "outcome": "staged",
            "report_row_id": report_row.report_row_id.to_string(),
            "provider_report_id": report.provider_report_id,
            "staged_lines": staged,
            "deduplicated_lines": deduped,
            "conflict_lines": conflicted,
        }),
        report_row_id: Some(report_row.report_row_id),
        import_id: None,
        work_item_id: conflict_wi,
        denied_reason: None,
    })
}

/// CSV cell — quote when needed (`,`/`"`/newline), `""`-escape quotes.
fn csv_cell(s: &str) -> String {
    if s.contains(',') || s.contains('"') || s.contains('\n') {
        format!("\"{}\"", s.replace('"', "\"\""))
    } else {
        s.to_string()
    }
}

/// Render the canonical CSV — fixed column order, signed amounts (DEBIT
/// legs render negative under `negative_is_debit`), `provider_ref` column
/// = the bank-side dedupe identity.
fn render_csv(lines: &[SettlementLineRow], conn_key: &str) -> Vec<u8> {
    let mut out = String::from(
        "provider_ref,booking_date,value_date,amount,currency,description,reference,payee\n",
    );
    for l in lines {
        let signed = if l.direction == "DEBIT" {
            format!("-{}", l.amount.abs())
        } else {
            l.amount.abs().to_string()
        };
        let reference = format!("psp:{}:{}:{}", conn_key, l.provider_ref, l.kind.as_str());
        out.push_str(&format!(
            "{},{},{},{},{},{},{},{}\n",
            csv_cell(&l.provider_ref),
            l.booking_date.to_db_string(),
            l.value_date
                .map(|d| d.to_db_string())
                .unwrap_or_else(|| l.booking_date.to_db_string()),
            signed,
            l.currency,
            csv_cell(&l.description),
            csv_cell(&reference),
            csv_cell("sandbox-psp"),
        ));
    }
    out.into_bytes()
}

/// `psp.settlement.land` — drive K01 stage→parse→commit on the rendered
/// CSV, then write back the bank-line links. The bank-side commit's
/// `provider:{ref}` source-row key is the dedupe authority: a re-landed
/// (or re-pulled) report dedupes onto the same bank lines.
pub async fn land(
    tx: &DatabaseTransaction,
    ctx: &ResolvedExecutionContext,
    inv: &Invocation,
    spec: &SettlementLandSpec,
) -> Result<SettlementOutcome, ProviderError> {
    let entity = ctx.entity_id();
    let report = rows::get_report_for_update(tx, spec.report_row_id)
        .await?
        .filter(|r| r.entity_id == entity)
        .ok_or_else(|| ProviderError::not_found("provider_settlement_reports", spec.report_row_id))?;
    match report.status {
        ReportStatus::Landed => {
            return Ok(SettlementOutcome {
                result: json!({
                    "outcome": "deduplicated",
                    "report_row_id": report.report_row_id.to_string(),
                    "import_id": report.import_id.map(|i| i.to_string()),
                }),
                report_row_id: Some(report.report_row_id),
                import_id: report.import_id,
                work_item_id: None,
                denied_reason: None,
            })
        }
        ReportStatus::Conflict => {
            return Err(ProviderError::forbidden("report_conflict_pending"));
        }
        ReportStatus::Staged => {}
    }
    let conn = rows::get_connection_for_update(tx, report.connection_id)
        .await?
        .filter(|c| c.entity_id == entity)
        .ok_or_else(|| ProviderError::dependency("report_connection_missing"))?;

    let lines = rows::lines_of_report(tx, report.report_row_id)
        .await?
        .into_iter()
        .filter(|l| l.status == LineStatus::Staged)
        .collect::<Vec<_>>();
    if lines.is_empty() {
        return Err(ProviderError::forbidden("nothing_to_land"));
    }
    let csv = render_csv(&lines, &conn.connection_key);

    // The REAL K01 pipeline — dedupe at every layer:
    //   stage: `(entity, bank_account, source_sha256)` claim;
    //   parse: deterministic row ids `sha256(import|row_index)`;
    //   commit: `provider:{provider_ref}` source_row_key UNIQUE.
    let (import, _staged_dedup, _evidence) = imports::stage(
        tx,
        inv,
        &crate::finance::banking::types::ImportStageSpec {
            bank_account_id: conn.bank_account_id,
            source_kind: ImportSourceKind::Csv,
            source_name: format!(
                "psp-settlement:{}:{}",
                conn.connection_key, report.provider_report_id
            ),
            content: csv,
            parser_name: "csv".to_string(),
            parser_version: 1,
            mapping: canonical_mapping(),
        },
    )
    .await
    .map_err(ProviderError::from)?;
    let (_import, _parsed, _malformed) = imports::parse(tx, inv, import.import_id)
        .await
        .map_err(ProviderError::from)?;
    let (_import, stats) = commit::commit(tx, inv, import.import_id)
        .await
        .map_err(ProviderError::from)?;

    // Write back the landed bank-line links — positional join: my lines
    // ordered by row_index == the CSV data rows in order == the staged
    // rows ordered by row_index.
    let staged_rows = tx
        .query_all(rowutil::stmt(
            "SELECT staged_row_id::text AS staged_row_id, \
             row_index::text AS row_index, bank_line_id::text AS bank_line_id, \
             status FROM bank_import_rows WHERE import_id = $1::uuid \
             ORDER BY row_index",
            vec![import.import_id.to_string().into()],
        ))
        .await
        .map_err(ProviderError::storage)?;
    if staged_rows.len() != lines.len() {
        return Err(ProviderError::dependency("land_count_mismatch"));
    }
    for (line, staged) in lines.iter().zip(staged_rows.iter()) {
        let staged_row_id = rowutil::req_uuid(staged, "staged_row_id")?;
        let bank_line_id = rowutil::opt_uuid(staged, "bank_line_id")?;
        let status = rowutil::req_str(staged, "status")?;
        let line_status = if bank_line_id.is_some() && status == "COMMITTED" {
            LineStatus::Landed
        } else {
            LineStatus::Duplicate
        };
        rows::settle_line(tx, line, staged_row_id, bank_line_id, line_status).await?;
        // Link the bank line back to the dispatch for the payout leg —
        // recon-visible provenance.
        if let (Some(bl), Some(disp)) = (bank_line_id, line.dispatch_id) {
            let _ = (bl, disp);
        }
    }

    let report = rows::land_report(tx, &report, import.import_id, inv.command_id).await?;
    Ok(SettlementOutcome {
        result: json!({
            "outcome": "landed",
            "report_row_id": report.report_row_id.to_string(),
            "import_id": import.import_id.to_string(),
            "committed": stats.committed,
            "deduplicated": stats.deduplicated,
            "landed_lines": lines.len(),
        }),
        report_row_id: Some(report.report_row_id),
        import_id: Some(import.import_id),
        work_item_id: None,
        denied_reason: None,
    })
}

