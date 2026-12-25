//! Team access (usable-core decision 3): copy-link invitations, member list,
//! role changes and removal.
//!
//! LedgerMind never learns an invitee's email (the auth service owns accounts),
//! so an invitation is a bearer LINK: whoever signs in and presents the token
//! once, before it expires, joins with the role and scopes the owner chose. Only
//! a SHA-256 of the token is stored.
//!
//! Every mutation is one catalog transaction that also appends a
//! `membership_audit` row. Guards the underlying identity library lacks:
//! * a grantor cannot grant a scope they do not hold, or any scope outside
//!   [`OWNER_SCOPES`]; `SYSTEM_ADMIN` is never grantable here;
//! * the last active `COMPANY_OWNER` cannot be demoted or removed;
//! * a membership is only touched through the entity the caller resolved
//!   (never a bare membership id from another workspace);
//! * accepting also writes the `entity_memberships` row, which the finance v2
//!   resolver requires (`tenant_assignments` alone is not enough), and revives
//!   a previously ended membership instead of silently leaving it ended.

use aes_gcm::aead::{rand_core::RngCore, OsRng};
use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine as _};
use sea_orm::{ConnectionTrait, TransactionTrait};
use serde_json::{json, Value};
use uuid::Uuid;

use super::{
    bind_profile, member_status, sql, token_hash, Workspace, WorkspaceError, OWNER_SCOPES,
};
use crate::db::DbRegistry;
use crate::finance::authorization::roles::BASE_OF_CHOSEN;
use crate::finance::identity::{self, directory, EntityStatus};

/// Roles an owner may hand out. `SYSTEM_ADMIN` is a platform role.
pub const INVITABLE_ROLES: &[&str] = &[
    "COMPANY_OWNER",
    "FINANCE_MANAGER",
    "DATA_ENTRY",
    "EXTERNAL_AUDITOR",
    "CA_PARTNER",
];
const DEFAULT_TTL_HOURS: i64 = 72;
const MAX_TTL_HOURS: i64 = 168;
const MAX_OPEN_LINKS: i64 = 20;
const MAX_NOTE_CHARS: usize = 200;
const TOKEN_PREFIX: &str = "lmi_";

/// Scopes a role gets when the owner does not choose. Least privilege that
/// still lets the role's capabilities work (a capability needs its scope).
pub fn default_scopes(role: &str) -> Vec<String> {
    let list: &[&str] = match role {
        "COMPANY_OWNER" => OWNER_SCOPES,
        "FINANCE_MANAGER" => &[
            "ledger:read",
            "ledger:write",
            "tax:read",
            "tax:write",
            "media:read",
            "media:write",
            "copilot:write",
            "invoice:approve",
            "workspace:read",
        ],
        "DATA_ENTRY" => &[
            "ledger:read",
            "ledger:write",
            "media:read",
            "media:write",
            "workspace:read",
        ],
        // An accountant drafts invoices and bills (`ledger:write`) and saves
        // tax drafts (`tax:write`); without them the role's own capabilities
        // are filtered out and it can only read.
        "CA_PARTNER" => &[
            "ledger:read",
            "ledger:write",
            "tax:read",
            "tax:write",
            "media:read",
            "media:write",
            "workspace:read",
        ],
        _ => &["ledger:read", "tax:read", "media:read", "workspace:read"],
    };
    list.iter().map(|s| s.to_string()).collect()
}

fn check_role(role: &str) -> Result<(), WorkspaceError> {
    if INVITABLE_ROLES.contains(&role) {
        Ok(())
    } else {
        Err(WorkspaceError::Invalid("unknown or ungrantable role"))
    }
}

/// Choose scopes: the owner's list, else the role default. Every scope must be
/// a known one the grantor holds themselves.
fn resolve_scopes(
    role: &str,
    requested: Option<Vec<String>>,
    actor_scopes: &[String],
) -> Result<Vec<String>, WorkspaceError> {
    let scopes = match requested {
        Some(list) if !list.is_empty() => list,
        _ => default_scopes(role),
    };
    let mut out: Vec<String> = Vec::new();
    for scope in scopes {
        if !OWNER_SCOPES.contains(&scope.as_str()) {
            return Err(WorkspaceError::Invalid("unknown scope"));
        }
        if !actor_scopes.iter().any(|s| s == &scope) {
            return Err(WorkspaceError::Forbidden);
        }
        if !out.contains(&scope) {
            out.push(scope);
        }
    }
    Ok(out)
}

/// What an owner hands out: a built-in role, or one the workspace defined.
#[derive(Debug, Clone)]
pub enum Access {
    BuiltIn {
        role: String,
        /// `None`: the role's own defaults.
        scopes: Option<Vec<String>>,
    },
    Custom(Uuid),
}

/// The three columns an [`Access`] is stored as, and what the log calls it.
pub(crate) struct Grant {
    pub role: String,
    pub scopes: Vec<String>,
    pub custom_role_id: Option<Uuid>,
    pub name: String,
    /// What a custom role gives and the scopes it adds; empty for a built-in one.
    pub capabilities: Vec<String>,
    pub extra_scopes: Vec<String>,
}

impl Access {
    /// Judge it in the transaction that will store it. A custom role is locked
    /// against change until that transaction ends.
    pub(crate) async fn grant(
        &self,
        tx: &sea_orm::DatabaseTransaction,
        tenant_id: Uuid,
        actor_scopes: &[String],
    ) -> Result<Grant, WorkspaceError> {
        match self {
            Access::BuiltIn { role, scopes } => {
                check_role(role)?;
                Ok(Grant {
                    scopes: resolve_scopes(role, scopes.clone(), actor_scopes)?,
                    role: role.clone(),
                    custom_role_id: None,
                    name: role.clone(),
                    capabilities: Vec::new(),
                    extra_scopes: Vec::new(),
                })
            }
            Access::Custom(id) => {
                let role = crate::enterprise::roles::shared(tx, tenant_id, *id).await?;
                let scopes = resolve_scopes(BASE_OF_CHOSEN, Some(role.scopes()), actor_scopes)?;
                Ok(Grant {
                    role: BASE_OF_CHOSEN.to_string(),
                    scopes,
                    custom_role_id: Some(role.id),
                    name: role.name,
                    capabilities: role.capabilities,
                    extra_scopes: role.extra_scopes,
                })
            }
        }
    }
}

pub(crate) async fn audit(
    tx: &sea_orm::DatabaseTransaction,
    tenant_id: Uuid,
    actor: Option<Uuid>,
    subject: Option<Uuid>,
    action: &str,
    detail: Value,
) -> Result<(), WorkspaceError> {
    tx.execute(sql(
        "INSERT INTO global_catalog.membership_audit \
         (tenant_id, actor_user_id, subject_user_id, action, detail) \
         VALUES ($1, $2, $3, $4, $5::jsonb)",
        vec![
            tenant_id.into(),
            actor.into(),
            subject.into(),
            action.into(),
            detail.to_string().into(),
        ],
    ))
    .await?;
    Ok(())
}

pub(crate) async fn rows_json(
    conn: &impl ConnectionTrait,
    query: &str,
    values: Vec<sea_orm::Value>,
) -> Result<Vec<Value>, WorkspaceError> {
    let wrapped = format!("SELECT to_jsonb(t)::text AS j FROM ({query}) t");
    let rows = conn.query_all(sql(&wrapped, values)).await?;
    rows.iter()
        .map(|r| {
            let text: String = r.try_get("", "j")?;
            serde_json::from_str(&text).map_err(|_| WorkspaceError::Storage)
        })
        .collect()
}

// ---------------------------------------------------------------------------
// invite links
// ---------------------------------------------------------------------------

/// A freshly created link. `token` is shown once and never stored.
pub struct CreatedLink {
    pub link: Value,
    pub token: String,
}

#[allow(clippy::too_many_arguments)]
pub async fn create_link(
    registry: &DbRegistry,
    tenant_id: Uuid,
    actor: Uuid,
    actor_scopes: &[String],
    role: &str,
    scopes: Option<Vec<String>>,
    note: Option<String>,
    ttl_hours: Option<i64>,
) -> Result<CreatedLink, WorkspaceError> {
    let access = Access::BuiltIn {
        role: role.to_string(),
        scopes,
    };
    invite(
        registry,
        tenant_id,
        actor,
        actor_scopes,
        &access,
        note,
        ttl_hours,
    )
    .await
}

/// Create a link that gives `access` to whoever opens it first.
pub async fn invite(
    registry: &DbRegistry,
    tenant_id: Uuid,
    actor: Uuid,
    actor_scopes: &[String],
    access: &Access,
    note: Option<String>,
    ttl_hours: Option<i64>,
) -> Result<CreatedLink, WorkspaceError> {
    let note = note.map(|n| n.trim().to_string()).filter(|n| !n.is_empty());
    if note
        .as_ref()
        .is_some_and(|n| n.chars().count() > MAX_NOTE_CHARS)
    {
        return Err(WorkspaceError::Invalid("note is too long"));
    }
    let ttl = ttl_hours.unwrap_or(DEFAULT_TTL_HOURS);
    if !(1..=MAX_TTL_HOURS).contains(&ttl) {
        return Err(WorkspaceError::Invalid("ttl_hours must be 1 to 168"));
    }
    let mut bytes = [0u8; 32];
    OsRng.fill_bytes(&mut bytes);
    let token = format!("{TOKEN_PREFIX}{}", URL_SAFE_NO_PAD.encode(bytes));
    let id = Uuid::new_v4();

    let tx = registry.catalog.begin().await?;
    let grant = access.grant(&tx, tenant_id, actor_scopes).await?;
    let open = tx
        .query_one(sql(
            "SELECT count(*)::bigint AS n FROM global_catalog.workspace_invite_links \
             WHERE tenant_id = $1 AND accepted_at IS NULL AND revoked_at IS NULL \
               AND expires_at > NOW()",
            vec![tenant_id.into()],
        ))
        .await?
        .map(|r| r.try_get::<i64>("", "n"))
        .transpose()?
        .unwrap_or(0);
    if open >= MAX_OPEN_LINKS {
        return Err(WorkspaceError::Conflict(
            "too many open invitations; revoke one first",
        ));
    }
    tx.execute(sql(
        "INSERT INTO global_catalog.workspace_invite_links \
         (id, tenant_id, token_hash, assigned_role, granted_scopes, note, created_by, expires_at, \
          custom_role_id) \
         VALUES ($1, $2, $3, $4, $5, $6, $7, NOW() + make_interval(hours => $8::int), $9)",
        vec![
            id.into(),
            tenant_id.into(),
            token_hash(&token).into(),
            grant.role.clone().into(),
            grant.scopes.clone().into(),
            note.clone().into(),
            actor.into(),
            (ttl as i32).into(),
            grant.custom_role_id.into(),
        ],
    ))
    .await?;
    audit(
        &tx,
        tenant_id,
        Some(actor),
        None,
        "INVITE_CREATED",
        json!({
            "link_id": id.to_string(), "role": grant.name, "scopes": grant.scopes, "ttl_hours": ttl
        }),
    )
    .await?;
    let link = rows_json(
        &tx,
        "SELECT id::text AS id, assigned_role AS role, custom_role_id::text AS custom_role_id, \
                granted_scopes, note, created_at, expires_at \
         FROM global_catalog.workspace_invite_links WHERE id = $1",
        vec![id.into()],
    )
    .await?
    .into_iter()
    .next()
    .ok_or(WorkspaceError::Storage)?;
    tx.commit().await?;
    Ok(CreatedLink { link, token })
}

/// Links for a workspace with a derived status; tokens are never returned.
pub async fn list_links(
    registry: &DbRegistry,
    tenant_id: Uuid,
) -> Result<Vec<Value>, WorkspaceError> {
    rows_json(
        &registry.catalog,
        "SELECT id::text AS id, assigned_role AS role, custom_role_id::text AS custom_role_id, \
                granted_scopes, note, created_at, expires_at, accepted_at, revoked_at, \
                CASE WHEN accepted_at IS NOT NULL THEN 'ACCEPTED' \
                     WHEN revoked_at IS NOT NULL THEN 'REVOKED' \
                     WHEN expires_at <= NOW() THEN 'EXPIRED' \
                     ELSE 'PENDING' END AS status \
         FROM global_catalog.workspace_invite_links \
         WHERE tenant_id = $1 ORDER BY created_at DESC, id DESC LIMIT 100",
        vec![tenant_id.into()],
    )
    .await
}

pub async fn revoke_link(
    registry: &DbRegistry,
    tenant_id: Uuid,
    actor: Uuid,
    link_id: Uuid,
) -> Result<(), WorkspaceError> {
    let tx = registry.catalog.begin().await?;
    let done = tx
        .execute(sql(
            "UPDATE global_catalog.workspace_invite_links SET revoked_at = NOW() \
             WHERE id = $1 AND tenant_id = $2 AND accepted_at IS NULL AND revoked_at IS NULL",
            vec![link_id.into(), tenant_id.into()],
        ))
        .await?;
    if done.rows_affected() == 0 {
        return Err(WorkspaceError::NotFound);
    }
    audit(
        &tx,
        tenant_id,
        Some(actor),
        None,
        "INVITE_REVOKED",
        json!({ "link_id": link_id.to_string() }),
    )
    .await?;
    tx.commit().await?;
    Ok(())
}

/// Accept a link. `Ok(None)` means the token is not a link (the caller then
/// tries the identity-bound invitation table). A spent, revoked or expired link
/// is `Forbidden`, indistinguishable from a wrong one to the caller.
pub(crate) async fn accept_link(
    registry: &DbRegistry,
    identity_id: Uuid,
    issuer: &str,
    raw_token: &str,
) -> Result<Option<Workspace>, WorkspaceError> {
    let hash = token_hash(raw_token);
    let tx = registry.catalog.begin().await?;
    let Some(row) = tx
        .query_one(sql(
            "SELECT id, tenant_id, assigned_role, granted_scopes, custom_role_id, \
                    (expires_at <= NOW()) AS expired, (accepted_at IS NOT NULL) AS accepted, \
                    (revoked_at IS NOT NULL) AS revoked \
             FROM global_catalog.workspace_invite_links WHERE token_hash = $1 FOR UPDATE",
            vec![hash.into()],
        ))
        .await?
    else {
        return Ok(None);
    };
    let link_id: Uuid = row.try_get("", "id")?;
    let tenant_id: Uuid = row.try_get("", "tenant_id")?;
    let role: String = row.try_get("", "assigned_role")?;
    let mut scopes: Vec<String> = row.try_get("", "granted_scopes")?;
    let custom_role_id: Option<Uuid> = row.try_get("", "custom_role_id")?;
    if row.try_get::<bool>("", "expired")?
        || row.try_get::<bool>("", "accepted")?
        || row.try_get::<bool>("", "revoked")?
    {
        return Err(WorkspaceError::Forbidden);
    }
    // Defence in depth: a stored row can only be made by `create_link`, but the
    // table check is the last line, so re-validate before granting anything.
    check_role(&role)?;
    if let Some(id) = custom_role_id {
        // As the role is now; one that was archived since opens nothing.
        scopes = crate::enterprise::roles::shared(&tx, tenant_id, id)
            .await
            .map_err(|_| WorkspaceError::Forbidden)?
            .scopes();
    }
    bind_profile(&tx, identity_id, issuer).await?;

    let entity = identity::entity_by_tenant(registry, tenant_id)
        .await
        .map_err(|_| WorkspaceError::Storage)?
        .ok_or(WorkspaceError::Conflict("workspace is not ready"))?;
    if entity.status != EntityStatus::Active {
        return Err(WorkspaceError::Conflict("workspace is not ready"));
    }

    // Already an active member: nothing to grant, and the link stays unspent so
    // it cannot be used to change someone's existing role.
    let existing = tx
        .query_one(sql(
            "SELECT status::text AS status FROM global_catalog.entity_memberships \
             WHERE entity_id = $1 AND user_id = $2",
            vec![entity.entity_id.into(), identity_id.into()],
        ))
        .await?
        .map(|r| r.try_get::<String>("", "status"))
        .transpose()?;
    if existing.as_deref() == Some("ACTIVE") {
        drop(tx);
        return member_status(registry, identity_id, tenant_id)
            .await
            .map(Some);
    }

    // The compat assignment first (the legacy paths read it) ...
    tx.execute(sql(
        "INSERT INTO global_catalog.tenant_assignments (user_id, tenant_id, assigned_role, granted_scopes) \
         SELECT $1, $2, $3::global_catalog.user_role, $4 \
         WHERE NOT EXISTS (SELECT 1 FROM global_catalog.tenant_assignments \
                           WHERE user_id = $1 AND tenant_id = $2)",
        vec![
            identity_id.into(),
            tenant_id.into(),
            role.clone().into(),
            scopes.clone().into(),
        ],
    ))
    .await?;
    // ... then the membership finance v2 resolves through. A previously ended
    // membership is revived; otherwise a new row is inserted.
    let revived = tx
        .execute(sql(
            "UPDATE global_catalog.entity_memberships \
                SET status = 'ACTIVE', role = $3::global_catalog.user_role, granted_scopes = $4, \
                    firm_id = NULL, custom_role_id = NULL, \
                    authorization_version = authorization_version + 1, version = version + 1, \
                    tenant_assignment_id = (SELECT id FROM global_catalog.tenant_assignments \
                                             WHERE user_id = $2 AND tenant_id = $5), \
                    updated_at = NOW() \
              WHERE entity_id = $1 AND user_id = $2 AND status = 'ENDED'",
            vec![
                entity.entity_id.into(),
                identity_id.into(),
                role.clone().into(),
                scopes.clone().into(),
                tenant_id.into(),
            ],
        ))
        .await?;
    if revived.rows_affected() == 0 {
        directory::insert_entity_membership(&tx, &entity, identity_id, &role, &scopes)
            .await
            .map_err(|_| WorkspaceError::Storage)?;
    }
    if custom_role_id.is_some() {
        tx.execute(sql(
            "UPDATE global_catalog.entity_memberships SET custom_role_id = $3 \
             WHERE entity_id = $1 AND user_id = $2",
            vec![
                entity.entity_id.into(),
                identity_id.into(),
                custom_role_id.into(),
            ],
        ))
        .await?;
    }
    tx.execute(sql(
        "UPDATE global_catalog.workspace_invite_links SET accepted_by = $2, accepted_at = NOW() \
         WHERE id = $1",
        vec![link_id.into(), identity_id.into()],
    ))
    .await?;
    audit(
        &tx,
        tenant_id,
        Some(identity_id),
        Some(identity_id),
        "INVITE_ACCEPTED",
        json!({
            "link_id": link_id.to_string(), "role": role, "scopes": scopes,
            "custom_role_id": custom_role_id.map(|id| id.to_string()),
        }),
    )
    .await?;
    if role == "COMPANY_OWNER" && custom_role_id.is_none() {
        crate::firms::pass_ownership(&tx, tenant_id).await?;
    }
    tx.commit().await?;
    member_status(registry, identity_id, tenant_id)
        .await
        .map(Some)
}

// ---------------------------------------------------------------------------
// members
// ---------------------------------------------------------------------------

/// Active human members of the entity. `label` is the note the owner put on the
/// link the person joined through, the only name LedgerMind can offer;
/// `firm_name` is the firm a person is here through, if they are.
pub async fn list_members(
    registry: &DbRegistry,
    tenant_id: Uuid,
    entity_id: Uuid,
    viewer: Uuid,
) -> Result<Vec<Value>, WorkspaceError> {
    let mut items = rows_json(
        &registry.catalog,
        "SELECT m.id::text AS membership_id, m.user_id::text AS user_id, m.role::text AS role, \
                m.custom_role_id::text AS custom_role_id, \
                (SELECT r.name FROM global_catalog.workspace_roles r \
                  WHERE r.id = m.custom_role_id) AS custom_role_name, \
                m.granted_scopes, m.status::text AS status, m.version, m.authorization_version, \
                m.created_at, m.firm_id::text AS firm_id, \
                (SELECT f.name FROM global_catalog.firms f WHERE f.id = m.firm_id) AS firm_name, \
                (SELECT l.note FROM global_catalog.workspace_invite_links l \
                  WHERE l.tenant_id = $2 AND l.accepted_by = m.user_id \
                  ORDER BY l.accepted_at DESC LIMIT 1) AS label \
         FROM global_catalog.entity_memberships m \
         WHERE m.entity_id = $1 AND m.user_id IS NOT NULL AND m.status = 'ACTIVE' \
         ORDER BY m.created_at, m.id",
        vec![entity_id.into(), tenant_id.into()],
    )
    .await?;
    for item in &mut items {
        let is_you = item["user_id"].as_str() == Some(viewer.to_string().as_str());
        item["is_you"] = json!(is_you);
    }
    Ok(items)
}

/// Lock and read a human membership of `entity_id`.
async fn locked_member(
    tx: &sea_orm::DatabaseTransaction,
    entity_id: Uuid,
    membership_id: Uuid,
    expected_version: i32,
) -> Result<(Uuid, String), WorkspaceError> {
    let row = tx
        .query_one(sql(
            "SELECT user_id, role::text AS role, status::text AS status, version \
             FROM global_catalog.entity_memberships \
             WHERE id = $1 AND entity_id = $2 FOR UPDATE",
            vec![membership_id.into(), entity_id.into()],
        ))
        .await?
        .ok_or(WorkspaceError::NotFound)?;
    // Service principals are not managed here.
    let user: Option<Uuid> = row.try_get("", "user_id")?;
    let user = user.ok_or(WorkspaceError::Forbidden)?;
    if row.try_get::<String>("", "status")? != "ACTIVE" {
        return Err(WorkspaceError::Conflict("membership is no longer active"));
    }
    if row.try_get::<i32>("", "version")? != expected_version {
        return Err(WorkspaceError::Conflict(
            "membership changed; reload and retry",
        ));
    }
    Ok((user, row.try_get("", "role")?))
}

/// Refuse to leave the workspace without an owner.
async fn ensure_other_owner(
    tx: &sea_orm::DatabaseTransaction,
    entity_id: Uuid,
    except_membership: Uuid,
) -> Result<(), WorkspaceError> {
    let n: i64 = tx
        .query_one(sql(
            "SELECT count(*)::bigint AS n FROM global_catalog.entity_memberships \
             WHERE entity_id = $1 AND id <> $2 AND status = 'ACTIVE' AND user_id IS NOT NULL \
               AND role = 'COMPANY_OWNER'::global_catalog.user_role",
            vec![entity_id.into(), except_membership.into()],
        ))
        .await?
        .map(|r| r.try_get("", "n"))
        .transpose()?
        .unwrap_or(0);
    if n == 0 {
        return Err(WorkspaceError::Conflict(
            "a workspace must keep at least one owner",
        ));
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
pub async fn change_role(
    registry: &DbRegistry,
    tenant_id: Uuid,
    entity_id: Uuid,
    actor: Uuid,
    actor_scopes: &[String],
    membership_id: Uuid,
    expected_version: i32,
    role: &str,
    scopes: Option<Vec<String>>,
) -> Result<(), WorkspaceError> {
    let access = Access::BuiltIn {
        role: role.to_string(),
        scopes,
    };
    change_access(
        registry,
        tenant_id,
        entity_id,
        actor,
        actor_scopes,
        membership_id,
        expected_version,
        &access,
    )
    .await
}

/// Give a member different access.
#[allow(clippy::too_many_arguments)]
pub async fn change_access(
    registry: &DbRegistry,
    tenant_id: Uuid,
    entity_id: Uuid,
    actor: Uuid,
    actor_scopes: &[String],
    membership_id: Uuid,
    expected_version: i32,
    access: &Access,
) -> Result<(), WorkspaceError> {
    let tx = registry.catalog.begin().await?;
    // The role before the member, the order every path that takes both uses.
    let grant = access.grant(&tx, tenant_id, actor_scopes).await?;
    let (user, current_role) =
        locked_member(&tx, entity_id, membership_id, expected_version).await?;
    crate::firms::ensure_within_ceiling(&tx, tenant_id, membership_id, &grant).await?;
    if current_role == "COMPANY_OWNER" && grant.role != "COMPANY_OWNER" {
        ensure_other_owner(&tx, entity_id, membership_id).await?;
    }
    tx.execute(sql(
        "UPDATE global_catalog.entity_memberships \
            SET role = $2::global_catalog.user_role, granted_scopes = $3, custom_role_id = $4, \
                authorization_version = authorization_version + 1, version = version + 1, \
                updated_at = NOW() \
          WHERE id = $1",
        vec![
            membership_id.into(),
            grant.role.clone().into(),
            grant.scopes.clone().into(),
            grant.custom_role_id.into(),
        ],
    ))
    .await?;
    tx.execute(sql(
        "UPDATE global_catalog.tenant_assignments \
            SET assigned_role = $3::global_catalog.user_role, granted_scopes = $4 \
          WHERE user_id = $1 AND tenant_id = $2",
        vec![
            user.into(),
            tenant_id.into(),
            grant.role.clone().into(),
            grant.scopes.clone().into(),
        ],
    ))
    .await?;
    audit(
        &tx,
        tenant_id,
        Some(actor),
        Some(user),
        "MEMBER_ROLE_CHANGED",
        json!({
            "from": current_role, "to": grant.name, "scopes": grant.scopes,
            "custom_role_id": grant.custom_role_id.map(|id| id.to_string()),
        }),
    )
    .await?;
    if grant.role == "COMPANY_OWNER" {
        crate::firms::pass_ownership(&tx, tenant_id).await?;
    }
    tx.commit().await?;
    Ok(())
}

pub async fn end_member(
    registry: &DbRegistry,
    tenant_id: Uuid,
    entity_id: Uuid,
    actor: Uuid,
    membership_id: Uuid,
    expected_version: i32,
) -> Result<(), WorkspaceError> {
    let tx = registry.catalog.begin().await?;
    let (user, role) = locked_member(&tx, entity_id, membership_id, expected_version).await?;
    if role == "COMPANY_OWNER" {
        ensure_other_owner(&tx, entity_id, membership_id).await?;
    }
    tx.execute(sql(
        "UPDATE global_catalog.entity_memberships \
            SET status = 'ENDED', authorization_version = authorization_version + 1, \
                version = version + 1, updated_at = NOW() \
          WHERE id = $1",
        vec![membership_id.into()],
    ))
    .await?;
    tx.execute(sql(
        "DELETE FROM global_catalog.tenant_assignments WHERE user_id = $1 AND tenant_id = $2",
        vec![user.into(), tenant_id.into()],
    ))
    .await?;
    audit(
        &tx,
        tenant_id,
        Some(actor),
        Some(user),
        "MEMBER_ENDED",
        json!({ "role": role }),
    )
    .await?;
    tx.commit().await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn owner_scopes() -> Vec<String> {
        OWNER_SCOPES.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn system_admin_is_never_grantable() {
        assert!(check_role("SYSTEM_ADMIN").is_err());
        assert!(check_role("nobody").is_err());
        for role in INVITABLE_ROLES {
            assert!(check_role(role).is_ok());
        }
    }

    #[test]
    fn defaults_are_least_privilege_and_known() {
        for role in INVITABLE_ROLES {
            for scope in default_scopes(role) {
                assert!(OWNER_SCOPES.contains(&scope.as_str()), "{role}: {scope}");
            }
        }
        // Only an owner gets workspace:write (it unlocks entity and policy management).
        assert!(default_scopes("COMPANY_OWNER").contains(&"workspace:write".to_string()));
        for role in [
            "FINANCE_MANAGER",
            "DATA_ENTRY",
            "EXTERNAL_AUDITOR",
            "CA_PARTNER",
        ] {
            assert!(
                !default_scopes(role).contains(&"workspace:write".to_string()),
                "{role} must not default to workspace:write"
            );
        }
        // Read-only roles cannot write the ledger.
        assert!(!default_scopes("EXTERNAL_AUDITOR").contains(&"ledger:write".to_string()));
    }

    /// A role's default scopes must not cancel what the role exists to do.
    #[test]
    fn an_accountant_can_draft_and_save_tax_work_by_default() {
        use crate::finance::authorization::roles::{capabilities_for, capability};
        let scopes = default_scopes("CA_PARTNER");
        let granted = capabilities_for("CA_PARTNER", &scopes);
        for needed in [capability::INVOICE_DRAFT, capability::BILL_DRAFT] {
            assert!(granted.iter().any(|c| c == needed), "missing {needed}");
        }
        assert!(scopes.contains(&"tax:write".to_string()));
        // Still no approval, payment or period rights.
        for denied in [
            capability::PAYMENT_RELEASE,
            capability::BILL_APPROVE,
            capability::JOURNAL_POST,
            capability::PERIOD_CLOSE,
        ] {
            assert!(!granted.iter().any(|c| c == denied), "unexpected {denied}");
        }
    }

    #[test]
    fn a_grantor_cannot_grant_a_scope_they_lack() {
        let limited = vec!["ledger:read".to_string(), "workspace:read".to_string()];
        let err = resolve_scopes("DATA_ENTRY", None, &limited).unwrap_err();
        assert!(matches!(err, WorkspaceError::Forbidden));
        let ok = resolve_scopes(
            "EXTERNAL_AUDITOR",
            Some(vec!["ledger:read".into()]),
            &limited,
        )
        .unwrap();
        assert_eq!(ok, vec!["ledger:read".to_string()]);
    }

    #[test]
    fn unknown_scopes_are_rejected_and_duplicates_collapse() {
        assert!(matches!(
            resolve_scopes("DATA_ENTRY", Some(vec!["root:all".into()]), &owner_scopes()),
            Err(WorkspaceError::Invalid(_))
        ));
        let out = resolve_scopes(
            "DATA_ENTRY",
            Some(vec!["ledger:read".into(), "ledger:read".into()]),
            &owner_scopes(),
        )
        .unwrap();
        assert_eq!(out, vec!["ledger:read".to_string()]);
    }
}
