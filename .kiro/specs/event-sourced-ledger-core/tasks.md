# Implementation Plan: Event-Sourced Ledger Core

## Overview

This plan replaces the dummy Rust handlers in `apps/ledger` with the real event-sourced domain and the CQRS projection path, bottom-up, following the design's module layout. The sequence is: (1) add the Postgres/decimal/hashing crates and module scaffolding, (2) `error.rs` + env-driven `config.rs`, (3) the `money.rs` exact-decimal helpers, (4) `command.rs` parsing and `event.rs` canonical serialization + PRD §4.2 hashing, (5) `hash_chain.rs` verification, (6) `routing.rs` (`Tenant_Router`) + `db.rs` connection acquisition, (7) `store.rs` version load + optimistic-concurrency append, (8) `commit.rs` orchestration with double-entry validation, (9) `projection.rs` idempotent worker, (10) `rebuild.rs`, and finally (11) wiring the real `CoreLedgerEngine` impl into `service.rs`/`main.rs` so the unchanged gRPC contract is served end to end.

The implementation language is **Rust** (the scaffold's `apps/ledger` `tonic` server). This spec **honors `proto/ledger.proto` unchanged**, **creates no schema or migration**, and **consumes** spec 1's `events`/`chart_of_accounts`/`projected_ledger_entries` tables and the `Global_Catalog.tenants` routing fields. It supports only `BOOK_JOURNAL_ENTRY` (→ `JOURNAL_ENTRY_POSTED`); all other commands are rejected.

Money is handled exclusively as `rust_decimal::Decimal` over `NUMERIC(28,4)` — never a binary float. Projection is asynchronous and in-process; balances are recomputed from `projected_ledger_entries` so projection is idempotent. Tenant isolation is absolute: routing derives solely from the catalog row. Testing follows the design's strategy: fast `proptest` properties for pure logic (parsing, hashing, verification, money) and DB-backed property/integration tests against an ephemeral PostgreSQL with spec 1's `tenant_template` applied. Each of the 16 correctness properties maps to a single property-based test placed close to the implementation it validates.

## Tasks

- [ ] 1. Add the persistence toolchain to `apps/ledger`
  - [ ] 1.1 Add crates and create the module skeleton
    - Add `sqlx` (`runtime-tokio`, `postgres`, `rust_decimal`, `uuid`, `chrono`, `json`, `macros`), `rust_decimal`, `sha2`, `hex`, `serde`, `serde_json`, `uuid`, `chrono`, `thiserror`, `tracing` to `[dependencies]` and `testcontainers` to `[dev-dependencies]` in `Cargo.toml` (`proptest`, `tonic`, `prost`, `tokio`, `tonic-build` already present); create empty `config.rs`/`error.rs`/`routing.rs`/`db.rs`/`money.rs`/`command.rs`/`event.rs`/`hash_chain.rs`/`store.rs`/`commit.rs`/`projection.rs`/`rebuild.rs`/`service.rs` modules and declare them in `main.rs`; do not modify `proto/ledger.proto` or `build.rs`
    - _Requirements: 1.1_

  - [ ] 1.2 Write SMOKE test for build and contract fidelity
    - **SMOKE**: `cargo build` and `cargo clippy -- -D warnings` succeed with the new modules; the generated `CoreLedgerEngine` stubs still compile from the unchanged proto; confirm `apps/ledger` adds no migration
    - _Requirements: 1.1_

- [ ] 2. Implement errors and configuration
  - [ ] 2.1 Implement `error.rs` (`LedgerError`, `ExecutionCode`)
    - Define `LedgerError` variants and the `ExecutionCode` mapping (`0` success; `1` version-conflict, `2` validation-failure, `3` unknown-command, `4` tenant-routing-failure, `5` persistence-failure) with distinct non-zero codes per category and a helper to build a rejecting `CommitTransactionResponse` (non-empty `tracking_error`)
    - _Requirements: 1.3, 1.4_

  - [ ] 2.2 Implement `config.rs` (`LedgerConfig`, `load_config`)
    - Read the catalog and pool connection parameters and the gRPC address from the environment; fail fast naming the first missing/empty variable before any connection is opened
    - _Requirements: 1.1_

- [ ] 3. Implement exact-decimal money
  - [ ] 3.1 Implement `money.rs`
    - Define `Money = rust_decimal::Decimal`, `sum_money` (exact, no float), and `normalize_scale` (four fractional digits); never use `f32`/`f64` for any value, sum, or comparison
    - _Requirements: 6.1, 6.3_

  - [ ] 3.2 Write property test for exact-decimal money math
    - **# Feature: event-sourced-ledger-core, Property 9 (math): Money is exact decimal end to end** — fast; for random `Decimal`s across the `NUMERIC(28,4)` domain (both signs, extreme magnitudes), `sum_money` equals the exact mathematical sum with no rounding and never routes through a binary float (proptest, ≥100 cases)
    - **Validates: Requirements 6.1, 6.3**

- [ ] 4. Implement command parsing and event hashing
  - [ ] 4.1 Implement `command.rs` (`JournalEntryCommand`, `parse_command`)
    - Parse `raw_json_payload` for `command_type == "BOOK_JOURNAL_ENTRY"` into a `JournalEntryCommand` with a non-empty `lines` list (each `account_number`/`debit_amount`/`credit_amount`); deserialize monetary fields directly into `Decimal` (no intermediate `f64`); malformed/non-conforming → `ValidationFailure`; any other `command_type` → `UnknownCommand`
    - _Requirements: 3.1, 3.2, 3.3, 3.4_

  - [ ] 4.2 Implement `event.rs` (`GENESIS_HASH`, data types, `canonical_json`, `event_block_hash`)
    - Define `GENESIS_HASH` (64 zero hex chars), `JournalEntryPostedData`/`EventMetadata`, `canonical_json` (sorted keys, decimals as exact strings), and `event_block_hash` = SHA-256 over `aggregate_id` bytes ⧺ big-endian `version` bytes ⧺ `event_type` ⧺ canonical `data` ⧺ `previous_event_hash`, per PRD §4.2; ensure serialize→deserialize of `JournalEntryPostedData` round-trips exactly including money
    - _Requirements: 3.4, 3.5, 7.2, 7.4_

  - [ ] 4.3 Write property test for command/event data round-trip
    - **# Feature: event-sourced-ledger-core, Property 4: Event data round-trips exactly** — fast; for any valid `JournalEntryCommand`, serializing into `JOURNAL_ENTRY_POSTED` `data` and deserializing yields an equal command with every `Money_Value` preserved exactly (proptest, ≥100 cases)
    - **Validates: Requirements 3.4, 3.5**

  - [ ] 4.4 Write property test for command rejection without append
    - **# Feature: event-sourced-ledger-core, Property 5: Non-journal and malformed commands are rejected without append** — fast (faked store asserting no append); for any non-`BOOK_JOURNAL_ENTRY` type the result is unknown-command, and for any malformed/non-conforming payload the result is validation-failure, with no event appended (proptest, ≥100 cases)
    - **Validates: Requirements 3.2, 3.3**

  - [ ] 4.5 Write property test for hash-chain linkage
    - **# Feature: event-sourced-ledger-core, Property 10: The hash chain links every event to its predecessor** — fast; for any appended stream the first event's `previous_event_hash` equals `Genesis_Hash` and each later event's equals the recomputed `Event_Block_Hash` of the prior version (proptest, ≥100 cases)
    - **Validates: Requirements 7.2, 7.3**

- [ ] 5. Implement hash-chain verification
  - [ ] 5.1 Implement `hash_chain.rs` (`verify_chain`)
    - Walk the stream in version order recomputing each `Event_Block_Hash`; report `Valid` when every link matches and genesis carries `Genesis_Hash`, `BrokenAt { version }` at the first failing link, and `GenesisHashMismatch` specifically when the first event lacks the genesis hash (even amid other tampering); deterministic across runs
    - _Requirements: 8.1, 8.2, 8.3, 8.4_

  - [ ] 5.2 Write property test for verification soundness and specificity
    - **# Feature: event-sourced-ledger-core, Property 11: Chain verification is sound, specific, and deterministic** — fast; for any stream, `verify_chain` is `Valid` iff every link matches and genesis is correct; any altered `data`/`event_type`/`version`/`aggregate_id` yields invalid identifying the first failing version; a bad genesis yields the genesis-specific failure; two runs agree (proptest, ≥100 cases)
    - **Validates: Requirements 8.1, 8.2, 8.3, 8.4**

- [ ] 6. Implement tenant routing and connection acquisition
  - [ ] 6.1 Implement `routing.rs` (`Tenant_Router`, `resolve_target`)
    - Read the `Global_Catalog.tenants` row by `tenant_id`; `STARTUP_POOL` → `ResolvedTarget::Pool { target_schema_name }`; `ENTERPRISE_SILO` → `ResolvedTarget::Silo { db_connection_string }`; unknown id → tenant-routing-failure with no store access; silo with null/empty dsn → tenant-routing-failure with no pool fallback; derive the target solely from the row's tier/routing fields
    - _Requirements: 2.1, 2.2, 2.3, 2.4, 2.5, 2.6_

  - [ ] 6.2 Implement `db.rs` (`Engines`, `acquire`)
    - Build catalog and pool `PgPool`s from config and a per-DSN cached silo pool map; `acquire(Pool)` returns a pool connection with a safely-quoted `SET search_path TO <schema>` (unqualified names resolve to that schema only); `acquire(Silo)` returns a silo-pool connection (its database's public schema)
    - _Requirements: 2.2, 2.3, 2.6_

  - [ ] 6.3 Write property test for tenant-isolated, catalog-derived routing
    - **# Feature: event-sourced-ledger-core, Property 2: Tenant routing is isolated and catalog-derived** — DB-backed (spec-1 template applied into a pool schema + a silo db); for any set of tenants, every read/write resolves to that tenant's own target derived from its catalog row, and an unknown `tenant_id` is rejected with tenant-routing-failure touching no event store (proptest, ≥100 cases)
    - **Validates: Requirements 2.1, 2.2, 2.3, 2.4, 2.6**

  - [ ] 6.4 Write property test for silo fail-closed
    - **# Feature: event-sourced-ledger-core, Property 3: Enterprise silos fail closed without a DSN** — DB-backed; for any `ENTERPRISE_SILO` tenant with null/empty `db_connection_string`, the request is rejected with tenant-routing-failure and never falls back to the pool (proptest, ≥100 cases)
    - **Validates: Requirements 2.5**

- [ ] 7. Implement the event store (load + optimistic-concurrency append)
  - [ ] 7.1 Implement `store.rs` (`current_version`, `append_event`)
    - `current_version` returns `max(version)` for an `aggregate_id` (0 when none); `append_event` inserts the immutable row (`aggregate_type`, `aggregate_id`, `version`, `event_type`, JSONB `data`, JSONB `metadata` with `previous_event_hash` + `user_id`), returning `Appended{version}` or mapping a `unique_aggregate_version` violation to `VersionConflict` and other storage errors to a persistence failure; never issue `UPDATE`/`DELETE` on `events`
    - _Requirements: 4.1, 4.5, 7.1, 7.5_

- [ ] 8. Implement CommitTransaction orchestration
  - [ ] 8.1 Implement `commit.rs` (`commit_transaction`)
    - Orchestrate route → reject unknown command → parse → open a tenant transaction → load accounts and reject on missing/inactive account or unbalanced debits≠credits (exact decimal) → load current version and reject `expected_version` mismatch (`dynamic_version=current`) → compute `previous_event_hash` (genesis at v1) → record `journal_entry_id` + `posted_at` in the event `data` → append at `version=current+1` → COMMIT; on success return `is_success=true`/code 0/`dynamic_version=version`/empty error and then spawn projection; roll back on every rejection so nothing mutates; map a unique violation/storage error to version-conflict/persistence-failure with `dynamic_version=current`
    - _Requirements: 1.2, 4.2, 4.3, 4.4, 4.6, 4.7, 5.1, 5.2, 5.3, 5.4, 5.5, 7.3, 9.1, 9.2, 9.3, 9.4, 10.5_

  - [ ] 8.2 Write property test for response code totality and consistency
    - **# Feature: event-sourced-ledger-core, Property 1: Response codes are total, distinct, and consistent** — DB-backed; for any request, success yields code 0 / `dynamic_version`=new version / empty error, and a rejection yields `is_success=false` / non-empty error / a non-zero code identical within a category and distinct across version-conflict, validation-failure, unknown-command, tenant-routing-failure (proptest, ≥100 cases)
    - **Validates: Requirements 1.2, 1.3, 1.4**

  - [ ] 8.3 Write property test for optimistic concurrency
    - **# Feature: event-sourced-ledger-core, Property 6: Optimistic concurrency governs every append** — DB-backed; for any aggregate/request, an event appends iff `expected_version`=current; a mismatch yields version-conflict with `dynamic_version`=current and no append; the first event appends at version 1; resulting versions are strictly increasing and contiguous from 1 (proptest, ≥100 cases)
    - **Validates: Requirements 4.1, 4.2, 4.3, 4.4, 4.6**

  - [ ] 8.4 Write property test for concurrent same-version commits
    - **# Feature: event-sourced-ledger-core, Property 7: Concurrent same-version commits append at most one** — DB-backed; for any two commits for the same `aggregate_id`/`expected_version` issued concurrently, at most one event is appended and the other is rejected version-conflict, with `unique_aggregate_version` as the backstop (proptest, ≥100 cases)
    - **Validates: Requirements 4.5**

  - [ ] 8.5 Write property test for double-entry validation gating
    - **# Feature: event-sourced-ledger-core, Property 8: Double-entry validation gates the append** — DB-backed; for any journal command, it is accepted for append iff exact-decimal debits equal credits and every line references an existing active account; an unbalanced entry or missing/inactive account yields validation-failure with no append (proptest, ≥100 cases)
    - **Validates: Requirements 5.1, 5.2, 5.3, 5.4, 5.5**

  - [ ] 8.6 Write property test for no mutation on rejection
    - **# Feature: event-sourced-ledger-core, Property 12: Rejected commands mutate nothing** — DB-backed (with fault injection for the persistence path); for any rejection, the aggregate's event stream and the tenant's `chart_of_accounts`/`projected_ledger_entries` are identical to their pre-request state, with no partial row for the attempted version (proptest, ≥100 cases)
    - **Validates: Requirements 9.1, 9.2, 9.3, 9.4**

  - [ ] 8.7 Write property test for money round-trip across the column domain
    - **# Feature: event-sourced-ledger-core, Property 9 (round-trip): Money is exact decimal end to end** — DB-backed; for any `Money_Value` across the `NUMERIC(28,4)` domain, writing then reading via the event/read-model path preserves it exactly with four fractional digits and never passes through a binary float (proptest, ≥100 cases)
    - **Validates: Requirements 6.1, 6.2, 6.3**

- [ ] 9. Checkpoint - routing, store, hashing, and the commit path
  - Ensure all tests pass, ask the user if questions arise.

- [ ] 10. Implement the asynchronous Projection_Worker
  - [ ] 10.1 Implement `projection.rs` (`project_event`, `project_journal_entry`)
    - In a tenant transaction: no-op if `event_id` already appears as a `source_event_id`; else insert one `projected_ledger_entries` row per line (carrying `source_event_id=event_id`, the recorded `journal_entry_id`, resolved `account_id`, `debit_amount`/`credit_amount`, recorded `posted_at`), then recompute each affected account's `current_balance` as `Σ debit − Σ credit` over its rows; do not re-validate the double-entry invariant
    - _Requirements: 10.2, 10.3, 10.4, 11.1, 11.2, 11.3, 13.4_

  - [ ] 10.2 Write property test for projection correctness and idempotency
    - **# Feature: event-sourced-ledger-core, Property 13: Projection is correct and idempotent** — DB-backed; for any committed `JOURNAL_ENTRY_POSTED` event, projection inserts exactly one row per line with `source_event_id=event_id`, sets each account's `current_balance` to `Σ debit − Σ credit`, and applying the same event ≥2 times leaves rows and balances identical to one application (proptest, ≥100 cases)
    - **Validates: Requirements 10.2, 10.3, 10.4, 11.1, 11.2, 11.3**

  - [ ] 10.3 Write property test for non-blocking commit and eventual consistency
    - **# Feature: event-sourced-ledger-core, Property 14: Commit is non-blocking and the read model is eventually consistent** — DB-backed; for any successful commit, the response returns before the worker finishes, and after the worker drains the read model is consistent with all appended events for the tenant (proptest, ≥100 cases)
    - **Validates: Requirements 10.1, 10.5, 10.6**

  - [ ] 10.4 Write property test for the conservation invariant
    - **# Feature: event-sourced-ledger-core, Property 16: The books conserve value** — DB-backed; for any set of fully projected balanced entries for a tenant, `Σ projected_ledger_entries.debit_amount = Σ credit_amount` and the sum over all accounts of `current_balance` equals exactly zero (proptest, ≥100 cases)
    - **Validates: Requirements 13.1, 13.2, 13.3**

- [ ] 11. Implement RebuildProjections
  - [ ] 11.1 Implement `rebuild.rs` (`rebuild_projections`)
    - Resolve the tenant; in one transaction delete the scope's `projected_ledger_entries`, reset affected `current_balance` to 0, replay events in (aggregate, version) order applying `project_journal_entry`, and count replayed events; non-empty `aggregate_id` → that aggregate; empty → the whole tenant; return `complete=true`/`total_events_reprocessed=count`; never append/modify/delete `events`
    - _Requirements: 1.5, 12.1, 12.2, 12.3, 12.4, 12.5, 12.6_

  - [ ] 11.2 Write property test for rebuild equivalence, idempotency, count, and read-only events
    - **# Feature: event-sourced-ledger-core, Property 15: Rebuild equals incremental projection, is idempotent, and is read-only on events** — DB-backed; for any stream/scope, the read model after a rebuild equals incremental projection of the same events, a second run is identical, `total_events_reprocessed`=replayed count, and no `events` row is appended/modified/deleted (proptest, ≥100 cases)
    - **Validates: Requirements 12.1, 12.2, 12.3, 12.4, 12.5, 12.6**

- [ ] 12. Wire the real CoreLedgerEngine into the server
  - [ ] 12.1 Implement `service.rs` and update `main.rs`
    - Implement `CoreLedgerEngine` for a real service holding `Engines`, delegating `commit_transaction`→`commit.rs` and `rebuild_projections`→`rebuild.rs` and mapping outcomes onto `CommitTransactionResponse`/`RebuildResponse`; in `main.rs` build `LedgerConfig`/`Engines` at startup and serve on `:50051`, replacing the scaffold stub so nothing is orphaned; return a `RebuildResponse` only for a rebuild call; retarget the existing `version_monotonicity_prop.rs`/`determinism_prop.rs` onto the real append/hash logic
    - _Requirements: 1.1, 1.5, 1.6_

  - [ ] 12.2 Write EXAMPLE/INTEGRATION tests for contract fidelity and the end-to-end path
    - **EXAMPLE**: success returns `dynamic_version`=new version with code 0 and empty error; each rejection category returns its distinct code; the genesis event carries the 64-zero hash and the second links to the first's block hash; events carry the acting `user_id` in metadata (1.2–1.4, 7.2, 7.3, 7.5). **INTEGRATION**: against an ephemeral PostgreSQL (spec-1 template applied), commit a balanced entry, observe async projection populate the read model, then `RebuildProjections` reproduces it; a concurrent same-version pair yields one append; a tampered row is flagged by `verify_chain`
    - _Requirements: 1.2, 1.3, 1.4, 1.5, 1.6, 7.5_

- [ ] 13. Final checkpoint - real ledger core serving the unchanged gRPC contract
  - Ensure all tests pass, ask the user if questions arise.

## Notes

- Tasks with a test property encode the design's 16 correctness properties plus EXAMPLE/INTEGRATION/SMOKE coverage; they are recommended and can be deferred for a faster MVP.
- Each task references specific requirements acceptance criteria for traceability.
- Property tests use `proptest` (min 100 cases), are tagged `# Feature: event-sourced-ledger-core, Property N: …`, and are placed close to the implementation they validate.
- Pure/fast properties (1-pure parts, 4, 5, 9-math, 10, 11) run in-process with a faked store; DB-backed properties (1, 2, 3, 6, 7, 8, 9-round-trip, 12, 13, 14, 15, 16) run against an ephemeral PostgreSQL (`testcontainers` or a CI service container) with spec 1's `tenant_template` applied into a pool schema and a silo database.
- Money is exact `Decimal` over `NUMERIC(28,4)` end to end; no binary float ever represents a monetary value.
- Projection is asynchronous and in-process; balances are recomputed from `projected_ledger_entries`, so projection and rebuild are idempotent.
- Consumed unchanged: spec 1's `events`/`chart_of_accounts`/`projected_ledger_entries` tables, the `Global_Catalog.tenants` routing fields, and the `events_append_only` trigger. This spec adds no migration and no proto change.
- The `service.rs`/`main.rs` wiring is the final integration step; no module is left orphaned and the FastAPI client needs no re-plumbing.

## Task Dependency Graph

```json
{
  "waves": [
    { "id": 0, "tasks": ["1.1"] },
    { "id": 1, "tasks": ["1.2", "2.1", "2.2", "3.1"] },
    { "id": 2, "tasks": ["3.2", "4.1", "4.2"] },
    { "id": 3, "tasks": ["4.3", "4.4", "4.5", "5.1"] },
    { "id": 4, "tasks": ["5.2", "6.1", "6.2"] },
    { "id": 5, "tasks": ["6.3", "6.4", "7.1"] },
    { "id": 6, "tasks": ["8.1"] },
    { "id": 7, "tasks": ["8.2", "8.3", "8.4", "8.5", "8.6", "8.7"] },
    { "id": 8, "tasks": ["10.1", "11.1"] },
    { "id": 9, "tasks": ["10.2", "10.3", "10.4", "11.2"] },
    { "id": 10, "tasks": ["12.1"] },
    { "id": 11, "tasks": ["12.2"] }
  ]
}
```
