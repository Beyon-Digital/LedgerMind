//! Tax enforcement at issue (roadmap Phase 5c, spec `india-tax-determination`,
//! slice 5: requirements 4.1 to 4.7 and 3.6).
//!
//! Every path that issues a posting document runs [`verify_for_issue`] before a
//! number is allocated, so a refusal leaves nothing behind but the failed
//! receipt (requirement 4.6). A quote posts nothing and is not checked: its
//! lines are determined again when it converts to an invoice. The check covers
//! every line that is neither legacy (no tax source) nor `NOT_DETERMINED`:
//!
//! * an `UNRESOLVED` line refuses the issue (`tax_unresolved:<ordinals>`);
//! * a `DETERMINED` or `NOT_TAXABLE` line is determined again with the
//!   issue-time facts and the issue date; another outcome refuses the issue
//!   (`tax_determination_changed:<ordinal>:<before>:<after>:<issue date>`);
//! * an `OVERRIDE` or `MANUAL` line's code must still be active and in force on
//!   the issue date;
//! * an `ORIGINAL` line's code must exist and its original line-tax rows must be
//!   readable, whatever the code's window (a credit note on an invoice dated
//!   before a rate change keeps the old rate).
//!
//! [`refuse_unresolved`] is the same first check for `payables.bill.register`,
//! so the declared total captured at registration always includes the settled
//! tax. [`record_issue_audit`] writes the issue's audit note
//! `tax_issue:<header_id>`.

use std::collections::{HashMap, HashSet};

use sea_orm::{ConnectionTrait, DatabaseTransaction};
use serde_json::{json, Value};
use uuid::Uuid;

use crate::finance::authorization::ResolvedExecutionContext;
use crate::finance::commands::uow;
use crate::finance::context::AccountingDate;
use crate::tax::scheme::{self, Scheme};

use super::calc::CalculatedDocument;
use super::draft_tax::{
    ensure_code_usable, load_document_facts, stored_token, Engine, HeaderTax, TaxDoc,
};
use super::error::DocumentError;
use super::rows;
use super::rowutil as ru;
use super::stamp::LineTaxStamp;
use super::tax_registration;
use super::types::*;

/// The records of the lines that were determined again at issue.
#[derive(Debug, Default)]
pub struct IssueTaxCheck {
    records: HashMap<Uuid, Value>,
}

impl IssueTaxCheck {
    /// The `tax_determination` record to freeze on a line: the one determining
    /// again at issue produced, when the line was determined again.
    pub fn record_of(&self, line_id: &Uuid) -> Option<&Value> {
        self.records.get(line_id)
    }

    /// Put the issue-time records on the lines, so the stamps and the snapshot
    /// freeze the facts the issue accepted.
    pub fn apply(&self, lines: &mut [DocumentLine]) {
        for line in lines {
            if let Some(record) = self.records.get(&line.line_id) {
                line.tax_determination = Some(record.clone());
            }
        }
    }
}

fn ordinals(lines: &[&DocumentLine]) -> String {
    lines
        .iter()
        .map(|l| l.ordinal.to_string())
        .collect::<Vec<_>>()
        .join(",")
}

/// The ordinals of the lines nobody has chosen a code for yet, comma-joined.
pub fn unresolved_ordinals(lines: &[DocumentLine]) -> Option<String> {
    let unresolved: Vec<&DocumentLine> = lines
        .iter()
        .filter(|l| l.tax_source == Some(TaxSource::Unresolved))
        .collect();
    (!unresolved.is_empty()).then(|| ordinals(&unresolved))
}

fn refuse_if_unresolved(lines: &[DocumentLine]) -> Result<(), DocumentError> {
    match unresolved_ordinals(lines) {
        Some(list) => Err(DocumentError::forbidden(format!("tax_unresolved:{list}"))),
        None => Ok(()),
    }
}

/// Refuse a draft with any `UNRESOLVED` line (requirement 4.7).
pub async fn refuse_unresolved(
    tx: &DatabaseTransaction,
    header_id: &Uuid,
) -> Result<(), DocumentError> {
    refuse_if_unresolved(&rows::list_lines(tx, header_id).await?)
}

/// An `ORIGINAL` line's code must exist and, when the code has components, the
/// original line's tax rows must be readable (requirement 4.5). The code's
/// window is not checked.
async fn check_original(
    tx: &DatabaseTransaction,
    line: &DocumentLine,
    code: &str,
) -> Result<(), DocumentError> {
    let ordinal = line.ordinal;
    let Some(loaded) = super::tax::load_tax_code(tx, code).await? else {
        return Err(DocumentError::forbidden(format!(
            "tax_code_unknown:{ordinal}:{code}"
        )));
    };
    if loaded.components.is_empty() {
        return Ok(());
    }
    let readable =
        match super::tax::original_line_of(line.tax_source, line.source_line_ref.as_deref()) {
            Some(original) => tx
                .query_one(ru::stmt(
                    "SELECT 1 AS present FROM commercial_line_taxes \
                 WHERE line_id = $1::uuid AND tax_code = $2::varchar LIMIT 1",
                    vec![original.to_string().into(), code.into()],
                ))
                .await
                .map_err(DocumentError::storage)?
                .is_some(),
            None => false,
        };
    if readable {
        Ok(())
    } else {
        Err(DocumentError::forbidden(format!(
            "tax_original_unreadable:{ordinal}:{code}"
        )))
    }
}

/// Hold the entity's GST registrations as they are until the issue commits, so
/// the scheme the document is judged by cannot change under it
/// (`india-tax-depth` requirement 6.1). A document determination never touched
/// locks nothing.
pub async fn hold_registrations(
    tx: &DatabaseTransaction,
    header: &DocumentHeader,
    lines: &[DocumentLine],
) -> Result<(), DocumentError> {
    let touched = lines
        .iter()
        .any(|l| !matches!(l.tax_source, None | Some(TaxSource::NotDetermined)));
    if header.kind.posts() && touched {
        scheme::lock_for_issue(tx).await?;
    }
    Ok(())
}

/// The scheme a posting document issues under: the one of the India GST
/// registration it names, on its accounting date. Regular when it names none.
pub async fn scheme_of(
    tx: &DatabaseTransaction,
    header: &DocumentHeader,
    lines: &[DocumentLine],
    stamps: &[LineTaxStamp],
    accounting_date: &AccountingDate,
) -> Result<Scheme, DocumentError> {
    if !header.kind.posts() {
        return Ok(Scheme::Regular);
    }
    match super::gst_facts::registration_of(lines, stamps) {
        Some(registration) => Ok(scheme::scheme_on(
            tx,
            &registration.to_string(),
            &accounting_date.to_db_string(),
        )
        .await?),
        None => Ok(Scheme::Regular),
    }
}

/// A composition taxpayer charges its customers no GST and sells only within
/// its own state (requirement 6.2). Anything else is refused by name.
pub fn refuse_composition_breach(
    header: &DocumentHeader,
    scheme: Scheme,
    calc: &CalculatedDocument,
    stamps: &[LineTaxStamp],
) -> Result<(), DocumentError> {
    if !scheme.is_composition() || header.kind.side() != DocumentSide::Receivable {
        return Ok(());
    }
    if calc.lines.iter().any(|l| !l.tax.is_zero()) {
        return Err(DocumentError::forbidden("composition_tax_charged"));
    }
    if stamps
        .iter()
        .any(|s| matches!(s.supply.as_deref(), Some("inter_state" | "export")))
    {
        return Err(DocumentError::forbidden("composition_inter_state"));
    }
    Ok(())
}

/// Check the tax of every line of a draft about to issue on `issue_date`
/// (requirements 4.1 to 4.5). Reads only. Lines with no tax source (legacy)
/// and `NOT_DETERMINED` lines are skipped, so a tenant without a determining
/// registration costs no read at all (requirements 1.2, 2.10).
pub async fn verify_for_issue(
    tx: &DatabaseTransaction,
    ctx: &ResolvedExecutionContext,
    header: &DocumentHeader,
    lines: &[DocumentLine],
    issue_date: &AccountingDate,
) -> Result<IssueTaxCheck, DocumentError> {
    // A quote posts nothing and converts to an invoice whose lines are
    // determined again (requirement 2.11.1), so its tax is checked where it
    // matters: when the invoice issues.
    if !header.kind.posts() {
        return Ok(IssueTaxCheck::default());
    }
    refuse_if_unresolved(lines)?;
    let mut check = IssueTaxCheck::default();
    let issue = issue_date.to_db_string();

    let again: Vec<&DocumentLine> = lines
        .iter()
        .filter(|l| {
            matches!(
                l.tax_source,
                Some(TaxSource::Determined | TaxSource::NotTaxable)
            )
        })
        .collect();
    if !again.is_empty() {
        let mut header_tax = HeaderTax::from_detail(&header.detail);
        header_tax.date = Some(issue.clone());
        let doc = TaxDoc {
            header_id: header.header_id,
            kind: header.kind,
            party_id: header.party_id,
            original_header_id: header.original_header_id,
            series_id: header.series_id,
            tax: &header_tax,
        };
        let entity_id = ctx.entity_id();
        let resolver = Engine::load_resolver(tx, entity_id).await?;
        let settled = tax_registration::of_lines(lines);
        let codes = tax_registration::codes_of(lines, &settled);
        let chosen =
            tax_registration::choose_for(tx, &entity_id, resolver, &doc, &codes, settled, true)
                .await?;
        let items: Vec<Uuid> = again
            .iter()
            .filter_map(|l| l.catalog_item_id)
            .collect::<HashSet<_>>()
            .into_iter()
            .collect();
        let facts = load_document_facts(tx, &entity_id, header.party_id, &items).await?;
        let engine = Engine::new(chosen, &doc, issue.clone(), facts)
            .with_scheme(tx)
            .await?;
        for line in again {
            let now = engine.determine(line.catalog_item_id)?;
            let before = line
                .tax_determination
                .as_ref()
                .and_then(stored_token)
                .unwrap_or_else(|| "unknown".to_string());
            let after = now.outcome.token();
            if before != after {
                return Err(DocumentError::forbidden(format!(
                    "tax_determination_changed:{}:{before}:{after}:{issue}",
                    line.ordinal
                )));
            }
            let mut record = now.record;
            if let (Value::Object(map), Some(carry)) = (
                &mut record,
                line.tax_determination.as_ref().and_then(|r| r.get("carry")),
            ) {
                map.insert("carry".into(), carry.clone());
            }
            check.records.insert(line.line_id, record);
        }
    }

    for line in lines {
        let Some(code) = line.tax_code.as_deref() else {
            continue;
        };
        match line.tax_source {
            Some(TaxSource::Override | TaxSource::Manual) => {
                ensure_code_usable(tx, line.ordinal, code, &issue).await?;
            }
            Some(TaxSource::Original) => check_original(tx, line, code).await?,
            _ => {}
        }
    }
    Ok(check)
}

/// What determination said about a line, as a token for the audit note: the
/// determined code, else `not_taxable`, `unresolved`, `attested` or
/// `not_engaged`.
fn determined_token(line: &DocumentLine) -> String {
    let record = line.tax_determination.as_ref();
    match record
        .and_then(|r| r.get("outcome"))
        .and_then(Value::as_str)
    {
        Some("determined") => record
            .and_then(|r| r.get("code"))
            .and_then(Value::as_str)
            .unwrap_or("determined")
            .to_string(),
        Some(other) => other.to_string(),
        None => "not_engaged".to_string(),
    }
}

/// The audit note of one issued document (requirement 3.6): its key, unique to
/// the document (`tax_issue:<header_id>`), and one entry per `OVERRIDE` or
/// `MANUAL` line with the ordinal, the determined outcome, the chosen outcome,
/// the reason and the principal kind. `None` when no line was overridden or
/// chosen by hand.
pub fn issue_audit_note(
    header_id: &Uuid,
    lines: &[DocumentLine],
    principal_kind: &str,
) -> Option<(String, Value)> {
    let entries: Vec<Value> = lines
        .iter()
        .filter(|l| matches!(l.tax_source, Some(TaxSource::Override | TaxSource::Manual)))
        .map(|l| {
            json!({
                "ordinal": l.ordinal,
                "source": l.tax_source.map(|s| s.as_str()),
                "determined": determined_token(l),
                "chosen": l.tax_code.clone().unwrap_or_else(|| "no_tax".to_string()),
                "reason": l.tax_reason,
                "principal_kind": principal_kind,
            })
        })
        .collect();
    (!entries.is_empty()).then(|| (format!("tax_issue:{header_id}"), Value::Array(entries)))
}

/// Attach [`issue_audit_note`] to the issuing command's audit row.
pub fn record_issue_audit(header_id: &Uuid, lines: &[DocumentLine], principal_kind: &str) {
    if let Some((key, note)) = issue_audit_note(header_id, lines, principal_kind) {
        uow::record_audit_note(&key, note);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rust_decimal::Decimal;

    fn line(ordinal: i32, source: Option<TaxSource>) -> DocumentLine {
        DocumentLine {
            line_id: Uuid::new_v4(),
            header_id: Uuid::nil(),
            entity_id: Uuid::nil(),
            ordinal,
            description: String::new(),
            catalog_item_id: None,
            account_id: None,
            quantity: Decimal::ONE,
            unit_price: Decimal::ONE,
            discount_percent: Decimal::ZERO,
            extended: Decimal::ZERO,
            line_discount: Decimal::ZERO,
            doc_discount_share: Decimal::ZERO,
            tax_base: Decimal::ZERO,
            net_amount: Decimal::ZERO,
            tax_amount: Decimal::ZERO,
            gross_amount: Decimal::ZERO,
            tax_code: None,
            tax_mode: None,
            uom_code: None,
            source_line_ref: None,
            dimension_set_id: None,
            detail: Value::Null,
            tax_source: source,
            determined_tax_code: None,
            tax_reason: None,
            tax_determination: None,
            row_version: 1,
        }
    }

    #[test]
    fn unresolved_lines_are_named_by_ordinal_in_order() {
        let lines = [
            line(1, Some(TaxSource::Determined)),
            line(2, Some(TaxSource::Unresolved)),
            line(3, None),
            line(4, Some(TaxSource::Unresolved)),
        ];
        assert_eq!(unresolved_ordinals(&lines).as_deref(), Some("2,4"));
        assert_eq!(
            refuse_if_unresolved(&lines).unwrap_err().reason(),
            "tax_unresolved:2,4"
        );
        assert_eq!(unresolved_ordinals(&lines[..1]), None);
        assert!(refuse_if_unresolved(&lines[..1]).is_ok());
    }

    #[test]
    fn the_issue_note_lists_only_overrides_and_manual_choices() {
        let header = Uuid::new_v4();
        let mut overridden = line(1, Some(TaxSource::Override));
        overridden.tax_code = Some("GST5".into());
        overridden.tax_reason = Some("reduced rate by notification".into());
        overridden.tax_determination = Some(json!({"outcome": "determined", "code": "GST18"}));
        let mut manual = line(2, Some(TaxSource::Manual));
        manual.tax_determination = Some(json!({"outcome": "unresolved"}));
        let mut attested = line(3, Some(TaxSource::Manual));
        attested.tax_code = Some("GST0".into());
        attested.tax_reason = Some("From expense claim EXP-1".into());
        attested.tax_determination = Some(json!({"outcome": "attested"}));
        let lines = [
            overridden,
            manual,
            attested,
            line(4, Some(TaxSource::Determined)),
            line(5, Some(TaxSource::Original)),
            line(6, None),
        ];
        let (key, note) = issue_audit_note(&header, &lines, "USER").expect("a note");
        assert_eq!(key, format!("tax_issue:{header}"));
        assert_eq!(
            note,
            json!([
                {"ordinal": 1, "source": "OVERRIDE", "determined": "GST18",
                 "chosen": "GST5", "reason": "reduced rate by notification",
                 "principal_kind": "USER"},
                {"ordinal": 2, "source": "MANUAL", "determined": "unresolved",
                 "chosen": "no_tax", "reason": null, "principal_kind": "USER"},
                {"ordinal": 3, "source": "MANUAL", "determined": "attested",
                 "chosen": "GST0", "reason": "From expense claim EXP-1",
                 "principal_kind": "USER"},
            ])
        );
        assert!(issue_audit_note(&header, &lines[3..], "USER").is_none());
    }

    #[test]
    fn the_issue_time_record_replaces_a_lines_record_only_where_it_was_determined_again() {
        let mut lines = [
            line(1, Some(TaxSource::Determined)),
            line(2, Some(TaxSource::Override)),
        ];
        let mut check = IssueTaxCheck::default();
        let record = json!({"outcome": "determined", "code": "GST18", "tax_date": "2026-06-15"});
        check.records.insert(lines[0].line_id, record.clone());
        check.apply(&mut lines);
        assert_eq!(lines[0].tax_determination, Some(record.clone()));
        assert_eq!(lines[1].tax_determination, None);
        assert_eq!(check.record_of(&lines[0].line_id), Some(&record));
        assert_eq!(check.record_of(&lines[1].line_id), None);
    }
}
