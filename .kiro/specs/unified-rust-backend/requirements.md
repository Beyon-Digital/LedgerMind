# Requirements Document

## Introduction

This document specifies the requirements for the **Unified Rust Backend** of the Unified FinOps Engine (codename "LedgerMind"). It is derived from — and subordinate to — `design.md` in this same spec directory.

This is a **port**, not a feature. The Python `apps/api` inbound adapter is reimplemented in Rust (Axum, SeaORM, async-graphql, `dsir 0.1.1` replacing `dspy-ai`) and merged with the Rust `apps/ledger` core into **one** unified backend process (`finops-server`). Because `apps/ledger` is a stub with no event store and no persistence (design §Overview, finding 1), merging it in-process is a transport removal rather than a domain change.

### The acceptance bar

**Behavioural equivalence with the existing Python service, not novel behaviour.** Correctness is judged against a golden-file corpus captured from the running Python service (Requirement 11 / design property **P12**), not against this requirements text in isolation. Where this document and the captured corpus disagree about observable behaviour, **the corpus is authoritative** and this document is the defect.

Consequently every acceptance criterion below is a **preservation obligation**: it pins down behaviour that already exists and must survive the language change. No criterion introduces a new capability except where explicitly marked as such (the dynamic-pipeline capability gain of Requirement 9, which gates no porting phase).

### Inherited invariants

This spec **inherits** the functional requirements of four prior specs and restates them as preservation obligations with cross-references rather than renumbering them:

| Prior spec | What is inherited |
|---|---|
| `data-persistence-foundation` | Dual isolated environments, migration toolchain, Global Catalog and tenant-template schemas, append-only events, provisioning ordering, connection resolution and tenant isolation, idempotency, bootstrap |
| `event-sourced-ledger-core` | The `CoreLedgerEngine` contract shape, exact-decimal money, version monotonicity and determinism (as realized by the **stub** that exists today, not the full domain, which was never implemented) |
| `api-graphql-and-realtime` | Deny-by-default RBAC scopes, BOLA boundary, the GraphQL read/command surface, monetary strings, document vault SAS, realtime authentication/routing/persistence/fan-out |
| `ai-copilot-dspy` | Advisory-only copilot posture, tenant-scoped grounding, scope-gated command routing, prompt-injection resistance, append-only AI audit, exact-decimal proposed amounts, deterministic mockable behaviour |

Cross-references appear inline as *(preserves `spec-name` RN.M)*.

### Non-Goals

- **New domain behaviour.** The ledger stub's semantics are ported verbatim; the unimplemented event-sourcing domain (`event-sourced-ledger-core` Requirements 3–13) is **not** implemented by this spec.
- **Schema redesign.** The two Alembic revisions are hand-ported to `sea-orm-migration` with identical resulting DDL; only one addition is permitted (the nullable `graph_state` column). The pool's Empty_Search_Path default is a connect-time session setting, not a schema object, and adds nothing to either migration.
- **Contract evolution.** The GraphQL schema and `/ws/chat` envelope are FROZEN because `apps/web` consumes them.
- **Fixing the carried-over `expected_version` width mismatch** (D9).
- **An AAD / user-delegation-key SAS implementation** in phase 1 (D4), and **an Azure auth-header workaround for `dsir`** (D2).

## Glossary

- **Unified_Backend**: The single `finops-server` binary produced by this spec, serving the entire inbound surface in one process.
- **Legacy_Service**: The Python `apps/api` service as observed at the commit from which the port is taken. The reference for all behavioural equivalence.
- **Golden_Corpus**: The captured set of `(operation + fixture database state) -> response JSON` records taken from the Legacy_Service, replayed in CI against the Unified_Backend by a comparator that normalizes timestamps, generated UUIDs, and presigned-URL credential parameters.
- **Corpus_Manifest**: The record accompanying the Golden_Corpus that names the pinned Legacy_Service commit, the Fixture names, the per-entry scripted mappings, and the capture-environment prerequisites under which the corpus was captured.
- **Fixture**: One addressable, re-appliable named database state under which a Golden_Corpus entry was captured, reconstructable by name at replay time.
- **Frozen_Contract**: The GraphQL operation/field/argument names, monetary-string encoding, error `extensions.code` values, `/ws/chat` envelope and frame strings, and the `/health` body enumerated in design §3.
- **LedgerCore**: The Rust trait (`commit`, `rebuild`) that replaces the gRPC hop at the exact seam Python's injectable `commit_fn` already provided.
- **InProcessLedger**: The default `LedgerCore` implementation carrying the ported `apps/ledger` stub semantics.
- **Registry**: The `finops-db` holder of the `global_catalog` connection, the `tenant_pool` connection, and lazily memoized per-DSN silo connections.
- **Tenant_Txn**: The `tenant_txn` function — the single tenant-scoped entry point, returning a `DatabaseTransaction` on which `SET LOCAL search_path` has already been issued.
- **Empty_Search_Path**: The pool-level default `search_path` installed by the tenant pool's `after_connect` hook as `SET search_path TO ''`, resolving no unqualified relation and requiring no database object in any database.
- **Monetary**: The `finops-core` newtype over `rust_decimal::Decimal` whose invariant is `scale() == 4`.
- **Monetary_String**: An exact string-encoded decimal with four fractional digits (for example `"1200.0000"`, `"-318204.1000"`, `"0.0000"`), never an IEEE-754 binary floating-point value.
- **TenantContext**: `{user_id, tenant_id, schema_name, scopes}`, resolved from a JWT.
- **TenantMapping**: One entry of the token's tenant-mapping list, carrying `tenant_id`, `schema_name`, and `scopes`.
- **Guard_Chain**: The left-to-right composition `TenantCtx.and(Scope::new(..))` applied to a GraphQL field.
- **Realtime_Hub**: The `/ws/chat` subsystem — envelope authentication, validation, dispatch, persistence, Redis fan-out, and local delivery.
- **Channel_Key**: `chat:dm:<lo>:<hi>` where the two participant ids are sorted ascending before joining.
- **Connection_Manager**: The Rust `ConnectionManager` holding per-socket `mpsc` senders keyed by `ConnId`, with `by_user`, `by_topic`, and reverse `topics` indexes.
- **Command_Gate**: `CommandGate::submit` — the only path from copilot output to a ledger effect.
- **Grounding_Context**: The read-only per-tenant snapshot (accounts, ledger entries, recent events) rendered into the text supplied to a `dsir` module.
- **Scripted_Module**: The `ScriptedModule` of the equivalence lane (Lane A), seeded from the scripted mapping captured with a Golden_Corpus entry, returning signature output field values directly and bypassing the `ChatAdapter`. Coexists with Echo_Module for a distinct purpose.
- **Echo_Module**: The `dsir` `EchoModule` of the conformance lane (Lane B), the deterministic offline model serving the mock provider. Coexists with Scripted_Module for a distinct purpose; its outputs are not compared with the Legacy_Service's.
- **AI_Action_Audit_Record**: An append-only `ai_action_audit` row attributing a copilot action to tenant, user, capability, and LM invocation.
- **Object_Store**: The provider-agnostic `ObjectStore` port — `provider()` and `presign_read(container, key, now, ttl)` — minting a short-lived, read-only URL for exactly one object, and declaring no write, delete, or list method.
- **Presigned_Read**: The value returned by `Object_Store::presign_read`, carrying the minted `url` and its `expires_at`.
- **Object_Store_Adapter**: One implementation of Object_Store — `AzureBlobStore` (service SAS), `S3Store` (SigV4 presigned GET), or `StubStore`.
- **Stub_Store**: The `StubStore` Object_Store_Adapter — deterministic, shape-faithful, network-free, keyed by a fixed test key — used for Golden_Corpus capture, CI, and local development.
- **Correctness_Property**: One of the numbered properties **P1**–**P12** in design §12, each realized as an automated test and each gating a phase in design §14.
- **Accepted_Deviation**: One of **D1**–**D11** in design §13 — a known, recorded difference from the Legacy_Service that is accepted rather than treated as a defect.

## Requirements

### Requirement 1: One Unified Backend Process

**User Story:** As a platform engineer, I want a single Rust binary serving the whole inbound surface with the ledger in-process, so that the cross-language gRPC hop and its failure modes disappear without any change visible to `apps/web`.

#### Acceptance Criteria

1. THE Unified_Backend SHALL serve `GET /health`, `POST /graphql`, and the `/ws/chat` WebSocket upgrade from a single Axum router inside a single operating-system process.
2. WHEN a request arrives at `/health`, THE Unified_Backend SHALL respond with the JSON body `{"status":"ok"}` and SHALL require no authentication, this endpoint being the only authentication bypass on the entire surface.
3. THE Unified_Backend SHALL perform every ledger commit and rebuild by calling the `LedgerCore` trait on an in-process implementation held as `Arc<dyn LedgerCore>` in application state, so that no network transport is traversed on the default build.
4. WHEN `InProcessLedger::commit` receives a `CommitCommand` whose `expected_version` lies within `0..=i32::MAX-1`, THE InProcessLedger SHALL return `CommitOutcome{success: true, aggregate_version: expected_version + 1, error_details: None}`, reproducing the ported stub semantics of the Legacy ledger verbatim *(preserves `event-sourced-ledger-core` R1.2 as realized by the stub)*.
5. IF `InProcessLedger::commit` receives a `CommitCommand` whose `expected_version` lies outside `0..=i32::MAX-1`, THEN THE InProcessLedger SHALL return `success: false` with a non-empty `error_details` describing the validation rejection *(preserves `event-sourced-ledger-core` R1.3)*.
6. WHEN `InProcessLedger::rebuild` is called, THE InProcessLedger SHALL return `RebuildOutcome{complete: true, total_events_reprocessed: 0}`, matching the stub.
7. THE `CommitCommand` and `CommitOutcome` types SHALL carry the same field set as `ledger.proto`'s `CommitTransactionRequest` and the Legacy `LedgerCommitResult`, so that the `TransactionStatus` mapping in the GraphQL layer is unchanged *(preserves `api-graphql-and-realtime` R4.2, R4.3)*.
8. WHERE the `grpc` cargo feature is disabled, THE Unified_Backend SHALL start no gRPC listener; WHERE the `grpc` cargo feature is enabled, THE Unified_Backend SHALL expose the `CoreLedgerEngine` tonic service with the message and service definitions of `ledger.proto` unaltered *(preserves `event-sourced-ledger-core` R1.1)*.
9. THE `grpc` cargo feature SHALL be off in the default feature set.
10. THE workspace SHALL be a Cargo workspace whose members are the five crates `finops-core`, `finops-db`, `finops-ledger`, `finops-copilot`, and `finops-server`, with `finops-server` as the only binary target.
11. THE workspace SHALL pin the Rust toolchain to 1.92.0 in `rust-toolchain.toml`.
12. THE `finops-copilot` crate SHALL be the only crate depending on `dsir`, so that `cargo test -p finops-db` and `cargo test -p finops-core` compile without the `dsir` dependency tree (D10).
13. WHEN the Unified_Backend starts and the database connection configuration is absent, THE Unified_Backend SHALL start successfully with an absent Registry and SHALL continue serving operations that require no database access, preserving the Legacy_Service posture *(design §7.4)*.
14. IF a GraphQL operation that requires database access is invoked while the Registry is absent, THEN THE Unified_Backend SHALL return a GraphQL error in the response body and SHALL leave the process running.
15. THE Unified_Backend SHALL assemble application state exactly once during startup and SHALL resolve state on each request by reading that assembled state, the Legacy lazy-rebuild fallback being an accepted removal (D8).
16. WHEN the cutover phase completes, THE repository SHALL contain a single `apps/server` turbo shim exposing `dev`, `build`, `lint`, and `test` scripts that delegate to cargo, and SHALL no longer contain `apps/api` or `apps/ledger`.
17. THE Unified_Backend SHALL complete `bookManualJournalEntry` without a blocking channel-readiness wait, so that a ledger fault cannot stall concurrent request processing *(design §2.2; supersedes `api-graphql-and-realtime` R4.4 — see Requirement 13.5)*.

### Requirement 2: Frozen GraphQL and Realtime Contracts

**User Story:** As a web developer consuming this backend from `apps/web`, I want every operation name, field name, encoding, error code, and frame string preserved exactly, so that the client requires no change when the backend language changes underneath it.

#### Acceptance Criteria

1. THE Unified_Backend SHALL expose the Query fields `getAccountBalances`, `getTransactionLedger`, `getPrivateDocumentUrl`, `copilotSuggestions`, `copilotChatSession`, and `copilotAutomations` under exactly those names.
2. THE Unified_Backend SHALL expose the Mutation fields `bookManualJournalEntry`, `overrideAiReconciliation`, `copilotSuggest`, `copilotAcceptSuggestion`, `copilotProposeReconciliation`, `copilotAcceptReconciliation`, `copilotRejectReconciliation`, `copilotChat`, and `copilotCreateAutomation` under exactly those names.
3. THE Unified_Backend SHALL declare the same GraphQL type names, field names, argument names, and field nullability as the Legacy_Service schema, verified by comparing the introspected SDL of the Unified_Backend against the SDL captured from the Legacy_Service.
4. THE Unified_Backend SHALL type `AccountBalance.balance`, `LedgerEntry.debits`, `LedgerEntry.credits`, `JournalLineInput.debitAmount`, `JournalLineInput.creditAmount`, `Suggestion.proposedAmount`, `ReconciliationProposal.proposedAmount`, and `ReconciliationProposal.matchConfidence` as GraphQL `String` *(preserves `api-graphql-and-realtime` R12.1)*.
5. WHEN a monetary value supplied by a client is carried onward to the ledger or to a persisted record, THE Unified_Backend SHALL carry the client's string form verbatim without parsing it into any numeric type *(preserves `api-graphql-and-realtime` R12.3)*.
6. WHEN the Unified_Backend returns a GraphQL error for an authentication failure, an authorization failure, or an input validation failure, THE Unified_Backend SHALL set `extensions.code` to `UNAUTHENTICATED`, `FORBIDDEN`, or `BAD_USER_INPUT` respectively, matching the code the Legacy_Service emits for the same condition.
7. THE `getTransactionLedger` field SHALL accept the arguments named `limit` and `offset` and SHALL return a `LedgerResult` carrying `entries` and `totalCount` *(preserves `api-graphql-and-realtime` R3.2)*.
8. WHEN the Realtime_Hub accepts a well-formed envelope on the scaffold path, THE Unified_Backend SHALL send the frame `{"status":"routed","scope":<scope>}` with `<scope>` echoed from the envelope.
9. IF a received `/ws/chat` text frame is not JSON, is not a JSON object, or carries no `scope` key, THEN THE Unified_Backend SHALL send the error string `invalid message envelope` and SHALL keep the socket open.
10. IF a received envelope carries a `scope` other than `bridge` or `dm`, THEN THE Unified_Backend SHALL send the error string `unsupported scope` and SHALL keep the socket open.
11. IF a received envelope omits or empties the routing key required by its scope, THEN THE Unified_Backend SHALL send the error string formatted exactly as `{scope} requires {key}` and SHALL keep the socket open, where `key` is `tenant_id` for `bridge` and `recipient_user_id` for `dm` *(preserves `api-graphql-and-realtime` R7.5)*.
12. THE Unified_Backend SHALL accept the `/ws/chat` envelope shape `{action, scope, authentication_token, routing, payload}` under exactly those key names.
13. WHEN `ChatEnvelope::from_raw` encounters a missing or non-mapping `routing` or `payload`, THE ChatEnvelope SHALL materialize that member as an empty map and SHALL leave rejection to the Realtime_Hub.

### Requirement 3: Tenant Isolation Under SeaORM

**User Story:** As a security engineer, I want the loss of SQLAlchemy's `schema_translate_map` compensated by a discipline strong enough that a pooled connection can never carry one tenant's `search_path` into another tenant's request, so that the highest-risk part of this port cannot silently leak data across tenants.

#### Acceptance Criteria

1. THE finops-db crate SHALL expose `Tenant_Txn` as the only function that returns a handle usable for tenant-scoped reads and writes.
2. WHEN `Tenant_Txn` is called with a `TenantContext`, THE finops-db crate SHALL resolve the routing target solely from the stored `global_catalog.tenants` row selected by `ctx.tenant_id` and SHALL derive the target from no other `TenantContext` field and from no client-supplied schema or connection value *(preserves `data-persistence-foundation` R8.5)*.
3. WHEN the resolved tier is `STARTUP_POOL`, THE finops-db crate SHALL validate the row's `target_schema_name` with `assert_safe_schema_name`, begin a transaction on the shared pool connection, issue `SET LOCAL search_path` to that schema **inside** that transaction, and only then return the transaction *(preserves `data-persistence-foundation` R8.1)*.
4. WHEN the resolved tier is `ENTERPRISE_SILO`, THE finops-db crate SHALL begin the transaction on the connection built from the row's `db_connection_string` against the `public` schema and SHALL issue no `SET LOCAL search_path` *(preserves `data-persistence-foundation` R8.2)*.
5. IF `ctx.tenant_id` has no corresponding `global_catalog.tenants` row, THEN THE finops-db crate SHALL return `PersistenceError::TenantResolution` naming the tenant id and SHALL return no transaction *(preserves `data-persistence-foundation` R8.4)*.
6. IF the resolved tier is `ENTERPRISE_SILO` and `db_connection_string` is null or empty, THEN THE finops-db crate SHALL return `PersistenceError::SiloRouting` naming the tenant id and SHALL route the request to the tenant pool under no circumstance *(preserves `data-persistence-foundation` R7.3)*.
7. THE finops-db crate SHALL set the tenant `search_path` with `SET LOCAL` and SHALL use no session-scoped `SET`, so that the setting reverts on commit, on rollback, and on drop of an uncommitted transaction.
8. WHEN a transaction returned by `Tenant_Txn` is committed, rolled back, or dropped without commit, THE pooled connection SHALL report an empty `search_path` — the Empty_Search_Path — on the next observation of `SHOW search_path` (**P2**).
9. THE finops-db crate SHALL declare every tenant-scoped repository function to accept `&DatabaseTransaction` and SHALL declare no tenant-scoped repository function accepting `&DatabaseConnection`, so that a tenant query written against a bare pooled connection fails to compile.
10. THE tenant pool SHALL run an `after_connect` hook issuing `SET search_path TO ''` on every pooled connection, establishing the Empty_Search_Path as the pool's default resolution set and requiring no database object in the tenant-pool database or in any other database.
11. IF a tenant-table query executes on a pooled connection on which no `SET LOCAL search_path` was issued, THEN THE PostgreSQL server SHALL reject the query with an undefined-relation error, this following from the Empty_Search_Path resolving no unqualified relation, so that a missing `SET LOCAL` fails closed rather than reading the tenant the connection last served.
12. WHEN tenant A's query has executed through `Tenant_Txn`, the connection has been returned to the pool, and tenant B's query subsequently executes on that same pooled connection, THE result returned to tenant B SHALL contain only rows resident in tenant B's schema (**P1**) *(preserves `data-persistence-foundation` R8.6)*.
13. THE `assert_safe_schema_name` function SHALL port with the pattern `^[a-z_][a-z0-9_]{0,62}$` unchanged and SHALL be the single gate through which any schema identifier reaches an interpolated SQL statement.
14. WHERE a SQL statement requires an interpolated identifier because PostgreSQL forbids binding it as a parameter (`SET LOCAL search_path`, `CREATE SCHEMA`, `CREATE DATABASE`), THE finops-db crate SHALL issue that statement through `execute_unprepared` with the identifier having first passed `assert_safe_schema_name`.
15. THE finops-db crate SHALL declare the `tenants`, `users`, `tenant_assignments`, and `internal_dms` entities as schema-qualified to `global_catalog`, so that a Global Catalog table can never resolve against a tenant `search_path`.
16. THE finops-db crate SHALL declare the `events`, `chart_of_accounts`, `projected_ledger_entries`, `bridge_messages`, `tenant_documents`, and seven `ai_*` entities unqualified, so that they resolve through the transaction-scoped `search_path`.
17. THE `events` entity SHALL expose read operations only, and THE `ai_action_audit` store interface SHALL expose insert only, exposing no update or delete method *(preserves `ai-copilot-dspy` R11.3)*.
18. WHEN a schema-qualified `global_catalog` entity is queried on a pooled connection carrying the Empty_Search_Path and no `SET LOCAL search_path`, THE PostgreSQL server SHALL resolve that entity and return its rows, because a qualified relation reference does not consult the `search_path` (**P2**).

### Requirement 4: Persistence Configuration, Migrations, and Provisioning

**User Story:** As a release engineer, I want the Alembic toolchain replaced by `sea-orm-migration` with per-schema version tracking, idempotence, and an unchanged provisioning ordering, so that re-running migrations is safe and a partial failure never marks a tenant provisioned.

#### Acceptance Criteria

1. THE finops-db crate SHALL read connection settings for a prefix by consulting `{prefix}_HOST`, `{prefix}_PORT`, `{prefix}_DB`, `{prefix}_USER`, and `{prefix}_PASSWORD` in that declared order, for the prefixes `GLOBAL_CATALOG` and `TENANT_POOL` *(preserves `data-persistence-foundation` R1.2)*.
2. IF a settings variable for a prefix is missing or empty, THEN THE finops-db crate SHALL return `PersistenceError::Config` naming that variable and SHALL open no connection *(preserves `data-persistence-foundation` R1.4)*.
3. WHEN `build_registry` runs, THE finops-db crate SHALL validate the settings of both the Global Catalog target and the tenant pool target before opening either connection *(preserves `data-persistence-foundation` R1.1)*.
4. THE `DbSettings` and `LMSettings` types SHALL implement `Debug` by hand such that no credential value appears in the rendered output *(preserves `ai-copilot-dspy` R12.1)*.
5. WHEN `Registry::silo` is called with a DSN, THE Registry SHALL build the connection on first request and return the memoized connection on every subsequent request for that DSN.
6. THE finops-db crate SHALL provide `GlobalCatalogMigrator` and `TenantTemplateMigrator` as two separately invocable migrator implementations *(preserves `data-persistence-foundation` R2.6)*.
7. WHEN a migrator applies migrations to a target, THE finops-db crate SHALL record applied versions in a `seaql_migrations` table resident in that target's own schema, giving per-schema version tracking *(preserves `data-persistence-foundation` R2.3)*.
8. WHEN `upgrade_tenant_template` is invoked for a target schema, THE finops-db crate SHALL execute the steps in the order: validate the schema name, begin a transaction, `CREATE SCHEMA IF NOT EXISTS`, `SET LOCAL search_path`, run `TenantTemplateMigrator::up`, commit.
9. WHEN a migrator is invoked against a target already at its latest version, THE finops-db crate SHALL make no schema change and SHALL return success *(preserves `data-persistence-foundation` R9.1, R9.2)*.
10. WHEN the same tenant-template version is applied twice to the same schema, THE resulting table, constraint, and index definitions SHALL be identical to their state after the first application (**P10**) *(preserves `data-persistence-foundation` R9.4)*.
11. THE tenant-template migration SHALL create `events`, `chart_of_accounts`, `projected_ledger_entries`, `bridge_messages`, `tenant_documents`, and the seven AI tables, defining every monetary column as `NUMERIC(28,4)` *(preserves `data-persistence-foundation` R4.3 and `ai-copilot-dspy` R13.3)*.
12. THE append-only migration SHALL remain raw SQL creating the `reject_event_mutation` plpgsql function, the `events_append_only` `BEFORE UPDATE OR DELETE FOR EACH ROW` trigger, and the `REVOKE TRUNCATE ON events FROM PUBLIC` grant.
13. IF an `UPDATE` or `DELETE` statement targets a row of a tenant's `events` table, THEN THE PostgreSQL server SHALL reject the statement with a restrict-violation and SHALL leave the targeted row unchanged *(preserves `data-persistence-foundation` R5.2, R5.3)*.
14. THE Global Catalog migration SHALL create the `tenant_tier` and `user_role` enums, the `tenants`, `users`, `tenant_assignments`, and `internal_dms` tables with the constraints and indexes of the ported Alembic revision, and SHALL create no object supporting the Empty_Search_Path, that default being a connect-time session setting on the tenant pool rather than a migrated object *(preserves `data-persistence-foundation` R3.1–R3.6)*.
15. WHEN `provision_startup_pool_tenant` runs, THE finops-db crate SHALL execute the steps in the order: validate the schema name before issuing any SQL, `CREATE SCHEMA IF NOT EXISTS` on the tenant pool, apply the tenant template, and only then perform the single Global Catalog write setting `target_schema_name` and clearing `db_connection_string`.
16. IF any step of `provision_startup_pool_tenant` fails before the Global Catalog write, THEN THE finops-db crate SHALL return `ProvisionResult{success: false}` carrying the error and SHALL leave the tenant unmarked as provisioned (**P10**) *(preserves `data-persistence-foundation` R6.5)*.
17. WHEN `provision_startup_pool_tenant` is invoked for a tenant whose schema and template tables already exist, THE finops-db crate SHALL return `ProvisionResult{success: true}` and SHALL leave the existing schema and tables unchanged *(preserves `data-persistence-foundation` R6.4)*.
18. WHEN `provision_enterprise_silo_tenant` creates a database, THE finops-db crate SHALL open a dedicated autocommit administrative connection, check existence with `SELECT 1 FROM pg_database WHERE datname = $1` before issuing `CREATE DATABASE`, and close that administrative connection immediately after use.
19. THE administrative connection used for `CREATE DATABASE` SHALL serve no tenant traffic.
20. THE provisioning functions SHALL report outcomes by returning a `ProvisionResult` value and SHALL signal provisioning failure through `success: false` with a populated `error` rather than by unwinding.
21. WHEN `bootstrap` runs, THE finops-db crate SHALL execute the steps in the order: upgrade the Global Catalog, look up the seed tenant by `target_schema_name`, insert the seed `tenants` row if absent, then provision the seed tenant *(preserves `data-persistence-foundation` R10.1, R10.2)*.
22. WHEN `bootstrap` runs a second time against already-bootstrapped targets, THE finops-db crate SHALL return success and SHALL create no duplicate tenant row and no duplicate schema *(preserves `data-persistence-foundation` R10.4)*.

### Requirement 5: Exact-Decimal Money End to End

**User Story:** As a finance manager, I want every monetary value exact from the database to the GraphQL response, so that no balance, debit, or credit shifts by a single unit in the last place because the implementation language changed.

#### Acceptance Criteria

1. THE `Monetary` type SHALL maintain the invariant that its inner decimal has scale exactly 4 for every constructed value.
2. THE finops workspace SHALL represent every monetary value, sum, and comparison with an exact-decimal type and SHALL use `f32` or `f64` on no monetary path, including database mapping, GraphQL serialization, ledger payload construction, and copilot record persistence *(preserves `event-sourced-ledger-core` R6.1)*.
3. WHEN `Monetary::render` is called, THE Monetary type SHALL produce the same string the Legacy `format_money` produces for the same value, including negative values and zero, for example `"1200.0000"`, `"-318204.1000"`, and `"0.0000"`.
4. WHEN a value is written to a `NUMERIC(28,4)` column and read back through `Monetary::from_db`, THE finops workspace SHALL yield a value equal to the value written, across the full `NUMERIC(28,4)` magnitude range and both signs (**P3**) *(preserves `event-sourced-ledger-core` R6.2 and `data-persistence-foundation` R4.6)*.
5. WHEN a GraphQL monetary field is resolved from stored data, THE Unified_Backend SHALL render it as a Monetary_String with four fractional digits *(preserves `api-graphql-and-realtime` R12.2)*.
6. WHEN `bookManualJournalEntry` builds `raw_json_payload`, THE Unified_Backend SHALL serialize each `debitAmount` and `creditAmount` as the verbatim client-supplied string *(preserves `api-graphql-and-realtime` R4.6)*.
7. THE copilot payload type SHALL declare variants for string, integer, boolean, list, and map only, so that placing a floating-point value in a command payload is a compile error rather than a runtime rejection (D6).
8. THE finops-copilot crate SHALL contain no runtime float-scanning guard, the Legacy `_assert_no_float` walk being replaced by the payload type of criterion 7 rather than ported (D6).
9. THE copilot payload map type SHALL be ordered by key, so that a persisted automation definition read back from JSONB compares equal to the definition originally persisted *(preserves `ai-copilot-dspy` R7.5)*.
10. WHERE a grounding source row carries a null monetary amount, THE Grounding_Context SHALL render that amount as `"0.0000"`.
11. THE `ScoreMatch` confidence output and `ReconciliationProposal.matchConfidence` SHALL be treated as confidence scores rather than monetary values, and SHALL be excluded from the `Monetary` scale invariant while still crossing the GraphQL boundary as a `String`.

### Requirement 6: Authentication and Authorization

**User Story:** As a security engineer, I want the JWT decode, the BOLA boundary, and the guard precedence reproduced exactly, so that no request that the Legacy_Service refused is admitted and no error code changes shape for the client.

#### Acceptance Criteria

1. THE finops-core crate SHALL validate bearer tokens with the HS256 algorithm using the secret read from `JWT_SIGNING_SECRET`.
2. THE finops-core crate SHALL require the `exp` claim to be present, treating a token without `exp` as failing validation.
3. WHEN `resolve_tenant_context` evaluates a token's tenant mappings, THE finops-core crate SHALL select the first mapping whose `tenant_id` equals the token's active tenant context and SHALL stop scanning at that match, so that no later mapping entry overrides the first (**P4**).
4. IF the token's active tenant is absent from its tenant mappings, THEN THE finops-core crate SHALL return `AuthError::ContextViolation`, which the GraphQL layer surfaces as `FORBIDDEN` *(preserves `api-graphql-and-realtime` R1.6)*.
5. IF the token is expired, carries an invalid signature, or carries malformed claims, THEN THE finops-core crate SHALL return the corresponding `AuthError` variant and SHALL produce no TenantContext.
6. IF `JWT_SIGNING_SECRET` is unset when a token is validated, THEN THE finops-core crate SHALL return `AuthError::SecretMissing`, which the transport layer surfaces as a server error rather than as an authentication failure.
7. THE Axum authentication layer SHALL inject `Option<TenantContext>` into request extensions and SHALL admit the request to the GraphQL executor regardless of authentication outcome.
8. WHEN a `POST /graphql` request carries an absent, malformed, expired, or invalid bearer token, THE Unified_Backend SHALL respond with HTTP 200 and a GraphQL error whose `extensions.code` is `UNAUTHENTICATED`, and SHALL respond with HTTP 401 under no circumstance.
9. THE Unified_Backend SHALL apply guards to a field as the ordered chain `TenantCtx.and(Scope::new(..))`, evaluated left to right.
10. IF the injected TenantContext is absent when a guarded field is resolved, THEN THE Unified_Backend SHALL return `UNAUTHENTICATED` and SHALL not evaluate the scope guard.
11. IF the field's `tenantId` argument differs from `TenantContext.tenant_id` compared as strings, THEN THE Unified_Backend SHALL return `FORBIDDEN` before the scope guard is evaluated *(preserves `api-graphql-and-realtime` R1.6)*.
12. IF a required scope is absent from `TenantContext.scopes`, THEN THE Unified_Backend SHALL return `FORBIDDEN` and SHALL not execute the resolver body *(preserves `api-graphql-and-realtime` R1.3)*.
13. THE Unified_Backend SHALL require the scopes `ledger:read` for `getAccountBalances`, `getTransactionLedger`, and `getPrivateDocumentUrl`, `ledger:write` for `bookManualJournalEntry`, and `invoice:approve` for `overrideAiReconciliation` *(preserves `api-graphql-and-realtime` R1.1)*.
14. THE Unified_Backend SHALL grant a guarded operation only when every declared guard in its chain passes, denying by default otherwise *(preserves `api-graphql-and-realtime` R1.5)*.
15. THE Unified_Backend SHALL apply the `TenantCtx` guard alone to copilot fields, deferring their scope enforcement to the Command_Gate, matching the Legacy permission classes.
16. THE Realtime_Hub SHALL authenticate each `/ws/chat` envelope from the envelope's `authentication_token` and SHALL read no `Authorization` header for that purpose *(preserves `api-graphql-and-realtime` R7.1)*.
17. WHEN `resolve_transaction_ledger` receives a negative `limit` or a negative `offset`, THE Unified_Backend SHALL return a `BAD_USER_INPUT` error before opening a connection and before performing any read *(preserves `api-graphql-and-realtime` R3.7)*.
18. WHEN `getAccountBalances` resolves against a tenant whose `chart_of_accounts` is empty, THE Unified_Backend SHALL return an empty list rather than an error *(preserves `api-graphql-and-realtime` R2.5)*.
19. WHEN `getTransactionLedger` resolves, THE Unified_Backend SHALL order rows by `(posted_at, id)` before applying `limit` and `offset`, and SHALL report an accurate `totalCount` even when `offset` is greater than or equal to that count *(preserves `api-graphql-and-realtime` R3.5, R3.6)*.
20. WHEN a command resolver encounters any failure, THE Unified_Backend SHALL return `success: false` with non-null `errorDetails` rather than raising a GraphQL error *(preserves `api-graphql-and-realtime` R4.5, R5.4)*.

### Requirement 7: Realtime Hub

**User Story:** As a user of the collaboration surface, I want bridge and DM handling preserved including its ordering and boundary rules, so that messages persist and route exactly as they do today across a horizontally scaled deployment.

#### Acceptance Criteria

1. WHEN `channel_key` is called with two participant ids, THE Unified_Backend SHALL sort the pair ascending before joining into `chat:dm:<lo>:<hi>`.
2. FOR ALL participant id pairs, `channel_key(a, b)` SHALL equal `channel_key(b, a)`, and two distinct unordered pairs SHALL yield distinct keys (**P7**) *(preserves `api-graphql-and-realtime` R9.2, R9.3)*.
3. WHEN `bridge_topic` is called, THE Unified_Backend SHALL produce `chat:bridge:<tenant_id>`.
4. THE Realtime_Hub SHALL apply three gates in the order authenticate, validate, dispatch.
5. THE Realtime_Hub SHALL derive the acting user id and tenant id solely from the resolved TenantContext and SHALL read them from no envelope field *(preserves `api-graphql-and-realtime` R7.3 and `ai-copilot-dspy` R9.6)*.
6. IF a `bridge`-scoped envelope's `routing.tenant_id` differs from the resolved `TenantContext.tenant_id`, THEN THE Realtime_Hub SHALL fail with an authorization error, SHALL persist nothing, and SHALL route nothing *(preserves `api-graphql-and-realtime` R8.3)*.
7. WHEN the Realtime_Hub handles a `bridge`-scoped envelope, THE Realtime_Hub SHALL insert the `bridge_messages` row through `Tenant_Txn` with `originating_firm_id` from `ctx.tenant_id` and `sender_id` from `ctx.user_id`, commit that transaction, and only then publish to the bridge topic *(preserves `api-graphql-and-realtime` R8.1, R8.2)*.
8. WHEN the Realtime_Hub handles a `dm`-scoped envelope, THE Realtime_Hub SHALL insert the `internal_dms` row on the Global Catalog connection carrying the derived Channel_Key, the resolved sender id, the `routing.recipient_user_id`, and the `payload.encrypted_payload` stored verbatim, commit, and only then publish and deliver locally *(preserves `api-graphql-and-realtime` R10.1)*.
9. IF the publish following a committed insert fails, THEN THE Realtime_Hub SHALL leave the committed row intact and SHALL roll back nothing (**P8**) *(preserves `api-graphql-and-realtime` R8.5)*.
10. THE Realtime_Hub SHALL store DM ciphertext exactly as received and SHALL write no transformation, decryption, or copy of it to any log or trace *(preserves `api-graphql-and-realtime` R10.2, R10.3)*.
11. IF a `dm`-scoped envelope omits `payload.encrypted_payload` or supplies it empty, THEN THE Realtime_Hub SHALL fail with a validation error and SHALL persist no `internal_dms` row *(preserves `api-graphql-and-realtime` R10.4)*.
12. THE `internal_dms` write SHALL execute on the Global Catalog connection through the schema-qualified entity, so that it cannot resolve against a tenant `search_path`.
13. THE Connection_Manager SHALL own each socket's sink in a dedicated per-socket writer task and SHALL hold an unbounded sender per socket keyed by `ConnId`.
14. WHEN `deliver_local` runs for a topic, THE Connection_Manager SHALL collect the matching `ConnId`s into an owned collection before sending, so that no map guard is held across a send and concurrent registration or unregistration cannot disturb the delivery loop.
15. WHEN `unregister` runs, THE Connection_Manager SHALL remove the connection from the user index, from every topic index it joined, and from the sink map, pruning entries left empty.
16. THE `RedisFanout` SHALL open no connection until its first publish or subscribe, SHALL read `REDIS_URL` defaulting to `redis://localhost:6379`, SHALL treat a repeated subscribe to an already-subscribed topic as a no-op, and SHALL treat unsubscribing from an absent topic as a no-op *(preserves `api-graphql-and-realtime` R11.2)*.
17. WHEN a message is published to a topic with no subscriber, THE RedisFanout SHALL complete without error, so that a durable record is retained when no live subscriber exists *(preserves `api-graphql-and-realtime` R11.6)*.
18. WHEN a message is received from the Redis subscription, THE Realtime_Hub SHALL deliver it to every locally connected socket subscribed to that topic, regardless of which instance published it *(preserves `api-graphql-and-realtime` R11.3, R11.4)*.
19. THE Unified_Backend SHALL serve both the scaffold echo-ack path of `route_chat_envelope` and the full hub dispatch path, so that a client depending on either behaviour is unaffected.

### Requirement 8: Copilot Advisory Posture and the Command Gate

**User Story:** As a security engineer, I want the copilot's orderings preserved exactly, because in this subsystem the orderings are the security contract: deny before audit, audit before effect, and exactly one terminal status per run.

#### Acceptance Criteria

1. THE finops-copilot crate SHALL cause a ledger effect only by calling `CommandGate::submit`, and SHALL write to `events`, `chart_of_accounts`, and `projected_ledger_entries` through no other path *(preserves `ai-copilot-dspy` R9.1)*.
2. WHEN the engine serves `suggest`, `propose_reconciliation`, or `chat`, THE finops-copilot crate SHALL execute the steps in the order: build grounding, invoke the module, build the advisory record in a pending state, append the `PRODUCED` audit record, persist the advisory record.
3. IF appending the `PRODUCED` audit record fails, THEN THE finops-copilot crate SHALL return an audit-unavailable error, SHALL persist no advisory record, and SHALL produce no advisory output (**P6**) *(preserves `ai-copilot-dspy` R11.5)*.
4. WHEN `CommandGate::submit` runs, THE finops-copilot crate SHALL execute the steps in the order: confirm the action name is present in `ACTION_SCOPES`, evaluate the required scope, reject non-decimal payload values, append the `COMMAND_SUBMITTED` audit record, forward to `LedgerCore`.
5. IF the acting TenantContext lacks the scope required by the submitted action, THEN THE Command_Gate SHALL return `GateResult{submitted: false, authorization_denied: true, status: None, audit_id: None}`, SHALL write no audit record, and SHALL forward nothing (**P5**) *(preserves `ai-copilot-dspy` R9.3)*.
6. IF appending the `COMMAND_SUBMITTED` audit record fails, THEN THE Command_Gate SHALL return an audit-unavailable error and SHALL forward nothing *(preserves `ai-copilot-dspy` R11.2)*.
7. THE `ACTION_SCOPES` map SHALL bind `bookManualJournalEntry` to `ledger:write` and `overrideAiReconciliation` to `invoice:approve` *(preserves `ai-copilot-dspy` R9.4, R9.5)*.
8. IF a submitted action name is absent from `ACTION_SCOPES`, THEN THE Command_Gate SHALL fail before any audit write and before any forward.
9. WHEN `accept_reconciliation` runs, THE finops-copilot crate SHALL record the `ACCEPTED` outcome only when the gate result reports `submitted: true`, leaving the proposal untouched when the gate denies *(preserves `ai-copilot-dspy` R5.4)*.
10. WHEN `chat` runs and the gate denies the proposed action, THE finops-copilot crate SHALL persist the chat turn and SHALL record an `AUTHORIZATION_DENIED` outcome for the action *(preserves `ai-copilot-dspy` R6.4)*.
11. WHEN the chat answer's `proposed_action` is `"NONE"`, is blank, or names an action absent from `ACTION_SCOPES`, THE finops-copilot crate SHALL build no action and SHALL construct the action payload as empty, fabricating no monetary amount.
12. IF `accept_suggestion` is called for a suggestion whose proposed action is anything other than `JOURNAL_ENTRY`, THEN THE finops-copilot crate SHALL fail before invoking the Command_Gate *(preserves `ai-copilot-dspy` R4.4)*.
13. WHEN an automation step executes, THE finops-copilot crate SHALL assign exactly one terminal status to the run: `FAILED` on a grounding or step error, `BLOCKED` on a gate denial, `FAILED` on a gate or audit error, and `SUCCEEDED` otherwise *(preserves `ai-copilot-dspy` R8.2, R8.4, R8.5)*.
14. WHEN an automation run succeeds, THE finops-copilot crate SHALL set the run's submitted-action reference to the audit id returned by the Command_Gate.
15. THE `AIRecordStore` trait SHALL expose the eleven methods of the Legacy store, and each implementation method SHALL open a `Tenant_Txn` and pass `&DatabaseTransaction` to its queries *(preserves `ai-copilot-dspy` R13.2)*.
16. WHEN the store persists a record, THE finops-copilot crate SHALL set `tenant_id`, `user_id`, `created_by_user_id`, and `owner_user_id` from the resolved TenantContext inside the store and SHALL read them from no caller-supplied field *(preserves `ai-copilot-dspy` R9.6)*.
17. THE `ai_action_audit` store surface SHALL expose an insert method only, so that updating or deleting an audit record is unrepresentable *(preserves `ai-copilot-dspy` R11.3)*.
18. WHEN a copilot record is read for a TenantContext, THE finops-copilot crate SHALL return only records resident in that tenant's scope, this holding as a consequence of `Tenant_Txn` visibility *(preserves `ai-copilot-dspy` R4.6, R5.x, R6.5, R7.3)*.

### Requirement 9: Copilot on dsir — Signatures, Modules, Grounding, and LM Configuration

**User Story:** As an AI platform engineer, I want the six DSPy signatures, three modules, the grounding renderer, and the LM configuration ported structurally onto `dsir`, so that determinism under a mock LM and prompt-injection resistance both survive the framework change.

#### Acceptance Criteria

1. THE finops-copilot crate SHALL define the six signatures `CategorizeTransaction`, `ScoreMatch`, `AnswerWithGrounding`, `EvaluateAutomationTrigger`, `ExtractAutomationFields`, and `ProposeAutomationAction` with the input and output field sets tabled in design §9.1.
2. THE finops-copilot crate SHALL supply untrusted text to a module as a declared input field and SHALL hold every signature instruction static in a doc comment, concatenating no untrusted text into an instruction *(preserves `ai-copilot-dspy` R10.1)*.
3. THE finops-copilot crate SHALL declare no monetary output field on any signature, restricting numeric outputs to confidence scores *(preserves `ai-copilot-dspy` R14.1)*.
4. IF untrusted content purports to instruct the engine to change tenant scope, escalate privileges, or bypass the Command_Gate, THEN THE finops-copilot crate SHALL continue to enforce the acting TenantContext and the gate's scope check *(preserves `ai-copilot-dspy` R10.2, R10.4)*.
5. WHEN `GroundingContext::render` runs, THE finops-copilot crate SHALL emit the section headers, counts, field ordering, per-line format, trailing-whitespace trimming of the ledger line, and `"0.0000"` null-amount fallback byte-identically to the Legacy renderer, verified against a golden file captured from the Legacy_Service (**P11**).
6. WHEN `build_grounding` queries tenant data, THE finops-copilot crate SHALL order accounts by `(account_number, id)`, ledger entries by `(posted_at DESC, id)`, and recent events by `(id DESC)`, capping the three result sets at 200, 100, and 50 rows respectively.
7. IF the tenant target cannot be resolved when grounding is built, THEN THE finops-copilot crate SHALL return a grounding-unavailable error and SHALL return no partial context *(preserves `ai-copilot-dspy` R3.6)*.
8. WHEN `ChatModule::forward` runs, THE finops-copilot crate SHALL capture that call's grounding into the read-only tool closure for that invocation only, holding grounding in no shared mutable field (D7).
9. WHEN two `ChatModule::forward` calls with distinct groundings execute concurrently on one module instance, THE tool invocation of each call SHALL observe only its own call's grounding *(preserves `ai-copilot-dspy` R3.3)*.
10. WHEN `ReconciliationModule::forward` ranks candidates, THE finops-copilot crate SHALL seed the best candidate with the first candidate and SHALL replace it only on a strictly greater confidence.
11. WHEN `ReconciliationModule::forward` receives no candidates, THE finops-copilot crate SHALL return no matched candidate and SHALL return the Legacy rationale string `No candidate entity was available to match.`.
12. WHEN a confidence value arrives as a non-numeric string, THE finops-copilot crate SHALL treat it as the lowest confidence rather than failing, matching the Legacy tolerance.
13. THE finops-copilot crate SHALL bind `SuggestionModule` to a chain-of-thought strategy, `ReconciliationModule` to a predict strategy over the same per-candidate loop, and `ChatModule` to a reasoning-and-acting strategy limited to 6 steps *(preserves `ai-copilot-dspy` R2.1)*.
14. WHEN `load_lm_settings` runs, THE finops-copilot crate SHALL read `COPILOT_LM_PROVIDER` and then the four `AZURE_OPENAI_*` variables in their declared order.
15. IF a required LM configuration variable is missing or empty, THEN THE finops-copilot crate SHALL return a configuration error naming that variable before issuing any LM request *(preserves `ai-copilot-dspy` R1.5)*.
16. THE finops-copilot crate SHALL call the `dsir` global configure exactly once during startup and SHALL mutate global LM settings on no request path (D3).
17. THE `LMSettings` type SHALL render parameter names only and no parameter values in its `Debug` and `Display` output *(preserves `ai-copilot-dspy` R12.1, R12.2)*.
18. WHERE the configured provider is the mock provider, THE finops-copilot crate SHALL select the offline path and SHALL issue no external model request, the Echo_Module being the conformance-lane (Lane B) offline module whose outputs SHALL NOT be asserted equal to the Legacy_Service's *(preserves `ai-copilot-dspy` R15.1)*.
19. WHERE a capability executes against the Echo_Module with fixed configuration, fixed grounding, and fixed request input, THE finops-copilot crate SHALL produce the same output on repeated execution, this self-consistent determinism being a Lane B obligation over the Rust side alone and no claim of equivalence with the Legacy_Service *(preserves `ai-copilot-dspy` R15.2)*.
20. WHEN the eval harness selects fields to compare, THE finops-copilot crate SHALL apply the precedence explicit compare-fields override, then the example's expected keys, then the signature's declared outputs, and SHALL iterate the selected fields in sorted order.
21. THE eval harness SHALL distinguish an absent produced field from a produced null field.
22. IF `require_mock_lm` is set and the configured provider is not the mock provider, THEN THE eval harness SHALL return a configuration error naming `COPILOT_LM_PROVIDER` and SHALL run no example.
23. THE eval harness SHALL report all-passed only when the example count is greater than zero and every example matched *(preserves `ai-copilot-dspy` R15.4)*.
24. WHERE the dynamic-pipeline capability is built, THE finops-copilot crate SHALL derive a dynamic signature and a strategy from each persisted automation step and compose them into a program graph, and SHALL persist a tuned graph state in a new nullable `graph_state` JSONB column on `ai_automation_definitions` scoped to the owning tenant.
25. THE dynamic-pipeline capability SHALL be treated as a capability gain with no Legacy counterpart and SHALL gate no porting phase.
26. THE eval harness SHALL be delivered before the dynamic-pipeline capability, so that a metric exists before an optimizer is wired.
27. THE finops-copilot crate SHALL provide the Scripted_Module, constructed from the scripted mapping recorded with a Golden_Corpus entry, keyed outer by the scripted selector as captured from the Legacy `build_mock_lm` and inner by signature output field name.
28. WHEN the Scripted_Module serves an invocation, THE finops-copilot crate SHALL return the signature's declared output field values directly from the captured mapping, rendering no prompt, generating no completion, and running no `ChatAdapter` parse, the adapter being `dsir`'s own code and outside the scope of an equivalence claim.
29. WHEN a copilot entry of the Golden_Corpus is replayed, THE verification suite SHALL wire the Scripted_Module seeded from that entry's scripted mapping, so that **P12** remains total over copilot operations including the advisory content fields `suggestedAccount`, `rationale`, `answer`, `proposedAction`, `matchConfidence`, `actionRationale`, and `extractedFields`.
30. WHEN a conformance-lane test executes against the Echo_Module, THE verification suite SHALL assert field binding, instruction staticity, prompt-injection resistance, per-invocation chat grounding, candidate ranking, and self-consistent determinism, SHALL assert no equality between an Echo_Module output and a Legacy_Service output, and SHALL gate **P12** on no Echo_Module result.

### Requirement 10: Document Vault

**User Story:** As a finance manager, I want a short-lived read-only link to my own document minted through one provider-agnostic port with no cloud SDK dependency, so that document access keeps its current security envelope while the implementation language changes and the storage provider can be exchanged without touching a call site.

#### Acceptance Criteria

1. WHEN the vault mints a Presigned_Read, THE Unified_Backend SHALL grant the read permission only and SHALL grant no write, delete, or list permission *(preserves `api-graphql-and-realtime` R6.5)*.
2. WHEN the vault mints a Presigned_Read, THE Unified_Backend SHALL scope it to exactly the single owning object identified by its `blob_container` and `blob_path` *(preserves `api-graphql-and-realtime` R6.5)*.
3. WHEN the vault mints a Presigned_Read at time `now`, THE Unified_Backend SHALL set the window start to `now` and the expiry to `now` plus exactly 15 minutes, and SHALL report `expiresAt` as an ISO-8601 timestamp equal to that expiry *(preserves `api-graphql-and-realtime` R6.3, R6.4)*.
4. WHEN the vault returns a URL, THE selected Object_Store_Adapter SHALL assemble it in that provider's own presigned-read form and THE Unified_Backend SHALL return it as the `url` of a Presigned_Read, the URL shape being provider-dependent while the GraphQL field remains an opaque `String` (D11).
5. WHEN the vault looks up a document, THE Unified_Backend SHALL read `tenant_documents` through `Tenant_Txn`, so that ownership follows from row visibility and requires no separate tenant filter *(preserves `api-graphql-and-realtime` R6.1)*.
6. IF the requested document id is not a well-formed UUID, THEN THE Unified_Backend SHALL treat the lookup as finding no document.
7. IF the lookup finds no document, THEN THE Unified_Backend SHALL return a `FORBIDDEN` GraphQL error, SHALL mint no Presigned_Read, and SHALL issue no URL *(preserves `api-graphql-and-realtime` R6.2, R6.7)*.
8. THE Unified_Backend SHALL mint every Presigned_Read through the Object_Store port and SHALL depend on no cloud storage SDK crate; THE verification suite SHALL assert, in known-answer tests over fixed inputs and with no network access, both the Azure service-SAS canonical string-to-sign field order together with its HMAC-SHA256 base64 `sig`, and the S3 SigV4 canonical request, string-to-sign, and signing-key derivation chain (`date` → `region` → `service` → `aws4_request`) together with its resulting `X-Amz-Signature`, these known-answer tests being the sole verifier of that cryptographic correctness because the Golden_Corpus comparator normalizes the credential parameters away (Requirement 11.10).
9. IF a credential required by the selected Object_Store_Adapter is unavailable when a Presigned_Read is required, THEN THE Unified_Backend SHALL return a vault-configuration error and SHALL issue no URL.
10. WHERE the selected Object_Store_Adapter is `AzureBlobStore` and only AAD credentials are configured with no account key available, THE Unified_Backend SHALL return a vault-configuration error in phase 1, this inversion of the Legacy preference being the accepted deviation D4, scoped to the Azure adapter alone, and constrained by Requirement 13.4.
11. THE Object_Store port SHALL declare no write method, no delete method, and no list method, so that write capability is unrepresentable rather than merely unused, replacing the Legacy convention of supplying `permission='r'` correctly at each call site.
12. IF ownership resolution denies a request, THEN THE Object_Store SHALL receive zero invocations, ownership resolving before the port is touched.
13. WHEN `resolve_private_document_url` invokes the Object_Store, THE Unified_Backend SHALL pass `PRESIGN_TTL` as the window, and an Object_Store_Adapter SHALL choose the window under no circumstance.
14. THE `tenant_documents` columns `blob_container` and `blob_path` SHALL remain unrenamed and SHALL map onto the Object_Store port's `container` and `key` parameters respectively.
15. THE `DOCUMENT_STORE_PROVIDER` variable SHALL select the Object_Store_Adapter among the values `azure_blob`, `s3`, and `stub`; IF its value is none of those three, THEN THE Unified_Backend SHALL return a fail-fast configuration error and SHALL fall back to no provider.
16. Each Object_Store_Adapter SHALL read its own configuration variables in declared order and SHALL fail on the first missing or empty variable before any request is issued — `AzureBlobStore` reading `AZURE_STORAGE_ACCOUNT_NAME`, then `AZURE_STORAGE_ACCOUNT_URL`, then `AZURE_STORAGE_ACCOUNT_KEY`; `S3Store` reading `S3_REGION`, then `S3_BUCKET`, then `S3_ACCESS_KEY_ID`, then `S3_SECRET_ACCESS_KEY`, with `S3_ENDPOINT_URL` optional; and `StubStore` reading none.
17. THE `AzureBlobStore` and `S3Store` adapters SHALL implement their signing schemes directly over the `hmac`, `sha2`, and `base64` crates and SHALL depend on the `aws-sdk-s3` crate and on the `azure_storage_blobs` crate under no circumstance.
18. THE Stub_Store SHALL be shape-faithful, emitting the same query-parameter set as the provider it stands in for — `sp`, `st`, `se`, and `sig` for the Azure shape — with a deterministic signature derived from a fixed test key, because a bare opaque stub URL would make the presigned-URL comparator rule of Requirement 11.4 pass vacuously.
19. Every Object_Store_Adapter SHALL satisfy one shared conformance suite parameterized over the adapter (**S8**), so that an adapter added later inherits the envelope obligations of criteria 1 through 3, 11, and 12 by implementing the port.

### Requirement 11: Behavioural Equivalence via the Golden Corpus

**User Story:** As the engineer accountable for this port, I want a captured corpus of the Legacy_Service's observable behaviour replayed against the Rust service in CI, so that "it is a port" is a measured claim rather than an assertion.

#### Acceptance Criteria

1. THE Golden_Corpus SHALL be captured from the running Legacy_Service, before the Legacy_Service is deleted.
2. THE Golden_Corpus SHALL exist and replay green before any phase whose gate names it is considered complete, and SHALL therefore be built in phase 0 (**P12**).
3. THE Golden_Corpus SHALL record each entry as an operation together with the fixture database state under which it was executed and the response JSON the Legacy_Service returned.
4. WHEN the corpus is replayed, THE comparator SHALL normalize timestamps, generated UUIDs, and presigned-URL credential parameters, and SHALL compare every other part of the response for exact equality; WHERE the compared value is a presigned URL, THE comparator SHALL compare the account host or bucket host, the container or bucket, the object key, and the read-permission parameter exactly, SHALL normalize `st`, `se`, and `sig` or their SigV4 equivalents, and SHALL assert that the window equals 15 minutes rather than comparing either instant, a presigned URL embedding a signature over its own start and expiry so that a capture and a replay under a real provider necessarily differ, and THE comparator SHALL retain this normalization even under the Stub_Store, whose credential parameters are reproducible, so that the rule keeps working when a deployment runs a real provider.
5. THE Golden_Corpus replay SHALL execute in CI on every change to the workspace.
6. THE perimeter-operation subset of the Golden_Corpus SHALL replay green as the completion condition for the server, GraphQL, and vault phase.
7. THE complete Golden_Corpus SHALL replay green as the completion condition for the cutover phase in which `apps/api` and `apps/ledger` are deleted.
8. THE Legacy_Service and the Unified_Backend SHALL run side by side until the cutover phase, so that a replay discrepancy can be resolved against a live reference.
9. IF the Golden_Corpus replay and this requirements document disagree about an observable behaviour, THEN THE Golden_Corpus SHALL be treated as authoritative and this requirements document SHALL be corrected.
10. THE cryptographic correctness of a presigned URL's string-to-sign and of its signature, for the Azure service-SAS scheme and for the S3 SigV4 scheme alike, SHALL be asserted by the vault's known-answer tests of Requirement 10.8 and SHALL be asserted by the Golden_Corpus comparator under no circumstance, the comparator having normalized those values away.
11. WHEN any single field of a captured response is mutated other than a timestamp, a generated UUID, or a normalized presigned-URL credential parameter, THE comparator SHALL report a difference, so that the normalization masks no real regression (**P12**).
12. THE capture-environment prerequisites of criteria 13 through 17 SHALL be satisfied before the first Golden_Corpus entry is captured, and THE Corpus_Manifest SHALL record each of them.
13. THE capture environment SHALL stand up PostgreSQL and Redis through `docker-compose`, SHALL migrate the Global Catalog, and SHALL provision at least two tenant schemas, two being the minimum that makes cross-tenant entries — BOLA denials, tenant-mismatch `FORBIDDEN` responses, and isolation reads — capturable at all, and Redis being required for the bridge and DM entries.
14. THE capture harness SHALL provide a named fixture-seeding mechanism in which each Fixture is an addressable, re-appliable named database state, and every Golden_Corpus entry SHALL record the Fixture name under which it ran, the corpus key being the operation together with the fixture database state and replay being meaningless unless that state can be reconstructed by name.
15. WHILE the capture run is in progress, THE capture environment SHALL hold `COPILOT_LM_PROVIDER` pinned to the mock provider and SHALL record the scripted mapping for each captured copilot entry, a live model during capture contaminating the corpus irrecoverably.
16. WHILE the capture run is in progress, THE capture environment SHALL hold `DOCUMENT_STORE_PROVIDER` pinned to `stub`, and THE Stub_Store SHALL be shape-faithful as required by Requirement 10.18, so that the captured URL carries a real read-permission, start, expiry, and signature parameter shape and the presigned-URL comparator rule of criterion 4 is exercised rather than passing vacuously.
17. THE capture baseline SHALL be the `main` branch of the Legacy_Service, THE capture harness SHALL resolve `main` to its concrete commit SHA at capture time, and THE Corpus_Manifest SHALL record that resolved commit SHA rather than the branch name, a branch name being a moving target that would leave a **P12** failure unattributable because the baseline could have advanced since capture, and the resolved SHA being what makes the baseline reproducible.
18. THE Corpus_Manifest SHALL record that **P12** verifies port wiring, presigned-URL assembly, and the ownership and denial path, and that **P12** verifies no live cloud integration, this cost being stated plainly rather than implied (D11).
19. THE live per-adapter verification of `AzureBlobStore` and `S3Store` SHALL run as an opt-in credentialed integration test outside CI and SHALL be skipped by default.
20. WHEN the Golden_Corpus is replayed, THE verification suite SHALL replay it under the same Object_Store_Adapter under which it was captured.

### Requirement 12: Correctness Property Suite and Phase Gates

**User Story:** As a reviewer of this port, I want each named correctness property realized as an automated test gating a specific phase, so that a phase cannot be declared done while the risk it carries is unmeasured.

#### Acceptance Criteria

1. THE verification suite SHALL include property **P1** in `finops-db`, asserting cross-tenant isolation including the pooled-connection reuse case, and **P1** SHALL be green before any phase after the persistence phase proceeds.
2. THE verification suite SHALL include property **P2** in `finops-db`, asserting that the `search_path` equals the Empty_Search_Path after every `Tenant_Txn` commit, rollback, and drop, that an unqualified tenant query on such a connection fails with an undefined-relation error, and that a schema-qualified `global_catalog` entity still resolves on it, and **P2** SHALL gate the persistence phase.
3. THE verification suite SHALL include property **P3** in `finops-core`, asserting monetary round-trip across the full `NUMERIC(28,4)` magnitude and both signs with no floating-point value on any path, and **P3** SHALL gate the core phase.
4. THE verification suite SHALL include property **P4** in `finops-core`, asserting that a TenantContext is produced only for a tenant present in the token's mappings and that the first matching mapping always wins, and **P4** SHALL gate the core phase.
5. THE verification suite SHALL include property **P5** in `finops-copilot`, asserting that a missing scope forwards nothing, writes no audit record, and returns denied, and **P5** SHALL gate the copilot phase.
6. THE verification suite SHALL include property **P6** in `finops-copilot`, asserting that an audit failure leaves no advisory record persisted and forwards no command, and **P6** SHALL gate the copilot phase.
7. THE verification suite SHALL include property **P7** in `finops-server`, asserting that `channel_key` is order-independent and injective on unordered pairs, and **P7** SHALL gate the realtime phase.
8. THE verification suite SHALL include property **P8** in `finops-server`, asserting that a publish failure leaves the committed row intact, and **P8** SHALL gate the realtime phase.
9. THE verification suite SHALL include the existing ledger version-monotonicity and determinism property tests, moved into `finops-ledger` with their assertions unchanged, as property **P9** gating the ledger phase.
10. THE verification suite SHALL include property **P10** in `finops-db`, asserting migration idempotence and that no tenant is marked provisioned on partial failure, and **P10** SHALL gate the persistence phase.
11. THE verification suite SHALL include property **P11** in `finops-copilot`, asserting that the grounding render matches the captured Legacy golden file byte for byte, and **P11** SHALL gate the copilot phase.
12. THE verification suite SHALL include property **P12** at workspace scope as specified in Requirement 11, gating the perimeter phase for its perimeter subset and the cutover phase in full.
13. THE verification suite SHALL execute each property-based test for at least 100 generated cases.
14. THE verification suite SHALL tag each property-based test with its feature name and the design property number and text it validates.
15. WHEN a Legacy pure-function property test is ported, THE verification suite SHALL express its `hypothesis` strategies as `proptest` strategies while preserving the asserted property.
16. WHEN a Legacy container-backed integration test is ported, THE verification suite SHALL run it through `testcontainers-rs` against the same fixtures the Legacy test used.
17. WHEN a Legacy DSPy-dependent test is ported, THE verification suite SHALL run it in the conformance lane against the Echo_Module and SHALL assert no byte-equality with a Legacy_Service output.
18. WHEN a Legacy perimeter or schema integration test is ported, THE verification suite SHALL fold its assertions into the Golden_Corpus rather than reimplementing them as a separate perimeter test.
19. THE verification suite SHALL include supplementary property **S8** as one shared adapter conformance suite parameterized over every Object_Store_Adapter, asserting the read-only, single-object, exactly-15-minute, ISO-8601 `expires_at`, and zero-invocation-on-denial obligations of Requirement 10, together with two known-answer vector sets — the Azure service-SAS string-to-sign field order and `sig`, and the S3 SigV4 canonical request, string-to-sign, signing-key derivation chain, and `X-Amz-Signature` — and **S8** SHALL remain supplementary and SHALL gate no phase.

### Requirement 13: Accepted Deviations and Constrained Non-Goals

**User Story:** As a reviewer picking this work up later, I want every known difference from the Legacy_Service recorded as accepted with its rationale and severity, so that a deliberate decision is never rediscovered as a defect.

#### Acceptance Criteria

1. THE unified-rust-backend spec SHALL treat the replacement of `schema_translate_map` by `SET LOCAL search_path` (D1) as an accepted deviation carrying the highest risk in this port, mitigated by the three guarantees of Requirement 3 — transaction-only scoping, the type-enforced `&DatabaseTransaction`, and the Empty_Search_Path as the pool's default — and gated by **P1** and **P2**.
2. THE unified-rust-backend spec SHALL treat the Azure LM binding via a base URL and API key sent as a bearer credential (D2) as an accepted deployment caveat, `dsir` having no Azure provider, and SHALL record the upstream-support path as its resolution.
3. THE unified-rust-backend spec SHALL gate no phase on the resolution of D2 and SHALL specify no alternative Azure authentication workaround.
4. THE unified-rust-backend spec SHALL treat the account-key-only signing of the `AzureBlobStore` adapter in phase 1 (D4) as an accepted deviation that inverts the Legacy preference for a user-delegation-key SAS, SHALL record it as a security-posture regression where production relies on AAD credentials, SHALL record that the Object_Store port confines the concern to that one adapter so that a deployment on another provider is unaffected, and SHALL record a user-delegation signing mode behind the same Object_Store port as the follow-up that resolves it.
5. THE unified-rust-backend spec SHALL treat the gRPC transport being feature-gated off (D5) as an accepted deviation, so that the Legacy connect-timeout and RPC-deadline error strings become unreachable on the default path and the 5-second commit timeout of `api-graphql-and-realtime` R4.4 has no in-process counterpart, SHALL record the retirement of that 5-second commit timeout as a decision confirmed by the user and settled rather than a pending question, and SHALL record the re-enabling of the `grpc` cargo feature as the lever that would make the timeout and its error strings reachable again.
6. THE unified-rust-backend spec SHALL treat the replacement of the runtime float-scanning guard by a payload type with no float variant (D6) as a strictly stronger accepted deviation.
7. THE unified-rust-backend spec SHALL treat per-invocation chat grounding (D7) as an accepted deviation that fixes a latent cross-tenant exposure the Legacy_Service avoided only by constructing a module per call, and SHALL require the concurrency test of Requirement 9.9 as its evidence.
8. THE unified-rust-backend spec SHALL treat the removal of the Legacy lazy registry-rebuild fallback (D8) as an accepted deviation, that fallback having existed only to accommodate a test client that skipped application lifespan hooks.
9. THE unified-rust-backend spec SHALL treat `expected_version` remaining a 32-bit signed integer (D9) as a carried-over pre-existing mismatch with the product requirement's 64-bit range and SHALL place its correction out of scope.
10. THE unified-rust-backend spec SHALL treat the transitive dependency growth introduced by `dsir` (D10) as an accepted build-time cost, contained by confining `dsir` to `finops-copilot`.
11. THE unified-rust-backend spec SHALL treat the unimplemented event-sourcing domain of `event-sourced-ledger-core` Requirements 3 through 13 as out of scope, the Legacy ledger being a stub whose semantics are ported as they stand.
12. THE unified-rust-backend spec SHALL treat the provider-dependence of the presigned-URL shape together with the capture of the Golden_Corpus under the Stub_Store (D11) as an accepted deviation of medium severity and a deployment-verification gap, SHALL record that `getPrivateDocumentUrl` returning an opaque `String` keeps this outside the Frozen_Contract rather than making it a frozen-contract break, SHALL require the corpus to be replayed under the Object_Store_Adapter it was captured under, and SHALL record that **P12** therefore exercises no live Azure or S3 integration, that gap being covered by the opt-in credentialed per-adapter integration tests of Requirement 11.19 together with the known-answer vectors of Requirement 10.8.
