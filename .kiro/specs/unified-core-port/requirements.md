# Requirements Document

## Introduction

This document specifies the requirements for the **Unified Core Port** — the consolidation of the two backend services (`apps/api`, the FastAPI/Strawberry inbound adapter, and `apps/ledger`, the tonic gRPC core stub) into a **single Rust binary** in a new workspace member `apps/core`, built on **axum** (HTTP/WebSocket), **SeaORM** (PostgreSQL), and **async-graphql** (the GraphQL perimeter), with the AI copilot reimplemented on the same-org DSPy-shaped Rust library **`dsir`** (crates.io `dsir = "0.1.1"`, exact-pinned).

The port is a like-for-like perimeter replacement under a **bit-exact wire-parity mandate**: every client-visible byte of contract that `apps/web` and other clients integrate against — the GraphQL SDL, error extension codes, monetary string rendering, timestamp rendering, `/ws/chat` frame shapes, JWT claim semantics — must be indistinguishable from the reference Python implementation. Golden fixtures are captured from the Python app *before* any deletion (Phase 1) and become merge-gate contract tests.

Two structural upgrades ride along with the port:

1. **The native CQRS write path.** Today no code implements PRD §5's event loop: Python forwards gRPC to a Rust validation stub that never touches the database. The unified binary implements the real commit natively — event append with optimistic concurrency plus projection updates inside one transaction.
2. **Migration re-baseline.** Alembic's two versioned sets are replaced by two independent `sea-orm-migration` sets reproducing the identical head DDL, extended with the runtime tables that were previously unversioned (`tenant_documents`, `ai_*`, audit, automation). This is acceptable only because the platform is pre-production (v0.1; no deployed databases carry an `alembic_version` history).

### Non-Goals

- **No frontend changes** beyond the one-line `DEFAULT_GRAPHQL_URL` env-ization at cutover.
- **No new GraphQL operations** — the served surface is exactly the 15 fields of the reference schema.
- **No prompt optimization campaigns** — dsir optimizers (`BootstrapFewShot`, `MIPROv2`, …) are available but out of scope for parity; the eval harness runs scripted determinism scenarios only.
- **No removal of `packages/ui`, `packages/config`, or `apps/web`.**

## Glossary

- **Core**: The new unified Rust binary (`apps/core`, package `@finops/core`) that replaces `apps/api` and `apps/ledger`.
- **Wire Parity**: Byte-level equivalence of externally observable behavior (SDL, JSON responses, error codes, frames, headers) between Core and the Python reference.
- **Golden Fixtures**: Request/response pairs, SDL snapshot, WS transcripts, and SAS samples captured from the running Python app during Phase 1 and stored under `apps/core/tests/golden/`.
- **Parity Harness**: The Rust test utility that replays Golden Fixtures against Core and diffs JSON responses modulo seeded UUIDs/clock values.
- **Monetary_String**: A string-encoded exact decimal with exactly four fractional digits (e.g. `"1200.0000"`), never routed through a binary float.
- **Tenant_Scoped_Connection**: A pooled PostgreSQL connection whose transaction runs under `SET LOCAL search_path = <schema>` so unqualified table names resolve into one tenant's schema alone.
- **CommandGate**: The single mutation seam through which every ledger effect flows (including copilot acceptances), enforcing scopes and writing audit records.
- **TestCompletionModel**: dsir's built-in scripted LM (`LMClient::Test`) used as the deterministic `Mock_LM` equivalent.
- **Append-Only Trigger**: The `events_append_only` BEFORE UPDATE OR DELETE trigger plus TRUNCATE revoke enforced on the tenant `events` table.

## Requirements

### Requirement 1: Fail-Fast Environment Configuration

**User Story:** As a platform engineer, I want all connection and provider configuration read from the environment with fail-fast validation, so that the Core never starts half-configured.

#### Acceptance Criteria

1. THE Core SHALL read every configuration value from environment variables and SHALL NOT contain a hardcoded credential literal in source.
2. WHEN any of `GLOBAL_CATALOG_{HOST,PORT,DB,USER,PASSWORD}` or `TENANT_POOL_{HOST,PORT,DB,USER,PASSWORD}` is absent or empty at startup, THE Core SHALL refuse to start naming the *first* offending variable in `{PREFIX}_{SUFFIX}` order, and SHALL NOT open a partially configured pool.
3. THE Core SHALL validate both target prefixes completely before opening either connection pool.
4. WHEN `JWT_SIGNING_SECRET` is absent at token-verification time, THE Core SHALL surface a server-misconfiguration failure (HTTP 500 class), not a client-authentication failure.
5. THE dev-server path SHALL load a `.env` file via the turbo shim (`--env-file` equivalent) without changing program behavior when the file is absent.

### Requirement 2: LM Backend Configuration (dsir)

**User Story:** As an operator, I want the copilot's language-model binding selected by environment, so the same binary serves mock-deterministic and Azure-backed deployments.

#### Acceptance Criteria

1. THE Core SHALL select the copilot LM via `COPILOT_LM_PROVIDER` (`"azure_openai"` | `"mock"`).
2. WHEN the provider is `"azure_openai"` and any of `AZURE_OPENAI_ENDPOINT`, `AZURE_OPENAI_API_KEY`, `AZURE_OPENAI_DEPLOYMENT`, `AZURE_OPENAI_API_VERSION` is absent or empty, THE Core SHALL raise a configuration error naming that variable before any LM request is issued.
3. WHEN the provider is `"mock"`, THE Core SHALL bind a scripted dsir `TestCompletionModel` that performs no network I/O.
4. THE Core SHALL expose the LM only through the dsir module/settings abstraction so swapping providers changes no signature, module, or capability definition.
5. IF any credential value would be rendered in logs, traces, errors, or Debug output, THEN THE Core SHALL render parameter names only — credential values SHALL NEVER appear in any log, trace, record, or error message.

### Requirement 3: JWT Authentication & BOLA Boundary

**User Story:** As a security engineer, I want bearer-JWT verification and BOLA tenant-context resolution identical to the reference guard, so tokens behave identically across the port.

#### Acceptance Criteria

1. THE Core SHALL verify HS256 bearer tokens against `JWT_SIGNING_SECRET` with required `exp`; expired, malformed, missing-signature, or missing-exp tokens SHALL resolve no tenant context.
2. WHEN the token's `active_tenant_context` is not among its `tenant_mappings`, THE Core SHALL deny access (403/BOLA semantics) and never construct a context from an unmatched mapping.
3. THE Core SHALL select the FIRST matching mapping by `tenant_id` and never allow a later entry to override it.
4. THE resolved TenantContext SHALL carry `user_id` (from `sub`), `tenant_id`, `schema_name`, and `scopes`, taken solely from claims — never from client-supplied request fields.

### Requirement 4: GraphQL Perimeter Error Semantics

**User Story:** As a frontend engineer, I want authentication failures surfaced as GraphQL errors with stable extension codes, so the existing urql error classification keeps working.

#### Acceptance Criteria

1. IF authentication fails, THEN THE GraphQL context SHALL yield no tenant context and guarded operations SHALL return GraphQL errors — the HTTP layer SHALL NOT short-circuit with 401 for GraphQL routes.
2. THE Core SHALL enforce guards before resolver bodies: no tenant context ⇒ `UNAUTHENTICATED`; `tenantId` argument ≠ context tenant ⇒ `FORBIDDEN`; any missing required scope ⇒ `FORBIDDEN` (deny-by-default).
3. THE per-operation required-scope table SHALL be exactly: `getAccountBalances`, `getTransactionLedger`, `getPrivateDocumentUrl` ⇒ `ledger:read`; `bookManualJournalEntry` ⇒ `ledger:write`; `overrideAiReconciliation` ⇒ `invoice:approve`.
4. `GET /health` SHALL be the only unauthenticated route, returning the reference liveness body.

### Requirement 5: Bit-Exact Wire Compatibility

**User Story:** As a client owner, I want the served contract bit-identical to the reference implementation, so no client change is required at cutover.

#### Acceptance Criteria

1. THE served GraphQL SDL SHALL equal the captured Strawberry SDL snapshot field-for-field, including all 15 operations (5 perimeter + 10 copilot), input/output type shapes, `String`-typed monetary fields, and the `UUID`/`JSON` scalars.
2. GraphQL error extensions SHALL use exactly the codes `UNAUTHENTICATED`, `FORBIDDEN`, `BAD_USER_INPUT` in the same situations as the reference implementation.
3. THE GraphQL endpoint SHALL accept both POST bodies and GET requests with query-string variables (urql v5 GET queries) for query operations.
4. All monetary values SHALL render as Monetary_Strings with exactly four fractional digits and SHALL never pass through a binary float anywhere in the pipeline.
5. Timestamp strings SHALL match Python `datetime.isoformat()` rendering (e.g. `2026-01-20T12:00:00+00:00`), including the `+00:00` offset form.

### Requirement 6: Tenant Data Plane Isolation

**User Story:** As a security engineer, I want tier-driven tenant routing with absolute schema isolation, so no cross-tenant data flow is possible.

#### Acceptance Criteria

1. WHEN a `STARTUP_POOL` tenant resolves, THE Core SHALL execute every statement on a pooled connection scoped by transaction-local `search_path` to exactly that tenant's `target_schema_name`.
2. WHEN an `ENTERPRISE_SILO` tenant resolves, THE Core SHALL route to a dedicated cached engine keyed by the tenant's `db_connection_string`; a null/empty DSN SHALL yield a routing error and SHALL NEVER fall back to the shared pool.
3. IF `ctx.tenant_id` has no catalog row (or is not a UUID), THEN THE Core SHALL fail resolution and open no connection.
4. THE routing target SHALL derive solely from the stored catalog row (tier + routing fields) and `ctx.tenant_id` — no other client-supplied value may influence it.
5. Schema names SHALL pass a SQL-safe identifier grammar gate before reaching any SQL interpolation; names over 63 bytes or containing characters outside the grammar SHALL always be rejected.
6. Silo engines SHALL be bounded cached per DSN, mirroring the reference registry's cache semantics.

### Requirement 7: Reads (Balances & Ledger Page)

**User Story:** As a dashboard user, I want account balances and paginated ledger entries rendered exactly as today.

#### Acceptance Criteria

1. `getAccountBalances` SHALL return one entry per `chart_of_accounts` row with `balance` as a Monetary_String; an empty table SHALL yield an empty list, never an error.
2. `getTransactionLedger` SHALL reject negative `limit` or `offset` with a `BAD_USER_INPUT` GraphQL error raised *before* opening any connection or performing any read.
3. `getTransactionLedger` SHALL return the full `total_count` plus one page ordered by `(posted_at, id)` using LIMIT/OFFSET; WHEN `offset ≥ total_count`, the page SHALL be empty while `total_count` remains accurate.

### Requirement 8: Native Command Path (CQRS Write)

**User Story:** As a platform engineer, I want journal-entry commits implemented natively with event-sourcing semantics, replacing the gRPC hop.

#### Acceptance Criteria

1. `bookManualJournalEntry` SHALL serialize the entry into the event payload with line amounts copied **verbatim** as client-supplied strings (keys: `description`, `value_date`, `lines[].account_number|debit_amount|credit_amount`) — never parsed to float.
2. THE command handler SHALL append exactly one `events` row with `aggregate_type='LEDGER'`, a fresh `aggregate_id`, `version = expected_version + 1` starting from the stored stream state, enforcing optimistic concurrency via the `unique_aggregate_version` constraint as backstop.
3. THE valid `expected_version` range SHALL be `0..=i32::MAX - 1`; out-of-range values SHALL be rejected with a non-empty `error_details` and no state mutation.
4. IF any step fails (validation, concurrency conflict, deadline, storage error), THEN THE response SHALL be `success = false` with non-null non-empty `errorDetails`, `aggregateVersion = 0`, and the version counter SHALL NOT advance — the failure path mutates nothing.
5. Event append and projection updates (`chart_of_accounts`, `projected_ledger_entries`) SHALL share one database transaction.
6. THE `events` table SHALL remain append-only (trigger + TRUNCATE revoke preserved in the re-baselined migrations); no Core code path shall UPDATE or DELETE events.
7. `overrideAiReconciliation` SHALL record a `RECONCILIATION_OVERRIDE` command carrying `bank_transaction_id`, `matched_system_entity_id`, `override_reason`, acting `user_id`; it SHALL perform NO AI matching and SHALL return a `reconciled_at` timestamp regardless of success, degrading failures to `success = false`.

### Requirement 9: Document Vault

**User Story:** As a finance user, I want short-lived private document URLs with cross-tenant denial.

#### Acceptance Criteria

1. `getPrivateDocumentUrl` SHALL verify ownership through tenant-scoped visibility: a document owned by another tenant is invisible on the scoped connection and SHALL yield a `FORBIDDEN` GraphQL error with no URL issued.
2. THE minted SAS SHALL grant read-only access to exactly the single owning blob and expire exactly 15 minutes after issue.
3. THE SAS issuance SHALL prefer user-delegation-key (AAD) credentials and MAY fall back to account-key signing; both paths satisfy criteria 1–2.
4. Vault endpoint/account configuration SHALL come from `AZURE_STORAGE_ACCOUNT_{NAME,URL,KEY}` at issue time (never hardcoded).

### Requirement 10: Realtime Chat (`/ws/chat`)

**User Story:** As a messaging user, I want the WebSocket envelope protocol preserved with durable persistence and cross-instance fan-out.

#### Acceptance Criteria

1. `/ws/chat` SHALL accept the handshake and keep the socket open; each text frame parsed as JSON SHALL produce exactly one reply frame.
2. THE reply SHALL be `{"status":"routed","scope":"<scope>"}` iff `scope` ∈ {`bridge`,`dm`} and the scope-required routing key (`bridge`⇒`routing.tenant_id`, `dm`⇒`routing.recipient_user_id`) is present and non-empty; otherwise `{"status":"error","detail":"…"}` — the socket stays open in every case, including invalid JSON.
3. THE acting identity (sender/tenant/scopes) SHALL derive ONLY from the envelope's `authentication_token` through the shared auth guard, never from client-supplied envelope fields.
4. THE durable record (`internal_dms` / `bridge_messages`) SHALL persist BEFORE publish/delivery; rejected (unauthenticated/invalid) messages SHALL persist nothing and produce no delivery.
5. DM ciphertext SHALL be stored verbatim and never decrypted, transformed, or logged in plaintext.
6. Cross-instance fan-out SHALL use Redis pub/sub with channel keys derived order-independently: DM topic `chat:dm:<lo>:<hi>` (participants sorted ascending) and bridge topic `chat:bridge:<tenant_id>`.

### Requirement 11: Copilot Advisory-Only Invariants (dsir port)

**User Story:** As a controller, I want AI capabilities that can advise but never mutate the ledger except through the single gate.

#### Acceptance Criteria

1. Producing a suggestion SHALL derive solely from the acting tenant's grounding context and the user request, persist status `PENDING`, write an `AI_Action_Audit_Record` **before** any advisory output is persisted or returned, and SHALL never write `events`, `chart_of_accounts`, or `projected_ledger_entries` nor submit a command as a side effect.
2. IF the audit store is unavailable or grounding cannot be assembled, THEN no advisory output SHALL be produced (fail-closed propagation).
3. Accepting a `JOURNAL_ENTRY` suggestion SHALL reach the ledger only through the CommandGate under the accepting user's context, which enforces `ledger:write` and audits the submission; monetary fields cross as Monetary_Strings.
4. Model outputs failing structural validation SHALL produce no persisted advisory record (fail-closed parsing).
5. Under the scripted TestCompletionModel, identical scripts SHALL produce identical suggestion/reconciliation/chat sequences (determinism).

### Requirement 12: Migrations Re-Baseline (SeaORM)

**User Story:** As a platform engineer, I want SeaORM-owned migrations reproducing the exact current DDL, so fresh environments match the Alembic-built ones.

#### Acceptance Criteria

1. THE Core SHALL own two independently invocable sea-orm-migration sets — `global_catalog` and `tenant_template` — applied by name, with the template set applicable into arbitrary schemas/databases.
2. WHEN both sets are applied to empty targets, THE resulting DDL SHALL equal the Alembic-head DDL for all previously-versioned objects (catalog tables/enums/indexes; `events`, `chart_of_accounts`, `projected_ledger_entries`, `bridge_messages`; append-only trigger function, trigger, and TRUNCATE revoke), verified by a schema-diff test against an Alembic-migrated reference database.
3. THE tenant_template set SHALL additionally create the previously-unversioned runtime tables: `tenant_documents`, `ai_suggestions`, `ai_reconciliation_proposals`, `ai_chat_sessions`, `ai_chat_turns`, `ai_action_audit_records`, `ai_automation_definitions`, `ai_automation_runs`.
4. Re-invoking an upgrade-to-head SHALL be a success no-op; provisioning SHALL mark a tenant provisioned only after its storage and template fully exist, and partial failure SHALL leave it unmarked.

### Requirement 13: Wire-Level Contract Capture & Parity Gate

**User Story:** As a reviewer, I want machine-checked proof that the port preserves the wire contract, so merges cannot drift.

#### Acceptance Criteria

1. Golden Fixtures SHALL be captured from the running Python reference (SDL snapshot; request/response pairs for all 15 operations including UNAUTHENTICATED/FORBIDDEN/BAD_USER_INPUT cases; `/ws/chat` frame transcripts; money/timestamp rendering samples) BEFORE any Python code is removed.
2. THE Parity Harness SHALL replay Golden Fixture requests against Core and require byte-equal JSON modulo explicitly-seeded volatile values (UUIDs, clock).
3. EVERY phase merge SHALL keep the cumulative parity suite green alongside `cargo clippy -- -D warnings` and the ported property suites.
