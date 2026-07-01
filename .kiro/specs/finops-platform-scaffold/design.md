# Design Document: FinOps Platform Scaffold (Unified FinOps Engine)

## Overview

This document specifies the design for scaffolding a polyglot monorepo for the **Unified FinOps Engine** — a highly scalable, multi-tenant financial SaaS platform targeting Microsoft Azure. The architecture follows the **Polyglot Hexagonal (Ports and Adapters)** pattern with **Event Sourcing & CQRS**, as authoritatively defined in `docs/prd.md` and `docs/ui-spec.md`.

The scope of this design is the **scaffold** — the foundational, runnable skeleton of the system — not the full feature set. The scaffold establishes four pillars: (1) a Turborepo-based workspace tying together four applications and two shared packages; (2) a Next.js 14+ frontend foundation styled to the Stripe-like UI spec with a dashboard shell and a high-density data table; (3) a FastAPI inbound adapter (the Python "port") with JWT/tenant middleware, a GraphQL stub, and a WebSocket router; and (4) a Rust core ledger (the transactional "domain core") exposing a gRPC server matching the PRD's `ledger.proto`.

The design deliberately favors structural correctness and contract fidelity over business logic. Each service is a *stub* that exercises the real wire protocols (GraphQL, gRPC, WebSocket, JWT) so that later phases can replace dummy handlers with domain logic without re-plumbing. This document provides both the **high-level design** (system topology, component boundaries, data/contract models, sequence flows) and the **low-level design** (directory layouts, file contents, function signatures with formal specifications, and algorithmic pseudocode).

---

## High-Level Design

## Architecture

### Monorepo Topology

The repository is a Turborepo + NPM-workspace monorepo. Node-native projects (`web`, `ui`, `config`) are first-class workspace members; the Python (`api`) and Rust (`ledger`) projects live inside the same tree but manage their own toolchains (`uv` and `cargo`) and are orchestrated by Turbo through wrapper `package.json` scripts.

```mermaid
graph TD
    Root["Repo Root<br/>turbo.json + package.json (workspaces)"]

    subgraph Apps["/apps"]
        Web["web<br/>Next.js 14 App Router<br/>React + Tailwind + TS"]
        Api["api<br/>Python · FastAPI · uv"]
        Ledger["ledger<br/>Rust · Cargo · tonic"]
    end

    subgraph Packages["/packages"]
        UI["ui<br/>Shared React components"]
        Config["config<br/>ESLint · TSConfig · Prettier"]
    end

    Root --> Apps
    Root --> Packages
    Web -->|imports| UI
    Web -->|extends| Config
    UI -->|extends| Config
    Web -->|GraphQL/WSS| Api
    Api -->|gRPC :50051| Ledger
```

### Runtime Topology (mapped to Azure, per PRD §1)

The scaffold runs locally but mirrors the production tier mapping so the dev topology is a faithful miniature of the AKS deployment.

```mermaid
graph TD
    Browser["Client Browser<br/>(Next.js web)"]
    subgraph Compute["Compute Layer"]
        FastAPI["Python Inbound Adapter<br/>FastAPI :8000<br/>GraphQL + WebSocket"]
        Rust["Rust Core Ledger<br/>gRPC :50051"]
    end
    subgraph Data["Data Layer (future)"]
        PG[("Azure PostgreSQL<br/>Event Store")]
        Redis[("Azure Redis<br/>Pub/Sub + Sessions")]
        Blob[("Azure Blob<br/>Private PDF Vault")]
    end

    Browser -->|HTTPS GraphQL| FastAPI
    Browser -->|WSS chat| FastAPI
    FastAPI -->|gRPC CommitTransaction| Rust
    FastAPI -.future.-> PG
    FastAPI -.future.-> Redis
    Rust -.future.-> PG
    FastAPI -.future.-> Blob
```

### Architectural Boundaries (Hexagonal)

| Hexagonal role | Scaffold artifact | Responsibility |
|---|---|---|
| **Driving / Inbound Adapter** | `apps/api` (FastAPI) | Translate external protocols (GraphQL, WebSocket, JWT) into internal commands; enforce BOLA/RBAC at the perimeter. |
| **Domain Core** | `apps/ledger` (Rust) | Pure ledger math, constraint checking, event append, cryptographic hashing. Exposed only via gRPC port. |
| **Driven / Outbound Port** | gRPC channel (`ledger.proto`) | The contract between adapter and core. |
| **Presentation** | `apps/web` (Next.js) | User-facing shell, data tables, context switching. |
| **Shared Kernel** | `packages/ui`, `packages/config` | Cross-cutting React components and tooling config. |

## Components and Interfaces

### Component 1: Workspace Root (Turborepo orchestration)

**Purpose**: Define the workspace graph, pipeline tasks, and shared scripts. Provides `dev`, `build`, `lint`, and `test` task orchestration across heterogeneous toolchains.

**Interface** (task pipeline contract):
```jsonc
// turbo.json — task graph
{
  "tasks": {
    "build": { "dependsOn": ["^build"], "outputs": [".next/**", "dist/**", "target/**"] },
    "dev":   { "cache": false, "persistent": true },
    "lint":  {},
    "test":  { "dependsOn": ["^build"] }
  }
}
```

**Responsibilities**:
- Declare `apps/*` and `packages/*` as workspaces.
- Expose root scripts that fan out to per-project commands.
- Bridge non-Node projects via `package.json` script shims (`uv run`, `cargo run`).

### Component 2: `apps/web` — Frontend Foundation

**Purpose**: Next.js 14 App Router application providing the dashboard shell and the high-density data table, styled to `ui-spec.md`.

**Interface** (key exported React surfaces):
```typescript
// Dashboard shell — wraps all authenticated pages
export function DashboardLayout(props: { children: React.ReactNode }): JSX.Element

// Generic high-density ledger table
export function DataTable<TData, TValue>(props: DataTableProps<TData, TValue>): JSX.Element

interface DataTableProps<TData, TValue> {
  columns: ColumnDef<TData, TValue>[]
  data: TData[]
  enableRowSelection?: boolean   // default true
  stickyHeader?: boolean         // default true
}
```

**Responsibilities**:
- Apply design tokens (Inter / JetBrains Mono, `tabular-nums`, color palette, 1px borders).
- Render fixed 240px sidebar + top nav + fluid content region.
- Provide a reusable, sortable, selectable table with sticky headers.

### Component 3: `apps/api` — FastAPI Inbound Adapter

**Purpose**: The Python perimeter. Decodes JWTs, extracts `tenant_id`, exposes a GraphQL endpoint stub and a WebSocket chat router.

**Interface** (HTTP/WS surface):
```python
# Dependency that yields the authenticated tenant context
async def get_tenant_context(
    credentials: HTTPAuthorizationCredentials = Security(bearer)
) -> TenantContext: ...

# Mounted routes
# POST /graphql        -> GraphQL schema (Strawberry)
# WS   /ws/chat        -> WebSocket chat router
# GET  /health         -> liveness probe
```

**Responsibilities**:
- Decode/validate the JWT bearer token; reject malformed tokens with 401.
- Extract `active_tenant_context` and the matching tenant mapping (BOLA boundary).
- Serve a dummy GraphQL `Query`/`Mutation` matching the PRD schema shape.
- Accept WebSocket connections and echo/route chat envelopes.

### Component 4: `apps/ledger` — Rust Core Ledger

**Purpose**: The transactional domain core. Hosts a `tonic` gRPC server implementing `CoreLedgerEngine` with a dummy `CommitTransaction` response.

**Interface** (gRPC service, from `ledger.proto`):
```protobuf
service CoreLedgerEngine {
  rpc CommitTransaction (CommitTransactionRequest) returns (CommitTransactionResponse);
  rpc RebuildProjections (RebuildRequest) returns (RebuildResponse);
}
```

**Responsibilities**:
- Compile `ledger.proto` via `prost`/`tonic-build`.
- Bind a gRPC server to `0.0.0.0:50051`.
- Return a deterministic dummy `CommitTransactionResponse` (`is_success = true`, incremented `dynamic_version`).

### Component 5: `packages/ui` — Shared Component Library

**Purpose**: Houses the Shadcn-derived primitives and shared components consumed by `apps/web` (and future apps).

**Interface**:
```typescript
export { Button } from "./components/button"
export { DataTable } from "./components/data-table"
// ...re-exported primitives
```

### Component 6: `packages/config` — Shared Tooling Config

**Purpose**: Single source of truth for ESLint, TSConfig, and Prettier so every Node workspace extends one baseline.

**Interface** (consumed via `extends` / `import`):
```jsonc
// tsconfig.base.json, eslint-preset.js, prettier-preset.js
```

## Data Models

The scaffold mirrors the PRD's authoritative models as TypeScript/Python/Rust types and protobuf/GraphQL contracts. Full persistence is out of scope; these models define the **shape** the stubs honor.

### Model: TenantContext (decoded JWT claims — `apps/api`)

```python
@dataclass(frozen=True)
class TenantMapping:
    tenant_id: str
    schema_name: str
    scopes: list[str]

@dataclass(frozen=True)
class TenantContext:
    user_id: str
    tenant_id: str          # == active_tenant_context, validated against mappings
    schema_name: str
    scopes: list[str]
```

**Validation Rules**:
- `tenant_id` MUST appear in the token's `tenant_mappings`; otherwise 403 (BOLA).
- JWT signature MUST verify against the configured secret; otherwise 401.
- `scopes` is the granted scope array for the active mapping (used by future RBAC checks).

### Model: GraphQL Contract (perimeter — `apps/api`)

Stub types mirror PRD §3.1. Monetary fields are **string-encoded** to avoid IEEE-754 rounding (per PRD).

```python
@strawberry.type
class AccountBalance:
    account_id: strawberry.ID
    account_number: str
    account_name: str
    balance: str            # string-encoded decimal

@strawberry.type
class LedgerEntry:
    id: strawberry.ID
    posted_at: str
    description: str
    debits: str
    credits: str
```

**Validation Rules**:
- `getAccountBalances`, `getTransactionLedger` require a resolved `TenantContext`.
- Monetary strings are passed through verbatim in the stub (no float parsing).

### Model: WebSocket Chat Envelope (`apps/api`)

```python
@dataclass
class ChatEnvelope:
    action: str                       # "publish_message"
    scope: Literal["bridge", "dm"]
    authentication_token: str
    routing: dict                     # tenant_id/ca_firm_id OR recipient_user_id
    payload: dict                     # message_body / encrypted_payload
```

**Validation Rules**:
- `scope` MUST be `"bridge"` or `"dm"`.
- `bridge` routing MUST contain `tenant_id`; `dm` routing MUST contain `recipient_user_id`.

### Model: gRPC Messages (`apps/ledger` — from `ledger.proto`)

```protobuf
message CommitTransactionRequest {
  string tenant_id = 1;
  string user_id = 2;
  string command_type = 3;
  string aggregate_id = 4;
  int32 expected_version = 5;
  string raw_json_payload = 6;
}
message CommitTransactionResponse {
  bool is_success = 1;
  int32 execution_code = 2;
  int32 dynamic_version = 3;
  string tracking_error = 4;
}
```

**Validation Rules (scaffold)**:
- Response `dynamic_version` = `expected_version + 1` (optimistic-concurrency placeholder).
- `is_success = true`, `execution_code = 0`, `tracking_error = ""` for the dummy path.

### Frontend Domain Type (`apps/web`)

```typescript
// Row model for the high-density ledger DataTable demo
export interface LedgerRow {
  id: string
  postedAt: string
  description: string
  debits: string   // tabular-nums, right-aligned
  credits: string
}
```

---

## Sequence Diagrams

### Flow 1: CQRS Command Path (web → api → ledger)

This is the scaffold's end-to-end "hello world" exercising every wire protocol.

```mermaid
sequenceDiagram
    participant W as web (Next.js)
    participant A as api (FastAPI)
    participant G as Auth Guard
    participant L as ledger (Rust gRPC)

    W->>A: POST /graphql bookManualJournalEntry(tenantId, input)
    A->>G: decode JWT, validate tenant_id ∈ mappings
    alt invalid signature
        G-->>A: raise 401
        A-->>W: GraphQL error (UNAUTHENTICATED)
    else tenant mismatch
        G-->>A: raise 403 (BOLA)
        A-->>W: GraphQL error (FORBIDDEN)
    else authorized
        G-->>A: TenantContext{user_id, tenant_id, scopes}
        A->>L: gRPC CommitTransaction(req)
        L->>L: dummy validate + version+1
        L-->>A: CommitTransactionResponse{is_success, dynamic_version}
        A-->>W: TransactionStatus{success, aggregateVersion}
    end
```

### Flow 2: WebSocket Chat Connection

```mermaid
sequenceDiagram
    participant W as web
    participant A as api (/ws/chat)

    W->>A: WS connect /ws/chat
    A-->>W: accept
    W->>A: ChatEnvelope{action: publish_message, scope}
    A->>A: validate scope + routing keys
    alt valid
        A-->>W: ack {status: routed}
    else invalid
        A-->>W: error {detail}
    end
```

### Flow 3: Frontend Render (DashboardLayout + DataTable)

```mermaid
sequenceDiagram
    participant Page as App Router Page
    participant Layout as DashboardLayout
    participant Table as DataTable
    participant RT as @tanstack/react-table

    Page->>Layout: render(children)
    Layout->>Layout: mount Sidebar(240px) + TopNav
    Layout->>Page: render content slot
    Page->>Table: <DataTable columns data />
    Table->>RT: useReactTable({columns, data, rowSelection})
    RT-->>Table: table model (rows, headers)
    Table-->>Page: sticky-header table + selection bar
```

---

## Low-Level Design

## Directory Layout

```
LedgerMind/
├── package.json                # workspaces: apps/*, packages/*
├── turbo.json
├── .npmrc
├── apps/
│   ├── web/                     # Next.js 14 App Router
│   │   ├── app/
│   │   │   ├── layout.tsx
│   │   │   ├── globals.css      # design tokens, font faces
│   │   │   └── (dashboard)/
│   │   │       └── ledger/page.tsx
│   │   ├── components/
│   │   │   ├── dashboard-layout.tsx
│   │   │   ├── sidebar.tsx
│   │   │   └── top-nav.tsx
│   │   ├── lib/columns.tsx
│   │   ├── tailwind.config.ts
│   │   ├── tsconfig.json        # extends packages/config
│   │   └── package.json
│   ├── api/                     # FastAPI (uv)
│   │   ├── pyproject.toml
│   │   ├── src/finops_api/
│   │   │   ├── main.py
│   │   │   ├── auth.py          # JWT/tenant middleware
│   │   │   ├── graphql_schema.py
│   │   │   └── ws_chat.py
│   │   └── package.json         # script shim: uv run
│   └── ledger/                  # Rust (cargo)
│       ├── Cargo.toml
│       ├── build.rs             # tonic-build compiles proto
│       ├── proto/ledger.proto
│       ├── src/main.rs
│       └── package.json         # script shim: cargo run
└── packages/
    ├── ui/
    │   ├── src/components/{button,data-table}.tsx
    │   ├── src/index.ts
    │   └── package.json
    └── config/
        ├── tsconfig.base.json
        ├── eslint-preset.js
        ├── prettier-preset.js
        └── package.json
```

## Core Interfaces/Types

### `packages/config` — Shared TSConfig base

```jsonc
// packages/config/tsconfig.base.json
{
  "$schema": "https://json.schemastore.org/tsconfig",
  "compilerOptions": {
    "strict": true,
    "esModuleInterop": true,
    "skipLibCheck": true,
    "target": "ES2022",
    "moduleResolution": "Bundler",
    "jsx": "preserve",
    "incremental": true
  }
}
```

### `apps/web` — Design Tokens (Tailwind, from ui-spec.md)

```typescript
// tailwind.config.ts (excerpt) — Stripe-like tokens
export default {
  theme: {
    extend: {
      colors: {
        bg:      "#F7F9FC",   // app background
        surface: "#FFFFFF",   // card
        ink:     "#1A1F36",   // primary text
        muted:   "#4F566B",   // secondary text
        accent:  "#635BFF",   // blurple
        border:  "#E3E8EE",   // 1px borders
        ok:      "#00D924",
        danger:  "#FF2C3C",
        warn:    "#FFB020",
      },
      fontFamily: {
        sans: ["Inter", "system-ui", "sans-serif"],
        mono: ["JetBrains Mono", "Geist Mono", "monospace"],
      },
      boxShadow: { pop: "0 2px 5px rgba(0,0,0,0.05)" },
    },
  },
} satisfies import("tailwindcss").Config
```

## Key Functions with Formal Specifications

### Function: `get_tenant_context` (apps/api/auth.py)

```python
async def get_tenant_context(
    credentials: HTTPAuthorizationCredentials = Security(bearer),
) -> TenantContext
```

**Preconditions:**
- `credentials.credentials` is a non-empty bearer token string.
- `JWT_SIGNING_SECRET` is configured in the environment.

**Postconditions:**
- Returns a `TenantContext` whose `tenant_id` is present in the token's `tenant_mappings`.
- Raises `HTTPException(401)` iff the signature is invalid or the token is malformed.
- Raises `HTTPException(403)` iff `active_tenant_context` is not among the user's mappings (BOLA boundary).
- No mutation of global state; pure function of the token.

**Loop Invariants:**
- During mapping search, every inspected entry has been compared by `tenant_id`; the first match short-circuits and no later entry can override it.

### Function: `DataTable` (packages/ui/src/components/data-table.tsx)

```typescript
function DataTable<TData, TValue>(props: DataTableProps<TData, TValue>): JSX.Element
```

**Preconditions:**
- `columns` is a valid `ColumnDef[]`; `data` is an array (possibly empty).

**Postconditions:**
- Renders exactly `data.length` body rows plus one sticky header row.
- When `enableRowSelection`, the selection count reflects the number of checked rows and a floating action bar appears iff count > 0.
- No mutation of the input `data` array (renders from a derived row model).

**Loop Invariants:**
- While mapping rows to elements, each rendered row corresponds to exactly one input datum at the same index; the rendered count never exceeds `data.length`.

### Function: `commit_transaction` (apps/ledger/src/main.rs — gRPC handler)

```rust
async fn commit_transaction(
    &self,
    request: Request<CommitTransactionRequest>,
) -> Result<Response<CommitTransactionResponse>, Status>
```

**Preconditions:**
- The inbound `CommitTransactionRequest` is a well-formed protobuf message (guaranteed by `tonic` decode).

**Postconditions:**
- Returns `Ok(Response)` with `is_success = true`, `execution_code = 0`, `dynamic_version = expected_version + 1`, `tracking_error = ""`.
- Pure and deterministic for the scaffold: identical request fields yield identical responses.
- No persistence side effects in the scaffold.

**Loop Invariants:** N/A (no loops in the dummy handler).

## Algorithmic Pseudocode

### Algorithm: JWT Tenant Context Resolution (auth.py)

```pascal
ALGORITHM resolveTenantContext(token)
INPUT:  token (raw bearer JWT string)
OUTPUT: TenantContext OR raised HTTP error

BEGIN
  // Step 1: Verify signature & decode
  TRY
    payload ← jwt.decode(token, JWT_SIGNING_SECRET, algorithms=["HS256"])
  CATCH DecodeError
    RAISE Http401("Invalid token signature")
  END TRY

  mappings ← payload["tenant_mappings"]          // list
  active   ← payload["active_tenant_context"]     // string

  // Step 2: Enforce BOLA boundary
  matched ← NULL
  FOR each m IN mappings DO
    ASSERT (matched = NULL) BEFORE assignment   // loop invariant
    IF m.tenant_id = active THEN
      matched ← m
      BREAK
    END IF
  END FOR

  IF matched = NULL THEN
    RAISE Http403("Security Context Violation")
  END IF

  // Step 3: Build context
  RETURN TenantContext(
    user_id    = payload["sub"],
    tenant_id  = active,
    schema_name= matched.schema_name,
    scopes     = matched.scopes
  )
END
```

**Preconditions:** `token` is a non-empty string; `JWT_SIGNING_SECRET` configured.
**Postconditions:** Returns a context whose `tenant_id` ∈ mappings, or raises 401/403.
**Loop Invariants:** `matched` is NULL until the first `tenant_id` equality, after which the loop terminates.

### Algorithm: gRPC Dummy Commit (ledger/src/main.rs)

```pascal
ALGORITHM commitTransaction(req)
INPUT:  req : CommitTransactionRequest
OUTPUT: CommitTransactionResponse

BEGIN
  // Scaffold: no validation against an event store yet
  nextVersion ← req.expected_version + 1
  RETURN CommitTransactionResponse(
    is_success      = TRUE,
    execution_code  = 0,
    dynamic_version = nextVersion,
    tracking_error  = ""
  )
END
```

**Preconditions:** `req` is a decoded protobuf message.
**Postconditions:** `dynamic_version = expected_version + 1`; success fields set.
**Loop Invariants:** N/A.

### Algorithm: WebSocket Envelope Routing (ws_chat.py)

```pascal
ALGORITHM routeChatEnvelope(envelope)
INPUT:  envelope : ChatEnvelope
OUTPUT: ack OR error

BEGIN
  IF envelope.scope NOT IN {"bridge", "dm"} THEN
    RETURN error("unsupported scope")
  END IF

  IF envelope.scope = "bridge" THEN
    IF "tenant_id" NOT IN envelope.routing THEN
      RETURN error("bridge requires tenant_id")
    END IF
  ELSE  // dm
    IF "recipient_user_id" NOT IN envelope.routing THEN
      RETURN error("dm requires recipient_user_id")
    END IF
  END IF

  // Scaffold: echo acknowledgement (no Redis pub/sub yet)
  RETURN ack(status = "routed", scope = envelope.scope)
END
```

**Preconditions:** `envelope` is a parsed JSON object matching `ChatEnvelope`.
**Postconditions:** Returns `ack` iff scope and routing keys are valid; otherwise `error`.
**Loop Invariants:** N/A.

## Example Usage

### `apps/ledger` — gRPC server bootstrap (Rust)

```rust
// src/main.rs
use tonic::{transport::Server, Request, Response, Status};
use ledger::core_ledger_engine_server::{CoreLedgerEngine, CoreLedgerEngineServer};
use ledger::{CommitTransactionRequest, CommitTransactionResponse,
             RebuildRequest, RebuildResponse};

pub mod ledger { tonic::include_proto!("ledger"); }

#[derive(Default)]
struct LedgerService;

#[tonic::async_trait]
impl CoreLedgerEngine for LedgerService {
    async fn commit_transaction(
        &self,
        request: Request<CommitTransactionRequest>,
    ) -> Result<Response<CommitTransactionResponse>, Status> {
        let req = request.into_inner();
        Ok(Response::new(CommitTransactionResponse {
            is_success: true,
            execution_code: 0,
            dynamic_version: req.expected_version + 1,
            tracking_error: String::new(),
        }))
    }

    async fn rebuild_projections(
        &self,
        _request: Request<RebuildRequest>,
    ) -> Result<Response<RebuildResponse>, Status> {
        Ok(Response::new(RebuildResponse { complete: true, total_events_reprocessed: 0 }))
    }
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let addr = "0.0.0.0:50051".parse()?;
    Server::builder()
        .add_service(CoreLedgerEngineServer::new(LedgerService::default()))
        .serve(addr)
        .await?;
    Ok(())
}
```

### `apps/api` — FastAPI app assembly (Python)

```python
# src/finops_api/main.py
from fastapi import FastAPI, Depends
from strawberry.fastapi import GraphQLRouter
from .auth import get_tenant_context, TenantContext
from .graphql_schema import schema
from .ws_chat import router as ws_router

app = FastAPI(title="Unified FinOps Engine — Inbound Adapter")

@app.get("/health")
async def health() -> dict:
    return {"status": "ok"}

# GraphQL endpoint (Strawberry) — context injects TenantContext
graphql_app = GraphQLRouter(schema)
app.include_router(graphql_app, prefix="/graphql")
app.include_router(ws_router)  # /ws/chat
```

### `apps/web` — DataTable usage (TypeScript / React)

```tsx
// app/(dashboard)/ledger/page.tsx
import { DataTable } from "@finops/ui"
import { ledgerColumns } from "@/lib/columns"

const rows = [
  { id: "1", postedAt: "2026-01-04", description: "Vendor payout", debits: "1,200.00", credits: "0.00" },
]

export default function LedgerPage() {
  return <DataTable columns={ledgerColumns} data={rows} enableRowSelection stickyHeader />
}
```

---

## Correctness Properties

These universally-quantified statements describe scaffold behaviors to verify in later phases.

### Property 1: JWT boundary (BOLA)
∀ tokens `t`, if `active_tenant_context(t) ∉ tenant_mappings(t)`, then `get_tenant_context(t)` raises 403 and never returns a context.

**Validates: Requirements 5.3, 5.4**

### Property 2: JWT authentication
∀ tokens `t`, if the signature of `t` is invalid, then `get_tenant_context(t)` raises 401 and never reaches mapping resolution.

**Validates: Requirements 5.2, 5.7**

### Property 3: Version monotonicity (stub)
∀ requests `r`, `commit_transaction(r).dynamic_version = r.expected_version + 1`, and the dummy success fields (`is_success = true`, `execution_code = 0`, `tracking_error = ""`) are always set.

**Validates: Requirements 8.4, 8.5**

### Property 4: Determinism
∀ requests `r₁, r₂` with equal fields, `commit_transaction(r₁) = commit_transaction(r₂)`.

**Validates: Requirements 8.7**

### Property 5: Table fidelity
∀ inputs `data`, `DataTable` renders exactly `|data|` body rows and never mutates `data`.

**Validates: Requirements 4.2, 4.4**

### Property 6: Selection bar visibility
∀ render states, the reported selected-row count equals the number of checked rows and the floating action bar is visible ⟺ selected row count > 0.

**Validates: Requirements 4.5, 4.6, 4.7**

### Property 7: WS routing validity
∀ envelopes `e`, `routeChatEnvelope(e)` returns `ack` ⟺ `e.scope ∈ {bridge, dm}` ∧ the scope-required routing key is present.

**Validates: Requirements 7.2, 7.3, 7.4, 7.5, 7.6**

### Property 8: Monetary string passthrough
∀ GraphQL money fields, the stub returns the string verbatim with no float parsing (no IEEE-754 mutation).

**Validates: Requirements 6.5, 6.6**

### Property 9: Workspace resolvability
The Turbo `build` task succeeds only if every workspace's own `build` succeeds (topological dependency `^build`).

**Validates: Requirements 1.3, 1.4**

## Error Handling

### Scenario 1: Invalid / Malformed JWT
**Condition**: Signature verification fails or token cannot be decoded.
**Response**: `get_tenant_context` raises `HTTPException(401, "Invalid token signature")`; GraphQL surfaces an `UNAUTHENTICATED` error.
**Recovery**: Client re-authenticates and retries with a fresh token.

### Scenario 2: Tenant Context Violation (BOLA)
**Condition**: `active_tenant_context` not in the user's `tenant_mappings`.
**Response**: `HTTPException(403, "Security Context Violation")`.
**Recovery**: Client switches to an authorized tenant via the context switcher.

### Scenario 3: gRPC Channel Unavailable
**Condition**: `apps/api` cannot reach `apps/ledger` on `:50051`.
**Response**: FastAPI catches the gRPC `StatusCode.UNAVAILABLE` and returns a `TransactionStatus{success: false, errorDetails}`.
**Recovery**: Retry with backoff; surfaced to the UI as a non-fatal toast.

### Scenario 4: Malformed WebSocket Envelope
**Condition**: JSON missing `scope` or the scope-required routing key.
**Response**: Server replies with an `error` frame `{detail}` and keeps the socket open.
**Recovery**: Client corrects the envelope and resends.

### Scenario 5: Cross-toolchain Build Failure
**Condition**: `cargo build` or `uv sync` fails during `turbo build`.
**Response**: Turbo marks the task failed and halts dependent tasks; non-zero exit.
**Recovery**: Fix the failing project; Turbo's cache re-runs only the affected graph nodes.

## Testing Strategy

### Unit Testing Approach
- **web/ui**: Vitest + React Testing Library for `DataTable` (row count, selection bar, sticky header class) and `DashboardLayout` (sidebar width, slots).
- **api**: pytest for `get_tenant_context` (401/403/success), envelope routing, and GraphQL stub resolvers.
- **ledger**: Rust `#[tokio::test]` for `commit_transaction` version increment and determinism.

### Property-Based Testing Approach
- **api**: Hypothesis — generate arbitrary `tenant_mappings`/`active_tenant_context` pairs to assert the BOLA property (Property 1) and authentication property (Property 2).
- **ledger**: `proptest` — generate arbitrary `expected_version` to assert `dynamic_version = expected_version + 1` (Property 3) and determinism (Property 4).
- **web**: fast-check — generate arbitrary `data` arrays to assert table fidelity (Property 5) and selection-bar visibility (Property 6).

**Property Test Library**: Hypothesis (Python), proptest (Rust), fast-check (TypeScript).

### Integration Testing Approach
- Bring up `api` + `ledger` together; assert the CQRS command path (Flow 1) returns a `TransactionStatus` with `aggregateVersion = expected + 1`.
- WebSocket smoke test: connect to `/ws/chat`, send a `bridge` envelope, assert `ack`.

## Performance Considerations
- Turbo remote/local caching keeps incremental builds fast across the polyglot graph.
- gRPC over HTTP/2 (binary protobuf) is chosen for the internal hot path; GraphQL only at the perimeter.
- Frontend tables use `@tanstack/react-table`'s virtualization-ready model; the scaffold renders modest fixtures but the API supports large datasets via cursor-based infinite scroll (per ui-spec §3).

## Security Considerations
- **Perimeter authorization**: JWT decode + BOLA + RBAC scope checks live in `apps/api` only; the Rust core trusts only validated gRPC calls (defense in depth in later phases).
- **Secrets**: `JWT_SIGNING_SECRET` is read from the environment (Azure Key Vault in production), never hardcoded. The PRD's inline literal secret is a documentation placeholder and MUST NOT be copied into the scaffold.
- **No unauthenticated mutations**: GraphQL mutations require a resolved `TenantContext`. The `/health` endpoint is the only unauthenticated route.
- **Transport**: HTTPS/WSS in production via Azure Front Door; local dev uses plain HTTP/WS and MUST NOT be exposed publicly.

## Dependencies

| Project | Key dependencies |
|---|---|
| Root | `turbo`, npm workspaces |
| `apps/web` | `next@14+`, `react`, `tailwindcss`, `@tanstack/react-table`, Shadcn primitives, `typescript` |
| `packages/ui` | `react`, Shadcn/Radix primitives, `@tanstack/react-table` |
| `packages/config` | `eslint`, `prettier`, `typescript` |
| `apps/api` | `fastapi`, `uvicorn`, `strawberry-graphql`, `pyjwt`, `websockets`, managed by `uv` |
| `apps/ledger` | `tonic`, `prost`, `tokio`, `tonic-build` (build dep), managed by `cargo` |
