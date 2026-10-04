# O05 — Contract impact

New typed commands under the `projects.*` namespace, all flowing through
`commands::uow::execute` (receipt + effects + audit + outbox staged in the
same tx). `contract_version: 1` everywhere. `posting` is `None` on every
envelope — this lane never writes journals; money stays a labeled fact.

## Command → capability map

| command_name | capability | Notes |
|---|---|---|
| `projects.cost_center.create` | `policy:manage` | |
| `projects.project.create` | `policy:manage` | registers `PROJECT:{code}` dimension value + dimension set |
| `projects.project.transition` | `policy:manage` | lifecycle moves per guard matrix |
| `projects.milestone.create` | `policy:manage` | |
| `projects.milestone.transition` | `policy:manage` | PENDING→REACHED/CANCELLED |
| `projects.budget.create` | `policy:manage` | single authority per (project,name) |
| `projects.budget.close` | `policy:manage` | blocks while stages non-zero |
| `projects.commitment.create` | `bill:draft` | |
| `projects.commitment.submit` | `bill:draft` | |
| `projects.commitment.commit` | `bill:approve` | the overspend gate (HARD rejects, SOFT reports) |
| `projects.commitment.consume` | `bill:approve` | committed → accrued step |
| `projects.commitment.release` | `bill:approve` | headroom returns |
| `projects.commitment.cancel` | `bill:draft` | |
| `projects.time.create` | `bill:draft` | DRAFT row — no money columns populated |
| `projects.time.price` | `journal:adjust` | write-once stamp under an APPROVED rate version |
| `projects.time.transition` | `bill:approve` | DRAFT→APPROVED→PRICED matrix |
| `projects.entry.mark_billed` | `invoice:issue` | called by downstream billing lanes |
| `projects.cost.create` | `bill:draft` | dedupe-keyed |
| `projects.cost.transition` | `bill:approve` | RECORDED→APPROVED/CANCELLED |
| `projects.rate_profile.create` | `policy:manage` | |
| `projects.rate_profile.retire` | `policy:manage` | |
| `projects.rate_version.create` | `policy:manage` | effective-dated lines |
| `projects.rate_version.transition` | `policy:manage` | APPROVE enforces window non-overlap |
| `projects.recurring.create` | `policy:manage` | born ACTIVE with spec v1 |
| `projects.recurring.transition` | `policy:manage` | SUSPEND/RESUME |
| `projects.recurring.add_version` | `policy:manage` | prospective only |
| `projects.recurring.cancel` | `policy:manage` | IMMEDIATE / PERIOD_END effective rules |
| `projects.recurring.renew` | `policy:manage` | consumed renewal credits |
| `projects.recurring.scan` | `policy:manage` | materializes occurrences + enqueues jobs |
| `projects.recurring.generate` | `invoice:draft` or `bill:draft` | manual/repair path of the job handler |
| `projects.recurring.repair` | `policy:manage` | FAILED→PENDING + re-enqueue |
| `projects.recurring.usage` | `bill:draft` | METERED usage, dedupe-keyed |
| `projects.wip_policy.create` | `policy:manage` | born ACTIVE, versioned by code |
| `projects.wip_policy.retire` | `policy:manage` | |
| `projects.wip.evaluate` | `journal:adjust` | labeled EVALUATION row |
| `projects.wip.recognize.request` | `journal:adjust` | bound P10 approval |
| `projects.wip.recognize` | `journal:adjust` | verifies + consumes the bound approval |
| `projects.driver.create` | `policy:manage` | FIXED_WEIGHTS targets validated |
| `projects.driver.retire` | `policy:manage` | |
| `projects.allocation.run` | `journal:adjust` | dedupe per (driver,source_ref); exact largest-remainder |
| `projects.pnl` | `report:export` | labeled posted/committed/forecast buckets |
| `projects.pnl.worker` | `audit:read` | worker-level detail — the privacy gate |

## Job handlers (P08 substrate)

- `projects.recurring.generate` v1 — dedupe_key
  `projects-recur-gen:{template_id}:{occurrence_key}`; a retried job
  converges on the same draft (occurrence UNIQUE +
  `draft_header_id` write-once). `max_attempts: 8`. Failure-class
  mapping: `RETRYABLE_CONFLICT`/`DEPENDENCY_UNAVAILABLE` → Retryable;
  everything else → Permanent + `FAILED` occurrence state.

## Invariants enforced (DB + command level)

- **No overspend (HARD)**: commitment commit draws `available → committed`
  under the budget row lock; `remaining < amount` on a HARD budget rejects
  with `budget_denied` (recorded `BUDGET_DENIED` commitment event). SOFT
  budgets draw and report negative headroom.
- **Time ≠ money**: `proj_time_entries` have no money columns until
  `price` stamps `rate_profile_id`/`rate_version_no`/
  `unit_price`/`priced_amount` under an APPROVED version — write-once (row guard refuses a second stamp).
- **Occurrence-key dedupe**: `proj_recur_occurrences` UNIQUE
  (entity,template,occurrence_key) — generation converges on the same
  draft under retry.
- **Prospective versioning**: template/rate versions price by
  effective-date resolution; `GENERATED` occurrences are guard-frozen.
- **P&L labeled buckets**: posted (ISSUED headers linked via generated
  drafts + priced/billed facts), committed (open commitments + committed
  stage), forecast (scheduled occurrences + WIP) — separately labeled,
  never blended.
- **Bound approvals**: APPROVAL_INTENT occurrences mint P10 approvals
  bound by digest to `{template,occurrence,amount,kind}`; WIP RECOGNITION
  verifies+consumes a bound approval (`approval:verify_binding` +
  `consume_binding`) — unapproved or foreign approvals fail closed.
- **Privacy**: `projects.pnl.worker` requires `audit:read`; all money is
  `Monetary_String`/`NUMERIC(28,4)` via `render::format_money` — no binary
  float anywhere.

## Dedupe/idempotency keys

| surface | key |
|---|---|
| cost entry | `dedupe_key` per caller (spec-supplied) |
| usage | `usage_key` per (template,period,usage) |
| occurrence | `occurrence_key` = period-start `YYYY-MM-DD` (+index) |
| generation job | `projects-recur-gen:{template_id}:{occurrence_key}` |
| allocation run | (driver_id, source_ref) UNIQUE |
| WIP evaluation | (entity,project,kind,as_of) UNIQUE |

## Effects vocabulary

`project`, `budget`, `commitment`, `time_entry`, `cost_entry`,
`rate_version`, `milestone`, `template`, `occurrence`, `draft`,
`approval`, `job`, `wip`, `driver`, `allocation` — `effect_kind` values
emitted on `command_effects` for downstream consumers.
