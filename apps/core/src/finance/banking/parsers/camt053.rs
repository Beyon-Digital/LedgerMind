//! `camt053` v1 — ISO 20022 bank-to-customer statements,
//! `camt.053.001.02` to `camt.053.001.08` (spec
//! `.kiro/specs/bank-statement-formats/`).
//!
//! Per `Stmt` the adapter reads the account, the opening (`OPBD`, else
//! `PRCD`, else the first `ITBD`) and closing (`CLBD`, else the last `ITBD`)
//! balances, and every `Ntry`: `Amt` with its currency, `CdtDbtInd` (the
//! direction, also for a reversal: `RvslInd` is only listed), the booking and
//! value dates, `AcctSvcrRef` (the provider reference, unique by definition),
//! and from `NtryDtls/TxDtls` the remittance information, the end-to-end
//! reference and the counterparty (the debtor of money in, the creditor of
//! money out).
//!
//! A batched entry (several `TxDtls`) becomes one row per transaction when
//! every transaction carries an amount in the entry's currency and the
//! amounts sum to the entry; otherwise it stays one row and the reason is
//! listed (`batch_kept_whole:…`). An entry that is not booked (`PDNG`,
//! `INFO`) is staged as a malformed row, so it is seen and never committed.
//!
//! Refused whole: XML that does not parse, a `DOCTYPE`, a document that is
//! not `camt.053.001.02`–`.08`, and one with no `Stmt`. Amounts are decimal
//! text end to end.

use chrono::NaiveDate;
use rust_decimal::Decimal;
use serde_json::json;

use super::super::error::BankingError;
use super::super::types::MAX_ROWS_PER_IMPORT;
use super::super::xml::{self, Element, XmlError};
use super::statement::{balance_note, collapse, money_text, non_blank, plain_decimal, signed};
use super::{ParseReport, ParsedRow};
use crate::finance::context::CurrencyCode;

const NAMESPACE_PREFIX: &str = "urn:iso:std:iso:20022:tech:xsd:";
const VERSIONS: std::ops::RangeInclusive<u8> = 2..=8;
/// Longest text kept per source field in a row's `raw`.
const RAW_TEXT_CAP: usize = 512;
/// Most remittance texts joined into the description of a batch kept whole.
const BATCH_DESCRIPTION_PARTS: usize = 5;

fn refuse(reason: impl Into<String>) -> BankingError {
    BankingError::forbidden(reason)
}

fn capped(text: &str) -> String {
    text.chars().take(RAW_TEXT_CAP).collect()
}

/// `camt.053.001.0N` from the root's namespaces, or the refusal.
fn version(namespaces: &[String]) -> Result<String, BankingError> {
    let Some(message) = namespaces
        .iter()
        .find_map(|ns| ns.trim().strip_prefix(NAMESPACE_PREFIX))
    else {
        return Err(refuse("camt053_namespace_missing"));
    };
    let supported = message
        .strip_prefix("camt.053.001.0")
        .and_then(|n| n.parse::<u8>().ok())
        .is_some_and(|n| VERSIONS.contains(&n));
    if supported {
        return Ok(message.to_string());
    }
    let shown: String = message
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '.')
        .take(32)
        .collect();
    Err(refuse(format!("camt053_unsupported_version:{shown}")))
}

/// `YYYY-MM-DD` from an ISO date or date-time (`Dt` or `DtTm`).
fn iso_date(text: &str) -> Option<String> {
    let head = text.trim().get(..10)?;
    NaiveDate::parse_from_str(head, "%Y-%m-%d")
        .ok()
        .map(|d| d.format("%Y-%m-%d").to_string())
}

/// The date under `BookgDt` or `ValDt`: `Ok(None)` when absent.
fn date_of(entry: &Element, name: &str) -> Result<Option<String>, ()> {
    let Some(node) = entry.child(name) else {
        return Ok(None);
    };
    let text = node
        .text_at(&["Dt"])
        .or_else(|| node.text_at(&["DtTm"]))
        .ok_or(())?;
    iso_date(text).map(Some).ok_or(())
}

/// `Amt` with its `Ccy` attribute.
fn amount_of(node: &Element) -> Option<(&str, &str)> {
    let amount = node.child("Amt")?;
    Some((amount.text.trim(), amount.attribute("Ccy")?.trim()))
}

/// `CRDT` is money in.
fn credit_of(node: &Element) -> Option<bool> {
    match node.text_at(&["CdtDbtInd"])? {
        "CRDT" => Some(true),
        "DBIT" => Some(false),
        _ => None,
    }
}

/// `Sts` is text up to version 07 and `Sts/Cd` from 08.
fn status_of(entry: &Element) -> Option<&str> {
    entry
        .text_at(&["Sts"])
        .or_else(|| entry.text_at(&["Sts", "Cd"]))
}

/// A statement balance of one of `codes`, signed.
fn balances<'a>(statement: &'a Element, code: &str) -> Vec<(Decimal, &'a str)> {
    statement
        .all("Bal")
        .filter(|b| b.text_at(&["Tp", "CdOrPrtry", "Cd"]) == Some(code))
        .filter_map(|b| {
            let (amount, currency) = amount_of(b)?;
            Some((signed(plain_decimal(amount)?, credit_of(b)?), currency))
        })
        .collect()
}

/// The transaction amount in the entry's currency, as validated text.
fn transaction_amount(tx: &Element, currency: &str) -> Option<(String, Decimal)> {
    let (amount, tx_currency) =
        amount_of(tx).or_else(|| tx.at(&["AmtDtls", "TxAmt"]).and_then(amount_of))?;
    if tx_currency != currency {
        return None;
    }
    let text = money_text(amount, currency).ok()?;
    let value = plain_decimal(&text)?;
    Some((text, value))
}

fn remittance(tx: &Element) -> Option<String> {
    let info = tx.child("RmtInf");
    let unstructured: Vec<&str> = info
        .map(|i| i.all("Ustrd").map(|u| u.text.as_str()).collect())
        .unwrap_or_default();
    non_blank(unstructured.join(" "))
        .or_else(|| {
            info.and_then(|i| i.text_at(&["Strd", "CdtrRefInf", "Ref"]))
                .map(str::to_string)
                .and_then(non_blank)
        })
        .or_else(|| {
            tx.text_at(&["AddtlTxInf"])
                .map(str::to_string)
                .and_then(non_blank)
        })
}

/// The other side: the debtor of money in, the creditor of money out. `Nm`
/// sits under the party up to version 07 and under `Pty` from 08.
fn counterparty(tx: &Element, credit: bool) -> Option<String> {
    let parties = tx.child("RltdPties")?;
    let roles: [&str; 2] = if credit {
        ["Dbtr", "UltmtDbtr"]
    } else {
        ["Cdtr", "UltmtCdtr"]
    };
    roles.iter().find_map(|role| {
        let party = parties.child(role)?;
        party
            .text_at(&["Nm"])
            .or_else(|| party.text_at(&["Pty", "Nm"]))
            .map(str::to_string)
            .and_then(non_blank)
    })
}

fn end_to_end(tx: &Element) -> Option<String> {
    tx.text_at(&["Refs", "EndToEndId"])
        .filter(|r| !r.eq_ignore_ascii_case("NOTPROVIDED"))
        .or_else(|| tx.text_at(&["RmtInf", "Strd", "CdtrRefInf", "Ref"]))
        .map(collapse)
        .filter(|r| !r.is_empty())
}

/// What every row of one entry shares.
struct Shared {
    booking_date: Option<String>,
    value_date: Option<String>,
    currency: Option<String>,
    direction: Option<&'static str>,
    errors: Vec<String>,
    entry_reference: Option<String>,
    raw: serde_json::Value,
}

impl Shared {
    fn row(&self, row_index: i64) -> ParsedRow {
        let mut row = ParsedRow::empty(row_index);
        row.booking_date = self.booking_date.clone();
        row.value_date = self.value_date.clone();
        row.currency = self.currency.clone();
        row.direction = self.direction.map(str::to_string);
        row.raw = self.raw.clone();
        row
    }
}

/// `camt053` v1.
pub fn parse(content: &[u8]) -> Result<ParseReport, BankingError> {
    let document = xml::parse(content).map_err(|e| match e {
        XmlError::NotUtf8 => refuse("content_not_utf8"),
        other => refuse(format!("camt053_{}", other.as_str())),
    })?;
    if document.root.name != "Document" {
        return Err(refuse("camt053_not_a_document"));
    }
    let message = version(&document.namespaces)?;
    let Some(body) = document.root.child("BkToCstmrStmt") else {
        return Err(refuse("camt053_not_a_statement"));
    };
    let statements: Vec<&Element> = body.all("Stmt").collect();
    if statements.is_empty() {
        return Err(refuse("camt053_no_statement"));
    }

    let mut assumptions = vec![format!("message:{message}")];
    let mut rows: Vec<ParsedRow> = Vec::new();
    let mut account_currencies: Vec<String> = Vec::new();

    for (index, statement) in statements.iter().enumerate() {
        let n = index + 1;
        let statement_id = statement.text_at(&["Id"]).map(capped);
        let account = statement
            .text_at(&["Acct", "Id", "IBAN"])
            .or_else(|| statement.text_at(&["Acct", "Id", "Othr", "Id"]))
            .map(capped);
        if let Some(currency) = statement.text_at(&["Acct", "Ccy"]) {
            if CurrencyCode::parse(currency).is_ok()
                && !account_currencies.iter().any(|c| c == currency)
            {
                account_currencies.push(currency.to_string());
            }
        }

        let first_row = rows.len();
        for entry in statement.all("Ntry") {
            let mut errors: Vec<String> = Vec::new();
            let status = status_of(entry);
            if let Some(status) = status.filter(|s| *s != "BOOK") {
                let shown: String = status
                    .chars()
                    .filter(char::is_ascii_alphanumeric)
                    .take(8)
                    .collect();
                errors.push(format!("status:not_booked:{shown}"));
            }
            let entry_amount = amount_of(entry);
            let currency = entry_amount
                .map(|(_, c)| c)
                .filter(|c| CurrencyCode::parse(c).is_ok());
            if entry_amount.is_none() {
                errors.push("amount:missing".to_string());
            } else if currency.is_none() {
                errors.push("currency:invalid".to_string());
            }
            let amount = match (entry_amount, currency) {
                (Some((text, _)), Some(currency)) => match money_text(text, currency) {
                    Ok(text) => Some(text),
                    Err(reason) => {
                        errors.push(reason.to_string());
                        None
                    }
                },
                _ => None,
            };
            let credit = credit_of(entry);
            if credit.is_none() {
                errors.push("direction:camt_cdt_dbt_ind".to_string());
            }
            let value_date = date_of(entry, "ValDt").unwrap_or_else(|()| {
                errors.push("value_date:camt_date".to_string());
                None
            });
            let booking_date = match date_of(entry, "BookgDt") {
                Ok(Some(date)) => Some(date),
                Ok(None) => value_date.clone(),
                Err(()) => {
                    errors.push("booking_date:camt_date".to_string());
                    None
                }
            };
            if booking_date.is_none() && !errors.iter().any(|e| e.starts_with("booking_date")) {
                errors.push("booking_date:missing".to_string());
            }
            let entry_reference = entry
                .text_at(&["AcctSvcrRef"])
                .map(collapse)
                .filter(|r| !r.is_empty());
            let entry_info = entry
                .text_at(&["AddtlNtryInf"])
                .map(str::to_string)
                .and_then(non_blank);
            let details: Vec<&Element> = entry
                .all("NtryDtls")
                .flat_map(|d| d.all("TxDtls"))
                .collect();
            let reversal = matches!(entry.text_at(&["RvslInd"]), Some("true" | "1"));
            let shared = Shared {
                booking_date,
                value_date,
                currency: currency.map(str::to_string),
                direction: credit.map(|c| if c { "CREDIT" } else { "DEBIT" }),
                errors,
                entry_reference,
                raw: json!({
                    "statement": {"id": statement_id, "account": account},
                    "entry": {
                        "reference": entry.text_at(&["AcctSvcrRef"]).map(capped),
                        "entry_reference": entry.text_at(&["NtryRef"]).map(capped),
                        "status": status.map(capped),
                        "amount": entry_amount.map(|(a, _)| capped(a)),
                        "transactions": details.len(),
                        "additional_information": entry_info.as_deref().map(capped),
                    },
                }),
            };

            // A batch splits only when it is certain what each row is worth.
            let mut split: Option<Vec<(String, &Element)>> = None;
            let mut kept_whole: Option<&'static str> = None;
            if details.len() >= 2 && shared.errors.is_empty() {
                let entry_value = amount.as_deref().and_then(plain_decimal);
                let parts: Option<Vec<(String, Decimal)>> = details
                    .iter()
                    .map(|tx| transaction_amount(tx, currency.unwrap_or_default()))
                    .collect();
                let same_direction = details
                    .iter()
                    .all(|tx| tx.child("CdtDbtInd").is_none() || credit_of(tx) == credit);
                kept_whole = match (&parts, entry_value) {
                    _ if !same_direction => Some("mixed_directions"),
                    (None, _) => Some("amounts_missing"),
                    (Some(parts), Some(total)) => {
                        let sum = parts
                            .iter()
                            .try_fold(Decimal::ZERO, |acc, (_, v)| acc.checked_add(*v));
                        if sum == Some(total) {
                            None
                        } else {
                            Some("amounts_do_not_sum")
                        }
                    }
                    (Some(_), None) => Some("amounts_missing"),
                };
                if kept_whole.is_none() {
                    split = parts.map(|parts| {
                        parts
                            .into_iter()
                            .map(|(text, _)| text)
                            .zip(details.iter().copied())
                            .collect()
                    });
                }
            }

            let credit = credit.unwrap_or(false);
            match split {
                Some(parts) => {
                    let from = rows.len() + 1;
                    let mut used: Vec<String> = Vec::new();
                    let count = parts.len();
                    for (position, (text, tx)) in parts.into_iter().enumerate() {
                        if rows.len() >= MAX_ROWS_PER_IMPORT {
                            return Err(refuse("too_many_rows"));
                        }
                        let mut row = shared.row(rows.len() as i64 + 1);
                        row.amount = Some(text);
                        row.description = remittance(tx).or_else(|| entry_info.clone());
                        row.payee = counterparty(tx, credit);
                        row.reference = end_to_end(tx);
                        // The transaction's own servicer reference when it is
                        // distinct inside the entry, else the entry's with the
                        // position.
                        let own = tx
                            .text_at(&["Refs", "AcctSvcrRef"])
                            .map(collapse)
                            .filter(|r| !r.is_empty() && !used.contains(r));
                        row.provider_ref = match (own, &shared.entry_reference) {
                            (Some(own), _) => {
                                used.push(own.clone());
                                Some(own)
                            }
                            (None, Some(entry)) => Some(format!("{entry}/{}", position + 1)),
                            (None, None) => None,
                        };
                        row.raw["transaction"] = json!({
                            "position": position + 1,
                            "of": count,
                            "end_to_end_id": tx.text_at(&["Refs", "EndToEndId"]).map(capped),
                        });
                        if reversal {
                            assumptions.push(format!("reversal:row{}", row.row_index));
                        }
                        rows.push(row);
                    }
                    assumptions.push(format!("batch_split:rows{from}-{}", rows.len()));
                }
                None => {
                    if rows.len() >= MAX_ROWS_PER_IMPORT {
                        return Err(refuse("too_many_rows"));
                    }
                    let mut row = shared.row(rows.len() as i64 + 1);
                    row.provider_ref = shared.entry_reference.clone();
                    match details.as_slice() {
                        [tx] => {
                            row.description = remittance(tx).or_else(|| entry_info.clone());
                            row.payee = counterparty(tx, credit);
                            row.reference = end_to_end(tx);
                        }
                        [] => row.description = entry_info.clone(),
                        many => {
                            row.description = entry_info.clone().or_else(|| {
                                non_blank(
                                    many.iter()
                                        .filter_map(|tx| remittance(tx))
                                        .take(BATCH_DESCRIPTION_PARTS)
                                        .collect::<Vec<_>>()
                                        .join("; "),
                                )
                            });
                            // One name only when every transaction agrees.
                            let mut names = many.iter().map(|tx| counterparty(tx, credit));
                            let first = names.next().flatten();
                            row.payee = first.filter(|name| {
                                names.all(|other| other.as_deref() == Some(name.as_str()))
                            });
                        }
                    }
                    if row.reference.is_none() {
                        row.reference = entry
                            .text_at(&["NtryRef"])
                            .map(collapse)
                            .filter(|r| !r.is_empty());
                    }
                    if shared.errors.is_empty() {
                        row.amount = amount;
                    } else {
                        row.parse_error = Some(shared.errors.join(","));
                    }
                    if let Some(why) = kept_whole {
                        assumptions.push(format!("batch_kept_whole:row{}:{why}", row.row_index));
                    }
                    if reversal {
                        assumptions.push(format!("reversal:row{}", row.row_index));
                    }
                    rows.push(row);
                }
            }
        }

        // Booked balances: opening, then closing.
        let opening = ["OPBD", "PRCD", "ITBD"]
            .iter()
            .find_map(|code| balances(statement, code).into_iter().next());
        let interim = balances(statement, "ITBD");
        let closing = balances(statement, "CLBD").into_iter().last().or_else(|| {
            // An interim balance closes a page only when another opened it.
            let opened_by_interim =
                balances(statement, "OPBD").is_empty() && balances(statement, "PRCD").is_empty();
            (!opened_by_interim || interim.len() >= 2)
                .then(|| interim.last().copied())
                .flatten()
        });
        let booked = || {
            rows[first_row..].iter().filter(|r| {
                !r.parse_error
                    .as_deref()
                    .is_some_and(|e| e.starts_with("status:not_booked"))
            })
        };
        let balance_currency = opening.or(closing).map(|(_, c)| c);
        let mixed = balance_currency.is_some_and(|currency| {
            booked().any(|r| r.currency.as_deref().is_some_and(|c| c != currency))
                || [opening, closing]
                    .iter()
                    .flatten()
                    .any(|(_, c)| *c != currency)
        });
        assumptions.push(if mixed {
            format!("balance_unchecked:statement{n}:mixed_currencies")
        } else {
            balance_note(
                n,
                opening.map(|(amount, _)| amount),
                closing.map(|(amount, _)| amount),
                booked(),
            )
        });
    }
    for currency in account_currencies {
        assumptions.push(format!("currency_default:{currency}"));
    }
    if rows.iter().any(|r| r.provider_ref.is_some()) {
        assumptions.push("provider_ref:account_servicer_reference".to_string());
    }

    Ok(ParseReport {
        rows,
        assumptions,
        unmapped_fields: Vec::new(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn document(version: &str, statements: &str) -> String {
        format!(
            "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
             <Document xmlns=\"urn:iso:std:iso:20022:tech:xsd:camt.053.001.{version}\">\
             <BkToCstmrStmt><GrpHdr><MsgId>M1</MsgId></GrpHdr>{statements}</BkToCstmrStmt></Document>"
        )
    }

    fn balance(code: &str, amount: &str, indicator: &str) -> String {
        format!(
            "<Bal><Tp><CdOrPrtry><Cd>{code}</Cd></CdOrPrtry></Tp>\
             <Amt Ccy=\"EUR\">{amount}</Amt><CdtDbtInd>{indicator}</CdtDbtInd>\
             <Dt><Dt>2024-03-01</Dt></Dt></Bal>"
        )
    }

    fn statement(opening: &str, closing: &str, entries: &str) -> String {
        format!(
            "<Stmt><Id>S1</Id><Acct><Id><IBAN>NL91ABNA0417164300</IBAN></Id><Ccy>EUR</Ccy></Acct>\
             {}{}{entries}</Stmt>",
            balance("OPBD", opening, "CRDT"),
            balance("CLBD", closing, "CRDT"),
        )
    }

    fn entry(amount: &str, indicator: &str, reference: &str, inner: &str) -> String {
        format!(
            "<Ntry><Amt Ccy=\"EUR\">{amount}</Amt><CdtDbtInd>{indicator}</CdtDbtInd>\
             <Sts>BOOK</Sts><BookgDt><Dt>2024-03-04</Dt></BookgDt>\
             <ValDt><Dt>2024-03-05</Dt></ValDt><AcctSvcrRef>{reference}</AcctSvcrRef>{inner}</Ntry>"
        )
    }

    fn report(xml: &str) -> ParseReport {
        parse(xml.as_bytes()).expect("parses")
    }

    fn refused(xml: &str) -> String {
        parse(xml.as_bytes()).unwrap_err().reason().to_string()
    }

    #[test]
    fn an_entry_becomes_a_row_with_its_details() {
        let details = "<NtryDtls><TxDtls><Refs><EndToEndId>INV-031</EndToEndId></Refs>\
            <RltdPties><Dbtr><Nm>Atelier Verbeek</Nm></Dbtr><Cdtr><Nm>Us</Nm></Cdtr></RltdPties>\
            <RmtInf><Ustrd>Invoice 2024-031</Ustrd><Ustrd>design retainer</Ustrd></RmtInf>\
            </TxDtls></NtryDtls>";
        let xml = document(
            "02",
            &statement(
                "1000.00",
                "5200.00",
                &entry("4200.00", "CRDT", "REF-1", details),
            ),
        );
        let r = report(&xml);
        assert_eq!(r.rows.len(), 1);
        let row = &r.rows[0];
        assert_eq!(row.amount.as_deref(), Some("4200.00"));
        assert_eq!(row.currency.as_deref(), Some("EUR"));
        assert_eq!(row.direction.as_deref(), Some("CREDIT"));
        assert_eq!(row.booking_date.as_deref(), Some("2024-03-04"));
        assert_eq!(row.value_date.as_deref(), Some("2024-03-05"));
        assert_eq!(row.provider_ref.as_deref(), Some("REF-1"));
        assert_eq!(
            row.description.as_deref(),
            Some("Invoice 2024-031 design retainer")
        );
        assert_eq!(row.payee.as_deref(), Some("Atelier Verbeek"));
        assert_eq!(row.reference.as_deref(), Some("INV-031"));
        assert!(row.parse_error.is_none());
        for note in [
            "message:camt.053.001.02",
            "balance_reconciled:statement1",
            "currency_default:EUR",
            "provider_ref:account_servicer_reference",
        ] {
            assert!(r.assumptions.contains(&note.to_string()), "{note}");
        }
        assert!(r.unmapped_fields.is_empty());
    }

    #[test]
    fn a_batch_splits_only_when_its_transactions_sum_to_it() {
        let tx = |amount: &str, name: &str, own: &str| {
            format!(
                "<TxDtls><Refs><AcctSvcrRef>{own}</AcctSvcrRef><EndToEndId>NOTPROVIDED</EndToEndId></Refs>\
                 <AmtDtls><TxAmt><Amt Ccy=\"EUR\">{amount}</Amt></TxAmt></AmtDtls>\
                 <RltdPties><Cdtr><Nm>{name}</Nm></Cdtr></RltdPties>\
                 <RmtInf><Ustrd>Salary {name}</Ustrd></RmtInf></TxDtls>"
            )
        };
        let batch =
            |parts: &str| format!("<NtryDtls><Btch><NbOfTxs>2</NbOfTxs></Btch>{parts}</NtryDtls>");
        // 1200.10 + 799.90 = 2000.00: two rows.
        let sums = batch(&format!(
            "{}{}",
            tx("1200.10", "Ada", "T1"),
            tx("799.90", "Bo", "T1")
        ));
        let r = report(&document(
            "04",
            &statement(
                "5000.00",
                "3000.00",
                &entry("2000.00", "DBIT", "B-9", &sums),
            ),
        ));
        assert_eq!(r.rows.len(), 2);
        assert_eq!(r.rows[0].amount.as_deref(), Some("1200.10"));
        assert_eq!(r.rows[1].amount.as_deref(), Some("799.90"));
        assert_eq!(r.rows[0].payee.as_deref(), Some("Ada"));
        assert_eq!(r.rows[1].description.as_deref(), Some("Salary Bo"));
        assert!(r
            .rows
            .iter()
            .all(|row| row.direction.as_deref() == Some("DEBIT")));
        // A repeated transaction reference falls back to the entry's.
        assert_eq!(r.rows[0].provider_ref.as_deref(), Some("T1"));
        assert_eq!(r.rows[1].provider_ref.as_deref(), Some("B-9/2"));
        assert_eq!(r.rows[0].reference, None);
        assert!(r.assumptions.contains(&"batch_split:rows1-2".to_string()));
        assert!(r
            .assumptions
            .contains(&"balance_reconciled:statement1".to_string()));

        // 1200.10 + 700.00 is not 2000.00: one row for the entry.
        let short = batch(&format!(
            "{}{}",
            tx("1200.10", "Ada", "T1"),
            tx("700.00", "Bo", "T2")
        ));
        let r = report(&document(
            "04",
            &statement(
                "5000.00",
                "3000.00",
                &entry("2000.00", "DBIT", "B-9", &short),
            ),
        ));
        assert_eq!(r.rows.len(), 1);
        assert_eq!(r.rows[0].amount.as_deref(), Some("2000.00"));
        assert_eq!(r.rows[0].provider_ref.as_deref(), Some("B-9"));
        assert_eq!(
            r.rows[0].description.as_deref(),
            Some("Salary Ada; Salary Bo")
        );
        assert_eq!(r.rows[0].payee, None);
        assert!(r
            .assumptions
            .contains(&"batch_kept_whole:row1:amounts_do_not_sum".to_string()));

        // No amounts on the transactions: one row.
        let bare = batch("<TxDtls><RmtInf><Ustrd>a</Ustrd></RmtInf></TxDtls><TxDtls/>");
        let r = report(&document(
            "04",
            &statement(
                "5000.00",
                "3000.00",
                &entry("2000.00", "DBIT", "B-9", &bare),
            ),
        ));
        assert_eq!(r.rows.len(), 1);
        assert!(r
            .assumptions
            .contains(&"batch_kept_whole:row1:amounts_missing".to_string()));
    }

    #[test]
    fn every_supported_version_is_read_and_others_are_refused() {
        let body = statement("0.00", "5.00", &entry("5.00", "CRDT", "R", ""));
        for version in ["02", "03", "04", "05", "06", "07", "08"] {
            let r = report(&document(version, &body));
            assert_eq!(r.rows.len(), 1, "{version}");
            assert!(r
                .assumptions
                .contains(&format!("message:camt.053.001.{version}")));
        }
        assert_eq!(
            refused(&document("01", &body)),
            "camt053_unsupported_version:camt.053.001.01"
        );
        assert_eq!(
            refused(&document("09", &body)),
            "camt053_unsupported_version:camt.053.001.09"
        );
        let other = document("02", &body).replace("camt.053.001.02", "camt.052.001.02");
        assert_eq!(
            refused(&other),
            "camt053_unsupported_version:camt.052.001.02"
        );
    }

    #[test]
    fn version_eight_shapes_are_read() {
        let inner = "<NtryDtls><TxDtls><Amt Ccy=\"EUR\">5.00</Amt>\
            <RltdPties><Dbtr><Pty><Nm>New Shape Ltd</Nm></Pty></Dbtr></RltdPties>\
            <AddtlTxInf>Card settlement</AddtlTxInf></TxDtls></NtryDtls>";
        let entry = entry("5.00", "CRDT", "R", inner)
            .replace("<Sts>BOOK</Sts>", "<Sts><Cd>BOOK</Cd></Sts>")
            .replace(
                "<BookgDt><Dt>2024-03-04</Dt></BookgDt>",
                "<BookgDt><DtTm>2024-03-04T23:10:00+01:00</DtTm></BookgDt>",
            );
        let r = report(&document("08", &statement("0.00", "5.00", &entry)));
        assert_eq!(r.rows[0].payee.as_deref(), Some("New Shape Ltd"));
        assert_eq!(r.rows[0].description.as_deref(), Some("Card settlement"));
        assert_eq!(r.rows[0].booking_date.as_deref(), Some("2024-03-04"));
        assert!(r.rows[0].parse_error.is_none());
    }

    #[test]
    fn reversals_keep_the_stated_direction_and_are_listed() {
        let reversed = entry("40.00", "DBIT", "R1", "<RvslInd>true</RvslInd>");
        let r = report(&document("02", &statement("100.00", "60.00", &reversed)));
        assert_eq!(r.rows[0].direction.as_deref(), Some("DEBIT"));
        assert!(r.assumptions.contains(&"reversal:row1".to_string()));
        assert!(r
            .assumptions
            .contains(&"balance_reconciled:statement1".to_string()));
    }

    #[test]
    fn a_statement_that_does_not_tie_out_is_reported_and_kept() {
        let r = report(&document(
            "02",
            &statement("100.00", "999.00", &entry("40.00", "DBIT", "R1", "")),
        ));
        assert_eq!(r.rows.len(), 1);
        assert!(r
            .assumptions
            .contains(&"balance_mismatch:statement1:expected:999:computed:60".to_string()));
        // No closing balance: nothing to check against.
        let open_only = format!(
            "<Stmt><Id>S</Id>{}{}</Stmt>",
            balance("OPBD", "1.00", "CRDT"),
            entry("1.00", "CRDT", "R", "")
        );
        let r = report(&document("02", &open_only));
        assert!(r
            .assumptions
            .contains(&"balance_unchecked:statement1:no_closing_balance".to_string()));
    }

    #[test]
    fn unreadable_and_unbooked_entries_are_malformed_rows() {
        let pending = entry("7.00", "CRDT", "P", "").replace("BOOK", "PDNG");
        let bad_amount = entry("7,00", "CRDT", "A", "");
        let bad_side = entry("7.00", "SIDEWAYS", "S", "");
        let bad_date = entry("7.00", "CRDT", "D", "").replace("2024-03-04", "04/03/2024");
        let fine = entry("7.00", "CRDT", "F", "");
        let r = report(&document(
            "02",
            &statement(
                "0.00",
                "7.00",
                &format!("{pending}{bad_amount}{bad_side}{bad_date}{fine}"),
            ),
        ));
        let errors: Vec<Option<&str>> = r.rows.iter().map(|x| x.parse_error.as_deref()).collect();
        assert_eq!(
            errors,
            vec![
                Some("status:not_booked:PDNG"),
                Some("amount:not_a_decimal"),
                Some("direction:camt_cdt_dbt_ind"),
                Some("booking_date:camt_date"),
                None,
            ]
        );
        assert!(r.rows[..4].iter().all(|row| row.amount.is_none()));
        // The unbooked entry is outside the booked balance; the unreadable
        // ones make the check impossible.
        assert!(r
            .assumptions
            .contains(&"balance_unchecked:statement1:malformed_rows".to_string()));
        let only_pending = report(&document(
            "02",
            &statement("0.00", "7.00", &format!("{pending}{fine}")),
        ));
        assert!(only_pending
            .assumptions
            .contains(&"balance_reconciled:statement1".to_string()));
    }

    #[test]
    fn documents_that_are_not_statements_are_refused_by_name() {
        assert_eq!(refused(""), "camt053_xml_malformed");
        assert_eq!(refused(":20:X\n:25:Y\n"), "camt053_xml_malformed");
        assert_eq!(refused("<Document><a></Document>"), "camt053_xml_malformed");
        assert_eq!(
            refused("<!DOCTYPE Document [<!ENTITY a \"b\">]><Document/>"),
            "camt053_doctype_forbidden"
        );
        assert_eq!(refused("<Other/>"), "camt053_not_a_document");
        assert_eq!(refused("<Document/>"), "camt053_namespace_missing");
        assert_eq!(
            refused("<Document xmlns=\"urn:iso:std:iso:20022:tech:xsd:camt.053.001.02\"/>"),
            "camt053_not_a_statement"
        );
        assert_eq!(refused(&document("02", "")), "camt053_no_statement");
        assert_eq!(
            parse(&[0xFF, 0xFE]).unwrap_err().reason(),
            "content_not_utf8"
        );
    }

    #[test]
    fn a_prefixed_namespace_is_accepted() {
        let xml = "<ns2:Document xmlns:ns2=\"urn:iso:std:iso:20022:tech:xsd:camt.053.001.06\">\
            <ns2:BkToCstmrStmt><ns2:Stmt><ns2:Id>S</ns2:Id>\
            <ns2:Ntry><ns2:Amt Ccy=\"USD\">3.5</ns2:Amt><ns2:CdtDbtInd>DBIT</ns2:CdtDbtInd>\
            <ns2:ValDt><ns2:Dt>2024-01-02</ns2:Dt></ns2:ValDt></ns2:Ntry>\
            </ns2:Stmt></ns2:BkToCstmrStmt></ns2:Document>";
        let r = report(xml);
        assert_eq!(r.rows[0].amount.as_deref(), Some("3.5"));
        assert_eq!(r.rows[0].currency.as_deref(), Some("USD"));
        // No booking date: the value date stands in.
        assert_eq!(r.rows[0].booking_date.as_deref(), Some("2024-01-02"));
        assert!(r.rows[0].provider_ref.is_none());
        assert!(r
            .assumptions
            .contains(&"balance_unchecked:statement1:no_opening_balance".to_string()));
    }

    #[test]
    fn the_fixture_file_parses() {
        let r = parse(include_bytes!(
            "../../../../tests/fixtures/banking/statement.camt053.xml"
        ))
        .expect("fixture parses");
        assert_eq!(r.rows.len(), 6);
        assert!(r.rows.iter().all(|row| row.parse_error.is_none()));
        assert!(r
            .assumptions
            .contains(&"balance_reconciled:statement1".to_string()));
        assert!(r.assumptions.contains(&"batch_split:rows4-6".to_string()));
    }
}
