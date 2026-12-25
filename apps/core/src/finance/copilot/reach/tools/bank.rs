//! `bank.open_account`: add a bank account through `banking.account.open`.
//!
//! Nothing posts and no money moves, and the raw account number never reaches
//! the model or the record: only the last four digits are kept, as the screen
//! does. The model chooses the account's name, currency and import format, and
//! the ledger (asset) account it posts to, looked up first with `list_accounts`.
//! That ledger account decides where later bank matching posts, so staging
//! checks it exists, is active and is an asset account, and the approver reads
//! its number and name. The clearing account, the linked party and the posting
//! role are not the model's to set.
//!
//! It is `Review::Always`: a person's click is needed whatever the workspace
//! policy says.

use sea_orm::{ConnectionTrait, DbBackend, Statement};
use serde_json::{json, Map, Value};
use uuid::Uuid;

use super::super::tool::{BoxFut, ReachError, ReachTool, Review, Source, ToolFacts, Undo};
use super::common;
use crate::db::DbRegistry;
use crate::finance::authorization::ResolvedExecutionContext;
use crate::finance::banking::service::open_bank_account;
use crate::finance::banking::types::{BankAccountSpec, Connector, PostingRole};
use crate::finance::commands::error::CommandError;
use crate::finance::commands::uow::Execution;
use crate::finance::copilot::grounding::resolver::read_tx;
use crate::finance::copilot::readable::{undo_sentence, Accounts, Change, ReadableChange, Tax};

const MAX_NAME: usize = 100;
const KEYS: &[&str] = &[
    "display_name",
    "institution",
    "currency",
    "last_four",
    "connector",
    "ledger_account_id",
];
const CONNECTORS: &[&str] = &["CSV", "OFX", "QFX", "MT940", "CAMT053", "MANUAL"];
const SOURCE_KIND: &str = "LEDGER_ACCOUNT";

pub struct BankOpenAccountTool;

pub static BANK_OPEN_ACCOUNT: BankOpenAccountTool = BankOpenAccountTool;

impl ReachTool for BankOpenAccountTool {
    fn name(&self) -> &'static str {
        "bank.open_account"
    }
    fn op(&self) -> &'static str {
        "banking.account.open"
    }
    fn caps_all(&self) -> &'static [&'static str] {
        &["bank:import"]
    }
    fn review(&self) -> Review {
        Review::Always
    }
    fn amount_bearing(&self) -> bool {
        false
    }
    fn undo(&self) -> Undo {
        // An account is only ever added; a person closes it on its screen.
        Undo::CreationOnly
    }
    fn compensator(&self) -> Option<&'static str> {
        None
    }
    fn groups(&self) -> &'static [&'static str] {
        &["banking"]
    }
    fn description(&self) -> &'static str {
        "Add a bank account: a name, currency, the last four digits, and the asset ledger account it posts to (from list_accounts). Nothing is posted."
    }
    fn schema(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "display_name": {"type": "string", "maxLength": MAX_NAME},
                "institution": {"type": "string", "maxLength": MAX_NAME},
                "currency": {"type": "string", "description": "3-letter code, e.g. INR."},
                "last_four": {"type": "string", "pattern": "^[0-9]{4}$", "description": "The last four digits of the account number. Never the full number."},
                "connector": {"type": "string", "enum": CONNECTORS, "description": "The statement format: CSV (default), OFX, QFX, MT940, CAMT053 or MANUAL."},
                "ledger_account_id": {"type": "string", "description": "The id of an active asset account in the chart (look it up with list_accounts)."}
            },
            "required": ["display_name", "currency", "last_four", "ledger_account_id"],
            "additionalProperties": false
        })
    }

    fn normalise(&self, raw: &Value) -> Result<Value, ReachError> {
        let o = common::object(raw, "the arguments")?;
        common::only_keys(o, KEYS, "the arguments")?;
        let name = common::text(o, "display_name", MAX_NAME, true)?.unwrap_or_default();
        let mut out = Map::new();
        out.insert("display_name".into(), json!(name));
        if let Some(institution) = common::text(o, "institution", MAX_NAME, false)? {
            if !institution.is_empty() {
                out.insert("institution".into(), json!(institution));
            }
        }
        out.insert("currency".into(), json!(common::currency(o, "currency")?));
        out.insert("last_four".into(), json!(last_four(o)?));
        out.insert("connector".into(), json!(connector(o)?));
        out.insert(
            "ledger_account_id".into(),
            json!(common::uuid(o, "ledger_account_id")?.to_string()),
        );
        Ok(Value::Object(out))
    }

    fn facts<'a>(
        &'a self,
        registry: &'a DbRegistry,
        ctx: &'a ResolvedExecutionContext,
        payload: &'a Value,
    ) -> BoxFut<'a, Result<ToolFacts, ReachError>> {
        Box::pin(async move {
            let id = payload["ledger_account_id"]
                .as_str()
                .unwrap_or_default()
                .to_string();
            let for_read = id.clone();
            let read = read_tx(registry, ctx, move |tx| {
                Box::pin(async move {
                    let row = tx
                        .query_one(Statement::from_sql_and_values(
                            DbBackend::Postgres,
                            "SELECT account_number, account_name, account_type, is_active \
                             FROM chart_of_accounts WHERE id = $1::uuid",
                            vec![for_read.into()],
                        ))
                        .await?;
                    Ok(row.map(|r| {
                        (
                            r.try_get::<String>("", "account_number")
                                .unwrap_or_default(),
                            r.try_get::<String>("", "account_name").unwrap_or_default(),
                            r.try_get::<String>("", "account_type").unwrap_or_default(),
                            r.try_get::<bool>("", "is_active").unwrap_or(false),
                        )
                    }))
                })
            })
            .await;
            let row = match read {
                Ok((row, _)) => row,
                Err(e) => {
                    tracing::warn!(error = %e, "bank open account facts read failed");
                    return Err(ReachError::Dependency("temporarily unavailable".into()));
                }
            };
            let Some((number, name, account_type, active)) = row else {
                return Err(ReachError::Invalid(
                    "the ledger account does not exist".into(),
                ));
            };
            ledger_account_usable(&account_type, active)?;
            let mut display = Map::new();
            display.insert("ledger_account_number".into(), json!(number));
            display.insert("ledger_account_name".into(), json!(name));
            Ok(ToolFacts {
                source: Some(Source {
                    kind: SOURCE_KIND.to_string(),
                    id,
                    version: None,
                }),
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
                .ok_or_else(|| CommandError::forbidden("bank_account_payload_invalid"))?;
            open_bank_account(registry, ctx, idempotency_key, spec)
                .await
                .map_err(CommandError::from)
        })
    }

    fn readable(&self, payload: &Value, facts: &ToolFacts) -> ReadableChange {
        let name = payload["display_name"].as_str().unwrap_or("a bank account");
        let ledger = match (
            facts
                .display
                .get("ledger_account_number")
                .and_then(Value::as_str),
            facts
                .display
                .get("ledger_account_name")
                .and_then(Value::as_str),
        ) {
            (Some(number), Some(label)) => format!("{number} {label}"),
            _ => "the chosen ledger account".to_string(),
        };
        let mut rows = vec![
            (
                "Currency",
                payload["currency"].as_str().unwrap_or_default().to_string(),
            ),
            (
                "Account number",
                format!(
                    "ending {}",
                    payload["last_four"].as_str().unwrap_or_default()
                ),
            ),
            ("Posts to", ledger),
            (
                "Statement format",
                payload["connector"].as_str().unwrap_or("CSV").to_string(),
            ),
        ];
        if let Some(institution) = payload.get("institution").and_then(Value::as_str) {
            rows.push(("Bank", institution.to_string()));
        }
        let mut change = ReadableChange::new(
            format!("Open bank account {name}"),
            Accounts::None {
                reason:
                    "No ledger entry is written. Later bank matching posts to the account below."
                        .to_string(),
            },
            Tax::None {
                reason: "No tax is recorded.".to_string(),
            },
            undo_sentence(self.undo()),
        );
        for (field, value) in rows {
            change = change.with_change(Change {
                subject: name.to_string(),
                field: field.to_string(),
                before: None,
                after: Some(value),
            });
        }
        change
    }
}

fn last_four(o: &Map<String, Value>) -> Result<String, ReachError> {
    let value = o
        .get("last_four")
        .and_then(Value::as_str)
        .map(str::trim)
        .ok_or_else(|| ReachError::Invalid("last_four is required".into()))?;
    if value.len() == 4 && value.bytes().all(|b| b.is_ascii_digit()) {
        Ok(value.to_string())
    } else {
        Err(ReachError::Invalid(
            "last_four must be exactly four digits".into(),
        ))
    }
}

fn connector(o: &Map<String, Value>) -> Result<&'static str, ReachError> {
    match o.get("connector") {
        None | Some(Value::Null) => Ok("CSV"),
        Some(Value::String(s)) => {
            let upper = s.trim().to_ascii_uppercase();
            CONNECTORS
                .iter()
                .find(|c| **c == upper)
                .copied()
                .ok_or_else(|| {
                    ReachError::Invalid(
                        "connector must be CSV, OFX, QFX, MT940, CAMT053 or MANUAL".into(),
                    )
                })
        }
        Some(_) => Err(ReachError::Invalid("connector must be text".into())),
    }
}

/// A bank account posts to an active asset account, and nothing else.
fn ledger_account_usable(account_type: &str, active: bool) -> Result<(), ReachError> {
    if !active {
        return Err(ReachError::Invalid(
            "the ledger account is not active".into(),
        ));
    }
    if !account_type.eq_ignore_ascii_case("ASSET") {
        return Err(ReachError::Invalid(
            "the ledger account must be an asset account".into(),
        ));
    }
    Ok(())
}

/// The account key: stable for the same name and digits, so a repeat of the same
/// request adopts the account instead of opening a second one.
fn account_key(name: &str, last_four: &str) -> String {
    let slug: String = name
        .chars()
        .map(|c| {
            if c.is_alphanumeric() {
                c.to_ascii_lowercase()
            } else {
                '-'
            }
        })
        .collect::<String>()
        .split('-')
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join("-");
    let slug: String = slug.chars().take(80).collect();
    format!("copilot-{slug}-{last_four}")
}

/// The domain spec for a normalised payload. Everything a model may not choose
/// is fixed here.
fn spec_from(payload: &Value) -> Option<BankAccountSpec> {
    let name = payload["display_name"].as_str()?.to_string();
    let last_four = payload["last_four"].as_str()?;
    let connector = match payload["connector"].as_str()? {
        "CSV" => Connector::Csv,
        "OFX" => Connector::Ofx,
        "QFX" => Connector::Qfx,
        "MT940" => Connector::Mt940,
        "CAMT053" => Connector::Camt053,
        "MANUAL" => Connector::Manual,
        _ => return None,
    };
    Some(BankAccountSpec {
        account_key: account_key(&name, last_four),
        display_name: name,
        institution: payload
            .get("institution")
            .and_then(Value::as_str)
            .map(str::to_string),
        currency: payload["currency"].as_str()?.to_string(),
        external_ref_masked: format!("****{last_four}"),
        connector,
        posting_role: PostingRole::Ledger,
        ledger_account_id: Some(Uuid::parse_str(payload["ledger_account_id"].as_str()?).ok()?),
        clearing_account_id: None,
        party_id: None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const LEDGER: &str = "6F9619FF-8B86-D011-B42D-00C04FC964FF";

    fn norm(args: Value) -> Result<Value, ReachError> {
        BANK_OPEN_ACCOUNT.normalise(&args)
    }

    fn base() -> Value {
        json!({
            "display_name": "  HDFC Current  ",
            "currency": "inr",
            "last_four": " 4821 ",
            "ledger_account_id": LEDGER
        })
    }

    #[test]
    fn a_request_is_canonicalised_and_normalises_to_itself() {
        let n = norm(base()).unwrap();
        assert_eq!(n["display_name"], "HDFC Current");
        assert_eq!(n["currency"], "INR");
        assert_eq!(n["last_four"], "4821");
        assert_eq!(n["connector"], "CSV");
        assert_eq!(n["ledger_account_id"], LEDGER.to_ascii_lowercase());
        assert!(n.get("institution").is_none());
        assert_eq!(norm(n.clone()).unwrap(), n);
        let mut with_bank = base();
        with_bank["institution"] = json!("  HDFC Bank ");
        with_bank["connector"] = json!("ofx");
        let n = norm(with_bank).unwrap();
        assert_eq!(n["institution"], "HDFC Bank");
        assert_eq!(n["connector"], "OFX");
        assert_eq!(norm(n.clone()).unwrap(), n);
        for (typed, kept, connector) in [
            ("mt940", "MT940", Connector::Mt940),
            (" camt053 ", "CAMT053", Connector::Camt053),
        ] {
            let mut args = base();
            args["connector"] = json!(typed);
            let n = norm(args).unwrap();
            assert_eq!(n["connector"], kept);
            assert_eq!(spec_from(&n).unwrap().connector, connector);
        }
    }

    #[test]
    fn what_a_model_may_not_choose_is_refused() {
        for (key, value) in [
            ("account_key", json!("mine")),
            ("external_ref_masked", json!("****1111")),
            ("posting_role", json!("CLEARING")),
            ("clearing_account_id", json!(LEDGER)),
            ("party_id", json!(LEDGER)),
            ("account_number", json!("123456789012")),
        ] {
            let mut args = base();
            args[key] = value;
            assert!(norm(args).is_err(), "{key} accepted");
        }
    }

    #[test]
    fn the_full_account_number_is_never_accepted_as_the_digits() {
        for bad in ["123", "12345", "12ab", "123456789012", "", "12 34", "١٢٣٤"] {
            let mut args = base();
            args["last_four"] = json!(bad);
            assert!(norm(args).is_err(), "{bad}");
        }
        let mut number = base();
        number["last_four"] = json!(4821);
        assert!(norm(number).is_err());
    }

    #[test]
    fn bad_values_fail_inline() {
        let with = |key: &str, value: Value| {
            let mut args = base();
            args[key] = value;
            args
        };
        for args in [
            with("display_name", json!("   ")),
            with("display_name", json!("x".repeat(101))),
            with("display_name", json!("Bank\u{0}")),
            with("currency", json!("rupee")),
            with("connector", json!("PDF")),
            with("ledger_account_id", json!("not-an-id")),
            json!({"display_name": "A", "currency": "INR", "last_four": "1234"}),
            json!("nope"),
        ] {
            assert!(norm(args.clone()).is_err(), "{args}");
        }
    }

    #[test]
    fn only_an_active_asset_account_can_be_posted_to() {
        assert!(ledger_account_usable("ASSET", true).is_ok());
        assert!(ledger_account_usable("asset", true).is_ok());
        assert!(ledger_account_usable("ASSET", false).is_err());
        for kind in ["LIABILITY", "EQUITY", "REVENUE", "EXPENSE", ""] {
            assert!(ledger_account_usable(kind, true).is_err(), "{kind}");
        }
    }

    #[test]
    fn the_account_key_is_stable_and_bounded() {
        assert_eq!(
            account_key("HDFC Current", "4821"),
            "copilot-hdfc-current-4821"
        );
        assert_eq!(account_key("  A / B &  C ", "0001"), "copilot-a-b-c-0001");
        assert_eq!(
            account_key("HDFC Current", "4821"),
            account_key("hdfc  current", "4821")
        );
        assert_ne!(
            account_key("HDFC Current", "4821"),
            account_key("HDFC Current", "4822")
        );
        assert!(account_key(&"n".repeat(500), "1234").chars().count() <= 128);
    }

    #[test]
    fn the_domain_spec_pins_everything_the_model_cannot_choose() {
        let payload = norm(base()).unwrap();
        let spec = spec_from(&payload).unwrap();
        assert_eq!(spec.account_key, "copilot-hdfc-current-4821");
        assert_eq!(spec.external_ref_masked, "****4821");
        assert_eq!(spec.currency, "INR");
        assert_eq!(spec.connector, Connector::Csv);
        assert_eq!(spec.posting_role, PostingRole::Ledger);
        assert_eq!(
            spec.ledger_account_id,
            Some(Uuid::parse_str(LEDGER).unwrap())
        );
        assert!(spec.clearing_account_id.is_none() && spec.party_id.is_none());
        assert!(spec.institution.is_none());
    }

    #[test]
    fn the_approver_reads_what_is_opened_and_where_it_posts() {
        let payload = norm(base()).unwrap();
        let mut facts = ToolFacts::default();
        facts
            .display
            .insert("ledger_account_number".into(), json!("1010"));
        facts
            .display
            .insert("ledger_account_name".into(), json!("Bank - HDFC"));
        let text = serde_json::to_string(&BANK_OPEN_ACCOUNT.readable(&payload, &facts)).unwrap();
        assert!(text.contains("Open bank account HDFC Current"));
        assert!(text.contains("1010 Bank - HDFC"));
        assert!(text.contains("ending 4821"));
        assert!(text.contains("INR"));
        // The digits are the only part of the number anyone sees.
        assert!(!text.contains("123456"));
    }
}
