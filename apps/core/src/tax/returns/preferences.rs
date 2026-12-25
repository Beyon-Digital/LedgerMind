//! `tax.filing.preferences.save` (`india-gst-returns` requirement 1.1): how
//! often a registration files, from a month onward. Every save is a new
//! revision; none is edited.

use sea_orm::{ConnectionTrait, DatabaseTransaction};
use serde::{Deserialize, Serialize};
use serde_json::json;
use uuid::Uuid;

use super::calendar::{frequency_on, load_preferences};
use super::{
    filing, lock_entity, parse_month, registration, require_person, starts_quarter, stmt,
    Frequency, ReturnForm,
};
use crate::db::DbRegistry;
use crate::finance::authorization::ResolvedExecutionContext;
use crate::finance::commands::uow::{self, Invocation};
use crate::finance::commands::{CommandError, Execution};
use crate::tax::commands::{envelope, recorded, require_configure};
use crate::tax::profile::types::invalid;

pub const SAVE_OPERATION: &str = "tax.filing.preferences.save";

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct SavePreferences {
    pub registration_id: Uuid,
    /// The revision the person was looking at; 0 when none was saved.
    pub expected_version: i32,
    pub frequency: Frequency,
    /// The first month it applies to, `YYYY-MM`.
    pub effective_from: String,
}

async fn record(
    tx: &DatabaseTransaction,
    inv: &Invocation,
    input: &SavePreferences,
) -> Result<serde_json::Value, CommandError> {
    let entity_id = inv.context.entity_id();
    lock_entity(tx, &entity_id).await?;
    let found = registration(tx, &input.registration_id).await?;
    if !found.is_active {
        return Err(CommandError::forbidden("registration_not_active"));
    }
    let saved = load_preferences(tx, &entity_id, &found.id).await?;
    let current = saved.last().map_or(0, |p| p.version);
    if current != input.expected_version {
        return Err(CommandError::version_conflict(
            "tax_filing_preferences",
            found.id,
        ));
    }
    let from = parse_month("effective_from", &input.effective_from)?;
    // Changing in the middle of a quarter would leave months that no return
    // covers, or that two do.
    let in_a_quarter = input.frequency == Frequency::Quarterly
        || frequency_on(&saved, from) == Frequency::Quarterly;
    if in_a_quarter && !starts_quarter(from) {
        return Err(invalid(
            "effective_from",
            "a change to or from quarterly filing starts in April, July, October or January",
        ));
    }
    // A return that was filed keeps the period it was filed for.
    for form in ReturnForm::ALL {
        let filed = filing::filed_periods(tx, &entity_id, &found.id, form).await?;
        if filed.iter().any(|p| p.end() >= from) {
            return Err(CommandError::forbidden("period_filed"));
        }
    }
    let version = current + 1;
    tx.execute(stmt(
        "INSERT INTO tax_filing_preferences \
         (entity_id, registration_id, version, frequency, effective_from, created_by, command_id) \
         VALUES ($1::uuid, $2::uuid, $3, $4, $5, $6::uuid, $7::uuid)",
        vec![
            entity_id.to_string().into(),
            found.id.to_string().into(),
            version.into(),
            input.frequency.as_str().into(),
            input.effective_from.clone().into(),
            inv.context.principal().id().to_string().into(),
            inv.command_id.to_string().into(),
        ],
    ))
    .await
    .map_err(CommandError::storage)?;
    Ok(json!({
        "registration_id": found.id.to_string(),
        "version": version,
        "frequency": input.frequency.as_str(),
        "effective_from": input.effective_from,
    }))
}

pub async fn save(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    key: &str,
    input: SavePreferences,
) -> Result<Execution, CommandError> {
    require_person(ctx)?;
    require_configure(ctx)?;
    let payload = serde_json::to_value(&input)
        .map_err(|_| CommandError::dependency("preferences_serialization"))?;
    let env = envelope(
        ctx,
        SAVE_OPERATION,
        key,
        input.registration_id.to_string(),
        payload,
    );
    uow::execute(registry, ctx, env, move |tx, inv| {
        Box::pin(async move {
            let result = record(tx, &inv, &input).await?;
            let id = format!("{}:{}", input.registration_id, result["version"]);
            Ok(recorded(
                "TAX_FILING_PREFERENCES",
                "tax-filing-preferences",
                &id,
                result,
            ))
        })
    })
    .await
}
