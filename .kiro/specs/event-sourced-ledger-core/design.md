# Design Document: Event-Sourced Ledger Core — Unified FinOps Engine

## Overview

This document specifies the design for the **Event-Sourced Ledger Core** ("LedgerMind", spec 2) — the transactional heart of the platform. It replaces the dummy Rust handlers in `apps/ledger` (which today just return `expected_version + 1` with no persistence) with the real event-sourced domain and the CQRS projection path, persisting against the per-tenant event store and read-model tables created by `data-persistence-foundation` (spec 1).

The service keeps the existing `apps/ledger` Rust/`tonic` gRPC server and the `CoreLedgerEngine` contract in `proto/ledger.proto` **unchanged** (`CommitTransaction`, `RebuildProjections`). It connects to PostgreSQL **directly** and performs its **own** tenant routing — mirroring spec 1's `Connection_Resolver` semantics in Rust — by reading the `Global_Catalog` `tenants` row for the request's `tenant_id`.

Four cross-cutting invariants drive every decision below:

1. **Money is exact decimal, never binary float.** Every `Money_Value` is a `rust_decimal::Decimal`, mapped to PostgreSQL `NUMERIC(28,4)`. No `f32`/`f64` ever represents, sums, or compares a monetary value.
2. **Tenant isolation is absolute.** A request for tenant A can never read or write tenant B's event store or read models. The `Tenant_Router` derives the connection target solely from the tenant's catalog row.
3. **The event store is the source of truth and is append-only.** Reads project from `events`; the read models (`chart_of_accounts`, `projected_ledger_entries`) are derived and rebuildable. Spec 1's DB trigger backstops append-only at the storage boundary; this spec never issues `UPDATE`/`DELETE` against `events`.
4. **Nothing changes on rejection.** A rejected command leaves the event stream and read models byte-for-byte as they were.

This spec **consumes** spec 1's tables (`events`, `chart_of_accounts`, `projected_ledger_entries`) and the `Global_Catalog` `tenants` routing fields; it **creates no schema or migration**. It supports only the `BOOK_JOURNAL_ENTRY` command (producing a `JOURNAL_ENTRY_POSTED` event); all other `command_type`s are rejected. Projection is **asynchronous and in-process** (eventual consistency, PRD §5.4) — `CommitTransaction` returns once the event is durably appended, and an in-process `Projection_Worker` materializes the read model afterward. The hash chain follows PRD §4.2 (`generate_event_block_hash`), and `Chain_Verification` is an internal routine (no new RPC).

This document provides the **high-level design** (service topology, command lifecycle, projection flow), the **low-level design** (module layout, function signatures with pre/postconditions, and pseudocode for the load-bearing algorithms), a **Correctness Properties** section mapping universally-quantified properties to requirements for property-based testing with proptest, and the Error Handling, Testing Strategy, and Security sections.

---

## High-Level Design

## Architecture

`apps/ledger` is the **transactional domain core** — a driven/inbound gRPC adapter (toward the FastAPI client) that owns an outbound PostgreSQL port for both the catalog (routing) and the per-tenant storage (event store + read models). It introduces no new transport and no change to `ledger.proto`.

```mermaid
graph TD
    subgraph Client["apps/api (gRPC client, spec 3)"]
        FA["bookManualJournalEntry → CommitTransaction<br/>RebuildProjections"]
    end

    subgraph Core["apps/ledger (Rust / tonic — this spec)"]
        SVC["CoreLedgerEngine impl<br/>(service.rs)"]
        RT["Tenant_Router<br/>(routing.rs)"]
        CMD["Command parser<br/>(command.rs)"]
        VAL["Double-entry validator<br/>(commit.rs)"]
        STORE["Event store<br/>load version + append<br/>(store.rs)"]
        HASH["Hash chain<br/>(event.rs, hash_chain.rs)"]
        PW["Projection_Worker<br/>(projection.rs, async)"]
        RB["Rebuild<br/>(rebuild.rs)"]
        DB["Connection acquisition<br/>(db.rs)"]
    end

    subgraph PG["PostgreSQL (spec 1, consumed)"]
        GC["Global_Catalog.tenants<br/>(tier, target_schema_name, db_connection_string)"]
        POOL["Tenant_Storage_Pool<br/>schema-per-tenant"]
        SILO["Enterprise silo DBs"]
        EV["events (append-only)"]
        COA["chart_of_accounts"]
        PLE["projected_ledger_entries"]
    end

    FA -->|gRPC :50051| SVC
    SVC --> RT --> DB
    RT -->|lookup tenant row| GC
    DB -->|STARTUP_POOL: search_path=schema| POOL
    DB -->|ENTERPRISE_SILO: db_connection_string| SILO
    SVC --> CMD --> VAL --> STORE --> HASH
    STORE --> EV
    VAL -->|account lookup| COA
    SVC -. spawn after append .-> PW
    PW --> PLE
    PW --> COA
    SVC --> RB --> EV
    RB --> PLE
    RB --> COA
```

### Command lifecycle (`CommitTransaction`)

```mermaid
sequenceDiagram
    participant C as apps/api (client)
    participant S as CoreLedgerEngine
    participant R as Tenant_Router
    participant DB as Tenant connection
    participant ES as events
    participant W as Projection_Worker

    C->>S: CommitTransactionRequest(tenant_id, user_id, command_type, aggregate_id, expected_version, raw_json_payload)
    S->>R: resolve(tenant_id)
    alt unknown tenant / silo dsn missing
        R-->>S: routing failure
        S-->>C: is_success=false, execution_code=TENANT_ROUTING_FAILURE
    else resolved target
        R-->>S: ResolvedTarget
        S->>S: parse command_type (only BOOK_JOURNAL_ENTRY) + raw_json_payload
        alt unknown command
            S-->>C: execution_code=UNKNOWN_COMMAND (no append)
        else parse/validation failure (malformed, unbalanced, missing/inactive account)
            S-->>C: execution_code=VALIDATION_FAILURE (no append)
        else valid
            S->>DB: BEGIN
            DB->>ES: SELECT max(version) WHERE aggregate_id=?
            alt expected_version != current
                S->>DB: ROLLBACK
                S-->>C: execution_code=VERSION_CONFLICT, dynamic_version=current
            else expected_version == current
                S->>S: compute previous_event_hash + Event_Block_Hash
                S->>ES: INSERT event at version=current+1
                alt unique_aggregate_version violation (concurrent writer)
                    S->>DB: ROLLBACK
                    S-->>C: execution_code=VERSION_CONFLICT, dynamic_version=current
                else inserted
                    S->>DB: COMMIT
                    S-->>C: is_success=true, execution_code=0, dynamic_version=current+1
                    S--)W: spawn project(event_id)  (async, after response)
                end
            end
        end
    end
```

### Projection flow (asynchronous CQRS)

After a successful append the service spawns an in-process task that applies the event to the read model **idempotently**, keyed on `source_event_id = event_id`. The `Projection_Worker`:

1. Opens a tenant-scoped transaction.
2. If any `projected_ledger_entries` row already carries this `source_event_id`, it is a no-op (Projection_Idempotency).
3. Otherwise it inserts one `projected_ledger_entries` row per `Journal_Line` (each carrying `source_event_id`, the shared `journal_entry_id` recorded in the event, the resolved `account_id`, `debit_amount`, `credit_amount`, and the recorded `posted_at`).
4. It recomputes each affected account's `current_balance` as `Σ debit_amount − Σ credit_amount` over that account's `projected_ledger_entries` rows.

Because the balance is **derived by recomputation from the entries** (not incremented in place), re-applying the same event produces an identical read-model state — idempotency falls out naturally and survives retries, restarts, and rebuilds.

### Determinism for replay and hashing

Two values that would otherwise be wall-clock/random are **captured at commit and recorded in the event `data`** so that incremental projection and a later `Rebuild` produce identical read models (model-based equivalence): the entry's `journal_entry_id` and its `posted_at` posting timestamp. Event `data` is serialized in a **canonical JSON form** (object keys sorted, decimals as exact strings) so the stored bytes are reproducible and the `Event_Block_Hash` is stable across processes and replays.

### Execution codes

`execution_code = 0` is success; each rejection category gets a distinct non-zero code (Req 1.3, 1.4):

| Code | Category | Trigger |
|---|---|---|
| 0 | success | event appended |
| 1 | `VERSION_CONFLICT` | `expected_version ≠` current `Aggregate_Version`, or unique-constraint backstop |
| 2 | `VALIDATION_FAILURE` | malformed payload, unbalanced entry, missing/inactive account |
| 3 | `UNKNOWN_COMMAND` | `command_type ≠ "BOOK_JOURNAL_ENTRY"` |
| 4 | `TENANT_ROUTING_FAILURE` | unknown `tenant_id`, or silo with null/empty `db_connection_string` |
| 5 | `PERSISTENCE_FAILURE` | append/storage error after preconditions met |

### Architectural boundaries

| Hexagonal role | Artifact (this spec) | Responsibility |
|---|---|---|
| **Inbound adapter** | `CoreLedgerEngine` impl (`service.rs`) | Map gRPC ⇄ domain; build `CommitTransactionResponse`/`RebuildResponse`. |
| **Application service** | `commit.rs`, `rebuild.rs` | Orchestrate route → parse → validate → append → (spawn) project; rebuild. |
| **Domain logic** | `command.rs`, `event.rs`, `hash_chain.rs`, `money.rs` | Typed command, event hashing/serialization, chain verification, exact-decimal money. |
| **Outbound (routing) port** | `routing.rs`, `db.rs` | Resolve tenant target; acquire a tenant-scoped connection (pool schema / silo db). |
| **Outbound (storage) port** | `store.rs`, `projection.rs` | Load version, append event; project/rebuild read models. |

What this spec does **not** own: schema/migrations (spec 1), AI reconciliation / `overrideAiReconciliation` (spec 5), GraphQL/RBAC/SAS/Redis (spec 3), and any `ledger.proto` change.

---

## Components and Interfaces

### Component 1: `config.rs` — LedgerConfig

**Purpose**: Env-driven configuration for the catalog and pool connections; fail-fast.

**Interface**:
```rust
pub struct LedgerConfig {
    pub catalog_dsn: String,   // GLOBAL_CATALOG_* → Global_Catalog connection
    pub pool_dsn: String,      // TENANT_POOL_*    → Tenant_Storage_Pool connection
    pub grpc_addr: SocketAddr, // existing :50051
}
pub fn load_config() -> Result<LedgerConfig, LedgerError>; // names the first missing/empty var
```

**Responsibilities**:
- Read connection parameters from the environment; raise a config error naming the first missing/empty variable before any connection is opened.
- Provide the catalog connection (for routing reads) and the pool connection (for `STARTUP_POOL` tenants).

### Component 2: `routing.rs` — Tenant_Router

**Purpose**: Resolve a request's `tenant_id` to a PostgreSQL connection target by reading the `Global_Catalog` `tenants` row (Rust analogue of spec 1's `Connection_Resolver`).

**Interface**:
```rust
pub enum ResolvedTarget {
    Pool { schema_name: String },     // STARTUP_POOL — set search_path
    Silo { dsn: String },             // ENTERPRISE_SILO — dedicated database
}
pub async fn resolve_target(catalog: &PgPool, tenant_id: Uuid)
    -> Result<ResolvedTarget, LedgerError>;   // TenantRoutingFailure on unknown / bad silo
```

**Responsibilities**:
- Look up the `tenants` row by `tenant_id`; unknown id → `TenantRoutingFailure` with no store access (Req 2.1, 2.4).
- `STARTUP_POOL` → `ResolvedTarget::Pool { target_schema_name }` (Req 2.2).
- `ENTERPRISE_SILO` → `ResolvedTarget::Silo { db_connection_string }`; null/empty dsn → `TenantRoutingFailure`, **no pool fallback** (Req 2.3, 2.5).
- Derive the target solely from the tenant row's tier/routing fields, never from any other client value (Req 2.6).

### Component 3: `db.rs` — Connection acquisition

**Purpose**: Hand back a tenant-scoped connection for a `ResolvedTarget`, with strict schema isolation, and cache silo engines.

**Interface**:
```rust
pub struct Engines { pub catalog: PgPool, pub pool: PgPool, silos: Mutex<HashMap<String, PgPool>> }
impl Engines {
    pub async fn acquire(&self, target: &ResolvedTarget) -> Result<TenantConn, LedgerError>;
    // Pool: a pool connection with `SET search_path TO <schema>` (quoted) so unqualified
    //       table names resolve to that schema and to no other tenant's schema.
    // Silo: a connection from the silo PgPool (its own database; public schema).
}
```

**Responsibilities**:
- For `Pool`, set the active schema via a safely-quoted `search_path` so unqualified `events`/`chart_of_accounts`/`projected_ledger_entries` resolve to that tenant's schema only (Req 2.2, 2.6).
- For `Silo`, acquire from a per-DSN cached `PgPool` (the silo database's `public` schema) (Req 2.3).
- Never route tenant B's statements to tenant A's target (Req 2.6).

### Component 4: `money.rs` — Money_Value

**Purpose**: Exact-decimal monetary helpers over `rust_decimal::Decimal`.

**Interface**:
```rust
pub type Money = rust_decimal::Decimal;        // scale 4, mirrors NUMERIC(28,4)
pub fn sum_money(values: &[Money]) -> Money;     // exact, no float
pub fn normalize_scale(v: Money) -> Money;       // fixed 4 fractional digits
```

**Responsibilities**:
- Represent every monetary quantity as `Decimal`; never use `f32`/`f64` for a value, sum, or comparison (Req 6.1).
- Preserve four fractional digits across the `NUMERIC(28,4)` magnitude range on write/read round-trip (Req 6.2).
- Produce exact-decimal sums equal to the mathematical sum (Req 6.3).

### Component 5: `command.rs` — Journal_Entry_Command parsing

**Purpose**: Parse `raw_json_payload` into a typed command; reject malformed/unknown commands.

**Interface**:
```rust
pub struct JournalLine { pub account_number: String, pub debit_amount: Money, pub credit_amount: Money }
pub struct JournalEntryCommand { pub description: String, pub value_date: NaiveDate, pub lines: Vec<JournalLine> }

pub fn parse_command(command_type: &str, raw_json_payload: &str)
    -> Result<JournalEntryCommand, LedgerError>; // UnknownCommand | ValidationFailure
```

**Responsibilities**:
- For `command_type == "BOOK_JOURNAL_ENTRY"`, parse into a `JournalEntryCommand` with a non-empty `lines` list (Req 3.1).
- Malformed JSON / non-conforming structure → `ValidationFailure`, no append (Req 3.2).
- Any other `command_type` → `UnknownCommand`, no append (Req 3.3).
- Interpret `debit_amount`/`credit_amount` as exact `Decimal`, never via float (e.g. deserialize from JSON **string/number into `Decimal`** without an intermediate `f64`) (Req 3.4).

### Component 6: `event.rs` — Event, hashing, canonical serialization

**Purpose**: The event domain record, canonical `data` serialization, and PRD §4.2 hashing.

**Interface**:
```rust
pub const GENESIS_HASH: &str = /* "0" repeated 64 times */;

pub struct JournalEntryPostedData {           // the JSONB `data` payload
    pub journal_entry_id: Uuid,               // recorded for deterministic replay (Req 10.2)
    pub description: String,
    pub value_date: NaiveDate,
    pub posted_at: DateTime<Utc>,             // recorded posting timestamp (deterministic replay)
    pub lines: Vec<JournalLine>,              // money as exact decimal strings in canonical JSON
}
pub fn canonical_json<T: Serialize>(value: &T) -> String;  // sorted keys, decimals as strings

pub fn event_block_hash(aggregate_id: Uuid, version: i64, event_type: &str,
                        data_canonical: &str, previous_event_hash: &str) -> String; // SHA-256 hex
```

**Responsibilities**:
- Define `GENESIS_HASH` as 64 zero hex characters (Req 7.2).
- Serialize/deserialize `JournalEntryPostedData` so a round-trip equals the original command including exact money (Req 3.5).
- Compute `Event_Block_Hash` = SHA-256 over `aggregate_id`, big-endian bytes of `version`, `event_type`, serialized `data`, and `previous_event_hash`, per PRD §4.2 (Req 7.4).
- Use canonical JSON so stored `data` bytes and the hash are reproducible across processes and replays.

### Component 7: `hash_chain.rs` — Chain_Verification

**Purpose**: The internal routine that verifies an aggregate's hash chain (used by tests and `Rebuild`; no RPC).

**Interface**:
```rust
pub enum ChainStatus { Valid, GenesisHashMismatch, BrokenAt { version: i64 } }
pub fn verify_chain(events: &[StoredEvent]) -> ChainStatus;  // events in version order
```

**Responsibilities**:
- Walk the stream in `version` order, recompute each `Event_Block_Hash`, and confirm each event's `previous_event_hash` matches the predecessor's recomputed hash; genesis must match `GENESIS_HASH` (Req 8.1).
- On tampering, report invalid and identify the `version` where linkage first fails (Req 8.2).
- A genesis that does not carry `GENESIS_HASH` → report the genesis-hash failure specifically, even amid other tampering (Req 8.3).
- Deterministic: same unchanged stream → same result both times (Req 8.4).

### Component 8: `store.rs` — Event-stream load + append

**Purpose**: Load the current `Aggregate_Version` and append a new event under optimistic concurrency, within a tenant transaction.

**Interface**:
```rust
pub async fn current_version(conn: &mut TenantConn, aggregate_id: Uuid) -> Result<i64, LedgerError>;
pub async fn append_event(conn: &mut TenantConn, ev: &NewEvent)
    -> Result<AppendOutcome, LedgerError>;  // Appended{version} | VersionConflict{current}
```

**Responsibilities**:
- Read `max(version)` for `aggregate_id` (0 when none) before deciding to append (Req 4.1, 4.4).
- Insert the immutable row with `aggregate_type`, `aggregate_id`, `version`, `event_type`, JSONB `data`, JSONB `metadata` (incl. `previous_event_hash` and acting `user_id`) (Req 7.1, 7.5).
- Rely on `unique_aggregate_version` as the concurrency backstop: a unique violation on `(aggregate_id, version)` → `VersionConflict` (Req 4.5).
- Maintain strictly increasing, contiguous versions starting at 1 (Req 4.6); never `UPDATE`/`DELETE` `events`.

### Component 9: `commit.rs` — CommitTransaction orchestration

**Purpose**: Orchestrate the full commit path and build the response.

**Interface**:
```rust
pub async fn commit_transaction(engines: &Engines, req: CommitTransactionRequest)
    -> CommitTransactionResponse;            // never panics; always a typed response
```

**Responsibilities**:
- Route → parse → validate (double-entry + account existence/active) → load version → append, mapping each failure to its distinct `execution_code` (Req 1.2–1.4).
- On version conflict, set `dynamic_version` to the current version and append nothing (Req 4.2).
- On success, return `is_success=true`, `execution_code=0`, `dynamic_version=new version`, empty `tracking_error`, then spawn projection **after** forming the response (Req 1.2, 10.5).
- Guarantee no state mutation on any rejection (Req 9.1, 9.2); a failed append leaves no partial row for the attempted version (Req 9.3, 9.4).

### Component 10: `projection.rs` — Projection_Worker

**Purpose**: Idempotently materialize a `JOURNAL_ENTRY_POSTED` event into the read model, asynchronously.

**Interface**:
```rust
pub async fn project_event(engines: &Engines, target: &ResolvedTarget, event_id: Uuid)
    -> Result<(), LedgerError>;
pub async fn project_journal_entry(conn: &mut TenantConn, ev: &StoredEvent) -> Result<(), LedgerError>;
```

**Responsibilities**:
- After append, apply the event to the read model asynchronously (Req 10.1).
- Insert one `projected_ledger_entries` row per line, each with `source_event_id = event_id`, the recorded `journal_entry_id`, the resolved `account_id`, `debit_amount`/`credit_amount`, and recorded `posted_at` (Req 10.2, 10.3).
- Recompute each affected account's `current_balance = Σ debit − Σ credit` over its rows (Req 10.4).
- Idempotency: if `event_id` already appears as a `source_event_id`, make no further change (Req 11.1, 11.2); the recompute keeps balances correct regardless of attempts (Req 11.3).
- Do not re-validate the double-entry invariant at projection time (Req 13.4).

### Component 11: `rebuild.rs` — RebuildProjections

**Purpose**: Discard and recompute the read model for a target scope by replaying events.

**Interface**:
```rust
pub async fn rebuild_projections(engines: &Engines, req: RebuildRequest) -> RebuildResponse;
```

**Responsibilities**:
- Non-empty `aggregate_id` → replay that aggregate's stream in version order and recompute its derived rows; empty `aggregate_id` → replay all aggregates in the tenant (Req 12.1, 12.2).
- Within one transaction: delete the scope's `projected_ledger_entries`, reset affected `chart_of_accounts.current_balance`, replay applying the same projection logic, then commit — so the result equals incremental projection (Req 12.3) and a second run is identical (Req 12.4).
- Report `total_events_reprocessed = count of events replayed` (Req 1.5, 12.5); never append/modify/delete `events` (Req 12.6).

### Component 12: `service.rs` + `main.rs` — CoreLedgerEngine impl

**Purpose**: Wire the real domain into the existing `tonic` server, unchanged contract.

**Responsibilities**:
- Implement `commit_transaction`/`rebuild_projections` by delegating to `commit.rs`/`rebuild.rs` and mapping outcomes onto `CommitTransactionResponse`/`RebuildResponse` (Req 1.1).
- Build `Engines` from `LedgerConfig` at startup; keep the `:50051` bind from the scaffold.
- Return a `RebuildResponse` only for a `RebuildProjections` call (Req 1.6).

### Reused / consumed (unchanged)

| Artifact | Source | Use |
|---|---|---|
| `proto/ledger.proto`, `build.rs` | scaffold | gRPC contract + codegen (unchanged) |
| `events`, `chart_of_accounts`, `projected_ledger_entries` | spec 1 template | read/write (no schema changes) |
| `Global_Catalog.tenants` | spec 1 catalog | routing reads |
| `events_append_only` trigger | spec 1 | append-only backstop at the DB boundary |

---

## Data Models

This spec **creates no tables**; it reads/writes spec 1's. The relevant shapes (spec 1):

### `events` (per-tenant, append-only)

| Column | Type | This spec's use |
|---|---|---|
| `id` | `BIGSERIAL` PK | storage order |
| `event_id` | `UUID` unique | projection key (`source_event_id`) |
| `aggregate_type` | `VARCHAR(63)` | `"LEDGER"` |
| `aggregate_id` | `UUID` | the aggregate |
| `version` | `INTEGER` | optimistic-concurrency version |
| `event_type` | `VARCHAR(63)` | `"JOURNAL_ENTRY_POSTED"` |
| `data` | `JSONB` | canonical `JournalEntryPostedData` |
| `metadata` | `JSONB` | `{ previous_event_hash, user_id }` |
| `created_at` | `TIMESTAMPTZ` | append time |
| `UNIQUE(aggregate_id, version)` | `unique_aggregate_version` | concurrency backstop |

### `chart_of_accounts` (per-tenant)

`id UUID PK`, `account_number VARCHAR(31) UNIQUE`, `account_name`, `account_type`, `current_balance NUMERIC(28,4)`, `is_active BOOL`. This spec reads for validation/`account_id` resolution and writes `current_balance` during projection.

### `projected_ledger_entries` (per-tenant)

`id UUID PK`, `source_event_id UUID`, `journal_entry_id UUID`, `account_id UUID FK→chart_of_accounts.id`, `debit_amount NUMERIC(28,4)`, `credit_amount NUMERIC(28,4)`, `description TEXT`, `posted_at TIMESTAMPTZ`. Written by projection/rebuild.

### Domain value objects (in-process, Rust)

```rust
struct JournalLine { account_number: String, debit_amount: Decimal, credit_amount: Decimal }
struct JournalEntryCommand { description: String, value_date: NaiveDate, lines: Vec<JournalLine> }
struct JournalEntryPostedData {           // serialized into events.data (canonical JSON)
    journal_entry_id: Uuid, description: String, value_date: NaiveDate,
    posted_at: DateTime<Utc>, lines: Vec<JournalLine>,
}
struct EventMetadata { previous_event_hash: String, user_id: String }  // events.metadata
struct StoredEvent { event_id: Uuid, aggregate_id: Uuid, version: i64,
                     event_type: String, data: JournalEntryPostedData, metadata: EventMetadata }
```

All monetary fields are `Decimal`; none is ever `f32`/`f64`. The canonical JSON encodes decimals as exact strings so `data` bytes (and the hash over them) are reproducible.

### Catalog routing fields (consumed)

`tenants.tier` (`STARTUP_POOL` | `ENTERPRISE_SILO`), `tenants.target_schema_name`, `tenants.db_connection_string` (silo only). The `Tenant_Router` reads exactly these.

---

## Low-Level Design

### Directory Layout

```
apps/ledger/
├── proto/ledger.proto              # UNCHANGED (Req 1.1)
├── build.rs                        # UNCHANGED (tonic-build)
├── Cargo.toml                      # + sqlx, rust_decimal, sha2, hex, serde, serde_json, uuid, chrono, thiserror, tracing
└── src/
    ├── main.rs                     # server bootstrap (extended to build Engines + real service)
    ├── config.rs                   # LedgerConfig, load_config (fail-fast)
    ├── error.rs                    # LedgerError, ExecutionCode (0..=5)
    ├── routing.rs                  # Tenant_Router: resolve_target
    ├── db.rs                       # Engines, acquire (pool search_path / silo cache)
    ├── money.rs                    # Money (Decimal), sum_money
    ├── command.rs                  # JournalEntryCommand, parse_command
    ├── event.rs                    # GENESIS_HASH, canonical_json, event_block_hash, data types
    ├── hash_chain.rs               # verify_chain
    ├── store.rs                    # current_version, append_event
    ├── commit.rs                   # commit_transaction orchestration
    ├── projection.rs               # project_event, project_journal_entry
    ├── rebuild.rs                  # rebuild_projections
    ├── service.rs                  # CoreLedgerEngine impl
    ├── version_monotonicity_prop.rs# existing proptest (now over real append logic)
    └── determinism_prop.rs         # existing proptest (now over real hashing/projection)
```

This spec adds **no migration** and changes **no proto**.

### Function: `event_block_hash` (event.rs)

```rust
fn event_block_hash(aggregate_id: Uuid, version: i64, event_type: &str,
                    data_canonical: &str, previous_event_hash: &str) -> String
```

**Preconditions:** `data_canonical` is the canonical JSON of the event's `data`.

**Postconditions:**
- Returns the lowercase hex SHA-256 of `aggregate_id` bytes ⧺ `version.to_be_bytes()` ⧺ `event_type` bytes ⧺ `data_canonical` bytes ⧺ `previous_event_hash` bytes, per PRD §4.2 (Req 7.4).
- Deterministic: identical inputs → identical digest (supports Req 8.4, determinism property).

### Algorithm: Commit (commit.rs)

```pascal
ALGORITHM commit(req)
BEGIN
  target ← resolve_target(catalog, req.tenant_id)
  IF target = FAIL THEN RETURN reject(TENANT_ROUTING_FAILURE)        // Req 2.4, 2.5; no store access

  IF req.command_type ≠ "BOOK_JOURNAL_ENTRY" THEN
     RETURN reject(UNKNOWN_COMMAND)                                  // Req 3.3

  cmd ← parse_command(req.command_type, req.raw_json_payload)
  IF cmd = FAIL THEN RETURN reject(VALIDATION_FAILURE)               // Req 3.2

  conn ← engines.acquire(target)
  BEGIN TRANSACTION conn
     accounts ← load_accounts(conn, distinct account_numbers in cmd) // Req 5.3, 5.4
     IF any line account missing OR not is_active THEN
        ROLLBACK; RETURN reject(VALIDATION_FAILURE)
     IF sum_money(debits) ≠ sum_money(credits) THEN                  // Req 5.1, 5.2 (exact decimal)
        ROLLBACK; RETURN reject(VALIDATION_FAILURE)

     current ← current_version(conn, req.aggregate_id)               // Req 4.1
     IF req.expected_version ≠ current THEN
        ROLLBACK; RETURN reject(VERSION_CONFLICT, dynamic_version=current)  // Req 4.2

     version ← current + 1                                           // Req 4.3, 4.4
     prev_hash ← (version = 1) ? GENESIS_HASH                        // Req 7.2
                               : event_block_hash(prev event at version-1)  // Req 7.3
     data ← JournalEntryPostedData{ journal_entry_id := new_uuid(),  // recorded for replay (Req 10.2)
                                    posted_at := now_utc(), ...cmd } // recorded posting ts
     ev ← NewEvent{ aggregate_type:"LEDGER", req.aggregate_id, version,
                    event_type:"JOURNAL_ENTRY_POSTED",
                    data, metadata:{ previous_event_hash:prev_hash, user_id:req.user_id } }
     outcome ← append_event(conn, ev)                               // INSERT (Req 7.1, 7.5)
     IF outcome = VersionConflict THEN                              // unique_aggregate_version backstop (Req 4.5)
        ROLLBACK; RETURN reject(VERSION_CONFLICT, dynamic_version=current)
     IF outcome = StorageError THEN
        ROLLBACK; RETURN reject(PERSISTENCE_FAILURE, dynamic_version=current)  // Req 4.7, 9.3
     COMMIT
  END TRANSACTION

  resp ← success(dynamic_version=version)                           // Req 1.2
  spawn project_event(engines, target, ev.event_id)                 // async AFTER response (Req 10.1, 10.5)
  RETURN resp
END
```

**Postconditions:** at most one event per `(aggregate_id, version)`; any rejection rolls back leaving the stream and read models unchanged (Req 9.1, 9.2); success returns before projection completes (Req 10.5).

### Algorithm: Idempotent projection (projection.rs)

```pascal
ALGORITHM project_journal_entry(conn, ev)
BEGIN
  BEGIN TRANSACTION conn
     IF EXISTS(projected_ledger_entries WHERE source_event_id = ev.event_id) THEN
        COMMIT; RETURN                                              // idempotent no-op (Req 11.1, 11.2)
     FOR EACH line IN ev.data.lines DO
        account_id ← lookup(chart_of_accounts WHERE account_number = line.account_number)
        INSERT projected_ledger_entries(source_event_id:=ev.event_id,        // Req 10.3
            journal_entry_id:=ev.data.journal_entry_id, account_id,
            debit_amount:=line.debit_amount, credit_amount:=line.credit_amount,
            description:=ev.data.description, posted_at:=ev.data.posted_at)   // Req 10.2
     affected ← distinct account_id of ev.data.lines
     FOR EACH a IN affected DO
        UPDATE chart_of_accounts SET current_balance =                       // Req 10.4, 11.3
            (SELECT COALESCE(SUM(debit_amount),0) - COALESCE(SUM(credit_amount),0)
             FROM projected_ledger_entries WHERE account_id = a)
        WHERE id = a
     COMMIT
END
```

**Postconditions:** balance is derived by recomputation, so any number of applications of the same event yield identical rows and balances (Req 11.2, 11.3).

### Algorithm: Rebuild (rebuild.rs)

```pascal
ALGORITHM rebuild(req)
BEGIN
  target ← resolve_target(catalog, req.tenant_id)
  IF target = FAIL THEN RETURN RebuildResponse(complete=false, 0)   // routing failure
  conn ← engines.acquire(target)
  BEGIN TRANSACTION conn
     scope ← (req.aggregate_id ≠ "") ? {aggregate_id} : ALL aggregates in tenant   // Req 12.1, 12.2
     DELETE projected_ledger_entries WHERE source event ∈ scope
     RESET chart_of_accounts.current_balance ← 0 for accounts in scope
     n ← 0
     FOR EACH event IN events(scope) ORDER BY aggregate_id, version DO            // never mutates events (Req 12.6)
        project_journal_entry(conn, event)                                        // same logic as incremental (Req 12.3)
        n ← n + 1
     COMMIT
  RETURN RebuildResponse(complete=true, total_events_reprocessed=n)               // Req 1.5, 12.5
END
```

**Postconditions:** the rebuilt read model equals incremental projection of the same events (Req 12.3); a second run is identical (Req 12.4); `events` is untouched (Req 12.6).

---

## Correctness Properties

*A property is a characteristic that should hold across all valid executions — a formal, machine-verifiable statement about behavior.* The properties below are the consolidated, non-redundant universals derived from the requirements' testable acceptance criteria. Criteria classified `EXAMPLE`/`INTEGRATION`/`SMOKE` are covered by the Testing Strategy section rather than by a property.

### Property 1: Response codes are total, distinct, and consistent
*For any* request, a success yields `is_success=true`, `execution_code=0`, `dynamic_version=` the new event's version, and an empty `tracking_error`; a rejection yields `is_success=false`, a non-empty `tracking_error`, and a non-zero `execution_code` that is identical within a category and distinct across the categories version-conflict, validation-failure, unknown-command, and tenant-routing-failure.

**Validates: Requirements 1.2, 1.3, 1.4**

### Property 2: Tenant routing is isolated and catalog-derived
*For any* set of tenants, every read and write for a request resolves to that tenant's own target (pool schema or silo database) derived solely from its catalog row, and a request for an unknown `tenant_id` is rejected with the tenant-routing-failure code while touching no tenant's event store.

**Validates: Requirements 2.1, 2.2, 2.3, 2.4, 2.6**

### Property 3: Enterprise silos fail closed without a DSN
*For any* `ENTERPRISE_SILO` tenant whose `db_connection_string` is null or empty, the request is rejected with the tenant-routing-failure code and never falls back to the `Tenant_Storage_Pool`.

**Validates: Requirements 2.5**

### Property 4: Event data round-trips exactly
*For any* valid `Journal_Entry_Command`, serializing it into a `JOURNAL_ENTRY_POSTED` event's `data` and deserializing it back yields a command equal to the original, including exact preservation of every `Money_Value`.

**Validates: Requirements 3.4, 3.5**

### Property 5: Non-journal and malformed commands are rejected without append
*For any* request whose `command_type` is not `"BOOK_JOURNAL_ENTRY"`, the result is the unknown-command rejection with no event appended; and *for any* `BOOK_JOURNAL_ENTRY` request whose payload is not well-formed or non-conforming, the result is the validation-failure rejection with no event appended.

**Validates: Requirements 3.2, 3.3**

### Property 6: Optimistic concurrency governs every append
*For any* aggregate and request, an event is appended iff `expected_version` equals the current `Aggregate_Version`; a mismatch yields the version-conflict rejection with `dynamic_version` set to the current version and no append; the first event of an aggregate appends at version 1; and the resulting versions are strictly increasing and contiguous from 1.

**Validates: Requirements 4.1, 4.2, 4.3, 4.4, 4.6**

### Property 7: Concurrent same-version commits append at most one
*For any* two commits for the same `aggregate_id` and `expected_version` processed concurrently, at most one event is appended for the target version and the other is rejected with the version-conflict code, with the `unique_aggregate_version` constraint as the backstop.

**Validates: Requirements 4.5**

### Property 8: Double-entry validation gates the append
*For any* `Journal_Entry_Command`, the command is accepted for append iff the exact-decimal sum of debits equals the sum of credits and every line references an existing active account; an unbalanced entry or a missing/inactive account yields the validation-failure rejection with no append.

**Validates: Requirements 5.1, 5.2, 5.3, 5.4, 5.5**

### Property 9: Money is exact decimal end to end
*For any* `Money_Value` across the `NUMERIC(28,4)` domain (both signs, extreme magnitudes), writing then reading it preserves the value exactly with four fractional digits, and any sum during validation or projection equals the exact mathematical sum with no rounding, never passing through a binary float.

**Validates: Requirements 6.1, 6.2, 6.3**

### Property 10: The hash chain links every event to its predecessor
*For any* appended `Event_Stream`, the first event's `previous_event_hash` equals the `Genesis_Hash`, and each subsequent event's `previous_event_hash` equals the recomputed `Event_Block_Hash` of the event at the preceding version.

**Validates: Requirements 7.2, 7.3**

### Property 11: Chain verification is sound, specific, and deterministic
*For any* event stream, `Chain_Verification` reports valid iff every link matches and the genesis carries the `Genesis_Hash`; when any event's `data`/`event_type`/`version`/`aggregate_id` is altered it reports invalid and identifies the first failing version; a genesis lacking the `Genesis_Hash` is reported as a genesis-hash failure specifically; and two runs over the same unchanged stream report the same result.

**Validates: Requirements 8.1, 8.2, 8.3, 8.4**

### Property 12: Rejected commands mutate nothing
*For any* rejected `CommitTransactionRequest` (routing, unknown command, parse, validation, or version conflict), the target aggregate's `Event_Stream` and the tenant's `chart_of_accounts`/`projected_ledger_entries` are identical to their pre-request state, and a failed append leaves no partial row for the attempted version.

**Validates: Requirements 9.1, 9.2, 9.3, 9.4**

### Property 13: Projection is correct and idempotent
*For any* committed `JOURNAL_ENTRY_POSTED` event, projection inserts exactly one `projected_ledger_entries` row per line carrying the event's `event_id` as `source_event_id`, sets each affected account's `current_balance` to the sum of its debit amounts minus its credit amounts, and applying the same event two or more times leaves the rows and balances identical to a single application.

**Validates: Requirements 10.2, 10.3, 10.4, 11.1, 11.2, 11.3**

### Property 14: Commit is non-blocking and the read model is eventually consistent
*For any* successful commit, the `CommitTransactionResponse` is returned before the `Projection_Worker` finishes applying the event, and after the worker drains, the read model is consistent with all appended events for the tenant.

**Validates: Requirements 10.1, 10.5, 10.6**

### Property 15: Rebuild equals incremental projection, is idempotent, and is read-only on events
*For any* event stream and target scope, the read model after a `Rebuild` equals the read model that incremental projection of the same events produces; running `Rebuild` twice leaves the read model identical after the second run as after the first; `total_events_reprocessed` equals the number of events replayed; and no row in `events` is appended, modified, or deleted.

**Validates: Requirements 12.1, 12.2, 12.3, 12.4, 12.5, 12.6**

### Property 16: The books conserve value
*For any* set of fully projected balanced journal entries for a tenant, the sum of all `projected_ledger_entries.debit_amount` equals the sum of all `credit_amount`, and the sum over all accounts of `chart_of_accounts.current_balance` equals exactly zero.

**Validates: Requirements 13.1, 13.2, 13.3**

---

## Error Handling

### Scenario 1: Unknown tenant / unroutable silo
**Condition**: `tenant_id` has no `tenants` row, or an `ENTERPRISE_SILO` row has null/empty `db_connection_string`.
**Response**: Reject with `TENANT_ROUTING_FAILURE` (code 4); no event store is read or written; no pool fallback for a silo (Req 2.4, 2.5). Non-mutating logging is permitted.
**Recovery**: Provision/repair the catalog row (spec 1) and retry.

### Scenario 2: Unknown command
**Condition**: `command_type ≠ "BOOK_JOURNAL_ENTRY"`.
**Response**: Reject with `UNKNOWN_COMMAND` (code 3); no append (Req 3.3).

### Scenario 3: Malformed or non-conforming payload
**Condition**: `raw_json_payload` is not well-formed JSON or lacks the `Journal_Entry_Command` structure.
**Response**: Reject with `VALIDATION_FAILURE` (code 2); no append (Req 3.2).

### Scenario 4: Accounting validation failure
**Condition**: Debits ≠ credits, or a line references a missing/inactive account.
**Response**: Reject with `VALIDATION_FAILURE` (code 2); transaction rolled back; no append (Req 5.2–5.4, 9.1).

### Scenario 5: Version conflict
**Condition**: `expected_version ≠` current version, or a concurrent writer wins the target version (unique violation).
**Response**: Reject with `VERSION_CONFLICT` (code 1), `dynamic_version =` current version; no append; the other concurrent commit succeeds (Req 4.2, 4.5).
**Recovery**: The client reloads the current version and retries.

### Scenario 6: Persistence failure at append
**Condition**: A storage error or unexpected constraint violation at write time despite valid preconditions.
**Response**: Roll back, reject with `PERSISTENCE_FAILURE` (code 5), `dynamic_version =` current version; the stream is left with no partial row for the attempted version (Req 4.7, 9.3, 9.4).

### Scenario 7: Projection failure after commit
**Condition**: The async `Projection_Worker` errors after the event is durably appended.
**Response**: The commit response is unaffected (already returned). Because projection is idempotent and balance is recomputed from source rows, a later retry or a `Rebuild` brings the read model into consistency (Req 10.6, 11.x).
**Recovery**: Worker retry or operator-triggered `RebuildProjections`.

### Scenario 8: Tampered chain detected
**Condition**: `Chain_Verification` (in tests or during a rebuild audit) finds a broken link or a bad genesis.
**Response**: Report invalid, identifying the first failing version or the genesis-hash failure (Req 8.2, 8.3). The append path itself never mutates history, so detection is for audit, not repair.

---

## Testing Strategy

Property-based testing **is** appropriate here: optimistic concurrency, double-entry validation, exact-decimal money, hash-chain linkage/verification, projection idempotency, rebuild equivalence, no-mutation-on-rejection, and the conservation invariant all express universal "for all inputs" claims over large input spaces. Pure domain logic (parsing, hashing, verification, money sums) is exercised in-process; persistence/concurrency behavior runs against an ephemeral PostgreSQL with spec 1's `tenant_template` applied.

### Property-Based Testing Approach
- **Library**: `proptest` (Rust), already a `dev-dependency` in `apps/ledger/Cargo.toml`; the existing `version_monotonicity_prop.rs` and `determinism_prop.rs` are retargeted onto the real append/hash logic.
- **Minimum 100 cases** per property test (proptest default ≥256; configured ≥100 minimum).
- **Tag format** on each test: `# Feature: event-sourced-ledger-core, Property {number}: {property_text}` (as a doc comment on the proptest).
- **Each correctness property maps to a single property-based test**, placed close to the implementation it validates.
- **Pure / fast properties (no DB)**: Properties 1, 4, 5, 9 (money math), 10, 11 — generate randomized commands, monetary `Decimal`s across the `NUMERIC(28,4)` domain, event sequences, and tampering mutations; assert response/code totality, round-trip equality, hashing/linkage, and verification soundness with a faked store.
- **DB-backed properties**: Properties 2, 3, 6, 7, 8, 9 (round-trip), 12, 13, 14, 15, 16 — run against an ephemeral PostgreSQL (`testcontainers` or a CI service container) with spec 1's `tenant_template` applied into a pool schema and a silo database; generators produce distinct tenants, balanced/unbalanced entries, concurrent same-version commits, fault injectors, and replay scenarios.

### Unit / Example Testing Approach
- **EXAMPLE — contract fidelity**: `CommitTransaction` success returns `dynamic_version` = new version with code 0 and empty error; each rejection category returns its distinct code; `RebuildProjections` returns `complete=true` with the replay count, and a `RebuildResponse` is produced only for a rebuild call (Req 1.2–1.6).
- **EXAMPLE — genesis hashing**: the first event carries the 64-zero `Genesis_Hash`; the second links to the first's `Event_Block_Hash` (Req 7.2, 7.3).
- **EXAMPLE — metadata attribution**: appended events carry the acting `user_id` in `metadata` (Req 7.5).
- **EXAMPLE — empty vs scoped rebuild**: a non-empty `aggregate_id` rebuilds one aggregate; an empty one rebuilds the whole tenant (Req 12.1, 12.2).

### Integration / Smoke Testing Approach
- **SMOKE**: the service boots, builds `Engines` from env, binds `:50051`, and serves the unchanged `CoreLedgerEngine`; `cargo build`/`clippy -D warnings` are clean.
- **INTEGRATION**: end-to-end `CommitTransaction` against an ephemeral PostgreSQL — append a balanced entry, observe the async projection populate `projected_ledger_entries` and `chart_of_accounts.current_balance`, then `RebuildProjections` reproduces the same read model; a concurrent pair of same-version commits yields exactly one append; a tampered row is flagged by `Chain_Verification`.

### Dependencies

| Concern | Addition to `apps/ledger/Cargo.toml` |
|---|---|
| PostgreSQL driver | `sqlx` (`runtime-tokio`, `postgres`, `rust_decimal`, `uuid`, `chrono`, `json`, `macros`) |
| Exact-decimal money | `rust_decimal` (`NUMERIC(28,4)` ⇄ `Decimal`) |
| Hashing | `sha2`, `hex` |
| Serialization | `serde`, `serde_json` (canonical JSON) |
| Identifiers / time | `uuid`, `chrono` |
| Errors / logging | `thiserror`, `tracing` |
| Property testing (existing) | `proptest` |
| Ephemeral PG (dev) | `testcontainers` (or a CI service container) |
| Existing (unchanged) | `tonic`, `prost`, `tokio`, `tonic-build` |

All additions live inside `apps/ledger`; no proto and no migration is added. Spec 1's `tenant_template` is applied through its own toolchain in DB-backed test fixtures.

---

## Security Considerations

- **Absolute tenant isolation**: every read/write is routed through the `Tenant_Router` to the tenant's own pool schema (via a safely-quoted `search_path`) or silo database; the target derives solely from the catalog row, so a request for tenant A can never touch tenant B's event store or read models (Req 2.x; Properties 2, 3).
- **Fail-closed routing**: an unknown tenant or a silo without a DSN is rejected before any store access, with no pool fallback for a silo (Req 2.4, 2.5; Property 3) — a misconfigured tenant cannot leak into shared storage.
- **Tamper-evident history**: every event is hash-chained to its predecessor (genesis = 64 zeros), and `Chain_Verification` recomputes and validates the chain, pinpointing the first broken link or a bad genesis (Req 7, 8; Properties 10, 11). Combined with spec 1's append-only trigger, recorded history is immutable and auditable.
- **No silent overwrites**: optimistic concurrency plus the `unique_aggregate_version` backstop guarantee at most one event per `(aggregate_id, version)`, so concurrent or stale writes are rejected rather than clobbering history (Req 4; Properties 6, 7).
- **Exact-decimal money**: all monetary values are `Decimal` over `NUMERIC(28,4)`; no float ever represents, sums, or compares money, so balances cannot drift through rounding (Req 6; Property 9).
- **Atomic rejection**: every rejection path rolls back, leaving the event stream and read models unchanged and never a partial row (Req 9; Property 12) — failed attempts have zero footprint.
- **Auditable attribution**: each event records the acting `user_id` from the request in its `metadata`, attributing every state change to its originator (Req 7.5).
- **Untrusted payloads**: `raw_json_payload` is parsed into a strict typed command; malformed or non-conforming input is rejected as a validation failure with no append (Req 3.2), and monetary fields are parsed directly into `Decimal` without an intermediate float.
