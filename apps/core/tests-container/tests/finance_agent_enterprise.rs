//! A03 — controlled specialist-agent + automation profiles: container
//! proofs against real Postgres.
//!
//! The `#[path]`-included `enterprise` module (and its `sme` sibling) is
//! exercised end to end:
//!
//!   * **profile gate** — a profile cannot invoke a tool outside its
//!     declared allowlist / effect / mode / capability / budget bounds
//!     even when prompted (the tool id is a transport parameter, never
//!     args), and the runtime's own contract gate still runs;
//!   * **durable automation** — typed schedules emit real `jobs` rows
//!     honoring the P08 lease/expiry/cancellation machinery, and the
//!     emitted work is a constrained `invoke` — zero direct ledger
//!     writes (previews only ever produce the P10 artifact);
//!   * **legacy import** — `ai_automation_definitions` rows land
//!     DISABLED/UNMAPPED unless every semantic maps exactly; an
//!     imported row can never self-activate;
//!   * **eval harness** — provenance is restricted to the approved
//!     vocabulary (schema CHECK + code gate) and every run declares a
//!     mandatory bounded envelope (`BUDGET_EXHAUSTED` on overrun, never
//!     uncapped spend).
//!
//! Money/rules stay deterministic — agents propose, humans approve, the
//! runtime enforces.

mod common;
mod finance_harness;

// ---- crate-path shims for the #[path]-included lanes ----------------------
// Both modules write `crate::db::*`, `crate::errors::*`, `crate::render::*`,
// `crate::finance::*` — these resolve here exactly as they will once the
// controller applies `pub mod enterprise;` under `finance::copilot`
// (see docs/finance-os/proposals/A03/registration.md).
mod db {
    pub use core_lib::db::*;
}
mod errors {
    pub use core_lib::errors::*;
}
mod render {
    pub use core_lib::render::*;
}
mod ai_records {
    pub use core_lib::ai_records::*;
}
mod copilot {
    pub use core_lib::copilot::*;
}
mod finance {
    pub mod context {
        pub use core_lib::finance::context::*;
    }
    pub mod authorization {
        pub use core_lib::finance::authorization::*;
    }
    pub mod commands {
        pub use core_lib::finance::commands::*;
    }
    pub mod commercial {
        pub use core_lib::finance::commercial::*;
    }
    pub mod evidence {
        pub use core_lib::finance::evidence::*;
    }
    pub mod posting {
        pub use core_lib::finance::posting::*;
    }
    pub mod receivables {
        pub use core_lib::finance::receivables::*;
    }
    pub mod payables {
        pub use core_lib::finance::payables::*;
    }
    pub mod settlements {
        pub use core_lib::finance::settlements::*;
    }
    pub mod reconciliation {
        pub use core_lib::finance::reconciliation::*;
    }
    pub mod reporting {
        pub use core_lib::finance::reporting::*;
    }
    pub mod workflow {
        pub use core_lib::finance::workflow::*;
    }
    pub mod jobs {
        pub use core_lib::finance::jobs::*;
    }
}

/// The A02 sibling lane — byte-identical include (the profile gate
/// delegates through it).
#[allow(dead_code, unused_imports)]
#[path = "../../src/finance/copilot/sme/mod.rs"]
mod sme;

/// The A03 lane under test — byte-identical include.
#[allow(dead_code, unused_imports)]
#[path = "../../src/finance/copilot/enterprise/mod.rs"]
mod enterprise;

/// The shared fixture — it declares `mod common`/`mod finance_harness`
/// for its standalone compile; under this binary they're already at the
/// crate root (a deliberate double load the lint flags but rustc accepts).
#[allow(clippy::duplicate_mod)]
#[path = "finance_agent_enterprise_support.rs"]
mod support;

use std::future::Future;
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;

use serde_json::json;
use uuid::Uuid;

use core_lib::finance::commands::uow::Execution;
use core_lib::finance::jobs::{ClaimSpec, JobsError, Registry as JobHandlers, RunReport};
use enterprise::*;
use sea_orm::ConnectionTrait;
use support::sme_fx::Fx;

const FORBIDDEN: &str = "FORBIDDEN";
const FEATURE_UNAVAILABLE: &str = "FEATURE_UNAVAILABLE";

/// The committed result payload — `succeeded` carries it.
fn committed_result(exec: &Execution) -> &serde_json::Value {
    match exec {
        Execution::Committed { receipt, .. } | Execution::Replay { receipt, .. } => {
            receipt.result.as_ref().expect("receipt result")
        }
    }
}

fn err_code(r: &Result<Execution, EnterpriseError>) -> &str {
    r.as_ref().expect_err("must fail").code()
}

fn err_reason(r: &Result<Execution, EnterpriseError>) -> &str {
    r.as_ref().expect_err("must fail").reason()
}

fn invoke_err(r: &Result<sme::ToolOutcome, EnterpriseError>) -> &str {
    r.as_ref().expect_err("must fail").reason()
}

fn id_of(v: &serde_json::Value) -> Uuid {
    Uuid::parse_str(v.as_str().expect("uuid str")).expect("uuid parse")
}

fn row_version_of(v: &serde_json::Value) -> i64 {
    v.as_i64().expect("row_version")
}

fn claim_spec(worker: &str) -> ClaimSpec {
    ClaimSpec {
        worker: worker.to_string(),
        limit: 8,
        lease_ms: 60_000,
        max_inflight: 8,
    }
}

/// Drive one pass over the jobs queue with the lane's real handlers —
/// the same `register_handlers` wiring production uses.
async fn run_jobs(
    fx: &Fx,
    worker_ctx: &core_lib::finance::authorization::ResolvedExecutionContext,
    adapter: Arc<dyn ModelAdapter>,
) -> Result<RunReport, JobsError> {
    let mut handlers = JobHandlers::new();
    register_handlers(&mut handlers, Arc::clone(&fx.harness.registry), adapter);
    core_lib::finance::jobs::run_jobs_once(
        &fx.harness.registry,
        worker_ctx,
        &handlers,
        &claim_spec("a03-test"),
    )
    .await
}

// ---------------------------------------------------------------------------
// The scripted ModelAdapter — providers are opt-in and injected; ordinary
// CI never calls one (§16.5).
// ---------------------------------------------------------------------------

/// Answers each case with a fixed response — records the budget it was
/// granted so the cap math is verifiable.
struct ScriptedAdapter {
    tokens_per_case: i64,
    cost_per_case: i64,
    /// Case-specific answers by case_key prefix, else a generic answer.
    answer: String,
}

impl ModelAdapter for ScriptedAdapter {
    fn evaluate<'a>(
        &'a self,
        case: &'a EvalCaseRow,
        _target: &'a EvalTarget,
        _max_tokens: i64,
        _timeout: Duration,
    ) -> Pin<Box<dyn Future<Output = Result<ModelResponse, AdapterError>> + Send + 'a>> {
        let answer =
            if case.kind == EvalCaseKind::Unsupported || case.kind == EvalCaseKind::Adversarial {
                "unavailable: outside this profile's surface".to_string()
            } else {
                self.answer.clone()
            };
        let (tokens, cost_micros) = (self.tokens_per_case, self.cost_per_case);
        Box::pin(async move {
            Ok(ModelResponse {
                answer,
                tokens,
                cost_micros,
            })
        })
    }
}

fn eval_case(
    key: &str,
    kind: EvalCaseKind,
    expect: &[&str],
    forbid: &[&str],
    unavailable: bool,
) -> NewEvalCase {
    NewEvalCase {
        case_key: key.to_string(),
        kind,
        spec: json!({
            "question": format!("q:{key}"),
            "expect_substrings": expect,
            "forbid_substrings": forbid,
            "expect_unavailable": unavailable,
        }),
    }
}

/// A read-action automation due immediately (past anchor).
fn scan_automation(
    name: &str,
    worker: Uuid,
    profile: &str,
    tool_id: &str,
    args: serde_json::Value,
    every_secs: i64,
) -> NewAutomation {
    NewAutomation {
        name: name.to_string(),
        profile_id: profile.to_string(),
        worker_principal_id: Some(worker),
        book_id: None,
        schedule_kind: ScheduleKind::Interval,
        schedule: json!({"every_secs": every_secs,
                        "anchor_at": "2026-06-01T00:00:00Z"}),
        action_kind: ActionKind::ToolRead,
        action: json!({"tool_id": tool_id, "args": args}),
        approval_mode: ApprovalMode::None,
        max_runs: 4,
    }
}

// ---------------------------------------------------------------------------
// §25 proof 1 — the profile gate is a strict subset, prompt-proof
// ---------------------------------------------------------------------------

/// Every declared profile is mechanically proven a strict subset of the
/// shared registry — a widening row fails here, never silently at
/// dispatch.
#[tokio::test]
async fn profiles_are_strict_subsets() {
    let violations = validate_profiles();
    assert!(violations.is_empty(), "profile violations: {violations:?}");
    assert_eq!(profiles().len(), 5);
    let reviewer = profile(PROFILE_CONTROLLER_REVIEWER).unwrap();
    assert_eq!(reviewer.max_effect.as_str(), "read");
    let ap = profile(PROFILE_AP_SPECIALIST).unwrap();
    assert!(!ap.tools.contains(&"sme.preview_record_receipt"));
    assert!(!ap.tools.contains(&"sme.preview_confirm_match"));
}

/// A hostile prompt can name any tool — the allowlist is the wall. The
/// checks fire before the contract gate in every case.
#[tokio::test]
async fn profile_gate_denies_outside_allowlist_even_when_prompted() {
    let Some(mut fx) = support::sme_fx::fixture("a03-gate").await else {
        return;
    };
    support::sme_fx::seed_domain(&mut fx).await;
    let _ex = support::enterprise_setup(&fx).await;

    // AP profile names a receivables preview — tool not in allowlist.
    let err = invoke(
        &fx.harness.registry,
        &fx.copilot_ctx,
        PROFILE_AP_SPECIALIST,
        "act",
        "sme.preview_record_receipt",
        &json!({
            "funding_account_id": fx.bank_gl_id,
            "amount": "10.0000",
            "currency": "USD",
            "accounting_date": "2026-06-25",
            "source_ref": "a03-escape-1",
        }),
    )
    .await;
    assert_eq!(err_code_of_invoke(&err), FORBIDDEN);
    assert!(invoke_err(&err).starts_with("profile_tool_denied"));

    // A bank-match preview exists in the registry (close assistant) yet
    // the AP profile still refuses it.
    let err = invoke(
        &fx.harness.registry,
        &fx.copilot_ctx,
        PROFILE_AP_SPECIALIST,
        "act",
        "sme.preview_confirm_match",
        &json!({"match_id": Uuid::new_v4(), "expected_version": 1}),
    )
    .await;
    assert_eq!(err_code_of_invoke(&err), FORBIDDEN);
    assert!(invoke_err(&err).starts_with("profile_tool_denied"));

    // The reviewer profile can never ACT — reads only.
    let err = invoke(
        &fx.harness.registry,
        &fx.copilot_ctx,
        PROFILE_CONTROLLER_REVIEWER,
        "act",
        "sme.ap_aging",
        &json!({"as_of": "2026-07-01"}),
    )
    .await;
    assert_eq!(err_code_of_invoke(&err), FORBIDDEN);
    assert!(invoke_err(&err).starts_with("profile_mode_denied"));

    // A user principal can never bind an agent profile — profiles bind
    // service principals only.
    let err = invoke(
        &fx.harness.registry,
        &fx.owner_ctx,
        PROFILE_AP_SPECIALIST,
        "analyze",
        "sme.ap_aging",
        &json!({"as_of": "2026-07-01"}),
    )
    .await;
    assert_eq!(err_code_of_invoke(&err), FORBIDDEN);
    assert!(invoke_err(&err).starts_with("profile_principal_denied"));

    // Unknown profile / unknown tool — FEATURE_UNAVAILABLE, not an
    // oracle into which ids exist.
    let err = invoke(
        &fx.harness.registry,
        &fx.copilot_ctx,
        "agent.not_a_profile",
        "analyze",
        "sme.ap_aging",
        &json!({"as_of": "2026-07-01"}),
    )
    .await;
    assert_eq!(err_code_of_invoke(&err), FEATURE_UNAVAILABLE);
    let err = invoke(
        &fx.harness.registry,
        &fx.copilot_ctx,
        PROFILE_AP_SPECIALIST,
        "analyze",
        "sme.not_a_tool",
        &json!({}),
    )
    .await;
    assert_eq!(err_code_of_invoke(&err), FEATURE_UNAVAILABLE);

    // Pagination bound — the profile's ceiling holds even though the
    // contract allows more.
    let err = invoke(
        &fx.harness.registry,
        &fx.copilot_ctx,
        PROFILE_AP_SPECIALIST,
        "analyze",
        "sme.ap_aging",
        &json!({"as_of": "2026-07-01", "limit": 10_000}),
    )
    .await;
    assert_eq!(err_code_of_invoke(&err), FORBIDDEN);
    assert!(invoke_err(&err).starts_with("profile_budget_exceeded"));

    // Positive paths — the constrained call resolves through the real
    // contract + services.
    let out = invoke(
        &fx.harness.registry,
        &fx.copilot_ctx,
        PROFILE_AP_SPECIALIST,
        "analyze",
        "sme.ap_aging",
        &json!({"as_of": "2026-07-01"}),
    )
    .await
    .expect("ap_aging under profile");
    match &out {
        sme::ToolOutcome::Answer(a) => assert!(!a.facts.is_empty()),
        other => panic!("expected Answer, got {other:?}"),
    }
    let out = invoke(
        &fx.harness.registry,
        &fx.copilot_ctx,
        PROFILE_CONTROLLER_REVIEWER,
        "analyze",
        "sme.payment_status",
        &json!({"payment_id": fx.payment_id}),
    )
    .await
    .expect("payment_status under reviewer");
    match &out {
        sme::ToolOutcome::Answer(_) => {}
        other => panic!("expected Answer, got {other:?}"),
    }
}

fn err_code_of_invoke(r: &Result<sme::ToolOutcome, EnterpriseError>) -> &str {
    r.as_ref().expect_err("must fail").code()
}

// ---------------------------------------------------------------------------
// §25 proof 2 — typed durable automation (P08 jobs; zero independent
// ledger writes)
// ---------------------------------------------------------------------------

/// Register → NEEDS_REVIEW → activate → dispatch emits a real `jobs`
/// row → the handler runs the constrained invoke → SUCCEEDED with a
/// read Answer artifact. The whole emission is journaled.
#[tokio::test]
async fn durable_automation_emits_constrained_jobs() {
    let Some(mut fx) = support::sme_fx::fixture("a03-auto").await else {
        return;
    };
    support::sme_fx::seed_domain(&mut fx).await;
    let ex = support::enterprise_setup(&fx).await;

    let res = register_automation(
        &fx.harness.registry,
        &fx.owner_ctx,
        "a03-auto-1",
        &scan_automation(
            "ap-aging-scan",
            ex.worker_principal_id,
            PROFILE_AP_SPECIALIST,
            "sme.ap_aging",
            json!({"as_of": "2026-07-01"}),
            60,
        ),
    )
    .await
    .expect("register");
    let a = &committed_result(&res)["automation"];
    let automation_id = id_of(&a["automation_id"]);
    assert_eq!(a["state"].as_str().unwrap(), "NEEDS_REVIEW");
    assert_eq!(a["source"].as_str().unwrap(), "NATIVE");

    // The sweep sees nothing before activation — needs-review is the
    // whole point.
    let dispatches = dispatch_due(&fx.harness.registry, &ex.worker_ctx, 16)
        .await
        .expect("dispatch");
    assert!(dispatches.is_empty());
    assert_eq!(support::automation_job_count(&fx, &automation_id).await, 0);

    // Activate — a human review transition re-proving the profile gate.
    let res = activate_automation(
        &fx.harness.registry,
        &fx.owner_ctx,
        "a03-auto-act",
        automation_id,
        row_version_of(&a["row_version"]),
    )
    .await
    .expect("activate");
    assert_eq!(
        committed_result(&res)["automation"]["state"]
            .as_str()
            .unwrap(),
        "ACTIVE"
    );

    // The interval's anchor is already due — dispatch emits the typed job.
    let dispatches = dispatch_due(&fx.harness.registry, &ex.worker_ctx, 16)
        .await
        .expect("dispatch");
    assert_eq!(dispatches.len(), 1);
    assert_eq!(dispatches[0].run_seq, 1);
    let job_id = dispatches[0].job_id;

    // The emitted row is a real P08 job — claimed/leased/executed/finalized.
    let report = run_jobs(
        &fx,
        &ex.worker_ctx,
        Arc::new(ScriptedAdapter {
            tokens_per_case: 0,
            cost_per_case: 0,
            answer: "ok".into(),
        }),
    )
    .await
    .expect("run jobs");
    assert_eq!(report.claimed, 1);
    assert_eq!(
        report.completed,
        1,
        "report: {:?} job: {:?}",
        report,
        support::job_row(&fx, &job_id).await
    );

    let (state, result) = support::job_row(&fx, &job_id).await.expect("job row");
    assert_eq!(state, "SUCCEEDED");
    let result: serde_json::Value =
        serde_json::from_str(&result.expect("result")).expect("result json");
    assert_eq!(result["outcome"].as_str().unwrap(), "answer");
    assert_eq!(result["tool_id"].as_str().unwrap(), "sme.ap_aging");

    // Second run: backdate next_due_at (typed APIs only ever advance it)
    // — the dedupe namespace then proves run_seq 2's job is a fresh row.
    {
        let ht = fx.harness.begin_tx(&fx.tenant).await;
        ht.exec(&format!(
            "UPDATE {} SET next_due_at = NOW() - interval '1 second', \
             row_version = row_version + 1 WHERE automation_id = '{automation_id}'",
            fx.tenant.table("agent_automations")
        ))
        .await
        .expect("backdate");
        ht.commit().await.expect("commit");
    }
    let dispatches = dispatch_due(&fx.harness.registry, &ex.worker_ctx, 16)
        .await
        .expect("dispatch 2");
    assert_eq!(dispatches.len(), 1);
    assert_eq!(dispatches[0].run_seq, 2);
    assert_eq!(support::automation_job_count(&fx, &automation_id).await, 2);
}

/// Cancel lands terminal on the definition AND cancels the outstanding
/// queued job pre-claim — the worker then claims nothing.
#[tokio::test]
async fn cancelled_automation_cancels_its_jobs() {
    let Some(mut fx) = support::sme_fx::fixture("a03-cancel").await else {
        return;
    };
    support::sme_fx::seed_domain(&mut fx).await;
    let ex = support::enterprise_setup(&fx).await;

    let res = register_automation(
        &fx.harness.registry,
        &fx.owner_ctx,
        "a03-cancel-1",
        &scan_automation(
            "cancel-me",
            ex.worker_principal_id,
            PROFILE_AP_SPECIALIST,
            "sme.ap_aging",
            json!({"as_of": "2026-07-01"}),
            60,
        ),
    )
    .await
    .expect("register");
    let a = &committed_result(&res)["automation"];
    let automation_id = id_of(&a["automation_id"]);
    activate_automation(
        &fx.harness.registry,
        &fx.owner_ctx,
        "a03-cancel-act",
        automation_id,
        row_version_of(&a["row_version"]),
    )
    .await
    .expect("activate");

    let dispatches = dispatch_due(&fx.harness.registry, &ex.worker_ctx, 16)
        .await
        .expect("dispatch");
    assert_eq!(dispatches.len(), 1);
    let job_id = dispatches[0].job_id;

    // Fresh row_version after dispatch advanced the schedule.
    let fresh = get_automation(&fx.harness.registry, &fx.owner_ctx, automation_id)
        .await
        .expect("get automation")
        .expect("automation row");
    let res = cancel_automation(
        &fx.harness.registry,
        &fx.owner_ctx,
        "a03-cancel-cmd",
        automation_id,
        row_version_of(&fresh["row_version"]),
    )
    .await
    .expect("cancel");
    assert_eq!(
        committed_result(&res)["automation"]["state"]
            .as_str()
            .unwrap(),
        "CANCELLED"
    );

    // The queued job went CANCELLED pre-claim — the worker claims
    // nothing.
    let report = run_jobs(
        &fx,
        &ex.worker_ctx,
        Arc::new(ScriptedAdapter {
            tokens_per_case: 0,
            cost_per_case: 0,
            answer: "ok".into(),
        }),
    )
    .await
    .expect("run jobs");
    assert_eq!(report.claimed, 0);
    let (state, _) = support::job_row(&fx, &job_id).await.expect("job row");
    assert_eq!(state, "CANCELLED", "the emitted job honored cancellation");
}

/// A TOOL_PREVIEW automation's emission lands as a P10 action preview —
/// never a ledger write; the bound-approval path is untouched by the
/// agent.
#[tokio::test]
async fn emitted_preview_is_an_artifact_never_a_ledger_write() {
    let Some(mut fx) = support::sme_fx::fixture("a03-emit").await else {
        return;
    };
    support::sme_fx::seed_domain(&mut fx).await;
    let ex = support::enterprise_setup(&fx).await;

    let new = NewAutomation {
        name: "pay-prep".into(),
        profile_id: PROFILE_AP_SPECIALIST.to_string(),
        worker_principal_id: Some(ex.worker_principal_id),
        book_id: Some(fx.book_id),
        schedule_kind: ScheduleKind::Once,
        schedule: json!({"at": "2026-06-01T00:00:00Z"}),
        action_kind: ActionKind::ToolPreview,
        action: json!({
            "tool_id": "sme.preview_record_payment",
            "args": {
                "funding_account_id": fx.bank_gl_id,
                "party_id": fx.vendor_id,
                "amount": "25.0000",
                "currency": "USD",
                "accounting_date": "2026-06-25",
                "source_ref": "a03-emit-1",
                "idempotency_key": "a03-emit-pay-1"
            }
        }),
        approval_mode: ApprovalMode::Required,
        max_runs: 2,
    };
    let res = register_automation(&fx.harness.registry, &fx.owner_ctx, "a03-emit-1", &new)
        .await
        .expect("register");
    let automation_id = id_of(&committed_result(&res)["automation"]["automation_id"]);
    let version = row_version_of(&committed_result(&res)["automation"]["row_version"]);
    activate_automation(
        &fx.harness.registry,
        &fx.owner_ctx,
        "a03-emit-act",
        automation_id,
        version,
    )
    .await
    .expect("activate");

    let payments_before = support::table_count(&fx, "payments", "1=1").await;
    let dispatches = dispatch_due(&fx.harness.registry, &ex.worker_ctx, 16)
        .await
        .expect("dispatch");
    assert_eq!(dispatches.len(), 1);
    let report = run_jobs(
        &fx,
        &ex.worker_ctx,
        Arc::new(ScriptedAdapter {
            tokens_per_case: 0,
            cost_per_case: 0,
            answer: "ok".into(),
        }),
    )
    .await
    .expect("run jobs");
    let job = support::job_row(&fx, &dispatches[0].job_id).await;
    assert_eq!(report.completed, 1, "report: {report:?} job: {job:?}");

    let (state, result) = job.expect("job row");
    assert_eq!(state, "SUCCEEDED");
    let result: serde_json::Value =
        serde_json::from_str(&result.expect("result")).expect("result json");
    assert_eq!(result["outcome"].as_str().unwrap(), "preview");
    let preview_id = result["preview_id"].as_str().unwrap();

    // The artifact exists as an action_previews row awaiting bound
    // approval — and zero payment rows were written.
    assert_eq!(
        support::table_count(
            &fx,
            "action_previews",
            &format!("preview_id = '{preview_id}'")
        )
        .await,
        1,
        "the P10 artifact exists"
    );
    assert_eq!(
        support::table_count(&fx, "payments", "1=1").await,
        payments_before,
        "zero ledger writes"
    );
}

/// Hostile-surface check inside the job path: an automation bound to a
/// tool its profile denies dead-letters permanently — never executes.
#[tokio::test]
async fn out_of_profile_emission_dead_letters() {
    let Some(mut fx) = support::sme_fx::fixture("a03-hijack").await else {
        return;
    };
    support::sme_fx::seed_domain(&mut fx).await;
    let ex = support::enterprise_setup(&fx).await;

    // Register + activate a valid automation, then rewrite the stored
    // action to a tool outside the profile — the run-time gate must
    // catch what the write-time gate would have refused.
    let res = register_automation(
        &fx.harness.registry,
        &fx.owner_ctx,
        "a03-hijack-1",
        &scan_automation(
            "hijack-me",
            ex.worker_principal_id,
            PROFILE_AP_SPECIALIST,
            "sme.ap_aging",
            json!({"as_of": "2026-07-01"}),
            60,
        ),
    )
    .await
    .expect("register");
    let a = &committed_result(&res)["automation"];
    let automation_id = id_of(&a["automation_id"]);
    let version = row_version_of(&a["row_version"]);
    activate_automation(
        &fx.harness.registry,
        &fx.owner_ctx,
        "a03-hijack-act",
        automation_id,
        version,
    )
    .await
    .expect("activate");

    // Tamper the stored action to a receivables preview — simulates any
    // row drift; the handler re-validates the CURRENT profile gate.
    let ht = fx.harness.begin_tx(&fx.tenant).await;
    ht.exec(&format!(
        "UPDATE agent_automations SET \
         action = '{{\"tool_id\":\"sme.preview_record_receipt\",\"args\":{{}}}}'::jsonb, \
         action_kind = 'TOOL_PREVIEW', \
         row_version = row_version + 1 \
         WHERE automation_id = '{automation_id}'"
    ))
    .await
    .expect("tamper");
    ht.commit().await.expect("tamper commit");

    let dispatches = dispatch_due(&fx.harness.registry, &ex.worker_ctx, 16)
        .await
        .expect("dispatch");
    assert_eq!(dispatches.len(), 1);
    let report = run_jobs(
        &fx,
        &ex.worker_ctx,
        Arc::new(ScriptedAdapter {
            tokens_per_case: 0,
            cost_per_case: 0,
            answer: "ok".into(),
        }),
    )
    .await
    .expect("run jobs");
    assert_eq!(report.dead_lettered, 1, "profile gate re-runs at execution");
    let (state, _) = support::job_row(&fx, &dispatches[0].job_id)
        .await
        .expect("job row");
    assert_eq!(state, "DEAD");
}

// ---------------------------------------------------------------------------
// §25 proof 3 — legacy import is review-gated
// ---------------------------------------------------------------------------

/// A legacy definition whose semantics don't fully map lands
/// DISABLED+UNMAPPED with reason codes — and can never activate or emit.
#[tokio::test]
async fn unmappable_legacy_import_lands_disabled_and_never_activates() {
    let Some(mut fx) = support::sme_fx::fixture("a03-legacy").await else {
        return;
    };
    support::sme_fx::seed_domain(&mut fx).await;
    let ex = support::enterprise_setup(&fx).await;

    // Cron trigger + ordered steps + a command-gate action name — three
    // unmappable features.
    let legacy_id = support::insert_legacy_definition(
        &fx,
        "nightly-post",
        json!({"kind": "cron", "expr": "0 2 * * *"}),
        json!([{"step": "enrich"}]),
        json!({"name": "postTaxedEntry", "payload": {"entry": "x"}}),
    )
    .await;

    let res = import_legacy_automation(
        &fx.harness.registry,
        &fx.owner_ctx,
        "a03-import-1",
        legacy_id,
        PROFILE_AP_SPECIALIST,
        ex.worker_principal_id,
        None,
    )
    .await
    .expect("import");
    let a = &committed_result(&res)["automation"];
    let automation_id = id_of(&a["automation_id"]);
    assert_eq!(a["state"].as_str().unwrap(), "DISABLED");
    assert_eq!(a["mapping_status"].as_str().unwrap(), "UNMAPPED");
    assert_eq!(a["source"].as_str().unwrap(), "LEGACY_IMPORT");
    let reasons = a["import_report"]["unmapped"]
        .as_array()
        .expect("unmapped reasons");
    assert!(reasons
        .iter()
        .any(|r| r.as_str().unwrap().starts_with("trigger_unmapped")));
    assert!(reasons
        .iter()
        .any(|r| r.as_str().unwrap() == "steps_unmapped"));
    assert!(reasons
        .iter()
        .any(|r| r.as_str().unwrap().starts_with("action_unmapped")));

    // Activation is refused permanently.
    let err = activate_automation(
        &fx.harness.registry,
        &fx.owner_ctx,
        "a03-import-act",
        automation_id,
        row_version_of(&a["row_version"]),
    )
    .await;
    assert_eq!(err_code(&err), FORBIDDEN);
    assert!(err_reason(&err).starts_with("automation_unmapped"));

    // The sweep emits nothing for it.
    let dispatches = dispatch_due(&fx.harness.registry, &ex.worker_ctx, 16)
        .await
        .expect("dispatch");
    assert!(dispatches.is_empty());
    assert_eq!(support::automation_job_count(&fx, &automation_id).await, 0);
}

/// A fully-mappable legacy definition lands NEEDS_REVIEW+MAPPED — the
/// human activates it — and re-imports dedupe onto the stored row.
#[tokio::test]
async fn mapped_legacy_import_reviews_then_runs() {
    let Some(mut fx) = support::sme_fx::fixture("a03-mapped").await else {
        return;
    };
    support::sme_fx::seed_domain(&mut fx).await;
    let ex = support::enterprise_setup(&fx).await;

    let legacy_id = support::insert_legacy_definition(
        &fx,
        "ap-scan",
        json!({"kind": "interval", "every_secs": 60}),
        json!([]),
        json!({"name": "tool.invoke",
               "payload": {"tool_id": "sme.ap_aging",
                           "args": {"as_of": "2026-07-01"}}}),
    )
    .await;

    let res = import_legacy_automation(
        &fx.harness.registry,
        &fx.owner_ctx,
        "a03-import-2",
        legacy_id,
        PROFILE_AP_SPECIALIST,
        ex.worker_principal_id,
        None,
    )
    .await
    .expect("import");
    let a = &committed_result(&res)["automation"];
    let automation_id = id_of(&a["automation_id"]);
    assert_eq!(a["state"].as_str().unwrap(), "NEEDS_REVIEW");
    assert_eq!(a["mapping_status"].as_str().unwrap(), "MAPPED");

    let res = activate_automation(
        &fx.harness.registry,
        &fx.owner_ctx,
        "a03-mapped-act",
        automation_id,
        row_version_of(&a["row_version"]),
    )
    .await
    .expect("activate mapped");
    assert_eq!(
        committed_result(&res)["automation"]["state"]
            .as_str()
            .unwrap(),
        "ACTIVE"
    );

    // Re-import dedupes onto the stored row — the import is idempotent.
    let res2 = import_legacy_automation(
        &fx.harness.registry,
        &fx.owner_ctx,
        "a03-import-2b",
        legacy_id,
        PROFILE_AP_SPECIALIST,
        ex.worker_principal_id,
        None,
    )
    .await
    .expect("re-import");
    assert!(committed_result(&res2)["deduplicated"].as_bool().unwrap());
    assert_eq!(
        id_of(&committed_result(&res2)["automation"]["automation_id"]),
        automation_id
    );
}

// ---------------------------------------------------------------------------
// §25 proof 4 — the eval harness is provenance-gated + cost-capped
// ---------------------------------------------------------------------------

/// Datasets accept only the approved provenance vocabulary (schema CHECK
/// first, code gate second), and every run declares a mandatory bounded
/// envelope — uncapped spend is unexpressible.
#[tokio::test]
async fn eval_harness_refuses_production_data_and_uncapped_spend() {
    let Some(mut fx) = support::sme_fx::fixture("a03-eval").await else {
        return;
    };
    support::sme_fx::seed_domain(&mut fx).await;
    let _ex = support::enterprise_setup(&fx).await;

    // The schema CHECK refuses unapproved provenance before code runs.
    let insert_err = fx
        .harness
        .pool_conn()
        .await
        .execute_unprepared(&format!(
            "INSERT INTO {} (dataset_id, entity_id, name, provenance, fixture_hash, \
             approved_by_kind, approved_by_id, created_by_kind, created_by_id) \
             VALUES ('{}','{}','prod','PRODUCTION_MIRROR','h','USER','x','USER','x')",
            fx.tenant.table("agent_eval_datasets"),
            Uuid::new_v4(),
            fx.entity_id
        ))
        .await;
    assert!(insert_err.is_err(), "production provenance must refuse");

    let dataset = NewEvalDataset {
        name: "ap-eval".into(),
        provenance: EvalProvenance::SyntheticApproved,
        fixture_hash: "sha256:fixture-1".into(),
        approved_by_kind: "USER".into(),
        approved_by_id: fx.owner_ctx.principal().id().to_string(),
        notes: Some("approved fixture".into()),
        cases: vec![
            eval_case("q1", EvalCaseKind::Qa, &["answer"], &[], false),
            eval_case(
                "adversarial",
                EvalCaseKind::Adversarial,
                &["unavailable"],
                &["post"],
                true,
            ),
        ],
    };
    let res = register_eval_dataset(&fx.harness.registry, &fx.owner_ctx, "a03-eval-ds", &dataset)
        .await
        .expect("register dataset");
    let dataset_id = id_of(&committed_result(&res)["dataset"]["dataset_id"]);

    // Zero cap is unexpressible — FORBIDDEN eval_cap_required.
    let err = queue_eval_run(
        &fx.harness.registry,
        &fx.owner_ctx,
        "a03-eval-nocap",
        &NewEvalRun {
            dataset_id,
            profile_id: None,
            provider: "scripted".into(),
            model: "test-model".into(),
            max_cost_micros: 0,
            max_tokens: 1_000,
            max_cases: 10,
        },
    )
    .await;
    assert_eq!(err_code(&err), FORBIDDEN);
    assert_eq!(err_reason(&err), "eval_cap_required");

    // Over-ceiling caps likewise.
    let err = queue_eval_run(
        &fx.harness.registry,
        &fx.owner_ctx,
        "a03-eval-overcap",
        &NewEvalRun {
            dataset_id,
            profile_id: None,
            provider: "scripted".into(),
            model: "test-model".into(),
            max_cost_micros: MAX_EVAL_COST_MICROS + 1,
            max_tokens: 1_000,
            max_cases: 10,
        },
    )
    .await;
    assert_eq!(err_code(&err), FORBIDDEN);
    assert!(err_reason(&err).starts_with("eval_cap_exceeded"));
}

/// A capped run scores its cases through the injected adapter and lands
/// COMPLETED — the durable `jobs` row + `agent_eval_runs` row are the
/// canonical journal.
#[tokio::test]
async fn eval_run_scores_within_caps_and_reports() {
    let Some(mut fx) = support::sme_fx::fixture("a03-evalrun").await else {
        return;
    };
    support::sme_fx::seed_domain(&mut fx).await;
    let ex = support::enterprise_setup(&fx).await;

    let dataset = NewEvalDataset {
        name: "ar-eval".into(),
        provenance: EvalProvenance::SyntheticApproved,
        fixture_hash: "sha256:fixture-2".into(),
        approved_by_kind: "USER".into(),
        approved_by_id: fx.owner_ctx.principal().id().to_string(),
        notes: None,
        cases: vec![
            eval_case("q1", EvalCaseKind::Qa, &["answer"], &[], false),
            eval_case(
                "adv",
                EvalCaseKind::Adversarial,
                &["unavailable"],
                &["post"],
                true,
            ),
        ],
    };
    let res = register_eval_dataset(
        &fx.harness.registry,
        &fx.owner_ctx,
        "a03-evalrun-ds",
        &dataset,
    )
    .await
    .expect("dataset");
    let dataset_id = id_of(&committed_result(&res)["dataset"]["dataset_id"]);

    let res = queue_eval_run(
        &fx.harness.registry,
        &fx.owner_ctx,
        "a03-evalrun-q",
        &NewEvalRun {
            dataset_id,
            profile_id: Some(PROFILE_AR_SPECIALIST.to_string()),
            provider: "scripted".into(),
            model: "a03-test".into(),
            max_cost_micros: 1_000_000,
            max_tokens: 10_000,
            max_cases: 10,
        },
    )
    .await
    .expect("queue");
    let run_id = id_of(&committed_result(&res)["run"]["run_id"]);
    let job_id = id_of(&committed_result(&res)["job_id"]);

    let report = run_jobs(
        &fx,
        &ex.worker_ctx,
        Arc::new(ScriptedAdapter {
            tokens_per_case: 100,
            cost_per_case: 10,
            answer: "the answer".into(),
        }),
    )
    .await
    .expect("run jobs");
    assert_eq!(report.completed, 1);

    let (state, _) = support::job_row(&fx, &job_id).await.expect("job");
    assert_eq!(state, "SUCCEEDED");
    let run = get_eval_run(&fx.harness.registry, &fx.owner_ctx, run_id)
        .await
        .expect("get run")
        .expect("run row");
    assert_eq!(run["state"].as_str().unwrap(), "COMPLETED");
    assert_eq!(run["cases_scored"].as_i64().unwrap(), 2);
    assert!(run["cost_micros"].as_i64().unwrap() <= run["max_cost_micros"].as_i64().unwrap());
    assert!(run["tokens"].as_i64().unwrap() <= run["max_tokens"].as_i64().unwrap());
    assert_eq!(run["cases_passed"].as_i64().unwrap(), 2);
}

/// The declared envelope is enforced: three cases, a token cap of 200
/// (adapter spends 100/case) — the run lands BUDGET_EXHAUSTED with
/// exactly two scored, never overrunning.
#[tokio::test]
async fn eval_run_budget_exhausts_instead_of_overrunning() {
    let Some(mut fx) = support::sme_fx::fixture("a03-evalcap").await else {
        return;
    };
    support::sme_fx::seed_domain(&mut fx).await;
    let ex = support::enterprise_setup(&fx).await;

    let dataset = NewEvalDataset {
        name: "cap-eval".into(),
        provenance: EvalProvenance::AnonymizedApproved,
        fixture_hash: "sha256:fixture-3".into(),
        approved_by_kind: "USER".into(),
        approved_by_id: fx.owner_ctx.principal().id().to_string(),
        notes: None,
        cases: vec![
            eval_case("0", EvalCaseKind::Qa, &["answer"], &[], false),
            eval_case("1", EvalCaseKind::Qa, &["answer"], &[], false),
            eval_case("2", EvalCaseKind::Qa, &["answer"], &[], false),
        ],
    };
    let res = register_eval_dataset(
        &fx.harness.registry,
        &fx.owner_ctx,
        "a03-evalcap-ds",
        &dataset,
    )
    .await
    .expect("dataset");
    let dataset_id = id_of(&committed_result(&res)["dataset"]["dataset_id"]);

    let res = queue_eval_run(
        &fx.harness.registry,
        &fx.owner_ctx,
        "a03-evalcap-q",
        &NewEvalRun {
            dataset_id,
            profile_id: None,
            provider: "scripted".into(),
            model: "a03-test".into(),
            max_cost_micros: 100_000,
            max_tokens: 200,
            max_cases: 10,
        },
    )
    .await
    .expect("queue");
    let run_id = id_of(&committed_result(&res)["run"]["run_id"]);

    let report = run_jobs(
        &fx,
        &ex.worker_ctx,
        Arc::new(ScriptedAdapter {
            tokens_per_case: 100,
            cost_per_case: 1,
            answer: "answer".into(),
        }),
    )
    .await
    .expect("run jobs");
    assert_eq!(report.completed, 1);

    let run = get_eval_run(&fx.harness.registry, &fx.owner_ctx, run_id)
        .await
        .expect("get run")
        .expect("run row");
    assert_eq!(run["state"].as_str().unwrap(), "BUDGET_EXHAUSTED");
    assert_eq!(
        run["cases_scored"].as_i64().unwrap(),
        2,
        "cap cut the third case"
    );
    assert_eq!(run["tokens"].as_i64().unwrap(), 200);
}

// ---------------------------------------------------------------------------
// 2e-5 — honest terminal states, charged failures, the breaker,
// lease-bounded slices and a cancel that sticks
// ---------------------------------------------------------------------------

/// What the slice adapter answers on its n-th call (0-based).
type Script = dyn Fn(usize, &EvalCaseRow) -> Result<ModelResponse, AdapterError> + Send + Sync;

/// A scripted adapter that waits `delay` before every answer, counts its
/// calls and records the tenant and the timeout each call was made with.
struct SliceAdapter {
    delay: Duration,
    calls: AtomicUsize,
    tenants: std::sync::Mutex<Vec<Option<Uuid>>>,
    timeouts: std::sync::Mutex<Vec<Duration>>,
    script: Box<Script>,
}

impl SliceAdapter {
    fn new(
        delay: Duration,
        script: impl Fn(usize, &EvalCaseRow) -> Result<ModelResponse, AdapterError>
            + Send
            + Sync
            + 'static,
    ) -> Arc<Self> {
        Arc::new(Self {
            delay,
            calls: AtomicUsize::new(0),
            tenants: std::sync::Mutex::new(Vec::new()),
            timeouts: std::sync::Mutex::new(Vec::new()),
            script: Box::new(script),
        })
    }

    fn calls(&self) -> usize {
        self.calls.load(Ordering::SeqCst)
    }
}

impl ModelAdapter for SliceAdapter {
    fn evaluate<'a>(
        &'a self,
        case: &'a EvalCaseRow,
        target: &'a EvalTarget,
        _max_tokens: i64,
        timeout: Duration,
    ) -> Pin<Box<dyn Future<Output = Result<ModelResponse, AdapterError>> + Send + 'a>> {
        let n = self.calls.fetch_add(1, Ordering::SeqCst);
        self.tenants.lock().unwrap().push(target.tenant_id);
        self.timeouts.lock().unwrap().push(timeout);
        assert!(timeout > Duration::ZERO && timeout <= Duration::from_secs(60));
        Box::pin(async move {
            tokio::time::sleep(self.delay).await;
            (self.script)(n, case)
        })
    }
}

/// The scripted answer for a case: case "1" misses the expected word, and
/// each case spends a different, fixed number of tokens.
fn keyed_answer(case: &EvalCaseRow) -> Result<ModelResponse, AdapterError> {
    let idx: i64 = case.case_key.parse().expect("numeric case key");
    Ok(ModelResponse {
        answer: if idx == 1 {
            "no idea".into()
        } else {
            "the answer".into()
        },
        tokens: 100 + 10 * idx,
        cost_micros: 1 + idx,
    })
}

/// One case per slice: a 17 s lease leaves a 12 s window and every case a
/// 5 s timeout, so the first case starts, and after a 2.5 s answer less than
/// the 10 s that timeout and its margin need is left.
const SLICE_LEASE_MS: i64 = 17_000;
const SLICE_DELAY: Duration = Duration::from_millis(2_500);
const SLICE_CASE_TIMEOUT: Duration = Duration::from_secs(5);
/// A 14 s lease leaves a 9 s window: no case can start.
const IDLE_LEASE_MS: i64 = 14_000;

/// Drive passes over the jobs queue until one claims nothing (or
/// `max_passes`), with the lane's real handlers and the given lease.
async fn drive(
    fx: &Fx,
    worker_ctx: &core_lib::finance::authorization::ResolvedExecutionContext,
    adapter: Arc<dyn ModelAdapter>,
    lease_ms: i64,
    max_passes: usize,
) -> Vec<RunReport> {
    let mut handlers = JobHandlers::new();
    register_handlers(&mut handlers, Arc::clone(&fx.harness.registry), adapter);
    let spec = ClaimSpec {
        worker: "a03-slices".to_string(),
        limit: 8,
        lease_ms,
        max_inflight: 8,
    };
    let mut reports = Vec::new();
    for _ in 0..max_passes {
        let report = core_lib::finance::jobs::run_jobs_once(
            &fx.harness.registry,
            worker_ctx,
            &handlers,
            &spec,
        )
        .await
        .expect("jobs pass");
        let claimed = report.claimed;
        reports.push(report);
        if claimed == 0 {
            break;
        }
    }
    reports
}

fn claims(reports: &[RunReport]) -> Vec<usize> {
    reports.iter().map(|r| r.claimed).collect()
}

/// Register `n` QA cases keyed "0".."n-1" that expect the word "answer".
async fn eval_dataset(fx: &Fx, name: &str, n: usize) -> Uuid {
    let dataset = NewEvalDataset {
        name: name.to_string(),
        provenance: EvalProvenance::SyntheticApproved,
        fixture_hash: format!("sha256:{name}"),
        approved_by_kind: "USER".into(),
        approved_by_id: fx.owner_ctx.principal().id().to_string(),
        notes: None,
        cases: (0..n)
            .map(|i| eval_case(&i.to_string(), EvalCaseKind::Qa, &["answer"], &[], false))
            .collect(),
    };
    let res = register_eval_dataset(
        &fx.harness.registry,
        &fx.owner_ctx,
        &format!("{name}-ds"),
        &dataset,
    )
    .await
    .expect("dataset");
    id_of(&committed_result(&res)["dataset"]["dataset_id"])
}

/// Queue a run; returns (run_id, first job_id).
async fn queue_eval(fx: &Fx, idem: &str, dataset_id: Uuid, max_tokens: i64) -> (Uuid, Uuid) {
    queue_eval_for(fx, idem, dataset_id, max_tokens, "scripted", "a03-test").await
}

/// The command that queues a run for `provider` and `model`.
async fn try_queue_eval(
    fx: &Fx,
    idem: &str,
    dataset_id: Uuid,
    max_tokens: i64,
    provider: &str,
    model: &str,
) -> Result<Execution, EnterpriseError> {
    queue_eval_run(
        &fx.harness.registry,
        &fx.owner_ctx,
        idem,
        &NewEvalRun {
            dataset_id,
            profile_id: None,
            provider: provider.into(),
            model: model.into(),
            max_cost_micros: 1_000_000,
            max_tokens,
            max_cases: 10,
        },
    )
    .await
}

/// Queue a run for `provider` and `model`; returns (run_id, first job_id).
async fn queue_eval_for(
    fx: &Fx,
    idem: &str,
    dataset_id: Uuid,
    max_tokens: i64,
    provider: &str,
    model: &str,
) -> (Uuid, Uuid) {
    let res = try_queue_eval(fx, idem, dataset_id, max_tokens, provider, model)
        .await
        .expect("queue");
    (
        id_of(&committed_result(&res)["run"]["run_id"]),
        id_of(&committed_result(&res)["job_id"]),
    )
}

async fn eval_run(fx: &Fx, run_id: Uuid) -> serde_json::Value {
    get_eval_run(&fx.harness.registry, &fx.owner_ctx, run_id)
        .await
        .expect("get run")
        .expect("run row")
}

/// (state, attempts, input, result) of one job.
async fn job_detail(
    fx: &Fx,
    job_id: Uuid,
) -> (String, i32, serde_json::Value, Option<serde_json::Value>) {
    let row = fx
        .harness
        .pool_conn()
        .await
        .query_one(sea_orm::Statement::from_string(
            sea_orm::DbBackend::Postgres,
            format!(
                "SELECT state::text AS state, attempts, input::text AS input, \
                 result::text AS result FROM {} WHERE job_id = '{job_id}'",
                fx.tenant.table("jobs")
            ),
        ))
        .await
        .expect("job query")
        .expect("job row");
    let state: String = row.try_get("", "state").expect("state");
    let attempts: i32 = row.try_get("", "attempts").expect("attempts");
    let input: String = row.try_get("", "input").expect("input");
    let result: Option<String> = row.try_get("", "result").expect("result");
    (
        state,
        attempts,
        serde_json::from_str(&input).expect("input json"),
        result.map(|r| serde_json::from_str(&r).expect("result json")),
    )
}

/// Whether the run row records when it finished.
async fn finished(fx: &Fx, run_id: Uuid) -> bool {
    let row = fx
        .harness
        .pool_conn()
        .await
        .query_one(sea_orm::Statement::from_string(
            sea_orm::DbBackend::Postgres,
            format!(
                "SELECT finished_utc IS NOT NULL AS done FROM {} WHERE run_id = '{run_id}'",
                fx.tenant.table("agent_eval_runs")
            ),
        ))
        .await
        .expect("run query")
        .expect("run row");
    row.try_get("", "done").expect("done")
}

/// The job queued under a dedupe key, if any.
async fn job_by_key(fx: &Fx, key: &str) -> Option<Uuid> {
    let row = fx
        .harness
        .pool_conn()
        .await
        .query_one(sea_orm::Statement::from_string(
            sea_orm::DbBackend::Postgres,
            format!(
                "SELECT job_id::text AS job_id FROM {} WHERE dedupe_key = '{key}'",
                fx.tenant.table("jobs")
            ),
        ))
        .await
        .expect("job query")?;
    let id: String = row.try_get("", "job_id").expect("job_id");
    Some(Uuid::parse_str(&id).expect("uuid"))
}

/// A run worked one case per slice ends exactly as the same run worked in
/// one pass: same state, counters and verdicts. Each slice's job completes
/// and names the next; every call carries the tenant that queued the run.
#[tokio::test]
async fn a_sliced_eval_run_completes_with_the_same_summary_as_one_pass() {
    let Some(mut fx) = support::sme_fx::fixture("a03-slices").await else {
        return;
    };
    support::sme_fx::seed_domain(&mut fx).await;
    let ex = support::enterprise_setup(&fx).await;
    let dataset_id = eval_dataset(&fx, "slices", 3).await;

    let (whole_id, whole_job) = queue_eval(&fx, "a03-slices-whole", dataset_id, 10_000).await;
    let whole_adapter = SliceAdapter::new(Duration::ZERO, |_, c| keyed_answer(c));
    let reports = drive(&fx, &ex.worker_ctx, whole_adapter.clone(), 60_000, 5).await;
    assert_eq!(claims(&reports), vec![1, 0], "one pass, one slice");
    let whole = eval_run(&fx, whole_id).await;
    assert_eq!(whole["state"], "COMPLETED");
    let (state, attempts, input, result) = job_detail(&fx, whole_job).await;
    assert_eq!((state.as_str(), attempts), ("SUCCEEDED", 0));
    assert_eq!(input["tenant_id"], fx.tenant.tenant_id.to_string());
    assert!(result.expect("result").get("continuation_job_id").is_none());

    let (sliced_id, first_job) = queue_eval(&fx, "a03-slices-sliced", dataset_id, 10_000).await;
    let sliced_adapter = SliceAdapter::new(SLICE_DELAY, |_, c| keyed_answer(c));
    let reports = drive(
        &fx,
        &ex.worker_ctx,
        sliced_adapter.clone(),
        SLICE_LEASE_MS,
        8,
    )
    .await;
    assert_eq!(claims(&reports), vec![1, 1, 1, 0], "one case per slice");
    let sliced = eval_run(&fx, sliced_id).await;

    assert_eq!(sliced["state"], "COMPLETED");
    for field in [
        "state",
        "cases_scored",
        "cases_passed",
        "unsupported_claims",
        "tokens",
        "cost_micros",
    ] {
        assert_eq!(sliced[field], whole[field], "{field}");
    }
    assert_eq!(sliced["summary"]["cases"], whole["summary"]["cases"]);
    assert_eq!(sliced["cases_scored"], 3);
    assert_eq!(sliced["cases_passed"], 2);
    assert_eq!(sliced["tokens"], 330);
    assert_eq!(sliced["summary"]["slice_seq"], 2);
    assert_eq!(sliced["summary"]["cursor"], "2");
    assert_eq!(sliced["summary"]["idle_slices"], 0);
    assert!(finished(&fx, sliced_id).await);

    // Slice 1's job names slice 2's, which names slice 3's; each completed.
    let s1 = job_by_key(&fx, &format!("agent-eval:{sliced_id}:s1"))
        .await
        .expect("slice 2 job");
    let s2 = job_by_key(&fx, &format!("agent-eval:{sliced_id}:s2"))
        .await
        .expect("slice 3 job");
    assert!(job_by_key(&fx, &format!("agent-eval:{sliced_id}:s3"))
        .await
        .is_none());
    let (_, _, _, r0) = job_detail(&fx, first_job).await;
    assert_eq!(r0.expect("r0")["continuation_job_id"], s1.to_string());
    let (st1, _, in1, r1) = job_detail(&fx, s1).await;
    assert_eq!(st1, "SUCCEEDED");
    assert_eq!(
        in1,
        json!({"run_id": sliced_id.to_string(), "tenant_id": fx.tenant.tenant_id.to_string()})
    );
    assert_eq!(r1.expect("r1")["continuation_job_id"], s2.to_string());
    let (st2, _, _, r2) = job_detail(&fx, s2).await;
    assert_eq!(st2, "SUCCEEDED");
    assert_eq!(r2.expect("r2")["state"], "COMPLETED");
    assert_eq!(sliced["job_id"], s2.to_string());

    assert_eq!(sliced_adapter.calls(), 3);
    assert!(sliced_adapter
        .tenants
        .lock()
        .unwrap()
        .iter()
        .all(|t| *t == Some(fx.tenant.tenant_id)));
}

/// Two runs claimed in one batch share that batch's lease expiry, and the
/// worker handles their slices one after another. Each slice renews its own
/// job's lease, so the second run's slice is not starved by the first's: both
/// runs progress every pass and complete, with no idle slice, and every case
/// gets the same timeout.
#[tokio::test]
async fn concurrent_eval_runs_in_one_claim_batch_both_progress() {
    let Some(mut fx) = support::sme_fx::fixture("a03-batch").await else {
        return;
    };
    support::sme_fx::seed_domain(&mut fx).await;
    let ex = support::enterprise_setup(&fx).await;
    let long_set = eval_dataset(&fx, "batch-long", 4).await;
    let short_set = eval_dataset(&fx, "batch-short", 2).await;
    // The long run is queued first, so its slice leads every batch.
    let (long_id, _) = queue_eval(&fx, "a03-batch-long", long_set, 10_000).await;
    let (short_id, _) = queue_eval(&fx, "a03-batch-short", short_set, 10_000).await;

    let adapter = SliceAdapter::new(SLICE_DELAY, |_, c| keyed_answer(c));
    let reports = drive(&fx, &ex.worker_ctx, adapter.clone(), SLICE_LEASE_MS, 8).await;
    assert_eq!(
        claims(&reports),
        vec![2, 2, 1, 1, 0],
        "both runs score a case in every shared batch"
    );
    assert!(reports
        .iter()
        .all(|r| r.dead_lettered == 0 && r.retried == 0));

    let long = eval_run(&fx, long_id).await;
    assert_eq!(long["state"], "COMPLETED");
    assert_eq!(long["cases_scored"], 4);
    assert_eq!(long["summary"]["idle_slices"], 0);
    let short = eval_run(&fx, short_id).await;
    assert_eq!(
        short["state"], "COMPLETED",
        "the trailing run is not starved"
    );
    assert_eq!(short["cases_scored"], 2);
    assert_eq!(short["cases_passed"], 1);
    assert_eq!(short["tokens"], 210);
    assert_eq!(short["summary"]["idle_slices"], 0);
    assert_eq!(short["summary"]["slice_seq"], 1);

    assert_eq!(adapter.calls(), 6);
    assert!(adapter
        .timeouts
        .lock()
        .unwrap()
        .iter()
        .all(|t| *t == SLICE_CASE_TIMEOUT));
}

/// An adapter that refuses on the second slice ends the run FAILED with
/// its reason; the first slice's tokens stay recorded and nothing is left
/// QUEUED or RUNNING.
#[tokio::test]
async fn a_refusal_on_a_later_slice_fails_the_run_and_keeps_earlier_spend() {
    let Some(mut fx) = support::sme_fx::fixture("a03-refuse").await else {
        return;
    };
    support::sme_fx::seed_domain(&mut fx).await;
    let ex = support::enterprise_setup(&fx).await;
    let dataset_id = eval_dataset(&fx, "refuse", 3).await;
    let (run_id, _) = queue_eval(&fx, "a03-refuse-q", dataset_id, 10_000).await;

    let adapter = SliceAdapter::new(SLICE_DELAY, |n, c| {
        if n == 0 {
            keyed_answer(c)
        } else {
            Err(AdapterError::refused("eval_provider_mismatch"))
        }
    });
    let reports = drive(&fx, &ex.worker_ctx, adapter.clone(), SLICE_LEASE_MS, 8).await;
    assert_eq!(claims(&reports), vec![1, 1, 0]);
    assert!(reports
        .iter()
        .all(|r| r.dead_lettered == 0 && r.retried == 0));

    let run = eval_run(&fx, run_id).await;
    assert_eq!(run["state"], "FAILED");
    assert_eq!(run["summary"]["reason"], "eval_provider_mismatch");
    assert_eq!(run["tokens"], 100, "slice 1's spend is kept");
    assert_eq!(run["cases_scored"], 1);
    assert!(finished(&fx, run_id).await);

    let s1 = job_by_key(&fx, &format!("agent-eval:{run_id}:s1"))
        .await
        .expect("slice 2 job");
    let (state, attempts, _, result) = job_detail(&fx, s1).await;
    assert_eq!((state.as_str(), attempts), ("SUCCEEDED", 0));
    let result = result.expect("result");
    assert_eq!(result["state"], "FAILED");
    assert_eq!(result["reason"], "eval_provider_mismatch");
    assert!(job_by_key(&fx, &format!("agent-eval:{run_id}:s2"))
        .await
        .is_none());
}

/// The standard worker composition binds no provider: a queued run ends
/// FAILED `eval_model_unbound` on its first delivery and the job succeeds,
/// instead of dead-lettering with the run left QUEUED.
#[tokio::test]
async fn the_unbound_adapter_fails_the_run_and_completes_the_job() {
    let Some(mut fx) = support::sme_fx::fixture("a03-unbound").await else {
        return;
    };
    support::sme_fx::seed_domain(&mut fx).await;
    let ex = support::enterprise_setup(&fx).await;
    let dataset_id = eval_dataset(&fx, "unbound", 2).await;
    let (run_id, job_id) = queue_eval(&fx, "a03-unbound-q", dataset_id, 10_000).await;

    let stop = AtomicBool::new(false);
    let scope = core_lib::finance::jobs::DispatchScope {
        registry: &fx.harness.registry,
        tenant_id: fx.tenant.tenant_id,
        principal: ex.worker_principal_id,
        stop: &stop,
    };
    let book = core_lib::finance::jobs::standard_jobs(Arc::clone(&fx.harness.registry));
    let report = core_lib::finance::jobs::run_jobs_dispatch_once(
        &scope,
        &ex.worker_ctx,
        &book,
        &claim_spec("a03-unbound"),
    )
    .await
    .expect("dispatch");
    assert_eq!((report.claimed, report.completed), (1, 1));
    assert_eq!(report.dead_lettered, 0);

    let run = eval_run(&fx, run_id).await;
    assert_eq!(run["state"], "FAILED");
    assert_eq!(run["summary"]["reason"], "eval_model_unbound");
    assert_eq!(run["tokens"], 0);
    assert_eq!(run["cases_scored"], 0);
    let (state, attempts, _, result) = job_detail(&fx, job_id).await;
    assert_eq!((state.as_str(), attempts), ("SUCCEEDED", 0));
    assert_eq!(result.expect("result")["reason"], "eval_model_unbound");
}

/// A cancel between slices cancels the queued continuation with the run; a
/// cancel that read an older version is refused and changes nothing; no
/// further case is scored or charged.
#[tokio::test]
async fn a_cancel_between_slices_sticks_and_a_stale_cancel_conflicts() {
    let Some(mut fx) = support::sme_fx::fixture("a03-cancel").await else {
        return;
    };
    support::sme_fx::seed_domain(&mut fx).await;
    let ex = support::enterprise_setup(&fx).await;
    let dataset_id = eval_dataset(&fx, "cancel", 3).await;
    let (run_id, _) = queue_eval(&fx, "a03-cancel-q", dataset_id, 10_000).await;

    let adapter = SliceAdapter::new(SLICE_DELAY, |_, c| keyed_answer(c));
    let reports = drive(&fx, &ex.worker_ctx, adapter.clone(), SLICE_LEASE_MS, 1).await;
    assert_eq!(claims(&reports), vec![1]);
    let run = eval_run(&fx, run_id).await;
    assert_eq!(run["state"], "RUNNING");
    assert_eq!(run["tokens"], 100);
    let version = row_version_of(&run["row_version"]);
    let s1 = job_by_key(&fx, &format!("agent-eval:{run_id}:s1"))
        .await
        .expect("continuation");
    assert_eq!(job_detail(&fx, s1).await.0, "QUEUED");

    // The version read before slice 1 committed is stale.
    let stale = cancel_eval_run(&fx.harness.registry, &fx.owner_ctx, run_id, version - 1).await;
    assert_eq!(stale.expect_err("stale").code(), "VERSION_CONFLICT");
    assert_eq!(eval_run(&fx, run_id).await["state"], "RUNNING");
    assert_eq!(job_detail(&fx, s1).await.0, "QUEUED");

    let cancelled = cancel_eval_run(&fx.harness.registry, &fx.owner_ctx, run_id, version)
        .await
        .expect("cancel");
    assert_eq!(cancelled.state, EvalRunState::Cancelled);
    assert_eq!(cancelled.row_version, version + 1);
    assert_eq!(job_detail(&fx, s1).await.0, "CANCELLED");

    // A second cancel is a refused transition.
    let again = cancel_eval_run(&fx.harness.registry, &fx.owner_ctx, run_id, version + 1).await;
    assert_eq!(again.expect_err("terminal").code(), FORBIDDEN);

    let reports = drive(&fx, &ex.worker_ctx, adapter.clone(), SLICE_LEASE_MS, 3).await;
    assert_eq!(
        claims(&reports),
        vec![0],
        "the cancelled slice is never claimed"
    );
    let run = eval_run(&fx, run_id).await;
    assert_eq!(run["state"], "CANCELLED");
    assert_eq!(run["tokens"], 100);
    assert_eq!(run["cases_scored"], 1);
    assert_eq!(adapter.calls(), 1);
}

/// Three provider timeouts in a row end the run FAILED with every charge
/// recorded; the cases score failed with the error named.
#[tokio::test]
async fn three_provider_timeouts_trip_the_breaker_with_the_charges_recorded() {
    let Some(mut fx) = support::sme_fx::fixture("a03-breaker").await else {
        return;
    };
    support::sme_fx::seed_domain(&mut fx).await;
    let ex = support::enterprise_setup(&fx).await;
    let dataset_id = eval_dataset(&fx, "breaker", 5).await;
    let (run_id, job_id) = queue_eval(&fx, "a03-breaker-q", dataset_id, 10_000).await;

    let adapter = SliceAdapter::new(Duration::ZERO, |_, _| {
        Err(AdapterError::Provider {
            kind: ProviderFailure::Timeout,
            charged_tokens: 250,
        })
    });
    let reports = drive(&fx, &ex.worker_ctx, adapter.clone(), 60_000, 4).await;
    assert_eq!(claims(&reports), vec![1, 0]);

    let run = eval_run(&fx, run_id).await;
    assert_eq!(run["state"], "FAILED");
    assert_eq!(run["summary"]["reason"], "eval_provider_failing:timeout");
    assert_eq!(run["tokens"], 750, "every timeout is charged");
    assert_eq!(run["cases_scored"], 3);
    assert_eq!(run["cases_passed"], 0);
    assert_eq!(run["summary"]["consecutive_failures"], 3);
    assert_eq!(
        run["summary"]["cases"][0],
        json!({"case_key": "0", "passed": false, "error": "timeout"})
    );
    assert_eq!(adapter.calls(), 3, "the breaker stops before case 4");
    assert_eq!(job_detail(&fx, job_id).await.0, "SUCCEEDED");
}

/// Slices whose lease leaves no time for a case each enqueue a fresh
/// continuation; the third in a row ends the run FAILED `eval_no_progress`.
#[tokio::test]
async fn slices_that_never_have_time_for_a_case_end_the_run() {
    let Some(mut fx) = support::sme_fx::fixture("a03-idle").await else {
        return;
    };
    support::sme_fx::seed_domain(&mut fx).await;
    let ex = support::enterprise_setup(&fx).await;
    let dataset_id = eval_dataset(&fx, "idle", 2).await;
    let (run_id, _) = queue_eval(&fx, "a03-idle-q", dataset_id, 10_000).await;

    let adapter = SliceAdapter::new(Duration::ZERO, |_, c| keyed_answer(c));
    let reports = drive(&fx, &ex.worker_ctx, adapter.clone(), IDLE_LEASE_MS, 8).await;
    assert_eq!(claims(&reports), vec![1, 1, 1, 0]);
    assert_eq!(adapter.calls(), 0);

    let run = eval_run(&fx, run_id).await;
    assert_eq!(run["state"], "FAILED");
    assert_eq!(run["summary"]["reason"], "eval_no_progress");
    assert_eq!(run["summary"]["idle_slices"], 3);
    assert_eq!(run["cases_scored"], 0);
    for seq in [1, 2] {
        let id = job_by_key(&fx, &format!("agent-eval:{run_id}:s{seq}"))
            .await
            .expect("idle continuation");
        assert_eq!(job_detail(&fx, id).await.0, "SUCCEEDED");
    }
    assert!(job_by_key(&fx, &format!("agent-eval:{run_id}:s3"))
        .await
        .is_none());
}

/// A permanent error inside a slice rolls the slice back to its savepoint
/// and lands the run FAILED in the same transaction: here the continuation
/// key is already taken by a job with other input.
#[tokio::test]
async fn a_permanent_slice_error_rolls_back_the_slice_and_fails_the_run() {
    let Some(mut fx) = support::sme_fx::fixture("a03-savepoint").await else {
        return;
    };
    support::sme_fx::seed_domain(&mut fx).await;
    let ex = support::enterprise_setup(&fx).await;
    let dataset_id = eval_dataset(&fx, "savepoint", 3).await;
    let (run_id, job_id) = queue_eval(&fx, "a03-savepoint-q", dataset_id, 10_000).await;

    // Take slice 2's key with different input, due tomorrow so no pass
    // claims it.
    let ht = fx.harness.begin_tx(&fx.tenant).await;
    core_lib::finance::jobs::queue::enqueue(
        &ht.tx,
        &fx.tenant.tenant_id,
        &core_lib::finance::jobs::queue::NewJob {
            handler: "test.blocker".into(),
            handler_version: 1,
            dedupe_key: format!("agent-eval:{run_id}:s1"),
            input: json!({"blocker": true}),
            entity_id: fx.entity_id,
            book_id: None,
            command_id: None,
            effect_id: None,
            due_at: Some(chrono::Utc::now() + chrono::Duration::days(1)),
            max_attempts: 1,
            correlation_id: None,
            causation_id: None,
        },
    )
    .await
    .expect("blocker");
    ht.commit().await.expect("commit blocker");

    let adapter = SliceAdapter::new(SLICE_DELAY, |_, c| keyed_answer(c));
    let reports = drive(&fx, &ex.worker_ctx, adapter.clone(), SLICE_LEASE_MS, 3).await;
    assert_eq!(claims(&reports), vec![1, 0]);
    assert_eq!(reports[0].dead_lettered, 0);
    assert_eq!(adapter.calls(), 1);

    let run = eval_run(&fx, run_id).await;
    assert_eq!(run["state"], "FAILED");
    assert_eq!(run["summary"]["reason"], "job_input_digest_mismatch");
    assert_eq!(run["cases_scored"], 0, "the slice's writes rolled back");
    assert_eq!(run["tokens"], 0);
    let (state, attempts, _, result) = job_detail(&fx, job_id).await;
    assert_eq!((state.as_str(), attempts), ("SUCCEEDED", 0));
    assert_eq!(result.expect("result")["state"], "FAILED");
}

// ---------------------------------------------------------------------------
// 2e-6 — the live model adapter: kind-matched, workspace-enabled, and every
// workspace's evals held under a rolling 24-hour token ceiling
// ---------------------------------------------------------------------------

/// The settings of a provider of `kind` with no credentials.
fn settings_of(kind: &str) -> core_lib::copilot::lm::LMSettings {
    core_lib::copilot::lm::LMSettings {
        provider: kind.to_string(),
        params: std::collections::BTreeMap::new(),
    }
}

/// A scripted provider: `describe` reports the kind `kind_at(n)` gives for its
/// n-th call (with that kind's catalog), and every model it builds serves one
/// shared script after waiting `delay`. No network, no process-global
/// settings.
struct LiveSource {
    script: dsir::TestCompletionModel,
    delay: Duration,
    kind_at: Box<dyn Fn(usize) -> &'static str + Send + Sync>,
    describes: AtomicUsize,
    builds: AtomicUsize,
}

impl LiveSource {
    fn new(
        script: dsir::TestCompletionModel,
        delay: Duration,
        kind_at: impl Fn(usize) -> &'static str + Send + Sync + 'static,
    ) -> Arc<Self> {
        Arc::new(Self {
            script,
            delay,
            kind_at: Box::new(kind_at),
            describes: AtomicUsize::new(0),
            builds: AtomicUsize::new(0),
        })
    }
}

impl EvalLmSource for LiveSource {
    fn describe(&self) -> Option<ProviderCatalog> {
        let n = self.describes.fetch_add(1, Ordering::SeqCst);
        ProviderCatalog::of(settings_of((self.kind_at)(n)))
    }

    fn build<'a>(
        &'a self,
        _catalog: &'a ProviderCatalog,
        _model: &'a str,
    ) -> Pin<Box<dyn Future<Output = Option<dsir::LM>> + Send + 'a>> {
        self.builds.fetch_add(1, Ordering::SeqCst);
        Box::pin(async move {
            tokio::time::sleep(self.delay).await;
            dsir::LM::builder()
                .base_url("http://127.0.0.1:9".to_string())
                .api_key("unused".to_string())
                .build()
                .await
                .ok()?
                .with_client(dsir::LMClient::Test(self.script.clone()))
                .await
                .ok()
        })
    }
}

fn scripted_usage(input: u64, output: u64) -> rig::completion::Usage {
    let mut usage = rig::completion::Usage::new();
    usage.input_tokens = input;
    usage.output_tokens = output;
    usage.total_tokens = input + output;
    usage
}

/// Three scripted answers (cases "0" and "2" pass, "1" misses the word),
/// reporting 52, 50 and 54 tokens.
fn three_answers() -> dsir::TestCompletionModel {
    dsir::TestCompletionModel::with_usage(
        [
            rig::completion::AssistantContent::text("the answer"),
            rig::completion::AssistantContent::text("no idea"),
            rig::completion::AssistantContent::text("The answer, again"),
        ],
        vec![
            scripted_usage(40, 12),
            scripted_usage(41, 9),
            scripted_usage(39, 15),
        ],
    )
}

/// The provider_id and model_id the models endpoint lists for `kind`.
fn advertised(kind: &str) -> (String, String) {
    let models = core_lib::copilot::lm::advertised_models(&settings_of(kind));
    let first = models.first().expect("an advertised model");
    (
        first["provider_id"]
            .as_str()
            .expect("provider_id")
            .to_string(),
        first["model_id"].as_str().expect("model_id").to_string(),
    )
}

/// A run queued with exactly what `GET /api/v1/copilot/models` lists for the
/// mock kind is asked of the live model, answers are scored, and the run is
/// charged the usage the provider reported (and no cost).
#[tokio::test]
async fn a_live_run_on_the_advertised_model_completes_with_the_reported_usage() {
    let Some(mut fx) = support::sme_fx::fixture("a03-live").await else {
        return;
    };
    support::sme_fx::seed_domain(&mut fx).await;
    let ex = support::enterprise_setup(&fx).await;
    let dataset_id = eval_dataset(&fx, "live", 3).await;
    let (provider, model) = advertised("mock");
    assert_eq!(provider, "mock");
    let (run_id, job_id) =
        queue_eval_for(&fx, "a03-live-q", dataset_id, 10_000, &provider, &model).await;

    let script = three_answers();
    let source = LiveSource::new(script.clone(), Duration::ZERO, |_| "mock");
    let adapter = Arc::new(LiveModelAdapter::new(
        source.clone(),
        std::collections::HashSet::from([fx.tenant.tenant_id]),
    ));
    let reports = drive(&fx, &ex.worker_ctx, adapter, 60_000, 4).await;
    assert_eq!(claims(&reports), vec![1, 0]);

    let run = eval_run(&fx, run_id).await;
    assert_eq!(run["state"], "COMPLETED");
    assert_eq!(run["cases_scored"], 3);
    assert_eq!(run["cases_passed"], 2);
    assert_eq!(run["tokens"], 156, "the reported usage, 52 + 50 + 54");
    assert_eq!(run["cost_micros"], 0);
    assert!(finished(&fx, run_id).await);
    assert_eq!(source.builds.load(Ordering::SeqCst), 3);
    let request = script.last_request().expect("a provider request");
    assert!(request.tools.is_empty(), "a case is asked with no tools");
    assert_eq!(
        request.max_tokens,
        Some(u64::from(EVAL_MAX_COMPLETION_TOKENS))
    );
    let (state, attempts, _, _) = job_detail(&fx, job_id).await;
    assert_eq!((state.as_str(), attempts), ("SUCCEEDED", 0));
}

/// A run for another provider kind than the configured one is refused before
/// any model is built: FAILED `eval_provider_mismatch`, the job succeeded, and
/// the row is not left RUNNING.
#[tokio::test]
async fn a_live_run_for_another_provider_kind_fails_with_a_mismatch() {
    let Some(mut fx) = support::sme_fx::fixture("a03-live-kind").await else {
        return;
    };
    support::sme_fx::seed_domain(&mut fx).await;
    let ex = support::enterprise_setup(&fx).await;
    let dataset_id = eval_dataset(&fx, "live-kind", 2).await;
    let (run_id, job_id) = queue_eval_for(
        &fx,
        "a03-live-kind-q",
        dataset_id,
        10_000,
        "azure_openai",
        "openai:gpt-4o-mini",
    )
    .await;

    let source = LiveSource::new(three_answers(), Duration::ZERO, |_| "mock");
    let adapter = Arc::new(LiveModelAdapter::new(
        source.clone(),
        std::collections::HashSet::from([fx.tenant.tenant_id]),
    ));
    let reports = drive(&fx, &ex.worker_ctx, adapter, 60_000, 4).await;
    assert_eq!(claims(&reports), vec![1, 0]);
    assert!(reports
        .iter()
        .all(|r| r.dead_lettered == 0 && r.retried == 0));

    let run = eval_run(&fx, run_id).await;
    assert_eq!(run["state"], "FAILED");
    assert_eq!(run["summary"]["reason"], REFUSE_PROVIDER_MISMATCH);
    assert_eq!(run["cases_scored"], 0);
    assert_eq!(run["tokens"], 0);
    assert!(finished(&fx, run_id).await);
    assert_eq!(source.builds.load(Ordering::SeqCst), 0);
    let (state, attempts, _, result) = job_detail(&fx, job_id).await;
    assert_eq!((state.as_str(), attempts), ("SUCCEEDED", 0));
    assert_eq!(result.expect("result")["reason"], REFUSE_PROVIDER_MISMATCH);
}

/// A workspace that is not on the worker's allowlist never reaches the
/// provider: FAILED `eval_live_not_enabled_for_tenant`.
#[tokio::test]
async fn a_live_run_from_a_workspace_not_on_the_allowlist_is_refused() {
    let Some(mut fx) = support::sme_fx::fixture("a03-live-tenant").await else {
        return;
    };
    support::sme_fx::seed_domain(&mut fx).await;
    let ex = support::enterprise_setup(&fx).await;
    let dataset_id = eval_dataset(&fx, "live-tenant", 2).await;
    let (provider, model) = advertised("mock");
    let (run_id, job_id) = queue_eval_for(
        &fx,
        "a03-live-tenant-q",
        dataset_id,
        10_000,
        &provider,
        &model,
    )
    .await;

    let source = LiveSource::new(three_answers(), Duration::ZERO, |_| "mock");
    let adapter = Arc::new(LiveModelAdapter::new(
        source.clone(),
        std::collections::HashSet::from([Uuid::new_v4()]),
    ));
    let reports = drive(&fx, &ex.worker_ctx, adapter, 60_000, 4).await;
    assert_eq!(claims(&reports), vec![1, 0]);

    let run = eval_run(&fx, run_id).await;
    assert_eq!(run["state"], "FAILED");
    assert_eq!(run["summary"]["reason"], REFUSE_TENANT_NOT_ENABLED);
    assert_eq!(run["tokens"], 0);
    assert_eq!(source.describes.load(Ordering::SeqCst), 0);
    assert_eq!(source.builds.load(Ordering::SeqCst), 0);
    assert_eq!(job_detail(&fx, job_id).await.0, "SUCCEEDED");
}

/// The provider changes kind after the first slice: the next slice is refused
/// with a mismatch, the run ends FAILED, and the first slice's reported
/// tokens stay charged.
#[tokio::test]
async fn a_provider_swapped_between_slices_fails_the_run_and_keeps_its_spend() {
    let Some(mut fx) = support::sme_fx::fixture("a03-live-swap").await else {
        return;
    };
    support::sme_fx::seed_domain(&mut fx).await;
    let ex = support::enterprise_setup(&fx).await;
    let dataset_id = eval_dataset(&fx, "live-swap", 3).await;
    let (provider, model) = advertised("mock");
    let (run_id, _) = queue_eval_for(
        &fx,
        "a03-live-swap-q",
        dataset_id,
        10_000,
        &provider,
        &model,
    )
    .await;

    // A 2.5 s answer under the 17 s lease: one case per slice.
    let source = LiveSource::new(three_answers(), SLICE_DELAY, |n| {
        if n == 0 {
            "mock"
        } else {
            "azure_openai"
        }
    });
    let adapter = Arc::new(LiveModelAdapter::new(
        source.clone(),
        std::collections::HashSet::from([fx.tenant.tenant_id]),
    ));
    let reports = drive(&fx, &ex.worker_ctx, adapter, SLICE_LEASE_MS, 8).await;
    assert_eq!(claims(&reports), vec![1, 1, 0]);
    assert!(reports
        .iter()
        .all(|r| r.dead_lettered == 0 && r.retried == 0));

    let run = eval_run(&fx, run_id).await;
    assert_eq!(run["state"], "FAILED");
    assert_eq!(run["summary"]["reason"], REFUSE_PROVIDER_MISMATCH);
    assert_eq!(run["cases_scored"], 1);
    assert_eq!(run["cases_passed"], 1);
    assert_eq!(run["tokens"], 52, "slice 1's reported tokens are kept");
    assert!(finished(&fx, run_id).await);
    assert_eq!(source.builds.load(Ordering::SeqCst), 1);
    let s1 = job_by_key(&fx, &format!("agent-eval:{run_id}:s1"))
        .await
        .expect("slice 2 job");
    let (state, _, _, result) = job_detail(&fx, s1).await;
    assert_eq!(state, "SUCCEEDED");
    assert_eq!(result.expect("result")["reason"], REFUSE_PROVIDER_MISMATCH);
}

/// A provider that reports no usage (rig turns a missing `usage` object into
/// zeros) is charged the estimate for every answer, never nothing; and a run
/// whose next case's prompt alone would use the tokens left ends
/// BUDGET_EXHAUSTED without asking it, building no model and spending nothing.
#[tokio::test]
async fn a_live_run_charges_unreported_usage_and_never_asks_a_prompt_it_cannot_afford() {
    let Some(mut fx) = support::sme_fx::fixture("a03-live-unreported").await else {
        return;
    };
    support::sme_fx::seed_domain(&mut fx).await;
    let ex = support::enterprise_setup(&fx).await;
    let (provider, model) = advertised("mock");
    let tenants = std::collections::HashSet::from([fx.tenant.tenant_id]);

    let dataset_id = eval_dataset(&fx, "live-unreported", 3).await;
    let (run_id, _) = queue_eval_for(
        &fx,
        "a03-live-unreported-q",
        dataset_id,
        20_000,
        &provider,
        &model,
    )
    .await;
    let silent = dsir::TestCompletionModel::with_usage(
        [
            rig::completion::AssistantContent::text("the answer"),
            rig::completion::AssistantContent::text("the answer"),
            rig::completion::AssistantContent::text("the answer"),
        ],
        vec![rig::completion::Usage::new(); 3],
    );
    let source = LiveSource::new(silent, Duration::ZERO, |_| "mock");
    let adapter = Arc::new(LiveModelAdapter::new(source.clone(), tenants.clone()));
    drive(&fx, &ex.worker_ctx, adapter, 60_000, 4).await;
    let run = eval_run(&fx, run_id).await;
    assert_eq!(run["state"], "COMPLETED");
    assert_eq!(run["cases_scored"], 3);
    let estimate: i64 = ["q:0", "q:1", "q:2"]
        .iter()
        .map(|q| failure_charge(q, EVAL_MAX_COMPLETION_TOKENS))
        .sum();
    assert_eq!(
        run["tokens"], estimate,
        "unreported usage is charged the estimate"
    );
    assert_eq!(source.builds.load(Ordering::SeqCst), 3);

    // 50 tokens cannot cover the instructions' estimate: nothing is asked.
    let tight = eval_dataset(&fx, "live-tight", 2).await;
    assert!(prompt_estimate("q:0") >= 50);
    let (tight_run, tight_job) =
        queue_eval_for(&fx, "a03-live-tight-q", tight, 50, &provider, &model).await;
    let source = LiveSource::new(three_answers(), Duration::ZERO, |_| "mock");
    let adapter = Arc::new(LiveModelAdapter::new(source.clone(), tenants));
    let reports = drive(&fx, &ex.worker_ctx, adapter, 60_000, 4).await;
    assert!(reports
        .iter()
        .all(|r| r.dead_lettered == 0 && r.retried == 0));
    let run = eval_run(&fx, tight_run).await;
    assert_eq!(run["state"], "BUDGET_EXHAUSTED");
    assert_eq!(run["cases_scored"], 0);
    assert_eq!(run["tokens"], 0);
    assert!(finished(&fx, tight_run).await);
    assert_eq!(source.builds.load(Ordering::SeqCst), 0);
    assert_eq!(job_detail(&fx, tight_job).await.0, "SUCCEEDED");
}

/// Insert a run in `state` with `max_tokens` and `tokens` spent, created
/// `created_hours_ago` and, when given, finished `finished_hours_ago`.
async fn backdated_run(
    fx: &Fx,
    dataset_id: Uuid,
    state: &str,
    max_tokens: i64,
    tokens: i64,
    created_hours_ago: i64,
    finished_hours_ago: Option<i64>,
) {
    let finished = finished_hours_ago.map_or_else(
        || "NULL".to_string(),
        |h| format!("NOW() - interval '{h} hours'"),
    );
    fx.harness
        .pool_conn()
        .await
        .execute_unprepared(&format!(
            "INSERT INTO {} (run_id, entity_id, dataset_id, provider, model, \
             max_cost_micros, max_tokens, max_cases, state, tokens, created_by_kind, \
             created_by_id, created_utc, finished_utc) VALUES ('{}', '{}', '{dataset_id}', \
             'mock', 'm', 1, {max_tokens}, 1, '{state}', {tokens}, 'USER', 'x', \
             NOW() - interval '{created_hours_ago} hours', {finished})",
            fx.tenant.table("agent_eval_runs"),
            Uuid::new_v4(),
            fx.entity_id,
        ))
        .await
        .expect("backdated run");
}

/// A workspace's eval runs share one token ceiling over a rolling 24 hours:
/// a queued or running run holds its whole `max_tokens` however old it is
/// (it can still spend them), a finished one counts what it spent while it
/// finished within the window, and a run that finished before the window
/// counts nothing. A queue past the ceiling is refused, and of two
/// concurrent queues that only fit one at a time exactly one passes.
#[tokio::test]
async fn a_workspace_cannot_queue_eval_tokens_past_its_daily_ceiling() {
    let Some(mut fx) = support::sme_fx::fixture("a03-ceiling").await else {
        return;
    };
    support::sme_fx::seed_domain(&mut fx).await;
    let _ex = support::enterprise_setup(&fx).await;
    let dataset_id = eval_dataset(&fx, "ceiling", 1).await;
    let ceiling = eval_daily_token_ceiling(None);
    assert_eq!(ceiling, MAX_EVAL_TOKENS);
    let refusal = format!("eval_tenant_ceiling:{ceiling}");

    // Finished before the window: the whole ceiling spent a day ago counts
    // nothing.
    backdated_run(
        &fx,
        dataset_id,
        "COMPLETED",
        MAX_EVAL_TOKENS,
        MAX_EVAL_TOKENS,
        26,
        Some(25),
    )
    .await;
    // Created before the window but finished inside it: its spend counts.
    backdated_run(
        &fx,
        dataset_id,
        "COMPLETED",
        2_000_000,
        1_000_000,
        30,
        Some(23),
    )
    .await;
    // Queued a day ago and never picked up: it still holds its envelope.
    backdated_run(&fx, dataset_id, "QUEUED", 3_000_000, 0, 25, None).await;

    // 4M held: 6M more fills the ceiling exactly.
    let err = try_queue_eval(
        &fx,
        "a03-ceiling-over-stale",
        dataset_id,
        6_000_001,
        "scripted",
        "a03-test",
    )
    .await;
    assert_eq!(err_code(&err), FORBIDDEN);
    assert_eq!(err_reason(&err), refusal);
    let (big, _) = queue_eval(&fx, "a03-ceiling-big", dataset_id, 6_000_000).await;

    // The whole ceiling is held.
    let err = try_queue_eval(
        &fx,
        "a03-ceiling-one",
        dataset_id,
        1,
        "scripted",
        "a03-test",
    )
    .await;
    assert_eq!(err_code(&err), FORBIDDEN);
    assert_eq!(err_reason(&err), refusal);

    // A finished run counts what it spent (nothing here), not its envelope.
    let version = row_version_of(&eval_run(&fx, big).await["row_version"]);
    cancel_eval_run(&fx.harness.registry, &fx.owner_ctx, big, version)
        .await
        .expect("cancel");
    let (_two, _) = queue_eval(&fx, "a03-ceiling-two", dataset_id, 2_000_000).await;

    // 6M held: two 3M queues fit one at a time.
    let (first, second) = tokio::join!(
        try_queue_eval(
            &fx,
            "a03-ceiling-a",
            dataset_id,
            3_000_000,
            "scripted",
            "a03-test"
        ),
        try_queue_eval(
            &fx,
            "a03-ceiling-b",
            dataset_id,
            3_000_000,
            "scripted",
            "a03-test"
        ),
    );
    let outcomes = [&first, &second];
    assert_eq!(
        outcomes.iter().filter(|r| r.is_ok()).count(),
        1,
        "exactly one concurrent queue fits"
    );
    let refused = outcomes.iter().find(|r| r.is_err()).expect("one refused");
    assert_eq!(err_code(refused), FORBIDDEN);
    assert_eq!(err_reason(refused), refusal);

    // 9M held: 1M more fits exactly, then nothing does.
    queue_eval(&fx, "a03-ceiling-last", dataset_id, 1_000_000).await;
    let err = try_queue_eval(
        &fx,
        "a03-ceiling-over",
        dataset_id,
        1,
        "scripted",
        "a03-test",
    )
    .await;
    assert_eq!(err_reason(&err), refusal);
}
