//! The §8.1 policy surface: a versioned, allowlisted declarative rule set
//! evaluated deterministically over (principal, scopes, target, payload
//! digest, declared facts), with every decision recorded and explainable.
//!
//! - **Deterministic** — `evaluate` is a pure function of the input; the
//!   recorded `policy_decisions` row is keyed by the canonical input hash,
//!   so re-evaluation dedupes to the same decision.
//! - **Explainable** — the decision cites the rule set revision and every
//!   rule's verdict (fired / unmatched / unknown), never a black box.
//! - **Fail closed** — deny precedence, missing input is not a grant, and
//!   an unverifiable guard (e.g. INR payload vs USD threshold) caps the
//!   outcome at REQUIRE_APPROVAL rather than silently allowing.

use std::collections::BTreeSet;

use rust_decimal::Decimal;
use sea_orm::{ConnectionTrait, DatabaseTransaction};
use uuid::Uuid;

use crate::finance::authorization::ResolvedExecutionContext;

use super::digest;
use super::error::WorkflowError;
use super::rowutil::{opt_json, opt_str, opt_uuid, req_str, req_uuid, stmt, truncate, ts};
use super::types::{
    NewPolicyRule, NewPolicySet, PolicyDecisionRow, PolicyEffect, PolicyInput, PolicyRuleRow,
    PolicySetRow, PolicySetStatus, PolicyVerdict, MAX_JSON_BYTES, MAX_NAME_LEN, MAX_TOKEN_LEN,
};

const SET_COLUMNS: &str = "policy_set_id::text AS policy_set_id, entity_id::text AS entity_id, \
     name, revision, status::text AS status, description, \
     default_effect::text AS default_effect, rules_digest, created_by::text AS created_by, \
     created_at, row_version";
const RULE_COLUMNS: &str = "rule_id::text AS rule_id, policy_set_id::text AS policy_set_id, \
     ordinal, effect::text AS effect, rule_key, name, condition::text AS condition, \
     approval_spec::text AS approval_spec, created_at";
const DECISION_COLUMNS: &str = "decision_id::text AS decision_id, entity_id::text AS entity_id, \
     book_id::text AS book_id, policy_set_id::text AS policy_set_id, policy_revision, \
     principal::text AS principal, membership_id::text AS membership_id, authorization_version, \
     scopes::text AS scopes, capabilities::text AS capabilities, command_type, contract_version, \
     target::text AS target, payload_digest, channel, input_hash, input_facts::text AS input_facts, \
     outcome::text AS outcome, matched_rules::text AS matched_rules, \
     explanation::text AS explanation, command_id::text AS command_id, created_at";

fn decode_set(row: &sea_orm::QueryResult) -> Result<PolicySetRow, WorkflowError> {
    Ok(PolicySetRow {
        policy_set_id: req_uuid(opt_str(row, "policy_set_id")?, "policy_set_id")?,
        entity_id: req_uuid(opt_str(row, "entity_id")?, "entity_id")?,
        name: req_str(row, "name")?,
        revision: row
            .try_get::<Option<i32>>("", "revision")
            .map_err(WorkflowError::storage)?
            .ok_or_else(|| WorkflowError::dependency("revision_missing"))?,
        status: PolicySetStatus::parse(&req_str(row, "status")?)
            .ok_or_else(|| WorkflowError::dependency("policy_set_status_decode"))?,
        description: opt_str(row, "description")?,
        default_effect: PolicyEffect::parse(&req_str(row, "default_effect")?)
            .ok_or_else(|| WorkflowError::dependency("default_effect_decode"))?,
        rules_digest: req_str(row, "rules_digest")?,
        created_by: opt_json(opt_str(row, "created_by")?).unwrap_or(serde_json::Value::Null),
        created_at: ts(row, "created_at"),
        row_version: row
            .try_get::<Option<i64>>("", "row_version")
            .map_err(WorkflowError::storage)?
            .unwrap_or(1),
    })
}

fn decode_rule(row: &sea_orm::QueryResult) -> Result<PolicyRuleRow, WorkflowError> {
    Ok(PolicyRuleRow {
        rule_id: req_uuid(opt_str(row, "rule_id")?, "rule_id")?,
        policy_set_id: req_uuid(opt_str(row, "policy_set_id")?, "policy_set_id")?,
        ordinal: row
            .try_get::<Option<i32>>("", "ordinal")
            .map_err(WorkflowError::storage)?
            .ok_or_else(|| WorkflowError::dependency("ordinal_missing"))?,
        effect: PolicyEffect::parse(&req_str(row, "effect")?)
            .ok_or_else(|| WorkflowError::dependency("rule_effect_decode"))?,
        rule_key: req_str(row, "rule_key")?,
        name: req_str(row, "name")?,
        condition: opt_json(opt_str(row, "condition")?).unwrap_or(serde_json::Value::Null),
        approval_spec: opt_json(opt_str(row, "approval_spec")?),
        created_at: ts(row, "created_at"),
    })
}

fn decode_decision(row: &sea_orm::QueryResult) -> Result<PolicyDecisionRow, WorkflowError> {
    Ok(PolicyDecisionRow {
        decision_id: req_uuid(opt_str(row, "decision_id")?, "decision_id")?,
        entity_id: req_uuid(opt_str(row, "entity_id")?, "entity_id")?,
        book_id: opt_uuid(opt_str(row, "book_id")?, "book_id")?,
        policy_set_id: opt_uuid(opt_str(row, "policy_set_id")?, "policy_set_id")?,
        policy_revision: opt_str(row, "policy_revision")?.unwrap_or_default(),
        principal: opt_json(opt_str(row, "principal")?).unwrap_or(serde_json::Value::Null),
        membership_id: opt_uuid(opt_str(row, "membership_id")?, "membership_id")?,
        authorization_version: row
            .try_get::<Option<i32>>("", "authorization_version")
            .map_err(WorkflowError::storage)?
            .unwrap_or(0),
        scopes: opt_json(opt_str(row, "scopes")?).unwrap_or(serde_json::Value::Null),
        capabilities: opt_json(opt_str(row, "capabilities")?).unwrap_or(serde_json::Value::Null),
        command_type: req_str(row, "command_type")?,
        contract_version: row
            .try_get::<Option<i32>>("", "contract_version")
            .map_err(WorkflowError::storage)?
            .unwrap_or(1),
        target: opt_json(opt_str(row, "target")?).unwrap_or(serde_json::Value::Null),
        payload_digest: req_str(row, "payload_digest")?,
        channel: opt_str(row, "channel")?,
        input_hash: req_str(row, "input_hash")?,
        input_facts: opt_json(opt_str(row, "input_facts")?).unwrap_or(serde_json::Value::Null),
        outcome: PolicyEffect::parse(&req_str(row, "outcome")?)
            .ok_or_else(|| WorkflowError::dependency("decision_outcome_decode"))?,
        matched_rules: opt_json(opt_str(row, "matched_rules")?).unwrap_or(serde_json::Value::Null),
        explanation: opt_json(opt_str(row, "explanation")?).unwrap_or(serde_json::Value::Null),
        command_id: opt_uuid(opt_str(row, "command_id")?, "command_id")?,
        created_at: ts(row, "created_at"),
    })
}

fn check_token(s: &str, what: &str, max: usize) -> Result<String, WorkflowError> {
    let trimmed = s.trim();
    if trimmed.is_empty() || trimmed.len() > max {
        return Err(WorkflowError::forbidden(format!("{what}_invalid")));
    }
    if !trimmed
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-' | ':'))
    {
        return Err(WorkflowError::forbidden(format!("{what}_invalid")));
    }
    Ok(trimmed.to_string())
}

/// Display text — any printable content, bounded length only.
fn check_text(s: &str, what: &str, max: usize) -> Result<String, WorkflowError> {
    let trimmed = s.trim();
    if trimmed.is_empty() || trimmed.len() > max {
        return Err(WorkflowError::forbidden(format!("{what}_invalid")));
    }
    Ok(trimmed.to_string())
}

fn json_bound(v: &serde_json::Value, what: &str) -> Result<String, WorkflowError> {
    let s = v.to_string();
    if s.len() > MAX_JSON_BYTES {
        return Err(WorkflowError::forbidden(format!("{what}_bound")));
    }
    Ok(s)
}

// ---------------------------------------------------------------------------
// Policy set management
// ---------------------------------------------------------------------------

/// The digest that binds a set's rules: SHA-256 over the canonical JSON of each
/// rule's key, ordinal, effect, condition and approval spec, in the order given.
/// `upsert_set` stores it on the set and every decision cites it; the preset
/// classifier recomputes it to prove a set is exactly what a preset builds.
pub fn rules_digest(rules: &[NewPolicyRule]) -> String {
    let material = serde_json::json!(rules
        .iter()
        .map(|r| serde_json::json!({
            "rule_key": r.rule_key,
            "ordinal": r.ordinal,
            "effect": r.effect.as_str(),
            "condition": r.condition,
            "approval_spec": r.approval_spec,
        }))
        .collect::<Vec<_>>());
    digest::content_digest(&material)
}

/// Serialise every writer of one `(entity, name)` policy set for the rest of the
/// transaction: a transaction-scoped advisory lock keyed on the pair.
///
/// `upsert_set` derives the next revision from the highest stored one, so two
/// writers that both read the same highest revision would pick the same set
/// identity, and the loser would graft its rules onto the winner's row. Every
/// path that creates, activates or first-creates a revision of a set takes this
/// lock before it reads, so the second writer sees the first one's revision.
/// The lock is re-entrant within one transaction.
pub async fn lock_set_name(
    tx: &DatabaseTransaction,
    entity_id: Uuid,
    name: &str,
) -> Result<(), WorkflowError> {
    tx.query_one(stmt(
        "SELECT pg_advisory_xact_lock(hashtextextended($1, 0))::text AS locked",
        vec![format!("policy-set:{entity_id}:{name}").into()],
    ))
    .await?;
    Ok(())
}

/// Create a new revision of `(entity, name)` with its rules. When
/// `input.activate`, the previous ACTIVE revision retires in the same tx —
/// at most one ACTIVE revision per (entity, name), enforced by the unique
/// partial index.
pub async fn upsert_set(
    tx: &DatabaseTransaction,
    ctx: &ResolvedExecutionContext,
    input: &NewPolicySet,
) -> Result<PolicySetRow, WorkflowError> {
    let name = check_token(&input.name, "policy_set_name", MAX_NAME_LEN)?;
    lock_set_name(tx, ctx.entity_id(), &name).await?;
    let revision: i32 = {
        let row = tx
            .query_one(stmt(
                "SELECT COALESCE(MAX(revision), 0)::text AS max_rev FROM policy_sets \
                 WHERE entity_id = $1::uuid AND name = $2",
                vec![ctx.entity_id().to_string().into(), name.clone().into()],
            ))
            .await?
            .ok_or_else(|| WorkflowError::dependency("revision_count"))?;
        let max_rev: String = req_str(&row, "max_rev")?;
        max_rev
            .parse::<i32>()
            .map_err(|_| WorkflowError::dependency("revision_decode"))?
            + 1
    };
    if revision > 32_767 {
        return Err(WorkflowError::forbidden("policy_revision_exhausted"));
    }

    // The rules digest binds the set's content — the decision row cites
    // it so an evaluator can prove which rule bytes produced an outcome.
    let rules_digest = rules_digest(&input.rules);

    let set_id = digest::policy_set_identity(&ctx.entity_id(), &name, revision);
    let status = if input.activate {
        // Retire the current ACTIVE revision atomically with the new one.
        tx.execute(stmt(
            "UPDATE policy_sets SET status = 'RETIRED', row_version = row_version + 1 \
             WHERE entity_id = $1::uuid AND name = $2 AND status = 'ACTIVE'",
            vec![ctx.entity_id().to_string().into(), name.clone().into()],
        ))
        .await?;
        PolicySetStatus::Active
    } else {
        PolicySetStatus::Draft
    };

    let created_by = serde_json::json!({
        "kind": ctx.principal().kind_str(),
        "id": ctx.principal().id().to_string(),
        "membership_id": ctx.membership_id().to_string(),
        "authorization_version": ctx.authorization_version(),
    });

    let inserted = tx
        .query_one(stmt(
            &format!(
                "INSERT INTO policy_sets (policy_set_id, entity_id, name, revision, status, \
                 description, default_effect, rules_digest, created_by) \
                 VALUES ($1::uuid,$2::uuid,$3,$4,$5::policy_set_status,$6,$7::policy_effect,$8,$9::jsonb) \
                 ON CONFLICT (policy_set_id) DO NOTHING \
                 RETURNING {SET_COLUMNS}"
            ),
            vec![
                set_id.to_string().into(),
                ctx.entity_id().to_string().into(),
                name.clone().into(),
                revision.into(),
                status.as_str().into(),
                input.description.clone().into(),
                input.default_effect.as_str().into(),
                rules_digest.into(),
                json_bound(&created_by, "created_by")?.into(),
            ],
        ))
        .await?;

    let set = match inserted {
        Some(row) => decode_set(&row)?,
        None => {
            // The derived id already exists — replay returns the recorded row.
            fetch_set(tx, &set_id)
                .await?
                .ok_or_else(|| WorkflowError::dependency("policy_set_fetch"))?
        }
    };

    for rule in &input.rules {
        insert_rule(tx, set.policy_set_id, rule).await?;
    }
    Ok(set)
}

async fn fetch_set(
    tx: &DatabaseTransaction,
    set_id: &Uuid,
) -> Result<Option<PolicySetRow>, WorkflowError> {
    let row = tx
        .query_one(stmt(
            &format!("SELECT {SET_COLUMNS} FROM policy_sets WHERE policy_set_id = $1::uuid"),
            vec![set_id.to_string().into()],
        ))
        .await?;
    row.map(|r| decode_set(&r)).transpose()
}

async fn insert_rule(
    tx: &DatabaseTransaction,
    set_id: Uuid,
    rule: &NewPolicyRule,
) -> Result<PolicyRuleRow, WorkflowError> {
    let rule_key = check_token(&rule.rule_key, "rule_key", MAX_TOKEN_LEN)?;
    let name = check_text(&rule.name, "rule_name", MAX_NAME_LEN)?;
    let rule_id = digest::policy_rule_identity(&set_id, &rule_key);
    let row = tx
        .query_one(stmt(
            &format!(
                "INSERT INTO policy_rules (rule_id, policy_set_id, ordinal, effect, rule_key, \
                 name, condition, approval_spec) \
                 VALUES ($1::uuid,$2::uuid,$3,$4::policy_effect,$5,$6,$7::jsonb,$8::jsonb) \
                 ON CONFLICT (policy_set_id, rule_key) DO NOTHING \
                 RETURNING {RULE_COLUMNS}"
            ),
            vec![
                rule_id.to_string().into(),
                set_id.to_string().into(),
                rule.ordinal.into(),
                rule.effect.as_str().into(),
                rule_key.into(),
                name.into(),
                json_bound(&rule.condition, "condition")?.into(),
                rule.approval_spec
                    .as_ref()
                    .map(|s| json_bound(s, "approval_spec"))
                    .transpose()?
                    .into(),
            ],
        ))
        .await?;
    match row {
        Some(r) => decode_rule(&r),
        None => {
            let existing = tx
                .query_one(stmt(
                    &format!(
                        "SELECT {RULE_COLUMNS} FROM policy_rules \
                         WHERE policy_set_id = $1::uuid AND rule_key = $2"
                    ),
                    vec![set_id.to_string().into(), rule.rule_key.clone().into()],
                ))
                .await?
                .ok_or_else(|| WorkflowError::dependency("rule_fetch"))?;
            decode_rule(&existing)
        }
    }
}

/// The workspace-wide set that previews, expense submission and the Copilot gate
/// resolve to when they do not name another one.
pub const DEFAULT_SET_NAME: &str = "default";

/// Create the default set the first time it is needed (usable-core task 4).
///
/// With no active set the engine denies everything, so a new workspace could
/// never execute an approved preview or submit an expense claim. The default is
/// "review everything": no rules, and a default effect of REQUIRE_APPROVAL, so
/// each governed action waits for a person (ADR-0011's starting posture).
///
/// It is created only when the entity has NEVER had a set of that name. An owner
/// who retires or replaces it keeps that choice; this never recreates it.
/// Concurrent first uses converge: the set identity is derived from
/// (entity, name, revision) and the insert is `ON CONFLICT DO NOTHING`.
async fn ensure_default_set(
    tx: &DatabaseTransaction,
    ctx: &ResolvedExecutionContext,
) -> Result<Option<PolicySetRow>, WorkflowError> {
    lock_set_name(tx, ctx.entity_id(), DEFAULT_SET_NAME).await?;
    let ever = tx
        .query_one(stmt(
            "SELECT 1 AS one FROM policy_sets WHERE entity_id = $1::uuid AND name = $2 LIMIT 1",
            vec![ctx.entity_id().to_string().into(), DEFAULT_SET_NAME.into()],
        ))
        .await?;
    if ever.is_some() {
        return active_set(tx, ctx.entity_id(), DEFAULT_SET_NAME).await;
    }
    let set = upsert_set(
        tx,
        ctx,
        &NewPolicySet {
            name: DEFAULT_SET_NAME.to_string(),
            description: Some(
                "Default: every governed action waits for a person's approval.".to_string(),
            ),
            default_effect: PolicyEffect::RequireApproval,
            rules: Vec::new(),
            activate: true,
        },
    )
    .await?;
    Ok(Some(set))
}

/// The ACTIVE revision for `(entity, name)`, if any.
pub async fn active_set(
    tx: &DatabaseTransaction,
    entity_id: Uuid,
    name: &str,
) -> Result<Option<PolicySetRow>, WorkflowError> {
    let row = tx
        .query_one(stmt(
            &format!(
                "SELECT {SET_COLUMNS} FROM policy_sets \
                 WHERE entity_id = $1::uuid AND name = $2 AND status = 'ACTIVE'"
            ),
            vec![entity_id.to_string().into(), name.into()],
        ))
        .await?;
    row.map(|r| decode_set(&r)).transpose()
}

/// Fetch one revision explicitly (any status).
pub async fn get_set(
    tx: &DatabaseTransaction,
    entity_id: Uuid,
    name: &str,
    revision: i32,
) -> Result<Option<PolicySetRow>, WorkflowError> {
    let row = tx
        .query_one(stmt(
            &format!(
                "SELECT {SET_COLUMNS} FROM policy_sets \
                 WHERE entity_id = $1::uuid AND name = $2 AND revision = $3"
            ),
            vec![entity_id.to_string().into(), name.into(), revision.into()],
        ))
        .await?;
    row.map(|r| decode_set(&r)).transpose()
}

/// Retire the current ACTIVE set of `name` and activate `revision` — the
/// explicit revision-management command's in-tx body.
pub async fn activate(
    tx: &DatabaseTransaction,
    ctx: &ResolvedExecutionContext,
    name: &str,
    revision: i32,
) -> Result<PolicySetRow, WorkflowError> {
    lock_set_name(tx, ctx.entity_id(), name).await?;
    let target = get_set(tx, ctx.entity_id(), name, revision)
        .await?
        .ok_or_else(|| WorkflowError::not_found("policy_sets", format!("{name}@{revision}")))?;
    if target.status == PolicySetStatus::Active {
        return Ok(target);
    }
    if target.status == PolicySetStatus::Retired {
        return Err(WorkflowError::forbidden("policy_revision_retired"));
    }
    tx.execute(stmt(
        "UPDATE policy_sets SET status = 'RETIRED', row_version = row_version + 1 \
         WHERE entity_id = $1::uuid AND name = $2 AND status = 'ACTIVE'",
        vec![ctx.entity_id().to_string().into(), name.into()],
    ))
    .await?;
    let row = tx
        .query_one(stmt(
            &format!(
                "UPDATE policy_sets SET status = 'ACTIVE', row_version = row_version + 1 \
                 WHERE policy_set_id = $1::uuid AND status = 'DRAFT' \
                 RETURNING {SET_COLUMNS}"
            ),
            vec![target.policy_set_id.to_string().into()],
        ))
        .await?
        .ok_or_else(|| WorkflowError::version_conflict("policy_sets", target.policy_set_id))?;
    decode_set(&row)
}

/// The ordered rules of one set revision.
pub async fn rules_for(
    tx: &DatabaseTransaction,
    set_id: &Uuid,
) -> Result<Vec<PolicyRuleRow>, WorkflowError> {
    let rows = tx
        .query_all(stmt(
            &format!(
                "SELECT {RULE_COLUMNS} FROM policy_rules \
                 WHERE policy_set_id = $1::uuid ORDER BY ordinal, rule_key"
            ),
            vec![set_id.to_string().into()],
        ))
        .await?;
    rows.iter().map(decode_rule).collect()
}

/// The `policy_revision` token bound into envelopes and previews.
pub fn revision_token(set: &PolicySetRow) -> String {
    truncate(&format!("{}@{}", set.name, set.revision), MAX_NAME_LEN + 8)
}

// ---------------------------------------------------------------------------
// Evaluation — the deterministic pure core
// ---------------------------------------------------------------------------

/// Three-valued per-condition verdict. UNKNOWN means the predicate could
/// not establish — missing input, unparseable value, or a currency that
/// cannot be compared without an approved basis (§8.1). Unknown is never
/// a grant; on a safety rule it upgrades the outcome to review-required.
#[derive(Debug, Clone, PartialEq)]
enum Cond {
    Hit,
    Miss,
    Unknown(String),
}

fn fact<'a>(input: &'a PolicyInput, key: &str) -> Option<&'a serde_json::Value> {
    input.facts.get(key).filter(|v| !v.is_null())
}

fn fact_str<'a>(input: &'a PolicyInput, key: &str) -> Option<&'a str> {
    fact(input, key).and_then(|v| v.as_str())
}

fn eval_condition(
    cond: &serde_json::Value,
    ctx: &ResolvedExecutionContext,
    input: &PolicyInput,
) -> Cond {
    let Some(op) = cond.get("op").and_then(|o| o.as_str()) else {
        return Cond::Unknown("condition_op_missing".to_string());
    };
    match op {
        // command_type ∈ values
        "command_in" => match cond.get("values").and_then(|v| v.as_array()) {
            Some(values) => {
                if values
                    .iter()
                    .any(|v| v.as_str() == Some(&*input.command_type))
                {
                    Cond::Hit
                } else {
                    Cond::Miss
                }
            }
            None => Cond::Unknown("command_in_values_missing".to_string()),
        },
        // request channel ∈ values — the channel comes from the resolved ctx.
        "channel_in" => match cond.get("values").and_then(|v| v.as_array()) {
            Some(values) => {
                let ch = ctx.channel().as_str();
                if values.iter().any(|v| v.as_str() == Some(ch)) {
                    Cond::Hit
                } else {
                    Cond::Miss
                }
            }
            None => Cond::Unknown("channel_in_values_missing".to_string()),
        },
        // principal kind ∈ values (USER | SERVICE_PRINCIPAL)
        "principal_kind_in" => match cond.get("values").and_then(|v| v.as_array()) {
            Some(values) => {
                let kind = ctx.principal().kind_str();
                if values.iter().any(|v| v.as_str() == Some(kind)) {
                    Cond::Hit
                } else {
                    Cond::Miss
                }
            }
            None => Cond::Unknown("principal_kind_values_missing".to_string()),
        },
        // resolved capability set must hold `value`.
        "capability" => match cond.get("value").and_then(|v| v.as_str()) {
            Some(cap) => {
                if ctx.has_capability(cap) {
                    Cond::Hit
                } else {
                    Cond::Miss
                }
            }
            None => Cond::Unknown("capability_value_missing".to_string()),
        },
        // tenant scope must hold `value`.
        "scope" => match cond.get("value").and_then(|v| v.as_str()) {
            Some(scope) => {
                if ctx.scopes().iter().any(|s| s == scope) {
                    Cond::Hit
                } else {
                    Cond::Miss
                }
            }
            None => Cond::Unknown("scope_value_missing".to_string()),
        },
        // target kind ∈ values.
        "target_kind_in" => match cond.get("values").and_then(|v| v.as_array()) {
            Some(values) => {
                let kind = input
                    .target
                    .as_ref()
                    .and_then(|t| t.get("kind").or_else(|| t.get("resource_kind")))
                    .and_then(|k| k.as_str());
                match kind {
                    Some(k) if values.iter().any(|v| v.as_str() == Some(k)) => Cond::Hit,
                    Some(_) => Cond::Miss,
                    None => Cond::Unknown("target_kind_missing".to_string()),
                }
            }
            None => Cond::Unknown("target_kind_values_missing".to_string()),
        },
        // book-scoped flag.
        "book_scoped" => match cond.get("value").and_then(|v| v.as_bool()) {
            Some(expected) => {
                if (input.book_id.is_some()) == expected {
                    Cond::Hit
                } else {
                    Cond::Miss
                }
            }
            None => Cond::Unknown("book_scoped_value_missing".to_string()),
        },
        // Exact-decimal amount comparisons. The rule pins a `currency`;
        // comparing across currencies needs an approved conversion basis —
        // a mismatch is UNKNOWN, never a grant (§8.1).
        "amount_gte" | "amount_gt" | "amount_lte" | "amount_lt" => {
            let Some(amount) = fact_str(input, "amount") else {
                return Cond::Unknown("fact_missing:amount".to_string());
            };
            let Some(currency) = fact_str(input, "currency") else {
                return Cond::Unknown("fact_missing:currency".to_string());
            };
            let Some(rule_currency) = cond.get("currency").and_then(|v| v.as_str()) else {
                return Cond::Unknown("condition_currency_missing".to_string());
            };
            if currency != rule_currency {
                return Cond::Unknown(format!("currency_mismatch:{currency}!={rule_currency}"));
            }
            let Some(value) = cond.get("value").and_then(|v| v.as_str()) else {
                return Cond::Unknown("condition_value_missing".to_string());
            };
            let Ok(amount_dec) = Decimal::from_str_exact(amount) else {
                return Cond::Unknown("amount_unparseable".to_string());
            };
            let Ok(value_dec) = Decimal::from_str_exact(value) else {
                return Cond::Unknown("condition_value_unparseable".to_string());
            };
            let hit = match op {
                "amount_gte" => amount_dec >= value_dec,
                "amount_gt" => amount_dec > value_dec,
                "amount_lte" => amount_dec <= value_dec,
                _ => amount_dec < value_dec,
            };
            if hit {
                Cond::Hit
            } else {
                Cond::Miss
            }
        }
        // payload fact equality — `path` is a top-level key of `facts`.
        "fact_eq" => {
            let Some(path) = cond.get("path").and_then(|v| v.as_str()) else {
                return Cond::Unknown("fact_path_missing".to_string());
            };
            let Some(expected) = cond.get("value") else {
                return Cond::Unknown("fact_value_missing".to_string());
            };
            match fact(input, path) {
                Some(v) if v == expected => Cond::Hit,
                Some(_) => Cond::Miss,
                None => Cond::Unknown(format!("fact_missing:{path}")),
            }
        }
        // Exact-decimal comparison of a named fact against a rule value
        // (e.g. extraction confidence). Unlike the amount ops it is
        // currency-free; an absent or unparseable fact or value is UNKNOWN,
        // never a grant.
        "fact_gte" | "fact_lte" => {
            let Some(path) = cond.get("path").and_then(|v| v.as_str()) else {
                return Cond::Unknown("fact_path_missing".to_string());
            };
            let Some(value) = cond.get("value").and_then(|v| v.as_str()) else {
                return Cond::Unknown("condition_value_missing".to_string());
            };
            let Some(raw) = fact_str(input, path) else {
                return Cond::Unknown(format!("fact_missing:{path}"));
            };
            let (Ok(fact_dec), Ok(value_dec)) =
                (Decimal::from_str_exact(raw), Decimal::from_str_exact(value))
            else {
                return Cond::Unknown(format!("fact_unparseable:{path}"));
            };
            let hit = if op == "fact_gte" {
                fact_dec >= value_dec
            } else {
                fact_dec <= value_dec
            };
            if hit {
                Cond::Hit
            } else {
                Cond::Miss
            }
        }
        // Named fact is one of `values` (strings).
        "fact_in" => {
            let Some(path) = cond.get("path").and_then(|v| v.as_str()) else {
                return Cond::Unknown("fact_path_missing".to_string());
            };
            let Some(values) = cond.get("values").and_then(|v| v.as_array()) else {
                return Cond::Unknown("fact_in_values_missing".to_string());
            };
            match fact_str(input, path) {
                Some(f) if values.iter().any(|v| v.as_str() == Some(f)) => Cond::Hit,
                Some(_) => Cond::Miss,
                None => Cond::Unknown(format!("fact_missing:{path}")),
            }
        }
        _ => Cond::Unknown(format!("condition_op_unknown:{op}")),
    }
}

/// Evaluate `rules` against `(ctx, input)` — the deterministic core.
/// Deny precedence, then review-required (fired rules OR unknowns on any
/// safety rule), then allow, else the set's default effect.
pub fn evaluate(
    rules: &[PolicyRuleRow],
    default_effect: PolicyEffect,
    ctx: &ResolvedExecutionContext,
    input: &PolicyInput,
) -> PolicyVerdict {
    let mut fired: Vec<(PolicyEffect, String)> = Vec::new();
    let mut unknowns: Vec<String> = Vec::new();
    let mut detail = Vec::new();

    for rule in rules {
        let conditions = rule.condition.as_array().cloned().unwrap_or_default();
        let mut saw_unknown = false;
        let mut saw_miss = false;
        let mut rule_unknowns = Vec::new();
        if conditions.is_empty() {
            saw_unknown = true;
            rule_unknowns.push("condition_empty".to_string());
        }
        for cond in &conditions {
            match eval_condition(cond, ctx, input) {
                Cond::Hit => {}
                Cond::Miss => saw_miss = true,
                Cond::Unknown(why) => {
                    saw_unknown = true;
                    rule_unknowns.push(why);
                }
            }
        }
        if !saw_miss && !saw_unknown {
            fired.push((rule.effect, rule.rule_key.clone()));
            detail.push(serde_json::json!({
                "rule_key": rule.rule_key,
                "effect": rule.effect.as_str(),
                "verdict": "fired",
            }));
        } else if saw_unknown && !saw_miss {
            // The rule could have fired — record the uncertainty; safety
            // rules cannot grant what they cannot evaluate.
            for u in &rule_unknowns {
                unknowns.push(format!("{}:{}", rule.rule_key, u));
            }
            detail.push(serde_json::json!({
                "rule_key": rule.rule_key,
                "effect": rule.effect.as_str(),
                "verdict": "unknown",
                "unknown_conditions": rule_unknowns,
            }));
        } else {
            detail.push(serde_json::json!({
                "rule_key": rule.rule_key,
                "effect": rule.effect.as_str(),
                "verdict": "unmatched",
            }));
        }
    }

    let deny_fired = fired
        .iter()
        .filter(|(e, _)| *e == PolicyEffect::Deny)
        .map(|(_, k)| k.clone())
        .collect::<Vec<_>>();
    let review_fired = fired
        .iter()
        .filter(|(e, _)| *e == PolicyEffect::RequireApproval)
        .map(|(_, k)| k.clone())
        .collect::<Vec<_>>();
    let allow_fired = fired
        .iter()
        .filter(|(e, _)| *e == PolicyEffect::Allow)
        .map(|(_, k)| k.clone())
        .collect::<Vec<_>>();

    let (outcome, requirements) = if !deny_fired.is_empty() {
        (PolicyEffect::Deny, None)
    } else if !review_fired.is_empty() {
        (
            PolicyEffect::RequireApproval,
            Some(merge_approval_specs(rules, &review_fired)),
        )
    } else if !unknowns.is_empty() {
        // Nothing granted but something could not be evaluated — review.
        (
            PolicyEffect::RequireApproval,
            Some(serde_json::json!({
                "kind": "any_member",
                "quorum": 1,
                "sod": "requester_neq_approver",
                "reason": "unverifiable_input",
            })),
        )
    } else if !allow_fired.is_empty() {
        (PolicyEffect::Allow, None)
    } else {
        (default_effect, None)
    };

    PolicyVerdict {
        outcome,
        approval_requirements: requirements,
        matched_rules: serde_json::json!(detail),
        unknowns,
        explanation: serde_json::json!({
            "precedence": "DENY > REQUIRE_APPROVAL > ALLOW > default",
            "fired": fired.iter().map(|(_, k)| k.clone()).collect::<Vec<_>>(),
        }),
    }
}

/// Merge REQUIRE_APPROVAL specs: max quorum, union of approver sets /
/// capabilities, strictest SoD (any `requester_neq_approver` wins).
fn merge_approval_specs(rules: &[PolicyRuleRow], fired: &[String]) -> serde_json::Value {
    let fired_set: BTreeSet<&str> = fired.iter().map(String::as_str).collect();
    let mut quorum: i64 = 1;
    let mut memberships = BTreeSet::new();
    let mut capabilities = BTreeSet::new();
    let mut any_member = false;
    let mut sod = "none";
    for rule in rules
        .iter()
        .filter(|r| fired_set.contains(r.rule_key.as_str()))
    {
        let Some(spec) = &rule.approval_spec else {
            continue;
        };
        if let Some(q) = spec.get("quorum").and_then(|q| q.as_i64()) {
            quorum = quorum.max(q);
        }
        match spec.get("kind").and_then(|k| k.as_str()) {
            Some("memberships") => {
                if let Some(ids) = spec.get("membership_ids").and_then(|v| v.as_array()) {
                    for id in ids.iter().filter_map(|v| v.as_str()) {
                        memberships.insert(id.to_string());
                    }
                }
            }
            Some("capability") => {
                if let Some(cap) = spec.get("capability").and_then(|c| c.as_str()) {
                    capabilities.insert(cap.to_string());
                }
            }
            Some("any_member") => any_member = true,
            _ => {}
        }
        if spec.get("sod").and_then(|s| s.as_str()) == Some("requester_neq_approver") {
            sod = "requester_neq_approver";
        }
    }
    serde_json::json!({
        "quorum": quorum,
        "membership_ids": memberships.into_iter().collect::<Vec<_>>(),
        "capabilities": capabilities.into_iter().collect::<Vec<_>>(),
        "any_member": any_member,
        "sod": sod,
    })
}

// ---------------------------------------------------------------------------
// Decision recording
// ---------------------------------------------------------------------------

/// Evaluate and record the decision in the caller's transaction. The
/// decision row dedupes on the canonical input hash — the same facts under
/// the same rule set return the same recorded decision, which is what
/// "deterministic" means durably.
pub async fn evaluate_and_record(
    tx: &DatabaseTransaction,
    ctx: &ResolvedExecutionContext,
    set_name: &str,
    input: &PolicyInput,
    command_id: Option<Uuid>,
) -> Result<(PolicyDecisionRow, PolicyVerdict), WorkflowError> {
    let set = active_set(tx, ctx.entity_id(), set_name).await?;
    evaluate_with_set(tx, ctx, set, input, command_id).await
}

/// [`evaluate_and_record`] for the product flows that must work in a brand-new
/// workspace (preview creation, expense submission): when the named set is the
/// default one and none exists yet, create the "review everything" default
/// first. The explicit `workflow.policy.evaluate` command stays strict
/// (missing set = DENY) so authoring and testing behave as documented.
pub async fn evaluate_and_record_defaulting(
    tx: &DatabaseTransaction,
    ctx: &ResolvedExecutionContext,
    set_name: &str,
    input: &PolicyInput,
    command_id: Option<Uuid>,
) -> Result<(PolicyDecisionRow, PolicyVerdict), WorkflowError> {
    let mut set = active_set(tx, ctx.entity_id(), set_name).await?;
    if set.is_none() && set_name == DEFAULT_SET_NAME {
        set = ensure_default_set(tx, ctx).await?;
    }
    evaluate_with_set(tx, ctx, set, input, command_id).await
}

async fn evaluate_with_set(
    tx: &DatabaseTransaction,
    ctx: &ResolvedExecutionContext,
    set: Option<PolicySetRow>,
    input: &PolicyInput,
    command_id: Option<Uuid>,
) -> Result<(PolicyDecisionRow, PolicyVerdict), WorkflowError> {
    let rules = match &set {
        Some(s) => rules_for(tx, &s.policy_set_id).await?,
        None => Vec::new(),
    };
    let default_effect = set
        .as_ref()
        .map(|s| s.default_effect)
        .unwrap_or(PolicyEffect::Deny);
    let verdict = evaluate(&rules, default_effect, ctx, input);
    let row = record_decision(tx, ctx, set.as_ref(), input, &verdict, command_id).await?;
    Ok((row, verdict))
}

async fn record_decision(
    tx: &DatabaseTransaction,
    ctx: &ResolvedExecutionContext,
    set: Option<&PolicySetRow>,
    input: &PolicyInput,
    verdict: &PolicyVerdict,
    command_id: Option<Uuid>,
) -> Result<PolicyDecisionRow, WorkflowError> {
    let revision = set
        .map(revision_token)
        .unwrap_or_else(|| "none".to_string());
    let input_json = serde_json::json!({
        "entity_id": ctx.entity_id().to_string(),
        "book_id": input.book_id.map(|b| b.to_string()),
        "principal": {
            "kind": ctx.principal().kind_str(),
            "id": ctx.principal().id().to_string(),
        },
        "membership_id": ctx.membership_id().to_string(),
        "authorization_version": ctx.authorization_version(),
        "scopes": ctx.scopes(),
        "capabilities": ctx.capabilities(),
        "command_type": input.command_type,
        "contract_version": input.contract_version,
        "target": input.target,
        "payload_digest": input.payload_digest,
        "channel": ctx.channel().as_str(),
        "facts": input.facts,
    });
    let input_hash = digest::policy_input_hash(&input_json);
    let decision_id =
        digest::policy_decision_identity(set.map(|s| &s.policy_set_id), &revision, &input_hash);
    let principal = serde_json::json!({
        "kind": ctx.principal().kind_str(),
        "id": ctx.principal().id().to_string(),
    });
    let scopes = serde_json::json!(ctx.scopes().iter().collect::<Vec<_>>());
    let capabilities = serde_json::json!(ctx.capabilities().iter().collect::<Vec<_>>());
    let channel = ctx.channel().as_str();

    let row = tx
        .query_one(stmt(
            &format!(
                "INSERT INTO policy_decisions (decision_id, entity_id, book_id, policy_set_id, \
                 policy_revision, principal, membership_id, authorization_version, scopes, \
                 capabilities, command_type, contract_version, target, payload_digest, channel, \
                 input_hash, input_facts, outcome, matched_rules, explanation, command_id) \
                 VALUES ($1::uuid,$2::uuid,$3::uuid,$4::uuid,$5,$6::jsonb,$7::uuid,$8,$9::jsonb, \
                 $10::jsonb,$11,$12,$13::jsonb,$14,$15,$16,$17::jsonb,$18::policy_effect,$19::jsonb,$20::jsonb, \
                 $21::uuid) \
                 ON CONFLICT (decision_id) DO NOTHING \
                 RETURNING {DECISION_COLUMNS}"
            ),
            vec![
                decision_id.to_string().into(),
                ctx.entity_id().to_string().into(),
                input.book_id.map(|b| b.to_string()).into(),
                set.map(|s| s.policy_set_id.to_string()).into(),
                revision.into(),
                json_bound(&principal, "principal")?.into(),
                ctx.membership_id().to_string().into(),
                ctx.authorization_version().into(),
                json_bound(&scopes, "scopes")?.into(),
                json_bound(&capabilities, "capabilities")?.into(),
                input.command_type.clone().into(),
                input.contract_version.into(),
                input
                    .target
                    .as_ref()
                    .map(|t| json_bound(t, "target"))
                    .transpose()?
                    .into(),
                input.payload_digest.clone().into(),
                channel.into(),
                input_hash.into(),
                json_bound(&input.facts, "input_facts")?.into(),
                verdict.outcome.as_str().into(),
                json_bound(&verdict.matched_rules, "matched_rules")?.into(),
                json_bound(&verdict.explanation, "explanation")?.into(),
                command_id.map(|c| c.to_string()).into(),
            ],
        ))
        .await?;

    match row {
        Some(r) => decode_decision(&r),
        None => get_decision(tx, &decision_id)
            .await?
            .ok_or_else(|| WorkflowError::dependency("decision_fetch")),
    }
}

pub async fn get_decision(
    tx: &DatabaseTransaction,
    decision_id: &Uuid,
) -> Result<Option<PolicyDecisionRow>, WorkflowError> {
    let row = tx
        .query_one(stmt(
            &format!(
                "SELECT {DECISION_COLUMNS} FROM policy_decisions WHERE decision_id = $1::uuid"
            ),
            vec![decision_id.to_string().into()],
        ))
        .await?;
    row.map(|r| decode_decision(&r)).transpose()
}

/// The recorded decisions with these ids in `entity_id`, for read-time words.
pub async fn decisions_by_ids(
    tx: &DatabaseTransaction,
    entity_id: Uuid,
    ids: &[Uuid],
) -> Result<Vec<PolicyDecisionRow>, WorkflowError> {
    if ids.is_empty() {
        return Ok(Vec::new());
    }
    let rows = tx
        .query_all(stmt(
            &format!(
                "SELECT {DECISION_COLUMNS} FROM policy_decisions \
                 WHERE entity_id = $1::uuid AND decision_id = ANY($2::uuid[])"
            ),
            vec![entity_id.to_string().into(), uuid_array(ids)],
        ))
        .await?;
    rows.iter().map(decode_decision).collect()
}

/// The ordered rules of several set revisions at once.
pub async fn rules_for_sets(
    tx: &DatabaseTransaction,
    set_ids: &[Uuid],
) -> Result<Vec<PolicyRuleRow>, WorkflowError> {
    if set_ids.is_empty() {
        return Ok(Vec::new());
    }
    let rows = tx
        .query_all(stmt(
            &format!(
                "SELECT {RULE_COLUMNS} FROM policy_rules \
                 WHERE policy_set_id = ANY($1::uuid[]) ORDER BY policy_set_id, ordinal, rule_key"
            ),
            vec![uuid_array(set_ids)],
        ))
        .await?;
    rows.iter().map(decode_rule).collect()
}

fn uuid_array(ids: &[Uuid]) -> sea_orm::Value {
    sea_orm::Value::Array(
        sea_orm::sea_query::ArrayType::String,
        Some(Box::new(
            ids.iter()
                .map(|i| sea_orm::Value::from(i.to_string()))
                .collect(),
        )),
    )
}

pub async fn list_decisions(
    tx: &DatabaseTransaction,
    entity_id: Uuid,
    limit: i64,
) -> Result<Vec<PolicyDecisionRow>, WorkflowError> {
    let rows = tx
        .query_all(stmt(
            &format!(
                "SELECT {DECISION_COLUMNS} FROM policy_decisions \
                 WHERE entity_id = $1::uuid ORDER BY created_at DESC, decision_id LIMIT $2"
            ),
            vec![entity_id.to_string().into(), limit.clamp(1, 200).into()],
        ))
        .await?;
    rows.iter().map(decode_decision).collect()
}
