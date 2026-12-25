//! The reads of a return. Each takes the registration it is about, runs inside
//! the caller's read-only transaction and returns money as decimal text only.

use std::collections::BTreeMap;

use sea_orm::DatabaseTransaction;
use serde_json::{json, Value};
use uuid::Uuid;

use super::books::{load, Which};
use super::classify::{classify, Classified};
use super::values::{DocKind, Severity};
use super::{registration, Registration, ReturnForm, TaxPeriod};
use crate::finance::commands::CommandError;

/// The most documents one read returns.
pub const PAGE_MAX: usize = 500;

/// Which part of a long list to return.
#[derive(Debug, Clone, Copy)]
pub struct Page {
    pub offset: usize,
    pub limit: usize,
}

impl Page {
    pub fn of<T: Clone>(&self, all: &[T]) -> Vec<T> {
        all.iter()
            .skip(self.offset)
            .take(self.limit.min(PAGE_MAX))
            .cloned()
            .collect()
    }
}

/// The kinds of document a form reads.
pub fn kinds_of(form: ReturnForm) -> Vec<DocKind> {
    let mut kinds = DocKind::OUTWARD.to_vec();
    if form == ReturnForm::Gstr3b {
        kinds.extend(DocKind::INWARD);
    }
    kinds
}

/// How many exceptions of each severity there are.
pub fn exception_counts(list: &[super::values::Exception]) -> Value {
    let blocking = list
        .iter()
        .filter(|e| e.severity == Severity::Blocking)
        .count();
    json!({ "blocking": blocking, "warnings": list.len() - blocking })
}

fn preview_json(
    own: &Registration,
    form: ReturnForm,
    period: &TaxPeriod,
    found: &Classified,
    page: Page,
) -> Value {
    json!({
        "registration_id": own.id.to_string(),
        "gstin": own.gstin,
        "form": form.as_str(),
        "period": period.label(),
        "period_start": period.start_text(),
        "period_months": period.months(),
        "sections": found.sections,
        "table_3b": found.table_3b,
        "hsn": found.hsn,
        "series": found.series,
        "document_count": found.documents.len(),
        "documents": page.of(&found.documents),
        "exceptions": page.of(&found.exceptions),
        "exception_counts": exception_counts(&found.exceptions),
        // A preview is worked out on the spot and is never what was filed.
        "stored": false,
    })
}

/// What the books give a return right now, without keeping it.
pub async fn preview(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    registration_id: &Uuid,
    form: ReturnForm,
    period: TaxPeriod,
    page: Page,
) -> Result<Value, CommandError> {
    let own = registration(tx, registration_id).await?;
    let docs = load(tx, entity_id, &own, &kinds_of(form), &Which::In(period)).await?;
    let found = classify(form, &own, &docs, &BTreeMap::new());
    Ok(preview_json(&own, form, &period, &found, page))
}
