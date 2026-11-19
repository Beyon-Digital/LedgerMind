//! Scoped durable memory provenance (§16.2).
//!
//! A memory write is a first-class command (`agent.memory.record`) routed
//! through `uow::execute` — same receipt/effect/audit machinery as every
//! other write. The note lands as an `AGENT_MEMORY` evidence object
//! (Transient retention) whose content is `detail.memory_scope` +
//! `detail.summary`, with `DERIVED_FROM` edges to every declared source and
//! a `SUPERSEDES` edge to the note it replaces.
//!
//! Provenance is the point: a memory note is *evidence the agent asserted*,
//! never a financial fact — `notes_for_scope` flags `authoritative: false`
//! and the resolver keeps memory out of every non-memory fact list, so a
//! conversation summary can never override the ledger's current truth.

use sea_orm::{ConnectionTrait, DatabaseBackend, DatabaseTransaction, Statement};
use serde_json::json;
use uuid::Uuid;

use crate::db::cursor::{decode_keyset, encode_keyset};
use crate::db::DbRegistry;
use crate::finance::authorization::ResolvedExecutionContext;
use crate::finance::commands::digest::sha256_hex;
use crate::finance::commands::envelope::{CommandEnvelope, SourceRef};
use crate::finance::commands::error::CommandError;
use crate::finance::commands::types::{BusinessId, NewEffect, OutcomeKind};
use crate::finance::commands::uow::{self, Execution, Invocation};
use crate::finance::evidence::links;
use crate::finance::evidence::objects;
use crate::finance::evidence::types::{
    EncryptionStatus, LinkInput, LinkKind, OriginChannel, RecordDocumentInput, RetentionClass,
    TargetKind,
};
use crate::render::format_utc_isoformat;

use super::error::GroundingError;
use super::types::{
    citation_of, GroundedFact, MemoryNote, NewMemoryNote, MAX_MEMORY_SOURCES, MAX_PAGE,
    MAX_SCOPE_CHARS, MAX_SUMMARY_CHARS, MEMORY_DOCUMENT_TYPE, OP_MEMORY_FORGET, OP_MEMORY_RECORD,
};

fn valid_scope(scope: &str) -> bool {
    !scope.is_empty()
        && scope.chars().count() <= MAX_SCOPE_CHARS
        && !scope.chars().any(char::is_control)
}

fn valid_summary(summary: &str) -> bool {
    !summary.is_empty() && summary.chars().count() <= MAX_SUMMARY_CHARS
}

fn cite(kind: TargetKind, id: Uuid, effect_index: Option<i32>) -> String {
    citation_of(kind, id, effect_index)
}

/// Current memory notes for one scope — the non-superseded `AGENT_MEMORY`
/// objects in the caller's entity (+ book pin when bound), keyset-paged on
/// `(created_at DESC, evidence_id DESC)`. Superseded notes stop being
/// current but stay readable as evidence — history is never rewritten.
pub async fn notes_for_scope(
    tx: &DatabaseTransaction,
    ctx: &ResolvedExecutionContext,
    scope: &str,
    cursor: Option<&str>,
    limit: usize,
) -> Result<(Vec<MemoryNote>, Option<String>), GroundingError> {
    if !valid_scope(scope) {
        return Err(GroundingError::forbidden("memory_scope_bounds"));
    }
    let limit = limit.clamp(1, MAX_PAGE);
    let mut sql = String::from(
        "SELECT evidence_id::text AS evidence_id, received_at, detail, created_at, \
                redacted_at, row_version \
         FROM evidence_objects o \
         WHERE o.entity_id = $1::uuid AND o.document_type = $2 \
           AND o.detail->>'memory_scope' = $3 \
           AND NOT EXISTS ( \
               SELECT 1 FROM evidence_links sl \
               JOIN evidence_objects src ON src.evidence_id = sl.evidence_id \
               WHERE sl.link_kind = 'SUPERSEDES' AND sl.target_kind = 'EVIDENCE_OBJECT' \
                 AND sl.target_id = o.evidence_id \
                 AND src.document_type = $2 AND src.detail->>'memory_scope' = $3)",
    );
    let mut params: Vec<sea_orm::Value> = vec![
        ctx.entity_id().into(),
        MEMORY_DOCUMENT_TYPE.into(),
        scope.to_string().into(),
    ];
    let mut n = 3;
    if let Some(book) = ctx.book_id() {
        n += 1;
        sql.push_str(&format!(
            " AND (o.book_id IS NULL OR o.book_id = ${n}::uuid)"
        ));
        params.push(book.into());
    }
    if let Some(raw) = cursor {
        let (at, id) =
            decode_keyset(raw).map_err(|_| GroundingError::retryable("malformed_cursor"))?;
        n += 1;
        sql.push_str(&format!(" AND (o.created_at, o.evidence_id) < (${n}, "));
        n += 1;
        sql.push_str(&format!("${n}::uuid)"));
        params.push(at.into());
        params.push(id.into());
    }
    n += 1;
    sql.push_str(&format!(
        " ORDER BY o.created_at DESC, o.evidence_id DESC LIMIT ${n}"
    ));
    params.push((limit as i64 + 1).into());

    let rows = tx
        .query_all(Statement::from_sql_and_values(
            DatabaseBackend::Postgres,
            sql,
            params,
        ))
        .await?;
    let mut notes = Vec::new();
    for row in rows.iter().take(limit) {
        let evidence_id: Uuid = row
            .try_get::<String>("", "evidence_id")?
            .parse()
            .map_err(|_| GroundingError::retryable("memory_row_decode"))?;
        let received_at: chrono::DateTime<chrono::Utc> = row.try_get("", "received_at")?;
        let detail: serde_json::Value = row.try_get("", "detail")?;
        let redacted: bool = row
            .try_get::<Option<chrono::DateTime<chrono::Utc>>>("", "redacted_at")?
            .is_some();
        // Per-note source citations — sources are capped at
        // MAX_MEMORY_SOURCES but a note may also carry a supersedes
        // link, so the page takes cap+1 to keep every citation.
        let links_page =
            links::for_evidence(tx, ctx, evidence_id, None, MAX_MEMORY_SOURCES + 1).await?;
        let mut source_citations = Vec::new();
        let mut supersedes = None;
        for link in links_page.links {
            match link.link_kind {
                LinkKind::DerivedFrom => {
                    source_citations.push(cite(link.target_kind, link.target_id, link.effect_index))
                }
                LinkKind::Supersedes => {
                    supersedes = Some(cite(link.target_kind, link.target_id, link.effect_index));
                }
                _ => {}
            }
        }
        notes.push(MemoryNote {
            evidence_id,
            scope: scope.to_string(),
            // A redacted note exposes nothing stored — the listing
            // withholds its summary the way fact resolution does.
            summary: if redacted {
                None
            } else {
                detail
                    .get("summary")
                    .and_then(|s| s.as_str())
                    .map(str::to_string)
            },
            received_at,
            source_citations,
            supersedes,
            origin: detail
                .pointer("/provenance/origin")
                .and_then(|v| v.as_str())
                .unwrap_or("unknown")
                .to_string(),
            row_version: row.try_get("", "row_version")?,
        });
    }
    let next_cursor = if rows.len() > limit {
        let last = &rows[limit - 1];
        let created_at: chrono::DateTime<chrono::Utc> = last.try_get("", "created_at")?;
        let last_id: Uuid = last
            .try_get::<String>("", "evidence_id")?
            .parse()
            .map_err(|_| GroundingError::retryable("memory_row_decode"))?;
        Some(encode_keyset(created_at, &last_id))
    } else {
        None
    };
    Ok((notes, next_cursor))
}

/// One memory note as a grounding fact — `authoritative: false` always.
pub(crate) fn note_fact(note: &MemoryNote) -> GroundedFact {
    GroundedFact {
        kind: "memory",
        citation: cite(TargetKind::EvidenceObject, note.evidence_id, None),
        source: json!({
            "kind": "evidence_object",
            "id": note.evidence_id.to_string(),
        }),
        as_of: Some(format_utc_isoformat(note.received_at)),
        date: None,
        currency: None,
        version_label: None,
        retrieval_handle: None,
        authoritative: false,
        detail: json!({
            "document_type": MEMORY_DOCUMENT_TYPE,
            "memory_scope": note.scope,
            "summary": note.summary,
            "source_citations": note.source_citations,
            "supersedes": note.supersedes,
        }),
    }
}

/// May `principal` write `scope`? Non-`user:` scopes follow the existing rules;
/// a `user:<uuid>` scope belongs to exactly that person.
pub fn user_scope_allowed(
    scope: &str,
    principal: crate::finance::authorization::Principal,
) -> bool {
    use crate::finance::authorization::Principal;
    let Some(rest) = scope.strip_prefix("user:") else {
        return true;
    };
    match (Uuid::parse_str(rest), principal) {
        (Ok(owner), Principal::User(me)) => owner == me,
        _ => false,
    }
}

/// The caller's own private memory scope.
pub fn own_scope(ctx: &ResolvedExecutionContext) -> Option<String> {
    use crate::finance::authorization::Principal;
    match ctx.principal() {
        Principal::User(id) => Some(format!("user:{id}")),
        Principal::ServicePrincipal(_) => None,
    }
}

/// The caller's own current, non-redacted notes, newest first — what Copilot may
/// read back into a prompt and what the person sees in their settings.
pub async fn own_notes(
    tx: &DatabaseTransaction,
    ctx: &ResolvedExecutionContext,
    limit: usize,
) -> Result<Vec<MemoryNote>, GroundingError> {
    let Some(scope) = own_scope(ctx) else {
        return Ok(Vec::new());
    };
    let (notes, _) = notes_for_scope(tx, ctx, &scope, None, limit.clamp(1, MAX_PAGE)).await?;
    Ok(notes.into_iter().filter(|n| n.summary.is_some()).collect())
}

/// `agent.memory.forget`: a person removes one of their own notes from Copilot.
///
/// Forgetting is redaction: the note stops being readable and stops reaching any
/// prompt, and the redaction is recorded; evidence rows are write-once, so the
/// stored bytes are not erased. Needs no `evidence:manage`: it applies only to a
/// note in the caller's own `user:` scope, and a model can never run it (the
/// gate refuses the operation outright).
pub async fn forget_note(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
    evidence_id: Uuid,
    expected_version: i32,
) -> Result<Execution, CommandError> {
    let Some(scope) = own_scope(ctx) else {
        return Err(CommandError::forbidden("memory_not_yours"));
    };
    let envelope = CommandEnvelope {
        command_type: OP_MEMORY_FORGET.into(),
        contract_version: 1,
        idempotency_key: idempotency_key.to_string(),
        entity_id: ctx.entity_id(),
        book_id: ctx.book_id(),
        target: None,
        payload: json!({
            "evidence_id": evidence_id.to_string(),
            "expected_version": expected_version,
        }),
        source_refs: Vec::new(),
        correlation_id: ctx.correlation_id().map(str::to_string),
        causation_id: ctx.causation_id().map(str::to_string),
        approval_id: None,
        policy_revision: None,
        claim_id: None,
        posting: None,
    };
    uow::execute(registry, ctx, envelope, move |tx, inv: Invocation| {
        let scope = scope.clone();
        Box::pin(async move {
            let object = objects::fetch_in_scope(tx, &inv.context, evidence_id)
                .await
                .map_err(CommandError::from)?;
            let mine = object.document_type == MEMORY_DOCUMENT_TYPE
                && object.detail.get("memory_scope").and_then(|v| v.as_str())
                    == Some(scope.as_str());
            if !mine {
                // Another person's note is indistinguishable from a missing one.
                return Err(CommandError::forbidden("memory_not_yours"));
            }
            let redacted = crate::finance::evidence::lifecycle::redact(
                tx,
                &inv.context,
                &crate::finance::evidence::types::RedactInput {
                    evidence_id,
                    reason: "forgotten by owner".to_string(),
                    expected_version,
                },
            )
            .await
            .map_err(CommandError::from)?;
            Ok(uow::succeeded(
                json!({
                    "evidence_id": redacted.evidence_id.to_string(),
                    "row_version": redacted.row_version,
                }),
                vec![BusinessId {
                    kind: "evidence_object".into(),
                    id: redacted.evidence_id.to_string(),
                }],
                vec![NewEffect {
                    effect_kind: "evidence_object".into(),
                    effect_key: format!(
                        "memory-forget:{}:{}",
                        redacted.evidence_id, redacted.row_version
                    ),
                    target_book_id: redacted.book_id,
                    target: None,
                    request_digest: None,
                    outcome: OutcomeKind::Succeeded,
                    result_ref: Some(redacted.evidence_id.to_string()),
                }],
            ))
        })
    })
    .await
}

/// Record one memory note as an `agent.memory.record` command. The handler
/// writes the AGENT_MEMORY object plus DERIVED_FROM edges to every declared
/// source (scope-checked — an out-of-scope source fails the whole command)
/// and the optional SUPERSEDES edge, atomically with the receipt.
pub async fn record_note(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
    input: NewMemoryNote,
) -> Result<Execution, CommandError> {
    if !valid_scope(&input.scope) {
        return Err(CommandError::forbidden("memory_scope_bounds"));
    }
    if !valid_summary(&input.summary) {
        return Err(CommandError::forbidden("memory_summary_bounds"));
    }
    // A `user:<id>` scope is private to that person: only they may write it, and
    // a service principal may not write one at all.
    if !user_scope_allowed(&input.scope, ctx.principal()) {
        return Err(CommandError::forbidden("memory_scope_not_owned"));
    }
    if input.sources.len() > MAX_MEMORY_SOURCES {
        return Err(CommandError::forbidden("memory_sources_bound"));
    }
    for src in &input.sources {
        if src.target_kind == TargetKind::CommandEffect && src.effect_index.is_none() {
            return Err(CommandError::forbidden("effect_index_required"));
        }
    }

    let checksum = sha256_hex(&format!(
        "{MEMORY_DOCUMENT_TYPE}\u{0}{}\u{0}{}",
        input.scope, input.summary
    ));
    let envelope = CommandEnvelope {
        command_type: OP_MEMORY_RECORD.into(),
        contract_version: 1,
        idempotency_key: idempotency_key.to_string(),
        entity_id: ctx.entity_id(),
        book_id: ctx.book_id(),
        target: None,
        payload: json!({
            "memory_scope": input.scope,
            "summary_sha256": checksum,
            "sources": input.sources.len(),
            "supersedes": input.supersedes.map(|u| u.to_string()),
        }),
        source_refs: input
            .sources
            .iter()
            .map(|s| SourceRef {
                kind: s.target_kind.as_str().to_string(),
                id: s.target_id.to_string(),
                version: None,
            })
            .collect(),
        correlation_id: ctx.correlation_id().map(str::to_string),
        causation_id: ctx.causation_id().map(str::to_string),
        approval_id: None,
        policy_revision: None,
        claim_id: None,
        posting: None,
    };

    let sources = input.sources.clone();
    let supersedes = input.supersedes;
    let scope = input.scope.clone();
    let summary_len = input.summary.chars().count();
    // Who wrote it: a note recorded through the AI channel is the model's; any
    // other channel is a person. Decided server-side from the resolved context,
    // never from the payload.
    let origin = if ctx.channel().as_str() == "MCP" {
        "model"
    } else {
        "person"
    };
    let detail = json!({
        "memory_scope": input.scope,
        "summary": input.summary,
        "provenance": {"origin": origin},
    });
    let received_at = input.received_at;
    let checksum_input = checksum.clone();

    uow::execute(registry, ctx, envelope, move |tx, inv: Invocation| {
        let sources = sources.clone();
        let detail = detail.clone();
        let checksum = checksum_input.clone();
        let scope_key = format!("notes/{scope}");
        Box::pin(async move {
            let ctx = &inv.context;
            let out = objects::record(
                tx,
                ctx,
                &RecordDocumentInput {
                    document_type: MEMORY_DOCUMENT_TYPE.to_string(),
                    origin_channel: OriginChannel::Async,
                    received_at,
                    retention_class: RetentionClass::Transient,
                    book_id: ctx.book_id(),
                    source_media_object_id: None,
                    source_bucket: "agent-memory".into(),
                    source_object_key: scope_key,
                    checksum_sha256: checksum,
                    encryption_status: EncryptionStatus::Unencrypted,
                    detail: detail.clone(),
                    size_bytes: Some(summary_len as i64),
                    version_media_object_id: None,
                },
            )
            .await?;
            // The same text was saved before and has since been forgotten: that
            // identity is redacted for good, so say so rather than report a save
            // that never becomes current.
            if out.deduplicated && out.object.redacted_at.is_some() {
                return Err(CommandError::forbidden("memory_note_was_forgotten"));
            }
            let evidence_id = out.object.evidence_id;
            let mut link_ids = Vec::new();
            for src in &sources {
                let linked = links::append(
                    tx,
                    ctx,
                    &LinkInput {
                        evidence_id,
                        link_kind: LinkKind::DerivedFrom,
                        target_kind: src.target_kind,
                        target_id: src.target_id,
                        effect_index: src.effect_index,
                        detail: json!({"role": "source"}),
                    },
                )
                .await?;
                link_ids.push(linked.link.link_id);
            }
            if let Some(prior) = supersedes {
                // The note being replaced must be a live memory note in the same
                // entity AND the same scope as this one (which, for a `user:`
                // scope, is the caller's own). Otherwise one member could hide
                // another's notes.
                let target = tx
                    .query_one(Statement::from_sql_and_values(
                        DatabaseBackend::Postgres,
                        "SELECT document_type, detail->>'memory_scope' AS scope, redacted_at \
                         FROM evidence_objects WHERE evidence_id = $1::uuid AND entity_id = $2::uuid",
                        [prior.to_string().into(), ctx.entity_id().to_string().into()],
                    ))
                    .await
                    .map_err(CommandError::from)?;
                let owned = target.is_some_and(|r| {
                    r.try_get::<String>("", "document_type").ok().as_deref()
                        == Some(MEMORY_DOCUMENT_TYPE)
                        && r.try_get::<Option<String>>("", "scope").ok().flatten().as_deref()
                            == Some(scope.as_str())
                        && r.try_get::<Option<chrono::DateTime<chrono::Utc>>>("", "redacted_at")
                            .ok()
                            .flatten()
                            .is_none()
                });
                if !owned {
                    return Err(CommandError::forbidden("memory_supersedes_not_owned"));
                }
                let linked = links::append(
                    tx,
                    ctx,
                    &LinkInput {
                        evidence_id,
                        link_kind: LinkKind::Supersedes,
                        target_kind: TargetKind::EvidenceObject,
                        target_id: prior,
                        effect_index: None,
                        detail: json!({}),
                    },
                )
                .await?;
                link_ids.push(linked.link.link_id);
            }

            let mut effects = vec![NewEffect {
                effect_kind: "evidence_object".into(),
                effect_key: format!("memory-note:{evidence_id}"),
                target_book_id: ctx.book_id(),
                target: None,
                request_digest: None,
                outcome: OutcomeKind::Succeeded,
                result_ref: Some(evidence_id.to_string()),
            }];
            for link_id in &link_ids {
                effects.push(NewEffect {
                    effect_kind: "evidence_link".into(),
                    effect_key: format!("memory-link:{link_id}"),
                    target_book_id: ctx.book_id(),
                    target: None,
                    request_digest: None,
                    outcome: OutcomeKind::Succeeded,
                    result_ref: Some(link_id.to_string()),
                });
            }
            Ok(uow::succeeded(
                json!({
                    "evidence_id": evidence_id.to_string(),
                    "version_id": out.version.version_id.to_string(),
                    "deduplicated": out.deduplicated,
                    "memory_scope": scope,
                    "sources": sources.len(),
                    "superseded": supersedes.is_some(),
                }),
                vec![BusinessId {
                    kind: "evidence_object".into(),
                    id: evidence_id.to_string(),
                }],
                effects,
            ))
        })
    })
    .await
}
