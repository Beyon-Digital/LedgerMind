//! `core.accounts.upsert` — the canonical account-master write (RM-02
//! replacement for the retired `POST /api/v1/accounts` lane).
//!
//! Ported semantics (`accounting::service::upsert_account` +
//! `ledger::projections::apply_account_upsert`):
//! * `account_number` trimmed; the same three denials in the same
//!   order — unparseable `account_type`, empty number, empty name (the
//!   v1 `VALIDATION` failures; there is no validation code in the
//!   17-code vocabulary, so they surface as FORBIDDEN with a
//!   `field:reason` token like every sibling lane's spec rejects).
//! * insert-or-update by `account_number` inside `uow::execute` —
//!   envelope + claim + receipt + audit, never the `events` stream.
//! * master data only: `current_balance` is never written — a new row
//!   takes the column `DEFAULT 0.0000` (identical to the value the
//!   legacy projector wrote explicitly); the HC11-A balance freeze
//!   owns every balance write.
//! * the row id is the legacy lane's own deterministic hash
//!   (SHA-256 `{tenant_id}:{number}` → RFC-4122 v5 UUID — the exact
//!   formula `accounting::service::account_stream_id_for_tenant`
//!   used), so a canonical row's identity equals anything the seeded
//!   or user lanes ever produced for the same number.

use sea_orm::{ConnectionTrait, Statement};
use serde_json::{json, Value};
use uuid::Uuid;

use crate::accounting::types::AccountType;
use crate::db::DbRegistry;
use crate::finance::authorization::{capability, ResolvedExecutionContext};
use crate::finance::commands::envelope::{CommandEnvelope, CommandTarget, PostingScope};
use crate::finance::commands::types::BusinessId;
use crate::finance::commands::uow::{self, Execution};

use super::error::AccountsError;
use super::types::AccountUpsertSpec;

/// The mounted operation name — `core` because the account master is
/// the GL read-model domain (`reads/core/accounts`), not a lane domain;
/// `upsert` because one verb covers insert-or-update by number, exactly
/// like the legacy `upsert_account` it replaces.
pub const ACCOUNTS_UPSERT_OPERATION: &str = "core.accounts.upsert";

fn require(ctx: &ResolvedExecutionContext, cap: &str) -> Result<(), AccountsError> {
    if ctx.has_capability(cap) {
        Ok(())
    } else {
        Err(AccountsError::forbidden(format!("capability:{cap}")))
    }
}

fn envelope(
    ctx: &ResolvedExecutionContext,
    operation: &str,
    idempotency_key: &str,
    payload: Value,
    target: Option<CommandTarget>,
    posting: Option<PostingScope>,
) -> CommandEnvelope {
    CommandEnvelope {
        command_type: operation.to_string(),
        contract_version: 1,
        idempotency_key: idempotency_key.to_string(),
        entity_id: ctx.entity_id(),
        book_id: ctx.book_id(),
        target,
        payload,
        source_refs: vec![],
        correlation_id: ctx.correlation_id().map(str::to_string),
        causation_id: ctx.causation_id().map(str::to_string),
        approval_id: None,
        policy_revision: None,
        claim_id: None,
        posting,
    }
}

fn bid(kind: &str, id: impl std::fmt::Display) -> BusinessId {
    BusinessId {
        kind: kind.to_string(),
        id: id.to_string(),
    }
}

/// Same hash as the legacy lane's `account_stream_id_for_tenant` —
/// SHA-256 of `{tenant_id}:{number}` folded into an RFC-4122 v5 UUID, so
/// the canonical row id equals what either retired lane produced for the
/// same (tenant, number) — including rows seeded via ACCOUNT_UPSERT.
fn account_identity(tenant_id: &Uuid, account_number: &str) -> Uuid {
    use sha2::{Digest, Sha256};
    let mut hasher = Sha256::new();
    hasher.update(tenant_id.to_string().as_bytes());
    hasher.update(b":");
    hasher.update(account_number.trim().as_bytes());
    let digest = hasher.finalize();
    let mut bytes = [0u8; 16];
    bytes.copy_from_slice(&digest[..16]);
    bytes[6] = (bytes[6] & 0x0f) | 0x50; // version 5
    bytes[8] = (bytes[8] & 0x3f) | 0x80; // RFC 4122 variant
    Uuid::from_bytes(bytes)
}

/// `core.accounts.upsert` — insert-or-update one `chart_of_accounts` row
/// by number. `journal:post` capability (the `ledger:write` scope's
/// canonical posting capability — the gate the retired v1 route
/// enforced). Returns the stored row.
pub async fn upsert_account(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
    spec: &AccountUpsertSpec,
) -> Result<Execution, AccountsError> {
    require(ctx, capability::JOURNAL_POST)?;
    let spec = spec.clone();
    let env = envelope(
        ctx,
        ACCOUNTS_UPSERT_OPERATION,
        idempotency_key,
        json!({
            "account_number": spec.account_number,
            "account_name": spec.account_name,
            "account_type": spec.account_type,
            "is_active": spec.is_active,
        }),
        None,
        None,
    );
    uow::execute(registry, ctx, env, move |tx, inv| {
        Box::pin(async move {
            // The three v1 denials, same order: type parse, then number,
            // then name.
            let account_type = AccountType::parse(&spec.account_type).ok_or_else(|| {
                AccountsError::forbidden(format!("account_type:unknown:{}", spec.account_type))
            })?;
            let number = spec.account_number.trim().to_string();
            if number.is_empty() {
                return Err(AccountsError::forbidden("account_number:empty").into_command());
            }
            if spec.account_name.trim().is_empty() {
                return Err(AccountsError::forbidden("account_name:empty").into_command());
            }
            let account_id = account_identity(&inv.context.tenant_id(), &number);
            // Port of `projections::apply_account_upsert` minus the
            // `current_balance` write — the column `DEFAULT` supplies the
            // new-row zero; updates keep the stored flag on a NULL
            // `is_active` (COALESCE), exactly like the projector.
            let row = tx
                .query_one(Statement::from_sql_and_values(
                    sea_orm::DatabaseBackend::Postgres,
                    "INSERT INTO chart_of_accounts \
                     (id, account_number, account_name, account_type, is_active) \
                     VALUES ($1::uuid, $2::varchar, $3::varchar, $4::varchar, \
                             COALESCE($5::boolean, TRUE)) \
                     ON CONFLICT (account_number) DO UPDATE \
                     SET account_name = COALESCE($3::varchar, \
                             chart_of_accounts.account_name), \
                         account_type = COALESCE($4::varchar, \
                             chart_of_accounts.account_type), \
                         is_active = COALESCE($5::boolean, \
                             chart_of_accounts.is_active) \
                     RETURNING id::text AS id, is_active",
                    vec![
                        account_id.to_string().into(),
                        number.clone().into(),
                        spec.account_name.clone().into(),
                        account_type.as_str().into(),
                        spec.is_active.into(),
                    ],
                ))
                .await
                .map_err(AccountsError::storage)?
                .ok_or_else(|| AccountsError::dependency("upsert_returned_no_row"))?;
            let stored_id: String = row
                .try_get("", "id")
                .map_err(|e| AccountsError::retryable(format!("decode:id:{e}")))?;
            let stored_active: bool = row
                .try_get("", "is_active")
                .map_err(|e| AccountsError::retryable(format!("decode:is_active:{e}")))?;
            Ok(uow::succeeded(
                json!({
                    "account_id": stored_id,
                    "account_number": number,
                    "account_name": spec.account_name,
                    "account_type": account_type.as_str(),
                    "is_active": stored_active,
                }),
                vec![bid("CHART_OF_ACCOUNTS", &stored_id)],
                vec![],
            ))
        })
    })
    .await
    .map_err(AccountsError::from)
}
