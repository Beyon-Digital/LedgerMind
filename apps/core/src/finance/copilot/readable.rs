//! Readable changes v2 (AI-first surface spec, requirements 3.x).
//!
//! One server type, [`ReadableChange`], is what a person reads before and after
//! an AI write: a headline naming the subject, before and after for each thing
//! that changes, the accounts touched with debit and credit, the tax effect, how
//! to undo it, and any text a model wrote, quoted and labelled. Reach tools
//! build it from their staged payload and facts; the journal path builds it from
//! the bridged intent and the books ([`journal`], [`journal_facts`]).
//!
//! The rule that allowed, held or refused a write ([`rule_words`]) is NOT part
//! of the stored change. It is derived at read time from the recorded policy
//! decision, the operation and the tool's review class, shown to people only,
//! and never reaches a model prompt, a tool result or a run event.
//!
//! Money is exact `Decimal` rendered only through `format_money`; nothing here
//! touches a binary float.

use std::collections::BTreeMap;

use rust_decimal::Decimal;
use sea_orm::{ConnectionTrait, DatabaseTransaction, DbBackend, Statement};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use uuid::Uuid;

use crate::finance::copilot::act_gate::is_floor_operation;
use crate::finance::copilot::activity::operation_words;
use crate::finance::copilot::grounding::GroundingError;
use crate::finance::copilot::presets::{self, Preset, RULE_ROUTINE_JOURNAL};
use crate::finance::copilot::reach::registry;
use crate::finance::copilot::reach::{Review, Undo};
use crate::finance::workflow::types::{
    ApprovalRow, PolicyDecisionRow, PolicyEffect, PolicyRuleRow,
};
use crate::render::format_money;

/// The shape version stored in every preview this module builds.
pub const READABLE_VERSION: u32 = 2;

/// Journal lines and per-account balance changes shown before the preview says
/// "and N more". Totals always stay exact.
pub const MAX_JOURNAL_LINES_SHOWN: usize = 40;

/// The approval row's preview bound (`workflow::types::MAX_JSON_BYTES`), with
/// headroom for the envelope around it.
const MAX_PREVIEW_JSON_BYTES: usize = 15 * 1024;

/// Account and party names are cut to this many characters in a preview.
const MAX_NAME_CHARS: usize = 48;

/// An exact decimal string with four fractional digits (`format_money`).
pub type Money4 = String;

/// One thing that changes: a balance, a status, a field.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Change {
    pub subject: String,
    pub field: String,
    pub before: Option<String>,
    pub after: Option<String>,
}

/// The tax role an account carries in `account_role_mappings`; never inferred
/// from an account's name.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum TaxRole {
    #[serde(rename = "TAX_PAYABLE")]
    TaxPayable,
    #[serde(rename = "TAX_RECEIVABLE")]
    TaxReceivable,
}

impl TaxRole {
    pub fn as_str(self) -> &'static str {
        match self {
            TaxRole::TaxPayable => "TAX_PAYABLE",
            TaxRole::TaxReceivable => "TAX_RECEIVABLE",
        }
    }

    fn parse(role: &str) -> Option<Self> {
        match role {
            "TAX_PAYABLE" => Some(TaxRole::TaxPayable),
            "TAX_RECEIVABLE" => Some(TaxRole::TaxReceivable),
            _ => None,
        }
    }
}

/// One ledger line as a person reads it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AccountLine {
    pub number: String,
    pub name: String,
    pub debit: Money4,
    pub credit: Money4,
    pub tax_role: Option<TaxRole>,
}

/// The ledger accounts a change touches, or the sentence saying none is.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Accounts {
    Touched {
        lines: Vec<AccountLine>,
        total_debit: Money4,
        total_credit: Money4,
        /// "and N more lines" when the list was shortened; totals stay exact.
        more: Option<String>,
    },
    None {
        reason: String,
    },
}

/// Tax for one code.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TaxByCode {
    pub code: String,
    /// The code's rate as text, when it is known.
    pub rate: Option<String>,
    pub tax: Money4,
}

/// The tax effect, or the sentence saying there is none.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Tax {
    Effect {
        net: Money4,
        tax: Money4,
        total: Money4,
        by_code: Vec<TaxByCode>,
    },
    None {
        reason: String,
    },
}

/// One draft line, kept for documents. Model-written text lives here and in
/// `model_text` only.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReadableLine {
    pub description: String,
    pub quantity: String,
    pub unit_price: String,
    pub discount_percent: Option<String>,
    pub tax_code: Option<String>,
}

/// Text a model wrote, shown quoted and labelled as written by Copilot.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModelText {
    pub label: String,
    pub text: String,
}

/// What a person reads about one AI write.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReadableChange {
    pub version: u32,
    /// The subject by name, never a bare id.
    pub headline: String,
    pub amount: Option<Money4>,
    pub currency: Option<String>,
    pub changes: Vec<Change>,
    pub accounts: Accounts,
    pub tax: Tax,
    pub lines: Vec<ReadableLine>,
    pub model_text: Vec<ModelText>,
    pub undo: String,
}

impl ReadableChange {
    /// A change with no amount, no field changes, no lines and no model text.
    pub fn new(
        headline: impl Into<String>,
        accounts: Accounts,
        tax: Tax,
        undo: impl Into<String>,
    ) -> Self {
        Self {
            version: READABLE_VERSION,
            headline: headline.into(),
            amount: None,
            currency: None,
            changes: Vec::new(),
            accounts,
            tax,
            lines: Vec::new(),
            model_text: Vec::new(),
            undo: undo.into(),
        }
    }

    pub fn with_amount(mut self, amount: Option<String>, currency: Option<String>) -> Self {
        self.amount = amount;
        self.currency = currency;
        self
    }

    pub fn with_change(mut self, change: Change) -> Self {
        self.changes.push(change);
        self
    }

    pub fn with_lines(mut self, lines: Vec<ReadableLine>) -> Self {
        self.lines = lines;
        self
    }

    /// Add a model-written text, quoted and labelled by the client. Empty text
    /// is left out. The text is never shortened: what a person reads is what
    /// the write stores, and a change too large to read whole is refused by the
    /// caller's size check instead.
    pub fn with_model_text(mut self, label: &str, text: &str) -> Self {
        let text = text.trim();
        if !text.is_empty() {
            self.model_text.push(ModelText {
                label: label.to_string(),
                text: text.to_string(),
            });
        }
        self
    }

    /// The JSON stored in the approval and shown by every client.
    pub fn to_value(&self) -> Value {
        serde_json::to_value(self).unwrap_or(Value::Null)
    }
}

/// The sentence for how a write is undone, from the tool's own declaration.
pub fn undo_sentence(undo: Undo) -> String {
    match undo {
        Undo::Person(how) => format!("A person can {how}."),
        Undo::Manual(sentence) => sentence.to_string(),
        Undo::CreationOnly => {
            "This only creates something new; a person can remove it afterwards.".to_string()
        }
    }
}

/// `text` cut to `max` characters, with an ellipsis when it was shortened.
fn cut_chars(text: &str, max: usize) -> String {
    if text.chars().count() <= max {
        return text.to_string();
    }
    let kept: String = text.chars().take(max.saturating_sub(1)).collect();
    format!("{}\u{2026}", kept.trim_end())
}

fn dec(v: &Value, key: &str) -> Option<Decimal> {
    v.get(key)
        .and_then(Value::as_str)
        .and_then(|s| Decimal::from_str_exact(s.trim()).ok())
}

// ---------------------------------------------------------------------------
// Journal preview (requirement 3.3)
// ---------------------------------------------------------------------------

/// What the books say about one touched account.
#[derive(Debug, Clone, PartialEq)]
pub struct AccountFacts {
    pub name: String,
    /// Debits less credits posted to the account up to the accounting date.
    pub balance_before: Decimal,
    /// The account's tax role, when `account_role_mappings` gives it one.
    pub tax_role: Option<TaxRole>,
}

/// What the journal builder needs from the books.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct JournalFacts {
    /// The fiscal period that holds the accounting date, when there is one.
    pub period_name: Option<String>,
    /// By account number.
    pub accounts: BTreeMap<String, AccountFacts>,
}

/// A journal payload the preview cannot read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReadableError(pub String);

impl std::fmt::Display for ReadableError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.0)
    }
}

impl std::error::Error for ReadableError {}

struct ParsedLine {
    number: String,
    debit: Decimal,
    credit: Decimal,
    tax: Option<Value>,
}

fn parse_lines(payload: &Value) -> Result<Vec<ParsedLine>, ReadableError> {
    let lines = payload
        .get("lines")
        .and_then(Value::as_array)
        .ok_or_else(|| ReadableError("the journal has no lines".into()))?;
    lines
        .iter()
        .enumerate()
        .map(|(i, l)| {
            let number = l
                .get("account_number")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|n| !n.is_empty())
                .ok_or_else(|| ReadableError(format!("line {i} has no account number")))?
                .to_string();
            let amount = |key: &str| -> Result<Decimal, ReadableError> {
                match l.get(key).and_then(Value::as_str) {
                    None => Ok(Decimal::ZERO),
                    Some(s) => Decimal::from_str_exact(s.trim())
                        .map_err(|_| ReadableError(format!("line {i} has an unreadable {key}"))),
                }
            };
            Ok(ParsedLine {
                number,
                debit: amount("debit")?,
                credit: amount("credit")?,
                tax: l.get("tax").filter(|t| t.is_object()).cloned(),
            })
        })
        .collect()
}

fn sum_checked(mut values: impl Iterator<Item = Decimal>) -> Result<Decimal, ReadableError> {
    values
        .try_fold(Decimal::ZERO, |acc, v| acc.checked_add(v))
        .ok_or_else(|| ReadableError("the journal totals are out of range".into()))
}

/// The tax effect a journal's lines declare through their `tax` objects, or why
/// there is none to show.
fn journal_tax(lines: &[ParsedLine], any_tax_account: bool) -> Result<Tax, ReadableError> {
    let mut bases: BTreeMap<String, Decimal> = BTreeMap::new();
    let mut by_code: BTreeMap<String, (Option<String>, Decimal)> = BTreeMap::new();
    for (i, line) in lines.iter().enumerate() {
        let Some(tax) = &line.tax else { continue };
        let Some(code) = tax.get("code").and_then(Value::as_str) else {
            continue;
        };
        let amount = line
            .debit
            .checked_add(line.credit)
            .ok_or_else(|| ReadableError("the journal totals are out of range".into()))?;
        let seq = tax
            .get("line_seq")
            .and_then(Value::as_i64)
            .map(|n| format!("seq:{n}"))
            .unwrap_or_else(|| format!("line:{i}"));
        if let Some(base) = dec(tax, "base_amount") {
            bases.entry(seq).or_insert(base);
        }
        let rate = tax.get("rate").and_then(Value::as_str).map(str::to_string);
        let entry = by_code
            .entry(code.to_string())
            .or_insert((rate.clone(), Decimal::ZERO));
        if entry.0.is_none() {
            entry.0 = rate;
        }
        entry.1 = entry
            .1
            .checked_add(amount)
            .ok_or_else(|| ReadableError("the journal totals are out of range".into()))?;
    }
    if by_code.is_empty() {
        return Ok(Tax::None {
            reason: if any_tax_account {
                "This journal posts to a tax account without a tax code on its lines.".to_string()
            } else {
                "No tax is recorded on this journal.".to_string()
            },
        });
    }
    let net = sum_checked(bases.values().copied())?;
    let tax = sum_checked(by_code.values().map(|(_, t)| *t))?;
    let total = net
        .checked_add(tax)
        .ok_or_else(|| ReadableError("the journal totals are out of range".into()))?;
    Ok(Tax::Effect {
        net: format_money(&net),
        tax: format_money(&tax),
        total: format_money(&total),
        by_code: by_code
            .into_iter()
            .map(|(code, (rate, tax))| TaxByCode {
                code,
                rate,
                tax: format_money(&tax),
            })
            .collect(),
    })
}

/// The readable change for a bridged journal: `payload` is the intent's
/// canonical `journal.post` payload, `currency` its functional currency.
///
/// Each touched account's `after` is its `before` plus its debits less its
/// credits, exactly. Accounts mapped to a tax role are flagged from `facts`, so
/// a role is never guessed from a name. The list of lines and balance changes is
/// shortened beyond [`MAX_JOURNAL_LINES_SHOWN`] (and further if the preview
/// would not fit the approval row), with the totals kept exact.
pub fn journal(
    payload: &Value,
    currency: &str,
    facts: &JournalFacts,
) -> Result<ReadableChange, ReadableError> {
    let lines = parse_lines(payload)?;
    if lines.is_empty() {
        return Err(ReadableError("the journal has no lines".into()));
    }
    let date = payload
        .get("accounting_date")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string();
    let total_debit = sum_checked(lines.iter().map(|l| l.debit))?;
    let total_credit = sum_checked(lines.iter().map(|l| l.credit))?;

    // Net movement per account, in order of first appearance.
    let mut order: Vec<String> = Vec::new();
    let mut net: BTreeMap<String, Decimal> = BTreeMap::new();
    for line in &lines {
        let movement = line
            .debit
            .checked_sub(line.credit)
            .ok_or_else(|| ReadableError("the journal totals are out of range".into()))?;
        match net.get_mut(&line.number) {
            Some(v) => {
                *v = v
                    .checked_add(movement)
                    .ok_or_else(|| ReadableError("the journal totals are out of range".into()))?;
            }
            None => {
                order.push(line.number.clone());
                net.insert(line.number.clone(), movement);
            }
        }
    }
    let name_of = |number: &str| -> String {
        facts
            .accounts
            .get(number)
            .map(|a| cut_chars(&a.name, MAX_NAME_CHARS))
            .unwrap_or_else(|| "account not in the chart".to_string())
    };
    let tax = journal_tax(
        &lines,
        facts.accounts.values().any(|a| a.tax_role.is_some()),
    )?;
    let carries_tax = matches!(tax, Tax::Effect { .. });

    let total = format_money(&total_debit);
    let headline = if date.is_empty() {
        format!("Post a journal of {total} {currency} with no date")
    } else {
        format!("Post a journal of {total} {currency} dated {date}")
    };
    let undo = if carries_tax {
        "A journal that carries tax cannot be undone in one step; correct it with a new journal."
    } else {
        "A person can undo it by posting a reversing journal that swaps every debit and credit."
    };

    let mut shown = MAX_JOURNAL_LINES_SHOWN;
    loop {
        let account_lines: Vec<AccountLine> = lines
            .iter()
            .take(shown)
            .map(|l| AccountLine {
                number: l.number.clone(),
                name: name_of(&l.number),
                debit: format_money(&l.debit),
                credit: format_money(&l.credit),
                tax_role: facts.accounts.get(&l.number).and_then(|a| a.tax_role),
            })
            .collect();
        let more = (lines.len() > shown).then(|| {
            let n = lines.len() - shown;
            format!("and {n} more {}", if n == 1 { "line" } else { "lines" })
        });
        let mut change = ReadableChange::new(
            headline.clone(),
            Accounts::Touched {
                lines: account_lines,
                total_debit: format_money(&total_debit),
                total_credit: format_money(&total_credit),
                more,
            },
            tax.clone(),
            undo,
        )
        .with_amount(Some(format_money(&total_debit)), Some(currency.to_string()))
        .with_model_text(
            "Description",
            payload
                .get("description")
                .and_then(Value::as_str)
                .unwrap_or_default(),
        );
        if let Some(period) = &facts.period_name {
            change = change.with_change(Change {
                subject: "Accounting period".to_string(),
                field: "Posts into".to_string(),
                before: None,
                after: Some(cut_chars(
                    &format!("{period} ({date})"),
                    MAX_NAME_CHARS + 16,
                )),
            });
        }
        for number in order.iter().take(shown) {
            let before = facts
                .accounts
                .get(number)
                .map(|a| a.balance_before)
                .unwrap_or(Decimal::ZERO);
            let moved = net.get(number).copied().unwrap_or(Decimal::ZERO);
            let after = before
                .checked_add(moved)
                .ok_or_else(|| ReadableError("the balance is out of range".into()))?;
            change = change.with_change(Change {
                subject: format!("{number} {}", name_of(number)),
                field: "Balance (debits less credits)".to_string(),
                before: Some(format_money(&before)),
                after: Some(format_money(&after)),
            });
        }
        let size = serde_json::to_string(&change)
            .map(|s| s.len())
            .unwrap_or(usize::MAX);
        if size <= MAX_PREVIEW_JSON_BYTES {
            return Ok(change);
        }
        if shown == 0 {
            return Err(ReadableError(
                "the journal is too large to review in one step".into(),
            ));
        }
        shown /= 2;
    }
}

/// Read what [`journal`] needs from the books inside `tx`: names and balances of
/// the touched accounts as of the accounting date, their tax roles, and the
/// period holding the date.
pub async fn journal_facts(
    tx: &DatabaseTransaction,
    book_id: Uuid,
    accounting_date: &str,
    account_numbers: &[String],
) -> Result<JournalFacts, GroundingError> {
    let numbers = sea_orm::Value::Array(
        sea_orm::sea_query::ArrayType::String,
        Some(Box::new(
            account_numbers
                .iter()
                .map(|n| sea_orm::Value::from(n.clone()))
                .collect(),
        )),
    );
    let balances = tx
        .query_all(Statement::from_sql_and_values(
            DbBackend::Postgres,
            "SELECT a.account_number, a.account_name, \
                    COALESCE(SUM(l.functional_debit - l.functional_credit), 0)::text AS balance \
             FROM chart_of_accounts a \
             LEFT JOIN book_journal_lines l \
               ON l.account_id = a.id AND l.book_id = $1::uuid AND l.accounting_date <= $2::date \
             WHERE a.account_number = ANY($3::text[]) \
             GROUP BY a.id, a.account_number, a.account_name",
            vec![
                book_id.to_string().into(),
                accounting_date.to_string().into(),
                numbers.clone(),
            ],
        ))
        .await?;
    let mut accounts = BTreeMap::new();
    for row in &balances {
        let number: String = row.try_get("", "account_number")?;
        let balance: String = row.try_get("", "balance")?;
        let balance_before = Decimal::from_str_exact(balance.trim())
            .map_err(|_| GroundingError::retryable("balance_unreadable"))?;
        accounts.insert(
            number,
            AccountFacts {
                name: row.try_get("", "account_name")?,
                balance_before,
                tax_role: None,
            },
        );
    }
    let roles = tx
        .query_all(Statement::from_sql_and_values(
            DbBackend::Postgres,
            "SELECT a.account_number, m.account_role \
             FROM account_role_mappings m \
             JOIN chart_of_accounts a ON a.id = m.account_id \
             WHERE m.book_id = $1::uuid \
               AND m.account_role IN ('TAX_PAYABLE', 'TAX_RECEIVABLE') \
               AND a.account_number = ANY($2::text[]) \
             ORDER BY m.priority, m.account_role",
            vec![book_id.to_string().into(), numbers],
        ))
        .await?;
    for row in &roles {
        let number: String = row.try_get("", "account_number")?;
        let role: String = row.try_get("", "account_role")?;
        if let Some(account) = accounts.get_mut(&number) {
            if account.tax_role.is_none() {
                account.tax_role = TaxRole::parse(&role);
            }
        }
    }
    let period_name = tx
        .query_one(Statement::from_sql_and_values(
            DbBackend::Postgres,
            "SELECT name FROM fiscal_periods \
             WHERE book_id = $1::uuid AND start_date <= $2::date AND end_date > $2::date \
             LIMIT 1",
            vec![
                book_id.to_string().into(),
                accounting_date.to_string().into(),
            ],
        ))
        .await?
        .and_then(|r| r.try_get::<String>("", "name").ok());
    Ok(JournalFacts {
        period_name,
        accounts,
    })
}

/// The account numbers a journal payload touches, in order, without repeats.
pub fn touched_accounts(payload: &Value) -> Vec<String> {
    let mut seen = Vec::new();
    for line in payload
        .get("lines")
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or(&[])
    {
        if let Some(n) = line.get("account_number").and_then(Value::as_str) {
            let n = n.trim().to_string();
            if !n.is_empty() && !seen.contains(&n) {
                seen.push(n);
            }
        }
    }
    seen
}

// ---------------------------------------------------------------------------
// The rule in words (requirement 3.4)
// ---------------------------------------------------------------------------

/// The rule that allowed, held or refused a write, in two parts: how it ended
/// ("Done on its own", "Held", "Refused", "Allowed") and why.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RuleWords {
    pub outcome_words: String,
    pub rule_words: String,
}

impl RuleWords {
    /// The one sentence a client shows: "Held: every action waits for a person".
    pub fn sentence(&self) -> String {
        format!("{}: {}", self.outcome_words, self.rule_words)
    }

    /// The JSON the approval reads carry as `rule`.
    pub fn to_value(&self) -> Value {
        json!({
            "outcome_words": self.outcome_words,
            "rule_words": self.rule_words,
            "text": self.sentence(),
        })
    }
}

fn floor_sentence(op: &str) -> &'static str {
    if op == "payments.release" {
        "releasing a payment always needs a person"
    } else {
        "marking a return filed always needs a person"
    }
}

/// The floor sentence of a floor operation as a client shows it, capitalised:
/// "Releasing a payment always needs a person". `None` for any other operation.
pub fn floor_words(op: &str) -> Option<String> {
    if !is_floor_operation(op) {
        return None;
    }
    let sentence = floor_sentence(op);
    let mut chars = sentence.chars();
    chars
        .next()
        .map(|first| first.to_uppercase().chain(chars).collect())
}

/// A routine rule's cap as its condition states it, through `format_money`:
/// "5000.0000 INR".
fn routine_cap(rule: &PolicyRuleRow) -> Option<String> {
    let cond = rule.condition.as_array().and_then(|conds| {
        conds
            .iter()
            .find(|c| c.get("op").and_then(Value::as_str) == Some("amount_lte"))
    })?;
    let value = dec(cond, "value")?;
    let currency = cond.get("currency").and_then(Value::as_str)?;
    Some(format!("{} {currency}", format_money(&value)))
}

fn routine_phrase(rule: &PolicyRuleRow) -> String {
    match routine_cap(rule) {
        Some(cap) => format!("Post journals up to {cap} in an open period"),
        None => "Post journals up to the workspace's cap in an open period".to_string(),
    }
}

/// How a fired rule reads. A rule is worded as a preset rule only when it is
/// exactly what the preset's builder writes under its key, rebuilt from its
/// condition so a set written before caps were canonicalised still reads
/// correctly. A rule that merely shares the key reads as its stored name, and a
/// key with no stored rule reads as "a workspace rule".
fn rule_phrase(key: &str, rules: &[PolicyRuleRow]) -> String {
    let Some(rule) = rules.iter().find(|r| r.rule_key == key) else {
        return "a workspace rule".to_string();
    };
    if !presets::is_preset_rule(rule) {
        return rule.name.clone();
    }
    match key {
        RULE_ROUTINE_JOURNAL => routine_phrase(rule),
        _ => "writes into a period that is not open".to_string(),
    }
}

/// A comparison's phrase, from the condition's own operator.
fn comparison_words(op: &str) -> &'static str {
    match op {
        "amount_gte" => "at least",
        "amount_gt" => "more than",
        "amount_lte" => "at most",
        _ => "less than",
    }
}

fn strings(cond: &Value, key: &str) -> String {
    cond.get(key)
        .and_then(Value::as_array)
        .map(|values| {
            values
                .iter()
                .filter_map(Value::as_str)
                .collect::<Vec<_>>()
                .join(", ")
        })
        .unwrap_or_default()
}

fn text(cond: &Value, key: &str) -> String {
    cond.get(key)
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string()
}

fn fact_value(cond: &Value) -> String {
    match cond.get("value") {
        Some(Value::String(s)) => s.clone(),
        Some(other) => other.to_string(),
        None => String::new(),
    }
}

/// One stored condition in words, from the condition's own operator and data.
fn condition_words(cond: &Value) -> String {
    let op = cond.get("op").and_then(Value::as_str).unwrap_or_default();
    match op {
        "command_in" => {
            let ops: Vec<String> = cond
                .get("values")
                .and_then(Value::as_array)
                .map(|values| {
                    values
                        .iter()
                        .filter_map(Value::as_str)
                        .map(|op| lower_first(&operation_words(op)))
                        .collect()
                })
                .unwrap_or_default();
            format!("the change is one of: {}", ops.join(", "))
        }
        "channel_in" => format!("it arrives through {}", strings(cond, "values")),
        "principal_kind_in" => format!("it is made by {}", strings(cond, "values")),
        "capability" => format!("the caller holds {}", text(cond, "value")),
        "scope" => format!("the workspace holds {}", text(cond, "value")),
        "target_kind_in" => format!("it changes {}", strings(cond, "values")),
        "book_scoped" => {
            if cond.get("value").and_then(Value::as_bool) == Some(true) {
                "it belongs to one book".to_string()
            } else {
                "it belongs to no one book".to_string()
            }
        }
        "amount_gte" | "amount_gt" | "amount_lte" | "amount_lt" => {
            let amount = dec(cond, "value")
                .map(|v| format_money(&v))
                .unwrap_or_else(|| text(cond, "value"));
            format!(
                "the amount is {} {amount} {}",
                comparison_words(op),
                text(cond, "currency")
            )
        }
        "fact_eq" => match (text(cond, "path").as_str(), cond.get("value")) {
            ("period_open", Some(Value::Bool(true))) => "the period is open".to_string(),
            ("period_open", Some(Value::Bool(false))) => "the period is not open".to_string(),
            (path, _) => format!("{path} is {}", fact_value(cond)),
        },
        "fact_gte" => format!("{} is at least {}", text(cond, "path"), fact_value(cond)),
        "fact_lte" => format!("{} is at most {}", text(cond, "path"), fact_value(cond)),
        "fact_in" => format!(
            "{} is one of: {}",
            text(cond, "path"),
            strings(cond, "values")
        ),
        other => format!("a condition this screen cannot word ({other})"),
    }
}

fn lower_first(text: &str) -> String {
    let mut chars = text.chars();
    chars
        .next()
        .map(|first| first.to_lowercase().chain(chars).collect())
        .unwrap_or_default()
}

/// A stored rule as one sentence for the Autonomy screen: how it ends and why,
/// in the words of [`rule_words`] ("Done on its own: Post journals up to
/// 5000.0000 INR in an open period"). A rule that is exactly a preset rule reads
/// as the preset's wording, rebuilt from its conditions. Any other rule reads as
/// its stored name followed by each of its conditions in words, so a rule that
/// shares a preset rule's key but matches more or less is never worded as it.
pub fn rule_sentence(rule: &PolicyRuleRow) -> String {
    let outcome = match rule.effect {
        PolicyEffect::Allow => "Done on its own",
        PolicyEffect::Deny => "Refused",
        PolicyEffect::RequireApproval => "Held",
    };
    if presets::is_preset_rule(rule) {
        return format!(
            "{outcome}: {}",
            rule_phrase(&rule.rule_key, std::slice::from_ref(rule))
        );
    }
    let conditions: Vec<String> = rule
        .condition
        .as_array()
        .map(|all| all.iter().map(condition_words).collect())
        .unwrap_or_default();
    if conditions.is_empty() {
        format!("{outcome}: {}. No conditions are stated.", rule.name)
    } else {
        format!(
            "{outcome}: {}. Applies when {}.",
            rule.name,
            conditions.join("; ")
        )
    }
}

/// The keys of the rules that fired in the decision, with their effect.
fn fired(decision: &PolicyDecisionRow) -> Vec<(String, PolicyEffect)> {
    decision
        .matched_rules
        .as_array()
        .map(|detail| {
            detail
                .iter()
                .filter(|r| r.get("verdict").and_then(Value::as_str) == Some("fired"))
                .filter_map(|r| {
                    let key = r.get("rule_key").and_then(Value::as_str)?;
                    let effect = PolicyEffect::parse(r.get("effect").and_then(Value::as_str)?)?;
                    Some((key.to_string(), effect))
                })
                .collect()
        })
        .unwrap_or_default()
}

fn words(outcome: &str, rule: impl Into<String>) -> RuleWords {
    RuleWords {
        outcome_words: outcome.to_string(),
        rule_words: rule.into(),
    }
}

/// The rule in words. A pure function of its inputs, evaluated in this order:
///
/// 1. a floor operation that is not refused: its floor sentence, whatever the
///    marker or preset;
/// 2. a review-always tool that is not refused: "this kind of change always
///    needs a person";
/// 3. a refusal: the matched refusing rule;
/// 4. an allow decided by the policy decision: "Done on its own" with the rule;
/// 5. a hold by a matched rule, or because part of the change could not be
///    checked;
/// 6. a hold with no matched rule: the preset in words.
///
/// An allow that a person's click decided (a chat proposal) is "Allowed", never
/// "Done on its own". Caps are re-rendered through `format_money`.
pub fn rule_words(
    op: &str,
    review: Review,
    decision: &PolicyDecisionRow,
    approver_spec: &Value,
    rules: &[PolicyRuleRow],
) -> RuleWords {
    let outcome = decision.outcome;
    if is_floor_operation(op) && outcome != PolicyEffect::Deny {
        return words("Held", floor_sentence(op));
    }
    if review == Review::Always && outcome != PolicyEffect::Deny {
        return words("Held", "this kind of change always needs a person");
    }
    let fired = fired(decision);
    let first = |effect: PolicyEffect| {
        fired
            .iter()
            .find(|(_, e)| *e == effect)
            .map(|(key, _)| rule_phrase(key, rules))
    };
    match outcome {
        PolicyEffect::Deny => words(
            "Refused",
            first(PolicyEffect::Deny)
                .unwrap_or_else(|| "the workspace refuses this kind of change".to_string()),
        ),
        PolicyEffect::Allow => {
            let rule = first(PolicyEffect::Allow)
                .unwrap_or_else(|| "the workspace allows this kind of change".to_string());
            if approver_spec.get("decider").and_then(Value::as_str) == Some("policy") {
                words("Done on its own", rule)
            } else {
                words("Allowed", format!("{rule}; a person approved it"))
            }
        }
        PolicyEffect::RequireApproval => {
            if let Some(rule) = first(PolicyEffect::RequireApproval) {
                return words("Held", rule);
            }
            if approver_spec.get("reason").and_then(Value::as_str) == Some("unverifiable_input") {
                return words(
                    "Held",
                    "part of this change could not be checked, so a person decides",
                );
            }
            // A hold no rule explains is the set's default effect. The set is
            // named by what it is, not by one rule's key: only a set exactly
            // equal to a preset's output reads as that preset.
            match presets::classify_rules(PolicyEffect::RequireApproval, rules) {
                Preset::RoutineOnItsOwn { cap, currency } => words(
                    "Held",
                    format!(
                        "outside what Routine on its own does without a person \
                         (it only covers journals up to {cap} {currency} in an open period)"
                    ),
                ),
                Preset::ReviewEverything => words(
                    "Held",
                    "every action waits for a person (Review everything)",
                ),
                Preset::Custom => words(
                    "Held",
                    "outside the rules that let a change through without a person",
                ),
            }
        }
    }
}

// ---------------------------------------------------------------------------
// Approval reads (requirement 3.1, 3.4)
// ---------------------------------------------------------------------------

/// The channel the copilot lane resolves on (`RequestChannel::Mcp`), recorded by
/// the server on every approval request and policy decision it makes.
const COPILOT_CHANNEL: &str = "MCP";

/// Is this approval the record of an AI write? The `copilot:` reference is
/// something a requester writes, so it counts only when the server also
/// recorded the request on the copilot channel, which a caller cannot choose.
pub fn is_ai_approval(row: &ApprovalRow) -> bool {
    row.request_channel.as_deref() == Some(COPILOT_CHANNEL)
        && row
            .proposal_ref
            .as_deref()
            .is_some_and(|r| r.starts_with("copilot:"))
}

/// Does `decision` judge exactly this approval's write? The decision an approval
/// points at is taken from fields a requester supplies, so the words are derived
/// only when the decision was recorded on the copilot channel for the same
/// operation and the same bound digest.
pub fn decision_binds(row: &ApprovalRow, decision: &PolicyDecisionRow) -> bool {
    decision.channel.as_deref() == Some(COPILOT_CHANNEL)
        && decision.command_type == row.operation
        && decision.payload_digest == row.bound_digest
}

/// The policy decision an AI approval was judged by, from its `policy_versions`.
pub fn decision_id_of(row: &ApprovalRow) -> Option<Uuid> {
    row.policy_versions
        .get("policy_decision_id")
        .and_then(Value::as_str)
        .and_then(|s| Uuid::parse_str(s).ok())
}

/// What `get_approval` and `list_approvals` add to an approval row:
/// `readable` (its stored preview, when it is a readable change) and `rule` (the
/// rule in words, from the recorded decision). Both are `null` for an approval
/// that is not an AI write, and `rule` is `null` when the decision is gone or
/// does not judge this approval's write.
pub fn approval_words(
    row: &ApprovalRow,
    decision: Option<&PolicyDecisionRow>,
    rules: &[PolicyRuleRow],
) -> (Value, Value) {
    if !is_ai_approval(row) {
        return (Value::Null, Value::Null);
    }
    let readable = match row.impact_preview.get("headline") {
        Some(Value::String(h)) if !h.trim().is_empty() => row.impact_preview.clone(),
        _ => Value::Null,
    };
    let rule = decision
        .filter(|d| decision_binds(row, d))
        .map(|d| {
            rule_words(
                &row.operation,
                registry::review_for_op(&row.operation),
                d,
                &row.approver_spec,
                rules,
            )
            .to_value()
        })
        .unwrap_or(Value::Null);
    (readable, rule)
}

#[cfg(test)]
mod tests;
