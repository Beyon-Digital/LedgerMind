//! Importing a chart of accounts from a CSV file (spec
//! `suite-payments-onboarding-workbench`, requirement 4).
//!
//! Two steps. `reads/accounts/preview_import` reads the file, plans it against
//! the chart ([`super::chart_plan`], policy `Import`) and returns every row
//! with what would happen to it, plus a digest of that plan. It writes
//! nothing. `core.accounts.import_csv` takes the same file and the digest,
//! plans again under a lock on the chart, and writes only if the plan is the
//! one that was previewed and no row is invalid: the whole file or none of it.
//!
//! The file has a header row. Columns are found by name, in any order and any
//! letter case: a code (`Code`, `Number`, `Account code`, `Account number`), a
//! name (`Name`, `Account name`), a type (`Type`, `Account type`) and
//! optionally a parent (`Parent`, `Parent code`, `Parent account`). A file
//! without a parent column leaves every parent as it is; an empty parent cell
//! means "at the top". Other columns are ignored and named in the preview.

use serde_json::{json, Value};
use sha2::{Digest, Sha256};

use crate::db::DbRegistry;
use crate::finance::authorization::{capability, ResolvedExecutionContext};
use crate::finance::commands::envelope::CommandEnvelope;
use crate::finance::commands::error::CommandError;
use crate::finance::commands::types::BusinessId;
use crate::finance::commands::uow::{self, Execution};

use super::chart_plan::{self, Action, ChartRow, PlannedRow, Policy, MAX_ROWS};

/// `core.accounts.import_csv`.
pub const OP_IMPORT_CSV: &str = "core.accounts.import_csv";

/// The largest file read. A command's payload is at most 64 KiB on the wire
/// (`commands::envelope::MAX_PAYLOAD_BYTES`), and the file travels in it.
pub const MAX_BYTES: usize = 60_000;

/// A CSV file read into planner rows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsedFile {
    pub rows: Vec<ChartRow>,
    /// Header names that are not one of the columns read.
    pub ignored_columns: Vec<String>,
}

/// Split CSV text into records of fields (RFC 4180: quoted fields may hold
/// commas, line breaks and doubled quotes). `Err` is the 1-based record whose
/// quote never closes.
pub(crate) fn records(text: &str) -> Result<Vec<Vec<String>>, usize> {
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let mut out: Vec<Vec<String>> = Vec::new();
    let mut record: Vec<String> = Vec::new();
    let mut field = String::new();
    let mut quoted = false;
    // A quoted field was closed, so only a separator may follow.
    let mut closed = false;
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        if quoted {
            if c == '"' {
                if chars.peek() == Some(&'"') {
                    chars.next();
                    field.push('"');
                } else {
                    quoted = false;
                    closed = true;
                }
            } else {
                field.push(c);
            }
            continue;
        }
        match c {
            '"' if field.is_empty() && !closed => quoted = true,
            ',' => {
                record.push(std::mem::take(&mut field));
                closed = false;
            }
            '\r' | '\n' => {
                if c == '\r' && chars.peek() == Some(&'\n') {
                    chars.next();
                }
                record.push(std::mem::take(&mut field));
                out.push(std::mem::take(&mut record));
                closed = false;
            }
            _ => field.push(c),
        }
    }
    if quoted {
        return Err(out.len() + 1);
    }
    if !field.is_empty() || !record.is_empty() || closed {
        record.push(field);
        out.push(record);
    }
    Ok(out)
}

pub(crate) fn column_key(header: &str) -> String {
    header
        .trim()
        .to_ascii_lowercase()
        .replace(['_', '-'], " ")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

/// Read a chart CSV. `Err` lists what is wrong with the file as a whole, in
/// words; problems with single rows are the planner's to report.
pub fn parse_csv(text: &str) -> Result<ParsedFile, Vec<String>> {
    if text.len() > MAX_BYTES {
        return Err(vec![format!(
            "The file is larger than {} KB. Import it in parts.",
            MAX_BYTES / 1000
        )]);
    }
    let records = records(text)
        .map_err(|record| vec![format!("Row {record} has a quote that is never closed.")])?;
    let blank = |record: &Vec<String>| record.iter().all(|field| field.trim().is_empty());
    let Some(header_index) = records.iter().position(|r| !blank(r)) else {
        return Err(vec!["The file is empty.".to_string()]);
    };
    let mut code = None;
    let mut name = None;
    let mut kind = None;
    let mut parent = None;
    let mut ignored = Vec::new();
    let mut problems = Vec::new();
    for (index, header) in records[header_index].iter().enumerate() {
        let slot = match column_key(header).as_str() {
            "code" | "number" | "account code" | "account number" | "account no" => &mut code,
            "name" | "account name" => &mut name,
            "type" | "account type" => &mut kind,
            "parent" | "parent code" | "parent number" | "parent account" => &mut parent,
            "" => continue,
            _ => {
                ignored.push(header.trim().to_string());
                continue;
            }
        };
        if slot.is_some() {
            problems.push(format!(
                "The file has more than one \"{}\" column.",
                header.trim()
            ));
        }
        *slot = Some(index);
    }
    for (found, label) in [(code, "Code"), (name, "Name"), (kind, "Type")] {
        if found.is_none() {
            problems.push(format!("The file needs a column named {label}."));
        }
    }
    if !problems.is_empty() {
        return Err(problems);
    }
    let (code, name, kind) = (code.unwrap(), name.unwrap(), kind.unwrap());
    let cell = |record: &Vec<String>, index: usize| -> String {
        record
            .get(index)
            .map(|f| f.trim().to_string())
            .unwrap_or_default()
    };
    let mut rows = Vec::new();
    for (index, record) in records.iter().enumerate().skip(header_index + 1) {
        if blank(record) {
            continue;
        }
        rows.push(ChartRow {
            // The row as a spreadsheet numbers it: the first line is 1.
            row: index + 1,
            number: cell(record, code),
            name: cell(record, name),
            kind: cell(record, kind),
            parent: parent.map(|p| Some(cell(record, p)).filter(|v| !v.is_empty())),
        });
    }
    if rows.is_empty() {
        return Err(vec!["The file has a header and no accounts.".to_string()]);
    }
    if rows.len() > MAX_ROWS {
        return Err(vec![format!(
            "The file has {} accounts; the most one import takes is {MAX_ROWS}.",
            rows.len()
        )]);
    }
    Ok(ParsedFile {
        rows,
        ignored_columns: ignored,
    })
}

fn file_sha256(text: &str) -> String {
    Sha256::digest(text.as_bytes())
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

/// The preview of a file that could not be read at all.
fn unreadable(problems: Vec<String>) -> Value {
    json!({
        "file_problems": problems,
        "ignored_columns": [],
        "rows": [],
        "counts": chart_plan::counts(&[]),
        "can_apply": false,
        "digest": Value::Null,
    })
}

/// `reads/accounts/preview_import`: every row of the file with what importing
/// it would do. Writes nothing.
pub async fn preview(tx: &sea_orm::DatabaseTransaction, csv: &str) -> Result<Value, CommandError> {
    let file = match parse_csv(csv) {
        Ok(file) => file,
        Err(problems) => return Ok(unreadable(problems)),
    };
    let existing = chart_plan::load_existing(tx).await?;
    let planned = chart_plan::plan(&file.rows, &existing, Policy::Import);
    let writes = planned
        .iter()
        .any(|r| matches!(r.action, Action::Create | Action::Update));
    Ok(json!({
        "file_problems": [],
        "ignored_columns": file.ignored_columns,
        "rows": planned.iter().map(PlannedRow::to_json).collect::<Vec<_>>(),
        "counts": chart_plan::counts(&planned),
        "can_apply": chart_plan::can_apply(&planned),
        "has_changes": writes,
        "digest": chart_plan::digest(&planned),
    }))
}

/// `core.accounts.import_csv` (`journal:post`, the capability every chart
/// write takes): import the file exactly as previewed, or nothing.
pub async fn import_csv(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
    csv: String,
    preview_digest: String,
) -> Result<Execution, CommandError> {
    if !ctx.has_capability(capability::JOURNAL_POST) {
        return Err(CommandError::forbidden(format!(
            "capability:{}",
            capability::JOURNAL_POST
        )));
    }
    // The receipt binds the file by its hash, not its text.
    let env = CommandEnvelope {
        command_type: OP_IMPORT_CSV.to_string(),
        contract_version: 1,
        idempotency_key: idempotency_key.to_string(),
        entity_id: ctx.entity_id(),
        book_id: ctx.book_id(),
        target: None,
        payload: json!({
            "file_sha256": file_sha256(&csv),
            "preview_digest": preview_digest,
        }),
        source_refs: vec![],
        correlation_id: ctx.correlation_id().map(str::to_string),
        causation_id: ctx.causation_id().map(str::to_string),
        approval_id: None,
        policy_revision: None,
        claim_id: None,
        posting: None,
    };
    uow::execute(registry, ctx, env, move |tx, inv| {
        Box::pin(async move {
            let file = parse_csv(&csv).map_err(|problems| {
                CommandError::forbidden(format!(
                    "file_unreadable:{}",
                    problems.first().cloned().unwrap_or_default()
                ))
            })?;
            chart_plan::lock_chart(tx).await?;
            let existing = chart_plan::load_existing(tx).await?;
            let planned = chart_plan::plan(&file.rows, &existing, Policy::Import);
            let invalid = planned
                .iter()
                .filter(|r| r.action == Action::Invalid)
                .count();
            if invalid > 0 {
                return Err(CommandError::forbidden(format!(
                    "import_has_invalid_rows:{invalid}"
                )));
            }
            if chart_plan::digest(&planned) != preview_digest {
                return Err(CommandError::forbidden("preview_out_of_date"));
            }
            let tenant_id = inv.context.tenant_id().to_string();
            let applied = chart_plan::apply(tx, &tenant_id, &planned, &existing).await?;
            let ids = applied
                .account_ids
                .iter()
                .map(|id| BusinessId {
                    kind: "CHART_OF_ACCOUNTS".to_string(),
                    id: id.to_string(),
                })
                .collect();
            Ok(uow::succeeded(applied.to_json(), ids, vec![]))
        })
    })
    .await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_plain_file_is_read_by_column_name() {
        let file = parse_csv(
            "\u{feff}Account Code,Account_Name,TYPE,Parent,Notes\r\n\
             1000,Cash,Asset,,first\r\n\
             \r\n\
             1010,\"Cash, petty\",Asset,1000,\"said \"\"so\"\"\"\r\n",
        )
        .expect("reads");
        assert_eq!(file.ignored_columns, vec!["Notes"]);
        assert_eq!(file.rows.len(), 2);
        assert_eq!(file.rows[0].row, 2);
        assert_eq!(file.rows[0].parent, Some(None));
        assert_eq!(file.rows[1].row, 4, "the blank line keeps its number");
        assert_eq!(file.rows[1].name, "Cash, petty");
        assert_eq!(file.rows[1].parent, Some(Some("1000".to_string())));
    }

    #[test]
    fn a_file_without_a_parent_column_says_nothing_about_parents() {
        let file = parse_csv("code,name,type\n1000,Cash,Asset").expect("reads");
        assert_eq!(file.rows[0].parent, None);
    }

    #[test]
    fn file_problems_are_said_in_words() {
        assert_eq!(parse_csv("").unwrap_err(), vec!["The file is empty."]);
        assert_eq!(
            parse_csv("code,name\n1,Cash").unwrap_err(),
            vec!["The file needs a column named Type."]
        );
        assert_eq!(
            parse_csv("code,name,type\n").unwrap_err(),
            vec!["The file has a header and no accounts."]
        );
        assert_eq!(
            parse_csv("code,name,type\n1,\"Cash,Asset\n").unwrap_err(),
            vec!["Row 2 has a quote that is never closed."]
        );
        assert_eq!(
            parse_csv("code,name,type,Name\n1,Cash,Asset,x").unwrap_err(),
            vec!["The file has more than one \"Name\" column."]
        );
        let many: String = std::iter::once("code,name,type".to_string())
            .chain((0..=MAX_ROWS).map(|n| format!("{n},Account,Asset")))
            .collect::<Vec<_>>()
            .join("\n");
        assert_eq!(
            parse_csv(&many).unwrap_err(),
            vec!["The file has 2001 accounts; the most one import takes is 2000."]
        );
    }
}
