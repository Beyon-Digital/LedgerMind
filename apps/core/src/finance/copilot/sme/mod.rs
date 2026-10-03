//! `finance::copilot::sme` — A02: the SME domain tool lane (§16).
//!
//! Two surfaces, one dispatcher:
//!
//! * **Ask/Analyze** — read tools that surface the accepted domain
//!   services (C08 reports, K03 recon facts, settlement/document rows)
//!   as bounded, cited [`SmeAnswer`]s. Every material figure traces to
//!   a service output or a deterministic calculation on one; a typed
//!   `Unavailable` is a valid answer — invention is not.
//! * **Act** — preview tools that produce the P10 preview artifact
//!   (typed diff + bound-approval requirement) through
//!   `workflow::service::create_preview`, never executing the domain
//!   command. The §16.3 chain stays `preview → bound approval → domain
//!   command → receipt`.
//!
//! Authorization is derived from the declared [`contract::ToolContract`]
//! rows + the caller's [`ResolvedExecutionContext`] — resolved document
//! or prompt content can add nothing (the A01 injection wall carried
//! onto the tool surface).

pub mod contract;
pub mod error;
pub mod previews;
pub mod reads;
pub mod types;

pub use contract::{contract, tools};
pub use error::SmeToolError;
pub use types::{
    EffectClass, Freshness, PreviewArtifact, ResultSemantics, SensitivePolicy, SmeAnswer, SmeFact,
    ToolContract, ToolOutcome, UnavailableEntry, MAX_PAGE, MODE_ACT, MODE_ANALYZE, MODE_ASK,
    TOOL_VERSION,
};

use crate::db::DbRegistry;
use crate::finance::authorization::ResolvedExecutionContext;

/// §16.1 contract + §16.2/§16.3 gate, then dispatch.
///
/// Rejects in order:
///   unknown tool → `FEATURE_UNAVAILABLE` (`unknown_tool:{id}`)
///   mode outside the contract's modes → `FORBIDDEN` (`mode_denied:*`)
///   capability absent (any-of) → `FORBIDDEN` (`missing_capability:*`)
///   undeclared args or missing required → `FORBIDDEN`
///   (`args_unknown:*` / `args_missing:*`)
///
/// then hands the validated args to the declared implementation.
pub async fn invoke(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    mode: &str,
    tool_id: &str,
    args: &serde_json::Value,
) -> Result<ToolOutcome, SmeToolError> {
    let contract = contract(tool_id).ok_or_else(|| {
        SmeToolError::feature_unavailable(format!("unknown_tool:{tool_id}"))
    })?;
    if !contract.modes.contains(&mode) {
        return Err(SmeToolError::forbidden(format!(
            "mode_denied:{mode}:{tool_id}"
        )));
    }
    if !contract
        .capabilities
        .iter()
        .any(|cap| ctx.has_capability(cap))
    {
        return Err(SmeToolError::forbidden(format!(
            "missing_capability:{}:{}",
            contract.capabilities.join("|"),
            tool_id
        )));
    }
    let obj = args
        .as_object()
        .ok_or_else(|| SmeToolError::forbidden("args_invalid:not_object"))?;
    for key in obj.keys() {
        if !contract.input_required.contains(&key.as_str())
            && !contract.input_optional.contains(&key.as_str())
        {
            return Err(SmeToolError::forbidden(format!("args_unknown:{key}")));
        }
    }
    for name in contract.input_required {
        match obj.get(*name) {
            None | Some(serde_json::Value::Null) => {
                return Err(SmeToolError::forbidden(format!("args_missing:{name}")))
            }
            _ => {}
        }
    }

    match tool_id {
        "sme.cash_movement" => Ok(ToolOutcome::Answer(
            reads::cash_movement(registry, ctx, contract.id, args).await?,
        )),
        "sme.ar_aging" => Ok(ToolOutcome::Answer(
            reads::aging(registry, ctx, contract.id, true, args, contract.max_items).await?,
        )),
        "sme.ap_aging" => Ok(ToolOutcome::Answer(
            reads::aging(registry, ctx, contract.id, false, args, contract.max_items).await?,
        )),
        "sme.customer_statement" => Ok(ToolOutcome::Answer(
            reads::statement(registry, ctx, contract.id, true, args, contract.max_items).await?,
        )),
        "sme.vendor_statement" => Ok(ToolOutcome::Answer(
            reads::statement(registry, ctx, contract.id, false, args, contract.max_items).await?,
        )),
        "sme.unmatched_bank_items" => Ok(ToolOutcome::Answer(
            reads::unmatched_bank_items(registry, ctx, contract.id, args, contract.max_items)
                .await?,
        )),
        "sme.open_items" => Ok(ToolOutcome::Answer(
            reads::open_items(registry, ctx, contract.id, args, contract.max_items).await?,
        )),
        "sme.document_status" => reads::document_status(registry, ctx, contract.id, args).await,
        "sme.bill_status" => reads::bill_status(registry, ctx, contract.id, args).await,
        "sme.payment_status" => reads::payment_status(registry, ctx, contract.id, args).await,
        "sme.preview_record_payment" => {
            previews::preview_record(registry, ctx, contract.id, true, args).await
        }
        "sme.preview_record_receipt" => {
            previews::preview_record(registry, ctx, contract.id, false, args).await
        }
        "sme.preview_confirm_match" => {
            previews::preview_confirm_match(registry, ctx, contract.id, args).await
        }
        "sme.preview_correct_document" => {
            previews::preview_correct_document(registry, ctx, contract.id, args).await
        }
        _ => unreachable!("contract() above only returns declared ids"),
    }
}
