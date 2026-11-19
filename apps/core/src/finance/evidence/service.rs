//! Service entrypoints — the lane's public write/read API.
//!
//! Every write runs inside `uow::execute` as a typed command (`evidence.*`,
//! `extraction.*`): the receipt is the idempotency record, effects mark the
//! produced rows, and a denied write still leaves its denial audit. Reads
//! run through `with_tenant_connection` + `verify_execution_binding` — the
//! same entity/book fence as commands, no connection escapes unscoped.
//!
//! Domain lanes composing evidence ops inside their own command handlers
//! call the `objects`/`links`/`versions`/… tx-level functions directly on
//! the in-flight transaction instead.

use sea_orm::DatabaseTransaction;
use uuid::Uuid;

use super::error::EvidenceError;
use super::types::*;
use super::{extraction, lifecycle, links, objects, provenance, resolver, versions};
use crate::db::routing::{self, Target};
use crate::db::DbRegistry;
use crate::finance::authorization::{
    open_routing_target, verify_execution_binding, ResolvedExecutionContext,
};
use crate::finance::commands::envelope::{CommandEnvelope, CommandTarget};
use crate::finance::commands::error::CommandError;
use crate::finance::commands::types::{BusinessId, NewEffect};
use crate::finance::commands::uow::{self, Execution};
use crate::finance::commands::OutcomeKind;

// Operation names recorded on receipts (§6.3) — stable contract tokens.
pub const OP_REGISTER: &str = "evidence.register";
pub const OP_APPEND_VERSION: &str = "evidence.append_version";
pub const OP_LINK: &str = "evidence.link";
pub const OP_VERIFY_LINK: &str = "evidence.verify_link";
pub const OP_SET_HOLD: &str = "evidence.set_hold";
pub const OP_REDACT: &str = "evidence.redact";
pub const OP_EXTRACTION_RECORD: &str = "extraction.record";
pub const OP_EXTRACTION_REVIEW: &str = "extraction.review";

// Effect kinds marked on produced rows.
pub const EFFECT_EVIDENCE_OBJECT: &str = "EVIDENCE_OBJECT";
pub const EFFECT_EVIDENCE_VERSION: &str = "EVIDENCE_VERSION";
pub const EFFECT_EVIDENCE_LINK: &str = "EVIDENCE_LINK";
pub const EFFECT_EXTRACTION_RUN: &str = "EXTRACTION_RUN";
pub const EFFECT_LIFECYCLE: &str = "EVIDENCE_LIFECYCLE";

fn envelope(
    ctx: &ResolvedExecutionContext,
    operation: &str,
    idempotency_key: &str,
    payload: serde_json::Value,
    target: Option<CommandTarget>,
) -> CommandEnvelope {
    CommandEnvelope {
        command_type: operation.to_string(),
        contract_version: 1,
        idempotency_key: idempotency_key.to_string(),
        entity_id: ctx.entity_id(),
        book_id: ctx.book_id(),
        target,
        payload,
        source_refs: vec![],
        correlation_id: ctx.correlation_id().map(str::to_string),
        causation_id: ctx.causation_id().map(str::to_string),
        approval_id: None,
        policy_revision: None,
        claim_id: None,
        posting: None,
    }
}

/// Envelope echoes — the request fields, hand-encoded (the evidence lane
/// keeps inputs owned through the handler closure; the payload exists for
/// the digest + the audit echo, not as the data channel).
fn opt_uuid(v: Option<Uuid>) -> serde_json::Value {
    v.map(|u| serde_json::Value::String(u.to_string()))
        .unwrap_or(serde_json::Value::Null)
}

fn opt_i64(v: Option<i64>) -> serde_json::Value {
    v.map(serde_json::Value::from)
        .unwrap_or(serde_json::Value::Null)
}

fn opt_str(v: &Option<String>) -> serde_json::Value {
    v.clone()
        .map(serde_json::Value::String)
        .unwrap_or(serde_json::Value::Null)
}

fn opt_ts(v: Option<chrono::DateTime<chrono::Utc>>) -> serde_json::Value {
    v.map(|t| serde_json::Value::String(t.to_rfc3339()))
        .unwrap_or(serde_json::Value::Null)
}

fn effect(kind: &str, key: String, book: Option<Uuid>, result_ref: Option<String>) -> NewEffect {
    NewEffect {
        effect_kind: kind.to_string(),
        effect_key: key,
        target_book_id: book,
        target: result_ref.clone(),
        request_digest: None,
        outcome: OutcomeKind::Succeeded,
        result_ref,
    }
}

/// `evidence.register` — record a document + its first version.
pub async fn record_document(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
    input: RecordDocumentInput,
) -> Result<Execution, CommandError> {
    // Agent memory is written only by `agent.memory.record`, which fixes the
    // scope, owner check and provenance. A registered object could otherwise
    // forge a note into another person's private scope.
    if input.document_type == "AGENT_MEMORY" {
        return Err(CommandError::forbidden("document_type_reserved"));
    }
    let echo = serde_json::json!({
        "document_type": input.document_type,
        "origin_channel": input.origin_channel.as_str(),
        "received_at": opt_ts(input.received_at),
        "retention_class": input.retention_class.as_str(),
        "book_id": opt_uuid(input.book_id),
        "source_media_object_id": opt_uuid(input.source_media_object_id),
        "source_bucket": input.source_bucket,
        "source_object_key": input.source_object_key,
        "checksum_sha256": input.checksum_sha256,
        "encryption_status": input.encryption_status.as_str(),
        "size_bytes": opt_i64(input.size_bytes),
        "version_media_object_id": opt_uuid(input.version_media_object_id),
    });
    let env = envelope(ctx, OP_REGISTER, idempotency_key, echo, None);
    uow::execute(registry, ctx, env, move |tx, inv| {
        Box::pin(async move {
            let outcome = objects::record(tx, &inv.context, &input)
                .await
                .map_err(CommandError::from)?;
            Ok(uow::succeeded(
                serde_json::json!({
                    "evidence_id": outcome.object.evidence_id.to_string(),
                    "version_id": outcome.version.version_id.to_string(),
                    "deduplicated": outcome.deduplicated,
                }),
                vec![
                    BusinessId {
                        kind: "evidence_object".into(),
                        id: outcome.object.evidence_id.to_string(),
                    },
                    BusinessId {
                        kind: "evidence_version".into(),
                        id: outcome.version.version_id.to_string(),
                    },
                ],
                vec![
                    effect(
                        EFFECT_EVIDENCE_OBJECT,
                        format!("evidence_object:{}", outcome.object.evidence_id),
                        outcome.object.book_id,
                        Some(outcome.version.version_id.to_string()),
                    ),
                    effect(
                        EFFECT_EVIDENCE_VERSION,
                        format!("evidence_version:{}", outcome.version.version_id),
                        outcome.object.book_id,
                        Some(outcome.version.version_id.to_string()),
                    ),
                ],
            ))
        })
    })
    .await
}

/// `evidence.append_version` — new bytes for an existing object.
pub async fn append_version(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
    input: AppendVersionInput,
) -> Result<Execution, CommandError> {
    let echo = serde_json::json!({
        "evidence_id": input.evidence_id.to_string(),
        "content_checksum": input.content_checksum,
        "size_bytes": opt_i64(input.size_bytes),
        "media_object_id": opt_uuid(input.media_object_id),
        "parser_name": opt_str(&input.parser_name),
        "parser_version": opt_str(&input.parser_version),
    });
    let env = envelope(
        ctx,
        OP_APPEND_VERSION,
        idempotency_key,
        echo,
        Some(CommandTarget {
            resource_kind: "evidence_object".into(),
            resource_id: input.evidence_id.to_string(),
            expected_version: None,
        }),
    );
    uow::execute(registry, ctx, env, move |tx, inv| {
        Box::pin(async move {
            let outcome = versions::append(tx, &inv.context, &input)
                .await
                .map_err(CommandError::from)?;
            Ok(uow::succeeded(
                serde_json::json!({
                    "evidence_id": outcome.version.evidence_id.to_string(),
                    "version_id": outcome.version.version_id.to_string(),
                    "version_no": outcome.version.version_no,
                    "deduplicated": outcome.deduplicated,
                }),
                vec![BusinessId {
                    kind: "evidence_version".into(),
                    id: outcome.version.version_id.to_string(),
                }],
                vec![effect(
                    EFFECT_EVIDENCE_VERSION,
                    format!("evidence_version:{}", outcome.version.version_id),
                    None,
                    Some(outcome.version.version_id.to_string()),
                )],
            ))
        })
    })
    .await
}

/// `evidence.link` — assert a typed provenance edge.
pub async fn assert_link(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
    input: LinkInput,
) -> Result<Execution, CommandError> {
    let echo = serde_json::json!({
        "evidence_id": input.evidence_id.to_string(),
        "link_kind": input.link_kind.as_str(),
        "target_kind": input.target_kind.as_str(),
        "target_id": input.target_id.to_string(),
        "effect_index": opt_i64(input.effect_index.map(i64::from)),
    });
    let env = envelope(
        ctx,
        OP_LINK,
        idempotency_key,
        echo,
        Some(CommandTarget {
            resource_kind: "evidence_object".into(),
            resource_id: input.evidence_id.to_string(),
            expected_version: None,
        }),
    );
    uow::execute(registry, ctx, env, move |tx, inv| {
        Box::pin(async move {
            let outcome = links::append(tx, &inv.context, &input)
                .await
                .map_err(CommandError::from)?;
            Ok(uow::succeeded(
                serde_json::json!({
                    "link_id": outcome.link.link_id.to_string(),
                    "deduplicated": outcome.deduplicated,
                }),
                vec![BusinessId {
                    kind: "evidence_link".into(),
                    id: outcome.link.link_id.to_string(),
                }],
                vec![effect(
                    EFFECT_EVIDENCE_LINK,
                    format!("evidence_link:{}", outcome.link.link_id),
                    None,
                    Some(outcome.link.link_id.to_string()),
                )],
            ))
        })
    })
    .await
}

/// `evidence.verify_link` — the ASSERTED→VERIFIED transition.
pub async fn verify_link(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
    input: VerifyLinkInput,
) -> Result<Execution, CommandError> {
    let echo = serde_json::json!({
        "link_id": input.link_id.to_string(),
    });
    let env = envelope(
        ctx,
        OP_VERIFY_LINK,
        idempotency_key,
        echo,
        Some(CommandTarget {
            resource_kind: "evidence_link".into(),
            resource_id: input.link_id.to_string(),
            expected_version: None,
        }),
    );
    uow::execute(registry, ctx, env, move |tx, inv| {
        Box::pin(async move {
            let link = links::verify(tx, &inv.context, input.link_id)
                .await
                .map_err(CommandError::from)?;
            Ok(uow::succeeded(
                serde_json::json!({
                    "link_id": link.link_id.to_string(),
                    "status": link.status.as_str(),
                }),
                vec![BusinessId {
                    kind: "evidence_link".into(),
                    id: link.link_id.to_string(),
                }],
                vec![effect(
                    EFFECT_EVIDENCE_LINK,
                    format!("evidence_link:{}:verified", link.link_id),
                    None,
                    Some(link.link_id.to_string()),
                )],
            ))
        })
    })
    .await
}

/// `evidence.set_hold` — legal-hold toggle under optimistic concurrency.
pub async fn set_legal_hold(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
    input: SetHoldInput,
) -> Result<Execution, CommandError> {
    let echo = serde_json::json!({
        "evidence_id": input.evidence_id.to_string(),
        "legal_hold": input.legal_hold,
        "expected_version": input.expected_version,
    });
    let env = envelope(
        ctx,
        OP_SET_HOLD,
        idempotency_key,
        echo,
        Some(CommandTarget {
            resource_kind: "evidence_object".into(),
            resource_id: input.evidence_id.to_string(),
            expected_version: Some(input.expected_version as i64),
        }),
    );
    uow::execute(registry, ctx, env, move |tx, inv| {
        Box::pin(async move {
            let object = lifecycle::set_legal_hold(tx, &inv.context, &input)
                .await
                .map_err(CommandError::from)?;
            Ok(uow::succeeded(
                serde_json::json!({
                    "evidence_id": object.evidence_id.to_string(),
                    "legal_hold": object.legal_hold,
                    "row_version": object.row_version,
                }),
                vec![BusinessId {
                    kind: "evidence_object".into(),
                    id: object.evidence_id.to_string(),
                }],
                vec![effect(
                    EFFECT_LIFECYCLE,
                    format!(
                        "evidence_hold:{}:{}",
                        object.evidence_id, object.row_version
                    ),
                    object.book_id,
                    Some(object.evidence_id.to_string()),
                )],
            ))
        })
    })
    .await
}

/// `evidence.redact` — apply the one-way redaction tombstone.
pub async fn redact(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
    input: RedactInput,
) -> Result<Execution, CommandError> {
    let echo = serde_json::json!({
        "evidence_id": input.evidence_id.to_string(),
        "expected_version": input.expected_version,
    });
    let env = envelope(
        ctx,
        OP_REDACT,
        idempotency_key,
        echo,
        Some(CommandTarget {
            resource_kind: "evidence_object".into(),
            resource_id: input.evidence_id.to_string(),
            expected_version: Some(input.expected_version as i64),
        }),
    );
    uow::execute(registry, ctx, env, move |tx, inv| {
        Box::pin(async move {
            let object = lifecycle::redact(tx, &inv.context, &input)
                .await
                .map_err(CommandError::from)?;
            Ok(uow::succeeded(
                serde_json::json!({
                    "evidence_id": object.evidence_id.to_string(),
                    "redacted_at": opt_ts(object.redacted_at),
                    "row_version": object.row_version,
                }),
                vec![BusinessId {
                    kind: "evidence_object".into(),
                    id: object.evidence_id.to_string(),
                }],
                vec![effect(
                    EFFECT_LIFECYCLE,
                    format!(
                        "evidence_redact:{}:{}",
                        object.evidence_id, object.row_version
                    ),
                    object.book_id,
                    Some(object.evidence_id.to_string()),
                )],
            ))
        })
    })
    .await
}

/// `extraction.record` — parser/model output for a version.
pub async fn record_extraction(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
    input: RecordExtractionInput,
) -> Result<Execution, CommandError> {
    let echo = serde_json::json!({
        "evidence_version_id": input.evidence_version_id.to_string(),
        "parser_name": input.parser_name,
        "parser_version": input.parser_version,
        "model_name": opt_str(&input.model_name),
        "model_version": opt_str(&input.model_version),
        "status": input.status.as_str(),
    });
    let env = envelope(ctx, OP_EXTRACTION_RECORD, idempotency_key, echo, None);
    uow::execute(registry, ctx, env, move |tx, inv| {
        Box::pin(async move {
            let outcome = extraction::record(tx, &inv.context, &input)
                .await
                .map_err(CommandError::from)?;
            Ok(uow::succeeded(
                serde_json::json!({
                    "run_id": outcome.run.run_id.to_string(),
                    "deduplicated": outcome.deduplicated,
                }),
                vec![BusinessId {
                    kind: "extraction_run".into(),
                    id: outcome.run.run_id.to_string(),
                }],
                vec![effect(
                    EFFECT_EXTRACTION_RUN,
                    format!("extraction_run:{}", outcome.run.run_id),
                    None,
                    Some(outcome.run.run_id.to_string()),
                )],
            ))
        })
    })
    .await
}

/// `extraction.review` — the single-shot human review (§9.6).
pub async fn review_extraction(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
    input: ReviewExtractionInput,
) -> Result<Execution, CommandError> {
    let echo = serde_json::json!({
        "run_id": input.run_id.to_string(),
        "decision": input.decision.as_str(),
    });
    let legacy = envelope(
        ctx,
        OP_EXTRACTION_REVIEW,
        idempotency_key,
        echo,
        Some(CommandTarget {
            resource_kind: "extraction_run".into(),
            resource_id: input.run_id.to_string(),
            expected_version: None,
        }),
    );
    let mut env = legacy.clone();
    env.payload["corrected_fields"] = input
        .corrected_fields
        .clone()
        .unwrap_or(serde_json::Value::Null);
    // Old review receipts omitted corrections from their digest. Preserve a
    // lawful retry of that exact committed review, but never let the old
    // digest acknowledge changed corrections. The reviewed fields are
    // immutable, so this comparison remains valid before the UoW rechecks
    // receipt ownership/authority and performs its normal replay.
    if input.corrected_fields.is_some() {
        let owned = ctx.clone();
        let key = idempotency_key.to_string();
        let legacy_digest = legacy.payload_digest();
        let review = input.clone();
        let legacy_replay = with_tenant_tx(registry, ctx, move |tx| {
            Box::pin(async move {
                let receipt = crate::finance::commands::receipts::read_receipt(
                    tx,
                    OP_EXTRACTION_REVIEW,
                    &key,
                )
                .await
                .map_err(|_| EvidenceError::retryable("review_receipt_unavailable"))?;
                let Some(receipt) = receipt else {
                    return Ok(false);
                };
                if receipt.payload_digest != legacy_digest
                    || receipt.principal_kind != owned.principal().kind_str()
                    || receipt.principal_id != owned.principal().id()
                    || receipt.entity_id != owned.entity_id()
                    || receipt.book_id != owned.book_id()
                    || receipt.state != crate::finance::commands::ReceiptState::Succeeded
                {
                    return Ok(false);
                }
                let run = extraction::fetch_in_scope(tx, &owned, review.run_id).await?;
                Ok(run.reviewed_at.is_some()
                    && run.review_decision == Some(review.decision)
                    && run.corrected_fields == review.corrected_fields)
            })
        })
        .await
        .map_err(CommandError::from)?;
        if legacy_replay {
            env = legacy;
        }
    }
    uow::execute(registry, ctx, env, move |tx, inv| {
        Box::pin(async move {
            let run = extraction::review(tx, &inv.context, &input)
                .await
                .map_err(CommandError::from)?;
            Ok(uow::succeeded(
                serde_json::json!({
                    "run_id": run.run_id.to_string(),
                    "review_decision": run.review_decision.map(|d| d.as_str()),
                }),
                vec![BusinessId {
                    kind: "extraction_run".into(),
                    id: run.run_id.to_string(),
                }],
                vec![effect(
                    EFFECT_EXTRACTION_RUN,
                    format!("extraction_run:{}:review", run.run_id),
                    None,
                    Some(run.run_id.to_string()),
                )],
            ))
        })
    })
    .await
}

// ---------------------------------------------------------------------------
// Read paths — connection + binding fence, then the scope-checked query.

async fn with_tenant_tx<T, F>(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    f: F,
) -> Result<T, EvidenceError>
where
    T: 'static,
    F: 'static
        + Send
        + for<'c> FnOnce(
            &'c DatabaseTransaction,
        ) -> std::pin::Pin<
            Box<dyn std::future::Future<Output = Result<T, EvidenceError>> + Send + 'c>,
        >,
{
    let target: Target = open_routing_target(registry, ctx.route()).await?;
    let owned = ctx.clone();
    routing::with_tenant_connection(registry, target, move |tx| {
        Box::pin(async move {
            verify_execution_binding(tx, &owned).await?;
            f(tx).await
        })
    })
    .await
}

/// Scope-safe object fetch.
pub async fn get_object(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    evidence_id: Uuid,
) -> Result<EvidenceObject, EvidenceError> {
    let owned = ctx.clone();
    with_tenant_tx(registry, ctx, move |tx| {
        Box::pin(async move { objects::fetch_in_scope(tx, &owned, evidence_id).await })
    })
    .await
}

/// Entity-wide object listing — keyset pagination.
pub async fn list_objects(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    document_type: Option<String>,
    cursor: Option<String>,
    limit: usize,
) -> Result<ObjectPage, EvidenceError> {
    let owned = ctx.clone();
    with_tenant_tx(registry, ctx, move |tx| {
        Box::pin(async move {
            objects::list(
                tx,
                &owned,
                document_type.as_deref(),
                cursor.as_deref(),
                limit,
            )
            .await
        })
    })
    .await
}

/// Edges pointing at a target — "what justifies this object" (§9.7).
pub async fn links_for_target(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    target_kind: TargetKind,
    target_id: Uuid,
    effect_index: Option<i32>,
    cursor: Option<String>,
    limit: usize,
) -> Result<LinkEdgePage, EvidenceError> {
    let owned = ctx.clone();
    with_tenant_tx(registry, ctx, move |tx| {
        Box::pin(async move {
            links::for_target(
                tx,
                &owned,
                target_kind,
                target_id,
                effect_index,
                cursor.as_deref(),
                limit,
            )
            .await
        })
    })
    .await
}

/// Edges asserted by one evidence object — its forward provenance.
pub async fn links_for_evidence(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    evidence_id: Uuid,
    cursor: Option<String>,
    limit: usize,
) -> Result<LinkPage, EvidenceError> {
    let owned = ctx.clone();
    with_tenant_tx(registry, ctx, move |tx| {
        Box::pin(async move {
            links::for_evidence(tx, &owned, evidence_id, cursor.as_deref(), limit).await
        })
    })
    .await
}

/// Resolve one safe context reference (§9.8).
pub async fn resolve_ref(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    reference: resolver::ContextRef,
    include_snapshot: bool,
) -> Result<ResolvedContextRef, EvidenceError> {
    let owned = ctx.clone();
    with_tenant_tx(registry, ctx, move |tx| {
        Box::pin(async move { resolver::resolve(tx, &owned, &reference, include_snapshot).await })
    })
    .await
}

/// Order-preserving batch resolution — per-element outcomes.
pub async fn resolve_refs(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    references: Vec<resolver::ContextRef>,
    include_snapshot: bool,
) -> Result<Vec<Result<ResolvedContextRef, EvidenceError>>, EvidenceError> {
    let owned = ctx.clone();
    with_tenant_tx(registry, ctx, move |tx| {
        Box::pin(async move {
            Ok(resolver::resolve_many(tx, &owned, &references, include_snapshot).await)
        })
    })
    .await
}

/// The provenance chain behind a node (§9.7).
pub async fn provenance_ancestors(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    kind: TargetKind,
    id: Uuid,
    max_depth: u32,
    limit: usize,
) -> Result<ProvenanceChain, EvidenceError> {
    let owned = ctx.clone();
    with_tenant_tx(registry, ctx, move |tx| {
        Box::pin(async move { provenance::ancestors(tx, &owned, kind, id, max_depth, limit).await })
    })
    .await
}

/// What an evidence object flows into (§9.7).
pub async fn provenance_descendants(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    evidence_id: Uuid,
    max_depth: u32,
    limit: usize,
) -> Result<ProvenanceChain, EvidenceError> {
    let owned = ctx.clone();
    with_tenant_tx(registry, ctx, move |tx| {
        Box::pin(
            async move { provenance::descendants(tx, &owned, evidence_id, max_depth, limit).await },
        )
    })
    .await
}

/// One object's versions — newest first.
pub async fn list_versions(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    evidence_id: Uuid,
    cursor: Option<String>,
    limit: usize,
) -> Result<versions::VersionPage, EvidenceError> {
    let owned = ctx.clone();
    with_tenant_tx(registry, ctx, move |tx| {
        Box::pin(
            async move { versions::list(tx, &owned, evidence_id, cursor.as_deref(), limit).await },
        )
    })
    .await
}

/// Extraction runs for one object — newest first.
pub async fn list_extraction_runs(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    evidence_id: Uuid,
    cursor: Option<String>,
    limit: usize,
) -> Result<extraction::RunPage, EvidenceError> {
    let owned = ctx.clone();
    with_tenant_tx(registry, ctx, move |tx| {
        Box::pin(async move {
            extraction::list_for_object(tx, &owned, evidence_id, cursor.as_deref(), limit).await
        })
    })
    .await
}

/// Scope-checked extraction run fetch.
pub async fn get_extraction_run(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    run_id: Uuid,
) -> Result<ExtractionRun, EvidenceError> {
    let owned = ctx.clone();
    with_tenant_tx(registry, ctx, move |tx| {
        Box::pin(async move { extraction::fetch_in_scope(tx, &owned, run_id).await })
    })
    .await
}

/// §9.5 minimization posture for one object.
pub async fn deletion_eligibility(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    evidence_id: Uuid,
) -> Result<DeletionEligibility, EvidenceError> {
    let owned = ctx.clone();
    with_tenant_tx(registry, ctx, move |tx| {
        Box::pin(async move { lifecycle::deletion_eligibility(tx, &owned, evidence_id).await })
    })
    .await
}

/// Start an immutable-version-bound extraction as durable, fenced work.
/// Reconnects and concurrent callers converge even with different transport
/// idempotency keys. Only an explicit retry can replace a terminal failure.
pub async fn start_extraction(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
    evidence_id: Uuid,
    assist_with_ai: bool,
    retry: bool,
) -> Result<Execution, CommandError> {
    use crate::finance::jobs::queue;
    use sea_orm::ConnectionTrait;
    let model_signature = super::document::model_signature(assist_with_ai);
    let env = envelope(
        ctx,
        "evidence.extract",
        idempotency_key,
        serde_json::json!({
            "evidence_id": evidence_id, "assist_with_ai": assist_with_ai, "retry": retry,
        }),
        Some(CommandTarget {
            resource_kind: "evidence_object".into(),
            resource_id: evidence_id.to_string(),
            expected_version: None,
        }),
    );
    uow::execute(registry, ctx, env, move |tx, inv| {
        Box::pin(async move {
            let object = objects::fetch_in_scope(tx, &inv.context, evidence_id).await?;
            if object.is_redacted() { return Err(CommandError::forbidden("evidence_redacted")); }
            // Serializes latest-version selection and first-job creation.
            tx.execute(sea_orm::Statement::from_sql_and_values(sea_orm::DatabaseBackend::Postgres,
                "SELECT evidence_id FROM evidence_objects WHERE evidence_id = $1 FOR UPDATE", [evidence_id.into()])).await?;
            let version = versions::latest(tx, evidence_id).await?
                .ok_or_else(|| CommandError::not_found("evidence_version", evidence_id))?;
            if version.media_object_id.is_none() && object.source_media_object_id.is_none() {
                return Err(CommandError::forbidden("extraction_requires_media_object"));
            }
            let existing = latest_extraction_job(tx, evidence_id, Some(version.version_id), Some(assist_with_ai), Some(&model_signature)).await?;
            let existing = if let Some(job_id) = existing {
                queue::get(tx, job_id).await.map_err(job_command_error)?
            } else { None };
            let job = if let Some(job) = existing.as_ref().filter(|job| !retry || !job.state.is_terminal()) {
                (job.job_id, true)
            } else {
                let retry_suffix = existing.as_ref().map(|job| job.job_id.to_string()).unwrap_or_else(|| "initial".into());
                let input = serde_json::json!({
                    "evidence_id": evidence_id, "evidence_version_id": version.version_id,
                    "checksum_sha256": version.content_checksum, "parser_version": crate::ocr::PARSER_VERSION,
                    "assist_with_ai": assist_with_ai, "model_signature": model_signature,
                });
                let outcome = queue::enqueue(tx, &inv.context.tenant_id(), &queue::NewJob {
                    handler: super::document::EXTRACT_HANDLER.into(), handler_version: 1,
                    dedupe_key: format!("extract:{}:{}:{}:{}:{retry_suffix}", version.version_id, crate::ocr::PARSER_VERSION, assist_with_ai, model_signature),
                    input, entity_id: inv.context.entity_id(), book_id: inv.context.book_id(),
                    command_id: Some(inv.command_id), effect_id: None, due_at: None, max_attempts: 3,
                    correlation_id: inv.context.correlation_id().map(str::to_string),
                    causation_id: Some(inv.command_id.to_string()),
                }).await.map_err(job_command_error)?;
                (outcome.job_id, outcome.deduplicated)
            };
            Ok(uow::succeeded(serde_json::json!({
                "job_id": job.0, "evidence_id": evidence_id,
                "evidence_version_id": version.version_id, "deduplicated": job.1,
            }), vec![BusinessId {kind: "extraction_job".into(), id: job.0.to_string()}],
                vec![effect("EXTRACTION_JOB", format!("extraction_job:{}", job.0), inv.context.book_id(), Some(job.0.to_string()))]))
        })
    }).await
}

fn job_command_error(error: crate::finance::jobs::JobsError) -> CommandError {
    CommandError::new(error.code(), error.reason(), error.next_action())
}

async fn latest_extraction_job(
    tx: &DatabaseTransaction,
    evidence_id: Uuid,
    version_id: Option<Uuid>,
    assist_with_ai: Option<bool>,
    model_signature: Option<&str>,
) -> Result<Option<Uuid>, EvidenceError> {
    use sea_orm::ConnectionTrait;
    let row = tx
        .query_one(sea_orm::Statement::from_sql_and_values(
            sea_orm::DatabaseBackend::Postgres,
            "SELECT job_id FROM jobs WHERE handler = $1 AND input->>'evidence_id' = $2 \
         AND ($3::text IS NULL OR input->>'evidence_version_id' = $3) \
         AND ($4::boolean IS NULL OR (input->>'assist_with_ai')::boolean = $4) \
         AND ($5::text IS NULL OR (input->>'model_signature' = $5 AND input->>'parser_version' = $6)) \
         ORDER BY created_at DESC, job_id DESC LIMIT 1",
            [
                super::document::EXTRACT_HANDLER.into(),
                evidence_id.to_string().into(),
                version_id.map(|id| id.to_string()).into(),
                assist_with_ai.into(),
                model_signature.map(str::to_string).into(),
                crate::ocr::PARSER_VERSION.into(),
            ],
        ))
        .await?;
    row.map(|row| row.try_get("", "job_id").map_err(EvidenceError::from))
        .transpose()
}

/// Scope-checked progress independent of any device's transient upload state.
pub async fn extraction_status(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    job_id: Option<Uuid>,
    evidence_id: Option<Uuid>,
) -> Result<serde_json::Value, EvidenceError> {
    let ctx_owned = ctx.clone();
    with_tenant_tx(registry, ctx, move |tx| {
        Box::pin(async move {
            let job_id = match job_id {
                Some(id) => Some(id),
                None => {
                    let evidence_id = evidence_id.ok_or_else(|| {
                        EvidenceError::forbidden("job_id_or_evidence_id_required")
                    })?;
                    objects::fetch_in_scope(tx, &ctx_owned, evidence_id).await?;
                    latest_extraction_job(tx, evidence_id, None, None, None).await?
                }
            };
            let Some(job_id) = job_id else {
                return Ok(serde_json::Value::Null);
            };
            let job = crate::finance::jobs::queue::get(tx, job_id)
                .await
                .map_err(|error| {
                    EvidenceError::new(error.code(), error.reason(), error.next_action())
                })?
                .ok_or_else(|| EvidenceError::not_found("extraction_job", job_id))?;
            if job.handler != super::document::EXTRACT_HANDLER
                || job.entity_id != ctx_owned.entity_id()
            {
                return Err(EvidenceError::not_found("extraction_job", job_id));
            }
            let object_id = job
                .input
                .get("evidence_id")
                .and_then(serde_json::Value::as_str)
                .and_then(|value| Uuid::parse_str(value).ok())
                .ok_or_else(|| EvidenceError::not_found("extraction_job", job_id))?;
            objects::fetch_in_scope(tx, &ctx_owned, object_id).await?;
            if evidence_id.is_some_and(|requested| requested != object_id) {
                return Err(EvidenceError::not_found("extraction_job", job_id));
            }
            Ok(serde_json::json!({
                "job_id": job_id, "evidence_id": object_id,
                "evidence_version_id": job.input.get("evidence_version_id"),
                "state": job.state.as_str(), "attempts": job.attempts,
                "assist_with_ai": job.input.get("assist_with_ai"),
                "run_id": job.result.as_ref().and_then(|result| result.get("run_id")),
                "last_error_code": job.last_error_code, "last_error_reason": job.last_error_reason,
            }))
        })
    })
    .await
}
