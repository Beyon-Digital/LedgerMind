//! Period-end revaluation — `fx.revaluation.run` produces a VERSIONED
//! schedule: one run row per (entity, book, policy_version, as_of_date)
//! plus per-item lines carrying full lineage (transaction open, prior
//! functional carry, revalued carry, adjustment, bound rate). The run
//! posts a reclassification journal at `as_of_date`; `fx.revaluation.reverse`
//! posts the mirrored journal and flips the run's status — historical
//! postings are never mutated (the reversed run's lines simply drop out
//! of the derived carry).
//!
//! Journals are aggregate-per-side: AR positive adjustment (asset up) is
//! an unrealized gain; AP positive adjustment (liability up) is an
//! unrealized loss. Functional-currency items never appear — the scan
//! filters `currency <> functional` so no 1:1 can leak in.

use rust_decimal::Decimal;
use sea_orm::{ConnectionTrait, DatabaseTransaction};
use serde_json::{json, Value};
use uuid::Uuid;

use crate::finance::commands::uow::Invocation;
use crate::finance::context::entity::get_entity_profile;
use crate::finance::context::values::CurrencyCode;
use crate::render::format_money;

use super::carry;
use super::digest;
use super::error::FxError;

use super::rows;
use super::types::*;

/// Outcome of a revaluation command.
pub struct RevaluationOutcome {
    pub run: RevaluationRun,
    /// `true` when the natural key already carried a POSTED/REVERSED run
    /// with identical material — the command converges, never doubles.
    pub converged: bool,
    pub line_count: usize,
    /// Posted journal id for the run (None when every line was zero —
    /// an all-zero schedule still lands as a POSTED versioned run).
    pub journal_id: Option<Uuid>,
    /// For `reverse`: the mirrored journal.
    pub reversal_journal_id: Option<Uuid>,
    pub result: serde_json::Value,
}

fn check_policy_label(raw: &str) -> Result<String, FxError> {
    let v = raw.trim();
    if v.is_empty() || v.len() > 63 {
        return Err(FxError::forbidden("policy_version:length:63"));
    }
    Ok(v.to_string())
}

/// `fx.revaluation.run` — evaluate every non-functional open item in the
/// book at the bound rate, write the versioned schedule, post the
/// adjustment journal.
pub async fn run(
    tx: &DatabaseTransaction,
    inv: &Invocation,
    spec: &RevaluationSpec,
) -> Result<RevaluationOutcome, FxError> {
    let entity = inv.context.entity_id();
    let policy_version = check_policy_label(&spec.policy_version)?;
    let profile = get_entity_profile(tx, entity)
        .await?
        .ok_or_else(|| FxError::dependency("entity_profile_missing"))?;
    let functional = profile.functional_currency;
    let functional_str = functional.as_str().to_string();

    // The bound rate VERSION for the whole run — every item resolves its
    // pair inside this one version (or, unpinned, the newest effective
    // version per pair is still bound PER ITEM: resolve first to pick the
    // run version, then items resolve within it for consistency).
    let revaluation_id = digest::revaluation_identity(
        &entity,
        &spec.book_id,
        &policy_version,
        &spec.as_of_date.to_db_string(),
    );
    if let Some(existing) = rows::get_run_for_update(tx, &revaluation_id).await? {
        // Natural-key converge — a rerun returns the stored schedule; a
        // reversed run stays reversed.
        let lines = rows::list_run_lines(tx, &existing.revaluation_id).await?;
        return Ok(RevaluationOutcome {
            result: run_result(&existing, lines.len(), true),
            run: existing,
            converged: true,
            line_count: lines.len(),
            journal_id: None,
            reversal_journal_id: None,
        });
    }

    // Resolve the run's rate version: explicit pin wins; otherwise the
    // newest version that carries ANY pair into/out-of functional
    // effective on or before as_of. The scan then resolves each item's
    // pair inside that version only.
    let run_version = match spec.rate_version_id {
        Some(v) => rows::get_version(tx, &v)
            .await?
            .filter(|row| row.entity_id == entity)
            .ok_or_else(|| FxError::not_found("fx_rate_versions", v))?,
        None => {
            // newest effective version for this entity (any pair)
            newest_effective_version(tx, &entity, &spec.as_of_date)
                .await?
                .ok_or_else(|| {
                    FxError::rate_required(format!(
                        "revaluation:{}@{}",
                        functional_str,
                        spec.as_of_date.to_db_string()
                    ))
                })?
        }
    };

    // Scan both sides — deterministic item order for a stable schedule.
    let ar_items =
        rows::list_ar_items_for_reval(tx, &entity, &spec.book_id, &functional_str).await?;
    let ap_items =
        rows::list_ap_items_for_reval(tx, &entity, &spec.book_id, &functional_str).await?;

    // Per-item: resolve the pair inside the run's version (missing pair
    // → RATE_REQUIRED — the whole run refuses rather than price a subset).
    let mut lines: Vec<RevaluationLine> = Vec::new();
    let mut ar_adjustment = Decimal::ZERO;
    let mut ap_adjustment = Decimal::ZERO;
    for (side, item_id, currency, open_tx) in ar_items
        .iter()
        .map(|(i, c, a)| ("AR", *i, c, *a))
        .chain(ap_items.iter().map(|(i, c, a)| ("AP", *i, c, *a)))
    {
        let tx_currency = CurrencyCode::parse(currency)
            .map_err(|_| FxError::dependency("item_currency_decode"))?;
        let stored = rows::get_rate_in_version(
            tx,
            &run_version.rate_version_id,
            tx_currency.as_str(),
            functional_str.as_str(),
        )
        .await?
        .or(rows::get_rate_in_version(
            tx,
            &run_version.rate_version_id,
            functional_str.as_str(),
            tx_currency.as_str(),
        )
        .await?);
        let Some(stored) = stored else {
            return Err(FxError::rate_required(format!(
                "revaluation:{}:{}@{}",
                currency,
                functional_str,
                spec.as_of_date.to_db_string()
            )));
        };
        let bound = super::settlement::bound_from_stored(&stored, &tx_currency, &functional)?;
        if !carry::has_issue_conversion(tx, &item_id).await? {
            return Err(FxError::rate_required(format!(
                "item_carry_unpriced:{item_id}"
            )));
        }
        let prior = carry::current(tx, &item_id).await?;
        let revalued = carry::convert_at(open_tx, &tx_currency, &bound)?.functional_amount;
        let adjustment = revalued - prior;
        match side {
            "AR" => ar_adjustment += adjustment,
            _ => ap_adjustment += adjustment,
        }
        lines.push(RevaluationLine {
            line_id: digest::revaluation_line_identity(&revaluation_id, &item_id),
            revaluation_id,
            entity_id: entity,
            side: side.to_string(),
            open_item_id: item_id,
            currency: currency.clone(),
            transaction_open: open_tx,
            prior_carry: prior,
            revalued_carry: revalued,
            adjustment,
            rate_version_id: run_version.rate_version_id,
            rate_id: stored.rate_id,
            created_command_id: inv.command_id,
            created_at: None,
        });
    }

    // The adjustment journal — per-side aggregate legs; both sides may
    // post (AR gain/loss and AP gain/loss net independently).
    let ar_control =
        role_account(tx, &spec.book_id, role::AR_CONTROL, functional_str.as_str()).await?;
    let ap_control =
        role_account(tx, &spec.book_id, role::AP_CONTROL, functional_str.as_str()).await?;
    let unreal_gain = role_account(
        tx,
        &spec.book_id,
        role::GAIN_UNREALIZED,
        functional_str.as_str(),
    )
    .await?;
    let unreal_loss = role_account(
        tx,
        &spec.book_id,
        role::LOSS_UNREALIZED,
        functional_str.as_str(),
    )
    .await?;

    let mut journal_lines: Vec<Value> = Vec::new();
    if ar_adjustment > Decimal::ZERO {
        // receivable worth more → unrealized gain
        journal_lines.push(line(&ar_control, ar_adjustment, Decimal::ZERO));
        journal_lines.push(line(&unreal_gain, Decimal::ZERO, ar_adjustment));
    } else if ar_adjustment < Decimal::ZERO {
        journal_lines.push(line(&unreal_loss, -ar_adjustment, Decimal::ZERO));
        journal_lines.push(line(&ar_control, Decimal::ZERO, -ar_adjustment));
    }
    if ap_adjustment > Decimal::ZERO {
        // liability grew → unrealized loss
        journal_lines.push(line(&unreal_loss, ap_adjustment, Decimal::ZERO));
        journal_lines.push(line(&ap_control, Decimal::ZERO, ap_adjustment));
    } else if ap_adjustment < Decimal::ZERO {
        journal_lines.push(line(&ap_control, -ap_adjustment, Decimal::ZERO));
        journal_lines.push(line(&unreal_gain, Decimal::ZERO, -ap_adjustment));
    }

    let journal_id = if journal_lines.is_empty() {
        None
    } else {
        let desc = format!(
            "fx revaluation {} {} {}",
            policy_version,
            spec.as_of_date.to_db_string(),
            revaluation_id
        );
        Some(
            crate::finance::commercial::documents::posting::commit_journal(
                tx,
                inv,
                spec.book_id,
                &spec.as_of_date,
                &desc,
                journal_lines,
                &format!("fx-reval:{}#journal", revaluation_id),
            )
            .await
            .map_err(FxError::from)?
            .0,
        )
    };

    let run_row = RevaluationRun {
        revaluation_id,
        entity_id: entity,
        book_id: spec.book_id,
        policy_version: policy_version.clone(),
        as_of_date: spec.as_of_date,
        rate_version_id: run_version.rate_version_id,
        status: RevaluationStatus::Posted,
        journal_id,
        reversal_journal_id: None,
        created_command_id: inv.command_id,
        created_at: None,
        reversed_at: None,
        reversed_command_id: None,
        row_version: 1,
        detail: serde_json::json!({
            "functional_currency": functional_str,
            "item_count": lines.len(),
            "ar_adjustment": format_money(&ar_adjustment),
            "ap_adjustment": format_money(&ap_adjustment),
        }),
    };
    if !rows::insert_run(tx, &run_row).await? {
        // Claim race — re-read and converge.
        let existing = rows::get_run(tx, &revaluation_id)
            .await?
            .ok_or_else(|| FxError::retryable("revaluation_claim_race"))?;
        let existing_lines = rows::list_run_lines(tx, &revaluation_id).await?;
        return Ok(RevaluationOutcome {
            result: run_result(&existing, existing_lines.len(), true),
            run: existing,
            converged: true,
            line_count: existing_lines.len(),
            journal_id: None,
            reversal_journal_id: None,
        });
    }
    for l in &lines {
        rows::insert_line(tx, l).await?;
    }

    Ok(RevaluationOutcome {
        result: run_result(&run_row, lines.len(), false),
        run: run_row,
        converged: false,
        line_count: lines.len(),
        journal_id,
        reversal_journal_id: None,
    })
}

/// `fx.revaluation.reverse` — mirror the POSTED run at a new posting
/// date; the run flips REVERSED and its lines drop out of carry.
pub async fn reverse(
    tx: &DatabaseTransaction,
    inv: &Invocation,
    spec: &ReversalSpec,
) -> Result<RevaluationOutcome, FxError> {
    let entity = inv.context.entity_id();
    let run = rows::get_run_for_update(tx, &spec.revaluation_id)
        .await?
        .ok_or_else(|| FxError::not_found("fx_revaluation_runs", spec.revaluation_id))?;
    if run.entity_id != entity {
        return Err(FxError::not_found(
            "fx_revaluation_runs",
            spec.revaluation_id,
        ));
    }
    if run.book_id != spec.book_id {
        return Err(FxError::forbidden("book_mismatch"));
    }
    if spec.reason.trim().is_empty() {
        return Err(FxError::forbidden("reason:empty"));
    }
    if run.status == RevaluationStatus::Reversed {
        // Idempotent converge — a second reversal returns the stored run.
        let lines = rows::list_run_lines(tx, &run.revaluation_id).await?;
        let reversal_journal_id = run.reversal_journal_id;
        return Ok(RevaluationOutcome {
            result: run_result(&run, lines.len(), true),
            run,
            converged: true,
            line_count: lines.len(),
            journal_id: None,
            reversal_journal_id,
        });
    }

    let lines = rows::list_run_lines(tx, &run.revaluation_id).await?;
    let ar_adjustment: Decimal = lines
        .iter()
        .filter(|l| l.side == "AR")
        .map(|l| l.adjustment)
        .sum();
    let ap_adjustment: Decimal = lines
        .iter()
        .filter(|l| l.side == "AP")
        .map(|l| l.adjustment)
        .sum();
    let functional = {
        let profile = get_entity_profile(tx, entity)
            .await?
            .ok_or_else(|| FxError::dependency("entity_profile_missing"))?;
        profile.functional_currency.as_str().to_string()
    };
    let ar_control = role_account(tx, &spec.book_id, role::AR_CONTROL, functional.as_str()).await?;
    let ap_control = role_account(tx, &spec.book_id, role::AP_CONTROL, functional.as_str()).await?;
    let unreal_gain = role_account(
        tx,
        &spec.book_id,
        role::GAIN_UNREALIZED,
        functional.as_str(),
    )
    .await?;
    let unreal_loss = role_account(
        tx,
        &spec.book_id,
        role::LOSS_UNREALIZED,
        functional.as_str(),
    )
    .await?;

    // The exact mirror of the run's journal legs.
    let mut journal_lines: Vec<Value> = Vec::new();
    if ar_adjustment > Decimal::ZERO {
        journal_lines.push(line(&unreal_gain, ar_adjustment, Decimal::ZERO));
        journal_lines.push(line(&ar_control, Decimal::ZERO, ar_adjustment));
    } else if ar_adjustment < Decimal::ZERO {
        journal_lines.push(line(&ar_control, -ar_adjustment, Decimal::ZERO));
        journal_lines.push(line(&unreal_loss, Decimal::ZERO, -ar_adjustment));
    }
    if ap_adjustment > Decimal::ZERO {
        journal_lines.push(line(&ap_control, ap_adjustment, Decimal::ZERO));
        journal_lines.push(line(&unreal_loss, Decimal::ZERO, ap_adjustment));
    } else if ap_adjustment < Decimal::ZERO {
        journal_lines.push(line(&unreal_gain, -ap_adjustment, Decimal::ZERO));
        journal_lines.push(line(&ap_control, Decimal::ZERO, -ap_adjustment));
    }

    let reversal_journal_id = if journal_lines.is_empty() {
        // An all-zero run still reverses — the mirror journal is trivially
        // empty; keep a real journal only when legs exist.
        None
    } else {
        let desc = format!(
            "fx revaluation reversal {} {}",
            spec.revaluation_id,
            spec.accounting_date.to_db_string()
        );
        Some(
            crate::finance::commercial::documents::posting::commit_journal(
                tx,
                inv,
                spec.book_id,
                &spec.accounting_date,
                &desc,
                journal_lines,
                &format!(
                    "fx-reval:{}#reversal:{}",
                    spec.revaluation_id, inv.command_id
                ),
            )
            .await
            .map_err(FxError::from)?
            .0,
        )
    };

    rows::mark_run_reversed(tx, &run, reversal_journal_id.as_ref(), &inv.command_id).await?;
    let run = RevaluationRun {
        status: RevaluationStatus::Reversed,
        reversal_journal_id,
        reversed_at: Some(chrono::Utc::now()),
        reversed_command_id: Some(inv.command_id),
        row_version: run.row_version + 1,
        ..run
    };

    Ok(RevaluationOutcome {
        result: run_result(&run, lines.len(), false),
        run,
        converged: false,
        line_count: lines.len(),
        journal_id: None,
        reversal_journal_id,
    })
}

fn line(account: &str, debit: Decimal, credit: Decimal) -> Value {
    json!({
        "account_number": account,
        "debit": format_money(&debit),
        "credit": format_money(&credit),
    })
}

async fn role_account(
    tx: &DatabaseTransaction,
    book_id: &Uuid,
    role: &str,
    currency: &str,
) -> Result<String, FxError> {
    let account_id = rows::resolve_role_account(tx, book_id, role, Some(currency))
        .await?
        .ok_or_else(|| {
            FxError::feature_unavailable(&format!("account_role_unmapped:{role}:{currency}"))
        })?;
    rows::account_number_of(tx, &account_id)
        .await?
        .ok_or_else(|| FxError::dependency(format!("account_number_missing:{account_id}")))
}

/// The newest rate version effective on or before `as_of` — run-scope
/// resolution happens once so every item's pair binds to ONE version.
async fn newest_effective_version(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    as_of: &crate::finance::context::AccountingDate,
) -> Result<Option<RateVersion>, FxError> {
    let row = tx
        .query_one(super::rowutil::stmt(
            "SELECT rate_version_id::text, entity_id::text, source, source_name, \
             version_label, effective_date::text, approved_by_kind, \
             approved_by_id::text, detail::text, created_command_id::text, \
             created_at, seq::text \
             FROM fx_rate_versions \
             WHERE entity_id = $1::uuid AND effective_date <= $2::date \
             ORDER BY seq DESC LIMIT 1",
            vec![entity_id.to_string().into(), as_of.to_db_string().into()],
        ))
        .await
        .map_err(FxError::storage)?;
    match row {
        Some(r) => Ok(Some(RateVersion {
            rate_version_id: super::rowutil::req_uuid(&r, "rate_version_id")?,
            entity_id: super::rowutil::req_uuid(&r, "entity_id")?,
            source: RateSource::parse(&super::rowutil::req_str(&r, "source")?)
                .ok_or_else(|| FxError::dependency("source_decode"))?,
            source_name: super::rowutil::req_str(&r, "source_name")?,
            version_label: super::rowutil::req_str(&r, "version_label")?,
            effective_date: super::rowutil::req_date(&r, "effective_date")?,
            approved_by_kind: super::rowutil::opt_str(&r, "approved_by_kind")?,
            approved_by_id: super::rowutil::opt_uuid(&r, "approved_by_id")?,
            detail: super::rowutil::opt_str(&r, "detail")?
                .and_then(|v| serde_json::from_str(&v).ok())
                .unwrap_or(serde_json::json!({})),
            created_command_id: super::rowutil::req_uuid(&r, "created_command_id")?,
            created_at: super::rowutil::ts(&r, "created_at"),
            seq: super::rowutil::opt_i64(&r, "seq")?.unwrap_or(0),
        })),
        None => Ok(None),
    }
}

fn run_result(run: &RevaluationRun, line_count: usize, converged: bool) -> serde_json::Value {
    json!({
        "revaluation_id": run.revaluation_id.to_string(),
        "book_id": run.book_id.to_string(),
        "policy_version": run.policy_version,
        "as_of_date": run.as_of_date.to_db_string(),
        "rate_version_id": run.rate_version_id.to_string(),
        "status": run.status.as_str(),
        "journal_id": run.journal_id.map(|j| j.to_string()),
        "reversal_journal_id": run.reversal_journal_id.map(|j| j.to_string()),
        "line_count": line_count,
        "converged": converged,
    })
}
