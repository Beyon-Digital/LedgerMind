//! Bringing a client's books in from Tally, Zoho Books or QuickBooks (spec
//! `.kiro/specs/client-migration`).
//!
//! A person uploads the source's exports. The worker reads them into staged
//! rows ([`table`], [`tally`]). [`plan`] says, from those rows, the person's
//! choices and the books as they are, exactly what would be created and what
//! does not add up; it is pure and writes nothing. When the person asks, the
//! worker plans again and posts it as one command ([`post`]) through the
//! opening-balance writer, which can also undo it.
//!
//! Not to be confused with `finance::migration`, which moves a workspace
//! between versions of this product.

pub mod http;
pub mod plan;
pub mod post;
pub mod store;
pub mod table;
pub mod tally;
pub mod work;

#[cfg(test)]
mod tests;

use chrono::NaiveDate;
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};

use crate::accounting::types::AccountType;

/// The most open items a side, contacts and accounts one import takes.
pub const MAX_ITEMS: usize = 5_000;
pub const MAX_PARTIES: usize = 10_000;
pub const MAX_ACCOUNTS: usize = crate::finance::accounts::chart_plan::MAX_ROWS;
/// The most files one import holds.
pub const MAX_FILES: i64 = 20;

/// Where the books come from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Source {
    Tally,
    Zoho,
    QuickBooks,
    Other,
}

impl Source {
    pub const ALL: [Source; 4] = [
        Source::Tally,
        Source::Zoho,
        Source::QuickBooks,
        Source::Other,
    ];
    pub fn as_str(self) -> &'static str {
        match self {
            Source::Tally => "TALLY",
            Source::Zoho => "ZOHO",
            Source::QuickBooks => "QUICKBOOKS",
            Source::Other => "OTHER",
        }
    }
    pub fn parse(raw: &str) -> Option<Source> {
        let raw = raw.trim().to_ascii_uppercase();
        Source::ALL.into_iter().find(|s| s.as_str() == raw)
    }
}

/// What a file holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Role {
    /// Tally's masters as XML: accounts, contacts, balances and open bills.
    Masters,
    Accounts,
    TrialBalance,
    Customers,
    Vendors,
    OpenInvoices,
    OpenBills,
}

impl Role {
    pub const ALL: [Role; 7] = [
        Role::Masters,
        Role::Accounts,
        Role::TrialBalance,
        Role::Customers,
        Role::Vendors,
        Role::OpenInvoices,
        Role::OpenBills,
    ];
    pub fn as_str(self) -> &'static str {
        match self {
            Role::Masters => "MASTERS",
            Role::Accounts => "ACCOUNTS",
            Role::TrialBalance => "TRIAL_BALANCE",
            Role::Customers => "CUSTOMERS",
            Role::Vendors => "VENDORS",
            Role::OpenInvoices => "OPEN_INVOICES",
            Role::OpenBills => "OPEN_BILLS",
        }
    }
    pub fn parse(raw: &str) -> Option<Role> {
        let raw = raw.trim().to_ascii_uppercase();
        Role::ALL.into_iter().find(|r| r.as_str() == raw)
    }
}

/// Which of the two control accounts something belongs to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Side {
    Receivable,
    Payable,
}

/// An account as the source has it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SourceAccount {
    pub number: Option<String>,
    pub name: String,
    /// The source's own word for its type or group.
    pub kind_text: String,
    /// `None` when that word is not one we know: a person chooses.
    pub kind: Option<Kind>,
    /// It is the source's receivables or payables account.
    pub control: Option<Side>,
}

/// [`AccountType`] as it is staged.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "UPPERCASE")]
pub enum Kind {
    Asset,
    Liability,
    Equity,
    Revenue,
    Expense,
}

impl From<Kind> for AccountType {
    fn from(kind: Kind) -> AccountType {
        match kind {
            Kind::Asset => AccountType::Asset,
            Kind::Liability => AccountType::Liability,
            Kind::Equity => AccountType::Equity,
            Kind::Revenue => AccountType::Revenue,
            Kind::Expense => AccountType::Expense,
        }
    }
}

/// An account's balance: a debit is above zero.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SourceBalance {
    pub number: Option<String>,
    pub name: String,
    pub amount: Decimal,
}

/// A customer or supplier as the source has it.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct SourceParty {
    pub name: String,
    pub customer: bool,
    pub vendor: bool,
    pub email: Option<String>,
    pub phone: Option<String>,
    pub gstin: Option<String>,
    pub tax_number: Option<String>,
    pub street: Option<String>,
    pub city: Option<String>,
    pub region: Option<String>,
    pub postal_code: Option<String>,
    pub country: Option<String>,
    pub currency: Option<String>,
    pub notes: Option<String>,
}

/// An invoice or bill still open. `amount` is above zero when it is owed (by a
/// customer to us, by us to a supplier) and below zero for a credit.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SourceItem {
    pub side: Side,
    pub party: String,
    pub reference: String,
    pub date: Option<NaiveDate>,
    pub due: Option<NaiveDate>,
    pub amount: Decimal,
    pub currency: Option<String>,
}

/// One row read from a file. The tag must not be a name any of them has: an
/// account has a `kind` of its own, and stored JSON keeps one of the two.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "row", rename_all = "UPPERCASE")]
pub enum Staged {
    Account(SourceAccount),
    Balance(SourceBalance),
    Party(SourceParty),
    Item(SourceItem),
}

impl Staged {
    pub fn kind(&self) -> &'static str {
        match self {
            Staged::Account(_) => "ACCOUNT",
            Staged::Balance(_) => "BALANCE",
            Staged::Party(_) => "PARTY",
            Staged::Item(_) => "ITEM",
        }
    }
}

/// What reading a file gave.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Read {
    pub rows: Vec<Staged>,
    /// Rows that hold something and could not be used, in words.
    pub problems: Vec<String>,
    /// Rows passed over on purpose: totals, headings, empty balances.
    pub skipped: Vec<String>,
}

/// A name as it is compared: letter case and spacing do not matter.
pub fn fold(name: &str) -> String {
    name.split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase()
}

/// Text or nothing.
pub(crate) fn some(text: &str) -> Option<String> {
    let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
    (!text.is_empty()).then_some(text)
}
