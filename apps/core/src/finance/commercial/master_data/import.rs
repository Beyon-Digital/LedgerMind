//! Bulk party import and edit (roadmap Phase 4, spec party-item-data
//! requirements 4.1 to 4.5).
//!
//! * `normalize` is pure: one CSV row to checked, normalized values, or the
//!   reasons it cannot be imported. A blank cell is `None`, so an update never
//!   overwrites a stored value with nothing.
//! * `preview` classifies every row against the stored parties WITHOUT writing
//!   (it runs in a read-only transaction): `create`, `update` (with the list of
//!   fields that would change, empty when already up to date), `duplicate`
//!   (needs a person) or `invalid`.
//! * `apply` imports the rows a person confirmed, all in one transaction, so a
//!   file is imported whole or not at all. Every row is checked again here.
//! * `bulk_update` applies one patch to many parties; a party whose version
//!   moved is skipped and reported, the rest still apply.

use rust_decimal::Decimal;
use sea_orm::{ConnectionTrait, DatabaseTransaction};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::str::FromStr;
use uuid::Uuid;

use super::error::MasterDataError;
use super::parties;
use super::rowutil;
use super::types::{
    AddressInput, AddressKind, ChannelInput, ChannelKind, PartyCreateSpec, PartyKind,
    PartyRoleKind, PartyStatus, PartyUpdateSpec, TaxIdentityInput, TaxTreatment,
};
use super::validate;
use crate::finance::commands::uow::Invocation;

/// Most rows one preview or import takes.
pub const MAX_ROWS: usize = 500;

/// One CSV row as the client sends it. Everything is text; money stays text.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ImportRow {
    pub row: i64,
    pub name: String,
    pub roles: Vec<String>,
    pub email: Option<String>,
    pub phone: Option<String>,
    pub tax_country: Option<String>,
    pub tax_type: Option<String>,
    pub tax_number: Option<String>,
    pub address_line1: Option<String>,
    pub address_city: Option<String>,
    pub address_region: Option<String>,
    pub address_postal_code: Option<String>,
    pub address_country: Option<String>,
    pub payment_terms: Option<String>,
    pub credit_limit: Option<String>,
    pub default_currency: Option<String>,
    pub tax_treatment: Option<String>,
    pub notes: Option<String>,
}

fn text(v: &Value, key: &str) -> Option<String> {
    v.get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
}

impl ImportRow {
    pub fn from_json(v: &Value) -> Result<ImportRow, String> {
        let row = v
            .get("row")
            .and_then(Value::as_i64)
            .filter(|r| *r >= 1)
            .ok_or_else(|| "row must be a positive line number".to_string())?;
        let roles = match v.get("roles") {
            Some(Value::Array(items)) => items
                .iter()
                .filter_map(Value::as_str)
                .map(|s| s.trim().to_uppercase())
                .collect(),
            _ => Vec::new(),
        };
        Ok(ImportRow {
            row,
            name: v
                .get("name")
                .and_then(Value::as_str)
                .unwrap_or("")
                .trim()
                .to_string(),
            roles,
            email: text(v, "email"),
            phone: text(v, "phone"),
            tax_country: text(v, "tax_country"),
            tax_type: text(v, "tax_type"),
            tax_number: text(v, "tax_number"),
            address_line1: text(v, "address_line1"),
            address_city: text(v, "address_city"),
            address_region: text(v, "address_region"),
            address_postal_code: text(v, "address_postal_code"),
            address_country: text(v, "address_country"),
            payment_terms: text(v, "payment_terms"),
            credit_limit: text(v, "credit_limit"),
            default_currency: text(v, "default_currency"),
            tax_treatment: text(v, "tax_treatment"),
            notes: text(v, "notes"),
        })
    }
}

/// A row after checks: normalized and typed.
#[derive(Debug, Clone, PartialEq)]
pub struct Normalized {
    pub row: i64,
    pub name: String,
    pub roles: Vec<PartyRoleKind>,
    pub email: Option<String>,
    pub phone: Option<String>,
    /// `(jurisdiction, type, normalized value)`.
    pub tax: Option<(String, String, String)>,
    pub address: Option<NormalizedAddress>,
    pub payment_terms: Option<String>,
    pub credit_limit: Option<String>,
    pub default_currency: Option<String>,
    pub tax_treatment: Option<TaxTreatment>,
    pub notes: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NormalizedAddress {
    pub line1: String,
    pub city: Option<String>,
    pub region: Option<String>,
    pub postal_code: Option<String>,
    pub country: String,
}

fn identity_sentence(reason: &str) -> &'static str {
    match reason {
        "gstin_invalid" => "The GSTIN is not valid. Check all 15 characters.",
        "gstin_requires_india" => "A GSTIN needs the tax country IN.",
        "pan_invalid" => "The PAN is not valid.",
        "tan_invalid" => "The TAN is not valid.",
        "cin_invalid" => "The CIN is not valid.",
        "identity_type_requires_india" => "PAN, TAN and CIN need the tax country IN.",
        _ => "The tax number is not valid.",
    }
}

/// Check one row. Pure: same row, same answer, and nothing is read or written.
pub fn normalize(row: &ImportRow) -> Result<Normalized, Vec<String>> {
    let mut errors = Vec::new();
    if row.name.is_empty() {
        errors.push("Name is required.".to_string());
    } else if row.name.len() > 255 {
        errors.push("Name is longer than 255 characters.".to_string());
    }
    let mut roles = Vec::new();
    for r in &row.roles {
        match PartyRoleKind::parse(r) {
            Some(kind) if !roles.contains(&kind) => roles.push(kind),
            Some(_) => {}
            None => errors.push(format!("Unknown role {r}. Use CUSTOMER, VENDOR or PAYEE.")),
        }
    }
    if roles.is_empty() && row.roles.is_empty() {
        errors.push("A role is required.".to_string());
    }
    if let Some(e) = &row.email {
        if e.len() > 255
            || e.contains(char::is_whitespace)
            || !e.contains('@')
            || e.starts_with('@')
            || e.ends_with('@')
        {
            errors.push("The email address is not valid.".to_string());
        }
    }
    if let Some(p) = &row.phone {
        if p.len() > 255
            || p.chars().filter(char::is_ascii_digit).count() < 5
            || !p
                .chars()
                .all(|c| c.is_ascii_digit() || " +()-.".contains(c))
        {
            errors.push("The phone number is not valid.".to_string());
        }
    }
    let tax = match &row.tax_number {
        None => None,
        Some(number) => {
            let country = row.tax_country.clone().unwrap_or_else(|| "IN".to_string());
            if country.len() != 2 || !country.chars().all(|c| c.is_ascii_uppercase()) {
                errors.push("The tax country must be a two-letter code such as IN.".to_string());
                None
            } else {
                let ty = row
                    .tax_type
                    .clone()
                    .unwrap_or_else(|| if country == "IN" { "GSTIN" } else { "VAT" }.to_string());
                match validate::check_identity(&country, &ty, number) {
                    Ok(value) => Some((country, validate::normalize_identity_type(&ty), value)),
                    Err(reason) => {
                        errors.push(identity_sentence(reason).to_string());
                        None
                    }
                }
            }
        }
    };
    let address = if row.address_line1.is_some()
        || row.address_city.is_some()
        || row.address_region.is_some()
        || row.address_postal_code.is_some()
    {
        match &row.address_line1 {
            None => {
                errors.push("An address needs a street line.".to_string());
                None
            }
            Some(line1) => {
                let country = row
                    .address_country
                    .clone()
                    .unwrap_or_else(|| "IN".to_string());
                if line1.len() > 255 {
                    errors.push("The street line is longer than 255 characters.".to_string());
                }
                if country.len() != 2 || !country.chars().all(|c| c.is_ascii_uppercase()) {
                    errors.push("The address country must be a two-letter code.".to_string());
                }
                Some(NormalizedAddress {
                    line1: line1.clone(),
                    city: row.address_city.clone(),
                    region: row.address_region.clone(),
                    postal_code: row.address_postal_code.clone(),
                    country,
                })
            }
        }
    } else {
        None
    };
    let credit_limit = match &row.credit_limit {
        None => None,
        Some(c) => match validate::parse_credit_limit(c) {
            Ok(d) => Some(d.to_string()),
            Err(_) => {
                errors.push(
                    "The credit limit must be 0 or more with at most four decimals.".to_string(),
                );
                None
            }
        },
    };
    if let Some(cur) = &row.default_currency {
        if !validate::valid_currency(cur) {
            errors.push("The currency must be a three-letter code such as INR.".to_string());
        }
    }
    let tax_treatment = match &row.tax_treatment {
        None => None,
        Some(t) => match TaxTreatment::parse(t) {
            Some(k) => Some(k),
            None => {
                errors.push(
                    "The tax treatment must be REGISTERED, UNREGISTERED, COMPOSITION, SEZ or OVERSEAS."
                        .to_string(),
                );
                None
            }
        },
    };
    if let Some(n) = &row.notes {
        if n.len() > 5000 {
            errors.push("Notes are longer than 5000 characters.".to_string());
        }
    }
    if !errors.is_empty() {
        return Err(errors);
    }
    Ok(Normalized {
        row: row.row,
        name: row.name.clone(),
        roles,
        email: row.email.clone(),
        phone: row.phone.clone(),
        tax,
        address,
        payment_terms: row.payment_terms.clone(),
        credit_limit,
        default_currency: row.default_currency.clone(),
        tax_treatment,
        notes: row.notes.clone(),
    })
}

// ---------------------------------------------------------------------------
// Stored state a row is compared with
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Default)]
struct Snapshot {
    row_version: i64,
    name: String,
    notes: String,
    terms_id: Option<Uuid>,
    credit_limit: Option<String>,
    currency: Option<String>,
    treatment: Option<TaxTreatment>,
    roles: Vec<PartyRoleKind>,
    emails: Vec<String>,
    phones: Vec<String>,
    /// `(jurisdiction, type, value)`.
    tax: Vec<(String, String, String)>,
    address_lines: Vec<String>,
}

async fn snapshot(tx: &DatabaseTransaction, party_id: Uuid) -> Result<Snapshot, MasterDataError> {
    let p = parties::get(tx, party_id)
        .await?
        .ok_or_else(|| MasterDataError::not_found("parties", party_id))?;
    let roles = parties::live_roles(tx, party_id)
        .await?
        .into_iter()
        .map(|r| r.role)
        .collect();
    let strings = |sql: &'static str, col: &'static str| async move {
        tx.query_all(rowutil::stmt(sql, vec![party_id.to_string().into()]))
            .await
            .map_err(MasterDataError::from)?
            .iter()
            .map(|r| rowutil::req_str(r, col))
            .collect::<Result<Vec<_>, _>>()
    };
    let emails = strings(
        "SELECT lower(channel_value) AS v FROM party_contact_channels WHERE party_id = $1::uuid AND channel = 'EMAIL'",
        "v",
    )
    .await?;
    let phones = strings(
        "SELECT channel_value AS v FROM party_contact_channels WHERE party_id = $1::uuid AND channel = 'PHONE'",
        "v",
    )
    .await?;
    let address_lines = strings(
        "SELECT lower(line1) AS v FROM party_addresses WHERE party_id = $1::uuid",
        "v",
    )
    .await?;
    let tax = tx
        .query_all(rowutil::stmt(
            "SELECT jurisdiction, identity_type, identity_value FROM party_tax_identities WHERE party_id = $1::uuid",
            vec![party_id.to_string().into()],
        ))
        .await?
        .iter()
        .map(|r| {
            Ok((
                rowutil::req_str(r, "jurisdiction")?,
                rowutil::req_str(r, "identity_type")?,
                rowutil::req_str(r, "identity_value")?,
            ))
        })
        .collect::<Result<Vec<_>, MasterDataError>>()?;
    Ok(Snapshot {
        row_version: p.row_version,
        name: p.display_name,
        notes: p.notes,
        terms_id: p.default_payment_terms_id,
        credit_limit: p.credit_limit,
        currency: p.default_currency,
        treatment: p.tax_treatment,
        roles,
        emails,
        phones,
        tax,
        address_lines,
    })
}

async fn terms_id_for(
    tx: &DatabaseTransaction,
    entity_id: Uuid,
    code: &str,
) -> Result<Option<Uuid>, MasterDataError> {
    tx.query_one(rowutil::stmt(
        "SELECT payment_terms_id::text AS id FROM payment_terms WHERE entity_id = $1::uuid AND code = $2",
        vec![entity_id.to_string().into(), code.into()],
    ))
    .await?
    .map(|r| rowutil::req_uuid(rowutil::opt_str(&r, "id")?, "id"))
    .transpose()
}

/// Which fields `row` would change on the stored party. Empty: already up to date.
fn changes(n: &Normalized, terms_id: Option<Uuid>, s: &Snapshot) -> Vec<&'static str> {
    let mut out = Vec::new();
    // The name is never changed by an import: a row matches a record by tax
    // number or by name, and renaming it would be a surprise.
    if n.roles.iter().any(|r| !s.roles.contains(r)) {
        out.push("roles");
    }
    if n.email
        .as_ref()
        .is_some_and(|e| !s.emails.contains(&e.to_lowercase()))
    {
        out.push("email");
    }
    if n.phone.as_ref().is_some_and(|p| !s.phones.contains(p)) {
        out.push("phone");
    }
    if let Some((j, t, v)) = &n.tax {
        if !s
            .tax
            .iter()
            .any(|(sj, st, sv)| sj == j && st == t && sv == v)
        {
            out.push("tax number");
        }
    }
    if n.address
        .as_ref()
        .is_some_and(|a| !s.address_lines.contains(&a.line1.to_lowercase()))
    {
        out.push("address");
    }
    if terms_id.is_some_and(|t| s.terms_id != Some(t)) {
        out.push("payment terms");
    }
    if let Some(c) = &n.credit_limit {
        let same = s
            .credit_limit
            .as_deref()
            .and_then(|x| Decimal::from_str(x).ok())
            == Decimal::from_str(c).ok();
        if !same {
            out.push("credit limit");
        }
    }
    if n.default_currency
        .as_ref()
        .is_some_and(|c| s.currency.as_ref() != Some(c))
    {
        out.push("currency");
    }
    if n.tax_treatment.is_some_and(|t| s.treatment != Some(t)) {
        out.push("tax treatment");
    }
    if n.notes.as_ref().is_some_and(|x| *x != s.notes) {
        out.push("notes");
    }
    out
}

// ---------------------------------------------------------------------------
// Preview
// ---------------------------------------------------------------------------

/// The verdict for one row.
#[derive(Debug, Clone, PartialEq)]
pub struct PreviewItem {
    pub row: i64,
    pub name: String,
    /// `create`, `update`, `duplicate` or `invalid`.
    pub action: &'static str,
    pub party_id: Option<Uuid>,
    pub row_version: Option<i64>,
    pub matched_name: Option<String>,
    pub changes: Vec<&'static str>,
    pub errors: Vec<String>,
    pub warnings: Vec<String>,
}

impl PreviewItem {
    pub fn to_json(&self) -> Value {
        json!({
            "row": self.row,
            "name": self.name,
            "action": self.action,
            "party_id": self.party_id.map(|u| u.to_string()),
            "row_version": self.row_version,
            "matched_name": self.matched_name,
            "changes": self.changes,
            "errors": self.errors,
            "warnings": self.warnings,
        })
    }
}

fn invalid(row: &ImportRow, errors: Vec<String>) -> PreviewItem {
    PreviewItem {
        row: row.row,
        name: row.name.clone(),
        action: "invalid",
        party_id: None,
        row_version: None,
        matched_name: None,
        changes: vec![],
        errors,
        warnings: vec![],
    }
}

/// Classify every row. Reads only.
pub async fn preview(
    tx: &DatabaseTransaction,
    entity_id: Uuid,
    rows: &[ImportRow],
) -> Result<Vec<PreviewItem>, MasterDataError> {
    let mut out = Vec::with_capacity(rows.len());
    // The first row that named each person, so a repeat in the file is flagged.
    let mut seen: HashMap<String, i64> = HashMap::new();
    for row in rows {
        let n = match normalize(row) {
            Ok(n) => n,
            Err(errors) => {
                out.push(invalid(row, errors));
                continue;
            }
        };
        let terms_id = match &n.payment_terms {
            None => None,
            Some(code) => match terms_id_for(tx, entity_id, code).await? {
                Some(id) => Some(id),
                None => {
                    out.push(invalid(
                        row,
                        vec![format!("There are no payment terms with the code {code}.")],
                    ));
                    continue;
                }
            },
        };
        let key = match &n.tax {
            Some((_, _, v)) => format!("tax:{v}"),
            None => format!(
                "name:{}",
                n.name
                    .to_lowercase()
                    .split_whitespace()
                    .collect::<Vec<_>>()
                    .join(" ")
            ),
        };
        if let Some(first) = seen.get(&key) {
            let mut item = invalid(
                row,
                vec![format!("Same record as row {first} in this file.")],
            );
            item.action = "duplicate";
            out.push(item);
            continue;
        }
        seen.insert(key, n.row);

        let by_tax = match &n.tax {
            Some((_, _, v)) => {
                parties::find_duplicates(
                    tx,
                    entity_id,
                    &parties::DuplicateProbe {
                        name: None,
                        emails: vec![],
                        tax_ids: vec![v.clone()],
                    },
                    None,
                )
                .await?
            }
            None => vec![],
        };
        let matches = if !by_tax.is_empty() {
            by_tax
        } else {
            parties::find_duplicates(
                tx,
                entity_id,
                &parties::DuplicateProbe {
                    name: Some(n.name.clone()),
                    emails: vec![],
                    tax_ids: vec![],
                },
                None,
            )
            .await?
        };
        match matches.len() {
            0 => {
                let mut warnings = Vec::new();
                if let Some(e) = &n.email {
                    let same = parties::find_duplicates(
                        tx,
                        entity_id,
                        &parties::DuplicateProbe {
                            name: None,
                            emails: vec![e.clone()],
                            tax_ids: vec![],
                        },
                        None,
                    )
                    .await?;
                    if let Some(m) = same.first() {
                        warnings.push(format!("The email is already used by {}.", m.display_name));
                    }
                }
                out.push(PreviewItem {
                    row: n.row,
                    name: n.name.clone(),
                    action: "create",
                    party_id: None,
                    row_version: None,
                    matched_name: None,
                    changes: vec![],
                    errors: vec![],
                    warnings,
                });
            }
            1 => {
                let m = &matches[0];
                let snap = snapshot(tx, m.party_id).await?;
                let diff = changes(&n, terms_id, &snap);
                out.push(PreviewItem {
                    row: n.row,
                    name: n.name.clone(),
                    action: "update",
                    party_id: Some(m.party_id),
                    row_version: Some(snap.row_version),
                    matched_name: Some(snap.name),
                    changes: diff,
                    errors: vec![],
                    warnings: vec![],
                });
            }
            k => {
                let mut item = invalid(
                    row,
                    vec![format!(
                        "Matches {k} existing records ({}). Merge or fix them first.",
                        matches
                            .iter()
                            .take(3)
                            .map(|m| m.display_name.clone())
                            .collect::<Vec<_>>()
                            .join(", ")
                    )],
                );
                item.action = "duplicate";
                out.push(item);
            }
        }
    }
    Ok(out)
}

// ---------------------------------------------------------------------------
// Commit
// ---------------------------------------------------------------------------

/// One confirmed row: the cells plus the decision the preview made.
#[derive(Debug, Clone)]
pub struct CommitRow {
    pub row: ImportRow,
    pub create: bool,
    pub party_id: Option<Uuid>,
    pub expected_version: Option<i64>,
}

impl CommitRow {
    pub fn from_json(v: &Value) -> Result<CommitRow, String> {
        let row = ImportRow::from_json(v)?;
        let create = match v.get("action").and_then(Value::as_str) {
            Some("create") => true,
            Some("update") => false,
            _ => return Err("action must be create or update".to_string()),
        };
        let party_id = match v.get("party_id").and_then(Value::as_str) {
            Some(s) => Some(Uuid::parse_str(s).map_err(|_| "party_id is not a UUID".to_string())?),
            None => None,
        };
        let expected_version = v.get("expected_version").and_then(Value::as_i64);
        if !create && (party_id.is_none() || expected_version.is_none()) {
            return Err("an update row needs party_id and expected_version".to_string());
        }
        Ok(CommitRow {
            row,
            create,
            party_id,
            expected_version,
        })
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ImportReport {
    pub created: i64,
    pub updated: i64,
    pub unchanged: i64,
    pub party_ids: Vec<Uuid>,
}

fn row_error(row: i64, reason: impl std::fmt::Display) -> MasterDataError {
    MasterDataError::forbidden(format!("import_row:{row}:{reason}"))
}

/// Import every confirmed row in the caller's transaction. Any row that fails
/// fails the command and rolls everything back.
pub async fn apply(
    tx: &DatabaseTransaction,
    inv: &Invocation,
    rows: &[CommitRow],
) -> Result<ImportReport, MasterDataError> {
    if rows.is_empty() || rows.len() > MAX_ROWS {
        return Err(MasterDataError::forbidden("import_row_count"));
    }
    let entity_id = inv.context.entity_id();
    let mut report = ImportReport::default();
    for item in rows {
        let n = normalize(&item.row).map_err(|e| row_error(item.row.row, e.join(" ")))?;
        let terms_id = match &n.payment_terms {
            None => None,
            Some(code) => Some(
                terms_id_for(tx, entity_id, code)
                    .await?
                    .ok_or_else(|| row_error(n.row, "unknown_payment_terms"))?,
            ),
        };
        let channels = |existing: &[String], phones: &[String]| {
            let mut out = Vec::new();
            if let Some(e) = &n.email {
                if !existing.contains(&e.to_lowercase()) {
                    out.push(ChannelInput {
                        channel_id: None,
                        channel_key: format!("import-email-{}", n.row),
                        channel: ChannelKind::Email,
                        channel_value: e.clone(),
                        is_primary: existing.is_empty(),
                    });
                }
            }
            if let Some(p) = &n.phone {
                if !phones.contains(p) {
                    out.push(ChannelInput {
                        channel_id: None,
                        channel_key: format!("import-phone-{}", n.row),
                        channel: ChannelKind::Phone,
                        channel_value: p.clone(),
                        is_primary: phones.is_empty(),
                    });
                }
            }
            out
        };
        let address = |existing: &[String], first: bool| {
            n.address.as_ref().and_then(|a| {
                (!existing.contains(&a.line1.to_lowercase())).then(|| AddressInput {
                    address_id: None,
                    address_key: format!("import-address-{}", n.row),
                    address_kind: AddressKind::Billing,
                    line1: a.line1.clone(),
                    line2: None,
                    city: a.city.clone(),
                    region: a.region.clone(),
                    postal_code: a.postal_code.clone(),
                    country_code: a.country.clone(),
                    is_primary: first,
                })
            })
        };
        let tax = |existing: &[(String, String, String)]| {
            n.tax.as_ref().and_then(|(j, t, v)| {
                (!existing
                    .iter()
                    .any(|(sj, st, sv)| sj == j && st == t && sv == v))
                .then(|| TaxIdentityInput {
                    jurisdiction: j.clone(),
                    identity_type: t.clone(),
                    identity_value: v.clone(),
                    valid_from: None,
                    valid_to: None,
                })
            })
        };

        if item.create {
            let spec = PartyCreateSpec {
                display_name: n.name.clone(),
                party_kind: PartyKind::Organization,
                external_ref: None,
                notes: n.notes.clone().unwrap_or_default(),
                default_payment_terms_id: terms_id,
                credit_limit: n.credit_limit.clone(),
                default_currency: n.default_currency.clone(),
                tax_treatment: n.tax_treatment,
                acknowledge_duplicates: false,
                roles: n.roles.clone(),
                addresses: address(&[], true).into_iter().collect(),
                channels: channels(&[], &[]),
                tax_identities: tax(&[]).into_iter().collect(),
            };
            let key = format!("{}:{}", inv.envelope.idempotency_key, n.row);
            let (party, _adopted) = parties::create_with_key(tx, inv, &spec, &key)
                .await
                .map_err(|e| row_error(n.row, e.reason().to_string()))?;
            parties::check_duplicates(
                tx,
                entity_id,
                party.party_id,
                parties::Touched {
                    name: false,
                    email: false,
                    tax: true,
                },
                false,
            )
            .await
            .map_err(|e| row_error(n.row, e.reason().to_string()))?;
            report.created += 1;
            report.party_ids.push(party.party_id);
        } else {
            let party_id = item.party_id.unwrap_or_default();
            let snap = snapshot(tx, party_id)
                .await
                .map_err(|e| row_error(n.row, e.reason().to_string()))?;
            if Some(snap.row_version) != item.expected_version {
                return Err(row_error(n.row, "version_conflict"));
            }
            let diff = changes(&n, terms_id, &snap);
            if diff.is_empty() {
                report.unchanged += 1;
                continue;
            }
            let spec = PartyUpdateSpec {
                party_id,
                expected_version: snap.row_version,
                display_name: None,
                status: None,
                notes: n.notes.clone().filter(|x| *x != snap.notes),
                default_payment_terms_id: terms_id.filter(|t| snap.terms_id != Some(*t)),
                credit_limit: n.credit_limit.clone(),
                default_currency: n.default_currency.clone(),
                tax_treatment: n.tax_treatment,
                clear_fields: vec![],
                remove_address_ids: vec![],
                remove_channel_ids: vec![],
                remove_tax_identities: vec![],
                acknowledge_duplicates: false,
                open_roles: n
                    .roles
                    .iter()
                    .copied()
                    .filter(|r| !snap.roles.contains(r))
                    .collect(),
                close_roles: vec![],
                addresses: address(&snap.address_lines, snap.address_lines.is_empty())
                    .into_iter()
                    .collect(),
                channels: channels(&snap.emails, &snap.phones),
                tax_identities: tax(&snap.tax).into_iter().collect(),
            };
            parties::update(tx, inv, &spec)
                .await
                .map_err(|e| row_error(n.row, e.reason().to_string()))?;
            parties::check_duplicates(
                tx,
                entity_id,
                party_id,
                parties::Touched {
                    name: false,
                    email: false,
                    tax: !spec.tax_identities.is_empty(),
                },
                false,
            )
            .await
            .map_err(|e| row_error(n.row, e.reason().to_string()))?;
            report.updated += 1;
            report.party_ids.push(party_id);
        }
    }
    Ok(report)
}

// ---------------------------------------------------------------------------
// Bulk edit
// ---------------------------------------------------------------------------

/// One patch for many parties.
#[derive(Debug, Clone, Default)]
pub struct BulkPatch {
    pub status: Option<PartyStatus>,
    pub add_roles: Vec<PartyRoleKind>,
    pub remove_roles: Vec<PartyRoleKind>,
    pub default_payment_terms_id: Option<Uuid>,
    pub default_currency: Option<String>,
    pub tax_treatment: Option<TaxTreatment>,
}

impl BulkPatch {
    pub fn is_empty(&self) -> bool {
        self.status.is_none()
            && self.add_roles.is_empty()
            && self.remove_roles.is_empty()
            && self.default_payment_terms_id.is_none()
            && self.default_currency.is_none()
            && self.tax_treatment.is_none()
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct BulkReport {
    pub updated: Vec<Uuid>,
    /// `(party, reason)` for a party that was skipped.
    pub skipped: Vec<(Uuid, String)>,
}

/// Apply `patch` to each `(party_id, expected_version)`. A party that is not
/// found, has moved on, or cannot take the change (merged, no role left) is
/// skipped and reported; the rest still apply.
pub async fn bulk_update(
    tx: &DatabaseTransaction,
    inv: &Invocation,
    targets: &[(Uuid, i64)],
    patch: &BulkPatch,
) -> Result<BulkReport, MasterDataError> {
    if targets.is_empty() || targets.len() > MAX_ROWS {
        return Err(MasterDataError::forbidden("bulk_party_count"));
    }
    if patch.is_empty() {
        return Err(MasterDataError::forbidden("bulk_patch_empty"));
    }
    let mut report = BulkReport::default();
    for (party_id, version) in targets {
        let spec = PartyUpdateSpec {
            party_id: *party_id,
            expected_version: *version,
            display_name: None,
            status: patch.status,
            notes: None,
            default_payment_terms_id: patch.default_payment_terms_id,
            credit_limit: None,
            default_currency: patch.default_currency.clone(),
            tax_treatment: patch.tax_treatment,
            clear_fields: vec![],
            remove_address_ids: vec![],
            remove_channel_ids: vec![],
            remove_tax_identities: vec![],
            acknowledge_duplicates: false,
            open_roles: patch.add_roles.clone(),
            close_roles: patch.remove_roles.clone(),
            addresses: vec![],
            channels: vec![],
            tax_identities: vec![],
        };
        // Every refusal below happens before the first write of that party, so
        // skipping it leaves the transaction clean for the next one.
        match parties::update(tx, inv, &spec).await {
            Ok(_) => report.updated.push(*party_id),
            Err(e)
                if matches!(
                    e.code(),
                    "VERSION_CONFLICT" | "RESOURCE_NOT_FOUND" | "FORBIDDEN"
                ) =>
            {
                report.skipped.push((*party_id, e.reason().to_string()));
            }
            Err(e) => return Err(e),
        }
    }
    Ok(report)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(name: &str) -> ImportRow {
        ImportRow {
            row: 2,
            name: name.into(),
            roles: vec!["CUSTOMER".into()],
            ..Default::default()
        }
    }

    #[test]
    fn a_blank_cell_is_none_and_codes_are_checked() {
        let mut r = row("Acme");
        r.tax_number = Some("27aapfu0939f1zv".into());
        r.credit_limit = Some("250000.50".into());
        r.default_currency = Some("INR".into());
        r.tax_treatment = Some("REGISTERED".into());
        let n = normalize(&r).expect("valid");
        assert_eq!(
            n.tax,
            Some(("IN".into(), "GSTIN".into(), "27AAPFU0939F1ZV".into()))
        );
        assert_eq!(n.credit_limit.as_deref(), Some("250000.50"));
        assert!(n.email.is_none());
    }

    #[test]
    fn every_problem_is_reported_not_just_the_first() {
        let mut r = row("");
        r.roles = vec!["BOSS".into()];
        r.email = Some("not an email".into());
        r.tax_number = Some("27AAPFU0939F1ZA".into());
        r.credit_limit = Some("1.00001".into());
        r.default_currency = Some("rupee".into());
        r.tax_treatment = Some("SOMETIMES".into());
        let errors = normalize(&r).unwrap_err();
        assert_eq!(errors.len(), 7, "{errors:?}");
    }

    #[test]
    fn an_address_needs_a_street_and_a_tax_number_needs_a_known_country() {
        let mut r = row("Acme");
        r.address_city = Some("Pune".into());
        assert!(normalize(&r).unwrap_err()[0].contains("street"));
        let mut r = row("Acme");
        r.tax_number = Some("123456".into());
        r.tax_country = Some("india".into());
        assert!(normalize(&r).unwrap_err()[0].contains("two-letter"));
        let mut r = row("Acme");
        r.tax_number = Some("GB 123 4567 89".into());
        r.tax_country = Some("GB".into());
        assert_eq!(normalize(&r).unwrap().tax.unwrap().1, "VAT");
    }

    #[test]
    fn json_rows_need_a_line_number_and_commits_need_an_action() {
        assert!(ImportRow::from_json(&json!({"name": "x"})).is_err());
        let ok = CommitRow::from_json(
            &json!({"row": 3, "name": "x", "roles": ["customer"], "action": "create"}),
        )
        .unwrap();
        assert!(ok.create);
        assert_eq!(ok.row.roles, vec!["CUSTOMER"]);
        assert!(CommitRow::from_json(&json!({"row": 3, "name": "x", "action": "update"})).is_err());
        assert!(CommitRow::from_json(&json!({"row": 3, "name": "x", "action": "delete"})).is_err());
    }

    #[test]
    fn what_a_row_changes_ignores_what_it_leaves_blank() {
        let n = normalize(&row("Acme")).unwrap();
        let snap = Snapshot {
            name: "Acme".into(),
            roles: vec![PartyRoleKind::Customer],
            ..Default::default()
        };
        assert!(
            changes(&n, None, &snap).is_empty(),
            "blank cells change nothing"
        );
        let mut r = row("Acme");
        r.email = Some("A@Acme.test".into());
        r.credit_limit = Some("10".into());
        let n = normalize(&r).unwrap();
        let mut snap = snap;
        snap.emails = vec!["a@acme.test".into()];
        snap.credit_limit = Some("10.0000".into());
        assert!(
            changes(&n, None, &snap).is_empty(),
            "case-insensitive email and exact decimal compare"
        );
        snap.credit_limit = Some("11.0000".into());
        assert_eq!(changes(&n, None, &snap), vec!["credit limit"]);
    }
}
