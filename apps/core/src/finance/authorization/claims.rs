//! Operation-bound authorization claims + revocation semantics (§19.1,
//! contracts/v1/authorization-claims.md).
//!
//! A claim is a short-lived, single-operation row in the CATALOG database
//! binding (principal, entity, book, action, payload_digest, expiry) and
//! pinning the `entity_memberships.authorization_version` it was minted
//! under. It is not a reusable bearer permission: one acceptance consumes
//! it; expiry bounds it; revocation linearizes against it.
//!
//! THE CATALOG-SIDE LINEARIZATION POINT — explicitly:
//!
//! ```text
//!   mint/accept transactions take  SELECT … FROM entity_memberships
//!                                   WHERE id = $membership  FOR UPDATE
//! ```
//!
//! `entity_memberships` is the catalog authority row: every
//! authority-affecting write (membership END/SUSPEND, role or scope change)
//! is an UPDATE on that row, so it serializes with the claim tx's
//! `FOR UPDATE` lock on the same row. Whichever catalog transaction commits
//! first wins:
//!
//! - revocation commits first → the claim tx re-reads the row under the
//!   lock and sees status≠ACTIVE or authorization_version moved → mint
//!   never issues / accept denies the claim;
//! - the claim tx commits first → the claim is minted/accepted under the
//!   still-current authority; revocation landing afterward stops only
//!   UNCLAIMED future work, never the proven accepted claim.
//!
//! This is a catalog-only serialization — no cross-database transaction is
//! claimed (ADR-0007, §19.1 line 937). The tenant command transaction is a
//! separate commit that happens only after the claim has been accepted.
//!
//! Anti-abuse: mint is serialized per (principal, entity) on a catalog
//! advisory xact lock (same pattern as `identity::provisioning`), and the
//! number of outstanding unexpired claims per (principal, entity) is bound
//! by [`MAX_OUTSTANDING_CLAIMS`] — a claim flood is rejected at insert.

use chrono::Utc;
use sea_orm::{ConnectionTrait, DatabaseTransaction, Statement, TransactionTrait};
use uuid::Uuid;

use crate::db::DbRegistry;

use super::error::AuthorizationError;
use super::types::{
    parse_claim_row, AuthorizationClaim, ClaimState, Principal, ResolvedExecutionContext,
};

/// Default claim lifetime — short-lived per §19.1.
pub const CLAIM_TTL_SECS: i64 = 120;

/// Bound on unexpired outstanding claims per (principal, entity) — the
/// rate limit on claim creation (§19.1 "rate-limit claim creation").
pub const MAX_OUTSTANDING_CLAIMS: i64 = 32;

/// What a claim authorizes — recorded immutably at mint.
#[derive(Debug, Clone)]
pub struct ClaimBinding {
    /// The operation identity (e.g. `ledger.journal_entry.post`).
    pub action: String,
    /// 64-hex sha256 of the canonical command payload — the claim
    /// authorizes exactly this payload shape.
    pub payload_digest: String,
    /// Book scope — must equal the resolved context's book scope.
    pub book_id: Option<Uuid>,
    /// Command identity already known at mint (optional); when set it is
    /// bound immutably and acceptance by another command id is denied.
    pub command_id: Option<Uuid>,
    /// Claim lifetime override; `None` → [`CLAIM_TTL_SECS`].
    pub ttl_secs: Option<i64>,
    pub correlation_id: Option<String>,
}

impl ClaimBinding {
    pub fn new(action: impl Into<String>, payload_digest: impl Into<String>) -> Self {
        Self {
            action: action.into(),
            payload_digest: payload_digest.into(),
            book_id: None,
            command_id: None,
            ttl_secs: None,
            correlation_id: None,
        }
    }

    fn validate(&self) -> Result<(), AuthorizationError> {
        let action_ok = !self.action.is_empty() && self.action.len() <= 128;
        let digest_ok = self.payload_digest.len() == 64
            && self
                .payload_digest
                .chars()
                .all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase());
        if !action_ok {
            return Err(AuthorizationError::forbidden("claim_action_invalid"));
        }
        if !digest_ok {
            return Err(AuthorizationError::forbidden("claim_digest_invalid"));
        }
        Ok(())
    }
}

const CLAIM_COLUMNS: &str = "id::text AS id, principal_kind, principal_id::text AS principal_id, \
     entity_id::text AS entity_id, tenant_id::text AS tenant_id, \
     membership_id::text AS membership_id, book_id::text AS book_id, action, \
     payload_digest, authorization_version, state::text AS state, channel, \
     correlation_id, bound_command_id::text AS bound_command_id, issued_at, \
     expires_at, accepted_at, accepted_command_id::text AS accepted_command_id, \
     version";

/// Mint a claim for `ctx` bound to `binding`.
///
/// One catalog transaction, serialized per (principal, entity):
/// advisory xact lock → membership row `FOR UPDATE` → outstanding-claim
/// bound → insert pinned to the membership's CURRENT version (the version
/// re-read under the lock, not the possibly-stale resolve-time one — mint
/// binds catalog truth).
///
/// The claim inherits the context's binding: principal, entity, tenant,
/// book scope, channel — the binding can narrow (the caller supplies
/// action/digest) but never widen.
pub async fn mint_claim(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    binding: &ClaimBinding,
) -> Result<AuthorizationClaim, AuthorizationError> {
    binding.validate()?;
    if binding.book_id.is_some() && binding.book_id != ctx.book_id() {
        // A claim can only bind the book scope the context resolved —
        // anything else would widen authority through the claim layer.
        return Err(AuthorizationError::forbidden("claim_scope_mismatch"));
    }
    if ctx.channel() == super::types::RequestChannel::Worker
        && !matches!(ctx.principal(), Principal::ServicePrincipal(_))
    {
        return Err(AuthorizationError::forbidden(
            "worker_requires_service_principal",
        ));
    }

    let tx = registry.catalog.begin().await?;
    // Per-(principal, entity) serialization for the outstanding bound —
    // an xact-scoped advisory lock, released on commit/rollback.
    tx.execute(Statement::from_sql_and_values(
        sea_orm::DatabaseBackend::Postgres,
        "SELECT pg_advisory_xact_lock(hashtextextended($1, 0))",
        [format!("authz-claim:{}:{}", ctx.principal().id(), ctx.entity_id()).into()],
    ))
    .await?;

    // Linearization: lock the authority row FOR UPDATE. A concurrent
    // revocation UPDATE on this row serializes here — whichever commits
    // first defines the order (see module docs). The row is re-verified
    // against the context so the claim binds catalog truth, never a
    // fabricated association.
    let Some(membership) = lock_membership(&tx, ctx.membership_id()).await? else {
        return Err(AuthorizationError::forbidden("membership_gone"));
    };
    if membership.entity_id != ctx.entity_id() || membership.subject_id() != ctx.principal().id() {
        return Err(AuthorizationError::forbidden("membership_binding_mismatch"));
    }
    if membership.status != "ACTIVE" {
        return Err(AuthorizationError::forbidden("membership_not_active"));
    }

    let outstanding: i64 = tx
        .query_one(Statement::from_sql_and_values(
            sea_orm::DatabaseBackend::Postgres,
            "SELECT COUNT(*)::bigint AS n FROM global_catalog.authorization_claims \
             WHERE principal_id=$1::uuid AND entity_id=$2::uuid \
             AND state='ISSUED' AND expires_at > NOW()",
            [
                ctx.principal().id().to_string().into(),
                ctx.entity_id().to_string().into(),
            ],
        ))
        .await?
        .map(|r| r.try_get("", "n"))
        .transpose()?
        .unwrap_or(0);
    if outstanding >= MAX_OUTSTANDING_CLAIMS {
        return Err(AuthorizationError::retryable("claim_outstanding_bound"));
    }

    let claim_id = Uuid::new_v4();
    tx.execute(Statement::from_sql_and_values(
        sea_orm::DatabaseBackend::Postgres,
        "INSERT INTO global_catalog.authorization_claims \
         (id, principal_kind, principal_id, entity_id, tenant_id, membership_id, \
          book_id, action, payload_digest, authorization_version, state, channel, \
          correlation_id, bound_command_id, expires_at) \
         VALUES ($1::uuid, $2, $3::uuid, $4::uuid, $5::uuid, $6::uuid, $7::uuid, \
          $8, $9, $10, 'ISSUED', $11, $12, $13::uuid, \
          NOW() + make_interval(secs => $14::double precision))",
        [
            claim_id.to_string().into(),
            ctx.principal().kind_str().into(),
            ctx.principal().id().to_string().into(),
            ctx.entity_id().to_string().into(),
            ctx.tenant_id().to_string().into(),
            ctx.membership_id().to_string().into(),
            binding.book_id.map(|b| b.to_string()).into(),
            binding.action.clone().into(),
            binding.payload_digest.clone().into(),
            membership.authorization_version.into(),
            ctx.channel().as_str().into(),
            binding
                .correlation_id
                .clone()
                .or_else(|| ctx.correlation_id().map(str::to_string))
                .into(),
            binding.command_id.map(|c| c.to_string()).into(),
            binding.ttl_secs.unwrap_or(CLAIM_TTL_SECS).into(),
        ],
    ))
    .await?;
    tx.commit().await?;

    get_claim(registry, claim_id)
        .await?
        .ok_or_else(|| AuthorizationError::dependency("claim_insert_readback"))
}

/// Accept a claim for `(command_id, action, payload_digest)` — the
/// acceptance linearization point.
///
/// The claim's recorded binding must equal the caller's asserted action +
/// digest — a claim minted for one operation can never be consumed for
/// another (replay/forgery check enforced by the kernel itself, not left
/// to caller discipline).
///
/// Wrapper owning the catalog transaction; the choreography inside
/// [`accept_claim_in_tx`] is identical (tests drive the caller-tx variant
/// to interleave revocation deterministically).
pub async fn accept_claim(
    registry: &DbRegistry,
    claim_id: Uuid,
    command_id: Uuid,
    action: &str,
    payload_digest: &str,
) -> Result<AuthorizationClaim, AuthorizationError> {
    let tx = registry.catalog.begin().await?;
    match accept_claim_in_tx(&tx, claim_id, command_id, action, payload_digest).await {
        Ok(claim) => {
            tx.commit().await?;
            Ok(claim)
        }
        Err(e) => {
            let _ = tx.rollback().await;
            Err(e)
        }
    }
}

/// Acceptance on a caller-owned catalog transaction.
///
/// 1. `FOR UPDATE` the claim row — concurrent accepts on the same claim
///    serialize; exactly one wins (single-use).
/// 2. Idempotent retry: already `ACCEPTED` by this command id returns the
///    claim (uncertain-commit recovery re-checks, never re-grants).
/// 3. `FOR UPDATE` the bound membership — the revocation serialization:
///    this read blocks behind an in-flight authority write and then sees
///    the post-revocation row (READ COMMITTED statement snapshot), so a
///    claim can never be accepted across a committed revocation.
/// 4. `ISSUED` + in-window + matching version + matching command binding →
///    `ACCEPTED`, binding `command_id` as the consumer.
pub async fn accept_claim_in_tx(
    tx: &DatabaseTransaction,
    claim_id: Uuid,
    command_id: Uuid,
    action: &str,
    payload_digest: &str,
) -> Result<AuthorizationClaim, AuthorizationError> {
    let claim = get_claim_in_tx(tx, claim_id, true).await?;
    if !super::types::binding_matches(&claim, action, payload_digest) {
        return Err(AuthorizationError::forbidden("claim_binding_mismatch"));
    }
    match claim.state {
        ClaimState::Accepted => {
            if claim.accepted_command_id == Some(command_id) {
                return Ok(claim);
            }
            return Err(AuthorizationError::forbidden("claim_already_consumed"));
        }
        ClaimState::Issued => {}
        _ => {
            return Err(AuthorizationError::forbidden("claim_terminal"));
        }
    }
    if claim.expires_at <= Utc::now() {
        return Err(AuthorizationError::forbidden("claim_expired"));
    }
    if let Some(bound) = claim.bound_command_id {
        if bound != command_id {
            return Err(AuthorizationError::forbidden("claim_command_mismatch"));
        }
    }

    let membership = lock_membership(tx, claim.membership_id).await?;
    match membership {
        None => return Err(AuthorizationError::forbidden("membership_gone")),
        Some(m) if m.status != "ACTIVE" => {
            return Err(AuthorizationError::forbidden("membership_revoked"));
        }
        Some(m) if m.authorization_version != claim.authorization_version => {
            return Err(AuthorizationError::forbidden("authority_version_moved"));
        }
        _ => {}
    }

    tx.execute(Statement::from_sql_and_values(
        sea_orm::DatabaseBackend::Postgres,
        "UPDATE global_catalog.authorization_claims \
         SET state='ACCEPTED', accepted_at=NOW(), accepted_command_id=$2::uuid, \
         version=version+1, updated_at=NOW() \
         WHERE id=$1::uuid AND state='ISSUED'",
        [claim_id.to_string().into(), command_id.to_string().into()],
    ))
    .await?;
    get_claim_in_tx(tx, claim_id, false).await
}

/// Read a claim row (no lock).
pub async fn get_claim(
    registry: &DbRegistry,
    claim_id: Uuid,
) -> Result<Option<AuthorizationClaim>, AuthorizationError> {
    let row = registry
        .catalog
        .query_one(Statement::from_sql_and_values(
            sea_orm::DatabaseBackend::Postgres,
            format!(
                "SELECT {CLAIM_COLUMNS} FROM global_catalog.authorization_claims WHERE id=$1::uuid"
            ),
            [claim_id.to_string().into()],
        ))
        .await?;
    row.map(|r| parse_claim_row(&r).map_err(AuthorizationError::dependency))
        .transpose()
}

/// The authority row under `FOR UPDATE` — the serialization the
/// linearization argument rests on. Mint re-verifies the full binding
/// (entity + subject); acceptance needs only status + version.
struct LockedMembership {
    status: String,
    authorization_version: i32,
    entity_id: Uuid,
    user_id: Option<Uuid>,
    service_principal_id: Option<Uuid>,
}

impl LockedMembership {
    fn subject_id(&self) -> Uuid {
        self.user_id
            .or(self.service_principal_id)
            .unwrap_or(Uuid::nil())
    }
}

async fn lock_membership(
    tx: &DatabaseTransaction,
    membership_id: Uuid,
) -> Result<Option<LockedMembership>, AuthorizationError> {
    let row = tx
        .query_one(Statement::from_sql_and_values(
            sea_orm::DatabaseBackend::Postgres,
            "SELECT status::text AS status, authorization_version, \
             entity_id::text AS entity_id, user_id::text AS user_id, \
             service_principal_id::text AS service_principal_id \
             FROM global_catalog.entity_memberships WHERE id=$1::uuid FOR UPDATE",
            [membership_id.to_string().into()],
        ))
        .await?;
    row.map(|r| -> Result<LockedMembership, AuthorizationError> {
        let uuid = |col: &str| -> Result<Option<Uuid>, AuthorizationError> {
            let s: Option<String> = r.try_get("", col)?;
            s.map(|v| {
                Uuid::parse_str(&v).map_err(|_| AuthorizationError::dependency("membership_decode"))
            })
            .transpose()
        };
        Ok(LockedMembership {
            status: r.try_get("", "status")?,
            authorization_version: r.try_get("", "authorization_version")?,
            entity_id: uuid("entity_id")?
                .ok_or_else(|| AuthorizationError::dependency("membership_entity_missing"))?,
            user_id: uuid("user_id")?,
            service_principal_id: uuid("service_principal_id")?,
        })
    })
    .transpose()
}

async fn get_claim_in_tx(
    tx: &DatabaseTransaction,
    claim_id: Uuid,
    for_update: bool,
) -> Result<AuthorizationClaim, AuthorizationError> {
    let suffix = if for_update { " FOR UPDATE" } else { "" };
    let row = tx
        .query_one(Statement::from_sql_and_values(
            sea_orm::DatabaseBackend::Postgres,
            format!(
                "SELECT {CLAIM_COLUMNS} FROM global_catalog.authorization_claims \
                 WHERE id=$1::uuid{suffix}"
            ),
            [claim_id.to_string().into()],
        ))
        .await?
        .ok_or_else(|| AuthorizationError::not_found("authorization_claims", claim_id))?;
    parse_claim_row(&row).map_err(AuthorizationError::dependency)
}
