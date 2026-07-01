# Requirements Document

## Introduction

This document specifies the requirements for the **Event-Sourced Ledger Core** of the Unified FinOps Engine (codename "LedgerMind") — the second of five planned production specs and the transactional heart of the platform. It replaces the dummy Rust ledger handlers delivered by `finops-platform-scaffold` with the real event-sourced transactional domain and the CQRS projection path, persisting against the per-tenant event store and read-model tables created by `data-persistence-foundation` (spec 1).

### Context from prior specs

- **`finops-platform-scaffold` (complete):** A Turborepo monorepo. `apps/ledger` is a Rust/`tonic` gRPC server implementing `CoreLedgerEngine` (`CommitTransaction`, `RebuildProjections`) with **dummy** handlers — `CommitTransaction` simply returns `expected_version + 1` with no persistence. `apps/api` is a FastAPI inbound adapter whose gRPC client forwards `bookManualJournalEntry` to the ledger.
- **`data-persistence-foundation` (specced):** Azure Database for PostgreSQL with a `Global_Catalog` (identity, tenant routing) and per-tenant storage (a named schema per `STARTUP_POOL` tenant; a dedicated database per `ENTERPRISE_SILO` tenant). The per-tenant `events` table is append-only (enforced by a DB trigger), carries `unique_aggregate_version (aggregate_id, version)`, and stores JSONB `data` + `metadata`. The read-model tables `chart_of_accounts` (`NUMERIC(28,4) current_balance`) and `projected_ledger_entries` (`NUMERIC(28,4)` `debit_amount`/`credit_amount`, with a `source_event_id` column) exist but are **not populated**. Money is exact decimal, never binary float.

This spec consumes those tables; it does not create or migrate them.

### Decisions confirmed during clarification

1. **Database access from Rust:** The Rust `Ledger_Core` connects to PostgreSQL **directly** and performs its **own** tenant routing, reading the `Global_Catalog` `tenants` row for the request's `tenant_id` to resolve the `STARTUP_POOL` schema or `ENTERPRISE_SILO` database (mirroring spec 1's `Connection_Resolver` semantics in Rust). No change to `ledger.proto` is required for this.
2. **Projection timing:** Read-model materialization is **asynchronous** (eventual consistency) per PRD §5.4. `CommitTransaction` returns once the event is durably appended; a `Projection_Worker` materializes read models afterward.
3. **Supported commands (this phase):** Only the double-entry journal-entry command `BOOK_JOURNAL_ENTRY` (producing a `JOURNAL_ENTRY_POSTED` event). Unknown `command_type` values are rejected.
4. **Projection delivery + idempotency:** An **in-process** async worker applies events to read models, deduplicated by `source_event_id` so an event is applied exactly once (no double-counting on retry, restart, or rebuild).
5. **Hash chain:** The genesis event uses a fixed sentinel `previous_event_hash` of 64 zero hex characters; each event hashes `(aggregate_id, version, event_type, data, previous_hash)` with SHA-256 per PRD §4.2. Chain verification is an **internal routine** (used by tests and by `RebuildProjections`); **no new gRPC RPC** is added.

### Non-Goals (deferred to later specs)

- **Raw schema/migration creation** — owned by spec 1 (`data-persistence-foundation`); this spec only reads and writes the tables spec 1 defines.
- **AI-based reconciliation/matching logic** and the `overrideAiReconciliation` command path — deferred to `ai-copilot-dspy` (spec 5). This spec supports journal-entry commands only.
- **GraphQL resolvers, RBAC scope enforcement, SAS token issuance, and Redis pub/sub** — deferred to `api-graphql-and-realtime` (spec 3). The `Projection_Worker` is in-process and does not use Redis.
- **Web/UI concerns** — deferred to `web-application` (spec 4).
- **gRPC contract changes** — the existing `ledger.proto` is honored unchanged.

## Glossary

- **Ledger_Core**: The Rust `apps/ledger` service — the transactional domain core implementing `CoreLedgerEngine` over gRPC, owning event-stream loading, constraint checking, event append, hash chaining, and projection.
- **CoreLedgerEngine**: The gRPC service contract from `ledger.proto` (PRD §3.2) exposing `CommitTransaction` and `RebuildProjections`.
- **Tenant_Router**: The `Ledger_Core` component that resolves a request's `tenant_id` to a PostgreSQL connection target — a `STARTUP_POOL` schema in the storage pool or a dedicated `ENTERPRISE_SILO` database — by reading the `Global_Catalog` `tenants` row.
- **Event_Stream**: The ordered sequence of `events` rows for a single `Aggregate`, ordered by `version`, within one tenant's schema or database.
- **Aggregate**: A consistency boundary identified by `aggregate_id`; for this phase the relevant `aggregate_type` is `LEDGER`.
- **Aggregate_Version**: The highest `version` currently present in an `Aggregate`'s `Event_Stream`; `0` when the `Aggregate` has no events.
- **Optimistic_Concurrency**: The control whereby a command is accepted only if its `expected_version` equals the current `Aggregate_Version`, so concurrent or stale writes are rejected rather than overwriting history.
- **Journal_Entry_Command**: The command carried by `command_type = "BOOK_JOURNAL_ENTRY"`, whose `raw_json_payload` contains a description, a value date, and a list of journal lines (each an account number with a debit amount and a credit amount).
- **Journal_Line**: One line of a `Journal_Entry_Command`, referencing an `account_number` with an exact-decimal `debit_amount` and `credit_amount`.
- **Double_Entry_Invariant**: The rule that, for a `Journal_Entry_Command`, the sum of all line `debit_amount`s equals the sum of all line `credit_amount`s as exact decimals.
- **Money_Value**: An exact decimal monetary quantity represented in Rust by a decimal type (e.g. `rust_decimal::Decimal`), never by a binary floating-point type, mirroring PostgreSQL `NUMERIC(28,4)`.
- **Event**: An immutable record appended to the `events` table, carrying `aggregate_type`, `aggregate_id`, `version`, `event_type`, JSONB `data`, and JSONB `metadata`.
- **Hash_Chain**: The tamper-evident linkage in which each `Event`'s `metadata.previous_event_hash` holds the SHA-256 hash of the immediately preceding `Event` in the same `Aggregate`'s `Event_Stream`.
- **Genesis_Hash**: The fixed sentinel `previous_event_hash` value (64 zero hex characters, `"0"` repeated 64 times) used for the first `Event` (`version = 1`) of an `Aggregate`.
- **Event_Block_Hash**: The SHA-256 digest computed over an `Event`'s `aggregate_id`, big-endian `version` bytes, `event_type`, serialized `data`, and `previous_event_hash`, per PRD §4.2 `generate_event_block_hash`.
- **Chain_Verification**: The internal routine that walks an `Aggregate`'s `Event_Stream` in `version` order, recomputes each `Event_Block_Hash`, and confirms each `Event`'s `previous_event_hash` matches the prior `Event`'s recomputed hash (the genesis `Event` matching the `Genesis_Hash`).
- **Read_Model**: The query-side tables `chart_of_accounts` and `projected_ledger_entries` materialized from committed events.
- **Projection_Worker**: The in-process asynchronous `Ledger_Core` component that, after a successful event append, applies the `Event` to the `Read_Model`.
- **Projection_Idempotency**: The guarantee that applying a given `Event` (identified by its `event_id` recorded as `projected_ledger_entries.source_event_id`) to the `Read_Model` more than once produces the same `Read_Model` state as applying it once.
- **Rebuild**: The operation exposed by the `RebuildProjections` RPC that discards and recomputes the `Read_Model` for a target scope by replaying its `Event_Stream`.
- **Execution_Code**: The integer `CommitTransactionResponse.execution_code`; `0` denotes success and each distinct non-zero value denotes a specific rejection category.

## Requirements

### Requirement 1: gRPC Contract Fidelity

**User Story:** As an integrator of the FastAPI adapter, I want the Ledger_Core to implement the existing `ledger.proto` contract unchanged, so that the inbound adapter requires no re-plumbing to use the real ledger.

#### Acceptance Criteria

1. THE Ledger_Core SHALL implement the `CoreLedgerEngine` service defined in `apps/ledger/proto/ledger.proto` with the `CommitTransaction` and `RebuildProjections` RPCs and SHALL NOT alter the message or service definitions of that contract.
2. WHEN the Ledger_Core completes a `CommitTransaction` request successfully, THE Ledger_Core SHALL return a `CommitTransactionResponse` with `is_success = true`, `execution_code = 0`, `dynamic_version` equal to the newly appended `Event`'s `version`, and `tracking_error` equal to an empty string.
3. IF the Ledger_Core rejects a `CommitTransaction` request, THEN THE Ledger_Core SHALL return a `CommitTransactionResponse` with `is_success = false`, a non-zero `execution_code` whose value is distinct per rejection category, and a non-empty `tracking_error` describing the rejection.
4. THE Ledger_Core SHALL assign a distinct non-zero `Execution_Code` to each of the rejection categories version-conflict, validation-failure, unknown-command, and tenant-routing-failure, such that two rejections of different categories return different `Execution_Code` values.
5. WHEN the Ledger_Core completes a `RebuildProjections` request successfully, THE Ledger_Core SHALL return a `RebuildResponse` with `complete = true` and `total_events_reprocessed` equal to the count of events replayed during the Rebuild.
6. THE Ledger_Core SHALL return a `RebuildResponse` only in response to a `RebuildProjections` request and SHALL NOT emit a Rebuild success result when no Rebuild was requested.

### Requirement 2: Tenant-Scoped Connection and Routing

**User Story:** As a security engineer, I want the Ledger_Core to write and read only the requesting tenant's storage, so that one tenant's commands can never touch another tenant's event store or read models.

#### Acceptance Criteria

1. WHEN the Ledger_Core receives a `CommitTransactionRequest` or `RebuildRequest`, THE Tenant_Router SHALL resolve the request's `tenant_id` to a PostgreSQL connection target by reading the corresponding `tenants` row in the `Global_Catalog`.
2. WHEN the resolved tenant's tier is `STARTUP_POOL`, THE Tenant_Router SHALL connect to the `Tenant_Storage_Pool` with the active schema set to the tenant's `target_schema_name`, so that unqualified table names resolve to that schema and to no other tenant's schema.
3. WHEN the resolved tenant's tier is `ENTERPRISE_SILO`, THE Tenant_Router SHALL establish the connection from the tenant's `db_connection_string`.
4. IF the request's `tenant_id` has no corresponding row in the `Global_Catalog` `tenants` table, THEN THE Ledger_Core SHALL reject the request with the tenant-routing-failure `Execution_Code` and SHALL NOT read or write any tenant's event store, while remaining permitted to perform non-mutating logging or cleanup of the rejected request.
5. IF the resolved tenant's tier is `ENTERPRISE_SILO` and the tenant's `db_connection_string` is null or empty, THEN THE Tenant_Router SHALL reject the request with the tenant-routing-failure `Execution_Code` and SHALL NOT fall back to the `Tenant_Storage_Pool`.
6. WHEN the Ledger_Core processes a request for tenant A and subsequently a request for tenant B, THE Tenant_Router SHALL direct tenant B's reads and writes to tenant B's own resolved target and not to tenant A's target.

### Requirement 3: Command Parsing and Event Data Serialization

**User Story:** As a backend engineer, I want journal-entry payloads parsed into a typed command and event data serialized losslessly, so that committed events faithfully and verifiably represent the submitted command.

#### Acceptance Criteria

1. WHEN the Ledger_Core receives a `CommitTransactionRequest` whose `command_type` is `"BOOK_JOURNAL_ENTRY"`, THE Ledger_Core SHALL parse `raw_json_payload` into a `Journal_Entry_Command` consisting of a description, a value date, and a non-empty list of `Journal_Line`s, each with an `account_number`, a `debit_amount`, and a `credit_amount`.
2. IF `raw_json_payload` is not well-formed JSON or does not conform to the `Journal_Entry_Command` structure, THEN THE Ledger_Core SHALL reject the request with the validation-failure `Execution_Code` and SHALL NOT append an `Event`.
3. IF the request's `command_type` is any value other than `"BOOK_JOURNAL_ENTRY"`, THEN THE Ledger_Core SHALL reject the request with the unknown-command `Execution_Code` and SHALL NOT append an `Event`.
4. WHEN the Ledger_Core parses monetary fields from `raw_json_payload`, THE Ledger_Core SHALL interpret each `debit_amount` and `credit_amount` as an exact-decimal `Money_Value` and SHALL NOT convert it through a binary floating-point representation.
5. WHEN the Ledger_Core serializes a `JOURNAL_ENTRY_POSTED` event's `data` for storage and later deserializes that `data` during replay, THE Ledger_Core SHALL produce a `Journal_Entry_Command` equal to the one originally committed (serialize-then-deserialize round-trip equality), including exact preservation of all `Money_Value`s.

### Requirement 4: Optimistic Concurrency Control

**User Story:** As a finance manager, I want concurrent or stale writes to the same aggregate rejected, so that no transaction silently overwrites another and history stays consistent (PRD §5.2).

#### Acceptance Criteria

1. WHEN the Ledger_Core processes a `CommitTransactionRequest`, THE Ledger_Core SHALL load the current `Aggregate_Version` for the request's `aggregate_id` from the `Event_Stream` before deciding whether to append.
2. IF the request's `expected_version` does not equal the current `Aggregate_Version`, THEN THE Ledger_Core SHALL reject the request with the version-conflict `Execution_Code`, SHALL set `dynamic_version` to the current `Aggregate_Version`, and SHALL NOT append an `Event`.
3. WHEN the request's `expected_version` equals the current `Aggregate_Version` and all other validations pass, THE Ledger_Core SHALL append the new `Event` at `version = expected_version + 1`.
4. WHEN an `Aggregate` has no existing events and a valid command arrives with `expected_version = 0`, THE Ledger_Core SHALL append the first `Event` at `version = 1`.
5. IF two commands for the same `aggregate_id` and the same `expected_version` are processed concurrently, THEN THE Ledger_Core SHALL append at most one `Event` for that target version and SHALL reject the other with the version-conflict `Execution_Code`, relying on the `unique_aggregate_version` constraint as the backstop so no duplicate version row is created.
6. FOR ALL `Aggregate`s, THE Ledger_Core SHALL maintain `version` values that are strictly increasing and contiguous starting at `1`, so that the appended `Event_Stream` contains no gaps or duplicate versions.
7. IF the append operation cannot complete despite the `Optimistic_Concurrency` and validation preconditions being met (for example, a storage error or constraint violation at write time), THEN THE Ledger_Core SHALL reject the request with a non-zero `Execution_Code`, SHALL set `dynamic_version` to the current `Aggregate_Version`, and SHALL leave the `Event_Stream` unchanged.

### Requirement 5: Double-Entry Accounting Validation

**User Story:** As an auditor, I want every journal entry to balance and reference valid accounts, so that the ledger never records an accounting-invalid transaction (PRD §1.1).

#### Acceptance Criteria

1. WHEN the Ledger_Core validates a `Journal_Entry_Command`, THE Ledger_Core SHALL compute the sum of all line `debit_amount`s and the sum of all line `credit_amount`s as exact `Money_Value`s.
2. IF the sum of `debit_amount`s does not equal the sum of `credit_amount`s for a `Journal_Entry_Command`, THEN THE Ledger_Core SHALL reject the request with the validation-failure `Execution_Code` and SHALL NOT append an `Event`.
3. IF any `Journal_Line` references an `account_number` that does not exist in the tenant's `chart_of_accounts`, THEN THE Ledger_Core SHALL reject the request with the validation-failure `Execution_Code` and SHALL NOT append an `Event`.
4. IF any `Journal_Line` references an `account_number` whose `chart_of_accounts.is_active` value is false, THEN THE Ledger_Core SHALL reject the request with the validation-failure `Execution_Code` and SHALL NOT append an `Event`.
5. WHEN a `Journal_Entry_Command` satisfies the `Double_Entry_Invariant` and references only existing active accounts, THE Ledger_Core SHALL accept the command for appending subject to the `Optimistic_Concurrency` check.

### Requirement 6: Exact-Decimal Money Handling

**User Story:** As a finance manager, I want all monetary math done in exact decimal, so that balances and entries never drift through floating-point rounding.

#### Acceptance Criteria

1. THE Ledger_Core SHALL represent every `Money_Value` using an exact-decimal type and SHALL NOT use a binary floating-point (`f32`/`f64`) type for any monetary value, sum, or comparison.
2. WHEN the Ledger_Core writes a `Money_Value` to a `NUMERIC(28,4)` column and reads it back, THE Ledger_Core SHALL preserve the value exactly with four fractional digits and no loss of precision across the magnitude range supported by `NUMERIC(28,4)`.
3. WHEN the Ledger_Core sums `Money_Value`s during double-entry validation or balance projection, THE Ledger_Core SHALL produce an exact-decimal result equal to the mathematical sum of the operands with no rounding error.

### Requirement 7: Immutable Event Append and Hash Chain

**User Story:** As an auditor, I want each committed event hash-chained to its predecessor, so that the recorded history is tamper-evident (PRD §4.2).

#### Acceptance Criteria

1. WHEN the Ledger_Core appends an `Event`, THE Ledger_Core SHALL write an immutable row to the tenant's `events` table with the resolved `aggregate_type`, `aggregate_id`, `version`, `event_type`, JSONB `data`, and JSONB `metadata`.
2. WHEN the Ledger_Core appends the first `Event` of an `Aggregate` (`version = 1`), THE Ledger_Core SHALL set that `Event`'s `metadata.previous_event_hash` to the `Genesis_Hash` (64 zero hex characters).
3. WHEN the Ledger_Core appends an `Event` at `version = n` for `n > 1`, THE Ledger_Core SHALL set that `Event`'s `metadata.previous_event_hash` to the `Event_Block_Hash` of the `Event` at `version = n - 1` in the same `Aggregate`'s `Event_Stream`.
4. WHEN the Ledger_Core computes an `Event_Block_Hash`, THE Ledger_Core SHALL apply SHA-256 over the `aggregate_id`, the big-endian bytes of `version`, the `event_type`, the serialized `data`, and the `previous_event_hash`, consistent with PRD §4.2 `generate_event_block_hash`.
5. THE Ledger_Core SHALL include in each `Event`'s `metadata` the acting `user_id` taken from the request, so that the audit record attributes the `Event` to its originating actor.

### Requirement 8: Hash-Chain Verification

**User Story:** As an auditor, I want a way to verify that an aggregate's event history has not been tampered with, so that I can trust the audit log.

#### Acceptance Criteria

1. WHEN Chain_Verification runs over an `Aggregate`'s `Event_Stream` in which every `previous_event_hash` correctly links to the recomputed `Event_Block_Hash` of its predecessor and the genesis `Event` carries the `Genesis_Hash`, THE Ledger_Core SHALL report the chain as valid.
2. IF any `Event` in an `Aggregate`'s `Event_Stream` has `data`, `event_type`, `version`, or `aggregate_id` altered such that its recomputed `Event_Block_Hash` no longer matches the `previous_event_hash` recorded by its successor, THEN Chain_Verification SHALL report the chain as invalid and SHALL identify the `version` at which the linkage first fails.
3. IF an `Aggregate`'s first `Event` does not carry the `Genesis_Hash` as its `previous_event_hash`, THEN Chain_Verification SHALL report the chain as invalid and SHALL report the genesis-hash failure specifically, even when additional tampering is detected elsewhere in the same `Event_Stream`.
4. WHEN Chain_Verification is applied twice to the same unchanged `Event_Stream`, THE Ledger_Core SHALL report the same validity result both times.

### Requirement 9: No State Mutation on Rejected Commands

**User Story:** As a finance manager, I want a rejected command to change nothing, so that failed attempts leave neither the event history nor the read models altered.

#### Acceptance Criteria

1. IF the Ledger_Core rejects a `CommitTransactionRequest` for any reason (routing failure, unknown command, parse failure, double-entry validation failure, or version conflict), THEN THE Ledger_Core SHALL leave the target `Aggregate`'s `Event_Stream` identical to its state immediately before the request.
2. IF the Ledger_Core rejects a `CommitTransactionRequest`, THEN THE Ledger_Core SHALL make no change to the tenant's `chart_of_accounts` or `projected_ledger_entries` `Read_Model` rows.
3. WHEN the Ledger_Core appends an `Event` and the append fails at the persistence boundary, THE Ledger_Core SHALL return a failed `CommitTransactionResponse` and SHALL leave the `Event_Stream` with no partially written row for the attempted `version`.
4. IF a partially written row for an attempted `version` is detected in the `Event_Stream` for any reason, THEN THE Ledger_Core SHALL return a failed `CommitTransactionResponse` regardless of whether a persistence error was reported.

### Requirement 10: Asynchronous CQRS Projection

**User Story:** As a frontend developer, I want committed events materialized into the read models, so that account balances and ledger entries reflect posted transactions for fast querying (PRD §5.4).

#### Acceptance Criteria

1. WHEN an `Event` is successfully appended, THE Projection_Worker SHALL, asynchronously after the append, apply that `Event` to the tenant's `Read_Model`.
2. WHEN the Projection_Worker applies a `JOURNAL_ENTRY_POSTED` event, THE Projection_Worker SHALL insert one `projected_ledger_entries` row per `Journal_Line`, each carrying the `Event`'s `event_id` as `source_event_id`, a shared `journal_entry_id` for the entry, the resolved `account_id`, the line's `debit_amount` and `credit_amount`, and the entry's posting timestamp.
3. WHEN the Projection_Worker inserts a `projected_ledger_entries` row, THE Projection_Worker SHALL set `source_event_id` equal to the originating `Event`'s `event_id` and SHALL NOT insert a row whose `source_event_id` differs from that `event_id`.
4. WHEN the Projection_Worker applies a `JOURNAL_ENTRY_POSTED` event, THE Projection_Worker SHALL update each affected account's `chart_of_accounts.current_balance` so that, after application, the account's `current_balance` equals the sum of that account's `projected_ledger_entries.debit_amount` minus the sum of its `projected_ledger_entries.credit_amount`.
5. WHEN a `CommitTransaction` succeeds, THE Ledger_Core SHALL return its `CommitTransactionResponse` without waiting for the Projection_Worker to finish applying the `Event` to the `Read_Model`.
6. WHILE the Projection_Worker has appended but not yet projected `Event`s outstanding, THE Ledger_Core SHALL eventually bring the `Read_Model` into a state consistent with all appended `Event`s for the tenant.

### Requirement 11: Projection Idempotency

**User Story:** As a release engineer, I want projection to be idempotent, so that retries, worker restarts, and rebuilds never double-count an event.

#### Acceptance Criteria

1. WHEN the Projection_Worker is asked to apply an `Event` whose `event_id` already appears as a `source_event_id` in the tenant's `projected_ledger_entries`, THE Projection_Worker SHALL make no further change to the `Read_Model` for that `Event`.
2. WHEN the same `Event` is applied to the `Read_Model` two or more times, THE Projection_Worker SHALL leave the `projected_ledger_entries` rows and the affected `chart_of_accounts.current_balance` values identical to their state after a single application.
3. FOR ALL accounts, THE Projection_Worker SHALL maintain `chart_of_accounts.current_balance` equal to the sum of the account's `projected_ledger_entries.debit_amount` minus the sum of its `projected_ledger_entries.credit_amount`, regardless of how many times projection of the same events is attempted.

### Requirement 12: Rebuild Projections

**User Story:** As an operator, I want to rebuild read models by replaying events, so that I can recover or recompute the query side from the authoritative event store (PRD §5.4).

#### Acceptance Criteria

1. WHEN the Ledger_Core receives a `RebuildRequest` with a non-empty `aggregate_id`, THE Ledger_Core SHALL replay the `Event_Stream` for that `aggregate_id` in `version` order and recompute the `Read_Model` rows derived from those `Event`s.
2. WHEN the Ledger_Core receives a `RebuildRequest` whose `aggregate_id` is empty, THE Ledger_Core SHALL replay the `Event_Stream`s of all `Aggregate`s in the resolved tenant and recompute the tenant's `Read_Model`.
3. WHEN a Rebuild completes for a target scope, THE Read_Model for that scope SHALL equal the `Read_Model` that incremental projection of the same `Event`s would have produced (model-based equivalence between Rebuild and incremental projection).
4. WHEN a Rebuild is run twice in succession over the same unchanged `Event_Stream`, THE Ledger_Core SHALL leave the `Read_Model` identical after the second run as after the first, and this identity SHALL hold whether or not the second run replays any `Event`s (Rebuild idempotency).
5. WHEN a Rebuild replays an `Event_Stream`, THE Ledger_Core SHALL report `total_events_reprocessed` equal to the number of `Event`s replayed for the target scope.
6. WHEN a Rebuild runs, THE Ledger_Core SHALL NOT append, modify, or delete any row in the tenant's `events` table.

### Requirement 13: Accounting Conservation Invariant

**User Story:** As an auditor, I want the books to always balance after every posting, so that the ledger as a whole conserves value.

#### Acceptance Criteria

1. WHEN the Projection_Worker has applied a set of `JOURNAL_ENTRY_POSTED` events for a tenant, THE Read_Model SHALL satisfy the condition that the sum of all `projected_ledger_entries.debit_amount` equals the sum of all `projected_ledger_entries.credit_amount` across the tenant.
2. WHEN the Read_Model reflects a set of fully projected balanced journal entries, THE sum over all accounts of `chart_of_accounts.current_balance` SHALL equal exactly zero.
3. FOR ALL committed `JOURNAL_ENTRY_POSTED` events, THE sum of the event's line `debit_amount`s SHALL equal the sum of its line `credit_amount`s, preserving the `Double_Entry_Invariant` recorded in the `Event`'s `data`.
4. WHEN the Projection_Worker applies an `Event`, THE Projection_Worker SHALL complete the projection of that `Event` to the `Read_Model` without re-validating the `Double_Entry_Invariant`, because balance is enforced at command time (Requirement 5) before any `Event` is appended; the conservation invariant therefore holds as a consequence of commit-time validation rather than projection-time enforcement.
