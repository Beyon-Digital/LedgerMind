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
- 2026-09-26 — Addressed all 16 Devin Review findings on PR #50: `POST /mcp`
  is now bearer-gated (stdio proxy mints a session token first);
  `spa_fallback` canonicalizes and refuses symlink escapes; all secret files
  (`cloud-session.json`, signing secret, pg creds) are created with 0600
  atomically; `cloud_disconnect` unbinds the dsir LM immediately; the
  embedded engine is stopped on post-start boot failures and the desktop
  shell sends SIGTERM + waits before killing; local mode pins
  `MediaBackend::Local` at the data dir ignoring inherited `MEDIA_STORAGE_*`;
  the default data root now matches Tauri `app_local_data_dir()`
  (`app.ledgermind.desktop`); failed session bootstrap clears the stale
  bearer; `AuthCallback` claims the callback synchronously so StrictMode
  double-mounts can't overwrite the local token; `prepare-desktop.sh` stages
  `.exe` on Windows triples; the OCR engine caches success only; id-less
  JSON-RPC notifications are ignored without a response; design.md topology
  corrected to sidecar. Added Property 1 proptest (128 cases): local token
  mint→resolve roundtrip + foreign-secret rejection. `cargo test
  --features local,ocr`: 92 green; clippy `-D warnings` clean on both
  feature sets; eslint/prettier/vite clean; `cargo check` on src-tauri clean
  (with unix `libc` dep for SIGTERM).
- 2026-09-26 — Follow-up from re-test: `tighten_secret_perms` re-asserts
  0600 on `pg/.pgpass` (written 0644 by the zonky crate) and on any
  pre-existing secret files from older data dirs, called after
  `init_data_plane` in `boot`.

## 18 October 2026 — Desktop build and lifecycle continuation

Progress: the [canonical implementation handoff](../../../docs/engineering/desktop-workspace/handoff.html) is the canonical task and verification record for this continuation (T-02, T-07). Implementation and local checks are recorded separately from pending native/real-PostgreSQL acceptance. This pointer does not update the independent hard-cutover program ledger or claim unexecuted release proof.
