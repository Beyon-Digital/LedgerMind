# Migration operator runbook — expand → backfill → verify → activate

Audience: operators and the controller lane running per-tenant legacy
backfill for Finance OS (handoff §18). All commands below are
`finance::migration::service::*` calls executed through
`uow::execute` under an operator `ResolvedExecutionContext`
(member principal, entity scope). `run_backfill_once` is the batch
driver — call it from any leased worker loop; it claims
`migration.backfill.batch` jobs handler-scoped.

Per-tenant operation identity: `(entity_id, LEGACY_BACKFILL,
migration_key)` → one `migration_operations` row, `UNIQUE`-deduped.
Every step is a receipted command — the receipt log *is* the audit
trail.

## Preconditions

- Tenant schema provisioned; the P11 tenant migration applied (additive
  only — `migration_operations`, `migration_event_map`,
  `migration_parity_reports`, plus `principal_kind` widen to VARCHAR(24)).
- Legacy tenant tables (`events`, `chart_of_accounts`,
  `projected_ledger_entries`) present and readable in the tenant schema.
- `legal_entity_profile.migration_state` readable; starts `MAPPED`.
- An approver membership for the activation step (P10
  `approvals`/`any_member` spec or your org's approver spec).

## Phase 1 — open

`service::open_operation(registry, ctx, NewMigrationOperation {
migration_key, batch_size })`

- Idempotent: re-running adopts the existing row (replay receipt,
  `created:false`), never spawns a second operation.
- Stamps `plan_source_digest` — the ordered digest of retained event
  ids+bytes at plan time. `verify` later proves the source stream never
  moved.
- `batch_size` bounds every leased job; pick by tenant volume
  (hundreds–thousands is the safe band).

## Phase 2 — expand (additive only)

`service::expand_operation(registry, ctx, &operation_id)`

- Creates additive schema (this migration) + provisions the primary
  book via P07 `provision_primary_book` + fills fiscal-calendar gaps
  (MIGRATION fiscal years, OPEN periods) so legacy `value_date`s always
  land in an open period.
- Idempotent re-entry: any state past `PLANNED` returns
  `already_expanded:true` — safe to re-drive after a crash between
  steps (`completed_steps` records per-step progress).
- Moves profile `MAPPED → EXPANDED` and op `PLANNED → EXPANDED`, then
  enqueues the first `migration.backfill.batch` job.

Non-activated tenants are unaffected — new code tolerates the
pre-activation state everywhere; nothing reader-facing changes until
Phase 5.

## Phase 3 — backfill (bounded, resumable, crash-safe)

`service::run_backfill_once(registry, ctx, ClaimSpec { worker, limit,
lease_ms, max_inflight })` — one pass; loop it (cron / worker lane)
until `op.state == BACKFILLED`.

Per job: claim → run `migration.backfill.batch` as a command under the
operation's **ReplayContext** (the `migration-replay` service
principal, empty scope set — projection writes only, no outbox/webhook/
mail/payment/AI dispatch, enforced by `require_replay`) → fenced
finalize (`succeed`/`fail` under `(worker, fencing)`).

What each batch does inside one transaction per event:
- deterministic ids — `journal_identity(source_event_id)`,
  `line_identity(source_event_id, ordinal)` (P07 bridge mapping);
- writes `migration_event_map` (PK claim) + book projection atomically;
- commits `source_cursor`, counters, `batches_completed` on the op row.

**Zero-duplication guarantee:** the map row is the claim (PK), the
journal id is deterministic, and the batch command's epoch-free
idempotency key replays any duplicate drive. A crash mid-lane leaves
committed batches committed and uncommitted events unwritten — never a
partial or duplicated posting.

**Driver restart / redeploy:** call `service::resume_operation
(registry, ctx, &operation_id)`. It restores `resume_state`, bumps
`driver_epoch`, and enqueues the continuation. Stale-epoch jobs either
replay committed receipts or fail `batch_seq_stale` and dead-letter for
review — both are loud, neither duplicates work.

**Interpreting dispositions** (`migration_event_map.disposition`):
- `MAPPED` — book journal posted (`journal_id` set).
- `ACCOUNTED` — reference-data event folded into the ledger
  (e.g. `ACCOUNT_UPSERT`); no journal, by design.
- `UNSUPPORTED` — event type with no book semantics
  (`LEGACY_INVOICE_IMPORTED`, …). Preserved, counted, excluded from
  parity totals. Enrichment is a future domain lane.
- `NEEDS_REVIEW` — original detail missing (header-only rows).
  **Never invent history.** `detail` JSONB names what's missing;
  `digest::review_work_item_key(source_event_id)` is the stable key a
  review lane can claim.

## Phase 4 — verify

`service::verify_operation(registry, ctx, &operation_id)` — runs from
`BACKFILLED` (also `VERIFIED`/`FAILED` for re-verify).

Computes seven checks and records the report as a P09 evidence object
(cited by `migration_parity_reports.evidence_id`, `DERIVED_FROM` the
verify command's receipt):

1. `classified_rows_complete` — every source event has a map row.
2. `mapped_journals_projected` — every MAPPED row's journal exists.
3. `account_totals_exact` — FULL OUTER JOIN per-account NUMERIC text
   compare: book net == legacy `projected_ledger_entries` net.
4. `line_counts_match` — projected line cardinality matches legacy.
5. `no_orphaned_projections` — no book journal lacks a map row.
6. `source_stream_unchanged` — live `events` re-hash ==
   `plan_source_digest`.
7. `book_head_consistent` — book head == journal count.

PASS → op `VERIFIED`, profile `EXPANDED → VERIFIED`, report
`latest_parity_report_id`/`latest_parity_state` stamped on the op.
FAIL → op `FAILED` (`failure_code:'PARITY_FAIL'`), profile stays
`EXPANDED`, report kept as evidence. Read `checks` JSONB for the named
failing check + detail before re-driving.

**Forward repair after FAIL** — fix the legacy input (or classify the
mismatch as a real NEEDS_REVIEW gap), then re-run verify; a new report
row (`seq+1`) supersedes. Never hand-edit `book_*` or `migration_*`
rows — repairs happen through the same commands so receipts keep the
audit trail.

## Phase 5 — activate (approval-bound)

1. Request a P10 approval bound to the operation:
   `workflow::service::request_approval(registry, ctx, idem,
   NewApproval { operation: ACTIVATE_OPERATION, contract_version: 1,
   bound_digest: digest::activation_intent_digest(entity_id,
   operation_id, book_id), source_kind: "migration_operations",
   source_id: operation_id, source_version: op.version,
   approver_spec: <your spec>, book_id: None, … })`.
2. Approver decides: `workflow::service::decide_approval(registry,
   approver_ctx, idem, approval_id, Approve, reason)`.
3. `service::activate_operation(registry, ctx, &operation_id,
   &approval_id)` — envelope carries `approval_id`; inside the UoW
   `verify_binding` checks digest + entity/book scope + source_version,
   then profile `VERIFIED → ACTIVE`, op `VERIFIED → ACTIVATED`,
   `activated_command_id`/`activated_at` stamped, `consume_binding`
   burns the approval (single-use) and records `APPROVED_BY`.

Re-activation on an `ACTIVATED` op is a committed no-op.

## Phase 6 — rollback (pre-activation only)

`service::rollback_operation(registry, ctx, &operation_id)` — admits
`{PLANNED..VERIFIED, FAILED}` → `ROLLED_BACK` (terminal).

- Disables the capability surface (profile `→ MAPPED`), cancels every
  still-queued `migration.backfill.batch` job for the op (`CANCELLED`).
- **Never** deletes posted rows, truncates a projection, or drops a
  populated table — classified map rows and committed journals persist
  byte-for-byte.
- Post-rollback the tenant is exactly a pre-activation tenant; a fresh
  `open` resumes forward repair on the same operation row.

Post-`ACTIVATED` unwind is deliberately **not** offered — an activated
tenant is live; corrections are normal posting commands on the book,
not a migration rewind.

## Operator surfaces

- Operation state/counters: `migration_operations` (`state`,
  `resume_state`, `source_cursor`, `source_high_water`, `batches_completed`,
  `driver_epoch`, `failure_code`/`failure_reason`, `version`).
- Per-event classification: `migration_event_map`
  (`disposition`, `journal_id`, `detail`).
- Parity history: `migration_parity_reports` (`seq`, `state`, `checks`,
  `source_digest`, `projection_digest`, `evidence_id`) +
  `evidence_objects` for the P09 record.
- Lane health: `jobs` rows filtered to handler
  `migration.backfill.batch` (dedupe `migration-backfill:{op}:{epoch}:
  {seq}`); dead letters carry `safe_detail` + `action_hints`.
- Capability flag: `legal_entity_profile.migration_state`.

## Failure handling quick table

| Symptom | Where | Action |
|---|---|---|
| `FORBIDDEN operation_state:*` | any service call | re-read `migration_operations.state`; the command name states the required pre-state |
| `FORBIDDEN profile_state:*` | expand/activate | profile hasn't reached the required `migration_state` — run the missing phase |
| `FORBIDDEN replay_required` | driver | the batch command ran under an operator ctx — batches only run under the resolved ReplayContext |
| `FORBIDDEN approval_*` / `APPROVAL_*` | activate | binding digest/scope/version mismatch — re-request the approval against the current op version |
| `FAILED` + `PARITY_FAIL` | verify | inspect `latest_parity_report_id.checks`; forward-repair source or accept NEEDS_REVIEW, then re-verify |
| `IDEMPOTENCY_CONFLICT` / `batch_seq_stale` | driver | duplicate/stale-epoch drive — tolerated; ensure only the current epoch's jobs are being driven (resume if wedged) |
| `VERSION_CONFLICT lease_lost:*` | driver | another worker fenced the job — expected under multi-driver claims; ignore |
| `OUTCOME_UNKNOWN` | driver | batch outcome unproven — stop the lane, `resume_operation`, re-derive |
