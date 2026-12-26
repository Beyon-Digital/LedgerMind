//! P06 real-Postgres proofs for the command kernel (handoff §6.2–§6.7;
//! contracts/v1/command-envelope.md): envelope→digest→identity, the
//! one-transaction unit of work, byte-stable idempotency receipts,
//! concurrent same-key linearization, per-command audit, deterministic
//! effect identities, and the P05 claim binding.
//!
//! Same `#[path]`-include technique as `finance_authorization.rs`: the
//! kernel's leaf files resolve `crate::` references through the shims below
//! so the bytes under test are identical to the post-wiring build. The DDL
//! executed here is `include_str!`'d by `commands/ddl.rs` — byte-identical
//! to the proposed tenant_template migration.
//!
//! No sleeps: races use `RaceGate` + `pg_stat_activity` lock-waiter polls.

mod common;
mod finance_harness;

use std::future::Future;
use std::pin::Pin;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;

// ---- crate-path shims for the #[path]-included kernel files --------------
mod db {
    pub use core_lib::db::*;
}
mod errors {
    pub use core_lib::errors::*;
}
mod ledger {
    pub use core_lib::ledger::*;
}
mod finance {
    pub mod context {
        pub use core_lib::finance::context::*;
    }
    pub mod authorization {
        pub use core_lib::finance::authorization::*;
    }
    pub mod copilot {
        pub use core_lib::finance::copilot::act_gate;
    }
}

#[allow(dead_code)]
#[path = "../../src/finance/commands/audit.rs"]
mod audit;
#[allow(dead_code)]
#[path = "../../src/finance/commands/authority.rs"]
mod authority;
#[allow(dead_code)]
#[path = "../../src/finance/commands/ddl.rs"]
mod ddl;
#[allow(dead_code)]
#[path = "../../src/finance/commands/digest.rs"]
mod digest;
#[allow(dead_code)]
#[path = "../../src/finance/commands/effects.rs"]
mod effects;
#[allow(dead_code)]
#[path = "../../src/finance/commands/envelope.rs"]
mod envelope;
#[allow(dead_code)]
#[path = "../../src/finance/commands/error.rs"]
mod error;
#[allow(dead_code)]
#[path = "../../src/finance/commands/receipts.rs"]
mod receipts;
#[allow(dead_code)]
#[path = "../../src/finance/commands/types.rs"]
mod types;
#[allow(dead_code)]
#[path = "../../src/finance/commands/uow.rs"]
mod uow;

use envelope::{CommandEnvelope, PostingScope};
use error::CommandError;
use sea_orm::{ConnectionTrait, DatabaseTransaction, Statement, TransactionTrait};
use types::{BusinessId, HandlerOutcome, NewEffect, OutcomeKind};
use uow::{Execution, Invocation};
use uuid::Uuid;

use core_lib::finance::{authorization, context, identity};
use core_lib::workspaces::OWNER_SCOPES;
use finance_harness::assertions::{assert_state_unchanged, snapshot_financial_state};
use finance_harness::barriers::RaceGate;
use finance_harness::failpoints::terminate_backend;
use finance_harness::fixtures::{FinanceHarness, TenantFixture};
use finance_harness::payloads::journal_commit;

fn skip() -> bool {
    common::docker_tests_disabled()
}

// ---------------------------------------------------------------------------
// fixture
// ---------------------------------------------------------------------------

struct Fx {
    harness: FinanceHarness,
    tenant: TenantFixture,
    owner: Uuid,
    entity_id: Uuid,
    book_id: Uuid,
    owner_ctx: authorization::ResolvedExecutionContext,
}

/// Pool tenant + P05 catalog DDL + owner user/membership + mapped entity +
/// primary book + the P06 kernel DDL inside the tenant schema.
async fn fixture(label: &str) -> Option<Fx> {
    let harness = FinanceHarness::boot(label).await?;
    let tenant = harness.pool_tenant(label).await;

    harness
        .registry
        .catalog
        .execute_unprepared(authorization::ddl::CATALOG_DDL)
        .await
        .expect("P05 catalog ddl");

    let pool = harness.pool_conn().await;
    pool.execute_unprepared(&format!(
        "INSERT INTO {} (base_currency,country,fiscal_year_start_month,business_type) \
         VALUES ('USD','US',1,'service')",
        tenant.table("workspace_preferences")
    ))
    .await
    .expect("workspace preferences seed");

    let owner = Uuid::new_v4();
    catalog_insert_user(&harness, owner).await;
    catalog_assign(
        &harness,
        owner,
        tenant.tenant_id,
        "COMPANY_OWNER",
        &scopes_sql(OWNER_SCOPES),
    )
    .await;

    let mapped = identity::map_existing_tenant(&harness.registry, tenant.tenant_id)
        .await
        .expect("map tenant");

    // Book provisioning + the kernel DDL share one schema-scoped tx.
    let ht = harness.begin_tx(&tenant).await;
    let book = context::provision_primary_book(&ht.tx, mapped.entity_id, "GL", "General ledger")
        .await
        .expect("primary book");
    ht.exec(ddl::TENANT_DDL).await.expect("kernel ddl applies");
    ht.commit().await.expect("book+ddl commit");

    let owner_ctx = authorization::resolve_rest(
        &harness.registry,
        &tenant.ctx(&owner.to_string()),
        &authorization::RequestSelection {
            entity_id: Some(mapped.entity_id),
            book_id: Some(book.id),
            correlation_id: Some("corr-fixture".into()),
            causation_id: None,
        },
    )
    .await
    .expect("owner ctx resolves");

    Some(Fx {
        harness,
        tenant,
        owner,
        entity_id: mapped.entity_id,
        book_id: book.id,
        owner_ctx,
    })
}

async fn catalog_insert_user(h: &FinanceHarness, user: Uuid) {
    h.registry
        .catalog
        .execute_unprepared(&format!(
            "INSERT INTO global_catalog.users (id,email,password_hash,first_name,last_name) \
             VALUES ('{user}','{user}@commands.test','!external-auth','','') \
             ON CONFLICT (id) DO NOTHING"
        ))
        .await
        .unwrap();
}

async fn catalog_assign(h: &FinanceHarness, user: Uuid, tenant: Uuid, role: &str, scopes: &str) {
    h.registry
        .catalog
        .execute_unprepared(&format!(
            "INSERT INTO global_catalog.tenant_assignments \
             (user_id,tenant_id,assigned_role,granted_scopes) \
             VALUES ('{user}','{tenant}','{role}',{scopes})"
        ))
        .await
        .unwrap();
}

fn scopes_sql(scopes: &[&str]) -> String {
    format!(
        "ARRAY[{}]::text[]",
        scopes
            .iter()
            .map(|s| format!("'{s}'"))
            .collect::<Vec<_>>()
            .join(",")
    )
}

/// Count rows in a fixture table.
async fn count_rows(fx: &Fx, table: &str, extra_where: &str) -> i64 {
    let pool = fx.harness.pool_conn().await;
    let sql = format!(
        "SELECT COUNT(*)::text AS n FROM {} {extra_where}",
        fx.tenant.table(table)
    );
    let row = pool
        .query_one(Statement::from_string(sea_orm::DbBackend::Postgres, sql))
        .await
        .expect("count query")
        .expect("row");
    row.try_get::<String>("", "n").unwrap().parse().unwrap()
}

fn journal_envelope(fx: &Fx, key: &str, marker: &str) -> CommandEnvelope {
    CommandEnvelope {
        command_type: "journal.post".into(),
        contract_version: 1,
        idempotency_key: key.into(),
        entity_id: fx.entity_id,
        book_id: Some(fx.book_id),
        target: None,
        payload: serde_json::json!({
            "description": "kernel proof",
            "marker": marker,
            "lines": [
                {"account_number": "1000", "debit_amount": "100.0000", "credit_amount": "0.0000"},
                {"account_number": "2000", "debit_amount": "0.0000", "credit_amount": "100.0000"}
            ]
        }),
        source_refs: vec![],
        correlation_id: Some(format!("corr-{key}")),
        causation_id: None,
        approval_id: None,
        policy_revision: None,
        claim_id: None,
        posting: None,
    }
}

/// `journal_envelope` plus a minted P05 claim bound to the exact
/// (action, payload_digest, book, command) the envelope carries —
/// LM-PAR-02 makes `journal.post` claim-required at the boundary.
async fn claimed_journal_envelope(fx: &Fx, key: &str, marker: &str) -> CommandEnvelope {
    let env = journal_envelope(fx, key, marker);
    let digest = env.payload_digest();
    let mut binding = authorization::ClaimBinding::new("journal.post", digest.clone());
    binding.book_id = Some(fx.book_id);
    binding.command_id = Some(env.command_id(&fx.tenant.tenant_id, &digest));
    let claim = authorization::mint_claim(&fx.harness.registry, &fx.owner_ctx, &binding)
        .await
        .expect("claim mints");
    CommandEnvelope {
        claim_id: Some(claim.id),
        ..env
    }
}

/// The test handler: appends one real ledger event inside the UoW
/// transaction and declares a deterministic `LEDGER_EVENT` effect whose
/// identity doubles as the event's `execution_id` — so the event is itself
/// dedupe-stable (`idx_events_execution_id`).
fn journal_handler(
    owner: Uuid,
    stream: Uuid,
    expected_version: i32,
    calls: Arc<AtomicUsize>,
) -> Box<Handler> {
    Box::new(move |tx, inv| {
        Box::pin(async move {
            calls.fetch_add(1, Ordering::SeqCst);
            let effect_id = digest::effect_identity(&inv.command_id, "ledger-event:0");
            let outcome = ledger::command::commit(
                tx,
                journal_commit(
                    &owner.to_string(),
                    stream,
                    expected_version,
                    "1000",
                    "2000",
                    "100.0000",
                    Some(effect_id),
                ),
            )
            .await
            .map_err(CommandError::storage)?;
            if !outcome.success {
                // §6.4 step 9 — a failed semantic result aborts the UoW.
                return Err(CommandError::version_conflict("events", stream));
            }
            let mut o = uow::succeeded(
                serde_json::json!({
                    "committed_version": outcome.dynamic_version,
                    "deduplicated": outcome.deduplicated
                }),
                vec![BusinessId {
                    kind: "journal".into(),
                    id: stream.to_string(),
                }],
                vec![NewEffect {
                    effect_kind: "LEDGER_EVENT".into(),
                    effect_key: "ledger-event:0".into(),
                    target_book_id: inv.envelope.effective_book(&inv.context),
                    target: Some("book".into()),
                    request_digest: None,
                    outcome: OutcomeKind::Succeeded,
                    result_ref: Some(effect_id.to_string()),
                }],
            );
            o.state_before_digest = Some(digest::sha256_hex("before"));
            o.state_after_digest = Some(digest::sha256_hex("after"));
            Ok(o)
        })
    })
}

type HandlerFut<'c> =
    Pin<Box<dyn Future<Output = Result<HandlerOutcome, CommandError>> + Send + 'c>>;

type Handler = dyn for<'c> FnOnce(&'c DatabaseTransaction, Invocation) -> HandlerFut<'c> + Send;

/// Commits one ledger event inside the UoW, then fails — proves rollback.
fn failing_after_write_handler(owner: Uuid, stream: Uuid) -> Box<Handler> {
    Box::new(move |tx, _inv| {
        Box::pin(async move {
            let outcome = ledger::command::commit(
                tx,
                journal_commit(
                    &owner.to_string(),
                    stream,
                    0,
                    "1000",
                    "2000",
                    "1.0000",
                    None,
                ),
            )
            .await
            .map_err(CommandError::storage)?;
            assert!(outcome.success);
            Err(CommandError::dependency("injected_mid_uow_failure"))
        })
    })
}

/// Runs a stale-version commit inside the UoW — ledger refuses (success=false)
/// → handler maps it to VERSION_CONFLICT.
fn stale_version_handler(owner: Uuid, stream: Uuid) -> Box<Handler> {
    Box::new(move |tx, _inv| {
        Box::pin(async move {
            let outcome = ledger::command::commit(
                tx,
                journal_commit(
                    &owner.to_string(),
                    stream,
                    0, // stale expected_version → success=false
                    "1000",
                    "2000",
                    "7.0000",
                    None,
                ),
            )
            .await
            .map_err(CommandError::storage)?;
            if !outcome.success {
                return Err(CommandError::version_conflict("events", stream));
            }
            Ok(uow::succeeded(serde_json::Value::Null, vec![], vec![]))
        })
    })
}

/// Commits, hands its backend pid to the killer lane, parks on the gate,
/// then touches the dead backend — §6.4 step 12 crash path.
fn killed_uow_handler(
    owner: Uuid,
    stream: Uuid,
    pid_tx: std::sync::mpsc::Sender<i32>,
    armed: RaceGate,
    dead: RaceGate,
) -> Box<Handler> {
    Box::new(move |tx, inv| {
        Box::pin(async move {
            let outcome = ledger::command::commit(
                tx,
                journal_commit(
                    &owner.to_string(),
                    stream,
                    0,
                    "1000",
                    "2000",
                    "9.0000",
                    Some(digest::effect_identity(&inv.command_id, "ledger-event:0")),
                ),
            )
            .await
            .map_err(CommandError::storage)?;
            assert!(outcome.success);
            let pid = finance_harness::fixtures::backend_pid(tx).await.unwrap();
            pid_tx.send(pid).unwrap();
            armed.wait().await;
            dead.wait().await;
            tx.query_one(Statement::from_string(
                sea_orm::DbBackend::Postgres,
                "SELECT 1".to_string(),
            ))
            .await
            .map_err(CommandError::storage)?;
            Ok(uow::succeeded(serde_json::Value::Null, vec![], vec![]))
        })
    })
}

/// Returns the canned recorded outcome; `calls` proves the replay never
/// re-ran the body.
fn recorded_handler(
    outcome: OutcomeKind,
    code: &'static str,
    reason: &'static str,
    result: serde_json::Value,
    calls: Arc<AtomicUsize>,
) -> Box<Handler> {
    Box::new(move |_tx, _inv| {
        Box::pin(async move {
            calls.fetch_add(1, Ordering::SeqCst);
            Ok(uow::recorded(outcome, code, reason, result))
        })
    })
}

/// Never writes; used only where the UoW must reject before dispatch.
fn noop_handler() -> Box<Handler> {
    Box::new(|_tx, _inv| {
        Box::pin(async move { Ok(uow::succeeded(serde_json::Value::Null, vec![], vec![])) })
    })
}

/// Commits then fails — the racing "winner" whose rollback the loser reclaims.
fn reclaim_fail_handler(owner: Uuid) -> Box<Handler> {
    Box::new(move |tx, _inv| {
        Box::pin(async move {
            let _ = ledger::command::commit(
                tx,
                journal_commit(
                    &owner.to_string(),
                    Uuid::new_v4(),
                    0,
                    "1000",
                    "2000",
                    "1.0000",
                    None,
                ),
            )
            .await;
            Err(CommandError::dependency("winner_rollback"))
        })
    })
}

// ---------------------------------------------------------------------------
// tests
// ---------------------------------------------------------------------------

/// A committed command leaves one SUCCEEDED receipt, one effect row, one
/// audit row, and the handler's event + projection — all in the same commit.
#[tokio::test]
async fn committed_command_writes_receipt_effects_audit_atomically() {
    if skip() {
        return;
    }
    let fx = fixture("p06-commit").await.expect("fixture");
    let env = claimed_journal_envelope(&fx, "k-commit", "a").await;
    let stream = Uuid::new_v4();
    let calls = Arc::new(AtomicUsize::new(0));

    let execution = uow::execute(
        &fx.harness.registry,
        &fx.owner_ctx,
        env.clone(),
        journal_handler(fx.owner, stream, 0, calls.clone()),
    )
    .await
    .expect("execute");

    let Execution::Committed { receipt, effects } = execution else {
        panic!("fresh key must commit");
    };
    assert_eq!(receipt.state.as_str(), "SUCCEEDED");
    assert_eq!(receipt.operation, "journal.post");
    assert_eq!(receipt.idempotency_key, "k-commit");
    assert_eq!(receipt.payload_digest.len(), 64);
    assert_eq!(receipt.principal_id, fx.owner);
    assert_eq!(receipt.entity_id, fx.entity_id);
    assert_eq!(receipt.book_id, Some(fx.book_id));
    assert!(receipt.completed_at.is_some());
    assert_eq!(
        receipt.result,
        Some(serde_json::json!({"committed_version": 1, "deduplicated": false}))
    );

    // The handler's ledger write committed in the same transaction — the
    // event row only. HC11: raw `ledger::commit` no longer projects; the
    // frozen projection + canonical book surfaces stay empty here (the
    // projection lives on the journal.post pipeline, covered by
    // finance_posting).
    assert_eq!(count_rows(&fx, "events", "WHERE 1=1").await, 1);
    assert_eq!(
        count_rows(&fx, "projected_ledger_entries", "WHERE 1=1").await,
        0
    );
    assert_eq!(count_rows(&fx, "book_journal_lines", "WHERE 1=1").await, 0);

    // Effect identity is the derived one — verifiable without reading rows.
    assert_eq!(effects.len(), 1);
    let derived = digest::effect_identity(&receipt.command_id, "ledger-event:0");
    assert_eq!(effects[0].effect_id, derived);
    assert_eq!(effects[0].outcome.as_str(), "SUCCEEDED");

    // The audit row carries the full authorization + execution context.
    assert_eq!(
        count_rows(&fx, "command_audit_events", "WHERE 1=1").await,
        1
    );
    let pool = fx.harness.pool_conn().await;
    let audit_row = pool
        .query_one(Statement::from_string(
            sea_orm::DbBackend::Postgres,
            format!(
                "SELECT phase, outcome::text AS outcome, principal_id::text AS pid, \
                 entity_id::text AS eid, book_id::text AS bid, claim_id::text AS cid, \
                 channel, state_before_digest, state_after_digest, error_code \
                 FROM {}",
                fx.tenant.table("command_audit_events")
            ),
        ))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        audit_row.try_get::<String>("", "phase").unwrap(),
        "EXECUTION"
    );
    assert_eq!(
        audit_row.try_get::<String>("", "outcome").unwrap(),
        "SUCCEEDED"
    );
    assert_eq!(
        audit_row.try_get::<String>("", "pid").unwrap(),
        fx.owner.to_string()
    );
    assert_eq!(
        audit_row.try_get::<String>("", "eid").unwrap(),
        fx.entity_id.to_string()
    );
    assert_eq!(
        audit_row.try_get::<String>("", "bid").unwrap(),
        fx.book_id.to_string()
    );
    assert_eq!(audit_row.try_get::<String>("", "channel").unwrap(), "REST");
    // `cid` is the consumed claim — LM-PAR-02 binds it into the audit row.
    assert_eq!(
        audit_row.try_get::<String>("", "cid").unwrap(),
        env.claim_id.expect("claimed envelope").to_string()
    );
    assert!(audit_row
        .try_get::<Option<String>>("", "state_before_digest")
        .unwrap()
        .is_some());
}

/// A replay returns the recorded outcome byte-for-byte and never
/// re-executes the handler — a fresh connection is a process-restart
/// stand-in.
#[tokio::test]
async fn replay_returns_byte_stable_outcome_never_reexecutes() {
    if skip() {
        return;
    }
    let fx = fixture("p06-replay").await.expect("fixture");
    let env = claimed_journal_envelope(&fx, "k-replay", "b").await;
    let stream = Uuid::new_v4();
    let calls = Arc::new(AtomicUsize::new(0));

    let first = uow::execute(
        &fx.harness.registry,
        &fx.owner_ctx,
        env.clone(),
        journal_handler(fx.owner, stream, 0, calls.clone()),
    )
    .await
    .expect("first executes");

    // Second submission on a fresh connection — a "restart".
    let second = uow::execute(
        &fx.harness.registry,
        &fx.owner_ctx,
        env,
        journal_handler(fx.owner, stream, 0, calls.clone()),
    )
    .await
    .expect("replay resolves");

    let Execution::Committed {
        receipt: r1,
        effects: e1,
    } = first
    else {
        panic!();
    };
    let Execution::Replay {
        receipt: r2,
        effects: e2,
    } = second
    else {
        panic!("identical key+payload must replay");
    };

    assert_eq!(calls.load(Ordering::SeqCst), 1, "handler ran exactly once");
    // Byte-stable: the stored result is returned verbatim.
    assert_eq!(
        serde_json::to_vec(&r2.result).unwrap(),
        serde_json::to_vec(&r1.result).unwrap()
    );
    assert_eq!(r2.command_id, r1.command_id);
    assert_eq!(r2.payload_digest, r1.payload_digest);
    assert_eq!(e2.len(), 1);
    assert_eq!(e2[0].effect_id, e1[0].effect_id);

    assert_eq!(count_rows(&fx, "events", "WHERE 1=1").await, 1);
    assert_eq!(count_rows(&fx, "command_receipts", "WHERE 1=1").await, 1);
    assert_eq!(count_rows(&fx, "command_effects", "WHERE 1=1").await, 1);
    // EXECUTION + REPLAY audit rows.
    assert_eq!(
        count_rows(&fx, "command_audit_events", "WHERE 1=1").await,
        2
    );
}

/// N racing same-key submissions linearize: exactly one commits, the rest
/// observe the recorded outcome.
#[tokio::test]
async fn concurrent_same_key_submissions_linearize() {
    if skip() {
        return;
    }
    let fx = fixture("p06-race").await.expect("fixture");
    let lanes = 4;
    let gate = RaceGate::new(lanes);
    let stream = Uuid::new_v4();
    let calls = Arc::new(AtomicUsize::new(0));

    let mut handles = Vec::new();
    for _ in 0..lanes {
        let registry = fx.harness.registry.clone();
        let ctx = fx.owner_ctx.clone();
        let env = claimed_journal_envelope(&fx, "k-race", "race").await;
        let gate = gate.clone();
        let calls = calls.clone();
        handles.push(tokio::spawn(async move {
            gate.wait().await;
            uow::execute(
                &registry,
                &ctx,
                env,
                journal_handler(ctx.principal().id(), stream, 0, calls),
            )
            .await
        }));
    }

    let mut committed = 0usize;
    let mut replayed = 0usize;
    let mut receipts_seen = Vec::new();
    for h in handles {
        match h.await.expect("lane joins") {
            Ok(Execution::Committed { receipt, .. }) => {
                committed += 1;
                receipts_seen.push(receipt.command_id);
            }
            Ok(Execution::Replay { receipt, .. }) => {
                replayed += 1;
                receipts_seen.push(receipt.command_id);
            }
            Err(e) => panic!("a lane must not fail: {e:?}"),
        }
    }
    assert_eq!(committed, 1, "exactly one winner commits");
    assert_eq!(replayed, lanes - 1, "every loser observes the receipt");
    assert!(
        receipts_seen.iter().all(|id| *id == receipts_seen[0]),
        "all lanes resolve to the same command identity"
    );
    assert_eq!(calls.load(Ordering::SeqCst), 1, "handler ran once");
    assert_eq!(count_rows(&fx, "events", "WHERE 1=1").await, 1);
    assert_eq!(count_rows(&fx, "command_receipts", "WHERE 1=1").await, 1);
}

/// Same key + different payload → IDEMPOTENCY_CONFLICT, no new receipt, no
/// state change; the conflict itself is audited.
#[tokio::test]
async fn same_key_different_payload_is_idempotency_conflict() {
    if skip() {
        return;
    }
    let fx = fixture("p06-conflict").await.expect("fixture");
    let stream = Uuid::new_v4();
    let calls = Arc::new(AtomicUsize::new(0));

    uow::execute(
        &fx.harness.registry,
        &fx.owner_ctx,
        claimed_journal_envelope(&fx, "k-conflict", "original").await,
        journal_handler(fx.owner, stream, 0, calls.clone()),
    )
    .await
    .expect("first commits");

    let before = snapshot_financial_state(&fx.harness.pool_conn().await, &fx.tenant.schema)
        .await
        .expect("snapshot");

    let err = uow::execute(
        &fx.harness.registry,
        &fx.owner_ctx,
        claimed_journal_envelope(&fx, "k-conflict", "changed-payload").await,
        journal_handler(fx.owner, Uuid::new_v4(), 0, calls.clone()),
    )
    .await
    .unwrap_err();
    assert_eq!(err.code(), "IDEMPOTENCY_CONFLICT");
    assert_eq!(calls.load(Ordering::SeqCst), 1, "handler never re-ran");

    let after = snapshot_financial_state(&fx.harness.pool_conn().await, &fx.tenant.schema)
        .await
        .expect("snapshot");
    assert_state_unchanged(&before, &after);

    // The denied-attempt audit row persisted independently.
    let pool = fx.harness.pool_conn().await;
    let row = pool
        .query_one(Statement::from_string(
            sea_orm::DbBackend::Postgres,
            format!(
                "SELECT outcome::text AS outcome, error_code, phase FROM {} \
                 WHERE error_code IS NOT NULL",
                fx.tenant.table("command_audit_events")
            ),
        ))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(row.try_get::<String>("", "outcome").unwrap(), "DENIED");
    assert_eq!(
        row.try_get::<String>("", "error_code").unwrap(),
        "IDEMPOTENCY_CONFLICT"
    );
    assert_eq!(row.try_get::<String>("", "phase").unwrap(), "RECEIPT");
}

/// A different principal replaying the same key is denied without the
/// stored outcome leaking.
#[tokio::test]
async fn cross_actor_replay_is_forbidden_without_leak() {
    if skip() {
        return;
    }
    let fx = fixture("p06-xactor").await.expect("fixture");
    let stream = Uuid::new_v4();
    let calls = Arc::new(AtomicUsize::new(0));

    let Execution::Committed { .. } = uow::execute(
        &fx.harness.registry,
        &fx.owner_ctx,
        claimed_journal_envelope(&fx, "k-xactor", "orig").await,
        journal_handler(fx.owner, stream, 0, calls.clone()),
    )
    .await
    .expect("committed") else {
        panic!();
    };

    // A second member of the same entity — FINANCE_MANAGER so it holds
    // journal:post and passes the LM-PAR-02 capability fence; the receipt
    // check (not the boundary) is what must deny the replay.
    let stranger = Uuid::new_v4();
    catalog_insert_user(&fx.harness, stranger).await;
    identity::grant_entity_membership(
        &fx.harness.registry,
        fx.owner,
        fx.entity_id,
        stranger,
        "FINANCE_MANAGER",
        &["ledger:read".to_string(), "ledger:write".to_string()],
    )
    .await
    .expect("stranger membership");
    let stranger_ctx = authorization::resolve_rest(
        &fx.harness.registry,
        &fx.tenant.ctx(&stranger.to_string()),
        &authorization::RequestSelection {
            entity_id: Some(fx.entity_id),
            book_id: Some(fx.book_id),
            correlation_id: None,
            causation_id: None,
        },
    )
    .await
    .expect("stranger resolves");

    let env = claimed_journal_envelope(&fx, "k-xactor", "orig").await;
    let err = uow::execute(
        &fx.harness.registry,
        &stranger_ctx,
        env,
        journal_handler(stranger, stream, 0, calls.clone()),
    )
    .await
    .unwrap_err();
    assert_eq!(err.code(), "FORBIDDEN");
    assert_eq!(err.reason(), "cross_actor_receipt");
    assert_eq!(calls.load(Ordering::SeqCst), 1);
    assert_eq!(count_rows(&fx, "command_receipts", "WHERE 1=1").await, 1);
}

/// A handler that fails mid-UoW rolls back atomically: no receipt, no
/// effects, no audit, no handler rows.
#[tokio::test]
async fn mid_uow_failure_leaves_no_partial_state() {
    if skip() {
        return;
    }
    let fx = fixture("p06-fail").await.expect("fixture");
    let stream = Uuid::new_v4();

    let handler = failing_after_write_handler(fx.owner, stream);

    let before = snapshot_financial_state(&fx.harness.pool_conn().await, &fx.tenant.schema)
        .await
        .expect("snapshot");
    let err = uow::execute(
        &fx.harness.registry,
        &fx.owner_ctx,
        claimed_journal_envelope(&fx, "k-fail", "x").await,
        handler,
    )
    .await
    .unwrap_err();
    assert_eq!(err.code(), "DEPENDENCY_UNAVAILABLE");
    assert_eq!(err.reason(), "injected_mid_uow_failure");

    let after = snapshot_financial_state(&fx.harness.pool_conn().await, &fx.tenant.schema)
        .await
        .expect("snapshot");
    assert_state_unchanged(&before, &after);
    assert_eq!(
        count_rows(&fx, "command_audit_events", "WHERE 1=1").await,
        0
    );

    // A clean retry of the identical key re-executes — the rolled-back
    // claim left no receipt behind.
    uow::execute(
        &fx.harness.registry,
        &fx.owner_ctx,
        claimed_journal_envelope(&fx, "k-fail", "x").await,
        journal_handler(fx.owner, Uuid::new_v4(), 0, Arc::new(AtomicUsize::new(0))),
    )
    .await
    .expect("retry after rollback re-executes");
    assert_eq!(count_rows(&fx, "command_receipts", "WHERE 1=1").await, 1);
}

/// `ledger::commit` `success=false` inside the handler aborts the whole
/// UoW — §6.4 step 9.
#[tokio::test]
async fn ledger_semantic_failure_rolls_back_entire_uow() {
    if skip() {
        return;
    }
    let fx = fixture("p06-semfail").await.expect("fixture");
    let stream = Uuid::new_v4();
    // Seed the stream to version 1 outside the UoW.
    {
        let ht = fx.harness.begin_tx(&fx.tenant).await;
        let out = ledger::command::commit(
            &ht.tx,
            journal_commit(
                &fx.owner.to_string(),
                stream,
                0,
                "1000",
                "2000",
                "5.0000",
                None,
            ),
        )
        .await
        .expect("seed commit");
        assert!(out.success);
        ht.commit().await.unwrap();
    }

    let handler = stale_version_handler(fx.owner, stream);

    let err = uow::execute(
        &fx.harness.registry,
        &fx.owner_ctx,
        claimed_journal_envelope(&fx, "k-semfail", "y").await,
        handler,
    )
    .await
    .unwrap_err();
    assert_eq!(err.code(), "VERSION_CONFLICT");
    assert_eq!(count_rows(&fx, "command_receipts", "WHERE 1=1").await, 0);
    // The seeded event is the only one.
    assert_eq!(count_rows(&fx, "events", "WHERE 1=1").await, 1);
}

/// A backend killed mid-UoW leaves no partial state; recovery reports the
/// truthful absence — §6.4 step 12.
#[tokio::test]
async fn killed_backend_mid_uow_leaves_nothing_and_recovery_is_truthful() {
    if skip() {
        return;
    }
    let fx = fixture("p06-kill").await.expect("fixture");
    let stream = Uuid::new_v4();

    let (pid_tx, pid_rx) = std::sync::mpsc::channel::<i32>();
    let armed = RaceGate::new(2);
    let dead = RaceGate::new(2);

    let handler = killed_uow_handler(fx.owner, stream, pid_tx, armed.clone(), dead.clone());

    let registry = fx.harness.registry.clone();
    let ctx = fx.owner_ctx.clone();
    let env = claimed_journal_envelope(&fx, "k-kill", "z").await;
    let lane = tokio::spawn(async move { uow::execute(&registry, &ctx, env, handler).await });

    // Killer lane: wait for the pid, terminate, release the parked handler.
    let admin = fx.harness.pool_conn().await;
    let pid = tokio::task::spawn_blocking(move || pid_rx.recv())
        .await
        .unwrap()
        .unwrap();
    terminate_backend(&admin, pid).await.expect("terminate");
    armed.wait().await;
    dead.wait().await;

    let result = lane.await.expect("lane joins");
    let err = result.expect_err("killed backend surfaces an error, not success");
    assert!(
        matches!(err.code(), "DEPENDENCY_UNAVAILABLE" | "OUTCOME_UNKNOWN"),
        "infra kill is truthful: {err:?}"
    );

    // Nothing partial: no events, no receipt, no effects.
    assert_eq!(count_rows(&fx, "events", "WHERE 1=1").await, 0);
    assert_eq!(count_rows(&fx, "command_receipts", "WHERE 1=1").await, 0);
    assert_eq!(count_rows(&fx, "command_effects", "WHERE 1=1").await, 0);

    // §6.4 step 12 — resolution from a fresh connection reports "nothing
    // committed" without dispatching a duplicate or fabricating a failure.
    let resolved = uow::resolve_outcome(
        &fx.harness.registry,
        &fx.owner_ctx,
        "journal.post",
        "k-kill",
    )
    .await
    .expect("resolve");
    assert!(resolved.is_none(), "uncommitted command has no outcome");
}

/// A command bound to a P05 claim records the binding and consumes it:
/// `accepted_command_id` is the derived command identity.
#[tokio::test]
async fn claim_binds_command_and_is_consumed() {
    if skip() {
        return;
    }
    let fx = fixture("p06-claim").await.expect("fixture");
    let mut env = journal_envelope(&fx, "k-claim", "c");
    let digest_str = env.payload_digest();
    let command_id = env.command_id(&fx.owner_ctx.tenant_id(), &digest_str);

    // Mint the claim bound to this exact operation + payload + book.
    let mut binding = authorization::ClaimBinding::new("journal.post", digest_str.clone());
    binding.book_id = Some(fx.book_id);
    binding.command_id = Some(command_id);
    let claim = authorization::mint_claim(&fx.harness.registry, &fx.owner_ctx, &binding)
        .await
        .expect("claim mints");
    env.claim_id = Some(claim.id);

    let stream = Uuid::new_v4();
    let Execution::Committed {
        receipt,
        effects: _,
    } = uow::execute(
        &fx.harness.registry,
        &fx.owner_ctx,
        env.clone(),
        journal_handler(fx.owner, stream, 0, Arc::new(AtomicUsize::new(0))),
    )
    .await
    .expect("claim-bound execute")
    else {
        panic!();
    };
    assert_eq!(receipt.claim_id, Some(claim.id));

    let after = authorization::get_claim(&fx.harness.registry, claim.id)
        .await
        .expect("claim read")
        .expect("claim exists");
    assert_eq!(after.state.as_str(), "ACCEPTED");
    assert_eq!(after.accepted_command_id, Some(command_id));

    // A second command id cannot consume the same claim.
    let mut env2 = journal_envelope(&fx, "k-claim-2", "c2");
    env2.claim_id = Some(claim.id);
    let err = uow::execute(
        &fx.harness.registry,
        &fx.owner_ctx,
        env2,
        journal_handler(fx.owner, Uuid::new_v4(), 0, Arc::new(AtomicUsize::new(0))),
    )
    .await
    .unwrap_err();
    assert_eq!(err.code(), "FORBIDDEN");
    assert!(err.reason().contains("claim"));
    assert_eq!(
        count_rows(&fx, "command_receipts", "WHERE 1=1").await,
        1,
        "denied command leaves no receipt"
    );
}

/// A claim minted for different bytes cannot execute this command —
/// `binding_matches` is enforced inside acceptance, not by the caller.
#[tokio::test]
async fn claim_digest_mismatch_denies_and_audits() {
    if skip() {
        return;
    }
    let fx = fixture("p06-claimneg").await.expect("fixture");
    let env = journal_envelope(&fx, "k-claimneg", "d");

    // Claim bound to a DIFFERENT digest than the envelope produces.
    let binding = authorization::ClaimBinding::new("journal.post", digest::sha256_hex("other"));
    let claim = authorization::mint_claim(&fx.harness.registry, &fx.owner_ctx, &binding)
        .await
        .expect("claim mints");

    let mut env = env;
    env.claim_id = Some(claim.id);
    let err = uow::execute(
        &fx.harness.registry,
        &fx.owner_ctx,
        env,
        journal_handler(fx.owner, Uuid::new_v4(), 0, Arc::new(AtomicUsize::new(0))),
    )
    .await
    .unwrap_err();
    assert_eq!(err.code(), "FORBIDDEN");
    assert_eq!(err.reason(), "claim_binding_mismatch");

    // Denial audited independently; no receipt; claim still ISSUED.
    assert_eq!(count_rows(&fx, "command_receipts", "WHERE 1=1").await, 0);
    let pool = fx.harness.pool_conn().await;
    let row = pool
        .query_one(Statement::from_string(
            sea_orm::DbBackend::Postgres,
            format!(
                "SELECT phase, outcome::text AS outcome, claim_id::text AS cid, error_reason \
                 FROM {}",
                fx.tenant.table("command_audit_events")
            ),
        ))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(row.try_get::<String>("", "phase").unwrap(), "AUTHZ");
    assert_eq!(row.try_get::<String>("", "outcome").unwrap(), "DENIED");
    assert_eq!(
        row.try_get::<String>("", "cid").unwrap(),
        claim.id.to_string()
    );
    let after = authorization::get_claim(&fx.harness.registry, claim.id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(after.state.as_str(), "ISSUED");
}

/// A recorded semantic denial is a terminal receipt — replayed byte-stable
/// and never re-executed.
#[tokio::test]
async fn recorded_denial_is_terminal_and_replays() {
    if skip() {
        return;
    }
    let fx = fixture("p06-denied").await.expect("fixture");
    let calls = Arc::new(AtomicUsize::new(0));
    let handler = recorded_handler(
        OutcomeKind::Denied,
        "APPROVAL_REQUIRED",
        "missing_quorum",
        serde_json::json!({"rejected": true}),
        calls.clone(),
    );

    let first = uow::execute(
        &fx.harness.registry,
        &fx.owner_ctx,
        claimed_journal_envelope(&fx, "k-denied", "e").await,
        handler,
    )
    .await
    .expect("denial is an outcome, not an error");
    let Execution::Committed { receipt, .. } = first else {
        panic!();
    };
    assert_eq!(receipt.state.as_str(), "DENIED");
    assert_eq!(receipt.error_code.as_deref(), Some("APPROVAL_REQUIRED"));
    assert_eq!(receipt.error_reason.as_deref(), Some("missing_quorum"));

    // Replay returns the same denial; handler never re-runs.
    let handler2 = recorded_handler(
        OutcomeKind::Succeeded,
        "",
        "",
        serde_json::Value::Null,
        calls.clone(),
    );
    let second = uow::execute(
        &fx.harness.registry,
        &fx.owner_ctx,
        claimed_journal_envelope(&fx, "k-denied", "e").await,
        handler2,
    )
    .await
    .expect("replay");
    let Execution::Replay { receipt: r2, .. } = second else {
        panic!("recorded denial replays");
    };
    assert_eq!(r2.state.as_str(), "DENIED");
    assert_eq!(r2.error_code.as_deref(), Some("APPROVAL_REQUIRED"));
    assert_eq!(calls.load(Ordering::SeqCst), 1);
}

/// Posting-scope commands take the period `FOR SHARE` guards inside the
/// UoW — provably, by queueing behind a `FOR UPDATE` holder.
#[tokio::test]
async fn posting_scope_takes_period_guards_in_lock_order() {
    if skip() {
        return;
    }
    let fx = fixture("p06-guard").await.expect("fixture");

    // Fiscal year + OPEN period covering 2026-04-01 under the real P04 path.
    let ht = fx.harness.begin_tx(&fx.tenant).await;
    let year = context::create_fiscal_year(
        &ht.tx,
        &context::NewFiscalYear {
            book_id: fx.book_id,
            code: "FY26".into(),
            start_date: context::AccountingDate::parse("2026-04-01").unwrap(),
            end_date: context::AccountingDate::parse("2027-04-01").unwrap(),
        },
    )
    .await
    .expect("fiscal year");
    let period = context::create_fiscal_period(
        &ht.tx,
        &context::NewFiscalPeriod {
            fiscal_year_id: year.id,
            book_id: fx.book_id,
            seq: 1,
            name: "FY26-P1".into(),
            start_date: context::AccountingDate::parse("2026-04-01").unwrap(),
            end_date: context::AccountingDate::parse("2027-04-01").unwrap(),
        },
    )
    .await
    .expect("fiscal period");
    ht.commit().await.unwrap();

    // Lane A holds the period row FOR UPDATE — the kernel's FOR SHARE
    // must queue behind it.
    let holder = fx.harness.begin_tx(&fx.tenant).await;
    holder
        .tx
        .execute(Statement::from_sql_and_values(
            sea_orm::DbBackend::Postgres,
            "SELECT id FROM fiscal_periods WHERE id = $1::uuid FOR UPDATE",
            [period.id.to_string().into()],
        ))
        .await
        .expect("holder locks period");

    let registry = fx.harness.registry.clone();
    let ctx = fx.owner_ctx.clone();
    let mut env = claimed_journal_envelope(&fx, "k-guard", "g").await;
    env.posting = Some(PostingScope {
        accounting_date: context::AccountingDate::parse("2026-06-01").unwrap(),
        book_ids: vec![fx.book_id],
    });
    let lane = tokio::spawn(async move {
        uow::execute(
            &registry,
            &ctx,
            env,
            journal_handler(
                ctx.principal().id(),
                Uuid::new_v4(),
                0,
                Arc::new(AtomicUsize::new(0)),
            ),
        )
        .await
    });

    // Prove the executor is parked on the period row's lock before the
    // holder releases — structural proof, no sleep.
    let admin = fx.harness.pool_conn().await;
    let mut waited = false;
    for _ in 0..500 {
        let row = admin
            .query_one(Statement::from_string(
                sea_orm::DbBackend::Postgres,
                "SELECT COUNT(*)::bigint AS n FROM pg_stat_activity \
                 WHERE wait_event_type='Lock' AND state='active' \
                 AND datname=current_database() \
                 AND query LIKE '%fiscal_periods%'"
                    .to_string(),
            ))
            .await
            .unwrap()
            .unwrap();
        if row.try_get::<i64>("", "n").unwrap() > 0 {
            waited = true;
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert!(waited, "executor visibly waits on the period lock");
    holder.commit().await.unwrap();

    let out = lane.await.expect("lane joins").expect("guard released");
    let Execution::Committed { receipt, .. } = out else {
        panic!();
    };
    assert_eq!(receipt.state.as_str(), "SUCCEEDED");
}

/// Fresh-connection resolution returns the recorded outcome by
/// (operation, key) and by command id — without re-executing.
#[tokio::test]
async fn recovery_resolves_by_stable_identities() {
    if skip() {
        return;
    }
    let fx = fixture("p06-recover").await.expect("fixture");
    let env = claimed_journal_envelope(&fx, "k-recover", "r").await;
    let stream = Uuid::new_v4();
    let Execution::Committed { receipt, effects } = uow::execute(
        &fx.harness.registry,
        &fx.owner_ctx,
        env,
        journal_handler(fx.owner, stream, 0, Arc::new(AtomicUsize::new(0))),
    )
    .await
    .expect("commit") else {
        panic!();
    };

    let resolved = uow::resolve_outcome(
        &fx.harness.registry,
        &fx.owner_ctx,
        "journal.post",
        "k-recover",
    )
    .await
    .expect("resolve")
    .expect("receipt exists");
    assert_eq!(resolved.receipt.command_id, receipt.command_id);
    assert_eq!(resolved.receipt.state.as_str(), "SUCCEEDED");
    assert_eq!(resolved.effects.len(), 1);
    assert_eq!(resolved.effects[0].effect_id, effects[0].effect_id);

    let by_id = uow::resolve_by_command_id(&fx.harness.registry, &fx.owner_ctx, receipt.command_id)
        .await
        .expect("by id")
        .expect("exists");
    assert_eq!(by_id.receipt.command_id, receipt.command_id);

    // A key that never ran resolves as truthful absence.
    let absent = uow::resolve_outcome(
        &fx.harness.registry,
        &fx.owner_ctx,
        "journal.post",
        "k-never-ran",
    )
    .await
    .expect("resolve absent");
    assert!(absent.is_none());
}

/// Effect identities recompute from (command_id, effect_key) alone — the
/// recovery path reproduces them without reading generated rows.
#[tokio::test]
async fn effect_identities_are_deterministic_and_recomputable() {
    if skip() {
        return;
    }
    let fx = fixture("p06-eff").await.expect("fixture");
    let env = claimed_journal_envelope(&fx, "k-eff", "f").await;
    let digest_str = env.payload_digest();
    let command_id = env.command_id(&fx.owner_ctx.tenant_id(), &digest_str);
    let expected = digest::effect_identity(&command_id, "ledger-event:0");

    let Execution::Committed { receipt, effects } = uow::execute(
        &fx.harness.registry,
        &fx.owner_ctx,
        env.clone(),
        journal_handler(fx.owner, Uuid::new_v4(), 0, Arc::new(AtomicUsize::new(0))),
    )
    .await
    .expect("commit") else {
        panic!();
    };
    assert_eq!(effects[0].effect_id, expected);
    assert_eq!(receipt.command_id, command_id);

    // Recomputed ids match what the ledger stored as execution_id.
    let pool = fx.harness.pool_conn().await;
    let row = pool
        .query_one(Statement::from_string(
            sea_orm::DbBackend::Postgres,
            format!(
                "SELECT metadata->>'execution_id' AS eid FROM {}",
                fx.tenant.table("events")
            ),
        ))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        row.try_get::<String>("", "eid").unwrap(),
        expected.to_string(),
        "effect identity doubles as the ledger dedupe key"
    );
}

/// Envelope scope/bound validation rejects before any transaction opens.
#[tokio::test]
async fn envelope_scope_violations_reject_before_any_write() {
    if skip() {
        return;
    }
    let fx = fixture("p06-env").await.expect("fixture");

    // Entity mismatch — the envelope cannot smuggle another entity's scope.
    let mut bad = claimed_journal_envelope(&fx, "k-env1", "v").await;
    bad.entity_id = Uuid::new_v4();
    let err = uow::execute(&fx.harness.registry, &fx.owner_ctx, bad, noop_handler())
        .await
        .unwrap_err();
    assert_eq!(err.code(), "FORBIDDEN");
    assert_eq!(err.reason(), "entity_scope_mismatch");

    // Book mismatch against the context's bound book.
    let mut bad = claimed_journal_envelope(&fx, "k-env2", "v").await;
    bad.book_id = Some(Uuid::new_v4());
    let err = uow::execute(&fx.harness.registry, &fx.owner_ctx, bad, noop_handler())
        .await
        .unwrap_err();
    assert_eq!(err.code(), "FORBIDDEN");
    assert_eq!(err.reason(), "book_scope_mismatch");

    // Missing idempotency key — money-affecting commands require it (§17.3).
    let bad = journal_envelope(&fx, "", "v");
    let err = uow::execute(&fx.harness.registry, &fx.owner_ctx, bad, noop_handler())
        .await
        .unwrap_err();
    assert_eq!(err.code(), "FORBIDDEN");
    assert_eq!(err.reason(), "idempotency_key_bounds");

    // Rejected commands write no receipt but DO leave an AUTHZ-denial audit
    // row each — the audit surface covers rejected attempts.
    assert_eq!(count_rows(&fx, "command_receipts", "WHERE 1=1").await, 0);
    assert_eq!(
        count_rows(&fx, "command_audit_events", "WHERE 1=1").await,
        3
    );
}

/// A same-key loser whose racing winner rolled back becomes the new owner
/// and commits — the FOR UPDATE wait resolves honestly.
#[tokio::test]
async fn loser_reclaims_after_winner_rollback() {
    if skip() {
        return;
    }
    let fx = fixture("p06-reclaim").await.expect("fixture");
    let gate = RaceGate::new(2);

    // Lane A: deterministic failure after the receipt claim.
    let registry_a = fx.harness.registry.clone();
    let ctx_a = fx.owner_ctx.clone();
    let gate_a = gate.clone();
    let fail_lane = tokio::spawn(async move {
        gate_a.wait().await;
        let owner = ctx_a.principal().id();
        uow::execute(
            &registry_a,
            &ctx_a,
            claimed_journal_envelope_fix(&registry_a, &ctx_a).await,
            reclaim_fail_handler(owner),
        )
        .await
    });

    // Lane B: same key, successful handler — becomes owner if A rolls back.
    let registry_b = fx.harness.registry.clone();
    let ctx_b = fx.owner_ctx.clone();
    let gate_b = gate.clone();
    let fx_entity = fx.entity_id;
    let fx_book = fx.book_id;
    let ok_lane = tokio::spawn(async move {
        gate_b.wait().await;
        let mut env = CommandEnvelope {
            command_type: "journal.post".into(),
            contract_version: 1,
            idempotency_key: "k-reclaim".into(),
            entity_id: fx_entity,
            book_id: Some(fx_book),
            target: None,
            payload: serde_json::json!({"note": "recovery race"}),
            source_refs: vec![],
            correlation_id: None,
            causation_id: None,
            approval_id: None,
            policy_revision: None,
            claim_id: None,
            posting: None,
        };
        // LM-PAR-02: mint the claim bound to this exact payload digest.
        let digest = env.payload_digest();
        let mut binding = authorization::ClaimBinding::new("journal.post", digest.clone());
        binding.book_id = Some(fx_book);
        binding.command_id = Some(env.command_id(&ctx_b.tenant_id(), &digest));
        env.claim_id = Some(
            authorization::mint_claim(&registry_b, &ctx_b, &binding)
                .await
                .expect("claim mints")
                .id,
        );
        uow::execute(
            &registry_b,
            &ctx_b,
            env,
            journal_handler(
                ctx_b.principal().id(),
                Uuid::new_v4(),
                0,
                Arc::new(AtomicUsize::new(0)),
            ),
        )
        .await
    });

    let a_result = fail_lane.await.expect("lane a joins");
    let b_result = ok_lane.await.expect("lane b joins");

    // Exactly one of the following holds: A lost the race (B committed and
    // A replayed) — impossible since A errors after claim; or A won and
    // rolled back so B claimed fresh. Either way: exactly ONE receipt and
    // it belongs to a committed command.
    let _ = a_result; // A may Committed-rollback→Err or replay-B
    let receipts = count_rows(&fx, "command_receipts", "WHERE 1=1").await;
    assert_eq!(receipts, 1);
    let b = b_result.expect("b resolves");
    let receipt = match b {
        Execution::Committed { receipt, .. } | Execution::Replay { receipt, .. } => receipt,
    };
    assert_eq!(receipt.idempotency_key, "k-reclaim");
    assert_eq!(receipt.state.as_str(), "SUCCEEDED");
}

/// Claimed variant of `journal_envelope_fix` — LM-PAR-02.
async fn claimed_journal_envelope_fix(
    registry: &core_lib::db::DbRegistry,
    ctx: &authorization::ResolvedExecutionContext,
) -> CommandEnvelope {
    let env = journal_envelope_fix(ctx);
    let digest = env.payload_digest();
    let mut binding = authorization::ClaimBinding::new("journal.post", digest.clone());
    binding.book_id = ctx.book_id();
    binding.command_id = Some(env.command_id(&ctx.tenant_id(), &digest));
    let claim = authorization::mint_claim(registry, ctx, &binding)
        .await
        .expect("claim mints");
    CommandEnvelope {
        claim_id: Some(claim.id),
        ..env
    }
}

fn journal_envelope_fix(ctx: &authorization::ResolvedExecutionContext) -> CommandEnvelope {
    CommandEnvelope {
        command_type: "journal.post".into(),
        contract_version: 1,
        idempotency_key: "k-reclaim".into(),
        entity_id: ctx.entity_id(),
        book_id: ctx.book_id(),
        target: None,
        payload: serde_json::json!({"note": "recovery race"}),
        source_refs: vec![],
        correlation_id: None,
        causation_id: None,
        approval_id: None,
        policy_revision: None,
        claim_id: None,
        posting: None,
    }
}

/// Silo tenants execute through the DSN route with identical semantics.
#[tokio::test]
async fn silo_tenant_executes_identically() {
    if skip() {
        return;
    }
    let Some(harness) = FinanceHarness::boot("p06-silo").await else {
        return;
    };
    let tenant = harness.silo_tenant("silo").await;

    harness
        .registry
        .catalog
        .execute_unprepared(authorization::ddl::CATALOG_DDL)
        .await
        .expect("catalog ddl");

    let owner = Uuid::new_v4();
    catalog_insert_user(&harness, owner).await;
    catalog_assign(
        &harness,
        owner,
        tenant.tenant_id,
        "COMPANY_OWNER",
        &scopes_sql(OWNER_SCOPES),
    )
    .await;
    let mapped = identity::map_existing_tenant(&harness.registry, tenant.tenant_id)
        .await
        .expect("map silo tenant");

    let conn = harness
        .registry
        .silo(tenant.dsn.as_deref().unwrap())
        .await
        .expect("silo conn");
    let tx = conn.begin().await.unwrap();
    // seed_mapped_profile only writes pool-side — the silo's entity profile
    // is provisioned directly here (idempotent on entity_id).
    tx.execute_unprepared(identity::ddl::TENANT_DDL)
        .await
        .expect("identity ddl on silo");
    context::create_entity_profile(
        &tx,
        &context::NewEntityProfile {
            entity_id: mapped.entity_id,
            display_name: "Silo tenant".into(),
            legal_name: "Silo tenant".into(),
            functional_currency: None,
            accounting_timezone: None,
            profile_kind: None,
            profile_version: None,
            country_pack_version: None,
            // `create_entity_profile` defaults a missing state to 'ACTIVE'
            // — the LM-PAR-01 fence would then reject this test's legacy
            // direct-commit path by design. The silo proof exercises the
            // pre-activation kernel path, so pin the pre-activation state.
            migration_state: Some("MAPPED".into()),
        },
    )
    .await
    .expect("silo entity profile");
    let book = context::provision_primary_book(&tx, mapped.entity_id, "GL", "General ledger")
        .await
        .expect("silo book");
    tx.execute_unprepared(ddl::TENANT_DDL)
        .await
        .expect("kernel ddl on public");
    tx.commit().await.unwrap();

    // map_existing_tenant maps pool-only — the silo entity lands PROVISIONING;
    // the profile is seeded (above), so activate the directory row directly.
    harness
        .registry
        .catalog
        .execute_unprepared(&format!(
            "UPDATE global_catalog.legal_entity_directory SET status='ACTIVE' \
             WHERE entity_id='{}'",
            mapped.entity_id
        ))
        .await
        .expect("activate silo entity");

    let ctx = authorization::resolve_rest(
        &harness.registry,
        &tenant.ctx(&owner.to_string()),
        &authorization::RequestSelection {
            entity_id: Some(mapped.entity_id),
            book_id: Some(book.id),
            correlation_id: None,
            causation_id: None,
        },
    )
    .await
    .expect("silo ctx");

    let mut env = CommandEnvelope {
        command_type: "journal.post".into(),
        contract_version: 1,
        idempotency_key: "k-silo".into(),
        entity_id: mapped.entity_id,
        book_id: Some(book.id),
        target: None,
        payload: serde_json::json!({"note": "silo"}),
        source_refs: vec![],
        correlation_id: None,
        causation_id: None,
        approval_id: None,
        policy_revision: None,
        claim_id: None,
        posting: None,
    };
    // LM-PAR-02: mint the claim bound to this exact payload digest.
    let digest = env.payload_digest();
    let mut binding = authorization::ClaimBinding::new("journal.post", digest.clone());
    binding.book_id = Some(book.id);
    binding.command_id = Some(env.command_id(&ctx.tenant_id(), &digest));
    env.claim_id = Some(
        authorization::mint_claim(&harness.registry, &ctx, &binding)
            .await
            .expect("claim mints")
            .id,
    );
    let out = uow::execute(
        &harness.registry,
        &ctx,
        env,
        journal_handler(owner, Uuid::new_v4(), 0, Arc::new(AtomicUsize::new(0))),
    )
    .await
    .expect("silo execute");
    let Execution::Committed { receipt, .. } = out else {
        panic!("silo command commits");
    };
    assert_eq!(receipt.state.as_str(), "SUCCEEDED");
}
