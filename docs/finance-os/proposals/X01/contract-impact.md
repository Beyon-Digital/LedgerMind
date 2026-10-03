# X01 — Contract impact

## New commands (v1 contract, additive only)

All four run through `finance::commands::uow::execute` at
`contract_version = 1`, `posting = None`, gated `policy:manage`:

| Command | Purpose | Dedupe/identity |
|---|---|---|
| `controls.seed` | Seed the eight §15.1 builtin controls + default policy revision (effective 2026-01-01) — idempotent, no-op on re-seed | `control_definitions` identity = `derive_uuid(entity_id, control_key)`; upsert bumps `version` only on change |
| `controls.definitions.register` | Register/re-version one control definition + one threshold-policy revision | `control_id` digest-stable; `revision` = latest+1 when params change; rows are immutable (`params`, `revision`, `effective_from` frozen) |
| `controls.evaluate` | Evaluate one control (or every enabled one) at a cutoff; materialize findings + WorkItems; resolve absent priors | `evaluation_id` = `derive_uuid(command_id, control_id)` — replay of the same command produces the same evaluation row |
| `controls.alerts.acknowledge` | Human ack on a finding — NEVER a repair | `finding_id`-addressed; optional `snooze_secs` snoozes the linked WorkItem through the P10-legal `OPEN/IN_PROGRESS/SNOOZED → SNOOZED` edge |

## New read APIs (`audit:read` capability)

- `health(registry, ctx) -> ControlHealth` — per-control line: version,
  enabled, last verdict/reason, `last_evaluated_at`, `source_watermark`,
  `source_lag_secs`, open/acked finding counts, `generated_at`.
- `list_findings(query{state, control_key, limit}) -> Vec<json view>`
- `get_finding(finding_id) -> json view`
- `list_evaluations(control_key?, limit) -> Vec<json view>` — each row
  carries `policy_revision` + `control_version` + `inputs` (params,
  subjects, stats — "threshold policies explain results").
- `list_definitions() -> Vec<DefinitionView>` — typed registry rows with
  latest policy revision/effective-from.

## New tenant tables

`control_definitions`, `control_threshold_policies`,
`control_evaluations`, `control_findings` — additive only; no existing
table/column/trigger changes.

## Behavior guarantees (§15.1/§25 acceptance mapped)

- **Acknowledge ≠ repaired**: `ACKED` is a finding state only; a firing
  evaluation keeps producing the anomaly; resolution happens solely when
  a fresh source read omits the subject (`control_evaluated_clean`).
- **Ack-stability**: re-firing compares `metric.signature` — drift in
  observed counters (age_secs, counts) never un-acks; a *material* change
  (signature inequality) reopens ACKED→OPEN with `finding_version+1`.
- **No clean-on-stale**: precedence is `no_policy → source_missing →
  source_stale → evaluated`. Stale (`watermark lag > source_max_age_secs`,
  opt-in per policy) or absent source tables verdict `UNAVAILABLE` with
  the watermark + lag recorded — existing OPEN findings are preserved.
- **No anomaly-only autonomous financial effects**: evaluation writes
  ONLY `control_*` rows + P10 `work_items` (`CONTROL_FINDING` items) —
  proven by `x01_evaluation_writes_no_domain_state` which snapshots seven
  source tables byte-for-byte across a full firing run.
- **Dedupe**: `(entity_id, dedupe_key)` unique on findings; WorkItems
  dedupe through P10's own `(entity_id, dedupe_key)` surface.
  `dead-letter:<id>` is shared with P10's dead-letter projector —
  convergence by design. Re-fires never mint a second item.
- **Terminal-item refire**: P10's transition guard freezes
  RESOLVED/DISMISSED/SUPERSEDED rows. When a linked item went terminal
  while the anomaly still fires, the materializer rotates the dedupe key
  to `{dedupe}#v{finding_version}` and mints a superseding item — the
  alert never stays silent.
- **WorkItem source_version**: carries `finding_version` on reopen, so
  P10's `new > old` reopen path reuses the same row while it is
  non-terminal.

## Backward compatibility

Purely additive — no changes to existing commands, events, tables, or
scopes. `audit:read`/`policy:manage` reuse the existing capability
vocabulary (`audit:read` effective through `ledger:read` scope;
`policy:manage` through `workspace:write` — role-filtered base sets).
