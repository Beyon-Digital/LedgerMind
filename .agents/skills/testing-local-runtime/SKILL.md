---
name: testing-local-runtime
description: How to test the LedgerMind local desktop runtime (ledgermind-local / Tauri webview SPA) — server flags, session mint, API checks, and expected UI behavior in local mode.
---

# Testing the LedgerMind local runtime

The app under test is the SPA served by `ledgermind-local` — the same bundle the Tauri webview loads.

## Server

- Binary: `./target/debug/ledgermind-local --data-dir <dir> --web-dir apps/web/dist` (run from repo root). Serves on `http://127.0.0.1:8480` (override `LEDGERMIND_LOCAL_PORT`, auto-falls back to a free port). Embedded Postgres lives in `<data-dir>/pg`.
- Health: `GET /health` → `{"status":"ok"}`. `/runtime-config.json` → `{"desktop":true,"local":true,...}`.
- If the binary is missing: `cd apps/core && CARGO_INCREMENTAL=0 cargo build --features local,ocr --bin ledgermind-local` (cold build ~25-45min — background it).

## Session / auth

- No sign-in gate in local mode. `POST /api/v1/local/session` mints a 12h bearer (no body). The SPA calls it automatically at boot (`bootstrapLocalSession`); the token lands in localStorage key `ledgermind.access_token`.
- All `/api/v1/*` calls take `Authorization: Bearer <token>`; `GET /api/v1/local/status` without one returns 401.
- `/` is a public marketing page — the app shell is at `/app/overview`. Sign-out (sidebar user row) is a no-op by design in local mode.
- `authConfigured()` is false unless `VITE_AUTH_*`/`authIssuerUrl` etc. are set — so the Settings → Cloud AI card shows a `Sign-in not configured` badge instead of Connect/Disconnect even when `cloud.connected=true`.

## Useful API checks (shell)

- `GET /api/v1/local/status` → mode/port/data_dir/tenant/cloud.connected/ocr.models_bundled/media_root.
- Seed an account: `POST /api/v1/accounts` `{"account_number":"1000","account_name":"Cash","account_type":"asset"}` → makes `/app/accounting/accounts` show a live row + drillable detail/ledger view.
- Media: `POST /api/v1/media` (raw bytes + `x-filename` + `content-type` headers) → `{"object":{id,...}}`; `GET /api/v1/media`; `GET /api/v1/media/{id}/download` round-trips bytes.
- OCR: `POST /api/v1/media/{id}/extract` → 503 `SERVICE_UNAVAILABLE` with remediation hint when `models_bundled=false` (expected unless `LEDGERMIND_OCR_MODELS_DIR` was set at launch).
- Copilot: `POST /api/v1/copilot/chat` → 500 `INTERNAL_ERROR "model output rejected: LLM call failed"` when the hosted LM is unbound/bogus; the SPA renders this inline as `Copilot request failed (500).` — graceful, not a crash.
- MCP bridge: `POST /mcp` `{"jsonrpc":"2.0","id":1,"method":"tools/list"}` → tools array (unauthenticated, loopback-only).

## Gotchas

- SPA has no real file-upload affordance: Documents "Upload document" and the Import modal "Browse files" are dead buttons — verify media via API.
- Copilot composer: Enter inserts a newline — click the ↑ send button.
- `apps/web/dist` must be built (`cd apps/web && npx vite build`) for `--web-dir` to serve real assets.
