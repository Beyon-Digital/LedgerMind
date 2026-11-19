//! Pure validation for party data (roadmap Phase 4, spec party-item-data
//! requirements 2.1 to 2.4): tax identity normalization and checksums, the
//! GST state derived from a GSTIN, address-state mismatch and missing-GSTIN
//! warnings, and the credit-limit and currency checks. No I/O, so every rule
//! here has a plain unit or property test.
//!
//! `valid_gstin` (shape, state code and base-36 check digit) lives in the tax
//! module; this module only calls it.

use rust_decimal::Decimal;
use std::str::FromStr;

use crate::tax::gst::valid_gstin;

/// India's GST state and union-territory codes (the first two digits of a
/// GSTIN). `25` is Daman and Diu, merged into `26` in 2020 but still accepted by
/// the GSTIN checksum.
pub const GST_STATES: &[(&str, &str)] = &[
    ("01", "Jammu and Kashmir"),
    ("02", "Himachal Pradesh"),
    ("03", "Punjab"),
    ("04", "Chandigarh"),
    ("05", "Uttarakhand"),
    ("06", "Haryana"),
    ("07", "Delhi"),
    ("08", "Rajasthan"),
    ("09", "Uttar Pradesh"),
    ("10", "Bihar"),
    ("11", "Sikkim"),
    ("12", "Arunachal Pradesh"),
    ("13", "Nagaland"),
    ("14", "Manipur"),
    ("15", "Mizoram"),
    ("16", "Tripura"),
    ("17", "Meghalaya"),
    ("18", "Assam"),
    ("19", "West Bengal"),
    ("20", "Jharkhand"),
    ("21", "Odisha"),
    ("22", "Chhattisgarh"),
    ("23", "Madhya Pradesh"),
    ("24", "Gujarat"),
    ("25", "Daman and Diu"),
    ("26", "Dadra and Nagar Haveli and Daman and Diu"),
    ("27", "Maharashtra"),
    ("28", "Andhra Pradesh (before 2014)"),
    ("29", "Karnataka"),
    ("30", "Goa"),
    ("31", "Lakshadweep"),
    ("32", "Kerala"),
    ("33", "Tamil Nadu"),
    ("34", "Puducherry"),
    ("35", "Andaman and Nicobar Islands"),
    ("36", "Telangana"),
    ("37", "Andhra Pradesh"),
    ("38", "Ladakh"),
    ("97", "Other Territory"),
    ("99", "Centre Jurisdiction"),
];

/// Two-letter postal abbreviations people type in a region field, mapped to
/// the state code. Several map to the same code.
const STATE_ABBREVIATIONS: &[(&str, &str)] = &[
    ("jk", "01"),
    ("hp", "02"),
    ("pb", "03"),
    ("ch", "04"),
    ("uk", "05"),
    ("ut", "05"),
    ("hr", "06"),
    ("dl", "07"),
    ("rj", "08"),
    ("up", "09"),
    ("br", "10"),
    ("sk", "11"),
    ("ar", "12"),
    ("nl", "13"),
    ("mn", "14"),
    ("mz", "15"),
    ("tr", "16"),
    ("ml", "17"),
    ("as", "18"),
    ("wb", "19"),
    ("jh", "20"),
    ("od", "21"),
    ("or", "21"),
    ("cg", "22"),
    ("mp", "23"),
    ("gj", "24"),
    ("dd", "26"),
    ("dn", "26"),
    ("mh", "27"),
    ("ka", "29"),
    ("ga", "30"),
    ("ld", "31"),
    ("kl", "32"),
    ("tn", "33"),
    ("py", "34"),
    ("an", "35"),
    ("ts", "36"),
    ("tg", "36"),
    ("ap", "37"),
    ("la", "38"),
];

/// Older or alternate spellings of a state name.
const STATE_ALIASES: &[(&str, &str)] = &[
    ("orissa", "21"),
    ("uttaranchal", "05"),
    ("pondicherry", "34"),
    ("nct of delhi", "07"),
    ("new delhi", "07"),
    ("jammu kashmir", "01"),
    ("andaman nicobar islands", "35"),
    ("dadra and nagar haveli", "26"),
    ("daman and diu", "26"),
];

/// Lower-case letters and digits only, `&` read as "and", other characters
/// collapsed to single spaces. The comparison form for state names.
pub fn fold_name(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut gap = true;
    for ch in s.chars() {
        if ch.is_ascii_alphanumeric() {
            out.push(ch.to_ascii_lowercase());
            gap = false;
        } else if ch == '&' {
            if !gap {
                out.push(' ');
            }
            out.push_str("and ");
            gap = true;
        } else if !gap {
            out.push(' ');
            gap = true;
        }
    }
    out.trim().to_string()
}

/// The state name for a two-digit GST state code.
pub fn state_name(code: &str) -> Option<&'static str> {
    GST_STATES
        .iter()
        .find(|(c, _)| *c == code)
        .map(|(_, name)| *name)
}

/// The state code a region text names: a full state name, a known alias or a
/// two-letter abbreviation. `None` when the text is not a recognised state, so
/// a free-text region never causes a false mismatch.
pub fn state_code_for_region(region: &str) -> Option<&'static str> {
    let folded = fold_name(region);
    if folded.is_empty() {
        return None;
    }
    if let Some((code, _)) = GST_STATES
        .iter()
        .find(|(_, name)| fold_name(name) == folded)
    {
        return Some(code);
    }
    if let Some((_, code)) = STATE_ALIASES.iter().find(|(alias, _)| *alias == folded) {
        return Some(code);
    }
    // "27" and "27 - Maharashtra" are common in a region field. A leading two
    // digit number counts only when the rest, if any, names that same state, so
    // a street number never reads as a state.
    let mut parts = folded.splitn(2, ' ');
    if let Some(first) = parts.next() {
        if first.len() == 2 && first.bytes().all(|b| b.is_ascii_digit()) {
            let code = GST_STATES.iter().find(|(c, _)| *c == first)?.0;
            return match parts.next() {
                None => Some(code),
                Some(rest) => state_code_for_region(rest).filter(|c| *c == code),
            };
        }
    }
    if folded.len() == 2 {
        return STATE_ABBREVIATIONS
            .iter()
            .find(|(abbr, _)| *abbr == folded)
            .map(|(_, code)| *code);
    }
    None
}

/// Trimmed, upper-cased, with every run of whitespace removed.
pub fn normalize_identity_value(value: &str) -> String {
    value
        .chars()
        .filter(|c| !c.is_whitespace())
        .flat_map(char::to_uppercase)
        .collect()
}

/// The upper-case form stored for a type, so `gstin` and `GSTIN` are one key.
pub fn normalize_identity_type(identity_type: &str) -> String {
    identity_type.trim().to_ascii_uppercase()
}

fn is_pan(s: &str) -> bool {
    let b = s.as_bytes();
    b.len() == 10
        && b[..5].iter().all(u8::is_ascii_uppercase)
        && b[5..9].iter().all(u8::is_ascii_digit)
        && b[9].is_ascii_uppercase()
        // The fourth character is the holder type: person, company, firm,
        // trust, association, HUF, local authority, body of individuals,
        // artificial juridical person, government.
        && b"ABCFGHLJPTK".contains(&b[3])
}

fn is_tan(s: &str) -> bool {
    let b = s.as_bytes();
    b.len() == 10
        && b[..4].iter().all(u8::is_ascii_uppercase)
        && b[4..9].iter().all(u8::is_ascii_digit)
        && b[9].is_ascii_uppercase()
}

fn is_cin(s: &str) -> bool {
    let b = s.as_bytes();
    b.len() == 21
        && (b[0] == b'L' || b[0] == b'U')
        && b[1..6].iter().all(u8::is_ascii_digit)
        && b[6..8].iter().all(u8::is_ascii_uppercase)
        && b[8..12].iter().all(u8::is_ascii_digit)
        && b[12..15].iter().all(u8::is_ascii_uppercase)
        && b[15..21].iter().all(u8::is_ascii_digit)
}

/// Generic shape for identity types that have no checksum here (VAT, EIN, TIN,
/// registration numbers): 2 to 63 characters of letters, digits and `. - /`,
/// starting with a letter or digit.
fn is_generic_identity(s: &str) -> bool {
    let b = s.as_bytes();
    (2..=63).contains(&b.len())
        && b[0].is_ascii_alphanumeric()
        && b.iter()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'.' | b'-' | b'/'))
}

/// Validate one tax identity and return the value to store (normalized).
/// The error is a machine reason the API surfaces; see `reason_text` in the
/// web client for the sentence a person reads.
pub fn check_identity(
    jurisdiction: &str,
    identity_type: &str,
    value: &str,
) -> Result<String, &'static str> {
    let v = normalize_identity_value(value);
    if v.is_empty() {
        return Err("identity_value_empty");
    }
    let ty = normalize_identity_type(identity_type);
    match (jurisdiction, ty.as_str()) {
        (_, "GSTIN") => {
            if jurisdiction != "IN" {
                return Err("gstin_requires_india");
            }
            if valid_gstin(&v) {
                Ok(v)
            } else {
                Err("gstin_invalid")
            }
        }
        ("IN", "PAN") => is_pan(&v).then_some(v).ok_or("pan_invalid"),
        ("IN", "TAN") => is_tan(&v).then_some(v).ok_or("tan_invalid"),
        ("IN", "CIN") => is_cin(&v).then_some(v).ok_or("cin_invalid"),
        (_, "PAN" | "TAN" | "CIN") => Err("identity_type_requires_india"),
        _ => is_generic_identity(&v)
            .then_some(v)
            .ok_or("identity_value_invalid"),
    }
}

/// The state code and PAN a valid GSTIN carries.
pub fn gstin_parts(gstin: &str) -> Option<(&'static str, String)> {
    if !valid_gstin(gstin) {
        return None;
    }
    let code = GST_STATES.iter().find(|(c, _)| *c == &gstin[..2])?.0;
    Some((code, gstin[2..12].to_string()))
}

/// What a person is told about a party record. `code` is stable for clients.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Warning {
    pub code: &'static str,
    pub message: String,
    /// The address the warning is about, when it is about one.
    pub address_id: Option<String>,
    /// Other parties the warning is about (duplicates).
    pub party_ids: Vec<String>,
}

/// The party facts the warnings read.
#[derive(Debug, Clone, Default)]
pub struct PartyFacts {
    pub tax_treatment: Option<String>,
    /// `(jurisdiction, identity_type, value)` as stored.
    pub identities: Vec<(String, String, String)>,
    /// `(address_id, country_code, region)`.
    pub addresses: Vec<(String, String, Option<String>)>,
}

/// Warnings, never rejections (requirements 2.3 and 2.4):
/// * `state_mismatch`: a valid GSTIN's state differs from an Indian address
///   whose region names a recognised state;
/// * `missing_gstin`: the party is registered or composition for GST, has an
///   Indian address or tax number, and holds no valid GSTIN.
pub fn warnings(facts: &PartyFacts) -> Vec<Warning> {
    let mut out = Vec::new();
    let gstin_state = facts
        .identities
        .iter()
        .filter(|(j, t, _)| j == "IN" && t.eq_ignore_ascii_case("GSTIN"))
        .find_map(|(_, _, v)| gstin_parts(v).map(|(code, _)| code));

    if let Some(code) = gstin_state {
        for (address_id, country, region) in &facts.addresses {
            if country != "IN" {
                continue;
            }
            let Some(region_code) = region.as_deref().and_then(state_code_for_region) else {
                continue;
            };
            // 25 and 26 are one union territory today.
            let same = region_code == code
                || (matches!(region_code, "25" | "26") && matches!(code, "25" | "26"));
            if !same {
                out.push(Warning {
                    code: "state_mismatch",
                    message: format!(
                        "The GSTIN is registered in {} but this address is in {}.",
                        state_name(code).unwrap_or("another state"),
                        state_name(region_code).unwrap_or("another state"),
                    ),
                    address_id: Some(address_id.clone()),
                    party_ids: Vec::new(),
                });
            }
        }
    }

    let indian = facts.addresses.iter().any(|(_, c, _)| c == "IN")
        || facts.identities.iter().any(|(j, _, _)| j == "IN");
    let needs_gstin = matches!(
        facts.tax_treatment.as_deref(),
        Some("REGISTERED" | "COMPOSITION")
    );
    if needs_gstin && indian && gstin_state.is_none() {
        out.push(Warning {
            code: "missing_gstin",
            message: "This party is marked as registered for GST but has no valid GSTIN.".into(),
            address_id: None,
            party_ids: Vec::new(),
        });
    }
    out
}

/// A credit limit: a non-negative decimal with at most four fractional digits
/// and at most 24 integer digits (`NUMERIC(28,4)`). Never a float.
pub fn parse_credit_limit(text: &str) -> Result<Decimal, &'static str> {
    let t = text.trim();
    let (int, frac) = match t.split_once('.') {
        Some((i, f)) => (i, Some(f)),
        None => (t, None),
    };
    if int.is_empty()
        || int.len() > 24
        || !int.bytes().all(|b| b.is_ascii_digit())
        || frac
            .is_some_and(|f| f.is_empty() || f.len() > 4 || !f.bytes().all(|b| b.is_ascii_digit()))
    {
        return Err("invalid_credit_limit");
    }
    Decimal::from_str(t).map_err(|_| "invalid_credit_limit")
}

/// An ISO-4217-shaped currency code: three upper-case ASCII letters.
pub fn valid_currency(code: &str) -> bool {
    code.len() == 3 && code.bytes().all(|b| b.is_ascii_uppercase())
}
