# Design Document: Data Persistence Foundation (Unified FinOps Engine)

## Overview

This document specifies the design for the **Data Persistence Foundation** of the Unified FinOps Engine ("LedgerMind") — the data layer that the prior `finops-platform-scaffold` deliberately stubbed out. It builds, inside the existing Python `apps/api` project, the persistence machinery mandated by `docs/prd.md` §1.2 (dual PostgreSQL environments) and §2 (the Global Catalog schema and the per-tenant schema template), and nothing above it.

The scope is the **foundational data plane**: connection configuration for two isolated Azure Database for PostgreSQL Flexible Server logical environments, an Alembic + SQLAlchemy Core migration toolchain producing two independently invocable migration sets, schema-per-tenant provisioning for `STARTUP_POOL` tenants, dedicated-database provisioning for `ENTERPRISE_SILO` tenants, a tier-driven `Connection_Resolver` that maps a validated `TenantContext` to the correct connection and active schema under strict isolation, append-only enforcement of the event log at the database boundary, and a bootstrap/seed path. Domain logic — event appending, the hash chain, double-entry rules, projections — is explicitly out of scope and deferred to later specs; this layer only creates the tables and constraints those specs will populate.

The design inherits the scaffold's architectural posture: the FastAPI service is the **driving/inbound adapter** in the Polyglot Hexagonal model, and the persistence layer added here is a **driven/outbound adapter** owned by `apps/api`. It already owns `TenantContext` and the JWT/BOLA `get_tenant_context` guard; the `Connection_Resolver` consumes that validated context and is therefore the natural home for tenant routing. Two cross-cutting invariants drive every decision below: **money is exact decimal, never binary float** (`NUMERIC(28, 4)` ⇄ Python `Decimal`), and **tenant isolation is absolute** (a request for tenant A can never read or write tenant B's schema or database).

This document provides both the **high-level design** (topology, component boundaries, data models, sequence flows) and the **low-level design** (module layout, function signatures with formal pre/postconditions in the scaffold's style, and algorithmic pseudocode), followed by a Correctness Properties section that maps universally-quantified properties to the requirements for later property-based testing with pytest + Hypothesis.

---

## High-Level Design

## Architecture

### Persistence topology (PRD §1.2)

Two physically distinct PostgreSQL targets, each reached through its own async engine. The `Tenant_Storage_Pool` holds one named schema per `STARTUP_POOL` tenant; each `ENTERPRISE_SILO` tenant lives in its own dedicated database reached through a per-silo engine resolved lazily from the tenant's `db_connection_string`.

```mermaid
graph TD
    subgraph Api["apps/api (Python inbound adapter)"]
        TC["TenantContext<br/>(from get_tenant_context)"]
        CR["Connection_Resolver"]
        SP["Schema_Provisioner"]
        MR["Migration_Runner (Alembic)"]
        DB["db config + engine registry<br/>(env-var driven, fail-fast)"]
    end

    subgraph PG["Azure DB for PostgreSQL Flexible Server"]
        GC[("Global_Catalog DB<br/>schema: global_catalog")]
        POOL[("Tenant_Storage_Pool DB<br/>schema: tenant_&lt;uuid&gt; per startup tenant")]
        SILO1[("Enterprise silo DB #1<br/>(dedicated)")]
        SILON[("Enterprise silo DB #N<br/>(dedicated)")]
    end

    TC --> CR
    DB --> CR
    DB --> SP
    DB --> MR
    CR -->|lookup tenant row| GC
    CR -->|STARTUP_POOL: search_path=schema_name| POOL
    CR -->|ENTERPRISE_SILO: db_connection_string| SILO1
    CR -->|ENTERPRISE_SILO: db_connection_string| SILON
    MR -->|global_catalog migration set| GC
    SP -->|CREATE SCHEMA + template set| POOL
    SP -->|CREATE DATABASE + template set| SILO1
```

### Migration-set boundaries (PRD §2.1 / §2.2)

The two PRD schemas become two **independently invocable Alembic migration sets** sharing one Alembic installation but with separate version histories and separate `env.py` configuration:

| Migration set | PRD source | Applied to | Version table location |
|---|---|---|---|
| **`global_catalog`** | §2.1 — identity, routing, assignments, DMs | the `Global_Catalog` database, fixed `global_catalog` schema | `global_catalog.alembic_version` |
| **`tenant_template`** | §2.2 — `events`, `chart_of_accounts`, `projected_ledger_entries`, `bridge_messages` | an arbitrary target schema (pool) or silo database, named at invocation | `<target_schema>.alembic_version` (one per tenant) |

The `tenant_template` set is **parameterized by target schema** — the same versioned migrations apply into `tenant_a`, `tenant_b`, or a silo database's `public` schema. Each target carries its **own** `alembic_version` row inside its own schema, so version tracking is per-tenant and idempotency is per-target (Req 2.6, 9.2, 9.4).

### Engine registry and connection handles (Req 1)

A single configuration module reads all connection parameters from environment variables at import/startup and constructs exactly two long-lived async engines plus a bounded cache of per-silo engines:

| Handle | Type | Source | Purpose |
|---|---|---|---|
| `global_catalog_engine` | `AsyncEngine` | `GLOBAL_CATALOG_*` env vars | identity/routing reads & catalog migrations |
| `tenant_pool_engine` | `AsyncEngine` | `TENANT_POOL_*` env vars | all startup-pool tenant schemas |
| `silo_engines[conn_str]` | `AsyncEngine` (cached) | a tenant's `db_connection_string` | one dedicated enterprise database |

The two base engines are **distinct handles**: a statement issued on one is executed against its own configured target and never the other (Req 1.5). Missing/empty required variables raise a `PersistenceConfigError` naming the variable, before any engine is opened (Req 1.4, fail-fast).

### Architectural boundaries

| Hexagonal role | Artifact (this spec) | Responsibility |
|---|---|---|
| **Driven / Outbound Adapter** | `Connection_Resolver`, engine registry | Map a validated `TenantContext` to a connection + active schema; enforce isolation. |
| **Provisioning control plane** | `Schema_Provisioner`, `Bootstrap_Routine` | Create tenant storage (schema or database) and apply the template. |
| **Schema authority** | Alembic migration sets + SQLAlchemy Core `MetaData` | The single source of truth for DDL (PRD §2.1 / §2.2). |
| **Persistence boundary guard** | append-only trigger in the template | Reject `UPDATE`/`DELETE` on `events` at the DB itself. |

---

## Components and Interfaces

### Component 1: `db/config.py` — Connection configuration & engine registry

**Purpose**: Read connection parameters from the environment, validate presence, and expose the two base engines plus a silo-engine factory. The sole place engines are constructed.

**Interface**:
```python
@dataclass(frozen=True)
class DbSettings:
    host: str
    port: int
    database: str
    user: str
    password: str          # never logged; sourced from env (Key Vault in prod)

    def async_url(self) -> str: ...   # "postgresql+asyncpg://..."

def load_settings(prefix: str) -> DbSettings: ...
    # prefix in {"GLOBAL_CATALOG", "TENANT_POOL"}

class EngineRegistry:
    global_catalog_engine: AsyncEngine
    tenant_pool_engine: AsyncEngine
    def silo_engine(self, db_connection_string: str) -> AsyncEngine: ...
    async def dispose_all(self) -> None: ...

def build_registry() -> EngineRegistry: ...   # fail-fast on missing vars
```

**Responsibilities**:
- Read `GLOBAL_CATALOG_HOST|PORT|DB|USER|PASSWORD` and `TENANT_POOL_HOST|PORT|DB|USER|PASSWORD`.
- Raise `PersistenceConfigError("<VAR> is missing or empty")` on any absent/empty required variable (Req 1.2, 1.4).
- Construct `create_async_engine(... , poolclass=..., echo=False)` per handle; reuse silo engines via an internal dict keyed by connection string (Req 1.3, 1.5).

### Component 2: `db/tables.py` — SQLAlchemy Core table definitions

**Purpose**: Express PRD §2.1 and §2.2 DDL as two `MetaData` objects (`global_metadata`, `tenant_metadata`) so Alembic autogeneration and direct DDL share one authority. See **Data Models** for the full definitions.

**Responsibilities**:
- Define enums `tenant_tier`, `user_role`; tables `tenants`, `users`, `tenant_assignments`, `internal_dms` (catalog) and `events`, `chart_of_accounts`, `projected_ledger_entries`, `bridge_messages` (template).
- Encode every constraint and index from the PRD verbatim, with `Numeric(28, 4, asdecimal=True)` for all `Money_Column`s.

### Component 3: `migrations/` — Migration_Runner (Alembic, two sets)

**Purpose**: Apply the catalog and template migration sets in deterministic predecessor order; track per-target versions.

**Interface** (programmatic + CLI):
```python
def upgrade_global_catalog(engine: AsyncEngine) -> None: ...
def upgrade_tenant_template(engine: AsyncEngine, target_schema: str) -> None: ...
    # target_schema validated SQL-safe; "public" for a silo database
```
```bash
# CLI equivalents (sync engine, per Req — migrations may run synchronously)
alembic -n global_catalog upgrade head
alembic -n tenant_template -x schema=tenant_<uuid> upgrade head
```

**Responsibilities**:
- Two `[alembic]` sections in `alembic.ini`, each with its own `script_location` and version history (Req 2.1, 2.2, 2.6).
- The `tenant_template` `env.py` reads `-x schema=<name>` (or the programmatic `target_schema`), sets `version_table_schema=<name>` and a `schema_translate_map={None: <name>}` so unqualified template tables resolve into the target schema and each target gets its own `alembic_version` (Req 2.6, 9.4).
- `upgrade head` applies only not-yet-applied revisions and is a no-op at head (Req 2.3, 2.4, 9.1, 9.2).

### Component 4: `provisioning/schema_provisioner.py` — Schema_Provisioner

**Purpose**: Create a tenant's storage location and apply the template into it; two paths keyed by tier.

**Interface**:
```python
async def provision_startup_pool_tenant(
    registry: EngineRegistry, catalog: AsyncEngine, *, tenant_id: UUID, schema_name: str
) -> ProvisionResult: ...

async def provision_enterprise_silo_tenant(
    registry: EngineRegistry, catalog: AsyncEngine, *,
    tenant_id: UUID, silo_dsn: str, admin_dsn: str,
) -> ProvisionResult: ...
```

**Responsibilities**:
- Startup path: validate `schema_name`, `CREATE SCHEMA IF NOT EXISTS`, apply `tenant_template` head into it, then mark the tenant provisioned **only after** the template fully applies (Req 6.1, 6.2, 6.5).
- Silo path: `CREATE DATABASE` over an **elevated/admin connection** (cannot run in a transaction block; on managed Azure Postgres the server admin role holds `CREATEDB`), apply the template into the new database's `public` schema, then write `tenants.db_connection_string` **only after** success (Req 7.1, 7.2).
- Both paths are idempotent: a fully-provisioned target re-invocation is a success no-op (Req 6.4, 7.4, 9.4).

### Component 5: `db/connection_resolver.py` — Connection_Resolver

**Purpose**: Given a validated `TenantContext`, return a connection scoped to exactly that tenant's storage, or raise.

**Interface**:
```python
@dataclass(frozen=True)
class ResolvedConnection:
    engine: AsyncEngine
    schema_name: str | None         # set for STARTUP_POOL; None for silo public

@asynccontextmanager
async def resolve_connection(
    registry: EngineRegistry, catalog: AsyncEngine, ctx: TenantContext
) -> AsyncIterator[AsyncConnection]: ...
```

**Responsibilities**:
- Look up the `tenants` row by `ctx.tenant_id` in the `Global_Catalog`; unknown id → `TenantResolutionError`, no connection (Req 8.4).
- `STARTUP_POOL` → `tenant_pool_engine` connection with `schema_translate_map={None: schema_name}` (safe identifier quoting) so unqualified names resolve to that schema and no other (Req 8.1, 8.3, 8.6).
- `ENTERPRISE_SILO` → connection from `db_connection_string`; null/empty → `SiloRoutingError`, **no fallback to the pool** (Req 8.2, 7.3).
- Routing target derived **solely** from the tenant row's tier and routing fields, never from client-supplied values beyond the validated context (Req 8.5).

### Component 6: `provisioning/bootstrap.py` — Bootstrap_Routine

**Purpose**: Bring an empty environment to a working, resolvable state for later specs.

**Interface**:
```python
async def bootstrap(registry: EngineRegistry, *, seed_schema: str = "tenant_seed") -> BootstrapResult: ...
```

**Responsibilities**:
- Apply the `global_catalog` set; provision one `STARTUP_POOL` tenant (schema + template); insert a matching `tenants` row whose `target_schema_name` equals the provisioned schema (Req 10.1, 10.2).
- Leave the seed tenant resolvable via a `TenantContext` carrying its `tenant_id`/`schema_name` (Req 10.3); a second run is a success no-op with no duplicate rows/schemas (Req 10.4).

---

## Data Models

Table definitions are SQLAlchemy Core, split across two `MetaData` objects. They reproduce PRD §2.1 and §2.2 exactly.

### Catalog metadata (`global_catalog` schema — PRD §2.1)

```python
global_metadata = MetaData(schema="global_catalog")

tenant_tier = pg.ENUM("STARTUP_POOL", "ENTERPRISE_SILO", name="tenant_tier", metadata=global_metadata)
user_role = pg.ENUM(
    "SYSTEM_ADMIN", "COMPANY_OWNER", "FINANCE_MANAGER",
    "DATA_ENTRY", "EXTERNAL_AUDITOR", "CA_PARTNER",
    name="user_role", metadata=global_metadata,
)

tenants = Table(
    "tenants", global_metadata,
    Column("id", pg.UUID(as_uuid=True), primary_key=True, server_default=text("uuid_generate_v4()")),
    Column("name", String(255), nullable=False),
    Column("tier", tenant_tier, nullable=False, server_default=text("'STARTUP_POOL'")),
    Column("db_connection_string", Text, nullable=True),   # only for ENTERPRISE_SILO
    Column("target_schema_name", String(63), nullable=False),
    Column("region", String(31), nullable=False, server_default=text("'eastus2'")),
    Column("created_at", pg.TIMESTAMP(timezone=True), nullable=False, server_default=text("NOW()")),
)

users = Table(
    "users", global_metadata,
    Column("id", pg.UUID(as_uuid=True), primary_key=True, server_default=text("uuid_generate_v4()")),
    Column("email", String(255), nullable=False, unique=True),
    Column("password_hash", String(255), nullable=False),
    Column("first_name", String(100), nullable=False),
    Column("last_name", String(100), nullable=False),
    Column("is_active", Boolean, nullable=False, server_default=text("TRUE")),
    Column("created_at", pg.TIMESTAMP(timezone=True), nullable=False, server_default=text("NOW()")),
)

tenant_assignments = Table(
    "tenant_assignments", global_metadata,
    Column("id", pg.UUID(as_uuid=True), primary_key=True, server_default=text("uuid_generate_v4()")),
    Column("user_id", pg.UUID(as_uuid=True), ForeignKey("global_catalog.users.id", ondelete="CASCADE"), nullable=False),
    Column("tenant_id", pg.UUID(as_uuid=True), ForeignKey("global_catalog.tenants.id", ondelete="CASCADE"), nullable=False),
    Column("assigned_role", user_role, nullable=False),
    Column("granted_scopes", pg.ARRAY(Text), nullable=False),
    Column("created_at", pg.TIMESTAMP(timezone=True), nullable=False, server_default=text("NOW()")),
    UniqueConstraint("user_id", "tenant_id", name="unique_user_tenant_assignment"),
    Index("idx_tenant_assignments_user", "user_id"),
)

internal_dms = Table(
    "internal_dms", global_metadata,
    Column("id", pg.UUID(as_uuid=True), primary_key=True, server_default=text("uuid_generate_v4()")),
    Column("channel_key", String(255), nullable=False, unique=True),
    Column("sender_id", pg.UUID(as_uuid=True), ForeignKey("global_catalog.users.id"), nullable=False),
    Column("recipient_id", pg.UUID(as_uuid=True), ForeignKey("global_catalog.users.id"), nullable=False),
    Column("encrypted_payload", Text, nullable=False),
    Column("created_at", pg.TIMESTAMP(timezone=True), nullable=False, server_default=text("NOW()")),
    Index("idx_internal_dms_channel", "channel_key"),
)
```

**Validation rules**:
- `tier` defaults to `STARTUP_POOL`; an out-of-enum value is rejected by PostgreSQL (Req 3.8).
- `(user_id, tenant_id)` and `channel_key` and `email` uniqueness enforced at the DB (Req 3.3, 3.4, 3.5, 3.7).
- The `global_catalog` migration enables `uuid-ossp` before any `uuid_generate_v4()` default is used (Req 3.1).

### Template metadata (per-tenant — PRD §2.2)

```python
tenant_metadata = MetaData()   # schema is bound at apply time via schema_translate_map

events = Table(
    "events", tenant_metadata,
    Column("id", BigInteger, primary_key=True, autoincrement=True),     # BIGSERIAL
    Column("event_id", pg.UUID(as_uuid=True), nullable=False, unique=True, server_default=text("uuid_generate_v4()")),
    Column("aggregate_type", String(63), nullable=False),
    Column("aggregate_id", pg.UUID(as_uuid=True), nullable=False),
    Column("version", Integer, nullable=False),
    Column("event_type", String(63), nullable=False),
    Column("data", pg.JSONB, nullable=False),
    Column("metadata", pg.JSONB, nullable=False),
    Column("created_at", pg.TIMESTAMP(timezone=True), nullable=False, server_default=text("NOW()")),
    UniqueConstraint("aggregate_id", "version", name="unique_aggregate_version"),
    Index("idx_events_search", "aggregate_id", "version"),
)

chart_of_accounts = Table(
    "chart_of_accounts", tenant_metadata,
    Column("id", pg.UUID(as_uuid=True), primary_key=True, server_default=text("uuid_generate_v4()")),
    Column("account_number", String(31), nullable=False, unique=True),
    Column("account_name", String(127), nullable=False),
    Column("account_type", String(63), nullable=False),
    Column("current_balance", Numeric(28, 4, asdecimal=True), nullable=False, server_default=text("0.0000")),
    Column("is_active", Boolean, nullable=False, server_default=text("TRUE")),
)

projected_ledger_entries = Table(
    "projected_ledger_entries", tenant_metadata,
    Column("id", pg.UUID(as_uuid=True), primary_key=True, server_default=text("uuid_generate_v4()")),
    Column("source_event_id", pg.UUID(as_uuid=True), nullable=False),
    Column("journal_entry_id", pg.UUID(as_uuid=True), nullable=False),
    Column("account_id", pg.UUID(as_uuid=True), ForeignKey("chart_of_accounts.id"), nullable=False),
    Column("debit_amount", Numeric(28, 4, asdecimal=True), nullable=False, server_default=text("0.0000")),
    Column("credit_amount", Numeric(28, 4, asdecimal=True), nullable=False, server_default=text("0.0000")),
    Column("description", Text),
    Column("posted_at", pg.TIMESTAMP(timezone=True), nullable=False),
    Index("idx_ledger_accounts", "account_id", "posted_at"),
)

bridge_messages = Table(
    "bridge_messages", tenant_metadata,
    Column("id", pg.UUID(as_uuid=True), primary_key=True, server_default=text("uuid_generate_v4()")),
    Column("originating_firm_id", pg.UUID(as_uuid=True), nullable=False),
    Column("sender_id", pg.UUID(as_uuid=True), nullable=False),
    Column("message_body", Text, nullable=False),
    Column("associated_entity_type", String(63)),
    Column("associated_entity_id", pg.UUID(as_uuid=True)),
    Column("created_at", pg.TIMESTAMP(timezone=True), nullable=False, server_default=text("NOW()")),
)
```

**Validation rules**:
- All three `Money_Column`s are `NUMERIC(28, 4)` and map to Python `Decimal` (`asdecimal=True`); asyncpg returns `Decimal`, so a written value such as `12345678901234567890.1234` round-trips exactly with four fractional digits and no IEEE-754 mutation (Req 4.3, 4.6).
- `unique_aggregate_version` on `(aggregate_id, version)` rejects duplicate versions for an aggregate (Req 4.2, 4.5).
- The named indexes `idx_events_search` and `idx_ledger_accounts` are created with the template (Req 4.4).

### Append-only enforcement (Event_Log — Req 5)

The template's final migration installs a trigger that blocks mutation of `events` rows:

```sql
CREATE OR REPLACE FUNCTION reject_event_mutation() RETURNS trigger AS $$
BEGIN
    RAISE EXCEPTION 'events is append-only: % is not permitted', TG_OP
        USING ERRCODE = 'restrict_violation';
END;
$$ LANGUAGE plpgsql;

CREATE TRIGGER events_append_only
    BEFORE UPDATE OR DELETE ON events
    FOR EACH ROW EXECUTE FUNCTION reject_event_mutation();
```

**Mechanism choice — trigger over privilege REVOKE.** Two mechanisms can enforce append-only at the boundary: (a) a `BEFORE UPDATE/DELETE` trigger that `RAISE`s, or (b) `REVOKE UPDATE, DELETE ON events FROM <app_role>`. We choose the **trigger** because:
1. **It travels with the schema template.** The trigger is created by the same migration that creates `events`, so every provisioned schema and every silo database is protected identically and automatically. A `REVOKE` depends on knowing the exact runtime role per environment (pool vs. each silo, where the app may connect as the database owner) and is easy to omit on a new silo.
2. **Owner immunity.** PostgreSQL table owners (and superusers) bypass column/table privileges, so a `REVOKE` is ineffective when the app connects as the schema/database owner — which is common on managed Azure Postgres. A trigger fires regardless of role.
3. **It fails loudly and testably.** `INSERT` is accepted; any `UPDATE`/`DELETE` raises a deterministic error, leaving the targeted row unchanged/present (Req 5.2, 5.3) — a clean target for a property test. `REVOKE` produces a permission error that is harder to assert uniformly across roles.

(`TRUNCATE` is a table-level operation a `FOR EACH ROW` trigger does not catch; the template additionally `REVOKE`s `TRUNCATE` on `events` as defense in depth, but the row-level append-only guarantee rests on the trigger.)

---

## Sequence Diagrams

### Flow 1: Startup-pool provisioning

```mermaid
sequenceDiagram
    participant Op as Provisioner caller
    participant SP as Schema_Provisioner
    participant POOL as Tenant_Storage_Pool
    participant MR as Migration_Runner (tenant_template)
    participant GC as Global_Catalog

    Op->>SP: provision_startup_pool_tenant(tenant_id, schema_name)
    SP->>SP: validate schema_name (SQL-safe regex)
    SP->>POOL: CREATE SCHEMA IF NOT EXISTS <schema_name>
    SP->>MR: upgrade_tenant_template(pool_engine, schema_name)
    alt template applied fully
        MR-->>SP: head reached (events, coa, ple, bridge + trigger)
        SP->>GC: mark tenant provisioned (db_connection_string=NULL)
        SP-->>Op: ProvisionResult(success)
    else failure partway
        MR-->>SP: error
        SP-->>Op: ProvisionResult(failed) — tenant NOT marked provisioned
    end
```

### Flow 2: Enterprise-silo provisioning

```mermaid
sequenceDiagram
    participant Op as Provisioner caller
    participant SP as Schema_Provisioner
    participant ADM as Admin connection (CREATEDB)
    participant SILO as New silo database
    participant MR as Migration_Runner (tenant_template)
    participant GC as Global_Catalog

    Op->>SP: provision_enterprise_silo_tenant(tenant_id, silo_dsn, admin_dsn)
    SP->>ADM: CREATE DATABASE <db> (autocommit, not in txn)
    SP->>SILO: connect via silo_dsn
    SP->>MR: upgrade_tenant_template(silo_engine, "public")
    alt template applied fully
        MR-->>SP: head reached
        SP->>GC: UPDATE tenants SET db_connection_string = silo_dsn
        SP-->>Op: ProvisionResult(success)
    else failure partway
        MR-->>SP: error
        SP-->>Op: ProvisionResult(failed) — db_connection_string left NULL
    end
```

### Flow 3: Connection resolution (tier routing + isolation)

```mermaid
sequenceDiagram
    participant Req as Request (TenantContext)
    participant CR as Connection_Resolver
    participant GC as Global_Catalog
    participant POOL as Tenant_Storage_Pool
    participant SILO as Silo database

    Req->>CR: resolve_connection(ctx)
    CR->>GC: SELECT tier, db_connection_string, target_schema_name WHERE id = ctx.tenant_id
    alt no row
        CR-->>Req: raise TenantResolutionError (no connection)
    else STARTUP_POOL
        CR->>CR: validate schema_name SQL-safe
        CR->>POOL: connect, schema_translate_map={None: schema_name}
        POOL-->>CR: connection scoped to schema_name only
        CR-->>Req: AsyncConnection
    else ENTERPRISE_SILO with db_connection_string
        CR->>SILO: connect via db_connection_string (cached engine)
        CR-->>Req: AsyncConnection
    else ENTERPRISE_SILO null/empty db_connection_string
        CR-->>Req: raise SiloRoutingError (no pool fallback)
    end
```

---

## Low-Level Design

## Directory Layout

```
apps/api/
├── pyproject.toml                 # + sqlalchemy[asyncio], asyncpg, alembic
├── alembic.ini                    # two named sections: [global_catalog], [tenant_template]
├── src/finops_api/
│   ├── auth.py                    # existing — owns TenantContext
│   └── db/
│       ├── config.py              # DbSettings, EngineRegistry, build_registry
│       ├── tables.py              # global_metadata + tenant_metadata
│       ├── identifiers.py         # is_safe_schema_name, assert_safe_schema_name
│       ├── connection_resolver.py # resolve_connection, ResolvedConnection
│       ├── errors.py              # PersistenceConfigError, TenantResolutionError, SiloRoutingError
│       └── provisioning/
│           ├── schema_provisioner.py
│           └── bootstrap.py
└── migrations/
    ├── global_catalog/
    │   ├── env.py                 # binds global_catalog schema + version table
    │   └── versions/*.py
    └── tenant_template/
        ├── env.py                 # reads -x schema=<name>; schema_translate_map + version_table_schema
        └── versions/*.py
```

## Key Functions with Formal Specifications

### Function: `load_settings` (db/config.py)

```python
def load_settings(prefix: str) -> DbSettings
```

**Preconditions:**
- `prefix ∈ {"GLOBAL_CATALOG", "TENANT_POOL"}`.

**Postconditions:**
- Returns a `DbSettings` whose fields are read from `f"{prefix}_HOST|PORT|DB|USER|PASSWORD"`.
- Raises `PersistenceConfigError` naming the first missing/empty variable; no engine is constructed (Req 1.4).
- No connection literal appears in source — every value comes from the environment (Req 1.2).

### Function: `is_safe_schema_name` / `assert_safe_schema_name` (db/identifiers.py)

```python
def is_safe_schema_name(name: str) -> bool
def assert_safe_schema_name(name: str) -> str   # returns name or raises
```

**Preconditions:**
- `name` is a string.

**Postconditions:**
- `is_safe_schema_name(name)` is true **iff** `name` matches `^[a-z_][a-z0-9_]{0,62}$` (PostgreSQL identifier rules, ≤ 63 bytes, no quoting needed, no injection vector).
- `assert_safe_schema_name(name)` returns `name` when safe and raises `ValueError` otherwise; it is the **only** way a schema name reaches a `CREATE SCHEMA`/`search_path`/`schema_translate_map` site.
- Pure; no I/O.

### Function: `resolve_connection` (db/connection_resolver.py)

```python
@asynccontextmanager
async def resolve_connection(
    registry: EngineRegistry, catalog: AsyncEngine, ctx: TenantContext
) -> AsyncIterator[AsyncConnection]
```

**Preconditions:**
- `ctx` is a `TenantContext` already validated by `get_tenant_context` (authenticated, BOLA-checked).
- `registry` engines were built by `build_registry()`.

**Postconditions:**
- Looks up the `tenants` row by `ctx.tenant_id`. If none exists, raises `TenantResolutionError` and yields **no** connection (Req 8.4).
- If `tier = STARTUP_POOL`, yields a `tenant_pool_engine` connection whose `schema_translate_map = {None: target_schema_name}`; unqualified table names resolve to that schema and to no other (Req 8.1, 8.3).
- If `tier = ENTERPRISE_SILO` and `db_connection_string` is non-empty, yields a connection from the cached silo engine for that DSN (Req 8.2).
- If `tier = ENTERPRISE_SILO` and `db_connection_string` is null/empty, raises `SiloRoutingError` naming the tenant and never falls back to the pool (Req 7.3, 8.2).
- The routing target is a pure function of the tenant row's `tier`/routing fields and `ctx.tenant_id`; no other client-supplied value influences it (Req 8.5). For two contexts A then B, the connection yielded for B targets B's own schema/database, never A's (Req 8.6).

### Function: `provision_startup_pool_tenant` (provisioning/schema_provisioner.py)

```python
async def provision_startup_pool_tenant(
    registry: EngineRegistry, catalog: AsyncEngine, *, tenant_id: UUID, schema_name: str
) -> ProvisionResult
```

**Preconditions:**
- `schema_name` satisfies `is_safe_schema_name`.
- `tenant_id` identifies a `tenants` row (or one is created by the caller/bootstrap).

**Postconditions:**
- On success, the schema exists and contains `events`, `chart_of_accounts`, `projected_ledger_entries`, `bridge_messages` (with the append-only trigger), `db_connection_string` is left NULL, and the tenant is marked provisioned (Req 6.1, 6.2, 6.3).
- If the template application fails partway, returns a failed result and does **not** mark the tenant provisioned (Req 6.5).
- Re-invocation against an already-provisioned schema is a success no-op leaving schema and tables unchanged (Req 6.4, 9.4).

### Function: `provision_enterprise_silo_tenant` (provisioning/schema_provisioner.py)

```python
async def provision_enterprise_silo_tenant(
    registry: EngineRegistry, catalog: AsyncEngine, *,
    tenant_id: UUID, silo_dsn: str, admin_dsn: str
) -> ProvisionResult
```

**Preconditions:**
- `admin_dsn` connects as a role holding `CREATEDB` (the Azure Postgres server admin).
- `silo_dsn` addresses the dedicated database to create.

**Postconditions:**
- On success, the dedicated database exists with the four template tables + trigger, and `tenants.db_connection_string = silo_dsn` is recorded **only after** the template fully applies (Req 7.1, 7.2).
- `CREATE DATABASE` runs in autocommit (it cannot execute inside a transaction block).
- If the template fails partway, `db_connection_string` is left NULL and the tenant is not marked provisioned.
- Re-invocation against an already-provisioned silo is a success no-op (Req 7.4, 9.4).

### Function: `bootstrap` (provisioning/bootstrap.py)

```python
async def bootstrap(registry: EngineRegistry, *, seed_schema: str = "tenant_seed") -> BootstrapResult
```

**Preconditions:**
- `Global_Catalog` and `Tenant_Storage_Pool` engines are configured and reachable.

**Postconditions:**
- Applies the `global_catalog` set and provisions ≥ 1 startup-pool tenant with its schema + template tables (Req 10.1).
- Inserts a `tenants` row whose `target_schema_name` equals the provisioned schema (Req 10.2).
- The seed tenant is resolvable by `resolve_connection` using a `TenantContext` carrying its `tenant_id`/`schema_name` (Req 10.3).
- A second run is a success no-op with no duplicate rows or schemas (Req 10.4).

## Algorithmic Pseudocode

### Algorithm: Connection resolution

```pascal
ALGORITHM resolveConnection(registry, catalog, ctx)
INPUT:  registry, catalog engine, ctx : TenantContext (already authenticated/BOLA-checked)
OUTPUT: an AsyncConnection scoped to ctx's tenant, OR a raised error

BEGIN
  row ← SELECT tier, db_connection_string, target_schema_name
        FROM global_catalog.tenants WHERE id = ctx.tenant_id
  IF row = NULL THEN
    RAISE TenantResolutionError(ctx.tenant_id)         // Req 8.4
  END IF

  IF row.tier = 'STARTUP_POOL' THEN
    schema ← assertSafeSchemaName(row.target_schema_name)   // Req: SQL-safe
    conn ← registry.tenant_pool_engine.connect()
    conn.execution_options(schema_translate_map = {NULL: schema})  // Req 8.1, 8.3
    RETURN conn
  ELSE  // ENTERPRISE_SILO
    IF row.db_connection_string IS NULL OR empty THEN
      RAISE SiloRoutingError(ctx.tenant_id)             // Req 7.3, 8.2 (no fallback)
    END IF
    conn ← registry.silo_engine(row.db_connection_string).connect()
    RETURN conn                                          // Req 8.2
  END IF
END
```

**Preconditions:** `ctx` validated; engines built.
**Postconditions:** returns a connection scoped to exactly `ctx.tenant_id`'s storage, or raises; routing depends only on the tenant row (Req 8.5, 8.6).

### Algorithm: Idempotent template application into a target

```pascal
ALGORITHM upgradeTenantTemplate(engine, target_schema)
INPUT:  engine, target_schema (SQL-safe; "public" for a silo)
OUTPUT: target at head, OR raised error

BEGIN
  assertSafeSchemaName(target_schema)
  cfg ← alembicConfig(section="tenant_template")
  cfg.set(version_table_schema = target_schema)              // per-tenant version table
  cfg.set(schema_translate_map = {NULL: target_schema})      // Req 2.6, 9.4
  current ← alembic.current(engine, cfg)
  IF current = head THEN
    RETURN success                                           // no-op (Req 9.2)
  END IF
  FOR each revision r IN pendingRevisions(current → head) DO  // predecessor order (Req 2.2)
    apply(r, engine, cfg)
  END FOR
  RETURN success                                             // Req 2.3
END
```

**Preconditions:** `target_schema` exists (schema created, or silo `public`).
**Postconditions:** target contains the template tables/constraints/indexes/trigger at head; identical for two independent targets (Req 9.3, 9.4).

---

## Correctness Properties

*A property is a characteristic or behavior that should hold true across all valid executions of a system — essentially, a formal statement about what the system should do. Properties serve as the bridge between human-readable specifications and machine-verifiable correctness guarantees.*

The prework analysis below classifies every acceptance criterion before the properties are derived from it.


### Property 1: Configuration is fully environment-sourced

*For any* prefix `p ∈ {GLOBAL_CATALOG, TENANT_POOL}` and any assignment of values to that prefix's `HOST/PORT/DB/USER/PASSWORD` environment variables, `load_settings(p)` returns a `DbSettings` whose fields equal exactly those environment values, and the constructed async URL embeds them verbatim — no value originates from a source literal.

**Validates: Requirements 1.2**

### Property 2: Fail-fast on any missing connection variable

*For any* single required connection variable removed or set empty for either environment, `build_registry()` raises a `PersistenceConfigError` whose message names that exact variable, and no engine is constructed before the error is raised.

**Validates: Requirements 1.4**

### Property 3: SQL-safe schema-name validation

*For any* string `s`, `is_safe_schema_name(s)` is true **iff** `s` matches the PostgreSQL identifier grammar `^[a-z_][a-z0-9_]{0,62}$`; consequently any string containing quotes, semicolons, whitespace, dots, or exceeding 63 bytes is rejected, and a rejected name never reaches a `CREATE SCHEMA`, `search_path`, or `schema_translate_map` site.

**Validates: Requirements 6.1, 8.1**

### Property 4: Declared unique constraints reject duplicates

*For any* row and any of the declared unique keys — `users.email`, `internal_dms.channel_key`, `tenant_assignments.(user_id, tenant_id)`, and `events.(aggregate_id, version)` within one schema — inserting a first row succeeds and inserting a second row sharing that key is rejected with a unique-constraint violation.

**Validates: Requirements 3.3, 3.5, 3.7, 4.2, 4.5**

### Property 5: Event log is append-only

*For any* valid event row inserted into a tenant's `events` table with a fresh `(aggregate_id, version)` key, the insert is accepted; and *for any* already-present `events` row, every `UPDATE` and every `DELETE` against it is rejected and the targeted row remains present and unchanged.

**Validates: Requirements 5.1, 5.2, 5.3**

### Property 6: Money round-trips as exact Decimal

*For any* decimal value `d` in the `NUMERIC(28, 4)` domain (up to 24 integer digits and 4 fractional digits, both signs), writing `d` to a `Money_Column` and reading it back yields a Python `Decimal` equal to `d` quantized to four fractional digits, never a binary floating-point value.

**Validates: Requirements 4.3, 4.6**

### Property 7: Startup-pool provisioning establishes the full template

*For any* SQL-safe schema name not already present, `provision_startup_pool_tenant` creates that schema in the `Tenant_Storage_Pool` and leaves it containing exactly the `events`, `chart_of_accounts`, `projected_ledger_entries`, and `bridge_messages` tables (with their constraints, indexes, and the append-only trigger), and leaves the tenant's `db_connection_string` null.

**Validates: Requirements 6.1, 6.2, 6.3**

### Property 8: Catalog migration is deterministic across targets

*For any* two independent empty databases, applying the `global_catalog` migration set to each produces structurally identical schemas — equal sets of tables, columns, enum labels, constraints, and indexes.

**Validates: Requirements 9.3**

### Property 9: Migration and template application are idempotent

*For any* target already at head — the `global_catalog` database, a provisioned tenant schema, or a silo database — re-applying its migration/template set makes no schema changes, exits with success, and leaves every table, constraint, index, and trigger definition identical to its post-first-application state.

**Validates: Requirements 6.4, 9.1, 9.2, 9.4**

### Property 10: Tier-driven routing selects the correct target

*For any* tenant row, `resolve_connection` routes a `STARTUP_POOL` tenant to the `tenant_pool_engine` with `schema_translate_map = {None: target_schema_name}`, and routes an `ENTERPRISE_SILO` tenant with a non-empty `db_connection_string` to the silo engine for that DSN.

**Validates: Requirements 8.1, 8.2**

### Property 11: Tenant isolation holds across resolutions

*For any* two distinct tenants A and B, a connection resolved for B resolves unqualified table names to B's own schema or silo database and never to A's, regardless of the order in which A and B were resolved or any shared engine state.

**Validates: Requirements 8.3, 8.6**

### Property 12: Routing depends only on stored tenant state

*For any* tenant and any adversarial extra or altered fields on the supplied `TenantContext` beyond the validated `tenant_id`, the resolved routing target equals the target computed solely from the tenant's stored `tier` and routing fields in the `Global_Catalog`.

**Validates: Requirements 8.5**

### Property 13: Unknown tenant yields a resolution error

*For any* `tenant_id` with no corresponding row in `global_catalog.tenants`, `resolve_connection` raises a `TenantResolutionError` and returns no connection.

**Validates: Requirements 8.4**

### Property 14: Misconfigured silo refuses to fall back

*For any* `ENTERPRISE_SILO` tenant whose `db_connection_string` is null or empty, `resolve_connection` raises a `SiloRoutingError` identifying the tenant and never returns a `Tenant_Storage_Pool` connection.

**Validates: Requirements 7.3, 8.2**

### Property 15: Invalid tier enum value is rejected

*For any* string not in `{STARTUP_POOL, ENTERPRISE_SILO}`, inserting it as `tenants.tier` is rejected with an invalid-enum-value error.

**Validates: Requirements 3.8**

### Property 16: Template applies into an arbitrary target schema

*For any* SQL-safe schema name, applying the `tenant_template` set targets that schema specifically — creating the template tables there with their own `alembic_version` row — independent of the `global_catalog` set and of any other tenant schema.

**Validates: Requirements 2.6**

### Property 17: Bootstrap is idempotent

*For any* number of consecutive `bootstrap` runs against the same environments, the result is the same set of seed tenant rows and schemas with no duplicates, and every run after the first exits with success making no further changes.

**Validates: Requirements 10.4**

---

## Error Handling

### Scenario 1: Missing connection configuration
**Condition**: A required `GLOBAL_CATALOG_*` or `TENANT_POOL_*` variable is absent or empty at startup.
**Response**: `build_registry()` raises `PersistenceConfigError` naming the missing variable; no engine is opened (Req 1.4).
**Recovery**: Operator supplies the variable (from Azure Key Vault / app settings) and restarts.

### Scenario 2: Unknown tenant on resolution
**Condition**: A `TenantContext.tenant_id` has no row in `global_catalog.tenants`.
**Response**: `resolve_connection` raises `TenantResolutionError`; no connection is yielded (Req 8.4).
**Recovery**: Caller treats it as an authorization/data-consistency fault (the BOLA guard already validated the token; a missing tenant indicates catalog drift). Surfaced as a 404/409 by upper layers in later specs.

### Scenario 3: Misconfigured enterprise silo
**Condition**: An `ENTERPRISE_SILO` tenant has a null/empty `db_connection_string`.
**Response**: `resolve_connection` raises `SiloRoutingError` identifying the tenant; it never falls back to the pool (Req 7.3, 8.2).
**Recovery**: Re-run silo provisioning to populate the connection string; the resolver succeeds once it is recorded.

### Scenario 4: Unsafe schema name
**Condition**: A schema name failing `is_safe_schema_name` reaches provisioning or resolution.
**Response**: `assert_safe_schema_name` raises `ValueError` before any DDL or `search_path`/translate-map use; the unsafe identifier never touches SQL.
**Recovery**: Caller corrects the name; this is the primary defense against schema-name SQL injection.

### Scenario 5: Partial provisioning failure (startup pool)
**Condition**: Template application fails partway after `CREATE SCHEMA`.
**Response**: `provision_startup_pool_tenant` returns a failed `ProvisionResult` and does **not** mark the tenant provisioned (Req 6.5).
**Recovery**: Re-invoke provisioning; the idempotent path completes the partially-created schema (`CREATE SCHEMA IF NOT EXISTS` + `upgrade head` applies only pending revisions).

### Scenario 6: `CREATE DATABASE` constraints (enterprise silo)
**Condition**: `CREATE DATABASE` cannot run inside a transaction block and requires a role with `CREATEDB`.
**Response**: The silo path runs `CREATE DATABASE` on a dedicated autocommit admin connection; `db_connection_string` is recorded only after the template fully applies (Req 7.1).
**Recovery**: If `CREATE DATABASE` fails (insufficient privilege on managed Azure Postgres), the operation aborts before any catalog write; an operator grants `CREATEDB` to the admin role.

### Scenario 7: Duplicate-key / append-only violation
**Condition**: A duplicate unique key insert, or an `UPDATE`/`DELETE` on `events`.
**Response**: PostgreSQL raises a unique-constraint violation; the append-only trigger raises `restrict_violation`. Both propagate as SQLAlchemy `IntegrityError`/`DBAPIError`.
**Recovery**: Caller handles the integrity error; the database state is unchanged (no partial mutation).

---

## Testing Strategy

Property-based testing **is** appropriate for this layer: connection routing, SQL-safe identifier validation, money round-trips, uniqueness/append-only enforcement, and migration idempotency all express universal "for all inputs" claims over large input spaces. Pure logic (config loading, identifier validation, routing decisions) is tested with fast in-process property tests; DB-backed properties run against an ephemeral PostgreSQL instance.

### Property-Based Testing Approach
- **Library**: Hypothesis (Python), consistent with the scaffold's `apps/api` test suite.
- **Minimum 100 iterations** per property test.
- **Tag format** on each test: `# Feature: data-persistence-foundation, Property {number}: {property_text}`.
- **Each correctness property maps to a single property-based test.**
- **Pure / fast properties** (no DB): Properties 1, 2, 3, 12, 13, 14 — generate randomized env maps, arbitrary strings, and synthetic tenant rows / contexts (catalog access mocked or backed by an in-memory fake) to assert config, validation, routing decisions, and error paths.
- **DB-backed properties**: Properties 4, 5, 6, 7, 8, 9, 10, 11, 15, 16, 17 — run against an ephemeral PostgreSQL (Testcontainers or a CI service container). Generators produce SQL-safe schema names, money `Decimal`s across the `NUMERIC(28,4)` domain (including extreme magnitudes and both signs), unique-key tuples, and pairs of distinct tenants. The async engine is used directly; migrations may run synchronously per the toolchain decision.

### Unit / Example Testing Approach
- **Structural assertions (EXAMPLE)**: enum labels and `uuid-ossp` (3.1), `tenants` column types/defaults (3.2), `tenant_assignments` shape (3.4), declared indexes (3.6, 4.4), money column types (4.3), template table presence (4.1), startup `db_connection_string` null (6.3), bootstrap row consistency (10.2) — introspect `information_schema`/`pg_catalog` after applying migrations.
- **Migration graph (EXAMPLE)**: each set has a single linear history with one base and one head (2.2).
- **Edge case (EDGE_CASE)**: partial-failure atomicity (6.5) via fault injection on template application, asserting the tenant is not marked provisioned.

### Integration / Smoke Testing Approach
- **SMOKE**: engine driver is `postgresql+asyncpg` (1.3); Alembic + SQLAlchemy Core load (2.1).
- **INTEGRATION**: both environments connectable as distinct handles (1.1, 1.5); catalog `upgrade head` records versions and is a no-op at head (2.3, 2.4); drift correction (2.5); silo provisioning end-to-end and idempotency (7.1, 7.2, 7.4); bootstrap end-to-end and seed resolvability (10.1, 10.3). These use a real PostgreSQL with a role holding `CREATEDB` for the silo path.

---

## Security Considerations

- **Schema-name SQL injection**: `target_schema_name` / `schema_name` is the one data-derived identifier that reaches DDL and `search_path`. It is never string-interpolated into SQL. Every use passes through `assert_safe_schema_name` (grammar `^[a-z_][a-z0-9_]{0,62}$`), and runtime scoping uses SQLAlchemy's `schema_translate_map`, which quotes identifiers, rather than raw `SET search_path` string building (Property 3). This is defense in depth: validation rejects hostile names, and the translate map prevents quoting-based escapes.
- **Tenant isolation (BOLA continuation)**: the routing target derives **solely** from the validated `TenantContext.tenant_id` and the stored tenant row, never from any other client-supplied field (Property 12). A request for tenant A can never be steered to tenant B's schema or database (Property 11). The `Connection_Resolver` is the data-plane counterpart to the perimeter BOLA guard in `auth.py`.
- **Credential handling**: all connection parameters and silo `db_connection_string` values come from the environment (Azure Key Vault in production); no credential literal appears in source (Property 1). Passwords and DSNs are never logged; `DbSettings.password` and connection strings are excluded from any log/repr.
- **Least privilege**: the runtime app role needs only DML + `USAGE`/`CREATE` on its tenant schemas; `CREATE DATABASE` is confined to a separate elevated admin connection used only by the silo-provisioning path, not the request hot path. The append-only trigger enforces immutability regardless of the connecting role, closing the owner-immunity gap a privilege `REVOKE` would leave open.
- **Append-only audit integrity**: the `events` table cannot be silently mutated or deleted at the persistence boundary (Property 5), preserving the audit trail the later hash-chain spec builds upon.
- **No partial credential exposure on failure**: a silo's `db_connection_string` is recorded only after successful provisioning, so a failed provision never leaves a dangling, possibly-misconfigured connection string that the resolver might trust.

---

## Dependencies

| Concern | Addition to `apps/api` |
|---|---|
| Async ORM/core + engine | `sqlalchemy[asyncio]>=2.0` |
| Async PostgreSQL driver | `asyncpg>=0.29` |
| Migrations | `alembic>=1.13` |
| Property testing (existing) | `hypothesis>=6.100` |
| DB-backed test fixtures (dev) | `testcontainers[postgresql]>=4.0` or a CI PostgreSQL service container |
| Existing (unchanged) | `fastapi`, `pyjwt` (owns `TenantContext`), managed by `uv` |

All additions live inside the existing `apps/api` `pyproject.toml` and `uv` toolchain; no new workspace package is introduced. PostgreSQL itself is the external dependency (Azure Database for PostgreSQL Flexible Server in production; an ephemeral container in CI/dev).
