//! The sender profile: how the business presents itself on what it sends.
//! Append-only revisions; the newest one is in force.

use base64::{engine::general_purpose::STANDARD, Engine as _};
use sea_orm::{ConnectionTrait, DatabaseTransaction};
use serde_json::{json, Map, Value};
use uuid::Uuid;

use super::{changed, envelope, id, require, row, stmt};
use crate::db::DbRegistry;
use crate::finance::authorization::{capability as cap, ResolvedExecutionContext};
use crate::finance::commands::error::CommandError;
use crate::finance::commands::principal::require_user_principal;
use crate::finance::commands::uow::{self, Execution};
use crate::finance::integrations::document_delivery::recipients::validate_address;
use crate::finance::integrations::document_delivery::types::DeliveryChannel;

pub const OP_SAVE: &str = "commercial.sender_profile.save";
const EFFECT: &str = "SENDER_PROFILE";
const KIND: &str = "sender_profile";

pub const MAX_LOGO_BYTES: usize = 40 * 1024;
const MAX_ADDRESS_LINES: usize = 4;

/// The plain text fields and the most characters each may hold.
const FIELDS: &[(&str, usize)] = &[
    ("business_name", 120),
    ("city", 80),
    ("state", 80),
    ("postal_code", 20),
    ("country", 2),
    ("phone", 40),
    ("tax_id_label", 20),
    ("tax_id", 40),
    ("upi_id", 100),
    ("reply_to_email", 254),
    ("footer_note", 500),
];
const BANK_FIELDS: &[(&str, usize)] = &[
    ("account_name", 120),
    ("account_number", 40),
    ("bank_name", 120),
    ("branch", 120),
    ("routing_label", 20),
    ("routing_code", 40),
];

/// What a save does to the logo.
#[derive(Debug, Clone)]
pub enum LogoChange {
    Keep,
    Remove,
    Set { mime: &'static str, bytes: Vec<u8> },
}

/// A checked profile, ready to store.
#[derive(Debug, Clone)]
pub struct ProfileDraft {
    pub profile: Value,
    pub logo: LogoChange,
}

fn invalid(field: &str, why: &str) -> CommandError {
    CommandError::forbidden(format!("sender_profile_invalid:{field}:{why}"))
}

fn clean(from: &Value, field: &str, max: usize) -> Result<Option<String>, CommandError> {
    let raw = match from.get(field) {
        None | Some(Value::Null) => return Ok(None),
        Some(Value::String(s)) => s.trim(),
        Some(_) => return Err(invalid(field, "expected_text")),
    };
    if raw.chars().any(char::is_control) {
        return Err(invalid(field, "control_character"));
    }
    if raw.chars().count() > max {
        return Err(invalid(field, "too_long"));
    }
    Ok((!raw.is_empty()).then(|| raw.to_string()))
}

fn fields(from: &Value, wanted: &[(&str, usize)]) -> Result<Map<String, Value>, CommandError> {
    let mut out = Map::new();
    for (field, max) in wanted {
        if let Some(value) = clean(from, field, *max)? {
            out.insert((*field).to_string(), json!(value));
        }
    }
    Ok(out)
}

/// `name@handle`, as a UPI app accepts it.
fn valid_upi(raw: &str) -> bool {
    let Some((name, handle)) = raw.split_once('@') else {
        return false;
    };
    (2..=80).contains(&name.len())
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'_'))
        && (2..=40).contains(&handle.len())
        && handle.bytes().all(|b| b.is_ascii_alphanumeric())
}

fn logo_of(payload: &Value) -> Result<LogoChange, CommandError> {
    let Some(raw) = payload.get("logo_base64").filter(|v| !v.is_null()) else {
        let remove = payload.get("remove_logo").and_then(Value::as_bool);
        return Ok(if remove == Some(true) {
            LogoChange::Remove
        } else {
            LogoChange::Keep
        });
    };
    let bytes = raw
        .as_str()
        .and_then(|s| STANDARD.decode(s.trim()).ok())
        .ok_or_else(|| invalid("logo", "expected_base64"))?;
    if bytes.is_empty() || bytes.len() > MAX_LOGO_BYTES {
        return Err(invalid("logo", "size"));
    }
    let mime = if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        "image/png"
    } else if bytes.starts_with(&[0xff, 0xd8, 0xff]) {
        "image/jpeg"
    } else {
        return Err(invalid("logo", "expected_png_or_jpeg"));
    };
    Ok(LogoChange::Set { mime, bytes })
}

impl ProfileDraft {
    /// Check and normalise what a person typed.
    pub fn parse(payload: &Value) -> Result<Self, CommandError> {
        let mut profile = fields(payload, FIELDS)?;
        if !profile.contains_key("business_name") {
            return Err(invalid("business_name", "required"));
        }
        if let Some(country) = profile.get_mut("country") {
            let code = country.as_str().unwrap_or_default().to_ascii_uppercase();
            if code.len() != 2 || !code.bytes().all(|b| b.is_ascii_uppercase()) {
                return Err(invalid("country", "expected_two_letter_code"));
            }
            *country = json!(code);
        }
        if let Some(upi) = profile.get("upi_id").and_then(Value::as_str) {
            if !valid_upi(upi) {
                return Err(invalid("upi_id", "expected_name_at_handle"));
            }
        }
        if let Some(address) = profile.get("reply_to_email").and_then(Value::as_str) {
            validate_address(DeliveryChannel::Email, address)
                .map_err(|_| invalid("reply_to_email", "expected_email"))?;
        }
        let lines = match payload.get("address_lines") {
            None | Some(Value::Null) => Vec::new(),
            Some(Value::Array(lines)) if lines.len() <= MAX_ADDRESS_LINES => lines
                .iter()
                .map(|line| clean(&json!({ "address_lines": line }), "address_lines", 120))
                .collect::<Result<Vec<_>, _>>()?
                .into_iter()
                .flatten()
                .collect(),
            Some(_) => return Err(invalid("address_lines", "expected_up_to_four_lines")),
        };
        profile.insert("address_lines".into(), json!(lines));
        if let Some(bank) = payload.get("bank").filter(|v| !v.is_null()) {
            if !bank.is_object() {
                return Err(invalid("bank", "expected_object"));
            }
            let bank = fields(bank, BANK_FIELDS)?;
            if !bank.is_empty() {
                if !bank.contains_key("account_number") {
                    return Err(invalid("bank", "account_number_required"));
                }
                profile.insert("bank".into(), Value::Object(bank));
            }
        }
        Ok(Self {
            profile: Value::Object(profile),
            logo: logo_of(payload)?,
        })
    }
}

/// The profile in force: `{revision, profile, logo_sha256, created_at}`.
pub async fn current(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
) -> Result<Option<Value>, sea_orm::DbErr> {
    row(
        tx,
        "SELECT revision, profile, logo_sha256, created_at FROM sender_profile_revisions \
         WHERE entity_id = $1::uuid ORDER BY revision DESC LIMIT 1",
        vec![id(entity_id)],
    )
    .await
}

/// `(mime, bytes)` of a stored logo.
pub async fn logo(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    sha256: &str,
) -> Result<Option<(String, Vec<u8>)>, sea_orm::DbErr> {
    tx.query_one(stmt(
        "SELECT mime_type, bytes FROM sender_logos WHERE entity_id = $1::uuid AND sha256 = $2",
        vec![id(entity_id), sha256.into()],
    ))
    .await?
    .map(|r| Ok((r.try_get("", "mime_type")?, r.try_get("", "bytes")?)))
    .transpose()
}

/// `commercial.sender_profile.save` — append a revision. `expected_revision` is
/// the one the person edited (0 for the first). The logo's bytes stay out of the
/// receipt; its hash is what the payload digest covers.
pub async fn save(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
    expected_revision: i64,
    draft: ProfileDraft,
) -> Result<Execution, CommandError> {
    // Where customers are told to pay: only a person sets it.
    require_user_principal(ctx)?;
    require(ctx, cap::ENTITY_MANAGE)?;
    let logo = match &draft.logo {
        LogoChange::Keep => json!("KEEP"),
        LogoChange::Remove => json!("REMOVE"),
        LogoChange::Set { bytes, .. } => json!(crate::media::backend::sha256_hex(bytes)),
    };
    let payload = json!({
        "expected_revision": expected_revision,
        "profile": draft.profile,
        "logo": logo,
    });
    let env = envelope(ctx, OP_SAVE, idempotency_key, payload, None);
    uow::execute(registry, ctx, env, move |tx, inv| {
        Box::pin(async move {
            let entity_id = inv.envelope.entity_id;
            tx.execute(stmt(
                "SELECT pg_advisory_xact_lock(hashtextextended('sender_profile:' || $1, 0))",
                vec![id(&entity_id)],
            ))
            .await?;
            let before = current(tx, &entity_id).await?;
            let held = before
                .as_ref()
                .and_then(|p| p["revision"].as_i64())
                .unwrap_or(0);
            if held != expected_revision {
                return Err(CommandError::version_conflict(KIND, entity_id));
            }
            let logo_sha256 = match draft.logo {
                LogoChange::Keep => before
                    .as_ref()
                    .and_then(|p| p["logo_sha256"].as_str().map(str::to_string)),
                LogoChange::Remove => None,
                LogoChange::Set { mime, bytes } => {
                    let sha256 = crate::media::backend::sha256_hex(&bytes);
                    // Refuse a picture the PDF could not draw while the person
                    // is still at the form.
                    super::image::decode(mime, &bytes).map_err(|why| invalid("logo", why))?;
                    tx.execute(stmt(
                        "INSERT INTO sender_logos (entity_id, sha256, mime_type, bytes) \
                         VALUES ($1::uuid, $2, $3, $4) ON CONFLICT DO NOTHING",
                        vec![
                            id(&entity_id),
                            sha256.clone().into(),
                            mime.into(),
                            bytes.into(),
                        ],
                    ))
                    .await?;
                    Some(sha256)
                }
            };
            let revision = held + 1;
            tx.execute(stmt(
                "INSERT INTO sender_profile_revisions (entity_id, revision, profile, \
                 logo_sha256, created_command_id, created_by_kind, created_by_id) \
                 VALUES ($1::uuid, $2, $3::jsonb, $4, $5::uuid, $6, $7::uuid)",
                vec![
                    id(&entity_id),
                    (revision as i32).into(),
                    draft.profile.to_string().into(),
                    logo_sha256.clone().into(),
                    id(&inv.command_id),
                    inv.context.principal().kind_str().into(),
                    inv.context.principal().id().to_string().into(),
                ],
            ))
            .await?;
            let (ids, effects) = changed(KIND, EFFECT, format!("{entity_id}:{revision}"));
            Ok(uow::succeeded(
                json!({ "revision": revision, "logo_sha256": logo_sha256 }),
                ids,
                effects,
            ))
        })
    })
    .await
}

#[cfg(test)]
mod tests {
    use super::*;

    fn refusal(payload: Value) -> String {
        ProfileDraft::parse(&payload)
            .unwrap_err()
            .reason()
            .to_string()
    }

    #[test]
    fn a_profile_keeps_what_was_typed_and_drops_blanks() {
        let draft = ProfileDraft::parse(&json!({
            "business_name": "  Aster Studio ", "country": "in", "phone": " ",
            "address_lines": ["12 MG Road", "", "Ashok Nagar"],
            "bank": {"account_number": "0012 3456", "routing_code": "HDFC0000001"},
            "upi_id": "aster@okhdfc", "reply_to_email": "billing@aster.example",
        }))
        .unwrap();
        assert_eq!(draft.profile["business_name"], "Aster Studio");
        assert_eq!(draft.profile["country"], "IN");
        assert_eq!(
            draft.profile["address_lines"],
            json!(["12 MG Road", "Ashok Nagar"])
        );
        assert!(draft.profile.get("phone").is_none());
        assert!(matches!(draft.logo, LogoChange::Keep));
    }

    #[test]
    fn what_could_mislead_a_customer_is_refused() {
        let with = |field: &str, value: Value| {
            let mut p = json!({"business_name": "Aster"});
            p[field] = value;
            refusal(p)
        };
        assert_eq!(
            refusal(json!({})),
            "sender_profile_invalid:business_name:required"
        );
        for (field, value) in [
            ("business_name", json!("Aster\nBcc: x")),
            ("upi_id", json!("aster")),
            ("upi_id", json!("aster@ok&am=1")),
            ("reply_to_email", json!("not an address")),
            ("country", json!("I1")),
            ("bank", json!({"bank_name": "HDFC"})),
            ("address_lines", json!(["1", "2", "3", "4", "5"])),
            ("logo_base64", json!("R0lGODlhAQABAAAAACw=")),
            (
                "logo_base64",
                json!(STANDARD.encode(vec![0u8; MAX_LOGO_BYTES + 1])),
            ),
        ] {
            assert!(
                with(field, value.clone()).starts_with("sender_profile_invalid:"),
                "{field} {value}"
            );
        }
    }
}
