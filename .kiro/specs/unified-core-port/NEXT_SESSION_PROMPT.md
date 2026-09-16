# PROMPT FOR NEXT SESSION — Unified Core Port continuation

Copy everything below this line into the new agent session.

---

You are continuing an in-flight engineering effort in the repo at
`/Users/jainamshah/Documents/GitHub/LedgerMind`. Work ONLY inside that
directory. You are picking up a large, mostly-complete port mid-stream; your
job is to finish Phase 6, then execute Phases 8 and 9 of an approved plan.

## Mission (approved, do not relitigate)

Consolidate two backend services — `apps/api` (FastAPI/Strawberry, Python,
~10k LOC) and `apps/ledger` (tonic gRPC stub, Rust) — into ONE Rust binary
`apps/core`, built on **axum + SeaORM + async-graphql + dsir 0.1.1**
(`github.com/Psyborgs-git/dynamic-self-improving-rust`, crates.io `dsir`,
exact-pinned), under a **bit-exact wire-parity mandate** against the Python
reference: identical GraphQL SDL, error codes/messages, money strings
(exactly 4 fractional digits), timestamp strings (Python `isoformat()`
style, `+00:00`), `/ws/chat` frames, JWT semantics. User-approved decisions:
copilot ports NOW to Rust on dsir; migrations re-baselined in SeaORM; new
crate `apps/core`; bit-exact parity. Do not revisit these.

## MANDATORY READING (in order, before writing code)

1. `AGENTS.md` (repo root) — workspace/toolchain conventions.
2. `.kiro/specs/unified-core-port/HANDOFF.md` — **the authoritative session
   state**: verified status, azure_storage_blobs 0.21.0 verified API facts,
   exact fix list for the half-written vault module, full P8 dsir port plan,
   environment gotchas, command cheat-sheet, key file map.
3. `.kiro/specs/unified-core-port/tasks.md` — phased DAG P0–P9 with checkbox +
   dated Progress Log conventions. Phases P0–P5 and P7 are DONE and verified.
4. `.kiro/specs/unified-core-port/requirements.md` — EARS requirements Req
   1–21. Every numbered property maps to exactly one property-based test whose
   docstring/comments cite "Property N … Validates: Requirements X.Y" (≥100
   iterations). Follow this when adding tests; tick `tasks.md` checkboxes as
   you implement and append dated Progress Log entries.
5. Skim `docs/prd.md` §2–5 and `docs/ui-spec.md` only if contract questions
   arise; `.kiro/specs/unified-core-port/adr-spikes.md` for dsir/Azure/SAS
   spike outcomes.

## VERIFIED CURRENT STATE (all green at last run — re-verify first thing)

- Default suite (`cd apps/core && CARGO_INCREMENTAL=0 cargo test`): **38/38**
  — Properties 1–10/17/18, golden GraphQL replays, SDL parity, GET-query
  contract, WS transcript parity.
- Container suite (`CARGO_INCREMENTAL=0 cargo test --manifest-path
  tests-container/Cargo.toml`): **4/4 vs live Postgres** — schema_diff
  (SeaORM sets cover Alembic-head DDL exactly + documented fold-in tables +
  append-only trigger rejects UPDATE), db_routing (Properties 5–7),
  reads_integration (exact money/timestamps/pagination), commands_integration
  (concurrency conflict, atomic rollback on bad payload, verbatim amounts,
  override recording).
- Clippy `-D warnings` clean on both manifests.
- Nothing committed to git (user has not asked; never commit unprompted).

## YOUR IMMEDIATE TASK — finish P6 Vault (half-done)

`apps/core/src/vault.rs` EXISTS but does not compile yet (guessed Azure API);
`azure_storage_blobs = "0.21.0"` is already in Cargo.toml and fetched.
HANDOFF.md §4 has the complete fix list. Precisely:

1. Add `pub mod vault;` to `apps/core/src/lib.rs`.
2. Rewrite `vault.rs::default_signer` to the VERIFIED 0.21.0 API (HANDOFF §4a):
   - `BlobServiceClient::new(endpoint, StorageCredentials::account_key(
     account_name, key_from_env))` → `.container_client(..).blob_client(..)`;
   - `blob.shared_access_signature(BlobSasPermissions{read:true,
     ..Default::default()}, expiry).await?` where expiry is **time::OffsetDateTime**
     (NOT chrono) = now_utc + 15min;
   - `blob.generate_signed_blob_url(&sig)?` returns the full URL;
   - grep the vendored crate for `pub struct BlobSasPermissions` for exact fields.
   - Resolve the sync/async tension cleanly: keep the pure `SasRequest` +
     injectable signer for Property 13 (fake signer asserts ttl==15min,
     read-only, single-blob); make the production path async (call SDK
     directly in the resolver or provide an async default signer). Do NOT
     block_on inside async contexts.
3. Wire the resolver `get_private_document_url` in
   `apps/core/src/graphql/mod.rs` (currently `Err(not_yet_ported(...))`):
   guards already attached; use existing helpers `required_registry`,
   `required_tenant`, `db::routing::resolve_target`,
   `db::with_tenant_connection`; call `vault::lookup_document(tx, uuid)`;
   None ⇒ GraphQL error extensions code `FORBIDDEN` (mirror Python's
   Authorization_Error wording from `apps/api/src/finops_api/vault/
   document_vault.py::resolve_private_document_url`); Some ⇒
   `load_vault_settings()` (config error ⇒ INTERNAL class) then mint SAS ⇒
   `SecureUrlResult{document_id, authorized_url, expires_at}` with isoformat
   rendering via `render::format_utc_isoformat`.
4. Tests: Property 13 (default suite, fake signer: ttl exactly 15 min,
   read-only only, container/path passthrough, URL composition) + env
   fail-fast naming `AZURE_STORAGE_ACCOUNT_*` + secret-redacted Debug.
   Property 14 (container suite, new `tests-container/tests/
   vault_integration.rs`, mirror `reads_integration.rs` patterns): provision
   two tenants, seed `tenant_documents` row visible only to A; A own doc ⇒
   success shape; A asks B's doc id ⇒ FORBIDDEN no URL; B asks A's ⇒ FORBIDDEN.
5. Done = default suite + container suite + clippy (both manifests,
   `--all-targets -- -D warnings`) ALL GREEN; tick tasks.md box 6.1; add
   Progress Log entry.

## THEN — P8 Copilot port (largest phase; plan in HANDOFF §5)

Port `apps/api/src/finops_api/copilot/*` (~4.4k LOC) 1:1 into
`apps/core/src/copilot/*`: `lm.rs` (env provider mock|azure_openai; azure =
dsir LM builder case-1 `base_url=https://{acct}.openai.azure.com/openai/v1`
+ api_key + deployment-as-model; mock = `dsir::LMClient::Test(
TestCompletionModel)` injected via public `LM::with_client`; fail-fast naming
missing vars; credentials never logged), `prompts.rs` (`#[derive(Signature)]`
structs mirroring `signatures.py`; untrusted text data-only; money never
model-generated), `modules.rs` (ChainOfThought/Predict/ReAct), `grounding.rs`,
`store.rs` (ai_* tables, raw SQL like other resolvers), `command_gate.rs`
(scope+audit+delegate to `ledger::commit`), `engine.rs` (audit-BEFORE-output;
advisory-only; accepts flow only through gate), `automation.rs`, `eval.rs`,
and wire the 10 copilot GraphQL fields replacing their `not_yet_ported`
stubs (names/types already pinned in SDL golden). Properties 18–22 each map
to one proptest. dsir examples live in the vendored crate
`~/.cargo/registry/src/*/dsir-0.1.1/examples/`.

## THEN — P9 Cutover

docker-compose e2e serving real `apps/web` · perf smoke · rewrite root
`AGENTS.md` (core replaces api+ledger; drop uv section; document shared
target dir + slim profiles) · delete `apps/api`, `apps/ledger`,
`apps/ledger/proto` · env-ize `apps/web/lib/graphql/client.ts`
DEFAULT_GRAPHQL_URL · note the dropped grpc-compat-flag deviation in tasks.md.

## ENVIRONMENT RULES (violating these cost hours previously)

- ALWAYS `CARGO_INCREMENTAL=0` on builds/tests/clippy.
- Check `df -h /` before big builds; host fills fast. Approved space levers:
  `rm -rf ~/.cargo/registry/src ~/.cargo/registry/cache`; `cargo clean`;
  Docker Desktop restart + prune (postgres image may vanish → testcontainers
  re-pulls it). Stay inside the LedgerMind directory otherwise.
- Shared cargo target dir is configured via `.cargo/config.toml` files
  (`apps/core/.cargo/config.toml` → `target-dir="../../target"`;
  `tests-container/.cargo/config.toml` → `"../../../target"`). Never remove;
  without them two ~4GB dep trees appear.
- Profiles in `apps/core/Cargo.toml` (slim debuginfo) must stay — full-debug
  tree ≈10GB.
- Cold build ≈25–45min (dsir→arrow→rig). Background it:
  `nohup … > /tmp/x.log 2>&1 &` then poll `tail /tmp/x.log; pgrep -x cargo`.
  Never run two cargo processes concurrently.
- Docker daemon sometimes wedges (commands hang): quit+reopen Docker Desktop,
  poll `docker version`.
- In SQL/tests ALWAYS `uuid_generate_v4()` (never `gen_random_uuid()` — it
  errored in our image); decode uuid/bigint columns via `::text`; bind string
  params with `$n::uuid` casts; enum cols `tier::text AS tier`.
- sea-orm-migration wraps Postgres migrations in its own transaction; tenant-
  template application uses an OUTER tx starting
  `SET LOCAL search_path TO "<schema>", public` (public REQUIRED) — see
  `src/db/provisioner.rs`. Don't change migration DDL without regenerating
  fixtures via `apps/api/scripts/dump_alembic_head_schema.py`.
- async-graphql 7.2.1: `Request` has `.data()` only; guard attr expressions
  receive resolver args by name; unused body params carrying `tenant_id` get
  `#[allow(unused_variables)] // tenant_id feeds the guard expression path`.
- proptest block form only at module scope inside `mod tests`:
  `proptest! { #![proptest_config(...)] #[test] fn ... }`; needs
  `use proptest::prelude::*;` at mod top; plain `//` comments above blocks.
- Money/timestamps render ONLY through `render::format_money` /
  `render::format_utc_isoformat` (SDL/wire pins).

## STYLE / BEHAVIOR

- No code comments unless mirroring an existing convention; match the dense
  doc-comment style already present (Requirement citations welcome there).
- Exact-pinned deps only; keep `[profile.*]` slim-debug settings.
- Keep responses/actions terse and execution-focused; update `tasks.md`
  checkboxes + Progress Log and your todo list as you complete units so the
  user has visibility.
- If a tradeoff genuinely needs a human decision, ask one short batched
  question via the question tool; otherwise proceed with the documented
  default.

## START NOW

First command: read `AGENTS.md`, then
`.kiro/specs/unified-core-port/HANDOFF.md` end-to-end, re-run the three
verification commands above to confirm green baseline, then execute §4 (P6)
followed by P8 and P9.
