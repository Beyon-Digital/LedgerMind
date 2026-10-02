# P10 registration — shared-surface needs

Worker lane `workflow` / resource `workflow-kernel`. This lane touched ONLY
its allowed paths (`apps/core/src/finance/workflow/*`,
`apps/core/tests-container/tests/finance_workflow.rs`,
`docs/finance-os/proposals/P10/*`); the items below are the shared-surface
hooks the controller applies at integration.

## 1. Module wiring (controller-owned)

`apps/core/src/finance/mod.rs` — add one line (alphabetical, after
`posting`, last):

```rust
pub mod workflow;
```

Current file content is
`pub mod authorization|commands|context|evidence|identity|jobs|posting;`
— `workflow` sorts last.

(`pub mod finance;` in `apps/core/src/lib.rs` already exists — no lib.rs
change needed.)

Until that line lands, `finance::workflow` is not part of `core_lib`'s
public API. The container suite
(`tests-container/tests/finance_workflow.rs`) `#[path]`-includes the
module's leaf files and declares crate-path shims (`mod db`, `mod errors`,
`mod finance { context, authorization, commands, jobs, evidence }`
re-exporting `core_lib` items), so `crate::`/`super::` references inside
the module resolve to the identical concrete types the post-wiring build
sees — the tested bytes are the same.

**Serde-free constraint:** like P08/P09, the module deliberately uses no
`serde` derives — `tests-container` has `serde_json` but not `serde` in
its `[dependencies]` (controller-owned). Receipt `result` payloads are
hand-encoded via `serde_json::json!`.

## 2. Tenant migration (controller-owned allocation)

Proposed migration:
`docs/finance-os/proposals/P10/migrations/m2026MMDD_0000ALLOCATE_create_workflow_tables.{rs,sql}`
— the `.sql` is byte-identical to
`apps/core/src/finance/workflow/migrations/tenant.sql` (also
`include_str!`'d by `workflow::ddl::WORKFLOW_TENANT_DDL`, which is what
the container suite executes).

Controller steps:

1. Allocate the next tenant_template revision id (`next free: 000120` per
   dispatch — verify, don't assume).
2. Rename both files to `m<date>_<id>_create_workflow_tables.{rs,sql}`
   under `apps/core/migrations/tenant_template/src/`; update the
   `include_str!` filename to match.
3. Register `mod m<...>;` + the `Migration` impl in
   `tenant_template/src/lib.rs` (controller-owned) and bump
   `docs/finance-os/migrations.json` head + `baseline.json` tenant head.

Creates, in the tenant schema (names unqualified — `search_path` scoped):

- enums `policy_effect` (`ALLOW`,`DENY`,`REQUIRE_APPROVAL`),
  `policy_set_status` (`DRAFT`,`ACTIVE`,`RETIRED`), `approval_state`
  (`REQUESTED`,`APPROVED`,`REJECTED`,`EXPIRED`,`REVOKED`),
  `approval_step_decision` (`APPROVE`,`REJECT`), `work_item_status`
  (`OPEN`,`IN_PROGRESS`,`BLOCKED`,`SNOOZED`,`RESOLVED`,`DISMISSED`,
  `SUPERSEDED`), `action_preview_status` (`VALID`,`EXECUTED`,`STALE`,
  `EXPIRED`) — all wrapped in `DO $$ … EXCEPTION WHEN duplicate_object`;
- `policy_sets` — one revision is one immutable rule-set identity
  (`UNIQUE(entity_id,name,revision)` + partial-unique one-ACTIVE index);
- `policy_rules` — append-only allowlisted conditions
  (`UNIQUE(policy_set_id,rule_key)`, `UNIQUE(policy_set_id,ordinal)`);
- `policy_decisions` — the recorded evaluation ledger (deterministic
  `decision_id`, `input_hash`, `matched_rules`, `explanation`,
  `command_id` cite);
- `approvals` — the bound authority (`UNIQUE(entity_id,operation,
  bound_digest,request_nonce)`; `consumed_command_id` single-use);
- `approval_steps` — append-only per-actor decisions
  (`UNIQUE(approval_id,actor_membership_id)`, `UNIQUE(approval_id,seq)`);
- `work_items` — durable attention rows with the P08 lease triple and
  `UNIQUE(entity_id,dedupe_key)`;
- `action_previews` — the materialized plan (`dedupe idx` on
  entity/membership/command_type/bound_digest/auth_version/attempt_no);
- trigger functions `workflow_append_only` (on `policy_rules`,
  `policy_decisions`, `approval_steps`), `workflow_policy_set_guard`,
  `workflow_approval_guard`, `workflow_work_item_guard`,
  `workflow_preview_guard` — frozen identity/binding columns, legal
  transitions, `row_version+1` — all `CREATE OR REPLACE` + `DROP TRIGGER
  IF EXISTS` before create for byte-identical re-application.

No catalog-side migration is proposed (workflow is per-tenant only; the
`global_catalog` id `000005` is not needed).

## 3. Domain-lane integration seams (no files changed here — guidance)

- The `workitems` outbox channel is already emitted by P08's dead-letter
  path (`substrate.dead_lettered`); `workflow.workitems.sync_dead_letters`
  drains it — when P10 is wired, the Copilot/attention adapters claim
  `work_items` rows, not outbox deliveries.
- Domain lanes bind approvals by passing `approval_id` +
  `policy_revision` on `CommandEnvelope` (fields already exist since
  P06) — call `workflow::approval::verify_binding` inside the handler
  BEFORE the business write, and `workflow::preview::verify_fresh` for
  preview-executed commands; `service::execute_bound` is the reference
  implementation (§17.3).
- `policy::evaluate_and_record` inside a handler UoW gives the recorded,
  explainable decision for commands whose `policy_revision` is pinned on
  the envelope.
