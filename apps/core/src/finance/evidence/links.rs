//! `evidence_links` — typed, append-only provenance edges (§9.4).
//!
//! Edge identity is `(evidence_id, link_kind, target_kind, target_id,
//! effect_index)` — re-asserting an edge dedupes onto the existing row.
//! Mutation surface is one transition: `ASSERTED → VERIFIED`, enforced by
//! trigger at the storage layer. Supersession is expressed as a
//! `SUPERSEDES` edge on a new object — the old object is never edited.

use sea_orm::{ConnectionTrait, DatabaseBackend, DatabaseTransaction, Statement};
use uuid::Uuid;

use super::digest;
use super::error::EvidenceError;
use super::objects;
use super::refs;
use super::types::{
    EvidenceLink, LinkEdge, LinkEdgePage, LinkInput, LinkKind, LinkOutcome, LinkPage, LinkStatus,
    TargetKind,
};
use crate::finance::authorization::ResolvedExecutionContext;

pub(crate) const LINK_COLS: &str =
    "link_id, evidence_id, entity_id, link_kind::text AS link_kind, \
    target_kind, target_id, (detail->>'effect_index')::int AS effect_index, \
    status::text AS status, asserted_by_kind, asserted_by_id, verified_by_kind, \
    verified_by_id, verified_at, detail, created_at";

pub(crate) fn link_from(row: &sea_orm::QueryResult) -> Result<EvidenceLink, EvidenceError> {
    Ok(EvidenceLink {
        link_id: row.try_get("", "link_id")?,
        evidence_id: row.try_get("", "evidence_id")?,
        entity_id: row.try_get("", "entity_id")?,
        link_kind: LinkKind::parse(&row.try_get::<String>("", "link_kind")?)?,
        target_kind: TargetKind::parse(&row.try_get::<String>("", "target_kind")?)?,
        target_id: row.try_get("", "target_id")?,
        effect_index: row.try_get("", "effect_index")?,
        status: LinkStatus::parse(&row.try_get::<String>("", "status")?)?,
        asserted_by_kind: row.try_get("", "asserted_by_kind")?,
        asserted_by_id: row.try_get("", "asserted_by_id")?,
        verified_by_kind: row.try_get("", "verified_by_kind")?,
        verified_by_id: row.try_get("", "verified_by_id")?,
        verified_at: row.try_get("", "verified_at")?,
        detail: row.try_get("", "detail")?,
        created_at: row.try_get("", "created_at")?,
    })
}

pub(crate) async fn fetch_by_id(
    tx: &DatabaseTransaction,
    link_id: Uuid,
) -> Result<Option<EvidenceLink>, EvidenceError> {
    let row = tx
        .query_one(Statement::from_sql_and_values(
            DatabaseBackend::Postgres,
            format!("SELECT {LINK_COLS} FROM evidence_links WHERE link_id = $1"),
            [link_id.into()],
        ))
        .await?;
    row.map(|r| link_from(&r)).transpose()
}

/// Assert a typed edge (§9.4). Both ends are scope-checked — the evidence
/// AND the target must resolve inside the caller's scope; a reference that
/// escapes fails closed `RESOURCE_NOT_FOUND` without leaking existence.
///
/// `SUPERSEDES` edges additionally require an `EVIDENCE_OBJECT` target and
/// reject direct/indirect cycles.
pub async fn append(
    tx: &DatabaseTransaction,
    ctx: &ResolvedExecutionContext,
    input: &LinkInput,
) -> Result<LinkOutcome, EvidenceError> {
    let evidence = objects::fetch_in_scope(tx, ctx, input.evidence_id).await?;
    if input.link_kind == LinkKind::Supersedes {
        if input.target_kind != TargetKind::EvidenceObject {
            return Err(EvidenceError::forbidden(
                "supersedes_requires_evidence_target",
            ));
        }
        if input.target_id == input.evidence_id {
            return Err(EvidenceError::forbidden("supersedes_self"));
        }
        // A cycle would let provenance walks loop forever: reject when the
        // target already reaches this evidence through outbound edges.
        if super::provenance::upstream_reaches(tx, input.target_id, input.evidence_id).await? {
            return Err(EvidenceError::forbidden("supersedes_cycle"));
        }
    }
    if input.target_kind == TargetKind::CommandEffect && input.effect_index.is_none() {
        return Err(EvidenceError::forbidden("effect_index_required"));
    }
    refs::assert_target_in_scope(
        tx,
        ctx,
        input.target_kind,
        input.target_id,
        input.effect_index,
    )
    .await?;

    let link_id = digest::link_identity(
        &input.evidence_id,
        input.link_kind.as_str(),
        input.target_kind.as_str(),
        &input.target_id,
        input.effect_index,
    );
    if let Some(existing) = fetch_by_id(tx, link_id).await? {
        return Ok(LinkOutcome {
            link: existing,
            deduplicated: true,
        });
    }

    let (pkind, pid) = objects::principal_tuple(ctx);
    let mut detail = if input.detail.is_null() {
        serde_json::json!({})
    } else {
        input.detail.clone()
    };
    if let Some(idx) = input.effect_index {
        detail["effect_index"] = idx.into();
    }
    tx.execute(Statement::from_sql_and_values(
        DatabaseBackend::Postgres,
        "INSERT INTO evidence_links \
         (link_id, evidence_id, entity_id, link_kind, target_kind, target_id, \
          status, asserted_by_kind, asserted_by_id, detail) \
         VALUES ($1,$2,$3,$4::evidence_link_kind,$5,$6,'ASSERTED',$7,$8,$9)",
        [
            link_id.into(),
            evidence.evidence_id.into(),
            evidence.entity_id.into(),
            input.link_kind.as_str().into(),
            input.target_kind.as_str().into(),
            input.target_id.into(),
            pkind.into(),
            pid.into(),
            detail.into(),
        ],
    ))
    .await
    .map_err(objects::map_unique_violation)?;
    let link = fetch_by_id(tx, link_id)
        .await?
        .ok_or_else(|| EvidenceError::retryable("link_insert_missing"))?;
    Ok(LinkOutcome {
        link,
        deduplicated: false,
    })
}

/// The single permitted edge mutation: `ASSERTED → VERIFIED`. A second
/// verify is `FORBIDDEN` — verification is itself an append-only fact.
pub async fn verify(
    tx: &DatabaseTransaction,
    ctx: &ResolvedExecutionContext,
    link_id: Uuid,
) -> Result<EvidenceLink, EvidenceError> {
    let link = tx
        .query_one(Statement::from_sql_and_values(
            DatabaseBackend::Postgres,
            format!("SELECT {LINK_COLS} FROM evidence_links WHERE link_id = $1 FOR UPDATE"),
            [link_id.into()],
        ))
        .await?
        .map(|r| link_from(&r))
        .transpose()?
        .ok_or_else(|| EvidenceError::not_found("evidence_link", link_id))?;
    if link.entity_id != ctx.entity_id() {
        return Err(EvidenceError::not_found("evidence_link", link_id));
    }
    if link.status == LinkStatus::Verified {
        return Err(EvidenceError::forbidden("link_already_verified"));
    }
    let (pkind, pid) = objects::principal_tuple(ctx);
    tx.execute(Statement::from_sql_and_values(
        DatabaseBackend::Postgres,
        "UPDATE evidence_links SET status = 'VERIFIED', verified_by_kind = $2, \
         verified_by_id = $3, verified_at = NOW() WHERE link_id = $1",
        [link_id.into(), pkind.into(), pid.into()],
    ))
    .await?;
    fetch_by_id(tx, link_id)
        .await?
        .ok_or_else(|| EvidenceError::retryable("link_update_missing"))
}

/// Edges pointing at a target, joined with their evidence — the "what
/// justifies this object" query (§9.7). The target itself is scope-checked
/// first (no oracle), and edges to evidence outside a bound-book caller's
/// book are filtered out. `effect_index` narrows a COMMAND_EFFECT listing
/// to one ordinal; omitted it lists edges to any of the command's effects
/// (the receipt's scope covers them).
pub async fn for_target(
    tx: &DatabaseTransaction,
    ctx: &ResolvedExecutionContext,
    target_kind: TargetKind,
    target_id: Uuid,
    effect_index: Option<i32>,
    cursor: Option<&str>,
    limit: usize,
) -> Result<LinkEdgePage, EvidenceError> {
    // The scope gate for a COMMAND_EFFECT listing is its receipt — the
    // ordinal only narrows which rows come back.
    let scope_kind = if target_kind == TargetKind::CommandEffect {
        TargetKind::CommandReceipt
    } else {
        target_kind
    };
    refs::assert_target_in_scope(tx, ctx, scope_kind, target_id, None).await?;
    let mut sql = format!(
        "SELECT {LINK_COLS} FROM evidence_links l \
         WHERE l.target_kind = $1 AND l.target_id = $2 AND l.entity_id = $3"
    );
    let mut params: Vec<sea_orm::Value> = vec![
        target_kind.as_str().into(),
        target_id.into(),
        ctx.entity_id().into(),
    ];
    let mut n = 3;
    if let Some(idx) = effect_index {
        n += 1;
        sql.push_str(&format!(" AND (l.detail->>'effect_index')::int = ${n}"));
        params.push(idx.into());
    }
    if let Some(book) = ctx.book_id() {
        // Bound-book callers never see edges anchored to another book's
        // evidence — filtered before pagination, same fail-closed rule.
        n += 1;
        sql.push_str(&format!(
            " AND l.evidence_id IN (SELECT evidence_id FROM evidence_objects e \
             WHERE e.book_id IS NULL OR e.book_id = ${n})"
        ));
        params.push(book.into());
    }
    if let Some(raw) = cursor {
        let (at, id) = crate::db::cursor::decode_keyset(raw)
            .map_err(|_| EvidenceError::retryable("malformed_cursor"))?;
        n += 1;
        sql.push_str(&format!(
            " AND (l.created_at, l.link_id) < (${n}, ${})",
            n + 1
        ));
        params.push(at.into());
        params.push(id.into());
        let _ = n;
    }
    sql.push_str(" ORDER BY l.created_at DESC, l.link_id DESC");
    sql.push_str(&format!(" LIMIT {}", limit.saturating_add(1).max(1)));
    let rows = tx
        .query_all(Statement::from_sql_and_values(
            DatabaseBackend::Postgres,
            &sql,
            params,
        ))
        .await?;
    let mut links = Vec::with_capacity(rows.len());
    for row in rows.iter() {
        links.push(link_from(row)?);
    }
    let next_cursor = if links.len() > limit {
        links.truncate(limit);
        links
            .last()
            .map(|l| crate::db::cursor::encode_keyset(l.created_at, &l.link_id))
    } else {
        None
    };
    // Resolve each edge's evidence row (one IN fetch — the FK guarantees it).
    let ids: Vec<Uuid> = links.iter().map(|l| l.evidence_id).collect();
    let mut edges = Vec::with_capacity(links.len());
    if !ids.is_empty() {
        let obj_rows = tx
            .query_all(Statement::from_sql_and_values(
                DatabaseBackend::Postgres,
                format!(
                    "SELECT {} FROM evidence_objects WHERE evidence_id = ANY($1::uuid[])",
                    super::objects::OBJECT_COLS
                ),
                [ids.into()],
            ))
            .await?;
        let mut map = std::collections::HashMap::with_capacity(obj_rows.len());
        for row in obj_rows.iter() {
            let obj = objects::object_from(row)?;
            map.insert(obj.evidence_id, obj);
        }
        for link in links {
            let evidence = map
                .remove(&link.evidence_id)
                .ok_or_else(|| EvidenceError::retryable("link_evidence_missing"))?;
            edges.push(LinkEdge { link, evidence });
        }
    }
    Ok(LinkEdgePage { edges, next_cursor })
}

/// Edges asserted BY an evidence object — its forward provenance
/// (supersedes, derives-from, and what it supports), newest first.
pub async fn for_evidence(
    tx: &DatabaseTransaction,
    ctx: &ResolvedExecutionContext,
    evidence_id: Uuid,
    cursor: Option<&str>,
    limit: usize,
) -> Result<LinkPage, EvidenceError> {
    objects::fetch_in_scope(tx, ctx, evidence_id).await?;
    let mut sql = format!("SELECT {LINK_COLS} FROM evidence_links l WHERE l.evidence_id = $1");
    let mut params: Vec<sea_orm::Value> = vec![evidence_id.into()];
    if let Some(raw) = cursor {
        let (at, id) = crate::db::cursor::decode_keyset(raw)
            .map_err(|_| EvidenceError::retryable("malformed_cursor"))?;
        sql.push_str(" AND (l.created_at, l.link_id) < ($2, $3)");
        params.push(at.into());
        params.push(id.into());
    }
    sql.push_str(" ORDER BY l.created_at DESC, l.link_id DESC");
    sql.push_str(&format!(" LIMIT {}", limit.saturating_add(1).max(1)));
    let rows = tx
        .query_all(Statement::from_sql_and_values(
            DatabaseBackend::Postgres,
            &sql,
            params,
        ))
        .await?;
    let mut links = Vec::with_capacity(rows.len());
    for row in rows.iter() {
        links.push(link_from(row)?);
    }
    let next_cursor = if links.len() > limit {
        links.truncate(limit);
        links
            .last()
            .map(|l| crate::db::cursor::encode_keyset(l.created_at, &l.link_id))
    } else {
        None
    };
    Ok(LinkPage { links, next_cursor })
}
