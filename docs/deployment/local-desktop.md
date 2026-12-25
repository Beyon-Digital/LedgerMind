# Deployment — local & desktop packages

The local/desktop runtime is one process: `ledgermind-local` (binary `apps/core/src/bin/ledgermind_local.rs`, Cargo feature `local`). Verified against `a433534`.

## What the package contains

- **`ledgermind-local`** — embedded PostgreSQL (`postgresql_embedded`; `local-bundled` embeds the archive for offline installers, plain `local` downloads and caches on first run), the same axum routers as hosted `core`, an in-process `jobs::standard_host` worker (poll 2s, claim limit 8, lease 30s, principal `local-worker`), SPA static fallback, and `POST /mcp`.
- **Web SPA** — `apps/web/dist` served by the local binary (`LEDGERMIND_WEB_DIR` / staged `src-tauri/web` in the desktop bundle).
- **`ledgermind-mcp`** — stdio JSON-RPC server for agent harnesses: discovers a running local server via `server.json` and proxies `POST /mcp` (minting a session), or runs standalone via `local::boot`.
- **Tauri shell** — `apps/desktop`; `scripts/prepare-desktop.sh` builds `apps/web` + `ledgermind-local --features local-bundled,ocr` and stages `src-tauri/binaries/ledgermind-local-<triple>` + `src-tauri/web`, then `npm --prefix apps/desktop run tauri -- build` produces installers.

## Runtime layout

`local::embedded::run_server` boots Postgres at `127.0.0.1` inside `LEDGERMIND_DATA_DIR`, applies global-catalog + tenant-template migrations (`db::bootstrap`), and listens on `LEDGERMIND_LOCAL_PORT` (default **8480**). Discovery file `server.json` in the data dir carries the port/session for `ledgermind-mcp` and desktop.

Local-only routes added by `app_router_local`: `/api/v1/local/{session,status,cloud/connect,cloud/sign-in,cloud/disconnect}`, `GET /runtime-config.json`, `POST /mcp`, SPA fallback. All `/api/v2/finance/*` commands/reads, `/api/v1/*`, and `/graphql` mount identically to hosted — domain behavior is the same code.

## Environment

| var | purpose |
|---|---|
| `LEDGERMIND_DATA_DIR` | data root (embedded PG + media + `server.json`) |
| `LEDGERMIND_LOCAL_PORT` | listen port (default 8480) |
| `LEDGERMIND_WEB_DIR` | SPA directory to serve |
| `LEDGERMIND_WORKSPACE_{NAME,COUNTRY,CURRENCY,YEAR_START}` | what new books start with (desktop shell); without them India, INR, April |
| `LEDGERMIND_SESSION_KEY_STDIN` | `1`: the second line of stdin is the keychain key that seals saved sign-ins |
| `LEDGERMIND_AUTH_*` | local auth mode/keys |
| `LEDGERMIND_CLOUD_LM_*`, `LEDGERMIND_CLOUD_TOKEN*` | optional cloud LM relay for copilot |
| `LEDGERMIND_LOCAL` | local-mode flag |

No external Postgres, Redis, or Azure services are required. Media never honors inherited `MEDIA_STORAGE_*` env in local mode (`local/embedded.rs:226`) — it always uses the data-dir local store. Optional `ocr` feature embeds on-device OCR models (`scripts/fetch-ocr-models.sh`; absent → extraction returns 503, truthfully).

## Migration in the local package

The same six mounted ops apply (`POST /api/v2/finance/commands/migration.{open,expand,verify,activate,rollback,resume}`) and the in-process worker runs `migration.backfill.batch` automatically — local upgrades need no separate worker process. The §7 operator ops are mounted over the API here too (`migration.{preflight,quiesce,backup,rehearse_restore,external_scan,approve,postcheck,status}` since HC10-D).
