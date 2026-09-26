# Tasks — Local Desktop / Offline Runtime

- [x] 1. Spec docs (requirements.md, design.md, tasks.md)
- [x] 2. `core` cargo features `local` + `ocr`; build.rs model-embed cfg
- [x] 3. `local` runtime: data dir, embedded PG, local settings, secret
- [x] 4. `local` HTTP surface: session, status, cloud connect, MCP token,
      runtime-config.json, SPA fallback, `/mcp`
- [x] 5. `hosted` LM provider + live rebind
- [x] 6. `workspaces` + `/auth/tenants` local-mode fallbacks
- [x] 7. `ocr` module + `POST /api/v1/media/{id}/extract` +
      `extract_document_text` tool
- [x] 8. `mcp` module: `initialize`/`ping`/`tools/list`/`tools/call`;
      `ledgermind-mcp` stdio binary (proxy-or-boot)
- [x] 9. `ledgermind-local` binary + `core --local`
- [x] 10. `apps/web`: runtime-config `desktop` flag, auto local session,
       Cloud AI settings card
- [x] 11. `apps/desktop` Tauri 2 shell + bundling config
- [x] 12. `scripts/fetch-ocr-models.sh` (pinned + sha256)
- [x] 13. Verification: `cargo test` (unchanged suites green), clippy
      `-D warnings`, `ledgermind-local` smoke, MCP stdio smoke

## Progress Log

- 2026-09-26 — Spec authored; implementation started on
  `devin/1790435032-tauri-local-app`.
- 2026-09-26 — All tasks implemented. Verified end-to-end on this checkout:
  `ledgermind-local` boots embedded Postgres (zonky binaries, socket dir
  under the data dir), runs the full migration chain, serves the SPA at
  `http://127.0.0.1:8480` with correct `runtime-config.json`
  (`local:true, desktop:true`), mints session tokens via
  `POST /api/v1/local/session`, and answers the real REST surface
  (`/api/v1/accounts`, `/auth/tenants`, `/api/v1/media`). On-device OCR
  verified: PNG upload → `POST /api/v1/media/{id}/extract` →
  `INVOICE 1048 / Total $1,250.00` (ocrs, cached on second call), PDFs
  rejected 415, models-missing → 503 `OCR_MODELS_UNAVAILABLE`. MCP verified
  both ways: `POST /mcp` returns initialize/tools-list(19)/tools-call, and
  `ledgermind-mcp` stdio works in proxy mode (to the running server) and
  standalone mode (boots its own embedded runtime off `--data-dir`).
  Cloud endpoints require the local session bearer (401 without).
  `cargo test --features local,ocr`: 91 tests green incl. golden parity.
  `cargo clippy --all-targets --features local,ocr -- -D warnings`: clean.
  `cargo check` on `apps/desktop/src-tauri`: clean (tauri 2.9).
  `apps/web`: eslint + `vite build` + prettier all clean.
