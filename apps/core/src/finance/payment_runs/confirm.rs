//! A statement line confirming an exported payment: which payment it could be,
//! and booking it. This is the only place a payment run records a payment.

use std::collections::HashMap;

use chrono::{Days, NaiveDate};
use rust_decimal::Decimal;
use sea_orm::{ConnectionTrait, DatabaseTransaction};
use serde_json::{json, Value};
use uuid::Uuid;

use super::service::{close_if_done, end_intent, in_file_line, intent_of, targets};
use crate::finance::authorization::capability as cap;
use crate::finance::banking::rowutil::{opt_str, req_str, req_uuid, stmt};
use crate::finance::banking::BankingError;
use crate::finance::commands::error::CommandError;
use crate::finance::commands::uow::Invocation;
use crate::finance::commercial::master_data::beneficiaries;
use crate::finance::commercial::master_data::types::BeneficiaryStatus;
use crate::finance::context::AccountingDate;
use crate::finance::reconciliation::service::types::BankLineRow;
use crate::finance::settlements::payments;
use crate::finance::settlements::types::{
    IntentEventKind, IntentLifecycle, PaymentChannel, PaymentKind, PaymentTarget, RecordSpec,
};

/// How long before and after the pay date a bank may book a payment.
const DAYS_BEFORE: u64 = 1;
const DAYS_AFTER: u64 = 10;
/// Most suggestions one statement line shows.
const MAX_SUGGESTIONS: usize = 5;

/// A payment the bank has been asked to make and no statement shows yet.
#[derive(Debug, Clone, PartialEq)]
pub struct Waiting {
    pub line_id: Uuid,
    pub run_id: Uuid,
    pub bank_account_id: Uuid,
    pub currency: String,
    pub amount: Decimal,
    pub pay_date: NaiveDate,
    pub reference: String,
    pub party_name: String,
}

/// What a statement line says, for finding the payment it confirms.
#[derive(Debug, Clone)]
pub struct Statement<'a> {
    pub bank_account_id: Uuid,
    pub money_out: bool,
    pub currency: &'a str,
    pub amount: Decimal,
    pub booked: NaiveDate,
    /// Description, reference and payee.
    pub texts: [Option<&'a str>; 3],
}

impl Statement<'_> {
    /// Banks wrap and space references as they like.
    fn mentions(&self, reference: &str) -> bool {
        self.texts.iter().flatten().any(|t| {
            t.chars()
                .filter(char::is_ascii_alphanumeric)
                .collect::<String>()
                .to_uppercase()
                .contains(reference)
        })
    }
}

/// The payments a statement line could confirm, best first, each with whether
/// its reference is in the line. When any reference is, only those are offered.
pub fn candidates<'a>(line: &Statement<'_>, waiting: &'a [Waiting]) -> Vec<(&'a Waiting, bool)> {
    if !line.money_out {
        return Vec::new();
    }
    let mut found: Vec<(&Waiting, bool)> = waiting
        .iter()
        .filter(|w| {
            w.bank_account_id == line.bank_account_id
                && w.currency == line.currency
                && w.amount == line.amount
                && line.booked + Days::new(DAYS_BEFORE) >= w.pay_date
                && line.booked <= w.pay_date + Days::new(DAYS_AFTER)
        })
        .map(|w| (w, line.mentions(&w.reference)))
        .collect();
    if found.iter().any(|(_, by_reference)| *by_reference) {
        found.retain(|(_, by_reference)| *by_reference);
    }
    found.sort_by_key(|(w, _)| ((line.booked - w.pay_date).num_days().abs(), w.line_id));
    found
}

/// The payments of bills of this workspace that are in a file. Salaries are
/// payroll's: a statement line is never offered one.
pub async fn waiting(
    tx: &DatabaseTransaction,
    entity_id: Uuid,
) -> Result<Vec<Waiting>, BankingError> {
    let bad = |what: &str| BankingError::dependency(format!("{what}_decode"));
    tx.query_all(stmt(
        "SELECT l.line_id::text, l.run_id::text, r.bank_account_id::text, r.currency, \
                l.amount::text, r.pay_date::text, l.payment_reference, p.display_name \
           FROM payment_run_lines l \
           JOIN payment_runs r ON r.run_id = l.run_id \
           JOIN parties p ON p.party_id = l.party_id \
          WHERE l.entity_id = $1::uuid AND l.state = 'IN_FILE' AND r.purpose = 'BILLS'",
        vec![entity_id.to_string().into()],
    ))
    .await
    .map_err(BankingError::storage)?
    .iter()
    .map(|row| {
        let id = |column: &str| req_uuid(Some(req_str(row, column)?), column);
        Ok(Waiting {
            line_id: id("line_id")?,
            run_id: id("run_id")?,
            bank_account_id: id("bank_account_id")?,
            currency: req_str(row, "currency")?,
            amount: req_str(row, "amount")?.parse().map_err(|_| bad("amount"))?,
            pay_date: req_str(row, "pay_date")?
                .parse()
                .map_err(|_| bad("pay_date"))?,
            reference: req_str(row, "payment_reference")?,
            party_name: req_str(row, "display_name")?,
        })
    })
    .collect()
}

/// Put `payment_suggestions` on review-queue rows.
pub async fn suggest(
    tx: &DatabaseTransaction,
    entity_id: Uuid,
    items: &mut [Value],
) -> Result<(), BankingError> {
    if items.is_empty() {
        return Ok(());
    }
    let waiting = waiting(tx, entity_id).await?;
    for item in items {
        let text = |key: &str| item.get(key).and_then(Value::as_str);
        let line = (|| {
            Some(Statement {
                bank_account_id: text("bank_account_id")?.parse().ok()?,
                money_out: text("direction")? == "OUT",
                currency: text("currency")?,
                amount: text("amount")?.parse().ok()?,
                booked: text("booking_date")?.parse().ok()?,
                texts: [text("description"), text("reference"), text("payee")],
            })
        })();
        let found: Vec<Value> = line
            .map(|line| candidates(&line, &waiting))
            .unwrap_or_default()
            .into_iter()
            .take(MAX_SUGGESTIONS)
            .map(|(w, by_reference)| {
                json!({
                    "payment_run_line_id": w.line_id.to_string(),
                    "run_id": w.run_id.to_string(),
                    "party_name": w.party_name,
                    "pay_date": w.pay_date.to_string(),
                    "payment_reference": w.reference,
                    "by_reference": by_reference,
                })
            })
            .collect();
        item["payment_suggestions"] = json!(found);
    }
    Ok(())
}

/// Statement lines awaiting review that have the account, currency, amount and
/// date of some payment in an exported file. `$1` entity, `$2` and `$3` the days
/// allowed before and after the pay date.
pub const WAITING_LINES: &str = "SELECT s.bank_line_id::text, s.bank_account_id::text, \
        s.currency, s.amount::text, s.booking_date::text, s.description, s.reference, s.payee \
   FROM bank_statement_lines s \
  WHERE s.entity_id = $1::uuid AND s.recon_status = 'QUEUED' AND s.direction = 'DEBIT' \
    AND EXISTS (SELECT 1 FROM payment_run_lines l \
                  JOIN payment_runs r ON r.run_id = l.run_id \
                 WHERE l.entity_id = s.entity_id AND l.state = 'IN_FILE' AND r.purpose = 'BILLS' \
                   AND r.bank_account_id = s.bank_account_id AND r.currency = s.currency \
                   AND l.amount = s.amount \
                   AND s.booking_date BETWEEN r.pay_date - $2::text::int \
                                          AND r.pay_date + $3::text::int) \
  ORDER BY s.booking_date, s.bank_line_id";

/// Put `bank_lines` on the payments waiting to be recorded: the statement lines
/// that could confirm each. A line is offered here exactly where [`suggest`]
/// offers the payment on the line.
pub async fn suggest_lines(
    tx: &DatabaseTransaction,
    entity_id: Uuid,
    items: &mut [Value],
) -> Result<(), BankingError> {
    if items.is_empty() {
        return Ok(());
    }
    let waiting = waiting(tx, entity_id).await?;
    let mut found: HashMap<String, Vec<Value>> = HashMap::new();
    for row in tx
        .query_all(stmt(
            WAITING_LINES,
            vec![
                entity_id.to_string().into(),
                DAYS_BEFORE.to_string().into(),
                DAYS_AFTER.to_string().into(),
            ],
        ))
        .await
        .map_err(BankingError::storage)?
    {
        let bad = |what: &str| BankingError::dependency(format!("{what}_decode"));
        let currency = req_str(&row, "currency")?;
        let amount = req_str(&row, "amount")?;
        let booked = req_str(&row, "booking_date")?;
        let texts = [
            opt_str(&row, "description")?,
            opt_str(&row, "reference")?,
            opt_str(&row, "payee")?,
        ];
        let line = Statement {
            bank_account_id: req_uuid(Some(req_str(&row, "bank_account_id")?), "bank_account_id")?,
            money_out: true,
            currency: &currency,
            amount: amount.parse().map_err(|_| bad("amount"))?,
            booked: booked.parse().map_err(|_| bad("booking_date"))?,
            texts: [
                texts[0].as_deref(),
                texts[1].as_deref(),
                texts[2].as_deref(),
            ],
        };
        let bank_line_id = req_str(&row, "bank_line_id")?;
        for (w, by_reference) in candidates(&line, &waiting)
            .into_iter()
            .take(MAX_SUGGESTIONS)
        {
            found.entry(w.line_id.to_string()).or_default().push(json!({
                "bank_line_id": bank_line_id,
                "booking_date": booked,
                "description": texts[0],
                "reference": texts[1],
                "payee": texts[2],
                "by_reference": by_reference,
            }));
        }
    }
    for item in items {
        let mut lines = item["payment_run_line_id"]
            .as_str()
            .and_then(|id| found.remove(id))
            .unwrap_or_default();
        // The line that names the payment first; the rest stay by date.
        lines.sort_by_key(|l| l["by_reference"] != json!(true));
        lines.truncate(MAX_SUGGESTIONS);
        item["bank_lines"] = json!(lines);
    }
    Ok(())
}

fn statement(line: &BankLineRow) -> Statement<'_> {
    Statement {
        bank_account_id: line.bank_account_id,
        money_out: line.direction == "DEBIT",
        currency: &line.currency,
        amount: line.amount,
        booked: line.booking_date,
        texts: [
            line.description.as_deref(),
            line.reference.as_deref(),
            line.payee.as_deref(),
        ],
    }
}

/// The exported payment this statement line most likely confirms. Categorising
/// the line to an account instead would record the money twice
/// (requirement 3.4).
pub async fn expected(
    tx: &DatabaseTransaction,
    entity_id: Uuid,
    line: &BankLineRow,
) -> Result<Option<Uuid>, BankingError> {
    if line.direction != "DEBIT" {
        return Ok(None);
    }
    let waiting = waiting(tx, entity_id).await?;
    Ok(candidates(&statement(line), &waiting)
        .first()
        .map(|(w, _)| w.line_id))
}

/// Whether a statement line could be an exported salary run, whole or one
/// employee's part. `$1` entity, `$2` bank account, `$3` currency, `$4` amount,
/// `$5` booking date, `$6` and `$7` the days allowed before and after.
pub const SALARY_EXPECTED: &str = "SELECT 1 AS n FROM payment_runs r \
  WHERE r.entity_id = $1::uuid AND r.purpose = 'SALARY' AND r.status = 'EXPORTED' \
    AND r.bank_account_id = $2::uuid AND r.currency = $3 \
    AND $5::date BETWEEN r.pay_date - $6::text::int AND r.pay_date + $7::text::int \
    AND ($4::numeric IN (SELECT l.amount FROM payment_run_lines l \
                          WHERE l.run_id = r.run_id AND l.state = 'IN_FILE') \
      OR $4::numeric = (SELECT SUM(l.amount) FROM payment_run_lines l \
                         WHERE l.run_id = r.run_id AND l.state = 'IN_FILE')) LIMIT 1";

/// Payroll has a payment with the bank that this line could be. Filing the line
/// elsewhere would record the money twice once payroll records it.
pub async fn salary_expected(
    tx: &DatabaseTransaction,
    entity_id: Uuid,
    line: &BankLineRow,
) -> Result<bool, BankingError> {
    if line.direction != "DEBIT" {
        return Ok(false);
    }
    Ok(tx
        .query_one(stmt(
            SALARY_EXPECTED,
            vec![
                entity_id.to_string().into(),
                line.bank_account_id.to_string().into(),
                line.currency.clone().into(),
                line.amount.to_string().into(),
                line.booking_date.to_string().into(),
                DAYS_BEFORE.to_string().into(),
                DAYS_AFTER.to_string().into(),
            ],
        ))
        .await
        .map_err(BankingError::storage)?
        .is_some())
}

/// A payment booked because the bank made it.
pub struct Booked {
    pub payment_id: Uuid,
    pub journal_id: Uuid,
    /// The account on the other side of the bank's.
    pub account_id: Uuid,
    pub party_id: Uuid,
    pub memo: String,
}

/// Book the payment a statement line confirms, inside the caller's
/// `banking.line.categorize` transaction, which holds the statement line's lock
/// and matches it to the journal this returns.
pub async fn book(
    tx: &DatabaseTransaction,
    inv: &Invocation,
    run_line_id: Uuid,
    line: &BankLineRow,
    book_id: Uuid,
    funding_id: Uuid,
    date: AccountingDate,
) -> Result<Booked, CommandError> {
    let ctx = &inv.context;
    if !ctx.has_capability(cap::PAYMENT_RECORD) {
        return Err(CommandError::forbidden("capability:payment:record"));
    }
    let entity_id = ctx.entity_id();
    let (run, run_line) = in_file_line(tx, ctx, run_line_id).await?;
    if run.salary {
        return Err(CommandError::forbidden("salary_is_recorded_in_payroll"));
    }
    let intent = intent_of(tx, &run_line).await?;
    let refuse = |why: &str| Err(CommandError::forbidden(why));
    if line.direction != "DEBIT" {
        return refuse("payment_needs_money_out");
    }
    if run.bank_account_id != line.bank_account_id || intent.funding_account_id != funding_id {
        return refuse("other_bank_account");
    }
    if run.book_id != book_id {
        return refuse("book_mismatch");
    }
    if run.currency != line.currency || run_line.amount != line.amount {
        return refuse("payment_amount_differs");
    }

    // The payee as paid, when it still is that payee.
    let beneficiary = match intent.beneficiary_id {
        Some(id) => beneficiaries::get(tx, id)
            .await
            .map_err(|e| CommandError::dependency(format!("payee_read:{}", e.reason())))?,
        None => None,
    }
    .filter(|b| {
        b.status == BeneficiaryStatus::Active
            && Some(b.current_revision) == intent.beneficiary_revision
    });
    // First, so that the file no longer blocks the bills this very payment
    // clears.
    let intent = end_intent(
        tx,
        inv,
        &intent,
        IntentLifecycle::Paid,
        IntentEventKind::Paid,
        json!({"run_id": run.run_id.to_string(),
               "bank_line_id": line.bank_line_id.to_string()}),
    )
    .await?;
    let outcome = payments::record(
        tx,
        ctx,
        inv,
        PaymentKind::Payment,
        &RecordSpec {
            source_ref: format!("payment-run:{}", run_line.line_id),
            amount: intent.total,
            currency: intent.currency.clone(),
            party_id: intent.party_id,
            book_id: intent.book_id,
            funding_account_id: intent.funding_account_id,
            accounting_date: date,
            channel: PaymentChannel::BankImport,
            evidence_id: None,
            provider_source: None,
            beneficiary_id: beneficiary.map(|b| b.beneficiary_id),
            targets: targets(&intent)?
                .into_iter()
                .map(|(open_item_id, amount)| PaymentTarget {
                    open_item_id,
                    amount,
                })
                .collect(),
        },
    )
    .await?;
    let journal_id = outcome
        .journal_id
        .ok_or_else(|| CommandError::dependency("payment_journal_missing"))?;
    for (sql, params) in [
        (
            "UPDATE payment_intents SET payment_id = $2::uuid, updated_at = NOW(), \
               row_version = row_version + 1 WHERE intent_id = $1::uuid",
            vec![intent.intent_id, outcome.payment_id],
        ),
        (
            "UPDATE payment_records SET intent_id = $2::uuid, row_version = row_version + 1 \
             WHERE payment_id = $1::uuid",
            vec![outcome.payment_id, intent.intent_id],
        ),
        (
            "UPDATE payment_run_lines SET state = 'PAID', payment_id = $2::uuid, \
               bank_line_id = $3::uuid, updated_command_id = $4::uuid, updated_at = NOW(), \
               row_version = row_version + 1 WHERE line_id = $1::uuid",
            vec![
                run_line.line_id,
                outcome.payment_id,
                line.bank_line_id,
                inv.command_id,
            ],
        ),
    ] {
        let params = params.iter().map(|p| p.to_string().into()).collect();
        tx.execute(stmt(sql, params))
            .await
            .map_err(CommandError::storage)?;
    }
    close_if_done(tx, run.run_id).await?;

    let other = tx
        .query_one(stmt(
            "SELECT account_id::text AS account_id FROM book_journal_lines \
             WHERE journal_id = $1::uuid AND account_id <> $2::uuid \
             ORDER BY debit_amount DESC, account_id LIMIT 1",
            vec![journal_id.to_string().into(), funding_id.to_string().into()],
        ))
        .await
        .map_err(CommandError::storage)?
        .ok_or_else(|| CommandError::dependency("payment_journal_lines"))?;
    Ok(Booked {
        payment_id: outcome.payment_id,
        journal_id,
        account_id: req_uuid(Some(req_str(&other, "account_id")?), "account_id")?,
        party_id: intent.party_id,
        memo: format!(
            "Payment {} for {}",
            run_line.payment_reference,
            run_line.remittance.as_deref().unwrap_or("bills")
        ),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn day(d: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(2026, 1, d).unwrap()
    }

    fn payment(n: u128, cents: i64, pay_day: u32) -> Waiting {
        Waiting {
            line_id: Uuid::from_u128(n),
            run_id: Uuid::from_u128(99),
            bank_account_id: Uuid::from_u128(7),
            currency: "INR".into(),
            amount: Decimal::new(cents, 2),
            pay_date: day(pay_day),
            reference: format!("LM{n:016X}"),
            party_name: "Supply Co".into(),
        }
    }

    fn line(cents: i64, booked: u32, text: &str) -> Statement<'_> {
        Statement {
            bank_account_id: Uuid::from_u128(7),
            money_out: true,
            currency: "INR",
            amount: Decimal::new(cents, 2),
            booked: day(booked),
            texts: [Some(text), None, None],
        }
    }

    fn ids(line: &Statement<'_>, waiting: &[Waiting]) -> Vec<u128> {
        candidates(line, waiting)
            .iter()
            .map(|(w, _)| w.line_id.as_u128())
            .collect()
    }

    #[test]
    fn amount_account_direction_and_dates_have_to_agree() {
        let waiting = [payment(1, 10_000, 5)];
        assert_eq!(ids(&line(10_000, 5, "NEFT"), &waiting), [1]);
        assert_eq!(ids(&line(10_000, 4, "NEFT"), &waiting), [1]);
        assert_eq!(ids(&line(10_000, 15, "NEFT"), &waiting), [1]);
        assert!(ids(&line(10_000, 3, "NEFT"), &waiting).is_empty());
        assert!(ids(&line(10_000, 16, "NEFT"), &waiting).is_empty());
        assert!(ids(&line(10_001, 5, "NEFT"), &waiting).is_empty());
        let changes: [fn(&mut Statement<'_>); 3] = [
            |l| l.money_out = false,
            |l| l.currency = "USD",
            |l| l.bank_account_id = Uuid::from_u128(8),
        ];
        for change in changes {
            let mut other = line(10_000, 5, "NEFT");
            change(&mut other);
            assert!(ids(&other, &waiting).is_empty());
        }
    }

    #[test]
    fn a_reference_in_the_line_decides_between_equal_amounts() {
        let waiting = [
            payment(1, 10_000, 7),
            payment(2, 10_000, 4),
            payment(3, 10_000, 6),
        ];
        // Nearest pay date first without one.
        assert_eq!(ids(&line(10_000, 6, "NEFT OUT"), &waiting), [3, 1, 2]);
        let text = "NEFT-lm00000000 0000 0001-SUPPLY CO";
        assert_eq!(ids(&line(10_000, 9, text), &waiting), [1]);
        assert!(candidates(&line(10_000, 9, text), &waiting)[0].1);
    }
}
