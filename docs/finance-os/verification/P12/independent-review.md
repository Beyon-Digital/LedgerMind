# P12 — Independent review: lane proofs + reconciliation audit

The gate's real value: do the merged lanes' claimed proofs actually prove
what they claim? The reviewer read the test source (not just the lane's
`evidence.md`) for a sample of each lane's critical invariants, checked the
four reconciliation decisions recorded in `TASKS.md` against the merged
code, and scanned for §19.5 manufactured-green patterns.

## 1. Test-code audit — are the assertions real?

### P02 — test harness (`finance_harness/*`)

- `finance_harness/barriers.rs` wraps `tokio::sync::Barrier` — races are
  **barrier-driven**, not sleep-driven. `RaceGate(n)` releases all workers
  at once; tests then assert winner counts.
- The Docker gate (`finance_harness/docker.rs::require_docker`) is a hard
  panic — `FINANCE-HARNESS-BLOCKED` — when `docker info` fails and
  `SKIP_DOCKER_TESTS` is unset; an explicit opt-out prints
  `FINANCE-HARNESS-SKIPPED … BLOCKED` on stderr. A skipped mandatory suite
  cannot silently report green. Verified: `SKIP_DOCKER_TESTS` was unset for
  the §22.3 run; all 188 container tests executed.
- `finance_harness_faults`/`_fixtures`/`_gate` (3+3+2) + `_race`/`_replay`
  (3+2) all passed in the reviewer's run — the substrate proves itself.

### P03 — identity + provisioning (`finance_identity{,_provisioning}`)

- `concurrent_same_key_converges` (provisioning): 8 tasks race the same
  idempotency key → asserts **identical** resolved ids AND **1** tenant row
  AND **1** operation row. Fails if the invariant breaks. Real.
- Directory tests exercise real catalog rows, not mocks.

### P04 — books/context (`finance_context`)

- `concurrent_period_overlap_rejected`: two independent pool connections
  race overlapping period ranges; serialization on the
  `book_calendar_guard` row yields `(ok, rejected) == (1, 1)` — either
  winner is valid but exactly one must win; also asserts half-open
  boundary semantics. Real serialization proof.

### P05 — authorization (`finance_authorization`)

- 14/14 executed. Claims linearize on the `entity_memberships` row lock
  (FOR UPDATE); revocation/mint serialization is asserted through the row
  set, not timing. Claim rows carry `membership_id` + `authorization_version`
  pins — one accepted command consumes the claim.

### P06 — commands/UoW (`finance_commands`, 21/21)

- `concurrent_same_key_submissions_linearize` (lines ~601–655):
  `RaceGate(4)` → `committed==1`, `replayed==3`, single `command_id`,
  handler `calls==1`, 1 event + 1 receipt. Linearization proven by counts.
- `killed_backend_mid_uow_leaves_nothing_and_recovery_is_truthful`
  (~line 869): kills the real backend with `pg_terminate_backend`, asserts
  **zero** partial rows and `resolve_outcome` → `None` (truthful unknown —
  not a fabricated commit or a fabricated abort).
- `mid_uow_failure_leaves_no_partial_state` (~786) and
  `ledger_semantic_failure_rolls_back_entire_uow` (~831): zero partial rows
  after failure. Atomicity is asserted on the durable row set.
- The only sleeps in the finance suite are **bounded lock-waiter polls**
  over `pg_stat_activity` (e.g. ~lines 1176–1195: 500×10 ms then panic) —
  detection loops waiting for a lock to appear, not timing races between
  assertions. Legitimate.

### P07 — posting kernel + legacy bridge (`finance_posting`, 14/14)

- `concurrent_posts_to_same_book_commit` (~827): 4 racing posts →
  `heads == [1,2,3,4]`, exact event/journal counts, ending balance
  `-400.0000`. Serial head-advance proven by exact sequence, not
  "eventually consistent".
- `posting_share_lock_blocks_close_for_update` (~891): a real FOR SHARE
  holder on the period guard blocks the FOR UPDATE close attempt (proven
  via `pg_stat_activity` wait event), then `PERIOD_CLOSED` is asserted.
- `legacy_bridge_projection_parity` (~961): kernel post vs
  `ledger::command::commit` on a second tenant produce identical
  normalized row sets modulo generated ids. Genuine legacy-parity proof.

### P08 — jobs (`finance_jobs`, 29/29)

- `competing_workers_claim_disjoint_jobs` (~619): two workers claim via
  SKIP LOCKED → **disjoint** id sets, 8 jobs total accounted. No overlap
  possible in the assertion itself.
- `expired_lease_reclaims_and_fencing_blocks_dead_owner` (~695): dead
  owner's fenced write → `VERSION_CONFLICT` `lease_lost:jobs:…` — fencing
  token compare actually enforced.
- `killed_backend_mid_finalize_reclaims_the_job` (~751): real backend kill
  mid-finalize; another worker reclaims through lease expiry. Outbox/inbox
  dedupe, dead-letter durability + resolution also asserted on rows.

### P09 — evidence (`finance_evidence`, 20/20)

- `cross_scope_references_fail_closed_without_leak` (~923):
  `e_foreign.code() == e_missing.code()` — a foreign-tenant reference
  returns the *same* error code as a nonexistent id. The no-oracle
  property is asserted directly; this is the correct fail-closed shape.

### P10 — policy/approval/WorkItem (`finance_workflow`, 11/11)

- `stale_preview_rejection_marks_and_denies` (~1833): performs a **real**
  `UPDATE entity_memberships SET authorization_version+1` after preview
  mint → commit denied `APPROVAL_STALE`, preview marked `status=Stale`,
  audit records `authorization_version_moved`. Version-pinning is
  exercised end-to-end, not simulated.

### P11 — migration operator (`finance_migration`, 8/8)

- `interrupted_backfill_resumes_without_duplicated_postings` (~801):
  batch-1 applied → `mark_failed` → resume (driver_epoch 1) → drain →
  **exactly** 1 journal / 1 event / 7 map rows. Crash-resume does not
  duplicate — the core correctness claim of the operator.
- `deterministic_id_mapping_stability` (~887): same input rows → identical
  mapped ids across runs. `activation_gated_on_clean_parity` refuses
  activation on dirty parity; `rollback` restores pre-expand state.

## 2. Reconciliation decisions (TASKS.md progress log) — verified in code

1. **P03/P04 `legal_entity` collision** — RESOLVED as recorded: P04's
   `m20261002_000114` owns `legal_entity_profile` (PK `entity_id`, NOT NULL
   `legal_name`, FK `primary_book_id`); P03 became
   `m20261002_000115_extend_legal_entity_profile_for_identity`, a registered
   ALTER adding `organization_id` + `legal_details` with `IF NOT EXISTS`.
   Registry order correct (114 < 115). Both orders converge per the
   migration's own doc-comment. ✓
2. **P05 idempotent DDL** — `authorization_claims` catalog migration uses a
   `DO $$ … EXCEPTION WHEN duplicate_object THEN NULL` block for the enum
   plus `IF NOT EXISTS` on table/indexes. Verified **byte-identical**
   between the module copy (`src/finance/authorization/migrations/
   catalog.sql`) and the registered migration
   (`m20261002_000004`). Canonical statement honored. ✓
3. **P07 deadlock fix** — `src/finance/posting/bridge.rs` takes
   `lock_accounts_sorted` = `SELECT … FOR UPDATE ORDER BY id` on the whole
   account set *before* `ledger::command::commit` (lines ~104–115/308–325),
   establishing the canonical lock order documented in P07's
   `contract-impact.md` §1. `concurrent_posts_to_same_book_commit` passed —
   the same test deadlocked before the fix. ✓
4. **P11 `principal_kind` widen** — `src/finance/migration/migrations/
   tenant.sql` 97–100 ALTERs **both** `command_receipts` and
   `command_audit_events` to `VARCHAR(24)`; registered SQL byte-identical to
   module SQL. `SERVICE_PRINCIPAL` (17) now fits. P06's module DDL +
   registered `000116` consistently declare `VARCHAR(16)` as the pre-widen
   snapshot — no divergence *between* P06 module and registered state; the
   widen lives only in P11 where it belongs. ✓

## 3. §19.5 manufactured-green scan

- `#[ignore]`/deleted assertions: **none** in `tests/` — 0 ignored tests in
  both cargo runs.
- `|| true`/`--force` style output laundering: none found in the finance
  harness or test paths.
- Sleep-driven races: **none** — every concurrency proof uses `RaceGate`
  (Barrier) or a bounded `pg_stat_activity` waiter-poll that panics on
  timeout. Header claims of "no sleeps" are *slightly* overstated (3
  bounded poll sites exist) but none is an assertion-by-timing — noting as
  a documentation nit, not a defect.
- Golden regeneration: none — `schema_diff` compares against the frozen
  `tests/golden/schema_*.json` captured pre-port; untouched by the merge.
- `#[path]`-include test pattern: `tests-container` compiles the same
  source bytes as the wired modules (verified: include lists cover the
  shipped files; `cargo test`/`clippy` on `core_lib` additionally compile
  the wired `finance::*` modules, so a missing include would surface as
  dead-code/compile drift, not silent divergence).
- Lane test-count claims vs executed: **all exact** (P02 13, P03 12, P04 7,
  P05 14, P06 21, P07 14, P08 29, P09 20, P10 11, P11 8 = 149 finance
  tests). No inflation.

## 4. Findings

**Non-blocking:**

- F1 (hygiene): `cargo fmt --check` fails on 51 files — 12 pre-existing
  non-finance (baseline undercounted as 8; tax/*, workspaces/http.rs,
  main.rs are also pre-baseline) + **39 finance/\*\*** files introduced by
  merged lanes (commands, evidence, identity, jobs/effects, migration,
  workflow — note authorization/context/posting are clean). Clippy is
  clean; no functional impact. Needs a dedicated fmt pass on the
  integration branch — recommend the controller run `cargo fmt` as a
  standalone chore commit so the §22.3 fmt gate can go green.
- F2 (nit): "no sleeps" claims in harness headers slightly overstated —
  3 bounded `pg_stat_activity` waiter-polls exist. All are detection loops
  that fail loudly on timeout; no action needed.

**Blocking: none.**

Every mandatory proof the reviewer sampled is real: barrier-driven races,
row-count/winner-count assertions that fail if the invariant breaks,
actual backend kills for recovery truth, real version bumps for staleness,
byte-identical module↔registered migrations, and a hard-fail Docker gate.
