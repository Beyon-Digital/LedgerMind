//! Autonomy (AI-first surface, requirements 5.1 to 5.6, ADR-0011 item 3): what
//! the workspace lets the AI do on its own, read in words, and the one command
//! that changes it.
//!
//! [`autonomy`] reads the active `default` policy set and says which preset it
//! is ([`presets::classify`]: a set is "Review everything" or "Routine on its
//! own" only when it is exactly what that preset's builder produces, anything
//! else is "Custom"), what the AI may do on its own, what always needs a person
//! (the floor rules and every review-always tool), what it can never do
//! ([`act_gate::EXCLUDED_IN_WORDS`]), who set it and when, and whether the
//! caller may change it.
//!
//! [`apply_preset`] (`workflow.policy.apply_preset`) is that change. It is a
//! person's command: [`require_user_principal`] runs first, an AI-originated
//! call is refused by `act_gate::excluded_reason` (the `workflow.policy.`
//! prefix), and `policy:manage` is the boundary capability. It needs the
//! revision the person was looking at, builds the set with the preset's own
//! builder from a cap canonicalised through `format_money`, and activates it as
//! the workspace's `default` set in one unit of work. Held approvals and recorded
//! decisions keep the revision they were judged by: nothing here rewrites them,
//! only evaluations after the change cite the new revision (requirement 5.6).

use std::collections::HashSet;

use chrono::{DateTime, Utc};
use rust_decimal::Decimal;
use sea_orm::{ConnectionTrait, DatabaseTransaction, DbBackend, Statement};
use serde_json::{json, Value};
use uuid::Uuid;

use crate::db::DbRegistry;
use crate::finance::authorization::{Principal, ResolvedExecutionContext};
use crate::finance::commands::error::CommandError;
use crate::finance::commands::principal::require_user_principal;
use crate::finance::commands::uow::{self, Execution};
use crate::finance::context::error as vocab;
use crate::finance::copilot::act_gate::{EXCLUDED_IN_WORDS, FLOOR_EXAMPLES};
use crate::finance::copilot::activity::{self, operation_words};
use crate::finance::copilot::presets::{self, Preset};
use crate::finance::copilot::reach::registry::all_tools;
use crate::finance::copilot::reach::Review;
use crate::finance::copilot::readable;
use crate::finance::workflow::policy::{self, DEFAULT_SET_NAME};
use crate::finance::workflow::service::{
    bid, effect, envelope, EFFECT_POLICY_SET, OP_POLICY_ACTIVATE, OP_POLICY_UPSERT,
};
use crate::finance::workflow::types::{PolicyEffect, PolicySetRow};
use crate::render::{format_money, format_utc_isoformat, FOUR_PLACES};

/// The operation name of the command.
pub const OP_APPLY_PRESET: &str = "workflow.policy.apply_preset";

/// The refusal reasons of [`apply_preset`], all `FORBIDDEN` except the two
/// revision ones (`VERSION_CONFLICT`: the person's view is out of date).
pub const STALE_POLICY_REVISION: &str = "stale_policy_revision";
pub const POLICY_REVISION_REQUIRED: &str = "policy_revision_required";

/// The most a cap may be: `NUMERIC(28,4)` holds under 10^24.
const MAX_CAP: i128 = 10i128.pow(24);

// ---------------------------------------------------------------------------
// The read
// ---------------------------------------------------------------------------

fn dependency(what: &str, e: impl std::fmt::Display) -> CommandError {
    CommandError::dependency(format!("autonomy:{what}:{e}"))
}

/// The workspace's base currency, which a Routine cap is in.
async fn base_currency(tx: &DatabaseTransaction) -> Result<String, CommandError> {
    let row = tx
        .query_one(Statement::from_string(
            DbBackend::Postgres,
            "SELECT base_currency FROM workspace_preferences WHERE singleton = TRUE".to_string(),
        ))
        .await?
        .ok_or_else(|| dependency("base_currency", "missing"))?;
    Ok(row.try_get::<String>("", "base_currency")?)
}

/// Has this workspace ever had a `default` set? One that never has gets
/// "Review everything" the first time the gate needs it; one that has, and has
/// none active now, has an engine that refuses every governed AI write.
async fn ever_had_a_set(
    tx: &DatabaseTransaction,
    ctx: &ResolvedExecutionContext,
) -> Result<bool, CommandError> {
    Ok(tx
        .query_one(Statement::from_sql_and_values(
            DbBackend::Postgres,
            "SELECT 1 AS one FROM policy_sets WHERE entity_id = $1::uuid AND name = $2 LIMIT 1",
            [ctx.entity_id().to_string().into(), DEFAULT_SET_NAME.into()],
        ))
        .await?
        .is_some())
}

/// What the AI may do on its own under a set, as one sentence.
fn summary(preset: &Preset, default_effect: PolicyEffect) -> String {
    match preset {
        Preset::ReviewEverything => {
            "Nothing is done on its own: every change Copilot proposes waits for a person."
                .to_string()
        }
        Preset::RoutineOnItsOwn { cap, currency } => format!(
            "Journals up to {cap} {currency} dated in an open period are posted on their own. \
             Writes into a period that is not open are refused. Everything else waits for a person."
        ),
        Preset::Custom => format!(
            "Custom rules apply, listed below. {}.",
            default_words(default_effect)
        ),
    }
}

/// What a set does with a change none of its rules covers.
fn default_words(effect: PolicyEffect) -> &'static str {
    match effect {
        PolicyEffect::RequireApproval => "Anything no rule covers waits for a person",
        PolicyEffect::Allow => "Anything no rule covers is allowed",
        PolicyEffect::Deny => "Anything no rule covers is refused",
    }
}

fn lower_first(text: &str) -> String {
    let mut chars = text.chars();
    chars
        .next()
        .map(|first| first.to_lowercase().chain(chars).collect())
        .unwrap_or_default()
}

/// What always needs a person, whatever any policy says: each floor rule, then
/// every review-always tool, each as a sentence.
pub fn always_needs_a_person() -> Vec<String> {
    let mut out: Vec<String> = FLOOR_EXAMPLES
        .iter()
        .filter_map(|op| readable::floor_words(op))
        .collect();
    let mut tools: Vec<String> = all_tools()
        .iter()
        .filter(|t| t.review() == Review::Always)
        .map(|t| {
            format!(
                "Always needs a person: {}",
                lower_first(&operation_words(t.op()))
            )
        })
        .collect();
    tools.sort();
    tools.dedup();
    out.extend(tools);
    out
}

/// What the AI can never do, each as a sentence.
pub fn never_the_ai() -> Vec<String> {
    EXCLUDED_IN_WORDS
        .iter()
        .map(|row| row.in_words.to_string())
        .collect()
}

/// The author of a set: a person's id when the set was written by one.
fn author(set: &PolicySetRow) -> Option<Uuid> {
    (set.created_by.get("kind").and_then(Value::as_str) == Some("USER"))
        .then(|| set.created_by.get("id").and_then(Value::as_str))
        .flatten()
        .and_then(|id| Uuid::parse_str(id).ok())
}

/// Who made the active revision active, and when: the person and completion time
/// of the latest succeeded command that activated it (`apply_preset`,
/// `upsert_set` with `activate`, or `activate` on a draft), which is not the
/// author and creation time of a draft activated later. A revision no such
/// command activated (the gate's first-use default, a seeded set) falls back to
/// its own author and creation time. The person is `None` when no person did it.
async fn last_change(
    tx: &DatabaseTransaction,
    set: &PolicySetRow,
) -> Result<(Option<Uuid>, Option<DateTime<Utc>>), CommandError> {
    let row = tx
        .query_one(Statement::from_sql_and_values(
            DbBackend::Postgres,
            format!(
                "SELECT principal_kind, principal_id::text AS principal_id, completed_at \
                 FROM command_receipts \
                 WHERE state = 'SUCCEEDED' \
                   AND operation IN ('{OP_APPLY_PRESET}', '{OP_POLICY_UPSERT}', '{OP_POLICY_ACTIVATE}') \
                   AND result->>'policy_set_id' = $1 \
                   AND COALESCE(result->>'status', 'ACTIVE') = 'ACTIVE' \
                 ORDER BY completed_at DESC NULLS LAST, created_at DESC \
                 LIMIT 1"
            ),
            [set.policy_set_id.to_string().into()],
        ))
        .await?;
    let Some(row) = row else {
        return Ok((author(set), set.created_at));
    };
    let kind = row.try_get::<String>("", "principal_kind")?;
    let by = (kind == "USER")
        .then(|| row.try_get::<String>("", "principal_id").ok())
        .flatten()
        .and_then(|id| Uuid::parse_str(&id).ok());
    let at = row
        .try_get::<Option<DateTime<Utc>>>("", "completed_at")?
        .or(set.created_at);
    Ok((by, at))
}

/// `reads/workflow/autonomy`: the active preset in words.
///
/// `{preset, label, summary, revision, policy_set_id, changed_by_name,
/// changed_at, cap, currency, base_currency, default_words, rules,
/// always_person, never, can_change, who_can_change}`. `revision` is the
/// active set's revision (0 when none is active) and is what
/// [`apply_preset`] needs as `expected_policy_revision`. `cap` and `currency`
/// are present only for "Routine on its own", the cap as a `format_money`
/// string. `changed_by_name` and `changed_at` are the person who made the active
/// revision active and when ([`last_change`]), so a draft activated later is
/// attributed to the person who activated it, on that day.
pub async fn autonomy(
    tx: &DatabaseTransaction,
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
) -> Result<Value, CommandError> {
    let active = policy::active_set(tx, ctx.entity_id(), DEFAULT_SET_NAME)
        .await
        .map_err(|e| dependency("active_set", e))?;
    let base = base_currency(tx).await?;
    let can_change =
        ctx.has_capability("policy:manage") && matches!(ctx.principal(), Principal::User(_));
    let who_can_change = "Only the company owner can change this";

    let Some(set) = active else {
        let had = ever_had_a_set(tx, ctx).await?;
        let (preset, summary) = if had {
            (
                Preset::Custom,
                "No policy is active, so every change Copilot proposes is refused until one is \
                 chosen."
                    .to_string(),
            )
        } else {
            (
                Preset::ReviewEverything,
                summary(&Preset::ReviewEverything, PolicyEffect::RequireApproval),
            )
        };
        return Ok(json!({
            "preset": preset.code(),
            "label": preset.label(),
            "summary": summary,
            "revision": 0,
            "policy_set_id": Value::Null,
            "changed_by_name": Value::Null,
            "changed_at": Value::Null,
            "cap": Value::Null,
            "currency": Value::Null,
            "base_currency": base,
            "default_words": default_words(PolicyEffect::RequireApproval),
            "rules": [],
            "always_person": always_needs_a_person(),
            "never": never_the_ai(),
            "can_change": can_change,
            "who_can_change": who_can_change,
        }));
    };

    let rules = policy::rules_for(tx, &set.policy_set_id)
        .await
        .map_err(|e| dependency("rules", e))?;
    let preset = presets::classify(&set, &rules);
    let (changed_by_user, changed_at) = last_change(tx, &set).await?;
    let names = match changed_by_user {
        Some(user) => activity::names(registry, ctx.entity_id(), &HashSet::from([user])).await?,
        None => Default::default(),
    };
    let changed_by = changed_by_user.and_then(|user| names.get(&user).cloned());
    let (cap, currency) = match &preset {
        Preset::RoutineOnItsOwn { cap, currency } => (json!(cap), json!(currency)),
        _ => (Value::Null, Value::Null),
    };
    Ok(json!({
        "preset": preset.code(),
        "label": preset.label(),
        "summary": summary(&preset, set.default_effect),
        "revision": set.revision,
        "policy_set_id": set.policy_set_id.to_string(),
        "changed_by_name": changed_by,
        "changed_at": changed_at.map(format_utc_isoformat),
        "cap": cap,
        "currency": currency,
        "base_currency": base,
        "default_words": default_words(set.default_effect),
        "rules": rules
            .iter()
            .map(|rule| json!({
                "rule_key": rule.rule_key,
                "effect": rule.effect.as_str(),
                "words": readable::rule_sentence(rule),
            }))
            .collect::<Vec<_>>(),
        "always_person": always_needs_a_person(),
        "never": never_the_ai(),
        "can_change": can_change,
        "who_can_change": who_can_change,
    }))
}

// ---------------------------------------------------------------------------
// The command
// ---------------------------------------------------------------------------

/// A request to apply a preset, as it arrives.
#[derive(Debug, Clone, Default)]
pub struct ApplyPreset {
    /// `review_everything` or `routine_on_its_own`.
    pub preset: String,
    /// Routine only: a positive amount in the base currency, as text, with at
    /// most four fractional digits.
    pub cap: Option<String>,
    /// Routine only: the workspace base currency.
    pub currency: Option<String>,
    /// The revision the person was looking at ([`autonomy`]'s `revision`).
    /// Required: a missing or out-of-date one refuses and changes nothing.
    pub expected_policy_revision: Option<i64>,
}

/// A request that has passed every check that needs no database.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Plan {
    ReviewEverything,
    Routine { cap: String, currency: String },
}

fn refusal(reason: &str) -> CommandError {
    CommandError::forbidden(reason)
}

/// Parse a cap: exact decimal text, positive, at most four fractional digits,
/// under the column's magnitude, canonicalised through `format_money`.
fn canonical_cap(raw: &str) -> Result<String, CommandError> {
    let cap = Decimal::from_str_exact(raw.trim()).map_err(|_| refusal("cap_invalid"))?;
    if cap <= Decimal::ZERO {
        return Err(refusal("cap_not_positive"));
    }
    if cap.round_dp(FOUR_PLACES) != cap {
        return Err(refusal("cap_too_precise"));
    }
    if cap >= Decimal::from_i128_with_scale(MAX_CAP, 0) {
        return Err(refusal("cap_too_large"));
    }
    Ok(format_money(&cap))
}

/// Everything checkable without the database: the preset, its cap and currency,
/// and that the person said which revision they were looking at.
fn plan(request: &ApplyPreset) -> Result<(Plan, i64), CommandError> {
    let plan = match request.preset.as_str() {
        "review_everything" => {
            if request.cap.is_some() || request.currency.is_some() {
                return Err(refusal("preset_takes_no_cap"));
            }
            Plan::ReviewEverything
        }
        "routine_on_its_own" => {
            let cap = request
                .cap
                .as_deref()
                .ok_or_else(|| refusal("cap_required"))?;
            let currency = request
                .currency
                .as_deref()
                .ok_or_else(|| refusal("currency_required"))?;
            if currency.len() != 3 || !currency.chars().all(|c| c.is_ascii_uppercase()) {
                return Err(refusal("currency_invalid"));
            }
            Plan::Routine {
                cap: canonical_cap(cap)?,
                currency: currency.to_string(),
            }
        }
        _ => return Err(refusal("preset_unknown")),
    };
    let expected = request.expected_policy_revision.ok_or_else(|| {
        CommandError::new(
            vocab::VERSION_CONFLICT,
            POLICY_REVISION_REQUIRED,
            "read the autonomy settings and resubmit with their revision",
        )
    })?;
    Ok((plan, expected))
}

fn stale() -> CommandError {
    CommandError::new(
        vocab::VERSION_CONFLICT,
        STALE_POLICY_REVISION,
        "read the autonomy settings again and resubmit with the current revision",
    )
}

/// `workflow.policy.apply_preset`: activate a preset as the workspace's `default`
/// set, in one unit of work, when the person's view of it is current.
///
/// Refuses, writing nothing: a non-person, a request that is not a preset with
/// its cap, a currency that is not the workspace's, and a missing or stale
/// `expected_policy_revision`. Otherwise the preset's own builder makes the set
/// (the cap already canonical) and [`policy::upsert_set`] activates it as the next
/// revision. Every writer of the `default` set (this command, `upsert_set`,
/// `activate`, the gate's first-use creation) takes [`policy::lock_set_name`], so
/// two people applying at once serialise, and the second sees the first's
/// revision and is refused as stale.
pub async fn apply_preset(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
    request: ApplyPreset,
) -> Result<Execution, CommandError> {
    require_user_principal(ctx)?;
    let (plan, expected) = plan(&request)?;
    let echo = match &plan {
        Plan::ReviewEverything => json!({
            "preset": "review_everything",
            "expected_policy_revision": expected,
        }),
        Plan::Routine { cap, currency } => json!({
            "preset": "routine_on_its_own",
            "cap": cap,
            "currency": currency,
            "expected_policy_revision": expected,
        }),
    };
    let env = envelope(
        ctx,
        OP_APPLY_PRESET,
        idempotency_key,
        echo,
        None,
        None,
        None,
    );
    uow::execute(registry, ctx, env, move |tx, inv| {
        Box::pin(async move {
            let ctx = &inv.context;
            policy::lock_set_name(tx, ctx.entity_id(), DEFAULT_SET_NAME)
                .await
                .map_err(CommandError::from)?;
            let new_set = match &plan {
                Plan::ReviewEverything => presets::review_everything(),
                Plan::Routine { cap, currency } => {
                    if *currency != base_currency(tx).await? {
                        return Err(refusal("currency_not_base"));
                    }
                    presets::routine_on_its_own(cap, currency)
                        .map_err(|e| refusal(&format!("preset_invalid:{e}")))?
                }
            };
            let current = policy::active_set(tx, ctx.entity_id(), DEFAULT_SET_NAME)
                .await
                .map_err(CommandError::from)?
                .map_or(0, |set| i64::from(set.revision));
            if current != expected {
                return Err(stale());
            }
            let set = policy::upsert_set(tx, ctx, &new_set)
                .await
                .map_err(CommandError::from)?;
            let mut result = json!({
                "policy_set_id": set.policy_set_id.to_string(),
                "revision": set.revision,
                "policy_revision": policy::revision_token(&set),
                "preset": match &plan {
                    Plan::ReviewEverything => "review_everything",
                    Plan::Routine { .. } => "routine_on_its_own",
                },
            });
            if let Plan::Routine { cap, currency } = &plan {
                result["cap"] = json!(cap);
                result["currency"] = json!(currency);
            }
            Ok(uow::succeeded(
                result,
                vec![bid("policy_sets", set.policy_set_id)],
                vec![effect(
                    EFFECT_POLICY_SET,
                    format!("policy-set:{}", set.policy_set_id),
                    None,
                    Some(set.policy_set_id.to_string()),
                )],
            ))
        })
    })
    .await
}

#[cfg(test)]
mod tests;
