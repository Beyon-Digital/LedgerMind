# Adaptive Accounting Workspace Design

## Architecture

```text
Static Vite Web
  ├─ Public prerendered marketing
  ├─ Auth/onboarding routes
  └─ Adaptive accounting shell
       ├─ REST query cache + frozen GraphQL client
       ├─ Responsive surfaces/entity picker
       └─ Copilot SSE client
                    │
Rust Core           │
  ├─ pre-tenant auth/workspace perimeter
  ├─ additive /api/v1 domain resources
  ├─ payment + SMTP adapters
  ├─ copilot durable run state + Redis event stream
  └─ existing routing → command gate → ledger commit
                    │
  Global catalog ── tenant schema ── Redis ── Media vault
```

| Component | Status | Responsibility | Requirements |
|---|---|---|---|
| Vite/React shell (`apps/web`) | Replace | Runtime config, routes, adaptive navigation, themes | R1, R10, R11 |
| Responsive primitives (`apps/web/src/components`) | New | Drawer/dialog and searchable entity selection | R1, R2 |
| Workspace API (`apps/core/src/workspaces`) | New | Pre-tenant provisioning and invitations | R3 |
| Commercial API/domain (`apps/core/src/commercial`) | New | Contacts, items, documents, allocations | R4 |
| Inventory domain (`apps/core/src/inventory`) | New | Exact stock and weighted-average costing | R5 |
| Banking domain (`apps/core/src/banking`) | New | Import, fingerprinting, reconciliation | R6 |
| Integrations (`apps/core/src/integrations`) | New | Provider connections, webhooks, PDF/email delivery | R7 |
| Copilot conversations (`apps/core/src/copilot/conversations`) | New | Models, messages, runs, SSE, approvals | R8, R9 |
| Existing accounting/tax/media/ledger | Extend | Reused posting, rendering, and storage contracts | R4–R9, R12 |

## Visual and responsive design

The interface is left-aligned and ledger-like rather than card-grid-like. A thin
vertical ledger rail connects activity rows and tool steps. Light tokens use
`#F7F9FC/#FFFFFF/#1A1F36/#697386/#E3E8EE/#635BFF`; dark tokens use
`#0B1020/#12182A/#F3F5FA/#A7B0C0/#2A3450/#8B83FF`. Inter carries prose and
JetBrains Mono carries money and identifiers. Status colors are semantic only.

```text
phone                 tablet                    wide desktop
┌──────────────┐       ┌──┬────────────────┐    ┌──────┬──────────┬────────┐
│ top bar      │       │  │ content        │    │ nav  │ content  │copilot │
│ content      │       │r │                │    │      │          │        │
│              │       │a │     ┌──────────┤    │      │          │        │
│              │       │i │     │ overlay  │    │      │          │        │
├──────────────┤       │l │     │ copilot  │    │      │          │        │
│bottom nav    │       └──┴─────┴──────────┘    └──────┴──────────┴────────┘
└──────────────┘
```

The distinctive decision is the ledger rail and amount alignment, not extra
decoration. The self-critique removed generic gradient heroes, repeated rounded
cards, and animated section reveals because they conflict with the flat financial
brief. Motion is limited to user-triggered drawers, panel docking, and status changes.

## Typed interfaces

```ts
type EntityKind =
  | "tenant" | "contact" | "item" | "account" | "tax_code"
  | "invoice" | "bill" | "payment" | "bank_transaction" | "media" | "model";

interface EntityOption {
  id: string;
  label: string;
  description: string | null;
  status: "active" | "inactive";
  metadata: Record<string, string>;
}

interface CursorPage<T> {
  items: T[];
  next_cursor: string | null;
}

interface RuntimeConfig {
  apiBaseUrl: string;
  graphqlUrl: string;
  websocketUrl: string;
  authIssuerUrl: string;
  authClientId: string;
  authAudience: string;
}

type CopilotMode = "ask" | "analyze" | "act";
type CopilotRunStatus =
  | "queued" | "running" | "awaiting_approval" | "completed"
  | "failed" | "cancelled";

interface StartRunRequest {
  message: string;
  mode: CopilotMode;
  model_id: string;
  context_refs: Array<{ kind: EntityKind; id: string }>;
  attachment_ids: string[];
}

interface StartRunResponse { run_id: string; stream_url: string }

interface CopilotEvent {
  sequence: number;
  event:
    | "run.started" | "message.delta" | "tool.started" | "tool.completed"
    | "tool.approval_required" | "message.completed" | "run.completed"
    | "run.failed";
  data: Record<string, unknown>;
}
```

Rust REST DTOs use `Uuid`, typed enums, `Decimal` internally, and `String` money
at the perimeter. List query is `{ q?, status?, cursor?, limit? }` with `limit`
clamped to `1..=100`. Mutations accept `Idempotency-Key` and aggregate-changing
requests carry `expected_version: i32` in `0..=i32::MAX-1`.

### Endpoint ownership

- Pre-tenant: `POST /auth/workspaces`, `GET /auth/workspace-provisioning/:id`,
  `POST /auth/invitations/:token/accept`.
- Selection/search: `GET /api/v1/entity-options/:kind`, `GET /api/v1/search`.
- Domain resources: `/api/v1/preferences`, `/contacts`, `/items`,
  `/sales/invoices`, `/sales/credit-notes`, `/purchases/bills`,
  `/purchases/vendor-credits`, `/payments`, `/payment-links`, `/bank-accounts`,
  `/bank-imports`, `/bank-transactions`, `/reconciliations`,
  `/inventory/movements`, `/inventory/adjustments`, `/inventory/valuation`.
- Integrations: `/api/v1/integrations/:provider/connect`, provider callback,
  `/webhooks/:provider`, document PDF/send endpoints.
- Copilot: model catalog, conversation CRUD, run create/events/cancel, and
  tool-call approve/reject endpoints from the approved plan.

## Data model

### Global catalog additions

- `tenants.status`, `tenants.provisioning_key`, `tenants.failure_code`, unique
  provisioning key and active-status index.
- External-identity-compatible user profile fields while making historical
  password storage optional.
- `workspace_invitations` with token hash, role, scopes, expiry, accepted identity.
- `provider_connections` with tenant/provider/account id, encrypted token blob,
  status, version, timestamps; unique tenant/provider.
- `provider_webhook_events` with provider/event id, tenant, state, payload hash,
  received/processed timestamps; unique provider/event id.

### Tenant additions

- Preferences and numbering sequences.
- Contacts and catalog items.
- Sales/purchase document headers and lines, credits, payments and allocations.
- Bank accounts, imports, mappings, transactions, match/split rows.
- Inventory balances and immutable movements.
- Delivery attempts.
- Copilot conversations, messages, runs, tool calls, and durable event metadata.

Every monetary column is `NUMERIC(28,4)`. Every aggregate has non-negative
integer `version`. Posted rows are append-only or update only lifecycle metadata;
ledger events remain the financial source of truth. Additive migrations do not
modify historical golden fixtures.

## Data flows

### Workspace creation

1. Web posts authenticated defaults plus idempotency key.
2. Core verifies canonical identity without tenant resolution.
3. Catalog stores `PROVISIONING`; provisioner creates and migrates a safe schema.
4. Tenant transaction seeds preferences/accounts.
5. Catalog transaction upserts user/owner assignment and marks `ACTIVE`.
6. Web polls status, refreshes `/auth/tenants`, and enters onboarding checklist.

Failure before step 5 leaves an undiscoverable retryable row. Repeating the same
key resumes; a different payload with the same key returns conflict.

### Financial document post

1. Handler resolves tenant and scope, validates request/version/idempotency.
2. Domain service locks document, related sequence, allocations, and stock rows.
3. Exact tax/totals and stock availability are recomputed from persisted inputs.
4. Service sends a balanced command through `ledger::commit` in the same tenant
   transaction and appends domain projections/movements.
5. Response renders money and UTC timestamps through shared render helpers.

Any validation, concurrency, or persistence failure rolls back document,
inventory, and ledger effects together.

### Copilot run

1. Start endpoint persists user message and queued run, returning `202`.
2. A Tokio task owns provider I/O; no lock guard crosses an await.
3. Ordered deltas enter a per-run Redis Stream and durable milestones enter SQL.
4. Read tools audit and dispatch. Write tools persist `AWAITING_APPROVAL` and stop.
5. Approval/rejection transaction resolves the proposal once and queues resume.
6. SSE resumes after `Last-Event-ID`; terminal state is emitted exactly once.

## Error handling

| Failure | HTTP/state | User treatment | Requirements |
|---|---|---|---|
| Invalid input | 400 `BAD_USER_INPUT`, field | Inline field error | R2–R7 |
| Missing/invalid auth | 401 `UNAUTHENTICATED` | Reauthenticate | R3, R12 |
| Missing scope/tenant | 403 `FORBIDDEN` | Permission panel, retain view | R2–R10 |
| Missing entity | 404 `NOT_FOUND` | Removed/stale selection message | R2, R4 |
| Version/idempotency mismatch | 409 `CONFLICT` | Refresh and preserve draft | R3–R6, R9 |
| Stock/allocation invariant | 409 domain code | Corrective action and exact difference | R4, R5 |
| Provider unavailable | 503 `SERVICE_UNAVAILABLE` | Retry status, no duplicate effect | R7, R8 |
| Run interrupted | durable failed/cancelled | Retry from retained prompt | R8 |

## Security

| Concern | Treatment |
|---|---|
| Authentication | Canonical verifier; workspace creation has pre-tenant authenticated extractor |
| Authorization | Scope gates on every resource and again at tool approval |
| Tenant isolation | Existing safe schema resolver and transaction-local search path |
| SQL/upload input | Bound values, identifier grammar gate, format/size limits |
| Secrets | Provider/OpenRouter/SMTP keys backend-only; tenant tokens envelope-encrypted |
| Webhooks | Signature, raw-body hash, provider-event uniqueness before dispatch |
| Logs | Request/tenant/operation ids; redact token, prompt attachment contents, provider secrets |
| Browser | PKCE/state, no secret runtime config, restrictive CORS |
| Dependencies | Exact versions; security review before adding PDF/import/provider crates |

## Observability and performance

- Structured spans: request id, tenant id, domain aggregate id, idempotency key
  hash, provider, Copilot run/tool id, and result class.
- Counters: provisioning states, post conflicts, import duplicates, webhook
  duplicates/failures, SMTP outcomes, run latency, approval latency, stream reconnects.
- Entity search uses indexed normalized labels and cursor pagination; browser caches
  pages per tenant/kind/query.
- Route-level code splitting keeps marketing, accounting, and Copilot chunks separate.

## Test strategy and traceability

| Requirement | Primary verification |
|---|---|
| R1–R2 | Vitest/RTL properties, Playwright responsive/a11y flows |
| R3 | Rust property + Docker-backed provisioning integration |
| R4–R6 | Rust unit/property tests plus transactional container tests |
| R7 | Fake-adapter unit tests, webhook replay property, vault/SMTP integration |
| R8–R9 | Run-state properties, SSE integration, permission/approval integration |
| R10–R11 | RTL states plus Playwright phone/tablet/desktop journeys |
| R12/N5 | Existing golden/default/container suites unchanged |

Live payment-provider settlement and real outbound email are not exercised in CI;
environment-gated sandbox smoke tests cover them before release.

## Design decisions

| Decision | Rejected alternative | Rationale | Requirements |
|---|---|---|---|
| Vite SPA plus public prerender | Keep Next.js | User-selected simpler static deployment | R1, R11 |
| shadcn/Radix plus Vaul | MUI-only or custom a11y primitives | Source ownership, consistent responsive primitives | R1, R2 |
| Full-page complex editors | Nested giant modals | Preserves URL, draft, and mobile usability | R10 |
| One base currency/warehouse | Multi-currency/multi-warehouse | Exact useful SMB release without hidden valuation complexity | R3–R7 |
| Durable runs + Redis Streams | In-memory websocket-only run | Reconnectability and restart-safe approvals | R8, R9 |
| Proposal-before-write | Autonomous tool mutation | Preserves advisory-only invariant | R9, R12 |
| Tenant-owned provider accounts | Shared platform merchant | Avoids marketplace fund flow and settlement scope | R7 |

## 18 October 2026 — Copilot workspace continuation

The [canonical implementation handoff](../../../docs/engineering/desktop-workspace/handoff.html) contains the current system boundaries, data contracts, rationale (D-01, D-02, D-06), and inspected UI references. It preserves the existing canonical Finance OS runtime and shared web/desktop SPA. Earlier sections remain historical context where the dated continuation replaces a design decision.
