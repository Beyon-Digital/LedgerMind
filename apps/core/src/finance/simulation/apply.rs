//! Promotion planning — turn validated hypothetical batches into
//! proposal material the P10 approval kernel binds (§15.4: "apply
//! scenario generates a reviewed set of new real-world proposals —
//! NEVER merges history/journal rows into production").
//!
//! This file is pure: it computes each batch's bound payload digest +
//! impact preview. The service layer turns each [`PromotionPlan`] into
//! a real `approvals` row via `workflow::approval::request` — the only
//! real-state write promotion performs, and it is a PROPOSAL: the
//! normal decide + command path still stands between the approval and
//! any journal.

use serde_json::{json, Value};
use uuid::Uuid;

use crate::finance::commands::digest::{self, PayloadView};
use crate::finance::posting::service::JOURNAL_POST;
use crate::render::format_money;

use super::rows::Batch;
use super::types::{PromotionPlan, SCENARIO_DISCLOSURE};

/// The operation every promoted batch binds — a scenario only ever
/// proposes journal postings.
pub const PROMOTED_OPERATION: &str = JOURNAL_POST;
pub const PROMOTED_CONTRACT_VERSION: i32 = 1;

/// Compute the bound material for one batch: the stored `journal.post`
/// payload digested through the same `payload_digest` view a real
/// command envelope produces with `approval_id = None` — the value the
/// approval kernel binds at request and re-checks at execution claim.
pub fn plan_one(entity_id: &Uuid, book_id: &Uuid, batch: &Batch) -> PromotionPlan {
    let bound_digest = digest::payload_digest(&PayloadView {
        command_type: PROMOTED_OPERATION,
        contract_version: PROMOTED_CONTRACT_VERSION as u32,
        entity_id,
        book_id: Some(book_id),
        target: None,
        source_refs: &json!([]),
        approval_id: None,
        policy_revision: None,
        payload: &batch.journal_payload,
    });
    let impact_preview: Value = json!({
        "kind": "journal.post",
        "scenario_id": batch.scenario_id.to_string(),
        "batch_id": batch.batch_id.to_string(),
        "accounting_date": batch.accounting_date.to_db_string(),
        "description": batch.description,
        "functional_currency": batch.functional_currency,
        "total_debits": format_money(&batch.total_debits),
        "total_credits": format_money(&batch.total_credits),
        "provenance": "simulation_scenario",
        "disclosure": SCENARIO_DISCLOSURE,
    });
    PromotionPlan {
        batch_id: batch.batch_id,
        payload: batch.journal_payload.clone(),
        bound_digest,
        amount: format_money(&batch.total_debits),
        currency: batch.functional_currency.clone(),
        impact_preview,
    }
}

/// Plans for every batch still in `HYPOTHETICAL` status.
pub fn plan_promotions(
    entity_id: &Uuid,
    book_id: &Uuid,
    batches: &[Batch],
) -> Vec<PromotionPlan> {
    batches
        .iter()
        .filter(|b| b.status == super::types::BATCH_HYPOTHETICAL)
        .map(|b| plan_one(entity_id, book_id, b))
        .collect()
}
