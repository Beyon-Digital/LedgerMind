# Requirements Document

## Introduction

This document specifies the requirements for the **Data Persistence Foundation** of the Unified FinOps Engine (codename "LedgerMind") — the first of five planned production specs and the dependency root for the event-sourced ledger core, the GraphQL/realtime API, the web application, and the AI copilot.

The prior spec, `finops-platform-scaffold` (complete), delivered a runnable but persistence-free skeleton: a Turborepo monorepo with `apps/web` (Next.js 14), `apps/api` (FastAPI/`uv`, owning the JWT/BOLA `get_tenant_context` guard and the decoded `TenantContext`), `apps/ledger` (Rust/`tonic` gRPC core with dummy handlers), and `packages/ui` + `packages/config`. There is currently **no persistence layer** — no PostgreSQL, no migrations, no ORM.

This spec builds the foundational data layer and nothing above it. It wires Azure Database for PostgreSQL Flexible Server into two isolated logical environments per PRD §1.2 (a **Global Catalog** and a **Tenant Storage Pool**), defines the migration toolchain and migrations for the Global Catalog schema (PRD §2.1) and the per-tenant schema template (PRD §2.2), implements schema-per-tenant provisioning for `STARTUP_POOL` tenants and dedicated-database provisioning/routing for `ENTERPRISE_SILO` tenants, and provides a `Connection_Resolver` that maps a resolved `TenantContext` to the correct database connection and active schema while enforcing strict tenant isolation.

**Toolchain decisions (from clarification):**
- Migrations are authored with **Alembic** over **SQLAlchemy Core** inside the Python `apps/api` toolchain (which already owns `TenantContext`).
- The runtime `Connection_Resolver` uses an **async** driver (`asyncpg` via the SQLAlchemy async engine); Alembic migrations may execute synchronously.
- **ENTERPRISE_SILO** provisioning and routing are **fully in scope** for this spec.

### Non-Goals (deferred to later specs)

- **Event-append domain logic and the cryptographic hash chain** — deferred to `event-sourced-ledger-core` (spec 2). This spec only creates the `events` table and its constraints; it does not write domain events or compute `previous_event_hash`.
- **Double-entry accounting rules, balance computation, and projection population** — deferred to spec 2. This spec creates `chart_of_accounts`, `projected_ledger_entries`, and `bridge_messages` tables but defines no business rules for populating them.
- **GraphQL resolvers, RBAC scope enforcement, SAS token issuance, and Redis pub/sub** — deferred to `api-graphql-and-realtime` (spec 3).
- **Web/UI concerns** — deferred to `web-application` (spec 4).
- **DSPy / AI copilot** — deferred to `ai-copilot-dspy` (spec 5).

## Glossary

- **Persistence_Layer**: The collection of database-facing modules added to `apps/api` by this spec — the migration assets, the `Schema_Provisioner`, and the `Connection_Resolver`.
- **Global_Catalog**: The shared PostgreSQL logical environment (database/instance) that stores identity, tenant routing, assignments, and internal direct messages, materialized in the `global_catalog` schema per PRD §2.1.
- **Tenant_Storage_Pool**: The PostgreSQL logical environment that hosts the per-tenant schemas of `STARTUP_POOL` tenants, where each tenant occupies a distinct named schema within the shared pool database.
- **Tenant_Schema_Template**: The canonical set of per-tenant tables, constraints, and indexes (PRD §2.2: `events`, `chart_of_accounts`, `projected_ledger_entries`, `bridge_messages`) applied into each provisioned tenant schema or silo database.
- **Tenant_Tier**: The classification of a tenant, expressed by the PostgreSQL `tenant_tier` enum with values `STARTUP_POOL` and `ENTERPRISE_SILO`.
- **Startup_Pool_Tenant**: A tenant whose `Tenant_Tier` is `STARTUP_POOL`; its data lives in a dedicated named schema inside the `Tenant_Storage_Pool`.
- **Enterprise_Silo_Tenant**: A tenant whose `Tenant_Tier` is `ENTERPRISE_SILO`; its data lives in a dedicated database identified by a non-null `db_connection_string`.
- **Schema_Provisioner**: The `apps/api` component that creates a new tenant's storage location (a named schema in the `Tenant_Storage_Pool` for a `Startup_Pool_Tenant`, or a dedicated database for an `Enterprise_Silo_Tenant`) and applies the `Tenant_Schema_Template` into it.
- **Connection_Resolver**: The `apps/api` component that, given a resolved `TenantContext`, returns the database connection and active schema for that tenant and enforces tenant isolation.
- **Migration_Runner**: The Alembic-based mechanism that applies, in order, the versioned migrations for the `Global_Catalog` and the `Tenant_Schema_Template`.
- **TenantContext**: The decoded authorization context produced by the existing scaffold `Auth_Guard`, containing `user_id`, `tenant_id`, `schema_name`, and `scopes`.
- **Money_Column**: Any monetary column defined as PostgreSQL `NUMERIC(28, 4)` per PRD §2.2 (`chart_of_accounts.current_balance`, `projected_ledger_entries.debit_amount`, `projected_ledger_entries.credit_amount`).
- **Event_Log**: The append-only `events` table within a tenant's schema, carrying the `unique_aggregate_version` constraint on `(aggregate_id, version)`.
- **Bootstrap_Routine**: The seed path that initializes the `Global_Catalog`, provisions at least one tenant, and leaves the data layer in a state that later specs can connect to.

## Requirements

### Requirement 1: Dual Isolated PostgreSQL Environments

**User Story:** As a platform engineer, I want two isolated PostgreSQL logical environments — a Global Catalog and a Tenant Storage Pool — so that identity/routing data is physically separated from tenant financial data per PRD §1.2.

#### Acceptance Criteria

1. THE Persistence_Layer SHALL define connection configuration for a `Global_Catalog` environment and a `Tenant_Storage_Pool` environment as two independently addressable PostgreSQL targets, and SHALL treat the environments as ready only when both configurations are present and validated as connectable.
2. THE Persistence_Layer SHALL read every database connection parameter (host, port, database name, user, password) from environment variables and SHALL NOT contain a hardcoded credential literal in source.
3. WHEN the Persistence_Layer establishes a connection to a configured environment, THE Persistence_Layer SHALL use the `asyncpg` async driver through a SQLAlchemy async engine.
4. IF a required connection environment variable for the `Global_Catalog` or the `Tenant_Storage_Pool` is absent or empty at startup, THEN THE Persistence_Layer SHALL raise a configuration error that names the missing variable and SHALL NOT open a partially configured connection.
5. THE Persistence_Layer SHALL expose the `Global_Catalog` connection and the `Tenant_Storage_Pool` connection as distinct connection handles such that a query issued against one handle is executed against its own configured target and not the other.

### Requirement 2: Migration Toolchain

**User Story:** As a backend engineer, I want an Alembic migration toolchain over SQLAlchemy Core in `apps/api`, so that schema changes are versioned, ordered, and reproducible.

#### Acceptance Criteria

1. THE Migration_Runner SHALL be implemented using Alembic with table definitions expressed via SQLAlchemy Core within the `apps/api` project.
2. THE Migration_Runner SHALL maintain an ordered version history in which each migration declares its predecessor, so that the full set of migrations applies in a single deterministic order.
3. WHEN the Migration_Runner is invoked to upgrade to the latest version, THE Migration_Runner SHALL apply every not-yet-applied migration in predecessor order and SHALL record each applied version in the Alembic version table.
4. WHEN the Migration_Runner is invoked to upgrade a target that is already at the latest version and whose schema matches the expected definitions, THE Migration_Runner SHALL make no schema changes and SHALL exit with a success status.
5. IF the Migration_Runner is invoked against a target that is at the latest version but whose schema has drifted from the expected definitions, THEN THE Migration_Runner SHALL apply corrective changes to restore the expected schema definitions.
6. THE Migration_Runner SHALL target the `Global_Catalog` migrations and the `Tenant_Schema_Template` migrations as separately invocable migration sets, so that a `Tenant_Schema_Template` set can be applied into an arbitrary named schema or silo database independently of the `Global_Catalog`.

### Requirement 3: Global Catalog Schema

**User Story:** As a backend engineer, I want the Global Catalog schema created exactly per PRD §2.1, so that identity, tenant routing, assignments, and internal messages persist with the correct structure and constraints.

#### Acceptance Criteria

1. WHEN the `Global_Catalog` migrations are applied to an empty database, THE Migration_Runner SHALL enable the `uuid-ossp` extension and SHALL create the `tenant_tier` enum with values `STARTUP_POOL` and `ENTERPRISE_SILO` and the `user_role` enum with values `SYSTEM_ADMIN`, `COMPANY_OWNER`, `FINANCE_MANAGER`, `DATA_ENTRY`, `EXTERNAL_AUDITOR`, and `CA_PARTNER`.
2. WHEN the `Global_Catalog` migrations are applied, THE Migration_Runner SHALL create the `tenants` table with a `tier` column of type `tenant_tier` defaulting to `STARTUP_POOL`, a nullable `db_connection_string` column, a non-null `target_schema_name` column, and a non-null `region` column defaulting to `eastus2`.
3. WHEN the `Global_Catalog` migrations are applied, THE Migration_Runner SHALL create the `users` table with a `UNIQUE` constraint on `email`.
4. WHEN the `Global_Catalog` migrations are applied, THE Migration_Runner SHALL create the `tenant_assignments` table with an `assigned_role` column of type `user_role`, a non-null `granted_scopes` column of type `TEXT[]`, and a `UNIQUE` constraint on the pair `(user_id, tenant_id)`.
5. WHEN the `Global_Catalog` migrations are applied, THE Migration_Runner SHALL create the `internal_dms` table with a `UNIQUE` constraint on `channel_key`.
6. WHEN the `Global_Catalog` migrations are applied, THE Migration_Runner SHALL create the index `idx_tenant_assignments_user` on `tenant_assignments(user_id)` and the index `idx_internal_dms_channel` on `internal_dms(channel_key)`.
7. IF an attempt is made to insert a second `tenant_assignments` row with a `(user_id, tenant_id)` pair that already exists, THEN THE Global_Catalog SHALL reject the insert with a unique-constraint violation.
8. IF an attempt is made to insert a `tenants` row whose `tier` value is not `STARTUP_POOL` or `ENTERPRISE_SILO`, THEN THE Global_Catalog SHALL reject the insert with an invalid-enum-value error.

### Requirement 4: Per-Tenant Schema Template

**User Story:** As a backend engineer, I want a per-tenant schema template created exactly per PRD §2.2, so that every provisioned tenant has an append-only event log and read-model tables with correct money precision.

#### Acceptance Criteria

1. WHEN the `Tenant_Schema_Template` is applied into a target schema, THE Migration_Runner SHALL create the `events`, `chart_of_accounts`, `projected_ledger_entries`, and `bridge_messages` tables within that target schema.
2. WHEN the `Tenant_Schema_Template` creates the `events` table, THE Migration_Runner SHALL define the `unique_aggregate_version` `UNIQUE` constraint on the pair `(aggregate_id, version)`.
3. THE Tenant_Schema_Template SHALL define `chart_of_accounts.current_balance`, `projected_ledger_entries.debit_amount`, and `projected_ledger_entries.credit_amount` as `NUMERIC(28, 4)` columns.
4. WHEN the `Tenant_Schema_Template` is applied, THE Migration_Runner SHALL create the index `idx_events_search` on `events(aggregate_id, version)` and the index `idx_ledger_accounts` on `projected_ledger_entries(account_id, posted_at)`.
5. IF an attempt is made to insert a second `events` row with an `(aggregate_id, version)` pair that already exists within the same tenant schema, THEN THE Event_Log SHALL reject the insert with a unique-constraint violation.
6. WHEN a `Money_Column` value such as `12345678901234567890.1234` is written and read back, THE Persistence_Layer SHALL return the exact decimal value with four fractional digits preserved and SHALL represent it as a Python `Decimal` rather than a binary floating-point value.

### Requirement 5: Append-Only Event Log

**User Story:** As an auditor, I want the per-tenant event log to be append-only at the persistence boundary, so that recorded history cannot be silently mutated or removed.

#### Acceptance Criteria

1. WHEN a new row is inserted into a tenant's `events` table with an `(aggregate_id, version)` pair not already present, THE Event_Log SHALL accept the insert.
2. IF an `UPDATE` statement targets any existing row of a tenant's `events` table, THEN THE Event_Log SHALL reject the statement and leave the targeted row unchanged.
3. IF a `DELETE` statement targets any existing row of a tenant's `events` table, THEN THE Event_Log SHALL reject the statement and leave the targeted row present.

### Requirement 6: Startup-Pool Schema-Per-Tenant Provisioning

**User Story:** As a platform operator, I want each Startup_Pool_Tenant provisioned into its own named schema inside the Tenant Storage Pool, so that startup tenants are logically isolated within a shared database.

#### Acceptance Criteria

1. WHEN the Schema_Provisioner provisions a `Startup_Pool_Tenant` whose `target_schema_name` does not yet exist, THE Schema_Provisioner SHALL create a new PostgreSQL schema with that name inside the `Tenant_Storage_Pool` and SHALL apply the `Tenant_Schema_Template` into that schema.
2. WHEN the Schema_Provisioner completes provisioning a `Startup_Pool_Tenant`, THE Schema_Provisioner SHALL leave the new schema containing the `events`, `chart_of_accounts`, `projected_ledger_entries`, and `bridge_messages` tables defined by the `Tenant_Schema_Template`.
3. WHERE a `Startup_Pool_Tenant` is provisioned, THE Schema_Provisioner SHALL leave the tenant's `tenants.db_connection_string` value null and SHALL route the tenant to the `Tenant_Storage_Pool`.
4. WHEN the Schema_Provisioner is invoked for a `Startup_Pool_Tenant` whose schema and template tables already exist, THE Schema_Provisioner SHALL complete with a success status and SHALL leave the existing schema and its tables unchanged.
5. IF the Schema_Provisioner fails partway through applying the `Tenant_Schema_Template` to a new schema, THEN THE Schema_Provisioner SHALL report the failure and SHALL NOT mark the tenant as successfully provisioned.

### Requirement 7: Enterprise-Silo Dedicated-Database Provisioning and Routing

**User Story:** As a platform operator, I want each Enterprise_Silo_Tenant provisioned into a dedicated database and routed by its connection string, so that enterprise tenants are physically isolated from the shared pool.

#### Acceptance Criteria

1. WHEN the Schema_Provisioner provisions an `Enterprise_Silo_Tenant`, THE Schema_Provisioner SHALL provision a dedicated database for that tenant, SHALL apply the `Tenant_Schema_Template` into that database, and SHALL record the database's connection string in the tenant's `tenants.db_connection_string` column.
2. WHEN the Schema_Provisioner completes provisioning an `Enterprise_Silo_Tenant`, THE Schema_Provisioner SHALL leave the dedicated database containing the `events`, `chart_of_accounts`, `projected_ledger_entries`, and `bridge_messages` tables defined by the `Tenant_Schema_Template`.
3. IF an `Enterprise_Silo_Tenant` record has a null or empty `db_connection_string` at the time a connection is requested, THEN THE Connection_Resolver SHALL raise a routing error identifying the misconfigured tenant and SHALL NOT fall back to the `Tenant_Storage_Pool`.
4. WHEN the Schema_Provisioner is invoked for an `Enterprise_Silo_Tenant` whose dedicated database and template tables already exist, THE Schema_Provisioner SHALL complete with a success status and SHALL leave the existing database and its tables unchanged.

### Requirement 8: Tenant-Context Connection Resolution and Isolation

**User Story:** As a security engineer, I want a connection resolver keyed off the resolved TenantContext, so that every request reads and writes only its own tenant's data and can never reach another tenant's schema.

#### Acceptance Criteria

1. WHEN the Connection_Resolver receives a `TenantContext` whose tenant is a `Startup_Pool_Tenant`, THE Connection_Resolver SHALL return a connection to the `Tenant_Storage_Pool` whose active search path is set to that tenant's `schema_name`.
2. WHEN the Connection_Resolver receives a `TenantContext` whose tenant is an `Enterprise_Silo_Tenant`, THE Connection_Resolver SHALL return a connection established from that tenant's `db_connection_string`.
3. WHEN a query is executed on a connection returned by the Connection_Resolver for a given `TenantContext`, THE Connection_Resolver SHALL ensure that the query resolves unqualified table names to that tenant's schema and to no other tenant's schema.
4. IF a `TenantContext` references a `tenant_id` that has no corresponding row in the `Global_Catalog` `tenants` table, THEN THE Connection_Resolver SHALL raise a resolution error and SHALL NOT return a connection.
5. THE Connection_Resolver SHALL determine the routing target (`Tenant_Storage_Pool` schema versus `Enterprise_Silo_Tenant` database) solely from the tenant's `Tenant_Tier` and routing fields, independent of any client-supplied schema or connection value other than the validated `TenantContext`.
6. WHEN the Connection_Resolver resolves a connection for tenant A and subsequently resolves a connection for tenant B, THE Connection_Resolver SHALL produce for tenant B an active schema or database equal to tenant B's own routing target and not equal to tenant A's routing target.

### Requirement 9: Migration Idempotency and Repeatability

**User Story:** As a release engineer, I want migrations and template application to be idempotent and repeatable, so that re-running them is safe and yields the same schema state.

#### Acceptance Criteria

1. WHEN the `Global_Catalog` migrations are applied to a database that is already fully migrated, THE Migration_Runner SHALL make no further schema changes and SHALL exit with a success status.
2. WHEN the `Tenant_Schema_Template` is applied to a target that already contains the template tables at the current version, THE Schema_Provisioner SHALL make no further schema changes and SHALL exit with a success status.
3. WHEN the same `Global_Catalog` migration set is applied to two independent empty databases, THE Migration_Runner SHALL produce the same set of tables, columns, enums, constraints, and indexes in both databases.
4. WHEN a tenant schema is provisioned and then the same `Tenant_Schema_Template` version is applied a second time to that schema, THE Schema_Provisioner SHALL leave the table, constraint, and index definitions identical to their state after the first application.

### Requirement 10: Bootstrap and Seed Path

**User Story:** As a developer of later specs, I want a bootstrap routine that initializes the catalog and provisions at least one tenant, so that I can connect to a working data layer without manual setup.

#### Acceptance Criteria

1. WHEN the Bootstrap_Routine runs against empty `Global_Catalog` and `Tenant_Storage_Pool` environments, THE Bootstrap_Routine SHALL apply the `Global_Catalog` migrations and SHALL provision at least one `Startup_Pool_Tenant` with its tenant schema and `Tenant_Schema_Template` tables.
2. WHEN the Bootstrap_Routine creates a seed tenant, THE Bootstrap_Routine SHALL insert a corresponding `tenants` row whose `target_schema_name` matches the provisioned schema name.
3. WHEN the Bootstrap_Routine completes, THE Bootstrap_Routine SHALL leave the seed tenant resolvable by the Connection_Resolver using a `TenantContext` carrying that tenant's `tenant_id` and `schema_name`.
4. WHEN the Bootstrap_Routine is run a second time against already-bootstrapped environments, THE Bootstrap_Routine SHALL complete with a success status and SHALL NOT create duplicate tenant rows or schemas.
