---
name: testing-local-runtime
description: How to test the LedgerMind local desktop runtime (ledgermind-local / Tauri webview SPA) — server flags, session mint, auth gates, API checks, and expected UI behavior in local mode.
---

# Testing the LedgerMind local runtime

The app under test is the SPA served by `ledgermind-local` — the same bundle the Tauri webview loads.

## Server

- Binary: `./target/debug/ledgermind-local --data-dir <dir> --web-dir apps/web/dist` (run from repo root). Serves on `http://127.0.0.1:8480` (override `LEDGERMIND_LOCAL_PORT`, auto-falls back to a free port). Embedded Postgres lives in `<data-dir>/pg`. Default data dir when `--data-dir` is omitted: `~/.local/share/app.ledgermind.desktop`.
- Health: `GET /health` → `{"status":"ok"}`. `/runtime-config.json` → `{"desktop":true,"local":true,...}`.
- Rebuild after code changes: `cd apps/core && CARGO_INCREMENTAL=0 cargo build --features local,ocr --bin ledgermind-local` (incremental rebuild of just the core crate is ~10s once deps exist; cold ~25-45min). Rebuild the SPA too when `apps/web` changed.
- **Fresh data-dir bootstrap needs Maven Central** (zonky binaries → repo1.maven.org, ~47M to `<data>/pg/install`). If it 429s/fails, seed from an existing data dir: `mkdir -p <new>/pg && cp -a <old>/pg/install <new>/pg/` — setup then skips the download.
- SIGTERM shuts down cleanly ("local shutdown signal received" in log) and stops the embedded PG child. Session tokens survive restart (persisted `local-signing-secret`), as do tenant data and the cloud-session file.

## Session / auth

- No sign-in gate in local mode. `POST /api/v1/local/session` mints a 12h bearer (no body). The SPA calls it automatically at boot (`bootstrapLocalSession`); the token lands in localStorage key `ledgermind.access_token`.
- All `/api/v1/*` calls take `Authorization: Bearer <token>`; without one → 401 `UNAUTHENTICATED`. Since c5874a9 the same gate covers `POST /mcp` and `/api/v1/local/cloud/*` — always mint a token first; a garbage bearer → 401 too.
- `/` is a public marketing page — the app shell is at `/app/overview`. Sign-out (sidebar user row) is a no-op by design in local mode.
- `authConfigured()` is false unless `VITE_AUTH_*`/`authIssuerUrl` etc. are set. Cloud AI card: Disconnect button shows whenever `cloud.connected` (IdP not needed); Connect requires an IdP → shows `Sign-in not configured` badge otherwise.

## Useful API checks (shell)

- `GET /api/v1/local/status` → mode/port/data_dir/tenant/cloud.connected/ocr.models_bundled/media_root (bearer-gated — it leaks paths).
- Seed an account: `POST /api/v2/finance/commands/core.accounts.upsert` `{"idempotency_key":"<key>","payload":{"account_number":"1000","account_name":"Cash","account_type":"ASSET","is_active":true}}` → makes `/app/accounting/accounts` show a live row + drillable detail/ledger view.
- Cloud connect without an IdP: `POST /api/v1/local/cloud/connect` `{"token":"any","base_url":"https://example.invalid","model":"m"}` → `{"connected":true,"lm_bound":true}` (dsir validates lazily on first call). Disconnect via the card's button or `POST /api/v1/local/cloud/disconnect` → clears `cloud-session.json` + unbinds LM live.
- Media: `POST /api/v1/media` (raw bytes + `x-filename` + `content-type` headers) → `{"object":{id,...}}`; `GET /api/v1/media`; `GET /api/v1/media/{id}/download` round-trips bytes. Note: a 0-byte body still registers an object (extract then 415s).
- OCR: `POST /api/v1/media/{id}/extract` → 503 code `OCR_MODELS_UNAVAILABLE` with remediation hint when `models_bundled=false`; 415 `UNSUPPORTED_MEDIA_TYPE` for non-images. Decode is checked before models.
- Copilot behavior depends on bind state: connected-to-bogus → 500 `INTERNAL_ERROR "model output rejected: LLM call failed"` (SPA shows `Copilot request failed (500).`); never-connected/unbound → **dsir panics** (`predict.rs` unwrap on None), connection aborted (`curl: Empty reply`), SPA shows `Failed to fetch`. Per-task panic — server survives, but it is not a graceful HTTP error.
- MCP bridge: `POST /mcp` `{"jsonrpc":"2.0","id":1,"method":"tools/list"}` → 19 tools (bearer required); notifications → 202 empty.
- Secret-file perms on a fresh dir: `local-signing-secret`, `pg-credentials.json`, `cloud-session.json` → 0600. Known gap: `pg/.pgpass` (written by the zonky crate) stays 0644. `server.json` (0644) holds only {port,pid,origin}.

## Gotchas

- Upload affordances are REAL since a85e841: Documents "Upload document" and Banking "Import statement → Browse files" both open native file pickers and POST via `accountingApi.uploadMedia` (raw body + `x-filename`); uploads list in the vault and download via blob/anchor. ImportModal uploads land in the same media vault ("nothing posts to the ledger").
- Wire-format traps in the SPA↔API contract (verify against live curl, not just the UI): the legacy `/api/v1/*` financial routes (ledger/reports/accounts/journal-entries/tax) are DELETED post-HC11 — the SPA now reads via the `/api/v2/finance/reads/*` surface through `@finops/api-client`; paged reads answer `{data:{items, next_cursor}}`, entity reads `{data:{item}}`. If the SPA reads a wrong key, posting history, Overview activity, cash chart, and stat cards silently render empty/`—` (swallowed by `.catch(() => [])`).
- Copilot composer: Enter inserts a newline — click the ↑ send button.
- Node isn't on the non-interactive shell PATH — use `export PATH="$HOME/.nvm/versions/node/v24.21.0/bin:$PATH"` then `../../node_modules/.bin/vite build` from `apps/web` (vite is hoisted to repo-root node_modules).
- `/tmp` fixtures may vanish between sessions — regenerate test files before uploading (`--data-binary @missing` silently uploads 0 bytes). GTK file dialog: `Ctrl+L` then type the absolute path, Enter.
- Stale-data nit observed: after an ImportModal upload, the Banking page stat cards don't re-render until the route reloads (useLiveData has no modal-close reload).
- Verify the served JS bundle hash changes after `vite build` — `--web-dir` serves whatever is in `apps/web/dist`, stale builds hide frontend fixes.

## Ownership / crash-recovery checks (post HC10-H)

- `pg-owner.json` at the data-dir root is the ownership marker `{pid, claimed_at}` — written before the engine starts, deleted on clean shutdown. `server.json` `{port,pid,origin}` is written once serving and also removed on SIGTERM. While serving, `pg-owner.json` must name the LIVE server pid.
- Second concurrent instance on the same data dir: `ledgermind-local --data-dir <same> --port 0` must exit code 1 within ~30ms with `another local runtime (pid N) already owns this data dir`.
- kill -9 recovery test: `kill -9 <server pid>` leaves the postmaster orphaned — verify `pgrep -f "postgres.*<data-dir>"` still alive AND `pg/data/postmaster.pid` exists BEFORE relaunching (otherwise the reap path isn't exercised). Relaunch ONCE: must serve first attempt (pre-fix needed two launches). Grep boot log (strip ANSI: `sed -e 's/\x1b\[[0-9;]*m//g'`) for `orphaned postmaster still holds the data-dir lock — stopping it (fast shutdown)` and `created=false`.
- SIGKILL postmaster + server variant: `kill -9` both pids leaves a stale `postmaster.pid` naming a dead pid → next boot logs `removing stale postmaster.pid (dead pid)` and serves first attempt.
- Data-intact check across restarts: mint a session, post a journal via `POST /api/v2/finance/commands/journal.post` (e.g. 2500.0000 debit EXPENSE / credit ASSET — accounts must be upserted first via `core.accounts.upsert`), then `GET /api/v2/finance/reads/core/journals?book_id=<id>` (id from `reads/core/books` `items[0].id`) must still list the journal after each relaunch; the pre-kill token still validates (local-signing-secret persists). `scripts/local-plane-rehearsal.sh` has the exact calls post-HC11.
- SIGTERM cleanliness: `local shutdown signal received`, worker log `local finance worker stopped passes=N tenants_served=M`, process exits, `server.json` + `pg-owner.json` both removed, postmaster child stopped (pgrep empty).

## Worker membership fan-out (F-1) checks

- The `local-worker` service principal gets `DATA_ENTRY` `entity_memberships` on EVERY ACTIVE entity — at boot and via a 2s sync loop while serving. Verify directly: `PGPASSWORD=<pg-credentials.json password> psql -h 127.0.0.1 -p <pg port> -U postgres -d global_catalog -c "SELECT entity_id, role FROM global_catalog.entity_memberships WHERE service_principal_id IS NOT NULL"` — schema-qualify tables (`global_catalog.` prefix) or you get "relation does not exist".
- PG port comes from the boot log line `starting embedded postgres ... port=NNNNN` (ANSI-strip first).
- Behavioral proof: `POST /api/v2/finance/identity/provision-company` → ACTIVE, then `banking.account.open` + `banking.import.stage` on the new tenant → `get_import` reaches COMMITTED within seconds WITHOUT restart. A second-tenant JWT is minted by signing HS256 claims with `<data>/local-signing-secret` (tenant_mappings including the new tenant + `tenant_<id-no-dashes>` schema) — see `scripts/local-plane-rehearsal.sh` `mint_token()`.

## Gotchas learned this session

- `nohup <bin> ... & echo $!` gives the bash WRAPPER pid, not the binary pid — the real server pid is the second process (~+1..+80). Always read pid from `server.json` (`pid_is_ledgermind` uses /proc/comm).
- `pgrep -f pattern` matches the calling bash's own command line — filter `| grep -v bash` or check /proc directly.
- `apps/web/dist` may be absent in a fresh checkout — build via `export PATH="$HOME/.nvm/versions/node/v24.21.0/bin:$PATH"` then `../../node_modules/.bin/vite build` from `apps/web` (~2s, hoisted vite).
- Fresh-data-dir PG binary seed when repo1.maven.org 429s: `mkdir -p <data>/pg/install && cp -a <any-existing-data>/pg/install/18.6.0 <data>/pg/install/` — skips the download entirely.
- psql is installed at /usr/bin/psql — embedded cluster auth is user `postgres`, password in `<data>/pg-credentials.json`.
