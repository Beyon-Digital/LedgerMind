//! The setup checklist (spec `suite-payments-onboarding-workbench`,
//! requirement 6): what a workspace still needs before its books are ready.
//!
//! Every item's state is worked out from the books each time it is read: the
//! company's details, the chart, a tax registration, opening balances, a bank
//! account, and a first invoice or bill. Nothing records that a person saw,
//! skipped or dismissed a step, so the list is the same for everyone and can
//! never disagree with the books.
//!
//! Two items can be done without their record existing:
//!
//! * opening balances are `skipped` once the books carry entries of their own
//!   and no opening batch is posted (the workspace started from nothing, or
//!   chose not to bring balances in);
//! * a person who keeps the books, or a firm's template, can say the company
//!   does not need a tax registration,
//!   opening balances or a bank account ([`super::choices`]). That is a
//!   standing choice for the workspace, not progress through a tour.
//!
//! [`derive`] is pure. Each open item also comes in the shape of a Needs you
//! row (`needs_you`), so the client can list it beside approvals and work
//! items without a second model.

use std::collections::BTreeSet;

use chrono::{DateTime, Utc};
use sea_orm::{ConnectionTrait, DatabaseTransaction};
use serde_json::{json, Value};
use uuid::Uuid;

use crate::finance::commands::error::CommandError;
use crate::render::format_utc_isoformat;

use super::stmt;

/// The items, in the order a person does them.
pub const KEYS: [&str; 6] = [
    COMPANY_DETAILS,
    CHART_OF_ACCOUNTS,
    TAX_REGISTRATION,
    OPENING_BALANCES,
    BANK_ACCOUNT,
    FIRST_DOCUMENT,
];
pub const COMPANY_DETAILS: &str = "company_details";
pub const CHART_OF_ACCOUNTS: &str = "chart_of_accounts";
pub const TAX_REGISTRATION: &str = "tax_registration";
pub const OPENING_BALANCES: &str = "opening_balances";
pub const BANK_ACCOUNT: &str = "bank_account";
pub const FIRST_DOCUMENT: &str = "first_document";

/// The items a firm's template may mark as not needed for a client.
pub const OPTIONAL: [&str; 3] = [TAX_REGISTRATION, OPENING_BALANCES, BANK_ACCOUNT];

/// What the books say.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Facts {
    pub legal_name: Option<String>,
    pub country: Option<String>,
    pub base_currency: Option<String>,
    /// Active accounts in the chart.
    pub accounts: i64,
    /// Active tax registrations.
    pub tax_registrations: i64,
    /// The date of the opening batch in force, when one is posted.
    pub opening_as_of: Option<String>,
    /// The books carry entries that are not part of an opening batch.
    pub has_own_entries: bool,
    /// Active bank accounts.
    pub bank_accounts: i64,
    /// Issued invoices and bills that are not opening documents.
    pub documents: i64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum State {
    Done,
    Open,
}

impl State {
    pub fn as_str(self) -> &'static str {
        match self {
            State::Done => "done",
            State::Open => "open",
        }
    }
}

/// One line of the checklist.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Item {
    pub key: &'static str,
    pub title: &'static str,
    pub state: State,
    /// Why a done item is done when its record does not exist: `skipped` or
    /// `not_needed`.
    pub reason: Option<&'static str>,
    /// What the books show for this item, in words.
    pub detail: String,
    /// The screen that does it, by kind (the client maps it to a route).
    pub href_kind: &'static str,
}

impl Item {
    pub fn to_json(&self) -> Value {
        json!({
            "key": self.key,
            "title": self.title,
            "state": self.state.as_str(),
            "reason": self.reason,
            "detail": self.detail,
            "open": {"href_kind": self.href_kind, "id": Value::Null},
        })
    }

    /// The item as a Needs you row: the fields of
    /// `workflow::needs_you::NeedItem` that a setup step has.
    pub fn to_need(&self, since: Option<DateTime<Utc>>) -> Value {
        json!({
            "key": format!("setup:{}", self.key),
            "kind": "setup",
            "id": self.key,
            "title": self.title,
            "detail": self.detail,
            "who": "Setup",
            "created_at": since.map(format_utc_isoformat),
            "expires_at": Value::Null,
            "amount": Value::Null,
            "currency": Value::Null,
            "readable": Value::Null,
            "rule": Value::Null,
            "waiting_reason": {"code": "setup", "words": "Part of setting up these books"},
            "decide": {"kind": "open_record", "href_kind": self.href_kind, "id": Value::Null},
            "open": {"href_kind": self.href_kind, "id": Value::Null},
            "record": Value::Null,
        })
    }
}

fn present(value: &Option<String>) -> bool {
    value.as_deref().is_some_and(|v| !v.trim().is_empty())
}

fn plural(count: i64, one: &str, many: &str) -> String {
    if count == 1 {
        format!("1 {one}")
    } else {
        format!("{count} {many}")
    }
}

/// The checklist for these facts. Pure: it reads nothing else, so two readers
/// of the same books always see the same list.
pub fn derive(facts: &Facts, not_needed: &BTreeSet<String>) -> Vec<Item> {
    let waived = |key: &str| not_needed.contains(key);
    let item = |key, title, done: bool, reason, detail: String, href_kind| Item {
        key,
        title,
        state: if done { State::Done } else { State::Open },
        reason: if done { reason } else { None },
        detail,
        href_kind,
    };

    let company =
        present(&facts.legal_name) && present(&facts.country) && present(&facts.base_currency);
    let company_detail = if company {
        format!(
            "{} · {} · {}",
            facts.legal_name.clone().unwrap_or_default().trim(),
            facts.country.clone().unwrap_or_default(),
            facts.base_currency.clone().unwrap_or_default()
        )
    } else {
        "Add the company's legal name, country and currency.".to_string()
    };

    let tax_done = facts.tax_registrations > 0;
    let opening_posted = facts.opening_as_of.is_some();
    let opening_skipped = !opening_posted && facts.has_own_entries;
    let bank_done = facts.bank_accounts > 0;

    vec![
        item(
            COMPANY_DETAILS,
            "Add company details",
            company,
            None,
            company_detail,
            "settings.company",
        ),
        item(
            CHART_OF_ACCOUNTS,
            "Set up the chart of accounts",
            facts.accounts > 0,
            None,
            if facts.accounts > 0 {
                plural(facts.accounts, "account", "accounts")
            } else {
                "Start from your country's chart or import your own.".to_string()
            },
            "setup.chart",
        ),
        item(
            TAX_REGISTRATION,
            "Add a tax registration",
            tax_done || waived(TAX_REGISTRATION),
            (!tax_done).then_some("not_needed"),
            if tax_done {
                plural(facts.tax_registrations, "registration", "registrations")
            } else if waived(TAX_REGISTRATION) {
                "Not needed for this company.".to_string()
            } else {
                "Register for tax so invoices and bills carry it.".to_string()
            },
            "settings.tax",
        ),
        item(
            OPENING_BALANCES,
            "Enter opening balances",
            opening_posted || opening_skipped || waived(OPENING_BALANCES),
            if opening_posted {
                None
            } else if opening_skipped {
                Some("skipped")
            } else {
                Some("not_needed")
            },
            match &facts.opening_as_of {
                Some(date) => format!("Posted as of {date}"),
                None if opening_skipped => {
                    "The books started without opening balances.".to_string()
                }
                None if waived(OPENING_BALANCES) => "Not needed for this company.".to_string(),
                None => {
                    "Bring in the trial balance and what customers and suppliers owe.".to_string()
                }
            },
            "setup.opening",
        ),
        item(
            BANK_ACCOUNT,
            "Add a bank account",
            bank_done || waived(BANK_ACCOUNT),
            (!bank_done).then_some("not_needed"),
            if bank_done {
                plural(facts.bank_accounts, "bank account", "bank accounts")
            } else if waived(BANK_ACCOUNT) {
                "Not needed for this company.".to_string()
            } else {
                "Add the account money moves through.".to_string()
            },
            "banking.accounts",
        ),
        item(
            FIRST_DOCUMENT,
            "Raise a first invoice or bill",
            facts.documents > 0,
            None,
            if facts.documents > 0 {
                plural(facts.documents, "document issued", "documents issued")
            } else {
                "Nothing has been invoiced or billed yet.".to_string()
            },
            "documents.new",
        ),
    ]
}

async fn count(
    tx: &DatabaseTransaction,
    sql: &str,
    values: Vec<sea_orm::Value>,
) -> Result<i64, sea_orm::DbErr> {
    let row = tx.query_one(stmt(sql, values)).await?;
    Ok(match row {
        Some(row) => row.try_get::<i64>("", "n")?,
        None => 0,
    })
}

/// Read the facts the checklist depends on.
pub async fn load_facts(
    tx: &DatabaseTransaction,
    entity_id: Uuid,
    book_id: Option<Uuid>,
) -> Result<(Facts, Option<DateTime<Utc>>), sea_orm::DbErr> {
    let mut facts = Facts::default();
    let mut since = None;
    if let Some(row) = tx
        .query_one(stmt(
            "SELECT legal_name, functional_currency::text AS functional_currency, created_at \
             FROM legal_entity_profile WHERE entity_id = $1",
            vec![entity_id.into()],
        ))
        .await?
    {
        facts.legal_name = row.try_get("", "legal_name")?;
        facts.base_currency = row.try_get("", "functional_currency")?;
        since = row.try_get("", "created_at")?;
    }
    if let Some(row) = tx
        .query_one(stmt(
            "SELECT country FROM workspace_preferences WHERE singleton = TRUE",
            vec![],
        ))
        .await?
    {
        facts.country = row.try_get("", "country")?;
    }
    facts.accounts = count(
        tx,
        "SELECT COUNT(*)::bigint AS n FROM chart_of_accounts WHERE COALESCE(is_active, TRUE)",
        vec![],
    )
    .await?;
    facts.tax_registrations = count(
        tx,
        "SELECT COUNT(*)::bigint AS n FROM tenant_tax_registrations WHERE is_active",
        vec![],
    )
    .await?;
    facts.bank_accounts = count(
        tx,
        "SELECT COUNT(*)::bigint AS n FROM bank_accounts \
         WHERE entity_id = $1 AND status = 'ACTIVE'",
        vec![entity_id.into()],
    )
    .await?;
    facts.documents = count(
        tx,
        "SELECT COUNT(*)::bigint AS n FROM commercial_headers_v2 h \
         WHERE h.entity_id = $1 AND h.document_kind IN ('INVOICE', 'BILL') \
           AND h.status = 'ISSUED' \
           AND NOT EXISTS (SELECT 1 FROM opening_batch_items i WHERE i.header_id = h.header_id)",
        vec![entity_id.into()],
    )
    .await?;
    if let Some(book_id) = book_id {
        if let Some(row) = tx
            .query_one(stmt(
                "SELECT as_of_date::text AS as_of_date FROM opening_batches \
                 WHERE book_id = $1 AND status = 'POSTED'",
                vec![book_id.into()],
            ))
            .await?
        {
            facts.opening_as_of = row.try_get("", "as_of_date")?;
        }
        facts.has_own_entries = count(
            tx,
            "SELECT COUNT(*)::bigint AS n FROM ( \
               SELECT 1 FROM book_journals j \
               WHERE j.book_id = $1 \
                 AND NOT EXISTS (SELECT 1 FROM opening_batches b \
                                 WHERE b.journal_id = j.id OR b.reversal_journal_id = j.id) \
                 AND NOT EXISTS (SELECT 1 FROM opening_batch_items i \
                                 JOIN commercial_headers_v2 h ON h.header_id = i.header_id \
                                 WHERE h.journal_id = j.id OR h.void_journal_id = j.id) \
               LIMIT 1) own",
            vec![book_id.into()],
        )
        .await?
            > 0;
    }
    Ok((facts, since))
}

/// `reads/setup/checklist`: every item with its state, and the open ones as
/// Needs you rows.
pub async fn read(
    tx: &DatabaseTransaction,
    entity_id: Uuid,
    book_id: Option<Uuid>,
) -> Result<Value, CommandError> {
    let (facts, since) = load_facts(tx, entity_id, book_id).await?;
    let not_needed = super::choices::not_needed(tx).await?;
    let items = derive(&facts, &not_needed);
    let open: Vec<&Item> = items.iter().filter(|i| i.state == State::Open).collect();
    Ok(json!({
        "items": items.iter().map(Item::to_json).collect::<Vec<_>>(),
        "open_count": open.len(),
        "complete": open.is_empty(),
        "needs_you": open.iter().map(|i| i.to_need(since)).collect::<Vec<_>>(),
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_new_workspace_has_what_provisioning_gave_it() {
        let facts = Facts {
            legal_name: Some("Aster Studio".into()),
            country: Some("IN".into()),
            base_currency: Some("INR".into()),
            accounts: 36,
            ..Facts::default()
        };
        let items = derive(&facts, &BTreeSet::new());
        let states: Vec<(&str, &str)> = items.iter().map(|i| (i.key, i.state.as_str())).collect();
        assert_eq!(
            states,
            vec![
                (COMPANY_DETAILS, "done"),
                (CHART_OF_ACCOUNTS, "done"),
                (TAX_REGISTRATION, "open"),
                (OPENING_BALANCES, "open"),
                (BANK_ACCOUNT, "open"),
                (FIRST_DOCUMENT, "open"),
            ]
        );
        assert_eq!(items[0].detail, "Aster Studio · IN · INR");
        assert_eq!(items[1].detail, "36 accounts");
    }

    #[test]
    fn opening_balances_are_posted_skipped_or_not_needed() {
        let mut facts = Facts::default();
        let none = BTreeSet::new();
        let opening = |facts: &Facts, waived: &BTreeSet<String>| {
            derive(facts, waived)
                .into_iter()
                .find(|i| i.key == OPENING_BALANCES)
                .unwrap()
        };
        assert_eq!(opening(&facts, &none).state, State::Open);

        facts.has_own_entries = true;
        let skipped = opening(&facts, &none);
        assert_eq!(
            (skipped.state, skipped.reason),
            (State::Done, Some("skipped"))
        );

        facts.opening_as_of = Some("2026-04-01".into());
        let posted = opening(&facts, &none);
        assert_eq!((posted.state, posted.reason), (State::Done, None));
        assert_eq!(posted.detail, "Posted as of 2026-04-01");

        let waived: BTreeSet<String> = [OPENING_BALANCES.to_string()].into();
        let not_needed = opening(&Facts::default(), &waived);
        assert_eq!(
            (not_needed.state, not_needed.reason),
            (State::Done, Some("not_needed"))
        );
    }

    #[test]
    fn an_open_item_is_a_needs_you_row() {
        let items = derive(&Facts::default(), &BTreeSet::new());
        let need = items[4].to_need(None);
        assert_eq!(need["key"], "setup:bank_account");
        assert_eq!(need["kind"], "setup");
        assert_eq!(need["decide"]["kind"], "open_record");
        assert_eq!(need["open"]["href_kind"], "banking.accounts");
    }
}
