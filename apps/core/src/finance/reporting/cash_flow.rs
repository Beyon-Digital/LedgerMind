//! The cash-flow statement (spec suite-docs-email-reports, section 9), by the
//! indirect method: the profit for a period, then what moved in every other
//! balance-sheet account, explains the change in cash.
//!
//! [`statement`] is a pure fold over each account's opening balance and its
//! movement in the period, both debit-positive, in the functional currency and
//! by accounting date. Everything is exact, so for balanced books the sections
//! add up to the change in cash without a rounding line.

use chrono::NaiveDate;
use rust_decimal::Decimal;
use sea_orm::{ConnectionTrait, DatabaseTransaction};
use serde_json::{json, Value};
use uuid::Uuid;

use crate::db::DbRegistry;
use crate::finance::authorization::{capability as cap, ResolvedExecutionContext};
use crate::finance::commands::error::CommandError;
use crate::finance::commands::uow::{self, Execution};
use crate::finance::context::books::active_primary_book;
use crate::finance::documents_out::{changed, envelope, id, require, rows, stmt, text};
use crate::render::format_money;

pub const OP_CLASSIFY: &str = "reporting.cash_flow.classify";

/// Which part of the statement an account's movement belongs to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CashClass {
    /// Money itself: its movement is what the statement explains.
    Cash,
    Operating,
    Investing,
    Financing,
}

impl CashClass {
    pub const ALL: [CashClass; 4] = [
        CashClass::Cash,
        CashClass::Operating,
        CashClass::Investing,
        CashClass::Financing,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            CashClass::Cash => "CASH",
            CashClass::Operating => "OPERATING",
            CashClass::Investing => "INVESTING",
            CashClass::Financing => "FINANCING",
        }
    }

    pub fn parse(raw: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|c| c.as_str() == raw)
    }
}

/// Why an account has the class it has.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ClassSource {
    /// A person chose it.
    Chosen,
    BankAccount,
    FixedAsset,
    AccumulatedDepreciation,
    Equity,
    OtherBalance,
}

impl ClassSource {
    pub fn as_str(self) -> &'static str {
        match self {
            ClassSource::Chosen => "CHOSEN",
            ClassSource::BankAccount => "BANK_ACCOUNT",
            ClassSource::FixedAsset => "FIXED_ASSET",
            ClassSource::AccumulatedDepreciation => "ACCUMULATED_DEPRECIATION",
            ClassSource::Equity => "EQUITY",
            ClassSource::OtherBalance => "OTHER_BALANCE",
        }
    }
}

/// One account of the chart. Balances are debit less credit.
#[derive(Debug, Clone, PartialEq)]
pub struct Account {
    pub account_id: String,
    pub number: String,
    pub name: String,
    pub account_type: String,
    /// The latest class a person chose.
    pub chosen: Option<CashClass>,
    /// The ledger account of an active bank account.
    pub is_bank: bool,
    /// Holds the cost of a fixed asset.
    pub is_asset_cost: bool,
    /// Holds the depreciation of a fixed asset.
    pub is_depreciation: bool,
    /// Before the period.
    pub opening: Decimal,
    /// Within it.
    pub movement: Decimal,
}

impl Account {
    /// Revenue and expense accounts make up the profit and have no class.
    fn makes_profit(&self) -> bool {
        matches!(self.account_type.as_str(), "REVENUE" | "EXPENSE")
    }

    /// The class in force and the rule that gave it, `None` for revenue and
    /// expense (requirement 9.3).
    pub fn class(&self) -> Option<(CashClass, ClassSource)> {
        if self.makes_profit() {
            return None;
        }
        Some(match self.chosen {
            Some(class) => (class, ClassSource::Chosen),
            None if self.is_bank => (CashClass::Cash, ClassSource::BankAccount),
            None if self.is_asset_cost => (CashClass::Investing, ClassSource::FixedAsset),
            None if self.is_depreciation => {
                (CashClass::Operating, ClassSource::AccumulatedDepreciation)
            }
            None if self.account_type == "EQUITY" => (CashClass::Financing, ClassSource::Equity),
            None => (CashClass::Operating, ClassSource::OtherBalance),
        })
    }
}

/// What one account did to cash: positive brought money in.
#[derive(Debug, Clone, PartialEq)]
pub struct Line {
    pub account_id: String,
    pub number: String,
    pub name: String,
    pub source: ClassSource,
    pub amount: Decimal,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Section {
    pub lines: Vec<Line>,
    pub total: Decimal,
}

/// One cash account over the period.
#[derive(Debug, Clone, PartialEq)]
pub struct CashAccount {
    pub account_id: String,
    pub number: String,
    pub name: String,
    pub opening: Decimal,
    pub closing: Decimal,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct CashFlow {
    pub net_profit: Decimal,
    /// The lines leave out the profit; the total includes it.
    pub operating: Section,
    pub investing: Section,
    pub financing: Section,
    /// The three sections together.
    pub net_change: Decimal,
    /// Both read from the cash accounts, not worked out from the sections.
    pub cash_at_start: Decimal,
    pub cash_at_end: Decimal,
    pub cash_accounts: Vec<CashAccount>,
    /// Accounts on this statement whose class nobody chose.
    pub defaulted: Vec<(Account, CashClass, ClassSource)>,
}

impl CashFlow {
    /// Holds exactly whenever the journals of the period balance.
    pub fn reconciles(&self) -> bool {
        self.cash_at_start + self.net_change == self.cash_at_end
    }
}

/// The statement for a period. Accounts keep the order they come in; one that
/// did not move is left out, and so is a cash account that is empty throughout.
pub fn statement(accounts: &[Account]) -> CashFlow {
    let mut out = CashFlow::default();
    for account in accounts {
        let Some((class, source)) = account.class() else {
            out.net_profit -= account.movement;
            continue;
        };
        let shown =
            !account.movement.is_zero() || (class == CashClass::Cash && !account.opening.is_zero());
        if !shown {
            continue;
        }
        if source != ClassSource::Chosen {
            out.defaulted.push((account.clone(), class, source));
        }
        let section = match class {
            CashClass::Cash => {
                let closing = account.opening + account.movement;
                out.cash_at_start += account.opening;
                out.cash_at_end += closing;
                out.cash_accounts.push(CashAccount {
                    account_id: account.account_id.clone(),
                    number: account.number.clone(),
                    name: account.name.clone(),
                    opening: account.opening,
                    closing,
                });
                continue;
            }
            CashClass::Operating => &mut out.operating,
            CashClass::Investing => &mut out.investing,
            CashClass::Financing => &mut out.financing,
        };
        section.total -= account.movement;
        section.lines.push(Line {
            account_id: account.account_id.clone(),
            number: account.number.clone(),
            name: account.name.clone(),
            source,
            amount: -account.movement,
        });
    }
    out.operating.total += out.net_profit;
    out.net_change = out.operating.total + out.investing.total + out.financing.total;
    out
}

/// Every account with its opening balance, its movement and what decides its
/// class. `$1` entity, `$2` book, `$3` and `$4` the first and last day.
pub const ACCOUNTS: &str = r#"
SELECT a.id::text AS account_id, a.account_number, a.account_name, a.account_type,
       (SELECT c.cash_class FROM cash_flow_account_classes c
         WHERE c.book_id = $2::uuid AND c.account_id = a.id
         ORDER BY c.seq DESC LIMIT 1) AS chosen,
       EXISTS (SELECT 1 FROM bank_accounts b
                WHERE b.entity_id = $1::uuid AND b.status = 'ACTIVE'
                  AND b.ledger_account_id = a.id) AS is_bank,
       EXISTS (SELECT 1 FROM fa_assets f
                WHERE f.entity_id = $1::uuid AND f.asset_account = a.account_number)
           AS is_asset_cost,
       EXISTS (SELECT 1 FROM fa_assets f
                WHERE f.entity_id = $1::uuid AND f.acc_dep_account = a.account_number)
           AS is_depreciation,
       COALESCE(l.opening, 0)::text AS opening, COALESCE(l.movement, 0)::text AS movement
FROM chart_of_accounts a
LEFT JOIN (SELECT account_id,
                  SUM(functional_debit - functional_credit)
                      FILTER (WHERE accounting_date < $3::date) AS opening,
                  SUM(functional_debit - functional_credit)
                      FILTER (WHERE accounting_date >= $3::date) AS movement
             FROM book_journal_lines
            WHERE book_id = $2::uuid AND accounting_date <= $4::date
            GROUP BY account_id) l ON l.account_id = a.id
ORDER BY a.account_number, a.id
"#;

/// The first and last day a report covers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Period {
    pub start: NaiveDate,
    pub end: NaiveDate,
}

/// The entity's own primary book: never another entity's (requirement 9.1).
pub(crate) async fn primary_book(
    tx: &DatabaseTransaction,
    entity_id: Uuid,
) -> Result<Uuid, CommandError> {
    active_primary_book(tx, entity_id)
        .await?
        .ok_or_else(|| CommandError::not_found("books", "primary"))
}

pub(crate) fn amount(row: &Value, key: &str) -> Result<Decimal, CommandError> {
    text(row, key)
        .and_then(|t| t.parse().ok())
        .ok_or_else(|| CommandError::dependency(format!("{key}_decode")))
}

fn account(row: &Value) -> Result<Account, CommandError> {
    let string = |key: &str| text(row, key).unwrap_or_default().to_string();
    let flag = |key: &str| row[key] == json!(true);
    Ok(Account {
        account_id: string("account_id"),
        number: string("account_number"),
        name: string("account_name"),
        account_type: string("account_type"),
        chosen: text(row, "chosen").and_then(CashClass::parse),
        is_bank: flag("is_bank"),
        is_asset_cost: flag("is_asset_cost"),
        is_depreciation: flag("is_depreciation"),
        opening: amount(row, "opening")?,
        movement: amount(row, "movement")?,
    })
}

async fn accounts(
    tx: &DatabaseTransaction,
    entity_id: Uuid,
    book_id: Uuid,
    period: Period,
) -> Result<Vec<Account>, CommandError> {
    rows(
        tx,
        ACCOUNTS,
        vec![
            id(&entity_id),
            id(&book_id),
            period.start.to_string().into(),
            period.end.to_string().into(),
        ],
    )
    .await?
    .iter()
    .map(account)
    .collect()
}

/// The statement of an entity's primary book, with the book's currency.
pub async fn load(
    tx: &DatabaseTransaction,
    entity_id: Uuid,
    period: Period,
) -> Result<(CashFlow, String), CommandError> {
    if period.start > period.end {
        return Err(CommandError::forbidden("period_ends_before_it_starts"));
    }
    let book_id = primary_book(tx, entity_id).await?;
    let accounts = accounts(tx, entity_id, book_id, period).await?;
    Ok((
        statement(&accounts),
        functional_currency(tx, entity_id).await?,
    ))
}

pub(crate) async fn functional_currency(
    tx: &DatabaseTransaction,
    entity_id: Uuid,
) -> Result<String, CommandError> {
    let found = rows(
        tx,
        "SELECT functional_currency AS currency FROM legal_entity_profile \
         WHERE entity_id = $1::uuid",
        vec![id(&entity_id)],
    )
    .await?;
    found
        .first()
        .and_then(|r| text(r, "currency"))
        .map(str::to_string)
        .ok_or_else(|| CommandError::not_found("legal_entity_profile", entity_id))
}

/// `reporting/cash_flow`.
pub async fn read(
    tx: &DatabaseTransaction,
    entity_id: Uuid,
    period: Period,
) -> Result<Value, CommandError> {
    let (flow, currency) = load(tx, entity_id, period).await?;
    let section = |s: &Section| {
        let lines: Vec<Value> = s
            .lines
            .iter()
            .map(|l| {
                json!({
                    "account_id": l.account_id, "account_number": l.number,
                    "account_name": l.name, "source": l.source.as_str(),
                    "amount": format_money(&l.amount),
                })
            })
            .collect();
        json!({ "lines": lines, "total": format_money(&s.total) })
    };
    let cash: Vec<Value> = flow
        .cash_accounts
        .iter()
        .map(|c| {
            json!({
                "account_id": c.account_id, "account_number": c.number, "account_name": c.name,
                "opening": format_money(&c.opening), "closing": format_money(&c.closing),
            })
        })
        .collect();
    let defaulted: Vec<Value> = flow
        .defaulted
        .iter()
        .map(|(a, class, source)| {
            json!({
                "account_id": a.account_id, "account_number": a.number, "account_name": a.name,
                "cash_class": class.as_str(), "source": source.as_str(),
            })
        })
        .collect();
    Ok(json!({
        "start": period.start.to_string(), "end": period.end.to_string(), "currency": currency,
        "net_profit": format_money(&flow.net_profit),
        "operating": section(&flow.operating),
        "investing": section(&flow.investing),
        "financing": section(&flow.financing),
        "net_change": format_money(&flow.net_change),
        "cash_at_start": format_money(&flow.cash_at_start),
        "cash_at_end": format_money(&flow.cash_at_end),
        "reconciles": flow.reconciles(),
        "cash_accounts": cash,
        "defaulted_accounts": defaulted,
    }))
}

/// `reporting/list_cash_classes`: every balance-sheet account with the class in
/// force and where it comes from.
pub async fn list_classes(
    tx: &DatabaseTransaction,
    entity_id: Uuid,
) -> Result<Value, CommandError> {
    let book_id = primary_book(tx, entity_id).await?;
    // Only what decides the class is wanted, not the balances: any day does.
    let day = NaiveDate::default();
    let accounts = accounts(
        tx,
        entity_id,
        book_id,
        Period {
            start: day,
            end: day,
        },
    )
    .await?;
    let items: Vec<Value> = accounts
        .iter()
        .filter_map(|a| {
            let (class, source) = a.class()?;
            Some(json!({
                "account_id": a.account_id, "account_number": a.number, "account_name": a.name,
                "account_type": a.account_type, "cash_class": class.as_str(),
                "source": source.as_str(),
            }))
        })
        .collect();
    Ok(json!({ "items": items }))
}

/// `reporting.cash_flow.classify` — put a balance-sheet account in a section, for
/// every later reading of any period. Earlier choices stay on record.
pub async fn classify(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
    account_id: Uuid,
    class: CashClass,
) -> Result<Execution, CommandError> {
    require(ctx, cap::PERIOD_CLOSE)?;
    let payload = json!({"account_id": account_id.to_string(), "cash_class": class.as_str()});
    let target = Some(("chart_of_accounts", account_id.to_string()));
    let env = envelope(ctx, OP_CLASSIFY, idempotency_key, payload, target);
    uow::execute(registry, ctx, env, move |tx, inv| {
        Box::pin(async move {
            let entity_id = inv.envelope.entity_id;
            let book_id = primary_book(tx, entity_id).await?;
            let found = rows(
                tx,
                "SELECT account_type FROM chart_of_accounts WHERE id = $1::uuid",
                vec![id(&account_id)],
            )
            .await?;
            match found.first().and_then(|r| text(r, "account_type")) {
                None => return Err(CommandError::not_found("chart_of_accounts", account_id)),
                Some("REVENUE" | "EXPENSE") => {
                    return Err(CommandError::forbidden("not_a_balance_sheet_account"))
                }
                Some(_) => {}
            }
            tx.execute(stmt(
                "INSERT INTO cash_flow_account_classes \
                 (entity_id, book_id, account_id, cash_class, command_id, set_by_kind, set_by_id) \
                 VALUES ($1::uuid, $2::uuid, $3::uuid, $4, $5::uuid, $6, $7::uuid)",
                vec![
                    id(&entity_id),
                    id(&book_id),
                    id(&account_id),
                    class.as_str().into(),
                    id(&inv.command_id),
                    inv.context.principal().kind_str().into(),
                    inv.context.principal().id().to_string().into(),
                ],
            ))
            .await?;
            let (ids, effects) = changed("chart_of_accounts", "CASH_CLASS", account_id);
            let result = json!({"account_id": account_id.to_string(),
                                "cash_class": class.as_str(),
                                "source": ClassSource::Chosen.as_str()});
            Ok(uow::succeeded(result, ids, effects))
        })
    })
    .await
}

#[cfg(test)]
mod props;
