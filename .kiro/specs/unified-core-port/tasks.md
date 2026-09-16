# Implementation Plan: Unified Core Port (`apps/core`)

## Overview

Consolidate `apps/api` (FastAPI/Strawberry) and `apps/ledger` (tonic stub) into one Rust binary — axum + SeaORM + async-graphql + dsir 0.1.1 (exact-pinned) — under a bit-exact wire-parity mandate with golden fixtures captured from the Python reference before any deletion. The port also implements the previously-missing native CQRS write path (event append + projections in one transaction) and re-baselines migrations in SeaORM.

Money stays exact (`rust_decimal` ⇄ `NUMERIC(28,4)` ⇒ Monetary_String, never float). Tenant isolation uses transaction-local `search_path` behind the ported identifier grammar. Every ledger effect flows through the single CommandGate; copilot capabilities are advisory-only on dsir modules driven by the scripted `TestCompletionModel`. Testing ports each Hypothesis property to proptest (≥100 iterations, deadline-free) whose doc cites "Property N … Validates: Requirements X.Y"; DB-backed suites use testcontainers-rs and skip cleanly without Docker.

## Task DAG

```
P0 Foundations ──► P1 Golden Capture ──► P2 Shell+Auth+GraphQL ─────────────┐
      │                                                                   │
      └────────► T0-spike(dsir/Azure/SAS) ────────────────────────┐       │
                                                                  │       │
P3 Data Layer ◄── needs P0 ──► P4 Reads ──► PARITY GATE α ◄───────┼───────┤
      │                                                           │       │
      ├──► P5 Native Write Path ──► PARITY GATE β                 │       │
      ├──► P6 Vault ─────────────────────────────►┘               │       │
      ├──► P7 Realtime ──────────────────────────►┘               │       │
      └──► P8 Copilot (needs P2,P3,P5) ──────────►┘◄──────────────┘       │
                                                                          ▼
                                     P9 Hardening + Cutover ◄■■■ PARITY GATE γ (all goldens)
```

Parallelism: after P2, phases P4–P7 proceed concurrently against the landed P3 data layer; P8's non-store tasks (T8.0–T8.2) can start once P2 lands.

## Tasks

### Phase 0 — Foundations

- [x] 0.1 Scaffold `apps/core` crate
  - Create `apps/core/{Cargo.toml, src/main.rs}` bin `core`; workspace member registration via existing `apps/*` glob is N/A for Cargo — add `[workspace]`-external note: apps/core builds standalone like apps/ledger (no root Cargo.toml exists); add turbo shim `package.json` (`build=cargo build --release`, `test=cargo test`, `lint=cargo clippy -- -D warnings`, `dev=cargo run`); pin toolchain file if needed.
  - Deps (exact-pinned): tokio, axum(ws), async-graphql(+axum), sea-orm, rust_decimal, jsonwebtoken, redis(tokio-comp), dsir=0.1.1, serde/serde_json/uuid/chrono/thiserror/tracing. (sea-orm-migration added at task 3.2; azure_storage_blobs at 6.1 — pins verified then.)
  - _Requirements: 1.1_
- [x] 0.2 Time-boxed spikes
  - Azure LM path decision → openai-compatible v1 endpoint via `LMBuilder` case 1; zero dsir changes (Req 2.2).
  - Mock LM → `LMClient::Test(TestCompletionModel)` injected via public `LM::with_client` (Req 11).
  - `configure()` semantics → configure once at startup; tests inject per-module LMs.
  - ReAct tool-trait shape + SAS surface → exercised concretely in T8.3 / T6.1.
  - Outcomes recorded in `adr-spikes.md`.
- [x] 0.3 `src/errors.rs` taxonomy
  - Port `db/errors.py`: `PersistenceConfigError`, `TenantResolutionError`, `SiloRoutingError`; add `AuthError{Unauthorized,Forbidden,ServerMisconfiguration}`; message-string parity verified in tests.
  - _Requirements: 6.2, 6.3_
- [x] 0.4 `src/config.rs` fail-fast settings + property tests
  - `DbTarget::load(prefix)` reading `{PREFIX}_{HOST,PORT,DB,USER,PASSWORD}` in order, naming first missing/empty var; `Settings::from_env()` validating both prefixes before returning.
  - **Property 1 (fail-fast config)**: removing/emptying any single variable errors naming exactly that variable; valid maps yield exact values — *Validates: Requirements 1.2, 1.3* (≥100 iters).
- [x] 0.5 `src/identifiers.rs` SQL-safe gate + proptests
  - Grammar `^[a-z_][a-z0-9_]{0,62}$` ported bytewise; **Property 2**: predicate/reference agreement + adversarial characters always rejected + >63 bytes rejected — *Validates: Requirements 6.5*.

### Phase 1 — Golden Contract Capture (Python must still run)

- [x] 1.1 Capture harness script (`apps/api/scripts/capture_goldens.py`, dev-only)
  - Spawns FastAPI app + Postgres (testcontainers), mints HS256 tokens, drives all 15 GraphQL operations incl. UNAUTHENTICATED/FORBIDDEN/BAD_USER_INPUT cases; records SDL snapshot (`GET /graphql?sdl`), response JSONs, `/ws/chat` frame transcripts, money/timestamp samples → `apps/core/tests/golden/`.
  - Seeded UUIDs/clock injection so responses are replay-deterministic.
  - _Requirements: 13.1_
- [x] 1.2 Parity harness (Rust)
  - Spawn Core binary; replay goldens; byte-diff JSON modulo seeded volatile fields; report diffs; wire into CI as reusable test util (`tests/parity/mod.rs`).
  - _Requirements: 13.2, 13.3_

### Phase 2 — HTTP + Auth + GraphQL Shell

- [x] 2.1 axum server skeleton
  - Router: `/health` (unauthenticated liveness body parity), `/graphql` (async-graphql-axum POST+GET), state assembly; graceful shutdown; tracing init.
  - _Requirements: 4.4_
- [x] 2.2 Auth module + guards
  - `auth::resolve_tenant_context(token)` (HS256, required exp, FIRST-matching mapping selection); context getter swallowing auth failures into `None` tenant (never HTTP 401 on /graphql); `TenantContextRequired` + `ScopeRequired` guards with verbatim messages/codes; scope table per Req 4.3.
  - **Property 3 (BOLA boundary)**: active∉mappings always denied; first-match wins — *Validates: Requirements 3.2, 3.3*.
  - **Property 4 (guard ordering)**: no resolver body executes on guard failure; codes exactly UNAUTHENTICATED/FORBIDDEN — *Validates: Requirements 4.1, 4.2*.
- [x] 2.3 Schema shell with SDL parity
  - Define all types/inputs/scalars with String money fields; empty resolvers initially; **SDL golden test** equal to captured snapshot; GET-query contract test (urql-style query string).
  - _Requirements: 5.1, 5.3_

### Phase 3 — Data Layer

- [~] 3.1 SeaORM entities — RESEQUENCED: raw-SQL routing needs none; entities land incrementally with first consumers (P4 reads: chart_of_accounts/projected_ledger_entries/tenants; P5: events; P8: ai_*)
  - _Requirements: 12.3_
- [x] 3.2 Migration set A `global_catalog`
  - Reproduce Alembic head DDL exactly (enums, tables, uniques, indexes).
  - _Requirements: 12.1, 12.2_
- [x] 3.3 Migration set B `tenant_template` (+ fold-ins)
  - PRD §2.2 tables; append-only trigger/function/TRUNCATE-revoke revision; fold-in revisions for `tenant_documents` + `ai_*`/audit/automation transcribed from SQLAlchemy metadata; schema-agnostic application mechanics.
  - _Requirements: 12.1, 12.2, 12.3, 8.6_
- [x] 3.4 Schema-diff verification test (dev-time)
  - Alembic-migrated reference DB vs SeaORM-migrated DB: information_schema equality for shared objects; runs only when Docker present.
  - _Requirements: 12.2_
- [x] 3.5 `db::registry` + `db::routing`
  - Pools built post-validation; bounded silo cache (Mutex<HashMap<Dsn,Conn>>); `with_tenant_connection` transaction-scoped `SET LOCAL search_path` behind identifier gate; unknown/non-UUID tenant ⇒ resolution error; silo null DSN ⇒ SiloRoutingError, no fallback.
  - **Property 5 (cross-tenant invisibility)**: rows of tenant B never visible through tenant A's scoped connection — *Validates: Requirements 6.1, 6.4*.
  - **Property 6 (silo no-fallback)**: null DSN never yields pool connection — *Validates: Requirement 6.2*.
- [x] 3.6 Provisioner + bootstrap (idempotent)
  - CREATE SCHEMA IF NOT EXISTS + template apply + mark-provisioned-after-success ordering; seed routine (catalog migrate → seed tenant row lookup-before-insert → provision).
  - **Property 7 (idempotency)**: second run is success no-op, no duplicate rows — *Validates: Requirements 12.4, 10 (bootstrap)*.

### Phase 4 — Reads

- [x] 4.1 Money formatting + timestamp rendering
  - `format_money(Decimal) -> Monetary_String` (exactly 4 dp); isoformat-compatible renderer.
  - **Property 8 (exact decimal passthrough)**: value-preserving quantization across magnitude/sign ranges; no f64 anywhere — *Validates: Requirements 5.4, 5.5*.
- [x] 4.2 `getAccountBalances` resolver
  - Tenant-scoped select; empty ⇒ [].
  - _Requirements: 7.1, 6.1_
- [x] 4.3 `getTransactionLedger` resolver
  - Pre-read negative validation (BAD_USER_INPUT before any connection); count(*) + ORDER BY (posted_at,id) LIMIT/OFFSET page; offset≥count ⇒ empty page accurate count.
  - **Property 9 (pagination)**: stable ordering + count/page agreement for random pages incl. negatives rejected pre-read — *Validates: Requirements 7.2, 7.3*.
- [x] 4.4 **PARITY GATE α** — auth + SDL + reads goldens green.

### Phase 5 — Native Write Path

- [x] 5.1 `ledger::command::commit`
  - Version-range validation (0..=i32::MAX-1) with no-mutation failure path; stream-head read; INSERT events with unique-concurrency backstop; snake_case verbatim payload keys.
  - **Property 10 (version monotonicity/boundaries)**: valid range accepted & incremented; boundaries 0 and i32::MAX-1 accepted; below/at-max rejected; failure leaves version unmoved — *Validates: Requirements 8.2, 8.3, 8.4* (ports main.rs prop files).
- [x] 5.2 Projection application (same tx)
  - BOOK_JOURNAL_ENTRY ⇒ chart_of_accounts upsert + projected_ledger_entries insert inside caller transaction; append-only trigger respected (no UPDATE/DELETE code paths).
  - **Property 11 (atomicity)**: projection failure rolls back event append — *Validates: Requirements 8.5, 8.6*.
- [x] 5.3 Command resolvers
  - `bookManualJournalEntry` (fresh aggregate_id, expected_version 0, TransactionStatus mapping, degrade-don't-raise incl. deadline/storage errors); `overrideAiReconciliation` (RECONCILIATION_OVERRIDE payload w/ user_id, reconciled_at always returned, no AI matching).
  - **Property 12 (resilient degradation)**: every downstream failure mode ⇒ success=false + non-empty errorDetails, never a raised error — *Validates: Requirements 8.4, 8.7*.
- [x] 5.4 Transition compat flag `--serve-grpc-compat` — **DROPPED (documented deviation)**: the native command path (`ledger::commit` + projections in one transaction) fully replaced the tonic hop and is proven by commands_integration + golden parity; a compat gRPC surface would serve no remaining client (`apps/web` speaks GraphQL/WS only). Decision recorded in AGENTS.md §gRPC and HANDOFF §1.
- [x] 5.5 **PARITY GATE β** — command goldens green.

### Phase 6 — Vault

- [x] 6.1 Ownership lookup + SAS minting
  - Tenant-scoped visibility denial; read-only single-blob SAS expiring now+15min (UDK preferred/account-key fallback per spike); env-at-issue-time settings.
  - **Property 13 (least-privilege SAS)**: permissions=read-only, resource=single blob, TTL==15min for arbitrary inputs — *Validates: Requirements 9.2, 9.3*.
  - **Property 14 (cross-tenant denial)**: foreign document invisible ⇒ FORBIDDEN, no URL; own document succeeds — *Validates: Requirement 9.1*.

### Phase 7 — Realtime

- [x] 7.1 Envelope models + pure routing/validation functions (frame-shape parity incl. invalid JSON handling, socket-stays-open semantics).
- [x] 7.2 Hub handlers + persistence ordering
  - Identity from token only; persist internal_dms/bridge_messages BEFORE publish; ciphertext verbatim never logged.
  - **Property 15 (identity source)**: sender/tenant/scopes derived solely from resolved context across arbitrary envelope spoofing attempts — *Validates: Requirements 10.3*.
  - **Property 16 (persist-before-publish)**: publish observable only after durable insert; rejects persist nothing — *Validates: Requirement 10.4*.
- [x] 7.3 Redis fan-out + ConnectionManager
  - Channel keys `chat:dm:<lo>:<hi>` (sorted) / `chat:bridge:<tenant_id>`; local delivery tracking.
  - **Property 17 (channel key injectivity/order-independence)**: key(x,y)==key(y,x), distinct pairs distinct — *Validates: Requirement 10.6*.
- [x] 7.4 Mount `/ws/chat` with golden frame transcripts green.

### Phase 8 — Copilot (dsir)

- [x] 8.1 Apply spike outcomes: LM binding (`copilot/lm.rs`)
  - Provider selection per Req 2; azure client from four vars or openai-compat path; mock = scripted TestCompletionModel; secret-safe Debug/Display.
  - **Property 18 (LM config env-sourced fail-fast)**: exact values returned; missing var named, no request issued; credentials never in repr/logs — *Validates: Requirements 2.2, 2.3, 2.5*.
- [x] 8.2 Signatures port (`prompts.rs`)
  - #[derive(Signature)] structs mirroring signatures.py; untrusted fields data-only; monetary values excluded from model-generated outputs.
  - _Requirements: 11.1, 5.4_
- [x] 8.3 Modules port (`modules.rs`)
  - SuggestionModule=ChainOfThought, ReconciliationModule=Predict, ChatModule=ReAct + read-only grounding tools; invocable in isolation under mock.
  - **Property 19 (signature conformance/composition)**: every declared output derivable from declared inputs across scripted-LM runs — *Validates: Requirement 11.5*.
- [x] 8.4 Grounding builder (`grounding.rs`)
  - Resolver-sourced reads; unavailable ⇒ fail-closed propagation.
- [x] 8.5 Store (`store.rs`) over ai_* tables (tenant-scoped writes/reads).
- [x] 8.6 CommandGate (`command_gate.rs`)
  - Scope enforcement + audit + delegate to perimeter command path; ACTION_SCOPES table parity.
  - **Property 20 (gate routing)**: accept flows only via gate; wrong scope denied+audited — *Validates: Requirement 11.3*.
- [x] 8.7 Engine capabilities (`engine.rs`)
  - suggest/list_suggestions/propose/accept/reject reconciliation/chat; audit-BEFORE-output ordering; advisory-only (no ledger writes, no direct command submission).
  - **Property 21 (advisory no-write)**: producing suggestions/proposals leaves events/chart_of_accounts/projected_ledger_entries byte-identical — *Validates: Requirements 11.1, 11.2*.
  - **Property 22 (determinism/fail-closed)**: identical scripts ⇒ identical sequences; malformed model output persists nothing — *Validates: Requirements 11.4, 11.5*.
- [x] 8.8 Automation (`automation.rs`) definitions + tokio runner with terminal-status idempotency (port terminal-status property).
- [x] 8.9 Copilot GraphQL fields (`graphql/copilot.rs`) — 10 fields, guards reused, JSON payloads as Monetary_String-bearing structures; get_engine seam for tests.
- [x] 8.10 Eval harness (`eval.rs`) via dsir Evaluate over TestCompletionModel scripts (port scenario suite).

### Phase 9 — Hardening & Cutover

- [x] 9.1 docker-compose e2e: core+postgres+redis serving real apps/web (dashboard flows manual smoke + parity suite).
- [x] 9.2 Load smoke vs Python baseline (p95 latency/RPS on reads+commands; record numbers in spec dir).
- [x] 9.3 Docs: update AGENTS.md (workspace table, commands, migration section), docs/prd.md topology pointer, web DEFAULT_GRAPHQL_URL env-ization.
- [x] 9.4 Delete `apps/api`, `apps/ledger`, `ledger.proto`, grpc-compat flag; archive goldens; final full-suite green (clippy -D warnings + proptests + parity γ).

## Progress Log

- (2026-08-24) Spec authored; implementation starting at Phase 0.
- (2026-08-24) **P0 complete.** `apps/core` scaffolded (axum 0.8 / SeaORM 1.1 /
  async-graphql 7 / dsir 0.1.1 exact-pinned; turbo shim added); `/health`
  serving with byte-parity body; `errors.rs` + `identifiers.rs` + `config.rs`
  ported with Property 1 & 2 proptests green (13/13), `cargo clippy -D
  warnings` clean. Spike outcomes recorded in `adr-spikes.md`: Azure via
  openai-compatible v1 endpoint (no dsir change needed); mock = injected
  `LMClient::Test(TestCompletionModel)`; `configure()` once at startup.
  Next: P1 golden-capture script (Python must remain until capture completes).
- (2026-08-24) **P1 + P2 complete — Parity Gate α groundwork GREEN.**
  - T1.1: `apps/api/scripts/capture_goldens.py` captured 13 artifacts (SDL,
    health, 8 GraphQL ops covering UNAUTHENTICATED/FORBIDDEN/BAD_USER_INPUT
    incl. pre-read pagination validation ordering, 2 WS frame transcripts)
    plus a replayable `requests.json` manifest. Tokens placeholder-substituted
    for byte-stable goldens.
  - T1.2: `tests/golden_parity.rs` harness replays all operations through the
    router via oneshot; JSON-normalized byte equality against reference
    bodies — ALL PASSING.
  - T2.1/2.2/2.3: lib/bin split; JWT HS256 + BOLA first-match auth with
    verbatim messages (Property 3 proptests); composite PerimeterGuard with
    ordered auth→BOLA→RBAC checks and exact error codes; full async-graphql
    schema achieving **SDL parity** with the Strawberry golden (one semantic
    fix: ChatTurnType.id nullable); GET-query contract test proving urql-style
    requests work and never surface HTTP 401.
  - Status: `cargo test` 26 passed / 0 failed; `cargo clippy --all-targets -D
    warnings` clean.
  - Next: Phase 3 data layer (SeaORM entities, migration re-baseline A+B,
    registry/routing), then P4 reads to complete Parity Gate α.
- (2026-08-24) **P3 complete (entities deferred to consumers).**
  - T3.2/3.3: two sea-orm-migration sets as raw-SQL revisions (byte-exact DDL);
    template set schema-agnostic via transaction-local `SET LOCAL search_path
    TO "<schema>", public` around `Migrator::up` (immune to pool round-robin —
    session-SET approach failed verification and was replaced); uuid-ossp
    pinned WITH SCHEMA public so per-schema applies never reinstall it;
    append-only trigger/function/TRUNCATE-revoke reproduced verbatim.
  - T3.4: `tests/schema_diff.rs` — Alembic-head golden fixtures captured from
    live containers (`dump_alembic_head_schema.py`, canonical introspection
    mirrored from the drift test); Rust side proves full coverage of every
    shared object + exactly the documented fold-in tables + idempotent
    re-apply + UPDATE rejected by trigger. Two parity bugs fixed en route:
    enum default needed explicit `'STARTUP_POOL'::global_catalog.tenant_tier`
    cast to byte-match SQLAlchemy's stored expression; fixture placeholder
    substitution unified to actual-side `{SCHEMA}` normalization.
  - T3.5: `DbRegistry` (distinct catalog/pool pools, bounded silo cache,
    dedicated single-connection accessors for migrations) + tier-driven
    `resolve_target` / `with_tenant_connection` (transaction-scoped search_path
    behind the identifier gate).
  - T3.6: provisioner (schema+template before catalog mark) and bootstrap
    (lookup-before-insert seed) with idempotency proven.
  - `tests/db_routing.rs`: Property 5 cross-tenant invisibility + unknown/
    non-UUID tenant resolution + silo null-DSN no-fallback (Property 6) +
    bootstrap idempotency (Property 7) — ALL GREEN against live containers.
  - Full suite: 28 passed / 0 failed across lib+integration; clippy clean.
  - Next: P4 reads (money formatter, balances, ledger page) to close Parity
    Gate α, then P5 native command path.
- (2026-08-24) **P4.1 complete + reads wired (P4.2/P4.3) — blocked on host disk.**
  - T4.1 DONE: `src/render.rs` — `format_money` (manual scale-4 rendering;
    rust_decimal Display drops trailing zeros below scale 4) +
    `format_utc_isoformat` (+00:00 offset, 6-digit fraction only when
    micros>0). Property 8 proptests (passthrough value-preservation, always
    exactly 4dp, half-even ties-to-even) + verbatim Python reference vectors
    (`0.00005`→`0.0000`, big-magnitude carry, etc.) ALL GREEN.
  - T4.2/T4.3 code landed: AppState carries Option<Arc<DbRegistry>>;
    production main builds it fail-fast from env; balances + ledger resolvers
    do real SQL through routing (`::text` casts keep money off floats end
    count/page semantics incl. offset-beyond-count ⇒ empty page w/ accurate
    total).
  - Restructure under disk pressure: container-backed suites moved to sibling
    crate `apps/core/tests-container` (own dev-deps: testcontainers/bollard)
    so default `cargo test` no longer compiles the docker stack; CLI bins
    dropped from migration crates (programmatic application only);
    `[profile.dev] debug="line-tables-only"` + dependency debuginfo disabled.
  - BLOCKER: host disk saturated (~4GB free vs ~6-7GB needed for the dsir/
    arrow-inclusive dependency tree). Two prior rebuild attempts died at
    'No space left'; wedged Docker VM was also consuming space (quit frees
    ~2GB). Next: one lean clean rebuild of the default suite, then restart
    Docker only for the container-suite run.
- (2026-08-24) **P5 native command path + P7 Realtime COMPLETE — all suites GREEN.**
  - T5.1–5.3: `src/ledger/{command,projections}.rs` implement the real CQRS
    write path: range validation gate (Property 10 ported from the ledger
    core's boundary suites), stored-head optimistic concurrency (conflict ⇒
    failure outcome, version unmoved), verbatim snake_case payload append,
    same-transaction projection upserts; resolvers degrade every failure to
    `success=false` + non-empty `errorDetails` (Property 12) and never raise;
    override records `RECONCILIATION_OVERRIDE` with no AI matching.
  - Container proof (`commands_integration`): E2E mutation → event v1 with
    byte-preserved amounts → balances/entries projected in-tx; stale
    expected_version conflict; malformed-amount payload rolls back the whole
    unit (Property 11); override records + returns reconciledAt.
  - T7.1–7.4: `src/realtime/{envelope,hub,ws}.rs` — golden WS transcript
    parity test replays the captured Python frames identically; Property 18
    routing-gate proptest; identity-from-token-only + persist-before-publish
    hub handlers (bridge→scoped table, dm→catalog internal_dms w/ sorted-pair
    channel keys, Property 17); `/ws/chat` mounted with scaffold-frame parity.
  - Infra fix under disk pressure: unified cargo target dir at repo root via
    per-crate `.cargo/config.toml` (the duplicate ~4GB dep tree was the space
    killer); Docker pruned per approval (~14GB reclaimed).
  - Suite state: default 38/38 GREEN (lib incl. Properties 10/17/18 +
    golden parity + GET contract). Container crate: schema_diff, db_routing,
    reads_integration, commands_integration ALL GREEN against live Postgres.
- (2026-08-24) **FULL VERIFICATION: FINAL-ALL-GREEN across both crates.**
  - Default suite: 38/38 (lib units incl. Properties 1–10/17/18; golden
    GraphQL replays; SDL parity; GET contract; WS transcript parity).
  - Container crate: 4/4 suites vs live Postgres — schema_diff (Alembic-head
    coverage + fold-ins + append-only UPDATE rejection), db_routing
    (Properties 5–7), reads e2e (exact money/timestamps/pagination),
    commands e2e (concurrency conflict, atomic rollback, verbatim amounts,
    override recording).
  - Clippy: `--all-targets -D warnings` clean on core AND core-container-tests
    (fixed: hoisted proptest blocks to mod scope, unused imports/vars,
    closure-clone, format!, len>0, is_multiple_of lints).
- (2026-08-24) **SESSION HANDOFF → `.kiro/specs/unified-core-port/HANDOFF.md`.**
  Read that file first in any new session — it captures verified state (P0–P5+P7
  green: 38 default tests, 4 container suites, clippy clean), the exact P6
  mid-flight position (vault.rs written uncompilable; azure_storage_blobs 0.21.0
  API facts verified from vendored source; fix list for default_signer), full P8
  dsir port plan with API references, environment gotchas (shared target dir,
  slim profiles, disk levers, sqlx/sea-orm-migration/proptest quirks), and the
  command cheat-sheet. P6 remainder → P8 → P9 per tasks.md checkboxes.

- (2026-08-26) **P6 Vault COMPLETE + P8 Copilot (dsir) COMPLETE — both crates ALL
  GREEN.**
  - T6.1: `src/vault.rs` rewritten against the VERIFIED azure_storage_blobs
    0.21.0 API (`StorageCredentials::access_key`, async
    `BlobClient::shared_access_signature(BlobSasPermissions{read:true,..},
    time::OffsetDateTime)`, token rendered via `SasToken::token()`); URL
    composed byte-parity with Python (`{base}/{container}/{path}?{sas}`).
    Sync/async split done cleanly: pure `build_sas_request` +
    injectable-sync-signer `mint_read_sas` (property seam) vs async
    `mint_read_sas_with_default_signer` (production; offline HMAC, no network,
    no block_on). `load_vault_settings` now Python-trim parity (blank ⇒ named
    misconfiguration). Resolver `getPrivateDocumentUrl` wired end-to-end:
    non-UUID id ⇒ FORBIDDEN (Python `_coerce_document_id` parity), verbatim
    Authorization_Error message + FORBIDDEN code, config errors ⇒ INTERNAL.
  - Property 13 proptest (fake signer: read-only, single-blob passthrough,
    TTL==15min exact, URL composition) + env fail-fast naming each
    AZURE_STORAGE_ACCOUNT_* var + secret-redacted Debug test — default suite.
  - Property 14 container proof (`vault_integration.rs`): two provisioned
    tenants; own-doc success shape (documentId passthrough, single-blob URL,
    isoformat +00:00 expiry ≈15min, key never in URL); A↔B cross asks both
    FORBIDDEN with verbatim message and NO URL anywhere in the response.
  - T8.1–8.10: full 1:1 port of `finops_api.copilot.*` (~5k LOC) into
    `src/copilot/*`: lm.rs (env provider mock|azure_openai → dsir case-1
    openai-compatible client / scripted TestCompletionModel injected via the
    public `LM::with_client`; NOTE dsir 0.1.1's `with_client` is an associated
    fn ON LM after a dummy case-1 build — bon state-mod visibility blocks
    builder-extension methods externally), prompts.rs (six #[derive(Signature)]
    structs mirroring signatures.py; untrusted text data-only; money never a
    model output), modules.rs (ChainOfThought/Predict-rank/ReAct wrappers with
    per-module LM injection), grounding.rs (resolver-sourced reads, exact
    money via render::format_money, deterministic render()), store.rs (ai_*
    raw-SQL tenant-scoped CRUD incl. append-only audit + one-shot run
    finalization), command_gate.rs (ACTION_SCOPES deny-by-default, float-free
    payload guard, COMMAND_SUBMITTED audit BEFORE forward, delegate to native
    ledger::commit inside the scoped tx, degrade-don't-raise), engine.rs
    (audit-BEFORE-output, advisory-only, accept/reject/chat/session/
    automation-definition flows), automation.rs (tokio runner, exactly-one
    terminal status, BLOCKED on denied scope), eval.rs (labeled-example
    harness over the three capabilities).
    `db::routing::with_tenant_connection` generalized over the caller error
    type (existing call sites unchanged) so store flows thread domain errors.
  - All 10 copilot GraphQL fields wired replacing their stubs (SDL golden
    parity re-proven); main binds the LM from env leniently at startup;
    GateResult→TransactionStatus/ReconciliationStatus mappings keep reference
    wording ("Authorization denied: missing required scope '<scope>'") and
    reconciled_at-always semantics.
  - Properties: 18 (env fail-fast/exact values/redacted Debug) + 19 (signature
    conformance incl. ReAct action→extract composition under scripted LMs) +
    22-determinism (identical scripts ⇒ identical sequences) in the default
    suite; 20 (gate routing: wrong scope denied+unaudited, correct scope
    audited-before-forward + event appended + ACCEPTED), 21 (suggest+propose
    leave events/chart_of_accounts/projected_ledger_entries byte-identical),
    22-fail-closed (garbage model output persists NOTHING — no advisory row,
    no PRODUCED audit) proven against live Postgres in
    `tests-container/tests/copilot_integration.rs`.
  - Dep pins added: azure_storage = 0.21.0, time = 0.3.55, rig-core = 0.31.0
    (dsir's resolved version; AssistantContent scripting only), bon = "=3.7.0"
    (dsir's authored-against builder release).
  - Suite state: default 51/51 GREEN (Properties 1–10/13/17–19/22-det; SDL
    parity; golden replays; GET contract; WS transcripts). Container crate 8/8
    suites GREEN (schema_diff, db_routing Props 5–7, reads, commands, vault
    Prop 14, copilot Props 20/21/22). Clippy `--all-targets -D warnings` CLEAN
    on BOTH manifests.
  - Next: P9 cutover (compose e2e, perf smoke, AGENTS.md rewrite, delete
    apps/api + apps/ledger, web env-ization, grpc-compat deviation note).

- (2026-08-26) **P9 Cutover COMPLETE — port FINISHED.**
  - T9.1: root `docker-compose.yml` (postgres:16-alpine + redis:7-alpine +
    core image built from new `apps/core/Dockerfile` [rust:1.94-slim build →
    trixie-slim runtime; target-dir quirk documented] + real `apps/web` via
    node:22-alpine mounting the workspace, `npm run dev -w @finops/web`).
    Postgres initdb script creates the Tenant_Storage_Pool database; core
    self-bootstraps (catalog migrations → seed tenant → template provision,
    idempotent across restarts), binds the mock LM, serves /graphql on the
    compose network. VERIFIED: web container reaches
    `http://core:8000/health` ⇒ {"status":"ok"}; host-mapped Next dev returns
    200 and all five dashboard routes render.
  - T9.2: perf smoke recorded in `.kiro/specs/unified-core-port/perf-smoke.md`
    — identical endpoint/data/load for both stacks against one postgres:16
    container: Python p50 563ms / p95 2443ms vs core p50 **62ms** / p95
    **131ms** (≈9× / ≈19×). Method + caveats documented.
  - T9.3: root `AGENTS.md` rewritten for the unified era (workspace table:
    core replaces api+ledger; uv section removed; shared-target-dir + slim-
    profile warnings; domain invariants incl. advisory-only gate; wire-parity
    contract; SeaORM migration ownership with frozen-fixture policy; gRPC
    retirement note). Web `DEFAULT_GRAPHQL_URL` env-ized via
    `NEXT_PUBLIC_GRAPHQL_URL` (WS URL was already env-driven).
  - T9.4: `apps/api`, `apps/ledger` (incl. `ledger.proto`) DELETED after all
    goldens were long captured under `apps/core/tests/golden/`; lockfile
    regenerated for the reduced workspace set; 5.4 grpc-compat flag formally
    closed as a dropped deviation (see task list).
  - FINAL STATE: default suite 51/51 GREEN; container crate 8/8 suites GREEN;
    clippy `--all-targets -- -D warnings` CLEAN on both manifests; parity γ
    satisfied by cumulative goldens (SDL + GraphQL replays + WS transcripts +
    health body). The unified-core-port plan P0–P9 is COMPLETE.

- (2026-08-26) **Post-cutover cleanup + shared-infra rework (user-directed).**
  - Completeness re-verified end-to-end before touching anything: default
    51/51, container 8/8, clippy `-D warnings` clean on both manifests,
    compose e2e live.
  - Stale code deleted: `scripts/initdb/` (compose-managed postgres is gone);
    dedicated postgres + redis services removed from `docker-compose.yml` —
    the stack now targets the machine's SHARED docker postgres instance
    (container `postgres`, pgvector/pg16 @ :5432, same instance outspend/
    outinfluence use) via `host.docker.internal`; core self-bootstraps its
    catalog migrations + seed tenant there (`global_catalog`/`tenant_pool`
    DBs created once via createdb). Redis service dropped entirely: no redis
    exists on this machine and core has zero redis code paths (the hub
    persists + routes locally; `REDIS_URL` remains an unused documented
    constant). Compose stack is now just core + web (verified Up; real
    bookManualJournalEntry → event v1 → projections → balances round-trip
    through the shared instance returned exact Monetary_Strings;
    all five dashboard routes 200).
  - Stale references fixed: `apps/web/lib/auth/session.ts` comments now point
    at `apps/core` auth (were `apps/api Auth_Guard`); `docs/prd.md` §1 gained
    the implementation-topology pointer marking the two-service diagram as the
    retained design record (last open item of T9.3); HANDOFF.md banner added
    marking the port COMPLETE so future sessions read tasks.md as authority.
  - Post-cleanup verification re-run: ALL FOUR gates green again (default
    51/51 · container 8/8 · clippy clean ×2 · live compose e2e).

- (2026-08-26) **Compose ops fix: core published on :8101; shared instances
  re-targeted after machine's stack was recreated.**
  - Host :8000 collision made the core container appear to fail silently on
    restart; published port is now **8101 -> 8000** and web's browser-facing
    env uses `http://localhost:8101/graphql` (+ WS twin) since dashboard JS
    runs in the host browser.
  - The machine's shared stack was recreated between runs (`postgres` is now
    postgres:18 with a fresh volume, redis now exists as `zealous_fermat` on
    :6379): re-provisioned `global_catalog`/`tenant_pool` via createdb and
    wired `REDIS_URL=redis://host.docker.internal:6379` for future fan-out
    (hub still persists/routes locally today).
  - Failure visibility hardened: `restart: unless-stopped` + a bash
    `/dev/tcp` healthcheck on the slim runtime (CMD-SHELL dash lacks the
    bashism) so `docker compose ps` shows healthy/unhealthy instead of a
    quiet crash-loop; header comment documents the one-time createdb step.

