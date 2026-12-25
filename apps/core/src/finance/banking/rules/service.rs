//! The rule commands: save, archive, reorder, apply, and the automatic apply
//! that follows a statement import.
//!
//! Applying never posts anything itself. Each line goes through
//! `quick_entry::categorize_line`, which is one `banking.line.categorize`
//! command with its own receipt and transaction, so what holds for a person
//! categorising a line by hand (at most once, session consistency, the
//! already-recorded check, the capabilities) holds here unchanged.

use std::collections::{HashMap, HashSet};

use sea_orm::{ConnectionTrait, DatabaseTransaction};
use serde_json::{json, Value};
use uuid::Uuid;

use super::super::digest;
use super::super::error::BankingError;
use super::super::rowutil::{opt_str, stmt};
use super::matcher::Matcher;
use super::store::{self, Line, KEY_PREFIX};
use super::types::{RuleDraft, RuleRow, MAX_ACTIVE_RULES, MAX_MEMO, MAX_PRIORITY};
use crate::db::routing;
use crate::db::DbRegistry;
use crate::finance::authorization::{
    capability as cap, open_routing_target, resolve_context, verify_execution_binding, Principal,
    RequestChannel, ResolvedExecutionContext, Selection,
};
use crate::finance::commands::envelope::{CommandEnvelope, CommandTarget};
use crate::finance::commands::error::CommandError;
use crate::finance::commands::types::{BusinessId, CommandReceipt, NewEffect, OutcomeKind};
use crate::finance::commands::uow::{self, Execution};
use crate::finance::quick_entry::{categorize_line, CategorizeSpec};
use crate::finance::reconciliation::service::categorized;

pub const OP_UPSERT: &str = "banking.rule.upsert";
pub const OP_ARCHIVE: &str = "banking.rule.archive";
pub const OP_REORDER: &str = "banking.rule.reorder";
pub const OP_SET_PAUSED: &str = "banking.rule.set_paused";
pub const OP_APPLY: &str = "banking.rule.apply";
const EFFECT_RULE: &str = "BANK_RULE";
const RULE_KIND: &str = "bank_rules";

/// Most lines one import commit categorises on its own.
const MAX_AUTO_APPLY: usize = 100;

const CATEGORISED: &str = "CATEGORISED";
const ALREADY: &str = "ALREADY_CATEGORISED";
const REFUSED: &str = "REFUSED";

/// One line of `banking.rule.apply`: the line, and the rule the person saw.
#[derive(Debug, Clone)]
pub struct ApplyLine {
    pub bank_line_id: Uuid,
    pub rule_id: Uuid,
    pub expected_rule_version: Option<i64>,
}

fn require(ctx: &ResolvedExecutionContext, capability: &str) -> Result<(), CommandError> {
    if !ctx.has_capability(capability) {
        return Err(CommandError::forbidden(format!("capability:{capability}")));
    }
    Ok(())
}

fn require_manage(ctx: &ResolvedExecutionContext) -> Result<(), CommandError> {
    require(ctx, cap::BANK_MATCH)?;
    require(ctx, cap::JOURNAL_POST)
}

/// Auto-apply posts later without a click, so only a person at a screen who
/// could post the entry now may switch it on (requirement 6.3).
fn require_auto_apply(ctx: &ResolvedExecutionContext) -> Result<(), CommandError> {
    if !matches!(ctx.principal(), Principal::User(_))
        || matches!(ctx.channel(), RequestChannel::Mcp | RequestChannel::Worker)
    {
        return Err(CommandError::forbidden("auto_apply_needs_a_person"));
    }
    require(ctx, cap::JOURNAL_ADJUST)
}

fn envelope(
    ctx: &ResolvedExecutionContext,
    operation: &str,
    idempotency_key: &str,
    payload: Value,
    target: Option<CommandTarget>,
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
        posting: None,
    }
}

fn target(rule_id: Uuid, expected_version: Option<i64>) -> CommandTarget {
    CommandTarget {
        resource_kind: RULE_KIND.to_string(),
        resource_id: rule_id.to_string(),
        expected_version,
    }
}

fn changed(ids: &[Uuid]) -> (Vec<BusinessId>, Vec<NewEffect>) {
    ids.iter()
        .map(|id| {
            (
                BusinessId {
                    kind: RULE_KIND.to_string(),
                    id: id.to_string(),
                },
                NewEffect {
                    effect_kind: EFFECT_RULE.to_string(),
                    effect_key: format!("bank-rule:{id}"),
                    target_book_id: None,
                    target: Some(id.to_string()),
                    request_digest: None,
                    outcome: OutcomeKind::Succeeded,
                    result_ref: Some(id.to_string()),
                },
            )
        })
        .unzip()
}

/// The active rule a command names, at the version it read.
async fn editable(
    tx: &DatabaseTransaction,
    entity_id: Uuid,
    rule_id: Uuid,
    expected_version: i64,
) -> Result<RuleRow, BankingError> {
    let rule = store::get(tx, entity_id, rule_id)
        .await?
        .ok_or_else(|| BankingError::not_found(RULE_KIND, rule_id))?;
    if !rule.active {
        return Err(BankingError::forbidden("rule_archived"));
    }
    if rule.row_version != expected_version {
        return Err(BankingError::version_conflict(RULE_KIND, rule_id));
    }
    Ok(rule)
}

/// `banking.rule.upsert` — create a rule (`existing` is `None`) or replace what
/// one says, at the version the caller read.
pub async fn upsert(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
    existing: Option<(Uuid, i64)>,
    draft: RuleDraft,
) -> Result<Execution, CommandError> {
    require_manage(ctx)?;
    let draft = draft.checked()?;
    if draft.auto_apply {
        require_auto_apply(ctx)?;
    }
    let mut payload = draft.to_json();
    payload["rule_id"] = json!(existing.map(|(id, _)| id.to_string()));
    payload["expected_version"] = json!(existing.map(|(_, version)| version));
    let env = envelope(
        ctx,
        OP_UPSERT,
        idempotency_key,
        payload,
        existing.map(|(id, version)| target(id, Some(version))),
    );
    uow::execute(registry, ctx, env, move |tx, inv| {
        Box::pin(async move {
            let entity_id = inv.envelope.entity_id;
            store::lock_rules(tx, entity_id).await?;
            store::check_references(tx, entity_id, &draft).await?;
            let rule_id = match existing {
                Some((rule_id, expected)) => {
                    let current = editable(tx, entity_id, rule_id, expected).await?;
                    let priority = draft.priority.unwrap_or(current.priority);
                    store::update(tx, &inv, rule_id, &draft, priority, expected).await?;
                    rule_id
                }
                None => {
                    let rules = store::active_rules(tx, entity_id).await?;
                    if rules.len() >= MAX_ACTIVE_RULES {
                        return Err(CommandError::forbidden(format!(
                            "too_many_rules:max:{MAX_ACTIVE_RULES}"
                        )));
                    }
                    let last = rules.last().map_or(0, |r| r.priority);
                    let priority = draft
                        .priority
                        .unwrap_or_else(|| last.saturating_add(1).min(MAX_PRIORITY));
                    let rule_id = digest::bank_rule_id(&inv.command_id);
                    store::insert(tx, &inv, rule_id, &draft, priority).await?;
                    rule_id
                }
            };
            let mut result = store::shown(tx, entity_id, rule_id).await?;
            result["created"] = json!(existing.is_none());
            let (ids, effects) = changed(&[rule_id]);
            Ok(uow::succeeded(result, ids, effects))
        })
    })
    .await
}

/// `banking.rule.archive` — the rule stops matching, for good.
pub async fn archive(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
    rule_id: Uuid,
    expected_version: i64,
) -> Result<Execution, CommandError> {
    require_manage(ctx)?;
    let env = envelope(
        ctx,
        OP_ARCHIVE,
        idempotency_key,
        json!({"rule_id": rule_id.to_string(), "expected_version": expected_version}),
        Some(target(rule_id, Some(expected_version))),
    );
    uow::execute(registry, ctx, env, move |tx, inv| {
        Box::pin(async move {
            let entity_id = inv.envelope.entity_id;
            store::lock_rules(tx, entity_id).await?;
            editable(tx, entity_id, rule_id, expected_version).await?;
            store::archive(tx, &inv, rule_id, expected_version).await?;
            let result = store::shown(tx, entity_id, rule_id).await?;
            let (ids, effects) = changed(&[rule_id]);
            Ok(uow::succeeded(result, ids, effects))
        })
    })
    .await
}

/// `banking.rule.set_paused` — switch a rule off, or on again. It keeps its
/// place, its name and what it says; while it is off it suggests nothing and
/// posts nothing. Switching on a rule with auto-apply needs what turning
/// auto-apply on needs.
pub async fn set_paused(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
    rule_id: Uuid,
    expected_version: i64,
    paused: bool,
) -> Result<Execution, CommandError> {
    require_manage(ctx)?;
    let env = envelope(
        ctx,
        OP_SET_PAUSED,
        idempotency_key,
        json!({"rule_id": rule_id.to_string(), "expected_version": expected_version,
               "paused": paused}),
        Some(target(rule_id, Some(expected_version))),
    );
    uow::execute(registry, ctx, env, move |tx, inv| {
        Box::pin(async move {
            let entity_id = inv.envelope.entity_id;
            store::lock_rules(tx, entity_id).await?;
            let rule = editable(tx, entity_id, rule_id, expected_version).await?;
            if rule.draft.auto_apply && !paused {
                require_auto_apply(&inv.context)?;
            }
            // Already as asked: nothing to change, and nothing goes stale.
            if rule.paused != paused {
                store::set_paused(tx, &inv, rule_id, paused, expected_version).await?;
            }
            let result = store::shown(tx, entity_id, rule_id).await?;
            let (ids, effects) = changed(&[rule_id]);
            Ok(uow::succeeded(result, ids, effects))
        })
    })
    .await
}

/// `banking.rule.reorder` — every active rule, first to last.
pub async fn reorder(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
    rule_ids: Vec<Uuid>,
) -> Result<Execution, CommandError> {
    require_manage(ctx)?;
    let env = envelope(
        ctx,
        OP_REORDER,
        idempotency_key,
        json!({"rule_ids": rule_ids.iter().map(Uuid::to_string).collect::<Vec<_>>()}),
        None,
    );
    uow::execute(registry, ctx, env, move |tx, inv| {
        Box::pin(async move {
            let entity_id = inv.envelope.entity_id;
            store::lock_rules(tx, entity_id).await?;
            let current: HashMap<Uuid, i32> = store::active_rules(tx, entity_id)
                .await?
                .into_iter()
                .map(|r| (r.rule_id, r.priority))
                .collect();
            let named: HashSet<Uuid> = rule_ids.iter().copied().collect();
            if named.len() != rule_ids.len()
                || named.len() != current.len()
                || !named.iter().all(|id| current.contains_key(id))
            {
                return Err(CommandError::new(
                    "VERSION_CONFLICT",
                    "rule_order_must_name_every_active_rule_once",
                    "read the rules again and send them all in the new order",
                ));
            }
            let mut moved = Vec::new();
            for (id, priority) in rule_ids.iter().zip(1i32..) {
                // A rule that keeps its place keeps its version.
                if current[id] != priority {
                    store::set_priority(tx, &inv, *id, priority).await?;
                    moved.push(*id);
                }
            }
            let rules: Vec<Value> = rule_ids
                .iter()
                .zip(1i32..)
                .map(|(id, priority)| json!({"rule_id": id.to_string(), "priority": priority}))
                .collect();
            let (ids, effects) = changed(&moved);
            Ok(uow::succeeded(json!({"rules": rules}), ids, effects))
        })
    })
    .await
}

// ---------------------------------------------------------------------------
// applying
// ---------------------------------------------------------------------------

/// What will happen, or already did, to one line.
enum Step {
    Categorise(Box<(RuleRow, Line)>),
    Done(Value),
}

fn report(
    bank_line_id: Uuid,
    rule_id: Uuid,
    rule_name: Option<&str>,
    outcome: &str,
    entry: Option<&Value>,
    reason: Option<String>,
) -> Value {
    json!({
        "bank_line_id": bank_line_id.to_string(),
        "rule_id": rule_id.to_string(),
        "rule_name": rule_name,
        "outcome": outcome,
        "journal_id": entry.map_or(Value::Null, |e| e["journal_id"].clone()),
        "journal_number": entry.map_or(Value::Null, |e| e["journal_number"].clone()),
        "reason": reason,
    })
}

/// Decide each requested line against the rules as they are now.
async fn plan(
    tx: &DatabaseTransaction,
    entity_id: Uuid,
    wanted: &[ApplyLine],
) -> Result<Vec<Step>, CommandError> {
    let rules = store::active_rules(tx, entity_id).await?;
    let matcher = Matcher::new(&rules);
    let ids: Vec<Uuid> = wanted.iter().map(|w| w.bank_line_id).collect();
    let mut lines: HashMap<Uuid, Line> = store::lines_by_id(tx, entity_id, &ids)
        .await?
        .into_iter()
        .map(|line| (line.bank_line_id, line))
        .collect();
    let mut steps = Vec::with_capacity(wanted.len());
    for want in wanted {
        let named = rules.iter().find(|r| r.rule_id == want.rule_id);
        let name = named.map(|r| r.draft.name.as_str());
        let done = |outcome: &str, entry: Option<&Value>, reason: Option<String>| {
            Step::Done(report(
                want.bank_line_id,
                want.rule_id,
                name,
                outcome,
                entry,
                reason,
            ))
        };
        let Some(line) = lines.remove(&want.bank_line_id) else {
            steps.push(done(REFUSED, None, Some("line_not_found".into())));
            continue;
        };
        if line.recon_status != "QUEUED" {
            let entry = categorized::receipt_for_line(tx, entity_id, line.bank_line_id).await?;
            steps.push(match entry {
                Some((entry, ..)) if line.recon_status == "MATCHED" => {
                    done(ALREADY, Some(&entry), None)
                }
                _ => done(
                    REFUSED,
                    None,
                    Some(format!("line_not_awaiting_review:{}", line.recon_status)),
                ),
            });
            continue;
        }
        steps.push(match matcher.winner(&line.facts) {
            None => done(REFUSED, None, Some("no_rule_matches".into())),
            Some(rule) if rule.rule_id != want.rule_id => done(
                REFUSED,
                None,
                Some(format!("rule_no_longer_wins:{}", rule.rule_id)),
            ),
            Some(rule)
                if want
                    .expected_rule_version
                    .is_some_and(|v| v != rule.row_version) =>
            {
                done(REFUSED, None, Some("rule_changed".into()))
            }
            Some(rule) => Step::Categorise(Box::new((rule.clone(), line))),
        });
    }
    Ok(steps)
}

/// The memo of the entry: the rule's, else what the bank said, else the name.
fn memo(rule: &RuleRow, line: &Line) -> String {
    [
        rule.draft.memo.as_deref(),
        line.description.as_deref(),
        line.payee.as_deref(),
    ]
    .into_iter()
    .flatten()
    .map(str::trim)
    .find(|text| !text.is_empty())
    .unwrap_or(&rule.draft.name)
    .chars()
    .take(MAX_MEMO)
    .collect()
}

/// Which rule, at which version, categorises which line, and whether a person
/// or an import asked. The line's version is part of it because a line released
/// back to the queue is a new decision, not a replay of the old one.
fn line_key(automatic: bool, rule: &RuleRow, line: &Line) -> String {
    format!(
        "{KEY_PREFIX}{}:{}:{}:{}:{}",
        if automatic { 'a' } else { 'm' },
        rule.rule_id,
        rule.row_version,
        line.bank_line_id,
        line.row_version
    )
}

fn receipt_of(execution: &Execution) -> (&CommandReceipt, bool) {
    match execution {
        Execution::Committed { receipt, .. } => (receipt, false),
        Execution::Replay { receipt, .. } => (receipt, true),
    }
}

/// Categorise one line as its winning rule says, and report what happened.
async fn categorise(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    book_id: Uuid,
    automatic: bool,
    rule: &RuleRow,
    line: &Line,
) -> Value {
    let done = |outcome: &str, entry: Option<&Value>, reason: Option<String>| {
        report(
            line.bank_line_id,
            rule.rule_id,
            Some(&rule.draft.name),
            outcome,
            entry,
            reason,
        )
    };
    let spec = CategorizeSpec {
        bank_line_id: line.bank_line_id,
        book_id,
        account_id: Some(rule.draft.account_id),
        party_id: rule.draft.party_id,
        tax_code: rule.draft.tax_code.clone(),
        purchase: rule.draft.purchase(),
        memo: memo(rule, line),
        accounting_date: None,
        match_journal_id: None,
        confirm_separate_entry: false,
        payment_run_line_id: None,
    };
    match categorize_line(registry, ctx, &line_key(automatic, rule, line), spec).await {
        Ok(execution) => {
            let (receipt, replayed) = receipt_of(&execution);
            match &receipt.result {
                Some(entry) if receipt.state.as_str() == "SUCCEEDED" => {
                    let earlier = replayed || entry["deduplicated"] == json!(true);
                    done(
                        if earlier { ALREADY } else { CATEGORISED },
                        Some(entry),
                        None,
                    )
                }
                _ => done(REFUSED, None, Some("not_recorded".into())),
            }
        }
        // Someone categorised it another way between the plan and now.
        Err(e) if e.reason().contains("line_already_categorised_differently") => {
            done(ALREADY, None, Some(e.reason().to_string()))
        }
        Err(e) => done(REFUSED, None, Some(format!("{}:{}", e.code(), e.reason()))),
    }
}

/// Run `f` in a tenant transaction bound to `ctx`; for reads outside a command.
async fn reading<T, F>(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    f: F,
) -> Result<T, CommandError>
where
    T: Send + 'static,
    F: for<'c> FnOnce(
            &'c DatabaseTransaction,
        ) -> std::pin::Pin<
            Box<dyn std::future::Future<Output = Result<T, CommandError>> + Send + 'c>,
        > + Send
        + 'static,
{
    let route = open_routing_target(registry, ctx.route())
        .await
        .map_err(CommandError::from)?;
    let ctx = ctx.clone();
    routing::with_tenant_connection(registry, route, move |tx| {
        Box::pin(async move {
            verify_execution_binding(tx, &ctx)
                .await
                .map_err(CommandError::from)?;
            f(tx).await
        })
    })
    .await
}

/// `banking.rule.apply` — categorise the chosen lines, each by the rule the
/// person saw on it, and record what happened to every one of them.
///
/// The lines are categorised first, one command each, and the report is
/// recorded last. A retry after a crash in between finds the finished lines
/// already categorised and records that.
pub async fn apply(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
    book_id: Uuid,
    lines: Vec<ApplyLine>,
) -> Result<Execution, CommandError> {
    require(ctx, cap::BANK_MATCH)?;
    if lines.is_empty() {
        return Err(CommandError::forbidden("lines_required"));
    }
    let distinct: HashSet<Uuid> = lines.iter().map(|l| l.bank_line_id).collect();
    if distinct.len() != lines.len() {
        return Err(CommandError::forbidden("line_named_twice"));
    }
    let mut env = envelope(
        ctx,
        OP_APPLY,
        idempotency_key,
        json!({
            "book_id": book_id.to_string(),
            "lines": lines.iter().map(|l| json!({
                "bank_line_id": l.bank_line_id.to_string(),
                "rule_id": l.rule_id.to_string(),
                "expected_rule_version": l.expected_rule_version,
            })).collect::<Vec<_>>(),
        }),
        None,
    );
    env.book_id = Some(book_id);
    env.validate(ctx)?;

    let recorded = uow::peek_receipt(registry, ctx, OP_APPLY, idempotency_key)
        .await?
        .is_some();
    let mut outcomes = Vec::with_capacity(lines.len());
    if !recorded {
        let entity_id = ctx.entity_id();
        let steps = reading(registry, ctx, move |tx| {
            Box::pin(async move { plan(tx, entity_id, &lines).await })
        })
        .await?;
        for step in steps {
            outcomes.push(match step {
                Step::Done(value) => value,
                Step::Categorise(work) => {
                    let (rule, line) = &*work;
                    categorise(registry, ctx, book_id, false, rule, line).await
                }
            });
        }
    }
    uow::execute(registry, ctx, env, move |_tx, _inv| {
        Box::pin(async move {
            // Reached with nothing done only if the receipt seen above has
            // gone; receipts are never removed, so ask for a retry.
            if recorded {
                return Err(CommandError::retryable("apply_receipt_changed"));
            }
            let count = |outcome: &str| {
                outcomes
                    .iter()
                    .filter(|o| o["outcome"] == json!(outcome))
                    .count()
            };
            Ok(uow::succeeded(
                json!({
                    "categorised": count(CATEGORISED),
                    "already_categorised": count(ALREADY),
                    "refused": count(REFUSED),
                    "lines": outcomes,
                }),
                vec![],
                vec![],
            ))
        })
    })
    .await
}

/// After an import commit: categorise the new lines whose winning rule has
/// auto-apply on, each under the current authority of the person who last saved
/// it so. Never fails the import; a line that is refused stays in the review queue
/// with its suggestion. Returns how many lines were categorised.
pub async fn auto_apply_import(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    import_id: Uuid,
) -> usize {
    match auto_apply(registry, ctx, import_id).await {
        Ok(done) => done,
        Err(e) => {
            tracing::warn!(%import_id, code = e.code(), reason = e.reason(),
                "bank rules were not applied after an import");
            0
        }
    }
}

async fn auto_apply(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    import_id: Uuid,
) -> Result<usize, CommandError> {
    let entity_id = ctx.entity_id();
    let (work, book) = reading(registry, ctx, move |tx| {
        Box::pin(async move {
            let rules = store::active_rules(tx, entity_id).await?;
            if !rules.iter().any(|r| r.draft.auto_apply && !r.paused) {
                return Ok((Vec::new(), None));
            }
            // All rules compete: a line whose winner only suggests is left
            // alone, even when a lower rule would post it.
            let matcher = Matcher::new(&rules);
            let work: Vec<(RuleRow, Line)> = store::import_lines(tx, entity_id, import_id)
                .await?
                .into_iter()
                .filter_map(|line| {
                    let rule = matcher.winner(&line.facts)?;
                    rule.draft.auto_apply.then(|| (rule.clone(), line))
                })
                .take(MAX_AUTO_APPLY)
                .collect();
            let row = tx
                .query_one(stmt(
                    "SELECT primary_book_id::text AS book FROM legal_entity_profile \
                     WHERE entity_id = $1::uuid",
                    vec![entity_id.to_string().into()],
                ))
                .await
                .map_err(CommandError::storage)?;
            let book = match row {
                Some(row) => opt_str(&row, "book")?.and_then(|b| Uuid::parse_str(&b).ok()),
                None => None,
            };
            Ok((work, book))
        })
    })
    .await?;
    let Some(book_id) = book.filter(|_| !work.is_empty()) else {
        return Ok(0);
    };

    let mut people: HashMap<Uuid, Option<ResolvedExecutionContext>> = HashMap::new();
    let mut done = 0;
    for (rule, line) in &work {
        let Some(person) = rule.auto_apply_set_by else {
            continue;
        };
        if let std::collections::hash_map::Entry::Vacant(slot) = people.entry(person) {
            let resolved = resolve_context(
                registry,
                RequestChannel::Worker,
                Principal::User(person),
                ctx.tenant_id(),
                &Selection {
                    entity_id: Some(entity_id),
                    book_id: Some(book_id),
                    correlation_id: ctx.correlation_id().map(str::to_string),
                    causation_id: Some(format!("bank-import:{import_id}")),
                },
            )
            .await;
            slot.insert(match resolved {
                Ok(person_ctx) => Some(person_ctx),
                Err(e) => {
                    tracing::info!(%import_id, reason = e.reason(),
                        "a bank rule's auto-apply no longer has a person behind it");
                    None
                }
            });
        }
        let Some(Some(person_ctx)) = people.get(&person) else {
            continue;
        };
        let outcome = categorise(registry, person_ctx, book_id, true, rule, line).await;
        if outcome["outcome"] == json!(CATEGORISED) {
            done += 1;
        } else {
            tracing::info!(%import_id, bank_line_id = %line.bank_line_id,
                rule_id = %rule.rule_id, reason = %outcome["reason"],
                "a bank rule was not applied to an imported line");
        }
    }
    Ok(done)
}
