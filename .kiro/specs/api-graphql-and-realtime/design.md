# Design Document: API GraphQL and Realtime (Unified FinOps Engine)

## Overview

This document specifies the design for the **API GraphQL and Realtime** layer of the Unified FinOps Engine ("LedgerMind") — the third of five production specs. It turns the Python `apps/api` FastAPI perimeter from the *stubs* delivered by `finops-platform-scaffold` into the **real, data-backed** GraphQL query/mutation surface and the **real, Redis-fanned-out** WebSocket realtime layer, sitting directly on top of the persistence foundation (spec 1) and the event-sourced ledger core (spec 2).

The scope is the **inbound adapter's perimeter behavior** — and nothing below it. Concretely, this spec:

- layers an **RBAC scope guard** (deny-by-default, per-operation required scopes) on top of the existing BOLA tenant boundary already enforced by `auth.py`'s `Auth_Guard`;
- replaces the GraphQL stub resolvers with **real tenant-scoped reads** through spec-1's `Connection_Resolver` (`getAccountBalances` over `chart_of_accounts`; `getTransactionLedger(limit, offset)` over `projected_ledger_entries`), rendering every monetary value as an **exact string-encoded decimal** end to end;
- wires `bookManualJournalEntry` to the **real** `Ledger_Core` gRPC `CommitTransaction` and maps its `CommitTransactionResponse` onto `TransactionStatus`, preserving the existing 5-second timeout / transport-failure handling;
- implements the **`overrideAiReconciliation` perimeter contract** (validate + authorize, then record/forward a `RECONCILIATION_OVERRIDE` command) — the AI matching itself is deferred to spec 5;
- builds the **Secure Document Vault** (`getPrivateDocumentUrl`): per-tenant ownership via an assumed read-only `Document_Registry`, minting a short-lived (≤ 15 min) read-only single-blob Azure Blob SAS against a private-access-only container; and
- makes `/ws/chat` a **real `Realtime_Hub`**: envelope-token authentication through the existing `Auth_Guard`, bridge routing + persistence to `bridge_messages`, DM persistence (ciphertext-only) to `internal_dms` with a deterministic `Channel_Key`, and Redis pub/sub cross-instance fan-out with persistence-before-delivery ordering.

The design inherits the scaffold's hexagonal posture: `apps/api` is the **driving/inbound adapter**. It already owns `TenantContext` and the JWT/BOLA `get_tenant_context` guard (`auth.py`), the Strawberry schema with the `TenantContextRequired` field permission and string-typed monetary fields (`graphql_schema.py`), the resilient gRPC forwarding client (`ledger_client.py`), and the `ChatEnvelope`-validating `/ws/chat` router (`ws_chat.py`). Spec 1 contributed the data-plane `Connection_Resolver` (`db/connection_resolver.py`, `resolve_connection`, `EngineRegistry`, `build_registry`) plus the `internal_dms` (catalog) and per-tenant `bridge_messages`/`chart_of_accounts`/`projected_ledger_entries` tables. **This spec consumes those tables and the gRPC contract; it does not create schemas, migrations, or ledger domain logic.**

Two cross-cutting invariants drive every decision below: **money is exact decimal, never binary float** (`NUMERIC(28,4)` ⇄ Python `Decimal` ⇄ `Monetary_String`), and **authorization is defense-in-depth** — the BOLA tenant boundary *and* the RBAC scope check must both pass, deny-by-default, before any resolver body runs.

This document provides both the **high-level design** (topology, component boundaries, data models, sequence flows) and the **low-level design** (function/class signatures with formal pre/postconditions in the prior specs' style), followed by a Correctness Properties section mapping universally-quantified properties to requirements for later property-based testing with pytest + Hypothesis.

---

## High-Level Design

## Architecture

### Perimeter topology

The inbound adapter sits between external clients and the two foundations built by specs 1 and 2. GraphQL and WebSocket are the only external protocols; gRPC, PostgreSQL, Redis, and Azure Blob are downstream dependencies reached through dedicated adapters.

```mermaid
graph TD
    subgraph Clients["External clients"]
        WEB["web (Next.js) / API consumers"]
    end

    subgraph Api["apps/api — FastAPI Inbound Adapter (this spec)"]
        AG["Auth_Guard<br/>(auth.py — JWT + BOLA)"]
        RBAC["RBAC_Scope_Guard<br/>(ScopeRequired permission)"]
        GQL["GraphQL_Resolvers<br/>(getAccountBalances, getTransactionLedger,<br/>bookManualJournalEntry, overrideAiReconciliation,<br/>getPrivateDocumentUrl)"]
        VAULT["Document_Vault<br/>(SAS issuance)"]
        HUB["Realtime_Hub<br/>(/ws/chat)"]
        GRPCC["gRPC_Client<br/>(ledger_client.py)"]
        CR["Connection_Resolver<br/>(spec 1 — resolve_connection)"]
    end

    subgraph Down["Downstream foundations"]
        PG[("PostgreSQL<br/>chart_of_accounts, projected_ledger_entries,<br/>bridge_messages, internal_dms,<br/>Document_Registry (assumed)")]
        REDIS[("Azure Redis<br/>pub/sub fan-out")]
        BLOB[("Azure Blob<br/>private document vault")]
        LEDGER["Ledger_Core (Rust gRPC :50051)<br/>CommitTransaction"]
    end

    WEB -->|HTTPS GraphQL| AG
    WEB -->|WSS /ws/chat| HUB
    AG --> RBAC --> GQL
    GQL --> CR
    GQL --> GRPCC
    GQL --> VAULT
    HUB --> AG
    HUB --> CR
    HUB --> REDIS
    VAULT --> CR
    VAULT --> BLOB
    CR --> PG
    GRPCC -->|CommitTransaction| LEDGER
```

### Request authorization pipeline (defense in depth)

Every `tenantId`-bearing GraphQL operation passes through three gates, in order, **before** the resolver body executes. The first two already exist in the scaffold; this spec inserts the RBAC gate between them and the resolver.

```mermaid
graph LR
    T["Bearer JWT"] --> A["Gate 1: Authentication<br/>(Auth_Guard decodes/verifies → TenantContext)"]
    A --> B["Gate 2: BOLA<br/>(tenantId arg == TenantContext.tenant_id)"]
    B --> C["Gate 3: RBAC<br/>(required scopes ⊆ TenantContext.scopes)"]
    C --> R["GraphQL_Resolver body"]
    A -. fail .-> E["Authorization_Error<br/>(resolver NOT invoked)"]
    B -. fail .-> E
    C -. fail .-> E
```

The ordering is deliberate: authentication establishes *who* and *which tenant*; BOLA confirms the request targets the caller's own tenant; RBAC confirms the caller holds the operation's required privilege within that tenant. A failure at any gate returns an `Authorization_Error` in place of all data and never runs the resolver (Req 1.2, 1.3, 1.6).

### Realtime fan-out topology

Cross-instance delivery uses `redis.asyncio` pub/sub. Each instance subscribes to the topics for participants it currently holds connections for; any instance that accepts a message persists it durably first, then publishes to the topic so every instance (including itself) can deliver to its local subscribers.

```mermaid
graph TD
    subgraph I1["Inbound_Adapter instance #1"]
        H1["Realtime_Hub"]
        C1["local conns: userA"]
    end
    subgraph I2["Inbound_Adapter instance #2"]
        H2["Realtime_Hub"]
        C2["local conns: userB"]
    end
    REDIS[("Redis pub/sub<br/>topics: chat:dm:&lt;k&gt;, chat:bridge:&lt;tenant&gt;")]
    PG[("PostgreSQL<br/>internal_dms / bridge_messages")]

    C1 -->|publish DM A→B| H1
    H1 -->|1. persist| PG
    H1 -->|2. publish chat:dm:k| REDIS
    H1 -->|local deliver if subscribed| C1
    REDIS -->|deliver chat:dm:k| H2
    H2 --> C2
```

### Architectural boundaries

| Hexagonal role | Artifact (this spec) | Responsibility |
|---|---|---|
| **Driving / Inbound Adapter** | `GraphQL_Resolvers`, `Realtime_Hub` | Translate GraphQL/WS into tenant-scoped reads, gRPC commands, and realtime delivery. |
| **Perimeter authorization** | `Auth_Guard` (reused) + `RBAC_Scope_Guard` (new) | Deny-by-default authentication, BOLA, and scope enforcement before any resolver runs. |
| **Driven / Outbound — persistence** | `Connection_Resolver` (spec 1, reused) | Tenant-scoped async reads/writes; absolute isolation. |
| **Driven / Outbound — command** | `gRPC_Client` (reused) | Forward `CommitTransaction`; map response; resilient to transport failure. |
| **Driven / Outbound — blob** | `Document_Vault` | Mint least-privilege, short-lived single-blob SAS. |
| **Driven / Outbound — messaging** | `Redis_PubSub` adapter | Cross-instance fan-out of authenticated, persisted messages. |

---

## Components and Interfaces

### Component 1: `graphql/permissions.py` — `RBAC_Scope_Guard`

**Purpose**: Declare per-operation required `Operation_Scope`s and enforce them, deny-by-default, after authentication/BOLA and before the resolver body. Implemented as a Strawberry **field permission** (`strawberry.BasePermission`), mirroring the existing `TenantContextRequired` mechanism so the two guards compose on a single field's `permission_classes`.

**Mechanism choice — permission class over extension/decorator.** The scaffold already gates every `tenantId`-bearing field with the `TenantContextRequired` permission. A scope guard expressed the same way (a `BasePermission` whose `has_permission` returns `False`/raises) composes naturally: a field lists `permission_classes=[TenantContextRequired, ScopeRequired("ledger:read")]`, Strawberry evaluates them **before** invoking the resolver, and a denial yields a GraphQL error with no resolver invocation. A schema **extension** would run per-operation but cannot as cleanly bind *different* required scopes to *different* fields; a bare decorator would have to re-read the context and re-raise manually. The permission-class route reuses the proven pattern and keeps the required-scope declaration co-located with the field.

**Interface**:
```python
class ScopeRequired(strawberry.BasePermission):
    """Field permission requiring a fixed set of Operation_Scopes (deny-by-default)."""
    def __init__(self, *required_scopes: str) -> None: ...
    def has_permission(self, source: Any, info: strawberry.Info, **kwargs: Any) -> bool: ...

# Per-operation required-scope table (Requirement 1.1), declared once and applied
# on each field's permission_classes alongside TenantContextRequired:
REQUIRED_SCOPES: dict[str, tuple[str, ...]] = {
    "getAccountBalances":      ("ledger:read",),
    "getTransactionLedger":    ("ledger:read",),
    "getPrivateDocumentUrl":   ("ledger:read",),
    "bookManualJournalEntry":  ("ledger:write",),
    "overrideAiReconciliation":("invoice:approve",),
}
```

**Responsibilities**:
- Read the resolved `TenantContext` from `info.context` (the same helper the scaffold uses).
- Grant iff every declared `Operation_Scope` is present in `TenantContext.scopes`; otherwise raise an `Authorization_Error` (`GraphQLError`, code `FORBIDDEN`) and do **not** invoke the resolver (Req 1.2–1.5).
- Carry the required scopes as immutable per-instance data set at construction; raise inside `has_permission` so the shared instance holds no request-scoped mutable state (concurrency-safe, matching the scaffold's note on `TenantContextRequired`).

### Component 2: `graphql/resolvers_read.py` — tenant-scoped read resolvers

**Purpose**: Back `getAccountBalances` and `getTransactionLedger` with real reads through spec-1's `resolve_connection`, rendering money as `Monetary_String`.

**Interface**:
```python
async def resolve_account_balances(ctx: TenantContext) -> list[AccountBalance]: ...

async def resolve_transaction_ledger(
    ctx: TenantContext, limit: int, offset: int
) -> LedgerResult: ...
```

**Responsibilities**:
- Obtain a tenant-scoped `AsyncConnection` via `resolve_connection(registry, catalog, ctx)`; all reads run inside that context manager so unqualified table names resolve to the tenant's schema only (Req 2.1, 2.4, 3.1, 3.4).
- `resolve_account_balances`: `SELECT id, account_number, account_name, current_balance FROM chart_of_accounts`; map each `current_balance` (`Decimal`) to a `Monetary_String` via `format_money` (Req 2.2, 2.3). Empty table → empty list, never an error (Req 2.5).
- `resolve_transaction_ledger`: validate `limit >= 0 and offset >= 0` (else raise a validation error, Req 3.7); compute `totalCount` via `SELECT count(*)`; fetch the page with a **stable `ORDER BY`** then `LIMIT/OFFSET`; map `debit_amount`/`credit_amount` to `Monetary_String`s (Req 3.2, 3.3, 3.5). `offset >= totalCount` → accurate `totalCount` with empty `entries` (Req 3.6).

### Component 3: `graphql/money.py` — `Monetary_String` rendering

**Purpose**: The single, pure boundary function that turns a DB `Decimal` into the exact string GraphQL emits, with no float ever in the path.

**Interface**:
```python
def format_money(value: Decimal) -> str: ...   # exact, 4 fractional digits
```

**Responsibilities**:
- Quantize to exactly four fractional digits using `Decimal` arithmetic (`value.quantize(Decimal("0.0001"))`); return `str(...)`. Never construct from / convert through `float` (Req 2.3, 3.3, 12.1, 12.2).
- Accept the full `NUMERIC(28,4)` magnitude range, both signs.

### Component 4: `graphql/resolvers_command.py` — gRPC mutation resolvers

**Purpose**: Back `bookManualJournalEntry` (real gRPC forward) and `overrideAiReconciliation` (perimeter contract).

**Interface**:
```python
def resolve_book_manual_journal_entry(
    ctx: TenantContext, input: JournalEntryInput
) -> TransactionStatus: ...

async def resolve_override_ai_reconciliation(
    ctx: TenantContext, input: ReconciliationOverrideInput
) -> ReconciliationStatus: ...
```

**Responsibilities**:
- `bookManualJournalEntry`: serialize the input verbatim (string-encoded amounts, **no float parse**) into `raw_json_payload`; call `commit_transaction(...)` from `ledger_client.py` with `command_type = "BOOK_JOURNAL_ENTRY"` (corrected from the scaffold's `"BookManualJournalEntry"`), `tenant_id = ctx.tenant_id`, `user_id = ctx.user_id` (Req 4.1, 4.6). Map `LedgerCommitResult` → `TransactionStatus`: success → `success=true, aggregateVersion=dynamic_version, errorDetails=null`; failure → `success=false, aggregateVersion=dynamic_version, errorDetails=tracking_error` (Req 4.2, 4.3). The reused client already enforces the 5 s `Commit_Timeout` and converts transport failure into a non-raising failure result (Req 4.4, 4.5).
- `overrideAiReconciliation`: validation/authorization only (scope + BOLA enforced by the guards), then record/forward a `RECONCILIATION_OVERRIDE` command carrying `bankTransactionId`, `matchedSystemEntityId`, `overrideReason`, and `ctx.user_id`; return `ReconciliationStatus(success=true, reconciledAt=...)`. Recording/forwarding failure → `success=false`, never an unhandled exception (Req 5.1–5.5). **No AI matching** is performed (spec 5).

### Component 5: `vault/document_vault.py` — `Document_Vault`

**Purpose**: Verify per-tenant document ownership and mint a short-lived, read-only, single-blob Azure Blob SAS.

**Interface**:
```python
@dataclass(frozen=True)
class DocumentRecord:
    document_id: uuid.UUID
    blob_container: str
    blob_path: str

async def lookup_document(ctx: TenantContext, document_id: uuid.UUID) -> DocumentRecord | None: ...

def mint_read_sas(record: DocumentRecord, *, now: datetime) -> SecureUrlResult: ...

async def resolve_private_document_url(
    ctx: TenantContext, document_id: uuid.UUID
) -> SecureUrlResult: ...   # raises Authorization_Error when ownership fails
```

**Responsibilities**:
- `lookup_document`: read the `Document_Registry` through `resolve_connection(registry, catalog, ctx)`; return the record iff a row for `document_id` exists in the requesting tenant's own scope, else `None` (Req 6.1). Because the connection is tenant-scoped, a `document_id` owned by another tenant is simply absent → `None` → cross-tenant denial (Req 6.7).
- `resolve_private_document_url`: `None` → raise `Authorization_Error`, issue no URL (Req 6.2); otherwise `mint_read_sas`.
- `mint_read_sas`: build a SAS with **read-only** permission (`BlobSasPermissions(read=True)` only — no write/delete/list), scoped to the single owning blob, with `expiry = now + 15 min` (`expiresAt`). Prefer a **user-delegation-key** SAS (AAD-issued, no account key) over an account-key SAS (Req 6.3, 6.4, 6.5). The backing container is private-access-only; access requires the SAS (Req 6.6).

### Component 6: `realtime/hub.py` — `Realtime_Hub`

**Purpose**: Authenticate, validate, persist, and fan out `ChatEnvelope`s on `/ws/chat`. Replaces the scaffold's echo-only router while keeping its `route_chat_envelope` validation shape.

**Interface**:
```python
async def authenticate_envelope(envelope: ChatEnvelope) -> TenantContext: ...
    # decode envelope.authentication_token via Auth_Guard logic; raise on failure

def channel_key(user_id_a: str, user_id_b: str) -> str: ...      # deterministic, order-independent

async def handle_bridge(ctx: TenantContext, envelope: ChatEnvelope) -> None: ...
async def handle_dm(ctx: TenantContext, envelope: ChatEnvelope) -> None: ...

class ConnectionManager:
    async def register(self, user_id: str, ws: WebSocket, topics: set[str]) -> None: ...
    async def unregister(self, user_id: str, ws: WebSocket) -> None: ...
    async def deliver_local(self, topic: str, message: dict) -> None: ...

class RedisFanout:
    async def publish(self, topic: str, message: dict) -> None: ...
    async def subscribe(self, topic: str) -> None: ...
    async def unsubscribe(self, topic: str) -> None: ...
```

**Responsibilities**:
- **Authentication**: decode `envelope.authentication_token` through the existing `Auth_Guard` (`_resolve_tenant_context`) into a `TenantContext`; derive `sender_id`/`tenant_id`/`scopes` from that context, never from client-supplied identity fields (Req 7.1, 7.3). Missing/malformed/invalid token → authentication error; do not route, deliver, or persist (Req 7.2). Invalid `scope` or missing scope-required routing key → validation error; no route/deliver/persist (Req 7.4, 7.5).
- **Bridge**: reject if `envelope.routing.tenant_id != ctx.tenant_id` (`Authorization_Error`, Req 8.3). Otherwise persist a `bridge_messages` row through `resolve_connection` with `sender_id = ctx.user_id` and `message_body`/`associated_entity_type`/`associated_entity_id` from the payload (Req 8.1, 8.2), **then** publish on `chat:bridge:<tenant_id>` (Req 8.4). A publish failure leaves the persisted row intact (Req 8.5).
- **DM**: reject if `payload.encrypted_payload` is missing/empty (validation error, no row — Req 10.4). Derive `Channel_Key` via `channel_key(ctx.user_id, routing.recipient_user_id)` (Req 9.1); persist an `internal_dms` row with the `Channel_Key`, resolved sender id, `recipient_user_id`, and the `encrypted_payload` **stored verbatim** (Req 10.1, 10.2); **then** publish on the `Channel_Key` topic. Never decrypt/transform the ciphertext and never log plaintext (Req 10.2, 10.3).
- **Fan-out / ordering**: persist the durable record **before** depending on delivery (Req 11.5); publish to the message's topic for cross-instance delivery (Req 11.1, 11.3, 11.4); maintain a `Redis_PubSub` subscription per relevant topic while a connection is open (Req 11.2); also attempt **local** delivery for same-instance recipients (Req 11.7). No live subscriber → persistence still completes without a delivery error (Req 11.6).

### Component 7: `realtime/models.py` — `ChatEnvelope` (typed)

**Purpose**: Promote the scaffold's loosely-typed envelope into a validated structure carrying `action`, `scope`, `authentication_token`, `routing`, and `payload`, reusing the scaffold's scope/routing validation (`BRIDGE_SCOPE`/`DM_SCOPE`, `_SCOPE_ROUTING_KEY`).

### Reused, unchanged components

| Component | Module | Reused for |
|---|---|---|
| `Auth_Guard` | `auth.py` (`_resolve_tenant_context`, `get_tenant_context`) | Authentication + BOLA for both GraphQL and WS |
| `TenantContextRequired` | `graphql_schema.py` | Gate 2 (BOLA) on every `tenantId`-bearing field |
| `gRPC_Client` | `ledger_client.py` (`commit_transaction`, `LedgerCommitResult`) | `bookManualJournalEntry` forwarding + timeout/transport handling |
| `Connection_Resolver` | `db/connection_resolver.py` (`resolve_connection`, `ResolvedConnection`) | Tenant-scoped reads/writes |
| `EngineRegistry` / `build_registry` | `db/config.py` | Pool/catalog/silo engines |
| String-typed GraphQL money fields | `graphql_schema.py` | `Monetary_String` boundary |

---

## Data Models

### GraphQL contract (PRD §3.1 — already typed in `graphql_schema.py`)

Output and input types are unchanged in shape from the scaffold; this spec fills their resolvers with real data. Monetary fields stay `String` (`Monetary_String`).

```python
@strawberry.type
class AccountBalance:
    account_id: strawberry.ID
    account_number: str
    account_name: str
    balance: str            # Monetary_String — exact decimal, never float

@strawberry.type
class LedgerEntry:
    id: strawberry.ID
    posted_at: str
    description: str
    debits: str             # Monetary_String
    credits: str            # Monetary_String

@strawberry.type
class LedgerResult:
    total_count: int        # count of rows in tenant scope (Req 3.2)
    entries: list[LedgerEntry]

@strawberry.type
class SecureUrlResult:
    document_id: strawberry.ID
    authorized_url: str     # embeds the SAS_Token
    expires_at: str         # issue time + 15 min (Req 6.3, 6.4)

@strawberry.type
class TransactionStatus:
    success: bool
    aggregate_version: int
    error_details: str | None = None

@strawberry.type
class ReconciliationStatus:
    success: bool
    reconciled_at: str

@strawberry.input
class JournalLineInput:
    account_number: str
    debit_amount: str       # Monetary_String — forwarded verbatim (Req 12.3)
    credit_amount: str      # Monetary_String

@strawberry.input
class JournalEntryInput:
    description: str
    value_date: str
    lines: list[JournalLineInput]

@strawberry.input
class ReconciliationOverrideInput:
    bank_transaction_id: uuid.UUID
    matched_system_entity_id: uuid.UUID
    override_reason: str
```

**Validation rules**:
- Every `balance`/`debits`/`credits` is produced by `format_money` (exact 4-dp `Decimal` → `str`); no field is typed or rendered through `float` (Req 12.1, 12.2).
- `getTransactionLedger` rejects negative `limit`/`offset` with a validation error before any read (Req 3.7).

### Read-model tables consumed (spec 1, PRD §2.2)

Read-only here; this spec issues `SELECT`s scoped to the tenant via `resolve_connection`.

| Table | Columns used | GraphQL mapping |
|---|---|---|
| `chart_of_accounts` | `id`, `account_number`, `account_name`, `current_balance NUMERIC(28,4)` | `AccountBalance{accountId, accountNumber, accountName, balance}` |
| `projected_ledger_entries` | `id`, `posted_at`, `description`, `debit_amount NUMERIC(28,4)`, `credit_amount NUMERIC(28,4)` | `LedgerEntry{id, postedAt, description, debits, credits}` |

**Stable ordering for pagination** (Req 3.5): `getTransactionLedger` orders by `(posted_at, id)` — `posted_at` is the natural ledger order and `id` (a UUID primary key) is the deterministic tie-breaker, so two requests with identical `limit/offset` over an unchanged data set return the identical page.

### Message tables written (spec 1)

**`bridge_messages`** (per-tenant schema, written through the tenant connection — Req 8.1, 8.2):

| Column | Source |
|---|---|
| `originating_firm_id` | `ctx.tenant_id` (resolved) |
| `sender_id` | `ctx.user_id` (resolved, never client-supplied) |
| `message_body` | `envelope.payload.message_body` |
| `associated_entity_type` | `envelope.payload.associated_entity_type` |
| `associated_entity_id` | `envelope.payload.associated_entity_id` |

**`internal_dms`** (`global_catalog` schema, unique `channel_key` — Req 10.1):

| Column | Source |
|---|---|
| `channel_key` | `channel_key(ctx.user_id, routing.recipient_user_id)` (Req 9.1) |
| `sender_id` | `ctx.user_id` (resolved) |
| `recipient_id` | `envelope.routing.recipient_user_id` |
| `encrypted_payload` | `envelope.payload.encrypted_payload`, **stored verbatim** (Req 10.2) |

### `Document_Registry` (assumed read-only dependency)

Per the clarification, `getPrivateDocumentUrl` reads a per-tenant `document_id → blob path` mapping resident in the requesting tenant's scope. Its physical creation is deferred to the persistence layer; this spec assumes the shape below and only reads it.

```python
# Assumed per-tenant table (read-only here); physical DDL owned by spec 1.
# tenant_documents(
#     document_id   UUID PRIMARY KEY,
#     blob_container TEXT NOT NULL,
#     blob_path      TEXT NOT NULL,      -- path of the single owning blob
#     created_at     TIMESTAMPTZ NOT NULL DEFAULT NOW()
# )
@dataclass(frozen=True)
class DocumentRecord:
    document_id: uuid.UUID
    blob_container: str
    blob_path: str
```

**Ownership rule**: a document is owned by the requesting tenant **iff** a matching row exists in that tenant's own scope. Because the lookup runs on a tenant-scoped connection, cross-tenant `document_id`s are invisible and yield `None` (denial), with no separate tenant-id filter to forget (Req 6.1, 6.7).

### `Channel_Key` derivation (Req 9)

```
channel_key(u1, u2) = "chat:dm:" + a + ":" + b
    where (a, b) = (u1, u2) sorted ascending lexicographically
```

The two participant UUID strings are sorted before joining, so the key is independent of sender/recipient order (Req 9.1, 9.2) and distinct unordered pairs yield distinct keys (Req 9.3). The **bridge** topic follows the documented convention `chat:bridge:<tenant_id>`.

### gRPC contract (unchanged, `apps/ledger/proto/ledger.proto`)

```protobuf
message CommitTransactionRequest {
  string tenant_id = 1; string user_id = 2; string command_type = 3;
  string aggregate_id = 4; int32 expected_version = 5; string raw_json_payload = 6;
}
message CommitTransactionResponse {
  bool is_success = 1; int32 execution_code = 2; int32 dynamic_version = 3; string tracking_error = 4;
}
```

**Mapping** (`LedgerCommitResult` → `TransactionStatus`): `is_success`→`success`; `dynamic_version`→`aggregateVersion`; `tracking_error`→`errorDetails` on failure, `null` on success (Req 4.2, 4.3). The journal-line amounts travel inside `raw_json_payload` as exact decimal strings (Req 4.6, 12.3).

---

## Sequence Diagrams

### Flow 1: GraphQL tenant-scoped read (`getTransactionLedger`)

```mermaid
sequenceDiagram
    participant C as Client
    participant A as Auth_Guard
    participant B as TenantContextRequired (BOLA)
    participant S as ScopeRequired (RBAC)
    participant R as Resolver
    participant CR as Connection_Resolver
    participant PG as PostgreSQL (tenant schema)

    C->>A: POST /graphql getTransactionLedger(tenantId, limit, offset)
    A->>A: decode/verify JWT → TenantContext
    A->>B: context resolved?
    alt no context
        B-->>C: Authorization_Error (UNAUTHENTICATED) — resolver not run
    else tenantId != ctx.tenant_id
        B-->>C: Authorization_Error (FORBIDDEN) — resolver not run
    else BOLA ok
        B->>S: ledger:read ⊆ ctx.scopes?
        alt scope missing
            S-->>C: Authorization_Error (FORBIDDEN) — resolver not run
        else authorized
            S->>R: run resolver
            alt limit<0 or offset<0
                R-->>C: validation error (no read)
            else
                R->>CR: resolve_connection(ctx)
                CR->>PG: SELECT count(*) ; SELECT ... ORDER BY (posted_at,id) LIMIT/OFFSET
                PG-->>R: rows (Decimal money)
                R->>R: format_money() per amount
                R-->>C: LedgerResult{totalCount, entries[]}
            end
        end
    end
```

### Flow 2: Journal-entry mutation over gRPC (`bookManualJournalEntry`)

```mermaid
sequenceDiagram
    participant C as Client
    participant G as Guards (Auth+BOLA+ledger:write)
    participant R as Resolver
    participant K as gRPC_Client (ledger_client)
    participant L as Ledger_Core (Rust)

    C->>G: bookManualJournalEntry(tenantId, input)
    G->>R: authorized (ledger:write)
    R->>R: serialize input verbatim (string amounts, no float)
    R->>K: commit_transaction(command_type="BOOK_JOURNAL_ENTRY", tenant_id, user_id, payload)
    K->>L: CommitTransaction(req)  [5s deadline]
    alt success
        L-->>K: {is_success=true, dynamic_version}
        K-->>R: LedgerCommitResult(success, version)
        R-->>C: TransactionStatus{success=true, aggregateVersion, errorDetails=null}
    else ledger rejects
        L-->>K: {is_success=false, dynamic_version, tracking_error}
        K-->>R: LedgerCommitResult(fail, version, error)
        R-->>C: TransactionStatus{success=false, aggregateVersion, errorDetails=tracking_error}
    else timeout / transport failure
        K-->>R: LedgerCommitResult(fail, 0, "deadline/unreachable")
        R-->>C: TransactionStatus{success=false, errorDetails!=null}
    end
```

### Flow 3: Secure Document Vault SAS issuance (`getPrivateDocumentUrl`)

```mermaid
sequenceDiagram
    participant C as Client
    participant G as Guards (Auth+BOLA+ledger:read)
    participant V as Document_Vault
    participant CR as Connection_Resolver
    participant REG as Document_Registry (tenant scope)
    participant BLOB as Azure Blob

    C->>G: getPrivateDocumentUrl(tenantId, documentId)
    G->>V: authorized
    V->>CR: resolve_connection(ctx)
    CR->>REG: SELECT blob_container, blob_path WHERE document_id = :id
    alt no row in tenant scope
        REG-->>V: none
        V-->>C: Authorization_Error — no URL issued
    else owned by tenant
        REG-->>V: DocumentRecord
        V->>BLOB: get user-delegation key (AAD)
        V->>V: mint read-only single-blob SAS, expiry = now+15min
        V-->>C: SecureUrlResult{documentId, authorizedUrl(SAS), expiresAt}
    end
```

### Flow 4: WebSocket DM + bridge fan-out across instances

```mermaid
sequenceDiagram
    participant SA as Sender (on instance #1)
    participant H1 as Realtime_Hub #1
    participant AG as Auth_Guard
    participant PG as PostgreSQL
    participant RD as Redis pub/sub
    participant H2 as Realtime_Hub #2
    participant RB as Recipient (on instance #2)

    SA->>H1: ChatEnvelope{scope=dm, authentication_token, routing.recipient_user_id, payload.encrypted_payload}
    H1->>AG: decode authentication_token → TenantContext
    alt auth fails / bad scope / missing routing / empty ciphertext
        H1-->>SA: error — not routed/persisted
    else valid
        H1->>H1: channel_key(sender, recipient) (order-independent)
        H1->>PG: INSERT internal_dms(channel_key, sender, recipient, encrypted_payload verbatim)
        Note over H1,PG: persistence precedes delivery (Req 11.5)
        H1->>RD: PUBLISH chat:dm:<key> (ciphertext only)
        H1->>H1: local deliver if sender-instance holds a subscriber
        RD->>H2: deliver chat:dm:<key>
        H2->>RB: send message frame
    end
```

---

## Low-Level Design

## Directory Layout (additions to `apps/api`)

```
apps/api/src/finops_api/
├── auth.py                       # existing — Auth_Guard, TenantContext (reused)
├── ledger_client.py              # existing — gRPC_Client (reused; command_type updated by caller)
├── graphql_schema.py             # existing — types + TenantContextRequired; resolvers now delegate
├── ws_chat.py                    # existing — route_chat_envelope validation (reused by hub)
├── db/                           # spec 1 — Connection_Resolver, EngineRegistry (reused)
├── graphql/
│   ├── permissions.py            # ScopeRequired, REQUIRED_SCOPES
│   ├── money.py                  # format_money
│   ├── resolvers_read.py         # resolve_account_balances, resolve_transaction_ledger
│   └── resolvers_command.py      # resolve_book_manual_journal_entry, resolve_override_ai_reconciliation
├── vault/
│   └── document_vault.py         # DocumentRecord, lookup_document, mint_read_sas, resolve_private_document_url
└── realtime/
    ├── models.py                 # ChatEnvelope (typed)
    └── hub.py                    # Realtime_Hub, ConnectionManager, RedisFanout, channel_key
```

## Key Functions with Formal Specifications

### Function: `ScopeRequired.has_permission` (graphql/permissions.py)

```python
def has_permission(self, source: Any, info: strawberry.Info, **kwargs: Any) -> bool
```

**Preconditions:**
- `self._required_scopes` is the immutable tuple of `Operation_Scope`s set at construction.
- The request has already passed `Auth_Guard` + `TenantContextRequired` (a `TenantContext` is present in `info.context`).

**Postconditions:**
- Returns `True` iff every scope in `self._required_scopes` is an element of `TenantContext.scopes`.
- Otherwise raises an `Authorization_Error` (`GraphQLError`, code `FORBIDDEN`); the resolver body is never invoked and no domain data is returned (Req 1.3).
- Deny-by-default: an empty/partial scope set never grants access (Req 1.5).
- Pure with respect to shared state: reads the context, raises or returns; mutates no instance field (concurrency-safe).

### Function: `format_money` (graphql/money.py)

```python
def format_money(value: Decimal) -> str
```

**Preconditions:**
- `value` is a `decimal.Decimal` within the `NUMERIC(28,4)` domain (≤ 24 integer digits, any sign).

**Postconditions:**
- Returns `str(value.quantize(Decimal("0.0001")))` — exactly four fractional digits, value-preserving.
- No `float` is constructed or used anywhere in the computation (Req 2.3, 3.3, 12.1, 12.2).
- Pure; no I/O.

### Function: `resolve_transaction_ledger` (graphql/resolvers_read.py)

```python
async def resolve_transaction_ledger(ctx: TenantContext, limit: int, offset: int) -> LedgerResult
```

**Preconditions:**
- `ctx` is a `TenantContext` validated by `Auth_Guard`/BOLA and authorized for `ledger:read`.

**Postconditions:**
- If `limit < 0` or `offset < 0`, raises a validation error and performs no read (Req 3.7).
- Otherwise reads `projected_ledger_entries` through `resolve_connection(ctx)` (tenant-scoped; no other tenant's rows are visible — Req 3.1, 3.4).
- `totalCount` equals the count of rows in the tenant's scope (Req 3.2).
- `entries` are the rows of the `(posted_at, id)`-ordered result in positions `[offset, offset+limit)`, each amount rendered by `format_money` (Req 3.2, 3.3, 3.5).
- If `offset >= totalCount`, `entries` is empty and `totalCount` is still accurate (Req 3.6).
- Determinism: two calls with equal `(limit, offset)` over an unchanged data set return identical pages (Req 3.5).

### Function: `resolve_book_manual_journal_entry` (graphql/resolvers_command.py)

```python
def resolve_book_manual_journal_entry(ctx: TenantContext, input: JournalEntryInput) -> TransactionStatus
```

**Preconditions:**
- `ctx` authorized for `ledger:write`; `input.lines` carries string-encoded decimal amounts.

**Postconditions:**
- Serializes `input` into `raw_json_payload` with amounts copied **verbatim** as strings (no float parse — Req 4.6, 12.3).
- Invokes `commit_transaction(command_type="BOOK_JOURNAL_ENTRY", tenant_id=ctx.tenant_id, user_id=ctx.user_id, ...)` (Req 4.1).
- Maps the result: `success`→`success`, `dynamic_version`→`aggregateVersion`, `tracking_error`→`errorDetails` (null on success) (Req 4.2, 4.3).
- Never raises for ledger rejection, the 5 s timeout, or transport failure — each yields `success=false` with non-null `errorDetails` (Req 4.4, 4.5).

### Function: `resolve_private_document_url` (vault/document_vault.py)

```python
async def resolve_private_document_url(ctx: TenantContext, document_id: uuid.UUID) -> SecureUrlResult
```

**Preconditions:**
- `ctx` authorized for `ledger:read`.

**Postconditions:**
- Reads the `Document_Registry` through `resolve_connection(ctx)`; if no row for `document_id` exists in the tenant's scope, raises an `Authorization_Error` and issues no SAS or URL (Req 6.2, 6.7).
- Otherwise returns `SecureUrlResult{documentId, authorizedUrl (embedding a read-only single-blob SAS), expiresAt = issue + 15 min}` (Req 6.3).
- The minted SAS grants **read only** to exactly the one owning blob — no write/delete/list, no other blob (Req 6.5); its validity window is ≤ 15 minutes (Req 6.4); the container is private-access-only (Req 6.6).

### Function: `channel_key` (realtime/hub.py)

```python
def channel_key(user_id_a: str, user_id_b: str) -> str
```

**Preconditions:**
- `user_id_a`, `user_id_b` are participant UUID strings.

**Postconditions:**
- Returns `"chat:dm:" + lo + ":" + hi` where `(lo, hi)` is `(user_id_a, user_id_b)` sorted ascending lexicographically.
- Order-independent: `channel_key(x, y) == channel_key(y, x)` (Req 9.1, 9.2).
- Injective on unordered pairs: distinct unordered pairs map to distinct keys (Req 9.3).
- Pure; no I/O.

### Function: `handle_dm` (realtime/hub.py)

```python
async def handle_dm(ctx: TenantContext, envelope: ChatEnvelope) -> None
```

**Preconditions:**
- `envelope` is authenticated (`ctx` from its `authentication_token`) and `scope == "dm"` with a non-empty `routing.recipient_user_id`.

**Postconditions:**
- If `payload.encrypted_payload` is missing/empty, raises a validation error and persists no `internal_dms` row (Req 10.4).
- Otherwise derives `Channel_Key`, persists an `internal_dms` row carrying the key, `ctx.user_id`, `recipient_user_id`, and `encrypted_payload` **stored verbatim** (Req 10.1, 10.2), **before** publishing (Req 11.5).
- Publishes the message on the `Channel_Key` topic for cross-instance fan-out and attempts local delivery for same-instance subscribers (Req 11.1, 11.3, 11.7).
- Never decrypts/transforms the ciphertext and never writes its plaintext to any log or store (Req 10.2, 10.3).

### Function: `handle_bridge` (realtime/hub.py)

```python
async def handle_bridge(ctx: TenantContext, envelope: ChatEnvelope) -> None
```

**Preconditions:**
- `envelope` authenticated, `scope == "bridge"`, with a non-empty `routing.tenant_id`.

**Postconditions:**
- If `envelope.routing.tenant_id != ctx.tenant_id`, raises an `Authorization_Error` and neither persists nor routes (Req 8.3).
- Otherwise persists a `bridge_messages` row through `resolve_connection(ctx)` with `sender_id = ctx.user_id` and the payload fields (Req 8.1, 8.2), **then** publishes on `chat:bridge:<tenant_id>` (Req 8.4).
- A `Redis_PubSub` publish failure leaves the persisted row intact and is not rolled back (Req 8.5).

## Algorithmic Pseudocode

### Algorithm: RBAC scope evaluation

```pascal
ALGORITHM hasPermission(requiredScopes, ctx)
INPUT:  requiredScopes : set of Operation_Scope ; ctx : TenantContext
OUTPUT: TRUE, or a raised Authorization_Error

BEGIN
  FOR each s IN requiredScopes DO
    IF s NOT IN ctx.scopes THEN
      RAISE Authorization_Error(FORBIDDEN)   // deny-by-default; resolver not run
    END IF
  END FOR
  RETURN TRUE
END
```

### Algorithm: Deterministic, order-independent channel key

```pascal
ALGORITHM channelKey(u1, u2)
INPUT:  u1, u2 : participant UUID strings
OUTPUT: a stable Channel_Key

BEGIN
  IF u1 <= u2 THEN (lo, hi) ← (u1, u2) ELSE (lo, hi) ← (u2, u1) END IF
  RETURN "chat:dm:" + lo + ":" + hi
END
```

### Algorithm: Authenticated message handling (persist-before-deliver)

```pascal
ALGORITHM handleEnvelope(envelope)
INPUT:  envelope : ChatEnvelope
OUTPUT: none, or a raised error (no persistence on rejection)

BEGIN
  ctx ← authenticateEnvelope(envelope.authentication_token)   // Auth_Guard; raises on failure (Req 7.2)
  IF envelope.scope NOT IN {"bridge","dm"} THEN RAISE ValidationError END IF   // Req 7.4
  requiredKey ← (scope = "bridge") ? "tenant_id" : "recipient_user_id"
  IF envelope.routing[requiredKey] is empty THEN RAISE ValidationError END IF  // Req 7.5

  IF envelope.scope = "bridge" THEN
    IF envelope.routing.tenant_id <> ctx.tenant_id THEN RAISE Authorization_Error END IF  // Req 8.3
    persistBridge(ctx, envelope)        // Req 8.1, 8.2  (durable record first — Req 11.5)
    topic ← "chat:bridge:" + ctx.tenant_id
  ELSE  // dm
    IF envelope.payload.encrypted_payload is empty THEN RAISE ValidationError END IF       // Req 10.4
    topic ← channelKey(ctx.user_id, envelope.routing.recipient_user_id)   // Req 9.1
    persistDm(ctx, envelope, topic)     // ciphertext verbatim — Req 10.1, 10.2 (first — Req 11.5)
  END IF

  publish(topic, message)               // cross-instance fan-out — Req 11.1, 11.3
  deliverLocalIfSubscribed(topic, message)   // same-instance — Req 11.7
END
```

---

## Correctness Properties

*A property is a characteristic or behavior that should hold true across all valid executions of a system — essentially, a formal statement about what the system should do. Properties serve as the bridge between human-readable specifications and machine-verifiable correctness guarantees.*

This layer **is** well suited to property-based testing: the RBAC/BOLA decision logic, exact-decimal money rendering, pagination, deterministic channel-key derivation, ciphertext passthrough, gRPC response mapping, and fan-out delivery all express universal "for all inputs" claims over large input spaces. The prework above classified each acceptance criterion and consolidated overlapping criteria into the unique properties below. Pure logic (RBAC, money, channel key, gRPC mapping, validation) is tested with fast in-process property tests; persistence- and Redis-backed properties run against an ephemeral PostgreSQL and an in-memory/fake pub-sub broker.

### Property 1: RBAC is deny-by-default and permits iff scopes are satisfied

*For any* operation with declared required scopes `R` and *any* `TenantContext` whose `scopes` set is `S`, the `RBAC_Scope_Guard` permits the resolver body to run **iff** `R ⊆ S`; whenever `R ⊄ S` it raises an `Authorization_Error`, the resolver body is never invoked, and no domain data is returned.

**Validates: Requirements 1.2, 1.3, 1.4, 1.5**

### Property 2: BOLA boundary holds for every operation

*For any* GraphQL operation, *any* `tenantId` argument `t`, and *any* `TenantContext.tenant_id` `c`, the operation proceeds to its resolver **iff** `t == c`; when `t != c` it returns an `Authorization_Error` and the resolver body is never invoked.

**Validates: Requirements 1.6**

### Property 3: Exact-decimal money passthrough

*For any* decimal value `d` in the `NUMERIC(28,4)` domain (up to 24 integer digits and 4 fractional digits, both signs), `format_money(d)` returns a string equal to `d` quantized to exactly four fractional digits, with no value drawn through a binary floating-point representation; consequently every `AccountBalance.balance`, `LedgerEntry.debits`, and `LedgerEntry.credits` is an exact `Monetary_String`.

**Validates: Requirements 2.3, 3.3, 12.1, 12.2**

### Property 4: Tenant-scoped read isolation and faithful mapping

*For any* two distinct tenants A and B with arbitrary `chart_of_accounts` / `projected_ledger_entries` rows, a read resolver invoked for A returns exactly the rows resident in A's schema (never any of B's), and each returned object maps its source row field-for-field — `AccountBalance{accountId, accountNumber, accountName, balance=format_money(current_balance)}` and `LedgerEntry{id, postedAt, description, debits, credits}` — with monetary fields rendered exactly.

**Validates: Requirements 2.2, 2.4, 3.4**

### Property 5: gRPC forwarding and response mapping

*For any* authorized journal-entry input and *any* `CommitTransactionResponse`, `bookManualJournalEntry` forwards a `CommitTransaction` request whose `command_type = "BOOK_JOURNAL_ENTRY"`, `tenant_id = ctx.tenant_id`, `user_id = ctx.user_id`, and whose `raw_json_payload` carries every line `debitAmount`/`creditAmount` byte-identical to the input strings (no float parse); and it maps the response so that `success = is_success`, `aggregateVersion = dynamic_version`, and `errorDetails = tracking_error` on failure / `null` on success.

**Validates: Requirements 4.1, 4.2, 4.3, 4.6, 12.3**

### Property 6: Pagination correctness and stability

*For any* set of `projected_ledger_entries` rows and *any* non-negative `(limit, offset)`, `getTransactionLedger` returns a `LedgerResult` whose `totalCount` equals the number of rows in the tenant's scope and whose `entries` are exactly the items in positions `[offset, offset+limit)` of the `(posted_at, id)`-ordered result (an empty list when `offset >= totalCount`); and two invocations with the same arguments over an unchanged data set return identical pages.

**Validates: Requirements 3.2, 3.5, 3.6**

### Property 7: Negative pagination arguments are rejected

*For any* `limit < 0` or `offset < 0`, `getTransactionLedger` raises a validation error and performs no read of `projected_ledger_entries`.

**Validates: Requirements 3.7**

### Property 8: Cross-tenant document ownership denial

*For any* tenant and *any* `documentId` that has no row in that tenant's own `Document_Registry` scope (including documents owned by a different tenant), `getPrivateDocumentUrl` returns an `Authorization_Error` and mints no `SAS_Token` or URL.

**Validates: Requirements 6.2, 6.7**

### Property 9: SAS is least-privilege and short-lived

*For any* owned document and *any* issue time `now`, the minted `SAS_Token` grants **read-only** permission to exactly the single owning blob (no write, delete, or list, and no other blob), and its expiry satisfies `expiresAt = now + 15 minutes` with the validity window no greater than 15 minutes.

**Validates: Requirements 6.3, 6.4, 6.5**

### Property 10: Channel key is deterministic, order-independent, and injective

*For any* two participant UUID strings `x` and `y`, `channel_key(x, y)` equals `chat:dm:<lo>:<hi>` where `(lo, hi)` is `(x, y)` sorted ascending; it is order-independent (`channel_key(x, y) == channel_key(y, x)`); and distinct unordered participant pairs yield distinct keys.

**Validates: Requirements 9.1, 9.2, 9.3**

### Property 11: DM ciphertext is persisted verbatim with no plaintext exposure

*For any* `dm`-scoped envelope carrying a non-empty `payload.encrypted_payload`, the `Realtime_Hub` persists an `internal_dms` row whose `encrypted_payload` is byte-identical to the supplied value and whose `channel_key`/`sender_id`/`recipient_id` are the derived key, the resolved `ctx.user_id`, and `routing.recipient_user_id`; the server never decrypts, re-encrypts, or transforms the ciphertext and never emits its plaintext to any log or store.

**Validates: Requirements 10.1, 10.2, 10.3**

### Property 12: Unauthenticated messages cause no side effects

*For any* envelope whose `authentication_token` is missing, malformed, or fails signature/expiry validation, the `Realtime_Hub` rejects it with an authentication error and performs no routing, delivery, or persistence.

**Validates: Requirements 7.2**

### Property 13: Envelope validation rejects bad scope/routing with no side effects

*For any* authenticated envelope whose `scope` is neither `"bridge"` nor `"dm"`, or whose scope-required routing key (`routing.tenant_id` for bridge, `routing.recipient_user_id` for dm) is absent or empty, the `Realtime_Hub` rejects it with a validation error and performs no routing, delivery, or persistence.

**Validates: Requirements 7.4, 7.5, 10.4**

### Property 14: Acting identity derives only from the authenticated context

*For any* envelope — including ones carrying adversarial client-supplied sender/identity fields — the `sender_id` and `tenant_id` the hub uses for routing and persistence equal the values resolved from the `authentication_token`'s `TenantContext`, never the client-supplied fields.

**Validates: Requirements 7.3**

### Property 15: Bridge message persists the correct fields

*For any* authenticated `bridge`-scoped envelope whose `routing.tenant_id` matches the context, the persisted `bridge_messages` row has `sender_id = ctx.user_id` and `message_body`/`associated_entity_type`/`associated_entity_id` equal to the envelope payload's corresponding fields.

**Validates: Requirements 8.2**

### Property 16: Bridge tenant boundary is enforced

*For any* authenticated `bridge`-scoped envelope, the message is persisted and routed **iff** `routing.tenant_id == ctx.tenant_id`; when they differ the hub returns an `Authorization_Error` and persists/routes nothing.

**Validates: Requirements 8.3**

### Property 17: Cross-instance fan-out delivers on the correct topic

*For any* accepted message and *any* arrangement of subscribers across one or more `Realtime_Hub` instances sharing a broker, the hub publishes to the correct derived topic (the `Channel_Key` for a `Direct_Message`, `chat:bridge:<tenant_id>` for a `Bridge_Message`), and every subscriber of that topic — whether on the originating instance (local delivery) or another instance (Redis fan-out) — receives the message; when no instance holds a subscriber, publication completes without raising a delivery error.

**Validates: Requirements 8.4, 11.1, 11.3, 11.4, 11.6, 11.7**

### Property 18: Persistence precedes delivery, and rejected messages persist nothing

*For any* accepted (authenticated and valid) message, the durable record is written before the message is published or delivered; and *for any* message that fails authentication or validation, no durable record is written.

**Validates: Requirements 11.5**

---

## Error Handling

### Scenario 1: Missing or insufficient scope (RBAC)
**Condition**: A required `Operation_Scope` is absent from `TenantContext.scopes`.
**Response**: `ScopeRequired.has_permission` raises an `Authorization_Error` (`GraphQLError`, code `FORBIDDEN`); the resolver body never runs and no data is returned (Req 1.3).
**Recovery**: The user obtains the required scope (role/assignment change) and retries.

### Scenario 2: Tenant mismatch (BOLA)
**Condition**: The `tenantId` argument differs from `TenantContext.tenant_id`.
**Response**: `TenantContextRequired` raises an `Authorization_Error` (`FORBIDDEN`) before the resolver (Req 1.6).
**Recovery**: The client switches to its authorized tenant context.

### Scenario 3: Negative pagination arguments
**Condition**: `getTransactionLedger` receives `limit < 0` or `offset < 0`.
**Response**: The resolver raises a GraphQL validation error before any read (Req 3.7).
**Recovery**: The client supplies non-negative values.

### Scenario 4: Ledger core rejection / timeout / transport failure
**Condition**: `CommitTransaction` returns `is_success=false`, exceeds the 5 s `Commit_Timeout`, or the channel is unreachable.
**Response**: The reused `gRPC_Client` converts each case into a `LedgerCommitResult(success=false, ...)`; the resolver returns `TransactionStatus{success:false, errorDetails!=null}` and never raises (Req 4.3, 4.4, 4.5).
**Recovery**: The UI surfaces a non-fatal error; the client retries (the entry was not committed).

### Scenario 5: Document not owned / not found
**Condition**: `getPrivateDocumentUrl` finds no `Document_Registry` row for the `documentId` in the requesting tenant's scope.
**Response**: The `Document_Vault` raises an `Authorization_Error`; no SAS or URL is issued (Req 6.2, 6.7).
**Recovery**: The client requests a document its tenant owns.

### Scenario 6: Override recording/forwarding failure
**Condition**: Recording or forwarding the `RECONCILIATION_OVERRIDE` command fails.
**Response**: `overrideAiReconciliation` returns `ReconciliationStatus{success:false}` rather than propagating an exception (Req 5.4).
**Recovery**: The client retries; AI matching is out of scope (spec 5).

### Scenario 7: WebSocket authentication failure
**Condition**: An envelope's `authentication_token` is missing, malformed, expired, or fails signature validation.
**Response**: The `Realtime_Hub` replies with an authentication error frame and performs no routing/delivery/persistence (Req 7.2). The socket stays open so the client can resend with a valid token.
**Recovery**: The client reconnects/resends with a fresh token.

### Scenario 8: Invalid envelope scope/routing or empty DM ciphertext
**Condition**: `scope` is unsupported, a scope-required routing key is missing, or a `dm` envelope's `encrypted_payload` is empty.
**Response**: The hub replies with a validation error frame; nothing is routed, delivered, or persisted (Req 7.4, 7.5, 10.4).
**Recovery**: The client corrects the envelope and resends.

### Scenario 9: Bridge tenant mismatch
**Condition**: A `bridge` envelope's `routing.tenant_id` differs from the resolved `TenantContext.tenant_id`.
**Response**: The hub returns an `Authorization_Error` and persists/routes nothing (Req 8.3).
**Recovery**: The client sends bridge messages only within its own tenant.

### Scenario 10: Redis publish fails after a durable write
**Condition**: A `bridge_messages`/`internal_dms` insert succeeds but the subsequent `Redis_PubSub` publish fails.
**Response**: The hub leaves the persisted row intact (no rollback); the durable record is retained even though live fan-out did not occur (Req 8.5, 11.6).
**Recovery**: Delivery is best-effort; the record remains queryable. Reconnecting subscribers read history through later reads (outside this spec's realtime path).

---

## Testing Strategy

Property-based testing **is** appropriate here (see the Correctness Properties rationale). The split below keeps pure-logic properties fast and in-process, and runs persistence/Redis-backed properties against ephemeral infrastructure.

### Property-Based Testing Approach
- **Library**: Hypothesis (Python), consistent with the existing `apps/api` suite.
- **Minimum 100 iterations** per property test.
- **Tag format** on each test: `# Feature: api-graphql-and-realtime, Property {number}: {property_text}`.
- **Each correctness property maps to a single property-based test.**
- **Pure / fast properties (no external I/O)**: Property 1 (RBAC), Property 2 (BOLA), Property 3 (money), Property 5 (gRPC forwarding/mapping, with a mocked `commit_transaction`), Property 7 (negative pagination), Property 9 (SAS least-privilege/expiry, with a faked blob/user-delegation client), Property 10 (channel key), Property 12/13/14 (auth/validation/identity, with a stubbed broker and persistence sink), Property 17 (fan-out, with two in-process hubs over a fake broker), Property 18 (persist-before-deliver ordering via instrumented sinks). Generators produce arbitrary scope sets, tenant-id pairs, `Decimal`s across the `NUMERIC(28,4)` domain (extremes and both signs), journal inputs with string amounts, UUID pairs, opaque ciphertext byte/char strings, and adversarial envelope identity fields.
- **DB-backed properties**: Property 4 (read isolation/mapping), Property 6 (pagination correctness/stability), Property 8 (document ownership denial), Property 11 (DM ciphertext verbatim), Property 15 (bridge field mapping), Property 16 (bridge tenant boundary) — run against an ephemeral PostgreSQL (Testcontainers or CI service container) seeded for two tenants, exercising reads/writes through the real `Connection_Resolver`.

### Unit / Example Testing Approach
- **EXAMPLE**: the `REQUIRED_SCOPES` mapping binds the documented scope to each of the five operations (1.1); gRPC deadline path → `success=false` with non-null `errorDetails` (4.4); gRPC transport failure → graceful failure result (4.5); `overrideAiReconciliation` success shape `{success:true, reconciledAt}` (5.3) and validation-only behavior with no matching (5.1, 5.5); recording/forwarding failure → `success=false` (5.4); GraphQL schema typing keeps every monetary field a `String` (12.1).
- **EDGE_CASE**: empty `chart_of_accounts` → empty list, no error (2.5); a `Redis_PubSub` publish failure after a bridge insert leaves the row intact (8.5).

### Integration / Smoke Testing Approach
- **INTEGRATION**: `getAccountBalances`/`getTransactionLedger`/`getPrivateDocumentUrl` reach the right tables through `resolve_connection` (2.1, 3.1, 6.1); WS authentication wiring resolves a `TenantContext` from the token (7.1); bridge persistence end-to-end into the tenant's `bridge_messages` (8.1); subscription lifecycle — an open connection holds subscriptions to its topics and drops them on disconnect (11.2). These use a real PostgreSQL and a real (or containerized) Redis.
- **SMOKE**: the document container is private-access-only with no public access (6.6); the override resolver invokes no AI-matching dependency (5.5).

---

## Security Considerations

- **Defense in depth — BOLA + RBAC, deny-by-default**: every `tenantId`-bearing operation passes authentication, then the BOLA tenant-equality check (`TenantContextRequired`), then the RBAC scope check (`ScopeRequired`), all **before** the resolver body runs (Properties 1, 2). A failure at any gate yields an `Authorization_Error` with no resolver invocation and no data. RBAC grants only when the operation's required scopes are a subset of `TenantContext.scopes`; the absence of a scope is a denial, never a default-allow.
- **Tenant data isolation**: all reads/writes flow through spec-1's `Connection_Resolver`, whose tenant-scoped connection makes another tenant's rows invisible (Property 4). Document ownership rides on the same mechanism — a cross-tenant `documentId` is simply absent in the requester's scope, so there is no separate filter to forget (Property 8).
- **SAS least privilege and short lifetime**: the `Document_Vault` mints a **read-only**, **single-blob** SAS valid for ≤ 15 minutes, preferring an AAD **user-delegation key** over an account key so no long-lived account secret is embedded; the backing container is private-access-only and unreachable without a valid, unexpired SAS (Property 9; Req 6.6).
- **Ciphertext-only DMs / no plaintext at rest or in logs**: the hub stores the client-supplied `encrypted_payload` verbatim and never decrypts, transforms, or logs its plaintext (Property 11). DM payloads are treated as opaque tokens throughout processing.
- **Identity is server-derived**: `sender_id`/`tenant_id` come only from the authenticated `TenantContext`, never from client-supplied envelope fields, defeating sender-spoofing (Property 14). Unauthenticated or invalid messages cause no routing, delivery, or persistence (Properties 12, 13).
- **Redis topic isolation**: bridge topics are namespaced per tenant (`chat:bridge:<tenant_id>`) and DM topics are the deterministic per-pair `Channel_Key`, so a subscriber only receives traffic for topics it is entitled to; published DM frames carry only ciphertext.
- **No credential literals**: the JWT signing secret (`auth.py`), database credentials (`db/config.py`), the ledger gRPC address (`ledger_client.py`), and the Azure Blob/Redis connection settings are all read from the environment (Azure Key Vault in production); none is hardcoded, and secrets/DSNs are excluded from logs.
- **Durability before delivery**: a message's durable record is written before fan-out, and a publish failure never rolls back the record (Property 18; Req 8.5, 11.6), so an audit trail survives transient messaging outages.

---

## Dependencies

| Concern | Addition to `apps/api` |
|---|---|
| Redis pub/sub client (async) | `redis>=5.0` (uses `redis.asyncio`) |
| Azure Blob SAS issuance | `azure-storage-blob>=12.19` (SAS + user-delegation key) |
| Azure AD credential (user-delegation key) | `azure-identity>=1.16` |
| GraphQL / WS perimeter (existing) | `strawberry-graphql`, `fastapi`, `uvicorn`, `websockets` |
| gRPC client (existing) | `grpcio` (`ledger_client.py`, reused) |
| Persistence (spec 1, existing) | `sqlalchemy[asyncio]>=2.0`, `asyncpg>=0.29` (via `Connection_Resolver`) |
| Auth (existing) | `pyjwt` (owns `TenantContext`) |
| Property testing (existing) | `hypothesis>=6.100` |
| DB/Redis-backed test fixtures (dev) | `testcontainers[postgresql]>=4.0` and a Redis container/service; an in-memory fake broker for pure fan-out properties |

All additions live inside the existing `apps/api` `pyproject.toml` and `uv` toolchain; no new workspace package is introduced. The external runtime dependencies are PostgreSQL (spec 1), the Rust `Ledger_Core` gRPC service (spec 2), Azure Redis, and Azure Blob Storage — provisioning of the latter two is infrastructure, not application logic, and out of scope beyond client configuration.
