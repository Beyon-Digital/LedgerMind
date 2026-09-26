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
- Seed an account: `POST /api/v1/accounts` `{"account_number":"1000","account_name":"Cash","account_type":"asset"}` → makes `/app/accounting/accounts` show a live row + drillable detail/ledger view.
- Cloud connect without an IdP: `POST /api/v1/local/cloud/connect` `{"token":"any","base_url":"https://example.invalid","model":"m"}` → `{"connected":true,"lm_bound":true}` (dsir validates lazily on first call). Disconnect via the card's button or `POST /api/v1/local/cloud/disconnect` → clears `cloud-session.json` + unbinds LM live.
- Media: `POST /api/v1/media` (raw bytes + `x-filename` + `content-type` headers) → `{"object":{id,...}}`; `GET /api/v1/media`; `GET /api/v1/media/{id}/download` round-trips bytes. Note: a 0-byte body still registers an object (extract then 415s).
- OCR: `POST /api/v1/media/{id}/extract` → 503 code `OCR_MODELS_UNAVAILABLE` with remediation hint when `models_bundled=false`; 415 `UNSUPPORTED_MEDIA_TYPE` for non-images. Decode is checked before models.
- Copilot behavior depends on bind state: connected-to-bogus → 500 `INTERNAL_ERROR "model output rejected: LLM call failed"` (SPA shows `Copilot request failed (500).`); never-connected/unbound → **dsir panics** (`predict.rs` unwrap on None), connection aborted (`curl: Empty reply`), SPA shows `Failed to fetch`. Per-task panic — server survives, but it is not a graceful HTTP error.
- MCP bridge: `POST /mcp` `{"jsonrpc":"2.0","id":1,"method":"tools/list"}` → 19 tools (bearer required); notifications → 202 empty.
- Secret-file perms on a fresh dir: `local-signing-secret`, `pg-credentials.json`, `cloud-session.json` → 0600. Known gap: `pg/.pgpass` (written by the zonky crate) stays 0644. `server.json` (0644) holds only {port,pid,origin}.

## Gotchas

- Upload affordances are REAL since a85e841: Documents "Upload document" and Banking "Import statement → Browse files" both open native file pickers and POST via `accountingApi.uploadMedia` (raw body + `x-filename`); uploads list in the vault and download via blob/anchor. ImportModal uploads land in the same media vault ("nothing posts to the ledger").
- Wire-format traps in the SPA↔API contract (verify against live curl, not just the UI): `GET /api/v1/ledger/{n}` returns `{rows: [{id, journal_entry_id, posted_at, debit_amount, credit_amount, running_balance}]}` — NOT `lines` with `value_date`/`entry_id`; `GET /api/v1/reports/balance-sheet` returns `{assets:{rows,total}, liabilities, equity, balanced}` — no `total_assets` key. If the SPA reads `lines`/`total_assets`, posting history, Overview activity, cash chart, and the Total assets stat silently render empty/`—` (swallowed by `.catch(() => [])`).
- Copilot composer: Enter inserts a newline — click the ↑ send button.
- Node isn't on the non-interactive shell PATH — use `export PATH="$HOME/.nvm/versions/node/v24.21.0/bin:$PATH"` then `../../node_modules/.bin/vite build` from `apps/web` (vite is hoisted to repo-root node_modules).
- `/tmp` fixtures may vanish between sessions — regenerate test files before uploading (`--data-binary @missing` silently uploads 0 bytes). GTK file dialog: `Ctrl+L` then type the absolute path, Enter.
- Stale-data nit observed: after an ImportModal upload, the Banking page stat cards don't re-render until the route reloads (useLiveData has no modal-close reload).
- Verify the served JS bundle hash changes after `vite build` — `--web-dir` serves whatever is in `apps/web/dist`, stale builds hide frontend fixes.
