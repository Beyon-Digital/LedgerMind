//! The treatment-map commands — `books.map.create` (draft map + rules,
//! entity-scoped) and `books.map.activate` (the one-ACTIVE-per
//! `(entity, source_kind)` transition, superseding the incumbent).
//!
//! Maps are the declared projection contract: a business source kind maps
//! to explicit per-book treatment rules. Batches pin a map id or resolve
//! the ACTIVE version; every resulting book effect links back to the map
//! version that produced it (`book_effect_sources`).

use std::collections::BTreeSet;

use sea_orm::DatabaseTransaction;

use crate::finance::commands::digest;
use crate::finance::commands::error::CommandError;
use crate::finance::commands::types::{BusinessId, HandlerOutcome, NewEffect, OutcomeKind};
use crate::finance::commands::uow::{self, Invocation};

use super::error::BooksError;
use super::store;
use super::types::{MapActivateSpec, Treatment, TreatmentMapSpec, effect_kind};

/// Create a DRAFT treatment map + its rules. Book references must exist
/// and belong to the entity (cross-entity rule targets are denied at
/// write time); ordinal and book targets must be unique inside the map.
pub async fn run_create_map(
    tx: &DatabaseTransaction,
    inv: Invocation,
    spec: TreatmentMapSpec,
) -> Result<HandlerOutcome, CommandError> {
    let entity_id = inv.context.entity_id();
    if spec.source_kind.trim().is_empty() || spec.source_kind.len() > 64 {
        return Err(BooksError::forbidden("source_kind_bound").into());
    }
    if spec.version < 1 {
        return Err(BooksError::forbidden("version_bound").into());
    }
    if spec.rules.is_empty() || spec.rules.len() > 64 {
        return Err(BooksError::forbidden("rules_bound").into());
    }
    let mut seen_books = BTreeSet::new();
    let mut seen_ordinals = BTreeSet::new();
    for rule in &spec.rules {
        if !seen_books.insert(rule.book_id) {
            return Err(BooksError::forbidden(format!("rule_book_dup:{}", rule.book_id)).into());
        }
        if !seen_ordinals.insert(rule.ordinal) || rule.ordinal < 0 {
            return Err(BooksError::forbidden("rule_ordinal_bound").into());
        }
        if Treatment::parse(&rule.treatment).is_none() {
            return Err(
                BooksError::forbidden(format!("treatment_invalid:{}", rule.treatment)).into(),
            );
        }
        let book = store::book_profile(tx, rule.book_id)
            .await?
            .ok_or_else(|| BooksError::not_found("books", rule.book_id))?;
        if book.entity_id != entity_id {
            // Cross-entity book transactions are denied (ADR-07) — a rule
            // may never point at another entity's book.
            return Err(BooksError::forbidden("rule_book_scope").into());
        }
    }

    let map_id = digest::effect_identity(&inv.command_id, "map:0");
    store::insert_map(
        tx,
        map_id,
        entity_id,
        &spec.source_kind,
        spec.version,
        &spec.name,
        &spec.description,
        inv.command_id,
        inv.context.principal().kind_str(),
        inv.context.principal().id(),
    )
    .await?;
    let mut rule_ids = Vec::with_capacity(spec.rules.len());
    for (i, rule) in spec.rules.iter().enumerate() {
        let rule_id = digest::effect_identity(&inv.command_id, &format!("rule:{i}"));
        let treatment = Treatment::parse(&rule.treatment)
            .ok_or_else(|| BooksError::forbidden("treatment_invalid"))?;
        store::insert_rule(
            tx,
            rule_id,
            map_id,
            rule.book_id,
            rule.ordinal,
            treatment,
            &rule.account_map,
        )
        .await?;
        rule_ids.push(rule_id);
    }

    let result = serde_json::json!({
        "treatment_map_id": map_id.to_string(),
        "source_kind": spec.source_kind,
        "version": spec.version,
        "status": "DRAFT",
        "rules": spec.rules.iter().zip(rule_ids.iter()).map(|(r, id)| {
            serde_json::json!({
                "rule_id": id.to_string(),
                "book_id": r.book_id.to_string(),
                "treatment": r.treatment.as_str(),
            })
        }).collect::<Vec<_>>(),
    });
    let effects = vec![NewEffect {
        effect_kind: effect_kind::TREATMENT_MAP.into(),
        effect_key: "map:0".into(),
        target_book_id: None,
        target: Some("book_treatment_maps".into()),
        request_digest: None,
        outcome: OutcomeKind::Succeeded,
        result_ref: Some(map_id.to_string()),
    }];
    let business_ids = vec![
        BusinessId {
            kind: "treatment_map".into(),
            id: map_id.to_string(),
        },
        BusinessId {
            kind: "source_kind".into(),
            id: spec.source_kind.clone(),
        },
    ];
    Ok(uow::succeeded(result, business_ids, effects))
}

/// Activate a DRAFT map — retires the incumbent ACTIVE map for the same
/// `(entity, source_kind)` in the same transaction; the partial unique
/// index enforces the single-active invariant at the storage level.
pub async fn run_activate_map(
    tx: &DatabaseTransaction,
    inv: Invocation,
    spec: MapActivateSpec,
) -> Result<HandlerOutcome, CommandError> {
    let entity_id = inv.context.entity_id();
    let map = store::get_map_for_update(tx, spec.treatment_map_id)
        .await?
        .ok_or_else(|| BooksError::not_found("book_treatment_maps", spec.treatment_map_id))?;
    if map.entity_id != entity_id {
        return Err(BooksError::forbidden("treatment_map_scope").into());
    }
    if map.status != super::types::MapStatus::Draft {
        return Err(BooksError::forbidden(format!(
            "treatment_map_transition:{}",
            map.status.as_str()
        ))
        .into());
    }
    let rules = store::rules_for(tx, map.treatment_map_id).await?;
    if rules.is_empty() {
        return Err(BooksError::forbidden("treatment_map_empty").into());
    }
    let retired = store::activate_map(tx, &map).await?;
    let result = serde_json::json!({
        "treatment_map_id": map.treatment_map_id.to_string(),
        "source_kind": map.source_kind,
        "version": map.version,
        "status": "ACTIVE",
        "retired_map_id": retired.map(|id| id.to_string()),
        "rules": rules.len(),
    });
    let effects = vec![NewEffect {
        effect_kind: effect_kind::TREATMENT_MAP.into(),
        effect_key: "map:0".into(),
        target_book_id: None,
        target: Some("book_treatment_maps".into()),
        request_digest: None,
        outcome: OutcomeKind::Succeeded,
        result_ref: Some(map.treatment_map_id.to_string()),
    }];
    let business_ids = vec![BusinessId {
        kind: "treatment_map".into(),
        id: map.treatment_map_id.to_string(),
    }];
    Ok(uow::succeeded(result, business_ids, effects))
}
