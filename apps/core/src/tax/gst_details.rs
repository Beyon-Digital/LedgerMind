//! What a GST registration's documents say about the seller, and what the
//! workspace's units are called in GST (`india-tax-depth` requirements 11.1 and
//! 11.2).
//!
//! Seller details are saved as whole revisions and never edited, so a document
//! issued last year still names the address it was issued from. A unit of
//! measure maps to a unit quantity code (UQC) from the closed list below.

use sea_orm::{ConnectionTrait, DatabaseTransaction, DbBackend, Statement, Value};
use serde::{Deserialize, Serialize};
use serde_json::json;
use uuid::Uuid;

use crate::db::DbRegistry;
use crate::finance::authorization::{capability, ResolvedExecutionContext};
use crate::finance::commands::digest::effect_identity;
use crate::finance::commands::uow::{self, Invocation};
use crate::finance::commands::{CommandError, Execution};
use crate::finance::commercial::master_data::validate::{gstin_parts, normalize_identity_value};
use crate::tax::commands::{envelope, recorded, require_configure, require_write_scope};

pub const SAVE_DETAILS_OPERATION: &str = "tax.registration.save_details";
pub const SET_UQC_OPERATION: &str = "commercial.uom.set_gst_uqc";

/// The unit quantity codes a GST return or export accepts, with their names.
pub const UQC: &[(&str, &str)] = &[
    ("BAG", "Bags"),
    ("BAL", "Bale"),
    ("BDL", "Bundles"),
    ("BKL", "Buckles"),
    ("BOU", "Billion of units"),
    ("BOX", "Box"),
    ("BTL", "Bottles"),
    ("BUN", "Bunches"),
    ("CAN", "Cans"),
    ("CBM", "Cubic metres"),
    ("CCM", "Cubic centimetres"),
    ("CMS", "Centimetres"),
    ("CTN", "Cartons"),
    ("DOZ", "Dozens"),
    ("DRM", "Drums"),
    ("GGK", "Great gross"),
    ("GMS", "Grammes"),
    ("GRS", "Gross"),
    ("GYD", "Gross yards"),
    ("KGS", "Kilograms"),
    ("KLR", "Kilolitre"),
    ("KME", "Kilometre"),
    ("LTR", "Litres"),
    ("MLT", "Millilitre"),
    ("MTR", "Metres"),
    ("MTS", "Metric ton"),
    ("NOS", "Numbers"),
    ("OTH", "Others"),
    ("PAC", "Packs"),
    ("PCS", "Pieces"),
    ("PRS", "Pairs"),
    ("QTL", "Quintal"),
    ("ROL", "Rolls"),
    ("SET", "Sets"),
    ("SQF", "Square feet"),
    ("SQM", "Square metres"),
    ("SQY", "Square yards"),
    ("TBS", "Tablets"),
    ("TGM", "Ten gross"),
    ("THD", "Thousands"),
    ("TON", "Tonnes"),
    ("TUB", "Tubes"),
    ("UGS", "US gallons"),
    ("UNT", "Units"),
    ("YDS", "Yards"),
];

pub fn is_uqc(code: &str) -> bool {
    UQC.iter().any(|(c, _)| *c == code)
}

fn stmt(sql: &str, values: Vec<Value>) -> Statement {
    Statement::from_sql_and_values(DbBackend::Postgres, sql, values)
}

// ----------------------------------------------------------------------
// tax.registration.save_details
// ----------------------------------------------------------------------

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct SaveDetails {
    pub registration_id: Uuid,
    /// The revision the person was looking at; 0 when none was saved.
    pub expected_revision: i32,
    pub legal_name: String,
    #[serde(default)]
    pub trade_name: Option<String>,
    pub address1: String,
    #[serde(default)]
    pub address2: Option<String>,
    pub place: String,
    pub pincode: String,
    pub state_code: String,
    #[serde(default)]
    pub phone: Option<String>,
    #[serde(default)]
    pub email: Option<String>,
    #[serde(default)]
    pub einvoice_applicable: bool,
}

fn required(field: &str, value: &str, max: usize) -> Result<String, CommandError> {
    let v = value.trim();
    let n = v.chars().count();
    if n == 0 || n > max || v.chars().any(char::is_control) {
        return Err(CommandError::forbidden(format!("{field}_invalid")));
    }
    Ok(v.to_string())
}

fn optional(field: &str, value: Option<&str>, max: usize) -> Result<Option<String>, CommandError> {
    match value.map(str::trim).filter(|v| !v.is_empty()) {
        Some(v) => required(field, v, max).map(Some),
        None => Ok(None),
    }
}

/// An Indian PIN code: six digits, the first not zero.
pub fn is_pincode(s: &str) -> bool {
    s.len() == 6 && s.bytes().all(|b| b.is_ascii_digit()) && !s.starts_with('0')
}

impl SaveDetails {
    /// The details trimmed, or the first field that cannot be used.
    pub fn checked(&self) -> Result<SaveDetails, CommandError> {
        let pincode = self.pincode.trim().to_string();
        if !is_pincode(&pincode) {
            return Err(CommandError::forbidden("pincode_invalid"));
        }
        let phone = optional("phone", self.phone.as_deref(), 12)?;
        if phone
            .as_deref()
            .is_some_and(|p| p.len() < 6 || !p.bytes().all(|b| b.is_ascii_digit()))
        {
            return Err(CommandError::forbidden("phone_invalid"));
        }
        let email = optional("email", self.email.as_deref(), 100)?;
        if email.as_deref().is_some_and(|e| {
            e.len() < 6
                || e.contains(char::is_whitespace)
                || e.split_once('@')
                    .is_none_or(|(name, host)| name.is_empty() || !host.contains('.'))
        }) {
            return Err(CommandError::forbidden("email_invalid"));
        }
        Ok(SaveDetails {
            registration_id: self.registration_id,
            expected_revision: self.expected_revision,
            legal_name: required("legal_name", &self.legal_name, 100)?,
            trade_name: optional("trade_name", self.trade_name.as_deref(), 100)?,
            address1: required("address1", &self.address1, 100)?,
            address2: optional("address2", self.address2.as_deref(), 100)?,
            place: required("place", &self.place, 50)?,
            pincode,
            state_code: self.state_code.trim().to_string(),
            phone,
            email,
            einvoice_applicable: self.einvoice_applicable,
        })
    }
}

async fn record_details(
    tx: &DatabaseTransaction,
    inv: &Invocation,
    input: &SaveDetails,
) -> Result<serde_json::Value, CommandError> {
    let registration = input.registration_id.to_string();
    let row = tx
        .query_one(stmt(
            "SELECT jurisdiction, registration_number FROM tenant_tax_registrations \
             WHERE id = $1::uuid FOR UPDATE",
            vec![registration.clone().into()],
        ))
        .await
        .map_err(CommandError::storage)?
        .ok_or_else(|| CommandError::not_found("tax_registration", &registration))?;
    let text = |col: &str| {
        row.try_get::<String>("", col)
            .map_err(CommandError::storage)
    };
    if text("jurisdiction")? != "IN" {
        return Err(CommandError::forbidden("registration_not_india_gst"));
    }
    let gstin = normalize_identity_value(&text("registration_number")?);
    let (state, _) =
        gstin_parts(&gstin).ok_or_else(|| CommandError::forbidden("registration_gstin_invalid"))?;
    if state != input.state_code {
        return Err(CommandError::forbidden(format!(
            "state_code_mismatch:{state}"
        )));
    }
    let current = tx
        .query_one(stmt(
            "SELECT COALESCE(MAX(revision), 0) AS revision FROM tax_registration_details \
             WHERE registration_id = $1::uuid",
            vec![registration.clone().into()],
        ))
        .await
        .map_err(CommandError::storage)?
        .ok_or_else(|| CommandError::dependency("details_revision"))?
        .try_get::<i32>("", "revision")
        .map_err(CommandError::storage)?;
    if current != input.expected_revision {
        return Err(CommandError::version_conflict(
            "tax_registration_details",
            &registration,
        ));
    }
    let detail_id = effect_identity(&inv.command_id, "tax-registration-details");
    let revision = current + 1;
    tx.execute(stmt(
        "INSERT INTO tax_registration_details \
         (detail_id, registration_id, revision, legal_name, trade_name, address1, address2, \
          place, pincode, state_code, phone, email, einvoice_applicable, command_id, \
          recorded_by_kind, recorded_by_id) \
         VALUES ($1::uuid, $2::uuid, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13, \
                 $14::uuid, $15, $16::uuid)",
        vec![
            detail_id.to_string().into(),
            registration.clone().into(),
            revision.into(),
            input.legal_name.clone().into(),
            input.trade_name.clone().into(),
            input.address1.clone().into(),
            input.address2.clone().into(),
            input.place.clone().into(),
            input.pincode.clone().into(),
            input.state_code.clone().into(),
            input.phone.clone().into(),
            input.email.clone().into(),
            input.einvoice_applicable.into(),
            inv.command_id.to_string().into(),
            inv.context.principal().kind_str().into(),
            inv.context.principal().id().to_string().into(),
        ],
    ))
    .await
    .map_err(CommandError::storage)?;
    Ok(json!({
        "registration_id": registration,
        "detail_id": detail_id.to_string(),
        "revision": revision,
        "einvoice_applicable": input.einvoice_applicable,
    }))
}

/// `tax.registration.save_details` (requirement 11.1).
pub async fn save_details(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    key: &str,
    input: SaveDetails,
) -> Result<Execution, CommandError> {
    require_configure(ctx)?;
    let input = input.checked()?;
    let payload = serde_json::to_value(&input)
        .map_err(|_| CommandError::dependency("details_serialization"))?;
    let env = envelope(
        ctx,
        SAVE_DETAILS_OPERATION,
        key,
        input.registration_id.to_string(),
        payload,
    );
    uow::execute(registry, ctx, env, move |tx, inv| {
        Box::pin(async move {
            let result = record_details(tx, &inv, &input).await?;
            Ok(recorded(
                "TAX_REGISTRATION",
                "tax-registration-details",
                result["detail_id"].as_str().unwrap_or_default(),
                result.clone(),
            ))
        })
    })
    .await
}

const DETAIL_JSON: &str = "json_build_object('detail_id', d.detail_id, \
    'registration_id', d.registration_id, 'revision', d.revision, \
    'legal_name', d.legal_name, 'trade_name', d.trade_name, 'address1', d.address1, \
    'address2', d.address2, 'place', d.place, 'pincode', d.pincode, \
    'state_code', d.state_code, 'phone', d.phone, 'email', d.email, \
    'einvoice_applicable', d.einvoice_applicable)::text AS details";

fn details_from(row: sea_orm::QueryResult) -> Result<serde_json::Value, CommandError> {
    let text = row
        .try_get::<String>("", "details")
        .map_err(CommandError::storage)?;
    serde_json::from_str(&text).map_err(|_| CommandError::dependency("details_decode"))
}

/// The latest seller details of a registration.
pub async fn current_details(
    tx: &DatabaseTransaction,
    registration_id: &Uuid,
) -> Result<Option<serde_json::Value>, CommandError> {
    tx.query_one(stmt(
        &format!(
            "SELECT {DETAIL_JSON} FROM tax_registration_details d \
             WHERE d.registration_id = $1::uuid ORDER BY d.revision DESC LIMIT 1"
        ),
        vec![registration_id.to_string().into()],
    ))
    .await
    .map_err(CommandError::storage)?
    .map(details_from)
    .transpose()
}

/// One revision of seller details, by id.
pub async fn details_by_id(
    tx: &DatabaseTransaction,
    detail_id: &Uuid,
) -> Result<Option<serde_json::Value>, CommandError> {
    tx.query_one(stmt(
        &format!(
            "SELECT {DETAIL_JSON} FROM tax_registration_details d WHERE d.detail_id = $1::uuid"
        ),
        vec![detail_id.to_string().into()],
    ))
    .await
    .map_err(CommandError::storage)?
    .map(details_from)
    .transpose()
}

// ----------------------------------------------------------------------
// commercial.uom.set_gst_uqc
// ----------------------------------------------------------------------

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct SetUqc {
    pub uom_code: String,
    pub expected_version: i64,
    /// A code of [`UQC`], or `null` to remove the mapping.
    pub gst_uqc: Option<String>,
}

/// `commercial.uom.set_gst_uqc` (requirement 11.2).
pub async fn set_uqc(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    key: &str,
    input: SetUqc,
) -> Result<Execution, CommandError> {
    require_write_scope(ctx)?;
    if !ctx.has_capability(capability::PARTY_WRITE) {
        return Err(CommandError::forbidden("capability:party:write"));
    }
    if input.gst_uqc.as_deref().is_some_and(|c| !is_uqc(c)) {
        return Err(CommandError::forbidden("gst_uqc_unknown"));
    }
    let payload =
        serde_json::to_value(&input).map_err(|_| CommandError::dependency("uqc_serialization"))?;
    let env = envelope(ctx, SET_UQC_OPERATION, key, input.uom_code.clone(), payload);
    uow::execute(registry, ctx, env, move |tx, inv| {
        Box::pin(async move {
            let entity = inv.context.entity_id().to_string();
            let locked = tx
                .query_one(stmt(
                    "SELECT row_version FROM units_of_measure \
                     WHERE entity_id = $1::uuid AND uom_code = $2 FOR UPDATE",
                    vec![entity.clone().into(), input.uom_code.clone().into()],
                ))
                .await
                .map_err(CommandError::storage)?
                .ok_or_else(|| CommandError::not_found("units_of_measure", &input.uom_code))?;
            let version = locked
                .try_get::<i64>("", "row_version")
                .map_err(CommandError::storage)?;
            if version != input.expected_version {
                return Err(CommandError::version_conflict(
                    "units_of_measure",
                    &input.uom_code,
                ));
            }
            tx.execute(stmt(
                "UPDATE units_of_measure SET gst_uqc = $3, row_version = row_version + 1 \
                 WHERE entity_id = $1::uuid AND uom_code = $2",
                vec![
                    entity.into(),
                    input.uom_code.clone().into(),
                    input.gst_uqc.clone().into(),
                ],
            ))
            .await
            .map_err(CommandError::storage)?;
            Ok(recorded(
                "UNIT_OF_MEASURE",
                "units_of_measure",
                &input.uom_code,
                json!({
                    "uom_code": input.uom_code,
                    "gst_uqc": input.gst_uqc,
                    "row_version": version + 1,
                }),
            ))
        })
    })
    .await
}

/// The entity's units with the code each maps to, and the codes to choose from.
pub async fn units(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
) -> Result<serde_json::Value, CommandError> {
    let rows = tx
        .query_all(stmt(
            "SELECT uom_code, label, gst_uqc, row_version FROM units_of_measure \
             WHERE entity_id = $1::uuid ORDER BY uom_code",
            vec![entity_id.to_string().into()],
        ))
        .await
        .map_err(CommandError::storage)?;
    let units = rows
        .iter()
        .map(|r| {
            Ok(json!({
                "uom_code": r.try_get::<String>("", "uom_code").map_err(CommandError::storage)?,
                "label": r.try_get::<String>("", "label").map_err(CommandError::storage)?,
                "gst_uqc": r
                    .try_get::<Option<String>>("", "gst_uqc")
                    .map_err(CommandError::storage)?,
                "row_version": r.try_get::<i64>("", "row_version").map_err(CommandError::storage)?,
            }))
        })
        .collect::<Result<Vec<_>, CommandError>>()?;
    Ok(json!({
        "units": units,
        "codes": UQC
            .iter()
            .map(|(code, name)| json!({ "code": code, "name": name }))
            .collect::<Vec<_>>(),
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn details() -> SaveDetails {
        SaveDetails {
            registration_id: Uuid::nil(),
            expected_revision: 0,
            legal_name: " Asha Traders ".into(),
            trade_name: Some("  ".into()),
            address1: "12 Market Road".into(),
            address2: None,
            place: "Mumbai".into(),
            pincode: "400001".into(),
            state_code: "27".into(),
            phone: Some("9820098200".into()),
            email: Some("accounts@asha.example.in".into()),
            einvoice_applicable: true,
        }
    }

    #[test]
    fn details_are_trimmed_and_blank_means_absent() {
        let ok = details().checked().expect("valid");
        assert_eq!(ok.legal_name, "Asha Traders");
        assert_eq!(ok.trade_name, None);
    }

    #[test]
    fn each_unusable_field_is_named() {
        type Break = fn(&mut SaveDetails);
        let cases: [(Break, &str); 8] = [
            (|d| d.legal_name = " ".into(), "legal_name_invalid"),
            (|d| d.address1 = "x".repeat(101), "address1_invalid"),
            (|d| d.place = "a\nb".into(), "place_invalid"),
            (|d| d.pincode = "040001".into(), "pincode_invalid"),
            (|d| d.pincode = "4000".into(), "pincode_invalid"),
            (|d| d.phone = Some("+91 98200".into()), "phone_invalid"),
            (|d| d.email = Some("asha@".into()), "email_invalid"),
            (
                |d| d.email = Some("no-at.example.in".into()),
                "email_invalid",
            ),
        ];
        for (break_it, reason) in cases {
            let mut d = details();
            break_it(&mut d);
            assert_eq!(
                d.checked().map(|_| ()).map_err(|e| e.reason().to_string()),
                Err(reason.to_string())
            );
        }
    }

    #[test]
    fn the_unit_codes_are_sorted_unique_and_three_letters() {
        assert!(UQC.windows(2).all(|w| w[0].0 < w[1].0));
        assert!(UQC.iter().all(|(c, n)| c.len() == 3
            && c.bytes().all(|b| b.is_ascii_uppercase())
            && !n.is_empty()));
        assert!(is_uqc("NOS") && !is_uqc("nos") && !is_uqc("EA"));
    }
}
