//! `ofx` v1 — OFX 1.x SGML (also covers QFX, which is OFX SGML); `ofx`
//! v2 — OFX 2.x XML. Both adapters extract `<STMTTRN>` blocks and map
//! the OFX tag set to the normalized staged row under the OFX contract:
//! direction follows `TRNAMT`'s sign (money out is negative — the
//! adapter's declared rule), `TRNTYPE` classifies (a TRNTYPE whose
//! mapped direction contradicts the sign surfaces a `trntype_sign_
//! conflict` assumption — visible, never silently resolved).
//!
//! `DTPOSTED`/`DTAVAIL` normalize `YYYYMMDD[HHMMSS…]` → `YYYY-MM-DD`;
//! `FITID` is the provider ref (rows with it dedupe ACROSS files);
//! `NAME`→payee, `MEMO`→description, `CHECKNUM`/`REFNUM`→reference,
//! `CURDEF` is the statement-level currency default (recorded as an
//! assumption). Tags the adapter does not bind are listed in
//! `unmapped_fields`.

use chrono::NaiveDate;
use serde_json::json;

use super::super::error::BankingError;
use super::{ParseReport, ParsedRow};

/// OFX tags the adapter binds to normalized fields — everything else in
/// a block lands in `unmapped_fields` (visible, not dropped).
const BOUND_TAGS: &[&str] = &[
    "TRNTYPE", "DTPOSTED", "DTAVAIL", "TRNAMT", "FITID", "NAME", "MEMO", "CHECKNUM", "REFNUM",
];

/// TRNTYPE → declared direction, per the OFX taxonomy. Types absent
/// from the table (OTHER, etc.) still parse by `TRNAMT` sign — the
/// conflict/absence is surfaced as an assumption.
fn trntype_direction(trntype: &str) -> Option<&'static str> {
    match trntype {
        "CREDIT" | "DEP" | "DIRECTDEP" | "INT" | "DIV" => Some("CREDIT"),
        "DEBIT" | "FEE" | "SRVCHG" | "ATM" | "POS" | "XFER" | "CHECK" | "PAYMENT" | "CASH"
        | "DIRECTDEBIT" | "REPEATPMT" => Some("DEBIT"),
        _ => None,
    }
}

/// Case-insensitive tag finder — SGML tags may be unclosed: `<TAG>value`
/// where value ends at the next `<` or at end-of-block.
fn tag_value<'a>(block: &'a str, tag: &str) -> Option<&'a str> {
    let open = format!("<{tag}>");
    let idx = block
        .to_ascii_uppercase()
        .find(&open.to_ascii_uppercase())?;
    let rest = &block[idx + open.len()..];
    let end = rest.find('<').unwrap_or(rest.len());
    let v = rest[..end].trim();
    if v.is_empty() {
        return None;
    }
    Some(v)
}

/// Split a statement body into STMTTRN blocks. Terminator is the first
/// of `</STMTTRN>` (XML-closed), the next `<STMTTRN>`, or
/// `</BANKTRANLIST>` — covers SGML-unclosed and XML-closed forms.
fn stmt_blocks(text: &str) -> Vec<String> {
    let mut blocks = Vec::new();
    let upper = text.to_ascii_uppercase();
    let mut cur = 0usize;
    while let Some(rel) = upper[cur..].find("<STMTTRN>") {
        let start = cur + rel + "<STMTTRN>".len();
        let close_end = upper[start..]
            .find("</STMTTRN>")
            .map(|i| start + i)
            .unwrap_or(usize::MAX);
        let next_open = upper[start..]
            .find("<STMTTRN>")
            .map(|i| start + i)
            .unwrap_or(usize::MAX);
        let list_end = upper[start..]
            .find("</BANKTRANLIST>")
            .map(|i| start + i)
            .unwrap_or(usize::MAX);
        let end = close_end.min(next_open).min(list_end).min(text.len());
        blocks.push(text[start..end].to_string());
        cur = end;
    }
    blocks
}

/// The statement-level currency — `<CURDEF>USD` before the block list.
fn curdef(text: &str) -> Option<String> {
    tag_value(text, "CURDEF").map(|s| s.to_ascii_uppercase())
}

/// OFX datetime → ISO date: take the leading `YYYYMMDD` (optionally
/// followed by HHMMSS[.fff][tz]); anything shorter is malformed.
fn ofx_date(raw: &str) -> Result<String, String> {
    let t = raw.trim();
    if t.len() < 8 {
        return Err("ofx_date_short".to_string());
    }
    // Char-counted take — byte slicing panics when a multibyte character
    // crosses the eighth byte.
    let ymd: String = t.chars().take(8).collect();
    if ymd.len() != 8 || !ymd.bytes().all(|b| b.is_ascii_digit()) {
        return Err("ofx_date_parse".to_string());
    }
    NaiveDate::parse_from_str(&ymd, "%Y%m%d")
        .map(|d| d.format("%Y-%m-%d").to_string())
        .map_err(|_| "ofx_date_parse".to_string())
}

/// OFX amount: `-40.00` → (`40.00`, DEBIT). Decimal separator is always
/// `.` per the OFX spec; thousands separators are not part of it.
fn ofx_amount(raw: &str) -> Result<(String, &'static str), String> {
    let s = raw.trim();
    if s.is_empty() {
        return Err("ofx_amount_empty".to_string());
    }
    let (abs, debit) = match s.strip_prefix('-') {
        Some(t) => (t.to_string(), "DEBIT"),
        None => (s.to_string(), "CREDIT"),
    };
    let abs = abs.trim_start_matches('+').to_string();
    if abs.is_empty() {
        return Err("ofx_amount_empty".to_string());
    }
    Ok((abs, debit))
}

/// Every tag present in a block, for `unmapped_fields` + the raw dump.
fn block_tags(block: &str) -> Vec<(String, String)> {
    let mut out = Vec::new();
    let mut cur = 0usize;
    while cur < block.len() {
        let Some(rel) = block[cur..].find('<') else {
            break;
        };
        let start = cur + rel;
        let Some(rel_close) = block[start..].find('>') else {
            break;
        };
        let tag = &block[start + 1..start + rel_close];
        let tag = tag.trim_start_matches('/');
        if tag.is_empty() || tag.contains(' ') {
            cur = start + rel_close + 1;
            continue;
        }
        cur = start + rel_close + 1;
        if let Some(v) = tag_value(&block[start..], tag) {
            out.push((tag.to_string(), v.to_string()));
        }
    }
    out
}

fn decode(content: &[u8]) -> Result<String, BankingError> {
    String::from_utf8(content.to_vec()).map_err(|_| BankingError::forbidden("content_not_utf8"))
}

fn parse_blocks(text: &str, xml_mode: bool) -> ParseReport {
    let mut assumptions = Vec::new();
    let mut unmapped_fields = Vec::new();
    let mut rows = Vec::new();

    if let Some(cur) = curdef(text) {
        assumptions.push(format!("currency_default:{cur}"));
    }
    let currency_default = curdef(text);

    for (i, block) in stmt_blocks(text).iter().enumerate() {
        let row_index = (i + 1) as i64;
        let mut row = ParsedRow::empty(row_index);
        let mut errors: Vec<String> = Vec::new();
        let mut tags = Vec::new();
        let mut unmapped = Vec::new();
        for (tag, v) in block_tags(block) {
            if !BOUND_TAGS.contains(&tag.as_str()) {
                unmapped.push(tag.clone());
            }
            tags.push((tag, v));
        }
        row.raw = json!({"block": block, "tags": tags.iter().map(|(t, v)| json!({t: v})).collect::<Vec<_>>()});

        row.provider_ref = tag_value(block, "FITID").map(|s| s.to_string());
        match tag_value(block, "DTPOSTED").map(ofx_date) {
            Some(Ok(d)) => row.booking_date = Some(d),
            Some(Err(e)) => errors.push(format!("booking_date:{e}")),
            None => errors.push("booking_date:missing".to_string()),
        }
        if let Some(v) = tag_value(block, "DTAVAIL") {
            match ofx_date(v) {
                Ok(d) => row.value_date = Some(d),
                Err(e) => errors.push(format!("value_date:{e}")),
            }
        } else {
            row.value_date = row.booking_date.clone();
        }
        match tag_value(block, "TRNAMT").map(ofx_amount) {
            Some(Ok((abs, dir))) => {
                row.amount = Some(abs);
                row.direction = Some(dir.to_string());
                if let Some(tt) = tag_value(block, "TRNTYPE") {
                    match trntype_direction(tt) {
                        Some(mapped) if mapped != dir => {
                            assumptions.push(format!("trntype_sign_conflict:{tt}:{dir}"))
                        }
                        None => assumptions.push(format!("trntype_unmapped:{tt}")),
                        _ => {}
                    }
                }
            }
            Some(Err(e)) => errors.push(format!("amount:{e}")),
            None => errors.push("amount:missing".to_string()),
        }
        row.currency = currency_default.clone();
        if row.currency.is_none() {
            errors.push("currency:missing".to_string());
        } else if let Some(c) = &row.currency {
            if crate::finance::context::CurrencyCode::parse(c).is_err() {
                errors.push("currency:invalid".to_string());
                row.currency = None;
            }
        }
        if let (Some(amount), Some(cur)) = (row.amount.as_deref(), row.currency.as_deref()) {
            let ok = crate::finance::context::CurrencyCode::parse(cur)
                .ok()
                .map(|code| crate::finance::context::Money::parse(amount, code).is_ok())
                .unwrap_or(false);
            if !ok {
                errors.push("amount:out_of_domain".to_string());
                row.amount = None;
            }
        }

        row.payee = tag_value(block, "NAME").map(|s| s.to_string());
        row.description = tag_value(block, "MEMO").map(|s| s.to_string());
        row.reference = tag_value(block, "CHECKNUM")
            .or_else(|| tag_value(block, "REFNUM"))
            .map(|s| s.to_string());
        for u in unmapped {
            unmapped_fields.push(format!("row{row_index}:{u}"));
        }
        if xml_mode {
            // XML variant sanity: every <STMTTRN> should be closed.
            if !block.is_empty() && !text.contains("</STMTTRN>") {
                assumptions.push("xml_unclosed_stmttrn".to_string());
            }
        }
        if errors.is_empty() {
            rows.push(row);
        } else {
            row.parse_error = Some(errors.join(","));
            rows.push(row);
        }
    }

    ParseReport {
        rows,
        assumptions,
        unmapped_fields,
    }
}

/// `ofx` v1 — OFX SGML (covers QFX).
pub fn parse_sgml(content: &[u8]) -> Result<ParseReport, BankingError> {
    let text = decode(content)?;
    Ok(parse_blocks(&text, false))
}

/// `ofx` v2 — OFX 2.x XML.
pub fn parse_xml(content: &[u8]) -> Result<ParseReport, BankingError> {
    let text = decode(content)?;
    Ok(parse_blocks(&text, true))
}
