//! The command unit-of-work executor — handoff §6.4 made concrete.
//!
//! One command = one tenant transaction. Inside it, in the contract lock
//! order (`contracts/v1/lock-order-and-transactions.md`):
//!
//! 1. **Authorization fence (tenant side)** — `verify_execution_binding`
//!    re-checks the entity/book binding inside the same transaction, plus
//!    the envelope's explicit book when the context resolved unscoped.
//! 2. **Receipt read fast-path** — a committed terminal receipt returns
//!    its recorded outcome verbatim. Replay never re-executes and never
//!    consumes a claim (the stored outcome was authorized at execution).
//! 3. **Operation fence** — `authorization::accept_claim` consumes the P05
//!    claim (catalog-side linearization point) when the envelope binds one.
//! 4. **Receipt claim** — `INSERT … ON CONFLICT DO NOTHING` then a locked
//!    `FOR UPDATE` read: racing same-key submissions linearize — one owns
//!    execution, the rest observe the committed receipt.
//! 5. **Period guards** — when the envelope declares a posting scope, the
//!    `FOR SHARE` period locks land here (sorted book order), before any
//!    business lock the handler takes.
//! 6. **Handler** — the domain lane's work, on the same transaction.
//!    `ledger::commit` `success=false` and any `Err` roll back everything.
//! 7. **Effects + receipt + audit** — written in the same transaction;
//!    `with_tenant_connection` commits once (step 11). Nothing is partial.
//!
//! Uncertain-commit recovery (`resolve_outcome`) re-reads the stable
//! receipt/effect identities from a fresh connection — it never dispatches
//! a duplicate and never reports failure without checking.
//!
//! Errors in the denial class (FORBIDDEN, IDEMPOTENCY_CONFLICT,
//! WRITE_IN_PROGRESS) persist an independent `command_audit_events` row in
//! a follow-up transaction — a rejected command leaves an audit fact even
//! though its unit of work rolled back.

use std::future::Future;
use std::pin::Pin;

use sea_orm::{ConnectionTrait, DatabaseTransaction, TransactionTrait};
use uuid::Uuid;

use super::audit::{self, NewAudit};
use super::authority;
use super::effects;
use super::envelope::CommandEnvelope;
use super::error::CommandError;
use super::receipts::{self, ClaimOutcome};
use super::types::{
    AuditPhase, CommandEffect, CommandReceipt, HandlerOutcome, NewEffect, OutcomeKind,
};
use crate::db::routing::Target;
use crate::db::DbRegistry;
use crate::finance::authorization::{
    accept_claim_in_tx, open_routing_target, verify_execution_binding, AuthorizationClaim,
    ResolvedExecutionContext,
};

/// `accept_claim` on an owned catalog connection — the claim commit is an
/// independent catalog transaction (not the tenant UoW's), per §6.4.
async fn accept_claim_on_catalog(
    catalog: &sea_orm::DatabaseConnection,
    claim_id: Uuid,
    command_id: Uuid,
    action: &str,
    payload_digest: &str,
    executor: &crate::finance::authorization::Principal,
) -> Result<AuthorizationClaim, CommandError> {
    let tx = catalog.begin().await.map_err(CommandError::from)?;
    match accept_claim_in_tx(&tx, claim_id, command_id, action, payload_digest).await {
        Ok(claim) => {
            // LM-PAR-02 — stolen claims are rejected: the claim's minted
            // principal must be the executing principal. A mismatch rolls
            // the catalog tx back, so the claim is never consumed.
            if claim.principal.id() != executor.id()
                || claim.principal.kind_str() != executor.kind_str()
            {
                let _ = tx.rollback().await;
                return Err(CommandError::from(
                    crate::finance::authorization::AuthorizationError::forbidden(
                        "claim_principal_mismatch",
                    ),
                ));
            }
            tx.commit().await.map_err(CommandError::from)?;
            Ok(claim)
        }
        Err(e) => {
            let _ = tx.rollback().await;
            Err(CommandError::from(e))
        }
    }
}

/// What the handler sees — the invocation bound to this transaction.
///
/// Owns its context/envelope so the `for<'c>` transaction-closure bound
/// holds: values crossing into the per-command future must be `'static`.
#[derive(Debug, Clone)]
pub struct Invocation {
    pub context: ResolvedExecutionContext,
    pub envelope: CommandEnvelope,
    /// The deterministic command identity (derivable without reads).
    pub command_id: Uuid,
    /// The canonical payload digest recorded on the receipt.
    pub payload_digest: String,
    /// The accepted authorization claim, when the envelope bound one.
    pub claim: Option<AuthorizationClaim>,
}

/// The result of `execute` — either the command committed now or an
/// existing terminal receipt answered verbatim.
#[derive(Debug)]
pub enum Execution {
    /// Fresh execution committed: receipt + effects + audit durable.
    Committed {
        receipt: CommandReceipt,
        effects: Vec<CommandEffect>,
    },
    /// The recorded outcome returned byte-for-byte — never re-executed.
    Replay {
        receipt: CommandReceipt,
        effects: Vec<CommandEffect>,
    },
}

/// A resolved recorded outcome (§6.4 step 12).
#[derive(Debug)]
pub struct ResolvedOutcome {
    pub receipt: CommandReceipt,
    pub effects: Vec<CommandEffect>,
}

/// Per-execution ambient state for kernel helpers that run inside a handler
/// but must reach the global catalog (a different database from the tenant
/// transaction) or hand a structured note back to the command audit row.
/// Scoped by [`execute`] with a task-local, so handlers and their tests keep
/// their existing signatures.
struct Ambient {
    catalog: sea_orm::DatabaseConnection,
    /// Machine-readable audit notes recorded by kernel helpers while the
    /// handler runs (merged into the command audit `detail`).
    notes: std::sync::Mutex<serde_json::Map<String, serde_json::Value>>,
}

tokio::task_local! {
    static AMBIENT: std::sync::Arc<Ambient>;
}

/// What a grant verifies inside the transaction. Implemented by the caller (the
/// AI write gate verifies and consumes a bound approval), so the unit of work
/// itself stays free of workflow concerns.
pub trait GrantCheck: Send + Sync {
    /// Called after the receipt is claimed and before the domain handler runs.
    /// `Ok(Some(outcome))` is a RECORDED denial (the receipt finalises normally
    /// and the handler never runs); `Ok(None)` means the grant's authority was
    /// verified and consumed and the handler may run.
    fn check<'a>(
        &'a self,
        tx: &'a DatabaseTransaction,
        inv: &'a Invocation,
    ) -> Pin<Box<dyn Future<Output = Result<Option<HandlerOutcome>, CommandError>> + Send + 'a>>;
}

/// A one-shot grant that lets exactly ONE unit of work run under a bound
/// approval (ADR-0011, `design-2b.md` section 6). It is the fail-closed way to
/// run an arbitrary domain handler for an AI write: [`execute`] reads it from a
/// task-local in the caller's frame and WRAPS the handler, so the bound approval
/// is verified and consumed inside the same transaction as the write, whatever
/// the domain service does. The domain's own envelope carries echo payloads and
/// most operations do not verify approvals themselves, so the grant verifies
/// against the gate's digest, not the envelope's.
///
/// Denied (recorded, receipt finalised): the first `execute` under the grant
/// whose command type differs from `operation`, and any second `execute` under
/// the same grant. A grant never elevates the principal: operation authority
/// (`authority::authorize`) still runs first.
pub struct ActGrant {
    pub operation: String,
    pub approval_id: Uuid,
    check: std::sync::Arc<dyn GrantCheck>,
    state: std::sync::atomic::AtomicU8,
}

const GRANT_UNUSED: u8 = 0;
const GRANT_USED: u8 = 1;
const GRANT_CONSUMED: u8 = 2;

impl std::fmt::Debug for ActGrant {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ActGrant")
            .field("operation", &self.operation)
            .field("approval_id", &self.approval_id)
            .finish_non_exhaustive()
    }
}

impl ActGrant {
    pub fn new(
        operation: impl Into<String>,
        approval_id: Uuid,
        check: std::sync::Arc<dyn GrantCheck>,
    ) -> std::sync::Arc<Self> {
        std::sync::Arc::new(Self {
            operation: operation.into(),
            approval_id,
            check,
            state: std::sync::atomic::AtomicU8::new(GRANT_UNUSED),
        })
    }

    /// A unit of work ran under this grant (whatever its outcome).
    pub fn was_used(&self) -> bool {
        self.state.load(std::sync::atomic::Ordering::SeqCst) >= GRANT_USED
    }

    /// The bound approval was verified and consumed inside a handler's
    /// transaction.
    pub fn was_consumed(&self) -> bool {
        self.state.load(std::sync::atomic::Ordering::SeqCst) == GRANT_CONSUMED
    }

    /// Post-dispatch tripwire: a COMMITTED execution that did not consume the
    /// approval means the task-local was lost (a spawned task, a changed call
    /// path). The wrapper is the guard; this catches what the wrapper could not
    /// see. Replays and recorded denials are fine.
    pub fn check_postcondition(&self, execution: &Execution) -> Result<(), CommandError> {
        if matches!(execution, Execution::Committed { receipt, .. } if receipt.state == super::types::ReceiptState::Succeeded)
            && !self.was_consumed()
        {
            tracing::error!(
                approval_id = %self.approval_id,
                operation = %self.operation,
                "ALERT: a command committed under an act grant without consuming its approval"
            );
            return Err(CommandError::new(
                crate::finance::context::error::FEATURE_UNAVAILABLE,
                "grant_not_consumed",
                "a write committed without its approval being consumed; stop and investigate",
            ));
        }
        Ok(())
    }
}

tokio::task_local! {
    static GRANT: std::sync::Arc<ActGrant>;
}

/// What the command now executing may know about the act grant it runs under.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GrantView {
    pub operation: String,
    pub approval_id: Uuid,
}

/// The act grant the current command runs under, or `None` when a person or a
/// program called it directly. A domain handler reads this to know that a
/// model proposed what it is writing: a payload never says so itself.
pub fn current_grant() -> Option<GrantView> {
    GRANT
        .try_with(|g| GrantView {
            operation: g.operation.clone(),
            approval_id: g.approval_id,
        })
        .ok()
}

/// Run `fut` (which must perform exactly one [`execute`]) under `grant`.
pub async fn with_grant<T>(grant: std::sync::Arc<ActGrant>, fut: impl Future<Output = T>) -> T {
    GRANT.scope(grant, fut).await
}

/// Enforce the grant inside the transaction, after the receipt is claimed and
/// before the domain handler runs. `Ok(Some(outcome))` is a RECORDED denial (the
/// receipt finalises normally); `Ok(None)` means the grant's authority was
/// verified and consumed and the handler may run.
async fn enforce_grant(
    grant: &ActGrant,
    tx: &DatabaseTransaction,
    inv: &Invocation,
) -> Result<Option<HandlerOutcome>, CommandError> {
    use std::sync::atomic::Ordering;
    let deny = |why: &str| -> Result<Option<HandlerOutcome>, CommandError> {
        Ok(Some(recorded(
            OutcomeKind::Denied,
            crate::finance::context::error::FORBIDDEN,
            why,
            serde_json::json!({"approval_id": grant.approval_id.to_string(), "grant": why}),
        )))
    };
    // One shot: a second execute under the same grant never runs.
    if grant
        .state
        .compare_exchange(GRANT_UNUSED, GRANT_USED, Ordering::SeqCst, Ordering::SeqCst)
        .is_err()
    {
        return deny("grant_already_used");
    }
    if inv.envelope.command_type != grant.operation {
        return deny("grant_operation_mismatch");
    }
    if let Some(denied) = grant.check.check(tx, inv).await? {
        return Ok(Some(denied));
    }
    grant.state.store(GRANT_CONSUMED, Ordering::SeqCst);
    Ok(None)
}

/// The catalog connection of the command currently executing, when called
/// from inside [`execute`]; `None` outside a unit of work.
pub fn ambient_catalog() -> Option<sea_orm::DatabaseConnection> {
    AMBIENT.try_with(|a| a.catalog.clone()).ok()
}

/// Attach a machine-readable note (e.g. `sod_waiver`) to the executing
/// command's audit row. A no-op outside [`execute`].
pub fn record_audit_note(key: &str, value: serde_json::Value) {
    let _ = AMBIENT.try_with(|a| {
        if let Ok(mut notes) = a.notes.lock() {
            notes.insert(key.to_string(), value);
        }
    });
}

/// Merge the recorded audit notes into the handler's `audit_detail`.
fn merge_audit_notes(outcome: &mut HandlerOutcome) {
    let notes = AMBIENT
        .try_with(|a| {
            a.notes
                .lock()
                .map(|mut n| std::mem::take(&mut *n))
                .unwrap_or_default()
        })
        .unwrap_or_default();
    if notes.is_empty() {
        return;
    }
    match outcome.audit_detail.take() {
        Some(serde_json::Value::Object(mut existing)) => {
            existing.extend(notes);
            outcome.audit_detail = Some(serde_json::Value::Object(existing));
        }
        Some(other) => {
            let mut map = notes;
            map.insert("handler_detail".to_string(), other);
            outcome.audit_detail = Some(serde_json::Value::Object(map));
        }
        None => outcome.audit_detail = Some(serde_json::Value::Object(notes)),
    }
}

/// Execute one command inside a single tenant transaction.
///
/// `handler` receives the in-flight `DatabaseTransaction` — all business
/// writes it performs (event append, projection updates) commit or roll
/// back with the receipt/effects/audit rows the kernel writes after it
/// returns `Ok`. Return `Ok(HandlerOutcome)` for semantic outcomes
/// (including `Failed`/`Denied`, which are *recorded*); return
/// `Err(CommandError)` to abort the whole unit of work — nothing persists.
pub async fn execute<F>(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    envelope: CommandEnvelope,
    handler: F,
) -> Result<Execution, CommandError>
where
    F: Send
        + 'static
        + for<'c> FnOnce(
            &'c DatabaseTransaction,
            Invocation,
        ) -> Pin<
            Box<dyn Future<Output = Result<HandlerOutcome, CommandError>> + Send + 'c>,
        >,
{
    let target = open_routing_target(registry, ctx.route())
        .await
        .map_err(CommandError::from)?;
    let operation = envelope.operation();
    let payload_digest = envelope.payload_digest();
    let command_id = envelope.command_id(&ctx.tenant_id(), &payload_digest);

    // §6.4 step 2 — shape/size/scope validation before any transaction;
    // the rejection itself is audited (a scope violation is an event).
    if let Err(err) = envelope.validate(ctx) {
        record_denied_attempt(
            registry,
            &target,
            ctx,
            &envelope,
            command_id,
            &payload_digest,
            &err,
        )
        .await;
        return Err(err);
    }

    // §6.4 step 2b — operation authority at the service boundary
    // (LM-PAR-02): unmapped operations, capability, contract version,
    // and mandatory-claim policy all fail closed here, before the unit
    // of work opens — a denial is audited and never consumes a claim.
    if let Err(err) = authority::authorize(&envelope, ctx) {
        record_denied_attempt(
            registry,
            &target,
            ctx,
            &envelope,
            command_id,
            &payload_digest,
            &err,
        )
        .await;
        return Err(err);
    }

    // Owned copies for the tx future — the `for<'c>` bound requires
    // `'static`-safe captures (no outside borrows may cross into it).
    let inner_ctx = ctx.clone();
    let inner_catalog = registry.catalog.clone();
    let inner_envelope = envelope.clone();
    let inner_digest = payload_digest.clone();
    // An act grant set by the caller wraps the handler (see `ActGrant`).
    let inner_grant = GRANT.try_with(|g| g.clone()).ok();
    let tenant_run =
        crate::db::routing::with_tenant_connection(registry, target.clone(), move |tx| {
            Box::pin(async move {
                // §6.4 step 3 — authorization fence, tenant side.
                verify_execution_binding(tx, &inner_ctx)
                    .await
                    .map_err(CommandError::from)?;
                verify_book_scope(tx, &inner_ctx, &inner_envelope).await?;

                // §6.4 step 4 (read half) — replay fast-path: an existing
                // committed receipt answers without touching the claim.
                if let Some(existing) =
                    receipts::read_receipt(tx, &operation, &inner_envelope.idempotency_key).await?
                {
                    return evaluate_existing(
                        tx,
                        &inner_ctx,
                        &inner_envelope,
                        &inner_digest,
                        existing,
                    )
                    .await;
                }

                // §6.4 step 3 (continued) — approval-bound authority
                // (LM-PAR-02): for operations that accept a bound
                // approval as their grant, the boundary skipped the
                // capability/claim gates — the artifact is verified
                // here, in-tx and fail-closed: it must exist, scope to
                // this entity/book, and have been minted against exactly
                // this invocation's normalized digest. Lifecycle verdict
                // (pending/stale/consumed) stays with the handler's
                // verify_binding, which records a durable DENIED receipt.
                if let Some(approval_id) = inner_envelope.approval_id {
                    authority::verify_bound_approval(
                        tx,
                        &inner_ctx,
                        &operation,
                        approval_id,
                        &inner_envelope.bound_artifact_digest(),
                    )
                    .await?;
                }

                // §6.4 step 3 (continued) — operation fence: consume the
                // bound P05 claim. The catalog commit is independent; a
                // later tenant rollback leaves the claim consumed by this
                // command identity, which a retry re-accepts idempotently.
                let claim = match inner_envelope.claim_id {
                    Some(claim_id) => Some(
                        accept_claim_on_catalog(
                            &inner_catalog,
                            claim_id,
                            command_id,
                            &operation,
                            &inner_digest,
                            &inner_ctx.principal(),
                        )
                        .await?,
                    ),
                    None => None,
                };

                // §6.4 step 4 (claim half) — the unique key is the
                // linearization point.
                let new_row =
                    receipts::new_receipt(&inner_envelope, &inner_ctx, command_id, &inner_digest);
                match receipts::claim_receipt(tx, &new_row).await? {
                    ClaimOutcome::Claimed => {}
                    ClaimOutcome::Existing(existing) => {
                        return evaluate_existing(
                            tx,
                            &inner_ctx,
                            &inner_envelope,
                            &inner_digest,
                            *existing,
                        )
                        .await;
                    }
                }

                // §6.4 step 5 — period guards (FOR SHARE, sorted) when the
                // envelope declares a posting scope.
                if let Some(scope) = &inner_envelope.posting {
                    crate::finance::context::period_guard_for(
                        tx,
                        &scope.book_ids,
                        &scope.accounting_date,
                    )
                    .await
                    .map_err(CommandError::from)?;
                }

                // §6.4 steps 6–9 — the domain handler on this transaction.
                let invocation = Invocation {
                    context: inner_ctx.clone(),
                    envelope: inner_envelope.clone(),
                    command_id,
                    payload_digest: inner_digest.clone(),
                    claim: claim.clone(),
                };
                let mut outcome = match &inner_grant {
                    Some(grant) => match enforce_grant(grant, tx, &invocation).await? {
                        // A recorded denial: the handler never runs.
                        Some(denied) => denied,
                        None => handler(tx, invocation).await?,
                    },
                    None => handler(tx, invocation).await?,
                };
                merge_audit_notes(&mut outcome);

                // §6.4 step 10 — effects + receipt + audit, same tx.
                let recorded =
                    effects::insert_effects(tx, command_id, &inner_digest, &outcome.effects)
                        .await?;
                let business_ids = serde_json::Value::Array(
                    outcome
                        .business_ids
                        .iter()
                        .map(|b| serde_json::json!({"kind": b.kind, "id": b.id}))
                        .collect(),
                );
                let receipt =
                    receipts::finalize_receipt(tx, command_id, &outcome, business_ids).await?;
                audit::append_audit(
                    tx,
                    &audit_row(
                        &inner_ctx,
                        &inner_envelope,
                        command_id,
                        &inner_digest,
                        &claim,
                        AuditPhase::EXECUTION,
                        &outcome,
                    ),
                )
                .await?;

                Ok(Execution::Committed {
                    receipt,
                    effects: recorded,
                })
            })
        });
    // The ambient scope lets kernel helpers reached from the handler read
    // the catalog and attach notes to the audit row (see `Ambient`).
    let ambient = std::sync::Arc::new(Ambient {
        catalog: registry.catalog.clone(),
        notes: std::sync::Mutex::new(serde_json::Map::new()),
    });
    let execution = AMBIENT.scope(ambient, tenant_run).await;

    // §6.3 — denials persist an independent audit row (never masquerading
    // as a success).
    if let Err(err) = &execution {
        if is_denial_class(err) {
            record_denied_attempt(
                registry,
                &target,
                ctx,
                &envelope,
                command_id,
                &payload_digest,
                err,
            )
            .await;
        }
    }
    execution
}

/// Uncertain-commit resolution (§6.4 step 12): from a fresh transaction,
/// look up the recorded outcome by the stable (operation, key) identity —
/// or by command id for `/commands/{id}`. `None` means no commit ever
/// happened; a `RECEIVED`-committed row cannot exist by construction.
pub async fn resolve_outcome(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    operation: &str,
    idempotency_key: &str,
) -> Result<Option<ResolvedOutcome>, CommandError> {
    let target = open_routing_target(registry, ctx.route())
        .await
        .map_err(CommandError::from)?;
    let inner_ctx = ctx.clone();
    let operation = operation.to_string();
    let idempotency_key = idempotency_key.to_string();
    crate::db::routing::with_tenant_connection(registry, target, move |tx| {
        Box::pin(async move {
            let receipt = receipts::read_receipt(tx, &operation, &idempotency_key).await?;
            match receipt {
                Some(receipt) => {
                    let effects = effects::list_effects(tx, receipt.command_id).await?;
                    let mut row = audit_row_base(&inner_ctx, receipt.command_id);
                    row.phase = AuditPhase::RECOVERY;
                    row.outcome = receipt.state.outcome().unwrap_or(OutcomeKind::Ambiguous);
                    row.operation = Some(operation);
                    row.idempotency_key = Some(idempotency_key);
                    audit::append_audit(tx, &row).await?;
                    Ok(Some(ResolvedOutcome { receipt, effects }))
                }
                None => {
                    // Truthful ambiguity — nothing committed under this key.
                    let mut row = audit_row_base(&inner_ctx, Uuid::nil());
                    row.command_id = None;
                    row.phase = AuditPhase::RECOVERY;
                    row.outcome = OutcomeKind::Ambiguous;
                    row.operation = Some(operation);
                    row.idempotency_key = Some(idempotency_key);
                    audit::append_audit(tx, &row).await?;
                    Ok(None)
                }
            }
        })
    })
    .await
}

/// Read the recorded outcome for `(operation, idempotency_key)` WITHOUT writing
/// an audit row (unlike [`resolve_outcome`], which appends a RECOVERY row every
/// call). Used for receipt-first replay: a retried dispatch answers from what
/// was recorded, never from a re-evaluated world. A receipt in another entity
/// is indistinguishable from absent.
pub async fn peek_receipt(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    operation: &str,
    idempotency_key: &str,
) -> Result<Option<ResolvedOutcome>, CommandError> {
    let target = open_routing_target(registry, ctx.route())
        .await
        .map_err(CommandError::from)?;
    let inner_ctx = ctx.clone();
    let operation = operation.to_string();
    let idempotency_key = idempotency_key.to_string();
    crate::db::routing::with_tenant_connection(registry, target, move |tx| {
        Box::pin(async move {
            verify_execution_binding(tx, &inner_ctx)
                .await
                .map_err(CommandError::from)?;
            let Some(receipt) = receipts::read_receipt(tx, &operation, &idempotency_key).await?
            else {
                return Ok(None);
            };
            if receipt.entity_id != inner_ctx.entity_id() {
                return Ok(None);
            }
            let effects = effects::list_effects(tx, receipt.command_id).await?;
            Ok(Some(ResolvedOutcome { receipt, effects }))
        })
    })
    .await
}

/// `/commands/{id}`-style resolution by command identity.
pub async fn resolve_by_command_id(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    command_id: Uuid,
) -> Result<Option<ResolvedOutcome>, CommandError> {
    let target = open_routing_target(registry, ctx.route())
        .await
        .map_err(CommandError::from)?;
    crate::db::routing::with_tenant_connection(registry, target, move |tx| {
        Box::pin(async move {
            let receipt = receipts::get_receipt(tx, command_id).await?;
            match receipt {
                Some(receipt) => {
                    let effects = effects::list_effects(tx, receipt.command_id).await?;
                    Ok(Some(ResolvedOutcome { receipt, effects }))
                }
                None => Ok(None),
            }
        })
    })
    .await
}

/// Evaluate an already-present receipt row against this request.
///
/// - same digest + same principal + terminal → byte-stable REPLAY (with a
///   REPLAY audit row committed in this same transaction);
/// - different digest → IDEMPOTENCY_CONFLICT (same key, different meaning);
/// - different principal → FORBIDDEN — the stored outcome is never leaked
///   to another actor;
/// - `RECEIVED` after the row lock cleared → anomaly → RETRYABLE_CONFLICT.
async fn evaluate_existing(
    tx: &DatabaseTransaction,
    ctx: &ResolvedExecutionContext,
    envelope: &CommandEnvelope,
    payload_digest: &str,
    existing: CommandReceipt,
) -> Result<Execution, CommandError> {
    if existing.payload_digest != payload_digest {
        return Err(CommandError::idempotency_conflict());
    }
    if existing.principal_id != ctx.principal().id()
        || existing.principal_kind != ctx.principal().kind_str()
    {
        return Err(CommandError::forbidden("cross_actor_receipt"));
    }
    if !existing.state.is_terminal() {
        return Err(CommandError::retryable("receipt_committed_incomplete"));
    }
    let effects = effects::list_effects(tx, existing.command_id).await?;
    let mut row = audit_row_base(ctx, existing.command_id);
    row.phase = AuditPhase::REPLAY;
    row.outcome = existing.state.outcome().unwrap_or(OutcomeKind::Ambiguous);
    row.operation = Some(envelope.operation());
    row.idempotency_key = Some(envelope.idempotency_key.clone());
    row.payload_digest = Some(payload_digest.to_string());
    row.claim_id = existing.claim_id;
    audit::append_audit(tx, &row).await?;
    Ok(Execution::Replay {
        receipt: existing,
        effects,
    })
}

/// The envelope's explicit book must be an ACTIVE tenant book owned by the
/// entity — checked when the context itself resolved unscoped.
async fn verify_book_scope(
    tx: &DatabaseTransaction,
    ctx: &ResolvedExecutionContext,
    envelope: &CommandEnvelope,
) -> Result<(), CommandError> {
    let Some(book_id) = envelope.book_id else {
        return Ok(());
    };
    if ctx.book_id() == Some(book_id) {
        return Ok(()); // verify_execution_binding already checked it.
    }
    let row = tx
        .query_one(sea_orm::Statement::from_sql_and_values(
            sea_orm::DbBackend::Postgres,
            "SELECT entity_id::text AS entity_id, lifecycle::text AS lifecycle \
             FROM books WHERE id = $1::uuid",
            [book_id.to_string().into()],
        ))
        .await
        .map_err(CommandError::storage)?
        .ok_or_else(|| CommandError::not_found("books", book_id))?;
    let owner: String = row
        .try_get("", "entity_id")
        .map_err(CommandError::storage)?;
    if Uuid::parse_str(&owner).map_err(|_| CommandError::dependency("book_entity_decode"))?
        != ctx.entity_id()
    {
        return Err(CommandError::not_found("books", book_id));
    }
    let lifecycle: String = row
        .try_get("", "lifecycle")
        .map_err(CommandError::storage)?;
    if lifecycle != "ACTIVE" {
        return Err(CommandError::retryable("book_not_active"));
    }
    Ok(())
}

fn is_denial_class(err: &CommandError) -> bool {
    matches!(
        err.code(),
        "FORBIDDEN" | "IDEMPOTENCY_CONFLICT" | "WRITE_IN_PROGRESS" | "RETRYABLE_CONFLICT"
    )
}

/// Persist a denied-attempt audit row in its own transaction — it must
/// survive the command transaction's rollback.
async fn record_denied_attempt(
    registry: &DbRegistry,
    target: &Target,
    ctx: &ResolvedExecutionContext,
    envelope: &CommandEnvelope,
    command_id: Uuid,
    payload_digest: &str,
    err: &CommandError,
) {
    let phase = match err.code() {
        "FORBIDDEN" => AuditPhase::AUTHZ,
        _ => AuditPhase::RECEIPT,
    };
    let mut row = audit_row_base(ctx, command_id);
    row.command_id = Some(command_id);
    row.phase = phase;
    row.outcome = OutcomeKind::Denied;
    row.operation = Some(envelope.operation());
    row.idempotency_key = Some(envelope.idempotency_key.clone());
    row.payload_digest = Some(payload_digest.to_string());
    row.claim_id = envelope.claim_id;
    row.error_code = Some(err.code().to_string());
    row.error_reason = Some(err.reason().to_string());
    // Best-effort: an audit write failure never masks the real denial.
    let _ = crate::db::routing::with_tenant_connection(registry, target.clone(), move |tx| {
        Box::pin(async move { audit::append_audit(tx, &row).await })
    })
    .await;
}

fn audit_row_base(ctx: &ResolvedExecutionContext, command_id: Uuid) -> NewAudit {
    NewAudit {
        audit_id: Uuid::new_v4(),
        command_id: Some(command_id),
        phase: AuditPhase::EXECUTION,
        outcome: OutcomeKind::Succeeded,
        operation: None,
        idempotency_key: None,
        payload_digest: None,
        principal_kind: Some(ctx.principal().kind_str().to_string()),
        principal_id: Some(ctx.principal().id()),
        membership_id: Some(ctx.membership_id()),
        entity_id: Some(ctx.entity_id()),
        book_id: ctx.book_id(),
        tenant_id: Some(ctx.tenant_id()),
        channel: Some(ctx.channel().as_str().to_string()),
        claim_id: None,
        error_code: None,
        error_reason: None,
        state_before_digest: None,
        state_after_digest: None,
        correlation_id: ctx.correlation_id().map(str::to_string),
        causation_id: ctx.causation_id().map(str::to_string),
        detail: None,
    }
}

fn audit_row(
    ctx: &ResolvedExecutionContext,
    envelope: &CommandEnvelope,
    command_id: Uuid,
    payload_digest: &str,
    claim: &Option<AuthorizationClaim>,
    phase: &'static str,
    outcome: &HandlerOutcome,
) -> NewAudit {
    let mut row = audit_row_base(ctx, command_id);
    row.phase = phase;
    row.outcome = outcome.outcome;
    row.operation = Some(envelope.operation());
    row.idempotency_key = Some(envelope.idempotency_key.clone());
    row.payload_digest = Some(payload_digest.to_string());
    row.book_id = envelope.effective_book(ctx);
    row.claim_id = claim.as_ref().map(|c| c.id);
    row.error_code = outcome.error_code.clone();
    row.error_reason = outcome.error_reason.clone();
    row.state_before_digest = outcome.state_before_digest.clone();
    row.state_after_digest = outcome.state_after_digest.clone();
    row.correlation_id = envelope
        .correlation_id
        .clone()
        .or_else(|| ctx.correlation_id().map(str::to_string));
    row.causation_id = envelope
        .causation_id
        .clone()
        .or_else(|| ctx.causation_id().map(str::to_string));
    row.detail = outcome.audit_detail.clone();
    row
}

/// Convenience for handlers: build a succeeded outcome.
pub fn succeeded(
    result: serde_json::Value,
    business_ids: Vec<super::types::BusinessId>,
    effects: Vec<NewEffect>,
) -> HandlerOutcome {
    HandlerOutcome {
        outcome: OutcomeKind::Succeeded,
        result,
        error_code: None,
        error_reason: None,
        business_ids,
        effects,
        state_before_digest: None,
        state_after_digest: None,
        audit_detail: None,
    }
}

/// Convenience for handlers: build a recorded denial/failure outcome —
/// persisted as a terminal receipt, never re-executed.
pub fn recorded(
    outcome: OutcomeKind,
    error_code: &str,
    error_reason: &str,
    result: serde_json::Value,
) -> HandlerOutcome {
    HandlerOutcome {
        outcome,
        result,
        error_code: Some(error_code.to_string()),
        error_reason: Some(error_reason.to_string()),
        business_ids: Vec::new(),
        effects: Vec::new(),
        state_before_digest: None,
        state_after_digest: None,
        audit_detail: None,
    }
}
