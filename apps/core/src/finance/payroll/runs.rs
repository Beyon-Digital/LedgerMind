//! A month's payroll: prepared, approved by somebody else, posted as one
//! journal, and undone by its exact opposite (requirement 5). The same whether
//! its lines came from a register or were computed here.

use std::collections::{BTreeMap, HashMap};

use chrono::NaiveDate;
use rust_decimal::Decimal;
use sea_orm::{ConnectionTrait, DatabaseTransaction};
use serde_json::{json, Value};
use uuid::Uuid;

use super::liabilities::{self, Authority};
use super::{
    access, done, journal, month_end, month_words, note, parsed, pay, prepare, setup, today, Pay,
};
use crate::db::DbRegistry;
use crate::finance::authorization::{capability as cap, ResolvedExecutionContext};
use crate::finance::commands::digest::{canonical_json, sha256_hex};
use crate::finance::commands::error::CommandError;
use crate::finance::commands::types::HandlerOutcome;
use crate::finance::commands::uow::{self, Execution, Invocation};
use crate::finance::commercial::documents::posting::{
    commit_journal, journal_line, load_journal_mirror,
};
use crate::finance::context::AccountingDate;
use crate::finance::documents_out::{envelope, id, row, rows, stmt, text};
use crate::finance::workflow::approval::{self, DecideOutcome};
use crate::finance::workflow::types::{
    ApprovalState, ApprovalStepDecision, NewApproval, ObservedFacts,
};

pub const OP_SUBMIT: &str = "payroll.run.submit";
pub const OP_WITHDRAW: &str = "payroll.run.withdraw";
pub const OP_DECIDE: &str = "payroll.run.decide";
pub const OP_POST: &str = "payroll.run.post";
pub const OP_REVERSE: &str = "payroll.run.reverse";
pub const OP_DISCARD: &str = "payroll.run.discard";

pub(super) const KIND: &str = "payroll_runs";
const EFFECT: &str = "PAYROLL_RUN";

/// A run, as the commands need it.
#[derive(Debug, Clone)]
pub struct Run {
    pub run_id: Uuid,
    pub book_id: Uuid,
    pub month: NaiveDate,
    pub kind: String,
    pub source: String,
    pub state: String,
    pub currency: String,
    pub compute_version: i64,
    pub digest: String,
    pub approval_id: Option<Uuid>,
    pub journal_id: Option<Uuid>,
    pub row_version: i64,
}

/// One employee's part of a run.
#[derive(Debug, Clone)]
pub struct Line {
    pub employee_id: Uuid,
    pub pay: Pay,
    /// What was given, each component, what to look at, and how it was reached.
    pub inputs: Value,
    pub components: Value,
    pub exceptions: Value,
    pub trace: Value,
}

impl Line {
    /// A line that is only its amounts.
    pub fn of(employee_id: Uuid, pay: Pay) -> Line {
        Line {
            employee_id,
            pay,
            inputs: json!({}),
            components: json!([]),
            exceptions: json!([]),
            trace: json!({}),
        }
    }
}

/// The run a command names, locked.
pub(super) async fn locked(
    tx: &DatabaseTransaction,
    entity_id: Uuid,
    run_id: Uuid,
) -> Result<Run, CommandError> {
    let found = row(
        tx,
        "SELECT r.run_id, r.book_id, r.period_month, r.kind, r.source, r.state, r.currency, \
                r.compute_version, r.digest, r.approval_id, r.journal_id, r.row_version \
           FROM (SELECT * FROM payroll_runs WHERE entity_id = $1::uuid AND run_id = $2::uuid \
                    FOR UPDATE) r",
        vec![id(&entity_id), id(&run_id)],
    )
    .await?
    .ok_or_else(|| CommandError::not_found(KIND, run_id))?;
    let string = |key: &str| text(&found, key).unwrap_or_default().to_string();
    let maybe = |key: &str| text(&found, key).and_then(|t| t.parse().ok());
    let number = |key: &str| {
        found[key]
            .as_i64()
            .ok_or_else(|| CommandError::dependency(format!("{key}_decode")))
    };
    Ok(Run {
        run_id,
        book_id: parsed(&found, "book_id")?,
        month: parsed(&found, "period_month")?,
        kind: string("kind"),
        source: string("source"),
        state: string("state"),
        currency: string("currency"),
        compute_version: number("compute_version")?,
        digest: string("digest"),
        approval_id: maybe("approval_id"),
        journal_id: maybe("journal_id"),
        row_version: number("row_version")?,
    })
}

/// The run, when it is as the person saw it and in one of these states.
pub(super) async fn seen(
    tx: &DatabaseTransaction,
    entity_id: Uuid,
    run_id: Uuid,
    expected_version: i64,
    states: &[&str],
) -> Result<Run, CommandError> {
    let run = locked(tx, entity_id, run_id).await?;
    if run.row_version != expected_version {
        return Err(CommandError::version_conflict(KIND, run_id));
    }
    if !states.contains(&run.state.as_str()) {
        return Err(CommandError::forbidden(format!("run_state:{}", run.state)));
    }
    Ok(run)
}

const LINES: &str = "SELECT l.employee_id::text AS employee_id, l.gross::text AS gross, \
        l.pf_employee::text AS pf_employee, l.esi_employee::text AS esi_employee, \
        l.professional_tax::text AS professional_tax, l.income_tax::text AS income_tax, \
        l.other_deductions::text AS other_deductions, l.net::text AS net, \
        l.pf_employer::text AS pf_employer, l.esi_employer::text AS esi_employer, \
        l.inputs, l.components, l.exceptions, l.trace \
   FROM payroll_run_lines l WHERE l.run_id = $1::uuid ORDER BY l.employee_id";

/// The lines of a run, by employee id.
pub(super) async fn lines(
    tx: &DatabaseTransaction,
    run_id: Uuid,
) -> Result<Vec<Line>, CommandError> {
    rows(tx, LINES, vec![id(&run_id)])
        .await?
        .iter()
        .map(|r| {
            let mut amounts = [Decimal::ZERO; 9];
            for (amount, column) in amounts.iter_mut().zip(Pay::COLUMNS) {
                *amount = parsed(r, column)?;
            }
            Ok(Line {
                employee_id: parsed(r, "employee_id")?,
                pay: Pay::of(amounts),
                inputs: r["inputs"].clone(),
                components: r["components"].clone(),
                exceptions: r["exceptions"].clone(),
                trace: r["trace"].clone(),
            })
        })
        .collect()
}

/// What an approval of a run is bound to: the month, what it was computed with
/// and every line in full (requirement 4.14).
pub(super) fn digest(
    month: NaiveDate,
    kind: &str,
    source: &str,
    pins: &Value,
    lines: &[Line],
) -> String {
    let mut by_employee: BTreeMap<String, Value> = BTreeMap::new();
    for line in lines {
        by_employee.insert(
            line.employee_id.to_string(),
            json!({"pay": line.pay.json(), "inputs": line.inputs, "components": line.components,
                   "exceptions": line.exceptions, "trace": line.trace}),
        );
    }
    sha256_hex(&canonical_json(&json!({
        "v": 1, "month": month.to_string(), "kind": kind, "source": source, "pins": pins,
        "lines": by_employee,
    })))
}

pub(super) async fn insert_lines(
    tx: &DatabaseTransaction,
    entity_id: Uuid,
    run_id: Uuid,
    lines: &[Line],
) -> Result<(), CommandError> {
    // One statement for all: a register can hold thousands.
    let all: Vec<Value> = lines
        .iter()
        .map(|l| {
            let mut line = l.pay.json();
            line["employee_id"] = json!(l.employee_id.to_string());
            line["inputs"] = l.inputs.clone();
            line["components"] = l.components.clone();
            line["exceptions"] = l.exceptions.clone();
            line["trace"] = l.trace.clone();
            line
        })
        .collect();
    tx.execute(stmt(
        "INSERT INTO payroll_run_lines \
         (run_id, employee_id, entity_id, gross, pf_employee, esi_employee, professional_tax, \
          income_tax, other_deductions, net, pf_employer, esi_employer, inputs, components, \
          exceptions, trace) \
         SELECT $1::uuid, x.employee_id, $2::uuid, x.gross, x.pf_employee, x.esi_employee, \
                x.professional_tax, x.income_tax, x.other_deductions, x.net, x.pf_employer, \
                x.esi_employer, x.inputs, x.components, x.exceptions, x.trace \
           FROM jsonb_to_recordset($3::text::jsonb) AS x(employee_id uuid, gross numeric, \
                pf_employee numeric, esi_employee numeric, professional_tax numeric, \
                income_tax numeric, other_deductions numeric, net numeric, pf_employer numeric, \
                esi_employer numeric, inputs jsonb, components jsonb, exceptions jsonb, \
                trace jsonb)",
        vec![id(&run_id), id(&entity_id), json!(all).to_string().into()],
    ))
    .await?;
    Ok(())
}

/// A new run in draft with its lines.
pub(super) struct NewRun<'a> {
    pub book_id: Uuid,
    pub month: NaiveDate,
    pub kind: &'a str,
    pub source: &'a str,
    pub currency: &'a str,
    pub pins: Value,
    pub lines: &'a [Line],
}

pub(super) async fn insert(
    tx: &DatabaseTransaction,
    inv: &Invocation,
    new: &NewRun<'_>,
) -> Result<Uuid, CommandError> {
    let run_id = inv.command_id;
    let entity_id = inv.envelope.entity_id;
    tx.execute(stmt(
        "INSERT INTO payroll_runs \
         (run_id, entity_id, book_id, period_month, kind, source, currency, digest, pins, \
          created_command_id, created_by_id) \
         VALUES ($1::uuid, $2::uuid, $3::uuid, $4::date, $5, $6, $7, $8, $9::text::jsonb, \
                 $10::uuid, $11::uuid)",
        vec![
            id(&run_id),
            id(&entity_id),
            id(&new.book_id),
            new.month.to_string().into(),
            new.kind.into(),
            new.source.into(),
            new.currency.into(),
            digest(new.month, new.kind, new.source, &new.pins, new.lines).into(),
            new.pins.to_string().into(),
            id(&inv.command_id),
            id(&inv.context.principal().id()),
        ],
    ))
    .await
    .map_err(|e| {
        if e.to_string().contains("uq_payroll_runs_live_regular") {
            CommandError::forbidden("month_already_has_a_run")
        } else {
            CommandError::storage(e)
        }
    })?;
    insert_lines(tx, entity_id, run_id, new.lines).await?;
    event(tx, inv, run_id, "PREPARED", None).await?;
    Ok(run_id)
}

pub(super) async fn event(
    tx: &DatabaseTransaction,
    inv: &Invocation,
    run_id: Uuid,
    kind: &str,
    words: Option<&str>,
) -> Result<(), CommandError> {
    tx.execute(stmt(
        "INSERT INTO payroll_run_events (run_id, seq, kind, note, command_id, actor_id) \
         SELECT $1::uuid, COALESCE(MAX(seq), 0) + 1, $2, $3, $4::uuid, $5::uuid \
           FROM payroll_run_events WHERE run_id = $1::uuid",
        vec![
            id(&run_id),
            kind.into(),
            words.map(str::to_string).into(),
            id(&inv.command_id),
            id(&inv.context.principal().id()),
        ],
    ))
    .await?;
    Ok(())
}

/// The ids a step stamps on the run.
#[derive(Default)]
struct Stamp {
    approval_id: Option<Uuid>,
    journal_id: Option<Uuid>,
    reversal_journal_id: Option<Uuid>,
}

async fn step(
    tx: &DatabaseTransaction,
    run: &Run,
    state: &str,
    stamp: Stamp,
) -> Result<(), CommandError> {
    let text = |i: Option<Uuid>| i.map(|i| i.to_string());
    tx.execute(stmt(
        "UPDATE payroll_runs SET state = $2, approval_id = COALESCE($3::uuid, approval_id), \
                journal_id = COALESCE($4::uuid, journal_id), \
                reversal_journal_id = COALESCE($5::uuid, reversal_journal_id), \
                updated_at = NOW(), row_version = row_version + 1 WHERE run_id = $1::uuid",
        vec![
            id(&run.run_id),
            state.into(),
            text(stamp.approval_id).into(),
            text(stamp.journal_id).into(),
            text(stamp.reversal_journal_id).into(),
        ],
    ))
    .await?;
    Ok(())
}

/// What every run command answers: no names, no amounts, no counts.
pub(super) fn answer(run: &Run, state: &str) -> HandlerOutcome {
    done(
        KIND,
        EFFECT,
        run.run_id,
        json!({"run_id": run.run_id.to_string(), "state": state,
               "row_version": run.row_version + 1}),
    )
}

fn payload(run_id: Uuid, expected_version: i64) -> Value {
    json!({"run_id": run_id.to_string(), "expected_version": expected_version})
}

fn target(run_id: Uuid) -> Option<(&'static str, String)> {
    Some((KIND, run_id.to_string()))
}

/// `payroll.run.submit` — ask for approval of exactly these lines.
pub async fn submit(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
    run_id: Uuid,
    expected_version: i64,
) -> Result<Execution, CommandError> {
    access::require(ctx, cap::PAYROLL_PREPARE)?;
    let body = payload(run_id, expected_version);
    let env = envelope(ctx, OP_SUBMIT, idempotency_key, body, target(run_id));
    uow::execute(registry, ctx, env, move |tx, inv| {
        Box::pin(async move {
            let entity_id = inv.envelope.entity_id;
            let run = seen(tx, entity_id, run_id, expected_version, &["DRAFT"]).await?;
            let blocked = row(
                tx,
                "SELECT 1 AS n FROM payroll_run_lines l \
                  WHERE l.run_id = $1::uuid \
                    AND l.exceptions @> '[{\"severity\": \"BLOCKING\"}]'::jsonb LIMIT 1",
                vec![id(&run_id)],
            )
            .await?;
            if blocked.is_some() {
                return Err(CommandError::forbidden("run_has_problems"));
            }
            // Asked again after a withdrawal or a refusal: a new request.
            let asked = row(
                tx,
                "SELECT COUNT(*) AS n FROM payroll_run_events \
                  WHERE run_id = $1::uuid AND kind = 'SUBMITTED'",
                vec![id(&run_id)],
            )
            .await?
            .and_then(|r| r["n"].as_i64())
            .unwrap_or(0);
            let request = approval::request(
                tx,
                &inv.context,
                &NewApproval {
                    operation: OP_POST.to_string(),
                    contract_version: 1,
                    bound_digest: run.digest.clone(),
                    source_kind: Some(KIND.to_string()),
                    source_id: Some(run_id.to_string()),
                    source_version: Some(run.compute_version),
                    amount: None,
                    currency: None,
                    beneficiary_id: None,
                    beneficiary_revision: None,
                    policy_versions: json!({}),
                    approver_spec: json!({
                        "kind": "capability",
                        "capability": cap::PAYROLL_APPROVE,
                        "quorum": 1,
                        "sod": "requester_neq_approver",
                    }),
                    ttl_secs: None,
                    impact_preview: json!({"month": month_words(run.month)}),
                    proposal_ref: None,
                    request_nonce: asked + 1,
                    create_work_item: true,
                    book_id: inv.context.book_id(),
                },
            )
            .await?;
            // Ours is new. One that was there already was asked for by somebody
            // else, on terms of their own.
            if request.deduplicated {
                return Err(CommandError::forbidden("approval_not_ours"));
            }
            let stamp = Stamp {
                approval_id: Some(request.approval.approval_id),
                ..Stamp::default()
            };
            step(tx, &run, "SUBMITTED", stamp).await?;
            event(tx, &inv, run_id, "SUBMITTED", None).await?;
            Ok(answer(&run, "SUBMITTED"))
        })
    })
    .await
}

/// `payroll.run.withdraw` — back to a draft; the approval is worth nothing.
pub async fn withdraw(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
    run_id: Uuid,
    expected_version: i64,
) -> Result<Execution, CommandError> {
    access::require(ctx, cap::PAYROLL_PREPARE)?;
    let body = payload(run_id, expected_version);
    let env = envelope(ctx, OP_WITHDRAW, idempotency_key, body, target(run_id));
    uow::execute(registry, ctx, env, move |tx, inv| {
        Box::pin(async move {
            let entity_id = inv.envelope.entity_id;
            let states = ["SUBMITTED", "APPROVED"];
            let run = seen(tx, entity_id, run_id, expected_version, &states).await?;
            let approval_id = run
                .approval_id
                .ok_or_else(|| CommandError::dependency("run_approval_missing"))?;
            let live = approval::get_for_update(tx, &approval_id)
                .await?
                .is_some_and(|a| {
                    matches!(a.state, ApprovalState::Requested | ApprovalState::Approved)
                });
            // One that expired or was revoked elsewhere is already worth nothing.
            if live {
                approval::revoke(tx, &inv.context, &inv, &approval_id, None).await?;
            }
            step(tx, &run, "DRAFT", Stamp::default()).await?;
            event(tx, &inv, run_id, "WITHDRAWN", None).await?;
            Ok(answer(&run, "DRAFT"))
        })
    })
    .await
}

/// `payroll.run.decide` — approve or send back, by somebody other than who
/// asked (or by the only person who could). The note stays with the run.
pub async fn decide(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
    run_id: Uuid,
    expected_version: i64,
    approve: bool,
    words: &str,
) -> Result<Execution, CommandError> {
    access::require(ctx, cap::PAYROLL_APPROVE)?;
    let words = note(words)?;
    let mut body = payload(run_id, expected_version);
    body["approve"] = json!(approve);
    body["note"] = json!(words);
    let env = envelope(ctx, OP_DECIDE, idempotency_key, body, target(run_id));
    uow::execute(registry, ctx, env, move |tx, inv| {
        Box::pin(async move {
            let entity_id = inv.envelope.entity_id;
            let run = seen(tx, entity_id, run_id, expected_version, &["SUBMITTED"]).await?;
            let approval_id = run
                .approval_id
                .ok_or_else(|| CommandError::dependency("run_approval_missing"))?;
            let decision = if approve {
                ApprovalStepDecision::Approve
            } else {
                ApprovalStepDecision::Reject
            };
            let outcome =
                approval::decide(tx, &inv.context, &inv, &approval_id, decision, None).await?;
            let (state, kind) = match outcome {
                DecideOutcome::Applied(a) if a.state == ApprovalState::Approved => {
                    ("APPROVED", "APPROVED")
                }
                DecideOutcome::Applied(_) => ("DRAFT", "SENT_BACK"),
                // Nobody decided in time: it is asked for again.
                DecideOutcome::Expired(_) => ("DRAFT", "EXPIRED"),
            };
            step(tx, &run, state, Stamp::default()).await?;
            event(tx, &inv, run_id, kind, words.as_deref()).await?;
            Ok(answer(&run, state))
        })
    })
    .await
}

/// `payroll.run.discard` — give up a draft; its month is free again.
pub async fn discard(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
    run_id: Uuid,
    expected_version: i64,
) -> Result<Execution, CommandError> {
    access::require(ctx, cap::PAYROLL_PREPARE)?;
    let body = payload(run_id, expected_version);
    let env = envelope(ctx, OP_DISCARD, idempotency_key, body, target(run_id));
    uow::execute(registry, ctx, env, move |tx, inv| {
        Box::pin(async move {
            let entity_id = inv.envelope.entity_id;
            let run = seen(tx, entity_id, run_id, expected_version, &["DRAFT"]).await?;
            step(tx, &run, "DISCARDED", Stamp::default()).await?;
            event(tx, &inv, run_id, "DISCARDED", None).await?;
            Ok(answer(&run, "DISCARDED"))
        })
    })
    .await
}

/// `payroll.run.post` — the approved lines, as one journal on the last day of
/// the month.
pub async fn post(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
    run_id: Uuid,
    expected_version: i64,
) -> Result<Execution, CommandError> {
    access::require(ctx, cap::PAYROLL_APPROVE)?;
    let body = payload(run_id, expected_version);
    let env = envelope(ctx, OP_POST, idempotency_key, body, target(run_id));
    uow::execute(registry, ctx, env, move |tx, inv| {
        Box::pin(async move {
            let entity_id = inv.envelope.entity_id;
            let run = seen(tx, entity_id, run_id, expected_version, &["APPROVED"]).await?;
            let approval_id = run
                .approval_id
                .ok_or_else(|| CommandError::dependency("run_approval_missing"))?;
            let bound = approval::verify_binding(
                tx,
                &inv.context,
                &inv,
                &approval_id,
                &run.digest,
                &ObservedFacts {
                    source_version: Some(run.compute_version),
                    beneficiary_revision: None,
                },
            )
            .await?;
            let lines = lines(tx, run_id).await?;
            let pins = pins(tx, run_id).await?;
            // Before the approval is spent: a line that would come out otherwise
            // now is not the one that was approved.
            let lines = prepare::again(tx, entity_id, &run, &pins, lines).await?;
            if digest(run.month, &run.kind, &run.source, &pins, &lines) != run.digest {
                return Err(CommandError::new(
                    "APPROVAL_STALE",
                    "run_basis_moved",
                    "withdraw the run, compute it again and send it for approval",
                ));
            }
            approval::consume_binding(tx, &inv.context, &inv, &bound).await?;

            let sum = lines.iter().fold(Pay::default(), |sum, l| sum.plus(&l.pay));
            // The accounts stay the ones chosen until this has posted to them.
            super::lock(tx, "settings", entity_id).await?;
            let settings = setup::current(tx, entity_id)
                .await?
                .ok_or_else(|| CommandError::forbidden("payroll_accounts_missing"))?;
            let plan =
                journal::by_account(&journal::plan(&sum), &settings.accounts).map_err(|role| {
                    CommandError::new(
                        "FORBIDDEN",
                        format!("account_not_chosen:{}", role.as_str()),
                        "choose this account in payroll settings, then post again",
                    )
                })?;
            if plan.is_empty() {
                return Err(CommandError::forbidden("nothing_to_post"));
            }
            let on = AccountingDate::from_naive(month_end(run.month));
            let words = format!("Payroll for {}", month_words(run.month));
            let (journal_id, _) = commit_journal(
                tx,
                &inv,
                run.book_id,
                &on,
                &words,
                journal_lines(&plan),
                "payroll",
            )
            .await?;
            let stamp = Stamp {
                journal_id: Some(journal_id),
                ..Stamp::default()
            };
            step(tx, &run, "POSTED", stamp).await?;
            event(tx, &inv, run_id, "POSTED", None).await?;
            Ok(answer(&run, "POSTED"))
        })
    })
    .await
}

/// Signed amounts as journal lines, debits first.
pub(super) fn journal_lines(plan: &[(String, Decimal)]) -> Vec<Value> {
    let zero = Decimal::ZERO;
    let (debits, credits): (Vec<_>, Vec<_>) = plan.iter().partition(|(_, a)| *a > zero);
    debits
        .iter()
        .map(|(number, amount)| journal_line(number, amount, &zero))
        .chain(
            credits
                .iter()
                .map(|(number, amount)| journal_line(number, &zero, &-*amount)),
        )
        .collect()
}

async fn pins(tx: &DatabaseTransaction, run_id: Uuid) -> Result<Value, CommandError> {
    Ok(row(
        tx,
        "SELECT pins FROM payroll_runs WHERE run_id = $1::uuid",
        vec![id(&run_id)],
    )
    .await?
    .map(|r| r["pins"].clone())
    .unwrap_or(Value::Null))
}

/// Why a run cannot be undone: money has gone out on it, or, when none has, a
/// later correction took some of it back.
fn cannot_reverse(paid: &str, spent: bool) -> CommandError {
    if spent {
        CommandError::new(
            "FORBIDDEN",
            paid,
            "reverse those payments first, or correct the month with an adjustment",
        )
    } else {
        CommandError::new(
            "FORBIDDEN",
            "adjustment_posted_since",
            "reverse the adjustment first",
        )
    }
}

/// `payroll.run.reverse` — the exact opposite of the month's journal. Refused
/// while anybody has been paid from it, or is about to be.
pub async fn reverse(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
    run_id: Uuid,
    expected_version: i64,
    accounting_date: Option<NaiveDate>,
    reason: &str,
) -> Result<Execution, CommandError> {
    access::require(ctx, cap::PAYROLL_APPROVE)?;
    let reason = note(reason)?.ok_or_else(|| CommandError::forbidden("reason_required"))?;
    let mut body = payload(run_id, expected_version);
    body["accounting_date"] = json!(accounting_date.map(|d| d.to_string()));
    body["reason"] = json!(reason);
    let env = envelope(ctx, OP_REVERSE, idempotency_key, body, target(run_id));
    uow::execute(registry, ctx, env, move |tx, inv| {
        Box::pin(async move {
            let entity_id = inv.envelope.entity_id;
            let run = seen(tx, entity_id, run_id, expected_version, &["POSTED"]).await?;
            // The same lock every payment of a salary takes.
            pay::lock_owed(tx, entity_id).await?;
            let owed: HashMap<Uuid, pay::Owed> = pay::owed(tx, entity_id)
                .await?
                .into_iter()
                .map(|o| (o.employee_id, o))
                .collect();
            for line in lines(tx, run_id).await? {
                let now = owed.get(&line.employee_id);
                let left = now.map_or(Decimal::ZERO, pay::Owed::free);
                if line.pay.net > Decimal::ZERO && left < line.pay.net {
                    let spent = now.is_some_and(|o| o.paid + o.in_payment_run > Decimal::ZERO);
                    return Err(cannot_reverse("salary_already_paid", spent));
                }
            }
            // Nor may an authority be left paid more than it is due.
            liabilities::lock_paid(tx, entity_id).await?;
            let sum = lines(tx, run_id)
                .await?
                .iter()
                .fold(Pay::default(), |sum, l| sum.plus(&l.pay));
            for (authority, part) in [
                (Authority::Pf, sum.pf_employee + sum.pf_employer),
                (Authority::Esi, sum.esi_employee + sum.esi_employer),
                (Authority::Pt, sum.professional_tax),
                (Authority::Tds, sum.income_tax),
            ] {
                let (due, paid) =
                    liabilities::standing(tx, entity_id, authority, run.month).await?;
                if part > Decimal::ZERO && paid > due - part {
                    let spent = paid > Decimal::ZERO;
                    return Err(cannot_reverse("statutory_already_paid", spent));
                }
            }
            let end = month_end(run.month);
            let on = match accounting_date {
                Some(on) if on < end => {
                    return Err(CommandError::forbidden("reversal_before_the_payroll"))
                }
                Some(on) => on,
                None => today(tx, entity_id).await?.max(end),
            };
            let original = run
                .journal_id
                .ok_or_else(|| CommandError::dependency("run_journal_missing"))?;
            let mirror = load_journal_mirror(tx, &original).await?;
            let words = format!("Reversal of payroll for {}", month_words(run.month));
            let (journal_id, _) = commit_journal(
                tx,
                &inv,
                run.book_id,
                &AccountingDate::from_naive(on),
                &words,
                mirror,
                "payroll-reversal",
            )
            .await?;
            let stamp = Stamp {
                reversal_journal_id: Some(journal_id),
                ..Stamp::default()
            };
            step(tx, &run, "REVERSED", stamp).await?;
            event(tx, &inv, run_id, "REVERSED", Some(&reason)).await?;
            Ok(answer(&run, "REVERSED"))
        })
    })
    .await
}

#[cfg(test)]
mod tests {
    use super::*;

    fn line(n: u128, net: i64) -> Line {
        let money = |v| Decimal::new(v, 0);
        Line::of(
            Uuid::from_u128(n),
            Pay {
                gross: money(net + 10),
                income_tax: money(10),
                net: money(net),
                ..Pay::default()
            },
        )
    }

    #[test]
    fn a_digest_is_of_every_line_in_any_order() {
        let month = NaiveDate::from_ymd_opt(2027, 3, 1).unwrap();
        let of = |lines: &[Line]| digest(month, "REGULAR", "REGISTER", &json!({}), lines);
        let one = of(&[line(1, 100), line(2, 200)]);
        assert_eq!(one, of(&[line(2, 200), line(1, 100)]));
        assert_eq!(one.len(), 64);
        for other in [
            of(&[line(1, 100)]),
            of(&[line(1, 200), line(2, 100)]),
            of(&[line(1, 100), line(2, 201)]),
            digest(
                month,
                "REGULAR",
                "COMPUTED",
                &json!({}),
                &[line(1, 100), line(2, 200)],
            ),
        ] {
            assert_ne!(one, other);
        }
    }

    #[test]
    fn journal_lines_have_one_side_each() {
        let plan = [
            ("2100".to_string(), Decimal::new(-5, 0)),
            ("5100".to_string(), Decimal::new(5, 0)),
        ];
        let lines = journal_lines(&plan);
        assert_eq!(lines.len(), 2);
        assert_eq!(
            lines[0],
            journal_line("5100", &Decimal::new(5, 0), &Decimal::ZERO)
        );
        assert_eq!(
            lines[1],
            journal_line("2100", &Decimal::ZERO, &Decimal::new(5, 0))
        );
    }
}
