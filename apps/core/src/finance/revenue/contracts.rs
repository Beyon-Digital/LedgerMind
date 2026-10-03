//! Contract lifecycle + versioned accounting terms.
//!
//! A contract is created DRAFT with its INITIAL version: transaction
//! price, per-obligation allocation, the reviewed recognition profile,
//! the posting accounts, and both explicit schedules materialized as
//! PENDING rows. `activate` makes schedules executable. `modify` never
//! edits a version — it supersedes the current one and writes the next
//! version under the caller-selected reviewed adjustment policy
//! (PROSPECTIVE spreads the unrecognized remainder forward;
//! CUMULATIVE_CATCHUP additionally books the recomputed cumulative
//! delta as one contract-level CATCHUP occurrence). `complete` requires
//! everything settled; `cancel` requires a zero position.

use std::collections::HashSet;

use rust_decimal::Decimal;
use sea_orm::{ConnectionTrait, DatabaseTransaction};
use uuid::Uuid;

use crate::finance::authorization::ResolvedExecutionContext;
use crate::finance::commands::uow::Invocation;
use crate::finance::context::{self, CurrencyCode, Money};

use super::digest;
use super::error::RevenueError;
use super::rows;
use super::schedule;
use super::types::*;

// ---------------------------------------------------------------------------
// spec validation
// ---------------------------------------------------------------------------

struct ParsedSpec {
    price: Decimal,
    obligations: Vec<(ObligationSpec, Decimal)>,
    billing: Vec<(BillingEventSpec, Decimal)>,
    service_start: chrono::NaiveDate,
    service_end: chrono::NaiveDate,
}

/// Parse + validate the version terms shared by create and modify:
/// profile (unreviewed → FEATURE_UNAVAILABLE), price/allocation sums,
/// obligation windows and keys, billing schedule sums, and the three
/// posting accounts (existence + activity in the entity chart).
#[allow(clippy::too_many_arguments)]
async fn parse_version_spec(
    tx: &DatabaseTransaction,
    currency: CurrencyCode,
    recognition_profile: &str,
    transaction_price: &str,
    obligations: &[ObligationSpec],
    billing_schedule: &[BillingEventSpec],
    billing_sum_expected: Decimal,
    deferral_account: &str,
    revenue_account: &str,
    billing_account: &str,
) -> Result<ParsedSpec, RevenueError> {
    if recognition_profile != PROFILE_STRAIGHT_LINE_MONTHLY {
        return Err(RevenueError::feature_unavailable(recognition_profile));
    }
    let price = Money::parse(transaction_price, currency)?.amount();
    if price <= Decimal::ZERO {
        return Err(RevenueError::forbidden("transaction_price_not_positive"));
    }
    if obligations.is_empty() || obligations.len() > MAX_OBLIGATIONS {
        return Err(RevenueError::forbidden("obligations_bound"));
    }
    let mut seen = HashSet::with_capacity(obligations.len());
    let mut parsed_obligations = Vec::with_capacity(obligations.len());
    let mut allocated_sum = Decimal::ZERO;
    let mut service_start: Option<chrono::NaiveDate> = None;
    let mut service_end: Option<chrono::NaiveDate> = None;
    for ob in obligations {
        let key = ob.obligation_key.trim();
        if key.is_empty() || key.len() > MAX_KEY_LEN {
            return Err(RevenueError::forbidden("obligation_key_bound"));
        }
        if !seen.insert(key.to_string()) {
            return Err(RevenueError::forbidden(format!(
                "obligation_key_duplicate:{key}"
            )));
        }
        if ob.description.len() > MAX_DESCRIPTION_LEN {
            return Err(RevenueError::forbidden("obligation_description_bound"));
        }
        let allocated = Money::parse(&ob.allocated_price, currency)?.amount();
        if allocated <= Decimal::ZERO {
            return Err(RevenueError::forbidden(format!(
                "obligation_price_not_positive:{key}"
            )));
        }
        if ob.service_end.naive() <= ob.service_start.naive() {
            return Err(RevenueError::forbidden(format!(
                "obligation_window_inverted:{key}"
            )));
        }
        allocated_sum += allocated;
        service_start = Some(match service_start {
            Some(s) => s.min(ob.service_start.naive()),
            None => ob.service_start.naive(),
        });
        service_end = Some(match service_end {
            Some(s) => s.max(ob.service_end.naive()),
            None => ob.service_end.naive(),
        });
        parsed_obligations.push((ob.clone(), allocated));
    }
    if allocated_sum != price {
        return Err(RevenueError::forbidden(format!(
            "allocation_sum_mismatch:{allocated_sum}/{price}"
        )));
    }
    if billing_schedule.is_empty() || billing_schedule.len() > MAX_SCHEDULE_ROWS {
        return Err(RevenueError::forbidden("billing_schedule_bound"));
    }
    let mut parsed_billing = Vec::with_capacity(billing_schedule.len());
    let mut billed_sum = Decimal::ZERO;
    for be in billing_schedule {
        let amount = Money::parse(&be.amount, currency)?.amount();
        if amount <= Decimal::ZERO {
            return Err(RevenueError::forbidden("billing_amount_not_positive"));
        }
        if let Some(r) = &be.document_ref {
            if r.len() > MAX_DOCUMENT_REF_LEN {
                return Err(RevenueError::forbidden("document_ref_bound"));
            }
        }
        billed_sum += amount;
        parsed_billing.push((be.clone(), amount));
    }
    if billed_sum != billing_sum_expected {
        return Err(RevenueError::forbidden(format!(
            "billing_sum_mismatch:{billed_sum}/{billing_sum_expected}"
        )));
    }
    for (tag, number) in [
        ("deferral", deferral_account),
        ("revenue", revenue_account),
        ("billing", billing_account),
    ] {
        let n = number.trim();
        if n.is_empty() || n.len() > MAX_ACCOUNT_NUMBER_LEN {
            return Err(RevenueError::forbidden(format!(
                "account_number_bound:{tag}"
            )));
        }
        rows::chart_account_active(tx, n).await?;
    }
    if deferral_account == revenue_account
        || deferral_account == billing_account
        || revenue_account == billing_account
    {
        return Err(RevenueError::forbidden("accounts_not_distinct"));
    }
    Ok(ParsedSpec {
        price,
        obligations: parsed_obligations,
        billing: parsed_billing,
        service_start: service_start.expect("nonempty obligations"),
        service_end: service_end.expect("nonempty obligations"),
    })
}

fn source_refs_value(refs: &[crate::finance::commands::envelope::SourceRef]) -> serde_json::Value {
    serde_json::Value::Array(
        refs.iter()
            .map(|r| serde_json::json!({"kind": r.kind, "id": r.id, "version": r.version}))
            .collect(),
    )
}

/// Emit one contract event (the head's `event_seq` is the allocator —
/// bumped in memory; persisted by the final `update_contract_head`).
pub(crate) async fn emit(
    tx: &DatabaseTransaction,
    contract: &mut ContractRow,
    kind: EventKind,
    detail: serde_json::Value,
    command_id: Uuid,
) -> Result<Uuid, RevenueError> {
    contract.event_seq += 1;
    rows::append_contract_event(tx, contract, kind, detail, command_id).await
}

/// Materialize one version's rows: obligations, recognition occurrences
/// (REGULAR per obligation spread + at most one contract-level CATCHUP),
/// and billing events. Returns the counts the command result echoes.
#[allow(clippy::too_many_arguments)]
async fn materialize_version(
    tx: &DatabaseTransaction,
    ctx: &ResolvedExecutionContext,
    inv: &Invocation,
    contract: &ContractRow,
    version: &VersionRow,
    parsed: &ParsedSpec,
    coverage_start: chrono::NaiveDate,
    kind: ModificationKind,
    recognized_total: Decimal,
) -> Result<VersionedOutcome, RevenueError> {
    let remaining_total = parsed.price - recognized_total;
    let weights: Vec<Decimal> = parsed.obligations.iter().map(|(_, a)| *a).collect();

    // Per-obligation schedule amounts + optional catch-up delta per the
    // reviewed modification policy.
    let mut schedule_amounts = vec![Decimal::ZERO; parsed.obligations.len()];
    let mut catchup_amount = Decimal::ZERO;
    match kind {
        ModificationKind::Initial | ModificationKind::Prospective => {
            // The unrecognized remainder is pooled and spread across the
            // new obligations weighted by their allocation share — past
            // recognition (including on dropped obligations) stays on the
            // head counter and nets out of `remaining_total`.
            schedule_amounts = schedule::prorate(remaining_total, &weights)?;
        }
        ModificationKind::CumulativeCatchup => {
            let mut target_sum = Decimal::ZERO;
            for (i, (ob, allocated)) in parsed.obligations.iter().enumerate() {
                let target = (*allocated
                    * schedule::elapsed_fraction(
                        ob.service_start.naive(),
                        ob.service_end.naive(),
                        coverage_start,
                    ))
                .round_dp(4);
                target_sum += target;
                schedule_amounts[i] = allocated - target;
            }
            catchup_amount = target_sum - recognized_total;
            if catchup_amount < Decimal::ZERO {
                return Err(RevenueError::forbidden("modification_catchup_negative"));
            }
        }
    }

    let mut obligations_created = 0i64;
    let mut occurrences_created = 0i64;
    let mut occurrence_seq = 0i64;
    for ((spec, allocated), schedule_amount) in parsed
        .obligations
        .iter()
        .zip(schedule_amounts.iter().copied())
    {
        let obligation_id = digest::obligation_identity(&inv.command_id, &spec.obligation_key);
        rows::insert_obligation(
            tx,
            &ObligationRow {
                obligation_id,
                contract_id: contract.contract_id,
                contract_version_id: version.contract_version_id,
                obligation_key: spec.obligation_key.trim().to_string(),
                description: spec.description.clone(),
                allocated_price: *allocated,
                schedule_amount,
                service_start: spec.service_start.naive(),
                service_end: spec.service_end.naive(),
                status: VersionedStatus::Active,
                row_version: 1,
            },
            ctx.entity_id(),
            inv.command_id,
        )
        .await?;
        obligations_created += 1;

        if schedule_amount <= Decimal::ZERO {
            continue;
        }
        let cover_start = spec.service_start.naive().max(coverage_start);
        let parts =
            schedule::spread_monthly(schedule_amount, cover_start, spec.service_end.naive())
                .map_err(|_| {
                    RevenueError::forbidden(format!(
                        "obligation_window_elapsed:{}",
                        spec.obligation_key
                    ))
                })?;
        for part in parts {
            occurrence_seq += 1;
            let slot = format!("{}:{}", spec.obligation_key, part.period_start);
            rows::insert_occurrence(
                tx,
                &OccurrenceRow {
                    occurrence_id: digest::occurrence_identity(&inv.command_id, &slot),
                    contract_id: contract.contract_id,
                    contract_version_id: version.contract_version_id,
                    obligation_id: Some(obligation_id),
                    seq: occurrence_seq,
                    occurrence_kind: OccurrenceKind::Regular,
                    period_start: part.period_start,
                    period_end: part.period_end,
                    recognition_date: part.recognition_date,
                    amount: part.amount,
                    status: OccurrenceStatus::Pending,
                    posted_date: None,
                    journal_id: None,
                    row_version: 1,
                },
                ctx.entity_id(),
                inv.command_id,
            )
            .await?;
            occurrences_created += 1;
        }
    }
    if occurrences_created > MAX_OCCURRENCES as i64 {
        return Err(RevenueError::forbidden("occurrences_bound"));
    }

    let mut catchup_occurrence_id = None;
    if catchup_amount > Decimal::ZERO {
        occurrence_seq += 1;
        let catchup_id = digest::occurrence_identity(&inv.command_id, "CATCHUP");
        rows::insert_occurrence(
            tx,
            &OccurrenceRow {
                occurrence_id: catchup_id,
                contract_id: contract.contract_id,
                contract_version_id: version.contract_version_id,
                obligation_id: None,
                seq: occurrence_seq,
                occurrence_kind: OccurrenceKind::Catchup,
                period_start: coverage_start,
                period_end: coverage_start + chrono::Duration::days(1),
                recognition_date: coverage_start,
                amount: catchup_amount,
                status: OccurrenceStatus::Pending,
                posted_date: None,
                journal_id: None,
                row_version: 1,
            },
            ctx.entity_id(),
            inv.command_id,
        )
        .await?;
        occurrences_created += 1;
        catchup_occurrence_id = Some(catchup_id);
    }

    let mut billing_created = 0i64;
    for (i, (be, amount)) in parsed.billing.iter().enumerate() {
        rows::insert_billing_event(
            tx,
            &BillingEventRow {
                billing_event_id: digest::billing_event_identity(&inv.command_id, i as i64 + 1),
                contract_id: contract.contract_id,
                contract_version_id: version.contract_version_id,
                seq: i as i64 + 1,
                billing_date: be.billing_date.naive(),
                amount: *amount,
                status: BillingStatus::Pending,
                posted_date: None,
                journal_id: None,
                document_ref: be.document_ref.clone(),
                row_version: 1,
            },
            ctx.entity_id(),
            inv.command_id,
        )
        .await?;
        billing_created += 1;
    }

    Ok(VersionedOutcome {
        contract_id: contract.contract_id,
        contract_version_id: version.contract_version_id,
        version_no: version.version_no,
        obligations_created,
        billing_events_created: billing_created,
        occurrences_created,
        catchup_occurrence_id,
        catchup_amount,
        billed_total: contract.billed_total,
        recognized_total: contract.recognized_total,
    })
}

// ---------------------------------------------------------------------------
// commands
// ---------------------------------------------------------------------------

/// `revenue.contract.create` — the contract head + INITIAL version with
/// both schedules materialized (PENDING). DRAFT until activated.
pub async fn create(
    tx: &DatabaseTransaction,
    ctx: &ResolvedExecutionContext,
    inv: &Invocation,
    spec: &CreateContractSpec,
) -> Result<VersionedOutcome, RevenueError> {
    let currency = CurrencyCode::parse(&spec.currency)?;
    let code = spec.code.trim();
    if code.is_empty() || code.len() > MAX_CODE_LEN {
        return Err(RevenueError::forbidden("code_bound"));
    }
    let book_id = ctx
        .book_id()
        .ok_or_else(|| RevenueError::forbidden("book_scope_required"))?;
    let book = context::get_book(tx, book_id)
        .await?
        .ok_or_else(|| RevenueError::not_found("books", book_id))?;
    if book.entity_id != ctx.entity_id() {
        return Err(RevenueError::forbidden("book_scope_mismatch"));
    }
    let profile = context::get_entity_profile(tx, ctx.entity_id())
        .await?
        .ok_or_else(|| RevenueError::dependency("entity_profile_missing"))?;
    if profile.functional_currency != currency {
        return Err(RevenueError::forbidden(format!(
            "currency_mismatch:{}/{}",
            currency.as_str(),
            profile.functional_currency.as_str()
        )));
    }
    if let Some(party) = spec.party_id {
        let exists = tx
            .query_one(super::rowutil::stmt(
                "SELECT party_id::text AS party_id FROM parties WHERE party_id = $1::uuid",
                vec![party.to_string().into()],
            ))
            .await
            .map_err(RevenueError::storage)?;
        if exists.is_none() {
            return Err(RevenueError::not_found("parties", party));
        }
    }
    let parsed = parse_version_spec(
        tx,
        currency,
        &spec.recognition_profile,
        &spec.transaction_price,
        &spec.obligations,
        &spec.billing_schedule,
        // A fresh contract has billed nothing — the billing schedule must
        // cover the full transaction price.
        Money::parse(&spec.transaction_price, currency)?.amount(),
        &spec.deferral_account_number,
        &spec.revenue_account_number,
        &spec.billing_account_number,
    )
    .await?;

    let mut contract = ContractRow {
        contract_id: digest::contract_identity(&inv.command_id),
        entity_id: ctx.entity_id(),
        book_id,
        code: code.to_string(),
        party_id: spec.party_id,
        currency: currency.as_str().to_string(),
        lifecycle: ContractLifecycle::Draft,
        current_version_no: 1,
        billed_total: Decimal::ZERO,
        recognized_total: Decimal::ZERO,
        event_seq: 0,
        row_version: 1,
    };
    rows::insert_contract(tx, &contract, inv.command_id).await?;
    let version = VersionRow {
        contract_version_id: digest::version_identity(&inv.command_id),
        contract_id: contract.contract_id,
        version_no: 1,
        modification_kind: ModificationKind::Initial,
        recognition_profile: spec.recognition_profile.clone(),
        transaction_price: parsed.price,
        service_start: parsed.service_start,
        service_end: parsed.service_end,
        effective_date: parsed.service_start,
        deferral_account_number: spec.deferral_account_number.trim().to_string(),
        revenue_account_number: spec.revenue_account_number.trim().to_string(),
        billing_account_number: spec.billing_account_number.trim().to_string(),
        source_refs: source_refs_value(&spec.source_refs),
        status: VersionedStatus::Active,
        supersedes_version_id: None,
        row_version: 1,
    };
    rows::insert_version(tx, &version, ctx.entity_id(), inv.command_id).await?;
    let outcome = materialize_version(
        tx,
        ctx,
        inv,
        &contract,
        &version,
        &parsed,
        parsed.service_start,
        ModificationKind::Initial,
        Decimal::ZERO,
    )
    .await?;
    emit(
        tx,
        &mut contract,
        EventKind::Created,
        serde_json::json!({
            "contract_version_id": version.contract_version_id.to_string(),
            "transaction_price": parsed.price.to_string(),
        }),
        inv.command_id,
    )
    .await?;
    // event_seq advanced — persist it on the head.
    rows::update_contract_head(tx, &contract).await?;
    Ok(outcome)
}

/// `revenue.contract.activate` — DRAFT → ACTIVE; the schedules become
/// executable. Accounts are re-validated at activation.
pub async fn activate(
    tx: &DatabaseTransaction,
    ctx: &ResolvedExecutionContext,
    inv: &Invocation,
    spec: &ActivateSpec,
) -> Result<Uuid, RevenueError> {
    let mut contract = rows::lock_contract(tx, spec.contract_id)
        .await?
        .ok_or_else(|| RevenueError::not_found("rev_contracts", spec.contract_id))?;
    if contract.entity_id != ctx.entity_id() {
        return Err(RevenueError::forbidden("entity_scope_mismatch"));
    }
    if contract.lifecycle != ContractLifecycle::Draft {
        return Err(RevenueError::forbidden(format!(
            "contract_not_draft:{}",
            contract.lifecycle.as_str()
        )));
    }
    let version = rows::current_version(tx, contract.contract_id)
        .await?
        .ok_or_else(|| RevenueError::dependency("version_missing"))?;
    for account in [
        &version.deferral_account_number,
        &version.revenue_account_number,
        &version.billing_account_number,
    ] {
        rows::chart_account_active(tx, account).await?;
    }
    contract.lifecycle = ContractLifecycle::Active;
    let version_no = contract.current_version_no;
    emit(
        tx,
        &mut contract,
        EventKind::Activated,
        serde_json::json!({"version_no": version_no}),
        inv.command_id,
    )
    .await?;
    rows::update_contract_head(tx, &contract).await?;
    Ok(contract.contract_id)
}

/// `revenue.contract.modify` — supersede the current version and write
/// the next under the caller-selected reviewed adjustment policy.
pub async fn modify(
    tx: &DatabaseTransaction,
    ctx: &ResolvedExecutionContext,
    inv: &Invocation,
    spec: &ModifySpec,
) -> Result<VersionedOutcome, RevenueError> {
    let mut contract = rows::lock_contract(tx, spec.contract_id)
        .await?
        .ok_or_else(|| RevenueError::not_found("rev_contracts", spec.contract_id))?;
    if contract.entity_id != ctx.entity_id() {
        return Err(RevenueError::forbidden("entity_scope_mismatch"));
    }
    if contract.lifecycle != ContractLifecycle::Active {
        return Err(RevenueError::forbidden(format!(
            "contract_not_active:{}",
            contract.lifecycle.as_str()
        )));
    }
    if spec.expected_version_no != contract.current_version_no {
        return Err(RevenueError::version_conflict(
            "rev_contracts",
            format!("{}@{}", spec.contract_id, spec.expected_version_no),
        ));
    }
    let kind = match spec.modification_kind.as_str() {
        "PROSPECTIVE" => ModificationKind::Prospective,
        "CUMULATIVE_CATCHUP" => ModificationKind::CumulativeCatchup,
        "INITIAL" => return Err(RevenueError::forbidden("modification_kind_initial")),
        other => return Err(RevenueError::feature_unavailable(other)),
    };
    let old_version = rows::current_version(tx, contract.contract_id)
        .await?
        .ok_or_else(|| RevenueError::dependency("version_missing"))?;
    let currency = CurrencyCode::parse(&contract.currency)?;
    let new_price = Money::parse(&spec.transaction_price, currency)?.amount();
    if new_price < contract.billed_total {
        return Err(RevenueError::forbidden("modification_price_below_billed"));
    }
    if new_price < contract.recognized_total {
        return Err(RevenueError::forbidden(
            "modification_price_below_recognized",
        ));
    }
    let parsed = parse_version_spec(
        tx,
        currency,
        &spec.recognition_profile,
        &spec.transaction_price,
        &spec.obligations,
        &spec.billing_schedule,
        // The replacement schedule bills only the unbilled remainder.
        new_price - contract.billed_total,
        &spec.deferral_account_number,
        &spec.revenue_account_number,
        &spec.billing_account_number,
    )
    .await?;

    let version = VersionRow {
        contract_version_id: digest::version_identity(&inv.command_id),
        contract_id: contract.contract_id,
        version_no: old_version.version_no + 1,
        modification_kind: kind,
        recognition_profile: spec.recognition_profile.clone(),
        transaction_price: parsed.price,
        service_start: parsed.service_start,
        service_end: parsed.service_end,
        effective_date: spec.effective_date.naive(),
        deferral_account_number: spec.deferral_account_number.trim().to_string(),
        revenue_account_number: spec.revenue_account_number.trim().to_string(),
        billing_account_number: spec.billing_account_number.trim().to_string(),
        source_refs: source_refs_value(&spec.source_refs),
        status: VersionedStatus::Active,
        supersedes_version_id: Some(old_version.contract_version_id),
        row_version: 1,
    };
    rows::supersede_version(tx, old_version.contract_version_id, old_version.row_version).await?;
    rows::supersede_version_obligations(tx, old_version.contract_version_id).await?;
    rows::supersede_pending_billing(tx, old_version.contract_version_id).await?;
    rows::supersede_pending_occurrences(tx, old_version.contract_version_id).await?;
    rows::insert_version(tx, &version, ctx.entity_id(), inv.command_id).await?;

    let outcome = materialize_version(
        tx,
        ctx,
        inv,
        &contract,
        &version,
        &parsed,
        spec.effective_date.naive(),
        kind,
        contract.recognized_total,
    )
    .await?;
    contract.current_version_no = version.version_no;
    emit(
        tx,
        &mut contract,
        EventKind::Versioned,
        serde_json::json!({
            "version_no": version.version_no,
            "modification_kind": kind.as_str(),
            "transaction_price": parsed.price.to_string(),
            "supersedes_version_id": old_version.contract_version_id.to_string(),
            "catchup_amount": outcome.catchup_amount.to_string(),
        }),
        inv.command_id,
    )
    .await?;
    rows::update_contract_head(tx, &contract).await?;
    Ok(outcome)
}

/// `revenue.contract.complete` — ACTIVE → COMPLETED once every schedule
/// row is terminal and the position fully settles (billed = recognized =
/// current transaction price).
pub async fn complete(
    tx: &DatabaseTransaction,
    ctx: &ResolvedExecutionContext,
    inv: &Invocation,
    spec: &CompleteSpec,
) -> Result<Uuid, RevenueError> {
    let mut contract = rows::lock_contract(tx, spec.contract_id)
        .await?
        .ok_or_else(|| RevenueError::not_found("rev_contracts", spec.contract_id))?;
    if contract.entity_id != ctx.entity_id() {
        return Err(RevenueError::forbidden("entity_scope_mismatch"));
    }
    if contract.lifecycle != ContractLifecycle::Active {
        return Err(RevenueError::forbidden(format!(
            "contract_not_active:{}",
            contract.lifecycle.as_str()
        )));
    }
    let version = rows::current_version(tx, contract.contract_id)
        .await?
        .ok_or_else(|| RevenueError::dependency("version_missing"))?;
    let pending_billing = rows::pending_billing_count(tx, contract.contract_id).await?;
    let pending_recognition = rows::pending_occurrence_count(tx, contract.contract_id).await?;
    if pending_billing > 0 || pending_recognition > 0 {
        return Err(RevenueError::forbidden(format!(
            "schedules_outstanding:{pending_billing}/{pending_recognition}"
        )));
    }
    if contract.billed_total != version.transaction_price
        || contract.recognized_total != version.transaction_price
    {
        return Err(RevenueError::forbidden("position_unsettled"));
    }
    contract.lifecycle = ContractLifecycle::Completed;
    let version_no = contract.current_version_no;
    emit(
        tx,
        &mut contract,
        EventKind::Completed,
        serde_json::json!({"version_no": version_no}),
        inv.command_id,
    )
    .await?;
    rows::update_contract_head(tx, &contract).await?;
    Ok(contract.contract_id)
}

/// `revenue.contract.cancel` — DRAFT/ACTIVE → CANCELLED; bounded to a
/// zero position (no billed or recognized facts — termination of an
/// in-flight contract goes through credits + a future reviewed profile).
pub async fn cancel(
    tx: &DatabaseTransaction,
    ctx: &ResolvedExecutionContext,
    inv: &Invocation,
    spec: &CancelSpec,
) -> Result<Uuid, RevenueError> {
    let mut contract = rows::lock_contract(tx, spec.contract_id)
        .await?
        .ok_or_else(|| RevenueError::not_found("rev_contracts", spec.contract_id))?;
    if contract.entity_id != ctx.entity_id() {
        return Err(RevenueError::forbidden("entity_scope_mismatch"));
    }
    if !matches!(
        contract.lifecycle,
        ContractLifecycle::Draft | ContractLifecycle::Active
    ) {
        return Err(RevenueError::forbidden(format!(
            "contract_terminal:{}",
            contract.lifecycle.as_str()
        )));
    }
    if contract.billed_total != Decimal::ZERO || contract.recognized_total != Decimal::ZERO {
        return Err(RevenueError::forbidden("position_nonzero"));
    }
    if let Some(version) = rows::current_version(tx, contract.contract_id).await? {
        rows::supersede_version(tx, version.contract_version_id, version.row_version).await?;
        rows::supersede_version_obligations(tx, version.contract_version_id).await?;
    }
    rows::cancel_pending_billing(tx, contract.contract_id).await?;
    rows::cancel_pending_occurrences(tx, contract.contract_id).await?;
    contract.lifecycle = ContractLifecycle::Cancelled;
    emit(
        tx,
        &mut contract,
        EventKind::Cancelled,
        serde_json::json!({"reason": spec.reason}),
        inv.command_id,
    )
    .await?;
    rows::update_contract_head(tx, &contract).await?;
    Ok(contract.contract_id)
}

/// `revenue.contract.position` — the reconciliation read:
/// recognized + deferred + unbilled == current transaction price, and
/// the head counters equal the committed schedule sums.
pub async fn position(
    tx: &DatabaseTransaction,
    ctx: &ResolvedExecutionContext,
    spec: &PositionSpec,
) -> Result<PositionOutcome, RevenueError> {
    let contract = rows::get_contract(tx, spec.contract_id)
        .await?
        .ok_or_else(|| RevenueError::not_found("rev_contracts", spec.contract_id))?;
    if contract.entity_id != ctx.entity_id() {
        return Err(RevenueError::forbidden("entity_scope_mismatch"));
    }
    let version = rows::current_version(tx, contract.contract_id)
        .await?
        .ok_or_else(|| RevenueError::dependency("version_missing"))?;
    let pending_billing = rows::pending_billing_count(tx, contract.contract_id).await?;
    let pending_recognition = rows::pending_occurrence_count(tx, contract.contract_id).await?;
    // Proof-side sums: the head counters must equal the committed rows.
    let billed_committed = rows::billed_sum(tx, contract.contract_id).await?
        - rows::credited_total(tx, contract.contract_id).await?;
    let recognized_committed = rows::recognized_sum(tx, contract.contract_id).await?;
    let deferred = contract.billed_total - contract.recognized_total;
    let unbilled = version.transaction_price - contract.billed_total;
    let reconciles = contract.billed_total == billed_committed
        && contract.recognized_total == recognized_committed
        && contract.recognized_total + deferred + unbilled == version.transaction_price;
    Ok(PositionOutcome {
        contract_id: contract.contract_id,
        version_no: version.version_no,
        transaction_price: version.transaction_price,
        billed_total: contract.billed_total,
        recognized_total: contract.recognized_total,
        deferred_position: deferred,
        unbilled_consideration: unbilled,
        pending_billing_count: pending_billing,
        pending_recognition_count: pending_recognition,
        lifecycle: contract.lifecycle,
        reconciles,
    })
}
