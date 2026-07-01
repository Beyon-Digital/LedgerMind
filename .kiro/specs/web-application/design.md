# Design Document: Web Application — Unified FinOps Engine

## Overview

This document specifies the design for the **Web Application** layer of the Unified FinOps Engine ("LedgerMind") — the fourth production spec. It turns the existing `apps/web` Next.js 14 App Router scaffold from a fixture-driven skeleton into the **real, data-driven product UI** defined by `docs/ui-spec.md`, wired to the real GraphQL surface and WebSocket realtime layer delivered by `api-graphql-and-realtime` (spec 3).

The scaffold already provides the visual foundation this spec builds on, and which it **reuses rather than duplicates**: the `DashboardLayout` shell (fixed 240px `Sidebar`, fixed `TopNav`, fluid `<main>`), the shared `@finops/ui` `DataTable` (`@tanstack/react-table`, sticky header, row-selection column, floating selection indicator), the Stripe-like `Design_Tokens` already encoded in `tailwind.config.ts` (`bg`/`surface`/`ink`/`muted`/`accent`/`border`/`ok`/`danger`/`warn`, Inter + JetBrains Mono, `tabular-nums`), and the `LedgerRow` money-cell convention in `lib/columns.tsx`.

Two cross-cutting invariants drive every decision below, inherited from the prior specs:

1. **Money is an exact decimal string, never a binary float.** Every monetary value the Web_App receives, displays, compares, sums, or submits is a `Monetary_String` (e.g. `"1200.0000"`). It is read from the API as a `String`, carried through the UI as a branded string type, operated on only through the `Decimal_Engine`, and submitted back verbatim. No monetary value is ever passed through a JavaScript `number`.
2. **Identity and scope come from the validated `Auth_Session`, never from a UI control.** The bearer token and `Active_Tenant_Context` are attached to every GraphQL and WebSocket request by the client layer; the client never trusts a server response or a UI field to set tenant identity. Scope-gated UI is a *usability mirror* of server-side authorization, never a replacement for it — the API still independently enforces RBAC and the BOLA boundary.

This spec **consumes** the spec-3 contracts unchanged: the GraphQL operations (`getAccountBalances`, `getTransactionLedger(limit, offset) -> LedgerResult`, `getPrivateDocumentUrl -> SecureUrlResult`; mutations `bookManualJournalEntry -> TransactionStatus`, `overrideAiReconciliation -> ReconciliationStatus`), the `ChatEnvelope` `/ws/chat` protocol (`action`, `scope`, `authentication_token`, `routing`, `payload`), and the JWT shape (`tenant_mappings`, `active_tenant_context`). It does **not** implement any resolver, RBAC server logic, SAS minting, realtime fan-out, login/identity provider, or DM key exchange — those are owned elsewhere or assumed-provided per the requirements' clarifications.

This document provides the **high-level design** (app topology, provider stack, data and realtime flows), the **low-level design** (directory layout, module signatures with pre/postconditions, and pseudocode for the load-bearing algorithms), a **Correctness Properties** section mapping universally-quantified properties to requirements for property-based testing with fast-check, and the Error Handling, Testing Strategy, and Security sections.

---

## High-Level Design

## Architecture

`apps/web` is a Next.js 14 App Router application. In hexagonal terms it is a **driving/inbound adapter for the human user** and a **driven/outbound adapter toward the API**: React views are the inbound surface; the `GraphQL_Client` and `Realtime_Client` are the outbound ports to spec 3. The app introduces no server of its own beyond Next.js route rendering; all authoritative state lives behind the API.

The app is organized around two route groups under `app/`:

- **`(marketing)`** — the public `Marketing_Site` (ui-spec §4). Server-rendered, anonymous, no `Auth_Session`, no API calls.
- **`(dashboard)`** — the authenticated product, framed by the reused `DashboardLayout`. Every dashboard view is a client surface that reads/writes real API data scoped to the `Active_Tenant_Context`.

```mermaid
graph TD
    subgraph Browser["apps/web (Next.js 14 App Router)"]
        subgraph Public["(marketing) route group — anonymous"]
            MKT["Marketing_Site<br/>hero · bento grid · code block"]
        end

        subgraph Providers["Dashboard provider stack (client)"]
            AS["Auth_Session<br/>JWT holder · tenant_mappings"]
            TC["Active_Tenant_Context<br/>+ Context_Switcher"]
            GC["GraphQL_Client (urql)<br/>auth + tenant exchanges"]
            CP["Command_Palette (Cmd/Ctrl+K)"]
            OV["Overlay manager<br/>Slideover · Confirmation_Modal"]
        end

        subgraph Views["(dashboard) views"]
            LV["Ledger_View<br/>infinite scroll"]
            AB["Account_Balances_View"]
            JE["Journal_Entry_Form"]
            RO["Reconciliation_Override_Form"]
            DV["Document_Viewer"]
            BP["Bridge_Panel"]
            DM["Direct_Message panel"]
        end

        DE["Decimal_Engine<br/>(decimal.js wrapper)"]
        RT["Realtime_Client<br/>/ws/chat + WebCrypto AES-256-GCM"]
        SG["Scope gate<br/>Scope_Gated_Action"]
    end

    subgraph API["api-graphql-and-realtime (spec 3, consumed)"]
        GQL["POST /graphql"]
        WS["/ws/chat"]
        BLOB["SAS_URL (Azure Blob)"]
    end

    AS --> TC --> GC
    GC --> GQL
    LV --> GC
    AB --> GC
    JE --> GC
    RO --> GC
    DV --> GC
    DV -. authorizedUrl .-> BLOB
    CP --> OV
    OV --> JE
    OV --> RO
    OV --> DV
    BP --> RT
    DM --> RT
    RT --> WS
    TC --> SG
    AS --> SG
    SG --> JE
    SG --> RO
    LV --> DE
    JE --> DE
    AB --> DE
```

### Provider stack and request lifecycle

The dashboard route group's layout composes a fixed provider stack (top to bottom): `AuthSessionProvider` → `TenantContextProvider` → `GraphQLProvider` (urql) → `CommandPaletteProvider` → `OverlayProvider` → `DashboardLayout`. The order matters: tenant context depends on the decoded session, the GraphQL client depends on both (to attach the bearer and `tenantId`), and the command palette / overlays sit at the top of the view tree so they are reachable from every view (Req 6.6).

A typical read flow:

1. A view issues a typed operation through the `GraphQL_Client`.
2. The client's **auth exchange** attaches `Authorization: Bearer <token>` from the `Auth_Session`; the **tenant exchange** supplies the current `Active_Tenant_Context` as the `tenantId` argument and stamps the request with the current **epoch** (a monotonically increasing counter bumped on every session or context change).
3. On response, the client checks the response epoch against the live epoch; a superseded response is dropped before it can render (Req 1.7, 5.3).
4. A `401`-class result transitions the app to an unauthenticated state (Req 1.3); a `403`-class result surfaces an inline access-denied state while retaining the view (Req 1.4).
5. Monetary fields are deserialized as branded `Monetary_String`s and never parsed to `number` (Req 1.6, 2.1).

### Money handling strategy

A single `Decimal_Engine` module wraps `decimal.js`. It is the *only* place monetary arithmetic and comparison happen. Monetary values are typed throughout as a branded `MonetaryString` (`string & { readonly __brand }`), so the type system rejects accidental `number` coercion at compile time. The `format` path produces display text (grouping separators, fixed 4-dp) and a paired `parse` path recovers the exact original string for submission — the round-trip is the identity on the canonical decimal value (Req 2.4, 8.4). Rendering always uses the scaffold's right-aligned `font-mono tabular-nums` money cell (Req 2.2, 15.2).

### Realtime and encryption strategy

The `Realtime_Client` opens a native `WebSocket` to `/ws/chat` and exchanges `ChatEnvelope`s. The token rides in the envelope's `authentication_token` field (Req 12.1); the client never places a sender identity in the envelope (Req 12.5) — the server derives it from the token. Bridge messages carry `scope="bridge"` and `routing.tenant_id = Active_Tenant_Context`; DM messages carry `scope="dm"`, `routing.recipient_user_id`, and place **only** AES-256-GCM ciphertext in `payload.encrypted_payload`. Encryption uses the browser-native `crypto.subtle` (WebCrypto) with a per-channel symmetric key the app is assumed to already hold (key exchange is out of scope). Plaintext never enters any field that crosses the wire (Req 13.2).

### Scope-gated UI strategy

A small pure `scopeAllows(scopes, requiredScope)` predicate backs a `Scope_Gated_Action` wrapper component. Action controls (Book Journal Entry → `ledger:write`, Override Reconciliation → `invoice:approve`) render enabled iff the `Active_Tenant_Context`'s scopes include the required `Operation_Scope`, and are re-evaluated whenever the context (and therefore its scope set) changes (Req 14.1–14.3). This is defense-in-depth UX only; every gated operation still handles an `Authorization_Error` from the API (Req 14.4).

### Architectural boundaries

| Hexagonal role | Artifact (this spec) | Responsibility |
|---|---|---|
| **Inbound (user) adapter** | `(dashboard)` views, `(marketing)` site | Render real data; capture user intent. |
| **Session/identity** | `Auth_Session`, `Active_Tenant_Context`, `Context_Switcher` | Hold/decode the JWT; own the active tenant + scopes. |
| **Outbound (API) port** | `GraphQL_Client` (urql), `Realtime_Client` (WS) | Attach bearer + tenant; deserialize money as strings; epoch-guard; encrypt DMs. |
| **Domain utility** | `Decimal_Engine`, `scope gate`, `CSV export` | Exact-decimal math; scope predicate; lossless export. |
| **Shared UI (reused)** | `@finops/ui` `DataTable`, `DashboardLayout`, `Design_Tokens` | High-density table, shell, visual system. |

What this spec explicitly does **not** own: API resolvers / RBAC server logic / SAS minting / realtime fan-out (spec 3), ledger domain math (spec 2), DB schema (spec 1), the DSPy copilot UI (spec 5), and login/identity-provider + DM key exchange (assumed-provided).

---

## Components and Interfaces

### Component 1: `lib/money/decimal.ts` — Decimal_Engine

**Purpose**: The sole exact-decimal arithmetic/comparison/formatting utility. Wraps `decimal.js`; no monetary value is ever a `number`.

**Interface**:
```typescript
export type MonetaryString = string & { readonly __brand: "MonetaryString" };

export function isMonetaryString(value: string): value is MonetaryString; // valid decimal
export function asMonetary(value: string): MonetaryString;                 // throws if invalid
export function addMoney(values: readonly MonetaryString[]): MonetaryString;
export function compareMoney(a: MonetaryString, b: MonetaryString): -1 | 0 | 1;
export function equalsMoney(a: MonetaryString, b: MonetaryString): boolean;
export function formatMoney(value: MonetaryString): string;   // grouped, fixed 4-dp display
export function parseDisplay(display: string): MonetaryString; // inverse of formatMoney
```

**Responsibilities**:
- Validate decimal strings; reject non-decimal input without substituting a number (Req 2.5).
- Perform all comparison and summation through `decimal.js`, never JS float arithmetic (Req 2.3, 8.3).
- Guarantee `parseDisplay(formatMoney(v))` preserves `v`'s exact decimal value with no lost fractional digits (Req 2.4, 8.4).
- Never return or accept a `number` for a monetary value (Req 2.1).

### Component 2: `lib/auth/session.ts` — Auth_Session

**Purpose**: Hold the current JWT and expose the decoded `tenant_mappings` and `active_tenant_context`. Building/refreshing the token is out of scope.

**Interface**:
```typescript
export interface TenantMapping { tenantId: string; label: string; scopes: string[]; }
export interface AuthSession {
  token: string;
  tenantMappings: TenantMapping[];
  activeTenantContext: string;       // initial active tenant from the JWT
}
export function decodeSession(token: string): AuthSession;          // parse claims; no signature verify (server's job)
export const AuthSessionProvider: React.FC<{ token: string | null; children: React.ReactNode }>;
export function useAuthSession(): { session: AuthSession | null; isAuthenticated: boolean };
```

**Responsibilities**:
- Decode `tenant_mappings`/`active_tenant_context` from the held token (Req 5.1).
- Expose the bearer token to the `GraphQL_Client` and `Realtime_Client` (Req 1.1, 12.1).
- Drive the unauthenticated state when no token is held or a `401` is received (Req 1.3).
- Never render data attributed to a superseded session (Req 1.7) — superseding the token bumps the request epoch.

### Component 3: `lib/auth/tenant-context.tsx` — Active_Tenant_Context + Context_Switcher

**Purpose**: Own the single active tenant identifier and its resolved scope set, and the request **epoch** that re-scopes all reads.

**Interface**:
```typescript
export interface TenantContextValue {
  activeTenantId: string;
  activeScopes: string[];            // scopes of the active Tenant_Mapping
  epoch: number;                     // bumped on every context (or session) change
  setActiveTenant(tenantId: string): void;
}
export const TenantContextProvider: React.FC<{ children: React.ReactNode }>;
export function useTenantContext(): TenantContextValue;
export const ContextSwitcher: React.FC;   // dropdown rendered top-left of the Sidebar
```

**Responsibilities**:
- Populate the `Context_Switcher` with one entry per `Tenant_Mapping` (Req 5.1).
- On selection, set `activeTenantId` to the chosen mapping's tenant id, resolve `activeScopes` from that mapping, and bump `epoch` (Req 5.2, 5.4).
- Make `activeTenantId` the `tenantId` argument source for every subsequent GraphQL operation and the routing scope for realtime (Req 5.5, 5.6).
- Expose `activeScopes` for `Scope_Gated_Action` re-evaluation (Req 14.3).

### Component 4: `lib/graphql/client.ts` + `operations.ts` + `types.ts` — GraphQL_Client

**Purpose**: The typed urql client and the typed operation surface. Attaches bearer + tenant, epoch-guards responses, and types money as `Monetary_String`.

**Interface**:
```typescript
export function createGraphQLClient(deps: {
  getToken(): string | null;
  getTenantId(): string;
  getEpoch(): number;
  onAuthError(): void;          // 401 → unauthenticated state
}): Client;

// Typed operations — every monetary field typed MonetaryString
export function getAccountBalances(client, vars): Promise<Result<AccountBalance[]>>;
export function getTransactionLedger(client, vars: { limit: number; offset: number }): Promise<Result<LedgerResult>>;
export function getPrivateDocumentUrl(client, vars: { documentId: string }): Promise<Result<SecureUrlResult>>;
export function bookManualJournalEntry(client, vars: { input: JournalEntryInput }): Promise<Result<TransactionStatus>>;
export function overrideAiReconciliation(client, vars: ReconciliationOverrideInput): Promise<Result<ReconciliationStatus>>;
```

**Responsibilities**:
- Attach `Authorization: Bearer <token>` to every request via an auth exchange (Req 1.1).
- Inject the `Active_Tenant_Context` as `tenantId` on every operation that accepts it (Req 1.2, 5.5).
- Stamp each request with the current epoch and discard a response whose epoch ≠ the live epoch (Req 1.7, 5.3).
- Classify a `401`-class result as `Authentication_Error` → unauthenticated state (Req 1.3) and a `403`-class result as `Authorization_Error` → inline access-denied while retaining the view (Req 1.4).
- Deserialize every monetary field as a `Monetary_String`, never a number (Req 1.5, 1.6).

### Component 5: `app/(dashboard)/ledger` — Ledger_View

**Purpose**: Render the raw transaction ledger with cursor/offset infinite scroll over `getTransactionLedger`.

**Interface**:
```typescript
interface LedgerPagingState {
  entries: LedgerEntry[];     // accumulated
  totalCount: number | null;
  inFlight: boolean;
  error: boolean;
}
function nextOffset(state: LedgerPagingState): number;     // = state.entries.length
function shouldFetch(state: LedgerPagingState): boolean;    // not inFlight, not errored, more remain
```

**Responsibilities**:
- First load: `offset = 0`, fixed positive `limit`, render `entries` in the reused `DataTable` (Req 3.1).
- On reaching the end with more remaining: request `offset = entries.length`, append results (Req 3.2).
- Show an end-of-list loading indicator while in flight; never duplicate an in-flight page (Req 3.3).
- Stop fetching when `entries.length === totalCount` (Req 3.4).
- Render `debits`/`credits` as right-aligned `tabular-nums` `Monetary_String`s and keep headers sticky (Req 3.5, 3.6).
- On a page error, show an end-of-list retry affordance while keeping loaded rows (Req 3.7).

### Component 6: `app/(dashboard)/accounts` — Account_Balances_View

**Purpose**: Render chart-of-accounts balances from `getAccountBalances`.

**Responsibilities**:
- Request balances for the `Active_Tenant_Context` and render `accountNumber`/`accountName`/`balance` (Req 4.1, 4.2), `balance` right-aligned `tabular-nums`.
- Empty list → empty-state, not an error (Req 4.3).
- Omit any account missing `accountNumber`/`accountName`/`balance` rather than rendering placeholders (Req 4.4).
- Request error → error state with retry; never render partial/stale balances as current (Req 4.5).

### Component 7: `components/command-palette.tsx` — Command_Palette

**Purpose**: The `Cmd/Ctrl+K` global search/command surface.

**Interface**:
```typescript
export const CommandPaletteProvider: React.FC<{ children: React.ReactNode }>;
export function useCommandPalette(): { open(): void; close(): void; isOpen: boolean };
type CommandResult =
  | { kind: "transaction"; id: string; label: string }
  | { kind: "navigate"; href: string; label: string }
  | { kind: "initiate-journal-entry"; label: string };
```

**Responsibilities**:
- Open on `Cmd+K`/`Ctrl+K` with focus on the search field (Req 6.1).
- Present transaction-search results, jump-to-settings navigation, and an initiate-journal-entry command for a typed query (Req 6.2).
- Initiate-journal-entry opens the `Journal_Entry_Form` in a `Slideover` (Req 6.3).
- Keyboard activation performs the action with no mouse (Req 6.4); `Escape` closes and restores focus (Req 6.5).
- Reachable from every authenticated view, including over an open `Slideover`/`Confirmation_Modal` (Req 6.6).

### Component 8: `components/slideover.tsx` + `confirmation-modal.tsx` — Overlay manager

**Purpose**: Enforce the ui-spec interaction contract: Slideovers for complex entry/viewing, center modals strictly for destructive confirmation.

**Interface**:
```typescript
export const OverlayProvider: React.FC<{ children: React.ReactNode }>;
export function useOverlays(): {
  openSlideover(node: React.ReactNode, opener?: HTMLElement): void;
  closeSlideover(): void;
  confirmDestructive(opts: { title: string; body: string; confirmLabel: string }): Promise<boolean>;
};
```

**Responsibilities**:
- Present complex data-entry/document-viewing tasks in a `Slideover` (Req 7.1).
- Present destructive confirmations only in a center `Confirmation_Modal`; never use a center modal for complex entry (Req 7.2, 7.3).
- A destructive action inside a Slideover keeps the Slideover open and launches a separate `Confirmation_Modal` (Req 7.4).
- On dismiss, close the Slideover and return focus to the opener control (Req 7.5).

### Component 9: `components/journal-entry-form.tsx` — Journal_Entry_Form

**Purpose**: Compose and submit a balanced `bookManualJournalEntry`.

**Responsibilities**:
- Present `description`, `valueDate`, and ≥1 lines each with `accountNumber`, `debitAmount`, `creditAmount` as `Monetary_String`s (Req 8.1).
- Keep submit disabled while debit total ≠ credit total; show debit total, credit total, and difference, all computed via the `Decimal_Engine` (Req 8.2, 8.3).
- On balanced submit, call `bookManualJournalEntry` transmitting each amount as its exact `Monetary_String`, never via float (Req 8.4).
- Success (`success=true`) → show confirmation incl. `aggregateVersion` and close (Req 8.5); failure (`success=false`) → show `errorDetails`, retain entered values (Req 8.6).
- Gate the booking action behind `ledger:write` as a `Scope_Gated_Action` (Req 8.7).

### Component 10: `components/reconciliation-override-form.tsx` — Reconciliation_Override_Form

**Responsibilities**:
- Present `bankTransactionId`, `matchedSystemEntityId`, `overrideReason` (Req 9.1); keep submit disabled while `overrideReason` is empty (Req 9.2).
- On valid submit, call `overrideAiReconciliation` with the three fields (Req 9.3).
- Success → confirmation incl. `reconciledAt` (Req 9.4); failure → override-failed message, retain values (Req 9.5).
- Gate the override action behind `invoice:approve` as a `Scope_Gated_Action` (Req 9.6).

### Component 11: `components/selection-bar.tsx` + `lib/csv/export.ts` — Selection_Bar + Row_Actions

**Purpose**: Inline row actions and the bottom-center bulk action bar over the reused `DataTable`.

**Interface**:
```typescript
export function selectionBarVisible(selectedCount: number): boolean;   // count > 0
export function toCsv<T>(rows: T[], columns: CsvColumn<T>[]): string;   // money columns verbatim
```

**Responsibilities**:
- Reveal `Row_Actions` (Edit/Approve/Reject) on row hover, far right (Req 10.1).
- Show the `Selection_Bar` (count + Approve All + Export CSV) iff ≥1 row selected; hide at zero (Req 10.2, 10.3).
- Export CSV preserving each monetary column as its exact `Monetary_String` (Req 10.4).
- Infinite scroll for the raw `Ledger_View`; strict pagination for audited/historical report views (Req 10.5).
- Edit from `Row_Actions` opens the edit form in a `Slideover` (Req 10.6).

### Component 12: `components/document-viewer.tsx` — Document_Viewer

**Responsibilities**:
- Obtain a `SAS_URL` via `getPrivateDocumentUrl` for the document + `Active_Tenant_Context` and open it in a `Slideover` (Req 11.1).
- Use the returned `authorizedUrl` to load and retain `expiresAt` (Req 11.2).
- When `now ≥ expiresAt`, treat the SAS_URL as expired and request a fresh one before re-loading (Req 11.3).
- `Authorization_Error` → access-denied, do not load (Req 11.4).
- Load only through a `getPrivateDocumentUrl`-issued SAS_URL; never construct a direct blob URL (Req 11.5).

### Component 13: `lib/realtime/client.ts` + `envelope.ts` + `crypto.ts` — Realtime_Client

**Purpose**: The `/ws/chat` connection, `ChatEnvelope` send/receive, reconnect, and WebCrypto AES-256-GCM for DMs.

**Interface**:
```typescript
export interface ChatEnvelope {
  action: string;
  scope: "bridge" | "dm";
  authentication_token: string;
  routing: { tenant_id?: string; recipient_user_id?: string };
  payload: Record<string, unknown>; // bridge: { message_body, ... }; dm: { encrypted_payload }
}
export function buildBridgeEnvelope(token: string, tenantId: string, body: BridgeBody): ChatEnvelope;
export function buildDmEnvelope(token: string, recipientUserId: string, ciphertext: string): ChatEnvelope;
export function encryptDm(key: CryptoKey, plaintext: string): Promise<string>;  // AES-256-GCM → base64
export function decryptDm(key: CryptoKey, ciphertext: string): Promise<string>; // throws on failure
export class RealtimeClient {
  connect(): void; close(): void;
  sendBridge(body: BridgeBody): void;
  sendDm(recipientUserId: string, plaintext: string, key: CryptoKey): Promise<void>;
  onMessage(cb: (env: ChatEnvelope) => void): void;
  onStatus(cb: (s: "connected" | "reconnecting" | "closed") => void): void;
}
```

**Responsibilities**:
- Connect to `/ws/chat`, attaching the token in `authentication_token` (Req 12.1).
- Bridge send: `scope="bridge"`, `routing.tenant_id = Active_Tenant_Context`, body in `payload`; never include a client sender identity (Req 12.2, 12.5).
- Render fanned-out bridge messages for the active context in the `Bridge_Panel` (Req 12.3).
- On drop while open, attempt reconnect and show a reconnecting indicator until re-established (Req 12.4); re-scope subscriptions on a context switch (Req 5.6).
- DM send: encrypt plaintext with the channel AES-256 key, place only ciphertext in `payload.encrypted_payload`, `scope="dm"`, `routing.recipient_user_id` set; never transmit plaintext in any field (Req 13.1, 13.2, 13.3).
- DM receive: decrypt with the channel key and render plaintext; on decryption failure show an undecryptable-message indicator and render no partial/arbitrary plaintext (Req 13.4, 13.5).

### Component 14: `lib/scopes/gate.ts` + `components/scope-gated-action.tsx` — Scope gate

**Interface**:
```typescript
export function scopeAllows(scopes: readonly string[], required: string): boolean;
export const ScopeGatedAction: React.FC<{ required: string; mode?: "disable" | "hide"; children: React.ReactNode }>;
```

**Responsibilities**:
- Render an action enabled iff `required ∈ activeScopes`, disabled/hidden otherwise (Req 14.1, 14.2).
- Re-evaluate when the active context's scope set changes (Req 14.3).
- Remain a usability mirror — never the sole guard; the API still handles `Authorization_Error` (Req 14.4).

### Component 15: `app/(marketing)` — Marketing_Site

**Responsibilities**:
- High-contrast hero: dark-mode header → mesh-gradient background, large track-tight type (Req 16.1).
- Interactive bento grid (OCR, AI routing, Chat Bridge) using CSS animations (Req 16.2).
- Dark-mode GraphQL code-snippet block (Req 16.3).
- A public route accessible to anonymous users with no `Auth_Session` (Req 16.4).

### Reused, unchanged components

| Component | Source | Reused for |
|---|---|---|
| `DashboardLayout`, `Sidebar`, `TopNav` | `apps/web/components` | The shell; `Sidebar` gains the `Context_Switcher` slot |
| `DataTable` | `@finops/ui` | Ledger, balances, report tables (sticky header, selection) |
| `Design_Tokens` | `apps/web/tailwind.config.ts` | All color/type/border styling (Req 15.1–15.4) |
| Money-cell convention | `apps/web/lib/columns.tsx` | Right-aligned `tabular-nums` money rendering |

---

## Data Models

All monetary fields are `Monetary_String` (branded `string`), mirroring the spec-3 `String` money convention. The GraphQL shapes consumed are exactly those in spec 3 (`AccountBalance`, `LedgerEntry`, `LedgerResult`, `SecureUrlResult`, `TransactionStatus`, `ReconciliationStatus`, `JournalLineInput`, `JournalEntryInput`, `ReconciliationOverrideInput`).

### Client-side view/value models

```typescript
type MonetaryString = string & { readonly __brand: "MonetaryString" };

interface AccountBalance { accountId: string; accountNumber: string; accountName: string; balance: MonetaryString; }
interface LedgerEntry   { id: string; postedAt: string; description: string; debits: MonetaryString; credits: MonetaryString; }
interface LedgerResult  { totalCount: number; entries: LedgerEntry[]; }
interface SecureUrlResult { documentId: string; authorizedUrl: string; expiresAt: string; } // ISO-8601

interface JournalLineInput { accountNumber: string; debitAmount: MonetaryString; creditAmount: MonetaryString; }
interface JournalEntryInput { description: string; valueDate: string; lines: JournalLineInput[]; }
interface ReconciliationOverrideInput { bankTransactionId: string; matchedSystemEntityId: string; overrideReason: string; }

interface TransactionStatus    { success: boolean; aggregateVersion: number; errorDetails: string | null; }
interface ReconciliationStatus { success: boolean; reconciledAt: string; }
```

### Session / context models

```typescript
interface TenantMapping { tenantId: string; label: string; scopes: string[]; }   // one Context_Switcher entry
interface AuthSession   { token: string; tenantMappings: TenantMapping[]; activeTenantContext: string; }
interface TenantContextValue { activeTenantId: string; activeScopes: string[]; epoch: number; setActiveTenant(id: string): void; }
```

### Realtime envelope (consumed contract)

```typescript
interface ChatEnvelope {
  action: string;
  scope: "bridge" | "dm";
  authentication_token: string;                 // bearer; server derives identity (Req 12.5)
  routing: { tenant_id?: string; recipient_user_id?: string };
  payload:
    | { message_body: string; associated_entity_type?: string; associated_entity_id?: string } // bridge
    | { encrypted_payload: string };                                                            // dm — ciphertext only
}
```

The required `Operation_Scope` map for `Scope_Gated_Action`s:

| Action | Required `Operation_Scope` |
|---|---|
| Book manual journal entry | `ledger:write` |
| Override AI reconciliation | `invoice:approve` |

---

## Low-Level Design

### Directory Layout

```
apps/web/
├── app/
│   ├── layout.tsx                       # existing root layout (fonts, globals)
│   ├── (marketing)/
│   │   ├── layout.tsx                   # public shell (no providers, no auth)
│   │   └── page.tsx                     # Marketing_Site (hero, bento grid, code block)
│   └── (dashboard)/
│       ├── layout.tsx                   # provider stack + DashboardLayout (existing, extended)
│       ├── providers.tsx                # AuthSession → TenantContext → GraphQL → CommandPalette → Overlay
│       ├── ledger/page.tsx              # Ledger_View (infinite scroll)
│       ├── accounts/page.tsx            # Account_Balances_View
│       ├── reconciliation/page.tsx      # reconciliation list + Reconciliation_Override_Form launcher
│       ├── documents/page.tsx           # Document_Viewer launcher
│       └── messages/page.tsx            # Bridge_Panel + Direct_Message panel
├── components/
│   ├── dashboard-layout.tsx             # existing (reused)
│   ├── sidebar.tsx                      # existing; Context_Switcher mounted top-left
│   ├── top-nav.tsx                      # existing
│   ├── context-switcher.tsx             # NEW
│   ├── command-palette.tsx              # NEW
│   ├── slideover.tsx                    # NEW
│   ├── confirmation-modal.tsx           # NEW
│   ├── scope-gated-action.tsx           # NEW
│   ├── money-cell.tsx                   # NEW (extracted from lib/columns.tsx convention)
│   ├── journal-entry-form.tsx           # NEW
│   ├── reconciliation-override-form.tsx # NEW
│   ├── selection-bar.tsx                # NEW
│   ├── document-viewer.tsx              # NEW
│   ├── bridge-panel.tsx                 # NEW
│   └── dm-panel.tsx                     # NEW
├── lib/
│   ├── money/decimal.ts                 # Decimal_Engine
│   ├── auth/session.ts                  # Auth_Session
│   ├── auth/tenant-context.tsx          # Active_Tenant_Context + Context_Switcher state
│   ├── graphql/client.ts                # urql client (auth + tenant + epoch exchanges)
│   ├── graphql/operations.ts            # typed operations
│   ├── graphql/types.ts                 # MonetaryString + GraphQL types
│   ├── ledger/paging.ts                 # nextOffset / shouldFetch pure helpers
│   ├── scopes/gate.ts                   # scopeAllows
│   ├── realtime/client.ts               # RealtimeClient
│   ├── realtime/envelope.ts             # envelope builders
│   ├── realtime/crypto.ts               # AES-256-GCM via WebCrypto
│   └── csv/export.ts                    # toCsv (money verbatim)
└── columns/ledger-columns.tsx           # column defs (money cells) for the DataTable
```

This spec **adds no migration and no backend code**; it extends `apps/web` only and reuses `@finops/ui`.

### Function: `addMoney` / `equalsMoney` (lib/money/decimal.ts)

```typescript
function addMoney(values: readonly MonetaryString[]): MonetaryString
function equalsMoney(a: MonetaryString, b: MonetaryString): boolean
```

**Preconditions:** every argument is a valid `MonetaryString`.

**Postconditions:**
- The sum/comparison is computed with `decimal.js`; no intermediate is a JS `number` (Req 2.3, 8.3).
- `addMoney` returns a `MonetaryString` whose value equals the exact decimal sum (Req 8.3).
- `equalsMoney(a,b)` is true iff `a` and `b` denote the same exact decimal, independent of formatting (Req 2.4).

### Function: `parseDisplay` / `formatMoney` round-trip (lib/money/decimal.ts)

**Postconditions:**
- For any valid `MonetaryString` `v`, `parseDisplay(formatMoney(v))` denotes the same exact decimal as `v` with all fractional digits preserved (Req 2.4, 8.4).
- For an invalid input, `asMonetary`/`isMonetaryString` reject it so the caller can render a non-blocking error marker; no numeric approximation is produced (Req 2.5).

### Function: GraphQL request decoration + epoch guard (lib/graphql/client.ts)

```typescript
// auth exchange + tenant exchange + epoch guard
```

**Postconditions:**
- Every outbound operation carries `Authorization: Bearer getToken()` (Req 1.1) and, when the operation accepts `tenantId`, the value `getTenantId()` (Req 1.2, 5.5).
- Each request records `e = getEpoch()`; a response is delivered to the view iff `e === getEpoch()` at receipt — otherwise it is dropped (Req 1.7, 5.3).
- A `401` invokes `onAuthError()` (unauthenticated state, Req 1.3); a `403` resolves to an `Authorization_Error` result the view renders inline without unmounting (Req 1.4).
- Monetary fields are decoded as `MonetaryString`; the codec never calls `Number()`/`parseFloat` on them (Req 1.5, 1.6).

### Algorithm: Ledger infinite scroll (lib/ledger/paging.ts + Ledger_View)

```pascal
ALGORITHM onReachEnd(state)
INPUT:  state : LedgerPagingState
OUTPUT: maybe a fetch

BEGIN
  IF state.inFlight OR state.error THEN RETURN            // no duplicate in-flight (Req 3.3); retry is explicit (Req 3.7)
  IF state.totalCount ≠ NULL AND len(state.entries) >= state.totalCount THEN
     RETURN                                               // all loaded — stop (Req 3.4)
  offset ← len(state.entries)                             // offset = already-loaded count (Req 3.2)
  state.inFlight ← true
  result ← getTransactionLedger({ limit: PAGE, offset })  // bearer + tenantId attached by client
  IF result is error THEN
     state.error ← true                                  // end-of-list retry; keep loaded rows (Req 3.7)
  ELSE
     state.entries ← state.entries ++ result.entries      // append (Req 3.2)
     state.totalCount ← result.totalCount
  state.inFlight ← false
END
```

**Postconditions:** first load uses `offset=0` (Req 3.1); each subsequent fetch uses `offset = |entries|` (Req 3.2); at most one page is in flight (Req 3.3); fetching ceases at `totalCount` (Req 3.4).

### Algorithm: Journal-entry balance gate (components/journal-entry-form.tsx)

```pascal
ALGORITHM canSubmit(lines)
BEGIN
  debitTotal  ← addMoney([ line.debitAmount  | line ∈ lines ])    // Decimal_Engine (Req 8.3)
  creditTotal ← addMoney([ line.creditAmount | line ∈ lines ])
  difference  ← subtractMoney(debitTotal, creditTotal)
  display(debitTotal, creditTotal, difference)                    // Req 8.2
  RETURN equalsMoney(debitTotal, creditTotal)                     // submit enabled iff balanced (Req 8.2)
END
```

On a balanced submit, each `debitAmount`/`creditAmount` is forwarded as its exact `MonetaryString` inside `JournalEntryInput` — never parsed to a float (Req 8.4).

### Algorithm: DM encrypt-before-send (lib/realtime/crypto.ts + client.ts)

```pascal
ALGORITHM sendDm(recipient, plaintext, key)
BEGIN
  iv         ← randomBytes(12)
  ciphertext ← AES_256_GCM_encrypt(key, iv, plaintext)            // WebCrypto subtle.encrypt
  packed     ← base64(iv ++ ciphertext)
  env        ← buildDmEnvelope(token, recipient, packed)          // scope="dm", routing.recipient_user_id
  ASSERT plaintext ∉ serialize(env)                               // only ciphertext crosses the wire (Req 13.2)
  socket.send(serialize(env))
END

ALGORITHM onDm(env, key)
BEGIN
  TRY
    plaintext ← AES_256_GCM_decrypt(key, unpack(env.payload.encrypted_payload))
    render(plaintext)                                             // Req 13.4
  CATCH
    renderUndecryptableIndicator()                                // Req 13.5 — no partial/arbitrary plaintext
END
```

### Algorithm: SAS expiry handling (components/document-viewer.tsx)

```pascal
ALGORITHM openDocument(documentId)
BEGIN
  IF cached[documentId] = NULL OR now() >= cached[documentId].expiresAt THEN   // Req 11.3
     result ← getPrivateDocumentUrl({ documentId })                           // tenant-scoped (Req 11.1)
     IF result is Authorization_Error THEN
        showAccessDenied(); RETURN                                            // Req 11.4 — do not load
     cached[documentId] ← result                                             // retain expiresAt (Req 11.2)
  loadInSlideover(cached[documentId].authorizedUrl)                          // only via SAS_URL (Req 11.5)
END
```

---

## Correctness Properties

*A property is a characteristic that should hold across all valid executions of the system — a formal, machine-verifiable statement about behavior.* The properties below are the consolidated, non-redundant universals derived from the requirements' testable acceptance criteria. Criteria classified `EXAMPLE`/`INTEGRATION`/`SMOKE` are covered by the Testing Strategy section rather than by a property.

### Property 1: Every GraphQL operation carries the active bearer and tenant
*For any* `Auth_Session` token and `Active_Tenant_Context`, every operation issued by the `GraphQL_Client` carries `Authorization: Bearer <token>` and, when the operation accepts a `tenantId`, supplies exactly the active tenant identifier.

**Validates: Requirements 1.1, 1.2, 5.5**

### Property 2: Monetary values are never coerced to a number and round-trip exactly
*For any* valid `Monetary_String` received or entered, the value is held as a string (never a JS `number`), and `parseDisplay(formatMoney(v))` denotes the same exact decimal as `v` with no lost fractional digits.

**Validates: Requirements 1.6, 2.1, 2.4, 8.4**

### Property 3: Monetary comparison and summation are exact-decimal
*For any* finite set of `Monetary_String`s, the `Decimal_Engine` sum and comparison equal the exact decimal result and never differ from it due to binary floating-point arithmetic.

**Validates: Requirements 2.3, 8.3**

### Property 4: Invalid monetary input yields an error marker, never an approximation
*For any* string that is not a valid decimal, the Web_App produces a non-blocking error indicator for that value and substitutes no numeric approximation.

**Validates: Requirements 2.5**

### Property 5: Ledger pagination is offset-correct, duplicate-free, and bounded
*For any* sequence of scroll-end events and page responses, each fetch uses `offset = |loaded entries|`, no fetch is issued while one is in flight, and no fetch is issued once `|loaded entries| = totalCount`.

**Validates: Requirements 3.1, 3.2, 3.3, 3.4**

### Property 6: Account balances omit incomplete accounts
*For any* list returned by `getAccountBalances`, the rendered set is exactly those accounts having all of `accountNumber`, `accountName`, and `balance`; an account missing any field is omitted rather than rendered with placeholders.

**Validates: Requirements 4.4**

### Property 7: Superseded session/context responses are never rendered
*For any* interleaving of in-flight requests with a session change or context switch, a response whose request epoch differs from the live epoch is discarded and never rendered as current.

**Validates: Requirements 1.7, 5.3**

### Property 8: A context switch re-scopes tenant and actions
*For any* selected `Tenant_Mapping`, after the switch the `Active_Tenant_Context` equals that mapping's tenant id, subsequent operations carry it as `tenantId`, and every `Scope_Gated_Action` is re-evaluated against that mapping's scopes.

**Validates: Requirements 5.2, 5.4, 5.5, 14.3**

### Property 9: Scope-gated actions are enabled iff the scope is present
*For any* `Active_Tenant_Context` scope set and any action with a required `Operation_Scope`, the action is enabled iff the required scope is in the set, and disabled or hidden otherwise.

**Validates: Requirements 8.7, 9.6, 14.1, 14.2**

### Property 10: The journal-entry submit gate equals exact-decimal balance
*For any* set of journal lines, the `Journal_Entry_Form` submit control is enabled iff the `Decimal_Engine` debit total equals the credit total.

**Validates: Requirements 8.2, 8.3**

### Property 11: The override submit gate equals reason-non-empty
*For any* `overrideReason` value, the `Reconciliation_Override_Form` submit control is enabled iff the reason is non-empty.

**Validates: Requirements 9.2**

### Property 12: Selection bar visibility and lossless CSV export
*For any* row-selection state, the `Selection_Bar` reports the selected count and is visible iff the count is greater than zero; and *for any* set of selected rows exported to CSV, every monetary column retains its exact `Monetary_String`.

**Validates: Requirements 10.2, 10.3, 10.4**

### Property 13: An expired SAS_URL forces a fresh fetch before loading
*For any* cached `SAS_URL` whose `expiresAt` is at or before the current time, the `Document_Viewer` requests a fresh `SAS_URL` via `getPrivateDocumentUrl` before attempting to load the document.

**Validates: Requirements 11.3**

### Property 14: Direct messages transmit only ciphertext and round-trip; failures are flagged
*For any* plaintext encrypted with a channel AES-256 key, the transmitted envelope contains no occurrence of the plaintext (only ciphertext), `decryptDm(key, encryptDm(key, m)) = m`, and a ciphertext that fails to decrypt yields an undecryptable indicator with no partial or arbitrary plaintext rendered.

**Validates: Requirements 13.1, 13.2, 13.4, 13.5**

### Property 15: Realtime envelopes carry correct scope/routing and no client sender identity
*For any* bridge or DM send, the envelope sets `scope` to `"bridge"`/`"dm"` respectively, sets `routing.tenant_id` to the `Active_Tenant_Context` (bridge) or `routing.recipient_user_id` to the recipient (DM), places only ciphertext in `payload.encrypted_payload` for a DM, and includes no client-supplied sender identity.

**Validates: Requirements 12.2, 12.5, 13.1, 13.3**

---

## Error Handling

### Scenario 1: Authentication error (401)
**Condition**: The `GraphQL_Client` receives a `401`-class result (missing/expired/invalid token).
**Response**: The app transitions to an unauthenticated state prompting re-authentication; in-flight requests for the old token are dropped by the epoch guard (Req 1.3, 1.7).
**Recovery**: The external mechanism supplies a fresh token; the session is re-decoded and the epoch bumps.

### Scenario 2: Authorization error (403)
**Condition**: A `403`-class `Authorization_Error` (BOLA/RBAC denial) for an attempted operation.
**Response**: An inline access-denied message for that operation; the current view is retained without crashing (Req 1.4, 14.4).
**Recovery**: Switching to a context with the required scope, or a user with the privilege, re-issues the operation.

### Scenario 3: Ledger page fetch error
**Condition**: A `getTransactionLedger` page request errors.
**Response**: An end-of-list retry affordance; already-loaded rows are retained; no duplicate page is auto-issued (Req 3.7).
**Recovery**: The user activates retry, clearing the error flag and re-issuing the same offset.

### Scenario 4: Account balances fetch error
**Condition**: `getAccountBalances` errors.
**Response**: An error state with a retry affordance; no partial/stale balances are shown as current (Req 4.5).

### Scenario 5: Invalid monetary value from the API
**Condition**: A monetary field is not a valid decimal string.
**Response**: A non-blocking per-value error indicator; no numeric approximation is substituted (Req 2.5).

### Scenario 6: WebSocket disconnect
**Condition**: The `/ws/chat` connection drops while the `Bridge_Panel` is open.
**Response**: The `Realtime_Client` attempts reconnect and shows a reconnecting indicator until re-established (Req 12.4).
**Recovery**: On reconnect, subscriptions are re-scoped to the `Active_Tenant_Context` (Req 5.6).

### Scenario 7: DM decryption failure
**Condition**: A received DM ciphertext fails AES-256-GCM decryption (wrong key / tampering).
**Response**: An undecryptable-message indicator for that message; no partial or arbitrary plaintext is rendered (Req 13.5).

### Scenario 8: Expired SAS_URL
**Condition**: A cached `SAS_URL`'s `expiresAt` has passed when the user re-opens a document.
**Response**: A fresh `SAS_URL` is fetched before any load attempt; an `Authorization_Error` on refetch yields access-denied (Req 11.3, 11.4).

### Scenario 9: Mutation returns success=false
**Condition**: `bookManualJournalEntry`/`overrideAiReconciliation` returns `success=false`.
**Response**: The form shows `errorDetails` / an override-failed message and retains the user's entered values (Req 8.6, 9.5).

---

## Testing Strategy

Property-based testing **is** appropriate here: auth/tenant attachment, exact-decimal money and round-trips, pagination offset/duplicate/bound invariants, scope gating, balance/reason submit gates, selection/CSV fidelity, SAS expiry, and DM ciphertext-only round-trips all express universal "for all inputs" claims over large input spaces. The DOM-light logic (decimal engine, paging helpers, scope predicate, envelope builders, crypto) is pure or near-pure and cheap to run for 100+ iterations.

### Property-Based Testing Approach
- **Library**: fast-check (TypeScript), consistent with the existing `apps/web`/`@finops/ui` suites (Vitest + jsdom + `@testing-library/react`).
- **Minimum 100 iterations** per property test.
- **Tag format** on each test: `# Feature: web-application, Property {number}: {property_text}`.
- **Each correctness property maps to a single property-based test**, placed close to the implementation it validates.
- **Pure / fast properties (no DOM, no network)**: Properties 2, 3, 4, 5, 14, 15 — generate randomized decimal strings across the `NUMERIC(28,4)` domain (both signs, extreme magnitudes), pagination event sequences, plaintext/ciphertext pairs, and envelope inputs; the WebSocket and `crypto.subtle` are exercised directly (WebCrypto in jsdom or a Node polyfill) or via a spy.
- **Component properties (jsdom)**: Properties 1, 6, 7, 8, 9, 10, 11, 12, 13 — render the relevant component/provider with a mocked urql client and a spied request layer; assert request decoration, epoch discard, scope gating, submit-gate state, selection-bar visibility, omission of incomplete rows, and SAS refetch.

### Unit / Example Testing Approach
- **EXAMPLE — auth states**: a held token yields the authenticated dashboard; a `401` transitions to the unauthenticated state (Req 1.3); a `403` shows inline access-denied while retaining the view (Req 1.4).
- **EXAMPLE — Command_Palette**: `Cmd/Ctrl+K` opens with input focus (6.1); typed query yields transaction/navigate/initiate-journal-entry results (6.2); initiate opens the `Journal_Entry_Form` Slideover (6.3); `Escape` closes and restores focus (6.5); reachable over an open Slideover/modal (6.6).
- **EXAMPLE — overlays**: complex entry uses a `Slideover`; destructive confirmation uses a center `Confirmation_Modal`; a Slideover delete launches a separate modal (7.1–7.5).
- **EXAMPLE — mutation outcomes**: `success=true` shows `aggregateVersion`/`reconciledAt` and closes; `success=false` retains values (8.5, 8.6, 9.4, 9.5).
- **EXAMPLE — visual fidelity**: tokens, Inter/mono + `tabular-nums`, fixed 240px sidebar + fluid main with client-side navigation, semantic-color restriction (15.1–15.4).
- **EXAMPLE — Marketing_Site**: hero/bento/code-block render and the route is anonymous with no provider stack (16.1–16.4).

### Integration / Smoke Testing Approach
- **SMOKE**: the dashboard provider stack mounts (AuthSession → TenantContext → GraphQL → CommandPalette → Overlay) and the reused `DashboardLayout`/`DataTable` render.
- **INTEGRATION**: `Ledger_View` loads page 0 then a second page on scroll-end against a mocked `getTransactionLedger`, appending rows and stopping at `totalCount` (3.1–3.4); `Journal_Entry_Form` submit → `bookManualJournalEntry` with exact string amounts and a success close (8.4, 8.5); `Document_Viewer` open → `getPrivateDocumentUrl` → Slideover load, with an expired-cache refetch (11.1–11.3); `Bridge_Panel` send/receive round-trip and a reconnect indicator on a simulated drop (12.2–12.4).

### Dependencies

| Concern | Addition to `apps/web` |
|---|---|
| GraphQL client | `urql` (+ `graphql`) — typed operations, auth/tenant/epoch exchanges |
| Exact-decimal money | `decimal.js` |
| Property testing | `fast-check` (dev) — already used across the workspace |
| DM encryption | browser-native `crypto.subtle` (WebCrypto) — no new dependency |
| Realtime | browser-native `WebSocket` — no new dependency |
| Existing (unchanged) | `next` 14, `react` 18, `@tanstack/react-table`, `@finops/ui`, Tailwind, Vitest, `@testing-library/*`, jsdom |

All additions live inside `apps/web`'s `package.json`; no new workspace package is introduced and `@finops/ui` is reused as-is.

---

## Security Considerations

- **Identity from the token, never the UI**: the `Active_Tenant_Context` is the only `tenantId` source for reads/writes, and the bearer rides every request; no UI control or API response can substitute an identity (Req 1.1, 1.2, 5.5; Property 1). The realtime layer never places a client sender identity in an envelope — the server derives it from `authentication_token` (Req 12.5; Property 15).
- **Tenant re-scoping integrity**: a context switch bumps a request epoch so superseded responses from a previous tenant/session can never render as current data (Req 1.7, 5.3; Property 7).
- **Scope gating is defense-in-depth, not the boundary**: action visibility mirrors server scopes for usability, but every gated operation still handles the API's `Authorization_Error` — the UI never assumes its own check is sufficient (Req 14.4).
- **Exact-decimal money end to end**: monetary values are branded strings operated on only by the `Decimal_Engine`, never passed through a float for display, comparison, summation, submission, or CSV export (Req 2.1, 2.3, 8.4, 10.4; Properties 2, 3, 12).
- **Client-side DM confidentiality**: DM plaintext is encrypted with AES-256-GCM via WebCrypto before send; only ciphertext occupies `payload.encrypted_payload`, and a decryption failure is surfaced as an indicator rather than rendering partial plaintext (Req 13.1, 13.2, 13.5; Property 14). Key exchange is out of scope and assumed-provided.
- **Least-exposure document access**: private documents load only through a short-lived `getPrivateDocumentUrl`-issued `SAS_URL`; the client never constructs a direct blob URL and refetches on expiry, so a stale URL cannot be replayed past its `expiresAt` (Req 11.3, 11.5; Property 13).
- **Public/authenticated separation**: the `Marketing_Site` is a distinct anonymous route group with no provider stack, token, or API access, so the public surface holds no authenticated state (Req 16.4).
- **Untrusted API content**: rendered values (descriptions, message bodies, document text) are treated as data and escaped by React's default rendering; no API string is interpreted as markup or executed.
