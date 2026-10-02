//! `command_effects` row layer — deterministic effect identities
//! (handoff §6.3, contracts/v1/command-envelope.md).
//!
//! `effect_id` is derived by [`super::digest::effect_identity`] from the
//! stable command identity plus the explicit effect key — a replay or a
//! recovery path recomputes the same ids without reading generated rows.

use sea_orm::{ConnectionTrait, DatabaseTransaction, DbBackend, Statement};
use uuid::Uuid;

use super::digest;
use super::error::CommandError;
use super::types::{CommandEffect, NewEffect, OutcomeKind};

const COLUMNS: &str = "effect_id::text AS effect_id, command_id::text AS command_id, \
 ordinal::text AS ordinal, effect_kind, effect_key, \
 target_book_id::text AS target_book_id, target, request_digest, \
 outcome::text AS outcome, result_ref, created_at";

/// Persist the handler-declared effects in one transaction with the
/// receipt finalization. Ordinals are positional and unique per command;
/// `request_digest` defaults to the command payload digest.
pub async fn insert_effects(
    tx: &DatabaseTransaction,
    command_id: Uuid,
    payload_digest: &str,
    effects: &[NewEffect],
) -> Result<Vec<CommandEffect>, CommandError> {
    let mut out = Vec::with_capacity(effects.len());
    for (i, e) in effects.iter().enumerate() {
        if e.effect_kind.is_empty() || e.effect_kind.len() > 64 {
            return Err(CommandError::forbidden("effect_kind_bounds"));
        }
        if e.effect_key.is_empty() || e.effect_key.len() > 128 {
            return Err(CommandError::forbidden("effect_key_bounds"));
        }
        let effect_id = digest::effect_identity(&command_id, &e.effect_key);
        let request_digest = e
            .request_digest
            .clone()
            .unwrap_or_else(|| payload_digest.to_string());
        tx.execute(stmt(
            "INSERT INTO command_effects \
             (effect_id, command_id, ordinal, effect_kind, effect_key, \
              target_book_id, target, request_digest, outcome, result_ref) \
             VALUES ($1::uuid, $2::uuid, $3, $4, $5, $6::uuid, $7, $8, $9::command_outcome, $10)",
            [
                effect_id.to_string().into(),
                command_id.to_string().into(),
                (i as i32).into(),
                e.effect_kind.clone().into(),
                e.effect_key.clone().into(),
                e.target_book_id.map(|b| b.to_string()).into(),
                e.target.clone().into(),
                request_digest.into(),
                e.outcome.as_str().into(),
                e.result_ref.clone().into(),
            ]
            .to_vec(),
        ))
        .await
        .map_err(CommandError::storage)?;
        out.push(CommandEffect {
            effect_id,
            command_id,
            ordinal: i as i32,
            effect_kind: e.effect_kind.clone(),
            effect_key: e.effect_key.clone(),
            target_book_id: e.target_book_id,
            target: e.target.clone(),
            request_digest: e
                .request_digest
                .clone()
                .unwrap_or_else(|| payload_digest.to_string()),
            outcome: e.outcome,
            result_ref: e.result_ref.clone(),
            created_at: None,
        });
    }
    Ok(out)
}

/// Read back the recorded effects for a command — used by replay (the
/// stored rows are returned verbatim) and recovery.
pub async fn list_effects(
    tx: &DatabaseTransaction,
    command_id: Uuid,
) -> Result<Vec<CommandEffect>, CommandError> {
    let rows = tx
        .query_all(stmt(
            &format!(
                "SELECT {COLUMNS} FROM command_effects \
                 WHERE command_id = $1::uuid ORDER BY ordinal"
            ),
            [command_id.to_string().into()].to_vec(),
        ))
        .await
        .map_err(CommandError::storage)?;
    rows.iter().map(decode).collect()
}

/// Derive the ids a command's effect keys produce — deterministic, no row
/// reads (contract: "derivable without re-reading generated rows").
pub fn derive_effect_ids(command_id: &Uuid, effect_keys: &[String]) -> Vec<Uuid> {
    effect_keys
        .iter()
        .map(|k| digest::effect_identity(command_id, k))
        .collect()
}

fn decode(row: &sea_orm::QueryResult) -> Result<CommandEffect, CommandError> {
    let get = |col: &str| -> Result<String, CommandError> {
        row.try_get::<String>("", col)
            .map_err(CommandError::storage)
    };
    let get_opt = |col: &str| -> Result<Option<String>, CommandError> {
        row.try_get::<Option<String>>("", col)
            .map_err(CommandError::storage)
    };
    let parse_uuid = |s: &str, what: &str| -> Result<Uuid, CommandError> {
        Uuid::parse_str(s).map_err(|_| CommandError::dependency(format!("{what}_decode")))
    };
    let outcome_raw = get("outcome")?;
    let created = row
        .try_get::<Option<chrono::DateTime<chrono::Utc>>>("", "created_at")
        .ok()
        .flatten();
    Ok(CommandEffect {
        effect_id: parse_uuid(&get("effect_id")?, "effect_id")?,
        command_id: parse_uuid(&get("command_id")?, "command_id")?,
        ordinal: get("ordinal")?.parse().unwrap_or(0),
        effect_kind: get("effect_kind")?,
        effect_key: get("effect_key")?,
        target_book_id: get_opt("target_book_id")?
            .map(|s| parse_uuid(&s, "target_book_id"))
            .transpose()?,
        target: get_opt("target")?,
        request_digest: get("request_digest")?,
        outcome: OutcomeKind::parse(&outcome_raw)
            .ok_or_else(|| CommandError::dependency("effect_outcome_decode"))?,
        result_ref: get_opt("result_ref")?,
        created_at: created,
    })
}

fn stmt(sql: &str, params: Vec<sea_orm::Value>) -> Statement {
    Statement::from_sql_and_values(DbBackend::Postgres, sql, params)
}
