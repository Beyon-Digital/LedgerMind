//! One planner for every bulk change to the chart of accounts: the country
//! starter chart, a CSV import and a firm's template (spec
//! `suite-payments-onboarding-workbench`, requirements 3 and 4).
//!
//! [`plan`] is pure. It takes the rows someone wants and the chart as it is,
//! and says for each row what would happen and, when nothing can, why, in
//! words a person can act on. [`apply`] then writes exactly the planned
//! creates and updates inside the caller's transaction. A caller that previews
//! first compares [`digest`] before applying, so what is written is what was
//! shown.
//!
//! What never happens, under any policy: an account's type changes while it
//! has entries or is used for posting (a role mapping or a bank account), and
//! an account is deleted or deactivated. Under [`Policy::AddMissing`] and
//! [`Policy::ReplaceUnused`] an account with entries is not touched at all.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use sea_orm::{ConnectionTrait, DatabaseBackend, DatabaseTransaction, DbErr, Statement};
use serde_json::{json, Value};
use uuid::Uuid;

use crate::accounting::types::AccountType;
use crate::accounting::AccountSpec;
use crate::finance::commands::digest::{canonical_json, sha256_hex};

/// The most rows one plan takes.
pub const MAX_ROWS: usize = 2_000;
/// `chart_of_accounts.account_number` is `VARCHAR(31)`.
pub const MAX_NUMBER_CHARS: usize = 31;
/// `chart_of_accounts.account_name` is `VARCHAR(127)`.
pub const MAX_NAME_CHARS: usize = 127;

/// An account as the chart has it now.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExistingAccount {
    pub id: Uuid,
    pub number: String,
    pub name: String,
    /// The stored type token.
    pub kind: String,
    /// The parent account's number, when it has one.
    pub parent: Option<String>,
    /// Any journal line, on either lane, names this account.
    pub has_postings: bool,
    /// A posting role or a bank account points at this account.
    pub in_use: bool,
}

/// A row someone wants in the chart.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChartRow {
    /// Where the row came from, counted from 1 (a CSV's first data row is 1).
    pub row: usize,
    pub number: String,
    pub name: String,
    /// The type as written; synonyms are accepted ([`parse_kind`]).
    pub kind: String,
    /// `None`: the source says nothing about the parent, so it is left alone.
    /// `Some(None)`: no parent. `Some(Some(number))`: that account.
    pub parent: Option<Option<String>>,
}

/// What to do with a row whose number is already in the chart.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Policy {
    /// Add what is missing and leave every existing account as it is (the
    /// starter chart).
    AddMissing,
    /// Also bring an existing account in line, unless it has entries or is
    /// used for posting: those are kept untouched (the starter chart on
    /// request, and a firm's template).
    ReplaceUnused,
    /// Update names and parents; change a type only where nothing has been
    /// posted and nothing posts to it, and say so on the row otherwise (a CSV
    /// a person prepared).
    Import,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    Create,
    Update,
    Unchanged,
    /// The chart's own account stays; the row changes nothing.
    Keep,
    Invalid,
}

impl Action {
    pub fn as_str(self) -> &'static str {
        match self {
            Action::Create => "create",
            Action::Update => "update",
            Action::Unchanged => "unchanged",
            Action::Keep => "keep",
            Action::Invalid => "invalid",
        }
    }
}

/// One row of a plan.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlannedRow {
    pub row: usize,
    pub number: String,
    pub name: String,
    /// The type, when the row's type is one we know.
    pub kind: Option<AccountType>,
    /// The type as written.
    pub kind_text: String,
    pub parent: Option<Option<String>>,
    pub action: Action,
    /// For an update: which of `name`, `type` and `parent` change.
    pub changes: Vec<&'static str>,
    /// Why the row is invalid or kept, in plain words.
    pub messages: Vec<String>,
}

impl PlannedRow {
    pub fn to_json(&self) -> Value {
        json!({
            "row": self.row,
            "code": self.number,
            "name": self.name,
            "type": self.kind.map(|k| k.as_str()).unwrap_or(self.kind_text.as_str()),
            "parent": match &self.parent {
                Some(Some(parent)) => Value::String(parent.clone()),
                _ => Value::Null,
            },
            "parent_given": self.parent.is_some(),
            "action": self.action.as_str(),
            "changes": self.changes,
            "messages": self.messages,
        })
    }
}

/// The type a person means. The stored tokens, their plurals, and the two
/// everyday words that differ from them.
pub fn parse_kind(text: &str) -> Option<AccountType> {
    match text.trim().to_ascii_uppercase().as_str() {
        "ASSET" | "ASSETS" => Some(AccountType::Asset),
        "LIABILITY" | "LIABILITIES" => Some(AccountType::Liability),
        "EQUITY" | "CAPITAL" => Some(AccountType::Equity),
        "REVENUE" | "REVENUES" | "INCOME" => Some(AccountType::Revenue),
        "EXPENSE" | "EXPENSES" => Some(AccountType::Expense),
        _ => None,
    }
}

/// The type as a person reads it.
pub fn kind_word(kind: AccountType) -> &'static str {
    match kind {
        AccountType::Asset => "Asset",
        AccountType::Liability => "Liability",
        AccountType::Equity => "Equity",
        AccountType::Revenue => "Income",
        AccountType::Expense => "Expense",
    }
}

fn stored_word(token: &str) -> String {
    AccountType::parse(token)
        .map(|k| kind_word(k).to_string())
        .unwrap_or_else(|| token.to_string())
}

fn list_rows(rows: &[usize]) -> String {
    let words: Vec<String> = rows.iter().map(|r| r.to_string()).collect();
    match words.len() {
        0 => String::new(),
        1 => format!("row {}", words[0]),
        n => format!("rows {} and {}", words[..n - 1].join(", "), words[n - 1]),
    }
}

/// Plan `rows` against the chart. Pure and deterministic: the same rows and
/// chart always give the same plan, row for row.
pub fn plan(rows: &[ChartRow], existing: &[ExistingAccount], policy: Policy) -> Vec<PlannedRow> {
    let by_number: HashMap<&str, &ExistingAccount> =
        existing.iter().map(|a| (a.number.as_str(), a)).collect();

    // 1. Each row on its own.
    let mut planned: Vec<PlannedRow> = rows
        .iter()
        .map(|row| {
            let number = row.number.trim().to_string();
            let name = row.name.trim().to_string();
            let kind = parse_kind(&row.kind);
            let parent = row.parent.as_ref().map(|p| {
                p.as_ref()
                    .map(|n| n.trim().to_string())
                    .filter(|n| !n.is_empty())
            });
            let mut messages = Vec::new();
            if number.is_empty() {
                messages.push("The code is missing.".to_string());
            } else if number.chars().count() > MAX_NUMBER_CHARS {
                messages.push(format!(
                    "The code is longer than {MAX_NUMBER_CHARS} characters."
                ));
            } else if number.chars().any(char::is_control) {
                messages.push("The code has a character that cannot be used.".to_string());
            }
            if name.is_empty() {
                messages.push("The name is missing.".to_string());
            } else if name.chars().count() > MAX_NAME_CHARS {
                messages.push(format!(
                    "The name is longer than {MAX_NAME_CHARS} characters."
                ));
            } else if name.chars().any(char::is_control) {
                messages.push("The name has a character that cannot be used.".to_string());
            }
            if kind.is_none() {
                let written = row.kind.trim();
                messages.push(if written.is_empty() {
                    "The type is missing. Use Asset, Liability, Equity, Income or Expense."
                        .to_string()
                } else {
                    format!(
                        "\"{written}\" is not a type we know. Use Asset, Liability, Equity, \
                         Income or Expense."
                    )
                });
            }
            if !number.is_empty() && parent.as_ref().and_then(|p| p.as_deref()) == Some(&number) {
                messages.push("An account cannot be its own parent.".to_string());
            }
            PlannedRow {
                row: row.row,
                number,
                name,
                kind,
                kind_text: row.kind.trim().to_string(),
                parent,
                action: Action::Unchanged,
                changes: Vec::new(),
                messages,
            }
        })
        .collect();

    // 2. The same code twice.
    let mut seen: BTreeMap<String, Vec<usize>> = BTreeMap::new();
    for (index, row) in planned.iter().enumerate() {
        if !row.number.is_empty() {
            seen.entry(row.number.clone()).or_default().push(index);
        }
    }
    for indexes in seen.values().filter(|i| i.len() > 1) {
        for &index in indexes {
            let others: Vec<usize> = indexes
                .iter()
                .filter(|&&other| other != index)
                .map(|&other| planned[other].row)
                .collect();
            let number = planned[index].number.clone();
            planned[index]
                .messages
                .push(format!("Code {number} is also on {}.", list_rows(&others)));
        }
    }
    // The one row that speaks for a code (none when the code repeats).
    let row_of: HashMap<String, usize> = seen
        .iter()
        .filter(|(_, indexes)| indexes.len() == 1)
        .map(|(number, indexes)| (number.clone(), indexes[0]))
        .collect();

    // 3. Against the chart: the type rule.
    for row in planned.iter_mut() {
        let (Some(kind), Some(account)) = (row.kind, by_number.get(row.number.as_str())) else {
            continue;
        };
        if policy != Policy::Import || account.kind == kind.as_str() {
            continue;
        }
        let stays = stored_word(&account.kind);
        if account.has_postings {
            row.messages.push(format!(
                "Account {} already has entries, so its type stays {stays}.",
                row.number
            ));
        } else if account.in_use {
            row.messages.push(format!(
                "Account {} is used for posting (a role or a bank account), so its type stays \
                 {stays}.",
                row.number
            ));
        }
    }

    // 4. Parents: they exist, they are sound, the chain does not loop and the
    //    types agree. A row under `AddMissing` or `ReplaceUnused` that will be
    //    kept changes no parent, so it is checked as the chart has it.
    let keeps = |row: &PlannedRow| -> bool {
        let Some(account) = by_number.get(row.number.as_str()) else {
            return false;
        };
        match policy {
            Policy::AddMissing => true,
            Policy::ReplaceUnused => account.has_postings || account.in_use,
            Policy::Import => false,
        }
    };
    // Rows that fail a check below, to a fixed point: a parent that turns out
    // invalid makes its children invalid too.
    loop {
        let invalid: BTreeSet<usize> = planned
            .iter()
            .enumerate()
            .filter(|(_, r)| !r.messages.is_empty())
            .map(|(i, _)| i)
            .collect();
        // The parent every account will have once the valid rows are applied.
        let mut parent_of: HashMap<String, Option<String>> = existing
            .iter()
            .map(|a| (a.number.clone(), a.parent.clone()))
            .collect();
        let mut kind_of: HashMap<String, String> = existing
            .iter()
            .map(|a| (a.number.clone(), a.kind.clone()))
            .collect();
        for (index, row) in planned.iter().enumerate() {
            if invalid.contains(&index) || keeps(row) || row_of.get(&row.number) != Some(&index) {
                continue;
            }
            if let Some(parent) = &row.parent {
                parent_of.insert(row.number.clone(), parent.clone());
            } else {
                parent_of.entry(row.number.clone()).or_insert(None);
            }
            if let Some(kind) = row.kind {
                kind_of.insert(row.number.clone(), kind.as_str().to_string());
            }
        }

        let mut found: Vec<(usize, String)> = Vec::new();
        for (index, row) in planned.iter().enumerate() {
            if invalid.contains(&index) || keeps(row) {
                continue;
            }
            // The parent the account will have: the one the row names, else
            // the one it already has.
            let inherited = by_number
                .get(row.number.as_str())
                .and_then(|a| a.parent.clone());
            let parent = match &row.parent {
                Some(named) => named.clone(),
                None => inherited,
            };
            let Some(parent) = &parent else {
                continue;
            };
            // A parent the row names must itself be sound. A parent the
            // account already has is in the chart, whatever its row says.
            if row.parent.is_some() {
                if let Some(&parent_index) = row_of.get(parent) {
                    if invalid.contains(&parent_index) {
                        found.push((
                            index,
                            format!(
                                "Parent {parent} is on row {}, which has a problem.",
                                planned[parent_index].row
                            ),
                        ));
                        continue;
                    }
                } else if seen.contains_key(parent) && !by_number.contains_key(parent.as_str()) {
                    found.push((
                        index,
                        format!("Parent {parent} is on more than one row of this file."),
                    ));
                    continue;
                } else if !by_number.contains_key(parent.as_str()) {
                    found.push((
                        index,
                        format!("Parent {parent} is not in this file or in your chart."),
                    ));
                    continue;
                }
            }
            // The chain from this row upwards.
            let mut chain = vec![row.number.clone()];
            let mut cursor = Some(parent.clone());
            let mut looped = false;
            while let Some(next) = cursor {
                if next == row.number {
                    looped = true;
                    chain.push(next);
                    break;
                }
                if chain.contains(&next) {
                    // A loop further up that this row is not part of: the row
                    // that closes it reports it.
                    break;
                }
                chain.push(next.clone());
                cursor = parent_of.get(&next).cloned().flatten();
            }
            if looped {
                found.push((
                    index,
                    format!("Its parents form a loop: {}.", chain.join(" → ")),
                ));
                continue;
            }
            if let (Some(kind), Some(parent_kind)) = (row.kind, kind_of.get(parent)) {
                if parent_kind != kind.as_str() {
                    let word = stored_word(parent_kind);
                    let article = if word.starts_with(['A', 'E', 'I']) {
                        "an"
                    } else {
                        "a"
                    };
                    found.push((
                        index,
                        format!(
                            "Parent {parent} is {article} {word} account, but this row is {}.",
                            kind_word(kind)
                        ),
                    ));
                }
            }
        }
        // A row that retypes an account must not leave an account under it
        // behind in the old type. A child that is a row of this file reports
        // the mismatch itself (above); a child the file does not name is
        // reported here, on the row that would cause it.
        let reports_itself = |number: &str| -> bool {
            row_of
                .get(number)
                .is_some_and(|&child| !invalid.contains(&child) && !keeps(&planned[child]))
        };
        for (index, row) in planned.iter().enumerate() {
            if invalid.contains(&index)
                || keeps(row)
                || row_of.get(&row.number) != Some(&index)
                || found.iter().any(|(i, _)| *i == index)
            {
                continue;
            }
            let Some(kind) = row.kind else { continue };
            let mut stranded: Vec<&String> = parent_of
                .iter()
                .filter(|(child, parent)| {
                    parent.as_deref() == Some(row.number.as_str())
                        && !reports_itself(child)
                        && kind_of.get(*child).is_some_and(|k| k != kind.as_str())
                })
                .map(|(child, _)| child)
                .collect();
            stranded.sort();
            if let Some(child) = stranded.first() {
                found.push((
                    index,
                    format!(
                        "Account {child} sits under this account and is {}, not {}. Change both \
                         in the same file.",
                        stored_word(&kind_of[*child]),
                        kind_word(kind)
                    ),
                ));
            }
        }
        if found.is_empty() {
            break;
        }
        for (index, message) in found {
            planned[index].messages.push(message);
        }
    }

    // 5. What each row does.
    for row in planned.iter_mut() {
        if !row.messages.is_empty() {
            row.action = Action::Invalid;
            continue;
        }
        let kind = row.kind.expect("a row without a type has a message");
        let Some(account) = by_number.get(row.number.as_str()) else {
            row.action = Action::Create;
            continue;
        };
        let mut changes = Vec::new();
        if account.name != row.name {
            changes.push("name");
        }
        if account.kind != kind.as_str() {
            changes.push("type");
        }
        if let Some(parent) = &row.parent {
            if *parent != account.parent {
                changes.push("parent");
            }
        }
        if changes.is_empty() {
            row.action = Action::Unchanged;
            continue;
        }
        let kept = |why: &str| {
            format!(
                "Account {} is already in your chart as \"{}\" ({}). {why}",
                account.number,
                account.name,
                stored_word(&account.kind)
            )
        };
        match policy {
            Policy::AddMissing => {
                row.action = Action::Keep;
                row.messages.push(kept("It is left as it is."));
            }
            Policy::ReplaceUnused if account.has_postings => {
                row.action = Action::Keep;
                row.messages
                    .push(kept("It has entries, so it is left as it is."));
            }
            Policy::ReplaceUnused if account.in_use => {
                row.action = Action::Keep;
                row.messages.push(kept(
                    "It is used for posting (a role or a bank account), so it is left as it is.",
                ));
            }
            Policy::ReplaceUnused | Policy::Import => {
                row.action = Action::Update;
                row.changes = changes;
            }
        }
    }
    planned
}

/// How many rows take each action.
pub fn counts(planned: &[PlannedRow]) -> Value {
    let count = |action: Action| planned.iter().filter(|r| r.action == action).count();
    json!({
        "create": count(Action::Create),
        "update": count(Action::Update),
        "unchanged": count(Action::Unchanged),
        "keep": count(Action::Keep),
        "invalid": count(Action::Invalid),
    })
}

/// Whether the plan can be applied: nothing is invalid.
pub fn can_apply(planned: &[PlannedRow]) -> bool {
    planned.iter().all(|r| r.action != Action::Invalid)
}

/// The plan's fingerprint. A preview returns it and an apply sends it back, so
/// a chart that changed in between is caught instead of applied blind.
pub fn digest(planned: &[PlannedRow]) -> String {
    let rows: Vec<Value> = planned.iter().map(PlannedRow::to_json).collect();
    sha256_hex(&canonical_json(&Value::Array(rows)))
}

/// What [`apply`] wrote.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Applied {
    pub created: Vec<String>,
    pub updated: Vec<String>,
    pub unchanged: usize,
    pub kept: usize,
    /// The id of every account created or updated.
    pub account_ids: Vec<Uuid>,
}

impl Applied {
    pub fn to_json(&self) -> Value {
        json!({
            "created": self.created,
            "updated": self.updated,
            "unchanged": self.unchanged,
            "kept": self.kept,
            "account_ids": self.account_ids.iter().map(Uuid::to_string).collect::<Vec<_>>(),
        })
    }
}

fn stmt(sql: &str, values: Vec<sea_orm::Value>) -> Statement {
    Statement::from_sql_and_values(DatabaseBackend::Postgres, sql, values)
}

/// Hold every other writer of the chart off until the caller's transaction
/// ends, so the plan made next is the plan applied. Readers are not blocked.
pub async fn lock_chart(tx: &DatabaseTransaction) -> Result<(), DbErr> {
    tx.execute_unprepared(
        "LOCK TABLE chart_of_accounts, chart_account_parents IN SHARE ROW EXCLUSIVE MODE",
    )
    .await?;
    Ok(())
}

/// The chart as it is, ordered by number.
pub async fn load_existing(tx: &DatabaseTransaction) -> Result<Vec<ExistingAccount>, DbErr> {
    let rows = tx
        .query_all(stmt(
            "SELECT a.id, a.account_number, a.account_name, a.account_type::text AS account_type, \
                    p.account_number AS parent_number, \
                    (EXISTS (SELECT 1 FROM book_journal_lines l WHERE l.account_id = a.id) \
                     OR EXISTS (SELECT 1 FROM projected_ledger_entries e \
                                WHERE e.account_id = a.id)) AS has_postings, \
                    (EXISTS (SELECT 1 FROM account_role_mappings m WHERE m.account_id = a.id) \
                     OR EXISTS (SELECT 1 FROM bank_accounts b \
                                WHERE b.ledger_account_id = a.id \
                                   OR b.clearing_account_id = a.id)) AS in_use \
             FROM chart_of_accounts a \
             LEFT JOIN chart_account_parents h ON h.account_id = a.id \
             LEFT JOIN chart_of_accounts p ON p.id = h.parent_account_id \
             ORDER BY a.account_number",
            vec![],
        ))
        .await?;
    rows.iter()
        .map(|row| {
            Ok(ExistingAccount {
                id: row.try_get("", "id")?,
                number: row.try_get("", "account_number")?,
                name: row.try_get("", "account_name")?,
                kind: row.try_get("", "account_type")?,
                parent: row.try_get("", "parent_number")?,
                has_postings: row.try_get("", "has_postings")?,
                in_use: row.try_get("", "in_use")?,
            })
        })
        .collect()
}

/// Write the plan's creates and updates. The caller holds [`lock_chart`] and
/// has refused a plan that cannot be applied; an invalid row here is a defect
/// and stops the write.
pub async fn apply(
    tx: &DatabaseTransaction,
    tenant_id: &str,
    planned: &[PlannedRow],
    existing: &[ExistingAccount],
) -> Result<Applied, DbErr> {
    if !can_apply(planned) {
        return Err(DbErr::Custom("chart_plan:invalid_rows".into()));
    }
    let mut ids: HashMap<String, Uuid> =
        existing.iter().map(|a| (a.number.clone(), a.id)).collect();
    let mut applied = Applied::default();

    // Accounts first, so a parent named by a later row already exists.
    for row in planned {
        match row.action {
            Action::Create => {
                let kind = row.kind.expect("a valid row has a type");
                let id = crate::accounting::insert_chart_account(
                    tx,
                    tenant_id,
                    &AccountSpec {
                        account_number: row.number.clone(),
                        account_name: row.name.clone(),
                        account_type: kind.as_str().to_string(),
                        is_active: Some(true),
                    },
                )
                .await?;
                ids.insert(row.number.clone(), id);
                applied.created.push(row.number.clone());
                applied.account_ids.push(id);
            }
            Action::Update => {
                let kind = row.kind.expect("a valid row has a type");
                let id = *ids
                    .get(&row.number)
                    .ok_or_else(|| DbErr::Custom("chart_plan:update_target_missing".into()))?;
                if row.changes.contains(&"name") || row.changes.contains(&"type") {
                    tx.execute(stmt(
                        "UPDATE chart_of_accounts SET account_name = $2, account_type = $3 \
                         WHERE id = $1",
                        vec![id.into(), row.name.clone().into(), kind.as_str().into()],
                    ))
                    .await?;
                }
                applied.updated.push(row.number.clone());
                applied.account_ids.push(id);
            }
            Action::Unchanged => applied.unchanged += 1,
            Action::Keep => applied.kept += 1,
            Action::Invalid => unreachable!("refused above"),
        }
    }

    for row in planned {
        let writes_parent = match row.action {
            Action::Create => row.parent.is_some(),
            Action::Update => row.changes.contains(&"parent"),
            _ => false,
        };
        if !writes_parent {
            continue;
        }
        let id = ids[&row.number];
        match row.parent.as_ref().and_then(|p| p.as_ref()) {
            Some(parent) => {
                let parent_id = *ids
                    .get(parent)
                    .ok_or_else(|| DbErr::Custom("chart_plan:parent_missing".into()))?;
                tx.execute(stmt(
                    "INSERT INTO chart_account_parents (account_id, parent_account_id) \
                     VALUES ($1, $2) \
                     ON CONFLICT (account_id) DO UPDATE \
                     SET parent_account_id = EXCLUDED.parent_account_id, updated_at = NOW()",
                    vec![id.into(), parent_id.into()],
                ))
                .await?;
            }
            None => {
                tx.execute(stmt(
                    "DELETE FROM chart_account_parents WHERE account_id = $1",
                    vec![id.into()],
                ))
                .await?;
            }
        }
    }
    Ok(applied)
}

/// The chart after `planned` is applied, for tests and for a second plan.
pub fn after(planned: &[PlannedRow], existing: &[ExistingAccount]) -> Vec<ExistingAccount> {
    let mut chart: BTreeMap<String, ExistingAccount> = existing
        .iter()
        .map(|a| (a.number.clone(), a.clone()))
        .collect();
    for row in planned {
        let Some(kind) = row.kind else { continue };
        match row.action {
            Action::Create => {
                chart.insert(
                    row.number.clone(),
                    ExistingAccount {
                        id: Uuid::nil(),
                        number: row.number.clone(),
                        name: row.name.clone(),
                        kind: kind.as_str().to_string(),
                        parent: row.parent.clone().flatten(),
                        has_postings: false,
                        in_use: false,
                    },
                );
            }
            Action::Update => {
                if let Some(account) = chart.get_mut(&row.number) {
                    account.name = row.name.clone();
                    account.kind = kind.as_str().to_string();
                    if let Some(parent) = &row.parent {
                        account.parent = parent.clone();
                    }
                }
            }
            _ => {}
        }
    }
    chart.into_values().collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn account(number: &str, name: &str, kind: &str) -> ExistingAccount {
        ExistingAccount {
            id: Uuid::new_v4(),
            number: number.into(),
            name: name.into(),
            kind: kind.into(),
            parent: None,
            has_postings: false,
            in_use: false,
        }
    }

    fn row(row: usize, number: &str, name: &str, kind: &str, parent: Option<&str>) -> ChartRow {
        ChartRow {
            row,
            number: number.into(),
            name: name.into(),
            kind: kind.into(),
            parent: Some(parent.map(str::to_string)),
        }
    }

    #[test]
    fn a_new_row_is_created_and_an_equal_row_is_unchanged() {
        let chart = vec![account("1000", "Cash", "ASSET")];
        let rows = vec![
            row(1, "1000", "Cash", "Asset", None),
            row(2, "1010", "Petty cash", "assets", Some("1000")),
        ];
        let planned = plan(&rows, &chart, Policy::Import);
        assert_eq!(planned[0].action, Action::Unchanged);
        assert_eq!(planned[1].action, Action::Create);
        assert!(can_apply(&planned));
    }

    #[test]
    fn problems_are_said_in_words_on_the_row() {
        let chart = vec![account("1000", "Cash", "ASSET")];
        let rows = vec![
            row(1, "2000", "Payables", "Liabilty", None),
            row(2, "3000", "Capital", "Equity", None),
            row(3, "3000", "Capital again", "Equity", None),
            row(4, "", "No code", "Asset", None),
            row(5, "4000", "Sales", "Income", Some("9999")),
            row(6, "5000", "Costs", "Expense", Some("1000")),
        ];
        let planned = plan(&rows, &chart, Policy::Import);
        assert!(planned.iter().all(|r| r.action == Action::Invalid));
        assert_eq!(
            planned[0].messages,
            vec![
                "\"Liabilty\" is not a type we know. Use Asset, Liability, Equity, Income or \
                 Expense."
            ]
        );
        assert_eq!(planned[1].messages, vec!["Code 3000 is also on row 3."]);
        assert_eq!(planned[2].messages, vec!["Code 3000 is also on row 2."]);
        assert_eq!(planned[3].messages, vec!["The code is missing."]);
        assert_eq!(
            planned[4].messages,
            vec!["Parent 9999 is not in this file or in your chart."]
        );
        assert_eq!(
            planned[5].messages,
            vec!["Parent 1000 is an Asset account, but this row is Expense."]
        );
    }

    #[test]
    fn a_loop_of_parents_is_reported_on_every_row_in_it() {
        let rows = vec![
            row(1, "1000", "A", "Asset", Some("1200")),
            row(2, "1100", "B", "Asset", Some("1000")),
            row(3, "1200", "C", "Asset", Some("1100")),
            row(4, "1300", "D", "Asset", Some("1000")),
        ];
        let planned = plan(&rows, &[], Policy::Import);
        assert_eq!(
            planned[0].messages,
            vec!["Its parents form a loop: 1000 → 1200 → 1100 → 1000."]
        );
        assert_eq!(planned[1].action, Action::Invalid);
        assert_eq!(planned[2].action, Action::Invalid);
        // Not in the loop, but its parent cannot be written.
        assert_eq!(
            planned[3].messages,
            vec!["Parent 1000 is on row 1, which has a problem."]
        );
    }

    #[test]
    fn a_loop_through_the_existing_chart_is_found() {
        let mut child = account("1100", "Receivables", "ASSET");
        child.parent = Some("1000".into());
        let chart = vec![account("1000", "Cash", "ASSET"), child];
        let rows = vec![row(1, "1000", "Cash", "Asset", Some("1100"))];
        let planned = plan(&rows, &chart, Policy::Import);
        assert_eq!(
            planned[0].messages,
            vec!["Its parents form a loop: 1000 → 1100 → 1000."]
        );
    }

    #[test]
    fn import_never_changes_the_type_of_an_account_with_entries() {
        let mut posted = account("1000", "Cash", "ASSET");
        posted.has_postings = true;
        let mut mapped = account("1100", "Receivables", "ASSET");
        mapped.in_use = true;
        let chart = vec![posted, mapped, account("1200", "Bank", "ASSET")];
        let rows = vec![
            row(1, "1000", "Cash in hand", "Expense", None),
            row(2, "1100", "Debtors", "Liability", None),
            row(3, "1200", "Loan", "Liability", None),
        ];
        let planned = plan(&rows, &chart, Policy::Import);
        assert_eq!(
            planned[0].messages,
            vec!["Account 1000 already has entries, so its type stays Asset."]
        );
        assert_eq!(
            planned[1].messages,
            vec![
                "Account 1100 is used for posting (a role or a bank account), so its type stays \
                 Asset."
            ]
        );
        assert_eq!(planned[2].action, Action::Update);
        assert_eq!(planned[2].changes, vec!["name", "type"]);

        // The name and parent of an account with entries can still change.
        let rows = vec![row(1, "1000", "Cash in hand", "Asset", Some("1200"))];
        let planned = plan(&rows, &chart, Policy::Import);
        assert_eq!(planned[0].action, Action::Update);
        assert_eq!(planned[0].changes, vec!["name", "parent"]);
    }

    #[test]
    fn retyping_a_parent_cannot_strand_its_children() {
        let mut child = account("1100", "Receivables", "ASSET");
        child.parent = Some("1000".into());
        let chart = vec![account("1000", "Current assets", "ASSET"), child];
        let alone = vec![row(1, "1000", "Current assets", "Liability", None)];
        assert_eq!(
            plan(&alone, &chart, Policy::Import)[0].messages,
            vec![
                "Account 1100 sits under this account and is Asset, not Liability. Change both in \
                 the same file."
            ]
        );
        // Both in one file is fine.
        let both = vec![
            row(1, "1000", "Current liabilities", "Liability", None),
            row(2, "1100", "Payables", "Liability", Some("1000")),
        ];
        assert!(can_apply(&plan(&both, &chart, Policy::Import)));
    }

    #[test]
    fn a_row_that_says_nothing_about_the_parent_leaves_it() {
        let mut child = account("1100", "Receivables", "ASSET");
        child.parent = Some("1000".into());
        let chart = vec![account("1000", "Cash", "ASSET"), child];
        let mut silent = row(1, "1100", "Receivables", "Asset", None);
        silent.parent = None;
        assert_eq!(
            plan(&[silent], &chart, Policy::Import)[0].action,
            Action::Unchanged
        );
        let cleared = row(1, "1100", "Receivables", "Asset", None);
        let planned = plan(&[cleared], &chart, Policy::Import);
        assert_eq!(planned[0].action, Action::Update);
        assert_eq!(planned[0].changes, vec!["parent"]);
    }

    #[test]
    fn the_digest_follows_the_plan() {
        let rows = vec![row(1, "1000", "Cash", "Asset", None)];
        let empty = plan(&rows, &[], Policy::Import);
        let present = plan(&rows, &[account("1000", "Cash", "ASSET")], Policy::Import);
        assert_eq!(digest(&empty), digest(&plan(&rows, &[], Policy::Import)));
        assert_ne!(digest(&empty), digest(&present));
    }
}
