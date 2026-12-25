//! `tax.prepare_return`: the GST return operator has a return prepared through
//! `tax.return.prepare` (`india-gst-returns` requirement 10.3). The operator's
//! code stages it, never a model: no profile but its own holds the group, and
//! its runs offer the model no write at all.
//!
//! It posts nothing and files nothing, so it carries no money and the
//! workspace's policy decides. The state of the books is one of the facts, so a
//! preparation a person approves after they moved is stale.

use serde_json::{json, Map, Value};
use uuid::Uuid;

use super::super::tool::{BoxFut, ReachError, ReachTool, ToolFacts, Undo};
use super::common;
use super::everyday::{broken, look};
use crate::db::DbRegistry;
use crate::finance::authorization::ResolvedExecutionContext;
use crate::finance::commands::error::CommandError;
use crate::finance::commands::uow::Execution;
use crate::finance::commercial::master_data::validate::state_name;
use crate::finance::copilot::readable::{undo_sentence, Accounts, Change, ReadableChange, Tax};
use crate::tax::returns::operator::{is_operator, PREPARE_TOOL};
use crate::tax::returns::prepare::{
    fingerprint, load_inputs, prepare, stored, Prepare, PREPARE_OPERATION,
};
use crate::tax::returns::{calendar::today_ist, registration, review, ReturnForm, TaxPeriod};

const KEYS: &[&str] = &[
    "registration_id",
    "form",
    "period_start",
    "period_months",
    "expected_version",
    "automation_id",
];

pub struct PrepareReturnTool;

pub static TAX_PREPARE_RETURN: PrepareReturnTool = PrepareReturnTool;

/// The command's input, from arguments of the right shape.
fn input_of(payload: &Value) -> Result<(Prepare, TaxPeriod), ReachError> {
    let invalid = |why: &str| ReachError::Invalid(why.to_string());
    let o = common::object(payload, "the arguments")?;
    common::only_keys(o, KEYS, "the arguments")?;
    let whole = |key: &str| {
        o.get(key)
            .and_then(Value::as_i64)
            .ok_or_else(|| ReachError::Invalid(format!("{key} must be a whole number")))
    };
    let form = common::text(o, "form", 6, true)?.unwrap_or_default();
    let period_start = common::text(o, "period_start", 7, true)?.unwrap_or_default();
    let period_months = whole("period_months")?;
    let period = TaxPeriod::parse(&period_start, period_months)
        .map_err(|_| invalid("that is not a tax period"))?;
    let expected_version = i32::try_from(whole("expected_version")?)
        .ok()
        .filter(|v| *v >= 0)
        .ok_or_else(|| invalid("expected_version is out of range"))?;
    Ok((
        Prepare {
            registration_id: common::uuid(o, "registration_id")?,
            form: ReturnForm::parse(&form).map_err(|_| invalid("form is GSTR1 or GSTR3B"))?,
            period_start: period.start_text(),
            period_months,
            expected_version,
            automation_id: Some(common::uuid(o, "automation_id")?),
        },
        period,
    ))
}

impl ReachTool for PrepareReturnTool {
    fn name(&self) -> &'static str {
        PREPARE_TOOL
    }
    fn op(&self) -> &'static str {
        PREPARE_OPERATION
    }
    fn caps_all(&self) -> &'static [&'static str] {
        &["report:export"]
    }
    fn fact_keys(&self) -> &'static [&'static str] {
        &["tax_form", "period_ended", "has_ledger_effect"]
    }
    fn amount_bearing(&self) -> bool {
        false
    }
    fn undo(&self) -> Undo {
        Undo::CreationOnly
    }
    fn compensator(&self) -> Option<&'static str> {
        None
    }
    fn groups(&self) -> &'static [&'static str] {
        &["tax_returns"]
    }
    fn description(&self) -> &'static str {
        "Work a GST return out from the books again. It posts nothing and files nothing."
    }
    fn schema(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "registration_id": {"type": "string"},
                "form": {"type": "string", "enum": ["GSTR1", "GSTR3B"]},
                "period_start": {"type": "string", "description": "YYYY-MM"},
                "period_months": {"type": "integer", "enum": [1, 3]},
                "expected_version": {"type": "integer", "minimum": 0},
                "automation_id": {"type": "string"}
            },
            "required": KEYS,
            "additionalProperties": false
        })
    }
    fn required_scope(&self) -> &'static str {
        "tax:write"
    }

    fn normalise(&self, raw: &Value) -> Result<Value, ReachError> {
        let (input, _) = input_of(raw)?;
        Ok(json!({
            "registration_id": input.registration_id.to_string(),
            "form": input.form.as_str(),
            "period_start": input.period_start,
            "period_months": input.period_months,
            "expected_version": input.expected_version,
            "automation_id": input.automation_id.map(|id| id.to_string()),
        }))
    }

    fn facts<'a>(
        &'a self,
        registry: &'a DbRegistry,
        ctx: &'a ResolvedExecutionContext,
        payload: &'a Value,
    ) -> BoxFut<'a, Result<ToolFacts, ReachError>> {
        Box::pin(async move {
            let (input, period) = input_of(payload)?;
            let entity = ctx.entity_id();
            let form = input.form;
            let automation = input.automation_id.unwrap_or(Uuid::nil());
            let display = look(registry, ctx, move |tx| {
                Box::pin(async move {
                    if !is_operator(tx, &entity, &automation)
                        .await
                        .map_err(broken)?
                    {
                        return Ok(Err("that automation does not prepare returns".to_string()));
                    }
                    let own = match registration(tx, &input.registration_id).await {
                        Ok(own) if own.is_active => own,
                        Ok(_) => return Ok(Err("that registration is not active".to_string())),
                        Err(e) if e.code() == "RESOURCE_NOT_FOUND" => {
                            return Ok(Err("there is no such GST registration".to_string()))
                        }
                        Err(e) => return Err(broken(e)),
                    };
                    let decided = review::latest(tx, &entity, &own.id, &period)
                        .await
                        .map_err(broken)?;
                    let books = load_inputs(tx, &entity, &own, form, period, &decided)
                        .await
                        .map_err(broken)?;
                    let latest = stored(tx, &entity, &own.id, form, &period, None)
                        .await
                        .map_err(broken)?;
                    let mut display = Map::new();
                    display.insert("form".into(), json!(form.as_str()));
                    display.insert("period".into(), json!(period.label()));
                    display.insert("place".into(), json!(state_name(own.state())));
                    display.insert(
                        "books_fingerprint".into(),
                        json!(fingerprint(&books).map_err(broken)?),
                    );
                    display.insert(
                        "latest_version".into(),
                        json!(latest.map_or(0, |v| v.version)),
                    );
                    display.insert("documents".into(), json!(books.docs.len()));
                    Ok(Ok(display))
                })
            })
            .await?;
            let mut extra = Map::new();
            extra.insert("tax_form".into(), json!(form.as_str()));
            extra.insert("period_ended".into(), json!(today_ist() > period.end()));
            extra.insert("has_ledger_effect".into(), json!(false));
            Ok(ToolFacts {
                extra,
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
            let (input, _) =
                input_of(payload).map_err(|e| CommandError::forbidden(e.to_string()))?;
            prepare(registry, ctx, idempotency_key, input).await
        })
    }

    fn readable(&self, _payload: &Value, facts: &ToolFacts) -> ReadableChange {
        let text = |key: &str| {
            let v = &facts.display.get(key);
            v.and_then(Value::as_str).unwrap_or_default().to_string()
        };
        let count = |key: &str| {
            let v = facts.display.get(key).and_then(Value::as_i64);
            v.unwrap_or_default()
        };
        let subject = match text("place") {
            place if place.is_empty() => {
                format!("GST return {} for {}", text("form"), text("period"))
            }
            place => format!(
                "GST return {} for {} ({place})",
                text("form"),
                text("period")
            ),
        };
        let before = match count("latest_version") {
            0 => None,
            n => Some(format!("Version {n}")),
        };
        ReadableChange::new(
            self.name(),
            Accounts::None {
                reason: "It is worked out from the books and changes none of them.".to_string(),
            },
            Tax::None {
                reason: "Nothing is filed or paid.".to_string(),
            },
            undo_sentence(self.undo()),
        )
        .with_change(Change {
            subject,
            field: "Prepared from the books".to_string(),
            before,
            after: Some(format!(
                "Version {}, from {} documents",
                count("latest_version") + 1,
                count("documents")
            )),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn arguments() -> Value {
        json!({
            "registration_id": "6F9619FF-8B86-D011-B42D-00C04FC964FF",
            "form": " GSTR1 ",
            "period_start": "2026-06",
            "period_months": 1,
            "expected_version": 0,
            "automation_id": "7F9619FF-8B86-D011-B42D-00C04FC964FF",
        })
    }

    #[test]
    fn the_payload_is_canonical_and_closed() {
        let tool = &TAX_PREPARE_RETURN;
        let once = tool.normalise(&arguments()).expect("normalised");
        assert_eq!(tool.normalise(&once).expect("again"), once);
        assert_eq!(once["form"], "GSTR1");
        assert_eq!(
            once["registration_id"],
            "6f9619ff-8b86-d011-b42d-00c04fc964ff"
        );
        for (key, value) in [
            ("form", json!("GSTR9")),
            ("period_start", json!("2026-05")),
            ("period_months", json!(2)),
            ("expected_version", json!(-1)),
            ("automation_id", Value::Null),
            ("arn", json!("AA270626000001Z")),
        ] {
            let mut bad = arguments();
            bad[key] = value;
            if key == "period_start" {
                bad["period_months"] = json!(3);
            }
            assert!(tool.normalise(&bad).is_err(), "{key}");
        }
    }

    #[test]
    fn a_person_reads_which_return_and_that_nothing_is_filed() {
        let mut facts = ToolFacts::default();
        for (key, value) in [
            ("form", json!("GSTR3B")),
            ("period", json!("2026-06")),
            ("place", json!("Karnataka")),
            ("latest_version", json!(1)),
            ("documents", json!(12)),
        ] {
            facts.display.insert(key.into(), value);
        }
        let shown = TAX_PREPARE_RETURN
            .readable(&arguments(), &facts)
            .to_value()
            .to_string();
        assert!(shown.contains("GST return GSTR3B for 2026-06 (Karnataka)"));
        assert!(shown.contains("Version 2, from 12 documents"));
        assert!(shown.contains("Nothing is filed or paid."));
    }
}
