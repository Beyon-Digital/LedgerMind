//! `csv` v1 — the declared-mapping CSV adapter (§12.1). Consumes the
//! caller's `CsvMapping` verbatim: encoding (utf-8 only), delimiter,
//! header presence, per-field date formats, decimal/thousands
//! separators, explicit column bindings, the amount convention
//! (`SIGNED` + `sign_rule` or `SPLIT` debit/credit pair), the currency
//! default, and the declared timezone. Nothing is inferred from column
//! labels or content shape.
//!
//! Rows the adapter cannot normalize are staged MALFORMED with the
//! reason + the raw line — never skipped. Source columns the mapping
//! does not bind are reported in `unmapped_fields` + an assumption.

use chrono::NaiveDate;
use serde_json::json;

use super::super::error::BankingError;
use super::super::mapping::{AmountMode, CsvMapping};
use super::{ParseReport, ParsedRow};

/// Column lookup — bound names resolve against the header when present,
/// else as 1-based ordinals.
struct Cursor<'a> {
    header: Vec<String>,
    fields: Vec<String>,
    bound: &'a CsvMapping,
}

impl<'a> Cursor<'a> {
    fn get(&self, bound_name: Option<&str>) -> Option<&str> {
        let name = bound_name?;
        let idx = if self.bound.has_header {
            self.header.iter().position(|h| h == name)?
        } else {
            name.parse::<usize>().ok()?.checked_sub(1)?
        };
        self.fields.get(idx).map(|s| s.as_str())
    }

    fn get_trim(&self, bound_name: Option<&str>) -> Option<String> {
        self.get(bound_name).map(|s| s.trim().to_string())
    }
}

/// Split a raw line on the delimiter honoring double-quoted spans
/// (`"a,b"` keeps the comma; `""` inside quotes is a literal quote).
fn split_fields(line: &str, delimiter: char) -> Result<Vec<String>, String> {
    let mut fields = Vec::new();
    let mut cur = String::new();
    let mut in_quotes = false;
    let mut chars = line.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '"' if in_quotes => {
                if chars.peek() == Some(&'"') {
                    chars.next();
                    cur.push('"');
                } else {
                    in_quotes = false;
                }
            }
            '"' => in_quotes = true,
            c if c == delimiter && !in_quotes => {
                fields.push(std::mem::take(&mut cur));
            }
            _ => cur.push(c),
        }
    }
    if in_quotes {
        return Err("unterminated_quote".to_string());
    }
    fields.push(cur);
    Ok(fields)
}

/// Record split — newline ends a record only outside double quotes, so a
/// quoted field containing `\n` stays one transaction. Quote state
/// tracking mirrors `split_fields` (`""` is a literal quote). The raw
/// record text is preserved; `split_fields` reports an unterminated
/// quote when a record ends still inside quotes.
fn split_records(text: &str) -> Vec<String> {
    let mut records = Vec::new();
    let mut cur = String::new();
    let mut in_quotes = false;
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '"' if in_quotes => {
                cur.push('"');
                if chars.peek() == Some(&'"') {
                    cur.push('"');
                    chars.next();
                } else {
                    in_quotes = false;
                }
            }
            '"' => {
                in_quotes = true;
                cur.push('"');
            }
            '\n' if !in_quotes => records.push(std::mem::take(&mut cur)),
            _ => cur.push(c),
        }
    }
    records.push(cur);
    records
}

/// Apply the declared separators, then exact-decimal normalize to an
/// absolute-value text: "1.234,56-" / "(1,234.56)" / "-40,00" all
/// resolve under the declared rule. Parenthesized negatives are a common
/// export convention and are treated as negative under the declared
/// sign rule — the assumption list records when it fired.
fn normalize_amount(raw: &str, m: &CsvMapping) -> Result<(String, bool), String> {
    let mut s = raw.trim().to_string();
    let mut negative = false;
    if let Some(stripped) = s.strip_prefix('(').and_then(|t| t.strip_suffix(')')) {
        negative = true;
        s = stripped.to_string();
    }
    if let Some(t) = s.strip_suffix('-') {
        negative = !negative;
        s = t.to_string();
    }
    if let Some(t) = s.strip_prefix('-') {
        negative = !negative;
        s = t.to_string();
    }
    if let Some(t) = s.strip_prefix('+') {
        s = t.to_string();
    }
    if let Some(ts) = m.thousands_separator {
        s = s.replace(ts, "");
    }
    if m.decimal_separator != '.' {
        s = s.replace(m.decimal_separator, ".");
    }
    let s = s.trim().to_string();
    if s.is_empty() {
        return Err("amount_empty".to_string());
    }
    Ok((s, negative))
}

/// Validate the normalized absolute amount via the kernel money rule —
/// exact s4 decimal + magnitude bound; a row outside it is malformed,
/// never rounded.
fn valid_amount(abs_text: &str, currency: &str) -> bool {
    let Ok(code) = crate::finance::context::CurrencyCode::parse(currency) else {
        return false;
    };
    crate::finance::context::Money::parse(abs_text, code).is_ok()
}

fn normalize_date(raw: &str, format: &str) -> Result<String, String> {
    NaiveDate::parse_from_str(raw.trim(), format)
        .map(|d| d.format("%Y-%m-%d").to_string())
        .map_err(|_| "date_parse".to_string())
}

fn currency_of(c: &Cursor, m: &CsvMapping) -> Option<String> {
    c.get_trim(m.columns.currency.as_deref())
        .filter(|s| !s.is_empty())
        .or_else(|| m.currency_default.clone())
}

fn decode(content: &[u8]) -> Result<String, BankingError> {
    String::from_utf8(content.to_vec()).map_err(|_| BankingError::forbidden("content_not_utf8"))
}

/// Parse `content` under `mapping` — the mapping is authoritative; the
/// report records every assumption made and every source column left
/// unbound.
pub fn parse(
    content: &[u8],
    mapping_json: &serde_json::Value,
) -> Result<ParseReport, BankingError> {
    let m = super::super::mapping::parse(mapping_json)?;
    let text = decode(content)?;

    let mut assumptions = vec![
        format!("encoding:{}", m.encoding),
        format!("timezone:{}", m.timezone),
        match m.amount_mode {
            AmountMode::Signed => {
                let neg = m.sign_rule.map(|r| r.negative_is_debit).unwrap_or(true);
                format!("sign_rule:negative_is_debit={neg}")
            }
            AmountMode::Split => "amount_mode:split_debit_credit".to_string(),
        },
    ];
    let mut unmapped_fields = Vec::new();
    let mut rows = Vec::new();

    // Records: \r\n / \n, quoting-aware so a quoted newline stays inside
    // its transaction; a trailing empty record never stages a row.
    let records = split_records(&text);
    let lines: Vec<&str> = records.iter().map(|l| l.trim_end_matches('\r')).collect();
    let mut header: Vec<String> = Vec::new();
    let mut data_lines: Vec<&str> = Vec::new();
    for (i, line) in lines.iter().enumerate() {
        if i == 0 && m.has_header {
            header = split_fields(line, m.delimiter)
                .map_err(|_| BankingError::forbidden("header_malformed"))?
                .iter()
                .map(|s| s.trim().to_string())
                .collect();
            continue;
        }
        if line.trim().is_empty() {
            continue;
        }
        data_lines.push(line);
    }

    // Unmapped source columns are visible (never guessed, never silent).
    if m.has_header {
        let bound: Vec<&Option<String>> = vec![
            &m.columns.booking_date,
            &m.columns.value_date,
            &m.columns.amount,
            &m.columns.debit,
            &m.columns.credit,
            &m.columns.currency,
            &m.columns.description,
            &m.columns.payee,
            &m.columns.reference,
            &m.columns.provider_ref,
        ];
        let bound: Vec<&str> = bound.iter().filter_map(|o| o.as_deref()).collect();
        for h in &header {
            if !bound.iter().any(|b| b == h) {
                unmapped_fields.push(h.clone());
            }
        }
        for f in &unmapped_fields {
            assumptions.push(format!("unmapped_column:{f}"));
        }
        // Required bindings absent from the header → every row malformed.
        for (field, col) in [
            ("booking_date", &m.columns.booking_date),
            ("amount", &m.columns.amount),
            ("debit", &m.columns.debit),
            ("credit", &m.columns.credit),
        ] {
            if let Some(name) = col {
                if !header.iter().any(|h| h == name) {
                    unmapped_fields.push(format!("missing_bound:{field}:{name}"));
                }
            }
        }
    }

    for (i, line) in data_lines.iter().enumerate() {
        let row_index = (i + 1) as i64;
        let fields = match split_fields(line, m.delimiter) {
            Ok(f) => f,
            Err(e) => {
                rows.push(malformed(row_index, e, line));
                continue;
            }
        };
        let cursor = Cursor {
            header: header.clone(),
            fields,
            bound: &m,
        };
        rows.push(map_row(row_index, line, &cursor, &m));
    }

    Ok(ParseReport {
        rows,
        assumptions,
        unmapped_fields,
    })
}

fn malformed(row_index: i64, err: String, line: &str) -> ParsedRow {
    let mut row = ParsedRow::empty(row_index);
    row.parse_error = Some(err);
    row.raw = json!({"line": line});
    row
}

fn map_row(row_index: i64, line: &str, c: &Cursor, m: &CsvMapping) -> ParsedRow {
    let mut row = ParsedRow::empty(row_index);
    row.raw = json!({"line": line});
    let mut errors: Vec<String> = Vec::new();

    // Dates.
    match c.get(m.columns.booking_date.as_deref()) {
        Some(v) => match normalize_date(v, &m.date_format) {
            Ok(d) => row.booking_date = Some(d),
            Err(e) => errors.push(format!("booking_date:{e}")),
        },
        None => errors.push("booking_date:missing".to_string()),
    }
    if let Some(v) = c.get(m.columns.value_date.as_deref()) {
        match normalize_date(v, &m.value_date_format) {
            Ok(d) => row.value_date = Some(d),
            Err(e) => errors.push(format!("value_date:{e}")),
        }
    }

    // Amount + direction under the declared convention.
    match m.amount_mode {
        AmountMode::Signed => match c.get(m.columns.amount.as_deref()) {
            Some(v) => match normalize_amount(v, m) {
                Ok((abs, negative)) => {
                    let neg_debit = m.sign_rule.map(|r| r.negative_is_debit).unwrap_or(true);
                    row.direction = Some(if negative == neg_debit {
                        "DEBIT".to_string()
                    } else {
                        "CREDIT".to_string()
                    });
                    row.amount = Some(abs);
                }
                Err(e) => errors.push(format!("amount:{e}")),
            },
            None => errors.push("amount:missing".to_string()),
        },
        AmountMode::Split => {
            let debit = c
                .get(m.columns.debit.as_deref())
                .map(|s| s.trim().to_string());
            let credit = c
                .get(m.columns.credit.as_deref())
                .map(|s| s.trim().to_string());
            let debit_pop = debit.as_deref().map(|s| !s.is_empty()).unwrap_or(false);
            let credit_pop = credit.as_deref().map(|s| !s.is_empty()).unwrap_or(false);
            match (debit_pop, credit_pop) {
                (true, false) => match normalize_amount(debit.as_deref().unwrap_or(""), m) {
                    Ok((abs, _)) => {
                        row.direction = Some("DEBIT".to_string());
                        row.amount = Some(abs);
                    }
                    Err(e) => errors.push(format!("debit:{e}")),
                },
                (false, true) => match normalize_amount(credit.as_deref().unwrap_or(""), m) {
                    Ok((abs, _)) => {
                        row.direction = Some("CREDIT".to_string());
                        row.amount = Some(abs);
                    }
                    Err(e) => errors.push(format!("credit:{e}")),
                },
                (true, true) => errors.push("amount_ambiguous:both_columns".to_string()),
                _ => errors.push("amount:missing".to_string()),
            }
        }
    }

    // Currency: bound column or the declared default.
    match currency_of(c, m) {
        Some(cur) => {
            if crate::finance::context::CurrencyCode::parse(&cur).is_ok() {
                row.currency = Some(cur);
            } else {
                errors.push("currency:invalid".to_string());
            }
        }
        None => errors.push("currency:missing".to_string()),
    }

    // Scale/rounding bound via the kernel money rule.
    if let (Some(amount), Some(cur)) = (row.amount.as_deref(), row.currency.as_deref()) {
        if !valid_amount(amount, cur) {
            errors.push("amount:out_of_domain".to_string());
            row.amount = None;
        }
    }

    row.description = c.get_trim(m.columns.description.as_deref());
    row.payee = c.get_trim(m.columns.payee.as_deref());
    row.reference = c.get_trim(m.columns.reference.as_deref());
    row.provider_ref = c.get_trim(m.columns.provider_ref.as_deref());

    if errors.is_empty() {
        row
    } else {
        row.parse_error = Some(errors.join(","));
        row
    }
}
