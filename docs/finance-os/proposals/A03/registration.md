# A03 — Registration & wiring request (controller applies)

Worker lane: `copilot` / A03 — controlled specialist-agent + automation
profiles. Branch `devin/a03-enterprise-agent` off
`finance-os/integration`. Everything below is the controller-side wiring
the lane cannot land itself (root router, `finance/copilot/mod.rs`,
worker handler registries, copilot registries are controller-owned).

## 1. Module wiring (single line)

`apps/core/src/finance/copilot/mod.rs` — add:

```rust
pub mod enterprise;
```

No other lib-side edits. The module is self-contained; every `crate::*`
path it uses already exists on `finance-os/integration` HEAD
(`db::{routing, DbRegistry}`, `errors`, `render`, `finance::{context,
authorization, commands, commercial, evidence, posting, receivables,
payables, settlements, reconciliation, reporting, workflow, jobs,
migration}`). Sibling access is `super::sme` only — the A02 module —
never `crate::copilot` registries.

Until this line lands, the module is exercised byte-identically via
`#[path]`-include in `tests-container/tests/finance_agent_enterprise.rs`
(the same self-verification pattern as `finance_agent_sme*.rs`).

## 2. Job-handler registration (controller-owned worker wiring)

The durable-automation + eval runtime rides P08. Wherever the worker's
`jobs::Registry` is built, add:

```rust
finance::copilot::enterprise::register_handlers(
    &mut registry,                                  // jobs::Registry
    Arc::clone(&db_registry),                       // Arc<DbRegistry>
    model_adapter,                                  // Arc<dyn evals::ModelAdapter>
);
```

- `handler::AUTOMATION_RUN` (`agent.automation.run`, version 1) —
  resolves the stored automation's `worker_principal_id` via
  `resolve_worker`, re-runs the profile gate on the stored action, and
  invokes `sme::invoke`. No effect executes: TOOL_READ actions produce
  the bounded Answer payload; TOOL_PREVIEW actions produce only the P10
  `action_previews` artifact (bound approval still required downstream).
- `handler::EVAL_RUN` (`agent.eval.run`, version 1) — drives
  `evals::run_eval` through the injected `ModelAdapter`. Production
  adapters are opt-in (§16.5); the substrate never calls a provider
  itself, and the run refuses to proceed without its declared envelope.

## 3. Dispatch sweep

`enterprise::dispatch_due(&Arc<DbRegistry>, &ResolvedExecutionContext,
limit)` is the scheduler entrypoint: claims due ACTIVE automations
(`FOR UPDATE SKIP LOCKED`), advances `run_seq`/`next_due_at`/
`runs_count`, and enqueues `agent.automation.run` jobs dedupe-keyed
`agent-automation:{automation_id}:{run_seq}` — all in one tenant tx, so
the emission journal is the `jobs` table. Run it under a
worker-resolved service-principal ctx (AUDIT_READ not required; routing
+ binding verification only). A periodic caller (cron, supervisor loop,
or the existing jobs runner cadence) supplies the trigger — the lane
deliberately ships no timer of its own.

## 4. Copilot tool-registry registration

Agent-profile invokes enter through
`enterprise::invoke(&DbRegistry, &ResolvedExecutionContext, profile_id,
mode, tool_id, &args)`. The four declared profiles are listed by
`enterprise::list_profiles()`:

| profile | tools | modes | ceiling |
|---|---|---|---|
| `agent.ap_specialist` | 6 (payables reads + `sme.preview_record_payment`) | ask/analyze/act | `party:read`, `payment:record`; PREVIEW; 50 items / 200 rows |
| `agent.ar_specialist` | 7 (receivable reads + `sme.preview_record_receipt`, `sme.preview_correct_document`) | ask/analyze/act | + `invoice:draft`, `bill:draft`; PREVIEW |
| `agent.close_assistant` | 10 reads + `sme.preview_confirm_match` | ask/analyze/act | `party:read`, `bank:match`; PREVIEW |
| `agent.controller_reviewer` | 10 reads only | ask/analyze | `party:read`; READ ceiling |

Profiles bind `ServicePrincipal` principals only; a user principal can
never run an agent-profile invoke. Registration = surface the profile
ids + metadata; the gate itself lives inside `invoke` and cannot be
bypassed by the registry layer.

## 5. Tenant migration allocation requested

`m20261004_000151_create_finance_agent_enterprise` (tenant_template;
`next_unallocated` is `000151` at current integration HEAD — `000150`
went to X04 while this lane was in flight — proposal files at
`docs/finance-os/proposals/A03/migrations/m20261004_0000ALLOCATE_*.{rs,sql}`).
Canonical SQL is byte-identical to
`apps/core/src/finance/copilot/enterprise/migrations/tenant.sql`
(`ddl::TENANT_DDL`). Idempotent `IF NOT EXISTS`; no
`CREATE INDEX CONCURRENTLY`.

Tables: `agent_automations`, `agent_eval_datasets`, `agent_eval_cases`,
`agent_eval_runs` + guard triggers (frozen identity columns, row_version
CAS) + provenance CHECK restricting eval datasets to the approved
vocabulary.

## 6. Legacy import source

Reads `ai_automation_definitions` (pre-existing table,
`m20260824_000104` era — NOT created by this lane). Import is
pull-only through `agent.automation.import`; nothing auto-imports.

## Wiring lines summary

| File | Change |
|---|---|
| `apps/core/src/finance/copilot/mod.rs` | `+ pub mod enterprise;` |
| worker `jobs::Registry` build site | `+ enterprise::register_handlers(&mut r, Arc<DbRegistry>, adapter)` |
| scheduler/sweep caller | `+ enterprise::dispatch_due(&registry, &worker_ctx, limit)` |
| tenant_template registry | `m20261004_000151_create_finance_agent_enterprise` |
