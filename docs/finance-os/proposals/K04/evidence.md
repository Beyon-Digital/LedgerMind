# K04 — Evidence

Real-Postgres proofs in
`apps/core/tests-container/tests/finance_provider_payments.rs`
(testcontainers, `postgres:11-alpine` / PostgreSQL 11 — same
byte-identical `ddl::TENANT_DDL` as the proposed migration
`m20261003_0000ALLOCATE_create_finance_psp_connectors`). Every test
drives the public `service` functions through the real `uow::execute`
— typed envelopes, idempotency keys, `SET LOCAL search_path`,
capability gates — over a fixture that stacks the merged kernel +
C05 settlements + K01 banking + K03 reconciliation + the K04 DDL in
one tenant schema. The sandbox connector is `ScriptedSandboxConnector`
— a `PaymentConnector` impl that records calls and serves scripted
submit/status/report results; no network, no credentials, no real
money ever moves.

| Proof | What it shows |
|---|---|
| `sandbox_dispatch_settles_end_to_end` | Full path: `open_connection` (sandbox) → C05 `payments.prepare`+`approve` → `psp.dispatch.submit` stages `psp-submit:{intent}` effect → connector submits → `mark_submitted` + dispatch `ACCEPTED`; signed `payment.settled` webhook → verify + inbox claim + `effects::confirm` → `payments::record` books the payment + `intent_id` link + intent `RELEASED_SANDBOX` → dispatch `SETTLED` with reconciliation `Reconciled`. |
| `webhook_replay_and_out_of_order_never_double_books` | Same settled event re-delivered → `inbox` dedupe `deduplicated` (no second apply); out-of-order `accepted` after `SETTLED` → event recorded `SUPERSEDED`, state stays `SETTLED`; `payment_records` count stays `1`, intent still `RELEASED_SANDBOX`. |
| `unverified_or_unregistered_webhook_parks_workitem` | Event to an unknown connection key → `parked_unregistered` + WorkItem (`psp.webhook.unregistered`), zero events/effects touched. Bad signature on a registered connection → `parked_unverifiable` + WorkItem (`psp.webhook.unverifiable`), no state change, no money. |
| `outcome_unknown_parks_then_reconcile_resolves_once` | Connector `submit` returns Ambiguous on a non-idempotent submission → dispatch `SUBMITTED`/`PARKED` with lease cleared + WorkItem; blind `redrive` is denied (`psp.reconcile_required`, connector `submit_calls` stays 1 — never silently re-submits). `reconcile` queries provider status → `effects::reconcile(Confirmed)` → payment booked once → `SETTLED`/`Reconciled`. |
| `attest_resolves_parked_dispatch` | Operator attestation on the parked dispatch inserts an `OPERATOR`-sourced provider event (`attest:{ref}`) and finalizes settled through the same single-booking path; a second attest reports the prior resolution without re-booking. |
| `states_are_distinct_and_failed_is_terminal` | `accepted` webhook → `ACCEPTED` (distinct from `SUBMITTED`/`SETTLED`); `failed` event → `effects::fail` + `FAILED` + WorkItem; late `settled` after `FAILED` → `CONFLICT` (guard-trigger edge table rejects it), state stays `FAILED`, no payment. |
| `live_dispatch_denied_absent_activation_approval` | LIVE connection: `submit` before activation → denied `connection_not_active`; `request_activation` files an approval (capability `payment:approve`, `sod: requester_neq_approver`); approver `activate` → `verify_binding` + `consume_binding` → `ACTIVE`. Rejected decision → denied `activation_rejected`. |
| `settlement_feed_lands_deduped_bank_lines_for_recon` | `settlement.pull` normalizes a provider batch report (payout + fee entries) into a STAGED report + lines; `settlement.land` renders the canonical CSV, stages it through `imports::stage` → `parse` → `commit::commit` (K01/K03 path — not direct postings), marks lines `LANDED`; a second pull of the same report → `deduplicated` (content-sha claim), zero new rows; the landed lines are visible to a reconciliation session on the feed account. |

## Suite results (2026-10-03, `devin/k04-payment-connectors`)

- `cd apps/core && CARGO_INCREMENTAL=0 cargo test` — **195 passed /
  0 failed / 0 ignored** (the lane is not wired into `mod.rs` until
  the controller applies registration.md §1 — this run proves the
  rest of the tree unchanged).
- `CARGO_INCREMENTAL=0 cargo test --manifest-path
  tests-container/Cargo.toml` (full suite, incl. this lane) —
  **all binaries green**: 34 test targets, **311 passed /
  0 failed / 0 ignored**; `finance_provider_payments` alone
  **8 passed / 0 failed / 0 ignored**.
- `CARGO_INCREMENTAL=0 cargo clippy --all-targets -- -D warnings`
  (apps/core) — clean.
- `CARGO_INCREMENTAL=0 cargo clippy --manifest-path
  tests-container/Cargo.toml --all-targets -- -D warnings` — clean.
- `cargo fmt --check` — clean.
- `cmp -s` — the proposal `.sql` is byte-identical to the shipped
  `migrations/tenant.sql` the tests execute (`ddl::TENANT_DDL`).

## Concurrency & safety model (verified above)

- **Single submission per intent**: `provider_dispatches` unique
  `(entity_id, intent_id)` + `(entity_id, connection_id,
  provider_idempotency_key)` + `UNIQUE(effect_id)` — one dispatch row
  rides one effect; the provider idempotency key is
  `psp-pay:{intent_id}`, so provider-side replays collapse too.
- **No blind re-submission**: a non-idempotent Ambiguous submit parks
  the dispatch (`SUBMITTED` + `PARKED`, lease cleared) and `redrive`
  is denied outright — recovery goes through `reconcile` (provider
  status query) or `attest` (operator evidence), each finalizing
  exactly once under `FOR UPDATE`.
- **Webhook safety**: signature verified over RAW bytes
  (`sha256-ts-v1`, `|now−ts| ≤ replay_window_secs`, constant-time
  compare) BEFORE the inbox claim; `inbox` dedupes
  `(connector_id, external_event_id)`; `provider_events` dedupes
  `(entity_id, connection_id, provider_event_id)`; the
  `psp_dispatch_guard` trigger enforces the edge table
  (`ACCEPTED→{SUBMITTED,SETTLED,FAILED}`, `SUBMITTED→{SETTLED,FAILED}`,
  `SETTLED→{REFUNDED,CHARGEBACK}`) so a stale/out-of-order event can
  never move state backwards or re-book.
- **Money still only through settlements**: settle books via
  `payments::record` (channel `Provider`, provider_source
  `psp:{provider}` / `{conn}:{event_id}` — the C05
  `payment_source_events` claim makes a replayed settle event a
  no-op); `finalize_*` runs inside the same command transaction as
  the payment write + intent link.
- **Activation gate is structural**: `submit` checks
  `conn.status == ACTIVE` inside the same `FOR UPDATE` tx, so LIVE
  connections cannot dispatch until `activate` has consumed a real
  `payment:approve` approval (SoD enforced by the approval system).
  Sandbox connections stay `ACTIVE` on open and never carry a
  webhook-secret requirement gap.
- **Settlement feed ≠ bank import**: provider reports stage as
  `provider_settlement_reports`/`_lines` (content-sha256 claim on
  `(entity, conn, report_id)`); `land` emits them through
  `imports::stage`/`parse`/`commit`, so lines inherit K01's
  content-derived `source_row_key` dedupe and land as ordinary bank
  lines for K02/K03 — provider rows never touch `bank_imports`
  directly.
