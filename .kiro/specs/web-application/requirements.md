# Requirements Document

## Introduction

This document specifies the requirements for the **Web Application** layer of the Unified FinOps Engine (codename "LedgerMind") — the fourth of five planned production specs. It turns the existing `apps/web` Next.js 14 App Router shell from a fixture-driven skeleton into the **real, data-driven product UI** authoritatively defined by `docs/ui-spec.md`, wired to the real GraphQL query/mutation surface and the real WebSocket realtime layer delivered by `api-graphql-and-realtime` (spec 3).

The web application reuses the scaffold's `DashboardLayout` (fixed 240px sidebar, top nav, fluid content) and the shared `@finops/ui` `DataTable` (`@tanstack/react-table`, sticky headers, row selection, floating selection bar). It extends these surfaces; it does not duplicate them. Every view reads and writes **real API data** — no fixtures. Monetary values are handled as **exact decimal strings end-to-end** and are never coerced to a JavaScript `number`/float for display, submission, or comparison.

### Context from prior specs

- **`finops-platform-scaffold` (complete):** `apps/web` is a Next.js 14 App Router + TypeScript + Tailwind app styled to the UI-spec design tokens (bg `#F7F9FC`, surface `#FFFFFF`, ink `#1A1F36`, muted `#4F566B`, accent `#635BFF`, border `#E3E8EE`; Inter + JetBrains Mono; `tabular-nums`). It has a `DashboardLayout` (fixed 240px sidebar + top nav + fluid content) and consumes a shared `@finops/ui` `DataTable`. The ledger page currently renders fixture rows.
- **`api-graphql-and-realtime` (specced):** real GraphQL at `POST /graphql` (`getAccountBalances`, `getTransactionLedger(limit, offset) -> LedgerResult{totalCount, entries}`, `getPrivateDocumentUrl -> SecureUrlResult`; mutations `bookManualJournalEntry -> TransactionStatus`, `overrideAiReconciliation -> ReconciliationStatus`; monetary fields are exact decimal **strings**), RBAC scopes, short-lived SAS document URLs, and a WebSocket `/ws/chat` realtime layer (bridge + dm) with Redis fan-out. Auth is a JWT carrying `tenant_mappings` + `active_tenant_context`.

### Decisions confirmed during clarification

1. **GraphQL client library.** Requirements assume **urql** as the typed GraphQL client. Library-specific behavior is not mandated; requirements describe observable behavior (typed operations, bearer attachment, response handling) so the choice can be revisited in design without changing acceptance criteria.
2. **Authentication / session.** Building a login or identity provider is **out of scope**. The Web_App is assumed to obtain a signed JWT (carrying `tenant_mappings` and `active_tenant_context`) from an external mechanism. This spec covers **holding** the token, **attaching** it to GraphQL and WebSocket requests, and **handling** `401`/`403` responses gracefully.
3. **DM key management.** Client-side **key exchange/derivation is out of scope**. The Web_App is assumed to hold a per-channel symmetric AES-256 key for a Direct_Message conversation. This spec covers **encrypting before send**, **decrypting on receive**, and ensuring **only ciphertext** crosses the wire.
4. **Marketing site.** The branding/landing site (ui-spec §4) is **included** in this spec as a distinct requirement set, separate from the authenticated dashboard application.

### Non-Goals (deferred to other specs)

- **API resolvers, RBAC server logic, SAS minting, and realtime fan-out** — owned by `api-graphql-and-realtime` (spec 3). This spec consumes those contracts.
- **Ledger domain internals** (double-entry math, event sourcing, projections) — owned by `event-sourced-ledger-core` (spec 2).
- **Database schema and migrations** — owned by `data-persistence-foundation` (spec 1).
- **DSPy AI copilot UI** — owned by `ai-copilot-dspy` (spec 5). The web application leaves room for it but does not build it.
- **Login / identity provider implementation** and **DM key exchange/distribution** — assumed-provided per the clarifications above.

## Glossary

- **Web_App**: The `apps/web` Next.js 14 App Router application that this spec turns into the real, data-driven product UI.
- **DashboardLayout**: The existing scaffold shell component (fixed 240px sidebar, top nav, fluid content region) reused and extended by this spec.
- **DataTable**: The existing shared `@finops/ui` table component (`@tanstack/react-table`, sticky headers, row selection, floating selection bar) reused and extended by this spec.
- **GraphQL_Client**: The Web_App's typed GraphQL client that issues queries and mutations to `POST /graphql` and attaches the active bearer token and active tenant context.
- **Auth_Session**: The Web_App client-side holder of the current JWT and the resolved `tenant_mappings` and `active_tenant_context` derived from that JWT.
- **Active_Tenant_Context**: The single tenant identifier the Web_App currently scopes all requests to, drawn from the JWT's `active_tenant_context` and changeable via the Context_Switcher.
- **Tenant_Mapping**: One entry from the JWT's `tenant_mappings`, pairing a tenant (or CA-firm) identifier with its granted `scopes`, used to populate the Context_Switcher and gate actions.
- **Operation_Scope**: A named permission string (for example `ledger:read`, `ledger:write`, `invoice:approve`) present in the active Tenant_Mapping's `scopes`.
- **Monetary_String**: An exact, string-encoded decimal monetary value (for example `"1200.0000"`) handled by the Web_App without conversion through an IEEE-754 binary floating-point value.
- **Decimal_Engine**: The Web_App's exact-decimal arithmetic and comparison utility (a decimal library) used for all monetary comparison and summation, never JavaScript floating-point arithmetic.
- **Ledger_View**: The Web_App view that renders the raw transaction ledger from `getTransactionLedger` using cursor/offset-based infinite scroll.
- **Account_Balances_View**: The Web_App view that renders chart-of-accounts balances from `getAccountBalances`.
- **Context_Switcher**: The dropdown at the top-left of the sidebar that switches the Active_Tenant_Context among the user's Tenant_Mappings.
- **Command_Palette**: The keyboard-driven global search and command surface opened with `Cmd+K` (or `Ctrl+K`).
- **Slideover**: A right-side drawer panel used for complex data entry and viewing (for example booking a journal entry or viewing a document).
- **Confirmation_Modal**: A center-screen modal used strictly for destructive confirmations.
- **Journal_Entry_Form**: The form, presented in a Slideover, that composes and submits `bookManualJournalEntry`.
- **Reconciliation_Override_Form**: The form that composes and submits `overrideAiReconciliation`.
- **Selection_Bar**: The floating action bar at the bottom center that appears when one or more table rows are selected and offers bulk actions.
- **Row_Actions**: The inline actions (for example Edit, Approve, Reject) revealed on the far right of a table row on hover.
- **Realtime_Client**: The Web_App client that connects to `/ws/chat`, sends and receives `ChatEnvelope`s, and renders fan-out messages.
- **Bridge_Panel**: The Web_App surface that sends and displays firm-tenant `bridge`-scoped messages.
- **Direct_Message**: A user-to-user `dm`-scoped message whose payload the Web_App encrypts client-side before sending.
- **Document_Viewer**: The Web_App surface that obtains a short-lived SAS URL via `getPrivateDocumentUrl` and opens the private document.
- **SAS_URL**: The short-lived authorized URL (with an `expiresAt`) returned by `getPrivateDocumentUrl` for a single private document.
- **Scope_Gated_Action**: A Web_App action control whose visibility or enabled state is governed by whether the Active_Tenant_Context's scopes permit the corresponding operation.
- **Marketing_Site**: The public branding/landing site defined by ui-spec §4, distinct from the authenticated dashboard.
- **Design_Tokens**: The ui-spec §1 visual constants (colors, typography, `tabular-nums`, 1px borders) the Web_App applies.
- **Authorization_Error**: A `403`-class GraphQL or HTTP error indicating a tenant-boundary (BOLA) or scope (RBAC) denial.
- **Authentication_Error**: A `401`-class GraphQL or HTTP error indicating a missing, expired, or invalid token.

## Requirements

### Requirement 1: GraphQL Client Integration and Authenticated Session

**User Story:** As a finance manager, I want the web application to talk to the real GraphQL API using my signed token and active tenant, so that every view shows authoritative data scoped to the tenant I selected.

#### Acceptance Criteria

1. WHEN the GraphQL_Client issues a query or mutation to `POST /graphql`, THE GraphQL_Client SHALL attach the Auth_Session bearer token in the HTTP `Authorization` header.
2. WHEN the GraphQL_Client issues an operation that accepts a `tenantId` argument, THE GraphQL_Client SHALL supply the Active_Tenant_Context as the `tenantId` argument value.
3. WHEN the GraphQL_Client receives an Authentication_Error from `POST /graphql`, THE Web_App SHALL present an unauthenticated state that prompts re-authentication.
4. WHEN the GraphQL_Client receives an Authorization_Error from `POST /graphql`, THE Web_App SHALL present an access-denied message for the attempted operation and SHALL retain the current view without crashing.
5. THE GraphQL_Client SHALL expose each PRD §3.1 operation (`getAccountBalances`, `getTransactionLedger`, `getPrivateDocumentUrl`, `bookManualJournalEntry`, `overrideAiReconciliation`) as a typed operation whose monetary fields are typed as Monetary_String values.
6. WHEN the GraphQL_Client deserializes a GraphQL response containing monetary fields, THE GraphQL_Client SHALL retain each monetary field as a Monetary_String and SHALL NOT parse the value into a JavaScript number.
7. THE Web_App SHALL NOT render data from a superseded Auth_Session or a previous Active_Tenant_Context as if it were current.

### Requirement 2: Exact-Decimal Monetary Handling in the UI

**User Story:** As a finance manager, I want every amount shown and entered to be exact to the cent, so that no balance, debit, or credit is distorted by floating-point rounding in the browser.

#### Acceptance Criteria

1. THE Web_App SHALL represent every monetary value as a Monetary_String throughout display, submission, and comparison, and SHALL NOT coerce a monetary value into a JavaScript number at any of those points.
2. WHEN the Web_App renders a monetary value in a table or metric, THE Web_App SHALL render the value right-aligned using a `tabular-nums` monospace style so that decimal points align on a common vertical axis.
3. WHEN the Web_App compares or sums two or more monetary values, THE Web_App SHALL perform the operation through the Decimal_Engine and SHALL NOT use JavaScript floating-point arithmetic.
4. WHEN the Web_App formats a Monetary_String for display and then reads the same value back for submission, THE Web_App SHALL preserve the original exact decimal value with no loss of fractional digits (formatting round-trip).
5. IF a monetary value received from the API is not a valid decimal string, THEN THE Web_App SHALL display a non-blocking error indicator for that value and SHALL NOT substitute a numeric approximation.

### Requirement 3: Real Ledger View with Infinite Scroll

**User Story:** As a finance manager, I want the raw transaction ledger to load progressively as I scroll, so that I can browse a large ledger without losing my place or waiting for a full page load.

#### Acceptance Criteria

1. WHEN the Ledger_View first loads, THE Web_App SHALL request the first page of entries via `getTransactionLedger` with `offset = 0` and a fixed positive `limit`, and SHALL render the returned `entries` in the DataTable.
2. WHEN the user scrolls to the end of the currently loaded Ledger_View rows and more entries remain, THE Web_App SHALL request the next page via `getTransactionLedger` using an `offset` equal to the count of already-loaded entries and append the returned `entries` to the existing rows.
3. WHILE additional pages are being requested, THE Web_App SHALL display a loading indicator at the end of the Ledger_View and SHALL NOT issue a duplicate request for a page already in flight.
4. WHEN the number of loaded entries equals the `totalCount` returned by `getTransactionLedger`, THE Web_App SHALL stop requesting further pages.
5. WHEN the Ledger_View renders a `LedgerEntry`, THE Web_App SHALL render its `debits` and `credits` as right-aligned `tabular-nums` Monetary_String values.
6. THE Web_App SHALL render the Ledger_View table with sticky headers that remain pinned to the top of the viewport while the body scrolls.
7. IF a Ledger_View page request returns an error, THEN THE Web_App SHALL display a retry affordance at the end of the loaded rows and SHALL retain the already-loaded rows.

### Requirement 4: Real Account Balances View

**User Story:** As a finance manager, I want to see my tenant's real account balances, so that I can review authoritative chart-of-accounts figures.

#### Acceptance Criteria

1. WHEN the Account_Balances_View loads, THE Web_App SHALL request balances via `getAccountBalances` for the Active_Tenant_Context and render the returned accounts.
2. WHEN the Account_Balances_View renders an account, THE Web_App SHALL display its `accountNumber`, `accountName`, and `balance`, rendering `balance` as a right-aligned `tabular-nums` Monetary_String.
3. WHEN `getAccountBalances` returns an empty list, THE Web_App SHALL display an empty-state message rather than an error.
4. IF a returned account is missing any of `accountNumber`, `accountName`, or `balance`, THEN THE Web_App SHALL omit that account from the Account_Balances_View rather than rendering it with placeholder values.
5. IF the `getAccountBalances` request returns an error, THEN THE Web_App SHALL display an error state with a retry affordance and SHALL NOT render partial or stale balances as current.

### Requirement 5: Context Switcher and Data Re-Scoping

**User Story:** As a CA partner working across multiple clients, I want to switch the active tenant or firm context from the sidebar, so that all displayed data immediately reflects the context I selected.

#### Acceptance Criteria

1. WHEN the DashboardLayout renders, THE Web_App SHALL display the Context_Switcher at the top-left of the sidebar populated with one selectable entry per Tenant_Mapping in the Auth_Session.
2. WHEN the user selects a different context in the Context_Switcher, THE Web_App SHALL set the Active_Tenant_Context to the selected Tenant_Mapping's tenant identifier.
3. WHEN the Active_Tenant_Context changes, THE Web_App SHALL re-request the data for the current view using the new Active_Tenant_Context and SHALL replace the previously displayed data with data scoped to the selected context.
4. WHEN the Active_Tenant_Context changes, THE Web_App SHALL re-evaluate every Scope_Gated_Action against the selected Tenant_Mapping's scopes.
5. THE Web_App SHALL include the Active_Tenant_Context as the `tenantId` argument on every subsequent GraphQL operation after a context switch.
6. WHEN the Active_Tenant_Context changes WHILE a Realtime_Client subscription is active, THE Web_App SHALL re-scope the realtime subscriptions to the selected context.

### Requirement 6: Global Command Palette (Cmd+K)

**User Story:** As a power user, I want a keyboard-driven command palette, so that I can search transactions, jump to settings, and start a journal entry without using the mouse.

#### Acceptance Criteria

1. WHEN the user presses `Cmd+K` on macOS or `Ctrl+K` on other platforms, THE Web_App SHALL open the Command_Palette with input focus on its search field.
2. WHEN the Command_Palette is open and the user types a query, THE Web_App SHALL present matching transaction-search results, jump-to-settings commands, and an initiate-journal-entry command.
3. WHEN the user selects the initiate-journal-entry command in the Command_Palette, THE Web_App SHALL open the Journal_Entry_Form in a Slideover.
4. WHEN the user activates a Command_Palette result using the keyboard, THE Web_App SHALL perform the associated navigation or action without requiring a mouse interaction.
5. WHEN the user presses `Escape` WHILE the Command_Palette is open, THE Web_App SHALL close the Command_Palette and return focus to the previously focused element.
6. THE Web_App SHALL make the Command_Palette reachable from every authenticated view of the dashboard, including while a Slideover or Confirmation_Modal is open.

### Requirement 7: Slideovers for Data Entry, Modals for Destructive Confirmation

**User Story:** As a user, I want complex data entry to appear in a right-side drawer and destructive confirmations in a center modal, so that the interface follows a predictable and safe interaction pattern.

#### Acceptance Criteria

1. WHEN the Web_App presents a complex data-entry or document-viewing task (for example booking a journal entry, editing a ledger entry, or viewing a document), THE Web_App SHALL present that task in a Slideover.
2. WHEN the Web_App requests confirmation of a destructive action, THE Web_App SHALL present that confirmation in a center-screen Confirmation_Modal.
3. THE Web_App SHALL reserve the Confirmation_Modal pattern for destructive confirmations and SHALL NOT use a center-screen modal for complex data entry.
4. WHEN a Slideover-based editing task offers a destructive action (for example a delete control), THE Web_App SHALL keep the editing interface in the Slideover and SHALL launch a separate center-screen Confirmation_Modal for the destructive action.
5. WHEN a Slideover is open and the user dismisses it, THE Web_App SHALL close the Slideover and return focus to the control that opened it.

### Requirement 8: Manual Journal Entry Booking UI

**User Story:** As a finance manager, I want to book a balanced manual journal entry from a drawer, so that I can post entries to the real ledger with confidence that debits equal credits.

#### Acceptance Criteria

1. WHEN the user opens the Journal_Entry_Form, THE Web_App SHALL present fields for the entry `description`, the `valueDate`, and one or more journal lines each capturing an `accountNumber`, a `debitAmount`, and a `creditAmount` as Monetary_String values.
2. WHILE the sum of line debit amounts does not equal the sum of line credit amounts, THE Web_App SHALL keep the submit control disabled and SHALL display the current debit total, credit total, and difference.
3. WHEN the user computes the debit and credit totals for balance validation, THE Web_App SHALL compute them through the Decimal_Engine using exact-decimal arithmetic and SHALL NOT use JavaScript floating-point arithmetic.
4. WHEN the user submits a balanced Journal_Entry_Form, THE Web_App SHALL invoke `bookManualJournalEntry` with the entry input, transmitting each `debitAmount` and `creditAmount` as its exact Monetary_String and SHALL NOT convert either value through a floating-point representation.
5. WHEN `bookManualJournalEntry` returns a `TransactionStatus` with `success = true`, THE Web_App SHALL display a success confirmation including the returned `aggregateVersion` and SHALL close the Journal_Entry_Form.
6. WHEN `bookManualJournalEntry` returns a `TransactionStatus` with `success = false`, THE Web_App SHALL display the returned `errorDetails` and SHALL retain the user's entered values in the Journal_Entry_Form.
7. WHERE the Active_Tenant_Context lacks the `ledger:write` scope, THE Web_App SHALL present the journal-entry booking action as a disabled or hidden Scope_Gated_Action.

### Requirement 9: AI Reconciliation Override UI

**User Story:** As a finance manager, I want to override an AI reconciliation decision with a stated reason, so that I can correct a mismatched bank transaction and record why.

#### Acceptance Criteria

1. WHEN the user opens the Reconciliation_Override_Form, THE Web_App SHALL present fields for the `bankTransactionId`, the `matchedSystemEntityId`, and the `overrideReason`.
2. WHILE the `overrideReason` is empty, THE Web_App SHALL keep the submit control disabled.
3. WHEN the user submits a valid Reconciliation_Override_Form, THE Web_App SHALL invoke `overrideAiReconciliation` with the supplied `bankTransactionId`, `matchedSystemEntityId`, and `overrideReason`.
4. WHEN `overrideAiReconciliation` returns a `ReconciliationStatus` with `success = true`, THE Web_App SHALL display a success confirmation including the returned `reconciledAt` timestamp.
5. IF `overrideAiReconciliation` returns a `ReconciliationStatus` with `success = false`, THEN THE Web_App SHALL display an override-failed message and SHALL retain the user's entered values.
6. WHERE the Active_Tenant_Context lacks the `invoice:approve` scope, THE Web_App SHALL present the reconciliation-override action as a disabled or hidden Scope_Gated_Action.

### Requirement 10: Table Row Interactions and Bulk Selection

**User Story:** As a finance manager, I want inline row actions and a bulk action bar, so that I can act on a single entry or many entries efficiently.

#### Acceptance Criteria

1. WHEN the user hovers over a table row, THE Web_App SHALL reveal the row's Row_Actions (for example Edit, Approve, Reject) on the far right of that row.
2. WHEN one or more rows are selected, THE Web_App SHALL display the Selection_Bar at the bottom center showing the count of selected rows and bulk action controls including Approve All and Export CSV.
3. WHEN no rows are selected, THE Web_App SHALL hide the Selection_Bar.
4. WHEN the user activates Export CSV from the Selection_Bar, THE Web_App SHALL produce a CSV of the selected rows in which monetary columns retain their exact Monetary_String values.
5. THE Web_App SHALL apply cursor/offset-based infinite scroll to the raw Ledger_View and SHALL apply strict pagination to audited or historical report views.
6. WHEN the user opens Edit from a row's Row_Actions, THE Web_App SHALL open the corresponding edit form in a Slideover.

### Requirement 11: Secure Document Viewing

**User Story:** As a finance manager, I want to open a private financial document securely, so that I can view it without the underlying file being publicly accessible.

#### Acceptance Criteria

1. WHEN the user requests to view a private document, THE Document_Viewer SHALL obtain a SAS_URL via `getPrivateDocumentUrl` for the document and the Active_Tenant_Context, and SHALL open the document in a Slideover.
2. WHEN `getPrivateDocumentUrl` returns a `SecureUrlResult`, THE Document_Viewer SHALL use the returned `authorizedUrl` to load the document and SHALL retain the returned `expiresAt`.
3. WHEN the current time reaches or passes the SAS_URL `expiresAt`, THE Document_Viewer SHALL treat the SAS_URL as expired and SHALL request a fresh SAS_URL via `getPrivateDocumentUrl` before attempting to load the document again.
4. IF `getPrivateDocumentUrl` returns an Authorization_Error, THEN THE Document_Viewer SHALL display an access-denied message and SHALL NOT attempt to load the document.
5. THE Document_Viewer SHALL load a private document only through a SAS_URL obtained from `getPrivateDocumentUrl` and SHALL NOT construct a direct blob URL itself.

### Requirement 12: Real-Time Bridge Messaging

**User Story:** As a CA partner, I want firm-tenant bridge messaging in the app, so that I can collaborate on transactions in real time with the connected tenant.

#### Acceptance Criteria

1. WHEN the user opens the Bridge_Panel, THE Realtime_Client SHALL establish a WebSocket connection to `/ws/chat` and attach the Auth_Session token in the `ChatEnvelope` `authentication_token` field.
2. WHEN the user sends a bridge message, THE Realtime_Client SHALL transmit a `ChatEnvelope` with `scope = "bridge"`, `routing.tenant_id` set to the Active_Tenant_Context, and the message body in the envelope `payload`.
3. WHEN the Realtime_Client receives a fanned-out bridge message for the Active_Tenant_Context, THE Web_App SHALL render the message in the Bridge_Panel.
4. IF the WebSocket connection drops WHILE the Bridge_Panel is open, THEN THE Realtime_Client SHALL attempt to reconnect and SHALL display a reconnecting indicator until the connection is re-established.
5. THE Realtime_Client SHALL send bridge messages using the PRD §3.3 envelope format and SHALL NOT include a client-supplied sender identity in the envelope.

### Requirement 13: Real-Time Direct Messaging with Client-Side Encryption

**User Story:** As a privacy-conscious user, I want my direct messages encrypted in my browser before they leave, so that only ciphertext is ever transmitted or stored.

#### Acceptance Criteria

1. WHEN the user sends a Direct_Message, THE Realtime_Client SHALL encrypt the message plaintext with the conversation's AES-256 key and SHALL place only the resulting ciphertext in the `ChatEnvelope` `payload.encrypted_payload`.
2. THE Realtime_Client SHALL transmit only ciphertext for a Direct_Message and SHALL NOT include the Direct_Message plaintext in any field sent over the WebSocket connection.
3. WHEN the user sends a Direct_Message, THE Realtime_Client SHALL transmit a `ChatEnvelope` with `scope = "dm"` and `routing.recipient_user_id` set to the selected recipient.
4. WHEN the Realtime_Client receives a fanned-out Direct_Message containing ciphertext, THE Realtime_Client SHALL decrypt the ciphertext with the conversation's AES-256 key and render the resulting plaintext to the recipient.
5. IF decryption of a received Direct_Message fails, THEN THE Web_App SHALL display an undecryptable-message indicator for that message and SHALL NOT render arbitrary or partial plaintext.

### Requirement 14: Scope-Driven Action Visibility

**User Story:** As a security-conscious finance manager, I want the app to hide or disable actions I am not permitted to perform, so that the interface mirrors my server-side privileges and I am not offered actions that will be denied.

#### Acceptance Criteria

1. WHERE the Active_Tenant_Context's scopes do not include the Operation_Scope required for an action, THE Web_App SHALL present that action as a disabled or hidden Scope_Gated_Action.
2. WHERE the Active_Tenant_Context's scopes include the Operation_Scope required for an action, THE Web_App SHALL present that action as enabled.
3. WHEN the set of scopes for the Active_Tenant_Context changes, THE Web_App SHALL re-evaluate the visibility and enabled state of every Scope_Gated_Action.
4. THE Web_App SHALL treat Scope_Gated_Action visibility as a usability mirror of server-side authorization and SHALL continue to handle an Authorization_Error returned by the API for any operation that is nonetheless attempted.

### Requirement 15: UI-Spec Visual Fidelity

**User Story:** As a user, I want the dashboard to look and behave like the Stripe-style design system defined in the UI spec, so that the product feels consistent, high-density, and legible.

#### Acceptance Criteria

1. THE Web_App SHALL apply the Design_Tokens from ui-spec §1: background `#F7F9FC`, surface `#FFFFFF`, primary text `#1A1F36`, secondary text `#4F566B`, accent `#635BFF`, and 1px borders `#E3E8EE`.
2. THE Web_App SHALL render UI text in Inter and render financial figures, identifiers, and code in a monospace face with `tabular-nums` enabled.
3. THE Web_App SHALL render the dashboard shell as a fixed 240px-wide sidebar with a fluid main content area and SHALL navigate between views without a full global page reload.
4. THE Web_App SHALL restrict semantic status colors (green `#00D924`, red `#FF2C3C`, yellow `#FFB020`) to status indicators and SHALL use the accent color `#635BFF` for primary actions and active states.

### Requirement 16: Marketing / Branding Landing Site

**User Story:** As a prospective customer, I want a compelling public landing site, so that I can understand the product before signing in.

#### Acceptance Criteria

1. THE Marketing_Site SHALL present a high-contrast hero section with a dark-mode header transitioning into a mesh-gradient background and large, track-tight typography, per ui-spec §4.
2. THE Marketing_Site SHALL present an interactive bento grid that showcases the OCR, AI routing, and Chat Bridge capabilities using CSS animations.
3. THE Marketing_Site SHALL present a dark-mode code-snippet block demonstrating how the GraphQL API connects.
4. THE Marketing_Site SHALL be served as a public route that is accessible to anonymous users on the public internet and does not require an Auth_Session.
