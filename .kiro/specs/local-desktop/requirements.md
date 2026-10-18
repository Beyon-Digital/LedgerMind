# Requirements Document — Local Desktop / Offline Runtime

## Introduction

**LedgerMind Local** packages the unified core (`apps/core`) plus the Vite SPA
(`apps/web`) into a single installable desktop application (Tauri 2) and a
headless `ledgermind-local` binary. A user installs it on Linux, macOS, or
Windows and gets the complete product surface — ledger, tax, reconciliation,
documents/media, copilot tools, OCR extraction — running fully on their own
machine with **zero external dependencies**: no Docker, no Postgres install,
no Redis, no Azure account.

The only component that may leave the machine is **LLM inference**, and only
after the user explicitly signs in: a `hosted` LM provider points the dsir
copilot at an OpenAI-compatible endpoint authenticated by the user's own
token (canonical-issuer access token or a pasted API key). Everything else —
storage, posting, reconciliation, tax, OCR — works offline.

A **local MCP server** (`ledgermind-mcp`, stdio; `POST /mcp` on the running
app) exposes the copilot tool registry to the user's own agentic harnesses
(Claude Desktop, Cursor, etc.).

## Glossary

- **Local_Runtime**: the embedded startup path (`core_lib::local`) that
  provisions the data dir, starts embedded Postgres, bootstraps, and binds
  the loopback HTTP perimeter.
- **Embedded_PG**: a PostgreSQL server managed by the `postgresql_embedded`
  crate — binaries cached/bundled per-OS, data dir under the app data dir.
- **Local_Session**: an HS256 bearer minted by `POST /api/v1/local/session`
  for the seed tenant with the full local scope set. Loopback-issued; never
  accepted by a remote deployment.
- **Hosted_LM**: the `COPILOT_LM_PROVIDER=hosted` binding — OpenAI-compatible
  `base_url` + the user's token as `api_key`; the only egress of the app.
- **MCP**: Model Context Protocol (JSON-RPC 2.0; `initialize`, `tools/list`,
  `tools/call`, `ping`).

## Requirements

### Requirement 1: Embedded data plane

**User Story:** As a desktop user, I want the entire data plane on my
machine, so the app works offline and my books never leave the device.

#### Acceptance Criteria

1.1. WHEN the app starts THEN the Local_Runtime SHALL create (or reuse) a
data directory under the platform app-data dir (`LEDGERMIND_DATA_DIR`
override honored).

1.2. WHEN no Postgres data dir exists THEN the runtime SHALL provision an
Embedded_PG cluster under the data dir and start it bound to `127.0.0.1` on
an OS-assigned port.

1.3. WHEN the embedded cluster is up THEN the runtime SHALL ensure the
`global_catalog` and `tenant_pool` databases exist, construct `Settings`
programmatically, and run the unmodified `db::bootstrap` (catalog
migrations → seed tenant → tenant template).

1.4. WHEN the machine is offline THEN all of 1.1–1.3 SHALL succeed (the
`bundled` cargo feature embeds the Postgres archive at build time; a
non-bundled build may fetch binaries once and cache them).

1.5. WHEN the app exits THEN the Embedded_PG process SHALL be stopped
cleanly so the data dir remains consistent for the next launch.

### Requirement 2: Local perimeter

**User Story:** As a desktop user, I want the same product UI/API available
locally, so every existing feature works unchanged.

#### Acceptance Criteria

2.1. WHEN the Local_Runtime serves HTTP THEN it SHALL bind `127.0.0.1` only
(default port `8480`, `LEDGERMIND_LOCAL_PORT` override; retries on a free
port when occupied).

2.2. WHEN the SPA is requested THEN the server SHALL serve the embedded /
co-located `apps/web` build with SPA fallback, and `GET
/runtime-config.json` SHALL return `desktop: true` plus same-origin
`apiBaseUrl`/`graphqlUrl`/`websocketUrl` for the bound port.

2.3. WHEN `POST /api/v1/local/session` is called THEN it SHALL return a
Local_Session bearer covering the local tenant with the full scope set
(`ledger:*`, `tax:*`, `media:*`, `copilot:*`, `workspace:*`, …).

2.4. WHEN workspace endpoints receive a Local_Session in local mode THEN
they SHALL resolve identity/tenancy through the local HS256 path (issuer
`"local"`) rather than the canonical verifier.

2.5. WHEN `GET /auth/tenants` runs in local mode THEN it SHALL list the
local tenants with their full granted scopes.

2.6. WHEN media storage runs in local mode THEN it SHALL use the `local`
MediaBackend rooted at `<data_dir>/media` regardless of Azure env state.

### Requirement 3: Hosted LLM behind user login

**User Story:** As a user, I want AI/copilot inference to be the only online
dependency, gated by my own account, so offline work is never blocked and my
data never leaves otherwise.

#### Acceptance Criteria

3.1. WHEN `COPILOT_LM_PROVIDER=hosted` THEN the LM SHALL bind as an
OpenAI-compatible endpoint (`LEDGERMIND_CLOUD_LM_BASE_URL` +
`LEDGERMIND_CLOUD_MODEL`) using the user's token as the bearer — sourced
from `LEDGERMIND_CLOUD_TOKEN`, `LEDGERMIND_CLOUD_TOKEN_FILE`, or the
persisted cloud session file in the data dir.

3.2. WHEN `POST /api/v1/local/cloud/connect` receives a token THEN the
runtime SHALL persist it (mode 0600) and re-bind the LM in-process so
copilot inference works without a restart.

3.3. WHEN no hosted token is configured THEN copilot/AI endpoints SHALL
surface their existing unconfigured-provider error and every other feature
SHALL continue to work.

3.4. WHEN the canonical issuer envs (`LEDGERMIND_AUTH_ISSUER_URL`,
`LEDGERMIND_AUTH_CLIENT_ID`, `LEDGERMIND_AUTH_AUDIENCE`) are configured THEN
`runtime-config.json` SHALL expose them so the SPA can run its PKCE sign-in
against the issuer and post the resulting access token to the connect
endpoint.

### Requirement 4: Local OCR

**User Story:** As a user, I want document text extraction to run on-device,
so scans/invoices never leave the machine.

#### Acceptance Criteria

4.1. WHEN `POST /api/v1/media/{id}/extract` is called on an owned media
object THEN the runtime SHALL decode the stored image, run the embedded
ocrs engine, persist the extracted text under the media root, and return it.

4.2. WHEN the OCR model files were not bundled at build time THEN extract
SHALL return 503 naming the missing bundle, and no other feature SHALL be
affected.

4.3. WHEN `extract_document_text` is invoked as a copilot tool (or via MCP)
THEN it SHALL run the same extraction and return `{text}`.

### Requirement 5: Local MCP server

**User Story:** As a power user, I want to point my own agentic harness at
LedgerMind's tools, so agents can read/post my books, compute tax, and
extract documents on my machine.

#### Acceptance Criteria

5.1. WHEN `ledgermind-mcp` runs over stdio THEN it SHALL speak MCP JSON-RPC
(`initialize`, `notifications/initialized`, `ping`, `tools/list`,
`tools/call`) with `tools/list` mirroring `copilot::tools::tool_specs()` and
`tools/call` dispatching through `copilot::tools::invoke` as the local
tenant context.

5.2. WHEN a local server instance is already running for the data dir THEN
`ledgermind-mcp` SHALL proxy to its `POST /mcp` endpoint instead of opening
a second Postgres on the same data dir.

5.3. WHEN `POST /mcp` on the running local server receives a valid
JSON-RPC request bearing the local MCP bearer THEN it SHALL dispatch it.

5.4. WHEN the stdio binary cannot reach Postgres or the registry THEN
initialization SHALL fail with a JSON-RPC error — never a panic mid-frame.

### Requirement 6: Desktop shell

**User Story:** As a user, I want an installer per OS that gives me a
"LedgerMind" app window, so I never touch a terminal or Docker.

#### Acceptance Criteria

6.1. WHEN the Tauri app launches THEN it SHALL start the Local_Runtime
in-process and open a webview at the bound loopback URL once the perimeter
reports healthy.

6.2. WHEN the web build is present THEN the app SHALL show the product UI;
the sign-in gate SHALL auto-establish a Local_Session (no password wall for
local mode).

6.3. WHEN the user connects a cloud account THEN only the LM endpoint is
contacted; nothing else changes in local behavior.

### Non-Goals

- No sync/replication between local installs and the cloud (conflict
  resolution is a later project).
- No multi-user/tenant sharing from a desktop install (single-user local
  tenant scope).
- No PDF page rasterization in v1 OCR (image uploads only; PDFs return a
  descriptive 415).

## 18 October 2026 — Desktop build and lifecycle continuation

The [canonical implementation handoff](../../../docs/engineering/desktop-workspace/handoff.html) records the current continuation and acceptance criteria (R-01, R-02).

WHEN a desktop build fails or a platform installer is missing, THE pipeline SHALL fail and leave the release unpublished. WHEN the managed desktop parent closes, THE runtime SHALL request orderly worker and database shutdown before bounded fallback cleanup.
