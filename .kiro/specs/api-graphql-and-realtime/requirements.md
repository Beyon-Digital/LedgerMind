# Requirements Document

## Introduction

This document specifies the requirements for the **API GraphQL and Realtime** layer of the Unified FinOps Engine (codename "LedgerMind") — the third of five planned production specs. It turns the Python `apps/api` perimeter from the stubs delivered by `finops-platform-scaffold` into the **real, data-backed** GraphQL query/mutation surface and the **real, Redis-fanned-out** WebSocket realtime layer, sitting on top of the persistence and ledger foundations built in specs 1 and 2.

### Context from prior specs

- **`finops-platform-scaffold` (complete):** `apps/api` is a FastAPI inbound adapter. It owns the JWT/BOLA `Auth_Guard` (`get_tenant_context`) that decodes a bearer token into a `TenantContext{user_id, tenant_id, schema_name, scopes}`, enforcing that the requested `tenant_id` is present in the token's `tenant_mappings` (BOLA boundary). It exposes a **Strawberry GraphQL STUB** at `POST /graphql` mirroring PRD §3.1 (Query: `getAccountBalances`, `getTransactionLedger`, `getPrivateDocumentUrl`; Mutation: `bookManualJournalEntry`, `overrideAiReconciliation`; all monetary fields typed as `String`), and a **WebSocket `/ws/chat`** router that validates `ChatEnvelope` scope/routing and returns a `"routed"` echo ack with no real fan-out. A gRPC client forwards `bookManualJournalEntry` to the ledger.
- **`data-persistence-foundation` (specced):** A `Global_Catalog` (identity, `tenant_assignments.granted_scopes`, `internal_dms`) plus per-tenant storage. A `Connection_Resolver` maps a resolved `TenantContext` to the correct tenant-scoped async connection and active schema. The `internal_dms` table stores an AES-256 `encrypted_payload` keyed by a unique `channel_key`. Each tenant schema has a `bridge_messages` table. Money is `NUMERIC(28,4)` exact decimal, never binary float.
- **`event-sourced-ledger-core` (specced):** The Rust `Ledger_Core` implements the real `CoreLedgerEngine.CommitTransaction` (optimistic concurrency, double-entry validation, SHA-256 hash chain) and asynchronously projects committed events into `chart_of_accounts` and `projected_ledger_entries`.

This spec **consumes** the tables and the gRPC contract those specs define; it does not create schemas, migrations, or ledger domain logic.

### Decisions confirmed during clarification

1. **Document ownership.** `getPrivateDocumentUrl` verifies ownership by reading a per-tenant document registry (a `tenant_documents`-style mapping of `document_id` → blob path, resident in the requesting tenant's scope). This registry is an **assumed read-only dependency** of this spec; its physical creation is deferred to the persistence layer. Ownership holds only when a matching row exists in the requesting tenant's own scope.
2. **SAS generation.** The `Document_Vault` mints a short-lived, read-only Azure Blob Storage SAS scoped to a single blob, with `expiresAt` set to issue time plus 15 minutes (PRD §1.2). A user-delegation-key-based SAS is preferred over an account-key SAS. The backing container is private-access-only.
3. **`overrideAiReconciliation` perimeter.** This phase implements only the perimeter contract: validate scope and tenant boundary, then record/forward a `RECONCILIATION_OVERRIDE` command and return a defined `ReconciliationStatus`. The actual AI matching/resolution is **out of scope** (spec 5, `ai-copilot-dspy`).
4. **WebSocket authentication.** The `Realtime_Hub` authenticates each connection/message by decoding the envelope's `authentication_token` through the existing `Auth_Guard` logic into a `TenantContext`; the acting `sender_id`, `tenant_id`, and `scopes` derive from that context and never from client-supplied identity fields.
5. **Redis pub/sub.** Cross-instance fan-out uses `redis.asyncio` (redis-py) pub/sub. The DM topic is the PRD `channel_key` (`chat:dm:<alpha_sorted_uuid1>:<alpha_sorted_uuid2>`); the bridge topic follows the documented convention `chat:bridge:<tenant_id>`. Topic naming is an internal convention, not an external contract.

### Non-Goals (deferred to other specs)

- **Ledger domain internals** (event append, double-entry math, hash chain, projection) — owned by `event-sourced-ledger-core` (spec 2). This spec only calls `CommitTransaction` and maps its response.
- **Schema, migrations, and table creation** (including the document registry, `internal_dms`, `bridge_messages`) — owned by `data-persistence-foundation` (spec 1). This spec reads and writes those tables but does not define them.
- **The web/UI** — `web-application` (spec 4).
- **DSPy / AI reconciliation and matching logic** — `ai-copilot-dspy` (spec 5). `overrideAiReconciliation` here is only the perimeter contract.
- **Azure Blob and Azure Redis resource provisioning** beyond client configuration — infrastructure, not application logic.

## Glossary

- **Inbound_Adapter**: The Python `apps/api` FastAPI service whose GraphQL and WebSocket surfaces this spec makes real.
- **Auth_Guard**: The existing scaffold dependency (`get_tenant_context`) that decodes and validates a JWT bearer token, enforces the BOLA tenant boundary, and produces a `TenantContext`. Reused unchanged by this spec.
- **TenantContext**: The decoded authorization context `{user_id, tenant_id, schema_name, scopes}` produced by the `Auth_Guard`.
- **Connection_Resolver**: The spec-1 component that maps a resolved `TenantContext` to a tenant-scoped async database connection whose unqualified table names resolve to that tenant's schema and no other.
- **GraphQL_Resolver**: A Strawberry resolver function backing one field of the PRD §3.1 schema (`getAccountBalances`, `getTransactionLedger`, `getPrivateDocumentUrl`, `bookManualJournalEntry`, `overrideAiReconciliation`).
- **RBAC_Scope_Guard**: The authorization layer that, before a `GraphQL_Resolver` executes, requires the operation's declared scopes to be present in `TenantContext.scopes`, enforcing deny-by-default access on top of the BOLA tenant boundary.
- **Operation_Scope**: A named permission string drawn from `tenant_assignments.granted_scopes` and surfaced in `TenantContext.scopes` (for example `ledger:read`, `ledger:write`, `invoice:approve`).
- **Monetary_String**: An exact, string-encoded decimal representation of a monetary value at the GraphQL boundary (for example `"1200.0000"`), never an IEEE-754 binary floating-point value.
- **gRPC_Client**: The existing `apps/api` client that forwards commands to the `Ledger_Core` `CoreLedgerEngine` service over gRPC.
- **Ledger_Core**: The Rust `apps/ledger` service implementing `CommitTransaction` (spec 2).
- **Commit_Timeout**: The existing 5-second deadline the `gRPC_Client` applies to a `CommitTransaction` call.
- **Document_Vault**: The `getPrivateDocumentUrl` subsystem that verifies per-tenant document ownership and mints a short-lived Azure Blob SAS URL.
- **Document_Registry**: The assumed per-tenant, read-only mapping of `document_id` to an Azure Blob path, resident in the requesting tenant's scope, used to establish document ownership.
- **SAS_Token**: A Shared Access Signature granting time-limited, read-only access to a single private Azure Blob, expiring 15 minutes after issue.
- **Realtime_Hub**: The `/ws/chat` subsystem that authenticates connections, validates and routes `ChatEnvelope`s, persists messages, and fans messages out across Inbound_Adapter instances.
- **ChatEnvelope**: The client JSON wrapper (PRD §3.3) carrying `action`, `scope` (`"bridge"` or `"dm"`), `authentication_token`, `routing`, and `payload`.
- **Bridge_Message**: A firm-tenant message (`scope = "bridge"`) routed within a tenant and persisted to that tenant's `bridge_messages` table.
- **Direct_Message**: A user-to-user message (`scope = "dm"`) delivered to a recipient and persisted to `internal_dms`.
- **Channel_Key**: The deterministic DM channel identifier of the form `chat:dm:<alpha_sorted_uuid1>:<alpha_sorted_uuid2>`, where the two participant user UUIDs are sorted in ascending lexicographic order before joining, so the value is independent of sender/recipient order.
- **Encrypted_Payload**: The AES-256 ciphertext string a DM client supplies in `payload.encrypted_payload`; the server persists it verbatim and never derives or logs its plaintext.
- **Redis_PubSub**: The `redis.asyncio` publish/subscribe mechanism used to fan a message out to every Inbound_Adapter instance so a recipient connected to any instance receives it.
- **Authorization_Error**: A GraphQL error returned when the `RBAC_Scope_Guard` or BOLA boundary denies an operation, returned in place of any data and without invoking the resolver body.

## Requirements

### Requirement 1: RBAC Scope Enforcement (Deny-by-Default)

**User Story:** As a security engineer, I want every GraphQL operation gated by required scopes on top of the existing tenant boundary, so that a user inside the correct tenant still cannot invoke operations beyond the privileges granted in `TenantContext.scopes`.

#### Acceptance Criteria

1. THE RBAC_Scope_Guard SHALL associate each `GraphQL_Resolver` with a declared set of required `Operation_Scope`s, such that `getAccountBalances` and `getTransactionLedger` require `ledger:read`, `bookManualJournalEntry` requires `ledger:write`, `overrideAiReconciliation` requires `invoice:approve`, and `getPrivateDocumentUrl` requires `ledger:read`.
2. WHEN a GraphQL operation is invoked, THE RBAC_Scope_Guard SHALL evaluate the operation's required `Operation_Scope`s against `TenantContext.scopes` before the corresponding `GraphQL_Resolver` body executes.
3. IF any required `Operation_Scope` for an operation is absent from `TenantContext.scopes`, THEN THE RBAC_Scope_Guard SHALL return an Authorization_Error, SHALL NOT execute the resolver body, and SHALL return no domain data for that operation.
4. WHEN every required `Operation_Scope` for an operation is present in `TenantContext.scopes`, THE RBAC_Scope_Guard SHALL permit the corresponding `GraphQL_Resolver` body to execute.
5. THE RBAC_Scope_Guard SHALL deny an operation by default when its required `Operation_Scope`s are not all satisfied, granting access only when the scope check passes.
6. IF the `tenantId` argument supplied to a GraphQL operation differs from `TenantContext.tenant_id`, THEN THE Inbound_Adapter SHALL return an Authorization_Error and SHALL NOT execute the resolver body, preserving the existing BOLA tenant boundary.

### Requirement 2: Tenant-Scoped Account Balance Reads

**User Story:** As a finance manager, I want `getAccountBalances` to return my tenant's real chart-of-accounts balances as exact decimal strings, so that I can view authoritative balances without precision loss or cross-tenant leakage.

#### Acceptance Criteria

1. WHEN `getAccountBalances` executes for an authorized `TenantContext`, THE GraphQL_Resolver SHALL read account rows from `chart_of_accounts` through a connection obtained from the `Connection_Resolver` for that `TenantContext`.
2. WHEN `getAccountBalances` returns an account, THE GraphQL_Resolver SHALL populate `accountId`, `accountNumber`, `accountName`, and a `balance` field whose value is the account's `current_balance` rendered as a `Monetary_String`.
3. THE GraphQL_Resolver SHALL render every `balance` value as an exact string-encoded decimal preserving four fractional digits and SHALL NOT convert the value through a binary floating-point representation.
4. WHEN `getAccountBalances` executes for a `TenantContext`, THE GraphQL_Resolver SHALL return only accounts resident in that tenant's schema and SHALL NOT return accounts from any other tenant's schema.
5. WHEN the requesting tenant's `chart_of_accounts` contains no rows, THE GraphQL_Resolver SHALL return an empty list rather than an error.

### Requirement 3: Tenant-Scoped Transaction Ledger Reads with Pagination

**User Story:** As a finance manager, I want `getTransactionLedger(limit, offset)` to return a paginated view of my tenant's projected ledger entries with a total count, so that the UI can page through entries with exact monetary values.

#### Acceptance Criteria

1. WHEN `getTransactionLedger` executes for an authorized `TenantContext`, THE GraphQL_Resolver SHALL read entries from `projected_ledger_entries` through a connection obtained from the `Connection_Resolver` for that `TenantContext`.
2. WHEN `getTransactionLedger` returns, THE GraphQL_Resolver SHALL produce a `LedgerResult` whose `totalCount` equals the number of `projected_ledger_entries` rows in the requesting tenant's scope and whose `entries` list contains at most `limit` `LedgerEntry` items beginning at the row at position `offset` in the ordered result.
3. WHEN `getTransactionLedger` returns a `LedgerEntry`, THE GraphQL_Resolver SHALL render the entry's `debits` and `credits` as `Monetary_String`s preserving four fractional digits and SHALL NOT convert either value through a binary floating-point representation.
4. WHEN `getTransactionLedger` executes for a `TenantContext`, THE GraphQL_Resolver SHALL return only entries resident in that tenant's schema and SHALL NOT return entries from any other tenant's schema.
5. THE GraphQL_Resolver SHALL order the `projected_ledger_entries` result by a stable ordering before applying `limit` and `offset`, so that two requests with the same arguments against an unchanged data set return the same page.
6. WHEN `offset` is greater than or equal to the tenant's total entry count, THE GraphQL_Resolver SHALL return a `LedgerResult` with the accurate `totalCount` and an empty `entries` list.
7. IF `limit` or `offset` is negative, THEN THE GraphQL_Resolver SHALL return a validation error and SHALL NOT return ledger entries.

### Requirement 4: Manual Journal Entry Mutation via gRPC

**User Story:** As a finance manager, I want `bookManualJournalEntry` to forward my entry to the real ledger core and report the outcome, so that posting a balanced journal entry durably records it and returns the resulting aggregate version.

#### Acceptance Criteria

1. WHEN `bookManualJournalEntry` executes for an authorized `TenantContext`, THE GraphQL_Resolver SHALL forward the entry to the `Ledger_Core` by invoking `CommitTransaction` through the `gRPC_Client` with `command_type = "BOOK_JOURNAL_ENTRY"`, the `TenantContext.tenant_id`, the `TenantContext.user_id`, and the journal-entry input serialized as the request payload.
2. WHEN the `Ledger_Core` returns a `CommitTransactionResponse` with `is_success = true`, THE GraphQL_Resolver SHALL return a `TransactionStatus` with `success = true`, `aggregateVersion` equal to the response's `dynamic_version`, and `errorDetails` null.
3. WHEN the `Ledger_Core` returns a `CommitTransactionResponse` with `is_success = false`, THE GraphQL_Resolver SHALL return a `TransactionStatus` with `success = false`, `aggregateVersion` equal to the response's `dynamic_version`, and `errorDetails` set to the response's `tracking_error`.
4. IF the `CommitTransaction` call does not complete within the `Commit_Timeout` of 5 seconds, THEN THE GraphQL_Resolver SHALL return a `TransactionStatus` with `success = false` and a non-null `errorDetails` describing the timeout, and SHALL NOT block beyond the `Commit_Timeout`.
5. IF the `gRPC_Client` cannot reach the `Ledger_Core` or the call fails at the transport layer, THEN THE GraphQL_Resolver SHALL return a `TransactionStatus` with `success = false` and a non-null `errorDetails` describing the failure rather than propagating an unhandled exception.
6. THE GraphQL_Resolver SHALL transmit each journal-line `debitAmount` and `creditAmount` to the `Ledger_Core` as its exact string-encoded decimal value and SHALL NOT convert either value through a binary floating-point representation.

### Requirement 5: AI Reconciliation Override Perimeter Contract

**User Story:** As a finance manager, I want `overrideAiReconciliation` to accept and acknowledge a reconciliation override at the API perimeter, so that the override contract exists and is authorized now, ahead of the AI matching engine delivered in a later spec.

#### Acceptance Criteria

1. WHEN `overrideAiReconciliation` executes for an authorized `TenantContext`, THE GraphQL_Resolver SHALL validate that the operation carries the `invoice:approve` `Operation_Scope` and that the `tenantId` argument matches `TenantContext.tenant_id`, performing validation only and deferring the recording or forwarding action to the steps below.
2. WHEN the override input is valid and authorized, THE GraphQL_Resolver SHALL record or forward a `RECONCILIATION_OVERRIDE` command carrying the `bankTransactionId`, the `matchedSystemEntityId`, the `overrideReason`, and the acting `TenantContext.user_id`.
3. WHEN the override is successfully recorded or forwarded, THE GraphQL_Resolver SHALL return a `ReconciliationStatus` with `success = true` and a `reconciledAt` timestamp.
4. IF recording or forwarding the override fails, THEN THE GraphQL_Resolver SHALL return a `ReconciliationStatus` with `success = false` rather than propagating an unhandled exception.
5. THE GraphQL_Resolver SHALL limit its behavior to validating, authorizing, and recording or forwarding the override and SHALL NOT perform AI-based transaction matching, which is out of scope for this spec.

### Requirement 6: Secure Document Vault — SAS URL Issuance

**User Story:** As a finance manager, I want `getPrivateDocumentUrl` to return a short-lived link to my own private document, so that I can retrieve a financial document securely without the underlying blob ever being publicly accessible.

#### Acceptance Criteria

1. WHEN `getPrivateDocumentUrl` executes for an authorized `TenantContext`, THE Document_Vault SHALL verify that the requested `documentId` maps to a document owned by the requesting tenant by reading the `Document_Registry` through a connection obtained from the `Connection_Resolver` for that `TenantContext`.
2. IF the requested `documentId` has no corresponding entry in the requesting tenant's `Document_Registry`, THEN THE Document_Vault SHALL return an Authorization_Error and SHALL NOT issue a `SAS_Token` or any URL.
3. WHEN document ownership is verified, THE Document_Vault SHALL mint a read-only `SAS_Token` scoped to the single owning blob and SHALL return a `SecureUrlResult` with `documentId`, an `authorizedUrl` embedding the `SAS_Token`, and an `expiresAt` equal to the issue time plus 15 minutes.
4. THE Document_Vault SHALL set the `SAS_Token` validity window to no more than 15 minutes from issue, so that the `authorizedUrl` ceases to grant access at or before `expiresAt`.
5. THE Document_Vault SHALL grant the `SAS_Token` read-only access to exactly the one owning blob and SHALL NOT grant write, delete, or list permission, nor access to any other blob.
6. THE Document_Vault SHALL require a `SAS_Token` for blob access such that the backing container remains private-access-only and no document is retrievable without a valid, unexpired `SAS_Token`.
7. WHEN two tenants request URLs, THE Document_Vault SHALL issue a URL to a tenant only for a `documentId` owned by that same tenant and SHALL NOT issue a URL for a `documentId` owned by a different tenant.

### Requirement 7: WebSocket Connection Authentication

**User Story:** As a security engineer, I want every realtime message authenticated by the same JWT/tenant guard used at the HTTP perimeter, so that an unauthenticated or cross-tenant client cannot publish or receive messages.

#### Acceptance Criteria

1. WHEN a `ChatEnvelope` is received on `/ws/chat`, THE Realtime_Hub SHALL decode and validate the envelope's `authentication_token` using the existing `Auth_Guard` logic to produce a `TenantContext`.
2. IF the `authentication_token` is missing, malformed, or fails signature validation, THEN THE Realtime_Hub SHALL reject the message with an authentication error and SHALL NOT route, deliver, or persist it.
3. WHEN the `Realtime_Hub` processes an authenticated `ChatEnvelope`, THE Realtime_Hub SHALL derive the acting `sender_id` and `tenant_id` from the resolved `TenantContext` and SHALL NOT trust any client-supplied sender identity in the envelope.
4. IF the `ChatEnvelope` `scope` is neither `"bridge"` nor `"dm"`, THEN THE Realtime_Hub SHALL reject the message with a validation error and SHALL NOT route, deliver, or persist it.
5. IF a `bridge`-scoped envelope omits the required `routing.tenant_id` or a `dm`-scoped envelope omits the required `routing.recipient_user_id`, THEN THE Realtime_Hub SHALL reject the message with a validation error and SHALL NOT route, deliver, or persist it.

### Requirement 8: Firm-Tenant Bridge Message Routing and Persistence

**User Story:** As a CA partner, I want bridge-scoped messages routed within the correct tenant and durably recorded, so that firm-tenant collaboration messages reach connected participants and remain auditable.

#### Acceptance Criteria

1. WHEN the `Realtime_Hub` processes an authenticated `bridge`-scoped `ChatEnvelope`, THE Realtime_Hub SHALL persist a `Bridge_Message` row into the `bridge_messages` table of the tenant resolved from the `TenantContext`, through a connection obtained from the `Connection_Resolver`.
2. WHEN the `Realtime_Hub` persists a `Bridge_Message`, THE Realtime_Hub SHALL populate the row's `sender_id` from the resolved `TenantContext.user_id` and the `message_body`, `associated_entity_type`, and `associated_entity_id` from the envelope `payload`.
3. IF the envelope's `routing.tenant_id` differs from the resolved `TenantContext.tenant_id`, THEN THE Realtime_Hub SHALL reject the message with an Authorization_Error and SHALL NOT persist or route it, preserving the tenant boundary.
4. WHEN a `Bridge_Message` is persisted, THE Realtime_Hub SHALL publish it through `Redis_PubSub` on the bridge topic for the resolved tenant so that subscribed Inbound_Adapter instances can deliver it to connected bridge participants.
5. IF the `bridge_messages` write succeeds but the subsequent `Redis_PubSub` publish fails, THEN THE Realtime_Hub SHALL leave the persisted `Bridge_Message` row intact and SHALL NOT roll back the durable record.

### Requirement 9: Direct-Message Channel Key Derivation

**User Story:** As a developer, I want the DM channel key derived deterministically from the two participant IDs, so that the same conversation resolves to one stable key regardless of who sends first.

#### Acceptance Criteria

1. WHEN the `Realtime_Hub` processes an authenticated `dm`-scoped `ChatEnvelope`, THE Realtime_Hub SHALL derive a `Channel_Key` from the sender's user id (from `TenantContext`) and the `routing.recipient_user_id` by sorting the two UUID strings in ascending lexicographic order and joining them in the form `chat:dm:<alpha_sorted_uuid1>:<alpha_sorted_uuid2>`.
2. WHEN the `Realtime_Hub` derives a `Channel_Key` for a given unordered pair of participant user ids, THE Realtime_Hub SHALL produce the same `Channel_Key` value irrespective of which participant is the sender and which is the recipient.
3. THE Realtime_Hub SHALL produce a `Channel_Key` that uniquely and reproducibly identifies the unordered participant pair, so that distinct participant pairs yield distinct `Channel_Key` values.

### Requirement 10: Direct-Message Ciphertext Persistence

**User Story:** As a privacy-conscious user, I want my direct messages stored only as the ciphertext my client provides, so that the server never holds or logs the plaintext of a private message.

#### Acceptance Criteria

1. WHEN the `Realtime_Hub` processes an authenticated `dm`-scoped `ChatEnvelope`, THE Realtime_Hub SHALL persist an `internal_dms` row containing the derived `Channel_Key`, the resolved sender id, the `routing.recipient_user_id`, and the envelope's `payload.encrypted_payload` stored verbatim as the `Encrypted_Payload`.
2. THE Realtime_Hub SHALL store the client-supplied `Encrypted_Payload` exactly as received and SHALL NOT decrypt, re-encrypt, or otherwise transform its contents before persistence.
3. THE Realtime_Hub SHALL NOT write the plaintext of an `Encrypted_Payload` to any log, trace, or persistent store at any point during processing.
4. IF a `dm`-scoped envelope omits `payload.encrypted_payload` or carries it as an empty value, THEN THE Realtime_Hub SHALL reject the message with a validation error and SHALL NOT persist an `internal_dms` row.

### Requirement 11: Cross-Instance Realtime Fan-Out

**User Story:** As a user connected to any API instance, I want to receive messages addressed to me even when the sender is connected to a different instance, so that realtime delivery works across a horizontally scaled cluster.

#### Acceptance Criteria

1. WHEN the `Realtime_Hub` accepts an authenticated message for delivery, THE Realtime_Hub SHALL publish the message to `Redis_PubSub` on the topic derived for that message (the `Channel_Key` for a `Direct_Message`, the bridge topic for a `Bridge_Message`).
2. WHILE an Inbound_Adapter instance holds an open WebSocket connection for a participant, THE Realtime_Hub SHALL maintain a `Redis_PubSub` subscription to the topics relevant to that participant.
3. WHEN a message is published to a topic through `Redis_PubSub`, THE Realtime_Hub SHALL deliver that message to every locally connected participant subscribed to that topic, regardless of which Inbound_Adapter instance originally received and published the message.
4. WHEN a recipient is connected to a different Inbound_Adapter instance than the sender, THE Realtime_Hub SHALL still deliver the message to that recipient by way of the `Redis_PubSub` fan-out.
5. WHEN a message has been successfully accepted and authenticated, THE Realtime_Hub SHALL persist its durable record before depending on delivery, and SHALL NOT persist any record for a message that failed acceptance or authentication.
6. WHEN no Inbound_Adapter instance currently holds a connection for an addressed recipient, THE Realtime_Hub SHALL complete persistence of the message without raising a delivery error, so that the durable record is retained even when no live subscriber receives it.
7. WHILE an addressed recipient holds an open connection on the same Inbound_Adapter instance that received the message, THE Realtime_Hub SHALL attempt local delivery to that recipient in addition to publishing through `Redis_PubSub`.

### Requirement 12: Exact-Decimal Money at the GraphQL Boundary

**User Story:** As a finance manager, I want every monetary value crossing the GraphQL boundary represented as an exact decimal string, so that no balance, debit, or credit is ever distorted by floating-point rounding.

#### Acceptance Criteria

1. THE Inbound_Adapter SHALL represent every monetary field returned by a `GraphQL_Resolver` (`AccountBalance.balance`, `LedgerEntry.debits`, `LedgerEntry.credits`) as a `Monetary_String` and SHALL NOT type any such field as a binary floating-point value.
2. WHEN the Inbound_Adapter reads a `NUMERIC(28,4)` monetary value from the database and renders it for a GraphQL response, THE Inbound_Adapter SHALL preserve the value exactly with four fractional digits and SHALL NOT route the value through a binary floating-point representation.
3. WHEN the Inbound_Adapter receives a string-encoded monetary input on `bookManualJournalEntry`, THE Inbound_Adapter SHALL forward the value to the `Ledger_Core` preserving its exact decimal form and SHALL NOT parse it into a binary floating-point value.
