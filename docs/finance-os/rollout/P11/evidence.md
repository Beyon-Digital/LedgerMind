# P11 evidence — resumable legacy backfill + compatibility activation

Worker lane `migration-controller` / branch `devin/p11-migration` off
`finance-os/integration` @ `d80d55c`.

## Gates run (from `apps/core`, `CARGO_INCREMENTAL=0`, one cargo process at a time)

| Command | Result |
|---|---|
| `cargo test` (default suite) | **160 passed / 0 failed / 0 ignored** — unchanged from P10 baseline (the migration module is not yet wired into `lib.rs`; it compiles only inside the `#[path]`-include shim) |
| `cargo test --manifest-path tests-container/Cargo.toml` | **188 passed / 0 failed / 0 ignored** — every suite incl. `finance_migration` 8, `schema_diff`, `reads`, `perf_bench`, `db_routing`, plus all prior finance suites |
| `cargo clippy --all-targets -- -D warnings` | clean |
| `cargo clippy --manifest-path tests-container/Cargo.toml --all-targets -- -D warnings` | clean |

Engine: real Postgres 15 (testcontainers via the P02 harness) — zero
skipped tests, no sleeps; the kill/resume proof uses the deterministic
claim/commit ordering of the leased-job lane, not timing.

## What the suite proves (all on real Postgres)

`tests-container/tests/finance_migration.rs` — 8 `#[tokio::test]`
integration cases, seeded legacy fixture (3 chart accounts, 7 retained
`events` rows: 2 `ACCOUNT_UPSERT`, 3 `BOOK_JOURNAL_ENTRY` balanced
journals, 1 header-only journal → NEEDS_REVIEW, 1 `LEGACY_INVOICE_IMPORTED`
→ UNSUPPORTED) plus matching `projected_ledger_entries` rows. Table
contents asserted through SQL, not mocks. The module is consumed exactly
the way prior lanes verified unwired modules: `#[path]`-include +
`core_lib::finance::*` shims — the same code ships untouched once the
controller adds `pub mod migration;`.

### §18.1 expand → backfill → verify → activate

- **fresh_tenant_expand_backfill_verify_activate** — the full golden
  path: `migration.open` (deterministic op id, profile `MAPPED`) →
  `migration.expand` (book provisioned idempotent, fiscal calendar gaps
  filled, profile `EXPANDED`, state `EXPANDED`) → job enqueued + driven
  through P08 (`QUEUED → LEASED → SUCCEEDED`, each batch a receipted
  command) → state `BACKFILLED`, counters `processed=7 / mapped=3 /
  accounted=2 / unsupported=1 / needs_review=1` → `migration.verify`
  records a PASS parity report as a P09 evidence object (provenance edge
  to the command receipt) and flips profile `VERIFIED` → approval-bound
  `migration.activate` flips profile `ACTIVE`, state `ACTIVATED`,
  `activated_command_id`/`activated_at` stamped.
- **already_migrated_rerun_is_noop** — re-`open` on the same
  `(entity, LEGACY_BACKFILL, migration_key)` adopts the existing row
  (replayed receipt, same `operation_id`, no second row, `VERIFIED`
  state untouched); re-`expand` on a post-Expanded op is a committed
  no-op (`already_expanded: true`); re-`verify` appends a fresh report
  (`seq` increments) rather than duplicating.

### §18.1.4 interrupted backfill resumes without duplicated postings

- **interrupted_backfill_resumes_without_duplicated_postings** — driver
  stopped mid-lane (job still `LEASED`, lease not yet expired); the op
  keeps `source_cursor`/counters at the committed boundary.
  `migration.resume` bumps `driver_epoch` and enqueues the continuation
  under a NEW dedupe key, while the batch command's epoch-free
  idempotency key `migration:{op}:batch:{seq}` makes a stale-epoch
  claimant replay the existing receipt — after resume the lane drains to
  `BACKFILLED` with `book_journals` exactly 3 (no doubles),
  `migration_event_map` exactly 7 rows (PK-unique claim), and every
  `journal_id` in the map equals `digest::journal_identity
  (source_event_id)` — dedupe by deterministic mapped ids, never by
  "skip if exists" guesses.

### §18.1.5 per-tenant parity report

- **parity_report_correctness_on_seeded_legacy** — PASS report with all
  seven checks green: `classified_rows_complete` (every source event has
  a map row), `mapped_journals_projected` (every MAPPED row's journal
  exists on the book), `account_totals_exact` (FULL OUTER JOIN
  per-account NUMERIC text compare — book net == legacy
  `projected_ledger_entries` net for the mapped set),
  `line_counts_match`, `no_orphaned_projections` (no book journal lacks
  a map row), `source_stream_unchanged` (re-hashed retained event bytes
  equal the plan-time digest — migration never touched source),
  `book_head_consistent` (book head == journal count). The report row is
  a P09 evidence object carrying `source_digest` +
  `projection_digest` + checksum over the evaluated checks, cited by
  `migration_parity_reports.evidence_id`.

### §18.1.6 activation gating

- **activation_gated_on_verified_state_and_pass_parity** — deny
  pre-verify (`BACKFILLED`, not `VERIFIED` → FORBIDDEN
  `operation_state:BACKFILLED`, profile still `EXPANDED`); deny with a
  failing parity (seeded drift → op `FAILED`, profile stays `EXPANDED`);
  deny without binding (no `approval_id`, or approval bound to a
  different operation digest → FORBIDDEN, `APPROVAL_*` vocabulary);
  grant only with verify-PASS + binding → single flip, idempotent
  re-entry (`ACTIVATED` op re-activates as a committed no-op).

### §18.2 replay discipline

- **replay_context_is_projection_only** — the resolved `ReplayContext`
  resolves to principal kind `SERVICE_PRINCIPAL` with a membership whose
  scope set is EMPTY (`capabilities == []`); dispatching a
  `migration.backfill.batch` envelope under the *operator* ctx is
  FORBIDDEN by `require_replay` — only the replay principal may drive
  batches, and the replay principal has zero capabilities to dispatch
  outbox/webhook/mail/payment/AI work — §18.2 (b)(c) enforced at the
  command fence, not by convention.

### §18.4 rollback (non-destructive)

- **rollback_disables_without_destroying** — after batch-1 commits
  (2 events classified), `migration.rollback` marks the op
  `ROLLED_BACK`, clears capability (`legal_entity_profile.
  migration_state` reset to `MAPPED`), and cancels the still-queued
  batch jobs (`job_state → CANCELLED`); classified rows in
  `migration_event_map` and committed book postings are byte-identical —
  no deletes, no truncates, no drops. Re-`open` after rollback adopts
  the row and resumes forward repair.

### Deterministic identity

- **deterministic_id_mapping_stability** — same `(entity, kind,
  migration_key)` → same `operation_id` across replays; same
  `source_event_id` → same `journal_id`; same `(source_event_id,
  ordinal)` → same line ids; `digest::journal_identity` is exactly the
  P07 `bridge.rs` mapping (reused, not forked) — proved by posting the
  same events twice across two operations and asserting byte-equal
  book-side ids.

## Interop seams exercised

- `uow::execute` for every mutation — open/expand/verify/activate/
  rollback/resume and every backfill batch carry `CommandReceipt`s;
  receipt `result` payloads carry the op snapshot + batch counters.
- P08 jobs: `ClaimSpec`-bounded claims on handler
  `migration.backfill.batch`, epoch-scoped job dedupe keys, fenced
  `succeed`/`fail` finalize, `CANCELLED` sweep on rollback, dead-letter
  path preserved for unclaimed failures.
- P09 evidence: parity reports recorded as evidence objects with a
  `DERIVED_FROM` edge to the verify command's receipt; activation adds
  the `APPROVED_BY` edge.
- P10 workflow: `request_approval` + `decide_approval` + `verify_binding`
  + `consume_binding` — approval binds
  `activation_intent_digest(entity_id, operation_id, book_id)`.
- P07 posting: `provision_primary_book` (idempotent) and the bridge's
  deterministic `journal_identity` mapping — no forked mapping code.
- P03 resume pattern: `state`/`resume_state`/`completed_steps`/
  `driver_epoch`/`version` ledger shape follows
  `provisioning_operations`.

## Upstream defect surfaced (controller-visible)

`command_receipts.principal_kind` and `command_audit_events.
principal_kind` are `VARCHAR(16)` in the P06 tenant DDL — too small for
`SERVICE_PRINCIPAL` (17 chars) once service-principal commands write
receipts. Rather than touching controller-owned `commands/migrations/
tenant.sql`, the widen is folded into this lane's own proposed
migration as an additive `ALTER COLUMN … TYPE VARCHAR(24)` (matching
the catalog's `authorization_claims.principal_kind` convention).
Documented here so the controller lands it knowingly.

## Known gaps (controller-visible, by design)

- The driver (`run_backfill_once`) is a library call — wiring it to a
  scheduled worker/cron lane is controller/runtime work; the lane is
  claim-safe under any number of concurrent drivers.
- `LEGACY_INVOICE_IMPORTED` and other unsupported event types are
  preserved and explicitly classified (`UNSUPPORTED`, kept in the map,
  counted on the op, and excluded from parity projection totals) —
  enriching them into real postings is a future domain lane, never
  fabricated here.
- No `global_catalog` migration needed (tenant-only); tenant_template
  proposal requests allocation **000121**.
