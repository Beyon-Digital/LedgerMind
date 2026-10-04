//! Explicit mapping templates — §12.1 "each parser declares its
//! column/field mapping EXPLICITLY (no guessing)". A CSV import carries
//! a caller-declared `CsvMapping`: encoding, delimiter, header presence,
//! date format, decimal/thousands separators, the column names each
//! normalized field binds to, the amount convention (signed single
//! column vs split debit/credit pair), and the sign rule — a negative
//! amount is DEBIT only when `negative_is_debit` is declared true, never
//! inferred from a column label.
//!
//! `parse` validates the whole template up front: an import whose
//! mapping is incomplete or inconsistent is rejected at stage — the
//! caller fixes the declaration rather than the parser guessing.

use super::error::BankingError;
use super::types::{MAX_KEY_LEN, MAX_MAPPING_BYTES};

/// Signed single-amount column vs split debit/credit pair.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AmountMode {
    /// One `amount` column; `sign_rule` resolves direction.
    Signed,
    /// Separate `debit`/`credit` columns; direction = which is populated.
    Split,
}

/// The declared sign convention for `AmountMode::Signed`.
#[derive(Debug, Clone, Copy)]
pub struct SignRule {
    /// `true`: negative amount → DEBIT (the OFX convention, and most
    /// bank exports). `false`: negative → CREDIT. Always caller-declared.
    pub negative_is_debit: bool,
}

/// Column bindings by header name (or 1-based ordinal string when the
/// file carries no header). Every field is explicit — `None` means "the
/// file does not carry this field", never "guess a column".
#[derive(Debug, Clone, Default)]
pub struct CsvColumns {
    pub booking_date: Option<String>,
    pub value_date: Option<String>,
    /// `AmountMode::Signed` source column.
    pub amount: Option<String>,
    /// `AmountMode::Split` pair.
    pub debit: Option<String>,
    pub credit: Option<String>,
    pub currency: Option<String>,
    pub description: Option<String>,
    pub payee: Option<String>,
    pub reference: Option<String>,
    pub provider_ref: Option<String>,
}

/// The validated CSV mapping template.
#[derive(Debug, Clone)]
pub struct CsvMapping {
    pub encoding: String,
    pub delimiter: char,
    pub has_header: bool,
    /// `chrono::NaiveDate::parse_from_str` format string, e.g. `%Y-%m-%d`.
    pub date_format: String,
    pub value_date_format: String,
    pub decimal_separator: char,
    pub thousands_separator: Option<char>,
    pub columns: CsvColumns,
    pub amount_mode: AmountMode,
    pub sign_rule: Option<SignRule>,
    /// Currency when the file carries none (still explicit).
    pub currency_default: Option<String>,
    /// Declared source timezone for date interpretation — recorded as an
    /// assumption (dates are stored timezone-free per the date contract).
    pub timezone: String,
}

fn bounded_str<'a>(v: &'a serde_json::Value, field: &str) -> Result<&'a str, BankingError> {
    v.as_str()
        .filter(|s| !s.is_empty() && s.len() <= MAX_KEY_LEN)
        .ok_or_else(|| BankingError::forbidden(format!("mapping.{field}_invalid")))
}

fn opt_bounded_str(v: &serde_json::Value, field: &str) -> Result<Option<String>, BankingError> {
    match v {
        serde_json::Value::Null => Ok(None),
        other => Ok(Some(bounded_str(other, field)?.to_string())),
    }
}

fn bounded_char(v: &serde_json::Value, field: &str) -> Result<char, BankingError> {
    let s = bounded_str(v, field)?;
    let mut it = s.chars();
    let c = it
        .next()
        .ok_or_else(|| BankingError::forbidden(format!("mapping.{field}_invalid")))?;
    if it.next().is_some() {
        return Err(BankingError::forbidden(format!("mapping.{field}_invalid")));
    }
    Ok(c)
}

fn col(map: &serde_json::Value, field: &str) -> Result<Option<String>, BankingError> {
    opt_bounded_str(&map[field], &format!("columns.{field}"))
}

/// Parse + validate the caller's CSV mapping template. Every failure is
/// a `FORBIDDEN` caller error with a `mapping.*` reason token — the
/// stage command records the denial rather than guessing.
pub fn parse(mapping: &serde_json::Value) -> Result<CsvMapping, BankingError> {
    if mapping.to_string().len() > MAX_MAPPING_BYTES {
        return Err(BankingError::forbidden("mapping.too_large"));
    }
    if !mapping.is_object() {
        return Err(BankingError::forbidden("mapping.not_object"));
    }

    let encoding = bounded_str(&mapping["encoding"], "encoding")?.to_string();
    if !encoding.eq_ignore_ascii_case("utf-8") {
        return Err(BankingError::forbidden("mapping.encoding_unsupported"));
    }
    let delimiter = bounded_char(&mapping["delimiter"], "delimiter")?;
    let has_header = mapping["has_header"]
        .as_bool()
        .ok_or_else(|| BankingError::forbidden("mapping.has_header_invalid"))?;
    let date_format = bounded_str(&mapping["date_format"], "date_format")?.to_string();
    let value_date_format =
        match opt_bounded_str(&mapping["value_date_format"], "value_date_format")? {
            Some(f) => f,
            None => date_format.clone(),
        };
    let decimal_separator = bounded_char(&mapping["decimal_separator"], "decimal_separator")?;
    let thousands_separator = match &mapping["thousands_separator"] {
        serde_json::Value::Null => None,
        other => Some(bounded_char(other, "thousands_separator")?),
    };
    // The two separators must differ for ANY character — sharing one
    // makes digit positions unparseable (`1,23` → 123 when ',' is both).
    if thousands_separator == Some(decimal_separator) {
        return Err(BankingError::forbidden("mapping.separator_conflict"));
    }

    let columns_map = &mapping["columns"];
    if !columns_map.is_object() {
        return Err(BankingError::forbidden("mapping.columns_required"));
    }
    let columns = CsvColumns {
        booking_date: col(columns_map, "booking_date")?,
        value_date: col(columns_map, "value_date")?,
        amount: col(columns_map, "amount")?,
        debit: col(columns_map, "debit")?,
        credit: col(columns_map, "credit")?,
        currency: col(columns_map, "currency")?,
        description: col(columns_map, "description")?,
        payee: col(columns_map, "payee")?,
        reference: col(columns_map, "reference")?,
        provider_ref: col(columns_map, "provider_ref")?,
    };

    let amount_mode = match bounded_str(&mapping["amount_mode"], "amount_mode")? {
        "SIGNED" => AmountMode::Signed,
        "SPLIT" => AmountMode::Split,
        _ => return Err(BankingError::forbidden("mapping.amount_mode_invalid")),
    };

    // The amount convention is fully declared — no inference:
    //   SIGNED needs `amount` + `sign_rule.negative_is_debit`;
    //   SPLIT needs both `debit` and `credit` columns.
    match amount_mode {
        AmountMode::Signed => {
            if columns.amount.is_none() {
                return Err(BankingError::forbidden("mapping.amount_column_required"));
            }
        }
        AmountMode::Split => {
            if columns.debit.is_none() || columns.credit.is_none() {
                return Err(BankingError::forbidden("mapping.split_columns_required"));
            }
        }
    }
    let sign_rule = match amount_mode {
        AmountMode::Signed => {
            let b = mapping["sign_rule"]["negative_is_debit"]
                .as_bool()
                .ok_or_else(|| BankingError::forbidden("mapping.sign_rule_required"))?;
            Some(SignRule {
                negative_is_debit: b,
            })
        }
        AmountMode::Split => None,
    };
    if columns.booking_date.is_none() {
        return Err(BankingError::forbidden("mapping.booking_date_required"));
    }
    let currency_default = opt_bounded_str(&mapping["currency_default"], "currency_default")?;
    if columns.currency.is_none() && currency_default.is_none() {
        return Err(BankingError::forbidden("mapping.currency_source_required"));
    }
    let timezone = match opt_bounded_str(&mapping["timezone"], "timezone")? {
        Some(t) => t,
        None => "UTC".to_string(),
    };

    Ok(CsvMapping {
        encoding,
        delimiter,
        has_header,
        date_format,
        value_date_format,
        decimal_separator,
        thousands_separator,
        columns,
        amount_mode,
        sign_rule,
        currency_default,
        timezone,
    })
}
