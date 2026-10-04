# A03 — Contract impact

## New command types (all `policy:manage`, contract_version 1)

| operation | payload | result | effect_kind |
|---|---|---|---|
| `agent.automation.register` | name, profile_id, worker_principal_id, book_id, schedule_kind, schedule, action_kind, action, approval_mode, max_runs | automation row (NEEDS_REVIEW) + deduplicated | `agent_automation` |
| `agent.automation.activate` | automation_id, expect_version | automation row (ACTIVE) | `agent_automation` |
| `agent.automation.suspend` | automation_id, expect_version | automation row (SUSPENDED) | `agent_automation` |
| `agent.automation.disable` | automation_id, expect_version | automation row (DISABLED) | `agent_automation` |
| `agent.automation.cancel` | automation_id, expect_version | automation row (CANCELLED) + jobs cancel-requested | `agent_automation` |
| `agent.automation.import` | definition_id, profile_id, worker_principal_id, book_id | automation row (NEEDS_REVIEW\|DISABLED) + deduplicated | `agent_automation` |
| `agent.eval.dataset.register` | name, provenance, fixture_hash, approved_by_*, case count | dataset row + case_count | `agent_eval_dataset` |
| `agent.eval.run.queue` | dataset_id, profile_id?, provider, model, max_cost_micros, max_tokens, max_cases | run row (QUEUED) + job_id | `agent_eval_run` |

All ride `uow::execute` — journaled receipts + business ids + effects,
byte-exact idempotent replay, `IDEMPOTENCY_CONFLICT` on divergence.

## New job handlers

| handler | version | input |
|---|---|---|
| `agent.automation.run` | 1 | `{automation_id, run_seq, action_kind, tool_id, args}` |
| `agent.eval.run` | 1 | `{run_id}` |

Dedupe keys: `agent-automation:{automation_id}:{run_seq}` and
`agent-eval:{run_id}` — the P08 jobs table is the canonical run journal.

## Read surfaces (audit:read)

`get_automation`, `list_automations`, `automation_jobs`,
`get_eval_dataset`, `get_eval_run`, `list_profiles` — plain
tenant-scoped reads; no command journal entries.

## Error vocabulary (maps onto contracts/v1/error-vocabulary.md)

`FEATURE_UNAVAILABLE`: `unknown_profile:*`, `unknown_tool:*`,
`dataset_missing`, `automation_missing`, `missing_capability:*` (as
capability absence on the resolved worker).

`FORBIDDEN`: `profile_principal_denied`, `profile_tool_denied`,
`profile_effect_denied`, `profile_mode_denied`,
`profile_capability_denied`, `profile_budget_exceeded`,
`args_invalid:limit`, `automation_unmapped`, `automation_terminal`,
`automation_inactive`, `schedule_invalid:*`, `action_invalid:*`,
`eval_provenance_denied`, `eval_cap_required`,
`eval_cap_exceeded:*`, `eval_running`, `eval_dataset_required`,
`capability:*` (command/read surfaces).

`RETRYABLE_CONFLICT` / `VERSION_CONFLICT` / `DEPENDENCY_UNAVAILABLE`:
unchanged semantics — version CAS and storage failures.

## No changes to existing contracts

- `sme.*` tool contracts: untouched — the profile gate is an outer
  subtractive layer; every check can only narrow what the contract
  gate allows. No tool id, schema, capability, or bound changed.
- Command/preview/approval path: untouched — previews are still
  `action_previews` artifacts requiring bound approval; this lane adds
  no execution entrypoint.
- `jobs`/P08 rows: unchanged schema; new rows carry the lane's handler
  names under the existing typed-queue contract.
- REST/GraphQL perimeter: no surface changes proposed by this lane.
