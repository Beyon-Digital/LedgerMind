//! Tally's masters, exported as XML with bill-wise details.
//!
//! From Tally's public pages: an `ENVELOPE` holds `TALLYMESSAGE` elements with
//! `GROUP` and `LEDGER` in them; each has a name and a `PARENT`; a ledger has
//! `OPENINGBALANCE`, and contact tags; 28 groups are built in. Not in those
//! pages, and so shown to a person before it counts: that an amount below zero
//! is a debit (their voucher example works that way), and the opening bills of a
//! ledger (`BILLALLOCATIONS.LIST` with `NAME`, `BILLDATE` and `OPENINGBALANCE`).
//!
//! The file is read as a stream, so its size is not a problem. A `DOCTYPE` is
//! refused, so it cannot define entities of its own.

use std::collections::HashMap;

use quick_xml::events::{BytesStart, Event};
use quick_xml::Reader;
use rust_decimal::Decimal;

use super::table::{self, Settings};
use super::{
    fold, some, Kind, Read, Side, SourceAccount, SourceBalance, SourceItem, SourceParty, Staged,
};

const MAX_DEPTH: usize = 64;
const MAX_WORDS: usize = 200;

/// The name given to what a ledger's bills do not cover.
pub const REST: &str = "Opening balance";

/// What a built-in group is, by its place in Tally's published list. Suspense
/// and Branch/Divisions can be either side of the balance sheet: a person says.
fn built_in(group: &str) -> Option<Kind> {
    Some(match group {
        "capital account" | "reserves & surplus" | "retained earnings" => Kind::Equity,
        "current assets"
        | "bank accounts"
        | "cash-in-hand"
        | "deposits (asset)"
        | "loans & advances (asset)"
        | "stock-in-hand"
        | "sundry debtors"
        | "fixed assets"
        | "investments"
        | "misc. expenses (asset)" => Kind::Asset,
        "current liabilities"
        | "duties & taxes"
        | "provisions"
        | "sundry creditors"
        | "loans (liability)"
        | "bank od a/c"
        | "bank occ a/c"
        | "secured loans"
        | "unsecured loans" => Kind::Liability,
        "sales accounts" | "direct incomes" | "indirect incomes" | "income (direct)"
        | "income (indirect)" => Kind::Revenue,
        "purchase accounts"
        | "direct expenses"
        | "indirect expenses"
        | "expenses (direct)"
        | "expenses (indirect)" => Kind::Expense,
        _ => return None,
    })
}

/// One `GROUP` or `LEDGER` as it is read: its own tags, and its bills'.
#[derive(Default)]
struct Record {
    ledger: bool,
    name: String,
    tags: HashMap<String, Vec<String>>,
    bills: Vec<HashMap<String, String>>,
}

impl Record {
    fn first(&self, tags: &[&str]) -> Option<String> {
        tags.iter()
            .filter_map(|tag| self.tags.get(*tag))
            .flatten()
            .find_map(|value| some(value))
    }
    fn named(&self) -> Option<String> {
        some(&self.name).or_else(|| self.first(&["NAME"]))
    }
}

/// Character references XML does not allow. Tally writes `&#4;` before the
/// names of its own groups.
fn without_controls(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find("&#") {
        out.push_str(&rest[..at]);
        let after = &rest[at + 2..];
        let end = after.find(';').filter(|end| *end <= 8);
        let code = end.and_then(|end| match after[..end].strip_prefix(['x', 'X']) {
            Some(hex) => u32::from_str_radix(hex, 16).ok(),
            None => after[..end].parse().ok(),
        });
        match (end, code) {
            (Some(end), Some(code)) if code < 32 && !matches!(code, 9 | 10 | 13) => {
                rest = &after[end + 1..];
            }
            _ => {
                out.push_str("&#");
                rest = after;
            }
        }
    }
    out.push_str(rest);
    // Raw control characters are not allowed either.
    out.retain(|c| c >= ' ' || matches!(c, '\t' | '\n' | '\r'));
    out
}

const BROKEN: &str = "This is not a complete XML file. Export the masters from Tally again.";

fn attribute(start: &BytesStart<'_>, wanted: &[u8]) -> Result<Option<String>, String> {
    for attribute in crate::xml_limits::attributes(start).ok_or(BROKEN)? {
        let attribute = attribute.map_err(|_| BROKEN)?;
        if attribute.key.as_ref().eq_ignore_ascii_case(wanted) {
            let value = attribute.unescape_value().map_err(|_| BROKEN)?;
            return Ok(Some(value.into_owned()));
        }
    }
    Ok(None)
}

/// The groups and ledgers of the file, in order.
fn records(text: &str) -> Result<Vec<Record>, String> {
    let mut reader = Reader::from_str(text);
    let mut out = Vec::new();
    // Names of the open elements, upper case.
    let mut open: Vec<String> = Vec::new();
    // The record being read, and how deep it began.
    let mut current: Option<(Record, usize)> = None;
    let mut value = String::new();
    let mut seen = false;
    loop {
        match reader.read_event().map_err(|_| BROKEN)? {
            Event::Start(start) => {
                seen = true;
                if open.len() >= MAX_DEPTH {
                    return Err(BROKEN.to_string());
                }
                let name = String::from_utf8_lossy(start.name().as_ref()).to_ascii_uppercase();
                if current.is_none() && matches!(name.as_str(), "GROUP" | "LEDGER") {
                    let record = Record {
                        ledger: name == "LEDGER",
                        name: attribute(&start, b"NAME")?.unwrap_or_default(),
                        ..Record::default()
                    };
                    current = Some((record, open.len()));
                } else if let Some((record, depth)) = &mut current {
                    if name == "BILLALLOCATIONS.LIST" && open.len() == *depth + 1 {
                        record.bills.push(HashMap::new());
                    }
                }
                open.push(name);
                value.clear();
            }
            Event::Empty(_) => seen = true,
            Event::Text(part) => value.push_str(&part.xml_content().map_err(|_| BROKEN)?),
            Event::CData(part) => value.push_str(&part.decode().map_err(|_| BROKEN)?),
            Event::GeneralRef(name) => {
                let name = String::from_utf8_lossy(name.as_ref()).into_owned();
                value.push_str(
                    &quick_xml::escape::unescape(&format!("&{name};")).map_err(|_| BROKEN)?,
                );
            }
            Event::End(_) => {
                let name = open.pop().ok_or(BROKEN)?;
                if let Some((record, depth)) = &mut current {
                    if open.len() == *depth {
                        out.extend(current.take().map(|(record, _)| record));
                    } else if !value.trim().is_empty() {
                        let inside = &open[*depth + 1..];
                        match inside {
                            [list] if list == "BILLALLOCATIONS.LIST" => {
                                if let Some(bill) = record.bills.last_mut() {
                                    bill.insert(name, value.trim().to_string());
                                }
                            }
                            // A ledger's own tags, straight in it or in a list.
                            [] | [_] => record
                                .tags
                                .entry(name)
                                .or_default()
                                .push(value.trim().to_string()),
                            _ => {}
                        }
                    }
                }
                value.clear();
            }
            Event::DocType(_) => {
                return Err("This XML file defines its own entities, which is refused.".to_string())
            }
            Event::Eof => break,
            _ => {}
        }
    }
    if !open.is_empty() || !seen {
        return Err(BROKEN.to_string());
    }
    Ok(out)
}

/// Read a masters file. `Err`: the file as a whole cannot be read, in words.
pub fn read(bytes: &[u8], settings: &Settings) -> Result<Read, String> {
    let text = table::decode(bytes)
        .ok_or("This file is not text that can be read. Export the masters from Tally as XML.")?;
    if !text.trim_start().starts_with('<') {
        return Err(
            "This is not XML. In Tally, export Masters in the XML format and add that file."
                .to_string(),
        );
    }
    let records = records(&without_controls(&text))?;
    let parents: HashMap<String, String> = records
        .iter()
        .filter(|r| !r.ledger)
        .filter_map(|r| Some((fold(&r.named()?), fold(&r.first(&["PARENT"])?))))
        .collect();
    // The built-in group a group ends up under, and what it is.
    let place = |group: &str| -> (Option<Side>, Option<Kind>) {
        let mut at = fold(group);
        let mut kind = None;
        for _ in 0..24 {
            match at.as_str() {
                "sundry debtors" => return (Some(Side::Receivable), Some(Kind::Asset)),
                "sundry creditors" => return (Some(Side::Payable), Some(Kind::Liability)),
                _ => {}
            }
            kind = kind.or_else(|| built_in(&at));
            match parents.get(&at) {
                Some(up) if *up != at => at = up.clone(),
                _ => break,
            }
        }
        (None, kind)
    };
    // As a debit above zero.
    let turn = settings.negative_is_debit.unwrap_or(true);
    let signed = |raw: &str| -> Result<Decimal, table::NotAnAmount> {
        // An amount in another currency is written with its rate: `USD 5 @ 80 = 400`.
        let own = raw.rsplit('=').next().unwrap_or(raw);
        let value = table::amount(own)?.unwrap_or_default();
        Ok(if turn { -value } else { value })
    };

    let (mut rows, mut problems, mut skipped) = (Vec::new(), Vec::new(), Vec::new());
    let mut controls: [Decimal; 2] = [Decimal::ZERO; 2];
    let (mut ledgers, mut empty) = (0usize, 0usize);
    for record in records.iter().filter(|r| r.ledger) {
        ledgers += 1;
        let Some(name) = record.named() else {
            problems.push("A ledger has no name.".to_string());
            continue;
        };
        let group = record.first(&["PARENT"]).unwrap_or_default();
        let opening = match record.first(&["OPENINGBALANCE"]).map(|raw| signed(&raw)) {
            None => Decimal::ZERO,
            Some(Ok(value)) => value,
            Some(Err(table::NotAnAmount)) => {
                problems.push(format!(
                    "Ledger {name}: its opening balance cannot be read."
                ));
                continue;
            }
        };
        let (side, kind) = place(&group);
        let Some(side) = side else {
            rows.push(Staged::Account(SourceAccount {
                number: None,
                // The one ledger Tally keeps outside every group.
                kind: kind.or_else(|| {
                    matches!(
                        fold(&name).as_str(),
                        "profit & loss a/c" | "profit and loss a/c"
                    )
                    .then_some(Kind::Equity)
                }),
                name: name.clone(),
                kind_text: group,
                control: None,
            }));
            if opening.is_zero() {
                empty += 1;
            } else {
                rows.push(Staged::Balance(SourceBalance {
                    number: None,
                    name,
                    amount: opening,
                }));
            }
            continue;
        };
        controls[side as usize] += opening;
        rows.push(Staged::Party(SourceParty {
            name: name.clone(),
            customer: side == Side::Receivable,
            vendor: side == Side::Payable,
            email: record.first(&["EMAIL"]),
            phone: record.first(&["LEDGERPHONE", "LEDGERMOBILE"]),
            gstin: record.first(&["PARTYGSTIN", "GSTIN", "GSTREGISTRATIONNUMBER"]),
            street: record
                .tags
                .get("ADDRESS")
                .and_then(|lines| some(&lines.join(", "))),
            region: record.first(&["LEDSTATENAME", "STATENAME", "PRIORSTATENAME"]),
            postal_code: record.first(&["PINCODE"]),
            country: record.first(&["COUNTRYNAME", "COUNTRYOFRESIDENCE"]),
            ..SourceParty::default()
        }));
        // What is owed is above zero on both sides.
        let owed = |amount: Decimal| match side {
            Side::Receivable => amount,
            Side::Payable => -amount,
        };
        let mut left = opening;
        for bill in &record.bills {
            let reference = bill.get("NAME").and_then(|n| some(n)).unwrap_or_default();
            let label = if reference.is_empty() {
                "a bill"
            } else {
                reference.as_str()
            };
            let raw = bill.get("OPENINGBALANCE").or_else(|| bill.get("AMOUNT"));
            let Some(Ok(amount)) = raw.map(|raw| signed(raw)) else {
                problems.push(format!(
                    "Ledger {name}, {label}: its amount cannot be read, so it is part of the item named \"{REST}\"."
                ));
                continue;
            };
            if amount.is_zero() {
                continue;
            }
            let Ok(date) = table::date(bill.get("BILLDATE").map_or("", |d| d.as_str()), None)
            else {
                problems.push(format!(
                    "Ledger {name}, {label}: its date cannot be read, so it is part of the item named \"{REST}\"."
                ));
                continue;
            };
            left -= amount;
            rows.push(Staged::Item(SourceItem {
                side,
                party: name.clone(),
                reference: reference.clone(),
                date,
                due: None,
                amount: owed(amount),
                currency: None,
            }));
        }
        if !left.is_zero() {
            rows.push(Staged::Item(SourceItem {
                side,
                party: name,
                reference: REST.to_string(),
                date: None,
                due: None,
                amount: owed(left),
                currency: None,
            }));
        }
    }
    if ledgers == 0 {
        return Err(
            "No ledgers were found. In Tally, export Masters with all ledgers as XML.".to_string(),
        );
    }
    for (side, name) in [
        (Side::Receivable, "Sundry Debtors"),
        (Side::Payable, "Sundry Creditors"),
    ] {
        let total = controls[side as usize];
        rows.push(Staged::Account(SourceAccount {
            number: None,
            name: name.to_string(),
            kind_text: name.to_string(),
            kind: Some(match side {
                Side::Receivable => Kind::Asset,
                Side::Payable => Kind::Liability,
            }),
            control: Some(side),
        }));
        if !total.is_zero() {
            rows.push(Staged::Balance(SourceBalance {
                number: None,
                name: name.to_string(),
                amount: total,
            }));
        }
    }
    if empty > 0 {
        skipped.push(format!("{empty} ledgers have no opening balance."));
    }
    let more = problems.len().saturating_sub(MAX_WORDS);
    if more > 0 {
        problems.truncate(MAX_WORDS);
        problems.push(format!("And {more} more."));
    }
    Ok(Read {
        rows,
        problems,
        skipped,
    })
}
