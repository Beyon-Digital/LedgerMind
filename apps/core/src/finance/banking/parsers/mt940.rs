//! `mt940` v1 — SWIFT MT940 customer statement files (spec
//! `.kiro/specs/bank-statement-formats/`).
//!
//! A file holds one or more statements, each starting at `:20:`, with or
//! without the SWIFT block envelope (`{1:…}{2:…}{4:` … `-}`). Per statement
//! the adapter reads `:25:` (account), `:28C:` (number), `:60F:`/`:60M:`
//! (opening balance), every `:61:` statement line with the `:86:` that
//! follows it, and `:62F:`/`:62M:` (closing balance).
//!
//! `:61:` is `YYMMDD[MMDD](C|D|RC|RD)[funds letter]amount,type reference
//! [//bank reference]`. The value date is the first date; the entry date,
//! when given, is the booking date (in the year nearest the value date).
//! `RC` reverses a credit, so it is money out; `RD` is money in. The amount
//! has a comma decimal and is carried as exact decimal text.
//!
//! `:86:` is free text. Two structured forms are read: numbered sub-fields
//! (`166?00…?20…?32…`: `?20`–`?29` and `?60`–`?63` are the purpose, `?32`
//! and `?33` the counterparty) and code words (`/EREF/…/NAME/…/REMI/…`).
//!
//! What is refused whole (a named reason): a file with no `:20:`, and a
//! statement with no readable opening or closing balance. One unreadable
//! `:61:` is a malformed row. A statement whose rows do not carry the
//! opening balance to the closing balance is listed in `assumptions`
//! (`balance_mismatch:…`), the place every adapter reports what it found.

use chrono::{Datelike, NaiveDate};
use rust_decimal::Decimal;
use serde_json::json;

use super::super::error::BankingError;
use super::super::types::MAX_ROWS_PER_IMPORT;
use super::statement::{
    balance_note, collapse, join_wrapped, money_text, non_blank, plain_decimal, signed,
};
use super::{ParseReport, ParsedRow};
use crate::finance::context::CurrencyCode;

/// Widths the format wraps text at.
const INFO_LINE_WIDTH: usize = 65;
const SUBFIELD_WIDTH: usize = 27;
/// Longest text kept per source field in a row's `raw`.
const RAW_TEXT_CAP: usize = 2048;
/// Tags that carry information the adapter knowingly does not use.
const INFORMATIONAL_TAGS: &[&str] = &["21", "64", "65"];
/// Code words that start a sub-field of a `/XXX/` structured `:86:`.
const CODE_WORDS: &[&str] = &[
    "EREF", "KREF", "MREF", "CRED", "DEBT", "COAM", "OAMT", "SVWZ", "ABWA", "ABWE", "IBAN", "BIC",
    "NAME", "REMI", "ORDP", "BENM", "PREF", "MARF", "CSID", "ISDT", "CNTP", "PURP", "RTRN", "TRTP",
    "ULTC", "ULTD", "ADDR",
];

/// One tagged field: `:TAG:first line` and its continuation lines.
#[derive(Debug)]
struct Field {
    tag: String,
    lines: Vec<String>,
}

/// A statement balance (`:60x:` / `:62x:`).
#[derive(Debug, Clone)]
struct Balance {
    amount: Decimal,
    currency: String,
}

/// A `:61:` with the `:86:` that followed it.
#[derive(Debug)]
struct Transaction {
    line: String,
    supplementary: Vec<String>,
    info: Option<Vec<String>>,
}

/// The fixed part of a `:61:`.
#[derive(Debug, PartialEq, Eq)]
struct Line61 {
    value_date: NaiveDate,
    booking_date: NaiveDate,
    /// `C`, `D`, `RC` or `RD`.
    mark: &'static str,
    /// Plain decimal text.
    amount: String,
    transaction_type: Option<String>,
    owner_reference: Option<String>,
    bank_reference: Option<String>,
}

/// What a `:86:` gives a row.
#[derive(Debug, Default, PartialEq, Eq)]
struct Info {
    description: Option<String>,
    payee: Option<String>,
    reference: Option<String>,
}

fn decode(content: &[u8]) -> (String, bool) {
    let content = content.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(content);
    match std::str::from_utf8(content) {
        Ok(text) => (text.to_string(), false),
        // SWIFT's character set is ASCII; files with national characters are
        // in practice ISO-8859-1, where every byte is its own code point.
        Err(_) => (content.iter().map(|&b| b as char).collect(), true),
    }
}

/// `:20:`, `:28C:`, `:60F:` … at the start of a line.
fn tag_of(line: &str) -> Option<(&str, &str)> {
    let rest = line.strip_prefix(':')?;
    let end = rest.find(':')?;
    let tag = &rest[..end];
    let shape = tag.as_bytes();
    let ok = match shape.len() {
        2 => shape.iter().all(u8::is_ascii_digit),
        3 => shape[..2].iter().all(u8::is_ascii_digit) && shape[2].is_ascii_uppercase(),
        _ => false,
    };
    ok.then(|| (tag, &rest[end + 1..]))
}

/// Split the file into tagged fields, dropping the SWIFT envelope.
fn fields(text: &str) -> Vec<Field> {
    let mut out: Vec<Field> = Vec::new();
    // `false` after an end-of-message mark, until the next tag.
    let mut open = false;
    for raw in text.lines() {
        let mut line = raw.trim_end_matches('\r');
        // `{1:…}{2:…}{4:` opens the text block; anything after `{4:` on the
        // same line is content.
        if let Some(at) = line.find("{4:") {
            line = &line[at + 3..];
            open = false;
        } else if line.starts_with('{') {
            open = false;
            continue;
        }
        let trimmed = line.trim();
        if trimmed == "-" || trimmed.starts_with("-}") {
            open = false;
            continue;
        }
        if let Some((tag, rest)) = tag_of(line) {
            out.push(Field {
                tag: tag.to_string(),
                lines: vec![rest.to_string()],
            });
            open = true;
        } else if open && !trimmed.is_empty() {
            if let Some(field) = out.last_mut() {
                field.lines.push(line.to_string());
            }
        }
    }
    out
}

/// `YYMMDD` under the SWIFT convention: 00–79 is 20xx, 80–99 is 19xx.
fn yymmdd(text: &str) -> Option<NaiveDate> {
    let b = text.as_bytes();
    if b.len() != 6 || !b.iter().all(u8::is_ascii_digit) {
        return None;
    }
    let n = |i: usize| i32::from(b[i] - b'0') * 10 + i32::from(b[i + 1] - b'0');
    let yy = n(0);
    let year = if yy < 80 { 2000 + yy } else { 1900 + yy };
    NaiveDate::from_ymd_opt(year, n(2) as u32, n(4) as u32)
}

/// `MMDD` in the year that puts it nearest `value`.
fn entry_date(text: &str, value: NaiveDate) -> Option<NaiveDate> {
    let b = text.as_bytes();
    if b.len() != 4 || !b.iter().all(u8::is_ascii_digit) {
        return None;
    }
    let n = |i: usize| u32::from(b[i] - b'0') * 10 + u32::from(b[i + 1] - b'0');
    [value.year() - 1, value.year(), value.year() + 1]
        .into_iter()
        .filter_map(|year| NaiveDate::from_ymd_opt(year, n(0), n(2)))
        .min_by_key(|d| (*d - value).num_days().abs())
}

/// `1234,56` to `1234.56`; `100,` to `100`. At most 15 characters, digits and
/// at most one comma, at least one digit before it.
fn comma_amount(raw: &str) -> Option<String> {
    if raw.is_empty() || raw.len() > 15 {
        return None;
    }
    let (whole, fraction) = match raw.split_once(',') {
        Some((w, f)) => (w, f),
        None => (raw, ""),
    };
    if whole.is_empty()
        || !whole.bytes().all(|b| b.is_ascii_digit())
        || !fraction.bytes().all(|b| b.is_ascii_digit())
    {
        return None;
    }
    let whole = whole.trim_start_matches('0');
    let whole = if whole.is_empty() { "0" } else { whole };
    Some(if fraction.is_empty() {
        whole.to_string()
    } else {
        format!("{whole}.{fraction}")
    })
}

/// `C240131EUR1234,56`.
fn balance(text: &str) -> Option<Balance> {
    let t = text.trim();
    if !t.is_ascii() || t.len() < 11 {
        return None;
    }
    let credit = match &t[..1] {
        "C" => true,
        "D" => false,
        _ => return None,
    };
    yymmdd(&t[1..7])?;
    let currency = CurrencyCode::parse(&t[7..10]).ok()?;
    let amount = plain_decimal(&comma_amount(&t[10..])?)?;
    Some(Balance {
        amount: signed(amount, credit),
        currency: currency.as_str().to_string(),
    })
}

/// The fixed part of a `:61:` line, or the row-level reason it is unreadable.
fn line61(line: &str) -> Result<Line61, &'static str> {
    let t = line.trim_end();
    let b = t.as_bytes();
    // Every byte consumed below is ASCII, so `i` is always a char boundary.
    if b.len() < 6 || !b[..6].iter().all(u8::is_ascii_digit) {
        return Err("value_date:mt940_date");
    }
    let value_date = yymmdd(&t[..6]).ok_or("value_date:mt940_date")?;
    let mut i = 6;
    let mut booking_date = value_date;
    if b.len() >= i + 4 && b[i..i + 4].iter().all(u8::is_ascii_digit) {
        booking_date =
            entry_date(&t[i..i + 4], value_date).ok_or("booking_date:mt940_entry_date")?;
        i += 4;
    }
    let mark = if t[i..].starts_with("RC") {
        i += 2;
        "RC"
    } else if t[i..].starts_with("RD") {
        i += 2;
        "RD"
    } else if t[i..].starts_with('C') {
        i += 1;
        "C"
    } else if t[i..].starts_with('D') {
        i += 1;
        "D"
    } else {
        return Err("direction:mt940_mark");
    };
    // Optional funds code: the third letter of the currency.
    if b.get(i).is_some_and(u8::is_ascii_uppercase) {
        i += 1;
    }
    let start = i;
    while i < b.len() && (b[i].is_ascii_digit() || b[i] == b',') {
        i += 1;
    }
    let amount = comma_amount(&t[start..i]).ok_or("amount:mt940_amount")?;
    // Transaction type: one letter and three letters or digits (`NTRF`, `S103`).
    let mut transaction_type = None;
    if b.len() >= i + 4
        && b[i].is_ascii_alphabetic()
        && b[i + 1..i + 4].iter().all(u8::is_ascii_alphanumeric)
    {
        transaction_type = Some(t[i..i + 4].to_string());
        i += 4;
    }
    let rest = &t[i..];
    let (owner, bank) = match rest.split_once("//") {
        Some((owner, bank)) => (owner, Some(bank)),
        None => (rest, None),
    };
    let reference = |s: &str| {
        let s = collapse(s);
        (!s.is_empty() && !s.eq_ignore_ascii_case("NONREF")).then_some(s)
    };
    Ok(Line61 {
        value_date,
        booking_date,
        mark,
        amount,
        transaction_type,
        owner_reference: reference(owner),
        bank_reference: bank.and_then(reference),
    })
}

/// `166?00SEPA…?20…`: three digits then `?`.
fn is_numbered(first: &str) -> bool {
    let b = first.as_bytes();
    b.len() >= 4 && b[..3].iter().all(u8::is_ascii_digit) && b[3] == b'?'
}

/// Numbered sub-fields: `(code, value)` in file order.
fn numbered(lines: &[String]) -> Vec<(u8, String)> {
    let joined: String = lines.concat();
    let mut out = Vec::new();
    let mut rest = joined.get(3..).unwrap_or("");
    while let Some(at) = rest.find('?') {
        let after = &rest[at + 1..];
        let code = after.as_bytes();
        if code.len() < 2 || !code[..2].iter().all(u8::is_ascii_digit) {
            rest = after;
            continue;
        }
        let number = (code[0] - b'0') * 10 + (code[1] - b'0');
        let body = &after[2..];
        // The value runs to the next `?NN`.
        let mut end = body.len();
        let mut search = 0;
        while let Some(q) = body[search..].find('?') {
            let next = &body.as_bytes()[search + q + 1..];
            if next.len() >= 2 && next[..2].iter().all(u8::is_ascii_digit) {
                end = search + q;
                break;
            }
            search += q + 1;
        }
        out.push((number, body[..end].to_string()));
        rest = &body[end..];
    }
    out
}

fn info_numbered(lines: &[String]) -> Info {
    let subfields = numbered(lines);
    let pick = |wanted: &dyn Fn(u8) -> bool| -> Vec<&str> {
        subfields
            .iter()
            .filter(|(code, _)| wanted(*code))
            .map(|(_, value)| value.as_str())
            .collect()
    };
    let purpose = join_wrapped(
        &pick(&|c| (20..=29).contains(&c) || (60..=63).contains(&c)),
        SUBFIELD_WIDTH,
    );
    let booking_text = join_wrapped(&pick(&|c| c == 0), SUBFIELD_WIDTH);
    let name = join_wrapped(&pick(&|c| c == 32 || c == 33), SUBFIELD_WIDTH);
    let description = if purpose.is_empty() {
        booking_text
    } else {
        purpose
    };
    Info {
        description: non_blank(description),
        payee: non_blank(name),
        reference: None,
    }
}

/// The code word starting at `text` (`/EREF/…`), with its length.
fn code_word_at(text: &str) -> Option<(&'static str, usize)> {
    let rest = text.strip_prefix('/')?;
    CODE_WORDS.iter().find_map(|word| {
        rest.strip_prefix(word)
            .filter(|after| after.starts_with('/'))
            .map(|_| (*word, word.len() + 2))
    })
}

/// Code-word sub-fields: `(word, value)` in file order.
fn code_words(text: &str) -> Vec<(&'static str, String)> {
    let mut out: Vec<(&'static str, String)> = Vec::new();
    let mut i = 0;
    let mut current: Option<(&'static str, usize)> = None;
    while i < text.len() {
        if !text.is_char_boundary(i) {
            i += 1;
            continue;
        }
        if let Some((word, len)) = code_word_at(&text[i..]) {
            if let Some((previous, from)) = current.take() {
                out.push((previous, text[from..i].to_string()));
            }
            current = Some((word, i + len));
            i += len;
        } else {
            i += 1;
        }
    }
    if let Some((previous, from)) = current {
        out.push((previous, text[from..].to_string()));
    }
    out
}

fn info_code_words(lines: &[String]) -> Info {
    let chunks: Vec<&str> = lines.iter().map(String::as_str).collect();
    let text = join_wrapped(&chunks, INFO_LINE_WIDTH);
    let words = code_words(&text);
    let value = |word: &str| {
        words
            .iter()
            .find(|(w, v)| *w == word && !v.trim_matches('/').trim().is_empty())
            .map(|(_, v)| v.trim().trim_end_matches('/').to_string())
    };
    // `/REMI/USTD//text` and `/REMI/STRD/…` carry a form marker first.
    let remittance = value("REMI")
        .map(|v| {
            let v = v.trim_start_matches('/');
            v.strip_prefix("USTD//")
                .or_else(|| v.strip_prefix("STRD/"))
                .unwrap_or(v)
                .to_string()
        })
        .or_else(|| value("SVWZ"));
    // `/CNTP/account/bank/name/city` names the counterparty third.
    let counterparty = value("NAME").or_else(|| {
        value("CNTP").and_then(|v| v.split('/').nth(2).map(|name| name.trim().to_string()))
    });
    Info {
        description: remittance.and_then(non_blank).or_else(|| non_blank(text)),
        payee: counterparty.and_then(non_blank),
        reference: value("EREF")
            .and_then(non_blank)
            .filter(|r| !r.eq_ignore_ascii_case("NOTPROVIDED")),
    }
}

/// Read a `:86:` into the row's description, payee and reference.
fn info(lines: &[String]) -> Info {
    let Some(first) = lines.first() else {
        return Info::default();
    };
    if is_numbered(first) {
        return info_numbered(lines);
    }
    if code_word_at(first.trim_start()).is_some() {
        return info_code_words(lines);
    }
    let chunks: Vec<&str> = lines.iter().map(String::as_str).collect();
    Info {
        description: non_blank(chunks.join(" ")),
        payee: None,
        reference: None,
    }
}

fn capped(text: &str) -> String {
    text.chars().take(RAW_TEXT_CAP).collect()
}

/// `mt940` v1.
pub fn parse(content: &[u8]) -> Result<ParseReport, BankingError> {
    let (text, assumed_latin1) = decode(content);
    let all = fields(&text);
    if !all.iter().any(|f| f.tag == "20") {
        return Err(BankingError::forbidden("mt940_no_statement"));
    }
    if all.first().is_some_and(|f| f.tag != "20") {
        return Err(BankingError::forbidden("mt940_statement_reference_missing"));
    }

    let mut assumptions = Vec::new();
    let mut unmapped_fields: Vec<String> = Vec::new();
    let mut rows: Vec<ParsedRow> = Vec::new();
    if assumed_latin1 {
        assumptions.push("encoding_assumed:iso-8859-1".to_string());
    }
    assumptions.push("two_digit_years:2000-2079".to_string());
    // Occurrences of each provider key inside this file.
    let mut seen_keys: std::collections::HashMap<String, usize> = std::collections::HashMap::new();
    let mut currencies: Vec<String> = Vec::new();

    // Statements: each `:20:` starts one.
    let mut starts: Vec<usize> = all
        .iter()
        .enumerate()
        .filter(|(_, f)| f.tag == "20")
        .map(|(i, _)| i)
        .collect();
    starts.push(all.len());
    for (index, window) in starts.windows(2).enumerate() {
        let n = index + 1;
        let statement = &all[window[0]..window[1]];
        let first_line = |tag: &str| {
            statement
                .iter()
                .find(|f| f.tag == tag)
                .and_then(|f| f.lines.first())
                .map(|l| collapse(l))
        };
        let reference = first_line("20").unwrap_or_default();
        let account = first_line("25").unwrap_or_default();
        let number = first_line("28C")
            .or_else(|| first_line("28"))
            .unwrap_or_default();

        let mut opening: Option<Balance> = None;
        let mut closing: Option<Balance> = None;
        let mut transactions: Vec<Transaction> = Vec::new();
        // The `:61:` a following `:86:` belongs to.
        let mut pending = false;
        let mut ignored: Vec<&str> = Vec::new();
        for field in statement {
            match field.tag.as_str() {
                "20" | "25" | "28" | "28C" => pending = false,
                "60F" | "60M" => {
                    pending = false;
                    opening = Some(field.lines.first().and_then(|l| balance(l)).ok_or_else(
                        || {
                            BankingError::forbidden(format!(
                                "mt940_opening_balance_invalid:statement{n}"
                            ))
                        },
                    )?);
                }
                "62F" | "62M" => {
                    pending = false;
                    closing = Some(field.lines.first().and_then(|l| balance(l)).ok_or_else(
                        || {
                            BankingError::forbidden(format!(
                                "mt940_closing_balance_invalid:statement{n}"
                            ))
                        },
                    )?);
                }
                "61" => {
                    transactions.push(Transaction {
                        line: field.lines.first().cloned().unwrap_or_default(),
                        supplementary: field.lines.iter().skip(1).cloned().collect(),
                        info: None,
                    });
                    pending = true;
                }
                "86" => {
                    match transactions.last_mut() {
                        Some(tx) if pending && tx.info.is_none() => {
                            tx.info = Some(field.lines.clone())
                        }
                        // Information about the statement, not about a line.
                        _ => {
                            if !ignored.contains(&"86") {
                                ignored.push("86");
                            }
                        }
                    }
                    pending = false;
                }
                other => {
                    pending = false;
                    if let Some(known) = INFORMATIONAL_TAGS.iter().find(|t| **t == other) {
                        if !ignored.contains(known) {
                            ignored.push(known);
                        }
                    } else {
                        let name = format!("statement{n}:{other}");
                        if !unmapped_fields.contains(&name) {
                            unmapped_fields.push(name);
                        }
                    }
                }
            }
        }
        let opening = opening.ok_or_else(|| {
            BankingError::forbidden(format!("mt940_opening_balance_missing:statement{n}"))
        })?;
        let closing = closing.ok_or_else(|| {
            BankingError::forbidden(format!("mt940_closing_balance_missing:statement{n}"))
        })?;
        if closing.currency != opening.currency {
            return Err(BankingError::forbidden(format!(
                "mt940_balance_currencies_differ:statement{n}"
            )));
        }
        if !currencies.contains(&opening.currency) {
            currencies.push(opening.currency.clone());
        }
        if !ignored.is_empty() {
            assumptions.push(format!(
                "statement{n}:fields_not_used:{}",
                ignored.join(",")
            ));
        }

        let first_row = rows.len();
        for tx in &transactions {
            if rows.len() >= MAX_ROWS_PER_IMPORT {
                return Err(BankingError::forbidden("too_many_rows"));
            }
            let row_index = rows.len() as i64 + 1;
            let mut row = ParsedRow::empty(row_index);
            row.raw = json!({
                "61": capped(&tx.line),
                "supplementary": tx.supplementary.iter().map(|l| capped(l)).collect::<Vec<_>>(),
                "86": tx.info.as_ref().map(|lines| {
                    capped(&lines.join("\n"))
                }),
                "statement": {"reference": reference, "account": account, "number": number},
            });
            row.currency = Some(opening.currency.clone());
            match line61(&tx.line) {
                Ok(parsed) => {
                    row.booking_date = Some(parsed.booking_date.format("%Y-%m-%d").to_string());
                    row.value_date = Some(parsed.value_date.format("%Y-%m-%d").to_string());
                    let credit = matches!(parsed.mark, "C" | "RD");
                    row.direction = Some(if credit { "CREDIT" } else { "DEBIT" }.to_string());
                    if parsed.mark.len() == 2 {
                        assumptions.push(format!("reversal:row{row_index}:{}", parsed.mark));
                    }
                    let details = match &tx.info {
                        Some(lines) => info(lines),
                        None => Info::default(),
                    };
                    row.description = details
                        .description
                        .or_else(|| non_blank(tx.supplementary.join(" ")));
                    row.payee = details.payee;
                    row.reference = parsed
                        .owner_reference
                        .clone()
                        .or(details.reference)
                        .or_else(|| parsed.bank_reference.clone());
                    if let Some(bank) = &parsed.bank_reference {
                        let key = format!(
                            "mt940:{account}:{}:{}:{}:{bank}",
                            parsed.value_date.format("%Y-%m-%d"),
                            parsed.mark,
                            parsed.amount
                        );
                        let seen = seen_keys.entry(key.clone()).or_insert(0);
                        *seen += 1;
                        row.provider_ref = Some(if *seen == 1 {
                            key
                        } else {
                            format!("{key}#{seen}")
                        });
                    }
                    if let Some(kind) = &parsed.transaction_type {
                        row.raw["transaction_type"] = json!(kind);
                    }
                    match money_text(&parsed.amount, &opening.currency) {
                        Ok(amount) => row.amount = Some(amount),
                        Err(reason) => row.parse_error = Some(reason.to_string()),
                    }
                }
                Err(reason) => row.parse_error = Some(reason.to_string()),
            }
            if row.parse_error.is_some() {
                // A malformed row keeps only what is certain.
                row.amount = None;
            }
            rows.push(row);
        }
        assumptions.push(balance_note(
            n,
            Some(opening.amount),
            Some(closing.amount),
            rows[first_row..].iter(),
        ));
    }
    for currency in currencies {
        assumptions.push(format!("currency_default:{currency}"));
    }
    if rows.iter().any(|r| r.provider_ref.is_some()) {
        assumptions.push("provider_ref:bank_reference_with_account_date_amount".to_string());
    }

    Ok(ParseReport {
        rows,
        assumptions,
        unmapped_fields,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const SIMPLE: &str = ":20:STMT0001\r\n\
:25:NL91ABNA0417164300\r\n\
:28C:00012/001\r\n\
:60F:C240130EUR1000,00\r\n\
:61:2401310131D125,50NTRFINV-2024-017//B4A31C0001\r\n\
:86:/EREF/INV-2024-017/ORDP//NAME/Kantoor Supplies BV/REMI/Invoice 2024-017 paper and toner\r\n\
:61:240131C2500,00NMSCNONREF//B4A31C0002\r\n\
Salary run refund\r\n\
:86:Refund of duplicate salary run\r\n\
January\r\n\
:62F:C240131EUR3374,50\r\n\
-\r\n";

    fn report(text: &str) -> ParseReport {
        parse(text.as_bytes()).expect("parses")
    }

    #[test]
    fn a_statement_becomes_rows_and_ties_out() {
        let r = report(SIMPLE);
        assert_eq!(r.rows.len(), 2);
        let a = &r.rows[0];
        assert_eq!(a.row_index, 1);
        assert_eq!(a.booking_date.as_deref(), Some("2024-01-31"));
        assert_eq!(a.value_date.as_deref(), Some("2024-01-31"));
        assert_eq!(a.amount.as_deref(), Some("125.50"));
        assert_eq!(a.direction.as_deref(), Some("DEBIT"));
        assert_eq!(a.currency.as_deref(), Some("EUR"));
        assert_eq!(
            a.description.as_deref(),
            Some("Invoice 2024-017 paper and toner")
        );
        assert_eq!(a.payee.as_deref(), Some("Kantoor Supplies BV"));
        assert_eq!(a.reference.as_deref(), Some("INV-2024-017"));
        assert_eq!(
            a.provider_ref.as_deref(),
            Some("mt940:NL91ABNA0417164300:2024-01-31:D:125.50:B4A31C0001")
        );
        assert!(a.parse_error.is_none());
        let b = &r.rows[1];
        assert_eq!(b.direction.as_deref(), Some("CREDIT"));
        assert_eq!(b.amount.as_deref(), Some("2500.00"));
        assert_eq!(
            b.description.as_deref(),
            Some("Refund of duplicate salary run January")
        );
        // NONREF is no reference; the bank's own is the fallback.
        assert_eq!(b.reference.as_deref(), Some("B4A31C0002"));
        assert!(r
            .assumptions
            .contains(&"balance_reconciled:statement1".to_string()));
        assert!(r.assumptions.contains(&"currency_default:EUR".to_string()));
        assert!(r.unmapped_fields.is_empty());
    }

    #[test]
    fn several_statements_and_the_swift_envelope_are_read() {
        let text = "{1:F01ABNANL2AXXXX0000000000}{2:I940ABNANL2AXXXXN}{4:\n\
:20:A\n:25:ACC1\n:28C:1/1\n:60F:C240101EUR10,\n:61:240102C5,NTRFREF1\n:62F:C240102EUR15,\n-}\n\
{1:F01ABNANL2AXXXX0000000000}{2:I940ABNANL2AXXXXN}{4:\n\
:20:B\n:25:ACC2\n:28C:2/1\n:60M:D240101USD20,00\n:61:240103D1,25NCHGREF2\n:64:C240103USD0,\n:62M:D240103USD21,25\n-}\n";
        let r = report(text);
        assert_eq!(r.rows.len(), 2);
        assert_eq!(r.rows[0].currency.as_deref(), Some("EUR"));
        assert_eq!(r.rows[0].amount.as_deref(), Some("5"));
        assert_eq!(r.rows[1].row_index, 2);
        assert_eq!(r.rows[1].currency.as_deref(), Some("USD"));
        assert_eq!(r.rows[1].raw["statement"]["account"], "ACC2");
        for note in [
            "balance_reconciled:statement1",
            "balance_reconciled:statement2",
            "statement2:fields_not_used:64",
            "currency_default:EUR",
            "currency_default:USD",
        ] {
            assert!(r.assumptions.contains(&note.to_string()), "{note}");
        }
        // No bank reference: no provider reference.
        assert!(r.rows.iter().all(|row| row.provider_ref.is_none()));
    }

    #[test]
    fn a_statement_that_does_not_tie_out_is_reported_and_kept() {
        let text = SIMPLE.replace(":62F:C240131EUR3374,50", ":62F:C240131EUR3400,00");
        let r = report(&text);
        assert_eq!(r.rows.len(), 2);
        assert!(r
            .assumptions
            .contains(&"balance_mismatch:statement1:expected:3400:computed:3374.5".to_string()));
    }

    #[test]
    fn reversals_flip_the_direction_and_are_listed() {
        let text = ":20:R\n:25:A\n:28C:1\n:60F:C240101EUR100,\n\
:61:240102RC40,NTRFX//K1\n:61:240102RD15,NTRFY//K2\n:62F:C240102EUR75,\n";
        let r = report(text);
        assert_eq!(r.rows[0].direction.as_deref(), Some("DEBIT"));
        assert_eq!(r.rows[1].direction.as_deref(), Some("CREDIT"));
        assert!(r.assumptions.contains(&"reversal:row1:RC".to_string()));
        assert!(r.assumptions.contains(&"reversal:row2:RD".to_string()));
        assert!(r
            .assumptions
            .contains(&"balance_reconciled:statement1".to_string()));
    }

    #[test]
    fn the_fixed_part_of_a_line_is_read_exactly() {
        let l = line61("2312300102DR1234,5NTRFOWNER REF//BANKREF").unwrap();
        assert_eq!(l.value_date, NaiveDate::from_ymd_opt(2023, 12, 30).unwrap());
        // The entry date is in the year nearest the value date.
        assert_eq!(l.booking_date, NaiveDate::from_ymd_opt(2024, 1, 2).unwrap());
        assert_eq!(l.mark, "D");
        assert_eq!(l.amount, "1234.5");
        assert_eq!(l.transaction_type.as_deref(), Some("NTRF"));
        assert_eq!(l.owner_reference.as_deref(), Some("OWNER REF"));
        assert_eq!(l.bank_reference.as_deref(), Some("BANKREF"));

        let l = line61("2401021231C0,01S103NONREF").unwrap();
        assert_eq!(
            l.booking_date,
            NaiveDate::from_ymd_opt(2023, 12, 31).unwrap()
        );
        assert_eq!(l.amount, "0.01");
        assert_eq!(l.transaction_type.as_deref(), Some("S103"));
        assert_eq!(l.owner_reference, None);
        assert_eq!(l.bank_reference, None);

        // 1999, not 2099.
        assert_eq!(
            line61("991231C1,NMSCX").unwrap().value_date,
            NaiveDate::from_ymd_opt(1999, 12, 31).unwrap()
        );
        for (bad, reason) in [
            ("", "value_date:mt940_date"),
            ("24013", "value_date:mt940_date"),
            ("241301C1,NMSCX", "value_date:mt940_date"),
            ("2401310230C1,NMSCX", "booking_date:mt940_entry_date"),
            ("240131X1,NMSCX", "direction:mt940_mark"),
            ("240131C,50NMSCX", "amount:mt940_amount"),
            ("240131CNMSCX", "amount:mt940_amount"),
            ("240131C1,2,3NMSCX", "amount:mt940_amount"),
            ("240131C1234567890123456,NMSCX", "amount:mt940_amount"),
            ("240131Cé", "amount:mt940_amount"),
        ] {
            assert_eq!(line61(bad), Err(reason), "{bad}");
        }
    }

    #[test]
    fn an_unreadable_line_is_a_malformed_row_not_a_refusal() {
        let text = ":20:M\n:25:A\n:28C:1\n:60F:C240101EUR100,\n\
:61:garbage here\n:86:still shown\n:61:240102C1,2345NMSCOK\n:61:240102C1,23456NMSCTOO FINE\n:62F:C240102EUR101,2345\n";
        let r = report(text);
        assert_eq!(r.rows.len(), 3);
        assert_eq!(
            r.rows[0].parse_error.as_deref(),
            Some("value_date:mt940_date")
        );
        assert_eq!(r.rows[0].raw["61"], "garbage here");
        assert_eq!(r.rows[0].raw["86"], "still shown");
        assert!(r.rows[0].amount.is_none() && r.rows[0].booking_date.is_none());
        assert!(r.rows[1].parse_error.is_none());
        // Five decimals are outside NUMERIC(28,4).
        assert_eq!(
            r.rows[2].parse_error.as_deref(),
            Some("amount:out_of_domain")
        );
        assert!(r.rows[2].amount.is_none());
        assert!(r
            .assumptions
            .contains(&"balance_unchecked:statement1:malformed_rows".to_string()));
    }

    #[test]
    fn numbered_and_code_word_information_is_read() {
        let numbered_info = info(&[
            "166?00SEPA-GUTSCHRIFT?109075/629?20EREF+RG-2024-0042?21SVWZ+Rechnung 2024-0042 vom"
                .to_string(),
            "?22 15.01.2024?30COBADEFFXXX?31DE89370400440532013000?32Muster".to_string(),
            "mann und Soehne GmbH?33Zweigstelle Koeln".to_string(),
        ]);
        assert_eq!(
            numbered_info.description.as_deref(),
            Some("EREF+RG-2024-0042 SVWZ+Rechnung 2024-0042 vom 15.01.2024")
        );
        assert_eq!(
            numbered_info.payee.as_deref(),
            Some("Mustermann und Soehne GmbH Zweigstelle Koeln")
        );
        // Only a booking text.
        assert_eq!(
            info(&["805?00ENTGELTABSCHLUSS".to_string()])
                .description
                .as_deref(),
            Some("ENTGELTABSCHLUSS")
        );

        let coded = info(&[
            "/CNTP/NL08INGB0000001234/INGBNL2A/ING Testrekening/AMSTERDAM/".to_string(),
            "/REMI/USTD//Rent February/EREF/NOTPROVIDED".to_string(),
        ]);
        assert_eq!(coded.description.as_deref(), Some("Rent February"));
        assert_eq!(coded.payee.as_deref(), Some("ING Testrekening"));
        assert_eq!(coded.reference, None);

        // Slashes inside free text do not start a field.
        let free = info(&["Payment 1/2 for order A/B".to_string()]);
        assert_eq!(
            free.description.as_deref(),
            Some("Payment 1/2 for order A/B")
        );
        assert_eq!(info(&[]), Info::default());
    }

    #[test]
    fn a_repeated_bank_reference_in_one_file_keeps_both_rows_apart() {
        let text = ":20:D\n:25:A\n:28C:1\n:60F:C240101EUR0,\n\
:61:240102C5,NTRFX//SAME\n:61:240102C5,NTRFX//SAME\n:62F:C240102EUR10,\n";
        let r = report(text);
        let a = r.rows[0].provider_ref.clone().unwrap();
        let b = r.rows[1].provider_ref.clone().unwrap();
        assert_ne!(a, b);
        assert_eq!(b, format!("{a}#2"));
    }

    #[test]
    fn files_that_are_not_statements_are_refused_by_name() {
        let refused = |text: &str| parse(text.as_bytes()).unwrap_err().reason().to_string();
        assert_eq!(refused(""), "mt940_no_statement");
        assert_eq!(refused("date,amount\n2024-01-01,5\n"), "mt940_no_statement");
        assert_eq!(
            refused(":25:A\n:20:X\n:60F:C240101EUR0,\n:62F:C240101EUR0,\n"),
            "mt940_statement_reference_missing"
        );
        assert_eq!(
            refused(":20:X\n:25:A\n:62F:C240101EUR0,\n"),
            "mt940_opening_balance_missing:statement1"
        );
        assert_eq!(
            refused(":20:X\n:25:A\n:60F:C240101EUR0,\n"),
            "mt940_closing_balance_missing:statement1"
        );
        assert_eq!(
            refused(":20:X\n:60F:Q240101EUR0,\n:62F:C240101EUR0,\n"),
            "mt940_opening_balance_invalid:statement1"
        );
        assert_eq!(
            refused(":20:X\n:60F:C240101EUR0,\n:62F:C240101EU0,\n"),
            "mt940_closing_balance_invalid:statement1"
        );
        assert_eq!(
            refused(":20:X\n:60F:C240101EUR0,\n:62F:C240101USD0,\n"),
            "mt940_balance_currencies_differ:statement1"
        );
    }

    #[test]
    fn unknown_tags_are_listed_and_latin1_is_declared() {
        let mut bytes =
            b":20:X\n:25:A\n:28C:1\n:60F:C240101EUR0,\n:61:240102C5,NTRFX\n:86:M".to_vec();
        bytes.push(0xFC); // ü in ISO-8859-1
        bytes.extend_from_slice(b"ller GmbH\n:99Z:whatever\n:62F:C240102EUR5,\n");
        let r = parse(&bytes).expect("parses");
        assert_eq!(r.rows[0].description.as_deref(), Some("Müller GmbH"));
        assert!(r
            .assumptions
            .contains(&"encoding_assumed:iso-8859-1".to_string()));
        assert_eq!(r.unmapped_fields, vec!["statement1:99Z".to_string()]);
    }

    #[test]
    fn the_fixture_file_parses() {
        let r = parse(include_bytes!(
            "../../../../tests/fixtures/banking/statement.mt940"
        ))
        .expect("fixture parses");
        assert_eq!(r.rows.len(), 6);
        assert!(r.rows.iter().all(|row| row.parse_error.is_none()));
        assert!(r
            .assumptions
            .contains(&"balance_reconciled:statement1".to_string()));
        assert!(r
            .assumptions
            .contains(&"balance_reconciled:statement2".to_string()));
    }
}
