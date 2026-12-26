//! The public surface of `finance::banking` — every write is a command
//! through `uow::execute`: receipts, effects and audit rows land in the
//! same transaction as the domain rows. Read helpers sit on
//! `DatabaseTransaction` inside the domain modules (`accounts::*`,
//! `imports::*`).
//!
//! Five commands + one job driver:
//!
//!   banking.account.open    — claim `(entity, account_key)` (replay/adopt)
//!   banking.account.update  — optimistic-gated mutation + Active→Closed
//!   banking.import.stage    — content+parser+mapping claim → evidence → job
//!   banking.import.parse    — normalize into staged rows (no lines)
//!   banking.import.commit   — staged rows → bank_statement_lines batch
//!
//! Parse/commit run through `run_imports_once`, which claims
//! `banking.import.process` jobs and drives each as TWO commands —
//! the import row rides the job input; the command idempotency keys are
//! epoch-free (`banking-import-{parse,commit}:{import}`) so a re-claimed
//! job under a new driver epoch replays receipts instead of re-doing
//! work.
//!
//! All mutating commands require the `bank:import` capability — the
//! §12 lane gate. Committing a bank line NEVER posts a journal.

use sea_orm::ConnectionTrait;
use uuid::Uuid;

use super::accounts;
use super::commit::{self, CommitStats};
use super::digest;
use super::error::BankingError;
use super::imports;
use super::types::{BankAccountSpec, BankAccountUpdateSpec, ImportRun, ImportStageSpec};
use crate::db::routing::{self, Target};
use crate::db::DbRegistry;
use crate::finance::authorization::{capability, open_routing_target, ResolvedExecutionContext};
use crate::finance::commands::envelope::{CommandEnvelope, CommandTarget, SourceRef};
use crate::finance::commands::types::{BusinessId, NewEffect, OutcomeKind};
use crate::finance::commands::uow::{self, Execution};
use crate::finance::context::error as vocab;
use crate::finance::jobs::{self, ClaimSpec, Failure, FailureClass, JobRow, Lease};
use crate::media::MediaBackend;

const CONTRACT_VERSION: u32 = 1;

const OP_ACCOUNT_OPEN: &str = "banking.account.open";
const OP_ACCOUNT_UPDATE: &str = "banking.account.update";
const OP_IMPORT_STAGE: &str = "banking.import.stage";
const OP_IMPORT_PARSE: &str = "banking.import.parse";
const OP_IMPORT_COMMIT: &str = "banking.import.commit";

/// The job handler `run_imports_once` claims — stage enqueues under it.
pub const IMPORT_JOB_HANDLER: &str = "banking.import.process";

const EFFECT_BANK_ACCOUNT: &str = "BANK_ACCOUNT";
const EFFECT_BANK_IMPORT: &str = "BANK_IMPORT";
const EFFECT_BANK_LINE: &str = "BANK_LINE";
const EFFECT_EVIDENCE: &str = "EVIDENCE_OBJECT";

fn envelope(
    ctx: &ResolvedExecutionContext,
    operation: &str,
    idempotency_key: &str,
    payload: serde_json::Value,
    target: Option<CommandTarget>,
) -> CommandEnvelope {
    CommandEnvelope {
        command_type: operation.to_string(),
        contract_version: CONTRACT_VERSION,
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

fn bid(kind: &str, id: impl std::fmt::Display) -> BusinessId {
    BusinessId {
        kind: kind.to_string(),
        id: id.to_string(),
    }
}

fn require_bank_import(ctx: &ResolvedExecutionContext) -> Result<(), BankingError> {
    if !ctx.has_capability(capability::BANK_IMPORT) {
        return Err(BankingError::forbidden("capability:bank:import"));
    }
    Ok(())
}

/// `banking.account.open` — declare a bank account under the entity.
/// `account_key` is the entity-scoped claim: an identical spec replays
/// (adopt), a divergent one is IDEMPOTENCY_CONFLICT.
pub async fn open_bank_account(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
    spec: BankAccountSpec,
) -> Result<Execution, BankingError> {
    require_bank_import(ctx)?;
    let bank_account_id = digest::bank_account_id(&ctx.entity_id(), &spec.account_key);
    let echo = serde_json::json!({
        "account_key": spec.account_key,
        "display_name": spec.display_name,
        "currency": spec.currency,
        "connector": spec.connector.as_str(),
        "posting_role": spec.posting_role.as_str(),
        "external_ref_masked": spec.external_ref_masked,
        "institution": spec.institution,
        "ledger_account_id": spec.ledger_account_id.map(|u| u.to_string()),
        "clearing_account_id": spec.clearing_account_id.map(|u| u.to_string()),
        "party_id": spec.party_id.map(|u| u.to_string()),
    });
    let env = envelope(
        ctx,
        OP_ACCOUNT_OPEN,
        idempotency_key,
        echo,
        Some(CommandTarget {
            resource_kind: "bank_account".to_string(),
            resource_id: bank_account_id.to_string(),
            expected_version: None,
        }),
    );
    uow::execute(registry, ctx, env, move |tx, inv| {
        Box::pin(async move {
            let (account, adopted) = accounts::open(tx, &inv, &spec)
                .await
                .map_err(BankingError::into_command)?;
            let result = serde_json::json!({
                "bank_account_id": account.bank_account_id.to_string(),
                "deduplicated": adopted,
                "status": account.status,
                "row_version": account.row_version,
            });
            Ok(uow::succeeded(
                result,
                vec![bid("bank_accounts", account.bank_account_id)],
                vec![effect(
                    EFFECT_BANK_ACCOUNT,
                    format!("bank-account:{}", account.bank_account_id),
                    None,
                    Some(account.bank_account_id.to_string()),
                )],
            ))
        })
    })
    .await
    .map_err(BankingError::from)
}

/// `banking.account.update` — mutable-surface mutation gated on
/// `expected_version`; `Active → Closed` is terminal (a closed account
/// rejects further stages).
pub async fn update_bank_account(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
    spec: BankAccountUpdateSpec,
) -> Result<Execution, BankingError> {
    require_bank_import(ctx)?;
    let echo = serde_json::json!({
        "bank_account_id": spec.bank_account_id.to_string(),
        "expected_version": spec.expected_version,
        "display_name": spec.display_name,
        "institution": spec.institution,
        "ledger_account_id": spec.ledger_account_id.map(|u| u.to_string()),
        "clearing_account_id": spec.clearing_account_id.map(|u| u.to_string()),
        "party_id": spec.party_id.map(|u| u.to_string()),
        "status": spec.status.map(|s| s.as_str()),
    });
    let env = envelope(
        ctx,
        OP_ACCOUNT_UPDATE,
        idempotency_key,
        echo,
        Some(CommandTarget {
            resource_kind: "bank_account".to_string(),
            resource_id: spec.bank_account_id.to_string(),
            expected_version: Some(spec.expected_version),
        }),
    );
    uow::execute(registry, ctx, env, move |tx, inv| {
        Box::pin(async move {
            let account = accounts::update(tx, &inv, &spec)
                .await
                .map_err(BankingError::into_command)?;
            let result = serde_json::json!({
                "bank_account_id": account.bank_account_id.to_string(),
                "status": account.status,
                "row_version": account.row_version,
            });
            Ok(uow::succeeded(
                result,
                vec![bid("bank_accounts", account.bank_account_id)],
                vec![effect(
                    EFFECT_BANK_ACCOUNT,
                    format!("bank-account:{}", account.bank_account_id),
                    None,
                    Some(account.bank_account_id.to_string()),
                )],
            ))
        })
    })
    .await
    .map_err(BankingError::from)
}

/// `banking.import.stage` byte-source resolution — the codebase's
/// established large-payload convention (media object + evidence anchor,
/// the same `media.upload` → `evidence.register` chain every other binary
/// payload follows). The evidence object is fetched in scope (entity +
/// book gate), must be a BANK_STATEMENT anchored to a media row, and the
/// fetched bytes are pinned to the media row's recorded checksum — the
/// whole provenance chain is server-verified. This runs as a read-only
/// prelude BEFORE `uow::execute` (same pattern as
/// `books::batch_scope_books`): object storage never holds the command
/// transaction open, and the staged sha256 recomputes over the resolved
/// bytes inside the command regardless.
async fn resolve_stage_source(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    evidence_id: Uuid,
    media: Option<&MediaBackend>,
) -> Result<Vec<u8>, BankingError> {
    let backend = media.ok_or_else(|| BankingError::dependency("media_backend_unconfigured"))?;
    let target: Target = open_routing_target(registry, ctx.route())
        .await
        .map_err(BankingError::from)?;
    let owned = ctx.clone();
    let (object_key, checksum) = routing::with_tenant_connection(registry, target, move |tx| {
        Box::pin(async move {
            let evidence =
                crate::finance::evidence::objects::fetch_in_scope(tx, &owned, evidence_id)
                    .await
                    .map_err(BankingError::from)?;
            if evidence.document_type != "BANK_STATEMENT" {
                return Err(BankingError::forbidden("statement_evidence_kind"));
            }
            let media_id = evidence
                .source_media_object_id
                .ok_or_else(|| BankingError::forbidden("statement_evidence_unanchored"))?;
            let row = tx
                .query_one(super::rowutil::stmt(
                    "SELECT checksum_sha256, object_key FROM media_objects \
                         WHERE id = $1::uuid",
                    vec![media_id.to_string().into()],
                ))
                .await
                .map_err(BankingError::storage)?
                .ok_or_else(|| BankingError::not_found("media_object", media_id))?;
            let checksum: String = row
                .try_get("", "checksum_sha256")
                .map_err(BankingError::storage)?;
            if checksum != evidence.checksum_sha256 {
                return Err(BankingError::forbidden("statement_evidence_drift"));
            }
            let object_key: String = row
                .try_get("", "object_key")
                .map_err(BankingError::storage)?;
            Ok::<_, BankingError>((object_key, checksum))
        })
    })
    .await?;
    // The cap is the banking domain's, not the upload ceiling — a
    // statement object past MAX_CONTENT_BYTES is rejected, never trimmed.
    let bytes = match backend
        .get(&object_key, super::types::MAX_CONTENT_BYTES as u64)
        .await
    {
        Ok(Some(bytes)) => bytes,
        Ok(None) => return Err(BankingError::forbidden("statement_source_missing")),
        Err(crate::media::MediaBackendError::TooLarge { .. }) => {
            return Err(BankingError::forbidden("content_too_large"))
        }
        Err(e) => return Err(BankingError::dependency(format!("media:{e}"))),
    };
    if digest::sha256_bytes_hex(&bytes) != checksum {
        return Err(BankingError::forbidden("statement_source_checksum"));
    }
    Ok(bytes)
}

/// `banking.import.stage` — the import claim: content bytes + pinned
/// parser + declared mapping recorded atomically with the evidence
/// object and the pipeline job. The payload carries sha256 + byte count
/// only — raw content lives on the import row + evidence, never in a
/// command payload (the 64KB envelope bound would reject real files).
///
/// Byte source — exactly one of:
///   - `content`   — small inline byte list (wire cap
///     `MAX_INLINE_CONTENT_BYTES`); empty/absent means the evidence path.
///   - `source_evidence` — `evidence_id` naming an evidence-anchored
///     media object; the service resolves + verifies the bytes itself
///     (`resolve_stage_source`). This is the path for real statements
///     (KBs–MBs) that could never fit a command envelope.
pub async fn stage_import(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
    mut spec: ImportStageSpec,
    source_evidence: Option<Uuid>,
    media: Option<&MediaBackend>,
) -> Result<Execution, BankingError> {
    require_bank_import(ctx)?;
    match (spec.content.is_empty(), source_evidence) {
        (true, Some(evidence_id)) => {
            spec.content = resolve_stage_source(registry, ctx, evidence_id, media).await?;
        }
        (true, None) => return Err(BankingError::forbidden("content_source_required")),
        (false, Some(_)) => return Err(BankingError::forbidden("content_source_ambiguous")),
        (false, None) => {}
    }
    if spec.content.is_empty() || spec.content.len() > super::types::MAX_CONTENT_BYTES {
        return Err(BankingError::forbidden("content_bounds"));
    }
    let source_sha256 = digest::sha256_bytes_hex(&spec.content);
    let content_bytes = spec.content.len() as i64;
    let import_id = digest::import_id(&ctx.entity_id(), &spec.bank_account_id, &source_sha256);
    let mut echo = serde_json::json!({
        "bank_account_id": spec.bank_account_id.to_string(),
        "source_kind": spec.source_kind.as_str(),
        "source_name": spec.source_name,
        "source_sha256": source_sha256,
        "content_bytes": content_bytes,
        "parser_name": spec.parser_name,
        "parser_version": spec.parser_version,
        "mapping": spec.mapping,
    });
    // Named only when asked for, so a request stored before it existed replays.
    if spec.review {
        echo["review"] = true.into();
    }
    let env = envelope(
        ctx,
        OP_IMPORT_STAGE,
        idempotency_key,
        echo,
        Some(CommandTarget {
            resource_kind: "bank_import".to_string(),
            resource_id: import_id.to_string(),
            expected_version: None,
        }),
    );
    uow::execute(registry, ctx, env, move |tx, inv| {
        Box::pin(async move {
            let (import, deduplicated, evidence_id) = imports::stage(tx, &inv, &spec)
                .await
                .map_err(BankingError::into_command)?;
            let result = serde_json::json!({
                "import_id": import.import_id.to_string(),
                "status": import.status,
                "deduplicated": deduplicated,
                "source_sha256": import.source_sha256,
                "content_bytes": import.content_bytes,
                "evidence_id": evidence_id.map(|e| e.to_string()),
            });
            let mut effects = vec![effect(
                EFFECT_BANK_IMPORT,
                format!("bank-import:{}", import.import_id),
                None,
                Some(import.import_id.to_string()),
            )];
            if let Some(eid) = evidence_id {
                effects.push(effect(
                    EFFECT_EVIDENCE,
                    format!("evidence:{eid}"),
                    None,
                    Some(eid.to_string()),
                ));
            }
            Ok(uow::succeeded(
                result,
                vec![bid("bank_imports", import.import_id)],
                effects,
            ))
        })
    })
    .await
    .map_err(BankingError::from)
}

/// `banking.import.parse` — public command form (the job driver emits
/// this same command internally; callers may also run a parse directly).
pub async fn parse_import(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
    import_id: Uuid,
) -> Result<Execution, BankingError> {
    require_bank_import(ctx)?;
    let env = import_env(
        ctx,
        OP_IMPORT_PARSE,
        idempotency_key,
        import_id,
        job_correlation(ctx, None),
    );
    run_parse(registry, ctx, env).await
}

/// `banking.import.commit` — public command form; same epoch-free rule
/// as parse. Committing writes bank lines only — never a journal.
pub async fn commit_import(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
    import_id: Uuid,
) -> Result<Execution, BankingError> {
    require_bank_import(ctx)?;
    let env = import_env(
        ctx,
        OP_IMPORT_COMMIT,
        idempotency_key,
        import_id,
        job_correlation(ctx, None),
    );
    run_commit(registry, ctx, env).await
}

fn job_correlation(
    ctx: &ResolvedExecutionContext,
    job: Option<&JobRow>,
) -> (Option<String>, Option<String>) {
    match job {
        Some(j) => (j.correlation_id.clone(), j.causation_id.clone()),
        None => (
            ctx.correlation_id().map(str::to_string),
            ctx.causation_id().map(str::to_string),
        ),
    }
}

fn import_env(
    ctx: &ResolvedExecutionContext,
    op: &str,
    idempotency_key: &str,
    import_id: Uuid,
    (correlation_id, causation_id): (Option<String>, Option<String>),
) -> CommandEnvelope {
    CommandEnvelope {
        command_type: op.to_string(),
        contract_version: CONTRACT_VERSION,
        idempotency_key: idempotency_key.to_string(),
        entity_id: ctx.entity_id(),
        book_id: ctx.book_id(),
        target: Some(CommandTarget {
            resource_kind: "bank_import".to_string(),
            resource_id: import_id.to_string(),
            expected_version: None,
        }),
        payload: serde_json::json!({"import_id": import_id.to_string()}),
        source_refs: vec![SourceRef {
            kind: "bank_imports".to_string(),
            id: import_id.to_string(),
            version: None,
        }],
        correlation_id,
        causation_id,
        approval_id: None,
        policy_revision: None,
        claim_id: None,
        posting: None,
    }
}

async fn run_parse(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    env: CommandEnvelope,
) -> Result<Execution, BankingError> {
    let import_id = env
        .target
        .as_ref()
        .and_then(|t| Uuid::parse_str(&t.resource_id).ok())
        .ok_or_else(|| BankingError::dependency("import_target_decode"))?;
    uow::execute(registry, ctx, env, move |tx, inv| {
        Box::pin(async move {
            let (import, parsed, malformed) = imports::parse(tx, &inv, import_id)
                .await
                .map_err(BankingError::into_command)?;
            Ok(uow::succeeded(
                serde_json::json!({
                    "import_id": import_id.to_string(),
                    "status": import.status,
                    "parsed": parsed,
                    "malformed": malformed,
                }),
                vec![bid("bank_imports", import_id)],
                vec![effect(
                    EFFECT_BANK_IMPORT,
                    format!("bank-import:{import_id}"),
                    None,
                    Some(import_id.to_string()),
                )],
            ))
        })
    })
    .await
    .map_err(BankingError::from)
}

async fn run_commit(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    env: CommandEnvelope,
) -> Result<Execution, BankingError> {
    let import_id = env
        .target
        .as_ref()
        .and_then(|t| Uuid::parse_str(&t.resource_id).ok())
        .ok_or_else(|| BankingError::dependency("import_target_decode"))?;
    let execution = uow::execute(registry, ctx, env, move |tx, inv| {
        Box::pin(async move {
            let (import, stats) = commit::commit(tx, &inv, import_id)
                .await
                .map_err(BankingError::into_command)?;
            let CommitStats {
                committed,
                deduplicated,
                ambiguous,
                malformed,
                parsed,
                line_ids,
            } = stats;
            // The bank-import trigger is offered the commit in this same
            // transaction, so the run it queues exists exactly when these lines
            // do. A receipt replay never reaches this closure, and a re-commit
            // lands no new line, so neither queues a second run. A failed offer
            // aborts the commit and retries it rather than dropping the event.
            super::triggers::on_import_committed(tx, &inv.context, import_id, committed).await?;
            Ok(uow::succeeded(
                serde_json::json!({
                    "import_id": import_id.to_string(),
                    "status": import.status,
                    "committed": committed,
                    "deduplicated": deduplicated,
                    "ambiguous": ambiguous,
                    "malformed": malformed,
                    "parsed": parsed,
                }),
                vec![bid("bank_imports", import_id)],
                {
                    let mut effects = vec![effect(
                        EFFECT_BANK_IMPORT,
                        format!("bank-import:{import_id}"),
                        None,
                        Some(import_id.to_string()),
                    )];
                    for id in &line_ids {
                        effects.push(effect(
                            EFFECT_BANK_LINE,
                            format!("bank-line:{id}"),
                            None,
                            Some(id.to_string()),
                        ));
                    }
                    effects
                },
            ))
        })
    })
    .await
    .map_err(BankingError::from)?;
    // Bank rules a person set to auto-apply (spec bank-rules 6.4). Only after a
    // fresh commit that landed lines, outside its transaction: the import stands
    // whatever happens to the entries.
    if let Execution::Committed { receipt, .. } = &execution {
        let landed = receipt
            .result
            .as_ref()
            .and_then(|r| r["committed"].as_i64())
            .unwrap_or(0);
        if landed > 0 {
            super::rules::auto_apply_import(registry, ctx, import_id).await;
        }
    }
    Ok(execution)
}

// ---------------------------------------------------------------------------
// Job driver — the resumable stage→parse→commit pipeline (§12.1).
// ---------------------------------------------------------------------------

/// One pass over the banking lane: claim `banking.import.process` jobs
/// (handler + entity scoped), drive each through `uow::execute` twice —
/// `banking.import.parse` then `banking.import.commit` — each a real
/// command with its own receipt. Per-job failures land on `ImportRun`
/// (Retryable → requeue; anything else → dead-letter by queue rule).
pub async fn run_imports_once(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    spec: &ClaimSpec,
) -> Result<Vec<ImportRun>, BankingError> {
    require_bank_import(ctx)?;
    let target = open_routing_target(registry, ctx.route()).await?;
    let entity_id = ctx.entity_id();
    let claimed = {
        let spec = spec.clone();
        let t = target.clone();
        routing::with_tenant_connection(registry, t, move |tx| {
            Box::pin(async move { claim_scoped(tx, &spec, entity_id).await })
        })
        .await?
    };

    let mut runs = Vec::with_capacity(claimed.len());
    for job in claimed {
        let lease = job.lease(spec.lease_ms);
        match drive_one(registry, &target, ctx, &job, &lease).await {
            Ok(mut run) => {
                run.job_id = job.job_id;
                runs.push(run);
            }
            Err(e) => runs.push(ImportRun {
                job_id: job.job_id,
                succeeded: false,
                outcome_json: None,
                error: Some(e.into()),
            }),
        }
    }
    Ok(runs)
}

async fn drive_one(
    registry: &DbRegistry,
    target: &Target,
    ctx: &ResolvedExecutionContext,
    job: &JobRow,
    lease: &Lease,
) -> Result<ImportRun, BankingError> {
    let import_id = job
        .input
        .get("import_id")
        .and_then(|v| v.as_str())
        .and_then(|s| Uuid::parse_str(s).ok())
        .ok_or_else(|| BankingError::dependency("import_id_missing"))?;

    let (correlation_id, causation_id) = job_correlation(ctx, Some(job));

    // Parse — epoch-free idempotency: a re-claimed import replays the
    // receipt rather than re-parsing.
    let parse_env = import_env(
        ctx,
        OP_IMPORT_PARSE,
        &digest::parse_command_key(&import_id),
        import_id,
        (correlation_id.clone(), causation_id.clone()),
    );
    let parse_exec = match run_parse(registry, ctx, parse_env).await {
        Ok(e) => e,
        Err(e) => {
            return finalize_fail(registry, target, job, lease, e).await;
        }
    };

    // Commit — same epoch-free rule; writes bank lines only.
    let commit_env = import_env(
        ctx,
        OP_IMPORT_COMMIT,
        &digest::commit_command_key(&import_id),
        import_id,
        (correlation_id, causation_id),
    );
    let commit_exec = match run_commit(registry, ctx, commit_env).await {
        Ok(e) => e,
        Err(e) => {
            return finalize_fail(registry, target, job, lease, e).await;
        }
    };

    finalize(registry, target, job, lease, Ok(())).await?;
    let receipt_of = |e: &Execution| match e {
        Execution::Committed { receipt, .. } => receipt.command_id,
        Execution::Replay { receipt, .. } => receipt.command_id,
    };
    Ok(ImportRun {
        job_id: job.job_id,
        succeeded: true,
        outcome_json: Some(serde_json::json!({
            "import_id": import_id.to_string(),
            "parse_command_id": receipt_of(&parse_exec).to_string(),
            "commit_command_id": receipt_of(&commit_exec).to_string(),
        })),
        error: None,
    })
}

async fn finalize_fail(
    registry: &DbRegistry,
    target: &Target,
    job: &JobRow,
    lease: &Lease,
    e: BankingError,
) -> Result<ImportRun, BankingError> {
    let failure = Failure {
        class: if matches!(
            e.code(),
            vocab::RETRYABLE_CONFLICT | vocab::DEPENDENCY_UNAVAILABLE
        ) {
            FailureClass::Retryable
        } else {
            FailureClass::Permanent
        },
        code: e.code().to_string(),
        reason: e.reason().to_string(),
    };
    finalize(registry, target, job, lease, Err(failure)).await?;
    Err(e)
}

/// Fenced finalize — `complete` on success, `fail` on a classified
/// handler error; a lost lease is a no-op (the reclaimer's finalize wins).
async fn finalize(
    registry: &DbRegistry,
    target: &Target,
    job: &JobRow,
    lease: &Lease,
    result: Result<(), Failure>,
) -> Result<(), BankingError> {
    let job_id = job.job_id;
    let lease = lease.clone();
    let t = target.clone();
    routing::with_tenant_connection(registry, t, move |tx| {
        Box::pin(async move {
            let out = match result {
                Ok(()) => {
                    jobs::queue::complete(tx, job_id, &lease, serde_json::json!({"ok": true})).await
                }
                Err(f) => jobs::queue::fail(tx, job_id, &lease, &f).await,
            };
            out.map_err(BankingError::from)
        })
    })
    .await
    .map(|_| ())
}

/// `queue::claim` restricted to this lane's handler + entity — identical
/// lease mechanics (FOR UPDATE SKIP LOCKED, fencing bump, inflight
/// budget) plus `AND handler = $4 AND entity_id = $5` so the lane never
/// steals another queue's rows or another entity's.
async fn claim_scoped(
    tx: &sea_orm::DatabaseTransaction,
    spec: &ClaimSpec,
    entity_id: Uuid,
) -> Result<Vec<JobRow>, jobs::JobsError> {
    // Same bounds as `queue::claim` (re-declared: check_claim is
    // crate-private to the jobs module).
    if spec.worker.is_empty() || spec.worker.len() > jobs::types::MAX_OWNER_LEN {
        return Err(jobs::JobsError::forbidden("worker_bounds"));
    }
    if !(1..=jobs::types::MAX_CLAIM_BATCH).contains(&spec.limit) {
        return Err(jobs::JobsError::forbidden("claim_limit_bounds"));
    }
    if !(0..=jobs::types::MAX_LEASE_MS).contains(&spec.lease_ms) {
        return Err(jobs::JobsError::forbidden("lease_bounds"));
    }
    if spec.max_inflight < 1 || spec.max_inflight > jobs::types::MAX_CLAIM_BATCH {
        return Err(jobs::JobsError::forbidden("max_inflight_bounds"));
    }
    let live = live_leases(tx).await?;
    let budget = (spec.max_inflight - live).clamp(0, spec.limit);
    if budget == 0 {
        return Ok(vec![]);
    }
    let rows = sea_orm::ConnectionTrait::query_all(
        tx,
        super::rowutil::stmt(
            "WITH c AS (\
               SELECT job_id FROM jobs \
               WHERE handler = $4 AND entity_id = $5::uuid \
                 AND ((state = 'QUEUED' AND due_at <= NOW() AND NOT cancel_requested) \
                  OR (state = 'LEASED' AND lease_expiry <= NOW())) \
               ORDER BY due_at, job_id \
               FOR UPDATE SKIP LOCKED LIMIT $1) \
             UPDATE jobs j SET \
               state = 'LEASED', lease_owner = $2, \
               lease_expiry = NOW() + ($3 || 'ms')::interval, \
               fencing = j.fencing + 1, updated_at = NOW() \
             FROM c WHERE j.job_id = c.job_id \
             RETURNING j.job_id::text AS job_id",
            vec![
                budget.into(),
                spec.worker.clone().into(),
                spec.lease_ms.to_string().into(),
                IMPORT_JOB_HANDLER.into(),
                entity_id.to_string().into(),
            ],
        ),
    )
    .await
    .map_err(jobs::JobsError::storage)?;
    let mut out = Vec::with_capacity(rows.len());
    for row in &rows {
        let raw: String = row
            .try_get("", "job_id")
            .map_err(jobs::JobsError::storage)?;
        let id = Uuid::parse_str(&raw).map_err(|_| jobs::JobsError::dependency("job_id_decode"))?;
        out.push(
            jobs::queue::get(tx, id)
                .await?
                .ok_or_else(|| jobs::JobsError::dependency("claimed_job_vanished"))?,
        );
    }
    Ok(out)
}

async fn live_leases(tx: &sea_orm::DatabaseTransaction) -> Result<i64, jobs::JobsError> {
    let row = sea_orm::ConnectionTrait::query_one(
        tx,
        super::rowutil::stmt(
            "SELECT COUNT(*)::text AS n FROM jobs \
             WHERE state = 'LEASED' AND lease_expiry > NOW() AND handler <> $1",
            vec![jobs::queue::AGENT_RUN_HANDLER.into()],
        ),
    )
    .await
    .map_err(jobs::JobsError::storage)?
    .ok_or_else(|| jobs::JobsError::dependency("inflight_count"))?;
    let n: String = row.try_get("", "n").map_err(jobs::JobsError::storage)?;
    n.parse()
        .map_err(|_| jobs::JobsError::dependency("inflight_count_decode"))
}
