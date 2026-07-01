# Implementation Plan: Web Application

## Overview

This plan turns the existing `apps/web` Next.js 14 App Router scaffold into the real, data-driven product UI, bottom-up, following the design's module layout. The sequence is: (1) add the `urql` + `decimal.js` dependencies and the `(marketing)`/`(dashboard)` structure, (2) the `Decimal_Engine` (`MonetaryString`, exact arithmetic + format round-trip), (3) the `Auth_Session` + `Active_Tenant_Context` + `Context_Switcher` (epoch-bearing), (4) the typed `GraphQL_Client` (auth/tenant/epoch exchanges), (5) the `Ledger_View` and `Account_Balances_View`, (6) the scope gate, `Slideover`/`Confirmation_Modal`, and `Command_Palette`, (7) the `Journal_Entry_Form` and `Reconciliation_Override_Form`, (8) the `Selection_Bar` + `Row_Actions` + CSV export, (9) the `Document_Viewer`, (10) the `Realtime_Client` (WebCrypto AES-256-GCM, `ChatEnvelope`) with the `Bridge_Panel` and `Direct_Message` panel, (11) the `Marketing_Site`, and finally (12) visual-fidelity wiring so every view is mounted into the live shell and nothing is orphaned.

The implementation language is **TypeScript** (Next.js 14 App Router). This spec **reuses unchanged** the scaffold's `DashboardLayout`/`Sidebar`/`TopNav`, the shared `@finops/ui` `DataTable`, the `Design_Tokens` in `tailwind.config.ts`, and the money-cell convention in `lib/columns.tsx`. It **consumes** the spec-3 GraphQL operations, the `/ws/chat` `ChatEnvelope` protocol, and the JWT shape; it builds no resolver, RBAC server logic, SAS minting, fan-out, login, or DM key exchange.

Money is handled exclusively as exact `Monetary_String` over `decimal.js` — never a JS `number`. Identity/scope come only from the validated `Auth_Session`; the client attaches the bearer + `Active_Tenant_Context` to every request and epoch-guards responses. Testing follows the design's strategy: fast property tests (fast-check, min 100 iterations) for pure logic (decimal engine, paging, crypto, envelopes), component property tests (Vitest + jsdom + `@testing-library/react`) for request decoration / scope gating / submit gates / selection / SAS refetch, plus EXAMPLE/INTEGRATION/SMOKE coverage. Each of the 15 correctness properties maps to a single property-based test placed close to the implementation it validates.

## Tasks

- [x] 1. Add the web toolchain and route structure
  - [x] 1.1 Add `urql` + `decimal.js` and create the route groups
    - Add exact-versioned `urql`, `graphql`, and `decimal.js` to `apps/web/package.json` dependencies (`fast-check` is a devDependency; `@testing-library/react`, `vitest`, `jsdom` are already present); install
    - Create the `app/(marketing)/` and `app/(dashboard)/providers.tsx` skeletons; keep the existing `app/(dashboard)/layout.tsx`, `components/dashboard-layout.tsx`, `sidebar.tsx`, `top-nav.tsx` intact for reuse
    - _Requirements: 15.3_

  - [x] 1.2 Write SMOKE test for toolchain and shell mount
    - **SMOKE**: `urql` and `decimal.js` import cleanly; the reused `DashboardLayout` renders the fixed 240px sidebar + fluid main; confirm `apps/web` contributes no backend/migration code
    - _Requirements: 15.3_

- [x] 2. Implement the Decimal_Engine
  - [x] 2.1 Implement `lib/money/decimal.ts`
    - Implement the branded `MonetaryString` type and `isMonetaryString`/`asMonetary`/`addMoney`/`compareMoney`/`equalsMoney`/`formatMoney`/`parseDisplay`, all backed by `decimal.js`; never accept or return a JS `number` for a monetary value; `formatMoney` renders grouped, fixed 4-dp and `parseDisplay` is its inverse on the canonical decimal value
    - _Requirements: 2.1, 2.3, 2.4_

  - [x] 2.2 Implement `components/money-cell.tsx`
    - Extract the scaffold's right-aligned `font-mono tabular-nums` money cell (from `lib/columns.tsx`) into a reusable cell that renders a `MonetaryString`, and renders a non-blocking error indicator for an invalid value rather than a numeric approximation
    - _Requirements: 2.2, 2.5, 15.2_

  - [x] 2.3 Write property test for exact-decimal round-trip and no-number coercion
    - **# Feature: web-application, Property 2: Monetary values are never coerced to a number and round-trip exactly** — fast; for random valid decimal strings across the `NUMERIC(28,4)` domain (both signs, extreme magnitudes), the value is held as a string and `parseDisplay(formatMoney(v))` denotes the same exact decimal with no lost fractional digits (fast-check, ≥100 iterations)
    - **Validates: Requirements 1.6, 2.1, 2.4, 8.4**

  - [x] 2.4 Write property test for exact-decimal arithmetic
    - **# Feature: web-application, Property 3: Monetary comparison and summation are exact-decimal** — fast; for any finite set of `Monetary_String`s, `addMoney`/`compareMoney` equal the exact decimal result and never diverge due to binary float (fast-check, ≥100 iterations)
    - **Validates: Requirements 2.3, 8.3**

  - [x] 2.5 Write property test for invalid monetary input handling
    - **# Feature: web-application, Property 4: Invalid monetary input yields an error marker, never an approximation** — fast; for any non-decimal string, `isMonetaryString` is false and the money cell renders an error indicator with no numeric approximation substituted (fast-check, ≥100 iterations)
    - **Validates: Requirements 2.5**

- [x] 3. Implement the Auth_Session and Active_Tenant_Context
  - [x] 3.1 Implement `lib/auth/session.ts`
    - Implement `decodeSession` (parse `tenant_mappings`/`active_tenant_context` claims; no signature verification — the server's job), the `AuthSessionProvider` holding the current token, and `useAuthSession` exposing `{ session, isAuthenticated }`; expose the bearer to consumers and surface an unauthenticated state when no token is held
    - _Requirements: 1.3, 5.1_

  - [x] 3.2 Implement `lib/auth/tenant-context.tsx` and `components/context-switcher.tsx`
    - Implement `TenantContextProvider`/`useTenantContext` owning `activeTenantId`, `activeScopes` (from the active `Tenant_Mapping`), and a monotonically increasing `epoch` bumped on every context (or session) change; implement the `Context_Switcher` dropdown (one entry per mapping) mounted top-left of the reused `Sidebar`, setting the active tenant and resolving its scopes on selection
    - _Requirements: 5.1, 5.2, 5.4_

  - [x] 3.3 Write property test for context-switch re-scoping
    - **# Feature: web-application, Property 8: A context switch re-scopes tenant and actions** — jsdom; for any selected mapping, after the switch `activeTenantId` equals that mapping's tenant id, `activeScopes` equals its scopes, the epoch advances, and scope-gated actions re-evaluate (fast-check, ≥100 iterations)
    - **Validates: Requirements 5.2, 5.4, 5.5, 14.3**

- [x] 4. Implement the GraphQL_Client
  - [x] 4.1 Implement `lib/graphql/types.ts` and `operations.ts`
    - Declare the typed GraphQL types (`AccountBalance`, `LedgerEntry`, `LedgerResult`, `SecureUrlResult`, `TransactionStatus`, `ReconciliationStatus`, `JournalEntryInput`, `JournalLineInput`, `ReconciliationOverrideInput`) with every monetary field typed `MonetaryString`, and the typed operation functions for `getAccountBalances`, `getTransactionLedger`, `getPrivateDocumentUrl`, `bookManualJournalEntry`, `overrideAiReconciliation`; the money codec never calls `Number()`/`parseFloat`
    - _Requirements: 1.5, 1.6_

  - [x] 4.2 Implement `lib/graphql/client.ts` (auth + tenant + epoch exchanges)
    - Implement `createGraphQLClient` wiring an auth exchange (attach `Authorization: Bearer <token>`), a tenant exchange (inject `Active_Tenant_Context` as `tenantId` on operations that accept it), and an epoch guard (stamp each request with the live epoch; drop a response whose epoch differs); classify a `401` as `Authentication_Error` → unauthenticated state, and a `403` as `Authorization_Error` → inline access-denied retaining the view; mount the urql `Provider` in `(dashboard)/providers.tsx`
    - _Requirements: 1.1, 1.2, 1.3, 1.4, 1.7, 5.3, 5.5_

  - [x] 4.3 Write property test for bearer + tenant attachment
    - **# Feature: web-application, Property 1: Every GraphQL operation carries the active bearer and tenant** — jsdom (spied fetch/exchange); for any token and active tenant, every issued operation carries `Authorization: Bearer <token>` and supplies the active tenant id as `tenantId` when accepted (fast-check, ≥100 iterations)
    - **Validates: Requirements 1.1, 1.2, 5.5**

  - [x] 4.4 Write property test for stale-epoch discard
    - **# Feature: web-application, Property 7: Superseded session/context responses are never rendered** — jsdom; for any interleaving of in-flight requests with a session change or context switch, a response whose request epoch differs from the live epoch is discarded and never rendered as current (fast-check, ≥100 iterations)
    - **Validates: Requirements 1.7, 5.3**

  - [x] 4.5 Write EXAMPLE test for 401/403 handling
    - **EXAMPLE**: a `401` transitions the app to the unauthenticated state (1.3); a `403` shows an inline access-denied message for the attempted operation while retaining the current view without crashing (1.4)
    - _Requirements: 1.3, 1.4_

- [x] 5. Checkpoint - money, session/context, and the GraphQL client
  - Ensure all tests pass, ask the user if questions arise.

- [x] 6. Implement the Ledger_View
  - [x] 6.1 Implement `lib/ledger/paging.ts` and `app/(dashboard)/ledger/page.tsx` + `columns/ledger-columns.tsx`
    - Implement the pure `nextOffset`/`shouldFetch` helpers and the `Ledger_View`: first load `offset=0` with a fixed positive `limit`, render `entries` in the reused `@finops/ui` `DataTable` with sticky headers and `debits`/`credits` as right-aligned `tabular-nums` `MonetaryString` cells; on scroll-end with more remaining, fetch `offset = |entries|` and append; show an end-of-list loading indicator and never duplicate an in-flight page; stop at `totalCount`; on a page error show an end-of-list retry while retaining loaded rows
    - _Requirements: 3.1, 3.2, 3.3, 3.4, 3.5, 3.6, 3.7, 10.5_

  - [x] 6.2 Write property test for ledger pagination invariants
    - **# Feature: web-application, Property 5: Ledger pagination is offset-correct, duplicate-free, and bounded** — fast; for any sequence of scroll-end events and page responses, each fetch uses `offset = |loaded|`, no fetch is issued while one is in flight, and none is issued once `|loaded| = totalCount` (fast-check, ≥100 iterations)
    - **Validates: Requirements 3.1, 3.2, 3.3, 3.4**

- [x] 7. Implement the Account_Balances_View
  - [x] 7.1 Implement `app/(dashboard)/accounts/page.tsx`
    - Request balances via `getAccountBalances` for the active context; render `accountNumber`/`accountName`/`balance` (`balance` right-aligned `tabular-nums`); empty list → empty-state (not an error); omit any account missing one of the three fields; request error → error state with retry, never rendering partial/stale balances as current
    - _Requirements: 4.1, 4.2, 4.3, 4.4, 4.5_

  - [x] 7.2 Write property test for omission of incomplete accounts
    - **# Feature: web-application, Property 6: Account balances omit incomplete accounts** — jsdom; for any returned list, the rendered set equals exactly the accounts having all of `accountNumber`/`accountName`/`balance`; incomplete accounts are omitted, not placeholdered (fast-check, ≥100 iterations)
    - **Validates: Requirements 4.4**

- [x] 8. Implement the scope gate, overlays, and Command_Palette
  - [x] 8.1 Implement `lib/scopes/gate.ts` and `components/scope-gated-action.tsx`
    - Implement the pure `scopeAllows(scopes, required)` predicate and the `ScopeGatedAction` wrapper that renders enabled iff the required `Operation_Scope` is in the active scopes (else disabled/hidden) and re-evaluates when the active context's scope set changes; remain a usability mirror only
    - _Requirements: 14.1, 14.2, 14.3, 14.4_

  - [x] 8.2 Implement `components/slideover.tsx` and `confirmation-modal.tsx` + `OverlayProvider`
    - Implement the `OverlayProvider`/`useOverlays` with `openSlideover`/`closeSlideover`/`confirmDestructive`: complex entry/viewing in a right-side `Slideover`; destructive confirmation only in a center `Confirmation_Modal` (never a center modal for complex entry); a Slideover delete launches a separate modal; on dismiss, close and return focus to the opener
    - _Requirements: 7.1, 7.2, 7.3, 7.4, 7.5_

  - [x] 8.3 Implement `components/command-palette.tsx` + `CommandPaletteProvider`
    - Open on `Cmd+K`/`Ctrl+K` with input focus; present transaction-search, jump-to-settings navigation, and an initiate-journal-entry command for a typed query; initiate opens the `Journal_Entry_Form` Slideover; keyboard activation requires no mouse; `Escape` closes and restores focus; reachable from every authenticated view including over an open Slideover/modal; mount the provider above the views in `(dashboard)/providers.tsx`
    - _Requirements: 6.1, 6.2, 6.3, 6.4, 6.5, 6.6_

  - [x] 8.4 Write property test for scope-gated action visibility
    - **# Feature: web-application, Property 9: Scope-gated actions are enabled iff the scope is present** — jsdom; for any active scope set and any required `Operation_Scope`, the action is enabled iff the scope is present, disabled/hidden otherwise (fast-check, ≥100 iterations)
    - **Validates: Requirements 8.7, 9.6, 14.1, 14.2**

  - [x] 8.5 Write EXAMPLE test for Command_Palette and overlay patterns
    - **EXAMPLE**: `Cmd/Ctrl+K` opens with input focus (6.1); typed query yields transaction/navigate/initiate results (6.2); initiate opens the `Journal_Entry_Form` Slideover (6.3); `Escape` closes and restores focus (6.5); reachable over an open overlay (6.6); complex entry uses a Slideover and destructive confirmation uses a center modal, with a Slideover delete launching a separate modal (7.1–7.5)
    - _Requirements: 6.1, 6.2, 6.3, 6.5, 6.6, 7.1, 7.2, 7.3, 7.4, 7.5_

- [x] 9. Implement the Journal_Entry_Form
  - [x] 9.1 Implement `components/journal-entry-form.tsx`
    - Present `description`, `valueDate`, and ≥1 lines each with `accountNumber`/`debitAmount`/`creditAmount` as `MonetaryString`s; compute debit total, credit total, and difference via the `Decimal_Engine` and keep submit disabled while totals are unequal (showing all three); on balanced submit call `bookManualJournalEntry` transmitting each amount as its exact `MonetaryString` (never float); `success=true` → confirmation incl. `aggregateVersion` and close; `success=false` → show `errorDetails` and retain values; wrap the booking action in `ScopeGatedAction` for `ledger:write`
    - _Requirements: 8.1, 8.2, 8.3, 8.4, 8.5, 8.6, 8.7_

  - [x] 9.2 Write property test for the balance submit gate
    - **# Feature: web-application, Property 10: The journal-entry submit gate equals exact-decimal balance** — jsdom; for any set of journal lines, the submit control is enabled iff the `Decimal_Engine` debit total equals the credit total (fast-check, ≥100 iterations)
    - **Validates: Requirements 8.2, 8.3**

  - [x] 9.3 Write INTEGRATION test for the booking flow
    - **INTEGRATION**: a balanced form submits `bookManualJournalEntry` with exact string amounts against a mocked client, shows `aggregateVersion` on success and closes; a `success=false` retains entered values (8.4, 8.5, 8.6)
    - _Requirements: 8.4, 8.5, 8.6_

- [x] 10. Implement the Reconciliation_Override_Form
  - [x] 10.1 Implement `components/reconciliation-override-form.tsx`
    - Present `bankTransactionId`/`matchedSystemEntityId`/`overrideReason`; keep submit disabled while `overrideReason` is empty; on valid submit call `overrideAiReconciliation`; `success=true` → confirmation incl. `reconciledAt`; `success=false` → override-failed message and retain values; wrap the override action in `ScopeGatedAction` for `invoice:approve`
    - _Requirements: 9.1, 9.2, 9.3, 9.4, 9.5, 9.6_

  - [x] 10.2 Write property test for the override reason gate
    - **# Feature: web-application, Property 11: The override submit gate equals reason-non-empty** — jsdom; for any `overrideReason` value, the submit control is enabled iff the reason is non-empty (fast-check, ≥100 iterations)
    - **Validates: Requirements 9.2**

- [x] 11. Implement Row_Actions, the Selection_Bar, and CSV export
  - [x] 11.1 Implement `components/selection-bar.tsx` and `lib/csv/export.ts`
    - Reveal `Row_Actions` (Edit/Approve/Reject) on row hover at the far right; show the bottom-center `Selection_Bar` (count + Approve All + Export CSV) iff ≥1 row is selected and hide at zero; implement `toCsv` preserving each monetary column as its exact `MonetaryString`; Edit opens the corresponding form in a Slideover
    - _Requirements: 10.1, 10.2, 10.3, 10.4, 10.6_

  - [x] 11.2 Write property test for selection-bar visibility and CSV exactness
    - **# Feature: web-application, Property 12: Selection bar visibility and lossless CSV export** — jsdom + fast; for any selection state the `Selection_Bar` count equals the checked rows and is visible iff count > 0; and for any selected rows the CSV retains each monetary column as its exact `MonetaryString` (fast-check, ≥100 iterations)
    - **Validates: Requirements 10.2, 10.3, 10.4**

- [x] 12. Implement the Document_Viewer
  - [x] 12.1 Implement `components/document-viewer.tsx`
    - Obtain a `SAS_URL` via `getPrivateDocumentUrl` for the document + active context and open it in a Slideover using the returned `authorizedUrl`; retain `expiresAt`; when `now ≥ expiresAt` request a fresh `SAS_URL` before re-loading; `Authorization_Error` → access-denied and do not load; never construct a direct blob URL
    - _Requirements: 11.1, 11.2, 11.3, 11.4, 11.5_

  - [x] 12.2 Write property test for SAS expiry refetch
    - **# Feature: web-application, Property 13: An expired SAS_URL forces a fresh fetch before loading** — jsdom (faked clock); for any cached `SAS_URL` whose `expiresAt` is at or before now, the viewer requests a fresh URL via `getPrivateDocumentUrl` before any load attempt (fast-check, ≥100 iterations)
    - **Validates: Requirements 11.3**

- [x] 13. Checkpoint - views, forms, overlays, palette, tables, documents
  - Ensure all tests pass, ask the user if questions arise.

- [x] 14. Implement the Realtime_Client and messaging panels
  - [x] 14.1 Implement `lib/realtime/crypto.ts` and `envelope.ts`
    - Implement `encryptDm`/`decryptDm` using browser-native `crypto.subtle` AES-256-GCM (random 12-byte IV, base64 packing) and the `buildBridgeEnvelope`/`buildDmEnvelope` builders: bridge → `scope="bridge"`, `routing.tenant_id`, body in `payload`; dm → `scope="dm"`, `routing.recipient_user_id`, only ciphertext in `payload.encrypted_payload`; the token rides `authentication_token`; never include a client sender identity
    - _Requirements: 12.1, 12.2, 12.5, 13.1, 13.2, 13.3_

  - [x] 14.2 Implement `lib/realtime/client.ts` (`RealtimeClient`)
    - Implement the `/ws/chat` `WebSocket` connection, `sendBridge`/`sendDm`/`onMessage`/`onStatus`; on a drop while open, attempt reconnect and emit a reconnecting status until re-established; re-scope subscriptions when the `Active_Tenant_Context` changes; decrypt received DMs and surface an undecryptable indicator on failure (no partial/arbitrary plaintext)
    - _Requirements: 12.4, 13.4, 13.5, 5.6_

  - [x] 14.3 Implement `components/bridge-panel.tsx` and `dm-panel.tsx` + `app/(dashboard)/messages/page.tsx`
    - Build the `Bridge_Panel` (send bridge messages for the active context; render fanned-out bridge messages; show a reconnecting indicator on drop) and the `Direct_Message` panel (encrypt-before-send with the channel key; render decrypted plaintext; undecryptable indicator on failure); mount both on the messages route
    - _Requirements: 12.3, 12.4, 13.4, 13.5_

  - [x] 14.4 Write property test for DM ciphertext-only round-trip and failure handling
    - **# Feature: web-application, Property 14: Direct messages transmit only ciphertext and round-trip; failures are flagged** — fast; for any plaintext encrypted with a channel key, the serialized envelope contains no occurrence of the plaintext, `decryptDm(key, encryptDm(key, m)) = m`, and a ciphertext that fails to decrypt yields an undecryptable indicator with no partial/arbitrary plaintext (fast-check, ≥100 iterations)
    - **Validates: Requirements 13.1, 13.2, 13.4, 13.5**

  - [x] 14.5 Write property test for envelope scope/routing and no sender identity
    - **# Feature: web-application, Property 15: Realtime envelopes carry correct scope/routing and no client sender identity** — fast; for any bridge or DM send, the envelope sets the correct `scope`, sets `routing.tenant_id`/`routing.recipient_user_id` appropriately, places only ciphertext in `payload.encrypted_payload` for a DM, and includes no client-supplied sender identity (fast-check, ≥100 iterations)
    - **Validates: Requirements 12.2, 12.5, 13.1, 13.3**

  - [x] 14.6 Write INTEGRATION test for bridge send/receive and reconnect
    - **INTEGRATION**: against a mocked WebSocket, a bridge send emits the correct envelope and a fanned-out message renders in the `Bridge_Panel`; a simulated drop shows the reconnecting indicator until reconnect (12.2, 12.3, 12.4)
    - _Requirements: 12.2, 12.3, 12.4_

- [x] 15. Implement the Marketing_Site
  - [x] 15.1 Implement `app/(marketing)/layout.tsx` and `page.tsx`
    - Build the public, anonymous landing site (no provider stack, no token, no API): a high-contrast hero (dark-mode header → mesh-gradient background, large track-tight type), an interactive bento grid (OCR / AI routing / Chat Bridge) using CSS animations, and a dark-mode GraphQL code-snippet block; served at a public route accessible without an `Auth_Session`
    - _Requirements: 16.1, 16.2, 16.3, 16.4_

  - [x] 15.2 Write EXAMPLE test for the Marketing_Site
    - **EXAMPLE**: the hero, bento grid, and code-snippet block render, and the route mounts with no provider stack / no token / no API access (16.1–16.4)
    - _Requirements: 16.1, 16.2, 16.3, 16.4_

- [x] 16. Wire the dashboard shell and visual fidelity
  - [x] 16.1 Mount the provider stack, Context_Switcher, and views into the live shell
    - Compose `(dashboard)/providers.tsx` (AuthSession → TenantContext → GraphQL → CommandPalette → Overlay) in `(dashboard)/layout.tsx` around the reused `DashboardLayout`; mount the `Context_Switcher` top-left in the `Sidebar`; ensure the Ledger/Accounts/Reconciliation/Documents/Messages routes are reachable with client-side navigation (no global reload) so no component is orphaned; apply the `Design_Tokens` and restrict semantic colors to status indicators with `accent` for primary/active states
    - _Requirements: 15.1, 15.2, 15.3, 15.4_

  - [x] 16.2 Write EXAMPLE test for visual fidelity and navigation
    - **EXAMPLE**: the shell renders a fixed 240px sidebar with a fluid main area; UI text uses Inter and figures use a mono face with `tabular-nums`; tokens resolve; navigation between views occurs without a full global reload; semantic status colors are restricted to status indicators and `accent` is used for primary actions/active states (15.1–15.4)
    - _Requirements: 15.1, 15.2, 15.3, 15.4_

- [x] 17. Final checkpoint - the data-driven product UI wired end to end
  - Ensure all tests pass, ask the user if questions arise.

## Notes

- Tasks marked with a test property encode the design's 15 correctness properties plus EXAMPLE/INTEGRATION/SMOKE coverage; they are recommended and can be deferred for a faster MVP.
- Each task references specific requirements acceptance criteria for traceability.
- Property tests use fast-check (min 100 iterations), are tagged `# Feature: web-application, Property N: …`, and are placed close to the implementation they validate.
- Pure/fast properties (2, 3, 4, 5, 14, 15) run in-process with no DOM; component properties (1, 6, 7, 8, 9, 10, 11, 12, 13) render with Vitest + jsdom + `@testing-library/react` and a mocked urql client / spied request layer.
- Money is exact `Monetary_String` over `decimal.js` end to end; no JS `number` ever represents a monetary value.
- Reused unchanged: the scaffold `DashboardLayout`/`Sidebar`/`TopNav`, the `@finops/ui` `DataTable`, the `Design_Tokens`, and the money-cell convention.
- Consumed contracts (spec 3): the GraphQL operations, the `/ws/chat` `ChatEnvelope` protocol, and the JWT (`tenant_mappings`/`active_tenant_context`). This spec adds no backend code and no migration.
- The shell/provider wiring is the final integration step; no view is left orphaned.

## Task Dependency Graph

```json
{
  "waves": [
    { "id": 0, "tasks": ["1.1"] },
    { "id": 1, "tasks": ["1.2", "2.1", "3.1"] },
    { "id": 2, "tasks": ["2.2", "2.3", "2.4", "2.5", "3.2", "3.3"] },
    { "id": 3, "tasks": ["4.1"] },
    { "id": 4, "tasks": ["4.2"] },
    { "id": 5, "tasks": ["4.3", "4.4", "4.5"] },
    { "id": 6, "tasks": ["6.1", "7.1", "8.1", "8.2"] },
    { "id": 7, "tasks": ["6.2", "7.2", "8.3", "8.4"] },
    { "id": 8, "tasks": ["8.5", "9.1", "10.1", "11.1", "12.1"] },
    { "id": 9, "tasks": ["9.2", "9.3", "10.2", "11.2", "12.2"] },
    { "id": 10, "tasks": ["14.1"] },
    { "id": 11, "tasks": ["14.2", "14.4", "14.5"] },
    { "id": 12, "tasks": ["14.3", "14.6", "15.1"] },
    { "id": 13, "tasks": ["15.2", "16.1"] },
    { "id": 14, "tasks": ["16.2"] }
  ]
}
```
