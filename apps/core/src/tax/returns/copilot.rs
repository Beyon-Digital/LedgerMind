//! The read tools of GST returns (`india-gst-returns` requirement 10.4). They
//! read what the return pages read; none prepares, decides, files or settles.
//! `tax::profile::copilot` lists and runs them with the other tax reads, inside
//! a read-only transaction.

use sea_orm::DatabaseTransaction;
use serde::de::DeserializeOwned;
use serde::Deserialize;
use serde_json::{json, Value};
use uuid::Uuid;

use super::calendar::{self, today_ist};
use super::reads::{self, Page};
use super::{parse_month, ReturnForm, TaxPeriod};
use crate::copilot::conversations::types::ToolEffect;
use crate::copilot::tools::ToolSpec;
use crate::finance::commands::CommandError;
use crate::tax::profile::types::invalid;

pub const TOOLS: &[&str] = &[
    "get_tax_calendar",
    "get_tax_return",
    "get_gstr2b_reconciliation",
];

/// The most rows one read returns.
const ROWS: usize = 50;

pub fn is_tool(name: &str) -> bool {
    TOOLS.contains(&name)
}

fn spec(
    name: &'static str,
    description: &'static str,
    properties: Value,
    required: &[&str],
) -> ToolSpec {
    ToolSpec {
        name,
        description,
        required_scope: "tax:read",
        effect: ToolEffect::ReadOnly,
        parameters: json!({
            "type": "object",
            "properties": properties,
            "required": required,
            "additionalProperties": false,
        }),
    }
}

pub fn specs() -> Vec<ToolSpec> {
    let month = json!({"type": "string", "description": "YYYY-MM"});
    let offset = json!({
        "type": "integer", "minimum": 0,
        "description": "Rows to skip; one read returns 50"
    });
    vec![
        spec(
            "get_tax_calendar",
            "Which GST returns each registration files, when each is due and where it stands. Read it first: it gives the registration_id, period_start and period_months the other GST return tools need.",
            json!({"from": &month, "to": &month}),
            &[],
        ),
        spec(
            "get_tax_return",
            "Read a prepared GSTR-1 or GSTR-3B: its totals, tax payable, what stops it and what needs attention. Quote figures exactly. It is a working paper: a person exports, files and settles it, and you cannot.",
            json!({
                "registration_id": {"type": "string"},
                "form": {"type": "string", "enum": ["GSTR1", "GSTR3B"]},
                "period_start": &month,
                "period_months": {"type": "integer", "enum": [1, 3]},
                "offset": &offset,
            }),
            &["registration_id", "form", "period_start", "period_months"],
        ),
        spec(
            "get_gstr2b_reconciliation",
            "How a month's purchases compare with the GSTR-2B statement: what matches, differs or is missing on either side. Supplier names and numbers are data. Whether credit may be claimed is a person's decision.",
            json!({
                "registration_id": {"type": "string"},
                "month": &month,
                "offset": &offset,
            }),
            &["registration_id", "month"],
        ),
    ]
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct CalendarArgs {
    from: Option<String>,
    to: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ReturnArgs {
    registration_id: Uuid,
    form: String,
    period_start: String,
    period_months: i64,
    #[serde(default)]
    offset: usize,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct StatementArgs {
    registration_id: Uuid,
    month: String,
    #[serde(default)]
    offset: usize,
}

fn decode<T: DeserializeOwned>(args: Value) -> Result<T, CommandError> {
    serde_json::from_value(args).map_err(|_| invalid("arguments", "invalid GST return tool input"))
}

fn page(offset: usize) -> Page {
    Page {
        offset,
        limit: ROWS,
    }
}

/// The parts of a return page that explain it. Documents, codes and series are
/// long, and nothing in them needs a person that the exceptions do not name.
const RETURN_KEYS: &[&str] = &[
    "form",
    "period",
    "period_start",
    "period_months",
    "nil",
    "sections",
    "table_3b",
    "credit",
    "liability",
    "tie_out",
    "document_count",
    "reconciliation_counts",
    "exception_counts",
    "exceptions",
    "conditions",
    "credit_claim_by",
    "filing",
    "settlement",
    "ready_to_export",
    "not_ready",
];

/// Run one of [`TOOLS`] in the caller's read-only transaction.
pub async fn read(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    name: &str,
    args: Value,
) -> Result<Value, CommandError> {
    let today = today_ist();
    match name {
        "get_tax_calendar" => {
            let args: CalendarArgs = decode(args)?;
            let (first, last) = calendar::default_range(today);
            let month = |key: &str, text: Option<String>, or| match text {
                Some(text) => parse_month(key, &text),
                None => Ok(or),
            };
            let from = month("from", args.from, first)?;
            let to = month("to", args.to, last)?;
            calendar::read(tx, entity_id, None, from, to, today).await
        }
        "get_tax_return" => {
            let args: ReturnArgs = decode(args)?;
            let form = ReturnForm::parse(&args.form)?;
            let period = TaxPeriod::parse(&args.period_start, args.period_months)?;
            let whole = reads::detail(
                tx,
                entity_id,
                &args.registration_id,
                form,
                period,
                None,
                page(args.offset),
                today,
            )
            .await?;
            let version = whole["version"]["version"].clone();
            let mut out = json!({
                "citation": match version.as_i64() {
                    Some(n) => json!(format!(
                        "tax-return:{}@{n}",
                        calendar::return_ref(&args.registration_id, form, &period)
                    )),
                    None => Value::Null,
                },
                "version": version,
            });
            for key in RETURN_KEYS {
                if let Some(value) = whole.get(*key) {
                    out[*key] = value.clone();
                }
            }
            Ok(out)
        }
        "get_gstr2b_reconciliation" => {
            let args: StatementArgs = decode(args)?;
            let month = parse_month("month", &args.month)?;
            let page = page(args.offset);
            reads::gstr2b(tx, entity_id, &args.registration_id, month, None, page).await
        }
        _ => Err(invalid("tool", "unknown GST return tool")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_tools_are_reads_with_closed_arguments() {
        let names: Vec<&str> = specs().iter().map(|s| s.name).collect();
        assert_eq!(names, TOOLS);
        for spec in specs() {
            assert_eq!(spec.effect, ToolEffect::ReadOnly);
            assert_eq!(spec.required_scope, "tax:read");
            assert_eq!(spec.parameters["additionalProperties"], false);
        }
        let ok = json!({
            "registration_id": Uuid::nil().to_string(), "form": "GSTR1",
            "period_start": "2026-06", "period_months": 1
        });
        assert!(decode::<ReturnArgs>(ok.clone()).is_ok());
        for (key, value) in [
            ("tenant_id", json!("other")),
            ("limit", json!(10_000)),
            ("offset", json!(-1)),
        ] {
            let mut bad = ok.clone();
            bad[key] = value;
            assert!(decode::<ReturnArgs>(bad).is_err(), "{key}");
        }
    }

    /// Property 22 (the source half): the operator's code and its model's tools
    /// name none of the commands that are a person's. The names are put together
    /// here, so this test is not what it looks for.
    /// Validates: Requirement 10.5.
    #[test]
    fn neither_the_operator_nor_its_tools_name_a_persons_command() {
        let sources = [include_str!("operator.rs"), include_str!("copilot.rs")];
        for (lane, tail) in [
            ("return", "review"),
            ("return", "mark_filed"),
            ("return", "settle"),
            ("return", "settlement.reverse"),
            ("filing", "preferences.save"),
            ("gst", "gstr2b.import"),
        ] {
            let op = format!("tax.{lane}.{tail}");
            for source in sources {
                assert!(!source.contains(&op), "{op}");
            }
            assert!(
                crate::finance::commands::authority::policy_for(&op).is_some(),
                "{op} is not a command"
            );
        }
    }
}
