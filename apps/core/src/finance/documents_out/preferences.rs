//! Which customers do not want email (section 3). A person records it, or the
//! customer stops reminders from a link they were sent.

use sea_orm::{ConnectionTrait, DatabaseTransaction, DbErr};
use serde_json::{json, Value};
use uuid::Uuid;

use super::{changed, envelope, id, require, row, rows, stmt, table_exists, text};
use crate::db::DbRegistry;
use crate::finance::authorization::{capability as cap, ResolvedExecutionContext};
use crate::finance::commands::error::CommandError;
use crate::finance::commands::uow::{self, Execution};

pub const OP_SET: &str = "commercial.party.email_preference.set";
const TABLE: &str = "party_email_preferences";

/// What an opt-out covers. `All` includes reminders.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Scope {
    Reminders,
    All,
}

impl Scope {
    pub fn as_str(self) -> &'static str {
        match self {
            Scope::Reminders => "REMINDERS",
            Scope::All => "ALL",
        }
    }

    pub fn parse(raw: &str) -> Option<Self> {
        [Scope::Reminders, Scope::All]
            .into_iter()
            .find(|s| s.as_str() == raw)
    }
}

#[derive(Debug, Clone)]
pub struct PreferenceSpec {
    pub party_id: Uuid,
    pub scope: Scope,
    /// `true` when the customer no longer wants the email.
    pub opt_out: bool,
    pub reason: String,
}

/// Whether mail of this kind must not go to a customer. Without the table there
/// is nowhere an opt-out could have been recorded.
pub async fn blocked(
    tx: &DatabaseTransaction,
    party_id: &Uuid,
    scope: Scope,
) -> Result<bool, DbErr> {
    if !table_exists(tx, TABLE).await? {
        return Ok(false);
    }
    let found = row(
        tx,
        "SELECT party_email_blocked($1::uuid, $2) AS blocked",
        vec![id(party_id), scope.as_str().into()],
    )
    .await?;
    Ok(found.is_some_and(|f| f["blocked"] == json!(true)))
}

/// `commercial.party.email_preference.set` — append what a customer asked for,
/// on the surviving party of its family.
pub async fn set(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
    spec: PreferenceSpec,
) -> Result<Execution, CommandError> {
    require(ctx, cap::PARTY_WRITE)?;
    let reason = spec.reason.trim().to_string();
    if reason.is_empty() || reason.chars().count() > 255 {
        return Err(CommandError::forbidden("preference_reason_required"));
    }
    let action = if spec.opt_out { "OPT_OUT" } else { "OPT_IN" };
    let payload = json!({
        "party_id": spec.party_id.to_string(), "scope": spec.scope.as_str(),
        "action": action, "reason": reason,
    });
    let target = Some(("party", spec.party_id.to_string()));
    let env = envelope(ctx, OP_SET, idempotency_key, payload, target);
    uow::execute(registry, ctx, env, move |tx, inv| {
        Box::pin(async move {
            let added = tx
                .execute(stmt(
                    "INSERT INTO party_email_preferences \
                     (entity_id, party_id, scope, action, reason, command_id, recorded_by_id) \
                     SELECT p.entity_id, resolve_party(p.party_id), $3, $4, $5, $6::uuid, $7::uuid \
                     FROM parties p WHERE p.entity_id = $1::uuid AND p.party_id = $2::uuid",
                    vec![
                        id(&inv.envelope.entity_id),
                        id(&spec.party_id),
                        spec.scope.as_str().into(),
                        action.into(),
                        reason.into(),
                        id(&inv.command_id),
                        inv.context.principal().id().to_string().into(),
                    ],
                ))
                .await?;
            if added.rows_affected() == 0 {
                return Err(CommandError::not_found("party", spec.party_id));
            }
            let blocked = blocked(tx, &spec.party_id, spec.scope).await?;
            let (ids, effects) = changed("party", "EMAIL_PREFERENCE", spec.party_id);
            Ok(uow::succeeded(json!({ "blocked": blocked }), ids, effects))
        })
    })
    .await
}

/// A customer stops reminders from a link. A second click adds nothing.
pub async fn stop_from_link(tx: &DatabaseTransaction, link: &Value) -> Result<(), DbErr> {
    let field = |key| text(link, key).unwrap_or_default();
    tx.execute(stmt(
        "INSERT INTO party_email_preferences (entity_id, party_id, scope, action, link_id) \
         SELECT $1::uuid, resolve_party($2::uuid), 'REMINDERS', 'OPT_OUT', $3::uuid \
         WHERE NOT party_email_blocked($2::uuid, 'REMINDERS')",
        vec![
            field("entity_id").into(),
            field("party_id").into(),
            field("link_id").into(),
        ],
    ))
    .await?;
    Ok(())
}

/// `{reminders_blocked, all_blocked, events}`: the state now, and how it came
/// about, each event with the party it was recorded on (a merged one keeps its
/// own name).
pub async fn read(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    party_id: &Uuid,
) -> Result<Value, DbErr> {
    let events = rows(
        tx,
        "SELECT e.scope, e.action, e.reason, e.recorded_at, e.recorded_by_id, \
                e.link_id IS NOT NULL AS by_customer, p.party_id, p.display_name AS party_name, \
                e.party_id <> resolve_party($2::uuid) AS inherited \
         FROM party_email_preferences e JOIN parties p USING (party_id) \
         WHERE e.entity_id = $1::uuid AND e.party_id IN (SELECT party_family($2::uuid)) \
         ORDER BY e.seq DESC LIMIT 200",
        vec![id(entity_id), id(party_id)],
    )
    .await?;
    Ok(json!({
        "reminders_blocked": blocked(tx, party_id, Scope::Reminders).await?,
        "all_blocked": blocked(tx, party_id, Scope::All).await?,
        "events": events,
    }))
}
