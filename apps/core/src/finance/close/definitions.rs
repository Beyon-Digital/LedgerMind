//! Close-definition lifecycle — create (with its version-1 check set),
//! revise (a full replacement check set under `version + 1`), activate,
//! retire. Definitions are the close contract: prerequisites, hard/soft
//! checks, accountable owner, exception policy, signoff quorum.

use sea_orm::DatabaseTransaction;
use uuid::Uuid;

use super::error::CloseError;
use super::rows;
use super::types::*;

const MAX_CODE: usize = 64;
const MAX_NAME: usize = 255;
const MAX_OWNER: usize = 128;
const MAX_CHECKS: usize = 200;

fn check_key_valid(key: &str) -> bool {
    !key.is_empty()
        && key.len() <= MAX_CODE
        && key
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
}

/// Validate a declared check set → ordered `DefinitionCheck` rows.
fn materialize_checks(specs: &[CheckSpec]) -> Result<Vec<DefinitionCheck>, CloseError> {
    if specs.is_empty() {
        return Err(CloseError::forbidden("checks_required"));
    }
    if specs.len() > MAX_CHECKS {
        return Err(CloseError::forbidden("checks_bound"));
    }
    let mut seen = std::collections::HashSet::new();
    let mut out = Vec::with_capacity(specs.len());
    for (i, spec) in specs.iter().enumerate() {
        if !check_key_valid(&spec.check_key) {
            return Err(CloseError::forbidden(format!(
                "check_key_bound:{}",
                spec.check_key
            )));
        }
        if !seen.insert(spec.check_key.clone()) {
            return Err(CloseError::forbidden(format!(
                "check_key_duplicate:{}",
                spec.check_key
            )));
        }
        out.push(DefinitionCheck {
            check_key: spec.check_key.clone(),
            ordinal: (i + 1) as i32,
            kind: spec.kind,
            level: spec.level,
            params: if spec.params.is_object() {
                spec.params.clone()
            } else {
                serde_json::json!({})
            },
            evidence_required: spec.evidence_required,
            waivable: spec.waivable,
        });
    }
    Ok(out)
}

/// `close.definition.create` — inserts the definition row + its
/// version-1 check set inside the caller's transaction.
pub async fn create(
    tx: &DatabaseTransaction,
    ctx_entity: Uuid,
    ctx_book: Uuid,
    command_id: &Uuid,
    spec: &DefinitionCreateSpec,
) -> Result<(CloseDefinition, Vec<DefinitionCheck>), CloseError> {
    if spec.code.trim().is_empty() || spec.code.len() > MAX_CODE {
        return Err(CloseError::forbidden("code_bound"));
    }
    if spec.name.trim().is_empty() || spec.name.len() > MAX_NAME {
        return Err(CloseError::forbidden("name_bound"));
    }
    if spec.owner.trim().is_empty() || spec.owner.len() > MAX_OWNER {
        return Err(CloseError::forbidden("owner_bound"));
    }
    if spec.required_signoffs < 0 {
        return Err(CloseError::forbidden("signoffs_bound"));
    }
    if !spec.exception_policy.is_object() {
        return Err(CloseError::forbidden("exception_policy_shape"));
    }
    let checks = materialize_checks(&spec.checks)?;
    let definition_id = rows::definition_id(&ctx_entity, &ctx_book, &spec.code);

    // Natural-key check with a stable code path: an existing definition
    // under the same (entity, book, code) conflicts unless it IS this
    // derived identity (replay).
    if let Some(existing) =
        rows::get_definition_by_code(tx, &ctx_entity, &ctx_book, &spec.code).await?
    {
        if existing.definition_id != definition_id {
            return Err(CloseError::idempotency_conflict(
                "close_definitions",
                &spec.code,
            ));
        }
    }

    let row = CloseDefinition {
        definition_id,
        entity_id: ctx_entity,
        book_id: ctx_book,
        code: spec.code.clone(),
        name: spec.name.clone(),
        owner: spec.owner.clone(),
        required_signoffs: spec.required_signoffs,
        exception_policy: spec.exception_policy.clone(),
        status: if spec.activate {
            DefinitionStatus::Active
        } else {
            DefinitionStatus::Draft
        },
        version: 1,
        row_version: 1,
        created_command_id: *command_id,
    };
    let inserted = rows::insert_definition(tx, &row).await?;
    if !inserted {
        return Err(CloseError::idempotency_conflict(
            "close_definitions",
            definition_id,
        ));
    }
    for check in &checks {
        rows::insert_check(tx, &definition_id, 1, check).await?;
    }
    Ok((row, checks))
}

/// `close.definition.revise` — appends the replacement check set under
/// `version + 1` and CAS-updates the definition row.
pub async fn revise(
    tx: &DatabaseTransaction,
    ctx_entity: Uuid,
    spec: &DefinitionReviseSpec,
) -> Result<(CloseDefinition, Vec<DefinitionCheck>), CloseError> {
    let current = rows::get_definition_for_update(tx, &spec.definition_id)
        .await?
        .ok_or_else(|| CloseError::not_found("close_definitions", spec.definition_id))?;
    if current.entity_id != ctx_entity {
        return Err(CloseError::not_found(
            "close_definitions",
            spec.definition_id,
        ));
    }
    if current.status == DefinitionStatus::Retired {
        return Err(CloseError::forbidden("definition_retired"));
    }
    let checks = materialize_checks(&spec.checks)?;
    let next_version = current.version + 1;
    let name = spec.name.clone().unwrap_or_else(|| current.name.clone());
    let owner = spec.owner.clone().unwrap_or_else(|| current.owner.clone());
    if name.trim().is_empty() || name.len() > MAX_NAME {
        return Err(CloseError::forbidden("name_bound"));
    }
    if owner.trim().is_empty() || owner.len() > MAX_OWNER {
        return Err(CloseError::forbidden("owner_bound"));
    }
    let signoffs = spec.required_signoffs.unwrap_or(current.required_signoffs);
    if signoffs < 0 {
        return Err(CloseError::forbidden("signoffs_bound"));
    }
    let policy = spec
        .exception_policy
        .clone()
        .unwrap_or_else(|| current.exception_policy.clone());
    if !policy.is_object() {
        return Err(CloseError::forbidden("exception_policy_shape"));
    }

    let updated = rows::update_definition(
        tx,
        &spec.definition_id,
        spec.expected_version,
        current.status,
        next_version,
        &name,
        &owner,
        signoffs,
        &policy,
    )
    .await?;
    if !updated {
        return Err(CloseError::version_conflict(
            "close_definitions",
            spec.definition_id,
        ));
    }
    for check in &checks {
        rows::insert_check(tx, &spec.definition_id, next_version, check).await?;
    }
    let row = CloseDefinition {
        version: next_version,
        name,
        owner,
        required_signoffs: signoffs,
        exception_policy: policy,
        row_version: current.row_version + 1,
        ..current
    };
    Ok((row, checks))
}

/// `close.definition.activate` / `close.definition.retire` — lifecycle
/// edges under CAS.
pub async fn transition(
    tx: &DatabaseTransaction,
    ctx_entity: Uuid,
    definition_id: &Uuid,
    expected_version: i64,
    to: DefinitionStatus,
) -> Result<CloseDefinition, CloseError> {
    let current = rows::get_definition_for_update(tx, definition_id)
        .await?
        .ok_or_else(|| CloseError::not_found("close_definitions", definition_id))?;
    if current.entity_id != ctx_entity {
        return Err(CloseError::not_found("close_definitions", definition_id));
    }
    match (current.status, to) {
        (DefinitionStatus::Draft, DefinitionStatus::Active)
        | (DefinitionStatus::Active, DefinitionStatus::Retired)
        | (DefinitionStatus::Draft, DefinitionStatus::Retired) => {}
        _ => {
            return Err(CloseError::forbidden(format!(
                "transition:{}->{}",
                current.status.as_str(),
                to.as_str()
            )))
        }
    }
    let updated = rows::update_definition(
        tx,
        definition_id,
        expected_version,
        to,
        current.version,
        &current.name,
        &current.owner,
        current.required_signoffs,
        &current.exception_policy,
    )
    .await?;
    if !updated {
        return Err(CloseError::version_conflict(
            "close_definitions",
            definition_id,
        ));
    }
    Ok(CloseDefinition {
        status: to,
        row_version: current.row_version + 1,
        ..current
    })
}
