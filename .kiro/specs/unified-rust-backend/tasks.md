# Implementation Plan

Task groups follow the phased plan in design §14. **Phase gates are hard**: a group whose gate property is red blocks every group that depends on it. Group 2 (`finops-db`) is the hardest gate — every later group is built on a cross-tenant leak if P1/P2 are not green.

Property-test tasks are marked **[PBT]** and name the design property they realize.

---

- [x] 1. Workspace skeleton and golden-corpus capture (phase 0)
- [x] 1.1 Stand up the pinned Legacy capture environment (prerequisite to corpus capture)
  - Bring up PostgreSQL and Redis through `docker-compose`, migrate the Global Catalog, and provision **at least two** tenant schemas — two being the minimum that makes cross-tenant entries (BOLA denials, tenant-mismatch `FORBIDDEN`, isolation reads) capturable at all, with Redis required for the bridge and DM entries
  - Add a named fixture-seeding mechanism in which each fixture is an addressable, re-appliable **named** database state, reconstructable by name at replay time
  - Pin `COPILOT_LM_PROVIDER` to the mock provider for the entire capture run, so no live model can contaminate the corpus
  - Pin `DOCUMENT_STORE_PROVIDER=stub` for the entire capture run, so the corpus is captured through the `StubStore` adapter and replay uses that same adapter
  - Make the stub **shape-faithful**: it emits the *same query-parameter set* as the provider it stands in for — `sp`/`st`/`se`/`sig` for the Azure shape — with a deterministic signature derived from a fixed test key, so the presigned-URL comparator rule is genuinely **exercised** rather than passing vacuously; a bare opaque stub URL would leave no `sp` to compare exactly, no `st`/`se` to normalize, and no window to assert
  - Make the capture baseline the **`main` branch** of the Legacy Python service, and have the harness **resolve `main` to its concrete commit SHA at capture time** and record **that resolved SHA — not the branch name** — in the corpus manifest; a branch name is a moving target that would leave a P12 failure unattributable once `main` advances past the capture point
  - Record every prerequisite in the corpus manifest — the resolved Legacy commit SHA, the fixture names, the mock-provider pin, and the stub-provider pin
  - _Requirements: 11.12, 11.13, 11.14, 11.15, 11.16, 11.17, 11.18, 11.20_

- [x] 1.2 Create the Cargo workspace and pin the toolchain
  - Add a root `Cargo.toml` with `members = ["crates/*"]` and the five crate skeletons `finops-core`, `finops-db`, `finops-ledger`, `finops-copilot`, `finops-server`, with `finops-server` as the only binary target
  - Add `rust-toolchain.toml` pinning channel `1.92.0`
  - Add a test asserting `cargo metadata` shows exactly those five members, one binary, and `dsir` absent from the dependency closure of `finops-core`, `finops-db`, and `finops-ledger`
  - _Requirements: 1.10, 1.11, 1.12_

- [x] 1.3 Capture the golden corpus from the running Python service
  - Build a capture harness that, for each frozen operation, seeds a fixture database state, invokes the Python service, and records `(operation, fixture state, response JSON)` to a corpus file, recording the **fixture name** on every entry
  - Capture, for every copilot entry, the exact per-entry `build_mock_lm` scripted mapping (the dict-of-dicts of scripted outputs) that produced that entry, so Lane A can seed `ScriptedModule::from_corpus` from it at replay
  - Capture the Python GraphQL SDL via introspection as a golden file
  - Capture `format_money` output over a spread of values including negatives, zero, and both magnitude extremes
  - Capture `GroundingContext.render` output for a set of grounding fixtures including null amounts and cap-exceeding row counts
  - Capture the error-code responses for each authentication, authorization, and validation failure condition
  - _Requirements: 11.1, 11.3, 11.14, 11.15, 9.27, 5.3, 9.5, 2.3, 2.6_

- [x] 1.4 Build the corpus comparator and wire replay into CI
  - Implement a comparator that normalizes timestamps, generated UUIDs, **and presigned-URL credential parameters**, and compares every other part of the response for exact equality; normalize generated UUIDs to positional placeholders while still asserting referential consistency within an entry
  - For a presigned URL, compare the account-or-bucket host, the container or bucket, the object key, and the read-permission parameter value **exactly**; normalize `st`, `se`, and `sig` or their SigV4 equivalents; and **assert the window equals 15 minutes** instead of comparing either instant — a presigned URL embeds a signature over its own start and expiry, so every capture and every replay under a real provider necessarily differ
  - Add the replay job to CI so it runs on every workspace change
  - _Requirements: 11.4, 11.5, 11.10_

- [x] 1.5 [PBT] Property test: comparator is not permissive
  - **Property P12 (anti-permissiveness half)**: for any single-field mutation of a captured response other than a timestamp, a generated UUID, or a normalized presigned-URL credential parameter (`st`, `se`, `sig`, or their SigV4 equivalents), the comparator reports a difference — the normalization masks no real regression
  - _Requirements: 11.4, 11.11_

- [x] 1.6 Implement `finops-core` money
  - Add `Monetary` as a newtype over `rust_decimal::Decimal` with the scale-4 invariant, `from_db`, `try_from_str`, `render`, `as_decimal`, and `MONETARY_SCALE`
  - Add a static check (or CI lint) rejecting `f32`/`f64` in the monetary modules
  - _Requirements: 5.1, 5.2, 5.3_

- [x] 1.7 [PBT] Property test: money round-trip and render equivalence
  - **Property P3**: for any decimal in the `NUMERIC(28,4)` range of either sign, `from_db` round-trips to an equal value with scale 4, and `render` equals the captured Python `format_money` output
  - Assert both signs and the magnitude extremes are generated
  - _Requirements: 5.1, 5.2, 5.3, 5.4, 5.5_

- [x] 1.8 Port `assert_safe_schema_name` into `finops-core`
  - Port `SCHEMA_NAME_PATTERN`, `is_safe_schema_name`, and `assert_safe_schema_name` with the `^[a-z_][a-z0-9_]{0,62}$` pattern unchanged, plus the `UnsafeSchemaName` error
  - _Requirements: 3.13_

- [x] 1.9 [PBT] Property test: schema-name gate
  - **Property**: for any string, `is_safe_schema_name` agrees with the pattern; every accepted name is at most 63 characters and within the permitted charset; injection-shaped inputs are rejected
  - Port the Legacy `test_db_identifiers_property` strategies to `proptest`
  - _Requirements: 3.13, 12.15_

- [x] 1.10 Implement `finops-core` auth
  - Add `TenantMapping`, `TenantContext`, `AuthError` with the five ported variants, and `resolve_tenant_context` using `jsonwebtoken` HS256 with `exp` required and the secret read from `JWT_SIGNING_SECRET`
  - Select the first mapping whose tenant matches the active tenant and break on that match
  - _Requirements: 6.1, 6.2, 6.3, 6.4, 6.5, 6.6_

- [x] 1.11 [PBT] Property test: BOLA boundary
  - **Property P4**: a context is produced only for a tenant present in the token's mappings, and for any mapping list containing two or more entries for the active tenant with conflicting scopes, the resolved context equals the earliest match
  - Include generated corruptions (past expiry, flipped signature byte, dropped `exp`) asserting no context is produced
  - Port the Legacy `test_auth_bola_property` strategies
  - _Requirements: 6.2, 6.3, 6.4, 6.5, 12.15_

- [x] 1.12 Implement `finops-core` chat envelope
  - Add `ChatEnvelope`, `from_raw`, `routing_key`, `routing_value`, and `EnvelopeError`, normalizing absent or non-mapping `routing`/`payload` to empty maps and leaving rejection to the hub
  - _Requirements: 2.12, 2.13_

---

- [ ] 2. Persistence layer `finops-db` (phase 1 — HARD GATE: do not proceed until P1, P2, P10 are green)
- [x] 2.1 Implement configuration and the connection registry
  - Add `DbSettings` with a hand-written `Debug` that renders no password, `load_settings` reading `{prefix}_HOST|PORT|DB|USER|PASSWORD` in declared order and returning `PersistenceError::Config(var)` on the first missing or empty one, and `PersistenceError` with the five ported variants
  - Add `Registry` with `global_catalog`, `tenant_pool`, a `DashMap` of memoized per-DSN silos, `silo`, and `close_all`; `build_registry` validates both targets before opening either connection
  - Configure the tenant pool's `after_connect` hook to issue `SET search_path TO ''` on every pooled connection, establishing an **empty** default resolution set; nothing is created in any database to support it, an empty search path being a connect-time session setting rather than an object
  - _Requirements: 4.1, 4.2, 4.3, 4.4, 4.5, 3.10_

- [x] 2.2 [PBT] Property test: configuration reports the first missing variable
  - **Property S12**: for any subset of unset or empty variables the error names the first missing one in declared order and no connection is opened
  - _Requirements: 4.1, 4.2_

- [x] 2.3 [PBT] Property test: credentials never render
  - **Property S9**: for any secret value placed in `DbSettings`, the `Debug` output contains no substring of it
  - _Requirements: 4.4_

- [x] 2.4 Define the SeaORM entities
  - Define `tenants`, `users`, `tenant_assignments`, and `internal_dms` schema-qualified to `global_catalog`
  - Define `events`, `chart_of_accounts`, `projected_ledger_entries`, `bridge_messages`, `tenant_documents`, and the seven `ai_*` tables unqualified
  - Expose `events` as read-only and `ai_action_audit` as insert-only with no update or delete method
  - Map every monetary column through `rust_decimal`
  - _Requirements: 3.15, 3.16, 3.17, 5.2_

- [x] 2.5 Implement `tenant_txn` and target resolution
  - Add `ResolvedTarget`, `resolve_target` deriving the target solely from the `global_catalog.tenants` row selected by `ctx.tenant_id`, and `tenant_txn`
  - For `STARTUP_POOL`: validate the schema name, begin the transaction, then issue `SET LOCAL search_path` inside it before returning
  - For `ENTERPRISE_SILO`: use the DSN connection against `public` with no `SET LOCAL`
  - Return `TenantResolution` for an unknown tenant and `SiloRouting` for a null or empty DSN, with no fallback to the pool
  - Declare every tenant-scoped repository function to take `&DatabaseTransaction`
  - _Requirements: 3.1, 3.2, 3.3, 3.4, 3.5, 3.6, 3.7, 3.9, 3.14_

- [x] 2.6 Add a compile-fail test for the transaction discipline
  - Add a `trybuild` compile-fail case asserting a tenant query written against `&DatabaseConnection` does not typecheck
  - _Requirements: 3.9_

- [x] 2.7 [PBT] Property test: tenant isolation across pooled-connection reuse
  - **Property P1**: for any two tenants and any row sets, after tenant A's transaction completes and the connection returns to the pool, tenant B's read returns exactly tenant B's rows; and perturbing every `TenantContext` field other than `tenant_id` leaves the resolved target unchanged
  - Force pool reuse (pool size 1) and run against `testcontainers-rs` Postgres
  - _Requirements: 3.2, 3.12, 3.15, 3.16_

- [x] 2.8 [PBT] Property test: `search_path` never leaks
  - **Property P2**: for any sequence of `tenant_txn` uses each ended by commit, rollback, or drop without commit, `SHOW search_path` afterwards comes back **EMPTY**; and for any tenant table, an unqualified query on a pooled connection with no `SET LOCAL` fails with an undefined-relation error
  - Assert additionally that a **schema-qualified `global_catalog` entity still resolves** and returns its rows on that same empty-`search_path` connection, a qualified relation reference not consulting the search path
  - _Requirements: 3.7, 3.8, 3.10, 3.11, 3.18_

- [-] 2.9 [PBT] Property test: resolution ordering and routing failures
  - **Property**: for any pool tenant the statement sequence begins `BEGIN` then `SET LOCAL search_path` before any tenant query; for any silo tenant no `SET LOCAL` is issued; for any unknown tenant id or empty-ish silo DSN the call errs and the pool connection sees no statements for that request
  - _Requirements: 3.3, 3.4, 3.5, 3.6_

- [~] 2.10 Hand-port the Global Catalog migration
  - Implement `m0001_create_global_catalog`: the `tenant_tier` and `user_role` enums, and the `tenants`, `users`, `tenant_assignments`, and `internal_dms` tables with the ported constraints and indexes
  - Create **no** object supporting the empty default `search_path` — that default is a connect-time session setting installed on the tenant-pool connections in a *different* database, not a migrated object
  - _Requirements: 4.14_

- [~] 2.11 Hand-port the tenant-template migrations
  - Implement `m0001_create_tenant_template_tables` creating `events`, `chart_of_accounts`, `projected_ledger_entries`, `bridge_messages`, `tenant_documents`, and the seven AI tables with every monetary column as `NUMERIC(28,4)`
  - Implement `m0002_enforce_events_append_only` as raw SQL: the `reject_event_mutation` plpgsql function, the `events_append_only` `BEFORE UPDATE OR DELETE FOR EACH ROW` trigger, and `REVOKE TRUNCATE ON events FROM PUBLIC`
  - _Requirements: 4.11, 4.12_

- [~] 2.12 Implement the migrators
  - Add `GlobalCatalogMigrator`, `TenantTemplateMigrator`, `upgrade_global_catalog`, and `upgrade_tenant_template` executing validate, begin, `CREATE SCHEMA IF NOT EXISTS`, `SET LOCAL search_path`, `up`, commit in that order with `seaql_migrations` resident in the target schema
  - _Requirements: 4.6, 4.7, 4.8, 4.9_

- [~] 2.13 [PBT] Property test: migration idempotence and append-only enforcement
  - **Property P10 (idempotence half)**: for any tenant schema, the schema snapshot after applying the template twice equals the snapshot after one application over tables, constraints, and indexes; applying to one target leaves another target's version table untouched; two independent empty databases receive identical Global Catalog schemas
  - **Property**: for any `events` row set and any `UPDATE`/`DELETE` statement shape, the statement is rejected and the table snapshot is unchanged
  - **Property**: for all monetary columns, `information_schema` reports `numeric(28,4)`
  - Port the Legacy `test_db_migration_idempotency_property` and `test_db_append_only_events_property` fixtures
  - _Requirements: 4.7, 4.10, 4.11, 4.13, 4.14, 12.16_

- [~] 2.14 Implement provisioning and bootstrap
  - Add `ProvisionResult` and `provision_startup_pool_tenant` executing validate-before-any-SQL, `CREATE SCHEMA IF NOT EXISTS`, template application, and only then the single Global Catalog write
  - Add `provision_enterprise_silo_tenant` using a dedicated autocommit admin connection with a `pg_database` existence pre-check, closed immediately and never serving tenant traffic
  - Add `BootstrapResult` and `bootstrap` executing upgrade, seed lookup by `target_schema_name`, conditional insert, then provisioning
  - Return `ProvisionResult` on failure rather than unwinding
  - _Requirements: 4.15, 4.17, 4.18, 4.19, 4.20, 4.21_

- [~] 2.15 [PBT] Property test: no tenant marked provisioned on partial failure
  - **Property P10 (ordering half)**: for any injected failure at any provisioning step preceding the Global Catalog write, the result reports failure and the `tenants` row is unchanged; the catalog write is the last statement; re-provisioning an existing schema succeeds and changes nothing; for any number of bootstrap runs at least one, exactly one seed tenant row and one schema exist
  - _Requirements: 4.15, 4.16, 4.17, 4.20, 4.22_

- [~] 2.16 Silo provisioning integration test
  - Integration test (not property): silo provisioning against a real Postgres asserting the existence pre-check, autocommit execution, immediate admin-connection close, and idempotence on a second run
  - Port the Legacy `test_silo_provisioning_idempotency_integration` fixtures
  - _Requirements: 4.18, 4.19, 12.16_

---

- [ ] 3. Ledger absorption `finops-ledger` (phase 2)
- [~] 3.1 Define the `LedgerCore` port boundary
  - Add `CommitCommand`, `CommitOutcome`, `RebuildOutcome`, the `LedgerCore` trait, and the `MIN_EXPECTED_VERSION`, `MAX_EXPECTED_VERSION`, `EXECUTION_CODE_VALIDATION_ERROR` constants, with field sets mirroring `ledger.proto` and the Legacy `LedgerCommitResult`
  - _Requirements: 1.3, 1.7_

- [~] 3.2 Implement `InProcessLedger` with the ported stub semantics
  - `commit` returns success with `expected_version + 1` in range, and failure with non-empty `error_details` out of range; `rebuild` returns complete with zero events reprocessed
  - _Requirements: 1.4, 1.5, 1.6_

- [~] 3.3 Retain the tonic surface behind a disabled feature
  - Move the proto and tonic server behind `#[cfg(feature = "grpc")]`, leave `grpc` out of the default feature set, and leave `ledger.proto` unaltered
  - Add tests asserting no listener is bound on the default build and the proto file matches its baseline
  - _Requirements: 1.8, 1.9_

- [~] 3.4 [PBT] Move the existing ledger property tests unchanged
  - **Property P9**: move `version_monotonicity_prop.rs` and `determinism_prop.rs` into `finops-ledger` with their assertions unchanged
  - Assert for any in-range `expected_version` the outcome is success with `expected_version + 1`, for any out-of-range value the outcome is failure with non-empty details, and repeated identical commits produce identical outcomes
  - _Requirements: 1.4, 1.5, 1.6, 12.9_

---

- [ ] 4. Server, GraphQL, and vault `finops-server` (phase 3)
- [~] 4.1 Assemble application state and the router
  - Add `AppState` holding the optional `Registry`, `Arc<dyn LedgerCore>`, optional copilot engine, hub, and `vault: Arc<dyn ObjectStore>` (the adapter selected by `DOCUMENT_STORE_PROVIDER`), and `build_router`
  - Serve `GET /health` returning `{"status":"ok"}` unauthenticated, `POST /graphql`, and the `/ws/chat` upgrade from one router
  - Build state once in `main` with no lazy-rebuild fallback; start successfully with an absent `Registry` when DB configuration is missing
  - _Requirements: 1.1, 1.2, 1.13, 1.15_

- [~] 4.2 Implement the authentication layer
  - Inject `Option<TenantContext>` into request extensions, admitting the request to the executor regardless of authentication outcome, and surface `SecretMissing` as a server error rather than an authentication failure
  - _Requirements: 6.6, 6.7, 6.8_

- [~] 4.3 Implement the guards
  - Add `TenantCtx` and `Scope` guards emitting `UNAUTHENTICATED` then `FORBIDDEN`, compared as strings for `tenantId`, plus the `REQUIRED_SCOPES` const map keyed by the frozen operation names
  - Compose as `TenantCtx.and(Scope::new(..))`; apply `TenantCtx` alone to copilot fields
  - _Requirements: 6.9, 6.10, 6.11, 6.12, 6.13, 6.14, 6.15_

- [~] 4.4 [PBT] Property test: guard precedence
  - **Property S4**: for all combinations of (context present, `tenantId` match, scope held), the emitted code matches the precedence table — including tenant-mismatch `FORBIDDEN` winning over scope `FORBIDDEN` when both hold — the resolver body does not run on denial, and an invalid bearer yields HTTP 200 with an `UNAUTHENTICATED` body and never HTTP 401
  - For all frozen scope-table entries, holding only that scope permits and dropping it denies
  - _Requirements: 6.8, 6.10, 6.11, 6.12, 6.13, 6.14_

- [~] 4.5 Implement the GraphQL types and schema
  - Port the Strawberry types to `SimpleObject`/`InputObject`, compose `RootQuery` and `RootMutation` as `MergedObject`, and preserve every frozen operation name, argument name, field name, nullability, and `String`-typed monetary field
  - _Requirements: 2.1, 2.2, 2.3, 2.4, 2.7, 5.11_

- [~] 4.6 [PBT] Property test: SDL equivalence
  - **Property S1**: for all fields in the captured Python SDL, the Rust SDL declares the same type name, field name, argument names, and nullability; for all frozen monetary fields the declared type is `String`
  - _Requirements: 2.3, 2.4, 2.7, 5.11_

- [~] 4.7 Implement the read resolvers
  - `resolve_account_balances` returning an empty vector for an empty table; `resolve_transaction_ledger` rejecting negative `limit`/`offset` with `BAD_USER_INPUT` before opening any connection, ordering by `(posted_at, id)`, and reporting an accurate `totalCount` past the end
  - Render monetary fields through `Monetary::render`
  - _Requirements: 6.17, 6.18, 6.19, 5.5_

- [~] 4.8 [PBT] Property test: pagination
  - **Property S11**: for any row set and non-negative `(limit, offset)` the page equals the corresponding slice of the totally ordered rows and `totalCount` equals the full count; for any negative `limit` or `offset` the response is `BAD_USER_INPUT` with zero database statements issued
  - _Requirements: 6.17, 6.19_

- [~] 4.9 Implement the command resolvers
  - `resolve_book_manual_journal_entry` serializing amounts verbatim as client strings into `raw_json_payload` and calling `LedgerCore::commit`; `resolve_override_ai_reconciliation` forwarding with no AI matching
  - Never raise: every failure becomes `success: false` with non-null `errorDetails`
  - _Requirements: 1.17, 2.5, 5.6, 6.20_

- [~] 4.10 [PBT] Property test: monetary pass-through
  - **Property S2**: for any client-supplied monetary string, the value in `raw_json_payload` equals the input byte for byte with no intermediate numeric parse
  - Port the Legacy `test_graphql_money_passthrough_property` intent
  - _Requirements: 2.5, 5.6_

- [~] 4.11 Implement the object store port and document lookup
  - Add `vault/port.rs` with `PresignedRead { url, expires_at }` and `trait ObjectStore { provider(); presign_read(container, key, now, ttl) }`, declaring **no write, delete, or list method** so write capability is unrepresentable rather than merely unused — the same structural trick as the float-free payload type, and strictly stronger than the Legacy per-call-site `permission='r'` convention
  - Add `PRESIGN_TTL` of exactly 15 minutes and `DOCUMENT_STORE_PROVIDER_ENV`; select the adapter over `azure_blob` | `s3` | `stub`, **failing fast on an unrecognised value with no fallback** to stub or to any other provider
  - Add `DocumentRecord` and `lookup_document` reading `tenant_documents` through `tenant_txn`, so ownership follows from row visibility with no separate tenant filter to forget; treat a non-UUID document id as finding no document
  - Add `resolve_private_document_url` passing `PRESIGN_TTL` as the window so an adapter never chooses it, denying with `FORBIDDEN` and **zero store invocations** when the acting tenant does not own the row — ownership resolves before the port is touched
  - Map `blob_container` → `container` and `blob_path` → `key` **without renaming the columns**, which stay frozen as ported from the Python migration
  - _Requirements: 10.1, 10.2, 10.3, 10.5, 10.6, 10.7, 10.9, 10.11, 10.12, 10.13, 10.14, 10.15_

- [~] 4.12 Implement the three adapters
  - Add `vault/adapters/azure_blob.rs` — `AzureBlobStore` minting a service SAS by HMAC-SHA256 over the canonical string-to-sign, base64-encoded, with the read-only permission
  - Add `vault/adapters/s3.rs` — `S3Store` minting a SigV4 presigned GET: canonical request, string-to-sign, and the signing-key chain `date → region → service → aws4_request`, yielding `X-Amz-Signature`
  - Add `vault/adapters/stub.rs` — `StubStore`, deterministic and **shape-faithful**, signing from a fixed test key with no network, serving corpus capture, CI, and local dev
  - Have each adapter read its own configuration variables **in declared order, failing on the first missing or empty one before any request is issued** — `AZURE_STORAGE_ACCOUNT_NAME`, `AZURE_STORAGE_ACCOUNT_URL`, `AZURE_STORAGE_ACCOUNT_KEY`; `S3_REGION`, `S3_BUCKET`, `S3_ACCESS_KEY_ID`, `S3_SECRET_ACCESS_KEY` with `S3_ENDPOINT_URL` optional; and none for the stub
  - Implement both signing schemes directly over `hmac`/`sha2`/`base64` with **no `aws-sdk-s3` and no `azure_storage_blobs` dependency**, and add a dependency assertion that neither cloud SDK crate is in the dependency closure
  - Return `VaultConfigurationError` from `AzureBlobStore` when only AAD credentials are configured and no account key is available (D4)
  - _Requirements: 10.4, 10.8, 10.10, 10.16, 10.17, 10.18_

- [~] 4.13 [PBT] Property test: adapter conformance suite and known-answer vectors
  - **Property S8 (invariant half)**: write **one shared conformance suite parameterized over every adapter** — `AzureBlobStore`, `S3Store`, and `StubStore` alike — asserting that for any container, object key, and issue time the minted URL grants read permission and no other, scopes to exactly that one object, has `expiry - start == 15 minutes`, renders `expiresAt` as ISO-8601, and is assembled in that adapter's fixed URL shape; and that for any document the acting tenant does not own, the adapter records **zero invocations**
  - **Property S8 (known-answer half)**: add **two known-answer vector sets, with no network** — Azure's canonical string-to-sign field order together with its exact HMAC-SHA256/base64 `sig`, and S3's canonical request, string-to-sign, signing-key derivation chain, and exact `X-Amz-Signature`
  - State in the test module that **this suite is the SOLE verifier of cryptographic correctness for both schemes**, because the corpus comparator normalizes the signature parameters away — P12 asserts nothing about them
  - State that a future adapter **inherits these obligations by implementing the trait**: no adapter carries its own copy of the assertions, so a newly added adapter cannot weaken the envelope
  - _Requirements: 10.1, 10.2, 10.3, 10.4, 10.8, 10.19, 11.10, 12.19_

- [~] 4.14 Add opt-in live-provider integration tests
  - Add **opt-in, credentialed, per-adapter live integration tests that run outside CI and are skipped by default** — one per real adapter (`AzureBlobStore`, `S3Store`) — asserting that a minted URL actually retrieves the object from the live provider and that the window expires
  - Note explicitly that this covers the gap **P12 cannot**: P12 verifies port wiring, presigned-URL assembly, and the ownership/denial path, but exercises **no live cloud integration** because the corpus is captured under `StubStore` (D11)
  - _Requirements: 11.18, 11.19, 13.12_

- [~] 4.15 Add degraded-mode and concurrency coverage
  - For each DB-touching operation, assert that invoking it with an absent `Registry` returns a GraphQL error and leaves the process running
  - Assert concurrent journal-entry mutations against a failing ledger complete without the Legacy multi-second stall
  - _Requirements: 1.14, 1.17_

- [~] 4.16 [PBT] Property test: perimeter behavioural equivalence
  - **Property P12 (perimeter subset)**: for all perimeter corpus entries, the normalized Rust response equals the normalized Python response, including every error `extensions.code`
  - Copilot corpus entries replay through the **Lane A** `ScriptedModule` seeded from each entry's captured scripted mapping, so P12 stays **total** over the seven advisory content fields (`suggestedAccount`, `rationale`, `answer`, `proposedAction`, `matchConfidence`, `actionRationale`, `extractedFields`); no `EchoModule` result is evaluated here
  - Fold the Legacy `test_cqrs_integration` and schema-perimeter assertions into the corpus rather than reimplementing them
  - _Requirements: 2.6, 9.29, 11.4, 11.6, 12.18_

---

- [ ] 5. Realtime (phase 4)
- [~] 5.1 Port the pure routing functions
  - Add `channel_key` sorting the pair before joining, `bridge_topic`, the `REDIS_URL`/default and scope constants, and `route_chat_envelope` with the exact scaffold error strings and ack frame
  - _Requirements: 2.8, 2.9, 2.10, 2.11, 7.1, 7.3_

- [~] 5.2 [PBT] Property test: channel key
  - **Property P7**: for any two participant ids `channel_key(a,b) == channel_key(b,a)`, and distinct unordered pairs yield distinct keys; for any tenant id `bridge_topic` yields the fixed-prefix form
  - Port the Legacy `test_channel_key_property` strategies
  - _Requirements: 7.1, 7.2, 7.3_

- [~] 5.3 [PBT] Property test: WebSocket routing branch table
  - **Property S3**: for any raw JSON value, `route_chat_envelope` returns exactly the frame its branch prescribes, the socket stays open in every branch, and absent or non-mapping `routing`/`payload` normalize to empty maps without erroring
  - Port the Legacy `test_ws_routing_property` strategies
  - _Requirements: 2.8, 2.9, 2.10, 2.11, 2.13_

- [~] 5.4 Implement the connection manager
  - Add `ConnId`, `ConnectionManager` with `by_user`, `by_topic`, reverse `topics`, and sink maps, a per-socket writer task owning the sink, `register`, `unregister` pruning emptied entries, and `deliver_local` collecting `ConnId`s before sending
  - _Requirements: 7.13, 7.14, 7.15_

- [~] 5.5 [PBT] Property test: connection-manager state model
  - **Property S10**: for any sequence of register/unregister operations the indexes match a reference model with no dangling `ConnId`; for any interleaving of registration with a delivery there is no deadlock or panic and every continuously-registered socket receives the frame
  - _Requirements: 7.14, 7.15_

- [~] 5.6 Implement the Redis fanout
  - Add `RedisFanout` opening nothing until first use, a multiplexed publish connection and a dedicated subscribe connection, an idempotent subscribe set, a no-op unsubscribe for an absent topic, and a no-op publish to a topic with no subscriber
  - _Requirements: 7.16, 7.17_

- [~] 5.7 [PBT] Property test: fanout subscription model
  - **Property S10 (fanout half)**: for any sequence of subscribe/unsubscribe calls the subscribed set matches the model and no connection opens before the first call
  - _Requirements: 7.16_

- [~] 5.8 Implement the hub dispatch
  - Add `HubError`, `authenticate_envelope`, `handle_bridge`, `handle_dm`, and `dispatch` applying the three gates in order authenticate, validate, dispatch
  - Derive acting identity solely from the resolved context; reject a bridge tenant mismatch with nothing persisted or routed; persist and commit before publishing in both scopes; write `internal_dms` on the catalog connection with ciphertext stored verbatim; reject an absent or empty `encrypted_payload`
  - _Requirements: 7.4, 7.5, 7.6, 7.7, 7.8, 7.10, 7.11, 7.12, 7.19_

- [~] 5.9 [PBT] Property test: persist before publish
  - **Property P8**: for any bridge or DM envelope the durable row is visible on an independent connection before the publish is attempted, and with the fanout failing the committed row remains present and is not rolled back
  - _Requirements: 7.7, 7.8, 7.9_

- [~] 5.10 [PBT] Property test: identity provenance and gate ordering
  - **Property S5 (realtime half)**: for any envelope carrying adversarial identity fields, the persisted `sender_id` and tenant equal the token's values; for any envelope with any combination of defects, the reported error is the earliest gate's; for any mismatched bridge tenant pair, no row and no publish occur
  - **Property**: for any ciphertext string, the stored value equals the input and no log line contains it
  - _Requirements: 7.4, 7.5, 7.6, 7.10_

- [~] 5.11 Cross-instance fan-out integration test
  - Integration test (not property): two hub instances against one Redis, asserting delivery to a socket on the non-publishing instance, and that publishing to a topic with no subscriber succeeds
  - _Requirements: 7.17, 7.18_

---

- [ ] 6. Copilot on dsir (phase 5)
- [~] 6.1 Port the errors, models, and payload type
  - Add the copilot error type and `PayloadValue`/`Payload` with variants for string, integer, boolean, list, and key-ordered map only, deleting rather than porting the runtime float guard
  - Add a `trybuild` compile-fail case asserting an `f64` cannot be placed in a `Payload`
  - _Requirements: 5.7, 5.8, 5.9_

- [~] 6.2 Port the six signatures
  - Declare `CategorizeTransaction`, `ScoreMatch`, `AnswerWithGrounding`, `EvaluateAutomationTrigger`, `ExtractAutomationFields`, and `ProposeAutomationAction` with the design's input/output field sets, untrusted text as a declared input field, static doc-comment instructions, and no monetary output field
  - _Requirements: 9.1, 9.2, 9.3_

- [~] 6.3 [PBT] Property test: signature metadata and injection resistance — **Lane B (conformance, non-gating)**
  - **Property**: for all signatures the declared field sets match the design table, no output field is monetary, and rendering with two different input values leaves the instruction text identical
  - **Property S5 (injection half)**: for any adversarial untrusted string, the resolved context and the gate decision equal those obtained for benign text
  - This is a **Lane B** test: it runs the real dsir modules against `EchoModule`, asserts invariants over the Rust side alone, **asserts no byte-equality with any Legacy output**, and gates P12 on nothing
  - Port the Legacy `test_copilot_prompt_injection_resistance_property` and `test_copilot_module_conformance_property` against `EchoModule`
  - _Requirements: 9.1, 9.2, 9.3, 9.4, 9.30, 12.17_

- [~] 6.4 Port the LM configuration and both offline modules
  - Add the provider and Azure env-var constants, `LMSettings` with hand-written `Debug`/`Display` rendering parameter names only, `load_lm_settings` reading the provider then the four Azure variables in declared order and failing on the first missing one before any request, `configure_lm_once` called once at startup, and the Azure base-URL/model mapping
  - Wire `EchoModule::from_signature(&sig, StrategyKind::Predict)` as the **Lane B conformance** offline module — the deterministic offline model behind the mock provider, whose outputs are never asserted equal to a Legacy output
  - Add `ScriptedModule` as the **Lane A replay** module: `ScriptedModule::from_corpus` building the outer-selector / inner-output-field-name map from a corpus entry's captured scripted block, and `forward` returning the signature's declared output field values **directly** — no prompt render, no completion generated, no `ChatAdapter` parse (the adapter is dsir's own code and outside the scope of an equivalence claim)
  - _Requirements: 9.14, 9.15, 9.16, 9.17, 9.18, 9.27, 9.28_

- [~] 6.5 Wire the Lane A replay path used by corpus replay
  - For each copilot corpus entry, seed a `ScriptedModule` from **that entry's** recorded scripted mapping and inject it as the module the flow under replay invokes, so replay reproduces the captured outputs rather than the generator
  - Route copilot corpus replay through this path exclusively, leaving the `EchoModule` (Lane B) path out of the P12 evaluation
  - Keep the orchestration seams intact so Lane A still measures the port's own logic: grounding → module → build record → audit → persist ordering, audit-before-persist and audit-before-forward, gate outcome, persisted status transitions, tenant scoping, and monetary carriage
  - _Requirements: 9.27, 9.28, 9.29_

- [~] 6.6 [PBT] Property test: LM configuration and secret redaction
  - **Property S12 (LM half)**: for any subset of unset LM variables, the error names the first missing one in declared order and no LM request is issued
  - **Property S9 (LM half)**: for any secret value in `LMSettings`, the `Debug` and `Display` output contains no substring of it
  - _Requirements: 9.14, 9.15, 9.17, 4.4_

- [~] 6.7 Implement grounding
  - Add `GroundingOptions` (200/100/50), `GroundingContext`, `render` reproducing the Legacy headers, ordering, ledger-line trailing trim, and `"0.0000"` null fallback, and `build_grounding` reading through `tenant_txn` with the ported query orderings and failing closed
  - _Requirements: 5.10, 9.5, 9.6, 9.7_

- [~] 6.8 [PBT] Property test: grounding render and fail-closed behaviour
  - **Property P11**: for any captured grounding fixture, `render` produces bytes exactly equal to the Python golden output, including null-amount fallbacks and cap truncation under the specified orderings
  - **Property S13**: for any unresolvable context, `build_grounding` errs with no partial context and the calling flow produces no advisory output
  - _Requirements: 5.10, 9.5, 9.6, 9.7_

- [~] 6.9 Port the modules
  - Add `SuggestionModule` on chain-of-thought, `ReconciliationModule` on predict preserving the per-candidate loop and first-maximum ranking with the tolerant confidence parse and the exact no-candidate rationale, and `ChatModule` limited to 6 steps capturing grounding into the per-invocation tool closure
  - _Requirements: 9.8, 9.10, 9.11, 9.12, 9.13_

- [~] 6.10 [PBT] Property test: candidate selection
  - **Property S7**: for any candidate list and confidence strings, the selected candidate is the first achieving the maximum parsed confidence with non-numerics ranking lowest; the empty list yields no match and the exact Legacy rationale string
  - _Requirements: 9.10, 9.11, 9.12_

- [~] 6.11 [PBT] Property test: chat grounding is per-invocation
  - **Property S14**: for any pair of distinct groundings driven concurrently through one `ChatModule` instance, each call's tool invocation observes only its own grounding
  - _Requirements: 9.8, 9.9_

- [~] 6.12 Implement the record store
  - Add `AIRecordStore` with the eleven ported methods and `SeaOrmAIRecordStore`, each method opening a `tenant_txn` and passing `&DatabaseTransaction` down, setting identity fields inside the store from the context, and exposing insert only for `ai_action_audit`
  - _Requirements: 8.15, 8.16, 8.17, 8.18_

- [~] 6.13 [PBT] Property test: store scoping and identity provenance
  - **Property S5 (store half)**: for any record whose caller-set identity fields are adversarial, the persisted row carries the context values; for any two tenants with records in both, each read returns exactly the acting tenant's rows; for all store methods a tenant transaction is opened
  - _Requirements: 8.15, 8.16, 8.18_

- [~] 6.14 Implement the command gate
  - Add `ACTION_SCOPES`, `ScopeGatedAction`, `GateResult`, and `CommandGate::submit` executing action-name check, scope check deny-by-default before any audit or forward, payload rejection, `COMMAND_SUBMITTED` audit, then forward
  - Return the exact denied shape with no audit written on denial
  - _Requirements: 8.1, 8.4, 8.5, 8.6, 8.7, 8.8_

- [~] 6.15 [PBT] Property test: deny-by-default
  - **Property P5**: for any action and any scope set lacking the required scope — including any name absent from `ACTION_SCOPES` — the result is `{submitted: false, authorization_denied: true, status: None, audit_id: None}`, the audit store receives no write, and the ledger receives no command
  - For all `ACTION_SCOPES` entries, holding the bound scope permits and dropping it denies
  - _Requirements: 8.4, 8.5, 8.7, 8.8_

- [~] 6.16 Implement the engine flows
  - Port `suggest`, `propose_reconciliation`, `accept_suggestion`, `accept_reconciliation`, `reject_reconciliation`, and `chat` with the injection seams intact, executing grounding, module, record build, blocking `PRODUCED` audit, then persist
  - Record `ACCEPTED` only when the gate reports submitted; persist the chat turn even on denial with `AUTHORIZATION_DENIED`; build no action for `"NONE"`, blank, or unknown names and keep the payload empty; reject a non-`JOURNAL_ENTRY` acceptance before the gate
  - _Requirements: 8.2, 8.3, 8.9, 8.10, 8.11, 8.12_

- [~] 6.17 [PBT] Property test: audit before effect
  - **Property P6**: for any advisory flow whose `PRODUCED` audit fails, no advisory record is persisted and no output is produced; for any authorized action whose `COMMAND_SUBMITTED` audit fails, nothing is forwarded; in the success case the audit write is observed strictly before the persist or forward
  - _Requirements: 8.2, 8.3, 8.6_

- [~] 6.18 [PBT] Property test: chat action construction
  - **Property**: for any `proposed_action` string absent from `ACTION_SCOPES`, no action is built and any constructed payload is empty with no fabricated monetary amount; for any denied chat, a turn row exists carrying `AUTHORIZATION_DENIED`
  - _Requirements: 8.10, 8.11, 8.12_

- [~] 6.19 Implement the automation runner
  - Port the definition persistence and `_execute`, assigning exactly one terminal status per the rule table and setting the submitted-action reference to the gate's audit id on success
  - _Requirements: 8.13, 8.14, 5.9_

- [~] 6.20 [PBT] Property test: exactly one terminal status
  - **Property S6**: for any injected failure mode — grounding error, step error, gate denial, gate or audit error, or none — the run carries exactly one terminal status and it matches the rule table, with the action reference equal to the audit id on success
  - **Property S15 (definition half)**: for any automation definition, persist-then-read yields an equal value with canonical key ordering
  - _Requirements: 5.9, 8.13, 8.14_

- [~] 6.21 Implement the eval harness
  - Add `LabeledExample`, `ExampleResult`, `EvalReport`, and `evaluate` preserving the compare-field precedence, sorted iteration, the missing-versus-null distinction, the `require_mock_lm` refusal naming `COPILOT_LM_PROVIDER`, and `all_passed` requiring a non-empty example set
  - _Requirements: 9.20, 9.21, 9.22, 9.23, 9.26_

- [~] 6.22 [PBT] Property test: eval harness field selection and determinism — **Lane B (conformance, non-gating)**
  - **Property**: for any combination of override, expected keys, and signature outputs, the selected field list equals the precedence rule's result in sorted order, an absent produced field is not conflated with a produced null, and `all_passed` holds iff the set is non-empty and every example matched
  - **Property**: for any input, two executions against `EchoModule` under fixed configuration produce equal outputs — **self-consistent** determinism over the Rust side alone
  - This is a **Lane B** test: it **asserts no byte-equality with any Legacy output** (the two mocks emit different strings) and gates P12 on nothing
  - Port the Legacy `test_copilot_eval_harness_example` and `test_copilot_capability_determinism_property`
  - _Requirements: 9.19, 9.20, 9.21, 9.22, 9.23, 9.30, 12.17_

- [~] 6.23 Wire the copilot GraphQL surface
  - Port the copilot query and mutation fields under their frozen names with `TenantCtx` alone as the guard, and monetary and confidence fields as `String`
  - _Requirements: 2.1, 2.2, 5.11, 6.15_

---

- [ ] 7. Dynamic pipelines (phase 6 — new capability, gates no porting phase)
- [~] 7.1 Add the `graph_state` column
  - Add a new nullable `graph_state` JSONB column to `ai_automation_definitions` in a new tenant-template migration
  - _Requirements: 9.24_

- [~] 7.2 Implement pipeline derivation and compilation
  - Add `signature_from_step`, `strategy_from_step`, `graph_from_definition`, and `compile_definition` mapping persisted step descriptors onto dynamic signatures, strategy kinds, and a program graph, persisting tuned state per tenant
  - _Requirements: 9.24, 9.25_

- [~] 7.3 [PBT] Property test: graph state round-trip
  - **Property S15 (graph half)**: for any automation definition, graph derivation succeeds or errs deterministically, and save-then-load of graph state round-trips to an equal value
  - _Requirements: 9.24_

---

- [ ] 8. Verification suite consolidation and cutover (phase 7)
- [~] 8.1 Consolidate the property-test inventory and gates
  - Add an inventory test mapping each of P1–P12 to a test function, its crate, and its CI phase gate
  - Assert every property test is configured for at least 100 generated cases and is tagged with the feature name and its property number and text
  - _Requirements: 12.1, 12.2, 12.3, 12.4, 12.5, 12.6, 12.7, 12.8, 12.9, 12.10, 12.11, 12.12, 12.13, 12.14_

- [~] 8.2 Complete the Legacy test migration
  - Verify every Legacy test file is accounted for by category: pure-function properties ported to `proptest`, container-backed tests running through `testcontainers-rs` against the same fixtures, DSPy-dependent tests running against the offline module, and perimeter or schema tests folded into the corpus
  - _Requirements: 12.15, 12.16, 12.17, 12.18_

- [~] 8.3 [PBT] Property test: full behavioural equivalence
  - **Property P12 (full)**: for all corpus entries, the normalized Rust response equals the normalized Python response
  - Copilot corpus entries replay through the **Lane A** `ScriptedModule` seeded per entry, so P12 stays **total** over the seven advisory content fields (`suggestedAccount`, `rationale`, `answer`, `proposedAction`, `matchConfidence`, `actionRationale`, `extractedFields`); the Lane B `EchoModule` path is not evaluated by this property
  - _Requirements: 9.29, 11.4, 11.7_

- [~] 8.4 Execute the cutover
  - Delete `apps/api` and `apps/ledger`, add the single `apps/server` turbo shim exposing `dev`, `build`, `lint`, and `test` delegating to cargo, and update workspace and CI references
  - Gate the deletion on a fully green corpus replay
  - _Requirements: 1.16, 11.7, 11.8_

- [~] 8.5 Record the accepted deviations
  - Add a deviations document or section recording D1–D11 with rationale, severity, gating status, and follow-up, flagging D4 as a security-posture regression where production relies on AAD and D2 as a deployment caveat gating no phase
  - Record D1 as the highest-risk deviation, mitigated by (a) transaction-only `SET LOCAL` scoping, (b) the type-enforced `&DatabaseTransaction`, and (c) the **empty default `search_path`** installed on every pooled connection — not a poisoned or decoy schema — and gated by P1 and P2
  - Scope **D4** to the `AzureBlobStore` adapter alone — the `ObjectStore` port confines the account-key-only inversion of the Legacy user-delegation-key preference to one file, leaving non-Azure deployments unaffected — while keeping its **security-posture-regression** flag, with a user-delegation signing mode behind the same port as the follow-up
  - Record **D11**: the presigned-URL shape is **provider-dependent** and the golden corpus is captured under `StubStore`; `getPrivateDocumentUrl` returns an opaque `String` so this is **not a frozen-contract break**; replay must run under the adapter the corpus was captured under; and **P12 exercises no live Azure or S3 integration** — medium severity, a deployment-verification gap
  - Verify each deviation's executable shadow exists: D4 by the AAD-only configuration error inside the Azure adapter, D5 by the absent default listener, D6 by the payload compile-fail case, D7 by the concurrency property, D11 by the opt-in live-provider integration tests
  - _Requirements: 13.1, 13.2, 13.3, 13.4, 13.5, 13.6, 13.7, 13.8, 13.9, 13.10, 13.11, 13.12_
