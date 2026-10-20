# Design — Local Desktop / Offline Runtime

## Topology

```
┌─ LedgerMind.app / ledgermind.exe ─────────────────────────┐
│  Tauri webview  ──► http://127.0.0.1:8480                 │
│       ▲                    │ (spawned sidecar process)    │
│  ledgermind-local sidecar  │                              │
│    ├─ /graphql /api/v1/* /ws/chat /auth/*  (unchanged)    │
│    ├─ /api/v1/local/*      (local session, cloud connect) │
│    ├─ /mcp                 (MCP over HTTP, local bearer)  │
│    └─ / + /runtime-config.json  (embedded Vite build)     │
│  embedded Postgres  ◄── SeaORM (global_catalog +          │
│  (postgresql_embedded)      tenant_pool DBs, same node)   │
│  media root: <data>/media   OCR models: embedded .rten    │
└───────────────────────────────────────────────────────────┘
        │ only egress                       ▲
        ▼                                   │ stdio
  hosted OpenAI-compatible LM      ledgermind-mcp ── agent harnesses
  (user token; `hosted` provider)         (Claude Desktop, Cursor, …)
```

## Decisions

### 1. Embedded PostgreSQL, not SQLite

The core's invariants are Postgres-deep: `global_catalog`/`tenant_*` schemas,
`SET LOCAL search_path` routing, `NUMERIC(28,4)`, `::uuid` casts, uuid-ossp,
append-only triggers. `postgresql_embedded` runs a real PostgreSQL under
`<data>/pg` — **zero data-layer changes**, migrations and golden fixtures
keep working. `bundled` feature embeds the archive for offline installs;
without it binaries download once to `~/.theseus/postgresql` and cache.

### 2. Same-origin serving

axum serves the Vite `dist` (located via `LEDGERMIND_WEB_DIR`, the Tauri
resource dir, or `apps/web/dist` relative to cwd) plus a dynamic
`runtime-config.json` on the same loopback origin. No CORS, no env plumbing,
no asset-protocol quirks; `/graphql`, `/api/v1/*`, `/ws/chat` all same-origin.

### 3. Local session, not no-auth

The whole perimeter is scope-gated; rather than weaken guards we mint a
Local_Session (HS256) at `POST /api/v1/local/session` for the seed tenant +
full local scopes, signed by a per-install secret persisted in the data dir.
`workspaces` handlers gain a `local_mode` fallback on `AppState` (issuer
`"local"`) so onboarding works; `/auth/tenants` lists local tenants.

### 4. `hosted` LM provider

`COPILOT_LM_PROVIDER=hosted` binds dsir case-1 (OpenAI-compatible):
`base_url = LEDGERMIND_CLOUD_LM_BASE_URL`, `api_key = user token`,
`model = LEDGERMIND_CLOUD_MODEL` (default `openai:gpt-4o-mini` naming).
Token resolution order: `LEDGERMIND_CLOUD_TOKEN` →
`LEDGERMIND_CLOUD_TOKEN_FILE` → `<data>/cloud-session.json` (written by
`POST /api/v1/local/cloud/connect`, which also re-binds the LM live).
The SPA "Connect" runs PKCE against the configured issuer, then POSTs the
access token to connect; a paste-a-key path covers API-key providers.

### 5. OCR on-device

`ocrs` + `image` behind the `ocr` cargo feature. Build script embeds
`apps/core/models/{text-detection,text-recognition}.rten` via
`include_bytes!` when `scripts/fetch-ocr-models.sh` has fetched them
(pinned S3 URLs + sha256); otherwise extract returns 503 with a clear
message. Extracted text is persisted as `<media_root>/_extracted/{id}.json`
— no schema change.

### 6. MCP as a thin shell over the tool registry

`mcp.rs` implements the JSON-RPC method dispatch once; two transports:
- `POST /mcp` on the running local server — bearer-gated with the standard
  local session token (mint via `POST /api/v1/local/session`), so only a
  caller that can mint a loopback token can drive tools over HTTP.
- `ledgermind-mcp` stdio binary — if `<data>/server.json` points at a live
  server it mints a session token and proxies `POST /mcp` (single-Postgres
  invariant), else it boots the embedded runtime itself.

`tools/list` = `tool_specs()`; `tools/call` → `tools::invoke` with the local
context → `result.result` serialized as MCP content.

## File map

| Path | Change |
|---|---|
| `apps/core/src/local/mod.rs` | data dir, embedded PG, local settings, runtime |
| `apps/core/src/local/http.rs` | `/api/v1/local/*`, `/mcp`, SPA + runtime-config |
| `apps/core/src/mcp.rs` | MCP JSON-RPC dispatch (shared) |
| `apps/core/src/ocr.rs` | ocrs engine + persistence |
| `apps/core/src/bin/ledgermind-local.rs` | headless local server |
| `apps/core/src/bin/ledgermind-mcp.rs` | stdio MCP |
| `apps/core/src/copilot/lm.rs` | `hosted` provider |
| `apps/core/src/workspaces/http.rs` | local_mode identity fallback |
| `apps/core/src/lib.rs`, `main.rs`, `api/mod.rs` | wiring |
| `apps/core/build.rs`, `Cargo.toml` | feature `local`/`ocr`, model embed cfg |
| `apps/web/src/lib/{auth,runtime-config}.ts`, `app.tsx` | desktop session + cloud card |
| `apps/desktop/` | Tauri 2 shell |
| `scripts/fetch-ocr-models.sh` | pinned model fetcher |

## 18 October 2026 — Desktop build and lifecycle continuation

The [canonical implementation handoff](../../../docs/engineering/desktop-workspace/handoff.html) contains the current system boundaries, data contracts, rationale (D-02, D-05), and inspected UI references. It preserves the existing canonical Finance OS runtime and shared web/desktop SPA. Earlier sections remain historical context where the dated continuation replaces a design decision.
