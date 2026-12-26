//! Accounting firms (ADR-0018, `.kiro/specs/accounting-firms`).
//!
//! A firm is an accounting practice with its own people (PARTNER, MANAGER,
//! STAFF). A workspace's owner attaches a firm to the workspace and sets the
//! highest role the firm's people may hold there. A partner or manager then
//! puts people on the client; that writes the same membership rows an invite
//! does, marked with the firm (`firm_id`), so
//! `finance::authorization::resolve` stays the one place access is decided.
//! Ending the attachment, or removing a person from the firm, ends exactly the
//! marked rows in the same transaction.
//!
//! A firm role by itself opens no client's books. Someone who is not in a firm
//! learns nothing about it: every lookup answers `NotFound`.
//!
//! These are catalog operations like workspace membership. They are not
//! finance commands, are not in the action catalog, and are never offered to a
//! model.

pub mod http;
pub mod inbox;
pub mod summary;

use aes_gcm::aead::{rand_core::RngCore, OsRng};
use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine as _};
use sea_orm::{ConnectionTrait, DatabaseTransaction, TransactionTrait};
use serde_json::{json, Value};
use uuid::Uuid;

use crate::db::DbRegistry;
use crate::finance::authorization::roles::{capabilities_for, BASE_OF_CHOSEN};
use crate::workspaces::members::{self as workspace_members, default_scopes, Grant};
use crate::workspaces::{bind_profile, sql, token_hash, WorkspaceError};

/// Firm errors are workspace errors: the same five outcomes, the same HTTP
/// mapping.
pub type FirmError = WorkspaceError;

pub const FIRM_ROLES: &[&str] = &["PARTNER", "MANAGER", "STAFF"];
/// Workspace roles a firm's person may hold. Never the owner: the client owns
/// its workspace.
pub const CLIENT_ROLES: &[&str] = &[
    "FINANCE_MANAGER",
    "DATA_ENTRY",
    "EXTERNAL_AUDITOR",
    "CA_PARTNER",
];
const TOKEN_PREFIX: &str = "lmf_";

/// Refusal codes of the link routes (403, `error.code`), so a screen can say
/// which thing went wrong. Documented in the spec's design.md.
pub mod refusal {
    use super::FirmError;

    /// The link cannot be used: it is unknown, already used, expired or
    /// withdrawn, or its firm is closed. One code for all of them.
    pub const LINK_NOT_USABLE: &str = "FIRM_LINK_NOT_USABLE";
    /// The link works, but it is the other kind: a client link where a person
    /// joins a firm, or a member link where a workspace attaches one.
    pub const LINK_WRONG_KIND: &str = "FIRM_LINK_WRONG_KIND";
    /// The caller does not own the workspace they named (or it does not exist).
    pub const NOT_WORKSPACE_OWNER: &str = "NOT_WORKSPACE_OWNER";

    pub(super) fn link_not_usable() -> FirmError {
        FirmError::Refused {
            code: LINK_NOT_USABLE,
            message: "This link can no longer be used",
        }
    }
    pub(super) fn link_wrong_kind() -> FirmError {
        FirmError::Refused {
            code: LINK_WRONG_KIND,
            message: "This link is for something else",
        }
    }
    pub(super) fn not_workspace_owner() -> FirmError {
        FirmError::Refused {
            code: NOT_WORKSPACE_OWNER,
            message: "Only the workspace's owner can do this",
        }
    }
}
const DEFAULT_TTL_HOURS: i64 = 72;
const MAX_TTL_HOURS: i64 = 168;
const MAX_OPEN_LINKS: i64 = 50;
const MAX_NAME_CHARS: usize = 120;
const MAX_NOTE_CHARS: usize = 200;

/// Whether `role` can do nothing `highest` cannot: its capabilities, under its
/// own default scopes, are all among `highest`'s. There is no ranking table, so
/// this follows `finance::authorization::roles` if the roles change.
pub fn role_within(role: &str, highest: &str) -> bool {
    if !CLIENT_ROLES.contains(&role) || !CLIENT_ROLES.contains(&highest) {
        return false;
    }
    let allowed = capabilities_for(highest, &default_scopes(highest));
    capabilities_for(role, &default_scopes(role))
        .iter()
        .all(|capability| allowed.contains(capability))
}

/// [`role_within`] for a role the workspace defined: every capability it gives,
/// and every scope it adds by name (tax work and Copilot have no capability), is
/// among those of the firm's highest role.
pub fn custom_within(capabilities: &[String], extra_scopes: &[String], highest: &str) -> bool {
    if !CLIENT_ROLES.contains(&highest) {
        return false;
    }
    let scopes = default_scopes(highest);
    let allowed = capabilities_for(highest, &scopes);
    capabilities.iter().all(|c| allowed.contains(c))
        && extra_scopes.iter().all(|s| scopes.contains(s))
}

/// Whether what a member is given fits under a firm's highest role.
fn grant_within(grant: &Grant, highest: &str) -> bool {
    if grant.custom_role_id.is_some() {
        return custom_within(&grant.capabilities, &grant.extra_scopes, highest);
    }
    let allowed = default_scopes(highest);
    role_within(&grant.role, highest) && grant.scopes.iter().all(|s| allowed.contains(s))
}

const ABOVE_CEILING: FirmError =
    FirmError::Conflict("this role can do more than the firm's highest role allows");

/// Refuse access for a member who is here through a firm, when it can do more
/// than that firm may. Anybody else passes.
pub(crate) async fn ensure_within_ceiling(
    tx: &DatabaseTransaction,
    tenant_id: Uuid,
    membership_id: Uuid,
    grant: &Grant,
) -> Result<(), FirmError> {
    let highest = tx
        .query_one(sql(
            "SELECT c.highest_role FROM global_catalog.entity_memberships m \
             JOIN global_catalog.firm_clients c \
               ON c.firm_id = m.firm_id AND c.tenant_id = $2 AND c.status = 'ACTIVE' \
             WHERE m.id = $1 FOR SHARE OF c",
            vec![membership_id.into(), tenant_id.into()],
        ))
        .await?;
    let Some(row) = highest else {
        return Ok(());
    };
    let highest: String = row.try_get("", "highest_role")?;
    if grant_within(grant, &highest) {
        Ok(())
    } else {
        Err(ABOVE_CEILING)
    }
}

/// Hold every ceiling of the workspace still. A change to a custom role takes
/// this before the role itself: assigning takes the two in the same order.
pub(crate) async fn hold_ceilings(
    tx: &DatabaseTransaction,
    tenant_id: Uuid,
) -> Result<(), FirmError> {
    tx.query_all(sql(
        "SELECT 1 AS one FROM global_catalog.firm_clients \
         WHERE tenant_id = $1 AND status = 'ACTIVE' FOR SHARE",
        vec![tenant_id.into()],
    ))
    .await?;
    Ok(())
}

/// Refuse a change to a custom role that a firm's people hold, when it would
/// give them more than their firm may have. After [`hold_ceilings`].
pub(crate) async fn ensure_role_fits_ceilings(
    tx: &DatabaseTransaction,
    tenant_id: Uuid,
    role_id: Uuid,
    capabilities: &[String],
    extra_scopes: &[String],
) -> Result<(), FirmError> {
    let ceilings = tx
        .query_all(sql(
            "SELECT c.highest_role FROM global_catalog.firm_clients c \
             WHERE c.tenant_id = $1 AND c.status = 'ACTIVE' AND EXISTS ( \
                   SELECT 1 FROM global_catalog.entity_memberships m \
                    WHERE m.firm_id = c.firm_id AND m.custom_role_id = $2 \
                      AND m.status = 'ACTIVE')",
            vec![tenant_id.into(), role_id.into()],
        ))
        .await?;
    for row in ceilings {
        let highest: String = row.try_get("", "highest_role")?;
        if !custom_within(capabilities, extra_scopes, &highest) {
            return Err(ABOVE_CEILING);
        }
    }
    Ok(())
}

fn check_client_role(role: &str) -> Result<(), FirmError> {
    if CLIENT_ROLES.contains(&role) {
        Ok(())
    } else {
        Err(FirmError::Invalid("role is not one a firm may hold"))
    }
}

fn check_firm_role(role: &str) -> Result<(), FirmError> {
    if FIRM_ROLES.contains(&role) {
        Ok(())
    } else {
        Err(FirmError::Invalid("unknown firm role"))
    }
}

fn clean_note(note: Option<String>) -> Result<Option<String>, FirmError> {
    let note = note.map(|n| n.trim().to_string()).filter(|n| !n.is_empty());
    if note
        .as_ref()
        .is_some_and(|n| n.chars().count() > MAX_NOTE_CHARS)
    {
        return Err(FirmError::Invalid("note is too long"));
    }
    Ok(note)
}

async fn audit(
    tx: &DatabaseTransaction,
    firm_id: Uuid,
    tenant_id: Option<Uuid>,
    actor: Uuid,
    subject: Option<Uuid>,
    action: &str,
    detail: Value,
) -> Result<(), FirmError> {
    tx.execute(sql(
        "INSERT INTO global_catalog.firm_audit \
         (firm_id, tenant_id, actor_user_id, subject_user_id, action, detail) \
         VALUES ($1, $2, $3, $4, $5, $6::jsonb)",
        vec![
            firm_id.into(),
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

async fn rows_json(
    conn: &impl ConnectionTrait,
    query: &str,
    values: Vec<sea_orm::Value>,
) -> Result<Vec<Value>, FirmError> {
    let wrapped = format!("SELECT to_jsonb(t)::text AS j FROM ({query}) t");
    let rows = conn.query_all(sql(&wrapped, values)).await?;
    rows.iter()
        .map(|r| {
            let text: String = r.try_get("", "j")?;
            serde_json::from_str(&text).map_err(|_| FirmError::Storage)
        })
        .collect()
}

/// The caller's role in an ACTIVE firm. `NotFound` for anyone who is not an
/// active member, whether or not the firm exists.
pub async fn firm_role(
    conn: &impl ConnectionTrait,
    firm_id: Uuid,
    user: Uuid,
) -> Result<String, FirmError> {
    conn.query_one(sql(
        "SELECT m.firm_role FROM global_catalog.firm_members m \
         JOIN global_catalog.firms f ON f.id = m.firm_id \
         WHERE m.firm_id = $1 AND m.user_id = $2 AND m.status = 'ACTIVE' AND f.status = 'ACTIVE'",
        vec![firm_id.into(), user.into()],
    ))
    .await?
    .map(|r| r.try_get::<String>("", "firm_role"))
    .transpose()?
    .ok_or(FirmError::NotFound)
}

/// The caller's firm role, required to be one of `allowed`.
async fn require_role(
    conn: &impl ConnectionTrait,
    firm_id: Uuid,
    user: Uuid,
    allowed: &[&str],
) -> Result<String, FirmError> {
    let role = firm_role(conn, firm_id, user).await?;
    if allowed.contains(&role.as_str()) {
        Ok(role)
    } else {
        Err(FirmError::Forbidden)
    }
}

/// Whether `user` owns the workspace: an ACTIVE `COMPANY_OWNER` membership
/// that does not come from a firm.
async fn owns_workspace(
    conn: &impl ConnectionTrait,
    tenant_id: Uuid,
    user: Uuid,
) -> Result<bool, FirmError> {
    Ok(conn
        .query_one(sql(
            "SELECT 1 AS one FROM global_catalog.entity_memberships m \
             JOIN global_catalog.legal_entity_directory e ON e.entity_id = m.entity_id \
             WHERE e.tenant_id = $1 AND m.user_id = $2 AND m.status = 'ACTIVE' \
               AND m.role = 'COMPANY_OWNER'::global_catalog.user_role AND m.firm_id IS NULL",
            vec![tenant_id.into(), user.into()],
        ))
        .await?
        .is_some())
}

/// The ACTIVE attachment of a firm to a workspace: its highest role.
async fn attachment(
    conn: &impl ConnectionTrait,
    firm_id: Uuid,
    tenant_id: Uuid,
) -> Result<Option<String>, FirmError> {
    Ok(conn
        .query_one(sql(
            "SELECT highest_role FROM global_catalog.firm_clients \
             WHERE firm_id = $1 AND tenant_id = $2 AND status = 'ACTIVE' FOR UPDATE",
            vec![firm_id.into(), tenant_id.into()],
        ))
        .await?
        .map(|r| r.try_get::<String>("", "highest_role"))
        .transpose()?)
}

// ---------------------------------------------------------------------------
// firms and their people
// ---------------------------------------------------------------------------

/// Create a firm. The creator becomes its first PARTNER.
pub async fn create_firm(
    registry: &DbRegistry,
    actor: Uuid,
    issuer: &str,
    name: &str,
) -> Result<Value, FirmError> {
    let name = name.trim();
    if name.is_empty() || name.chars().count() > MAX_NAME_CHARS {
        return Err(FirmError::Invalid("name must be 1 to 120 characters"));
    }
    let id = Uuid::new_v4();
    let tx = registry.catalog.begin().await?;
    bind_profile(&tx, actor, issuer).await?;
    tx.execute(sql(
        "INSERT INTO global_catalog.firms (id, name, created_by) VALUES ($1, $2, $3)",
        vec![id.into(), name.into(), actor.into()],
    ))
    .await?;
    tx.execute(sql(
        "INSERT INTO global_catalog.firm_members (firm_id, user_id, firm_role) \
         VALUES ($1, $2, 'PARTNER')",
        vec![id.into(), actor.into()],
    ))
    .await?;
    audit(
        &tx,
        id,
        None,
        actor,
        Some(actor),
        "FIRM_CREATED",
        json!({ "name": name }),
    )
    .await?;
    tx.commit().await?;
    Ok(json!({ "id": id.to_string(), "name": name, "firm_role": "PARTNER" }))
}

/// The firms a person is in, with their role and how many clients of each
/// they can see: every attached client for a PARTNER or MANAGER, the ones
/// they are assigned to for STAFF (the rows [`clients`] lists for them).
pub async fn firms_for(registry: &DbRegistry, user: Uuid) -> Result<Vec<Value>, FirmError> {
    rows_json(
        &registry.catalog,
        "SELECT f.id::text AS id, f.name, m.firm_role, \
                (SELECT count(*) FROM global_catalog.firm_clients c \
                  WHERE c.firm_id = f.id AND c.status = 'ACTIVE' \
                    AND (m.firm_role <> 'STAFF' \
                         OR EXISTS (SELECT 1 FROM global_catalog.tenant_assignments ta \
                                     WHERE ta.tenant_id = c.tenant_id \
                                       AND ta.user_id = m.user_id \
                                       AND ta.firm_id = c.firm_id)))::int AS clients \
         FROM global_catalog.firm_members m \
         JOIN global_catalog.firms f ON f.id = m.firm_id \
         WHERE m.user_id = $1 AND m.status = 'ACTIVE' AND f.status = 'ACTIVE' \
         ORDER BY f.created_at, f.id",
        vec![user.into()],
    )
    .await
}

/// A freshly created link. `token` is shown once and never stored.
pub struct CreatedLink {
    pub link: Value,
    pub token: String,
}

/// Which kind of link to make: a person joining the firm with a role, or a
/// workspace owner attaching the firm.
pub enum LinkKind<'a> {
    Member { firm_role: &'a str },
    Client,
}

pub async fn create_link(
    registry: &DbRegistry,
    firm_id: Uuid,
    actor: Uuid,
    kind: LinkKind<'_>,
    note: Option<String>,
    ttl_hours: Option<i64>,
) -> Result<CreatedLink, FirmError> {
    let (kind_text, role, allowed): (&str, Option<&str>, &[&str]) = match kind {
        LinkKind::Member { firm_role } => {
            check_firm_role(firm_role)?;
            ("MEMBER", Some(firm_role), &["PARTNER"])
        }
        LinkKind::Client => ("CLIENT", None, &["PARTNER", "MANAGER"]),
    };
    let note = clean_note(note)?;
    let ttl = ttl_hours.unwrap_or(DEFAULT_TTL_HOURS);
    if !(1..=MAX_TTL_HOURS).contains(&ttl) {
        return Err(FirmError::Invalid("ttl_hours must be 1 to 168"));
    }
    let mut bytes = [0u8; 32];
    OsRng.fill_bytes(&mut bytes);
    let token = format!("{TOKEN_PREFIX}{}", URL_SAFE_NO_PAD.encode(bytes));
    let id = Uuid::new_v4();

    let tx = registry.catalog.begin().await?;
    require_role(&tx, firm_id, actor, allowed).await?;
    let open = tx
        .query_one(sql(
            "SELECT count(*)::bigint AS n FROM global_catalog.firm_links \
             WHERE firm_id = $1 AND used_at IS NULL AND revoked_at IS NULL AND expires_at > NOW()",
            vec![firm_id.into()],
        ))
        .await?
        .map(|r| r.try_get::<i64>("", "n"))
        .transpose()?
        .unwrap_or(0);
    if open >= MAX_OPEN_LINKS {
        return Err(FirmError::Conflict("too many open links; revoke one first"));
    }
    tx.execute(sql(
        "INSERT INTO global_catalog.firm_links \
         (id, firm_id, kind, token_hash, firm_role, note, created_by, expires_at) \
         VALUES ($1, $2, $3, $4, $5, $6, $7, NOW() + make_interval(hours => $8::int))",
        vec![
            id.into(),
            firm_id.into(),
            kind_text.into(),
            token_hash(&token).into(),
            role.map(str::to_string).into(),
            note.into(),
            actor.into(),
            (ttl as i32).into(),
        ],
    ))
    .await?;
    audit(
        &tx,
        firm_id,
        None,
        actor,
        None,
        "LINK_CREATED",
        json!({ "link_id": id.to_string(), "kind": kind_text, "firm_role": role, "ttl_hours": ttl }),
    )
    .await?;
    let link = rows_json(
        &tx,
        "SELECT id::text AS id, kind, firm_role, note, created_at, expires_at \
         FROM global_catalog.firm_links WHERE id = $1",
        vec![id.into()],
    )
    .await?
    .into_iter()
    .next()
    .ok_or(FirmError::Storage)?;
    tx.commit().await?;
    Ok(CreatedLink { link, token })
}

/// The firm's links that can still be used (not used, not withdrawn, not
/// expired), newest first, for a PARTNER or MANAGER. Never the token: only
/// its hash was ever stored.
pub async fn links(
    registry: &DbRegistry,
    firm_id: Uuid,
    viewer: Uuid,
) -> Result<Vec<Value>, FirmError> {
    require_role(&registry.catalog, firm_id, viewer, &["PARTNER", "MANAGER"]).await?;
    rows_json(
        &registry.catalog,
        "SELECT id::text AS id, kind, firm_role, note, created_at, expires_at \
         FROM global_catalog.firm_links \
         WHERE firm_id = $1 AND used_at IS NULL AND revoked_at IS NULL AND expires_at > NOW() \
         ORDER BY created_at DESC, id",
        vec![firm_id.into()],
    )
    .await
}

/// Withdraw a link that has not been used.
pub async fn revoke_link(
    registry: &DbRegistry,
    firm_id: Uuid,
    actor: Uuid,
    link_id: Uuid,
) -> Result<(), FirmError> {
    let tx = registry.catalog.begin().await?;
    require_role(&tx, firm_id, actor, &["PARTNER", "MANAGER"]).await?;
    let done = tx
        .execute(sql(
            "UPDATE global_catalog.firm_links SET revoked_at = NOW() \
             WHERE id = $1 AND firm_id = $2 AND used_at IS NULL AND revoked_at IS NULL",
            vec![link_id.into(), firm_id.into()],
        ))
        .await?;
    if done.rows_affected() == 0 {
        return Err(FirmError::NotFound);
    }
    audit(
        &tx,
        firm_id,
        None,
        actor,
        None,
        "LINK_REVOKED",
        json!({ "link_id": link_id.to_string() }),
    )
    .await?;
    tx.commit().await?;
    Ok(())
}

/// A link of `kind` that can still be used: its id, firm and stored role.
///
/// A token that is unknown, spent, withdrawn or expired, or whose firm is
/// closed, is refused as [`refusal::LINK_NOT_USABLE`], all alike. A link that
/// would work but is of the other kind is [`refusal::LINK_WRONG_KIND`].
async fn usable_link(
    tx: &DatabaseTransaction,
    raw_token: &str,
    kind: &str,
) -> Result<(Uuid, Uuid, Option<String>, Option<String>), FirmError> {
    let row = tx
        .query_one(sql(
            "SELECT l.id, l.firm_id, l.kind, l.firm_role, l.note, \
                    (l.expires_at <= NOW() OR l.used_at IS NOT NULL OR l.revoked_at IS NOT NULL \
                     OR f.status <> 'ACTIVE') AS dead \
             FROM global_catalog.firm_links l \
             JOIN global_catalog.firms f ON f.id = l.firm_id \
             WHERE l.token_hash = $1 FOR UPDATE OF l",
            vec![token_hash(raw_token).into()],
        ))
        .await?
        .ok_or_else(refusal::link_not_usable)?;
    if row.try_get::<bool>("", "dead")? {
        return Err(refusal::link_not_usable());
    }
    if row.try_get::<String>("", "kind")? != kind {
        return Err(refusal::link_wrong_kind());
    }
    Ok((
        row.try_get("", "id")?,
        row.try_get("", "firm_id")?,
        row.try_get("", "firm_role")?,
        row.try_get("", "note")?,
    ))
}

async fn spend_link(tx: &DatabaseTransaction, link_id: Uuid, user: Uuid) -> Result<(), FirmError> {
    tx.execute(sql(
        "UPDATE global_catalog.firm_links SET used_by = $2, used_at = NOW() WHERE id = $1",
        vec![link_id.into(), user.into()],
    ))
    .await?;
    Ok(())
}

/// Join a firm with a MEMBER link. Someone already in the firm keeps their
/// role and the link stays unspent, so a link cannot change an existing role.
pub async fn join_firm(
    registry: &DbRegistry,
    identity: Uuid,
    issuer: &str,
    raw_token: &str,
) -> Result<Value, FirmError> {
    let tx = registry.catalog.begin().await?;
    let (link_id, firm_id, role, note) = usable_link(&tx, raw_token, "MEMBER").await?;
    let role = role.ok_or(FirmError::Storage)?;
    check_firm_role(&role)?;
    bind_profile(&tx, identity, issuer).await?;
    let existing = tx
        .query_one(sql(
            "SELECT status FROM global_catalog.firm_members WHERE firm_id = $1 AND user_id = $2",
            vec![firm_id.into(), identity.into()],
        ))
        .await?
        .map(|r| r.try_get::<String>("", "status"))
        .transpose()?;
    if existing.as_deref() != Some("ACTIVE") {
        tx.execute(sql(
            "INSERT INTO global_catalog.firm_members (firm_id, user_id, firm_role, label) \
             VALUES ($1, $2, $3, $4) \
             ON CONFLICT (firm_id, user_id) DO UPDATE \
               SET firm_role = EXCLUDED.firm_role, status = 'ACTIVE', label = EXCLUDED.label, \
                   updated_at = NOW()",
            vec![
                firm_id.into(),
                identity.into(),
                role.clone().into(),
                note.into(),
            ],
        ))
        .await?;
        spend_link(&tx, link_id, identity).await?;
        audit(
            &tx,
            firm_id,
            None,
            identity,
            Some(identity),
            "MEMBER_JOINED",
            json!({ "link_id": link_id.to_string(), "firm_role": role }),
        )
        .await?;
    }
    let firm = rows_json(
        &tx,
        "SELECT f.id::text AS id, f.name, m.firm_role FROM global_catalog.firms f \
         JOIN global_catalog.firm_members m ON m.firm_id = f.id \
         WHERE f.id = $1 AND m.user_id = $2",
        vec![firm_id.into(), identity.into()],
    )
    .await?
    .into_iter()
    .next()
    .ok_or(FirmError::Storage)?;
    tx.commit().await?;
    Ok(firm)
}

/// The firm's people, for its members.
pub async fn members(
    registry: &DbRegistry,
    firm_id: Uuid,
    viewer: Uuid,
) -> Result<Vec<Value>, FirmError> {
    firm_role(&registry.catalog, firm_id, viewer).await?;
    rows_json(
        &registry.catalog,
        "SELECT m.user_id::text AS user_id, m.firm_role, m.label, m.created_at, \
                (m.user_id = $2) AS you, \
                (SELECT count(*) FROM global_catalog.entity_memberships em \
                  WHERE em.firm_id = m.firm_id AND em.user_id = m.user_id \
                    AND em.status = 'ACTIVE')::int AS clients \
         FROM global_catalog.firm_members m \
         WHERE m.firm_id = $1 AND m.status = 'ACTIVE' \
         ORDER BY m.created_at, m.user_id",
        vec![firm_id.into(), viewer.into()],
    )
    .await
}

async fn other_partner_exists(
    tx: &DatabaseTransaction,
    firm_id: Uuid,
    user: Uuid,
) -> Result<bool, FirmError> {
    // Lock the firm's partners so two concurrent demotions cannot both pass.
    let rows = tx
        .query_all(sql(
            "SELECT user_id FROM global_catalog.firm_members \
             WHERE firm_id = $1 AND firm_role = 'PARTNER' AND status = 'ACTIVE' FOR UPDATE",
            vec![firm_id.into()],
        ))
        .await?;
    Ok(rows
        .iter()
        .filter_map(|r| r.try_get::<Uuid>("", "user_id").ok())
        .any(|partner| partner != user))
}

/// Change a member's firm role. The last PARTNER cannot be demoted.
pub async fn change_member_role(
    registry: &DbRegistry,
    firm_id: Uuid,
    actor: Uuid,
    user: Uuid,
    role: &str,
) -> Result<(), FirmError> {
    check_firm_role(role)?;
    let tx = registry.catalog.begin().await?;
    require_role(&tx, firm_id, actor, &["PARTNER"]).await?;
    let current = firm_role(&tx, firm_id, user).await?;
    if current == "PARTNER"
        && role != "PARTNER"
        && !other_partner_exists(&tx, firm_id, user).await?
    {
        return Err(FirmError::Conflict("a firm needs at least one partner"));
    }
    tx.execute(sql(
        "UPDATE global_catalog.firm_members SET firm_role = $3, updated_at = NOW() \
         WHERE firm_id = $1 AND user_id = $2",
        vec![firm_id.into(), user.into(), role.into()],
    ))
    .await?;
    audit(
        &tx,
        firm_id,
        None,
        actor,
        Some(user),
        "MEMBER_ROLE_CHANGED",
        json!({ "from": current, "to": role }),
    )
    .await?;
    tx.commit().await?;
    Ok(())
}

/// End the workspace memberships that come from `firm_id`, for one workspace
/// and/or one person. Memberships held any other way are untouched. Returns
/// how many ended.
async fn end_firm_memberships(
    tx: &DatabaseTransaction,
    actor: Uuid,
    firm_id: Uuid,
    tenant_id: Option<Uuid>,
    user: Option<Uuid>,
) -> Result<u64, FirmError> {
    let ended = tx
        .query_all(sql(
            "UPDATE global_catalog.entity_memberships m \
                SET status = 'ENDED', authorization_version = authorization_version + 1, \
                    version = version + 1, updated_at = NOW() \
              WHERE m.firm_id = $1 AND m.status = 'ACTIVE' \
                AND ($2::uuid IS NULL OR m.entity_id IN ( \
                       SELECT entity_id FROM global_catalog.legal_entity_directory \
                        WHERE tenant_id = $2::uuid)) \
                AND ($3::uuid IS NULL OR m.user_id = $3::uuid) \
              RETURNING m.user_id, \
                        (SELECT e.tenant_id FROM global_catalog.legal_entity_directory e \
                          WHERE e.entity_id = m.entity_id) AS tenant_id",
            vec![firm_id.into(), tenant_id.into(), user.into()],
        ))
        .await?;
    for row in &ended {
        // Keys from when they owned the workspace, before it passed to its client.
        let (user, tenant): (Uuid, Uuid) =
            (row.try_get("", "user_id")?, row.try_get("", "tenant_id")?);
        crate::enterprise::api_keys::end_made_by(tx, tenant, user, actor).await?;
    }
    tx.execute(sql(
        "DELETE FROM global_catalog.tenant_assignments \
          WHERE firm_id = $1 \
            AND ($2::uuid IS NULL OR tenant_id = $2::uuid) \
            AND ($3::uuid IS NULL OR user_id = $3::uuid)",
        vec![firm_id.into(), tenant_id.into(), user.into()],
    ))
    .await?;
    Ok(ended.len() as u64)
}

/// Remove a person from the firm. Every workspace membership they hold through
/// the firm ends in the same transaction. The last PARTNER cannot be removed.
pub async fn remove_member(
    registry: &DbRegistry,
    firm_id: Uuid,
    actor: Uuid,
    user: Uuid,
) -> Result<(), FirmError> {
    let tx = registry.catalog.begin().await?;
    require_role(&tx, firm_id, actor, &["PARTNER"]).await?;
    let current = firm_role(&tx, firm_id, user).await?;
    if current == "PARTNER" && !other_partner_exists(&tx, firm_id, user).await? {
        return Err(FirmError::Conflict("a firm needs at least one partner"));
    }
    tx.execute(sql(
        "UPDATE global_catalog.firm_members SET status = 'ENDED', updated_at = NOW() \
         WHERE firm_id = $1 AND user_id = $2",
        vec![firm_id.into(), user.into()],
    ))
    .await?;
    let ended = end_firm_memberships(&tx, actor, firm_id, None, Some(user)).await?;
    audit(
        &tx,
        firm_id,
        None,
        actor,
        Some(user),
        "MEMBER_REMOVED",
        json!({ "firm_role": current, "client_memberships_ended": ended }),
    )
    .await?;
    tx.commit().await?;
    Ok(())
}

// ---------------------------------------------------------------------------
// clients
// ---------------------------------------------------------------------------

/// What a workspace owner sees before attaching: the firm behind a CLIENT link.
pub async fn client_link_firm(registry: &DbRegistry, raw_token: &str) -> Result<Value, FirmError> {
    let tx = registry.catalog.begin().await?;
    let (_, firm_id, _, _) = usable_link(&tx, raw_token, "CLIENT").await?;
    let firm = rows_json(
        &tx,
        "SELECT id::text AS id, name FROM global_catalog.firms WHERE id = $1",
        vec![firm_id.into()],
    )
    .await?
    .into_iter()
    .next()
    .ok_or(FirmError::Storage)?;
    tx.rollback().await?;
    Ok(firm)
}

async fn insert_attachment(
    tx: &DatabaseTransaction,
    firm_id: Uuid,
    tenant_id: Uuid,
    actor: Uuid,
    highest_role: &str,
) -> Result<(), FirmError> {
    if attachment(tx, firm_id, tenant_id).await?.is_some() {
        return Err(FirmError::Conflict(
            "this firm is already attached to the workspace",
        ));
    }
    tx.execute(sql(
        "INSERT INTO global_catalog.firm_clients (id, firm_id, tenant_id, highest_role, attached_by) \
         VALUES ($1, $2, $3, $4, $5)",
        vec![
            Uuid::new_v4().into(),
            firm_id.into(),
            tenant_id.into(),
            highest_role.into(),
            actor.into(),
        ],
    ))
    .await?;
    audit(
        tx,
        firm_id,
        Some(tenant_id),
        actor,
        None,
        "CLIENT_ATTACHED",
        json!({ "highest_role": highest_role }),
    )
    .await?;
    Ok(())
}

/// Attach the firm behind a CLIENT link to a workspace the caller owns,
/// choosing the highest role the firm's people may hold there. A caller who
/// does not own the workspace is refused as [`refusal::NOT_WORKSPACE_OWNER`],
/// and a link that cannot be used with one of the link codes in [`refusal`].
pub async fn attach_with_link(
    registry: &DbRegistry,
    owner: Uuid,
    tenant_id: Uuid,
    raw_token: &str,
    highest_role: &str,
) -> Result<Value, FirmError> {
    check_client_role(highest_role)?;
    let tx = registry.catalog.begin().await?;
    if !owns_workspace(&tx, tenant_id, owner).await? {
        return Err(refusal::not_workspace_owner());
    }
    let (link_id, firm_id, _, _) = usable_link(&tx, raw_token, "CLIENT").await?;
    insert_attachment(&tx, firm_id, tenant_id, owner, highest_role).await?;
    spend_link(&tx, link_id, owner).await?;
    tx.commit().await?;
    Ok(json!({
        "firm_id": firm_id.to_string(),
        "tenant_id": tenant_id.to_string(),
        "highest_role": highest_role,
    }))
}

/// Attach the caller's own firm to a workspace the caller owns: a workspace a
/// partner or manager created for a client. The highest role starts at
/// FINANCE_MANAGER; ownership passes to the client through the owner invite
/// ([`pass_ownership`]).
pub async fn attach_own(
    registry: &DbRegistry,
    actor: Uuid,
    firm_id: Uuid,
    tenant_id: Uuid,
) -> Result<Value, FirmError> {
    let tx = registry.catalog.begin().await?;
    require_role(&tx, firm_id, actor, &["PARTNER", "MANAGER"]).await?;
    if !owns_workspace(&tx, tenant_id, actor).await? {
        return Err(FirmError::Forbidden);
    }
    insert_attachment(&tx, firm_id, tenant_id, actor, "FINANCE_MANAGER").await?;
    tx.execute(sql(
        "UPDATE global_catalog.firm_clients c SET created_by_firm = TRUE \
          WHERE c.firm_id = $1 AND c.tenant_id = $2 AND c.status = 'ACTIVE' \
            AND EXISTS (SELECT 1 FROM global_catalog.tenants t \
                         LEFT JOIN global_catalog.legal_entity_directory e ON e.tenant_id = t.id \
                         LEFT JOIN global_catalog.provisioning_operations o \
                                ON o.id = e.provisioning_operation_id \
                        WHERE t.id = $2 AND $3 IN (t.provisioning_owner, o.requester_identity))",
        vec![firm_id.into(), tenant_id.into(), actor.into()],
    ))
    .await?;
    // The client may have been made an owner first.
    pass_ownership(&tx, tenant_id).await?;
    tx.commit().await?;
    Ok(json!({
        "firm_id": firm_id.to_string(),
        "tenant_id": tenant_id.to_string(),
        "highest_role": "FINANCE_MANAGER",
    }))
}

/// Let the firm's people go from a workspace one of them created, once somebody
/// outside the firm owns it (requirement 2.3). Whatever they held of their own
/// becomes the firm's, under the client's ceiling, so ending the firm ends it;
/// somebody who has left the firm keeps nothing, and the invitations they had
/// open are withdrawn. Happens once for an attachment, in the transaction that
/// makes the client an owner; anything else calls it to no effect.
pub(crate) async fn pass_ownership(
    tx: &DatabaseTransaction,
    tenant_id: Uuid,
) -> Result<(), FirmError> {
    let waiting = tx
        .query_all(sql(
            "SELECT firm_id, highest_role FROM global_catalog.firm_clients \
             WHERE tenant_id = $1 AND status = 'ACTIVE' AND created_by_firm \
               AND handed_over_at IS NULL ORDER BY firm_id FOR UPDATE",
            vec![tenant_id.into()],
        ))
        .await?;
    for row in waiting {
        let firm_id: Uuid = row.try_get("", "firm_id")?;
        let highest: String = row.try_get("", "highest_role")?;
        let client = tx
            .query_one(sql(
                "SELECT m.user_id FROM global_catalog.entity_memberships m \
                 JOIN global_catalog.legal_entity_directory e ON e.entity_id = m.entity_id \
                 WHERE e.tenant_id = $1 AND m.status = 'ACTIVE' AND m.firm_id IS NULL \
                   AND m.user_id IS NOT NULL \
                   AND m.role = 'COMPANY_OWNER'::global_catalog.user_role \
                   AND NOT EXISTS (SELECT 1 FROM global_catalog.firm_members f \
                                    WHERE f.firm_id = $2 AND f.user_id = m.user_id) \
                 ORDER BY m.updated_at, m.id LIMIT 1",
                vec![tenant_id.into(), firm_id.into()],
            ))
            .await?;
        let Some(client) = client else {
            continue;
        };
        let client: Uuid = client.try_get("", "user_id")?;
        let held = tx
            .query_all(sql(
                "SELECT m.id, m.user_id, m.role::text AS role, m.custom_role_id, \
                        m.granted_scopes, (f.status = 'ACTIVE') AS in_firm \
                 FROM global_catalog.entity_memberships m \
                 JOIN global_catalog.legal_entity_directory e ON e.entity_id = m.entity_id \
                 JOIN global_catalog.firm_members f ON f.firm_id = $1 AND f.user_id = m.user_id \
                 WHERE e.tenant_id = $2 AND m.status = 'ACTIVE' AND m.firm_id IS NULL \
                 ORDER BY m.id FOR UPDATE OF m",
                vec![firm_id.into(), tenant_id.into()],
            ))
            .await?;
        for person in &held {
            let user: Uuid = person.try_get("", "user_id")?;
            let from: String = person.try_get("", "role")?;
            let mut role = from.clone();
            let mut custom: Option<Uuid> = person.try_get("", "custom_role_id")?;
            let mut scopes: Vec<String> = person.try_get("", "granted_scopes")?;
            if !fits(tx, tenant_id, &role, custom, &scopes, &highest).await? {
                (role, custom, scopes) = (highest.clone(), None, default_scopes(&highest));
            }
            let stays = person.try_get::<bool>("", "in_firm")?;
            tx.execute(sql(
                "UPDATE global_catalog.entity_memberships \
                    SET role = $2::global_catalog.user_role, granted_scopes = $3, \
                        custom_role_id = $4, firm_id = $5, \
                        status = CASE WHEN $6 THEN status \
                                      ELSE 'ENDED'::global_catalog.membership_status END, \
                        authorization_version = authorization_version + 1, \
                        version = version + 1, updated_at = NOW() \
                  WHERE id = $1",
                vec![
                    person.try_get::<Uuid>("", "id")?.into(),
                    role.clone().into(),
                    scopes.clone().into(),
                    custom.into(),
                    firm_id.into(),
                    stays.into(),
                ],
            ))
            .await?;
            if stays {
                tx.execute(sql(
                    "UPDATE global_catalog.tenant_assignments \
                        SET assigned_role = $3::global_catalog.user_role, granted_scopes = $4, \
                            firm_id = $5 \
                      WHERE user_id = $1 AND tenant_id = $2",
                    vec![
                        user.into(),
                        tenant_id.into(),
                        role.clone().into(),
                        scopes.into(),
                        firm_id.into(),
                    ],
                ))
                .await?;
            } else {
                tx.execute(sql(
                    "DELETE FROM global_catalog.tenant_assignments \
                     WHERE user_id = $1 AND tenant_id = $2",
                    vec![user.into(), tenant_id.into()],
                ))
                .await?;
                crate::enterprise::api_keys::end_made_by(tx, tenant_id, user, client).await?;
            }
            // The workspace's own log says it too: its owner reads that one.
            workspace_members::audit(
                tx,
                tenant_id,
                Some(client),
                Some(user),
                if stays {
                    "MEMBER_ROLE_CHANGED"
                } else {
                    "MEMBER_ENDED"
                },
                json!({ "from": from, "to": role, "firm_id": firm_id.to_string() }),
            )
            .await?;
        }
        let withdrawn = tx
            .execute(sql(
                "UPDATE global_catalog.workspace_invite_links l SET revoked_at = NOW() \
                  WHERE l.tenant_id = $1 AND l.accepted_at IS NULL AND l.revoked_at IS NULL \
                    AND EXISTS (SELECT 1 FROM global_catalog.firm_members f \
                                 WHERE f.firm_id = $2 AND f.user_id = l.created_by)",
                vec![tenant_id.into(), firm_id.into()],
            ))
            .await?
            .rows_affected();
        tx.execute(sql(
            "UPDATE global_catalog.firm_clients SET handed_over_at = NOW() \
             WHERE firm_id = $1 AND tenant_id = $2 AND status = 'ACTIVE'",
            vec![firm_id.into(), tenant_id.into()],
        ))
        .await?;
        audit(
            tx,
            firm_id,
            Some(tenant_id),
            client,
            None,
            "OWNERSHIP_PASSED",
            json!({ "people": held.len(), "invitations_withdrawn": withdrawn }),
        )
        .await?;
    }
    Ok(())
}

/// The firms attached to a workspace, for its owner. `direct` lists the firm's
/// people who hold a membership of their own, which ending the firm leaves as it
/// is (requirement 2.5): the owner ends those in the member list.
pub async fn firms_of_workspace(
    registry: &DbRegistry,
    owner: Uuid,
    tenant_id: Uuid,
) -> Result<Vec<Value>, FirmError> {
    if !owns_workspace(&registry.catalog, tenant_id, owner).await? {
        return Err(FirmError::Forbidden);
    }
    rows_json(
        &registry.catalog,
        "SELECT f.id::text AS firm_id, f.name, c.highest_role, c.attached_at, \
                (SELECT count(*) FROM global_catalog.tenant_assignments ta \
                  WHERE ta.firm_id = c.firm_id AND ta.tenant_id = c.tenant_id)::int AS people, \
                COALESCE((SELECT jsonb_agg(jsonb_build_object( \
                                   'membership_id', m.id, 'user_id', m.user_id, \
                                   'role', m.role::text) ORDER BY m.created_at, m.id) \
                            FROM global_catalog.entity_memberships m \
                            JOIN global_catalog.legal_entity_directory e \
                              ON e.entity_id = m.entity_id \
                            JOIN global_catalog.firm_members p \
                              ON p.firm_id = c.firm_id AND p.user_id = m.user_id \
                           WHERE e.tenant_id = c.tenant_id AND m.status = 'ACTIVE' \
                             AND m.firm_id IS NULL AND m.user_id <> $2), '[]'::jsonb) AS direct \
         FROM global_catalog.firm_clients c \
         JOIN global_catalog.firms f ON f.id = c.firm_id \
         WHERE c.tenant_id = $1 AND c.status = 'ACTIVE' ORDER BY c.attached_at",
        vec![tenant_id.into(), owner.into()],
    )
    .await
}

/// Whether what a member holds, a built-in role or the workspace's own, and
/// the scopes granted with it, is within `highest`.
async fn fits(
    tx: &DatabaseTransaction,
    tenant_id: Uuid,
    role: &str,
    custom: Option<Uuid>,
    scopes: &[String],
    highest: &str,
) -> Result<bool, FirmError> {
    let allowed = default_scopes(highest);
    if !scopes.iter().all(|s| allowed.contains(s)) {
        return Ok(false);
    }
    Ok(match custom {
        Some(id) => {
            let role = crate::enterprise::roles::shared(tx, tenant_id, id).await?;
            custom_within(&role.capabilities, &role.extra_scopes, highest)
        }
        None => role_within(role, highest),
    })
}

/// Change the highest role, by the workspace's owner. Assignments above the
/// new ceiling are lowered to it in the same transaction.
pub async fn set_highest_role(
    registry: &DbRegistry,
    owner: Uuid,
    firm_id: Uuid,
    tenant_id: Uuid,
    highest_role: &str,
) -> Result<u64, FirmError> {
    check_client_role(highest_role)?;
    let tx = registry.catalog.begin().await?;
    if !owns_workspace(&tx, tenant_id, owner).await? {
        return Err(FirmError::Forbidden);
    }
    let previous = attachment(&tx, firm_id, tenant_id)
        .await?
        .ok_or(FirmError::NotFound)?;
    tx.execute(sql(
        "UPDATE global_catalog.firm_clients SET highest_role = $3 \
         WHERE firm_id = $1 AND tenant_id = $2 AND status = 'ACTIVE'",
        vec![firm_id.into(), tenant_id.into(), highest_role.into()],
    ))
    .await?;
    // Lower what no longer fits. The roles are few: check each in Rust so the
    // rule is `role_within` and nothing else.
    let held = tx
        .query_all(sql(
            "SELECT m.id, m.user_id, m.role::text AS role, m.custom_role_id, m.granted_scopes \
             FROM global_catalog.entity_memberships m \
             JOIN global_catalog.legal_entity_directory e ON e.entity_id = m.entity_id \
             WHERE m.firm_id = $1 AND e.tenant_id = $2 AND m.status = 'ACTIVE' FOR UPDATE OF m",
            vec![firm_id.into(), tenant_id.into()],
        ))
        .await?;
    let scopes = default_scopes(highest_role);
    let mut lowered = 0u64;
    for row in held {
        let role: String = row.try_get("", "role")?;
        let custom: Option<Uuid> = row.try_get("", "custom_role_id")?;
        let granted: Vec<String> = row.try_get("", "granted_scopes")?;
        if fits(&tx, tenant_id, &role, custom, &granted, highest_role).await? {
            continue;
        }
        let membership: Uuid = row.try_get("", "id")?;
        let user: Uuid = row.try_get("", "user_id")?;
        tx.execute(sql(
            "UPDATE global_catalog.entity_memberships \
                SET role = $2::global_catalog.user_role, granted_scopes = $3, \
                    custom_role_id = NULL, authorization_version = authorization_version + 1, version = version + 1, \
                    updated_at = NOW() \
              WHERE id = $1",
            vec![
                membership.into(),
                highest_role.into(),
                scopes.clone().into(),
            ],
        ))
        .await?;
        tx.execute(sql(
            "UPDATE global_catalog.tenant_assignments \
                SET assigned_role = $4::global_catalog.user_role, granted_scopes = $5 \
              WHERE firm_id = $1 AND tenant_id = $2 AND user_id = $3",
            vec![
                firm_id.into(),
                tenant_id.into(),
                user.into(),
                highest_role.into(),
                scopes.clone().into(),
            ],
        ))
        .await?;
        lowered += 1;
    }
    audit(
        &tx,
        firm_id,
        Some(tenant_id),
        owner,
        None,
        "CLIENT_CEILING_CHANGED",
        json!({ "from": previous, "to": highest_role, "assignments_lowered": lowered }),
    )
    .await?;
    tx.commit().await?;
    Ok(lowered)
}

/// End a firm's attachment to a workspace: by the workspace's owner, or by a
/// PARTNER of the firm. Every membership held through the firm in that
/// workspace ends in the same transaction; no other membership is touched.
pub async fn end_client(
    registry: &DbRegistry,
    actor: Uuid,
    firm_id: Uuid,
    tenant_id: Uuid,
) -> Result<u64, FirmError> {
    let tx = registry.catalog.begin().await?;
    let owner = owns_workspace(&tx, tenant_id, actor).await?;
    let partner = matches!(
        firm_role(&tx, firm_id, actor).await.as_deref(),
        Ok("PARTNER")
    );
    if !owner && !partner {
        // Neither side: say nothing about whether the attachment exists.
        return Err(FirmError::NotFound);
    }
    attachment(&tx, firm_id, tenant_id)
        .await?
        .ok_or(FirmError::NotFound)?;
    // A client who became an owner before ownership was recorded as passing.
    pass_ownership(&tx, tenant_id).await?;
    tx.execute(sql(
        "UPDATE global_catalog.firm_clients \
            SET status = 'ENDED', ended_by = $3, ended_at = NOW() \
          WHERE firm_id = $1 AND tenant_id = $2 AND status = 'ACTIVE'",
        vec![firm_id.into(), tenant_id.into(), actor.into()],
    ))
    .await?;
    let ended = end_firm_memberships(&tx, actor, firm_id, Some(tenant_id), None).await?;
    // With no firm left, the workspace's summary is nobody's to see.
    tx.execute(sql(
        "DELETE FROM global_catalog.firm_client_summary s \
          WHERE s.tenant_id = $1 AND NOT EXISTS ( \
                SELECT 1 FROM global_catalog.firm_clients c \
                 WHERE c.tenant_id = s.tenant_id AND c.status = 'ACTIVE')",
        vec![tenant_id.into()],
    ))
    .await?;
    audit(
        &tx,
        firm_id,
        Some(tenant_id),
        actor,
        None,
        "CLIENT_ENDED",
        json!({ "by": if owner { "owner" } else { "firm" }, "memberships_ended": ended }),
    )
    .await?;
    tx.commit().await?;
    Ok(ended)
}

// ---------------------------------------------------------------------------
// putting staff on clients
// ---------------------------------------------------------------------------

/// Put a firm member on an attached client with a workspace role, or change
/// the role they hold there through the firm.
///
/// Refused when the role can do anything the client's highest role cannot, and
/// when the person already holds a membership in the workspace that does not
/// come from this firm (that membership is left as it is).
pub async fn assign(
    registry: &DbRegistry,
    actor: Uuid,
    firm_id: Uuid,
    tenant_id: Uuid,
    user: Uuid,
    role: &str,
) -> Result<(), FirmError> {
    place(registry, actor, firm_id, tenant_id, user, Place::Role(role)).await
}

/// [`assign`] with a role the client's workspace defined.
pub async fn assign_custom(
    registry: &DbRegistry,
    actor: Uuid,
    firm_id: Uuid,
    tenant_id: Uuid,
    user: Uuid,
    role_id: Uuid,
) -> Result<(), FirmError> {
    place(
        registry,
        actor,
        firm_id,
        tenant_id,
        user,
        Place::Custom(role_id),
    )
    .await
}

/// The client's own roles that this firm's people may hold, for a PARTNER or
/// MANAGER choosing one.
pub async fn custom_roles(
    registry: &DbRegistry,
    actor: Uuid,
    firm_id: Uuid,
    tenant_id: Uuid,
) -> Result<Vec<Value>, FirmError> {
    let tx = registry.catalog.begin().await?;
    require_role(&tx, firm_id, actor, &["PARTNER", "MANAGER"]).await?;
    let highest = attachment(&tx, firm_id, tenant_id)
        .await?
        .ok_or(FirmError::NotFound)?;
    let roles = crate::enterprise::roles::active(&tx, tenant_id).await?;
    Ok(roles
        .iter()
        .filter(|role| custom_within(&role.capabilities, &role.extra_scopes, &highest))
        .map(|role| {
            json!({
                "id": role.id.to_string(),
                "name": role.name,
                "description": role.description,
                "capabilities": role.capabilities,
            })
        })
        .collect())
}

enum Place<'a> {
    Role(&'a str),
    Custom(Uuid),
}

async fn place(
    registry: &DbRegistry,
    actor: Uuid,
    firm_id: Uuid,
    tenant_id: Uuid,
    user: Uuid,
    wanted: Place<'_>,
) -> Result<(), FirmError> {
    if let Place::Role(role) = wanted {
        check_client_role(role)?;
    }
    let tx = registry.catalog.begin().await?;
    require_role(&tx, firm_id, actor, &["PARTNER", "MANAGER"]).await?;
    // The person must be in the firm, and stay in it until this is done: taking
    // them out of the firm ends the memberships it finds.
    tx.query_one(sql(
        "SELECT 1 AS one FROM global_catalog.firm_members \
         WHERE firm_id = $1 AND user_id = $2 AND status = 'ACTIVE' FOR SHARE",
        vec![firm_id.into(), user.into()],
    ))
    .await?
    .ok_or(FirmError::Invalid("that person is not in the firm"))?;
    let highest = attachment(&tx, firm_id, tenant_id)
        .await?
        .ok_or(FirmError::NotFound)?;
    let (role, scopes, custom_role_id) = match wanted {
        Place::Role(role) => {
            if !role_within(role, &highest) {
                return Err(FirmError::Forbidden);
            }
            (role, default_scopes(role), None)
        }
        Place::Custom(id) => {
            let custom = crate::enterprise::roles::shared(&tx, tenant_id, id).await?;
            if !custom_within(&custom.capabilities, &custom.extra_scopes, &highest) {
                return Err(FirmError::Forbidden);
            }
            (BASE_OF_CHOSEN, custom.scopes(), Some(id))
        }
    };
    let entity = tx
        .query_one(sql(
            "SELECT entity_id FROM global_catalog.legal_entity_directory \
             WHERE tenant_id = $1 AND status = 'ACTIVE'",
            vec![tenant_id.into()],
        ))
        .await?
        .map(|r| r.try_get::<Uuid>("", "entity_id"))
        .transpose()?
        .ok_or(FirmError::Conflict("workspace is not ready"))?;
    let existing = tx
        .query_one(sql(
            "SELECT id, status::text AS status, firm_id FROM global_catalog.entity_memberships \
             WHERE entity_id = $1 AND user_id = $2 FOR UPDATE",
            vec![entity.into(), user.into()],
        ))
        .await?;
    if let Some(row) = &existing {
        let active = row.try_get::<String>("", "status")? == "ACTIVE";
        let from: Option<Uuid> = row.try_get("", "firm_id")?;
        if active && from != Some(firm_id) {
            return Err(FirmError::Conflict(
                "that person is already a member of the workspace",
            ));
        }
    }
    // The compat assignment first (the perimeter reads it), then the
    // membership finance resolves through, as an accepted invite does.
    tx.execute(sql(
        "DELETE FROM global_catalog.tenant_assignments WHERE user_id = $1 AND tenant_id = $2",
        vec![user.into(), tenant_id.into()],
    ))
    .await?;
    tx.execute(sql(
        "INSERT INTO global_catalog.tenant_assignments \
         (user_id, tenant_id, assigned_role, granted_scopes, firm_id) \
         VALUES ($1, $2, $3::global_catalog.user_role, $4, $5)",
        vec![
            user.into(),
            tenant_id.into(),
            role.into(),
            scopes.clone().into(),
            firm_id.into(),
        ],
    ))
    .await?;
    match existing {
        Some(row) => {
            let membership: Uuid = row.try_get("", "id")?;
            tx.execute(sql(
                "UPDATE global_catalog.entity_memberships \
                    SET status = 'ACTIVE', role = $2::global_catalog.user_role, \
                        granted_scopes = $3, firm_id = $4, custom_role_id = $7, \
                        authorization_version = authorization_version + 1, \
                        version = version + 1, \
                        tenant_assignment_id = (SELECT id FROM global_catalog.tenant_assignments \
                                                 WHERE user_id = $5 AND tenant_id = $6), \
                        updated_at = NOW() \
                  WHERE id = $1",
                vec![
                    membership.into(),
                    role.into(),
                    scopes.clone().into(),
                    firm_id.into(),
                    user.into(),
                    tenant_id.into(),
                    custom_role_id.into(),
                ],
            ))
            .await?;
        }
        None => {
            tx.execute(sql(
                "INSERT INTO global_catalog.entity_memberships \
                 (entity_id, user_id, role, granted_scopes, tenant_assignment_id, firm_id, \
                  custom_role_id) \
                 SELECT $1, $2, $3::global_catalog.user_role, $4, ta.id, $5, $7 \
                 FROM global_catalog.tenant_assignments ta \
                 WHERE ta.user_id = $2 AND ta.tenant_id = $6",
                vec![
                    entity.into(),
                    user.into(),
                    role.into(),
                    scopes.clone().into(),
                    firm_id.into(),
                    tenant_id.into(),
                    custom_role_id.into(),
                ],
            ))
            .await?;
        }
    }
    audit(
        &tx,
        firm_id,
        Some(tenant_id),
        actor,
        Some(user),
        "STAFF_ASSIGNED",
        json!({ "role": role, "custom_role_id": custom_role_id.map(|id| id.to_string()) }),
    )
    .await?;
    tx.commit().await?;
    Ok(())
}

/// Take a firm member off a client.
pub async fn unassign(
    registry: &DbRegistry,
    actor: Uuid,
    firm_id: Uuid,
    tenant_id: Uuid,
    user: Uuid,
) -> Result<(), FirmError> {
    let tx = registry.catalog.begin().await?;
    require_role(&tx, firm_id, actor, &["PARTNER", "MANAGER"]).await?;
    let ended = end_firm_memberships(&tx, actor, firm_id, Some(tenant_id), Some(user)).await?;
    if ended == 0 {
        return Err(FirmError::NotFound);
    }
    audit(
        &tx,
        firm_id,
        Some(tenant_id),
        actor,
        Some(user),
        "STAFF_UNASSIGNED",
        json!({}),
    )
    .await?;
    tx.commit().await?;
    Ok(())
}

// ---------------------------------------------------------------------------
// seeing clients
// ---------------------------------------------------------------------------

/// The firm's clients as the caller may see them: every attached client for a
/// PARTNER or MANAGER, the clients they are assigned to for STAFF. Each row
/// has the caller's own workspace role there (if any), who from the firm is on
/// it, and the worker's summary ([`summary`]): counts, dates, states and
/// totals only, `null` until the worker has read the workspace once.
pub async fn clients(
    registry: &DbRegistry,
    firm_id: Uuid,
    viewer: Uuid,
) -> Result<Vec<Value>, FirmError> {
    let role = firm_role(&registry.catalog, firm_id, viewer).await?;
    let all = role != "STAFF";
    let mut clients = rows_json(
        &registry.catalog,
        "SELECT c.tenant_id::text AS tenant_id, t.name, c.highest_role, c.attached_at, \
                (SELECT ta.assigned_role::text FROM global_catalog.tenant_assignments ta \
                  WHERE ta.tenant_id = c.tenant_id AND ta.user_id = $2) AS your_role, \
                (SELECT count(*) FROM global_catalog.tenant_assignments ta \
                  WHERE ta.tenant_id = c.tenant_id AND ta.firm_id = c.firm_id)::int AS people \
         FROM global_catalog.firm_clients c \
         JOIN global_catalog.tenants t ON t.id = c.tenant_id \
         WHERE c.firm_id = $1 AND c.status = 'ACTIVE' \
           AND ($3 OR EXISTS (SELECT 1 FROM global_catalog.tenant_assignments ta \
                               WHERE ta.tenant_id = c.tenant_id AND ta.user_id = $2 \
                                 AND ta.firm_id = c.firm_id)) \
         ORDER BY t.name, c.tenant_id",
        vec![firm_id.into(), viewer.into(), all.into()],
    )
    .await?;
    // Only the rows the caller may see are given a summary.
    let mut summaries = summary::for_firm(&registry.catalog, firm_id).await?;
    for client in &mut clients {
        let found = client["tenant_id"]
            .as_str()
            .and_then(|tenant| summaries.remove(tenant))
            .unwrap_or(Value::Null);
        client["summary"] = found;
    }
    Ok(clients)
}

/// Who from the firm is on one client, for a PARTNER or MANAGER.
pub async fn assignments(
    registry: &DbRegistry,
    firm_id: Uuid,
    viewer: Uuid,
    tenant_id: Uuid,
) -> Result<Vec<Value>, FirmError> {
    require_role(&registry.catalog, firm_id, viewer, &["PARTNER", "MANAGER"]).await?;
    rows_json(
        &registry.catalog,
        "SELECT ta.user_id::text AS user_id, ta.assigned_role::text AS role, m.label, m.firm_role, \
                (SELECT r.name FROM global_catalog.entity_memberships em \
                   JOIN global_catalog.workspace_roles r ON r.id = em.custom_role_id \
                  WHERE em.tenant_assignment_id = ta.id) AS custom_role_name, \
                (SELECT em.custom_role_id::text FROM global_catalog.entity_memberships em \
                  WHERE em.tenant_assignment_id = ta.id) AS custom_role_id \
         FROM global_catalog.tenant_assignments ta \
         JOIN global_catalog.firm_members m ON m.firm_id = ta.firm_id AND m.user_id = ta.user_id \
         WHERE ta.firm_id = $1 AND ta.tenant_id = $2 ORDER BY ta.created_at, ta.user_id",
        vec![firm_id.into(), tenant_id.into()],
    )
    .await
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    #[test]
    fn the_owner_role_is_never_a_firms_to_hold() {
        assert!(!CLIENT_ROLES.contains(&"COMPANY_OWNER"));
        assert!(!role_within("COMPANY_OWNER", "FINANCE_MANAGER"));
        assert!(!role_within("FINANCE_MANAGER", "COMPANY_OWNER"));
        assert!(!role_within("nobody", "FINANCE_MANAGER"));
    }

    #[test]
    fn a_finance_manager_ceiling_admits_every_client_role() {
        for role in CLIENT_ROLES {
            assert!(role_within(role, "FINANCE_MANAGER"), "{role}");
            assert!(role_within(role, role), "{role} within itself");
        }
        // An auditor ceiling admits only reading roles.
        assert!(!role_within("FINANCE_MANAGER", "EXTERNAL_AUDITOR"));
        assert!(!role_within("DATA_ENTRY", "EXTERNAL_AUDITOR"));
        assert!(!role_within("CA_PARTNER", "EXTERNAL_AUDITOR"));
        assert!(!role_within("FINANCE_MANAGER", "DATA_ENTRY"));
    }

    /// The whole table, written out: a row is the highest role a client set,
    /// a column the role being assigned. `packages/api-client/src/firm.ts`
    /// (`WITHIN`) offers exactly these, so a change here must change it too.
    #[test]
    fn the_ceiling_table_is_what_the_clients_offer() {
        // Columns: FINANCE_MANAGER, DATA_ENTRY, EXTERNAL_AUDITOR, CA_PARTNER.
        let table: [(&str, [bool; 4]); 4] = [
            ("FINANCE_MANAGER", [true, true, true, true]),
            ("DATA_ENTRY", [false, true, false, false]),
            ("EXTERNAL_AUDITOR", [false, false, true, false]),
            ("CA_PARTNER", [false, false, true, true]),
        ];
        let columns = [
            "FINANCE_MANAGER",
            "DATA_ENTRY",
            "EXTERNAL_AUDITOR",
            "CA_PARTNER",
        ];
        assert_eq!(CLIENT_ROLES, &columns[..]);
        for (highest, row) in table {
            for (role, allowed) in columns.iter().zip(row) {
                assert_eq!(
                    role_within(role, highest),
                    allowed,
                    "{role} under a {highest} ceiling"
                );
            }
        }
    }

    proptest! {
        /// Property 1 (ceiling): for any workspace role and any highest role,
        /// an assignment is allowed exactly when the role's capability set is
        /// contained in the highest role's.
        ///
        /// Validates: Requirements 3.2, 3.5.
        #[test]
        fn p1_a_role_fits_exactly_when_its_capabilities_are_contained(
            role in proptest::sample::select(CLIENT_ROLES),
            highest in proptest::sample::select(CLIENT_ROLES),
        ) {
            let held = capabilities_for(role, &default_scopes(role));
            let allowed = capabilities_for(highest, &default_scopes(highest));
            let contained = held.iter().all(|c| allowed.contains(c));
            prop_assert_eq!(role_within(role, highest), contained);
            // Containment is transitive: whatever fits under `role` fits under
            // any ceiling `role` itself fits under.
            if contained {
                for lower in CLIENT_ROLES {
                    if role_within(lower, role) {
                        prop_assert!(role_within(lower, highest));
                    }
                }
            }
        }
    }
}
