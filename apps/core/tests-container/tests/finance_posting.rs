//! P07 real-Postgres proofs for the posting kernel (handoff §5.4, §6.6,
//! §18; contracts/v1/{command-envelope,lock-order-and-transactions,
//! precision-and-rounding,error-vocabulary}.md): book-aware posting through
//! the period gate, the `ledger::command::commit` bridge inside the UoW,
//! deterministic journal/effect identities, the transactional book head,
//! rollback atomicity, and legacy-path projection parity.
//!
//! Same `#[path]`-include technique as `finance_commands.rs`: the kernel's
//! leaf files resolve `crate::` references through the shims below so the
//! bytes under test are identical to the post-wiring build. The posting
//! files sit under a `posting` namespace (their `super::` sibling refs
//! resolve inside it); the command-kernel files stay top-level, and the
//! `finance::commands` shim re-exports them so `crate::finance::commands::*`
//! paths inside the posting module resolve identically.
//!
//! No sleeps: races use `RaceGate` + `pg_stat_activity` lock-waiter polls.

mod common;
mod finance_harness;

use std::future::Future;
use std::pin::Pin;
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
mod render {
    pub use core_lib::render::*;
}
mod finance {
    pub mod context {
        pub use core_lib::finance::context::*;
    }
    pub mod authorization {
        pub use core_lib::finance::authorization::*;
    }
    pub mod clock {
        pub use core_lib::finance::clock::*;
    }
    pub mod copilot {
        pub use core_lib::finance::copilot::act_gate;
    }
    // The `crate::finance::commands::*` surface the posting module actually
    // paths through — module paths plus the flattened `SourceRef` re-export.
    pub mod commands {
        pub use crate::envelope::SourceRef;
        pub use crate::{digest, envelope, error, principal, types, uow};
    }
}

#[allow(dead_code)]
#[path = "../../src/finance/commands/audit.rs"]
pub mod audit;
#[allow(dead_code)]
#[path = "../../src/finance/commands/authority.rs"]
pub mod authority;
#[allow(dead_code)]
#[path = "../../src/finance/commands/ddl.rs"]
pub mod ddl;
#[allow(dead_code)]
#[path = "../../src/finance/commands/digest.rs"]
pub mod digest;
#[allow(dead_code)]
#[path = "../../src/finance/commands/effects.rs"]
pub mod effects;
#[allow(dead_code)]
#[path = "../../src/finance/commands/envelope.rs"]
pub mod envelope;
#[allow(dead_code)]
#[path = "../../src/finance/commands/error.rs"]
pub mod error;
#[allow(dead_code)]
#[path = "../../src/finance/commands/principal.rs"]
pub mod principal;
#[allow(dead_code)]
#[path = "../../src/finance/commands/receipts.rs"]
pub mod receipts;
#[allow(dead_code)]
#[path = "../../src/finance/commands/types.rs"]
pub mod types;
#[allow(dead_code)]
#[path = "../../src/finance/commands/uow.rs"]
pub mod uow;

// The posting module compiles through its own mod.rs — identical bytes to
// the post-wiring build (`super::` refs inside it resolve exactly as they do
// under `finance::posting`).
#[allow(dead_code)]
#[path = "../../src/finance/posting/mod.rs"]
pub mod posting;

use envelope::{CommandEnvelope, PostingScope};
use error::CommandError;
use sea_orm::{ConnectionTrait, DatabaseTransaction, Statement, TransactionTrait};
use uow::Execution;
use uuid::Uuid;

use core_lib::finance::{authorization, context, identity};
use core_lib::workspaces::OWNER_SCOPES;
use finance_harness::barriers::RaceGate;
use finance_harness::fixtures::{FinanceHarness, TenantFixture};
use posting::plan::{JournalPosting, PostingLine};

fn skip() -> bool {
    common::docker_tests_disabled()
}

const POST_DATE: &str = "2026-06-15";

/// The UoW handler type (the alias clippy's `type_complexity` gate wants).
type HandlerFut<'c> =
    Pin<Box<dyn Future<Output = Result<types::HandlerOutcome, CommandError>> + Send + 'c>>;
type Handler =
    dyn for<'c> FnOnce(&'c DatabaseTransaction, uow::Invocation) -> HandlerFut<'c> + Send;

fn bridge_handler() -> Box<Handler> {
    Box::new(|tx, inv| Box::pin(posting::bridge::run(tx, inv)))
}

// ---------------------------------------------------------------------------
// fixture
// ---------------------------------------------------------------------------

struct Fx<'a> {
    harness: &'a FinanceHarness,
    tenant: TenantFixture,
    owner: Uuid,
    entity_id: Uuid,
    book_id: Uuid,
    period_id: Uuid,
    owner_ctx: authorization::ResolvedExecutionContext,
}

/// Pool tenant + P05 catalog DDL + owner user/membership + mapped entity +
/// primary book + kernel DDL + posting DDL + an OPEN fiscal period covering
/// `POST_DATE` + a seeded chart of accounts (incl. an inactive account).
async fn fixture<'a>(harness: &'a FinanceHarness, label: &str) -> Fx<'a> {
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
    catalog_insert_user(harness, owner).await;
    catalog_assign(
        harness,
        owner,
        tenant.tenant_id,
        "COMPANY_OWNER",
        &scopes_sql(OWNER_SCOPES),
    )
    .await;

    let mapped = identity::map_existing_tenant(&harness.registry, tenant.tenant_id)
        .await
        .expect("map tenant");

    // Book provisioning + both DDL sets + calendar + account seeds share
    // one schema-scoped tx.
    let ht = harness.begin_tx(&tenant).await;
    let book = context::provision_primary_book(&ht.tx, mapped.entity_id, "GL", "General ledger")
        .await
        .expect("primary book");
    ht.exec(ddl::TENANT_DDL).await.expect("kernel ddl applies");
    ht.exec(posting::ddl::TENANT_DDL)
        .await
        .expect("posting ddl applies");

    let year = context::create_fiscal_year(
        &ht.tx,
        &context::NewFiscalYear {
            book_id: book.id,
            code: "FY26".into(),
            start_date: context::AccountingDate::parse("2026-01-01").unwrap(),
            end_date: context::AccountingDate::parse("2027-01-01").unwrap(),
        },
    )
    .await
    .expect("fiscal year");
    let period = context::create_fiscal_period(
        &ht.tx,
        &context::NewFiscalPeriod {
            fiscal_year_id: year.id,
            book_id: book.id,
            seq: 1,
            name: "2026-06".into(),
            start_date: context::AccountingDate::parse("2026-06-01").unwrap(),
            end_date: context::AccountingDate::parse("2026-07-01").unwrap(),
        },
    )
    .await
    .expect("fiscal period");

    ht.exec(
        "INSERT INTO chart_of_accounts \
         (account_number, account_name, account_type, current_balance, is_active) \
         VALUES \
         ('1000','Cash','ASSET',0,true), \
         ('2000','Accounts receivable','ASSET',0,true), \
         ('4000','Revenue','REVENUE',0,true), \
         ('9000','Deactivated expense','EXPENSE',0,false)",
    )
    .await
    .expect("chart seed");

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

    Fx {
        harness,
        tenant,
        owner,
        entity_id: mapped.entity_id,
        book_id: book.id,
        period_id: period.id,
        owner_ctx,
    }
}

async fn catalog_insert_user(h: &FinanceHarness, user: Uuid) {
    h.registry
        .catalog
        .execute_unprepared(&format!(
            "INSERT INTO global_catalog.users (id,email,password_hash,first_name,last_name) \
             VALUES ('{user}','{user}@posting.test','!external-auth','','') \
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

// ---------------------------------------------------------------------------
// helpers
// ---------------------------------------------------------------------------

/// Count rows in a fixture table.
async fn count_rows(fx: &Fx<'_>, table: &str, extra_where: &str) -> i64 {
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

/// The standard two-line balanced posting (100 → 4000 revenue).
fn standard_input(fx: &Fx<'_>, key: &str) -> JournalPosting {
    JournalPosting {
        idempotency_key: key.into(),
        book_id: Some(fx.book_id),
        accounting_date: context::AccountingDate::parse(POST_DATE).unwrap(),
        description: "P07 proof posting".into(),
        lines: vec![
            PostingLine {
                account_number: "1000".into(),
                debit: "100.0000".into(),
                credit: "0.0000".into(),
                currency: None,
                dimension_set_id: None,
                tax: None,
            },
            PostingLine {
                account_number: "4000".into(),
                debit: "0.0000".into(),
                credit: "100.0000".into(),
                currency: None,
                dimension_set_id: None,
                tax: None,
            },
        ],
        source_refs: vec![],
        correlation_id: Some(format!("corr-{key}")),
        causation_id: None,
        claim_id: None,
    }
}

async fn post(fx: &Fx<'_>, input: JournalPosting) -> Result<uow::Execution, CommandError> {
    let mut input = input;
    // LM-PAR-02: `journal.post` is claim-required — mint the binding the
    // envelope will carry, then attach the claim to the input.
    let binding = input.claim_binding(&fx.owner_ctx, input.book_id.unwrap_or(fx.book_id));
    input.claim_id = Some(
        authorization::mint_claim(&fx.harness.registry, &fx.owner_ctx, &binding)
            .await
            .expect("claim mints")
            .id,
    );
    posting::service::post_journal(&fx.harness.registry, &fx.owner_ctx, input).await
}

/// The command identity the kernel derives for this input — the envelope
/// `post_journal` builds is deterministic, so replicate it here.
fn expected_command_id(fx: &Fx<'_>, input: &JournalPosting) -> Uuid {
    let env = posting_envelope(fx, input);
    let d = env.payload_digest();
    env.command_id(&fx.tenant.tenant_id, &d)
}

/// The envelope `post_journal` builds — for identity derivation and the
/// crafted-envelope tests.
fn posting_envelope(fx: &Fx<'_>, input: &JournalPosting) -> CommandEnvelope {
    let book_id = input.book_id.unwrap_or(fx.book_id);
    CommandEnvelope {
        command_type: posting::service::JOURNAL_POST.into(),
        contract_version: 1,
        idempotency_key: input.idempotency_key.clone(),
        entity_id: fx.entity_id,
        book_id: input.book_id,
        target: None,
        payload: input.to_payload(book_id),
        source_refs: input.source_refs.clone(),
        correlation_id: input.correlation_id.clone(),
        causation_id: input.causation_id.clone(),
        approval_id: None,
        policy_revision: None,
        claim_id: input.claim_id,
        posting: Some(PostingScope {
            accounting_date: input.accounting_date,
            book_ids: vec![book_id],
        }),
    }
}

/// A normalized (account_number, debit, credit, description) projection
/// row set — the cross-path parity surface.
async fn normalized_rows(fx: &Fx<'_>, sql_fragment: &str) -> Vec<String> {
    let pool = fx.harness.pool_conn().await;
    let sql = sql_fragment
        .replace("{ple}", &fx.tenant.table("projected_ledger_entries"))
        .replace("{coa}", &fx.tenant.table("chart_of_accounts"))
        .replace("{tax}", &fx.tenant.table("tax_postings"))
        .replace("{bjl}", &fx.tenant.table("book_journal_lines"))
        .replace("{bj}", &fx.tenant.table("book_journals"))
        .replace("{events}", &fx.tenant.table("events"));
    let rows = pool
        .query_all(Statement::from_string(sea_orm::DbBackend::Postgres, sql))
        .await
        .expect("normalized rows");
    rows.iter()
        .map(|r| r.try_get::<String>("", "row_repr").unwrap())
        .collect()
}

/// Bounded pg_stat_activity lock-waiter observation — the P06 pattern.
async fn wait_for_lock_waiter(fx: &Fx<'_>, needle: &str) -> bool {
    let admin = fx.harness.pool_conn().await;
    for _ in 0..500 {
        let row = admin
            .query_one(Statement::from_string(
                sea_orm::DbBackend::Postgres,
                format!(
                    "SELECT COUNT(*)::bigint AS n FROM pg_stat_activity \
                     WHERE wait_event_type='Lock' AND state='active' \
                     AND datname=current_database() AND query LIKE '%{needle}%'"
                ),
            ))
            .await
            .unwrap()
            .unwrap();
        if row.try_get::<i64>("", "n").unwrap() > 0 {
            return true;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    false
}

// ---------------------------------------------------------------------------
// tests
// ---------------------------------------------------------------------------

/// Happy path: a balanced posting commits the ledger event AND the
/// canonical book projection atomically (HC03: the legacy projection
/// tables are NOT written on the canonical lane), names its rows through
/// the effect identities, advances the book head, and stamps
/// first_posted_at.
#[tokio::test]
async fn post_journal_commits_event_and_book_projections() {
    if skip() {
        return;
    }
    let harness = FinanceHarness::boot("p07-happy").await.expect("docker");
    let fx = fixture(&harness, "p07-happy").await;

    let input = standard_input(&fx, "k-happy");
    let command_id = expected_command_id(&fx, &input);
    let journal_id = posting::service::journal_identity(&command_id);
    let event_effect_id = digest::effect_identity(&command_id, "ledger-event:0");

    let Execution::Committed { receipt, effects } = post(&fx, input).await.expect("post") else {
        panic!("expected committed execution");
    };

    assert_eq!(receipt.state.as_str(), "SUCCEEDED");
    assert_eq!(receipt.command_id, command_id);
    let result = receipt.result.clone().unwrap();
    assert_eq!(
        result["journal_id"].as_str().unwrap(),
        journal_id.to_string()
    );
    assert_eq!(result["journal_number"].as_i64().unwrap(), 1);
    assert_eq!(result["committed_version"].as_i64().unwrap(), 1);

    // Effect identities name the produced rows.
    assert_eq!(effects.len(), 2);
    assert_eq!(effects[0].effect_id, event_effect_id);
    assert_eq!(effects[0].effect_kind, "LEDGER_EVENT");
    assert_eq!(effects[1].effect_kind, "BOOK_JOURNAL");
    assert_eq!(effects[1].effect_id, journal_id);
    let event_id = Uuid::parse_str(effects[0].result_ref.as_deref().unwrap()).unwrap();

    // Business ids record the journal entry id + book number (recorded on
    // the receipt row — no extra read needed).
    let pool = fx.harness.pool_conn().await;
    let biz = &receipt.business_ids;
    assert_eq!(biz[0]["id"].as_str().unwrap(), journal_id.to_string());
    assert_eq!(biz[0]["kind"].as_str().unwrap(), "journal");
    assert_eq!(biz[1]["id"].as_str().unwrap(), "1");
    assert_eq!(biz[1]["kind"].as_str().unwrap(), "journal_number");

    // Row counts — one event, one book journal + 2 lines + head row.
    // HC03: the canonical lane never writes the legacy projection tables.
    assert_eq!(count_rows(&fx, "events", "").await, 1);
    assert_eq!(count_rows(&fx, "projected_ledger_entries", "").await, 0);
    assert_eq!(count_rows(&fx, "book_journals", "").await, 1);
    assert_eq!(count_rows(&fx, "book_journal_lines", "").await, 2);
    assert_eq!(count_rows(&fx, "book_heads", "").await, 1);
    assert_eq!(count_rows(&fx, "command_receipts", "").await, 1);
    assert_eq!(count_rows(&fx, "command_effects", "").await, 2);

    // The journal header carries its gate + lineage.
    let j = {
        let ht = fx.harness.begin_tx(&fx.tenant).await;
        let j = posting::rows::get_journal(&ht.tx, journal_id)
            .await
            .expect("journal read")
            .expect("journal exists");
        ht.rollback().await.unwrap();
        j
    };
    assert_eq!(j.fiscal_period_id, fx.period_id);
    assert_eq!(j.head_seq, 1);
    assert_eq!(j.source_event_id, event_id);
    assert_eq!(j.command_id, command_id);

    // Book-aware lines carry ordinals, both currency legs, lineage.
    let lines = {
        let ht = fx.harness.begin_tx(&fx.tenant).await;
        let l = posting::rows::journal_lines(&ht.tx, journal_id)
            .await
            .expect("lines read");
        ht.rollback().await.unwrap();
        l
    };
    assert_eq!(lines.len(), 2);
    assert_eq!(lines[0].ordinal, 0);
    assert_eq!(lines[0].account_number, "1000");
    assert_eq!(lines[0].debit_amount, "100.0000");
    assert_eq!(lines[0].functional_currency, "USD");
    assert_eq!(lines[0].source_event_id, event_id);
    assert_eq!(lines[1].credit_amount, "100.0000");

    // book_heads watermark advanced to 1 naming this journal.
    let head_row = pool
        .query_one(Statement::from_string(
            sea_orm::DbBackend::Postgres,
            format!(
                "SELECT head::text AS h, last_journal_id::text AS j FROM {}",
                fx.tenant.table("book_heads")
            ),
        ))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(head_row.try_get::<String>("", "h").unwrap(), "1");
    assert_eq!(
        head_row.try_get::<String>("", "j").unwrap(),
        journal_id.to_string()
    );

    // HC03: the canonical balance is the book-line sum; the legacy cache
    // column stays at its seed value (never written on this lane).
    let bal = pool
        .query_one(Statement::from_string(
            sea_orm::DbBackend::Postgres,
            format!(
                "SELECT current_balance::text AS b FROM {} WHERE account_number='1000'",
                fx.tenant.table("chart_of_accounts")
            ),
        ))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(bal.try_get::<String>("", "b").unwrap(), "0.0000");
    let sum = pool
        .query_one(Statement::from_string(
            sea_orm::DbBackend::Postgres,
            format!(
                "SELECT (SUM(debit_amount) - SUM(credit_amount))::text AS n \
                 FROM {} WHERE account_number='1000'",
                fx.tenant.table("book_journal_lines")
            ),
        ))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(sum.try_get::<String>("", "n").unwrap(), "100.0000");

    // first_posted_at engaged.
    let stamped = pool
        .query_one(Statement::from_string(
            sea_orm::DbBackend::Postgres,
            format!(
                "SELECT first_posted_at IS NOT NULL AS s FROM {}",
                fx.tenant.table("legal_entity_profile")
            ),
        ))
        .await
        .unwrap()
        .unwrap();
    assert!(stamped.try_get::<bool>("", "s").unwrap());
}

/// Period gate: SOFT_CLOSED / CLOSED / missing coverage all reject with
/// PERIOD_CLOSED *before any write* — the receipt claim rolls back too.
#[tokio::test]
async fn period_gate_rejects_before_any_write() {
    if skip() {
        return;
    }
    let harness = FinanceHarness::boot("p07-gate").await.expect("docker");
    let fx = fixture(&harness, "p07-gate").await;

    // SOFT_CLOSED first (real transition path).
    let ht = fx.harness.begin_tx(&fx.tenant).await;
    context::transition_period(
        &ht.tx,
        fx.period_id,
        context::PeriodState::SoftClosed,
        None,
        1,
    )
    .await
    .expect("soft close");
    ht.commit().await.unwrap();

    let err = post(&fx, standard_input(&fx, "k-soft"))
        .await
        .expect_err("soft-closed period must reject");
    assert_eq!(err.code(), "PERIOD_CLOSED");
    assert!(err.reason().contains("SOFT_CLOSED"));

    // CLOSED.
    let ht = fx.harness.begin_tx(&fx.tenant).await;
    context::transition_period(
        &ht.tx,
        fx.period_id,
        context::PeriodState::Closed,
        Some(Uuid::new_v4()),
        2,
    )
    .await
    .expect("close");
    ht.commit().await.unwrap();

    let err = post(&fx, standard_input(&fx, "k-closed"))
        .await
        .expect_err("closed period must reject");
    assert_eq!(err.code(), "PERIOD_CLOSED");
    assert!(err.reason().contains("CLOSED"));

    // No covering period at all for a distant date.
    let mut uncovered = standard_input(&fx, "k-uncovered");
    uncovered.accounting_date = context::AccountingDate::parse("2025-12-15").unwrap();
    let err = post(&fx, uncovered)
        .await
        .expect_err("missing coverage must reject");
    assert_eq!(err.code(), "PERIOD_CLOSED");
    assert!(err.reason().contains("no_covering_period"));

    // Nothing persisted — no event, no projections, no receipt, no head.
    assert_eq!(count_rows(&fx, "events", "").await, 0);
    assert_eq!(count_rows(&fx, "projected_ledger_entries", "").await, 0);
    assert_eq!(count_rows(&fx, "book_journals", "").await, 0);
    assert_eq!(count_rows(&fx, "book_journal_lines", "").await, 0);
    assert_eq!(count_rows(&fx, "book_heads", "").await, 0);
    assert_eq!(count_rows(&fx, "command_receipts", "").await, 0);
    assert_eq!(count_rows(&fx, "command_effects", "").await, 0);
}

/// Plan validation rejects malformed/unbalanced/cross-scope postings before
/// any write — each with the locked vocabulary code.
#[tokio::test]
async fn plan_validation_rejects_before_any_write() {
    if skip() {
        return;
    }
    let harness = FinanceHarness::boot("p07-valid").await.expect("docker");
    let fx = fixture(&harness, "p07-valid").await;

    // unbalanced totals
    let mut i = standard_input(&fx, "k-unbal");
    i.lines[1].credit = "99.0000".into();
    let err = post(&fx, i).await.expect_err("unbalanced");
    assert_eq!(err.code(), "UNBALANCED_POSTING");

    // negative amount
    let mut i = standard_input(&fx, "k-neg");
    i.lines[0].debit = "-5.0000".into();
    i.lines[1].credit = "-5.0000".into();
    let err = post(&fx, i).await.expect_err("negative");
    assert_eq!(err.code(), "UNBALANCED_POSTING");
    assert!(err.reason().contains("negative_amount"));

    // both sides non-zero on one line
    let mut i = standard_input(&fx, "k-both");
    i.lines[0].credit = "100.0000".into();
    let err = post(&fx, i).await.expect_err("both sides");
    assert_eq!(err.code(), "UNBALANCED_POSTING");
    assert!(err.reason().contains("both_sides"));

    // unknown account
    let mut i = standard_input(&fx, "k-noacct");
    i.lines[0].account_number = "7777".into();
    let err = post(&fx, i).await.expect_err("missing account");
    assert_eq!(err.code(), "RESOURCE_NOT_FOUND");

    // inactive account
    let mut i = standard_input(&fx, "k-inactive");
    i.lines[0].account_number = "9000".into();
    let err = post(&fx, i).await.expect_err("inactive account");
    assert_eq!(err.code(), "FORBIDDEN");
    assert!(err.reason().contains("account_inactive"));

    // well-formed foreign currency — conversion provenance required.
    let mut i = standard_input(&fx, "k-fx");
    i.lines[0].currency = Some("EUR".into());
    i.lines[1].currency = Some("EUR".into());
    let err = post(&fx, i).await.expect_err("foreign currency");
    assert_eq!(err.code(), "RATE_REQUIRED");

    // malformed currency code.
    let mut i = standard_input(&fx, "k-badccy");
    i.lines[0].currency = Some("usd".into());
    let err = post(&fx, i).await.expect_err("malformed currency");
    assert_eq!(err.code(), "INVALID_CURRENCY");

    // missing dimension set.
    let mut i = standard_input(&fx, "k-dim");
    i.lines[0].dimension_set_id = Some(Uuid::new_v4());
    let err = post(&fx, i).await.expect_err("missing dimension set");
    assert_eq!(err.code(), "RESOURCE_NOT_FOUND");

    // a plan naming a different book than the scope's.
    let i = standard_input(&fx, "k-book");
    let env = posting_envelope(&fx, &i);
    let mut payload = env.payload.clone();
    payload["book_id"] = serde_json::json!(Uuid::new_v4().to_string());
    let mut env = CommandEnvelope { payload, ..env };
    // The claim binds the *tampered* payload digest — it carries the env
    // past the authority fence so the handler's book check is what fires.
    let digest = env.payload_digest();
    let mut binding = authorization::ClaimBinding::new("journal.post", digest.clone());
    binding.book_id = Some(fx.book_id);
    binding.command_id = Some(env.command_id(&fx.tenant.tenant_id, &digest));
    env.claim_id = Some(
        authorization::mint_claim(&fx.harness.registry, &fx.owner_ctx, &binding)
            .await
            .expect("claim mints")
            .id,
    );
    let err = uow::execute(&fx.harness.registry, &fx.owner_ctx, env, bridge_handler())
        .await
        .expect_err("book mismatch");
    assert_eq!(err.code(), "FORBIDDEN");

    // Nothing persisted anywhere.
    assert_eq!(count_rows(&fx, "events", "").await, 0);
    assert_eq!(count_rows(&fx, "book_journals", "").await, 0);
    assert_eq!(count_rows(&fx, "command_receipts", "").await, 0);
}

/// UoW atomicity: a failure AFTER the ledger commit (a colliding journal
/// identity on `book_journals`) rolls back the event, the legacy
/// projections, the head advance, and the receipt claim — nothing partial.
#[tokio::test]
async fn uow_rolls_back_ledger_writes_when_posting_fails() {
    if skip() {
        return;
    }
    let harness = FinanceHarness::boot("p07-atomic").await.expect("docker");
    let fx = fixture(&harness, "p07-atomic").await;

    // Pre-seed a colliding book_journals row — the deterministic journal
    // identity for THIS command makes the insert fail.
    let input = standard_input(&fx, "k-atomic");
    let command_id = expected_command_id(&fx, &input);
    let journal_id = posting::service::journal_identity(&command_id);
    {
        let ht = fx.harness.begin_tx(&fx.tenant).await;
        ht.exec(&format!(
            "INSERT INTO book_journals \
             (id, book_id, entity_id, fiscal_period_id, head_seq, accounting_date, \
              description, source_event_id, command_id) \
             VALUES ('{journal_id}', '{}', '{}', '{}', 42, '2026-06-15', \
                     'collision', '{}', '{}')",
            fx.book_id,
            fx.entity_id,
            fx.period_id,
            Uuid::new_v4(),
            Uuid::new_v4(),
        ))
        .await
        .expect("seed colliding journal");
        ht.commit().await.unwrap();
    }

    let err = post(&fx, input).await.expect_err("must roll back");
    assert_eq!(err.code(), "DEPENDENCY_UNAVAILABLE");

    // The ledger commit's own writes rolled back with everything else.
    assert_eq!(count_rows(&fx, "events", "").await, 0);
    assert_eq!(count_rows(&fx, "projected_ledger_entries", "").await, 0);
    assert_eq!(count_rows(&fx, "book_journal_lines", "").await, 0);
    // The seeded header remains; the head advance did not persist.
    assert_eq!(count_rows(&fx, "book_journals", "").await, 1);
    assert_eq!(count_rows(&fx, "book_heads", "").await, 0);
    assert_eq!(count_rows(&fx, "command_receipts", "").await, 0);
}

/// Replay: the second call with the same key returns the stored receipt
/// verbatim — same journal/effect identities, no second event, no second
/// journal, head unmoved.
#[tokio::test]
async fn replay_is_byte_stable_and_writes_nothing() {
    if skip() {
        return;
    }
    let harness = FinanceHarness::boot("p07-replay").await.expect("docker");
    let fx = fixture(&harness, "p07-replay").await;

    let input = standard_input(&fx, "k-replay");
    let command_id = expected_command_id(&fx, &input);
    let journal_id = posting::service::journal_identity(&command_id);

    let Execution::Committed {
        receipt: r1,
        effects: e1,
    } = post(&fx, input.clone()).await.expect("first post")
    else {
        panic!();
    };
    let Execution::Replay {
        receipt: r2,
        effects: e2,
    } = post(&fx, input).await.expect("replay")
    else {
        panic!("expected replay, not re-execution");
    };

    // Byte-stable receipt + effects — the stored outcome returns verbatim.
    assert_eq!(r2.command_id, command_id);
    assert_eq!(r2.command_id, r1.command_id);
    assert_eq!(r2.result, r1.result);
    assert_eq!(e2.len(), e1.len());
    assert_eq!(e2[0].effect_id, e1[0].effect_id);
    assert_eq!(e2[1].effect_id, journal_id);

    // Nothing new wrote.
    assert_eq!(count_rows(&fx, "events", "").await, 1);
    assert_eq!(count_rows(&fx, "book_journals", "").await, 1);
    assert_eq!(count_rows(&fx, "book_journal_lines", "").await, 2);
    let pool = fx.harness.pool_conn().await;
    let head = pool
        .query_one(Statement::from_string(
            sea_orm::DbBackend::Postgres,
            format!(
                "SELECT head::text AS h FROM {}",
                fx.tenant.table("book_heads")
            ),
        ))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(head.try_get::<String>("", "h").unwrap(), "1");

    // Fresh-connection recovery resolves the same outcome (§6.4 step 12).
    let resolved = uow::resolve_outcome(
        &fx.harness.registry,
        &fx.owner_ctx,
        "journal.post",
        "k-replay",
    )
    .await
    .expect("resolve")
    .expect("receipt exists");
    assert_eq!(resolved.receipt.command_id, command_id);
    assert_eq!(resolved.receipt.result, r1.result);
}

/// Concurrent posts to the same book: FOR SHARE guards let them proceed
/// together; the head row serializes only the watermark advance — distinct
/// commits get distinct, gapless positions.
#[tokio::test]
async fn concurrent_posts_to_same_book_commit() {
    if skip() {
        return;
    }
    let harness = FinanceHarness::boot("p07-race").await.expect("docker");
    let fx = fixture(&harness, "p07-race").await;

    let gate = RaceGate::new(4);
    let mut lanes = Vec::new();
    for n in 0..4 {
        let gate = gate.clone();
        let registry = fx.harness.registry.clone();
        let ctx = fx.owner_ctx.clone();
        let mut i = standard_input(&fx, &format!("k-race-{n}"));
        // Alternate account pairs so account-row locks interleave.
        if n % 2 == 1 {
            i.lines[0].account_number = "2000".into();
        }
        i.description = format!("race posting {n}");
        // Claim minted per lane before spawn — each binds its own payload.
        let binding = i.claim_binding(&ctx, i.book_id.unwrap_or(fx.book_id));
        i.claim_id = Some(
            authorization::mint_claim(&fx.harness.registry, &fx.owner_ctx, &binding)
                .await
                .expect("claim mints")
                .id,
        );
        lanes.push(tokio::spawn(async move {
            gate.wait().await;
            posting::service::post_journal(&registry, &ctx, i).await
        }));
    }
    let mut heads = Vec::new();
    for lane in lanes {
        let out = lane.await.expect("lane joins").expect("post commits");
        let Execution::Committed { receipt, .. } = out else {
            panic!("expected committed");
        };
        heads.push(receipt.result.unwrap()["journal_number"].as_i64().unwrap());
    }
    heads.sort_unstable();
    assert_eq!(heads, vec![1, 2, 3, 4], "commit-ordered gapless heads");

    assert_eq!(count_rows(&fx, "events", "").await, 4);
    assert_eq!(count_rows(&fx, "book_journals", "").await, 4);
    assert_eq!(count_rows(&fx, "book_journal_lines", "").await, 8);
    assert_eq!(count_rows(&fx, "command_receipts", "").await, 4);

    // Balances = the exact sum of the four postings. HC03: the
    // canonical lane derives balances from book_journal_lines; the
    // legacy current_balance cache stays untouched.
    let pool = fx.harness.pool_conn().await;
    let bal = pool
        .query_one(Statement::from_string(
            sea_orm::DbBackend::Postgres,
            format!(
                "SELECT (SELECT current_balance::text FROM {coa} WHERE account_number='4000') AS b, \
                 (SELECT (SUM(debit_amount)-SUM(credit_amount))::text FROM {lines} \
                  WHERE account_number='4000') AS s",
                coa = fx.tenant.table("chart_of_accounts"),
                lines = fx.tenant.table("book_journal_lines")
            ),
        ))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(bal.try_get::<String>("", "b").unwrap(), "0.0000");
    assert_eq!(bal.try_get::<String>("", "s").unwrap(), "-400.0000");
}

/// Shared posting/close lock protocol: the `FOR SHARE` period lock a
/// posting takes visibly blocks a close's `FOR UPDATE`; released, the close
/// proceeds — and a later post then rejects.
#[tokio::test]
async fn posting_share_lock_blocks_close_for_update() {
    if skip() {
        return;
    }
    let harness = FinanceHarness::boot("p07-lock").await.expect("docker");
    let fx = fixture(&harness, "p07-lock").await;

    // Holder takes the same FOR SHARE lock the posting takes.
    let holder = fx.harness.begin_tx(&fx.tenant).await;
    context::period_guard_for(
        &holder.tx,
        &[fx.book_id],
        &context::AccountingDate::parse(POST_DATE).unwrap(),
    )
    .await
    .expect("for-share guards");

    // Challenger: a real close attempt (transition_period takes FOR UPDATE
    // on the period row) must wait behind the shared lock.
    let closer = {
        let conn = fx.harness.pool_conn().await;
        let schema = fx.tenant.schema.clone();
        let period_id = fx.period_id;
        tokio::spawn(async move {
            let tx = conn.begin().await.expect("challenger tx");
            tx.execute_unprepared(&format!("SET LOCAL search_path TO \"{schema}\""))
                .await
                .unwrap();
            let out = context::transition_period(
                &tx,
                period_id,
                context::PeriodState::SoftClosed,
                None,
                1,
            )
            .await;
            tx.commit().await.unwrap();
            out
        })
    };

    assert!(
        wait_for_lock_waiter(&fx, "fiscal_periods").await,
        "close visibly waits on the period lock"
    );
    holder.commit().await.unwrap();
    closer.await.expect("closer joins").expect("close succeeds");

    // Now actually CLOSED — the posting rejects.
    let ht = fx.harness.begin_tx(&fx.tenant).await;
    context::transition_period(
        &ht.tx,
        fx.period_id,
        context::PeriodState::Closed,
        Some(Uuid::new_v4()),
        2,
    )
    .await
    .expect("close");
    ht.commit().await.unwrap();
    let err = post(&fx, standard_input(&fx, "k-after-close"))
        .await
        .expect_err("post after close rejects");
    assert_eq!(err.code(), "PERIOD_CLOSED");
}

/// Canonical↔legacy semantic parity (§18, HC03): a journal posted through
/// the kernel lands in `book_journal_lines` carrying the same semantic
/// content the legacy direct-commit projector writes into
/// `projected_ledger_entries` — same lines, balances, and tax attribution,
/// modulo the table that stores them. The canonical lane must NOT write
/// the legacy projection tables at all.
#[tokio::test]
async fn legacy_bridge_projection_parity() {
    if skip() {
        return;
    }
    let harness = FinanceHarness::boot("p07-parity").await.expect("docker");
    let fx_a = fixture(&harness, "p07-parity-a").await;
    let fx_b = fixture(&harness, "p07-parity-b").await;

    // A: through the kernel — two lines plus a taxed third line.
    let mut i = standard_input(&fx_a, "k-parity");
    i.lines[0].debit = "150.0000".into();
    i.lines[1].credit = "200.0000".into();
    i.lines.push(PostingLine {
        account_number: "2000".into(),
        debit: "50.0000".into(),
        credit: "0.0000".into(),
        currency: None,
        dimension_set_id: None,
        tax: Some(serde_json::json!({
            "code": "GST18",
            "component": "GST",
            "direction": "OUTPUT",
            "base_amount": "50.0000",
            "line_seq": 2,
        })),
    });
    let Execution::Committed { .. } = post(&fx_a, i).await.expect("kernel post") else {
        panic!();
    };

    // B: equivalent LEGACY history — seeded directly, byte-shape identical
    // to what the retired projector wrote (event + projected rows + the
    // frozen cache + the tax posting). The migration tool reads this same
    // shape, so parity here IS the rehearsal invariant.
    {
        let payload = serde_json::json!({
            "description": "P07 proof posting",
            "value_date": POST_DATE,
            "lines": [
                {"account_number": "1000", "account_name": "Cash", "account_type": "ASSET",
                 "debit_amount": "150.0000", "credit_amount": "0.0000"},
                {"account_number": "4000", "account_name": "Revenue", "account_type": "REVENUE",
                 "debit_amount": "0.0000", "credit_amount": "200.0000"},
                {"account_number": "2000", "account_name": "Accounts receivable",
                 "account_type": "ASSET", "debit_amount": "50.0000", "credit_amount": "0.0000",
                 "tax": {"code": "GST18", "component": "GST", "direction": "OUTPUT",
                         "base_amount": "50.0000", "line_seq": 2}},
            ],
        });
        let journal = Uuid::new_v4();
        let event_id = Uuid::new_v4();
        let ht = fx_b.harness.begin_tx(&fx_b.tenant).await;
        ht.tx
            .execute(Statement::from_sql_and_values(
                sea_orm::DbBackend::Postgres,
                "INSERT INTO events \
                 (aggregate_type, aggregate_id, version, event_type, data, metadata) \
                 VALUES ('LEDGER', $1::uuid, 1, 'BOOK_JOURNAL_ENTRY', $2::jsonb, \
                         $3::jsonb)",
                [
                    journal.to_string().into(),
                    payload.to_string().into(),
                    serde_json::json!({
                        "runtime": "legacy",
                        "command_type": "BOOK_JOURNAL_ENTRY",
                    })
                    .to_string()
                    .into(),
                ],
            ))
            .await
            .expect("legacy event seed");
        for (number, debit, credit) in [
            ("1000", "150.0000", "0.0000"),
            ("4000", "0.0000", "200.0000"),
            ("2000", "50.0000", "0.0000"),
        ] {
            ht.tx
                .execute(Statement::from_sql_and_values(
                    sea_orm::DbBackend::Postgres,
                    "INSERT INTO projected_ledger_entries \
                     (source_event_id, journal_entry_id, account_id, debit_amount, \
                      credit_amount, description, posted_at) \
                     SELECT $1::uuid, $2::uuid, a.id, $3::numeric, $4::numeric, \
                            'P07 proof posting', NOW() \
                     FROM chart_of_accounts a WHERE a.account_number = $5",
                    [
                        event_id.to_string().into(),
                        journal.to_string().into(),
                        debit.into(),
                        credit.into(),
                        number.into(),
                    ],
                ))
                .await
                .expect("legacy line seed");
        }
        // The retired accumulator's frozen cache totals (debit − credit).
        for (number, balance) in [
            ("1000", "150.0000"),
            ("4000", "-200.0000"),
            ("2000", "50.0000"),
        ] {
            ht.tx
                .execute(Statement::from_sql_and_values(
                    sea_orm::DbBackend::Postgres,
                    "UPDATE chart_of_accounts SET current_balance = $2::numeric \
                     WHERE account_number = $1",
                    [number.into(), balance.into()],
                ))
                .await
                .expect("legacy balance seed");
        }
        ht.tx
            .execute(Statement::from_sql_and_values(
                sea_orm::DbBackend::Postgres,
                "INSERT INTO tax_postings \
                 (source_event_id, journal_entry_id, account_id, tax_code, \
                  component_name, direction, taxed_line_seq, base_amount, \
                  tax_amount, posted_at) \
                 SELECT $1::uuid, $2::uuid, a.id, 'GST18', 'GST', 'OUTPUT', 2, \
                        50.0000, 50.0000, NOW() \
                 FROM chart_of_accounts a WHERE a.account_number = '2000'",
                [event_id.to_string().into(), journal.to_string().into()],
            ))
            .await
            .expect("legacy tax seed");
        ht.commit().await.expect("legacy history seed");
    }

    // Journal lines agree semantically across lanes — the canonical store
    // keeps description on the journal head, the legacy store on the line.
    assert_eq!(
        normalized_rows(
            &fx_a,
            "SELECT a.account_number || '|' || e.debit_amount::text || '|' || \
             e.credit_amount::text || '|' || COALESCE(j.description,'') AS row_repr \
             FROM {bjl} e JOIN {bj} j ON j.id = e.journal_id \
             JOIN {coa} a ON a.id = e.account_id ORDER BY 1"
        )
        .await,
        normalized_rows(
            &fx_b,
            "SELECT a.account_number || '|' || e.debit_amount::text || '|' || \
             e.credit_amount::text || '|' || COALESCE(e.description,'') AS row_repr \
             FROM {ple} e JOIN {coa} a ON a.id = e.account_id ORDER BY 1"
        )
        .await,
        "canonical book_journal_lines must carry the legacy projection's semantic rows"
    );

    // HC03: the canonical lane never writes the legacy projection tables.
    assert_eq!(
        count_rows(&fx_a, "projected_ledger_entries", "").await,
        0,
        "canonical lane must not write projected_ledger_entries"
    );
    assert_eq!(
        count_rows(&fx_a, "tax_postings", "").await,
        0,
        "canonical lane must not write tax_postings"
    );

    // The event carries the canonical provenance tag replay decoders use.
    assert_eq!(
        normalized_rows(
            &fx_a,
            "SELECT COALESCE((metadata->>'runtime'),'') AS row_repr FROM {events} ORDER BY 1"
        )
        .await,
        vec!["canonical".to_string()],
        "canonical events must tag metadata.runtime"
    );
    assert_eq!(
        normalized_rows(
            &fx_b,
            "SELECT COALESCE((metadata->>'runtime'),'') AS row_repr FROM {events} ORDER BY 1"
        )
        .await,
        vec!["legacy".to_string()],
        "legacy events must tag metadata.runtime"
    );

    // Chart master rows agree modulo ids (the balance is tracked per-lane).
    assert_eq!(
        normalized_rows(
            &fx_a,
            "SELECT account_number || '|' || account_name || '|' || account_type \
             AS row_repr FROM {coa} ORDER BY 1"
        )
        .await,
        normalized_rows(
            &fx_b,
            "SELECT account_number || '|' || account_name || '|' || account_type \
             AS row_repr FROM {coa} ORDER BY 1"
        )
        .await,
        "chart_of_accounts master rows must be identical modulo ids"
    );

    // Balances agree across lanes: canonical book-line sums equal the
    // legacy materialized cache (posted accounts only; unposted stay 0).
    assert_eq!(
        normalized_rows(
            &fx_a,
            "SELECT a.account_number || '|' || \
             COALESCE(SUM(e.debit_amount - e.credit_amount),0)::numeric(28,4)::text \
             AS row_repr FROM {coa} a LEFT JOIN {bjl} e ON e.account_id = a.id \
             GROUP BY a.account_number ORDER BY 1"
        )
        .await,
        normalized_rows(
            &fx_b,
            "SELECT account_number || '|' || current_balance::text AS row_repr \
             FROM {coa} ORDER BY 1"
        )
        .await,
        "canonical book sums must equal the legacy current_balance cache"
    );

    // Tax attribution agrees: canonical tax_snapshot decodes to the same
    // rows the legacy tax_postings table stores.
    assert_eq!(
        normalized_rows(
            &fx_a,
            "SELECT (tax_snapshot->>'code') || '|' || \
             COALESCE((tax_snapshot->>'component'),'') || '|' || \
             (tax_snapshot->>'direction') || '|' || \
             COALESCE(((tax_snapshot->>'line_seq')::int),0)::text || '|' || \
             (tax_snapshot->>'base_amount') || '|' || \
             (CASE WHEN debit_amount <> 0 THEN debit_amount \
                   ELSE credit_amount END)::text AS row_repr \
             FROM {bjl} WHERE tax_snapshot IS NOT NULL ORDER BY 1"
        )
        .await,
        normalized_rows(
            &fx_b,
            "SELECT tax_code || '|' || component_name || '|' || direction || '|' || \
             taxed_line_seq::text || '|' || base_amount::text || '|' || tax_amount::text \
             AS row_repr FROM {tax} ORDER BY 1"
        )
        .await,
        "tax_snapshot decode must equal the legacy tax_postings rows"
    );
}

/// §6.6/HC-T04: the dispatch registry rejects an unmapped command type at
/// the commit boundary — no event is appended, no projection implied.
#[tokio::test]
async fn unmapped_command_type_rejects_at_commit() {
    if skip() {
        return;
    }
    let harness = FinanceHarness::boot("p07-unmapped").await.expect("docker");
    let fx = fixture(&harness, "p07-unmapped").await;

    let aggregate = Uuid::new_v4();
    let ht = fx.harness.begin_tx(&fx.tenant).await;
    let outcome = ledger::command::commit(
        &ht.tx,
        ledger::command::CommitCommand {
            user_id: fx.owner.to_string(),
            command_type: "TOTALLY_UNKNOWN_OP".into(),
            aggregate_id: aggregate,
            expected_version: 0,
            raw_json_payload: "{}".into(),
            execution_id: None,
        },
    )
    .await
    .expect("commit call");
    ht.commit().await.expect("tx");
    assert!(!outcome.success, "unmapped command must not report success");
    assert!(
        outcome
            .tracking_error
            .contains("unmapped_command_type:TOTALLY_UNKNOWN_OP"),
        "unexpected error: {}",
        outcome.tracking_error
    );
    // Nothing was appended — the reject happens before the event write.
    let pool = fx.harness.pool_conn().await;
    let n = pool
        .query_one(Statement::from_string(
            sea_orm::DbBackend::Postgres,
            format!(
                "SELECT COUNT(*)::bigint AS n FROM {} WHERE aggregate_id = '{aggregate}'",
                fx.tenant.table("events")
            ),
        ))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(n.try_get::<i64>("", "n").unwrap(), 0);
}

/// HC-T04 (retired-lane rewrite): SECONDARY_BOOK_JOURNAL_ENTRY is a
/// dispatch-registered marker — `ledger::commit` appends it verbatim with
/// the canonical provenance tag (the book-kind gate lives in `books::legs`,
/// not the event boundary).
#[tokio::test]
async fn secondary_marker_commits_on_any_lane() {
    if skip() {
        return;
    }
    let harness = FinanceHarness::boot("p07-secondary").await.expect("docker");
    let fx = fixture(&harness, "p07-secondary").await;

    let aggregate = Uuid::new_v4();
    let ht = fx.harness.begin_tx(&fx.tenant).await;
    let outcome = ledger::command::commit(
        &ht.tx,
        ledger::command::CommitCommand {
            user_id: fx.owner.to_string(),
            command_type: ledger::projections::SECONDARY_BOOK_JOURNAL_ENTRY.into(),
            aggregate_id: aggregate,
            expected_version: 0,
            raw_json_payload: "{}".into(),
            execution_id: None,
        },
    )
    .await
    .expect("commit call");
    ht.commit().await.expect("tx");
    assert!(outcome.success, "secondary marker must commit");
    assert_eq!(outcome.dynamic_version, 1);
    // The event carries the canonical provenance tag — the retired fence
    // accepts it unconditionally.
    let pool = fx.harness.pool_conn().await;
    let row = pool
        .query_one(Statement::from_string(
            sea_orm::DbBackend::Postgres,
            format!(
                "SELECT metadata->>'runtime' AS rt FROM {} WHERE aggregate_id = '{aggregate}'",
                fx.tenant.table("events")
            ),
        ))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(row.try_get::<String>("", "rt").unwrap(), "canonical");
}

/// HC-T05/T09/T10: an activated tenant posts REST wire journals through
/// the canonical runtime — book_journal_lines populated, legacy tables
/// untouched, retry-by-idempotency-key replays without a duplicate post.
#[tokio::test]
async fn activated_tenant_posts_and_reads_canonical() {
    if skip() {
        return;
    }
    let harness = FinanceHarness::boot("p07-canonical").await.expect("docker");
    let fx = fixture(&harness, "p07-canonical").await;

    // Activate the tenant — the profile row exists (map_existing_tenant
    // seeded it 'MAPPED'); flipping the flag opens the canonical lane.
    let pool = fx.harness.pool_conn().await;
    pool.execute_unprepared(&format!(
        "UPDATE {} SET migration_state = 'ACTIVE'",
        fx.tenant.table("legal_entity_profile")
    ))
    .await
    .expect("activate");

    let ctx = fx.tenant.ctx(&fx.owner.to_string());
    let mut input = standard_input(&fx, "k-canonical");
    input.description = "HC03 canonical post".into();
    input.lines[0].debit = "75.0000".into();
    input.lines[1].credit = "75.0000".into();
    let Execution::Committed { .. } = post(&fx, input).await.expect("canonical post") else {
        panic!();
    };

    // Canonical store holds the lines; the legacy surface stays empty.
    assert_eq!(count_rows(&fx, "book_journal_lines", "").await, 2);
    assert_eq!(count_rows(&fx, "projected_ledger_entries", "").await, 0);
    assert_eq!(
        normalized_rows(
            &fx,
            "SELECT COALESCE((metadata->>'runtime'),'') AS row_repr FROM {events} \
             WHERE (metadata->>'command_type') = 'BOOK_JOURNAL_ENTRY' ORDER BY 1"
        )
        .await,
        vec!["canonical".to_string()]
    );

    // Canonical read path: account balance comes from book_journal_lines,
    // never the legacy current_balance cache (which stays 0).
    let accounts = core_lib::accounting::list_accounts(&fx.harness.registry, &ctx)
        .await
        .expect("list accounts");
    let cash = accounts
        .iter()
        .find(|a| a.account_number == "1000")
        .expect("cash account");
    assert_eq!(cash.balance, "75.0000");

    // The trial balance rides the canonical lane too.
    let tb = core_lib::accounting::trial_balance(
        &fx.harness.registry,
        &ctx,
        &core_lib::accounting::ReportRange::default(),
    )
    .await
    .expect("trial balance");
    let tb_cash = tb
        .rows
        .iter()
        .find(|r| r.account_number == "1000")
        .expect("cash row");
    assert_eq!(tb_cash.debit_total, "75.0000");
    assert_eq!(tb_cash.credit_total, "0.0000");

    // Overview's aggregates, money flow, and recent-activity feed all ride
    // the canonical lane (derived-table FROM + journal-head description).
    let ov = core_lib::accounting::overview(&fx.harness.registry, &ctx)
        .await
        .expect("overview");
    assert_eq!(ov.total_assets, "75.0000");
    assert_eq!(ov.net_income, "75.0000");
    assert_eq!(ov.activity.len(), 2, "one activity row per posted line");
    assert!(
        ov.activity
            .iter()
            .all(|a| a.description == "HC03 canonical post"),
        "activity description must come from the journal head"
    );
    assert!(
        ov.activity.iter().any(|a| a.debit_amount == "75.0000")
            && ov.activity.iter().any(|a| a.credit_amount == "75.0000"),
        "both legs appear in recent activity"
    );

    // Retry identity (HC-T09): re-posting the same JournalPosting returns
    // the stored receipt verbatim — same command, same result, no new
    // journal rows (the canonical dedupe path).
    let input = standard_input(&fx, "k-canonical-replay");
    let Execution::Committed { receipt: r1, .. } =
        post(&fx, input.clone()).await.expect("first post")
    else {
        panic!()
    };
    let Execution::Replay { receipt: r2, .. } = post(&fx, input).await.expect("replay post") else {
        panic!("expected replay, not re-execution");
    };
    assert_eq!(
        r2.command_id, r1.command_id,
        "replay keeps command identity"
    );
    assert_eq!(r2.result, r1.result, "replay is byte-stable");
    // One journal per committed command — the replay added none.
    assert_eq!(count_rows(&fx, "book_journal_lines", "").await, 4);
}

/// §6.6: an unmapped command type routed at the bridge rejects — the legacy
/// "recorded without projections" path can never claim success.
#[tokio::test]
async fn unknown_command_type_rejects_without_projection() {
    if skip() {
        return;
    }
    let harness = FinanceHarness::boot("p07-unknown").await.expect("docker");
    let fx = fixture(&harness, "p07-unknown").await;

    let mut env = posting_envelope(&fx, &standard_input(&fx, "k-unknown"));
    env.command_type = "mystery.op".into();
    let err = uow::execute(&fx.harness.registry, &fx.owner_ctx, env, bridge_handler())
        .await
        .expect_err("unknown command must not succeed");
    // LM-PAR-02: unmapped operations fail closed at the service boundary
    // (FORBIDDEN:unmapped_operation), before any transaction opens — the
    // handler's FEATURE_UNAVAILABLE path can never claim success either.
    assert_eq!(err.code(), "FORBIDDEN");
    assert!(err.reason().contains("unmapped_operation"));

    assert_eq!(count_rows(&fx, "events", "").await, 0);
    assert_eq!(count_rows(&fx, "book_journals", "").await, 0);
    assert_eq!(count_rows(&fx, "command_receipts", "").await, 0);
}

/// The functional-currency gate engages atomically with the first posting —
/// once `first_posted_at` is stamped the profile refuses currency changes.
#[tokio::test]
async fn first_posting_stamps_currency_gate() {
    if skip() {
        return;
    }
    let harness = FinanceHarness::boot("p07-gate-fx").await.expect("docker");
    let fx = fixture(&harness, "p07-gate-fx").await;

    let Execution::Committed { .. } = post(&fx, standard_input(&fx, "k-stamp"))
        .await
        .expect("post")
    else {
        panic!();
    };

    let ht = fx.harness.begin_tx(&fx.tenant).await;
    let profile = context::get_entity_profile(&ht.tx, fx.entity_id)
        .await
        .expect("profile read")
        .expect("profile exists");
    let err = context::set_functional_currency(
        &ht.tx,
        fx.entity_id,
        context::CurrencyCode::parse("EUR").unwrap(),
        profile.version,
    )
    .await
    .expect_err("currency now immutable");
    assert_eq!(err.code(), "FEATURE_UNAVAILABLE");
    assert!(err.reason().contains("functional_currency_immutable"));
    ht.rollback().await.unwrap();
}

// ---------------------------------------------------------------------------
// journal.reverse through the path-included bridge (roadmap phase 3c)
// ---------------------------------------------------------------------------

async fn reverse(
    fx: &Fx<'_>,
    key: &str,
    journal_id: Uuid,
    date: Option<&str>,
) -> Result<uow::Execution, CommandError> {
    posting::reverse::reverse_journal(
        &fx.harness.registry,
        &fx.owner_ctx,
        posting::reverse::ReverseJournal {
            idempotency_key: key.into(),
            journal_id,
            accounting_date: date.map(|d| context::AccountingDate::parse(d).unwrap()),
            description: None,
            correlation_id: None,
            causation_id: None,
        },
    )
    .await
}

fn posted_journal(execution: Execution) -> (Uuid, serde_json::Value) {
    let Execution::Committed { receipt, .. } = execution else {
        panic!("expected a committed execution");
    };
    let result = receipt.result.expect("result");
    (
        Uuid::parse_str(result["journal_id"].as_str().unwrap()).unwrap(),
        result,
    )
}

/// The mirror is exact and one-to-one: the same accounts with debit and credit
/// swapped, `reversal_of` and the reversal event, the original untouched, the
/// same key replaying and a second key refused.
#[tokio::test]
async fn reversal_posts_the_exact_mirror_once() {
    if skip() {
        return;
    }
    let harness = FinanceHarness::boot("p3c-mirror").await.expect("docker");
    let fx = fixture(&harness, "p3c-mirror").await;
    let (original, _) = posted_journal(post(&fx, standard_input(&fx, "k-orig")).await.unwrap());
    let original_lines = normalized_rows(
        &fx,
        "SELECT (ordinal || '|' || account_number || '|' || debit_amount || '|' || credit_amount) \
         AS row_repr FROM {bjl} ORDER BY ordinal",
    )
    .await;

    let (reversal, result) = posted_journal(reverse(&fx, "k-rev", original, None).await.unwrap());
    assert_eq!(result["reversal_of"], original.to_string());
    assert_eq!(result["accounting_date"], POST_DATE);
    assert_eq!(count_rows(&fx, "book_journals", "").await, 2);
    assert_eq!(count_rows(&fx, "book_journal_lines", "").await, 4);
    assert_eq!(
        count_rows(
            &fx,
            "book_journals",
            &format!("WHERE id = '{reversal}' AND reversal_of = '{original}'")
        )
        .await,
        1
    );
    // Swapped, line for line: the reversal's lines are the original's with the
    // two sides exchanged.
    let swapped = normalized_rows(
        &fx,
        &format!(
            "SELECT (ordinal || '|' || account_number || '|' || credit_amount || '|' || \
             debit_amount) AS row_repr FROM {{bjl}} WHERE journal_id = '{reversal}' \
             ORDER BY ordinal"
        ),
    )
    .await;
    let original_only = normalized_rows(
        &fx,
        &format!(
            "SELECT (ordinal || '|' || account_number || '|' || debit_amount || '|' || \
             credit_amount) AS row_repr FROM {{bjl}} WHERE journal_id = '{original}' \
             ORDER BY ordinal"
        ),
    )
    .await;
    assert_eq!(swapped, original_only);
    assert_eq!(original_lines.len(), 2);
    assert_eq!(
        count_rows(
            &fx,
            "book_journal_lines",
            &format!("WHERE journal_id = '{original}'")
        )
        .await,
        2,
        "the original's lines were not touched"
    );

    // Same key and request: the first receipt. Another key: refused.
    let Execution::Replay { receipt, .. } = reverse(&fx, "k-rev", original, None).await.unwrap()
    else {
        panic!("the same key must replay");
    };
    assert_eq!(receipt.result.unwrap()["journal_id"], reversal.to_string());
    let err = reverse(&fx, "k-rev-2", original, None)
        .await
        .expect_err("a second reversal is refused");
    assert_eq!(err.code(), "FORBIDDEN");
    assert!(err.reason().contains("journal_already_reversed"));
    assert_eq!(count_rows(&fx, "book_journals", "").await, 2);
}

/// A closed period refuses the reversal, naming the period, and nothing is
/// written; a taxed journal is refused with the Correct hint.
#[tokio::test]
async fn reversal_refusals_write_nothing() {
    if skip() {
        return;
    }
    let harness = FinanceHarness::boot("p3c-refuse").await.expect("docker");
    let fx = fixture(&harness, "p3c-refuse").await;
    let (original, _) = posted_journal(post(&fx, standard_input(&fx, "k-orig")).await.unwrap());
    let mut taxed = standard_input(&fx, "k-taxed");
    taxed.lines[0].tax = Some(serde_json::json!({"code": "GST18"}));
    let (taxed_id, _) = posted_journal(post(&fx, taxed).await.unwrap());

    let err = reverse(&fx, "k-tax", taxed_id, None)
        .await
        .expect_err("a taxed journal is not reversed");
    assert_eq!(err.code(), "FORBIDDEN");
    assert_eq!(err.reason(), "journal_carries_tax");
    assert!(err.next_action().contains("Correct"));

    let ht = fx.harness.begin_tx(&fx.tenant).await;
    context::transition_period(
        &ht.tx,
        fx.period_id,
        context::PeriodState::SoftClosed,
        None,
        1,
    )
    .await
    .expect("soft close");
    ht.commit().await.unwrap();
    let journals = count_rows(&fx, "book_journals", "").await;
    let receipts = count_rows(&fx, "command_receipts", "").await;
    let err = reverse(&fx, "k-closed", original, Some(POST_DATE))
        .await
        .expect_err("a period that is not open refuses");
    assert_eq!(err.code(), "PERIOD_CLOSED");
    assert!(err.reason().contains("state=SOFT_CLOSED"));
    assert!(err.reason().contains("name=2026-06"));
    assert_eq!(count_rows(&fx, "book_journals", "").await, journals);
    assert_eq!(count_rows(&fx, "command_receipts", "").await, receipts);
    assert_eq!(count_rows(&fx, "book_journal_lines", "").await, 4);
}
