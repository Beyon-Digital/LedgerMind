//! The cross-client inbox (spec `.kiro/specs/accounting-firms/`, task 7,
//! requirement 4.5, Property 4). A child module of `accounting_firms_db.rs`:
//! it uses that file's scratch database and helpers.

use super::*;
use core_lib::firms::inbox;

/// How the caller is on a client workspace.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Access {
    /// No membership at all.
    Nothing,
    /// Put on the client by the firm.
    Assigned,
    /// A membership of their own, not through the firm.
    Direct,
}

/// What happens after the caller's workspaces were listed and before they are
/// read.
#[derive(Debug, Clone, Copy)]
enum Change {
    Nothing,
    /// The client's owner ends the firm's attachment.
    Detach(usize),
    /// The firm takes the caller off the client.
    Unassign(usize),
    /// The caller's own membership in the workspace ends.
    EndDirect(usize),
    /// The caller is removed from the firm.
    LeaveFirm,
}

/// A client workspace with the items that wait in it: `(key, created_at in
/// microseconds)`.
struct Client {
    tenant: Uuid,
    name: &'static str,
    items: Vec<(String, i64)>,
}

/// Minutes after the base instant at which each workspace's items were
/// created. Instants repeat inside a workspace and across workspaces, so the
/// order has to fall back on the workspace and then on the key.
const MINUTES: [&[i64]; 3] = [&[5, 3, 3, 1], &[5, 3, 2], &[4, 3]];

async fn client(world: &World, owner: Uuid, name: &'static str, minutes: &[i64]) -> Client {
    let tenant = world.workspace(owner, name).await;
    let entity = world.context(owner, tenant).await.entity_id();
    let base = chrono::DateTime::parse_from_rfc3339("2026-06-01T00:00:00Z")
        .unwrap()
        .timestamp_micros();
    let mut sql =
        "DELETE FROM approvals; DELETE FROM work_items; DELETE FROM ai_suggestions;".to_string();
    let mut items = Vec::new();
    for minute in minutes {
        let id = Uuid::new_v4();
        sql.push_str(&format!(
            "INSERT INTO work_items (work_item_id, entity_id, item_type, title_key, dedupe_key, \
             status, created_at) VALUES ('{id}', '{entity}', 'test', 'test.look_at_this', \
             '{id}', 'OPEN', TIMESTAMPTZ '2026-06-01 00:00:00+00' + INTERVAL '{minute} minutes');"
        ));
        items.push((format!("work_item:{id}"), base + minute * 60_000_000));
    }
    world.seed(tenant, &sql).await;
    Client {
        tenant,
        name,
        items,
    }
}

/// A membership of the person's own in a workspace, as an accepted invite
/// writes it.
async fn direct(world: &World, person: Uuid, tenant: Uuid) {
    world
        .registry
        .catalog
        .execute_unprepared(&format!(
            "INSERT INTO global_catalog.tenant_assignments (user_id,tenant_id,assigned_role,granted_scopes) \
             VALUES ('{person}','{tenant}','DATA_ENTRY'::global_catalog.user_role,'{{ledger:read}}'); \
             INSERT INTO global_catalog.entity_memberships \
               (entity_id,user_id,role,granted_scopes,tenant_assignment_id) \
             SELECT e.entity_id,'{person}','DATA_ENTRY'::global_catalog.user_role,'{{ledger:read}}',ta.id \
             FROM global_catalog.legal_entity_directory e, global_catalog.tenant_assignments ta \
             WHERE e.tenant_id='{tenant}' AND ta.user_id='{person}' AND ta.tenant_id='{tenant}'"
        ))
        .await
        .expect("direct membership");
}

async fn end_direct(world: &World, person: Uuid, tenant: Uuid) {
    world
        .registry
        .catalog
        .execute_unprepared(&format!(
            "UPDATE global_catalog.entity_memberships m SET status = 'ENDED' \
               FROM global_catalog.legal_entity_directory e \
              WHERE e.entity_id = m.entity_id AND e.tenant_id = '{tenant}' \
                AND m.user_id = '{person}' AND m.firm_id IS NULL; \
             DELETE FROM global_catalog.tenant_assignments \
              WHERE tenant_id = '{tenant}' AND user_id = '{person}' AND firm_id IS NULL"
        ))
        .await
        .expect("end direct membership");
}

/// The inbox the caller must get from the clients at `open`: every item of
/// those workspaces, newest first, then by workspace, then by key.
fn expected(clients: &[Client], open: &[bool]) -> Vec<(Uuid, String)> {
    let mut rows: Vec<(i64, Uuid, &str)> = clients
        .iter()
        .zip(open)
        .filter(|(_, open)| **open)
        .flat_map(|(client, _)| {
            client
                .items
                .iter()
                .map(|(key, at)| (*at, client.tenant, key.as_str()))
        })
        .collect();
    rows.sort_by(|a, b| {
        (std::cmp::Reverse(a.0), a.1, a.2).cmp(&(std::cmp::Reverse(b.0), b.1, b.2))
    });
    rows.into_iter()
        .map(|(_, tenant, key)| (tenant, key.to_string()))
        .collect()
}

/// The `(workspace, key)` of each item of a page, after checking that every
/// item names a workspace by the id and name the catalog has for it.
fn listed(clients: &[Client], page: &Value) -> Result<Vec<(Uuid, String)>, String> {
    page["items"]
        .as_array()
        .ok_or("items is not a list")?
        .iter()
        .map(|item| -> Result<(Uuid, String), String> {
            let tenant: Uuid = item["workspace"]["tenant_id"]
                .as_str()
                .and_then(|t| t.parse().ok())
                .ok_or(format!("an item names no workspace: {item}"))?;
            let client = clients
                .iter()
                .find(|c| c.tenant == tenant)
                .ok_or(format!("an item from an unknown workspace: {item}"))?;
            if item["workspace"]["name"] != client.name {
                return Err(format!("workspace named wrongly: {item}"));
            }
            let key = item["key"].as_str().ok_or("an item has no key")?;
            Ok((tenant, key.to_string()))
        })
        .collect()
}

/// Property 4 (inbox scope): for any firm role, attachments, assignments and
/// direct memberships, and any of them ending after the caller's workspaces
/// were listed, the cross-client inbox returns items only from workspaces
/// where the firm is attached, the caller may see the client and the caller
/// holds an active membership at read time; it returns every such item once,
/// in order, across pages of any size, each naming its workspace.
///
/// Validates: Requirements 3.6, 4.5.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn p4_the_inbox_reads_only_workspaces_the_caller_can_open_now() {
    let Some(world) = World::create().await else {
        return;
    };
    let owner = Uuid::new_v4();
    let mut clients = Vec::new();
    for (name, minutes) in ["Aster Studio", "Birch Books", "Cedar Clinic"]
        .into_iter()
        .zip(MINUTES)
    {
        clients.push(client(&world, owner, name, minutes).await);
    }
    let scratch = world;
    let (world, clients) = (&scratch, &clients);

    let access = || {
        proptest::sample::select(
            &[
                Access::Nothing,
                Access::Assigned,
                Access::Assigned,
                Access::Direct,
            ][..],
        )
    };
    let change = prop_oneof![
        Just(Change::Nothing),
        (0usize..3).prop_map(Change::Detach),
        (0usize..3).prop_map(Change::Unassign),
        (0usize..3).prop_map(Change::EndDirect),
        Just(Change::LeaveFirm),
    ];
    let strategy = (
        proptest::sample::select(firms::FIRM_ROLES),
        proptest::collection::vec(proptest::bool::weighted(0.8), 3),
        proptest::collection::vec(access(), 3),
        change,
        1usize..=5,
    );
    check(
        100,
        strategy,
        |(role, attached, wanted, change, limit)| async move {
            let reg = &world.registry;
            let boss = world.person().await;
            let firm: Uuid = firms::create_firm(reg, boss, ISSUER, "Firm")
                .await
                .map_err(|e| e.to_string())?["id"]
                .as_str()
                .unwrap()
                .parse()
                .unwrap();
            let caller = world.firm_member(firm, role).await;
            let mut attached = attached;
            let mut access = wanted;
            for (i, client) in clients.iter().enumerate() {
                if attached[i] {
                    let link = firms::create_link(reg, firm, boss, LinkKind::Client, None, None)
                        .await
                        .map_err(|e| e.to_string())?;
                    firms::attach_with_link(
                        reg,
                        owner,
                        client.tenant,
                        &link.token,
                        "FINANCE_MANAGER",
                    )
                    .await
                    .map_err(|e| e.to_string())?;
                }
                match access[i] {
                    Access::Assigned if attached[i] => {
                        firms::assign(reg, boss, firm, client.tenant, caller, "DATA_ENTRY")
                            .await
                            .map_err(|e| format!("assign: {e}"))?;
                    }
                    // The firm cannot put a person on a workspace it is not
                    // attached to.
                    Access::Assigned => access[i] = Access::Nothing,
                    Access::Direct => direct(world, caller, client.tenant).await,
                    Access::Nothing => {}
                }
            }
            // A workspace is read when the firm is attached, the caller may see
            // the client, and the caller can open the workspace.
            let open = |attached: &[bool], access: &[Access], in_firm: bool| -> Vec<bool> {
                (0..3)
                    .map(|i| {
                        in_firm
                            && attached[i]
                            && access[i] != Access::Nothing
                            && (role != "STAFF" || access[i] == Access::Assigned)
                    })
                    .collect()
            };

            // Every item once, in order, whatever the page size.
            let before = expected(clients, &open(&attached, &access, true));
            let mut seen = Vec::new();
            let mut cursor: Option<inbox::Cursor> = None;
            loop {
                let page = inbox::inbox(reg, firm, caller, limit, cursor.as_ref())
                    .await
                    .map_err(|e| e.to_string())?;
                let rows = listed(clients, &page)?;
                if rows.len() > limit {
                    return Err(format!("a page of {} over limit {limit}", rows.len()));
                }
                if page["count"] != before.len() {
                    return Err(format!("count {} of {}", page["count"], before.len()));
                }
                seen.extend(rows);
                match page["next_cursor"].as_str() {
                    Some(next) => {
                        cursor = Some(inbox::Cursor::parse(next).ok_or("an unreadable cursor")?)
                    }
                    None => break,
                }
                if seen.len() > before.len() {
                    return Err("the pages never end".into());
                }
            }
            if seen != before {
                return Err(format!("paged {seen:?}, expected {before:?}"));
            }

            // Something ends after the workspaces were listed: the read must
            // go by what holds when it reads, not by the list.
            let stale = inbox::workspaces(reg, firm, caller)
                .await
                .map_err(|e| e.to_string())?;
            let mut in_firm = true;
            match change {
                Change::Detach(i) if attached[i] => {
                    firms::end_client(reg, owner, firm, clients[i].tenant)
                        .await
                        .map_err(|e| e.to_string())?;
                    attached[i] = false;
                    if access[i] == Access::Assigned {
                        access[i] = Access::Nothing;
                    }
                }
                Change::Unassign(i) if access[i] == Access::Assigned => {
                    firms::unassign(reg, boss, firm, clients[i].tenant, caller)
                        .await
                        .map_err(|e| e.to_string())?;
                    access[i] = Access::Nothing;
                }
                Change::EndDirect(i) if access[i] == Access::Direct => {
                    end_direct(world, caller, clients[i].tenant).await;
                    access[i] = Access::Nothing;
                }
                Change::LeaveFirm => {
                    firms::remove_member(reg, firm, boss, caller)
                        .await
                        .map_err(|e| e.to_string())?;
                    in_firm = false;
                }
                _ => {}
            }
            let after = expected(clients, &open(&attached, &access, in_firm));
            let page = inbox::read(reg, firm, caller, &stale, inbox::MAX_PAGE, None)
                .await
                .map_err(|e| e.to_string())?;
            let rows = listed(clients, &page)?;
            if rows != after {
                return Err(format!(
                    "after {change:?} read {rows:?}, expected {after:?}"
                ));
            }
            if page["count"] != after.len() || !page["next_cursor"].is_null() {
                return Err(format!("after {change:?}: {page}"));
            }
            // Out of the firm, the inbox does not exist for them.
            let answered = inbox::inbox(reg, firm, caller, limit, None).await;
            if in_firm != answered.is_ok()
                || (!in_firm && !matches!(answered, Err(WorkspaceError::NotFound)))
            {
                return Err(format!("in the firm {in_firm}, answered {answered:?}"));
            }
            let outsider = world.person().await;
            if !matches!(
                inbox::inbox(reg, firm, outsider, limit, None).await,
                Err(WorkspaceError::NotFound)
            ) {
                return Err("an outsider was answered".into());
            }

            // Leave the workspaces as they began for the next case.
            for client in clients.iter() {
                let _ = firms::end_client(reg, owner, firm, client.tenant).await;
                end_direct(world, caller, client.tenant).await;
            }
            Ok(())
        },
    );
    scratch.finish().await;
}
