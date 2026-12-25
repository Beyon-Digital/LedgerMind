//! `tax.return.settle` and `tax.return.settlement.reverse`
//! (`india-gst-returns` requirement 8): a person records that the tax of a
//! filed GSTR-3B was paid, and one balanced journal clears it. The money moved
//! outside the app; nothing here releases a payment.
//!
//! The journal debits each output account by the tax discharged (credit set
//! off into it and cash paid for it), credits each input account by the credit
//! used from it, and credits the bank account by the cash paid with interest
//! and late fee. Its lines carry no tax, so it is no part of any return.

use std::collections::{BTreeSet, HashMap};

use chrono::NaiveDate;
use rust_decimal::Decimal;
use sea_orm::{ConnectionTrait, DatabaseTransaction, QueryResult};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use uuid::Uuid;

use super::calendar::return_ref;
use super::filing::{self, check_current, check_evidence, id_list, MAX_EVIDENCE};
use super::liability::{Liability, SetOff};
use super::reads;
use super::values::{Head, Heads};
use super::{
    col, lock_entity, registration, require_person, stmt, uuid_of, Registration, ReturnForm,
    TaxPeriod,
};
use crate::accounting::canonical::{self, LaneScope};
use crate::db::DbRegistry;
use crate::finance::authorization::ResolvedExecutionContext;
use crate::finance::commands::digest::effect_identity;
use crate::finance::commands::envelope::PostingScope;
use crate::finance::commands::types::{BusinessId, HandlerOutcome, NewEffect, OutcomeKind};
use crate::finance::commands::uow::{self, Invocation};
use crate::finance::commands::{CommandError, Execution};
use crate::finance::commercial::documents::posting::{
    commit_journal, journal_line, load_journal_mirror,
};
use crate::finance::context::AccountingDate;
use crate::tax::commands::{envelope, recorded, require_configure};
use crate::tax::profile::types::invalid;

pub const SETTLE_OPERATION: &str = "tax.return.settle";
pub const REVERSE_OPERATION: &str = "tax.return.settlement.reverse";
/// The most challans one settlement names.
const MAX_CHALLANS: usize = 10;
/// More than any payment, and small enough to add up safely.
const LARGEST: Decimal = Decimal::from_parts(1_000_000_000, 0, 0, false, 0);

/// The identifiers of one payment on the portal, as its receipt prints them.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct Challan {
    /// Common portal identification number.
    pub cpin: String,
    /// Challan identification number.
    pub cin: String,
    pub bank_reference: String,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Settle {
    pub registration_id: Uuid,
    pub period_start: String,
    pub period_months: i64,
    pub payment_date: NaiveDate,
    /// The bank or cash account the money left from; none when nothing was
    /// paid.
    #[serde(default)]
    pub cash_account_id: Option<Uuid>,
    #[serde(default)]
    pub challans: Vec<Challan>,
    pub evidence_ids: Vec<Uuid>,
    /// Tax paid in cash, reverse charge included.
    pub cash_paid: Heads,
    #[serde(default)]
    pub interest: Heads,
    #[serde(default)]
    pub interest_account_id: Option<Uuid>,
    #[serde(default)]
    pub late_fee: Heads,
    #[serde(default)]
    pub late_fee_account_id: Option<Uuid>,
    /// Compensation cess paid. The books have none, so only zero is accepted.
    #[serde(default)]
    pub cess: Decimal,
    /// Why the cash paid is not the cash computed.
    #[serde(default)]
    pub difference_reason: String,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Reverse {
    pub registration_id: Uuid,
    pub period_start: String,
    pub period_months: i64,
    pub settlement_id: Uuid,
    /// The day of the reversing entry.
    pub reversal_date: NaiveDate,
    pub reason: String,
}

/// What a settlement keeps of the computation it paid.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
pub struct Amounts {
    pub output_tax: Heads,
    pub reverse_charge: Heads,
    pub set_off: SetOff,
    pub cash_computed: Heads,
    pub cash_paid: Heads,
    pub interest: Heads,
    pub late_fee: Heads,
    /// The opening credit of the next period.
    pub closing_carry: Heads,
}

impl Amounts {
    fn of(l: &Liability, input: &Settle) -> Self {
        Amounts {
            output_tax: l.output_tax,
            reverse_charge: l.reverse_charge,
            set_off: l.set_off,
            cash_computed: l.cash,
            cash_paid: input.cash_paid,
            interest: input.interest,
            late_fee: input.late_fee,
            closing_carry: l.closing_credit,
        }
    }
}

/// The account numbers a settlement posts to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Accounts {
    pub output: [String; 3],
    /// Where tax we owe on purchases is held.
    pub reverse_charge: [String; 3],
    pub input: [String; 3],
    /// Whether an input account is really the payable one.
    pub input_role_fallback: bool,
    pub cash: Option<String>,
    pub interest: Option<String>,
    pub late_fee: Option<String>,
}

impl Accounts {
    /// The registration's own accounts, by the roles its pack names.
    fn of(map: &HashMap<String, String>) -> Result<Self, CommandError> {
        let role = |head: Head, suffix: &str| {
            map.get(&format!("{}_{suffix}", head.as_str().to_ascii_uppercase()))
                .cloned()
        };
        let mut fallback = false;
        let mut output = Vec::new();
        let mut reverse_charge = Vec::new();
        let mut input = Vec::new();
        for head in Head::ALL {
            let payable = role(head, "PAYABLE")
                .ok_or_else(|| CommandError::forbidden("payable_account_not_mapped"))?;
            reverse_charge.push(role(head, "RCM_PAYABLE").unwrap_or_else(|| payable.clone()));
            input.push(role(head, "INPUT").unwrap_or_else(|| {
                fallback = true;
                payable.clone()
            }));
            output.push(payable);
        }
        let three = |list: Vec<String>| {
            <[String; 3]>::try_from(list).map_err(|_| CommandError::dependency("tax_heads"))
        };
        Ok(Accounts {
            output: three(output)?,
            reverse_charge: three(reverse_charge)?,
            input: three(input)?,
            input_role_fallback: fallback,
            cash: None,
            interest: None,
            late_fee: None,
        })
    }
}

/// One line of the journal. Exactly one side is not zero.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Posting {
    pub account: String,
    pub debit: Decimal,
    pub credit: Decimal,
}

fn account(name: &Option<String>, field: &str) -> Result<String, CommandError> {
    name.clone()
        .ok_or_else(|| invalid(field, "choose the account this was paid from or charged to"))
}

/// The journal of a settlement (design 7.11). Cash for a head pays its reverse
/// charge first, which no credit can pay.
pub fn plan(a: &Amounts, accounts: &Accounts) -> Result<Vec<Posting>, CommandError> {
    let zero = Decimal::ZERO;
    let mut lines = Vec::new();
    let mut debit = |account: &str, amount: Decimal| {
        if amount > zero {
            lines.push(Posting {
                account: account.to_string(),
                debit: amount,
                credit: zero,
            });
        }
    };
    let set_off = a.set_off.against();
    for (i, head) in Head::ALL.into_iter().enumerate() {
        let paid = a.cash_paid.get(head);
        let own = paid.min(a.reverse_charge.get(head));
        debit(&accounts.output[i], set_off.get(head) + paid - own);
        debit(&accounts.reverse_charge[i], own);
    }
    let (interest, late_fee) = (a.interest.total(), a.late_fee.total());
    if interest > zero {
        debit(
            &account(&accounts.interest, "interest_account_id")?,
            interest,
        );
    }
    if late_fee > zero {
        debit(
            &account(&accounts.late_fee, "late_fee_account_id")?,
            late_fee,
        );
    }
    let mut credit = |account: &str, amount: Decimal| {
        if amount > zero {
            lines.push(Posting {
                account: account.to_string(),
                debit: zero,
                credit: amount,
            });
        }
    };
    let used = a.set_off.used();
    for (i, head) in Head::ALL.into_iter().enumerate() {
        credit(&accounts.input[i], used.get(head));
    }
    let cash = a.cash_paid.total() + interest + late_fee;
    if cash > zero {
        credit(&account(&accounts.cash, "cash_account_id")?, cash);
    }
    Ok(lines)
}

/// A settlement or the reversal of one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Settlement {
    pub settlement_id: Uuid,
    pub kind: String,
    pub reverses: Option<Uuid>,
    pub payment_date: NaiveDate,
    pub cash_account_id: Option<Uuid>,
    pub challans: Vec<Challan>,
    pub evidence_ids: Vec<Uuid>,
    pub amounts: Amounts,
    pub reason: String,
    pub input_role_fallback: bool,
    pub journal_id: Option<Uuid>,
    pub recorded_at: String,
    /// Another row took it back.
    pub reversed: bool,
}

impl Settlement {
    pub fn is_live(&self) -> bool {
        self.kind == "SETTLEMENT" && !self.reversed
    }

    pub fn to_json(&self) -> Value {
        let (paid, computed) = (self.amounts.cash_paid, self.amounts.cash_computed);
        json!({
            "settlement_id": self.settlement_id,
            "kind": self.kind,
            "reverses_settlement_id": self.reverses,
            "live": self.is_live(),
            "payment_date": self.payment_date.to_string(),
            "cash_account_id": self.cash_account_id,
            "challans": self.challans,
            "evidence_ids": self.evidence_ids,
            "amounts": self.amounts,
            "difference": paid - computed,
            "difference_reason": self.reason,
            "input_role_fallback": self.input_role_fallback,
            "journal_id": self.journal_id,
            "recorded_at": self.recorded_at,
        })
    }
}

fn from_row(row: &QueryResult) -> Result<Settlement, CommandError> {
    let id = |name: &str| -> Result<Option<Uuid>, CommandError> {
        col::<Option<String>>(row, name)?
            .map(|v| uuid_of(&v, name))
            .transpose()
    };
    fn decoded<T: serde::de::DeserializeOwned>(
        row: &QueryResult,
        name: &str,
    ) -> Result<T, CommandError> {
        serde_json::from_str(&col::<String>(row, name)?)
            .map_err(|_| CommandError::dependency(format!("{name}_decode")))
    }
    Ok(Settlement {
        settlement_id: uuid_of(&col::<String>(row, "settlement_id")?, "settlement_id")?,
        kind: col(row, "kind")?,
        reverses: id("reverses")?,
        payment_date: col(row, "payment_date")?,
        cash_account_id: id("cash_account_id")?,
        challans: decoded(row, "challans")?,
        evidence_ids: decoded(row, "evidence_ids")?,
        amounts: decoded(row, "amounts")?,
        reason: col(row, "difference_reason")?,
        input_role_fallback: col(row, "input_role_fallback")?,
        journal_id: id("journal_id")?,
        recorded_at: crate::render::format_utc_isoformat(col(row, "created_at")?),
        reversed: col(row, "reversed")?,
    })
}

/// Every settlement and reversal of a period, oldest first.
pub async fn history(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    registration_id: &Uuid,
    period: &TaxPeriod,
) -> Result<Vec<Settlement>, CommandError> {
    tx.query_all(stmt(
        "SELECT s.settlement_id::text AS settlement_id, s.kind, \
                s.reverses_settlement_id::text AS reverses, s.payment_date, \
                s.cash_account_id::text AS cash_account_id, s.challans::text AS challans, \
                array_to_json(s.evidence_ids)::text AS evidence_ids, s.amounts::text AS amounts, \
                s.difference_reason, s.input_role_fallback, s.journal_id::text AS journal_id, \
                s.created_at, \
                EXISTS (SELECT 1 FROM tax_return_settlements r \
                        WHERE r.reverses_settlement_id = s.settlement_id) AS reversed \
         FROM tax_return_settlements s \
         WHERE s.entity_id = $1::uuid AND s.registration_id = $2::uuid \
           AND s.period_start = $3 AND s.period_months = $4::smallint \
         ORDER BY s.created_at, s.settlement_id",
        vec![
            entity_id.to_string().into(),
            registration_id.to_string().into(),
            period.start_text().into(),
            i32::try_from(period.months()).unwrap_or_default().into(),
        ],
    ))
    .await
    .map_err(CommandError::storage)?
    .iter()
    .map(from_row)
    .collect()
}

/// The settlement of a period that stands.
pub async fn live(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    registration_id: &Uuid,
    period: &TaxPeriod,
) -> Result<Option<Settlement>, CommandError> {
    Ok(history(tx, entity_id, registration_id, period)
        .await?
        .into_iter()
        .find(Settlement::is_live))
}

/// Whether another registration posts to any of these accounts.
async fn are_shared(
    tx: &DatabaseTransaction,
    own: &Registration,
    accounts: &[String],
) -> Result<bool, CommandError> {
    let row = tx
        .query_one(stmt(
            "SELECT 1 AS present FROM tenant_tax_registrations r, \
                    jsonb_each_text(r.account_map) AS m(role, account) \
             WHERE r.id <> $1::uuid AND r.pack_id = 'in-gst' \
               AND m.account = ANY($2::text[]) LIMIT 1",
            vec![own.id.to_string().into(), accounts.to_vec().into()],
        ))
        .await
        .map_err(CommandError::storage)?;
    Ok(row.is_some())
}

/// What the books hold as input credit once a period is settled: the balance
/// of the registration's input accounts at its end, and every settlement up to
/// it whenever that was paid. `None` when the accounts cannot tell: another
/// registration may share them, or credit has no account of its own.
pub async fn credit_in_books(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    own: &Registration,
    period: &TaxPeriod,
) -> Result<Option<Heads>, CommandError> {
    let lane = canonical::scope(tx).await.map_err(CommandError::storage)?;
    let accounts = Accounts::of(&own.account_map);
    let accounts = match accounts {
        Ok(a) if !a.input_role_fallback && !matches!(lane, LaneScope::Legacy) => a,
        _ => return Ok(None),
    };
    if !own.sole && are_shared(tx, own, &accounts.input).await? {
        return Ok(None);
    }
    let distinct: BTreeSet<&String> = accounts.input.iter().collect();
    if distinct.len() != accounts.input.len() {
        return Ok(None);
    }
    let mut out = Heads::default();
    for row in tx
        .query_all(stmt(
            "SELECT l.account_number, \
                    SUM(l.functional_debit - l.functional_credit)::text AS balance \
             FROM book_journal_lines l \
             LEFT JOIN tax_return_settlements s \
                  ON s.journal_id = l.journal_id AND s.entity_id = $1::uuid \
             WHERE l.book_id = $2::uuid AND l.account_number = ANY($3::text[]) \
               AND CASE WHEN s.settlement_id IS NULL THEN l.accounting_date <= $4 \
                        ELSE s.period_start <= $5 END \
             GROUP BY l.account_number",
            vec![
                entity_id.to_string().into(),
                lane.canonical_book().to_string().into(),
                accounts.input.to_vec().into(),
                period.end().into(),
                period.start_text().into(),
            ],
        ))
        .await
        .map_err(CommandError::storage)?
    {
        let number: String = col(&row, "account_number")?;
        let balance: Decimal = col::<String>(&row, "balance")?
            .parse()
            .map_err(|_| CommandError::dependency("balance_decode"))?;
        for (i, head) in Head::ALL.into_iter().enumerate() {
            if accounts.input[i] == number {
                out.set(head, balance);
            }
        }
    }
    Ok(Some(out))
}

// ----------------------------------------------------------------------
// Commands
// ----------------------------------------------------------------------

fn check_money(field: &str, v: &Heads) -> Result<(), CommandError> {
    if v.has_negative() || v.map(|x| x.round_dp(4)) != *v || v.total() >= LARGEST {
        return Err(invalid(
            field,
            "an amount is not negative and has at most four decimal places",
        ));
    }
    Ok(())
}

/// What can be refused without reading anything.
fn check_input(input: &Settle, today: NaiveDate) -> Result<(), CommandError> {
    if !input.cess.is_zero() {
        return Err(CommandError::forbidden("cess_unsupported"));
    }
    for (field, v) in [
        ("cash_paid", &input.cash_paid),
        ("interest", &input.interest),
        ("late_fee", &input.late_fee),
    ] {
        check_money(field, v)?;
    }
    if input.payment_date > today {
        return Err(invalid("payment_date", "a payment is not in the future"));
    }
    let distinct: BTreeSet<&Uuid> = input.evidence_ids.iter().collect();
    if !(1..=MAX_EVIDENCE).contains(&input.evidence_ids.len())
        || distinct.len() != input.evidence_ids.len()
    {
        return Err(invalid(
            "evidence_ids",
            "attach the challan or receipt: 1 to 10 different documents",
        ));
    }
    let long = |c: &Challan| {
        [&c.cpin, &c.cin, &c.bank_reference]
            .iter()
            .any(|s| s.chars().count() > 50)
    };
    if input.challans.len() > MAX_CHALLANS || input.challans.iter().any(long) {
        return Err(invalid(
            "challans",
            "at most 10 challans, with identifiers of at most 50 characters",
        ));
    }
    if input.difference_reason.chars().count() > 500 {
        return Err(invalid("difference_reason", "at most 500 characters"));
    }
    Ok(())
}

/// The number of an active chart account of one type that no sub-ledger
/// controls.
async fn chart_account(
    tx: &DatabaseTransaction,
    id: Option<Uuid>,
    field: &str,
    kind: &str,
) -> Result<Option<String>, CommandError> {
    let Some(id) = id else { return Ok(None) };
    let row = tx
        .query_one(stmt(
            "SELECT c.account_number, c.account_type, \
                    c.is_active AND NOT EXISTS ( \
                        SELECT 1 FROM account_role_mappings m \
                        WHERE m.account_id = c.id \
                          AND m.account_role IN ('AR_CONTROL', 'AP_CONTROL')) AS usable \
             FROM chart_of_accounts c WHERE c.id = $1::uuid",
            vec![id.to_string().into()],
        ))
        .await
        .map_err(CommandError::storage)?
        .ok_or_else(|| CommandError::not_found("chart_of_accounts", id))?;
    if !col::<bool>(&row, "usable")? || col::<String>(&row, "account_type")? != kind {
        let wanted = kind.to_ascii_lowercase();
        return Err(invalid(
            field,
            &format!("choose an active {wanted} account"),
        ));
    }
    Ok(Some(col(&row, "account_number")?))
}

/// The book returns are kept in, which has to be the caller's.
async fn book(
    tx: &DatabaseTransaction,
    ctx: &ResolvedExecutionContext,
) -> Result<Uuid, CommandError> {
    let lane = canonical::scope(tx).await.map_err(CommandError::storage)?;
    let wanted = ctx
        .book_id()
        .ok_or_else(|| CommandError::forbidden("book_unresolved"))?;
    if matches!(lane, LaneScope::Legacy) || lane.canonical_book() != wanted {
        return Err(CommandError::forbidden("book_is_not_the_tax_book"));
    }
    Ok(wanted)
}

struct Row<'r> {
    settlement_id: Uuid,
    reverses: Option<Uuid>,
    payment_date: NaiveDate,
    cash_account_id: Option<Uuid>,
    challans: &'r [Challan],
    evidence_ids: &'r [Uuid],
    amounts: &'r Amounts,
    reason: &'r str,
    input_role_fallback: bool,
    journal_id: Option<Uuid>,
}

async fn insert(
    tx: &DatabaseTransaction,
    inv: &Invocation,
    own: &Registration,
    period: &TaxPeriod,
    row: &Row<'_>,
) -> Result<(), CommandError> {
    let encode = |v: Result<Value, serde_json::Error>| {
        v.map(|v| v.to_string())
            .map_err(|_| CommandError::dependency("settlement_encode"))
    };
    let optional = |id: Option<Uuid>| id.map(|v| v.to_string());
    let kind = if row.reverses.is_some() {
        "REVERSAL"
    } else {
        "SETTLEMENT"
    };
    tx.execute(stmt(
        "INSERT INTO tax_return_settlements \
         (settlement_id, entity_id, registration_id, period_start, period_months, kind, \
          reverses_settlement_id, payment_date, cash_account_id, challans, evidence_ids, \
          amounts, difference_reason, input_role_fallback, journal_id, created_by, command_id) \
         VALUES ($1::uuid, $2::uuid, $3::uuid, $4, $5::smallint, $6, $7::uuid, $8, $9::uuid, \
                 $10::jsonb, $11::text[]::uuid[], $12::jsonb, $13, $14, $15::uuid, $16::uuid, \
                 $17::uuid)",
        vec![
            row.settlement_id.to_string().into(),
            inv.context.entity_id().to_string().into(),
            own.id.to_string().into(),
            period.start_text().into(),
            i32::try_from(period.months()).unwrap_or_default().into(),
            kind.into(),
            optional(row.reverses).into(),
            row.payment_date.into(),
            optional(row.cash_account_id).into(),
            encode(serde_json::to_value(row.challans))?.into(),
            id_list(row.evidence_ids.iter()),
            encode(serde_json::to_value(row.amounts))?.into(),
            row.reason.to_string().into(),
            row.input_role_fallback.into(),
            optional(row.journal_id).into(),
            inv.context.principal().id().to_string().into(),
            inv.command_id.to_string().into(),
        ],
    ))
    .await
    .map_err(CommandError::storage)?;
    Ok(())
}

async fn record(
    tx: &DatabaseTransaction,
    inv: &Invocation,
    input: &Settle,
    period: &TaxPeriod,
    today: NaiveDate,
) -> Result<Value, CommandError> {
    let entity_id = inv.context.entity_id();
    lock_entity(tx, &entity_id).await?;
    let own = registration(tx, &input.registration_id).await?;
    let form = ReturnForm::Gstr3b;
    let filed = filing::of(tx, &entity_id, &own.id, form, period)
        .await?
        .ok_or_else(|| CommandError::forbidden("not_filed"))?;
    if live(tx, &entity_id, &own.id, period).await?.is_some() {
        return Err(CommandError::forbidden("already_settled"));
    }
    let version = Some(filed.version);
    let now = reads::current(tx, &entity_id, own.clone(), form, *period, version, today)
        .await?
        .ok_or_else(|| CommandError::dependency("filed_version_missing"))?;
    check_current(&now)?;
    let liability = now
        .version
        .payload
        .liability
        .as_ref()
        .ok_or_else(|| CommandError::dependency("return_liability_missing"))?;
    let amounts = Amounts::of(liability, input);
    let reason = input.difference_reason.trim();
    if amounts.cash_paid != amounts.cash_computed && reason.is_empty() {
        return Err(CommandError::forbidden("difference_reason_required"));
    }
    check_evidence(tx, &inv.context, &input.evidence_ids).await?;
    let book_id = book(tx, &inv.context).await?;
    let mut accounts = Accounts::of(&own.account_map)?;
    accounts.cash = chart_account(tx, input.cash_account_id, "cash_account_id", "ASSET").await?;
    accounts.interest = chart_account(
        tx,
        input.interest_account_id,
        "interest_account_id",
        "EXPENSE",
    )
    .await?;
    accounts.late_fee = chart_account(
        tx,
        input.late_fee_account_id,
        "late_fee_account_id",
        "EXPENSE",
    )
    .await?;
    if accounts
        .cash
        .as_ref()
        .is_some_and(|c| own.account_map.values().any(|tax| tax == c))
    {
        return Err(invalid(
            "cash_account_id",
            "choose the bank or cash account the money left from",
        ));
    }
    let lines: Vec<Value> = plan(&amounts, &accounts)?
        .iter()
        .map(|l| journal_line(&l.account, &l.debit, &l.credit))
        .collect();
    let journal_id = if lines.is_empty() {
        None
    } else {
        let description = format!("GST paid for {} ({})", period.label(), own.gstin);
        let on = AccountingDate::from_naive(input.payment_date);
        let key = "tax-settlement";
        let (id, _) = commit_journal(tx, inv, book_id, &on, &description, lines, key).await?;
        Some(id)
    };
    let settlement_id = effect_identity(&inv.command_id, "tax-settlement");
    let row = Row {
        settlement_id,
        reverses: None,
        payment_date: input.payment_date,
        cash_account_id: input.cash_account_id,
        challans: &input.challans,
        evidence_ids: &input.evidence_ids,
        amounts: &amounts,
        reason,
        input_role_fallback: accounts.input_role_fallback,
        journal_id,
    };
    insert(tx, inv, &own, period, &row).await?;
    Ok(json!({
        "settlement_id": settlement_id,
        "registration_id": own.id.to_string(),
        "period": period.label(),
        "period_start": period.start_text(),
        "period_months": period.months(),
        "version": filed.version,
        "journal_id": journal_id,
        "amounts": amounts,
        "difference": amounts.cash_paid - amounts.cash_computed,
        "input_role_fallback": accounts.input_role_fallback,
    }))
}

async fn record_reversal(
    tx: &DatabaseTransaction,
    inv: &Invocation,
    input: &Reverse,
    period: &TaxPeriod,
) -> Result<Value, CommandError> {
    let entity_id = inv.context.entity_id();
    lock_entity(tx, &entity_id).await?;
    let own = registration(tx, &input.registration_id).await?;
    let found = history(tx, &entity_id, &own.id, period)
        .await?
        .into_iter()
        .find(|s| s.settlement_id == input.settlement_id && s.kind == "SETTLEMENT")
        .ok_or_else(|| CommandError::not_found("tax_settlement", input.settlement_id))?;
    if found.reversed {
        return Err(CommandError::forbidden("already_reversed"));
    }
    if input.reversal_date < found.payment_date {
        return Err(invalid(
            "reversal_date",
            "a reversal is not before the entry it takes back",
        ));
    }
    let book_id = book(tx, &inv.context).await?;
    let journal_id = match &found.journal_id {
        None => None,
        Some(original) => {
            let lines = load_journal_mirror(tx, original).await?;
            let description = format!(
                "Reversal of GST paid for {} ({})",
                period.label(),
                own.gstin
            );
            let on = AccountingDate::from_naive(input.reversal_date);
            let key = "tax-settlement-reversal";
            let (id, _) = commit_journal(tx, inv, book_id, &on, &description, lines, key).await?;
            Some(id)
        }
    };
    let reversal_id = effect_identity(&inv.command_id, "tax-settlement-reversal");
    let row = Row {
        settlement_id: reversal_id,
        reverses: Some(found.settlement_id),
        payment_date: input.reversal_date,
        cash_account_id: found.cash_account_id,
        challans: &found.challans,
        evidence_ids: &found.evidence_ids,
        amounts: &found.amounts,
        reason: input.reason.trim(),
        input_role_fallback: found.input_role_fallback,
        journal_id,
    };
    insert(tx, inv, &own, period, &row).await?;
    Ok(json!({
        "settlement_id": reversal_id,
        "reverses_settlement_id": found.settlement_id,
        "registration_id": own.id.to_string(),
        "period": period.label(),
        "journal_id": journal_id,
    }))
}

/// The settlement row and, when one was posted, its journal.
fn outcome(result: Value) -> HandlerOutcome {
    let text = |name: &str| result[name].as_str().unwrap_or_default().to_string();
    let (settlement, journal) = (text("settlement_id"), text("journal_id"));
    let mut out = recorded("TAX_SETTLEMENT", "tax-settlement", &settlement, result);
    if !journal.is_empty() {
        out.business_ids.push(BusinessId {
            kind: "journal".into(),
            id: journal.clone(),
        });
        out.effects.push(NewEffect {
            effect_kind: "BOOK_JOURNAL".into(),
            effect_key: "journal:0".into(),
            target_book_id: None,
            target: Some(journal.clone()),
            request_digest: None,
            outcome: OutcomeKind::Succeeded,
            result_ref: Some(journal),
        });
    }
    out
}

/// Both capabilities at once: the authority registry grants on any one of a
/// row's, so it lists one and the other is checked here (requirement 8.6).
fn require_both(ctx: &ResolvedExecutionContext) -> Result<(), CommandError> {
    require_person(ctx)?;
    require_configure(ctx)?;
    if !ctx.has_capability("journal:post") {
        return Err(CommandError::forbidden("capability:journal:post"));
    }
    Ok(())
}

/// The period guard of the journal's day, taken before the handler runs.
fn posting_on(ctx: &ResolvedExecutionContext, day: NaiveDate) -> Option<PostingScope> {
    ctx.book_id().map(|book_id| PostingScope {
        accounting_date: AccountingDate::from_naive(day),
        book_ids: vec![book_id],
    })
}

/// `tax.return.settle`: a person's direct call only.
pub async fn settle(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    key: &str,
    input: Settle,
    today: NaiveDate,
) -> Result<Execution, CommandError> {
    require_both(ctx)?;
    let period = TaxPeriod::parse(&input.period_start, input.period_months)?;
    check_input(&input, today)?;
    let payload =
        serde_json::to_value(&input).map_err(|_| CommandError::dependency("settlement_encode"))?;
    let id = return_ref(&input.registration_id, ReturnForm::Gstr3b, &period);
    let mut env = envelope(ctx, SETTLE_OPERATION, key, id, payload);
    env.posting = posting_on(ctx, input.payment_date);
    uow::execute(registry, ctx, env, move |tx, inv| {
        Box::pin(async move {
            let result = record(tx, &inv, &input, &period, today).await?;
            Ok(outcome(result))
        })
    })
    .await
}

/// `tax.return.settlement.reverse`: a person's direct call only.
pub async fn reverse(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    key: &str,
    input: Reverse,
    today: NaiveDate,
) -> Result<Execution, CommandError> {
    require_both(ctx)?;
    let period = TaxPeriod::parse(&input.period_start, input.period_months)?;
    let reason = input.reason.trim();
    if reason.is_empty() || reason.chars().count() > 500 {
        return Err(invalid("reason", "say why, in at most 500 characters"));
    }
    if input.reversal_date > today {
        return Err(invalid("reversal_date", "not in the future"));
    }
    let payload =
        serde_json::to_value(&input).map_err(|_| CommandError::dependency("settlement_encode"))?;
    let id = return_ref(&input.registration_id, ReturnForm::Gstr3b, &period);
    let mut env = envelope(ctx, REVERSE_OPERATION, key, id, payload);
    env.posting = posting_on(ctx, input.reversal_date);
    uow::execute(registry, ctx, env, move |tx, inv| {
        Box::pin(async move {
            let result = record_reversal(tx, &inv, &input, &period).await?;
            Ok(outcome(result))
        })
    })
    .await
}

#[cfg(test)]
mod tests {
    use super::super::classify::SectionTotal;
    use super::super::liability::{compute, opening};
    use super::super::testkit::day;
    use super::*;
    use proptest::prelude::*;

    fn heads(v: [i64; 3]) -> Heads {
        Heads {
            igst: Decimal::new(v[0], 4),
            cgst: Decimal::new(v[1], 4),
            sgst: Decimal::new(v[2], 4),
        }
    }

    fn map(input: bool, own: bool) -> HashMap<String, String> {
        let mut map = HashMap::new();
        for head in ["IGST", "CGST", "SGST"] {
            map.insert(format!("{head}_PAYABLE"), format!("{head}-out"));
            if input {
                map.insert(format!("{head}_INPUT"), format!("{head}-in"));
            }
            if own {
                map.insert(format!("{head}_RCM_PAYABLE"), format!("{head}-own"));
            }
        }
        map
    }

    fn accounts(input: bool, own: bool) -> Accounts {
        let mut a = Accounts::of(&map(input, own)).expect("accounts");
        a.cash = Some("bank".into());
        a.interest = Some("interest".into());
        a.late_fee = Some("late".into());
        a
    }

    fn row(code: &str, tax: Heads) -> SectionTotal {
        SectionTotal {
            code: code.into(),
            label: String::new(),
            records: 1,
            taxable: Decimal::ZERO,
            tax,
        }
    }

    fn settled(liability: &Liability, paid: Heads, interest: Heads, late_fee: Heads) -> Amounts {
        Amounts {
            output_tax: liability.output_tax,
            reverse_charge: liability.reverse_charge,
            set_off: liability.set_off,
            cash_computed: liability.cash,
            cash_paid: paid,
            interest,
            late_fee,
            closing_carry: liability.closing_credit,
        }
    }

    fn side(lines: &[Posting], account: &str) -> (Decimal, Decimal) {
        lines
            .iter()
            .filter(|l| l.account == account)
            .fold((Decimal::ZERO, Decimal::ZERO), |(d, c), l| {
                (d + l.debit, c + l.credit)
            })
    }

    #[test]
    fn a_registration_without_input_accounts_says_so() {
        assert!(!accounts(true, true).input_role_fallback);
        let fallback = accounts(false, false);
        assert!(fallback.input_role_fallback);
        assert_eq!(fallback.input, fallback.output);
        assert_eq!(fallback.reverse_charge, fallback.output);
        assert!(Accounts::of(&HashMap::new()).is_err());
    }

    #[test]
    fn what_a_person_sends_is_checked_first() {
        let good = Settle {
            registration_id: Uuid::nil(),
            period_start: "2026-06".into(),
            period_months: 1,
            payment_date: day("2026-07-20"),
            cash_account_id: None,
            challans: vec![Challan::default()],
            evidence_ids: vec![Uuid::nil()],
            cash_paid: Heads::default(),
            interest: Heads::default(),
            interest_account_id: None,
            late_fee: Heads::default(),
            late_fee_account_id: None,
            cess: Decimal::ZERO,
            difference_reason: String::new(),
        };
        let refused = |change: fn(&mut Settle)| {
            let mut input = good.clone();
            change(&mut input);
            check_input(&input, day("2026-07-20")).is_err()
        };
        assert!(!refused(|_| {}));
        assert!(refused(|i| i.cess = Decimal::ONE));
        assert!(refused(|i| i.cash_paid.igst = -Decimal::ONE));
        assert!(refused(|i| i.interest.cgst = Decimal::new(1, 5)));
        assert!(refused(|i| i.late_fee.sgst = LARGEST));
        assert!(refused(|i| i.payment_date = day("2026-07-21")));
        assert!(refused(|i| i.evidence_ids.clear()));
        assert!(refused(|i| i.challans = vec![Challan::default(); 11]));
        assert!(refused(|i| i.challans[0].cin = "9".repeat(51)));
        assert!(refused(|i| i.difference_reason = "x".repeat(501)));
    }

    proptest! {
        #![proptest_config(ProptestConfig::with_cases(256))]

        /// Property 9: The settlement journal balances and mirrors the
        /// computation, whether the cash paid is what was computed, less or
        /// more, and with or without interest and late fee. Each output account
        /// is debited by the credit set off into its head and the cash paid
        /// for it, reverse charge on its own account; each input account is
        /// credited by the credit used from it; the bank by all the cash. What
        /// is carried is the credit there was less the credit used. (That the
        /// reversal is its mirror and a replay posts nothing is proven on the
        /// database.)
        /// Validates: Requirements 6.1, 8.2, 8.4, 8.5.
        #[test]
        fn p9_the_settlement_balances_and_mirrors_the_computation(
            output in prop::array::uniform3(0i64..1_000_000_000),
            own in prop::array::uniform3(0i64..10_000_000),
            credit in prop::array::uniform3(0i64..1_000_000_000),
            off in prop::array::uniform3(-5_000_000i64..5_000_000),
            fees in prop::array::uniform3(0i64..100_000),
            exact in any::<bool>(),
            charged in any::<bool>(),
            mapped in any::<bool>(),
        ) {
            let table = [row("3.1(a)", heads(output)), row("3.1(d)", heads(own))];
            let (start, _) = opening(None, Some(Heads::default()));
            let (l, _) = compute(&table, heads(credit), start);
            let paid = if exact { l.cash } else { (l.cash + heads(off)).floored() };
            let fee = if charged { heads(fees) } else { Heads::default() };
            let a = settled(&l, paid, fee, fee);
            let names = accounts(true, mapped);
            let lines = plan(&a, &names).unwrap();
            let debits: Decimal = lines.iter().map(|l| l.debit).sum();
            let credits: Decimal = lines.iter().map(|l| l.credit).sum();
            prop_assert_eq!(debits, credits);
            for l in &lines {
                prop_assert!(l.debit.is_zero() != l.credit.is_zero());
                prop_assert!(l.debit >= Decimal::ZERO && l.credit >= Decimal::ZERO);
            }
            for (i, head) in Head::ALL.into_iter().enumerate() {
                let cleared = l.set_off.against().get(head) + paid.get(head);
                let on_output = side(&lines, &names.output[i]).0;
                let on_own = side(&lines, &names.reverse_charge[i]).0;
                if mapped {
                    prop_assert_eq!(on_output + on_own, cleared);
                    let owed = l.reverse_charge.get(head);
                    prop_assert_eq!(on_own, owed.min(paid.get(head)));
                } else {
                    prop_assert_eq!(on_output, cleared);
                }
                if exact {
                    let owed = l.output_tax.get(head) + l.reverse_charge.get(head);
                    prop_assert_eq!(cleared, owed);
                }
                prop_assert_eq!(
                    side(&lines, &names.input[i]).1,
                    l.set_off.used().get(head)
                );
            }
            let cash = paid.total() + fee.total() * Decimal::TWO;
            prop_assert_eq!(side(&lines, "bank").1, cash);
            prop_assert_eq!(a.closing_carry, heads(credit) - l.set_off.used());
            let text = serde_json::to_string(&a).unwrap();
            prop_assert_eq!(serde_json::from_str::<Amounts>(&text).unwrap(), a);
        }
    }
}
