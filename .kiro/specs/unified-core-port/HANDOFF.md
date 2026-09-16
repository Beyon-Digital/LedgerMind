# HANDOFF — Unified Core Port (`apps/core`) — Session Continuation Guide

> **✅ PORT COMPLETE (2026-08-26).** P0–P9 are DONE and verified (default
> suite 51/51 · container suites 8/8 · clippy `-D warnings` clean ×2 · parity γ
> goldens green). `apps/api` and `apps/ledger` are DELETED; docker-compose uses
> the machine's shared postgres instance. Everything below is retained as the
> historical session record — for current conventions read root `AGENTS.md`,
> and for status read `tasks.md` (checkboxes + Progress Log are authoritative).

**Read this first in any new session. It supersedes memory.**
Spec of record: `.kiro/specs/unified-core-port/{requirements.md,design.md,tasks.md,adr-spikes.md}` — EARS requirements Req 1–21, phased DAG P0–P9 in `tasks.md` with checkbox + Progress Log conventions (tick boxes + dated entries as you complete work).

---

## 1. Mission & Approved Decisions

Replace `apps/api` (FastAPI/Strawberry ~10k LOC) + `apps/ledger` (tonic stub) with ONE Rust binary `apps/core`: **axum + SeaORM + async-graphql + dsir 0.1.1 (exact-pinned)** under **bit-exact wire parity**, enforced by golden fixtures captured from the live Python app.

User-approved decisions (do not relitigate):
1. Copilot ports NOW to Rust using **dsir** (`https://github.com/Psyborgs-git/dynamic-self-improving-rust`, same org).
2. Migrations re-baselined in SeaORM (two independent sets; Alembic retired).
3. Binary lives in NEW crate `apps/core`.
4. **Bit-exact wire parity** (SDL, error codes/messages, money strings, timestamps, WS frames).

## 2. VERIFIED STATE — all green as of last run

| Suite | Location | Status |
|---|---|---|
| Default | `apps/core` (`cargo test`) | **38/38** — Properties 1–10,17,18; golden replays; SDL parity; GET contract; WS transcript parity |
| Container | `apps/core/tests-container` (`cargo test --manifest-path tests-container/Cargo.toml`) | **4/4** — schema_diff (Alembic-head coverage), db_routing (Props 5–7), reads e2e, commands e2e (Props 11–12) |
| Clippy | both manifests, `--all-targets -- -D warnings` | clean |

Phases DONE: P0 foundations · P1 goldens+parity harness · P2 shell/auth/SDL · P3 data layer · P4 reads · P5 native command path · P7 realtime.
IN FLIGHT: **P6 vault** — `src/vault.rs` written but NOT compiled; resolver unwired; see §4.
TODO after: P8 copilot (~4.4k LOC port), P9 cutover.

Nothing has been committed to git (user never asked).

## 3. Environment Gotchas (learned the hard way)

- **DISK**: host fills fast. Before ANY build: `df -h /`. Levers (all pre-approved by user): `rm -rf ~/.cargo/registry/src ~/.cargo/registry/cache`; `cargo clean`; Docker Desktop restart + prune (freed ~14GB once; postgres image gets deleted → testcontainers re-pulls). In-repo consumers are small except `target/`.
- **Shared cargo target**: `apps/core/.cargo/config.toml` sets `target-dir = "../../target"` (repo root `<repo>/target`); `tests-container/.cargo/config.toml` → `"../../../target"`. This dedupes the dep tree — WITHOUT IT two ~4GB trees appear and disk dies. Keep these files.
- **Profiles** in `apps/core/Cargo.toml` (KEEP): `[profile.dev] debug="line-tables-only"`, same for test; `[profile.*.package."*"] debug=false`. Full-debuginfo tree ≈10GB; slimmed ≈5GB.
- Always `CARGO_INCREMENTAL=0` for builds/tests.
- Build takes ~25–45min cold (dsir→arrow→rig is huge). Run backgrounded with `nohup … > /tmp/x.log 2>&1 &` then poll `tail` + `pgrep -x cargo`. DON'T run second cargo concurrently (target lock).
- Docker daemon occasionally wedges (commands hang): fix = `osascript -e 'quit app "Docker"'; sleep 3; open -a Docker`, wait-poll `docker version`.
- **postgres:16-alpine lacks working `gen_random_uuid()` in our runs — USE `uuid_generate_v4()`** (uuid-ossp installed by migrations) everywhere in SQL/tests.
- sqlx strict typing: decode UUID/bigint columns via `::text` casts in SELECT; bind string→uuid params with `$n::uuid` casts; enum cols `tier::text AS tier`.
- sea-orm-migration wraps Postgres migrations in its OWN transaction → tenant-template application MUST wrap in an OUTER explicit tx whose first statement is `SET LOCAL search_path TO "<schema>", public` (public REQUIRED — dropping it broke uuid-ossp resolution; extension pinned `WITH SCHEMA public`). See `src/db/provisioner.rs`.
- Enum default byte-parity: catalog migration uses `DEFAULT 'STARTUP_POOL'::global_catalog.tenant_tier` (matches SQLAlchemy-stored expression; fixture pins it).
- async-graphql 7.2.1 quirks: `Request` has `.data()` only (no `data_opt`) → conditional insert in `lib.rs graphql_handler`; guard attr expressions receive resolver args by name (`tenant_id.clone()`); guards needing args + unused body param ⇒ `#[allow(unused_variables)] // tenant_id feeds the guard expression path`.
- proptest block form ONLY works at module scope: `proptest! { #![proptest_config(...)] #[test] fn x(...) }` directly inside `mod tests` (never nested inside another fn — "cannot test inner items"). Needs `use proptest::prelude::*;` at mod top. Plain `///` doc comments directly above `proptest!` trip "unused doc comment" — use `//`.
- Wire-format pins: money = exactly 4 fractional digits via `render::format_money` (rust_decimal Display DROPS trailing zeros below scale 4 — manual mantissa render); timestamps = Python isoformat style `2026-01-20T12:00:00[.ffffff]+00:00` via `render::format_utc_isoformat`.
- SDL parity test normalizes BOTH sides: strip `"""…"""` descriptions, built-in `directive @…` defs, inline `@specifiedBy(...)`, ` = null` defaults, sort blocks/lines, unify indentation + `{SCHEMA}` placeholders. See `src/graphql/tests.rs`.

## 4. CURRENT POSITION — finish P6 Vault (mid-flight)

**Written, uncompilable-yet:** `apps/core/src/vault.rs` (module registered? NO — add `pub mod vault;` to `src/lib.rs`).
**Dep added:** `azure_storage_blobs = "0.21.0"` in Cargo.toml; fetched to `~/.cargo/registry/src/index.crates.io-1949cf8c6b5b557f/azure_storage_blobs-0.21.0`.

### 4a. azure_storage_blobs 0.21.0 API FACTS (verified from vendored source)

- `BlobClient::shared_access_signature(permissions: BlobSasPermissions, expiry: time::OffsetDateTime) -> azure_core::Result<BlobSharedAccessSignature>` — **async**; requires account-key credentials (errors on TokenCredential); canonicalized resource built internally as `/blob/{account}/{container}/{blob}`.
- User-delegation variant exists separately requiring TokenCredential (skip; account-key path ships first per ADR).
- `BlobClient::generate_signed_blob_url<T: SasToken>(&self, sig: &T) -> Result<Url>` — returns FULL url with query set from `sig.token()?`.
- Client construction: `BlobServiceClient::new(endpoint_url_string, StorageCredentials)` then `.container_client(name)` / `.blob_client(name)`. Credentials: `azure_storage::StorageCredentials::account_key(account_name, key)`.
- ⚠️ expiry is **`time::OffsetDateTime`** (azure_core re-exports `time`) NOT chrono — convert: `time::OffsetDateTime::from_unix_timestamp(now.timestamp())` + `.replace_...` or add `time::Duration::minutes(15)`.
- `BlobSasPermissions` struct location not yet grepped: run `grep -rn "pub struct BlobSasPermissions" <crate-src>`; expect fields read/write/delete/list/… + likely `Default` or `new()`; we need read:true only.

### 4b. FIX `src/vault.rs::default_signer` (current body uses GUESSED builder-chain API — replace)

Target implementation shape:
```rust
fn default_signer(req: &SasRequest<'_>) -> Result<String, VaultConfigurationError> {
    use azure_storage_blobs::prelude::*;
    let key = std::env::var(AZURE_STORAGE_ACCOUNT_KEY_ENV)
        .map_err(|_| VaultConfigurationError(AZURE_STORAGE_ACCOUNT_KEY_ENV.into()))?;
    let creds = azure_storage::StorageCredentials::account_key(req.account_name, key);
    let service = BlobServiceClient::new(req.account_url.to_string(), creds);
    let blob = service
        .container_client(req.container.to_string())
        .blob_client(req.blob_path.to_string());
    // SDK signs with wall-clock now; TTL enforced by caller (see below).
    let expiry = time::OffsetDateTime::now_utc() + time::Duration::minutes(SAS_TTL_MINUTES);
    let sig = tokio::task::block_in_place(|| futures_executor_block_on(
        blob.shared_access_signature(
            BlobSasPermissions { read: true, ..Default::default() },
            expiry,
        ),
    )).map_err(|e| VaultConfigurationError(format!("sas: {e}")))?;
    Ok(blob.generate_signed_blob_url(&sig)
        .map_err(|e| VaultConfigurationError(format!("sas url: {e}")))?
        .to_string())
}
```
NOTES: (a) the SAS call is async — either make `SasSigner` async or block briefly (tests inject fakes anyway; production path already sits in async ctx — simplest is change `mint_read_sas` + `SasSigner` to take `&mut` nothing but RETURN a future OR accept pre-built signer output; RECOMMENDED: keep `SasSigner` sync for properties, and have `resolve_private_document_url` (async) call the SDK directly when `signer == default`, i.e., split: sync `build_sas_request` (pure) + async `default_signer_async(req)`). Decide cleanly rather than blocking inside async.
(b) `mint_read_sas` returns `(url, expires_at)`; expires computed from injected `now` for PROPERTIES, but default SDK path uses real clock — Property 13 asserts via FAKE signer capturing `SasRequest` (ttl_minutes()==15, read_only true, single blob path), NOT via SDK. Mirror Python's injectable-generator design.
(c) `decimal_from_text` helper in vault.rs is probably unnecessary — remove if clippy flags dead code.

### 4c. Remaining P6 steps (concrete)

1. Add `pub mod vault;` to `src/lib.rs`.
2. Fix `default_signer` per 4a-b (split sync/async cleanly).
3. Wire resolver `get_private_document_url` in `src/graphql/mod.rs` (currently `Err(not_yet_ported("vault lands in Phase 6"))`):
   - guards already attached (`ledger:read`);
   - registry+tenant via existing `required_registry/required_tenant`;
   - `resolve_target` → `with_tenant_connection` → `vault::lookup_document(tx, uuid)` ;
   - `None` ⇒ GraphQL error FORBIDDEN code, message mirroring Python ("Authorization failure…" class — capture exact string from `document_vault.py resolve_private_document_url` GraphQLError before finalizing; it raises Authorization_Error code FORBIDDEN);
   - Some ⇒ `load_vault_settings()` (500-class INTERNAL on config error), `mint_read_sas(record,&settings,Utc::now(),&default_signer_arc())` → `SecureUrlResult{document_id, authorized_url, expires_at: expires_at formatted isoformat}`.
4. Unit tests (default suite): Property 13 via fake signer (assert ttl exactly 15 min, read-only, single-blob container/path passthrough, url composition) + settings redaction Debug + load_vault_settings fail-fast naming env var.
5. Container test additions to `tests-container/tests/vault_integration.rs`: Property 14 — provision TWO tenants; insert `tenant_documents` row for A only; token A asks for own doc ⇒ success shape; A asks for B's doc id ⇒ FORBIDDEN, no URL; also B asking A's ⇒ FORBIDDEN. Reuse patterns from reads_integration.rs.
6. Golden capture extension OPTIONAL (deferred OK): DB-backed captures for getPrivateDocumentUrl require Azurite or fake signer — skip; wire-parity for this op rests on error-code + shape parity.

### 4d. Definition of done P6
`cargo test` (default) + `cargo test --manifest-path tests-container/Cargo.toml` + clippy both — ALL GREEN; tick tasks.md 6.1 box + Progress Log entry; commit nothing unless asked.

## 5. P8 Copilot Port — plan recap (biggest phase)

Files map 1:1 from `apps/api/src/finops_api/copilot/*` → `apps/core/src/copilot/*`:
- `lm.rs`: `COPILOT_LM_PROVIDER` mock|azure_openai; azure = LM builder case-1 (`base_url=https://{acct}.openai.azure.com/openai/v1`, api_key, model=deployment) — zero dsir changes; mock = `dsir::LMClient::Test(TestCompletionModel)` injected via public `LM::with_client`; fail-fast naming missing var (Req 2.2); secret-safe Debug. Configure once at startup; tests inject per-module LMs.
- `prompts.rs`: `#[derive(Signature, Clone, Debug)]` structs for CategorizeTransaction/ScoreMatch/AnswerWithGrounding + automation step sigs (`#[input]`/`#[output]` attrs); untrusted text stays DATA-only; monetary values NEVER model-generated.
- `modules.rs`: SuggestionModule=`ChainOfThought<S>`, ReconciliationModule=`Predict<S>` (`Predict::<S>::call(input) -> Predicted<S::Output>`), ChatModule=`ReAct` + read-only grounding tools.
- grounding.rs / store.rs (ai_* tables via raw SQL like other resolvers) / command_gate.rs (scope+audit+delegate to ledger::commit; ACTION_SCOPES table parity) / engine.rs (audit-BEFORE-output ordering; advisory-only; accept flows only through gate) / automation.rs (tokio runner, terminal statuses) / eval.rs (dsir Evaluate under TestCompletionModel scripts).
- 10 GraphQL fields wired into RootQuery/Mutation replacing their `not_yet_ported` stubs (names/types already in SDL + golden).
- Properties 18–22 from requirements.md each map to one proptest citing Req numbers; MockLm determinism + fail-closed parsing + advisory-no-write are the critical three.
- dsir API refs: `configure(lm, ChatAdapter)` global; `TestCompletionModel::new([AssistantContent…])` + `push_response`; examples in vendored crate `crates/dsir/examples/0*.rs` (local registry copy).

## 6. P9 Cutover checklist (final phase)
compose e2e serving real apps/web · perf smoke vs Python baseline · AGENTS.md rewrite (workspace table: core replaces api+ledger; uv section removed; shared-target/profile notes) · delete apps/api, apps/ledger, ledger.proto, grpc-compat idea (dropped — native path proven; note deviation in tasks.md) · web `DEFAULT_GRAPHQL_URL` env-ization · archive goldens.

## 7. Command cheat-sheet
```bash
cd apps/core
CARGO_INCREMENTAL=0 cargo test                                   # default suite
CARGO_INCREMENTAL=0 cargo test --manifest-path tests-container/Capture.toml  # typo-guard: it's Cargo.toml
CARGO_INCREMENTAL=0 cargo test --manifest-path tests-container/Cargo.toml
CARGO_INCREMENTAL=0 cargo clippy --all-targets -- -D warnings
CARGO_INCREMENTAL=0 cargo clippy --manifest-path tests-container/Cargo.toml --all-targets -- -D warnings
# golden recapture (Python reference; needs uv + Docker):
cd ../api && uv run python scripts/capture_goldens.py
uv run python scripts/dump_alembic_head_schema.py   # schema fixtures (only if migrations change)
```
Background-build pattern: `nohup … > /tmp/b.log 2>&1 &` then poll `tail /tmp/b.log; pgrep -x cargo`.

## 8. Key file map (new code)
```
apps/core/src/{lib,main,config,errors,identifiers,render,auth,vault}.rs
apps/core/src/graphql/{mod,guards,scalars,types,tests}.rs   # mod has resolvers+helpers
apps/core/src/db/{mod,registry,routing,provisioner,provision,bootstrap}.rs
apps/core/src/ledger/{mod,command,projections}.rs
apps/core/src/realtime/{mod,envelope,hub,ws}.rs
apps/core/migrations/{global_catalog,tenant_template}/      # sea-orm sets (raw SQL)
apps/core/tests/{golden_parity.rs,golden/*}
apps/core/tests-container/tests/{schema_diff,db_routing,reads_integration,commands_integration}.rs (+common/mod.rs)
apps/api/scripts/{capture_goldens.py,dump_alembic_head_schema.py}
.kiro/specs/unified-core-port/*                             # spec + this handoff
```

## 9. Known cosmetic debt (fix opportunistically, never block)
- `src/db/routing.rs db_err` pub(crate); some `#[allow(dead_code)]` placeholders in registry/config; graphql/mod.rs large single file (fine until P8 adds copilot.rs sibling).
- `tests/common/mod.rs` query_strings expects column alias `table_name`.
- Stray `apps/api/pnpm-lock.yaml` (ignore forever).
