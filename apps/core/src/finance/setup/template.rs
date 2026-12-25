//! Applying a firm's template to a client's books (requirement 11).
//!
//! The template is the firm's ([`crate::firm_templates`]); applying it is a
//! command in the client's workspace, run by a person who is both in the firm
//! and a member of the workspace, under their own role there. It does two
//! things in one transaction:
//!
//! * brings the chart in line with the template's, through the same planner
//!   as every other bulk change ([`chart_plan`], policy `ReplaceUnused`): what
//!   is missing is added, an account nothing has used takes the template's
//!   name, type and parent, and an account with entries or one used for
//!   posting is left exactly as it is;
//! * records the setup steps the template says this client does not need
//!   ([`super::choices`]).
//!
//! The receipt names the firm, the template and its version, so the workspace
//! keeps a record of what was applied even if the firm later changes or
//! archives the template.
//!
//! `reads/setup/chart_template` is the other direction: this workspace's chart
//! and choices in the shape a template is saved in, so a firm can keep a
//! client it has set up well as the pattern for the next one.

use serde_json::{json, Value};
use uuid::Uuid;

use crate::db::DbRegistry;
use crate::finance::accounts::chart_plan::{self, Action, PlannedRow, Policy};
use crate::finance::authorization::{capability, Principal, ResolvedExecutionContext};
use crate::finance::commands::error::CommandError;
use crate::finance::commands::uow::{self, Execution};
use crate::firm_templates::{self, TemplateError};

use super::{business_id, choices, envelope, require_any};

/// `setup.template.apply`.
pub const OP_APPLY: &str = "setup.template.apply";

fn refusal(error: TemplateError) -> CommandError {
    match error {
        // An outsider, a workspace that is not this firm's client and an
        // archived template all read the same.
        TemplateError::NotFound | TemplateError::Forbidden => {
            CommandError::forbidden("template_not_available")
        }
        TemplateError::Invalid(why) => CommandError::forbidden(format!("template_invalid:{why}")),
        TemplateError::Conflict(why) => CommandError::forbidden(format!("template_conflict:{why}")),
        TemplateError::Storage => CommandError::dependency("template_storage"),
    }
}

/// `setup.template.apply` (`journal:post` or `entity:manage`, the capability
/// a chart write takes): `{firm_id, template_id}`.
pub async fn apply(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
    firm_id: Uuid,
    template_id: Uuid,
) -> Result<Execution, CommandError> {
    require_any(ctx, &[capability::JOURNAL_POST, capability::ENTITY_MANAGE])?;
    // A template is a person's to apply: the firm's membership is theirs.
    let user = match ctx.principal() {
        Principal::User(id) => id,
        _ => return Err(CommandError::forbidden("person_required")),
    };
    let template = firm_templates::for_apply(registry, firm_id, user, ctx.tenant_id(), template_id)
        .await
        .map_err(refusal)?;
    let env = envelope(
        ctx,
        OP_APPLY,
        idempotency_key,
        json!({
            "firm_id": firm_id.to_string(),
            "template_id": template_id.to_string(),
            "template_version": template.version,
        }),
        None,
        None,
    );
    uow::execute(registry, ctx, env, move |tx, inv| {
        Box::pin(async move {
            chart_plan::lock_chart(tx).await?;
            let existing = chart_plan::load_existing(tx).await?;
            let planned = chart_plan::plan(&template.rows(), &existing, Policy::ReplaceUnused);
            if let Some(bad) = planned.iter().find(|r| r.action == Action::Invalid) {
                // A kept account can leave a template row without a sound
                // parent; nothing is written and the row says why.
                return Err(CommandError::new(
                    "FORBIDDEN",
                    format!(
                        "template_does_not_fit:{}:{}",
                        bad.number,
                        bad.messages.join(" ")
                    ),
                    "change the chart or the template, then apply it again",
                ));
            }
            let tenant_id = inv.context.tenant_id().to_string();
            let applied = chart_plan::apply(tx, &tenant_id, &planned, &existing).await?;
            choices::write(tx, &inv, &template.not_needed, Some(template.id)).await?;
            let mut result = applied.to_json();
            result["template"] = json!({
                "id": template.id.to_string(),
                "firm_id": template.firm_id.to_string(),
                "name": template.name,
                "version": template.version,
            });
            result["not_needed"] = json!(template.not_needed.iter().collect::<Vec<_>>());
            result["kept_rows"] = planned
                .iter()
                .filter(|r| r.action == Action::Keep)
                .map(PlannedRow::to_json)
                .collect::<Vec<_>>()
                .into();
            let ids = applied
                .account_ids
                .iter()
                .map(|id| business_id("CHART_OF_ACCOUNTS", id))
                .collect();
            Ok(uow::succeeded(result, ids, vec![]))
        })
    })
    .await
}

/// `reads/setup/chart_template`: this workspace's active chart and its setup
/// choices, in the shape a firm's template is saved in.
pub async fn export(tx: &sea_orm::DatabaseTransaction) -> Result<Value, CommandError> {
    let existing = chart_plan::load_existing(tx).await?;
    let active: std::collections::HashSet<String> = {
        use sea_orm::ConnectionTrait;
        let rows = tx
            .query_all(super::stmt(
                "SELECT account_number FROM chart_of_accounts WHERE COALESCE(is_active, TRUE)",
                vec![],
            ))
            .await?;
        rows.iter()
            .map(|r| r.try_get::<String>("", "account_number"))
            .collect::<Result<_, _>>()?
    };
    let accounts: Vec<Value> = existing
        .iter()
        .filter(|a| active.contains(&a.number))
        .map(|a| {
            json!({
                "code": a.number,
                "name": a.name,
                "type": a.kind,
                // A parent that is not active is not part of the template.
                "parent": a.parent.as_ref().filter(|p| active.contains(*p)),
            })
        })
        .collect();
    let not_needed = choices::not_needed(tx).await?;
    Ok(json!({
        "accounts": accounts,
        "not_needed": not_needed.iter().collect::<Vec<_>>(),
    }))
}
