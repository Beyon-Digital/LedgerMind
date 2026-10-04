//! The assets-lane command handlers — one `run_*` per command, all inside
//! the caller's UoW transaction.
//!
//! Every handler follows the same contract: scope + lifecycle gates →
//! approval verify where bound → the shared book-projection engine →
//! row/occurrence transitions under the row guards → append-only
//! journal links + event spine → consume approval last.

use chrono::Datelike;
use sea_orm::{ConnectionTrait, DatabaseTransaction};
use uuid::Uuid;

use crate::finance::books::types::SourceLine;
use crate::finance::commands::digest;
use crate::finance::commands::types::{BusinessId, HandlerOutcome, NewEffect, OutcomeKind};
use crate::finance::commands::uow::{self, Invocation};
use crate::finance::context::{self, CurrencyCode};
use crate::finance::workflow::{self, types::ApprovalRow, types::ObservedFacts};

use super::engine;
use super::error::AssetsError;
use super::posting::{run_posting_set, PostingSet};
use super::store;
use super::types::{
    source_kind, AssetRegisterSpec, CapitalizeSpec, DeferralKind, DeferralSpec, DeferralStatus,
    DisposeSpec, EventKind, ImpairSpec, LeaseActivateSpec, LeaseProfileEnableSpec,
    LeaseProfileSpec, LeaseSpec, LinkKind, OccurrencePostSpec, OccurrenceRow, OccurrenceStatus,
    PostDueSpec, ProfileStatus, ReviseSpec, ScheduleRow, ScheduleStatus, SettleSpec, SubjectKind,
};

/// `NewEffect` shorthand.
fn effect(
    kind: &'static str,
    key: String,
    book_id: Option<Uuid>,
    target: &'static str,
    result_ref: Option<String>,
) -> NewEffect {
    NewEffect {
        effect_kind: kind.into(),
        effect_key: key,
        target_book_id: book_id,
        target: Some(target.into()),
        request_digest: None,
        outcome: OutcomeKind::Succeeded,
        result_ref,
    }
}

fn business_id(kind: &str, id: impl ToString) -> BusinessId {
    BusinessId {
        kind: kind.into(),
        id: id.to_string(),
    }
}

/// The deterministic business id a register creates — `subject:0`.
fn subject_id(inv: &Invocation, tag: &str) -> Uuid {
    digest::effect_identity(&inv.command_id, &format!("{tag}:0"))
}

/// Verify the bound approval (non-consuming) — runs BEFORE the other
/// gates so a stale/expired approval fails identically everywhere.
async fn verify_approval(
    tx: &DatabaseTransaction,
    inv: &Invocation,
    approval_id: Uuid,
    source_version: Option<i64>,
) -> Result<ApprovalRow, AssetsError> {
    workflow::approval::verify_binding(
        tx,
        &inv.context,
        inv,
        &approval_id,
        &inv.payload_digest,
        &ObservedFacts {
            source_version,
            beneficiary_revision: None,
        },
    )
    .await
    .map_err(AssetsError::from)
}

/// Consume the bound approval — the LAST mutation of the handler.
async fn consume_approval(
    tx: &DatabaseTransaction,
    inv: &Invocation,
    approval: &ApprovalRow,
) -> Result<(), AssetsError> {
    workflow::approval::consume_binding(tx, &inv.context, inv, approval)
        .await
        .map_err(AssetsError::from)
        .map(|_| ())
}

fn principal(inv: &Invocation) -> String {
    inv.context.principal().id().to_string()
}

fn entity(inv: &Invocation) -> Uuid {
    inv.context.entity_id()
}

// ---------------------------------------------------------------------------
// assets.asset.register
// ---------------------------------------------------------------------------

/// Register a fixed asset + components and materialize the depreciation
/// grid (schedule v1) across the books the ACTIVE `FA_DEPRECIATION` map
/// covers.
pub async fn run_register_asset(
    tx: &DatabaseTransaction,
    inv: Invocation,
    spec: AssetRegisterSpec,
) -> Result<HandlerOutcome, AssetsError> {
    let entity_id = entity(&inv);
    if spec.code.trim().is_empty() || spec.code.len() > 64 {
        return Err(AssetsError::forbidden("asset_code_bound"));
    }
    CurrencyCode::parse(&spec.currency).map_err(|e| AssetsError::invalid_currency(e.reason()))?;
    engine::require_method(&spec.method)?;
    let cost = engine::parse_amount(&spec.cost, "cost")?;
    if cost.is_zero() {
        return Err(AssetsError::unbalanced("cost_zero"));
    }
    let residual = engine::parse_amount(&spec.residual_value, "residual_value")?;
    if residual > cost {
        return Err(AssetsError::unbalanced("residual_over_cost"));
    }
    if spec.useful_life_months <= 0 {
        return Err(AssetsError::unbalanced("useful_life_bound"));
    }
    // Component costs must reconcile to the asset cost when present.
    if !spec.components.is_empty() {
        let mut total = rust_decimal::Decimal::ZERO;
        for c in &spec.components {
            if c.code.trim().is_empty() || c.code.len() > 64 {
                return Err(AssetsError::unbalanced("component_code_bound"));
            }
            engine::require_method(&spec.method)?;
            let cc = engine::parse_amount(&c.cost, "component_cost")?;
            let cr = engine::parse_amount(&c.residual_value, "component_residual")?;
            if cr > cc || c.useful_life_months <= 0 {
                return Err(AssetsError::unbalanced("component_bound"));
            }
            total += cc;
        }
        if total != cost {
            return Err(AssetsError::unbalanced("component_total_mismatch"));
        }
    }

    // Charge lines: with components, each component contributes its own
    // line set (own cost/residual/life); the engine's exact-closure rule
    // keeps every component's total exact.
    let cap_month_start = engine::first_of_month(&spec.capitalization_date);
    let prorate = spec.capitalization_date.naive() > cap_month_start.naive();
    let lines = if spec.components.is_empty() {
        engine::straight_line_lines(
            &spec.capitalization_date,
            spec.useful_life_months as i64,
            cost - residual,
            prorate,
        )?
    } else {
        let mut merged: Vec<super::types::ChargeLine> = Vec::new();
        for c in &spec.components {
            let cc = engine::parse_amount(&c.cost, "component_cost")?;
            let cr = engine::parse_amount(&c.residual_value, "component_residual")?;
            let c_lines = engine::straight_line_lines(
                &spec.capitalization_date,
                c.useful_life_months as i64,
                cc - cr,
                prorate,
            )?;
            // Merge component lines sharing the same month.
            for cl in c_lines {
                match merged
                    .iter()
                    .position(|m| m.period_start == cl.period_start)
                {
                    Some(i) => merged[i].amount += cl.amount,
                    None => merged.push(cl),
                }
            }
        }
        merged.sort_by_key(|l| l.period_start.naive());
        merged
    };

    let asset_id = subject_id(&inv, "fa_asset");
    let schedule_id = subject_id(&inv, "fa_schedule");
    let version_id = subject_id(&inv, "fa_schedule_version");

    store::insert_asset(
        tx,
        asset_id,
        entity_id,
        &spec,
        inv.command_id,
        &principal(&inv),
    )
    .await?;
    for (i, c) in spec.components.iter().enumerate() {
        store::insert_component(tx, asset_id, entity_id, i as i32 + 1, c, inv.command_id).await?;
    }

    let spec_json = engine::build_spec(
        &spec.method,
        &spec.currency,
        &spec.expense_account,
        &spec.acc_dep_account,
        cost - residual,
        &lines,
        serde_json::json!({
            "cost": crate::render::format_money(&cost),
            "residual_value": crate::render::format_money(&residual),
            "useful_life_months": spec.useful_life_months,
        }),
    );
    let digest_s = engine::spec_digest(&spec_json);
    store::insert_schedule(
        tx,
        schedule_id,
        entity_id,
        SubjectKind::Asset,
        asset_id,
        source_kind::DEPRECIATION,
        inv.command_id,
        &principal(&inv),
    )
    .await?;
    store::insert_version(
        tx,
        version_id,
        schedule_id,
        entity_id,
        1,
        &cap_month_start,
        &spec.method,
        &spec_json,
        &digest_s,
        None,
        None,
        inv.command_id,
        &principal(&inv),
    )
    .await?;

    let books = engine::required_books(tx, entity_id, source_kind::DEPRECIATION).await?;
    let cells = engine::materialize_grid(
        tx,
        entity_id,
        schedule_id,
        version_id,
        asset_id,
        &books,
        &spec_json,
        1,
        inv.command_id,
    )
    .await?;

    let event = store::insert_event(
        tx,
        entity_id,
        SubjectKind::Asset,
        asset_id,
        Some(schedule_id),
        EventKind::AssetRegistered,
        inv.command_id,
        serde_json::json!({
            "code": spec.code,
            "cost": crate::render::format_money(&cost),
            "method": spec.method,
            "periods": cells.iter().map(|c| c.fiscal_period_id.to_string()).collect::<std::collections::BTreeSet<_>>().len(),
        }),
    )
    .await?;

    let result = serde_json::json!({
        "asset_id": asset_id.to_string(),
        "schedule_id": schedule_id.to_string(),
        "schedule_version_id": version_id.to_string(),
        "version": 1,
        "status": "REGISTERED",
        "occurrences_materialized": cells.len(),
        "books": books.iter().map(|b| b.to_string()).collect::<Vec<_>>(),
    });
    let mut effects = vec![
        effect(
            super::types::effect_kind::ASSET,
            "asset:0".into(),
            None,
            "fa_assets",
            Some(asset_id.to_string()),
        ),
        effect(
            super::types::effect_kind::SCHEDULE,
            "schedule:0".into(),
            None,
            "fa_schedules",
            Some(schedule_id.to_string()),
        ),
        effect(
            super::types::effect_kind::SCHEDULE_VERSION,
            "schedule-version:0".into(),
            None,
            "fa_schedule_versions",
            Some(version_id.to_string()),
        ),
        effect(
            super::types::effect_kind::LEDGER_EVENT,
            "fa-event:0".into(),
            None,
            "fa_events",
            Some(event.to_string()),
        ),
    ];
    for (i, c) in cells.iter().enumerate() {
        effects.push(effect(
            super::types::effect_kind::OCCURRENCE,
            format!("occurrence:{i}"),
            Some(c.book_id),
            "fa_schedule_occurrences",
            Some(c.occurrence_id.to_string()),
        ));
    }
    Ok(uow::succeeded(
        result,
        vec![
            business_id("asset", asset_id),
            business_id("schedule", schedule_id),
            business_id("schedule_version", version_id),
        ],
        effects,
    ))
}

// ---------------------------------------------------------------------------
// assets.asset.capitalize
// ---------------------------------------------------------------------------

/// Post the acquisition journal into every mapped book and flip
/// REGISTERED → CAPITALIZED.
pub async fn run_capitalize(
    tx: &DatabaseTransaction,
    inv: Invocation,
    spec: CapitalizeSpec,
) -> Result<HandlerOutcome, AssetsError> {
    let entity_id = entity(&inv);
    let asset = store::lock_asset(tx, spec.asset_id)
        .await?
        .ok_or_else(|| AssetsError::not_found("fa_assets", spec.asset_id))?;
    if asset.entity_id != entity_id {
        return Err(AssetsError::forbidden("asset_scope_mismatch"));
    }
    if asset.status != super::types::AssetStatus::Registered {
        return Err(AssetsError::forbidden(format!(
            "asset_not_registered:{}",
            asset.status.as_str()
        )));
    }
    let schedule = store::schedule_for_subject(tx, SubjectKind::Asset, asset.asset_id)
        .await?
        .ok_or_else(|| AssetsError::dependency("asset_schedule_missing"))?;

    let source_currency = CurrencyCode::parse(&asset.currency)
        .map_err(|e| AssetsError::invalid_currency(e.reason()))?;
    let cost = asset.cost.clone();
    let lines = vec![
        SourceLine {
            account_number: asset.asset_account.clone(),
            debit: cost.clone(),
            credit: "0".into(),
            dimension_set_id: None,
        },
        SourceLine {
            account_number: spec.clearing_account.clone(),
            debit: "0".into(),
            credit: cost.clone(),
            dimension_set_id: None,
        },
    ];
    let outcome = run_posting_set(
        tx,
        &inv,
        &PostingSet {
            source_kind: source_kind::ASSET_ACQUISITION,
            source_id: &asset.asset_id.to_string(),
            source_lines: &lines,
            accounting_date: &spec.accounting_date,
            description: &format!("acquire {}", asset.code),
            rate_version_id: spec.rate_version_id,
            only_books: None,
        },
        &source_currency,
    )
    .await?;

    // The register's acquisition link: each book's acquisition journal.
    let mut first_journal = None;
    for leg in &outcome.legs {
        store::insert_journal_link(
            tx,
            leg.journal_id,
            leg.book_id,
            entity_id,
            SubjectKind::Asset,
            asset.asset_id,
            LinkKind::Acquisition,
            None,
            Some(schedule.schedule_id),
            None,
            None,
            inv.command_id,
        )
        .await?;
        if first_journal.is_none() {
            first_journal = Some(leg.journal_id);
        }
    }
    let acq_journal = first_journal.ok_or_else(|| AssetsError::dependency("legs_empty"))?;
    store::capitalize_asset(tx, asset.asset_id, acq_journal, asset.row_version).await?;
    store::insert_event(
        tx,
        entity_id,
        SubjectKind::Asset,
        asset.asset_id,
        Some(schedule.schedule_id),
        EventKind::AssetCapitalized,
        inv.command_id,
        serde_json::json!({"journals": outcome.legs.len()}),
    )
    .await?;

    let journals: Vec<serde_json::Value> = outcome
        .legs
        .iter()
        .map(|o| {
            serde_json::json!({
                "book_id": o.book_id.to_string(),
                "journal_id": o.journal_id.to_string(),
                "event_id": o.event_id.to_string(),
                "fiscal_period_id": o.fiscal_period_id.to_string(),
            })
        })
        .collect();
    let mut effects = Vec::new();
    for (i, o) in outcome.legs.iter().enumerate() {
        effects.push(effect(
            super::types::effect_kind::BOOK_JOURNAL,
            format!("journal:{i}"),
            Some(o.book_id),
            "book_journals",
            Some(o.journal_id.to_string()),
        ));
        effects.push(effect(
            super::types::effect_kind::JOURNAL_LINK,
            format!("journal-link:{i}"),
            Some(o.book_id),
            "fa_journal_links",
            Some(o.journal_id.to_string()),
        ));
    }
    Ok(uow::succeeded(
        serde_json::json!({
            "asset_id": asset.asset_id.to_string(),
            "status": "CAPITALIZED",
            "journals": journals,
        }),
        vec![business_id("asset", asset.asset_id)],
        effects,
    ))
}

// ---------------------------------------------------------------------------
// assets.schedule.revise — the posted/unposted barrier
// ---------------------------------------------------------------------------

/// Replace the unposted tail under a new version (bound approval). Posted
/// history is never touched: only PENDING occurrences supersede.
pub async fn run_revise(
    tx: &DatabaseTransaction,
    inv: Invocation,
    spec: ReviseSpec,
) -> Result<HandlerOutcome, AssetsError> {
    let entity_id = entity(&inv);
    let schedule = store::lock_schedule(tx, spec.schedule_id)
        .await?
        .ok_or_else(|| AssetsError::not_found("fa_schedules", spec.schedule_id))?;
    if schedule.entity_id != entity_id {
        return Err(AssetsError::forbidden("schedule_scope_mismatch"));
    }
    if schedule.status != ScheduleStatus::Active {
        return Err(AssetsError::forbidden(format!(
            "schedule_not_active:{}",
            schedule.status.as_str()
        )));
    }
    if schedule.subject_kind == SubjectKind::Lease {
        // Lease modifications are specialist-reviewed fixtures — never a
        // generic revision path.
        return Err(AssetsError::feature_unavailable(
            "lease_revision_unimplemented",
        ));
    }
    let approval = verify_approval(tx, &inv, spec.approval_id, Some(schedule.row_version)).await?;

    let current = store::current_version(tx, schedule.schedule_id)
        .await?
        .ok_or_else(|| AssetsError::dependency("schedule_version_missing"))?;
    let current_spec = engine::decode_spec(&current.spec)?;

    // The first unposted boundary — the revision only ever re-forms the
    // tail; a caller's `effective_from` must equal the computed boundary
    // (the approved intent is exact, not approximate).
    let boundary = engine::first_unposted_start(tx, schedule.schedule_id, &current.effective_from)
        .await?
        .ok_or_else(|| AssetsError::forbidden("schedule_fully_posted"))?;
    if boundary != engine::first_of_month(&spec.effective_from) {
        return Err(AssetsError::forbidden(format!(
            "effective_from_mismatch:{}",
            boundary.to_db_string()
        )));
    }

    // New base: posted periods are locked; the unposted tail carries
    // (base_new − Σposted) where base_new follows the spec changes.
    let posted = engine::posted_total(tx, schedule.schedule_id).await?;
    let new_base = match schedule.subject_kind {
        SubjectKind::Asset => {
            let asset = store::lock_asset(tx, schedule.subject_id)
                .await?
                .ok_or_else(|| AssetsError::dependency("asset_missing"))?;
            let cost = engine::parse_amount(&asset.cost, "cost")?;
            let residual = match &spec.residual_value {
                Some(r) => engine::parse_amount(r, "residual_value")?,
                None => engine::parse_amount(&asset.residual_value, "residual_value")?,
            };
            if residual > cost {
                return Err(AssetsError::unbalanced("residual_over_cost"));
            }
            cost - residual
        }
        SubjectKind::Prepaid | SubjectKind::Accrual => match &spec.total_amount {
            Some(t) => engine::parse_amount(t, "total_amount")?,
            None => current_spec.base,
        },
        SubjectKind::Lease => {
            return Err(AssetsError::feature_unavailable(
                "lease_revision_unimplemented",
            ))
        }
    };
    let remaining_base = new_base - posted;
    if remaining_base.is_sign_negative() {
        return Err(AssetsError::unbalanced("revision_underposted"));
    }

    // Span: months from the boundary through the end of the current
    // version's last charge line, or `remaining_months` when given.
    let last_end = current_spec
        .charge_lines
        .last()
        .map(|l| l.period_start)
        .ok_or_else(|| AssetsError::dependency("charge_lines_empty"))?;
    let span = match spec.remaining_months {
        Some(m) if m > 0 => m as i64,
        Some(_) => return Err(AssetsError::unbalanced("remaining_months_bound")),
        None => {
            let a = boundary.naive();
            let b = last_end.naive();
            (b.year() - a.year()) as i64 * 12 + (b.month() as i64 - a.month() as i64) + 1
        }
    };
    if span <= 0 {
        return Err(AssetsError::unbalanced("span_bound"));
    }
    let debit = spec
        .debit_account
        .clone()
        .unwrap_or_else(|| current_spec.debit_account.clone());
    let credit = spec
        .credit_account
        .clone()
        .unwrap_or_else(|| current_spec.credit_account.clone());
    let lines = engine::straight_line_lines(&boundary, span, remaining_base, false)?;

    let new_version_no = schedule.current_version + 1;
    let new_version_id = subject_id(&inv, "fa_schedule_version");
    let new_spec = engine::build_spec(
        &current.method,
        &current_spec.currency,
        &debit,
        &credit,
        new_base,
        &lines,
        serde_json::json!({
            "revision_of": current.version,
            "reason": spec.reason,
        }),
    );
    let new_digest = engine::spec_digest(&new_spec);

    // Posted rows stay untouched — supersede only the unposted tail.
    let superseded = engine::supersede_unposted(tx, schedule.schedule_id).await?;
    let next_seq = {
        let row = tx
            .query_one(sea_orm::Statement::from_sql_and_values(
                sea_orm::DatabaseBackend::Postgres,
                "SELECT COALESCE(MAX(seq),0)::text AS s FROM fa_schedule_occurrences \
                 WHERE schedule_id = $1::uuid",
                [schedule.schedule_id.to_string().into()],
            ))
            .await
            .map_err(AssetsError::storage)?
            .ok_or_else(|| AssetsError::dependency("seq_missing"))?;
        let s: String = row.try_get("", "s").map_err(AssetsError::storage)?;
        s.parse::<i64>()
            .map_err(|_| AssetsError::retryable("seq_decode"))?
            + 1
    };
    store::insert_version(
        tx,
        new_version_id,
        schedule.schedule_id,
        entity_id,
        new_version_no,
        &boundary,
        &current.method,
        &new_spec,
        &new_digest,
        None,
        Some(spec.approval_id),
        inv.command_id,
        &principal(&inv),
    )
    .await?;
    let books = engine::required_books(tx, entity_id, &schedule.source_kind).await?;
    let cells = engine::materialize_grid(
        tx,
        entity_id,
        schedule.schedule_id,
        new_version_id,
        schedule.subject_id,
        &books,
        &new_spec,
        next_seq,
        inv.command_id,
    )
    .await?;
    store::advance_schedule(
        tx,
        schedule.schedule_id,
        schedule.row_version,
        Some(new_version_no),
        None,
    )
    .await?;
    store::insert_event(
        tx,
        entity_id,
        schedule.subject_kind,
        schedule.subject_id,
        Some(schedule.schedule_id),
        EventKind::ScheduleRevised,
        inv.command_id,
        serde_json::json!({
            "new_version": new_version_no,
            "effective_from": boundary.to_db_string(),
            "superseded": superseded,
        }),
    )
    .await?;
    consume_approval(tx, &inv, &approval).await?;

    let mut effects = vec![effect(
        super::types::effect_kind::SCHEDULE_VERSION,
        "schedule-version:0".into(),
        None,
        "fa_schedule_versions",
        Some(new_version_id.to_string()),
    )];
    for (i, c) in cells.iter().enumerate() {
        effects.push(effect(
            super::types::effect_kind::OCCURRENCE,
            format!("occurrence:{i}"),
            Some(c.book_id),
            "fa_schedule_occurrences",
            Some(c.occurrence_id.to_string()),
        ));
    }
    Ok(uow::succeeded(
        serde_json::json!({
            "schedule_id": schedule.schedule_id.to_string(),
            "new_version": new_version_no,
            "schedule_version_id": new_version_id.to_string(),
            "effective_from": boundary.to_db_string(),
            "superseded_count": superseded,
            "materialized_count": cells.len(),
        }),
        vec![
            business_id("schedule", schedule.schedule_id),
            business_id("schedule_version", new_version_id),
        ],
        effects,
    ))
}

// ---------------------------------------------------------------------------
// assets.occurrence.post / assets.occurrence.post_due
// ---------------------------------------------------------------------------

/// The subject id + kind for a schedule — needed to write journal links.
async fn schedule_subject(
    tx: &DatabaseTransaction,
    schedule_id: Uuid,
) -> Result<(SubjectKind, Uuid, String), AssetsError> {
    let row = store::lock_schedule(tx, schedule_id)
        .await?
        .ok_or_else(|| AssetsError::not_found("fa_schedules", schedule_id))?;
    Ok((row.subject_kind, row.subject_id, row.source_kind))
}

/// Post a single claimed PENDING occurrence into its own book.
#[allow(clippy::too_many_arguments)]
async fn post_one(
    tx: &DatabaseTransaction,
    inv: &Invocation,
    occurrence: &OccurrenceRow,
    schedule_id: Uuid,
    subject_kind: SubjectKind,
    subject_id: Uuid,
    source_kind: &str,
    rate_version_id: Option<Uuid>,
) -> Result<(Uuid, Uuid), AssetsError> {
    let version = store::get_version(tx, occurrence.schedule_version_id)
        .await?
        .ok_or_else(|| AssetsError::dependency("occurrence_version_missing"))?;
    let resolved = engine::decode_spec(&version.spec)?;
    let amount = engine::parse_amount(&occurrence.amount, "occurrence_amount")?;
    let lines = vec![
        SourceLine {
            account_number: resolved.debit_account.clone(),
            debit: occurrence.amount.clone(),
            credit: "0".into(),
            dimension_set_id: None,
        },
        SourceLine {
            account_number: resolved.credit_account.clone(),
            debit: "0".into(),
            credit: occurrence.amount.clone(),
            dimension_set_id: None,
        },
    ];
    let _ = amount;
    let source_currency = CurrencyCode::parse(&resolved.currency)
        .map_err(|e| AssetsError::invalid_currency(e.reason()))?;
    let outcome = run_posting_set(
        tx,
        inv,
        &PostingSet {
            source_kind,
            source_id: &occurrence.occurrence_id.to_string(),
            source_lines: &lines,
            accounting_date: &occurrence.accounting_date,
            description: &format!("{source_kind} {}", occurrence.occurrence_key),
            rate_version_id,
            only_books: Some(&[occurrence.book_id]),
        },
        &source_currency,
    )
    .await?;
    let leg = outcome
        .legs
        .first()
        .ok_or_else(|| AssetsError::dependency("leg_missing"))?;
    store::mark_posted(tx, occurrence.occurrence_id, leg.journal_id, inv.command_id).await?;
    store::insert_journal_link(
        tx,
        leg.journal_id,
        leg.book_id,
        inv.context.entity_id(),
        subject_kind,
        subject_id,
        LinkKind::Occurrence,
        Some(occurrence.occurrence_id),
        Some(schedule_id),
        Some(amount),
        None,
        inv.command_id,
    )
    .await?;
    Ok((leg.journal_id, leg.event_id))
}

/// `assets.occurrence.post` — claim one PENDING occurrence and post its
/// journal into its book. Replay of the same command key binds the
/// recorded receipt; a fresh key on a POSTED occurrence is FORBIDDEN.
pub async fn run_post_occurrence(
    tx: &DatabaseTransaction,
    inv: Invocation,
    spec: OccurrencePostSpec,
) -> Result<HandlerOutcome, AssetsError> {
    let entity_id = entity(&inv);
    let occurrence = store::lock_occurrence(tx, spec.occurrence_id)
        .await?
        .ok_or_else(|| AssetsError::not_found("fa_schedule_occurrences", spec.occurrence_id))?;
    if occurrence.entity_id != entity_id {
        return Err(AssetsError::forbidden("occurrence_scope_mismatch"));
    }
    if occurrence.kind != super::types::OccurrenceKind::Charge {
        return Err(AssetsError::forbidden("occurrence_not_charge"));
    }
    if occurrence.status != OccurrenceStatus::Pending {
        // A retry can never repost the same period — the live identity is
        // occupied (or historically discharged).
        return Err(AssetsError::forbidden("occurrence_not_pending"));
    }
    let (subject_kind, subject_id, source_kind) =
        schedule_subject(tx, occurrence.schedule_id).await?;
    let schedule = store::lock_schedule(tx, occurrence.schedule_id)
        .await?
        .ok_or_else(|| AssetsError::dependency("schedule_missing"))?;
    if schedule.status != ScheduleStatus::Active {
        return Err(AssetsError::forbidden(format!(
            "schedule_not_active:{}",
            schedule.status.as_str()
        )));
    }
    // ASSET occurrences post only after capitalization.
    if schedule.subject_kind == SubjectKind::Asset {
        let asset = store::lock_asset(tx, schedule.subject_id)
            .await?
            .ok_or_else(|| AssetsError::dependency("asset_missing"))?;
        if asset.status == super::types::AssetStatus::Registered {
            return Err(AssetsError::forbidden("asset_not_capitalized"));
        }
    }

    let (journal_id, event_id) = post_one(
        tx,
        &inv,
        &occurrence,
        schedule.schedule_id,
        subject_kind,
        subject_id,
        &source_kind,
        spec.rate_version_id,
    )
    .await?;
    maybe_complete(tx, entity_id, &schedule).await?;
    store::insert_event(
        tx,
        entity_id,
        subject_kind,
        subject_id,
        Some(schedule.schedule_id),
        EventKind::OccurrencePosted,
        inv.command_id,
        serde_json::json!({
            "occurrence_id": occurrence.occurrence_id.to_string(),
            "journal_id": journal_id.to_string(),
        }),
    )
    .await?;

    Ok(uow::succeeded(
        serde_json::json!({
            "occurrence_id": occurrence.occurrence_id.to_string(),
            "journal_id": journal_id.to_string(),
            "book_id": occurrence.book_id.to_string(),
            "fiscal_period_id": occurrence.fiscal_period_id.to_string(),
            "status": "POSTED",
        }),
        vec![
            business_id("occurrence", occurrence.occurrence_id),
            business_id("journal", journal_id),
        ],
        vec![
            effect(
                super::types::effect_kind::BOOK_JOURNAL,
                "journal:0".into(),
                Some(occurrence.book_id),
                "book_journals",
                Some(journal_id.to_string()),
            ),
            effect(
                super::types::effect_kind::OCCURRENCE,
                "occurrence:0".into(),
                Some(occurrence.book_id),
                "fa_schedule_occurrences",
                Some(occurrence.occurrence_id.to_string()),
            ),
            effect(
                super::types::effect_kind::LEDGER_EVENT,
                "ledger-event:0".into(),
                Some(occurrence.book_id),
                "events",
                Some(event_id.to_string()),
            ),
        ],
    ))
}

/// `assets.occurrence.post_due` — the idempotent sweep: every PENDING
/// occurrence of the schedule due on/before `through_date` posts once,
/// in `(accounting_date, book_id)` order.
pub async fn run_post_due(
    tx: &DatabaseTransaction,
    inv: Invocation,
    spec: PostDueSpec,
) -> Result<HandlerOutcome, AssetsError> {
    let entity_id = entity(&inv);
    let schedule = store::lock_schedule(tx, spec.schedule_id)
        .await?
        .ok_or_else(|| AssetsError::not_found("fa_schedules", spec.schedule_id))?;
    if schedule.entity_id != entity_id {
        return Err(AssetsError::forbidden("schedule_scope_mismatch"));
    }
    // The sweep is idempotent by definition: a COMPLETE or TERMINATED
    // schedule has nothing due — the honest answer is an empty outcome,
    // not a denial.
    if schedule.status != ScheduleStatus::Active {
        return Ok(uow::succeeded(
            serde_json::json!({
                "schedule_id": schedule.schedule_id.to_string(),
                "status": schedule.status.as_str(),
                "posted": 0,
                "journals": Vec::<serde_json::Value>::new(),
            }),
            vec![business_id("schedule", schedule.schedule_id)],
            vec![],
        ));
    }
    if schedule.subject_kind == SubjectKind::Asset {
        let asset = store::lock_asset(tx, schedule.subject_id)
            .await?
            .ok_or_else(|| AssetsError::dependency("asset_missing"))?;
        if asset.status == super::types::AssetStatus::Registered {
            return Err(AssetsError::forbidden("asset_not_capitalized"));
        }
    }
    let due = store::lock_due_occurrences(tx, schedule.schedule_id, &spec.through_date).await?;
    let mut posted = 0i64;
    let mut journals = Vec::with_capacity(due.len());
    for occurrence in &due {
        let (journal_id, _event_id) = post_one(
            tx,
            &inv,
            occurrence,
            schedule.schedule_id,
            schedule.subject_kind,
            schedule.subject_id,
            &schedule.source_kind,
            spec.rate_version_id,
        )
        .await?;
        store::insert_event(
            tx,
            entity_id,
            schedule.subject_kind,
            schedule.subject_id,
            Some(schedule.schedule_id),
            EventKind::OccurrencePosted,
            inv.command_id,
            serde_json::json!({
                "occurrence_id": occurrence.occurrence_id.to_string(),
                "journal_id": journal_id.to_string(),
            }),
        )
        .await?;
        journals.push(serde_json::json!({
            "occurrence_id": occurrence.occurrence_id.to_string(),
            "journal_id": journal_id.to_string(),
            "book_id": occurrence.book_id.to_string(),
            "fiscal_period_id": occurrence.fiscal_period_id.to_string(),
            "accounting_date": occurrence.accounting_date.to_db_string(),
            "amount": occurrence.amount,
        }));
        posted += 1;
    }
    maybe_complete(tx, entity_id, &schedule).await?;

    let mut effects = Vec::with_capacity(journals.len());
    for (i, o) in journals.iter().enumerate() {
        let jid = o["journal_id"].as_str().unwrap_or("");
        let bid = o["book_id"].as_str().and_then(|s| Uuid::parse_str(s).ok());
        effects.push(effect(
            super::types::effect_kind::BOOK_JOURNAL,
            format!("journal:{i}"),
            bid,
            "book_journals",
            Some(jid.to_string()),
        ));
    }
    Ok(uow::succeeded(
        serde_json::json!({
            "schedule_id": schedule.schedule_id.to_string(),
            "through_date": spec.through_date.to_db_string(),
            "posted": posted,
            "journals": journals,
        }),
        vec![business_id("schedule", schedule.schedule_id)],
        effects,
    ))
}

/// Flip the schedule to COMPLETE when no PENDING charges remain — the
/// subject stays put; the schedule is discharged.
async fn maybe_complete(
    tx: &DatabaseTransaction,
    _entity_id: Uuid,
    schedule: &ScheduleRow,
) -> Result<(), AssetsError> {
    if engine::pending_charge_count(tx, schedule.schedule_id).await? == 0 {
        store::advance_schedule(
            tx,
            schedule.schedule_id,
            schedule.row_version,
            None,
            Some(ScheduleStatus::Complete),
        )
        .await?;
        // Deferral subjects mirror the schedule state.
        match schedule.subject_kind {
            SubjectKind::Prepaid | SubjectKind::Accrual => {
                let deferral = store::lock_deferral(tx, schedule.subject_id)
                    .await?
                    .ok_or_else(|| AssetsError::dependency("deferral_missing"))?;
                if deferral.status == DeferralStatus::Active {
                    store::deferral_transition(
                        tx,
                        deferral.deferral_id,
                        DeferralStatus::Complete,
                        deferral.row_version,
                        None,
                    )
                    .await?;
                }
            }
            _ => {}
        }
        store::insert_event(
            tx,
            _entity_id,
            schedule.subject_kind,
            schedule.subject_id,
            Some(schedule.schedule_id),
            EventKind::ScheduleClosed,
            Uuid::nil(), // completion is a transition, not a new command
            serde_json::json!({"to": "COMPLETE"}),
        )
        .await?;
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// assets.asset.impair / assets.asset.dispose
// ---------------------------------------------------------------------------

/// `assets.asset.impair` — an approved impairment: DR loss / CR
/// accumulated depreciation, never touching posted occurrences.
pub async fn run_impair(
    tx: &DatabaseTransaction,
    inv: Invocation,
    spec: ImpairSpec,
) -> Result<HandlerOutcome, AssetsError> {
    let entity_id = entity(&inv);
    let asset = store::lock_asset(tx, spec.asset_id)
        .await?
        .ok_or_else(|| AssetsError::not_found("fa_assets", spec.asset_id))?;
    if asset.entity_id != entity_id {
        return Err(AssetsError::forbidden("asset_scope_mismatch"));
    }
    if asset.status != super::types::AssetStatus::Capitalized {
        return Err(AssetsError::forbidden("asset_not_capitalized"));
    }
    let amount = engine::parse_amount(&spec.amount, "impairment_amount")?;
    if amount.is_zero() {
        return Err(AssetsError::unbalanced("impairment_zero"));
    }
    let approval = verify_approval(tx, &inv, spec.approval_id, Some(asset.row_version)).await?;

    let source_currency = CurrencyCode::parse(&asset.currency)
        .map_err(|e| AssetsError::invalid_currency(e.reason()))?;
    let schedule = store::schedule_for_subject(tx, SubjectKind::Asset, asset.asset_id)
        .await?
        .ok_or_else(|| AssetsError::dependency("schedule_missing"))?;
    let lines = vec![
        SourceLine {
            account_number: spec.loss_account.clone(),
            debit: crate::render::format_money(&amount),
            credit: "0".into(),
            dimension_set_id: None,
        },
        SourceLine {
            account_number: asset.acc_dep_account.clone(),
            debit: "0".into(),
            credit: crate::render::format_money(&amount),
            dimension_set_id: None,
        },
    ];
    let outcome = run_posting_set(
        tx,
        &inv,
        &PostingSet {
            source_kind: source_kind::IMPAIRMENT,
            source_id: &asset.asset_id.to_string(),
            source_lines: &lines,
            accounting_date: &spec.accounting_date,
            description: &format!("impair {}", asset.code),
            rate_version_id: spec.rate_version_id,
            only_books: None,
        },
        &source_currency,
    )
    .await?;
    for leg in &outcome.legs {
        store::insert_journal_link(
            tx,
            leg.journal_id,
            leg.book_id,
            entity_id,
            SubjectKind::Asset,
            asset.asset_id,
            LinkKind::Impairment,
            None,
            Some(schedule.schedule_id),
            Some(amount),
            None,
            inv.command_id,
        )
        .await?;
    }
    store::insert_event(
        tx,
        entity_id,
        SubjectKind::Asset,
        asset.asset_id,
        Some(schedule.schedule_id),
        EventKind::AssetImpaired,
        inv.command_id,
        serde_json::json!({
            "amount": crate::render::format_money(&amount),
            "journals": outcome.legs.len(),
        }),
    )
    .await?;
    consume_approval(tx, &inv, &approval).await?;

    let journals: Vec<serde_json::Value> = outcome
        .legs
        .iter()
        .map(|o| {
            serde_json::json!({
                "book_id": o.book_id.to_string(),
                "journal_id": o.journal_id.to_string(),
                "event_id": o.event_id.to_string(),
            })
        })
        .collect();
    let mut effects = Vec::new();
    for (i, o) in outcome.legs.iter().enumerate() {
        effects.push(effect(
            super::types::effect_kind::BOOK_JOURNAL,
            format!("journal:{i}"),
            Some(o.book_id),
            "book_journals",
            Some(o.journal_id.to_string()),
        ));
    }
    Ok(uow::succeeded(
        serde_json::json!({
            "asset_id": asset.asset_id.to_string(),
            "amount": crate::render::format_money(&amount),
            "journals": journals,
        }),
        vec![business_id("asset", asset.asset_id)],
        effects,
    ))
}

/// `assets.asset.dispose` — the approved unwind: acc-dep + proceeds +
/// gain/loss vs cost; the asset flips DISPOSED, the schedule terminates,
/// unposted occurrences supersede, and the disposal journal links back to
/// each book's acquisition journal.
pub async fn run_dispose(
    tx: &DatabaseTransaction,
    inv: Invocation,
    spec: DisposeSpec,
) -> Result<HandlerOutcome, AssetsError> {
    let entity_id = entity(&inv);
    let asset = store::lock_asset(tx, spec.asset_id)
        .await?
        .ok_or_else(|| AssetsError::not_found("fa_assets", spec.asset_id))?;
    if asset.entity_id != entity_id {
        return Err(AssetsError::forbidden("asset_scope_mismatch"));
    }
    if asset.status != super::types::AssetStatus::Capitalized {
        return Err(AssetsError::forbidden("asset_not_capitalized"));
    }
    let schedule = store::schedule_for_subject(tx, SubjectKind::Asset, asset.asset_id)
        .await?
        .ok_or_else(|| AssetsError::dependency("schedule_missing"))?;
    let schedule = store::lock_schedule(tx, schedule.schedule_id)
        .await?
        .ok_or_else(|| AssetsError::dependency("schedule_missing"))?;
    let approval = verify_approval(tx, &inv, spec.approval_id, Some(asset.row_version)).await?;

    let source_currency = CurrencyCode::parse(&asset.currency)
        .map_err(|e| AssetsError::invalid_currency(e.reason()))?;
    let cost = engine::parse_amount(&asset.cost, "cost")?;
    let accumulated = store::asset_accumulated(tx, asset.asset_id).await?;
    let nbv = cost - accumulated;
    let proceeds = engine::parse_amount(&spec.proceeds, "proceeds")?;
    let loss = (nbv - proceeds).max(rust_decimal::Decimal::ZERO);
    let gain = (proceeds - nbv).max(rust_decimal::Decimal::ZERO);

    let mut lines = Vec::new();
    if !accumulated.is_zero() {
        lines.push(SourceLine {
            account_number: asset.acc_dep_account.clone(),
            debit: crate::render::format_money(&accumulated),
            credit: "0".into(),
            dimension_set_id: None,
        });
    }
    if !proceeds.is_zero() {
        lines.push(SourceLine {
            account_number: spec.proceeds_account.clone(),
            debit: crate::render::format_money(&proceeds),
            credit: "0".into(),
            dimension_set_id: None,
        });
    }
    if !loss.is_zero() {
        lines.push(SourceLine {
            account_number: spec.gain_loss_account.clone(),
            debit: crate::render::format_money(&loss),
            credit: "0".into(),
            dimension_set_id: None,
        });
    }
    lines.push(SourceLine {
        account_number: asset.asset_account.clone(),
        debit: "0".into(),
        credit: crate::render::format_money(&cost),
        dimension_set_id: None,
    });
    if !gain.is_zero() {
        lines.push(SourceLine {
            account_number: spec.gain_loss_account.clone(),
            debit: "0".into(),
            credit: crate::render::format_money(&gain),
            dimension_set_id: None,
        });
    }
    let outcome = run_posting_set(
        tx,
        &inv,
        &PostingSet {
            source_kind: source_kind::DISPOSAL,
            source_id: &asset.asset_id.to_string(),
            source_lines: &lines,
            accounting_date: &spec.disposal_date,
            description: &format!("dispose {}", asset.code),
            rate_version_id: spec.rate_version_id,
            only_books: None,
        },
        &source_currency,
    )
    .await?;

    // Per-book acquisition journal the disposal reverses.
    for leg in &outcome.legs {
        let acq: Option<String> = tx
            .query_one(sea_orm::Statement::from_sql_and_values(
                sea_orm::DatabaseBackend::Postgres,
                "SELECT journal_id::text AS j FROM fa_journal_links \
                 WHERE subject_id = $1::uuid AND link_kind = 'ACQUISITION' \
                 AND book_id = $2::uuid",
                [
                    asset.asset_id.to_string().into(),
                    leg.book_id.to_string().into(),
                ],
            ))
            .await
            .map_err(AssetsError::storage)?
            .and_then(|r| r.try_get::<String>("", "j").ok());
        store::insert_journal_link(
            tx,
            leg.journal_id,
            leg.book_id,
            entity_id,
            SubjectKind::Asset,
            asset.asset_id,
            LinkKind::Disposal,
            None,
            Some(schedule.schedule_id),
            Some(nbv),
            acq.as_deref().and_then(|s| Uuid::parse_str(s).ok()),
            inv.command_id,
        )
        .await?;
    }
    // The schedule terminates: unposted occurrences supersede (posted
    // history stands); the subject flips DISPOSED.
    engine::supersede_unposted(tx, schedule.schedule_id).await?;
    store::advance_schedule(
        tx,
        schedule.schedule_id,
        schedule.row_version,
        None,
        Some(ScheduleStatus::Terminated),
    )
    .await?;
    store::dispose_asset(tx, asset.asset_id, asset.row_version).await?;
    store::insert_event(
        tx,
        entity_id,
        SubjectKind::Asset,
        asset.asset_id,
        Some(schedule.schedule_id),
        EventKind::AssetDisposed,
        inv.command_id,
        serde_json::json!({
            "proceeds": crate::render::format_money(&proceeds),
            "nbv": crate::render::format_money(&nbv),
            "gain": crate::render::format_money(&gain),
            "loss": crate::render::format_money(&loss),
        }),
    )
    .await?;
    consume_approval(tx, &inv, &approval).await?;

    let journals: Vec<serde_json::Value> = outcome
        .legs
        .iter()
        .map(|o| {
            serde_json::json!({
                "book_id": o.book_id.to_string(),
                "journal_id": o.journal_id.to_string(),
                "event_id": o.event_id.to_string(),
            })
        })
        .collect();
    let mut effects = Vec::new();
    for (i, o) in outcome.legs.iter().enumerate() {
        effects.push(effect(
            super::types::effect_kind::BOOK_JOURNAL,
            format!("journal:{i}"),
            Some(o.book_id),
            "book_journals",
            Some(o.journal_id.to_string()),
        ));
    }
    Ok(uow::succeeded(
        serde_json::json!({
            "asset_id": asset.asset_id.to_string(),
            "status": "DISPOSED",
            "nbv": crate::render::format_money(&nbv),
            "journals": journals,
        }),
        vec![business_id("asset", asset.asset_id)],
        effects,
    ))
}

// ---------------------------------------------------------------------------
// assets.deferral.register / assets.deferral.settle
// ---------------------------------------------------------------------------

/// `assets.deferral.register` — a prepaid/accrual contract + its schedule.
pub async fn run_register_deferral(
    tx: &DatabaseTransaction,
    inv: Invocation,
    spec: DeferralSpec,
) -> Result<HandlerOutcome, AssetsError> {
    let entity_id = entity(&inv);
    let kind = DeferralKind::parse(&spec.kind)
        .ok_or_else(|| AssetsError::forbidden(format!("deferral_kind_bound:{}", spec.kind)))?;
    if spec.code.trim().is_empty() || spec.code.len() > 64 {
        return Err(AssetsError::forbidden("deferral_code_bound"));
    }
    CurrencyCode::parse(&spec.currency).map_err(|e| AssetsError::invalid_currency(e.reason()))?;
    engine::require_method(&spec.allocation_basis)?;
    let total = engine::parse_amount(&spec.total_amount, "total_amount")?;
    if total.is_zero() {
        return Err(AssetsError::unbalanced("total_zero"));
    }
    if spec.period_months <= 0 {
        return Err(AssetsError::unbalanced("period_months_bound"));
    }
    if spec.source_kind.trim().is_empty() || spec.source_id.trim().is_empty() {
        return Err(AssetsError::forbidden("deferral_source_bound"));
    }

    let deferral_id = subject_id(&inv, "fa_deferral");
    let schedule_id = subject_id(&inv, "fa_schedule");
    let version_id = subject_id(&inv, "fa_schedule_version");
    let start_month = engine::first_of_month(&spec.start_date);
    let prorate = spec.start_date.naive() > start_month.naive();
    let lines =
        engine::straight_line_lines(&spec.start_date, spec.period_months as i64, total, prorate)?;
    let spec_json = engine::build_spec(
        &spec.allocation_basis,
        &spec.currency,
        &spec.expense_account,
        &spec.balance_account,
        total,
        &lines,
        serde_json::json!({
            "deferral_kind": kind.as_str(),
            "source_kind": spec.source_kind,
            "source_id": spec.source_id,
        }),
    );
    let digest_s = engine::spec_digest(&spec_json);

    store::insert_deferral(
        tx,
        deferral_id,
        entity_id,
        &spec,
        inv.command_id,
        &principal(&inv),
    )
    .await?;
    store::insert_schedule(
        tx,
        schedule_id,
        entity_id,
        kind.subject(),
        deferral_id,
        kind.subject().schedule_source_kind(),
        inv.command_id,
        &principal(&inv),
    )
    .await?;
    store::insert_version(
        tx,
        version_id,
        schedule_id,
        entity_id,
        1,
        &start_month,
        &spec.allocation_basis,
        &spec_json,
        &digest_s,
        None,
        None,
        inv.command_id,
        &principal(&inv),
    )
    .await?;
    let books =
        engine::required_books(tx, entity_id, kind.subject().schedule_source_kind()).await?;
    let cells = engine::materialize_grid(
        tx,
        entity_id,
        schedule_id,
        version_id,
        deferral_id,
        &books,
        &spec_json,
        1,
        inv.command_id,
    )
    .await?;
    store::insert_event(
        tx,
        entity_id,
        kind.subject(),
        deferral_id,
        Some(schedule_id),
        EventKind::DeferralRegistered,
        inv.command_id,
        serde_json::json!({
            "kind": kind.as_str(),
            "total": crate::render::format_money(&total),
        }),
    )
    .await?;

    let mut effects = vec![
        effect(
            super::types::effect_kind::DEFERRAL,
            "deferral:0".into(),
            None,
            "fa_deferrals",
            Some(deferral_id.to_string()),
        ),
        effect(
            super::types::effect_kind::SCHEDULE,
            "schedule:0".into(),
            None,
            "fa_schedules",
            Some(schedule_id.to_string()),
        ),
        effect(
            super::types::effect_kind::SCHEDULE_VERSION,
            "schedule-version:0".into(),
            None,
            "fa_schedule_versions",
            Some(version_id.to_string()),
        ),
    ];
    for (i, c) in cells.iter().enumerate() {
        effects.push(effect(
            super::types::effect_kind::OCCURRENCE,
            format!("occurrence:{i}"),
            Some(c.book_id),
            "fa_schedule_occurrences",
            Some(c.occurrence_id.to_string()),
        ));
    }
    Ok(uow::succeeded(
        serde_json::json!({
            "deferral_id": deferral_id.to_string(),
            "kind": kind.as_str(),
            "schedule_id": schedule_id.to_string(),
            "schedule_version_id": version_id.to_string(),
            "status": "ACTIVE",
            "occurrences_materialized": cells.len(),
        }),
        vec![
            business_id("deferral", deferral_id),
            business_id("schedule", schedule_id),
        ],
        effects,
    ))
}

/// `assets.deferral.settle` — an approved settlement: the accrual's
/// accrued balance (or the prepaid's unamortized balance) releases under a
/// REVERSAL occurrence; pending periods supersede; the deferral settles.
pub async fn run_settle(
    tx: &DatabaseTransaction,
    inv: Invocation,
    spec: SettleSpec,
) -> Result<HandlerOutcome, AssetsError> {
    let entity_id = entity(&inv);
    let deferral = store::lock_deferral(tx, spec.deferral_id)
        .await?
        .ok_or_else(|| AssetsError::not_found("fa_deferrals", spec.deferral_id))?;
    if deferral.entity_id != entity_id {
        return Err(AssetsError::forbidden("deferral_scope_mismatch"));
    }
    if deferral.status != DeferralStatus::Active {
        return Err(AssetsError::forbidden(format!(
            "deferral_not_active:{}",
            deferral.status.as_str()
        )));
    }
    let schedule = store::schedule_for_subject(tx, deferral.kind.subject(), deferral.deferral_id)
        .await?
        .ok_or_else(|| AssetsError::dependency("schedule_missing"))?;
    let schedule = store::lock_schedule(tx, schedule.schedule_id)
        .await?
        .ok_or_else(|| AssetsError::dependency("schedule_missing"))?;
    let approval = verify_approval(tx, &inv, spec.approval_id, Some(deferral.row_version)).await?;

    let source_currency = CurrencyCode::parse(&deferral.currency)
        .map_err(|e| AssetsError::invalid_currency(e.reason()))?;
    let posted = engine::posted_total(tx, schedule.schedule_id).await?;
    let total = engine::parse_amount(&deferral.total_amount, "total_amount")?;
    // The reversal amount: accruals release what they accrued; prepaids
    // write off what they haven't yet amortized.
    let amount = match deferral.kind {
        DeferralKind::Accrual => posted,
        DeferralKind::Prepaid => total - posted,
    };
    if amount.is_zero() {
        return Err(AssetsError::unbalanced("settlement_zero"));
    }
    let lines = match deferral.kind {
        // DR accrued liability (release) / CR contra (clearing → real AP).
        DeferralKind::Accrual => vec![
            SourceLine {
                account_number: deferral.balance_account.clone(),
                debit: crate::render::format_money(&amount),
                credit: "0".into(),
                dimension_set_id: None,
            },
            SourceLine {
                account_number: spec.contra_account.clone(),
                debit: "0".into(),
                credit: crate::render::format_money(&amount),
                dimension_set_id: None,
            },
        ],
        // DR expense (unamortized) / CR prepaid asset (release).
        DeferralKind::Prepaid => vec![
            SourceLine {
                account_number: deferral.expense_account.clone(),
                debit: crate::render::format_money(&amount),
                credit: "0".into(),
                dimension_set_id: None,
            },
            SourceLine {
                account_number: deferral.balance_account.clone(),
                debit: "0".into(),
                credit: crate::render::format_money(&amount),
                dimension_set_id: None,
            },
        ],
    };
    let outcome = run_posting_set(
        tx,
        &inv,
        &PostingSet {
            source_kind: source_kind::SETTLEMENT,
            source_id: &deferral.deferral_id.to_string(),
            source_lines: &lines,
            accounting_date: &spec.accounting_date,
            description: &format!("settle {} {}", deferral.kind.as_str(), deferral.code),
            rate_version_id: spec.rate_version_id,
            only_books: None,
        },
        &source_currency,
    )
    .await?;

    let version = store::current_version(tx, schedule.schedule_id)
        .await?
        .ok_or_else(|| AssetsError::dependency("schedule_version_missing"))?;
    let mut reversal_ids = Vec::with_capacity(outcome.legs.len());
    for leg in &outcome.legs {
        // Each book's reversal occurrence records its own settlement journal.
        let covering = context::period_guard_for(tx, &[leg.book_id], &spec.accounting_date).await?;
        let period = crate::finance::books::store::evaluate_covering(
            &covering,
            leg.book_id,
            &spec.accounting_date,
        )
        .map_err(AssetsError::from)?;
        let reversal_id = store::insert_reversal(
            tx,
            schedule.schedule_id,
            version.schedule_version_id,
            entity_id,
            deferral.deferral_id,
            leg.book_id,
            period.id,
            // seq sits beyond the charge grid.
            900_000 + outcome.legs.len() as i64,
            &spec.accounting_date,
            amount,
            leg.journal_id,
            inv.command_id,
        )
        .await?;
        reversal_ids.push(reversal_id.to_string());
        store::insert_journal_link(
            tx,
            leg.journal_id,
            leg.book_id,
            entity_id,
            deferral.kind.subject(),
            deferral.deferral_id,
            LinkKind::Settlement,
            Some(reversal_id),
            Some(schedule.schedule_id),
            Some(amount),
            None,
            inv.command_id,
        )
        .await?;
    }
    // Posted charges flip REVERSED; pending tail supersedes.
    store::mark_charges_reversed(tx, schedule.schedule_id).await?;
    engine::supersede_unposted(tx, schedule.schedule_id).await?;
    store::advance_schedule(
        tx,
        schedule.schedule_id,
        schedule.row_version,
        None,
        Some(ScheduleStatus::Terminated),
    )
    .await?;
    let first_journal = outcome
        .legs
        .first()
        .map(|l| l.journal_id)
        .ok_or_else(|| AssetsError::dependency("legs_empty"))?;
    store::deferral_transition(
        tx,
        deferral.deferral_id,
        DeferralStatus::Settled,
        deferral.row_version,
        Some(first_journal),
    )
    .await?;
    store::insert_event(
        tx,
        entity_id,
        deferral.kind.subject(),
        deferral.deferral_id,
        Some(schedule.schedule_id),
        EventKind::DeferralSettled,
        inv.command_id,
        serde_json::json!({
            "amount": crate::render::format_money(&amount),
            "reason": spec.reason,
        }),
    )
    .await?;
    consume_approval(tx, &inv, &approval).await?;

    let journals: Vec<serde_json::Value> = outcome
        .legs
        .iter()
        .map(|o| {
            serde_json::json!({
                "book_id": o.book_id.to_string(),
                "journal_id": o.journal_id.to_string(),
                "event_id": o.event_id.to_string(),
            })
        })
        .collect();
    let mut effects = Vec::new();
    for (i, o) in outcome.legs.iter().enumerate() {
        effects.push(effect(
            super::types::effect_kind::BOOK_JOURNAL,
            format!("journal:{i}"),
            Some(o.book_id),
            "book_journals",
            Some(o.journal_id.to_string()),
        ));
    }
    Ok(uow::succeeded(
        serde_json::json!({
            "deferral_id": deferral.deferral_id.to_string(),
            "status": "SETTLED",
            "amount": crate::render::format_money(&amount),
            "reversal_occurrences": reversal_ids,
            "journals": journals,
        }),
        vec![business_id("deferral", deferral.deferral_id)],
        effects,
    ))
}

// ---------------------------------------------------------------------------
// assets.lease.profile.* / assets.lease.register / assets.lease.activate
// ---------------------------------------------------------------------------

/// `assets.lease.profile.create` — profiles are born DISABLED; they
/// cannot produce postings until enabled under a bound review + approval.
pub async fn run_create_profile(
    tx: &DatabaseTransaction,
    inv: Invocation,
    spec: LeaseProfileSpec,
) -> Result<HandlerOutcome, AssetsError> {
    let entity_id = entity(&inv);
    if spec.code.trim().is_empty() || spec.code.len() > 64 {
        return Err(AssetsError::forbidden("profile_code_bound"));
    }
    if spec.adapter.trim().is_empty() || spec.adapter.len() > 32 {
        return Err(AssetsError::forbidden("adapter_bound"));
    }
    if !spec.capabilities.is_object() {
        return Err(AssetsError::forbidden("capabilities_bound"));
    }
    let profile_id = subject_id(&inv, "fa_lease_profile");
    store::insert_profile(
        tx,
        profile_id,
        entity_id,
        &spec,
        inv.command_id,
        &principal(&inv),
    )
    .await?;
    store::insert_event(
        tx,
        entity_id,
        SubjectKind::Lease,
        profile_id,
        None,
        EventKind::ProfileCreated,
        inv.command_id,
        serde_json::json!({"code": spec.code, "adapter": spec.adapter}),
    )
    .await?;
    Ok(uow::succeeded(
        serde_json::json!({
            "profile_id": profile_id.to_string(),
            "status": "DISABLED",
        }),
        vec![business_id("lease_profile", profile_id)],
        vec![effect(
            super::types::effect_kind::LEASE_PROFILE,
            "profile:0".into(),
            None,
            "fa_lease_profiles",
            Some(profile_id.to_string()),
        )],
    ))
}

/// `assets.lease.profile.enable` — the gate: bound approval + the
/// specialist-review fixture binding + an adapter that exists in code.
/// Unimplemented adapters can never be approved into existence.
pub async fn run_enable_profile(
    tx: &DatabaseTransaction,
    inv: Invocation,
    spec: LeaseProfileEnableSpec,
) -> Result<HandlerOutcome, AssetsError> {
    let entity_id = entity(&inv);
    if spec.review_digest.len() != 64 || !spec.review_digest.chars().all(|c| c.is_ascii_hexdigit())
    {
        return Err(AssetsError::unbalanced("review_digest_bound"));
    }
    if spec.review_evidence_ref.trim().is_empty() || spec.review_evidence_ref.len() > 255 {
        return Err(AssetsError::forbidden("review_evidence_bound"));
    }
    let profile = store::lock_profile(tx, spec.profile_id)
        .await?
        .ok_or_else(|| AssetsError::not_found("fa_lease_profiles", spec.profile_id))?;
    if profile.entity_id != entity_id {
        return Err(AssetsError::forbidden("profile_scope_mismatch"));
    }
    let approval = verify_approval(tx, &inv, spec.approval_id, Some(profile.row_version)).await?;
    if profile.status != ProfileStatus::Disabled {
        return Err(AssetsError::forbidden(format!(
            "profile_not_disabled:{}",
            profile.status.as_str()
        )));
    }
    // The gate: the profile's adapter must exist in code — an approval
    // never conjures an implementation.
    if profile.adapter != super::types::adapter::STRAIGHTLINE {
        return Err(AssetsError::feature_unavailable(format!(
            "adapter_not_implemented:{}",
            profile.adapter
        )));
    }
    store::enable_profile(
        tx,
        profile.profile_id,
        profile.row_version,
        &spec.review_evidence_ref,
        &spec.review_digest,
        spec.approval_id,
        inv.command_id,
    )
    .await?;
    store::insert_event(
        tx,
        entity_id,
        SubjectKind::Lease,
        profile.profile_id,
        None,
        EventKind::ProfileEnabled,
        inv.command_id,
        serde_json::json!({
            "adapter": profile.adapter,
            "review_evidence_ref": spec.review_evidence_ref,
        }),
    )
    .await?;
    consume_approval(tx, &inv, &approval).await?;
    Ok(uow::succeeded(
        serde_json::json!({
            "profile_id": profile.profile_id.to_string(),
            "status": "ENABLED",
        }),
        vec![business_id("lease_profile", profile.profile_id)],
        vec![effect(
            super::types::effect_kind::LEASE_PROFILE,
            "profile:0".into(),
            None,
            "fa_lease_profiles",
            Some(profile.profile_id.to_string()),
        )],
    ))
}

/// `assets.lease.register` — contract/cashflow facts only; no schedule
/// until activation through an enabled profile.
pub async fn run_register_lease(
    tx: &DatabaseTransaction,
    inv: Invocation,
    spec: LeaseSpec,
) -> Result<HandlerOutcome, AssetsError> {
    let entity_id = entity(&inv);
    if spec.code.trim().is_empty() || spec.code.len() > 64 {
        return Err(AssetsError::forbidden("lease_code_bound"));
    }
    CurrencyCode::parse(&spec.currency).map_err(|e| AssetsError::invalid_currency(e.reason()))?;
    let payment = engine::parse_amount(&spec.payment_amount, "payment_amount")?;
    if payment.is_zero() {
        return Err(AssetsError::unbalanced("payment_zero"));
    }
    if spec.term_months <= 0 || spec.payment_frequency_months <= 0 {
        return Err(AssetsError::unbalanced("lease_term_bound"));
    }
    if !spec.features.is_object() {
        return Err(AssetsError::forbidden("lease_features_bound"));
    }
    if let Some(profile_id) = spec.profile_id {
        let profile = store::get_profile(tx, profile_id)
            .await?
            .ok_or_else(|| AssetsError::not_found("fa_lease_profiles", profile_id))?;
        if profile.entity_id != entity_id {
            return Err(AssetsError::forbidden("profile_scope_mismatch"));
        }
    }
    let lease_id = subject_id(&inv, "fa_lease");
    store::insert_lease(
        tx,
        lease_id,
        entity_id,
        &spec,
        inv.command_id,
        &principal(&inv),
    )
    .await?;
    store::insert_event(
        tx,
        entity_id,
        SubjectKind::Lease,
        lease_id,
        None,
        EventKind::LeaseRegistered,
        inv.command_id,
        serde_json::json!({"code": spec.code, "lessor": spec.lessor}),
    )
    .await?;
    Ok(uow::succeeded(
        serde_json::json!({
            "lease_id": lease_id.to_string(),
            "status": "REGISTERED",
        }),
        vec![business_id("lease", lease_id)],
        vec![effect(
            super::types::effect_kind::LEASE,
            "lease:0".into(),
            None,
            "fa_leases",
            Some(lease_id.to_string()),
        )],
    ))
}

/// `assets.lease.activate` — the lease's schedule materializes through
/// its profile's adapter. A DISABLED (unreviewed) profile reports
/// FEATURE_UNAVAILABLE — never a generic amortization.
pub async fn run_activate_lease(
    tx: &DatabaseTransaction,
    inv: Invocation,
    spec: LeaseActivateSpec,
) -> Result<HandlerOutcome, AssetsError> {
    let entity_id = entity(&inv);
    let lease = store::lock_lease(tx, spec.lease_id)
        .await?
        .ok_or_else(|| AssetsError::not_found("fa_leases", spec.lease_id))?;
    if lease.entity_id != entity_id {
        return Err(AssetsError::forbidden("lease_scope_mismatch"));
    }
    if lease.status != super::types::LeaseStatus::Registered {
        return Err(AssetsError::forbidden(format!(
            "lease_not_registered:{}",
            lease.status.as_str()
        )));
    }
    let profile_id = lease
        .profile_id
        .ok_or_else(|| AssetsError::forbidden("lease_profile_missing"))?;
    let profile = store::lock_profile(tx, profile_id)
        .await?
        .ok_or_else(|| AssetsError::dependency("lease_profile_missing"))?;
    // The gate — an unreviewed profile never produces postings.
    if profile.status != ProfileStatus::Enabled {
        return Err(AssetsError::feature_unavailable("lease_profile_disabled"));
    }
    // Feature coverage: every feature flag the contract exercises must be
    // inside the profile's reviewed capability set.
    if let serde_json::Value::Object(features) = &lease.features {
        for (k, v) in features {
            if v.as_bool() == Some(true) {
                let covered = profile
                    .capabilities
                    .get(k)
                    .and_then(|c| c.as_bool())
                    .unwrap_or(false);
                if !covered {
                    return Err(AssetsError::feature_unavailable(format!(
                        "lease_feature_uncovered:{k}"
                    )));
                }
            }
        }
    }
    let lines = match profile.adapter.as_str() {
        super::types::adapter::STRAIGHTLINE => engine::lease_straightline_lines(
            &lease.commencement_date,
            lease.term_months as i64,
            engine::parse_amount(&lease.payment_amount, "payment_amount")?,
            lease.payment_frequency_months as i64,
        )?,
        other => {
            return Err(AssetsError::feature_unavailable(format!(
                "adapter_not_implemented:{other}"
            )))
        }
    };
    let total = engine::parse_amount(&lease.payment_amount, "payment_amount")?
        * rust_decimal::Decimal::from(lease.term_months / lease.payment_frequency_months);
    let spec_json = engine::build_spec(
        &profile.adapter,
        &lease.currency,
        &lease.expense_account,
        &lease.liability_account,
        total,
        &lines,
        serde_json::json!({
            "lease_adapter": profile.adapter,
            "profile_id": profile.profile_id.to_string(),
        }),
    );
    let digest_s = engine::spec_digest(&spec_json);

    let schedule_id = subject_id(&inv, "fa_schedule");
    let version_id = subject_id(&inv, "fa_schedule_version");
    store::insert_schedule(
        tx,
        schedule_id,
        entity_id,
        SubjectKind::Lease,
        lease.lease_id,
        source_kind::LEASE,
        inv.command_id,
        &principal(&inv),
    )
    .await?;
    store::insert_version(
        tx,
        version_id,
        schedule_id,
        entity_id,
        1,
        &engine::first_of_month(&lease.commencement_date),
        &profile.adapter,
        &spec_json,
        &digest_s,
        None,
        None,
        inv.command_id,
        &principal(&inv),
    )
    .await?;
    let books = engine::required_books(tx, entity_id, source_kind::LEASE).await?;
    let cells = engine::materialize_grid(
        tx,
        entity_id,
        schedule_id,
        version_id,
        lease.lease_id,
        &books,
        &spec_json,
        1,
        inv.command_id,
    )
    .await?;
    store::activate_lease(tx, lease.lease_id, schedule_id, lease.row_version).await?;
    store::insert_event(
        tx,
        entity_id,
        SubjectKind::Lease,
        lease.lease_id,
        Some(schedule_id),
        EventKind::LeaseActivated,
        inv.command_id,
        serde_json::json!({
            "profile_id": profile.profile_id.to_string(),
            "adapter": profile.adapter,
        }),
    )
    .await?;

    let mut effects = vec![
        effect(
            super::types::effect_kind::SCHEDULE,
            "schedule:0".into(),
            None,
            "fa_schedules",
            Some(schedule_id.to_string()),
        ),
        effect(
            super::types::effect_kind::SCHEDULE_VERSION,
            "schedule-version:0".into(),
            None,
            "fa_schedule_versions",
            Some(version_id.to_string()),
        ),
    ];
    for (i, c) in cells.iter().enumerate() {
        effects.push(effect(
            super::types::effect_kind::OCCURRENCE,
            format!("occurrence:{i}"),
            Some(c.book_id),
            "fa_schedule_occurrences",
            Some(c.occurrence_id.to_string()),
        ));
    }
    Ok(uow::succeeded(
        serde_json::json!({
            "lease_id": lease.lease_id.to_string(),
            "schedule_id": schedule_id.to_string(),
            "schedule_version_id": version_id.to_string(),
            "status": "ACTIVE",
            "occurrences_materialized": cells.len(),
        }),
        vec![
            business_id("lease", lease.lease_id),
            business_id("schedule", schedule_id),
        ],
        effects,
    ))
}
