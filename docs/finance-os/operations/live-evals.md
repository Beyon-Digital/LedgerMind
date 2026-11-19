# Live model evals — operator runbook

Normative basis: requirement 5.2 of `.kiro/specs/ai-operator/requirements.md`
(Phase 2e-6). Code: `apps/core/src/finance/copilot/enterprise/live_adapter.rs`
(the adapter), `apps/core/src/finance/jobs/compose.rs` (`eval_adapter_for`,
the worker binding) and `evals.rs` (`queue_run`, the daily ceiling).

An eval run (`agent.eval.run.queue`) asks a model a registered dataset's
questions and scores the answers with the dataset's substring rules. By
default no model is bound: every run ends FAILED `eval_model_unbound` and its
job succeeds. Live evals call the platform's configured provider (the admin
console default, else `COPILOT_LM_PROVIDER`) and therefore spend real tokens.

## Turning live evals on

Set these on the `core-worker` deployment that should run evals, then restart
it (the worker reads them once at boot):

| Variable | Value | Effect |
| --- | --- | --- |
| `LEDGERMIND_EVAL_LIVE` | `1`, `true`, `yes` or `on` (any case) | binds the live adapter; any other value leaves evals unbound |
| `LEDGERMIND_EVAL_LIVE_TENANTS` | comma-separated workspace (tenant) UUIDs | only these workspaces' runs reach the provider |
| `FINANCE_WORKER_LEASE_MS` | at least `120000` | every case then gets the full 60 s timeout |

The lease is shared by every job type on that worker, so a longer lease slows
crash recovery for all of them. Either raise it on the one worker that runs
evals, or run a dedicated eval worker.

`LEDGERMIND_EVAL_TENANT_DAILY_TOKENS` is read by the API process when a run is
queued (default 10000000; an unset, blank or non-positive value uses the
default).

## Why a run ended FAILED

The run's `summary.reason` names the cause; the job itself succeeds, so
nothing is retried or dead-lettered.

| Reason | Cause | Fix |
| --- | --- | --- |
| `eval_model_unbound` | `LEDGERMIND_EVAL_LIVE` is not on for the worker that ran the job | turn it on, if live evals are wanted |
| `eval_lease_too_short` | live is on but `FINANCE_WORKER_LEASE_MS` is below 120000 (the worker logs a warning at boot) | raise the lease |
| `eval_live_tenants_invalid` | `LEDGERMIND_EVAL_LIVE_TENANTS` holds something other than UUIDs (a warning at boot) | correct the list |
| `eval_live_not_enabled_for_tenant` | the workspace is not on the allowlist, or the job was queued before jobs carried the workspace | add the workspace and requeue |
| `eval_provider_unconfigured` | no platform provider resolves | configure one in the admin console |
| `eval_provider_mismatch` | the run's `provider` is not the kind `GET /api/v1/copilot/models` lists as `provider_id` (`mock`, `azure_openai` or `hosted`; an admin console OpenAI provider is `hosted`), including a provider changed while the run was in progress | requeue with the listed `provider_id` |
| `eval_model_not_in_catalog` | the run's `model` is not one the provider offers | requeue with a listed `model_id` |
| `eval_case_question_missing` | a case row has no question | re-register the dataset |
| `eval_model_build_failed` | the provider's settings cannot build a model | check the provider in the admin console |
| `eval_provider_failing:<kind>` | three cases in a row timed out or failed at the provider | check the provider's health |
| `eval_no_progress` | three slices in a row had no time for a case | raise the lease |

A refusal after the first slice keeps what earlier slices spent.

## Spend bounds

Prices are not modelled (owner decision 1, default): `cost_micros` stays 0,
so spend is bounded in tokens.

- Each case asks for at most 4096 completion tokens (and never more than the
  run has left) and sends no tools.
- An answer is charged the provider's reported total. A timeout or provider
  error is charged an estimate: a third of a token per prompt character plus
  the completion cap. The run's `max_tokens` therefore always binds.
- A workspace's runs of the last 24 hours share
  `LEDGERMIND_EVAL_TENANT_DAILY_TOKENS`: a queued or running run holds its
  whole `max_tokens`, a finished one what it spent. Queueing past the ceiling
  is refused with FORBIDDEN `eval_tenant_ceiling:<ceiling>`; concurrent queues
  of one workspace are serialized, so they cannot both use the same headroom.
- The admin console's AI usage page shows eval spend per workspace as its own
  series (2e-3, 2e-4).

## Checking a real provider

Container tests use a scripted provider and never touch the network. To check
a real one, run a worker with `LEDGERMIND_EVAL_LIVE=1`, a lease of at least
120000, the test workspace on `LEDGERMIND_EVAL_LIVE_TENANTS` and real
provider credentials; queue a small run (a few cases, a few thousand tokens)
with the `provider_id` and `model_id` from `GET /api/v1/copilot/models`, and
confirm it ends COMPLETED with `tokens` matching the provider's usage report.
