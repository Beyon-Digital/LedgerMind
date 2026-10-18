# Adaptive Accounting Workspace Requirements

## Introduction

This specification replaces the fixed Next.js dashboard with a separately
deployed Vite React workspace and extends the Rust core with the minimum
additive REST, persistence, and integration capabilities required for a modern
small-business accounting product. The existing GraphQL, `/ws/chat`, money,
ledger, authorization, and tenant-routing contracts remain regression guards.

The approved product scope includes self-service workspaces, tenant accounting
preferences, contacts and items, invoices and bills, payments, statement
imports and reconciliation, one-warehouse inventory, document delivery, and a
streamed human-approved AI copilot.

## Glossary

- **Workspace**: One LedgerMind tenant and its tenant-scoped schema.
- **Responsive_Surface**: A bottom drawer below 768px and an accessible dialog
  at or above 768px.
- **Entity_Option**: A searchable, permission-filtered foreign-key selection
  result containing an id, label, description, status, and optional metadata.
- **Base_Currency**: The single ISO-4217 currency used for every posted amount
  in a Workspace.
- **Commercial_Document**: An invoice, credit note, bill, or vendor credit.
- **Posted_Document**: A Commercial_Document whose accounting effects have been
  committed and may only be corrected by an explicit reversal document.
- **Inventory_Item**: A catalog item whose quantity and weighted-average cost
  are tracked in the Workspace's one default warehouse.
- **Bank_Import**: One CSV, OFX, or QFX statement ingestion and its mapping,
  duplicate review, and imported Bank_Transactions.
- **Provider_Connection**: A tenant-owned Stripe or Razorpay merchant account
  authorized for LedgerMind without exposing credentials to the browser.
- **Copilot_Run**: One durable, streamed assistant response and its tool calls.
- **Write_Proposal**: A Copilot tool call that cannot execute until a human
  reviews and approves it.
- **Monetary_String**: A decimal JSON string rendered with exactly four
  fractional digits and never represented by a binary float.

## Functional requirements

### R1 — Adaptive application foundation

**User story:** As a user, I want the same accounting workspace to remain
clear and usable on phone, tablet, and desktop.

1. WHEN the web application starts, THE SYSTEM SHALL load runtime API,
   websocket, and OIDC configuration before rendering authenticated routes.
2. WHEN viewport width is below 768px, THE SYSTEM SHALL show a compact top bar,
   five-item bottom navigation, and full-screen Copilot route.
3. WHEN viewport width is 768–1199px, THE SYSTEM SHALL show an icon rail and a
   right-side Copilot overlay.
4. WHEN viewport width is 1200px or greater, THE SYSTEM SHALL show a persistent
   navigation rail/sidebar and docked Copilot panel without covering content.
5. WHEN a lightweight modal interaction opens below 768px, THE SYSTEM SHALL use
   a keyboard-safe bottom drawer; at or above 768px it SHALL use a dialog.
6. WHEN the user chooses light, dark, or system theme, THE SYSTEM SHALL persist
   the choice and apply it before the first painted application frame.

### R2 — Searchable foreign-key selection

**User story:** As a user entering accounting data, I want to find related
records by name and context instead of remembering identifiers.

1. WHEN an entity field opens, THE SYSTEM SHALL show a Responsive_Surface with
   a focused search field, recent results, current selection, and clear loading,
   empty, and error states.
2. WHEN the user enters a search term, THE SYSTEM SHALL debounce requests and
   return only authorized active Entity_Options for the requested entity kind.
3. WHEN more results exist, THE SYSTEM SHALL request the next cursor without
   duplicating or reordering already displayed options.
4. WHEN quick-create is allowed, THE SYSTEM SHALL create the entity within the
   same Responsive_Surface and return with the new entity selected.
5. IF the selected entity becomes inactive, THEN THE SYSTEM SHALL retain its
   label, mark it inactive, and prevent new posting until a valid replacement is
   selected.

### R3 — Self-service workspace provisioning

**User story:** As a newly authenticated owner, I want to create a business
workspace and begin accounting without operator intervention.

1. WHEN an authenticated identity with no assignment submits valid organization
   and accounting defaults with an idempotency key, THE SYSTEM SHALL create one
   retryable provisioning record.
2. WHEN provisioning succeeds, THE SYSTEM SHALL create the tenant schema, seed
   service or retail accounts, persist preferences, bind the canonical identity
   as COMPANY_OWNER, and expose the Workspace through `/auth/tenants`.
3. IF provisioning fails before activation, THEN THE SYSTEM SHALL keep the
   Workspace undiscoverable, store a non-secret failure reason, and allow the
   same idempotency key to resume without duplicating a tenant or schema.
4. WHEN a Workspace has its first posted transaction, THE SYSTEM SHALL prevent
   changes to Base_Currency.
5. WHEN an invitation is accepted by its intended authenticated identity, THE
   SYSTEM SHALL create at most one assignment with the invitation's role and
   scopes.

### R4 — Commercial accounting

**User story:** As a small business, I want customers, vendors, items, invoices,
bills, credits, and payments to produce an exact auditable ledger.

1. WHEN a user creates or updates a contact or catalog item, THE SYSTEM SHALL
   validate tenant-unique business identifiers and preserve optimistic version.
2. WHEN an invoice is issued, THE SYSTEM SHALL atomically post receivable,
   revenue, tax, and applicable inventory/COGS effects and allocate a fiscal-year
   document number.
3. WHEN a bill is approved, THE SYSTEM SHALL atomically post payable, expense or
   inventory, and recoverable-tax effects.
4. WHEN a payment is recorded, THE SYSTEM SHALL reject allocations above the
   outstanding amount and atomically post the accepted exact allocation.
5. WHEN a posted document needs correction, THE SYSTEM SHALL create a credit,
   vendor credit, or reversal and SHALL NOT mutate or delete the original post.
6. IF optimistic version is stale, THEN THE SYSTEM SHALL return conflict and
   SHALL NOT advance any aggregate version or ledger projection.

### R5 — Inventory costing

**User story:** As a product business, I want stock quantities and values to
stay synchronized with purchases and sales.

1. WHEN stock is received, THE SYSTEM SHALL compute the new weighted-average
   unit cost using Decimal arithmetic and append an immutable movement.
2. WHEN a stock sale or issue would reduce on-hand quantity below zero, THE
   SYSTEM SHALL reject the posting and leave quantity, value, and ledger
   unchanged.
3. WHEN an inventory adjustment is approved, THE SYSTEM SHALL append a movement
   and post the exact inventory-versus-adjustment-account effect through the
   ledger commit path.
4. WHEN a credit note restocks a line, THE SYSTEM SHALL append a return movement;
   when restock is false it SHALL leave stock quantity unchanged.

### R6 — Statement import and reconciliation

**User story:** As a finance manager, I want to import bank statements and
reconcile transactions without duplicate postings.

1. WHEN a CSV, OFX, or QFX file is uploaded, THE SYSTEM SHALL validate its size
   and format and present a preview before importing transactions.
2. WHEN an import is confirmed, THE SYSTEM SHALL derive a stable fingerprint
   from account, provider identifier, date, exact amount, and normalized
   reference and SHALL mark duplicate rows instead of inserting them twice.
3. WHEN a bank transaction is reconciled, THE SYSTEM SHALL require the sum of
   matches and splits to equal the bank amount exactly before posting.
4. IF two users reconcile the same transaction concurrently, THEN exactly one
   SHALL succeed and the loser SHALL receive conflict without duplicate effects.

### R7 — Payments and document delivery

**User story:** As a business owner, I want customers to pay invoices online
and receive professional documents by email.

1. WHEN an owner connects Stripe or Razorpay, THE SYSTEM SHALL complete the
   provider-hosted authorization flow, encrypt tenant tokens at rest, and return
   only non-secret connection status to the browser.
2. WHEN a payment link is created, THE SYSTEM SHALL use the tenant's merchant
   account and Base_Currency and SHALL NOT route funds through a shared LedgerMind
   merchant balance.
3. WHEN a signed provider webhook is received more than once, THE SYSTEM SHALL
   process its accounting effect at most once and return a successful duplicate
   acknowledgement.
4. WHEN an invoice or credit note is rendered, THE SYSTEM SHALL create a
   deterministic PDF, store it in the media vault, and record its content hash.
5. WHEN a document email is requested, THE SYSTEM SHALL enqueue SMTP delivery,
   record queued/sent/failed attempts, and never expose SMTP credentials.

### R8 — Copilot conversations and models

**User story:** As a user, I want a continuous accounting assistant that can
explain records, show its work, and safely propose actions.

1. WHEN the Copilot opens, THE SYSTEM SHALL provide searchable conversation
   history, new/rename/archive actions, model selection, and Ask/Analyze/Act mode.
2. WHEN model metadata is requested, THE SYSTEM SHALL return only configured,
   tool-capable allowed models and SHALL keep provider credentials server-side.
3. WHEN a user starts a run, THE SYSTEM SHALL persist the user message before
   returning a run id and a reconnectable event stream URL.
4. WHILE a run is active, THE SYSTEM SHALL stream ordered progress, text deltas,
   tool status, approval requests, completion, or failure without exposing hidden
   chain-of-thought.
5. WHEN a client reconnects with the last event sequence, THE SYSTEM SHALL
   continue after that sequence without duplicating completed events.
6. WHEN a run is cancelled or its client disconnects before completion, THE
   SYSTEM SHALL stop provider work where possible and persist a terminal or
   resumable state.

### R9 — Human-approved Copilot tools

**User story:** As a finance manager, I want the assistant to automate routine
work without allowing it to silently change my books.

1. WHEN Ask or Analyze mode requests a permitted read tool, THE SYSTEM SHALL
   audit before dispatch and return a summarized tool result to the conversation.
2. WHEN Act mode requests a write tool, THE SYSTEM SHALL persist a Write_Proposal
   and SHALL NOT dispatch the mutation until a scoped user approves it.
3. WHEN a user approves a fresh Write_Proposal, THE SYSTEM SHALL revalidate
   scopes and expected versions, audit before dispatch, execute through the
   domain command path, and resume the assistant with the result.
4. WHEN a user rejects a Write_Proposal, THE SYSTEM SHALL persist the rejection
   and resume the assistant without executing the mutation.
5. IF a proposal is stale, unauthorized, or already resolved, THEN THE SYSTEM
   SHALL reject approval and leave domain state unchanged.

### R10 — Complete accounting product UX

**User story:** As a non-expert business user, I want an interface organized by
business tasks instead of database or accounting implementation details.

1. WHEN a user enters the application, THE SYSTEM SHALL show cash, receivables,
   payables, profit, overdue work, low stock, and reconciliation attention items.
2. WHEN the user navigates Sales, Purchases, Banking, Accounting, Inventory,
   Reports, Documents, Automations, Messages, or Settings, THE SYSTEM SHALL show
   real tenant data with loading, empty, failure, and permission-denied states.
3. WHEN a complex document is edited on mobile or desktop, THE SYSTEM SHALL use
   a full-page editor with draft preservation and sticky primary actions.
4. WHEN dense tabular data is viewed below 768px, THE SYSTEM SHALL render a
   compact list representation exposing the primary entity, status, amount, and
   date without requiring horizontal scrolling for the primary task.
5. WHEN a user invokes global search, THE SYSTEM SHALL search authorized pages,
   entities, and actions and support complete keyboard operation.

### R11 — Marketing and onboarding experience

**User story:** As a prospective user, I want to understand the product and
create a workspace from any device.

1. WHEN an anonymous visitor opens a public route, THE SYSTEM SHALL render a
   statically generated product page without loading authenticated providers.
2. WHEN the visitor chooses Create workspace, THE SYSTEM SHALL preserve the
   intended destination through sign-in and continue into onboarding.
3. WHEN onboarding is incomplete, THE SYSTEM SHALL show a resumable checklist
   instead of exposing an unusable empty accounting shell.

### R12 — Compatibility and security regression guards

1. WHEN existing GraphQL golden requests, websocket transcripts, or health
   checks run, THE SYSTEM SHALL CONTINUE TO return the frozen contract.
2. WHEN any REST endpoint is called without valid authentication or scope, THE
   SYSTEM SHALL CONTINUE TO return real 401 or 403 responses in the existing
   error envelope.
3. WHEN money or timestamps cross any new boundary, THE SYSTEM SHALL CONTINUE TO
   use `render::format_money` and `render::format_utc_isoformat` conventions.
4. WHEN tenant-scoped SQL executes, THE SYSTEM SHALL CONTINUE TO route through
   `db::routing` and the SQL-safe schema identifier gate.
5. WHEN a ledger-affecting Copilot action executes, THE SYSTEM SHALL CONTINUE TO
   pass through `copilot::command_gate` and `ledger::commit`.

## Non-functional requirements

- **N1 Accessibility:** New authenticated and public UI SHALL meet WCAG 2.1 AA,
  be keyboard complete, respect reduced motion, and expose chat/tool updates via
  non-interrupting live regions.
- **N2 Performance:** Cached entity searches SHALL render a result within 100ms;
  uncached first pages SHALL target p95 below 500ms excluding provider latency;
  interactive web bundles SHALL be route-split.
- **N3 Security:** Secrets SHALL remain backend-only, provider callbacks SHALL
  validate state/signatures, and logs SHALL exclude tokens, document contents,
  prompts marked sensitive, and raw payment payload secrets.
- **N4 Reliability:** Create/post/import/webhook/approval operations SHALL be
  idempotent and retry-safe; failures SHALL emit structured request, tenant,
  operation, and provider identifiers without secret values.
- **N5 Compatibility:** Existing GraphQL, websocket, health, exact-money, and
  tenant-isolation suites SHALL pass unchanged.

## Property-test map

1. Theme choice produces exactly one valid effective theme and never a flash-prone
   unthemed state — validates R1.6.
2. Entity pagination never duplicates ids and selection round-trips — validates
   R2.2–R2.4.
3. Repeated workspace idempotency keys create at most one tenant/schema — validates
   R3.1–R3.3.
4. Commercial postings balance debits and credits for arbitrary valid line sets —
   validates R4.2–R4.5.
5. Weighted-average inventory value is exact and quantity never becomes negative —
   validates R5.1–R5.4.
6. Reimporting arbitrary statement rows produces no duplicate accepted transaction —
   validates R6.2.
7. Arbitrary reconciliation splits succeed iff their exact sum equals the bank amount —
   validates R6.3.
8. Replayed provider events produce at most one payment effect — validates R7.3.
9. Copilot event sequences are ordered, resumable, and terminal exactly once — validates
   R8.3–R8.6.
10. Write tools cannot dispatch before a single fresh authorized approval — validates
    R9.2–R9.5.
11. Every Monetary_String round-trips through API and UI without binary float — validates
    R4–R7 and R12.3.
12. Any generated safe tenant schema remains isolated from every other tenant — validates
    R12.4.

## Resolved analysis

- Workspace creation is pre-tenant authenticated and uses a retryable provisioning
  state because no self-service endpoint exists today.
- Transaction-level multi-currency is excluded; provider payment links use Base_Currency.
- Complex editors are pages, while drawers/dialogs are reserved for bounded tasks.
- Stripe and Razorpay are tenant-owned connections; Razorpay availability is
  configuration-gated because partner approval is external.
- Negative inventory is blocked rather than corrected later.
- Historical golden schema inputs remain immutable; additive tables receive separate
  extension assertions.

## 18 October 2026 — Copilot workspace continuation

The [canonical implementation handoff](../../../docs/engineering/desktop-workspace/handoff.html) records the current continuation and acceptance criteria (R-03, R-04).

WHEN a user enters the app, THE workspace SHALL open Copilot with primary accounting destinations at the top of one sidebar. WHEN the active workspace changes, THE client SHALL clear unsent chat and tax context and reject late results from the previous workspace.
