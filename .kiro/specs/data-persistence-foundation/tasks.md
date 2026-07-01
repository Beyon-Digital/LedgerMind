# Implementation Plan: Data Persistence Foundation

## Overview

This plan builds the persistence layer **inside the existing `apps/api`** (FastAPI / `uv`) project of the LedgerMind monorepo, bottom-up, following the design's module layout. The sequence is: (1) add the SQLAlchemy/asyncpg/Alembic toolchain to `pyproject.toml`, (2) persistence errors + the env-driven engine registry (`db/config.py`), (3) SQL-safe identifier validation (`db/identifiers.py`), (4) the two `MetaData` table sets (`db/tables.py`), (5) the Alembic two-set migration toolchain + `Migration_Runner`, (6) the `Schema_Provisioner` (startup-pool + enterprise-silo paths), (7) the `Connection_Resolver`, and (8) the `Bootstrap_Routine` that wires it all into a working, resolvable seed state.

Each task builds on prior tasks and ends with the `Bootstrap_Routine` tying every component together, so there is no orphaned code. The implementation language is **Python** (the design specifies it), managed by `uv`. Money is handled exclusively as exact `Decimal` over `NUMERIC(28, 4)` — never binary float. Testing follows the design's strategy: fast in-process property tests (Hypothesis, min 100 iterations) for pure logic, DB-backed property tests against an ephemeral PostgreSQL (Testcontainers or a CI service container) for schema/routing behavior, plus EXAMPLE/EDGE_CASE structural tests and SMOKE/INTEGRATION tests. Each correctness property maps to a single property-based test placed close to the implementation it validates.

## Tasks

- [x] 1. Add the persistence toolchain to `apps/api`
  - [x] 1.1 Add SQLAlchemy/asyncpg/Alembic dependencies to `apps/api/pyproject.toml`
    - Add `sqlalchemy[asyncio]>=2.0`, `asyncpg>=0.29`, `alembic>=1.13` to project deps and `testcontainers[postgresql]>=4.0` to dev deps (Hypothesis already present)
    - Create the `src/finops_api/db/` package (and `db/provisioning/`) with empty `__init__.py` modules; sync the `uv` lockfile
    - _Requirements: 1.3, 2.1_

  - [x] 1.2 Write SMOKE test for the async driver and Alembic load
    - **SMOKE**: a constructed engine URL uses the `postgresql+asyncpg` scheme (1.3); Alembic and SQLAlchemy Core import cleanly in the `apps/api` environment (2.1)
    - _Requirements: 1.3, 2.1_

- [x] 2. Implement persistence errors and the engine registry
  - [x] 2.1 Create `db/errors.py`
    - Define `PersistenceConfigError`, `TenantResolutionError`, and `SiloRoutingError`; each carries the offending variable/tenant identifier in its message
    - _Requirements: 1.4, 7.3, 8.4_

  - [x] 2.2 Implement `db/config.py` (`DbSettings`, `load_settings`, `EngineRegistry`, `build_registry`)
    - Implement frozen `DbSettings` with `async_url()` (`postgresql+asyncpg://…`) and `load_settings(prefix)` reading `{prefix}_HOST|PORT|DB|USER|PASSWORD` from the environment for `prefix ∈ {GLOBAL_CATALOG, TENANT_POOL}`; raise `PersistenceConfigError` naming the first missing/empty variable before any engine is built; no credential literal in source
    - Implement `EngineRegistry` holding `global_catalog_engine` and `tenant_pool_engine` as distinct async engines plus a `silo_engine(dsn)` factory that caches per-DSN engines and `dispose_all()`; `build_registry()` constructs the two base engines fail-fast
    - _Requirements: 1.1, 1.2, 1.3, 1.4, 1.5_

  - [x] 2.3 Write property test for environment-sourced configuration
    - **# Feature: data-persistence-foundation, Property 1: Configuration is fully environment-sourced** — for random env maps over a prefix's `HOST/PORT/DB/USER/PASSWORD`, `load_settings` returns a `DbSettings` whose fields and `async_url()` embed exactly those values (Hypothesis, ≥100 iterations)
    - **Validates: Requirements 1.2**

  - [x] 2.4 Write property test for fail-fast configuration
    - **# Feature: data-persistence-foundation, Property 2: Fail-fast on any missing connection variable** — for any single required variable removed/emptied, `build_registry()` raises `PersistenceConfigError` naming that exact variable and constructs no engine first (Hypothesis, ≥100 iterations)
    - **Validates: Requirements 1.4**

  - [x] 2.5 Write INTEGRATION test for distinct connection handles
    - **INTEGRATION**: against a real PostgreSQL, both environments are connectable as two distinct handles such that a statement on one targets its own configured database and not the other (1.1, 1.5)
    - _Requirements: 1.1, 1.5_

- [x] 3. Implement SQL-safe schema identifier validation
  - [x] 3.1 Implement `db/identifiers.py` (`is_safe_schema_name`, `assert_safe_schema_name`)
    - `is_safe_schema_name(name)` returns true iff `name` matches `^[a-z_][a-z0-9_]{0,62}$`; `assert_safe_schema_name(name)` returns the name or raises `ValueError`; pure, no I/O — the single gate before any `CREATE SCHEMA`/`search_path`/`schema_translate_map` use
    - _Requirements: 6.1, 8.1_

  - [x] 3.2 Write property test for SQL-safe schema-name validation
    - **# Feature: data-persistence-foundation, Property 3: SQL-safe schema-name validation** — for arbitrary strings, `is_safe_schema_name` is true iff the PostgreSQL identifier grammar matches; names with quotes, semicolons, whitespace, dots, or >63 bytes are rejected (Hypothesis, ≥100 iterations)
    - **Validates: Requirements 6.1, 8.1**

- [x] 4. Define the database schema metadata
  - [x] 4.1 Implement the catalog `global_metadata` tables in `db/tables.py`
    - Define `global_metadata = MetaData(schema="global_catalog")`, the `tenant_tier` and `user_role` enums, and the `tenants`, `users`, `tenant_assignments`, `internal_dms` tables exactly per PRD §2.1 — including `tenants.tier` default `STARTUP_POOL`, nullable `db_connection_string`, non-null `target_schema_name`/`region` (default `eastus2`); `users.email` unique; `tenant_assignments.granted_scopes TEXT[]` + unique `(user_id, tenant_id)`; `internal_dms.channel_key` unique; indexes `idx_tenant_assignments_user`, `idx_internal_dms_channel`
    - _Requirements: 3.2, 3.3, 3.4, 3.5, 3.6_

  - [x] 4.2 Implement the template `tenant_metadata` tables in `db/tables.py`
    - Define `tenant_metadata = MetaData()` (schema bound at apply time) and the `events`, `chart_of_accounts`, `projected_ledger_entries`, `bridge_messages` tables exactly per PRD §2.2 — `events` unique `unique_aggregate_version (aggregate_id, version)`; all three `Money_Column`s as `Numeric(28, 4, asdecimal=True)`; indexes `idx_events_search (aggregate_id, version)` and `idx_ledger_accounts (account_id, posted_at)`
    - _Requirements: 4.1, 4.2, 4.3, 4.4_

- [x] 5. Checkpoint - config, errors, identifiers, and metadata
  - Ensure all tests pass, ask the user if questions arise.

- [x] 6. Build the Alembic two-set migration toolchain and Migration_Runner
  - [x] 6.1 Configure `alembic.ini` with two named sections and migration scaffolding
    - Add `[global_catalog]` and `[tenant_template]` sections, each with its own `script_location` (`migrations/global_catalog`, `migrations/tenant_template`) and independent version history; create both `versions/` directories
    - _Requirements: 2.1, 2.2, 2.6_

  - [x] 6.2 Implement the `global_catalog` `env.py`
    - Bind the migration context to the fixed `global_catalog` schema and `global_catalog.alembic_version`; target `global_metadata` for autogenerate; run synchronously
    - _Requirements: 2.1, 2.6, 3.1_

  - [x] 6.3 Author the `global_catalog` migration revision
    - Enable the `uuid-ossp` extension, create the `tenant_tier` and `user_role` enums, then create `tenants`, `users`, `tenant_assignments`, `internal_dms` with all PRD §2.1 constraints and the `idx_tenant_assignments_user` / `idx_internal_dms_channel` indexes
    - _Requirements: 3.1, 3.2, 3.3, 3.4, 3.5, 3.6_

  - [x] 6.4 Implement the `tenant_template` `env.py`
    - Read `-x schema=<name>` (or programmatic `target_schema`); set `version_table_schema=<name>` and `schema_translate_map={None: <name>}` so unqualified template tables resolve into the target and each target carries its own `alembic_version`; validate the name via `assert_safe_schema_name`
    - _Requirements: 2.6, 9.4_

  - [x] 6.5 Author the `tenant_template` table migration revision
    - Create `events`, `chart_of_accounts`, `projected_ledger_entries`, `bridge_messages` per PRD §2.2 with the `unique_aggregate_version` constraint, `NUMERIC(28,4)` money columns, and the `idx_events_search` / `idx_ledger_accounts` indexes (unqualified; schema resolved by the translate map)
    - _Requirements: 4.1, 4.2, 4.3, 4.4_

  - [x] 6.6 Author the append-only trigger migration revision (`tenant_template`)
    - Chain after 6.5; create `reject_event_mutation()` raising `restrict_violation` and the `events_append_only` `BEFORE UPDATE OR DELETE` row trigger; `REVOKE TRUNCATE ON events` as defense in depth
    - _Requirements: 5.1, 5.2, 5.3_

  - [x] 6.7 Implement the `Migration_Runner` functions
    - Implement `upgrade_global_catalog(engine)` and `upgrade_tenant_template(engine, target_schema)`; the latter calls `assert_safe_schema_name`, sets `version_table_schema`/`schema_translate_map`, and applies only pending revisions in predecessor order (no-op at head)
    - _Requirements: 2.3, 2.4, 2.5, 2.6, 9.1, 9.2_

  - [x] 6.8 Write EXAMPLE structural assertions for the catalog schema
    - **EXAMPLE**: after applying `global_catalog`, introspect `information_schema`/`pg_catalog` to assert the `uuid-ossp` extension + enum labels (3.1), `tenants` column types/defaults (3.2), `tenant_assignments` shape (3.4), and the catalog indexes (3.6)
    - _Requirements: 3.1, 3.2, 3.4, 3.6_

  - [x] 6.9 Write EXAMPLE structural assertions for the template schema
    - **EXAMPLE**: after applying `tenant_template` into a test schema, assert the four template tables exist (4.1), the money columns are `NUMERIC(28,4)` (4.3), and `idx_events_search` / `idx_ledger_accounts` exist (4.4)
    - _Requirements: 4.1, 4.3, 4.4_

  - [x] 6.10 Write EXAMPLE migration-graph linearity test
    - **EXAMPLE**: each migration set has a single base and single head with a linear predecessor chain (2.2)
    - _Requirements: 2.2_

  - [x] 6.11 Write property test for declared unique constraints
    - **# Feature: data-persistence-foundation, Property 4: Declared unique constraints reject duplicates** — DB-backed; for `users.email`, `internal_dms.channel_key`, `tenant_assignments.(user_id, tenant_id)`, and `events.(aggregate_id, version)`, the first insert succeeds and a second sharing the key raises a unique-constraint violation (Hypothesis, ≥100 iterations)
    - **Validates: Requirements 3.3, 3.5, 3.7, 4.2, 4.5**

  - [x] 6.12 Write property test for the append-only event log
    - **# Feature: data-persistence-foundation, Property 5: Event log is append-only** — DB-backed; a fresh `(aggregate_id, version)` insert is accepted, while every `UPDATE`/`DELETE` on an existing `events` row is rejected and leaves the row present and unchanged (Hypothesis, ≥100 iterations)
    - **Validates: Requirements 5.1, 5.2, 5.3**

  - [x] 6.13 Write property test for exact Decimal money round-trip
    - **# Feature: data-persistence-foundation, Property 6: Money round-trips as exact Decimal** — DB-backed; for decimals across the `NUMERIC(28,4)` domain (up to 24 integer + 4 fractional digits, both signs, extreme magnitudes), writing then reading a `Money_Column` yields a Python `Decimal` equal to the value quantized to four fractional digits, never a float (Hypothesis, ≥100 iterations)
    - **Validates: Requirements 4.3, 4.6**

  - [x] 6.14 Write property test for invalid tier enum rejection
    - **# Feature: data-persistence-foundation, Property 15: Invalid tier enum value is rejected** — DB-backed; for any string not in `{STARTUP_POOL, ENTERPRISE_SILO}`, inserting it as `tenants.tier` raises an invalid-enum-value error (Hypothesis, ≥100 iterations)
    - **Validates: Requirements 3.8**

  - [x] 6.15 Write property test for template application into an arbitrary schema
    - **# Feature: data-persistence-foundation, Property 16: Template applies into an arbitrary target schema** — DB-backed; for any SQL-safe schema name, `upgrade_tenant_template` creates the template tables in that schema with its own `alembic_version` row, independent of the catalog and of other tenant schemas (Hypothesis, ≥100 iterations)
    - **Validates: Requirements 2.6**

  - [x] 6.16 Write property test for deterministic catalog migration across targets
    - **# Feature: data-persistence-foundation, Property 8: Catalog migration is deterministic across targets** — DB-backed; applying `global_catalog` to two independent empty databases produces structurally identical schemas (equal tables, columns, enum labels, constraints, indexes) (Hypothesis, ≥100 iterations)
    - **Validates: Requirements 9.3**

  - [x] 6.17 Write property test for migration and template idempotency
    - **# Feature: data-persistence-foundation, Property 9: Migration and template application are idempotent** — DB-backed; for any target already at head (catalog DB, provisioned schema, or silo DB), re-applying makes no schema changes, exits success, and leaves every table/constraint/index/trigger identical (Hypothesis, ≥100 iterations)
    - **Validates: Requirements 6.4, 9.1, 9.2, 9.4**

  - [x] 6.18 Write INTEGRATION test for catalog upgrade and drift correction
    - **INTEGRATION**: `upgrade_global_catalog` records versions in `alembic_version`, is a no-op at head (2.3, 2.4), and restores expected definitions when the schema has drifted (2.5)
    - _Requirements: 2.3, 2.4, 2.5_

- [x] 7. Checkpoint - migrations apply, are idempotent, and enforce constraints
  - Ensure all tests pass, ask the user if questions arise.

- [x] 8. Implement the Schema_Provisioner
  - [x] 8.1 Implement `provision_startup_pool_tenant` (`db/provisioning/schema_provisioner.py`)
    - Validate `schema_name`, `CREATE SCHEMA IF NOT EXISTS`, apply `tenant_template` head into it, then mark the tenant provisioned with `db_connection_string` left NULL **only after** the template fully applies; on partial failure report failure and do not mark provisioned; re-invocation on a provisioned schema is a success no-op
    - _Requirements: 6.1, 6.2, 6.3, 6.5_

  - [x] 8.2 Implement `provision_enterprise_silo_tenant` (same module)
    - `CREATE DATABASE` over a dedicated autocommit admin connection (not in a transaction block), apply `tenant_template` into the new database's `public` schema, then write `tenants.db_connection_string = silo_dsn` **only after** success; re-invocation on a provisioned silo is a success no-op
    - _Requirements: 7.1, 7.2_

  - [x] 8.3 Write property test for startup-pool provisioning completeness
    - **# Feature: data-persistence-foundation, Property 7: Startup-pool provisioning establishes the full template** — DB-backed; for any SQL-safe schema name not already present, `provision_startup_pool_tenant` creates the schema containing exactly the four template tables (with constraints, indexes, and the append-only trigger) and leaves `db_connection_string` NULL (Hypothesis, ≥100 iterations)
    - **Validates: Requirements 6.1, 6.2, 6.3**

  - [x] 8.4 Write EDGE_CASE test for partial-failure atomicity
    - **EDGE_CASE**: inject a fault during template application and assert the tenant is **not** marked provisioned (6.5)
    - _Requirements: 6.5_

  - [x] 8.5 Write INTEGRATION test for silo provisioning and idempotency
    - **INTEGRATION**: end-to-end `provision_enterprise_silo_tenant` against a real PostgreSQL with a `CREATEDB` admin role — the dedicated DB holds the four template tables, `db_connection_string` is recorded after success, and a second run is a success no-op (7.1, 7.2, 7.4)
    - _Requirements: 7.1, 7.2, 7.4_

- [x] 9. Checkpoint - both provisioning paths complete and are idempotent
  - Ensure all tests pass, ask the user if questions arise.

- [x] 10. Implement the Connection_Resolver
  - [x] 10.1 Implement `resolve_connection` and `ResolvedConnection` (`db/connection_resolver.py`)
    - Look up the `tenants` row by `ctx.tenant_id`; unknown id → `TenantResolutionError` (no connection); `STARTUP_POOL` → `tenant_pool_engine` connection with `schema_translate_map={None: assert_safe_schema_name(target_schema_name)}`; `ENTERPRISE_SILO` with a non-empty `db_connection_string` → cached silo-engine connection; null/empty silo DSN → `SiloRoutingError` with no pool fallback; routing derived solely from the stored tenant row and `ctx.tenant_id`
    - _Requirements: 7.3, 8.1, 8.2, 8.3, 8.4, 8.5, 8.6_

  - [x] 10.2 Write property test for unknown-tenant resolution
    - **# Feature: data-persistence-foundation, Property 13: Unknown tenant yields a resolution error** — fast (catalog mocked/in-memory fake); for any `tenant_id` with no catalog row, `resolve_connection` raises `TenantResolutionError` and returns no connection (Hypothesis, ≥100 iterations)
    - **Validates: Requirements 8.4**

  - [x] 10.3 Write property test for misconfigured-silo refusal
    - **# Feature: data-persistence-foundation, Property 14: Misconfigured silo refuses to fall back** — fast; for any `ENTERPRISE_SILO` tenant with null/empty `db_connection_string`, `resolve_connection` raises `SiloRoutingError` identifying the tenant and never returns a pool connection (Hypothesis, ≥100 iterations)
    - **Validates: Requirements 7.3, 8.2**

  - [x] 10.4 Write property test for routing depending only on stored state
    - **# Feature: data-persistence-foundation, Property 12: Routing depends only on stored tenant state** — fast; for any tenant and any adversarial extra/altered `TenantContext` fields beyond `tenant_id`, the resolved target equals the one computed solely from the stored `tier`/routing fields (Hypothesis, ≥100 iterations)
    - **Validates: Requirements 8.5**

  - [x] 10.5 Write property test for tier-driven routing
    - **# Feature: data-persistence-foundation, Property 10: Tier-driven routing selects the correct target** — DB-backed; for any tenant row, a `STARTUP_POOL` tenant routes to `tenant_pool_engine` with `schema_translate_map={None: target_schema_name}` and an `ENTERPRISE_SILO` tenant with a non-empty DSN routes to the silo engine for that DSN (Hypothesis, ≥100 iterations)
    - **Validates: Requirements 8.1, 8.2**

  - [x] 10.6 Write property test for tenant isolation across resolutions
    - **# Feature: data-persistence-foundation, Property 11: Tenant isolation holds across resolutions** — DB-backed; for any two distinct tenants A and B, a connection resolved for B resolves unqualified names to B's own schema/silo and never A's, regardless of resolution order or shared engine state (Hypothesis, ≥100 iterations)
    - **Validates: Requirements 8.3, 8.6**

- [x] 11. Wire the Bootstrap_Routine
  - [x] 11.1 Implement `bootstrap` (`db/provisioning/bootstrap.py`)
    - Apply the `global_catalog` set, provision one `STARTUP_POOL` tenant (schema + template via `provision_startup_pool_tenant`), and insert a `tenants` row whose `target_schema_name` equals the provisioned schema; a second run is a success no-op creating no duplicate rows or schemas — tying config, identifiers, tables, runner, provisioner, and resolver into one working entry point
    - _Requirements: 10.1, 10.2, 10.3, 10.4_

  - [x] 11.2 Write property test for bootstrap idempotency
    - **# Feature: data-persistence-foundation, Property 17: Bootstrap is idempotent** — DB-backed; for any number of consecutive `bootstrap` runs against the same environments, the seed tenant rows and schemas are the same set with no duplicates and every run after the first exits success with no further changes (Hypothesis, ≥100 iterations)
    - **Validates: Requirements 10.4**

  - [x] 11.3 Write INTEGRATION test for bootstrap end-to-end and seed resolvability
    - **INTEGRATION**: run `bootstrap` against empty environments, then resolve the seed tenant through `resolve_connection` using a `TenantContext` carrying its `tenant_id`/`schema_name` and confirm the connection reaches the seed schema's template tables (10.1, 10.3)
    - _Requirements: 10.1, 10.3_

- [x] 12. Final checkpoint - full persistence layer bootstraps and resolves
  - Ensure all tests pass, ask the user if questions arise.

## Notes

- Tasks marked with `*` are optional test tasks and can be skipped for a faster MVP, but they encode the design's 17 correctness properties plus the EXAMPLE/EDGE_CASE/SMOKE/INTEGRATION coverage and are recommended.
- Each task references specific requirements acceptance criteria for traceability.
- Property tests use Hypothesis (min 100 iterations) and are tagged `# Feature: data-persistence-foundation, Property N: …`, placed close to the implementation they validate so regressions surface early.
- Pure/fast properties (1, 2, 3, 12, 13, 14) run in-process with mocked/in-memory catalog access; DB-backed properties (4, 5, 6, 7, 8, 9, 10, 11, 15, 16, 17) run against an ephemeral PostgreSQL (Testcontainers or a CI service container), using a `CREATEDB` admin role for the silo path.
- Money is exact `Decimal` over `NUMERIC(28, 4)` end to end; no binary float ever represents a `Money_Column`.
- Checkpoints provide incremental validation between the major pillars (config/tables, migrations, provisioning, resolver/bootstrap).
- The `Bootstrap_Routine` is the final wiring step; no component is left orphaned.

## Task Dependency Graph

```json
{
  "waves": [
    { "id": 0, "tasks": ["1.1"] },
    { "id": 1, "tasks": ["1.2", "2.1", "3.1", "4.1"] },
    { "id": 2, "tasks": ["2.2", "3.2", "4.2"] },
    { "id": 3, "tasks": ["2.3", "2.4", "2.5", "6.1", "10.1"] },
    { "id": 4, "tasks": ["6.2", "6.4", "10.2", "10.3", "10.4"] },
    { "id": 5, "tasks": ["6.3", "6.5"] },
    { "id": 6, "tasks": ["6.6"] },
    { "id": 7, "tasks": ["6.7"] },
    { "id": 8, "tasks": ["6.8", "6.9", "6.10", "6.11", "6.12", "6.13", "6.14", "6.15", "6.16", "6.17", "6.18", "8.1", "10.5", "10.6"] },
    { "id": 9, "tasks": ["8.2", "8.3", "8.4", "11.1"] },
    { "id": 10, "tasks": ["8.5", "11.2", "11.3"] }
  ]
}
```
