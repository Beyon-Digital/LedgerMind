//! Roles a workspace's owner defines: a name and a set of the existing
//! capabilities. `finance::authorization::resolve` reads the set with every
//! request, so a change applies to the next one.

use sea_orm::{ConnectionTrait, DatabaseTransaction, QueryResult, TransactionTrait};
use serde_json::{json, Value};
use uuid::Uuid;

use super::{choose_capabilities, clean_name, clean_note};
use crate::db::DbRegistry;
use crate::finance::authorization::roles::{
    capabilities_for, scopes_for, ALL_CAPABILITIES, EXTRA_SCOPES, OWNER_ONLY,
};
use crate::firms;
use crate::workspaces::members::{audit, default_scopes, INVITABLE_ROLES};
use crate::workspaces::{sql, WorkspaceError};

const MAX_ROLES: i64 = 50;

/// An active role the workspace defined.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CustomRole {
    pub id: Uuid,
    pub name: String,
    pub description: Option<String>,
    pub capabilities: Vec<String>,
    pub extra_scopes: Vec<String>,
    pub version: i32,
}

impl CustomRole {
    /// The scopes a membership with this role is granted.
    pub fn scopes(&self) -> Vec<String> {
        let mut scopes = scopes_for(&self.capabilities);
        for extra in &self.extra_scopes {
            if !scopes.contains(extra) {
                scopes.push(extra.clone());
            }
        }
        scopes
    }

    pub fn json(&self) -> Value {
        json!({
            "id": self.id.to_string(),
            "name": self.name,
            "description": self.description,
            "capabilities": self.capabilities,
            "extra_scopes": self.extra_scopes,
            "version": self.version,
        })
    }
}

const COLUMNS: &str = "id, name, description, capabilities, extra_scopes, version";

fn role(row: &QueryResult) -> Result<CustomRole, sea_orm::DbErr> {
    Ok(CustomRole {
        id: row.try_get("", "id")?,
        name: row.try_get("", "name")?,
        description: row.try_get("", "description")?,
        capabilities: row.try_get("", "capabilities")?,
        extra_scopes: row.try_get("", "extra_scopes")?,
        version: row.try_get("", "version")?,
    })
}

async fn locked(
    tx: &DatabaseTransaction,
    tenant_id: Uuid,
    id: Uuid,
    lock: &'static str,
) -> Result<CustomRole, WorkspaceError> {
    let row = tx
        .query_one(sql(
            &format!(
                "SELECT {COLUMNS} FROM global_catalog.workspace_roles \
                 WHERE id = $1 AND tenant_id = $2 AND status = 'ACTIVE' {lock}"
            ),
            vec![id.into(), tenant_id.into()],
        ))
        .await?
        .ok_or(WorkspaceError::NotFound)?;
    Ok(role(&row)?)
}

/// The role, held still until the caller's transaction ends.
pub(crate) async fn shared(
    tx: &DatabaseTransaction,
    tenant_id: Uuid,
    id: Uuid,
) -> Result<CustomRole, WorkspaceError> {
    locked(tx, tenant_id, id, "FOR SHARE").await
}

/// The workspace's active roles, by name.
pub(crate) async fn active(
    conn: &impl ConnectionTrait,
    tenant_id: Uuid,
) -> Result<Vec<CustomRole>, WorkspaceError> {
    let rows = conn
        .query_all(sql(
            &format!(
                "SELECT {COLUMNS} FROM global_catalog.workspace_roles \
                 WHERE tenant_id = $1 AND status = 'ACTIVE' ORDER BY lower(name), id"
            ),
            vec![tenant_id.into()],
        ))
        .await?;
    Ok(rows.iter().map(role).collect::<Result<_, _>>()?)
}

/// What an owner sends to define or change a role. The whole role is replaced.
#[derive(Debug, Clone, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RoleInput {
    pub name: String,
    #[serde(default)]
    pub description: Option<String>,
    pub capabilities: Vec<String>,
    #[serde(default)]
    pub extra_scopes: Vec<String>,
}

/// Who is acting, and what they hold.
pub struct Owner<'a> {
    pub id: Uuid,
    pub capabilities: &'a [String],
}

fn checked(input: &RoleInput, owner: &Owner<'_>) -> Result<RoleInput, WorkspaceError> {
    let name = clean_name(&input.name, 60)?;
    if INVITABLE_ROLES
        .iter()
        .any(|r| r.eq_ignore_ascii_case(&name))
    {
        return Err(WorkspaceError::Invalid(
            "that is the name of a built-in role",
        ));
    }
    if input
        .extra_scopes
        .iter()
        .any(|s| !EXTRA_SCOPES.contains(&s.as_str()))
    {
        return Err(WorkspaceError::Invalid("unknown extra scope"));
    }
    Ok(RoleInput {
        name,
        description: clean_note(input.description.as_deref())?,
        capabilities: choose_capabilities(&input.capabilities, owner.capabilities, OWNER_ONLY)?,
        extra_scopes: EXTRA_SCOPES
            .iter()
            .filter(|s| input.extra_scopes.iter().any(|e| e == *s))
            .map(|s| s.to_string())
            .collect(),
    })
}

async fn name_free(
    tx: &DatabaseTransaction,
    tenant_id: Uuid,
    name: &str,
    except: Option<Uuid>,
) -> Result<(), WorkspaceError> {
    let taken = tx
        .query_one(sql(
            "SELECT 1 AS one FROM global_catalog.workspace_roles \
             WHERE tenant_id = $1 AND status = 'ACTIVE' AND lower(name) = lower($2) \
               AND ($3::uuid IS NULL OR id <> $3::uuid)",
            vec![tenant_id.into(), name.into(), except.into()],
        ))
        .await?;
    match taken {
        Some(_) => Err(WorkspaceError::Conflict("a role with this name exists")),
        None => Ok(()),
    }
}

/// Everything the roles screen needs: the built-in roles, the workspace's own
/// with how many people hold each, and what may be chosen.
pub async fn list(registry: &DbRegistry, tenant_id: Uuid) -> Result<Value, WorkspaceError> {
    let custom = active(&registry.catalog, tenant_id).await?;
    let counts = registry
        .catalog
        .query_all(sql(
            "SELECT m.custom_role_id AS id, count(*)::bigint AS n \
             FROM global_catalog.entity_memberships m \
             JOIN global_catalog.workspace_roles r ON r.id = m.custom_role_id \
             WHERE r.tenant_id = $1 AND m.status = 'ACTIVE' GROUP BY m.custom_role_id",
            vec![tenant_id.into()],
        ))
        .await?;
    let mut held = std::collections::HashMap::new();
    for row in &counts {
        held.insert(row.try_get::<Uuid>("", "id")?, row.try_get::<i64>("", "n")?);
    }
    let custom: Vec<Value> = custom
        .iter()
        .map(|role| {
            let mut view = role.json();
            view["people"] = json!(held.get(&role.id).copied().unwrap_or(0));
            view
        })
        .collect();
    let built_in: Vec<Value> = INVITABLE_ROLES
        .iter()
        .map(|role| {
            json!({ "role": role, "capabilities": capabilities_for(role, &default_scopes(role)) })
        })
        .collect();
    let choices: Vec<&str> = ALL_CAPABILITIES
        .iter()
        .copied()
        .filter(|cap| !OWNER_ONLY.contains(cap))
        .collect();
    Ok(json!({
        "built_in": built_in,
        "custom": custom,
        "capabilities": choices,
        "extra_scopes": EXTRA_SCOPES,
    }))
}

pub async fn create(
    registry: &DbRegistry,
    tenant_id: Uuid,
    owner: &Owner<'_>,
    input: &RoleInput,
) -> Result<CustomRole, WorkspaceError> {
    let input = checked(input, owner)?;
    let tx = registry.catalog.begin().await?;
    // One at a time per workspace, so the count and the name hold.
    tx.query_one(sql(
        "SELECT 1 AS one FROM global_catalog.tenants WHERE id = $1 FOR NO KEY UPDATE",
        vec![tenant_id.into()],
    ))
    .await?
    .ok_or(WorkspaceError::NotFound)?;
    if i64::try_from(active(&tx, tenant_id).await?.len()).unwrap_or(i64::MAX) >= MAX_ROLES {
        return Err(WorkspaceError::Conflict("a workspace can have 50 roles"));
    }
    name_free(&tx, tenant_id, &input.name, None).await?;
    let id = Uuid::new_v4();
    tx.execute(sql(
        "INSERT INTO global_catalog.workspace_roles \
         (id, tenant_id, name, description, capabilities, extra_scopes, created_by) \
         VALUES ($1, $2, $3, $4, $5, $6, $7)",
        vec![
            id.into(),
            tenant_id.into(),
            input.name.clone().into(),
            input.description.clone().into(),
            input.capabilities.clone().into(),
            input.extra_scopes.clone().into(),
            owner.id.into(),
        ],
    ))
    .await?;
    let made = shared(&tx, tenant_id, id).await?;
    audit(
        &tx,
        tenant_id,
        Some(owner.id),
        None,
        "ROLE_CREATED",
        json!({ "role": made.json() }),
    )
    .await?;
    tx.commit().await?;
    Ok(made)
}

/// Replace a role. Everybody who holds it gets the new set in the same
/// transaction, and claims made under the old one end.
pub async fn update(
    registry: &DbRegistry,
    tenant_id: Uuid,
    owner: &Owner<'_>,
    id: Uuid,
    expected_version: i32,
    input: &RoleInput,
) -> Result<(CustomRole, u64), WorkspaceError> {
    let input = checked(input, owner)?;
    let tx = registry.catalog.begin().await?;
    firms::hold_ceilings(&tx, tenant_id).await?;
    let before = locked(&tx, tenant_id, id, "FOR UPDATE").await?;
    if before.version != expected_version {
        return Err(WorkspaceError::Conflict(
            "the role changed; reload and retry",
        ));
    }
    name_free(&tx, tenant_id, &input.name, Some(id)).await?;
    firms::ensure_role_fits_ceilings(&tx, tenant_id, id, &input.capabilities, &input.extra_scopes)
        .await?;
    tx.execute(sql(
        "UPDATE global_catalog.workspace_roles \
            SET name = $2, description = $3, capabilities = $4, extra_scopes = $5, \
                version = version + 1, updated_at = NOW() WHERE id = $1",
        vec![
            id.into(),
            input.name.clone().into(),
            input.description.clone().into(),
            input.capabilities.clone().into(),
            input.extra_scopes.clone().into(),
        ],
    ))
    .await?;
    let after = locked(&tx, tenant_id, id, "FOR UPDATE").await?;
    let scopes = after.scopes();
    let people = tx
        .execute(sql(
            "UPDATE global_catalog.entity_memberships \
                SET granted_scopes = $2, authorization_version = authorization_version + 1, \
                    version = version + 1, updated_at = NOW() \
              WHERE custom_role_id = $1 AND status = 'ACTIVE'",
            vec![id.into(), scopes.clone().into()],
        ))
        .await?
        .rows_affected();
    tx.execute(sql(
        "UPDATE global_catalog.tenant_assignments ta SET granted_scopes = $2 \
          WHERE ta.id IN (SELECT m.tenant_assignment_id FROM global_catalog.entity_memberships m \
                           WHERE m.custom_role_id = $1 AND m.status = 'ACTIVE')",
        vec![id.into(), scopes.into()],
    ))
    .await?;
    audit(
        &tx,
        tenant_id,
        Some(owner.id),
        None,
        "ROLE_CHANGED",
        json!({ "from": before.json(), "to": after.json(), "people": people }),
    )
    .await?;
    tx.commit().await?;
    Ok((after, people))
}

/// Archive a role nobody holds and no open invitation offers.
pub async fn archive(
    registry: &DbRegistry,
    tenant_id: Uuid,
    owner: &Owner<'_>,
    id: Uuid,
    expected_version: i32,
) -> Result<(), WorkspaceError> {
    let tx = registry.catalog.begin().await?;
    let before = locked(&tx, tenant_id, id, "FOR UPDATE").await?;
    if before.version != expected_version {
        return Err(WorkspaceError::Conflict(
            "the role changed; reload and retry",
        ));
    }
    let used = tx
        .query_one(sql(
            "SELECT EXISTS (SELECT 1 FROM global_catalog.entity_memberships \
                             WHERE custom_role_id = $1 AND status = 'ACTIVE') AS people, \
                    EXISTS (SELECT 1 FROM global_catalog.workspace_invite_links \
                             WHERE custom_role_id = $1 AND accepted_at IS NULL \
                               AND revoked_at IS NULL AND expires_at > NOW()) AS links",
            vec![id.into()],
        ))
        .await?
        .ok_or(WorkspaceError::Storage)?;
    if used.try_get::<bool>("", "people")? {
        return Err(WorkspaceError::Conflict(
            "somebody holds this role; change their role first",
        ));
    }
    if used.try_get::<bool>("", "links")? {
        return Err(WorkspaceError::Conflict(
            "an open invitation offers this role; withdraw it first",
        ));
    }
    tx.execute(sql(
        "UPDATE global_catalog.workspace_roles \
            SET status = 'ARCHIVED', version = version + 1, updated_at = NOW() WHERE id = $1",
        vec![id.into()],
    ))
    .await?;
    audit(
        &tx,
        tenant_id,
        Some(owner.id),
        None,
        "ROLE_ARCHIVED",
        json!({ "role": before.json() }),
    )
    .await?;
    tx.commit().await?;
    Ok(())
}
