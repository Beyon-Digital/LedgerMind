# HC10 evidence — cutover rehearsal matrix + recovery residuals (HC10-B)

Lane: `hc10b-cutover-rehearsal` off `finance-os-hard-cutover/integration`
(`a433534`). Suite: `apps/core/tests-container/tests/cutover_rehearsal.rs`
(8 tests, real PostgreSQL 11 via testcontainers on Docker 29.7.2 — zero
docker-skip; `SKIP_DOCKER_TESTS=0`).

## Coverage matrix — already-proven vs added

| Cell | Already proven (existing suites) | Added by this suite | Status |
|---|---|---|---|
| HC-T14 claim/heartbeat/lease/fencing/dead-letter/flood bounds | `worker_host.rs` (11 tests): lease fencing, expired-lease reclaim, heartbeat persistence, dead-letter listing/resolve, tenant-round-robin under a flooded tenant, schema-epoch gate, truthful parking | `spawned_host_processes_public_migration_chain` — a spawned `jobs::standard_host` (the documented hosted topology: standard_jobs + inbox + outbox + `MigrationBackfill` lane) drains the chain staged through `migration::service` ops (same handlers the public `migration.*` commands dispatch to — wire-level chain proven separately in `v2_operator_surface.rs`) — no drain-function calls; `kill_at_external_submission_keeps_provider_identity` — kill at the external-submission boundary | PASS |
| HC-T18 pooled upgrade, already-migrated noop, id mapping, parity | `finance_migration.rs` (13 tests): open→…→activate on the pool, re-issue noop, deterministic ids, seeded-legacy parity report | `silo_plane_full_upgrade_rehearsal` — the whole chain on ENTERPRISE_SILO (dedicated DSN), fence physically inside the silo DB, retired-fence denial on the silo plane; `unmigrated_and_unsupported_storage_refused_safely` — typed refusals for unmigrated DDL, provisioning tenants, unmapped ops | PASS |
| HC-T18 local/embedded storage | — | `local::embedded::LocalRuntime` **investigated**: `init_data_plane` runs the same `DbRegistry::from_settings` + `bootstrap` chain — the plane is REAL Postgres (postgresql_embedded) and the migration contract applies. BLOCKED on harness, not on code: the `local` feature is off in tests-container and the zonky binaries are absent on this box. Needs controller action (see Gaps) | BLOCKED (harness) |
| HC-T19 backfill-resume, restore rehearsal, replay adapter prohibition | `finance_migration.rs`: `interrupted_backfill_resumes_without_duplicates`, `rehearsed_backup_verifies`, replay-context adapter denial | `interrupt_resume_every_boundary_independently` — independent kill+`migration.resume` at **preflight, quiesce, expand, verify, activation** (5 cycles; backfill already proven); `tampered_recovery_set_fails_rehearsal` — clean set rehearses PASS, `jsonb_set`-corrupted `content_fingerprint` rehearses `REHEARSED_FAIL` | PASS |
| HC-T20 approval staleness | `finance_migration.rs`: `APPROVAL_STALE` on post-verify mutation | `concurrent_activators_exactly_one_lands` — two activators under distinct approval payloads raced on a `RaceGate`; exactly one `ACTIVATED`, loser fail-closed (`FORBIDDEN`/`IDEMPOTENCY_CONFLICT`), exactly one fence `RETIRED` | PASS |
| HC-T21 DB-level fence vs app flags | `finance_migration.rs`: `migration_write_fenced`/`migration_write_retired` trigger denials on `events`/`projected_ledger_entries` INSERTs (pool) | Same denials reproduced on **silo** (fence installed inside the silo DB) + `queue::claim`'s `UPDATE … lease` path denied in the QUIESCED window with the parked job's identity checkpointed in `migration_quiesced_work`; retry identity preserved on effect reclaim (`provider_idempotency_key` unchanged) | PASS |
| HC-T22 post-activation failure handling | — | `post_activation_failure_forward_recovery` — canonical write → `pg_terminate_backend` mid-transaction → nothing partial persisted → re-issued canonical write commits → all `command_receipts` retained SUCCEEDED → `migration.rollback` `FORBIDDEN:activated_operation` → retired fence still denies old writer | PASS |
| v2 routing/auth surface | `infrastructure_gate.rs` (mounted router 401/GraphQL-errors/CORS) + HC08 `migration.*` commands mounted at `/api/v2/finance/commands/migration.*` | Not re-proven (already covered) | PASS |

## Verified results

| Check | Command | Result |
|---|---|---|
| Compile | `CARGO_INCREMENTAL=0 cargo check --manifest-path tests-container/Cargo.toml --test cutover_rehearsal` | PASS (0 errors) |
| Clippy | `CARGO_INCREMENTAL=0 cargo clippy --manifest-path tests-container/Cargo.toml --all-targets -- -D warnings` | PASS (0 warnings) |
| Format | `rustfmt --edition 2021 tests-container/tests/cutover_rehearsal.rs` | clean |
| Suite | `SKIP_DOCKER_TESTS=0 CARGO_INCREMENTAL=0 cargo test --locked --manifest-path tests-container/Cargo.toml --test cutover_rehearsal` | **8 passed / 0 failed / 0 ignored** in 4.6s |

Per-test outcomes (final run, real `postgres:11-alpine` container, silo DBs
`fin_silo_<run>_<seq>` created on the same container):

- `silo_plane_full_upgrade_rehearsal` — open→backup→preflight→quiesce→expand
  →(drain)→verify→approve→activate on ENTERPRISE_SILO; `migration_fences`
  `QUIESCED` inside the silo DB; `migration_write_fenced` pre-activation and
  `migration_write_retired` post-activation denials on the silo plane;
  `legal_entity_profile.migration_state = 'ACTIVE'`; 7 legacy events mapped;
  canonical-stamped insert admitted post-cutover. **PASS**
- `spawned_host_processes_public_migration_chain` — the migration chain
  (staged via `migration::service` ops; the mounted `migration.expand`
  command dispatches to the same handler) staged ≥1
  `migration.backfill.batch` job (`QUEUED`); spawned `standard_host` (`hc10b-w1`, poll 50ms) drove the op to
  `BACKFILLED` (passes ≥1), wrote 7 `migration_event_map` rows, left 0 open
  jobs, 0 dead_letters, ≥1 `worker_heartbeats` row. **PASS**
- `kill_at_external_submission_keeps_provider_identity` — host-A claimed and
  dispatched (`Submitted → prov-sub-1`), lease expired (dead-worker state),
  host-B re-drove to `CONFIRMED` under the SAME `provider_idempotency_key`,
  2 dispatches, 0 dead_letters. **PASS**
- `interrupt_resume_every_boundary_independently` — `mark_failed`-class
  kill + `migration.resume` at PLANNED→preflight, PREFLIGHTED→quiesce,
  QUIESCED→expand, EXPANDED→backfill, BACKFILLED→verify,
  APPROVED_FOR_CUTOVER→activate; resume restored each `resume_state`;
  `queue::claim` denied `migration_write_fenced` in the QUIESCED window
  (parked `legacy.poll` job checkpointed in `migration_quiesced_work` ≥1);
  terminal `ACTIVATED`, `completed_steps` all-unique, 7 events, all batch
  jobs `SUCCEEDED` once, 0 dead_letters. **PASS**
- `tampered_recovery_set_fails_rehearsal` — control set `REHEARSED_PASS`;
  fingerprint-corrupted set `REHEARSED_FAIL`, `rehearsal_passed=false`. **PASS**
- `concurrent_activators_exactly_one_lands` — `successes=1, forbidden=1`;
  `ACTIVATED` once, profile `ACTIVE`, exactly 1 fence `RETIRED`. **PASS**
- `post_activation_failure_forward_recovery` — postcheck committed;
  `pg_terminate_backend` killed the writer backend mid-tx (2 canonical
  inserts in one tx — none persisted); re-issued write committed;
  `command_receipts` count + SUCCEEDED count unchanged; `rollback` rejected
  `FORBIDDEN:activated_operation`; retired fence denied `projected_ledger_entries`
  insert; retained `LEGACY_INVOICE_IMPORTED` row intact. **PASS**
- `unmigrated_and_unsupported_storage_refused_safely` — (a) `migration.status`
  after `DROP TABLE migration_operations CASCADE` → typed error
  (DEPENDENCY_UNAVAILABLE/RESOURCE_NOT_FOUND/FORBIDDEN); (b) `resolve_rest`
  on a `PROVISIONING` tenant (catalog row, no schema) → error; (c)
  `uow::execute` on `legacy.journal.post` → rejected before any write
  (`unmapped_operation` authority gate). **PASS**

## Patch files (shared-surface changes this lane cannot land)

- `patches/hc10b-identity-map-silo.patch` — **APPLIED upstream** as
  `d41c7a5` (`hc10b(post-merge): identity map_existing_tenant resolves
  silo plane before probing`) and merged back into this lane. Before the
  fix, `schema_exists` + `seed_mapped_profile` pinned the tenant-pool
  connection, so an ENTERPRISE_SILO row's `public`-schema check trivially
  "passed" on the shared pool while the profile row would have been
  written into pool `public` — activation's
  `UPDATE legal_entity_profile … WHERE migration_state='VERIFIED'` would
  have flipped 0 rows. The fixture now calls the REAL helper on both
  planes and asserts `schema_present && profile_seeded`, so the silo
  rehearsal also verifies the patch itself.

## Gaps for the controller

1. **HC-T18 local/embedded plane** — `LocalRuntime::init_data_plane` is a
   real `DbRegistry` + `bootstrap` chain (the migration contract should
   apply), but `tests-container` doesn't enable `core_lib`'s `local`
   feature and postgresql_embedded's zonky binaries aren't on this box.
   Either (a) extend tests-container with `--features local` + vendor the
   zonky archives, or (b) declare the plane contract-covered and schedule
   a desktop-package proof lane. Honest status: **BLOCKED (harness)**.
2. ~~`map_existing_tenant` silo support~~ — **resolved**: the patch was
   applied verbatim (`d41c7a5`); the suite's silo fixture exercises the
   fixed path and asserts `schema_present && profile_seeded`.

## Fixture / common-file note

All helpers live inline in `cutover_rehearsal.rs` (finance_migration.rs
convention). A `pub mod cutover;` addition to `tests/common/mod.rs` was
reverted deliberately: `common/cutover` references `crate::finance_harness`,
and 17 test binaries declare `mod common` without `mod finance_harness` —
a common module would break their builds. Zero edits to existing files.
