//! The run commands. Each is one `uow::execute`: one receipt, one transaction.

use std::collections::{BTreeMap, HashMap};

use chrono::{DateTime, NaiveDate, Timelike, Utc};
use rust_decimal::Decimal;
use sea_orm::{ConnectionTrait, DatabaseTransaction};
use serde_json::{json, Value};
use uuid::Uuid;

use super::files::{self, payee, text, Account, Format, Method, PayFile, PayLine};
use super::guard;
use super::salaries;
use super::store::{self, Line, Run};
use crate::admin::crypto::SecretBox;
use crate::db::{routing, DbRegistry};
use crate::finance::authorization::{
    capability as cap, open_routing_target, verify_execution_binding, RequestChannel,
    ResolvedExecutionContext,
};
use crate::finance::banking::rowutil::{opt_str, req_str, stmt};
use crate::finance::commands::digest::sha256;
use crate::finance::commands::envelope::{CommandEnvelope, CommandTarget};
use crate::finance::commands::error::CommandError;
use crate::finance::commands::principal::require_user_principal;
use crate::finance::commands::types::{BusinessId, NewEffect, OutcomeKind};
use crate::finance::commands::uow::{self, Execution, Invocation};
use crate::finance::context::error as vocab;
use crate::finance::jobs::effects;
use crate::finance::payables;
use crate::finance::settlements::types::{IntentEventKind, IntentLifecycle, PaymentIntent};
use crate::finance::settlements::{intents, rows as intent_rows};
use crate::finance::vault::{self, BankDetailsInput, StoredDetails};

pub const OP_CREATE: &str = "payments.run.create";
pub const OP_REMOVE_LINE: &str = "payments.run.remove_line";
pub const OP_CANCEL: &str = "payments.run.cancel";
/// The release of the money (ADR-0011's floor: `act_gate::is_floor_operation`).
pub const OP_EXPORT: &str = "payments.run.export";
pub const OP_DOWNLOAD: &str = "payments.run.download";
pub const OP_MARK_RETURNED: &str = "payments.run.mark_returned";
pub const OP_STORE_DETAILS: &str = "banking.account.store_details";

const RUN_KIND: &str = "payment_runs";
const MAX_REASON: usize = 255;
/// Most refused lines one answer names.
const MAX_NAMED: usize = 20;
/// Longest remittance text pinned on a line (`payment_run_lines.remittance`).
const MAX_REMITTANCE: usize = 500;

/// `payments.run.create` input.
#[derive(Debug, Clone)]
pub struct CreateSpec {
    pub book_id: Uuid,
    pub bank_account_id: Uuid,
    pub pay_date: NaiveDate,
    pub format: Format,
    pub intent_ids: Vec<Uuid>,
}

fn require(ctx: &ResolvedExecutionContext, capability: &str) -> Result<(), CommandError> {
    if !ctx.has_capability(capability) {
        return Err(CommandError::forbidden(format!("capability:{capability}")));
    }
    Ok(())
}

/// Beside [`require_user_principal`]: a person's token used by an MCP client or
/// a worker is not a person at a screen (requirement 2.1).
fn require_a_screen(ctx: &ResolvedExecutionContext) -> Result<(), CommandError> {
    match ctx.channel() {
        RequestChannel::Mcp | RequestChannel::Worker => {
            Err(CommandError::forbidden("person_required"))
        }
        _ => Ok(()),
    }
}

fn envelope(
    ctx: &ResolvedExecutionContext,
    operation: &str,
    idempotency_key: &str,
    book_id: Option<Uuid>,
    payload: Value,
    target: Option<(&str, Uuid, Option<i64>)>,
) -> CommandEnvelope {
    CommandEnvelope {
        command_type: operation.to_string(),
        contract_version: 1,
        idempotency_key: idempotency_key.to_string(),
        entity_id: ctx.entity_id(),
        book_id: book_id.or(ctx.book_id()),
        target: target.map(|(kind, id, expected_version)| CommandTarget {
            resource_kind: kind.to_string(),
            resource_id: id.to_string(),
            expected_version,
        }),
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

fn touched(run_id: Uuid) -> (Vec<BusinessId>, Vec<NewEffect>) {
    let id = run_id.to_string();
    (
        vec![BusinessId {
            kind: RUN_KIND.to_string(),
            id: id.clone(),
        }],
        vec![NewEffect {
            effect_kind: "PAYMENT_RUN".to_string(),
            effect_key: format!("payment-run:{id}"),
            target_book_id: None,
            target: Some(id.clone()),
            request_digest: None,
            outcome: OutcomeKind::Succeeded,
            result_ref: Some(id),
        }],
    )
}

/// A stable id from what it identifies.
pub(super) fn derived(what: &str, key: &str) -> Uuid {
    let hash = sha256(format!("ledgermind/finance/payment-runs/{what}/v1\0{key}").as_bytes());
    let mut bytes = [0u8; 16];
    bytes.copy_from_slice(&hash[..16]);
    Uuid::from_bytes(bytes)
}

/// The run a command changes, locked, in the state and version it expects.
async fn draft(
    tx: &DatabaseTransaction,
    ctx: &ResolvedExecutionContext,
    run_id: Uuid,
    expected_version: i64,
) -> Result<Run, CommandError> {
    let run = store::run(tx, ctx.entity_id(), run_id, true).await?;
    salaries::visible(ctx, &run)?;
    if run.status != "DRAFT" {
        return Err(CommandError::forbidden(format!(
            "run_not_draft:{}",
            run.status
        )));
    }
    if run.row_version != expected_version {
        return Err(CommandError::version_conflict(RUN_KIND, run_id));
    }
    Ok(run)
}

// ---------------------------------------------------------------------------
// create, remove a line, cancel
// ---------------------------------------------------------------------------

/// `payments.run.create` — group approved intents into a draft run. Writes
/// nothing unless every one of them can go in it.
pub async fn create(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
    spec: CreateSpec,
) -> Result<Execution, CommandError> {
    require(ctx, cap::PAYMENT_PREPARE)?;
    if spec.intent_ids.is_empty() {
        return Err(CommandError::forbidden("payments_required"));
    }
    let mut ids = spec.intent_ids.clone();
    ids.sort();
    ids.dedup();
    if ids.len() != spec.intent_ids.len() {
        return Err(CommandError::forbidden("payment_named_twice"));
    }
    let env = envelope(
        ctx,
        OP_CREATE,
        idempotency_key,
        Some(spec.book_id),
        json!({
            "book_id": spec.book_id.to_string(),
            "bank_account_id": spec.bank_account_id.to_string(),
            "pay_date": spec.pay_date.to_string(),
            "format": spec.format.as_str(),
            "intent_ids": ids.iter().map(Uuid::to_string).collect::<Vec<_>>(),
        }),
        None,
    );
    uow::execute(registry, ctx, env, move |tx, inv| {
        Box::pin(async move {
            let entity_id = inv.envelope.entity_id;
            // Locked in id order, like export and `payments.release`, so an
            // intent cannot be released while it is being put in a run.
            for id in &ids {
                intent_rows::get_intent_for_update(tx, id)
                    .await?
                    .filter(|i| i.entity_id == entity_id)
                    .ok_or_else(|| CommandError::not_found("payment_intents", id))?;
            }
            let funding_account_id = funding_account(tx, entity_id, spec.bank_account_id).await?;
            let named = ids
                .iter()
                .map(Uuid::to_string)
                .collect::<Vec<_>>()
                .join(",");
            let found = store::json_rows(
                tx,
                store::CANDIDATES,
                store::CANDIDATES_ORDER,
                vec![
                    entity_id.to_string().into(),
                    named.into(),
                    store::MAX_CANDIDATES.into(),
                ],
            )
            .await?;
            let found: HashMap<&str, &Value> = found
                .iter()
                .filter_map(|f| Some((f["intent_id"].as_str()?, f)))
                .collect();

            let run_id = derived("run", &inv.command_id.to_string());
            let mut total = Decimal::ZERO;
            let mut currency = String::new();
            let mut lines = Vec::with_capacity(ids.len());
            for id in &ids {
                let refuse = |why: &str| CommandError::forbidden(format!("{why}:{id}"));
                // Not approved, a test payment, or already in a run.
                let item = found
                    .get(id.to_string().as_str())
                    .ok_or_else(|| refuse("payment_not_available"))?;
                if let Some(problem) = item["problem"].as_str() {
                    return Err(refuse(problem));
                }
                for (field, wanted, why) in [
                    ("book_id", spec.book_id.to_string(), "book_mismatch"),
                    (
                        "funding_account_id",
                        funding_account_id.to_string(),
                        "other_bank_account",
                    ),
                    ("pay_date", spec.pay_date.to_string(), "other_pay_date"),
                ] {
                    if item[field] != json!(wanted) {
                        return Err(refuse(why));
                    }
                }
                currency = item["currency"].as_str().unwrap_or_default().to_string();
                let amount: Decimal = item["amount"]
                    .as_str()
                    .and_then(|a| a.parse().ok())
                    .ok_or_else(|| CommandError::dependency("amount_decode"))?;
                text::amount(&amount, &currency).map_err(refuse)?;
                total += amount;
                let party = item["party_id"].as_str().unwrap_or_default().to_string();
                lines.push((*id, party, amount));
            }
            if spec.format == Format::NeftRtgsCsv && currency != "INR" {
                return Err(CommandError::forbidden("format_is_for_rupees"));
            }
            let principal = inv.context.principal();
            tx.execute(stmt(
                "INSERT INTO payment_runs \
                 (run_id, entity_id, book_id, bank_account_id, funding_account_id, currency, \
                  pay_date, format, line_count, control_total, created_command_id, \
                  created_by_kind, created_by_id) \
                 VALUES ($1::uuid, $2::uuid, $3::uuid, $4::uuid, $5::uuid, $6, $7::date, $8, \
                         $9, $10::numeric, $11::uuid, $12, $13::uuid)",
                vec![
                    run_id.to_string().into(),
                    entity_id.to_string().into(),
                    spec.book_id.to_string().into(),
                    spec.bank_account_id.to_string().into(),
                    funding_account_id.to_string().into(),
                    currency.clone().into(),
                    spec.pay_date.to_string().into(),
                    spec.format.as_str().into(),
                    (lines.len() as i32).into(),
                    total.to_string().into(),
                    inv.command_id.to_string().into(),
                    principal.kind_str().into(),
                    principal.id().to_string().into(),
                ],
            ))
            .await
            .map_err(CommandError::storage)?;
            for (intent_id, party_id, amount) in &lines {
                let line_id = derived("line", &format!("{run_id}:{intent_id}"));
                tx.execute(stmt(
                    "INSERT INTO payment_run_lines \
                     (line_id, run_id, entity_id, intent_id, party_id, amount, method, \
                      payment_reference, updated_command_id) \
                     VALUES ($1::uuid, $2::uuid, $3::uuid, $4::uuid, $5::uuid, $6::numeric, $7, \
                             $8, $9::uuid)",
                    vec![
                        line_id.to_string().into(),
                        run_id.to_string().into(),
                        entity_id.to_string().into(),
                        intent_id.to_string().into(),
                        party_id.clone().into(),
                        amount.to_string().into(),
                        Method::for_amount(&currency, *amount).as_str().into(),
                        files::reference(line_id).into(),
                        inv.command_id.to_string().into(),
                    ],
                ))
                .await
                .map_err(|e| {
                    if e.to_string().contains("uq_payment_run_lines_open_intent") {
                        CommandError::forbidden(format!("payment_not_available:{intent_id}"))
                    } else {
                        CommandError::storage(e)
                    }
                })?;
            }
            let result = store::shown(tx, entity_id, run_id).await?;
            let (ids, effects) = touched(run_id);
            Ok(uow::succeeded(result, ids, effects))
        })
    })
    .await
}

/// The ledger account behind an active bank account of this workspace.
async fn funding_account(
    tx: &DatabaseTransaction,
    entity_id: Uuid,
    bank_account_id: Uuid,
) -> Result<Uuid, CommandError> {
    let account =
        crate::finance::reconciliation::service::rows::lock_account(tx, entity_id, bank_account_id)
            .await?
            .ok_or_else(|| CommandError::not_found("bank_accounts", bank_account_id))?;
    if account.status != "ACTIVE" {
        return Err(CommandError::forbidden("bank_account_not_active"));
    }
    Ok(account.funding_account_id()?)
}

/// Move a line of a draft out of the run.
async fn drop_line(
    tx: &DatabaseTransaction,
    inv: &Invocation,
    line_id: Uuid,
    state: &str,
) -> Result<(), CommandError> {
    tx.execute(stmt(
        "UPDATE payment_run_lines SET state = $2, updated_command_id = $3::uuid, \
           updated_at = NOW(), row_version = row_version + 1 WHERE line_id = $1::uuid",
        vec![
            line_id.to_string().into(),
            state.into(),
            inv.command_id.to_string().into(),
        ],
    ))
    .await
    .map_err(CommandError::storage)?;
    Ok(())
}

/// `payments.run.remove_line` — take one payment out of a draft run.
pub async fn remove_line(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
    run_id: Uuid,
    line_id: Uuid,
    expected_version: i64,
) -> Result<Execution, CommandError> {
    require(ctx, cap::PAYMENT_PREPARE)?;
    let env = envelope(
        ctx,
        OP_REMOVE_LINE,
        idempotency_key,
        None,
        json!({"run_id": run_id.to_string(), "line_id": line_id.to_string(),
               "expected_version": expected_version}),
        Some((RUN_KIND, run_id, Some(expected_version))),
    );
    uow::execute(registry, ctx, env, move |tx, inv| {
        Box::pin(async move {
            let entity_id = inv.envelope.entity_id;
            let run = draft(tx, &inv.context, run_id, expected_version).await?;
            let line = store::line(tx, entity_id, line_id).await?;
            if line.run_id != run_id || line.state != "INCLUDED" {
                return Err(CommandError::not_found("payment_run_lines", line_id));
            }
            drop_line(tx, &inv, line_id, "REMOVED").await?;
            // Recounted from the lines, so the totals cannot drift from them.
            tx.execute(stmt(
                "UPDATE payment_runs r SET line_count = l.n, control_total = l.total, \
                   row_version = r.row_version + 1 \
                 FROM (SELECT COUNT(*)::int AS n, COALESCE(SUM(amount), 0) AS total \
                         FROM payment_run_lines \
                        WHERE run_id = $1::uuid AND state = 'INCLUDED') l \
                 WHERE r.run_id = $1::uuid",
                vec![run_id.to_string().into()],
            ))
            .await
            .map_err(CommandError::storage)?;
            let result = salaries::answer(tx, entity_id, &run).await?;
            let (ids, effects) = touched(run_id);
            Ok(uow::succeeded(result, ids, effects))
        })
    })
    .await
}

/// `payments.run.cancel` — give up a draft run; its payments are free again.
pub async fn cancel(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
    run_id: Uuid,
    expected_version: i64,
) -> Result<Execution, CommandError> {
    require(ctx, cap::PAYMENT_PREPARE)?;
    let env = envelope(
        ctx,
        OP_CANCEL,
        idempotency_key,
        None,
        json!({"run_id": run_id.to_string(), "expected_version": expected_version}),
        Some((RUN_KIND, run_id, Some(expected_version))),
    );
    uow::execute(registry, ctx, env, move |tx, inv| {
        Box::pin(async move {
            let entity_id = inv.envelope.entity_id;
            let run = draft(tx, &inv.context, run_id, expected_version).await?;
            for line in store::lines_in(tx, run_id, &["INCLUDED"]).await? {
                drop_line(tx, &inv, line.line_id, "CANCELLED").await?;
            }
            tx.execute(stmt(
                "UPDATE payment_runs SET status = 'CANCELLED', ended_at = NOW(), \
                   row_version = row_version + 1 WHERE run_id = $1::uuid",
                vec![run_id.to_string().into()],
            ))
            .await
            .map_err(CommandError::storage)?;
            let result = salaries::answer(tx, entity_id, &run).await?;
            let (ids, effects) = touched(run_id);
            Ok(uow::succeeded(result, ids, effects))
        })
    })
    .await
}

// ---------------------------------------------------------------------------
// the vault
// ---------------------------------------------------------------------------

fn account_of(details: &StoredDetails) -> Account {
    Account {
        number: details.account_number.clone(),
        routing: details.routing_code.clone(),
    }
}

/// `banking.account.store_details` — seal our own account's number and routing
/// code, which a payment file has to state. Like a payee's, the number is in no
/// payload, receipt or audit row: the envelope carries a fingerprint.
pub async fn store_account_details(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
    bank_account_id: Uuid,
    input: BankDetailsInput,
) -> Result<Execution, CommandError> {
    require_user_principal(ctx)?;
    require_a_screen(ctx)?;
    require(ctx, cap::BANK_IMPORT)?;
    let key = vault::required_key()?;
    let fingerprint = vault::details_fingerprint(&key, &input).map_err(vault::invalid)?;
    let env = envelope(
        ctx,
        OP_STORE_DETAILS,
        idempotency_key,
        None,
        json!({"bank_account_id": bank_account_id.to_string(),
               "details_fingerprint": fingerprint}),
        Some(("bank_accounts", bank_account_id, None)),
    );
    uow::execute(registry, ctx, env, move |tx, inv| {
        Box::pin(async move {
            let entity_id = inv.envelope.entity_id;
            funding_account(tx, entity_id, bank_account_id).await?;
            let secret_ref = vault::new_secret_ref();
            let display =
                vault::insert_sealed(tx, &inv, &vault::required_key()?, &secret_ref, &input)
                    .await?;
            tx.execute(stmt(
                "UPDATE bank_accounts SET secret_ref = $2, updated_at = NOW(), \
                   row_version = row_version + 1 WHERE bank_account_id = $1::uuid",
                vec![
                    bank_account_id.to_string().into(),
                    secret_ref.clone().into(),
                ],
            ))
            .await
            .map_err(CommandError::storage)?;
            Ok(uow::succeeded(
                json!({"bank_account_id": bank_account_id.to_string(),
                       "account_display": display}),
                vec![BusinessId {
                    kind: "bank_accounts".into(),
                    id: bank_account_id.to_string(),
                }],
                vec![NewEffect {
                    effect_kind: "BANK_DETAIL_SECRET".into(),
                    effect_key: format!("bank-detail:{secret_ref}"),
                    target_book_id: None,
                    target: Some(bank_account_id.to_string()),
                    request_digest: None,
                    outcome: OutcomeKind::Succeeded,
                    result_ref: Some(secret_ref),
                }],
            ))
        })
    })
    .await
}

// ---------------------------------------------------------------------------
// export
// ---------------------------------------------------------------------------

/// The parts of a line the file states, as pinned at export.
struct Pin {
    line: Line,
    payee_name: String,
    payee_secret_ref: String,
    remittance: String,
}

/// `payments.run.export` — release every payment in the run by writing them to
/// one file. All or nothing: any payment that cannot go is named, and nothing
/// changes.
pub async fn export(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
    run_id: Uuid,
    expected_version: i64,
) -> Result<Execution, CommandError> {
    require_user_principal(ctx)?;
    require_a_screen(ctx)?;
    require(ctx, cap::PAYMENT_RELEASE)?;
    vault::required_key()?;
    let env = envelope(
        ctx,
        OP_EXPORT,
        idempotency_key,
        None,
        json!({"run_id": run_id.to_string(), "expected_version": expected_version}),
        Some((RUN_KIND, run_id, Some(expected_version))),
    );
    uow::execute(registry, ctx, env, move |tx, inv| {
        Box::pin(async move {
            let entity_id = inv.envelope.entity_id;
            let run = draft(tx, &inv.context, run_id, expected_version).await?;
            let (payer_name, payer_ref) = payer(tx, entity_id, &run).await?;
            let lines = store::lines_in(tx, run_id, &["INCLUDED"]).await?;
            if lines.is_empty() {
                return Err(CommandError::forbidden("run_is_empty"));
            }
            let mut problems: Vec<String> = Vec::new();
            let mut intents = Vec::with_capacity(lines.len());
            // The lines that can go, each with the approved payment it makes; a
            // salary has none, payroll's own approval is behind it.
            let mut going: Vec<(&Line, Option<&PaymentIntent>)> = Vec::with_capacity(lines.len());
            if run.salary {
                let found = salaries::problems(tx, entity_id, run_id, &lines).await?;
                going.extend(
                    lines
                        .iter()
                        .filter(|l| !found.iter().any(|(id, _)| *id == l.line_id))
                        .map(|l| (l, None)),
                );
                problems.extend(found.iter().map(|(id, why)| format!("{id}:{why}")));
            } else {
                for line in &lines {
                    match release_to_file(tx, &inv, run_id, line).await {
                        Ok(intent) => intents.push(intent),
                        // The storage failed, not the line: the transaction is over.
                        Err(e) if e.code() == vocab::DEPENDENCY_UNAVAILABLE => return Err(e),
                        Err(e) => problems.push(format!("{}:{}", line.line_id, e.reason())),
                    }
                }
                bills_have_room(tx, entity_id, &lines, &intents, &mut problems).await?;
                going.extend(lines.iter().filter_map(|l| {
                    let intent = intents.iter().find(|i| Some(i.intent_id) == l.intent_id)?;
                    Some((l, Some(intent)))
                }));
            }

            let key = vault::required_key()?;
            let payer_details = vault::opened(tx, &key, entity_id, &payer_ref).await?;
            payee::check(&account_of(&payer_details), &run.currency, run.format)
                .map_err(|e| CommandError::forbidden(format!("paying_account:{e}")))?;
            let mut pins = Vec::with_capacity(lines.len());
            for (line, intent) in going {
                match pin(tx, &key, entity_id, &run, line, intent).await? {
                    Ok(pin) => pins.push(pin),
                    Err(why) => problems.push(format!("{}:{why}", line.line_id)),
                }
            }
            if !problems.is_empty() {
                let more = problems.len().saturating_sub(MAX_NAMED);
                problems.truncate(MAX_NAMED);
                if more > 0 {
                    problems.push(format!("and_{more}_more"));
                }
                return Err(CommandError::new(
                    "FORBIDDEN",
                    format!("lines_not_exportable:{}", problems.join(";")),
                    "remove these payments from the run, then export again",
                ));
            }

            let created_at = Utc::now().with_nanosecond(0).unwrap_or_else(Utc::now);
            let header = Header {
                message_id: files::message_id(run_id),
                created_at,
                payer_name,
                payer_secret_ref: payer_ref,
            };
            let bytes = rebuild(tx, &key, entity_id, &run, &header, &pins).await?;
            for pin in &pins {
                tx.execute(stmt(
                    "UPDATE payment_run_lines SET state = 'IN_FILE', payee_name = $2, \
                       payee_secret_ref = $3, remittance = $4, updated_command_id = $5::uuid, \
                       updated_at = NOW(), row_version = row_version + 1 \
                     WHERE line_id = $1::uuid",
                    vec![
                        pin.line.line_id.to_string().into(),
                        pin.payee_name.clone().into(),
                        pin.payee_secret_ref.clone().into(),
                        pin.remittance.clone().into(),
                        inv.command_id.to_string().into(),
                    ],
                ))
                .await
                .map_err(CommandError::storage)?;
            }
            let file_name = format!(
                "payment-run-{}-{}.{}",
                run.pay_date,
                &run_id.simple().to_string()[..8],
                run.format.extension()
            );
            tx.execute(stmt(
                "UPDATE payment_runs SET status = 'EXPORTED', payer_name = $2, \
                   payer_secret_ref = $3, writer_version = $4, message_id = $5, \
                   file_created_at = $6, file_name = $7, file_sha256 = $8, \
                   exported_command_id = $9::uuid, exported_by_id = $10::uuid, \
                   exported_at = NOW(), row_version = row_version + 1 \
                 WHERE run_id = $1::uuid",
                vec![
                    run_id.to_string().into(),
                    header.payer_name.into(),
                    header.payer_secret_ref.into(),
                    files::WRITER_VERSION.into(),
                    header.message_id.into(),
                    created_at.into(),
                    file_name.into(),
                    hex(&bytes).into(),
                    inv.command_id.to_string().into(),
                    inv.context.principal().id().to_string().into(),
                ],
            ))
            .await
            .map_err(CommandError::storage)?;
            let result = salaries::answer(tx, entity_id, &run).await?;
            let (ids, effects) = touched(run_id);
            Ok(uow::succeeded(result, ids, effects))
        })
    })
    .await
}

fn hex(bytes: &[u8]) -> String {
    sha256(bytes).iter().map(|b| format!("{b:02x}")).collect()
}

/// Our name and sealed account for the file, and that the pay date has not
/// passed (a bank refuses a past date, or moves the money today).
async fn payer(
    tx: &DatabaseTransaction,
    entity_id: Uuid,
    run: &Run,
) -> Result<(String, String), CommandError> {
    let row = tx
        .query_one(stmt(
            concat!(
                "SELECT e.legal_name, b.secret_ref, ((NOW() AT TIME ZONE ",
                crate::finance::clock::zone_sql!("e.accounting_timezone"),
                ")::date > $3::date) AS passed \
                   FROM legal_entity_profile e \
                   JOIN bank_accounts b ON b.entity_id = e.entity_id \
                  WHERE e.entity_id = $1::uuid AND b.bank_account_id = $2::uuid \
                    AND b.status = 'ACTIVE'"
            ),
            vec![
                entity_id.to_string().into(),
                run.bank_account_id.to_string().into(),
                run.pay_date.to_string().into(),
            ],
        ))
        .await
        .map_err(CommandError::storage)?
        .ok_or_else(|| CommandError::forbidden("bank_account_not_active"))?;
    if row.try_get("", "passed").map_err(CommandError::storage)? {
        return Err(CommandError::forbidden("pay_date_passed"));
    }
    let secret_ref = opt_str(&row, "secret_ref")?.ok_or_else(|| {
        CommandError::new(
            "FORBIDDEN",
            "paying_account_details_missing",
            "add the bank account's number and routing code first",
        )
    })?;
    Ok((req_str(&row, "legal_name")?, secret_ref))
}

/// Spend the intent's approval and mark it released to this run's file. Its
/// staged provider effect is cancelled: the file is the release.
async fn release_to_file(
    tx: &DatabaseTransaction,
    inv: &Invocation,
    run_id: Uuid,
    line: &Line,
) -> Result<PaymentIntent, CommandError> {
    let intent = intent_of(tx, line).await?;
    if intent.entity_id != inv.envelope.entity_id {
        return Err(CommandError::not_found("payment_intents", intent.intent_id));
    }
    if intent.total != line.amount {
        return Err(CommandError::dependency("intent_total_moved"));
    }
    let (approval_id, effect_id) =
        intents::verify_and_consume(tx, &inv.context, inv, &intent).await?;
    effects::request_cancel(tx, effect_id, &format!("payment-run:{run_id}"))
        .await
        .map_err(|e| {
            CommandError::new(e.code(), format!("jobs:{}", e.reason()), e.next_action())
        })?;
    let intent = intent_rows::update_intent_state(
        tx,
        &intent,
        IntentLifecycle::ReleasedToFile,
        None,
        None,
        None,
    )
    .await?;
    intent_rows::append_intent_event(
        tx,
        &intent,
        IntentEventKind::ReleasedToFile,
        &json!({"run_id": run_id.to_string(), "line_id": line.line_id.to_string(),
                "approval_id": approval_id.to_string()}),
        &inv.command_id,
    )
    .await?;
    Ok(intent)
}

/// The bills an intent pays, as `(open item, amount)`.
pub(super) fn targets(intent: &PaymentIntent) -> Result<Vec<(Uuid, Decimal)>, CommandError> {
    intent
        .targets
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or_default()
        .iter()
        .map(|t| {
            let id = t["open_item_id"].as_str()?.parse().ok()?;
            Some((id, t["amount"].as_str()?.parse().ok()?))
        })
        .collect::<Option<Vec<_>>>()
        .filter(|t| !t.is_empty())
        .ok_or_else(|| CommandError::dependency("intent_targets_decode"))
}

/// Under each bill's lock: it is open, not on hold, and everything in files,
/// this run included, fits in what is owed on it.
async fn bills_have_room(
    tx: &DatabaseTransaction,
    entity_id: Uuid,
    lines: &[Line],
    intents: &[PaymentIntent],
    problems: &mut Vec<String>,
) -> Result<(), CommandError> {
    let mut paid_by: BTreeMap<Uuid, Vec<Uuid>> = BTreeMap::new();
    for intent in intents {
        for (bill, _) in targets(intent)? {
            paid_by.entry(bill).or_default().push(intent.intent_id);
        }
    }
    for (bill, payers) in paid_by {
        let item = payables::rows::get_open_item_for_update(tx, &entity_id, &bill)
            .await?
            .ok_or_else(|| CommandError::not_found("ap_open_items", bill))?;
        let (held, _) = guard::in_file(tx, entity_id, bill)
            .await
            .map_err(CommandError::storage)?;
        let why = if item.lifecycle != payables::types::OpenItemLifecycle::Open {
            "bill_not_open"
        } else if item.hold_state == payables::types::HoldState::OnHold {
            "bill_on_hold"
        } else if held > item.open_amount {
            "bill_already_being_paid"
        } else {
            continue;
        };
        for line in lines
            .iter()
            .filter(|l| l.intent_id.is_some_and(|i| payers.contains(&i)))
        {
            problems.push(format!("{}:{why}", line.line_id));
        }
    }
    Ok(())
}

/// What the file will say about a line. For a payment of bills: the account and
/// the name its approver was shown. For a salary: the employee's own name, which
/// is the one the person exporting sees, never another the bank details hold.
/// The payee row is locked by then (`intents::verify_and_consume`,
/// `salaries::problems`). The inner error is a reason the line cannot be written.
async fn pin(
    tx: &DatabaseTransaction,
    key: &SecretBox,
    entity_id: Uuid,
    run: &Run,
    line: &Line,
    intent: Option<&PaymentIntent>,
) -> Result<Result<Pin, &'static str>, CommandError> {
    // A payment of bills names its own payee: one paid by hand may have none, and
    // never borrows the line's, which only a salary has.
    let beneficiary_id = match intent {
        Some(intent) => intent
            .beneficiary_id
            .ok_or_else(|| CommandError::dependency("intent_payee_missing"))?,
        None => line
            .beneficiary_id
            .ok_or_else(|| CommandError::dependency("line_payee_missing"))?,
    };
    let bills = intent.map(targets).transpose()?.unwrap_or_default();
    let row = tx
        .query_one(stmt(
            "SELECT p.display_name, d.secret_ref, d.account_display, \
                    (SELECT a.impact_preview->>'payee_name' FROM approvals a \
                      WHERE a.approval_id = $4::uuid) AS approved_name, \
                    (SELECT string_agg(COALESCE(b.vendor_reference, o.document_number), ', ' \
                                       ORDER BY o.document_number) \
                       FROM ap_open_items o LEFT JOIN ap_bills b ON b.bill_id = o.bill_id \
                      WHERE o.entity_id = $1::uuid \
                        AND o.open_item_id = ANY(string_to_array($3, ',')::uuid[])) AS bills \
               FROM beneficiary_details d JOIN parties p ON p.party_id = d.party_id \
              WHERE d.entity_id = $1::uuid AND d.beneficiary_id = $2::uuid",
            vec![
                entity_id.to_string().into(),
                beneficiary_id.to_string().into(),
                bills
                    .iter()
                    .map(|(id, _)| id.to_string())
                    .collect::<Vec<_>>()
                    .join(",")
                    .into(),
                intent
                    .and_then(|i| i.approval_id)
                    .map(|id| id.to_string())
                    .into(),
            ],
        ))
        .await
        .map_err(CommandError::storage)?
        .ok_or_else(|| CommandError::not_found("beneficiary_details", beneficiary_id))?;
    let secret_ref = req_str(&row, "secret_ref")?;
    let shown = req_str(&row, "account_display")?;
    if let Some(problem) = vault::problem_of(tx, entity_id, &secret_ref, &shown)
        .await
        .map_err(CommandError::storage)?
    {
        return Ok(Err(problem));
    }
    let details = vault::opened(tx, key, entity_id, &secret_ref).await?;
    if vault::mask(&details.account_number) != shown {
        return Ok(Err(vault::ACCOUNT_MISMATCH));
    }
    if let Err(why) = payee::check(&account_of(&details), &run.currency, run.format) {
        return Ok(Err(why));
    }
    let own_name = req_str(&row, "display_name")?;
    let payee_name = if intent.is_none() {
        own_name
    } else {
        let stated = vault::name_in_file(&details, &own_name);
        match opt_str(&row, "approved_name")? {
            None => return Ok(Err(vault::NAME_NOT_SHOWN)),
            Some(approved) if approved != stated => return Ok(Err(vault::NAME_CHANGED)),
            Some(_) => stated,
        }
    };
    if text::latin(&payee_name, 70).is_empty() {
        return Ok(Err("payee_name_unreadable"));
    }
    let bills = match intent {
        Some(_) => opt_str(&row, "bills")?.unwrap_or_default(),
        None => salaries::REMITTANCE.to_string(),
    };
    Ok(Ok(Pin {
        line: line.clone(),
        payee_name,
        payee_secret_ref: secret_ref,
        remittance: bills.chars().take(MAX_REMITTANCE).collect(),
    }))
}

/// The header values a run pins.
struct Header {
    message_id: String,
    created_at: DateTime<Utc>,
    payer_name: String,
    payer_secret_ref: String,
}

/// The file, from pinned values only. Export and download both come here, so a
/// download can differ from what was exported only if a pin did.
async fn rebuild(
    tx: &DatabaseTransaction,
    key: &SecretBox,
    entity_id: Uuid,
    run: &Run,
    header: &Header,
    pins: &[Pin],
) -> Result<Vec<u8>, CommandError> {
    let payer = vault::opened(tx, key, entity_id, &header.payer_secret_ref).await?;
    let mut lines = Vec::with_capacity(pins.len());
    for pin in pins {
        let details = vault::opened(tx, key, entity_id, &pin.payee_secret_ref).await?;
        lines.push(PayLine {
            line_id: pin.line.line_id,
            reference: pin.line.payment_reference.clone(),
            method: pin.line.method,
            payee_name: pin.payee_name.clone(),
            payee: account_of(&details),
            amount: pin.line.amount,
            remittance: pin.remittance.clone(),
        });
    }
    // The run's own totals are what the person confirmed: hold the file to them.
    let total: Decimal = lines.iter().map(|l| l.amount).sum();
    if lines.len() != run.line_count as usize || total != run.control_total {
        return Err(CommandError::dependency(format!(
            "run_totals_disagree:{}",
            lines.len()
        )));
    }
    files::build(
        run.format,
        &PayFile {
            message_id: header.message_id.clone(),
            created_at: header.created_at,
            payer_name: header.payer_name.clone(),
            payer: account_of(&payer),
            currency: run.currency.clone(),
            pay_date: run.pay_date,
            lines,
        },
    )
    .map_err(|e| CommandError::forbidden(format!("file:{e}")))
}

// ---------------------------------------------------------------------------
// download
// ---------------------------------------------------------------------------

/// A payment file, ready to send to the person who asked for it.
pub struct Download {
    pub file_name: String,
    pub content_type: &'static str,
    pub sha256: String,
    pub bytes: Vec<u8>,
}

/// `payments.run.download` — build an exported run's file again. The command's
/// receipt and audit row are committed before a single byte is built, and the
/// bytes have to match the digest the export recorded.
pub async fn download(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
    run_id: Uuid,
) -> Result<Download, CommandError> {
    require_user_principal(ctx)?;
    require_a_screen(ctx)?;
    require(ctx, cap::PAYMENT_RELEASE)?;
    let key = vault::required_key()?;
    let env = envelope(
        ctx,
        OP_DOWNLOAD,
        idempotency_key,
        None,
        json!({"run_id": run_id.to_string()}),
        Some((RUN_KIND, run_id, None)),
    );
    uow::execute(registry, ctx, env, move |tx, inv| {
        Box::pin(async move {
            let run = store::run(tx, inv.envelope.entity_id, run_id, false).await?;
            salaries::visible(&inv.context, &run)?;
            if run.file_sha256.is_none() {
                return Err(CommandError::forbidden(format!(
                    "run_not_exported:{}",
                    run.status
                )));
            }
            let (ids, _) = touched(run_id);
            Ok(uow::succeeded(
                json!({"run_id": run_id.to_string(), "file_name": run.file_name,
                       "file_sha256": run.file_sha256}),
                ids,
                vec![],
            ))
        })
    })
    .await?;

    let route = open_routing_target(registry, ctx.route())
        .await
        .map_err(CommandError::from)?;
    let ctx = ctx.clone();
    routing::with_tenant_connection(registry, route, move |tx| {
        Box::pin(async move {
            verify_execution_binding(tx, &ctx)
                .await
                .map_err(CommandError::from)?;
            let entity_id = ctx.entity_id();
            let run = store::run(tx, entity_id, run_id, false).await?;
            salaries::visible(&ctx, &run)?;
            let missing = || CommandError::dependency("run_pins_missing");
            if run.writer_version != Some(files::WRITER_VERSION) {
                return Err(CommandError::dependency("file_writer_version_gone"));
            }
            let header = Header {
                message_id: run.message_id.clone().ok_or_else(missing)?,
                created_at: run.file_created_at.ok_or_else(missing)?,
                payer_name: run.payer_name.clone().ok_or_else(missing)?,
                payer_secret_ref: run.payer_secret_ref.clone().ok_or_else(missing)?,
            };
            let pins = store::lines_in(tx, run_id, &["IN_FILE", "PAID", "RETURNED"])
                .await?
                .into_iter()
                .map(|line| {
                    Some(Pin {
                        payee_name: line.payee_name.clone()?,
                        payee_secret_ref: line.payee_secret_ref.clone()?,
                        remittance: line.remittance.clone()?,
                        line,
                    })
                })
                .collect::<Option<Vec<_>>>()
                .ok_or_else(missing)?;
            let bytes = rebuild(tx, &key, entity_id, &run, &header, &pins).await?;
            let sha256 = hex(&bytes);
            if Some(&sha256) != run.file_sha256.as_ref() {
                return Err(CommandError::dependency("file_digest_mismatch"));
            }
            Ok(Download {
                file_name: run.file_name.ok_or_else(missing)?,
                content_type: run.format.content_type(),
                sha256,
                bytes,
            })
        })
    })
    .await
}

// ---------------------------------------------------------------------------
// after export
// ---------------------------------------------------------------------------

/// `payments.run.mark_returned` — the bank did not make this payment. Nothing
/// was booked, so nothing is reversed; its bills can be paid again.
pub async fn mark_returned(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
    line_id: Uuid,
    reason: String,
) -> Result<Execution, CommandError> {
    require_user_principal(ctx)?;
    require_a_screen(ctx)?;
    require(ctx, cap::PAYMENT_RECORD)?;
    let reason = reason.trim().to_string();
    if reason.is_empty() || reason.chars().count() > MAX_REASON {
        return Err(CommandError::forbidden("reason_required"));
    }
    let env = envelope(
        ctx,
        OP_MARK_RETURNED,
        idempotency_key,
        None,
        json!({"line_id": line_id.to_string(), "reason": reason}),
        Some(("payment_run_lines", line_id, None)),
    );
    uow::execute(registry, ctx, env, move |tx, inv| {
        Box::pin(async move {
            let entity_id = inv.envelope.entity_id;
            let (run, line) = in_file_line(tx, &inv.context, line_id).await?;
            if !run.salary {
                end_intent(
                    tx,
                    &inv,
                    &intent_of(tx, &line).await?,
                    IntentLifecycle::FileReturned,
                    IntentEventKind::FileReturned,
                    json!({"run_id": run.run_id.to_string(), "reason": reason}),
                )
                .await?;
            }
            tx.execute(stmt(
                "UPDATE payment_run_lines SET state = 'RETURNED', return_reason = $2, \
                   updated_command_id = $3::uuid, updated_at = NOW(), \
                   row_version = row_version + 1 WHERE line_id = $1::uuid",
                vec![
                    line.line_id.to_string().into(),
                    reason.into(),
                    inv.command_id.to_string().into(),
                ],
            ))
            .await
            .map_err(CommandError::storage)?;
            close_if_done(tx, run.run_id).await?;
            let result = salaries::answer(tx, entity_id, &run).await?;
            let (ids, effects) = touched(run.run_id);
            Ok(uow::succeeded(result, ids, effects))
        })
    })
    .await
}

/// The approved payment a line of a run of bills makes, locked.
pub(super) async fn intent_of(
    tx: &DatabaseTransaction,
    line: &Line,
) -> Result<PaymentIntent, CommandError> {
    let intent_id = line
        .intent_id
        .ok_or_else(|| CommandError::dependency("line_intent_missing"))?;
    intent_rows::get_intent_for_update(tx, &intent_id)
        .await?
        .ok_or_else(|| CommandError::not_found("payment_intents", intent_id))
}

/// A line the bank still has, with its run, which is locked. The intent, if it
/// has one, is locked after it ([`intent_of`]), as export does.
pub(super) async fn in_file_line(
    tx: &DatabaseTransaction,
    ctx: &ResolvedExecutionContext,
    line_id: Uuid,
) -> Result<(Run, Line), CommandError> {
    let entity_id = ctx.entity_id();
    let run_id = store::line(tx, entity_id, line_id).await?.run_id;
    let run = store::run(tx, entity_id, run_id, true).await?;
    salaries::visible(ctx, &run)?;
    // Read again under the run's lock.
    let line = store::line(tx, entity_id, line_id).await?;
    if line.state != "IN_FILE" {
        return Err(CommandError::forbidden(format!(
            "payment_not_in_file:{}",
            line.state
        )));
    }
    Ok((run, line))
}

/// Move a released intent to its end. From here on it no longer blocks bills.
pub(super) async fn end_intent(
    tx: &DatabaseTransaction,
    inv: &Invocation,
    intent: &PaymentIntent,
    lifecycle: IntentLifecycle,
    kind: IntentEventKind,
    detail: Value,
) -> Result<PaymentIntent, CommandError> {
    let intent = intent_rows::update_intent_state(tx, intent, lifecycle, None, None, None).await?;
    intent_rows::append_intent_event(tx, &intent, kind, &detail, &inv.command_id).await?;
    Ok(intent)
}

/// Close an exported run whose every line is paid or returned.
pub(super) async fn close_if_done(
    tx: &DatabaseTransaction,
    run_id: Uuid,
) -> Result<(), CommandError> {
    tx.execute(stmt(
        "UPDATE payment_runs SET status = 'CLOSED', ended_at = NOW(), \
           row_version = row_version + 1 \
         WHERE run_id = $1::uuid AND status = 'EXPORTED' \
           AND NOT EXISTS (SELECT 1 FROM payment_run_lines \
                            WHERE run_id = $1::uuid AND state = 'IN_FILE')",
        vec![run_id.to_string().into()],
    ))
    .await
    .map_err(CommandError::storage)?;
    Ok(())
}
