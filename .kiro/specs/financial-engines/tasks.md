
- 2026-09-19: Review round 4 — documented tax-code create body now
  deserializes (`TaxCodeSpec` input; `id`/`is_active` server-managed) and
  duplicate `code` returns 409 CONFLICT per Req 3.1; inclusive compute
  quantizes the given amount up front so base + components == gross after
  rendering; tool args validate strictly (BAD_USER_INPUT naming the key);
  extractor rejections (Json/Bytes) map into the error envelope;
  `MEDIA_MAX_UPLOAD_BYTES=0` fails fast; tool renamed `create_tax_code`.

- 2026-09-19: Review round 5 — inclusive residual reconciliation walks
  backwards through components and finally the base so no component goes
  negative on sub-scale grosses; Decimal arithmetic is checked end-to-end
  with a NUMERIC(28,4) domain bound (amounts, rates, intermediates) so
  oversized inputs return BAD_USER_INPUT instead of panicking; account
  numbers normalize (trim) identically across validation, stream hashing,
  payload and reads; concurrent event inserts surface as version-conflict
  outcomes (REST 409) rather than 500s, and failed commits now return 409
  with the outcome body; `GET /media/{id}` and the `get_media` tool fail
  closed when read-SAS minting errors; tool parameter schemas and the REST
  input structs now reject unknown keys (`additionalProperties: false` /
  `deny_unknown_fields`).

- 2026-09-19: Review round 6 — checked arithmetic now re-checks the
  NUMERIC(28,4) domain on every RESULT (divisor, subtotal, tax, gross), so
  compute never returns unstorable amounts; `ContractQuery` maps malformed
  query strings into the error envelope; media registry misses return 403
  FORBIDDEN per Req 6.2 (`MediaError::Forbidden`, distinct from missing
  bytes → 404); `from_env` selects Azure only when the complete
  `AZURE_STORAGE_ACCOUNT_{NAME,URL,KEY}` triple is present; an empty/missing
  `JWT_SIGNING_SECRET` fails closed (misconfiguration, no verification);
  design.md media defaults aligned with the runtime contract.

- 2026-09-19: Review round 7 — split monetary bounds from plain checked
  arithmetic: the inclusive divisor is a dimensionless ratio and no longer
  carries the NUMERIC(28,4) bound (`checked_*`), while component tax,
  subtotal, base reconcile, tax total, and gross stay bounded
  (`bounded_*`/`bounded_sum`).

- 2026-09-19: E2E verification — full `/api/v1` golden path exercised
  against docker postgres+redis (curl + psql verification): accounts,
  journal, all reports, tax code/compute/post/report, 18-tool registry
  with gated invoke (TOOL_INVOKED + COMMAND_SUBMITTED audit rows),
  media upload/download/delete, auth/scope/error-envelope negatives.
  `tests-container` suite ran for real (8/8). Found and fixed a
  pre-existing grounding decode bug (`events.version` int4 → i64) that
  500'd the copilot delegates on any tenant with events; re-verified
  `chat`/`suggest`/`reconciliations` against a real OpenRouter model —
  grounded answers reflect posted entries.
# Implementation Plan — Financial Engines

## Tasks

- [x] 1. Spec scaffold: requirements.md + design.md (EARS)
- [x] 2. Tenant template migration `m20260919_000105_create_finance_tables` (`tax_codes`, `tax_postings`, `media_objects`) + schema_diff fold-in list update
- [x] 3. `src/accounting/` — types, journal validation, reports, service (`upsert_account`, `post_journal_entry`, trial balance, income statement, balance sheet, general ledger)
- [x] 4. Ledger projection extension — `ACCOUNT_UPSERT` command + per-line `account_name`/`account_type`/`tax` handling in `apply_journal_entry` writing `tax_postings`
- [x] 5. `src/tax/` — tax code CRUD, exact-decimal compute (exclusive/inclusive/compound, residual reconciliation), `post_taxed_entry`, `tax_report`
- [x] 6. `src/media/` — MediaBackend (local/azure), upload/download/list/delete service, upload-SAS minting
- [x] 7. `src/copilot/tools.rs` — TOOL_SPECS registry + scope-gated audited dispatch
- [x] 8. `src/api/` — REST perimeter `/api/v1/*` (auth reuse, ApiError envelope, all domain routes), router mount + CORS DELETE
- [x] 9. Env/docs wiring — docker-compose MEDIA_*, AGENTS.md, dev-token scopes
- [x] 10. Tests — proptests for compute/validation/sanitization/scope-gating, `cargo test` + `clippy -D warnings` both crates

## Progress Log

- 2026-09-19: Spec authored; implementation in progress.
- 2026-09-19: Implemented tasks 2–10. `cargo test` green (76 lib + 2 golden
  parity); `cargo clippy --all-targets -- -D warnings` clean for `core`.
  tax_postings write inside the journal projection's commit transaction;
  copilot ledger writes still route through `command_gate` (new action
  `postTaxedEntry` → `BOOK_JOURNAL_ENTRY`, scope `tax:write`); media backend
  defaults to local in compose (`MEDIA_STORAGE_BACKEND=local` + `ledgermind-media`
  volume), azure via the vault envs elsewhere.
- 2026-09-19: Review round 3 — aligned REST surface to contract wording:
  `/tax/post` + `/api/v1/ledger/{number}` routes, invoke body `{tool,
  arguments}`, compute body `tax_code`, `net_payable` report fields,
  `{success, aggregate_version}` write responses, `{"error":{"code","
  message","field"}}` envelope, tool `parameters` as real JSON Schema,
  env rename to `MEDIA_STORAGE_BACKEND`/`MEDIA_MAX_UPLOAD_BYTES`, and
  `GET /media/{id}` returning bytes on the local backend / read-SAS JSON
  on Azure. `Validates:` citations added across the unit suites.
