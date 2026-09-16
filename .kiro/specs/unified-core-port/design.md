# Design Document — Unified Core Port (`apps/core`)

## 1. Overview & Goals

Replace `apps/api` (FastAPI/Strawberry, ~10k LOC) and `apps/ledger` (tonic stub) with one Rust binary in a new workspace member **`apps/core`**. Stack: **axum** (HTTP + WebSocket), **SeaORM + sea-orm-migration** (PostgreSQL), **async-graphql** (perimeter), **dsir 0.1.1 exact-pinned** (copilot LM pipelines). Mandate: **bit-exact wire parity**, enforced by golden fixtures captured from the Python reference before any deletion.

Goals:

1. G1 — Client-invisible cutover: no change to `apps/web` beyond env-izing the GraphQL URL.
2. G2 — Implement the missing native CQRS write path (event append + projection in one transaction).
3. G3 — Single toolchain: one property-test framework (proptest), one container toolkit, no generated protobuf bindings.
4. G4 — Copilot parity on dsir with deterministic scripted-LM testing.

Non-Goals: frontend work; new GraphQL operations; prompt-optimization campaigns; removing `apps/web`.

## 2. System Topology

```
                       ┌──────────────────────────── apps/core (single binary) ───────────────────────────┐
 [Browser / apps/web]  │                                                                                  │
   │  HTTPS/WS         │  axum Router :8000                                                               │
   ├─POST/GET /graphql─┼─► async-graphql schema ── guards (TenantCtxRequired, ScopeRequired)              │
   ├─GET /health───────┼─► liveness                                                                       │
   └─WS /ws/chat───────┼─► realtime::hub ── persist-before-publish ── redis pub/sub fan-out               │
                       │        │                                                                         │
                       │        ▼                                                                         │
                       │  graphql resolvers ──► db::routing (SET LOCAL search_path / silo engine)         │
                       │        │                        │                                                │
                       │        ▼                        ▼                                                │
                       │  ledger::command ─► events append + projections (ONE tx)                         │
                       │  copilot::engine ─► dsir modules (Predict/CoT/ReAct) ─► CommandGate ─► ledger    │
                       │  vault::sas ─► azure_storage_blobs (15-min read-only SAS)                        │
                       └──────────┬──────────────────────────┬──────────────────────────┬────────────────┘
                                  ▼                          ▼                          ▼
                          PostgreSQL (catalog DB     Azure Blob Storage          Redis (pub/sub)
                          + tenant pool DB/silos)
```

The gRPC seam is **deleted**: `ledger::command::commit(cmd) -> CommitOutcome` becomes an in-process function call. A transition-only `--serve-grpc-compat` flag re-exposes the legacy tonic service for differential runs against the old Python adapter; removed at cutover.

## 3. Crate Layout

```
apps/core/
├── Cargo.toml                  # bin "core"; exact-pinned deps
├── package.json                # turbo shim: build=cargo build --release, test=cargo test,
│                               #             lint=cargo clippy -- -D warnings
├── migrations/
│   ├── global_catalog/src/…    # sea-orm-migration set A (lib.rs + m20260824_000001_*)
│   └── tenant_template/src/…   # set B: PRD §2.2 tables + append-only trigger
│                               #        + fold-in revisions (tenant_documents, ai_*, audit, automation)
└── src/
    ├── main.rs                 # state assembly, router, serve, graceful shutdown
    ├── config.rs               # Settings { catalog: DbTarget, pool: DbTarget, jwt_secret, lm, vault, redis, ledger }
    ├── errors.rs               # thiserror taxonomy mirroring finops_api.db.errors
    ├── identifiers.rs          # assert_safe_schema_name grammar port
    ├── auth/mod.rs             # TenantMapping, TenantContext, resolve_tenant_context(token) -> Result<_, AuthError>
    ├── graphql/
    │   ├── mod.rs              # build_schema() -> Schema; SDL snapshot test
    │   ├── guards.rs           # TenantContextRequired, ScopeRequired (async-graphql guards)
    │   ├── scalars.rs          # UUID scalar; JSON via async_graphql::json
    │   ├── reads.rs            # balances, ledger page (+ BAD_USER_INPUT pre-validation)
    │   ├── commands.rs         # bookManualJournalEntry, overrideAiReconciliation
    │   ├── vault_ops.rs        # getPrivateDocumentUrl
    │   └── copilot.rs          # the 10 copilot fields
    ├── db/
    │   ├── entities/           # SeaORM entities for all runtime tables (catalog + template + ai/vault)
    │   ├── registry.rs         # DbRegistry { catalog, tenant_pool, silos: Mutex<HashMap<String, DatabaseConnection>> }
    │   ├── routing.rs          # resolve_target(ctx) -> Target; scoped_connection(tx w/ SET LOCAL search_path)
    │   ├── provisioning.rs     # create schema if not exists + apply template + mark provisioned (idempotent)
    │   └── bootstrap.rs        # migrate catalog → seed tenant → provision (idempotent seed routine)
    ├── ledger/
    │   ├── command.rs          # CommitCommand, CommitOutcome, commit(registry, cmd) — optimistic concurrency
    │   └── projections.rs      # apply_journal_entry_projection(tx, event) — account upserts + entries
    ├── vault/mod.rs            # VaultSettings, lookup_document, mint_read_sas, resolve_private_document_url
    ├── realtime/
    │   ├── envelope.rs         # ChatEnvelope serde types (bridge/dm scopes)
    │   ├── hub.rs              # authenticate_envelope, handle_bridge/dm, dispatch, ConnectionManager, RedisFanout
    │   └── ws.rs               # axum route wiring (scaffold-frame semantics preserved)
    └── copilot/
        ├── lm.rs               # provider binding: azure_openai | mock(TestCompletionModel); fail-fast; secret-safe repr
        ├── prompts.rs          #[derive(Signature)] structs ported from signatures.py
        ├── modules.rs          # SuggestionModule=ChainOfThought, ReconciliationModule=Predict, ChatModule=ReAct+tools
        ├── grounding.rs        # resolver-sourced GroundingContext builder
        ├── store.rs            # AIRecordStore over ai_* tables (tenant-scoped)
        ├── command_gate.rs     # CommandGate: scope check + audit + delegate to perimeter command path
        ├── engine.rs           # suggest / propose_reconciliation / chat / accept_* capabilities
        ├── automation.rs       # definitions persistence + tokio runner w/ terminal statuses
        └── eval.rs             # dsir Evaluate scenarios under TestCompletionModel scripts
```

## 4. Dependency Manifest (exact-pinned; Cargo.lock committed)

| Concern | Crate | Notes |
|---|---|---|
| Runtime | `tokio` (macros, rt-multi-thread, signal) | |
| HTTP/WS | `axum` (ws), `tower`, `tower-http` (cors as needed) | bind `0.0.0.0:8000` |
| GraphQL | `async-graphql`, `async-graphql-axum` | GET+POST; camelCase default |
| ORM/migrations | `sea-orm` (sqlx-postgres runtime), `sea-orm-migration` | two independent migration binaries/libs |
| Money | `rust_decimal` (serde-str helper) | `round_dp(4)` render |
| JWT | `jsonwebtoken` | HS256, `exp` required |
| Redis | `redis` (tokio-comp) | pub/sub fan-out |
| Azure | `azure_storage_blobs` | SAS; UDK preferred, account-key fallback |
| LM | `dsir = "0.1.1"` | `TestCompletionModel` for mock; Azure path per §7.1 |
| Util | `serde`, `serde_json`, `uuid` (v4), `chrono` (rfc3339 `+00:00`), `thiserror`, `tracing`, `reqwest` (json), `anyhow` (bin-level only) | |
| Dev/test | `proptest`, `testcontainers` (postgres, redis modules), `wiremock`, `tempfile` | |

Version pinning policy: every dep pinned to an exact version at first add; upgrades are deliberate diffs.

## 5. Key Design Decisions

### 5.1 Tenant scoping without schema_translate_map

SQLAlchemy's per-request `schema_translate_map` has no SeaORM analog. Replacement mechanics:

```rust
// db/routing.rs — the ONLY place unqualified names get a schema context
pub async fn with_tenant_connection<F, T>(reg: &DbRegistry, target: &Target, f: F) -> Result<T>
where F: for<'c> FnOnce(&'c DatabaseTransaction) -> BoxFuture<'c, Result<T>> {
    let conn = target.engine().begin().await?;            // DatabaseTransaction
    match &target.schema {                                 // Some = STARTUP_POOL, None = silo public
        Some(schema) => {
            let safe = identifiers::assert_safe_schema_name(schema)?;
            conn.execute_unprepared(&format!("SET LOCAL search_path = {safe}, public")).await?;
        }
        None => {}
    }
    f(&conn).await?;
}
```

Invariants:
- **Transaction-local only** (`SET LOCAL`) because pools are shared across tenants; session `SET` on a pooled connection would leak across checkouts.
- The identifier gate runs before interpolation; adversarial proptest ports the grammar tests.
- Silo tenants run on dedicated cached `DatabaseConnection`s (bounded `HashMap<Dsn, DatabaseConnection>` behind `Mutex`), preserving the bounded-cache and no-fallback semantics of `EngineRegistry`.

### 5.2 Native command handler (replaces gRPC)

```rust
pub struct CommitCommand { tenant_ctx, user_id, command_type, aggregate_id, expected_version: i32, payload_json: String }

pub async fn commit(conn: &DatabaseTransaction, cmd: CommitCommand) -> CommitOutcome;
// 1. validate expected_version in 0..=i32::MAX-1 else Outcome{success:false, code:VALIDATION, ..} (no writes)
// 2. read stream head: SELECT max(version) FROM events WHERE aggregate_id=$1 (inside caller tx)
// 3. INSERT events(aggregate_type='LEDGER', version=head+1, data=payload_json, metadata={user_id, request_trace_id, api_scope})
//    unique_aggregate_version violation => Outcome{success:false, tracking_error:"version conflict"} ; tx rolls back upstream
// 4. projections::apply_journal_entry_projection(...) when command_type=="BOOK_JOURNAL_ENTRY"
// 5. Outcome{success:true, dynamic_version:head+1}
```

Payload JSON keys remain snake_case exactly as Python wrote them (`description`, `value_date`, `lines[].account_number/debit_amount/credit_amount`; override: `bank_transaction_id`, `matched_system_entity_id`, `override_reason`, `user_id`). Amount strings pass through verbatim (`String`, never parsed). The whole flow runs inside ONE transaction opened by the GraphQL resolver via `with_tenant_connection`. Resolvers never propagate downstream failure: they map `CommitOutcome` to `TransactionStatus`/`ReconciliationStatus`.

### 5.3 GraphQL guard parity

async-graphql `Guard` implementations return `async_graphql::Error::new(msg).extend_with(|_, e| e.set("code", "UNAUTHENTICATED"|"FORBIDDEN"))`. Message strings copied verbatim from `graphql_schema.TenantContextRequired` / `permissions.ScopeRequired`:
- `"Missing authorization: no tenant context was resolved"`
- `"Authorization failure: tenantId does not match the authenticated tenant context"`
- `"Authorization failure: required scope is not granted"`

Pagination validation raises `BAD_USER_INPUT` with `"{field} must be non-negative, got {value}"` before any DB touch. Context extraction mirrors `main.get_graphql_context`: swallow auth failures into `None` context; never HTTP-401 on `/graphql`.

### 5.4 Wire-format details

- Money: `Decimal::from_str` (DB NUMERIC(28,4)) → `normalize()` stripped then `round_dp(4)` → `to_string()` guarantees exactly 4 fractional digits ("1200.0000"). Property-tested against Python's `Decimal.quantize(0.0001)` outputs via goldens.
- Timestamps: `chrono::DateTime<Utc>` → `to_rfc3339_opts(SecondsFormat::AutoSi, false)` reproduces `isoformat()`'s `+00:00` style. Golden-pinned.
- urql v5 issues **GET** queries: async-graphql-axum serves query operations over GET with `?query=&operationName=&variables=`; contract test pins it.

### 5.5 Realtime hub

Port `realtime/hub.py` semantics onto axum WS: envelope auth via shared `auth::resolve_tenant_context`; scope/routing validation producing identical ack/error frames; handlers insert into `internal_dms` (dm) or tenant-scoped `bridge_messages` (bridge) BEFORE publishing to Redis (`chat:dm:<lo>:<hi>` sorted-participant key / `chat:bridge:<tenant_id>`); local `ConnectionManager` tracks topic subscriptions per socket for delivery. DM ciphertext stored verbatim. The mounted endpoint implements full-hub semantics while emitting scaffold-compatible frames (frames are the contract).

### 5.6 Vault

`lookup_document` selects from tenant-scoped `tenant_documents` (row exists ⇔ owned). `mint_read_sas` builds read-only single-blob SAS expiring `now + 15min`: prefer user-delegation key via `azure_storage_blobs`; fallback account-key signature. Config from `AZURE_STORAGE_ACCOUNT_{NAME,URL,KEY}` read at issue time. Failure ⇒ `FORBIDDEN` GraphQL error, no URL.

### 5.7 Copilot on dsir

- **Signatures**: `#[derive(Signature)]` structs `CategorizeTransaction`, `ScoreMatch`, `AnswerWithGrounding`, automation step sigs. Untrusted fields (`transaction_text`, `bank_transaction`, `user_message`) remain plain data inputs; instructions never interpolate them; monetary values stay out of model-generated numeric outputs (amounts come from grounding/request as Monetary_String).
- **Modules**: `SuggestionModule` wraps `ChainOfThought<SuggestSignature>`; `ReconciliationModule` wraps `Predict<ScoreSignature>`; `ChatModule` wraps `ReAct` bound to read-only grounding tools (balances lookup, ledger lookup, suggestion history).
- **LM binding** (`copilot/lm.rs`): `COPILOT_LM_PROVIDER` ⇒ `azure_openai` (rig Azure client or openai-compatible base_url — see §7.1) | `mock` (dsir `TestCompletionModel` scripted queue). Fail-fast naming the first missing var; frozen settings whose Debug renders names only.
- **Engine**: capability orchestrators keep the audit-before-output ordering (write `AI_Action_Audit_Record`, fail-closed on audit/grounding unavailability), advisory-only persistence (`PENDING`), acceptance through `CommandGate` under the *accepting* user's context (`ledger:write` enforced, submission audited).
- **Automation**: definitions persisted in `ai_automation_definitions`; async tokio runner transitions `ai_automation_runs` to terminal statuses idempotently.
- **Eval**: scenario scripts drive `TestCompletionModel`; determinism/fail-closed properties port 1:1 from Hypothesis to proptest.

### 5.8 Configuration & errors

`config::Settings::from_env()` validates both DB prefixes fully before opening pools; error messages name the first offending variable in `{PREFIX}_{SUFFIX}` order (parity with `load_settings`). `errors.rs` mirrors `db/errors.py`: `PersistenceConfigError`, `TenantResolutionError`, `SiloRoutingError`, `SchemaProvisionError`, plus `AuthError::{Unauthorized, Forbidden, ServerMisconfiguration}` and `HubError::{Authentication, Validation, Authorization}`.

## 6. Migration Re-Baseline

Two sea-orm-migration sets applied by name (each a small lib consumed by `sea-orm-cli`-style binaries under `migrations/*/src/bin`):

- **Set A `global_catalog`**: uuid-ossp ext, enums `tenant_tier`/`user_role`, tables `tenants`, `users`, `tenant_assignments` (+unique pair, idx), `internal_dms` (+unique channel_key, idx) — identical DDL to Alembic head `96fc22216c32`.
- **Set B `tenant_template`** (schema-agnostic; applied with explicit search_path/version table per target):
  1. `events` (unique `(aggregate_id,version)`, idx), `chart_of_accounts`, `projected_ledger_entries`, `bridge_messages` — identical to Alembic head chain.
  2. Append-only enforcement revision: `reject_event_mutation()` plpgsql function, `events_append_only` BEFORE UPDATE OR DELETE trigger, `REVOKE TRUNCATE` — byte-equivalent SQL to `c3a7f1d2e8b4`.
  3. Fold-in revisions creating previously-unversioned runtime tables: `tenant_documents`; `ai_suggestions`; `ai_reconciliation_proposals`; `ai_chat_sessions`; `ai_chat_turns`; `ai_action_audit_records`; `ai_automation_definitions`; `ai_automation_runs` (DDL transcribed from `db/tables.py` + `copilot/tables.py` metadata).

Verification: schema-diff test migrates one database with Alembic (Python, dev-time only) and another with SeaORM sets and asserts information_schema equality for all shared objects (Req 12.2).

## 7. Open Spikes (time-boxed, P0/T8.0)

1. **Azure LM path** — preferred: contribute `"azure" =>` arm to dsir's `from_model_string` (same-org PR) constructing rig's Azure client from the four env vars; fallback (zero dsir changes): `LMClient::from_openai_compatible("https://<acct>.openai.azure.com/openai/v1", key, deployment)`.
2. **dsir global `configure()` concurrency** — verify process-global LM/adapter settings behave under concurrent requests; if unsuitable, inject `LM` per module instance instead of using globals.
3. **ReAct tool trait shape** — confirm dsir tool interface supports the three read-only grounding tools with typed returns.
4. **azure_storage_blobs SAS API** — confirm user-delegation-key issuance + blob SAS signing surface; otherwise ship account-key path first.
5. **Toolchain** — align `rust-toolchain.toml` with dsir's MSRV requirement ("latest stable").

## 8. Testing Strategy

| Layer | Mechanism |
|---|---|
| Golden parity | `tests/golden/*.json` + harness replaying against spawned Core (Phase 1 captures; cumulative merge gate) |
| Property suites | proptest ports of Hypothesis suites, ≥100 iterations, deadline-free, docstrings citing "Property N … Validates: Requirements X.Y" |
| DB-backed | `testcontainers` postgres module; skip-with-message when Docker unavailable (mirrors importorskip behavior) |
| Redis-backed | `testcontainers` redis module for fanout tests |
| LM | scripted `TestCompletionModel` (no network); wiremock only where HTTP-level behavior matters |
| CQRS differential (transition) | old-Python vs Core against same DB via `--serve-grpc-compat`; responses diffed |

Naming: `apps/core/tests/<area>_<property|example|integration>.rs` mirroring the Python suite taxonomy so requirement↔test mapping stays auditable.

## 9. Phasing & Cutover

P0 foundations → P1 golden capture → P2 shell/auth → P3 data layer → P4 reads → P5 native write → P6 vault → P7 realtime → P8 copilot → P9 hardening/cutover. Full DAG in `tasks.md`. Cutover deletes `apps/api`, `apps/ledger`, `ledger.proto`, the compat flag; updates `AGENTS.md`, `docs/prd.md` pointers, and web `DEFAULT_GRAPHQL_URL` env-ization.
