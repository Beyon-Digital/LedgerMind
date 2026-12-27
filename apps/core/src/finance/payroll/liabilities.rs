//! What is owed to each authority for each month's payroll, and the record that
//! it was paid (requirement 8). What is due is never stored: it follows from the
//! posted runs, imported or computed alike.

use chrono::NaiveDate;
use rust_decimal::Decimal;
use sea_orm::{ConnectionTrait, DatabaseTransaction};
use serde_json::{json, Value};
use uuid::Uuid;

use super::rules::{due_on, on};
use super::setup::{self, paying_account, Role};
use super::{access, done, lock, month, month_end, month_words, note, pack, parsed, runs, today};
use crate::db::DbRegistry;
use crate::finance::authorization::{capability as cap, ResolvedExecutionContext};
use crate::finance::commands::error::CommandError;
use crate::finance::commands::uow::{self, Execution};
use crate::finance::commercial::documents::posting::{commit_journal, load_journal_mirror};
use crate::finance::context::AccountingDate;
use crate::finance::documents_out::{envelope, id, require, row, rows, stmt};
use crate::finance::reporting::cash_flow::primary_book;
use crate::render::format_money;

pub const OP_RECORD: &str = "payroll.liability.record_payment";
pub const OP_REVERSE: &str = "payroll.liability.reverse_payment";

const KIND: &str = "payroll_liability_payments";
const EFFECT: &str = "PAYROLL_LIABILITY_PAYMENT";

/// Who is paid what was kept back, and the employer's share.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Authority {
    Pf,
    Esi,
    Pt,
    Tds,
}

impl Authority {
    pub const ALL: [Authority; 4] = [Authority::Pf, Authority::Esi, Authority::Pt, Authority::Tds];

    pub fn as_str(self) -> &'static str {
        match self {
            Authority::Pf => "PF",
            Authority::Esi => "ESI",
            Authority::Pt => "PT",
            Authority::Tds => "TDS",
        }
    }

    pub fn parse(raw: &str) -> Option<Authority> {
        Authority::ALL.into_iter().find(|a| a.as_str() == raw)
    }

    pub(super) fn role(self) -> Role {
        match self {
            Authority::Pf => Role::PfPayable,
            Authority::Esi => Role::EsiPayable,
            Authority::Pt => Role::PtPayable,
            Authority::Tds => Role::TdsSalaryPayable,
        }
    }

    fn words(self) -> &'static str {
        match self {
            Authority::Pf => "PF",
            Authority::Esi => "ESI",
            Authority::Pt => "Professional tax",
            Authority::Tds => "Income tax on salaries",
        }
    }
}

/// What each authority is due and was paid, by month. `$1` entity.
pub const LIABILITIES: &str = "SELECT x.authority, x.period_month::text AS period_month, \
        SUM(x.due)::numeric(28,4)::text AS due, SUM(x.paid)::numeric(28,4)::text AS paid, \
        (SUM(x.due) - SUM(x.paid))::numeric(28,4)::text AS outstanding \
   FROM (SELECT v.authority, g.period_month, v.amount AS due, 0::numeric AS paid \
           FROM payroll_run_lines l JOIN payroll_runs g ON g.run_id = l.run_id \
          CROSS JOIN LATERAL (VALUES ('PF', l.pf_employee + l.pf_employer), \
                                     ('ESI', l.esi_employee + l.esi_employer), \
                                     ('PT', l.professional_tax), \
                                     ('TDS', l.income_tax)) v(authority, amount) \
          WHERE g.entity_id = $1::uuid AND g.state = 'POSTED' \
         UNION ALL \
         SELECT y.authority, y.period_month, 0::numeric, y.amount \
           FROM payroll_liability_payments y \
          WHERE y.entity_id = $1::uuid \
            AND NOT EXISTS (SELECT 1 FROM payroll_liability_payment_reversals v \
                             WHERE v.payment_id = y.payment_id)) x \
  GROUP BY x.authority, x.period_month \
 HAVING SUM(x.due) <> 0 OR SUM(x.paid) <> 0 \
  ORDER BY x.period_month DESC, x.authority";

/// The payments recorded, latest first. `$1` entity, `$2` limit.
pub const PAYMENTS: &str = "SELECT y.payment_id::text AS payment_id, y.authority, \
        y.period_month::text AS period_month, y.amount::text AS amount, \
        y.paid_on::text AS paid_on, y.bank_account_id::text AS bank_account_id, \
        b.display_name AS bank_account_name, y.challan_reference, \
        y.journal_id::text AS journal_id, v.reversed_on::text AS reversed_on, \
        v.reason AS reversal_reason \
   FROM payroll_liability_payments y \
   JOIN bank_accounts b ON b.bank_account_id = y.bank_account_id \
   LEFT JOIN payroll_liability_payment_reversals v ON v.payment_id = y.payment_id \
  WHERE y.entity_id = $1::uuid ORDER BY y.paid_on DESC, y.created_at DESC, y.payment_id LIMIT $2";

/// Behind every payment to an authority and every reversal of a run. Taken last.
pub(super) async fn lock_paid(
    tx: &DatabaseTransaction,
    entity_id: Uuid,
) -> Result<(), CommandError> {
    lock(tx, "liabilities", entity_id).await
}

/// What an authority is due and was paid for a month.
pub(super) async fn standing(
    tx: &DatabaseTransaction,
    entity_id: Uuid,
    authority: Authority,
    first: NaiveDate,
) -> Result<(Decimal, Decimal), CommandError> {
    let month = first.to_string();
    let all = rows(tx, LIABILITIES, vec![id(&entity_id)]).await?;
    match all
        .iter()
        .find(|r| r["authority"] == authority.as_str() && r["period_month"] == month.as_str())
    {
        Some(found) => Ok((parsed(found, "due")?, parsed(found, "paid")?)),
        None => Ok((Decimal::ZERO, Decimal::ZERO)),
    }
}

/// Whether anything is outstanding, or paid in excess, for any month.
pub(super) async fn owes(
    tx: &DatabaseTransaction,
    entity_id: Uuid,
    authority: Authority,
) -> Result<bool, CommandError> {
    for found in rows(tx, LIABILITIES, vec![id(&entity_id)]).await? {
        let left: Decimal = parsed(&found, "outstanding")?;
        if found["authority"] == authority.as_str() && !left.is_zero() {
            return Ok(true);
        }
    }
    Ok(false)
}

/// `payroll/liabilities` — by month, each with the day it is due where the
/// figures in use say one.
pub(super) async fn show(
    tx: &DatabaseTransaction,
    entity_id: Uuid,
    most: i64,
) -> Result<Value, CommandError> {
    let reviewed = pack::in_use(tx, entity_id).await?;
    let mut items = rows(tx, LIABILITIES, vec![id(&entity_id)]).await?;
    for item in &mut items {
        let first: NaiveDate = parsed(item, "period_month")?;
        let due_date = reviewed.as_ref().and_then(|r| {
            let rules = on(&r.rules, month_end(first));
            let rule = rules.due.get(item["authority"].as_str()?)?;
            Some(due_on(rule, first).to_string())
        });
        item["due_date"] = json!(due_date);
    }
    // Soonest first; those without a known day after them, by month.
    items.sort_by_key(|i| {
        let of = |key: &str| i[key].as_str().unwrap_or("9999").to_string();
        (of("due_date"), of("period_month"))
    });
    let payments = rows(tx, PAYMENTS, vec![id(&entity_id), most.into()]).await?;
    Ok(json!({"items": items, "payments": payments}))
}

/// `payroll.liability.record_payment` input.
#[derive(Debug, Clone)]
pub struct RecordSpec {
    pub authority: Authority,
    /// `YYYY-MM`, the month the wages were for.
    pub month: String,
    pub amount: Decimal,
    pub paid_on: NaiveDate,
    pub bank_account_id: Uuid,
    pub challan_reference: String,
}

/// `payroll.liability.record_payment` — an authority has been paid; book it.
pub async fn record(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
    spec: RecordSpec,
) -> Result<Execution, CommandError> {
    access::require(ctx, cap::PAYROLL_READ)?;
    require(ctx, cap::PAYMENT_RECORD)?;
    let first = month(&spec.month).ok_or_else(|| CommandError::forbidden("month_invalid"))?;
    let challan = spec.challan_reference.trim().to_string();
    if challan.chars().count() > 64 {
        return Err(CommandError::forbidden("reference_too_long"));
    }
    if spec.amount <= Decimal::ZERO || spec.amount.normalize().scale() > 2 {
        return Err(CommandError::forbidden("amount_invalid"));
    }
    let payload = json!({"authority": spec.authority.as_str(), "month": spec.month,
        "amount": format_money(&spec.amount), "paid_on": spec.paid_on.to_string(),
        "bank_account_id": spec.bank_account_id.to_string(), "challan_reference": challan});
    let env = envelope(ctx, OP_RECORD, idempotency_key, payload, None);
    uow::execute(registry, ctx, env, move |tx, inv| {
        Box::pin(async move {
            let entity_id = inv.envelope.entity_id;
            if spec.paid_on > today(tx, entity_id).await? {
                return Err(CommandError::forbidden("paid_on_in_the_future"));
            }
            lock_paid(tx, entity_id).await?;
            let (_, bank) = paying_account(tx, entity_id, spec.bank_account_id).await?;
            let (due, paid) = standing(tx, entity_id, spec.authority, first).await?;
            if spec.amount > due - paid {
                return Err(CommandError::forbidden("amount_exceeds_outstanding"));
            }
            let role = spec.authority.role();
            let payable = setup::current(tx, entity_id)
                .await?
                .and_then(|s| s.accounts.get(&role).cloned())
                .ok_or_else(|| {
                    CommandError::forbidden(format!("account_not_chosen:{}", role.as_str()))
                })?;
            let plan = [(payable, spec.amount), (bank, -spec.amount)];
            let words = format!("{} for {}", spec.authority.words(), month_words(first));
            let (journal_id, _) = commit_journal(
                tx,
                &inv,
                primary_book(tx, entity_id).await?,
                &AccountingDate::from_naive(spec.paid_on),
                &words,
                runs::journal_lines(&plan),
                "payroll-liability",
            )
            .await?;
            let payment_id = inv.command_id;
            tx.execute(stmt(
                "INSERT INTO payroll_liability_payments \
                 (payment_id, entity_id, authority, period_month, amount, paid_on, \
                  bank_account_id, challan_reference, journal_id, created_command_id, \
                  created_by_id) \
                 VALUES ($1::uuid, $2::uuid, $3, $4::date, $5::numeric, $6::date, $7::uuid, $8, \
                         $9::uuid, $10::uuid, $11::uuid)",
                vec![
                    id(&payment_id),
                    id(&entity_id),
                    spec.authority.as_str().into(),
                    first.to_string().into(),
                    spec.amount.to_string().into(),
                    spec.paid_on.to_string().into(),
                    id(&spec.bank_account_id),
                    challan.into(),
                    id(&journal_id),
                    id(&inv.command_id),
                    id(&inv.context.principal().id()),
                ],
            ))
            .await?;
            Ok(done(
                KIND,
                EFFECT,
                payment_id,
                json!({"payment_id": payment_id.to_string()}),
            ))
        })
    })
    .await
}

/// `payroll.liability.reverse_payment` — recorded in error, or not accepted: the
/// exact opposite of its journal, and it is due again.
pub async fn reverse(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
    payment_id: Uuid,
    reversed_on: NaiveDate,
    reason: &str,
) -> Result<Execution, CommandError> {
    access::require(ctx, cap::PAYROLL_READ)?;
    require(ctx, cap::PAYMENT_RECORD)?;
    let reason = note(reason)?.ok_or_else(|| CommandError::forbidden("reason_required"))?;
    let payload = json!({"payment_id": payment_id.to_string(),
        "reversed_on": reversed_on.to_string(), "reason": reason});
    let target = Some((KIND, payment_id.to_string()));
    let env = envelope(ctx, OP_REVERSE, idempotency_key, payload, target);
    uow::execute(registry, ctx, env, move |tx, inv| {
        Box::pin(async move {
            let entity_id = inv.envelope.entity_id;
            lock_paid(tx, entity_id).await?;
            let found = row(
                tx,
                "SELECT y.paid_on::text AS paid_on, y.journal_id::text AS journal_id, \
                        EXISTS (SELECT 1 FROM payroll_liability_payment_reversals v \
                                 WHERE v.payment_id = y.payment_id) AS reversed \
                   FROM payroll_liability_payments y \
                  WHERE y.entity_id = $1::uuid AND y.payment_id = $2::uuid",
                vec![id(&entity_id), id(&payment_id)],
            )
            .await?
            .ok_or_else(|| CommandError::not_found(KIND, payment_id))?;
            if found["reversed"] == json!(true) {
                return Err(CommandError::forbidden("payment_already_reversed"));
            }
            let paid_on: NaiveDate = parsed(&found, "paid_on")?;
            if reversed_on < paid_on {
                return Err(CommandError::forbidden("reversal_before_the_payment"));
            }
            let original: Uuid = parsed(&found, "journal_id")?;
            let (journal_id, _) = commit_journal(
                tx,
                &inv,
                primary_book(tx, entity_id).await?,
                &AccountingDate::from_naive(reversed_on),
                "Reversal of a payroll payment to an authority",
                load_journal_mirror(tx, &original).await?,
                "payroll-liability-reversal",
            )
            .await?;
            tx.execute(stmt(
                "INSERT INTO payroll_liability_payment_reversals \
                 (payment_id, reversed_on, reason, reversal_journal_id, created_command_id, \
                  created_by_id) \
                 VALUES ($1::uuid, $2::date, $3, $4::uuid, $5::uuid, $6::uuid)",
                vec![
                    id(&payment_id),
                    reversed_on.to_string().into(),
                    reason.into(),
                    id(&journal_id),
                    id(&inv.command_id),
                    id(&inv.context.principal().id()),
                ],
            ))
            .await?;
            Ok(done(
                KIND,
                EFFECT,
                payment_id,
                json!({"payment_id": payment_id.to_string(), "reversed": true}),
            ))
        })
    })
    .await
}
