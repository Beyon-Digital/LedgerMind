//! `party.create`: add a customer or a vendor through `commercial.party.create`.
//!
//! Nothing posts and no money moves. The model sees a narrow schema: a name, who
//! the party is (company or person), whether it is a customer, a vendor or both,
//! and optionally an email, a GSTIN, a default currency and a note. It cannot
//! open the PAYEE role (that is what makes a party payable), set a credit limit,
//! payment terms, an external reference or a tax treatment, add addresses, or
//! ask to create past a duplicate: the domain's own duplicate check on a tax
//! number stands, and the approver reads what is created.
//!
//! It is `Review::Always`: a person's click is needed whatever the workspace
//! policy says, because a party is master data that later invoices and payments
//! rely on.

use serde_json::{json, Map, Value};

use super::super::tool::{BoxFut, ReachError, ReachTool, Review, ToolFacts, Undo};
use super::common;
use crate::db::DbRegistry;
use crate::finance::authorization::ResolvedExecutionContext;
use crate::finance::commands::error::CommandError;
use crate::finance::commands::uow::Execution;
use crate::finance::commercial::master_data::service::{self, OP_PARTY_CREATE};
use crate::finance::commercial::master_data::types::{
    ChannelInput, ChannelKind, PartyCreateSpec, PartyKind, PartyRoleKind, TaxIdentityInput,
};
use crate::finance::commercial::master_data::validate::check_identity;
use crate::finance::copilot::readable::{undo_sentence, Accounts, Change, ReadableChange, Tax};

const MAX_NAME: usize = 255;
const MAX_EMAIL: usize = 254;
const MAX_NOTES: usize = 500;
const KEYS: &[&str] = &[
    "display_name",
    "party_kind",
    "roles",
    "email",
    "gstin",
    "default_currency",
    "notes",
];
/// The roles a model may open. PAYEE makes a party payable, so it stays a
/// person's choice.
const ROLES: &[&str] = &["CUSTOMER", "VENDOR"];

pub struct PartyCreateTool;

pub static PARTY_CREATE: PartyCreateTool = PartyCreateTool;

impl ReachTool for PartyCreateTool {
    fn name(&self) -> &'static str {
        "party.create"
    }
    fn op(&self) -> &'static str {
        OP_PARTY_CREATE
    }
    fn caps_all(&self) -> &'static [&'static str] {
        &["party:write"]
    }
    fn review(&self) -> Review {
        Review::Always
    }
    fn amount_bearing(&self) -> bool {
        false
    }
    fn undo(&self) -> Undo {
        // A party is only ever added; a person makes it inactive on its screen.
        Undo::CreationOnly
    }
    fn compensator(&self) -> Option<&'static str> {
        None
    }
    fn groups(&self) -> &'static [&'static str] {
        &["directory"]
    }
    fn description(&self) -> &'static str {
        "Add a customer or vendor: name, whether it is a company or a person, its role(s), and optionally email, GSTIN, default currency and a note. Nothing is posted."
    }
    fn schema(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "display_name": {"type": "string", "maxLength": MAX_NAME},
                "party_kind": {"type": "string", "enum": ["ORGANIZATION", "PERSON"], "description": "ORGANIZATION (default) or PERSON."},
                "roles": {
                    "type": "array",
                    "items": {"type": "string", "enum": ROLES},
                    "minItems": 1,
                    "maxItems": 2,
                    "description": "CUSTOMER, VENDOR, or both."
                },
                "email": {"type": "string", "maxLength": MAX_EMAIL},
                "gstin": {"type": "string", "description": "15-character Indian GSTIN."},
                "default_currency": {"type": "string", "description": "3-letter code, e.g. INR."},
                "notes": {"type": "string", "maxLength": MAX_NOTES}
            },
            "required": ["display_name", "roles"],
            "additionalProperties": false
        })
    }

    fn normalise(&self, raw: &Value) -> Result<Value, ReachError> {
        let o = common::object(raw, "the arguments")?;
        common::only_keys(o, KEYS, "the arguments")?;
        let name = common::text(o, "display_name", MAX_NAME, true)?.unwrap_or_default();
        let kind = party_kind(o)?;
        let roles = roles(o)?;
        let mut out = Map::new();
        out.insert("display_name".into(), json!(name));
        out.insert("party_kind".into(), json!(kind));
        out.insert("roles".into(), json!(roles));
        if let Some(email) = common::text(o, "email", MAX_EMAIL, false)? {
            if !email.is_empty() {
                out.insert("email".into(), json!(email_address(&email)?));
            }
        }
        if let Some(gstin) = common::text(o, "gstin", 15, false)? {
            if !gstin.is_empty() {
                let normalised = check_identity("IN", "GSTIN", &gstin)
                    .map_err(|_| ReachError::Invalid("gstin is not a valid GSTIN".into()))?;
                out.insert("gstin".into(), json!(normalised));
            }
        }
        if o.get("default_currency").is_some_and(|v| !v.is_null()) {
            out.insert(
                "default_currency".into(),
                json!(common::currency(o, "default_currency")?),
            );
        }
        if let Some(notes) = common::text(o, "notes", MAX_NOTES, false)? {
            if !notes.is_empty() {
                out.insert("notes".into(), json!(notes));
            }
        }
        Ok(Value::Object(out))
    }

    fn facts<'a>(
        &'a self,
        _registry: &'a DbRegistry,
        _ctx: &'a ResolvedExecutionContext,
        payload: &'a Value,
    ) -> BoxFut<'a, Result<ToolFacts, ReachError>> {
        Box::pin(async move {
            // What the approver reads, and what makes a renamed or re-roled
            // request a different one for the facts hash.
            let mut display = Map::new();
            display.insert("display_name".into(), payload["display_name"].clone());
            display.insert("roles".into(), payload["roles"].clone());
            Ok(ToolFacts {
                display,
                ..ToolFacts::default()
            })
        })
    }

    fn exec<'a>(
        &'a self,
        registry: &'a DbRegistry,
        ctx: &'a ResolvedExecutionContext,
        idempotency_key: &'a str,
        payload: &'a Value,
    ) -> BoxFut<'a, Result<Execution, CommandError>> {
        Box::pin(async move {
            let spec = spec_from(payload)
                .ok_or_else(|| CommandError::forbidden("party_payload_invalid"))?;
            service::create_party(registry, ctx, idempotency_key, spec)
                .await
                .map_err(CommandError::from)
        })
    }

    fn readable(&self, payload: &Value, _facts: &ToolFacts) -> ReadableChange {
        let name = payload["display_name"].as_str().unwrap_or("a party");
        let roles = role_words(payload);
        let mut change = ReadableChange::new(
            format!("Add {name} as {roles}"),
            Accounts::None {
                reason: "No ledger entry is written.".to_string(),
            },
            Tax::None {
                reason: "No tax is recorded.".to_string(),
            },
            undo_sentence(self.undo()),
        )
        .with_change(Change {
            subject: name.to_string(),
            field: "Role".to_string(),
            before: None,
            after: Some(roles),
        });
        for (field, key) in [
            ("Email", "email"),
            ("GSTIN", "gstin"),
            ("Default currency", "default_currency"),
        ] {
            if let Some(value) = payload.get(key).and_then(Value::as_str) {
                change = change.with_change(Change {
                    subject: name.to_string(),
                    field: field.to_string(),
                    before: None,
                    after: Some(value.to_string()),
                });
            }
        }
        change.with_model_text("Note", payload["notes"].as_str().unwrap_or_default())
    }
}

fn party_kind(o: &Map<String, Value>) -> Result<&'static str, ReachError> {
    match o.get("party_kind") {
        None | Some(Value::Null) => Ok("ORGANIZATION"),
        Some(Value::String(s)) => match s.trim().to_ascii_uppercase().as_str() {
            "ORGANIZATION" => Ok("ORGANIZATION"),
            "PERSON" => Ok("PERSON"),
            _ => Err(ReachError::Invalid(
                "party_kind must be ORGANIZATION or PERSON".into(),
            )),
        },
        Some(_) => Err(ReachError::Invalid("party_kind must be text".into())),
    }
}

/// The roles, upper-cased, de-duplicated and in a fixed order, so the same
/// request always digests the same.
fn roles(o: &Map<String, Value>) -> Result<Vec<&'static str>, ReachError> {
    let list = o
        .get("roles")
        .and_then(Value::as_array)
        .ok_or_else(|| ReachError::Invalid("roles is required".into()))?;
    let mut picked: Vec<&'static str> = Vec::new();
    for item in list {
        let role = item
            .as_str()
            .map(|s| s.trim().to_ascii_uppercase())
            .and_then(|s| ROLES.iter().find(|r| **r == s).copied())
            .ok_or_else(|| ReachError::Invalid("a role must be CUSTOMER or VENDOR".into()))?;
        if !picked.contains(&role) {
            picked.push(role);
        }
    }
    if picked.is_empty() {
        return Err(ReachError::Invalid("choose at least one role".into()));
    }
    picked.sort_unstable();
    Ok(picked)
}

/// An email address in the shape a person would type: one `@`, something on both
/// sides, a dot in the domain, no spaces. Lower-cased so the approver and the
/// record agree.
fn email_address(value: &str) -> Result<String, ReachError> {
    let lower = value.trim().to_ascii_lowercase();
    let ok = lower.split_once('@').is_some_and(|(local, domain)| {
        !local.is_empty()
            && !domain.contains('@')
            && domain.contains('.')
            && !domain.starts_with('.')
            && !domain.ends_with('.')
    }) && !lower.chars().any(char::is_whitespace);
    if ok {
        Ok(lower)
    } else {
        Err(ReachError::Invalid("email is not a valid address".into()))
    }
}

fn role_words(payload: &Value) -> String {
    let roles: Vec<String> = payload["roles"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .map(|r| r.to_ascii_lowercase())
        .collect();
    if roles.is_empty() {
        "a party".to_string()
    } else {
        roles.join(" and ")
    }
}

/// The domain spec for a normalised payload. Everything a model may not choose
/// is fixed here.
fn spec_from(payload: &Value) -> Option<PartyCreateSpec> {
    let roles = payload["roles"]
        .as_array()?
        .iter()
        .map(|r| PartyRoleKind::parse(r.as_str()?))
        .collect::<Option<Vec<_>>>()?;
    let channels = payload
        .get("email")
        .and_then(Value::as_str)
        .map(|email| {
            vec![ChannelInput {
                channel_id: None,
                channel_key: "email".to_string(),
                channel: ChannelKind::Email,
                channel_value: email.to_string(),
                is_primary: true,
            }]
        })
        .unwrap_or_default();
    let tax_identities = payload
        .get("gstin")
        .and_then(Value::as_str)
        .map(|gstin| {
            vec![TaxIdentityInput {
                jurisdiction: "IN".to_string(),
                identity_type: "GSTIN".to_string(),
                identity_value: gstin.to_string(),
                valid_from: None,
                valid_to: None,
            }]
        })
        .unwrap_or_default();
    Some(PartyCreateSpec {
        display_name: payload["display_name"].as_str()?.to_string(),
        party_kind: PartyKind::parse(payload["party_kind"].as_str()?)?,
        external_ref: None,
        notes: payload
            .get("notes")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string(),
        default_payment_terms_id: None,
        credit_limit: None,
        default_currency: payload
            .get("default_currency")
            .and_then(Value::as_str)
            .map(str::to_string),
        tax_treatment: None,
        acknowledge_duplicates: false,
        roles,
        addresses: Vec::new(),
        channels,
        tax_identities,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn norm(args: Value) -> Result<Value, ReachError> {
        PARTY_CREATE.normalise(&args)
    }

    /// A GSTIN with a correct checksum, computed with the same base-36 algorithm
    /// the domain verifies.
    fn gstin() -> String {
        let body = "27AAPFU0939F1Z";
        let digits = "0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZ";
        let mut sum = 0usize;
        for (index, c) in body.chars().enumerate() {
            let value = digits.find(c).unwrap();
            let factor = if index % 2 == 0 { 1 } else { 2 };
            let product = value * factor;
            sum += product / 36 + product % 36;
        }
        let check = (36 - sum % 36) % 36;
        let gstin = format!("{body}{}", digits.chars().nth(check).unwrap());
        assert!(
            crate::tax::gst::valid_gstin(&gstin),
            "fixture GSTIN is valid"
        );
        gstin
    }

    #[test]
    fn a_minimal_request_gets_its_defaults_and_roles_in_a_fixed_order() {
        let n = norm(
            json!({"display_name": "  Acme Traders  ", "roles": ["vendor", "customer", "VENDOR"]}),
        )
        .unwrap();
        assert_eq!(n["display_name"], "Acme Traders");
        assert_eq!(n["party_kind"], "ORGANIZATION");
        assert_eq!(n["roles"], json!(["CUSTOMER", "VENDOR"]));
        assert!(n.get("email").is_none() && n.get("gstin").is_none());
        // A normalised payload normalises to itself.
        assert_eq!(norm(n.clone()).unwrap(), n);
    }

    #[test]
    fn optional_fields_are_canonicalised_and_kept_through_a_second_pass() {
        let valid = gstin();
        let n = norm(json!({
            "display_name": "Acme",
            "party_kind": "person",
            "roles": ["CUSTOMER"],
            "email": " Billing@Acme.CO.in ",
            "gstin": valid.to_ascii_lowercase(),
            "default_currency": "inr",
            "notes": "  net 30  "
        }))
        .unwrap();
        assert_eq!(n["party_kind"], "PERSON");
        assert_eq!(n["email"], "billing@acme.co.in");
        assert_eq!(n["gstin"], valid);
        assert_eq!(n["default_currency"], "INR");
        assert_eq!(n["notes"], "net 30");
        assert_eq!(norm(n.clone()).unwrap(), n);
    }

    #[test]
    fn blank_optional_fields_are_left_out() {
        let n = norm(json!({"display_name": "Acme", "roles": ["VENDOR"], "email": " ", "notes": "", "gstin": ""}))
            .unwrap();
        for key in ["email", "notes", "gstin"] {
            assert!(n.get(key).is_none(), "{key}");
        }
    }

    #[test]
    fn what_a_model_may_not_choose_is_refused() {
        for (key, value) in [
            ("external_ref", json!("X1")),
            ("credit_limit", json!("100000")),
            (
                "default_payment_terms_id",
                json!("6f9619ff-8b86-d011-b42d-00c04fc964ff"),
            ),
            ("tax_treatment", json!("REGISTERED")),
            ("acknowledge_duplicates", json!(true)),
            ("addresses", json!([])),
            ("party_id", json!("6f9619ff-8b86-d011-b42d-00c04fc964ff")),
        ] {
            let mut args = json!({"display_name": "Acme", "roles": ["VENDOR"]});
            args[key] = value;
            assert!(norm(args).is_err(), "{key} accepted");
        }
        // PAYEE makes a party payable: a person's choice.
        assert!(norm(json!({"display_name": "Acme", "roles": ["PAYEE"]})).is_err());
        assert!(norm(json!({"display_name": "Acme", "roles": ["CUSTOMER", "PAYEE"]})).is_err());
    }

    #[test]
    fn bad_values_fail_inline_before_any_approval() {
        let base = || json!({"display_name": "Acme", "roles": ["CUSTOMER"]});
        let with = |key: &str, value: Value| {
            let mut args = base();
            args[key] = value;
            args
        };
        assert!(norm(json!({"roles": ["CUSTOMER"]})).is_err());
        assert!(norm(json!({"display_name": "   ", "roles": ["CUSTOMER"]})).is_err());
        assert!(norm(json!({"display_name": "Acme", "roles": []})).is_err());
        assert!(norm(json!({"display_name": "Acme"})).is_err());
        assert!(norm(json!({"display_name": "Acme", "roles": "CUSTOMER"})).is_err());
        assert!(norm(with("display_name", json!("x".repeat(256)))).is_err());
        assert!(norm(with("display_name", json!("Ac\u{0}me"))).is_err());
        assert!(norm(with("display_name", json!("Ac\u{202E}me"))).is_err());
        assert!(norm(with("party_kind", json!("TRUST"))).is_err());
        for email in [
            "nope",
            "a@b",
            "@acme.com",
            "a@@acme.com",
            "a b@acme.com",
            "a@.com",
            "a@acme.",
        ] {
            assert!(norm(with("email", json!(email))).is_err(), "{email}");
        }
        assert!(norm(with("gstin", json!("27AAPFU0939F1ZZ"))).is_err());
        assert!(norm(with("gstin", json!("short"))).is_err());
        assert!(norm(with("default_currency", json!("rupee"))).is_err());
        assert!(norm(with("notes", json!("n".repeat(501)))).is_err());
        assert!(norm(json!("not an object")).is_err());
    }

    #[test]
    fn the_domain_spec_pins_everything_the_model_cannot_choose() {
        let valid = gstin();
        let payload = norm(json!({
            "display_name": "Acme", "roles": ["CUSTOMER", "VENDOR"], "email": "a@acme.com",
            "gstin": valid, "default_currency": "INR", "notes": "hi"
        }))
        .unwrap();
        let spec = spec_from(&payload).unwrap();
        assert_eq!(spec.display_name, "Acme");
        assert_eq!(spec.party_kind, PartyKind::Organization);
        assert_eq!(
            spec.roles,
            vec![PartyRoleKind::Customer, PartyRoleKind::Vendor]
        );
        assert!(!spec.acknowledge_duplicates);
        assert!(spec.external_ref.is_none());
        assert!(spec.credit_limit.is_none() && spec.default_payment_terms_id.is_none());
        assert!(spec.tax_treatment.is_none() && spec.addresses.is_empty());
        assert_eq!(spec.channels.len(), 1);
        assert_eq!(spec.channels[0].channel_value, "a@acme.com");
        assert_eq!(spec.tax_identities.len(), 1);
        assert_eq!(spec.tax_identities[0].identity_type, "GSTIN");
        assert_eq!(spec.default_currency.as_deref(), Some("INR"));
    }

    #[test]
    fn the_approver_reads_who_is_added_and_as_what() {
        let payload = norm(json!({"display_name": "Acme", "roles": ["CUSTOMER", "VENDOR"], "email": "a@acme.com", "notes": "net 30"}))
            .unwrap();
        let readable = PARTY_CREATE.readable(&payload, &ToolFacts::default());
        let text = serde_json::to_string(&readable).unwrap();
        assert!(text.contains("Add Acme as customer and vendor"));
        assert!(text.contains("a@acme.com"));
        assert!(text.contains("net 30"));
    }
}
