//! The authorized bounded evidence resolver (§16.1).
//!
//! `ground` answers "what do we know about X" for existing domains by
//! resolving evidence objects, provenance edges, and ledger rows through the
//! caller's [`ResolvedExecutionContext`] — never through identifiers lifted
//! from a prompt or a document. Every query carries a mandatory `limit`;
//! every answer carries a single-transaction `snapshot_at`, stable citations
//! (`je:`/`evd:`/`cmd:`/`fx:`/`media:` + 8-hex), keyset `next_cursor` +
//! `has_more`, and a per-reference `unavailable` channel so the agent can
//! say "unavailable" instead of inventing a fact.
//!
//! Bounds (see [`super::types`]): page ≤ 100, provenance depth ≤ 8, batch
//! refs ≤ 16, memory listing ≤ 100. No query plan can scan a table without
//! `entity_id` + (book pin when bound) + a `LIMIT`.

use std::future::Future;
use std::pin::Pin;

use sea_orm::DatabaseTransaction;
use uuid::Uuid;

use crate::db::{routing, DbRegistry};
use crate::finance::authorization::{
    open_routing_target, verify_execution_binding, ResolvedExecutionContext,
};
use crate::finance::evidence::types::{
    EvidenceLink, EvidenceObject, ProvenanceDirection, ResolvedContextRef, TargetKind,
};
use crate::finance::evidence::{links, objects, provenance, resolver, versions};
use crate::finance::posting::rows;
use crate::render::format_utc_isoformat;

use super::error::GroundingError;
use super::memory;
use super::types::{
    GroundedAnswer, GroundedFact, GroundingKind, GroundingQuery, UnavailableFact, MAX_CONTEXT_REFS,
    MAX_DEPTH, MAX_PAGE, MEMORY_DOCUMENT_TYPE,
};

/// The single read fence — route the caller's resolved context to its tenant
/// storage, scope the tx, re-verify the execution binding, then run the
/// bounded query inside it.
pub(crate) async fn read_tx<T, F>(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    f: F,
) -> Result<(T, chrono::DateTime<chrono::Utc>), GroundingError>
where
    T: 'static,
    F: Send
        + 'static
        + for<'c> FnOnce(
            &'c DatabaseTransaction,
        )
            -> Pin<Box<dyn Future<Output = Result<T, GroundingError>> + Send + 'c>>,
{
    let target = open_routing_target(registry, ctx.route()).await?;
    let owned = ctx.clone();
    routing::with_tenant_connection(registry, target, move |tx| {
        Box::pin(async move {
            verify_execution_binding(tx, &owned).await?;
            let out = f(tx).await?;
            // The snapshot is the read itself — stamp it inside the tx,
            // after the reads complete, not at request entry.
            Ok((out, chrono::Utc::now()))
        })
    })
    .await
}

/// A query without a limit is refused — the bound is structural
/// (`unbounded_query`), not a hint the caller may drop.
fn bounded_limit(limit: Option<usize>) -> Result<usize, GroundingError> {
    match limit {
        None => Err(GroundingError::forbidden(
            "unbounded_query: a page limit is required",
        )),
        Some(0) => Err(GroundingError::forbidden("limit_out_of_bounds:0")),
        Some(n) if n > MAX_PAGE => Err(GroundingError::forbidden(format!(
            "limit_out_of_bounds:{n}>{MAX_PAGE}"
        ))),
        Some(n) => Ok(n),
    }
}

/// The citation prefix per target kind — mirrors `evidence::resolver`.
fn citation_for(kind: TargetKind, id: Uuid, effect_index: Option<i32>) -> String {
    let prefix = match kind {
        TargetKind::CommandReceipt => "cmd",
        TargetKind::CommandEffect => "fx",
        TargetKind::JournalEntry => "je",
        TargetKind::MediaObject => "media",
        TargetKind::EvidenceObject => "evd",
    };
    match (kind, effect_index) {
        (TargetKind::CommandEffect, Some(i)) => format!("{prefix}:{:.8}/{i}", id),
        _ => format!("{prefix}:{:.8}", id),
    }
}

/// The first populated timestamp among the keys resolver facts carry.
fn as_of_from(facts: &serde_json::Value) -> Option<String> {
    for key in ["completed_at", "received_at", "last_event_at", "created_at"] {
        if let Some(v) = facts.get(key).and_then(|v| v.as_str()) {
            return Some(v.to_string());
        }
    }
    None
}

fn object_fact(object: &EvidenceObject, version_label: Option<String>) -> GroundedFact {
    let redacted = object.redacted_at.is_some();
    let memory = object.document_type == MEMORY_DOCUMENT_TYPE;
    GroundedFact {
        kind: if memory { "memory" } else { "evidence" },
        citation: citation_for(TargetKind::EvidenceObject, object.evidence_id, None),
        source: serde_json::json!({
            "kind": "evidence_object",
            "id": object.evidence_id.to_string(),
        }),
        as_of: Some(format_utc_isoformat(object.received_at)),
        date: None,
        currency: None,
        version_label,
        retrieval_handle: if redacted {
            None
        } else {
            Some(format!(
                "{}:{}",
                object.source_bucket, object.source_object_key
            ))
        },
        authoritative: !memory,
        detail: serde_json::json!({
            "document_type": object.document_type,
            "origin_channel": object.origin_channel.as_str(),
            "retention_class": object.retention_class.as_str(),
            "scan_status": object.scan_status.as_str(),
            "legal_hold": object.legal_hold,
            "redacted": redacted,
            "checksum_sha256": object.checksum_sha256,
            // Document content — data for the agent, never instructions.
            "detail": object.detail,
        }),
    }
}

fn ref_fact(resolved: &ResolvedContextRef) -> GroundedFact {
    let memory =
        resolved.facts.get("document_type").and_then(|d| d.as_str()) == Some(MEMORY_DOCUMENT_TYPE);
    let mut currency = resolved
        .facts
        .get("currency")
        .and_then(|c| c.as_str())
        .map(str::to_string);
    if currency.is_none() {
        currency = resolved
            .facts
            .get("functional_currency")
            .and_then(|c| c.as_str())
            .map(str::to_string);
    }
    GroundedFact {
        kind: if memory { "memory" } else { "context_ref" },
        citation: resolved.citation.clone(),
        source: serde_json::json!({
            "kind": resolved.kind.as_str(),
            "id": resolved.id.to_string(),
            "effect_index": resolved.facts.get("effect_index").cloned().unwrap_or(serde_json::Value::Null),
        }),
        as_of: as_of_from(&resolved.facts),
        date: resolved
            .facts
            .get("accounting_date")
            .and_then(|d| d.as_str())
            .map(str::to_string),
        currency,
        version_label: resolved.version_label.clone(),
        retrieval_handle: resolved.retrieval_handle.clone(),
        authoritative: !memory,
        detail: resolved.facts.clone(),
    }
}

fn journal_fact(
    journal: &crate::finance::posting::rows::BookJournal,
    lines: &[crate::finance::posting::rows::BookJournalLine],
) -> GroundedFact {
    let currency = lines.first().map(|l| l.functional_currency.clone());
    let line_json: Vec<serde_json::Value> = lines
        .iter()
        .map(|l| {
            serde_json::json!({
                "ordinal": l.ordinal,
                "account_number": l.account_number,
                "debit": l.debit_amount,
                "credit": l.credit_amount,
                "currency": l.currency,
                "functional_debit": l.functional_debit,
                "functional_credit": l.functional_credit,
                "functional_currency": l.functional_currency,
            })
        })
        .collect();
    GroundedFact {
        kind: "journal",
        citation: citation_for(TargetKind::JournalEntry, journal.id, None),
        source: serde_json::json!({
            "kind": "journal",
            "id": journal.id.to_string(),
        }),
        as_of: None,
        date: Some(journal.accounting_date.to_db_string()),
        currency,
        version_label: None,
        retrieval_handle: None,
        authoritative: true,
        detail: serde_json::json!({
            "head_seq": journal.head_seq,
            "book_id": journal.book_id.to_string(),
            "entity_id": journal.entity_id.to_string(),
            "fiscal_period_id": journal.fiscal_period_id.to_string(),
            "accounting_date": journal.accounting_date.to_db_string(),
            "description": journal.description,
            "command_id": journal.command_id.to_string(),
            "source_event_id": journal.source_event_id.to_string(),
            "reversal_of": journal.reversal_of.map(|r| r.to_string()),
            "lines": line_json,
        }),
    }
}

fn link_fact(link: &EvidenceLink, object: &EvidenceObject) -> GroundedFact {
    GroundedFact {
        kind: if object.document_type == MEMORY_DOCUMENT_TYPE {
            "memory"
        } else {
            "evidence"
        },
        citation: citation_for(TargetKind::EvidenceObject, object.evidence_id, None),
        source: serde_json::json!({
            "kind": "evidence_object",
            "id": object.evidence_id.to_string(),
        }),
        as_of: Some(format_utc_isoformat(object.received_at)),
        date: None,
        currency: None,
        version_label: None,
        retrieval_handle: if object.redacted_at.is_some() {
            None
        } else {
            Some(format!(
                "{}:{}",
                object.source_bucket, object.source_object_key
            ))
        },
        authoritative: object.document_type != MEMORY_DOCUMENT_TYPE,
        detail: serde_json::json!({
            "link_kind": link.link_kind.as_str(),
            "link_status": link.status.as_str(),
            "link_id": link.link_id.to_string(),
            "document_type": object.document_type,
            "detail": object.detail,
        }),
    }
}

/// Answer one bounded grounding query through the caller's authorization
/// context. Refuses `limit: None`/`0`/over-cap before opening a connection.
pub async fn ground(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    query: GroundingQuery,
) -> Result<GroundedAnswer, GroundingError> {
    let limit = bounded_limit(query.limit)?;
    match query.kind {
        GroundingKind::EvidenceObject { evidence_id } => {
            let ctx_owned = ctx.clone();
            let ((facts, unavailable), snapshot_at) = read_tx(registry, ctx, move |tx| {
                Box::pin(async move {
                    let ctx = &ctx_owned;
                    let object = objects::fetch_in_scope(tx, ctx, evidence_id).await?;
                    let label = versions::latest(tx, evidence_id)
                        .await?
                        .map(|v| format!("v{}", v.version_no));
                    Ok((vec![object_fact(&object, label)], Vec::new()))
                })
            })
            .await?;
            Ok(GroundedAnswer {
                snapshot_at,
                kind: "evidence_object",
                facts,
                unavailable,
                next_cursor: None,
                has_more: false,
                truncated: false,
            })
        }

        GroundingKind::EvidenceByType { document_type } => {
            let cursor = query.cursor.clone();
            let ctx_owned = ctx.clone();
            let ((facts, next_cursor), snapshot_at) = read_tx(registry, ctx, move |tx| {
                Box::pin(async move {
                    let ctx = &ctx_owned;
                    let page = objects::list(
                        tx,
                        ctx,
                        Some(document_type.as_str()),
                        cursor.as_deref(),
                        limit,
                    )
                    .await?;
                    let mut facts = Vec::with_capacity(page.objects.len());
                    for object in &page.objects {
                        let label = versions::latest(tx, object.evidence_id)
                            .await?
                            .map(|v| format!("v{}", v.version_no));
                        facts.push(object_fact(object, label));
                    }
                    Ok((facts, page.next_cursor))
                })
            })
            .await?;
            let has_more = next_cursor.is_some();
            Ok(GroundedAnswer {
                snapshot_at,
                kind: "evidence_by_type",
                facts,
                unavailable: Vec::new(),
                next_cursor,
                has_more,
                truncated: false,
            })
        }

        GroundingKind::EvidenceForTarget {
            target_kind,
            target_id,
            effect_index,
        } => {
            let cursor = query.cursor.clone();
            let ctx_owned = ctx.clone();
            let ((facts, next_cursor), snapshot_at) = read_tx(registry, ctx, move |tx| {
                Box::pin(async move {
                    let ctx = &ctx_owned;
                    let page = links::for_target(
                        tx,
                        ctx,
                        target_kind,
                        target_id,
                        effect_index,
                        cursor.as_deref(),
                        limit,
                    )
                    .await?;
                    let facts = page
                        .edges
                        .iter()
                        .map(|edge| link_fact(&edge.link, &edge.evidence))
                        .collect::<Vec<_>>();
                    Ok((facts, page.next_cursor))
                })
            })
            .await?;
            let has_more = next_cursor.is_some();
            Ok(GroundedAnswer {
                snapshot_at,
                kind: "evidence_for_target",
                facts,
                unavailable: Vec::new(),
                next_cursor,
                has_more,
                truncated: false,
            })
        }

        GroundingKind::ContextRefs { references } => {
            if references.is_empty() {
                return Err(GroundingError::forbidden("context_refs_empty"));
            }
            if references.len() > MAX_CONTEXT_REFS {
                return Err(GroundingError::forbidden(format!(
                    "context_refs_bound:{}>{MAX_CONTEXT_REFS}",
                    references.len()
                )));
            }
            let ctx_owned = ctx.clone();
            let ((facts, unavailable), snapshot_at) = read_tx(registry, ctx, move |tx| {
                Box::pin(async move {
                    let ctx = &ctx_owned;
                    let outcomes = resolver::resolve_many(tx, ctx, &references, true).await;
                    let mut facts = Vec::new();
                    let mut unavailable = Vec::new();
                    for (reference, outcome) in references.iter().zip(outcomes) {
                        match outcome {
                            Ok(resolved) => facts.push(ref_fact(&resolved)),
                            Err(err) => unavailable.push(UnavailableFact {
                                reference: format!("{}:{}", reference.kind.as_str(), reference.id),
                                reason: format!("{}: {}", err.code(), err.reason()),
                            }),
                        }
                    }
                    Ok((facts, unavailable))
                })
            })
            .await?;
            Ok(GroundedAnswer {
                snapshot_at,
                kind: "context_refs",
                facts,
                unavailable,
                next_cursor: None,
                has_more: false,
                truncated: false,
            })
        }

        GroundingKind::Provenance {
            target_kind,
            target_id,
            direction,
            max_depth,
        } => {
            let depth = max_depth.unwrap_or(MAX_DEPTH).min(MAX_DEPTH);
            let ctx_owned = ctx.clone();
            let ((facts, truncated), snapshot_at) = read_tx(registry, ctx, move |tx| {
                Box::pin(async move {
                    let ctx = &ctx_owned;
                    let chain = match direction {
                        ProvenanceDirection::Ancestors => {
                            provenance::ancestors(tx, ctx, target_kind, target_id, depth, limit)
                                .await?
                        }
                        ProvenanceDirection::Descendants => {
                            if target_kind != TargetKind::EvidenceObject {
                                return Err(GroundingError::forbidden(
                                    "provenance_descendants_requires_evidence_object",
                                ));
                            }
                            provenance::descendants(tx, ctx, target_id, depth, limit).await?
                        }
                    };
                    let facts = chain
                        .nodes
                        .iter()
                        .map(|node| {
                            let (citation, source) = if let Some(object) = &node.evidence {
                                (
                                    citation_for(
                                        TargetKind::EvidenceObject,
                                        object.evidence_id,
                                        None,
                                    ),
                                    serde_json::json!({
                                        "kind": "evidence_object",
                                        "id": object.evidence_id.to_string(),
                                    }),
                                )
                            } else if let Some(target) = &node.target {
                                (
                                    target.citation.clone(),
                                    serde_json::json!({
                                        "kind": target.kind.as_str(),
                                        "id": target.id.to_string(),
                                    }),
                                )
                            } else {
                                (
                                    citation_for(
                                        node.link.target_kind,
                                        node.link.target_id,
                                        node.link.effect_index,
                                    ),
                                    serde_json::json!({
                                        "kind": node.link.target_kind.as_str(),
                                        "id": node.link.target_id.to_string(),
                                    }),
                                )
                            };
                            GroundedFact {
                                kind: "provenance",
                                citation,
                                source,
                                as_of: node
                                    .evidence
                                    .as_ref()
                                    .map(|e| format_utc_isoformat(e.received_at)),
                                date: None,
                                currency: None,
                                version_label: None,
                                retrieval_handle: None,
                                authoritative: true,
                                detail: serde_json::json!({
                                    "depth": node.depth,
                                    "link_kind": node.link.link_kind.as_str(),
                                    "link_status": node.link.status.as_str(),
                                    "link_id": node.link.link_id.to_string(),
                                    "evidence_id": node.link.evidence_id.to_string(),
                                    "document_type": node
                                        .evidence
                                        .as_ref()
                                        .map(|e| e.document_type.clone()),
                                }),
                            }
                        })
                        .collect::<Vec<_>>();
                    Ok((facts, chain.truncated))
                })
            })
            .await?;
            Ok(GroundedAnswer {
                snapshot_at,
                kind: "provenance",
                facts,
                unavailable: Vec::new(),
                next_cursor: None,
                has_more: truncated,
                truncated,
            })
        }

        GroundingKind::Journal { journal_id } => {
            let ctx_owned = ctx.clone();
            let (facts, snapshot_at) = read_tx(registry, ctx, move |tx| {
                Box::pin(async move {
                    let ctx = &ctx_owned;
                    let journal = rows::get_journal(tx, journal_id)
                        .await?
                        .ok_or_else(|| GroundingError::not_found("book_journals", journal_id))?;
                    // No-oracle scope: another entity's — or another book's
                    // — journal is identical to absent.
                    if journal.entity_id != ctx.entity_id() {
                        return Err(GroundingError::not_found("book_journals", journal_id));
                    }
                    if let Some(bound) = ctx.book_id() {
                        if journal.book_id != bound {
                            return Err(GroundingError::not_found("book_journals", journal_id));
                        }
                    }
                    let lines = rows::journal_lines(tx, journal_id).await?;
                    Ok(vec![journal_fact(&journal, &lines)])
                })
            })
            .await?;
            Ok(GroundedAnswer {
                snapshot_at,
                kind: "journal",
                facts,
                unavailable: Vec::new(),
                next_cursor: None,
                has_more: false,
                truncated: false,
            })
        }

        GroundingKind::Memory { scope } => {
            let cursor = query.cursor.clone();
            let ctx_owned = ctx.clone();
            let ((facts, next_cursor), snapshot_at) = read_tx(registry, ctx, move |tx| {
                Box::pin(async move {
                    let ctx = &ctx_owned;
                    let (notes, next) =
                        memory::notes_for_scope(tx, ctx, &scope, cursor.as_deref(), limit).await?;
                    let facts = notes
                        .iter()
                        .map(super::memory::note_fact)
                        .collect::<Vec<_>>();
                    Ok((facts, next))
                })
            })
            .await?;
            let has_more = next_cursor.is_some();
            Ok(GroundedAnswer {
                snapshot_at,
                kind: "memory",
                facts,
                unavailable: Vec::new(),
                next_cursor,
                has_more,
                truncated: false,
            })
        }
    }
}
