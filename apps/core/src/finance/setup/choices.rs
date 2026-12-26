//! Which setup steps a workspace does not need (requirement 6.2).
//!
//! The checklist ([`super::checklist`]) is derived from the books; this is the
//! one standing choice beside it: a tax registration, opening balances or a
//! bank account can be marked as not needed for this company, by a person who
//! keeps the books (`journal:post` or `entity:manage`) or by a firm's template
//! (`setup.template.apply`).

use std::collections::BTreeSet;

use sea_orm::{ConnectionTrait, DatabaseTransaction};
use serde_json::json;
use uuid::Uuid;

use crate::db::DbRegistry;
use crate::finance::authorization::{capability, ResolvedExecutionContext};
use crate::finance::commands::error::CommandError;
use crate::finance::commands::uow::{self, Execution, Invocation};

use super::checklist::OPTIONAL;
use super::{envelope, require_any, stmt};

/// `setup.checklist.choose`.
pub const OP_CHOOSE: &str = "setup.checklist.choose";

/// The steps marked as not needed.
pub async fn not_needed(tx: &DatabaseTransaction) -> Result<BTreeSet<String>, sea_orm::DbErr> {
    let rows = tx
        .query_all(stmt(
            "SELECT step FROM setup_choices WHERE not_needed ORDER BY step",
            vec![],
        ))
        .await?;
    rows.iter()
        .map(|r| r.try_get::<String>("", "step"))
        .collect()
}

/// The steps as a set, refusing anything that is not an optional step.
pub fn checked(steps: &[String]) -> Result<BTreeSet<String>, CommandError> {
    let mut out = BTreeSet::new();
    for step in steps {
        let step = step.trim();
        if !OPTIONAL.contains(&step) {
            return Err(CommandError::forbidden(format!(
                "step_cannot_be_skipped:{step}"
            )));
        }
        out.insert(step.to_string());
    }
    Ok(out)
}

/// Record the whole choice: every optional step is written, needed or not, so
/// the table always says what was last chosen.
pub async fn write(
    tx: &DatabaseTransaction,
    inv: &Invocation,
    not_needed: &BTreeSet<String>,
    template_id: Option<Uuid>,
) -> Result<(), sea_orm::DbErr> {
    let principal = inv.context.principal();
    for step in OPTIONAL {
        tx.execute(stmt(
            "INSERT INTO setup_choices \
             (step, not_needed, source, template_id, set_command_id, set_by_kind, set_by_id) \
             VALUES ($1, $2, $3, $4, $5, $6, $7) \
             ON CONFLICT (step) DO UPDATE SET \
               not_needed = EXCLUDED.not_needed, source = EXCLUDED.source, \
               template_id = EXCLUDED.template_id, set_command_id = EXCLUDED.set_command_id, \
               set_by_kind = EXCLUDED.set_by_kind, set_by_id = EXCLUDED.set_by_id, \
               set_at = NOW()",
            vec![
                step.into(),
                not_needed.contains(step).into(),
                if template_id.is_some() {
                    "TEMPLATE"
                } else {
                    "PERSON"
                }
                .into(),
                template_id.into(),
                inv.command_id.into(),
                principal.kind_str().into(),
                principal.id().into(),
            ],
        ))
        .await?;
    }
    Ok(())
}

/// `setup.checklist.choose` (`journal:post` or `entity:manage`): `not_needed` is the whole list
/// of steps this company does not need; a step left out is needed again.
pub async fn choose(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
    steps: Vec<String>,
) -> Result<Execution, CommandError> {
    require_any(ctx, &[capability::JOURNAL_POST, capability::ENTITY_MANAGE])?;
    let chosen = checked(&steps)?;
    let listed: Vec<&String> = chosen.iter().collect();
    let env = envelope(
        ctx,
        OP_CHOOSE,
        idempotency_key,
        json!({ "not_needed": listed }),
        None,
        None,
    );
    uow::execute(registry, ctx, env, move |tx, inv| {
        Box::pin(async move {
            write(tx, &inv, &chosen, None).await?;
            Ok(uow::succeeded(
                json!({ "not_needed": chosen.iter().collect::<Vec<_>>() }),
                vec![],
                vec![],
            ))
        })
    })
    .await
}
