# Implementation Plan: API GraphQL and Realtime

## Overview

This plan turns the Python `apps/api` (FastAPI / `uv`) perimeter from the `finops-platform-scaffold` stubs into the **real, data-backed** GraphQL surface and the **real, Redis-fanned-out** WebSocket realtime layer, built bottom-up inside the existing service following the design's module layout. The sequence is: (1) add the `redis`/`azure-storage-blob`/`azure-identity` dependencies and create the `graphql/`, `vault/`, and `realtime/` packages; (2) the RBAC scope guard (`graphql/permissions.py`) and the exact-decimal money boundary (`graphql/money.py`); (3) the tenant-scoped read resolvers (`graphql/resolvers_read.py`); (4) the gRPC mutation + override-perimeter resolvers (`graphql/resolvers_command.py`); (5) the Secure Document Vault (`vault/document_vault.py`); (6) the realtime models + channel key + fan-out infrastructure (`realtime/models.py`, `realtime/hub.py`); (7) the authentication/validation/handlers of the `Realtime_Hub`; and finally (8) wiring the resolvers behind the RBAC guard into the existing Strawberry schema and replacing the `/ws/chat` echo stub with the real hub, so nothing is orphaned.

The implementation language is **Python** (the design specifies it), managed by `uv`. This spec **reuses unchanged** the scaffold's `Auth_Guard`/`TenantContext` (`auth.py`), the `TenantContextRequired` BOLA field permission and string-typed monetary GraphQL types (`graphql_schema.py`), the resilient `gRPC_Client` with its 5-second `Commit_Timeout`/transport handling (`ledger_client.py`), the scaffold's `route_chat_envelope` envelope validation (`ws_chat.py`), and spec-1's `Connection_Resolver` (`db/connection_resolver.py`, `resolve_connection`). It **creates no schemas or migrations**: `chart_of_accounts`, `projected_ledger_entries`, `bridge_messages`, `internal_dms`, and the assumed read-only `Document_Registry` (`tenant_documents`) are owned by spec 1 and only read/written here; DB-backed tests apply them through the spec-1 template in ephemeral-PostgreSQL fixtures.

Money is handled exclusively as exact `Decimal` / `Monetary_String` over `NUMERIC(28,4)` — never binary float. Authorization is defense-in-depth: the BOLA tenant boundary (`TenantContextRequired`) **and** the RBAC scope check (`ScopeRequired`) must both pass, deny-by-default, before any resolver body runs. Testing follows the design's strategy: fast in-process property tests (Hypothesis, min 100 iterations) for pure logic and DB/Redis-backed property tests against an ephemeral PostgreSQL (Testcontainers or a CI service container) and a fake/containerized broker, plus EXAMPLE/EDGE_CASE/SMOKE/INTEGRATION coverage. Each of the 18 correctness properties maps to a single property-based test placed close to the implementation it validates.

## Tasks

- [x] 1. Add the realtime/vault toolchain to `apps/api` and scaffold the packages
  - [x] 1.1 Add the new dependencies and create the `graphql`/`vault`/`realtime` packages
    - Add `redis>=5.0` (uses `redis.asyncio`), `azure-storage-blob>=12.19`, and `azure-identity>=1.16` to `apps/api/pyproject.toml` project deps; `strawberry-graphql`, `fastapi`, `uvicorn`, `websockets`, `grpcio`, `sqlalchemy[asyncio]`, `asyncpg`, `pyjwt`, `hypothesis`, and `testcontainers[postgresql]` are already present from prior specs
    - Create the `src/finops_api/graphql/`, `src/finops_api/vault/`, and `src/finops_api/realtime/` packages each with an empty `__init__.py`; sync the `uv` lockfile
    - _Requirements: 6.3, 11.1_

  - [x] 1.2 Write SMOKE test for the new client imports
    - **SMOKE**: `redis.asyncio`, `azure.storage.blob`, and `azure.identity` import cleanly in the `apps/api` environment without contacting any external endpoint, and the three new packages are importable
    - _Requirements: 6.3, 11.1_

- [x] 2. Implement the RBAC scope guard and the exact-decimal money boundary
  - [x] 2.1 Implement `graphql/permissions.py` (`ScopeRequired`, `REQUIRED_SCOPES`)
    - Implement `ScopeRequired(strawberry.BasePermission)` whose `__init__(*required_scopes)` stores the required `Operation_Scope`s as an immutable per-instance tuple, and whose `has_permission(source, info, **kwargs)` reads the resolved `TenantContext` from `info.context` and returns `True` iff every required scope is present in `TenantContext.scopes`, otherwise raising an `Authorization_Error` (`GraphQLError`, code `FORBIDDEN`) so the resolver body never runs and no domain data is returned; hold no request-scoped mutable state (concurrency-safe, mirroring `TenantContextRequired`)
    - Declare the `REQUIRED_SCOPES` table binding `getAccountBalances`/`getTransactionLedger`/`getPrivateDocumentUrl` → `("ledger:read",)`, `bookManualJournalEntry` → `("ledger:write",)`, `overrideAiReconciliation` → `("invoice:approve",)`
    - _Requirements: 1.1, 1.2, 1.3, 1.4, 1.5_

  - [x] 2.2 Implement `graphql/money.py` (`format_money`)
    - Implement `format_money(value: Decimal) -> str` returning `str(value.quantize(Decimal("0.0001")))` — exactly four fractional digits, value-preserving across the full `NUMERIC(28,4)` magnitude range and both signs; never construct from or route through `float`; pure, no I/O
    - _Requirements: 2.3, 3.3, 12.1, 12.2_

  - [x] 2.3 Write property test for deny-by-default RBAC scope enforcement
    - **# Feature: api-graphql-and-realtime, Property 1: RBAC is deny-by-default and permits iff scopes are satisfied** — fast (no DB, no network); for any required-scope set `R` and any `TenantContext.scopes` set `S`, `ScopeRequired(*R).has_permission` returns `True` iff `R ⊆ S`, and otherwise raises an `Authorization_Error` with the resolver body never invoked and no data returned (Hypothesis, ≥100 iterations)
    - **Validates: Requirements 1.2, 1.3, 1.4, 1.5**

  - [x] 2.4 Write property test for the BOLA tenant boundary
    - **# Feature: api-graphql-and-realtime, Property 2: BOLA boundary holds for every operation** — fast; for any `tenantId` argument `t` and any `TenantContext.tenant_id` `c`, the operation proceeds to its resolver iff `t == c`, and when `t != c` an `Authorization_Error` is returned with the resolver body never invoked (Hypothesis, ≥100 iterations)
    - **Validates: Requirements 1.6**

  - [x] 2.5 Write property test for exact-decimal money passthrough
    - **# Feature: api-graphql-and-realtime, Property 3: Exact-decimal money passthrough** — fast; for any `Decimal` across the `NUMERIC(28,4)` domain (up to 24 integer digits, 4 fractional digits, both signs, extreme magnitudes), `format_money(d)` equals `d` quantized to exactly four fractional digits with no value drawn through a binary float (Hypothesis, ≥100 iterations)
    - **Validates: Requirements 2.3, 3.3, 12.1, 12.2**

  - [x] 2.6 Write EXAMPLE test for the required-scope table and money typing
    - **EXAMPLE**: `REQUIRED_SCOPES` binds the documented scope to each of the five operations (1.1); the GraphQL schema keeps every monetary field (`AccountBalance.balance`, `LedgerEntry.debits`, `LedgerEntry.credits`) typed as `String` (12.1)
    - _Requirements: 1.1, 12.1_

- [ ] 3. Implement the tenant-scoped read resolvers
  - [x] 3.1 Implement `graphql/resolvers_read.py` (`resolve_account_balances`, `resolve_transaction_ledger`)
    - Implement `resolve_account_balances(ctx)` obtaining a tenant-scoped `AsyncConnection` via `resolve_connection(registry, catalog, ctx)`, selecting `id, account_number, account_name, current_balance` from `chart_of_accounts`, and mapping each row to `AccountBalance{accountId, accountNumber, accountName, balance=format_money(current_balance)}`; an empty table returns an empty list, never an error
    - Implement `resolve_transaction_ledger(ctx, limit, offset)` that raises a validation error when `limit < 0` or `offset < 0` before any read; otherwise computes `totalCount` via `SELECT count(*)`, fetches the page from `projected_ledger_entries` with a stable `ORDER BY (posted_at, id)` then `LIMIT/OFFSET`, maps each row to `LedgerEntry{id, postedAt, description, debits=format_money(debit_amount), credits=format_money(credit_amount)}`, and returns `LedgerResult{totalCount, entries}` (empty `entries` with accurate `totalCount` when `offset >= totalCount`); all reads run inside the tenant-scoped connection so no other tenant's rows are visible
    - _Requirements: 2.1, 2.2, 2.4, 2.5, 3.1, 3.2, 3.3, 3.4, 3.5, 3.6, 3.7_

  - [ ] 3.2 Write property test for negative pagination rejection
    - **# Feature: api-graphql-and-realtime, Property 7: Negative pagination arguments are rejected** — fast (read path stubbed/spied); for any `limit < 0` or `offset < 0`, `resolve_transaction_ledger` raises a validation error and performs no read of `projected_ledger_entries` (Hypothesis, ≥100 iterations)
    - **Validates: Requirements 3.7**

  - [ ] 3.3 Write property test for tenant-scoped read isolation and faithful mapping
    - **# Feature: api-graphql-and-realtime, Property 4: Tenant-scoped read isolation and faithful mapping** — DB-backed (tables applied via the spec-1 template, two tenants seeded); for any two distinct tenants A and B with arbitrary `chart_of_accounts`/`projected_ledger_entries` rows, a read resolver invoked for A returns exactly A's rows (never B's) with each object mapped field-for-field and every monetary field rendered exactly by `format_money` (Hypothesis, ≥100 iterations)
    - **Validates: Requirements 2.2, 2.4, 3.4**

  - [ ] 3.4 Write property test for pagination correctness and stability
    - **# Feature: api-graphql-and-realtime, Property 6: Pagination correctness and stability** — DB-backed; for any set of `projected_ledger_entries` rows and any non-negative `(limit, offset)`, `getTransactionLedger` returns `totalCount` equal to the tenant's row count and `entries` equal to positions `[offset, offset+limit)` of the `(posted_at, id)`-ordered result (empty when `offset >= totalCount`), and two invocations with identical arguments over an unchanged data set return identical pages (Hypothesis, ≥100 iterations)
    - **Validates: Requirements 3.2, 3.5, 3.6**

  - [ ] 3.5 Write EDGE_CASE test for the empty chart of accounts
    - **EDGE_CASE**: when the requesting tenant's `chart_of_accounts` contains no rows, `resolve_account_balances` returns an empty list rather than raising an error (2.5)
    - _Requirements: 2.5_

- [ ] 4. Checkpoint - RBAC, money, and tenant-scoped read resolvers
  - Ensure all tests pass, ask the user if questions arise.

- [ ] 5. Implement the gRPC mutation and override-perimeter resolvers
  - [x] 5.1 Implement `graphql/resolvers_command.py` (`resolve_book_manual_journal_entry`, `resolve_override_ai_reconciliation`)
    - Implement `resolve_book_manual_journal_entry(ctx, input)` serializing `input` into `raw_json_payload` with each line `debit_amount`/`credit_amount` copied **verbatim** as strings (no float parse), invoking `commit_transaction(command_type="BOOK_JOURNAL_ENTRY", tenant_id=ctx.tenant_id, user_id=ctx.user_id, ...)` from `ledger_client.py`, and mapping `LedgerCommitResult` → `TransactionStatus` (`success=is_success`, `aggregateVersion=dynamic_version`, `errorDetails=tracking_error` on failure / `null` on success); never raise for ledger rejection, the 5 s timeout, or transport failure — each yields `success=false` with non-null `errorDetails` (the reused client already enforces the deadline/transport handling)
    - Implement `resolve_override_ai_reconciliation(ctx, input)` performing validation/authorization only (scope + BOLA enforced by the guards), then recording/forwarding a `RECONCILIATION_OVERRIDE` command carrying `bankTransactionId`, `matchedSystemEntityId`, `overrideReason`, and `ctx.user_id`, returning `ReconciliationStatus(success=true, reconciledAt=...)`; a recording/forwarding failure returns `success=false` rather than raising; perform no AI matching (deferred to spec 5)
    - _Requirements: 4.1, 4.2, 4.3, 4.4, 4.5, 4.6, 5.1, 5.2, 5.3, 5.4, 5.5, 12.3_

  - [x] 5.2 Write property test for gRPC forwarding and response mapping
    - **# Feature: api-graphql-and-realtime, Property 5: gRPC forwarding and response mapping** — fast (mocked `commit_transaction`); for any authorized journal-entry input and any `CommitTransactionResponse`, `bookManualJournalEntry` forwards a request whose `command_type = "BOOK_JOURNAL_ENTRY"`, `tenant_id = ctx.tenant_id`, `user_id = ctx.user_id`, and whose `raw_json_payload` carries every line `debitAmount`/`creditAmount` byte-identical to the input strings (no float parse), and maps the response so `success = is_success`, `aggregateVersion = dynamic_version`, and `errorDetails = tracking_error` on failure / `null` on success (Hypothesis, ≥100 iterations)
    - **Validates: Requirements 4.1, 4.2, 4.3, 4.6, 12.3**

  - [x] 5.3 Write EXAMPLE tests for the mutation failure paths and override perimeter
    - **EXAMPLE**: the gRPC deadline path yields `success=false` with non-null `errorDetails` (4.4); a gRPC transport failure yields a graceful `success=false` result rather than an unhandled exception (4.5); `overrideAiReconciliation` returns `{success:true, reconciledAt}` on success (5.3), performs validation/recording only with no AI matching (5.1, 5.5), and returns `success=false` when recording/forwarding fails (5.4)
    - _Requirements: 4.4, 4.5, 5.1, 5.3, 5.4, 5.5_

- [ ] 6. Checkpoint - gRPC mutation and override-perimeter resolvers
  - Ensure all tests pass, ask the user if questions arise.

- [ ] 7. Implement the Secure Document Vault
  - [x] 7.1 Implement `vault/document_vault.py` (`DocumentRecord`, `lookup_document`, `mint_read_sas`, `resolve_private_document_url`)
    - Implement the frozen `DocumentRecord{document_id, blob_container, blob_path}` and `lookup_document(ctx, document_id)` reading the assumed read-only `Document_Registry` (`tenant_documents`) through `resolve_connection(registry, catalog, ctx)`, returning the record iff a row for `document_id` exists in the requesting tenant's own scope else `None` (cross-tenant ids are invisible on the tenant-scoped connection → `None`)
    - Implement `mint_read_sas(record, *, now)` building a SAS with **read-only** permission (`BlobSasPermissions(read=True)` only — no write/delete/list), scoped to the single owning blob, with `expiry = now + 15 min`, preferring a user-delegation-key (AAD) SAS over an account-key SAS; and `resolve_private_document_url(ctx, document_id)` that raises an `Authorization_Error` (issuing no SAS or URL) when `lookup_document` returns `None`, otherwise returning `SecureUrlResult{documentId, authorizedUrl (embedding the SAS), expiresAt = now + 15 min}`
    - _Requirements: 6.1, 6.2, 6.3, 6.4, 6.5, 6.7_

  - [x] 7.2 Write property test for least-privilege, short-lived SAS issuance
    - **# Feature: api-graphql-and-realtime, Property 9: SAS is least-privilege and short-lived** — fast (faked blob/user-delegation client); for any owned document and any issue time `now`, the minted `SAS_Token` grants read-only permission to exactly the single owning blob (no write/delete/list, no other blob) and its expiry satisfies `expiresAt = now + 15 minutes` with the validity window no greater than 15 minutes (Hypothesis, ≥100 iterations)
    - **Validates: Requirements 6.3, 6.4, 6.5**

  - [x] 7.3 Write property test for cross-tenant document ownership denial
    - **# Feature: api-graphql-and-realtime, Property 8: Cross-tenant document ownership denial** — DB-backed (two tenants seeded into the `Document_Registry`); for any tenant and any `documentId` absent from that tenant's own registry scope (including documents owned by another tenant), `getPrivateDocumentUrl` raises an `Authorization_Error` and mints no `SAS_Token` or URL (Hypothesis, ≥100 iterations)
    - **Validates: Requirements 6.2, 6.7**

  - [x] 7.4 Write SMOKE test for private-access-only container access
    - **SMOKE**: the backing document container is configured private-access-only with no public access, so no blob is retrievable without a valid, unexpired SAS (6.6)
    - _Requirements: 6.6_

- [ ] 8. Checkpoint - Secure Document Vault
  - Ensure all tests pass, ask the user if questions arise.

- [x] 9. Implement the realtime models, channel key, and fan-out infrastructure
  - [x] 9.1 Implement `realtime/models.py` (typed `ChatEnvelope`)
    - Promote the scaffold's loosely-typed envelope into a validated `ChatEnvelope` carrying `action`, `scope`, `authentication_token`, `routing`, and `payload`, reusing the scaffold's scope/routing validation constants (`BRIDGE_SCOPE`/`DM_SCOPE`, `_SCOPE_ROUTING_KEY`) from `ws_chat.py`
    - _Requirements: 7.4, 7.5_

  - [x] 9.2 Implement `realtime/hub.py` channel key + transport infrastructure (`channel_key`, `ConnectionManager`, `RedisFanout`)
    - Implement `channel_key(user_id_a, user_id_b)` returning `"chat:dm:" + lo + ":" + hi` where `(lo, hi)` is the two UUID strings sorted ascending lexicographically — order-independent and injective on unordered pairs; pure, no I/O
    - Implement `ConnectionManager` (`register(user_id, ws, topics)`, `unregister(user_id, ws)`, `deliver_local(topic, message)`) tracking locally-held connections and their subscribed topics; and `RedisFanout` (`publish(topic, message)`, `subscribe(topic)`, `unsubscribe(topic)`) over `redis.asyncio` pub/sub, maintaining a subscription per relevant topic while a connection is open and completing publication without raising when no instance holds a subscriber
    - _Requirements: 9.1, 9.2, 9.3, 11.1, 11.2, 11.3, 11.6_

  - [x] 9.3 Write property test for deterministic, order-independent channel keys
    - **# Feature: api-graphql-and-realtime, Property 10: Channel key is deterministic, order-independent, and injective** — fast; for any two participant UUID strings `x` and `y`, `channel_key(x, y)` equals `chat:dm:<lo>:<hi>` with `(lo, hi)` sorted ascending, `channel_key(x, y) == channel_key(y, x)`, and distinct unordered pairs yield distinct keys (Hypothesis, ≥100 iterations)
    - **Validates: Requirements 9.1, 9.2, 9.3**

- [ ] 10. Implement the Realtime_Hub authentication, validation, and message handlers
  - [x] 10.1 Implement `realtime/hub.py` authentication, validation, and `handle_bridge`/`handle_dm` dispatch
    - Implement `authenticate_envelope(envelope)` decoding `envelope.authentication_token` through the existing `Auth_Guard` (`_resolve_tenant_context`) into a `TenantContext` and raising an authentication error (with no route/deliver/persist) when the token is missing/malformed/invalid; derive `sender_id`/`tenant_id`/`scopes` from that context, never from client-supplied identity fields
    - Implement the dispatch path that rejects (validation error, no side effects) an envelope whose `scope` is neither `"bridge"` nor `"dm"` or whose scope-required routing key is missing/empty; `handle_bridge` rejects with an `Authorization_Error` when `routing.tenant_id != ctx.tenant_id`, otherwise persists a `bridge_messages` row via `resolve_connection` (`sender_id = ctx.user_id`, `message_body`/`associated_entity_type`/`associated_entity_id` from the payload) **then** publishes on `chat:bridge:<tenant_id>` (a publish failure leaves the row intact); `handle_dm` rejects when `payload.encrypted_payload` is missing/empty, otherwise derives the `Channel_Key`, persists an `internal_dms` row (key, `ctx.user_id`, `recipient_user_id`, `encrypted_payload` stored **verbatim**) **before** publishing on the `Channel_Key` topic and attempting local delivery; never decrypt/transform the ciphertext and never log plaintext; persist the durable record before depending on delivery and persist nothing for rejected messages
    - _Requirements: 7.1, 7.2, 7.3, 7.4, 7.5, 8.1, 8.2, 8.3, 8.4, 8.5, 9.1, 10.1, 10.2, 10.3, 10.4, 11.1, 11.3, 11.4, 11.5, 11.7_

  - [ ] 10.2 Write property test that unauthenticated messages cause no side effects
    - **# Feature: api-graphql-and-realtime, Property 12: Unauthenticated messages cause no side effects** — fast (stubbed broker and persistence sink); for any envelope whose `authentication_token` is missing, malformed, or fails signature/expiry validation, the hub rejects it with an authentication error and performs no routing, delivery, or persistence (Hypothesis, ≥100 iterations)
    - **Validates: Requirements 7.2**

  - [ ] 10.3 Write property test for envelope scope/routing validation
    - **# Feature: api-graphql-and-realtime, Property 13: Envelope validation rejects bad scope/routing with no side effects** — fast; for any authenticated envelope whose `scope` is neither `"bridge"` nor `"dm"`, or whose scope-required routing key (`routing.tenant_id` for bridge, `routing.recipient_user_id` for dm) is absent/empty, or whose `dm` `payload.encrypted_payload` is empty, the hub rejects it with a validation error and performs no routing, delivery, or persistence (Hypothesis, ≥100 iterations)
    - **Validates: Requirements 7.4, 7.5, 10.4**

  - [ ] 10.4 Write property test that acting identity derives only from the authenticated context
    - **# Feature: api-graphql-and-realtime, Property 14: Acting identity derives only from the authenticated context** — fast; for any envelope including ones carrying adversarial client-supplied sender/identity fields, the `sender_id` and `tenant_id` the hub uses for routing and persistence equal the values resolved from the `authentication_token`'s `TenantContext`, never the client-supplied fields (Hypothesis, ≥100 iterations)
    - **Validates: Requirements 7.3**

  - [ ] 10.5 Write property test for cross-instance fan-out on the correct topic
    - **# Feature: api-graphql-and-realtime, Property 17: Cross-instance fan-out delivers on the correct topic** — fast (two in-process hubs over a fake broker); for any accepted message and any arrangement of subscribers across one or more hub instances sharing a broker, the hub publishes to the correct derived topic (the `Channel_Key` for a DM, `chat:bridge:<tenant_id>` for a bridge message) and every subscriber of that topic — local or remote — receives it, while publication with no subscriber completes without raising a delivery error (Hypothesis, ≥100 iterations)
    - **Validates: Requirements 8.4, 11.1, 11.3, 11.4, 11.6, 11.7**

  - [ ] 10.6 Write property test for persist-before-deliver ordering
    - **# Feature: api-graphql-and-realtime, Property 18: Persistence precedes delivery, and rejected messages persist nothing** — fast (instrumented sinks ordering persist vs publish/deliver); for any accepted (authenticated and valid) message the durable record is written before the message is published or delivered, and for any message that fails authentication or validation no durable record is written (Hypothesis, ≥100 iterations)
    - **Validates: Requirements 11.5**

  - [ ] 10.7 Write property test for verbatim DM ciphertext persistence
    - **# Feature: api-graphql-and-realtime, Property 11: DM ciphertext is persisted verbatim with no plaintext exposure** — DB-backed; for any `dm`-scoped envelope carrying a non-empty `payload.encrypted_payload`, the persisted `internal_dms` row has `encrypted_payload` byte-identical to the supplied value and `channel_key`/`sender_id`/`recipient_id` equal to the derived key, `ctx.user_id`, and `routing.recipient_user_id`; the server never decrypts/re-encrypts/transforms the ciphertext and never emits its plaintext to any log or store (Hypothesis, ≥100 iterations)
    - **Validates: Requirements 10.1, 10.2, 10.3**

  - [ ] 10.8 Write property test for bridge-message field persistence
    - **# Feature: api-graphql-and-realtime, Property 15: Bridge message persists the correct fields** — DB-backed; for any authenticated `bridge`-scoped envelope whose `routing.tenant_id` matches the context, the persisted `bridge_messages` row has `sender_id = ctx.user_id` and `message_body`/`associated_entity_type`/`associated_entity_id` equal to the envelope payload's corresponding fields (Hypothesis, ≥100 iterations)
    - **Validates: Requirements 8.2**

  - [ ] 10.9 Write property test for the bridge tenant boundary
    - **# Feature: api-graphql-and-realtime, Property 16: Bridge tenant boundary is enforced** — DB-backed; for any authenticated `bridge`-scoped envelope, the message is persisted and routed iff `routing.tenant_id == ctx.tenant_id`, and when they differ the hub returns an `Authorization_Error` and persists/routes nothing (Hypothesis, ≥100 iterations)
    - **Validates: Requirements 8.3**

  - [ ] 10.10 Write EDGE_CASE test for a Redis publish failure after a bridge insert
    - **EDGE_CASE**: when a `bridge_messages` insert succeeds but the subsequent `Redis_PubSub` publish fails, the hub leaves the persisted row intact and does not roll it back (8.5)
    - _Requirements: 8.5_

- [ ] 11. Checkpoint - Realtime_Hub authentication, persistence, and fan-out
  - Ensure all tests pass, ask the user if questions arise.

- [ ] 12. Wire the resolvers and the hub into the live perimeter
  - [ ] 12.1 Wire the real resolvers behind the RBAC guard into the Strawberry schema
    - In `graphql_schema.py`, replace each stub resolver body with a delegation to `resolve_account_balances`, `resolve_transaction_ledger`, `resolve_book_manual_journal_entry`, `resolve_override_ai_reconciliation`, and `resolve_private_document_url`, and set each field's `permission_classes=[TenantContextRequired, ScopeRequired(*REQUIRED_SCOPES[<operation>])]` so authentication, BOLA, and the deny-by-default scope check all run before any resolver body; keep every monetary field typed as `String` rendered via `format_money`
    - _Requirements: 1.1, 1.2, 1.6, 2.1, 3.1, 4.1, 5.1, 6.1, 12.1_

  - [ ] 12.2 Replace the `/ws/chat` echo stub with the real Realtime_Hub
    - In `ws_chat.py`, replace the `"routed"` echo ack with the hub flow: accept the connection, register it with the `ConnectionManager` and subscribe its relevant topics via `RedisFanout`, route each received `ChatEnvelope` through `authenticate_envelope` → validation → `handle_bridge`/`handle_dm`, deliver fanned-out frames to the local socket, and unregister/unsubscribe on disconnect — tying the hub into the live perimeter so no component is orphaned
    - _Requirements: 7.1, 11.2, 11.7_

  - [ ] 12.3 Write INTEGRATION tests for the wired perimeter
    - **INTEGRATION** (real PostgreSQL + real/containerized Redis): `getAccountBalances`/`getTransactionLedger`/`getPrivateDocumentUrl` reach the correct tables through `resolve_connection` (2.1, 3.1, 6.1); the WS authentication wiring resolves a `TenantContext` from the envelope token (7.1); a `bridge`-scoped message persists end-to-end into the tenant's `bridge_messages` (8.1); and an open connection holds subscriptions to its topics and drops them on disconnect (11.2)
    - _Requirements: 2.1, 3.1, 6.1, 7.1, 8.1, 11.2_

  - [ ] 12.4 Write SMOKE test that the override resolver invokes no AI matching
    - **SMOKE**: `overrideAiReconciliation` validates/records/forwards only and invokes no AI-matching dependency (5.5)
    - _Requirements: 5.5_

- [ ] 13. Final checkpoint - GraphQL serving real resolvers behind the RBAC guard and `/ws/chat` served by the real hub
  - Ensure all tests pass, ask the user if questions arise.

## Notes

- Tasks marked with `*` are optional test tasks and can be skipped for a faster MVP, but they encode the design's 18 correctness properties plus the EXAMPLE/EDGE_CASE/SMOKE/INTEGRATION coverage and are recommended.
- Each task references specific requirements acceptance criteria for traceability.
- Property tests use Hypothesis (min 100 iterations), are tagged `# Feature: api-graphql-and-realtime, Property N: …`, and are placed close to the implementation they validate so regressions surface early.
- Pure/fast properties (1, 2, 3, 5, 7, 9, 10, 12, 13, 14, 17, 18) run in-process with mocked/faked dependencies (a spied `commit_transaction`, a faked blob/user-delegation client, a stubbed broker and persistence sink, and two in-process hubs over a fake broker); DB/Redis-backed properties (4, 6, 8, 11, 15, 16) run against an ephemeral PostgreSQL (Testcontainers or a CI service container) seeded for two tenants through the spec-1 template, exercising reads/writes via the real `Connection_Resolver`.
- This spec creates **no schemas or migrations**: `chart_of_accounts`, `projected_ledger_entries`, `bridge_messages`, `internal_dms`, and the assumed read-only `Document_Registry` (`tenant_documents`) are owned by spec 1 and only read/written here.
- Reused unchanged: the scaffold's `Auth_Guard`/`TenantContext` (`auth.py`), `TenantContextRequired` and the string-typed money GraphQL types (`graphql_schema.py`), the `gRPC_Client` with its 5 s `Commit_Timeout`/transport handling (`ledger_client.py`), the scaffold's envelope validation (`ws_chat.py`), and spec-1's `Connection_Resolver`.
- Money is exact `Decimal` / `Monetary_String` over `NUMERIC(28,4)` end to end; no binary float ever represents a monetary value.
- Authorization is defense-in-depth — BOLA (`TenantContextRequired`) then RBAC (`ScopeRequired`), deny-by-default, before any resolver body runs; checkpoints provide incremental validation between the major pillars (RBAC+money+read resolvers, command resolvers, document vault, realtime hub).
- The GraphQL schema wiring and the `/ws/chat` hub replacement are the final integration step; no component is left orphaned.

## Task Dependency Graph

```json
{
  "waves": [
    { "id": 0, "tasks": ["1.1"] },
    { "id": 1, "tasks": ["1.2", "2.1", "2.2", "5.1", "7.1", "9.1", "9.2"] },
    { "id": 2, "tasks": ["2.3", "2.4", "2.5", "2.6", "3.1", "5.2", "5.3", "7.2", "7.3", "7.4", "9.3", "10.1"] },
    { "id": 3, "tasks": ["3.2", "3.3", "3.4", "3.5", "10.2", "10.3", "10.4", "10.5", "10.6", "10.7", "10.8", "10.9", "10.10", "12.1", "12.2"] },
    { "id": 4, "tasks": ["12.3", "12.4"] }
  ]
}
```
