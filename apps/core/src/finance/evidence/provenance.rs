//! Provenance traversal (§9.7) — bounded BFS over the typed edges.
//!
//! The link graph is bipartite: evidence objects assert edges toward
//! finance targets (receipts, journal rows, media, other evidence).
//! `ancestors(node)` and `descendants(evidence)` run the same walk — from a
//! root node, collect every edge whose target is in the frontier (revealing
//! the evidence that asserted it), and every edge out of each frontier
//! evidence object (revealing its targets). The difference is only the
//! root: ancestors roots at any target, descendants at an evidence object.
//!
//! Both walks are scope-gated at every hop (an out-of-scope hop ends that
//! branch, it never errors the walk) and depth/count-capped.

use std::collections::{HashSet, VecDeque};

use sea_orm::{ConnectionTrait, DatabaseBackend, DatabaseTransaction, Statement};
use uuid::Uuid;

use super::error::EvidenceError;
use super::links;
use super::objects;
use super::refs;
use super::types::{EvidenceLink, LinkKind, ProvenanceChain, ProvenanceNode, TargetKind};
use crate::finance::authorization::ResolvedExecutionContext;

/// Hard traversal caps — a runaway graph can never wedge the caller.
pub const MAX_DEPTH: u32 = 8;
pub const MAX_NODES: usize = 200;

async fn links_pointing_at(
    tx: &DatabaseTransaction,
    ctx: &ResolvedExecutionContext,
    kind: TargetKind,
    id: Uuid,
) -> Result<Vec<EvidenceLink>, EvidenceError> {
    let rows = tx
        .query_all(Statement::from_sql_and_values(
            DatabaseBackend::Postgres,
            format!(
                "SELECT {} FROM evidence_links \
                 WHERE target_kind = $1 AND target_id = $2 AND entity_id = $3 \
                 ORDER BY created_at ASC",
                links::LINK_COLS
            ),
            [kind.as_str().into(), id.into(), ctx.entity_id().into()],
        ))
        .await?;
    rows.iter().map(links::link_from).collect()
}

async fn links_from(
    tx: &DatabaseTransaction,
    evidence_id: Uuid,
    kinds: Option<&[LinkKind]>,
) -> Result<Vec<EvidenceLink>, EvidenceError> {
    let filter = match kinds {
        Some(_ks) => " AND link_kind::text = ANY($2::varchar[])".to_string(),
        None => String::new(),
    };
    let sql = format!(
        "SELECT {} FROM evidence_links WHERE evidence_id = $1{} \
         ORDER BY created_at ASC",
        links::LINK_COLS,
        filter
    );
    let params: Vec<sea_orm::Value> = match kinds {
        Some(ks) => vec![
            evidence_id.into(),
            ks.iter().map(|k| k.as_str().to_string()).collect::<Vec<_>>().into(),
        ],
        None => vec![evidence_id.into()],
    };
    let rows = tx
        .query_all(Statement::from_sql_and_values(
            DatabaseBackend::Postgres,
            &sql,
            params,
        ))
        .await?;
    rows.iter().map(links::link_from).collect()
}

/// Would `start`'s outbound evidence edges reach `sought`? Used to refuse
/// SUPERSEDES cycles before insertion. Bounded — a graph deeper than the
/// cap still answers safely (treated as reachable ⇒ rejected).
pub(crate) async fn upstream_reaches(
    tx: &DatabaseTransaction,
    start: Uuid,
    sought: Uuid,
) -> Result<bool, EvidenceError> {
    let mut frontier = VecDeque::from([start]);
    let mut seen = HashSet::from([start]);
    let mut hops = 0usize;
    let kinds = [LinkKind::Supersedes, LinkKind::DerivedFrom];
    while let Some(current) = frontier.pop_front() {
        if current == sought {
            return Ok(true);
        }
        hops += 1;
        if hops > MAX_NODES * MAX_DEPTH as usize {
            return Ok(true); // fail closed — treat unbounded graphs as cyclic
        }
        for link in links_from(tx, current, Some(&kinds)).await? {
            if link.target_kind != TargetKind::EvidenceObject {
                continue;
            }
            if link.target_id == sought {
                return Ok(true);
            }
            if seen.insert(link.target_id) {
                frontier.push_back(link.target_id);
            }
        }
    }
    Ok(false)
}

/// A frontier node — either an evidence object or a non-evidence target.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum Node {
    Evidence(Uuid),
    Target(TargetKind, Uuid),
}

/// The generic provenance BFS. From `root`, at each frontier node:
/// - every edge pointing AT the node reveals its source evidence;
/// - every edge OUT of a frontier evidence node reveals its target
///   (evidence targets recurse, foreign targets resolve to context refs).
///
/// An edge is emitted once (the first hop that discovers it), evidence
/// nodes expand once, and out-of-scope hops end the branch quietly.
async fn walk(
    tx: &DatabaseTransaction,
    ctx: &ResolvedExecutionContext,
    root: Node,
    max_depth: u32,
    limit: usize,
) -> Result<ProvenanceChain, EvidenceError> {
    let max_depth = max_depth.clamp(1, MAX_DEPTH);
    let limit = limit.clamp(1, MAX_NODES);
    let mut nodes: Vec<ProvenanceNode> = Vec::new();
    let mut truncated = false;
    let mut frontier: VecDeque<(Node, u32)> = VecDeque::from([(root, 0)]);
    let mut expanded: HashSet<Node> = HashSet::new();
    let mut seen_links: HashSet<Uuid> = HashSet::new();

    'bfs: while let Some((node, d)) = frontier.pop_front() {
        let depth = d + 1;
        // Inbound edges — evidence asserting something about this node.
        let (kind, id) = match node {
            Node::Evidence(i) => (TargetKind::EvidenceObject, i),
            Node::Target(k, i) => (k, i),
        };
        for link in links_pointing_at(tx, ctx, kind, id).await? {
            if !seen_links.insert(link.link_id) {
                continue;
            }
            let evidence = match objects::fetch_in_scope(tx, ctx, link.evidence_id).await {
                Ok(o) => o,
                Err(_) => continue, // out-of-scope hop ends this branch quietly
            };
            nodes.push(ProvenanceNode {
                depth,
                link: link.clone(),
                evidence: Some(evidence),
                target: None,
            });
            if nodes.len() >= limit {
                truncated = true;
                break 'bfs;
            }
            if depth < max_depth && expanded.insert(Node::Evidence(link.evidence_id)) {
                frontier.push_back((Node::Evidence(link.evidence_id), depth));
            }
        }

        // Outbound edges — only evidence nodes assert them.
        if let Node::Evidence(i) = node {
            for link in links_from(tx, i, None).await? {
                if !seen_links.insert(link.link_id) {
                    continue;
                }
                if link.target_kind == TargetKind::EvidenceObject {
                    let upstream =
                        match objects::fetch_in_scope(tx, ctx, link.target_id).await {
                            Ok(o) => o,
                            Err(_) => continue,
                        };
                    nodes.push(ProvenanceNode {
                        depth,
                        link: link.clone(),
                        evidence: Some(upstream),
                        target: None,
                    });
                    if nodes.len() >= limit {
                        truncated = true;
                        break 'bfs;
                    }
                    if depth < max_depth && expanded.insert(Node::Evidence(link.target_id)) {
                        frontier.push_back((Node::Evidence(link.target_id), depth));
                    }
                } else {
                    let resolved = super::resolver::resolve(
                        tx,
                        ctx,
                        &super::resolver::ContextRef {
                            kind: link.target_kind,
                            id: link.target_id,
                            effect_index: link.effect_index,
                            version_locator: None,
                        },
                        false,
                    )
                    .await;
                    let target = match resolved {
                        Ok(r) => r,
                        Err(_) => continue, // out-of-scope branch ends quietly
                    };
                    nodes.push(ProvenanceNode {
                        depth,
                        link: link.clone(),
                        evidence: None,
                        target: Some(target),
                    });
                    if nodes.len() >= limit {
                        truncated = true;
                        break 'bfs;
                    }
                    if depth < max_depth
                        && expanded.insert(Node::Target(link.target_kind, link.target_id))
                    {
                        frontier.push_back((
                            Node::Target(link.target_kind, link.target_id),
                            depth,
                        ));
                    }
                }
            }
        }
    }
    if !frontier.is_empty() && (truncated || nodes.len() >= limit) {
        truncated = true;
    }
    Ok(ProvenanceChain { nodes, truncated })
}

/// The provenance chain behind `node` — "what justifies this" (§9.7).
/// Nodes come back BFS-ordered by depth; each carries the edge traversed
/// and the evidence it revealed.
pub async fn ancestors(
    tx: &DatabaseTransaction,
    ctx: &ResolvedExecutionContext,
    kind: TargetKind,
    id: Uuid,
    max_depth: u32,
    limit: usize,
) -> Result<ProvenanceChain, EvidenceError> {
    // Scope-gate the root the same as any reference.
    refs::assert_target_in_scope(tx, ctx, kind, id, None).await?;
    walk(tx, ctx, Node::Target(kind, id), max_depth, limit).await
}

/// Downstream impact of one evidence object — edges pointing at it (newer
/// evidence superseding/deriving from it) plus what its own edges flow
/// into. Non-evidence targets resolve into context refs.
pub async fn descendants(
    tx: &DatabaseTransaction,
    ctx: &ResolvedExecutionContext,
    evidence_id: Uuid,
    max_depth: u32,
    limit: usize,
) -> Result<ProvenanceChain, EvidenceError> {
    objects::fetch_in_scope(tx, ctx, evidence_id).await?;
    walk(tx, ctx, Node::Evidence(evidence_id), max_depth, limit).await
}
