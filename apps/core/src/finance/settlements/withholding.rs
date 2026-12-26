//! Income tax on money events (`india-tax-depth` requirement 9): TDS withheld on
//! a vendor advance, and TDS a customer withheld from a receipt.
//!
//! The payment itself is recorded exactly as any other, for the cash that
//! moved. The tax is a leg of its own in the same transaction:
//!
//! * a vendor advance: `DR` vendor advances, `CR` the section's payable, and a
//!   payables `WITHHOLDING` source that later bills use up;
//! * a customer receipt: `DR` TDS receivable, `CR` accounts receivable, and a
//!   receivables `WITHHOLDING` source allocated to the invoices the receipt
//!   paid.
//!
//! So the cash still matches the bank line, and the advance and what the
//! customer owes are complete. The row that freezes the tax never changes; what
//! becomes of an advance's tax is a list of events ([`LiveAdvance`]).

use std::str::FromStr;

use rust_decimal::{Decimal, RoundingStrategy};
use sea_orm::{ConnectionTrait, DatabaseTransaction};
use serde_json::{json, Value};
use uuid::Uuid;

use crate::finance::authorization::ResolvedExecutionContext;
use crate::finance::commands::digest::effect_identity;
use crate::finance::commands::uow::Invocation;
use crate::finance::commercial::documents::posting::{
    commit_journal, journal_line, load_journal_mirror,
};
use crate::finance::commercial::documents::withholding as documents;
use crate::finance::commercial::master_data::types::AccountRole;
use crate::finance::context::AccountingDate;
use crate::finance::payables;
use crate::finance::receivables;
use crate::render::format_money;
use crate::tax::withholding::party;
use crate::tax::withholding::{financial_year, find, Direction, Event};

use super::error::SettlementError;
use super::payments::{self, PaymentOutcome};
use super::rowutil as ru;
use super::types::*;

/// The role of the account that holds tax customers withheld from us.
const RECEIVABLE_ROLE: &str = "TDS_RECEIVABLE";

/// What a caller says about tax on a payment or a receipt.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WithholdingInput {
    pub section: String,
    /// A receipt: what the customer kept back. A payment never states it: the
    /// amount is worked out.
    pub withheld_amount: Option<Decimal>,
    /// A receipt: the customer's certificate or reference.
    pub certificate_ref: Option<String>,
}

impl WithholdingInput {
    pub fn payload(&self) -> Value {
        json!({
            "section": self.section,
            "withheld_amount": self.withheld_amount.as_ref().map(format_money),
            "certificate_ref": self.certificate_ref,
        })
    }
}

/// Record a payment or a receipt, with the tax on it when `withholding` is
/// given. A recorded event that is replayed under another key changes nothing.
pub async fn record(
    tx: &DatabaseTransaction,
    ctx: &ResolvedExecutionContext,
    inv: &Invocation,
    kind: PaymentKind,
    spec: &RecordSpec,
    withholding: Option<&WithholdingInput>,
) -> Result<PaymentOutcome, SettlementError> {
    let Some(input) = withholding else {
        return payments::record(tx, ctx, inv, kind, spec).await;
    };
    match kind {
        PaymentKind::Payment => {
            if !spec.targets.is_empty() {
                // The bill withheld when it issued.
                return Err(SettlementError::forbidden("withholding_on_bill_payment"));
            }
            if input.withheld_amount.is_some() || input.certificate_ref.is_some() {
                return Err(SettlementError::forbidden("withheld_amount_is_worked_out"));
            }
        }
        PaymentKind::Receipt => {
            if spec.targets.is_empty() {
                return Err(SettlementError::forbidden("withholding_needs_a_target"));
            }
            let stated = input.withheld_amount.unwrap_or(Decimal::ZERO);
            if stated <= Decimal::ZERO || stated.normalize().scale() > 4 {
                return Err(SettlementError::forbidden("withheld_amount_invalid"));
            }
            if input
                .certificate_ref
                .as_deref()
                .is_some_and(|r| r.trim().is_empty() || r.chars().count() > 63)
            {
                return Err(SettlementError::forbidden("certificate_ref_invalid"));
            }
        }
        _ => return Err(SettlementError::forbidden("withholding_not_on_this_event")),
    }
    let mut outcome = payments::record(tx, ctx, inv, kind, spec).await?;
    if outcome.deduplicated {
        return Ok(outcome);
    }
    let recorded = match kind {
        PaymentKind::Payment => {
            on_advance(tx, ctx, inv, &outcome.payment_id, spec, &input.section).await?
        }
        _ => on_receipt(tx, ctx, inv, &outcome.payment_id, spec, input).await?,
    };
    outcome.result["withholding"] = recorded;
    Ok(outcome)
}

/// What `cash` is left of once a percentage has been withheld.
fn whole_of(cash: Decimal, rate: &str) -> Result<Decimal, SettlementError> {
    let rate = Decimal::from_str(rate)
        .map_err(|_| SettlementError::dependency("withholding_rate_decode"))?;
    let left = Decimal::ONE_HUNDRED - rate;
    if left <= Decimal::ZERO {
        return Err(SettlementError::forbidden(
            "withholding_rate_leaves_nothing",
        ));
    }
    Ok((cash * Decimal::ONE_HUNDRED / left)
        .round_dp_with_strategy(4, RoundingStrategy::MidpointNearestEven))
}

struct Row<'a> {
    payment_id: &'a Uuid,
    party_id: &'a Uuid,
    registration: &'a party::Registration,
    direction: &'static str,
    section: &'a str,
    date: &'a AccountingDate,
    /// Known for tax we withheld; a customer states only the amount.
    determination: Option<&'a crate::tax::withholding::Determination>,
    base: Decimal,
    amount: Decimal,
    account_number: &'a str,
    certificate_ref: Option<&'a str>,
    journal_id: Uuid,
    settlement_id: Uuid,
}

async fn insert(
    tx: &DatabaseTransaction,
    ctx: &ResolvedExecutionContext,
    inv: &Invocation,
    row: Row<'_>,
) -> Result<Uuid, SettlementError> {
    let id = effect_identity(
        &inv.command_id,
        &format!("payment-withholding:{}", row.payment_id),
    );
    let d = row.determination;
    tx.execute(ru::stmt(
        "INSERT INTO payment_withholdings \
         (payment_withholding_id, entity_id, payment_id, party_id, registration_id, \
          pack_version, direction, section, accounting_date, financial_year, deductee_kind, \
          pan_status, certificate_number, rate, rate_source, base, amount, account_number, \
          certificate_ref, journal_id, settlement_id, command_id) \
         VALUES ($1::uuid, $2::uuid, $3::uuid, $4::uuid, $5::uuid, $6, $7, $8, $9::date, \
                 $10, $11, $12, $13, $14, $15, $16::numeric, $17::numeric, $18, $19, \
                 $20::uuid, $21::uuid, $22::uuid)",
        vec![
            id.to_string().into(),
            ctx.entity_id().to_string().into(),
            row.payment_id.to_string().into(),
            row.party_id.to_string().into(),
            row.registration.id.to_string().into(),
            row.registration.pack.version.clone().into(),
            row.direction.into(),
            row.section.into(),
            row.date.to_db_string().into(),
            financial_year(row.date.naive()).0.into(),
            d.and_then(|d| d.deductee_kind).map(|k| k.as_str()).into(),
            d.map(|d| if d.has_pan { "VALID" } else { "MISSING" })
                .into(),
            d.and_then(|d| d.certificate_number.clone()).into(),
            d.map(|d| d.rate.clone()).into(),
            d.map(|d| d.rate_source.as_str()).into(),
            format_money(&row.base).into(),
            format_money(&row.amount).into(),
            row.account_number.into(),
            row.certificate_ref.into(),
            row.journal_id.to_string().into(),
            row.settlement_id.to_string().into(),
            inv.command_id.to_string().into(),
        ],
    ))
    .await
    .map_err(SettlementError::storage)?;
    Ok(id)
}

/// The tax on an advance of `cash` to a vendor (requirement 9.1). The cash is
/// what the vendor gets; the advance is the cash and the tax together, and the
/// tax is the section's rate on that whole. `subject.event` is a payment.
async fn assess_advance(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    subject: &documents::Subject<'_>,
    cash: Decimal,
) -> Result<documents::Assessment, SettlementError> {
    // The rate first, from the cash, then the whole the cash is what is left of.
    // A certificate with room for the cash but not for the whole gives way to
    // the ordinary rate, which makes the whole larger, so it stays out.
    let first = documents::assess_base(tx, entity_id, subject, cash).await?;
    let rate = first.determination.rate;
    let assessed = documents::assess_base(tx, entity_id, subject, whole_of(cash, &rate)?).await?;
    if assessed.determination.rate == rate {
        return Ok(assessed);
    }
    let whole = whole_of(cash, &assessed.determination.rate)?;
    Ok(documents::assess_base(tx, entity_id, subject, whole).await?)
}

/// What recording a vendor advance would withhold (spec `expense-credit` 5.2),
/// worked out as recording it does. Reads only. Nothing is withheld below the
/// section's threshold; the bill this money pays for then counts in full.
pub async fn preview_advance(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    party_id: &Uuid,
    section: &str,
    currency: &str,
    date: &AccountingDate,
    cash: Decimal,
) -> Result<Value, SettlementError> {
    if cash <= Decimal::ZERO {
        return Err(SettlementError::forbidden("amount_positive_required"));
    }
    let subject = documents::Subject {
        party_id,
        section,
        event: Event::VendorPayment,
        currency,
        date,
        catch_up_base: Decimal::ZERO,
        lock: false,
    };
    let assessed = assess_advance(tx, entity_id, &subject, cash).await?;
    let d = &assessed.determination;
    Ok(json!({
        "section": section,
        "currency": currency,
        "accounting_date": date.to_db_string(),
        "cash": format_money(&cash),
        "rate": d.rate,
        "rate_source": d.rate_source.as_str(),
        "certificate_number": d.certificate_number,
        "deductee_kind": d.deductee_kind.map(|k| k.as_str()),
        "has_pan": d.has_pan,
        "amount": format_money(&d.amount),
        // What the vendor's account is debited: the cash and the tax.
        "advance": format_money(&(cash + d.amount)),
        "below_threshold": d.below_threshold,
        "approximate": assessed.registration.pack.approximate,
    }))
}

/// Withhold on an advance just paid (requirement 9.1).
async fn on_advance(
    tx: &DatabaseTransaction,
    ctx: &ResolvedExecutionContext,
    inv: &Invocation,
    payment_id: &Uuid,
    spec: &RecordSpec,
    section: &str,
) -> Result<Value, SettlementError> {
    let entity_id = ctx.entity_id();
    documents::lock_party(tx, &entity_id, &spec.party_id).await?;
    let subject = documents::Subject {
        party_id: &spec.party_id,
        section,
        event: Event::VendorPayment,
        currency: &spec.currency,
        date: &spec.accounting_date,
        catch_up_base: Decimal::ZERO,
        lock: true,
    };
    let assessed = assess_advance(tx, &entity_id, &subject, spec.amount).await?;
    let amount = assessed.determination.amount;
    if amount.is_zero() {
        // Below the threshold nothing is withheld and nothing is frozen: the
        // bill this money pays for counts in full when it comes.
        return Ok(json!({
            "section": section,
            "amount": format_money(&Decimal::ZERO),
            "below_threshold": assessed.determination.below_threshold,
        }));
    }
    let advance = payments::role_account(
        tx,
        &spec.book_id,
        AccountRole::VendorAdvance,
        &spec.currency,
    )
    .await?;
    let (journal_id, _) = commit_journal(
        tx,
        inv,
        spec.book_id,
        &spec.accounting_date,
        &format!("TDS {section} on vendor advance {}", spec.source_ref),
        vec![
            journal_line(&advance, &amount, &Decimal::ZERO),
            journal_line(&assessed.account_number, &Decimal::ZERO, &amount),
        ],
        &format!("pay:{payment_id}#withholding"),
    )
    .await?;
    let source = payables::withholding::declare(
        tx,
        ctx,
        inv,
        payables::withholding::Declared {
            source_ref: format!("advance-withholding:{payment_id}"),
            party_id: spec.party_id,
            book_id: spec.book_id,
            currency: &spec.currency,
            amount,
            journal_id,
            accounting_date: spec.accounting_date,
        },
    )
    .await?;
    let base = spec.amount + amount;
    let id = insert(
        tx,
        ctx,
        inv,
        Row {
            payment_id,
            party_id: &spec.party_id,
            registration: &assessed.registration,
            direction: "DEDUCT",
            section,
            date: &spec.accounting_date,
            determination: Some(&assessed.determination),
            base,
            amount,
            account_number: &assessed.account_number,
            certificate_ref: None,
            journal_id,
            settlement_id: source.settlement_id,
        },
    )
    .await?;
    Ok(json!({
        "payment_withholding_id": id.to_string(),
        "section": section,
        "rate": assessed.determination.rate,
        "base": format_money(&base),
        "amount": format_money(&amount),
        "below_threshold": false,
        "journal_id": journal_id.to_string(),
    }))
}

/// Take in what a customer withheld (requirements 9.3 and 9.4): it settles the
/// invoices the receipt paid, never by more than they still owe.
async fn on_receipt(
    tx: &DatabaseTransaction,
    ctx: &ResolvedExecutionContext,
    inv: &Invocation,
    payment_id: &Uuid,
    spec: &RecordSpec,
    input: &WithholdingInput,
) -> Result<Value, SettlementError> {
    let entity_id = ctx.entity_id();
    let registration = party::registration(tx, &entity_id)
        .await?
        .ok_or_else(|| SettlementError::forbidden("withholding_not_enabled"))?;
    documents::require_functional_currency(tx, &entity_id, &spec.currency).await?;
    let on = spec.accounting_date.to_db_string();
    find(&registration.pack, &input.section, &on)
        .filter(|s| s.direction == Direction::Deduct && s.events.contains(&Event::CustomerReceipt))
        .ok_or_else(|| {
            SettlementError::forbidden(format!(
                "withholding_section_not_in_force:{}:{on}",
                input.section
            ))
        })?;
    let receivable = registration
        .account(RECEIVABLE_ROLE)
        .ok_or_else(|| SettlementError::dependency("withholding_account_missing"))?;
    let amount = input.withheld_amount.unwrap_or(Decimal::ZERO);
    let control =
        payments::role_account(tx, &spec.book_id, AccountRole::ArControl, &spec.currency).await?;
    let (journal_id, _) = commit_journal(
        tx,
        inv,
        spec.book_id,
        &spec.accounting_date,
        &format!(
            "TDS {} withheld by customer, {}",
            input.section, spec.source_ref
        ),
        vec![
            journal_line(&receivable, &amount, &Decimal::ZERO),
            journal_line(&control, &Decimal::ZERO, &amount),
        ],
        &format!("pay:{payment_id}#withholding"),
    )
    .await?;
    let items: Vec<Uuid> = spec.targets.iter().map(|t| t.open_item_id).collect();
    let settlement_id = receivables::withholding::apply(
        tx,
        ctx,
        inv,
        receivables::withholding::Declared {
            source_ref: format!("receipt-withholding:{payment_id}"),
            party_id: spec.party_id,
            book_id: spec.book_id,
            currency: &spec.currency,
            amount,
            journal_id,
            accounting_date: spec.accounting_date,
        },
        &items,
    )
    .await?;
    let base = spec.amount + amount;
    let id = insert(
        tx,
        ctx,
        inv,
        Row {
            payment_id,
            party_id: &spec.party_id,
            registration: &registration,
            direction: "DEDUCTED_BY_CUSTOMER",
            section: &input.section,
            date: &spec.accounting_date,
            determination: None,
            base,
            amount,
            account_number: &receivable,
            certificate_ref: input.certificate_ref.as_deref(),
            journal_id,
            settlement_id,
        },
    )
    .await?;
    Ok(json!({
        "payment_withholding_id": id.to_string(),
        "section": input.section,
        "amount": format_money(&amount),
        "journal_id": journal_id.to_string(),
    }))
}

// ----------------------------------------------------------------------
// What becomes of an advance's tax
// ----------------------------------------------------------------------

/// The unused part of the tax withheld on one advance.
#[derive(Debug, Clone)]
pub struct LiveAdvance {
    pub id: Uuid,
    pub settlement_id: Uuid,
    pub accounting_date: String,
    pub certificate_number: Option<String>,
    pub amount: Decimal,
    pub base: Decimal,
}

fn money(row: &sea_orm::QueryResult, col: &str) -> Result<Decimal, SettlementError> {
    ru::req_str(row, col)?
        .parse()
        .map_err(|_| SettlementError::dependency(format!("{col}_decode")))
}

/// The party's advances under a section whose tax no bill has fully used, the
/// oldest first. `lock` holds them for the rest of a write.
pub async fn live_advances(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    party_id: &Uuid,
    section: &str,
    lock: bool,
) -> Result<Vec<LiveAdvance>, SettlementError> {
    let used = |col: &str| {
        format!(
            "COALESCE((SELECT SUM(CASE e.kind WHEN 'CONSUMED' THEN e.{col} \
                                              WHEN 'RELEASED' THEN -e.{col} ELSE 0 END) \
                       FROM payment_withholding_events e \
                       WHERE e.payment_withholding_id = w.payment_withholding_id), 0)"
        )
    };
    let rows = tx
        .query_all(ru::stmt(
            &format!(
                "SELECT w.payment_withholding_id::text AS id, \
                        w.settlement_id::text AS settlement_id, \
                        w.accounting_date::text AS accounting_date, w.certificate_number, \
                        (w.amount - {})::text AS amount, (w.base - {})::text AS base \
                 FROM payment_withholdings w \
                 WHERE w.entity_id = $1::uuid AND w.party_id = $2::uuid AND w.section = $3 \
                   AND w.direction = 'DEDUCT' \
                   AND NOT EXISTS (SELECT 1 FROM payment_withholding_events r \
                                   WHERE r.payment_withholding_id = w.payment_withholding_id \
                                     AND r.kind = 'REVERSED') \
                 ORDER BY w.accounting_date, w.created_at, w.payment_withholding_id{}",
                used("amount"),
                used("base"),
                if lock { " FOR UPDATE OF w" } else { "" },
            ),
            vec![
                entity_id.to_string().into(),
                party_id.to_string().into(),
                section.into(),
            ],
        ))
        .await
        .map_err(SettlementError::storage)?;
    let mut out = Vec::new();
    for row in &rows {
        let live = LiveAdvance {
            id: ru::req_uuid(row, "id")?,
            settlement_id: ru::req_uuid(row, "settlement_id")?,
            accounting_date: ru::req_str(row, "accounting_date")?,
            certificate_number: ru::opt_str(row, "certificate_number")?,
            amount: money(row, "amount")?,
            base: money(row, "base")?,
        };
        if live.amount > Decimal::ZERO {
            out.push(live);
        }
    }
    Ok(out)
}

/// A part of an advance's tax one bill uses.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Take {
    pub id: Uuid,
    pub settlement_id: Uuid,
    pub amount: Decimal,
    pub base: Decimal,
}

/// Which advances cover `needed`, the oldest first (requirement 9.2). An
/// advance used up gives all of its base; a part gives its share, rounded down,
/// so the rest is never counted as less than it is.
pub fn plan_offset(advances: &[LiveAdvance], needed: Decimal) -> Vec<Take> {
    let mut left = needed;
    let mut takes = Vec::new();
    for advance in advances {
        let amount = advance.amount.min(left);
        if amount <= Decimal::ZERO {
            break;
        }
        let base = if amount == advance.amount {
            advance.base
        } else {
            (advance.base * amount / advance.amount)
                .round_dp_with_strategy(4, RoundingStrategy::ToZero)
        };
        left -= amount;
        takes.push(Take {
            id: advance.id,
            settlement_id: advance.settlement_id,
            amount,
            base,
        });
    }
    takes
}

/// Append one event to an advance's tax. The caller holds the advance's row.
#[allow(clippy::too_many_arguments)]
pub async fn append_event(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    command_id: &Uuid,
    payment_withholding_id: &Uuid,
    kind: &str,
    amount: &Decimal,
    base: &Decimal,
    document_withholding_id: Option<&Uuid>,
    releases_event_id: Option<&Uuid>,
    journal_id: Option<Uuid>,
) -> Result<(), SettlementError> {
    let id = payment_withholding_id.to_string();
    let event_id = effect_identity(
        command_id,
        &format!("payment-withholding-event:{kind}:{id}"),
    );
    tx.execute(ru::stmt(
        "INSERT INTO payment_withholding_events \
         (event_id, entity_id, payment_withholding_id, seq, kind, amount, base, \
          document_withholding_id, releases_event_id, journal_id, command_id) \
         SELECT $1::uuid, $2::uuid, $3::uuid, \
                COALESCE((SELECT MAX(seq) FROM payment_withholding_events \
                          WHERE payment_withholding_id = $3::uuid), 0) + 1, \
                $4, $5::numeric, $6::numeric, $7::uuid, $8::uuid, $9::uuid, $10::uuid",
        vec![
            event_id.to_string().into(),
            entity_id.to_string().into(),
            id.into(),
            kind.into(),
            format_money(amount).into(),
            format_money(base).into(),
            document_withholding_id.map(|v| v.to_string()).into(),
            releases_event_id.map(|v| v.to_string()).into(),
            journal_id.map(|v| v.to_string()).into(),
            command_id.to_string().into(),
        ],
    ))
    .await
    .map_err(SettlementError::storage)?;
    Ok(())
}

/// One use of an advance's tax that still stands.
#[derive(Debug, Clone)]
pub struct Consumption {
    pub event_id: Uuid,
    pub payment_withholding_id: Uuid,
    pub settlement_id: Uuid,
    pub amount: Decimal,
    pub base: Decimal,
    pub journal_id: Option<Uuid>,
}

/// What a bill's withholding row still uses of advances.
pub async fn standing_consumptions(
    tx: &DatabaseTransaction,
    document_withholding_id: &Uuid,
) -> Result<Vec<Consumption>, SettlementError> {
    let rows = tx
        .query_all(ru::stmt(
            "SELECT e.event_id::text AS event_id, \
                    e.payment_withholding_id::text AS payment_withholding_id, \
                    w.settlement_id::text AS settlement_id, e.amount::text AS amount, \
                    e.base::text AS base, e.journal_id::text AS journal_id \
             FROM payment_withholding_events e \
             JOIN payment_withholdings w \
               ON w.payment_withholding_id = e.payment_withholding_id \
             WHERE e.document_withholding_id = $1::uuid AND e.kind = 'CONSUMED' \
               AND NOT EXISTS (SELECT 1 FROM payment_withholding_events r \
                               WHERE r.releases_event_id = e.event_id) \
             ORDER BY e.payment_withholding_id FOR UPDATE OF w",
            vec![document_withholding_id.to_string().into()],
        ))
        .await
        .map_err(SettlementError::storage)?;
    rows.iter()
        .map(|r| {
            Ok(Consumption {
                event_id: ru::req_uuid(r, "event_id")?,
                payment_withholding_id: ru::req_uuid(r, "payment_withholding_id")?,
                settlement_id: ru::req_uuid(r, "settlement_id")?,
                amount: money(r, "amount")?,
                base: money(r, "base")?,
                journal_id: ru::opt_uuid(r, "journal_id")?,
            })
        })
        .collect()
}

// ----------------------------------------------------------------------
// Reversal and correction (requirement 9.5)
// ----------------------------------------------------------------------

struct Frozen {
    id: Uuid,
    direction: String,
    section: String,
    amount: Decimal,
    base: Decimal,
    certificate_ref: Option<String>,
    journal_id: Uuid,
    settlement_id: Uuid,
}

async fn frozen(
    tx: &DatabaseTransaction,
    payment_id: &Uuid,
    lock: bool,
) -> Result<Option<Frozen>, SettlementError> {
    let row = tx
        .query_one(ru::stmt(
            &format!(
                "SELECT payment_withholding_id::text AS id, direction, section, \
                        amount::text AS amount, base::text AS base, certificate_ref, \
                        journal_id::text AS journal_id, settlement_id::text AS settlement_id \
                 FROM payment_withholdings WHERE payment_id = $1::uuid{}",
                if lock { " FOR UPDATE" } else { "" }
            ),
            vec![payment_id.to_string().into()],
        ))
        .await
        .map_err(SettlementError::storage)?;
    row.map(|r| {
        Ok(Frozen {
            id: ru::req_uuid(&r, "id")?,
            direction: ru::req_str(&r, "direction")?,
            section: ru::req_str(&r, "section")?,
            amount: money(&r, "amount")?,
            base: money(&r, "base")?,
            certificate_ref: ru::opt_str(&r, "certificate_ref")?,
            journal_id: ru::req_uuid(&r, "journal_id")?,
            settlement_id: ru::req_uuid(&r, "settlement_id")?,
        })
    })
    .transpose()
}

/// The withholding a corrected payment carries forward when the correction says
/// nothing about it.
pub async fn carried(
    tx: &DatabaseTransaction,
    payment_id: &Uuid,
) -> Result<Option<WithholdingInput>, SettlementError> {
    Ok(frozen(tx, payment_id, false).await?.map(|f| {
        let by_customer = f.direction == "DEDUCTED_BY_CUSTOMER";
        WithholdingInput {
            section: f.section,
            withheld_amount: by_customer.then_some(f.amount),
            certificate_ref: f.certificate_ref,
        }
    }))
}

/// Refuse to reverse an advance whose tax a bill still uses: the bill would owe
/// the tax again and nothing would say so.
pub async fn refuse_if_consumed(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    payment_id: &Uuid,
) -> Result<(), SettlementError> {
    let Some(row) = frozen(tx, payment_id, true).await? else {
        return Ok(());
    };
    let standing = tx
        .query_one(ru::stmt(
            "SELECT 1 AS present FROM payment_withholding_events e \
             WHERE e.entity_id = $1::uuid AND e.payment_withholding_id = $2::uuid \
               AND e.kind = 'CONSUMED' \
               AND NOT EXISTS (SELECT 1 FROM payment_withholding_events r \
                               WHERE r.releases_event_id = e.event_id) LIMIT 1",
            vec![entity_id.to_string().into(), row.id.to_string().into()],
        ))
        .await
        .map_err(SettlementError::storage)?;
    if standing.is_some() {
        return Err(SettlementError::forbidden("advance_withholding_consumed"));
    }
    Ok(())
}

/// Undo the tax of a payment or receipt being reversed: the mirrored leg, the
/// source ended, and the event that takes the row out of every total.
pub async fn on_reversed(
    tx: &DatabaseTransaction,
    ctx: &ResolvedExecutionContext,
    inv: &Invocation,
    payment: &PaymentRecord,
    accounting_date: &AccountingDate,
) -> Result<(), SettlementError> {
    let Some(row) = frozen(tx, &payment.payment_id, true).await? else {
        return Ok(());
    };
    let mirror = load_journal_mirror(tx, &row.journal_id).await?;
    if mirror.is_empty() {
        return Err(SettlementError::dependency(format!(
            "journal_lines_missing:{}",
            row.journal_id
        )));
    }
    let (journal_id, _) = commit_journal(
        tx,
        inv,
        payment.book_id,
        accounting_date,
        &format!("Reversal of TDS {} on {}", row.section, payment.source_ref),
        mirror,
        &format!("pay:{}#void-withholding", payment.payment_id),
    )
    .await?;
    if row.direction == "DEDUCT" {
        payables::withholding::release(
            tx,
            ctx,
            inv,
            &row.settlement_id,
            None,
            journal_id,
            accounting_date,
            true,
        )
        .await?;
    } else {
        receivables::withholding::release(
            tx,
            ctx,
            inv,
            &row.settlement_id,
            payment.book_id,
            accounting_date,
        )
        .await?;
    }
    append_event(
        tx,
        &ctx.entity_id(),
        &inv.command_id,
        &row.id,
        "REVERSED",
        &row.amount,
        &row.base,
        None,
        None,
        Some(journal_id),
    )
    .await
}

#[cfg(test)]
mod tests {
    use super::*;

    fn advance(n: u128, amount: i64, base: i64) -> LiveAdvance {
        LiveAdvance {
            id: Uuid::from_u128(n),
            settlement_id: Uuid::from_u128(n + 100),
            accounting_date: "2026-06-01".into(),
            certificate_number: None,
            amount: Decimal::from(amount),
            base: Decimal::from(base),
        }
    }

    #[test]
    fn the_whole_is_the_cash_and_the_tax_on_it() {
        let whole = |cash: i64, rate: &str| whole_of(Decimal::from(cash), rate);
        assert_eq!(whole(900, "10").unwrap(), Decimal::from(1000));
        assert_eq!(whole(100, "0").unwrap(), Decimal::from(100));
        assert_eq!(whole(100, "7").unwrap(), Decimal::new(1_075_269, 4));
        assert_eq!(
            whole(100, "100").unwrap_err().reason(),
            "withholding_rate_leaves_nothing"
        );
    }

    #[test]
    fn an_offset_uses_the_oldest_advance_first_and_no_more_than_is_needed() {
        let advances = [advance(1, 100, 1000), advance(2, 60, 600)];
        let takes = plan_offset(&advances, Decimal::from(130));
        assert_eq!(takes.len(), 2);
        assert_eq!(
            (takes[0].amount, takes[0].base),
            (Decimal::from(100), Decimal::from(1000))
        );
        assert_eq!(
            (takes[1].amount, takes[1].base),
            (Decimal::from(30), Decimal::from(300))
        );
        assert!(plan_offset(&advances, Decimal::ZERO).is_empty());
        let all = plan_offset(&advances, Decimal::from(1000));
        assert_eq!(
            all.iter().map(|t| t.amount).sum::<Decimal>(),
            Decimal::from(160)
        );
        // A share is rounded down to what the books can hold.
        let third = plan_offset(&[advance(3, 3, 100)], Decimal::ONE);
        assert_eq!(third[0].base, Decimal::new(333_333, 4));
    }
}
