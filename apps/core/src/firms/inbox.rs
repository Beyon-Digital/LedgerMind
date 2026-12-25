//! One inbox across a firm's clients (requirement 4.5, Property 4): the items
//! that wait for the caller in every client workspace they can open.
//!
//! A firm role opens no books (requirement 3.6), so the inbox is not a firm
//! read of client data. It is the caller's own `workflow/needs_you` in each
//! workspace, read through the caller's own membership there, put together.
//!
//! A workspace contributes when all of these hold at the moment it is read:
//! the firm is ACTIVE-attached to it, the caller is an active member of the
//! firm, the caller may see the client (every client for a PARTNER or MANAGER,
//! the assigned ones for STAFF), and the caller holds an ACTIVE membership in
//! the workspace. The list of workspaces is never trusted for that: each one
//! is checked against the catalog before it is opened, its context is resolved
//! through `finance::authorization` (which checks the membership again), and
//! it is checked once more after the read. A client detached, or a membership
//! ended, while it was being read contributes nothing, and a workspace that
//! cannot be read is left out, never reported as empty.

use std::sync::Arc;

use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine as _};
use sea_orm::ConnectionTrait;
use serde_json::{json, Value};
use uuid::Uuid;

use super::{firm_role, FirmError};
use crate::db::{routing, DbRegistry};
use crate::finance::authorization::{self, Principal, RequestChannel, Selection};
use crate::finance::workflow::needs_you::{self, NeedItem, Page, Position};
use crate::workspaces::sql;

pub const DEFAULT_PAGE: usize = 50;
pub const MAX_PAGE: usize = 100;
/// How many workspaces are read at the same time.
const AT_ONCE: usize = 8;

/// A client workspace the caller's inbox reads.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Workspace {
    pub tenant_id: Uuid,
    pub name: String,
}

/// A position in the inbox, which is ordered newest first, then by workspace,
/// then by the item's key.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Cursor {
    micros: i64,
    tenant_id: Uuid,
    key: String,
}

impl Cursor {
    fn of(tenant_id: Uuid, item: &NeedItem) -> Cursor {
        Cursor {
            micros: item.created_at.timestamp_micros(),
            tenant_id,
            key: item.key.clone(),
        }
    }

    pub fn encode(&self) -> String {
        URL_SAFE_NO_PAD.encode(format!("{}|{}|{}", self.micros, self.tenant_id, self.key))
    }

    /// `None` for anything this module did not write.
    pub fn parse(raw: &str) -> Option<Cursor> {
        let bytes = URL_SAFE_NO_PAD.decode(raw).ok()?;
        let text = String::from_utf8(bytes).ok()?;
        let mut parts = text.splitn(3, '|');
        let micros = parts.next()?.parse().ok()?;
        let tenant_id = parts.next()?.parse().ok()?;
        let key = parts.next()?;
        if key.is_empty() {
            return None;
        }
        Some(Cursor {
            micros,
            tenant_id,
            key: key.to_string(),
        })
    }

    /// Where this position falls in one workspace's own list. Among items
    /// created at the same instant, a workspace sorted after the cursor's has
    /// shown none of them yet and one sorted before it has shown them all.
    fn within(&self, tenant_id: Uuid) -> Position {
        match tenant_id.cmp(&self.tenant_id) {
            std::cmp::Ordering::Equal => Position::at(self.micros, self.key.clone()),
            std::cmp::Ordering::Greater => Position::at(self.micros, ""),
            // Item keys are ASCII, so this sorts after every one of them.
            std::cmp::Ordering::Less => Position::at(self.micros, char::MAX.to_string()),
        }
    }
}

/// The clients of `$1` that `$2` may read items from now; `$3` narrows it to
/// one workspace.
const SCOPE: &str = "\
SELECT c.tenant_id, t.name \
  FROM global_catalog.firm_clients c \
  JOIN global_catalog.firms f ON f.id = c.firm_id AND f.status = 'ACTIVE' \
  JOIN global_catalog.firm_members m \
    ON m.firm_id = c.firm_id AND m.user_id = $2 AND m.status = 'ACTIVE' \
  JOIN global_catalog.tenants t ON t.id = c.tenant_id \
 WHERE c.firm_id = $1 AND c.status = 'ACTIVE' \
   AND (m.firm_role <> 'STAFF' \
        OR EXISTS (SELECT 1 FROM global_catalog.tenant_assignments ta \
                    WHERE ta.tenant_id = c.tenant_id AND ta.user_id = $2 \
                      AND ta.firm_id = c.firm_id)) \
   AND EXISTS (SELECT 1 FROM global_catalog.entity_memberships em \
                 JOIN global_catalog.legal_entity_directory e ON e.entity_id = em.entity_id \
                WHERE e.tenant_id = c.tenant_id AND em.user_id = $2 \
                  AND em.status = 'ACTIVE') \
   AND ($3::uuid IS NULL OR c.tenant_id = $3::uuid) \
 ORDER BY t.name, c.tenant_id";

async fn scope(
    conn: &impl ConnectionTrait,
    firm_id: Uuid,
    viewer: Uuid,
    only: Option<Uuid>,
) -> Result<Vec<Workspace>, FirmError> {
    conn.query_all(sql(SCOPE, vec![firm_id.into(), viewer.into(), only.into()]))
        .await?
        .iter()
        .map(|row| {
            Ok(Workspace {
                tenant_id: row.try_get("", "tenant_id")?,
                name: row.try_get("", "name")?,
            })
        })
        .collect()
}

/// The client workspaces the caller's inbox reads now. `NotFound` for anyone
/// who is not in the firm.
pub async fn workspaces(
    registry: &DbRegistry,
    firm_id: Uuid,
    viewer: Uuid,
) -> Result<Vec<Workspace>, FirmError> {
    firm_role(&registry.catalog, firm_id, viewer).await?;
    scope(&registry.catalog, firm_id, viewer, None).await
}

/// Whether one workspace is in the caller's scope at this moment. `None` when
/// the catalog could not be asked, which is treated as out of scope.
async fn in_scope(
    registry: &DbRegistry,
    firm_id: Uuid,
    viewer: Uuid,
    tenant_id: Uuid,
) -> Option<bool> {
    scope(&registry.catalog, firm_id, viewer, Some(tenant_id))
        .await
        .map(|found| !found.is_empty())
        .ok()
}

/// One workspace's part of the inbox, or `None` when it contributes nothing:
/// it is out of scope before or after the read, the caller's context does not
/// resolve, or it cannot be read.
async fn read_one(
    registry: &Arc<DbRegistry>,
    firm_id: Uuid,
    viewer: Uuid,
    workspace: &Workspace,
    limit: usize,
    after: Option<&Cursor>,
) -> Option<Page> {
    let tenant_id = workspace.tenant_id;
    if !in_scope(registry, firm_id, viewer, tenant_id).await? {
        return None;
    }
    let ctx = authorization::resolve_context(
        registry,
        RequestChannel::Rest,
        Principal::User(viewer),
        tenant_id,
        &Selection::default(),
    )
    .await
    .ok()?;
    let target = authorization::open_routing_target(registry, ctx.route())
        .await
        .ok()?;
    let position = after.map(|cursor| cursor.within(tenant_id));
    let shared = registry.clone();
    let read: Result<Page, FirmError> =
        routing::with_tenant_connection(registry, target, move |tx| {
            Box::pin(async move {
                tx.execute_unprepared("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ, READ ONLY")
                    .await?;
                authorization::verify_execution_binding(tx, &ctx)
                    .await
                    .map_err(|_| FirmError::Forbidden)?;
                needs_you::page(tx, &shared, &ctx, limit, position)
                    .await
                    .map_err(|_| FirmError::Storage)
            })
        })
        .await;
    let page = match read {
        Ok(page) => page,
        Err(refusal) => {
            tracing::warn!(%tenant_id, %refusal, "firm inbox: a client workspace was left out");
            return None;
        }
    };
    // Checked again: a client detached, or a membership ended, while it was
    // being read contributes nothing.
    if !in_scope(registry, firm_id, viewer, tenant_id).await? {
        return None;
    }
    Some(page)
}

/// One page of the inbox over `workspaces`: `{items, next_cursor, count}`.
/// Each item is a `workflow/needs_you` item with the `workspace` it belongs
/// to (`{tenant_id, name}`); `count` is everything that waits in the
/// workspaces that were read.
///
/// `workspaces` only says where to look. Whether the caller may read each one
/// is decided here, against the catalog, when it is read.
pub async fn read(
    registry: &Arc<DbRegistry>,
    firm_id: Uuid,
    viewer: Uuid,
    workspaces: &[Workspace],
    limit: usize,
    after: Option<&Cursor>,
) -> Result<Value, FirmError> {
    let limit = limit.clamp(1, MAX_PAGE);
    // One more than the page from each workspace: the first `limit + 1` items
    // of the whole inbox are among them, which is enough to fill the page and
    // to know whether another follows.
    let mut pages: Vec<Option<Page>> = Vec::with_capacity(workspaces.len());
    for batch in workspaces.chunks(AT_ONCE) {
        let mut reads = Vec::with_capacity(batch.len());
        for workspace in batch {
            reads.push(read_one(
                registry,
                firm_id,
                viewer,
                workspace,
                limit + 1,
                after,
            ));
        }
        pages.extend(futures::future::join_all(reads).await);
    }

    let mut count = 0usize;
    let mut items: Vec<(Cursor, &Workspace, NeedItem)> = Vec::new();
    for (workspace, page) in workspaces.iter().zip(pages) {
        let Some(page) = page else { continue };
        count += page.count;
        items.extend(
            page.items
                .into_iter()
                .map(|item| (Cursor::of(workspace.tenant_id, &item), workspace, item)),
        );
    }
    items.sort_by(|(a, _, _), (b, _, _)| {
        (std::cmp::Reverse(a.micros), a.tenant_id, &a.key).cmp(&(
            std::cmp::Reverse(b.micros),
            b.tenant_id,
            &b.key,
        ))
    });
    let more = items.len() > limit;
    items.truncate(limit);
    let next_cursor = items
        .last()
        .filter(|_| more)
        .map(|(cursor, _, _)| cursor.encode());
    let items = items
        .into_iter()
        .map(|(_, workspace, item)| {
            let mut row = serde_json::to_value(&item).map_err(|_| FirmError::Storage)?;
            row["workspace"] = json!({
                "tenant_id": workspace.tenant_id.to_string(),
                "name": workspace.name,
            });
            Ok(row)
        })
        .collect::<Result<Vec<Value>, FirmError>>()?;
    Ok(json!({ "items": items, "next_cursor": next_cursor, "count": count }))
}

/// `GET /api/v2/firm/firms/{firm}/inbox`: one page of what waits for the
/// caller across the firm's clients they can open.
pub async fn inbox(
    registry: &Arc<DbRegistry>,
    firm_id: Uuid,
    viewer: Uuid,
    limit: usize,
    after: Option<&Cursor>,
) -> Result<Value, FirmError> {
    let workspaces = workspaces(registry, firm_id, viewer).await?;
    read(registry, firm_id, viewer, &workspaces, limit, after).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_cursor_survives_its_own_encoding_and_nothing_else_parses() {
        let cursor = Cursor {
            micros: 1_798_156_800_000_000,
            tenant_id: Uuid::from_u128(7),
            key: "work_item:0b2f8c6a-31d4-4a7e-8f0e-2d9c7a5b4e13".to_string(),
        };
        assert_eq!(Cursor::parse(&cursor.encode()), Some(cursor));
        for bad in [
            "",
            "not base64!",
            &URL_SAFE_NO_PAD.encode("1|2"),
            &URL_SAFE_NO_PAD.encode("x|00000000-0000-0000-0000-000000000007|k"),
            &URL_SAFE_NO_PAD.encode("1|not-a-uuid|k"),
            &URL_SAFE_NO_PAD.encode("1|00000000-0000-0000-0000-000000000007|"),
        ] {
            assert_eq!(Cursor::parse(bad), None, "{bad}");
        }
    }

    #[test]
    fn a_cursor_resumes_each_workspace_where_the_inbox_order_puts_it() {
        let cursor = Cursor {
            micros: 100,
            tenant_id: Uuid::from_u128(5),
            key: "work_item:m".to_string(),
        };
        // The cursor's own workspace resumes after the cursor's item.
        assert_eq!(
            cursor.within(Uuid::from_u128(5)),
            Position::at(100, "work_item:m")
        );
        // A workspace sorted after it has shown nothing created at that
        // instant; one sorted before it has shown everything.
        assert_eq!(cursor.within(Uuid::from_u128(6)), Position::at(100, ""));
        assert_eq!(
            cursor.within(Uuid::from_u128(4)),
            Position::at(100, char::MAX.to_string())
        );
    }
}
