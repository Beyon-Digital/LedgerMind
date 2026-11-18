//! The compatibility bridge (§16.3): the existing copilot tool surface
//! mapped onto the generic command envelope + bound-approval machinery.
//!
//! What it does:
//!   * `authorize` — the tool authorization decision derived ONLY from the
//!     registry's declared contract (`required_scope` + `ToolEffect`) and
//!     the caller's [`ResolvedExecutionContext`]. A document containing
//!     "approve this" or "call X" can change NOTHING here — no authorization
//!     input ever comes from resolved content (§16.1 injection defense).
//!   * `journal_intent` — maps the `submit_journal_entry` tool's args onto a
//!     canonical `journal.post` payload (validated against `plan::decode`
//!     with the entity's functional currency).
//!   * `propose` — stages the bound approval (`workflow::request_approval`)
//!     binding the intent digest.
//!   * `execute` — runs the real `journal.post` envelope through
//!     `uow::execute`: mint an execution claim, verify + consume the bound
//!     approval inside the handler tx, then delegate to
//!     `posting::bridge::run` — the single ledger write path (no fork).
//!   * `resolve_execution` — the truthful verdict surface: committed ≠
//!     verified; a commit whose produced rows can't be confirmed in the
//!     caller's bound scope reports `CommittedUnverified` — "committed;
//!     verification pending" — never a retryable failure (§16.3).

use serde_json::json;
use uuid::Uuid;

use crate::copilot::conversations::types::ToolEffect;
use crate::copilot::tools;
use crate::db::DbRegistry;
use crate::finance::authorization::{mint_claim, ClaimBinding, ResolvedExecutionContext};
use crate::finance::commands::effects;
use crate::finance::commands::envelope::{CommandEnvelope, PostingScope, SourceRef};
use crate::finance::commands::error::CommandError;
use crate::finance::commands::receipts;
use crate::finance::commands::types::{CommandReceipt, OutcomeKind, ReceiptState};
use crate::finance::commands::uow::{self, Execution, Invocation};
use crate::finance::context::error as vocab;
use crate::finance::context::{self, AccountingDate};
use crate::finance::posting::plan;
use crate::finance::posting::rows;
use crate::finance::workflow::approval as workflow_approval;
use crate::finance::workflow::service as workflow_service;
use crate::finance::workflow::types::{NewApproval, ObservedFacts};
use crate::render::format_money;

use super::error::GroundingError;
use super::types::{
    AuthzDecision, BridgedIntent, BridgedOutcome, ProposalHandle, ProposalRequest,
    ToolAuthorization, BRIDGE_CONTRACT_VERSION, JOURNAL_OPERATION, JOURNAL_TOOL,
    TAXED_JOURNAL_TOOL,
};

// ---------------------------------------------------------------------------
// Authorization surface — registry truth only, never content
// ---------------------------------------------------------------------------

/// One registered tool's kernel-facing contract.
pub struct ToolSurface {
    pub required_scope: &'static str,
    pub effect: ToolEffect,
    /// `Some` for tools this lane maps onto a generic command operation
    /// (`submit_journal_entry`/`post_taxed_entry` → `journal.post`).
    pub bridged_operation: Option<&'static str>,
}

/// Look the tool up in the copilot registry — `None` for unknown names.
fn tool_surface(tool: &str) -> Option<ToolSurface> {
    Some(ToolSurface {
        required_scope: tools::required_scope(tool)?,
        effect: tools::effect(tool)?,
        bridged_operation: match tool {
            JOURNAL_TOOL | TAXED_JOURNAL_TOOL => Some(JOURNAL_OPERATION),
            _ => None,
        },
    })
}

fn effect_label(effect: ToolEffect) -> &'static str {
    match effect {
        ToolEffect::ReadOnly => "READ_ONLY",
        ToolEffect::Mutation => "MUTATION",
        ToolEffect::ExternalEffect => "EXTERNAL_EFFECT",
    }
}

/// The tool authorization decision for `ctx`. Inputs: registry contract +
/// context scopes. Content is never an input — this is the injection wall
/// (a resolved document carrying "approve this" grants nothing it lacks).
pub fn authorize(ctx: &ResolvedExecutionContext, tool: &str) -> ToolAuthorization {
    let Some(surface) = tool_surface(tool) else {
        return ToolAuthorization {
            tool: tool.to_string(),
            required_scope: None,
            effect: None,
            decision: AuthzDecision::Denied {
                reason: "unknown_tool".into(),
            },
        };
    };
    let effect = Some(effect_label(surface.effect));
    let required_scope = Some(surface.required_scope.to_string());
    if !ctx.has_scope(surface.required_scope) {
        return ToolAuthorization {
            tool: tool.to_string(),
            required_scope,
            effect,
            decision: AuthzDecision::Denied {
                reason: format!("missing_scope:{}", surface.required_scope),
            },
        };
    }
    let decision = match surface.effect {
        ToolEffect::ReadOnly => AuthzDecision::DirectRead,
        ToolEffect::Mutation | ToolEffect::ExternalEffect => match surface.bridged_operation {
            Some(operation) => AuthzDecision::RequiresApproval { operation },
            None => AuthzDecision::Unbridged {
                reason: format!("no_bridged_operation:{tool}"),
            },
        },
    };
    ToolAuthorization {
        tool: tool.to_string(),
        required_scope,
        effect,
        decision,
    }
}

/// The gate every write path enforces — `authorize` must land on
/// `RequiresApproval` before proposing or executing.
fn require_mutation_authority(
    ctx: &ResolvedExecutionContext,
    tool: &str,
) -> Result<(), CommandError> {
    match authorize(ctx, tool).decision {
        AuthzDecision::RequiresApproval { .. } => Ok(()),
        other => Err(CommandError::forbidden(format!(
            "tool_not_authorized:{tool}:{other:?}"
        ))),
    }
}

// ---------------------------------------------------------------------------
// Intent construction — submit_journal_entry → journal.post
// ---------------------------------------------------------------------------

/// Build the bridged `journal.post` intent from the tool's declared args.
/// Validates the payload through `plan::decode` against the entity's
/// functional currency — bad input fails before any approval is requested
/// (the same rejection the handler would emit).
pub async fn journal_intent(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    args: &serde_json::Value,
) -> Result<BridgedIntent, GroundingError> {
    journal_intent_for(registry, ctx, JOURNAL_TOOL, args).await
}

/// [`journal_intent`] parameterized by the dispatching tool — every journal
/// tool bridges onto the same `journal.post` operation, but the bound tool
/// name is what `authorize`/`require_mutation_authority` gate on, so a tool
/// with a different required scope (e.g. `post_taxed_entry` → `tax:write`)
/// keeps its own authority check.
pub async fn journal_intent_for(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    tool: &str,
    args: &serde_json::Value,
) -> Result<BridgedIntent, GroundingError> {
    let book_id = ctx
        .book_id()
        .ok_or_else(|| GroundingError::forbidden("book_unresolved"))?;
    let description = args
        .get("description")
        .and_then(|d| d.as_str())
        .unwrap_or("copilot proposal")
        .to_string();
    let date_raw = args
        .get("value_date")
        .or_else(|| args.get("accounting_date"))
        .and_then(|d| d.as_str())
        .ok_or_else(|| GroundingError::forbidden("accounting_date_required"))?;
    let accounting_date = AccountingDate::parse(date_raw)
        .map_err(|e| GroundingError::forbidden(format!("accounting_date:{e}")))?;
    let lines = args
        .get("lines")
        .and_then(|l| l.as_array())
        .ok_or_else(|| GroundingError::forbidden("lines_required"))?;
    let mut payload_lines = Vec::with_capacity(lines.len());
    for line in lines {
        let account_number = line
            .get("account_number")
            .and_then(|a| a.as_str())
            .ok_or_else(|| GroundingError::forbidden("account_number_required"))?;
        let debit = line
            .get("debit")
            .or_else(|| line.get("debit_amount"))
            .and_then(|v| v.as_str())
            .unwrap_or("0")
            .to_string();
        let credit = line
            .get("credit")
            .or_else(|| line.get("credit_amount"))
            .and_then(|v| v.as_str())
            .unwrap_or("0")
            .to_string();
        let mut entry = json!({
            "account_number": account_number,
            "debit": debit,
            "credit": credit,
        });
        if let Some(currency) = line.get("currency").and_then(|c| c.as_str()) {
            entry["currency"] = json!(currency);
        }
        // Tax payloads pass through verbatim — the posting plan validates
        // `{code: non-empty, ...}` per line, so the taxed-entry expansion
        // survives the bridge instead of being silently dropped.
        if let Some(tax) = line.get("tax").filter(|t| !t.is_null()) {
            entry["tax"] = tax.clone();
        }
        payload_lines.push(entry);
    }
    let payload = json!({
        "book_id": book_id.to_string(),
        "accounting_date": accounting_date.to_db_string(),
        "description": description,
        "lines": payload_lines,
    });

    // Validate against the entity's functional currency on one read tx —
    // the same decode the posting handler runs, so intent errors are
    // identical to execution errors (INVALID_CURRENCY/UNBALANCED_POSTING).
    let entity = ctx.entity_id();
    let ctx_owned = ctx.clone();
    let payload_for_decode = payload.clone();
    let ((amount, currency), _snapshot_at) =
        super::resolver::read_tx(registry, &ctx_owned, move |tx| {
            let payload = payload_for_decode.clone();
            Box::pin(async move {
                let profile = context::get_entity_profile(tx, entity)
                    .await?
                    .ok_or_else(|| GroundingError::not_found("legal_entity_profile", entity))?;
                let decoded = plan::decode(&payload, &profile.functional_currency)?;
                Ok((
                    format_money(&decoded.total_debits),
                    profile.functional_currency.as_str().to_string(),
                ))
            })
        })
        .await?;

    Ok(BridgedIntent {
        tool: tool.to_string(),
        operation: JOURNAL_OPERATION.to_string(),
        contract_version: BRIDGE_CONTRACT_VERSION,
        book_id,
        accounting_date,
        payload,
        amount: Some(amount),
        currency: Some(currency),
    })
}

// ---------------------------------------------------------------------------
// Propose — bound approval staging
// ---------------------------------------------------------------------------

/// Stage the bound approval for a bridged mutation — `approval.request` on
/// the workflow surface binding `intent.bound_digest`. Idempotent: the
/// request_nonce + digest dedupe returns the live request's handle.
pub async fn propose(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    request: ProposalRequest,
) -> Result<ProposalHandle, CommandError> {
    require_mutation_authority(ctx, &request.intent.tool)?;
    if ctx.book_id() != Some(request.intent.book_id) {
        return Err(CommandError::forbidden("intent_book_mismatch"));
    }
    let bound_digest = request.intent.bound_digest(ctx.entity_id());
    let execution = workflow_service::request_approval(
        registry,
        ctx,
        &request.idempotency_key,
        NewApproval {
            operation: request.intent.operation.clone(),
            contract_version: request.intent.contract_version as i32,
            bound_digest: bound_digest.clone(),
            source_kind: None,
            source_id: None,
            source_version: None,
            amount: request.intent.amount.clone(),
            currency: request.intent.currency.clone(),
            beneficiary_id: None,
            beneficiary_revision: None,
            policy_versions: request.policy_versions,
            approver_spec: request.approver_spec,
            ttl_secs: request.ttl_secs,
            impact_preview: request.impact_preview,
            proposal_ref: request.proposal_ref,
            request_nonce: request.request_nonce,
            create_work_item: request.create_work_item,
            book_id: Some(request.intent.book_id),
        },
    )
    .await?;
    let receipt = match execution {
        Execution::Committed { receipt, .. } | Execution::Replay { receipt, .. } => receipt,
    };
    if receipt.state != ReceiptState::Succeeded {
        return Err(CommandError::new(
            vocab::FEATURE_UNAVAILABLE,
            format!(
                "approval_request_not_succeeded:{}:{}",
                receipt.error_code.unwrap_or_default(),
                receipt.error_reason.unwrap_or_default()
            ),
            "inspect the recorded denial on the approval request",
        ));
    }
    let result = receipt.result.clone().unwrap_or_else(|| json!({}));
    let approval_id = result
        .get("approval_id")
        .and_then(|a| a.as_str())
        .and_then(|s| Uuid::parse_str(s).ok())
        .ok_or_else(|| CommandError::retryable("approval_result_missing"))?;
    let work_item_id = result
        .get("work_item_id")
        .and_then(|a| a.as_str())
        .and_then(|s| Uuid::parse_str(s).ok());
    let evidence_id = result
        .get("evidence_id")
        .and_then(|a| a.as_str())
        .and_then(|s| Uuid::parse_str(s).ok());
    let deduplicated = result
        .get("deduplicated")
        .and_then(|d| d.as_bool())
        .unwrap_or(false);
    Ok(ProposalHandle {
        approval_id,
        work_item_id,
        evidence_id,
        bound_digest,
        deduplicated,
        receipt,
    })
}

// ---------------------------------------------------------------------------
// Execute — real journal.post under the bound approval + claim
// ---------------------------------------------------------------------------

/// Execute a bridged mutation under its bound approval. Builds the real
/// `journal.post` envelope — `approval_id` bound into the payload digest,
/// a posting scope so the UoW takes period guards in lock order, and a
/// minted execution claim binding (action, digest, command_id). Inside the
/// handler: `verify_binding` → `consume_binding` (records
/// `consumed_command_id` + the APPROVED_BY evidence edge onto this
/// receipt) → `posting::bridge::run` — the single write path.
///
/// Recorded denials: an approval that is pending/rejected/expired/stale
/// produces a DENIED receipt (durable refusal), not a rollback — matching
/// `execute_bound`'s semantics.
pub async fn execute(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    approval_id: Uuid,
    idempotency_key: &str,
    intent: &BridgedIntent,
) -> Result<Execution, CommandError> {
    require_mutation_authority(ctx, &intent.tool)?;
    if intent.operation != JOURNAL_OPERATION {
        return Err(CommandError::forbidden(format!(
            "operation_unbridged:{}",
            intent.operation
        )));
    }
    if ctx.book_id() != Some(intent.book_id) {
        return Err(CommandError::forbidden("intent_book_mismatch"));
    }

    let mut envelope = CommandEnvelope {
        command_type: intent.operation.clone(),
        contract_version: intent.contract_version,
        idempotency_key: idempotency_key.to_string(),
        entity_id: ctx.entity_id(),
        book_id: Some(intent.book_id),
        target: None,
        payload: intent.payload.clone(),
        source_refs: vec![SourceRef {
            kind: "approval".into(),
            id: approval_id.to_string(),
            version: None,
        }],
        correlation_id: ctx.correlation_id().map(str::to_string),
        causation_id: ctx.causation_id().map(str::to_string),
        approval_id: Some(approval_id),
        policy_revision: None,
        claim_id: None,
        posting: Some(PostingScope {
            accounting_date: intent.accounting_date,
            book_ids: vec![intent.book_id],
        }),
    };
    envelope.validate(ctx)?;

    // The claim authorizes exactly this payload under this command identity.
    let digest = envelope.payload_digest();
    let command_id = envelope.command_id(&ctx.tenant_id(), &digest);
    let claim = mint_claim(
        registry,
        ctx,
        &ClaimBinding {
            action: envelope.operation(),
            payload_digest: digest,
            book_id: ctx.book_id(),
            command_id: Some(command_id),
            ttl_secs: None,
            correlation_id: ctx.correlation_id().map(str::to_string),
        },
    )
    .await?;
    envelope.claim_id = Some(claim.id);

    let bound_digest = intent.bound_digest(ctx.entity_id());
    uow::execute(registry, ctx, envelope, move |tx, inv: Invocation| {
        let bound_digest = bound_digest.clone();
        Box::pin(async move {
            let approval = match workflow_approval::verify_binding(
                tx,
                &inv.context,
                &inv,
                &approval_id,
                &bound_digest,
                &ObservedFacts::default(),
            )
            .await
            {
                Ok(approval) => approval,
                Err(err)
                    if matches!(
                        err.code(),
                        vocab::APPROVAL_REQUIRED
                            | vocab::APPROVAL_STALE
                            | vocab::FORBIDDEN
                            | vocab::RESOURCE_NOT_FOUND
                    ) =>
                {
                    return Ok(uow::recorded(
                        OutcomeKind::Denied,
                        err.code(),
                        err.reason(),
                        json!({
                            "approval_id": approval_id.to_string(),
                            "approval_reason": err.reason(),
                        }),
                    ));
                }
                Err(err) => return Err(CommandError::from(err)),
            };
            workflow_approval::consume_binding(tx, &inv.context, &inv, &approval)
                .await
                .map_err(CommandError::from)?;
            crate::finance::posting::bridge::run(tx, inv).await
        })
    })
    .await
}

// ---------------------------------------------------------------------------
// Verdict — the truthful outcome surface (§16.3)
// ---------------------------------------------------------------------------

/// Resolve one bridged execution's durable truth through the caller's
/// context. Committed receipts additionally verify their produced business
/// ids (e.g. the journal row) are reachable IN THE CALLER'S SCOPE — a
/// commit confirmed but not verifiable here is `CommittedUnverified`
/// (pending), never `Failed`.
pub async fn resolve_execution(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    command_id: Uuid,
) -> Result<BridgedOutcome, CommandError> {
    let target = crate::finance::authorization::open_routing_target(registry, ctx.route()).await?;
    let owned = ctx.clone();
    crate::db::routing::with_tenant_connection(registry, target, move |tx| {
        Box::pin(async move {
            crate::finance::authorization::verify_execution_binding(tx, &owned).await?;
            let Some(receipt) = receipts::get_receipt(tx, command_id).await? else {
                return Ok(BridgedOutcome::Unknown);
            };
            // No-oracle: a receipt outside the caller's entity or a different
            // principal is indistinguishable from absent.
            if receipt.entity_id != owned.entity_id()
                || receipt.principal_id != owned.principal().id()
            {
                return Ok(BridgedOutcome::Unknown);
            }
            let effects = effects::list_effects(tx, command_id).await?;
            let outcome = match receipt.state {
                ReceiptState::Denied => BridgedOutcome::Denied {
                    command_id,
                    code: receipt.error_code.clone().unwrap_or_default(),
                    reason: receipt.error_reason.clone().unwrap_or_default(),
                },
                ReceiptState::Failed => BridgedOutcome::Failed {
                    command_id,
                    code: receipt.error_code.clone().unwrap_or_default(),
                    reason: receipt.error_reason.clone().unwrap_or_default(),
                },
                ReceiptState::Succeeded => {
                    if verify_postconditions(tx, &owned, &receipt).await? {
                        BridgedOutcome::Committed { receipt, effects }
                    } else {
                        BridgedOutcome::CommittedUnverified { receipt, effects }
                    }
                }
                // AMBIGUOUS = the commit outcome itself is unclear; RECEIVED
                // cannot be committed-visible but is never treated as a
                // verdict either. Both surface as pending.
                _ => BridgedOutcome::CommittedUnverified { receipt, effects },
            };
            Ok(outcome)
        })
    })
    .await
}

/// Confirm a committed receipt's produced rows in the caller's scope:
/// every `journal` business id resolves to a book_journals row pinned to the
/// receipt's book and — when the caller is book-bound — to the caller's
/// book. Anything else is verifiable-by-construction.
async fn verify_postconditions(
    tx: &sea_orm::DatabaseTransaction,
    ctx: &ResolvedExecutionContext,
    receipt: &CommandReceipt,
) -> Result<bool, CommandError> {
    let Some(ids) = receipt.business_ids.as_array() else {
        return Ok(true);
    };
    for id in ids {
        let Some(kind) = id.get("kind").and_then(|k| k.as_str()) else {
            continue;
        };
        let Some(raw) = id.get("id").and_then(|i| i.as_str()) else {
            continue;
        };
        let Ok(parsed) = Uuid::parse_str(raw) else {
            continue;
        };
        if kind == "journal" {
            let Some(journal) = rows::get_journal(tx, parsed).await? else {
                return Ok(false);
            };
            if receipt.book_id.is_some_and(|b| journal.book_id != b)
                || ctx.book_id().is_some_and(|b| journal.book_id != b)
                || journal.entity_id != ctx.entity_id()
            {
                return Ok(false);
            }
        }
    }
    Ok(true)
}

impl BridgedOutcome {
    /// Map onto the existing copilot `EffectOutcome` semantics — invoked ≠
    /// committed; pending ≠ failure (§16.3).
    pub fn effect_outcome(&self) -> crate::copilot::tools::EffectOutcome {
        match self {
            BridgedOutcome::Committed { .. } | BridgedOutcome::Replay { .. } => {
                crate::copilot::tools::EffectOutcome::Succeeded
            }
            BridgedOutcome::Denied { .. } => crate::copilot::tools::EffectOutcome::Denied,
            BridgedOutcome::Failed { .. } => crate::copilot::tools::EffectOutcome::Failed,
            BridgedOutcome::CommittedUnverified { .. } | BridgedOutcome::Unknown => {
                crate::copilot::tools::EffectOutcome::Ambiguous
            }
        }
    }

    /// The pending note when the outcome is committed-but-unverifiable.
    pub fn pending_note(&self) -> Option<&'static str> {
        match self {
            BridgedOutcome::CommittedUnverified { .. } => Some(super::types::PENDING_NOTE),
            _ => None,
        }
    }

    /// Lift a `uow::execute` result into the verdict surface — the in-band
    /// answer without the read round-trip (does not run postcondition
    /// verification; callers wanting that use `resolve_execution`).
    pub fn from_execution(execution: Execution) -> Self {
        let replay = matches!(execution, Execution::Replay { .. });
        let (Execution::Committed { receipt, effects } | Execution::Replay { receipt, effects }) =
            execution;
        // The recorded state decides, for a replay exactly as for a fresh
        // commit: a replayed DENIED or FAILED receipt is never a success.
        match receipt.state {
            ReceiptState::Succeeded if replay => BridgedOutcome::Replay { receipt, effects },
            ReceiptState::Succeeded => BridgedOutcome::Committed { receipt, effects },
            ReceiptState::Denied => BridgedOutcome::Denied {
                command_id: receipt.command_id,
                code: receipt.error_code.clone().unwrap_or_default(),
                reason: receipt.error_reason.clone().unwrap_or_default(),
            },
            ReceiptState::Failed => BridgedOutcome::Failed {
                command_id: receipt.command_id,
                code: receipt.error_code.clone().unwrap_or_default(),
                reason: receipt.error_reason.clone().unwrap_or_default(),
            },
            _ => BridgedOutcome::CommittedUnverified { receipt, effects },
        }
    }
}
