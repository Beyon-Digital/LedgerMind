//! What an import would do: pure, so the same rows, choices and books always
//! give the same plan, and the plan a person approved is the plan that is
//! posted ([`Plan::digest`]).
//!
//! Accounts follow `chart_plan` and the batch follows `opening::check`, the
//! rules every other way of setting up books follows.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use chrono::NaiveDate;
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use uuid::Uuid;

use super::{
    fold, Kind, Side, SourceAccount, SourceItem, SourceParty, Staged, MAX_ACCOUNTS, MAX_ITEMS,
    MAX_PARTIES,
};
use crate::accounting::types::AccountType;
use crate::finance::accounts::chart_plan::{
    self, Action, ChartRow, ExistingAccount, PlannedRow, Policy, MAX_NAME_CHARS, MAX_NUMBER_CHARS,
};
use crate::finance::commands::digest::{canonical_json, sha256_hex};
use crate::finance::commercial::master_data::import::{normalize, ImportRow};
use crate::finance::setup::opening::{self, BalanceLine, ChartAccount, Limits, OpenItem};
use crate::render::format_money;

/// The limits of the opening batch an import posts.
pub const LIMITS: Limits = Limits {
    lines: MAX_ACCOUNTS,
    items: MAX_ITEMS,
};
const MAX_REFERENCE: usize = 80;
const MAX_PARTY_NAME: usize = 255;

/// What a person decided for one source account.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "action", rename_all = "lowercase", deny_unknown_fields)]
pub enum AccountChoice {
    /// An account the workspace has.
    Use { number: String },
    /// A new one. What is left out comes from the source.
    Create {
        #[serde(default)]
        number: Option<String>,
        #[serde(default)]
        name: Option<String>,
        #[serde(default)]
        kind: Option<Kind>,
    },
}

/// What a person decided for one contact.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "action", rename_all = "lowercase", deny_unknown_fields)]
pub enum PartyChoice {
    Use { party_id: Uuid },
    Create,
}

/// A contact the workspace has.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KnownParty {
    pub id: Uuid,
    pub name: String,
    pub tax_numbers: Vec<String>,
    pub customer: bool,
    pub vendor: bool,
}

/// The books an import goes into.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Books {
    pub accounts: Vec<ExistingAccount>,
    /// Numbers of accounts that are not active.
    pub inactive: BTreeSet<String>,
    pub parties: Vec<KnownParty>,
    pub currency: String,
    pub receivable_control: Option<String>,
    pub payable_control: Option<String>,
    pub customer_advance: Option<String>,
    pub vendor_advance: Option<String>,
    /// The opening balance account's number, existing or to be created.
    pub clearing: String,
    pub period_open: Option<bool>,
    pub already_posted: bool,
}

/// Everything one import brings.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Input {
    pub as_of: NaiveDate,
    pub rows: Vec<Staged>,
    pub accounts: BTreeMap<String, AccountChoice>,
    pub parties: BTreeMap<String, PartyChoice>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlannedAccount {
    pub key: String,
    pub source_number: Option<String>,
    pub source_name: String,
    pub source_kind: String,
    /// The workspace's account it goes to; `None` while something is missing.
    pub target: Option<String>,
    pub target_name: String,
    pub creates: bool,
    /// A person chose it.
    pub chosen: bool,
    /// Its balance in the source, a debit above zero.
    pub balance: Decimal,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlannedParty {
    pub key: String,
    pub name: String,
    pub customer: bool,
    pub vendor: bool,
    /// The contact it is; for a new one, a stand-in until it is created.
    pub party_id: Uuid,
    pub creates: bool,
    pub chosen: bool,
    /// An existing contact that is a customer or supplier from now on.
    pub gains_role: bool,
    pub row: ImportRow,
}

/// A credit that went to an advance account.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Moved {
    pub side: Side,
    pub party: String,
    pub reference: String,
    pub amount: Decimal,
    pub account: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Plan {
    pub accounts: Vec<PlannedAccount>,
    pub parties: Vec<PlannedParty>,
    /// The chart plan for the accounts that are new.
    pub chart: Vec<PlannedRow>,
    pub batch: opening::OpeningInput,
    pub moved: Vec<Moved>,
    pub totals: opening::Totals,
    /// Why it cannot be posted yet.
    pub problems: Vec<String>,
    /// What a person should know and need not act on.
    pub notes: Vec<String>,
}

/// The key a source account is known by: its number, else its name.
pub fn account_key(number: Option<&str>, name: &str) -> String {
    match number.map(fold).filter(|n| !n.is_empty()) {
        Some(number) => format!("#{number}"),
        None => fold(name),
    }
}

/// The key a contact is known by.
pub fn party_key(name: &str) -> String {
    fold(&shortened(name, MAX_PARTY_NAME))
}

/// The last part of `Main account:sub-account`.
fn leaf(name: &str) -> &str {
    name.rsplit(':').next().unwrap_or(name).trim()
}

fn shortened(text: &str, most: usize) -> String {
    text.chars()
        .take(most)
        .collect::<String>()
        .trim()
        .to_string()
}

/// Where new account numbers start for each type, clear of the starter charts
/// and tax packs, which use round numbers below.
fn first_number(kind: Kind) -> u32 {
    match kind {
        Kind::Asset => 15_000,
        Kind::Liability => 25_000,
        Kind::Equity => 35_000,
        Kind::Revenue => 45_000,
        Kind::Expense => 65_000,
    }
}

/// A stand-in id for a contact that does not exist yet.
fn stand_in(key: &str) -> Uuid {
    crate::finance::setup::derived_id("ledgermind/client-import/party/v1", &Uuid::nil(), key)
}

/// The source's accounts by key, from the account list and the trial balance.
struct Accounts {
    order: Vec<String>,
    by_key: HashMap<String, (SourceAccount, Decimal)>,
    by_name: HashMap<String, String>,
}

impl Accounts {
    fn new() -> Self {
        Accounts {
            order: Vec::new(),
            by_key: HashMap::new(),
            by_name: HashMap::new(),
        }
    }

    fn add(&mut self, account: SourceAccount) -> String {
        let key = account_key(account.number.as_deref(), &account.name);
        self.by_name
            .entry(fold(&account.name))
            .or_insert_with(|| key.clone());
        if !self.by_key.contains_key(&key) {
            self.order.push(key.clone());
            self.by_key.insert(key.clone(), (account, Decimal::ZERO));
        }
        key
    }

    /// The account a trial-balance row is about; one the list does not have is
    /// added, without a type.
    fn find(&mut self, number: Option<&str>, name: &str) -> String {
        let key = account_key(number, name);
        if self.by_key.contains_key(&key) {
            return key;
        }
        // `Rent` or `Expenses:Rent` or `6010 Rent` for the same account.
        let folded = fold(name);
        let split = folded
            .split_once(' ')
            .filter(|(first, _)| first.starts_with(|c: char| c.is_ascii_digit()));
        let candidates = [
            Some(folded.clone()),
            split.map(|(first, _)| format!("#{first}")),
            split.map(|(_, rest)| rest.trim_start_matches(['-', '\u{b7}', ' ']).to_string()),
        ];
        for candidate in candidates.into_iter().flatten() {
            if self.by_key.contains_key(&candidate) {
                return candidate;
            }
            if let Some(found) = self.by_name.get(&candidate) {
                return found.clone();
            }
        }
        self.add(SourceAccount {
            number: number.map(str::to_string),
            name: name.to_string(),
            kind_text: String::new(),
            kind: None,
            control: None,
        })
    }
}

fn country_code(text: &str) -> Option<String> {
    const NAMES: &[(&str, &str)] = &[
        ("india", "IN"),
        ("united states", "US"),
        ("united states of america", "US"),
        ("usa", "US"),
        ("united kingdom", "GB"),
        ("uk", "GB"),
        ("united arab emirates", "AE"),
        ("uae", "AE"),
        ("singapore", "SG"),
        ("australia", "AU"),
        ("new zealand", "NZ"),
        ("canada", "CA"),
        ("germany", "DE"),
        ("france", "FR"),
        ("netherlands", "NL"),
        ("ireland", "IE"),
        ("japan", "JP"),
        ("china", "CN"),
        ("hong kong", "HK"),
        ("saudi arabia", "SA"),
        ("qatar", "QA"),
        ("oman", "OM"),
        ("kuwait", "KW"),
        ("bahrain", "BH"),
        ("nepal", "NP"),
        ("sri lanka", "LK"),
        ("bangladesh", "BD"),
        ("malaysia", "MY"),
        ("thailand", "TH"),
        ("indonesia", "ID"),
        ("south africa", "ZA"),
        ("kenya", "KE"),
        ("switzerland", "CH"),
        ("sweden", "SE"),
        ("italy", "IT"),
        ("spain", "ES"),
    ];
    let text = text.trim();
    if text.len() == 2 && text.bytes().all(|b| b.is_ascii_uppercase()) {
        return Some(text.to_string());
    }
    let folded = fold(text);
    NAMES
        .iter()
        .find(|(name, _)| *name == folded)
        .map(|(_, code)| code.to_string())
}

/// A contact as the party import takes it. A detail the import would refuse goes
/// to the notes instead, so one bad phone number does not stop an import.
fn party_row(party: &SourceParty, row: i64) -> ImportRow {
    let mut roles = Vec::new();
    if party.customer {
        roles.push("CUSTOMER".to_string());
    }
    if party.vendor {
        roles.push("VENDOR".to_string());
    }
    let mut out = ImportRow {
        row,
        name: shortened(&party.name, MAX_PARTY_NAME),
        roles,
        email: None,
        phone: None,
        tax_country: None,
        tax_type: None,
        tax_number: None,
        address_line1: None,
        address_city: None,
        address_region: None,
        address_postal_code: None,
        address_country: None,
        payment_terms: None,
        credit_limit: None,
        default_currency: None,
        tax_treatment: None,
        notes: None,
    };
    let mut notes: Vec<String> = party.notes.iter().cloned().collect();
    // Keep a change only when the row is still one the import takes.
    let mut keep = |label: &str, value: &str, change: &dyn Fn(&mut ImportRow)| {
        let mut tried = out.clone();
        change(&mut tried);
        if normalize(&tried).is_ok() {
            out = tried;
        } else {
            notes.push(format!("{label}: {value}"));
        }
    };
    if let Some(email) = &party.email {
        let first = email.split([';', ',']).next().unwrap_or(email).trim();
        keep("Email", email, &|r| r.email = Some(first.to_string()));
    }
    if let Some(phone) = &party.phone {
        let first = phone.split([';', ',', '/']).next().unwrap_or(phone).trim();
        keep("Phone", phone, &|r| r.phone = Some(first.to_string()));
    }
    let country = party.country.as_deref().and_then(country_code);
    if let Some(gstin) = &party.gstin {
        let value = gstin.replace(' ', "").to_uppercase();
        keep("GSTIN", gstin, &|r| {
            r.tax_country = Some("IN".into());
            r.tax_type = Some("GSTIN".into());
            r.tax_number = Some(value.clone());
        });
    } else if let Some(number) = &party.tax_number {
        match country.as_deref().filter(|c| *c != "IN") {
            Some(country) => keep("Tax number", number, &|r| {
                r.tax_country = Some(country.to_string());
                r.tax_type = Some("VAT".into());
                r.tax_number = Some(number.clone());
            }),
            None => keep("Tax number", number, &|r| {
                r.tax_country = Some("IN".into());
                r.tax_type = Some("GSTIN".into());
                r.tax_number = Some(number.replace(' ', "").to_uppercase());
            }),
        }
    }
    let place = [
        &party.street,
        &party.city,
        &party.region,
        &party.postal_code,
        &party.country,
    ];
    let written = place
        .iter()
        .filter_map(|p| p.as_deref())
        .collect::<Vec<_>>()
        .join(", ");
    if !written.is_empty() {
        // The import takes a missing country as India: an address whose country
        // is not known stays in the notes.
        let foreign = party.country.is_some() && country.is_none();
        keep("Address", &written, &|r| {
            r.address_line1 = if foreign { None } else { party.street.clone() };
            r.address_city = party
                .city
                .clone()
                .or_else(|| foreign.then(|| "?".to_string()));
            r.address_region = party.region.clone();
            r.address_postal_code = party.postal_code.clone();
            r.address_country = country.clone();
        });
    }
    if let Some(currency) = &party.currency {
        keep("Currency", currency, &|r| {
            r.default_currency = Some(currency.to_uppercase())
        });
    }
    if !notes.is_empty() {
        out.notes = Some(shortened(&notes.join(". "), 1_000));
    }
    out
}

/// One open item that is owed, before its contact's id is known.
struct Owed<'a> {
    item: &'a SourceItem,
    party: String,
}

/// Plan an import against the books.
pub fn plan(input: &Input, books: &Books) -> Plan {
    let mut problems = Vec::new();
    let mut notes = Vec::new();
    if books.already_posted {
        problems.push(
            "Opening balances are already posted. Reverse them before posting an import."
                .to_string(),
        );
    }

    // --- the source's accounts and balances --------------------------------
    let mut source = Accounts::new();
    for row in &input.rows {
        if let Staged::Account(account) = row {
            source.add(account.clone());
        }
    }
    for row in &input.rows {
        if let Staged::Balance(balance) = row {
            let key = source.find(balance.number.as_deref(), &balance.name);
            if let Some((_, amount)) = source.by_key.get_mut(&key) {
                *amount += balance.amount;
            }
        }
    }

    // --- where each account goes -------------------------------------------
    let by_number: HashMap<&str, &ExistingAccount> = books
        .accounts
        .iter()
        .map(|a| (a.number.as_str(), a))
        .collect();
    let mut taken: BTreeSet<String> = books.accounts.iter().map(|a| a.number.clone()).collect();
    taken.insert(books.clearing.clone());
    // Numbers the source or a person wants are not given to somebody else.
    let wanted: BTreeSet<String> = source
        .order
        .iter()
        .filter_map(|key| match input.accounts.get(key) {
            Some(AccountChoice::Create {
                number: Some(n), ..
            }) => Some(n.trim().to_string()),
            _ => source.by_key[key].0.number.clone(),
        })
        .collect();
    let kind_is =
        |existing: &ExistingAccount, kind: Kind| existing.kind == AccountType::from(kind).as_str();
    let mut accounts = Vec::new();
    let mut rows = Vec::new();
    let mut claimed: HashSet<Uuid> = HashSet::new();
    for key in &source.order {
        let (account, balance) = &source.by_key[key];
        let choice = input.accounts.get(key);
        let name = shortened(leaf(&account.name), MAX_NAME_CHARS);
        let mut planned = PlannedAccount {
            key: key.clone(),
            source_number: account.number.clone(),
            source_name: account.name.clone(),
            source_kind: account.kind_text.clone(),
            target: None,
            target_name: String::new(),
            creates: false,
            chosen: choice.is_some(),
            balance: *balance,
        };
        let control = match account.control {
            Some(Side::Receivable) => books.receivable_control.as_ref(),
            Some(Side::Payable) => books.payable_control.as_ref(),
            None => None,
        };
        let found: Option<&ExistingAccount> = match choice {
            Some(AccountChoice::Use { number }) => {
                let found = by_number.get(number.trim()).copied();
                if found.is_none() {
                    problems.push(format!(
                        "{}: account {number} is not in your chart. Choose another.",
                        account.name
                    ));
                    accounts.push(planned);
                    continue;
                }
                found
            }
            Some(AccountChoice::Create { .. }) => None,
            None => control
                .and_then(|number| by_number.get(number.as_str()).copied())
                .or_else(|| {
                    let same = |a: &&ExistingAccount| {
                        fold(&a.name) == fold(&name)
                            && account.kind.is_none_or(|kind| kind_is(a, kind))
                    };
                    account
                        .number
                        .as_deref()
                        .and_then(|n| by_number.get(n).copied())
                        .filter(|a| same(a))
                        // Two source accounts of one name are two accounts.
                        .or_else(|| {
                            books
                                .accounts
                                .iter()
                                .find(|a| same(a) && !claimed.contains(&a.id))
                        })
                }),
        };
        if let Some(found) = found {
            claimed.insert(found.id);
            planned.target = Some(found.number.clone());
            planned.target_name = found.name.clone();
            accounts.push(planned);
            continue;
        }
        // A new account.
        let (number, chosen_name, kind) = match choice {
            Some(AccountChoice::Create { number, name, kind }) => {
                (number.clone(), name.clone(), kind.or(account.kind))
            }
            _ => (None, None, account.kind),
        };
        if balance.is_zero() && choice.is_none() {
            // Nothing on it and nobody asked for it: it is not brought over.
            if kind.is_none() {
                accounts.push(planned);
                continue;
            }
        }
        let Some(kind) = kind else {
            problems.push(format!(
                "{}: choose an account for it, or a type to create it with.",
                account.name
            ));
            accounts.push(planned);
            continue;
        };
        let free =
            |n: &str| !n.is_empty() && n.chars().count() <= MAX_NUMBER_CHARS && !taken.contains(n);
        let number = number
            .map(|n| n.trim().to_string())
            // A number a person typed stands; the chart plan says when it cannot.
            .or_else(|| account.number.clone().filter(|n| free(n)))
            .unwrap_or_else(|| {
                (first_number(kind)..)
                    .map(|n| n.to_string())
                    .find(|n| !taken.contains(n) && !wanted.contains(n))
                    .unwrap_or_default()
            });
        if let (Some(own), None) = (&account.number, choice) {
            if *own != number {
                notes.push(format!(
                    "{}: number {own} is another account here, so it gets {number}.",
                    account.name
                ));
            }
        }
        let new_name = shortened(&chosen_name.unwrap_or(name), MAX_NAME_CHARS);
        taken.insert(number.clone());
        rows.push(ChartRow {
            row: rows.len() + 1,
            number: number.clone(),
            name: new_name.clone(),
            kind: AccountType::from(kind).as_str().to_string(),
            parent: None,
        });
        planned.target = Some(number);
        planned.target_name = new_name;
        planned.creates = true;
        accounts.push(planned);
    }
    if rows.len() > MAX_ACCOUNTS {
        problems.push(format!(
            "{} accounts would be created; the most one import takes is {MAX_ACCOUNTS}.",
            rows.len()
        ));
    }
    let chart = chart_plan::plan(&rows, &books.accounts, Policy::AddMissing);
    for row in &chart {
        match row.action {
            Action::Create => {}
            // `AddMissing` keeps an account whose number a person typed.
            Action::Keep | Action::Unchanged | Action::Update => problems.push(format!(
                "Number {} is already in your chart. Use that account or choose another number for {}.",
                row.number, row.name
            )),
            Action::Invalid => problems.push(format!(
                "Account {} {}: {}",
                row.number,
                row.name,
                row.messages.join(" ")
            )),
        }
    }

    // --- contacts -----------------------------------------------------------
    let mut parties: BTreeMap<String, SourceParty> = BTreeMap::new();
    let mut merge = |party: SourceParty| {
        let key = party_key(&party.name);
        match parties.get_mut(&key) {
            Some(held) => {
                held.customer |= party.customer;
                held.vendor |= party.vendor;
            }
            None => {
                parties.insert(key, party);
            }
        }
    };
    for row in &input.rows {
        if let Staged::Party(party) = row {
            merge(party.clone());
        }
    }
    let items: Vec<&SourceItem> = input
        .rows
        .iter()
        .filter_map(|row| match row {
            Staged::Item(item) => Some(item),
            _ => None,
        })
        .collect();
    for item in &items {
        // Named on an invoice and in no list: a contact all the same.
        merge(SourceParty {
            name: item.party.clone(),
            customer: item.side == Side::Receivable,
            vendor: item.side == Side::Payable,
            ..SourceParty::default()
        });
    }
    let mut by_name: HashMap<String, Vec<&KnownParty>> = HashMap::new();
    let mut by_tax: HashMap<&str, &KnownParty> = HashMap::new();
    for known in &books.parties {
        by_name.entry(fold(&known.name)).or_default().push(known);
        for number in &known.tax_numbers {
            by_tax.insert(number, known);
        }
    }
    let known_by_id: HashMap<Uuid, &KnownParty> = books.parties.iter().map(|p| (p.id, p)).collect();
    let mut planned_parties = Vec::with_capacity(parties.len());
    // Two source contacts with one tax number would be one contact here.
    let mut new_tax: HashMap<String, String> = HashMap::new();
    for (index, (key, party)) in parties.iter().enumerate() {
        let row = party_row(party, index as i64 + 1);
        let choice = input.parties.get(key);
        let matched = match choice {
            Some(PartyChoice::Use { party_id }) => {
                if !known_by_id.contains_key(party_id) {
                    problems.push(format!(
                        "{}: the contact chosen for it is not in your contacts.",
                        party.name
                    ));
                }
                Some(*party_id)
            }
            Some(PartyChoice::Create) => None,
            None => {
                let by_number = row.tax_number.as_deref().and_then(|n| by_tax.get(n));
                match (by_number, by_name.get(key).map(Vec::as_slice)) {
                    (Some(known), _) => Some(known.id),
                    (None, Some([known])) => Some(known.id),
                    (None, Some([_, ..])) => {
                        problems.push(format!(
                            "{}: several of your contacts have this name. Choose one.",
                            party.name
                        ));
                        None
                    }
                    _ => None,
                }
            }
        };
        if matched.is_none() {
            if let Some(number) = &row.tax_number {
                if let Some(other) = new_tax.insert(number.clone(), party.name.clone()) {
                    problems.push(format!(
                        "{} and {other} have the same tax number. Choose one contact for both.",
                        party.name
                    ));
                }
            }
            if let Err(errors) = normalize(&row) {
                problems.push(format!("{}: {}", party.name, errors.join(" ")));
            }
        }
        planned_parties.push(PlannedParty {
            key: key.clone(),
            name: party.name.clone(),
            customer: party.customer,
            vendor: party.vendor,
            party_id: matched.unwrap_or_else(|| stand_in(key)),
            creates: matched.is_none(),
            chosen: choice.is_some(),
            gains_role: matched
                .and_then(|id| known_by_id.get(&id))
                .is_some_and(|k| (party.customer && !k.customer) || (party.vendor && !k.vendor)),
            row,
        });
    }
    if planned_parties.len() > MAX_PARTIES {
        problems.push(format!(
            "There are {} contacts; the most one import takes is {MAX_PARTIES}.",
            planned_parties.len()
        ));
    }
    let party_ids: HashMap<&str, Uuid> = planned_parties
        .iter()
        .map(|p| (p.key.as_str(), p.party_id))
        .collect();

    // --- open items ---------------------------------------------------------
    let mut net: BTreeMap<String, Decimal> = BTreeMap::new();
    for account in &accounts {
        if let Some(target) = &account.target {
            *net.entry(target.clone()).or_default() += account.balance;
        }
    }
    let mut moved = Vec::new();
    let mut owed: Vec<Owed<'_>> = Vec::new();
    for item in &items {
        if item.currency.as_deref().is_some_and(|c| {
            !c.trim().is_empty() && !c.trim().eq_ignore_ascii_case(&books.currency)
        }) {
            problems.push(format!(
                "{} {}: it is in {}. Open items in another currency cannot be brought in yet.",
                item.party,
                item.reference,
                item.currency.as_deref().unwrap_or_default()
            ));
            continue;
        }
        if item.amount < Decimal::ZERO {
            let (control, advance, who) = match item.side {
                Side::Receivable => (
                    &books.receivable_control,
                    &books.customer_advance,
                    "customer",
                ),
                Side::Payable => (&books.payable_control, &books.vendor_advance, "supplier"),
            };
            let (Some(control), Some(advance)) = (control, advance) else {
                problems.push(format!(
                    "{} {}: a {who} in credit needs an advance account. Set one under account roles.",
                    item.party, item.reference
                ));
                continue;
            };
            // The control balance is what is owed; the credit is an advance.
            let credit = -item.amount;
            let turn = match item.side {
                Side::Receivable => credit,
                Side::Payable => -credit,
            };
            *net.entry(control.clone()).or_default() += turn;
            *net.entry(advance.clone()).or_default() -= turn;
            moved.push(Moved {
                side: item.side,
                party: item.party.clone(),
                reference: item.reference.clone(),
                amount: credit,
                account: advance.clone(),
            });
            continue;
        }
        if !item.amount.is_zero() {
            owed.push(Owed {
                item,
                party: party_key(&item.party),
            });
        }
    }
    if !moved.is_empty() {
        let total: Decimal = moved.iter().map(|m| m.amount).sum();
        notes.push(format!(
            "{} credits of {} in all are booked as advances, because an open invoice or bill cannot be below zero.",
            moved.len(),
            format_money(&total)
        ));
    }
    let mut used: HashSet<(Side, Uuid, String)> = HashSet::new();
    let (mut receivables, mut payables) = (Vec::new(), Vec::new());
    let (mut undated, mut renamed) = (0usize, 0usize);
    for Owed { item, party } in &owed {
        let party_id = party_ids[party.as_str()];
        let base = match item.reference.trim() {
            "" => super::tally::REST.to_string(),
            text => text.to_string(),
        };
        // One number twice for one contact would be refused: number the second.
        let mut reference = shortened(&base, MAX_REFERENCE);
        let mut n = 1;
        while !used.insert((item.side, party_id, reference.to_lowercase())) {
            n += 1;
            let tail = format!(" ({n})");
            reference = shortened(&base, MAX_REFERENCE - tail.chars().count()) + &tail;
        }
        renamed += usize::from(n > 1);
        let document_date = item.date.unwrap_or(input.as_of);
        undated += usize::from(item.date.is_none());
        let open = OpenItem {
            party_id,
            reference,
            document_date,
            // Due before its own date is a slip in the source.
            due_date: item.due.unwrap_or(document_date).max(document_date),
            amount: item.amount,
        };
        match item.side {
            Side::Receivable => receivables.push(open),
            Side::Payable => payables.push(open),
        }
    }
    if undated > 0 {
        notes.push(format!(
            "{undated} open items have no date in the source, so they are dated {}.",
            input.as_of
        ));
    }
    if renamed > 0 {
        notes.push(format!(
            "{renamed} open items repeat a number of the same contact, so (2), (3) and so on is added."
        ));
    }

    // --- the batch ----------------------------------------------------------
    let batch = opening::OpeningInput {
        as_of_date: input.as_of,
        lines: net
            .into_iter()
            .filter(|(_, amount)| !amount.is_zero())
            .map(|(account_number, amount)| BalanceLine {
                account_number,
                debit: amount.max(Decimal::ZERO),
                credit: (-amount).max(Decimal::ZERO),
            })
            .collect(),
        receivables,
        payables,
    };
    let after = chart_plan::after(&chart, &books.accounts);
    let checked = opening::check_within(
        &batch,
        &opening::Books {
            accounts: after
                .iter()
                .map(|a| ChartAccount {
                    id: a.id,
                    number: a.number.clone(),
                    name: a.name.clone(),
                    active: !books.inactive.contains(&a.number),
                })
                .collect(),
            receivable_control: books.receivable_control.clone(),
            payable_control: books.payable_control.clone(),
            clearing: books.clearing.clone(),
            known_parties: party_ids.values().copied().collect(),
            period_open: books.period_open,
        },
        LIMITS,
    );
    problems.extend(checked.problems);

    // A wrong sign keeps a trial balance balanced, so look at its sense.
    let sum = |kind: AccountType| -> Decimal {
        after
            .iter()
            .filter(|a| a.kind == kind.as_str())
            .flat_map(|a| {
                batch
                    .lines
                    .iter()
                    .filter(move |l| l.account_number == a.number)
            })
            .map(|l| l.debit - l.credit)
            .sum()
    };
    if sum(AccountType::Asset) < Decimal::ZERO && sum(AccountType::Liability) > Decimal::ZERO {
        notes.push(
            "Assets come out as credits and liabilities as debits. Check which sign means a debit in the file."
                .to_string(),
        );
    }
    let left: Vec<&str> = accounts
        .iter()
        .filter(|a| a.target.is_none() && a.balance.is_zero())
        .map(|a| a.source_name.as_str())
        .collect();
    if !left.is_empty() {
        notes.push(format!(
            "{} accounts with no balance and no type we know are left out.",
            left.len()
        ));
    }
    Plan {
        accounts,
        parties: planned_parties,
        chart,
        batch,
        moved,
        totals: checked.totals,
        problems,
        notes,
    }
}

impl Plan {
    pub fn can_post(&self) -> bool {
        self.problems.is_empty()
    }

    pub fn new_accounts(&self) -> usize {
        self.accounts.iter().filter(|a| a.creates).count()
    }

    pub fn new_parties(&self) -> usize {
        self.parties.iter().filter(|p| p.creates).count()
    }

    /// What a person approves. Anything that would post differently has another
    /// digest.
    pub fn digest(&self) -> String {
        let accounts: Vec<Value> = self
            .accounts
            .iter()
            .map(|a| json!([a.key, a.target, a.target_name, a.creates]))
            .collect();
        let parties: Vec<Value> = self
            .parties
            .iter()
            .map(|p| {
                json!([
                    p.key,
                    p.party_id.to_string(),
                    p.creates,
                    p.gains_role,
                    format!("{:?}", p.row)
                ])
            })
            .collect();
        sha256_hex(&canonical_json(&json!({
            "accounts": accounts,
            "parties": parties,
            "chart": chart_plan::digest(&self.chart),
            "batch": self.batch.to_payload(),
        })))
    }

    /// The review's first screen: everything but the long lists.
    pub fn summary(&self) -> Value {
        const SHOWN: usize = 200;
        json!({
            "can_post": self.can_post(),
            "digest": self.digest(),
            "problems": self.problems.iter().take(SHOWN).collect::<Vec<_>>(),
            "problem_count": self.problems.len(),
            "notes": self.notes,
            "totals": self.totals.to_json(),
            "accounts": { "all": self.accounts.len(), "new": self.new_accounts() },
            "contacts": { "all": self.parties.len(), "new": self.new_parties() },
            "open_invoices": self.batch.receivables.len(),
            "open_bills": self.batch.payables.len(),
            "advances": self.moved.iter().take(SHOWN).map(|m| json!({
                "side": m.side, "contact": m.party, "reference": m.reference,
                "amount": format_money(&m.amount), "account_number": m.account,
            })).collect::<Vec<_>>(),
            "advance_count": self.moved.len(),
        })
    }

    pub fn account_json(account: &PlannedAccount) -> Value {
        json!({
            "key": account.key,
            "source_number": account.source_number,
            "source_name": account.source_name,
            "source_type": account.source_kind,
            "balance": format_money(&account.balance),
            "account_number": account.target,
            "account_name": account.target_name,
            "new": account.creates,
            "chosen": account.chosen,
        })
    }

    pub fn party_json(party: &PlannedParty) -> Value {
        json!({
            "key": party.key,
            "name": party.name,
            "customer": party.customer,
            "vendor": party.vendor,
            "party_id": (!party.creates).then(|| party.party_id.to_string()),
            "new": party.creates,
            "chosen": party.chosen,
            "notes": party.row.notes,
        })
    }

    pub fn item_json(&self, side: Side, item: &OpenItem, names: &HashMap<Uuid, &str>) -> Value {
        json!({
            "side": side,
            "contact": names.get(&item.party_id),
            "reference": item.reference,
            "date": item.document_date.to_string(),
            "due_date": item.due_date.to_string(),
            "amount": format_money(&item.amount),
        })
    }
}
